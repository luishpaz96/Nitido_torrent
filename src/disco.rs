//! Lectura y escritura en disco.
//!
//! * Mientras se descarga, cada archivo se llama `nombre.part`; sólo recibe su
//!   nombre definitivo cuando todas sus piezas pasaron la comprobación SHA-1.
//! * Nunca se sobrescribe un archivo que ya existía con otro contenido.

use crate::idioma::Texto;
use crate::tr;
use crate::meta::{sha1, Meta};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;

pub struct Disco {
    base: PathBuf,
    meta: Arc<Meta>,
    pub querido: Vec<bool>,
    listo: Vec<AtomicBool>,
}

pub struct Revision {
    /// La pieza ya está comprobada, o pertenece sólo a archivos ya terminados.
    pub lista: Vec<bool>,
    /// Además se puede leer entera, así que se puede compartir.
    pub servible: Vec<bool>,
}

impl Disco {
    pub fn nuevo(base: PathBuf, meta: Arc<Meta>, querido: Vec<bool>) -> Disco {
        let listo = meta.archivos.iter().map(|_| AtomicBool::new(false)).collect();
        Disco { base, meta, querido, listo }
    }

    pub fn final_de(&self, i: usize) -> PathBuf {
        let mut p = self.base.clone();
        p.extend(&self.meta.archivos[i].ruta);
        p
    }

    fn parcial_de(&self, i: usize) -> PathBuf {
        let mut s = self.final_de(i).into_os_string();
        s.push(".part");
        s.into()
    }

    pub fn terminado(&self, i: usize) -> bool {
        self.listo[i].load(SeqCst)
    }

    pub fn todo_terminado(&self) -> bool {
        (0..self.listo.len()).all(|i| !self.querido[i] || self.meta.archivos[i].relleno || self.terminado(i))
    }

    fn se_escribe(&self, i: usize) -> bool {
        self.querido[i] && !self.meta.archivos[i].relleno
    }

    pub fn leer(&self, pieza: usize, desde: usize, largo: usize) -> io::Result<Vec<u8>> {
        let mut r = vec![0u8; largo];
        for t in self.meta.tramos(pieza, desde, largo) {
            if self.meta.archivos[t.archivo].relleno {
                continue;
            }
            let mut f = File::open(self.parcial_de(t.archivo)).or_else(|_| File::open(self.final_de(t.archivo)))?;
            f.seek(SeekFrom::Start(t.en_archivo))?;
            let a = t.en_pieza - desde;
            f.read_exact(&mut r[a..a + t.largo])?;
        }
        Ok(r)
    }

    pub fn escribir(&self, pieza: usize, datos: &[u8]) -> io::Result<()> {
        for t in self.meta.tramos(pieza, 0, datos.len()) {
            if !self.se_escribe(t.archivo) || self.terminado(t.archivo) {
                continue;
            }
            let ruta = self.parcial_de(t.archivo);
            if let Some(dir) = ruta.parent() {
                fs::create_dir_all(dir)?;
            }
            let mut f = OpenOptions::new().write(true).create(true).truncate(false).open(ruta)?;
            f.seek(SeekFrom::Start(t.en_archivo))?;
            f.write_all(&datos[t.en_pieza..t.en_pieza + t.largo])?;
        }
        Ok(())
    }

