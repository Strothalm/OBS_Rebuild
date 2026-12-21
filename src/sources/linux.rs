//! Linux-Quellen über ffmpeg: Bildschirm und Fenster (x11grab), Kameras und HDMI-Sticks (v4l2),
//! Browser (Chromium/Chrome im App-Modus, Fenster per x11grab).
//! Unter Wayland funktioniert x11grab nur für X-Programme – für Bildschirmaufnahme eine
//! „Xorg“-Sitzung wählen (Anmeldebildschirm, Zahnrad).

#![cfg_attr(target_os = "ios", allow(unreachable_code, dead_code, unused_imports))]

use super::camera::run_ffmpeg_capture;
use super::Choice;
use crate::model::{BrowserCfg, GameCfg, SourceKind};
use crate::shared::SourceSlot;
use parking_lot::Mutex;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

type Stop = Box<dyn FnOnce() + Send>;

/// Größe des Bildschirms, falls xrandr fehlt (die Oberfläche trägt sie ein).
pub static SCREEN_HINT: Mutex<Option<(u32, u32)>> = Mutex::new(None);

fn display() -> String {
    std::env::var("DISPLAY").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| ":0".into())
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(cmd).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mon {
    pub name: String,
    pub w: u32,
    pub h: u32,
    pub x: i32,
    pub y: i32,
}

/// `xrandr --listmonitors`: „ 0: +*HDMI-1 1920/509x1080/286+0+0  HDMI-1“.
pub fn parse_xrandr(text: &str) -> Vec<Mon> {
    let mut v = vec![];
    for line in text.lines().skip(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let geo = parts[2];
        // 1920/509x1080/286+0+0
        let Some((wpart, rest)) = geo.split_once('x') else { continue };
        let w = wpart.split('/').next().and_then(|x| x.parse().ok());
        let mut it = rest.splitn(3, '+');
        let h = it.next().and_then(|x| x.split('/').next()).and_then(|x| x.parse().ok());
        let x = it.next().and_then(|x| x.parse().ok());
        let y = it.next().and_then(|x| x.parse().ok());
        if let (Some(w), Some(h), Some(x), Some(y)) = (w, h, x, y) {
            v.push(Mon { name: parts.last().unwrap_or(&"").to_string(), w, h, x, y });
        }
    }
    v
}

pub fn monitors() -> Vec<Mon> {
    let mut v = run("xrandr", &["--listmonitors"]).map(|t| parse_xrandr(&t)).unwrap_or_default();
    if v.is_empty() {
        if let Some((w, h)) = *SCREEN_HINT.lock() {
            v.push(Mon { name: "Bildschirm".into(), w, h, x: 0, y: 0 });
        }
    }
    v
}

pub fn list_monitors() -> Vec<Choice> {
    monitors()
        .into_iter()
        .enumerate()
        .map(|(i, m)| Choice { label: format!("{} · {} ({}×{})", i + 1, m.name, m.w, m.h), kind: SourceKind::Monitor { index: i + 1, cursor: true } })
        .collect()
}

fn wayland_note() -> &'static str {
    if std::env::var("XDG_SESSION_TYPE").map(|t| t == "wayland").unwrap_or(false) {
        " (Wayland: für Bildschirmaufnahme beim Anmelden „Xorg“ wählen)"
    } else {
        ""
    }
}

pub fn start_monitor(index: usize, cursor: bool, slot: Arc<SourceSlot>) -> Option<Stop> {
    #[cfg(target_os = "ios")]
    {
        let _ = (index, cursor);
        slot.set_status("Auf dem iPad nicht möglich: iPadOS erlaubt keine Aufnahme anderer Apps. Bild per Superquelle oder Capture-Stick holen.");
        return None;
    }
    let mons = monitors();
    let Some(m) = mons.get(index.saturating_sub(1)).or(mons.first()).cloned() else {
        slot.set_status(format!("Kein Bildschirm gefunden (xrandr installieren){}", wayland_note()));
        return None;
    };
    let input = vec![
        "-f".into(),
        "x11grab".into(),
        "-draw_mouse".into(),
        (if cursor { "1" } else { "0" }).into(),
        "-framerate".into(),
        "30".into(),
        "-video_size".into(),
        format!("{}x{}", m.w & !1, m.h & !1),
        "-i".into(),
        format!("{}+{},{}", display(), m.x, m.y),
    ];
    Some(spawn_capture(input, slot, format!("Bildschirm {}{}", m.name, wayland_note())))
}

