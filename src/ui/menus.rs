//! Rechtsklick-Menüs wie in OBS: für Quellen, leere Flächen und Szenen.
//! Dazu Umbenennen, Gruppen und Bildschirmfotos einzelner Quellen.

use super::actions;
use super::{Projector, Tab, UiState};
use crate::model::{BlendMode, Group, Item, ScaleFilter, SourceKind};
use crate::shared::Shared;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RenameTarget {
    Item(u64),
    Scene(u64),
    Group(u64),
}

pub struct Rename {
    pub target: RenameTarget,
    pub text: String,
}

pub const TAG_COLORS: [(&str, [u8; 3]); 7] = [
    ("Rot", [235, 80, 80]),
    ("Orange", [240, 150, 60]),
    ("Gelb", [230, 205, 70]),
    ("Grün", [80, 200, 120]),
    ("Blau", [80, 150, 240]),
    ("Lila", [170, 110, 230]),
    ("Grau", [150, 150, 160]),
];

fn edit_item(s: &Arc<Shared>, id: u64, f: impl FnOnce(&mut Item, f32, f32)) {
    let mut p = s.project.write();
    let (cw, ch) = (p.settings.width as f32, p.settings.height as f32);
    if let Some(it) = p.find_item_mut(id) {
        f(it, cw, ch);
    }
    drop(p);
    s.touch();
}

pub fn fit(it: &mut Item, cw: f32, ch: f32) {
    let sc = (cw / it.w).min(ch / it.h);
    it.w = (it.w * sc).round();
    it.h = (it.h * sc).round();
    it.x = ((cw - it.w) / 2.0).round();
    it.y = ((ch - it.h) / 2.0).round();
}

fn color_menu(ui: &mut egui::Ui, current: Option<[u8; 3]>) -> Option<Option<[u8; 3]>> {
    let mut pick = None;
    if ui.radio(current.is_none(), "Keine").clicked() {
        pick = Some(None);
        ui.close();
    }
    for (name, c) in TAG_COLORS {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(12.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 3.0, egui::Color32::from_rgb(c[0], c[1], c[2]));
            if ui.radio(current == Some(c), name).clicked() {
                pick = Some(Some(c));
                ui.close();
            }
        });
    }
    pick
}

fn fade_menu(ui: &mut egui::Ui, current: u32) -> Option<u32> {
    let mut pick = None;
    for (ms, label) in [(0, "Keiner"), (250, "Überblenden 250 ms"), (500, "Überblenden 500 ms"), (1000, "Überblenden 1 s"), (2000, "Überblenden 2 s")] {
        if ui.radio(current == ms, label).clicked() {
            pick = Some(ms);
            ui.close();
        }
    }
    pick
}

fn add_source_menu(ui: &mut egui::Ui, st: &mut UiState) {
    ui.menu_button("Quelle hinzufügen", |ui| {
        super::dialogs::add_menu(ui, st);
    });
}

