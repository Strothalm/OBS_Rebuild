//! ON AIR: aufgeräumte Regie-Ansicht nur zum Schalten.
//! Links die Vorschau (was als Nächstes kommt), rechts das Programm (was gerade gesendet wird),
//! darunter alle Szenen als große Kacheln. Bearbeiten lässt sich hier nichts.

use super::glass;
use super::icons::{self, Icon};
use super::UiState;
use crate::model::TransitionKind;
use crate::shared::{Preview, Shared};
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use std::collections::HashMap;
use std::sync::Arc;

/// Textur aus einem Vorschaubild aktuell halten.
pub fn texture(ctx: &egui::Context, cache: &mut HashMap<u64, (egui::TextureHandle, u64)>, key: u64, pv: &Preview) -> Option<egui::TextureId> {
    if pv.w == 0 || pv.data.len() != (pv.w * pv.h * 4) as usize {
        return cache.get(&key).map(|(t, _)| t.id());
    }
    match cache.get_mut(&key) {
        Some((t, seq)) if *seq == pv.seq => Some(t.id()),
        Some((t, seq)) => {
            t.set(egui::ColorImage::from_rgba_unmultiplied([pv.w as usize, pv.h as usize], &pv.data), egui::TextureOptions::LINEAR);
            *seq = pv.seq;
            Some(t.id())
        }
        None => {
            let t = ctx.load_texture(
                format!("tex-{key}"),
                egui::ColorImage::from_rgba_unmultiplied([pv.w as usize, pv.h as usize], &pv.data),
                egui::TextureOptions::LINEAR,
            );
            let id = t.id();
            cache.insert(key, (t, pv.seq));
            Some(id)
        }
    }
}

const KEY_PROGRAM: u64 = u64::MAX - 1;
const KEY_STUDIO: u64 = u64::MAX - 2;

/// Vorschau-Szene live schalten (Vorschau und Programm tauschen, wie in OBS).
pub fn take(s: &Arc<Shared>) {
    let Some(next) = *s.studio_scene.lock() else { return };
    let mut p = s.project.write();
    let Some(idx) = p.scenes.iter().position(|sc| sc.id == next) else { return };
    let old = p.active_scene().map(|sc| sc.id);
    p.active = idx;
    drop(p);
    *s.studio_scene.lock() = old;
    s.touch();
}

/// Szene sofort live schalten (ohne Vorschau).
pub fn cut_to(s: &Arc<Shared>, idx: usize) {
    let mut p = s.project.write();
    if idx < p.scenes.len() && p.active != idx {
        p.active = idx;
        drop(p);
        s.touch();
    }
}

pub fn set_preview(s: &Arc<Shared>, idx: usize) {
    let id = s.project.read().scenes.get(idx).map(|sc| sc.id);
    if id.is_some() {
        *s.studio_scene.lock() = id;
    }
}

