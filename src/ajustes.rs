//! Lo que recuerda la app entre una vez y otra: por ahora, el idioma.
//!
//! Un archivo de texto en la carpeta de configuración de tu usuario:
//!   Windows  %APPDATA%\nitido-torrent\ajustes.txt
//!   Linux    ~/.config/nitido-torrent/ajustes.txt
//!   macOS    ~/Library/Application Support/nitido-torrent/ajustes.txt

use crate::idioma::{self, Idioma};
use std::path::PathBuf;

fn archivo() -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        var("APPDATA")?
    } else if cfg!(target_os = "macos") {
        var("HOME")?.join("Library/Application Support")
    } else {
        var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?
    };
    Some(base.join("nitido-torrent").join("ajustes.txt"))
}

pub fn cargar() {
    let s = archivo().and_then(|a| std::fs::read_to_string(a).ok()).unwrap_or_default();
    if let Some(i) = s.lines().find_map(|l| l.strip_prefix("idioma=")).and_then(Idioma::leer) {
        idioma::fijar(i);
    }
}

/// Cambia el idioma y lo recuerda. Si no se puede guardar, vale hasta cerrar.
pub fn cambiar_idioma(i: Idioma) {
    idioma::fijar(i);
    if let Some(a) = archivo() {
        let _ = std::fs::create_dir_all(a.parent().unwrap());
        let _ = std::fs::write(a, format!("idioma={}\n", i.codigo()));
    }
}
