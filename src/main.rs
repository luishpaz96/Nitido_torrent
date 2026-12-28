//! Nítido: un cliente BitTorrent que se puede leer entero en una tarde.

#![forbid(unsafe_code)]

mod asociar;
mod bencode;
mod conexion;
mod dht;
mod disco;
mod guardado;
mod magnet;
mod meta;
mod red;
mod selector;
mod servidor;
mod torrent;
mod trackers;

use magnet::Magnet;
use meta::{es_peligroso, Meta};
use red::tamano;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use torrent::{Config, Fase, Sesion, Torrent};

const AYUDA: &str = r#"Nítido, un cliente BitTorrent pequeño y transparente.

Uso:
  nitido                              abre la interfaz en tu navegador
  nitido ver   "<magnet o .torrent>"  muestra qué contiene, sin bajarlo
  nitido bajar "<magnet o .torrent>"  lo baja desde la terminal
  nitido asociar                      los clics en enlaces magnet abrirán Nítido
  nitido desasociar                   deshace lo anterior

Pon siempre el magnet entre comillas: lleva «&», que la terminal interpreta.

Opciones:
  -o, --carpeta RUTA    dónde guardar (por defecto, «Nitido» en tus descargas)
      --archivos LISTA  sólo esos archivos, p. ej. 1,3-5 (los números salen con «ver»)
      --subida KB       límite de subida en KB/s
      --sin-subir       no enviar nada a otros peers (suele ir más lento)
      --sembrar         seguir compartiendo al terminar
      --sin-dht         usar sólo los trackers del magnet
      --peers N         máximo de conexiones a la vez (60)
      --puerto N        aceptar conexiones entrantes en ese puerto (por defecto, ninguna)
      --puerto-interfaz N   puerto fijo para la interfaz
      --sin-navegador   no abrir el navegador automáticamente
      --verboso         contar en pantalla cada conexión
      --red-local       permitir peers y trackers de tu propia red
      --dht-nodo H:P    nodo de entrada a la DHT (se puede repetir)
"#;

fn carpeta_por_defecto() -> PathBuf {
    let casa = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    casa.and_then(|c| ["Downloads", "Descargas"].iter().map(|d| c.join(d)).find(|d| d.is_dir()))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Nitido")
}

struct Orden {
    accion: String,
    objetivo: String,
    archivos: Option<String>,
    navegador: bool,
    puerto_interfaz: u16,
    /// Opciones tal como se escribieron, para «asociar».
    opciones: Vec<String>,
    cfg: Config,
}

fn leer_orden() -> Result<Option<Orden>, String> {
    let mut o = Orden {
        accion: String::new(),
        objetivo: String::new(),
        archivos: None,
        navegador: true,
        puerto_interfaz: 0,
        opciones: Vec::new(),
        cfg: Config {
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
        },
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        // Un enlace lo escribe un desconocido: nada de lo que venga después de
        // «abrir» se interpreta como opción.
        if a == "abrir" && o.accion.is_empty() {
            let resto: Vec<String> = args.collect();
            if resto.len() != 1 || !es_magnet(&resto[0]) {
                return Err("el enlace que llegó no es un magnet válido".into());
            }
            o.accion = a;
            o.objetivo = resto.into_iter().next().unwrap();
            break;
        }
        let mut dado = None;
        let mut valor = || {
            dado = args.next();
            dado.clone().ok_or(format!("a «{a}» le falta su valor"))
        };
        fn num<T: std::str::FromStr>(s: String) -> Result<T, String> {
            s.parse().map_err(|_| format!("«{s}» no es un número válido"))
        }
        match a.as_str() {
            "-h" | "--help" | "--ayuda" => return Ok(None),
            "-o" | "--carpeta" => {
                // Ruta completa: el enlace puede abrirse desde cualquier sitio.
                let aqui = std::env::current_dir().map_err(|e| e.to_string())?;
                o.cfg.carpeta = aqui.join(valor()?);
                let ruta = o.cfg.carpeta.to_str().ok_or("esa ruta tiene caracteres extraños")?.to_string();
                dado = Some(ruta);
            }
            "--archivos" => o.archivos = Some(valor()?),
            "--subida" => o.cfg.limite_subida = Some(num::<u64>(valor()?)?.clamp(1, 1 << 30) * 1000),
            "--sin-subir" => o.cfg.compartir = false,
            "--sembrar" => o.cfg.sembrar = true,
            "--sin-dht" => o.cfg.usar_dht = false,
            "--peers" => o.cfg.max_peers = num::<usize>(valor()?)?.clamp(1, 500),
            "--puerto" => o.cfg.puerto = Some(num(valor()?)?),
            "--puerto-interfaz" => o.puerto_interfaz = num(valor()?)?,
            "--sin-navegador" => o.navegador = false,
            "--verboso" => o.cfg.verboso = true,
            "--red-local" => o.cfg.permitir_local = true,
            "--dht-nodo" => o.cfg.dht_nodos.push(valor()?),
            "ver" | "bajar" | "asociar" | "desasociar" if o.accion.is_empty() => {
                o.accion = a;
                continue;
            }
            x if x.starts_with('-') => return Err(format!("no conozco la opción «{x}»")),
            _ if o.objetivo.is_empty() => {
                o.objetivo = a;
                continue;
            }
            x => return Err(format!("sobra «{x}» (¿pusiste el magnet entre comillas?)")),
        }
        if !matches!(a.as_str(), "--sin-navegador" | "--archivos") {
            o.opciones.push(a);
            o.opciones.extend(dado);
        }
    }
    if matches!(o.accion.as_str(), "ver" | "bajar") && o.objetivo.is_empty() {
        return Err("falta el magnet o el archivo .torrent".into());
    }
    if o.accion.is_empty() && !o.objetivo.is_empty() {
        o.accion = "bajar".into();
    }
    Ok(Some(o))
}

