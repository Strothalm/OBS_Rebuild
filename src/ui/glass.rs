//! Dunkles Liquid-Glass-Design: Farben, Glasflächen und eigene Bedienelemente
//! (Drehregler, Fader mit Pegel, Schalter, Glas-Knöpfe).

use egui::epaint::{RectShape, Shadow};
use std::sync::atomic::{AtomicBool, Ordering};
use egui::{
    Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, Vec2,
};

pub const REC: Color32 = Color32::from_rgb(255, 69, 88);
pub const LIVE: Color32 = Color32::from_rgb(236, 72, 153);
pub const OK: Color32 = Color32::from_rgb(52, 199, 120);
pub const WARN: Color32 = Color32::from_rgb(240, 180, 60);

static LIGHT: AtomicBool = AtomicBool::new(false);
static CONTRAST: AtomicBool = AtomicBool::new(false);
static CALM: AtomicBool = AtomicBool::new(false);

pub fn set_high_contrast(on: bool) {
    CONTRAST.store(on, Ordering::Relaxed);
}
pub fn high_contrast() -> bool {
    CONTRAST.load(Ordering::Relaxed)
}
pub fn set_reduce_motion(on: bool) {
    CALM.store(on, Ordering::Relaxed);
}
/// Blinken und Pulsieren abschalten (Barrierefreiheit).
pub fn reduce_motion() -> bool {
    CALM.load(Ordering::Relaxed)
}

pub fn set_light(on: bool) {
    LIGHT.store(on, Ordering::Relaxed);
}
pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

/// Vordergrund mit Deckkraft: im dunklen Design weiß, im hellen schwarz.
pub fn fg(a: u8) -> Color32 {
    let a = if high_contrast() { (a as u32 * 2).min(255) as u8 } else { a };
    if is_light() {
        Color32::from_black_alpha((a as f32 * 0.85) as u8)
    } else {
        Color32::from_white_alpha(a)
    }
}
pub fn text() -> Color32 {
    if is_light() { Color32::from_rgb(22, 22, 26) } else { Color32::from_rgb(236, 236, 240) }
}
pub fn dim() -> Color32 {
    match (is_light(), high_contrast()) {
        (true, false) => Color32::from_rgb(110, 110, 120),
        (true, true) => Color32::from_rgb(50, 50, 60),
        (false, false) => Color32::from_rgb(138, 138, 148),
        (false, true) => Color32::from_rgb(205, 205, 215),
    }
}
/// Einzige Akzentfarbe, sparsam eingesetzt.
pub fn accent() -> Color32 {
    if is_light() { Color32::from_rgb(10, 110, 230) } else { Color32::from_rgb(120, 170, 255) }
}
/// Füllung der Glasflächen.
pub fn glass_fill() -> Color32 {
    // Etwas durchsichtiger: das weiche Licht im Hintergrund scheint durch (Liquid Glass).
    if is_light() { Color32::from_rgba_unmultiplied(255, 255, 255, 190) } else { Color32::from_rgba_unmultiplied(16, 17, 22, 168) }
}

pub fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Texturen für Verläufe, einmal beim Start erzeugt.
pub struct Textures {
    /// Senkrechter Glas-Verlauf: oben heller, unten fast durchsichtig.
    pub sheen: TextureHandle,
    /// Waagerechter Pegel-Verlauf grün → gelb → rot.
    pub meter: TextureHandle,
}