fn spawn_capture(input: Vec<String>, slot: Arc<SourceSlot>, label: String) -> Stop {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    std::thread::spawn(move || run_ffmpeg_capture(input, slot, s2, label));
    Box::new(move || stop.store(true, Ordering::Relaxed))
}

/// Fenster: (ID, Titel, Programm). Über wmctrl, sonst xdotool.
pub fn windows() -> Vec<(String, String, String)> {
    let mut v = vec![];
    if let Some(t) = run("wmctrl", &["-lp"]) {
        for line in t.lines() {
            let parts: Vec<&str> = line.splitn(5, char::is_whitespace).filter(|x| !x.is_empty()).collect();
            // 0x03a00007  0 1234 host Titel
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() < 5 {
                continue;
            }
            let _ = parts;
            let id = cols[0].to_string();
            let pid = cols[2];
            let title = cols[4..].join(" ");
            let proc_name = std::fs::read_to_string(format!("/proc/{pid}/comm")).map(|s| s.trim().to_string()).unwrap_or_default();
            if !title.is_empty() {
                v.push((id, title, proc_name));
            }
        }
    } else if let Some(t) = run("xdotool", &["search", "--onlyvisible", "--name", "."]) {
        for id in t.lines() {
            let title = run("xdotool", &["getwindowname", id]).unwrap_or_default().trim().to_string();
            let pid = run("xdotool", &["getwindowpid", id]).unwrap_or_default().trim().to_string();
            let proc_name = std::fs::read_to_string(format!("/proc/{pid}/comm")).map(|s| s.trim().to_string()).unwrap_or_default();
            if !title.is_empty() {
                v.push((format!("0x{:x}", id.trim().parse::<u64>().unwrap_or(0)), title, proc_name));
            }
        }
    }
    v
}

pub fn list_windows() -> Vec<Choice> {
    let mut v: Vec<Choice> = windows()
        .into_iter()
        .map(|(_, title, process)| Choice { label: format!("[{process}] {title}"), kind: SourceKind::Window { title, process, cursor: true, client_area: true } })
        .collect();
    v.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    v
}

