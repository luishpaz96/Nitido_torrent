//! La aplicación: una ventana propia, sin navegador ni servidor web.

#![forbid(unsafe_code)]
#![cfg_attr(windows, windows_subsystem = "windows")] // sin ventana negra detrás

mod estilo;
mod foto;
#[rustfmt::skip]
mod logo;

use eframe::egui::{self, pos2, vec2, Align, Color32, Frame, Layout, Margin, Rect, ScrollArea, TextEdit, Ui, ViewportCommand};
use estilo::{fuerte, texto, CIAN, CLARO, LINEA, NOCHE, PANEL, RIESGO, TENUE, TEXTO, VERDE};
use foto::{cuantos, Foto};
use nitido_torrent::guardado::Vigia;
use nitido_torrent::instancia::{avisar_a_la_abierta, Instancia};
use nitido_torrent::magnet::Magnet;
use nitido_torrent::meta::Meta;
use nitido_torrent::opciones::Opciones;
use nitido_torrent::red::{candado, tamano};
use nitido_torrent::torrent::{Fase, Sesion};
use nitido_torrent::{asociar, es_magnet};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

const REFRESCO: Duration = Duration::from_millis(400);
const MAX_TORRENT: u64 = 20 << 20;

/// Lo que llega de otros hilos.
enum Entrada {
    /// Un enlace desde otra copia del programa; vacío si sólo piden ver la ventana.
    Externa(Option<String>),
    #[cfg(not(any(windows, target_os = "macos")))]
    Archivo(PathBuf),
    #[cfg(not(any(windows, target_os = "macos")))]
    Aviso(String, bool),
    Asociado(bool),
}

struct App {
    ses: Arc<Sesion>,
    vigia: Option<Vigia>,
    instancia: Option<Instancia>,
    entradas: Receiver<Entrada>,
    #[cfg(not(any(windows, target_os = "macos")))]
    tx: std::sync::mpsc::Sender<Entrada>,
    opciones: Vec<String>,
    enlace: String,
    aviso: Option<(String, bool, Instant)>,
    fotos: Vec<Foto>,
    ultima: Option<Instant>,
    detalle: Option<[u8; 20]>,
    marcas: HashMap<[u8; 20], Vec<bool>>,
    asociado: bool,
    celdas: usize,
}

