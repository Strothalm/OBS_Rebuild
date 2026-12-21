//! Inhalte der andockbaren Panels.

use super::glass::{self, Textures};
use super::icons::{self, Icon};
use super::{Drag, DragMode, Tab, UiState};
use crate::audio::dsp;
use crate::model::{Character, Fx, SourceKind, Track};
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
    style.tab.tab_body.stroke = Stroke::new(1.0, glass::fg(20));
    style.tab.tab_body.corner_radius = CornerRadius::same(16);
    style.tab.tab_body.inner_margin = Margin::same(10);
    let r = CornerRadius::same(10);
    // Reiter wie kleine Glasplatten: aktiver Reiter heller mit Lichtkante, beim Überfahren leuchtet der Rand.
    style.tab.active.bg_fill = glass::fg(30);
    style.tab.active.outline_color = glass::lerp_color(glass::fg(70), glass::accent(), 0.25);
    style.tab.active.text_color = glass::text();
    style.tab.active.corner_radius = r;
    style.tab.focused = style.tab.active.clone();
    style.tab.focused.bg_fill = glass::with_alpha(glass::accent(), 46);
    style.tab.focused.outline_color = glass::with_alpha(glass::accent(), 150);
    style.tab.active_with_kb_focus = style.tab.active.clone();
    style.tab.focused_with_kb_focus = style.tab.focused.clone();
    style.tab.inactive.bg_fill = Color32::TRANSPARENT;
    style.tab.inactive.outline_color = Color32::TRANSPARENT;
    style.tab.inactive.text_color = glass::dim();
    style.tab.inactive.corner_radius = r;
    style.tab.inactive_with_kb_focus = style.tab.inactive.clone();
    style.tab.hovered = style.tab.inactive.clone();
    style.tab.hovered.bg_fill = glass::fg(18);
    style.tab.hovered.outline_color = glass::lerp_color(glass::fg(60), glass::accent(), 0.4);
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
        // Glanz oben im Panel und eine helle Glaskante (Liquid Glass).
        let body = ui.max_rect().expand(10.0);
        let sheen = Rect::from_min_max(body.min, Pos2::new(body.max.x, body.min.y + body.height().min(120.0)));
        ui.painter().add(
            egui::epaint::RectShape::filled(sheen, CornerRadius { nw: 16, ne: 16, sw: 0, se: 0 }, Color32::from_white_alpha(if glass::is_light() { 90 } else { 150 }))
                .with_texture(self.st.tex.sheen.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))),
        );
        glass::rim(&ui.painter().with_clip_rect(body.expand(1.0)), body, 16);
        match tab {
            Tab::Preview => preview(ui, self.s, self.st),
            Tab::Scenes => scenes(ui, self.s, self.st),
            Tab::Sources => sources(ui, self.s, self.st),
            Tab::Properties => properties(ui, self.s, self.st),
            Tab::Mixer => mixer(ui, self.s, self.st),
            Tab::Effects => effects(ui, self.s, self.st),
            Tab::Controls => {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| controls(ui, self.s, self.st));
            }
            Tab::Stats => stats(ui, self.s),
            Tab::Collab => collab(ui, self.s, self.st),
            Tab::OnAir => super::on_air::show(ui, self.s, self.st),
            Tab::Transitions => transitions(ui, self.s, self.st),
            Tab::Superquelle => super::broadcast::panel(ui, self.s, self.st),
            Tab::Media => media_dock(ui, self.s, self.st),
        }
    }
}

// ---------------------------------------------------------------- Vorschau

