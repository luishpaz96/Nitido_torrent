//! Trackers: servidores que dicen qué peers tienen el torrent.
//! UDP (BEP 15) y HTTP (BEP 3 / BEP 23).

use crate::idioma::Texto;
use crate::tr;
use crate::bencode::{decodificar, Valor};
use crate::magnet::codificar_pct;
use crate::red::{aleatorio, peers_v4, peers_v6, resolver};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Evento {
    Nada = 0,
    Completado = 1,
    Empezado = 2,
    Detenido = 3,
}

pub struct Anuncio {
    pub info_hash: [u8; 20],
    pub peer_id: [u8; 20],
    pub bajado: u64,
    pub subido: u64,
    pub faltan: u64,
    pub evento: Evento,
    pub puerto: u16,
    /// Nos vamos: un par de intentos breves y ya.
    pub despedida: bool,
}

#[derive(Default)]
pub struct Respuesta {
    pub cada: Duration,
    pub peers: Vec<SocketAddr>,
}

struct Url<'a> {
    esquema: &'a str,
    host: &'a str,
    puerto: u16,
    ruta: &'a str,
}

fn partir(url: &str) -> Option<Url<'_>> {
    let (esquema, resto) = url.split_once("://")?;
    let (sitio, ruta) = resto.find(['/', '?']).map_or((resto, "/"), |i| resto.split_at(i));
    let por_defecto = match esquema.to_ascii_lowercase().as_str() {
        "http" => 80,
        "https" => 443,
        _ => 0,
    };
    let (host, puerto) = if let Some(r) = sitio.strip_prefix('[') {
        let (h, p) = r.split_once(']')?;
        (h, p.strip_prefix(':').map_or(Some(por_defecto), |p| p.parse().ok())?)
    } else {
        match sitio.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().ok()?),
            None => (sitio, por_defecto),
        }
    };
    let limpio = |s: &str| s.bytes().all(|c| c.is_ascii_graphic());
    (!host.is_empty() && puerto != 0 && limpio(host) && limpio(ruta)).then_some(Url { esquema, host, puerto, ruta })
}

pub fn anunciar(url: &str, a: &Anuncio, permitir_local: bool, seguir: &dyn Fn() -> bool) -> Result<Respuesta, Texto> {
    let u = partir(url).ok_or_else(|| tr!("dirección mal escrita", "malformed address"))?;
    match u.esquema.to_ascii_lowercase().as_str() {
        "udp" | "http" => {}
        "https" => return Err(tr!("usa HTTPS, que Nitido Torrent no admite", "uses HTTPS, which Nitido Torrent doesn't support")),
        _ => return Err(tr!("tipo de tracker no admitido", "unsupported tracker type")),
    }
    let mut total = Respuesta::default();
    let mut error = Texto::default();
    let mut alguno = false;
    for d in resolver(u.host, u.puerto, permitir_local)? {
        let r = if u.esquema.eq_ignore_ascii_case("udp") { udp(d, a, seguir) } else { http(d, &u, a) };
        match r {
            Ok(r) => {
                alguno = true;
                total.cada = total.cada.max(r.cada);
                total.peers.extend(r.peers);
            }
            Err(e) => error = e,
        }
    }
    if alguno { Ok(total) } else { Err(error) }
}

