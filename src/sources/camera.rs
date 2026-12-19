//! Kameras und Capture-Sticks über ffmpeg (DirectShow unter Windows, wie OBS).
//! Wird genutzt, wenn Media Foundation ein Gerät nicht findet oder nicht öffnen kann –
//! viele HDMI-Sticks und manche Webcams melden sich nur über DirectShow.

use crate::shared::SourceSlot;
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Geräte aus der Ausgabe von `ffmpeg -list_devices true -f dshow -i dummy`: (Video, Audio).
pub fn parse_dshow_list(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut v, mut a) = (vec![], vec![]);
    let mut section_audio = false;
    for line in text.lines() {
        // Ältere ffmpeg-Versionen: Überschriften statt „(video)“/„(audio)“.
        if line.contains("DirectShow video devices") {
            section_audio = false;
        } else if line.contains("DirectShow audio devices") {
            section_audio = true;
        }
        if line.contains("Alternative name") {
            continue;
        }
        let Some(start) = line.find('"') else { continue };
        let Some(len) = line[start + 1..].find('"') else { continue };
        let name = line[start + 1..start + 1 + len].to_string();
        if name.is_empty() {
            continue;
        }
        let is_audio = if line.contains("(audio)") {
            true
        } else if line.contains("(video)") {
            false
        } else {
            section_audio
        };
        let list = if is_audio { &mut a } else { &mut v };
        if !list.contains(&name) {
            list.push(name);
        }
    }
    (v, a)
}

