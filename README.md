<p align="center"><img src="recursos/logo.svg" alt="Nitido Torrent" width="300"></p>

# Nitido Torrent

Cliente BitTorrent pequeño, escrito en Rust, pensado para que puedas leer lo que hace.

- Abre enlaces **magnet** y archivos **.torrent**.
- Ventana propia: no usa navegador ni servidor web.
- En español e inglés. *(The app is available in English: Ajustes, Idioma.)*
- Sin anuncios, sin telemetría, sin actualizaciones automáticas, sin cuentas.

## Compilar

1. Instala Rust desde <https://rustup.rs> (1.95 o posterior; `rustup update` si ya lo tenías). En Windows, el instalador te pedirá también las herramientas de C++ de Microsoft; acéptalas.
2. Abre una terminal en esta carpeta:

```
cargo build --release --locked
```

La primera vez tarda unos minutos. En `target/release` quedan dos programas:

| Programa | Para qué |
| --- | --- |
| `nitido-torrent` (`.exe` en Windows) | La aplicación con ventana |
| `nitido-terminal` | Lo mismo desde la terminal |

Cada uno es un solo archivo: puedes copiarlo adonde quieras.

## Usar

Abre `nitido-torrent`, pega un magnet (o arrastra un `.torrent` a la ventana), revisa qué archivos trae y elige cuáles bajar.

Si agregas varios, abajo aparece «Bajar todo», que empieza todos a la vez con los archivos que estén marcados.

La franja de colores es tu descarga: cada cara es una parte del archivo. Oscura, falta; blanca, está llegando; de color, ya se comprobó.

**Con un clic en el enlace.** En Ajustes, activa «Abrir enlaces magnet con un clic». Desde entonces, al hacer clic en un magnet se abre la ventana y te enseña los archivos; no baja nada hasta que elijas. Antes de activarlo, deja el programa en su lugar definitivo: si lo mueves, hay que volver a activarlo.

- Se deshace en el mismo sitio, y los enlaces vuelven al programa que los abría antes.
- Si en Windows ya habías elegido otro programa para los magnets, cámbialo en Configuración, Aplicaciones, Aplicaciones predeterminadas.
- En macOS no está disponible: hay que copiar y pegar el enlace.

**Desde la terminal.** Pon siempre el magnet entre comillas, porque lleva `&`:

```
nitido-terminal ver   "magnet:?xt=urn:btih:..."
nitido-terminal bajar "magnet:?xt=urn:btih:..." --archivos 1,3-5 -o /ruta/a/mi/carpeta
```

`nitido-terminal --ayuda` muestra las opciones. Las generales también sirven para la ventana, por ejemplo `nitido-torrent --sin-subir`. Los mensajes salen en el idioma elegido en Ajustes, o en el que indiques con `--idioma es` o `--idioma en`.

Si cierras a media descarga, continúa donde quedó al abrir otra vez. Mientras un archivo no está completo se llama `algo.part`.

## De qué depende

El motor (red, protocolo, comprobación y disco) está escrito aquí y usa sólo dos bibliotecas: `sha1` y `getrandom`. El propio código no usa `unsafe`.

