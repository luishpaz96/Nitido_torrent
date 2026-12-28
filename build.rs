//! Le pone el icono y el nombre al `.exe`. En otros sistemas no hace nada.
//!
//! Los dos archivos de `recursos/windows` son el mismo recurso ya compilado
//! (cómo se generan está en `recursos/windows/nitido-torrent.rc`), así no hace
//! falta ninguna dependencia ni herramienta adicional.

use std::env::var;

fn main() {
    println!("cargo:rerun-if-changed=recursos/windows");
    let v = |n: &str| var(n).unwrap_or_default();
    if v("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    let archivo = match (v("CARGO_CFG_TARGET_ENV").as_str(), v("CARGO_CFG_TARGET_ARCH").as_str()) {
        ("msvc", _) => "nitido-torrent.res",
        ("gnu", "x86_64") => "nitido-torrent.o",
        _ => return,
    };
    println!("cargo:rustc-link-arg-bins={}/recursos/windows/{archivo}", v("CARGO_MANIFEST_DIR"));
}