fn preview(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let (cw, ch, snap_cfg) = {
        let p = s.project.read();
        (p.settings.width as f32, p.settings.height as f32, p.settings.general.clone())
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
    if resp.hovered() || resp.dragged() {
        st.preview_hovered = true;
    }

    // --- Zoom (nur Ansicht, die Ausgabe bleibt unverändert)
    let fit = (avail.width() / cw).min(avail.height() / ch);
    if resp.hovered() {
        // egui wandelt Strg + Mausrad (und Touchpad-Zoom) in einen Zoomfaktor um.
        let (factor, pos) = ui.input(|i| (i.zoom_delta(), i.pointer.hover_pos()));
        if (factor - 1.0).abs() > 1e-4 {
            let old = st.zoom;
            st.zoom = (st.zoom * factor.powf(0.6)).clamp(1.0, 12.0);
            if let Some(pos) = pos {
                let rel = pos - avail.center() - st.pan;
                st.pan -= rel * (st.zoom / old - 1.0);
            }
        }
    }
    let space = ui.input(|i| i.key_down(egui::Key::Space));
    let panning = resp.dragged_by(egui::PointerButton::Middle) || (resp.dragged_by(egui::PointerButton::Primary) && space);
    if panning {
        st.pan += resp.drag_delta();
    }
    if st.zoom <= 1.0 {
        st.pan = Vec2::ZERO;
    }
    let scale = fit * st.zoom;
    let size = Vec2::new(cw * scale, ch * scale);
    // Beim Zoomen darf das Bild bis an den Rand wandern: so bleibt die Stelle unter der Maus stehen,
    // auch in den Ecken (nicht nur in der Mitte).
    let max_pan = ((size - avail.size()) / 2.0).max(Vec2::ZERO) + if st.zoom > 1.0 { (avail.size() - size).max(Vec2::ZERO) / 2.0 } else { Vec2::ZERO };
    st.pan = st.pan.clamp(-max_pan, max_pan);
    let img_rect = Rect::from_center_size(avail.center() + st.pan, size);
    // Vorschau in genau der angezeigten Größe anfordern (echte Bildschirmpixel), dann ist sie scharf.
    let ppp = ui.ctx().pixels_per_point();
    if st.zoom > 1.01 {
        s.preview_full.store(true, std::sync::atomic::Ordering::Relaxed);
    } else {
        s.preview_full.store(false, std::sync::atomic::Ordering::Relaxed);
        st.want_preview_w = st.want_preview_w.max((size.x * ppp).round() as u32);
    }
    let p = ui.painter().with_clip_rect(avail);
    let p = &p;
    p.add(egui::epaint::Shadow { offset: [0, 12], blur: 34, spread: 0, color: Color32::from_black_alpha(140) }.as_shape(img_rect, CornerRadius::same(4)));
    // Auf ganze Pixel legen, damit nichts verwischt.
    let snapped = Rect::from_min_size((img_rect.min.to_vec2() * ppp).round().to_pos2() / ppp, img_rect.size());
    if let Some(t) = &st.preview_tex {
        p.image(t.id(), snapped, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
    } else {
        p.rect_filled(img_rect, CornerRadius::ZERO, Color32::BLACK);
    }
    p.rect_stroke(img_rect, CornerRadius::ZERO, Stroke::new(1.0, glass::fg(30)), StrokeKind::Outside);

    let to_canvas = |pos: Pos2| Pos2::new((pos.x - img_rect.left()) / scale, (pos.y - img_rect.top()) / scale);
    let to_screen = |x: f32, y: f32| Pos2::new(img_rect.left() + x * scale, img_rect.top() + y * scale);

    let scene = s.project.read().active_scene().cloned().unwrap_or_else(|| crate::model::Scene::new(0, String::new()));
    let items = &scene.items;
    let handle_hit = |r: [f32; 4], pos: Pos2| -> Option<usize> {
        let corners = [to_screen(r[0], r[1]), to_screen(r[0] + r[2], r[1]), to_screen(r[0] + r[2], r[1] + r[3]), to_screen(r[0], r[1] + r[3])];
        corners.iter().position(|c| c.distance(pos) < 10.0)
    };
    // Umriss einer Gruppe (alle sichtbaren Mitglieder).
    let group_rect = |gid: u64| -> Option<[f32; 4]> {
        let m: Vec<&crate::model::Item> = items.iter().filter(|i| i.group == Some(gid)).collect();
        if m.is_empty() {
            return None;
        }
        let x0 = m.iter().map(|i| i.x).fold(f32::MAX, f32::min);
        let y0 = m.iter().map(|i| i.y).fold(f32::MAX, f32::min);
        let x1 = m.iter().map(|i| i.x + i.w).fold(f32::MIN, f32::max);
        let y1 = m.iter().map(|i| i.y + i.h).fold(f32::MIN, f32::max);
        Some([x0, y0, x1 - x0, y1 - y0])
    };
    let hit_at = |c: Pos2| {
        items
            .iter()
            .rev()
            .find(|i| scene.item_visible(i) && !matches!(i.kind, SourceKind::Color { .. }) && c.x >= i.x && c.x <= i.x + i.w && c.y >= i.y && c.y <= i.y + i.h)
            .or_else(|| items.iter().rev().find(|i| scene.item_visible(i) && c.x >= i.x && c.x <= i.x + i.w && c.y >= i.y && c.y <= i.y + i.h && i.w < cw))
            .cloned()
    };

    // --- Auswahl und Ziehen beginnen
    let pan_mode = space || resp.dragged_by(egui::PointerButton::Middle);
    let ctrl = ui.input(|i| i.modifiers.command);
    let preview_locked = s.project.read().settings.general.preview_locked;
    if (resp.drag_started_by(egui::PointerButton::Primary) || resp.clicked()) && !pan_mode {
        if let Some(pos) = resp.interact_pointer_pos() {
            let c = to_canvas(pos);
            // Gesperrte Vorschau: nur auswählen, nicht ziehen.
            let mut started = preview_locked;
            // Ziehen an einer Ecke der ausgewählten Quelle = Größe ändern.
            if let Some(item) = st.selected_item.and_then(|id| items.iter().find(|i| i.id == id)) {
                if !scene.item_locked(item) {
                    if let Some(corner) = handle_hit([item.x, item.y, item.w, item.h], pos) {
                        st.drag = Some(Drag { item: item.id, mode: DragMode::Resize(corner), start_canvas: c, orig: [item.x, item.y, item.w, item.h], members: vec![] });
                        started = true;
                    }
                }
            }
            if !started || preview_locked {
                let hit = hit_at(c);
                match hit {
                    // Klick auf eine Quelle in einer Gruppe wählt die Gruppe (mit Strg die Quelle selbst).
                    Some(i) if i.group.is_some() && !ctrl => {
                        let gid = i.group.unwrap();
                        st.selected_group = Some(gid);
                        st.selected_item = None;
                        let locked = scene.groups.iter().any(|g| g.id == gid && g.locked);
                        if !locked && !preview_locked && resp.drag_started() {
                            let members = items.iter().filter(|m| m.group == Some(gid) && !m.locked).map(|m| (m.id, m.x, m.y)).collect();
                            st.drag = Some(Drag { item: i.id, mode: DragMode::Move, start_canvas: c, orig: [i.x, i.y, i.w, i.h], members });
                        }
                    }
                    Some(i) => {
                        st.selected_item = Some(i.id);
                        st.selected_group = None;
                        if !scene.item_locked(&i) && !preview_locked && resp.drag_started() {
                            st.drag = Some(Drag { item: i.id, mode: DragMode::Move, start_canvas: c, orig: [i.x, i.y, i.w, i.h], members: vec![] });
                        }
                    }
                    None => {
                        st.selected_item = None;
                        st.selected_group = None;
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
            let free = ui.input(|i| i.modifiers.shift);
            let snapping = snap_cfg.snap && !ui.input(|i| i.modifiers.alt);
            let snap = snap_cfg.snap_px / scale;
            // Ziele für das Einrasten: Ränder, Mitte und Kanten anderer Quellen.
            let mut xs: Vec<f32> = vec![];
            let mut ys: Vec<f32> = vec![];
            if snap_cfg.snap_edges {
                xs.extend([0.0, cw]);
                ys.extend([0.0, ch]);
            }
            if snap_cfg.snap_center {
                xs.push(cw / 2.0);
                ys.push(ch / 2.0);
            }
            if snap_cfg.snap_sources {
                let moving: Vec<u64> = if d.members.is_empty() { vec![d.item] } else { d.members.iter().map(|m| m.0).collect() };
                for o in items.iter().filter(|o| !moving.contains(&o.id) && scene.item_visible(o) && o.w < cw) {
                    xs.extend([o.x, o.x + o.w]);
                    ys.extend([o.y, o.y + o.h]);
                }
            }
            let snap_val = |edges: [f32; 3], targets: &[f32]| -> f32 {
                let mut best: Option<f32> = None;
                for e in edges {
                    for t in targets {
                        let dd = t - e;
                        if dd.abs() < snap && best.is_none_or(|b| dd.abs() < b.abs()) {
                            best = Some(dd);
                        }
                    }
                }
                best.unwrap_or(0.0)
            };
            let mut pr = s.project.write();
            match d.mode {
                DragMode::Move if !d.members.is_empty() => {
                    // Ganze Gruppe verschieben.
                    let gid = items.iter().find(|i| i.id == d.item).and_then(|i| i.group);
                    let bounds = gid.and_then(|g| group_rect(g));
                    let (mut ddx, mut ddy) = (dx, dy);
                    if let (true, Some(b)) = (snapping, bounds) {
                        // Bewegung relativ zur Startlage der Gruppe einrasten.
                        let first = items.iter().find(|i| i.id == d.members[0].0);
                        let shift = first.map(|f| (f.x - d.members[0].1, f.y - d.members[0].2)).unwrap_or((0.0, 0.0));
                        let (bx, by) = (b[0] - shift.0 + dx, b[1] - shift.1 + dy);
                        ddx += snap_val([bx, bx + b[2], bx + b[2] / 2.0], &xs);
                        ddy += snap_val([by, by + b[3], by + b[3] / 2.0], &ys);
                    }
                    for (mid, mx, my) in &d.members {
                        if let Some(it) = pr.find_item_mut(*mid) {
                            it.x = (mx + ddx).round();
                            it.y = (my + ddy).round();
                        }
                    }
                }
                DragMode::Move => {
                    if let Some(it) = pr.find_item_mut(d.item) {
                        let mut x = ox + dx;
                        let mut y = oy + dy;
                        if snapping {
                            x += snap_val([x, x + ow, x + ow / 2.0], &xs);
                            y += snap_val([y, y + oh, y + oh / 2.0], &ys);
                        }
                        it.x = x.round();
                        it.y = y.round();
                    }
                }
                DragMode::Resize(corner) => {
                    if let Some(it) = pr.find_item_mut(d.item) {
                        let (ax, ay) = match corner {
                            0 => (ox + ow, oy + oh),
                            1 => (ox, oy + oh),
                            2 => (ox, oy),
                            _ => (ox + ow, oy),
                        };
                        let (mut px, mut py) = (c.x, c.y);
                        if snapping {
                            px += snap_val([px, px, px], &xs);
                            py += snap_val([py, py, py], &ys);
                        }
                        let (mut nw, mut nh) = ((px - ax).abs().max(8.0), (py - ay).abs().max(8.0));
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
                        it.x = if px < ax { ax - nw } else { ax }.round();
                        it.y = if py < ay { ay - nh } else { ay }.round();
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

    // --- Sichere Bereiche (wie OBS: Aktionsbereich 93 %, Titelbereich 90 %, 4:3-Mitte)
    if s.project.read().settings.general.safe_areas {
        let p = ui.painter().with_clip_rect(avail);
        let st_ = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 90));
        for f in [0.035f32, 0.05] {
            let r = Rect::from_min_max(to_screen(cw * f, ch * f), to_screen(cw * (1.0 - f), ch * (1.0 - f)));
            p.rect_stroke(r, CornerRadius::ZERO, st_, StrokeKind::Middle);
        }
        let w43 = ch * 4.0 / 3.0;
        let x0 = (cw - w43) / 2.0;
        if x0 > 0.0 {
            p.line_segment([to_screen(x0, 0.0), to_screen(x0, ch)], st_);
            p.line_segment([to_screen(x0 + w43, 0.0), to_screen(x0 + w43, ch)], st_);
        }
        let c = to_screen(cw / 2.0, ch / 2.0);
        p.line_segment([c - Vec2::new(8.0, 0.0), c + Vec2::new(8.0, 0.0)], st_);
        p.line_segment([c - Vec2::new(0.0, 8.0), c + Vec2::new(0.0, 8.0)], st_);
    }

    // --- Auswahlrahmen
    let painter = ui.painter().with_clip_rect(avail);
    let frame_box = |r: [f32; 4], col: Color32, handles: bool, label: String| {
        let rr = Rect::from_min_max(to_screen(r[0], r[1]), to_screen(r[0] + r[2], r[1] + r[3]));
        painter.rect_stroke(rr, CornerRadius::ZERO, Stroke::new(1.5, col), StrokeKind::Outside);
        if handles {
            for c in [rr.left_top(), rr.right_top(), rr.right_bottom(), rr.left_bottom()] {
                painter.rect_filled(Rect::from_center_size(c, Vec2::splat(9.0)), CornerRadius::same(2), Color32::WHITE);
                painter.rect_stroke(Rect::from_center_size(c, Vec2::splat(9.0)), CornerRadius::same(2), Stroke::new(1.0, col), StrokeKind::Outside);
            }
        }
        let tp = Pos2::new(rr.left(), (rr.top() - 4.0).max(avail.top() + 12.0));
        painter.text(tp, Align2::LEFT_BOTTOM, label, FontId::proportional(11.5), col);
    };
    if let Some(item) = st.selected_item.and_then(|id| items.iter().find(|i| i.id == id)) {
        let locked = scene.item_locked(item);
        let col = if locked { glass::WARN } else { glass::accent() };
        frame_box([item.x, item.y, item.w, item.h], col, !locked, format!("{} · {}×{}", item.name, item.w as i32, item.h as i32));
    } else if let Some(gid) = st.selected_group {
        if let (Some(r), Some(g)) = (group_rect(gid), scene.groups.iter().find(|g| g.id == gid)) {
            frame_box(r, if g.locked { glass::WARN } else { glass::OK }, false, format!("Gruppe „{}“ · Strg+Klick wählt einzelne Quellen", g.name));
        }
    }

    // --- Zoom-Leiste unten rechts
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
                st.zoom = (1.0 / (fit * ppp)).max(1.0);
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
    if panning || space && resp.hovered() {
        ui.ctx().set_cursor_icon(if panning { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
    }

    // --- Rechtsklick: Menü für die Quelle unter dem Mauszeiger oder für die leere Fläche
    if resp.secondary_clicked() {
        st.ctx_item = resp.interact_pointer_pos().map(to_canvas).and_then(hit_at).map(|i| i.id);
    }
    resp.context_menu(|ui| match st.ctx_item {
        Some(id) => super::menus::source_menu(ui, s, st, id),
        None => super::menus::empty_menu(ui, s, st, true),
    });
}

// ---------------------------------------------------------------- Szenen

fn row(ui: &mut Ui, selected: bool, height: f32) -> (Rect, egui::Response) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click_and_drag());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(8), glass::with_alpha(glass::accent(), if glass::is_light() { 60 } else { 70 }));
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(8), glass::fg(14));
    }
    (rect, resp)
}

/// Kleine Plakette rechtsbündig bei `right`; gibt die linke Kante zurück.
fn badge(p: &egui::Painter, right: f32, cy: f32, text: &str, fill: Color32) -> f32 {
    let dark = Color32::from_rgb(14, 18, 14);
    let g = p.layout_no_wrap(text.into(), FontId::proportional(10.5), dark);
    let r = Rect::from_min_size(Pos2::new(right - g.size().x - 10.0, cy - g.size().y / 2.0 - 2.0), g.size() + Vec2::new(10.0, 4.0));
    p.rect_filled(r, CornerRadius::same(5), fill);
    p.galley(r.min + Vec2::new(5.0, 2.0), g, dark);
    r.left()
}

/// Einzeilig, bei Platzmangel mit „…“ gekürzt.
pub(crate) fn truncated(p: &egui::Painter, text: &str, font: FontId, color: Color32, max_w: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping { max_width: max_w, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    p.layout_job(job)
}

fn tag_bar(p: &egui::Painter, rect: Rect, c: Option<[u8; 3]>) {
    if let Some(c) = c {
        let r = Rect::from_min_size(rect.min + Vec2::new(2.0, 6.0), Vec2::new(3.0, rect.height() - 12.0));
        p.rect_filled(r, CornerRadius::same(2), Color32::from_rgb(c[0], c[1], c[2]));
    }
}

fn scenes(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let (list, active, studio): (Vec<crate::model::Scene>, usize, Option<u64>) = {
        let p = s.project.read();
        (p.scenes.clone(), p.active, *s.studio_scene.lock())
    };
    let mut set_active = None;
    let footer = 40.0;
    let area = egui::ScrollArea::vertical().max_height(ui.available_height() - footer).auto_shrink([false, false]).show(ui, |ui| {
        for (i, sc) in list.iter().enumerate() {
            let (rect, resp) = row(ui, i == active, 34.0);
            let p = ui.painter();
            tag_bar(p, rect, sc.color_tag);
            let mut x = rect.right() - 10.0;
            if i < 9 && rect.width() >= 200.0 {
                let k = st.key_label(crate::hotkeys::Action::LiveScene(i as u8));
                if !k.is_empty() {
                    let g = p.text(Pos2::new(x, rect.center().y), Align2::RIGHT_CENTER, k, FontId::proportional(10.5), glass::dim());
                    x = g.left() - 8.0;
                }
            }
            // Kennzeichen als kleine Plaketten mit dunkler Schrift (gut lesbar, auch auf der Markierung).
            let narrow = rect.width() < 230.0;
            if sc.error_screen {
                x = badge(p, x, rect.center().y, if narrow { "Fehler" } else { "Fehlerscreen" }, glass::WARN) - 6.0;
            }
            if Some(sc.id) == studio {
                x = badge(p, x, rect.center().y, "Vorschau", glass::OK) - 6.0;
            } else if sc.transition_override.is_some() {
                icons::paint(p, Rect::from_center_size(Pos2::new(x - 7.0, rect.center().y), Vec2::splat(13.0)), Icon::Transition, glass::dim());
                x -= 20.0;
            }
            // Name zuletzt und auf den freien Platz gekürzt: nichts läuft mehr ineinander.
            let name_left = rect.left() + 14.0;
            let galley = truncated(p, &sc.name, FontId::proportional(13.5), glass::text(), (x - name_left - 4.0).max(10.0));
            p.galley(Pos2::new(name_left, rect.center().y - galley.size().y / 2.0), galley, glass::text());
            if resp.clicked() {
                set_active = Some(i);
            }
            if resp.double_clicked() {
                st.rename = Some(super::menus::Rename { target: super::menus::RenameTarget::Scene(sc.id), text: sc.name.clone() });
            }
            let id = sc.id;
            resp.context_menu(|ui| super::menus::scene_menu(ui, s, st, id));
        }
        // Freie Fläche unter den Einträgen (nur dort, sonst schluckt sie die Klicks auf die Szenen).
        ui.allocate_response(Vec2::new(ui.available_width(), ui.available_height().max(20.0)), Sense::click())
    });
    // Rechtsklick in die freie Fläche der Liste.
    let free = area.inner;
    free.context_menu(|ui| {
        if ui.button("Neue Szene").clicked() {
            add_scene(s);
            ui.close();
        }
    });
    if let Some(i) = set_active {
        super::on_air::cut_to(s, i);
        st.selected_item = None;
        st.selected_group = None;
    }
    let active_id = list.get(active).map(|sc| sc.id);
    ui.horizontal(|ui| {
        if glass::icon_button(ui, Icon::Plus, false, glass::accent(), "Szene hinzufügen").clicked() {
            add_scene(s);
        }
        if glass::icon_button(ui, Icon::Minus, false, glass::REC, "Szene entfernen …").clicked() {
            if let Some(id) = active_id {
                super::actions::delete_scene(s, st, id);
            }
        }
        if glass::icon_button(ui, Icon::Copy, false, glass::accent(), "Szene duplizieren").clicked() {
            if let Some(id) = active_id {
                super::menus::duplicate_scene(s, id);
            }
        }
        if glass::icon_button(ui, Icon::Up, false, glass::accent(), "Nach oben").clicked() {
            if let Some(id) = active_id {
                super::menus::move_scene(s, id, 1);
            }
        }
        if glass::icon_button(ui, Icon::Down, false, glass::accent(), "Nach unten").clicked() {
            if let Some(id) = active_id {
                super::menus::move_scene(s, id, -1);
            }
        }
        let more = glass::icon_button(ui, Icon::Dots, false, glass::accent(), "Weitere Aktionen");
        egui::Popup::menu(&more).show(|ui| {
            if let Some(id) = active_id {
                super::menus::scene_menu(ui, s, st, id);
            }
        });
    });
}

fn add_scene(s: &Arc<Shared>) {
    let mut p = s.project.write();
    let id = p.new_id();
    let mut n = p.scenes.len() + 1;
    while p.scenes.iter().any(|sc| sc.name == format!("Szene {n}")) {
        n += 1;
    }
    p.scenes.push(crate::model::Scene::new(id, format!("Szene {n}")));
    p.active = p.scenes.len() - 1;
    drop(p);
    s.touch();
}

enum Row {
    Group(crate::model::Group),
    Item(crate::model::Item, bool),
}

fn sources(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let scene = s.project.read().active_scene().cloned().unwrap_or_else(|| crate::model::Scene::new(0, String::new()));
    // Liste von vorne (oben) nach hinten (unten), Gruppen an der Stelle ihres vordersten Mitglieds.
    let mut rows: Vec<Row> = vec![];
    let mut shown_groups: Vec<u64> = vec![];
    for it in scene.items.iter().rev() {
        match it.group.and_then(|g| scene.groups.iter().find(|x| x.id == g)) {
            Some(g) => {
                if !shown_groups.contains(&g.id) {
                    shown_groups.push(g.id);
                    rows.push(Row::Group(g.clone()));
                    if !g.collapsed {
                        for m in scene.items.iter().rev().filter(|m| m.group == Some(g.id)) {
                            rows.push(Row::Item(m.clone(), true));
                        }
                    }
                }
            }
            None => rows.push(Row::Item(it.clone(), false)),
        }
    }
    for g in scene.groups.iter().filter(|g| !shown_groups.contains(&g.id)) {
        rows.push(Row::Group(g.clone()));
    }

    let footer = 40.0;
    let mut toggle_vis = None;
    let mut toggle_lock = None;
    let mut group_action: Option<(u64, u8)> = None; // 0 = sichtbar, 1 = Sperre, 2 = auf/zu
    let area = egui::ScrollArea::vertical().max_height(ui.available_height() - footer).auto_shrink([false, false]).show(ui, |ui| {
        if rows.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("Noch keine Quellen. Mit + oder Rechtsklick fügst du Bildschirm, Fenster, Kamera, Bild oder Text hinzu.").color(glass::dim()));
        }
        for r in &rows {
            match r {
                Row::Group(g) => {
                    let sel = st.selected_group == Some(g.id) && st.selected_item.is_none();
                    let (rect, resp) = row(ui, sel, 32.0);
                    let p = ui.painter();
                    let col = if g.visible { glass::text() } else { glass::dim() };
                    let arrow = Rect::from_center_size(Pos2::new(rect.left() + 11.0, rect.center().y), Vec2::splat(12.0));
                    icons::paint(p, arrow, if g.collapsed { Icon::ChevronRight } else { Icon::Chevron }, glass::dim());
                    icons::paint(p, Rect::from_center_size(Pos2::new(rect.left() + 30.0, rect.center().y), Vec2::splat(16.0)), Icon::Group, glass::OK);
                    { let gl = truncated(p, &g.name, FontId::proportional(13.0), col, (rect.width() - 46.0 - 62.0).max(10.0)); p.galley(Pos2::new(rect.left() + 46.0, rect.center().y - gl.size().y / 2.0), gl, col); }
                    let eye = Rect::from_center_size(Pos2::new(rect.right() - 18.0, rect.center().y), Vec2::splat(22.0));
                    let lock = Rect::from_center_size(Pos2::new(rect.right() - 44.0, rect.center().y), Vec2::splat(22.0));
                    icons::paint(p, eye.shrink(3.0), if g.visible { Icon::Eye } else { Icon::EyeOff }, col);
                    icons::paint(p, lock.shrink(4.0), if g.locked { Icon::Lock } else { Icon::Unlock }, if g.locked { glass::WARN } else { glass::fg(70) });
                    if resp.clicked() {
                        let pos = resp.interact_pointer_pos().unwrap_or_default();
                        if eye.contains(pos) {
                            group_action = Some((g.id, 0));
                        } else if lock.contains(pos) {
                            group_action = Some((g.id, 1));
                        } else if arrow.expand(6.0).contains(pos) {
                            group_action = Some((g.id, 2));
                        } else {
                            st.selected_group = Some(g.id);
                            st.selected_item = None;
                        }
                    }
                    if resp.double_clicked() {
                        st.rename = Some(super::menus::Rename { target: super::menus::RenameTarget::Group(g.id), text: g.name.clone() });
                    }
                    let gid = g.id;
                    resp.context_menu(|ui| super::menus::group_menu(ui, s, st, gid));
                }
                Row::Item(it, nested) => {
                    let sel = st.selected_item == Some(it.id);
                    let (rect, resp) = row(ui, sel, 38.0);
                    let p = ui.painter();
                    tag_bar(p, rect, it.color_tag);
                    let indent = if *nested { 20.0 } else { 0.0 };
                    let visible = scene.item_visible(it);
                    let col = if visible { glass::text() } else { glass::dim() };
                    icons::paint(p, Rect::from_center_size(Pos2::new(rect.left() + 17.0 + indent, rect.center().y), Vec2::splat(16.0)), icons::for_kind(&it.kind), glass::accent());
                    { let gl = truncated(p, &it.name, FontId::proportional(13.0), col, (rect.width() - 32.0 - indent - 62.0).max(10.0)); p.galley(Pos2::new(rect.left() + 32.0 + indent, rect.center().y - 6.0 - gl.size().y / 2.0), gl, col); }
                    let status = s.slot_status(it.id);
                    let mut sub = if status.is_empty() { it.kind.type_name().to_string() } else { status };
                    if !it.filters.is_empty() {
                        sub.push_str(&format!(" · {} Filter", it.filters.len()));
                    }
                    { let gl = truncated(p, &sub, FontId::proportional(10.5), glass::dim(), (rect.width() - 32.0 - indent - 62.0).max(10.0)); p.galley(Pos2::new(rect.left() + 32.0 + indent, rect.center().y + 8.0 - gl.size().y / 2.0), gl, glass::dim()); }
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
                            st.selected_group = it.group;
                        }
                    }
                    if resp.double_clicked() {
                        super::props_window::open(s, st, it.id, false);
                    }
                    let id = it.id;
                    resp.context_menu(|ui| super::menus::source_menu(ui, s, st, id));
                }
            }
        }
        // Freie Fläche unter den Einträgen (nur dort, sonst schluckt sie die Klicks auf die Quellen).
        ui.allocate_response(Vec2::new(ui.available_width(), ui.available_height().max(20.0)), Sense::click())
    });
    let free = area.inner;
    if free.clicked() {
        st.selected_item = None;
        st.selected_group = None;
    }
    free.context_menu(|ui| super::menus::empty_menu(ui, s, st, false));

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
    if let Some((gid, what)) = group_action {
        super::menus::edit_group(s, gid, |g| match what {
            0 => g.visible = !g.visible,
            1 => g.locked = !g.locked,
            _ => g.collapsed = !g.collapsed,
        });
    }
    ui.horizontal(|ui| {
        let add = glass::icon_button(ui, Icon::Plus, false, glass::accent(), "Quelle hinzufügen");
        egui::Popup::menu(&add).show(|ui| {
            super::dialogs::add_menu(ui, st);
            ui.separator();
            if ui.button("Neue Gruppe").clicked() {
                super::menus::new_group(s, st, st.selected_item);
                ui.close();
            }
        });
        if glass::icon_button(ui, Icon::Minus, false, glass::REC, "Ausgewählte Quelle entfernen …").clicked() {
            if let Some(id) = st.selected_item {
                super::actions::delete_items(s, st, vec![id]);
            }
        }
        if glass::icon_button(ui, Icon::Up, false, glass::accent(), "Nach vorne").clicked() {
            if let Some(id) = st.selected_item {
                super::menus::reorder(s, id, 1);
            }
        }
        if glass::icon_button(ui, Icon::Down, false, glass::accent(), "Nach hinten").clicked() {
            if let Some(id) = st.selected_item {
                super::menus::reorder(s, id, -1);
            }
        }
        if glass::icon_button(ui, Icon::Filter, false, glass::accent(), "Filter").clicked() {
            st.filters_for = st.selected_item;
        }
        if glass::icon_button(ui, Icon::Gear, false, glass::accent(), "Eigenschaften").clicked() {
            st.focus_tab = Some(Tab::Properties);
        }
    });
}

// ---------------------------------------------------------------- Mediensteuerung

/// Alle Medien, Diashows und Countdowns der Live-Szene mit Steuerknöpfen (wie das Dock in OBS).
fn media_dock(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let list: Vec<(String, SourceKind)> = {
        let p = s.project.read();
        let Some(sc) = p.active_scene() else { return };
        sc.items
            .iter()
            .filter(|i| matches!(i.kind, SourceKind::Media(_) | SourceKind::Slideshow(_) | SourceKind::Clock(_)))
            .map(|i| (i.name.clone(), i.kind.clone()))
            .collect()
    };
    if list.is_empty() {
        ui.label(RichText::new("In der Live-Szene gibt es keine Medienquelle, Diashow oder Uhr.").color(glass::dim()));
        return;
    }
    let _ = st;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for (name, kind) in list {
            let Some(uid) = kind.uid() else { continue };
            ui.horizontal(|ui| {
                icons::show(ui, icons::for_kind(&kind), 14.0, glass::accent());
                ui.label(RichText::new(name).strong());
            });
            super::source_props::media_controls(ui, uid, &kind);
            ui.separator();
        }
    });
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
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
        if super::source_props::kind_properties(ui, s, st, &mut it.kind) {
            it.fit_pending = true;
        }
        let status = s.slot_status(it.id);
        if !status.is_empty() {
            ui.label(RichText::new(status).color(glass::WARN).size(11.5));
        }
        if it.kind.audio_only() {
            return;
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
        if !matches!(it.kind, SourceKind::Color { .. } | SourceKind::Text { .. } | SourceKind::Clock(_)) {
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
        properties_extra(ui, &mut it, st);
    });
    if serde_json::to_string(&it).unwrap_or_default() != before {
        if let Some(target) = s.project.write().find_item_mut(id) {
            *target = it;
        }
        s.touch();
    }
}

