//! Que un clic en un enlace magnet abra Nitido Torrent.
//!
//! Sólo se hace si lo pides, sólo para tu usuario (sin permisos de
//! administrador) y se puede deshacer: se guarda qué programa los abría antes.
//!
//!   Windows  claves en HKEY_CURRENT_USER, escritas con `reg.exe`
//!   Linux    ~/.local/share/applications/nitido.desktop y `xdg-mime`
//!   macOS    no admitido: allí hace falta una aplicación empaquetada

use crate::idioma::Texto;
use crate::tr;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const POSIBLE: bool = cfg!(windows) || cfg!(all(unix, not(target_os = "macos")));

/// El símbolo del logo, para el menú de aplicaciones de Linux.
const ICONO: &str = include_str!("../recursos/icono.svg");

fn programa() -> Result<String, Texto> {
    let mut p = std::env::current_exe().map_err(|e| tr!("no sé dónde está el programa: {e}", "can't tell where the program is: {e}"))?;
    // Los enlaces los abre la ventana, aunque se pida desde la terminal.
    if p.file_stem().is_some_and(|n| n == "nitido-terminal") {
        p.set_file_name(format!("nitido-torrent{}", std::env::consts::EXE_SUFFIX));
        if !p.is_file() {
            return Err(tr!("no encuentro «nitido-torrent» junto a este programa", "can't find “nitido-torrent” next to this program"));
        }
    }
    p.into_os_string().into_string().map_err(|_| tr!("la ruta del programa tiene caracteres extraños", "the program's path has unusual characters"))
}

/// Herramienta del sistema por su ruta completa: así nadie puede colar otra
/// con el mismo nombre en la carpeta donde esté Nitido Torrent.
fn de_windows(nombre: &str) -> PathBuf {
    let raiz = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    raiz.join("System32").join(nombre)
}

