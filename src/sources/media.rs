//! Medienquelle wie in OBS: Video- und Audiodateien, Netzwerk-Streams und Wiedergabelisten.
//!
//! ffmpeg dekodiert im Hintergrund: Bild als RGBA über stdout, Ton als f32 (48 kHz, Stereo) über
//! eine lokale TCP-Verbindung. Das Bild läuft nach der Uhr, der Ton wird vom Audio-Mixer in
//! Echtzeit abgeholt. Weil ffmpeg beides abwechselnd schreibt, bleiben Bild und Ton zusammen.

use crate::model::MediaCfg;
use crate::shared::SourceSlot;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

/// Dateiendungen, die als Medien in Wiedergabelisten und Ordnern erkannt werden.
pub const MEDIA_EXT: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "flv", "ts", "mts", "m2ts", "mpg", "mpeg", "wmv", "gif", "mp3", "aac", "m4a", "ogg",
    "opus", "wav", "flac", "wma",
];

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Toggle,
    Play,
    Pause,
    Stop,
    Restart,
    Next,
    Prev,
    /// Springen zu Sekunde.
    Seek(f64),
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub playing: bool,
    pub ended: bool,
    pub stopped: bool,
    pub pos: f64,
    pub dur: f64,
    pub index: usize,
    pub count: usize,
    pub title: String,
    pub has_audio: bool,
    pub has_video: bool,
}

#[derive(Default)]
pub struct Ctl {
    cmds: Mutex<VecDeque<Cmd>>,
    pub state: Mutex<State>,
}

impl Ctl {
    pub fn pop_cmd(&self) -> Option<Cmd> {
        self.cmds.lock().pop_front()
    }
    pub fn cmds_clear(&self) {
        self.cmds.lock().clear();
    }
}

#[cfg(target_os = "ios")]
#[path = "../ios_media.rs"]
mod ios_media;

static CTLS: LazyLock<Mutex<HashMap<u64, Arc<Ctl>>>> = LazyLock::new(Default::default);
static AUDIO: LazyLock<Mutex<HashMap<u64, Arc<AudioBuf>>>> = LazyLock::new(Default::default);
static ACTIVE: LazyLock<RwLock<HashSet<u64>>> = LazyLock::new(Default::default);
static SHOWN: LazyLock<RwLock<HashSet<u64>>> = LazyLock::new(Default::default);
static FFMPEG: RwLock<Option<PathBuf>> = RwLock::new(None);
static FPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(30);

/// Ton einer Medienquelle, den der Audio-Mixer abholt.
#[derive(Default)]
pub struct AudioBuf {
    pub data: Mutex<VecDeque<f32>>,
    /// Ton wird gerade geliefert (spielt und ist live).
    pub open: AtomicBool,
}

pub fn ffmpeg_path() -> Option<PathBuf> {
    FFMPEG.read().clone()
}

/// Dauer einer Datei in Sekunden (für den Stinger-Übergang), `None` bei Fehler.
pub fn duration_of(path: &str) -> Option<f64> {
    let ff = ffmpeg_path()?;
    probe(&ff, path, &[]).ok().map(|p| p.dur).filter(|d| *d > 0.0)
}

pub fn set_ffmpeg(p: Option<PathBuf>) {
    *FFMPEG.write() = p;
}
pub fn set_fps(fps: u32) {
    FPS.store(fps.clamp(10, 120), Ordering::Relaxed);
}

/// Vom Compositor einmal pro Bild: welche Quellen sind live (Programm) und welche irgendwo zu sehen.
pub fn set_visibility(active: HashSet<u64>, shown: HashSet<u64>) {
    if *ACTIVE.read() != active {
        *ACTIVE.write() = active;
    }
    if *SHOWN.read() != shown {
        *SHOWN.write() = shown;
    }
}
pub fn is_active(uid: u64) -> bool {
    ACTIVE.read().contains(&uid)
}
pub fn is_shown(uid: u64) -> bool {
    SHOWN.read().contains(&uid) || ACTIVE.read().contains(&uid)
}

