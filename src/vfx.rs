//! Videofilter auf RGBA-Bildern: Farbkorrektur, Chroma-Key, Weichzeichnen, Schärfen,
//! dazu Drehen in 90°-Schritten und Spiegeln.

use crate::model::{FilterKind, MaskMode, VideoFilter};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

/// Braucht der Filtersatz laufend neue Bilder (auch wenn die Quelle steht)?
pub fn animated(filters: &[VideoFilter]) -> bool {
    filters.iter().any(|f| f.enabled && matches!(f.kind, FilterKind::Scroll { .. }))
}

/// Zusätzlicher Zuschnitt aus Filtern: links, oben, rechts, unten.
pub fn extra_crop(filters: &[VideoFilter]) -> [u32; 4] {
    let mut c = [0u32; 4];
    for f in filters.iter().filter(|f| f.enabled) {
        if let FilterKind::Crop { left, top, right, bottom } = f.kind {
            c[0] += left;
            c[1] += top;
            c[2] += right;
            c[3] += bottom;
        }
    }
    c
}

/// Renderverzögerung in Millisekunden (Summe, höchstens 500).
pub fn delay_ms(filters: &[VideoFilter]) -> u32 {
    filters.iter().filter(|f| f.enabled).map(|f| if let FilterKind::RenderDelay { ms } = f.kind { ms } else { 0 }).sum::<u32>().min(500)
}

/// Wendet alle aktiven Filter nacheinander an. Gibt zurück, ob das Bild danach Transparenz hat.
pub fn apply(filters: &[VideoFilter], data: &mut [u8], w: u32, h: u32) -> bool {
    apply_at(filters, data, w, h, 0.0)
}