pub fn start_window(title: String, process: String, cursor: bool, slot: Arc<SourceSlot>) -> Option<Stop> {
    #[cfg(target_os = "ios")]
    {
        let _ = (title, process, cursor);
        slot.set_status("Auf dem iPad nicht möglich: Fenster anderer Apps sind gesperrt.");
        return None;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    std::thread::spawn(move || {
        while !s2.load(Ordering::Relaxed) {
            let list = windows();
            let found = list.iter().find(|w| w.1 == title).or_else(|| list.iter().find(|w| !process.is_empty() && w.2 == process)).map(|w| w.0.clone());
            match found {
                Some(id) => {
                    let input = vec![
                        "-f".into(),
                        "x11grab".into(),
                        "-draw_mouse".into(),
                        (if cursor { "1" } else { "0" }).into(),
                        "-framerate".into(),
                        "30".into(),
                        "-window_id".into(),
                        id,
                        "-i".into(),
                        display(),
                    ];
                    // Läuft, bis das Fenster weg ist oder die Quelle stoppt; dann neu suchen.
                    run_ffmpeg_capture_once(input, &slot, &s2, &title);
                }
                None => slot.set_status(if list.is_empty() { format!("Keine Fensterliste (wmctrl oder xdotool installieren){}", wayland_note()) } else { format!("Warte auf Fenster „{title}“") }),
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
    Some(Box::new(move || stop.store(true, Ordering::Relaxed)))
}

/// Wie `run_ffmpeg_capture`, aber nur ein Durchlauf (für Fenster, die verschwinden können).
fn run_ffmpeg_capture_once(input: Vec<String>, slot: &Arc<SourceSlot>, stop: &Arc<AtomicBool>, label: &str) {
    let once = Arc::new(AtomicBool::new(false));
    let (o2, st2, sl2, lb) = (once.clone(), stop.clone(), slot.clone(), label.to_string());
    let h = std::thread::spawn(move || {
        // Eigene Stopp-Marke: endet, wenn die Quelle stoppt oder ffmpeg aufhört.
        let watch = o2.clone();
        let st3 = st2.clone();
        std::thread::spawn(move || {
            while !watch.load(Ordering::Relaxed) {
                if st3.load(Ordering::Relaxed) {
                    watch.store(true, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        run_ffmpeg_capture(input, sl2, o2, lb);
    });
    // Nach dem ersten Fehler (Fenster zu) aufhören, damit neu gesucht wird.
    while !h.is_finished() {
        if stop.load(Ordering::Relaxed) || slot.status.lock().contains(label) {
            once.store(true, Ordering::Relaxed);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

pub fn start_game(cfg: GameCfg, slot: Arc<SourceSlot>) -> Option<Stop> {
    match cfg.window {
        Some((t, p)) => start_window(t, p, cfg.cursor, slot),
        // Vollbild-Spiel: unter Linux den ganzen ersten Bildschirm aufnehmen.
        None => start_monitor(1, cfg.cursor, slot),
    }
}

/// Kameras und Capture-Sticks: /dev/videoN mit Namen aus /sys.
pub fn list_webcams() -> Vec<Choice> {
    #[cfg(target_os = "ios")]
    return crate::ios_av::list_cameras()
        .into_iter()
        .enumerate()
        .map(|(i, c)| Choice { label: c.name.clone(), kind: SourceKind::Webcam { index: i as u32, name: c.name, res: None, fps: 0 } })
        .collect();
    let mut v = vec![];
    let Ok(rd) = std::fs::read_dir("/sys/class/video4linux") else { return v };
    let mut devs: Vec<u32> = rd.flatten().filter_map(|e| e.file_name().to_string_lossy().strip_prefix("video").and_then(|n| n.parse().ok())).collect();
    devs.sort();
    for n in devs {
        let base = format!("/sys/class/video4linux/video{n}");
        // Nur Hauptknoten (index 0), die Metadaten-Knoten überspringen.
        if std::fs::read_to_string(format!("{base}/index")).map(|s| s.trim() != "0").unwrap_or(false) {
            continue;
        }
        let name = std::fs::read_to_string(format!("{base}/name")).map(|s| s.trim().to_string()).unwrap_or_else(|_| format!("Kamera {n}"));
        v.push(Choice { label: format!("{name} (/dev/video{n})"), kind: SourceKind::Webcam { index: n, name, res: None, fps: 0 } });
    }
    v
}

pub fn start_webcam(index: u32, name: String, res: Option<(u32, u32)>, fps: u32, slot: Arc<SourceSlot>) -> Option<Stop> {
    #[cfg(target_os = "ios")]
    return crate::ios_av::start_camera(index, name, res, fps, slot);
    // Gerät per Name wiederfinden (Nummern ändern sich beim Umstecken).
    let dev = list_webcams()
        .into_iter()
        .find_map(|c| match c.kind {
            SourceKind::Webcam { index: i, name: n, .. } if n == name => Some(i),
            _ => None,
        })
        .unwrap_or(index);
    let mut input: Vec<String> = vec!["-f".into(), "v4l2".into()];
    let (w, h) = res.unwrap_or((1920, 1080));
    // MJPEG schafft hohe Auflösungen über USB 2 (HDMI-Sticks).
    input.extend(["-input_format".into(), "mjpeg".into(), "-video_size".into(), format!("{w}x{h}")]);
    if fps > 0 {
        input.extend(["-framerate".into(), fps.to_string()]);
    }
    input.extend(["-i".into(), format!("/dev/video{dev}")]);
    let label = if name.is_empty() { format!("/dev/video{dev}") } else { name };
    // Fällt MJPEG aus (manche Kameras), ohne Formatwunsch erneut versuchen.
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    std::thread::spawn(move || {
        run_ffmpeg_capture_once(input, &slot, &s2, &label);
        if !s2.load(Ordering::Relaxed) {
            let plain = vec!["-f".into(), "v4l2".into(), "-i".into(), format!("/dev/video{dev}")];
            run_ffmpeg_capture(plain, slot, s2, label);
        }
    });
    Some(Box::new(move || stop.store(true, Ordering::Relaxed)))
}

pub fn webcam_formats(index: u32) -> Vec<(u32, u32, u32)> {
    #[cfg(target_os = "ios")]
    return crate::ios_av::formats(index);
    let Some(ff) = super::media::ffmpeg_path() else { return vec![] };
    let o = Command::new(ff).args(["-hide_banner", "-f", "v4l2", "-list_formats", "all", "-i", &format!("/dev/video{index}")]).stdin(Stdio::null()).output();
    let text = o.map(|o| String::from_utf8_lossy(&o.stderr).to_string()).unwrap_or_default();
    let mut v: Vec<(u32, u32, u32)> = text
        .split_whitespace()
        .filter_map(|tok| {
            let (a, b) = tok.split_once('x')?;
            Some((a.parse().ok()?, b.parse().ok()?, 30))
        })
        .collect();
    v.sort_by(|a, b| (b.0 * b.1).cmp(&(a.0 * a.1)));
    v.dedup();
    v
}

pub fn start_browser(cfg: BrowserCfg, slot: Arc<SourceSlot>) -> Option<Stop> {
    let bin = ["chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "brave-browser", "microsoft-edge"]
        .into_iter()
        .find(|b| Command::new(b).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()));
    let Some(bin) = bin else {
        slot.set_status("Für die Browserquelle Chromium oder Chrome installieren");
        return None;
    };
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    std::thread::spawn(move || {
        let profile = std::env::temp_dir().join(format!("mlgrt-browser-{}", cfg.uid));
        let url = if cfg.url.contains("://") { cfg.url.clone() } else { format!("file://{}", cfg.url) };
        let title = format!("mlgrt-browser-{}", cfg.uid);
        while !s2.load(Ordering::Relaxed) {
            let child = Command::new(bin)
                .arg(format!("--app={url}"))
                .arg(format!("--user-data-dir={}", profile.display()))
                .arg(format!("--window-size={},{}", cfg.width.max(64), cfg.height.max(64)))
                .arg(format!("--class={title}"))
                .arg(if cfg.offscreen { "--window-position=-4000,0".to_string() } else { "--window-position=40,40".to_string() })
                .args(["--no-first-run", "--no-default-browser-check", "--hide-scrollbars", "--autoplay-policy=no-user-gesture-required"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            let Ok(mut child) = child else {
                slot.set_status("Browser startet nicht");
                std::thread::sleep(Duration::from_secs(5));
                continue;
            };
            let pid = child.id().to_string();
            slot.set_status("Browser startet …");
            // Fenster des Browsers suchen.
            let mut wid = None;
            for _ in 0..40 {
                if let Some(t) = run("wmctrl", &["-lp"]) {
                    wid = t.lines().find(|l| l.split_whitespace().nth(2) == Some(pid.as_str())).and_then(|l| l.split_whitespace().next()).map(String::from);
                } else {
                    // Ohne wmctrl: über Prozess oder Fensterklasse finden (xdotool liefert Dezimalzahlen).
                    let t = run("xdotool", &["search", "--pid", &pid]).filter(|t| !t.trim().is_empty()).or_else(|| run("xdotool", &["search", "--class", &title]));
                    if let Some(t) = t {
                        // Das größte Fenster ist die Seite (kleine sind Hilfsfenster).
                        let mut best: Option<(u64, u64)> = None;
                        for n in t.lines().filter_map(|l| l.trim().parse::<u64>().ok()) {
                            let g = run("xdotool", &["getwindowgeometry", &n.to_string()]).unwrap_or_default();
                            let area = g.split_whitespace().find_map(|w| w.split_once('x').and_then(|(a, b)| Some(a.parse::<u64>().ok()? * b.parse::<u64>().ok()?))).unwrap_or(0);
                            if best.is_none_or(|b| area > b.1) {
                                best = Some((n, area));
                            }
                        }
                        wid = best.filter(|b| b.1 > 10_000).map(|b| format!("0x{:x}", b.0));
                    }
                }
                if wid.is_some() || s2.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            match wid {
                Some(id) => {
                    let input = vec!["-f".into(), "x11grab".into(), "-draw_mouse".into(), "0".into(), "-framerate".into(), "30".into(), "-window_id".into(), id, "-i".into(), display()];
                    run_ffmpeg_capture_once(input, &slot, &s2, "Browser");
                }
                None => slot.set_status("Browserfenster nicht gefunden (wmctrl oder xdotool installieren)"),
            }
            let _ = child.kill();
            let _ = child.wait();
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    Some(Box::new(move || stop.store(true, Ordering::Relaxed)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_xrandr_monitors() {
        let t = "Monitors: 2\n 0: +*HDMI-1 1920/509x1080/286+0+0  HDMI-1\n 1: +DP-2 2560/597x1440/336+1920+0  DP-2\n";
        let m = parse_xrandr(t);
        assert_eq!(m.len(), 2);
        assert_eq!(m[1], Mon { name: "DP-2".into(), w: 2560, h: 1440, x: 1920, y: 0 });
    }
}
