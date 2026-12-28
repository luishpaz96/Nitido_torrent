//! La interfaz: una página que sólo se sirve a este mismo equipo.
//!
//! Tres cerrojos evitan que otra página web abierta en tu navegador la maneje:
//!   1. escucha únicamente en 127.0.0.1;
//!   2. exige que la cabecera Host sea la suya (contra «DNS rebinding»);
//!   3. cada petición debe llevar una clave aleatoria nueva en cada arranque.

use crate::asociar;
use crate::guardado::{leer_eleccion, Guardado};
use crate::magnet::Magnet;
use crate::meta::{es_peligroso, Meta};
use crate::red::{aleatorio, candado, de_hex, hex};
use crate::torrent::{Fase, Sesion, Torrent};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const PAGINA: &str = include_str!("interfaz.html");
const MAX_CUERPO: usize = 20 << 20;

struct Peticion {
    metodo: String,
    ruta: String,
    parametros: Vec<(String, String)>,
    host: String,
    clave: String,
    cuerpo: Vec<u8>,
}

/// Una ventana de Nítido que ya está abierta con la misma carpeta.
///
/// Su puerto y su clave quedan anotados en `.nitido/sesion` mientras funciona,
/// para que un clic en un magnet llegue a ella en vez de abrir otra copia.
pub struct Abierta {
    puerto: u16,
    clave: String,
}

fn archivo_de_sesion(carpeta: &Path) -> PathBuf {
    carpeta.join(".nitido").join("sesion")
}

fn direccion(puerto: u16, clave: &str) -> String {
    // Lo que va tras «#» no sale del navegador ni queda en registros.
    format!("http://127.0.0.1:{puerto}/#{clave}")
}

impl Abierta {
    pub fn buscar(carpeta: &Path) -> Option<Abierta> {
        let s = std::fs::read_to_string(archivo_de_sesion(carpeta)).ok()?;
        let (p, c) = s.trim().split_once(' ')?;
        let a = Abierta { puerto: p.parse().ok()?, clave: c.to_string() };
        // Pudo cerrarse de golpe y dejar la nota: se comprueba que responda.
        (a.clave.bytes().all(|b| b.is_ascii_hexdigit()) && a.pedir("GET", "/api/estado", "")?.0).then_some(a)
    }

    fn pedir(&self, metodo: &str, ruta: &str, cuerpo: &str) -> Option<(bool, String)> {
        let d = SocketAddr::from(([127, 0, 0, 1], self.puerto));
        let mut s = TcpStream::connect_timeout(&d, Duration::from_secs(2)).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        write!(
            s,
            "{metodo} {ruta} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Nitido: {}\r\nContent-Length: {}\r\n\r\n{cuerpo}",
            self.puerto,
            self.clave,
            cuerpo.len()
        )
        .ok()?;
        let mut r = Vec::new();
        s.take(4 << 20).read_to_end(&mut r).ok()?;
        let r = String::from_utf8_lossy(&r).into_owned();
        Some((r.starts_with("HTTP/1.1 200 "), r))
    }

    pub fn mostrar(&self, magnet: Option<&Magnet>, navegador: bool) {
        if let Some(m) = magnet {
            // Si ya estaba en la lista no pasa nada: se verá al abrir la página.
            let _ = self.pedir("POST", "/api/agregar", &m.escribir());
        }
        println!("Nítido ya estaba abierto: {}", direccion(self.puerto, &self.clave));
        if navegador {
            abrir_con_el_sistema(&direccion(self.puerto, &self.clave));
        }
    }
}

fn anotar_sesion(carpeta: &Path, puerto: u16, clave: &str) -> std::io::Result<()> {
    let a = archivo_de_sesion(carpeta);
    std::fs::create_dir_all(a.parent().unwrap())?;
    let _ = std::fs::remove_file(&a);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600); // sólo tu usuario
    write!(o.open(a)?, "{puerto} {clave}")
}

struct Puerta {
    puerto: u16,
    clave: String,
    salir: AtomicBool,
    /// Opciones con las que se abrió, para repetirlas al abrir desde un enlace.
    opciones: Vec<String>,
    asociado: AtomicBool,
}

