//! Dialoge: Quelle hinzufügen und Einstellungen.

use super::glass;
use super::UiState;
use crate::model::SourceKind;
use crate::shared::Shared;
use crate::sources::{self, Choice};
use egui::RichText;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AddKind {
    AppAudio,
    AudioOut,
    AudioIn,
    Image,
    Slideshow,
    Browser,
    Color,
    Window,
    Media,
    Playlist,
    Monitor,
    Scene,
    Game,
    Text,
    Clock,
    Webcam,
    Network,
    Test,
}

/// Wie in OBS alphabetisch; eigene Zusätze am Ende.
pub const ADD_KINDS: &[(&str, AddKind)] = &[
    ("Anwendungs-Audio (z. B. Discord)", AddKind::AppAudio),
    ("Audioausgabeaufnahme", AddKind::AudioOut),
    ("Audioeingabeaufnahme", AddKind::AudioIn),
    ("Bild", AddKind::Image),
    ("Bilder-Diashow", AddKind::Slideshow),
    ("Bildschirmaufnahme", AddKind::Monitor),
    ("Browser", AddKind::Browser),
    ("Farbquelle", AddKind::Color),
    ("Fensteraufnahme", AddKind::Window),
    ("Medienquelle", AddKind::Media),
    ("Spielaufnahme", AddKind::Game),
    ("Szene", AddKind::Scene),
    ("Text", AddKind::Text),
    ("Uhr / Countdown", AddKind::Clock),
    ("Videoaufnahmegerät (Kamera, HDMI-Stick)", AddKind::Webcam),
    ("Wiedergabeliste (wie VLC-Quelle)", AddKind::Playlist),
    ("Superquelle (Netzwerk)", AddKind::Network),
    ("Testbild", AddKind::Test),
];

impl AddKind {
    pub fn default_name(&self) -> &'static str {
        match self {
            AddKind::AppAudio => "Anwendungs-Audio",
            AddKind::AudioOut => "Audioausgabe",
            AddKind::AudioIn => "Audioeingabe",
            AddKind::Image => "Bild",
            AddKind::Slideshow => "Diashow",
            AddKind::Browser => "Browser",
            AddKind::Color => "Farbquelle",
            AddKind::Window => "Fenster",
            AddKind::Media => "Medienquelle",
            AddKind::Playlist => "Wiedergabeliste",
            AddKind::Monitor => "Bildschirm",
            AddKind::Scene => "Szene",
            AddKind::Game => "Spiel",
            AddKind::Text => "Text",
            AddKind::Clock => "Countdown",
            AddKind::Webcam => "Kamera",
            AddKind::Network => "Superquelle",
            AddKind::Test => "Testbild",
        }
    }
    pub fn icon(&self) -> super::icons::Icon {
        use super::icons::Icon;
        match self {
            AddKind::AppAudio => Icon::Window,
            AddKind::AudioOut => Icon::Speaker,
            AddKind::AudioIn => Icon::Mic,
            AddKind::Image => Icon::Image,
            AddKind::Slideshow => Icon::Slides,
            AddKind::Browser => Icon::Globe,
            AddKind::Color => Icon::Color,
            AddKind::Window => Icon::Window,
            AddKind::Media | AddKind::Playlist => Icon::Film,
            AddKind::Monitor => Icon::Monitor,
            AddKind::Scene => Icon::Layers,
            AddKind::Game => Icon::Gamepad,
            AddKind::Text => Icon::Text,
            AddKind::Clock => Icon::Clock,
            AddKind::Webcam => Icon::Camera,
            AddKind::Network => Icon::Link,
            AddKind::Test => Icon::Pattern,
        }
    }
    /// Passt eine vorhandene Quelle zu diesem Typ (für „Vorhandene hinzufügen“)?
    fn matches(&self, k: &SourceKind) -> bool {
        matches!(
            (self, k),
            (AddKind::AppAudio, SourceKind::AppAudio { .. })
                | (AddKind::AudioOut, SourceKind::AudioOut { .. })
                | (AddKind::AudioIn, SourceKind::AudioIn { .. })
                | (AddKind::Image, SourceKind::Image { .. })
                | (AddKind::Slideshow, SourceKind::Slideshow(_))
                | (AddKind::Browser, SourceKind::Browser(_))
                | (AddKind::Color, SourceKind::Color { .. })
                | (AddKind::Window, SourceKind::Window { .. })
                | (AddKind::Media | AddKind::Playlist, SourceKind::Media(_))
                | (AddKind::Monitor, SourceKind::Monitor { .. })
                | (AddKind::Game, SourceKind::Game(_))
                | (AddKind::Text, SourceKind::Text { .. })
                | (AddKind::Clock, SourceKind::Clock(_))
                | (AddKind::Webcam, SourceKind::Webcam { .. })
                | (AddKind::Network, SourceKind::Network { .. })
                | (AddKind::Test, SourceKind::TestPattern)
        )
    }
}

