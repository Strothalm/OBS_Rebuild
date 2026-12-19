//! Filter-Fenster für eine Quelle: Liste links, Einstellungen rechts, wie in OBS.

use super::glass;
use super::icons::{self, Icon};
use super::UiState;
use crate::model::{FilterKind, VideoFilter};
use crate::shared::Shared;
use egui::RichText;
use std::sync::Arc;

pub fn show(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(id) = st.filters_for else { return };
    let item = s.project.read().scenes.iter().flat_map(|sc| sc.items.iter()).find(|i| i.id == id).cloned();
    let Some(item) = item else {
        st.filters_for = None;
        return;
    };
    let mut filters = item.filters.clone();
    let before = filters.clone();
    let mut open = true;
    egui::Window::new(RichText::new(format!("Filter für „{}“", item.name)).strong())
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size([720.0, 460.0])
        .frame(
            egui::Frame::window(&egui::Style::default())
                .fill(if glass::is_light() { egui::Color32::from_rgb(248, 248, 250) } else { egui::Color32::from_rgb(16, 16, 18) })
                .stroke(egui::Stroke::new(1.0, glass::fg(28)))
                .corner_radius(16)
                .inner_margin(14),
        )
        .show(ctx, |ui| {
            if !super::menus::has_picture(&item.kind) {
                ui.label(RichText::new("Farbflächen haben keine Filter. Ändere die Farbe in den Eigenschaften.").color(glass::dim()));
                return;
            }
            ui.horizontal_top(|ui| {
                // --- Liste
                ui.vertical(|ui| {
                    ui.set_width(230.0);
                    glass::section_label(ui, "Effektfilter");
                    egui::Frame::new().fill(glass::fg(6)).corner_radius(10).inner_margin(6.0).show(ui, |ui| {
                        ui.set_min_height(300.0);
                        ui.set_width(218.0);
                        if filters.is_empty() {
                            ui.label(RichText::new("Noch keine Filter. Mit + hinzufügen.").color(glass::dim()));
                        }
                        let mut remove = None;
                        for (i, f) in filters.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut f.enabled, "").on_hover_text("Ein/Aus");
                                let sel = st.filter_sel == Some(f.id);
                                if ui.selectable_label(sel, &f.name).clicked() {
                                    st.filter_sel = Some(f.id);
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if glass::icon_button(ui, Icon::Close, false, glass::REC, "Filter entfernen").clicked() {
                                        remove = Some(i);
                                    }
                                });
                            });
                        }
                        if let Some(i) = remove {
                            filters.remove(i);
                        }
                    });
                    ui.horizontal(|ui| {
                        let add = glass::icon_button(ui, Icon::Plus, false, glass::accent(), "Filter hinzufügen");
                        egui::Popup::menu(&add).show(|ui| {
                            for k in FilterKind::presets() {
                                if ui.button(k.label()).clicked() {
                                    let fid = s.project.write().new_id();
                                    filters.push(VideoFilter { id: fid, name: k.label().into(), enabled: true, kind: k });
                                    st.filter_sel = Some(fid);
                                    ui.close();
                                }
                            }
                        });
                        let sel = st.filter_sel.and_then(|fid| filters.iter().position(|f| f.id == fid));
                        if glass::icon_button(ui, Icon::Up, false, glass::accent(), "Nach oben").clicked() {
                            if let Some(i) = sel.filter(|i| *i > 0) {
                                filters.swap(i, i - 1);
                            }
                        }
                        if glass::icon_button(ui, Icon::Down, false, glass::accent(), "Nach unten").clicked() {
                            if let Some(i) = sel.filter(|i| i + 1 < filters.len()) {
                                filters.swap(i, i + 1);
                            }
                        }
                    });
                    ui.label(RichText::new("Filter werden von oben nach unten angewendet.").size(11.0).color(glass::dim()));
                });
                ui.separator();
                // --- Einstellungen
                ui.vertical(|ui| {
                    let Some(f) = st.filter_sel.and_then(|fid| filters.iter_mut().find(|f| f.id == fid)) else {
                        ui.label(RichText::new("Wähle links einen Filter aus.").color(glass::dim()));
                        return;
                    };
                    ui.horizontal(|ui| {
                        icons::show(ui, Icon::Filter, 18.0, glass::accent());
                        ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(260.0));
                    });
                    ui.add_space(8.0);
                    egui::Grid::new("filter-params").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| match &mut f.kind {
                        FilterKind::ColorCorrection { brightness, contrast, gamma, saturation, hue } => {
                            ui.label("Helligkeit");
                            ui.add(egui::Slider::new(brightness, -1.0..=1.0).step_by(0.01));
                            ui.end_row();
                            ui.label("Kontrast");
                            ui.add(egui::Slider::new(contrast, -1.0..=1.0).step_by(0.01));
                            ui.end_row();
                            ui.label("Gamma");
                            ui.add(egui::Slider::new(gamma, -1.0..=1.0).step_by(0.01));
                            ui.end_row();
                            ui.label("Sättigung");
                            ui.add(egui::Slider::new(saturation, 0.0..=3.0).step_by(0.01));
                            ui.end_row();
                            ui.label("Farbton");
                            ui.add(egui::Slider::new(hue, -180.0..=180.0).suffix("°"));
                            ui.end_row();
                        }
                        FilterKind::ChromaKey { color, similarity, smoothness, spill } => {
                            ui.label("Schlüsselfarbe");
                            ui.horizontal(|ui| {
                                for (name, c) in [("Grün", [0u8, 255, 0]), ("Blau", [0, 0, 255]), ("Magenta", [255, 0, 255])] {
                                    if ui.selectable_label(*color == c, name).clicked() {
                                        *color = c;
                                    }
                                }
                                ui.color_edit_button_srgb(color);
                            });
                            ui.end_row();
                            ui.label("Ähnlichkeit");
                            ui.add(egui::Slider::new(similarity, 0.01..=1.0).step_by(0.01));
                            ui.end_row();
                            ui.label("Glättung");
                            ui.add(egui::Slider::new(smoothness, 0.01..=1.0).step_by(0.01));
                            ui.end_row();
                            ui.label("Farbüberlauf reduzieren");
                            ui.add(egui::Slider::new(spill, 0.0..=1.0).step_by(0.01));
                            ui.end_row();
                        }
                        FilterKind::Blur { radius } => {
                            ui.label("Stärke");
                            ui.add(egui::Slider::new(radius, 0.0..=40.0).step_by(1.0).suffix(" px"));
                            ui.end_row();
                        }
                        FilterKind::Sharpen { amount } => {
                            ui.label("Stärke");
                            ui.add(egui::Slider::new(amount, 0.0..=1.5).step_by(0.01));
                            ui.end_row();
                        }
                    });
                    ui.add_space(8.0);
                    if let FilterKind::ChromaKey { .. } = f.kind {
                        ui.label(RichText::new("Tipp: gleichmäßig ausleuchten und kein Grün tragen. Erst „Ähnlichkeit“ erhöhen, bis der Hintergrund weg ist, dann mit „Glättung“ die Kanten weich machen.").size(11.0).color(glass::dim()));
                    }
                    if ui.button("Auf Standard zurücksetzen").clicked() {
                        if let Some(d) = FilterKind::presets().into_iter().find(|k| std::mem::discriminant(k) == std::mem::discriminant(&f.kind)) {
                            f.kind = d;
                        }
                    }
                });
            });
        });
    if filters != before {
        if let Some(i) = s.project.write().find_item_mut(id) {
            i.filters = filters;
        }
        s.touch();
    }
    if !open {
        st.filters_for = None;
    }
}
