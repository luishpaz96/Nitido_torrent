//! El aspecto: colores, letra y las piezas dibujadas a mano, todo sacado del logo.

use crate::logo;
use eframe::egui::{
    self, epaint::Vertex, pos2, vec2, Align2, Color32, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Mesh,
    Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, Ui, WidgetInfo, Role,
};
use nitido_torrent::tr;
use std::sync::Arc;

pub const NOCHE: Color32 = Color32::from_rgb(0x0b, 0x13, 0x2a);
pub const PANEL: Color32 = Color32::from_rgb(0x12, 0x1e, 0x3e);
pub const LINEA: Color32 = Color32::from_rgb(0x25, 0x38, 0x66);
pub const TEXTO: Color32 = Color32::from_rgb(0xf4, 0xfa, 0xfd);
pub const CLARO: Color32 = Color32::from_rgb(0xbb, 0xe3, 0xef);
pub const TENUE: Color32 = Color32::from_rgb(0x9a, 0xba, 0xd2);
pub const CIAN: Color32 = Color32::from_rgb(0x01, 0xdb, 0xf7);
pub const CELESTE: Color32 = Color32::from_rgb(0x07, 0x9c, 0xf6);
pub const AZUL: Color32 = Color32::from_rgb(0x01, 0x66, 0xfc);
pub const TURQUESA: Color32 = Color32::from_rgb(0x01, 0xb8, 0xa2);
pub const VERDE: Color32 = Color32::from_rgb(0x03, 0xd5, 0x94);
pub const RIESGO: Color32 = Color32::from_rgb(0xff, 0x9a, 0x8a);

pub fn negrita() -> FontFamily {
    FontFamily::Name("negrita".into())
}

pub fn texto(s: impl Into<String>, tam: f32, color: Color32) -> RichText {
    RichText::new(s).size(tam).color(color)
}

/// Texto corrido, con aire entre líneas.
pub fn parrafo(s: impl Into<String>, tam: f32, color: Color32) -> egui::Label {
    egui::Label::new(texto(s, tam, color).line_height(Some((tam * 1.5).round()))).wrap()
}

pub fn fuerte(s: impl Into<String>, tam: f32, color: Color32) -> RichText {
    texto(s, tam, color).family(negrita())
}

pub fn aplicar(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    for (nombre, familia, datos) in [
        ("media", FontFamily::Proportional, &include_bytes!("../../recursos/fuentes/Montserrat-Medium.ttf")[..]),
        ("negrita", negrita(), &include_bytes!("../../recursos/fuentes/Montserrat-Bold.ttf")[..]),
    ] {
        f.font_data.insert(nombre.into(), Arc::new(FontData::from_static(datos)));
        f.families.entry(familia).or_default().insert(0, nombre.into());
    }
    f.families.insert(FontFamily::Monospace, vec!["media".into()]);
    ctx.set_fonts(f);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|e| {
        e.spacing.item_spacing = vec2(18.0, 6.0);
        e.interaction.selectable_labels = false;
        let v = &mut e.visuals;
        v.panel_fill = NOCHE;
        v.window_fill = PANEL;
        v.extreme_bg_color = PANEL;
        v.hyperlink_color = CLARO;
        v.override_text_color = Some(TEXTO);
        v.selection.bg_fill = AZUL;
        v.selection.stroke = Stroke::new(1.5, CIAN);
        v.text_cursor.stroke = Stroke::new(2.0, CIAN);
    });
}

fn mezclar(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)) as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// El recorrido de color del logo, de la punta cian a la esquina verde.
fn degradado(t: f32) -> Color32 {
    let paradas = [CIAN, CELESTE, AZUL, TURQUESA, VERDE];
    let x = t.clamp(0.0, 1.0) * (paradas.len() - 1) as f32;
    let i = (x as usize).min(paradas.len() - 2);
    mezclar(paradas[i], paradas[i + 1], x - i as f32)
}

fn cara(m: &mut Mesh, p: [Pos2; 3], c: Color32) {
    let n = m.vertices.len() as u32;
    m.vertices.extend(p.map(|pos| Vertex { pos, uv: egui::epaint::WHITE_UV, color: c }));
    m.indices.extend([n, n + 1, n + 2]);
}

