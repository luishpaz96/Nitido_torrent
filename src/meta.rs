//! Metadatos del torrent: qué archivos contiene y la huella de cada pieza.

use crate::idioma::Texto;
use crate::tr;
use crate::bencode::{decodificar, decodificar_torrent, Valor};
use crate::magnet::Magnet;
use sha1::{Digest, Sha1};
use std::collections::HashSet;

const MAX_PIEZA: i64 = 128 << 20;

#[derive(Debug, Clone)]
pub struct Archivo {
    /// Ruta ya saneada, relativa a la carpeta de descargas.
    pub ruta: Vec<String>,
    pub largo: u64,
    pub inicio: u64,
    /// Relleno técnico (BEP 47): sólo ceros, nunca se escribe a disco.
    pub relleno: bool,
}

#[derive(Debug)]
pub struct Meta {
    pub nombre: String,
    pub largo_pieza: u64,
    pub huellas: Vec<[u8; 20]>,
    pub archivos: Vec<Archivo>,
    pub total: u64,
    pub privado: bool,
    pub crudo: Vec<u8>,
}

/// Parte de una pieza que cae dentro de un archivo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tramo {
    pub archivo: usize,
    pub en_archivo: u64,
    pub en_pieza: usize,
    pub largo: usize,
}

pub fn sha1(d: &[u8]) -> [u8; 20] {
    Sha1::digest(d).into()
}

/// Convierte un nombre que eligió un desconocido en uno inofensivo.
/// Sin esto, un torrent podría llamarse `../../.bashrc` y escribir fuera de la
/// carpeta, o usar caracteres invisibles para que `fotoexe.jpg` sea un `.exe`.
pub fn sanear(nombre: &str) -> String {
    let mut s: String = nombre
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            // Marcas que invierten o esconden texto.
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' => '_',
            c => c,
        })
        .collect();
    s = s.trim().trim_end_matches(['.', ' ']).to_string();
    // Límite de los sistemas de archivos: 255 bytes; se deja sitio para «.part».
    if s.len() > 200 {
        let ext = s.rfind('.').map(|i| s[i..].to_string()).filter(|e| e.len() <= 16).unwrap_or_default();
        let mut corte = 200 - ext.len();
        while !s.is_char_boundary(corte) {
            corte -= 1;
        }
        s = format!("{}{ext}", &s[..corte]);
    }
    if s.is_empty() {
        return "_".into();
    }
    // Nombres reservados de Windows (con o sin extensión).
    let base = s.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let reservado = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.ends_with(|c: char| c.is_ascii_digit()));
    if reservado {
        s.insert(0, '_');
    }
    s
}

/// Archivos que ejecutan código al abrirlos: no deberían venir en un libro,
/// una canción o una película.
pub fn es_peligroso(nombre: &str) -> bool {
    const EXT: &[&str] = &[
        "exe", "msi", "msix", "appx", "scr", "com", "bat", "cmd", "pif", "ps1", "vbs", "vbe", "js", "jse", "wsf",
        "wsh", "hta", "cpl", "dll", "reg", "lnk", "url", "jar", "apk", "dmg", "pkg", "app", "command", "deb", "rpm",
        "appimage", "sh", "run", "py", "docm", "xlsm", "pptm", "chm", "gadget", "inf", "scf", "desktop",
    ];
    let n = nombre.to_ascii_lowercase();
    n.rsplit_once('.').is_some_and(|(_, e)| EXT.contains(&e))
}

fn texto(v: &Valor, clave: &str) -> Option<String> {
    let b = v.get(&format!("{clave}.utf-8")).or_else(|| v.get(clave))?.bytes()?;
    Some(String::from_utf8_lossy(b).into_owned())
}

