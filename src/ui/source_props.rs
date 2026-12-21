//! Eigenschaften der einzelnen Quellentypen (wie die Eigenschaften-Dialoge in OBS)
//! und die Mediensteuerung (Abspielen, Pause, Stopp, Weiter, Springen).

use super::glass;
use super::icons::{self, Icon};
use super::UiState;
use crate::model::{
    ClockMode, HAlign, MediaCfg, SlideCfg, SlideTransition, SourceKind, TextCase, TextExt, VAlign, Visibility,
};
use crate::shared::Shared;
use crate::sources::media::{self, Cmd};
use egui::{RichText, Ui};
use std::sync::Arc;

const VIDEO_FILTER: &[&str] = &["mp4", "m4v", "mov", "mkv", "webm", "avi", "flv", "ts", "mts", "mpg", "mpeg", "wmv", "gif"];
const AUDIO_FILTER: &[&str] = &["mp3", "aac", "m4a", "ogg", "opus", "wav", "flac", "wma"];

fn grid(ui: &mut Ui, id: &str, f: impl FnOnce(&mut Ui)) {
    egui::Grid::new(id).num_columns(2).spacing([12.0, 7.0]).show(ui, f);
}

fn toggle_row(ui: &mut Ui, label: &str, v: &mut bool) {
    ui.label(label);
    glass::toggle(ui, v);
    ui.end_row();
}

/// Datei- und Ordnerliste mit Hinzufügen, Entfernen und Verschieben (wie in OBS).
fn file_list(ui: &mut Ui, id: &str, files: &mut Vec<String>, exts: &[(&str, &[&str])], allow_url: bool, url_buf: &mut String) -> bool {
    let mut changed = false;
    let mut remove = None;
    let mut swap = None;
    egui::Frame::new().fill(glass::fg(8)).corner_radius(8).inner_margin(6.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if files.is_empty() {
            ui.label(RichText::new("Noch keine Einträge").color(glass::dim()).size(11.5));
        }
        for (i, f) in files.iter().enumerate() {
            ui.horizontal(|ui| {
                let is_dir = std::path::Path::new(f).is_dir();
                icons::show(ui, if media::is_url(f) { Icon::Globe } else if is_dir { Icon::Folder } else { Icon::Film }, 13.0, glass::dim());
                let name = std::path::Path::new(f).file_name().map(|n| n.to_string_lossy().to_string()).filter(|_| !media::is_url(f)).unwrap_or(f.clone());
                ui.add(egui::Label::new(RichText::new(name).size(12.0)).truncate()).on_hover_text(f);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("✕").on_hover_text("Entfernen").clicked() {
                        remove = Some(i);
                    }
                    if i + 1 < files.len() && ui.small_button("↓").clicked() {
                        swap = Some((i, i + 1));
                    }
                    if i > 0 && ui.small_button("↑").clicked() {
                        swap = Some((i - 1, i));
                    }
                });
            });
        }
    });
    if let Some(i) = remove {
        files.remove(i);
        changed = true;
    }
    if let Some((a, b)) = swap {
        files.swap(a, b);
        changed = true;
    }
    ui.horizontal(|ui| {
        if ui.button("+ Dateien …").clicked() {
            let mut d = crate::pick::FileDialog::new();
            for (name, e) in exts {
                d = d.add_filter(*name, e);
            }
            if let Some(list) = d.pick_files() {
                files.extend(list.into_iter().map(|p| p.to_string_lossy().to_string()));
                changed = true;
            }
        }
        if ui.button("+ Ordner …").clicked() {
            if let Some(dir) = crate::pick::FileDialog::new().pick_folder() {
                files.push(dir.to_string_lossy().to_string());
                changed = true;
            }
        }
    });
    if allow_url {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(url_buf).hint_text("rtmp://, srt://, https://… (Netzwerk-Stream)").desired_width(ui.available_width() - 70.0));
            if ui.button("+ Adresse").clicked() && media::is_url(url_buf.trim()) {
                files.push(url_buf.trim().to_string());
                url_buf.clear();
                changed = true;
            }
        });
    }
    let _ = id;
    changed
}