/// Abre una carpeta con el explorador de archivos.
pub fn abrir_carpeta(ruta: &std::path::Path) {
    let mut c = if cfg!(windows) {
        Command::new(de_windows(r"..\explorer.exe"))
    } else {
        Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" })
    };
    let _ = c.arg(ruta).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

fn correr(mut c: Command) -> Option<String> {
    // Que no parpadee una ventana negra al consultar el registro.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    let s = c.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    s.status.success().then(|| String::from_utf8_lossy(&s.stdout).into_owned())
}

pub fn activo() -> bool {
    if cfg!(windows) {
        windows::activo()
    } else {
        POSIBLE && linux::activo()
    }
}

/// `opciones` son las que quieres que se usen también al abrir un enlace.
pub fn poner(opciones: &[String]) -> Result<Texto, Texto> {
    if cfg!(windows) {
        windows::poner(opciones)
    } else if POSIBLE {
        linux::poner(opciones)
    } else {
        Err(tr!("en macOS todavía hay que copiar y pegar el enlace", "on macOS you still need to copy and paste the link"))
    }
}

pub fn quitar() -> Result<Texto, Texto> {
    if cfg!(windows) {
        windows::quitar()
    } else if POSIBLE {
        linux::quitar()
    } else {
        Err(tr!("en macOS no hay nada que quitar", "there is nothing to remove on macOS"))
    }
}

mod windows {
    use super::*;
    use crate::magnet::codificar_pct;

    const CLASE: &str = r"HKCU\Software\Classes\magnet";
    const PROPIA: &str = r"HKCU\Software\Classes\Nitido.Magnet";
    const DATOS: &str = r"HKCU\Software\Nitido";
    const ANTERIOR: &str = r"HKCU\Software\Nitido\Anterior";
    const REGISTRADAS: &str = r"HKCU\Software\RegisteredApplications";
    const ELEGIDO: &str = r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\magnet\UserChoice";
    const MARCA: &str = "abrir \"%1\"";

    fn reg(args: &[&str]) -> Option<String> {
        let mut c = Command::new(de_windows("reg.exe"));
        c.args(args);
        correr(c)
    }

    fn escribir(clave: &str, nombre: Option<&str>, valor: &str) -> Result<(), Texto> {
        let mut a = vec!["add", clave];
        match nombre {
            Some(n) => a.extend(["/v", n]),
            None => a.push("/ve"),
        }
        a.extend(["/t", "REG_SZ", "/d", valor, "/f"]);
        reg(&a).map(|_| ()).ok_or_else(|| tr!("Windows no dejó guardar el cambio en el registro", "Windows didn't allow the change to be saved in the registry"))
    }

    /// `reg` responde en la codificación de la consola, así que la ruta se
    /// guarda aparte sólo con letras simples para poder compararla.
    fn huella() -> Option<String> {
        programa().ok().map(|p| codificar_pct(p.as_bytes()))
    }

    fn es_nuestra() -> bool {
        reg(&["query", &format!(r"{CLASE}\shell\open\command"), "/ve"]).is_some_and(|s| s.contains(MARCA))
    }

    /// Lo que el usuario eligió en Configuración manda sobre lo demás.
    fn otro_elegido() -> bool {
        reg(&["query", ELEGIDO, "/v", "ProgId"]).is_some_and(|s| !s.contains("Nitido.Magnet"))
    }

    pub fn activo() -> bool {
        let misma_ruta = huella().is_some_and(|h| {
            reg(&["query", DATOS, "/v", "Ruta"]).is_some_and(|s| s.split_whitespace().any(|x| x == h))
        });
        misma_ruta && es_nuestra() && !otro_elegido()
    }

    /// Reglas de comillas de Windows: las barras finales se duplican.
    pub fn citar(s: &str) -> Result<String, Texto> {
        if s.contains(['"', '%']) {
            return Err(tr!("la ruta «{s}» tiene comillas o «%»; muévelo a otra carpeta", "the path “{s}” has quotes or “%”; move it to another folder"));
        }
        let barras = s.len() - s.trim_end_matches('\\').len();
        Ok(format!("\"{s}{}\"", "\\".repeat(barras)))
    }

    pub fn orden(programa: &str, opciones: &[String]) -> Result<String, Texto> {
        let mut r = citar(programa)?;
        for o in opciones {
            r += " ";
            r += &citar(o)?;
        }
        Ok(format!("{r} {MARCA}"))
    }

    pub fn poner(opciones: &[String]) -> Result<Texto, Texto> {
        let orden = orden(&programa()?, opciones)?;
        if !es_nuestra() && reg(&["query", CLASE]).is_some() {
            reg(&["copy", CLASE, ANTERIOR, "/s", "/f"]).ok_or_else(|| tr!("no se pudo guardar la configuración anterior", "the previous setting couldn't be saved"))?;
        }
        for clase in [CLASE, PROPIA] {
            escribir(clase, None, "URL:Magnet link")?;
            escribir(clase, Some("URL Protocol"), "")?;
            escribir(&format!(r"{clase}\shell\open\command"), None, &orden)?;
        }
        // Para que aparezca en Configuración > Aplicaciones predeterminadas.
        let cap = format!(r"{DATOS}\Capabilities");
        escribir(&cap, Some("ApplicationName"), "Nitido Torrent")?;
        escribir(&cap, Some("ApplicationIcon"), &format!("{},0", programa()?))?;
        escribir(&cap, Some("ApplicationDescription"), "BitTorrent client")?;
        escribir(&format!(r"{cap}\URLAssociations"), Some("magnet"), "Nitido.Magnet")?;
        escribir(REGISTRADAS, Some("Nitido"), r"Software\Nitido\Capabilities")?;
        escribir(DATOS, Some("Ruta"), &huella().unwrap_or_default())?;
        Ok(if otro_elegido() {
            tr!(
                "Falta un paso: Windows tiene elegido otro programa. En Configuración, Aplicaciones, Aplicaciones \
                 predeterminadas, busca «magnet» y elige Nitido Torrent.",
                "One more step: Windows has another program selected. In Settings, Apps, Default apps, search for \
                 \u{201c}magnet\u{201d} and choose Nitido Torrent."
            )
        } else {
            tr!("Listo: los enlaces magnet se abrirán con Nitido Torrent. Si el navegador pregunta, acepta.", "Done: magnet links will open in Nitido Torrent. If your browser asks, accept.")
        })
    }

    pub fn quitar() -> Result<Texto, Texto> {
        if es_nuestra() {
            reg(&["delete", CLASE, "/f"]).ok_or_else(|| tr!("Windows no dejó quitar el cambio", "Windows didn't allow the change to be removed"))?;
            if reg(&["query", ANTERIOR]).is_some() {
                reg(&["copy", ANTERIOR, CLASE, "/s", "/f"]);
            }
        }
        reg(&["delete", PROPIA, "/f"]);
        reg(&["delete", REGISTRADAS, "/v", "Nitido", "/f"]);
        reg(&["delete", DATOS, "/f"]);
        Ok(tr!("Los enlaces magnet ya no se abren con Nitido Torrent.", "Magnet links no longer open in Nitido Torrent."))
    }
}

mod linux {
    use super::*;
    use std::fs;

    const TIPO: &str = "x-scheme-handler/magnet";
    const NOMBRE: &str = "nitido.desktop";

    fn archivo() -> Result<PathBuf, Texto> {
        let datos = std::env::var_os("XDG_DATA_HOME")
            .filter(|x| !x.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .ok_or_else(|| tr!("no encuentro tu carpeta personal", "can't find your home folder"))?;
        Ok(datos.join("applications").join(NOMBRE))
    }

    /// El icono va junto a los demás de tu usuario, en `icons`.
    fn icono() -> Result<PathBuf, Texto> {
        let datos = archivo()?.parent().and_then(|p| p.parent()).ok_or_else(|| tr!("ruta inesperada", "unexpected path"))?.to_path_buf();
        Ok(datos.join("icons/hicolor/scalable/apps/nitido-torrent.svg"))
    }

    fn xdg_mime(args: &[&str]) -> Option<String> {
        let mut c = Command::new("xdg-mime");
        c.args(args);
        correr(c).map(|s| s.trim().to_string())
    }

    /// Reglas de comillas de los archivos .desktop.
    pub fn citar(s: &str) -> Result<String, Texto> {
        if s.chars().any(|c| c.is_control()) {
            return Err(tr!("la ruta tiene caracteres extraños", "the path has unusual characters"));
        }
        // Sin comillas si no hacen falta: `xdg-open` a secas no las entiende.
        if s.chars().all(|c| c.is_alphanumeric() || "/._-:+,@".contains(c)) {
            return Ok(s.to_string());
        }
        let mut r = String::from("\"");
        for c in s.chars() {
            match c {
                // Se escapa dos veces: una por la cadena y otra por las comillas.
                '\\' => r.push_str(r"\\\\"),
                '"' | '`' | '$' => {
                    r.push_str(r"\\");
                    r.push(c);
                }
                '%' => r.push_str("%%"),
                c => r.push(c),
            }
        }
        Ok(r + "\"")
    }

    pub fn orden(programa: &str, opciones: &[String]) -> Result<String, Texto> {
        let mut r = citar(programa)?;
        for o in opciones {
            r += " ";
            r += &citar(o)?;
        }
        Ok(r + " abrir %u")
    }

    /// Qué programa abre los magnets ahora. `xdg-mime` a secas contesta vacío si
    /// la ruta lleva espacios; entonces se mira el archivo donde lo apunta.
    fn actual() -> Option<String> {
        let r = xdg_mime(&["query", "default", TIPO])?;
        if !r.is_empty() {
            return Some(r);
        }
        let conf = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|x| !x.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        let s = fs::read_to_string(conf.join("mimeapps.list")).unwrap_or_default();
        let linea = s.lines().find_map(|l| l.strip_prefix(TIPO)?.trim_start().strip_prefix('='));
        Some(linea.unwrap_or("").trim().trim_end_matches(';').to_string())
    }

    pub fn activo() -> bool {
        let Some(p) = programa().ok().and_then(|p| citar(&p).ok()) else { return false };
        archivo().ok().and_then(|a| fs::read_to_string(a).ok()).is_some_and(|s| s.contains(&format!("\nExec={p} ")))
            && actual().as_deref() == Some(NOMBRE)
    }

    fn anterior() -> Option<String> {
        let s = fs::read_to_string(archivo().ok()?).ok()?;
        s.lines().find_map(|l| l.strip_prefix("X-Nitido-Anterior=")).filter(|a| !a.is_empty()).map(String::from)
    }

    pub fn poner(opciones: &[String]) -> Result<Texto, Texto> {
        let a = archivo()?;
        let antes = actual().ok_or_else(|| tr!("falta la herramienta xdg-mime (paquete xdg-utils)", "the xdg-mime tool is missing (xdg-utils package)"))?;
        let antes = if antes == NOMBRE { anterior().unwrap_or_default() } else { antes };
        let s = format!(
            "[Desktop Entry]\nType=Application\nName=Nitido Torrent\nComment=BitTorrent client\nComment[es]=Cliente BitTorrent\nExec={}\nIcon=nitido-torrent\nTerminal=false\n\
             Categories=Network;FileTransfer;P2P;\nMimeType={TIPO};\nX-Nitido-Anterior={antes}\n",
            orden(&programa()?, opciones)?
        );
        let dir = a.parent().unwrap();
        fs::create_dir_all(dir).and_then(|_| fs::write(&a, s)).map_err(|e| tr!("no se pudo guardar: {e}", "couldn't save: {e}"))?;
        // Sin icono también funciona, así que un fallo aquí no detiene nada.
        if let Ok(i) = icono() {
            let _ = fs::create_dir_all(i.parent().unwrap()).and_then(|_| fs::write(&i, super::ICONO));
        }
        xdg_mime(&["default", NOMBRE, TIPO]).ok_or_else(|| tr!("xdg-mime no aceptó el cambio", "xdg-mime didn't accept the change"))?;
        Ok(tr!("Listo: los enlaces magnet se abrirán con Nitido Torrent. Si el navegador pregunta, acepta.", "Done: magnet links will open in Nitido Torrent. If your browser asks, accept."))
    }

    pub fn quitar() -> Result<Texto, Texto> {
        let antes = anterior();
        let era = actual().as_deref() == Some(NOMBRE);
        let _ = fs::remove_file(archivo()?);
        let _ = fs::remove_file(icono()?);
        if let Some(x) = antes.filter(|_| era) {
            xdg_mime(&["default", &x, TIPO]);
        }
        Ok(tr!("Los enlaces magnet ya no se abren con Nitido Torrent.", "Magnet links no longer open in Nitido Torrent."))
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn ordenes_bien_citadas() {
        let o = ["-o".to_string(), r"D:\Mis cosas\".to_string()];
        assert_eq!(
            windows::orden(r"C:\Users\José Luis\nitido.exe", &o).unwrap(),
            r#""C:\Users\José Luis\nitido.exe" "-o" "D:\Mis cosas\\" abrir "%1""#
        );
        assert!(windows::orden(r"C:\100%1\nitido.exe", &[]).is_err());
        assert_eq!(linux::orden("/home/a b/50%/$x", &[]).unwrap(), r#""/home/a b/50%%/\\$x" abrir %u"#);
        assert_eq!(linux::orden("/opt/nitido", &["--sin-dht".into()]).unwrap(), "/opt/nitido --sin-dht abrir %u");
        assert!(linux::orden("/a\nExec=malo", &[]).is_err());
    }
}