impl App {
    fn nueva(ctx: &egui::Context, ses: Arc<Sesion>, opciones: Vec<String>) -> App {
        estilo::aplicar(ctx);
        let (tx, entradas) = channel();
        let (t, c) = (tx.clone(), ctx.clone());
        let instancia = Instancia::anunciar(&ses.cfg.carpeta, move |m| {
            let _ = t.send(Entrada::Externa(m));
            c.request_repaint();
        });
        let (t, c) = (tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = t.send(Entrada::Asociado(asociar::activo()));
            c.request_repaint();
        });
        App {
            vigia: Some(Vigia::nuevo(ses.clone())),
            instancia: instancia.ok(),
            ses,
            entradas,
            #[cfg(not(any(windows, target_os = "macos")))]
            tx,
            opciones,
            enlace: String::new(),
            aviso: None,
            fotos: Vec::new(),
            ultima: None,
            detalle: None,
            marcas: HashMap::new(),
            asociado: false,
            celdas: 200,
        }
    }

    fn avisar(&mut self, s: impl Into<String>, bien: bool) {
        self.aviso = Some((s.into(), bien, Instant::now()));
    }

    fn agregar(&mut self, r: Result<(Magnet, Option<Meta>), String>) -> bool {
        match r.and_then(|(m, meta)| self.ses.agregar(m, meta)) {
            Ok(_) => self.aviso = None,
            Err(e) => {
                let mut c = e.chars();
                let e: String = c.next().into_iter().flat_map(char::to_uppercase).chain(c).collect();
                self.avisar(format!("{}.", e.trim_end_matches('.')), false);
                return false;
            }
        }
        self.ultima = None;
        true
    }

    fn agregar_archivo(&mut self, ruta: &Path) {
        self.agregar(leer_torrent(ruta));
    }

    fn elegir_archivo(&mut self, ctx: &egui::Context) {
        #[cfg(any(windows, target_os = "macos"))]
        {
            let _ = ctx;
            if let Some(p) = rfd::FileDialog::new().add_filter("Torrent", &["torrent"]).pick_file() {
                self.agregar_archivo(&p);
            }
        }
        // En Linux, el diálogo del escritorio, sin congelar la ventana mientras tanto.
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let (tx, ctx) = (self.tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                let intentos: [(&str, &[&str]); 2] = [
                    ("zenity", &["--file-selection", "--file-filter=*.torrent", "--title=Elige un archivo .torrent"]),
                    ("kdialog", &["--getopenfilename", ".", "*.torrent"]),
                ];
                let r = intentos.iter().find_map(|(p, a)| std::process::Command::new(p).args(*a).output().ok());
                let _ = tx.send(match r {
                    Some(s) if s.status.success() => {
                        Entrada::Archivo(String::from_utf8_lossy(&s.stdout).trim_end_matches('\n').into())
                    }
                    Some(_) => return,
                    None => Entrada::Aviso("Arrastra el archivo .torrent hasta esta ventana.".into(), true),
                });
                ctx.request_repaint();
            });
        }
    }

    // ---- Dibujo -----------------------------------------------------------

    fn cabecera(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            estilo::encabezado(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.link(texto("Abrir la carpeta", 14.0, CLARO)).clicked() {
                    let _ = std::fs::create_dir_all(&self.ses.cfg.carpeta);
                    asociar::abrir_carpeta(&self.ses.cfg.carpeta);
                }
                if asociar::POSIBLE {
                    let s = if self.asociado { "Dejar de abrir magnets con un clic" } else { "Abrir magnets con un clic" };
                    if ui.link(texto(s, 14.0, CLARO)).clicked() {
                        let r = if self.asociado { asociar::quitar() } else { asociar::poner(&self.opciones) };
                        self.asociado = asociar::activo();
                        match r {
                            Ok(m) => self.avisar(m, true),
                            Err(e) => self.avisar(e, false),
                        }
                    }
                }
            });
        });
    }

    fn entrada(&mut self, ui: &mut Ui) {
        let mut agregar = false;
        let marco = Frame::new().fill(PANEL).inner_margin(Margin { left: 20, right: 12, top: 12, bottom: 14 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    agregar |= estilo::boton(ui, "Agregar", true).clicked();
                    if ui.link(texto("Pegar", 14.0, CLARO)).clicked() {
                        self.enlace.clear();
                        ui.memory_mut(|m| m.request_focus(egui::Id::unique("enlace")));
                        ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
                    }
                    let campo = TextEdit::singleline(&mut self.enlace)
                        .id(egui::Id::unique("enlace"))
                        .hint_text(texto("Pega aquí un enlace magnet", 17.0, TENUE))
                        .font(egui::FontId::proportional(17.0))
                        .frame(Frame::NONE)
                        .desired_width(f32::INFINITY);
                    let r = ui.add(campo);
                    agregar |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                });
            });
        });
        let r = marco.response.rect;
        estilo::linea(ui.painter(), Rect::from_min_max(pos2(r.min.x, r.max.y - 3.0), r.max));
        if agregar {
            let s = self.enlace.trim().to_string();
            if s.is_empty() {
                self.avisar("Pega un enlace que empiece por «magnet:?».", false);
            } else if self.agregar(Magnet::leer(&s).map(|m| (m, None))) {
                self.enlace.clear();
            }
        }
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.link(texto("Elegir un archivo .torrent", 13.5, CLARO)).clicked() {
                    self.elegir_archivo(ui.ctx());
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let s = format!("Se guarda en {}", self.ses.cfg.carpeta.display());
                    ui.add(egui::Label::new(texto(s, 13.5, TENUE)).truncate());
                });
            });
        });
        if let Some((s, bien, _)) = &self.aviso {
            ui.add_space(4.0);
            ui.add(egui::Label::new(fuerte(s, 14.5, if *bien { VERDE } else { RIESGO })).wrap());
        }
    }

    fn vacio(&self, ui: &mut Ui) {
        ui.add_space(38.0);
        ui.horizontal_top(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(150.0, 180.0), egui::Sense::hover());
            estilo::simbolo(ui.painter(), r, 0.32);
            ui.add_space(20.0);
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width().min(520.0));
                ui.add_space(16.0);
                ui.label(fuerte("Nada en la lista todavía", 23.0, TEXTO));
                ui.add_space(6.0);
                for s in [
                    "Al agregar un magnet verás primero qué archivos trae. No se baja ninguno hasta que elijas cuáles quieres.",
                    "Quienes comparten el mismo torrent pueden ver tu dirección IP, como con cualquier programa de este tipo. Nitido Torrent no la oculta.",
                ] {
                    ui.add(estilo::parrafo(s, 15.0, CLARO));
                    ui.add_space(6.0);
                }
            });
        });
    }

    fn torrent(&mut self, ui: &mut Ui, f: &Foto) {
        ui.add_space(26.0);
        ui.add(egui::Label::new(fuerte(&f.nombre, 21.0, TEXTO)).wrap());
        let color = if f.fase == Fase::Error { RIESGO } else { CLARO };
        ui.add(egui::Label::new(texto(f.frase(), 15.0, color)).wrap());
        ui.add_space(4.0);
        if !f.mapa.is_empty() {
            self.celdas = estilo::caras_del_mapa(ui.available_width());
            estilo::mapa(ui, &f.mapa, f.porcentaje());
            ui.add_space(2.0);
        }
        let abierto = self.detalle == Some(f.id);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.link(texto("Quitar de la lista", 14.0, CLARO)).on_hover_text("Los archivos que ya bajaste se quedan en tu carpeta").clicked() {
                    self.ses.quitar(&f.id);
                    self.marcas.remove(&f.id);
                    self.ultima = None;
                }
                if ui.link(texto(if abierto { "Ocultar detalles" } else { "Ver detalles" }, 14.0, CLARO)).clicked() {
                    self.detalle = if abierto { None } else { Some(f.id) };
                    self.ultima = None;
                }
                if f.se_puede_pausar() && ui.link(texto(if f.pausado { "Seguir" } else { "Pausar" }, 14.0, CLARO)).clicked() {
                    f.t.pausado.store(!f.pausado, SeqCst);
                    self.ultima = None;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(texto(f.cifras(), 14.0, TENUE));
                });
            });
        });
        if f.fase == Fase::Elegir {
            self.seleccion(ui, f);
        }
        if abierto && !f.fuentes.is_empty() {
            detalles(ui, f);
        }
    }

    fn seleccion(&mut self, ui: &mut Ui, f: &Foto) {
        let marcas = self.marcas.entry(f.id).or_insert_with(|| f.archivos.iter().map(|a| !a.riesgo).collect());
        if marcas.len() != f.archivos.len() {
            return;
        }
        let mut bajar = false;
        Frame::new().fill(PANEL).inner_margin(Margin::symmetric(12, 14)).show(ui, |ui| {
            let riesgo = f.archivos.iter().filter(|a| a.riesgo).count();
            if riesgo > 0 {
                let s = if riesgo == 1 {
                    "1 archivo puede ejecutar programas en tu equipo. Bájalo sólo si sabes qué es.".to_string()
                } else {
                    format!("{riesgo} archivos pueden ejecutar programas en tu equipo. Bájalos sólo si sabes qué son.")
                };
                Frame::new().inner_margin(Margin { left: 8, bottom: 6, ..Margin::ZERO }).show(ui, |ui| {
                    ui.add(egui::Label::new(fuerte(s, 14.0, RIESGO)).wrap());
                });
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().id_salt(("elegir", f.id)).max_height(306.0).show_rows(ui, 34.0, f.archivos.len(), |ui, filas| {
                for i in filas {
                    let a = &f.archivos[i];
                    let (nota, color) = if a.riesgo { ("puede ejecutar programas", RIESGO) } else { ("", TEXTO) };
                    estilo::fila_casilla(ui, &mut marcas[i], &a.nombre, nota, &tamano(a.total), color);
                }
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let n = marcas.iter().filter(|m| **m).count();
                let bytes: u64 = f.archivos.iter().zip(marcas.iter()).filter(|(_, m)| **m).map(|(a, _)| a.total).sum();
                let s = if n == 0 {
                    "Elige al menos un archivo".into()
                } else {
                    format!("Bajar {} ({})", cuantos(n, "archivo", "archivos"), tamano(bytes))
                };
                bajar = estilo::boton(ui, &s, n > 0).clicked();
                if marcas.len() > 1 {
                    let todos = n == marcas.len();
                    if ui.link(texto(if todos { "Desmarcar todo" } else { "Marcar todo" }, 14.0, CLARO)).clicked() {
                        marcas.fill(!todos);
                    }
                }
            });
        });
        if bajar {
            let mut q = vec![false; f.t.meta.get().map_or(0, |m| m.archivos.len())];
            for (a, m) in f.archivos.iter().zip(marcas.iter()) {
                q[a.indice] = *m;
            }
            match f.t.elegir(q) {
                Ok(()) => {
                    self.marcas.remove(&f.id);
                }
                Err(e) => self.avisar(e, false),
            }
            self.ultima = None;
        }
    }
}

