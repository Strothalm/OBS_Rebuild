//! Zustand, den Oberfläche, Compositor, Audio und Ausgaben gemeinsam nutzen.

use crate::model::Project;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Ein Bild in RGBA (8 Bit, ungefiltertes Alpha).
pub struct FrameBuf {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
    pub seq: u64,
    /// `true`, wenn das Bild transparente Bereiche haben kann (Bild, Text).
    pub has_alpha: bool,
}

/// Ablage, in die eine laufende Quelle ihr neuestes Bild schreibt.
pub struct SourceSlot {
    pub frame: Mutex<Option<FrameBuf>>,
    pub status: Mutex<String>,
    /// Zeitpunkt des letzten Bildes (für die Ausfallerkennung).
    pub last: Mutex<Option<std::time::Instant>>,
    pub created: std::time::Instant,
}

impl Default for SourceSlot {
    fn default() -> Self {
        Self { frame: Mutex::new(None), status: Mutex::new(String::new()), last: Mutex::new(None), created: std::time::Instant::now() }
    }
}

/// Quellen ohne Transparenz: Alphakanal fest auf 255. Windows-Bildschirm- und Fensteraufnahmen
/// liefern dort oft 0 – dann wirkt das Bild in der Vorschau blass bzw. dunkel und anders als das Original.
pub fn opaque(data: &mut [u8]) {
    for px in data.chunks_exact_mut(4) {
        px[3] = 255;
    }
}

impl Preview {
    /// Kopie für die Anzeige (ohne den Mutex lange zu halten).
    pub fn clone_view(&self) -> Preview {
        Preview { w: self.w, h: self.h, data: self.data.clone(), seq: self.seq }
    }
}

impl SourceSlot {
    pub fn put(&self, w: u32, h: u32, mut data: Vec<u8>, has_alpha: bool) {
        if !has_alpha {
            opaque(&mut data);
        }
        let mut f = self.frame.lock();
        let seq = f.as_ref().map(|f| f.seq + 1).unwrap_or(1);
        *f = Some(FrameBuf { w, h, data, seq, has_alpha });
        *self.last.lock() = Some(std::time::Instant::now());
    }

    /// Schreibt in den vorhandenen Puffer, wenn die Größe passt (keine neue Speicheranforderung).
    pub fn put_with(&self, w: u32, h: u32, has_alpha: bool, fill: impl FnOnce(&mut Vec<u8>)) {
        *self.last.lock() = Some(std::time::Instant::now());
        let mut f = self.frame.lock();
        match f.as_mut() {
            Some(fb) => {
                fill(&mut fb.data);
                if !has_alpha {
                    opaque(&mut fb.data);
                }
                fb.w = w;
                fb.h = h;
                fb.seq += 1;
                fb.has_alpha = has_alpha;
            }
            None => {
                let mut data = Vec::new();
                fill(&mut data);
                if !has_alpha {
                    opaque(&mut data);
                }
                *f = Some(FrameBuf { w, h, data, seq: 1, has_alpha });
            }
        }
    }

    pub fn set_status(&self, s: impl Into<String>) {
        *self.status.lock() = s.into();
    }
}

#[derive(Default)]
pub struct Preview {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
    pub seq: u64,
}

#[derive(Default, Clone)]
pub struct Stats {
    pub fps: f32,
    pub render_ms: f32,
    pub dropped: u64,
}

#[derive(Default, Clone, Copy)]
pub struct Meter {
    pub peak: [f32; 2],
    pub rms: [f32; 2],
    pub gain_reduction_db: f32,
}

#[derive(Default)]
pub struct AudioView {
    /// Pegel pro Spur, Schlüssel ist die Spur-ID.
    pub meters: HashMap<u64, Meter>,
    pub master: Meter,
    /// Spektrum der ausgewählten Spur nach den Effekten, in dB.
    pub spectrum: Vec<f32>,
    pub spectrum_track: u64,
    pub device_errors: HashMap<u64, String>,
}

