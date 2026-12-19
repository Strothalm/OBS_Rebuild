//! Dialoge: Quelle hinzufügen und Einstellungen.

use super::glass;
use super::UiState;
use crate::model::SourceKind;
use crate::shared::Shared;
use crate::sources::{self, Choice};
use egui::RichText;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
pub enum AddKind {
    Monitor,
    Window,
    Webcam,
    Image,
    Text,
    Color,
    Test,
}

pub const ADD_KINDS: &[(&str, AddKind)] = &[
    ("Bildschirm", AddKind::Monitor),
    ("Fenster", AddKind::Window),
    ("Kamera", AddKind::Webcam),
    ("Bild", AddKind::Image),
    ("Text", AddKind::Text),
    ("Farbfläche", AddKind::Color),
    ("Testbild", AddKind::Test),
];

pub struct AddDialog {
    kind: AddKind,
    choices: Vec<Choice>,
    pick: usize,
    name: String,
    text: String,
    color: [u8; 4],
}

impl AddDialog {
    pub fn new(kind: AddKind) -> Self {
        let choices = match kind {
            AddKind::Monitor => sources::list_monitors(),
            AddKind::Window => sources::list_windows(),
            AddKind::Webcam => sources::list_webcams(),
            _ => vec![],
        };
        let name = match kind {
            AddKind::Monitor => "Bildschirm",
            AddKind::Window => "Fenster",
            AddKind::Webcam => "Kamera",
            AddKind::Image => "Bild",
            AddKind::Text => "Text",
            AddKind::Color => "Farbfläche",
            AddKind::Test => "Testbild",
        }
        .to_string();
        Self { kind, choices, pick: 0, name, text: "Dein Text".into(), color: [40, 44, 80, 255] }
    }
}

pub fn glass_window(title: &str) -> egui::Window<'_> {
    egui::Window::new(RichText::new(title).strong())
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .frame(
            egui::Frame::window(&egui::Style::default())
                .fill(if glass::is_light() { egui::Color32::from_rgb(250, 250, 252) } else { egui::Color32::from_rgb(16, 16, 18) })
                .stroke(egui::Stroke::new(1.0, glass::fg(28)))
                .corner_radius(18)
                .inner_margin(18),
        )
}

pub fn show(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    add_dialog(ctx, s, st);
    share_dialog(ctx, s, st);
    offer_dialog(ctx, s, st);
}

fn add_dialog(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(d) = st.add_dialog.as_mut() else { return };
    let mut close = false;
    let mut add: Option<(String, SourceKind)> = None;
    glass_window("Quelle hinzufügen").show(ctx, |ui| {
        ui.set_width(440.0);
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut d.name);
        });
        ui.add_space(6.0);
        match d.kind {
            AddKind::Monitor | AddKind::Window | AddKind::Webcam => {
                if d.choices.is_empty() {
                    let msg = if cfg!(windows) { "Nichts gefunden." } else { "Bildschirm-, Fenster- und Kameraaufnahme gibt es nur unter Windows." };
                    ui.label(RichText::new(msg).color(glass::WARN));
                } else {
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        for (i, c) in d.choices.iter().enumerate() {
                            ui.radio_value(&mut d.pick, i, &c.label);
                        }
                    });
                }
                if ui.button("Liste aktualisieren").clicked() {
                    let keep = d.name.clone();
                    *d = AddDialog::new(d.kind);
                    d.name = keep;
                }
            }
            AddKind::Text => {
                ui.add(egui::TextEdit::multiline(&mut d.text).desired_rows(2).desired_width(f32::INFINITY));
            }
            AddKind::Color => {
                ui.horizontal(|ui| {
                    ui.label("Farbe");
                    ui.color_edit_button_srgba_unmultiplied(&mut d.color);
                });
            }
            AddKind::Image => {
                ui.label(RichText::new("Nach „Hinzufügen“ wählst du die Bilddatei aus.").color(glass::dim()));
            }
            AddKind::Test => {
                ui.label(RichText::new("Bewegtes Testbild zum Ausprobieren von Aufnahme und Stream.").color(glass::dim()));
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if glass::button(ui, &st.tex, "Hinzufügen", Some(glass::accent()), true, 120.0).clicked() {
                let kind = match d.kind {
                    AddKind::Monitor | AddKind::Window | AddKind::Webcam => d.choices.get(d.pick).map(|c| c.kind.clone()),
                    AddKind::Text => Some(SourceKind::Text { text: d.text.clone(), size: 72.0, color: [255, 255, 255, 255], shadow: true }),
                    AddKind::Color => Some(SourceKind::Color { color: d.color }),
                    AddKind::Test => Some(SourceKind::TestPattern),
                    AddKind::Image => rfd::FileDialog::new()
                        .add_filter("Bilder", &["png", "jpg", "jpeg"])
                        .pick_file()
                        .map(|f| SourceKind::Image { path: f.to_string_lossy().to_string() }),
                };
                if let Some(k) = kind {
                    add = Some((d.name.clone(), k));
                    close = true;
                }
            }
            if glass::button(ui, &st.tex, "Abbrechen", None, false, 100.0).clicked() {
                close = true;
            }
        });
    });
    if let Some((name, kind)) = add {
        let mut p = s.project.write();
        let item = p.new_item(name, kind);
        let id = item.id;
        if let Some(sc) = p.active_scene_mut() {
            sc.items.push(item);
        }
        drop(p);
        s.touch();
        st.selected_item = Some(id);
    }
    if close {
        st.add_dialog = None;
    }
}

// ---------------------------------------------------------------- Teilen, Export, Import

pub struct ShareDialog {
    scenes: Vec<(u64, String, bool)>,
    with_tracks: bool,
    pub to_peers: bool,
}

