//! Echtzeit-Effekte pro Spur: Rauschunterdrückung, Noise-Gate, Tonhöhe,
//! Stimm-Charakter (Roboter, Funk, ...), Equalizer, Kompressor, Echo und Hall.
//! Alle Effekte arbeiten auf 48 kHz Stereo, verschränkt (L, R, L, R, ...).

use crate::model::{Character, Fx};
use std::f32::consts::PI;

pub const RATE: f32 = 48_000.0;

fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}
fn lin_to_db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

// ---------------------------------------------------------------- Biquad

#[derive(Clone, Copy, Default)]
struct Coef {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

#[derive(Clone, Copy)]
enum Kind {
    LowPass,
    HighPass,
    Peak(f32),
    LowShelf(f32),
    HighShelf(f32),
}

impl Coef {
    fn new(kind: Kind, freq: f32, q: f32) -> Self {
        let w0 = 2.0 * PI * (freq / RATE).clamp(0.0001, 0.49);
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let (b0, b1, b2, a0, a1, a2) = match kind {
            Kind::LowPass => ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            Kind::HighPass => ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            Kind::Peak(db) => {
                let a = 10f32.powf(db / 40.0);
                (1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a)
            }
            Kind::LowShelf(db) => {
                let a = 10f32.powf(db / 40.0);
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cos + s),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - s),
                    (a + 1.0) + (a - 1.0) * cos + s,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - s,
                )
            }
            Kind::HighShelf(db) => {
                let a = 10f32.powf(db / 40.0);
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cos + s),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - s),
                    (a + 1.0) - (a - 1.0) * cos + s,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - s,
                )
            }
        };
        Coef { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    c: Coef,
    z: [[f32; 2]; 2],
}

impl Biquad {
    fn set(&mut self, kind: Kind, freq: f32, q: f32) {
        self.c = Coef::new(kind, freq, q);
    }
    #[inline]
    fn run(&mut self, ch: usize, x: f32) -> f32 {
        let c = self.c;
        let z = &mut self.z[ch];
        let y = c.b0 * x + z[0];
        z[0] = c.b1 * x - c.a1 * y + z[1];
        z[1] = c.b2 * x - c.a2 * y;
        y
    }
}

// ---------------------------------------------------------------- Pitch

/// Tonhöhenverschiebung mit zwei überblendeten Leseköpfen.
struct PitchShifter {
    buf: Vec<[f32; 2]>,
    w: usize,
    phase: f32,
}

const PITCH_WIN: f32 = 2400.0; // 50 ms

impl PitchShifter {
    fn new() -> Self {
        Self { buf: vec![[0.0; 2]; 8192], w: 0, phase: 0.0 }
    }
    fn read(&self, delay: f32, ch: usize) -> f32 {
        let n = self.buf.len();
        let pos = self.w as f32 - delay - 1.0;
        let pos = pos.rem_euclid(n as f32);
        let i = pos.floor() as usize % n;
        let f = pos - pos.floor();
        let a = self.buf[i][ch];
        let b = self.buf[(i + 1) % n][ch];
        a + (b - a) * f
    }
    fn process(&mut self, data: &mut [f32], semitones: f32) {
        let ratio = 2f32.powf(semitones / 12.0);
        let step = (1.0 - ratio) / PITCH_WIN;
        let n = self.buf.len();
        for fr in data.chunks_exact_mut(2) {
            self.buf[self.w] = [fr[0], fr[1]];
            self.phase = (self.phase + step).rem_euclid(1.0);
            let pa = self.phase;
            let pb = (pa + 0.5) % 1.0;
            let ga = 0.5 - 0.5 * (2.0 * PI * pa).cos();
            let gb = 0.5 - 0.5 * (2.0 * PI * pb).cos();
            for ch in 0..2 {
                fr[ch] = self.read(pa * PITCH_WIN, ch) * ga + self.read(pb * PITCH_WIN, ch) * gb;
            }
            self.w = (self.w + 1) % n;
        }
    }
}