impl Textures {
    pub fn new(ctx: &egui::Context) -> Self {
        let h = 64;
        let mut px = Vec::with_capacity(h * 4);
        for y in 0..h {
            let t = y as f32 / (h - 1) as f32;
            let a = (40.0 * (1.0 - t).powf(1.6) + 6.0) as u8;
            px.extend_from_slice(&[255, 255, 255, a]);
        }
        let sheen = ctx.load_texture(
            "glass-sheen",
            egui::ColorImage::from_rgba_unmultiplied([1, h], &px),
            TextureOptions::LINEAR,
        );
        let w = 128;
        let mut px = Vec::with_capacity(w * 4);
        for x in 0..w {
            let t = x as f32 / (w - 1) as f32;
            let (r, g, b) = if t < 0.7 {
                let k = t / 0.7;
                (lerp(80.0, 140.0, k), lerp(220.0, 240.0, k), lerp(170.0, 120.0, k))
            } else if t < 0.88 {
                let k = (t - 0.7) / 0.18;
                (lerp(140.0, 255.0, k), lerp(240.0, 210.0, k), lerp(120.0, 90.0, k))
            } else {
                let k = (t - 0.88) / 0.12;
                (255.0, lerp(210.0, 80.0, k), lerp(90.0, 100.0, k))
            };
            px.extend_from_slice(&[r as u8, g as u8, b as u8, 255]);
        }
        let meter = ctx.load_texture(
            "meter-gradient",
            egui::ColorImage::from_rgba_unmultiplied([w, 1], &px),
            TextureOptions::LINEAR,
        );
        Self { sheen, meter }
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Grund-Theme für egui (schwarz oder hell).
pub fn apply_theme(ctx: &egui::Context) {
    let light = is_light();
    ctx.set_theme(if light { egui::Theme::Light } else { egui::Theme::Dark });
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        *v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = if light { Color32::from_rgba_unmultiplied(250, 250, 252, 245) } else { Color32::from_rgba_unmultiplied(16, 16, 18, 245) };
        v.window_stroke = Stroke::new(1.0, fg(30));
        v.window_corner_radius = CornerRadius::same(16);
        v.window_shadow = Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(if light { 40 } else { 160 }) };
        v.popup_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if light { 30 } else { 140 }) };
        v.menu_corner_radius = CornerRadius::same(10);
        v.extreme_bg_color = fg(14);
        v.faint_bg_color = fg(6);
        v.override_text_color = Some(text());
        v.selection.bg_fill = with_alpha(accent(), 70);
        v.selection.stroke = Stroke::new(1.0, accent());
        v.hyperlink_color = accent();
        let r = CornerRadius::same(8);
        v.widgets.noninteractive.bg_fill = fg(8);
        v.widgets.noninteractive.weak_bg_fill = fg(5);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, fg(16));
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, dim());
        v.widgets.noninteractive.corner_radius = r;
        for (w, bg, st) in [
            (&mut v.widgets.inactive, 12u8, 20u8),
            (&mut v.widgets.hovered, 22, 40),
            (&mut v.widgets.active, 32, 60),
            (&mut v.widgets.open, 22, 40),
        ] {
            w.bg_fill = fg(bg);
            w.weak_bg_fill = fg(bg);
            w.bg_stroke = Stroke::new(1.0, fg(st));
            w.fg_stroke = Stroke::new(1.5, text());
            w.corner_radius = r;
            w.expansion = 0.0;
        }
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.slider_width = 120.0;
        s.spacing.scroll.floating = true;
    });
}

