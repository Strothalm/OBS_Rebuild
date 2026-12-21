//! Textquelle wie „Text (GDI+)“ in OBS: Schriftart, Text aus Datei (auch Chatlog-Modus),
//! Groß-/Kleinschreibung, Farbverlauf, Hintergrund, Ausrichtung, Kontur, Schatten,
//! eigene Größe mit Umbruch und senkrechter Text.

use crate::model::{HAlign, TextCase, TextExt, VAlign};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

const FONT_PATHS: &[&str] = &[
    "C:\\Windows\\Fonts\\segoeuib.ttf",
    "C:\\Windows\\Fonts\\seguisb.ttf",
    "C:\\Windows\\Fonts\\arialbd.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    // macOS / iPadOS
    "/System/Library/Fonts/Core/Avenir Next.ttc",
    "/System/Library/Fonts/Core/HelveticaNeue.ttc",
    "/System/Library/Fonts/Core/Helvetica.ttc",
    "/System/Library/Fonts/HelveticaNeue.ttc",
    "/System/Library/Fonts/Helvetica.ttc",
];

static FONTS: LazyLock<Mutex<HashMap<String, Option<FontArc>>>> = LazyLock::new(Default::default);

/// Schrift laden (leer = Standardschrift). Bleibt im Speicher.
pub fn font(path: &str) -> Option<FontArc> {
    let mut map = FONTS.lock();
    if let Some(f) = map.get(path) {
        return f.clone();
    }
    let f = if path.is_empty() {
        font_default()
    } else {
        std::fs::read(path).ok().and_then(|d| FontArc::try_from_vec(d).ok()).or_else(font_default)
    };
    map.insert(path.to_string(), f.clone());
    f
}

fn font_default() -> Option<FontArc> {
    FONT_PATHS
        .iter()
        .find_map(|p| std::fs::read(p).ok().and_then(|d| FontArc::try_from_vec(d).ok()))
        .or_else(|| {
            // Sonst eine installierte Schrift (bevorzugt fett), zuletzt die eingebaute Schrift.
            let all = list_fonts();
            let pick = all.iter().find(|(n, _)| n.to_lowercase().contains("bold")).or(all.first());
            pick.and_then(|(_, p)| std::fs::read(p).ok()).and_then(|d| FontArc::try_from_vec(d).ok())
        })
        .or_else(|| FontArc::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).ok())
}

/// Installierte Schriften: (Anzeigename, Datei), nach Name sortiert.
pub fn list_fonts() -> Vec<(String, String)> {
    static CACHE: LazyLock<Vec<(String, String)>> = LazyLock::new(scan_fonts);
    CACHE.clone()
}

fn scan_fonts() -> Vec<(String, String)> {
    let mut stack: Vec<std::path::PathBuf> = vec![];
    if cfg!(windows) {
        stack.push("C:\\Windows\\Fonts".into());
        if let Ok(l) = std::env::var("LOCALAPPDATA") {
            stack.push(std::path::Path::new(&l).join("Microsoft\\Windows\\Fonts"));
        }
    } else if cfg!(any(target_os = "ios", target_os = "macos")) {
        stack.push("/System/Library/Fonts".into());
        stack.push("/Library/Fonts".into());
    } else {
        stack.push("/usr/share/fonts".into());
        stack.push("/usr/local/share/fonts".into());
    }
    let mut out = vec![];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
            if ext != "ttf" && ext != "otf" && ext != "ttc" {
                continue;
            }
            let name = std::fs::read(&p)
                .ok()
                .and_then(|data| font_name(&data))
                .unwrap_or_else(|| p.file_stem().unwrap_or_default().to_string_lossy().to_string());
            out.push((name, p.to_string_lossy().to_string()));
        }
    }
    out.sort_by_key(|(n, _)| n.to_lowercase());
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// „Arial Bold“ usw. aus der Namenstabelle der Schrift.
fn font_name(data: &[u8]) -> Option<String> {
    let face = ttf_parser::Face::parse(data, 0).ok()?;
    let get = |id: u16| face.names().into_iter().filter(|n| n.name_id == id && n.is_unicode()).find_map(|n| n.to_string());
    get(4).or_else(|| Some(format!("{} {}", get(1)?, get(2).unwrap_or_default()).trim().to_string()))
}

