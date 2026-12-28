//! La conversación con un peer (BEP 3, 9, 10 y 11).
//!
//! Dos hilos por conexión: éste lee y decide; otro sólo escribe, para que un
//! peer lento recibiendo no frene lo que nos está enviando.

use crate::idioma::Texto;
use crate::tr;
use crate::bencode::{a_bytes, decodificar, dicc, Valor};
use crate::meta::{sha1, Meta};
use crate::red::{candado, peers_v4, peers_v6};
use crate::selector::{tiene, Pedido, Recibo, Selector, BLOQUE};
use crate::torrent::{Sesion, Torrent, RANURAS};
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const PROTOCOLO: &[u8; 20] = b"\x13BitTorrent protocol";
const MAX_MENSAJE: usize = 1 << 20;
const MAX_METADATOS: usize = 16 << 20;
const NUESTRO_META: u8 = 1;
const NUESTRO_PEX: u8 = 2;

/// Lo que se muestra de cada peer.
pub struct Ficha {
    pub dir: SocketAddr,
    pub cliente: Mutex<String>,
    pub conectado: AtomicBool,
    pub vetado: AtomicBool,
    pub bajado: AtomicU64,
    pub subido: AtomicU64,
    pub velocidad: AtomicU64,
}

impl Ficha {
    pub fn nueva(dir: SocketAddr) -> Ficha {
        Ficha {
            dir,
            cliente: Mutex::default(),
            conectado: AtomicBool::new(false),
            vetado: AtomicBool::new(false),
            bajado: AtomicU64::new(0),
            subido: AtomicU64::new(0),
            velocidad: AtomicU64::new(0),
        }
    }
}

enum Salida {
    Bytes(Vec<u8>),
    Bloque(Pedido),
}

/// Por qué termina una conexión.
enum Corte {
    Normal(Texto),
    Vetar(Texto),
}

impl From<std::io::Error> for Corte {
    fn from(e: std::io::Error) -> Self {
        Corte::Normal(tr!("{e}", "{e}"))
    }
}

type R<T> = Result<T, Corte>;

fn adios<T>(s: Texto) -> R<T> {
    Err(Corte::Normal(s))
}
fn trampa<T>(s: Texto) -> R<T> {
    Err(Corte::Vetar(s))
}

struct Conexion {
    t: Arc<Torrent>,
    id: u64,
    ficha: Arc<Ficha>,
    s: TcpStream,
    buf: Vec<u8>,
    leido: usize,
    tx: Sender<Salida>,
    en_cola: Arc<AtomicUsize>,
    lo_ahogo: Arc<AtomicBool>,

    bits: Vec<u8>,
    inscrito: bool,
    anunciadas: usize,
    me_ahoga: bool,
    interesado: bool,
    le_intereso: bool,
    con_ranura: Option<Instant>,
    espero_ranura: bool,

    id_meta: u8,
    trozos_meta: Vec<Option<Vec<u8>>>,
    largo_meta: usize,
    meta_pedida: Option<Instant>,

    pendientes: Vec<Pedido>,
    objetivo: usize,
    max_pedidos: usize,
    sobrantes: u32,
    inicio: Instant,
    ultimo_bloque: Instant,
    ultimo_recibido: Instant,
    ultimo_enviado: Instant,
    ultimo_pex: Option<Instant>,
    sin_utilidad: Option<Instant>,
    ventana: (Instant, u64),
    repaso: Instant,
}

/// Pase lo que pase (incluso un fallo del programa), se devuelve lo reservado.
impl Drop for Conexion {
    fn drop(&mut self) {
        let _ = self.s.shutdown(Shutdown::Both);
        if let Some(s) = candado(&self.t.selector).as_mut() {
            s.liberar(self.id, &self.pendientes);
            if self.inscrito {
                s.contar(&self.bits, false);
            }
        }
        if self.con_ranura.is_some() {
            self.t.ranuras.fetch_sub(1, SeqCst);
        }
        if self.espero_ranura {
            self.t.esperando.fetch_sub(1, SeqCst);
        }
    }
}

