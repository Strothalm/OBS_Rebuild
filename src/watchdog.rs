//! Wächter für den Dauerbetrieb: erkennt Signalausfälle, schaltet auf den Fehlerscreen,
//! warnt bei wenig Speicherplatz, Akkubetrieb, ausgelassenen Bildern, stummen Mikrofonen und
//! abgebrochenen Streams, verbindet Streams neu und teilt lange Aufnahmen auf.
//! Warnungen erscheinen gut sichtbar in der Oberfläche und werden mit Tönen gemeldet.

use crate::model::{SourceKind, TrackKind};
use crate::shared::Shared;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Info,
    Warn,
    Critical,
}

#[derive(Clone, Debug)]
pub struct Alert {
    pub key: String,
    pub level: Level,
    pub text: String,
    pub since: Instant,
    pub acknowledged: bool,
}

#[derive(Default)]
pub struct Alerts {
    pub list: Mutex<Vec<Alert>>,
    /// Ein neuer Ton soll gespielt werden.
    beep: Mutex<VecDeque<Level>>,
}

impl Alerts {
    /// Setzt eine Warnung. Neue Warnungen ab Stufe „Warn“ lösen einen Ton aus.
    pub fn set(&self, key: &str, level: Level, text: impl Into<String>) {
        let text = text.into();
        let mut l = self.list.lock();
        match l.iter_mut().find(|a| a.key == key) {
            Some(a) => {
                if a.level < level {
                    a.level = level;
                    a.acknowledged = false;
                    if level >= Level::Warn {
                        self.beep.lock().push_back(level);
                    }
                }
                a.text = text;
            }
            None => {
                l.push(Alert { key: key.into(), level, text, since: Instant::now(), acknowledged: false });
                if level >= Level::Warn {
                    self.beep.lock().push_back(level);
                }
            }
        }
    }

    pub fn clear(&self, key: &str) {
        self.list.lock().retain(|a| a.key != key);
    }

    pub fn clear_prefix(&self, prefix: &str, keep: &[String]) {
        self.list.lock().retain(|a| !a.key.starts_with(prefix) || keep.contains(&a.key));
    }

    pub fn acknowledge_all(&self) {
        for a in self.list.lock().iter_mut() {
            a.acknowledged = true;
        }
    }

    pub fn snapshot(&self) -> Vec<Alert> {
        let mut v = self.list.lock().clone();
        v.sort_by(|a, b| b.level.cmp(&a.level).then(a.since.cmp(&b.since)));
        v
    }

    /// Spielt einen Testton (Einstellungen).
    pub fn test_beep(&self) {
        self.beep.lock().push_back(Level::Warn);
    }
}

pub fn spawn(shared: Arc<Shared>) {
    std::thread::Builder::new().name("waechter".into()).spawn(move || run(shared)).expect("Wächter-Thread");
}

/// Tonausgabe für Warnungen (eigener Ausgabestrom, unabhängig vom Mixer).
struct Beeper {
    _stream: Option<cpal::Stream>,
    buf: Arc<Mutex<VecDeque<f32>>>,
    channels: usize,
    rate: f32,
}

impl Beeper {
    fn new() -> Self {
        let buf = Arc::new(Mutex::new(VecDeque::new()));
        let mut me = Self { _stream: None, buf: buf.clone(), channels: 2, rate: 48_000.0 };
        let host = cpal::default_host();
        if let Some(dev) = host.default_output_device() {
            if let Ok(cfg) = dev.default_output_config() {
                me.channels = cfg.channels() as usize;
                me.rate = cfg.sample_rate() as f32;
                let ch = me.channels.max(1);
                let b = buf.clone();
                let fill = move |out: &mut [f32]| {
                    let mut q = b.lock();
                    for fr in out.chunks_mut(ch) {
                        let v = q.pop_front().unwrap_or(0.0);
                        for s in fr.iter_mut() {
                            *s = v;
                        }
                    }
                };
                let stream = match cfg.sample_format() {
                    cpal::SampleFormat::F32 => dev.build_output_stream::<f32, _, _>(cfg.config(), move |d, _| fill(d), |_| {}, None).ok(),
                    cpal::SampleFormat::I16 => {
                        let mut tmp: Vec<f32> = vec![];
                        dev.build_output_stream::<i16, _, _>(
                            cfg.config(),
                            move |d, _| {
                                tmp.resize(d.len(), 0.0);
                                fill(&mut tmp);
                                for (o, v) in d.iter_mut().zip(&tmp) {
                                    *o = (v * 32767.0) as i16;
                                }
                            },
                            |_| {},
                            None,
                        )
                        .ok()
                    }
                    _ => None,
                };
                if let Some(s) = &stream {
                    let _ = s.play();
                }
                me._stream = stream;
            }
        }
        me
    }

