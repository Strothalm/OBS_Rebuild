//! Szenensammlungen (wie in OBS), Aufnahmen remuxen und die Log-Anzeige.

use super::dialogs::glass_window;
use super::glass;
use super::UiState;
use crate::shared::Shared;
use crate::storage::{self, Collection};
use egui::RichText;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum PromptKind {
    NewCollection,
    DuplicateCollection,
    RenameCollection,
}

#[derive(Clone, Debug)]
pub struct Prompt {
    pub kind: PromptKind,
    pub text: String,
}

/// Untermenü „Szenensammlung“ im Datei-Menü.
pub fn collection_menu(ui: &mut egui::Ui, s: &Arc<Shared>, st: &mut UiState) {
    let current = s.project.read().settings.collection.clone();
    ui.menu_button("Szenensammlung", |ui| {
        ui.set_min_width(220.0);
        for name in storage::list_collections(&current) {
            if ui.radio(name == current, &name).clicked() && name != current {
                switch(s, st, &name);
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Neu …").clicked() {
            st.prompt = Some(Prompt { kind: PromptKind::NewCollection, text: "Neue Sammlung".into() });
            ui.close();
        }
        if ui.button("Duplizieren …").clicked() {
            st.prompt = Some(Prompt { kind: PromptKind::DuplicateCollection, text: format!("{current} (Kopie)") });
            ui.close();
        }
        if ui.button("Umbenennen …").clicked() {
            st.prompt = Some(Prompt { kind: PromptKind::RenameCollection, text: current.clone() });
            ui.close();
        }
        let others = storage::list_collections(&current).len() > 1;
        if ui.add_enabled(others, egui::Button::new("Entfernen")).on_hover_text("Löscht die aktive Sammlung und wechselt zur nächsten").clicked() {
            let next = storage::list_collections(&current).into_iter().find(|n| *n != current);
            if let Some(n) = next {
                let gone = current.clone();
                switch(s, st, &n);
                storage::remove_collection(&gone);
                st.toast(format!("Szenensammlung „{gone}“ entfernt"), false);
            }
            ui.close();
        }
    });
}

/// Aktuelle Sammlung sichern und eine andere laden.
pub fn switch(s: &Arc<Shared>, st: &mut UiState, name: &str) {
    if s.outputs.lock().active() {
        st.toast("Während Aufnahme oder Stream nicht wechseln", true);
        return;
    }
    let mut p = s.project.write();
    let cur = p.settings.collection.clone();
    storage::save_collection(&cur, &Collection::of(&p));
    match storage::load_collection(name) {
        Some(c) => c.apply(&mut p),
        None => {
            // Neue, leere Sammlung mit einer Szene.
            let id = p.new_id();
            p.scenes = vec![crate::model::Scene::new(id, "Szene".into())];
            p.active = 0;
            p.tracks.retain(|t| t.source_uid.is_none());
        }
    }
    p.settings.collection = name.to_string();
    // Kennungen weiter hochzählen, damit nichts doppelt vergeben wird.
    let max = p.scenes.iter().flat_map(|sc| std::iter::once(sc.id).chain(sc.items.iter().map(|i| i.id))).chain(p.tracks.iter().map(|t| t.id)).max().unwrap_or(0);
    p.next_id = p.next_id.max(max & 0xFFFF_FFFF);
    drop(p);
    *s.studio_scene.lock() = None;
    st.selected_item = None;
    st.selected_group = None;
    s.touch();
    st.toast(format!("Szenensammlung „{name}“"), false);
}

pub fn show(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    prompt(ctx, s, st);
    log_window(ctx, s, st);
}

fn prompt(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(pr) = st.prompt.as_mut() else { return };
    let title = match pr.kind {
        PromptKind::NewCollection => "Neue Szenensammlung",
        PromptKind::DuplicateCollection => "Szenensammlung duplizieren",
        PromptKind::RenameCollection => "Szenensammlung umbenennen",
    };
    let mut ok = false;
    let mut cancel = false;
    glass_window(title).show(ctx, |ui| {
        ui.set_width(360.0);
        let r = ui.add(egui::TextEdit::singleline(&mut pr.text).desired_width(f32::INFINITY));
        r.request_focus();
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            ok = true;
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if glass::button(ui, &st.tex, "OK", Some(glass::accent()), true, 90.0).clicked() {
                ok = true;
            }
            if glass::button(ui, &st.tex, "Abbrechen", None, false, 90.0).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            }
        });
    });
    if cancel {
        st.prompt = None;
        return;
    }
    if !ok {
        return;
    }
    let Some(pr) = st.prompt.take() else { return };
    let name = pr.text.trim().to_string();
    let current = s.project.read().settings.collection.clone();
    if name.is_empty() || (storage::list_collections(&current).contains(&name) && name != current) {
        st.toast("Name leer oder schon vergeben", true);
        return;
    }
    match pr.kind {
        PromptKind::NewCollection => switch(s, st, &name),
        PromptKind::DuplicateCollection => {
            let c = Collection::of(&s.project.read());
            storage::save_collection(&name, &c);
            switch(s, st, &name);
        }
        PromptKind::RenameCollection => {
            storage::save_collection(&current, &Collection::of(&s.project.read()));
            storage::rename_collection(&current, &name);
            s.project.write().settings.collection = name;
            s.touch();
        }
    }
}

/// MKV/FLV/TS-Aufnahmen ohne Neukodieren in MP4 umwandeln (im Hintergrund).
pub fn remux_dialog(s: &Arc<Shared>, st: &mut UiState) {
    let set = s.project.read().settings.clone();
    let Some(ff) = crate::output::find_ffmpeg(&set) else {
        st.toast("ffmpeg fehlt (für das Remuxen nötig)", true);
        return;
    };
    let Some(files) = crate::pick::FileDialog::new().key("remux").set_directory(&set.record_dir).add_filter("Aufnahmen", &["mkv", "flv", "ts", "mov", "m4v"]).pick_files() else { return };
    let log = s.clone();
    st.toast(format!("Remuxen von {} Datei(en) gestartet …", files.len()), false);
    std::thread::spawn(move || {
        for f in files {
            match crate::output::remux(&ff, &f) {
                Ok(out) => log.log(format!("Remux fertig: {}", out.display())),
                Err(e) => log.log(format!("Remux fehlgeschlagen ({}): {e}", f.display())),
            }
        }
        log.alerts.set("remux", crate::watchdog::Level::Info, "Remuxen fertig (siehe Protokoll)".to_string());
    });
}

fn log_window(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    if !st.show_log {
        return;
    }
    let mut open = true;
    egui::Window::new(RichText::new("Protokoll").strong()).open(&mut open).default_size([720.0, 420.0]).show(ctx, |ui| {
        ui.horizontal(|ui| {
            if ui.button("Kopieren").clicked() {
                ui.ctx().copy_text(s.log.lock().join("\n"));
            }
            if ui.button("Log-Ordner öffnen").clicked() {
                if let Some(d) = storage::log_path().parent() {
                    super::settings::open_folder(d);
                }
            }
            ui.label(RichText::new(storage::log_path().display().to_string()).size(10.5).color(glass::dim()));
        });
        ui.separator();
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            for l in s.log.lock().iter() {
                ui.label(RichText::new(l).monospace().size(11.0));
            }
        });
    });
    if !open {
        st.show_log = false;
    }
}