fn es_magnet(s: &str) -> bool {
    s.trim_start().get(..7).is_some_and(|c| c.eq_ignore_ascii_case("magnet:"))
}

fn abrir_objetivo(s: &str) -> Result<(Magnet, Option<Meta>), String> {
    if es_magnet(s) {
        return Ok((Magnet::leer(s)?, None));
    }
    let b = std::fs::read(Path::new(s)).map_err(|e| format!("no se pudo abrir «{s}»: {e}"))?;
    let (m, meta) = Meta::de_torrent(&b)?;
    Ok((m, Some(meta)))
}

fn listar(m: &Meta) {
    println!("{} ({})\n", m.nombre, tamano(m.total));
    for (i, a) in m.archivos.iter().enumerate().filter(|(_, a)| !a.relleno) {
        let aviso = if es_peligroso(a.ruta.last().unwrap()) { "   <- ¡puede ejecutar programas!" } else { "" };
        println!("  {:>3}. {:>9}  {}{aviso}", i + 1, tamano(a.largo), a.ruta.join("/"));
    }
    println!();
}

/// Una línea que se reescribe en la terminal; en un archivo, una cada 10 s.
struct Linea {
    ultima: Option<Instant>,
    tty: bool,
}

const ANCHO: usize = 79;

impl Linea {
    fn poner(&mut self, s: &str) {
        if self.tty {
            // Relleno con espacios en vez de códigos ANSI, que la consola
            // clásica de Windows no entiende.
            let s: String = s.chars().take(ANCHO).collect();
            print!("\r{s:<ANCHO$}");
            let _ = std::io::stdout().flush();
        } else if self.ultima.map_or(true, |t| t.elapsed() > Duration::from_secs(10)) {
            println!("{s}");
            self.ultima = Some(Instant::now());
        }
    }
    fn cerrar(&mut self) {
        if self.tty {
            print!("\r{:<ANCHO$}\r", "");
        }
    }
}

fn terminal(o: Orden) -> Result<(), String> {
    let (m, meta) = abrir_objetivo(&o.objetivo)?;
    let solo_ver = o.accion == "ver";
    if solo_ver {
        if let Some(meta) = meta {
            listar(&meta);
            return Ok(());
        }
    }
    let ses = Sesion::nueva(o.cfg)?;
    let t = ses.agregar(m, meta)?;
    let r = seguir(&t, solo_ver, o.archivos.as_deref());
    ses.cerrar();
    r
}

