//! Audio: Eingänge und Systemton aufnehmen, pro Spur Effekte anwenden, mischen,
//! Pegel und Spektrum messen, mithören und an die Ausgaben weitergeben.

pub mod app_capture;
#[cfg(not(windows))]
pub mod pulse;
pub mod dsp;

use crate::model::{Track, TrackKind};
use crate::shared::{Meter, Shared};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BLOCK: usize = 480; // 10 ms bei 48 kHz
const OUT_RATE: f64 = 48_000.0;

/// Ringpuffer mit linearer Umrechnung der Abtastrate auf Stereo.
struct Ring {
    out: VecDeque<f32>,
    step: f64,
    t: f64,
    prev: [f32; 2],
    primed: bool,
    max: usize,
}

impl Ring {
    fn new(src_rate: f64, dst_rate: f64, max_ms: f64) -> Self {
        Self {
            out: VecDeque::new(),
            step: 1.0,
            t: 0.0,
            prev: [0.0; 2],
            primed: false,
            max: (dst_rate * max_ms / 1000.0) as usize * 2,
        }
        .with_rates(src_rate, dst_rate)
    }

    fn with_rates(mut self, src: f64, dst: f64) -> Self {
        // Abstand zweier Ausgabewerte in Eingabe-Frames.
        self.step = src / dst;
        self
    }

    fn push_frame(&mut self, cur: [f32; 2]) {
        // Ausgabewerte zwischen vorherigem und aktuellem Eingabe-Frame erzeugen.
        while self.t < 1.0 {
            let t = self.t as f32;
            self.out.push_back(self.prev[0] + (cur[0] - self.prev[0]) * t);
            self.out.push_back(self.prev[1] + (cur[1] - self.prev[1]) * t);
            self.t += self.step;
        }
        self.t -= 1.0;
        self.prev = cur;
        while self.out.len() > self.max {
            self.out.pop_front();
        }
    }

    fn push_interleaved(&mut self, data: &[f32], channels: usize) {
        let ch = channels.max(1);
        for fr in data.chunks_exact(ch) {
            let l = fr[0];
            let r = if ch > 1 { fr[1] } else { fr[0] };
            self.push_frame([l, r]);
        }
    }

    /// Holt `n` Stereo-Frames. Fehlende Werte werden mit Stille aufgefüllt.
    fn pull(&mut self, dst: &mut [f32]) {
        let need = dst.len();
        if !self.primed {
            if self.out.len() >= need * 2 {
                self.primed = true;
            } else {
                dst.fill(0.0);
                return;
            }
        }
        // Zu viel Vorlauf (Uhren laufen auseinander): abbauen, damit die Latenz klein bleibt.
        let high = need * 8;
        while self.out.len() > high {
            self.out.pop_front();
        }
        if self.out.len() < need {
            self.primed = false;
        }
        for d in dst.iter_mut() {
            *d = self.out.pop_front().unwrap_or(0.0);
        }
    }
}

pub fn list_input_devices() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices().map(|d| d.map(|d| d.to_string()).collect()).unwrap_or_default()
}

/// Geräte für Desktop-Audio: unter Windows die Ausgabegeräte (Loopback), unter Linux deren Monitore.
pub fn list_desktop_devices() -> Vec<String> {
    #[cfg(windows)]
    {
        list_output_devices()
    }
    #[cfg(not(windows))]
    {
        pulse::monitors()
    }
}

pub fn list_output_devices() -> Vec<String> {
    let host = cpal::default_host();
    host.output_devices().map(|d| d.map(|d| d.to_string()).collect()).unwrap_or_default()
}

fn find_device(host: &cpal::Host, name: &Option<String>, output: bool) -> Option<cpal::Device> {
    match name {
        None => {
            if output {
                host.default_output_device()
            } else {
                host.default_input_device()
            }
        }
        Some(n) => {
            let mut devs: Box<dyn Iterator<Item = cpal::Device>> = if output {
                Box::new(host.output_devices().ok()?)
            } else {
                Box::new(host.input_devices().ok()?)
            };
            devs.find(|d| d.to_string() == *n)
        }
    }
}