pub fn ctl(uid: u64) -> Arc<Ctl> {
    CTLS.lock().entry(uid).or_default().clone()
}
pub fn send(uid: u64, cmd: Cmd) {
    ctl(uid).cmds.lock().push_back(cmd);
}
pub fn state(uid: u64) -> Option<State> {
    CTLS.lock().get(&uid).map(|c| c.state.lock().clone())
}
pub fn audio(uid: u64) -> Arc<AudioBuf> {
    AUDIO.lock().entry(uid).or_default().clone()
}

/// Holt einen Block Ton (Stereo, interleaved) für den Mixer. Ohne Ton: Stille.
pub fn pull_audio(uid: u64, dst: &mut [f32]) {
    let buf = audio(uid);
    if !buf.open.load(Ordering::Relaxed) {
        dst.fill(0.0);
        return;
    }
    let mut q = buf.data.lock();
    // Erst ab etwas Vorlauf abspielen, damit es nicht knackt.
    if q.len() < dst.len() {
        dst.fill(0.0);
        return;
    }
    for d in dst.iter_mut() {
        *d = q.pop_front().unwrap_or(0.0);
    }
}

pub fn is_url(s: &str) -> bool {
    s.contains("://")
}

/// Ordner in der Liste durch ihre Mediendateien ersetzen (alphabetisch).
pub fn expand(files: &[String], exts: &[&str]) -> Vec<String> {
    let mut out = vec![];
    for f in files {
        let p = std::path::Path::new(f);
        if !is_url(f) && p.is_dir() {
            let mut v: Vec<String> = std::fs::read_dir(p)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| e.path())
                        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| exts.contains(&e.to_lowercase().as_str())))
                        .map(|p| p.to_string_lossy().to_string())
                        .collect()
                })
                .unwrap_or_default();
            v.sort_by_key(|s| s.to_lowercase());
            out.extend(v);
        } else if !f.trim().is_empty() {
            out.push(f.clone());
        }
    }
    out
}

/// Einfache Zufallsfolge für „Zufällige Wiedergabe“.
pub fn shuffle<T>(v: &mut [T]) {
    let mut x = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(1) as u64) | 1;
    for i in (1..v.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

#[derive(Debug, Default, Clone)]
pub struct Probe {
    pub dur: f64,
    pub video: Option<(u32, u32)>,
    pub alpha: bool,
    pub audio: bool,
}

fn parse_dur(line: &str) -> Option<f64> {
    let i = line.find("Duration: ")?;
    let t = line[i + 10..].split(',').next()?.trim();
    let mut parts = t.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + s)
}

/// Sucht „1920x1080“ in einer ffmpeg-Zeile.
pub fn parse_size(line: &str) -> Option<(u32, u32)> {
    for tok in line.split([' ', ',', '[']) {
        if let Some((a, b)) = tok.split_once('x') {
            if let (Ok(w), Ok(h)) = (a.parse::<u32>(), b.parse::<u32>()) {
                if w >= 2 && h >= 2 && w <= 16384 && h <= 16384 {
                    return Some((w, h));
                }
            }
        }
    }
    None
}

/// Liest aus der ffmpeg-Ausgabe, was in der Datei steckt.
pub fn parse_probe(text: &str) -> Probe {
    let mut p = Probe::default();
    for line in text.lines() {
        if let Some(d) = parse_dur(line) {
            p.dur = d;
        }
        let l = line.trim();
        if !l.starts_with("Stream #") {
            continue;
        }
        if l.contains("Video:") && !l.contains("attached pic") && p.video.is_none() {
            p.video = parse_size(l);
            p.alpha = ["yuva", "rgba", "argb", "bgra", "abgr", "pal8", "ya8"].iter().any(|a| l.contains(a));
        } else if l.contains("Audio:") {
            p.audio = true;
        }
    }
    p
}

