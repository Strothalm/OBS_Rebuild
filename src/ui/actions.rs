//! Aktionen, die an mehreren Stellen ausgelöst werden: Aufnahme, Stream, Löschen –
//! auf Wunsch mit Sicherheitsabfrage wie in OBS.

use super::glass;
use super::UiState;
use crate::output;
use crate::shared::Shared;
use egui::RichText;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    StartStream,
    StopStream,
    StopRecording,
    DeleteScene(u64),
    DeleteItems(Vec<u64>),
    DeleteGroup(u64),
}

pub struct Confirm {
    pub title: String,
    pub text: String,
    pub ok: String,
    pub action: Pending,
}

fn scene_name(s: &Arc<Shared>) -> String {
    s.project.read().active_scene().map(|sc| sc.name.clone()).unwrap_or_default()
}

pub fn toggle_recording(s: &Arc<Shared>, st: &mut UiState) {
    let running = s.outputs.lock().rec.is_some();
    if running {
        if s.project.read().settings.general.confirm_rec_stop {
            ask(st, "Aufnahme beenden?", "Die laufende Aufnahme wird beendet und gespeichert.", "Beenden", Pending::StopRecording);
        } else {
            run(s, st, Pending::StopRecording);
        }
    } else {
        start_recording(s, st);
    }
}

fn start_recording(s: &Arc<Shared>, st: &mut UiState) {
    let settings = s.project.read().settings.clone();
    let scene = scene_name(s);
    let r = output::start_recording(&mut s.outputs.lock(), &settings, &scene);
    match r {
        Ok(path) => {
            s.rec_wanted.store(true, std::sync::atomic::Ordering::Relaxed);
            st.toast(format!("Aufnahme läuft: {path}"), false)
        }
        Err(e) => st.toast(e, true),
    }
}

pub fn toggle_stream(s: &Arc<Shared>, st: &mut UiState) {
    let running = s.outputs.lock().stream.is_some();
    let g = s.project.read().settings.general.clone();
    match (running, g.confirm_stream_stop, g.confirm_stream_start) {
        (true, true, _) => ask(st, "Stream beenden?", "Die Zuschauer sehen danach nichts mehr.", "Stream beenden", Pending::StopStream),
        (true, false, _) => run(s, st, Pending::StopStream),
        (false, _, true) => ask(st, "Stream starten?", "mlgrt-Broadcast geht jetzt live.", "Live gehen", Pending::StartStream),
        (false, _, false) => run(s, st, Pending::StartStream),
    }
}

pub fn ask(st: &mut UiState, title: &str, text: &str, ok: &str, action: Pending) {
    st.confirm = Some(Confirm { title: title.into(), text: text.into(), ok: ok.into(), action });
}

pub fn run(s: &Arc<Shared>, st: &mut UiState, a: Pending) {
    match a {
        Pending::StartStream => {
            let settings = s.project.read().settings.clone();
            let r = output::start_stream(&mut s.outputs.lock(), &settings);
            match r {
                Ok(()) => {
                    s.stream_wanted.store(true, std::sync::atomic::Ordering::Relaxed);
                    st.toast("Stream startet …", false);
                    if settings.general.auto_record_with_stream && s.outputs.lock().rec.is_none() {
                        start_recording(s, st);
                        st.auto_recording = true;
                    }
                }
                Err(e) => st.toast(e, true),
            }
        }
        Pending::StopStream => {
            s.stream_wanted.store(false, std::sync::atomic::Ordering::Relaxed);
            output::stop_stream(&mut s.outputs.lock());
            st.toast("Stream beendet", false);
            let stop_rec = s.project.read().settings.general.stop_record_with_stream;
            if st.auto_recording && stop_rec {
                s.rec_wanted.store(false, std::sync::atomic::Ordering::Relaxed);
                output::stop_recording(&mut s.outputs.lock());
                st.toast("Stream beendet, Aufnahme gespeichert", false);
            }
            st.auto_recording = false;
        }
        Pending::StopRecording => {
            s.rec_wanted.store(false, std::sync::atomic::Ordering::Relaxed);
            output::stop_recording(&mut s.outputs.lock());
            st.auto_recording = false;
            st.toast("Aufnahme gespeichert", false);
        }
        Pending::DeleteScene(id) => {
            let mut p = s.project.write();
            if p.scenes.len() <= 1 {
                drop(p);
                st.toast("Die letzte Szene kann nicht entfernt werden", true);
                return;
            }
            if let Some(i) = p.scenes.iter().position(|sc| sc.id == id) {
                let active_id = p.active_scene().map(|sc| sc.id);
                p.scenes.remove(i);
                p.active = active_id.and_then(|a| p.scenes.iter().position(|sc| sc.id == a)).unwrap_or(i.min(p.scenes.len() - 1));
            }
            drop(p);
            if *s.studio_scene.lock() == Some(id) {
                *s.studio_scene.lock() = None;
            }
            s.touch();
        }
        Pending::DeleteItems(ids) => {
            let mut p = s.project.write();
            if let Some(sc) = p.active_scene_mut() {
                sc.items.retain(|i| !ids.contains(&i.id));
            }
            drop(p);
            st.selected_item = None;
            s.touch();
        }
        Pending::DeleteGroup(gid) => {
            // Gruppe auflösen, die Quellen bleiben erhalten.
            let mut p = s.project.write();
            if let Some(sc) = p.active_scene_mut() {
                sc.groups.retain(|g| g.id != gid);
                for it in sc.items.iter_mut() {
                    if it.group == Some(gid) {
                        it.group = None;
                    }
                }
            }
            drop(p);
            s.touch();
        }
    }
}