/// Wie `apply`, mit Zeit in Sekunden für bewegte Filter (Scrollen).
pub fn apply_at(filters: &[VideoFilter], data: &mut [u8], w: u32, h: u32, t: f32) -> bool {
    let mut alpha = false;
    for f in filters.iter().filter(|f| f.enabled) {
        match &f.kind {
            FilterKind::ColorCorrection { brightness, contrast, gamma, saturation, hue } => {
                color_correction(data, *brightness, *contrast, *gamma, *saturation, *hue)
            }
            FilterKind::ChromaKey { color, similarity, smoothness, spill } => {
                chroma_key(data, *color, *similarity, *smoothness, *spill);
                alpha = true;
            }
            FilterKind::Blur { radius } => box_blur(data, w, h, radius.round().clamp(0.0, 40.0) as usize),
            FilterKind::Sharpen { amount } => sharpen(data, w, h, *amount),
            FilterKind::ColorKey { color, similarity, smoothness } => {
                color_key(data, *color, *similarity, *smoothness);
                alpha = true;
            }
            FilterKind::LumaKey { min, max, smooth_min, smooth_max } => {
                luma_key(data, *min, *max, *smooth_min, *smooth_max);
                alpha = true;
            }
            FilterKind::ImageMask { path, mode, color, opacity } => {
                if image_mask(data, w, h, path, *mode, *color, *opacity) && matches!(mode, MaskMode::AlphaFromAlpha | MaskMode::AlphaFromColor) {
                    alpha = true;
                }
            }
            FilterKind::Lut { path, amount } => apply_lut(data, path, *amount),
            FilterKind::Scroll { speed_x, speed_y } => scroll(data, w, h, speed_x * t, speed_y * t),
            // Werden im Compositor behandelt.
            FilterKind::Crop { .. } | FilterKind::RenderDelay { .. } => {}
        }
    }
    alpha
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if e1 <= e0 {
        return if x >= e0 { 1.0 } else { 0.0 };
    }
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn color_key(data: &mut [u8], key: [u8; 3], similarity: f32, smoothness: f32) {
    let k = [key[0] as f32 / 255.0, key[1] as f32 / 255.0, key[2] as f32 / 255.0];
    let sim = similarity.clamp(0.001, 1.0);
    let sm = smoothness.clamp(0.0, 1.0);
    for px in data.chunks_exact_mut(4) {
        let d = ((px[0] as f32 / 255.0 - k[0]).powi(2) + (px[1] as f32 / 255.0 - k[1]).powi(2) + (px[2] as f32 / 255.0 - k[2]).powi(2)).sqrt() / 3f32.sqrt();
        let a = smoothstep(sim, sim + sm, d);
        px[3] = (px[3] as f32 * a) as u8;
    }
}

fn luma_key(data: &mut [u8], min: f32, max: f32, smin: f32, smax: f32) {
    for px in data.chunks_exact_mut(4) {
        let y = (0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32) / 255.0;
        // Sichtbar zwischen min und max, weiche Kanten außen.
        let lo = if smin > 0.0 { smoothstep(min - smin, min, y) } else if y >= min { 1.0 } else { 0.0 };
        let hi = if smax > 0.0 { 1.0 - smoothstep(max, max + smax, y) } else if y <= max { 1.0 } else { 0.0 };
        px[3] = (px[3] as f32 * lo * hi) as u8;
    }
}

static MASKS: LazyLock<Mutex<HashMap<(String, u32, u32), Option<Arc<Vec<u8>>>>>> = LazyLock::new(Default::default);

/// Maskenbild auf w×h gestreckt laden (zwischengespeichert).
fn mask_image(path: &str, w: u32, h: u32) -> Option<Arc<Vec<u8>>> {
    let key = (path.to_string(), w, h);
    if let Some(m) = MASKS.lock().get(&key) {
        return m.clone();
    }
    let img = image::open(path).ok().map(|i| Arc::new(i.resize_exact(w, h, image::imageops::FilterType::Triangle).to_rgba8().into_raw()));
    let mut map = MASKS.lock();
    if map.len() > 32 {
        map.clear();
    }
    map.insert(key, img.clone());
    img
}

fn image_mask(data: &mut [u8], w: u32, h: u32, path: &str, mode: MaskMode, color: [u8; 3], opacity: f32) -> bool {
    if path.is_empty() {
        return false;
    }
    let Some(m) = mask_image(path, w, h) else { return false };
    let op = opacity.clamp(0.0, 1.0);
    let tint = [color[0] as f32 / 255.0, color[1] as f32 / 255.0, color[2] as f32 / 255.0];
    for (px, mp) in data.chunks_exact_mut(4).zip(m.chunks_exact(4)) {
        match mode {
            MaskMode::AlphaFromAlpha => px[3] = (px[3] as f32 * (1.0 - op + op * mp[3] as f32 / 255.0)) as u8,
            MaskMode::AlphaFromColor => {
                let y = (0.2126 * mp[0] as f32 + 0.7152 * mp[1] as f32 + 0.0722 * mp[2] as f32) / 255.0;
                px[3] = (px[3] as f32 * (1.0 - op + op * y)) as u8;
            }
            MaskMode::Multiply | MaskMode::Add | MaskMode::Subtract => {
                let a = op * mp[3] as f32 / 255.0;
                for c in 0..3 {
                    let s = px[c] as f32;
                    let v = mp[c] as f32 * tint[c];
                    let r = match mode {
                        MaskMode::Multiply => s * v / 255.0,
                        MaskMode::Add => s + v,
                        _ => s - v,
                    };
                    px[c] = (s + (r - s) * a).clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
    true
}

/// 3D-Farbtabelle (Würfel mit `size`³ Einträgen, Rot läuft am schnellsten).
pub struct Lut {
    size: usize,
    data: Vec<[f32; 3]>,
    /// Vorgerechnet: 64×64×64 Einträge für schnelles Nachschlagen.
    fast: std::sync::OnceLock<Vec<[u8; 3]>>,
}

static LUTS: LazyLock<Mutex<HashMap<String, Option<Arc<Lut>>>>> = LazyLock::new(Default::default);

/// .cube-Datei (Adobe/Resolve) einlesen.
pub fn parse_cube(text: &str) -> Option<Lut> {
    let mut size = 0usize;
    let mut data = vec![];
    let (mut dmin, mut dmax) = ([0f32; 3], [1f32; 3]);
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(v) = l.strip_prefix("LUT_3D_SIZE") {
            size = v.trim().parse().ok()?;
            continue;
        }
        let parse3 = |v: &str| -> Option<[f32; 3]> {
            let mut it = v.split_whitespace().map(|x| x.parse::<f32>());
            Some([it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?])
        };
        if let Some(v) = l.strip_prefix("DOMAIN_MIN") {
            dmin = parse3(v)?;
            continue;
        }
        if let Some(v) = l.strip_prefix("DOMAIN_MAX") {
            dmax = parse3(v)?;
            continue;
        }
        if l.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
            continue; // TITLE, LUT_1D_SIZE …
        }
        if let Some(rgb) = parse3(l) {
            data.push([
                (rgb[0] - dmin[0]) / (dmax[0] - dmin[0]).max(1e-6),
                (rgb[1] - dmin[1]) / (dmax[1] - dmin[1]).max(1e-6),
                (rgb[2] - dmin[2]) / (dmax[2] - dmin[2]).max(1e-6),
            ]);
        }
    }
    (size >= 2 && data.len() == size * size * size).then_some(Lut { size, data, fast: Default::default() })
}

/// OBS-PNG-LUT: 512×512 mit 8×8 Kacheln zu je 64×64 (Blau wählt die Kachel).
fn parse_png_lut(path: &str) -> Option<Lut> {
    let img = image::open(path).ok()?.to_rgb8();
    let (w, h) = img.dimensions();
    let tiles = (w as f32).cbrt().round() as u32; // 512 → 8
    let size = (tiles * tiles) as usize; // 64
    if w != h || (tiles * tiles * tiles) != w || size < 2 {
        return None;
    }
    let mut data = vec![[0f32; 3]; size * size * size];
    for b in 0..size {
        let (tx, ty) = (b as u32 % tiles, b as u32 / tiles);
        for g in 0..size {
            for r in 0..size {
                let p = img.get_pixel(tx * size as u32 + r as u32, ty * size as u32 + g as u32);
                data[r + g * size + b * size * size] = [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0];
            }
        }
    }
    Some(Lut { size, data, fast: Default::default() })
}

fn lut_for(path: &str) -> Option<Arc<Lut>> {
    if let Some(l) = LUTS.lock().get(path) {
        return l.clone();
    }
    let lower = path.to_lowercase();
    let lut = if lower.ends_with(".cube") {
        std::fs::read_to_string(path).ok().and_then(|t| parse_cube(&t))
    } else {
        parse_png_lut(path)
    }
    .map(Arc::new);
    LUTS.lock().insert(path.to_string(), lut.clone());
    lut
}

impl Lut {
    pub fn table(&self) -> &[[u8; 3]] {
        self.fast.get_or_init(|| {
            (0..64 * 64 * 64)
                .map(|i| {
                    let o = self.sample((i & 63) as f32 / 63.0, ((i >> 6) & 63) as f32 / 63.0, (i >> 12) as f32 / 63.0);
                    [(o[0] * 255.0).round().clamp(0.0, 255.0) as u8, (o[1] * 255.0).round().clamp(0.0, 255.0) as u8, (o[2] * 255.0).round().clamp(0.0, 255.0) as u8]
                })
                .collect()
        })
    }

    /// Trilinear nachschlagen (Werte 0..1).
    pub fn sample(&self, r: f32, g: f32, b: f32) -> [f32; 3] {
        let n = self.size;
        let f = |v: f32| {
            let x = v.clamp(0.0, 1.0) * (n - 1) as f32;
            let i = (x.floor() as usize).min(n - 2);
            (i, x - i as f32)
        };
        let (ri, rf) = f(r);
        let (gi, gf) = f(g);
        let (bi, bf) = f(b);
        let at = |r: usize, g: usize, b: usize| self.data[r + g * n + b * n * n];
        let mut out = [0f32; 3];
        for c in 0..3 {
            let c00 = at(ri, gi, bi)[c] * (1.0 - rf) + at(ri + 1, gi, bi)[c] * rf;
            let c10 = at(ri, gi + 1, bi)[c] * (1.0 - rf) + at(ri + 1, gi + 1, bi)[c] * rf;
            let c01 = at(ri, gi, bi + 1)[c] * (1.0 - rf) + at(ri + 1, gi, bi + 1)[c] * rf;
            let c11 = at(ri, gi + 1, bi + 1)[c] * (1.0 - rf) + at(ri + 1, gi + 1, bi + 1)[c] * rf;
            let c0 = c00 * (1.0 - gf) + c10 * gf;
            let c1 = c01 * (1.0 - gf) + c11 * gf;
            out[c] = c0 * (1.0 - bf) + c1 * bf;
        }
        out
    }
}

fn apply_lut(data: &mut [u8], path: &str, amount: f32) {
    if path.is_empty() {
        return;
    }
    let Some(lut) = lut_for(path) else { return };
    let table = lut.table();
    let a = (amount.clamp(0.0, 1.0) * 256.0) as u32;
    for px in data.chunks_exact_mut(4) {
        // 6 Bit je Kanal mit Rundung: Abweichung höchstens ±2 von 255.
        let q = |v: u8| ((v as u32 * 63 + 127) / 255) as usize;
        let o = table[q(px[0]) | (q(px[1]) << 6) | (q(px[2]) << 12)];
        for c in 0..3 {
            px[c] = ((px[c] as u32 * (256 - a) + o[c] as u32 * a) >> 8) as u8;
        }
    }
}

fn scroll(data: &mut [u8], w: u32, h: u32, dx: f32, dy: f32) {
    let (w, h) = (w as i64, h as i64);
    let ox = (dx.round() as i64).rem_euclid(w.max(1));
    let oy = (dy.round() as i64).rem_euclid(h.max(1));
    if ox == 0 && oy == 0 {
        return;
    }
    let src = data.to_vec();
    let row = (w * 4) as usize;
    for y in 0..h {
        let sy = (y + oy) % h;
        let d = &mut data[(y as usize) * row..(y as usize + 1) * row];
        let s = &src[(sy as usize) * row..(sy as usize + 1) * row];
        let split = (ox * 4) as usize;
        d[..row - split].copy_from_slice(&s[split..]);
        d[row - split..].copy_from_slice(&s[..split]);
    }
}

fn color_correction(data: &mut [u8], brightness: f32, contrast: f32, gamma: f32, saturation: f32, hue: f32) {
    // Nachschlagetabelle für Helligkeit, Kontrast und Gamma.
    let g = 2f32.powf(-gamma.clamp(-1.0, 1.0) * 1.5);
    let c = (contrast.clamp(-1.0, 1.0) + 1.0).powf(2.0);
    let lut: Vec<f32> = (0..256)
        .map(|v| {
            let x = (v as f32 / 255.0).powf(g);
            ((x - 0.5) * c + 0.5 + brightness.clamp(-1.0, 1.0) * 0.5).clamp(0.0, 1.0)
        })
        .collect();
    let (sin, cos) = hue.to_radians().sin_cos();
    // Farbton-Drehung um die Grauachse (Rodrigues-Matrix).
    let k = 1.0 / 3.0;
    let sq = (1.0f32 / 3.0).sqrt();
    let m = [
        [cos + (1.0 - cos) * k, k * (1.0 - cos) - sq * sin, k * (1.0 - cos) + sq * sin],
        [k * (1.0 - cos) + sq * sin, cos + k * (1.0 - cos), k * (1.0 - cos) - sq * sin],
        [k * (1.0 - cos) - sq * sin, k * (1.0 - cos) + sq * sin, cos + k * (1.0 - cos)],
    ];
    let rotate = hue.abs() > 0.01;
    let sat = saturation.clamp(0.0, 3.0);
    for px in data.chunks_exact_mut(4) {
        let mut r = lut[px[0] as usize];
        let mut gg = lut[px[1] as usize];
        let mut b = lut[px[2] as usize];
        if rotate {
            let (r0, g0, b0) = (r, gg, b);
            r = m[0][0] * r0 + m[0][1] * g0 + m[0][2] * b0;
            gg = m[1][0] * r0 + m[1][1] * g0 + m[1][2] * b0;
            b = m[2][0] * r0 + m[2][1] * g0 + m[2][2] * b0;
        }
        if (sat - 1.0).abs() > 0.001 {
            let l = 0.2126 * r + 0.7152 * gg + 0.0722 * b;
            r = l + (r - l) * sat;
            gg = l + (gg - l) * sat;
            b = l + (b - l) * sat;
        }
        px[0] = (r.clamp(0.0, 1.0) * 255.0) as u8;
        px[1] = (gg.clamp(0.0, 1.0) * 255.0) as u8;
        px[2] = (b.clamp(0.0, 1.0) * 255.0) as u8;
    }
}

fn to_cbcr(r: f32, g: f32, b: f32) -> (f32, f32) {
    (-0.1146 * r - 0.3854 * g + 0.5 * b, 0.5 * r - 0.4542 * g - 0.0458 * b)
}

fn chroma_key(data: &mut [u8], key: [u8; 3], similarity: f32, smoothness: f32, spill: f32) {
    let (kr, kg, kb) = (key[0] as f32 / 255.0, key[1] as f32 / 255.0, key[2] as f32 / 255.0);
    let (kcb, kcr) = to_cbcr(kr, kg, kb);
    let sim = similarity.clamp(0.001, 1.0) * 0.5;
    let smooth = smoothness.clamp(0.001, 1.0) * 0.5;
    // Welcher Kanal ist die Schlüsselfarbe? (für die Farbüberlauf-Reduktion)
    let dominant = if kg >= kr && kg >= kb { 1 } else if kb >= kr { 2 } else { 0 };
    for px in data.chunks_exact_mut(4) {
        let (r, g, b) = (px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0);
        let (cb, cr) = to_cbcr(r, g, b);
        let d = ((cb - kcb).powi(2) + (cr - kcr).powi(2)).sqrt();
        let a = ((d - sim) / smooth).clamp(0.0, 1.0);
        px[3] = ((px[3] as f32) * a) as u8;
        if spill > 0.0 && a > 0.0 {
            // Grünstich an Kanten abschwächen.
            let others = match dominant {
                1 => (r + b) / 2.0,
                2 => (r + g) / 2.0,
                _ => (g + b) / 2.0,
            };
            let ch = dominant;
            let v = px[ch] as f32 / 255.0;
            if v > others {
                let nv = v - (v - others) * spill.clamp(0.0, 1.0) * (1.0 - a * 0.5);
                px[ch] = (nv * 255.0) as u8;
            }
        }
    }
}

fn box_blur(data: &mut [u8], w: u32, h: u32, r: usize) {
    if r == 0 || w == 0 || h == 0 {
        return;
    }
    let (w, h) = (w as usize, h as usize);
    let mut tmp = vec![0u8; data.len()];
    // Zwei Durchgänge (waagerecht, senkrecht) mit gleitender Summe, zweimal für weicheres Ergebnis.
    for _ in 0..2 {
        for y in 0..h {
            let row = y * w * 4;
            for c in 0..4 {
                let mut sum: u32 = 0;
                for x in 0..=r.min(w - 1) {
                    sum += data[row + x * 4 + c] as u32;
                }
                sum += data[row + c] as u32 * r as u32;
                for x in 0..w {
                    tmp[row + x * 4 + c] = (sum / (2 * r as u32 + 1)) as u8;
                    let add = (x + r + 1).min(w - 1);
                    let sub = x.saturating_sub(r);
                    sum += data[row + add * 4 + c] as u32;
                    sum -= data[row + sub * 4 + c] as u32;
                }
            }
        }
        for x in 0..w {
            for c in 0..4 {
                let mut sum: u32 = 0;
                for y in 0..=r.min(h - 1) {
                    sum += tmp[(y * w + x) * 4 + c] as u32;
                }
                sum += tmp[x * 4 + c] as u32 * r as u32;
                for y in 0..h {
                    data[(y * w + x) * 4 + c] = (sum / (2 * r as u32 + 1)) as u8;
                    let add = (y + r + 1).min(h - 1);
                    let sub = y.saturating_sub(r);
                    sum += tmp[(add * w + x) * 4 + c] as u32;
                    sum -= tmp[(sub * w + x) * 4 + c] as u32;
                }
            }
        }
    }
}

fn sharpen(data: &mut [u8], w: u32, h: u32, amount: f32) {
    if amount <= 0.0 || w < 3 || h < 3 {
        return;
    }
    let src = data.to_vec();
    let (w, h) = (w as usize, h as usize);
    let a = amount.clamp(0.0, 2.0);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = (y * w + x) * 4;
            for c in 0..3 {
                let n = src[i - 4 + c] as f32 + src[i + 4 + c] as f32 + src[i - w * 4 + c] as f32 + src[i + w * 4 + c] as f32;
                let v = src[i + c] as f32 * (1.0 + 4.0 * a) - n * a;
                data[i + c] = v.clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Dreht (90°-Schritte) und spiegelt. Liefert das neue Bild und seine Größe.
/// Um einen beliebigen Winkel drehen (bilinear, Ränder durchsichtig). Liefert neue Größe.
pub fn rotate_free(src: &[u8], w: u32, h: u32, deg: f32, out: &mut Vec<u8>) -> (u32, u32) {
    let (s, c) = deg.to_radians().sin_cos();
    let (fw, fh) = (w as f32, h as f32);
    let nw = (fw * c.abs() + fh * s.abs()).ceil().max(1.0) as u32;
    let nh = (fw * s.abs() + fh * c.abs()).ceil().max(1.0) as u32;
    out.clear();
    out.resize((nw * nh * 4) as usize, 0);
    let (cx, cy) = (fw / 2.0, fh / 2.0);
    let (ncx, ncy) = (nw as f32 / 2.0, nh as f32 / 2.0);
    let px = |x: i32, y: i32| -> [f32; 4] {
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
            return [0.0; 4];
        }
        let i = ((y as u32 * w + x as u32) * 4) as usize;
        [src[i] as f32, src[i + 1] as f32, src[i + 2] as f32, src[i + 3] as f32]
    };
    for y in 0..nh {
        for x in 0..nw {
            // Rückwärts drehen: woher im Original kommt dieses Pixel?
            let dx = x as f32 + 0.5 - ncx;
            let dy = y as f32 + 0.5 - ncy;
            let sx = c * dx + s * dy + cx - 0.5;
            let sy = -s * dx + c * dy + cy - 0.5;
            if sx < -1.0 || sy < -1.0 || sx > fw || sy > fh {
                continue;
            }
            let (x0, y0) = (sx.floor() as i32, sy.floor() as i32);
            let (tx, ty) = (sx - x0 as f32, sy - y0 as f32);
            let (a, b, cc, d) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
            let o = ((y * nw + x) * 4) as usize;
            // Mit Alpha gewichtet mischen, damit Kanten nicht dunkel werden.
            let wts = [(1.0 - tx) * (1.0 - ty) * a[3], tx * (1.0 - ty) * b[3], (1.0 - tx) * ty * cc[3], tx * ty * d[3]];
            let wsum: f32 = wts.iter().sum();
            let alpha = (1.0 - tx) * (1.0 - ty) * a[3] + tx * (1.0 - ty) * b[3] + (1.0 - tx) * ty * cc[3] + tx * ty * d[3];
            if wsum > 0.0 {
                for k in 0..3 {
                    out[o + k] = ((a[k] * wts[0] + b[k] * wts[1] + cc[k] * wts[2] + d[k] * wts[3]) / wsum).round() as u8;
                }
            }
            out[o + 3] = alpha.round().clamp(0.0, 255.0) as u8;
        }
    }
    (nw, nh)
}

pub fn orient(src: &[u8], w: u32, h: u32, rotation: u16, flip_h: bool, flip_v: bool, out: &mut Vec<u8>) -> (u32, u32) {
    let rot = (rotation / 90) % 4;
    let (ow, oh) = if rot % 2 == 1 { (h, w) } else { (w, h) };
    out.resize((ow * oh * 4) as usize, 0);
    let (w, h, ow, oh) = (w as usize, h as usize, ow as usize, oh as usize);
    for oy in 0..oh {
        for ox in 0..ow {
            let mut x = if flip_h { ow - 1 - ox } else { ox };
            let mut y = if flip_v { oh - 1 - oy } else { oy };
            // Zielpunkt zurück auf die Quelle abbilden.
            let (sx, sy) = match rot {
                1 => (y, h - 1 - x),
                2 => (w - 1 - x, h - 1 - y),
                3 => (w - 1 - y, x),
                _ => (x, y),
            };
            let _ = (&mut x, &mut y);
            let si = (sy * w + sx) * 4;
            let di = (oy * ow + ox) * 4;
            out[di..di + 4].copy_from_slice(&src[si..si + 4]);
        }
    }
    (ow as u32, oh as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vf(kind: FilterKind) -> VideoFilter {
        VideoFilter { id: 1, name: String::new(), enabled: true, kind }
    }

    #[test]
    fn color_and_luma_key() {
        let mut d = vec![0, 255, 0, 255, 200, 50, 50, 255];
        apply(&[vf(FilterKind::ColorKey { color: [0, 255, 0], similarity: 0.2, smoothness: 0.05 })], &mut d, 2, 1);
        assert_eq!(d[3], 0);
        assert_eq!(d[7], 255);
        let mut d = vec![10, 10, 10, 255, 250, 250, 250, 255, 128, 128, 128, 255];
        apply(&[vf(FilterKind::LumaKey { min: 0.2, max: 0.8, smooth_min: 0.0, smooth_max: 0.0 })], &mut d, 3, 1);
        assert_eq!((d[3], d[7], d[11]), (0, 0, 255));
    }

    #[test]
    fn cube_lut_and_scroll() {
        // Invertierende 2er-LUT.
        let cube = "LUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n";
        let lut = parse_cube(cube).unwrap();
        let o = lut.sample(1.0, 0.0, 0.0);
        assert!((o[0] - 0.0).abs() < 1e-5 && (o[1] - 1.0).abs() < 1e-5 && (o[2] - 1.0).abs() < 1e-5);
        let o = lut.sample(0.5, 0.5, 0.5);
        assert!((o[0] - 0.5).abs() < 1e-5);
        // Scrollen um 1 Pixel nach links mit Umlauf.
        let mut d = vec![1, 1, 1, 255, 2, 2, 2, 255, 3, 3, 3, 255];
        apply_at(&[vf(FilterKind::Scroll { speed_x: 1.0, speed_y: 0.0 })], &mut d, 3, 1, 1.0);
        assert_eq!((d[0], d[4], d[8]), (2, 3, 1));
        assert_eq!(extra_crop(&[vf(FilterKind::Crop { left: 5, top: 1, right: 2, bottom: 0 })]), [5, 1, 2, 0]);
        assert_eq!(delay_ms(&[vf(FilterKind::RenderDelay { ms: 900 })]), 500);
    }
    use crate::model::VideoFilter;

    fn filt(kind: FilterKind) -> Vec<VideoFilter> {
        vec![VideoFilter { id: 1, name: "x".into(), enabled: true, kind }]
    }

    #[test]
    fn chroma_key_removes_green_keeps_skin() {
        let mut d = vec![0, 255, 0, 255, 220, 170, 140, 255];
        let alpha = apply(&filt(FilterKind::ChromaKey { color: [0, 255, 0], similarity: 0.4, smoothness: 0.08, spill: 0.1 }), &mut d, 2, 1);
        assert!(alpha);
        assert!(d[3] < 10, "Grün sollte durchsichtig sein: {}", d[3]);
        assert!(d[7] > 245, "Hautton sollte bleiben: {}", d[7]);
    }

    #[test]
    fn neutral_color_correction_changes_little() {
        let src: Vec<u8> = (0..64).flat_map(|i| [i * 4, 255 - i * 4, 128, 255]).collect();
        let mut d = src.clone();
        apply(&filt(FilterKind::ColorCorrection { brightness: 0.0, contrast: 0.0, gamma: 0.0, saturation: 1.0, hue: 0.0 }), &mut d, 64, 1);
        for (a, b) in src.iter().zip(d.iter()) {
            assert!((*a as i32 - *b as i32).abs() <= 1);
        }
    }

    #[test]
    fn rotate_and_flip() {
        // 2×1: rot, blau
        let src = vec![255, 0, 0, 255, 0, 0, 255, 255];
        let mut out = vec![];
        assert_eq!(orient(&src, 2, 1, 90, false, false, &mut out), (1, 2));
        // 90° im Uhrzeigersinn: oben rot, unten blau
        assert_eq!(&out[0..3], &[255, 0, 0]);
        assert_eq!(&out[4..7], &[0, 0, 255]);
        orient(&src, 2, 1, 0, true, false, &mut out);
        assert_eq!(&out[0..3], &[0, 0, 255]);
        orient(&src, 2, 1, 180, false, false, &mut out);
        assert_eq!(&out[0..3], &[0, 0, 255]);
    }

    #[test]
    fn blur_keeps_size_and_smooths() {
        let mut d = vec![0u8; 9 * 9 * 4];
        let c = (4 * 9 + 4) * 4;
        d[c] = 255;
        apply(&filt(FilterKind::Blur { radius: 1.0 }), &mut d, 9, 9);
        assert!(d[c] < 255 && d[c] > 0);
        assert!(d[c + 4] > 0);
    }
}
