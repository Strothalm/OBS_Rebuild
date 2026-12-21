//! Ausgaben: Aufnahme (Windows-Hardware-Encoder oder ffmpeg) und Livestream (ffmpeg, RTMP).

use crate::model::{Codec, Encoder, RateControl, Settings, Speed};
use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};
use parking_lot::Mutex;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Default, Clone)]
pub struct SinkStatus {
    pub running: bool,
    pub error: Option<String>,
    pub kbps: f32,
    pub started: Option<Instant>,
    pub dropped: u64,
    pub target: String,
}

pub type StatusRef = Arc<Mutex<SinkStatus>>;

pub trait Sink: Send {
    fn video(&mut self, rgba: &[u8], w: u32, h: u32, ts: Duration);
    fn audio(&mut self, pcm: &[f32]);
    fn stop(self: Box<Self>);
    fn status(&self) -> StatusRef;
}

#[derive(Default)]
pub struct Outputs {
    pub rec: Option<Box<dyn Sink>>,
    pub stream: Option<Box<dyn Sink>>,
    pub rec_status: StatusRef,
    pub stream_status: StatusRef,
    /// Aufnahme pausiert: Bild und Ton gehen nicht in die Datei, sie läuft danach lückenlos weiter.
    pub rec_paused: bool,
    /// Wiederholungspuffer (kurze Teile in einem Zwischenordner).
    pub replay: Option<Box<dyn Sink>>,
    pub replay_status: StatusRef,
    pub replay_dir: Option<PathBuf>,
}

impl Outputs {
    pub fn active(&self) -> bool {
        self.rec.is_some() || self.stream.is_some()
    }

    pub fn push_video(&mut self, rgba: &[u8], w: u32, h: u32, ts: Duration) {
        if let Some(s) = self.rec.as_mut().filter(|_| !self.rec_paused) {
            s.video(rgba, w, h, ts);
        }
        if let Some(s) = self.replay.as_mut() {
            s.video(rgba, w, h, ts);
        }
        if let Some(s) = self.stream.as_mut() {
            s.video(rgba, w, h, ts);
        }
    }
    /// Ton mit getrennten Aufnahmespuren: `tracks[k]` ist die Mischung für Spur k+1.
    pub fn push_audio_tracks(&mut self, master: &[f32], tracks: &[Vec<f32>], rec_sel: &[usize]) {
        if let Some(s) = self.rec.as_mut().filter(|_| !self.rec_paused) {
            if rec_sel.len() <= 1 {
                s.audio(tracks.get(rec_sel.first().copied().unwrap_or(0)).map(|v| v.as_slice()).unwrap_or(master));
            } else {
                // Spuren verschachteln: L1 R1 L2 R2 … je Abtastpunkt.
                let frames = master.len() / 2;
                let mut inter = Vec::with_capacity(frames * 2 * rec_sel.len());
                for f in 0..frames {
                    for &k in rec_sel {
                        let t = tracks.get(k).map(|v| v.as_slice()).unwrap_or(master);
                        inter.push(t.get(2 * f).copied().unwrap_or(0.0));
                        inter.push(t.get(2 * f + 1).copied().unwrap_or(0.0));
                    }
                }
                s.audio(&inter);
            }
        }
        if let Some(s) = self.stream.as_mut() {
            s.audio(master);
        }
        if let Some(s) = self.replay.as_mut() {
            s.audio(master);
        }
    }

    pub fn push_audio(&mut self, pcm: &[f32]) {
        if let Some(s) = self.rec.as_mut().filter(|_| !self.rec_paused) {
            s.audio(pcm);
        }
        if let Some(s) = self.replay.as_mut() {
            s.audio(pcm);
        }
        if let Some(s) = self.stream.as_mut() {
            s.audio(pcm);
        }
    }
    /// Räumt Ausgaben auf, die mit einem Fehler beendet wurden.
    pub fn reap(&mut self) {
        if self.rec.as_ref().is_some_and(|s| !s.status().lock().running) {
            if let Some(s) = self.rec.take() {
                s.stop();
            }
        }
        if self.stream.as_ref().is_some_and(|s| !s.status().lock().running) {
            if let Some(s) = self.stream.take() {
                s.stop();
            }
        }
        if self.replay.as_ref().is_some_and(|s| !s.status().lock().running) {
            if let Some(s) = self.replay.take() {
                s.stop();
            }
        }
        if self.rec.is_none() {
            self.rec_paused = false;
        }
    }
}

/// Ausgewählte Aufnahmespuren (0-basiert), mindestens Spur 1.
pub fn rec_track_list(s: &Settings) -> Vec<usize> {
    let v: Vec<usize> = (0..6).filter(|i| s.out.rec_tracks & (1 << i) != 0).collect();
    if v.is_empty() { vec![0] } else { v }
}

/// Länge eines Teils im Wiederholungspuffer (Sekunden).
const REPLAY_SEG: u32 = 2;

pub fn start_replay(out: &mut Outputs, s: &Settings) -> Result<(), String> {
    if out.replay.is_some() {
        return Err("Wiederholungspuffer läuft bereits".into());
    }
    let dir = std::env::temp_dir().join(format!("mlgrt-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Zwischenordner nicht verfügbar: {e}"))?;
    let status: StatusRef = Arc::new(Mutex::new(SinkStatus::default()));
    let wrap = s.out.replay_s.clamp(5, 21_600) / REPLAY_SEG + 3;
    let sink = FfmpegSink::start(s, Target::Replay(dir.clone(), wrap), status.clone(), Profile::recording(s))?;
    out.replay_status = status;
    out.replay = Some(Box::new(sink));
    out.replay_dir = Some(dir);
    Ok(())
}

pub fn stop_replay(out: &mut Outputs) {
    if let Some(s) = out.replay.take() {
        s.stop();
    }
}

/// Die letzten Sekunden des Puffers als MP4 in den Aufnahmeordner schreiben (im Hintergrund).
pub fn save_replay(out: &mut Outputs, s: &Settings) -> Result<String, String> {
    if out.replay.is_none() {
        return Err("Wiederholungspuffer läuft nicht (Steuerung → Wiederholungspuffer starten)".into());
    }
    let dir = out.replay_dir.clone().ok_or("Kein Zwischenordner")?;
    let ffmpeg = find_ffmpeg(s).ok_or("ffmpeg fehlt")?;
    let mut parts: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "ts"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if parts.is_empty() {
        return Err("Noch nichts im Puffer – kurz warten".into());
    }
    parts.sort();
    let need = (s.out.replay_s / REPLAY_SEG + 1) as usize;
    let take: Vec<PathBuf> = parts.iter().rev().take(need).rev().map(|(_, p)| p.clone()).collect();
    // Teile kopieren, damit der Puffer sie währenddessen überschreiben darf.
    let work = dir.join(format!("save-{}", timestamp()));
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let mut copies = vec![];
    for (i, p) in take.iter().enumerate() {
        let dst = work.join(format!("{i:04}.ts"));
        if std::fs::copy(p, &dst).is_ok() {
            copies.push(dst);
        }
    }
    let rec_dir = PathBuf::from(&s.record_dir);
    std::fs::create_dir_all(&rec_dir).map_err(|e| format!("Aufnahmeordner nicht verfügbar: {e}"))?;
    let target = rec_dir.join(format!("Wiederholung {}.mp4", timestamp()));
    let t2 = target.clone();
    std::thread::spawn(move || {
        let list = copies.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>().join("|");
        let mut c = Command::new(&ffmpeg);
        c.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(format!("concat:{list}"))
            .args(["-c", "copy", "-bsf:a", "aac_adtstoasc", "-movflags", "+faststart"])
            .arg(&t2)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        no_window(&mut c);
        let _ = c.status();
        let _ = std::fs::remove_dir_all(&work);
    });
    Ok(format!("Wiederholung gespeichert: {}", target.display()))
}