pub fn confirm_dialog(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(c) = &st.confirm else { return };
    let (title, text, ok, action) = (c.title.clone(), c.text.clone(), c.ok.clone(), c.action.clone());
    let mut decided: Option<bool> = None;
    super::dialogs::glass_window(&title).order(egui::Order::Foreground).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(RichText::new(&text).size(13.5));
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let danger = matches!(action, Pending::StopStream | Pending::DeleteScene(_) | Pending::DeleteItems(_) | Pending::StopRecording);
            if glass::button(ui, &st.tex, &ok, Some(if danger { glass::REC } else { glass::accent() }), true, 120.0).clicked() {
                decided = Some(true);
            }
            if glass::button(ui, &st.tex, "Abbrechen", None, false, 100.0).clicked() {
                decided = Some(false);
            }
        });
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        decided = Some(false);
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
        decided = Some(true);
    }
    if let Some(yes) = decided {
        st.confirm = None;
        if yes {
            run(s, st, action);
        }
    }
}

/// Fragt vor dem Entfernen einer Szene nach.
pub fn delete_scene(s: &Arc<Shared>, st: &mut UiState, id: u64) {
    let name = s.project.read().scenes.iter().find(|sc| sc.id == id).map(|sc| sc.name.clone()).unwrap_or_default();
    ask(st, "Szene entfernen?", &format!("Soll die Szene „{name}“ mit allen Quellen wirklich entfernt werden? Das lässt sich mit Strg+Z rückgängig machen."), "Entfernen", Pending::DeleteScene(id));
}

pub fn delete_items(s: &Arc<Shared>, st: &mut UiState, ids: Vec<u64>) {
    let names: Vec<String> = {
        let p = s.project.read();
        p.active_scene().map(|sc| sc.items.iter().filter(|i| ids.contains(&i.id)).map(|i| i.name.clone()).collect()).unwrap_or_default()
    };
    if names.is_empty() {
        return;
    }
    let what = if names.len() == 1 { format!("die Quelle „{}“", names[0]) } else { format!("{} Quellen", names.len()) };
    ask(st, "Quelle entfernen?", &format!("Soll {what} aus dieser Szene entfernt werden?"), "Entfernen", Pending::DeleteItems(ids));
}

/// Wiederholungspuffer speichern (die letzten Sekunden als Datei).
pub fn save_replay(s: &Arc<Shared>, st: &mut UiState) {
    let set = s.project.read().settings.clone();
    match crate::output::save_replay(&mut s.outputs.lock(), &set) {
        Ok(msg) => st.toast(msg, false),
        Err(e) => st.toast(e, true),
    }
}

/// Aufnahme pausieren bzw. fortsetzen.
pub fn toggle_pause(s: &Arc<Shared>, st: &mut UiState) {
    match crate::output::toggle_pause(&mut s.outputs.lock()) {
        Ok(true) => st.toast("Aufnahme pausiert", false),
        Ok(false) => st.toast("Aufnahme läuft weiter", false),
        Err(e) => st.toast(e, true),
    }
}

/// Aktion eines abgelaufenen Countdowns/Weckers ausführen (ohne Rückfragen, er ist ja eingestellt).
pub fn clock_action(s: &Arc<Shared>, st: &mut UiState, uid: u64) {
    use crate::model::{ClockAction, SourceKind};
    let (action, name, beep) = {
        let p = s.project.read();
        let found = p.scenes.iter().flat_map(|sc| sc.items.iter()).find_map(|i| match &i.kind {
            SourceKind::Clock(c) if c.uid == uid => Some((c.action.clone(), i.name.clone(), c.beep)),
            _ => None,
        });
        let Some(f) = found else { return };
        f
    };
    if beep {
        s.alerts.test_beep();
    }
    let rec = s.outputs.lock().rec.is_some();
    let live = s.outputs.lock().stream.is_some();
    match action {
        ClockAction::None => {}
        ClockAction::SwitchScene(id) => {
            let idx = s.project.read().scenes.iter().position(|x| x.id == id);
            if let Some(i) = idx {
                super::on_air::cut_to(s, i);
                st.toast(format!("„{name}“ abgelaufen: Szene gewechselt"), false);
            }
        }
        ClockAction::StartRecording if !rec => start_recording(s, st),
        ClockAction::StopRecording if rec => run(s, st, Pending::StopRecording),
        ClockAction::StartStream if !live => run(s, st, Pending::StartStream),
        ClockAction::StopStream if live => run(s, st, Pending::StopStream),
        ClockAction::ToggleItem(id) => {
            if let Some(it) = s.project.write().find_item_mut(id) {
                it.visible = !it.visible;
            }
            s.touch();
        }
        _ => {}
    }
    s.log(format!("Uhr „{name}“ abgelaufen → {}", action.label()));
}