fn build_input(host: &cpal::Host, kind: &TrackKind, ring: Arc<Mutex<Ring>>) -> Result<cpal::Stream, String> {
    let (dev, cfg) = match kind {
        TrackKind::Input { device } => {
            let d = find_device(host, device, false).ok_or("Eingabegerät nicht gefunden")?;
            let c = d.default_input_config().map_err(|e| e.to_string())?;
            (d, c)
        }
        TrackKind::Desktop { device } => {
            // Unter Windows schaltet cpal bei einem Ausgabegerät automatisch auf Loopback.
            let d = find_device(host, device, true).ok_or("Ausgabegerät nicht gefunden")?;
            let c = d.default_output_config().map_err(|e| e.to_string())?;
            (d, c)
        }
        TrackKind::Network { .. } => return Err("Netzwerk-Ton wird gesondert gestartet".into()),
        TrackKind::Media { .. } => return Err("Medien-Ton kommt von der Medienquelle".into()),
        TrackKind::App { .. } => return Err("Anwendungs-Ton wird gesondert gestartet".into()),
    };
    let channels = cfg.channels() as usize;
    let rate = cfg.sample_rate() as f64;
    *ring.lock() = Ring::new(rate, OUT_RATE, 200.0);
    let config: cpal::StreamConfig = cfg.config();
    let err = |e| eprintln!("[klarsicht] Audio-Fehler: {e}");
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => {
            let ring = ring.clone();
            dev.build_input_stream::<f32, _, _>(config, move |d, _| ring.lock().push_interleaved(d, channels), err, None)
        }
        cpal::SampleFormat::I16 => {
            let ring = ring.clone();
            let mut tmp = Vec::new();
            dev.build_input_stream::<i16, _, _>(
                config,
                move |d, _| {
                    tmp.clear();
                    tmp.extend(d.iter().map(|s| *s as f32 / 32768.0));
                    ring.lock().push_interleaved(&tmp, channels)
                },
                err,
                None,
            )
        }
        cpal::SampleFormat::I32 => {
            let ring = ring.clone();
            let mut tmp = Vec::new();
            dev.build_input_stream::<i32, _, _>(
                config,
                move |d, _| {
                    tmp.clear();
                    tmp.extend(d.iter().map(|s| *s as f32 / 2_147_483_648.0));
                    ring.lock().push_interleaved(&tmp, channels)
                },
                err,
                None,
            )
        }
        cpal::SampleFormat::U16 => {
            let ring = ring.clone();
            let mut tmp = Vec::new();
            dev.build_input_stream::<u16, _, _>(
                config,
                move |d, _| {
                    tmp.clear();
                    tmp.extend(d.iter().map(|s| (*s as f32 - 32768.0) / 32768.0));
                    ring.lock().push_interleaved(&tmp, channels)
                },
                err,
                None,
            )
        }
        f => return Err(format!("Format {f:?} wird nicht unterstützt")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

fn build_monitor(host: &cpal::Host, ring: Arc<Mutex<Ring>>) -> Result<cpal::Stream, String> {
    let dev = host.default_output_device().ok_or("Kein Ausgabegerät")?;
    let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
    let channels = cfg.channels() as usize;
    *ring.lock() = Ring::new(OUT_RATE, cfg.sample_rate() as f64, 150.0);
    let config = cfg.config();
    let mut tmp: Vec<f32> = Vec::new();
    let err = |e| eprintln!("[klarsicht] Mithören: {e}");
    let mut fill = move |out: &mut [f32]| {
        let frames = out.len() / channels.max(1);
        tmp.resize(frames * 2, 0.0);
        ring.lock().pull(&mut tmp);
        for (i, fr) in out.chunks_exact_mut(channels.max(1)).enumerate() {
            for (c, s) in fr.iter_mut().enumerate() {
                *s = if c < 2 { tmp[i * 2 + c] } else { 0.0 };
            }
        }
    };
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => dev.build_output_stream::<f32, _, _>(config, move |d, _| fill(d), err, None),
        cpal::SampleFormat::I16 => {
            let mut f32buf = Vec::new();
            dev.build_output_stream::<i16, _, _>(
                config,
                move |d, _| {
                    f32buf.resize(d.len(), 0.0);
                    fill(&mut f32buf);
                    for (o, s) in d.iter_mut().zip(f32buf.iter()) {
                        *o = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                    }
                },
                err,
                None,
            )
        }
        f => return Err(format!("Format {f:?} wird nicht unterstützt")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

struct Input {
    kind: TrackKind,
    ring: Arc<Mutex<Ring>>,
    _stream: Option<cpal::Stream>,
    retry_at: Option<Instant>,
    /// Netzwerk-Ton: Stopp-Signal und Zustand der Verbindung.
    net: Option<(Arc<std::sync::atomic::AtomicBool>, Arc<Mutex<String>>)>,
}

impl Drop for Input {
    fn drop(&mut self) {
        if let Some((stop, _)) = &self.net {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

pub fn spawn(shared: Arc<Shared>) {
    std::thread::Builder::new().name("audio".into()).spawn(move || run(shared)).expect("Audio-Thread");
}

fn run(shared: Arc<Shared>) {
    let host = cpal::default_host();
    let mut inputs: HashMap<u64, Input> = HashMap::new();
    let mut dsps: HashMap<u64, dsp::TrackDsp> = HashMap::new();
    let mut extras: HashMap<u64, dsp::TrackExtra> = HashMap::new();
    // Push-to-talk/-mute: wann die Taste zuletzt gedrückt war.
    let mut ptt_last: Option<Instant> = None;
    // Spitzenpegel je Spur (für Ducking anderer Spuren).
    let mut peaks: HashMap<u64, f32> = HashMap::new();
    let mut ptm_last: Option<Instant> = None;
    let mut limiter = dsp::Limiter::new();
    // Aufnahmespuren 1–6 (wie in OBS) mit eigenem Begrenzer.
    let mut track_mix: Vec<Vec<f32>> = vec![vec![0f32; BLOCK * 2]; 6];
    let mut track_lim: Vec<dsp::Limiter> = (0..6).map(|_| dsp::Limiter::new()).collect();
    let monitor_ring = Arc::new(Mutex::new(Ring::new(OUT_RATE, OUT_RATE, 150.0)));
    let mut monitor_stream: Option<cpal::Stream> = None;
    let mut master = vec![0f32; BLOCK * 2];
    let mut buf = vec![0f32; BLOCK * 2];
    let mut mon = vec![0f32; BLOCK * 2];
    let mut spec_hist: VecDeque<f32> = VecDeque::with_capacity(4096);
    let mut fft_planner = rustfft::FftPlanner::<f32>::new();
    let fft = fft_planner.plan_fft_forward(2048);
    let mut tick: u64 = 0;
    let start = Instant::now();

    loop {
        let (tracks, rec_sel): (Vec<Track>, Vec<usize>) = {
            let p = shared.project.read();
            (p.tracks.clone(), crate::output::rec_track_list(&p.settings))
        };
        for m in track_mix.iter_mut() {
            m.fill(0.0);
        }
        let spec_track = shared.audio.lock().spectrum_track;

        // Eingänge an die Spurliste anpassen.
        inputs.retain(|id, inp| tracks.iter().any(|t| t.id == *id && t.kind == inp.kind));
        dsps.retain(|id, _| tracks.iter().any(|t| t.id == *id));
        extras.retain(|id, _| tracks.iter().any(|t| t.id == *id));
        for t in &tracks {
            let entry = inputs.entry(t.id).or_insert_with(|| Input {
                kind: t.kind.clone(),
                ring: Arc::new(Mutex::new(Ring::new(OUT_RATE, OUT_RATE, 200.0))),
                _stream: None,
                retry_at: Some(Instant::now()),
                net: None,
            });
            if matches!(t.kind, TrackKind::Media { .. }) {
                continue;
            }
            // Linux: Desktop-Audio über PulseAudio/PipeWire (ALSA kennt kein Loopback).
            #[cfg(not(windows))]
            if let TrackKind::Desktop { device } = &t.kind {
                if entry.net.is_none() {
                    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let status = Arc::new(Mutex::new(String::new()));
                    *entry.ring.lock() = Ring::new(OUT_RATE, OUT_RATE, 250.0);
                    let ring = entry.ring.clone();
                    pulse::start(device.clone(), stop.clone(), status.clone(), move |pcm| ring.lock().push_interleaved(pcm, 2));
                    entry.net = Some((stop, status));
                }
                if let Some((_, status)) = &entry.net {
                    let msg = status.lock().clone();
                    let mut a = shared.audio.lock();
                    if msg.is_empty() {
                        a.device_errors.remove(&t.id);
                    } else {
                        a.device_errors.insert(t.id, msg);
                    }
                }
                continue;
            }
            if let TrackKind::App { exe } = &t.kind {
                if entry.net.is_none() {
                    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let status = Arc::new(Mutex::new(String::new()));
                    *entry.ring.lock() = Ring::new(OUT_RATE, OUT_RATE, 250.0);
                    let ring = entry.ring.clone();
                    app_capture::start(exe.clone(), stop.clone(), status.clone(), move |pcm| ring.lock().push_interleaved(pcm, 2));
                    entry.net = Some((stop, status));
                }
                if let Some((_, status)) = &entry.net {
                    let msg = status.lock().clone();
                    let mut a = shared.audio.lock();
                    if msg.is_empty() {
                        a.device_errors.remove(&t.id);
                    } else {
                        a.device_errors.insert(t.id, msg);
                    }
                }
                continue;
            }
            if let TrackKind::Network { host, feed, code } = &t.kind {
                if entry.net.is_none() {
                    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let status = Arc::new(Mutex::new(String::new()));
                    *entry.ring.lock() = Ring::new(OUT_RATE, OUT_RATE, 250.0);
                    let ring = entry.ring.clone();
                    crate::feeds::start_audio(host.clone(), feed.clone(), code.clone(), stop.clone(), status.clone(), move |pcm| {
                        ring.lock().push_interleaved(pcm, 2)
                    });
                    entry.net = Some((stop, status));
                }
                if let Some((_, status)) = &entry.net {
                    let msg = status.lock().clone();
                    let mut a = shared.audio.lock();
                    if msg.is_empty() {
                        a.device_errors.remove(&t.id);
                    } else {
                        a.device_errors.insert(t.id, msg);
                    }
                }
                continue;
            }
            if entry._stream.is_none() && entry.retry_at.is_some_and(|r| Instant::now() >= r) {
                match build_input(&host, &t.kind, entry.ring.clone()) {
                    Ok(s) => {
                        entry._stream = Some(s);
                        entry.retry_at = None;
                        shared.audio.lock().device_errors.remove(&t.id);
                    }
                    Err(e) => {
                        entry.retry_at = Some(Instant::now() + Duration::from_secs(5));
                        shared.audio.lock().device_errors.insert(t.id, e);
                    }
                }
            }
        }
        let want_monitor = tracks.iter().any(|t| t.monitor || t.monitor_only);
        if want_monitor && monitor_stream.is_none() && tick % 100 == 0 {
            match build_monitor(&host, monitor_ring.clone()) {
                Ok(s) => monitor_stream = Some(s),
                Err(e) => shared.log(format!("Mithören nicht möglich: {e}")),
            }
        } else if !want_monitor && monitor_stream.is_some() {
            monitor_stream = None;
        }

        // Welche Ton-Feeds hört gerade jemand im Netzwerk?
        let audio_feeds = shared.feeds.audio_wanted();
        // Mischen.
        master.fill(0.0);
        mon.fill(0.0);
        let mut meters: HashMap<u64, Meter> = HashMap::new();
        let now = Instant::now();
        if shared.ptt_down.load(std::sync::atomic::Ordering::Relaxed) {
            ptt_last = Some(now);
        }
        if shared.ptm_down.load(std::sync::atomic::Ordering::Relaxed) {
            ptm_last = Some(now);
        }
        for t in &tracks {
            let Some(inp) = inputs.get(&t.id) else { continue };
            match &t.kind {
                TrackKind::Media { uid } => crate::sources::media::pull_audio(*uid, &mut buf),
                _ => inp.ring.lock().pull(&mut buf),
            }
            let ex = extras.entry(t.id).or_insert_with(dsp::TrackExtra::new);
            ex.pre(&t.fx, &mut buf);
            let dsp = dsps.entry(t.id).or_insert_with(dsp::TrackDsp::new);
            dsp.process(&t.fx, &mut buf);
            ex.dynamics(&t.fx, &mut buf);
            if t.fx.duck.enabled {
                let key = t.fx.duck.source.and_then(|id| peaks.get(&id).copied()).unwrap_or(0.0);
                ex.duck(&t.fx, key, &mut buf);
            }
            // Audioquelle einer Szene: nur hörbar, wenn die Szene live ist.
            let scene_live = t.source_uid.is_none_or(crate::sources::media::is_active);
            let hold = Duration::from_millis(t.ptt_delay_ms as u64);
            let ptt_ok = !t.push_to_talk || ptt_last.is_some_and(|l| now.duration_since(l) <= hold);
            let ptm_ok = !t.push_to_mute || !ptm_last.is_some_and(|l| now.duration_since(l) <= hold);
            let gain = if t.muted || !scene_live || !ptt_ok || !ptm_ok { 0.0 } else { 10f32.powf(t.volume_db / 20.0) };
            let mut m = Meter { gain_reduction_db: dsp.gain_reduction_db, ..Default::default() };
            for fr in buf.chunks_exact_mut(2) {
                fr[0] *= gain;
                fr[1] *= gain;
                m.peak[0] = m.peak[0].max(fr[0].abs());
                m.peak[1] = m.peak[1].max(fr[1].abs());
                m.rms[0] += fr[0] * fr[0];
                m.rms[1] += fr[1] * fr[1];
            }
            m.rms[0] = (m.rms[0] / BLOCK as f32).sqrt();
            m.rms[1] = (m.rms[1] / BLOCK as f32).sqrt();
            peaks.insert(t.id, m.peak[0].max(m.peak[1]));
            meters.insert(t.id, m);
            ex.place(t.mono, t.balance, t.sync_ms, &mut buf);
            if !t.monitor_only {
                for (o, s) in master.iter_mut().zip(buf.iter()) {
                    *o += *s;
                }
                for &k in &rec_sel {
                    if t.rec_tracks & (1 << k) != 0 {
                        for (o, s) in track_mix[k].iter_mut().zip(buf.iter()) {
                            *o += *s;
                        }
                    }
                }
            }
            if t.monitor || t.monitor_only {
                for (o, s) in mon.iter_mut().zip(buf.iter()) {
                    *o += *s;
                }
            }
            if !audio_feeds.is_empty() {
                let name = format!("Ton: {}", t.name);
                if audio_feeds.contains(&name) {
                    shared.feeds.push_audio(&name, &buf);
                }
            }
            if t.id == spec_track {
                for fr in buf.chunks_exact(2) {
                    spec_hist.push_back((fr[0] + fr[1]) * 0.5);
                }
            }
        }
        limiter.process(&mut master);
        if monitor_stream.is_some() {
            monitor_ring.lock().push_interleaved(&mon, 2);
        }
        let mut mm = Meter::default();
        for fr in master.chunks_exact(2) {
            mm.peak[0] = mm.peak[0].max(fr[0].abs());
            mm.peak[1] = mm.peak[1].max(fr[1].abs());
        }
        for &k in &rec_sel {
            track_lim[k].process(&mut track_mix[k]);
        }
        shared.outputs.lock().push_audio_tracks(&master, &track_mix, &rec_sel);
        if audio_feeds.iter().any(|f| f == crate::feeds::PROGRAM_AUDIO) {
            shared.feeds.push_audio(crate::feeds::PROGRAM_AUDIO, &master);
        }

        while spec_hist.len() > 2048 {
            spec_hist.pop_front();
        }
        let spectrum = if tick % 3 == 0 && spec_hist.len() == 2048 { Some(compute_spectrum(&spec_hist, fft.as_ref())) } else { None };
        {
            let mut a = shared.audio.lock();
            // Pegel weich abfallen lassen, damit die Anzeige ruhig bleibt.
            for (id, m) in meters {
                let old = a.meters.get(&id).copied().unwrap_or_default();
                let mut n = m;
                for c in 0..2 {
                    n.peak[c] = m.peak[c].max(old.peak[c] * 0.88);
                    n.rms[c] = m.rms[c].max(old.rms[c] * 0.9);
                }
                a.meters.insert(id, n);
            }
            a.meters.retain(|id, _| tracks.iter().any(|t| t.id == *id));
            let old = a.master;
            for c in 0..2 {
                mm.peak[c] = mm.peak[c].max(old.peak[c] * 0.88);
            }
            a.master = mm;
            if let Some(s) = spectrum {
                if a.spectrum.len() != s.len() {
                    a.spectrum = s;
                } else {
                    for (o, n) in a.spectrum.iter_mut().zip(s) {
                        *o = n.max(*o - 2.5);
                    }
                }
            }
            if !tracks.iter().any(|t| t.id == spec_track) {
                spec_hist.clear();
            }
        }

        tick += 1;
        let next = start + Duration::from_millis(tick * 10);
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        }
    }
}

pub const SPECTRUM_BANDS: usize = 56;

fn compute_spectrum(hist: &VecDeque<f32>, fft: &dyn rustfft::Fft<f32>) -> Vec<f32> {
    use rustfft::num_complex::Complex;
    let n = hist.len();
    let mut data: Vec<Complex<f32>> = hist
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (n - 1) as f32).cos();
            Complex::new(s * w, 0.0)
        })
        .collect();
    fft.process(&mut data);
    let bin_hz = OUT_RATE as f32 / n as f32;
    let (lo, hi) = (30f32, 18_000f32);
    (0..SPECTRUM_BANDS)
        .map(|b| {
            let f0 = lo * (hi / lo).powf(b as f32 / SPECTRUM_BANDS as f32);
            let f1 = lo * (hi / lo).powf((b + 1) as f32 / SPECTRUM_BANDS as f32);
            let i0 = (f0 / bin_hz).floor() as usize;
            let i1 = ((f1 / bin_hz).ceil() as usize).max(i0 + 1).min(n / 2);
            let mut p: f32 = 0.0;
            for c in &data[i0.min(n / 2 - 1)..i1] {
                p = p.max(c.norm());
            }
            20.0 * (p * 4.0 / n as f32).max(1e-7).log10()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_resamples_44k_to_48k() {
        let mut r = Ring::new(44_100.0, 48_000.0, 1000.0);
        let input: Vec<f32> = (0..4410).flat_map(|_| [0.5, -0.5]).collect();
        r.push_interleaved(&input, 2);
        let frames = r.out.len() / 2;
        assert!((4790..=4810).contains(&frames), "{frames}");
    }

    #[test]
    fn ring_mono_to_stereo() {
        let mut r = Ring::new(48_000.0, 48_000.0, 1000.0);
        r.push_interleaved(&[0.25; 2000], 1);
        let mut out = vec![0.0; 960];
        r.pull(&mut out);
        assert!(out[200..].iter().all(|v| (*v - 0.25).abs() < 1e-6));
    }
}
