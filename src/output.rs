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
}

impl Outputs {
    pub fn active(&self) -> bool {
        self.rec.is_some() || self.stream.is_some()
    }

    pub fn push_video(&mut self, rgba: &[u8], w: u32, h: u32, ts: Duration) {
        if let Some(s) = self.rec.as_mut() {
            s.video(rgba, w, h, ts);
        }
        if let Some(s) = self.stream.as_mut() {
            s.video(rgba, w, h, ts);
        }
    }
    pub fn push_audio(&mut self, pcm: &[f32]) {
        if let Some(s) = self.rec.as_mut() {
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
    }
}

/// Dateiname aus dem Muster der Einstellungen, z. B. „Klarsicht %Y-%m-%d %H-%M-%S“.
/// `%SZENE` wird durch den Namen der laufenden Szene ersetzt.
pub fn file_name(pattern: &str, scene: &str) -> String {
    use chrono::format::{Item, StrftimeItems};
    let clean = |t: &str| t.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect::<String>();
    let pat = pattern.replace("%SZENE", &clean(scene).replace('%', ""));
    let ok = !pat.trim().is_empty() && StrftimeItems::new(&pat).all(|i| !matches!(i, Item::Error));
    let pat = if ok { pat } else { "Klarsicht %Y-%m-%d %H-%M-%S".to_string() };
    let name = clean(&chrono::Local::now().format(&pat).to_string());
    let name = name.trim().trim_end_matches('.').to_string();
    if name.is_empty() { "Klarsicht".into() } else { name }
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
    let sink: Box<dyn Sink> = match s.out.rec_encoder {
        #[cfg(windows)]
        Encoder::MediaFoundation => Box::new(win_rec::WinRecorder::start(s, unique("mp4"), status.clone())?),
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
    let sink = FfmpegSink::start(s, Target::Stream(targets), status.clone(), Profile::stream(s))?;
    out.stream_status = status;
    out.stream = Some(Box::new(sink));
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

fn no_window(c: &mut Command) {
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
    /// Ein oder mehrere Stream-Ziele (mehrere = Multistream über den tee-Muxer).
    Stream(Vec<String>),
}

pub struct FfmpegSink {
    video_tx: Option<Sender<Vec<u8>>>,
    audio_tx: Option<Sender<Vec<u8>>>,
    child: Arc<Mutex<std::process::Child>>,
    status: StatusRef,
    w: u32,
    h: u32,
}

impl FfmpegSink {
    pub fn start(s: &Settings, target: Target, status: StatusRef, profile: Profile) -> Result<Self, String> {
        let ffmpeg = find_ffmpeg(s).ok_or_else(|| {
            "ffmpeg wurde nicht gefunden. Lege ffmpeg.exe neben Klarsicht.exe oder trage den Pfad in den Einstellungen ein."
                .to_string()
        })?;
        let enc = ffmpeg_encoder(&ffmpeg, s.codec, profile.encoder)?;
        let port = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?.local_addr().map_err(|e| e.to_string())?.port();
        let fps = s.fps.to_string();
        let (ow, oh) = s.output_size();
        let size = format!("{ow}x{oh}");
        let mut args: Vec<String> = [
            "-hide_banner", "-loglevel", "warning", "-stats", "-y",
            "-thread_queue_size", "64", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &size, "-r", &fps, "-i", "pipe:0",
            "-thread_queue_size", "1024", "-f", "f32le", "-ar", "48000", "-ac", "2",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        args.push("-i".into());
        args.push(format!("tcp://127.0.0.1:{port}?listen=1"));
        args.extend(["-map", "0:v", "-map", "1:a", "-c:v", enc, "-pix_fmt", if enc.ends_with("qsv") { "nv12" } else { "yuv420p" }].iter().map(|s| s.to_string()));
        args.extend(profile.args(enc, s.fps));
        let ab = format!("{}k", profile.audio_kbps.clamp(64, 320));
        args.extend(["-c:a", "aac", "-b:a", &ab, "-ar", "48000"].iter().map(|s| s.to_string()));
        let label = match &target {
            Target::File(p) => {
                let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                if ext == "mp4" || ext == "mov" {
                    // Fragmentiert schreiben: Datei bleibt auch bei Absturz oder Stromausfall lesbar.
                    args.extend(["-movflags", "+frag_keyframe+empty_moov+default_base_moof"].iter().map(|s| s.to_string()));
                }
                args.push(p.to_string_lossy().to_string());
                p.to_string_lossy().to_string()
            }
            Target::Stream(urls) => {
                if urls.len() == 1 {
                    let u = &urls[0];
                    args.extend(["-f".to_string(), muxer(u).to_string()]);
                    if protocol(u) == "srt" || protocol(u) == "udp" {
                        args.extend(["-mpegts_flags".to_string(), "+resend_headers".to_string()]);
                    }
                    args.push(u.clone());
                } else {
                    // Einmal kodieren, an alle Ziele senden. Fällt ein Ziel aus, laufen die anderen weiter.
                    let tee = urls
                        .iter()
                        .map(|u| format!("[f={}:onfail=ignore]{}", muxer(u), u.replace('|', "%7C")))
                        .collect::<Vec<_>>()
                        .join("|");
                    args.extend(["-flags".into(), "+global_header".into(), "-f".into(), "tee".into(), tee]);
                }
                if urls.len() == 1 {
                    redact(&urls[0])
                } else {
                    format!("{} Ziele: {}", urls.len(), urls.iter().map(|u| redact(u)).collect::<Vec<_>>().join(", "))
                }
            }
        };

        let mut cmd = Command::new(&ffmpeg);
        cmd.args(&args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
        no_window(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| format!("ffmpeg lässt sich nicht starten: {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        {
            let mut st = status.lock();
            *st = SinkStatus { running: true, started: Some(Instant::now()), target: format!("{label} ({enc})"), ..Default::default() };
        }

        let (video_tx, video_rx): (Sender<Vec<u8>>, Receiver<Vec<u8>>) = bounded(3);
        let (audio_tx, audio_rx): (Sender<Vec<u8>>, Receiver<Vec<u8>>) = bounded(400);

        let st = status.clone();
        std::thread::spawn(move || {
            for frame in video_rx {
                if stdin.write_all(&frame).is_err() {
                    st.lock().running = false;
                    break;
                }
            }
        });
        let st = status.clone();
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
        let st = status.clone();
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
            video_tx: Some(video_tx),
            audio_tx: Some(audio_tx),
            child: Arc::new(Mutex::new(child)),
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
        let status = self.status.clone();
        std::thread::spawn(move || {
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
        assert!(file_name("%Q%", "x").starts_with("Klarsicht"));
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
        let frame = vec![128u8; (s.width * s.height * 4) as usize];
        let audio: Vec<f32> = (0..960).map(|i| ((i as f32) * 0.05).sin() * 0.3).collect();
        let t0 = Instant::now();
        for i in 0..(s.fps * 3) {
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
