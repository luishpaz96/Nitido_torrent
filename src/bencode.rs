//! Bencode: el formato de datos que usa todo BitTorrent.
//!
//! Los datos vienen de desconocidos, así que hay límites de profundidad y de
//! cantidad de elementos para que nadie pueda agotar la memoria.

use crate::idioma::Texto;
use crate::tr;
use std::collections::BTreeMap;

const MAX_PROFUNDIDAD: u32 = 32;
const MAX_ELEMENTOS: u32 = 2_000_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Valor {
    Entero(i64),
    Bytes(Vec<u8>),
    Lista(Vec<Valor>),
    Dicc(BTreeMap<Vec<u8>, Valor>),
}

impl Valor {
    pub fn get(&self, clave: &str) -> Option<&Valor> {
        match self {
            Valor::Dicc(d) => d.get(clave.as_bytes()),
            _ => None,
        }
    }
    pub fn entero(&self) -> Option<i64> {
        match self {
            Valor::Entero(n) => Some(*n),
            _ => None,
        }
    }
    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            Valor::Bytes(b) => Some(b),
            _ => None,
        }
    }
    pub fn lista(&self) -> Option<&[Valor]> {
        match self {
            Valor::Lista(l) => Some(l),
            _ => None,
        }
    }
}

struct Lector<'a> {
    d: &'a [u8],
    i: usize,
    elementos: u32,
    /// Posición del valor de la clave `info` del diccionario principal.
    info: Option<(usize, usize)>,
}

type R<T> = Result<T, Texto>;

impl<'a> Lector<'a> {
    fn actual(&self) -> R<u8> {
        self.d.get(self.i).copied().ok_or_else(|| tr!("datos incompletos", "incomplete data"))
    }

    fn numero_hasta(&mut self, fin: u8) -> R<i64> {
        let resto = &self.d[self.i..];
        let largo = resto
            .iter()
            .take(21)
            .position(|&c| c == fin)
            .ok_or_else(|| tr!("número sin terminar", "unterminated number"))?;
        let texto = std::str::from_utf8(&resto[..largo]).map_err(|_| tr!("número inválido", "invalid number"))?;
        if texto.starts_with('+') {
            return Err(tr!("número inválido", "invalid number"));
        }
        let n = texto.parse::<i64>().map_err(|_| tr!("número inválido", "invalid number"))?;
        self.i += largo + 1;
        Ok(n)
    }

    fn cadena(&mut self) -> R<&'a [u8]> {
        let n = self.numero_hasta(b':')?;
        let n = usize::try_from(n).map_err(|_| tr!("longitud negativa", "negative length"))?;
        if n > self.d.len() - self.i {
            return Err(tr!("cadena más larga que los datos", "string longer than the data"));
        }
        let s = &self.d[self.i..self.i + n];
        self.i += n;
        Ok(s)
    }

    fn valor(&mut self, prof: u32) -> R<Valor> {
        self.elementos += 1;
        if prof > MAX_PROFUNDIDAD || self.elementos > MAX_ELEMENTOS {
            return Err(tr!("estructura demasiado grande", "structure too large"));
        }
        match self.actual()? {
            b'i' => {
                self.i += 1;
                Ok(Valor::Entero(self.numero_hasta(b'e')?))
            }
            b'l' => {
                self.i += 1;
                let mut v = Vec::new();
                while self.actual()? != b'e' {
                    v.push(self.valor(prof + 1)?);
                }
                self.i += 1;
                Ok(Valor::Lista(v))
            }
            b'd' => {
                self.i += 1;
                let mut m = BTreeMap::new();
                while self.actual()? != b'e' {
                    let clave = self.cadena()?.to_vec();
                    let ini = self.i;
                    let v = self.valor(prof + 1)?;
                    if prof == 0 && clave == b"info" {
                        self.info = Some((ini, self.i));
                    }
                    m.insert(clave, v);
                }
                self.i += 1;
                Ok(Valor::Dicc(m))
            }
            b'0'..=b'9' => Ok(Valor::Bytes(self.cadena()?.to_vec())),
            _ => Err(tr!("no es bencode", "not bencode")),
        }
    }
}

/// Decodifica un valor y dice cuántos bytes ocupaba (puede sobrar algo detrás).
pub fn decodificar(d: &[u8]) -> R<(Valor, usize)> {
    let mut l = Lector { d, i: 0, elementos: 0, info: None };
    let v = l.valor(0)?;
    Ok((v, l.i))
}

/// Igual, pero devuelve también los bytes exactos de `info`: su SHA-1 es el
/// identificador del torrent, así que no se pueden volver a codificar.
pub fn decodificar_torrent(d: &[u8]) -> R<(Valor, &[u8])> {
    let mut l = Lector { d, i: 0, elementos: 0, info: None };
    let v = l.valor(0)?;
    let (a, b) = l.info.ok_or_else(|| tr!("el archivo .torrent no tiene sección info", "the .torrent file has no info section"))?;
    Ok((v, &d[a..b]))
}

pub fn codificar(v: &Valor, s: &mut Vec<u8>) {
    match v {
        Valor::Entero(n) => s.extend_from_slice(format!("i{n}e").as_bytes()),
        Valor::Bytes(b) => {
            s.extend_from_slice(format!("{}:", b.len()).as_bytes());
            s.extend_from_slice(b);
        }
        Valor::Lista(l) => {
            s.push(b'l');
            l.iter().for_each(|x| codificar(x, s));
            s.push(b'e');
        }
        Valor::Dicc(d) => {
            s.push(b'd');
            for (k, x) in d {
                codificar(&Valor::Bytes(k.clone()), s);
                codificar(x, s);
            }
            s.push(b'e');
        }
    }
}

/// Atajo para construir diccionarios.
pub fn dicc(pares: Vec<(&str, Valor)>) -> Valor {
    Valor::Dicc(pares.into_iter().map(|(k, v)| (k.as_bytes().to_vec(), v)).collect())
}

pub fn a_bytes(v: &Valor) -> Vec<u8> {
    let mut s = Vec::new();
    codificar(v, &mut s);
    s
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn ida_y_vuelta() {
        let crudo = b"d3:cow3:moo4:listli1ei-7e0:ee";
        let (v, n) = decodificar(crudo).unwrap();
        assert_eq!(n, crudo.len());
        assert_eq!(a_bytes(&v), crudo);
    }

    #[test]
    fn rechaza_basura() {
        for malo in [
            &b""[..], b"i12", b"5:abc", b"d3:abc", b"99999999999999999999:", b"-1:a", b"x", b"i+3e",
            b"9223372036854775807:a",
        ] {
            assert!(decodificar(malo).is_err(), "{malo:?}");
        }
        let hondo = vec![b'l'; 5000];
        assert!(decodificar(&hondo).is_err());
    }

    #[test]
    fn info_exacta() {
        let (_, info) = decodificar_torrent(b"d8:announce1:x4:infod4:infoi1eee").unwrap();
        assert_eq!(info, b"d4:infoi1ee");
    }
}