pub struct Shared {
    /// Push-to-talk- bzw. Push-to-mute-Taste ist gerade gedrückt.
    pub ptt_down: std::sync::atomic::AtomicBool,
    pub ptm_down: std::sync::atomic::AtomicBool,
    /// Ein Multiview-Fenster ist offen: alle Szenen als Miniatur zeichnen.
    pub multiview: std::sync::atomic::AtomicBool,
    pub project: RwLock<Project>,
    /// Wird bei jeder Änderung am Projekt erhöht.
    pub rev: AtomicU64,
    pub preview: Mutex<Preview>,
    pub stats: Mutex<Stats>,
    pub audio: Mutex<AudioView>,
    pub slots: Mutex<HashMap<u64, Arc<SourceSlot>>>,
    pub outputs: Mutex<crate::output::Outputs>,
    pub repaint: Mutex<Option<egui::Context>>,
    pub log: Mutex<Vec<String>>,
    /// Studio-Modus: Szene, die gerade vorbereitet (aber noch nicht gesendet) wird.
    pub studio_scene: Mutex<Option<u64>>,
    pub studio_preview: Mutex<Preview>,
    /// Miniaturbilder je Szene (zuletzt gesehen).
    pub thumbs: Mutex<HashMap<u64, Preview>>,
    /// Vorschau in voller Auflösung liefern (beim Hineinzoomen).
    pub preview_full: std::sync::atomic::AtomicBool,
    /// Fortschritt eines laufenden Übergangs (0..1).
    pub transition_progress: Mutex<Option<f32>>,
    /// Übergang für den nächsten Szenenwechsel (z. B. in ON AIR gewählt).
    pub next_transition: Mutex<Option<crate::model::Transition>>,
    /// Gewünschte Breite der Vorschau und der Studio-Vorschau in echten Bildschirmpixeln.
    pub preview_target: std::sync::atomic::AtomicU32,
    pub studio_target: std::sync::atomic::AtomicU32,
    /// Sicherungsaufnahmen der Superquelle.
    pub backups: crate::backup::Backups,
    /// Warnungen für den Bediener.
    pub alerts: crate::watchdog::Alerts,
    /// Quellen, die zusätzlich laufen sollen (z. B. die der Szene vor dem Fehlerscreen).
    pub keep_alive: Mutex<Vec<crate::model::SourceKind>>,
    pub keep_slots: Mutex<HashMap<String, Arc<SourceSlot>>>,
    /// Szene, zu der nach einem Signalausfall zurückgeschaltet wird.
    pub error_return: Mutex<Option<u64>>,
    /// Der Bediener will streamen bzw. aufnehmen (für automatisches Neu-Starten).
    pub stream_wanted: std::sync::atomic::AtomicBool,
    pub rec_wanted: std::sync::atomic::AtomicBool,
    /// Superquelle und Suche im Netzwerk.
    pub feeds: crate::feeds::Feeds,
    /// Bildschirmfoto der Ausgabe anfordern.
    pub screenshot: std::sync::atomic::AtomicBool,
}

impl Shared {
    pub fn new(project: Project) -> Arc<Self> {
        Arc::new(Self {
            project: RwLock::new(project),
            rev: AtomicU64::new(1),
            preview: Mutex::new(Preview::default()),
            stats: Mutex::new(Stats::default()),
            audio: Mutex::new(AudioView::default()),
            slots: Mutex::new(HashMap::new()),
            outputs: Mutex::new(crate::output::Outputs::default()),
            repaint: Mutex::new(None),
            log: Mutex::new(Vec::new()),
            studio_scene: Mutex::new(None),
            studio_preview: Mutex::new(Preview::default()),
            thumbs: Mutex::new(HashMap::new()),
            preview_full: std::sync::atomic::AtomicBool::new(false),
            transition_progress: Mutex::new(None),
            screenshot: std::sync::atomic::AtomicBool::new(false),
            next_transition: Mutex::new(None),
            feeds: Default::default(),
            alerts: Default::default(),
            backups: Default::default(),
            keep_alive: Mutex::new(vec![]),
            keep_slots: Mutex::new(HashMap::new()),
            error_return: Mutex::new(None),
            stream_wanted: std::sync::atomic::AtomicBool::new(false),
            rec_wanted: std::sync::atomic::AtomicBool::new(false),
            preview_target: std::sync::atomic::AtomicU32::new(1280),
            studio_target: std::sync::atomic::AtomicU32::new(960),
            ptt_down: Default::default(),
            ptm_down: Default::default(),
            multiview: Default::default(),
        })
    }

    pub fn touch(&self) {
        self.rev.fetch_add(1, Ordering::Relaxed);
    }

    pub fn rev(&self) -> u64 {
        self.rev.load(Ordering::Relaxed)
    }

    pub fn request_repaint(&self) {
        if let Some(ctx) = self.repaint.lock().as_ref() {
            ctx.request_repaint();
        }
    }

    pub fn log(&self, msg: impl Into<String>) {
        let msg = msg.into();
        eprintln!("[mlgrt] {msg}");
        // Auch in die Logdatei (für Fehlersuche nach einem Einsatz).
        {
            use std::io::Write;
            let path = crate::storage::log_path();
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if std::fs::metadata(&path).map(|m| m.len() > 4_000_000).unwrap_or(false) {
                let _ = std::fs::rename(&path, path.with_extension("alt.log"));
            }
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                let _ = writeln!(f, "{} {msg}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
            }
        }
        let mut l = self.log.lock();
        l.push(msg);
        if l.len() > 200 {
            l.remove(0);
        }
    }

    /// Status einer Quelle (für die Anzeige in der Quellenliste).
    pub fn slot_status(&self, item_id: u64) -> String {
        self.slots.lock().get(&item_id).map(|s| s.status.lock().clone()).unwrap_or_default()
    }
}