/// Schrift, Farben, Kontur, Hintergrund, Ausrichtung … (gemeinsam für Text und Uhr).
pub fn text_style(ui: &mut Ui, id: &str, size: &mut f32, color: &mut [u8; 4], shadow: &mut bool, ext: &mut TextExt) {
    grid(ui, &format!("{id}-style"), |ui| {
        ui.label("Schriftart");
        let fonts = crate::sources::text::list_fonts();
        let current = if ext.font.is_empty() {
            "Standard (Segoe UI Fett)".to_string()
        } else {
            fonts.iter().find(|(_, p)| *p == ext.font).map(|(n, _)| n.clone()).unwrap_or_else(|| ext.font.clone())
        };
        egui::ComboBox::from_id_salt(format!("{id}-font")).selected_text(current).width(220.0).height(360.0).show_ui(ui, |ui| {
            if ui.selectable_label(ext.font.is_empty(), "Standard (Segoe UI Fett)").clicked() {
                ext.font.clear();
            }
            for (name, path) in &fonts {
                if ui.selectable_label(ext.font == *path, name).clicked() {
                    ext.font = path.clone();
                }
            }
        });
        ui.end_row();
        ui.label("Größe");
        ui.add(egui::DragValue::new(size).range(6.0..=600.0).suffix(" px"));
        ui.end_row();
        ui.label("Farbe");
        ui.horizontal(|ui| {
            ui.color_edit_button_srgba_unmultiplied(color);
            ui.checkbox(&mut ext.gradient, "Verlauf");
            if ext.gradient {
                ui.color_edit_button_srgba_unmultiplied(&mut ext.color2);
            }
        });
        ui.end_row();
        ui.label("Hintergrund");
        ui.horizontal(|ui| {
            ui.color_edit_button_srgba_unmultiplied(&mut ext.bg);
            ui.label(RichText::new(if ext.bg[3] == 0 { "durchsichtig" } else { "" }).size(11.0).color(glass::dim()));
        });
        ui.end_row();
        ui.label("Kontur");
        ui.horizontal(|ui| {
            glass::toggle(ui, &mut ext.outline);
            if ext.outline {
                ui.add(egui::DragValue::new(&mut ext.outline_size).range(1.0..=40.0).suffix(" px"));
                ui.color_edit_button_srgba_unmultiplied(&mut ext.outline_color);
            }
        });
        ui.end_row();
        toggle_row(ui, "Schatten", shadow);
        toggle_row(ui, "Kantenglättung", &mut ext.antialias);
        ui.label("Schreibweise");
        egui::ComboBox::from_id_salt(format!("{id}-case"))
            .selected_text(match ext.case {
                TextCase::None => "unverändert",
                TextCase::Upper => "GROSSBUCHSTABEN",
                TextCase::Lower => "kleinbuchstaben",
                TextCase::Title => "Jedes Wort Groß",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut ext.case, TextCase::None, "unverändert");
                ui.selectable_value(&mut ext.case, TextCase::Upper, "GROSSBUCHSTABEN");
                ui.selectable_value(&mut ext.case, TextCase::Lower, "kleinbuchstaben");
                ui.selectable_value(&mut ext.case, TextCase::Title, "Jedes Wort Groß");
            });
        ui.end_row();
        ui.label("Ausrichtung");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut ext.align, HAlign::Left, "Links");
            ui.selectable_value(&mut ext.align, HAlign::Center, "Mitte");
            ui.selectable_value(&mut ext.align, HAlign::Right, "Rechts");
        });
        ui.end_row();
        toggle_row(ui, "Senkrecht", &mut ext.vertical);
        ui.label("Eigene Größe");
        ui.horizontal(|ui| {
            let mut on = ext.extents.is_some();
            if glass::toggle(ui, &mut on).changed() {
                ext.extents = if on { Some((600, 200)) } else { None };
            }
            if let Some((w, h)) = ext.extents.as_mut() {
                ui.add(egui::DragValue::new(w).range(16..=8192).suffix(" px"));
                ui.label("×");
                ui.add(egui::DragValue::new(h).range(16..=8192).suffix(" px"));
            }
        });
        ui.end_row();
        if ext.extents.is_some() {
            toggle_row(ui, "Umbrechen", &mut ext.wrap);
            ui.label("Senkrecht ausrichten");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut ext.valign, VAlign::Top, "Oben");
                ui.selectable_value(&mut ext.valign, VAlign::Middle, "Mitte");
                ui.selectable_value(&mut ext.valign, VAlign::Bottom, "Unten");
            });
            ui.end_row();
        }
    });
}