// ---------------------------------------------------------------- Hall (Freeverb)

struct Comb {
    buf: Vec<f32>,
    i: usize,
    store: f32,
}
impl Comb {
    fn new(n: usize) -> Self {
        Self { buf: vec![0.0; n], i: 0, store: 0.0 }
    }
    #[inline]
    fn run(&mut self, x: f32, fb: f32, damp: f32) -> f32 {
        let y = self.buf[self.i];
        self.store = y * (1.0 - damp) + self.store * damp;
        self.buf[self.i] = x + self.store * fb;
        self.i = (self.i + 1) % self.buf.len();
        y
    }
}
struct Allpass {
    buf: Vec<f32>,
    i: usize,
}
impl Allpass {
    fn new(n: usize) -> Self {
        Self { buf: vec![0.0; n], i: 0 }
    }
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let b = self.buf[self.i];
        let y = -x + b;
        self.buf[self.i] = x + b * 0.5;
        self.i = (self.i + 1) % self.buf.len();
        y
    }
}

struct Reverb {
    combs: [Vec<Comb>; 2],
    alls: [Vec<Allpass>; 2],
}

impl Reverb {
    fn new() -> Self {
        let scale = RATE / 44_100.0;
        let ct = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
        let at = [556, 441, 341, 225];
        let mk = |spread: usize| {
            (
                ct.iter().map(|&t| Comb::new(((t + spread) as f32 * scale) as usize)).collect::<Vec<_>>(),
                at.iter().map(|&t| Allpass::new(((t + spread) as f32 * scale) as usize)).collect::<Vec<_>>(),
            )
        };
        let (c0, a0) = mk(0);
        let (c1, a1) = mk(23);
        Self { combs: [c0, c1], alls: [a0, a1] }
    }
    fn process(&mut self, data: &mut [f32], room: f32, damping: f32, mix: f32) {
        let fb = 0.7 + room.clamp(0.0, 1.0) * 0.28;
        let damp = damping.clamp(0.0, 1.0) * 0.4;
        for fr in data.chunks_exact_mut(2) {
            let input = (fr[0] + fr[1]) * 0.015;
            for ch in 0..2 {
                let mut acc = 0.0;
                for c in self.combs[ch].iter_mut() {
                    acc += c.run(input, fb, damp);
                }
                for a in self.alls[ch].iter_mut() {
                    acc = a.run(acc);
                }
                fr[ch] = fr[ch] * (1.0 - mix * 0.5) + acc * mix * 3.0;
            }
        }
    }
}

// ---------------------------------------------------------------- Stimm-Charakter

struct CharacterFx {
    osc: f32,
    comb: Vec<[f32; 2]>,
    ci: usize,
    hp: Biquad,
    lp: Biquad,
    hold: [f32; 2],
    hold_n: u32,
    lfo: f32,
}

impl CharacterFx {
    fn new() -> Self {
        Self {
            osc: 0.0,
            comb: vec![[0.0; 2]; 4800],
            ci: 0,
            hp: Biquad::default(),
            lp: Biquad::default(),
            hold: [0.0; 2],
            hold_n: 0,
            lfo: 0.0,
        }
    }