    /// Zwei kurze Töne für Warnungen, drei schnelle hohe für kritische Fehler.
    fn play(&self, level: Level, volume: f32) {
        let tones: &[(f32, f32)] = match level {
            Level::Critical => &[(1320.0, 0.12), (0.0, 0.06), (1320.0, 0.12), (0.0, 0.06), (1760.0, 0.22)],
            _ => &[(880.0, 0.14), (0.0, 0.08), (660.0, 0.18)],
        };
        let mut q = self.buf.lock();
        for (f, secs) in tones {
            let n = (self.rate * secs) as usize;
            for i in 0..n {
                let t = i as f32 / self.rate;
                let env = ((i as f32 / (0.01 * self.rate)).min(1.0)) * (((n - i) as f32 / (0.02 * self.rate)).min(1.0));
                let v = if *f > 0.0 { (2.0 * std::f32::consts::PI * f * t).sin() * 0.5 * volume * env } else { 0.0 };
                q.push_back(v);
            }
        }
    }
}

fn on_battery() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        let mut st: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        if unsafe { GetSystemPowerStatus(&mut st) } != 0 {
            // ACLineStatus: 0 = Akku, 1 = Netzteil, 255 = unbekannt
            return st.ACLineStatus == 0;
        }
        false
    }
    #[cfg(not(windows))]
    {
        // Linux: /sys/class/power_supply/*/online
        std::fs::read_dir("/sys/class/power_supply")
            .map(|d| {
                let mut has_ac = false;
                let mut ac_online = false;
                for e in d.flatten() {
                    let p = e.path();
                    if std::fs::read_to_string(p.join("type")).map(|t| t.trim() == "Mains").unwrap_or(false) {
                        has_ac = true;
                        ac_online |= std::fs::read_to_string(p.join("online")).map(|t| t.trim() == "1").unwrap_or(false);
                    }
                }
                has_ac && !ac_online
            })
            .unwrap_or(false)
    }
}

fn is_live_kind(k: &SourceKind) -> bool {
    matches!(k, SourceKind::Network { .. } | SourceKind::Webcam { .. } | SourceKind::Monitor { .. } | SourceKind::Window { .. })
}

