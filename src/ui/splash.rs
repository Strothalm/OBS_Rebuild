//! Ladebildschirm von mlgrt-Broadcast: lädt beim Start die Werkzeuge vor (Audiogeräte,
//! Capture-Sticks, Bildschirme, ffmpeg, Encoder, Netzwerk) und zeigt den Fortschritt.

use super::glass;
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Shape, Stroke, Vec2};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const VERSION: &str = "6.2";
pub const SCHOOL: &str = "Gymnasium Bersenbrück";
const RED: Color32 = Color32::from_rgb(214, 38, 52);
/// Größe des Ladefensters und Mindestanzeigedauer.
pub const SIZE: [f32; 2] = [720.0, 405.0];
const MIN_TIME: Duration = Duration::from_millis(1800);

#[derive(Default)]
struct Progress {
    step: usize,
    total: usize,
    text: String,
    done: bool,
    found: Vec<String>,
}

pub struct Splash {
    start: Instant,
    progress: Arc<Mutex<Progress>>,
    shown: f32,
    finished_at: Option<Instant>,
}

impl Splash {
    pub fn start(settings: crate::model::Settings) -> Self {
        let progress = Arc::new(Mutex::new(Progress { total: 7, text: "Starte …".into(), ..Default::default() }));
        let p = progress.clone();
        std::thread::Builder::new()
            .name("vorladen".into())
            .spawn(move || {
                let step = |n: usize, t: &str| {
                    let mut g = p.lock();
                    g.step = n;
                    g.text = t.into();
                };
                let found = |t: String| p.lock().found.push(t);
                step(0, "Audiogeräte werden gesucht …");
                let ins = crate::audio::list_input_devices().len();
                let outs = crate::audio::list_output_devices().len();
                found(format!("{ins} Eingänge, {outs} Ausgänge"));
                step(1, "Kameras und Capture-Sticks werden gesucht …");
                let cams = crate::sources::list_webcams().len();
                found(format!("{cams} Kamera(s)/Capture-Gerät(e)"));
                step(2, "Bildschirme werden erkannt …");
                let mons = crate::sources::list_monitors().len();
                if mons > 0 {
                    found(format!("{mons} Bildschirm(e)"));
                }
                step(3, "ffmpeg wird gesucht …");
                #[cfg(target_os = "ios")]
                let ff: Option<std::path::PathBuf> = {
                    found("iPad: Hardware-Encoder (H.264/HEVC, AAC) + eigener RTMP-Sender".into());
                    None
                };
                #[cfg(not(target_os = "ios"))]
                let ff = crate::output::find_ffmpeg(&settings);
                #[cfg(not(target_os = "ios"))]
                found(if ff.is_some() { "ffmpeg gefunden".into() } else { "ffmpeg fehlt (für Streams nötig)".into() });
                step(4, "Encoder werden geprüft …");
                if ff.is_some() {
                    // Ergebnis wird zwischengespeichert: Stream und Aufnahme starten später schneller.
                    if let Ok(list) = crate::output::probe_encoders(&settings) {
                        let ok: Vec<String> = list.into_iter().filter(|(_, ok)| *ok).map(|(n, _)| n).collect();
                        found(format!("Encoder: {}", if ok.is_empty() { "keiner".into() } else { ok.join(", ") }));
                    }
                }
                step(5, "Netzwerk wird vorbereitet …");
                let ips = crate::net::local_ips().len();
                found(format!("{ips} Netzwerkverbindung(en)"));
                step(6, "Oberfläche wird aufgebaut …");
                std::thread::sleep(Duration::from_millis(150));
                let mut g = p.lock();
                g.step = 7;
                g.done = true;
            })
            .ok();
        Self { start: Instant::now(), progress, shown: 0.0, finished_at: None }
    }

    /// Fertig und lange genug gezeigt?
    pub fn finished(&mut self) -> bool {
        let done = self.progress.lock().done;
        if done && self.start.elapsed() >= MIN_TIME && self.shown > 0.995 {
            return self.finished_at.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(120);
        }
        false
    }

    pub fn summary(&self) -> Vec<String> {
        self.progress.lock().found.clone()
    }

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let rect = ctx.content_rect();
        let p = ui.painter();
        let (step, total, text) = {
            let g = self.progress.lock();
            (g.step, g.total.max(1), g.text.clone())
        };
        // Fortschritt weich nachziehen, aber nicht schneller als die Mindestzeit.
        let target = (step as f32 / total as f32).min((self.start.elapsed().as_secs_f32() / MIN_TIME.as_secs_f32()).min(1.0));
        self.shown += (target - self.shown) * 0.12;
        if (target - self.shown).abs() < 0.002 {
            self.shown = target;
        }

