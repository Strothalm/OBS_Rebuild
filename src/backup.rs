//! Sicherungsaufnahme der Superquelle: jedes Signal einzeln, wahlweise komplett (Bild + Ton),
//! nur Bild oder nur Ton. Zusätzlich lassen sich Tonspuren (z. B. Mikrofone) einzeln als WAV sichern.
//! Lange Aufnahmen werden in Teile aufgeteilt, damit bei einem Absturz höchstens ein Teil fehlt.

use crate::model::{BackupMode, Settings};
use crate::output::{FfmpegSink, Profile, Sink, SinkStatus, StatusRef, Target};
use crate::shared::Shared;
use crossbeam_channel::bounded;
use parking_lot::Mutex;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Job {
    pub name: String,
    pub what: String,
    pub status: StatusRef,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Backups {
    pub jobs: Mutex<Vec<Job>>,
}

impl Backups {
    pub fn running(&self) -> bool {
        !self.jobs.lock().is_empty()
    }
}

fn clean(name: &str) -> String {
    name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect()
}

/// Startet alle gewählten Sicherungen. Gibt die Zahl der gestarteten Aufnahmen zurück.
pub fn start_all(shared: &Arc<Shared>) -> Result<usize, String> {
    if shared.backups.running() {
        return Err("Sicherungsaufnahme läuft bereits".into());
    }
    let p = shared.project.read().clone();
    let dir = PathBuf::from(&p.settings.record_dir).join("Sicherung");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Sicherungsordner nicht verfügbar: {e}"))?;
    let stamp = crate::output::timestamp();
    let mut n = 0;
    for share in &p.settings.feeds.shares {
        let mode = share.backup;
        if mode == BackupMode::Off {
            continue;
        }
        let audio_feed = share.audio_track.and_then(|id| p.tracks.iter().find(|t| t.id == id)).map(|t| format!("Ton: {}", t.name));
        let base = dir.join(format!("{} {stamp}", clean(&share.name)));
        start_job(shared, &p.settings, share.name.clone(), Some(share.name.clone()), audio_feed, mode, base);
        n += 1;
    }
    for t in p.tracks.iter().filter(|t| p.settings.feeds.backup_tracks.contains(&t.id)) {
        let base = dir.join(format!("Ton {} {stamp}", clean(&t.name)));
        start_job(shared, &p.settings, t.name.clone(), None, Some(format!("Ton: {}", t.name)), BackupMode::AudioOnly, base);
        n += 1;
    }
    if n == 0 {
        return Err("Keine Signale für die Sicherung ausgewählt".into());
    }
    shared.log(format!("Sicherungsaufnahme gestartet: {n} Datei(en) in {}", dir.display()));
    Ok(n)
}

pub fn stop_all(shared: &Arc<Shared>) {
    for j in shared.backups.jobs.lock().drain(..) {
        j.stop.store(true, Ordering::Relaxed);
    }
}

fn start_job(shared: &Arc<Shared>, settings: &Settings, name: String, video_feed: Option<String>, audio_feed: Option<String>, mode: BackupMode, base: PathBuf) {
    let stop = Arc::new(AtomicBool::new(false));
    let status: StatusRef = Arc::new(Mutex::new(SinkStatus { running: true, started: Some(Instant::now()), target: base.display().to_string(), ..Default::default() }));
    let what = match mode {
        BackupMode::Full => "Bild + Ton",
        BackupMode::VideoOnly => "nur Bild",
        BackupMode::AudioOnly => "nur Ton",
        BackupMode::Off => "aus",
    }
    .to_string();
    shared.backups.jobs.lock().push(Job { name: name.clone(), what, status: status.clone(), stop: stop.clone() });
    let sh = shared.clone();
    let settings = settings.clone();
    std::thread::Builder::new()
        .name(format!("sicherung-{name}"))
        .spawn(move || {
            let r = run_job(&sh, &settings, video_feed, audio_feed, mode, &base, &stop, &status);
            let mut s = status.lock();
            if let Err(e) = r {
                s.error = Some(e.clone());
                sh.alerts.set(&format!("backup:{name}"), crate::watchdog::Level::Critical, format!("Sicherung „{name}“: {e}"));
            }
            s.running = false;
        })
        .ok();
}

#[allow(clippy::too_many_arguments)]
fn run_job(
    shared: &Arc<Shared>,
    settings: &Settings,
    video_feed: Option<String>,
    audio_feed: Option<String>,
    mode: BackupMode,
    base: &Path,
    stop: &AtomicBool,
    status: &StatusRef,
) -> Result<(), String> {
    let want_video = matches!(mode, BackupMode::Full | BackupMode::VideoOnly) && video_feed.is_some();
    let want_audio = matches!(mode, BackupMode::Full | BackupMode::AudioOnly) && audio_feed.is_some();
    if !want_video && !want_audio {
        return Err(if mode == BackupMode::AudioOnly { "Diesem Signal ist keine Tonspur zugeordnet".into() } else { "Nichts aufzunehmen".into() });
    }
    // Ton abonnieren (wie ein Zuschauer im Netz, aber im selben Programm).
    let audio_rx = if want_audio {
        let (tx, rx) = bounded::<Arc<Vec<u8>>>(400);
        shared.feeds.audio_subs.lock().entry(audio_feed.clone().unwrap()).or_default().push(tx);
        Some(rx)
    } else {
        None
    };
    let decode = |pkt: &[u8]| -> Vec<f32> {
        // Paketkopf (17 Bytes) überspringen.
        pkt.get(17..).unwrap_or(&[]).chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
    };

    if !want_video {
        // Nur Ton: WAV-Datei(en).
        let mut wav = WavSplit::new(base, settings.safety.split_minutes)?;
        let rx = audio_rx.unwrap();
        while !stop.load(Ordering::Relaxed) {
            if let Ok(pkt) = rx.recv_timeout(Duration::from_millis(200)) {
                wav.write(&decode(&pkt))?;
                status.lock().kbps = 1536.0;
            }
        }
        wav.finish()?;
        return Ok(());
    }

    let feed = video_feed.unwrap();
    let slot_of = || shared.feeds.slots.lock().get(&feed).cloned();
    let fps = settings.fps.clamp(10, 60);
    let frame_dur = Duration::from_secs_f64(1.0 / fps as f64);
    let mut part = 0u32;
    while !stop.load(Ordering::Relaxed) {
        // Auf das erste Bild warten, um die Größe zu kennen.
        let mut size = None;
        let t0 = Instant::now();
        while size.is_none() && !stop.load(Ordering::Relaxed) {
            if let Some(slot) = slot_of() {
                size = slot.frame.lock().as_ref().map(|f| (f.w & !1, f.h & !1));
            }
            if size.is_none() {
                if t0.elapsed() > Duration::from_secs(5) {
                    status.lock().error = Some("Warte auf Signal …".into());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let Some((w, h)) = size else { break };
        status.lock().error = None;
        part += 1;
        let path = if part == 1 { base.with_extension("mkv") } else { PathBuf::from(format!("{} ({part}).mkv", base.display())) };
        let mut cfg = settings.clone();
        cfg.out.rec_format = crate::model::RecFormat::Mkv;
        let mut profile = Profile::recording(&cfg);
        profile.size = Some((w, h));
        profile.with_audio = want_audio;
        let inner: StatusRef = Arc::new(Mutex::new(SinkStatus::default()));
        let mut sink = FfmpegSink::start(&cfg, Target::File(path.clone()), inner.clone(), profile)?;
        status.lock().target = path.display().to_string();
        let mut next = Instant::now();
        let mut last_seq = 0;
        let mut frame = vec![0u8; (w * h * 4) as usize];
        let start = Instant::now();
        let mut resized = false;
        while !stop.load(Ordering::Relaxed) {
            if !inner.lock().running {
                let e = inner.lock().error.clone().unwrap_or_else(|| "ffmpeg wurde beendet".into());
                return Err(e);
            }
            // Neuestes Bild holen (bei Aussetzern das letzte wiederholen, damit die Zeit stimmt).
            if let Some(slot) = slot_of() {
                let g = slot.frame.lock();
                if let Some(f) = g.as_ref() {
                    if (f.w & !1, f.h & !1) != (w, h) {
                        resized = true;
                    } else if f.seq != last_seq {
                        last_seq = f.seq;
                        // Zeilenweise kopieren (gerade Größe).
                        for y in 0..h as usize {
                            let src = y * f.w as usize * 4;
                            let dst = y * w as usize * 4;
                            frame[dst..dst + w as usize * 4].copy_from_slice(&f.data[src..src + w as usize * 4]);
                        }
                    }
                }
            }
            if resized {
                break; // Auflösung des Signals hat sich geändert: neue Datei
            }
            sink.video(&frame, w, h, start.elapsed());
            if let Some(rx) = &audio_rx {
                while let Ok(pkt) = rx.try_recv() {
                    sink.audio(&decode(&pkt));
                }
            }
            status.lock().kbps = inner.lock().kbps;
            next += frame_dur;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else if now - next > frame_dur * 10 {
                next = now;
            }
        }
        Box::new(sink).stop();
        if !resized {
            break;
        }
    }
    Ok(())
}

/// WAV-Schreiber (16 Bit, 48 kHz, Stereo) mit Aufteilung in Teile.
pub struct WavSplit {
    base: PathBuf,
    split_frames: u64,
    part: u32,
    file: Option<std::fs::File>,
    frames: u64,
}

impl WavSplit {
    pub fn new(base: &Path, split_minutes: u32) -> Result<Self, String> {
        let mut w = Self { base: base.to_path_buf(), split_frames: split_minutes as u64 * 60 * 48_000, part: 0, file: None, frames: 0 };
        w.open_next()?;
        Ok(w)
    }

    fn open_next(&mut self) -> Result<(), String> {
        self.close()?;
        self.part += 1;
        let path = if self.split_frames > 0 { PathBuf::from(format!("{} {:03}.wav", self.base.display(), self.part)) } else { self.base.with_extension("wav") };
        let mut f = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        f.write_all(&header(0)).map_err(|e| e.to_string())?;
        self.file = Some(f);
        self.frames = 0;
        Ok(())
    }

    pub fn write(&mut self, pcm: &[f32]) -> Result<(), String> {
        if self.split_frames > 0 && self.frames >= self.split_frames {
            self.open_next()?;
        }
        let Some(f) = self.file.as_mut() else { return Ok(()) };
        let mut bytes = Vec::with_capacity(pcm.len() * 2);
        for s in pcm {
            bytes.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
        f.write_all(&bytes).map_err(|e| format!("Schreiben fehlgeschlagen: {e}"))?;
        self.frames += (pcm.len() / 2) as u64;
        // Kopf regelmäßig aktualisieren, damit die Datei auch nach einem Absturz lesbar ist.
        if self.frames % (48_000 * 5) < (pcm.len() / 2) as u64 {
            self.update_header()?;
        }
        Ok(())
    }

    fn update_header(&mut self) -> Result<(), String> {
        if let Some(f) = self.file.as_mut() {
            let pos = f.stream_position().map_err(|e| e.to_string())?;
            f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
            f.write_all(&header(self.frames * 4)).map_err(|e| e.to_string())?;
            f.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), String> {
        self.update_header()?;
        if let Some(f) = self.file.take() {
            let _ = f.sync_all();
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<(), String> {
        self.close()
    }
}

fn header(data_len: u64) -> Vec<u8> {
    let data_len = data_len.min(u32::MAX as u64 - 36) as u32;
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + data_len).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes()); // PCM
    h.extend_from_slice(&2u16.to_le_bytes()); // Stereo
    h.extend_from_slice(&48_000u32.to_le_bytes());
    h.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
    h.extend_from_slice(&4u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data_len.to_le_bytes());
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_is_valid_and_splits() {
        let dir = std::env::temp_dir().join(format!("mlgrt-wav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("Test");
        let mut w = WavSplit::new(&base, 0).unwrap();
        w.split_frames = 48_000; // für den Test: 1 s pro Teil
        for _ in 0..150 {
            w.write(&[0.25; 960]).unwrap(); // 1,5 s
        }
        w.finish().unwrap();
        let first = std::fs::read(format!("{}.wav", base.display())).unwrap();
        assert_eq!(&first[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(first[40..44].try_into().unwrap()) as usize, first.len() - 44);
        assert!(std::fs::read_dir(&dir).unwrap().count() >= 2, "sollte in Teile aufgeteilt sein");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