impl AddKind {
    /// Gibt es diese Quelle auf diesem System? (iPadOS sperrt fremde Apps, deren Ton und Browser.)
    pub fn available(self) -> bool {
        !(cfg!(target_os = "ios") && matches!(self, AddKind::AppAudio | AddKind::AudioOut | AddKind::Browser | AddKind::Window | AddKind::Monitor | AddKind::Game))
    }
}

/// Einträge für das Menü „Quelle hinzufügen“.
pub fn add_menu(ui: &mut egui::Ui, st: &mut UiState) {
    ui.set_min_width(250.0);
    for (label, kind) in ADD_KINDS.iter().filter(|k| k.1.available()) {
        if glass::menu_item(ui, Some(kind.icon()), label).clicked() {
            st.add_dialog = Some(AddDialog::new(*kind));
            ui.close();
        }
    }
}

pub struct AddDialog {
    /// Gewählter Typ links; `None` = „Kürzlich erstellt“.
    kind: Option<AddKind>,
    choices: Vec<Choice>,
    pick: usize,
    name: String,
    text: String,
    color: [u8; 4],
    /// Angeklickte vorhandene Quelle (Kachel).
    existing_pick: Option<u64>,
    /// Namensfeld für eine neue Quelle ist offen.
    naming: bool,
    /// Namensfeld eben geöffnet (Text markieren, Fokus setzen).
    name_fresh: bool,
    visible: bool,
    scene_pick: u64,
    url: String,
    game_any: bool,
}

impl AddDialog {
    pub fn new(kind: AddKind) -> Self {
        let mut d = Self::empty();
        d.select(Some(kind));
        d
    }
    /// Fenster mit „Kürzlich erstellt“ öffnen.
    pub fn recent() -> Self {
        Self::empty()
    }
    fn empty() -> Self {
        Self {
            kind: None,
            choices: vec![],
            pick: 0,
            name: String::new(),
            text: "Neuer Text".into(),
            color: [40, 44, 80, 255],
            existing_pick: None,
            naming: false,
            name_fresh: false,
            visible: true,
            scene_pick: 0,
            url: String::new(),
            game_any: true,
        }
    }
    fn select(&mut self, kind: Option<AddKind>) {
        self.kind = kind;
        self.existing_pick = None;
        self.naming = false;
        self.pick = 0;
        self.choices = match kind {
            Some(AddKind::Monitor) => sources::list_monitors(),
            Some(AddKind::Window) | Some(AddKind::Game) => sources::list_windows(),
            Some(AddKind::Webcam) => sources::list_webcams(),
            Some(AddKind::AppAudio) => crate::audio::app_capture::list_programs()
                .into_iter()
                .map(|p| Choice { label: p.clone(), kind: SourceKind::AppAudio { uid: 0, exe: p } })
                .collect(),
            _ => vec![],
        };
        if matches!(kind, Some(AddKind::AudioIn | AddKind::AudioOut)) {
            self.pick = usize::MAX; // Standardgerät
        }
        self.name = kind.map(|k| k.default_name().to_string()).unwrap_or_default();
    }
}

pub fn glass_window(title: &str) -> egui::Window<'_> {
    egui::Window::new(RichText::new(title).strong())
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .frame(
            egui::Frame::window(&egui::Style::default())
                .fill(if glass::is_light() { egui::Color32::from_rgb(250, 250, 252) } else { egui::Color32::from_rgb(16, 16, 18) })
                .stroke(egui::Stroke::new(1.0, glass::fg(28)))
                .corner_radius(18)
                .inner_margin(18),
        )
}

pub fn show(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    add_dialog(ctx, s, st);
    share_dialog(ctx, s, st);
    offer_dialog(ctx, s, st);
}