pub fn simbolo(p: &Painter, r: Rect, fuerza: f32) {
    let e = (r.width() / logo::ANCHO).min(r.height() / logo::ALTO);
    let o = r.center() - vec2(logo::ANCHO, logo::ALTO) * e / 2.0;
    let mut m = Mesh::default();
    for (c, t) in logo::CARAS {
        let c = Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, *c as u8);
        cara(&mut m, t.map(|(x, y)| o + vec2(x as f32, y as f32) * e), mezclar(NOCHE, c, fuerza));
    }
    p.add(Shape::mesh(m));
}

/// Símbolo y nombre en una línea, con las mismas proporciones de letra del logo.
pub fn encabezado(ui: &mut Ui) {
    let (r, resp) = ui.allocate_exact_size(vec2(214.0, 60.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, "Nitido Torrent"));
    let p = ui.painter();
    simbolo(p, Rect::from_min_size(r.min, vec2(50.0, 60.0)), 1.0);
    let x = r.min.x + 66.0;
    p.text(pos2(x, r.min.y + 24.0), Align2::LEFT_CENTER, "NÍTIDO", FontId::new(30.0, negrita()), TEXTO);
    let mut x = x + 2.0;
    for c in "TORRENT".chars() {
        let q = p.text(pos2(x, r.min.y + 48.0), Align2::LEFT_CENTER, c, FontId::proportional(13.0), CLARO);
        x = q.max.x + 7.4;
    }
}

/// Línea fina con el recorrido de color del logo.
pub fn linea(p: &Painter, r: Rect) {
    let mut m = Mesh::default();
    let n = 24;
    for i in 0..n {
        let x = |k: usize| r.min.x + r.width() * k as f32 / n as f32;
        let c = degradado(i as f32 / (n - 1) as f32);
        cara(&mut m, [pos2(x(i), r.min.y), pos2(x(i + 1), r.min.y), pos2(x(i), r.max.y)], c);
        cara(&mut m, [pos2(x(i + 1), r.min.y), pos2(x(i + 1), r.max.y), pos2(x(i), r.max.y)], c);
    }
    p.add(Shape::mesh(m));
}