/// Aufnahme pausieren/fortsetzen. Rückgabe: jetzt pausiert?
pub fn toggle_pause(out: &mut Outputs) -> Result<bool, String> {
    if out.rec.is_none() {
        return Err("Es läuft keine Aufnahme".into());
    }
    out.rec_paused = !out.rec_paused;
    Ok(out.rec_paused)
}

/// MKV-, FLV- oder TS-Aufnahme ohne neu zu kodieren in MP4 umwandeln (wie „Remuxen“ in OBS).
pub fn remux(ffmpeg: &std::path::Path, input: &std::path::Path) -> Result<PathBuf, String> {
    let out = input.with_extension("mp4");
    let out = if out == input { input.with_file_name(format!("{} (remux).mp4", input.file_stem().unwrap_or_default().to_string_lossy())) } else { out };
    if out.exists() {
        return Err(format!("{} gibt es schon", out.display()));
    }
    let mut c = Command::new(ffmpeg);
    c.args(["-hide_banner", "-loglevel", "error", "-y", "-i"]).arg(input).args(["-map", "0", "-c", "copy", "-movflags", "+faststart"]).arg(&out).stdout(Stdio::null()).stderr(Stdio::piped());
    no_window(&mut c);
    let o = c.output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(out)
    } else {
        let _ = std::fs::remove_file(&out);
        Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("Remuxen fehlgeschlagen").to_string())
    }
}

/// Dateiname aus dem Muster der Einstellungen, z. B. „mlgrt-Broadcast %Y-%m-%d %H-%M-%S“.
/// `%SZENE` wird durch den Namen der laufenden Szene ersetzt.
pub fn file_name(pattern: &str, scene: &str) -> String {
    use chrono::format::{Item, StrftimeItems};
    let clean = |t: &str| t.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect::<String>();
    let pat = pattern.replace("%SZENE", &clean(scene).replace('%', ""));
    let ok = !pat.trim().is_empty() && StrftimeItems::new(&pat).all(|i| !matches!(i, Item::Error));
    let pat = if ok { pat } else { "mlgrt-Broadcast %Y-%m-%d %H-%M-%S".to_string() };
    let name = clean(&chrono::Local::now().format(&pat).to_string());
    let name = name.trim().trim_end_matches('.').to_string();
    if name.is_empty() { "mlgrt-Broadcast".into() } else { name }
}

pub fn start_recording(out: &mut Outputs, s: &Settings, scene: &str) -> Result<String, String> {
    if out.rec.is_some() {
        return Err("Aufnahme läuft bereits".into());
    }
    let dir = PathBuf::from(&s.record_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Aufnahmeordner nicht verfügbar: {e}"))?;
    let base = file_name(&s.out.filename, scene);
    // Nicht überschreiben: bei Namensgleichheit eine Zahl anhängen.
    let unique = |ext: &str| {
        let mut p = dir.join(format!("{base}.{ext}"));
        let mut n = 2;
        while p.exists() {
            p = dir.join(format!("{base} ({n}).{ext}"));
            n += 1;
        }
        p
    };
    let status: StatusRef = Arc::new(Mutex::new(SinkStatus::default()));
    let multi = rec_track_list(s).len() > 1;
    let sink: Box<dyn Sink> = match s.out.rec_encoder {
        // Der Windows-Encoder kann nur eine Tonspur: bei mehreren Spuren ffmpeg nehmen.
        #[cfg(windows)]
        Encoder::MediaFoundation if !multi => Box::new(win_rec::WinRecorder::start(s, unique("mp4"), status.clone())?),
        // iPad: immer der eingebaute Hardware-Encoder (H.264/HEVC + AAC, MP4).
        #[cfg(target_os = "ios")]
        _ => {
            let _ = multi;
            Box::new(crate::ios_av::Recorder::start(s, unique("mp4"), status.clone())?)
        }
        #[cfg(not(target_os = "ios"))]
        _ => {
            let path = unique(s.out.rec_format.ext());
            Box::new(FfmpegSink::start(s, Target::File(path), status.clone(), Profile::recording(s))?)
        }
    };
    let target = status.lock().target.clone();
    out.rec_status = status;
    out.rec = Some(sink);
    Ok(target)
}

pub fn stop_recording(out: &mut Outputs) {
    if let Some(s) = out.rec.take() {
        s.stop();
    }
}

pub fn start_stream(out: &mut Outputs, s: &Settings) -> Result<(), String> {
    if out.stream.is_some() {
        return Err("Stream läuft bereits".into());
    }
    let targets = stream_targets(s);
    if targets.is_empty() {
        return Err("Kein Stream-Ziel eingetragen (Einstellungen → Stream)".into());
    }
    let status: StatusRef = Arc::new(Mutex::new(SinkStatus::default()));
    #[cfg(target_os = "ios")]
    let sink: Box<dyn Sink> = Box::new(crate::ios_av::Streamer::start(s, targets, status.clone())?);
    #[cfg(not(target_os = "ios"))]
    let sink: Box<dyn Sink> = Box::new(FfmpegSink::start(s, Target::Stream(targets), status.clone(), Profile::stream(s))?);
    out.stream_status = status;
    out.stream = Some(sink);
    Ok(())
}

/// Alle Ziele: Hauptserver (+ Schlüssel) und weitere Ziele (eine vollständige Adresse pro Zeile).
pub fn stream_targets(s: &Settings) -> Vec<String> {
    let mut v = Vec::new();
    let server = s.stream_server.trim().trim_end_matches('/');
    if !server.is_empty() {
        let key = s.stream_key.trim();
        let proto = protocol(server);
        if key.is_empty() {
            v.push(server.to_string());
        } else if proto == "srt" {
            // Bei SRT steckt der Schlüssel als streamid in der Adresse.
            let sep = if server.contains('?') { '&' } else { '?' };
            v.push(format!("{server}{sep}streamid={key}"));
        } else {
            v.push(format!("{server}/{key}"));
        }
    }
    for line in s.extra_streams.lines() {
        let l = line.trim();
        if !l.is_empty() && !l.starts_with('#') {
            v.push(l.to_string());
        }
    }
    v
}

pub fn protocol(url: &str) -> &'static str {
    let l = url.to_ascii_lowercase();
    if l.starts_with("rtmps://") {
        "rtmps"
    } else if l.starts_with("rtmp://") {
        "rtmp"
    } else if l.starts_with("srt://") {
        "srt"
    } else if l.starts_with("rist://") {
        "rist"
    } else if l.starts_with("udp://") || l.starts_with("tcp://") {
        "udp"
    } else if l.starts_with("http://") || l.starts_with("https://") {
        "whip"
    } else {
        "?"
    }
}

