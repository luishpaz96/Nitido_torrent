//! Un torrent de principio a fin: conseguir metadatos, dejar elegir archivos,
//! revisar el disco, repartir el trabajo entre peers y cerrar limpiamente.

use crate::idioma::Texto;
use crate::tr;
use crate::conexion::{self, Ficha};
use crate::dht::Dht;
use crate::disco::Disco;
use crate::magnet::Magnet;
use crate::meta::Meta;
use crate::red::{admisible, aleatorio, candado, dado};
use crate::selector::Selector;
use crate::trackers::{anunciar, Anuncio, Evento};
use std::collections::HashMap;
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

pub struct Config {
    pub carpeta: PathBuf,
    pub max_peers: usize,
    /// Bytes por segundo; `None` = sin límite.
    pub limite_subida: Option<u64>,
    /// Subir piezas a otros mientras se descarga.
    pub compartir: bool,
    /// Seguir compartiendo después de terminar.
    pub sembrar: bool,
    pub usar_dht: bool,
    /// Sólo si se pide se abre un puerto para conexiones entrantes.
    pub puerto: Option<u16>,
    pub permitir_local: bool,
    pub dht_nodos: Vec<String>,
    pub verboso: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fase {
    Metadatos,
    Elegir,
    Verificando,
    Descargando,
    Completo,
    Error,
}

#[derive(Default)]
struct Candidato {
    intentos: u32,
    proximo: Option<Instant>,
    conectado: bool,
    vetado: bool,
}

pub struct Tracker {
    pub url: String,
    pub estado: Mutex<Texto>,
}

pub struct Torrent {
    pub cfg: Arc<Config>,
    dht: Option<Arc<Dht>>,
    pub magnet: Magnet,
    pub peer_id: [u8; 20],
    pub meta: OnceLock<Arc<Meta>>,
    fase: Mutex<Fase>,
    error: Mutex<Texto>,
    eleccion: Mutex<Option<Vec<bool>>>,
    pub disco: OnceLock<Arc<Disco>>,
    pub selector: Mutex<Option<Selector>>,
    detenido: AtomicBool,
    pub pausado: AtomicBool,
    pub subido: AtomicU64,
    pub bajado: AtomicU64,
    velocidad: Mutex<(f64, f64)>,
    agenda: Mutex<HashMap<SocketAddr, Candidato>>,
    pub peers: Mutex<HashMap<u64, Arc<Ficha>>>,
    pub trackers: Vec<Tracker>,
    pub dht_estado: Mutex<Texto>,
    pub ranuras: AtomicUsize,
    pub esperando: AtomicUsize,
    cubo: Mutex<(f64, Instant)>,
    pub revisadas: AtomicUsize,
    despedidas: AtomicUsize,
    siguiente_id: AtomicU64,
    /// Cuántos torrents están conectándose ahora, contando éste.
    activos: Arc<AtomicUsize>,
}

pub const RANURAS: usize = 8;

/// Tope de conexiones entre todos los torrents. Con «bajar todo» puede haber
/// decenas a la vez, y muchos routers domésticos se ahogan con miles.
const MAX_CONEXIONES: usize = 240;

impl Torrent {
    /// `eleccion`: qué archivos bajar; `None` deja el torrent esperando a que se elija.
    fn iniciar(
        cfg: Arc<Config>, dht: Option<Arc<Dht>>, activos: Arc<AtomicUsize>, magnet: Magnet, meta: Option<Meta>,
    ) -> Arc<Torrent> {
        let mut peer_id = *b"-NI0100-000000000000";
        for (d, a) in peer_id[8..].iter_mut().zip(aleatorio::<12>()) {
            *d = b'a' + a % 26;
        }
        let trackers = magnet
            .trackers
            .iter()
            .map(|u| Tracker { url: u.clone(), estado: Mutex::new(tr!("en espera", "waiting")) })
            .collect();
        let t = Arc::new(Torrent {
            cfg,
            dht,
            magnet,
            peer_id,
            meta: OnceLock::new(),
            fase: Mutex::new(Fase::Metadatos),
            error: Mutex::default(),
            eleccion: Mutex::default(),
            disco: OnceLock::new(),
            selector: Mutex::default(),
            detenido: AtomicBool::new(false),
            pausado: AtomicBool::new(false),
            subido: AtomicU64::new(0),
            bajado: AtomicU64::new(0),
            velocidad: Mutex::default(),
            agenda: Mutex::default(),
            peers: Mutex::default(),
            trackers,
            dht_estado: Mutex::new(tr!("en espera", "waiting")),
            ranuras: AtomicUsize::new(0),
            esperando: AtomicUsize::new(0),
            cubo: Mutex::new((0.0, Instant::now())),
            revisadas: AtomicUsize::new(0),
            despedidas: AtomicUsize::new(0),
            siguiente_id: AtomicU64::new(1),
            activos,
        });
        if let Some(m) = meta {
            t.fijar_meta(m);
        }
        for i in 0..t.trackers.len() {
            let t = t.clone();
            thread::spawn(move || t.hilo_tracker(i));
        }
        if t.dht.is_some() {
            let t = t.clone();
            thread::spawn(move || t.hilo_dht());
        }
        let g = t.clone();
        thread::spawn(move || g.gestor());
        t
    }

