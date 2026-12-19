//! Inhalte der andockbaren Panels.

use super::glass::{self, Textures};
use super::icons::{self, Icon};
use super::{Drag, DragMode, Tab, UiState};
use crate::audio::dsp;
use crate::model::{Character, Fx, SourceKind, Track};
use crate::output;
use crate::shared::Shared;
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use egui_dock::TabViewer;
use std::sync::Arc;

pub struct Viewer<'a> {
    pub s: &'a Arc<Shared>,
    pub st: &'a mut UiState,
}

pub fn dock_style(style: &mut egui_dock::Style) {
    use egui::Margin;
    style.dock_area_padding = Some(Margin::same(8));
    style.main_surface_border_stroke = Stroke::NONE;
    style.separator.width = 8.0;
    style.separator.extra = 60.0;
    style.separator.color_idle = Color32::TRANSPARENT;
    style.separator.color_hovered = glass::with_alpha(glass::accent(), 120);
    style.separator.color_dragged = glass::accent();
    style.tab_bar.bg_fill = Color32::TRANSPARENT;
    style.tab_bar.hline_color = Color32::TRANSPARENT;
    style.tab_bar.height = 32.0;
    style.tab_bar.corner_radius = CornerRadius::same(12);
    style.tab.hline_below_active_tab_name = false;
    style.tab.tab_body.bg_fill = glass::glass_fill();
    style.tab.tab_body.stroke = Stroke::new(1.0, glass::fg(16));
    style.tab.tab_body.corner_radius = CornerRadius::same(16);
    style.tab.tab_body.inner_margin = Margin::same(10);
    let r = CornerRadius::same(10);
    style.tab.active.bg_fill = glass::fg(30);
    style.tab.active.outline_color = glass::fg(40);
    style.tab.active.text_color = glass::text();
    style.tab.active.corner_radius = r;
    style.tab.focused = style.tab.active.clone();
    style.tab.focused.bg_fill = glass::fg(36);
    style.tab.focused.outline_color = glass::fg(50);
    style.tab.active_with_kb_focus = style.tab.active.clone();
    style.tab.focused_with_kb_focus = style.tab.focused.clone();
    style.tab.inactive.bg_fill = Color32::TRANSPARENT;
    style.tab.inactive.outline_color = Color32::TRANSPARENT;
    style.tab.inactive.text_color = glass::dim();
    style.tab.inactive.corner_radius = r;
    style.tab.inactive_with_kb_focus = style.tab.inactive.clone();
    style.tab.hovered = style.tab.inactive.clone();
    style.tab.hovered.bg_fill = glass::fg(16);
    style.tab.hovered.text_color = glass::text();
    style.overlay.selection_color = glass::with_alpha(glass::accent(), 50);
    style.overlay.selection_stroke_width = 2.0;
    style.buttons.close_tab_color = glass::dim();
    style.buttons.close_tab_active_color = Color32::WHITE;
    style.buttons.close_tab_bg_fill = glass::with_alpha(glass::REC, 80);
}

impl TabViewer for Viewer<'_> {
    type Tab = Tab;

    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        egui::Id::new(("klarsicht-tab", *tab as u8))
    }

    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        tab.title().into()
    }

    fn is_closeable(&self, tab: &Tab) -> bool {
        *tab != Tab::Preview
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Tab) {
        // Leichter Glanz oben im Panel.
        let body = ui.max_rect().expand(10.0);
        let sheen = Rect::from_min_max(body.min, Pos2::new(body.max.x, body.min.y + body.height().min(90.0)));
        ui.painter().add(
            egui::epaint::RectShape::filled(sheen, CornerRadius { nw: 16, ne: 16, sw: 0, se: 0 }, Color32::from_white_alpha(120))
                .with_texture(self.st.tex.sheen.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))),
        );
        match tab {
            Tab::Preview => preview(ui, self.s, self.st),
            Tab::Scenes => scenes(ui, self.s, self.st),
            Tab::Sources => sources(ui, self.s, self.st),
            Tab::Properties => properties(ui, self.s, self.st),
            Tab::Mixer => mixer(ui, self.s, self.st),
            Tab::Effects => effects(ui, self.s, self.st),
            Tab::Controls => controls(ui, self.s, self.st),
            Tab::Stats => stats(ui, self.s),
            Tab::Collab => collab(ui, self.s, self.st),
            Tab::OnAir => super::on_air::show(ui, self.s, self.st),
        }
    }
}

// ---------------------------------------------------------------- Vorschau