/// Hintergrund des Fensters: tiefes Schwarz mit sehr weichem, farbigem Licht dahinter,
/// damit die Glasflächen Tiefe bekommen (ruhig, keine Bewegung).
pub fn background(painter: &egui::Painter, rect: Rect, translucent: bool, _t: f64) {
    let a = if translucent { 200 } else { 255 };
    let light = is_light();
    let c = if light { Color32::from_rgba_unmultiplied(234, 235, 240, a) } else { Color32::from_rgba_unmultiplied(3, 3, 5, a) };
    painter.rect_filled(rect, CornerRadius::ZERO, c);
    if high_contrast() {
        return;
    }
    // Lichtflecken: Blau oben links, Violett rechts, Petrol unten (sehr gedämpft).
    let (w, h) = (rect.width(), rect.height());
    let blobs: [(f32, f32, f32, [u8; 3], u8); 4] = if light {
        [(0.15, 0.1, 0.55, [120, 160, 255], 60), (0.9, 0.3, 0.5, [190, 140, 255], 45), (0.4, 1.0, 0.6, [120, 220, 210], 40), (0.7, 0.75, 0.35, [255, 190, 150], 25)]
    } else {
        [(0.12, 0.05, 0.6, [40, 80, 200], 46), (0.92, 0.35, 0.5, [110, 50, 180], 34), (0.38, 1.05, 0.65, [10, 110, 120], 30), (0.7, 0.7, 0.35, [160, 40, 90], 14)]
    };
    for (fx, fy, fr, col, alpha) in blobs {
        let r = w.max(h) * fr;
        let center = Pos2::new(rect.left() + w * fx, rect.top() + h * fy);
        let circle = Rect::from_center_size(center, Vec2::splat(r));
        painter.add(RectShape::filled(circle, CornerRadius::same(255), Color32::from_rgba_unmultiplied(col[0], col[1], col[2], alpha)).with_blur_width(r * 0.9));
    }
}

/// Glasfläche mit Schatten, Verlauf, Rand und Lichtkante oben.
pub fn panel(painter: &egui::Painter, tex: &Textures, rect: Rect, radius: u8, tint: Color32, shadow: bool) {
    let cr = CornerRadius::same(radius);
    if shadow {
        painter.add(Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(if is_light() { 25 } else { 120 }) }.as_shape(rect, cr));
    }
    painter.rect_filled(rect, cr, tint);
    painter.add(RectShape::filled(rect, cr, Color32::WHITE).with_texture(tex.sheen.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))));
    rim(painter, rect, radius);
}

/// Feiner Rand mit hellerer Oberkante, wie Licht, das auf die Glaskante fällt.
pub fn rim(painter: &egui::Painter, rect: Rect, radius: u8) {
    let cr = CornerRadius::same(radius);
    painter.rect_stroke(rect, cr, Stroke::new(1.0, fg(18)), StrokeKind::Inside);
    if is_light() {
        return;
    }
    for (frac, a) in [(0.06f32, 46u8), (0.16, 22), (0.32, 10)] {
        let clip = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.min.y + rect.height() * frac));
        painter.with_clip_rect(clip.intersect(painter.clip_rect())).rect_stroke(rect, cr, Stroke::new(1.0, fg(a)), StrokeKind::Inside);
    }
}

/// Glas-Knopf in Pillenform. `tint` färbt die Fläche, `active` hebt hervor.
pub fn button(ui: &mut Ui, tex: &Textures, label: &str, tint: Option<Color32>, active: bool, min_w: f32) -> Response {
    let font = FontId::proportional(13.5);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, text());
    let size = Vec2::new((galley.size().x + 26.0).max(min_w), 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let hov = resp.hovered();
        let base = match (tint, active) {
            (Some(c), true) => with_alpha(c, 200),
            (Some(_), false) | (None, false) => fg(if hov { 26 } else { 12 }),
            (None, true) => fg(40),
        };
        let r = (rect.height() / 2.0) as u8;
        // Weicher Schein beim Überfahren bzw. bei farbigen, aktiven Knöpfen.
        if !reduce_motion() && (hov || (active && tint.is_some())) {
            let glow = tint.filter(|_| active).unwrap_or_else(accent);
            p.add(RectShape::filled(rect.expand(1.0), CornerRadius::same(r), with_alpha(glow, if active { 70 } else { 38 })).with_blur_width(14.0));
        }
        p.rect_filled(rect, CornerRadius::same(r), base);
        p.add(RectShape::filled(rect, CornerRadius::same(r), Color32::WHITE).with_texture(tex.sheen.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))));
        // Glanzlicht in der oberen Hälfte (wie gewölbtes Glas).
        if !is_light() {
            let hl = Rect::from_min_max(rect.min + Vec2::new(rect.height() * 0.35, 2.0), Pos2::new(rect.max.x - rect.height() * 0.35, rect.center().y));
            p.rect_filled(hl, CornerRadius::same((hl.height() / 2.0) as u8), Color32::from_white_alpha(if hov { 14 } else { 9 }));
        }
        rim(p, rect, r);
        let pos = rect.center() - galley.size() / 2.0;
        let col = if active && tint.is_some() { Color32::WHITE } else { text() };
        p.galley_with_override_text_color(pos, galley, col);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Kleiner runder Symbol-Knopf.
