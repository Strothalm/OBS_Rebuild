//! mlgrt-Broadcast: Warnleiste, Rollenwahl beim Start mit Profilen, Superquelle-Panel
//! (Freigaben, Sicherung, Empfänger-Suche) und Anleitung zum Netzwerk.

use super::glass;
use super::icons::{self, Icon};
use super::{Projector, Tab, UiState};
use crate::model::{BackupMode, Item, Role, Scene, Settings, Share, SourceKind, Track, TrackKind};
use crate::shared::Shared;
use crate::watchdog::Level;
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Vec2};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

// ---------------------------------------------------------------- Warnleiste

pub fn alert_bar(ui: &mut egui::Ui, s: &Arc<Shared>, st: &mut UiState) {
    let alerts = s.alerts.snapshot();
    let shown: Vec<_> = alerts.iter().filter(|a| a.level >= Level::Warn || !st.hide_info).collect();
    if shown.is_empty() {
        return;
    }
    let crit = shown.iter().any(|a| a.level == Level::Critical);
    let unack = shown.iter().any(|a| a.level == Level::Critical && !a.acknowledged);
    let t = ui.ctx().input(|i| i.time);
    let pulse = if glass::reduce_motion() || !unack { 1.0 } else { ((t * 3.0).sin() * 0.5 + 0.5) as f32 };
    let base = if crit { glass::REC } else if shown.iter().any(|a| a.level == Level::Warn) { glass::WARN } else { glass::accent() };
    let rows = if st.alerts_open { shown.len().min(8) } else { 1 };
    let h = 34.0 + (rows as f32 - 1.0) * 22.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(10), glass::with_alpha(base, (150.0 + 90.0 * pulse) as u8));
    let icon_r = Rect::from_center_size(Pos2::new(rect.left() + 20.0, rect.top() + 17.0), Vec2::splat(18.0));
    icons::paint(p, icon_r, Icon::Warn, Color32::WHITE);
    for (i, a) in shown.iter().take(rows).enumerate() {
        let y = rect.top() + 17.0 + i as f32 * 22.0;
        let prefix = match a.level {
            Level::Critical => "KRITISCH",
            Level::Warn => "WARNUNG",
            Level::Info => "HINWEIS",
        };
        let txt = format!("{prefix}: {}", a.text);
        p.text(Pos2::new(rect.left() + 40.0, y), Align2::LEFT_CENTER, txt, FontId::proportional(13.5), Color32::WHITE);
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(rect.min, Vec2::new(rect.width(), 34.0))), |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            if crit && ui.add(egui::Button::new(RichText::new("Verstanden").color(Color32::WHITE).strong()).fill(Color32::from_black_alpha(60))).on_hover_text("Warnton stoppen (die Warnung bleibt sichtbar, bis das Problem behoben ist)").clicked() {
                s.alerts.acknowledge_all();
            }
            if shown.len() > 1 {
                let label = if st.alerts_open { "Weniger".to_string() } else { format!("Alle {} anzeigen", shown.len()) };
                if ui.add(egui::Button::new(RichText::new(label).color(Color32::WHITE)).fill(Color32::from_black_alpha(40))).clicked() {
                    st.alerts_open = !st.alerts_open;
                }
            }
            if !crit && ui.add(egui::Button::new(RichText::new("Ausblenden").color(Color32::WHITE)).fill(Color32::from_black_alpha(40))).clicked() {
                for a in &shown {
                    if a.level == Level::Info {
                        s.alerts.clear(&a.key);
                    }
                }
            }
        });
    });
    if unack {
        ui.ctx().request_repaint();
    }
}

// ---------------------------------------------------------------- Profile

/// Ein gespeichertes Profil: Rolle, Szenen, Tonspuren und Einstellungen eines Laptops.
#[derive(Clone, Serialize, Deserialize)]
pub struct Profile {
    pub format: String,
    pub name: String,
    pub role: Role,
    pub description: String,
    pub scenes: Vec<Scene>,
    pub tracks: Vec<Track>,
    pub settings: Settings,
    #[serde(default)]
    pub open_projector: bool,
}

pub const PROFILE_EXT: &str = "mlgrt-profil";