// ---------------------------------------------------------------- Audio-Mixer

#[derive(Clone, Copy, PartialEq)]
enum Monitoring {
    Off,
    Only,
    Both,
}

/// Erweiterte Audioeigenschaften einer Spur wie in OBS (Balance, Versatz, Mithören, Spuren, Push-to-talk).
pub(crate) fn advanced_audio(ui: &mut Ui, t: &mut Track) {
    ui.set_min_width(300.0);
    egui::Grid::new(("adv-audio", t.id)).num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
        ui.label("Lautstärke");
        ui.add(egui::DragValue::new(&mut t.volume_db).range(-60.0..=26.0).speed(0.2).suffix(" dB"));
        ui.end_row();
        ui.label("Mono");
        glass::toggle(ui, &mut t.mono);
        ui.end_row();
        ui.label("Balance");
        ui.horizontal(|ui| {
            let label = if t.balance.abs() < 0.01 { "Mitte".to_string() } else if t.balance < 0.0 { format!("L {:.0} %", -t.balance * 100.0) } else { format!("R {:.0} %", t.balance * 100.0) };
            ui.add(egui::Slider::new(&mut t.balance, -1.0..=1.0).show_value(false).text(label));
            if ui.small_button("Mitte").clicked() {
                t.balance = 0.0;
            }
        });
        ui.end_row();
        ui.label("Sync-Versatz");
        ui.add(egui::DragValue::new(&mut t.sync_ms).range(0..=20_000).speed(5.0).suffix(" ms")).on_hover_text("Ton später abspielen, damit er zum Bild passt (z. B. Kamera mit Verzögerung).");
        ui.end_row();
        ui.label("Mithören");
        let mut m = if t.monitor_only { Monitoring::Only } else if t.monitor { Monitoring::Both } else { Monitoring::Off };
        egui::ComboBox::from_id_salt(("mon", t.id))
            .selected_text(match m {
                Monitoring::Off => "Aus",
                Monitoring::Only => "Nur mithören (Ausgabe stumm)",
                Monitoring::Both => "Mithören und ausgeben",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut m, Monitoring::Off, "Aus");
                ui.selectable_value(&mut m, Monitoring::Only, "Nur mithören (Ausgabe stumm)");
                ui.selectable_value(&mut m, Monitoring::Both, "Mithören und ausgeben");
            });
        t.monitor = m == Monitoring::Both;
        t.monitor_only = m == Monitoring::Only;
        ui.end_row();
        ui.label("Aufnahmespuren");
        ui.horizontal(|ui| {
            for i in 0..6u8 {
                let mut on = t.rec_tracks & (1 << i) != 0;
                if ui.checkbox(&mut on, format!("{}", i + 1)).changed() {
                    if on {
                        t.rec_tracks |= 1 << i;
                    } else {
                        t.rec_tracks &= !(1 << i);
                    }
                }
            }
        });
        ui.end_row();
        ui.label("Push-to-talk");
        glass::toggle(ui, &mut t.push_to_talk);
        ui.end_row();
        ui.label("Push-to-mute");
        glass::toggle(ui, &mut t.push_to_mute);
        ui.end_row();
        if t.push_to_talk || t.push_to_mute {
            ui.label("Verzögerung");
            ui.add(egui::DragValue::new(&mut t.ptt_delay_ms).range(0..=5000).speed(10.0).suffix(" ms"));
            ui.end_row();
        }
    });
    if t.push_to_talk || t.push_to_mute {
        ui.label(RichText::new("Tasten unter Einstellungen → Hotkeys („Push-to-talk“, „Push-to-mute“).").size(10.5).color(glass::dim()));
    }
}