    // ---- Estado -----------------------------------------------------------

    pub fn fase(&self) -> Fase {
        *candado(&self.fase)
    }

    fn pasar_a(&self, f: Fase) {
        let mut g = candado(&self.fase);
        if *g != Fase::Error {
            *g = f;
        }
    }

    pub fn error(&self) -> Texto {
        candado(&self.error).clone()
    }

    pub fn fallar(&self, motivo: Texto) {
        *candado(&self.error) = motivo;
        *candado(&self.fase) = Fase::Error;
    }

    pub fn nombre(&self) -> String {
        match (self.meta.get(), &self.magnet.nombre) {
            (Some(m), _) => m.nombre.clone(),
            (None, Some(n)) => n.clone(),
            _ => tr!("Torrent sin nombre", "Unnamed torrent").to_string(),
        }
    }

    pub fn detenido(&self) -> bool {
        self.detenido.load(SeqCst)
    }

    pub fn detener(&self) {
        self.detenido.store(true, SeqCst);
    }

    /// Espera (poco) a que los trackers sepan que nos vamos.
    pub fn esperar_despedidas(&self, max: Duration) {
        let t0 = Instant::now();
        while self.despedidas.load(SeqCst) < self.trackers.len() && t0.elapsed() < max {
            thread::sleep(Duration::from_millis(30));
        }
    }

    /// Sólo hay conexiones cuando sirven para algo.
    pub fn activo(&self) -> bool {
        !self.detenido()
            && !self.pausado.load(SeqCst)
            && match self.fase() {
                Fase::Metadatos | Fase::Descargando => true,
                Fase::Completo => self.cfg.sembrar,
                _ => false,
            }
    }

    pub fn velocidad(&self) -> (f64, f64) {
        *candado(&self.velocidad)
    }

    pub fn conectados(&self) -> usize {
        candado(&self.peers).values().filter(|f| f.conectado.load(SeqCst)).count()
    }

    pub fn conocidos(&self) -> usize {
        candado(&self.agenda).len()
    }

    pub fn anotar<T: std::fmt::Display>(&self, texto: impl FnOnce() -> T) {
        if self.cfg.verboso {
            eprintln!("  {}", texto());
        }
    }

    /// (hechos, por bajar) en bytes.
    pub fn avance(&self) -> (u64, u64) {
        if let Some(s) = candado(&self.selector).as_ref() {
            return s.avance();
        }
        (0, self.meta.get().map_or(0, |m| m.total))
    }

    pub fn elegir(&self, querido: Vec<bool>) -> Result<(), Texto> {
        let m = self.meta.get().ok_or_else(|| tr!("todavía no se conoce la lista de archivos", "the file list isn't known yet"))?;
        if self.fase() != Fase::Elegir {
            return Err(tr!("la descarga ya empezó", "the download has already started"));
        }
        if querido.len() != m.archivos.len() || !querido.iter().any(|q| *q) {
            return Err(tr!("elige al menos un archivo", "choose at least one file"));
        }
        *candado(&self.eleccion) = Some(querido);
        Ok(())
    }

    // ---- Metadatos --------------------------------------------------------

    fn fijar_meta(&self, m: Meta) {
        if self.meta.set(Arc::new(m)).is_ok() {
            self.pasar_a(Fase::Elegir);
        }
    }

    /// Llegaron de un peer y su SHA-1 ya coincide con el del magnet.
    pub fn metadatos_recibidos(&self, crudo: &[u8]) {
        match Meta::de_info(crudo) {
            Ok(m) => self.fijar_meta(m),
            Err(e) => self.fallar(tr!("Este torrent está mal hecho: {e}", "This torrent is malformed: {e}")),
        }
    }

    // ---- Agenda de peers --------------------------------------------------