    fn process(&mut self, data: &mut [f32], ch: Character, amount: f32) {
        let amt = amount.clamp(0.0, 1.0);
        match ch {
            Character::Off => {}
            Character::Robot => {
                // Ringmodulation plus metallischer Kamm.
                let freq = 60.0 + amt * 60.0;
                let delay = 360; // 7,5 ms
                for fr in data.chunks_exact_mut(2) {
                    self.osc = (self.osc + freq / RATE) % 1.0;
                    let m = (2.0 * PI * self.osc).sin();
                    let n = self.comb.len();
                    let r = (self.ci + n - delay) % n;
                    for c in 0..2 {
                        let ring = fr[c] * m;
                        let wet = ring + self.comb[r][c] * 0.55;
                        self.comb[self.ci][c] = wet;
                        fr[c] = fr[c] * (1.0 - amt) + wet * amt * 1.4;
                    }
                    self.ci = (self.ci + 1) % n;
                }
            }
            Character::Radio | Character::Telephone => {
                let (lo, hi, drive) = if ch == Character::Radio { (450.0, 2900.0, 6.0) } else { (320.0, 3400.0, 2.0) };
                self.hp.set(Kind::HighPass, lo, 0.8);
                self.lp.set(Kind::LowPass, hi, 0.8);
                for fr in data.chunks_exact_mut(2) {
                    for c in 0..2 {
                        let x = self.lp.run(c, self.hp.run(c, fr[c]));
                        let d = 1.0 + amt * drive;
                        let y = (x * d).tanh() / d.sqrt();
                        fr[c] = fr[c] * (1.0 - amt) + y * amt * 1.8;
                    }
                }
            }
            Character::Crusher => {
                let bits = 12.0 - amt * 9.0;
                let levels = 2f32.powf(bits);
                let factor = 1 + (amt * 10.0) as u32;
                for fr in data.chunks_exact_mut(2) {
                    if self.hold_n == 0 {
                        self.hold = [(fr[0] * levels).round() / levels, (fr[1] * levels).round() / levels];
                    }
                    self.hold_n = (self.hold_n + 1) % factor;
                    fr[0] = self.hold[0];
                    fr[1] = self.hold[1];
                }
            }
            Character::Alien => {
                // Schnelles Vibrato über eine modulierte kurze Verzögerung plus leichte Ringmodulation.
                for fr in data.chunks_exact_mut(2) {
                    self.lfo = (self.lfo + 7.0 / RATE) % 1.0;
                    self.osc = (self.osc + 35.0 / RATE) % 1.0;
                    let n = self.comb.len();
                    let d = 240.0 + (2.0 * PI * self.lfo).sin() * 180.0 * amt;
                    let pos = (self.ci as f32 - d).rem_euclid(n as f32);
                    let i = pos as usize % n;
                    let f = pos.fract();
                    let m = 1.0 - amt * 0.5 + amt * 0.5 * (2.0 * PI * self.osc).sin();
                    for c in 0..2 {
                        self.comb[self.ci][c] = fr[c];
                        let a = self.comb[i][c];
                        let b = self.comb[(i + 1) % n][c];
                        let v = a + (b - a) * f;
                        fr[c] = (fr[c] * (1.0 - amt) + v * amt) * m;
                    }
                    self.ci = (self.ci + 1) % n;
                }
            }
        }
    }
}

// ---------------------------------------------------------------- Spur

pub struct TrackDsp {
    denoise: [Box<nnnoiseless::DenoiseState<'static>>; 2],
    den_in: Vec<f32>,
    den_out: Vec<f32>,
    gate_env: f32,
    gate_gain: f32,
    gate_hold: u32,
    pitch: PitchShifter,
    character: CharacterFx,
    eq: [Biquad; 4],
    comp_env: f32,
    comp_gain_db: f32,
    echo: Vec<[f32; 2]>,
    echo_i: usize,
    reverb: Reverb,
    /// Pegelreduktion des Kompressors in dB (für die Anzeige).
    pub gain_reduction_db: f32,
}

impl TrackDsp {
    pub fn new() -> Self {
        Self {
            denoise: [nnnoiseless::DenoiseState::new(), nnnoiseless::DenoiseState::new()],
            den_in: vec![0.0; 480],
            den_out: vec![0.0; 480],
            gate_env: 0.0,
            gate_gain: 1.0,
            gate_hold: 0,
            pitch: PitchShifter::new(),
            character: CharacterFx::new(),
            eq: [Biquad::default(); 4],
            comp_env: 0.0,
            comp_gain_db: 0.0,
            echo: vec![[0.0; 2]; (RATE * 2.0) as usize],
            echo_i: 0,
            reverb: Reverb::new(),
            gain_reduction_db: 0.0,
        }
    }