pub fn icon_button(ui: &mut Ui, icon: super::icons::Icon, active: bool, tint: Color32, hint: &str) -> Response {
    round_button(ui, Glyph::Icon(icon), active, tint, hint)
}

/// Kleiner runder Knopf mit kurzem Text (z. B. „FX“).
pub fn text_round_button(ui: &mut Ui, text: &str, active: bool, tint: Color32, hint: &str) -> Response {
    round_button(ui, Glyph::Text(text), active, tint, hint)
}

enum Glyph<'a> {
    Icon(super::icons::Icon),
    Text(&'a str),
}

fn round_button(ui: &mut Ui, g: Glyph, active: bool, tint: Color32, hint: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let bg = if active { with_alpha(tint, 90) } else if resp.hovered() { fg(30) } else { fg(12) };
        if (active || resp.hovered()) && !reduce_motion() {
            p.add(RectShape::filled(rect, CornerRadius::same(13), with_alpha(if active { tint } else { accent() }, if active { 60 } else { 30 })).with_blur_width(10.0));
        }
        p.rect_filled(rect, CornerRadius::same(13), bg);
        rim(p, rect, 13);
        let col = if active || resp.hovered() { Color32::WHITE } else { dim() };
        match g {
            Glyph::Icon(i) => super::icons::paint(p, Rect::from_center_size(rect.center(), Vec2::splat(15.0)), i, col),
            Glyph::Text(t) => {
                p.text(rect.center(), Align2::CENTER_CENTER, t, FontId::proportional(11.5), col);
            }
        }
    }
    resp.on_hover_text(hint).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Schalter im iOS-Stil.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(36.0, 20.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let bg = lerp_color(fg(26), accent(), t);
        if t > 0.05 && !reduce_motion() {
            p.add(RectShape::filled(rect, CornerRadius::same(10), with_alpha(accent(), (60.0 * t) as u8)).with_blur_width(10.0));
        }
        p.rect_filled(rect, CornerRadius::same(10), bg);
        rim(p, rect, 10);
        let x = lerp(rect.left() + 10.0, rect.right() - 10.0, t);
        let c = Pos2::new(x, rect.center().y);
        p.add(Shadow { offset: [0, 1], blur: 4, spread: 0, color: Color32::from_black_alpha(80) }.as_shape(Rect::from_center_size(c, Vec2::splat(15.0)), CornerRadius::same(8)));
        p.circle_filled(c, 7.5, Color32::from_rgb(245, 248, 255));
    }
    resp
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// Drehregler. Ziehen nach oben/unten ändert den Wert, Doppelklick setzt zurück.
#[allow(clippy::too_many_arguments)]
pub fn knob(
    ui: &mut Ui,
    value: &mut f32,
    min: f32,
    max: f32,
    default: f32,
    label: &str,
    fmt: impl Fn(f32) -> String,
    enabled: bool,
) -> Response {
    let size = Vec2::new(62.0, 78.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let range = max - min;
    if resp.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) { 0.2 } else { 1.0 };
        let d = -resp.drag_delta().y + resp.drag_delta().x * 0.3;
        *value = (*value + d / 160.0 * range * fine).clamp(min, max);
        resp.mark_changed();
    }
    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.0 {
            *value = (*value + scroll / 600.0 * range).clamp(min, max);
            resp.mark_changed();
        }
    }
    if resp.double_clicked() {
        *value = default;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let c = Pos2::new(rect.center().x, rect.top() + 26.0);
        let r = 20.0;
        let a0 = std::f32::consts::PI * 0.75;
        let sweep = std::f32::consts::PI * 1.5;
        let t = ((*value - min) / range).clamp(0.0, 1.0);
        let arc = |from: f32, to: f32| -> Vec<Pos2> {
            let n = 40;
            (0..=n).map(|i| {
                let a = a0 + sweep * (from + (to - from) * i as f32 / n as f32);
                Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r)
            }).collect()
        };
        p.add(Shape::line(arc(0.0, 1.0), Stroke::new(4.0, fg(22))));
        let col = if enabled { accent() } else { fg(60) };
        // Bei Reglern um null (z. B. EQ in dB) vom Mittelpunkt aus füllen.
        let zero_t = if min < 0.0 && max > 0.0 { (-min / range).clamp(0.0, 1.0) } else { 0.0 };
        let (f, to) = if t >= zero_t { (zero_t, t) } else { (t, zero_t) };
        if to - f > 0.001 {
            p.add(Shape::line(arc(f, to), Stroke::new(4.0, col)));
        }
        let inner = Rect::from_center_size(c, Vec2::splat(28.0));
        p.add(Shadow { offset: [0, 2], blur: 6, spread: 0, color: Color32::from_black_alpha(if is_light() { 30 } else { 110 }) }.as_shape(inner, CornerRadius::same(14)));
        p.rect_filled(inner, CornerRadius::same(14), if is_light() { Color32::from_rgb(250, 250, 252) } else { Color32::from_rgb(28, 28, 32) });
        rim(p, inner, 14);
        let a = a0 + sweep * t;
        let dot = Pos2::new(c.x + a.cos() * 9.0, c.y + a.sin() * 9.0);
        p.circle_filled(dot, 2.4, if enabled { text() } else { fg(110) });
        let hov = resp.hovered() || resp.dragged();
        let txt = if hov { fmt(*value) } else { label.to_string() };
        p.text(Pos2::new(rect.center().x, rect.bottom() - 18.0), Align2::CENTER_CENTER, txt, FontId::proportional(11.5), if hov { text() } else { dim() });
        if !hov {
            p.text(Pos2::new(rect.center().x, rect.bottom() - 5.0), Align2::CENTER_CENTER, fmt(*value), FontId::proportional(10.5), fg(110));
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::ResizeVertical)
}