fn saludo(t: &Torrent) -> Vec<u8> {
    let mut m = PROTOCOLO.to_vec();
    m.extend([0, 0, 0, 0, 0, 0x10, 0, 0]); // hablamos el protocolo de extensiones
    m.extend(t.magnet.info_hash);
    m.extend(t.peer_id);
    m
}

/// Devuelve (info_hash, peer_id) del otro lado.
fn leer_saludo(s: &mut TcpStream, limite: Duration) -> R<([u8; 8], [u8; 20], [u8; 20])> {
    let hasta = Instant::now() + limite;
    s.set_read_timeout(Some(Duration::from_millis(500)))?;
    let mut b = [0u8; 68];
    let mut n = 0;
    while n < 68 {
        match s.read(&mut b[n..]) {
            Ok(0) => return adios(tr!("cerró sin saludar", "closed without a handshake")),
            Ok(k) => n += k,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.into()),
        }
        if n >= 20 && &b[..20] != PROTOCOLO {
            return adios(tr!("no habla BitTorrent sin cifrar", "doesn't speak unencrypted BitTorrent"));
        }
        if n < 68 && Instant::now() > hasta {
            return adios(tr!("no saluda", "no handshake"));
        }
    }
    Ok((b[20..28].try_into().unwrap(), b[28..48].try_into().unwrap(), b[48..68].try_into().unwrap()))
}

pub fn saliente(t: Arc<Torrent>, dir: SocketAddr, id: u64, ficha: Arc<Ficha>) {
    let r = (|| {
        let mut s = TcpStream::connect_timeout(&dir, Duration::from_secs(6))?;
        s.set_write_timeout(Some(Duration::from_secs(30)))?;
        s.write_all(&saludo(&t))?;
        let (ext, hash, su_id) = leer_saludo(&mut s, Duration::from_secs(10))?;
        if hash != t.magnet.info_hash {
            return trampa(tr!("responde por otro torrent", "answers for a different torrent"));
        }
        conversar(&t, id, &ficha, s, ext, su_id)
    })();
    cerrar(&t, id, &ficha, r);
}

pub fn entrante(ses: &Sesion, mut s: TcpStream) {
    let Ok(dir) = s.peer_addr() else { return };
    let Ok((ext, hash, su_id)) = leer_saludo(&mut s, Duration::from_secs(8)) else { return };
    let Some(t) = ses.buscar(&hash) else { return };
    if !t.activo() || candado(&t.peers).len() >= t.cfg.max_peers + 10 {
        return;
    }
    let (id, ficha) = t.alta(dir);
    let r = (|| {
        s.set_write_timeout(Some(Duration::from_secs(30)))?;
        s.write_all(&saludo(&t))?;
        conversar(&t, id, &ficha, s, ext, su_id)
    })();
    cerrar(&t, id, &ficha, r);
}

fn cerrar(t: &Torrent, id: u64, ficha: &Ficha, r: R<()>) {
    candado(&t.peers).remove(&id);
    let (motivo, vetar) = match r {
        Ok(()) => (tr!("fin", "end"), false),
        Err(Corte::Normal(m)) => (m, false),
        Err(Corte::Vetar(m)) => (m, true),
    };
    t.anotar(|| format!("{}: {motivo}{}", ficha.dir, if vetar { tr!(" (vetado)", " (banned)").to_string() } else { String::new() }));
    let util = ficha.bajado.load(SeqCst) + ficha.subido.load(SeqCst) > 0;
    t.peer_termino(ficha.dir, util, vetar || ficha.vetado.load(SeqCst));
}

