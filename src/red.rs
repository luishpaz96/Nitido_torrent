//! Utilidades pequeñas de red, azar y texto.

use crate::idioma::Texto;
use crate::tr;
use std::cell::Cell;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::{Mutex, MutexGuard};

/// Toma un candado aunque otro hilo haya fallado mientras lo tenía.
pub fn candado<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn aleatorio<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).expect("el sistema no da números aleatorios");
    b
}

/// Azar rápido para repartir trabajo (nunca para claves ni identificadores).
pub fn dado(n: usize) -> usize {
    thread_local!(static S: Cell<u64> = Cell::new(u64::from_le_bytes(aleatorio()) | 1));
    S.with(|s| {
        let mut x = s.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        s.set(x);
        (x % n.max(1) as u64) as usize
    })
}

/// Un magnet o un tracker podría pedirnos conectar con equipos de tu propia
/// red (el router, una impresora...). Sólo se aceptan direcciones de internet.
pub fn es_publica(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v4_publica(v),
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return v4_publica(v4);
            }
            let s = v.segments();
            !(v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                || s[0] & 0xffc0 == 0xfe80
                || s[0] & 0xfe00 == 0xfc00)
        }
    }
}

fn v4_publica(v: Ipv4Addr) -> bool {
    let o = v.octets();
    !(v.is_loopback()
        || v.is_private()
        || v.is_link_local()
        || v.is_multicast()
        || o[0] == 0
        || o[0] >= 240
        || (o[0] == 100 && o[1] & 0xc0 == 64))
}

pub fn admisible(d: &SocketAddr, permitir_local: bool) -> bool {
    d.port() != 0 && !d.ip().is_unspecified() && (permitir_local || es_publica(d.ip()))
}

/// Resuelve un nombre y devuelve como mucho una dirección IPv4 y una IPv6.
pub fn resolver(host: &str, puerto: u16, permitir_local: bool) -> Result<Vec<SocketAddr>, Texto> {
    let todas: Vec<SocketAddr> = (host, puerto)
        .to_socket_addrs()
        .map_err(|_| tr!("no se encontró el servidor", "server not found"))?
        .collect();
    let buenas: Vec<SocketAddr> =
        todas.iter().copied().filter(|d| admisible(d, permitir_local)).collect();
    let mut r = Vec::new();
    r.extend(buenas.iter().find(|d| d.is_ipv4()));
    r.extend(buenas.iter().find(|d| d.is_ipv6()));
    if r.is_empty() {
        return Err(tr!("apunta a una dirección de red local; se ignora", "points to a local network address; ignored"));
    }
    Ok(r)
}

/// Lista compacta de peers IPv4 (4 bytes de IP + 2 de puerto cada uno).
pub fn peers_v4(b: &[u8]) -> Vec<SocketAddr> {
    b.chunks_exact(6)
        .map(|c| {
            SocketAddr::from((Ipv4Addr::new(c[0], c[1], c[2], c[3]), u16::from_be_bytes([c[4], c[5]])))
        })
        .collect()
}

pub fn peers_v6(b: &[u8]) -> Vec<SocketAddr> {
    b.chunks_exact(18)
        .map(|c| {
            let mut ip = [0u8; 16];
            ip.copy_from_slice(&c[..16]);
            SocketAddr::from((Ipv6Addr::from(ip), u16::from_be_bytes([c[16], c[17]])))
        })
        .collect()
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn de_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

pub fn tamano(n: u64) -> String {
    let u = ["B", "KB", "MB", "GB", "TB"];
    let mut x = n as f64;
    let mut i = 0;
    while x >= 1000.0 && i < u.len() - 1 {
        x /= 1000.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{x:.1} {}", u[i]) }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn filtra_red_local() {
        for ip in ["127.0.0.1", "192.168.1.1", "10.1.2.3", "172.16.0.1", "169.254.1.1", "100.64.0.1",
                   "0.0.0.0", "224.0.0.1", "255.255.255.255", "::1", "fe80::1", "fd00::1",
                   "::ffff:192.168.1.1", "::"] {
            assert!(!es_publica(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "100.128.0.1", "172.32.0.1", "2001:4860:4860::8888"] {
            assert!(es_publica(ip.parse().unwrap()), "{ip}");
        }
    }
}