fn seguir(t: &Arc<Torrent>, solo_ver: bool, archivos: Option<&str>) -> Result<(), String> {
    let mut l = Linea { ultima: None, tty: std::io::stdout().is_terminal() };
    let inicio = Instant::now();
    loop {
        match t.fase() {
            Fase::Metadatos => l.poner(&format!(
                "Buscando «{}»: {} peers, {} conectados ({} s)",
                t.nombre().chars().take(30).collect::<String>(), t.conocidos(), t.conectados(), inicio.elapsed().as_secs()
            )),
            Fase::Elegir => {
                l.cerrar();
                let m = t.meta.get().unwrap();
                listar(m);
                if solo_ver {
                    return Ok(());
                }
                t.elegir(decidir(m, archivos)?)?;
                while t.fase() == Fase::Elegir {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            Fase::Verificando => {
                let n = t.meta.get().map_or(1, |m| m.piezas());
                let p = t.revisadas.load(std::sync::atomic::Ordering::SeqCst);
                l.poner(&format!("Revisando lo que ya hay en disco: {}%", p * 100 / n));
            }
            Fase::Descargando => {
                let (h, q) = t.avance();
                let (vb, vs) = t.velocidad();
                let pct = if q == 0 { 100.0 } else { h as f64 * 100.0 / q as f64 };
                let lleno = (pct / 10.0) as usize;
                let falta = if vb > 1.0 { format!(", faltan {}", duracion((q - h) as f64 / vb)) } else { String::new() };
                l.poner(&format!(
                    "[{}{}] {pct:.1}%  baja {}/s, sube {}/s, {} peers{falta}",
                    "#".repeat(lleno), ".".repeat(10 - lleno), tamano(vb as u64), tamano(vs as u64), t.conectados()
                ));
            }
            Fase::Completo => {
                l.cerrar();
                let d = t.disco.get().unwrap();
                let m = t.meta.get().unwrap();
                println!("Listo. Todas las piezas pasaron la comprobación.");
                for i in (0..m.archivos.len()).filter(|&i| d.querido[i] && !m.archivos[i].relleno).take(20) {
                    println!("  {}", d.final_de(i).display());
                }
                if !t.cfg.sembrar {
                    return Ok(());
                }
                println!("Compartiendo con otros. Ctrl+C para salir.");
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                    l.poner(&format!("Subido {} a {} peers", tamano(t.subido.load(std::sync::atomic::Ordering::SeqCst)), t.conectados()));
                }
            }
            Fase::Error => {
                l.cerrar();
                return Err(t.error());
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn decidir(m: &Meta, archivos: Option<&str>) -> Result<Vec<bool>, String> {
    if let Some(s) = archivos {
        return guardado::leer_eleccion(s, m.archivos.len(), 1)
            .ok_or(format!("«{s}» no corresponde a los archivos de la lista"));
    }
    let q: Vec<bool> = m.archivos.iter().map(|a| !es_peligroso(a.ruta.last().unwrap())).collect();
    let omitidos = q.iter().filter(|x| !**x).count();
    if omitidos > 0 {
        println!("Por seguridad se omiten {omitidos} archivos que pueden ejecutar programas.");
        println!("Si de verdad los quieres, elígelos con --archivos.\n");
    }
    if !m.archivos.iter().zip(&q).any(|(a, q)| *q && !a.relleno) {
        return Err("no queda nada que bajar".into());
    }
    Ok(q)
}

fn duracion(s: f64) -> String {
    let s = s as u64;
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} min", s / 60),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

fn interfaz(o: Orden) -> Result<(), String> {
    let magnet = if o.accion == "abrir" { Some(Magnet::leer(&o.objetivo)?) } else { None };
    if let Some(a) = servidor::Abierta::buscar(&o.cfg.carpeta) {
        a.mostrar(magnet.as_ref(), o.navegador);
        return Ok(());
    }
    servidor::servir(Sesion::nueva(o.cfg)?, o.puerto_interfaz, o.navegador, magnet, o.opciones)
}

fn main() {
    // Con doble clic o desde un enlace, la ventana se cerraría sin dejar leer el error.
    let suelta = cfg!(windows) && std::env::args().nth(1).map_or(true, |_| std::env::args().any(|a| a == "abrir"));
    let r = match leer_orden() {
        Ok(None) => return print!("{AYUDA}"),
        Ok(Some(o)) => match o.accion.as_str() {
            "" | "abrir" => interfaz(o),
            "asociar" => asociar::poner(&o.opciones).map(|m| println!("{m}")),
            "desasociar" => asociar::quitar().map(|m| println!("{m}")),
            _ => terminal(o),
        },
        Err(e) => Err(format!("{e}\nEscribe «nitido --ayuda» para ver las opciones.")),
    };
    if let Err(e) = r {
        eprintln!("Error: {e}");
        if suelta {
            eprintln!("\nPulsa Enter para cerrar.");
            let _ = std::io::stdin().read_line(&mut String::new());
        }
        std::process::exit(1);
    }
}