fn add_dialog(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(mut d) = st.add_dialog.take() else { return };
    let d = &mut d;
    let mut close = false;
    let mut create: Option<(String, SourceKind)> = None;
    let mut add_existing: Option<crate::model::Item> = None;
    // Vorhandene Quellen (eine je Quelle), neueste zuerst.
    let existing: Vec<crate::model::Item> = {
        let p = s.project.read();
        let mut seen = std::collections::HashSet::new();
        let mut v: Vec<crate::model::Item> =
            p.scenes.iter().flat_map(|sc| sc.items.iter()).filter(|i| d.kind.is_none_or(|k| k.matches(&i.kind)) && seen.insert(i.kind.key())).cloned().collect();
        v.sort_by(|a, b| b.id.cmp(&a.id));
        v
    };
    if d.kind == Some(AddKind::Scene) && d.scene_pick == 0 {
        let p = s.project.read();
        let active = p.active_scene().map(|x| x.id);
        d.scene_pick = p.scenes.iter().find(|x| Some(x.id) != active).map(|x| x.id).unwrap_or(0);
    }
    let screen = ctx.content_rect();
    let size = egui::vec2((screen.width() - 80.0).clamp(560.0, 1040.0), (screen.height() - 120.0).clamp(380.0, 640.0));
    let mut open = true;
    glass_window("Quelle hinzufügen").open(&mut open).fixed_size(size).show(ctx, |ui| {
        ui.horizontal_top(|ui| {
            // --- Links: Typen
            egui::Frame::new().fill(glass::fg(6)).corner_radius(12).inner_margin(6.0).show(ui, |ui| {
                ui.set_width(250.0);
                ui.set_min_height(size.y - 20.0);
                egui::ScrollArea::vertical().id_salt("add-types").max_height(size.y - 24.0).show(ui, |ui| {
                    ui.vertical(|ui| {
                        if pick_row(ui, None, "Kürzlich erstellt", d.kind.is_none()).clicked() {
                            d.select(None);
                        }
                        for (label, kind) in ADD_KINDS.iter().filter(|k| k.1.available()) {
                            if pick_row(ui, Some(kind.icon()), label, d.kind == Some(*kind)).clicked() {
                                d.select(Some(*kind));
                            }
                        }
                    });
                });
            });
            ui.add_space(10.0);
            // --- Rechts: anlegen oder vorhandene wählen
            ui.vertical(|ui| {
                let w = ui.available_width();
                ui.set_width(w);
                let title = d.kind.map(|k| ADD_KINDS.iter().find(|x| x.1 == k).map(|x| x.0).unwrap_or("")).unwrap_or("Kürzlich erstellt");
                ui.label(RichText::new(title).strong().size(16.0));
                ui.label(RichText::new("Wählen Sie die Quelle(n), die Sie zur aktuellen Szene hinzufügen wollen.").size(11.0).color(glass::dim()));
                ui.add_space(6.0);
                if let Some(kind) = d.kind {
                    if !d.naming {
                        let r = dashed_button(ui, &format!("+  {title}-Quelle hinzufügen"), w);
                        if r.clicked() {
                            d.naming = true;
                            d.name_fresh = true;
                            // Fortlaufender Vorschlag wie „Text 2“.
                            let base = kind.default_name();
                            let count = s.project.read().scenes.iter().flat_map(|sc| sc.items.iter()).filter(|i| kind.matches(&i.kind)).count();
                            d.name = if count == 0 { base.to_string() } else { format!("{base} {}", count + 1) };
                        }
                    } else {
                        egui::Frame::new().fill(glass::fg(8)).corner_radius(12).inner_margin(10.0).show(ui, |ui| {
                            ui.set_width(w - 20.0);
                            ui.horizontal(|ui| {
                                ui.label("Name");
                                let out = egui::TextEdit::singleline(&mut d.name).desired_width(240.0).show(ui);
                                let r = out.response;
                                if d.name_fresh {
                                    // Wie in OBS: Vorschlag markiert, Tippen ersetzt ihn.
                                    d.name_fresh = false;
                                    r.request_focus();
                                    let mut state = out.state;
                                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(d.name.chars().count()))));
                                    state.store(ui.ctx(), r.id);
                                }
                                let enter = (r.has_focus() || r.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                if glass::button(ui, &st.tex, "Erstellen", Some(glass::accent()), true, 100.0).clicked() || enter {
                                    if let Some(k) = make_kind(d, s) {
                                        create = Some((if d.name.trim().is_empty() { kind.default_name().to_string() } else { d.name.trim().to_string() }, k));
                                    }
                                }
                                if ui.button("Abbrechen").clicked() {
                                    d.naming = false;
                                }
                            });
                            if kind == AddKind::Scene {
                                ui.label(RichText::new("Welche Szene einbetten? (später änderbar)").size(11.0).color(glass::dim()));
                                ui.horizontal_wrapped(|ui| {
                                    for (id, n) in s.project.read().scenes.iter().map(|x| (x.id, x.name.clone())).collect::<Vec<_>>() {
                                        if glass::chip(ui, &n, d.scene_pick == id).clicked() {
                                            d.scene_pick = id;
                                        }
                                    }
                                });
                            }
                            ui.label(RichText::new("Danach öffnen sich die Eigenschaften mit Vorschau und allen Einstellungen.").size(11.0).color(glass::dim()));
                        });
                    }
                    ui.add_space(8.0);
                }
                // Kacheln der vorhandenen Quellen.
                let grid_h = (size.y - 190.0).max(120.0);
                egui::Frame::new().fill(glass::fg(5)).corner_radius(12).inner_margin(8.0).show(ui, |ui| {
                    ui.set_width(w - 16.0);
                    ui.set_height(grid_h);
                    if existing.is_empty() {
                        ui.centered_and_justified(|ui| {
                            ui.label(RichText::new(if d.kind.is_some() { "Noch keine Quelle dieser Art vorhanden" } else { "Noch keine Quellen vorhanden" }).color(glass::dim()));
                        });
                        return;
                    }
                    egui::ScrollArea::vertical().id_salt("add-tiles").auto_shrink([false, false]).show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                            for it in &existing {
                                let sel = d.existing_pick == Some(it.id);
                                let r = tile(ui, s, st, it, sel);
                                if r.clicked() {
                                    d.existing_pick = Some(it.id);
                                }
                                if r.double_clicked() {
                                    add_existing = Some(it.clone());
                                }
                            }
                        });
                    });
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let can = d.existing_pick.is_some();
                    if glass::button(ui, &st.tex, "Vorhandene hinzufügen", if can { Some(glass::accent()) } else { None }, can, 190.0).clicked() && can {
                        add_existing = existing.iter().find(|i| Some(i.id) == d.existing_pick).cloned();
                    }
                    ui.checkbox(&mut d.visible, "Quelle sichtbar");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if glass::button(ui, &st.tex, "Schließen", None, false, 100.0).clicked() {
                            close = true;
                        }
                    });
                });
            });
        });
    });
    let visible = d.visible;
    if let Some(src) = add_existing {
        let mut p = s.project.write();
        let mut item = src.clone();
        item.id = p.new_id();
        item.group = None;
        item.visible = visible;
        let id = item.id;
        if let Some(sc) = p.active_scene_mut() {
            sc.items.push(item);
        }
        drop(p);
        s.touch();
        st.selected_item = Some(id);
        close = true;
    }
    if let Some((name, kind)) = create {
        let mut p = s.project.write();
        let mut item = p.new_item(name, kind);
        item.visible = visible;
        let id = item.id;
        if let Some(sc) = p.active_scene_mut() {
            sc.items.push(item);
        }
        drop(p);
        s.touch();
        st.selected_item = Some(id);
        super::props_window::open(s, st, id, true);
        close = true;
    }
    if !(close || !open) {
        st.add_dialog = Some(std::mem::replace(d, AddDialog::empty()));
    }
}