fn conversar(t: &Arc<Torrent>, id: u64, ficha: &Arc<Ficha>, s: TcpStream, ext: [u8; 8], su_id: [u8; 20]) -> R<()> {
    if su_id == t.peer_id {
        return trampa(tr!("somos nosotros mismos", "that's ourselves"));
    }
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(Duration::from_millis(200)))?;
    *candado(&ficha.cliente) = nombre_de_id(&su_id);
    ficha.conectado.store(true, SeqCst);
    let (tx, rx) = channel();
    let en_cola = Arc::new(AtomicUsize::new(0));
    let lo_ahogo = Arc::new(AtomicBool::new(true));
    {
        let (t, ficha, s) = (t.clone(), ficha.clone(), s.try_clone()?);
        let (en_cola, lo_ahogo) = (en_cola.clone(), lo_ahogo.clone());
        thread::spawn(move || {
            let _ = escritor(&t, &ficha, &s, rx, &en_cola, &lo_ahogo);
            let _ = s.shutdown(Shutdown::Both);
        });
    }
    let ahora = Instant::now();
    let mut c = Conexion {
        t: t.clone(),
        id,
        ficha: ficha.clone(),
        s,
        buf: Vec::new(),
        leido: 0,
        tx,
        en_cola,
        lo_ahogo,
        bits: Vec::new(),
        inscrito: false,
        anunciadas: 0,
        me_ahoga: true,
        interesado: false,
        le_intereso: false,
        con_ranura: None,
        espero_ranura: false,
        id_meta: 0,
        trozos_meta: Vec::new(),
        largo_meta: 0,
        meta_pedida: None,
        pendientes: Vec::new(),
        objetivo: 24,
        max_pedidos: 250,
        sobrantes: 0,
        inicio: ahora,
        ultimo_bloque: ahora,
        ultimo_recibido: ahora,
        ultimo_enviado: ahora,
        ultimo_pex: None,
        sin_utilidad: None,
        ventana: (ahora, 0),
        repaso: ahora,
    };
    if ext[5] & 0x10 != 0 {
        c.saludo_extendido();
    }
    // El campo de bits sólo puede ir justo después del saludo.
    if t.cfg.compartir {
        let campo = candado(&t.selector).as_ref().map(|s| (s.campo_de_bits(), s.anunciables.len()));
        if let Some((b, n)) = campo.filter(|x| x.1 > 0) {
            c.mandar(5, &b);
            c.anunciadas = n;
        }
    }
    while t.activo() {
        if ficha.vetado.load(SeqCst) {
            return trampa(tr!("envió datos corruptos", "sent corrupt data"));
        }
        c.recibir()?;
        while let Some((a, b)) = c.siguiente()? {
            c.procesar(a, b)?;
        }
        c.mantener()?;
    }
    Ok(())
}

fn escritor(
    t: &Torrent, ficha: &Ficha, mut s: &TcpStream, rx: Receiver<Salida>, en_cola: &AtomicUsize, lo_ahogo: &AtomicBool,
) -> std::io::Result<()> {
    let mut sig = rx.recv().ok();
    while let Some(m) = sig.take() {
        match m {
            Salida::Bytes(mut b) => {
                // Junta mensajes pequeños en un solo paquete.
                while b.len() < 16384 {
                    match rx.try_recv() {
                        Ok(Salida::Bytes(x)) => b.extend(x),
                        Ok(otro) => {
                            sig = Some(otro);
                            break;
                        }
                        Err(_) => break,
                    }
                }
                s.write_all(&b)?;
            }
            Salida::Bloque(p) => {
                en_cola.fetch_sub(1, SeqCst);
                if !lo_ahogo.load(SeqCst) {
                    t.turno_de_subida(p.largo);
                    let Some(d) = t.disco.get() else { continue };
                    let datos = d.leer(p.pieza, p.desde, p.largo)?;
                    let mut b = Vec::with_capacity(13 + p.largo);
                    b.extend((9 + p.largo as u32).to_be_bytes());
                    b.push(7);
                    b.extend((p.pieza as u32).to_be_bytes());
                    b.extend((p.desde as u32).to_be_bytes());
                    b.extend(datos);
                    s.write_all(&b)?;
                    t.subido.fetch_add(p.largo as u64, SeqCst);
                    ficha.subido.fetch_add(p.largo as u64, SeqCst);
                }
            }
        }
        if sig.is_none() {
            sig = rx.recv().ok();
        }
    }
    Ok(())
}