fn run(shared: Arc<Shared>) {
    let beeper = Beeper::new();
    let mut last_disk = Instant::now() - Duration::from_secs(60);
    let mut last_power = Instant::now() - Duration::from_secs(60);
    let mut drop_hist: VecDeque<(Instant, u64)> = VecDeque::new();
    let mut silent_since: HashMap<u64, Instant> = HashMap::new();
    let mut last_repeat = Instant::now();
    let mut stream_retry_at: Option<Instant> = None;
    let mut stream_retries = 0u32;
    let mut rec_started_at: Option<Instant> = None;
    // Szenenwechsel: wer hat gewechselt? Der Wächter selbst oder ein Mensch?
    let mut last_active: Option<u64> = None;
    let mut self_switch: Option<u64> = None;
    // Automatisch umschalten erst, wenn die Signale der Szene seit dem Wechsel einmal da waren.
    let mut armed = false;
    let mut first_round = true;

    loop {
        std::thread::sleep(Duration::from_millis(250));
        let p = shared.project.read().clone();
        let safety = p.settings.safety.clone();

        // --- Töne
        let pending: Vec<Level> = shared.alerts.beep.lock().drain(..).collect();
        if safety.warn_sounds {
            if let Some(l) = pending.iter().max() {
                beeper.play(*l, safety.warn_volume);
            }
            // Kritische, nicht bestätigte Warnungen alle 10 s wiederholen.
            if last_repeat.elapsed() > Duration::from_secs(10) {
                last_repeat = Instant::now();
                if shared.alerts.list.lock().iter().any(|a| a.level == Level::Critical && !a.acknowledged) {
                    beeper.play(Level::Critical, safety.warn_volume);
                }
            }
        }

        // --- Signale der aktiven Szene (und der Szene, zu der zurückgeschaltet werden soll)
        let timeout = Duration::from_secs_f32(safety.signal_timeout_sec.max(0.5));
        let slots = shared.slots.lock().clone();
        let keep = shared.keep_slots.lock().clone();
        let Some(active) = p.active_scene() else { continue };
        let mut lost: Vec<String> = vec![];
        let mut lost_keys = vec![];
        if last_active != Some(active.id) {
            let manual = self_switch != Some(active.id) && !first_round;
            if manual {
                // Von Hand gewechselt: Das hat Vorrang. Keine automatische Rückkehr mehr
                // und kein sofortiges Zurückspringen, solange die Signale dort noch fehlen.
                *shared.error_return.lock() = None;
                shared.keep_alive.lock().clear();
                shared.alerts.clear("auto-switch");
            }
            armed = false;
            self_switch = None;
            last_active = Some(active.id);
        }
        // Auf dem Fehlerscreen die Signale der vorherigen Szene weiter überwachen.
        // Nur nach einem Neustart auf dem Fehlerscreen: die erste normale Szene als Rückkehrziel nehmen.
        if first_round && active.error_screen && shared.error_return.lock().is_none() {
            if let Some(normal) = p.scenes.iter().find(|s| !s.error_screen && s.items.iter().any(|i| is_live_kind(&i.kind))) {
                *shared.error_return.lock() = Some(normal.id);
                *shared.keep_alive.lock() = normal.items.iter().filter(|i| is_live_kind(&i.kind)).map(|i| i.kind.clone()).collect();
            }
        }
        let ret = *shared.error_return.lock();
        let watched = if active.error_screen { ret.and_then(|id| p.scenes.iter().find(|s| s.id == id)).unwrap_or(active) } else { active };
        for it in watched.items.iter().filter(|i| watched.item_visible(i) && is_live_kind(&i.kind)) {
            let slot = if watched.id == active.id { slots.get(&it.id).cloned() } else { None }.or_else(|| keep.get(&it.kind.key()).cloned());
            let Some(slot) = slot else { continue };
            let age = slot.last.lock().map(|t| t.elapsed());
            if age.is_none_or(|a| a > timeout) {
                // Gerade erst gestartet? Kurz Zeit lassen.
                if slot.created.elapsed() > timeout {
                    lost.push(it.name.clone());
                    let key = format!("signal:{}", it.id);
                    let status = slot.status.lock().clone();
                    let detail = if status.is_empty() { String::new() } else { format!(" ({status})") };
                    shared.alerts.set(&key, Level::Critical, format!("Signal „{}“ fehlt{}", it.name, detail));
                    lost_keys.push(key);
                }
            }
        }
        shared.alerts.clear_prefix("signal:", &lost_keys);
        first_round = false;
        if lost.is_empty() && watched.id == active.id {
            armed = true;
        }

        // Automatisch auf den Fehlerscreen schalten.
        let error_idx = p.scenes.iter().position(|s| s.error_screen);
        if safety.signal_timeout_sec > 0.0 {
            if !lost.is_empty() && !active.error_screen && watched.id == active.id && armed {
                if let Some(ei) = error_idx {
                    self_switch = p.scenes.get(ei).map(|s| s.id);
                    // Eigenen Wechsel sofort merken: ein Handwechsel danach ist dann erkennbar.
                    last_active = self_switch;
                    let prev = active.id;
                    *shared.error_return.lock() = Some(prev);
                    // Quellen der vorherigen Szene weiterlaufen lassen, um die Rückkehr zu erkennen.
                    *shared.keep_alive.lock() = active.items.iter().filter(|i| is_live_kind(&i.kind)).map(|i| i.kind.clone()).collect();
                    {
                        let mut w = shared.project.write();
                        w.active = ei;
                    }
                    shared.touch();
                    shared.alerts.set("auto-switch", Level::Warn, format!("Signal weg: automatisch auf „{}“ geschaltet", p.scenes[ei].name));
                }
            } else if active.error_screen && safety.auto_return {
                // Wert kopieren, damit die Sperre nicht im Block gehalten wird (sonst Deadlock unten).
                let ret_now = *shared.error_return.lock();
                if let Some(prev) = ret_now {
                    // Sind alle Signale der vorherigen Szene wieder da?
                    if let Some(ps) = p.scenes.iter().find(|s| s.id == prev) {
                        let all_ok = ps.items.iter().filter(|i| ps.item_visible(i) && is_live_kind(&i.kind)).all(|i| {
                            keep.get(&i.kind.key()).is_some_and(|s| s.last.lock().is_some_and(|t| t.elapsed() < Duration::from_millis(800)))
                        });
                        if all_ok {
                            if let Some(pi) = p.scenes.iter().position(|s| s.id == prev) {
                                self_switch = Some(prev);
                                last_active = Some(prev);
                                shared.project.write().active = pi;
                                shared.touch();
                            }
                            *shared.error_return.lock() = None;
                            shared.keep_alive.lock().clear();
                            shared.alerts.set("auto-switch", Level::Info, "Signal wieder da: zurückgeschaltet");
                        }
                    }
                }
            }
        }
        if error_idx.is_none() && !lost.is_empty() {
            shared.alerts.set("no-error-screen", Level::Info, "Tipp: Rechtsklick auf eine Szene → „Als Fehlerscreen verwenden“, dann wird bei Signalausfall automatisch umgeschaltet");
        } else {
            shared.alerts.clear("no-error-screen");
        }

        if std::env::var("MLGRT_DEBUG").is_ok() {
            eprintln!("[wächter] aktiv={} beobachtet={} verloren={:?} warnungen={:?}", active.name, watched.name, lost, shared.alerts.snapshot().iter().map(|a| a.text.clone()).collect::<Vec<_>>());
        }
        // --- Ausgaben, Neuverbinden, Aufteilen
        let (rec_running, rec_err, stream_running, stream_err) = {
            let o = shared.outputs.lock();
            let r = o.rec_status.lock().clone();
            let s = o.stream_status.lock().clone();
            (o.rec.is_some() && r.running, r.error, o.stream.is_some() && s.running, s.error)
        };
        let live = stream_running || rec_running;
        let stream_wanted = shared.stream_wanted.load(std::sync::atomic::Ordering::Relaxed);
        if stream_wanted && !stream_running {
            let msg = stream_err.clone().unwrap_or_else(|| "Verbindung verloren".into());
            if safety.stream_reconnect {
                shared.alerts.set("stream", Level::Critical, format!("Stream abgebrochen: {msg} – neuer Versuch …"));
                let due = *stream_retry_at.get_or_insert(Instant::now() + Duration::from_secs(3));
                if Instant::now() >= due {
                    stream_retries += 1;
                    let settings = p.settings.clone();
                    let r = {
                        let mut o = shared.outputs.lock();
                        crate::output::stop_stream(&mut o);
                        crate::output::start_stream(&mut o, &settings)
                    };
                    stream_retry_at = Some(Instant::now() + Duration::from_secs((3 * stream_retries.min(10)) as u64));
                    if let Err(e) = r {
                        shared.alerts.set("stream", Level::Critical, format!("Stream lässt sich nicht neu starten: {e}"));
                    } else {
                        shared.log(format!("Stream neu gestartet (Versuch {stream_retries})"));
                    }
                }
            } else {
                shared.alerts.set("stream", Level::Critical, format!("Stream abgebrochen: {msg}"));
            }
        } else if stream_running {
            if stream_retries > 0 {
                shared.alerts.set("stream", Level::Info, format!("Stream läuft wieder (nach {stream_retries} Versuch(en))"));
            } else {
                shared.alerts.clear("stream");
            }
            stream_retries = 0;
            stream_retry_at = None;
        } else {
            shared.alerts.clear("stream");
        }
        let rec_wanted = shared.rec_wanted.load(std::sync::atomic::Ordering::Relaxed);
        if rec_wanted && !rec_running {
            let msg = rec_err.unwrap_or_else(|| "Aufnahme wurde beendet".into());
            shared.alerts.set("rec", Level::Critical, format!("Aufnahme gestoppt: {msg} – starte neu …"));
            let settings = p.settings.clone();
            let scene = active.name.clone();
            let r = {
                let mut o = shared.outputs.lock();
                crate::output::stop_recording(&mut o);
                crate::output::start_recording(&mut o, &settings, &scene)
            };
            if r.is_ok() {
                rec_started_at = Some(Instant::now());
            }
            std::thread::sleep(Duration::from_secs(2));
        } else if rec_running {
            shared.alerts.clear("rec");
            let started = *rec_started_at.get_or_insert(Instant::now());
            // Aufteilen: Windows-Hardware-Aufnahmen werden neu gestartet (ffmpeg teilt selbst auf).
            if safety.split_minutes > 0
                && p.settings.out.rec_encoder == crate::model::Encoder::MediaFoundation
                && started.elapsed() > Duration::from_secs(safety.split_minutes as u64 * 60)
            {
                let settings = p.settings.clone();
                let scene = active.name.clone();
                let mut o = shared.outputs.lock();
                crate::output::stop_recording(&mut o);
                let _ = crate::output::start_recording(&mut o, &settings, &scene);
                rec_started_at = Some(Instant::now());
                drop(o);
                shared.log("Aufnahme in neue Datei aufgeteilt");
            }
        } else {
            rec_started_at = None;
            shared.alerts.clear("rec");
        }

        // --- Speicherplatz
        if last_disk.elapsed() > Duration::from_secs(10) {
            last_disk = Instant::now();
            match fs4::available_space(&p.settings.record_dir) {
                Ok(free) => {
                    let gb = free as f64 / 1_073_741_824.0;
                    // Minuten Aufnahme, die noch passen (bei aktueller Bitrate).
                    let kbps = (p.settings.out.rec_bitrate_kbps + p.settings.out.audio_kbps).max(1000) as f64;
                    let minutes = free as f64 * 8.0 / 1000.0 / kbps / 60.0;
                    if gb < 2.0 {
                        shared.alerts.set("disk", Level::Critical, format!("Festplatte fast voll: nur noch {gb:.1} GB frei (ca. {minutes:.0} Min. Aufnahme)"));
                    } else if gb < p.settings.safety.disk_warn_gb as f64 || minutes < 60.0 {
                        shared.alerts.set("disk", Level::Warn, format!("Wenig Speicherplatz: {gb:.0} GB frei, reicht für ca. {minutes:.0} Min. Aufnahme"));
                    } else {
                        shared.alerts.clear("disk");
                    }
                }
                Err(_) => shared.alerts.set("disk", Level::Warn, "Aufnahmeordner nicht erreichbar – Einstellungen → Ausgabe prüfen"),
            }
        }

        // --- Akku
        if last_power.elapsed() > Duration::from_secs(5) {
            last_power = Instant::now();
            if safety.warn_performance && on_battery() {
                shared.alerts.set("power", if live { Level::Critical } else { Level::Warn }, "Laptop läuft auf Akku – bitte Netzteil anschließen");
            } else {
                shared.alerts.clear("power");
            }
        }

        // --- Ausgelassene Bilder (letzte 10 s)
        if safety.warn_performance {
            let (dropped, fps, render) = {
                let st = shared.stats.lock();
                let o = shared.outputs.lock();
                let d = st.dropped + o.rec_status.lock().dropped + o.stream_status.lock().dropped;
                (d, st.fps, st.render_ms)
            };
            drop_hist.push_back((Instant::now(), dropped));
            while drop_hist.front().is_some_and(|(t, _)| t.elapsed() > Duration::from_secs(10)) {
                drop_hist.pop_front();
            }
            let recent = dropped - drop_hist.front().map(|x| x.1).unwrap_or(dropped);
            let target = p.settings.fps as f32;
            if recent > (target as u64) {
                shared.alerts.set("perf", Level::Warn, format!("{} ist überlastet: {recent} Bilder in 10 s ausgelassen ({fps:.0} von {target:.0} fps, {render:.0} ms pro Bild). Auflösung, Filter oder Quellen reduzieren.", if cfg!(target_os = "ios") { "Das iPad" } else { "Laptop" }));
            } else {
                shared.alerts.clear("perf");
            }
        }

        // --- Ton: stumme oder leise Mikrofone während Aufnahme/Stream
        if live {
            let meters = shared.audio.lock().meters.clone();
            let mut keys = vec![];
            for t in &p.tracks {
                let key = format!("mute:{}", t.id);
                if t.muted && matches!(t.kind, TrackKind::Input { .. } | TrackKind::Network { .. }) {
                    shared.alerts.set(&key, Level::Warn, format!("„{}“ ist STUMM geschaltet, während du live bist", t.name));
                    keys.push(key);
                    continue;
                }
                if matches!(t.kind, TrackKind::Input { .. } | TrackKind::Network { .. }) {
                    let peak = meters.get(&t.id).map(|m| m.peak[0].max(m.peak[1])).unwrap_or(0.0);
                    let silent = peak < 0.001;
                    let since = *silent_since.entry(t.id).or_insert(Instant::now());
                    if !silent {
                        silent_since.insert(t.id, Instant::now());
                    } else if since.elapsed() > Duration::from_secs(30) {
                        shared.alerts.set(&key, Level::Warn, format!("Kein Ton von „{}“ seit {} s – Mikrofon an? Kabel?", t.name, since.elapsed().as_secs()));
                        keys.push(key);
                    }
                }
            }
            shared.alerts.clear_prefix("mute:", &keys);
        } else {
            silent_since.clear();
            shared.alerts.clear_prefix("mute:", &[]);
        }
        // Audiogeräte-Fehler
        let dev_err = shared.audio.lock().device_errors.clone();
        let mut keys = vec![];
        for (id, e) in dev_err {
            let name = p.tracks.iter().find(|t| t.id == id).map(|t| t.name.clone()).unwrap_or_default();
            let key = format!("audio:{id}");
            shared.alerts.set(&key, Level::Warn, format!("Ton „{name}“: {e}"));
            keys.push(key);
        }
        shared.alerts.clear_prefix("audio:", &keys);
        // Superquelle
        if let Some(e) = shared.feeds.server_error.lock().clone() {
            shared.alerts.set("superquelle", Level::Critical, format!("Superquelle: {e}"));
        } else {
            shared.alerts.clear("superquelle");
        }
    }
}