/// Eintrag links in „Quelle hinzufügen“.
fn pick_row(ui: &mut egui::Ui, icon: Option<super::icons::Icon>, label: &str, selected: bool) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 30.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        if selected {
            ui.painter().rect_filled(rect, egui::CornerRadius::same(9), glass::with_alpha(glass::accent(), 80));
            glass::rim(ui.painter(), rect, 9);
        }
        glass::liquid_hover(ui, rect, &resp, 9);
        glass::ripple(ui, rect, &resp, 9);
        let p = ui.painter();
        let mut x = rect.left() + 10.0;
        if let Some(i) = icon {
            super::icons::paint(p, egui::Rect::from_center_size(egui::pos2(x + 7.0, rect.center().y), egui::Vec2::splat(14.0)), i, if selected { egui::Color32::WHITE } else { glass::dim() });
            x += 24.0;
        }
        let g = super::panels::truncated(p, label, egui::FontId::proportional(13.0), glass::text(), rect.right() - x - 6.0);
        p.galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, glass::text());
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Gestrichelter Knopf „+ … hinzufügen“ wie in OBS.
fn dashed_button(ui: &mut egui::Ui, label: &str, w: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 54.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        glass::liquid_hover(ui, rect, &resp, 12);
        glass::ripple(ui, rect, &resp, 12);
        let p = ui.painter();
        let col = if resp.hovered() { glass::accent() } else { glass::fg(70) };
        let r = rect.shrink(1.0);
        let dash = |a: egui::Pos2, b: egui::Pos2| p.add(egui::Shape::dashed_line(&[a, b], egui::Stroke::new(1.2, col), 6.0, 4.0));
        dash(r.left_top(), r.right_top());
        dash(r.right_top(), r.right_bottom());
        dash(r.right_bottom(), r.left_bottom());
        dash(r.left_bottom(), r.left_top());
        p.text(rect.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(14.0), glass::text());
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Kachel einer vorhandenen Quelle mit kleinem Vorschaubild.
fn tile(ui: &mut egui::Ui, s: &Arc<Shared>, st: &mut UiState, it: &crate::model::Item, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(170.0, 124.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, egui::CornerRadius::same(12), if selected { glass::with_alpha(glass::accent(), 70) } else { glass::fg(10) });
        glass::rim(p, rect, 12);
        let img = egui::Rect::from_min_size(rect.min + egui::vec2(8.0, 8.0), egui::vec2(rect.width() - 16.0, 86.0));
        p.rect_filled(img, egui::CornerRadius::same(8), egui::Color32::from_gray(8));
        let frame = s.slots.lock().get(&it.id).and_then(|sl| sl.frame.lock().as_ref().map(|f| crate::shared::Preview { w: f.w, h: f.h, data: f.data.clone(), seq: f.seq }));
        let shown = frame.filter(|f| f.w > 4).and_then(|pv| {
            let key = u64::MAX - 50_000 - (it.id & 0xFFFF);
            super::on_air::texture(ui.ctx(), &mut st.tex_cache, key, &pv).map(|t| (t, pv.w as f32 / pv.h.max(1) as f32))
        });
        let p = ui.painter();
        match shown {
            Some((t, aspect)) => {
                let w = img.width().min(img.height() * aspect);
                let r = egui::Rect::from_center_size(img.center(), egui::vec2(w, w / aspect));
                p.image(t, r, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
            }
            None => super::icons::paint(p, egui::Rect::from_center_size(img.center(), egui::Vec2::splat(34.0)), super::icons::for_kind(&it.kind), glass::text()),
        }
        let g = super::panels::truncated(p, &it.name, egui::FontId::proportional(12.5), glass::text(), rect.width() - 16.0);
        p.galley(egui::pos2(rect.left() + 8.0, rect.bottom() - 24.0), g, glass::text());
        glass::liquid_hover(ui, rect, &resp, 12);
        glass::ripple(ui, rect, &resp, 12);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Baut aus den Eingaben im Dialog die neue Quelle (fragt bei Bedarf nach Dateien).
fn make_kind(d: &AddDialog, s: &Arc<Shared>) -> Option<SourceKind> {
    use crate::model::{BrowserCfg, ClockCfg, ClockMode, GameCfg, MediaCfg, SlideCfg};
    let video: Vec<&str> = crate::sources::media::MEDIA_EXT.to_vec();
    let Some(kind) = d.kind else { return None };
    match kind {
        AddKind::Monitor | AddKind::Window | AddKind::Webcam | AddKind::AppAudio => d.choices.get(d.pick).map(|c| c.kind.clone()).or(Some(match d.kind {
            Some(AddKind::Monitor) => SourceKind::Monitor { index: 1, cursor: true },
            Some(AddKind::Window) => SourceKind::Window { title: String::new(), process: String::new(), cursor: true, client_area: true },
            Some(AddKind::Webcam) => SourceKind::Webcam { index: 0, name: String::new(), res: None, fps: 0 },
            _ => SourceKind::AppAudio { uid: 0, exe: String::new() },
        })),
        AddKind::AudioIn | AddKind::AudioOut => {
            let dev = if d.pick == usize::MAX { None } else { d.choices.get(d.pick).and_then(|c| match &c.kind { SourceKind::AudioIn { device, .. } | SourceKind::AudioOut { device, .. } => device.clone(), _ => None }) };
            Some(if kind == AddKind::AudioIn { SourceKind::AudioIn { uid: 0, device: dev } } else { SourceKind::AudioOut { uid: 0, device: dev } })
        }
        AddKind::Game => {
            let window = if d.game_any {
                None
            } else {
                d.choices.get(d.pick).and_then(|c| match &c.kind { SourceKind::Window { title, process, .. } => Some((title.clone(), process.clone())), _ => None })
            };
            Some(SourceKind::Game(GameCfg { window, ..Default::default() }))
        }
        AddKind::Text => Some(SourceKind::Text { text: d.text.clone(), size: 72.0, color: [255, 255, 255, 255], shadow: true, ext: Default::default() }),
        AddKind::Color => Some(SourceKind::Color { color: d.color }),
        AddKind::Test => Some(SourceKind::TestPattern),
        // Dateien wählt man wie in OBS danach in den Eigenschaften.
        AddKind::Image => Some(SourceKind::Image { path: String::new() }),
        AddKind::Slideshow => Some(SourceKind::Slideshow(SlideCfg::default())),
        AddKind::Media => {
            let _ = &video;
            if crate::sources::media::is_url(d.url.trim()) {
                Some(SourceKind::Media(MediaCfg { files: vec![d.url.trim().to_string()], restart_on_active: false, hide_at_end: false, ..Default::default() }))
            } else {
                Some(SourceKind::Media(MediaCfg::default()))
            }
        }
        AddKind::Playlist => Some(SourceKind::Media(MediaCfg { looping: true, restart_on_active: false, ..Default::default() })),
        AddKind::Browser => {
            let url = if d.url.trim().is_empty() { BrowserCfg::default().url } else { d.url.trim().to_string() };
            let (w, h) = { let p = s.project.read(); (p.settings.width.min(1920), p.settings.height.min(1080)) };
            Some(SourceKind::Browser(BrowserCfg { url, width: w / 2, height: h / 2, ..Default::default() }))
        }
        AddKind::Scene => (d.scene_pick != 0).then_some(SourceKind::SceneRef { scene: d.scene_pick }),
        AddKind::Clock => Some(SourceKind::Clock(ClockCfg { mode: ClockMode::CountdownFor, ..Default::default() })),
        AddKind::Network => Some(SourceKind::Network { host: String::new(), feed: String::new(), code: String::new() }),
    }
}

// ---------------------------------------------------------------- Teilen, Export, Import

pub struct ShareDialog {
    scenes: Vec<(u64, String, bool)>,
    with_tracks: bool,
    pub to_peers: bool,
}

impl ShareDialog {
    pub fn new(s: &Arc<Shared>) -> Self {
        let p = s.project.read();
        Self { scenes: p.scenes.iter().map(|sc| (sc.id, sc.name.clone(), true)).collect(), with_tracks: false, to_peers: false }
    }
}

fn share_dialog(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(d) = st.share.as_mut() else { return };
    let connected = st.net.view.lock().mode != crate::net::Mode::Off;
    let mut close = false;
    let mut action: Option<bool> = None; // true = an Geräte, false = als Datei
    glass_window("Szenen teilen").show(ctx, |ui| {
        ui.set_width(420.0);
        ui.label(RichText::new("Wähle aus, was du weitergeben willst. Bilder werden mitgeschickt.").color(glass::dim()));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.small_button("Alle").clicked() {
                d.scenes.iter_mut().for_each(|x| x.2 = true);
            }
            if ui.small_button("Keine").clicked() {
                d.scenes.iter_mut().for_each(|x| x.2 = false);
            }
        });
        egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
            for (_, name, on) in d.scenes.iter_mut() {
                ui.checkbox(on, name.as_str());
            }
        });
        ui.add_space(4.0);
        ui.checkbox(&mut d.with_tracks, "Audiospuren mit Effekten und Voice-Changer mitgeben");
        ui.add_space(10.0);
        let any = d.scenes.iter().any(|x| x.2);
        ui.horizontal(|ui| {
            if connected {
                if glass::button(ui, &st.tex, "An verbundene Geräte senden", Some(glass::accent()), any, 0.0).clicked() && any {
                    action = Some(true);
                }
            }
            if glass::button(ui, &st.tex, "Als Datei speichern …", if connected { None } else { Some(glass::accent()) }, !connected && any, 0.0).clicked() && any {
                action = Some(false);
            }
            if glass::button(ui, &st.tex, "Abbrechen", None, false, 0.0).clicked() {
                close = true;
            }
        });
        if !connected {
            ui.label(RichText::new("Die Datei kann die andere Person über Datei → Paket importieren öffnen. Direkt senden geht, wenn ihr unter „Zusammenarbeit“ verbunden seid.").size(10.5).color(glass::dim()));
        }
    });
    if let Some(to_peers) = action {
        let ids: Vec<u64> = d.scenes.iter().filter(|x| x.2).map(|x| x.0).collect();
        let pkg = crate::exchange::make_package(&s.project.read(), &ids, d.with_tracks, &st.collab_name);
        let summary = pkg.summary();
        if to_peers {
            st.net.send(crate::net::Cmd::SendPackage(pkg));
            st.toast(format!("Gesendet: {summary}"), false);
            close = true;
        } else if let Some(path) = crate::pick::FileDialog::new()
            .set_file_name(format!("Szenen.{}", crate::exchange::PACKAGE_EXT))
            .add_filter("mlgrt-Paket", &[crate::exchange::PACKAGE_EXT])
            .save_file()
        {
            match std::fs::write(&path, serde_json::to_string(&pkg).unwrap_or_default()) {
                Ok(()) => st.toast(format!("Gespeichert: {summary}"), false),
                Err(e) => st.toast(format!("Speichern fehlgeschlagen: {e}"), true),
            }
            close = true;
        }
    }
    if close {
        st.share = None;
    }
}

