//! Bilder-Diashow wie in OBS: Bilder oder Ordner, automatisch oder per Hotkey weiterschalten,
//! Übergänge (Schnitt, Überblenden, Schieben, Wischen), Schleife, Zufall, am Ende ausblenden.

use super::media::{self, Cmd};
use crate::model::{SlideCfg, SlideTransition, Visibility};
use crate::shared::SourceSlot;
use fast_image_resize::{images::Image, PixelType, ResizeAlg, ResizeOptions, Resizer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "bmp", "gif", "tga", "webp", "tif", "tiff"];

pub fn start(cfg: SlideCfg, slot: Arc<SourceSlot>) -> Box<dyn FnOnce() + Send> {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    std::thread::Builder::new().name("slideshow".into()).spawn(move || run(cfg, slot, s2)).ok();
    Box::new(move || stop.store(true, Ordering::Relaxed))
}

/// Lädt ein Bild und passt es (Seitenverhältnis erhalten, mittig, Rest transparent) in w×h ein.
pub fn load_fitted(path: &str, w: u32, h: u32, resizer: &mut Resizer) -> Option<Vec<u8>> {
    let img = image::open(path).ok()?.to_rgba8();
    let (iw, ih) = img.dimensions();
    let sc = (w as f32 / iw as f32).min(h as f32 / ih as f32);
    let (tw, th) = (((iw as f32 * sc).round() as u32).clamp(1, w), ((ih as f32 * sc).round() as u32).clamp(1, h));
    let src = Image::from_vec_u8(iw, ih, img.into_raw(), PixelType::U8x4).ok()?;
    let mut dst = Image::new(tw, th, PixelType::U8x4);
    resizer.resize(&src, &mut dst, &ResizeOptions::new().resize_alg(ResizeAlg::Convolution(fast_image_resize::FilterType::Lanczos3))).ok()?;
    let mut out = vec![0u8; (w * h * 4) as usize];
    let (ox, oy) = ((w - tw) / 2, (h - th) / 2);
    let d = dst.buffer();
    for y in 0..th {
        let si = (y * tw * 4) as usize;
        let di = (((y + oy) * w + ox) * 4) as usize;
        out[di..di + (tw * 4) as usize].copy_from_slice(&d[si..si + (tw * 4) as usize]);
    }
    Some(out)
}

/// Größe der Diashow: feste Größe oder das größte Bild.
fn canvas_size(cfg: &SlideCfg, files: &[String]) -> (u32, u32) {
    if let Some((w, h)) = cfg.size {
        return (w.max(2), h.max(2));
    }
    let mut best = (0u32, 0u32);
    for f in files {
        if let Ok((w, h)) = image::image_dimensions(f) {
            if (w as u64 * h as u64) > (best.0 as u64 * best.1 as u64) {
                best = (w, h);
            }
        }
    }
    if best.0 == 0 { (1920, 1080) } else { (best.0.min(7680), best.1.min(4320)) }
}

/// Mischt zwei gleich große Bilder für den Übergang (t von 0 bis 1).
pub fn mix(a: &[u8], b: &[u8], w: u32, h: u32, kind: SlideTransition, t: f32, out: &mut Vec<u8>) {
    out.resize(a.len(), 0);
    match kind {
        SlideTransition::Cut => out.copy_from_slice(if t < 0.5 { a } else { b }),
        SlideTransition::Fade => {
            let k = (t.clamp(0.0, 1.0) * 256.0) as u32;
            for ((o, x), y) in out.iter_mut().zip(a.iter()).zip(b.iter()) {
                *o = ((*x as u32 * (256 - k) + *y as u32 * k) >> 8) as u8;
            }
        }
        SlideTransition::Slide | SlideTransition::Swipe => {
            // Schieben: beide bewegen sich; Wischen: das neue schiebt sich über das alte.
            let off = (t.clamp(0.0, 1.0) * w as f32).round() as u32;
            let row = (w * 4) as usize;
            for y in 0..h as usize {
                let r = y * row;
                for x in 0..w {
                    let di = r + (x * 4) as usize;
                    let px = if x < w - off {
                        // Links: altes Bild (verschoben beim Schieben).
                        let sx = if kind == SlideTransition::Slide { x + off } else { x };
                        &a[r + (sx * 4) as usize..r + (sx * 4) as usize + 4]
                    } else {
                        let sx = x - (w - off);
                        &b[r + (sx * 4) as usize..r + (sx * 4) as usize + 4]
                    };
                    out[di..di + 4].copy_from_slice(px);
                }
            }
        }
    }
}