fn mixer(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let tracks: Vec<Track> = s.project.read().tracks.clone();
    let (meters, master, errors) = {
        let a = s.audio.lock();
        (a.meters.clone(), a.master, a.device_errors.clone())
    };
    let mut changed: Option<Track> = None;
    let mut remove = None;
    let vertical = st.mixer_layout == crate::model::MixerLayout::Vertical;

    let track_menu = |ui: &mut Ui, t: &Track, t2: &mut Track, remove: &mut Option<u64>| {
        ui.set_min_width(220.0);
        ui.label(RichText::new("Gerät").color(glass::dim()).size(11.0));
        let bound = t2.source_uid.is_some();
        let (devices, current) = match &t2.kind {
            _ if bound => {
                ui.label(RichText::new("Gehört zu einer Quelle in einer Szene: nur hörbar, wenn die Szene live ist. Gerät und Datei in den Eigenschaften der Quelle.").size(11.0).color(glass::dim()));
                (vec![], Some(String::new()))
            }
            crate::model::TrackKind::Input { device } => (crate::audio::list_input_devices(), device.clone()),
            crate::model::TrackKind::Desktop { device } => (crate::audio::list_desktop_devices(), device.clone()),
            crate::model::TrackKind::Network { host, feed, .. } => {
                ui.label(RichText::new(format!("{feed} von {host}")).size(12.0));
                (vec![], Some(String::new()))
            }
            crate::model::TrackKind::Media { .. } => (vec![], Some(String::new())),
            crate::model::TrackKind::App { exe } => {
                ui.label(RichText::new(format!("Programm: {exe}")).size(12.0));
                (vec![], Some(String::new()))
            }
        };
        let is_net = bound || matches!(t2.kind, crate::model::TrackKind::Network { .. } | crate::model::TrackKind::Media { .. } | crate::model::TrackKind::App { .. });
        let mut pick = |d: Option<String>| match &mut t2.kind {
            crate::model::TrackKind::Input { device } | crate::model::TrackKind::Desktop { device } => *device = d,
            crate::model::TrackKind::Network { .. } | crate::model::TrackKind::Media { .. } | crate::model::TrackKind::App { .. } => {}
        };
        if !is_net && ui.radio(current.is_none(), "Standardgerät").clicked() {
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
        ui.separator();
        if ui.button("Lautstärke auf 0 dB").clicked() {
            t2.volume_db = 0.0;
            ui.close();
        }
        ui.menu_button("Erweiterte Audioeigenschaften", |ui| advanced_audio(ui, t2));
        if ui.button("Spur entfernen").clicked() {
            *remove = Some(t.id);
            ui.close();
        }
    };

    let add_buttons = |ui: &mut Ui, st: &UiState| {
        if glass::button(ui, &st.tex, "+ Mikrofon", None, false, 0.0).clicked() {
            add_track(s, crate::model::TrackKind::Input { device: None }, "Mikrofon");
        }
        // iPadOS gibt den Ton anderer Apps nicht heraus: dort nur Mikrofone.
        if cfg!(target_os = "ios") {
            return;
        }
        if glass::button(ui, &st.tex, "+ Desktop-Audio", None, false, 0.0).clicked() {
            add_track(s, crate::model::TrackKind::Desktop { device: None }, "Desktop-Audio");
        }
        let app = glass::button(ui, &st.tex, "+ Anwendung", None, false, 0.0).on_hover_text("Ton nur eines Programms, z. B. Discord (Windows 11)");
        egui::Popup::menu(&app).show(|ui| {
            ui.set_min_width(220.0);
            ui.label(RichText::new("Ton dieses Programms aufnehmen:").size(11.0).color(glass::dim()));
            let list = crate::audio::app_capture::list_programs();
            if list.is_empty() {
                ui.label(RichText::new("Keine Programme gefunden (nur unter Windows)").color(glass::WARN));
            }
            for p in list {
                if ui.button(&p).clicked() {
                    let name = p.trim_end_matches(".exe").trim_end_matches(".EXE").to_string();
                    add_track(s, crate::model::TrackKind::App { exe: p }, &name);
                    ui.close();
                }
            }
        });
    };

    if vertical {
        egui::ScrollArea::horizontal().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let h = ui.available_height().max(180.0);
                for t in &tracks {
                    let mut t2 = t.clone();
                    let m = meters.get(&t.id).copied().unwrap_or_default();
                    let sel = st.selected_track == Some(t.id);
                    ui.vertical(|ui| {
                        ui.set_width(92.0);
                        ui.set_height(h);
                        let icon = match t.kind {
                            crate::model::TrackKind::Input { .. } => Icon::Mic,
                            crate::model::TrackKind::Desktop { .. } => Icon::Speaker,
                            crate::model::TrackKind::Network { .. } => Icon::Link,
                            crate::model::TrackKind::Media { .. } => Icon::Film,
                            crate::model::TrackKind::App { .. } => Icon::Window,
                        };
                        ui.horizontal(|ui| {
                            icons::show(ui, icon, 14.0, glass::accent());
                            ui.add(egui::Label::new(RichText::new(&t.name).strong().size(12.0)).truncate());
                        });
                        let db_txt = if t2.muted { "stumm".to_string() } else { format!("{:+.1} dB", t2.volume_db) };
                        ui.label(RichText::new(db_txt).size(11.0).monospace().color(if t2.muted { glass::REC } else { glass::dim() }));
                        let meter_h = (h - 118.0).max(80.0);
                        glass::fader_meter_v(ui, &mut t2.volume_db, m.peak, m.rms, t2.muted, meter_h);
                        if m.gain_reduction_db > 0.5 {
                            ui.label(RichText::new(format!("Komp −{:.0}", m.gain_reduction_db)).size(10.0).color(glass::WARN));
                        }
                        if let Some(e) = errors.get(&t.id) {
                            icons::show(ui, Icon::Warn, 14.0, glass::WARN).on_hover_text(e.as_str());
                        }
                        ui.horizontal(|ui| {
                            if glass::icon_button(ui, if t2.muted { Icon::Muted } else { Icon::Speaker }, t2.muted, glass::REC, "Stummschalten").clicked() {
                                t2.muted = !t2.muted;
                            }
                            if glass::icon_button(ui, Icon::Headphones, t2.monitor, glass::accent(), "Mithören").clicked() {
                                t2.monitor = !t2.monitor;
                            }
                        });
                        ui.horizontal(|ui| {
                            if glass::text_round_button(ui, "FX", sel, glass::accent(), "Effekte und Voice-Changer").clicked() {
                                st.selected_track = Some(t.id);
                                s.audio.lock().spectrum_track = t.id;
                                st.focus_tab = Some(Tab::Effects);
                            }
                            let more = glass::icon_button(ui, Icon::Dots, false, glass::accent(), "Gerät, Name, Entfernen");
                            egui::Popup::menu(&more).show(|ui| track_menu(ui, t, &mut t2, &mut remove));
                        });
                    });
                    ui.separator();
                    if serde_json::to_string(&t2).ok() != serde_json::to_string(t).ok() {
                        changed = Some(t2);
                    }
                }
                // Master
                ui.vertical(|ui| {
                    ui.set_width(70.0);
                    ui.label(RichText::new("Master").strong().size(12.0));
                    ui.label(RichText::new("Summe").size(11.0).color(glass::dim()));
                    let mut zero = 0.0;
                    let meter_h = (h - 118.0).max(80.0);
                    ui.add_enabled_ui(false, |ui| glass::fader_meter_v(ui, &mut zero, master.peak, master.peak, false, meter_h));
                });
                ui.separator();
                ui.vertical(|ui| {
                    add_buttons(ui, st);
                });
            });
        });
    } else {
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
                            crate::model::TrackKind::Network { .. } => Icon::Link,
                            crate::model::TrackKind::Media { .. } => Icon::Film,
                            crate::model::TrackKind::App { .. } => Icon::Window,
                        };
                        icons::show(ui, icon, 16.0, glass::accent());
                        ui.label(RichText::new(&t.name).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let more = glass::icon_button(ui, Icon::Dots, false, glass::accent(), "Gerät, Name, Entfernen");
                            egui::Popup::menu(&more).show(|ui| track_menu(ui, t, &mut t2, &mut remove));
                            if glass::text_round_button(ui, "FX", sel, glass::accent(), "Effekte und Voice-Changer").clicked() {
                                st.selected_track = Some(t.id);
                                s.audio.lock().spectrum_track = t.id;
                                st.focus_tab = Some(Tab::Effects);
                            }
                            if glass::icon_button(ui, Icon::Headphones, t2.monitor, glass::accent(), "Mithören").clicked() {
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
            ui.horizontal(|ui| add_buttons(ui, st));
            ui.add_space(6.0);
            glass::section_label(ui, "Master");
            let mut zero = 0.0;
            ui.add_enabled_ui(false, |ui| glass::fader_meter(ui, &st.tex, &mut zero, master.peak, master.peak, false));
        });
    }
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
    p.tracks.push(Track { id, name, kind, volume_db: 0.0, muted: false, monitor: false, fx: Fx::default(), ..Track::blank() });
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
                ui.separator();
                glass::card_header(ui, "Ducking (Sidechain)", Some(&mut fx.duck.enabled));
                let en = fx.duck.enabled;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Leiser, wenn diese Spur spricht:").size(11.5).color(glass::dim()));
                    let cur = fx.duck.source.and_then(|id| tracks.iter().find(|t| t.0 == id)).map(|t| t.1.clone()).unwrap_or("– wählen –".into());
                    egui::ComboBox::from_id_salt("duck-src").selected_text(cur).show_ui(ui, |ui| {
                        for (id, name) in &tracks {
                            if ui.selectable_label(fx.duck.source == Some(*id), name).clicked() {
                                fx.duck.source = Some(*id);
                            }
                        }
                    });
                });
                ui.horizontal(|ui| {
                    glass::knob(ui, &mut fx.duck.threshold_db, -60.0, 0.0, -35.0, "Schwelle", |v| format!("{v:.0} dB"), en);
                    glass::knob(ui, &mut fx.duck.amount_db, -40.0, 0.0, -15.0, "Absenken", |v| format!("{v:.0} dB"), en);
                    glass::knob(ui, &mut fx.duck.attack_ms, 1.0, 500.0, 30.0, "Attack", |v| format!("{v:.0} ms"), en);
                    glass::knob(ui, &mut fx.duck.release_ms, 50.0, 3000.0, 600.0, "Release", |v| format!("{v:.0} ms"), en);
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

fn controls(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    let (rec, live, rs, ss, paused, replay) = {
        let o = s.outputs.lock();
        let r = o.rec_status.lock().clone();
        let st = o.stream_status.lock().clone();
        (o.rec.is_some(), o.stream.is_some(), r, st, o.rec_paused, o.replay.is_some())
    };
    let w = ui.available_width();
    ui.vertical_centered_justified(|ui| {
        if glass::button(ui, &st.tex, if rec { "■  Aufnahme beenden" } else { "●  Aufnahme starten" }, Some(glass::REC), rec, w).clicked() {
            super::actions::toggle_recording(s, st);
        }
        if let Some(e) = &rs.error {
            ui.label(RichText::new(e).size(11.0).color(glass::WARN));
        } else if rec {
            ui.label(RichText::new(if paused { format!("PAUSIERT · {}", rs.target) } else { rs.target.clone() }).size(10.5).color(if paused { glass::WARN } else { glass::dim() }));
        }
        if rec && glass::button(ui, &st.tex, if paused { "▶  Aufnahme fortsetzen" } else { "❚❚  Aufnahme pausieren" }, None, paused, w).clicked() {
            super::actions::toggle_pause(s, st);
        }
        ui.add_space(4.0);
        if glass::button(ui, &st.tex, if live { "■  Stream beenden" } else { "◉  Stream starten" }, Some(glass::LIVE), live, w).clicked() {
            super::actions::toggle_stream(s, st);
        }
        if let Some(e) = &ss.error {
            ui.label(RichText::new(e).size(11.0).color(glass::WARN));
        } else if live {
            ui.label(RichText::new(format!("{} · {:.0} kbit/s", ss.target, ss.kbps)).size(10.5).color(glass::dim()));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let half = ((w - ui.spacing().item_spacing.x) / 2.0 - 1.0).max(60.0);
            if glass::button(ui, &st.tex, if replay { "Replay stoppen" } else { "Replay starten" }, None, replay, half).on_hover_text("Hält die letzten Sekunden bereit (Einstellungen → Ausgabe). Mit „Speichern“ bzw. F8 als Datei sichern.").clicked() {
                let set = s.project.read().settings.clone();
                let mut o = s.outputs.lock();
                if replay {
                    crate::output::stop_replay(&mut o);
                } else if let Err(e) = crate::output::start_replay(&mut o, &set) {
                    drop(o);
                    st.toast(e, true);
                }
            }
            if glass::button(ui, &st.tex, "Replay sichern", Some(glass::accent()), false, half).on_hover_text("Letzte Sekunden speichern (F8)").clicked() {
                super::actions::save_replay(s, st);
            }
        });
        ui.add_space(4.0);
        if glass::button(ui, &st.tex, "Einstellungen", None, false, w).clicked() {
            st.settings = Some(s.project.read().settings.clone());
        }
    });
    ui.add_space(8.0);
    let (list, cur) = {
        let p = s.project.read();
        (p.settings.transitions.clone(), p.settings.current_transition)
    };
    let mut pick = cur;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Übergang").color(glass::dim()));
        let name = list.iter().find(|t| t.id == cur).map(|t| t.name.clone()).unwrap_or_default();
        egui::ComboBox::from_id_salt("trans-pick").selected_text(name).width(140.0).show_ui(ui, |ui| {
            for t in &list {
                ui.selectable_value(&mut pick, t.id, &t.name);
            }
        });
        if glass::icon_button(ui, Icon::Gear, false, glass::accent(), "Übergänge verwalten").clicked() {
            st.focus_tab = Some(Tab::Transitions);
        }
    });
    if pick != cur {
        s.project.write().settings.current_transition = pick;
        s.touch();
    }
    if let Some(mut t) = list.iter().find(|t| t.id == pick).cloned() {
        if t.kind != crate::model::TransitionKind::Cut {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Dauer").color(glass::dim()));
                if ui.add(egui::DragValue::new(&mut t.duration_ms).range(50..=5000).speed(10).suffix(" ms")).changed() {
                    if let Some(x) = s.project.write().settings.transitions.iter_mut().find(|x| x.id == t.id) {
                        x.duration_ms = t.duration_ms;
                    }
                    s.touch();
                }
            });
        }
    }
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
                            let (addr, nic) = ip.split_once(' ').unwrap_or((ip.as_str(), ""));
                            ui.label(RichText::new(format!("{addr}:{}", v.port)).monospace());
                            ui.label(RichText::new(nic).size(11.0).color(glass::dim()));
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