/// Menü für eine Quelle (in Vorschau und Quellenliste).
pub fn source_menu(ui: &mut egui::Ui, s: &Arc<Shared>, st: &mut UiState, id: u64) {
    st.selected_item = Some(id);
    let Some(it) = s.project.read().active_scene().and_then(|sc| sc.items.iter().find(|i| i.id == id).cloned()) else {
        ui.label("Quelle nicht gefunden");
        return;
    };
    ui.set_min_width(240.0);
    add_source_menu(ui, st);
    if ui.button("Quellenprojektor öffnen").clicked() {
        st.projectors.push(Projector::Source(id));
        ui.close();
    }
    if ui.button("Screenshot erstellen (Quelle)").clicked() {
        screenshot_source(s, st, id);
        ui.close();
    }
    ui.menu_button("Farbe auswählen", |ui| {
        if let Some(c) = color_menu(ui, it.color_tag) {
            edit_item(s, id, |i, _, _| i.color_tag = c);
        }
    });
    ui.separator();
    if ui.add_enabled(!it.filters.is_empty(), egui::Button::new("Filter kopieren")).clicked() {
        st.filter_clip = Some(it.filters.clone());
        ui.close();
    }
    if ui.add_enabled(st.filter_clip.is_some(), egui::Button::new("Filter einfügen")).clicked() {
        if let Some(fs) = st.filter_clip.clone() {
            let mut p = s.project.write();
            let fresh: Vec<crate::model::VideoFilter> = fs.into_iter().map(|mut f| { f.id = p.new_id(); f }).collect();
            if let Some(i) = p.find_item_mut(id) {
                i.filters.extend(fresh);
            }
            drop(p);
            s.touch();
        }
        ui.close();
    }
    ui.menu_button("Skalierungsfilterung", |ui| {
        for f in ScaleFilter::ALL {
            if ui.radio(it.scale_filter == f, f.label()).clicked() {
                edit_item(s, id, |i, _, _| i.scale_filter = f);
                ui.close();
            }
        }
    });
    ui.menu_button("Überblendmodus", |ui| {
        for b in BlendMode::ALL {
            if ui.radio(it.blend == b, b.label()).clicked() {
                edit_item(s, id, |i, _, _| i.blend = b);
                ui.close();
            }
        }
    });
    ui.menu_button("Zeige-Übergang", |ui| {
        if let Some(ms) = fade_menu(ui, it.show_fade_ms) {
            edit_item(s, id, |i, _, _| i.show_fade_ms = ms);
        }
    });
    ui.menu_button("Verstecke-Übergang", |ui| {
        if let Some(ms) = fade_menu(ui, it.hide_fade_ms) {
            edit_item(s, id, |i, _, _| i.hide_fade_ms = ms);
        }
    });
    ui.separator();
    if ui.button("Ausgabeauflösung anpassen (Quellgröße)").clicked() {
        match source_size(s, id) {
            Some((w, h)) => {
                let busy = s.outputs.lock().active();
                if busy {
                    st.toast("Während Aufnahme oder Stream nicht möglich", true);
                } else {
                    let mut p = s.project.write();
                    p.settings.width = w & !1;
                    p.settings.height = h & !1;
                    if let Some(i) = p.find_item_mut(id) {
                        i.x = 0.0;
                        i.y = 0.0;
                        i.w = (w & !1) as f32;
                        i.h = (h & !1) as f32;
                    }
                    drop(p);
                    s.touch();
                    st.toast(format!("Leinwand ist jetzt {}×{}", w & !1, h & !1), false);
                }
            }
            None => st.toast("Die Quelle liefert noch kein Bild", true),
        }
        ui.close();
    }
    ui.menu_button("Anordnen", |ui| {
        for (label, how) in [("Ganz nach vorne", 2i32), ("Eine Ebene nach vorne", 1), ("Eine Ebene nach hinten", -1), ("Ganz nach hinten", -2)] {
            if ui.button(label).clicked() {
                reorder(s, id, how);
                ui.close();
            }
        }
    });
    ui.menu_button("Transformieren", |ui| {
        ui.set_min_width(230.0);
        if ui.add(egui::Button::new("Transformation bearbeiten …").shortcut_text(st.key_label(crate::hotkeys::Action::EditTransform))).clicked() {
            st.transform_for = Some(id);
            ui.close();
        }
        if ui.button("Transformation kopieren").clicked() {
            st.transform_clip = Some(Transform::of(&it));
            ui.close();
        }
        if ui.add_enabled(st.transform_clip.is_some(), egui::Button::new("Transformation einfügen")).clicked() {
            if let Some(t) = st.transform_clip.clone() {
                edit_item(s, id, |i, _, _| t.apply(i));
            }
            ui.close();
        }
        if ui.button("Transformation zurücksetzen").clicked() {
            edit_item(s, id, |i, cw, ch| {
                i.rotation = 0;
                i.flip_h = false;
                i.flip_v = false;
                i.crop = Default::default();
                i.fit_pending = true;
                i.w = cw;
                i.h = ch;
                i.x = 0.0;
                i.y = 0.0;
            });
            ui.close();
        }
        ui.separator();
        let rot = |s: &Arc<Shared>, d: u16| {
            edit_item(s, id, |i, _, _| {
                let old = i.rotation;
                i.rotation = (i.rotation + d) % 360;
                // Bei 90°-Drehung Breite und Höhe tauschen, Mitte behalten.
                if (old % 180 == 90) != (i.rotation % 180 == 90) {
                    let (cx, cy) = (i.x + i.w / 2.0, i.y + i.h / 2.0);
                    std::mem::swap(&mut i.w, &mut i.h);
                    i.x = (cx - i.w / 2.0).round();
                    i.y = (cy - i.h / 2.0).round();
                }
            })
        };
        if ui.button("90° im Uhrzeigersinn drehen").clicked() {
            rot(s, 90);
            ui.close();
        }
        if ui.button("90° gegen den Uhrzeigersinn drehen").clicked() {
            rot(s, 270);
            ui.close();
        }
        if ui.button("180° drehen").clicked() {
            rot(s, 180);
            ui.close();
        }
        ui.separator();
        if ui.button("Horizontal spiegeln").clicked() {
            edit_item(s, id, |i, _, _| i.flip_h = !i.flip_h);
            ui.close();
        }
        if ui.button("Vertikal spiegeln").clicked() {
            edit_item(s, id, |i, _, _| i.flip_v = !i.flip_v);
            ui.close();
        }
        ui.separator();
        if ui.button("An Bildschirm anpassen").clicked() {
            edit_item(s, id, fit);
            ui.close();
        }
        if ui.button("Auf Bildschirm strecken").clicked() {
            edit_item(s, id, |i, cw, ch| {
                i.x = 0.0;
                i.y = 0.0;
                i.w = cw;
                i.h = ch;
            });
            ui.close();
        }
        if ui.button("Am Bildschirm zentrieren").clicked() {
            edit_item(s, id, |i, cw, ch| {
                i.x = ((cw - i.w) / 2.0).round();
                i.y = ((ch - i.h) / 2.0).round();
            });
            ui.close();
        }
        if ui.button("Vertikal zentrieren").clicked() {
            edit_item(s, id, |i, _, ch| i.y = ((ch - i.h) / 2.0).round());
            ui.close();
        }
        if ui.button("Horizontal zentrieren").clicked() {
            edit_item(s, id, |i, cw, _| i.x = ((cw - i.w) / 2.0).round());
            ui.close();
        }
    });
    ui.menu_button("Gruppe", |ui| {
        if ui.button("In neue Gruppe verschieben").clicked() {
            new_group(s, st, Some(id));
            ui.close();
        }
        let groups: Vec<Group> = s.project.read().active_scene().map(|sc| sc.groups.clone()).unwrap_or_default();
        for g in groups {
            if ui.radio(it.group == Some(g.id), format!("In „{}“", g.name)).clicked() {
                edit_item(s, id, |i, _, _| i.group = Some(g.id));
                ui.close();
            }
        }
        if it.group.is_some() && ui.button("Aus Gruppe entfernen").clicked() {
            edit_item(s, id, |i, _, _| i.group = None);
            ui.close();
        }
    });
    ui.separator();
    if ui.add(egui::Button::new("Kopieren").shortcut_text(st.key_label(crate::hotkeys::Action::Copy))).clicked() {
        st.clipboard = Some(it.clone());
        ui.close();
    }
    paste_buttons(ui, s, st);
    if ui.add_enabled(!it.filters.is_empty(), egui::Button::new("Filter kopieren")).clicked() {
        st.filter_clipboard = it.filters.clone();
        ui.close();
    }
    if ui.add_enabled(!st.filter_clipboard.is_empty(), egui::Button::new("Filter einfügen")).clicked() {
        let mut add = st.filter_clipboard.clone();
        let mut p = s.project.write();
        for f in add.iter_mut() {
            f.id = p.new_id();
        }
        if let Some(i) = p.find_item_mut(id) {
            i.filters.extend(add);
        }
        drop(p);
        s.touch();
        ui.close();
    }
    ui.separator();
    let lock_label = if it.locked { "Entsperren" } else { "Sperren" };
    if ui.button(lock_label).clicked() {
        edit_item(s, id, |i, _, _| i.locked = !i.locked);
        ui.close();
    }
    if ui.button(if it.visible { "Ausblenden" } else { "Einblenden" }).clicked() {
        edit_item(s, id, |i, _, _| i.visible = !i.visible);
        ui.close();
    }
    if ui.add(egui::Button::new("Entfernen").shortcut_text(st.key_label(crate::hotkeys::Action::Delete))).clicked() {
        actions::delete_items(s, st, vec![id]);
        ui.close();
    }
    if ui.add(egui::Button::new("Umbenennen …").shortcut_text(st.key_label(crate::hotkeys::Action::Rename))).clicked() {
        st.rename = Some(Rename { target: RenameTarget::Item(id), text: it.name.clone() });
        ui.close();
    }
    ui.separator();
    if ui.add(egui::Button::new("Filter").shortcut_text(st.key_label(crate::hotkeys::Action::Filters))).clicked() {
        st.filters_for = Some(id);
        ui.close();
    }
    if ui.add(egui::Button::new("Eigenschaften").shortcut_text(st.key_label(crate::hotkeys::Action::Properties))).clicked() {
        super::props_window::open(s, st, id, false);
        ui.close();
    }
}

