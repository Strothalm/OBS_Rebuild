//! Hauptfenster: eigene Titelleiste, andockbare Panels, Statusleiste und Dialoge.

mod actions;
mod broadcast;
mod dialogs;
mod filters;
mod menus;
mod projector;
pub mod glass;
mod help;
pub mod icons;
mod on_air;
mod settings;
mod collections;
mod props_window;
mod source_props;
mod transform;
mod wizard;
pub mod splash;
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
    OnAir,
    Transitions,
    Superquelle,
    Media,
}

impl Tab {
    pub const ALL: [Tab; 13] = [
        Tab::Preview,
        Tab::OnAir,
        Tab::Scenes,
        Tab::Sources,
        Tab::Properties,
        Tab::Mixer,
        Tab::Effects,
        Tab::Controls,
        Tab::Collab,
        Tab::Transitions,
        Tab::Superquelle,
        Tab::Media,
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
            Tab::OnAir => "ON AIR",
            Tab::Transitions => "Übergänge",
            Tab::Superquelle => "Superquelle",
            Tab::Media => "Mediensteuerung",
        }
    }
}

pub fn default_layout() -> DockState<Tab> {
    let mut d = DockState::new(vec![Tab::Preview, Tab::OnAir]);
    let s = d.main_surface_mut();
    let [main, bottom] = s.split_below(NodeIndex::root(), 0.64, vec![Tab::Mixer, Tab::Effects]);
    let [_, right] = s.split_right(main, 0.78, vec![Tab::Controls, Tab::Superquelle, Tab::Transitions, Tab::Collab, Tab::Stats]);
    let [_, _] = s.split_below(right, 0.45, vec![Tab::Properties]);
    let [_, left] = s.split_left(bottom, 0.34, vec![Tab::Scenes]);
    let [_, _] = s.split_right(left, 0.5, vec![Tab::Sources]);
    d
}

#[derive(Clone, Debug, PartialEq)]
pub enum Projector {
    Program,
    Preview,
    Source(u64),
    /// Alle Szenen auf einen Blick mit Vorschau und Programm (wie Multiview in OBS).
    Multiview,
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
    /// Beim Verschieben einer Gruppe: Mitglieder mit Startposition.
    pub members: Vec<(u64, f32, f32)>,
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
    pub toast: Option<Toast>,
    pub translucent: bool,
    pub focus_tab: Option<Tab>,
    pub demo: bool,
    pub tex_cache: std::collections::HashMap<u64, (egui::TextureHandle, u64)>,
    pub on_air_visible: bool,
    pub on_air_window: bool,
    pub direct_mode: bool,
    pub zoom: f32,
    pub pan: Vec2,
    pub tutorial: Option<usize>,
    pub tutorial_never: bool,
    pub show_keys: bool,
    pub clipboard: Option<crate::model::Item>,
    pub settings_ui: settings::SettingsUi,
    pub confirm: Option<actions::Confirm>,
    pub auto_recording: bool,
    pub projectors: Vec<Projector>,
    pub rename: Option<menus::Rename>,
    pub filters_for: Option<u64>,
    /// Dialog „Transformieren bearbeiten“ für diese Quelle.
    pub transform_for: Option<u64>,
    /// Eingabefeld für Stream-Adressen in der Medienquelle.
    pub media_url_buf: String,
    pub filter_clip: Option<Vec<crate::model::VideoFilter>>,
    /// Im Transformieren-Dialog das Seitenverhältnis halten.
    pub keep_aspect: bool,
    pub prompt: Option<collections::Prompt>,
    pub show_log: bool,
    pub props: Option<props_window::PropsWin>,
    pub wizard: Option<wizard::Wizard>,
    pub transform_clip: Option<menus::Transform>,
    /// Kamera-Formate, die gerade abgefragt wurden (Index → Liste).
    pub cam_formats: std::sync::Arc<parking_lot::Mutex<std::collections::HashMap<u32, Vec<(u32, u32, u32)>>>>,
    pub filter_sel: Option<u64>,
    pub filter_clipboard: Vec<crate::model::VideoFilter>,
    pub selected_group: Option<u64>,
    /// In diesem Bild gewünschte Breite von Vorschau und Studio-Vorschau (echte Pixel).
    pub want_preview_w: u32,
    pub want_studio_w: u32,
    pub preview_hovered: bool,
    pub preview_hovered_prev: bool,
    pub hotkeys: Vec<crate::hotkeys::Binding>,
    pub selected_transition_edit: Option<u64>,
    pub on_air_fullscreen_toggle: bool,
    pub show_ram: bool,
    pub mixer_layout: crate::model::MixerLayout,
    /// Quelle unter dem Mauszeiger beim letzten Rechtsklick in die Vorschau.
    pub ctx_item: Option<u64>,
    /// Tastenkürzel, die in einem Nebenfenster (ON AIR) gedrückt wurden.
    pub pending_actions: Vec<crate::hotkeys::Action>,
    pub hide_info: bool,
    pub alerts_open: bool,
    pub role_dialog: bool,
    pub role_pick: Option<crate::model::Role>,
    pub profile_pick: Option<String>,
    pub profile_name: String,
    pub network_help: bool,
    pub backup_dialog: bool,
    pub rx_host: String,
    pub rx_catalog: Option<Vec<crate::feeds::FeedInfo>>,
    pub rate_probe: Option<(Instant, u64)>,
    pub net_rate: f64,
    pub net: Arc<crate::net::Net>,
    pub share: Option<dialogs::ShareDialog>,
    pub collab_name: String,
    pub collab_code: String,
    pub collab_addr: String,
    pub collab_port: u16,
}

impl UiState {
    /// Anzeige des Tastenkürzels einer Aktion (für Menüs).
    pub fn key_label(&self, a: crate::hotkeys::Action) -> String {
        let c = crate::hotkeys::combo_for(&self.hotkeys, a);
        if c.key.is_empty() {
            String::new()
        } else {
            c.label()
        }
    }

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        self.toast = Some(Toast { text: text.into(), error, at: Instant::now() });
    }
}

