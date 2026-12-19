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
        };
        let vid = egui::ViewportId::from_hash_of(("projector", i, format!("{pj:?}")));
        let mut want_close = false;
        ctx.show_viewport_immediate(vid, egui::ViewportBuilder::default().with_title(&title).with_inner_size([960.0, 560.0]), |ui, _| {
            let rect = ui.max_rect();
            ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
            let pv: Option<Preview> = match pj {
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
            } else {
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
    if st.projectors.iter().any(|p| matches!(p, Projector::Program)) {
        // Programmprojektor braucht die volle Auflösung.
        st.want_preview_w = u32::MAX;
    }
}
