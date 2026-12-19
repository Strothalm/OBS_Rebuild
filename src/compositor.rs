//! Setzt die aktive Szene in festem Takt zu einem Bild zusammen, verteilt es an
//! Vorschau und Ausgaben und spielt beim Szenenwechsel den gewählten Übergang ab.
//! Im Studio-Modus wird zusätzlich die vorbereitete Szene gezeichnet.

use crate::model::{BlendMode, Direction, Item, ScaleFilter, Scene, SourceKind, Transition, TransitionKind};
use crate::shared::{Preview, Shared};
use crate::sources::SourceManager;
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Kleinste Breite der Vorschau. Die tatsächliche Breite richtet sich nach der Anzeige.
pub const PREVIEW_MIN_W: u32 = 640;
pub const THUMB_W: u32 = 320;

struct Cache {
    key: u64,
    w: u32,
    h: u32,
    data: Vec<u8>,
    has_alpha: bool,
    /// Versatz nach freier Drehung (das Bild ist größer als die Quelle).
    ox: i32,
    oy: i32,
}

pub fn spawn(shared: Arc<Shared>) {
    std::thread::Builder::new().name("compositor".into()).spawn(move || run(shared)).expect("Compositor-Thread");
}

fn alg(f: ScaleFilter) -> ResizeAlg {
    match f {
        ScaleFilter::Point => ResizeAlg::Nearest,
        ScaleFilter::Bilinear => ResizeAlg::Convolution(FilterType::Bilinear),
        ScaleFilter::Bicubic => ResizeAlg::Convolution(FilterType::CatmullRom),
        ScaleFilter::Lanczos => ResizeAlg::Convolution(FilterType::Lanczos3),
        ScaleFilter::Area => ResizeAlg::Convolution(FilterType::Box),
    }
}

/// Werkzeuge, die beim Zeichnen einer Szene gebraucht werden.
struct Painter {
    mgr: SourceManager,
    resizer: Resizer,
    caches: HashMap<u64, Cache>,
    slot_map: HashMap<u64, Arc<crate::shared::SourceSlot>>,
    fits: Vec<(u64, f32, f32)>,
    used: Vec<u64>,
    /// Ein-/Ausblend-Zustand je Quelle: (zuletzt sichtbar, Zeitpunkt der Änderung).
    fades: HashMap<u64, (bool, Instant)>,
    orient_buf: Vec<u8>,
    /// Alle Szenen (für „Szene als Quelle“).
    scenes: Vec<Scene>,
    /// Gerade gezeichnete Szenen (gegen Endlosschleifen bei verschachtelten Szenen).
    stack: Vec<u64>,
    /// Renderverzögerung: zurückgehaltene Bilder je Quelle.
    delays: HashMap<u64, std::collections::VecDeque<(Instant, Arc<Vec<u8>>, u32, u32, bool)>>,
    t0: Instant,
}

impl Painter {
    /// Deckkraft-Faktor für weiches Ein-/Ausblenden.
    fn fade_factor(&mut self, it: &Item, visible: bool, now: Instant) -> f32 {
        let e = self.fades.entry(it.id).or_insert((visible, now - Duration::from_secs(60)));
        if e.0 != visible {
            *e = (visible, now);
        }
        let ms = if visible { it.show_fade_ms } else { it.hide_fade_ms };
        let t = if ms == 0 { 1.0 } else { (now.duration_since(e.1).as_secs_f32() * 1000.0 / ms as f32).min(1.0) };
        if visible {
            t
        } else {
            1.0 - t
        }
    }