    /// Bearbeitet einen Block von 480 Stereo-Frames (10 ms).
    pub fn process(&mut self, fx: &Fx, data: &mut [f32]) {
        let frames = data.len() / 2;

        if fx.denoise && frames == 480 {
            for ch in 0..2 {
                for i in 0..480 {
                    self.den_in[i] = data[i * 2 + ch] * 32767.0;
                }
                self.denoise[ch].process_frame(&mut self.den_out, &self.den_in);
                for i in 0..480 {
                    data[i * 2 + ch] = self.den_out[i] / 32767.0;
                }
            }
        }

        if fx.gate.enabled {
            let thr = db_to_lin(fx.gate.threshold_db);
            let att = 1.0 - (-1.0 / (0.001 * RATE)).exp();
            let rel = 1.0 - (-1.0 / (0.08 * RATE)).exp();
            for fr in data.chunks_exact_mut(2) {
                let peak = fr[0].abs().max(fr[1].abs());
                self.gate_env = if peak > self.gate_env { peak } else { self.gate_env * 0.9995 };
                let open = if self.gate_env > thr {
                    self.gate_hold = (0.12 * RATE) as u32;
                    true
                } else if self.gate_hold > 0 {
                    self.gate_hold -= 1;
                    true
                } else {
                    false
                };
                let target = if open { 1.0 } else { 0.0 };
                let k = if open { att } else { rel };
                self.gate_gain += (target - self.gate_gain) * k;
                fr[0] *= self.gate_gain;
                fr[1] *= self.gate_gain;
            }
        }

        if fx.pitch.enabled && fx.pitch.semitones.abs() > 0.01 {
            self.pitch.process(data, fx.pitch.semitones.clamp(-24.0, 24.0));
        }

        self.character.process(data, fx.voice.character, fx.voice.amount);

        if fx.eq.enabled {
            self.eq[0].set(Kind::HighPass, fx.eq.low_cut_hz.max(10.0), 0.707);
            self.eq[1].set(Kind::LowShelf(fx.eq.low_db), 180.0, 0.707);
            self.eq[2].set(Kind::Peak(fx.eq.mid_db), fx.eq.mid_hz, 0.9);
            self.eq[3].set(Kind::HighShelf(fx.eq.high_db), 6500.0, 0.707);
            for fr in data.chunks_exact_mut(2) {
                for c in 0..2 {
                    let mut x = fr[c];
                    for b in self.eq.iter_mut() {
                        x = b.run(c, x);
                    }
                    fr[c] = x;
                }
            }
        }

        self.gain_reduction_db = 0.0;
        if fx.comp.enabled {
            let att = (-1.0 / (fx.comp.attack_ms.max(0.1) * 0.001 * RATE)).exp();
            let rel = (-1.0 / (fx.comp.release_ms.max(1.0) * 0.001 * RATE)).exp();
            let ratio = fx.comp.ratio.max(1.0);
            let makeup = fx.comp.makeup_db;
            let mut max_gr: f32 = 0.0;
            for fr in data.chunks_exact_mut(2) {
                let peak = fr[0].abs().max(fr[1].abs());
                let k = if peak > self.comp_env { att } else { rel };
                self.comp_env = peak + (self.comp_env - peak) * k;
                let env_db = lin_to_db(self.comp_env);
                let over = env_db - fx.comp.threshold_db;
                let gr = if over > 0.0 { over * (1.0 - 1.0 / ratio) } else { 0.0 };
                self.comp_gain_db = gr;
                max_gr = max_gr.max(gr);
                let g = db_to_lin(makeup - gr);
                fr[0] *= g;
                fr[1] *= g;
            }
            self.gain_reduction_db = max_gr;
        }

        if fx.echo.enabled {
            let n = self.echo.len();
            let d = ((fx.echo.delay_ms.clamp(20.0, 1900.0) * 0.001 * RATE) as usize).min(n - 1);
            let fb = fx.echo.feedback.clamp(0.0, 0.92);
            let mix = fx.echo.mix.clamp(0.0, 1.0);
            for fr in data.chunks_exact_mut(2) {
                let r = (self.echo_i + n - d) % n;
                let past = self.echo[r];
                for c in 0..2 {
                    self.echo[self.echo_i][c] = fr[c] + past[c] * fb;
                    fr[c] += past[c] * mix;
                }
                self.echo_i = (self.echo_i + 1) % n;
            }
        }

        if fx.reverb.enabled {
            self.reverb.process(data, fx.reverb.room, fx.reverb.damping, fx.reverb.mix.clamp(0.0, 1.0));
        }
    }
}

// ---------------------------------------------------------------- Voreinstellungen

pub const PRESETS: &[&str] = &[
    "Natürlich",
    "Studio-Stimme",
    "Roboter",
    "Monster",
    "Mickymaus",
    "Funkgerät",
    "Telefon",
    "Alien",
    "Dämon",
    "Echo-Halle",
    "Kathedrale",
    "Retro-Konsole",
];

/// Setzt eine Voreinstellung. Lautstärke und Mithören bleiben erhalten.
pub fn apply_preset(fx: &mut Fx, name: &str) {
    let mut f = Fx::default();
    f.preset = name.to_string();
    match name {
        "Studio-Stimme" => {
            f.denoise = true;
            f.gate.enabled = true;
            f.gate.threshold_db = -48.0;
            f.eq = crate::model::Eq3 { enabled: true, low_cut_hz: 90.0, low_db: 1.5, mid_db: 2.5, mid_hz: 3200.0, high_db: 2.0 };
            f.comp.enabled = true;
        }
        "Roboter" => {
            f.voice.character = Character::Robot;
            f.voice.amount = 0.85;
            f.pitch.enabled = true;
            f.pitch.semitones = -2.0;
        }
        "Monster" => {
            f.pitch.enabled = true;
            f.pitch.semitones = -7.0;
            f.eq = crate::model::Eq3 { enabled: true, low_cut_hz: 40.0, low_db: 5.0, mid_db: -2.0, mid_hz: 1500.0, high_db: -4.0 };
            f.reverb.enabled = true;
            f.reverb.room = 0.4;
            f.reverb.mix = 0.15;
        }
        "Mickymaus" => {
            f.pitch.enabled = true;
            f.pitch.semitones = 8.0;
            f.eq = crate::model::Eq3 { enabled: true, low_cut_hz: 200.0, low_db: -3.0, mid_db: 2.0, mid_hz: 2500.0, high_db: 1.0 };
        }
        "Funkgerät" => {
            f.voice.character = Character::Radio;
            f.voice.amount = 0.9;
            f.comp.enabled = true;
            f.comp.threshold_db = -26.0;
            f.comp.ratio = 8.0;
        }
        "Telefon" => {
            f.voice.character = Character::Telephone;
            f.voice.amount = 1.0;
        }
        "Alien" => {
            f.voice.character = Character::Alien;
            f.voice.amount = 0.8;
            f.pitch.enabled = true;
            f.pitch.semitones = 3.0;
            f.echo.enabled = true;
            f.echo.delay_ms = 90.0;
            f.echo.feedback = 0.3;
            f.echo.mix = 0.25;
        }
        "Dämon" => {
            f.pitch.enabled = true;
            f.pitch.semitones = -12.0;
            f.voice.character = Character::Crusher;
            f.voice.amount = 0.25;
            f.reverb.enabled = true;
            f.reverb.room = 0.85;
            f.reverb.mix = 0.3;
            f.eq = crate::model::Eq3 { enabled: true, low_cut_hz: 30.0, low_db: 6.0, mid_db: 0.0, mid_hz: 1000.0, high_db: -6.0 };
        }
        "Echo-Halle" => {
            f.echo.enabled = true;
            f.echo.delay_ms = 380.0;
            f.echo.feedback = 0.45;
            f.echo.mix = 0.4;
            f.reverb.enabled = true;
            f.reverb.room = 0.5;
            f.reverb.mix = 0.2;
        }
        "Kathedrale" => {
            f.reverb.enabled = true;
            f.reverb.room = 0.97;
            f.reverb.damping = 0.2;
            f.reverb.mix = 0.55;
        }
        "Retro-Konsole" => {
            f.voice.character = Character::Crusher;
            f.voice.amount = 0.7;
            f.eq = crate::model::Eq3 { enabled: true, low_cut_hz: 150.0, low_db: 0.0, mid_db: 3.0, mid_hz: 1800.0, high_db: -3.0 };
        }
        _ => {
            f.preset = "Natürlich".into();
        }
    }
    *fx = f;
}

// ---------------------------------------------------------------- Master-Limiter

pub struct Limiter {
    gain: f32,
}

impl Limiter {
    pub fn new() -> Self {
        Self { gain: 1.0 }
    }
    pub fn process(&mut self, data: &mut [f32]) {
        let ceiling = 0.97;
        let rel = 1.0 - (-1.0 / (0.15 * RATE)).exp();
        for fr in data.chunks_exact_mut(2) {
            let peak = fr[0].abs().max(fr[1].abs()) * self.gain;
            if peak > ceiling {
                self.gain = ceiling / (fr[0].abs().max(fr[1].abs())).max(1e-9);
            } else {
                self.gain += (1.0 - self.gain) * rel;
            }
            fr[0] = (fr[0] * self.gain).clamp(-1.0, 1.0);
            fr[1] = (fr[1] * self.gain).clamp(-1.0, 1.0);
        }
    }
}

/// Zusätzliche OBS-Bausteine je Spur: Verstärkung, Polarität, Expander, Limiter,
/// Balance, Mono und Synchronisationsversatz.
pub struct TrackExtra {
    duck_gain: f32,
    exp_env: f32,
    exp_gain: f32,
    lim_gain: f32,
    delay: std::collections::VecDeque<f32>,
}

impl Default for TrackExtra {
    fn default() -> Self {
        Self::new()
    }
}

impl TrackExtra {
    pub fn new() -> Self {
        Self { duck_gain: 1.0, exp_env: 0.0, exp_gain: 1.0, lim_gain: 1.0, delay: std::collections::VecDeque::new() }
    }