fn preview(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let (cw, ch) = {
        let p = s.project.read();
        (p.settings.width as f32, p.settings.height as f32)
    };
    {
        let pv = s.preview.lock();
        if pv.seq != st.preview_seq && pv.w > 0 && pv.data.len() == (pv.w * pv.h * 4) as usize {
            let img = egui::ColorImage::from_rgba_unmultiplied([pv.w as usize, pv.h as usize], &pv.data);
            match &mut st.preview_tex {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => st.preview_tex = Some(ui.ctx().load_texture("preview", img, egui::TextureOptions::LINEAR)),
            }
            st.preview_seq = pv.seq;
        }
    }
    let avail = ui.available_rect_before_wrap();
    let resp = ui.allocate_rect(avail, Sense::click_and_drag());

    // --- Zoom (nur Ansicht, die Ausgabe bleibt unverändert)
    let fit = (avail.width() / cw).min(avail.height() / ch);
    if resp.hovered() {
        // egui wandelt Strg + Mausrad (und Touchpad-Zoom) in einen Zoomfaktor um.
        let (factor, pos) = ui.input(|i| (i.zoom_delta(), i.pointer.hover_pos()));
        if (factor - 1.0).abs() > 1e-4 {
            let old = st.zoom;
            st.zoom = (st.zoom * factor.powf(0.6)).clamp(1.0, 12.0);
            // Um den Mauszeiger zoomen.
            if let Some(pos) = pos {
                let rel = pos - avail.center() - st.pan;
                st.pan -= rel * (st.zoom / old - 1.0);
            }
        }
    }
    let panning = resp.dragged_by(egui::PointerButton::Middle) || (resp.dragged_by(egui::PointerButton::Primary) && ui.input(|i| i.key_down(egui::Key::Space)));
    if panning {
        st.pan += resp.drag_delta();
    }
    if st.zoom <= 1.0 {
        st.pan = Vec2::ZERO;
    }
    let scale = fit * st.zoom;
    let size = Vec2::new(cw * scale, ch * scale);
    // Ausschnitt nicht aus dem Bild schieben.
    let max_pan = ((size - avail.size()) / 2.0).max(Vec2::ZERO);
    st.pan = st.pan.clamp(-max_pan, max_pan);
    let img_rect = Rect::from_center_size(avail.center() + st.pan, size);
    s.preview_full.store(st.zoom > 1.01, std::sync::atomic::Ordering::Relaxed);
    let p = ui.painter().with_clip_rect(avail);
    let p = &p;
    p.add(egui::epaint::Shadow { offset: [0, 12], blur: 34, spread: 0, color: Color32::from_black_alpha(140) }.as_shape(img_rect, CornerRadius::same(6)));
    if let Some(t) = &st.preview_tex {
        p.add(egui::epaint::RectShape::filled(img_rect, CornerRadius::same(6), Color32::WHITE).with_texture(t.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))));
    } else {
        p.rect_filled(img_rect, CornerRadius::same(6), Color32::BLACK);
    }
    p.rect_stroke(img_rect, CornerRadius::same(6), Stroke::new(1.0, glass::fg(30)), StrokeKind::Outside);

    let to_canvas = |pos: Pos2| Pos2::new((pos.x - img_rect.left()) / scale, (pos.y - img_rect.top()) / scale);
    let to_screen = |x: f32, y: f32| Pos2::new(img_rect.left() + x * scale, img_rect.top() + y * scale);

    let items = s.project.read().active_scene().map(|sc| sc.items.clone()).unwrap_or_default();
    let handle_hit = |item: &crate::model::Item, pos: Pos2| -> Option<usize> {
        let corners = [to_screen(item.x, item.y), to_screen(item.x + item.w, item.y), to_screen(item.x + item.w, item.y + item.h), to_screen(item.x, item.y + item.h)];
        corners.iter().position(|c| c.distance(pos) < 10.0)
    };

    // Auswahl und Ziehen beginnen.
    let pan_mode = ui.input(|i| i.key_down(egui::Key::Space)) || resp.dragged_by(egui::PointerButton::Middle);
    if (resp.drag_started_by(egui::PointerButton::Primary) || resp.clicked()) && !pan_mode {
        if let Some(pos) = resp.interact_pointer_pos() {
            let c = to_canvas(pos);
            let sel = st.selected_item.and_then(|id| items.iter().find(|i| i.id == id));
            let mut started = false;
            if let Some(item) = sel {
                if !item.locked {
                    if let Some(corner) = handle_hit(item, pos) {
                        st.drag = Some(Drag { item: item.id, mode: DragMode::Resize(corner), start_canvas: c, orig: [item.x, item.y, item.w, item.h] });
                        started = true;
                    }
                }
            }
            if !started {
                let hit = items.iter().rev().find(|i| i.visible && !matches!(i.kind, SourceKind::Color { .. }) && c.x >= i.x && c.x <= i.x + i.w && c.y >= i.y && c.y <= i.y + i.h);
                st.selected_item = hit.map(|i| i.id);
                if let Some(i) = hit {
                    if !i.locked && resp.drag_started() {
                        st.drag = Some(Drag { item: i.id, mode: DragMode::Move, start_canvas: c, orig: [i.x, i.y, i.w, i.h] });
                    }
                }
            }
        }
    }
    if resp.dragged_by(egui::PointerButton::Primary) && !pan_mode {
        if let (Some(d), Some(pos)) = (&st.drag, resp.interact_pointer_pos()) {
            let c = to_canvas(pos);
            let (dx, dy) = (c.x - d.start_canvas.x, c.y - d.start_canvas.y);
            let [ox, oy, ow, oh] = d.orig;
            let snap = 10.0 / scale;
            let free = ui.input(|i| i.modifiers.shift);
            let mut pr = s.project.write();
            if let Some(it) = pr.find_item_mut(d.item) {
                match d.mode {
                    DragMode::Move => {
                        let mut x = ox + dx;
                        let mut y = oy + dy;
                        for (edge, target) in [(x, 0.0), (x + ow, cw), (x + ow / 2.0, cw / 2.0)] {
                            if (edge - target).abs() < snap {
                                x += target - edge;
                                break;
                            }
                        }
                        for (edge, target) in [(y, 0.0), (y + oh, ch), (y + oh / 2.0, ch / 2.0)] {
                            if (edge - target).abs() < snap {
                                y += target - edge;
                                break;
                            }
                        }
                        it.x = x.round();
                        it.y = y.round();
                    }
                    DragMode::Resize(corner) => {
                        // Gegenüberliegende Ecke bleibt fest.
                        let (ax, ay) = match corner {
                            0 => (ox + ow, oy + oh),
                            1 => (ox, oy + oh),
                            2 => (ox, oy),
                            _ => (ox + ow, oy),
                        };
                        let (mut nw, mut nh) = ((c.x - ax).abs().max(8.0), (c.y - ay).abs().max(8.0));
                        if !free {
                            let aspect = ow / oh.max(1.0);
                            if nw / nh > aspect {
                                nh = nw / aspect;
                            } else {
                                nw = nh * aspect;
                            }
                        }
                        it.w = nw.round();
                        it.h = nh.round();
                        it.x = if c.x < ax { ax - nw } else { ax }.round();
                        it.y = if c.y < ay { ay - nh } else { ay }.round();
                    }
                }
            }
            drop(pr);
            s.touch();
        }
    }
    if resp.drag_stopped() {
        st.drag = None;
    }

    // Auswahlrahmen.
    if let Some(item) = st.selected_item.and_then(|id| items.iter().find(|i| i.id == id)) {
        let r = Rect::from_min_max(to_screen(item.x, item.y), to_screen(item.x + item.w, item.y + item.h));
        let p = ui.painter().with_clip_rect(avail);
        let col = if item.locked { glass::WARN } else { glass::accent() };
        p.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.5, col), StrokeKind::Outside);
        if !item.locked {
            for c in [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()] {
                p.rect_filled(Rect::from_center_size(c, Vec2::splat(9.0)), CornerRadius::same(2), Color32::WHITE);
                p.rect_stroke(Rect::from_center_size(c, Vec2::splat(9.0)), CornerRadius::same(2), Stroke::new(1.0, col), StrokeKind::Outside);
            }
        }
        let label = format!("{} · {}×{}", item.name, item.w as i32, item.h as i32);
        let tp = Pos2::new(r.left(), (r.top() - 4.0).max(avail.top() + 12.0));
        p.text(tp, Align2::LEFT_BOTTOM, label, FontId::proportional(11.5), col);
    }

    // Tastatur: Pfeile verschieben, Entf löscht.
    if let Some(id) = st.selected_item {
        if resp.hovered() || resp.has_focus() || st.drag.is_some() {
            let (mut dx, mut dy, del) = (0.0, 0.0, ui.input(|i| i.key_pressed(egui::Key::Delete)));
            let step = if ui.input(|i| i.modifiers.shift) { 10.0 } else { 1.0 };
            ui.input(|i| {
                if i.key_pressed(egui::Key::ArrowLeft) { dx -= step; }
                if i.key_pressed(egui::Key::ArrowRight) { dx += step; }
                if i.key_pressed(egui::Key::ArrowUp) { dy -= step; }
                if i.key_pressed(egui::Key::ArrowDown) { dy += step; }
            });
            if dx != 0.0 || dy != 0.0 {
                if let Some(it) = s.project.write().find_item_mut(id) {
                    it.x += dx;
                    it.y += dy;
                }
                s.touch();
            }
            if del {
                remove_item(s, st, id);
            }
        }
    }

    // Zoom-Leiste unten rechts.
    let bar = Rect::from_min_size(avail.right_bottom() - Vec2::new(212.0, 40.0), Vec2::new(204.0, 32.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
        ui.painter().rect_filled(bar, CornerRadius::same(16), glass::glass_fill());
        glass::rim(ui.painter(), bar, 16);
        ui.horizontal_centered(|ui| {
            ui.add_space(4.0);
            if glass::icon_button(ui, Icon::Minus, false, glass::accent(), "Herauszoomen (Strg + Mausrad)").clicked() {
                st.zoom = (st.zoom / 1.5).max(1.0);
            }
            let label = format!("{:.0} %", st.zoom * 100.0);
            if ui.add_sized([62.0, 22.0], egui::Button::new(RichText::new(label).size(12.0)).frame(false)).on_hover_text("Ganze Vorschau (Strg+0)").clicked() {
                st.zoom = 1.0;
                st.pan = Vec2::ZERO;
            }
            if glass::icon_button(ui, Icon::Plus, false, glass::accent(), "Hineinzoomen (Strg + Mausrad)").clicked() {
                st.zoom = (st.zoom * 1.5).min(12.0);
            }
            if glass::text_round_button(ui, "1:1", false, glass::accent(), "Pixelgenau (100 % der Ausgabe)").clicked() {
                st.zoom = (1.0 / fit).max(1.0);
            }
        });
    });
    if st.zoom > 1.01 {
        let g = ui.painter().layout_no_wrap("Zoom nur für dich – Zuschauer sehen das ganze Bild".into(), FontId::proportional(11.5), glass::text());
        let r = Rect::from_min_size(avail.left_bottom() + Vec2::new(8.0, -38.0), g.size() + Vec2::new(20.0, 12.0));
        ui.painter().rect_filled(r, CornerRadius::same(12), glass::glass_fill());
        glass::rim(ui.painter(), r, 12);
        ui.painter().galley(r.min + Vec2::new(10.0, 6.0), g, glass::text());
    }
    if panning || ui.input(|i| i.key_down(egui::Key::Space)) && resp.hovered() {
        ui.ctx().set_cursor_icon(if panning { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
    }

    resp.context_menu(|ui| {
        let Some(id) = st.selected_item else {
            ui.label("Keine Quelle ausgewählt");
            return;
        };
        item_menu(ui, s, st, id, cw, ch);
    });
}

fn item_menu(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState, id: u64, cw: f32, ch: f32) {
    let mut changed = false;
    {
        let mut p = s.project.write();
        if let Some(it) = p.find_item_mut(id) {
            if ui.button("An Leinwand anpassen").clicked() {
                let sc = (cw / it.w).min(ch / it.h);
                it.w *= sc;
                it.h *= sc;
                it.x = (cw - it.w) / 2.0;
                it.y = (ch - it.h) / 2.0;
                changed = true;
                ui.close();
            }
            if ui.button("Auf Leinwand strecken").clicked() {
                it.x = 0.0;
                it.y = 0.0;
                it.w = cw;
                it.h = ch;
                changed = true;
                ui.close();
            }
            if ui.button("Zentrieren").clicked() {
                it.x = ((cw - it.w) / 2.0).round();
                it.y = ((ch - it.h) / 2.0).round();
                changed = true;
                ui.close();
            }
            if ui.button(if it.locked { "Entsperren" } else { "Sperren" }).clicked() {
                it.locked = !it.locked;
                changed = true;
                ui.close();
            }
        }
    }
    if ui.button("Eigenschaften …").clicked() {
        st.focus_tab = Some(Tab::Properties);
        ui.close();
    }
    if ui.button("Entfernen").clicked() {
        remove_item(s, st, id);
        ui.close();
    }
    if changed {
        s.touch();
    }
}

fn remove_item(s: &Arc<Shared>, st: &mut UiState, id: u64) {
    let mut p = s.project.write();
    if let Some(sc) = p.active_scene_mut() {
        sc.items.retain(|i| i.id != id);
    }
    drop(p);
    st.selected_item = None;
    s.touch();
}

// ---------------------------------------------------------------- Szenen

fn row(ui: &mut Ui, selected: bool, height: f32) -> (Rect, egui::Response) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click_and_drag());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(10), glass::fg(26));
        glass::rim(p, rect, 10);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(10), glass::fg(14));
    }
    (rect, resp)
}

