//! Selbst gezeichnete Symbole (keine Schrift nötig, gestochen scharf in jeder Größe).

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use std::f32::consts::PI;

#[derive(Clone, Copy, PartialEq)]
#[allow(dead_code)] // Vorrat an Symbolen
pub enum Icon {
    Plus,
    Minus,
    Up,
    Down,
    Copy,
    Gear,
    Mic,
    Speaker,
    Muted,
    Headphones,
    Eye,
    EyeOff,
    Lock,
    Unlock,
    Monitor,
    Window,
    Camera,
    Image,
    Text,
    Color,
    Pattern,
    Warn,
    Close,
    Maximize,
    Restore,
    Minimize,
    Chevron,
    ChevronRight,
    Play,
    Dots,
    Link,
    Antenna,
    Keyboard,
    Person,
    Wrench,
    Record,
    Folder,
    Group,
    Filter,
    Transition,
    Check,
    Film,
    Slides,
    Clock,
    Gamepad,
    Globe,
    Layers,
    Pause,
    Stop,
    SkipNext,
    SkipPrev,
    Restart,
}

fn arc(c: Pos2, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    let n = 18;
    (0..=n).map(|i| {
        let a = a0 + (a1 - a0) * i as f32 / n as f32;
        Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r)
    }).collect()
}