fn udp(d: SocketAddr, a: &Anuncio, seguir: &dyn Fn() -> bool) -> Result<Respuesta, Texto> {
    let e = |e: std::io::Error| tr!("sin red: {e}", "no network: {e}");
    let s = UdpSocket::bind(if d.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).map_err(e)?;
    // `connect` hace que el sistema descarte respuestas de cualquier otro origen.
    s.connect(d).map_err(e)?;
    s.set_read_timeout(Some(Duration::from_millis(500))).map_err(e)?;

    let mut conectar = 0x41727101980u64.to_be_bytes().to_vec();
    conectar.extend(0u32.to_be_bytes());
    let r = preguntar(&s, conectar, 0, 16, a.despedida, seguir)?;
    let conexion = &r[8..16];

    let mut m = conexion.to_vec();
    m.extend(1u32.to_be_bytes());
    // Aquí `preguntar` intercala el número de transacción (4 bytes).
    m.extend(a.info_hash);
    m.extend(a.peer_id);
    m.extend(a.bajado.to_be_bytes());
    m.extend(a.faltan.to_be_bytes());
    m.extend(a.subido.to_be_bytes());
    m.extend((a.evento as u32).to_be_bytes());
    m.extend(0u32.to_be_bytes()); // IP: que use la de origen
    m.extend(aleatorio::<4>()); // clave
    m.extend((if a.evento == Evento::Detenido { 0i32 } else { 200 }).to_be_bytes());
    m.extend(a.puerto.to_be_bytes());
    let r = preguntar(&s, m, 1, 20, a.despedida, seguir)?;
    let cada = u32::from_be_bytes(r[8..12].try_into().unwrap());
    Ok(Respuesta {
        cada: Duration::from_secs(cada as u64),
        peers: if d.is_ipv4() { peers_v4(&r[20..]) } else { peers_v6(&r[20..]) },
    })
}

fn preguntar(
    s: &UdpSocket, mut m: Vec<u8>, accion: u32, minimo: usize, despedida: bool, seguir: &dyn Fn() -> bool,
) -> Result<Vec<u8>, Texto> {
    let tx = aleatorio::<4>();
    m.splice(12..12, tx);
    let mut b = [0u8; 4096];
    // UDP pierde paquetes: tres intentos, cada uno con más paciencia.
    let intentos: &[u32] = if despedida { &[2] } else { &[8, 16, 30] };
    for espera in intentos {
        s.send(&m).map_err(|e| tr!("no se pudo enviar: {e}", "couldn't send: {e}"))?;
        for _ in 0..*espera {
            if !despedida && !seguir() {
                return Err(tr!("detenido", "stopped"));
            }
            match s.recv(&mut b) {
                Ok(n) if n >= 8 && b[4..8] == tx => {
                    let ac = u32::from_be_bytes(b[..4].try_into().unwrap());
                    if ac == accion && n >= minimo {
                        return Ok(b[..n].to_vec());
                    }
                    if ac == 3 {
                        return Err(tr!("rechazó la petición: {}", "rejected the request: {}", legible(&b[8..n])));
                    }
                }
                Ok(_) => {}
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => return Err(tr!("no hay nadie en esa dirección", "nobody at that address")),
            }
        }
    }
    Err(tr!("no responde", "not responding"))
}

fn legible(b: &[u8]) -> String {
    String::from_utf8_lossy(b).chars().filter(|c| !c.is_control()).take(120).collect()
}

fn http(d: SocketAddr, u: &Url, a: &Anuncio) -> Result<Respuesta, Texto> {
    let e = |e: std::io::Error| tr!("fallo de conexión: {e}", "connection failed: {e}");
    let evento = match a.evento {
        Evento::Nada => "",
        Evento::Completado => "&event=completed",
        Evento::Empezado => "&event=started",
        Evento::Detenido => "&event=stopped",
    };
    let ruta = format!(
        "{}{}info_hash={}&peer_id={}&port={}&uploaded={}&downloaded={}&left={}&compact=1&numwant=200{evento}",
        u.ruta,
        if u.ruta.contains('?') { '&' } else { '?' },
        codificar_pct(&a.info_hash),
        codificar_pct(&a.peer_id),
        a.puerto,
        a.subido,
        a.bajado,
        a.faltan,
    );
    let ruta = if ruta.starts_with('?') { format!("/{ruta}") } else { ruta };
    let paciencia = Duration::from_secs(if a.despedida { 1 } else { 10 });
    let mut s = TcpStream::connect_timeout(&d, paciencia).map_err(e)?;
    s.set_read_timeout(Some(paciencia)).map_err(e)?;
    s.set_write_timeout(Some(paciencia)).map_err(e)?;
    let host = if u.host.contains(':') { format!("[{}]", u.host) } else { u.host.to_string() };
    write!(s, "GET {ruta} HTTP/1.0\r\nHost: {host}:{}\r\nUser-Agent: nitido-torrent\r\nConnection: close\r\n\r\n", u.puerto)
        .map_err(e)?;
    let mut r = Vec::new();
    s.take(2 << 20).read_to_end(&mut r).map_err(e)?;
    let corte = r.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| tr!("respuesta HTTP inválida", "invalid HTTP response"))?;
    let cabeza = String::from_utf8_lossy(&r[..corte]).to_ascii_lowercase();
    let codigo = cabeza.split(' ').nth(1).unwrap_or("?");
    if codigo != "200" {
        return Err(tr!("contestó con el código {}", "answered with code {}", legible(codigo.as_bytes())));
    }
    let mut cuerpo = r[corte + 4..].to_vec();
    if cabeza.contains("transfer-encoding: chunked") {
        cuerpo = juntar_trozos(&cuerpo).ok_or_else(|| tr!("respuesta HTTP inválida", "invalid HTTP response"))?;
    }
    leer_respuesta(&cuerpo)
}