fn scenes(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let (names, active): (Vec<(u64, String)>, usize) = {
        let p = s.project.read();
        (p.scenes.iter().map(|sc| (sc.id, sc.name.clone())).collect(), p.active)
    };
    let mut set_active = None;
    let footer = 40.0;
    egui::ScrollArea::vertical().max_height(ui.available_height() - footer).auto_shrink([false, false]).show(ui, |ui| {
        for (i, (id, name)) in names.iter().enumerate() {
            let (rect, resp) = row(ui, i == active, 34.0);
            let p = ui.painter();
            let editing = st.renaming.as_ref().is_some_and(|(rid, _)| rid == id);
            if editing {
                let mut done = false;
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(8.0, 4.0))), |ui| {
                    if let Some((_, text)) = st.renaming.as_mut() {
                        let r = ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY));
                        r.request_focus();
                        if r.lost_focus() {
                            done = true;
                        }
                    }
                });
                if done {
                    if let Some((rid, text)) = st.renaming.take() {
                        if let Some(sc) = s.project.write().scenes.iter_mut().find(|sc| sc.id == rid) {
                            if !text.trim().is_empty() {
                                sc.name = text.trim().to_string();
                            }
                        }
                        s.touch();
                    }
                }
            } else {
                p.text(Pos2::new(rect.left() + 12.0, rect.center().y), Align2::LEFT_CENTER, name, FontId::proportional(13.5), glass::text());
                if i < 9 {
                    p.text(Pos2::new(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, format!("Strg+{}", i + 1), FontId::proportional(10.5), glass::dim());
                }
            }
            if resp.clicked() {
                set_active = Some(i);
            }
            if resp.double_clicked() {
                st.renaming = Some((*id, name.clone()));
            }
        }
    });
    if let Some(i) = set_active {
        s.project.write().active = i;
        s.touch();
        st.selected_item = None;
    }
    ui.horizontal(|ui| {
        if glass::icon_button(ui, Icon::Plus, false, glass::accent(), "Szene hinzufügen").clicked() {
            let mut p = s.project.write();
            let id = p.new_id();
            let n = p.scenes.len() + 1;
            p.scenes.push(crate::model::Scene { id, name: format!("Szene {n}"), items: vec![] });
            p.active = p.scenes.len() - 1;
            drop(p);
            s.touch();
        }
        if glass::icon_button(ui, Icon::Copy, false, glass::accent(), "Szene duplizieren").clicked() {
            let mut p = s.project.write();
            if let Some(sc) = p.active_scene().cloned() {
                let mut copy = sc;
                copy.id = p.new_id();
                copy.name = format!("{} (Kopie)", copy.name);
                for it in copy.items.iter_mut() {
                    it.id = p.new_id();
                }
                let at = p.active + 1;
                p.scenes.insert(at, copy);
                p.active = at;
            }
            drop(p);
            s.touch();
        }
        if glass::icon_button(ui, Icon::Minus, false, glass::REC, "Szene entfernen").clicked() {
            let mut p = s.project.write();
            if p.scenes.len() > 1 {
                let a = p.active;
                p.scenes.remove(a);
                p.active = a.min(p.scenes.len() - 1);
            }
            drop(p);
            s.touch();
        }
        if glass::icon_button(ui, Icon::Up, false, glass::accent(), "Nach oben").clicked() {
            let mut p = s.project.write();
            let a = p.active;
            if a > 0 {
                p.scenes.swap(a, a - 1);
                p.active = a - 1;
            }
            drop(p);
            s.touch();
        }
        if glass::icon_button(ui, Icon::Down, false, glass::accent(), "Nach unten").clicked() {
            let mut p = s.project.write();
            let a = p.active;
            if a + 1 < p.scenes.len() {
                p.scenes.swap(a, a + 1);
                p.active = a + 1;
            }
            drop(p);
            s.touch();
        }
    });
}

// ---------------------------------------------------------------- Quellen

