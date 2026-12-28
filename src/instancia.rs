//! Una sola ventana por carpeta.
//!
//! Al hacer clic en un magnet, el sistema arranca otra copia del programa. Esa
//! copia busca la ventana que ya está abierta, le pasa el enlace y termina.
//!
//! La ventana escucha en 127.0.0.1 (sólo este equipo) y anota su puerto y una
//! clave aleatoria en `.nitido/sesion`, que sólo tu usuario puede leer. Sin la
//! clave no hace caso, así que una página web no puede mandarle nada. Lo único
//! que entiende es «muéstrate» y «agrega este magnet».

use crate::es_magnet;
use crate::red::{aleatorio, hex};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MOSTRAR: &str = "mostrar";
const MAX: usize = 64 << 10;

fn nota(carpeta: &Path) -> PathBuf {
    carpeta.join(".nitido").join("sesion")
}

fn leer_linea(s: &mut TcpStream) -> Option<String> {
    let hasta = Instant::now() + Duration::from_secs(3);
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let (mut b, mut tmp) = (Vec::new(), [0u8; 4096]);
    while !b.contains(&b'\n') {
        let n = s.read(&mut tmp).ok().filter(|n| *n > 0)?;
        b.extend_from_slice(&tmp[..n]);
        if b.len() > MAX || Instant::now() > hasta {
            return None;
        }
    }
    let fin = b.iter().position(|c| *c == b'\n')?;
    String::from_utf8(b[..fin].to_vec()).ok()
}

/// Si ya hay una ventana con esta carpeta, le entrega el enlace (o le pide que
/// se muestre). Devuelve `true` si contestó.
pub fn avisar_a_la_abierta(carpeta: &Path, magnet: Option<&str>) -> bool {
    let intento = || {
        let s = std::fs::read_to_string(nota(carpeta)).ok()?;
        let (puerto, clave) = s.trim().split_once(' ')?;
        let d = SocketAddr::from(([127, 0, 0, 1], puerto.parse().ok()?));
        // Pudo cerrarse de golpe y dejar la nota: sólo cuenta si responde.
        let mut c = TcpStream::connect_timeout(&d, Duration::from_secs(2)).ok()?;
        writeln!(c, "{clave} {}", magnet.unwrap_or(MOSTRAR)).ok()?;
        (leer_linea(&mut c)? == "ok").then_some(())
    };
    intento().is_some()
}

/// Mientras exista, esta ventana recibe los enlaces de su carpeta.
pub struct Instancia {
    nota: PathBuf,
}

impl Instancia {
    pub fn anunciar(carpeta: &Path, recibir: impl Fn(Option<String>) + Send + 'static) -> std::io::Result<Instancia> {
        let l = TcpListener::bind(("127.0.0.1", 0))?;
        let clave = hex(&aleatorio::<16>());
        let nota = nota(carpeta);
        std::fs::create_dir_all(nota.parent().unwrap())?;
        let _ = std::fs::remove_file(&nota);
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        write!(o.open(&nota)?, "{} {clave}", l.local_addr()?.port())?;
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let Some(linea) = leer_linea(&mut c) else { continue };
                let Some(orden) = linea.strip_prefix(&clave).and_then(|r| r.strip_prefix(' ')) else { continue };
                if orden == MOSTRAR || es_magnet(orden) {
                    let _ = c.write_all(b"ok\n");
                    recibir(es_magnet(orden).then(|| orden.to_string()));
                }
            }
        });
        Ok(Instancia { nota })
    }
}

impl Drop for Instancia {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.nota);
        let _ = std::fs::remove_dir(self.nota.parent().unwrap()); // sólo si quedó vacía
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn entrega_enlaces_y_pide_clave() {
        let dir = std::env::temp_dir().join(format!("nitido-{}", hex(&aleatorio::<8>())));
        assert!(!avisar_a_la_abierta(&dir, None));
        let (tx, rx) = channel();
        let i = Instancia::anunciar(&dir, move |m| tx.send(m).unwrap()).unwrap();
        assert!(avisar_a_la_abierta(&dir, None));
        assert!(avisar_a_la_abierta(&dir, Some("magnet:?xt=x")));
        assert_eq!((rx.recv().unwrap(), rx.recv().unwrap().as_deref()), (None, Some("magnet:?xt=x")));
        // Otra orden, otra clave o una petición web: ni caso.
        assert!(!avisar_a_la_abierta(&dir, Some("borrar todo")));
        let s = std::fs::read_to_string(nota(&dir)).unwrap();
        let puerto: u16 = s.split(' ').next().unwrap().parse().unwrap();
        for malo in ["0123 mostrar\n", "POST / HTTP/1.1\r\n\r\nmagnet:?xt=x\n"] {
            let mut c = TcpStream::connect(("127.0.0.1", puerto)).unwrap();
            c.write_all(malo.as_bytes()).unwrap();
            assert_eq!(leer_linea(&mut c), None);
        }
        assert!(rx.try_recv().is_err());
        drop(i);
        assert!(!dir.join(".nitido").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