fn paste_buttons(ui: &mut egui::Ui, s: &Arc<Shared>, st: &mut UiState) {
    let has = st.clipboard.is_some();
    if ui.add_enabled(has, egui::Button::new("Einfügen (Verweis)").shortcut_text(st.key_label(crate::hotkeys::Action::Paste))).clicked() {
        paste(s, st, false);
        ui.close();
    }
    if ui.add_enabled(has, egui::Button::new("Einfügen (Duplikat)")).clicked() {
        paste(s, st, true);
        ui.close();
    }
}

/// Menü für eine leere Fläche (Quellenliste oder Vorschau ohne Treffer).
pub fn empty_menu(ui: &mut egui::Ui, s: &Arc<Shared>, st: &mut UiState, in_preview: bool) {
    ui.set_min_width(230.0);
    add_source_menu(ui, st);
    paste_buttons(ui, s, st);
    if ui.button("Neue Gruppe").clicked() {
        new_group(s, st, None);
        ui.close();
    }
    if in_preview {
        ui.separator();
        if ui.button("Programmprojektor öffnen").clicked() {
            st.projectors.push(Projector::Program);
            ui.close();
        }
        if ui.button("Studio-Vorschau-Projektor öffnen (ON AIR)").clicked() {
            st.projectors.push(Projector::Preview);
            ui.close();
        }
        if ui.button("Screenshot erstellen (Programm)").clicked() {
            s.screenshot.store(true, std::sync::atomic::Ordering::Relaxed);
            st.toast("Bildschirmfoto gespeichert (Aufnahmeordner)", false);
            ui.close();
        }
        if ui.button("Zoom zurücksetzen").clicked() {
            st.zoom = 1.0;
            st.pan = egui::Vec2::ZERO;
            ui.close();
        }
        ui.separator();
        let (mut locked, mut safe) = {
            let g = &s.project.read().settings.general;
            (g.preview_locked, g.safe_areas)
        };
        if ui.checkbox(&mut locked, "Vorschau sperren").changed() {
            s.project.write().settings.general.preview_locked = locked;
            s.touch();
        }
        if ui.checkbox(&mut safe, "Sichere Bereiche anzeigen").changed() {
            s.project.write().settings.general.safe_areas = safe;
            s.touch();
        }
        if ui.button("Multiview öffnen").clicked() {
            st.projectors.push(Projector::Multiview);
            ui.close();
        }
    }
}