/// Container-Format für ffmpeg je nach Protokoll.
fn muxer(url: &str) -> &'static str {
    match protocol(url) {
        "rtmp" | "rtmps" => "flv",
        "whip" => "whip",
        _ => "mpegts",
    }
}

/// Adresse ohne Streamschlüssel, für die Anzeige.
pub fn redact(url: &str) -> String {
    let base = url.split('?').next().unwrap_or(url);
    match protocol(url) {
        "rtmp" | "rtmps" => base.rsplit_once('/').map(|(a, _)| format!("{a}/•••")).unwrap_or_else(|| base.to_string()),
        _ => base.to_string(),
    }
}

pub fn stop_stream(out: &mut Outputs) {
    if let Some(s) = out.stream.take() {
        s.stop();
    }
}

/// Ortszeit für Dateinamen, z. B. „2026-12-19 14-03-27“.
pub fn timestamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H-%M-%S").to_string()
}

// ---------------------------------------------------------------- ffmpeg

pub fn find_ffmpeg(s: &Settings) -> Option<PathBuf> {
    let mut candidates = vec![];
    if !s.ffmpeg_path.trim().is_empty() {
        candidates.push(PathBuf::from(s.ffmpeg_path.trim()));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" }));
        }
    }
    candidates.push(PathBuf::from("ffmpeg"));
    candidates.into_iter().find(|p| {
        let mut c = Command::new(p);
        c.arg("-version").stdout(Stdio::null()).stderr(Stdio::null());
        no_window(&mut c);
        c.status().map(|s| s.success()).unwrap_or(false)
    })
}

pub(crate) fn no_window(c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = c;
}

fn encoder_works(ffmpeg: &PathBuf, enc: &str) -> bool {
    static CACHE: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());
    if let Some((_, ok)) = CACHE.lock().iter().find(|(e, _)| e == enc) {
        return *ok;
    }
    let mut c = Command::new(ffmpeg);
    c.args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=s=320x180:d=0.1", "-frames:v", "2", "-c:v", enc, "-f", "null", "-"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    no_window(&mut c);
    let ok = c.status().map(|s| s.success()).unwrap_or(false);
    CACHE.lock().push((enc.to_string(), ok));
    ok
}

/// Name des ffmpeg-Encoders für die Auswahl. „Automatisch“ nimmt den schnellsten, der funktioniert.
fn ffmpeg_encoder(ffmpeg: &PathBuf, codec: Codec, choice: Encoder) -> Result<&'static str, String> {
    let (nv, amf, qsv, mf, cpu) = match codec {
        Codec::H264 => ("h264_nvenc", "h264_amf", "h264_qsv", "h264_mf", "libx264"),
        Codec::Hevc => ("hevc_nvenc", "hevc_amf", "hevc_qsv", "hevc_mf", "libx265"),
    };
    let wanted = match choice {
        Encoder::Auto => {
            return Ok([nv, amf, qsv, mf].into_iter().find(|e| encoder_works(ffmpeg, e)).unwrap_or(cpu));
        }
        Encoder::Nvenc => nv,
        Encoder::Amf => amf,
        Encoder::Qsv => qsv,
        Encoder::X264 => cpu,
        Encoder::MediaFoundation => mf,
    };
    if encoder_works(ffmpeg, wanted) {
        Ok(wanted)
    } else {
        Err(format!("{} ist auf diesem PC nicht verfügbar (Grafikkarte oder Treiber). Wähle „Automatisch“.", choice.label()))
    }
}

/// Prüft, welche Encoder auf diesem PC funktionieren (für die Einstellungen).
pub fn probe_encoders(s: &Settings) -> Result<Vec<(String, bool)>, String> {
    let ffmpeg = find_ffmpeg(s).ok_or("ffmpeg wurde nicht gefunden")?;
    let mut v = Vec::new();
    for (name, enc) in [("NVIDIA NVENC", "h264_nvenc"), ("AMD AMF", "h264_amf"), ("Intel QuickSync", "h264_qsv"), ("Windows Media Foundation", "h264_mf"), ("x264", "libx264")] {
        v.push((name.to_string(), encoder_works(&ffmpeg, enc)));
    }
    Ok(v)
}

/// Encoder-Einstellungen für eine Ausgabe.
pub struct Profile {
    pub encoder: Encoder,
    pub rate: RateControl,
    pub bitrate_kbps: u32,
    pub cq: u32,
    pub keyint_sec: u32,
    pub speed: Speed,
    pub audio_kbps: u32,
    pub live: bool,
    pub with_video: bool,
    pub with_audio: bool,
    /// Eigene Bildgröße (z. B. Sicherungsaufnahme eines einzelnen Signals).
    pub size: Option<(u32, u32)>,
    /// Anzahl der Tonspuren (je Stereo). Mehr als 1 nur bei Aufnahmen.
    pub audio_tracks: u32,
}

impl Profile {
    pub fn stream(s: &Settings) -> Self {
        let rate = if s.out.stream_rate == RateControl::Cqp { RateControl::Cbr } else { s.out.stream_rate };
        Self {
            encoder: if s.out.stream_encoder == Encoder::MediaFoundation { Encoder::Auto } else { s.out.stream_encoder },
            rate,
            bitrate_kbps: s.bitrate_kbps,
            cq: 23,
            keyint_sec: s.out.keyint_sec.clamp(1, 10),
            speed: s.out.speed,
            audio_kbps: s.out.audio_kbps,
            live: true,
            with_video: true,
            with_audio: true,
            size: None,
            audio_tracks: 1,
        }
    }
    pub fn recording(s: &Settings) -> Self {
        Self {
            encoder: if s.out.rec_encoder == Encoder::MediaFoundation { Encoder::Auto } else { s.out.rec_encoder },
            rate: s.out.rec_rate,
            bitrate_kbps: s.out.rec_bitrate_kbps,
            cq: s.out.rec_cq.clamp(10, 40),
            keyint_sec: s.out.keyint_sec.clamp(1, 10),
            speed: s.out.speed,
            audio_kbps: s.out.audio_kbps.max(160),
            live: false,
            with_video: true,
            with_audio: true,
            size: None,
            audio_tracks: rec_track_list(s).len() as u32,
        }
    }