pub fn servir(
    ses: Arc<Sesion>, puerto: u16, abrir: bool, inicial: Option<Magnet>, opciones: Vec<String>,
) -> Result<(), String> {
    let l = TcpListener::bind(("127.0.0.1", puerto)).map_err(|e| format!("no se pudo abrir la interfaz: {e}"))?;
    let puerto = l.local_addr().map_err(|e| e.to_string())?.port();
    let clave = hex(&aleatorio::<16>());
    let url = direccion(puerto, &clave);
    println!("Nítido está funcionando.\n\n  Interfaz:   {url}\n  Descargas:  {}\n", ses.cfg.carpeta.display());
    println!("Deja esta ventana abierta mientras bajas algo. Para salir, ciérrala o pulsa Ctrl+C.");
    let mut g = Guardado::nuevo(&ses);
    g.restaurar(&ses);
    if let Some(m) = inicial {
        let _ = ses.agregar(m, None);
    }
    let _ = anotar_sesion(&ses.cfg.carpeta, puerto, &clave);
    let puerta =
        Arc::new(Puerta { puerto, clave, salir: AtomicBool::new(false), opciones, asociado: asociar::activo().into() });
    if abrir {
        abrir_con_el_sistema(&url);
    }
    {
        let (ses, puerta) = (ses.clone(), puerta.clone());
        thread::spawn(move || {
            while !puerta.salir.load(SeqCst) {
                thread::sleep(Duration::from_millis(1000));
                g.sincronizar(&ses);
            }
            thread::sleep(Duration::from_millis(200));
            let nota = archivo_de_sesion(&ses.cfg.carpeta);
            let _ = std::fs::remove_file(&nota);
            let _ = std::fs::remove_dir(nota.parent().unwrap()); // sólo si quedó vacía
            ses.cerrar();
            std::process::exit(0);
        });
    }
    for c in l.incoming().flatten() {
        let (ses, puerta) = (ses.clone(), puerta.clone());
        thread::spawn(move || atender(c, &ses, &puerta));
    }
    Ok(())
}

