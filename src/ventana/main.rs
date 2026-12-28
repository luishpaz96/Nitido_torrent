//! La aplicación: una ventana propia, sin navegador ni servidor web.

#![forbid(unsafe_code)]
#![cfg_attr(windows, windows_subsystem = "windows")] // sin ventana negra detrás

mod estilo;
mod foto;
#[rustfmt::skip]
mod logo;

use eframe::egui::{self, pos2, vec2, Align, Color32, Frame, Layout, Margin, Rect, ScrollArea, TextEdit, Ui, ViewportCommand};
use estilo::{fuerte, texto, CIAN, CLARO, LINEA, NOCHE, PANEL, RIESGO, TENUE, TEXTO, VERDE};
use foto::Foto;
use nitido_torrent::guardado::Vigia;
use nitido_torrent::idioma::{self, Idioma, Texto};
use nitido_torrent::instancia::{avisar_a_la_abierta, Instancia};
use nitido_torrent::magnet::Magnet;
use nitido_torrent::meta::Meta;
use nitido_torrent::opciones::Opciones;
use nitido_torrent::red::{candado, tamano};
use nitido_torrent::torrent::{Fase, Sesion};
use nitido_torrent::{ajustes, asociar, es_magnet, tr};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::mpsc::{channel, Receiver, Sender};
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
    Aviso(Texto, bool),
    Asociado(bool),
    /// Terminó de activar o quitar la apertura con un clic.
    Asociacion(Result<Texto, Texto>, bool),
}