fn profile_dir() -> std::path::PathBuf {
    let d = crate::storage::dir().join("Profile");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn saved_profiles() -> Vec<(std::path::PathBuf, Profile)> {
    let mut v: Vec<_> = std::fs::read_dir(profile_dir())
        .map(|d| {
            d.flatten()
                .filter_map(|e| {
                    let p = e.path();
                    let t = std::fs::read_to_string(&p).ok()?;
                    serde_json::from_str::<Profile>(&t).ok().map(|pr| (p, pr))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    v
}

fn text_item(p: &mut crate::model::Project, text: &str, size: f32) -> Item {
    p.new_item(text.into(), SourceKind::Text { text: text.into(), size, color: [255, 255, 255, 255], shadow: true, ext: Default::default() })
}

fn error_scene(p: &mut crate::model::Project, w: u32) -> Scene {
    let id = p.new_id();
    let mut sc = Scene::new(id, "Technischer Fehler".into());
    sc.error_screen = true;
    let bg = p.new_item("Hintergrund".into(), SourceKind::Color { color: [12, 12, 16, 255] });
    sc.items.push(bg);
    let t = text_item(p, "Wir sind gleich wieder da", (w as f32 * 0.06).max(40.0));
    sc.items.push(t);
    sc
}

/// Fest eingebaute Profile.
pub fn builtin(name: &str, base: &Settings) -> Profile {
    let mut p = crate::model::Project { scenes: vec![], active: 0, tracks: vec![], settings: base.clone(), next_id: 1000 };
    let (role, desc, w, h, open_projector) = match name {
        "Superquelle" => (Role::Superquelle, "Nimmt die HDMI-Signale an und verteilt sie im Netzwerk", 1920, 1080, false),
        "Beamer 16:9" => (Role::Receiver, "Holt die Signale der Superquelle und zeigt sie im Vollbild auf dem Beamer", 1920, 1080, true),
        "Insta 9:16" => (Role::Receiver, "Hochkant-Stream zu Instagram mit 10 s Verzögerung", 1080, 1920, false),
        _ => (Role::Single, "Alles auf einem Gerät", 1920, 1080, false),
    };
    p.settings.width = w;
    p.settings.height = h;
    p.settings.out.out_width = 0;
    p.settings.out.out_height = 0;
    p.settings.role = Some(role);
    p.settings.feeds.enabled = role == Role::Superquelle;
    let id = p.new_id();
    let mut main = Scene::new(id, if role == Role::Superquelle { "Kontrolle".into() } else { "Live".into() });
    let bg = p.new_item("Hintergrund".into(), SourceKind::Color { color: [0, 0, 0, 255] });
    main.items.push(bg);
    if role == Role::Receiver {
        let hint = text_item(&mut p, "Rechtsklick → Quelle hinzufügen → Superquelle", 36.0);
        main.items.push(hint);
    }
    p.scenes.push(main);
    let es = error_scene(&mut p, w);
    p.scenes.push(es);
    match name {
        "Insta 9:16" => {
            p.settings.stream_server = "rtmps://live-upload.instagram.com:443/rtmp/".into();
            p.settings.out.stream_delay_sec = 10;
            p.settings.bitrate_kbps = 4500;
            p.settings.fps = 30;
        }
        "Beamer 16:9" => {
            p.settings.out.stream_delay_sec = 0;
        }
        _ => {}
    }
    let tid = p.new_id();
    if role == Role::Superquelle {
        p.tracks.push(Track {
            id: tid,
            name: "Mikrofon".into(),
            kind: TrackKind::Input { device: None },
            volume_db: 0.0,
            muted: false,
            monitor: false,
            fx: Default::default(),
            ..Track::blank()
        });
    }
    Profile {
        format: "mlgrt-profil-1".into(),
        name: name.into(),
        role,
        description: desc.into(),
        scenes: p.scenes,
        tracks: p.tracks,
        settings: p.settings,
        open_projector,
    }
}

pub fn apply_profile(s: &Arc<Shared>, st: &mut UiState, pr: &Profile, replace_scenes: bool) {
    crate::storage::backup_project(&s.project.read());
    let mut p = s.project.write();
    let keep_hotkeys = p.settings.hotkeys.clone();
    let keep_look = p.settings.look.clone();
    let keep_light = p.settings.light;
    let keep_key = p.settings.stream_key.clone();
    let mut settings = pr.settings.clone();
    settings.hotkeys = keep_hotkeys;
    settings.look = keep_look;
    settings.light = keep_light;
    if settings.stream_key.is_empty() {
        settings.stream_key = keep_key;
    }
    settings.role = Some(pr.role);
    settings.feeds.enabled = pr.role == Role::Superquelle;
    settings.migrate();
    p.settings = settings;
    if replace_scenes {
        let mut scenes = pr.scenes.clone();
        for sc in scenes.iter_mut() {
            sc.id = p.new_id();
            for it in sc.items.iter_mut() {
                it.id = p.new_id();
            }
        }
        p.scenes = scenes;
        p.active = 0;
        if !pr.tracks.is_empty() {
            let mut tracks = pr.tracks.clone();
            for t in tracks.iter_mut() {
                t.id = p.new_id();
            }
            p.tracks = tracks;
        }
    }
    drop(p);
    s.touch();
    if pr.open_projector {
        st.projectors.push(Projector::Program);
        st.toast("Programmprojektor geöffnet: auf den Beamer ziehen und doppelklicken (Vollbild)", false);
    }
    st.focus_tab = Some(Tab::Superquelle);
}

pub fn export_profile(s: &Arc<Shared>, st: &mut UiState, name: &str, include_key: bool) {
    let p = s.project.read().clone();
    let mut settings = p.settings.clone();
    if !include_key {
        settings.stream_key.clear();
    }
    let pr = Profile {
        format: "mlgrt-profil-1".into(),
        name: name.into(),
        role: p.settings.role.unwrap_or(Role::Single),
        description: String::new(),
        scenes: p.scenes,
        tracks: p.tracks,
        settings,
        open_projector: st.projectors.contains(&Projector::Program),
    };
    let Some(path) = crate::pick::FileDialog::new().set_file_name(format!("{name}.{PROFILE_EXT}")).add_filter("mlgrt-Profil", &[PROFILE_EXT]).save_file() else { return };
    match std::fs::write(&path, serde_json::to_string_pretty(&pr).unwrap_or_default()) {
        Ok(()) => st.toast(format!("Profil exportiert: {}", path.display()), false),
        Err(e) => st.toast(format!("Export fehlgeschlagen: {e}"), true),
    }
}

pub fn save_profile_local(s: &Arc<Shared>, st: &mut UiState, name: &str) {
    let p = s.project.read().clone();
    let mut settings = p.settings.clone();
    settings.stream_key.clear();
    let pr = Profile {
        format: "mlgrt-profil-1".into(),
        name: name.into(),
        role: p.settings.role.unwrap_or(Role::Single),
        description: format!("Gespeichert am {}", crate::output::timestamp()),
        scenes: p.scenes,
        tracks: p.tracks,
        settings,
        open_projector: st.projectors.contains(&Projector::Program),
    };
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
    let path = profile_dir().join(format!("{safe}.{PROFILE_EXT}"));
    match std::fs::write(&path, serde_json::to_string_pretty(&pr).unwrap_or_default()) {
        Ok(()) => st.toast(format!("Profil „{name}“ gespeichert"), false),
        Err(e) => st.toast(format!("Speichern fehlgeschlagen: {e}"), true),
    }
}

pub fn import_profile(st: &mut UiState, key: &'static str) -> Option<Profile> {
    let path = crate::pick::FileDialog::new().key(key).add_filter("mlgrt-Profil", &[PROFILE_EXT, "json"]).pick_file()?;
    match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str::<Profile>(&t).map_err(|_| "Keine gültige Profildatei".to_string())) {
        Ok(p) => {
            // In die eigene Liste übernehmen.
            let _ = std::fs::copy(&path, profile_dir().join(path.file_name().unwrap_or_default()));
            Some(p)
        }
        Err(e) => {
            st.toast(e, true);
            None
        }
    }
}

// ---------------------------------------------------------------- Startdialog

pub fn role_dialog(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    if !st.role_dialog {
        return;
    }
    let base = s.project.read().settings.clone();
    let last = base.role.unwrap_or(Role::Single);
    if st.role_pick.is_none() {
        st.role_pick = Some(last);
    }
    let screen = ctx.content_rect();
    ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("role-dim"))).rect_filled(screen, 0.0, Color32::from_black_alpha(170));
    let mut done: Option<Option<Profile>> = None;
    super::dialogs::glass_window(if cfg!(target_os = "ios") { "Wofür ist dieses iPad?" } else { "Wofür ist dieser Laptop?" }).order(egui::Order::Foreground).show(ctx, |ui| {
        ui.set_width(760.0);
        ui.label(RichText::new("mlgrt-Broadcast verbindet mehrere Laptops: Eine Superquelle nimmt die Signale an, Empfänger machen daraus ihre eigene Ausgabe (Beamer, Stream …).").color(glass::dim()));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            for (role, title, text, icon) in [
                (Role::Superquelle, "Superquelle", "Nimmt HDMI-Funkempfänger, Capture-Karten und Mikrofone an und verteilt alles per Kabel an die anderen Laptops. Optional Sicherungsaufnahme.", Icon::Antenna),
                (Role::Receiver, "Empfänger", "Holt die Signale der Superquelle und macht daraus eine eigene Ausgabe: Beamer 16:9, Hochkant-Stream 9:16, Aufnahme …", Icon::Monitor),
                (Role::Single, "Einzelplatz", "Alles auf diesem einen Laptop, ohne Netzwerk.", Icon::Record),
            ] {
                let sel = st.role_pick == Some(role);
                let (r, resp) = ui.allocate_exact_size(Vec2::new(240.0, 150.0), Sense::click());
                let p = ui.painter();
                p.rect_filled(r, CornerRadius::same(14), if sel { glass::with_alpha(glass::accent(), 60) } else { glass::fg(8) });
                p.rect_stroke(r, CornerRadius::same(14), egui::Stroke::new(if sel { 2.0 } else { 1.0 }, if sel { glass::accent() } else { glass::fg(24) }), egui::StrokeKind::Inside);
                icons::paint(p, Rect::from_center_size(r.left_top() + Vec2::new(30.0, 30.0), Vec2::splat(26.0)), icon, if sel { glass::accent() } else { glass::text() });
                p.text(r.left_top() + Vec2::new(54.0, 30.0), Align2::LEFT_CENTER, title, FontId::proportional(17.0), glass::text());
                let galley = p.layout(text.into(), FontId::proportional(12.0), glass::dim(), 216.0);
                p.galley(r.left_top() + Vec2::new(12.0, 58.0), galley, glass::dim());
                if resp.clicked() {
                    st.role_pick = Some(role);
                }
                if resp.double_clicked() {
                    st.role_pick = Some(role);
                    done = Some(None);
                }
            }
        });
        ui.add_space(10.0);
        // Profile passend zur Rolle
        let role = st.role_pick.unwrap_or(Role::Single);
        let builtins: Vec<&str> = match role {
            Role::Superquelle => vec!["Superquelle"],
            Role::Receiver => vec!["Beamer 16:9", "Insta 9:16"],
            Role::Single => vec!["Einzelplatz"],
        };
        glass::section_label(ui, "Profil (optional)");
        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(st.profile_pick.is_none(), "Aktuellen Stand behalten").clicked() {
                st.profile_pick = None;
            }
            for b in &builtins {
                let key = format!("builtin:{b}");
                if ui.selectable_label(st.profile_pick.as_deref() == Some(&key), *b).clicked() {
                    st.profile_pick = Some(key);
                }
            }
            for (path, pr) in saved_profiles().into_iter().filter(|(_, p)| p.role == role) {
                let key = path.display().to_string();
                if ui.selectable_label(st.profile_pick.as_deref() == Some(&key), &pr.name).on_hover_text(&pr.description).clicked() {
                    st.profile_pick = Some(key);
                }
            }
            if ui.button("Profil importieren …").clicked() {
                if let Some(pr) = import_profile(st, "profil_start") {
                    st.role_pick = Some(pr.role);
                    st.toast(format!("Profil „{}“ importiert", pr.name), false);
                }
            }
        });
        if st.profile_pick.is_some() {
            ui.label(RichText::new("Achtung: Ein Profil ersetzt Szenen und Einstellungen. Der bisherige Stand wird als projekt-sicherung.json gesichert.").size(11.0).color(glass::WARN));
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if glass::button(ui, &st.tex, &format!("Als {} starten", role.label()), Some(glass::accent()), true, 200.0).clicked() {
                let pr = match st.profile_pick.clone() {
                    Some(k) if k.starts_with("builtin:") => Some(builtin(&k["builtin:".len()..], &base)),
                    Some(k) => std::fs::read_to_string(&k).ok().and_then(|t| serde_json::from_str::<Profile>(&t).ok()),
                    None => None,
                };
                done = Some(pr);
            }
            if glass::button(ui, &st.tex, "Netzwerk einrichten (Anleitung)", None, false, 0.0).clicked() {
                st.network_help = true;
            }
        });
        ui.add_space(6.0);
        let mut ask = base.ask_role;
        if ui.checkbox(&mut ask, "Bei jedem Start fragen").changed() {
            s.project.write().settings.ask_role = ask;
            s.touch();
        }
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Enter)) && done.is_none() {
        done = Some(None);
    }
    if let Some(pr) = done {
        let role = st.role_pick.unwrap_or(Role::Single);
        st.role_dialog = false;
        match pr {
            Some(pr) => apply_profile(s, st, &pr, true),
            None => {
                let mut p = s.project.write();
                p.settings.role = Some(role);
                p.settings.feeds.enabled = role == Role::Superquelle;
                if !p.scenes.iter().any(|s| s.error_screen) {
                    let w = p.settings.width;
                    let es = error_scene(&mut p, w);
                    p.scenes.push(es);
                }
                drop(p);
                s.touch();
                if role != Role::Single {
                    st.focus_tab = Some(Tab::Superquelle);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- Netzwerk-Anleitung

pub fn network_help(ctx: &egui::Context, st: &mut UiState) {
    if !st.network_help {
        return;
    }
    let mut open = true;
    egui::Window::new(RichText::new("Netzwerk einrichten").strong()).open(&mut open).default_size([640.0, 560.0]).collapsible(false).show(ctx, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            let ips = crate::net::local_ips();
            ui.label(RichText::new(format!("Dieser Laptop: {}", if ips.is_empty() { "keine Netzwerkverbindung".into() } else { ips.join(", ") })).strong());
            ui.add_space(8.0);
            glass::section_label(ui, "Variante A: Switch (empfohlen)");
            for line in [
                "1. Alle Laptops per LAN-Kabel an einen Gigabit-Switch anschließen (am besten mit Router für Internet, z. B. für den Insta-Stream).",
                "2. Gibt es einen Router im Netz, bekommen alle automatisch eine Adresse. Nichts weiter einstellen.",
                "3. Ohne Router (nur Switch): auf jedem Laptop eine feste IP setzen, siehe Variante B, Schritt 2 – z. B. 192.168.50.1, .2, .3.",
                "4. mlgrt-Broadcast auf allen Laptops starten. Superquelle wählen bzw. Empfänger.",
                "5. Beim ersten Start fragt die Windows-Firewall: „Private Netzwerke“ zulassen. Sonst finden sich die Laptops nicht.",
                "6. Empfänger: Panel „Superquelle“ – die Superquelle erscheint automatisch in der Liste.",
            ] {
                ui.label(line);
            }
            ui.add_space(8.0);
            glass::section_label(ui, "Variante B: Direktkabel (zwei Laptops)");
            for line in [
                "1. LAN-Kabel direkt zwischen beide Laptops (moderne Laptops brauchen kein Crossover-Kabel). Fehlt ein LAN-Anschluss: USB-LAN-Adapter (Gigabit).",
                "2. Feste IP setzen: Windows-Einstellungen → Netzwerk und Internet → Ethernet → IP-Zuweisung „Bearbeiten“ → Manuell → IPv4 an.",
                "   Superquelle: IP 192.168.50.1, Subnetzmaske 255.255.255.0 (Präfix 24), Gateway leer lassen.",
                "   Empfänger: IP 192.168.50.2 (weitere: .3, .4 …), gleiche Subnetzmaske.",
                "3. Netzwerk als „Privat“ einstellen (Ethernet → Netzwerkprofiltyp: Privat).",
                "4. Firewall-Frage beim Start mit „Zulassen“ beantworten.",
                "5. Findet der Empfänger die Superquelle nicht automatisch: im Panel „Superquelle“ die Adresse 192.168.50.1 eintippen.",
            ] {
                ui.label(line);
            }
            ui.add_space(8.0);
            glass::section_label(ui, "Prüfen und Probleme lösen");
            for line in [
                "• Superquelle zeigt unter „Superquelle“ ihre Adresse und wie viele Empfänger zusehen.",
                "• Im Empfänger zeigt jede Netzwerk-Quelle „Live von … · 30 Bilder/s“. Weniger Bilder = Netz zu langsam: Qualität senken oder Kabel/Switch prüfen (Gigabit!).",
                "• Benötigte Ports: 47900 (TCP, Bild/Ton) und 47901 (UDP, automatische Suche).",
                "• WLAN geht auch, ist aber unzuverlässig. Für Stunden-Einsätze immer Kabel nehmen.",
                "• Fällt ein Signal aus, schaltet der Empfänger nach 3 s auf die Fehlerscreen-Szene und kehrt zurück, sobald das Signal wieder da ist.",
            ] {
                ui.label(line);
            }
        });
    });
    if !open {
        st.network_help = false;
    }
}

// ---------------------------------------------------------------- Superquelle-Panel

pub fn panel(ui: &mut egui::Ui, s: &Arc<Shared>, st: &mut UiState) {
    let role = s.project.read().settings.role.unwrap_or(Role::Single);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("Rolle: {}", role.label())).strong());
        if ui.small_button("Ändern …").clicked() {
            st.role_dialog = true;
            st.role_pick = Some(role);
            st.profile_pick = None;
        }
        if ui.small_button("Netzwerk-Anleitung").clicked() {
            st.network_help = true;
        }
        let pm = ui.small_button("Profile");
        egui::Popup::menu(&pm).show(|ui| {
            ui.set_min_width(220.0);
            ui.label(RichText::new("Profil speichern").color(glass::dim()).size(11.0));
            ui.text_edit_singleline(&mut st.profile_name);
            if ui.button("Als Profil speichern").clicked() && !st.profile_name.trim().is_empty() {
                let n = st.profile_name.trim().to_string();
                save_profile_local(s, st, &n);
                ui.close();
            }
            if ui.button("Profil exportieren …").clicked() {
                let n = if st.profile_name.trim().is_empty() { "Profil".to_string() } else { st.profile_name.trim().to_string() };
                export_profile(s, st, &n, false);
                ui.close();
            }
            if ui.button("Profil importieren und laden …").clicked() {
                if let Some(pr) = import_profile(st, "profil") {
                    apply_profile(s, st, &pr, true);
                }
                ui.close();
            }
            ui.label(RichText::new("Der Streamschlüssel wird nicht mitgespeichert.").size(10.5).color(glass::dim()));
        });
    });
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match role {
        Role::Superquelle => superquelle(ui, s, st),
        _ => receiver(ui, s, st),
    });
}

