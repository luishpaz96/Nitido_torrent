//! DHT (BEP 5): encontrar peers sin depender de ningún tracker.
//!
//! Sólo hacemos de cliente: preguntamos, pero no guardamos ni servimos datos de
//! otros (por eso las peticiones llevan `ro=1`, BEP 43).

use crate::bencode::{a_bytes, decodificar, dicc, Valor};
use crate::red::{admisible, aleatorio, candado, peers_v4, peers_v6, resolver};
use std::collections::{HashMap, HashSet};
use std::net::{SocketAddr, UdpSocket};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const ARRANQUE: &[&str] =
    &["router.bittorrent.com:6881", "dht.transmissionbt.com:6881", "dht.libtorrent.org:25401", "router.utorrent.com:6881"];
const EN_VUELO: usize = 12;
const CERCANOS: usize = 12;

pub struct Dht {
    id: [u8; 20],
    extra: Vec<String>,
    permitir_local: bool,
    /// Nodos que contestaron la última vez, para no volver a los de arranque.
    buenos: Mutex<Vec<SocketAddr>>,
}

fn distancia(a: &[u8; 20], b: &[u8; 20]) -> [u8; 20] {
    std::array::from_fn(|i| a[i] ^ b[i])
}

impl Dht {
    pub fn nuevo(extra: Vec<String>, permitir_local: bool) -> Dht {
        Dht { id: aleatorio(), extra, permitir_local, buenos: Mutex::new(Vec::new()) }
    }

    fn arranque(&self) -> Vec<SocketAddr> {
        let mut r = candado(&self.buenos).clone();
        if r.len() < 8 {
            let nombres: Vec<&str> =
                if self.extra.is_empty() { ARRANQUE.to_vec() } else { self.extra.iter().map(|s| s.as_str()).collect() };
            for n in nombres {
                let Some((h, p)) = n.rsplit_once(':') else { continue };
                let Ok(p) = p.parse() else { continue };
                r.extend(resolver(h, p, self.permitir_local).unwrap_or_default().into_iter().filter(|d| d.is_ipv4()));
            }
        }
        r
    }

    /// Se acerca paso a paso a los nodos que guardan la lista de peers del
    /// torrent. Llama a `hallados` con cada tanda y devuelve cuántos nodos contestaron.
    pub fn buscar(&self, objetivo: &[u8; 20], seguir: &dyn Fn() -> bool, hallados: &mut dyn FnMut(Vec<SocketAddr>)) -> usize {
        let Ok(s) = UdpSocket::bind("0.0.0.0:0") else { return 0 };
        let _ = s.set_read_timeout(Some(Duration::from_millis(150)));
        // Por visitar: (distancia, dirección). Los de arranque van primero.
        let mut cola: Vec<([u8; 20], SocketAddr)> = self.arranque().into_iter().map(|d| ([0; 20], d)).collect();
        let mut vistos: HashSet<SocketAddr> = cola.iter().map(|x| x.1).collect();
        let mut vuelo: HashMap<[u8; 4], (SocketAddr, Instant)> = HashMap::new();
        let mut contestaron: Vec<([u8; 20], SocketAddr)> = Vec::new();
        let inicio = Instant::now();
        let mut b = [0u8; 4096];
        while seguir() && inicio.elapsed() < Duration::from_secs(40) {
            vuelo.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(3));
            cola.sort_by(|a, b| b.0.cmp(&a.0)); // el más cercano, al final
            while vuelo.len() < EN_VUELO {
                let Some(&(dist, dir)) = cola.last() else { break };
                // Ya contestaron bastantes nodos más cercanos que el siguiente.
                if contestaron.len() >= CERCANOS && dist > contestaron[CERCANOS - 1].0 {
                    break;
                }
                cola.pop();
                let tx: [u8; 4] = aleatorio();
                let q = a_bytes(&dicc(vec![
                    ("a", dicc(vec![("id", Valor::Bytes(self.id.to_vec())), ("info_hash", Valor::Bytes(objetivo.to_vec()))])),
                    ("q", Valor::Bytes(b"get_peers".to_vec())),
                    ("ro", Valor::Entero(1)),
                    ("t", Valor::Bytes(tx.to_vec())),
                    ("y", Valor::Bytes(b"q".to_vec())),
                ]));
                if s.send_to(&q, dir).is_ok() {
                    vuelo.insert(tx, (dir, Instant::now()));
                }
            }
            if vuelo.is_empty() {
                break;
            }
            let Ok((n, de)) = s.recv_from(&mut b) else { continue };
            let Ok((v, _)) = decodificar(&b[..n]) else { continue };
            let Some(tx) = v.get("t").and_then(Valor::bytes).and_then(|t| <[u8; 4]>::try_from(t).ok()) else { continue };
            if vuelo.get(&tx).map(|x| x.0) != Some(de) {
                continue; // respuesta que nadie pidió
            }
            vuelo.remove(&tx);
            let Some(r) = v.get("r") else { continue };
            if let Some(id) = r.get("id").and_then(Valor::bytes).and_then(|i| <[u8; 20]>::try_from(i).ok()) {
                contestaron.push((distancia(&id, objetivo), de));
                contestaron.sort();
            }
            let peers: Vec<SocketAddr> = r
                .get("values")
                .and_then(Valor::lista)
                .unwrap_or(&[])
                .iter()
                .filter_map(Valor::bytes)
                .flat_map(|p| if p.len() == 18 { peers_v6(p) } else { peers_v4(p) })
                .collect();
            if !peers.is_empty() {
                hallados(peers);
            }
            for c in r.get("nodes").and_then(Valor::bytes).unwrap_or(b"").chunks_exact(26).take(16) {
                let id: [u8; 20] = c[..20].try_into().unwrap();
                let dir = peers_v4(&c[20..])[0];
                if vistos.len() < 3000 && admisible(&dir, self.permitir_local) && vistos.insert(dir) {
                    cola.push((distancia(&id, objetivo), dir));
                }
            }
        }
        if contestaron.len() >= 8 {
            *candado(&self.buenos) = contestaron.iter().take(40).map(|x| x.1).collect();
        }
        contestaron.len()
    }
}
