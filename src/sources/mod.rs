//! Quellen: starten, anhalten und gemeinsam nutzen.
//! Gleiche Quellen (z. B. derselbe Bildschirm in zwei Szenen) laufen nur einmal.

use crate::model::SourceKind;
use crate::shared::SourceSlot;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(windows)]
mod win;
#[cfg(not(windows))]
pub mod linux;

pub mod browser;
pub mod camera;
pub mod clock;
pub mod media;
pub mod slideshow;
pub mod text;

pub struct Runtime {
    pub slot: Arc<SourceSlot>,
    stop: Option<Box<dyn FnOnce() + Send>>,
    last_needed: Instant,
}

impl Drop for Runtime {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop();
        }
    }
}

#[derive(Default)]
pub struct SourceManager {
    runtimes: HashMap<String, Runtime>,
}

/// Wie lange eine nicht mehr benötigte Quelle weiterläuft, damit schnelles
/// Hin- und Herschalten zwischen Szenen kein Schwarzbild erzeugt.
const GRACE: Duration = Duration::from_secs(3);

impl SourceManager {
    /// Liefert die Ablage einer Quelle und startet sie bei Bedarf.
    pub fn need(&mut self, kind: &SourceKind) -> Option<Arc<SourceSlot>> {
        if matches!(kind, SourceKind::Color { .. } | SourceKind::SceneRef { .. }) || kind.audio_only() {
            return None;
        }
        let key = kind.key();
        if let Some(rt) = self.runtimes.get_mut(&key) {
            rt.last_needed = Instant::now();
            return Some(rt.slot.clone());
        }
        let slot = Arc::new(SourceSlot::default());
        let stop = start(kind, slot.clone());
        self.runtimes.insert(key, Runtime { slot: slot.clone(), stop, last_needed: Instant::now() });
        Some(slot)
    }

    /// Hält Quellen an, die länger nicht gebraucht wurden.
    pub fn collect(&mut self, keep_all: bool) {
        if keep_all {
            return;
        }
        let now = Instant::now();
        self.runtimes.retain(|_, rt| now.duration_since(rt.last_needed) < GRACE);
    }
}

fn stop_flag() -> (Arc<AtomicBool>, Box<dyn FnOnce() + Send>) {
    let flag = Arc::new(AtomicBool::new(false));
    let f2 = flag.clone();
    (flag, Box::new(move || f2.store(true, Ordering::Relaxed)))
}

fn start(kind: &SourceKind, slot: Arc<SourceSlot>) -> Option<Box<dyn FnOnce() + Send>> {
    match kind.clone() {
        SourceKind::Image { path } => {
            std::thread::spawn(move || match image::open(&path) {
                Ok(img) => {
                    let img = img.to_rgba8();
                    let (w, h) = img.dimensions();
                    slot.put(w, h, img.into_raw(), true);
                    slot.set_status("");
                }
                Err(e) => slot.set_status(format!("Bild lässt sich nicht öffnen: {e}")),
            });
            None
        }
        SourceKind::Text { text, size, color, shadow, ext } => {
            if !ext.from_file.trim().is_empty() {
                let e2 = ext.clone();
                return Some(text::start_file_watch(
                    ext.from_file.clone(),
                    ext.chatlog,
                    ext.chatlog_lines,
                    move |t| text::render_ext(t, size, color, shadow, &e2),
                    slot,
                ));
            }
            match text::render_ext(&text, size, color, shadow, &ext) {
                Some((w, h, data)) => slot.put(w, h, data, true),
                None => slot.set_status("Keine Schriftart gefunden"),
            }
            None
        }
        SourceKind::Media(cfg) => Some(media::start(cfg, slot)),
        SourceKind::Slideshow(cfg) => Some(slideshow::start(cfg, slot)),
        SourceKind::Clock(cfg) => Some(clock::start(cfg, slot)),
        SourceKind::TestPattern => {
            let (flag, stop) = stop_flag();
            std::thread::spawn(move || test_pattern(slot, flag));
            Some(stop)
        }
        #[cfg(windows)]
        SourceKind::Monitor { index, cursor } => win::start_monitor(index, cursor, slot),
        #[cfg(windows)]
        SourceKind::Window { title, process, cursor, client_area } => win::start_window(title, process, cursor, client_area, slot),
        #[cfg(windows)]
        SourceKind::Webcam { index, name, res, fps } => win::start_webcam(index, name, res, fps, slot),
        #[cfg(windows)]
        SourceKind::Game(cfg) => win::start_game(cfg, slot),
        SourceKind::Browser(cfg) => browser::start(cfg, slot),
        #[cfg(not(windows))]
        SourceKind::Monitor { index, cursor } => linux::start_monitor(index, cursor, slot),
        #[cfg(not(windows))]
        SourceKind::Window { title, process, cursor, .. } => linux::start_window(title, process, cursor, slot),
        #[cfg(not(windows))]
        SourceKind::Webcam { index, name, res, fps } => linux::start_webcam(index, name, res, fps, slot),
        #[cfg(not(windows))]
        SourceKind::Game(cfg) => linux::start_game(cfg, slot),

        SourceKind::Network { host, feed, code } => Some(crate::feeds::start_video(host, feed, code, slot)),
        SourceKind::Color { .. } | SourceKind::SceneRef { .. } | SourceKind::AudioIn { .. } | SourceKind::AudioOut { .. } | SourceKind::AppAudio { .. } => None,
    }
}