fn sources(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let items = s.project.read().active_scene().map(|sc| sc.items.clone()).unwrap_or_default();
    let footer = 40.0;
    let mut toggle_vis = None;
    let mut toggle_lock = None;
    egui::ScrollArea::vertical().max_height(ui.available_height() - footer).auto_shrink([false, false]).show(ui, |ui| {
        if items.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("Noch keine Quellen. Mit + fügst du Bildschirm, Fenster, Kamera, Bild oder Text hinzu.").color(glass::dim()));
        }
        for it in items.iter().rev() {
            let sel = st.selected_item == Some(it.id);
            let (rect, resp) = row(ui, sel, 38.0);
            let p = ui.painter();
            let col = if it.visible { glass::text() } else { glass::dim() };
            icons::paint(p, Rect::from_center_size(Pos2::new(rect.left() + 15.0, rect.center().y), Vec2::splat(16.0)), icons::for_kind(&it.kind), glass::accent());
            p.text(Pos2::new(rect.left() + 30.0, rect.center().y - 6.0), Align2::LEFT_CENTER, &it.name, FontId::proportional(13.0), col);
            let status = s.slot_status(it.id);
            let sub = if status.is_empty() { it.kind.type_name().to_string() } else { status };
            p.text(Pos2::new(rect.left() + 30.0, rect.center().y + 8.0), Align2::LEFT_CENTER, sub, FontId::proportional(10.5), glass::dim());
            // Sichtbar / gesperrt
            let eye = Rect::from_center_size(Pos2::new(rect.right() - 18.0, rect.center().y), Vec2::splat(22.0));
            let lock = Rect::from_center_size(Pos2::new(rect.right() - 44.0, rect.center().y), Vec2::splat(22.0));
            icons::paint(p, eye.shrink(3.0), if it.visible { Icon::Eye } else { Icon::EyeOff }, col);
            icons::paint(p, lock.shrink(4.0), if it.locked { Icon::Lock } else { Icon::Unlock }, if it.locked { glass::WARN } else { glass::fg(70) });
            if resp.clicked() {
                let pos = resp.interact_pointer_pos().unwrap_or_default();
                if eye.contains(pos) {
                    toggle_vis = Some(it.id);
                } else if lock.contains(pos) {
                    toggle_lock = Some(it.id);
                } else {
                    st.selected_item = Some(it.id);
                }
            }
            if resp.double_clicked() {
                st.selected_item = Some(it.id);
                st.focus_tab = Some(Tab::Properties);
            }
            let (cw, ch) = {
                let p = s.project.read();
                (p.settings.width as f32, p.settings.height as f32)
            };
            let id = it.id;
            resp.context_menu(|ui| item_menu(ui, s, st, id, cw, ch));
        }
    });
    if let Some(id) = toggle_vis {
        if let Some(it) = s.project.write().find_item_mut(id) {
            it.visible = !it.visible;
        }
        s.touch();
    }
    if let Some(id) = toggle_lock {
        if let Some(it) = s.project.write().find_item_mut(id) {
            it.locked = !it.locked;
        }
        s.touch();
    }
    ui.horizontal(|ui| {
        let add = glass::icon_button(ui, Icon::Plus, false, glass::accent(), "Quelle hinzufügen");
        egui::Popup::menu(&add).show(|ui| {
            ui.set_min_width(180.0);
            for (label, kind) in super::dialogs::ADD_KINDS {
                if ui.button(*label).clicked() {
                    st.add_dialog = Some(super::dialogs::AddDialog::new(*kind));
                    ui.close();
                }
            }
        });
        if glass::icon_button(ui, Icon::Minus, false, glass::REC, "Ausgewählte Quelle entfernen").clicked() {
            if let Some(id) = st.selected_item {
                remove_item(s, st, id);
            }
        }
        let mv = |s: &Arc<Shared>, id: u64, up: bool| {
            let mut p = s.project.write();
            if let Some(sc) = p.active_scene_mut() {
                if let Some(i) = sc.items.iter().position(|it| it.id == id) {
                    // Liste ist von oben (vorne) nach unten (hinten) dargestellt.
                    if up && i + 1 < sc.items.len() {
                        sc.items.swap(i, i + 1);
                    } else if !up && i > 0 {
                        sc.items.swap(i, i - 1);
                    }
                }
            }
            drop(p);
            s.touch();
        };
        if glass::icon_button(ui, Icon::Up, false, glass::accent(), "Nach vorne").clicked() {
            if let Some(id) = st.selected_item {
                mv(s, id, true);
            }
        }
        if glass::icon_button(ui, Icon::Down, false, glass::accent(), "Nach hinten").clicked() {
            if let Some(id) = st.selected_item {
                mv(s, id, false);
            }
        }
        if glass::icon_button(ui, Icon::Gear, false, glass::accent(), "Eigenschaften").clicked() {
            st.focus_tab = Some(Tab::Properties);
        }
    });
}

// ---------------------------------------------------------------- Eigenschaften

fn properties(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let Some(id) = st.selected_item else {
        ui.label(RichText::new("Wähle in der Vorschau oder in „Quellen“ eine Quelle aus.").color(glass::dim()));
        return;
    };
    let item = s.project.read().active_scene().and_then(|sc| sc.items.iter().find(|i| i.id == id).cloned());
    let Some(mut it) = item else {
        st.selected_item = None;
        return;
    };
    let before = serde_json::to_string(&it).unwrap_or_default();
    let (cw, ch) = {
        let p = s.project.read();
        (p.settings.width as f32, p.settings.height as f32)
    };
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal(|ui| {
            icons::show(ui, icons::for_kind(&it.kind), 18.0, glass::accent());
            ui.add(egui::TextEdit::singleline(&mut it.name).desired_width(ui.available_width()));
        });
        ui.add_space(6.0);
        glass::section_label(ui, it.kind.type_name());
        match &mut it.kind {
            SourceKind::Text { text, size, color, shadow } => {
                ui.add(egui::TextEdit::multiline(text).desired_rows(2).desired_width(f32::INFINITY));
                ui.horizontal(|ui| {
                    ui.label("Größe");
                    ui.add(egui::DragValue::new(size).range(8.0..=400.0).suffix(" px"));
                    ui.label("Farbe");
                    ui.color_edit_button_srgba_unmultiplied(color);
                });
                ui.horizontal(|ui| {
                    glass::toggle(ui, shadow);
                    ui.label("Schatten");
                });
            }
            SourceKind::Color { color } => {
                ui.horizontal(|ui| {
                    ui.label("Farbe");
                    ui.color_edit_button_srgba_unmultiplied(color);
                });
            }
            SourceKind::Image { path } => {
                ui.label(RichText::new(path.as_str()).size(11.0).color(glass::dim()));
                if ui.button("Anderes Bild …").clicked() {
                    if let Some(f) = rfd::FileDialog::new().add_filter("Bilder", &["png", "jpg", "jpeg"]).pick_file() {
                        *path = f.to_string_lossy().to_string();
                        it.fit_pending = true;
                    }
                }
            }
            SourceKind::Monitor { index } => {
                ui.label(format!("Bildschirm {index}"));
            }
            SourceKind::Window { title, process } => {
                ui.label(format!("{title}\n{process}"));
            }
            SourceKind::Webcam { name, .. } => {
                ui.label(name.as_str());
            }
            SourceKind::TestPattern => {
                ui.label("Bewegtes Testbild");
            }
        }
        let status = s.slot_status(it.id);
        if !status.is_empty() {
            ui.label(RichText::new(status).color(glass::WARN).size(11.5));
        }
        ui.add_space(8.0);
        glass::section_label(ui, "Position und Größe");
        egui::Grid::new("xform").num_columns(4).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("X");
            ui.add(egui::DragValue::new(&mut it.x).speed(1.0));
            ui.label("Y");
            ui.add(egui::DragValue::new(&mut it.y).speed(1.0));
            ui.end_row();
            ui.label("Breite");
            ui.add(egui::DragValue::new(&mut it.w).speed(1.0).range(1.0..=16384.0));
            ui.label("Höhe");
            ui.add(egui::DragValue::new(&mut it.h).speed(1.0).range(1.0..=16384.0));
            ui.end_row();
        });
        ui.horizontal(|ui| {
            ui.label("Deckkraft");
            let mut pct = it.opacity * 100.0;
            if ui.add(egui::Slider::new(&mut pct, 0.0..=100.0).suffix(" %")).changed() {
                it.opacity = pct / 100.0;
            }
        });
        ui.horizontal(|ui| {
            if ui.button("Einpassen").clicked() {
                let sc = (cw / it.w).min(ch / it.h);
                it.w *= sc;
                it.h *= sc;
                it.x = (cw - it.w) / 2.0;
                it.y = (ch - it.h) / 2.0;
            }
            if ui.button("Strecken").clicked() {
                it.x = 0.0;
                it.y = 0.0;
                it.w = cw;
                it.h = ch;
            }
            if ui.button("Zentrieren").clicked() {
                it.x = ((cw - it.w) / 2.0).round();
                it.y = ((ch - it.h) / 2.0).round();
            }
        });
        if !matches!(it.kind, SourceKind::Color { .. } | SourceKind::Text { .. }) {
            ui.add_space(8.0);
            glass::section_label(ui, "Zuschneiden (Pixel der Quelle)");
            egui::Grid::new("crop").num_columns(4).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Links");
                ui.add(egui::DragValue::new(&mut it.crop.left).range(0.0..=8000.0));
                ui.label("Rechts");
                ui.add(egui::DragValue::new(&mut it.crop.right).range(0.0..=8000.0));
                ui.end_row();
                ui.label("Oben");
                ui.add(egui::DragValue::new(&mut it.crop.top).range(0.0..=8000.0));
                ui.label("Unten");
                ui.add(egui::DragValue::new(&mut it.crop.bottom).range(0.0..=8000.0));
                ui.end_row();
            });
        }
    });
    if serde_json::to_string(&it).unwrap_or_default() != before {
        if let Some(target) = s.project.write().find_item_mut(id) {
            *target = it;
        }
        s.touch();
    }
}