        // Hintergrund: fast schwarz mit rotem Schimmer unten links.
        p.rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(14, 13, 16));
        let glow = Rect::from_center_size(rect.left_bottom() + Vec2::new(rect.width() * 0.05, 0.0), Vec2::splat(rect.width() * 0.9));
        p.add(egui::epaint::RectShape::filled(glow, CornerRadius::same(255), Color32::from_rgba_unmultiplied(120, 20, 34, 60)).with_blur_width(rect.width() * 0.5));
        // Großes Logo als Wasserzeichen rechts.
        let wm = Rect::from_center_size(Pos2::new(rect.right() - rect.width() * 0.16, rect.center().y), Vec2::new(rect.height() * 0.62, rect.height() * 1.05));
        logo(p, wm, Color32::from_white_alpha(10), Color32::from_white_alpha(7), Color32::from_white_alpha(12));
        p.rect_stroke(rect.shrink(0.5), CornerRadius::ZERO, Stroke::new(1.0, Color32::from_white_alpha(16)), egui::StrokeKind::Inside);

        // Logo links
        let h = rect.height();
        let lr = Rect::from_min_size(Pos2::new(rect.left() + h * 0.09, rect.top() + h * 0.24), Vec2::new(h * 0.16, h * 0.27));
        logo(p, lr, Color32::from_rgb(180, 180, 186), Color32::from_rgb(120, 120, 128), Color32::from_rgb(235, 235, 240));

        // Titel
        let tx = lr.right() + h * 0.1;
        let ty = lr.center().y - h * 0.03;
        let big = FontId::proportional(h * 0.115);
        let g1 = p.layout_no_wrap("MLGRT".into(), big.clone(), Color32::WHITE);
        let w1 = g1.size().x;
        // Fett durch leichtes Doppeln (Systemschrift hat nicht immer einen Bold-Schnitt).
        p.galley(Pos2::new(tx, ty - g1.size().y / 2.0), g1.clone(), Color32::WHITE);
        p.galley(Pos2::new(tx + 1.2, ty - g1.size().y / 2.0), g1, Color32::WHITE);
        let g2 = p.layout_no_wrap("Broadcast".into(), big, Color32::from_rgb(170, 170, 178));
        p.galley(Pos2::new(tx + w1 + h * 0.03, ty - g2.size().y / 2.0), g2, Color32::from_rgb(170, 170, 178));
        // Rote Linie unter MLGRT
        let line_y = ty + h * 0.075;
        p.line_segment([Pos2::new(tx + 2.0, line_y), Pos2::new(tx + w1 * 0.55, line_y)], Stroke::new((h * 0.007).max(2.0), RED));
        p.text(Pos2::new(tx, line_y + h * 0.06), Align2::LEFT_CENTER, "Streaming und Regie für die Schülerzeitung", FontId::proportional(h * 0.036), Color32::from_rgb(160, 160, 168));

        // Unten: Status, Version, Fortschritt
        let by = rect.bottom() - h * 0.07;
        p.text(Pos2::new(rect.left() + h * 0.04, by), Align2::LEFT_CENTER, &text, FontId::proportional(h * 0.03), Color32::from_rgb(150, 150, 158));
        p.text(
            Pos2::new(rect.right() - h * 0.04, by),
            Align2::RIGHT_CENTER,
            format!("Version {VERSION}  ·  {SCHOOL}"),
            FontId::proportional(h * 0.03),
            Color32::from_rgb(120, 120, 128),
        );
        let track = Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 3.0), rect.right_bottom());
        p.rect_filled(track, CornerRadius::ZERO, Color32::from_white_alpha(14));
        let fill = Rect::from_min_max(track.min, Pos2::new(rect.left() + rect.width() * self.shown, track.max.y));
        p.rect_filled(fill, CornerRadius::ZERO, RED);
        // Leuchtender Kopf des Balkens
        if self.shown < 0.999 {
            let head = Rect::from_center_size(Pos2::new(fill.right(), fill.center().y), Vec2::new(40.0, 6.0));
            p.add(egui::epaint::RectShape::filled(head, CornerRadius::same(3), Color32::from_rgba_unmultiplied(255, 60, 70, 120)).with_blur_width(16.0));
        }
        let _ = glass::is_light();
        ctx.request_repaint();
    }
}

/// Logo als Vektorgrafik: gestaffelte Säulen mit Kreis unten und Grundlinie.
pub fn logo(p: &egui::Painter, r: Rect, light: Color32, dark: Color32, accent: Color32) {
    let pt = |x: f32, y: f32| Pos2::new(r.left() + x * r.width(), r.top() + y * r.height());
    // Hintere Säule (rechts, dunkler)
    p.add(Shape::convex_polygon(vec![pt(0.62, 0.10), pt(0.92, 0.0), pt(0.92, 0.88), pt(0.62, 0.88)], dark, Stroke::NONE));
    // Vordere Säule (links, hell) mit schräger Oberkante
    p.add(Shape::convex_polygon(vec![pt(0.08, 0.0), pt(0.62, 0.36), pt(0.62, 0.88), pt(0.08, 0.88)], light, Stroke::NONE));
    // Innenfenster (dunkler Schacht)
    p.add(Shape::convex_polygon(vec![pt(0.24, 0.24), pt(0.48, 0.40), pt(0.48, 0.64), pt(0.24, 0.64)], dark, Stroke::NONE));
    // Kreis unten
    let c = pt(0.42, 0.74);
    let rad = r.width() * 0.2;
    p.circle_filled(c, rad, dark);
    p.circle_stroke(c, rad * 0.78, Stroke::new((r.width() * 0.06).max(1.5), accent));
    // Grundlinie
    p.line_segment([pt(0.04, 0.95), pt(0.96, 0.95)], Stroke::new((r.width() * 0.035).max(1.0), accent));
}