pub fn db_to_pos(db: f32) -> f32 {
    // -60..+12 dB, oben etwas gestaucht wie bei Mischpulten.
    ((db + 60.0) / 72.0).clamp(0.0, 1.0).powf(1.6)
}
pub fn pos_to_db(p: f32) -> f32 {
    p.clamp(0.0, 1.0).powf(1.0 / 1.6) * 72.0 - 60.0
}
pub fn amp_to_pos(a: f32) -> f32 {
    db_to_pos(20.0 * a.max(1e-6).log10())
}

/// Fader mit integrierter Pegelanzeige (L oben, R unten).
pub fn fader_meter(ui: &mut Ui, tex: &Textures, volume_db: &mut f32, peak: [f32; 2], rms: [f32; 2], muted: bool) -> Response {
    let w = ui.available_width().max(120.0);
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::click_and_drag());
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            let mut db = pos_to_db(t);
            if (db).abs() < 0.8 {
                db = 0.0; // bei 0 dB einrasten
            }
            *volume_db = db;
            resp.mark_changed();
        }
    }
    if resp.double_clicked() {
        *volume_db = 0.0;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(8), fg(10));
        let inner = rect.shrink2(Vec2::new(4.0, 5.0));
        let bar_h = (inner.height() - 3.0) / 2.0;
        for ch in 0..2 {
            let y = inner.top() + ch as f32 * (bar_h + 3.0);
            let lane = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), bar_h));
            p.rect_filled(lane, CornerRadius::same(3), fg(10));
            let alpha = if muted { 60 } else { 255 };
            let rx = inner.left() + inner.width() * amp_to_pos(rms[ch]);
            let rr = Rect::from_min_max(lane.min, Pos2::new(rx, lane.max.y));
            if rr.width() > 0.5 {
                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(rr.width() / lane.width(), 1.0));
                p.add(RectShape::filled(rr, CornerRadius::same(3), Color32::from_white_alpha(alpha)).with_texture(tex.meter.id(), uv));
            }
            let px = inner.left() + inner.width() * amp_to_pos(peak[ch]);
            if px > inner.left() + 1.0 {
                let pr = Rect::from_min_max(Pos2::new(px - 2.0, lane.top()), Pos2::new(px, lane.bottom()));
                p.rect_filled(pr, CornerRadius::ZERO, if peak[ch] > 0.97 { REC } else { fg(160) });
            }
        }
        // Skala
        for db in [-48.0, -36.0, -24.0, -12.0, -6.0, 0.0, 6.0] {
            let x = inner.left() + inner.width() * db_to_pos(db);
            p.line_segment([Pos2::new(x, rect.bottom() - 3.0), Pos2::new(x, rect.bottom() - 1.0)], Stroke::new(1.0, fg(60)));
        }
        rim(p, rect, 8);
        // Griff
        let hx = rect.left() + rect.width() * db_to_pos(*volume_db);
        let handle = Rect::from_center_size(Pos2::new(hx, rect.center().y), Vec2::new(10.0, rect.height() + 6.0));
        p.add(Shadow { offset: [0, 2], blur: 6, spread: 0, color: Color32::from_black_alpha(140) }.as_shape(handle, CornerRadius::same(5)));
        p.rect_filled(handle, CornerRadius::same(5), Color32::from_rgb(245, 245, 248));
        p.rect_stroke(handle, CornerRadius::same(5), Stroke::new(1.0, Color32::from_black_alpha(40)), StrokeKind::Inside);
        p.line_segment([Pos2::new(hx, handle.top() + 6.0), Pos2::new(hx, handle.bottom() - 6.0)], Stroke::new(1.0, Color32::from_rgb(120, 130, 160)));
    }
    resp.on_hover_text(format!("{:+.1} dB · Doppelklick: 0 dB", volume_db))
}

