//! Español e inglés.
//!
//! Cada mensaje se escribe en los dos idiomas a la vez con `tr!` y se guarda
//! como `Texto`. El idioma se decide al mostrarlo, así que al cambiarlo cambia
//! también lo que ya estaba en pantalla. Los errores usan este mismo tipo: si
//! a uno le faltara la traducción, el programa no compilaría.

use std::cell::Cell;
use std::fmt;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Idioma {
    Es,
    En,
}

static ACTUAL: AtomicU8 = AtomicU8::new(0);
thread_local!(static FORZADO: Cell<Option<Idioma>> = const { Cell::new(None) });

pub fn actual() -> Idioma {
    FORZADO.with(Cell::get).unwrap_or(if ACTUAL.load(Relaxed) == 1 { Idioma::En } else { Idioma::Es })
}

pub fn fijar(i: Idioma) {
    ACTUAL.store((i == Idioma::En) as u8, Relaxed);
}

impl Idioma {
    pub fn codigo(self) -> &'static str {
        if self == Idioma::En { "en" } else { "es" }
    }

    pub fn leer(s: &str) -> Option<Idioma> {
        match s.trim().to_ascii_lowercase().as_str() {
            "es" => Some(Idioma::Es),
            "en" => Some(Idioma::En),
            _ => None,
        }
    }

    /// Ejecuta `f` como si éste fuera el idioma elegido. Hace falta cuando un
    /// mensaje contiene a otro, para que ninguno salga mezclado.
    fn durante(self, f: impl FnOnce() -> String) -> String {
        let antes = FORZADO.with(|c| c.replace(Some(self)));
        let s = f();
        FORZADO.with(|c| c.set(antes));
        s
    }
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Texto {
    es: String,
    en: String,
}

impl Texto {
    pub fn doble(es: impl FnOnce() -> String, en: impl FnOnce() -> String) -> Texto {
        Texto { es: Idioma::Es.durante(es), en: Idioma::En.durante(en) }
    }

    /// Un número con su palabra: «1 archivo», «3 archivos».
    pub fn cuantos(n: usize, es: [&str; 2], en: [&str; 2]) -> Texto {
        let i = (n != 1) as usize;
        Texto { es: format!("{n} {}", es[i]), en: format!("{n} {}", en[i]) }
    }

    pub fn is_empty(&self) -> bool {
        self.es.is_empty()
    }
}

impl fmt::Display for Texto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if actual() == Idioma::En { &self.en } else { &self.es })
    }
}

impl std::error::Error for Texto {}

impl From<Texto> for String {
    fn from(t: Texto) -> String {
        t.to_string()
    }
}

/// Los mensajes del sistema operativo vienen ya en el idioma del equipo.
impl From<std::io::Error> for Texto {
    fn from(e: std::io::Error) -> Texto {
        Texto { es: e.to_string(), en: e.to_string() }
    }
}

/// `tr!("hola {x}", "hello {x}")`, con los mismos argumentos que `format!`.
#[macro_export]
macro_rules! tr {
    ($es:literal, $en:literal $(, $($a:tt)*)?) => {
        $crate::idioma::Texto::doble(|| format!($es $(, $($a)*)?), || format!($en $(, $($a)*)?))
    };
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn mensajes_dentro_de_mensajes() {
        let e = tr!("no responde", "not responding");
        let t = tr!("Fallo {}: {e}", "Failure {}: {e}", 7);
        assert_eq!(Idioma::Es.durante(|| t.to_string()), "Fallo 7: no responde");
        assert_eq!(Idioma::En.durante(|| t.to_string()), "Failure 7: not responding");
        let c = Texto::cuantos(1, ["pieza", "piezas"], ["piece", "pieces"]);
        assert_eq!(Idioma::En.durante(|| c.to_string()), "1 piece");
    }
}