    /// Zeichnet eine Szene. `scale` verkleinert alle Positionen (für Vorschau/Miniaturen).
    fn scene(&mut self, scene: &Scene, canvas: &mut [u8], cw: u32, ch: u32, scale: f32, now: Instant) {
        let full_w = cw as f32 / scale;
        let full_h = ch as f32 / scale;
        let covered = scene.items.first().is_some_and(|i| {
            scene.item_visible(i)
                && i.opacity >= 1.0
                && i.blend == BlendMode::Normal
                && i.x <= 0.0
                && i.y <= 0.0
                && i.x + i.w >= full_w
                && i.y + i.h >= full_h
                && matches!(i.kind, SourceKind::Color { color } if color[3] == 255)
        });
        let nested = !self.stack.is_empty();
        if nested {
            // Verschachtelte Szene: leerer Bereich bleibt durchsichtig.
            canvas.fill(0);
        } else if !covered {
            fill(canvas, cw, (0, 0, cw as i32, ch as i32), [0, 0, 0, 255], 1.0);
        }
        self.stack.push(scene.id);
        for item in &scene.items {
            let fade = self.fade_factor(item, scene.item_visible(item), now);
            let (x, y, w, h) = rect_i(item, scale);
            if let SourceKind::Color { color } = item.kind {
                if fade > 0.0 {
                    fill(canvas, cw, (x, y, w, h), color, item.opacity * fade);
                }
                continue;
            }
            if let SourceKind::SceneRef { scene: sid } = item.kind {
                if item.fit_pending {
                    self.fits.push((item.id, full_w, full_h));
                }
                if fade <= 0.0 || w <= 0 || h <= 0 || self.stack.contains(&sid) || self.stack.len() > 4 {
                    continue;
                }
                let Some(sub) = self.scenes.iter().find(|s| s.id == sid).cloned() else { continue };
                let sn = w as f32 / full_w;
                let (nw, nh) = (w.max(1) as u32, ((full_h * sn).round() as i32).max(1) as u32);
                let mut buf = vec![0u8; (nw * nh * 4) as usize];
                self.scene(&sub, &mut buf, nw, nh, sn, now);
                blit(canvas, cw, ch, &buf, nw, nh, x, y, item.opacity * fade, true, item.blend);
                continue;
            }
            let Some(slot) = self.mgr.need(&item.kind) else { continue };
            self.slot_map.insert(item.id, slot.clone());
            if fade <= 0.0 || w <= 0 || h <= 0 {
                continue;
            }
            let guard = slot.frame.lock();
            let Some(frame) = guard.as_ref() else { continue };
            if frame.w == 0 || frame.h == 0 {
                continue;
            }
            if item.fit_pending {
                // Seitenverhältnis nach dem Drehen.
                let (fw, fh) = if item.rotation % 180 == 90 { (frame.h, frame.w) } else { (frame.w, frame.h) };
                self.fits.push((item.id, fw as f32, fh as f32));
            }
            let fc = crate::vfx::extra_crop(&item.filters);
            let crop = [
                ((item.crop.left.max(0.0) as u32) + fc[0]).min(frame.w - 1),
                ((item.crop.top.max(0.0) as u32) + fc[1]).min(frame.h - 1),
                ((item.crop.right.max(0.0) as u32) + fc[2]).min(frame.w - 1),
                ((item.crop.bottom.max(0.0) as u32) + fc[3]).min(frame.h - 1),
            ];
            // Bewegte Filter (Scrollen) brauchen in jedem Bild ein neues Ergebnis.
            let anim_t = if crate::vfx::animated(&item.filters) { Some(self.t0.elapsed().as_secs_f32()) } else { None };
            // Alles, was das Ergebnis beeinflusst, steckt im Schlüssel.
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (frame.seq, w, h, crop, item.rotation, item.flip_h, item.flip_v, item.scale_filter as u8).hash(&mut hasher);
            anim_t.map(|t| (t * 1000.0) as u64).hash(&mut hasher);
            ((item.angle * 100.0).round() as i64).hash(&mut hasher);
            serde_json::to_string(&item.filters).unwrap_or_default().hash(&mut hasher);
            let key = hasher.finish();
            let slot_key = item.id ^ ((w as u64) << 40) ^ ((h as u64) << 52);
            self.used.push(slot_key);
            let entry = self.caches.entry(slot_key).or_insert(Cache { key: 0, w: 0, h: 0, data: vec![], has_alpha: false, ox: 0, oy: 0 });
            if entry.key != key {
                // Bei 90°/270° vor dem Drehen in vertauschter Größe skalieren.
                let (rw, rh) = if item.rotation % 180 == 90 { (h as u32, w as u32) } else { (w as u32, h as u32) };
                let need = (rw * rh * 4) as usize;
                entry.data.resize(need, 0);
                let sw = frame.w.saturating_sub(crop[0] + crop[2]).max(1);
                let sh = frame.h.saturating_sub(crop[1] + crop[3]).max(1);
                if sw == rw && sh == rh && crop == [0; 4] {
                    entry.data.copy_from_slice(&frame.data[..need]);
                } else if let (Ok(src), Ok(mut dst)) = (
                    ImageRef::new(frame.w, frame.h, &frame.data, PixelType::U8x4),
                    Image::from_slice_u8(rw, rh, &mut entry.data, PixelType::U8x4),
                ) {
                    let opts = ResizeOptions::new()
                        .resize_alg(alg(item.scale_filter))
                        .crop(crop[0] as f64, crop[1] as f64, sw as f64, sh as f64)
                        .use_alpha(frame.has_alpha);
                    let _ = self.resizer.resize(&src, &mut dst, &opts);
                }
                let mut has_alpha = frame.has_alpha;
                drop(guard);
                if item.rotation % 360 != 0 || item.flip_h || item.flip_v {
                    crate::vfx::orient(&entry.data, rw, rh, item.rotation, item.flip_h, item.flip_v, &mut self.orient_buf);
                    std::mem::swap(&mut entry.data, &mut self.orient_buf);
                }
                if crate::vfx::apply_at(&item.filters, &mut entry.data, w as u32, h as u32, anim_t.unwrap_or(0.0)) {
                    has_alpha = true;
                }
                // Freie Drehung: Bild wird größer, Ränder durchsichtig.
                entry.ox = 0;
                entry.oy = 0;
                if item.angle.rem_euclid(360.0).abs() > 0.01 {
                    let (nw, nh) = crate::vfx::rotate_free(&entry.data, w as u32, h as u32, item.angle, &mut self.orient_buf);
                    std::mem::swap(&mut entry.data, &mut self.orient_buf);
                    entry.ox = (nw as i32 - w) / 2;
                    entry.oy = (nh as i32 - h) / 2;
                    entry.key = key;
                    entry.w = nw;
                    entry.h = nh;
                    entry.has_alpha = true;
                } else {
                    entry.key = key;
                    entry.w = w as u32;
                    entry.h = h as u32;
                    entry.has_alpha = has_alpha;
                }
                let (ew, eh, ea) = (entry.w, entry.h, entry.has_alpha);
                let delay = crate::vfx::delay_ms(&item.filters);
                if delay > 0 {
                    let q = self.delays.entry(slot_key).or_default();
                    q.push_back((now, Arc::new(entry.data.clone()), ew, eh, ea));
                    while q.len() > 64 {
                        q.pop_front();
                    }
                }
            } else {
                drop(guard);
            }
            let delay = crate::vfx::delay_ms(&item.filters);
            if delay > 0 {
                // Renderverzögerung: das Bild von vor `delay` ms zeigen.
                let q = self.delays.entry(slot_key).or_default();
                let due = now - Duration::from_millis(delay as u64);
                while q.len() > 1 && q.get(1).is_some_and(|f| f.0 <= due) {
                    q.pop_front();
                }
                let (ox, oy) = self.caches.get(&slot_key).map(|e| (e.ox, e.oy)).unwrap_or((0, 0));
                if let Some((t, d, fw, fh, a)) = q.front().cloned() {
                    if t <= due && d.len() == (fw * fh * 4) as usize {
                        blit(canvas, cw, ch, &d, fw, fh, x - ox, y - oy, item.opacity * fade, a, item.blend);
                    }
                }
                continue;
            }
            let e = &self.caches[&slot_key];
            blit(canvas, cw, ch, &e.data, e.w, e.h, x - e.ox, y - e.oy, item.opacity * fade, e.has_alpha, item.blend);
        }
        self.stack.pop();
    }