impl Meta {
    pub fn de_info(crudo: &[u8]) -> Result<Meta, Texto> {
        let (info, _) = decodificar(crudo)?;
        let nombre = sanear(&texto(&info, "name").unwrap_or_default());
        let largo_pieza = info.get("piece length").and_then(Valor::entero).unwrap_or(0);
        if !(1..=MAX_PIEZA).contains(&largo_pieza) {
            return Err(tr!("tamaño de pieza inválido", "invalid piece size"));
        }
        let huellas_b = info
            .get("pieces")
            .and_then(Valor::bytes)
            .ok_or_else(|| tr!("no trae huellas de piezas (quizá sea sólo BitTorrent v2)", "it has no piece hashes (it may be BitTorrent v2 only)"))?;
        if huellas_b.is_empty() || huellas_b.len() % 20 != 0 {
            return Err(tr!("huellas de piezas inválidas", "invalid piece hashes"));
        }
        let huellas: Vec<[u8; 20]> = huellas_b.chunks_exact(20).map(|c| c.try_into().unwrap()).collect();

        let mut archivos = Vec::new();
        let mut total = 0u64;
        let mut vistos = HashSet::new();
        let mut agregar = |mut ruta: Vec<String>, largo: i64, relleno: bool| -> Result<(), Texto> {
            let largo = u64::try_from(largo).map_err(|_| tr!("archivo con tamaño negativo", "file with a negative size"))?;
            if !relleno {
                // Windows y macOS no distinguen mayúsculas: evita que uno pise a otro.
                let mut n = 1;
                while !vistos.insert(ruta.join("/").to_lowercase()) {
                    n += 1;
                    let ult = ruta.last_mut().unwrap();
                    *ult = format!("({n}) {}", ult.trim_start_matches(&format!("({}) ", n - 1)));
                }
            }
            archivos.push(Archivo { ruta, largo, inicio: total, relleno });
            total = total.checked_add(largo).ok_or_else(|| tr!("tamaño total imposible", "impossible total size"))?;
            Ok(())
        };
        match info.get("files").and_then(Valor::lista) {
            Some(lista) => {
                for f in lista {
                    let partes = f
                        .get("path.utf-8")
                        .or_else(|| f.get("path"))
                        .and_then(Valor::lista)
                        .ok_or_else(|| tr!("archivo sin ruta", "file without a path"))?;
                    if partes.is_empty() || partes.len() > 32 {
                        return Err(tr!("ruta de archivo inválida", "invalid file path"));
                    }
                    let mut ruta = vec![nombre.clone()];
                    for p in partes {
                        ruta.push(sanear(&String::from_utf8_lossy(p.bytes().ok_or_else(|| tr!("ruta inválida", "invalid path"))?)));
                    }
                    let largo = f.get("length").and_then(Valor::entero).ok_or_else(|| tr!("archivo sin tamaño", "file without a size"))?;
                    let attr = f.get("attr").and_then(Valor::bytes).unwrap_or(b"");
                    agregar(ruta, largo, attr.contains(&b'p'))?;
                }
            }
            None => {
                let largo = info.get("length").and_then(Valor::entero).ok_or_else(|| tr!("torrent sin archivos", "torrent without files"))?;
                agregar(vec![nombre.clone()], largo, false)?;
            }
        }
        if total.div_ceil(largo_pieza as u64) != huellas.len() as u64 {
            return Err(tr!("el tamaño no cuadra con el número de piezas", "the size doesn't match the number of pieces"));
        }
        Ok(Meta {
            nombre,
            largo_pieza: largo_pieza as u64,
            huellas,
            archivos,
            total,
            privado: info.get("private").and_then(Valor::entero) == Some(1),
            crudo: crudo.to_vec(),
        })
    }

    /// Lee un archivo .torrent completo.
    pub fn de_torrent(d: &[u8]) -> Result<(Magnet, Meta), Texto> {
        let (v, info) = decodificar_torrent(d)?;
        let meta = Meta::de_info(info)?;
        let mut trackers = Vec::new();
        let mut meter = |b: &[u8]| {
            let s = String::from_utf8_lossy(b).trim().to_string();
            if !s.is_empty() && trackers.len() < 50 && !trackers.contains(&s) {
                trackers.push(s);
            }
        };
        if let Some(b) = v.get("announce").and_then(Valor::bytes) {
            meter(b);
        }
        for nivel in v.get("announce-list").and_then(Valor::lista).unwrap_or(&[]) {
            nivel.lista().unwrap_or(&[]).iter().filter_map(Valor::bytes).for_each(&mut meter);
        }
        let m = Magnet { info_hash: sha1(info), nombre: Some(meta.nombre.clone()), trackers };
        Ok((m, meta))
    }

    pub fn piezas(&self) -> usize {
        self.huellas.len()
    }

    pub fn largo_de(&self, pieza: usize) -> usize {
        let ini = pieza as u64 * self.largo_pieza;
        (self.total - ini).min(self.largo_pieza) as usize
    }

    /// Piezas [a, b) que toca un archivo.
    pub fn piezas_de(&self, archivo: usize) -> std::ops::Range<usize> {
        let a = &self.archivos[archivo];
        if a.largo == 0 {
            return 0..0;
        }
        (a.inicio / self.largo_pieza) as usize..((a.inicio + a.largo - 1) / self.largo_pieza + 1) as usize
    }

