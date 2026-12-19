//! Setzt die aktive Szene in festem Takt zu einem Bild zusammen, verteilt es an
//! Vorschau und Ausgaben und blendet beim Szenenwechsel über.

use crate::model::{Item, SourceKind, TransitionKind};
use crate::shared::{Preview, Shared};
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

/// Werkzeuge, die beim Zeichnen einer Szene gebraucht werden.
struct Painter {
    mgr: SourceManager,
    resizer: Resizer,
    caches: HashMap<u64, Cache>,
    slot_map: HashMap<u64, Arc<crate::shared::SourceSlot>>,
    fits: Vec<(u64, f32, f32)>,
    used: Vec<u64>,
}

impl Painter {
    /// Zeichnet eine Szene. `scale` verkleinert alle Positionen (für die Vorschau im Studio-Modus).
    fn scene(&mut self, items: &[Item], canvas: &mut [u8], cw: u32, ch: u32, scale: f32) {
        let full_w = cw as f32 / scale;
        let full_h = ch as f32 / scale;
        let covered = items.first().is_some_and(|i| {
            i.visible && i.opacity >= 1.0 && i.x <= 0.0 && i.y <= 0.0 && i.x + i.w >= full_w && i.y + i.h >= full_h
                && matches!(i.kind, SourceKind::Color { color } if color[3] == 255)
        });
        if !covered {
            fill(canvas, cw, (0, 0, cw as i32, ch as i32), [0, 0, 0, 255], 1.0);
        }
        for item in items {
            let (x, y, w, h) = rect_i(item, scale);
            if let SourceKind::Color { color } = item.kind {
                if item.visible {
                    fill(canvas, cw, (x, y, w, h), color, item.opacity);
                }
                continue;
            }
            let Some(slot) = self.mgr.need(&item.kind) else { continue };
            self.slot_map.insert(item.id, slot.clone());
            if !item.visible {
                continue;
            }
            let guard = slot.frame.lock();
            let Some(frame) = guard.as_ref() else { continue };
            if frame.w == 0 || frame.h == 0 {
                continue;
            }
            if item.fit_pending {
                self.fits.push((item.id, frame.w as f32, frame.h as f32));
            }
            if w <= 0 || h <= 0 {
                continue;
            }
            let crop = [
                (item.crop.left.max(0.0) as u32).min(frame.w - 1),
                (item.crop.top.max(0.0) as u32).min(frame.h - 1),
                (item.crop.right.max(0.0) as u32).min(frame.w - 1),
                (item.crop.bottom.max(0.0) as u32).min(frame.h - 1),
            ];
            // Eigener Zwischenspeicher je Ziel-Größe, damit Programm und Vorschau sich nicht stören.
            let key = item.id ^ ((w as u64) << 40) ^ ((h as u64) << 52);
            self.used.push(key);
            let entry = self.caches.entry(key).or_insert(Cache { seq: 0, w: 0, h: 0, crop: [0; 4], data: vec![], has_alpha: false });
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
                    let _ = self.resizer.resize(&src, &mut dst, &opts);
                }
                entry.seq = frame.seq;
                entry.w = w as u32;
                entry.h = h as u32;
                entry.crop = crop;
                entry.has_alpha = frame.has_alpha;
            }
            drop(guard);
            let e = &self.caches[&key];
            blit(canvas, cw, ch, &e.data, e.w, e.h, x, y, item.opacity, e.has_alpha);
        }
    }

    fn shrink(&mut self, src: &[u8], sw: u32, sh: u32, dst: &mut Vec<u8>, dw: u32, dh: u32) {
        dst.resize((dw * dh * 4) as usize, 0);
        if dw == sw && dh == sh {
            dst.copy_from_slice(src);
        } else if let (Ok(s), Ok(mut d)) = (ImageRef::new(sw, sh, src, PixelType::U8x4), Image::from_slice_u8(dw, dh, dst, PixelType::U8x4)) {
            let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear)).use_alpha(false);
            let _ = self.resizer.resize(&s, &mut d, &opts);
        }
    }
}

fn publish(target: &parking_lot::Mutex<Preview>, w: u32, h: u32, buf: &mut Vec<u8>) {
    put(&mut target.lock(), w, h, buf);
}

fn put(pv: &mut Preview, w: u32, h: u32, buf: &mut Vec<u8>) {
    pv.w = w;
    pv.h = h;
    std::mem::swap(&mut pv.data, buf);
    pv.seq += 1;
}

pub const THUMB_W: u32 = 320;