/// Bewegtes Testbild mit Farbbalken und laufendem Balken, 1280×720 bei 30 fps.
fn test_pattern(slot: Arc<SourceSlot>, stop: Arc<AtomicBool>) {
    let (w, h) = (1280u32, 720u32);
    let bars: [[u8; 3]; 7] =
        [[235, 235, 235], [235, 235, 16], [16, 235, 235], [16, 235, 16], [235, 16, 235], [235, 16, 16], [16, 16, 235]];
    let mut base = vec![255u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let c = if y < h * 2 / 3 { bars[(x * 7 / w) as usize] } else { [(x * 255 / w) as u8; 3] };
            base[i..i + 3].copy_from_slice(&c);
        }
    }
    let t0 = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let t = t0.elapsed().as_secs_f32();
        let sweep = ((t * 0.25).fract() * w as f32) as u32;
        slot.put_with(w, h, false, |buf| {
            buf.clear();
            buf.extend_from_slice(&base);
            for y in 0..h {
                for x in sweep.saturating_sub(5)..(sweep + 6).min(w) {
                    let i = ((y * w + x) * 4) as usize;
                    buf[i..i + 3].copy_from_slice(&[255, 80, 120]);
                }
            }
        });
        std::thread::sleep(Duration::from_millis(33));
    }
}

// ---------------------------------------------------------------- Auswahl-Listen für die Oberfläche

pub struct Choice {
    pub label: String,
    pub kind: SourceKind,
}

pub fn list_monitors() -> Vec<Choice> {
    #[cfg(windows)]
    {
        win::list_monitors()
    }
    #[cfg(not(windows))]
    {
        linux::list_monitors()
    }
}

pub fn list_windows() -> Vec<Choice> {
    #[cfg(windows)]
    {
        win::list_windows()
    }
    #[cfg(not(windows))]
    {
        linux::list_windows()
    }
}

pub fn list_webcams() -> Vec<Choice> {
    #[cfg(windows)]
    {
        win::list_webcams()
    }
    #[cfg(not(windows))]
    {
        linux::list_webcams()
    }
}

/// Auflösungen, die eine Kamera bzw. ein Capture-Stick anbietet (Breite, Höhe, fps).
pub fn webcam_formats(index: u32) -> Vec<(u32, u32, u32)> {
    #[cfg(windows)]
    {
        win::webcam_formats(index)
    }
    #[cfg(not(windows))]
    {
        linux::webcam_formats(index)
    }
}
