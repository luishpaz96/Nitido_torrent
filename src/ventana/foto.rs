//! Una copia del estado de cada torrent, para dibujar sin frenar al motor.

use nitido_torrent::meta::es_peligroso;
use nitido_torrent::red::{candado, tamano};
use nitido_torrent::torrent::{Fase, Torrent};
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
    pub fuentes: Vec<(String, String)>,
    pub peers: Vec<(String, String)>,
}

pub fn cuantos(n: usize, uno: &str, varios: &str) -> String {
    format!("{n} {}", if n == 1 { uno } else { varios })
}

fn duracion(s: f64) -> String {
    match s as u64 {
        0..=59 => "menos de un minuto".into(),
        s @ 60..=3599 => format!("{} min", s / 60),
        s @ 3600..=172_799 => format!("{} h {} min", s / 3600, s % 3600 / 60),
        _ => "más de dos días".into(),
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
            fuentes.extend(t.trackers.iter().map(|x| (x.url.clone(), candado(&x.estado).clone())));
            let dht = if t.cfg.usar_dht { candado(&t.dht_estado).clone() } else { "desactivada".into() };
            fuentes.push(("DHT, la red pública sin servidor central".into(), dht));
            let mut l: Vec<_> = candado(&t.peers).values().filter(|f| f.conectado.load(SeqCst)).cloned().collect();
            l.sort_by_key(|f| std::cmp::Reverse(f.bajado.load(SeqCst)));
            peers.extend(l.iter().map(|f| {
                let (b, s) = (tamano(f.bajado.load(SeqCst)), tamano(f.subido.load(SeqCst)));
                (format!("{}   {}", f.dir, candado(&f.cliente)), format!("recibido {b}, enviado {s}"))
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
    pub fn frase(&self) -> String {
        if self.fase == Fase::Error {
            return self.t.error();
        }
        if self.pausado && self.fase != Fase::Elegir {
            return "En pausa.".into();
        }
        let gente = cuantos(self.conectados, "peer", "peers");
        let hallados = cuantos(self.conocidos, "peer encontrado", "peers encontrados");
        match self.fase {
            Fase::Metadatos if self.conocidos == 0 => "Buscando quién lo tiene…".into(),
            Fase::Metadatos => format!("Preguntando qué archivos contiene. {hallados}, {} conectados.", self.conectados),
            Fase::Elegir => "Elige qué quieres bajar.".into(),
            Fase::Verificando => {
                let n = self.t.meta.get().map_or(1, |m| m.piezas());
                format!("Revisando lo que ya hay en tu disco: {} %.", self.t.revisadas.load(SeqCst) * 100 / n)
            }
            Fase::Completo if self.siembra() => format!("Listo y comprobado. Compartiendo con {gente}."),
            Fase::Completo => "Listo. Todas las piezas pasaron la comprobación.".into(),
            _ if self.conectados == 0 && self.conocidos == 0 => "Buscando quién lo tiene…".into(),
            _ if self.conectados == 0 => format!("Intentando conectar. {hallados}."),
            _ if self.sin_fuente > 0 && self.baja < 1000.0 => {
                let f = cuantos(self.sin_fuente, "pieza que falta", "piezas que faltan");
                format!("Nadie de los conectados tiene {f}. Se sigue buscando.")
            }
            _ if self.baja < 1000.0 => format!("Esperando turno con {gente}."),
            _ => {
                let falta = duracion((self.total - self.hechos) as f64 / self.baja);
                format!("Bajando a {}/s de {gente}. Falta: {falta}.", tamano(self.baja as u64))
            }
        }
    }

    pub fn cifras(&self) -> String {
        match (self.total, self.fase) {
            (0, _) => String::new(),
            (n, Fase::Elegir) => format!("{} en total", tamano(n)),
            (n, _) => {
                let s = if self.subido > 0 { format!(", subido {}", tamano(self.subido)) } else { String::new() };
                format!("{} de {} ({} %){s}", tamano(self.hechos), tamano(n), self.porcentaje())
            }
        }
    }
}