    /// Da a un archivo completo su nombre definitivo.
    pub fn finalizar(&self, i: usize) -> io::Result<()> {
        let (parcial, fin) = (self.parcial_de(i), self.final_de(i));
        if fin.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                tr!("ya existe «{}»; no se sobrescribe", "“{}” already exists; it won't be overwritten", fin.display()),
            ));
        }
        if let Ok(f) = File::open(&parcial) {
            let _ = f.sync_all();
        }
        fs::rename(parcial, fin)?;
        self.listo[i].store(true, SeqCst);
        Ok(())
    }

    /// Mira qué hay ya en disco, para continuar una descarga a medias.
    pub fn revisar(&self, mut avance: impl FnMut(usize) -> bool) -> Result<Revision, Texto> {
        let m = &self.meta;
        let n = m.piezas();
        let mut candidato = vec![false; m.archivos.len()];
        let mut hay = vec![false; m.archivos.len()];
        for (i, a) in m.archivos.iter().enumerate() {
            if a.relleno {
                hay[i] = true;
                candidato[i] = true;
                continue;
            }
            if !self.querido[i] {
                continue;
            }
            let fin = self.final_de(i);
            match fs::metadata(&fin) {
                Ok(md) if md.is_file() && md.len() == a.largo => {
                    candidato[i] = true;
                    hay[i] = true;
                }
                Ok(_) => return Err(self.conflicto(i)),
                Err(_) if a.largo == 0 => {
                    if let Some(d) = fin.parent() {
                        fs::create_dir_all(d)?;
                    }
                    OpenOptions::new().write(true).create_new(true).open(&fin)?;
                    candidato[i] = true;
                }
                Err(_) => hay[i] = self.parcial_de(i).is_file(),
            }
        }
        let mut r = Revision { lista: vec![false; n], servible: vec![false; n] };
        for p in 0..n {
            if !avance(p) {
                return Err(tr!("detenido", "stopped"));
            }
            let largo = m.largo_de(p);
            let tramos = m.tramos(p, 0, largo);
            if !tramos.iter().all(|t| hay[t.archivo]) {
                continue;
            }
            let bien = self.leer(p, 0, largo).is_ok_and(|d| sha1(&d) == m.huellas[p]);
            r.lista[p] = bien;
            r.servible[p] = bien;
            if !bien && tramos.iter().all(|t| candidato[t.archivo]) {
                let malo = tramos.iter().find(|t| !m.archivos[t.archivo].relleno).map_or(0, |t| t.archivo);
                return Err(self.conflicto(malo));
            }
        }
        for (i, c) in candidato.iter().enumerate() {
            self.listo[i].store(*c, SeqCst);
        }
        for p in 0..n {
            if !r.lista[p] {
                r.lista[p] = m
                    .tramos(p, 0, m.largo_de(p))
                    .iter()
                    .all(|t| !self.se_escribe(t.archivo) || self.terminado(t.archivo));
            }
        }
        Ok(r)
    }

    fn conflicto(&self, i: usize) -> Texto {
        let ruta = self.final_de(i);
        tr!(
            "Ya existe «{}» con otro contenido. Muévelo o cámbiale el nombre y vuelve a intentarlo.",
            "\u{201c}{}\u{201d} already exists with different content. Move or rename it and try again.",
            ruta.display()
        )
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::red::{aleatorio, hex};

    fn caso(querido: Vec<bool>) -> (Disco, Vec<u8>) {
        let datos: Vec<u8> = (0..70u8).map(|x| x.wrapping_mul(37)).collect();
        let mut m = Meta::de_info(&crate::meta::pruebas::info(&[(&["a"], 40), (&["b"], 30)], 16, 5)).unwrap();
        m.huellas = datos.chunks(16).map(sha1).collect();
        let base = std::env::temp_dir().join(format!("nitido-{}", hex(&aleatorio::<8>())));
        (Disco::nuevo(base, Arc::new(m), querido), datos)
    }

    #[test]
    fn descarga_reanuda_y_no_pisa() {
        let (d, datos) = caso(vec![true, true]);
        assert!(d.revisar(|_| true).unwrap().lista.iter().all(|x| !x));
        for p in [0, 2, 4] {
            d.escribir(p, &datos[p * 16..(p * 16 + 16).min(70)]).unwrap();
        }
        assert!(!d.final_de(0).exists());
        assert_eq!(d.revisar(|_| true).unwrap().lista, [true, false, true, false, true]);
        for p in [1, 3] {
            d.escribir(p, &datos[p * 16..p * 16 + 16]).unwrap();
        }
        d.finalizar(0).unwrap();
        d.finalizar(1).unwrap();
        assert!(d.todo_terminado());
        assert_eq!(fs::read(d.final_de(0)).unwrap(), &datos[..40]);
        assert_eq!(fs::read(d.final_de(1)).unwrap(), &datos[40..]);
        assert!(d.revisar(|_| true).unwrap().servible.iter().all(|x| *x));
        // Un archivo ajeno con el mismo nombre no se toca.
        fs::write(d.final_de(0), [9u8; 40]).unwrap();
        assert!(d.revisar(|_| true).is_err());
        fs::write(d.final_de(0), b"mio").unwrap();
        assert!(d.revisar(|_| true).is_err());
        assert_eq!(fs::read(d.final_de(0)).unwrap(), b"mio");
        fs::remove_dir_all(&d.base).unwrap();
    }

    #[test]
    fn solo_un_archivo() {
        let (d, datos) = caso(vec![false, true]);
        for p in 2..5 {
            d.escribir(p, &datos[p * 16..(p * 16 + 16).min(70)]).unwrap();
        }
        d.finalizar(1).unwrap();
        assert!(d.todo_terminado());
        assert!(!d.final_de(0).exists() && !d.parcial_de(0).exists());
        assert_eq!(fs::read(d.final_de(1)).unwrap(), &datos[40..]);
        // La pieza 2 comparte bytes con el archivo no elegido: vale, pero no se puede compartir.
        let r = d.revisar(|_| true).unwrap();
        assert!(r.lista[2] && !r.servible[2] && r.servible[3]);
        fs::remove_dir_all(&d.base).unwrap();
    }
}