fn juntar_trozos(mut b: &[u8]) -> Option<Vec<u8>> {
    let mut r = Vec::new();
    loop {
        let i = b.windows(2).position(|w| w == b"\r\n")?;
        let n = usize::from_str_radix(std::str::from_utf8(&b[..i]).ok()?.split(';').next()?.trim(), 16).ok()?;
        b = &b[i + 2..];
        if n == 0 {
            return Some(r);
        }
        r.extend_from_slice(b.get(..n)?);
        b = b.get(n.checked_add(2)?..)?;
    }
}

fn leer_respuesta(b: &[u8]) -> Result<Respuesta, Texto> {
    let (v, _) = decodificar(b).map_err(|_| tr!("respuesta incomprensible", "unintelligible response"))?;
    if let Some(m) = v.get("failure reason").and_then(Valor::bytes) {
        return Err(tr!("rechazó la petición: {}", "rejected the request: {}", legible(m)));
    }
    let mut peers = match v.get("peers") {
        Some(Valor::Bytes(b)) => peers_v4(b),
        Some(Valor::Lista(l)) => l
            .iter()
            .filter_map(|p| {
                let ip = std::str::from_utf8(p.get("ip")?.bytes()?).ok()?.parse().ok()?;
                Some(SocketAddr::new(ip, u16::try_from(p.get("port")?.entero()?).ok()?))
            })
            .collect(),
        _ => Vec::new(),
    };
    peers.extend(peers_v6(v.get("peers6").and_then(Valor::bytes).unwrap_or(b"")));
    let cada = v.get("interval").and_then(Valor::entero).unwrap_or(1800).clamp(0, 86400);
    Ok(Respuesta { cada: Duration::from_secs(cada as u64), peers })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn urls() {
        let u = partir("udp://tracker.uno.org:1337/announce").unwrap();
        assert_eq!((u.host, u.puerto, u.ruta), ("tracker.uno.org", 1337, "/announce"));
        let u = partir("http://[::1]:80/a?x=1").unwrap();
        assert_eq!((u.host, u.puerto, u.ruta), ("::1", 80, "/a?x=1"));
        assert_eq!(partir("http://a.b?k=1").unwrap().ruta, "?k=1");
        assert_eq!(partir("https://a.b/x").unwrap().puerto, 443);
        for malo in ["udp://sin.puerto/x", "nada", "http://a.b/\r\nX: 1", "http://:80/", "udp://a:99999"] {
            assert!(partir(malo).is_none(), "{malo}");
        }
    }

    #[test]
    fn respuestas_http() {
        let r = leer_respuesta(b"d8:intervali900e5:peers6:\x01\x02\x03\x04\x1a\xe1e").unwrap();
        assert_eq!((r.cada.as_secs(), r.peers), (900, vec!["1.2.3.4:6881".parse().unwrap()]));
        let r = leer_respuesta(b"d5:peersld2:ip7:1.2.3.44:porti80eeee").unwrap();
        assert_eq!(r.peers.len(), 1);
        assert!(leer_respuesta(b"d14:failure reason2:noe").is_err());
        assert_eq!(juntar_trozos(b"3\r\nabc\r\n2;x\r\nde\r\n0\r\n\r\n").unwrap(), b"abcde");
        assert!(juntar_trozos(b"ffffffffffffffff\r\nabc").is_none());
    }
}
