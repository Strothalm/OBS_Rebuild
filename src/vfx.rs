//! Videofilter auf RGBA-Bildern: Farbkorrektur, Chroma-Key, Weichzeichnen, Schärfen,
//! dazu Drehen in 90°-Schritten und Spiegeln.

use crate::model::{FilterKind, VideoFilter};

/// Wendet alle aktiven Filter nacheinander an. Gibt zurück, ob das Bild danach Transparenz hat.
pub fn apply(filters: &[VideoFilter], data: &mut [u8], w: u32, h: u32) -> bool {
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
        }
    }
    alpha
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