impl ShareDialog {
    pub fn new(s: &Arc<Shared>) -> Self {
        let p = s.project.read();
        Self { scenes: p.scenes.iter().map(|sc| (sc.id, sc.name.clone(), true)).collect(), with_tracks: false, to_peers: false }
    }
}

fn share_dialog(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(d) = st.share.as_mut() else { return };
    let connected = st.net.view.lock().mode != crate::net::Mode::Off;
    let mut close = false;
    let mut action: Option<bool> = None; // true = an Geräte, false = als Datei
    glass_window("Szenen teilen").show(ctx, |ui| {
        ui.set_width(420.0);
        ui.label(RichText::new("Wähle aus, was du weitergeben willst. Bilder werden mitgeschickt.").color(glass::dim()));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.small_button("Alle").clicked() {
                d.scenes.iter_mut().for_each(|x| x.2 = true);
            }
            if ui.small_button("Keine").clicked() {
                d.scenes.iter_mut().for_each(|x| x.2 = false);
            }
        });
        egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
            for (_, name, on) in d.scenes.iter_mut() {
                ui.checkbox(on, name.as_str());
            }
        });
        ui.add_space(4.0);
        ui.checkbox(&mut d.with_tracks, "Audiospuren mit Effekten und Voice-Changer mitgeben");
        ui.add_space(10.0);
        let any = d.scenes.iter().any(|x| x.2);
        ui.horizontal(|ui| {
            if connected {
                if glass::button(ui, &st.tex, "An verbundene Geräte senden", Some(glass::accent()), any, 0.0).clicked() && any {
                    action = Some(true);
                }
            }
            if glass::button(ui, &st.tex, "Als Datei speichern …", if connected { None } else { Some(glass::accent()) }, !connected && any, 0.0).clicked() && any {
                action = Some(false);
            }
            if glass::button(ui, &st.tex, "Abbrechen", None, false, 0.0).clicked() {
                close = true;
            }
        });
        if !connected {
            ui.label(RichText::new("Die Datei kann die andere Person über Datei → Paket importieren öffnen. Direkt senden geht, wenn ihr unter „Zusammenarbeit“ verbunden seid.").size(10.5).color(glass::dim()));
        }
    });
    if let Some(to_peers) = action {
        let ids: Vec<u64> = d.scenes.iter().filter(|x| x.2).map(|x| x.0).collect();
        let pkg = crate::exchange::make_package(&s.project.read(), &ids, d.with_tracks, &st.collab_name);
        let summary = pkg.summary();
        if to_peers {
            st.net.send(crate::net::Cmd::SendPackage(pkg));
            st.toast(format!("Gesendet: {summary}"), false);
            close = true;
        } else if let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("Szenen.{}", crate::exchange::PACKAGE_EXT))
            .add_filter("mlgrt-Paket", &[crate::exchange::PACKAGE_EXT])
            .save_file()
        {
            match std::fs::write(&path, serde_json::to_string(&pkg).unwrap_or_default()) {
                Ok(()) => st.toast(format!("Gespeichert: {summary}"), false),
                Err(e) => st.toast(format!("Speichern fehlgeschlagen: {e}"), true),
            }
            close = true;
        }
    }
    if close {
        st.share = None;
    }
}

fn offer_dialog(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let first = st.net.offers.lock().first().map(|(f, p)| (f.clone(), p.summary()));
    let Some((from, summary)) = first else { return };
    let mut decision: Option<bool> = None;
    glass_window("Szenen empfangen").show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(format!("{from} schickt dir {summary}."));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if glass::button(ui, &st.tex, "Importieren", Some(glass::accent()), true, 120.0).clicked() {
                decision = Some(true);
            }
            if glass::button(ui, &st.tex, "Ablehnen", None, false, 100.0).clicked() {
                decision = Some(false);
            }
        });
    });
    if let Some(take) = decision {
        let (_, pkg) = st.net.offers.lock().remove(0);
        if take {
            let msg = crate::exchange::import_package(&mut s.project.write(), &pkg);
            s.touch();
            st.toast(msg, false);
        }
    }
}

pub fn import_file(s: &Arc<Shared>, st: &mut UiState) {
    let Some(path) = rfd::FileDialog::new().add_filter("mlgrt-Paket", &[crate::exchange::PACKAGE_EXT, "json"]).pick_file() else { return };
    let res = std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str::<crate::exchange::Package>(&t).map_err(|_| "Keine gültige mlgrt-Paketdatei".to_string()));
    match res {
        Ok(pkg) => {
            let msg = crate::exchange::import_package(&mut s.project.write(), &pkg);
            s.touch();
            st.toast(msg, false);
        }
        Err(e) => st.toast(e, true),
    }
}

pub fn export_obs(s: &Arc<Shared>, st: &mut UiState) {
    let Some(path) = rfd::FileDialog::new().set_file_name("mlgrt-Broadcast.json").add_filter("OBS-Szenensammlung", &["json"]).save_file() else { return };
    let name = path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "mlgrt-Broadcast".into());
    let (json, lost) = {
        let p = s.project.read();
        (crate::exchange::to_obs(&p, &name), crate::exchange::obs_unsupported(&p))
    };
    match std::fs::write(&path, serde_json::to_string_pretty(&json).unwrap_or_default()) {
        Ok(()) => {
            let mut msg = "Exportiert. In OBS: Szenensammlung → Importieren.".to_string();
            if !lost.is_empty() {
                msg.push_str(&format!("\nOBS kennt nicht: {}", lost.join("; ")));
            }
            st.toast(msg, false);
        }
        Err(e) => st.toast(format!("Export fehlgeschlagen: {e}"), true),
    }
}