/// Steuerleiste für Medien, Diashow und Countdown.
pub fn media_controls(ui: &mut Ui, uid: u64, kind: &SourceKind) {
    let st = media::state(uid).unwrap_or_default();
    let btn = |ui: &mut Ui, icon: Icon, tip: &str| glass::icon_button(ui, icon, false, glass::accent(), tip).clicked();
    ui.horizontal(|ui| {
        let is_media = matches!(kind, SourceKind::Media(_));
        let multi = st.count > 1 || matches!(kind, SourceKind::Slideshow(_));
        if multi && btn(ui, Icon::SkipPrev, "Zurück") {
            media::send(uid, Cmd::Prev);
        }
        if btn(ui, if st.playing { Icon::Pause } else { Icon::Play }, if st.playing { "Pause" } else { "Abspielen" }) {
            media::send(uid, if st.playing { Cmd::Pause } else { Cmd::Play });
        }
        if btn(ui, Icon::Stop, "Stopp") {
            media::send(uid, Cmd::Stop);
        }
        if btn(ui, Icon::Restart, "Neu starten") {
            media::send(uid, Cmd::Restart);
        }
        if multi && btn(ui, Icon::SkipNext, "Weiter") {
            media::send(uid, Cmd::Next);
        }
        if is_media {
            let fmt = |t: f64| {
                let t = t.max(0.0) as u64;
                if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60) } else { format!("{:02}:{:02}", t / 60, t % 60) }
            };
            ui.label(RichText::new(format!("{} / {}", fmt(st.pos), if st.dur > 0.0 { fmt(st.dur) } else { "live".into() })).monospace().size(11.5));
        }
    });
    if let SourceKind::Media(_) = kind {
        if st.dur > 0.0 {
            let mut pos = st.pos as f32;
            let r = ui.add(egui::Slider::new(&mut pos, 0.0..=st.dur as f32).show_value(false));
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                media::send(uid, Cmd::Seek(pos as f64));
            }
        }
    }
    if !st.title.is_empty() {
        let line = if st.count > 1 { format!("{} ({} / {})", st.title, st.index + 1, st.count) } else { st.title.clone() };
        ui.label(RichText::new(line).size(11.0).color(glass::dim()));
    }
}

