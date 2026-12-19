//! Eigenschaften-Fenster wie in OBS: oben die Live-Vorschau der Quelle, darunter alle
//! Einstellungen. Änderungen wirken sofort; „Abbrechen“ stellt den alten Stand wieder her.

use super::dialogs::glass_window;
use super::glass;
use super::UiState;
use crate::model::Item;
use crate::shared::Shared;
use egui::RichText;
use std::sync::Arc;

pub struct PropsWin {
    pub id: u64,
    original: Item,
    pub is_new: bool,
}

/// Fenster für eine Quelle öffnen.
pub fn open(s: &Arc<Shared>, st: &mut UiState, id: u64, is_new: bool) {
    let it = s.project.read().scenes.iter().flat_map(|sc| sc.items.iter()).find(|i| i.id == id).cloned();
    if let Some(original) = it {
        st.props = Some(PropsWin { id, original, is_new });
        st.selected_item = Some(id);
    }
}

pub fn show(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(pw) = st.props.as_ref() else { return };
    let id = pw.id;
    let Some(mut it) = s.project.read().scenes.iter().flat_map(|sc| sc.items.iter()).find(|i| i.id == id).cloned() else {
        st.props = None;
        return;
    };
    let before = serde_json::to_string(&it).unwrap_or_default();
    let screen = ctx.content_rect();
    let size = egui::vec2((screen.width() - 80.0).clamp(560.0, 1100.0), (screen.height() - 90.0).clamp(420.0, 860.0));
    let mut decision: Option<bool> = None;
    let mut reset = false;
    let mut open = true;
    glass_window(&format!("Eigenschaften von „{}“", it.name)).open(&mut open).fixed_size(size).show(ctx, |ui| {
        // --- Vorschau
        let pv_h = (size.y * 0.38).clamp(140.0, 360.0);
        let (pv_rect, _) = ui.allocate_exact_size(egui::vec2(size.x, pv_h), egui::Sense::hover());
        ui.painter().rect_filled(pv_rect, egui::CornerRadius::same(12), egui::Color32::from_rgb(10, 10, 14));
        glass::rim(ui.painter(), pv_rect, 12);
        if it.kind.audio_only() {
            let level = s.project.read().tracks.iter().find(|t| t.source_uid == it.kind.uid()).and_then(|t| s.audio.lock().meters.get(&t.id).copied());
            let peak = level.map(|m| m.peak[0].max(m.peak[1])).unwrap_or(0.0);
            let w = (pv_rect.width() - 120.0) * peak.clamp(0.0, 1.0).sqrt();
            let bar = egui::Rect::from_min_size(pv_rect.left_center() + egui::vec2(60.0, -8.0), egui::vec2(w.max(2.0), 16.0));
            ui.painter().rect_filled(bar, egui::CornerRadius::same(8), glass::OK);
            ui.painter().text(pv_rect.center() - egui::vec2(0.0, 30.0), egui::Align2::CENTER_CENTER, "Audioquelle – Pegel", egui::FontId::proportional(14.0), glass::dim());
        } else {
            let frame = s.slots.lock().get(&id).and_then(|sl| sl.frame.lock().as_ref().map(|f| crate::shared::Preview { w: f.w, h: f.h, data: f.data.clone(), seq: f.seq }));
            match frame.filter(|f| f.w > 4).and_then(|pv| super::on_air::texture(ui.ctx(), &mut st.tex_cache, u64::MAX - 60_000, &pv).map(|t| (t, pv.w as f32 / pv.h.max(1) as f32))) {
                Some((t, aspect)) => {
                    let inner = pv_rect.shrink(8.0);
                    let w = inner.width().min(inner.height() * aspect);
                    let r = egui::Rect::from_center_size(inner.center(), egui::vec2(w, w / aspect));
                    // Schachbrett hinter durchsichtigen Quellen (Text, Bilder mit Alpha).
                    checker(ui.painter(), r);
                    ui.painter().image(t, r, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                }
                None => {
                    let st_ = s.slot_status(id);
                    ui.painter().text(pv_rect.center(), egui::Align2::CENTER_CENTER, if st_.is_empty() { "Noch kein Bild …".to_string() } else { st_ }, egui::FontId::proportional(14.0), glass::dim());
                }
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(80));
        ui.add_space(8.0);
        // --- Einstellungen
        egui::ScrollArea::vertical().max_height(size.y - pv_h - 70.0).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(size.x - 18.0);
            egui::Grid::new("pw-head").num_columns(2).spacing([12.0, 7.0]).show(ui, |ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut it.name).desired_width(320.0));
                ui.end_row();
                ui.label("Sichtbar");
                glass::toggle(ui, &mut it.visible);
                ui.end_row();
            });
            ui.add_space(4.0);
            glass::section_label(ui, it.kind.type_name());
            if super::source_props::kind_properties(ui, s, st, &mut it.kind) {
                it.fit_pending = true;
            }
            if !it.kind.audio_only() {
                ui.add_space(6.0);
                glass::section_label(ui, "Darstellung");
                egui::Grid::new("pw-look").num_columns(2).spacing([12.0, 7.0]).show(ui, |ui| {
                    ui.label("Deckkraft");
                    let mut pct = it.opacity * 100.0;
                    if ui.add(egui::Slider::new(&mut pct, 0.0..=100.0).suffix(" %")).changed() {
                        it.opacity = pct / 100.0;
                    }
                    ui.end_row();
                    ui.label("Einblenden / Ausblenden");
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut it.show_fade_ms).range(0..=5000).speed(10).suffix(" ms"));
                        ui.add(egui::DragValue::new(&mut it.hide_fade_ms).range(0..=5000).speed(10).suffix(" ms"));
                    });
                    ui.end_row();
                    ui.label("Feindrehung");
                    ui.add(egui::Slider::new(&mut it.angle, -180.0..=180.0).step_by(0.5).suffix("°"));
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    if ui.button("Filter …").clicked() {
                        st.filters_for = Some(id);
                    }
                    if ui.button("Transformieren …").clicked() {
                        st.transform_for = Some(id);
                    }
                });
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Zurücksetzen").on_hover_text("Einstellungen dieser Quelle auf Standard").clicked() {
                reset = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if glass::button(ui, &st.tex, "Abbrechen", None, false, 100.0).clicked() {
                    decision = Some(false);
                }
                if glass::button(ui, &st.tex, "OK", Some(glass::accent()), true, 90.0).clicked() {
                    decision = Some(true);
                }
            });
        });
    });
    if reset {
        it.kind = default_like(&it.kind);
        it.fit_pending = true;
    }
    if serde_json::to_string(&it).unwrap_or_default() != before {
        if let Some(t) = s.project.write().find_item_mut(id) {
            *t = it;
        }
        s.touch();
    }
    if !open {
        decision = Some(false);
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && st.add_dialog.is_none() {
        decision = Some(false);
    }
    if let Some(ok) = decision {
        if !ok {
            if let Some(pw) = st.props.as_ref() {
                let orig = pw.original.clone();
                if let Some(t) = s.project.write().find_item_mut(id) {
                    *t = orig;
                }
                s.touch();
            }
        }
        st.props = None;
    }
}