fn detalles(ui: &mut Ui, f: &Foto) {
    let titulo = |ui: &mut Ui, s: &str| {
        ui.label(fuerte(s, 15.0, TEXTO));
        ui.add_space(2.0);
    };
    let lista = |ui: &mut Ui, id: &str, n: usize, fila: &dyn Fn(usize) -> (String, String, Color32)| {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().id_salt((id, f.id)).max_height(210.0).show_rows(ui, 30.0, n, |ui, filas| {
                for i in filas {
                    let (a, b, color) = fila(i);
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), egui::Sense::hover());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{a}: {b}")));
                    let p = ui.painter();
                    p.hline(r.x_range(), r.min.y, egui::Stroke::new(1.0, LINEA));
                    let y = r.center().y;
                    let q = p.text(pos2(r.max.x - 10.0, y), egui::Align2::RIGHT_CENTER, b, egui::FontId::proportional(13.5), TENUE);
                    estilo::recortado(p, pos2(r.min.x, y), q.min.x - 14.0, &a, 14.0, color);
                }
            });
        });
        ui.add_space(16.0);
    };
    Frame::new().fill(PANEL).inner_margin(Margin { left: 20, right: 12, top: 16, bottom: 2 }).show(ui, |ui| {
        if f.fase != Fase::Elegir && !f.archivos.is_empty() {
            titulo(ui, "Archivos");
            lista(ui, "archivos", f.archivos.len(), &|i| {
                let a = &f.archivos[i];
                let s = if !a.querido {
                    "no se baja".into()
                } else if a.hechos >= a.total {
                    format!("listo, {}", tamano(a.total))
                } else {
                    format!("{} % de {}", a.hechos as u128 * 100 / a.total as u128, tamano(a.total))
                };
                (a.nombre.clone(), s, if a.querido { TEXTO } else { TENUE })
            });
        }
        titulo(ui, "A quién le pregunta");
        let s = "Reciben el identificador del torrent y ven tu IP. Aparte de ellos y de los peers de abajo, Nitido Torrent no contacta con nadie.";
        ui.add(estilo::parrafo(s, 13.5, TENUE));
        ui.add_space(4.0);
        lista(ui, "fuentes", f.fuentes.len(), &|i| (f.fuentes[i].0.clone(), f.fuentes[i].1.clone(), TEXTO));
        titulo(ui, "Con quién intercambia");
        if f.peers.is_empty() {
            ui.label(texto("Nadie conectado en este momento.", 13.5, TENUE));
            ui.add_space(16.0);
        } else {
            lista(ui, "peers", f.peers.len(), &|i| (f.peers[i].0.clone(), f.peers[i].1.clone(), TEXTO));
        }
    });
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok(e) = self.entradas.try_recv() {
            match e {
                Entrada::Externa(m) => {
                    if let Some(m) = m {
                        self.agregar(Magnet::leer(&m).map(|m| (m, None)));
                    }
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                    ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
                }
                #[cfg(not(any(windows, target_os = "macos")))]
                Entrada::Archivo(p) => self.agregar_archivo(&p),
                Entrada::Asociado(a) => self.asociado = a,
                #[cfg(not(any(windows, target_os = "macos")))]
                Entrada::Aviso(s, bien) => self.avisar(s, bien),
            }
        }
        let soltados: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        soltados.iter().for_each(|p| self.agregar_archivo(p));
        // Pegar un magnet funciona en cualquier parte de la ventana y sustituye
        // lo que hubiera; el suceso se retira para que el campo no lo repita.
        let mut pegado = None;
        ctx.input_mut(|i| i.events.retain(|e| match e {
            egui::Event::Paste(s) if es_magnet(s) => {
                pegado = Some(s.trim().to_string());
                false
            }
            _ => true,
        }));
        if let Some(s) = pegado {
            self.enlace = s;
            self.aviso = None;
            ctx.memory_mut(|m| m.request_focus(egui::Id::unique("enlace")));
        }
        if self.aviso.as_ref().is_some_and(|a| a.1 && a.2.elapsed() > Duration::from_secs(20)) {
            self.aviso = None;
        }
        if self.ultima.map_or(true, |t| t.elapsed() >= REFRESCO) {
            let ts = candado(&self.ses.torrents).clone();
            self.fotos =
                ts.iter().rev().map(|t| Foto::tomar(t, self.detalle == Some(t.magnet.info_hash), self.celdas)).collect();
            self.ultima = Some(Instant::now());
            let bajando = self.fotos.iter().filter(|f| f.fase == Fase::Descargando);
            let (h, q) = bajando.fold((0u64, 0u64), |a, f| (a.0 + f.hechos, a.1 + f.total));
            let titulo = if q > 0 { format!("{} %  Nitido Torrent", h * 100 / q) } else { "Nitido Torrent".into() };
            ctx.send_viewport_cmd(ViewportCommand::Title(titulo));
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::Visible(false)); // la despedida puede tardar un momento
        }
        ctx.request_repaint_after(REFRESCO);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let todo = ui.max_rect();
        ui.painter().rect_filled(todo, 0.0, NOCHE);
        let margen = ((todo.width() - 960.0) / 2.0).max(20.0).round();
        let mut dentro = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(
            pos2(todo.min.x + margen, todo.min.y + 20.0),
            pos2(todo.max.x - margen, todo.max.y),
        )));
        let ui = &mut dentro;
        self.cabecera(ui);
        ui.add_space(12.0);
        self.entrada(ui);
        let fotos = std::mem::take(&mut self.fotos);
        // La barra de desplazamiento va en el margen, fuera del contenido.
        let ancho = ui.available_width();
        let mut lista = ui.available_rect_before_wrap();
        lista.max.x += margen - 4.0;
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(lista));
        ScrollArea::vertical().auto_shrink(false).show(&mut ui, |ui| {
            ui.set_max_width(ancho);
            if fotos.is_empty() {
                self.vacio(ui);
            }
            for f in &fotos {
                ui.push_id(f.id, |ui| self.torrent(ui, f));
            }
            ui.add_space(30.0);
        });
        self.fotos = fotos;
        if ui.input(|i| !i.raw.hovered_files.is_empty()) {
            ui.painter().rect_stroke(todo, 0.0, egui::Stroke::new(5.0, CIAN), egui::StrokeKind::Inside);
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.instancia = None;
        self.vigia = None; // guarda la lista por última vez
        self.ses.cerrar();
    }
}

