//! Datei-Auswahl für alle Plattformen.
//!
//! Windows/Linux: der normale Systemdialog (rfd).
//! iPadOS: Apps dürfen nur in ihrem eigenen Ordner lesen und schreiben. Dieser Ordner ist in der
//! Dateien-App unter „Auf meinem iPad › mlgrt-Broadcast“ sichtbar; dort legt man Bilder, Videos usw.
//! hinein. „Datei wählen“ öffnet dann eine Liste dieses Ordners im Glas-Stil. Nach der Wahl wird der
//! Tipp auf den auslösenden Knopf einmal wiederholt, damit der Aufrufer das Ergebnis erhält – so
//! funktionieren alle bestehenden Dateiknöpfe ohne Umbau.

use std::path::PathBuf;

#[cfg(not(target_os = "ios"))]
pub struct FileDialog(rfd::FileDialog);

#[cfg(not(target_os = "ios"))]
impl FileDialog {
    pub fn new() -> Self {
        Self(rfd::FileDialog::new())
    }
    pub fn add_filter(self, name: impl Into<String>, ext: &[impl ToString]) -> Self {
        Self(self.0.add_filter(name, ext))
    }
    pub fn set_file_name(self, n: impl Into<String>) -> Self {
        Self(self.0.set_file_name(n))
    }
    pub fn set_directory(self, d: impl AsRef<std::path::Path>) -> Self {
        Self(self.0.set_directory(d))
    }
    /// Fester Name für die Anfrage (nur iPad, siehe `stale`).
    pub fn key(self, _k: &'static str) -> Self {
        self
    }
    pub fn pick_file(self) -> Option<PathBuf> {
        self.0.pick_file()
    }
    pub fn pick_files(self) -> Option<Vec<PathBuf>> {
        self.0.pick_files()
    }
    pub fn pick_folder(self) -> Option<PathBuf> {
        self.0.pick_folder()
    }
    pub fn save_file(self) -> Option<PathBuf> {
        self.0.save_file()
    }
}

/// Auf dem Desktop gibt es nichts zu zeichnen.
#[cfg(not(target_os = "ios"))]
pub fn ui(_ctx: &egui::Context) {}
#[cfg(not(target_os = "ios"))]
pub fn raw_input(_raw: &mut egui::RawInput) {}
#[cfg(not(target_os = "ios"))]
pub fn stale(_k: &str) -> bool {
    false
}

// ---------------------------------------------------------------- iPadOS

#[cfg(target_os = "ios")]
fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Für den Nutzer sichtbarer Ordner (Dateien-App).
#[cfg(target_os = "ios")]
pub fn documents_dir() -> PathBuf {
    let d = home().join("Documents");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Interner Ordner für Einstellungen.
#[cfg(target_os = "ios")]
pub fn app_support_dir() -> PathBuf {
    let d = home().join("Library").join("Application Support");
    let _ = std::fs::create_dir_all(&d);
    d
}

#[cfg(target_os = "ios")]
mod ios {
    use super::*;
    use parking_lot::Mutex;

    #[derive(Clone, Copy, PartialEq)]
    pub enum Mode {
        File,
        Files,
        Folder,
    }

    pub struct Request {
        pub key: String,
        pub mode: Mode,
        pub exts: Vec<String>,
        pub title: String,
        pub dir: PathBuf,
        pub pos: Option<egui::Pos2>,
        pub selected: Vec<PathBuf>,
    }

    #[derive(Default)]
    pub struct State {
        pub open: Option<Request>,
        /// Fertiges Ergebnis je Aufrufstelle.
        pub done: Vec<(String, Vec<PathBuf>, u64)>,
        pub frame: u64,
        /// Tipp-Wiederholung: Position und Phase (0 = runter, 1 = hoch).
        pub replay: Option<(egui::Pos2, u8)>,
        pub last_pos: Option<egui::Pos2>,
    }

    pub static STATE: Mutex<Option<State>> = Mutex::new(None);

    pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
        let mut g = STATE.lock();
        f(g.get_or_insert_with(State::default))
    }
}

#[cfg(target_os = "ios")]
pub struct FileDialog {
    exts: Vec<String>,
    title: String,
    file_name: Option<String>,
    dir: Option<PathBuf>,
    key: Option<&'static str>,
}