fn offer_dialog(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let first = st.net.offers.lock().first().map(|(f, p)| (f.clone(), p.summary()));
    let Some((from, summary)) = first else { return };
    let mut decision: Option<bool> = None;
    glass_window("Szenen empfangen").show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(format!("{from} schickt dir {summary}."));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if glass::button(ui, &st.tex, "Importieren", Some(glass::accent()), true, 120.0).clicked() {
                decision = Some(true);
            }
            if glass::button(ui, &st.tex, "Ablehnen", None, false, 100.0).clicked() {
                decision = Some(false);
            }
        });
    });
    if let Some(take) = decision {
        let (_, pkg) = st.net.offers.lock().remove(0);
        if take {
            let msg = crate::exchange::import_package(&mut s.project.write(), &pkg);
            s.touch();
            st.toast(msg, false);
        }
    }
}

pub fn import_file(s: &Arc<Shared>, st: &mut UiState) {
    let Some(path) = crate::pick::FileDialog::new().key("paket").add_filter("mlgrt-Paket", &[crate::exchange::PACKAGE_EXT, "json"]).pick_file() else { return };
    let res = std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str::<crate::exchange::Package>(&t).map_err(|_| "Keine gültige mlgrt-Paketdatei".to_string()));
    match res {
        Ok(pkg) => {
            let msg = crate::exchange::import_package(&mut s.project.write(), &pkg);
            s.touch();
            st.toast(msg, false);
        }
        Err(e) => st.toast(e, true),
    }
}

pub fn export_obs(s: &Arc<Shared>, st: &mut UiState) {
    let Some(path) = crate::pick::FileDialog::new().set_file_name("mlgrt-Broadcast.json").add_filter("OBS-Szenensammlung", &["json"]).save_file() else { return };
    let name = path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "mlgrt-Broadcast".into());
    let (json, lost) = {
        let p = s.project.read();
        (crate::exchange::to_obs(&p, &name), crate::exchange::obs_unsupported(&p))
    };
    match std::fs::write(&path, serde_json::to_string_pretty(&json).unwrap_or_default()) {
        Ok(()) => {
            let mut msg = "Exportiert. In OBS: Szenensammlung → Importieren.".to_string();
            if !lost.is_empty() {
                msg.push_str(&format!("\nOBS kennt nicht: {}", lost.join("; ")));
            }
            st.toast(msg, false);
        }
        Err(e) => st.toast(format!("Export fehlgeschlagen: {e}"), true),
    }
}