/// Kameras laut DirectShow (leer, wenn kein ffmpeg oder kein Windows).
pub fn dshow_devices() -> (Vec<String>, Vec<String>) {
    if !cfg!(windows) {
        return (vec![], vec![]);
    }
    let Some(ff) = super::media::ffmpeg_path() else { return (vec![], vec![]) };
    let mut c = Command::new(ff);
    c.args(["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    crate::output::no_window(&mut c);
    match c.output() {
        Ok(o) => parse_dshow_list(&String::from_utf8_lossy(&o.stderr)),
        Err(_) => (vec![], vec![]),
    }
}

/// Eingabe-Argumente für eine DirectShow-Kamera.
pub fn dshow_input(name: &str, res: Option<(u32, u32)>, fps: u32) -> Vec<String> {
    let mut a: Vec<String> = vec!["-f".into(), "dshow".into(), "-rtbufsize".into(), "256M".into()];
    if let Some((w, h)) = res {
        a.extend(["-video_size".into(), format!("{w}x{h}")]);
    }
    if fps > 0 {
        a.extend(["-framerate".into(), fps.to_string()]);
    }
    a.extend(["-i".into(), format!("video={name}")]);
    a
}

/// Liest Bilder von ffmpeg (beliebige Eingabe) und legt sie in die Ablage, bis `stop` gesetzt ist.
/// Fehler landen im Status, danach wird neu versucht.
pub fn run_ffmpeg_capture(input: Vec<String>, slot: Arc<SourceSlot>, stop: Arc<AtomicBool>, label: String) {
    while !stop.load(Ordering::Relaxed) {
        let Some(ff) = super::media::ffmpeg_path() else {
            slot.set_status("Kamera: ffmpeg fehlt (ffmpeg.exe neben die App legen)");
            std::thread::sleep(Duration::from_secs(2));
            continue;
        };
        if std::env::var("MLGRT_DEBUG").is_ok() {
            eprintln!("[mlgrt] Aufnahme {label}: ffmpeg {}", input.join(" "));
        }
        let mut c = Command::new(ff);
        c.args(["-hide_banner", "-nostdin", "-loglevel", "info"]).args(&input).args(["-an", "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"]);
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        crate::output::no_window(&mut c);
        let mut child = match c.spawn() {
            Ok(ch) => ch,
            Err(e) => {
                slot.set_status(format!("Kamera: ffmpeg startet nicht: {e}"));
                std::thread::sleep(Duration::from_secs(3));
                continue;
            }
        };
        let (tx, rx) = std::sync::mpsc::channel::<(u32, u32)>();
        let last = Arc::new(parking_lot::Mutex::new(String::new()));
        if let Some(err) = child.stderr.take() {
            let last = last.clone();
            std::thread::spawn(move || {
                let mut out = false;
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    if line.starts_with("Output #0") {
                        out = true;
                    }
                    if out && line.contains("Video: rawvideo") {
                        if let Some(sz) = super::media::parse_size(&line) {
                            let _ = tx.send(sz);
                        }
                    }
                    let l = line.trim();
                    if !l.is_empty() && !l.starts_with("frame=") {
                        *last.lock() = l.to_string();
                    }
                }
            });
        }
        let mut out = child.stdout.take().unwrap();
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok((w, h)) => {
                if std::env::var("MLGRT_DEBUG").is_ok() {
                    eprintln!("[mlgrt] Aufnahme {label}: Bilder {w}x{h}");
                }
                slot.set_status("");
                let mut buf = vec![0u8; (w * h * 4) as usize];
                while !stop.load(Ordering::Relaxed) {
                    if out.read_exact(&mut buf).is_err() {
                        break;
                    }
                    slot.put_with(w, h, false, |d| {
                        d.clear();
                        d.extend_from_slice(&buf);
                    });
                }
            }
            Err(_) => {}
        }
        let _ = child.kill();
        let _ = child.wait();
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let msg = last.lock().clone();
        if std::env::var("MLGRT_DEBUG").is_ok() {
            eprintln!("[mlgrt] Aufnahme {label} beendet: {msg}");
        }
        // Häufigster Grund: ein anderes Programm (OBS, Teams, Zoom …) benutzt die Kamera gerade.
        slot.set_status(if msg.contains("I/O error") || msg.contains("Could not run graph") || msg.contains("busy") {
            format!("{label}: wird gerade von einem anderen Programm benutzt (z. B. OBS, Teams). Dort schließen.")
        } else if msg.is_empty() {
            format!("{label}: kein Bild")
        } else {
            format!("{label}: {msg}")
        });
        std::thread::sleep(Duration::from_secs(3));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_new_and_old_dshow_lists() {
        let new = r#"[dshow @ 0000] "Integrated Camera" (video)
[dshow @ 0000]   Alternative name "@device_pnp_\\?\usb#vid_1"
[dshow @ 0000] "USB3 Video" (video)
[dshow @ 0000] "Mikrofon (Realtek(R) Audio)" (audio)
[dshow @ 0000]   Alternative name "@device_cm_{33D9}"
dummy: Immediate exit requested"#;
        let (v, a) = parse_dshow_list(new);
        assert_eq!(v, vec!["Integrated Camera", "USB3 Video"]);
        assert_eq!(a, vec!["Mikrofon (Realtek(R) Audio)"]);
        let old = "[dshow @ 1] DirectShow video devices\n[dshow @ 1]  \"HD Pro Webcam C920\"\n[dshow @ 1] DirectShow audio devices\n[dshow @ 1]  \"Mikrofon (HD Pro Webcam C920)\"\n";
        let (v, a) = parse_dshow_list(old);
        assert_eq!(v, vec!["HD Pro Webcam C920"]);
        assert_eq!(a, vec!["Mikrofon (HD Pro Webcam C920)"]);
    }

    #[test]
    fn ffmpeg_capture_delivers_frames() {
        if Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {
            return;
        }
        super::super::media::set_ffmpeg(Some("ffmpeg".into()));
        let slot = Arc::new(SourceSlot::default());
        let stop = Arc::new(AtomicBool::new(false));
        let (s2, st2) = (slot.clone(), stop.clone());
        // Testbild statt Kamera: derselbe Weg wie bei DirectShow.
        let input = vec!["-re".into(), "-f".into(), "lavfi".into(), "-i".into(), "testsrc=size=320x240:rate=30".into()];
        std::thread::spawn(move || run_ffmpeg_capture(input, s2, st2, "Test".into()));
        let t = std::time::Instant::now();
        let mut got = None;
        while t.elapsed() < Duration::from_secs(8) {
            if let Some(f) = slot.frame.lock().as_ref() {
                got = Some((f.w, f.h));
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        stop.store(true, Ordering::Relaxed);
        assert_eq!(got, Some((320, 240)));
    }
}
