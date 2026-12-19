//! Dialoge: Quelle hinzufügen und Einstellungen.

use super::glass;
use super::UiState;
use crate::model::SourceKind;
use crate::shared::Shared;
use crate::sources::{self, Choice};
use egui::RichText;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AddKind {
    AppAudio,
    AudioOut,
    AudioIn,
    Image,
    Slideshow,
    Browser,
    Color,
    Window,
    Media,
    Playlist,
    Monitor,
    Scene,
    Game,
    Text,
    Clock,
    Webcam,
    Network,
    Test,
}

/// Wie in OBS alphabetisch; eigene Zusätze am Ende.
pub const ADD_KINDS: &[(&str, AddKind)] = &[
    ("Anwendungs-Audio (z. B. Discord)", AddKind::AppAudio),
    ("Audioausgabeaufnahme", AddKind::AudioOut),
    ("Audioeingabeaufnahme", AddKind::AudioIn),
    ("Bild", AddKind::Image),
    ("Bilder-Diashow", AddKind::Slideshow),
    ("Bildschirmaufnahme", AddKind::Monitor),
    ("Browser", AddKind::Browser),
    ("Farbquelle", AddKind::Color),
    ("Fensteraufnahme", AddKind::Window),
    ("Medienquelle", AddKind::Media),
    ("Spielaufnahme", AddKind::Game),
    ("Szene", AddKind::Scene),
    ("Text", AddKind::Text),
    ("Uhr / Countdown", AddKind::Clock),
    ("Videoaufnahmegerät (Kamera, HDMI-Stick)", AddKind::Webcam),
    ("Wiedergabeliste (wie VLC-Quelle)", AddKind::Playlist),
    ("Superquelle (Netzwerk)", AddKind::Network),
    ("Testbild", AddKind::Test),
];

impl AddKind {
    pub fn default_name(&self) -> &'static str {
        match self {
            AddKind::AppAudio => "Anwendungs-Audio",
            AddKind::AudioOut => "Audioausgabe",
            AddKind::AudioIn => "Audioeingabe",
            AddKind::Image => "Bild",
            AddKind::Slideshow => "Diashow",
            AddKind::Browser => "Browser",
            AddKind::Color => "Farbquelle",
            AddKind::Window => "Fenster",
            AddKind::Media => "Medienquelle",
            AddKind::Playlist => "Wiedergabeliste",
            AddKind::Monitor => "Bildschirm",
            AddKind::Scene => "Szene",
            AddKind::Game => "Spiel",
            AddKind::Text => "Text",
            AddKind::Clock => "Countdown",
            AddKind::Webcam => "Kamera",
            AddKind::Network => "Superquelle",
            AddKind::Test => "Testbild",
        }
    }
    pub fn icon(&self) -> super::icons::Icon {
        use super::icons::Icon;
        match self {
            AddKind::AppAudio => Icon::Window,
            AddKind::AudioOut => Icon::Speaker,
            AddKind::AudioIn => Icon::Mic,
            AddKind::Image => Icon::Image,
            AddKind::Slideshow => Icon::Slides,
            AddKind::Browser => Icon::Globe,
            AddKind::Color => Icon::Color,
            AddKind::Window => Icon::Window,
            AddKind::Media | AddKind::Playlist => Icon::Film,
            AddKind::Monitor => Icon::Monitor,
            AddKind::Scene => Icon::Layers,
            AddKind::Game => Icon::Gamepad,
            AddKind::Text => Icon::Text,
            AddKind::Clock => Icon::Clock,
            AddKind::Webcam => Icon::Camera,
            AddKind::Network => Icon::Link,
            AddKind::Test => Icon::Pattern,
        }
    }
    /// Passt eine vorhandene Quelle zu diesem Typ (für „Vorhandene hinzufügen“)?
    fn matches(&self, k: &SourceKind) -> bool {
        matches!(
            (self, k),
            (AddKind::AppAudio, SourceKind::AppAudio { .. })
                | (AddKind::AudioOut, SourceKind::AudioOut { .. })
                | (AddKind::AudioIn, SourceKind::AudioIn { .. })
                | (AddKind::Image, SourceKind::Image { .. })
                | (AddKind::Slideshow, SourceKind::Slideshow(_))
                | (AddKind::Browser, SourceKind::Browser(_))
                | (AddKind::Color, SourceKind::Color { .. })
                | (AddKind::Window, SourceKind::Window { .. })
                | (AddKind::Media | AddKind::Playlist, SourceKind::Media(_))
                | (AddKind::Monitor, SourceKind::Monitor { .. })
                | (AddKind::Game, SourceKind::Game(_))
                | (AddKind::Text, SourceKind::Text { .. })
                | (AddKind::Clock, SourceKind::Clock(_))
                | (AddKind::Webcam, SourceKind::Webcam { .. })
                | (AddKind::Network, SourceKind::Network { .. })
                | (AddKind::Test, SourceKind::TestPattern)
        )
    }
}

