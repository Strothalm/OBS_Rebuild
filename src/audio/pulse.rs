//! Linux: Systemton über PulseAudio/PipeWire („Monitor“ eines Ausgabegeräts) per ffmpeg.

use parking_lot::Mutex;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Monitor-Quellen der Ausgabegeräte (z. B. „alsa_output.pci-0000_00_1f.3.analog-stereo.monitor“).
pub fn monitors() -> Vec<String> {
    let Ok(o) = Command::new("pactl").args(["list", "short", "sources"]).stdin(Stdio::null()).stderr(Stdio::null()).output() else { return vec![] };
    String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.split('\t').nth(1).map(String::from)).filter(|n| n.ends_with(".monitor")).collect()
}

/// Startet die Aufnahme. `device = None` = Monitor des Standard-Ausgabegeräts.
pub fn start(device: Option<String>, stop: Arc<AtomicBool>, status: Arc<Mutex<String>>, mut push: impl FnMut(&[f32]) + Send + 'static) {
    std::thread::Builder::new()
        .name("pulse".into())
        .spawn(move || {
            let src = device.unwrap_or_else(|| "@DEFAULT_MONITOR@".into());
            while !stop.load(Ordering::Relaxed) {
                let Some(ff) = crate::sources::media::ffmpeg_path() else {
                    *status.lock() = "Desktop-Audio braucht ffmpeg (sudo apt install ffmpeg)".into();
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                };
                let child = Command::new(ff)
                    .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-fflags", "nobuffer", "-f", "pulse", "-i", &src, "-f", "f32le", "-ac", "2", "-ar", "48000", "pipe:1"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn();
                let Ok(mut child) = child else {
                    *status.lock() = "ffmpeg startet nicht".into();
                    std::thread::sleep(Duration::from_secs(3));
                    continue;
                };
                let mut out = child.stdout.take().unwrap();
                let mut buf = vec![0u8; 4800 * 4];
                let mut carry: Vec<u8> = vec![];
                let mut got = false;
                while !stop.load(Ordering::Relaxed) {
                    match out.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if !got {
                                status.lock().clear();
                                got = true;
                            }
                            carry.extend_from_slice(&buf[..n]);
                            let usable = carry.len() / 8 * 8;
                            let pcm: Vec<f32> = carry[..usable].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
                            carry.drain(..usable);
                            push(&pcm);
                        }
                    }
                }
                let _ = child.kill();
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    let _ = e.read_to_string(&mut err);
                }
                let _ = child.wait();
                if !stop.load(Ordering::Relaxed) {
                    let last = err.lines().last().unwrap_or("").trim().to_string();
                    *status.lock() = if last.is_empty() { "Desktop-Audio: keine Verbindung zu PulseAudio/PipeWire".into() } else { format!("Desktop-Audio: {last}") };
                    std::thread::sleep(Duration::from_secs(3));
                }
            }
        })
        .ok();
}