pub struct App {
    shared: Arc<Shared>,
    /// Ladebildschirm, solange die Werkzeuge vorgeladen werden.
    splash: Option<splash::Splash>,
    dock: DockState<Tab>,
    st: UiState,
    saved_rev: u64,
    last_save: Instant,
    layout_dirty_at: Option<Instant>,
    undo: Vec<String>,
    redo: Vec<String>,
    hist_snapshot: String,
    hist_seen_rev: u64,
    hist_changed: Option<Instant>,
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
        // Nur für Screenshots: Einstellungen mit bestimmter Seite öffnen.
        let open_settings = std::env::var("MLGRT_SETTINGS").ok().and_then(|v| v.parse::<usize>().ok());
        if std::env::var("KLARSICHT_DEMO").is_ok() {
            // Für Vorführungen: zweite Szene in die Vorschau legen.
            *shared.studio_scene.lock() = shared.project.read().scenes.get(1).map(|s| s.id);
        }
        let rev = shared.rev();
        let initial_hotkeys = shared.project.read().settings.hotkeys.clone();
        let ask_role = {
            let p = shared.project.read();
            (p.settings.ask_role || p.settings.role.is_none()) && std::env::var("KLARSICHT_DEMO").is_err()
        };
        let hide_tutorial = shared.project.read().settings.hide_tutorial
            || (std::env::var("KLARSICHT_DEMO").is_ok() && std::env::var("KLARSICHT_TUTORIAL").is_err());
        let mut me = Self {
            st: UiState {
                tex: Textures::new(&cc.egui_ctx),
                preview_tex: None,
                preview_seq: 0,
                selected_item: None,
                selected_track,
                drag: None,
                add_dialog: None,
                settings: None,
                toast: None,
                translucent,
                focus_tab: std::env::var("KLARSICHT_FOCUS").ok().and_then(|f| Tab::ALL.into_iter().find(|t| format!("{t:?}") == f)),
                demo: std::env::var("KLARSICHT_DEMO").is_ok(),
                net,
                share: None,
                collab_name: std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "Mein PC".into()),
                collab_code: format!("{:04}", (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) / 7) % 10_000),
                collab_addr: String::new(),
                collab_port: crate::net::DEFAULT_PORT,
                tex_cache: Default::default(),
                on_air_visible: false,
                on_air_window: false,
                direct_mode: false,
                zoom: 1.0,
                pan: Vec2::ZERO,
                tutorial: if hide_tutorial { None } else { Some(0) },
                tutorial_never: hide_tutorial,
                show_keys: false,
                clipboard: None,
                settings_ui: Default::default(),
                confirm: None,
                auto_recording: false,
                projectors: vec![],
                rename: None,
                filters_for: None,
                transform_for: None,
                media_url_buf: String::new(),
                filter_clip: None,
                keep_aspect: true,
                prompt: None,
                show_log: false,
                props: None,
                wizard: None,
                transform_clip: None,
                cam_formats: Default::default(),
                filter_sel: None,
                filter_clipboard: vec![],
                selected_group: None,
                want_preview_w: 0,
                want_studio_w: 0,
                preview_hovered: false,
                preview_hovered_prev: false,
                hotkeys: initial_hotkeys,
                selected_transition_edit: None,
                on_air_fullscreen_toggle: false,
                show_ram: true,
                mixer_layout: Default::default(),
                ctx_item: None,
                pending_actions: vec![],
                hide_info: false,
                alerts_open: false,
                role_dialog: ask_role,
                role_pick: None,
                profile_pick: None,
                profile_name: String::new(),
                network_help: false,
                backup_dialog: false,
                rx_host: String::new(),
                rx_catalog: None,
                rate_probe: None,
                net_rate: 0.0,
            },
            undo: vec![],
            redo: vec![],
            hist_snapshot: String::new(),
            hist_seen_rev: 0,
            hist_changed: None,
            splash: if std::env::var("KLARSICHT_DEMO").is_ok() { None } else { Some(splash::Splash::start(shared.project.read().settings.clone())) },
            shared,
            dock,
            saved_rev: rev,
            last_save: Instant::now(),
            layout_dirty_at: None,
        };
        if let Some(page) = open_settings {
            me.st.settings = Some(me.shared.project.read().settings.clone());
            me.st.settings_ui.page = settings::page_by_index(page);
            me.st.tutorial = None;
            me.st.role_dialog = false;
        }
        if let Ok(what) = std::env::var("MLGRT_SHOWCASE") {
            me.showcase(&what);
        }
        me
    }

    /// Nur für Screenshots und Tests: Beispielquellen anlegen und einen Dialog öffnen.
    fn showcase(&mut self, what: &str) {
        use crate::model::*;
        let dir = std::env::temp_dir().join("mlgrt-showcase");
        let _ = std::fs::create_dir_all(&dir);
        let mut imgs = vec![];
        for (i, c) in [[200u8, 60, 80], [40, 120, 220], [60, 180, 110]].iter().enumerate() {
            let p = dir.join(format!("bild{i}.png"));
            let _ = image::RgbaImage::from_fn(640, 360, |x, y| image::Rgba([c[0].saturating_add((x / 8) as u8), c[1], c[2].saturating_add((y / 6) as u8), 255])).save(&p);
            imgs.push(p.to_string_lossy().to_string());
        }
        let mut p = self.shared.project.write();
        let sid = p.new_id();
        let mut sc = Scene::new(sid, "Showcase".into());
        let mut add = |p: &mut Project, sc: &mut Scene, name: &str, kind: SourceKind, r: [f32; 4]| {
            let mut it = p.new_item(name.into(), kind);
            (it.x, it.y, it.w, it.h) = (r[0], r[1], r[2], r[3]);
            it.fit_pending = false;
            let id = it.id;
            sc.items.push(it);
            id
        };
        add(&mut p, &mut sc, "Hintergrund", SourceKind::Color { color: [18, 20, 30, 255] }, [0.0, 0.0, 1920.0, 1080.0]);
        add(&mut p, &mut sc, "Diashow", SourceKind::Slideshow(SlideCfg { files: imgs.clone(), interval_ms: 2000, ..Default::default() }), [80.0, 120.0, 960.0, 540.0]);
        let media = add(&mut p, &mut sc, "Trailer", SourceKind::Media(MediaCfg { files: vec![dir.join("clip.mp4").to_string_lossy().to_string()], looping: true, ..Default::default() }), [1100.0, 120.0, 720.0, 405.0]);
        add(
            &mut p,
            &mut sc,
            "Titel",
            SourceKind::Text {
                text: "Schülerzeitung LIVE".into(),
                size: 96.0,
                color: [255, 220, 120, 255],
                shadow: true,
                ext: TextExt { outline: true, outline_size: 4.0, gradient: true, color2: [255, 120, 60, 255], ..Default::default() },
            },
            [80.0, 720.0, 900.0, 140.0],
        );
        add(
            &mut p,
            &mut sc,
            "Countdown",
            SourceKind::Clock(ClockCfg { mode: ClockMode::CountdownFor, duration_s: 300, prefix: "Start in ".into(), ext: TextExt { bg: [0, 0, 0, 150], ..Default::default() }, ..Default::default() }),
            [1100.0, 760.0, 600.0, 120.0],
        );
        let first = p.scenes.first().map(|x| x.id).unwrap_or(0);
        add(&mut p, &mut sc, "Hauptszene (verschachtelt)", SourceKind::SceneRef { scene: first }, [1500.0, 560.0, 320.0, 180.0]);
        let mut rotated = 0;
        if let Some(it) = sc.items.iter_mut().find(|i| i.name == "Diashow") {
            it.angle = -4.0;
            rotated = it.id;
        }
        p.scenes.push(sc);
        p.active = p.scenes.len() - 1;
        drop(p);
        // Kleines Video für die Medienquelle erzeugen (falls ffmpeg da ist).
        let clip = dir.join("clip.mp4");
        if !clip.exists() {
            let _ = std::process::Command::new("ffmpeg")
                .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30", "-f", "lavfi", "-i", "sine=frequency=330", "-t", "6", "-pix_fmt", "yuv420p", "-shortest"])
                .arg(&clip)
                .status();
        }
        self.shared.touch();
        self.st.tutorial = None;
        self.st.role_dialog = false;
        match what {
            "add" => self.st.add_dialog = Some(dialogs::AddDialog::new(dialogs::AddKind::Media)),
            "props" => props_window::open(&self.shared.clone(), &mut self.st, media, false),
            "addwin" => self.st.add_dialog = Some(dialogs::AddDialog::recent()),
            "clock" => {
                let id = self.shared.project.read().active_scene().and_then(|sc| sc.items.iter().find(|i| i.name == "Countdown").map(|i| i.id));
                if let Some(id) = id {
                    props_window::open(&self.shared.clone(), &mut self.st, id, false);
                }
            }
            "timer" => {
                // Countdown 3 s in der Live-Szene, danach automatisch auf die Hauptszene.
                let mut p = self.shared.project.write();
                let target = p.scenes.first().map(|x| x.id).unwrap_or(0);
                let mut it = p.new_item("Timer".into(), SourceKind::Clock(ClockCfg { mode: ClockMode::CountdownFor, duration_s: 15, action: ClockAction::SwitchScene(target), ..Default::default() }));
                (it.x, it.y, it.w, it.h) = (100.0, 100.0, 600.0, 120.0);
                it.fit_pending = false;
                let a = p.active;
                p.scenes[a].items.push(it);
                drop(p);
                self.shared.touch();
            }
            "capture" => {
                // Echte Aufnahmequellen dieses Systems in einer eigenen Szene.
                let html = dir.join("overlay.html");
                let _ = std::fs::write(&html, "<html><body style='margin:0;background:#2b0a3d;color:#fff;font:48px sans-serif;display:flex;align-items:center;justify-content:center;height:100vh'>Browserquelle OK</body></html>");
                let mut p = self.shared.project.write();
                let sid = p.new_id();
                let mut sc = Scene::new(sid, "Aufnahme-Test".into());
                let mut a = |p: &mut Project, sc: &mut Scene, name: &str, kind: SourceKind, r: [f32; 4]| {
                    let mut it = p.new_item(name.into(), kind);
                    (it.x, it.y, it.w, it.h) = (r[0], r[1], r[2], r[3]);
                    it.fit_pending = false;
                    sc.items.push(it);
                };
                a(&mut p, &mut sc, "Bildschirm 1", SourceKind::Monitor { index: 1, cursor: true }, [0.0, 0.0, 960.0, 540.0]);
                a(&mut p, &mut sc, "Browser", SourceKind::Browser(BrowserCfg { url: html.to_string_lossy().to_string(), width: 640, height: 360, ..Default::default() }), [980.0, 80.0, 900.0, 506.0]);
                p.scenes.push(sc);
                p.active = p.scenes.len() - 1;
                drop(p);
                self.shared.touch();
            }
            "transform" => self.st.transform_for = Some(rotated),
            "multiview" => self.st.projectors.push(Projector::Multiview),
            "wizard" => self.st.wizard = Some(wizard::Wizard::new()),
            "filters" => self.st.filters_for = Some(rotated),
            _ => {}
        }
    }

    fn save(&mut self, force: bool) {
        let rev = self.shared.rev();
        if rev != self.saved_rev && (force || self.last_save.elapsed() > Duration::from_secs(2)) {
            // Mixer-Spuren von Szenenquellen (Medien, Audio) nachziehen bzw. entfernen.
            if self.shared.project.write().sync_source_tracks() {
                self.shared.touch();
            }
            crate::storage::save_project(&self.shared.project.read());
            // Szenensammlung mitsichern (OBS: jede Sammlung eine eigene Datei).
            {
                let p = self.shared.project.read();
                crate::storage::save_collection(&p.settings.collection, &crate::storage::Collection::of(&p));
            }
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
        if bg.drag_started() && !cfg!(target_os = "ios") {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if bg.double_clicked() && !cfg!(target_os = "ios") {
            let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }

        let p = ui.painter();
        // Logo: schlichter Ring.
        let lc = Pos2::new(rect.left() + 26.0, rect.center().y);
        p.circle_stroke(lc, 8.0, egui::Stroke::new(2.0, glass::text()));
        p.circle_filled(lc, 3.0, glass::text());
        p.text(Pos2::new(rect.left() + 44.0, rect.center().y), Align2::LEFT_CENTER, "mlgrt-Broadcast", FontId::proportional(15.5), glass::text());

        let (rec, live) = {
            let o = self.shared.outputs.lock();
            (o.rec.is_some(), o.stream.is_some())
        };
        let scene = self.shared.project.read().active_scene().map(|s| s.name.clone()).unwrap_or_default();

        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(8.0, 6.0))), |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(170.0);
                ui.menu_button(egui::RichText::new("Datei").color(glass::dim()), |ui| {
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
                    collections::collection_menu(ui, &self.shared, &mut self.st);
                    if ui.button("Aufnahmen remuxen (MKV → MP4) …").clicked() {
                        collections::remux_dialog(&self.shared, &mut self.st);
                        ui.close();
                    }
                    if ui.button("Aufnahmeordner öffnen").clicked() {
                        let d = self.shared.project.read().settings.record_dir.clone();
                        settings::open_folder(std::path::Path::new(&d));
                        ui.close();
                    }
                    if ui.button("Protokoll anzeigen").clicked() {
                        self.st.show_log = true;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Einstellungen …").clicked() {
                        self.st.settings = Some(self.shared.project.read().settings.clone());
                        ui.close();
                    }
                    if ui.button("Zusammenarbeit …").clicked() {
                        self.st.focus_tab = Some(Tab::Collab);
                        ui.close();
                    }
                });
                let menu = ui.menu_button(egui::RichText::new("Ansicht").color(glass::dim()), |ui| {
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
                    if ui.add(egui::Button::new("Multiview").shortcut_text(self.st.key_label(crate::hotkeys::Action::Multiview))).clicked() {
                        self.st.projectors.push(Projector::Multiview);
                        ui.close();
                    }
                    ui.menu_button("Projektor öffnen", |ui| {
                        if ui.button("Programm").clicked() {
                            self.st.projectors.push(Projector::Program);
                            ui.close();
                        }
                        if ui.button("Vorschau (Studio-Modus)").clicked() {
                            self.st.projectors.push(Projector::Preview);
                            ui.close();
                        }
                        if ui.button("Multiview").clicked() {
                            self.st.projectors.push(Projector::Multiview);
                            ui.close();
                        }
                    });
                    ui.separator();
                    if ui.button("Layout zurücksetzen").clicked() {
                        self.dock = default_layout();
                        self.layout_dirty_at = Some(Instant::now());
                        ui.close();
                    }
                    ui.label(egui::RichText::new("Tipp: Reiter an den Rand ziehen,\num ein Panel links, rechts, oben\noder unten anzudocken.").size(11.0).color(glass::dim()));
                });
                let _ = menu;
                ui.menu_button(egui::RichText::new("Hilfe").color(glass::dim()), |ui| {
                    if ui.button("Einführung").clicked() {
                        self.st.tutorial = Some(0);
                        ui.close();
                    }
                    if ui.button("Automatische Konfiguration …").clicked() {
                        self.st.wizard = Some(wizard::Wizard::new());
                        ui.close();
                    }
                    if ui.button("Protokoll anzeigen").clicked() {
                        self.st.show_log = true;
                        ui.close();
                    }
                    if ui.button("Tastenkürzel (F1)").clicked() {
                        self.st.show_keys = true;
                        ui.close();
                    }
                });
                if ui.button(egui::RichText::new("ON AIR").color(glass::dim())).on_hover_text("Regie-Ansicht in eigenem Fenster (Strg+O)").clicked() {
                    self.st.on_air_window = !self.st.on_air_window;
                }
                let light = glass::is_light();
                if ui.button(egui::RichText::new(if light { "Dunkel" } else { "Hell" }).color(glass::dim())).on_hover_text("Design umschalten").clicked() {
                    self.shared.project.write().settings.light = !light;
                    self.shared.touch();
                }

                // Mitte: aktive Szene und Status.
                // Nur im freien Platz zwischen Menü und Fensterknöpfen, damit nichts übereinanderliegt.
                let left_end = ui.min_rect().right() + 12.0;
                let right_start = rect.right() - if self.st.show_ram { 250.0 } else { 150.0 };
                let room = right_start - left_end;
                let pill_w = 260.0f32.min(room);
                let mid = rect.center().x.clamp(left_end + pill_w / 2.0, (right_start - pill_w / 2.0).max(left_end + pill_w / 2.0));
                let painter = ui.painter();
                let pill = Rect::from_center_size(Pos2::new(mid, rect.center().y), Vec2::new(pill_w.max(0.0), 26.0));
                if pill_w >= 110.0 {
                painter.rect_filled(pill, CornerRadius::same(13), glass::fg(12));
                glass::rim(painter, pill, 13);
                let mut x = pill.left() + 14.0;
                let t = ctx.input(|i| i.time);
                let blink = if glass::reduce_motion() { 1.0 } else { ((t * 2.0).sin() * 0.5 + 0.5) as f32 };
                if rec {
                    painter.circle_filled(Pos2::new(x + 4.0, pill.center().y), 4.5, glass::with_alpha(glass::REC, (140.0 + 115.0 * blink) as u8));
                    painter.text(Pos2::new(x + 13.0, pill.center().y), Align2::LEFT_CENTER, "REC", FontId::proportional(11.5), glass::REC);
                    x += 46.0;
                }
                if live {
                    painter.circle_filled(Pos2::new(x + 4.0, pill.center().y), 4.5, glass::LIVE);
                    painter.text(Pos2::new(x + 13.0, pill.center().y), Align2::LEFT_CENTER, "LIVE", FontId::proportional(11.5), glass::LIVE);
                }
                let badges = if rec && live { 92.0 } else if rec || live { 46.0 } else { 0.0 };
                let name_w = (pill_w - badges - 28.0).max(20.0);
                let g = panels::truncated(painter, &scene, FontId::proportional(13.0), glass::text(), name_w);
                let cx = pill.left() + 14.0 + badges + (pill_w - 28.0 - badges) / 2.0;
                painter.galley(Pos2::new(cx - g.size().x / 2.0, pill.center().y - g.size().y / 2.0), g, glass::text());
                }
                if rec || live {
                    ctx.request_repaint_after(Duration::from_millis(50));
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Auf dem iPad gibt es keine Fensterknöpfe (Apps laufen im Vollbild).
                    if !cfg!(target_os = "ios") {
                        window_button(ui, icons::Icon::Close, glass::REC, || ctx.send_viewport_cmd(egui::ViewportCommand::Close));
                        let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                        window_button(ui, if max { icons::Icon::Restore } else { icons::Icon::Maximize }, glass::accent(), || ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max)));
                        window_button(ui, icons::Icon::Minimize, glass::accent(), || ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)));
                    }
                    ui.add_space(10.0);
                    let mb = memory_stats::memory_stats().map(|m| m.physical_mem as f64 / 1_048_576.0).unwrap_or(0.0);
                    let txt = format!("RAM {mb:.0} MB");
                    if !self.st.show_ram {
                        return;
                    }
                    let galley = ui.painter().layout_no_wrap(txt, FontId::proportional(12.0), glass::OK);
                    let (r, resp) = ui.allocate_exact_size(galley.size() + Vec2::new(20.0, 10.0), Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::same(11), glass::with_alpha(glass::OK, 22));
                    glass::rim(ui.painter(), r, 11);
                    ui.painter().galley(r.center() - galley.size() / 2.0, galley, glass::OK);
                    resp.on_hover_text("Arbeitsspeicher, den mlgrt-Broadcast gerade belegt");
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
                    ui.label(egui::RichText::new(format!("Gastgeber · {} verbunden", nv.peers.len())).size(11.5).color(glass::accent()));
                }
                crate::net::Mode::Connected => {
                    ui.label(egui::RichText::new(format!("Verbunden mit {}", nv.host_name)).size(11.5).color(glass::accent()));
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
        use crate::hotkeys::Action as A;
        // Während ein Dialog offen ist, keine Kürzel (die Dialoge behandeln Esc und Enter selbst).
        if self.st.settings.is_some() || self.st.rename.is_some() || self.st.confirm.is_some() || self.st.tutorial.is_some() || self.st.role_dialog || self.st.backup_dialog {
            return;
        }
        let typing = ctx.egui_wants_keyboard_input();
        let bindings = self.st.hotkeys.clone();
        // Push-to-talk/-mute: solange gehalten.
        {
            use std::sync::atomic::Ordering::Relaxed;
            let held = |a: A| ctx.input(|i| crate::hotkeys::combo_for(&bindings, a).held(i));
            self.shared.ptt_down.store(!typing && held(A::PushToTalk), Relaxed);
            self.shared.ptm_down.store(!typing && held(A::PushToMute), Relaxed);
        }
        let fired: Vec<A> = ctx.input(|i| bindings.iter().filter(|b| b.combo.pressed(i)).map(|b| b.action).collect());
        for a in fired {
            if typing && !a.global() {
                continue;
            }
            self.do_action(ctx, a);
        }
        // Pfeiltasten verschieben die ausgewählte Quelle (fest, wie in OBS).
        if !typing && self.st.preview_hovered_prev {
            if let Some(id) = self.st.selected_item {
                let (mut dx, mut dy) = (0.0, 0.0);
                let step = if ctx.input(|i| i.modifiers.shift) { 10.0 } else { 1.0 };
                ctx.input(|i| {
                    if i.key_pressed(egui::Key::ArrowLeft) {
                        dx -= step;
                    }
                    if i.key_pressed(egui::Key::ArrowRight) {
                        dx += step;
                    }
                    if i.key_pressed(egui::Key::ArrowUp) {
                        dy -= step;
                    }
                    if i.key_pressed(egui::Key::ArrowDown) {
                        dy += step;
                    }
                });
                if dx != 0.0 || dy != 0.0 {
                    if let Some(it) = self.shared.project.write().find_item_mut(id) {
                        it.x += dx;
                        it.y += dy;
                    }
                    self.shared.touch();
                }
            }
        }
    }

    fn do_action(&mut self, ctx: &egui::Context, a: crate::hotkeys::Action) {
        use crate::hotkeys::Action as A;
        let s = self.shared.clone();
        let sel = self.st.selected_item;
        match a {
            A::ToggleRecord => actions::toggle_recording(&s, &mut self.st),
            A::ToggleStream => actions::toggle_stream(&s, &mut self.st),
            A::Transition => {
                // Leertaste über der Vorschau dient zum Verschieben des Ausschnitts.
                if !self.st.preview_hovered_prev && s.studio_scene.lock().is_some() {
                    on_air::take(&s);
                }
            }
            A::LiveScene(n) => on_air::cut_to(&s, n as usize),
            A::PreviewScene(n) => {
                if self.st.on_air_window || self.dock.find_tab(&Tab::OnAir).is_some() {
                    if self.st.direct_mode {
                        on_air::cut_to(&s, n as usize);
                    } else {
                        on_air::set_preview(&s, n as usize);
                    }
                }
            }
            A::MuteMic | A::MuteDesktop => {
                let want_mic = a == A::MuteMic;
                let mut p = s.project.write();
                if let Some(t) = p.tracks.iter_mut().find(|t| matches!(t.kind, crate::model::TrackKind::Input { .. }) == want_mic) {
                    t.muted = !t.muted;
                    let msg = format!("{} {}", t.name, if t.muted { "stumm" } else { "an" });
                    drop(p);
                    s.touch();
                    self.st.toast(msg, false);
                }
            }
            A::Screenshot => {
                s.screenshot.store(true, std::sync::atomic::Ordering::Relaxed);
                self.st.toast("Bildschirmfoto gespeichert (Aufnahmeordner)", false);
            }
            A::Undo => self.undo_step(true),
            A::Redo => self.undo_step(false),
            A::Copy => {
                if let Some(id) = sel {
                    self.st.clipboard = s.project.write().find_item_mut(id).map(|i| i.clone());
                }
            }
            A::Paste => menus::paste(&s, &mut self.st, false),
            A::Duplicate => {
                if let Some(id) = sel {
                    self.st.clipboard = s.project.write().find_item_mut(id).map(|i| i.clone());
                    menus::paste(&s, &mut self.st, true);
                }
            }
            A::Delete => {
                if let Some(id) = sel {
                    actions::delete_items(&s, &mut self.st, vec![id]);
                } else if let Some(g) = self.st.selected_group {
                    actions::run(&s, &mut self.st, actions::Pending::DeleteGroup(g));
                    self.st.selected_group = None;
                }
            }
            A::Rename => {
                if let Some(id) = sel {
                    let name = s.project.write().find_item_mut(id).map(|i| i.name.clone()).unwrap_or_default();
                    self.st.rename = Some(menus::Rename { target: menus::RenameTarget::Item(id), text: name });
                } else if let Some(sc) = s.project.read().active_scene() {
                    self.st.rename = Some(menus::Rename { target: menus::RenameTarget::Scene(sc.id), text: sc.name.clone() });
                }
            }
            A::FitScreen | A::Stretch | A::ResetTransform => {
                if let Some(id) = sel {
                    let mut p = s.project.write();
                    let (cw, ch) = (p.settings.width as f32, p.settings.height as f32);
                    if let Some(it) = p.find_item_mut(id) {
                        match a {
                            A::FitScreen => menus::fit(it, cw, ch),
                            A::Stretch => {
                                it.x = 0.0;
                                it.y = 0.0;
                                it.w = cw;
                                it.h = ch;
                            }
                            _ => {
                                it.crop = Default::default();
                                it.rotation = 0;
                                it.flip_h = false;
                                it.flip_v = false;
                                it.opacity = 1.0;
                                it.x = ((cw - it.w) / 2.0).round();
                                it.y = ((ch - it.h) / 2.0).round();
                            }
                        }
                    }
                    drop(p);
                    s.touch();
                }
            }
            A::Properties => {
                if let Some(id) = sel {
                    props_window::open(&s, &mut self.st, id, false);
                }
            }
            A::Filters => self.st.filters_for = sel,
            A::OnAir => self.st.on_air_window = !self.st.on_air_window,
            A::Fullscreen => {
                if self.st.on_air_window {
                    self.st.on_air_fullscreen_toggle = true;
                } else {
                    let fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
                }
            }
            A::ZoomReset => {
                self.st.zoom = 1.0;
                self.st.pan = Vec2::ZERO;
            }
            A::Help => self.st.show_keys = !self.st.show_keys,
            A::Settings => self.st.settings = Some(s.project.read().settings.clone()),
            // Werden gehalten statt gedrückt (siehe handle_keys).
            A::PushToTalk | A::PushToMute => {}
            A::MediaPlayPause => media_cmd(&s, sel, crate::sources::media::Cmd::Toggle),
            A::MediaRestart => media_cmd(&s, sel, crate::sources::media::Cmd::Restart),
            A::MediaStop => media_cmd(&s, sel, crate::sources::media::Cmd::Stop),
            A::MediaNext => media_cmd(&s, sel, crate::sources::media::Cmd::Next),
            A::MediaPrev => media_cmd(&s, sel, crate::sources::media::Cmd::Prev),
            A::ReplaySave => actions::save_replay(&s, &mut self.st),
            A::PauseRecord => actions::toggle_pause(&s, &mut self.st),
            A::EditTransform => self.st.transform_for = sel,
            A::ToggleItem(id) => {
                let mut p = s.project.write();
                if let Some(it) = p.find_item_mut(id) {
                    it.visible = !it.visible;
                }
                drop(p);
                s.touch();
            }
            A::Multiview => self.st.projectors.push(Projector::Multiview),
            A::CenterScreen => {
                if let Some(id) = sel {
                    let mut p = s.project.write();
                    let (cw, ch) = (p.settings.width as f32, p.settings.height as f32);
                    if let Some(it) = p.find_item_mut(id) {
                        it.x = ((cw - it.w) / 2.0).round();
                        it.y = ((ch - it.h) / 2.0).round();
                    }
                    drop(p);
                    s.touch();
                }
            }
        }
    }

    /// Verlauf für Rückgängig/Wiederholen (nur Szenen und Quellen).
    fn track_history(&mut self) {
        let rev = self.shared.rev();
        if rev != self.hist_seen_rev {
            self.hist_seen_rev = rev;
            self.hist_changed = Some(Instant::now());
        }
        if self.st.drag.is_some() {
            return;
        }
        if self.hist_changed.is_some_and(|t| t.elapsed() > Duration::from_millis(350)) || self.hist_snapshot.is_empty() {
            self.hist_changed = None;
            let now = serde_json::to_string(&self.shared.project.read().scenes).unwrap_or_default();
            if now != self.hist_snapshot {
                if !self.hist_snapshot.is_empty() {
                    self.undo.push(std::mem::take(&mut self.hist_snapshot));
                    if self.undo.len() > 80 {
                        self.undo.remove(0);
                    }
                    self.redo.clear();
                }
                self.hist_snapshot = now;
            }
        }
    }

    fn undo_step(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let Some(state) = from.pop() else {
            self.st.toast(if back { "Nichts rückgängig zu machen" } else { "Nichts zu wiederholen" }, false);
            return;
        };
        to.push(std::mem::replace(&mut self.hist_snapshot, state.clone()));
        if let Ok(scenes) = serde_json::from_str::<Vec<crate::model::Scene>>(&state) {
            let mut p = self.shared.project.write();
            p.scenes = scenes;
            p.active = p.active.min(p.scenes.len().saturating_sub(1));
            drop(p);
            self.shared.touch();
            self.hist_seen_rev = self.shared.rev();
            self.hist_changed = None;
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

fn window_button(ui: &mut egui::Ui, icon: icons::Icon, hover: Color32, on_click: impl FnOnce()) {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(36.0, 28.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, CornerRadius::same(8), glass::with_alpha(hover, 90));
    }
    let col = if resp.hovered() { Color32::WHITE } else { glass::dim() };
    icons::paint(p, Rect::from_center_size(r.center(), Vec2::splat(14.0)), icon, col);
    if resp.clicked() {
        on_click();
    }
}

fn log_font_choice(main: &[String], fallback: &[String]) {
    eprintln!("Schriften: Haupt {:?}, Ersatz {:?}", main.first(), fallback);
}

fn load_system_font(ctx: &egui::Context) {
    let main = [
        "C:\\Windows\\Fonts\\SegUIVar.ttf",
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    // Ersatzschriften für Zeichen, die der Hauptschrift fehlen (Pfeile, Symbole, Häkchen).
    let fallback = [
        "C:\\Windows\\Fonts\\seguisym.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    let mut main: Vec<String> = main.iter().map(|s| s.to_string()).collect();
    let mut fallback: Vec<String> = fallback.iter().map(|s| s.to_string()).collect();
    // iPadOS/macOS: Systemschriften liegen je nach Version in Unterordnern – nach Dateinamen suchen.
    if cfg!(any(target_os = "ios", target_os = "macos")) {
        let mut found: std::collections::HashMap<String, String> = Default::default();
        let mut stack = vec![(std::path::PathBuf::from("/System/Library/Fonts"), 0)];
        while let Some((d, depth)) = stack.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() && depth < 3 {
                    stack.push((p, depth + 1));
                } else if let Some(n) = p.file_name().map(|n| n.to_string_lossy().to_string()) {
                    found.entry(n).or_insert_with(|| p.to_string_lossy().to_string());
                }
            }
        }
        let take = |names: &[&str]| names.iter().filter_map(|n| found.get(*n).cloned()).collect::<Vec<_>>();
        main = take(&["SFUI.ttf", "SFNS.ttf", "SFUIText-Regular.ttf", "HelveticaNeue.ttc", "Helvetica.ttc"]);
        fallback = take(&["Apple Symbols.ttf", "AppleSymbols.ttf", "Menlo.ttc", "ArialHB.ttc", "Arial Unicode.ttf"]);
        log_font_choice(&main, &fallback);
    }
    let mut fonts = egui::FontDefinitions::default();
    if let Some(data) = main.iter().find_map(|p| std::fs::read(p).ok()) {
        fonts.font_data.insert("system".into(), Arc::new(egui::FontData::from_owned(data)));
        if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            f.insert(0, "system".into());
        }
    }
    for (i, p) in fallback.iter().enumerate() {
        if let Ok(data) = std::fs::read(p) {
            let name = format!("fallback{i}");
            fonts.font_data.insert(name.clone(), Arc::new(egui::FontData::from_owned(data)));
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                if let Some(f) = fonts.families.get_mut(&fam) {
                    f.push(name.clone());
                }
            }
        }
    }
    ctx.set_fonts(fonts);
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        crate::pick::raw_input(raw);
    }

    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] {
        if self.st.translucent {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            if glass::is_light() { [0.92, 0.92, 0.94, 1.0] } else { [0.015, 0.015, 0.02, 1.0] }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Ladebildschirm: kleines Fenster, danach auf die normale Größe wechseln.
        if let Some(sp) = &mut self.splash {
            sp.draw(ui);
            if sp.finished() {
                for line in sp.summary() {
                    self.shared.log(format!("Start: {line}"));
                }
                self.splash = None;
                if !cfg!(target_os = "ios") {
                    let monitor = ctx.input(|i| i.viewport().monitor_size).unwrap_or(Vec2::new(1920.0, 1080.0));
                    let size = Vec2::new(1440.0f32.min(monitor.x * 0.92), 900.0f32.min(monitor.y * 0.9));
                    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(Vec2::new(980.0, 620.0).min(size)));
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(((monitor - size) / 2.0).to_pos2()));
                }
            }
            return;
        }
        let (want_light, look, hotkeys_now) = {
            let p = self.shared.project.read();
            (p.settings.light, p.settings.look.clone(), p.settings.hotkeys.clone())
        };
        if want_light != glass::is_light() || look.high_contrast != glass::high_contrast() {
            glass::set_light(want_light);
            glass::set_high_contrast(look.high_contrast);
            glass::apply_theme(&ctx);
        }
        glass::set_reduce_motion(look.reduce_motion);
        if (ctx.zoom_factor() - look.ui_scale).abs() > 0.001 {
            ctx.set_zoom_factor(look.ui_scale);
        }
        self.st.hotkeys = hotkeys_now;
        self.st.show_ram = look.show_ram;
        self.st.mixer_layout = look.mixer;
        self.st.preview_hovered = false;
        let full = ctx.content_rect();
        glass::background(ui.painter(), full, self.st.translucent, ctx.input(|i| i.time));
        self.handle_keys(&ctx);
        self.shared.outputs.lock().reap();
        #[cfg(not(windows))]
        if let Some(ms) = ctx.input(|i| i.viewport().monitor_size) {
            let ppp = ctx.pixels_per_point();
            *crate::sources::linux::SCREEN_HINT.lock() = Some(((ms.x * ppp) as u32, (ms.y * ppp) as u32));
        }
        // Abgelaufene Countdowns/Wecker: eingestellte Aktion ausführen.
        for uid in crate::sources::clock::take_fired() {
            actions::clock_action(&self.shared, &mut self.st, uid);
        }

        egui::Panel::top("titlebar").exact_size(44.0).frame(egui::Frame::NONE).show(ui, |ui| self.title_bar(ui));
        if !self.shared.alerts.list.lock().is_empty() {
            egui::Panel::top("alerts").frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 8, right: 8, top: 0, bottom: 2 })).show(ui, |ui| {
                broadcast::alert_bar(ui, &self.shared, &mut self.st)
            });
        }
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
        settings::show(&ctx, &self.shared, &mut self.st);
        actions::confirm_dialog(&ctx, &self.shared, &mut self.st);
        broadcast::backup_dialog(&ctx, &self.shared, &mut self.st);
        broadcast::network_help(&ctx, &mut self.st);
        if self.st.role_dialog {
            broadcast::role_dialog(&ctx, &self.shared, &mut self.st);
        } else {
            help::tutorial(&ctx, &self.shared, &mut self.st);
        }
        help::shortcuts(&ctx, &mut self.st);

        // ON AIR in eigenem Fenster (z. B. auf einem zweiten Bildschirm).
        if self.st.on_air_window {
            let shared = self.shared.clone();
            let st = &mut self.st;
            ctx.show_viewport_immediate(
                egui::ViewportId::from_hash_of("klarsicht-onair"),
                egui::ViewportBuilder::default().with_title("mlgrt-Broadcast – ON AIR").with_inner_size([1280.0, 800.0]).with_min_inner_size([800.0, 500.0]),
                |ui, _class| {
                    let r = ui.max_rect();
                    glass::background(ui.painter(), r, false, 0.0);
                    egui::CentralPanel::no_frame().show(ui, |ui| {
                        egui::Frame::new().inner_margin(16.0).show(ui, |ui| on_air::show(ui, &shared, st));
                    });
                    // Tastenkürzel im ON-AIR-Fenster einsammeln, ausgeführt wird danach im Hauptfenster.
                    if !ui.ctx().egui_wants_keyboard_input() {
                        let bindings = st.hotkeys.clone();
                        let fired: Vec<crate::hotkeys::Action> = ui.input(|i| bindings.iter().filter(|b| b.combo.pressed(i)).map(|b| b.action).collect());
                        st.pending_actions.extend(fired);
                    }
                    if st.on_air_fullscreen_toggle {
                        st.on_air_fullscreen_toggle = false;
                        let fs = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
                    }
                    if ui.input(|i| i.viewport().close_requested()) || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        st.on_air_window = false;
                    }
                },
            );
        }
        for a in std::mem::take(&mut self.st.pending_actions) {
            self.do_action(&ctx, a);
        }
        projector::show_all(&ctx, &self.shared, &mut self.st);
        filters::show(&ctx, &self.shared, &mut self.st);
        props_window::show(&ctx, &self.shared, &mut self.st);
        transform::show(&ctx, &self.shared, &mut self.st);
        collections::show(&ctx, &self.shared, &mut self.st);
        wizard::show(&ctx, &self.shared, &mut self.st);
        menus::rename_dialog(&ctx, &self.shared, &mut self.st);
        // Vorschaugrößen an den Compositor melden (größte angezeigte Größe gewinnt).
        let pw = if self.st.want_preview_w == 0 { 1280 } else { self.st.want_preview_w };
        self.shared.preview_target.store(pw, std::sync::atomic::Ordering::Relaxed);
        self.shared.studio_target.store(if self.st.want_studio_w == 0 { 960 } else { self.st.want_studio_w }, std::sync::atomic::Ordering::Relaxed);
        self.st.want_preview_w = 0;
        self.st.want_studio_w = 0;
        self.st.preview_hovered_prev = self.st.preview_hovered;
        // Vorschauszene nur rendern, solange ON AIR zu sehen ist (spart Rechenzeit).
        if !self.st.on_air_visible {
            *self.shared.studio_scene.lock() = None;
        }
        self.st.on_air_visible = false;
        self.track_history();
        if !cfg!(target_os = "ios") {
            self.resize_edges(&ctx);
        }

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
        crate::pick::ui(&ctx);
        // iPad: Dateiwahl aus einem Menü heraus fertigstellen.
        if crate::pick::stale("paket") {
            dialogs::import_file(&self.shared, &mut self.st);
        }
        if crate::pick::stale("remux") {
            collections::remux_dialog(&self.shared, &mut self.st);
        }
        if crate::pick::stale("profil") {
            if let Some(pr) = broadcast::import_profile(&mut self.st, "profil") {
                broadcast::apply_profile(&self.shared, &mut self.st, &pr, true);
            }
        }
        if crate::pick::stale("profil_start") {
            if let Some(pr) = broadcast::import_profile(&mut self.st, "profil_start") {
                self.st.role_pick = Some(pr.role);
                self.st.toast(format!("Profil „{}“ importiert", pr.name), false);
            }
        }
        self.save(false);
        // Neue Vorschau-Bilder lösen von selbst ein Neuzeichnen aus; sonst gelegentlich für Pegel.
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    #[cfg(not(target_os = "ios"))]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown();
    }

    #[cfg(target_os = "ios")]
    fn on_exit(&mut self) {
        self.shutdown();
    }
}