#[cfg(target_os = "ios")]
impl FileDialog {
    pub fn new() -> Self {
        Self { exts: Vec::new(), title: String::new(), file_name: None, dir: None, key: None }
    }
    pub fn add_filter(mut self, name: impl Into<String>, ext: &[impl ToString]) -> Self {
        if self.title.is_empty() {
            self.title = name.into();
        }
        self.exts.extend(ext.iter().map(|e| e.to_string().to_lowercase()));
        self
    }
    pub fn set_file_name(mut self, n: impl Into<String>) -> Self {
        self.file_name = Some(n.into());
        self
    }
    pub fn set_directory(mut self, d: impl AsRef<std::path::Path>) -> Self {
        self.dir = Some(d.as_ref().to_path_buf());
        self
    }
    pub fn key(mut self, k: &'static str) -> Self {
        self.key = Some(k);
        self
    }

    #[track_caller]
    fn ask(self, mode: ios::Mode) -> Option<Vec<PathBuf>> {
        let loc = std::panic::Location::caller();
        let key = self.key.map(|k| k.to_string()).unwrap_or_else(|| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()));
        ios::with(|s| {
            if let Some(i) = s.done.iter().position(|(k, _, _)| *k == key) {
                return Some(s.done.remove(i).1);
            }
            let dir = self.dir.filter(|d| d.starts_with(documents_dir())).unwrap_or_else(documents_dir);
            s.open = Some(ios::Request {
                key,
                mode,
                exts: self.exts,
                title: if self.title.is_empty() { "Datei".into() } else { self.title },
                dir,
                // Feste Namen kommen aus Menüs: dort nicht erneut tippen, die App holt das Ergebnis selbst ab.
                pos: if self.key.is_some() { None } else { s.last_pos },
                selected: Vec::new(),
            });
            None
        })
    }

    #[track_caller]
    pub fn pick_file(self) -> Option<PathBuf> {
        self.ask(ios::Mode::File).and_then(|v| v.into_iter().next())
    }
    #[track_caller]
    pub fn pick_files(self) -> Option<Vec<PathBuf>> {
        self.ask(ios::Mode::Files)
    }
    #[track_caller]
    pub fn pick_folder(self) -> Option<PathBuf> {
        self.ask(ios::Mode::Folder).and_then(|v| v.into_iter().next())
    }
    /// Speichern braucht auf dem iPad keinen Dialog: die Datei landet direkt im App-Ordner.
    pub fn save_file(self) -> Option<PathBuf> {
        let dir = self.dir.filter(|d| d.starts_with(documents_dir())).unwrap_or_else(documents_dir);
        let name = self.file_name.unwrap_or_else(|| "Export".into());
        let mut path = dir.join(&name);
        // Vorhandene Dateien nicht überschreiben.
        let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let ext = path.extension().map(|s| s.to_string_lossy().to_string());
        let mut n = 2;
        while path.exists() {
            let f = match &ext {
                Some(e) => format!("{stem} ({n}).{e}"),
                None => format!("{stem} ({n})"),
            };
            path = dir.join(f);
            n += 1;
        }
        Some(path)
    }
}

/// Liegt für diese Anfrage ein Ergebnis bereit, das der wiederholte Tipp nicht abgeholt hat
/// (der Knopf saß in einem inzwischen geschlossenen Menü)? Dann ruft die App die Funktion selbst auf.
#[cfg(target_os = "ios")]
pub fn stale(k: &str) -> bool {
    ios::with(|s| s.done.iter().any(|(key, _, at)| key == k && s.frame >= at + 4))
}

/// Merkt die letzte Tipp-Position und spielt nach einer Wahl den Tipp erneut ab.
#[cfg(target_os = "ios")]
pub fn raw_input(raw: &mut egui::RawInput) {
    ios::with(|s| {
        for e in &raw.events {
            if let egui::Event::PointerButton { pos, pressed: true, .. } | egui::Event::Touch { pos, phase: egui::TouchPhase::Start, .. } = e {
                s.last_pos = Some(*pos);
            }
        }
        if let Some((pos, phase)) = s.replay {
            raw.events.push(egui::Event::PointerMoved(pos));
            raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: phase == 0, modifiers: Default::default() });
            s.replay = if phase == 0 { Some((pos, 1)) } else { None };
        }
    });
}

#[cfg(target_os = "ios")]
fn list(dir: &std::path::Path, exts: &[String], folders_only: bool) -> Vec<(PathBuf, bool, u64)> {
    let mut v: Vec<(PathBuf, bool, u64)> = std::fs::read_dir(dir)
        .map(|r| r.flatten().map(|e| {
            let p = e.path();
            let md = e.metadata().ok();
            (p, md.as_ref().map(|m| m.is_dir()).unwrap_or(false), md.map(|m| m.len()).unwrap_or(0))
        }).collect())
        .unwrap_or_default();
    v.retain(|(p, is_dir, _)| {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if name.starts_with('.') {
            return false;
        }
        if *is_dir {
            return true;
        }
        if folders_only {
            return false;
        }
        exts.is_empty() || p.extension().map(|e| exts.contains(&e.to_string_lossy().to_lowercase())).unwrap_or(false)
    });
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v
}

