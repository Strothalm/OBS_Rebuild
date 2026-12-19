//! „Transformieren bearbeiten“ (Strg+E) wie in OBS: Position, Größe, Drehung, Spiegeln,
//! Zuschnitt und Ausrichtung auf der Leinwand mit exakten Zahlen.

use super::dialogs::glass_window;
use super::glass;
use super::UiState;
use crate::shared::Shared;
use egui::RichText;
use std::sync::Arc;

pub fn show(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(id) = st.transform_for else { return };
    let (item, cw, ch) = {
        let p = s.project.read();
        let it = p.scenes.iter().flat_map(|sc| sc.items.iter()).find(|i| i.id == id).cloned();
        (it, p.settings.width as f32, p.settings.height as f32)
    };
    let Some(mut it) = item else {
        st.transform_for = None;
        return;
    };
    let before = serde_json::to_string(&it).unwrap_or_default();
    let mut open = true;
    let mut close = false;
    glass_window(&format!("Transformieren: {}", it.name)).open(&mut open).show(ctx, |ui| {
        ui.set_width(440.0);
        egui::Grid::new("xform-edit").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            ui.label("Position");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut it.x).speed(1.0).prefix("X ").suffix(" px"));
                ui.add(egui::DragValue::new(&mut it.y).speed(1.0).prefix("Y ").suffix(" px"));
            });
            ui.end_row();
            ui.label("Größe");
            ui.horizontal(|ui| {
                let (ow, oh) = (it.w, it.h);
                let rw = ui.add(egui::DragValue::new(&mut it.w).speed(1.0).range(1.0..=16384.0).prefix("B ").suffix(" px"));
                let rh = ui.add(egui::DragValue::new(&mut it.h).speed(1.0).range(1.0..=16384.0).prefix("H ").suffix(" px"));
                // Seitenverhältnis halten (wie in OBS mit gedrückter Umschalt-Taste nicht).
                if st.keep_aspect {
                    if rw.changed() && ow > 0.0 {
                        it.h = (it.w * oh / ow).round();
                    } else if rh.changed() && oh > 0.0 {
                        it.w = (it.h * ow / oh).round();
                    }
                }
                ui.checkbox(&mut st.keep_aspect, "Verhältnis");
            });
            ui.end_row();
            ui.label("Drehung");
            ui.horizontal(|ui| {
                for r in [0u16, 90, 180, 270] {
                    if ui.selectable_label(it.rotation == r, format!("{r}°")).clicked() && it.rotation != r {
                        if (it.rotation % 180 == 90) != (r % 180 == 90) {
                            let (cx, cy) = (it.x + it.w / 2.0, it.y + it.h / 2.0);
                            std::mem::swap(&mut it.w, &mut it.h);
                            it.x = (cx - it.w / 2.0).round();
                            it.y = (cy - it.h / 2.0).round();
                        }
                        it.rotation = r;
                    }
                }
            });
            ui.end_row();
            ui.label("Feindrehung");
            ui.horizontal(|ui| {
                ui.add(egui::Slider::new(&mut it.angle, -180.0..=180.0).step_by(0.1).suffix("°"));
                if ui.small_button("0°").clicked() {
                    it.angle = 0.0;
                }
            });
            ui.end_row();
            ui.label("Spiegeln");
            ui.horizontal(|ui| {
                ui.checkbox(&mut it.flip_h, "waagerecht");
                ui.checkbox(&mut it.flip_v, "senkrecht");
            });
            ui.end_row();
            ui.label("Zuschneiden");
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut it.crop.left).range(0.0..=8000.0).prefix("L "));
                    ui.add(egui::DragValue::new(&mut it.crop.right).range(0.0..=8000.0).prefix("R "));
                    ui.add(egui::DragValue::new(&mut it.crop.top).range(0.0..=8000.0).prefix("O "));
                    ui.add(egui::DragValue::new(&mut it.crop.bottom).range(0.0..=8000.0).prefix("U "));
                });
                ui.label(RichText::new("In Pixeln der Quelle. Tipp: In der Vorschau mit gedrückter Alt-Taste an den Ecken ziehen.").size(10.5).color(glass::dim()));
            });
            ui.end_row();
            ui.label("Ausrichten");
            // 3×3-Raster: an Ecke, Kante oder Mitte der Leinwand setzen.
            egui::Grid::new("xform-align").spacing([4.0, 4.0]).show(ui, |ui| {
                for row in 0..3 {
                    for col in 0..3 {
                        let label = ["↖", "↑", "↗", "←", "•", "→", "↙", "↓", "↘"][row * 3 + col];
                        if ui.add_sized([30.0, 24.0], egui::Button::new(label)).clicked() {
                            it.x = match col {
                                0 => 0.0,
                                1 => ((cw - it.w) / 2.0).round(),
                                _ => cw - it.w,
                            };
                            it.y = match row {
                                0 => 0.0,
                                1 => ((ch - it.h) / 2.0).round(),
                                _ => ch - it.h,
                            };
                        }
                    }
                    ui.end_row();
                }
            });
            ui.end_row();
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Einpassen").clicked() {
                super::menus::fit(&mut it, cw, ch);
            }
            if ui.button("Strecken").clicked() {
                it.x = 0.0;
                it.y = 0.0;
                it.w = cw;
                it.h = ch;
            }
            if ui.button("Zurücksetzen").clicked() {
                it.rotation = 0;
                it.angle = 0.0;
                it.flip_h = false;
                it.flip_v = false;
                it.crop = Default::default();
                it.fit_pending = true;
                it.x = 0.0;
                it.y = 0.0;
                it.w = cw;
                it.h = ch;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if glass::button(ui, &st.tex, "Schließen", Some(glass::accent()), true, 100.0).clicked() {
                    close = true;
                }
            });
        });
    });
    if serde_json::to_string(&it).unwrap_or_default() != before {
        if let Some(t) = s.project.write().find_item_mut(id) {
            *t = it;
        }
        s.touch();
    }
    if !open || close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        st.transform_for = None;
    }
}