// ---------------------------------------------------------------- Audio-Mixer

fn mixer(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let tracks: Vec<Track> = s.project.read().tracks.clone();
    let (meters, master, errors) = {
        let a = s.audio.lock();
        (a.meters.clone(), a.master, a.device_errors.clone())
    };
    let mut changed: Option<Track> = None;
    let mut remove = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for t in &tracks {
            let mut t2 = t.clone();
            let m = meters.get(&t.id).copied().unwrap_or_default();
            let sel = st.selected_track == Some(t.id);
            let w = ui.available_width();
            glass::card(ui, &st.tex, w, |ui| {
                ui.horizontal(|ui| {
                    let icon = match t.kind {
                        crate::model::TrackKind::Input { .. } => Icon::Mic,
                        crate::model::TrackKind::Desktop { .. } => Icon::Speaker,
                    };
                    icons::show(ui, icon, 16.0, glass::accent());
                    ui.label(RichText::new(&t.name).strong());
                    if t.fx.preset != "Natürlich" && !t.fx.preset.is_empty() {
                        ui.label(RichText::new(&t.fx.preset).size(11.0).color(glass::accent()));
                    }
                    if m.gain_reduction_db > 0.5 {
                        ui.label(RichText::new(format!("Komp −{:.0} dB", m.gain_reduction_db)).size(10.5).color(glass::WARN));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button("⋯", |ui| {
                            ui.label(RichText::new("Gerät").color(glass::dim()).size(11.0));
                            let (devices, current) = match &t2.kind {
                                crate::model::TrackKind::Input { device } => (crate::audio::list_input_devices(), device.clone()),
                                crate::model::TrackKind::Desktop { device } => (crate::audio::list_output_devices(), device.clone()),
                            };
                            let mut pick = |d: Option<String>| match &mut t2.kind {
                                crate::model::TrackKind::Input { device } | crate::model::TrackKind::Desktop { device } => *device = d,
                            };
                            if ui.radio(current.is_none(), "Standardgerät").clicked() {
                                pick(None);
                                ui.close();
                            }
                            for d in devices {
                                if ui.radio(current.as_deref() == Some(d.as_str()), &d).clicked() {
                                    pick(Some(d));
                                    ui.close();
                                }
                            }
                            ui.separator();
                            ui.label(RichText::new("Name").color(glass::dim()).size(11.0));
                            ui.text_edit_singleline(&mut t2.name);
                            if ui.button("Spur entfernen").clicked() {
                                remove = Some(t.id);
                                ui.close();
                            }
                        });
                        if glass::text_round_button(ui, "FX", sel, glass::accent(), "Effekte und Voice-Changer dieser Spur").clicked() {
                            st.selected_track = Some(t.id);
                            s.audio.lock().spectrum_track = t.id;
                            st.focus_tab = Some(Tab::Effects);
                        }
                        if glass::icon_button(ui, Icon::Headphones, t2.monitor, glass::accent(), "Mithören (über den Standardausgang)").clicked() {
                            t2.monitor = !t2.monitor;
                        }
                        if glass::icon_button(ui, if t2.muted { Icon::Muted } else { Icon::Speaker }, t2.muted, glass::REC, "Stummschalten").clicked() {
                            t2.muted = !t2.muted;
                        }
                        ui.label(RichText::new(format!("{:+.1} dB", t2.volume_db)).size(11.5).color(glass::dim()).monospace());
                    });
                });
                glass::fader_meter(ui, &st.tex, &mut t2.volume_db, m.peak, m.rms, t2.muted);
                if let Some(e) = errors.get(&t.id) {
                    ui.horizontal(|ui| {
                        icons::show(ui, Icon::Warn, 14.0, glass::WARN);
                        ui.label(RichText::new(e).size(11.0).color(glass::WARN));
                    });
                }
            });
            ui.add_space(6.0);
            if serde_json::to_string(&t2).ok() != serde_json::to_string(t).ok() {
                changed = Some(t2);
            }
        }
        ui.horizontal(|ui| {
            if glass::button(ui, &st.tex, "+ Mikrofon", None, false, 0.0).clicked() {
                add_track(s, crate::model::TrackKind::Input { device: None }, "Mikrofon");
            }
            if glass::button(ui, &st.tex, "+ Desktop-Audio", None, false, 0.0).clicked() {
                add_track(s, crate::model::TrackKind::Desktop { device: None }, "Desktop-Audio");
            }
        });
        ui.add_space(6.0);
        glass::section_label(ui, "Master");
        let mut zero = 0.0;
        ui.add_enabled_ui(false, |ui| glass::fader_meter(ui, &st.tex, &mut zero, master.peak, master.peak, false));
    });
    if let Some(t) = changed {
        if let Some(x) = s.project.write().tracks.iter_mut().find(|x| x.id == t.id) {
            *x = t;
        }
        s.touch();
    }
    if let Some(id) = remove {
        s.project.write().tracks.retain(|t| t.id != id);
        s.touch();
    }
}

fn add_track(s: &Arc<Shared>, kind: crate::model::TrackKind, name: &str) {
    let mut p = s.project.write();
    let id = p.new_id();
    let n = p.tracks.iter().filter(|t| t.name.starts_with(name)).count();
    let name = if n == 0 { name.to_string() } else { format!("{name} {}", n + 1) };
    p.tracks.push(Track { id, name, kind, volume_db: 0.0, muted: false, monitor: false, fx: Fx::default() });
    drop(p);
    s.touch();
}

// ---------------------------------------------------------------- Effekte

