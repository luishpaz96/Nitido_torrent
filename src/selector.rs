//! Decide qué bloque pedir a quién.
//!
//! Orden: terminar las piezas empezadas, luego empezar la más escasa entre los
//! peers conectados y, al final, pedir lo último a varios a la vez.

use crate::meta::Meta;
use crate::red::dado;
use std::collections::BTreeMap;
use std::sync::Arc;

pub const BLOQUE: usize = 16384;
const COPIAS_AL_FINAL: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pieza {
    NoQuerida,
    Falta,
    Activa,
    Escribiendo,
    Lista,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pedido {
    pub pieza: usize,
    pub desde: usize,
    pub largo: usize,
}

#[derive(Default, Clone)]
struct Bloque {
    recibido: bool,
    pedido_a: Vec<u64>,
}

struct Activa {
    datos: Vec<u8>,
    bloques: Vec<Bloque>,
    faltan: usize,
    autores: Vec<u64>,
}

pub enum Recibo {
    Repetido,
    Guardado,
    Completa { datos: Vec<u8>, autores: Vec<u64> },
}

pub struct Selector {
    meta: Arc<Meta>,
    pub estado: Vec<Pieza>,
    servible: Vec<bool>,
    comparte_entera: Vec<bool>,
    disponibles: Vec<u32>,
    activas: BTreeMap<usize, Activa>,
    sin_empezar: usize,
    pub pendientes: usize,
    /// Piezas que se pueden ofrecer a otros, en el orden en que llegaron.
    pub anunciables: Vec<u32>,
}

pub fn tiene(bits: &[u8], p: usize) -> bool {
    bits.get(p / 8).is_some_and(|b| b & (0x80 >> (p % 8)) != 0)
}

impl Selector {
    pub fn nuevo(meta: Arc<Meta>, querido: &[bool], lista: &[bool], servible: &[bool]) -> Selector {
        let n = meta.piezas();
        let mut estado = vec![Pieza::NoQuerida; n];
        for (i, a) in meta.archivos.iter().enumerate() {
            if querido[i] && !a.relleno {
                for p in meta.piezas_de(i) {
                    estado[p] = if lista[p] { Pieza::Lista } else { Pieza::Falta };
                }
            }
        }
        let comparte_entera = (0..n)
            .map(|p| meta.tramos(p, 0, meta.largo_de(p)).iter().all(|t| querido[t.archivo] || meta.archivos[t.archivo].relleno))
            .collect();
        let faltan = estado.iter().filter(|e| **e == Pieza::Falta).count();
        Selector {
            anunciables: (0..n).filter(|&p| servible[p]).map(|p| p as u32).collect(),
            servible: servible.to_vec(),
            comparte_entera,
            disponibles: vec![0; n],
            activas: BTreeMap::new(),
            sin_empezar: faltan,
            pendientes: faltan,
            estado,
            meta,
        }
    }

    pub fn puede_servir(&self, p: usize) -> bool {
        self.servible.get(p).copied().unwrap_or(false)
    }

    pub fn campo_de_bits(&self) -> Vec<u8> {
        let mut b = vec![0u8; self.estado.len().div_ceil(8)];
        for (p, s) in self.servible.iter().enumerate() {
            if *s {
                b[p / 8] |= 0x80 >> (p % 8);
            }
        }
        b
    }

    pub fn contar(&mut self, bits: &[u8], entra: bool) {
        for (p, d) in self.disponibles.iter_mut().enumerate() {
            if tiene(bits, p) {
                *d = if entra { *d + 1 } else { d.saturating_sub(1) };
            }
        }
    }

    pub fn contar_una(&mut self, p: usize) {
        self.disponibles[p] += 1;
    }

    /// Cuántas piezas pendientes no ofrece ahora mismo ningún peer conectado.
    pub fn sin_fuente(&self) -> usize {
        self.estado
            .iter()
            .zip(&self.disponibles)
            .filter(|(e, d)| matches!(e, Pieza::Falta | Pieza::Activa) && **d == 0)
            .count()
    }

    pub fn interesa(&self, bits: &[u8]) -> bool {
        self.pendientes > 0
            && self.estado.iter().enumerate().any(|(p, e)| matches!(e, Pieza::Falta | Pieza::Activa) && tiene(bits, p))
    }

    pub fn elegir(&mut self, peer: u64, bits: &[u8], cuantos: usize) -> Vec<Pedido> {
        let mut r = Vec::new();
        for (&p, a) in self.activas.iter_mut().filter(|(p, _)| tiene(bits, **p)) {
            Self::tomar(&self.meta, p, a, peer, cuantos, &mut r, |b| b.pedido_a.is_empty());
            if r.len() >= cuantos {
                return r;
            }
        }
        while r.len() < cuantos {
            let Some(p) = self.mas_escasa(bits) else { break };
            let largo = self.meta.largo_de(p);
            let n = largo.div_ceil(BLOQUE);
            let mut a =
                Activa { datos: vec![0; largo], bloques: vec![Bloque::default(); n], faltan: n, autores: Vec::new() };
            self.estado[p] = Pieza::Activa;
            self.sin_empezar -= 1;
            Self::tomar(&self.meta, p, &mut a, peer, cuantos, &mut r, |_| true);
            self.activas.insert(p, a);
        }
        // Recta final: no depender de un único peer lento para lo último.
        if self.sin_empezar == 0 && r.is_empty() {
            for (&p, a) in self.activas.iter_mut().filter(|(p, _)| tiene(bits, **p)) {
                Self::tomar(&self.meta, p, a, peer, cuantos.min(8), &mut r, |b| {
                    b.pedido_a.len() < COPIAS_AL_FINAL && !b.pedido_a.contains(&peer)
                });
            }
        }
        r
    }

    fn tomar(m: &Meta, p: usize, a: &mut Activa, peer: u64, max: usize, r: &mut Vec<Pedido>, vale: impl Fn(&Bloque) -> bool) {
        for (i, b) in a.bloques.iter_mut().enumerate() {
            if r.len() >= max {
                return;
            }
            if !b.recibido && vale(b) {
                b.pedido_a.push(peer);
                let desde = i * BLOQUE;
                r.push(Pedido { pieza: p, desde, largo: BLOQUE.min(m.largo_de(p) - desde) });
            }
        }
    }

    fn mas_escasa(&self, bits: &[u8]) -> Option<usize> {
        if self.sin_empezar == 0 {
            return None;
        }
        let n = self.estado.len();
        let salto = dado(n);
        (0..n)
            .map(|k| (k + salto) % n)
            .filter(|&p| self.estado[p] == Pieza::Falta && tiene(bits, p))
            .min_by_key(|&p| self.disponibles[p])
    }

    pub fn liberar(&mut self, peer: u64, pedidos: &[Pedido]) {
        for x in pedidos {
            if let Some(a) = self.activas.get_mut(&x.pieza) {
                a.bloques[x.desde / BLOQUE].pedido_a.retain(|q| *q != peer);
            }
        }
    }

    /// ¿Sigue haciendo falta este bloque? (otro peer pudo entregarlo antes)
    pub fn hace_falta(&self, x: &Pedido) -> bool {
        self.activas.get(&x.pieza).is_some_and(|a| !a.bloques[x.desde / BLOQUE].recibido)
    }

    pub fn recibir(&mut self, peer: u64, x: &Pedido, d: &[u8]) -> Recibo {
        let Some(a) = self.activas.get_mut(&x.pieza) else { return Recibo::Repetido };
        let b = &mut a.bloques[x.desde / BLOQUE];
        if b.recibido {
            return Recibo::Repetido;
        }
        b.recibido = true;
        b.pedido_a = Vec::new();
        a.datos[x.desde..x.desde + d.len()].copy_from_slice(d);
        a.faltan -= 1;
        if !a.autores.contains(&peer) {
            a.autores.push(peer);
        }
        if a.faltan > 0 {
            return Recibo::Guardado;
        }
        let a = self.activas.remove(&x.pieza).unwrap();
        self.estado[x.pieza] = Pieza::Escribiendo;
        Recibo::Completa { datos: a.datos, autores: a.autores }
    }

    pub fn rechazar(&mut self, p: usize) {
        self.estado[p] = Pieza::Falta;
        self.sin_empezar += 1;
    }

    /// Marca la pieza como buena y devuelve los archivos que quedan completos.
    pub fn aceptar(&mut self, p: usize) -> Vec<usize> {
        self.estado[p] = Pieza::Lista;
        self.pendientes -= 1;
        if self.comparte_entera[p] {
            self.servible[p] = true;
            self.anunciables.push(p as u32);
        }
        let mut r: Vec<usize> = self.meta.tramos(p, 0, self.meta.largo_de(p)).iter().map(|t| t.archivo).collect();
        r.retain(|&i| self.meta.piezas_de(i).all(|q| self.estado[q] == Pieza::Lista));
        r
    }

    pub fn bytes_hechos(&self, archivo: usize) -> u64 {
        let a = &self.meta.archivos[archivo];
        self.meta
            .piezas_de(archivo)
            .filter(|&p| self.estado[p] == Pieza::Lista)
            .map(|p| {
                let ini = p as u64 * self.meta.largo_pieza;
                (ini + self.meta.largo_de(p) as u64).min(a.inicio + a.largo) - ini.max(a.inicio)
            })
            .sum()
    }

    /// (hechos, queridos) contando piezas enteras; lo activo suma sus bloques.
    pub fn avance(&self) -> (u64, u64) {
        let (mut h, mut q) = (0, 0);
        for (p, e) in self.estado.iter().enumerate() {
            let l = self.meta.largo_de(p) as u64;
            match e {
                Pieza::NoQuerida => continue,
                Pieza::Lista | Pieza::Escribiendo => h += l,
                Pieza::Activa => {
                    let a = &self.activas[&p];
                    h += l * (a.bloques.len() - a.faltan) as u64 / a.bloques.len() as u64;
                }
                Pieza::Falta => {}
            }
            q += l;
        }
        (h, q)
    }

    /// Resumen de las piezas para dibujarlas: un carácter por celda.
    /// `-` no pedida, `0`-`9` proporción comprobada, `a` descargándose ahora.
    pub fn mapa(&self, celdas: usize) -> String {
        let n = self.estado.len();
        let c = n.min(celdas);
        (0..c)
            .map(|i| {
                let g = &self.estado[i * n / c..(i + 1) * n / c];
                let q = g.iter().filter(|e| **e != Pieza::NoQuerida).count();
                let l = g.iter().filter(|e| **e == Pieza::Lista).count();
                if q == 0 {
                    '-'
                } else if l < q && g.iter().any(|e| matches!(e, Pieza::Activa | Pieza::Escribiendo)) {
                    'a'
                } else {
                    (b'0' + (l * 9 / q) as u8) as char
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn sel(querido: &[bool]) -> Selector {
        let i = crate::meta::pruebas::info(&[(&["a"], 40000), (&["b"], 60000)], 32768, 4);
        let m = Arc::new(Meta::de_info(&i).unwrap());
        Selector::nuevo(m, querido, &[false; 4], &[false; 4])
    }

    #[test]
    fn ciclo_completo_con_recta_final() {
        let mut s = sel(&[true, true]);
        let todo = [0xf0u8];
        s.contar(&todo, true);
        let a = s.elegir(1, &todo, 100);
        assert_eq!(a.iter().map(|p| p.largo).sum::<usize>(), 100_000);
        // Todo pedido a 1: el peer 2 entra en la recta final con copias.
        let b = s.elegir(2, &todo, 100);
        assert_eq!(b.len(), 8.min(a.len()));
        assert!(s.elegir(2, &todo, 100).is_empty());
        let mut acabados = vec![];
        for x in &a {
            match s.recibir(1, x, &vec![1; x.largo]) {
                Recibo::Completa { datos, autores } => {
                    assert_eq!((datos.len(), autores), (s.meta.largo_de(x.pieza), vec![1]));
                    acabados.extend(s.aceptar(x.pieza));
                }
                Recibo::Guardado => {}
                Recibo::Repetido => panic!(),
            }
        }
        acabados.sort();
        assert_eq!((acabados, s.pendientes, s.avance()), (vec![0, 1], 0, (100_000, 100_000)));
        assert!(matches!(s.recibir(2, &b[0], &[0; BLOQUE]), Recibo::Repetido));
        assert!(!s.interesa(&todo));
        assert_eq!(s.mapa(400), "9999");
    }

    #[test]
    fn seleccion_y_peer_que_se_va() {
        let mut s = sel(&[true, false]);
        assert_eq!(s.pendientes, 2);
        assert!(s.elegir(1, &[0x30], 9).is_empty(), "sólo tiene piezas que no se quieren");
        let a = s.elegir(1, &[0xff], 9);
        assert_eq!(a.len(), 4);
        s.liberar(1, &a);
        assert_eq!(s.elegir(2, &[0xff], 9).len(), 4);
        // Pieza corrupta: vuelve a la cola.
        for x in a.iter().filter(|x| x.pieza == 0) {
            s.recibir(2, x, &[0; BLOQUE]);
        }
        s.rechazar(0);
        assert_eq!(s.elegir(3, &[0x80], 9).len(), 2);
    }
}