fn leer_torrent(ruta: &Path) -> Result<(Magnet, Option<Meta>), String> {
    let nombre = ruta.file_name().unwrap_or_default().to_string_lossy();
    let n = std::fs::metadata(ruta).map_err(|_| format!("no se pudo abrir «{nombre}»"))?.len();
    if n > MAX_TORRENT {
        return Err(format!("«{nombre}» es demasiado grande para ser un archivo .torrent"));
    }
    let b = std::fs::read(ruta).map_err(|_| format!("no se pudo abrir «{nombre}»"))?;
    let (m, meta) = Meta::de_torrent(&b).map_err(|_| format!("«{nombre}» no es un archivo .torrent válido"))?;
    Ok((m, Some(meta)))
}

/// Opciones y, si lo hay, qué abrir.
fn leer_orden() -> Result<(Opciones, Option<String>), String> {
    let mut o = Opciones::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        // Un enlace lo escribe un desconocido: nada de lo que venga después de
        // «abrir» se interpreta como opción.
        if a == "abrir" {
            let resto: Vec<String> = args.collect();
            return match &resto[..] {
                [m] if es_magnet(m) => Ok((o, Some(m.clone()))),
                _ => Err("El enlace que llegó no es un magnet válido.".into()),
            };
        }
        if !o.leer(&a, &mut args)? {
            if a.starts_with('-') || args.next().is_some() {
                return Err(format!("No conozco la opción «{a}». Para la terminal está «nitido-terminal»."));
            }
            return Ok((o, Some(a)));
        }
    }
    Ok((o, None))
}

