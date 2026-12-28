//! Una copia del estado de cada torrent, para dibujar sin frenar al motor.

use nitido_torrent::idioma::Texto;
use nitido_torrent::meta::es_peligroso;
use nitido_torrent::red::{candado, tamano};
use nitido_torrent::torrent::{Fase, Torrent};
use nitido_torrent::tr;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Arc;

pub struct Archivo {
    pub indice: usize,
    pub nombre: String,
    pub total: u64,
    pub hechos: u64,
    pub querido: bool,
    pub riesgo: bool,
}

pub struct Foto {
    pub t: Arc<Torrent>,
    pub id: [u8; 20],
    pub nombre: String,
    pub fase: Fase,
    pub pausado: bool,
    pub hechos: u64,
    pub total: u64,
    pub baja: f64,
    pub subido: u64,
    pub conectados: usize,
    pub conocidos: usize,
    pub sin_fuente: usize,
    pub mapa: String,
    pub archivos: Vec<Archivo>,
    /// (a quién, qué contestó)
    pub fuentes: Vec<(Texto, Texto)>,
    pub peers: Vec<(String, Texto)>,
}

fn duracion(s: f64) -> Texto {
    let s = s as u64;
    match s {
        0..=59 => tr!("menos de un minuto", "less than a minute"),
        60..=3599 => tr!("{} min", "{} min", s / 60),
        3600..=172_799 => tr!("{} h {} min", "{} h {} min", s / 3600, s % 3600 / 60),
        _ => tr!("más de dos días", "more than two days"),
    }
}

impl Foto {
    pub fn tomar(t: &Arc<Torrent>, detalle: bool, celdas: usize) -> Foto {
        let fase = t.fase();
        let (hechos, total) = t.avance();
        let sel = candado(&t.selector);
        let (mapa, sin_fuente) = sel.as_ref().map(|s| (s.mapa(celdas), s.sin_fuente())).unwrap_or_default();
        let mut archivos = Vec::new();
        if let Some(m) = t.meta.get().filter(|_| detalle || fase == Fase::Elegir) {
            for (indice, a) in m.archivos.iter().enumerate().filter(|(_, a)| !a.relleno) {
                // La carpeta raíz ya es el título: no hace falta repetirla.
                let ruta = if a.ruta.len() > 1 { &a.ruta[1..] } else { &a.ruta[..] };
                archivos.push(Archivo {
                    indice,
                    nombre: ruta.join("/"),
                    total: a.largo,
                    hechos: sel.as_ref().map_or(0, |s| s.bytes_hechos(indice)),
                    querido: t.disco.get().map_or(true, |d| d.querido[indice]),
                    riesgo: a.ruta.last().is_some_and(|n| es_peligroso(n)),
                });
            }
        }
        drop(sel);
        let (mut fuentes, mut peers) = (Vec::new(), Vec::new());
        if detalle {
            fuentes.extend(t.trackers.iter().map(|x| (tr!("{}", "{}", x.url), candado(&x.estado).clone())));
            let dht = if t.cfg.usar_dht { candado(&t.dht_estado).clone() } else { tr!("desactivada", "off") };
            fuentes.push((tr!("DHT, la red pública sin servidor central", "DHT, the public network with no central server"), dht));
            let mut l: Vec<_> = candado(&t.peers).values().filter(|f| f.conectado.load(SeqCst)).cloned().collect();
            l.sort_by_key(|f| std::cmp::Reverse(f.bajado.load(SeqCst)));
            peers.extend(l.iter().map(|f| {
                let (b, s) = (tamano(f.bajado.load(SeqCst)), tamano(f.subido.load(SeqCst)));
                (format!("{}   {}", f.dir, candado(&f.cliente)), tr!("recibido {b}, enviado {s}", "received {b}, sent {s}"))
            }));
        }
        Foto {
            id: t.magnet.info_hash,
            nombre: t.nombre(),
            fase,
            pausado: t.pausado.load(SeqCst),
            hechos,
            total,
            baja: t.velocidad().0,
            subido: t.subido.load(SeqCst),
            conectados: t.conectados(),
            conocidos: t.conocidos(),
            sin_fuente,
            mapa,
            archivos,
            fuentes,
            peers,
            t: t.clone(),
        }
    }

