//! La versión de terminal: el mismo motor, sin ventana.

#![forbid(unsafe_code)]

use nitido_torrent::magnet::Magnet;
use nitido_torrent::meta::{es_peligroso, Meta};
use nitido_torrent::opciones::{self, Opciones};
use nitido_torrent::red::tamano;
use nitido_torrent::torrent::{Fase, Sesion, Torrent};
use nitido_torrent::{asociar, es_magnet, guardado};
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const AYUDA: &str = "\
Nitido Torrent para la terminal.

Uso:
  nitido-terminal ver   \"<magnet o .torrent>\"  muestra qué contiene, sin bajarlo
  nitido-terminal bajar \"<magnet o .torrent>\"  lo baja
  nitido-terminal asociar                      los clics en magnets abrirán la ventana
  nitido-terminal desasociar                   deshace lo anterior

Pon siempre el magnet entre comillas: lleva «&», que la terminal interpreta.

Con «bajar» puedes añadir:
      --archivos LISTA  sólo esos archivos, p. ej. 1,3-5 (los números salen con «ver»)

";

#[derive(Default)]
struct Orden {
    accion: String,
    objetivo: String,
    archivos: Option<String>,
    opciones: Opciones,
}

fn leer_orden() -> Result<Option<Orden>, String> {
    let mut o = Orden::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if o.opciones.leer(&a, &mut args)? {
            continue;
        }
        match a.as_str() {
            "-h" | "--help" | "--ayuda" => return Ok(None),
            "--archivos" => o.archivos = Some(args.next().ok_or("a «--archivos» le falta la lista")?),
            "ver" | "bajar" | "asociar" | "desasociar" if o.accion.is_empty() => o.accion = a,
            x if x.starts_with('-') => return Err(format!("no conozco la opción «{x}»")),
            _ if o.objetivo.is_empty() => o.objetivo = a,
            x => return Err(format!("sobra «{x}» (¿pusiste el magnet entre comillas?)")),
        }
    }
    if o.accion.is_empty() && o.objetivo.is_empty() {
        return Ok(None);
    }
    if o.accion.is_empty() {
        o.accion = "bajar".into();
    }
    if matches!(o.accion.as_str(), "ver" | "bajar") && o.objetivo.is_empty() {
        return Err("falta el magnet o el archivo .torrent".into());
    }
    Ok(Some(o))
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
    let ses = Sesion::nueva(o.opciones.cfg)?;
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

fn main() {
    let r = match leer_orden() {
        Ok(None) => return print!("{AYUDA}{}", opciones::AYUDA),
        Ok(Some(o)) => match o.accion.as_str() {
            "asociar" => asociar::poner(&o.opciones.escritas).map(|m| println!("{m}")),
            "desasociar" => asociar::quitar().map(|m| println!("{m}")),
            _ => terminal(o),
        },
        Err(e) => Err(format!("{e}\nEscribe «nitido-terminal --ayuda» para ver las opciones.")),
    };
    if let Err(e) = r {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}