fn probe(ffmpeg: &PathBuf, input: &str, extra: &[String]) -> Result<Probe, String> {
    let mut c = Command::new(ffmpeg);
    c.args(["-hide_banner", "-nostdin"]).args(extra).args(["-i", input]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    crate::output::no_window(&mut c);
    let mut child = c.spawn().map_err(|e| format!("ffmpeg lässt sich nicht starten: {e}"))?;
    let mut err = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        let _ = tx.send(s);
    });
    let text = match rx.recv_timeout(Duration::from_secs(if is_url(input) { 12 } else { 6 })) {
        Ok(t) => t,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Keine Antwort von der Adresse (Zeitüberschreitung)".into());
        }
    };
    let _ = child.wait();
    let p = parse_probe(&text);
    if p.video.is_none() && !p.audio {
        let last = text.lines().rev().find(|l| !l.trim().is_empty() && !l.contains("At least one output")).unwrap_or("").trim().to_string();
        return Err(if last.is_empty() { "Kein Bild und kein Ton gefunden".into() } else { last });
    }
    Ok(p)
}

/// atempo nimmt nur 0,5–2,0: kleinere Werte als Kette.
pub fn atempo_chain(speed: f64) -> String {
    let mut s = speed.clamp(0.01, 2.0);
    let mut parts = vec![];
    while s < 0.5 {
        parts.push("atempo=0.5".to_string());
        s /= 0.5;
    }
    if (s - 1.0).abs() > 1e-6 || parts.is_empty() {
        parts.push(format!("atempo={s:.4}"));
    }
    parts.join(",")
}

/// ffmpeg-Argumente für die Wiedergabe ab `start` Sekunden.
#[allow(clippy::too_many_arguments)]
pub fn play_args(cfg: &MediaCfg, input: &str, p: &Probe, start: f64, fps: u32, audio_port: Option<u16>, loop_file: bool) -> Vec<String> {
    let speed = cfg.speed.clamp(1, 200) as f64 / 100.0;
    let mut a: Vec<String> = vec!["-hide_banner".into(), "-nostdin".into(), "-loglevel".into(), "info".into()];
    if cfg.hw_decode {
        a.extend(["-hwaccel".into(), "auto".into()]);
    }
    a.extend(cfg.input_args.split_whitespace().map(String::from));
    if is_url(input) {
        a.extend(["-fflags".into(), "nobuffer".into()]);
    } else if start > 0.05 {
        a.extend(["-ss".into(), format!("{start:.3}")]);
    }
    if loop_file && !is_url(input) {
        a.extend(["-stream_loop".into(), "-1".into()]);
    }
    a.extend(["-i".into(), input.into()]);
    let mut graph = vec![];
    if p.video.is_some() {
        graph.push(format!("[0:v:0]setpts=PTS/{speed:.4},fps={fps},format=rgba[v]"));
    }
    if p.audio && audio_port.is_some() {
        graph.push(format!("[0:a:{}]{},aresample=48000,aformat=channel_layouts=stereo[a]", cfg.audio_track, atempo_chain(speed)));
    }
    if !graph.is_empty() {
        a.extend(["-filter_complex".into(), graph.join(";")]);
    }
    if p.video.is_some() {
        a.extend(["-map".into(), "[v]".into(), "-f".into(), "rawvideo".into(), "-pix_fmt".into(), "rgba".into(), "pipe:1".into()]);
    }
    if let (true, Some(port)) = (p.audio, audio_port) {
        a.extend([
            "-map".into(),
            "[a]".into(),
            "-f".into(),
            "f32le".into(),
            "-ac".into(),
            "2".into(),
            "-ar".into(),
            "48000".into(),
            format!("tcp://127.0.0.1:{port}"),
        ]);
    }
    a
}

/// Startet die Medienquelle. Rückgabe: Funktion zum Beenden.
pub fn start(cfg: MediaCfg, slot: Arc<SourceSlot>) -> Box<dyn FnOnce() + Send> {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    std::thread::Builder::new()
        .name("media".into())
        .spawn(move || run(cfg, slot, s2))
        .ok();
    Box::new(move || stop.store(true, Ordering::Relaxed))
}

enum End {
    /// Datei zu Ende.
    Finished,
    /// Befehl oder Sichtbarkeit verlangt einen Neustart an dieser Stelle (Index, Sekunde).
    Jump(usize, f64),
    /// Gestoppt (Knopf „Stopp“).
    Stopped,
    /// Nicht mehr sichtbar (bei „schließen“ bzw. „neu starten“) an dieser Sekunde.
    Hidden(f64),
    /// Quelle wird beendet.
    Quit,
    Error(String),
}