#[cfg(test)]
mod scene_switch_tests {
    use super::*;
    use crate::model::{Project, Scene};
    use crate::shared::SourceSlot;

    #[test]
    fn manual_switch_wins_over_watchdog() {
        let mut p = Project::default_project();
        p.settings.safety.signal_timeout_sec = 0.6;
        p.settings.safety.warn_sounds = false;
        let a = p.new_id();
        let mut sa = Scene::new(a, "Beamer".into());
        let item = p.new_item("HDMI 1".into(), SourceKind::Network { host: "127.0.0.1".into(), feed: "HDMI 1".into(), code: String::new() });
        let item_id = item.id;
        sa.items.push(item);
        let e = p.new_id();
        let mut se = Scene::new(e, "Technischer Fehler".into());
        se.error_screen = true;
        p.scenes = vec![sa, se];
        p.active = 0;
        let shared = Shared::new(p);
        let slot = Arc::new(SourceSlot::default());
        shared.slots.lock().insert(item_id, slot.clone());
        spawn(shared.clone());
        let active = || shared.project.read().active;
        // 1) Signal läuft, dann fällt es aus: automatisch auf den Fehlerscreen.
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(1500) {
            slot.put(4, 4, vec![0; 64], false);
            std::thread::sleep(Duration::from_millis(50));
        }
        let t = Instant::now();
        while active() != 1 && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(active(), 1, "bei Ausfall auf den Fehlerscreen");
        // 2) Von Hand zurück auf die Szene ohne Signal: muss dort bleiben.
        shared.project.write().active = 0;
        shared.touch();
        std::thread::sleep(Duration::from_secs(3));
        assert_eq!(active(), 0, "Handwechsel darf nicht überstimmt werden");
        // 3) Von Hand auf den Fehlerscreen, Signal ist wieder da: bleibt trotzdem dort.
        shared.project.write().active = 1;
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(3) {
            slot.put(4, 4, vec![0; 64], false);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(active(), 1, "selbst gewählter Fehlerscreen bleibt");
    }

    #[test]
    fn auto_switch_and_return_still_work() {
        let mut p = Project::default_project();
        p.settings.safety.signal_timeout_sec = 0.6;
        p.settings.safety.warn_sounds = false;
        let a = p.new_id();
        let mut sa = Scene::new(a, "Beamer".into());
        let item = p.new_item("HDMI 2".into(), SourceKind::Network { host: "127.0.0.1".into(), feed: "HDMI 2".into(), code: String::new() });
        let (item_id, key) = (item.id, item.kind.key());
        sa.items.push(item);
        let e = p.new_id();
        let mut se = Scene::new(e, "Fehler".into());
        se.error_screen = true;
        p.scenes = vec![sa, se];
        let shared = Shared::new(p);
        let slot = Arc::new(SourceSlot::default());
        shared.slots.lock().insert(item_id, slot.clone());
        shared.keep_slots.lock().insert(key, slot.clone());
        spawn(shared.clone());
        let active = || shared.project.read().active;
        let feed = |ms: u64| {
            let t = Instant::now();
            while t.elapsed() < Duration::from_millis(ms) {
                slot.put(4, 4, vec![0; 64], false);
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        feed(1500);
        let t = Instant::now();
        while active() != 1 && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(active(), 1, "Ausfall → Fehlerscreen");
        feed(2000);
        assert_eq!(active(), 0, "Signal wieder da → zurück");
    }
}