pub fn scene_menu(ui: &mut egui::Ui, s: &Arc<Shared>, st: &mut UiState, id: u64) {
    ui.set_min_width(230.0);
    let (idx, scene) = {
        let p = s.project.read();
        let i = p.scenes.iter().position(|sc| sc.id == id);
        (i, i.map(|i| p.scenes[i].clone()))
    };
    let (Some(idx), Some(scene)) = (idx, scene) else { return };
    if ui.button("Sofort live schalten").clicked() {
        super::on_air::cut_to(s, idx);
        ui.close();
    }
    if ui.button("In die Vorschau legen (ON AIR)").clicked() {
        super::on_air::set_preview(s, idx);
        st.focus_tab = Some(Tab::OnAir);
        ui.close();
    }
    ui.separator();
    if ui.button("Duplizieren").clicked() {
        duplicate_scene(s, id);
        ui.close();
    }
    if ui.add(egui::Button::new("Umbenennen …").shortcut_text(st.key_label(crate::hotkeys::Action::Rename))).clicked() {
        st.rename = Some(Rename { target: RenameTarget::Scene(id), text: scene.name.clone() });
        ui.close();
    }
    if ui.button("Entfernen …").clicked() {
        actions::delete_scene(s, st, id);
        ui.close();
    }
    ui.menu_button("Reihenfolge", |ui| {
        for (label, how) in [("Nach oben", 1i32), ("Nach unten", -1), ("Ganz nach oben", 2), ("Ganz nach unten", -2)] {
            if ui.button(label).clicked() {
                move_scene(s, id, how);
                ui.close();
            }
        }
    });
    let label = if scene.error_screen { "Nicht mehr als Fehlerscreen verwenden" } else { "Als technischen Fehlerscreen verwenden" };
    if ui.button(label).on_hover_text("Fällt ein Signal länger als 3 s aus, wird automatisch auf diese Szene geschaltet").clicked() {
        let mut p = s.project.write();
        let on = !scene.error_screen;
        for sc in p.scenes.iter_mut() {
            sc.error_screen = on && sc.id == id;
        }
        drop(p);
        s.touch();
        ui.close();
    }
    ui.menu_button("Übergang für diese Szene", |ui| {
        let list = s.project.read().settings.transitions.clone();
        if ui.radio(scene.transition_override.is_none(), "Standard (aktueller Übergang)").clicked() {
            set_override(s, id, None);
            ui.close();
        }
        for t in list {
            if ui.radio(scene.transition_override == Some(t.id), &t.name).clicked() {
                set_override(s, id, Some(t.id));
                ui.close();
            }
        }
    });
    ui.menu_button("Farbe auswählen", |ui| {
        if let Some(c) = color_menu(ui, scene.color_tag) {
            if let Some(sc) = s.project.write().scenes.iter_mut().find(|sc| sc.id == id) {
                sc.color_tag = c;
            }
            s.touch();
        }
    });
    ui.separator();
    if ui.button("Programmprojektor öffnen").clicked() {
        st.projectors.push(Projector::Program);
        ui.close();
    }
}