/// Botón principal: dos caras, como la flecha, con la esquina cortada.
pub fn boton(ui: &mut Ui, s: impl Into<String>, activo: bool) -> Response {
    let s: String = s.into();
    let letra = ui.painter().layout_no_wrap(s.clone(), FontId::new(15.0, negrita()), NOCHE);
    let tam = letra.size() + vec2(44.0, 24.0);
    let (r, resp) = ui.allocate_exact_size(tam, if activo { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, activo, s.as_str()));
    let brillo = if resp.is_pointer_button_down_on() { -0.15 } else if resp.hovered() { 0.22 } else { 0.0 };
    let tono = |c: Color32| mezclar(c, if brillo < 0.0 { NOCHE } else { TEXTO }, f32::abs(brillo));
    let (a, b) = if activo { (tono(CIAN), tono(CELESTE)) } else { (PANEL, LINEA) };
    let k = 12.0;
    let (e1, e2) = (pos2(r.max.x - k, r.min.y), pos2(r.max.x, r.min.y + k));
    let (bi, bd) = (r.left_bottom(), r.right_bottom());
    let quiebre = pos2(r.min.x + r.width() * 0.42, r.max.y);
    let mut m = Mesh::default();
    cara(&mut m, [r.min, e1, quiebre], a);
    cara(&mut m, [r.min, quiebre, bi], a);
    cara(&mut m, [e1, e2, quiebre], b);
    cara(&mut m, [e2, bd, quiebre], b);
    ui.painter().add(Shape::mesh(m));
    if resp.has_focus() {
        let borde = [r.min, e1, e2, bd, bi, r.min].map(|q| r.center() + (q - r.center()) * 1.0);
        ui.painter().line(borde.to_vec(), Stroke::new(2.0, TEXTO));
    }
    let color = if activo { NOCHE } else { TENUE };
    ui.painter().galley_with_override_text_color(r.center() - letra.size() / 2.0, letra, color);
    if activo { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// Interruptor de los ajustes. Devuelve si se pulsó.
pub fn interruptor(ui: &mut Ui, encendido: bool, activo: bool, leer: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(54.0, 28.0), if activo { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::selected(Role::Switch, activo, encendido, leer));
    let p = ui.painter();
    let t = ui.ctx().animate_bool(resp.id, encendido);
    let mut m = Mesh::default();
    let (a, b) = (mezclar(LINEA, CIAN, t), mezclar(LINEA, CELESTE, t));
    cara(&mut m, [r.left_top(), r.right_top(), r.left_bottom()], a);
    cara(&mut m, [r.right_top(), r.right_bottom(), r.left_bottom()], b);
    p.add(Shape::mesh(m));
    let x = r.min.x + 14.0 + t * (r.width() - 28.0);
    p.rect_filled(Rect::from_center_size(pos2(x, r.center().y), vec2(20.0, 20.0)), 0.0, mezclar(CLARO, NOCHE, t));
    if resp.has_focus() {
        p.rect_stroke(r.expand(3.0), 0.0, Stroke::new(1.5, TEXTO), egui::StrokeKind::Outside);
    }
    let pulsado = resp.clicked();
    if activo {
        resp.on_hover_cursor(CursorIcon::PointingHand);
    }
    pulsado
}

/// Opciones que se excluyen entre sí, una junto a otra. Devuelve la pulsada.
pub fn alternativas(ui: &mut Ui, opciones: &[&str], elegida: usize) -> Option<usize> {
    let mut r = None;
    ui.spacing_mut().item_spacing.x = 0.0;
    for (i, s) in opciones.iter().enumerate() {
        let suya = i == elegida;
        let color = if suya { NOCHE } else { CLARO };
        let letra = ui.painter().layout_no_wrap(s.to_string(), FontId::new(14.0, negrita()), color);
        let (q, resp) = ui.allocate_exact_size(letra.size() + vec2(32.0, 18.0), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, suya, *s));
        let fondo = if suya { CIAN } else if resp.hovered() { LINEA } else { NOCHE };
        ui.painter().rect_filled(q, 0.0, fondo);
        if resp.has_focus() {
            ui.painter().rect_stroke(q.shrink(3.0), 0.0, Stroke::new(1.5, color), egui::StrokeKind::Inside);
        }
        ui.painter().galley(q.center() - letra.size() / 2.0, letra, color);
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() && !suya {
            r = Some(i);
        }
    }
    r
}

/// Fila con casilla: se puede pulsar en cualquier punto.
pub fn fila_casilla(ui: &mut Ui, marcada: &mut bool, nombre: &str, nota: &str, derecha: &str, color: Color32) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let cambio = resp.clicked();
    if cambio {
        *marcada = !*marcada;
    }
    let leer = if nota.is_empty() { nombre.to_string() } else { format!("{nombre}, {nota}") };
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *marcada, leer.as_str()));
    let p = ui.painter();
    if resp.hovered() || resp.has_focus() {
        p.rect_filled(r, 0.0, mezclar(PANEL, LINEA, 0.55));
    }
    if resp.has_focus() {
        p.rect_stroke(r, 0.0, Stroke::new(1.5, CIAN), egui::StrokeKind::Inside);
    }
    let c = Rect::from_center_size(pos2(r.min.x + 20.0, r.center().y), vec2(18.0, 18.0));
    if *marcada {
        let mut m = Mesh::default();
        cara(&mut m, [c.left_top(), c.right_top(), c.left_bottom()], CIAN);
        cara(&mut m, [c.right_top(), c.right_bottom(), c.left_bottom()], CELESTE);
        p.add(Shape::mesh(m));
        let v = [c.min + vec2(4.0, 9.5), c.min + vec2(7.8, 13.0), c.min + vec2(14.0, 5.2)];
        p.line(v.to_vec(), Stroke::new(2.4, NOCHE));
    } else {
        p.rect_stroke(c, 0.0, Stroke::new(1.5, TENUE), egui::StrokeKind::Inside);
    }
    let d = p.text(pos2(r.max.x - 12.0, r.center().y), Align2::RIGHT_CENTER, derecha, FontId::proportional(14.0), TENUE);
    let mut fin = d.min.x - 16.0;
    if !nota.is_empty() {
        let q = p.text(pos2(fin, r.center().y), Align2::RIGHT_CENTER, nota, FontId::proportional(13.0), color);
        fin = q.min.x - 16.0;
    }
    let cortado = recortado(p, pos2(r.min.x + 42.0, r.center().y), fin, nombre, 15.0, color);
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if cortado {
        resp.on_hover_text(nombre);
    }
    cambio
}

