//! Enlaces magnet (BEP 9).

use crate::idioma::Texto;
use crate::tr;
use crate::red::{de_hex, hex};

#[derive(Debug, Clone, PartialEq)]
pub struct Magnet {
    pub info_hash: [u8; 20],
    pub nombre: Option<String>,
    pub trackers: Vec<String>,
}

fn decodificar_pct(s: &str) -> String {
    let b = s.as_bytes();
    let mut r = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(x) = s.get(i + 1..i + 3).and_then(de_hex) {
                r.push(x[0]);
                i += 3;
                continue;
            }
        }
        r.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&r).into_owned()
}

pub fn codificar_pct(b: &[u8]) -> String {
    b.iter()
        .map(|&c| match c {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (c as char).to_string(),
            _ => format!("%{c:02X}"),
        })
        .collect()
}

fn base32(s: &str) -> Option<Vec<u8>> {
    let (mut acum, mut bits, mut r) = (0u32, 0, Vec::new());
    for c in s.bytes() {
        let v = match c.to_ascii_uppercase() {
            c @ b'A'..=b'Z' => c - b'A',
            c @ b'2'..=b'7' => c - b'2' + 26,
            _ => return None,
        };
        acum = (acum << 5) | v as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            r.push((acum >> bits) as u8);
            acum &= (1 << bits) - 1;
        }
    }
    Some(r)
}

impl Magnet {
    pub fn leer(texto: &str) -> Result<Magnet, Texto> {
        let texto = texto.trim().trim_matches(['"', '\'', '<', '>']);
        let cabeza = texto.get(..8).unwrap_or("");
        if !cabeza.eq_ignore_ascii_case("magnet:?") {
            return Err(tr!("esto no es un enlace magnet (debe empezar por «magnet:?»)", "this isn't a magnet link (it must start with “magnet:?”)"));
        }
        let (mut hash, mut v2) = (None, false);
        let (mut nombre, mut trackers) = (None, Vec::<String>::new());
        // Al copiar de una página web, los «&» a veces llegan como «&amp;».
        for par in texto[8..].replace("&amp;", "&").split('&') {
            let Some((clave, valor)) = par.split_once('=') else { continue };
            // Los parámetros pueden venir numerados: tr.1, xt.2...
            let clave = clave.split('.').next().unwrap_or("").to_ascii_lowercase();
            let valor = decodificar_pct(valor);
            match clave.as_str() {
                "xt" => {
                    if let Some(h) = valor.strip_prefix("urn:btih:") {
                        let b = match h.len() {
                            40 => de_hex(h),
                            32 => base32(h),
                            _ => None,
                        };
                        let b = b.ok_or_else(|| tr!("el identificador del magnet está incompleto o mal copiado", "the magnet's identifier is incomplete or was copied wrong"))?;
                        hash = Some(b.try_into().map_err(|_| tr!("identificador inválido", "invalid identifier"))?);
                    } else if valor.starts_with("urn:btmh:") {
                        v2 = true;
                    }
                }
                "dn" if nombre.is_none() && !valor.is_empty() => nombre = Some(valor),
                "tr" if trackers.len() < 50 && !trackers.contains(&valor) => trackers.push(valor),
                _ => {}
            }
        }
        match hash {
            Some(info_hash) => Ok(Magnet { info_hash, nombre, trackers }),
            None if v2 => Err(tr!("este magnet es sólo para BitTorrent v2, que Nitido Torrent no admite", "this magnet is for BitTorrent v2 only, which Nitido Torrent doesn't support")),
            None => Err(tr!("al magnet le falta el identificador (xt=urn:btih:...)", "the magnet is missing its identifier (xt=urn:btih:...)")),
        }
    }

    pub fn escribir(&self) -> String {
        let mut s = format!("magnet:?xt=urn:btih:{}", hex(&self.info_hash));
        if let Some(n) = &self.nombre {
            s += &format!("&dn={}", codificar_pct(n.as_bytes()));
        }
        for t in &self.trackers {
            s += &format!("&tr={}", codificar_pct(t.as_bytes()));
        }
        s
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn magnet_con_trackers_sin_codificar() {
        let m = Magnet::leer(
            "magnet:?xt=urn:btih:0123456789ABCDEF0123456789ABCDEF01234567&dn=Un_libro_de_prueba\
             &tr=udp://tracker.uno.org:1337/announce&tr=udp://www.dos.eu.org:451/announce",
        )
        .unwrap();
        assert_eq!(hex(&m.info_hash), "0123456789abcdef0123456789abcdef01234567");
        assert_eq!(m.nombre.as_deref(), Some("Un_libro_de_prueba"));
        assert_eq!(m.trackers, ["udp://tracker.uno.org:1337/announce", "udp://www.dos.eu.org:451/announce"]);
        assert_eq!(Magnet::leer(&m.escribir()).unwrap(), m);
    }

    #[test]
    fn variantes() {
        let m = Magnet::leer(
            "MAGNET:?dn=Caf%C3%A9+100%&amp;tr.1=udp%3A%2F%2Fa.b%3A80&amp;xt=urn:btih:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAB",
        )
        .unwrap();
        assert_eq!(m.nombre.as_deref(), Some("Café 100%"));
        assert_eq!(m.info_hash[19], 1);
        assert_eq!(m.trackers, ["udp://a.b:80"]);
    }

    #[test]
    fn errores() {
        for malo in ["", "hola", "http://x", "magnet:?dn=a", "magnet:?xt=urn:btih:123", "magnet:?xt=urn:btmh:1220aa",
                     "magnet:?xt=urn:btih:ñandúñandúñandúñandúñandúñandú1234", "mágnet:?x"] {
            assert!(Magnet::leer(malo).is_err(), "{malo}");
        }
    }
}