/// Text nach Groß-/Kleinschreibung umwandeln.
pub fn apply_case(s: &str, c: TextCase) -> String {
    match c {
        TextCase::None => s.to_string(),
        TextCase::Upper => s.to_uppercase(),
        TextCase::Lower => s.to_lowercase(),
        TextCase::Title => {
            let mut out = String::with_capacity(s.len());
            let mut start = true;
            for ch in s.chars() {
                if start && ch.is_alphabetic() {
                    out.extend(ch.to_uppercase());
                    start = false;
                } else {
                    out.extend(ch.to_lowercase());
                    if ch.is_whitespace() || ch == '-' {
                        start = true;
                    }
                }
            }
            out
        }
    }
}

/// Text aus Datei lesen; im Chatlog-Modus nur die letzten Zeilen.
pub fn read_text_file(path: &str, chatlog: bool, lines: u32) -> String {
    let raw = std::fs::read(path).unwrap_or_default();
    // UTF-8 oder UTF-16 (Windows-Editor).
    let text = if raw.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = raw[2..].chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw)).to_string()
    };
    let text = text.replace("\r\n", "\n");
    if chatlog {
        let v: Vec<&str> = text.lines().collect();
        let n = lines.max(1) as usize;
        v[v.len().saturating_sub(n)..].join("\n")
    } else {
        text.trim_end_matches('\n').to_string()
    }
}

/// Bisheriger einfacher Aufruf.
pub fn render(text: &str, size: f32, color: [u8; 4], shadow: bool) -> Option<(u32, u32, Vec<u8>)> {
    render_ext(text, size, color, shadow, &TextExt::default())
}

struct Laid {
    /// (Zeichen, x, Grundlinie y)
    glyphs: Vec<(ab_glyph::GlyphId, f32, f32)>,
    w: f32,
    h: f32,
}

/// Zeilen umbrechen, so dass jede höchstens `max_w` breit ist.
fn wrap_lines<F: Fn(&str) -> f32>(lines: Vec<String>, max_w: f32, width: F) -> Vec<String> {
    let mut out = vec![];
    for line in lines {
        if width(&line) <= max_w {
            out.push(line);
            continue;
        }
        let mut cur = String::new();
        for word in line.split(' ') {
            let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if width(&cand) <= max_w {
                cur = cand;
            } else if cur.is_empty() {
                // Sehr langes Wort zeichenweise trennen.
                let mut piece = String::new();
                for ch in word.chars() {
                    let c2 = format!("{piece}{ch}");
                    if width(&c2) > max_w && !piece.is_empty() {
                        out.push(std::mem::take(&mut piece));
                    }
                    piece.push(ch);
                }
                cur = piece;
            } else {
                out.push(std::mem::replace(&mut cur, word.to_string()));
            }
        }
        out.push(cur);
    }
    out
}