    /// ffmpeg-Argumente für Ratenkontrolle, Tempo und Profil.
    fn args(&self, enc: &str, fps: u32) -> Vec<String> {
        let br = format!("{}k", self.bitrate_kbps);
        let peak = format!("{}k", self.bitrate_kbps * 3 / 2);
        let buf = format!("{}k", self.bitrate_kbps * 2);
        let cq = self.cq.to_string();
        let mut a: Vec<String> = vec![];
        let mut push = |v: &[&str]| a.extend(v.iter().map(|s| s.to_string()));
        let family = if enc.ends_with("nvenc") {
            "nvenc"
        } else if enc.ends_with("amf") {
            "amf"
        } else if enc.ends_with("qsv") {
            "qsv"
        } else if enc.ends_with("_mf") {
            "mf"
        } else {
            "cpu"
        };
        match (family, self.rate) {
            ("cpu", RateControl::Cbr) => push(&["-b:v", &br, "-minrate", &br, "-maxrate", &br, "-bufsize", &buf]),
            ("cpu", RateControl::Vbr) => push(&["-b:v", &br, "-maxrate", &peak, "-bufsize", &buf]),
            ("cpu", RateControl::Cqp) => push(&["-crf", &cq]),
            ("nvenc", RateControl::Cbr) => push(&["-rc", "cbr", "-b:v", &br, "-maxrate", &br, "-bufsize", &buf]),
            ("nvenc", RateControl::Vbr) => push(&["-rc", "vbr", "-b:v", &br, "-maxrate", &peak, "-bufsize", &buf]),
            ("nvenc", RateControl::Cqp) => push(&["-rc", "constqp", "-qp", &cq]),
            ("amf", RateControl::Cbr) => push(&["-rc", "cbr", "-b:v", &br, "-maxrate", &br, "-bufsize", &buf]),
            ("amf", RateControl::Vbr) => push(&["-rc", "vbr_peak", "-b:v", &br, "-maxrate", &peak]),
            ("amf", RateControl::Cqp) => push(&["-rc", "cqp", "-qp_i", &cq, "-qp_p", &cq, "-qp_b", &cq]),
            ("qsv", RateControl::Cbr) => push(&["-b:v", &br, "-maxrate", &br, "-bufsize", &buf]),
            ("qsv", RateControl::Vbr) => push(&["-b:v", &br, "-maxrate", &peak]),
            ("qsv", RateControl::Cqp) => push(&["-global_quality", &cq]),
            ("mf", RateControl::Cqp) => push(&["-rate_control", "quality", "-quality", "70"]),
            ("mf", RateControl::Vbr) => push(&["-rate_control", "u_vbr", "-b:v", &br]),
            (_, _) => push(&["-rate_control", "cbr", "-b:v", &br]),
        }
        let preset = match (family, self.speed) {
            ("cpu", Speed::Quality) => Some(if self.live { "faster" } else { "medium" }),
            ("cpu", Speed::Balanced) => Some("veryfast"),
            ("cpu", Speed::Performance) => Some("superfast"),
            ("nvenc", Speed::Quality) => Some("p6"),
            ("nvenc", Speed::Balanced) => Some("p4"),
            ("nvenc", Speed::Performance) => Some("p2"),
            ("qsv", Speed::Quality) => Some("slow"),
            ("qsv", Speed::Balanced) => Some("medium"),
            ("qsv", Speed::Performance) => Some("veryfast"),
            _ => None,
        };
        if let Some(p) = preset {
            push(&["-preset", p]);
        }
        if family == "amf" {
            push(&["-quality", match self.speed { Speed::Quality => "quality", Speed::Balanced => "balanced", Speed::Performance => "speed" }]);
        }
        if family == "cpu" && self.live && enc == "libx264" {
            push(&["-tune", "zerolatency", "-x264-params", "nal-hrd=cbr"]);
        }
        if enc.starts_with("h264") || enc == "libx264" {
            if family != "mf" {
                push(&["-profile:v", "high"]);
            }
        }
        let gop = (fps * self.keyint_sec).to_string();
        push(&["-g", &gop, "-keyint_min", &gop]);
        a
    }
}

pub enum Target {
    File(PathBuf),
    /// Wiederholungspuffer: Ordner und Anzahl der Teile im Ring.
    Replay(PathBuf, u32),
    /// Ein oder mehrere Stream-Ziele (mehrere = Multistream über den tee-Muxer).
    Stream(Vec<String>),
}

pub struct FfmpegSink {
    video_tx: Option<Sender<Vec<u8>>>,
    audio_tx: Option<Sender<Vec<u8>>>,
    child: Arc<Mutex<std::process::Child>>,
    /// Zweiter ffmpeg bei Stream-Verzögerung.
    second: Option<Arc<Mutex<std::process::Child>>>,
    status: StatusRef,
    w: u32,
    h: u32,
}