    #[allow(clippy::too_many_arguments)]
    fn shrink(&mut self, src: &[u8], sw: u32, sh: u32, dst: &mut Vec<u8>, dw: u32, dh: u32, filter: ScaleFilter) {
        dst.resize((dw * dh * 4) as usize, 0);
        if dw == sw && dh == sh {
            dst.copy_from_slice(src);
        } else if let (Ok(s), Ok(mut d)) = (ImageRef::new(sw, sh, src, PixelType::U8x4), Image::from_slice_u8(dw, dh, dst, PixelType::U8x4)) {
            let opts = ResizeOptions::new().resize_alg(alg(filter)).use_alpha(false);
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

/// Breite für eine Vorschau, passend zur angezeigten Größe in echten Bildschirmpixeln.
fn target_w(requested: u32, cw: u32) -> u32 {
    requested.clamp(PREVIEW_MIN_W.min(cw), cw).max(16)
}

fn run(shared: Arc<Shared>) {
    let mut pt = Painter {
        mgr: SourceManager::default(),
        resizer: Resizer::new(),
        caches: HashMap::new(),
        slot_map: HashMap::new(),
        fits: vec![],
        used: vec![],
        fades: HashMap::new(),
        orient_buf: vec![],
        scenes: vec![],
        stack: vec![],
        delays: HashMap::new(),
        t0: Instant::now(),
    };
    let mut canvas: Vec<u8> = Vec::new();
    let mut frozen: Vec<u8> = Vec::new();
    let mut studio_canvas: Vec<u8> = Vec::new();
    let mut transition: Option<(Instant, Duration, Transition)> = None;
    let mut last_scene: Option<u64> = None;
    let mut preview_buf: Vec<u8> = Vec::new();
    let mut studio_buf: Vec<u8> = Vec::new();
    let mut thumb_buf: Vec<u8> = Vec::new();
    let mut out_buf: Vec<u8> = Vec::new();
    let mut last_thumb = Instant::now() - Duration::from_secs(10);
    let t0 = Instant::now();
    let mut next = Instant::now();
    let mut fps_count = 0u32;
    let mut fps_t = Instant::now();
    let mut render_acc = 0.0f32;
    let mut ffmpeg_checked: Option<(String, Instant)> = None;
    let mut mv_index = 0usize;
    let mut stinger: Option<Stinger> = None;
    let mut move_from: Option<Scene> = None;
    let mut last_scene_obj: Option<Scene> = None;
    let mut mv_canvas: Vec<u8> = Vec::new();

    loop {
        let started = Instant::now();
        let now = Instant::now();
        // --- Momentaufnahme des Projekts (Lock nur kurz halten)
        let studio_id = *shared.studio_scene.lock();
        let (cw, ch, fps, scene, suspend, other_kinds, studio_scene, settings_trans, out_size, downscale, record_dir, shares, ffmpeg_setting) = {
            let p = shared.project.read();
            pt.scenes.clone_from(&p.scenes);
            let s = &p.settings;
            let scene: Scene = p.active_scene().cloned().unwrap_or_else(|| Scene::new(0, String::new()));
            let other: Vec<SourceKind> = if s.suspend_hidden {
                vec![]
            } else {
                p.scenes.iter().flat_map(|s| s.items.iter().map(|i| i.kind.clone())).collect()
            };
            let studio = studio_id.and_then(|id| p.scenes.iter().find(|s| s.id == id)).cloned();
            let trans = s.transition(scene.transition_override);
            (
                s.width.max(16),
                s.height.max(16),
                s.fps.clamp(10, 120),
                scene,
                s.suspend_hidden,
                other,
                studio,
                trans,
                s.output_size(),
                s.out.downscale,
                s.record_dir.clone(),
                if s.feeds.enabled { s.feeds.shares.iter().map(|x| (x.name.clone(), x.source.clone())).collect::<Vec<_>>() } else { vec![] },
                s.ffmpeg_path.clone(),
            )
        };
        // Medienquellen: ffmpeg suchen (im Hintergrund, nicht bei jedem Bild) und Bildrate mitteilen.
        crate::sources::media::set_fps(fps);
        if ffmpeg_checked.as_ref().is_none_or(|(path, at): &(String, Instant)| *path != ffmpeg_setting || at.elapsed() > Duration::from_secs(30)) {
            ffmpeg_checked = Some((ffmpeg_setting.clone(), now));
            let probe_settings = shared.project.read().settings.clone();
            std::thread::spawn(move || crate::sources::media::set_ffmpeg(crate::output::find_ffmpeg(&probe_settings)));
        }
        // Was ist live (Programm) und was irgendwo zu sehen (auch Studio-Vorschau)?
        {
            let mut active = std::collections::HashSet::new();
            collect_uids(&scene, &pt.scenes, &mut active, 0);
            let mut shown = active.clone();
            if let Some(st) = &studio_scene {
                collect_uids(st, &pt.scenes, &mut shown, 0);
            }
            crate::sources::media::set_visibility(active, shown);
        }
        let frame_dur = Duration::from_secs_f64(1.0 / fps as f64);
        let size = (cw * ch * 4) as usize;
        if canvas.len() != size {
            canvas = vec![0; size];
            frozen.clear();
            pt.caches.clear();
        }

        // --- Szenenwechsel: letztes Bild einfrieren und Übergang starten.
        // Ein gezielt angeforderter Übergang (ON AIR) hat Vorrang vor dem der Zielszene.
        let scene_id = Some(scene.id);
        if last_scene.is_some() && last_scene != scene_id {
            let trans = shared.next_transition.lock().take().unwrap_or(settings_trans);
            stinger = None;
            if trans.kind != TransitionKind::Cut && trans.duration_ms > 0 {
                frozen.clear();
                frozen.extend_from_slice(&canvas);
                if trans.kind == TransitionKind::Stinger && !trans.stinger.is_empty() {
                    stinger = crate::sources::media::ffmpeg_path().and_then(|ff| Stinger::start(&ff, &trans.stinger, cw, ch, fps));
                }
                move_from = last_scene_obj.clone();
                transition = Some((now, Duration::from_millis(trans.duration_ms as u64), trans));
            } else {
                transition = None;
            }
        }
        last_scene = scene_id;
        last_scene_obj = Some(scene.clone());

        // --- Programm zeichnen
        pt.fits.clear();
        pt.used.clear();
        pt.slot_map.clear();
        // Übergang „Verschieben“: gleiche Quellen gleiten von der alten an die neue Stelle.
        let moving = match (&transition, &move_from) {
            (Some((start, dur, tr)), Some(old)) if tr.kind == TransitionKind::Move => {
                let t = (start.elapsed().as_secs_f32() / dur.as_secs_f32().max(0.001)).min(1.0);
                Some(move_scene(old, &scene, t * t * (3.0 - 2.0 * t)))
            }
            _ => None,
        };
        pt.scene(moving.as_ref().unwrap_or(&scene), &mut canvas, cw, ch, 1.0, now);

        // --- Studio-Modus: Vorschauszene in Anzeigegröße zeichnen
        if let Some(sscene) = &studio_scene {
            let sw = target_w(shared.studio_target.load(Ordering::Relaxed), cw);
            let sh = (ch as u64 * sw as u64 / cw as u64).max(1) as u32;
            studio_canvas.resize((sw * sh * 4) as usize, 0);
            pt.scene(sscene, &mut studio_canvas, sw, sh, sw as f32 / cw as f32, now);
            studio_buf.clear();
            studio_buf.extend_from_slice(&studio_canvas);
            publish(&shared.studio_preview, sw, sh, &mut studio_buf);
            if last_thumb.elapsed() > Duration::from_millis(900) {
                let th = (sh as u64 * THUMB_W as u64 / sw as u64).max(1) as u32;
                let src = std::mem::take(&mut studio_canvas);
                pt.shrink(&src, sw, sh, &mut thumb_buf, THUMB_W, th, ScaleFilter::Bicubic);
                studio_canvas = src;
                put(shared.thumbs.lock().entry(sscene.id).or_default(), THUMB_W, th, &mut thumb_buf);
            }
        }

        for k in &other_kinds {
            pt.mgr.need(k);
        }
        // Zusätzlich laufende Quellen (z. B. Szene vor dem Fehlerscreen) für den Wächter.
        {
            let kinds = shared.keep_alive.lock().clone();
            let mut ks = shared.keep_slots.lock();
            ks.clear();
            for k in &kinds {
                if let Some(slot) = pt.mgr.need(k) {
                    ks.insert(k.key(), slot);
                }
            }
        }
        // Superquelle: freigegebene Signale laufen immer und werden für das Netz bereitgestellt.
        if !shares.is_empty() {
            let mut fs = shared.feeds.slots.lock();
            fs.clear();
            for (name, kind) in &shares {
                if let Some(slot) = pt.mgr.need(kind) {
                    fs.insert(name.clone(), slot);
                }
            }
        }
        pt.mgr.collect(!suspend || shared.multiview.load(Ordering::Relaxed));
        let used = std::mem::take(&mut pt.used);
        pt.caches.retain(|k, _| used.contains(k));
        pt.delays.retain(|k, _| used.contains(k));
        *shared.slots.lock() = std::mem::take(&mut pt.slot_map);
        if pt.fades.len() > 4096 {
            pt.fades.clear();
        }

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
        if let Some((start, dur, tr)) = &transition {
            let t = start.elapsed().as_secs_f32() / dur.as_secs_f32().max(0.001);
            if t >= 1.0 || frozen.len() != canvas.len() {
                transition = None;
                stinger = None;
                move_from = None;
            } else if tr.kind == TransitionKind::Stinger {
                // Bis zum Schnittpunkt das alte Bild, danach das neue; das Video liegt darüber.
                if start.elapsed() < Duration::from_millis(tr.stinger_point_ms as u64) {
                    canvas.copy_from_slice(&frozen);
                }
                if let Some(sg) = stinger.as_mut() {
                    if let Some(f) = sg.frame_at(start.elapsed()) {
                        blit(&mut canvas, cw, ch, &f, cw, ch, 0, 0, 1.0, true, BlendMode::Normal);
                    }
                }
            } else if tr.kind != TransitionKind::Move {
                apply_transition(&mut canvas, &frozen, cw, ch, tr, t * t * (3.0 - 2.0 * t));
            }
        }
        *shared.transition_progress.lock() =
            transition.as_ref().map(|(s, d, _)| (s.elapsed().as_secs_f32() / d.as_secs_f32().max(0.001)).min(1.0));

        // --- Ausgaben (bei Bedarf auf die Ausgabeauflösung skaliert)
        let ts = t0.elapsed();
        if out_size == (cw, ch) {
            shared.outputs.lock().push_video(&canvas, cw, ch, ts);
        } else if shared.outputs.lock().active() {
            let src = std::mem::take(&mut canvas);
            pt.shrink(&src, cw, ch, &mut out_buf, out_size.0, out_size.1, downscale);
            canvas = src;
            shared.outputs.lock().push_video(&out_buf, out_size.0, out_size.1, ts);
        }
        // Programmbild für Zuschauer im Netz (nur, solange jemand zusieht).
        if shared.feeds.program_wanted.load(Ordering::Relaxed) {
            shared.feeds.program.put_with(cw, ch, false, |d| {
                d.clear();
                d.extend_from_slice(&canvas);
            });
        }
        if shared.screenshot.swap(false, Ordering::Relaxed) {
            let data = canvas.clone();
            let sh = shared.clone();
            let dir = record_dir.clone();
            std::thread::spawn(move || {
                let path = std::path::Path::new(&dir).join(format!("mlgrt-Broadcast {}.png", crate::output::timestamp()));
                match image::RgbaImage::from_raw(cw, ch, data).map(|img| img.save(&path)) {
                    Some(Ok(())) => sh.log(format!("Bildschirmfoto: {}", path.display())),
                    _ => sh.log("Bildschirmfoto konnte nicht gespeichert werden"),
                }
            });
        }

        // --- Vorschau in der angezeigten Größe (scharf, ohne Nachskalieren auf der Grafikkarte)
        let pw = if shared.preview_full.load(Ordering::Relaxed) { cw } else { target_w(shared.preview_target.load(Ordering::Relaxed), cw) };
        let ph = (ch as u64 * pw as u64 / cw as u64).max(1) as u32;
        let src = std::mem::take(&mut canvas);
        pt.shrink(&src, cw, ch, &mut preview_buf, pw, ph, ScaleFilter::Bicubic);
        canvas = src;
        publish(&shared.preview, pw, ph, &mut preview_buf);

        // Miniaturbild der laufenden Szene (für Szenenlisten und ON AIR).
        if last_thumb.elapsed() > Duration::from_millis(900) {
            last_thumb = Instant::now();
            let th = (ch as u64 * THUMB_W as u64 / cw as u64).max(1) as u32;
            let src = std::mem::take(&mut canvas);
            pt.shrink(&src, cw, ch, &mut thumb_buf, THUMB_W, th, ScaleFilter::Bicubic);
            canvas = src;
            put(shared.thumbs.lock().entry(scene.id).or_default(), THUMB_W, th, &mut thumb_buf);
        }
        // Multiview: reihum eine weitere Szene live als Miniatur zeichnen.
        if shared.multiview.load(Ordering::Relaxed) && !pt.scenes.is_empty() {
            mv_index = (mv_index + 1) % pt.scenes.len();
            let sc = pt.scenes[mv_index].clone();
            if sc.id != scene.id {
                let tw = THUMB_W * 2;
                let th = (ch as u64 * tw as u64 / cw as u64).max(1) as u32;
                mv_canvas.resize((tw * th * 4) as usize, 0);
                pt.scene(&sc, &mut mv_canvas, tw, th, tw as f32 / cw as f32, now);
                let mut b = mv_canvas.clone();
                put(shared.thumbs.lock().entry(sc.id).or_default(), tw, th, &mut b);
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

fn mix(a: u8, b: u8, k: u32) -> u8 {
    ((a as u32 * k + b as u32 * (256 - k)) >> 8) as u8
}

/// Mischt altes (eingefrorenes) und neues Bild. `t` läuft von 0 bis 1.
fn apply_transition(canvas: &mut [u8], frozen: &[u8], cw: u32, ch: u32, tr: &Transition, t: f32) {
    let row = (cw * 4) as usize;
    let (w, h) = (cw as usize, ch as usize);
    match tr.kind {
        TransitionKind::Cut | TransitionKind::Stinger | TransitionKind::Move => {}
        TransitionKind::LumaWipe => {
            let map = luma_map(tr, cw, ch);
            let soft = tr.softness.clamp(0.0, 1.0) * 0.5 + 0.001;
            // Schwelle läuft von -soft bis 1+soft.
            let edge = t * (1.0 + 2.0 * soft) - soft;
            for (i, l) in map.iter().enumerate() {
                let l = if tr.invert { 1.0 - *l as f32 / 255.0 } else { *l as f32 / 255.0 };
                let k = ((edge - l) / soft * 0.5 + 0.5).clamp(0.0, 1.0);
                if k >= 1.0 {
                    continue;
                }
                let a = (k * 256.0) as u32;
                let o = i * 4;
                for c in 0..3 {
                    canvas[o + c] = mix(canvas[o + c], frozen[o + c], a);
                }
            }
        }
        TransitionKind::Fade => {
            let a = (t * 256.0) as u32;
            for (c, f) in canvas.iter_mut().zip(frozen.iter()) {
                *c = mix(*c, *f, a);
            }
        }
        TransitionKind::FadeToColor => {
            // Erste Hälfte: altes Bild → Farbe, zweite Hälfte: Farbe → neues Bild.
            let col = [tr.color[0], tr.color[1], tr.color[2], 255];
            let (src_new, k) = if t < 0.5 { (false, (t * 2.0 * 256.0) as u32) } else { (true, ((t - 0.5) * 2.0 * 256.0) as u32) };
            for (i, c) in canvas.iter_mut().enumerate() {
                let cc = col[i % 4];
                *c = if src_new { mix(*c, cc, k) } else { mix(cc, frozen[i], k) };
            }
        }
        TransitionKind::Wipe => {
            // Neues Bild wird mit weicher Kante in Richtung `direction` aufgedeckt.
            let horizontal = matches!(tr.direction, Direction::Left | Direction::Right);
            let len = if horizontal { w } else { h } as f32;
            let soft = (tr.softness.clamp(0.0, 1.0) * len * 0.25).max(1.0);
            let edge = t * (len + 2.0 * soft) - soft;
            for y in 0..h {
                for x in 0..w {
                    let p = match tr.direction {
                        Direction::Left => (w - 1 - x) as f32, // von rechts nach links
                        Direction::Right => x as f32,
                        Direction::Up => (h - 1 - y) as f32,
                        Direction::Down => y as f32,
                    };
                    let k = ((edge - p) / soft * 0.5 + 0.5).clamp(0.0, 1.0);
                    if k >= 1.0 {
                        continue;
                    }
                    let a = (k * 256.0) as u32;
                    let i = y * row + x * 4;
                    for c in 0..3 {
                        canvas[i + c] = mix(canvas[i + c], frozen[i + c], a);
                    }
                }
            }
        }
        TransitionKind::Slide | TransitionKind::Swipe => {
            // Slide: beide Bilder bewegen sich. Swipe: neues Bild schiebt sich über das stehende alte.
            let new = canvas.to_vec();
            let push_old = tr.kind == TransitionKind::Slide;
            let (dx, dy) = match tr.direction {
                Direction::Left => (-1i64, 0i64),
                Direction::Right => (1, 0),
                Direction::Up => (0, -1),
                Direction::Down => (0, 1),
            };
            let off_x = (dx as f32 * t * w as f32).round() as i64;
            let off_y = (dy as f32 * t * h as f32).round() as i64;
            for y in 0..h as i64 {
                for x in 0..w as i64 {
                    // Neues Bild kommt von der Gegenseite herein.
                    let nx = x - off_x + dx * w as i64;
                    let ny = y - off_y + dy * h as i64;
                    let di = (y as usize * w + x as usize) * 4;
                    if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                        let si = (ny as usize * w + nx as usize) * 4;
                        canvas[di..di + 4].copy_from_slice(&new[si..si + 4]);
                    } else {
                        let (ox, oy) = if push_old { (x - off_x, y - off_y) } else { (x, y) };
                        if ox >= 0 && oy >= 0 && (ox as usize) < w && (oy as usize) < h {
                            let si = (oy as usize * w + ox as usize) * 4;
                            canvas[di..di + 4].copy_from_slice(&frozen[si..si + 4]);
                        }
                    }
                }
            }
        }
        TransitionKind::Zoom => {
            // Neues Bild wächst aus der Mitte über das alte.
            let new = canvas.to_vec();
            canvas.copy_from_slice(frozen);
            let s = t.max(0.001);
            let (zw, zh) = (((w as f32 * s).round() as usize).min(w), ((h as f32 * s).round() as usize).min(h));
            let (x0, y0) = ((w - zw) / 2, (h - zh) / 2);
            for y in 0..zh {
                let sy = ((y as f32 / s) as usize).min(h - 1);
                for x in 0..zw {
                    let sx = ((x as f32 / s) as usize).min(w - 1);
                    let si = (sy * w + sx) * 4;
                    let di = ((y0 + y) * w + x0 + x) * 4;
                    canvas[di..di + 4].copy_from_slice(&new[si..si + 4]);
                }
            }
        }
    }
}

/// Graustufenmuster für das Luma-Wischen (zwischengespeichert je Muster und Größe).
fn luma_map(tr: &Transition, w: u32, h: u32) -> Arc<Vec<u8>> {
    use crate::model::LumaPattern as P;
    use parking_lot::Mutex;
    static CACHE: std::sync::LazyLock<Mutex<HashMap<String, Arc<Vec<u8>>>>> = std::sync::LazyLock::new(Default::default);
    let key = format!("{:?}|{:?}|{}|{w}x{h}", tr.luma, tr.direction, tr.luma_image);
    if let Some(m) = CACHE.lock().get(&key) {
        return m.clone();
    }
    let (fw, fh) = (w as f32, h as f32);
    let mut v = vec![0u8; (w * h) as usize];
    let from_image = if tr.luma == P::Image && !tr.luma_image.is_empty() {
        image::open(&tr.luma_image).ok().map(|i| i.resize_exact(w, h, image::imageops::FilterType::Triangle).to_luma8().into_raw())
    } else {
        None
    };
    if let Some(img) = from_image {
        v = img;
    } else {
        for y in 0..h {
            for x in 0..w {
                let (nx, ny) = ((x as f32 + 0.5) / fw, (y as f32 + 0.5) / fh);
                let (dx, dy) = (nx - 0.5, ny - 0.5);
                let l = match tr.luma {
                    P::Linear | P::Image => match tr.direction {
                        Direction::Left => 1.0 - nx,
                        Direction::Right => nx,
                        Direction::Up => 1.0 - ny,
                        Direction::Down => ny,
                    },
                    P::Radial => ((dx * dx + dy * dy).sqrt() / 0.7072).min(1.0),
                    P::Circle => 1.0 - ((dx * dx + dy * dy).sqrt() / 0.7072).min(1.0),
                    P::Diamond => ((dx.abs() + dy.abs()) / 1.0).min(1.0),
                    P::Blinds => (nx * 8.0).fract(),
                    P::Checker => {
                        let c = ((nx * 8.0) as u32 + (ny * 4.5) as u32) % 2;
                        (c as f32 * 0.5 + (ny * 4.5).fract() * 0.5).min(1.0)
                    }
                    P::Clock => (dy.atan2(dx) / std::f32::consts::TAU + 0.75).rem_euclid(1.0),
                };
                v[(y * w + x) as usize] = (l * 255.0).round() as u8;
            }
        }
    }
    let m = Arc::new(v);
    let mut c = CACHE.lock();
    if c.len() > 16 {
        c.clear();
    }
    c.insert(key, m.clone());
    m
}

/// Zwischenszene für den Übergang „Verschieben“.
fn move_scene(old: &Scene, new: &Scene, t: f32) -> Scene {
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let mut out = new.clone();
    out.items.clear();
    // Nur in der alten Szene: blendet aus (liegt hinten).
    for it in &old.items {
        if !new.items.iter().any(|n| n.kind.key() == it.kind.key()) && old.item_visible(it) {
            let mut i = it.clone();
            i.opacity *= 1.0 - t;
            i.group = None;
            out.items.push(i);
        }
    }
    for it in &new.items {
        let mut i = it.clone();
        match old.items.iter().find(|o| o.kind.key() == it.kind.key() && old.item_visible(o)) {
            Some(o) => {
                i.x = lerp(o.x, it.x);
                i.y = lerp(o.y, it.y);
                i.w = lerp(o.w, it.w);
                i.h = lerp(o.h, it.h);
                i.angle = lerp(o.angle, it.angle);
                i.opacity = lerp(o.opacity, it.opacity);
            }
            None => i.opacity *= t,
        }
        out.items.push(i);
    }
    // Gruppen der neuen Szene behalten (Sichtbarkeit).
    out
}

/// Stinger-Video: ffmpeg dekodiert im Hintergrund in Leinwandgröße (mit Transparenz).
struct Stinger {
    rx: crossbeam_channel::Receiver<Arc<Vec<u8>>>,
    child: std::process::Child,
    fps: u32,
    shown: u64,
    last: Option<Arc<Vec<u8>>>,
}

impl Stinger {
    fn start(ffmpeg: &std::path::Path, path: &str, w: u32, h: u32, fps: u32) -> Option<Self> {
        use std::io::Read;
        let webm = path.to_lowercase().ends_with(".webm");
        let mut c = std::process::Command::new(ffmpeg);
        c.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        if webm {
            // Nur dieser Decoder liest den Alphakanal von WebM/VP9.
            c.args(["-c:v", "libvpx-vp9"]);
        }
        c.args(["-i", path, "-an", "-vf"])
            .arg(format!("fps={fps},scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:-1:-1:color=0x00000000,format=rgba"))
            .args(["-f", "rawvideo", "pipe:1"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        crate::output::no_window(&mut c);
        let mut child = c.spawn().ok()?;
        let mut out = child.stdout.take()?;
        let (tx, rx) = crossbeam_channel::bounded(4);
        let len = (w * h * 4) as usize;
        std::thread::spawn(move || loop {
            let mut buf = vec![0u8; len];
            if out.read_exact(&mut buf).is_err() || tx.send(Arc::new(buf)).is_err() {
                break;
            }
        });
        Some(Self { rx, child, fps, shown: 0, last: None })
    }

    /// Bild passend zur verstrichenen Zeit (älteres verwerfen, nicht warten).
    fn frame_at(&mut self, elapsed: Duration) -> Option<Arc<Vec<u8>>> {
        let due = (elapsed.as_secs_f64() * self.fps as f64) as u64;
        while self.shown <= due {
            match self.rx.recv_timeout(Duration::from_millis(if self.last.is_none() { 30 } else { 0 })) {
                Ok(f) => {
                    self.last = Some(f);
                    self.shown += 1;
                }
                Err(_) => break,
            }
        }
        self.last.clone()
    }
}

impl Drop for Stinger {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Kennungen der sichtbaren Quellen einer Szene, auch in verschachtelten Szenen.
fn collect_uids(scene: &Scene, all: &[Scene], out: &mut std::collections::HashSet<u64>, depth: u32) {
    if depth > 4 {
        return;
    }
    for it in &scene.items {
        if !scene.item_visible(it) {
            continue;
        }
        if let Some(u) = it.kind.uid() {
            out.insert(u);
        }
        if let SourceKind::SceneRef { scene: sid } = it.kind {
            if let Some(sub) = all.iter().find(|s| s.id == sid) {
                collect_uids(sub, all, out, depth + 1);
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
            over_px(&mut canvas[i..i + 4], [color[0], color[1], color[2]], a);
        }
    }
}

/// Farbe mit Deckkraft `a` (0–256) über ein Pixel legen. Ist das Ziel durchsichtig
/// (verschachtelte Szene), wird die Deckkraft mitgeführt.
#[inline]
fn over_px(d: &mut [u8], c: [u8; 3], a: u32) {
    let da = d[3] as u32;
    if da >= 255 {
        for k in 0..3 {
            d[k] = ((c[k] as u32 * a + d[k] as u32 * (256 - a)) >> 8) as u8;
        }
        return;
    }
    // Nicht vormultipliziert: out_a = a + da·(1−a), out_c = (c·a + d·da·(1−a)) / out_a.
    let a8 = a.min(256) * 255 / 256;
    let rest = da * (255 - a8) / 255;
    let out_a = a8 + rest;
    if out_a == 0 {
        return;
    }
    for k in 0..3 {
        d[k] = ((c[k] as u32 * a8 + d[k] as u32 * rest) / out_a) as u8;
    }
    d[3] = out_a.min(255) as u8;
}

#[inline]
fn blend_px(mode: BlendMode, s: u8, d: u8) -> u8 {
    let (s, d) = (s as u32, d as u32);
    (match mode {
        BlendMode::Normal => s,
        BlendMode::Additive => (s + d).min(255),
        BlendMode::Subtract => d.saturating_sub(s),
        BlendMode::Screen => 255 - (255 - s) * (255 - d) / 255,
        BlendMode::Multiply => s * d / 255,
        BlendMode::Lighten => s.max(d),
        BlendMode::Darken => s.min(d),
    }) as u8
}

#[allow(clippy::too_many_arguments)]
fn blit(canvas: &mut [u8], cw: u32, ch: u32, src: &[u8], sw: u32, sh: u32, x: i32, y: i32, opacity: f32, has_alpha: bool, mode: BlendMode) {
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
        if !has_alpha && op >= 256 && mode == BlendMode::Normal {
            d.copy_from_slice(s);
            continue;
        }
        for (dp, sp) in d.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
            let a = if has_alpha { (sp[3] as u32 * op.min(256)) >> 8 } else { op.min(256) };
            if a == 0 {
                continue;
            }
            let a = (a + (a >> 7)).min(256);
            let v = if mode == BlendMode::Normal { [sp[0], sp[1], sp[2]] } else { [blend_px(mode, sp[0], dp[0]), blend_px(mode, sp[1], dp[1]), blend_px(mode, sp[2], dp[2])] };
            over_px(dp, v, a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::default_transitions;

    #[test]
    fn blit_clips_at_edges() {
        let mut canvas = vec![0u8; 4 * 4 * 4];
        let src = vec![255u8; 3 * 3 * 4];
        blit(&mut canvas, 4, 4, &src, 3, 3, 2, 2, 1.0, false, BlendMode::Normal);
        let filled = canvas.chunks(4).filter(|p| p[0] == 255).count();
        assert_eq!(filled, 4);
        blit(&mut canvas, 4, 4, &src, 3, 3, -5, -5, 1.0, false, BlendMode::Normal);
    }

    #[test]
    fn transitions_start_old_and_end_new() {
        let (w, h) = (8u32, 4u32);
        let old = vec![0u8; (w * h * 4) as usize];
        let new = vec![200u8; (w * h * 4) as usize];
        let mut tr = default_transitions()[1].clone();
        for kind in TransitionKind::ALL.into_iter().filter(|k| !matches!(k, TransitionKind::Cut | TransitionKind::Stinger | TransitionKind::Move)) {
            for dir in Direction::ALL {
                tr.kind = kind;
                tr.direction = dir;
                tr.color = [0, 0, 0];
                let mut c = new.clone();
                apply_transition(&mut c, &old, w, h, &tr, 0.0);
                assert!(c.chunks(4).all(|p| p[0] < 30), "{kind:?} {dir:?} beginnt nicht mit dem alten Bild");
                let mut c = new.clone();
                apply_transition(&mut c, &old, w, h, &tr, 0.9999);
                assert!(
                    c.chunks(4).filter(|p| p[0] > 150).count() >= (w * h) as usize - 2,
                    "{kind:?} {dir:?} endet nicht mit dem neuen Bild"
                );
            }
        }
    }

    #[test]
    fn half_opacity_blends() {
        let mut canvas = vec![0u8, 0, 0, 255];
        let src = vec![200u8, 200, 200, 255];
        blit(&mut canvas, 1, 1, &src, 1, 1, 0, 0, 0.5, false, BlendMode::Normal);
        assert!((95..=105).contains(&canvas[0]));
    }

    #[test]
    fn blend_modes() {
        assert_eq!(blend_px(BlendMode::Additive, 200, 100), 255);
        assert_eq!(blend_px(BlendMode::Multiply, 255, 100), 100);
        assert_eq!(blend_px(BlendMode::Screen, 0, 100), 100);
        assert_eq!(blend_px(BlendMode::Darken, 50, 100), 50);
    }
}
