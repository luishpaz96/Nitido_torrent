//! Nitido Torrent: un cliente BitTorrent que se puede leer entero en una tarde.
//!
//! Aquí está el motor. Lo usan dos programas:
//!   `ventana/`      la aplicación con ventana propia
//!   `terminal.rs`   la versión de terminal

#![forbid(unsafe_code)]

pub mod ajustes;
pub mod asociar;
pub mod bencode;
mod conexion;
mod dht;
pub mod disco;
pub mod guardado;
pub mod idioma;
pub mod instancia;
pub mod magnet;
pub mod meta;
pub mod opciones;
pub mod red;
mod selector;
pub mod torrent;
mod trackers;

/// Reconoce un enlace magnet sin importar mayúsculas ni espacios delante.
pub fn es_magnet(s: &str) -> bool {
    s.trim_start().get(..7).is_some_and(|c| c.eq_ignore_ascii_case("magnet:"))
}