/// Eigenschaften je Quellentyp. Rückgabe: Größe neu ans Seitenverhältnis anpassen.
pub fn kind_properties(ui: &mut Ui, s: &Arc<Shared>, st: &mut UiState, kind: &mut SourceKind) -> bool {
    let mut refit = false;
    match kind {
        SourceKind::Text { text, size, color, shadow, ext } => {
            grid(ui, "text-src", |ui| {
                ui.label("Aus Datei lesen");
                ui.horizontal(|ui| {
                    let mut on = !ext.from_file.is_empty();
                    if glass::toggle(ui, &mut on).changed() {
                        if on {
                            if let Some(f) = crate::pick::FileDialog::new().add_filter("Text", &["txt", "log", "csv"]).pick_file() {
                                ext.from_file = f.to_string_lossy().to_string();
                            }
                        } else {
                            ext.from_file.clear();
                        }
                    }
                    if !ext.from_file.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&ext.from_file).size(11.0).color(glass::dim())).truncate());
                    }
                });
                ui.end_row();
                if !ext.from_file.is_empty() {
                    ui.label("Chatlog-Modus");
                    ui.horizontal(|ui| {
                        glass::toggle(ui, &mut ext.chatlog);
                        if ext.chatlog {
                            ui.add(egui::DragValue::new(&mut ext.chatlog_lines).range(1..=100).suffix(" Zeilen"));
                        }
                    });
                    ui.end_row();
                }
            });
            if ext.from_file.is_empty() {
                ui.add(egui::TextEdit::multiline(text).desired_rows(3).desired_width(f32::INFINITY));
            }
            text_style(ui, "text", size, color, shadow, ext);
        }
        SourceKind::Color { color } => {
            grid(ui, "color-src", |ui| {
                ui.label("Farbe");
                ui.color_edit_button_srgba_unmultiplied(color);
                ui.end_row();
            });
        }
        SourceKind::Image { path } => {
            ui.label(RichText::new(path.as_str()).size(11.0).color(glass::dim()));
            if ui.button("Anderes Bild …").clicked() {
                if let Some(f) = crate::pick::FileDialog::new().add_filter("Bilder", crate::sources::slideshow::IMAGE_EXT).pick_file() {
                    *path = f.to_string_lossy().to_string();
                    refit = true;
                }
            }
        }
        SourceKind::Monitor { index, cursor } => {
            grid(ui, "mon-src", |ui| {
                ui.label("Bildschirm");
                let list = crate::sources::list_monitors();
                let cur = list.iter().find(|c| matches!(c.kind, SourceKind::Monitor { index: i, .. } if i == *index)).map(|c| c.label.clone()).unwrap_or(format!("Bildschirm {index}"));
                egui::ComboBox::from_id_salt("mon-pick").selected_text(cur).show_ui(ui, |ui| {
                    for c in list {
                        if let SourceKind::Monitor { index: i, .. } = c.kind {
                            if ui.selectable_label(i == *index, &c.label).clicked() {
                                *index = i;
                            }
                        }
                    }
                });
                ui.end_row();
                toggle_row(ui, "Mauszeiger aufnehmen", cursor);
            });
        }
        SourceKind::Window { title, process, cursor, client_area } => {
            grid(ui, "win-src", |ui| {
                ui.label("Fenster");
                let list = crate::sources::list_windows();
                egui::ComboBox::from_id_salt("win-pick").selected_text(format!("[{process}] {title}")).width(260.0).show_ui(ui, |ui| {
                    for c in list {
                        if let SourceKind::Window { title: t, process: p, .. } = &c.kind {
                            if ui.selectable_label(t == title, &c.label).clicked() {
                                *title = t.clone();
                                *process = p.clone();
                            }
                        }
                    }
                });
                ui.end_row();
                toggle_row(ui, "Mauszeiger aufnehmen", cursor);
                toggle_row(ui, "Nur Inhalt (ohne Titelleiste)", client_area);
            });
        }
        SourceKind::Webcam { index, name, res, fps } => {
            grid(ui, "cam-dev", |ui| {
                ui.label("Gerät");
                egui::ComboBox::from_id_salt("cam-pick").selected_text(if name.is_empty() { "wählen …".to_string() } else { name.clone() }).width(280.0).show_ui(ui, |ui| {
                    for c in crate::sources::list_webcams() {
                        if let SourceKind::Webcam { index: i, name: n, .. } = &c.kind {
                            if ui.selectable_label(n == name, &c.label).clicked() {
                                *index = *i;
                                *name = n.clone();
                            }
                        }
                    }
                });
                ui.end_row();
            });
            ui.label(RichText::new("Kein Bild? Die Kamera darf nicht gleichzeitig in OBS, Teams, Zoom o. Ä. offen sein. Geräte mit „(DirectShow)“ laufen über ffmpeg.").size(10.5).color(glass::dim()));
            let formats = st.cam_formats.lock().get(index).cloned();
            grid(ui, "cam-src", |ui| {
                ui.label("Auflösung");
                let cur = match res {
                    Some((w, h)) => format!("{w}×{h}"),
                    None => "Automatisch (bis 1920×1080)".into(),
                };
                egui::ComboBox::from_id_salt("cam-res").selected_text(cur).show_ui(ui, |ui| {
                    if ui.selectable_label(res.is_none(), "Automatisch (bis 1920×1080)").clicked() {
                        *res = None;
                    }
                    let mut sizes: Vec<(u32, u32)> = match &formats {
                        Some(f) if !f.is_empty() => f.iter().map(|(w, h, _)| (*w, *h)).collect(),
                        _ => vec![(3840, 2160), (2560, 1440), (1920, 1080), (1280, 720), (960, 540), (640, 480)],
                    };
                    sizes.dedup();
                    for (w, h) in sizes {
                        if ui.selectable_label(*res == Some((w, h)), format!("{w}×{h}")).clicked() {
                            *res = Some((w, h));
                        }
                    }
                });
                ui.end_row();
                ui.label("Bildrate");
                egui::ComboBox::from_id_salt("cam-fps").selected_text(if *fps == 0 { "Automatisch".to_string() } else { format!("{fps} fps") }).show_ui(ui, |ui| {
                    for f in [0u32, 25, 30, 50, 60] {
                        let l = if f == 0 { "Automatisch".to_string() } else { format!("{f} fps") };
                        if ui.selectable_label(*fps == f, l).clicked() {
                            *fps = f;
                        }
                    }
                });
                ui.end_row();
            });
            if ui.button("Formate des Geräts abfragen").on_hover_text("Fragt bei Kamera bzw. Capture-Stick nach, welche Auflösungen möglich sind.").clicked() {
                let idx = *index;
                let store = st.cam_formats.clone();
                std::thread::spawn(move || {
                    let f = crate::sources::webcam_formats(idx);
                    store.lock().insert(idx, f);
                });
            }
            if let Some(f) = formats {
                let txt = if f.is_empty() { "Keine Angaben vom Gerät".to_string() } else { f.iter().take(8).map(|(w, h, r)| format!("{w}×{h}@{r}")).collect::<Vec<_>>().join(", ") };
                ui.label(RichText::new(txt).size(10.5).color(glass::dim()));
            }
            ui.label(RichText::new("Ton des HDMI-Sticks: im Audio-Mixer als Mikrofon-Spur das Gerät des Sticks wählen.").size(10.5).color(glass::dim()));
        }
        SourceKind::TestPattern => {
            ui.label("Bewegtes Testbild");
        }
        SourceKind::Network { host, feed, code } => {
            grid(ui, "netsrc", |ui| {
                ui.label("Superquelle");
                ui.add(egui::TextEdit::singleline(host).desired_width(200.0));
                ui.end_row();
                ui.label("Signal");
                ui.add(egui::TextEdit::singleline(feed).desired_width(200.0));
                ui.end_row();
                ui.label("Code");
                ui.add(egui::TextEdit::singleline(code).password(true).desired_width(200.0));
                ui.end_row();
            });
        }
        SourceKind::Media(m) => {
            media_controls(ui, m.uid, &SourceKind::Media(m.clone()));
            ui.add_space(4.0);
            media_props(ui, st, m);
        }
        SourceKind::Slideshow(c) => {
            media_controls(ui, c.uid, &SourceKind::Slideshow(c.clone()));
            ui.add_space(4.0);
            slide_props(ui, st, c);
        }
        SourceKind::SceneRef { scene } => {
            let scenes: Vec<(u64, String)> = s.project.read().scenes.iter().map(|x| (x.id, x.name.clone())).collect();
            grid(ui, "scene-src", |ui| {
                ui.label("Szene");
                let cur = scenes.iter().find(|x| x.0 == *scene).map(|x| x.1.clone()).unwrap_or("–".into());
                egui::ComboBox::from_id_salt("scene-pick").selected_text(cur).show_ui(ui, |ui| {
                    for (id, n) in &scenes {
                        if ui.selectable_label(*id == *scene, n).clicked() {
                            *scene = *id;
                        }
                    }
                });
                ui.end_row();
            });
            ui.label(RichText::new("Die Szene wird mit allen Quellen hier eingebettet. Änderungen dort erscheinen sofort hier.").size(10.5).color(glass::dim()));
        }
        SourceKind::Clock(c) => {
            media_controls(ui, c.uid, &SourceKind::Clock(c.clone()));
            glass::section_label(ui, "Vorlagen");
            ui.horizontal_wrapped(|ui| {
                let scenes0 = s.project.read().scenes.iter().map(|x| x.id).collect::<Vec<_>>();
                let first_other = scenes0.first().copied().unwrap_or(0);
                let presets: [(&str, ClockMode, u32, &str, &str); 6] = [
                    ("Stream startet in 5 Min", ClockMode::CountdownFor, 300, "Der Stream startet in ", "Gleich geht's los!"),
                    ("Pause 10 Min", ClockMode::CountdownFor, 600, "Weiter in ", "Weiter geht's!"),
                    ("Countdown bis 18:00", ClockMode::CountdownTo, 0, "Beginn in ", "Jetzt live!"),
                    ("Uhrzeit", ClockMode::Time, 0, "", ""),
                    ("Wecker 18:00", ClockMode::Alarm, 0, "", ""),
                    ("Stoppuhr", ClockMode::Stopwatch, 0, "", ""),
                ];
                for (name, mode, dur, pre, end) in presets {
                    if glass::chip(ui, name, false).clicked() {
                        c.mode = mode;
                        if dur > 0 {
                            c.duration_s = dur;
                        }
                        if matches!(mode, ClockMode::CountdownTo | ClockMode::Alarm) {
                            c.until = "18:00:00".into();
                        }
                        c.prefix = pre.into();
                        c.end_text = end.into();
                        c.format.clear();
                        if matches!(mode, ClockMode::CountdownFor | ClockMode::CountdownTo) && c.action == crate::model::ClockAction::None && first_other != 0 {
                            // Sinnvolle Vorgabe: nach Ablauf auf die erste Szene schalten.
                            c.action = crate::model::ClockAction::SwitchScene(first_other);
                        }
                    }
                }
            });
            ui.add_space(4.0);
            grid(ui, "clock-src", |ui| {
                ui.label("Art");
                egui::ComboBox::from_id_salt("clock-mode").selected_text(c.mode.label()).width(240.0).show_ui(ui, |ui| {
                    for m in ClockMode::ALL {
                        ui.selectable_value(&mut c.mode, m, m.label());
                    }
                });
                ui.end_row();
            });
            // Drehräder in eigener Zeile (im Raster stimmt die Zeilenhöhe sonst nicht).
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_sized([110.0, 20.0], egui::Label::new(match c.mode {
                    ClockMode::Alarm => "Weckzeit",
                    ClockMode::CountdownTo => "Bis Uhrzeit",
                    ClockMode::CountdownFor => "Dauer",
                    ClockMode::Stopwatch => "Aktion nach",
                    ClockMode::Time => "",
                }));
                match c.mode {
                    ClockMode::CountdownTo | ClockMode::Alarm => {
                        let t = chrono::NaiveTime::parse_from_str(c.until.trim(), "%H:%M:%S").or_else(|_| chrono::NaiveTime::parse_from_str(c.until.trim(), "%H:%M")).unwrap_or_default();
                        use chrono::Timelike;
                        let (mut h, mut m, mut sec) = (t.hour(), t.minute(), t.second());
                        if glass::time_drums(ui, &mut h, &mut m, &mut sec, 23) {
                            c.until = format!("{h:02}:{m:02}:{sec:02}");
                        }
                    }
                    ClockMode::CountdownFor => {
                        let (mut h, mut m, mut sec) = (c.duration_s / 3600, (c.duration_s / 60) % 60, c.duration_s % 60);
                        if glass::time_drums(ui, &mut h, &mut m, &mut sec, 23) {
                            c.duration_s = h * 3600 + m * 60 + sec;
                        }
                    }
                    ClockMode::Stopwatch => {
                        let (mut h, mut m, mut sec) = (c.stopwatch_limit_s / 3600, (c.stopwatch_limit_s / 60) % 60, c.stopwatch_limit_s % 60);
                        if glass::time_drums(ui, &mut h, &mut m, &mut sec, 23) {
                            c.stopwatch_limit_s = h * 3600 + m * 60 + sec;
                        }
                    }
                    ClockMode::Time => {}
                }
            });
            ui.add_space(6.0);
            grid(ui, "clock-src2", |ui| {
                if c.mode != ClockMode::Time {
                    ui.label("Am Ende");
                    let scenes: Vec<(u64, String)> = s.project.read().scenes.iter().map(|x| (x.id, x.name.clone())).collect();
                    let items: Vec<(u64, String)> = s.project.read().scenes.iter().flat_map(|sc| sc.items.iter().map(move |i| (i.id, format!("{} · {}", sc.name, i.name)))).collect();
                    let cur = match &c.action {
                        crate::model::ClockAction::SwitchScene(id) => format!("Auf Szene „{}“ schalten", scenes.iter().find(|x| x.0 == *id).map(|x| x.1.clone()).unwrap_or("?".into())),
                        crate::model::ClockAction::ToggleItem(id) => format!("„{}“ ein/aus", items.iter().find(|x| x.0 == *id).map(|x| x.1.clone()).unwrap_or("?".into())),
                        a => a.label().to_string(),
                    };
                    egui::ComboBox::from_id_salt("clock-action").selected_text(cur).width(260.0).height(400.0).show_ui(ui, |ui| {
                        use crate::model::ClockAction as A;
                        for a in [A::None, A::StartRecording, A::StopRecording, A::StartStream, A::StopStream] {
                            let l = a.label();
                            ui.selectable_value(&mut c.action, a, l);
                        }
                        ui.separator();
                        ui.label(RichText::new("Auf Szene schalten").size(11.0).color(glass::dim()));
                        for (id, n) in &scenes {
                            ui.selectable_value(&mut c.action, A::SwitchScene(*id), format!("→ {n}"));
                        }
                        ui.separator();
                        ui.label(RichText::new("Quelle ein-/ausblenden").size(11.0).color(glass::dim()));
                        for (id, n) in &items {
                            ui.selectable_value(&mut c.action, A::ToggleItem(*id), n);
                        }
                    });
                    ui.end_row();
                    toggle_row(ui, "Signalton beim Ablauf", &mut c.beep);
                }
                ui.label("Format");
                ui.add(egui::TextEdit::singleline(&mut c.format).hint_text(if matches!(c.mode, ClockMode::Time | ClockMode::Alarm) { "%H:%M:%S" } else { "{mm}:{ss}" }).desired_width(160.0));
                ui.end_row();
                ui.label("Davor / danach");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut c.prefix).hint_text("Beginn in ").desired_width(130.0));
                    ui.add(egui::TextEdit::singleline(&mut c.suffix).desired_width(80.0));
                });
                ui.end_row();
                if matches!(c.mode, ClockMode::CountdownTo | ClockMode::CountdownFor) {
                    ui.label("Text am Ende");
                    ui.add(egui::TextEdit::singleline(&mut c.end_text).desired_width(220.0));
                    ui.end_row();
                }
            });
            ui.label(RichText::new("Die Aktion läuft nur, wenn die Szene mit der Uhr gerade live ist. Countdown (Dauer) und Stoppuhr starten beim ersten Zeigen; „Neu starten“ setzt sie zurück. Formate: %H Stunde, %M Minute, %S Sekunde, %d.%m.%Y Datum; Countdown: {hh} {mm} {ss}.").size(10.5).color(glass::dim()));
            text_style(ui, "clock", &mut c.size, &mut c.color, &mut c.shadow, &mut c.ext);
        }
        SourceKind::Game(g) => {
            grid(ui, "game-src", |ui| {
                ui.label("Modus");
                ui.horizontal(|ui| {
                    if ui.selectable_label(g.window.is_none(), "Beliebige Vollbild-Anwendung").clicked() {
                        g.window = None;
                    }
                    if ui.selectable_label(g.window.is_some(), "Bestimmtes Fenster").clicked() && g.window.is_none() {
                        g.window = Some((String::new(), String::new()));
                    }
                });
                ui.end_row();
                if let Some((title, process)) = g.window.as_mut() {
                    ui.label("Fenster");
                    let list = crate::sources::list_windows();
                    egui::ComboBox::from_id_salt("game-pick").selected_text(if title.is_empty() { "Fenster wählen …".to_string() } else { format!("[{process}] {title}") }).width(260.0).show_ui(ui, |ui| {
                        for c in list {
                            if let SourceKind::Window { title: t, process: p, .. } = &c.kind {
                                if ui.selectable_label(t == title, &c.label).clicked() {
                                    *title = t.clone();
                                    *process = p.clone();
                                }
                            }
                        }
                    });
                    ui.end_row();
                }
                toggle_row(ui, "Mauszeiger aufnehmen", &mut g.cursor);
            });
            ui.label(RichText::new("Nimmt das Spiel über Windows Graphics Capture auf (ohne Eingriff in das Spiel, sicher bei Anti-Cheat). Das zuletzt erkannte Vollbild-Spiel bleibt, bis es geschlossen wird.").size(10.5).color(glass::dim()));
        }
        SourceKind::Browser(b) => {
            grid(ui, "browser-src", |ui| {
                ui.label("Adresse");
                ui.add(egui::TextEdit::singleline(&mut b.url).desired_width(260.0));
                ui.end_row();
                ui.label("Lokale Datei");
                if ui.button("HTML-Datei wählen …").clicked() {
                    if let Some(f) = crate::pick::FileDialog::new().add_filter("Webseite", &["html", "htm"]).pick_file() {
                        b.url = f.to_string_lossy().to_string();
                    }
                }
                ui.end_row();
                ui.label("Größe");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut b.width).range(64..=3840).suffix(" px"));
                    ui.label("×");
                    ui.add(egui::DragValue::new(&mut b.height).range(64..=2160).suffix(" px"));
                });
                ui.end_row();
                toggle_row(ui, "Fenster unsichtbar (außerhalb des Bildschirms)", &mut b.offscreen);
                toggle_row(ui, "Beim Live-Schalten neu laden", &mut b.refresh_on_active);
                toggle_row(ui, "Schließen, wenn nicht sichtbar", &mut b.shutdown_when_hidden);
            });
            ui.label(RichText::new("Benutzt Microsoft Edge im App-Modus. Durchsichtige Hintergründe werden schwarz. Ton der Seite landet im Desktop-Audio. Bleibt das Bild schwarz: „unsichtbar“ ausschalten.").size(10.5).color(glass::dim()));
        }
        SourceKind::AppAudio { exe, .. } => {
            grid(ui, "app-src", |ui| {
                ui.label("Programm");
                egui::ComboBox::from_id_salt("app-pick").selected_text(if exe.is_empty() { "wählen …".to_string() } else { exe.clone() }).width(240.0).show_ui(ui, |ui| {
                    for p in crate::audio::app_capture::list_programs() {
                        if ui.selectable_label(exe.eq_ignore_ascii_case(&p), &p).clicked() {
                            *exe = p;
                        }
                    }
                });
                ui.end_row();
            });
            ui.label(RichText::new("Nimmt nur den Ton dieses Programms auf (z. B. Discord, Spiel, Browser). Braucht Windows 11. Das Programm muss nicht im Vordergrund sein. Nur hörbar, solange die Szene live ist.").size(10.5).color(glass::dim()));
        }
        SourceKind::AudioIn { .. } | SourceKind::AudioOut { .. } => {
            let input = matches!(kind, SourceKind::AudioIn { .. });
            let device = match kind {
                SourceKind::AudioIn { device, .. } | SourceKind::AudioOut { device, .. } => device,
                _ => unreachable!(),
            };
            let list = if input { crate::audio::list_input_devices() } else { crate::audio::list_desktop_devices() };
            grid(ui, "audio-src", |ui| {
                ui.label("Gerät");
                egui::ComboBox::from_id_salt("audio-dev").selected_text(device.clone().unwrap_or("Standard".into())).width(240.0).show_ui(ui, |ui| {
                    if ui.selectable_label(device.is_none(), "Standard").clicked() {
                        *device = None;
                    }
                    for d in list {
                        if ui.selectable_label(device.as_deref() == Some(d.as_str()), &d).clicked() {
                            *device = Some(d);
                        }
                    }
                });
                ui.end_row();
            });
            ui.label(RichText::new("Nur hörbar, solange diese Szene live ist. Lautstärke und Effekte im Audio-Mixer. Achtung: Ist dasselbe Gerät zusätzlich als globale Spur da, gibt es ein Echo.").size(10.5).color(glass::dim()));
            let _ = device;
        }
    }
    refit
}

