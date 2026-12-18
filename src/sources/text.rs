//! Textquelle: rendert Text mit einer Systemschrift in ein RGBA-Bild.

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use std::sync::OnceLock;

const FONT_PATHS: &[&str] = &[
    "C:\\Windows\\Fonts\\segoeuib.ttf",
    "C:\\Windows\\Fonts\\seguisb.ttf",
    "C:\\Windows\\Fonts\\arialbd.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
];

fn font() -> Option<&'static FontVec> {
    static FONT: OnceLock<Option<FontVec>> = OnceLock::new();
    FONT.get_or_init(|| {
        FONT_PATHS.iter().find_map(|p| std::fs::read(p).ok().and_then(|d| FontVec::try_from_vec(d).ok()))
    })
    .as_ref()
}

pub fn render(text: &str, size: f32, color: [u8; 4], shadow: bool) -> Option<(u32, u32, Vec<u8>)> {
    let font = font()?;
    let scale = PxScale::from(size.clamp(6.0, 600.0));
    let sf = font.as_scaled(scale);
    let line_h = sf.height() + sf.line_gap();
    let lines: Vec<&str> = if text.is_empty() { vec![" "] } else { text.lines().collect() };

    let line_width = |line: &str| {
        let mut x = 0.0;
        let mut prev = None;
        for c in line.chars() {
            let id = font.glyph_id(c);
            if let Some(p) = prev {
                x += sf.kern(p, id);
            }
            x += sf.h_advance(id);
            prev = Some(id);
        }
        x
    };

    let pad = if shadow { (size * 0.08).ceil() + 2.0 } else { 2.0 };
    let width = lines.iter().map(|l| line_width(l)).fold(1.0f32, f32::max);
    let w = (width + pad * 2.0).ceil() as u32;
    let h = (line_h * lines.len() as f32 + pad * 2.0).ceil() as u32;
    let mut alpha = vec![0f32; (w * h) as usize];

    for (li, line) in lines.iter().enumerate() {
        let lw = line_width(line);
        let mut x = pad + (width - lw) / 2.0;
        let y = pad + sf.ascent() + li as f32 * line_h;
        let mut prev = None;
        for c in line.chars() {
            let id = font.glyph_id(c);
            if let Some(p) = prev {
                x += sf.kern(p, id);
            }
            let glyph = id.with_scale_and_position(scale, ab_glyph::point(x, y));
            if let Some(og) = font.outline_glyph(glyph) {
                let b = og.px_bounds();
                og.draw(|gx, gy, cov| {
                    let px = b.min.x as i32 + gx as i32;
                    let py = b.min.y as i32 + gy as i32;
                    if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                        let i = (py as u32 * w + px as u32) as usize;
                        alpha[i] = (alpha[i] + cov).min(1.0);
                    }
                });
            }
            x += sf.h_advance(id);
            prev = Some(id);
        }
    }

    let mut out = vec![0u8; (w * h * 4) as usize];
    let off = if shadow { (size * 0.04).max(1.0) as i32 } else { 0 };
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let i = (y as u32 * w + x as u32) as usize;
            let a = alpha[i];
            let sa = if shadow && x >= off && y >= off {
                alpha[((y - off) as u32 * w + (x - off) as u32) as usize] * 0.6
            } else {
                0.0
            };
            // Text über Schatten legen.
            let ta = a * color[3] as f32 / 255.0;
            let out_a = ta + sa * (1.0 - ta);
            if out_a <= 0.0 {
                continue;
            }
            let o = i * 4;
            for c in 0..3 {
                out[o + c] = ((color[c] as f32 * ta) / out_a).round().min(255.0) as u8;
            }
            out[o + 3] = (out_a * 255.0).round() as u8;
        }
    }
    Some((w, h, out))
}