fn run(cfg: SlideCfg, slot: Arc<SourceSlot>, stop: Arc<AtomicBool>) {
    let uid = cfg.uid;
    let ctl = media::ctl(uid);
    ctl.cmds_clear();
    let mut files = media::expand(&cfg.files, IMAGE_EXT);
    if files.is_empty() {
        slot.set_status("Keine Bilder ausgewählt");
        slot.put(2, 2, vec![0; 16], true);
        return;
    }
    if cfg.shuffle {
        media::shuffle(&mut files);
    }
    let (w, h) = canvas_size(&cfg, &files);
    let mut resizer = Resizer::new();
    let mut cache: Vec<Option<Arc<Vec<u8>>>> = vec![None; files.len()];
    let blank = Arc::new(vec![0u8; (w * h * 4) as usize]);
    let mut get = |i: usize, resizer: &mut Resizer| -> Arc<Vec<u8>> {
        if cache[i].is_none() {
            cache[i] = Some(Arc::new(load_fitted(&files[i], w, h, resizer).unwrap_or_else(|| blank.as_ref().clone())));
            // Nur wenige Bilder im Speicher halten.
            let keep = [i, (i + 1) % cache.len(), (i + cache.len() - 1) % cache.len()];
            for (j, c) in cache.iter_mut().enumerate() {
                if !keep.contains(&j) {
                    *c = None;
                }
            }
        }
        cache[i].clone().unwrap()
    };
    let interval = Duration::from_millis(cfg.interval_ms.max(50) as u64);
    let trans = Duration::from_millis((cfg.transition_ms.max(50) as u64).min(cfg.interval_ms.max(50) as u64));
    let mut index = 0usize;
    let mut cur = get(0, &mut resizer);
    slot.put(w, h, cur.as_ref().clone(), true);
    slot.set_status("");
    let mut shown_since = Instant::now();
    let mut paused = false;
    let mut done = false;
    let mut was_shown = media::is_shown(uid);
    let mut mixbuf = vec![];
    {
        let mut st = ctl.state.lock();
        st.count = files.len();
        st.index = 0;
        st.playing = !cfg.manual;
        st.has_video = true;
        st.title = file_title(&files[0]);
    }
    while !stop.load(Ordering::Relaxed) {
        let shown = media::is_shown(uid);
        let mut target: Option<usize> = None;
        match cfg.visibility {
            Visibility::Continue => {}
            Visibility::Pause => {
                if !shown {
                    shown_since += Duration::from_millis(30); // Zeit läuft nicht weiter
                }
            }
            Visibility::Restart => {
                if shown && !was_shown {
                    target = Some(0);
                    done = false;
                }
            }
        }
        was_shown = shown;
        while let Some(cmd) = ctl.pop_cmd() {
            match cmd {
                Cmd::Next => target = Some((index + 1) % files.len()),
                Cmd::Prev => target = Some((index + files.len() - 1) % files.len()),
                Cmd::Restart => {
                    target = Some(0);
                    done = false;
                }
                Cmd::Toggle => paused = !paused,
                Cmd::Pause => paused = true,
                Cmd::Play => paused = false,
                Cmd::Stop => {
                    paused = true;
                    target = Some(0);
                }
                Cmd::Seek(_) => {}
            }
            ctl.state.lock().playing = !paused;
        }
        let auto = !cfg.manual && !paused && !done && shown_since.elapsed() >= interval.saturating_sub(trans);
        if target.is_none() && auto {
            if index + 1 < files.len() {
                target = Some(index + 1);
            } else if cfg.looping {
                target = Some(0);
            } else {
                done = true;
                if cfg.hide_when_done {
                    // Letztes Bild noch die volle Zeit zeigen, dann ausblenden.
                    let until = shown_since + interval;
                    while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(30));
                    }
                    slot.put(2, 2, vec![0; 16], true);
                }
                ctl.state.lock().ended = true;
            }
        }
        if let Some(t) = target {
            if t != index || cfg.hide_when_done {
                let next = get(t, &mut resizer);
                if cfg.transition != SlideTransition::Cut {
                    let t0 = Instant::now();
                    while t0.elapsed() < trans && !stop.load(Ordering::Relaxed) {
                        let x = t0.elapsed().as_secs_f32() / trans.as_secs_f32();
                        let x = x * x * (3.0 - 2.0 * x);
                        mix(&cur, &next, w, h, cfg.transition, x, &mut mixbuf);
                        slot.put_with(w, h, true, |d| {
                            d.clear();
                            d.extend_from_slice(&mixbuf);
                        });
                        std::thread::sleep(Duration::from_millis(16));
                    }
                }
                slot.put(w, h, next.as_ref().clone(), true);
                cur = next;
                index = t;
                let mut st = ctl.state.lock();
                st.index = t;
                st.ended = false;
                st.title = file_title(&files[t]);
            }
            shown_since = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn file_title(p: &str) -> String {
    std::path::Path::new(p).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_fade_and_slide() {
        let (w, h) = (4u32, 1u32);
        let a = vec![0u8; 16];
        let b = vec![200u8; 16];
        let mut out = vec![];
        mix(&a, &b, w, h, SlideTransition::Fade, 0.5, &mut out);
        assert!(out.iter().all(|v| (99..=101).contains(v)));
        mix(&a, &b, w, h, SlideTransition::Slide, 0.5, &mut out);
        assert_eq!(&out[0..8], &[0; 8]);
        assert_eq!(&out[8..16], &[200; 8]);
        mix(&a, &b, w, h, SlideTransition::Swipe, 1.0, &mut out);
        assert_eq!(out, b);
    }

    #[test]
    fn fitted_keeps_aspect() {
        let dir = std::env::temp_dir().join(format!("mlgrt-slide-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.png");
        image::RgbaImage::from_pixel(100, 50, image::Rgba([255, 0, 0, 255])).save(&p).unwrap();
        let mut r = Resizer::new();
        let out = load_fitted(p.to_str().unwrap(), 100, 100, &mut r).unwrap();
        // Oben und unten je 25 Zeilen transparent, Mitte rot.
        assert_eq!(out[3], 0);
        let mid = ((50 * 100 + 50) * 4) as usize;
        assert_eq!(&out[mid..mid + 4], &[255, 0, 0, 255]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