fn arrancar() -> Result<(), String> {
    let (o, objetivo) = leer_orden()?;
    let abrir = match objetivo {
        Some(s) if es_magnet(&s) => Some((Magnet::leer(&s)?, None)),
        Some(s) => Some(leer_torrent(Path::new(&s))?),
        None => None,
    };
    let enlace = abrir.as_ref().map(|(m, _)| m.escribir());
    if avisar_a_la_abierta(&o.cfg.carpeta, enlace.as_deref()) {
        return Ok(());
    }
    let ses = Sesion::nueva(o.cfg)?;
    let icono = eframe::icon_data::from_png_bytes(include_bytes!("../../recursos/icono-128.png")).map_err(|e| e.to_string())?;
    // Se usa una sola vez, en el intento que consiga abrir la ventana.
    let inicio = Rc::new(Cell::new(Some((ses, o.escritas, abrir))));
    let mut error = String::new();
    // Con bordes suavizados si la tarjeta gráfica puede; si no, sin ellos.
    for multisampling in [4, 0] {
        let nativas = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("Nitido Torrent")
                .with_app_id("nitido-torrent")
                .with_icon(icono.clone())
                .with_inner_size([1000.0, 740.0])
                .with_min_inner_size([620.0, 460.0]),
            multisampling,
            centered: true,
            ..Default::default()
        };
        let i = inicio.clone();
        let crear = move |cc: &eframe::CreationContext<'_>| -> Result<Box<dyn eframe::App>, _> {
            let (ses, escritas, abrir) = i.take().ok_or("la ventana ya se había creado")?;
            let app = App::nueva(&cc.egui_ctx, ses, escritas);
            if let Some((m, meta)) = abrir {
                // Si ya estaba en la lista restaurada, basta con mostrarla.
                let _ = app.ses.agregar(m, meta);
            }
            Ok(Box::new(app))
        };
        match eframe::run_native("Nitido Torrent", nativas, Box::new(crear)) {
            Ok(()) => return Ok(()),
            Err(e) => error = e.to_string(),
        }
    }
    Err(format!("No se pudo abrir la ventana. Actualizar los controladores de la tarjeta gráfica suele arreglarlo.\n\n{error}"))
}

fn main() {
    if let Err(e) = arrancar() {
        eprintln!("Error: {e}");
        #[cfg(any(windows, target_os = "macos"))]
        rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("Nitido Torrent").set_description(&e).show();
        std::process::exit(1);
    }
}
