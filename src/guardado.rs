//! Recuerda la lista de descargas entre una sesión y otra.
//!
//! Dentro de tu carpeta de descargas, en `.nitido/`, por cada torrent sin terminar:
//!   <id>.txt   el magnet, los archivos elegidos y si está en pausa
//!   <id>.info  los metadatos, para no tener que pedirlos otra vez
//! No se escribe nada en ningún otro sitio de tu equipo.

use crate::magnet::Magnet;
use crate::meta::{sha1, Meta};
use crate::red::{candado, hex};
use crate::torrent::{Fase, Sesion, Torrent};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

struct Guardado {
    dir: PathBuf,
    escrito: HashMap<String, String>,
}

impl Guardado {
    fn nuevo(ses: &Sesion) -> Guardado {
        Guardado { dir: ses.cfg.carpeta.join(".nitido"), escrito: HashMap::new() }
    }

    fn restaurar(&mut self, ses: &Sesion) {
        let Ok(l) = fs::read_dir(&self.dir) else { return };
        for p in l.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "txt")) {
            let Ok(s) = fs::read_to_string(&p) else { continue };
            let mut lineas = s.lines();
            let Ok(m) = Magnet::leer(lineas.next().unwrap_or("")) else { continue };
            let eleccion = lineas.next().unwrap_or("").to_string();
            let pausa = lineas.next() == Some("pausa");
            let id = hex(&m.info_hash);
            let meta = fs::read(p.with_extension("info"))
                .ok()
                .filter(|b| sha1(b) == m.info_hash)
                .and_then(|b| Meta::de_info(&b).ok());
            if let Ok(t) = ses.agregar(m, meta) {
                t.pausado.store(pausa, SeqCst);
                if let Some(q) = t.meta.get().and_then(|m| leer_eleccion(&eleccion, m.archivos.len(), 0)) {
                    let _ = t.elegir(q);
                }
                self.escrito.insert(id, s);
            }
        }
    }

    /// Pone al día los archivos; se llama cada par de segundos.
    fn sincronizar(&mut self, ses: &Sesion) {
        let vivos = candado(&ses.torrents).clone();
        let mut ahora = HashMap::new();
        for t in vivos.iter().filter(|t| t.fase() != Fase::Completo) {
            let id = hex(&t.magnet.info_hash);
            // Mientras revisa el disco aún no hay elección confirmada: se deja lo anterior.
            let s = match (t.fase(), self.escrito.get(&id)) {
                (Fase::Verificando, Some(s)) => s.clone(),
                _ => self.texto(t),
            };
            if self.escrito.get(&id) != Some(&s) {
                let _ = fs::create_dir_all(&self.dir);
                if let Some(m) = t.meta.get() {
                    let _ = fs::write(self.dir.join(format!("{id}.info")), &m.crudo);
                }
                if fs::write(self.dir.join(format!("{id}.txt")), &s).is_err() {
                    continue;
                }
            }
            ahora.insert(id, s);
        }
        for id in self.escrito.keys().filter(|k| !ahora.contains_key(*k)) {
            for ext in ["txt", "info"] {
                let _ = fs::remove_file(self.dir.join(format!("{id}.{ext}")));
            }
        }
        if ahora.is_empty() {
            let _ = fs::remove_dir(&self.dir); // sólo lo consigue si está vacía
        }
        self.escrito = ahora;
    }

    fn texto(&self, t: &Torrent) -> String {
        let e: Vec<String> = t.disco.get().map_or(Vec::new(), |d| {
            d.querido.iter().enumerate().filter(|(_, q)| **q).map(|(i, _)| i.to_string()).collect()
        });
        let pausa = if t.pausado.load(SeqCst) { "pausa" } else { "" };
        format!("{}\n{}\n{pausa}\n{}", t.magnet.escribir(), e.join(","), if t.meta.get().is_some() { "info" } else { "" })
    }
}

/// Restaura la lista y la mantiene al día hasta que se suelta.
pub struct Vigia {
    salir: Arc<AtomicBool>,
    hilo: Option<JoinHandle<()>>,
}

impl Vigia {
    pub fn nuevo(ses: Arc<Sesion>) -> Vigia {
        let salir = Arc::new(AtomicBool::new(false));
        let s = salir.clone();
        let mut g = Guardado::nuevo(&ses);
        g.restaurar(&ses);
        let hilo = std::thread::spawn(move || loop {
            for _ in 0..10 {
                if s.load(SeqCst) {
                    return g.sincronizar(&ses);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            g.sincronizar(&ses);
        });
        Vigia { salir, hilo: Some(hilo) }
    }
}

impl Drop for Vigia {
    fn drop(&mut self) {
        self.salir.store(true, SeqCst);
        if let Some(h) = self.hilo.take() {
            let _ = h.join();
        }
    }
}

/// Entiende listas como «1,3-5». `base` es el número del primer archivo.
pub fn leer_eleccion(s: &str, n: usize, base: usize) -> Option<Vec<bool>> {
    let mut r = vec![false; n];
    for parte in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = parte.split_once('-').unwrap_or((parte, parte));
        let a = a.trim().parse::<usize>().ok()?.checked_sub(base)?;
        let b = b.trim().parse::<usize>().ok()?.checked_sub(base)?;
        r.get_mut(a..=b)?.fill(true);
    }
    r.iter().any(|x| *x).then_some(r)
}

#[cfg(test)]
mod pruebas {
    use super::leer_eleccion;

    #[test]
    fn listas() {
        assert_eq!(leer_eleccion("1,3-4", 5, 1).unwrap(), [true, false, true, true, false]);
        for malo in ["", "0", "6", "4-2", "x", "1-99", "3-18446744073709551615"] {
            assert!(leer_eleccion(malo, 5, 1).is_none(), "{malo}");
        }
    }
}