/// Zeichnet einen Monitor und gibt die Breite des Bildes in echten Bildschirmpixeln zurück.
#[allow(clippy::too_many_arguments)]
fn monitor(ui: &mut Ui, rect: Rect, tex: Option<egui::TextureId>, label: &str, live: bool, color: Color32, empty_hint: &str, aspect: f32) -> u32 {
    let p = ui.painter();
    let header = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 26.0));
    p.text(header.left_center() + Vec2::new(2.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(12.5), color);
    let area = Rect::from_min_max(Pos2::new(rect.left(), header.bottom() + 4.0), rect.max);
    let w = area.width().min(area.height() * aspect);
    let ppp = ui.ctx().pixels_per_point();
    let img = Rect::from_center_size(area.center(), Vec2::new(w, w / aspect));
    let img = Rect::from_min_size((img.min.to_vec2() * ppp).round().to_pos2() / ppp, img.size());
    p.rect_filled(img, CornerRadius::ZERO, Color32::BLACK);
    if let Some(t) = tex {
        p.image(t, img, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
    } else {
        p.text(img.center(), Align2::CENTER_CENTER, empty_hint, FontId::proportional(13.0), glass::dim());
    }
    let stroke = if live { Stroke::new(3.0, color) } else { Stroke::new(1.0, glass::fg(30)) };
    p.rect_stroke(img, CornerRadius::ZERO, stroke, StrokeKind::Outside);
    (w * ppp).round() as u32
}

pub fn show(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    st.on_air_visible = true;
    let ctx = ui.ctx().clone();
    let (rec, live, rs, ss) = {
        let o = s.outputs.lock();
        let r = o.rec_status.lock().clone();
        let l = o.stream_status.lock().clone();
        (o.rec.is_some(), o.stream.is_some(), r, l)
    };
    let on_air = rec || live;
    let scenes: Vec<(u64, String)> = s.project.read().scenes.iter().map(|sc| (sc.id, sc.name.clone())).collect();
    let active = s.project.read().active;
    let studio = *s.studio_scene.lock();
    let progress = *s.transition_progress.lock();
    let t = ctx.input(|i| i.time);

    // Texturen
    let prog_tex = texture(&ctx, &mut st.tex_cache, KEY_PROGRAM, &s.preview.lock());
    let studio_tex = if studio.is_some() { texture(&ctx, &mut st.tex_cache, KEY_STUDIO, &s.studio_preview.lock()) } else { None };

    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());

    // --- Kopfzeile: ON AIR
    let top = Rect::from_min_size(full.min, Vec2::new(full.width(), 44.0));
    {
        let p = ui.painter();
        let badge = Rect::from_min_size(top.left_center() - Vec2::new(0.0, 16.0), Vec2::new(118.0, 32.0));
        let pulse = if glass::reduce_motion() { 1.0 } else { ((t * 2.2).sin() * 0.5 + 0.5) as f32 };
        let (bg, fg) = if on_air {
            (Color32::from_rgb(200 + (40.0 * pulse) as u8, 30, 45), Color32::WHITE)
        } else {
            (glass::fg(16), glass::dim())
        };
        p.rect_filled(badge, CornerRadius::same(8), bg);
        p.text(badge.center(), Align2::CENTER_CENTER, if on_air { "ON AIR" } else { "OFF AIR" }, FontId::proportional(17.0), fg);
        let mut x = badge.right() + 16.0;
        if rec {
            let secs = rs.started.map(|s| s.elapsed().as_secs()).unwrap_or(0);
            let g = p.text(Pos2::new(x, top.center().y), Align2::LEFT_CENTER, format!("● REC {}", super::hms(secs)), FontId::proportional(14.0), glass::REC);
            x = g.right() + 16.0;
        }
        if live {
            let secs = ss.started.map(|s| s.elapsed().as_secs()).unwrap_or(0);
            p.text(Pos2::new(x, top.center().y), Align2::LEFT_CENTER, format!("● LIVE {} · {:.0} kbit/s", super::hms(secs), ss.kbps), FontId::proportional(14.0), glass::LIVE);
        }
        if on_air && !glass::reduce_motion() {
            ctx.request_repaint();
        }
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(top), |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if st.on_air_window {
                if glass::button(ui, &st.tex, "Schließen", None, false, 0.0).clicked() {
                    st.on_air_window = false;
                }
                let fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                if glass::button(ui, &st.tex, if fs { "Vollbild beenden" } else { "Vollbild (F11)" }, None, false, 0.0).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
                }
            } else if glass::button(ui, &st.tex, "Eigenes Fenster", None, false, 0.0).on_hover_text("Strg+O · z. B. auf einen zweiten Bildschirm ziehen").clicked() {
                st.on_air_window = true;
            }
            ui.add_space(8.0);
            let mut direct = st.direct_mode;
            if glass::toggle(ui, &mut direct).changed() {
                st.direct_mode = direct;
            }
            ui.label(RichText::new("Direkt schalten").color(glass::dim())).on_hover_text("Ein Klick auf eine Szene schaltet sofort live, ohne Vorschau");
        });
    });

    // --- Monitore
    let grid_h = (full.height() * 0.34).clamp(150.0, 320.0);
    let mid = Rect::from_min_max(Pos2::new(full.left(), top.bottom() + 6.0), Pos2::new(full.right(), full.bottom() - grid_h - 10.0));
    let ctrl_w = 170.0;
    let mon_w = (mid.width() - ctrl_w - 24.0) / 2.0;
    let left = Rect::from_min_size(mid.min, Vec2::new(mon_w, mid.height()));
    let right = Rect::from_min_size(Pos2::new(mid.right() - mon_w, mid.top()), Vec2::new(mon_w, mid.height()));
    let ctrl = Rect::from_min_max(Pos2::new(left.right() + 12.0, mid.top() + 30.0), Pos2::new(right.left() - 12.0, mid.bottom()));

    let studio_name = studio.and_then(|id| scenes.iter().find(|(sid, _)| *sid == id)).map(|(_, n)| n.clone());
    let prog_name = scenes.get(active).map(|(_, n)| n.clone()).unwrap_or_default();
    let aspect = {
        let p = s.project.read();
        p.settings.width as f32 / p.settings.height.max(1) as f32
    };
    let sw = monitor(
        ui,
        left,
        studio_tex,
        &format!("VORSCHAU  ·  {}", studio_name.as_deref().unwrap_or("–")),
        studio.is_some(),
        glass::OK,
        "Szene unten anklicken, um sie vorzubereiten",
        aspect,
    );
    let pw = monitor(ui, right, prog_tex, &format!("PROGRAMM  ·  {prog_name}"), true, if on_air { glass::REC } else { glass::fg(120) }, "", aspect);
    st.want_studio_w = st.want_studio_w.max(sw);
    st.want_preview_w = st.want_preview_w.max(pw);

    // --- Übergang
    ui.scope_builder(egui::UiBuilder::new().max_rect(ctrl), |ui| {
        ui.vertical_centered_justified(|ui| {
            let can = studio.is_some() && progress.is_none();
            let label = if progress.is_some() { "Läuft …" } else { "ÜBERGANG" };
            let r = glass::button(ui, &st.tex, label, Some(glass::accent()), can, ctrl.width());
            if r.on_hover_text("Leertaste oder Enter").clicked() && can {
                take(s);
            }
            if let Some(pr) = progress {
                let (bar, _) = ui.allocate_exact_size(Vec2::new(ctrl.width(), 4.0), Sense::hover());
                ui.painter().rect_filled(bar, CornerRadius::same(2), glass::fg(20));
                ui.painter().rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * pr, bar.height())), CornerRadius::same(2), glass::accent());
            }
            ui.add_space(10.0);
            glass::section_label(ui, "Übergang");
            let (list, cur) = {
                let p = s.project.read();
                (p.settings.transitions.clone(), p.settings.current_transition)
            };
            let mut pick = cur;
            egui::ScrollArea::vertical().max_height((ctrl.height() - 170.0).max(60.0)).show(ui, |ui| {
                for t in &list {
                    if glass::button(ui, &st.tex, &t.name, Some(glass::accent()), t.id == cur, ctrl.width() - 8.0).clicked() {
                        pick = t.id;
                    }
                }
            });
            if pick != cur {
                s.project.write().settings.current_transition = pick;
                s.touch();
            }
            ui.add_space(6.0);
            if let Some(mut t) = list.iter().find(|t| t.id == pick).cloned() {
                if t.kind != TransitionKind::Cut {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Dauer").color(glass::dim()));
                        if ui.add(egui::DragValue::new(&mut t.duration_ms).range(50..=5000).speed(10).suffix(" ms")).changed() {
                            if let Some(x) = s.project.write().settings.transitions.iter_mut().find(|x| x.id == t.id) {
                                x.duration_ms = t.duration_ms;
                            }
                            s.touch();
                        }
                    });
                    ui.horizontal(|ui| {
                        for ms in [300u32, 500, 1000] {
                            if ui.small_button(format!("{ms}")).clicked() {
                                if let Some(x) = s.project.write().settings.transitions.iter_mut().find(|x| x.id == t.id) {
                                    x.duration_ms = ms;
                                }
                                s.touch();
                            }
                        }
                    });
                } else {
                    ui.label(RichText::new("Schnitt: sofort").size(11.0).color(glass::dim()));
                }
            }
            if ui.small_button("Übergänge verwalten …").clicked() {
                st.focus_tab = Some(super::Tab::Transitions);
            }
        });
    });

    // --- Szenen-Kacheln
    let grid = Rect::from_min_max(Pos2::new(full.left(), full.bottom() - grid_h), full.max);
    ui.painter().text(grid.min, Align2::LEFT_TOP, "SZENEN", FontId::proportional(10.5), glass::dim());
    let tiles = Rect::from_min_max(grid.min + Vec2::new(0.0, 18.0), grid.max);
    let n = scenes.len().max(1);
    let tile_h_max = tiles.height();
    let tile_w = ((tile_h_max - 26.0) * 16.0 / 9.0).min(260.0).max(120.0);
    let tile = Vec2::new(tile_w, tile_w * 9.0 / 16.0 + 26.0);
    ui.scope_builder(egui::UiBuilder::new().max_rect(tiles), |ui| {
        egui::ScrollArea::horizontal().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for (i, (id, name)) in scenes.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(tile, Sense::click());
                    let thumb = s.thumbs.lock().get(id).map(|pv| Preview { w: pv.w, h: pv.h, data: pv.data.clone(), seq: pv.seq });
                    let tex = thumb.and_then(|pv| texture(&ctx, &mut st.tex_cache, *id, &pv));
                    let p = ui.painter();
                    let img = Rect::from_min_size(r.min, Vec2::new(tile.x, tile.x * 9.0 / 16.0));
                    p.rect_filled(img, CornerRadius::same(10), glass::fg(10));
                    if let Some(t) = tex {
                        p.add(egui::epaint::RectShape::filled(img, CornerRadius::same(10), Color32::WHITE).with_texture(t, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))));
                    } else {
                        icons::paint(p, Rect::from_center_size(img.center(), Vec2::splat(28.0)), Icon::Monitor, glass::fg(60));
                    }
                    let is_live = i == active;
                    let is_prev = Some(*id) == studio;
                    let border = if is_live {
                        Stroke::new(3.0, if on_air { glass::REC } else { glass::fg(160) })
                    } else if is_prev {
                        Stroke::new(3.0, glass::OK)
                    } else if resp.hovered() {
                        Stroke::new(1.5, glass::fg(90))
                    } else {
                        Stroke::new(1.0, glass::fg(24))
                    };
                    p.rect_stroke(img, CornerRadius::same(10), border, StrokeKind::Outside);
                    if is_live || is_prev {
                        let tag = if is_live { "LIVE" } else { "VORSCHAU" };
                        let c = if is_live { if on_air { glass::REC } else { Color32::from_rgb(48, 48, 54) } } else { glass::OK };
                        // Auf hellem Grün ist weiße Schrift kaum lesbar: dort dunkle Schrift.
                        let tc = if is_live { Color32::WHITE } else { Color32::from_rgb(8, 28, 16) };
                        let g = p.layout_no_wrap(tag.into(), FontId::proportional(10.5), tc);
                        let tr = Rect::from_min_size(img.min + Vec2::new(8.0, 8.0), g.size() + Vec2::new(12.0, 6.0));
                        p.rect_filled(tr, CornerRadius::same(5), c);
                        p.galley(tr.min + Vec2::new(6.0, 3.0), g, tc);
                    }
                    if i < 9 {
                        p.text(img.right_top() + Vec2::new(-10.0, 10.0), Align2::RIGHT_TOP, format!("{}", i + 1), FontId::proportional(13.0), Color32::from_white_alpha(200));
                    }
                    p.text(Pos2::new(r.left() + 2.0, img.bottom() + 13.0), Align2::LEFT_CENTER, name, FontId::proportional(13.5), glass::text());
                    if resp.double_clicked() {
                        cut_to(s, i);
                    } else if resp.clicked() {
                        if st.direct_mode {
                            cut_to(s, i);
                        } else {
                            set_preview(s, i);
                        }
                    }
                    resp.on_hover_text("Klick: in die Vorschau · Doppelklick: sofort live");
                }
            });
        });
    });
    let _ = n;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Project;

    #[test]
    fn take_swaps_preview_and_program() {
        let s = Shared::new(Project::default_project());
        let (a, b) = {
            let p = s.project.read();
            (p.scenes[0].id, p.scenes[1].id)
        };
        set_preview(&s, 1);
        take(&s);
        assert_eq!(s.project.read().active, 1);
        assert_eq!(*s.studio_scene.lock(), Some(a));
        take(&s);
        assert_eq!(s.project.read().active, 0);
        assert_eq!(*s.studio_scene.lock(), Some(b));
        cut_to(&s, 1);
        assert_eq!(s.project.read().active, 1);
    }
}
