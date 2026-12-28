# Nítido

Cliente BitTorrent pequeño, escrito en Rust, pensado para que puedas leer lo que hace.

- Abre enlaces **magnet** y archivos **.torrent**.
- Sin anuncios, sin telemetría, sin actualizaciones automáticas, sin cuentas.
- Dos dependencias directas (`sha1` y `getrandom`); 11 paquetes contando las indirectas. Míralas con `cargo tree`.
- `#![forbid(unsafe_code)]`: el propio código no usa `unsafe`.

## Compilar

1. Instala Rust desde <https://rustup.rs> (1.78 o posterior). En Windows, el instalador te pedirá también las herramientas de C++ de Microsoft; acéptalas.
2. Abre una terminal en esta carpeta:

```
cargo build --release --locked
```

El programa queda en `target/release/nitido` (`target\release\nitido.exe` en Windows). Es un solo archivo: puedes copiarlo adonde quieras.

`cargo test` ejecuta las pruebas unitarias.

## Usar

**Con interfaz.** Ejecuta `nitido` sin nada más (o haz doble clic). Se abre una página en tu navegador, servida sólo a tu propio equipo. Pega el magnet, revisa qué archivos trae y elige cuáles bajar.

**Desde la terminal.** Pon siempre el magnet entre comillas, porque lleva `&`:

```
nitido ver   "magnet:?xt=urn:btih:..."
nitido bajar "magnet:?xt=urn:btih:..."
nitido bajar "magnet:?xt=urn:btih:..." --archivos 1,3-5 -o /ruta/a/mi/carpeta
```

`nitido --ayuda` muestra todas las opciones.

**Con un clic en el enlace.** Pulsa «Abrir los magnets con un clic» en la interfaz, o ejecuta `nitido asociar`. Desde entonces, al hacer clic en un magnet se abre Nítido y te enseña los archivos; no baja nada hasta que elijas. Antes de activarlo, deja el programa en su lugar definitivo: si lo mueves, hay que volver a pulsar el botón.

- Se deshace con el mismo botón o con `nitido desasociar`, que devuelve los enlaces al programa que los abría antes.
- Si en Windows ya habías elegido otro programa para los magnets, cámbialo en Configuración, Aplicaciones, Aplicaciones predeterminadas.
- En macOS no está disponible: hay que copiar y pegar el enlace.

Si cortas una descarga, repite el mismo comando (o vuelve a abrir la interfaz) y continúa donde quedó. Mientras un archivo no está completo se llama `algo.part`.

## Qué hace en tu equipo

**Se conecta con:**
- los trackers que vienen en el magnet;
- la DHT, la red pública donde los clientes se encuentran sin servidor central (empieza por `router.bittorrent.com`, `dht.transmissionbt.com`, `dht.libtorrent.org` y `router.utorrent.com`; se quita con `--sin-dht`);
- los peers que tienen ese torrent.

Con nadie más. `--verboso` cuenta cada conexión en pantalla.

**Escribe en:** la carpeta de descargas, y sólo ahí (`Nitido` dentro de tus descargas, o la que indiques con `-o`). La lista de descargas pendientes está en su subcarpeta `.nitido`, junto con la clave de la interfaz mientras está abierta.

Sólo si activas la apertura con un clic, guarda también esa preferencia: en Windows, claves del registro de tu usuario (`HKCU\Software\Nitido`, `HKCU\Software\Classes\magnet`, `HKCU\Software\Classes\Nitido.Magnet` y una entrada en `HKCU\Software\RegisteredApplications`); en Linux, `~/.local/share/applications/nitido.desktop` y tu lista de programas predeterminados.

**Abre puertos:** ninguno hacia fuera, salvo que uses `--puerto`. La interfaz escucha sólo en `127.0.0.1` y exige una clave aleatoria que cambia en cada arranque.

## De qué te protege

- Cada pieza se comprueba con SHA-1 contra el magnet; lo corrupto se descarta y se veta a quien lo envió.
- Los nombres de archivo se limpian: un torrent no puede escribir fuera de la carpeta ni disfrazar un `.exe` con caracteres invisibles.
- Los archivos que pueden ejecutar programas vienen desmarcados y señalados.
- Nunca sobrescribe un archivo que ya tenías.
- Ignora trackers y peers que apunten a tu red local.

## De qué NO te protege

- **Tu IP es visible** para los trackers, los nodos de la DHT que consulta y los peers, como en cualquier cliente BitTorrent. Nítido no la oculta.
- **Mientras bajas, también subes** a otros las piezas que ya tienes. Se limita con `--subida` o se apaga con `--sin-subir`. Al terminar deja de compartir, salvo con `--sembrar`.
- Que un archivo coincida con el magnet significa que es el que publicó su autor, no que sea inofensivo.

## Lo que no admite

- Conexiones cifradas entre peers (MSE), µTP y apertura automática de puertos (UPnP). Con torrents de muy pocos peers puede encontrar menos gente que un cliente grande.
- Trackers HTTPS (los UDP y HTTP sí).
- Torrents que sean sólo BitTorrent v2 (los híbridos sí).

## Por dónde leer el código

| Archivo | Qué hace |
| --- | --- |
| `main.rs` | Opciones y uso desde la terminal |
| `magnet.rs`, `bencode.rs`, `meta.rs` | Entender el magnet y los metadatos; limpiar nombres |
| `trackers.rs`, `dht.rs` | Encontrar peers |
| `conexion.rs` | Hablar con cada peer |
| `selector.rs` | Decidir qué pieza pedir a quién |
| `disco.rs` | Comprobar y guardar |
| `torrent.rs` | Coordinar todo lo anterior |
| `servidor.rs`, `interfaz.html` | La interfaz local |
| `guardado.rs` | Recordar descargas pendientes |
| `asociar.rs` | Abrir los magnets con un clic |
| `red.rs` | Filtro de direcciones locales y utilidades |

Licencia MIT.