struct App {
    ses: Arc<Sesion>,
    vigia: Option<Vigia>,
    instancia: Option<Instancia>,
    entradas: Receiver<Entrada>,
    tx: Sender<Entrada>,
    opciones: Vec<String>,
    enlace: String,
    aviso: Option<(Texto, bool, Instant)>,
    fotos: Vec<Foto>,
    ultima: Option<Instant>,
    detalle: Option<[u8; 20]>,
    marcas: HashMap<[u8; 20], Vec<bool>>,
    asociado: bool,
    /// Se está cambiando la asociación; en Windows tarda un momento.
    asociando: bool,
    aviso_ajustes: Option<(Texto, bool)>,
    ajustes: bool,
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
            tx,
            opciones,
            enlace: String::new(),
            aviso: None,
            fotos: Vec::new(),
            ultima: None,
            detalle: None,
            marcas: HashMap::new(),
            asociado: false,
            asociando: false,
            aviso_ajustes: None,
            ajustes: false,
            celdas: 200,
        }
    }

    fn avisar(&mut self, s: Texto, bien: bool) {
        self.aviso = Some((s, bien, Instant::now()));
    }

    fn agregar(&mut self, r: Result<(Magnet, Option<Meta>), Texto>) -> bool {
        match r.and_then(|(m, meta)| self.ses.agregar(m, meta)) {
            Ok(_) => self.aviso = None,
            Err(e) => {
                self.avisar(frase(e), false);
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
                    ("zenity", &["--file-selection", "--file-filter=*.torrent", "--title=.torrent"]),
                    ("kdialog", &["--getopenfilename", ".", "*.torrent"]),
                ];
                let r = intentos.iter().find_map(|(p, a)| std::process::Command::new(p).args(*a).output().ok());
                let _ = tx.send(match r {
                    Some(s) if s.status.success() => {
                        Entrada::Archivo(String::from_utf8_lossy(&s.stdout).trim_end_matches('\n').into())
                    }
                    Some(_) => return,
                    None => Entrada::Aviso(tr!("Arrastra el archivo .torrent hasta esta ventana.", "Drag the .torrent file onto this window."), true),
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
                if ui.link(texto(tr!("Abrir la carpeta", "Open folder"), 14.0, CLARO)).clicked() {
                    let _ = std::fs::create_dir_all(&self.ses.cfg.carpeta);
                    asociar::abrir_carpeta(&self.ses.cfg.carpeta);
                }
                if ui.link(texto(tr!("Ajustes", "Settings"), 14.0, CLARO)).clicked() {
                    self.ajustes = true;
                    self.aviso_ajustes = None;
                }
            });
        });
    }

    fn entrada(&mut self, ui: &mut Ui) {
        let mut agregar = false;
        let marco = Frame::new().fill(PANEL).inner_margin(Margin { left: 20, right: 12, top: 12, bottom: 14 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    agregar |= estilo::boton(ui, tr!("Agregar", "Add"), true).clicked();
                    if ui.link(texto(tr!("Pegar", "Paste"), 14.0, CLARO)).clicked() {
                        self.enlace.clear();
                        ui.memory_mut(|m| m.request_focus(egui::Id::unique("enlace")));
                        ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
                    }
                    let campo = TextEdit::singleline(&mut self.enlace)
                        .id(egui::Id::unique("enlace"))
                        .hint_text(texto(tr!("Pega aquí un enlace magnet", "Paste a magnet link here"), 17.0, TENUE))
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
                self.avisar(tr!("Pega un enlace que empiece por «magnet:?».", "Paste a link that starts with \u{201c}magnet:?\u{201d}."), false);
            } else if self.agregar(Magnet::leer(&s).map(|m| (m, None))) {
                self.enlace.clear();
            }
        }
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.link(texto(tr!("Elegir un archivo .torrent", "Choose a .torrent file"), 13.5, CLARO)).clicked() {
                    self.elegir_archivo(ui.ctx());
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let s = tr!("Se guarda en {}", "Saving to {}", self.ses.cfg.carpeta.display());
                    ui.add(egui::Label::new(texto(s, 13.5, TENUE)).truncate());
                });
            });
        });
        if let Some((s, bien, _)) = &self.aviso {
            ui.add_space(4.0);
            ui.add(egui::Label::new(fuerte(s.clone(), 14.5, if *bien { VERDE } else { RIESGO })).wrap());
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
                ui.label(fuerte(tr!("Nada en la lista todavía", "Nothing in the list yet"), 23.0, TEXTO));
                ui.add_space(6.0);
                for s in [
                    tr!(
                        "Al agregar un magnet verás primero qué archivos trae. No se baja ninguno hasta que elijas cuáles quieres.",
                        "When you add a magnet you'll see which files it has first. Nothing downloads until you choose what you want."
                    ),
                    tr!(
                        "Quienes comparten el mismo torrent pueden ver tu dirección IP, como con cualquier programa de este tipo. Nitido Torrent no la oculta.",
                        "People sharing the same torrent can see your IP address, as with any program of this kind. Nitido Torrent doesn't hide it."
                    ),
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
                if ui.link(texto(tr!("Quitar de la lista", "Remove from list"), 14.0, CLARO)).on_hover_text(tr!("Los archivos que ya bajaste se quedan en tu carpeta", "Files you already downloaded stay in your folder").to_string()).clicked() {
                    self.ses.quitar(&f.id);
                    self.marcas.remove(&f.id);
                    self.ultima = None;
                }
                if ui.link(texto(if abierto { tr!("Ocultar detalles", "Hide details") } else { tr!("Ver detalles", "Show details") }, 14.0, CLARO)).clicked() {
                    self.detalle = if abierto { None } else { Some(f.id) };
                    self.ultima = None;
                }
                if f.se_puede_pausar() && ui.link(texto(if f.pausado { tr!("Seguir", "Resume") } else { tr!("Pausar", "Pause") }, 14.0, CLARO)).clicked() {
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
        let marcas = marcas_de(&mut self.marcas, f);
        let mut bajar = false;
        Frame::new().fill(PANEL).inner_margin(Margin::symmetric(12, 14)).show(ui, |ui| {
            let riesgo = f.archivos.iter().filter(|a| a.riesgo).count();
            if riesgo > 0 {
                let s = if riesgo == 1 {
                    tr!(
                        "1 archivo puede ejecutar programas en tu equipo. Bájalo sólo si sabes qué es.",
                        "1 file can run programs on your computer. Download it only if you know what it is."
                    )
                } else {
                    tr!(
                        "{riesgo} archivos pueden ejecutar programas en tu equipo. Bájalos sólo si sabes qué son.",
                        "{riesgo} files can run programs on your computer. Download them only if you know what they are."
                    )
                };
                Frame::new().inner_margin(Margin { left: 8, bottom: 6, ..Margin::ZERO }).show(ui, |ui| {
                    ui.add(egui::Label::new(fuerte(s, 14.0, RIESGO)).wrap());
                });
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().id_salt(("elegir", f.id)).max_height(306.0).show_rows(ui, 34.0, f.archivos.len(), |ui, filas| {
                for i in filas {
                    let a = &f.archivos[i];
                    let (nota, color) = if a.riesgo {
                        (tr!("puede ejecutar programas", "can run programs"), RIESGO)
                    } else {
                        (Texto::default(), TEXTO)
                    };
                    estilo::fila_casilla(ui, &mut marcas[i], &a.nombre, &nota.to_string(), &tamano(a.total), color);
                }
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let n = marcas.iter().filter(|m| **m).count();
                let s = if n == 0 {
                    tr!("Elige al menos un archivo", "Choose at least one file")
                } else {
                    let (c, t) = (Texto::cuantos(n, ["archivo", "archivos"], ["file", "files"]), tamano(marcado(f, marcas)));
                    tr!("Bajar {c} ({t})", "Download {c} ({t})")
                };
                bajar = estilo::boton(ui, s, n > 0).clicked();
                if marcas.len() > 1 {
                    let todos = n == marcas.len();
                    if ui.link(texto(if todos { tr!("Desmarcar todo", "Untick all") } else { tr!("Marcar todo", "Tick all") }, 14.0, CLARO)).clicked() {
                        marcas.fill(!todos);
                    }
                }
            });
        });
        if bajar {
            self.bajar(f);
        }
    }

    /// Empieza con los archivos marcados; si no hay ninguno, no hace nada.
    fn bajar(&mut self, f: &Foto) {
        let marcas = marcas_de(&mut self.marcas, f);
        if !marcas.iter().any(|m| *m) {
            return;
        }
        let mut q = vec![false; f.t.meta.get().map_or(0, |m| m.archivos.len())];
        for (a, m) in f.archivos.iter().zip(marcas.iter()) {
            q[a.indice] = *m;
        }
        match f.t.elegir(q) {
            Ok(()) => {
                self.marcas.remove(&f.id);
            }
            Err(e) => self.avisar(frase(e), false),
        }
        self.ultima = None;
    }

    /// Barra fija de abajo: aparece cuando hay varios torrents por confirmar.
    fn barra_bajar_todo(&mut self, ui: &mut Ui, r: Rect, margen: f32, fotos: &[Foto]) {
        ui.painter().rect_filled(r, 0.0, PANEL);
        estilo::linea(ui.painter(), Rect::from_min_size(r.min, vec2(r.width(), 3.0)));
        let por_elegir = || fotos.iter().filter(|f| f.fase == Fase::Elegir);
        let (mut bytes, mut fuera) = (0, 0);
        for f in por_elegir() {
            let marcas = marcas_de(&mut self.marcas, f);
            bytes += marcado(f, marcas);
            fuera += f.archivos.iter().zip(marcas.iter()).filter(|(a, m)| a.riesgo && !**m).count();
        }
        let algo = por_elegir().any(|f| self.marcas.get(&f.id).is_some_and(|m| m.contains(&true)));
        let dentro = Rect::from_min_max(pos2(r.min.x + margen, r.min.y + 3.0), pos2(r.max.x - margen, r.max.y));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(dentro).layout(Layout::right_to_left(Align::Center)));
        let t = tamano(bytes);
        let pulsado = estilo::boton(&mut ui, tr!("Bajar todo ({t})", "Download all ({t})"), algo).clicked();
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(if fuera > 0 { 13.0 } else { 23.0 });
                let n = por_elegir().count();
                let s = tr!("{n} torrents esperan que elijas", "{n} torrents are waiting for you to choose");
                ui.add(egui::Label::new(texto(s, 15.0, TEXTO)).truncate());
                if fuera > 0 {
                    let c = Texto::cuantos(fuera, ["archivo", "archivos"], ["file", "files"]);
                    let s = tr!("Sin {c} que podría ejecutar programas", "Leaving out {c} that could run programs");
                    ui.add(egui::Label::new(texto(s, 13.0, RIESGO)).truncate());
                }
            });
        });
        if pulsado {
            por_elegir().for_each(|f| self.bajar(f));
        }
    }

    // ---- Ajustes ----------------------------------------------------------

    fn ventana_ajustes(&mut self, ctx: &egui::Context) {
        let marco = Frame::new().fill(PANEL).inner_margin(Margin { left: 28, right: 28, top: 26, bottom: 26 });
        let mut cerrar = false;
        let m = egui::Modal::new(egui::Id::unique("ajustes"))
            .frame(marco)
            .backdrop_color(Color32::from_rgba_unmultiplied(4, 8, 20, 190))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 110.0).min(500.0));
                ui.label(fuerte(tr!("Ajustes", "Settings"), 22.0, TEXTO));
                ui.add_space(16.0);
                self.ajuste_magnets(ui);
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.scope(|ui| {
                            // De derecha a izquierda, por eso el orden invertido.
                            let elegida = (idioma::actual() == Idioma::Es) as usize;
                            if let Some(i) = estilo::alternativas(ui, &["English", "Español"], elegida) {
                                ajustes::cambiar_idioma([Idioma::En, Idioma::Es][i]);
                            }
                        });
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.label(texto(tr!("Idioma", "Language"), 16.0, TEXTO));
                        });
                    });
                });
                ui.add_space(26.0);
                cerrar = estilo::boton(ui, tr!("Listo", "Done"), true).clicked();
            });
        let r = m.response.rect;
        estilo::linea(&ctx.layer_painter(m.response.layer_id), Rect::from_min_size(r.min, vec2(r.width(), 3.0)));
        if cerrar || m.should_close() {
            self.ajustes = false;
        }
    }

    fn ajuste_magnets(&mut self, ui: &mut Ui) {
        let titulo = tr!("Abrir enlaces magnet con un clic", "Open magnet links with one click");
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let puede = asociar::POSIBLE && !self.asociando;
                if estilo::interruptor(ui, self.asociado, puede, &titulo.to_string()) {
                    self.asociando = true;
                    self.aviso_ajustes = None;
                    let (poner, opciones, tx, ctx) =
                        (!self.asociado, self.opciones.clone(), self.tx.clone(), ui.ctx().clone());
                    std::thread::spawn(move || {
                        let r = if poner { asociar::poner(&opciones) } else { asociar::quitar() };
                        let _ = tx.send(Entrada::Asociacion(r, asociar::activo()));
                        ctx.request_repaint();
                    });
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(texto(titulo.clone(), 16.0, TEXTO));
                });
            });
        });
        let s = if asociar::POSIBLE {
            tr!(
                "Al hacer clic en un magnet en tu navegador se abre Nitido Torrent y te enseña los archivos.",
                "Clicking a magnet in your browser opens Nitido Torrent and shows you its files."
            )
        } else {
            tr!(
                "En macOS todavía no está disponible: copia y pega el enlace.",
                "Not available on macOS yet: copy and paste the link."
            )
        };
        ui.add(estilo::parrafo(s, 14.0, TENUE));
        if let Some((s, bien)) = &self.aviso_ajustes {
            ui.add_space(4.0);
            ui.add(egui::Label::new(fuerte(s.clone(), 14.0, if *bien { VERDE } else { RIESGO })).wrap());
        }
    }
}