/// Zeichnet die Dateiliste, solange eine Anfrage offen ist.
#[cfg(target_os = "ios")]
pub fn ui(ctx: &egui::Context) {
    let mut g = ios::STATE.lock();
    let s = g.get_or_insert_with(ios::State::default);
    s.frame += 1;
    // Nicht abgeholte Ergebnisse (z. B. Menü schon zu) nach einer Weile verwerfen.
    let f = s.frame;
    s.done.retain(|(_, _, at)| f - at < 180);
    let Some(req) = s.open.as_mut() else { return };
    let root = documents_dir();
    let mut finish: Option<Vec<PathBuf>> = None;
    let mut cancel = false;
    let mut go: Option<PathBuf> = None;
    let screen = ctx.content_rect();
    egui::Window::new(format!("{} wählen", req.title))
        .id(egui::Id::new("ios_pick"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .fixed_size([screen.width().min(620.0), screen.height().min(560.0) - 80.0])
        .show(ctx, |ui| {
            let rel = req.dir.strip_prefix(&root).map(|p| p.display().to_string()).unwrap_or_default();
            ui.horizontal(|ui| {
                if req.dir != root && ui.button("⬅ Zurück").clicked() {
                    go = req.dir.parent().map(|p| p.to_path_buf());
                }
                ui.label(egui::RichText::new(format!("Auf meinem iPad › mlgrt-Broadcast{}{}", if rel.is_empty() { "" } else { " › " }, rel)).weak());
            });
            if !req.exts.is_empty() {
                ui.label(egui::RichText::new(format!("Erlaubt: {}", req.exts.join(", "))).small().weak());
            }
            ui.separator();
            let entries = list(&req.dir, &req.exts, req.mode == ios::Mode::Folder);
            egui::ScrollArea::vertical().max_height(ui.available_height() - 56.0).show(ui, |ui| {
                if entries.is_empty() {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        ui.label("Hier liegen noch keine passenden Dateien.");
                        ui.label(egui::RichText::new("Öffne die Dateien-App › Auf meinem iPad › mlgrt-Broadcast und lege die Dateien dort ab.").weak());
                    });
                }
                for (p, is_dir, len) in &entries {
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let sel = req.selected.contains(p);
                    let label = if *is_dir { format!("📁  {name}") } else { format!("📄  {name}   ·   {}", human(*len)) };
                    let r = ui.add_sized([ui.available_width(), 40.0], egui::Button::selectable(sel, label));
                    if r.clicked() {
                        if *is_dir {
                            go = Some(p.clone());
                        } else if req.mode == ios::Mode::Files {
                            if sel {
                                req.selected.retain(|x| x != p);
                            } else {
                                req.selected.push(p.clone());
                            }
                        } else {
                            finish = Some(vec![p.clone()]);
                        }
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add_sized([120.0, 36.0], egui::Button::new("Abbrechen")).clicked() {
                    cancel = true;
                }
                match req.mode {
                    ios::Mode::Folder => {
                        if ui.add_sized([200.0, 36.0], egui::Button::new("Diesen Ordner wählen")).clicked() {
                            finish = Some(vec![req.dir.clone()]);
                        }
                    }
                    ios::Mode::Files => {
                        if ui.add_enabled(!req.selected.is_empty(), egui::Button::new(format!("{} übernehmen", req.selected.len())).min_size([160.0, 36.0].into())).clicked() {
                            finish = Some(req.selected.clone());
                        }
                    }
                    ios::Mode::File => {}
                }
                if ui.add_sized([150.0, 36.0], egui::Button::new("📁 Neuer Ordner")).clicked() {
                    let mut n = 1;
                    while req.dir.join(format!("Ordner {n}")).exists() {
                        n += 1;
                    }
                    let _ = std::fs::create_dir_all(req.dir.join(format!("Ordner {n}")));
                }
            });
        });
    if let Some(d) = go {
        if d.starts_with(&root) {
            req.dir = d;
        }
    }
    if cancel {
        s.open = None;
    } else if let Some(paths) = finish {
        let req = s.open.take().unwrap();
        s.done.retain(|(k, _, _)| *k != req.key);
        s.done.push((req.key, paths, s.frame));
        if let Some(p) = req.pos {
            s.replay = Some((p, 0));
        }
        ctx.request_repaint();
    }
}

#[cfg(target_os = "ios")]
fn human(b: u64) -> String {
    match b {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{} KB", b >> 10),
        b => format!("{b} B"),
    }
}