fn set_override(s: &Arc<Shared>, id: u64, t: Option<u64>) {
    if let Some(sc) = s.project.write().scenes.iter_mut().find(|sc| sc.id == id) {
        sc.transition_override = t;
    }
    s.touch();
}

pub fn group_menu(ui: &mut egui::Ui, s: &Arc<Shared>, st: &mut UiState, gid: u64) {
    ui.set_min_width(200.0);
    let g = s.project.read().active_scene().and_then(|sc| sc.groups.iter().find(|g| g.id == gid).cloned());
    let Some(g) = g else { return };
    if ui.button("Umbenennen …").clicked() {
        st.rename = Some(Rename { target: RenameTarget::Group(gid), text: g.name.clone() });
        ui.close();
    }
    if ui.button(if g.visible { "Ausblenden" } else { "Einblenden" }).clicked() {
        edit_group(s, gid, |g| g.visible = !g.visible);
        ui.close();
    }
    if ui.button(if g.locked { "Entsperren" } else { "Sperren" }).clicked() {
        edit_group(s, gid, |g| g.locked = !g.locked);
        ui.close();
    }
    ui.separator();
    if ui.button("Gruppe auflösen").clicked() {
        actions::run(s, st, actions::Pending::DeleteGroup(gid));
        ui.close();
    }
}

