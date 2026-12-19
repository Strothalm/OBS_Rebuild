//! Automatischer Konfigurationsassistent (wie in OBS): fragt nach Zweck, Bild und Plattform,
//! prüft die Encoder dieses PCs und stellt passende Werte ein.

use super::dialogs::glass_window;
use super::glass;
use super::UiState;
use crate::model::{Encoder, RateControl, RecFormat, Settings, Speed};
use crate::shared::Shared;
use egui::RichText;
use parking_lot::Mutex;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
pub enum Purpose {
    Stream,
    Record,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Canvas {
    FullHd,
    Hd,
    Vertical,
    Keep,
}

pub struct Wizard {
    step: u8,
    purpose: Purpose,
    canvas: Canvas,
    fps: u32,
    platform: usize,
    key: String,
    probe: Arc<Mutex<Option<Result<Vec<(String, bool)>, String>>>>,
    probing: bool,
}

const PLATFORMS: &[(&str, &str, u32)] = &[
    // Name, Server, höchste empfohlene Bitrate (kbit/s)
    ("YouTube", "rtmp://a.rtmp.youtube.com/live2", 9000),
    ("Twitch", "rtmp://live.twitch.tv/app", 6000),
    ("Instagram", "rtmps://live-upload.instagram.com:443/rtmp/", 4000),
    ("TikTok", "rtmp://push.tiktokcdn.com/live/", 6000),
    ("Facebook", "rtmps://live-api-s.facebook.com:443/rtmp", 6000),
    ("Eigener Server / später eintragen", "", 8000),
];

impl Wizard {
    pub fn new() -> Self {
        Self { step: 0, purpose: Purpose::Stream, canvas: Canvas::FullHd, fps: 30, platform: 0, key: String::new(), probe: Default::default(), probing: false }
    }
}

/// Empfohlene Bitrate nach Größe, Bildrate und Plattform-Grenze.
pub fn recommended_bitrate(w: u32, h: u32, fps: u32, cap: u32) -> u32 {
    let px = (w * h) as f32 / (1920.0 * 1080.0);
    let base = if px >= 0.99 { 6000.0 } else if px >= 0.44 { 3500.0 } else { 2000.0 };
    let f = if fps > 40 { 1.5 } else { 1.0 };
    ((base * f) as u32).min(cap).max(1500) / 100 * 100
}

/// Bester funktionierender Encoder aus dem Test.
pub fn best_encoder(found: &[(String, bool)]) -> Encoder {
    let ok = |n: &str| found.iter().any(|(name, w)| *w && name.contains(n));
    if ok("NVENC") {
        Encoder::Nvenc
    } else if ok("AMF") {
        Encoder::Amf
    } else if ok("QuickSync") {
        Encoder::Qsv
    } else {
        Encoder::X264
    }
}

fn apply(w: &Wizard, set: &mut Settings, found: &[(String, bool)]) -> Vec<String> {
    let mut log = vec![];
    match w.canvas {
        Canvas::FullHd => (set.width, set.height) = (1920, 1080),
        Canvas::Hd => (set.width, set.height) = (1280, 720),
        Canvas::Vertical => (set.width, set.height) = (1080, 1920),
        Canvas::Keep => {}
    }
    set.fps = w.fps;
    set.out.out_width = set.width;
    set.out.out_height = set.height;
    log.push(format!("Leinwand und Ausgabe: {}×{} mit {} Bildern/s", set.width, set.height, set.fps));
    let enc = best_encoder(found);
    set.out.stream_encoder = enc;
    set.out.rec_encoder = enc;
    log.push(format!("Encoder: {} (schnellster auf diesem PC)", enc.label()));
    let cap = PLATFORMS[w.platform].2;
    set.bitrate_kbps = recommended_bitrate(set.width, set.height, set.fps, cap);
    set.out.stream_rate = RateControl::Cbr;
    set.out.keyint_sec = 2;
    set.out.speed = if enc == Encoder::X264 { Speed::Performance } else { Speed::Quality };
    if w.purpose == Purpose::Stream {
        let (name, url, _) = PLATFORMS[w.platform];
        if !url.is_empty() {
            set.stream_server = url.to_string();
        }
        if !w.key.trim().is_empty() {
            set.stream_key = w.key.trim().to_string();
        }
        log.push(format!("Stream: {name}, {} kbit/s CBR, Keyframe alle 2 s", set.bitrate_kbps));
    }
    set.out.rec_rate = RateControl::Cqp;
    set.out.rec_cq = if w.purpose == Purpose::Record { 18 } else { 20 };
    set.out.rec_format = RecFormat::Mkv;
    log.push(format!("Aufnahme: feste Qualität {} als MKV (absturzsicher, später mit Datei → Remuxen in MP4)", set.out.rec_cq));
    set.out.audio_kbps = 160;
    log
}

pub fn show(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(w) = st.wizard.as_mut() else { return };
    let mut close = false;
    let mut applied: Option<Vec<String>> = None;
    let mut open = true;
    glass_window("Automatische Konfiguration").open(&mut open).show(ctx, |ui| {
        ui.set_width(480.0);
        ui.label(RichText::new(format!("Schritt {} von 4", w.step + 1)).size(11.0).color(glass::dim()));
        ui.add_space(4.0);
        match w.step {
            0 => {
                ui.label(RichText::new("Wofür nutzt du mlgrt-Broadcast hauptsächlich?").strong());
                ui.radio_value(&mut w.purpose, Purpose::Stream, "Streamen (Aufnahme nebenbei)");
                ui.radio_value(&mut w.purpose, Purpose::Record, "Nur aufnehmen (beste Qualität)");
            }
            1 => {
                ui.label(RichText::new("Bild").strong());
                ui.radio_value(&mut w.canvas, Canvas::FullHd, "1920×1080 (Full HD, 16:9) – empfohlen");
                ui.radio_value(&mut w.canvas, Canvas::Hd, "1280×720 (HD, für schwache Laptops)");
                ui.radio_value(&mut w.canvas, Canvas::Vertical, "1080×1920 (hochkant 9:16, Instagram/TikTok)");
                ui.radio_value(&mut w.canvas, Canvas::Keep, "So lassen");
                ui.horizontal(|ui| {
                    ui.label("Bilder pro Sekunde");
                    ui.selectable_value(&mut w.fps, 30, "30");
                    ui.selectable_value(&mut w.fps, 60, "60 (flüssiger, braucht mehr Leistung)");
                });
            }
            2 => {
                if w.purpose == Purpose::Stream {
                    ui.label(RichText::new("Wohin streamst du?").strong());
                    for (i, (name, _, _)) in PLATFORMS.iter().enumerate() {
                        ui.radio_value(&mut w.platform, i, *name);
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Streamschlüssel");
                        ui.add(egui::TextEdit::singleline(&mut w.key).password(true).hint_text("optional, später unter Einstellungen → Stream").desired_width(240.0));
                    });
                } else {
                    ui.label("Für Aufnahmen brauchst du keine Plattform. Weiter zum Test.");
                }
            }
            _ => {
                ui.label(RichText::new("Test der Encoder").strong());
                if !w.probing {
                    w.probing = true;
                    let set = s.project.read().settings.clone();
                    let slot = w.probe.clone();
                    std::thread::spawn(move || *slot.lock() = Some(crate::output::probe_encoders(&set)));
                }
                let res = w.probe.lock().clone();
                match res {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Prüfe NVENC, AMF, QuickSync und x264 …");
                        });
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(e).color(glass::WARN));
                        ui.label("Ohne ffmpeg wird für Aufnahmen der Windows-Encoder verwendet. Streams brauchen ffmpeg.");
                    }
                    Some(Ok(found)) => {
                        for (n, ok) in &found {
                            ui.label(RichText::new(format!("{} {n}", if *ok { "✓" } else { "–" })).color(if *ok { glass::OK } else { glass::dim() }));
                        }
                        ui.add_space(6.0);
                        if glass::button(ui, &st.tex, "Einstellungen übernehmen", Some(glass::accent()), true, 220.0).clicked() {
                            let mut p = s.project.write();
                            applied = Some(apply(w, &mut p.settings, &found));
                        }
                    }
                }
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if w.step > 0 && ui.button("Zurück").clicked() {
                w.step -= 1;
            }
            if w.step < 3 && glass::button(ui, &st.tex, "Weiter", Some(glass::accent()), true, 100.0).clicked() {
                w.step += 1;
            }
            if ui.button("Abbrechen").clicked() {
                close = true;
            }
        });
        ui.label(RichText::new("Hinweis: Eine Messung der Internet-Geschwindigkeit macht der Assistent nicht. Bei wackeligem WLAN die Bitrate unter Einstellungen → Ausgabe senken.").size(10.5).color(glass::dim()));
    });
    if let Some(lines) = applied {
        s.touch();
        s.log(format!("Automatische Konfiguration: {}", lines.join(" · ")));
        st.toast("Einstellungen übernommen (Details im Protokoll)", false);
        close = true;
    }
    if close || !open {
        st.wizard = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitrate_and_encoder_choice() {
        assert_eq!(recommended_bitrate(1920, 1080, 30, 9000), 6000);
        assert_eq!(recommended_bitrate(1920, 1080, 60, 9000), 9000);
        assert_eq!(recommended_bitrate(1920, 1080, 60, 6000), 6000);
        assert_eq!(recommended_bitrate(1280, 720, 30, 9000), 3500);
        assert_eq!(recommended_bitrate(1080, 1920, 30, 4000), 4000);
        let found = vec![("NVIDIA NVENC".to_string(), false), ("Intel QuickSync".to_string(), true), ("x264".to_string(), true)];
        assert_eq!(best_encoder(&found), Encoder::Qsv);
        assert_eq!(best_encoder(&[]), Encoder::X264);
    }
}