struct Proc {
    child: Child,
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn clear(slot: &SourceSlot) {
    slot.put(2, 2, vec![0; 16], true);
}

fn run(cfg: MediaCfg, slot: Arc<SourceSlot>, stop: Arc<AtomicBool>) {
    let uid = cfg.uid;
    let ctl = ctl(uid);
    let abuf = audio(uid);
    ctl.cmds.lock().clear();
    let mut list = expand(&cfg.files, MEDIA_EXT);
    if cfg.shuffle {
        shuffle(&mut list);
    }
    {
        let mut st = ctl.state.lock();
        *st = State { count: list.len(), ..Default::default() };
    }
    if list.is_empty() {
        slot.set_status("Keine Datei ausgewählt");
        clear(&slot);
        return;
    }
    let single = list.len() == 1;
    let mut index = 0usize;
    let mut start_at = 0.0f64;
    // Ende erreicht oder gestoppt: auf Befehl warten.
    let mut idle = false;
    // Wegen Unsichtbarkeit angehalten: beim Zeigen weiter (bzw. von vorn).
    let mut hidden_at: Option<f64> = None;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let shown = is_shown(uid);
        let hide_stops = cfg.close_when_inactive || cfg.restart_on_active;
        if let Some(cmd) = ctl.cmds.lock().pop_front() {
            match cmd {
                Cmd::Play | Cmd::Toggle | Cmd::Restart => {
                    if idle && (ctl.state.lock().ended || cmd == Cmd::Restart) {
                        start_at = 0.0;
                        if ctl.state.lock().ended && index + 1 >= list.len() {
                            index = 0;
                        }
                    }
                    idle = false;
                }
                Cmd::Next => {
                    idle = false;
                    index = (index + 1) % list.len();
                    start_at = 0.0;
                }
                Cmd::Prev => {
                    idle = false;
                    index = (index + list.len() - 1) % list.len();
                    start_at = 0.0;
                }
                Cmd::Seek(t) => {
                    idle = false;
                    start_at = t.max(0.0);
                }
                Cmd::Pause | Cmd::Stop => {}
            }
        }
        if !shown && hide_stops {
            abuf.open.store(false, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(40));
            continue;
        }
        if let Some(t) = hidden_at.take() {
            if !idle {
                start_at = if cfg.restart_on_active { 0.0 } else { t };
            }
        }
        if idle {
            abuf.open.store(false, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(40));
            continue;
        }
        #[cfg(target_os = "ios")]
        let ffmpeg = PathBuf::new();
        #[cfg(not(target_os = "ios"))]
        let Some(ffmpeg) = FFMPEG.read().clone() else {
            slot.set_status("ffmpeg fehlt: ffmpeg.exe neben die App legen (siehe README)");
            std::thread::sleep(Duration::from_secs(2));
            continue;
        };
        let input = list[index.min(list.len() - 1)].clone();
        let title = std::path::Path::new(&input).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or(input.clone());
        if !is_url(&input) && !std::path::Path::new(&input).exists() {
            slot.set_status(format!("Datei nicht gefunden: {input}"));
            if list.len() > 1 {
                index = (index + 1) % list.len();
                std::thread::sleep(Duration::from_millis(300));
            } else {
                std::thread::sleep(Duration::from_secs(2));
            }
            continue;
        }
        let extra: Vec<String> = cfg.input_args.split_whitespace().map(String::from).collect();
        #[cfg(target_os = "ios")]
        let probe_res = {
            let _ = (&ffmpeg, &extra);
            ios_media::probe(&input)
        };
        #[cfg(not(target_os = "ios"))]
        let probe_res = probe(&ffmpeg, &input, &extra);
        let probe = match probe_res {
            Ok(p) => p,
            Err(e) => {
                slot.set_status(format!("{title}: {e}"));
                if is_url(&input) && cfg.reconnect_s > 0 {
                    sleep_unless(&stop, Duration::from_secs(cfg.reconnect_s as u64));
                } else {
                    idle = true;
                }
                continue;
            }
        };
        {
            let mut st = ctl.state.lock();
            st.title = title.clone();
            st.dur = probe.dur;
            st.index = index;
            st.count = list.len();
            st.has_audio = probe.audio;
            st.has_video = probe.video.is_some();
            st.ended = false;
            st.stopped = false;
            st.playing = true;
            st.pos = start_at;
        }
        if probe.video.is_none() {
            // Reine Audiodatei: kein Bild zeigen.
            clear(&slot);
        }
        #[cfg(target_os = "ios")]
        let end = ios_media::play(&cfg, &input, &probe, start_at, single && cfg.looping, &slot, &ctl, &abuf, &stop);
        #[cfg(not(target_os = "ios"))]
        let end = play(&cfg, &ffmpeg, &input, &probe, start_at, single && cfg.looping, &slot, &ctl, &abuf, &stop);
        if let End::Hidden(t) = end {
            abuf.open.store(false, Ordering::Relaxed);
            abuf.data.lock().clear();
            if cfg.restart_on_active {
                clear(&slot);
            }
            hidden_at = Some(t);
            start_at = t;
            continue;
        }
        abuf.open.store(false, Ordering::Relaxed);
        abuf.data.lock().clear();
        start_at = 0.0;
        match end {
            End::Quit => break,
            End::Hidden(_) => {}
            End::Jump(i, t) => {
                index = i.min(list.len() - 1);
                start_at = t;
            }
            End::Stopped => {
                ctl.state.lock().playing = false;
                ctl.state.lock().stopped = true;
                ctl.state.lock().pos = 0.0;
                clear(&slot);
                idle = true;
            }
            End::Error(e) => {
                slot.set_status(format!("{title}: {e}"));
                if is_url(&input) && cfg.reconnect_s > 0 {
                    sleep_unless(&stop, Duration::from_secs(cfg.reconnect_s as u64));
                } else {
                    idle = true;
                    ctl.state.lock().playing = false;
                }
            }
            End::Finished => {
                if is_url(&input) && cfg.reconnect_s > 0 {
                    // Stream abgebrochen: neu verbinden.
                    slot.set_status("Stream unterbrochen, verbinde neu …");
                    sleep_unless(&stop, Duration::from_secs(cfg.reconnect_s as u64));
                    continue;
                }
                if index + 1 < list.len() {
                    index += 1;
                } else if cfg.looping && !single {
                    index = 0;
                    if cfg.shuffle {
                        shuffle(&mut list);
                    }
                } else {
                    let mut st = ctl.state.lock();
                    st.playing = false;
                    st.ended = true;
                    st.pos = st.dur;
                    drop(st);
                    if cfg.hide_at_end {
                        clear(&slot);
                    }
                    idle = true;
                }
            }
        }
    }
    abuf.open.store(false, Ordering::Relaxed);
}