/// Senkrechter Fader mit Pegel (L und R), wie im OBS-Mixer. Pegel steigen nach oben.
pub fn fader_meter_v(ui: &mut Ui, volume_db: &mut f32, peak: [f32; 2], rms: [f32; 2], muted: bool, height: f32) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(64.0, height), Sense::click_and_drag());
    let meter = Rect::from_min_max(Pos2::new(rect.left() + 24.0, rect.top() + 6.0), Pos2::new(rect.right() - 6.0, rect.bottom() - 6.0));
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((meter.bottom() - pos.y) / meter.height()).clamp(0.0, 1.0);
            let mut db = pos_to_db(t);
            if db.abs() < 0.8 {
                db = 0.0;
            }
            *volume_db = db;
            resp.mark_changed();
        }
    }
    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.0 {
            *volume_db = (*volume_db + scroll / 40.0).clamp(-60.0, 12.0);
            resp.mark_changed();
        }
    }
    if resp.double_clicked() {
        *volume_db = 0.0;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(meter.expand(3.0), CornerRadius::same(6), fg(10));
        let lane_w = (meter.width() - 4.0) / 2.0;
        for ch in 0..2 {
            let x = meter.left() + ch as f32 * (lane_w + 4.0);
            let lane = Rect::from_min_size(Pos2::new(x, meter.top()), Vec2::new(lane_w, meter.height()));
            p.rect_filled(lane, CornerRadius::same(2), fg(8));
            // Pegel als Segmente von unten nach oben: grün, gelb, rot.
            let level = amp_to_pos(rms[ch]);
            let seg = 3.0;
            let mut y = lane.bottom();
            while y > lane.top() {
                let t = (lane.bottom() - y) / lane.height();
                if t > level {
                    break;
                }
                let c = if t > db_to_pos(-3.0) {
                    REC
                } else if t > db_to_pos(-12.0) {
                    WARN
                } else {
                    OK
                };
                let c = if muted { with_alpha(c, 70) } else { c };
                p.rect_filled(Rect::from_min_max(Pos2::new(lane.left(), (y - seg + 1.0).max(lane.top())), Pos2::new(lane.right(), y)), CornerRadius::ZERO, c);
                y -= seg;
            }
            let py = lane.bottom() - lane.height() * amp_to_pos(peak[ch]);
            if py < lane.bottom() - 1.0 {
                p.line_segment([Pos2::new(lane.left(), py), Pos2::new(lane.right(), py)], Stroke::new(2.0, if peak[ch] > 0.97 { REC } else { fg(200) }));
            }
        }
        // Skala links
        for db in [6.0, 0.0, -6.0, -12.0, -24.0, -36.0, -48.0] {
            let y = meter.bottom() - meter.height() * db_to_pos(db);
            p.line_segment([Pos2::new(meter.left() - 5.0, y), Pos2::new(meter.left() - 2.0, y)], Stroke::new(1.0, fg(70)));
            p.text(Pos2::new(meter.left() - 7.0, y), Align2::RIGHT_CENTER, format!("{db:.0}"), FontId::proportional(9.0), dim());
        }
        // Griff
        let hy = meter.bottom() - meter.height() * db_to_pos(*volume_db);
        let handle = Rect::from_center_size(Pos2::new(meter.center().x, hy), Vec2::new(meter.width() + 12.0, 10.0));
        p.add(Shadow { offset: [0, 2], blur: 6, spread: 0, color: Color32::from_black_alpha(140) }.as_shape(handle, CornerRadius::same(4)));
        p.rect_filled(handle, CornerRadius::same(4), Color32::from_rgb(245, 245, 248));
        p.rect_stroke(handle, CornerRadius::same(4), Stroke::new(1.0, Color32::from_black_alpha(50)), StrokeKind::Inside);
        p.line_segment([Pos2::new(handle.left() + 4.0, hy), Pos2::new(handle.right() - 4.0, hy)], Stroke::new(1.0, Color32::from_rgb(120, 125, 140)));
    }
    resp.on_hover_text(format!("{:+.1} dB · ziehen oder Mausrad · Doppelklick: 0 dB", volume_db))
}