    pub fn tramos(&self, pieza: usize, desde: usize, largo: usize) -> Vec<Tramo> {
        let ini = pieza as u64 * self.largo_pieza + desde as u64;
        let fin = ini + largo as u64;
        // `inicio` es creciente, así que se puede buscar por bisección.
        let primero = self.archivos.partition_point(|a| a.inicio + a.largo <= ini);
        self.archivos[primero..]
            .iter()
            .enumerate()
            .take_while(|(_, a)| a.inicio < fin)
            .filter(|(_, a)| a.largo > 0)
            .map(|(k, a)| {
                let x = ini.max(a.inicio);
                let y = fin.min(a.inicio + a.largo);
                Tramo {
                    archivo: primero + k,
                    en_archivo: x - a.inicio,
                    en_pieza: desde + (x - ini) as usize,
                    largo: (y - x) as usize,
                }
            })
            .collect()
    }
}

#[cfg(test)]
pub mod pruebas {
    use super::*;
    use crate::bencode::{a_bytes, dicc};

    pub fn info(archivos: &[(&[&str], i64)], pieza: i64, n_piezas: usize) -> Vec<u8> {
        let b = |s: &str| Valor::Bytes(s.as_bytes().to_vec());
        a_bytes(&dicc(vec![
            ("name", b("raiz")),
            ("piece length", Valor::Entero(pieza)),
            ("pieces", Valor::Bytes(vec![7; 20 * n_piezas])),
            (
                "files",
                Valor::Lista(
                    archivos
                        .iter()
                        .map(|(r, l)| {
                            dicc(vec![
                                ("path", Valor::Lista(r.iter().map(|x| b(x)).collect())),
                                ("length", Valor::Entero(*l)),
                            ])
                        })
                        .collect(),
                ),
            ),
        ]))
    }

    #[test]
    fn rutas_hostiles_quedan_dentro() {
        let m = Meta::de_info(&info(
            &[
                (&["..", "..", "etc", "passwd"], 1),
                (&["/abs"], 1),
                (&["C:\\Windows\\x"], 1),
                (&["CON.txt"], 1),
                (&["foto\u{202e}gpj.exe"], 1),
                (&["A.txt"], 1),
                (&["a.TXT"], 1),
                (&["", ".", "z. "], 1),
            ],
            16384,
            1,
        ))
        .unwrap();
        let r: Vec<String> = m.archivos.iter().map(|a| a.ruta.join("/")).collect();
        assert_eq!(
            r,
            [
                "raiz/_/_/etc/passwd", "raiz/_abs", "raiz/C__Windows_x", "raiz/_CON.txt", "raiz/foto_gpj.exe",
                "raiz/A.txt", "raiz/(2) a.TXT", "raiz/_/_/z"
            ]
        );
        assert!(es_peligroso(&r[4]) && !es_peligroso("Libro.epub"));
    }

    #[test]
    fn nombres_largos_conservan_extension() {
        let s = sanear(&format!("{}.epub", "ñ".repeat(400)));
        assert!(s.len() <= 200 && s.ends_with(".epub"));
    }

    #[test]
    fn metadatos_imposibles() {
        assert!(Meta::de_info(&info(&[(&["a"], -5)], 16384, 1)).is_err());
        assert!(Meta::de_info(&info(&[(&["a"], 5)], 0, 1)).is_err());
        assert!(Meta::de_info(&info(&[(&["a"], 5)], 16384, 2)).is_err());
        assert!(Meta::de_info(&info(&[(&["a"], i64::MAX), (&["b"], i64::MAX), (&["c"], 9)], 16384, 1)).is_err());
    }

    #[test]
    fn tramos_entre_archivos() {
        let m = Meta::de_info(&info(&[(&["a"], 10), (&["vacio"], 0), (&["b"], 25)], 16, 3)).unwrap();
        assert_eq!(
            m.tramos(0, 0, 16),
            [
                Tramo { archivo: 0, en_archivo: 0, en_pieza: 0, largo: 10 },
                Tramo { archivo: 2, en_archivo: 0, en_pieza: 10, largo: 6 }
            ]
        );
        assert_eq!(m.tramos(2, 0, 3), [Tramo { archivo: 2, en_archivo: 22, en_pieza: 0, largo: 3 }]);
        assert_eq!(m.piezas_de(2), 0..3);
        assert_eq!(m.largo_de(2), 3);
    }
}