pub fn paint(p: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let u = s / 16.0; // Raster: 16 Einheiten
    let st = Stroke::new((1.5 * u).max(1.2), color);
    let pt = |x: f32, y: f32| Pos2::new(c.x + x * u, c.y + y * u);
    let r = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(pt(x0, y0), pt(x1, y1));
    match icon {
        Icon::Plus => {
            p.line_segment([pt(-5.0, 0.0), pt(5.0, 0.0)], st);
            p.line_segment([pt(0.0, -5.0), pt(0.0, 5.0)], st);
        }
        Icon::Minus => {
            p.line_segment([pt(-5.0, 0.0), pt(5.0, 0.0)], st);
        }
        Icon::Up | Icon::Down => {
            let k = if icon == Icon::Up { 1.0 } else { -1.0 };
            p.line_segment([pt(0.0, 5.0 * k), pt(0.0, -5.0 * k)], st);
            p.add(Shape::line(vec![pt(-4.0, -1.0 * k), pt(0.0, -5.0 * k), pt(4.0, -1.0 * k)], st));
        }
        Icon::Copy => {
            p.rect_stroke(r(-5.0, -5.0, 2.0, 2.0), CornerRadius::same((1.5 * u) as u8), st, StrokeKind::Middle);
            p.rect_stroke(r(-2.0, -2.0, 5.0, 5.0), CornerRadius::same((1.5 * u) as u8), st, StrokeKind::Middle);
        }
        Icon::Gear => {
            p.circle_stroke(c, 3.2 * u, st);
            for i in 0..8 {
                let a = i as f32 * PI / 4.0;
                let (sn, cs) = a.sin_cos();
                p.line_segment([Pos2::new(c.x + cs * 4.6 * u, c.y + sn * 4.6 * u), Pos2::new(c.x + cs * 6.4 * u, c.y + sn * 6.4 * u)], Stroke::new(st.width * 1.3, color));
            }
        }
        Icon::Mic => {
            p.rect_stroke(r(-2.5, -6.5, 2.5, 2.0), CornerRadius::same((2.5 * u) as u8), st, StrokeKind::Middle);
            p.add(Shape::line(arc(pt(0.0, -0.5), 5.0 * u, 0.0, PI), st));
            p.line_segment([pt(0.0, 4.5), pt(0.0, 6.5)], st);
            p.line_segment([pt(-3.0, 6.5), pt(3.0, 6.5)], st);
        }
        Icon::Speaker | Icon::Muted => {
            p.add(Shape::convex_polygon(vec![pt(-6.0, -2.0), pt(-3.0, -2.0), pt(1.0, -5.5), pt(1.0, 5.5), pt(-3.0, 2.0), pt(-6.0, 2.0)], color, Stroke::NONE));
            if icon == Icon::Speaker {
                p.add(Shape::line(arc(pt(1.0, 0.0), 3.0 * u, -PI / 3.5, PI / 3.5), st));
                p.add(Shape::line(arc(pt(1.0, 0.0), 6.0 * u, -PI / 3.5, PI / 3.5), st));
            } else {
                p.line_segment([pt(3.0, -3.0), pt(7.0, 3.0)], st);
                p.line_segment([pt(3.0, 3.0), pt(7.0, -3.0)], st);
            }
        }
        Icon::Headphones => {
            p.add(Shape::line(arc(pt(0.0, 1.0), 6.0 * u, PI, 2.0 * PI), st));
            p.rect_filled(r(-7.0, 1.0, -3.5, 6.5), CornerRadius::same((1.2 * u) as u8), color);
            p.rect_filled(r(3.5, 1.0, 7.0, 6.5), CornerRadius::same((1.2 * u) as u8), color);
        }
        Icon::Eye | Icon::EyeOff => {
            let mut pts = arc(pt(0.0, 6.0), 9.2 * u, -PI * 0.78, -PI * 0.22);
            let mut lower = arc(pt(0.0, -6.0), 9.2 * u, PI * 0.22, PI * 0.78);
            pts.append(&mut lower);
            p.add(Shape::closed_line(pts, st));
            p.circle_filled(c, 2.2 * u, color);
            if icon == Icon::EyeOff {
                p.line_segment([pt(-6.5, -6.0), pt(6.5, 6.0)], Stroke::new(st.width, color));
            }
        }
        Icon::Lock | Icon::Unlock => {
            p.rect_filled(r(-5.0, -1.0, 5.0, 6.5), CornerRadius::same((1.5 * u) as u8), color);
            let (a0, a1) = if icon == Icon::Lock { (PI, 2.0 * PI) } else { (PI * 1.15, PI * 1.85) };
            let cx = if icon == Icon::Lock { 0.0 } else { 2.5 };
            p.add(Shape::line(arc(pt(cx, -2.0), 3.3 * u, a0, a1), st));
            if icon == Icon::Lock {
                p.line_segment([pt(-3.3, -2.0), pt(-3.3, -1.0)], st);
                p.line_segment([pt(3.3, -2.0), pt(3.3, -1.0)], st);
            }
        }
        Icon::Monitor => {
            p.rect_stroke(r(-7.0, -5.5, 7.0, 3.5), CornerRadius::same((1.5 * u) as u8), st, StrokeKind::Middle);
            p.line_segment([pt(0.0, 3.5), pt(0.0, 6.0)], st);
            p.line_segment([pt(-3.5, 6.0), pt(3.5, 6.0)], st);
        }
        Icon::Window => {
            p.rect_stroke(r(-7.0, -5.5, 7.0, 5.5), CornerRadius::same((1.5 * u) as u8), st, StrokeKind::Middle);
            p.line_segment([pt(-7.0, -2.5), pt(7.0, -2.5)], st);
            p.circle_filled(pt(-5.0, -4.0), 0.7 * u, color);
            p.circle_filled(pt(-3.0, -4.0), 0.7 * u, color);
        }
        Icon::Camera => {
            p.rect_stroke(r(-7.0, -4.0, 3.0, 4.0), CornerRadius::same((1.5 * u) as u8), st, StrokeKind::Middle);
            p.add(Shape::convex_polygon(vec![pt(3.5, -1.0), pt(7.5, -3.5), pt(7.5, 3.5), pt(3.5, 1.0)], color, Stroke::NONE));
        }
        Icon::Image => {
            p.rect_stroke(r(-7.0, -5.5, 7.0, 5.5), CornerRadius::same((1.5 * u) as u8), st, StrokeKind::Middle);
            p.add(Shape::line(vec![pt(-6.0, 4.0), pt(-2.0, -0.5), pt(1.0, 2.5), pt(3.0, 0.5), pt(6.0, 4.0)], st));
            p.circle_filled(pt(3.0, -2.5), 1.3 * u, color);
        }
        Icon::Text => {
            p.line_segment([pt(-5.0, -5.5), pt(5.0, -5.5)], Stroke::new(st.width * 1.2, color));
            p.line_segment([pt(0.0, -5.5), pt(0.0, 6.0)], Stroke::new(st.width * 1.2, color));
        }
        Icon::Color => {
            p.rect_filled(r(-5.5, -5.5, 5.5, 5.5), CornerRadius::same((2.0 * u) as u8), color);
        }
        Icon::Pattern => {
            for (i, x) in [-5.0f32, -1.5, 2.0].iter().enumerate() {
                let a = [255u8, 170, 100][i];
                p.rect_filled(r(*x, -5.5, x + 3.0, 5.5), CornerRadius::same(1), Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a));
            }
        }
        Icon::Close => {
            p.line_segment([pt(-4.5, -4.5), pt(4.5, 4.5)], st);
            p.line_segment([pt(-4.5, 4.5), pt(4.5, -4.5)], st);
        }
        Icon::Maximize => {
            p.rect_stroke(r(-4.5, -4.5, 4.5, 4.5), CornerRadius::same((1.0 * u) as u8), st, StrokeKind::Middle);
        }
        Icon::Restore => {
            p.rect_stroke(r(-4.5, -2.5, 2.5, 4.5), CornerRadius::same((1.0 * u) as u8), st, StrokeKind::Middle);
            p.add(Shape::line(vec![pt(-2.5, -2.5), pt(-2.5, -4.5), pt(4.5, -4.5), pt(4.5, 2.5), pt(2.5, 2.5)], st));
        }
        Icon::Minimize => {
            p.line_segment([pt(-4.5, 0.5), pt(4.5, 0.5)], st);
        }
        Icon::Chevron => {
            p.add(Shape::line(vec![pt(-4.0, -2.0), pt(0.0, 2.0), pt(4.0, -2.0)], st));
        }
        Icon::ChevronRight => {
            p.add(Shape::line(vec![pt(-2.0, -4.0), pt(2.0, 0.0), pt(-2.0, 4.0)], st));
        }
        Icon::Play => {
            p.add(Shape::convex_polygon(vec![pt(-3.5, -5.0), pt(5.0, 0.0), pt(-3.5, 5.0)], color, Stroke::NONE));
        }
        Icon::Dots => {
            for x in [-4.5f32, 0.0, 4.5] {
                p.circle_filled(pt(x, 0.0), 1.3 * u, color);
            }
        }
        Icon::Link => {
            p.add(Shape::line(vec![pt(-6.0, -2.0), pt(5.0, -2.0)], st));
            p.add(Shape::line(vec![pt(2.5, -4.5), pt(5.0, -2.0), pt(2.5, 0.5)], st));
            p.add(Shape::line(vec![pt(6.0, 2.5), pt(-5.0, 2.5)], st));
            p.add(Shape::line(vec![pt(-2.5, 0.0), pt(-5.0, 2.5), pt(-2.5, 5.0)], st));
        }
        Icon::Antenna => {
            p.circle_filled(pt(0.0, -1.0), 1.5 * u, color);
            p.line_segment([pt(0.0, 0.0), pt(0.0, 6.5)], st);
            p.add(Shape::line(arc(pt(0.0, -1.0), 4.0 * u, PI * 0.75, PI * 1.25), st));
            p.add(Shape::line(arc(pt(0.0, -1.0), 4.0 * u, -PI * 0.25, PI * 0.25), st));
            p.add(Shape::line(arc(pt(0.0, -1.0), 7.0 * u, PI * 0.78, PI * 1.22), st));
            p.add(Shape::line(arc(pt(0.0, -1.0), 7.0 * u, -PI * 0.22, PI * 0.22), st));
        }
        Icon::Keyboard => {
            p.rect_stroke(r(-7.0, -4.0, 7.0, 4.5), CornerRadius::same((1.5 * u) as u8), st, StrokeKind::Middle);
            for y in [-1.5f32, 1.0] {
                for x in [-4.5f32, -1.5, 1.5, 4.5] {
                    p.circle_filled(pt(x, y), 0.7 * u, color);
                }
            }
            p.line_segment([pt(-3.0, 3.0), pt(3.0, 3.0)], Stroke::new(st.width * 0.8, color));
        }
        Icon::Person => {
            p.circle_stroke(pt(0.0, -4.0), 2.2 * u, st);
            p.add(Shape::line(vec![pt(-5.0, -0.5), pt(5.0, -0.5)], st));
            p.add(Shape::line(vec![pt(0.0, -1.5), pt(0.0, 2.0), pt(-3.0, 6.5)], st));
            p.line_segment([pt(0.0, 2.0), pt(3.0, 6.5)], st);
        }
        Icon::Wrench => {
            p.line_segment([pt(-5.5, 5.5), pt(1.5, -1.5)], Stroke::new(st.width * 1.4, color));
            p.add(Shape::line(arc(pt(3.0, -3.0), 3.2 * u, PI * 0.9, PI * 2.6), st));
        }
        Icon::Record => {
            p.circle_stroke(c, 5.5 * u, st);
            p.circle_filled(c, 3.0 * u, color);
        }
        Icon::Folder => {
            p.add(Shape::closed_line(vec![pt(-7.0, -4.5), pt(-2.5, -4.5), pt(-1.0, -3.0), pt(7.0, -3.0), pt(7.0, 5.0), pt(-7.0, 5.0)], st));
        }
        Icon::Group => {
            p.add(Shape::closed_line(vec![pt(-7.0, -4.5), pt(-2.5, -4.5), pt(-1.0, -3.0), pt(7.0, -3.0), pt(7.0, 5.0), pt(-7.0, 5.0)], st));
            p.rect_filled(r(-3.5, -0.5, 3.5, 3.0), CornerRadius::same(1), color);
        }
        Icon::Filter => {
            p.add(Shape::closed_line(vec![pt(-6.5, -5.0), pt(6.5, -5.0), pt(1.5, 1.0), pt(1.5, 6.0), pt(-1.5, 4.5), pt(-1.5, 1.0)], st));
        }
        Icon::Transition => {
            p.rect_stroke(r(-7.0, -4.0, -1.0, 4.0), CornerRadius::same(1), st, StrokeKind::Middle);
            p.rect_filled(r(1.0, -4.0, 7.0, 4.0), CornerRadius::same(1), color);
        }
        Icon::Check => {
            p.add(Shape::line(vec![pt(-5.0, 0.0), pt(-1.5, 4.0), pt(5.5, -4.5)], st));
        }
        Icon::Warn => {
            p.add(Shape::closed_line(vec![pt(0.0, -6.0), pt(6.5, 5.5), pt(-6.5, 5.5)], st));
            p.line_segment([pt(0.0, -2.0), pt(0.0, 1.8)], st);
            p.circle_filled(pt(0.0, 3.6), 0.8 * u, color);
        }
        Icon::Film => {
            p.rect_stroke(r(-6.5, -5.0, 6.5, 5.0), CornerRadius::same((1.5 * u) as u8), st, egui::StrokeKind::Middle);
            for x in [-4.5f32, -1.5, 1.5, 4.5] {
                p.rect_filled(Rect::from_center_size(pt(x, -3.5), egui::vec2(1.2 * u, 1.0 * u)), CornerRadius::ZERO, color);
                p.rect_filled(Rect::from_center_size(pt(x, 3.5), egui::vec2(1.2 * u, 1.0 * u)), CornerRadius::ZERO, color);
            }
            p.add(Shape::convex_polygon(vec![pt(-1.5, -2.0), pt(2.5, 0.0), pt(-1.5, 2.0)], color, Stroke::NONE));
        }
        Icon::Slides => {
            p.rect_stroke(r(-4.0, -6.0, 6.5, 2.5), CornerRadius::same((1.0 * u) as u8), st, egui::StrokeKind::Middle);
            p.rect_stroke(r(-6.5, -3.5, 4.0, 5.5), CornerRadius::same((1.0 * u) as u8), st, egui::StrokeKind::Middle);
            p.add(Shape::line(vec![pt(-5.0, 4.0), pt(-2.0, 0.5), pt(0.0, 2.5), pt(1.5, 1.0), pt(3.0, 4.0)], st));
        }
        Icon::Clock => {
            p.circle_stroke(c, 6.0 * u, st);
            p.line_segment([pt(0.0, 0.0), pt(0.0, -3.8)], st);
            p.line_segment([pt(0.0, 0.0), pt(2.8, 1.6)], st);
        }
        Icon::Gamepad => {
            p.rect_stroke(r(-7.0, -3.5, 7.0, 4.0), CornerRadius::same((3.5 * u) as u8), st, egui::StrokeKind::Middle);
            p.line_segment([pt(-4.5, 0.2), pt(-1.5, 0.2)], st);
            p.line_segment([pt(-3.0, -1.3), pt(-3.0, 1.7)], st);
            p.circle_filled(pt(2.5, -0.6), 0.9 * u, color);
            p.circle_filled(pt(4.5, 1.0), 0.9 * u, color);
        }
        Icon::Globe => {
            p.circle_stroke(c, 6.0 * u, st);
            p.line_segment([pt(-6.0, 0.0), pt(6.0, 0.0)], st);
            p.add(Shape::line(arc(c, 6.0 * u, -1.5708, 1.5708).iter().map(|q| Pos2::new(c.x + (q.x - c.x) * 0.45, q.y)).collect(), st));
            p.add(Shape::line(arc(c, 6.0 * u, 1.5708, 4.7124).iter().map(|q| Pos2::new(c.x + (q.x - c.x) * 0.45, q.y)).collect(), st));
        }
        Icon::Layers => {
            p.add(Shape::closed_line(vec![pt(0.0, -6.0), pt(6.5, -2.5), pt(0.0, 1.0), pt(-6.5, -2.5)], st));
            p.add(Shape::line(vec![pt(-6.5, 1.0), pt(0.0, 4.5), pt(6.5, 1.0)], st));
        }
        Icon::Pause => {
            p.rect_filled(r(-4.0, -5.0, -1.2, 5.0), CornerRadius::same(1), color);
            p.rect_filled(r(1.2, -5.0, 4.0, 5.0), CornerRadius::same(1), color);
        }
        Icon::Stop => {
            p.rect_filled(r(-4.5, -4.5, 4.5, 4.5), CornerRadius::same((1.0 * u) as u8), color);
        }
        Icon::SkipNext | Icon::SkipPrev => {
            let k = if icon == Icon::SkipNext { 1.0 } else { -1.0 };
            p.add(Shape::convex_polygon(
                if k > 0.0 { vec![pt(-5.0, -5.0), pt(2.5, 0.0), pt(-5.0, 5.0)] } else { vec![pt(5.0, -5.0), pt(5.0, 5.0), pt(-2.5, 0.0)] },
                color,
                Stroke::NONE,
            ));
            p.rect_filled(if k > 0.0 { r(3.0, -5.0, 5.0, 5.0) } else { r(-5.0, -5.0, -3.0, 5.0) }, CornerRadius::ZERO, color);
        }
        Icon::Restart => {
            p.add(Shape::line(arc(c, 5.5 * u, -2.6, 2.2), st));
            let tip = pt(5.5 * (-2.6f32).cos(), 5.5 * (-2.6f32).sin());
            p.add(Shape::convex_polygon(vec![tip + egui::vec2(-2.8 * u, -0.6 * u), tip + egui::vec2(1.6 * u, -2.2 * u), tip + egui::vec2(0.6 * u, 2.4 * u)], color, Stroke::NONE));
        }
    }
}

pub fn for_kind(kind: &crate::model::SourceKind) -> Icon {
    use crate::model::SourceKind as K;
    match kind {
        K::Monitor { .. } => Icon::Monitor,
        K::Window { .. } => Icon::Window,
        K::Webcam { .. } => Icon::Camera,
        K::Image { .. } => Icon::Image,
        K::Text { .. } => Icon::Text,
        K::Color { .. } => Icon::Color,
        K::TestPattern => Icon::Pattern,
        K::Network { .. } => Icon::Link,
        K::Media(_) => Icon::Film,
        K::Slideshow(_) => Icon::Slides,
        K::SceneRef { .. } => Icon::Layers,
        K::Clock(_) => Icon::Clock,
        K::Game(_) => Icon::Gamepad,
        K::Browser(_) => Icon::Globe,
        K::AudioIn { .. } => Icon::Mic,
        K::AudioOut { .. } => Icon::Speaker,
        K::AppAudio { .. } => Icon::Window,
    }
}

/// Symbol als Element in der Zeile.
pub fn show(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    paint(ui.painter(), rect, icon, color);
    resp
}