pub fn edit_group(s: &Arc<Shared>, gid: u64, f: impl FnOnce(&mut Group)) {
    let mut p = s.project.write();
    if let Some(g) = p.active_scene_mut().and_then(|sc| sc.groups.iter_mut().find(|g| g.id == gid)) {
        f(g);
    }
    drop(p);
    s.touch();
}

pub fn new_group(s: &Arc<Shared>, st: &mut UiState, with: Option<u64>) {
    let mut p = s.project.write();
    let id = p.new_id();
    let n = p.active_scene().map(|sc| sc.groups.len() + 1).unwrap_or(1);
    if let Some(sc) = p.active_scene_mut() {
        sc.groups.push(Group { id, name: format!("Gruppe {n}"), visible: true, locked: false, collapsed: false });
        if let Some(w) = with {
            if let Some(it) = sc.items.iter_mut().find(|i| i.id == w) {
                it.group = Some(id);
            }
        }
    }
    drop(p);
    s.touch();
    st.rename = Some(Rename { target: RenameTarget::Group(id), text: format!("Gruppe {n}") });
}

pub fn reorder(s: &Arc<Shared>, id: u64, how: i32) {
    let mut p = s.project.write();
    if let Some(sc) = p.active_scene_mut() {
        if let Some(i) = sc.items.iter().position(|it| it.id == id) {
            let it = sc.items.remove(i);
            // Liste: Ende = vorne.
            let ni = match how {
                2 => sc.items.len(),
                1 => (i + 1).min(sc.items.len()),
                -1 => i.saturating_sub(1),
                _ => 0,
            };
            sc.items.insert(ni, it);
        }
    }
    drop(p);
    s.touch();
}

pub fn move_scene(s: &Arc<Shared>, id: u64, how: i32) {
    let mut p = s.project.write();
    let active = p.active_scene().map(|sc| sc.id);
    if let Some(i) = p.scenes.iter().position(|sc| sc.id == id) {
        let sc = p.scenes.remove(i);
        let ni = match how {
            1 => i.saturating_sub(1),
            -1 => (i + 1).min(p.scenes.len()),
            2 => 0,
            _ => p.scenes.len(),
        };
        p.scenes.insert(ni, sc);
        p.active = active.and_then(|a| p.scenes.iter().position(|sc| sc.id == a)).unwrap_or(0);
    }
    drop(p);
    s.touch();
}

pub fn duplicate_scene(s: &Arc<Shared>, id: u64) {
    let mut p = s.project.write();
    let Some(i) = p.scenes.iter().position(|sc| sc.id == id) else { return };
    let mut copy = p.scenes[i].clone();
    copy.id = p.new_id();
    copy.name = format!("{} (Kopie)", copy.name);
    let mut gmap = std::collections::HashMap::new();
    for g in copy.groups.iter_mut() {
        let n = p.new_id();
        gmap.insert(g.id, n);
        g.id = n;
    }
    for it in copy.items.iter_mut() {
        it.id = p.new_id();
        it.group = it.group.and_then(|g| gmap.get(&g).copied());
    }
    p.scenes.insert(i + 1, copy);
    drop(p);
    s.touch();
}

pub fn paste(s: &Arc<Shared>, st: &mut UiState, duplicate: bool) {
    let Some(mut it) = st.clipboard.clone() else { return };
    let mut p = s.project.write();
    it.id = p.new_id();
    it.group = None;
    if duplicate {
        it.name = format!("{} (Kopie)", it.name);
        it.x += 24.0;
        it.y += 24.0;
    }
    for f in it.filters.iter_mut() {
        f.id = p.new_id();
    }
    let id = it.id;
    if let Some(sc) = p.active_scene_mut() {
        sc.items.push(it);
    }
    drop(p);
    s.touch();
    st.selected_item = Some(id);
}