impl FfmpegSink {
    pub fn start(s: &Settings, target: Target, status: StatusRef, profile: Profile) -> Result<Self, String> {
        let ffmpeg = find_ffmpeg(s).ok_or_else(|| {
            "ffmpeg wurde nicht gefunden. Lege ffmpeg.exe neben mlgrt-Broadcast.exe oder trage den Pfad in den Einstellungen ein.".to_string()
        })?;
        let enc = ffmpeg_encoder(&ffmpeg, s.codec, profile.encoder)?;
        let port = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?.local_addr().map_err(|e| e.to_string())?.port();
        let fps = s.fps.to_string();
        let (ow, oh) = profile.size.unwrap_or_else(|| s.output_size());
        let size = format!("{ow}x{oh}");
        let sv = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
        let mut args = sv(&["-hide_banner", "-loglevel", "warning", "-stats", "-y"]);
        if profile.with_video {
            // Format ist bekannt: nicht erst sekundenlang analysieren (sonst Versatz und Verzögerung).
            args.extend(sv(&["-probesize", "32", "-analyzeduration", "0", "-thread_queue_size", "64", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &size, "-r", &fps, "-i", "pipe:0"]));
        }
        let ntracks = profile.audio_tracks.clamp(1, 6);
        if profile.with_audio {
            let ch = (2 * ntracks).to_string();
            args.extend(sv(&["-probesize", "32", "-analyzeduration", "0", "-thread_queue_size", "1024", "-f", "f32le", "-ar", "48000", "-ac", &ch, "-i"]));
            args.push(format!("tcp://127.0.0.1:{port}?listen=1"));
        }
        let audio_index = if profile.with_video { "1:a" } else { "0:a" };
        if profile.with_video {
            args.extend(sv(&["-map", "0:v", "-c:v", enc, "-pix_fmt", if enc.ends_with("qsv") { "nv12" } else { "yuv420p" }]));
            args.extend(profile.args(enc, s.fps));
        }
        if profile.with_audio {
            let ab = format!("{}k", profile.audio_kbps.clamp(64, 320));
            if ntracks > 1 {
                // Mehrere Stereo-Spuren kommen verschachtelt an: aufteilen, je eine Tonspur in der Datei.
                let src = format!("[{audio_index}]");
                let mut graph = format!("{src}asplit={ntracks}");
                for k in 0..ntracks {
                    graph.push_str(&format!("[s{k}]"));
                }
                for k in 0..ntracks {
                    graph.push_str(&format!(";[s{k}]pan=stereo|c0=c{}|c1=c{}[t{k}]", 2 * k, 2 * k + 1));
                }
                args.extend(sv(&["-filter_complex", &graph]));
                for k in 0..ntracks {
                    args.extend(sv(&["-map", &format!("[t{k}]")]));
                }
                args.extend(sv(&["-c:a", "aac", "-b:a", &ab, "-ar", "48000"]));
            } else {
                args.extend(sv(&["-map", audio_index, "-c:a", "aac", "-b:a", &ab, "-ar", "48000"]));
            }
        }
        let split = s.safety.split_minutes;
        let delay = if matches!(target, Target::Stream(_)) { s.out.stream_delay_sec.min(120) } else { 0 };
        // Ausgabe-Argumente (bei Verzögerung für den zweiten ffmpeg).
        let mut out_args: Vec<String> = vec![];
        let label = match &target {
            Target::File(p) => {
                let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                if ext == "mp4" || ext == "mov" {
                    // Fragmentiert schreiben: Datei bleibt auch bei Absturz oder Stromausfall lesbar.
                    args.extend(sv(&["-movflags", "+frag_keyframe+empty_moov+default_base_moof"]));
                }
                if split > 0 {
                    // In Teile aufteilen: „Name 001.mkv“, „Name 002.mkv“ …
                    let secs = (split * 60).to_string();
                    let fmt = match ext.as_str() {
                        "mp4" => "mp4",
                        "mov" => "mov",
                        "flv" => "flv",
                        _ => "matroska",
                    };
                    if profile.with_video {
                        args.extend(sv(&["-force_key_frames", &format!("expr:gte(t,n_forced*{secs})")]));
                    }
                    args.extend(sv(&["-f", "segment", "-segment_time", &secs, "-reset_timestamps", "1", "-segment_format", fmt]));
                    let stem = p.file_stem().map(|x| x.to_string_lossy().replace('%', "%%")).unwrap_or_default();
                    let dir = p.parent().map(|d| d.to_path_buf()).unwrap_or_default();
                    let pattern = dir.join(format!("{stem} %03d.{ext}"));
                    args.push(pattern.to_string_lossy().to_string());
                    format!("{} (Teile à {split} Min.)", p.display())
                } else {
                    args.push(p.to_string_lossy().to_string());
                    p.to_string_lossy().to_string()
                }
            }
            Target::Replay(dir, wrap) => {
                let seg = REPLAY_SEG.to_string();
                if profile.with_video {
                    args.extend(sv(&["-force_key_frames", &format!("expr:gte(t,n_forced*{seg})")]));
                }
                // Sofort schreiben: sonst hält ffmpeg Sekunden zurück und der Puffer ist leer.
                args.extend(sv(&["-max_interleave_delta", "0", "-f", "segment", "-segment_time", &seg, "-segment_wrap", &wrap.to_string(), "-segment_format", "mpegts", "-segment_format_options", "flush_packets=1"]));
                args.push(dir.join("replay%03d.ts").to_string_lossy().to_string());
                "Wiederholungspuffer".to_string()
            }
            Target::Stream(urls) => {
                if urls.len() == 1 {
                    let u = &urls[0];
                    out_args.extend(["-f".to_string(), muxer(u).to_string()]);
                    if protocol(u) == "srt" || protocol(u) == "udp" {
                        out_args.extend(["-mpegts_flags".to_string(), "+resend_headers".to_string()]);
                    }
                    out_args.push(u.clone());
                } else {
                    // Einmal kodieren, an alle Ziele senden. Fällt ein Ziel aus, laufen die anderen weiter.
                    let tee = urls.iter().map(|u| format!("[f={}:onfail=ignore]{}", muxer(u), u.replace('|', "%7C"))).collect::<Vec<_>>().join("|");
                    out_args.extend(["-flags".into(), "+global_header".into(), "-f".into(), "tee".into(), tee]);
                }
                let l = if urls.len() == 1 {
                    redact(&urls[0])
                } else {
                    format!("{} Ziele: {}", urls.len(), urls.iter().map(|u| redact(u)).collect::<Vec<_>>().join(", "))
                };
                if delay > 0 {
                    // Erst kodieren, dann verzögert unverändert weitergeben.
                    args.extend(sv(&["-f", "mpegts", "pipe:1"]));
                    format!("{l} · {delay} s verzögert")
                } else {
                    args.extend(out_args.clone());
                    l
                }
            }
        };

        if std::env::var("MLGRT_DEBUG").is_ok() {
            eprintln!("[mlgrt] ffmpeg {}", args.join(" "));
        }
        let mut cmd = Command::new(&ffmpeg);
        cmd.args(&args).stdin(Stdio::piped()).stdout(if delay > 0 { Stdio::piped() } else { Stdio::null() }).stderr(Stdio::piped());
        no_window(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| format!("ffmpeg lässt sich nicht starten: {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        {
            let mut st = status.lock();
            *st = SinkStatus { running: true, started: Some(Instant::now()), target: format!("{label} ({enc})"), ..Default::default() };
        }

        // Verzögerung: zweiter ffmpeg sendet die kodierten Daten nach `delay` Sekunden.
        let mut second: Option<Arc<Mutex<std::process::Child>>> = None;
        if delay > 0 {
            let mut c2 = Command::new(&ffmpeg);
            c2.args(sv(&["-hide_banner", "-loglevel", "warning", "-fflags", "+genpts", "-probesize", "2M", "-analyzeduration", "1500000", "-f", "mpegts", "-i", "pipe:0", "-map", "0", "-c", "copy"]))
                .args(&out_args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            no_window(&mut c2);
            let mut ch2 = c2.spawn().map_err(|e| format!("ffmpeg (Verzögerung) lässt sich nicht starten: {e}"))?;
            let mut in2 = ch2.stdin.take().unwrap();
            let mut err2 = ch2.stderr.take().unwrap();
            let mut out1 = child.stdout.take().unwrap();
            let queue: Arc<Mutex<std::collections::VecDeque<(Instant, Vec<u8>)>>> = Arc::new(Mutex::new(Default::default()));
            let q = queue.clone();
            let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let d2 = done.clone();
            std::thread::spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                while let Ok(n) = out1.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    q.lock().push_back((Instant::now(), buf[..n].to_vec()));
                }
                d2.store(true, std::sync::atomic::Ordering::Relaxed);
            });
            let st = status.clone();
            let wait = Duration::from_secs(delay as u64);
            std::thread::spawn(move || loop {
                let next = {
                    let mut q = queue.lock();
                    match q.front() {
                        Some((t, _)) if t.elapsed() >= wait => q.pop_front().map(|x| x.1),
                        _ => None,
                    }
                };
                match next {
                    Some(chunk) => {
                        if in2.write_all(&chunk).is_err() {
                            st.lock().running = false;
                            break;
                        }
                    }
                    None => {
                        if done.load(std::sync::atomic::Ordering::Relaxed) && queue.lock().is_empty() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
            });
            let st = status.clone();
            std::thread::spawn(move || {
                let mut all = String::new();
                let _ = err2.read_to_string(&mut all);
                let last = all.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").to_string();
                let mut s = st.lock();
                if s.running {
                    s.error = Some(if last.is_empty() { "Verbindung zum Stream-Ziel beendet".into() } else { last });
                }
                s.running = false;
            });
            second = Some(Arc::new(Mutex::new(ch2)));
        }

        let (video_tx, video_rx): (Sender<Vec<u8>>, Receiver<Vec<u8>>) = bounded(3);
        let (audio_tx, audio_rx): (Sender<Vec<u8>>, Receiver<Vec<u8>>) = bounded(400);

        let st = status.clone();
        if profile.with_video {
            std::thread::spawn(move || {
                for frame in video_rx {
                    if stdin.write_all(&frame).is_err() {
                        st.lock().running = false;
                        break;
                    }
                }
            });
        } else {
            drop(stdin);
        }
        let st = status.clone();
        if profile.with_audio {
            std::thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(15);
                let mut sock = loop {
                    match std::net::TcpStream::connect(("127.0.0.1", port)) {
                        Ok(s) => break s,
                        Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                        Err(e) => {
                            let mut s = st.lock();
                            s.error = Some(format!("Audio-Verbindung zu ffmpeg fehlgeschlagen: {e}"));
                            s.running = false;
                            return;
                        }
                    }
                };
                let _ = sock.set_nodelay(true);
                // Was vor dem Verbindungsaufbau aufgelaufen ist, verwerfen (sonst Versatz).
                while audio_rx.try_recv().is_ok() {}
                for block in audio_rx {
                    if sock.write_all(&block).is_err() {
                        break;
                    }
                }
            });
        }
        let st = status.clone();
        let dbg = std::env::var("MLGRT_DEBUG").is_ok();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut line = String::new();
            let mut last_err = String::new();
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                for &b in &buf[..n] {
                    if b == b'\r' || b == b'\n' {
                        if dbg && !line.trim().is_empty() {
                            eprintln!("[ffmpeg] {line}");
                        }
                        if let Some(i) = line.find("bitrate=") {
                            let v: String = line[i + 8..].trim_start().chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                            if let Ok(k) = v.parse::<f32>() {
                                st.lock().kbps = k;
                            }
                        } else if !line.trim().is_empty() {
                            last_err = line.trim().to_string();
                        }
                        line.clear();
                    } else {
                        line.push(b as char);
                    }
                }
            }
            let mut s = st.lock();
            if s.running && !last_err.is_empty() {
                s.error = Some(last_err);
            }
            s.running = false;
        });

        Ok(Self {
            video_tx: if profile.with_video { Some(video_tx) } else { None },
            audio_tx: if profile.with_audio { Some(audio_tx) } else { None },
            child: Arc::new(Mutex::new(child)),
            second,
            status,
            w: ow,
            h: oh,
        })
    }
}