pub fn render_ext(text: &str, size: f32, color: [u8; 4], shadow: bool, ext: &TextExt) -> Option<(u32, u32, Vec<u8>)> {
    let font = font(&ext.font)?;
    let size = size.clamp(6.0, 600.0);
    let scale = PxScale::from(size);
    let sf = font.as_scaled(scale);
    let line_h = sf.height() + sf.line_gap();
    let text = apply_case(text, ext.case);
    let mut lines: Vec<String> = if text.is_empty() { vec![" ".into()] } else { text.split('\n').map(String::from).collect() };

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

    let outline = if ext.outline { ext.outline_size.clamp(0.5, 40.0) } else { 0.0 };
    let pad = (if shadow { (size * 0.08).ceil() + 2.0 } else { 2.0 }) + outline.ceil();
    if let (Some((ew, _)), true, false) = (ext.extents, ext.wrap, ext.vertical) {
        lines = wrap_lines(lines, (ew as f32 - pad * 2.0).max(size), line_width);
    }

    // Layout: waagerecht Zeile für Zeile, senkrecht Spalte für Spalte (ein Zeichen pro Zeile).
    let laid = if ext.vertical {
        let col_w = lines.iter().flat_map(|l| l.chars()).map(|c| sf.h_advance(font.glyph_id(c))).fold(size * 0.6, f32::max);
        let max_chars = lines.iter().map(|l| l.chars().count()).max().unwrap_or(1).max(1);
        let mut g = vec![];
        for (li, line) in lines.iter().enumerate() {
            for (ci, c) in line.chars().enumerate() {
                let id = font.glyph_id(c);
                let adv = sf.h_advance(id);
                g.push((id, li as f32 * col_w + (col_w - adv) / 2.0, sf.ascent() + ci as f32 * line_h));
            }
        }
        Laid { glyphs: g, w: col_w * lines.len() as f32, h: line_h * max_chars as f32 }
    } else {
        let width = lines.iter().map(|l| line_width(l)).fold(1.0f32, f32::max);
        let mut g = vec![];
        for (li, line) in lines.iter().enumerate() {
            let lw = line_width(line);
            let mut x = match ext.align {
                HAlign::Left => 0.0,
                HAlign::Center => (width - lw) / 2.0,
                HAlign::Right => width - lw,
            };
            let y = sf.ascent() + li as f32 * line_h;
            let mut prev = None;
            for c in line.chars() {
                let id = font.glyph_id(c);
                if let Some(p) = prev {
                    x += sf.kern(p, id);
                }
                g.push((id, x, y));
                x += sf.h_advance(id);
                prev = Some(id);
            }
        }
        Laid { glyphs: g, w: width, h: line_h * lines.len() as f32 }
    };

    let content_w = laid.w + pad * 2.0;
    let content_h = laid.h + pad * 2.0;
    let (w, h) = match ext.extents {
        Some((ew, eh)) => (ew.clamp(2, 8192), eh.clamp(2, 8192)),
        None => (content_w.ceil().clamp(2.0, 8192.0) as u32, content_h.ceil().clamp(2.0, 8192.0) as u32),
    };
    // Versatz für die Ausrichtung im festen Rahmen.
    let ox = match (ext.extents, ext.align) {
        (Some(_), HAlign::Center) => (w as f32 - content_w) / 2.0,
        (Some(_), HAlign::Right) => w as f32 - content_w,
        _ => 0.0,
    } + pad;
    let oy = match (ext.extents, ext.valign) {
        (Some(_), VAlign::Middle) => (h as f32 - content_h) / 2.0,
        (Some(_), VAlign::Bottom) => h as f32 - content_h,
        _ => 0.0,
    } + pad;

    let mut alpha = vec![0f32; (w * h) as usize];
    for &(id, x, y) in &laid.glyphs {
        let glyph = id.with_scale_and_position(scale, ab_glyph::point(ox + x, oy + y));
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
    }
    if !ext.antialias {
        for a in alpha.iter_mut() {
            *a = if *a >= 0.5 { 1.0 } else { 0.0 };
        }
    }
    let outline_a = if outline > 0.0 { dilate(&alpha, w, h, outline) } else { vec![] };

    let mut out = vec![0u8; (w * h * 4) as usize];
    let off = if shadow { (size * 0.04).max(1.0) as i32 } else { 0 };
    let text_top = oy;
    let text_bottom = (oy + laid.h).max(text_top + 1.0);
    // „Quelle über Ziel“ mit nicht vormultiplizierten Farben.
    let over = |dst: &mut [f32; 4], c: [f32; 3], a: f32| {
        if a <= 0.0 {
            return;
        }
        let out_a = a + dst[3] * (1.0 - a);
        for k in 0..3 {
            dst[k] = (c[k] * a + dst[k] * dst[3] * (1.0 - a)) / out_a.max(1e-6);
        }
        dst[3] = out_a;
    };
    let bg = [ext.bg[0] as f32, ext.bg[1] as f32, ext.bg[2] as f32];
    let bga = ext.bg[3] as f32 / 255.0;
    let oc = [ext.outline_color[0] as f32, ext.outline_color[1] as f32, ext.outline_color[2] as f32];
    let oca = ext.outline_color[3] as f32 / 255.0;
    for y in 0..h as i32 {
        // Farbverlauf von oben (Farbe 1) nach unten (Farbe 2) über den Textblock.
        let t = if ext.gradient { ((y as f32 - text_top) / (text_bottom - text_top)).clamp(0.0, 1.0) } else { 0.0 };
        let lerp = |a: u8, b: u8| a as f32 + (b as f32 - a as f32) * t;
        let tc = [lerp(color[0], ext.color2[0]), lerp(color[1], ext.color2[1]), lerp(color[2], ext.color2[2])];
        let ta_mul = lerp(color[3], if ext.gradient { ext.color2[3] } else { color[3] }) / 255.0;
        for x in 0..w as i32 {
            let i = (y as u32 * w + x as u32) as usize;
            let mut px = [0f32; 4];
            over(&mut px, bg, bga);
            if shadow && x >= off && y >= off {
                let si = ((y - off) as u32 * w + (x - off) as u32) as usize;
                let src = if outline > 0.0 { outline_a[si] } else { alpha[si] };
                over(&mut px, [0.0, 0.0, 0.0], src * 0.6);
            }
            if outline > 0.0 {
                over(&mut px, oc, outline_a[i] * oca);
            }
            over(&mut px, tc, alpha[i] * ta_mul);
            let o = i * 4;
            for k in 0..3 {
                out[o + k] = px[k].round().clamp(0.0, 255.0) as u8;
            }
            out[o + 3] = (px[3] * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    Some((w, h, out))
}

/// Kontur: Abdeckung um `r` Pixel ausdehnen (rundes Strukturelement, weiche Kante).
fn dilate(a: &[f32], w: u32, h: u32, r: f32) -> Vec<f32> {
    let ri = r.ceil() as i32;
    let mut offs = vec![];
    for dy in -ri..=ri {
        for dx in -ri..=ri {
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            if d <= r + 0.5 {
                offs.push((dx, dy, (r + 0.5 - d).clamp(0.0, 1.0)));
            }
        }
    }
    let mut out = vec![0f32; a.len()];
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let mut m = 0f32;
            for &(dx, dy, k) in &offs {
                let (sx, sy) = (x + dx, y + dy);
                if sx >= 0 && sy >= 0 && sx < w as i32 && sy < h as i32 {
                    m = m.max(a[(sy as u32 * w + sx as u32) as usize] * k);
                    if m >= 1.0 {
                        break;
                    }
                }
            }
            out[(y as u32 * w + x as u32) as usize] = m;
        }
    }
    out
}

/// Textquelle, die eine Datei beobachtet und bei Änderung neu zeichnet.
pub fn start_file_watch(
    path: String,
    chatlog: bool,
    lines: u32,
    draw: impl Fn(&str) -> Option<(u32, u32, Vec<u8>)> + Send + 'static,
    slot: Arc<crate::shared::SourceSlot>,
) -> Box<dyn FnOnce() + Send> {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let s2 = stop.clone();
    std::thread::spawn(move || {
        let mut last: Option<Option<(std::time::SystemTime, u64)>> = None;
        while !s2.load(std::sync::atomic::Ordering::Relaxed) {
            let meta = std::fs::metadata(&path).ok().map(|m| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len()));
            if last != Some(meta) {
                last = Some(meta);
                if meta.is_none() {
                    slot.set_status(format!("Textdatei nicht gefunden: {path}"));
                } else {
                    slot.set_status("");
                }
                let t = read_text_file(&path, chatlog, lines);
                if let Some((w, h, d)) = draw(&t) {
                    slot.put(w, h, d, true);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
    Box::new(move || stop.store(true, std::sync::atomic::Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_transform() {
        assert_eq!(apply_case("hallo welt", TextCase::Upper), "HALLO WELT");
        assert_eq!(apply_case("HALLO Welt", TextCase::Lower), "hallo welt");
        assert_eq!(apply_case("die schülerzeitung live", TextCase::Title), "Die Schülerzeitung Live");
    }

    #[test]
    fn chatlog_reads_last_lines() {
        let p = std::env::temp_dir().join(format!("mlgrt-chat-{}.txt", std::process::id()));
        std::fs::write(&p, "a\nb\nc\nd\n").unwrap();
        assert_eq!(read_text_file(p.to_str().unwrap(), true, 2), "c\nd");
        assert_eq!(read_text_file(p.to_str().unwrap(), false, 2), "a\nb\nc\nd");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn extents_wrap_and_outline() {
        if font("").is_none() {
            return;
        }
        let ext = TextExt { extents: Some((300, 200)), wrap: true, outline: true, outline_size: 3.0, bg: [0, 0, 255, 255], ..Default::default() };
        let (w, h, d) = render_ext("Ein recht langer Satz, der umbrechen muss", 32.0, [255, 255, 255, 255], false, &ext).unwrap();
        assert_eq!((w, h), (300, 200));
        assert_eq!(&d[0..4], &[0, 0, 255, 255], "Hintergrund deckend blau");
        assert!(d.chunks_exact(4).any(|p| p[0] < 30 && p[2] < 30 && p[3] == 255), "schwarze Kontur");
        // Umbruch: mehrere Zeilen statt einer überbreiten.
        let one_line = render_ext("Ein recht langer Satz, der umbrechen muss", 32.0, [255, 255, 255, 255], false, &TextExt::default()).unwrap();
        assert!(one_line.0 > 300);
    }
}