fn nombre_de_id(id: &[u8; 20]) -> String {
    let cod = match &id[1..3] {
        b"qB" => "qBittorrent",
        b"TR" => "Transmission",
        b"UT" | b"UM" | b"UW" => "µTorrent",
        b"LT" | b"lt" => "libtorrent",
        b"DE" => "Deluge",
        b"BI" => "BiglyBT",
        b"AZ" => "Vuze",
        b"NI" => "Nitido Torrent",
        _ => return String::new(),
    };
    cod.to_string()
}

fn u32_en(b: &[u8], i: usize) -> R<usize> {
    match b.get(i..i + 4) {
        Some(x) => Ok(u32::from_be_bytes(x.try_into().unwrap()) as usize),
        None => trampa(tr!("mensaje cortado", "truncated message")),
    }
}

impl Conexion {
    fn mandar(&mut self, tipo: u8, cuerpo: &[u8]) {
        let mut b = Vec::with_capacity(5 + cuerpo.len());
        b.extend((1 + cuerpo.len() as u32).to_be_bytes());
        b.push(tipo);
        b.extend(cuerpo);
        let _ = self.tx.send(Salida::Bytes(b));
        self.ultimo_enviado = Instant::now();
    }

    fn mandar_pedido(&mut self, tipo: u8, p: &Pedido) {
        let mut b = Vec::with_capacity(12);
        b.extend((p.pieza as u32).to_be_bytes());
        b.extend((p.desde as u32).to_be_bytes());
        b.extend((p.largo as u32).to_be_bytes());
        self.mandar(tipo, &b);
    }

    fn mandar_ext(&mut self, id: u8, v: &Valor, extra: &[u8]) {
        let mut b = vec![id];
        b.extend(a_bytes(v));
        b.extend(extra);
        self.mandar(20, &b);
    }

    fn saludo_extendido(&mut self) {
        let meta = self.t.meta.get().cloned();
        let mut m = vec![("ut_metadata", Valor::Entero(NUESTRO_META as i64))];
        if !meta.as_ref().is_some_and(|m| m.privado) {
            m.push(("ut_pex", Valor::Entero(NUESTRO_PEX as i64)));
        }
        let mut d = vec![
            ("m", dicc(m)),
            ("v", Valor::Bytes(concat!("Nitido Torrent ", env!("CARGO_PKG_VERSION")).into())),
            ("reqq", Valor::Entero(250)),
        ];
        if let Some(m) = meta {
            d.push(("metadata_size", Valor::Entero(m.crudo.len() as i64)));
        }
        self.mandar_ext(0, &dicc(d), &[]);
    }