fn superquelle(ui: &mut egui::Ui, s: &Arc<Shared>, st: &mut UiState) {
    let (mut cfg, tracks) = {
        let p = s.project.read();
        (p.settings.feeds.clone(), p.tracks.clone())
    };
    let before = serde_json::to_string(&cfg).unwrap_or_default();
    let running = s.feeds.server_running.load(std::sync::atomic::Ordering::Relaxed);
    ui.horizontal(|ui| {
        glass::toggle(ui, &mut cfg.enabled);
        ui.label(RichText::new(if cfg.enabled { "Superquelle sendet" } else { "Superquelle aus" }).strong());
    });
    if running {
        for ip in crate::net::local_ips() {
            let (addr, nic) = ip.split_once(' ').unwrap_or((ip.as_str(), ""));
            ui.label(RichText::new(format!("Erreichbar unter {addr}:{}  {nic}", cfg.port)).color(glass::OK).size(12.0));
        }
    }
    if let Some(e) = s.feeds.server_error.lock().clone() {
        ui.label(RichText::new(e).color(glass::WARN));
    }
    let viewers = s.feeds.viewers.lock().clone();
    egui::Grid::new("sq-cfg").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Name im Netz");
        ui.add(egui::TextEdit::singleline(&mut cfg.name).desired_width(200.0));
        ui.end_row();
        ui.label("Zugangscode");
        ui.add(egui::TextEdit::singleline(&mut cfg.code).hint_text("leer = ohne").desired_width(200.0));
        ui.end_row();
        ui.label("Bildqualität");
        ui.add(egui::Slider::new(&mut cfg.quality, 60..=97).custom_formatter(|v, _| match v as u8 {
            0..=74 => format!("{v:.0} (sparsam)"),
            75..=88 => format!("{v:.0} (gut)"),
            _ => format!("{v:.0} (höchste)"),
        }));
        ui.end_row();
    });
    ui.add_space(6.0);
    glass::section_label(ui, "Freigegebene Signale");
    let mut remove = None;
    for sh in cfg.shares.iter_mut() {
        egui::Frame::new().fill(glass::fg(7)).corner_radius(10).inner_margin(8.0).show(ui, |ui| {
            ui.horizontal(|ui| {
                icons::show(ui, icons::for_kind(&sh.source), 16.0, glass::accent());
                ui.add(egui::TextEdit::singleline(&mut sh.name).desired_width(140.0));
                let n = viewers.get(&sh.name).copied().unwrap_or(0);
                ui.label(RichText::new(format!("{n} sehen zu")).size(11.0).color(if n > 0 { glass::OK } else { glass::dim() }));
                let status = s.feeds.slots.lock().get(&sh.name).map(|sl| (sl.status.lock().clone(), sl.last.lock().map(|t| t.elapsed().as_secs_f32())));
                match status {
                    Some((_, Some(age))) if age < 2.0 => {
                        ui.label(RichText::new("Signal da").size(11.0).color(glass::OK));
                    }
                    Some((st_txt, _)) => {
                        ui.label(RichText::new(if st_txt.is_empty() { "kein Signal".to_string() } else { st_txt }).size(11.0).color(glass::WARN));
                    }
                    None => {}
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if glass::icon_button(ui, Icon::Close, false, glass::REC, "Freigabe entfernen").clicked() {
                        remove = Some(sh.id);
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Ton").color(glass::dim()));
                let cur = sh.audio_track.and_then(|id| tracks.iter().find(|t| t.id == id)).map(|t| t.name.clone()).unwrap_or_else(|| "kein Ton".into());
                egui::ComboBox::from_id_salt(("sq-audio", sh.id)).selected_text(cur).width(150.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut sh.audio_track, None, "kein Ton");
                    for t in &tracks {
                        ui.selectable_value(&mut sh.audio_track, Some(t.id), &t.name);
                    }
                });
                ui.label(RichText::new("Sicherung").color(glass::dim()));
                egui::ComboBox::from_id_salt(("sq-backup", sh.id)).selected_text(sh.backup.label()).width(150.0).show_ui(ui, |ui| {
                    for m in BackupMode::ALL {
                        ui.selectable_value(&mut sh.backup, m, m.label());
                    }
                });
            });
        });
        ui.add_space(4.0);
    }
    if let Some(id) = remove {
        cfg.shares.retain(|x| x.id != id);
    }
    let add = glass::button(ui, &st.tex, "+ Signal freigeben", Some(glass::accent()), false, 0.0);
    egui::Popup::menu(&add).show(|ui| {
        ui.set_min_width(260.0);
        ui.label(RichText::new("HDMI-Empfänger, Capture-Karten, Kameras").color(glass::dim()).size(11.0));
        let cams = crate::sources::list_webcams();
        if cams.is_empty() {
            ui.label(RichText::new(if cfg!(windows) { "Keine gefunden – Stick eingesteckt?" } else { "Nur unter Windows" }).size(11.0));
        }
        for c in cams.into_iter().chain(crate::sources::list_monitors()) {
            if ui.button(&c.label).clicked() {
                let id = s.project.write().new_id();
                let n = cfg.shares.len() + 1;
                let name = if matches!(c.kind, SourceKind::Webcam { .. }) { format!("HDMI {n}") } else { c.label.clone() };
                cfg.shares.push(Share { id, name, source: c.kind, audio_track: None, backup: BackupMode::Full });
                ui.close();
            }
        }
        ui.separator();
        ui.label(RichText::new("Quellen aus den Szenen").color(glass::dim()).size(11.0));
        let items: Vec<Item> = s.project.read().scenes.iter().flat_map(|sc| sc.items.clone()).filter(|i| !matches!(i.kind, SourceKind::Color { .. } | SourceKind::Network { .. })).collect();
        let mut seen = vec![];
        for it in items {
            if seen.contains(&it.kind.key()) {
                continue;
            }
            seen.push(it.kind.key());
            if ui.button(format!("{} ({})", it.name, it.kind.type_name())).clicked() {
                let id = s.project.write().new_id();
                cfg.shares.push(Share { id, name: it.name.clone(), source: it.kind.clone(), audio_track: None, backup: BackupMode::Full });
                ui.close();
            }
        }
        if ui.button("Testbild").clicked() {
            let id = s.project.write().new_id();
            cfg.shares.push(Share { id, name: "Testbild".into(), source: SourceKind::TestPattern, audio_track: None, backup: BackupMode::Off });
            ui.close();
        }
    });
    ui.add_space(6.0);
    ui.checkbox(&mut cfg.share_program, "Programmbild dieser Superquelle zusätzlich freigeben");
    ui.checkbox(&mut cfg.share_program_audio, "Gesamtton (Mix) freigeben");
    glass::section_label(ui, "Einzelne Tonspuren freigeben");
    for t in &tracks {
        let mut on = cfg.audio_tracks.contains(&t.id);
        if ui.checkbox(&mut on, format!("Ton: {}", t.name)).changed() {
            if on {
                cfg.audio_tracks.push(t.id);
            } else {
                cfg.audio_tracks.retain(|x| *x != t.id);
            }
        }
    }
    ui.label(RichText::new("Den HDMI-Ton eines Capture-Sticks fügst du im Audio-Mixer als Mikrofon hinzu (Gerät = der Stick), dann erscheint er hier.").size(10.5).color(glass::dim()));
    let sent = s.feeds.sent_bytes.load(std::sync::atomic::Ordering::Relaxed);
    let now = std::time::Instant::now();
    if let Some((t0, b0)) = st.rate_probe {
        let dt = now.duration_since(t0).as_secs_f64();
        if dt > 1.0 {
            st.net_rate = (sent.saturating_sub(b0)) as f64 / dt;
            st.rate_probe = Some((now, sent));
        }
    } else {
        st.rate_probe = Some((now, sent));
    }
    ui.label(RichText::new(format!("Netzlast: {:.1} MB/s", st.net_rate / 1_048_576.0)).size(11.0).color(glass::dim()));

    ui.add_space(10.0);
    glass::section_label(ui, "Sicherungsaufnahme");
    if s.backups.running() {
        for j in s.backups.jobs.lock().iter() {
            let stt = j.status.lock().clone();
            let secs = stt.started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
            let col = if stt.error.is_some() { glass::WARN } else { glass::REC };
            ui.label(RichText::new(format!("● {} ({}) · {} {}", j.name, j.what, super::hms(secs), stt.error.unwrap_or_default())).color(col).size(12.0));
        }
        if glass::button(ui, &st.tex, "■  Sicherung beenden", Some(glass::REC), true, 0.0).clicked() {
            crate::backup::stop_all(s);
            st.toast("Sicherungsaufnahme beendet", false);
        }
    } else if glass::button(ui, &st.tex, "●  Sicherung starten …", Some(glass::REC), false, 0.0).clicked() {
        st.backup_dialog = true;
    }

    if serde_json::to_string(&cfg).unwrap_or_default() != before {
        s.project.write().settings.feeds = cfg;
        s.touch();
    }
}