/// Einträge für das Menü „Quelle hinzufügen“.
pub fn add_menu(ui: &mut egui::Ui, st: &mut UiState) {
    ui.set_min_width(250.0);
    for (label, kind) in ADD_KINDS {
        let r = ui.horizontal(|ui| {
            super::icons::show(ui, kind.icon(), 14.0, glass::dim());
            ui.add(egui::Button::new(*label).frame(false))
        });
        if r.inner.clicked() {
            st.add_dialog = Some(AddDialog::new(*kind));
            ui.close();
        }
    }
}

pub struct AddDialog {
    kind: AddKind,
    choices: Vec<Choice>,
    pick: usize,
    name: String,
    text: String,
    color: [u8; 4],
    /// Vorhandene Quelle verwenden (Index in `existing`).
    use_existing: Option<usize>,
    existing: Vec<crate::model::Item>,
    scene_pick: u64,
    url: String,
    game_any: bool,
}

impl AddDialog {
    pub fn new(kind: AddKind) -> Self {
        let choices = match kind {
            AddKind::Monitor => sources::list_monitors(),
            AddKind::Window | AddKind::Game => sources::list_windows(),
            AddKind::Webcam => sources::list_webcams(),
            AddKind::AudioIn => crate::audio::list_input_devices()
                .into_iter()
                .map(|d| Choice { label: d.clone(), kind: SourceKind::AudioIn { uid: 0, device: Some(d) } })
                .collect(),
            AddKind::AppAudio => crate::audio::app_capture::list_programs()
                .into_iter()
                .map(|p| Choice { label: p.clone(), kind: SourceKind::AppAudio { uid: 0, exe: p } })
                .collect(),
            AddKind::AudioOut => crate::audio::list_output_devices()
                .into_iter()
                .map(|d| Choice { label: d.clone(), kind: SourceKind::AudioOut { uid: 0, device: Some(d) } })
                .collect(),
            _ => vec![],
        };
        Self {
            kind,
            choices,
            pick: 0,
            name: kind.default_name().to_string(),
            text: "Dein Text".into(),
            color: [40, 44, 80, 255],
            use_existing: None,
            existing: vec![],
            scene_pick: 0,
            url: String::new(),
            game_any: true,
        }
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
    if d.existing.is_empty() {
        // Gleichartige Quellen aus allen Szenen (einmal je Quelle).
        let p = s.project.read();
        let mut seen = std::collections::HashSet::new();
        d.existing = p
            .scenes
            .iter()
            .flat_map(|sc| sc.items.iter())
            .filter(|i| d.kind.matches(&i.kind) && seen.insert(i.kind.key()))
            .cloned()
            .collect();
        if d.kind == AddKind::Scene {
            let active = p.active_scene().map(|x| x.id);
            d.scene_pick = p.scenes.iter().find(|x| Some(x.id) != active).map(|x| x.id).unwrap_or(0);
        }
    }
    let mut close = false;
    let mut add: Option<(String, SourceKind)> = None;
    let mut add_existing: Option<crate::model::Item> = None;
    let scenes: Vec<(u64, String)> = s.project.read().scenes.iter().map(|x| (x.id, x.name.clone())).collect();
    let active_scene = s.project.read().active_scene().map(|x| x.id);
    glass_window("Quelle hinzufügen").show(ctx, |ui| {
        ui.set_width(460.0);
        ui.horizontal(|ui| {
            super::icons::show(ui, d.kind.icon(), 18.0, glass::accent());
            ui.label(RichText::new(ADD_KINDS.iter().find(|x| x.1 == d.kind).map(|x| x.0).unwrap_or("")).strong());
        });
        ui.add_space(6.0);
        if !d.existing.is_empty() && d.kind != AddKind::Scene {
            ui.horizontal(|ui| {
                if ui.radio(d.use_existing.is_none(), "Neu erstellen").clicked() {
                    d.use_existing = None;
                }
                if ui.radio(d.use_existing.is_some(), "Vorhandene hinzufügen").clicked() {
                    d.use_existing = Some(0);
                }
            });
            ui.add_space(4.0);
        }
        if let Some(sel) = d.use_existing.as_mut() {
            egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                for (i, it) in d.existing.iter().enumerate() {
                    ui.radio_value(sel, i, &it.name);
                }
            });
            ui.label(RichText::new("Die Quelle läuft nur einmal und erscheint in beiden Szenen.").size(11.0).color(glass::dim()));
        } else {
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.text_edit_singleline(&mut d.name);
            });
            ui.add_space(6.0);
            match d.kind {
                AddKind::Monitor | AddKind::Window | AddKind::Webcam | AddKind::AudioIn | AddKind::AudioOut | AddKind::AppAudio => {
                    if matches!(d.kind, AddKind::AudioIn | AddKind::AudioOut) {
                        ui.radio_value(&mut d.pick, usize::MAX, "Standardgerät");
                    }
                    if d.choices.is_empty() {
                        let msg = if cfg!(windows) || matches!(d.kind, AddKind::AudioIn | AddKind::AudioOut) { "Nichts gefunden." } else { "Gibt es nur unter Windows." };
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
                AddKind::Game => {
                    ui.radio_value(&mut d.game_any, true, "Beliebige Vollbild-Anwendung");
                    ui.radio_value(&mut d.game_any, false, "Bestimmtes Fenster:");
                    if !d.game_any {
                        egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                            for (i, c) in d.choices.iter().enumerate() {
                                ui.radio_value(&mut d.pick, i, &c.label);
                            }
                        });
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
                AddKind::Slideshow => {
                    ui.label(RichText::new("Nach „Hinzufügen“ wählst du Bilder aus. Ordner und weitere Bilder kannst du danach in den Eigenschaften ergänzen.").color(glass::dim()));
                }
                AddKind::Media | AddKind::Playlist => {
                    ui.label(RichText::new(if d.kind == AddKind::Playlist { "Nach „Hinzufügen“ wählst du mehrere Dateien aus." } else { "Datei wählen oder eine Stream-Adresse eintragen:" }).color(glass::dim()));
                    if d.kind == AddKind::Media {
                        ui.add(egui::TextEdit::singleline(&mut d.url).hint_text("leer = Datei wählen · rtmp://, srt://, https://…").desired_width(f32::INFINITY));
                    }
                }
                AddKind::Browser => {
                    ui.add(egui::TextEdit::singleline(&mut d.url).hint_text("https://… (z. B. Chat, Alerts, Overlay)").desired_width(f32::INFINITY));
                }
                AddKind::Scene => {
                    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        for (id, n) in &scenes {
                            if Some(*id) == active_scene {
                                continue;
                            }
                            ui.radio_value(&mut d.scene_pick, *id, n);
                        }
                    });
                    if scenes.len() < 2 {
                        ui.label(RichText::new("Lege zuerst eine weitere Szene an.").color(glass::WARN));
                    }
                }
                AddKind::Clock => {
                    ui.label(RichText::new("Uhrzeit, Countdown oder Stoppuhr. Art und Ziel stellst du danach in den Eigenschaften ein.").color(glass::dim()));
                }
                AddKind::Network => {
                    ui.label(RichText::new("Signale einer Superquelle holst du am einfachsten im Panel „Superquelle“ → Empfangen.").color(glass::dim()));
                }
                AddKind::Test => {
                    ui.label(RichText::new("Bewegtes Testbild zum Ausprobieren von Aufnahme und Stream.").color(glass::dim()));
                }
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if glass::button(ui, &st.tex, "Hinzufügen", Some(glass::accent()), true, 120.0).clicked() {
                if let Some(i) = d.use_existing {
                    add_existing = d.existing.get(i).cloned();
                    close = true;
                } else {
                    let kind = make_kind(d, s);
                    if let Some(k) = kind {
                        add = Some((d.name.clone(), k));
                        close = true;
                    }
                }
            }
            if glass::button(ui, &st.tex, "Abbrechen", None, false, 100.0).clicked() {
                close = true;
            }
        });
    });
    if let Some(src) = add_existing {
        let mut p = s.project.write();
        let mut item = src.clone();
        item.id = p.new_id();
        item.group = None;
        let id = item.id;
        if let Some(sc) = p.active_scene_mut() {
            sc.items.push(item);
        }
        drop(p);
        s.touch();
        st.selected_item = Some(id);
    }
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
        st.focus_tab = Some(super::Tab::Properties);
    }
    if close {
        st.add_dialog = None;
    }
}