/// Lo marcado en cada torrent; de entrada, todo menos lo que ejecuta programas.
fn marcas_de<'a>(marcas: &'a mut HashMap<[u8; 20], Vec<bool>>, f: &Foto) -> &'a mut Vec<bool> {
    let m = marcas.entry(f.id).or_default();
    if m.len() != f.archivos.len() {
        *m = f.archivos.iter().map(|a| !a.riesgo).collect();
    }
    m
}

fn marcado(f: &Foto, marcas: &[bool]) -> u64 {
    f.archivos.iter().zip(marcas).filter(|(_, m)| **m).map(|(a, _)| a.total).sum()
}

fn detalles(ui: &mut Ui, f: &Foto) {
    let titulo = |ui: &mut Ui, s: Texto| {
        ui.label(fuerte(s, 15.0, TEXTO));
        ui.add_space(2.0);
    };
    let lista = |ui: &mut Ui, id: &str, n: usize, fila: &dyn Fn(usize) -> (String, Texto, Color32)| {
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
                    let q = p.text(pos2(r.max.x - 10.0, y), egui::Align2::RIGHT_CENTER, b.to_string(), egui::FontId::proportional(13.5), TENUE);
                    estilo::recortado(p, pos2(r.min.x, y), q.min.x - 14.0, &a, 14.0, color);
                }
            });
        });
        ui.add_space(16.0);
    };
    Frame::new().fill(PANEL).inner_margin(Margin { left: 20, right: 12, top: 16, bottom: 2 }).show(ui, |ui| {
        if f.fase != Fase::Elegir && !f.archivos.is_empty() {
            titulo(ui, tr!("Archivos", "Files"));
            lista(ui, "archivos", f.archivos.len(), &|i| {
                let a = &f.archivos[i];
                let s = if !a.querido {
                    tr!("no se baja", "not downloaded")
                } else if a.hechos >= a.total {
                    tr!("listo, {}", "done, {}", tamano(a.total))
                } else {
                    tr!("{} % de {}", "{}% of {}", a.hechos as u128 * 100 / a.total as u128, tamano(a.total))
                };
                (a.nombre.clone(), s, if a.querido { TEXTO } else { TENUE })
            });
        }
        titulo(ui, tr!("A quién le pregunta", "Who it asks"));
        let s = tr!(
            "Reciben el identificador del torrent y ven tu IP. Aparte de ellos y de los peers de abajo, Nitido Torrent no contacta con nadie.",
            "They receive the torrent's identifier and see your IP. Apart from them and the peers below, Nitido Torrent contacts nobody."
        );
        ui.add(estilo::parrafo(s, 13.5, TENUE));
        ui.add_space(4.0);
        lista(ui, "fuentes", f.fuentes.len(), &|i| (f.fuentes[i].0.to_string(), f.fuentes[i].1.clone(), TEXTO));
        titulo(ui, tr!("Con quién intercambia", "Who it exchanges with"));
        if f.peers.is_empty() {
            ui.label(texto(tr!("Nadie conectado en este momento.", "Nobody connected right now."), 13.5, TENUE));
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
                Entrada::Asociacion(r, a) => {
                    self.asociado = a;
                    self.asociando = false;
                    self.aviso_ajustes = Some(match r {
                        Ok(s) => (s, true),
                        Err(e) => (frase(e), false),
                    });
                }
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
        let fotos = std::mem::take(&mut self.fotos);
        let varios = fotos.iter().filter(|f| f.fase == Fase::Elegir).count() > 1;
        let barra = if varios { 72.0 } else { 0.0 };
        if varios {
            let r = Rect::from_min_max(pos2(todo.min.x, todo.max.y - barra), todo.max);
            self.barra_bajar_todo(ui, r, margen, &fotos);
        }
        let ui = &mut dentro;
        self.cabecera(ui);
        ui.add_space(12.0);
        self.entrada(ui);
        // La barra de desplazamiento va en el margen, fuera del contenido.
        let ancho = ui.available_width();
        let mut lista = ui.available_rect_before_wrap();
        lista.max.x += margen - 4.0;
        lista.max.y = todo.max.y - barra;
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
        if self.ajustes {
            self.ventana_ajustes(ui.ctx());
        }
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

/// Convierte un mensaje de error en una frase: mayúscula al principio y punto.
fn frase(e: Texto) -> Texto {
    let f = |s: String| {
        let mut c = s.chars();
        let s: String = c.next().into_iter().flat_map(char::to_uppercase).chain(c).collect();
        format!("{}.", s.trim_end_matches('.'))
    };
    Texto::doble(|| f(e.to_string()), || f(e.to_string()))
}

fn leer_torrent(ruta: &Path) -> Result<(Magnet, Option<Meta>), Texto> {
    let nombre = ruta.file_name().unwrap_or_default().to_string_lossy();
    let n = std::fs::metadata(ruta).map_err(|_| tr!("no se pudo abrir «{nombre}»", "couldn't open \u{201c}{nombre}\u{201d}"))?.len();
    if n > MAX_TORRENT {
        return Err(tr!("«{nombre}» es demasiado grande para ser un archivo .torrent", "\u{201c}{nombre}\u{201d} is too large to be a .torrent file"));
    }
    let b = std::fs::read(ruta).map_err(|_| tr!("no se pudo abrir «{nombre}»", "couldn't open \u{201c}{nombre}\u{201d}"))?;
    let (m, meta) = Meta::de_torrent(&b).map_err(|_| tr!("«{nombre}» no es un archivo .torrent válido", "\u{201c}{nombre}\u{201d} isn't a valid .torrent file"))?;
    Ok((m, Some(meta)))
}

/// Opciones y, si lo hay, qué abrir.
fn leer_orden() -> Result<(Opciones, Option<String>), Texto> {
    let mut o = Opciones::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        // Un enlace lo escribe un desconocido: nada de lo que venga después de
        // «abrir» se interpreta como opción.
        if a == "abrir" {
            let resto: Vec<String> = args.collect();
            return match &resto[..] {
                [m] if es_magnet(m) => Ok((o, Some(m.clone()))),
                _ => Err(tr!("El enlace que llegó no es un magnet válido.", "The link received isn't a valid magnet.")),
            };
        }
        if !o.leer(&a, &mut args)? {
            if a.starts_with('-') || args.next().is_some() {
                return Err(tr!(
                    "No conozco la opción «{a}». Para la terminal está «nitido-terminal».",
                    "Unknown option \u{201c}{a}\u{201d}. For the terminal there is \u{201c}nitido-terminal\u{201d}."
                ));
            }
            return Ok((o, Some(a)));
        }
    }
    Ok((o, None))
}

fn arrancar() -> Result<(), Texto> {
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
    let icono = eframe::icon_data::from_png_bytes(include_bytes!("../../recursos/icono-128.png")).map_err(|e| tr!("{e}", "{e}"))?;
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
            let (ses, escritas, abrir) = i.take().ok_or("window already created")?;
            let app = App::nueva(&cc.egui_ctx, ses, escritas);
            if let Some((m, meta)) = abrir {
                // Si ya estaba en la lista restaurada, basta con mostrarla.
                let _ = app.ses.agregar(m, meta);
            }
            Ok(Box::new(app))
        };
        match eframe::run_native("Nitido Torrent", nativas, Box::new(crear)) {
            Ok(()) => return Ok(()),
            Err(e) => {
                // Sin escritorio no hay segundo intento que valga: se muestra la causa real.
                let sin_escritorio = matches!(e, eframe::Error::WinitEventLoop(_));
                error = e.to_string();
                if sin_escritorio {
                    break;
                }
            }
        }
    }
    Err(tr!(
        "No se pudo abrir la ventana. Actualizar los controladores de la tarjeta gráfica suele arreglarlo.\n\n{error}",
        "The window couldn't be opened. Updating your graphics card drivers usually fixes it.\n\n{error}"
    ))
}

fn main() {
    ajustes::cargar();
    if let Err(e) = arrancar() {
        eprintln!("Error: {e}");
        #[cfg(any(windows, target_os = "macos"))]
        rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("Nitido Torrent").set_description(e.to_string()).show();
        std::process::exit(1);
    }
}