/// Fragt vor dem Start der Sicherung, was von welchem Signal aufgenommen wird.
pub fn backup_dialog(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    if !st.backup_dialog {
        return;
    }
    let (mut cfg, tracks) = {
        let p = s.project.read();
        (p.settings.feeds.clone(), p.tracks.clone())
    };
    let before = serde_json::to_string(&cfg).unwrap_or_default();
    let mut go = None;
    super::dialogs::glass_window("Sicherungsaufnahme").order(egui::Order::Foreground).show(ctx, |ui| {
        ui.set_width(520.0);
        ui.label("Was soll von welchem Signal aufgenommen werden?");
        ui.add_space(6.0);
        egui::Grid::new("bk").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            for sh in cfg.shares.iter_mut() {
                ui.label(RichText::new(&sh.name).strong());
                ui.horizontal(|ui| {
                    for m in BackupMode::ALL {
                        ui.radio_value(&mut sh.backup, m, m.label());
                    }
                });
                ui.end_row();
            }
            for t in &tracks {
                ui.label(RichText::new(format!("Ton: {}", t.name)).strong());
                let mut on = cfg.backup_tracks.contains(&t.id);
                ui.horizontal(|ui| {
                    if ui.radio(on, "Nur Audio (WAV)").clicked() {
                        on = true;
                    }
                    if ui.radio(!on, "Gar nicht").clicked() {
                        on = false;
                    }
                });
                if on && !cfg.backup_tracks.contains(&t.id) {
                    cfg.backup_tracks.push(t.id);
                } else if !on {
                    cfg.backup_tracks.retain(|x| *x != t.id);
                }
                ui.end_row();
            }
        });
        if cfg.shares.is_empty() && tracks.is_empty() {
            ui.label(RichText::new("Noch keine Signale freigegeben.").color(glass::WARN));
        }
        let dir = std::path::Path::new(&s.project.read().settings.record_dir).join("Sicherung");
        ui.label(RichText::new(format!("Ordner: {}", dir.display())).size(11.0).color(glass::dim()));
        ui.label(RichText::new("Jedes Signal kommt in eine eigene Datei. Lange Aufnahmen werden automatisch in Teile aufgeteilt.").size(11.0).color(glass::dim()));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if glass::button(ui, &st.tex, "Aufnahme starten", Some(glass::REC), true, 150.0).clicked() {
                go = Some(true);
            }
            if glass::button(ui, &st.tex, "Abbrechen", None, false, 100.0).clicked() {
                go = Some(false);
            }
        });
    });
    if serde_json::to_string(&cfg).unwrap_or_default() != before {
        s.project.write().settings.feeds = cfg;
        s.touch();
    }
    if let Some(start) = go {
        st.backup_dialog = false;
        if start {
            match crate::backup::start_all(s) {
                Ok(n) => st.toast(format!("Sicherung läuft: {n} Aufnahme(n)"), false),
                Err(e) => st.toast(e, true),
            }
        }
    }
}