impl Sink for FfmpegSink {
    fn video(&mut self, rgba: &[u8], w: u32, h: u32, _ts: Duration) {
        if w != self.w || h != self.h {
            return; // Auflösung während der Ausgabe geändert: Bild auslassen
        }
        if let Some(tx) = &self.video_tx {
            if let Err(TrySendError::Full(_)) = tx.try_send(rgba.to_vec()) {
                self.status.lock().dropped += 1;
            }
        }
    }
    fn audio(&mut self, pcm: &[f32]) {
        if let Some(tx) = &self.audio_tx {
            let mut bytes = Vec::with_capacity(pcm.len() * 4);
            for s in pcm {
                bytes.extend_from_slice(&s.to_le_bytes());
            }
            let _ = tx.try_send(bytes);
        }
    }
    fn stop(mut self: Box<Self>) {
        // Eingänge schließen, dann beendet ffmpeg die Datei sauber.
        self.video_tx.take();
        self.audio_tx.take();
        let child = self.child.clone();
        let second = self.second.clone();
        let status = self.status.clone();
        std::thread::spawn(move || {
            if let Some(c2) = &second {
                // Bei verzögertem Stream nicht auf den Rest warten: sofort beenden.
                let _ = child.lock().kill();
                let _ = c2.lock().kill();
            }
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                if let Ok(Some(_)) = child.lock().try_wait() {
                    break;
                }
                if Instant::now() > deadline {
                    let _ = child.lock().kill();
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            status.lock().running = false;
        });
    }
    fn status(&self) -> StatusRef {
        self.status.clone()
    }
}

// ---------------------------------------------------------------- Windows-Hardware-Encoder

#[cfg(windows)]
mod win_rec {
    use super::*;
    use windows_capture::encoder::{
        AudioSettingsBuilder, ContainerSettingsBuilder, ContainerSettingsSubType, VideoEncoder, VideoSettingsBuilder,
        VideoSettingsSubType,
    };

    enum Msg {
        Video(Vec<u8>, i64),
        Audio(Vec<u8>),
    }

    pub struct WinRecorder {
        tx: Option<Sender<Msg>>,
        status: StatusRef,
        scratch: Vec<u8>,
        w: u32,
        h: u32,
    }