fn abrir_con_el_sistema(que: &str) {
    use std::process::{Command, Stdio};
    let mut c = if cfg!(target_os = "windows") {
        let mut c = Command::new(asociar::de_windows("rundll32.exe"));
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" })
    };
    let _ = c.arg(que).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

fn leer_peticion(s: &mut TcpStream) -> Option<Peticion> {
    let mut b = Vec::new();
    let mut tmp = [0u8; 8192];
    let corte = loop {
        let n = s.read(&mut tmp).ok().filter(|n| *n > 0)?;
        b.extend_from_slice(&tmp[..n]);
        if let Some(i) = b.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if b.len() > 32768 {
            return None;
        }
    };
    let cabeza = String::from_utf8(b[..corte].to_vec()).ok()?;
    let mut lineas = cabeza.split("\r\n");
    let mut primera = lineas.next()?.split(' ');
    let (metodo, destino) = (primera.next()?.to_string(), primera.next()?.to_string());
    let (mut host, mut clave, mut largo) = (String::new(), String::new(), 0usize);
    for (k, v) in lineas.filter_map(|l| l.split_once(':')) {
        match k.to_ascii_lowercase().as_str() {
            "host" => host = v.trim().into(),
            "x-nitido" => clave = v.trim().into(),
            "content-length" => largo = v.trim().parse().ok()?,
            _ => {}
        }
    }
    if largo > MAX_CUERPO {
        return None;
    }
    let mut cuerpo = b[corte + 4..].to_vec();
    while cuerpo.len() < largo {
        let n = s.read(&mut tmp).ok().filter(|n| *n > 0)?;
        cuerpo.extend_from_slice(&tmp[..n]);
    }
    let (ruta, q) = destino.split_once('?').unwrap_or((&destino, ""));
    let parametros = q.split('&').filter_map(|p| p.split_once('=')).map(|(a, b)| (a.into(), b.into())).collect();
    Some(Peticion { metodo, ruta: ruta.into(), parametros, host, clave, cuerpo })
}

fn responder(s: &mut TcpStream, codigo: &str, tipo: &str, extra: &str, cuerpo: &str) {
    let _ = write!(
        s,
        "HTTP/1.1 {codigo}\r\nContent-Type: {tipo}; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\n\
         Referrer-Policy: no-referrer\r\n{extra}\r\n{cuerpo}",
        cuerpo.len()
    );
}

fn atender(mut s: TcpStream, ses: &Arc<Sesion>, puerta: &Puerta) {
    let (puerto, clave) = (puerta.puerto, &puerta.clave);
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
    let Some(p) = leer_peticion(&mut s) else { return };
    if p.host != format!("127.0.0.1:{puerto}") {
        return responder(&mut s, "403 Forbidden", "text/plain", "", "Host no permitido");
    }
    if p.metodo == "GET" && p.ruta == "/" {
        let nonce = hex(&aleatorio::<16>());
        let csp = format!(
            "Content-Security-Policy: default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; \
             connect-src 'self'; img-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n"
        );
        return responder(&mut s, "200 OK", "text/html", &csp, &PAGINA.replace("__NONCE__", &nonce));
    }
    // Comparación sin atajos, para no filtrar la clave por tiempo.
    let igual = p.clave.len() == clave.len() && p.clave.bytes().zip(clave.bytes()).fold(0, |a, (x, y)| a | (x ^ y)) == 0;
    if !igual {
        return responder(&mut s, "403 Forbidden", "text/plain", "", "Falta la clave de esta sesión");
    }
    let r = if p.metodo == "GET" && p.ruta == "/api/estado" {
        let detalle = p.parametros.iter().find(|x| x.0 == "detalle").map(|x| x.1.as_str()).unwrap_or("");
        Ok(estado(ses, puerta, detalle))
    } else if p.metodo == "POST" {
        accion(ses, &p, puerta)
    } else {
        return responder(&mut s, "404 Not Found", "text/plain", "", "No existe");
    };
    match r {
        Ok(j) => responder(&mut s, "200 OK", "application/json", "", &j),
        Err(e) => responder(&mut s, "400 Bad Request", "application/json", "", &format!("{{\"error\":{}}}", js(&e))),
    }
}

fn accion(ses: &Arc<Sesion>, p: &Peticion, puerta: &Puerta) -> Result<String, String> {
    let bien = || Ok("{}".to_string());
    match p.ruta.as_str() {
        "/api/agregar" => {
            let (m, meta) = if p.cuerpo.first() == Some(&b'd') {
                let (m, meta) = Meta::de_torrent(&p.cuerpo).map_err(|e| format!("Ese archivo .torrent no sirve: {e}"))?;
                (m, Some(meta))
            } else {
                (Magnet::leer(&String::from_utf8_lossy(&p.cuerpo))?, None)
            };
            let t = ses.agregar(m, meta)?;
            return Ok(format!("{{\"id\":\"{}\"}}", hex(&t.magnet.info_hash)));
        }
        "/api/carpeta" => {
            std::fs::create_dir_all(&ses.cfg.carpeta).map_err(|e| e.to_string())?;
            abrir_con_el_sistema(&ses.cfg.carpeta.to_string_lossy());
            return bien();
        }
        "/api/salir" => {
            puerta.salir.store(true, SeqCst);
            return bien();
        }
        "/api/asociar" | "/api/desasociar" => {
            let r = if p.ruta == "/api/asociar" { asociar::poner(&puerta.opciones) } else { asociar::quitar() }?;
            puerta.asociado.store(asociar::activo(), SeqCst);
            return Ok(format!("{{\"mensaje\":{}}}", js(&r)));
        }
        _ => {}
    }
    let id = p.parametros.iter().find(|x| x.0 == "id").and_then(|x| de_hex(&x.1)).unwrap_or_default();
    let t = ses.buscar(&id).ok_or("ese torrent ya no está en la lista")?;
    match p.ruta.as_str() {
        "/api/bajar" => {
            let n = t.meta.get().map_or(0, |m| m.archivos.len());
            let q = leer_eleccion(&String::from_utf8_lossy(&p.cuerpo), n, 0).ok_or("elige al menos un archivo")?;
            t.elegir(q)?;
        }
        "/api/pausar" => t.pausado.store(true, SeqCst),
        "/api/seguir" => t.pausado.store(false, SeqCst),
        "/api/quitar" => ses.quitar(&id),
        _ => return Err("acción desconocida".into()),
    }
    bien()
}

/// Texto como literal JSON.
fn js(s: &str) -> String {
    let mut r = String::with_capacity(s.len() + 2);
    r.push('"');
    for c in s.chars() {
        match c {
            '"' => r.push_str("\\\""),
            '\\' => r.push_str("\\\\"),
            c if (c as u32) < 0x20 || c == '<' || c == '\u{2028}' || c == '\u{2029}' => {
                r.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => r.push(c),
        }
    }
    r.push('"');
    r
}

fn lista(l: impl Iterator<Item = String>) -> String {
    format!("[{}]", l.collect::<Vec<_>>().join(","))
}

fn estado(ses: &Sesion, puerta: &Puerta, detalle: &str) -> String {
    let ts = candado(&ses.torrents).clone();
    let l = lista(ts.iter().map(|t| uno(t, hex(&t.magnet.info_hash) == detalle)));
    format!(
        "{{\"carpeta\":{},\"asociable\":{},\"asociado\":{},\"torrents\":{l}}}",
        js(&ses.cfg.carpeta.to_string_lossy()),
        asociar::POSIBLE,
        puerta.asociado.load(SeqCst)
    )
}

fn uno(t: &Torrent, detalle: bool) -> String {
    let fase = t.fase();
    let (hechos, total) = t.avance();
    let (vb, vs) = t.velocidad();
    let (mapa, sin_fuente) =
        candado(&t.selector).as_ref().map(|s| (s.mapa(600), s.sin_fuente())).unwrap_or_default();
    let nombre_fase = match fase {
        Fase::Metadatos => "metadatos",
        Fase::Elegir => "elegir",
        Fase::Verificando => "verificando",
        Fase::Descargando => "descargando",
        Fase::Completo => "completo",
        Fase::Error => "error",
    };
    let mut s = format!(
        "{{\"id\":\"{}\",\"nombre\":{},\"fase\":\"{nombre_fase}\",\"pausado\":{},\"error\":{},\"hechos\":{hechos},\
         \"total\":{total},\"vb\":{vb:.0},\"vs\":{vs:.0},\"subido\":{},\"conectados\":{},\"conocidos\":{},\
         \"sinFuente\":{sin_fuente},\"piezas\":{},\"revisadas\":{},\"siembra\":{},\"mapa\":\"{mapa}\"",
        hex(&t.magnet.info_hash),
        js(&t.nombre()),
        t.pausado.load(SeqCst),
        js(&t.error()),
        t.subido.load(SeqCst),
        t.conectados(),
        t.conocidos(),
        t.meta.get().map_or(0, |m| m.piezas()),
        t.revisadas.load(SeqCst),
        t.cfg.sembrar,
    );
    if detalle || fase == Fase::Elegir {
        if let Some(m) = t.meta.get() {
            let sel = candado(&t.selector);
            s += ",\"archivos\":";
            s += &lista(m.archivos.iter().enumerate().filter(|(_, a)| !a.relleno).map(|(i, a)| {
                let hecho = sel.as_ref().map_or(0, |s| s.bytes_hechos(i));
                format!(
                    "{{\"i\":{i},\"ruta\":{},\"total\":{},\"hechos\":{hecho},\"querido\":{},\"riesgo\":{}}}",
                    js(&a.ruta.join("/")),
                    a.largo,
                    t.disco.get().map_or(true, |d| d.querido[i]),
                    es_peligroso(a.ruta.last().unwrap())
                )
            }));
        }
    }
    if detalle {
        s += ",\"trackers\":";
        s += &lista(
            t.trackers.iter().map(|x| format!("{{\"url\":{},\"estado\":{}}}", js(&x.url), js(&candado(&x.estado)))),
        );
        s += &format!(",\"dht\":{}", if t.cfg.usar_dht { js(&candado(&t.dht_estado)) } else { "\"desactivada\"".into() });
        s += ",\"peers\":";
        let mut p: Vec<_> =
            candado(&t.peers).values().filter(|f| f.conectado.load(SeqCst)).cloned().collect();
        p.sort_by_key(|f| std::cmp::Reverse(f.bajado.load(SeqCst)));
        s += &lista(p.iter().map(|f| {
            format!(
                "{{\"dir\":\"{}\",\"cliente\":{},\"bajado\":{},\"subido\":{},\"v\":{}}}",
                f.dir,
                js(&candado(&f.cliente)),
                f.bajado.load(SeqCst),
                f.subido.load(SeqCst),
                f.velocidad.load(SeqCst)
            )
        }));
    }
    s + "}"
}