    pub fn agregar_peers(&self, nuevos: impl IntoIterator<Item = SocketAddr>) -> usize {
        let mut a = candado(&self.agenda);
        let antes = a.len();
        for d in nuevos {
            if a.len() < 3000 && admisible(&d, self.cfg.permitir_local) {
                a.entry(d).or_default();
            }
        }
        a.len() - antes
    }

    fn proximo_peer(&self) -> Option<SocketAddr> {
        let ahora = Instant::now();
        let mut a = candado(&self.agenda);
        let mut mejor: Option<(u32, usize, SocketAddr)> = None;
        for (d, c) in a.iter().filter(|(_, c)| !c.conectado && !c.vetado && c.proximo.map_or(true, |p| p <= ahora)) {
            let x = (c.intentos, dado(1 << 20), *d);
            if mejor.map_or(true, |m| (x.0, x.1) < (m.0, m.1)) {
                mejor = Some(x);
            }
        }
        let d = mejor?.2;
        a.get_mut(&d)?.conectado = true;
        Some(d)
    }

    pub fn peer_termino(&self, d: SocketAddr, util: bool, vetar: bool) {
        let activo = self.activo();
        if let Some(c) = candado(&self.agenda).get_mut(&d) {
            c.conectado = false;
            c.vetado |= vetar;
            c.intentos = if util { 0 } else { c.intentos + 1 };
            // Si cortamos nosotros (pausa, elegir archivos) se puede volver ya.
            let espera = if !activo { 0 } else { (10u64 << c.intentos.min(6)).min(600) };
            c.proximo = Some(Instant::now() + Duration::from_secs(espera));
        }
    }

    /// Una pieza llegó corrupta. Sólo se veta si la mandó entera un mismo peer;
    /// si no, `Selector` la repite con uno solo y entonces se sabrá.
    pub fn culpar(&self, autores: &[u64]) {
        let [autor] = autores else { return };
        if let Some(f) = candado(&self.peers).get(autor) {
            candado(&self.agenda).entry(f.dir).or_default().vetado = true;
            f.vetado.store(true, SeqCst);
            self.anotar(|| tr!("{} vetado: envió datos corruptos", "{} banned: sent corrupt data", f.dir));
        }
    }

    pub fn alta(&self, dir: SocketAddr) -> (u64, Arc<Ficha>) {
        let id = self.siguiente_id.fetch_add(1, SeqCst);
        let f = Arc::new(Ficha::nueva(dir));
        candado(&self.peers).insert(id, f.clone());
        (id, f)
    }

    /// Espera lo necesario para respetar el límite de subida.
    pub fn turno_de_subida(&self, bytes: usize) {
        let Some(lim) = self.cfg.limite_subida else { return };
        let espera = {
            let mut c = candado(&self.cubo);
            let ahora = Instant::now();
            c.0 = (c.0 - ahora.duration_since(c.1).as_secs_f64() * lim as f64).max(0.0) + bytes as f64;
            c.1 = ahora;
            c.0 / lim as f64
        };
        let hasta = Instant::now() + Duration::from_secs_f64(espera.min(60.0));
        while Instant::now() < hasta && self.activo() {
            thread::sleep(Duration::from_millis(50).min(hasta - Instant::now().min(hasta)));
        }
    }

    // ---- Hilos ------------------------------------------------------------

    fn gestor(self: Arc<Self>) {
        let mut marca = (Instant::now(), 0u64, 0u64);
        let mut cuento = false; // si este torrent está sumado en `activos`
        while !self.detenido() {
            thread::sleep(Duration::from_millis(100));
            let dt = marca.0.elapsed().as_secs_f64();
            if dt >= 1.0 {
                let (b, s) = (self.bajado.load(SeqCst), self.subido.load(SeqCst));
                let mut v = candado(&self.velocidad);
                v.0 = v.0 * 0.6 + 0.4 * (b - marca.1) as f64 / dt;
                v.1 = v.1 * 0.6 + 0.4 * (s - marca.2) as f64 / dt;
                marca = (Instant::now(), b, s);
            }
            if self.fase() == Fase::Elegir {
                let e = candado(&self.eleccion).take();
                if let Some(querido) = e {
                    self.preparar(querido);
                }
            }
            if self.fase() == Fase::Descargando && self.disco.get().is_some_and(|d| d.todo_terminado()) {
                self.pasar_a(Fase::Completo);
            }
            let activo = self.activo();
            if activo != cuento {
                cuento = activo;
                if activo { self.activos.fetch_add(1, SeqCst) } else { self.activos.fetch_sub(1, SeqCst) };
            }
            if !activo {
                continue;
            }
            let mi_parte = (MAX_CONEXIONES / self.activos.load(SeqCst).max(1)).clamp(6, self.cfg.max_peers.max(6));
            for _ in 0..10 {
                if candado(&self.peers).len() >= mi_parte.min(self.cfg.max_peers) {
                    break;
                }
                let Some(d) = self.proximo_peer() else { break };
                let (id, ficha) = self.alta(d);
                let t = self.clone();
                if thread::Builder::new().spawn(move || conexion::saliente(t, d, id, ficha)).is_err() {
                    candado(&self.peers).remove(&id);
                    self.peer_termino(d, false, false);
                    break;
                }
            }
        }
        if cuento {
            self.activos.fetch_sub(1, SeqCst);
        }
    }