/// Überschrift einer Karte mit optionalem Schalter rechts.
pub fn card_header(ui: &mut Ui, title: &str, enabled: Option<&mut bool>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title).strong().size(13.5));
        if let Some(e) = enabled {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if toggle(ui, e).changed() {
                    changed = true;
                }
            });
        }
    });
    changed
}

/// Karte: Glasfläche, auf der Inhalte liegen.
pub fn card<R>(ui: &mut Ui, tex: &Textures, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let where_ = ui.painter().add(Shape::Noop);
    let inner = egui::Frame::new().inner_margin(12.0).show(ui, |ui| {
        ui.set_width(width - 24.0);
        ui.vertical(|ui| add(ui)).inner
    });
    let rect = inner.response.rect;
    let mut shapes = Vec::new();
    shapes.push(Shape::from(RectShape::filled(rect, CornerRadius::same(14), fg(7))));
    shapes.push(Shape::from(
        RectShape::filled(rect, CornerRadius::same(14), Color32::from_white_alpha(if is_light() { 0 } else { 70 }))
            .with_texture(tex.sheen.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))),
    ));
    ui.painter().set(where_, Shape::Vec(shapes));
    rim(ui.painter(), rect, 14);
    inner.inner
}

pub fn section_label(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text.to_uppercase()).size(10.5).color(dim()).strong());
}