La ventana se dibuja con [egui](https://github.com/emilk/egui), que trae más de cien paquetes. Sólo dibuja y lee el teclado y el portapapeles; el motor no depende de ella. Si prefieres no incluirla, esto compila únicamente la versión de terminal, con esas dos bibliotecas y nada más:

```
cargo build --release --locked --no-default-features
```

Compara con `cargo tree` y `cargo tree --no-default-features`.

## Qué hace en tu equipo

**Se conecta con:**
- los trackers que vienen en el magnet;
- la DHT, la red pública donde los clientes se encuentran sin servidor central (empieza por `router.bittorrent.com`, `dht.transmissionbt.com`, `dht.libtorrent.org` y `router.utorrent.com`; se quita con `--sin-dht`);
- los peers que tienen ese torrent.

Con nadie más. «Ver detalles» muestra a quién le pregunta y con quién intercambia.

**Escribe en** la carpeta de descargas (`Nitido Torrent` dentro de tus descargas, o la que indiques con `-o`). La lista de pendientes está en su subcarpeta `.nitido`. Si vienes de la versión 0.2, sigue usando tu carpeta `Nitido`.

El idioma elegido se guarda en `ajustes.txt`, dentro de `%APPDATA%\nitido-torrent` en Windows, `~/.config/nitido-torrent` en Linux o `~/Library/Application Support/nitido-torrent` en macOS.

Sólo si activas la apertura con un clic, guarda también esa preferencia: en Windows, claves del registro de tu usuario (`HKCU\Software\Nitido`, `HKCU\Software\Classes\magnet`, `HKCU\Software\Classes\Nitido.Magnet` y una entrada en `HKCU\Software\RegisteredApplications`); en Linux, `nitido.desktop` y el icono en `~/.local/share`, y tu lista de programas predeterminados.

**Abre puertos:** ninguno hacia fuera, salvo que uses `--puerto`. La ventana escucha en `127.0.0.1` para recibir los enlaces en los que haces clic; exige una clave aleatoria y sólo entiende «muéstrate» y «agrega este magnet».

## De qué te protege

- Cada pieza se comprueba con SHA-1 contra el magnet; lo corrupto se descarta y se veta a quien lo envió.
- Los nombres de archivo se limpian: un torrent no puede escribir fuera de la carpeta ni disfrazar un `.exe` con caracteres invisibles.
- Los archivos que pueden ejecutar programas vienen desmarcados y señalados.
- Nunca sobrescribe un archivo que ya tenías.
- Ignora trackers y peers que apunten a tu red local.

## De qué NO te protege

- **Tu IP es visible** para los trackers, los nodos de la DHT que consulta y los peers, como en cualquier cliente BitTorrent. Nitido Torrent no la oculta.
- **Mientras bajas, también subes** a otros las piezas que ya tienes. Se limita con `--subida` o se apaga con `--sin-subir`. Al terminar deja de compartir, salvo con `--sembrar`.
- Que un archivo coincida con el magnet significa que es el que publicó su autor, no que sea inofensivo.

## Lo que no admite

- Conexiones cifradas entre peers (MSE), µTP y apertura automática de puertos (UPnP). Con torrents de muy pocos peers puede encontrar menos gente que un cliente grande.
- Trackers HTTPS (los UDP y HTTP sí).
- Torrents que sean sólo BitTorrent v2 (los híbridos sí).

## Por dónde leer el código

| Archivo | Qué hace |
| --- | --- |
| `magnet.rs`, `bencode.rs`, `meta.rs` | Entender el magnet y los metadatos; limpiar nombres |
| `trackers.rs`, `dht.rs` | Encontrar peers |
| `conexion.rs` | Hablar con cada peer |
| `selector.rs` | Decidir qué pieza pedir a quién |
| `disco.rs` | Comprobar y guardar |
| `torrent.rs` | Coordinar todo lo anterior |
| `guardado.rs` | Recordar descargas pendientes |
| `instancia.rs`, `asociar.rs` | Una sola ventana; abrir magnets con un clic |
| `idioma.rs`, `ajustes.rs` | Mensajes en español e inglés; recordar el elegido |
| `red.rs`, `opciones.rs` | Filtro de direcciones locales, utilidades y opciones |
| `ventana/` | La ventana: `main.rs` la organiza, `foto.rs` resume el estado, `estilo.rs` dibuja |
| `terminal.rs` | La versión de terminal |
| `recursos/`, `build.rs` | Logo, letra e icono del `.exe` |

Licencia MIT. La letra es [Montserrat](https://github.com/JulietaUla/Montserrat), con licencia SIL Open Font (`recursos/fuentes/Montserrat-OFL.txt`).