    /// Revisa lo que ya hay en disco y deja listo el reparto de piezas.
    fn preparar(&self, querido: Vec<bool>) {
        self.pasar_a(Fase::Verificando);
        let meta = self.meta.get().unwrap().clone();
        let disco = Arc::new(Disco::nuevo(self.cfg.carpeta.clone(), meta.clone(), querido));
        let r = disco.revisar(|p| {
            self.revisadas.store(p, SeqCst);
            !self.detenido()
        });
        let r = match r {
            Ok(r) => r,
            Err(e) => return self.fallar(e),
        };
        let sel = Selector::nuevo(meta.clone(), &disco.querido, &r.lista, &r.servible);
        // Archivos completos que se quedaron con el nombre provisional.
        for i in 0..meta.archivos.len() {
            let entero = meta.piezas_de(i).all(|p| r.lista[p]);
            if disco.querido[i] && !meta.archivos[i].relleno && !disco.terminado(i) && entero {
                if let Err(e) = disco.finalizar(i) {
                    return self.fallar(tr!("No se pudo guardar el archivo: {e}", "Couldn't save the file: {e}"));
                }
            }
        }
        *candado(&self.selector) = Some(sel);
        let _ = self.disco.set(disco);
        self.pasar_a(Fase::Descargando);
    }