fn effects(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let tracks: Vec<(u64, String)> = s.project.read().tracks.iter().map(|t| (t.id, t.name.clone())).collect();
    if tracks.is_empty() {
        ui.label(RichText::new("Keine Audiospur vorhanden. Lege im Audio-Mixer eine an.").color(glass::dim()));
        return;
    }
    if st.selected_track.is_none_or(|id| !tracks.iter().any(|t| t.0 == id)) {
        st.selected_track = Some(tracks[0].0);
        s.audio.lock().spectrum_track = tracks[0].0;
    }
    let tid = st.selected_track.unwrap();
    let Some(track) = s.project.read().tracks.iter().find(|t| t.id == tid).cloned() else { return };
    let mut fx = track.fx.clone();
    let before = serde_json::to_string(&fx).unwrap_or_default();
    let mut preset_applied = false;

    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Spur").color(glass::dim()));
            egui::ComboBox::from_id_salt("fx-track").selected_text(&track.name).show_ui(ui, |ui| {
                for (id, name) in &tracks {
                    if ui.selectable_label(*id == tid, name).clicked() {
                        st.selected_track = Some(*id);
                        s.audio.lock().spectrum_track = *id;
                    }
                }
            });
            ui.label(RichText::new("Alles wirkt live auf Aufnahme, Stream und Mithören.").size(11.0).color(glass::dim()));
        });
        ui.add_space(4.0);

        // Spektrum
        spectrum(ui, s, &st.tex);
        ui.add_space(8.0);

        glass::section_label(ui, "Voice-Changer");
        ui.horizontal_wrapped(|ui| {
            for p in dsp::PRESETS {
                let active = fx.preset == *p;
                if glass::button(ui, &st.tex, p, Some(glass::accent()), active, 0.0).clicked() {
                    dsp::apply_preset(&mut fx, p);
                    preset_applied = true;
                }
            }
        });
        ui.add_space(10.0);

        let card_w = 232.0;
        let tex = &st.tex;
        let widths: [f32; 7] = [card_w, card_w, card_w, card_w * 2.0 + 10.0, card_w * 2.0 + 10.0, card_w, card_w];
        let origin = ui.cursor().min;
        let total = ui.available_width();
        let (mut x, mut y, mut row_h) = (0.0f32, 0.0f32, 0.0f32);
        for (i, w) in widths.iter().copied().enumerate() {
            let w = w.min(total);
            if x > 0.0 && x + w > total {
                x = 0.0;
                y += row_h + 10.0;
                row_h = 0.0;
            }
            let r = Rect::from_min_size(origin + Vec2::new(x, y), Vec2::new(w, 2000.0));
            let resp = ui
                .scope_builder(egui::UiBuilder::new().max_rect(r), |ui| match i {
                    0 => {
                        glass::card(ui, tex, w, |ui| {
                glass::card_header(ui, "Rauschunterdrückung", Some(&mut fx.denoise));
                ui.label(RichText::new("KI-Filter (RNNoise) gegen Lüfter, Tastatur und Brummen.").size(11.0).color(glass::dim()));
                ui.add_space(4.0);
                glass::card_header(ui, "Noise-Gate", Some(&mut fx.gate.enabled));
                let en = fx.gate.enabled;
                ui.horizontal(|ui| {
                    glass::knob(ui, &mut fx.gate.threshold_db, -80.0, -10.0, -50.0, "Schwelle", |v| format!("{v:.0} dB"), en);
                });
            });
                    }
                    1 => {
                        glass::card(ui, tex, w, |ui| {
                glass::card_header(ui, "Tonhöhe", Some(&mut fx.pitch.enabled));
                let en = fx.pitch.enabled;
                ui.horizontal(|ui| {
                    glass::knob(ui, &mut fx.pitch.semitones, -12.0, 12.0, 0.0, "Halbtöne", |v| format!("{v:+.1}"), en);
                });
                ui.label(RichText::new("Tiefer = Monster, höher = Mickymaus.").size(11.0).color(glass::dim()));
            });
                    }
                    2 => {
                        glass::card(ui, tex, w, |ui| {
                glass::card_header(ui, "Stimm-Charakter", None);
                egui::ComboBox::from_id_salt("character").selected_text(fx.voice.character.label()).show_ui(ui, |ui| {
                    for c in Character::ALL {
                        ui.selectable_value(&mut fx.voice.character, c, c.label());
                    }
                });
                let en = fx.voice.character != Character::Off;
                ui.horizontal(|ui| {
                    glass::knob(ui, &mut fx.voice.amount, 0.0, 1.0, 0.7, "Stärke", |v| format!("{:.0} %", v * 100.0), en);
                });
            });
                    }
                    3 => {
                        glass::card(ui, tex, w, |ui| {
                glass::card_header(ui, "Equalizer", Some(&mut fx.eq.enabled));
                let en = fx.eq.enabled;
                eq_curve(ui, &fx.eq, en);
                ui.horizontal(|ui| {
                    glass::knob(ui, &mut fx.eq.low_cut_hz, 20.0, 400.0, 80.0, "Low-Cut", |v| format!("{v:.0} Hz"), en);
                    glass::knob(ui, &mut fx.eq.low_db, -12.0, 12.0, 0.0, "Bass", |v| format!("{v:+.1} dB"), en);
                    glass::knob(ui, &mut fx.eq.mid_db, -12.0, 12.0, 0.0, "Mitten", |v| format!("{v:+.1} dB"), en);
                    glass::knob(ui, &mut fx.eq.mid_hz, 300.0, 5000.0, 1200.0, "Mitte bei", |v| format!("{v:.0} Hz"), en);
                    glass::knob(ui, &mut fx.eq.high_db, -12.0, 12.0, 0.0, "Höhen", |v| format!("{v:+.1} dB"), en);
                });
            });
                    }
                    4 => {
                        glass::card(ui, tex, w, |ui| {
                glass::card_header(ui, "Kompressor", Some(&mut fx.comp.enabled));
                let en = fx.comp.enabled;
                ui.horizontal(|ui| {
                    glass::knob(ui, &mut fx.comp.threshold_db, -50.0, 0.0, -20.0, "Schwelle", |v| format!("{v:.0} dB"), en);
                    glass::knob(ui, &mut fx.comp.ratio, 1.0, 20.0, 4.0, "Verhältnis", |v| format!("{v:.1}:1"), en);
                    glass::knob(ui, &mut fx.comp.attack_ms, 0.5, 100.0, 5.0, "Attack", |v| format!("{v:.1} ms"), en);
                    glass::knob(ui, &mut fx.comp.release_ms, 20.0, 1000.0, 120.0, "Release", |v| format!("{v:.0} ms"), en);
                    glass::knob(ui, &mut fx.comp.makeup_db, 0.0, 24.0, 4.0, "Aufholen", |v| format!("{v:+.1} dB"), en);
                });
            });
                    }
                    5 => {
                        glass::card(ui, tex, w, |ui| {
                glass::card_header(ui, "Echo", Some(&mut fx.echo.enabled));
                let en = fx.echo.enabled;
                ui.horizontal(|ui| {
                    glass::knob(ui, &mut fx.echo.delay_ms, 40.0, 1200.0, 320.0, "Zeit", |v| format!("{v:.0} ms"), en);
                    glass::knob(ui, &mut fx.echo.feedback, 0.0, 0.9, 0.35, "Wiederh.", |v| format!("{:.0} %", v * 100.0), en);
                    glass::knob(ui, &mut fx.echo.mix, 0.0, 1.0, 0.3, "Anteil", |v| format!("{:.0} %", v * 100.0), en);
                });
            });
                    }
                    6 => {
                        glass::card(ui, tex, w, |ui| {
                glass::card_header(ui, "Hall", Some(&mut fx.reverb.enabled));
                let en = fx.reverb.enabled;
                ui.horizontal(|ui| {
                    glass::knob(ui, &mut fx.reverb.room, 0.0, 1.0, 0.6, "Raum", |v| format!("{:.0} %", v * 100.0), en);
                    glass::knob(ui, &mut fx.reverb.damping, 0.0, 1.0, 0.5, "Dämpfung", |v| format!("{:.0} %", v * 100.0), en);
                    glass::knob(ui, &mut fx.reverb.mix, 0.0, 1.0, 0.25, "Anteil", |v| format!("{:.0} %", v * 100.0), en);
                });
            });
                    }
                    _ => {}
                })
                .response;
            row_h = row_h.max(resp.rect.height());
            x += w + 10.0;
        }
        let used = origin.y + y + row_h - ui.cursor().min.y;
        if used > 0.0 {
            ui.allocate_space(Vec2::new(total, used));
        }
    });

    let after = serde_json::to_string(&fx).unwrap_or_default();
    if after != before {
        if !preset_applied {
            fx.preset = "Eigene".into();
        }
        if let Some(t) = s.project.write().tracks.iter_mut().find(|t| t.id == tid) {
            t.fx = fx;
        }
        s.touch();
    }
}