fn receiver(ui: &mut egui::Ui, s: &Arc<Shared>, st: &mut UiState) {
    let found: Vec<crate::feeds::Found> = s.feeds.found.lock().values().cloned().collect();
    glass::section_label(ui, "Superquellen im Netzwerk");
    if found.is_empty() {
        ui.label(RichText::new("Keine gefunden. Läuft die Superquelle? Gleiches Netzwerk? Sonst Adresse unten eintippen.").color(glass::dim()));
    }
    for f in &found {
        let sel = st.rx_host == f.addr.to_string();
        if ui.selectable_label(sel, format!("{}  ·  {}  ·  {} Signale{}", f.beacon.name, f.addr, f.beacon.feeds.len(), if f.beacon.needs_code { " · Code nötig" } else { "" })).clicked() {
            st.rx_host = f.addr.to_string();
            st.rx_catalog = Some(f.beacon.feeds.clone());
        }
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("Adresse");
        ui.add(egui::TextEdit::singleline(&mut st.rx_host).hint_text("z. B. 192.168.50.1").desired_width(170.0));
        if ui.button("Verbinden").clicked() {
            match crate::feeds::list(&st.rx_host) {
                Ok(b) => st.rx_catalog = Some(b.feeds),
                Err(e) => st.toast(e, true),
            }
        }
    });
    let mut code = s.project.read().settings.feeds.client_code.clone();
    ui.horizontal(|ui| {
        ui.label("Code");
        if ui.add(egui::TextEdit::singleline(&mut code).password(true).hint_text("falls die Superquelle einen hat").desired_width(170.0)).changed() {
            s.project.write().settings.feeds.client_code = code.clone();
            s.touch();
        }
    });
    if let Some(cat) = st.rx_catalog.clone() {
        ui.add_space(6.0);
        glass::section_label(ui, "Signale");
        for f in cat {
            ui.horizontal(|ui| {
                icons::show(ui, if f.audio { Icon::Speaker } else { Icon::Monitor }, 14.0, glass::accent());
                ui.label(&f.name);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if f.audio {
                        if ui.button("+ Als Tonspur").clicked() {
                            let mut p = s.project.write();
                            let id = p.new_id();
                            p.tracks.push(Track {
                                id,
                                name: f.name.trim_start_matches("Ton: ").to_string(),
                                kind: TrackKind::Network { host: st.rx_host.clone(), feed: f.name.clone(), code: code.clone() },
                                volume_db: 0.0,
                                muted: false,
                                monitor: false,
                                fx: Default::default(),
                                ..Track::blank()
                            });
                            drop(p);
                            s.touch();
                            st.toast(format!("Tonspur „{}“ hinzugefügt (Lautstärke im Audio-Mixer)", f.name), false);
                        }
                    } else if ui.button("+ In aktuelle Szene").clicked() {
                        let mut p = s.project.write();
                        let item = p.new_item(f.name.clone(), SourceKind::Network { host: st.rx_host.clone(), feed: f.name.clone(), code: code.clone() });
                        let id = item.id;
                        if let Some(sc) = p.active_scene_mut() {
                            sc.items.push(item);
                        }
                        drop(p);
                        s.touch();
                        st.selected_item = Some(id);
                        st.toast(format!("„{}“ zur Szene hinzugefügt", f.name), false);
                    }
                });
            });
        }
    }
    ui.add_space(10.0);
    let p = s.project.read();
    let has_error = p.scenes.iter().any(|s| s.error_screen);
    let delay = p.settings.out.stream_delay_sec;
    drop(p);
    glass::section_label(ui, "Sicherheit");
    ui.label(RichText::new(if has_error { "Fehlerscreen eingerichtet: bei Signalausfall wird nach 3 s automatisch umgeschaltet." } else { "Kein Fehlerscreen: Rechtsklick auf eine Szene → „Als Fehlerscreen verwenden“." }).size(11.5).color(if has_error { glass::OK } else { glass::WARN }));
    ui.label(RichText::new(format!("Stream-Verzögerung: {delay} s (Einstellungen → Stream)")).size(11.5).color(glass::dim()));
}