fn source_size(s: &Arc<Shared>, id: u64) -> Option<(u32, u32)> {
    let slot = s.slots.lock().get(&id).cloned()?;
    let f = slot.frame.lock();
    f.as_ref().map(|f| (f.w, f.h))
}

pub fn screenshot_source(s: &Arc<Shared>, st: &mut UiState, id: u64) {
    let Some(slot) = s.slots.lock().get(&id).cloned() else {
        st.toast("Diese Quelle liefert kein Bild", true);
        return;
    };
    let frame = slot.frame.lock().as_ref().map(|f| (f.w, f.h, f.data.clone()));
    let Some((w, h, data)) = frame else {
        st.toast("Die Quelle liefert noch kein Bild", true);
        return;
    };
    let dir = s.project.read().settings.record_dir.clone();
    let path = std::path::Path::new(&dir).join(format!("Quelle {}.png", crate::output::timestamp()));
    match image::RgbaImage::from_raw(w, h, data).map(|img| img.save(&path)) {
        Some(Ok(())) => st.toast(format!("Gespeichert: {}", path.display()), false),
        _ => st.toast("Bildschirmfoto konnte nicht gespeichert werden", true),
    }
}

pub fn rename_dialog(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(r) = st.rename.as_mut() else { return };
    let mut done: Option<bool> = None;
    super::dialogs::glass_window("Umbenennen").order(egui::Order::Foreground).show(ctx, |ui| {
        ui.set_width(340.0);
        let resp = ui.add(egui::TextEdit::singleline(&mut r.text).desired_width(f32::INFINITY));
        resp.request_focus();
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            done = Some(true);
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if super::glass::button(ui, &st.tex, "OK", Some(super::glass::accent()), true, 90.0).clicked() {
                done = Some(true);
            }
            if super::glass::button(ui, &st.tex, "Abbrechen", None, false, 100.0).clicked() {
                done = Some(false);
            }
        });
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        done = Some(false);
    }
    if let Some(ok) = done {
        let r = st.rename.take().unwrap();
        let name = r.text.trim().to_string();
        if ok && !name.is_empty() {
            let mut p = s.project.write();
            match r.target {
                RenameTarget::Item(id) => {
                    if let Some(i) = p.find_item_mut(id) {
                        i.name = name;
                    }
                }
                RenameTarget::Scene(id) => {
                    if let Some(sc) = p.scenes.iter_mut().find(|sc| sc.id == id) {
                        sc.name = name;
                    }
                }
                RenameTarget::Group(id) => {
                    if let Some(g) = p.scenes.iter_mut().flat_map(|sc| sc.groups.iter_mut()).find(|g| g.id == id) {
                        g.name = name;
                    }
                }
            }
            drop(p);
            s.touch();
        }
    }
}

/// Ist die Quelle eine, die ein Bild liefert (nicht Farbe)?
pub fn has_picture(k: &SourceKind) -> bool {
    !matches!(k, SourceKind::Color { .. })
}

/// Position, Größe, Zuschnitt und Drehung einer Quelle (zum Kopieren/Einfügen).
#[derive(Clone, Debug)]
pub struct Transform {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub crop: crate::model::Crop,
    pub rotation: u16,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Transform {
    pub fn of(i: &crate::model::Item) -> Self {
        Self { x: i.x, y: i.y, w: i.w, h: i.h, crop: i.crop.clone(), rotation: i.rotation, flip_h: i.flip_h, flip_v: i.flip_v }
    }
    pub fn apply(&self, i: &mut crate::model::Item) {
        i.x = self.x;
        i.y = self.y;
        i.w = self.w;
        i.h = self.h;
        i.crop = self.crop.clone();
        i.rotation = self.rotation;
        i.flip_h = self.flip_h;
        i.flip_v = self.flip_v;
        i.fit_pending = false;
    }
}