/// Baut aus den Eingaben im Dialog die neue Quelle (fragt bei Bedarf nach Dateien).
fn make_kind(d: &AddDialog, s: &Arc<Shared>) -> Option<SourceKind> {
    use crate::model::{BrowserCfg, ClockCfg, ClockMode, GameCfg, MediaCfg, SlideCfg};
    let video: Vec<&str> = crate::sources::media::MEDIA_EXT.to_vec();
    match d.kind {
        AddKind::Monitor | AddKind::Window | AddKind::Webcam | AddKind::AppAudio => d.choices.get(d.pick).map(|c| c.kind.clone()),
        AddKind::AudioIn | AddKind::AudioOut => {
            let dev = if d.pick == usize::MAX { None } else { d.choices.get(d.pick).and_then(|c| match &c.kind { SourceKind::AudioIn { device, .. } | SourceKind::AudioOut { device, .. } => device.clone(), _ => None }) };
            Some(if d.kind == AddKind::AudioIn { SourceKind::AudioIn { uid: 0, device: dev } } else { SourceKind::AudioOut { uid: 0, device: dev } })
        }
        AddKind::Game => {
            let window = if d.game_any {
                None
            } else {
                d.choices.get(d.pick).and_then(|c| match &c.kind { SourceKind::Window { title, process, .. } => Some((title.clone(), process.clone())), _ => None })
            };
            Some(SourceKind::Game(GameCfg { window, ..Default::default() }))
        }
        AddKind::Text => Some(SourceKind::Text { text: d.text.clone(), size: 72.0, color: [255, 255, 255, 255], shadow: true, ext: Default::default() }),
        AddKind::Color => Some(SourceKind::Color { color: d.color }),
        AddKind::Test => Some(SourceKind::TestPattern),
        AddKind::Image => rfd::FileDialog::new()
            .add_filter("Bilder", crate::sources::slideshow::IMAGE_EXT)
            .pick_file()
            .map(|f| SourceKind::Image { path: f.to_string_lossy().to_string() }),
        AddKind::Slideshow => rfd::FileDialog::new()
            .add_filter("Bilder", crate::sources::slideshow::IMAGE_EXT)
            .pick_files()
            .map(|f| SourceKind::Slideshow(SlideCfg { files: f.into_iter().map(|p| p.to_string_lossy().to_string()).collect(), ..Default::default() })),
        AddKind::Media => {
            if crate::sources::media::is_url(d.url.trim()) {
                Some(SourceKind::Media(MediaCfg { files: vec![d.url.trim().to_string()], restart_on_active: false, hide_at_end: false, ..Default::default() }))
            } else {
                rfd::FileDialog::new()
                    .add_filter("Video und Audio", &video)
                    .pick_file()
                    .map(|f| SourceKind::Media(MediaCfg { files: vec![f.to_string_lossy().to_string()], ..Default::default() }))
            }
        }
        AddKind::Playlist => rfd::FileDialog::new()
            .add_filter("Video und Audio", &video)
            .pick_files()
            .map(|f| SourceKind::Media(MediaCfg { files: f.into_iter().map(|p| p.to_string_lossy().to_string()).collect(), looping: true, restart_on_active: false, ..Default::default() })),
        AddKind::Browser => {
            let url = if d.url.trim().is_empty() { BrowserCfg::default().url } else { d.url.trim().to_string() };
            let (w, h) = { let p = s.project.read(); (p.settings.width.min(1920), p.settings.height.min(1080)) };
            Some(SourceKind::Browser(BrowserCfg { url, width: w / 2, height: h / 2, ..Default::default() }))
        }
        AddKind::Scene => (d.scene_pick != 0).then_some(SourceKind::SceneRef { scene: d.scene_pick }),
        AddKind::Clock => Some(SourceKind::Clock(ClockCfg { mode: ClockMode::CountdownFor, ..Default::default() })),
        AddKind::Network => Some(SourceKind::Network { host: String::new(), feed: String::new(), code: String::new() }),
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
