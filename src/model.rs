//! Datenmodell: Szenen, Quellen, Audiospuren, Effekte und Einstellungen.
//! Alles hier wird als JSON gespeichert.

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

fn session_salt() -> u32 {
    static SALT: OnceLock<u32> = OnceLock::new();
    *SALT.get_or_init(|| {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let x = (t as u64) ^ ((std::process::id() as u64) << 17) ^ 0x9E37_79B9_7F4A_7C15;
        let x = (x ^ (x >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        ((x ^ (x >> 29)) as u32) | 1
    })
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum SourceKind {
    /// Ganzer Bildschirm (Index laut Windows).
    Monitor { index: usize },
    /// Einzelnes Fenster, gefunden über Titel oder Prozessname.
    Window { title: String, process: String },
    /// Webcam (Index laut Media Foundation).
    Webcam { index: u32, name: String },
    Image { path: String },
    Text { text: String, size: f32, color: [u8; 4], shadow: bool },
    Color { color: [u8; 4] },
    /// Bewegtes Testbild, nützlich zum Ausprobieren.
    TestPattern,
}

impl SourceKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            SourceKind::Monitor { .. } => "Bildschirm",
            SourceKind::Window { .. } => "Fenster",
            SourceKind::Webcam { .. } => "Kamera",
            SourceKind::Image { .. } => "Bild",
            SourceKind::Text { .. } => "Text",
            SourceKind::Color { .. } => "Farbe",
            SourceKind::TestPattern => "Testbild",
        }
    }

    /// Schlüssel, über den gleiche Quellen in mehreren Szenen geteilt werden.
    pub fn key(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Crop {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Default for Crop {
    fn default() -> Self {
        Self { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub name: String,
    pub kind: SourceKind,
    /// Position und Größe in Pixeln der Ausgabe-Leinwand.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub visible: bool,
    pub locked: bool,
    pub opacity: f32,
    #[serde(default)]
    pub crop: Crop,
    /// Bei `true` wird die Größe beim ersten Bild an das Seitenverhältnis der Quelle angepasst.
    #[serde(default)]
    pub fit_pending: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scene {
    pub id: u64,
    pub name: String,
    pub items: Vec<Item>,
}

// ---------------------------------------------------------------- Audio

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum TrackKind {
    /// Mikrofon oder anderer Eingang. `None` = Standardgerät.
    Input { device: Option<String> },
    /// Systemton (Loopback eines Ausgabegeräts). `None` = Standardgerät.
    Desktop { device: Option<String> },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Eq3 {
    pub enabled: bool,
    pub low_cut_hz: f32,
    pub low_db: f32,
    pub mid_db: f32,
    pub mid_hz: f32,
    pub high_db: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Compressor {
    pub enabled: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Gate {
    pub enabled: bool,
    pub threshold_db: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pitch {
    pub enabled: bool,
    /// Halbtöne, -12 bis +12.
    pub semitones: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Copy)]
pub enum Character {
    Off,
    Robot,
    Radio,
    Telephone,
    Crusher,
    Alien,
}

impl Character {
    pub const ALL: [Character; 6] = [
        Character::Off,
        Character::Robot,
        Character::Radio,
        Character::Telephone,
        Character::Crusher,
        Character::Alien,
    ];
    pub fn label(&self) -> &'static str {
        match self {
            Character::Off => "Aus",
            Character::Robot => "Roboter",
            Character::Radio => "Funk",
            Character::Telephone => "Telefon",
            Character::Crusher => "Bitcrusher",
            Character::Alien => "Alien",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Voice {
    pub character: Character,
    /// Stärke des Charakter-Effekts 0..1.
    pub amount: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Echo {
    pub enabled: bool,
    pub delay_ms: f32,
    pub feedback: f32,
    pub mix: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reverb {
    pub enabled: bool,
    pub room: f32,
    pub damping: f32,
    pub mix: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fx {
    pub denoise: bool,
    pub gate: Gate,
    pub pitch: Pitch,
    pub voice: Voice,
    pub eq: Eq3,
    pub comp: Compressor,
    pub echo: Echo,
    pub reverb: Reverb,
    #[serde(default)]
    pub preset: String,
}

impl Default for Fx {
    fn default() -> Self {
        Self {
            denoise: false,
            gate: Gate { enabled: false, threshold_db: -50.0 },
            pitch: Pitch { enabled: false, semitones: 0.0 },
            voice: Voice { character: Character::Off, amount: 0.7 },
            eq: Eq3 { enabled: false, low_cut_hz: 80.0, low_db: 0.0, mid_db: 0.0, mid_hz: 1200.0, high_db: 0.0 },
            comp: Compressor {
                enabled: false,
                threshold_db: -20.0,
                ratio: 4.0,
                attack_ms: 5.0,
                release_ms: 120.0,
                makeup_db: 4.0,
            },
            echo: Echo { enabled: false, delay_ms: 320.0, feedback: 0.35, mix: 0.3 },
            reverb: Reverb { enabled: false, room: 0.6, damping: 0.5, mix: 0.25 },
            preset: String::from("Natürlich"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    pub id: u64,
    pub name: String,
    pub kind: TrackKind,
    pub volume_db: f32,
    pub muted: bool,
    /// Bearbeiteten Ton auf dem Standardausgang mithören.
    pub monitor: bool,
    pub fx: Fx,
}

// ---------------------------------------------------------------- Einstellungen

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Copy, Default)]
pub enum TransitionKind {
    Cut,
    #[default]
    Fade,
    Slide,
    Wipe,
}

impl TransitionKind {
    pub const ALL: [TransitionKind; 4] = [TransitionKind::Cut, TransitionKind::Fade, TransitionKind::Slide, TransitionKind::Wipe];
    pub fn label(&self) -> &'static str {
        match self {
            TransitionKind::Cut => "Schnitt",
            TransitionKind::Fade => "Überblenden",
            TransitionKind::Slide => "Schieben",
            TransitionKind::Wipe => "Wischen",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Copy)]
pub enum Codec {
    H264,
    Hevc,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Copy)]
pub enum RecordBackend {
    /// Hardware-Encoder von Windows (Media Foundation), braucht kein ffmpeg.
    Windows,
    Ffmpeg,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub codec: Codec,
    pub record_backend: RecordBackend,
    pub record_dir: String,
    pub stream_server: String,
    pub stream_key: String,
    pub ffmpeg_path: String,
    pub transition_ms: u32,
    /// Quellen von Szenen, die gerade nicht laufen, werden angehalten (spart RAM und CPU).
    pub suspend_hidden: bool,
    #[serde(default)]
    pub transition_kind: TransitionKind,
    /// Tutorial beim Start nicht mehr zeigen.
    #[serde(default)]
    pub hide_tutorial: bool,
    /// Weitere Stream-Ziele, eine vollständige Adresse pro Zeile (Multistream).
    #[serde(default)]
    pub extra_streams: String,
    /// Helles statt schwarzes Design.
    #[serde(default)]
    pub light: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let record_dir = dirs::video_dir()
            .or_else(dirs::home_dir)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        Self {
            width: 1920,
            height: 1080,
            fps: 30,
            bitrate_kbps: 8000,
            codec: Codec::H264,
            record_backend: if cfg!(windows) { RecordBackend::Windows } else { RecordBackend::Ffmpeg },
            record_dir,
            stream_server: String::from("rtmp://live.twitch.tv/app"),
            stream_key: String::new(),
            ffmpeg_path: String::new(),
            transition_ms: 300,
            suspend_hidden: true,
            light: false,
            extra_streams: String::new(),
            transition_kind: TransitionKind::Fade,
            hide_tutorial: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub scenes: Vec<Scene>,
    pub active: usize,
    pub tracks: Vec<Track>,
    pub settings: Settings,
    pub next_id: u64,
}

impl Project {
    /// Neue ID. Die oberen 32 Bit sind pro Programmstart zufällig, damit Geräte,
    /// die gemeinsam an einem Projekt arbeiten, keine gleichen IDs vergeben.
    pub fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        ((session_salt() as u64) << 32) | (self.next_id & 0xFFFF_FFFF)
    }

    pub fn active_scene(&self) -> Option<&Scene> {
        self.scenes.get(self.active)
    }

    pub fn active_scene_mut(&mut self) -> Option<&mut Scene> {
        self.scenes.get_mut(self.active)
    }

    pub fn find_item_mut(&mut self, id: u64) -> Option<&mut Item> {
        self.scenes.iter_mut().flat_map(|s| s.items.iter_mut()).find(|i| i.id == id)
    }

    pub fn new_item(&mut self, name: String, kind: SourceKind) -> Item {
        let (cw, ch) = (self.settings.width as f32, self.settings.height as f32);
        let (w, h, fit) = match kind {
            SourceKind::Monitor { .. } | SourceKind::Window { .. } | SourceKind::Color { .. } | SourceKind::TestPattern => {
                (cw, ch, !matches!(kind, SourceKind::Color { .. }))
            }
            SourceKind::Webcam { .. } => (cw * 0.3, cw * 0.3 * 9.0 / 16.0, true),
            SourceKind::Image { .. } => (cw * 0.4, ch * 0.4, true),
            SourceKind::Text { .. } => (cw * 0.5, ch * 0.15, true),
        };
        let (x, y) = match kind {
            SourceKind::Webcam { .. } => (cw - w - cw * 0.03, ch - h - ch * 0.04),
            _ => ((cw - w) / 2.0, (ch - h) / 2.0),
        };
        Item {
            id: self.new_id(),
            name,
            kind,
            x,
            y,
            w,
            h,
            visible: true,
            locked: false,
            opacity: 1.0,
            crop: Crop::default(),
            fit_pending: fit,
        }
    }

    pub fn default_project() -> Self {
        let mut p = Project { scenes: vec![], active: 0, tracks: vec![], settings: Settings::default(), next_id: 0 };
        let id = p.new_id();
        let mut scene = Scene { id, name: "Hauptszene".into(), items: vec![] };
        let bg = p.new_item("Hintergrund".into(), SourceKind::Color { color: [14, 16, 26, 255] });
        scene.items.push(bg);
        if cfg!(windows) {
            let mon = p.new_item("Bildschirm 1".into(), SourceKind::Monitor { index: 1 });
            scene.items.push(mon);
        } else {
            let tp = p.new_item("Testbild".into(), SourceKind::TestPattern);
            scene.items.push(tp);
        }
        p.scenes.push(scene);
        let id = p.new_id();
        p.scenes.push(Scene { id, name: "Pause".into(), items: vec![] });
        let txt = p.new_item(
            "Gleich geht's weiter".into(),
            SourceKind::Text { text: "Gleich geht's weiter".into(), size: 96.0, color: [255, 255, 255, 255], shadow: true },
        );
        let bg = p.new_item("Hintergrund".into(), SourceKind::Color { color: [20, 18, 40, 255] });
        p.scenes[1].items.push(bg);
        p.scenes[1].items.push(txt);

        let id = p.new_id();
        p.tracks.push(Track {
            id,
            name: "Mikrofon".into(),
            kind: TrackKind::Input { device: None },
            volume_db: 0.0,
            muted: false,
            monitor: false,
            fx: Fx::default(),
        });
        let id = p.new_id();
        p.tracks.push(Track {
            id,
            name: "Desktop-Audio".into(),
            kind: TrackKind::Desktop { device: None },
            volume_db: 0.0,
            muted: false,
            monitor: false,
            fx: Fx::default(),
        });
        p
    }
}