// ---------------------------------------------------------------- Übergänge

fn transitions(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState) {
    use crate::model::{Direction, Transition, TransitionKind};
    let (mut list, mut current) = {
        let p = s.project.read();
        (p.settings.transitions.clone(), p.settings.current_transition)
    };
    let before = (list.clone(), current);
    if st.selected_transition_edit.is_none_or(|id| !list.iter().any(|t| t.id == id)) {
        st.selected_transition_edit = Some(current);
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        glass::section_label(ui, "Übergänge");
        for t in &list {
            let sel = st.selected_transition_edit == Some(t.id);
            let (rect, resp) = row(ui, sel, 32.0);
            let p = ui.painter();
            let is_cur = t.id == current;
            icons::paint(p, Rect::from_center_size(Pos2::new(rect.left() + 14.0, rect.center().y), Vec2::splat(14.0)), if is_cur { Icon::Check } else { Icon::Transition }, if is_cur { glass::OK } else { glass::dim() });
            let info = if t.kind == TransitionKind::Cut { "sofort".to_string() } else { format!("{} ms", t.duration_ms) };
            let ig = p.text(Pos2::new(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, info, FontId::proportional(11.0), glass::dim());
            let gl = truncated(p, &t.name, FontId::proportional(13.0), glass::text(), (ig.left() - rect.left() - 38.0).max(10.0));
            p.galley(Pos2::new(rect.left() + 30.0, rect.center().y - gl.size().y / 2.0), gl, glass::text());
            if resp.clicked() {
                st.selected_transition_edit = Some(t.id);
            }
            if resp.double_clicked() {
                current = t.id;
            }
            let tid = t.id;
            resp.context_menu(|ui| {
                if ui.button("Als aktuellen Übergang verwenden").clicked() {
                    current = tid;
                    ui.close();
                }
            });
        }
        ui.horizontal(|ui| {
            let add = glass::icon_button(ui, Icon::Plus, false, glass::accent(), "Eigenen Übergang anlegen");
            egui::Popup::menu(&add).show(|ui| {
                for k in TransitionKind::ALL {
                    if ui.button(k.label()).clicked() {
                        let id = s.project.write().new_id();
                        let n = list.iter().filter(|t| t.kind == k).count() + 1;
                        list.push(Transition {
                            id,
                            name: if n == 1 { k.label().into() } else { format!("{} {n}", k.label()) },
                            kind: k,
                            duration_ms: if k == TransitionKind::Cut { 0 } else { 500 },
                            direction: Direction::Left,
                            color: [0, 0, 0],
                            softness: 0.15,
                            luma: Default::default(),
                            luma_image: String::new(),
                            invert: false,
                            stinger: String::new(),
                            stinger_point_ms: 0,
                        });
                        st.selected_transition_edit = Some(id);
                        ui.close();
                    }
                }
            });
            if glass::icon_button(ui, Icon::Minus, false, glass::REC, "Übergang entfernen").clicked() && list.len() > 1 {
                if let Some(id) = st.selected_transition_edit {
                    list.retain(|t| t.id != id);
                    if current == id {
                        current = list[0].id;
                    }
                }
            }
            if glass::icon_button(ui, Icon::Copy, false, glass::accent(), "Duplizieren").clicked() {
                if let Some(t) = st.selected_transition_edit.and_then(|id| list.iter().find(|t| t.id == id)).cloned() {
                    let mut c = t;
                    c.id = s.project.write().new_id();
                    c.name = format!("{} (Kopie)", c.name);
                    st.selected_transition_edit = Some(c.id);
                    list.push(c);
                }
            }
        });
        ui.add_space(8.0);
        let Some(t) = st.selected_transition_edit.and_then(|id| list.iter_mut().find(|t| t.id == id)) else { return };
        glass::section_label(ui, "Einstellungen");
        egui::Grid::new("trans-edit").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut t.name).desired_width(f32::INFINITY));
            ui.end_row();
            ui.label("Art");
            egui::ComboBox::from_id_salt("trans-kind-edit").selected_text(t.kind.label()).show_ui(ui, |ui| {
                for k in TransitionKind::ALL {
                    ui.selectable_value(&mut t.kind, k, k.label());
                }
            });
            ui.end_row();
            if t.kind != TransitionKind::Cut {
                ui.label("Dauer");
                ui.add(egui::DragValue::new(&mut t.duration_ms).range(50..=15000).speed(10).suffix(" ms"));
                ui.end_row();
            }
            if t.kind == TransitionKind::Stinger {
                ui.label("Video");
                ui.horizontal(|ui| {
                    if ui.button("Wählen …").clicked() {
                        if let Some(f) = crate::pick::FileDialog::new().add_filter("Video", &["webm", "mov", "mp4", "mkv", "avi", "gif"]).pick_file() {
                            t.stinger = f.to_string_lossy().to_string();
                            // Dauer = Länge des Videos; Schnittpunkt zunächst in der Mitte.
                            if let Some(d) = crate::sources::media::duration_of(&t.stinger) {
                                t.duration_ms = (d * 1000.0) as u32;
                                t.stinger_point_ms = t.duration_ms / 2;
                            }
                        }
                    }
                    ui.add(egui::Label::new(RichText::new(std::path::Path::new(&t.stinger).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()).size(11.0)).truncate());
                });
                ui.end_row();
                ui.label("Schnittpunkt");
                ui.add(egui::DragValue::new(&mut t.stinger_point_ms).range(0..=t.duration_ms).speed(10).suffix(" ms"));
                ui.end_row();
            }
            if t.kind == TransitionKind::LumaWipe {
                ui.label("Muster");
                egui::ComboBox::from_id_salt("trans-luma").selected_text(t.luma.label()).show_ui(ui, |ui| {
                    for l in crate::model::LumaPattern::ALL {
                        ui.selectable_value(&mut t.luma, l, l.label());
                    }
                });
                ui.end_row();
                if t.luma == crate::model::LumaPattern::Image {
                    ui.label("Bild");
                    if ui.button(if t.luma_image.is_empty() { "Graustufenbild wählen …".to_string() } else { std::path::Path::new(&t.luma_image).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default() }).clicked() {
                        if let Some(f) = crate::pick::FileDialog::new().add_filter("Bilder", crate::sources::slideshow::IMAGE_EXT).pick_file() {
                            t.luma_image = f.to_string_lossy().to_string();
                        }
                    }
                    ui.end_row();
                }
                ui.label("Umkehren");
                glass::toggle(ui, &mut t.invert);
                ui.end_row();
                ui.label("Weiche Kante");
                ui.add(egui::Slider::new(&mut t.softness, 0.0..=1.0));
                ui.end_row();
            }
            if matches!(t.kind, TransitionKind::Slide | TransitionKind::Swipe | TransitionKind::Wipe)
                || (t.kind == TransitionKind::LumaWipe && t.luma == crate::model::LumaPattern::Linear)
            {
                ui.label("Richtung");
                egui::ComboBox::from_id_salt("trans-dir").selected_text(t.direction.label()).show_ui(ui, |ui| {
                    for d in Direction::ALL {
                        ui.selectable_value(&mut t.direction, d, d.label());
                    }
                });
                ui.end_row();
            }
            if t.kind == TransitionKind::Wipe {
                ui.label("Weiche Kante");
                ui.add(egui::Slider::new(&mut t.softness, 0.0..=1.0));
                ui.end_row();
            }
            if t.kind == TransitionKind::FadeToColor {
                ui.label("Farbe");
                ui.color_edit_button_srgb(&mut t.color);
                ui.end_row();
            }
        });
        ui.add_space(6.0);
        let tid = t.id;
        if tid != current && glass::button(ui, &st.tex, "Als aktuellen Übergang verwenden", Some(glass::accent()), false, 0.0).clicked() {
            current = tid;
        }
        match t.kind {
            TransitionKind::Stinger => {
                ui.label(RichText::new("Stinger: ein kurzes Video (am besten WebM oder MOV mit Transparenz) läuft über das Bild. Am Schnittpunkt ist das Video deckend – dort wird umgeschaltet.").size(10.5).color(glass::dim()));
            }
            TransitionKind::Move => {
                ui.label(RichText::new("Verschieben: Quellen, die in beiden Szenen vorkommen, gleiten an ihre neue Position und Größe. Andere blenden ein bzw. aus.").size(10.5).color(glass::dim()));
            }
            _ => {}
        }
        ui.label(RichText::new("Pro Szene lässt sich ein eigener Übergang festlegen: Rechtsklick auf die Szene → „Übergang für diese Szene“.").size(10.5).color(glass::dim()));
    });
    if (list.clone(), current) != before {
        let mut p = s.project.write();
        p.settings.transitions = list;
        p.settings.current_transition = current;
        drop(p);
        s.touch();
    }
}

