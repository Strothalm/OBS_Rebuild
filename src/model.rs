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
    /// Live-Bild von einer Superquelle im Netzwerk.
    Network { host: String, feed: String, #[serde(default)] code: String },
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
            SourceKind::Network { .. } => "Superquelle (Netzwerk)",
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
    /// Drehung in 90°-Schritten (0, 90, 180, 270).
    #[serde(default)]
    pub rotation: u16,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    #[serde(default)]
    pub blend: BlendMode,
    #[serde(default)]
    pub scale_filter: ScaleFilter,
    /// Farbmarkierung in der Quellenliste.
    #[serde(default)]
    pub color_tag: Option<[u8; 3]>,
    /// Weiches Ein- und Ausblenden beim Sichtbar-/Unsichtbarschalten (ms, 0 = sofort).
    #[serde(default)]
    pub show_fade_ms: u32,
    #[serde(default)]
    pub hide_fade_ms: u32,
    #[serde(default)]
    pub filters: Vec<VideoFilter>,
    /// Zugehörige Gruppe in der Szene.
    #[serde(default)]
    pub group: Option<u64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
pub enum BlendMode {
    #[default]
    Normal,
    Additive,
    Subtract,
    Screen,
    Multiply,
    Lighten,
    Darken,
}

impl BlendMode {
    pub const ALL: [BlendMode; 7] =
        [BlendMode::Normal, BlendMode::Additive, BlendMode::Subtract, BlendMode::Screen, BlendMode::Multiply, BlendMode::Lighten, BlendMode::Darken];
    pub fn label(&self) -> &'static str {
        match self {
            BlendMode::Normal => "Normal",
            BlendMode::Additive => "Addieren",
            BlendMode::Subtract => "Subtrahieren",
            BlendMode::Screen => "Negativ multiplizieren",
            BlendMode::Multiply => "Multiplizieren",
            BlendMode::Lighten => "Aufhellen",
            BlendMode::Darken => "Abdunkeln",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
pub enum ScaleFilter {
    Point,
    #[default]
    Bilinear,
    Bicubic,
    Lanczos,
    Area,
}

impl ScaleFilter {
    pub const ALL: [ScaleFilter; 5] = [ScaleFilter::Point, ScaleFilter::Bilinear, ScaleFilter::Bicubic, ScaleFilter::Lanczos, ScaleFilter::Area];
    pub fn label(&self) -> &'static str {
        match self {
            ScaleFilter::Point => "Punkt (pixelgenau)",
            ScaleFilter::Bilinear => "Bilinear",
            ScaleFilter::Bicubic => "Bikubisch",
            ScaleFilter::Lanczos => "Lanczos (am schärfsten)",
            ScaleFilter::Area => "Fläche",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum FilterKind {
    /// Helligkeit/Kontrast/Gamma -1..1, Sättigung 0..3, Farbton in Grad.
    ColorCorrection { brightness: f32, contrast: f32, gamma: f32, saturation: f32, hue: f32 },
    /// Greenscreen: Schlüsselfarbe, Ähnlichkeit, Glättung, Farbüberlauf-Reduktion (jeweils 0..1).
    ChromaKey { color: [u8; 3], similarity: f32, smoothness: f32, spill: f32 },
    Blur { radius: f32 },
    Sharpen { amount: f32 },
}

impl FilterKind {
    pub fn label(&self) -> &'static str {
        match self {
            FilterKind::ColorCorrection { .. } => "Farbkorrektur",
            FilterKind::ChromaKey { .. } => "Chroma-Key (Greenscreen)",
            FilterKind::Blur { .. } => "Weichzeichnen",
            FilterKind::Sharpen { .. } => "Schärfen",
        }
    }
    pub fn presets() -> Vec<FilterKind> {
        vec![
            FilterKind::ColorCorrection { brightness: 0.0, contrast: 0.0, gamma: 0.0, saturation: 1.0, hue: 0.0 },
            FilterKind::ChromaKey { color: [0, 255, 0], similarity: 0.4, smoothness: 0.08, spill: 0.1 },
            FilterKind::Blur { radius: 4.0 },
            FilterKind::Sharpen { amount: 0.3 },
        ]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct VideoFilter {
    pub id: u64,
    pub name: String,
    pub enabled: bool,
    pub kind: FilterKind,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    pub id: u64,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    #[serde(default)]
    pub collapsed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scene {
    pub id: u64,
    pub name: String,
    pub items: Vec<Item>,
    #[serde(default)]
    pub groups: Vec<Group>,
    /// Eigener Übergang beim Wechsel zu dieser Szene (ID aus der Übergangsliste).
    #[serde(default)]
    pub transition_override: Option<u64>,
    #[serde(default)]
    pub color_tag: Option<[u8; 3]>,
    /// Diese Szene ist der Fehlerscreen: Bei Signalausfall wird automatisch hierher geschaltet.
    #[serde(default)]
    pub error_screen: bool,
}

impl Scene {
    pub fn new(id: u64, name: String) -> Self {
        Self { id, name, items: vec![], groups: vec![], transition_override: None, color_tag: None, error_screen: false }
    }
    /// Ist die Quelle sichtbar (auch ihre Gruppe)?
    pub fn item_visible(&self, it: &Item) -> bool {
        it.visible && it.group.and_then(|g| self.groups.iter().find(|x| x.id == g)).is_none_or(|g| g.visible)
    }
    pub fn item_locked(&self, it: &Item) -> bool {
        it.locked || it.group.and_then(|g| self.groups.iter().find(|x| x.id == g)).is_some_and(|g| g.locked)
    }
}

// ---------------------------------------------------------------- Audio

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum TrackKind {
    /// Mikrofon oder anderer Eingang. `None` = Standardgerät.
    Input { device: Option<String> },
    /// Systemton (Loopback eines Ausgabegeräts). `None` = Standardgerät.
    Desktop { device: Option<String> },
    /// Ton von einer Superquelle im Netzwerk.
    Network { host: String, feed: String, #[serde(default)] code: String },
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
    /// Über eine Farbe (z. B. Schwarz) blenden.
    FadeToColor,
    /// Neues Bild schiebt sich über das alte.
    Swipe,
    /// Neues Bild wächst aus der Mitte.
    Zoom,
}

impl TransitionKind {
    pub const ALL: [TransitionKind; 7] = [
        TransitionKind::Cut,
        TransitionKind::Fade,
        TransitionKind::FadeToColor,
        TransitionKind::Slide,
        TransitionKind::Swipe,
        TransitionKind::Wipe,
        TransitionKind::Zoom,
    ];
    pub fn label(&self) -> &'static str {
        match self {
            TransitionKind::Cut => "Schnitt",
            TransitionKind::Fade => "Überblenden",
            TransitionKind::Slide => "Schieben",
            TransitionKind::Wipe => "Wischen",
            TransitionKind::FadeToColor => "Farbblende",
            TransitionKind::Swipe => "Darüberschieben",
            TransitionKind::Zoom => "Zoom",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
pub enum Direction {
    #[default]
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub const ALL: [Direction; 4] = [Direction::Left, Direction::Right, Direction::Up, Direction::Down];
    pub fn label(&self) -> &'static str {
        match self {
            Direction::Left => "nach links",
            Direction::Right => "nach rechts",
            Direction::Up => "nach oben",
            Direction::Down => "nach unten",
        }
    }
}

/// Selbst angelegter Übergang.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Transition {
    pub id: u64,
    pub name: String,
    pub kind: TransitionKind,
    pub duration_ms: u32,
    #[serde(default)]
    pub direction: Direction,
    /// Farbe für die Farbblende.
    #[serde(default)]
    pub color: [u8; 3],
    /// Weiche Kante beim Wischen (0..1).
    #[serde(default = "default_softness")]
    pub softness: f32,
}

fn default_softness() -> f32 {
    0.15
}

pub fn default_transitions() -> Vec<Transition> {
    let t = |id: u64, name: &str, kind: TransitionKind, ms: u32| Transition {
        id,
        name: name.into(),
        kind,
        duration_ms: ms,
        direction: Direction::Left,
        color: [0, 0, 0],
        softness: 0.15,
    };
    vec![
        t(1, "Schnitt", TransitionKind::Cut, 0),
        t(2, "Überblenden", TransitionKind::Fade, 300),
        t(3, "Schwarzblende", TransitionKind::FadeToColor, 700),
        t(4, "Schieben", TransitionKind::Slide, 500),
        t(5, "Wischen", TransitionKind::Wipe, 600),
    ]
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
    #[serde(default)]
    pub transitions: Vec<Transition>,
    #[serde(default)]
    pub current_transition: u64,
    #[serde(default)]
    pub out: OutputCfg,
    #[serde(default)]
    pub general: GeneralCfg,
    #[serde(default)]
    pub look: LookCfg,
    #[serde(default)]
    pub hotkeys: Vec<crate::hotkeys::Binding>,
    #[serde(default)]
    pub feeds: FeedCfg,
    /// Wofür dieser Rechner eingesetzt wird. `None` = beim Start fragen.
    #[serde(default)]
    pub role: Option<Role>,
    #[serde(default = "yes")]
    pub ask_role: bool,
    #[serde(default)]
    pub safety: SafetyCfg,
}

/// Sicherheitsfunktionen für den Dauerbetrieb.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetyCfg {
    /// Nach so vielen Sekunden ohne Signal auf den Fehlerscreen schalten (0 = aus).
    pub signal_timeout_sec: f32,
    /// Wenn das Signal wieder da ist, zur vorherigen Szene zurückschalten.
    pub auto_return: bool,
    /// Aufnahmen alle n Minuten in eine neue Datei schreiben (0 = aus).
    pub split_minutes: u32,
    /// Warnen, wenn weniger als so viele GB frei sind.
    pub disk_warn_gb: u32,
    /// Abgebrochenen Stream automatisch neu starten.
    pub stream_reconnect: bool,
    pub warn_performance: bool,
    pub warn_sounds: bool,
    /// Lautstärke der Warntöne 0..1.
    pub warn_volume: f32,
}

impl Default for SafetyCfg {
    fn default() -> Self {
        Self {
            signal_timeout_sec: 3.0,
            auto_return: true,
            split_minutes: 30,
            disk_warn_gb: 20,
            stream_reconnect: true,
            warn_performance: true,
            warn_sounds: true,
            warn_volume: 0.6,
        }
    }
}

fn yes() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Role {
    /// Nimmt alle Signale an und verteilt sie im Netzwerk.
    Superquelle,
    /// Holt Bilder und Ton von einer Superquelle (z. B. Beamer oder Stream).
    Receiver,
    /// Alles auf einem Gerät.
    Single,
}

impl Role {
    pub fn label(&self) -> &'static str {
        match self {
            Role::Superquelle => "Superquelle",
            Role::Receiver => "Empfänger",
            Role::Single => "Einzelplatz",
        }
    }
}

/// Eine im Netzwerk freigegebene Bildquelle der Superquelle.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Share {
    pub id: u64,
    pub name: String,
    pub source: SourceKind,
    /// Zugehöriger Ton (z. B. HDMI-Ton des Capture-Sticks).
    #[serde(default)]
    pub audio_track: Option<u64>,
    /// Was bei der Sicherungsaufnahme aufgenommen wird.
    #[serde(default)]
    pub backup: BackupMode,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
pub enum BackupMode {
    /// Bild und Ton zusammen.
    #[default]
    Full,
    VideoOnly,
    AudioOnly,
    Off,
}

impl BackupMode {
    pub const ALL: [BackupMode; 4] = [BackupMode::Full, BackupMode::VideoOnly, BackupMode::AudioOnly, BackupMode::Off];
    pub fn label(&self) -> &'static str {
        match self {
            BackupMode::Full => "Komplett (Bild + Ton)",
            BackupMode::VideoOnly => "Nur Video",
            BackupMode::AudioOnly => "Nur Audio",
            BackupMode::Off => "Gar nicht",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct FeedCfg {
    /// Superquelle ist eingeschaltet.
    pub enabled: bool,
    pub port: u16,
    /// Name, unter dem die Superquelle im Netzwerk erscheint.
    pub name: String,
    /// Optionaler Zugangscode.
    pub code: String,
    /// JPEG-Qualität der Übertragung (50–95).
    pub quality: u8,
    pub share_program: bool,
    pub share_program_audio: bool,
    pub shares: Vec<Share>,
    /// Audiospuren, die einzeln freigegeben werden.
    pub audio_tracks: Vec<u64>,
    /// Code, mit dem dieser Rechner als Empfänger bei Superquellen anfragt.
    pub client_code: String,
    /// Tonspuren, die bei der Sicherung zusätzlich als WAV aufgenommen werden.
    pub backup_tracks: Vec<u64>,
}

impl Default for FeedCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            port: crate::feeds::PORT,
            name: std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "Superquelle".into()),
            code: String::new(),
            quality: 82,
            share_program: true,
            share_program_audio: true,
            shares: vec![],
            audio_tracks: vec![],
            client_code: String::new(),
            backup_tracks: vec![],
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
pub enum Encoder {
    /// Bester verfügbarer Hardware-Encoder, sonst x264.
    #[default]
    Auto,
    Nvenc,
    Amf,
    Qsv,
    X264,
    /// Windows Media Foundation (Hardware, ohne ffmpeg) – nur für Aufnahmen.
    MediaFoundation,
}

impl Encoder {
    pub fn label(&self) -> &'static str {
        match self {
            Encoder::Auto => "Automatisch (empfohlen)",
            Encoder::Nvenc => "NVIDIA NVENC",
            Encoder::Amf => "AMD AMF",
            Encoder::Qsv => "Intel QuickSync",
            Encoder::X264 => "x264 (Prozessor)",
            Encoder::MediaFoundation => "Windows-Hardware (ohne ffmpeg)",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
pub enum RateControl {
    #[default]
    Cbr,
    Vbr,
    /// Feste Qualität (nur Aufnahme sinnvoll).
    Cqp,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
pub enum Speed {
    Quality,
    #[default]
    Balanced,
    Performance,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
pub enum RecFormat {
    #[default]
    Mp4,
    Mkv,
    Mov,
    Flv,
}

impl RecFormat {
    pub fn ext(&self) -> &'static str {
        match self {
            RecFormat::Mp4 => "mp4",
            RecFormat::Mkv => "mkv",
            RecFormat::Mov => "mov",
            RecFormat::Flv => "flv",
        }
    }
}

/// Ausgabe-Einstellungen (wie „Ausgabe“ in OBS).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputCfg {
    pub stream_encoder: Encoder,
    pub stream_rate: RateControl,
    pub keyint_sec: u32,
    pub speed: Speed,
    pub audio_kbps: u32,
    pub rec_encoder: Encoder,
    pub rec_rate: RateControl,
    pub rec_bitrate_kbps: u32,
    /// Qualitätsstufe bei fester Qualität (niedriger = besser), 14–30.
    pub rec_cq: u32,
    pub rec_format: RecFormat,
    /// Dateiname mit Platzhaltern %Y %m %d %H %M %S und %SZENE.
    pub filename: String,
    /// Ausgabe (skaliert), 0 = wie Leinwand.
    pub out_width: u32,
    pub out_height: u32,
    pub downscale: ScaleFilter,
    pub monitor_device: Option<String>,
    /// Stream-Verzögerung in Sekunden (0 = live).
    pub stream_delay_sec: u32,
}

impl Default for OutputCfg {
    fn default() -> Self {
        Self {
            stream_encoder: Encoder::Auto,
            stream_rate: RateControl::Cbr,
            keyint_sec: 2,
            speed: Speed::Balanced,
            audio_kbps: 160,
            rec_encoder: if cfg!(windows) { Encoder::MediaFoundation } else { Encoder::Auto },
            rec_rate: RateControl::Vbr,
            rec_bitrate_kbps: 16000,
            rec_cq: 20,
            rec_format: RecFormat::Mp4,
            filename: "mlgrt %Y-%m-%d %H-%M-%S".into(),
            out_width: 0,
            out_height: 0,
            downscale: ScaleFilter::Lanczos,
            monitor_device: None,
            stream_delay_sec: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralCfg {
    pub confirm_stream_start: bool,
    pub confirm_stream_stop: bool,
    pub confirm_rec_stop: bool,
    pub auto_record_with_stream: bool,
    pub stop_record_with_stream: bool,
    pub snap: bool,
    pub snap_px: f32,
    pub snap_edges: bool,
    pub snap_sources: bool,
    pub snap_center: bool,
}

impl Default for GeneralCfg {
    fn default() -> Self {
        Self {
            confirm_stream_start: false,
            confirm_stream_stop: true,
            confirm_rec_stop: false,
            auto_record_with_stream: false,
            stop_record_with_stream: true,
            snap: true,
            snap_px: 10.0,
            snap_edges: true,
            snap_sources: true,
            snap_center: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
pub enum MixerLayout {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LookCfg {
    pub ui_scale: f32,
    pub mixer: MixerLayout,
    pub reduce_motion: bool,
    pub high_contrast: bool,
    pub show_ram: bool,
}

impl Default for LookCfg {
    fn default() -> Self {
        Self { ui_scale: 1.0, mixer: MixerLayout::Vertical, reduce_motion: false, high_contrast: false, show_ram: true }
    }
}

impl Settings {
    /// Füllt fehlende Werte aus älteren Projekten auf.
    pub fn migrate(&mut self) {
        if self.transitions.is_empty() {
            self.transitions = default_transitions();
            // Alte Einstellung übernehmen.
            self.current_transition = match self.transition_kind {
                TransitionKind::Cut => 1,
                TransitionKind::Slide => 4,
                TransitionKind::Wipe => 5,
                _ => 2,
            };
            if let Some(t) = self.transitions.iter_mut().find(|t| t.id == self.current_transition && t.kind != TransitionKind::Cut) {
                t.duration_ms = self.transition_ms.max(50);
            }
        }
        if !self.transitions.iter().any(|t| t.id == self.current_transition) {
            self.current_transition = self.transitions[0].id;
        }
        crate::hotkeys::fill_defaults(&mut self.hotkeys);
        // Ältere Projekte: Aufnahme über ffmpeg war gewählt.
        if self.record_backend == RecordBackend::Ffmpeg && self.out.rec_encoder == Encoder::MediaFoundation {
            self.out.rec_encoder = Encoder::Auto;
            self.record_backend = RecordBackend::Windows;
        }
        if !cfg!(windows) && self.out.rec_encoder == Encoder::MediaFoundation {
            self.out.rec_encoder = Encoder::Auto;
        }
        if self.out.filename.trim().is_empty() {
            self.out.filename = OutputCfg::default().filename;
        }
        self.look.ui_scale = self.look.ui_scale.clamp(0.7, 2.0);
    }

    pub fn transition(&self, id: Option<u64>) -> Transition {
        let id = id.unwrap_or(self.current_transition);
        self.transitions
            .iter()
            .find(|t| t.id == id)
            .or_else(|| self.transitions.iter().find(|t| t.id == self.current_transition))
            .cloned()
            .unwrap_or_else(|| default_transitions()[1].clone())
    }

    /// Ausgabeauflösung (skaliert oder wie die Leinwand).
    pub fn output_size(&self) -> (u32, u32) {
        if self.out.out_width >= 16 && self.out.out_height >= 16 {
            (self.out.out_width & !1, self.out.out_height & !1)
        } else {
            (self.width, self.height)
        }
    }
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
            transitions: default_transitions(),
            current_transition: 2,
            out: OutputCfg::default(),
            general: GeneralCfg::default(),
            look: LookCfg::default(),
            hotkeys: crate::hotkeys::defaults(),
            feeds: FeedCfg::default(),
            role: None,
            ask_role: true,
            safety: SafetyCfg::default(),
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
            SourceKind::Monitor { .. } | SourceKind::Window { .. } | SourceKind::Color { .. } | SourceKind::TestPattern | SourceKind::Network { .. } => {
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
            rotation: 0,
            flip_h: false,
            flip_v: false,
            blend: BlendMode::Normal,
            scale_filter: ScaleFilter::Bilinear,
            color_tag: None,
            show_fade_ms: 0,
            hide_fade_ms: 0,
            filters: vec![],
            group: None,
        }
    }

    pub fn default_project() -> Self {
        let mut p = Project { scenes: vec![], active: 0, tracks: vec![], settings: Settings::default(), next_id: 0 };
        let id = p.new_id();
        let mut scene = Scene::new(id, "Hauptszene".into());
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
        p.scenes.push(Scene::new(id, "Pause".into()));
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