/// Standardwerte derselben Art, Kennung (und Gerät/Datei, wo sinnvoll) bleiben.
fn default_like(k: &crate::model::SourceKind) -> crate::model::SourceKind {
    use crate::model::*;
    match k {
        SourceKind::Text { text, .. } => SourceKind::Text { text: text.clone(), size: 72.0, color: [255, 255, 255, 255], shadow: true, ext: TextExt::default() },
        SourceKind::Media(m) => SourceKind::Media(MediaCfg { uid: m.uid, files: m.files.clone(), ..Default::default() }),
        SourceKind::Slideshow(c) => SourceKind::Slideshow(SlideCfg { uid: c.uid, files: c.files.clone(), ..Default::default() }),
        SourceKind::Clock(c) => SourceKind::Clock(ClockCfg { uid: c.uid, ..Default::default() }),
        SourceKind::Browser(b) => SourceKind::Browser(BrowserCfg { uid: b.uid, url: b.url.clone(), ..Default::default() }),
        SourceKind::Game(_) => SourceKind::Game(GameCfg::default()),
        SourceKind::Webcam { index, name, .. } => SourceKind::Webcam { index: *index, name: name.clone(), res: None, fps: 0 },
        SourceKind::Window { title, process, .. } => SourceKind::Window { title: title.clone(), process: process.clone(), cursor: true, client_area: true },
        SourceKind::Monitor { index, .. } => SourceKind::Monitor { index: *index, cursor: true },
        other => other.clone(),
    }
}

fn checker(p: &egui::Painter, r: egui::Rect) {
    let n = 12.0;
    let mut y = r.top();
    let mut row = 0;
    while y < r.bottom() {
        let mut x = r.left();
        let mut col = row;
        while x < r.right() {
            let c = if col % 2 == 0 { egui::Color32::from_gray(38) } else { egui::Color32::from_gray(26) };
            p.rect_filled(egui::Rect::from_min_max(egui::pos2(x, y), egui::pos2((x + n).min(r.right()), (y + n).min(r.bottom()))), 0.0, c);
            x += n;
            col += 1;
        }
        y += n;
        row += 1;
    }
}

#[allow(dead_code)]
fn hint(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).size(10.5).color(glass::dim()));
}