impl App {
    fn shutdown(&mut self) {
        output::stop_recording(&mut self.shared.outputs.lock());
        output::stop_stream(&mut self.shared.outputs.lock());
        self.layout_dirty_at = Some(Instant::now());
        self.save(true);
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Medien-/Diashow-Befehl: an die ausgewählte Quelle, sonst an alle in der Live-Szene.
pub(crate) fn media_cmd(s: &Arc<Shared>, sel: Option<u64>, cmd: crate::sources::media::Cmd) {
    let p = s.project.read();
    let Some(sc) = p.active_scene() else { return };
    let controllable = |k: &crate::model::SourceKind| matches!(k, crate::model::SourceKind::Media(_) | crate::model::SourceKind::Slideshow(_) | crate::model::SourceKind::Clock(_));
    let selected: Vec<u64> = sel
        .and_then(|id| p.scenes.iter().flat_map(|s| s.items.iter()).find(|i| i.id == id))
        .filter(|i| controllable(&i.kind))
        .and_then(|i| i.kind.uid())
        .into_iter()
        .collect();
    let targets: Vec<u64> = if selected.is_empty() {
        sc.items.iter().filter(|i| sc.item_visible(i) && controllable(&i.kind)).filter_map(|i| i.kind.uid()).collect()
    } else {
        selected
    };
    for u in targets {
        crate::sources::media::send(u, cmd.clone());
    }
}