fn run(shared: Arc<Shared>) {
    let mut pt = Painter {
        mgr: SourceManager::default(),
        resizer: Resizer::new(),
        caches: HashMap::new(),
        slot_map: HashMap::new(),
        fits: vec![],
        used: vec![],
    };
    let mut canvas: Vec<u8> = Vec::new();
    let mut frozen: Vec<u8> = Vec::new();
    let mut studio_canvas: Vec<u8> = Vec::new();
    let mut transition: Option<(Instant, Duration, TransitionKind)> = None;
    let mut last_scene: Option<u64> = None;
    let mut preview_buf: Vec<u8> = Vec::new();
    let mut studio_buf: Vec<u8> = Vec::new();
    let mut thumb_buf: Vec<u8> = Vec::new();
    let mut last_thumb = Instant::now() - Duration::from_secs(10);
    let t0 = Instant::now();
    let mut next = Instant::now();
    let mut fps_count = 0u32;
    let mut fps_t = Instant::now();
    let mut render_acc = 0.0f32;

    loop {
        let started = Instant::now();
        // --- Momentaufnahme des Projekts (Lock nur kurz halten)
        let studio_id = *shared.studio_scene.lock();
        let (cw, ch, fps, items, scene_id, trans_ms, trans_kind, suspend, other_kinds, studio_items) = {
            let p = shared.project.read();
            let s = &p.settings;
            let scene = p.active_scene();
            let items: Vec<Item> = scene.map(|s| s.items.clone()).unwrap_or_default();
            let other: Vec<SourceKind> = if s.suspend_hidden {
                vec![]
            } else {
                p.scenes.iter().flat_map(|s| s.items.iter().map(|i| i.kind.clone())).collect()
            };
            let studio_items = studio_id.and_then(|id| p.scenes.iter().find(|s| s.id == id)).map(|s| (s.id, s.items.clone()));
            (
                s.width.max(16),
                s.height.max(16),
                s.fps.clamp(10, 120),
                items,
                scene.map(|s| s.id),
                s.transition_ms,
                s.transition_kind,
                s.suspend_hidden,
                other,
                studio_items,
            )
        };
        let frame_dur = Duration::from_secs_f64(1.0 / fps as f64);
        let size = (cw * ch * 4) as usize;
        if canvas.len() != size {
            canvas = vec![0; size];
            frozen.clear();
            pt.caches.clear();
        }

        // --- Szenenwechsel: letztes Bild einfrieren und überblenden
        if last_scene.is_some() && last_scene != scene_id && trans_ms > 0 && trans_kind != TransitionKind::Cut {
            frozen.clear();
            frozen.extend_from_slice(&canvas);
            transition = Some((Instant::now(), Duration::from_millis(trans_ms as u64), trans_kind));
        }
        last_scene = scene_id;

        // --- Programm zeichnen
        pt.fits.clear();
        pt.used.clear();
        pt.slot_map.clear();
        pt.scene(&items, &mut canvas, cw, ch, 1.0);

        // --- Studio-Modus: Vorschauszene in halber Größe zeichnen
        let sw = (cw / 2).max(16);
        let sh = (ch as u64 * sw as u64 / cw as u64).max(1) as u32;
        if let Some((sid, sitems)) = &studio_items {
            studio_canvas.resize((sw * sh * 4) as usize, 0);
            pt.scene(sitems, &mut studio_canvas, sw, sh, sw as f32 / cw as f32);
            let mut tmp = std::mem::take(&mut studio_buf);
            tmp.clear();
            tmp.extend_from_slice(&studio_canvas);
            publish(&shared.studio_preview, sw, sh, &mut tmp);
            studio_buf = tmp;
            if last_thumb.elapsed() > Duration::from_millis(900) {
                let th = (sh as u64 * THUMB_W as u64 / sw as u64).max(1) as u32;
                let src = std::mem::take(&mut studio_canvas);
                pt.shrink(&src, sw, sh, &mut thumb_buf, THUMB_W, th);
                studio_canvas = src;
                put(shared.thumbs.lock().entry(*sid).or_default(), THUMB_W, th, &mut thumb_buf);
            }
        }

        for k in &other_kinds {
            pt.mgr.need(k);
        }
        pt.mgr.collect(!suspend);
        let used = std::mem::take(&mut pt.used);
        pt.caches.retain(|k, _| used.contains(k));
        *shared.slots.lock() = std::mem::take(&mut pt.slot_map);

        // Neue Quellen auf ihr Seitenverhältnis bringen.
        if !pt.fits.is_empty() {
            let mut p = shared.project.write();
            for (id, sw, sh) in pt.fits.drain(..) {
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

        // --- Übergang
        if let Some((start, dur, kind)) = transition {
            let t = start.elapsed().as_secs_f32() / dur.as_secs_f32().max(0.001);
            if t >= 1.0 || frozen.len() != canvas.len() {
                transition = None;
            } else {
                apply_transition(&mut canvas, &frozen, cw, ch, kind, t * t * (3.0 - 2.0 * t));
            }
        }
        *shared.transition_progress.lock() = transition.map(|(s, d, _)| (s.elapsed().as_secs_f32() / d.as_secs_f32().max(0.001)).min(1.0));

        // --- Ausgaben
        let ts = t0.elapsed();
        shared.outputs.lock().push_video(&canvas, cw, ch, ts);
        if shared.screenshot.swap(false, std::sync::atomic::Ordering::Relaxed) {
            let data = canvas.clone();
            let dir = shared.project.read().settings.record_dir.clone();
            let sh = shared.clone();
            std::thread::spawn(move || {
                let path = std::path::Path::new(&dir).join(format!("Klarsicht {}.png", crate::output::timestamp()));
                match image::RgbaImage::from_raw(cw, ch, data).map(|img| img.save(&path)) {
                    Some(Ok(())) => sh.log(format!("Bildschirmfoto: {}", path.display())),
                    _ => sh.log("Bildschirmfoto konnte nicht gespeichert werden"),
                }
            });
        }

        // --- Vorschau (beim Hineinzoomen in voller Auflösung)
        let full = shared.preview_full.load(std::sync::atomic::Ordering::Relaxed);
        let pw = if full { cw } else { PREVIEW_W.min(cw) };
        let ph = (ch as u64 * pw as u64 / cw as u64).max(1) as u32;
        let src = std::mem::take(&mut canvas);
        pt.shrink(&src, cw, ch, &mut preview_buf, pw, ph);
        canvas = src;
        publish(&shared.preview, pw, ph, &mut preview_buf);

        // Miniaturbild der laufenden Szene (für Szenenlisten und ON AIR).
        if last_thumb.elapsed() > Duration::from_millis(900) {
            last_thumb = Instant::now();
            if let Some(id) = scene_id {
                let th = (ch as u64 * THUMB_W as u64 / cw as u64).max(1) as u32;
                let src = std::mem::take(&mut canvas);
                pt.shrink(&src, cw, ch, &mut thumb_buf, THUMB_W, th);
                canvas = src;
                put(shared.thumbs.lock().entry(id).or_default(), THUMB_W, th, &mut thumb_buf);
            }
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

/// Mischt altes (eingefrorenes) und neues Bild. `t` läuft von 0 bis 1.
fn apply_transition(canvas: &mut [u8], frozen: &[u8], cw: u32, ch: u32, kind: TransitionKind, t: f32) {
    let row = (cw * 4) as usize;
    match kind {
        TransitionKind::Cut => {}
        TransitionKind::Fade => {
            let a = (t * 256.0) as u32;
            for (c, f) in canvas.iter_mut().zip(frozen.iter()) {
                *c = ((*c as u32 * a + *f as u32 * (256 - a)) >> 8) as u8;
            }
        }
        TransitionKind::Wipe => {
            // Neues Bild wird von links nach rechts mit weicher Kante aufgedeckt.
            let edge = t * (cw as f32 + 80.0) - 40.0;
            for y in 0..ch as usize {
                for x in 0..cw as usize {
                    let k = ((edge - x as f32) / 40.0 * 0.5 + 0.5).clamp(0.0, 1.0);
                    if k >= 1.0 {
                        continue;
                    }
                    let a = (k * 256.0) as u32;
                    let i = y * row + x * 4;
                    for c in 0..3 {
                        canvas[i + c] = ((canvas[i + c] as u32 * a + frozen[i + c] as u32 * (256 - a)) >> 8) as u8;
                    }
                }
            }
        }
        TransitionKind::Slide => {
            // Altes Bild schiebt nach links hinaus, neues kommt von rechts.
            let shift = (t * cw as f32) as usize;
            let mut line = vec![0u8; row];
            for y in 0..ch as usize {
                let r = y * row;
                let keep_old = (cw as usize - shift) * 4;
                line[..keep_old].copy_from_slice(&frozen[r + shift * 4..r + row]);
                line[keep_old..].copy_from_slice(&canvas[r..r + shift * 4]);
                canvas[r..r + row].copy_from_slice(&line);
            }
        }
    }
}

fn rect_i(item: &Item, scale: f32) -> (i32, i32, i32, i32) {
    (
        (item.x * scale).round() as i32,
        (item.y * scale).round() as i32,
        (item.w * scale).round() as i32,
        (item.h * scale).round() as i32,
    )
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
    fn transitions_start_old_and_end_new() {
        let (w, h) = (8u32, 2u32);
        let old = vec![0u8; (w * h * 4) as usize];
        let new = vec![200u8; (w * h * 4) as usize];
        for kind in [TransitionKind::Fade, TransitionKind::Slide, TransitionKind::Wipe] {
            let mut c = new.clone();
            apply_transition(&mut c, &old, w, h, kind, 0.0);
            assert!(c[0] < 30, "{kind:?} beginnt nicht mit dem alten Bild");
            let mut c = new.clone();
            apply_transition(&mut c, &old, w, h, kind, 0.999);
            assert!(c[((w - 1) * 4) as usize] > 170, "{kind:?} endet nicht mit dem neuen Bild");
        }
    }

    #[test]
    fn half_opacity_blends() {
        let mut canvas = vec![0u8, 0, 0, 255];
        let src = vec![200u8, 200, 200, 255];
        blit(&mut canvas, 1, 1, &src, 1, 1, 0, 0, 0.5, false);
        assert!((95..=105).contains(&canvas[0]));
    }
}
