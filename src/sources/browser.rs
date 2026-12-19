//! Browserquelle wie in OBS: Chrome/Chromium/Edge läuft unsichtbar („headless“) und liefert
//! die gerenderte Seite über das DevTools-Protokoll als Bilder – mit durchsichtigem Hintergrund.
//! Kein sichtbares Fenster, funktioniert unter Windows (Edge) und Linux (Chromium/Chrome).

use super::media;
use crate::model::BrowserCfg;
use crate::shared::SourceSlot;
use base64::Engine;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

type Stop = Box<dyn FnOnce() + Send>;

/// Installierten Browser finden.
pub fn find_browser() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        let mut c = vec![];
        for var in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            if let Ok(p) = std::env::var(var) {
                c.push(std::path::Path::new(&p).join("Microsoft\\Edge\\Application\\msedge.exe"));
                c.push(std::path::Path::new(&p).join("Google\\Chrome\\Application\\chrome.exe"));
            }
        }
        c.into_iter().find(|p| p.exists())
    }
    #[cfg(not(windows))]
    {
        ["chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "brave-browser", "microsoft-edge"].iter().find_map(|b| {
            let ok = Command::new(b).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
            ok.then(|| std::path::PathBuf::from(b))
        })
    }
}

/// Einfache HTTP-GET-Anfrage an den lokalen DevTools-Server.
fn http_get(port: u16, path: &str) -> Option<String> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").ok()?;
    // Kopfzeilen lesen, dann genau Content-Length Bytes (Chrome schließt nicht immer sofort).
    let mut r = BufReader::new(s);
    let mut len = None;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            break;
        }
        let l = line.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some(v) = l.to_ascii_lowercase().strip_prefix("content-length:") {
            len = v.trim().parse::<usize>().ok();
        }
    }
    let mut body = vec![0u8; len?];
    r.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