    impl WinRecorder {
        pub fn start(s: &Settings, path: PathBuf, status: StatusRef) -> Result<Self, String> {
            let (tx, rx) = bounded::<Msg>(300);
            let (ready_tx, ready_rx) = bounded::<Result<(), String>>(1);
            let ((w, h), fps, br) = (s.output_size(), s.fps, s.out.rec_bitrate_kbps);
            let sub = match s.codec {
                Codec::H264 => VideoSettingsSubType::H264,
                Codec::Hevc => VideoSettingsSubType::HEVC,
            };
            let st = status.clone();
            let label = path.to_string_lossy().to_string();
            std::thread::spawn(move || {
                let enc = VideoEncoder::new(
                    VideoSettingsBuilder::new(w, h).sub_type(sub).bitrate(br * 1000).frame_rate(fps),
                    AudioSettingsBuilder::new(),
                    ContainerSettingsBuilder::new().sub_type(ContainerSettingsSubType::MPEG4),
                    &path,
                );
                let mut enc = match enc {
                    Ok(e) => {
                        let _ = ready_tx.send(Ok(()));
                        e
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("Encoder lässt sich nicht starten: {e}")));
                        return;
                    }
                };
                for msg in rx {
                    let r = match msg {
                        Msg::Video(buf, ts) => enc.send_frame_buffer(&buf, ts),
                        Msg::Audio(buf) => enc.send_audio_buffer(&buf, 0),
                    };
                    if let Err(e) = r {
                        let mut s = st.lock();
                        s.error = Some(format!("Encoder-Fehler: {e}"));
                        s.running = false;
                        return;
                    }
                }
                if let Err(e) = enc.finish() {
                    st.lock().error = Some(format!("Datei konnte nicht abgeschlossen werden: {e}"));
                }
                st.lock().running = false;
            });
            match ready_rx.recv_timeout(Duration::from_secs(10)) {
                Ok(Ok(())) => {}
                Ok(Err(e)) => return Err(e),
                Err(_) => return Err("Encoder antwortet nicht".into()),
            }
            *status.lock() = SinkStatus {
                running: true,
                started: Some(Instant::now()),
                target: format!("{label} (Windows-Hardware)"),
                kbps: br as f32,
                ..Default::default()
            };
            Ok(Self { tx: Some(tx), status, scratch: Vec::new(), w, h })
        }
    }

    impl Sink for WinRecorder {
        fn video(&mut self, rgba: &[u8], w: u32, h: u32, ts: Duration) {
            if w != self.w || h != self.h {
                return;
            }
            // Media Foundation erwartet BGRA, Zeilen von unten nach oben.
            let row = (w * 4) as usize;
            self.scratch.resize(rgba.len(), 0);
            for y in 0..h as usize {
                let src = &rgba[y * row..(y + 1) * row];
                let dst = &mut self.scratch[(h as usize - 1 - y) * row..(h as usize - y) * row];
                for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = 255;
                }
            }
            if let Some(tx) = &self.tx {
                let ticks = (ts.as_nanos() / 100) as i64;
                if tx.len() > 8 {
                    self.status.lock().dropped += 1;
                    return;
                }
                let _ = tx.try_send(Msg::Video(self.scratch.clone(), ticks));
            }
        }
        fn audio(&mut self, pcm: &[f32]) {
            if let Some(tx) = &self.tx {
                let mut bytes = Vec::with_capacity(pcm.len() * 2);
                for s in pcm {
                    bytes.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
                }
                let _ = tx.try_send(Msg::Audio(bytes));
            }
        }
        fn stop(mut self: Box<Self>) {
            self.tx.take();
        }
        fn status(&self) -> StatusRef {
            self.status.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stream_targets_and_muxers() {
        let mut s = Settings::default();
        s.stream_server = "rtmp://live.twitch.tv/app/".into();
        s.stream_key = "geheim".into();
        s.extra_streams = "srt://example.org:9000\n# Kommentar\nrtmps://a.example/live/x".into();
        let t = stream_targets(&s);
        assert_eq!(t, vec!["rtmp://live.twitch.tv/app/geheim", "srt://example.org:9000", "rtmps://a.example/live/x"]);
        assert_eq!(muxer(&t[0]), "flv");
        assert_eq!(muxer(&t[1]), "mpegts");
        assert!(!redact(&t[0]).contains("geheim"));
        s.stream_server = "srt://ingest.example:1935".into();
        assert_eq!(stream_targets(&s)[0], "srt://ingest.example:1935?streamid=geheim");
    }

    #[test]
    fn file_names_are_safe() {
        assert!(!file_name("Aufnahme %SZENE", "Spiel: Teil 1/2").contains(':'));
        assert!(file_name("Aufnahme %SZENE", "Pause").starts_with("Aufnahme Pause"));
        // Ungültiges Muster fällt auf den Standard zurück, statt abzustürzen.
        assert!(file_name("%Q%", "x").starts_with("mlgrt-Broadcast"));
        assert!(!file_name("", "x").is_empty());
    }

    #[test]
    fn profile_args_per_encoder() {
        let s = Settings::default();
        let p = Profile::recording(&s);
        let a = p.args("libx264", 30).join(" ");
        assert!(a.contains("-g 60"));
        let mut p = Profile::stream(&s);
        p.rate = RateControl::Cbr;
        assert!(p.args("h264_nvenc", 60).join(" ").contains("-rc cbr"));
        p.rate = RateControl::Cqp;
        assert!(p.args("libx264", 30).join(" ").contains("-crf"));
    }

    #[test]
    fn timestamp_is_filename_safe() {
        let t = timestamp();
        assert_eq!(t.len(), 19);
        assert!(!t.contains(':') && !t.contains('/'));
    }
}

#[cfg(test)]
mod ffmpeg_tests {
    use super::*;

    /// Schickt 3 Sekunden Testbild und Ton durch ffmpeg. Läuft nur, wenn ffmpeg vorhanden ist.
    fn feed(sink: &mut dyn Sink, s: &Settings) {
        feed_for(sink, s, 3);
    }

    fn feed_for(sink: &mut dyn Sink, s: &Settings, secs: u32) {
        let frame = vec![128u8; (s.width * s.height * 4) as usize];
        let audio: Vec<f32> = (0..960).map(|i| ((i as f32) * 0.05).sin() * 0.3).collect();
        let t0 = Instant::now();
        for i in 0..(s.fps * secs) {
            sink.video(&frame, s.width, s.height, t0.elapsed());
            for _ in 0..(100 / s.fps).max(1) {
                sink.audio(&audio);
            }
            let next = Duration::from_secs_f64((i + 1) as f64 / s.fps as f64);
            if let Some(d) = next.checked_sub(t0.elapsed()) {
                std::thread::sleep(d);
            }
        }
    }

    fn settings() -> Option<Settings> {
        let mut s = Settings::default();
        s.width = 640;
        s.height = 360;
        s.fps = 30;
        s.bitrate_kbps = 1500;
        s.safety.split_minutes = 0;
        find_ffmpeg(&s)?;
        Some(s)
    }

    #[test]
    fn records_file_with_video_and_audio() {
        let Some(s) = settings() else { return };
        let path = std::env::temp_dir().join(format!("klarsicht-test-{}.mkv", std::process::id()));
        let status: StatusRef = Arc::new(Mutex::new(SinkStatus::default()));
        let mut sink = FfmpegSink::start(&s, Target::File(path.clone()), status.clone(), Profile::recording(&s)).unwrap();
        feed(&mut sink, &s);
        Box::new(sink).stop();
        let t = Instant::now();
        while status.lock().running && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let out = Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0"])
            .arg(&path)
            .output()
            .unwrap();
        let streams = String::from_utf8_lossy(&out.stdout).to_string();
        let _ = std::fs::remove_file(&path);
        assert!(streams.contains("video") && streams.contains("audio"), "Streams: {streams:?}, Fehler: {:?}", status.lock().error);
    }