fn sleep_unless(stop: &AtomicBool, d: Duration) {
    let until = Instant::now() + d;
    while Instant::now() < until && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[allow(clippy::too_many_arguments)]
fn play(
    cfg: &MediaCfg,
    ffmpeg: &PathBuf,
    input: &str,
    probe: &Probe,
    start_at: f64,
    loop_file: bool,
    slot: &Arc<SourceSlot>,
    ctl: &Arc<Ctl>,
    abuf: &Arc<AudioBuf>,
    stop: &Arc<AtomicBool>,
) -> End {
    let uid = cfg.uid;
    let fps = FPS.load(Ordering::Relaxed);
    let speed = cfg.speed.clamp(1, 200) as f64 / 100.0;
    let listener = if probe.audio { TcpListener::bind("127.0.0.1:0").ok() } else { None };
    let port = listener.as_ref().and_then(|l| l.local_addr().ok()).map(|a| a.port());
    let args = play_args(cfg, input, probe, start_at, fps, port, loop_file);
    let mut c = Command::new(ffmpeg);
    c.args(&args).stdin(Stdio::null()).stdout(if probe.video.is_some() { Stdio::piped() } else { Stdio::null() }).stderr(Stdio::piped());
    crate::output::no_window(&mut c);
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => return End::Error(format!("ffmpeg startet nicht: {e}")),
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let proc = Proc { child };

    // stderr: Ausgabegröße und letzte Fehlermeldung.
    let (size_tx, size_rx) = std::sync::mpsc::channel::<(u32, u32)>();
    let last_err = Arc::new(Mutex::new(String::new()));
    if let Some(err) = stderr {
        let le = last_err.clone();
        std::thread::spawn(move || {
            let mut in_output = false;
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                if line.starts_with("Output #0") {
                    in_output = true;
                }
                if in_output && line.contains("Video: rawvideo") {
                    if let Some(sz) = parse_size(&line) {
                        let _ = size_tx.send(sz);
                    }
                }
                let l = line.trim();
                if !l.is_empty() && !l.starts_with("frame=") && !l.starts_with("size=") {
                    *le.lock() = l.to_string();
                }
            }
        });
    }

    // Ton: eigener Faden, nimmt die Verbindung an und füllt den Puffer.
    let audio_done = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    let audio_pos = Arc::new(Mutex::new(0u64)); // Frames
    if let Some(l) = listener {
        let ab = abuf.clone();
        let done = audio_done.clone();
        let stop = stop.clone();
        let paused = paused.clone();
        let apos = audio_pos.clone();
        let only_audio = probe.video.is_none();
        std::thread::spawn(move || {
            let _ = l.set_nonblocking(true);
            let t0 = Instant::now();
            let stream = loop {
                match l.accept() {
                    Ok((s, _)) => break Some(s),
                    Err(_) if t0.elapsed() < Duration::from_secs(20) && !stop.load(Ordering::Relaxed) => std::thread::sleep(Duration::from_millis(10)),
                    Err(_) => break None,
                }
            };
            let Some(mut s) = stream else {
                done.store(true, Ordering::Relaxed);
                return;
            };
            let _ = s.set_nonblocking(false);
            let mut raw = vec![0u8; 4800 * 4]; // 50 ms Stereo
            let mut carry: Vec<u8> = vec![];
            let clock = Instant::now();
            let mut frames: u64 = 0;
            loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                while paused.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                    ab.open.store(false, Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(20));
                }
                let n = match s.read(&mut raw) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                carry.extend_from_slice(&raw[..n]);
                let usable = carry.len() / 8 * 8;
                let samples: Vec<f32> = carry[..usable].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
                carry.drain(..usable);
                frames += (samples.len() / 2) as u64;
                *apos.lock() = frames;
                if is_active(uid) {
                    ab.open.store(true, Ordering::Relaxed);
                    ab.data.lock().extend(samples);
                    // Gegendruck: nicht mehr als ~0,4 s vorhalten.
                    while ab.data.lock().len() > 48_000 * 2 * 4 / 10 && !stop.load(Ordering::Relaxed) && is_active(uid) && !paused.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                } else {
                    ab.open.store(false, Ordering::Relaxed);
                    ab.data.lock().clear();
                    if only_audio {
                        // Ohne Bild bestimmt der Ton das Tempo: nach der Uhr verwerfen.
                        let due = clock + Duration::from_secs_f64(frames as f64 / 48_000.0);
                        if let Some(w) = due.checked_duration_since(Instant::now()) {
                            std::thread::sleep(w.min(Duration::from_millis(200)));
                        }
                    }
                }
            }
            ab.open.store(false, Ordering::Relaxed);
            done.store(true, Ordering::Relaxed);
        });
    }

    let dur = probe.dur;
    let pos_of = |frames: f64| {
        let t = start_at + frames * speed;
        if loop_file && dur > 0.0 { t % dur } else { t }
    };
    let handle_cmd = |cmd: Cmd, pos: f64, paused: &AtomicBool| -> Option<End> {
        let st = ctl.state.lock().clone();
        match cmd {
            Cmd::Toggle => {
                let p = !paused.load(Ordering::Relaxed);
                paused.store(p, Ordering::Relaxed);
                ctl.state.lock().playing = !p;
                None
            }
            Cmd::Pause => {
                paused.store(true, Ordering::Relaxed);
                ctl.state.lock().playing = false;
                None
            }
            Cmd::Play => {
                paused.store(false, Ordering::Relaxed);
                ctl.state.lock().playing = true;
                None
            }
            Cmd::Stop => Some(End::Stopped),
            Cmd::Restart => Some(End::Jump(st.index, 0.0)),
            Cmd::Next => Some(End::Jump((st.index + 1) % st.count.max(1), 0.0)),
            Cmd::Prev => Some(End::Jump(if pos > 3.0 { st.index } else { (st.index + st.count.max(1) - 1) % st.count.max(1) }, 0.0)),
            Cmd::Seek(t) => Some(End::Jump(st.index, t.clamp(0.0, if dur > 0.0 { dur - 0.05 } else { t }))),
        }
    };
    let restart_target = ctl.state.lock().index;
    let check_visibility = |was_shown: &mut bool, was_active: &mut bool, pos: f64| -> Option<End> {
        let shown = is_shown(uid);
        let active = is_active(uid);
        let res = if !shown && (cfg.close_when_inactive || cfg.restart_on_active) {
            Some(End::Hidden(pos))
        } else if active && !*was_active && cfg.restart_on_active && pos > 0.3 {
            // Szene geht live: von vorn (wie „Wiedergabe neu starten, wenn Quelle aktiv wird“).
            Some(End::Jump(restart_target, 0.0))
        } else {
            None
        };
        *was_shown = shown;
        *was_active = active;
        res
    };
    let mut was_shown = is_shown(uid);
    let mut was_active = is_active(uid);
    let Some(mut out) = stdout else {
        // Nur Ton: warten, bis ffmpeg fertig ist.
        loop {
            if stop.load(Ordering::Relaxed) {
                return End::Quit;
            }
            if let Some(cmd) = ctl.cmds.lock().pop_front() {
                let pos = pos_of(*audio_pos.lock() as f64 / 48_000.0);
                if let Some(e) = handle_cmd(cmd, pos, &paused) {
                    return e;
                }
            }
            if let Some(e) = check_visibility(&mut was_shown, &mut was_active, pos_of(*audio_pos.lock() as f64 / 48_000.0)) {
                return e;
            }
            ctl.state.lock().pos = pos_of(*audio_pos.lock() as f64 / 48_000.0);
            if audio_done.load(Ordering::Relaxed) {
                drop(proc);
                return End::Finished;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    };

    // Bild: Größe abwarten, dann Bild für Bild nach der Uhr ausgeben.
    let (w, h) = match size_rx.recv_timeout(Duration::from_secs(if is_url(input) { 20 } else { 10 })) {
        Ok(sz) => sz,
        Err(_) => {
            let e = last_err.lock().clone();
            return End::Error(if e.is_empty() { "Bildgröße unbekannt".into() } else { e });
        }
    };
    slot.set_status("");
    let frame_len = (w * h * 4) as usize;
    let mut buf = vec![0u8; frame_len];
    let mut n: u64 = 0;
    let mut clock = Instant::now();
    let mut clock_n: u64 = 0;
    let has_alpha = probe.alpha;
    loop {
        if stop.load(Ordering::Relaxed) {
            return End::Quit;
        }
        if let Some(cmd) = ctl.cmds.lock().pop_front() {
            if let Some(e) = handle_cmd(cmd, pos_of(n as f64 / fps as f64), &paused) {
                return e;
            }
        }
        if let Some(e) = check_visibility(&mut was_shown, &mut was_active, pos_of(n as f64 / fps as f64)) {
            return e;
        }
        if paused.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(20));
            clock = Instant::now();
            clock_n = n;
            continue;
        }
        if out.read_exact(&mut buf).is_err() {
            return End::Finished;
        }
        n += 1;
        slot.put_with(w, h, has_alpha, |d| {
            d.clear();
            d.extend_from_slice(&buf);
        });
        ctl.state.lock().pos = pos_of(n as f64 / fps as f64);
        // Live-Streams nicht künstlich bremsen: sie kommen in Echtzeit.
        if !is_url(input) {
            let due = clock + Duration::from_secs_f64((n - clock_n) as f64 / fps as f64);
            match due.checked_duration_since(Instant::now()) {
                Some(wait) => std::thread::sleep(wait),
                None => {
                    // Mehr als eine halbe Sekunde hinterher (z. B. nach Pause des Rechners): Uhr neu setzen.
                    if Instant::now().duration_since(due) > Duration::from_millis(500) {
                        clock = Instant::now();
                        clock_n = n;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_probe_output() {
        let text = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'a.mp4':\n  Duration: 00:01:02.50, start: 0.000000, bitrate: 1 kb/s\n  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709, progressive), 1920x1080 [SAR 1:1 DAR 16:9], 30 fps\n  Stream #0:1[0x2](und): Audio: aac (LC), 48000 Hz, stereo, fltp, 128 kb/s\n";
        let p = parse_probe(text);
        assert_eq!(p.video, Some((1920, 1080)));
        assert!(p.audio);
        assert!(!p.alpha);
        assert!((p.dur - 62.5).abs() < 1e-6);
        let cover = "  Stream #0:1: Video: mjpeg, yuvj420p, 600x600, 90k tbr (attached pic)\n  Stream #0:0: Audio: mp3, 44100 Hz, stereo\n";
        let p = parse_probe(cover);
        assert_eq!(p.video, None);
        assert!(p.audio);
    }

    #[test]
    fn atempo_handles_slow_speeds() {
        assert_eq!(atempo_chain(1.0), "atempo=1.0000");
        assert_eq!(atempo_chain(2.0), "atempo=2.0000");
        assert_eq!(atempo_chain(0.25), "atempo=0.5,atempo=0.5000");
        let c = atempo_chain(0.01);
        let prod: f64 = c.split(',').map(|p| p.trim_start_matches("atempo=").parse::<f64>().unwrap()).product();
        assert!((prod - 0.01).abs() < 1e-4, "{c}");
    }

    #[test]
    fn plays_file_with_audio_and_ends() {
        let Some(ff) = which_ffmpeg() else { return };
        let dir = std::env::temp_dir().join(format!("mlgrt-media-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("clip.mkv");
        let ok = Command::new(&ff)
            .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=320x180:rate=30", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
            .args(["-t", "1.5", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
            .arg(&file)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "Testdatei");
        set_ffmpeg(Some(ff));
        let uid = 990_001;
        set_visibility([uid].into_iter().collect(), [uid].into_iter().collect());
        let cfg = MediaCfg { uid, files: vec![file.to_string_lossy().to_string()], hide_at_end: true, ..Default::default() };
        let slot = Arc::new(SourceSlot::default());
        let stopper = start(cfg, slot.clone());
        // Ton abholen wie der Mixer.
        let mut got_audio = 0.0f32;
        let mut seen_size = None;
        let t0 = Instant::now();
        let mut block = vec![0f32; 960];
        while t0.elapsed() < Duration::from_secs(8) {
            pull_audio(uid, &mut block);
            got_audio = got_audio.max(block.iter().fold(0.0f32, |a, b| a.max(b.abs())));
            if let Some(f) = slot.frame.lock().as_ref() {
                if f.w > 2 {
                    seen_size = Some((f.w, f.h));
                }
            }
            if state(uid).is_some_and(|s| s.ended) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let st = state(uid).unwrap();
        stopper();
        assert_eq!(seen_size, Some((320, 180)), "Bild kam an");
        assert!(got_audio > 0.05, "Ton kam an: {got_audio}");
        assert!(st.ended, "Ende erkannt");
        assert!(t0.elapsed() >= Duration::from_millis(1200), "lief in Echtzeit, nicht zu schnell");
        // Am Ende nichts zeigen.
        assert_eq!(slot.frame.lock().as_ref().map(|f| f.w), Some(2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn which_ffmpeg() -> Option<PathBuf> {
        let p = PathBuf::from("ffmpeg");
        Command::new(&p).arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().ok()?.success().then_some(p)
    }
}
