//! Opciones comunes a la ventana y a la terminal.

use crate::torrent::Config;
use std::path::PathBuf;

pub const AYUDA: &str = "\
Opciones:
  -o, --carpeta RUTA    dónde guardar (por defecto, «Nitido Torrent» en tus descargas)
      --subida KB       límite de subida en KB/s
      --sin-subir       no enviar nada a otros peers (suele ir más lento)
      --sembrar         seguir compartiendo al terminar
      --sin-dht         usar sólo los trackers del magnet
      --peers N         máximo de conexiones a la vez (60)
      --puerto N        aceptar conexiones entrantes en ese puerto (por defecto, ninguna)
      --verboso         contar en pantalla cada conexión
      --red-local       permitir peers y trackers de tu propia red
      --dht-nodo H:P    nodo de entrada a la DHT (se puede repetir)
";

pub struct Opciones {
    pub cfg: Config,
    /// Tal como se escribieron, para repetirlas al abrir desde un enlace.
    pub escritas: Vec<String>,
}

impl Default for Opciones {
    fn default() -> Self {
        let cfg = Config {
            carpeta: carpeta_por_defecto(),
            max_peers: 60,
            limite_subida: None,
            compartir: true,
            sembrar: false,
            usar_dht: true,
            puerto: None,
            permitir_local: false,
            dht_nodos: Vec::new(),
            verboso: false,
        };
        Opciones { cfg, escritas: Vec::new() }
    }
}

fn numero<T: std::str::FromStr>(s: &str) -> Result<T, String> {
    s.parse().map_err(|_| format!("«{s}» no es un número válido"))
}

impl Opciones {
    /// Atiende `a` si es una de las opciones comunes; si no, devuelve `false`.
    pub fn leer(&mut self, a: &str, args: &mut dyn Iterator<Item = String>) -> Result<bool, String> {
        let mut usado = None;
        let mut valor = || -> Result<String, String> {
            let v = args.next().ok_or(format!("a «{a}» le falta su valor"))?;
            usado = Some(v.clone());
            Ok(v)
        };
        let c = &mut self.cfg;
        match a {
            "-o" | "--carpeta" => {
                // Ruta completa: un enlace puede abrirse desde cualquier sitio.
                let aqui = std::env::current_dir().map_err(|e| e.to_string())?;
                c.carpeta = aqui.join(valor()?);
                usado = Some(c.carpeta.to_str().ok_or("esa ruta tiene caracteres extraños")?.to_string());
            }
            "--subida" => c.limite_subida = Some(numero::<u64>(&valor()?)?.clamp(1, 1 << 30) * 1000),
            "--sin-subir" => c.compartir = false,
            "--sembrar" => c.sembrar = true,
            "--sin-dht" => c.usar_dht = false,
            "--peers" => c.max_peers = numero::<usize>(&valor()?)?.clamp(1, 500),
            "--puerto" => c.puerto = Some(numero(&valor()?)?),
            "--verboso" => c.verboso = true,
            "--red-local" => c.permitir_local = true,
            "--dht-nodo" => c.dht_nodos.push(valor()?),
            _ => return Ok(false),
        }
        self.escritas.push(a.to_string());
        self.escritas.extend(usado);
        Ok(true)
    }
}

fn carpeta_por_defecto() -> PathBuf {
    let casa = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    let descargas = casa
        .and_then(|c| ["Downloads", "Descargas"].iter().map(|d| c.join(d)).find(|d| d.is_dir()))
        .unwrap_or_else(|| PathBuf::from("."));
    // Hasta la versión 0.2 se llamaba «Nitido»: quien ya la tenga la sigue
    // usando, para no perder de vista sus descargas a medias.
    let (nueva, antigua) = (descargas.join("Nitido Torrent"), descargas.join("Nitido"));
    if !nueva.exists() && antigua.join(".nitido").is_dir() {
        antigua
    } else {
        nueva
    }
}