fn media_props(ui: &mut Ui, st: &mut UiState, m: &mut MediaCfg) {
    glass::section_label(ui, if m.files.len() > 1 { "Wiedergabeliste" } else { "Datei oder Stream" });
    let mut url = std::mem::take(&mut st.media_url_buf);
    file_list(ui, "media-files", &mut m.files, &[("Video", VIDEO_FILTER), ("Audio", AUDIO_FILTER)], true, &mut url);
    st.media_url_buf = url;
    grid(ui, "media-opts", |ui| {
        toggle_row(ui, if m.files.len() > 1 { "Liste wiederholen" } else { "Endlos wiederholen" }, &mut m.looping);
        if m.files.len() > 1 {
            toggle_row(ui, "Zufällige Reihenfolge", &mut m.shuffle);
        }
        toggle_row(ui, "Beim Live-Schalten von vorn", &mut m.restart_on_active);
        toggle_row(ui, "Am Ende nichts zeigen", &mut m.hide_at_end);
        toggle_row(ui, "Schließen, wenn nicht sichtbar", &mut m.close_when_inactive);
        toggle_row(ui, "Hardware-Dekodierung", &mut m.hw_decode);
        ui.label("Geschwindigkeit");
        ui.add(egui::Slider::new(&mut m.speed, 1..=200).suffix(" %"));
        ui.end_row();
        ui.label("Tonspur der Datei");
        ui.add(egui::DragValue::new(&mut m.audio_track).range(0..=15).custom_formatter(|v, _| format!("{}", v as u32 + 1)));
        ui.end_row();
        if m.files.iter().any(|f| media::is_url(f)) {
            ui.label("Neu verbinden nach");
            ui.add(egui::DragValue::new(&mut m.reconnect_s).range(0..=120).suffix(" s"));
            ui.end_row();
        }
        ui.label("ffmpeg-Optionen");
        ui.add(egui::TextEdit::singleline(&mut m.input_args).hint_text("z. B. -rtsp_transport tcp").desired_width(200.0));
        ui.end_row();
    });
    ui.label(RichText::new("Der Ton erscheint als eigene Spur im Audio-Mixer und ist nur hörbar, solange die Szene live ist.").size(10.5).color(glass::dim()));
}