    /// Vor den Effekten: Verstärkung und Polarität.
    pub fn pre(&mut self, fx: &Fx, data: &mut [f32]) {
        let g = 10f32.powf(fx.gain_db.clamp(-30.0, 30.0) / 20.0) * if fx.invert { -1.0 } else { 1.0 };
        if (g - 1.0).abs() > 1e-6 {
            for v in data.iter_mut() {
                *v *= g;
            }
        }
    }

    /// Nach den Effekten: Expander und Limiter.
    pub fn dynamics(&mut self, fx: &Fx, data: &mut [f32]) {
        if fx.expander.enabled {
            let e = &fx.expander;
            let att = 1.0 - (-1.0 / (e.attack_ms.max(0.1) * 0.001 * RATE)).exp();
            let rel = 1.0 - (-1.0 / (e.release_ms.max(1.0) * 0.001 * RATE)).exp();
            let thr = e.threshold_db;
            let ratio = e.ratio.max(1.0);
            for fr in data.chunks_exact_mut(2) {
                let x = fr[0].abs().max(fr[1].abs());
                let c = if x > self.exp_env { att } else { rel };
                self.exp_env += (x - self.exp_env) * c;
                let db = 20.0 * self.exp_env.max(1e-9).log10();
                // Unter der Schwelle: jeder dB weniger wird mit dem Verhältnis vervielfacht.
                let target_db = if db < thr { (db - thr) * (ratio - 1.0) } else { 0.0 };
                let target = 10f32.powf(target_db.max(-80.0) / 20.0);
                self.exp_gain += (target - self.exp_gain) * if target < self.exp_gain { att } else { rel };
                fr[0] *= self.exp_gain;
                fr[1] *= self.exp_gain;
            }
        }
        if fx.limiter.enabled {
            let ceiling = 10f32.powf(fx.limiter.threshold_db.min(0.0) / 20.0);
            let rel = 1.0 - (-1.0 / (fx.limiter.release_ms.max(1.0) * 0.001 * RATE)).exp();
            for fr in data.chunks_exact_mut(2) {
                let peak = fr[0].abs().max(fr[1].abs());
                if peak * self.lim_gain > ceiling {
                    self.lim_gain = ceiling / peak.max(1e-9);
                } else {
                    self.lim_gain += (1.0 - self.lim_gain) * rel;
                }
                fr[0] *= self.lim_gain;
                fr[1] *= self.lim_gain;
            }
        }
    }

