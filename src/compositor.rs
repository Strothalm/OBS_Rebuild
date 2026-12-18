//! Setzt die aktive Szene in festem Takt zu einem Bild zusammen, verteilt es an
//! Vorschau und Ausgaben und blendet beim Szenenwechsel über.

use crate::model::{Item, SourceKind};
use crate::shared::Shared;
use crate::sources::SourceManager;
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const PREVIEW_W: u32 = 1280;

struct Cache {
    seq: u64,
    w: u32,
    h: u32,
    crop: [u32; 4],
    data: Vec<u8>,
    has_alpha: bool,
}

pub fn spawn(shared: Arc<Shared>) {
    std::thread::Builder::new()
        .name("compositor".into())
        .spawn(move || run(shared))
        .expect("Compositor-Thread");
}

fn run(shared: Arc<Shared>) {
    let mut mgr = SourceManager::default();
    let mut resizer = Resizer::new();
    let mut caches: HashMap<u64, Cache> = HashMap::new();
    let mut canvas: Vec<u8> = Vec::new();
    let mut frozen: Vec<u8> = Vec::new();
    let mut transition: Option<(Instant, Duration)> = None;
    let mut last_scene: Option<u64> = None;
    let mut preview_buf: Vec<u8> = Vec::new();
    let t0 = Instant::now();
    let mut next = Instant::now();
    let mut fps_count = 0u32;
    let mut fps_t = Instant::now();
    let mut render_acc = 0.0f32;

    loop {
        let started = Instant::now();
        // --- Momentaufnahme des Projekts (Lock nur kurz halten)
        let (cw, ch, fps, items, scene_id, trans_ms, suspend, other_kinds) = {
            let p = shared.project.read();
            let s = &p.settings;
            let scene = p.active_scene();
            let items: Vec<Item> = scene.map(|s| s.items.clone()).unwrap_or_default();
            let other: Vec<SourceKind> = if s.suspend_hidden {
                vec![]
            } else {
                p.scenes.iter().flat_map(|s| s.items.iter().map(|i| i.kind.clone())).collect()
            };
            (s.width.max(16), s.height.max(16), s.fps.clamp(10, 120), items, scene.map(|s| s.id), s.transition_ms, s.suspend_hidden, other)
        };
        let frame_dur = Duration::from_secs_f64(1.0 / fps as f64);
        let size = (cw * ch * 4) as usize;
        if canvas.len() != size {
            canvas = vec![0; size];
            frozen.clear();
            caches.clear();
        }

        // --- Szenenwechsel: letztes Bild einfrieren und überblenden
        if last_scene.is_some() && last_scene != scene_id && trans_ms > 0 {
            frozen.clear();
            frozen.extend_from_slice(&canvas);
            transition = Some((Instant::now(), Duration::from_millis(trans_ms as u64)));
        }
        last_scene = scene_id;

        // --- Zeichnen
        // Schwarz löschen, außer die unterste Ebene deckt ohnehin alles ab.
        let covered = items.first().is_some_and(|i| {
            i.visible && i.opacity >= 1.0 && i.x <= 0.0 && i.y <= 0.0 && i.x + i.w >= cw as f32 && i.y + i.h >= ch as f32
                && matches!(i.kind, SourceKind::Color { color } if color[3] == 255)
        });
        if !covered {
            fill(&mut canvas, cw, (0, 0, cw as i32, ch as i32), [0, 0, 0, 255], 1.0);
        }
        let mut fits: Vec<(u64, f32, f32)> = Vec::new();
        let mut slot_map = HashMap::new();
        for item in &items {
            if let SourceKind::Color { color } = item.kind {
                if item.visible {
                    let r = rect_i(item, cw, ch);
                    fill(&mut canvas, cw, r, color, item.opacity);
                }
                continue;
            }
            let Some(slot) = mgr.need(&item.kind) else { continue };
            slot_map.insert(item.id, slot.clone());
            if !item.visible {
                continue;
            }
            let guard = slot.frame.lock();
            let Some(frame) = guard.as_ref() else { continue };
            if frame.w == 0 || frame.h == 0 {
                continue;
            }
            if item.fit_pending {
                fits.push((item.id, frame.w as f32, frame.h as f32));
            }
            let (x, y, w, h) = rect_i(item, cw, ch);
            if w <= 0 || h <= 0 {
                continue;
            }
            let crop = [
                (item.crop.left.max(0.0) as u32).min(frame.w - 1),
                (item.crop.top.max(0.0) as u32).min(frame.h - 1),
                (item.crop.right.max(0.0) as u32).min(frame.w - 1),
                (item.crop.bottom.max(0.0) as u32).min(frame.h - 1),
            ];
            let entry = caches.entry(item.id).or_insert(Cache { seq: 0, w: 0, h: 0, crop: [0; 4], data: vec![], has_alpha: false });
            if entry.seq != frame.seq || entry.w != w as u32 || entry.h != h as u32 || entry.crop != crop {
                let need = (w * h * 4) as usize;
                entry.data.resize(need, 0);
                let sw = frame.w.saturating_sub(crop[0] + crop[2]).max(1);
                let sh = frame.h.saturating_sub(crop[1] + crop[3]).max(1);
                if sw == w as u32 && sh == h as u32 && crop == [0; 4] {
                    entry.data.copy_from_slice(&frame.data[..need]);
                } else if let (Ok(src), Ok(mut dst)) = (
                    ImageRef::new(frame.w, frame.h, &frame.data, PixelType::U8x4),
                    Image::from_slice_u8(w as u32, h as u32, &mut entry.data, PixelType::U8x4),
                ) {
                    let opts = ResizeOptions::new()
                        .resize_alg(ResizeAlg::Convolution(FilterType::Bilinear))
                        .crop(crop[0] as f64, crop[1] as f64, sw as f64, sh as f64)
                        .use_alpha(frame.has_alpha);
                    let _ = resizer.resize(&src, &mut dst, &opts);
                }
                entry.seq = frame.seq;
                entry.w = w as u32;
                entry.h = h as u32;
                entry.crop = crop;
                entry.has_alpha = frame.has_alpha;
            }
            drop(guard);
            let e = caches.get(&item.id).unwrap();
            blit(&mut canvas, cw, ch, &e.data, e.w, e.h, x, y, item.opacity, e.has_alpha);
        }
        for k in &other_kinds {
            mgr.need(k);
        }
        mgr.collect(!suspend);
        caches.retain(|id, _| items.iter().any(|i| i.id == *id));
        *shared.slots.lock() = slot_map;

        // Neue Quellen auf ihr Seitenverhältnis bringen.
        if !fits.is_empty() {
            let mut p = shared.project.write();
            for (id, sw, sh) in fits {
                if let Some(it) = p.find_item_mut(id) {
                    let cx = it.x + it.w / 2.0;
                    let cy = it.y + it.h / 2.0;
                    let scale = (it.w / sw).min(it.h / sh);
                    it.w = (sw * scale).round();
                    it.h = (sh * scale).round();
                    it.x = (cx - it.w / 2.0).round();
                    it.y = (cy - it.h / 2.0).round();
                    it.fit_pending = false;
                }
            }
            drop(p);
            shared.touch();
        }

        // --- Überblendung
        if let Some((start, dur)) = transition {
            let t = start.elapsed().as_secs_f32() / dur.as_secs_f32().max(0.001);
            if t >= 1.0 || frozen.len() != canvas.len() {
                transition = None;
            } else {
                let a = (t * t * (3.0 - 2.0 * t) * 256.0) as u32; // weiche Kurve
                for (c, f) in canvas.iter_mut().zip(frozen.iter()) {
                    *c = ((*c as u32 * a + *f as u32 * (256 - a)) >> 8) as u8;
                }
            }
        }

        // --- Ausgaben
        let ts = t0.elapsed();
        shared.outputs.lock().push_video(&canvas, cw, ch, ts);

        // --- Vorschau verkleinern
        let pw = PREVIEW_W.min(cw);
        let ph = (ch as u64 * pw as u64 / cw as u64).max(1) as u32;
        preview_buf.resize((pw * ph * 4) as usize, 0);
        if pw == cw {
            preview_buf.copy_from_slice(&canvas);
        } else if let (Ok(src), Ok(mut dst)) = (
            ImageRef::new(cw, ch, &canvas, PixelType::U8x4),
            Image::from_slice_u8(pw, ph, &mut preview_buf, PixelType::U8x4),
        ) {
            let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear)).use_alpha(false);
            let _ = resizer.resize(&src, &mut dst, &opts);
        }
        {
            let mut pv = shared.preview.lock();
            pv.w = pw;
            pv.h = ph;
            std::mem::swap(&mut pv.data, &mut preview_buf);
            pv.seq += 1;
        }
        shared.request_repaint();

        // --- Statistik
        fps_count += 1;
        render_acc += started.elapsed().as_secs_f32() * 1000.0;
        if fps_t.elapsed() >= Duration::from_secs(1) {
            let secs = fps_t.elapsed().as_secs_f32();
            let mut st = shared.stats.lock();
            st.fps = fps_count as f32 / secs;
            st.render_ms = render_acc / fps_count.max(1) as f32;
            fps_count = 0;
            render_acc = 0.0;
            fps_t = Instant::now();
        }

        // --- Takt halten
        next += frame_dur;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            if now - next > frame_dur * 4 {
                next = now; // weit zurück: nicht hinterherhetzen
            }
            shared.stats.lock().dropped += 1;
        }
    }
}