fn spectrum(ui: &mut Ui, s: &Arc<Shared>, tex: &Textures) {
    let spec = s.audio.lock().spectrum.clone();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 96.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), glass::fg(6));
    let inner = rect.shrink(8.0);
    for db in [-60.0f32, -40.0, -20.0] {
        let y = inner.bottom() - inner.height() * ((db + 80.0) / 80.0);
        p.line_segment([Pos2::new(inner.left(), y), Pos2::new(inner.right(), y)], Stroke::new(1.0, glass::fg(10)));
    }
    if !spec.is_empty() {
        let n = spec.len() as f32;
        let bw = inner.width() / n;
        for (i, v) in spec.iter().enumerate() {
            let t = ((v + 80.0) / 80.0).clamp(0.0, 1.0);
            if t <= 0.0 {
                continue;
            }
            let x = inner.left() + i as f32 * bw;
            let bar = Rect::from_min_max(Pos2::new(x + 1.0, inner.bottom() - inner.height() * t), Pos2::new(x + bw - 1.0, inner.bottom()));
            p.rect_filled(bar, CornerRadius::same(2), glass::fg(70));
            p.rect_filled(Rect::from_min_max(bar.min, Pos2::new(bar.max.x, bar.min.y + 2.0)), CornerRadius::ZERO, glass::fg(200));
        }
    } else {
        p.text(inner.center(), Align2::CENTER_CENTER, "Spektrum erscheint, sobald Ton anliegt", FontId::proportional(12.0), glass::dim());
    }
    for (f, label) in [(100.0, "100"), (1000.0, "1k"), (10000.0, "10k")] {
        let t = (f / 30.0f32).ln() / (18000.0f32 / 30.0).ln();
        p.text(Pos2::new(inner.left() + inner.width() * t, inner.bottom() - 2.0), Align2::CENTER_BOTTOM, label, FontId::proportional(9.5), glass::fg(90));
    }
    glass::rim(p, rect, 12);
    let _ = tex;
}

/// Zeichnet die ungefähre Frequenzkurve des Equalizers.
fn eq_curve(ui: &mut Ui, eq: &crate::model::Eq3, enabled: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 70.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(10), glass::fg(6));
    let mid_y = rect.center().y;
    p.line_segment([Pos2::new(rect.left(), mid_y), Pos2::new(rect.right(), mid_y)], Stroke::new(1.0, glass::fg(18)));
    let n = 120;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let f = 20.0 * (20000.0f32 / 20.0).powf(t);
            let mut db = 0.0;
            // Hochpass (12 dB/Oktave unterhalb)
            if f < eq.low_cut_hz {
                db -= 12.0 * (eq.low_cut_hz / f).log2();
            }
            db += eq.low_db / (1.0 + (f / 180.0).powf(2.0));
            let oct = (f / eq.mid_hz).log2();
            db += eq.mid_db * (-oct * oct * 1.6).exp();
            db += eq.high_db / (1.0 + (6500.0 / f).powf(2.0));
            let y = mid_y - db.clamp(-15.0, 15.0) / 15.0 * (rect.height() / 2.0 - 6.0);
            Pos2::new(rect.left() + t * rect.width(), y)
        })
        .collect();
    let col = if enabled { glass::accent() } else { glass::fg(70) };
    p.add(egui::Shape::line(pts.clone(), Stroke::new(5.0, glass::with_alpha(col, 40))));
    p.add(egui::Shape::line(pts, Stroke::new(2.0, col)));
    glass::rim(p, rect, 10);
}

// ---------------------------------------------------------------- Steuerung

pub fn toggle_recording(s: &Arc<Shared>, st: &mut UiState) {
    let settings = s.project.read().settings.clone();
    let mut o = s.outputs.lock();
    if o.rec.is_some() {
        output::stop_recording(&mut o);
        drop(o);
        st.toast("Aufnahme gespeichert", false);
    } else {
        match output::start_recording(&mut o, &settings) {
            Ok(path) => {
                drop(o);
                st.toast(format!("Aufnahme läuft: {path}"), false);
            }
            Err(e) => {
                drop(o);
                st.toast(e, true);
            }
        }
    }
}

pub fn toggle_stream(s: &Arc<Shared>, st: &mut UiState) {
    let settings = s.project.read().settings.clone();
    let mut o = s.outputs.lock();
    if o.stream.is_some() {
        output::stop_stream(&mut o);
        drop(o);
        st.toast("Stream beendet", false);
    } else {
        let r = output::start_stream(&mut o, &settings);
        drop(o);
        match r {
            Ok(()) => st.toast("Stream startet …", false),
            Err(e) => st.toast(e, true),
        }
    }
}

fn controls(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let (rec, live, rs, ss) = {
        let o = s.outputs.lock();
        let r = o.rec_status.lock().clone();
        let st = o.stream_status.lock().clone();
        (o.rec.is_some(), o.stream.is_some(), r, st)
    };
    let w = ui.available_width();
    ui.vertical_centered_justified(|ui| {
        if glass::button(ui, &st.tex, if rec { "■  Aufnahme beenden" } else { "●  Aufnahme starten" }, Some(glass::REC), rec, w).clicked() {
            toggle_recording(s, st);
        }
        if let Some(e) = &rs.error {
            ui.label(RichText::new(e).size(11.0).color(glass::WARN));
        } else if rec {
            ui.label(RichText::new(&rs.target).size(10.5).color(glass::dim()));
        }
        ui.add_space(4.0);
        if glass::button(ui, &st.tex, if live { "■  Stream beenden" } else { "◉  Stream starten" }, Some(glass::LIVE), live, w).clicked() {
            toggle_stream(s, st);
        }
        if let Some(e) = &ss.error {
            ui.label(RichText::new(e).size(11.0).color(glass::WARN));
        } else if live {
            ui.label(RichText::new(format!("{} · {:.0} kbit/s", ss.target, ss.kbps)).size(10.5).color(glass::dim()));
        }
        ui.add_space(4.0);
        if glass::button(ui, &st.tex, "Einstellungen", None, false, w).clicked() {
            st.settings = Some(s.project.read().settings.clone());
        }
    });
    ui.add_space(8.0);
    let mut p = s.project.write();
    let mut t = p.settings.transition_ms as f32;
    let mut kind = p.settings.transition_kind;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Übergang").color(glass::dim()));
        egui::ComboBox::from_id_salt("trans-kind").selected_text(kind.label()).width(110.0).show_ui(ui, |ui| {
            for k in crate::model::TransitionKind::ALL {
                ui.selectable_value(&mut kind, k, k.label());
            }
        });
    });
    if kind != crate::model::TransitionKind::Cut {
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(60.0);
            ui.add(egui::Slider::new(&mut t, 0.0..=1500.0).suffix(" ms").step_by(50.0));
        });
    }
    if kind != p.settings.transition_kind || t as u32 != p.settings.transition_ms {
        p.settings.transition_kind = kind;
        p.settings.transition_ms = t as u32;
        s.touch();
    }
    drop(p);
    if glass::button(ui, &st.tex, "ON AIR öffnen", None, false, ui.available_width()).on_hover_text("Strg+O").clicked() {
        st.on_air_window = true;
    }
    if ui.link(RichText::new("F9 Aufnahme · F10 Stream · F1 alle Tastenkürzel").size(10.5).color(glass::dim())).clicked() {
        st.show_keys = true;
    }
}