    fn recibir(&mut self) -> R<()> {
        if self.leido > 0 {
            self.buf.drain(..self.leido);
            self.leido = 0;
        }
        let mut tmp = [0u8; 65536];
        match self.s.read(&mut tmp) {
            Ok(0) => adios(tr!("cerró la conexión", "closed the connection")),
            Ok(n) => {
                self.buf.extend_from_slice(&tmp[..n]);
                self.ultimo_recibido = Instant::now();
                Ok(())
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Siguiente mensaje completo del búfer, como rango de posiciones.
    fn siguiente(&mut self) -> R<Option<(usize, usize)>> {
        loop {
            let resto = &self.buf[self.leido..];
            if resto.len() < 4 {
                return Ok(None);
            }
            let n = u32_en(resto, 0)?;
            if n > MAX_MENSAJE {
                return trampa(tr!("mensaje desmesurado", "oversized message"));
            }
            if resto.len() < 4 + n {
                return Ok(None);
            }
            let a = self.leido + 4;
            self.leido = a + n;
            if n > 0 {
                return Ok(Some((a, a + n)));
            } // si no, era sólo un «sigo aquí»
        }
    }

    fn procesar(&mut self, a: usize, b: usize) -> R<()> {
        let m = self.buf[a..b].to_vec();
        let c = &m[1..];
        match m[0] {
            0 => {
                self.me_ahoga = true;
                self.soltar();
            }
            1 => {
                self.me_ahoga = false;
                self.ultimo_bloque = Instant::now();
            }
            2 => self.le_intereso = true,
            3 => {
                self.le_intereso = false;
                self.quitar_ranura();
            }
            4 => {
                let p = u32_en(c, 0)?;
                if p >= self.t.meta.get().map_or(8 << 20, |m| m.piezas()) {
                    return trampa(tr!("anuncia una pieza que no existe", "announces a piece that doesn't exist"));
                }
                if self.bits.len() <= p / 8 {
                    self.bits.resize(p / 8 + 1, 0);
                }
                if !tiene(&self.bits, p) {
                    self.bits[p / 8] |= 0x80 >> (p % 8);
                    if self.inscrito {
                        if let Some(s) = candado(&self.t.selector).as_mut() {
                            s.contar_una(p);
                        }
                    }
                }
            }
            5 => {
                if self.inscrito {
                    if let Some(s) = candado(&self.t.selector).as_mut() {
                        s.contar(&self.bits, false);
                    }
                    self.inscrito = false;
                }
                self.bits = c.to_vec();
            }
            6 => {
                let p = Pedido { pieza: u32_en(c, 0)?, desde: u32_en(c, 4)?, largo: u32_en(c, 8)? };
                let Some(meta) = self.t.meta.get() else { return Ok(()) };
                let cabe = p.pieza < meta.piezas()
                    && (1..=128 << 10).contains(&p.largo)
                    && p.desde + p.largo <= meta.largo_de(p.pieza);
                if !cabe {
                    return trampa(tr!("pide datos imposibles", "asks for impossible data"));
                }
                let puede = !self.lo_ahogo.load(SeqCst)
                    && candado(&self.t.selector).as_ref().is_some_and(|s| s.puede_servir(p.pieza));
                if puede && self.en_cola.load(SeqCst) < 500 {
                    self.en_cola.fetch_add(1, SeqCst);
                    let _ = self.tx.send(Salida::Bloque(p));
                }
            }
            7 => self.bloque(u32_en(c, 0)?, u32_en(c, 4)?, &c[8..])?,
            20 if !c.is_empty() => match c[0] {
                0 => self.extensiones(&c[1..])?,
                NUESTRO_META => self.metadatos(&c[1..])?,
                NUESTRO_PEX => self.pex(&c[1..]),
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }

    fn bloque(&mut self, pieza: usize, desde: usize, d: &[u8]) -> R<()> {
        let Some(meta) = self.t.meta.get().cloned() else { return trampa(tr!("envía datos sin pedirlos", "sends data nobody asked for")) };
        let p = Pedido { pieza, desde, largo: d.len() };
        let valido = pieza < meta.piezas()
            && desde % BLOQUE == 0
            && desde < meta.largo_de(pieza)
            && d.len() == BLOQUE.min(meta.largo_de(pieza) - desde);
        if !valido {
            return trampa(tr!("envía un bloque que nadie pidió", "sends a block nobody asked for"));
        }
        match self.pendientes.iter().position(|x| *x == p) {
            Some(i) => {
                self.pendientes.swap_remove(i);
            }
            None => {
                // Puede llegar tarde algo que ya cancelamos; si abusa, fuera.
                self.sobrantes += 1;
                if self.sobrantes > 2000 {
                    return adios(tr!("envía demasiado sin pedirlo", "sends too much unrequested data"));
                }
            }
        }
        self.ultimo_bloque = Instant::now();
        self.t.bajado.fetch_add(d.len() as u64, SeqCst);
        self.ficha.bajado.fetch_add(d.len() as u64, SeqCst);
        self.ventana.1 += d.len() as u64;

        let r = match candado(&self.t.selector).as_mut() {
            Some(s) => s.recibir(self.id, &p, d),
            None => return Ok(()),
        };
        if let Recibo::Completa { datos, autores } = r {
            self.pieza_completa(&meta, pieza, &datos, &autores);
        }
        Ok(())
    }

    fn pieza_completa(&mut self, meta: &Meta, p: usize, datos: &[u8], autores: &[u64]) {
        let t = &self.t;
        if sha1(datos) != meta.huellas[p] {
            t.anotar(|| tr!("pieza {p} corrupta; se descarta y se vuelve a pedir", "piece {p} corrupt; discarded and requested again"));
            if let Some(s) = candado(&t.selector).as_mut() {
                s.rechazar(p, autores.len() > 1);
            }
            return t.culpar(autores);
        }
        let disco = t.disco.get().expect("hay selector sin disco");
        if let Err(e) = disco.escribir(p, datos) {
            return t.fallar(tr!("No se pudo escribir en disco: {e}", "Couldn't write to disk: {e}"));
        }
        let completos = candado(&t.selector).as_mut().map(|s| s.aceptar(p)).unwrap_or_default();
        for i in completos {
            if disco.querido[i] && !meta.archivos[i].relleno && !disco.terminado(i) {
                if let Err(e) = disco.finalizar(i) {
                    return t.fallar(tr!("No se pudo guardar el archivo: {e}", "Couldn't save the file: {e}"));
                }
            }
        }
    }

    // ---- Extensiones ------------------------------------------------------

    fn extensiones(&mut self, d: &[u8]) -> R<()> {
        let Ok((v, _)) = decodificar(d) else { return trampa(tr!("saludo extendido ilegible", "unreadable extended handshake")) };
        if let Some(n) = v.get("v").and_then(Valor::bytes) {
            let n: String = String::from_utf8_lossy(n).chars().filter(|c| !c.is_control()).take(40).collect();
            if !n.is_empty() {
                *candado(&self.ficha.cliente) = n;
            }
        }
        if let Some(i) = v.get("m").and_then(|m| m.get("ut_metadata")).and_then(Valor::entero) {
            self.id_meta = u8::try_from(i).unwrap_or(0);
        }
        if let Some(q) = v.get("reqq").and_then(Valor::entero) {
            self.max_pedidos = q.clamp(1, 500) as usize;
        }
        if let Some(n) = v.get("metadata_size").and_then(Valor::entero) {
            let n = usize::try_from(n).unwrap_or(0);
            if self.largo_meta == 0 && n > 0 && n <= MAX_METADATOS {
                self.largo_meta = n;
                self.trozos_meta = vec![None; n.div_ceil(BLOQUE)];
            }
        }
        Ok(())
    }

    fn metadatos(&mut self, d: &[u8]) -> R<()> {
        let Ok((v, n)) = decodificar(d) else { return trampa(tr!("metadatos ilegibles", "unreadable metadata")) };
        let campo = |k| v.get(k).and_then(Valor::entero);
        let Some(i) = campo("piece").and_then(|x| usize::try_from(x).ok()) else { return Ok(()) };
        match campo("msg_type") {
            Some(0) if self.id_meta != 0 => {
                let r = |t: i64| vec![("msg_type", Valor::Entero(t)), ("piece", Valor::Entero(i as i64))];
                match self.t.meta.get().cloned() {
                    Some(m) if i < m.crudo.len().div_ceil(BLOQUE) && self.t.cfg.compartir => {
                        let mut q = r(1);
                        q.push(("total_size", Valor::Entero(m.crudo.len() as i64)));
                        let trozo = &m.crudo[i * BLOQUE..m.crudo.len().min((i + 1) * BLOQUE)];
                        self.mandar_ext(self.id_meta, &dicc(q), trozo);
                    }
                    _ => self.mandar_ext(self.id_meta, &dicc(r(2)), &[]),
                }
            }
            Some(1) if self.t.meta.get().is_none() && i < self.trozos_meta.len() => {
                let trozo = &d[n..];
                if trozo.len() != BLOQUE.min(self.largo_meta - i * BLOQUE) {
                    return trampa(tr!("metadatos con tamaño falso", "metadata with a false size"));
                }
                self.trozos_meta[i] = Some(trozo.to_vec());
                if self.trozos_meta.iter().all(Option::is_some) {
                    let todo: Vec<u8> = self.trozos_meta.drain(..).flatten().flatten().collect();
                    if sha1(&todo) != self.t.magnet.info_hash {
                        return trampa(tr!("metadatos falsos", "fake metadata"));
                    }
                    self.t.anotar(|| tr!("{}: entregó los metadatos", "{}: delivered the metadata", self.ficha.dir));
                    self.t.metadatos_recibidos(&todo);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Un peer nos cuenta qué otros peers conoce.
    fn pex(&mut self, d: &[u8]) {
        if self.t.meta.get().is_some_and(|m| m.privado)
            || self.ultimo_pex.is_some_and(|t| t.elapsed() < Duration::from_secs(20))
        {
            return;
        }
        self.ultimo_pex = Some(Instant::now());
        if let Ok((v, _)) = decodificar(d) {
            let b = |k| v.get(k).and_then(Valor::bytes).unwrap_or(b"");
            let l = peers_v4(b("added")).into_iter().take(100).chain(peers_v6(b("added6")).into_iter().take(100));
            self.t.agregar_peers(l);
        }
    }

    // ---- Mantenimiento ----------------------------------------------------

    fn soltar(&mut self) {
        if let Some(s) = candado(&self.t.selector).as_mut() {
            s.liberar(self.id, &self.pendientes);
        }
        self.pendientes.clear();
    }

    fn quitar_ranura(&mut self) {
        if self.con_ranura.take().is_some() {
            self.t.ranuras.fetch_sub(1, SeqCst);
            self.lo_ahogo.store(true, SeqCst);
            self.mandar(0, &[]);
        }
        if std::mem::take(&mut self.espero_ranura) {
            self.t.esperando.fetch_sub(1, SeqCst);
        }
    }

    fn mantener(&mut self) -> R<()> {
        let t = self.t.clone();
        if t.meta.get().is_none() {
            return self.pedir_metadatos();
        }
        let completo = self.repasar()?;
        let mut sel = candado(&t.selector);
        let Some(s) = sel.as_mut() else { return Ok(()) };
        if !self.inscrito {
            self.inscribir(s)?;
        }
        if t.cfg.compartir && self.anunciadas < s.anunciables.len() {
            let nuevas = s.anunciables[self.anunciadas..].to_vec();
            self.anunciadas = s.anunciables.len();
            for p in nuevas {
                self.mandar(4, &p.to_be_bytes());
            }
        }
        if completo || self.me_ahoga || !self.interesado {
            return Ok(());
        }
        // Se repone la cola de pedidos cuando baja a la mitad.
        if self.pendientes.len() <= self.objetivo / 2 {
            let nuevos = s.elegir(
                self.id,
                &self.bits,
                self.objetivo - self.pendientes.len(),
                self.ficha.bajado.load(SeqCst) > 0,
            );
            drop(sel);
            if self.pendientes.is_empty() && !nuevos.is_empty() {
                self.ultimo_bloque = Instant::now();
            }
            for p in &nuevos {
                self.mandar_pedido(6, p);
            }
            self.pendientes.extend(nuevos);
        }
        Ok(())
    }

    fn inscribir(&mut self, s: &mut Selector) -> R<()> {
        let n = s.estado.len().div_ceil(8);
        if self.bits.len() > n {
            return trampa(tr!("anuncia más piezas de las que hay", "announces more pieces than there are"));
        }
        self.bits.resize(n, 0);
        s.contar(&self.bits, true);
        self.inscrito = true;
        Ok(())
    }

    fn pedir_metadatos(&mut self) -> R<()> {
        let esperando = self.inicio.elapsed();
        if self.id_meta != 0 && self.largo_meta > 0 {
            let toca = self.meta_pedida.map_or(true, |t| t.elapsed() > Duration::from_secs(15));
            if toca && esperando < Duration::from_secs(60) {
                self.meta_pedida = Some(Instant::now());
                let faltan: Vec<usize> =
                    (0..self.trozos_meta.len()).filter(|&i| self.trozos_meta[i].is_none()).collect();
                for i in faltan {
                    let v = dicc(vec![("msg_type", Valor::Entero(0)), ("piece", Valor::Entero(i as i64))]);
                    self.mandar_ext(self.id_meta, &v, &[]);
                }
            }
        } else if esperando > Duration::from_secs(20) {
            return adios(tr!("no tiene los metadatos", "doesn't have the metadata"));
        }
        if esperando > Duration::from_secs(90) {
            return adios(tr!("no entrega los metadatos", "doesn't deliver the metadata"));
        }
        Ok(())
    }

    /// Tareas de una vez por segundo. Devuelve si ya no queda nada por bajar.
    fn repasar(&mut self) -> R<bool> {
        let t = self.t.clone();
        let mut cancelar = Vec::new();
        let (interesa, completo, lo_tiene_todo) = {
            let sel = candado(&t.selector);
            let Some(s) = sel.as_ref() else { return Ok(true) };
            if self.repaso.elapsed() < Duration::from_secs(1) && self.inscrito && s.pendientes > 0 {
                return Ok(false);
            }
            self.pendientes.retain(|p| {
                let falta = s.hace_falta(p);
                if !falta {
                    cancelar.push(*p);
                }
                falta
            });
            (s.interesa(&self.bits), s.pendientes == 0, (0..s.estado.len()).all(|p| tiene(&self.bits, p)))
        };
        self.repaso = Instant::now();
        for p in &cancelar {
            self.mandar_pedido(8, p);
        }
        if completo && (lo_tiene_todo || !t.cfg.sembrar) {
            return adios(tr!("ya no queda nada que intercambiar", "nothing left to exchange"));
        }
        if interesa != self.interesado {
            self.interesado = interesa;
            self.mandar(if interesa { 2 } else { 3 }, &[]);
        }

        // Cuántos bloques conviene tener pedidos: unos 3 segundos de tráfico.
        let dt = self.ventana.0.elapsed();
        if dt >= Duration::from_secs(1) {
            let v = (self.ventana.1 as f64 / dt.as_secs_f64()) as u64;
            self.ficha.velocidad.store((self.ficha.velocidad.load(SeqCst) + v) / 2, SeqCst);
            self.ventana = (Instant::now(), 0);
            if v > 0 {
                self.objetivo = (v as usize * 3 / BLOQUE + 8).max(self.objetivo * 3 / 4).clamp(4, self.max_pedidos);
            }
        }
        if !self.pendientes.is_empty() {
            let quieto = self.ultimo_bloque.elapsed();
            if quieto > Duration::from_secs(60) {
                return adios(tr!("dejó de enviar", "stopped sending"));
            }
            if quieto > Duration::from_secs(15) && self.objetivo > 1 {
                self.soltar(); // que lo intente otro
                self.objetivo = 1;
            }
        }

        // Subida: ocho plazas que rotan cada minuto si hay cola.
        if t.cfg.compartir && self.le_intereso && self.con_ranura.is_none() {
            let libre = t.ranuras.fetch_add(1, SeqCst) < RANURAS;
            if !libre {
                t.ranuras.fetch_sub(1, SeqCst);
            }
            if libre {
                self.con_ranura = Some(Instant::now());
                self.lo_ahogo.store(false, SeqCst);
                self.mandar(1, &[]);
                if std::mem::take(&mut self.espero_ranura) {
                    t.esperando.fetch_sub(1, SeqCst);
                }
            } else if !self.espero_ranura {
                self.espero_ranura = true;
                t.esperando.fetch_add(1, SeqCst);
            }
        } else if self.con_ranura.is_some_and(|d| d.elapsed() > Duration::from_secs(60))
            && t.esperando.load(SeqCst) > 0
            && self.ultimo_bloque.elapsed() > Duration::from_secs(30)
        {
            self.quitar_ranura();
        }

        if interesa || self.le_intereso {
            self.sin_utilidad = None;
        } else if self.sin_utilidad.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(90) {
            return adios(tr!("ninguno necesita nada del otro", "neither needs anything from the other"));
        }
        if self.ultimo_recibido.elapsed() > Duration::from_secs(150) {
            return adios(tr!("silencio", "silence"));
        }
        if self.ultimo_enviado.elapsed() > Duration::from_secs(90) {
            let _ = self.tx.send(Salida::Bytes(vec![0; 4]));
            self.ultimo_enviado = Instant::now();
        }
        Ok(completo)
    }
}
