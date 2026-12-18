//! Hauptfenster: eigene Titelleiste, andockbare Panels, Statusleiste und Dialoge.

mod dialogs;
pub mod glass;
pub mod icons;
mod panels;

use crate::model::Settings;
use crate::output;
use crate::shared::Shared;
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Vec2};
use egui_dock::{DockArea, DockState, NodeIndex};
use glass::Textures;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    Preview,
    Scenes,
    Sources,
    Properties,
    Mixer,
    Effects,
    Controls,
    Stats,
    Collab,
}

impl Tab {
    pub const ALL: [Tab; 9] = [
        Tab::Preview,
        Tab::Scenes,
        Tab::Sources,
        Tab::Properties,
        Tab::Mixer,
        Tab::Effects,
        Tab::Controls,
        Tab::Collab,
        Tab::Stats,
    ];
    pub fn title(&self) -> &'static str {
        match self {
            Tab::Preview => "Vorschau",
            Tab::Scenes => "Szenen",
            Tab::Sources => "Quellen",
            Tab::Properties => "Eigenschaften",
            Tab::Mixer => "Audio-Mixer",
            Tab::Effects => "Effekte & Voice-Changer",
            Tab::Controls => "Steuerung",
            Tab::Stats => "Statistik",
            Tab::Collab => "Zusammenarbeit",
        }
    }
}

pub fn default_layout() -> DockState<Tab> {
    let mut d = DockState::new(vec![Tab::Preview]);
    let s = d.main_surface_mut();
    let [main, bottom] = s.split_below(NodeIndex::root(), 0.64, vec![Tab::Mixer, Tab::Effects]);
    let [_, right] = s.split_right(main, 0.78, vec![Tab::Controls, Tab::Collab, Tab::Stats]);
    let [_, _] = s.split_below(right, 0.45, vec![Tab::Properties]);
    let [_, left] = s.split_left(bottom, 0.34, vec![Tab::Scenes]);
    let [_, _] = s.split_right(left, 0.5, vec![Tab::Sources]);
    d
}

pub enum DragMode {
    Move,
    Resize(usize),
}

pub struct Drag {
    pub item: u64,
    pub mode: DragMode,
    pub start_canvas: Pos2,
    pub orig: [f32; 4],
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

pub struct UiState {
    pub tex: Textures,
    pub preview_tex: Option<egui::TextureHandle>,
    pub preview_seq: u64,
    pub selected_item: Option<u64>,
    pub selected_track: Option<u64>,
    pub drag: Option<Drag>,
    pub add_dialog: Option<dialogs::AddDialog>,
    pub settings: Option<Settings>,
    pub add_track: bool,
    pub toast: Option<Toast>,
    pub renaming: Option<(u64, String)>,
    pub translucent: bool,
    pub focus_tab: Option<Tab>,
    pub demo: bool,
    pub net: Arc<crate::net::Net>,
    pub share: Option<dialogs::ShareDialog>,
    pub collab_name: String,
    pub collab_code: String,
    pub collab_addr: String,
    pub collab_port: u16,
}

impl UiState {
    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        self.toast = Some(Toast { text: text.into(), error, at: Instant::now() });
    }
}