fn properties_extra(ui: &mut Ui, it: &mut crate::model::Item, st: &mut UiState) {
    use crate::model::{BlendMode, ScaleFilter};
    ui.add_space(8.0);
    glass::section_label(ui, "Darstellung");
    egui::Grid::new("look").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Drehen");
        ui.horizontal(|ui| {
            for r in [0u16, 90, 180, 270] {
                if ui.selectable_label(it.rotation == r, format!("{r}°")).clicked() && it.rotation != r {
                    let swap = (it.rotation % 180 == 90) != (r % 180 == 90);
                    it.rotation = r;
                    if swap {
                        let (cx, cy) = (it.x + it.w / 2.0, it.y + it.h / 2.0);
                        std::mem::swap(&mut it.w, &mut it.h);
                        it.x = (cx - it.w / 2.0).round();
                        it.y = (cy - it.h / 2.0).round();
                    }
                }
            }
        });
        ui.end_row();
        ui.label("Spiegeln");
        ui.horizontal(|ui| {
            ui.toggle_value(&mut it.flip_h, "Horizontal");
            ui.toggle_value(&mut it.flip_v, "Vertikal");
        });
        ui.end_row();
        ui.label("Überblendmodus");
        egui::ComboBox::from_id_salt("blend").selected_text(it.blend.label()).show_ui(ui, |ui| {
            for b in BlendMode::ALL {
                ui.selectable_value(&mut it.blend, b, b.label());
            }
        });
        ui.end_row();
        ui.label("Skalierung");
        egui::ComboBox::from_id_salt("scalef").selected_text(it.scale_filter.label()).show_ui(ui, |ui| {
            for f in ScaleFilter::ALL {
                ui.selectable_value(&mut it.scale_filter, f, f.label());
            }
        });
        ui.end_row();
        ui.label("Einblenden");
        ui.add(egui::DragValue::new(&mut it.show_fade_ms).range(0..=5000).speed(10).suffix(" ms"));
        ui.end_row();
        ui.label("Ausblenden");
        ui.add(egui::DragValue::new(&mut it.hide_fade_ms).range(0..=5000).speed(10).suffix(" ms"));
        ui.end_row();
    });
    ui.add_space(6.0);
    let label = if it.filters.is_empty() { "Filter …".to_string() } else { format!("Filter ({}) …", it.filters.len()) };
    if glass::button(ui, &st.tex, &label, None, false, 0.0).clicked() {
        st.filters_for = Some(it.id);
    }
}