    #[test]
    fn multitrack_recording_has_three_audio_streams() {
        let Some(mut s) = settings() else { return };
        s.out.rec_tracks = 0b0000_0111;
        let path = std::env::temp_dir().join(format!("mlgrt-multi-{}.mkv", std::process::id()));
        let status: StatusRef = Arc::new(Mutex::new(SinkStatus::default()));
        let mut out = Outputs::default();
        out.rec = Some(Box::new(FfmpegSink::start(&s, Target::File(path.clone()), status.clone(), Profile::recording(&s)).unwrap()));
        let frame = vec![90u8; (s.width * s.height * 4) as usize];
        let master = vec![0.1f32; 960];
        let tracks: Vec<Vec<f32>> = (0..6).map(|k| vec![0.05 * k as f32; 960]).collect();
        let sel = rec_track_list(&s);
        let t0 = Instant::now();
        for i in 0..(s.fps * 2) {
            out.push_video(&frame, s.width, s.height, t0.elapsed());
            for _ in 0..(100 / s.fps).max(1) {
                out.push_audio_tracks(&master, &tracks, &sel);
            }
            if let Some(d) = Duration::from_secs_f64((i + 1) as f64 / s.fps as f64).checked_sub(t0.elapsed()) {
                std::thread::sleep(d);
            }
        }
        stop_recording(&mut out);
        let t = Instant::now();
        while status.lock().running && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let o = Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0"]).arg(&path).output().unwrap();
        let streams = String::from_utf8_lossy(&o.stdout).to_string();
        let _ = std::fs::remove_file(&path);
        assert_eq!(streams.matches("audio").count(), 3, "Streams: {streams:?}, Fehler: {:?}", status.lock().error);
    }

    #[test]
    fn replay_buffer_saves_recent_seconds() {
        let Some(mut s) = settings() else { return };
        let dir = std::env::temp_dir().join(format!("mlgrt-replay-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        s.record_dir = dir.to_string_lossy().to_string();
        s.out.replay_s = 5;
        let mut out = Outputs::default();
        start_replay(&mut out, &s).unwrap();
        let frame = vec![60u8; (s.width * s.height * 4) as usize];
        let audio = vec![0.05f32; 960];
        let t0 = Instant::now();
        for i in 0..(s.fps * 5) {
            out.push_video(&frame, s.width, s.height, t0.elapsed());
            for _ in 0..(100 / s.fps).max(1) {
                out.push_audio(&audio);
            }
            if let Some(d) = Duration::from_secs_f64((i + 1) as f64 / s.fps as f64).checked_sub(t0.elapsed()) {
                std::thread::sleep(d);
            }
        }
        let msg = save_replay(&mut out, &s).unwrap();
        assert!(msg.contains("Wiederholung"));
        // Speichern läuft im Hintergrund.
        let t = Instant::now();
        let mp4 = loop {
            let f = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "mp4"));
            if let Some(f) = f.filter(|f| std::fs::metadata(f).map(|m| m.len() > 1000).unwrap_or(false)) {
                std::thread::sleep(Duration::from_millis(500));
                break f;
            }
            assert!(t.elapsed() < Duration::from_secs(15), "keine Wiederholung gespeichert");
            std::thread::sleep(Duration::from_millis(200));
        };
        stop_replay(&mut out);
        let o = Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(&mp4).output().unwrap();
        let dur: f64 = String::from_utf8_lossy(&o.stdout).trim().parse().unwrap_or(0.0);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(dur >= 2.0 && dur <= 8.0, "Dauer {dur}");
    }

    #[test]
    fn remux_mkv_to_mp4() {
        let Some(s) = settings() else { return };
        let path = std::env::temp_dir().join(format!("mlgrt-remux-{}.mkv", std::process::id()));
        let status: StatusRef = Arc::new(Mutex::new(SinkStatus::default()));
        let mut sink = FfmpegSink::start(&s, Target::File(path.clone()), status.clone(), Profile::recording(&s)).unwrap();
        feed_for(&mut sink, &s, 1);
        Box::new(sink).stop();
        let t = Instant::now();
        while status.lock().running && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let out = remux(&find_ffmpeg(&s).unwrap(), &path).unwrap();
        assert!(out.exists() && out.extension().unwrap() == "mp4");
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn split_recording_writes_numbered_parts() {
        let Some(mut s) = settings() else { return };
        s.safety.split_minutes = 1;
        let dir = std::env::temp_dir().join(format!("mlgrt-split-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let status: StatusRef = Arc::new(Mutex::new(SinkStatus::default()));
        let mut sink = FfmpegSink::start(&s, Target::File(dir.join("Teil.mkv")), status.clone(), Profile::recording(&s)).unwrap();
        feed(&mut sink, &s);
        Box::new(sink).stop();
        let t = Instant::now();
        while status.lock().running && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let first = dir.join("Teil 000.mkv");
        assert!(first.exists(), "erster Teil fehlt: {:?}", std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delayed_stream_arrives_later() {
        let Some(mut s) = settings() else { return };
        s.out.stream_delay_sec = 2;
        let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        let url = format!("udp://{}", sock.local_addr().unwrap());
        let status: StatusRef = Arc::new(Mutex::new(SinkStatus::default()));
        let mut sink = FfmpegSink::start(&s, Target::Stream(vec![url]), status.clone(), Profile::stream(&s)).unwrap();
        let start = Instant::now();
        let h = std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(9) {
                if sock.recv(&mut buf).is_ok() {
                    return Some(t.elapsed());
                }
            }
            None
        });
        feed_for(&mut sink, &s, 7);
        let first = h.join().unwrap();
        Box::new(sink).stop();
        let first = first.expect("nichts angekommen");
        assert!(first >= Duration::from_millis(1800), "zu früh angekommen: {first:?}");
        let _ = start;
    }

    #[test]
    fn multistream_to_two_targets() {
        let Some(s) = settings() else { return };
        let a = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let b = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        a.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        b.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        let urls = vec![format!("udp://{}", a.local_addr().unwrap()), format!("udp://{}", b.local_addr().unwrap())];
        let status: StatusRef = Arc::new(Mutex::new(SinkStatus::default()));
        let mut sink = FfmpegSink::start(&s, Target::Stream(urls), status.clone(), Profile::stream(&s)).unwrap();
        let h = std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            (a.recv(&mut buf).is_ok(), b.recv(&mut buf).is_ok())
        });
        feed(&mut sink, &s);
        let (ga, gb) = h.join().unwrap();
        Box::new(sink).stop();
        assert!(ga && gb, "Ziele erhielten Daten: {ga} {gb}, Fehler: {:?}", status.lock().error);
    }
}