    /// Ducking: `key_peak` ist der Spitzenpegel der auslösenden Spur (linear).
    pub fn duck(&mut self, fx: &Fx, key_peak: f32, data: &mut [f32]) {
        if !fx.duck.enabled {
            self.duck_gain = 1.0;
            return;
        }
        let d = &fx.duck;
        let key_db = 20.0 * key_peak.max(1e-9).log10();
        let target = if key_db > d.threshold_db { 10f32.powf(d.amount_db.clamp(-60.0, 0.0) / 20.0) } else { 1.0 };
        let frames = (data.len() / 2).max(1) as f32;
        let ms = if target < self.duck_gain { d.attack_ms } else { d.release_ms }.max(1.0);
        let k = 1.0 - (-frames / (ms * 0.001 * RATE)).exp();
        let start = self.duck_gain;
        let end = start + (target - start) * k;
        for (i, fr) in data.chunks_exact_mut(2).enumerate() {
            let g = start + (end - start) * (i as f32 / frames);
            fr[0] *= g;
            fr[1] *= g;
        }
        self.duck_gain = end;
    }

    /// Mono, Balance und Versatz (am Ende der Kette).
    pub fn place(&mut self, mono: bool, balance: f32, sync_ms: u32, data: &mut [f32]) {
        let b = balance.clamp(-1.0, 1.0);
        let (gl, gr) = ((1.0 - b).min(1.0), (1.0 + b).min(1.0));
        for fr in data.chunks_exact_mut(2) {
            if mono {
                let m = (fr[0] + fr[1]) * 0.5;
                fr[0] = m;
                fr[1] = m;
            }
            fr[0] *= gl;
            fr[1] *= gr;
        }
        let want = (sync_ms.min(20_000) as f32 * 0.001 * RATE) as usize * 2;
        if want == 0 {
            self.delay.clear();
            return;
        }
        // Verzögerungsleitung: auf die gewünschte Länge bringen, dann durchschieben.
        while self.delay.len() < want {
            self.delay.push_back(0.0);
        }
        while self.delay.len() > want {
            self.delay.pop_front();
        }
        for v in data.iter_mut() {
            self.delay.push_back(*v);
            *v = self.delay.pop_front().unwrap_or(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ducking_lowers_while_key_is_loud() {
        let mut fx = Fx::default();
        fx.duck.enabled = true;
        fx.duck.amount_db = -20.0;
        let mut x = TrackExtra::new();
        for _ in 0..100 {
            let mut d = vec![1.0f32; 960];
            x.duck(&fx, 0.5, &mut d);
        }
        let mut d = vec![1.0f32; 960];
        x.duck(&fx, 0.5, &mut d);
        assert!((d[959] - 0.1).abs() < 0.01, "{}", d[959]);
        for _ in 0..300 {
            let mut d = vec![1.0f32; 960];
            x.duck(&fx, 0.0, &mut d);
        }
        let mut d = vec![1.0f32; 960];
        x.duck(&fx, 0.0, &mut d);
        assert!(d[959] > 0.95);
    }

    #[test]
    fn extra_balance_mono_delay() {
        let mut x = TrackExtra::new();
        let mut d = vec![1.0, 0.0, 1.0, 0.0];
        x.place(true, 0.0, 0, &mut d);
        assert_eq!(d, vec![0.5, 0.5, 0.5, 0.5]);
        let mut d = vec![1.0, 1.0];
        x.place(false, -1.0, 0, &mut d);
        assert_eq!(d, vec![1.0, 0.0]);
        // 1 ms Versatz = 48 Frames Stille vorneweg.
        let mut x = TrackExtra::new();
        let mut d = vec![1.0f32; 200];
        x.place(false, 0.0, 1, &mut d);
        assert!(d[..96].iter().all(|v| *v == 0.0));
        assert!(d[96..].iter().all(|v| *v == 1.0));
    }

    #[test]
    fn extra_gain_invert_limiter_expander() {
        let mut fx = Fx::default();
        fx.gain_db = 6.0206;
        fx.invert = true;
        let mut x = TrackExtra::new();
        let mut d = vec![0.25, 0.25];
        x.pre(&fx, &mut d);
        assert!((d[0] + 0.5).abs() < 1e-3);
        fx.limiter.enabled = true;
        fx.limiter.threshold_db = -6.0;
        let mut d: Vec<f32> = sine(440.0, 4800).iter().map(|v| v * 2.0).collect();
        x.dynamics(&fx, &mut d);
        assert!(d.iter().fold(0.0f32, |a, b| a.max(b.abs())) <= 0.502);
        // Expander senkt leises Rauschen deutlich ab.
        let mut fx = Fx::default();
        fx.expander.enabled = true;
        let mut x = TrackExtra::new();
        let mut d: Vec<f32> = sine(440.0, 48_00).iter().map(|v| v * 0.002).collect();
        x.dynamics(&fx, &mut d);
        let tail = d[d.len() - 400..].iter().fold(0.0f32, |a, b| a.max(b.abs()));
        assert!(tail < 0.0005, "{tail}");
    }

    fn sine(freq: f32, frames: usize) -> Vec<f32> {
        (0..frames).flat_map(|i| {
            let v = (2.0 * PI * freq * i as f32 / RATE).sin() * 0.5;
            [v, v]
        }).collect()
    }

    #[test]
    fn all_presets_stay_finite_and_bounded() {
        for p in PRESETS {
            let mut fx = Fx::default();
            apply_preset(&mut fx, p);
            let mut dsp = TrackDsp::new();
            for _ in 0..50 {
                let mut buf = sine(220.0, 480);
                dsp.process(&fx, &mut buf);
                assert!(buf.iter().all(|v| v.is_finite() && v.abs() < 8.0), "Preset {p} explodiert");
            }
        }
    }

    #[test]
    fn natural_is_passthrough() {
        let fx = Fx::default();
        let mut dsp = TrackDsp::new();
        let src = sine(440.0, 480);
        let mut buf = src.clone();
        dsp.process(&fx, &mut buf);
        assert_eq!(src, buf);
    }

    #[test]
    fn pitch_up_raises_zero_crossings() {
        let mut fx = Fx::default();
        fx.pitch.enabled = true;
        fx.pitch.semitones = 12.0;
        let mut dsp = TrackDsp::new();
        let mut crossings = 0;
        for _ in 0..40 {
            let mut buf = sine(200.0, 480);
            dsp.process(&fx, &mut buf);
            crossings += buf.chunks(2).collect::<Vec<_>>().windows(2).filter(|w| (w[0][0] < 0.0) != (w[1][0] < 0.0)).count();
        }
        // 200 Hz über 0,4 s ergibt ~160 Nulldurchgänge, eine Oktave höher etwa doppelt so viele.
        assert!(crossings > 240, "nur {crossings} Nulldurchgänge");
    }
}