/// Una línea de texto que termina en «…» si no cabe antes de `hasta`.
/// Devuelve si hubo que cortarla.
pub fn recortado(p: &Painter, izq: Pos2, hasta: f32, s: &str, tam: f32, color: Color32) -> bool {
    let mut t = egui::text::LayoutJob::simple_singleline(s.into(), FontId::proportional(tam), color);
    t.wrap = egui::text::TextWrapping::truncate_at_width((hasta - izq.x).max(20.0));
    let g = p.layout_job(t);
    let cortado = g.elided;
    p.galley(izq - vec2(0.0, g.size().y / 2.0), g, color);
    cortado
}

const BASE: f32 = 26.0;
const ALTO: f32 = 20.0;
const FILAS: usize = 3;

/// Cuántas caras caben en ese ancho.
pub fn caras_del_mapa(ancho: f32) -> usize {
    ((ancho / (BASE / 2.0)).ceil() as usize + 1) * FILAS
}

/// El torrent como una franja de cristal: cada cara es una parte del archivo,
/// oscura mientras falta y con su color del logo cuando ya se comprobó.
pub fn mapa(ui: &mut Ui, celdas: &str, porcentaje: u64) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ALTO * FILAS as f32), Sense::hover());
    resp.widget_info(|| {
        let mut i = WidgetInfo::labeled(Role::ProgressIndicator, true, tr!("Avance", "Progress"));
        i.value = Some(porcentaje as f64);
        i
    });
    let b = celdas.as_bytes();
    if b.is_empty() || !ui.is_rect_visible(r) {
        return;
    }
    let total = caras_del_mapa(r.width());
    let mut m = Mesh::default();
    for k in 0..total {
        let (col, fila) = (k / FILAS, k % FILAS);
        let x = r.min.x + (col as f32 - 1.0) * BASE / 2.0;
        let (y1, y2) = (r.min.y + fila as f32 * ALTO, r.min.y + (fila + 1) as f32 * ALTO);
        // Alternar hacia arriba y hacia abajo cubre la franja sin huecos.
        let p = if (col + fila) % 2 == 0 {
            [pos2(x, y2), pos2(x + BASE / 2.0, y1), pos2(x + BASE, y2)]
        } else {
            [pos2(x, y1), pos2(x + BASE, y1), pos2(x + BASE / 2.0, y2)]
        };
        // Variación fija por cara: lo que le da aspecto tallado.
        let mut h = (k as u32 ^ 0x5bd1).wrapping_mul(0x9e37_79b1);
        h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca77);
        let azar = ((h ^ (h >> 13)) % 1000) as f32 / 1000.0;
        let vacia = mezclar(PANEL, LINEA, azar * 0.55);
        let t = (col as f32 / (total / FILAS) as f32 + (fila as f32 - 1.0) * 0.05 + (azar - 0.5) * 0.12).clamp(0.0, 1.0);
        let llena = mezclar(degradado(t), if azar < 0.5 { NOCHE } else { TEXTO }, (azar - 0.5).abs() * 0.44);
        let c = match b[k * b.len() / total] {
            b'a' => mezclar(CLARO, TEXTO, azar),
            d => mezclar(vacia, llena, (d - b'0') as f32 / 9.0),
        };
        cara(&mut m, p, c);
    }
    ui.painter_at(r).add(Shape::mesh(m));
}