fn slide_props(ui: &mut Ui, st: &mut UiState, c: &mut SlideCfg) {
    glass::section_label(ui, "Bilder");
    let mut dummy = String::new();
    file_list(ui, "slide-files", &mut c.files, &[("Bilder", crate::sources::slideshow::IMAGE_EXT)], false, &mut dummy);
    let _ = st;
    grid(ui, "slide-opts", |ui| {
        ui.label("Wenn nicht sichtbar");
        egui::ComboBox::from_id_salt("slide-vis").selected_text(c.visibility.label()).width(240.0).show_ui(ui, |ui| {
            for v in Visibility::ALL {
                ui.selectable_value(&mut c.visibility, v, v.label());
            }
        });
        ui.end_row();
        ui.label("Weiterschalten");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut c.manual, false, "Automatisch");
            ui.selectable_value(&mut c.manual, true, "Per Hotkey / Knopf");
        });
        ui.end_row();
        ui.label("Übergang");
        egui::ComboBox::from_id_salt("slide-tr").selected_text(c.transition.label()).show_ui(ui, |ui| {
            for t in SlideTransition::ALL {
                ui.selectable_value(&mut c.transition, t, t.label());
            }
        });
        ui.end_row();
        if !c.manual {
            ui.label("Zeit pro Bild");
            ui.add(egui::DragValue::new(&mut c.interval_ms).range(100..=3_600_000).speed(50.0).suffix(" ms"));
            ui.end_row();
        }
        ui.label("Übergangsdauer");
        ui.add(egui::DragValue::new(&mut c.transition_ms).range(50..=10_000).speed(10.0).suffix(" ms"));
        ui.end_row();
        toggle_row(ui, "Wiederholen", &mut c.looping);
        toggle_row(ui, "Am Ende ausblenden", &mut c.hide_when_done);
        toggle_row(ui, "Zufällige Reihenfolge", &mut c.shuffle);
        ui.label("Größe");
        ui.horizontal(|ui| {
            let mut fixed = c.size.is_some();
            if glass::toggle(ui, &mut fixed).changed() {
                c.size = if fixed { Some((1920, 1080)) } else { None };
            }
            match c.size.as_mut() {
                Some((w, h)) => {
                    ui.add(egui::DragValue::new(w).range(16..=7680));
                    ui.label("×");
                    ui.add(egui::DragValue::new(h).range(16..=4320));
                }
                None => {
                    ui.label(RichText::new("größtes Bild").size(11.0).color(glass::dim()));
                }
            }
        });
        ui.end_row();
    });
}