pub struct App {
    shared: Arc<Shared>,
    dock: DockState<Tab>,
    st: UiState,
    saved_rev: u64,
    last_save: Instant,
    layout_dirty_at: Option<Instant>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shared: Arc<Shared>, net: Arc<crate::net::Net>) -> Self {
        *shared.repaint.lock() = Some(cc.egui_ctx.clone());
        if std::env::var("KLARSICHT_LIGHT").is_ok() {
            shared.project.write().settings.light = true;
        }
        glass::set_light(shared.project.read().settings.light);
        glass::apply_theme(&cc.egui_ctx);
        load_system_font(&cc.egui_ctx);

        #[allow(unused_mut)]
        let mut translucent = false;
        #[cfg(windows)]
        {
            if window_vibrancy::apply_mica(cc, Some(true)).is_ok() {
                translucent = true;
            } else if window_vibrancy::apply_acrylic(cc, Some((10, 12, 22, 170))).is_ok() {
                translucent = true;
            }
        }

        let dock = crate::storage::load_layout::<DockState<Tab>>()
            .filter(|d| d.iter_all_tabs().any(|(_, t)| *t == Tab::Preview))
            .unwrap_or_else(default_layout);
        // Nur für Screenshots: ein einzelnes Panel groß zeigen.
        let dock = match std::env::var("KLARSICHT_ONLY").ok().and_then(|f| Tab::ALL.into_iter().find(|t| format!("{t:?}") == f)) {
            Some(t) => DockState::new(vec![t, Tab::Preview]),
            None => dock,
        };
        let selected_track = shared.project.read().tracks.first().map(|t| t.id);
        if let Some(id) = selected_track {
            shared.audio.lock().spectrum_track = id;
        }
        let rev = shared.rev();
        Self {
            st: UiState {
                tex: Textures::new(&cc.egui_ctx),
                preview_tex: None,
                preview_seq: 0,
                selected_item: None,
                selected_track,
                drag: None,
                add_dialog: None,
                settings: None,
                add_track: false,
                toast: None,
                renaming: None,
                translucent,
                focus_tab: std::env::var("KLARSICHT_FOCUS").ok().and_then(|f| Tab::ALL.into_iter().find(|t| format!("{t:?}") == f)),
                demo: std::env::var("KLARSICHT_DEMO").is_ok(),
                net,
                share: None,
                collab_name: std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "Mein PC".into()),
                collab_code: format!("{:04}", (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) / 7) % 10_000),
                collab_addr: String::new(),
                collab_port: crate::net::DEFAULT_PORT,
            },
            shared,
            dock,
            saved_rev: rev,
            last_save: Instant::now(),
            layout_dirty_at: None,
        }
    }

    fn save(&mut self, force: bool) {
        let rev = self.shared.rev();
        if rev != self.saved_rev && (force || self.last_save.elapsed() > Duration::from_secs(2)) {
            crate::storage::save_project(&self.shared.project.read());
            self.saved_rev = rev;
            self.last_save = Instant::now();
        }
        if let Some(t) = self.layout_dirty_at {
            if force || t.elapsed() > Duration::from_secs(2) {
                crate::storage::save_layout(&self.dock);
                self.layout_dirty_at = None;
            }
        }
    }

    fn title_bar(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let ctx = ui.ctx().clone();
        // Ziehen und Doppelklick auf freie Flächen bewegen bzw. maximieren das Fenster.
        let bg = ui.interact(rect, ui.scope_id().with("titlebar"), Sense::click_and_drag());
        if bg.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if bg.double_clicked() {
            let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }

        let p = ui.painter();
        // Logo: schlichter Ring.
        let lc = Pos2::new(rect.left() + 26.0, rect.center().y);
        p.circle_stroke(lc, 8.0, egui::Stroke::new(2.0, glass::text()));
        p.circle_filled(lc, 3.0, glass::text());
        p.text(Pos2::new(rect.left() + 44.0, rect.center().y), Align2::LEFT_CENTER, "Klarsicht", FontId::proportional(15.5), glass::text());

        let (rec, live) = {
            let o = self.shared.outputs.lock();
            (o.rec.is_some(), o.stream.is_some())
        };
        let scene = self.shared.project.read().active_scene().map(|s| s.name.clone()).unwrap_or_default();

        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(8.0, 6.0))), |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(130.0);
                ui.menu_button(egui::RichText::new("Datei ▾").color(glass::dim()), |ui| {
                    if ui.button("Als OBS-Szenensammlung exportieren …").clicked() {
                        dialogs::export_obs(&self.shared, &mut self.st);
                        ui.close();
                    }
                    if ui.button("Szenen teilen …").clicked() {
                        self.st.share = Some(dialogs::ShareDialog::new(&self.shared));
                        ui.close();
                    }
                    if ui.button("Paket importieren …").clicked() {
                        dialogs::import_file(&self.shared, &mut self.st);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Zusammenarbeit …").clicked() {
                        self.st.focus_tab = Some(Tab::Collab);
                        ui.close();
                    }
                });
                let menu = ui.menu_button(egui::RichText::new("Ansicht ▾").color(glass::dim()), |ui| {
                    ui.label(egui::RichText::new("Panels einblenden").color(glass::dim()).size(11.0));
                    for tab in Tab::ALL {
                        let open = self.dock.find_tab(&tab).is_some();
                        let mut checked = open;
                        if ui.checkbox(&mut checked, tab.title()).changed() {
                            if open {
                                if let Some(loc) = self.dock.find_tab(&tab) {
                                    self.dock.remove_tab(loc);
                                }
                            } else {
                                self.dock.push_to_focused_leaf(tab);
                            }
                            self.layout_dirty_at = Some(Instant::now());
                        }
                    }
                    ui.separator();
                    if ui.button("Layout zurücksetzen").clicked() {
                        self.dock = default_layout();
                        self.layout_dirty_at = Some(Instant::now());
                        ui.close();
                    }
                    ui.label(egui::RichText::new("Tipp: Reiter an den Rand ziehen,\num ein Panel links, rechts, oben\noder unten anzudocken.").size(11.0).color(glass::dim()));
                });
                let _ = menu;
                let light = glass::is_light();
                if ui.button(egui::RichText::new(if light { "Dunkel" } else { "Hell" }).color(glass::dim())).on_hover_text("Design umschalten").clicked() {
                    self.shared.project.write().settings.light = !light;
                    self.shared.touch();
                }
                if ui.button(egui::RichText::new("Einstellungen").color(glass::dim())).clicked() {
                    self.st.settings = Some(self.shared.project.read().settings.clone());
                }

                // Mitte: aktive Szene und Status.
                let mid = rect.center().x;
                let painter = ui.painter();
                let pill_w = 260.0;
                let pill = Rect::from_center_size(Pos2::new(mid, rect.center().y), Vec2::new(pill_w, 26.0));
                painter.rect_filled(pill, CornerRadius::same(13), glass::fg(12));
                glass::rim(painter, pill, 13);
                let mut x = pill.left() + 14.0;
                let t = ctx.input(|i| i.time);
                let blink = ((t * 2.0).sin() * 0.5 + 0.5) as f32;
                if rec {
                    painter.circle_filled(Pos2::new(x + 4.0, pill.center().y), 4.5, glass::with_alpha(glass::REC, (140.0 + 115.0 * blink) as u8));
                    painter.text(Pos2::new(x + 13.0, pill.center().y), Align2::LEFT_CENTER, "REC", FontId::proportional(11.5), glass::REC);
                    x += 46.0;
                }
                if live {
                    painter.circle_filled(Pos2::new(x + 4.0, pill.center().y), 4.5, glass::LIVE);
                    painter.text(Pos2::new(x + 13.0, pill.center().y), Align2::LEFT_CENTER, "LIVE", FontId::proportional(11.5), glass::LIVE);
                }
                painter.text(pill.center() + Vec2::new(if rec || live { 30.0 } else { 0.0 }, 0.0), Align2::CENTER_CENTER, &scene, FontId::proportional(13.0), glass::text());
                if rec || live {
                    ctx.request_repaint_after(Duration::from_millis(50));
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    window_button(ui, "✕", glass::REC, || ctx.send_viewport_cmd(egui::ViewportCommand::Close));
                    let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    window_button(ui, if max { "❐" } else { "☐" }, glass::accent(), || ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max)));
                    window_button(ui, "—", glass::accent(), || ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)));
                    ui.add_space(10.0);
                    let mb = memory_stats::memory_stats().map(|m| m.physical_mem as f64 / 1_048_576.0).unwrap_or(0.0);
                    let txt = format!("RAM {mb:.0} MB");
                    let galley = ui.painter().layout_no_wrap(txt, FontId::proportional(12.0), glass::OK);
                    let (r, resp) = ui.allocate_exact_size(galley.size() + Vec2::new(20.0, 10.0), Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::same(11), glass::with_alpha(glass::OK, 22));
                    glass::rim(ui.painter(), r, 11);
                    ui.painter().galley(r.center() - galley.size() / 2.0, galley, glass::OK);
                    resp.on_hover_text("Arbeitsspeicher, den Klarsicht gerade belegt");
                });
            });
        });
    }

    fn status_bar(&self, ui: &mut egui::Ui) {
        let st = self.shared.stats.lock().clone();
        let (rs, ss) = {
            let o = self.shared.outputs.lock();
            let r = o.rec_status.lock().clone();
            let st = o.stream_status.lock().clone();
            (r, st)
        };
        ui.horizontal_centered(|ui| {
            ui.add_space(14.0);
            let dim = |t: String| egui::RichText::new(t).size(11.5).color(glass::dim());
            ui.label(dim(format!("{:.0} fps", st.fps)));
            ui.label(dim(format!("Bildaufbau {:.1} ms", st.render_ms)));
            ui.label(dim(format!("Ausgelassen {}", st.dropped + rs.dropped + ss.dropped)));
            let nv = self.st.net.view.lock().clone();
            match nv.mode {
                crate::net::Mode::Hosting => {
                    ui.label(egui::RichText::new(format!("⇄ Gastgeber · {} verbunden", nv.peers.len())).size(11.5).color(glass::accent()));
                }
                crate::net::Mode::Connected => {
                    ui.label(egui::RichText::new(format!("⇄ verbunden mit {}", nv.host_name)).size(11.5).color(glass::accent()));
                }
                _ => {}
            }
            if rs.running {
                let secs = rs.started.map(|s| s.elapsed().as_secs()).unwrap_or(0);
                ui.label(egui::RichText::new(format!("● REC {}", hms(secs))).size(11.5).color(glass::REC));
            }
            if ss.running {
                let secs = ss.started.map(|s| s.elapsed().as_secs()).unwrap_or(0);
                ui.label(egui::RichText::new(format!("● LIVE {} · {:.0} kbit/s", hms(secs), ss.kbps)).size(11.5).color(glass::LIVE));
            }
        });
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (f9, f10, num) = ctx.input(|i| {
            let mut num = None;
            let keys = [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5, egui::Key::Num6, egui::Key::Num7, egui::Key::Num8, egui::Key::Num9];
            for (n, k) in keys.iter().enumerate() {
                if i.modifiers.ctrl && i.key_pressed(*k) {
                    num = Some(n);
                }
            }
            (i.key_pressed(egui::Key::F9), i.key_pressed(egui::Key::F10), num)
        });
        if f9 {
            panels::toggle_recording(&self.shared, &mut self.st);
        }
        if f10 {
            panels::toggle_stream(&self.shared, &mut self.st);
        }
        if let Some(n) = num {
            let mut p = self.shared.project.write();
            if n < p.scenes.len() {
                p.active = n;
                drop(p);
                self.shared.touch();
            }
        }
    }

    /// Ränder des rahmenlosen Fensters zum Vergrößern/Verkleinern.
    fn resize_edges(&self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let rect = ctx.content_rect();
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let m = 6.0;
        let (l, r, t, b) = (pos.x - rect.left() < m, rect.right() - pos.x < m, pos.y - rect.top() < m, rect.bottom() - pos.y < m);
        use egui::viewport::ResizeDirection as D;
        let dir = match (l, r, t, b) {
            (true, _, true, _) => Some(D::NorthWest),
            (_, true, true, _) => Some(D::NorthEast),
            (true, _, _, true) => Some(D::SouthWest),
            (_, true, _, true) => Some(D::SouthEast),
            (true, ..) => Some(D::West),
            (_, true, ..) => Some(D::East),
            (_, _, true, _) => Some(D::North),
            (_, _, _, true) => Some(D::South),
            _ => None,
        };
        if let Some(d) = dir {
            let icon = match d {
                D::North | D::South => egui::CursorIcon::ResizeVertical,
                D::East | D::West => egui::CursorIcon::ResizeHorizontal,
                D::NorthWest | D::SouthEast => egui::CursorIcon::ResizeNwSe,
                D::NorthEast | D::SouthWest => egui::CursorIcon::ResizeNeSw,
            };
            ctx.set_cursor_icon(icon);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
            }
        }
    }
}