fn rect_i(item: &Item, _cw: u32, _ch: u32) -> (i32, i32, i32, i32) {
    (item.x.round() as i32, item.y.round() as i32, item.w.round() as i32, item.h.round() as i32)
}

fn fill(canvas: &mut [u8], cw: u32, (x, y, w, h): (i32, i32, i32, i32), color: [u8; 4], opacity: f32) {
    let ch = (canvas.len() / 4) as i32 / cw as i32;
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + w).min(cw as i32);
    let y1 = (y + h).min(ch);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let a = (color[3] as f32 / 255.0 * opacity.clamp(0.0, 1.0) * 256.0) as u32;
    if a >= 256 {
        // Deckend: eine Zeile vorbereiten und kopieren.
        let row: Vec<u8> = std::iter::repeat_n([color[0], color[1], color[2], 255], (x1 - x0) as usize).flatten().collect();
        for yy in y0..y1 {
            let i = (yy as usize * cw as usize + x0 as usize) * 4;
            canvas[i..i + row.len()].copy_from_slice(&row);
        }
        return;
    }
    for yy in y0..y1 {
        let row = (yy as usize * cw as usize) * 4;
        for xx in x0..x1 {
            let i = row + xx as usize * 4;
            for c in 0..3 {
                canvas[i + c] = ((color[c] as u32 * a + canvas[i + c] as u32 * (256 - a)) >> 8) as u8;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn blit(canvas: &mut [u8], cw: u32, ch: u32, src: &[u8], sw: u32, sh: u32, x: i32, y: i32, opacity: f32, has_alpha: bool) {
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + sw as i32).min(cw as i32);
    let y1 = (y + sh as i32).min(ch as i32);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let op = (opacity.clamp(0.0, 1.0) * 256.0) as u32;
    for yy in y0..y1 {
        let sy = (yy - y) as usize;
        let dst_row = (yy as usize * cw as usize + x0 as usize) * 4;
        let src_row = (sy * sw as usize + (x0 - x) as usize) * 4;
        let n = (x1 - x0) as usize * 4;
        let d = &mut canvas[dst_row..dst_row + n];
        let s = &src[src_row..src_row + n];
        if !has_alpha && op >= 256 {
            d.copy_from_slice(s);
            continue;
        }
        for (dp, sp) in d.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
            let a = if has_alpha { (sp[3] as u32 * op) >> 8 } else { op };
            if a == 0 {
                continue;
            }
            let a = a + (a >> 7); // 0..256
            for c in 0..3 {
                dp[c] = ((sp[c] as u32 * a + dp[c] as u32 * (256 - a.min(256))) >> 8) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blit_clips_at_edges() {
        let mut canvas = vec![0u8; 4 * 4 * 4];
        let src = vec![255u8; 3 * 3 * 4];
        blit(&mut canvas, 4, 4, &src, 3, 3, 2, 2, 1.0, false);
        // Nur das 2×2-Feld unten rechts ist gefüllt.
        let filled = canvas.chunks(4).filter(|p| p[0] == 255).count();
        assert_eq!(filled, 4);
        blit(&mut canvas, 4, 4, &src, 3, 3, -5, -5, 1.0, false);
    }

    #[test]
    fn half_opacity_blends() {
        let mut canvas = vec![0u8, 0, 0, 255];
        let src = vec![200u8, 200, 200, 255];
        blit(&mut canvas, 1, 1, &src, 1, 1, 0, 0, 0.5, false);
        assert!((95..=105).contains(&canvas[0]));
    }
}
