//! Projektoren: eigene Fenster, die nur ein Bild zeigen (Programm, Vorschau oder eine Quelle),
//! z. B. für einen zweiten Bildschirm oder einen Beamer. Doppelklick oder F11 für Vollbild, Esc schließt.

use super::{Projector, UiState};
use crate::shared::{Preview, Shared};
use egui::{Color32, Pos2, Rect};
use std::sync::Arc;

pub fn show_all(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let list = st.projectors.clone();
    let mut close = vec![];
    for (i, pj) in list.iter().enumerate() {
        let title = match pj {
            Projector::Program => "mlgrt-Broadcast – Programm".to_string(),
            Projector::Preview => "mlgrt-Broadcast – Vorschau".to_string(),
            Projector::Source(id) => {
                let name = s.project.read().scenes.iter().flat_map(|sc| sc.items.iter()).find(|it| it.id == *id).map(|it| it.name.clone()).unwrap_or_default();
                format!("mlgrt-Broadcast – Quelle „{name}“")
            }
            Projector::Multiview => "mlgrt-Broadcast – Multiview".to_string(),
        };
        let vid = egui::ViewportId::from_hash_of(("projector", i, format!("{pj:?}")));
        let mut want_close = false;
        ctx.show_viewport_immediate(vid, egui::ViewportBuilder::default().with_title(&title).with_inner_size([960.0, 560.0]), |ui, _| {
            let rect = ui.max_rect();
            ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
            if matches!(pj, Projector::Multiview) {
                multiview(ui, rect, s, st, i);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(66));
            }
            let pv: Option<Preview> = match pj {
                Projector::Multiview => None,
                Projector::Program => {
                    // Projektor bekommt immer volle Auflösung.
                    let p = s.preview.lock();
                    Some(Preview { w: p.w, h: p.h, data: p.data.clone(), seq: p.seq })
                }
                Projector::Preview => {
                    let p = s.studio_preview.lock();
                    Some(Preview { w: p.w, h: p.h, data: p.data.clone(), seq: p.seq })
                }
                Projector::Source(id) => s.slots.lock().get(id).cloned().and_then(|slot| {
                    slot.frame.lock().as_ref().map(|f| Preview { w: f.w, h: f.h, data: f.data.clone(), seq: f.seq })
                }),
            };
            let key = u64::MAX - 100 - i as u64;
            if let Some(pv) = pv {
                if let Some(t) = super::on_air::texture(ui.ctx(), &mut st.tex_cache, key, &pv) {
                    let aspect = pv.w as f32 / pv.h.max(1) as f32;
                    let w = rect.width().min(rect.height() * aspect);
                    let r = Rect::from_center_size(rect.center(), egui::vec2(w, w / aspect));
                    ui.painter().image(t, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
            } else if !matches!(pj, Projector::Multiview) {
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Kein Bild (Quelle läuft nicht in der aktiven Szene)", egui::FontId::proportional(16.0), Color32::GRAY);
            }
            let resp = ui.interact(rect, ui.id().with("proj"), egui::Sense::click());
            let fs = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
            if resp.double_clicked() || ui.input(|i| i.key_pressed(egui::Key::F11)) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) && fs {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) || ui.input(|i| i.viewport().close_requested()) {
                want_close = true;
            }
            resp.context_menu(|ui| {
                if ui.button(if fs { "Vollbild beenden" } else { "Vollbild" }).clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
                    ui.close();
                }
                if ui.button("Projektor schließen").clicked() {
                    want_close = true;
                    ui.close();
                }
            });
        });
        if want_close {
            close.push(i);
        }
    }
    for i in close.into_iter().rev() {
        st.projectors.remove(i);
        st.tex_cache.remove(&(u64::MAX - 100 - i as u64));
    }
    let mv = st.projectors.iter().any(|p| matches!(p, Projector::Multiview));
    s.multiview.store(mv, std::sync::atomic::Ordering::Relaxed);
    if st.projectors.iter().any(|p| matches!(p, Projector::Program | Projector::Multiview)) {
        // Programmprojektor braucht die volle Auflösung.
        st.want_preview_w = u32::MAX;
    }
}