fn stats(ui: &mut Ui, s: &Arc<Shared>) {
    let st = s.stats.lock().clone();
    let mb = memory_stats::memory_stats().map(|m| m.physical_mem as f64 / 1_048_576.0).unwrap_or(0.0);
    let (w, h, fps) = {
        let p = s.project.read();
        (p.settings.width, p.settings.height, p.settings.fps)
    };
    egui::Grid::new("stats").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
        let k = |t: &str| RichText::new(t).color(glass::dim());
        ui.label(k("Arbeitsspeicher"));
        ui.label(RichText::new(format!("{mb:.0} MB")).color(glass::OK));
        ui.end_row();
        ui.label(k("Ausgabe"));
        ui.label(format!("{w}×{h} @ {fps}"));
        ui.end_row();
        ui.label(k("Bilder/s"));
        ui.label(format!("{:.1}", st.fps));
        ui.end_row();
        ui.label(k("Bildaufbau"));
        ui.label(format!("{:.2} ms", st.render_ms));
        ui.end_row();
        ui.label(k("Ausgelassen"));
        ui.label(format!("{}", st.dropped));
        ui.end_row();
    });
    ui.add_space(6.0);
    glass::section_label(ui, "Protokoll");
    egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
        for l in s.log.lock().iter() {
            ui.label(RichText::new(l).size(11.0).color(glass::dim()));
        }
    });
}

/// Nur für Vorführung/Screenshots (KLARSICHT_DEMO): erzeugt Pegel und Spektrum ohne Audiogerät.
pub fn demo_signals(s: &Arc<Shared>) {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f32() % 1000.0).unwrap_or(0.0);
    let ids: Vec<u64> = s.project.read().tracks.iter().map(|t| t.id).collect();
    let mut a = s.audio.lock();
    for (i, id) in ids.iter().enumerate() {
        let v = 0.25 + 0.2 * (t * (2.0 + i as f32)).sin().abs() + 0.1 * (t * 7.3).sin().abs();
        a.meters.insert(*id, crate::shared::Meter { peak: [v * 1.3, v * 1.2], rms: [v, v * 0.92], gain_reduction_db: 0.0 });
        a.device_errors.remove(id);
    }
    a.master.peak = [0.6, 0.55];
    a.spectrum = (0..crate::audio::SPECTRUM_BANDS)
        .map(|b| {
            let x = b as f32 / crate::audio::SPECTRUM_BANDS as f32;
            -20.0 - 40.0 * (x - 0.3).abs() + 8.0 * (t * 3.0 + b as f32 * 0.7).sin()
        })
        .collect();
}

// ---------------------------------------------------------------- Zusammenarbeit

fn collab(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    use crate::net::{Cmd, Mode};
    let v = st.net.view.lock().clone();
    let w = ui.available_width();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        match v.mode {
            Mode::Off | Mode::Connecting => {
                ui.label(RichText::new("Mehrere PCs und Laptops bearbeiten dasselbe Projekt: Szenen wechseln, Quellen verschieben, Szenen verschicken.").size(11.5).color(glass::dim()));
                ui.add_space(4.0);
                egui::Grid::new("collab").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label("Dein Name");
                    ui.add(egui::TextEdit::singleline(&mut st.collab_name).desired_width(f32::INFINITY));
                    ui.end_row();
                    ui.label("Raumcode");
                    ui.add(egui::TextEdit::singleline(&mut st.collab_code).desired_width(f32::INFINITY));
                    ui.end_row();
                });
                ui.add_space(6.0);
                glass::section_label(ui, "Gastgeber sein");
                ui.horizontal(|ui| {
                    ui.label("Port");
                    ui.add(egui::DragValue::new(&mut st.collab_port).range(1024..=65535));
                });
                if glass::button(ui, &st.tex, "Sitzung starten", Some(glass::accent()), true, w).clicked() {
                    st.net.send(Cmd::Host { name: st.collab_name.clone(), code: st.collab_code.trim().to_string(), port: st.collab_port });
                }
                ui.add_space(8.0);
                glass::section_label(ui, "Beitreten");
                ui.add(egui::TextEdit::singleline(&mut st.collab_addr).hint_text("IP-Adresse oder Name, z. B. 192.168.1.20").desired_width(f32::INFINITY));
                let label = if v.mode == Mode::Connecting { "Verbinde …" } else { "Verbinden" };
                if glass::button(ui, &st.tex, label, None, false, w).clicked() && !st.collab_addr.trim().is_empty() {
                    st.net.send(Cmd::Join { name: st.collab_name.clone(), code: st.collab_code.trim().to_string(), addr: st.collab_addr.trim().to_string() });
                }
                ui.label(
                    RichText::new("Beim Beitreten übernimmst du das Projekt des Gastgebers. Dein bisheriges Projekt wird vorher als projekt-sicherung.json gesichert.")
                        .size(10.5)
                        .color(glass::dim()),
                );
            }
            Mode::Hosting | Mode::Connected => {
                if v.mode == Mode::Hosting {
                    ui.label(RichText::new("Du bist Gastgeber").strong());
                    for ip in &v.local_ips {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Adresse").color(glass::dim()));
                            ui.label(RichText::new(format!("{ip}:{}", v.port)).monospace());
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Raumcode").color(glass::dim()));
                        ui.label(RichText::new(&st.collab_code).monospace().strong());
                    });
                } else {
                    ui.label(RichText::new(format!("Verbunden mit {}", v.host_name)).strong());
                }
                ui.add_space(4.0);
                glass::section_label(ui, "Geräte in der Sitzung");
                if v.peers.is_empty() {
                    ui.label(RichText::new("Noch niemand verbunden").color(glass::dim()));
                }
                for p in &v.peers {
                    ui.horizontal(|ui| {
                        icons::show(ui, Icon::Monitor, 14.0, glass::OK);
                        ui.label(p);
                    });
                }
                ui.add_space(6.0);
                let mut live = v.live_sync;
                ui.horizontal(|ui| {
                    if glass::toggle(ui, &mut live).changed() {
                        st.net.view.lock().live_sync = live;
                    }
                    ui.label("Live gemeinsam bearbeiten");
                });
                ui.add_space(6.0);
                if glass::button(ui, &st.tex, "Szenen an alle senden …", None, false, w).clicked() {
                    let mut d = super::dialogs::ShareDialog::new(s);
                    d.to_peers = true;
                    st.share = Some(d);
                }
                if glass::button(ui, &st.tex, "Sitzung beenden", Some(glass::REC), false, w).clicked() {
                    st.net.send(Cmd::Stop);
                }
            }
        }
        if let Some(e) = &v.error {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                icons::show(ui, Icon::Warn, 14.0, glass::WARN);
                ui.label(RichText::new(e).size(11.5).color(glass::WARN));
            });
        }
        ui.add_space(8.0);
        ui.label(
            RichText::new("Übers Internet: beim Gastgeber den Port im Router weiterleiten oder ein VPN wie Tailscale oder ZeroTier nutzen. Die Verbindung ist nicht verschlüsselt, der Raumcode schützt nur vor versehentlichem Beitreten.")
                .size(10.5)
                .color(glass::dim()),
        );
    });
}