pub fn start(cfg: BrowserCfg, slot: Arc<SourceSlot>) -> Option<Stop> {
    let Some(bin) = find_browser() else {
        slot.set_status(if cfg!(windows) { "Microsoft Edge oder Chrome nicht gefunden" } else { "Für die Browserquelle Chromium oder Chrome installieren" });
        return None;
    };
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    std::thread::Builder::new()
        .name("browser".into())
        .spawn(move || {
            while !s2.load(Ordering::Relaxed) {
                if cfg.shutdown_when_hidden && !media::is_shown(cfg.uid) {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                if let Err(e) = session(&bin, &cfg, &slot, &s2) {
                    slot.set_status(format!("Browser: {e}"));
                    std::thread::sleep(Duration::from_secs(3));
                }
            }
        })
        .ok();
    Some(Box::new(move || stop.store(true, Ordering::Relaxed)))
}

struct Kill(std::process::Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn session(bin: &std::path::Path, cfg: &BrowserCfg, slot: &Arc<SourceSlot>, stop: &AtomicBool) -> Result<(), String> {
    // Eigenes Profil je Quelle; alte Sperrdateien entfernen (Absturz, zweite Instanz).
    let profile = std::env::temp_dir().join(format!("mlgrt-browser-{}", cfg.uid));
    let _ = std::fs::create_dir_all(&profile);
    for lock in ["SingletonLock", "SingletonSocket", "SingletonCookie"] {
        let _ = std::fs::remove_file(profile.join(lock));
    }
    let dbg = std::env::var("MLGRT_DEBUG").is_ok();
    let port_file = profile.join("DevToolsActivePort");
    let _ = std::fs::remove_file(&port_file);
    let url = if cfg.url.contains("://") {
        cfg.url.clone()
    } else if cfg!(windows) {
        format!("file:///{}", cfg.url.replace('\\', "/"))
    } else {
        format!("file://{}", cfg.url)
    };
    let (w, h) = (cfg.width.clamp(64, 3840), cfg.height.clamp(64, 2160));
    let mut c = Command::new(bin);
    c.arg("--headless=new")
        .arg("--remote-debugging-port=0")
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(format!("--window-size={w},{h}"))
        .args(["--hide-scrollbars", "--no-first-run", "--no-default-browser-check", "--autoplay-policy=no-user-gesture-required", "--disable-features=Translate"])
        .arg(&url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::output::no_window(&mut c);
    let child = Kill(c.spawn().map_err(|e| format!("startet nicht: {e}"))?);
    slot.set_status("Browser startet …");
    // Port des DevTools-Servers abwarten.
    let t0 = Instant::now();
    let port: u16 = loop {
        if let Ok(f) = std::fs::File::open(&port_file) {
            if let Some(Ok(l)) = BufReader::new(f).lines().next() {
                if let Ok(p) = l.trim().parse() {
                    break p;
                }
            }
        }
        if t0.elapsed() > Duration::from_secs(20) || stop.load(Ordering::Relaxed) {
            return Err("keine Verbindung zum Browser".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    // Seite finden.
    let ws_url = loop {
        let list = http_get(port, "/json/list").unwrap_or_default();
        let v: serde_json::Value = serde_json::from_str(&list).unwrap_or_default();
        if let Some(u) = v.as_array().and_then(|a| a.iter().find(|t| t["type"] == "page")).and_then(|t| t["webSocketDebuggerUrl"].as_str()) {
            break u.to_string();
        }
        if t0.elapsed() > Duration::from_secs(20) {
            return Err("Seite nicht gefunden".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    if dbg {
        eprintln!("[mlgrt] Browser: Port {port}, Seite {ws_url}");
    }
    let path = ws_url.split_once(&format!(":{port}")).map(|(_, p)| p.to_string()).ok_or("ungültige Adresse")?;
    let stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    let (mut ws, _) = tungstenite::client(format!("ws://127.0.0.1:{port}{path}"), stream).map_err(|e| format!("DevTools: {e}"))?;
    let mut id = 0u64;
    let mut send = |ws: &mut tungstenite::WebSocket<TcpStream>, method: &str, params: serde_json::Value| {
        id += 1;
        ws.send(tungstenite::Message::Text(serde_json::json!({ "id": id, "method": method, "params": params }).to_string()))
    };
    // Durchsichtiger Hintergrund (wie in OBS) und Bilder in Quellgröße.
    send(&mut ws, "Emulation.setDefaultBackgroundColorOverride", serde_json::json!({ "color": { "r": 0, "g": 0, "b": 0, "a": 0 } })).map_err(|e| e.to_string())?;
    send(&mut ws, "Emulation.setDeviceMetricsOverride", serde_json::json!({ "width": w, "height": h, "deviceScaleFactor": 1, "mobile": false })).map_err(|e| e.to_string())?;
    send(&mut ws, "Page.startScreencast", serde_json::json!({ "format": "png", "maxWidth": w, "maxHeight": h, "everyNthFrame": 1 })).map_err(|e| e.to_string())?;
    ws.get_mut().set_read_timeout(Some(Duration::from_millis(250))).ok();
    slot.set_status("");
    let mut was_active = media::is_active(cfg.uid);
    let mut last_frame = Instant::now();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let active = media::is_active(cfg.uid);
        if cfg.refresh_on_active && active && !was_active {
            let _ = send(&mut ws, "Page.reload", serde_json::json!({ "ignoreCache": true }));
        }
        was_active = active;
        if cfg.shutdown_when_hidden && !media::is_shown(cfg.uid) {
            slot.put(2, 2, vec![0; 16], true);
            return Ok(()); // Browser wird beendet (Drop)
        }
        // Statische Seiten senden keine neuen Bilder: ab und zu sanft anstoßen.
        if last_frame.elapsed() > Duration::from_secs(5) {
            last_frame = Instant::now();
            let _ = send(&mut ws, "Page.startScreencast", serde_json::json!({ "format": "png", "maxWidth": w, "maxHeight": h, "everyNthFrame": 1 }));
        }
        let msg = match ws.read() {
            Ok(m) => m,
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
            Err(e) => return Err(format!("Verbindung beendet: {e}")),
        };
        let tungstenite::Message::Text(text) = msg else { continue };
        let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        if dbg && v.get("error").is_some() {
            eprintln!("[mlgrt] Browser-Fehler: {text}");
        }
        if v["method"] == "Page.screencastFrame" {
            let sid = v["params"]["sessionId"].clone();
            let _ = send(&mut ws, "Page.screencastFrameAck", serde_json::json!({ "sessionId": sid }));
            if let Some(data) = v["params"]["data"].as_str() {
                if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let img = img.to_rgba8();
                        let (iw, ih) = img.dimensions();
                        slot.put(iw, ih, img.into_raw(), true);
                        last_frame = Instant::now();
                    }
                }
            }
        }
        let _ = &child;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_browser_renders_page() {
        if find_browser().is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("mlgrt-br-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let page = dir.join("p.html");
        std::fs::write(&page, "<html><body style='margin:0;background:rgb(255,0,0)'></body></html>").unwrap();
        let uid = 880_001;
        media::set_visibility([uid].into_iter().collect(), [uid].into_iter().collect());
        let cfg = BrowserCfg { uid, url: page.to_string_lossy().to_string(), width: 320, height: 180, ..Default::default() };
        let slot = Arc::new(SourceSlot::default());
        let stop = start(cfg, slot.clone()).unwrap();
        let t = Instant::now();
        let mut px = None;
        while t.elapsed() < Duration::from_secs(25) {
            if let Some(f) = slot.frame.lock().as_ref() {
                if f.w == 320 {
                    let mid = ((90 * 320 + 160) * 4) as usize;
                    px = Some([f.data[mid], f.data[mid + 1], f.data[mid + 2], f.data[mid + 3]]);
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        stop();
        let _ = std::fs::remove_dir_all(&dir);
        let p = px.unwrap_or_else(|| panic!("Browser lieferte kein Bild: {}", slot.status.lock()));
        assert!(p[0] > 200 && p[1] < 40 && p[2] < 40, "{p:?}");
    }
}