/// Multiview wie in OBS: oben Vorschau und Programm, darunter alle Szenen.
fn multiview(ui: &mut egui::Ui, rect: Rect, s: &Arc<Shared>, st: &mut UiState, idx: usize) {
    use egui::{Align2, FontId, Sense, Stroke, StrokeKind, Vec2};
    let (scenes, active, studio): (Vec<(u64, String)>, usize, Option<u64>) = {
        let p = s.project.read();
        (p.scenes.iter().map(|sc| (sc.id, sc.name.clone())).collect(), p.active, *s.studio_scene.lock())
    };
    let live_id = scenes.get(active).map(|x| x.0);
    let gap = 6.0;
    let top_h = (rect.height() * 0.5).min(rect.width() / 2.0 * 9.0 / 16.0 + 26.0);
    let top = Rect::from_min_size(rect.min, Vec2::new(rect.width(), top_h));
    let half = (top.width() - gap) / 2.0;
    let boxes = [
        (Rect::from_min_size(top.min, Vec2::new(half, top_h)), "Vorschau", Color32::from_rgb(52, 199, 120), true),
        (Rect::from_min_size(top.min + Vec2::new(half + gap, 0.0), Vec2::new(half, top_h)), "Programm", Color32::from_rgb(230, 50, 60), false),
    ];
    let base = u64::MAX - 10_000 - idx as u64 * 1000;
    for (bi, (r, label, col, is_prev)) in boxes.iter().enumerate() {
        let pv = if *is_prev { s.studio_preview.lock().clone_view() } else { s.preview.lock().clone_view() };
        let img = fit(r.shrink(3.0), 16.0 / 9.0);
        ui.painter().rect_filled(img, 0.0, Color32::from_gray(12));
        if *is_prev && studio.is_none() {
            ui.painter().text(img.center(), Align2::CENTER_CENTER, "Studio-Modus aus (Szene unten anklicken)", FontId::proportional(13.0), Color32::GRAY);
        } else if let Some(t) = super::on_air::texture(ui.ctx(), &mut st.tex_cache, base + bi as u64, &pv) {
            ui.painter().image(t, img, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        ui.painter().rect_stroke(img, 0.0, Stroke::new(3.0, *col), StrokeKind::Outside);
        tag(ui, img, label, *col);
    }
    // Szenen darunter.
    let grid = Rect::from_min_max(Pos2::new(rect.left(), top.bottom() + gap), rect.max);
    let n = scenes.len().max(1);
    let cols = if n <= 4 { 4 } else if n <= 8 { 4 } else if n <= 18 { 6 } else { 8 };
    let rows = n.div_ceil(cols).max(2);
    let cw = (grid.width() - gap * (cols as f32 - 1.0)) / cols as f32;
    let ch = ((grid.height() - gap * (rows as f32 - 1.0)) / rows as f32).min(cw * 9.0 / 16.0 + 4.0);
    for (k, (id, name)) in scenes.iter().enumerate() {
        let (c, r) = (k % cols, k / cols);
        let cell = Rect::from_min_size(grid.min + Vec2::new(c as f32 * (cw + gap), r as f32 * (ch + gap)), Vec2::new(cw, ch));
        let img = fit(cell, 16.0 / 9.0);
        ui.painter().rect_filled(img, 0.0, Color32::from_gray(14));
        let thumb = s.thumbs.lock().get(id).map(|p| p.clone_view());
        if let Some(pv) = thumb {
            if let Some(t) = super::on_air::texture(ui.ctx(), &mut st.tex_cache, base + 10 + k as u64, &pv) {
                ui.painter().image(t, img, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
        }
        let (stroke, col) = if Some(*id) == live_id {
            (Stroke::new(3.0, Color32::from_rgb(230, 50, 60)), Color32::from_rgb(230, 50, 60))
        } else if Some(*id) == studio {
            (Stroke::new(3.0, Color32::from_rgb(52, 199, 120)), Color32::from_rgb(52, 199, 120))
        } else {
            (Stroke::new(1.0, Color32::from_gray(70)), Color32::from_gray(40))
        };
        ui.painter().rect_stroke(img, 0.0, stroke, StrokeKind::Inside);
        tag(ui, img, &format!("{}  {name}", k + 1), col);
        let resp = ui.interact(img, ui.id().with(("mv", idx, id)), Sense::click());
        if resp.double_clicked() {
            super::on_air::cut_to(s, k);
        } else if resp.clicked() {
            if s.studio_scene.lock().is_some() {
                super::on_air::set_preview(s, k);
            } else {
                super::on_air::cut_to(s, k);
            }
        }
        resp.on_hover_text("Klick: in die Vorschau (bzw. live ohne Studio-Modus) · Doppelklick: sofort live");
    }
}

fn fit(r: Rect, aspect: f32) -> Rect {
    let w = r.width().min(r.height() * aspect);
    Rect::from_center_size(r.center(), egui::vec2(w, w / aspect))
}

fn tag(ui: &egui::Ui, img: Rect, text: &str, col: Color32) {
    let g = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(13.0), Color32::WHITE);
    let r = Rect::from_min_size(Pos2::new(img.left() + 6.0, img.bottom() - g.size().y - 10.0), g.size() + egui::vec2(12.0, 6.0));
    ui.painter().rect_filled(r, 4.0, if col == Color32::from_gray(40) { Color32::from_black_alpha(170) } else { col });
    ui.painter().galley(r.min + egui::vec2(6.0, 3.0), g, Color32::WHITE);
}