    pub fn porcentaje(&self) -> u64 {
        if self.total == 0 { 0 } else { (self.hechos as u128 * 100 / self.total as u128) as u64 }
    }

    pub fn siembra(&self) -> bool {
        self.fase == Fase::Completo && self.t.cfg.sembrar
    }

    pub fn se_puede_pausar(&self) -> bool {
        matches!(self.fase, Fase::Metadatos | Fase::Descargando) || self.siembra()
    }

    /// Qué está pasando, en una frase.
    pub fn frase(&self) -> Texto {
        if self.fase == Fase::Error {
            return self.t.error();
        }
        if self.pausado && self.fase != Fase::Elegir {
            return tr!("En pausa.", "Paused.");
        }
        let gente = Texto::cuantos(self.conectados, ["peer", "peers"], ["peer", "peers"]);
        let hallados =
            Texto::cuantos(self.conocidos, ["peer encontrado", "peers encontrados"], ["peer found", "peers found"]);
        let buscando = || tr!("Buscando quién lo tiene…", "Looking for someone who has it…");
        match self.fase {
            Fase::Metadatos if self.conocidos == 0 => buscando(),
            Fase::Metadatos => tr!(
                "Preguntando qué archivos contiene. {hallados}, {} conectados.",
                "Asking which files it contains. {hallados}, {} connected.",
                self.conectados
            ),
            Fase::Elegir => tr!("Elige qué quieres bajar.", "Choose what to download."),
            Fase::Verificando => {
                let n = self.t.meta.get().map_or(1, |m| m.piezas());
                tr!(
                    "Revisando lo que ya hay en tu disco: {} %.",
                    "Checking what's already on your disk: {}%.",
                    self.t.revisadas.load(SeqCst) * 100 / n
                )
            }
            Fase::Completo if self.siembra() => {
                tr!("Listo y comprobado. Compartiendo con {gente}.", "Done and checked. Sharing with {gente}.")
            }
            Fase::Completo => {
                tr!("Listo. Todas las piezas pasaron la comprobación.", "Done. Every piece passed the check.")
            }
            _ if self.conectados == 0 && self.conocidos == 0 => buscando(),
            _ if self.conectados == 0 => tr!("Intentando conectar. {hallados}.", "Trying to connect. {hallados}."),
            _ if self.sin_fuente > 0 && self.baja < 1000.0 => {
                let f = Texto::cuantos(
                    self.sin_fuente,
                    ["pieza que falta", "piezas que faltan"],
                    ["missing piece", "missing pieces"],
                );
                tr!(
                    "Nadie de los conectados tiene {f}. Se sigue buscando.",
                    "Nobody connected has {f}. Still looking."
                )
            }
            _ if self.baja < 1000.0 => tr!("Esperando turno con {gente}.", "Waiting for a turn with {gente}."),
            _ => {
                let falta = duracion((self.total - self.hechos) as f64 / self.baja);
                let v = tamano(self.baja as u64);
                tr!("Bajando a {v}/s de {gente}. Falta: {falta}.", "Downloading at {v}/s from {gente}. Time left: {falta}.")
            }
        }
    }

    pub fn cifras(&self) -> Texto {
        let (h, n, p) = (tamano(self.hechos), tamano(self.total), self.porcentaje());
        match self.fase {
            _ if self.total == 0 => Texto::default(),
            Fase::Elegir => tr!("{n} en total", "{n} in total"),
            _ if self.subido > 0 => {
                let s = tamano(self.subido);
                tr!("{h} de {n} ({p} %), subido {s}", "{h} of {n} ({p}%), uploaded {s}")
            }
            _ => tr!("{h} de {n} ({p} %)", "{h} of {n} ({p}%)"),
        }
    }
}