    fn hilo_tracker(self: Arc<Self>, i: usize) {
        let tr = &self.trackers[i];
        let di = |s: Texto| *candado(&tr.estado) = s;
        let mut presente = false;
        let mut avisado = false; // ya dijimos «completado»
        let mut fallos = 0u32;
        let mut proximo = Instant::now();
        let mandar = |ev: Evento, despedida: bool| {
            let (hechos, total) = self.avance();
            let a = Anuncio {
                info_hash: self.magnet.info_hash,
                peer_id: self.peer_id,
                bajado: self.bajado.load(SeqCst),
                subido: self.subido.load(SeqCst),
                faltan: if self.meta.get().is_some() { total - hechos } else { 16384 },
                evento: ev,
                puerto: self.cfg.puerto.unwrap_or(51413),
                despedida,
            };
            anunciar(&tr.url, &a, self.cfg.permitir_local, &|| self.activo())
        };
        loop {
            if !self.activo() {
                let fuera = self.detenido() || self.pausado.load(SeqCst) || self.fase() == Fase::Completo;
                if presente && fuera {
                    if self.fase() == Fase::Completo && !avisado && self.bajado.load(SeqCst) > 0 {
                        avisado = true;
                        let _ = mandar(Evento::Completado, true);
                    }
                    let _ = mandar(Evento::Detenido, true);
                    presente = false;
                    proximo = Instant::now();
                    di(tr!("avisado de que nos fuimos", "told that we left"));
                }
                if self.detenido() {
                    self.despedidas.fetch_add(1, SeqCst);
                    return;
                }
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            let completo = self.fase() == Fase::Completo;
            let recien = completo && presente && !avisado && self.bajado.load(SeqCst) > 0;
            if Instant::now() < proximo && !recien {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            di(tr!("preguntando…", "asking…"));
            let ev = if recien { Evento::Completado } else if presente { Evento::Nada } else { Evento::Empezado };
            match mandar(ev, false) {
                Ok(r) => {
                    avisado |= recien;
                    presente = true;
                    fallos = 0;
                    let n = self.agregar_peers(r.peers.iter().copied());
                    di(match r.peers.len() {
                        0 => tr!("respondió, pero sin peers", "answered, but with no peers"),
                        1 => tr!("respondió con 1 peer", "answered with 1 peer"),
                        n => tr!("respondió con {n} peers", "answered with {n} peers"),
                    });
                    self.anotar(|| tr!("{}: {} peers ({n} nuevos)", "{}: {} peers ({n} new)", tr.url, r.peers.len()));
                    proximo = Instant::now() + r.cada.clamp(Duration::from_secs(60), Duration::from_secs(1800));
                }
                Err(e) => {
                    self.anotar(|| format!("{}: {e}", tr.url));
                    di(e);
                    proximo = Instant::now() + Duration::from_secs((30u64 << fallos.min(5)).min(900));
                    fallos += 1;
                }
            }
        }
    }

    fn hilo_dht(self: Arc<Self>) {
        let dht = self.dht.clone().unwrap();
        let di = |s: Texto| *candado(&self.dht_estado) = s;
        while !self.detenido() {
            if self.meta.get().is_some_and(|m| m.privado) {
                return di(tr!("desactivada: el torrent es privado", "off: this torrent is private"));
            }
            if !self.activo() {
                thread::sleep(Duration::from_millis(200));
                continue;
            }
            di(tr!("buscando…", "searching…"));
            let mut hallados = 0;
            let nodos = dht.buscar(&self.magnet.info_hash, &|| self.activo(), &mut |p| {
                hallados += p.len();
                self.agregar_peers(p);
            });
            di(if nodos == 0 { tr!("no responde", "not responding") } else { tr!("{nodos} nodos respondieron, {hallados} peers", "{nodos} nodes answered, {hallados} peers") });
            self.anotar(|| tr!("DHT: {nodos} nodos, {hallados} peers", "DHT: {nodos} nodes, {hallados} peers"));
            let espera = if self.conocidos() < 10 { 30 } else { 300 };
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(espera) && !self.detenido() {
                thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

/// Todos los torrents abiertos y lo que comparten.
pub struct Sesion {
    pub cfg: Arc<Config>,
    dht: Option<Arc<Dht>>,
    pub torrents: Mutex<Vec<Arc<Torrent>>>,
    activos: Arc<AtomicUsize>,
}

impl Sesion {
    pub fn nueva(cfg: Config) -> Result<Arc<Sesion>, Texto> {
        let cfg = Arc::new(cfg);
        let dht = cfg.usar_dht.then(|| Arc::new(Dht::nuevo(cfg.dht_nodos.clone(), cfg.permitir_local)));
        let s = Arc::new(Sesion { cfg: cfg.clone(), dht, torrents: Mutex::default(), activos: Arc::default() });
        if let Some(p) = cfg.puerto {
            let l = TcpListener::bind(("0.0.0.0", p)).map_err(|e| tr!("no se pudo abrir el puerto {p}: {e}", "couldn't open port {p}: {e}"))?;
            let s = s.clone();
            thread::spawn(move || {
                let abiertas = Arc::new(AtomicUsize::new(0));
                for c in l.incoming().flatten() {
                    if abiertas.fetch_add(1, SeqCst) > 100 {
                        abiertas.fetch_sub(1, SeqCst);
                        continue;
                    }
                    let (s, abiertas) = (s.clone(), abiertas.clone());
                    thread::spawn(move || {
                        conexion::entrante(&s, c);
                        abiertas.fetch_sub(1, SeqCst);
                    });
                }
            });
        }
        Ok(s)
    }

    pub fn buscar(&self, info_hash: &[u8]) -> Option<Arc<Torrent>> {
        candado(&self.torrents).iter().find(|t| t.magnet.info_hash == info_hash).cloned()
    }

    pub fn agregar(&self, m: Magnet, meta: Option<Meta>) -> Result<Arc<Torrent>, Texto> {
        let mut l = candado(&self.torrents);
        if l.iter().any(|t| t.magnet.info_hash == m.info_hash) {
            return Err(tr!("ese torrent ya está en la lista", "that torrent is already in the list"));
        }
        let t = Torrent::iniciar(self.cfg.clone(), self.dht.clone(), self.activos.clone(), m, meta);
        l.push(t.clone());
        Ok(t)
    }

    pub fn quitar(&self, info_hash: &[u8]) {
        candado(&self.torrents).retain(|t| {
            let fuera = t.magnet.info_hash == info_hash;
            if fuera {
                t.detener();
            }
            !fuera
        });
    }

    pub fn cerrar(&self) {
        let l = candado(&self.torrents).clone();
        l.iter().for_each(|t| t.detener());
        let t0 = Instant::now();
        for t in &l {
            t.esperar_despedidas(Duration::from_secs(3).saturating_sub(t0.elapsed()));
        }
    }
}