fn hms(s: u64) -> String {
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

fn window_button(ui: &mut egui::Ui, icon: &str, hover: Color32, on_click: impl FnOnce()) {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(34.0, 26.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, CornerRadius::same(8), glass::with_alpha(hover, 70));
    }
    p.text(r.center(), Align2::CENTER_CENTER, icon, FontId::proportional(13.0), if resp.hovered() { Color32::WHITE } else { glass::dim() });
    if resp.clicked() {
        on_click();
    }
}

fn load_system_font(ctx: &egui::Context) {
    let candidates = [
        "C:\\Windows\\Fonts\\SegUIVar.ttf",
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    if let Some(data) = candidates.iter().find_map(|p| std::fs::read(p).ok()) {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("system".into(), Arc::new(egui::FontData::from_owned(data)));
        if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            f.insert(0, "system".into());
        }
        ctx.set_fonts(fonts);
    }
}

impl eframe::App for App {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] {
        if self.st.translucent {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            if glass::is_light() { [0.92, 0.92, 0.94, 1.0] } else { [0.015, 0.015, 0.02, 1.0] }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let want_light = self.shared.project.read().settings.light;
        if want_light != glass::is_light() {
            glass::set_light(want_light);
            glass::apply_theme(&ctx);
        }
        let full = ctx.content_rect();
        glass::background(ui.painter(), full, self.st.translucent, ctx.input(|i| i.time));
        self.handle_keys(&ctx);
        self.shared.outputs.lock().reap();

        egui::Panel::top("titlebar").exact_size(44.0).frame(egui::Frame::NONE).show(ui, |ui| self.title_bar(ui));
        egui::Panel::bottom("statusbar").exact_size(26.0).frame(egui::Frame::NONE).show(ui, |ui| self.status_bar(ui));

        let mut style = egui_dock::Style::from_egui(ui.style());
        panels::dock_style(&mut style);
        let mut viewer = panels::Viewer { s: &self.shared, st: &mut self.st };
        let before = format!("{:?}", self.dock.iter_all_tabs().map(|(p, t)| (p, *t)).collect::<Vec<_>>());
        egui::CentralPanel::no_frame().show(ui, |ui| {
            DockArea::new(&mut self.dock)
                .style(style)
                .show_leaf_collapse_buttons(false)
                .show_leaf_close_all_buttons(false)
                .show_inside(ui, &mut viewer);
        });
        let after = format!("{:?}", self.dock.iter_all_tabs().map(|(p, t)| (p, *t)).collect::<Vec<_>>());
        if before != after {
            self.layout_dirty_at = Some(Instant::now());
        }
        if let Some(tab) = self.st.focus_tab.take() {
            if let Some(loc) = self.dock.find_tab(&tab) {
                let _ = self.dock.set_active_tab(loc);
            } else {
                self.dock.push_to_focused_leaf(tab);
            }
        }

        dialogs::show(&ctx, &self.shared, &mut self.st);
        self.resize_edges(&ctx);

        // Kurze Meldungen unten in der Mitte.
        if let Some(t) = &self.st.toast {
            let age = t.at.elapsed().as_secs_f32();
            let life = if t.error { 7.0 } else { 3.5 };
            if age > life {
                self.st.toast = None;
            } else {
                let a = ((life - age) * 3.0).min(1.0);
                let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("toast")));
                let galley = p.layout(t.text.clone(), FontId::proportional(13.5), glass::text(), 560.0);
                let size = galley.size() + Vec2::new(36.0, 20.0);
                let r = Rect::from_center_size(Pos2::new(full.center().x, full.bottom() - 70.0), size);
                let tint = if t.error { glass::with_alpha(glass::REC, (110.0 * a) as u8) } else { glass::with_alpha(glass::glass_fill(), (240.0 * a) as u8) };
                glass::panel(&p, &self.st.tex, r, 16, tint, true);
                p.galley(r.center() - galley.size() / 2.0, galley, glass::text());
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }

        if self.st.demo {
            panels::demo_signals(&self.shared);
        }
        self.save(false);
        // Neue Vorschau-Bilder lösen von selbst ein Neuzeichnen aus; sonst gelegentlich für Pegel.
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        output::stop_recording(&mut self.shared.outputs.lock());
        output::stop_stream(&mut self.shared.outputs.lock());
        self.layout_dirty_at = Some(Instant::now());
        self.save(true);
        std::thread::sleep(Duration::from_millis(300));
    }
}
