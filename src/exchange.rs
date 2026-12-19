//! Austausch: Export als OBS-Szenensammlung und mlgrt-Pakete zum Weitergeben.

use crate::model::{Character, Project, Scene, SourceKind, Track, TrackKind};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------- OBS

/// Farbe RGBA → OBS-Format (0xAABBGGRR).
fn obs_color(c: [u8; 4]) -> u64 {
    ((c[3] as u64) << 24) | ((c[2] as u64) << 16) | ((c[1] as u64) << 8) | c[0] as u64
}

fn uuid_from(id: u64, salt: u64) -> String {
    let a = id ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let b = a.rotate_left(29).wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ salt;
    format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        (a >> 32) as u32,
        (a >> 16) as u16,
        (a & 0xfff) as u16,
        (b >> 52) as u16 & 0xfff,
        b & 0xffff_ffff_ffff
    )
}

fn obs_source(name: &str, uuid: &str, id: &str, versioned: &str, settings: Value) -> Value {
    json!({
        "name": name,
        "uuid": uuid,
        "id": id,
        "versioned_id": versioned,
        "settings": settings,
        "mixers": 255,
        "sync": 0,
        "flags": 0,
        "volume": 1.0,
        "balance": 0.5,
        "enabled": true,
        "muted": false,
        "push-to-mute": false,
        "push-to-talk": false,
        "hotkeys": {},
        "deinterlace_mode": 0,
        "deinterlace_field_order": 0,
        "monitoring_type": 0,
        "private_settings": {},
        "filters": []
    })
}

fn obs_audio_filters(t: &Track) -> Vec<Value> {
    let fx = &t.fx;
    let mut f = Vec::new();
    let mut add = |name: &str, id: &str, versioned: &str, settings: Value| {
        let mut v = obs_source(name, &uuid_from(t.id ^ f.len() as u64 * 7919, 0xF117), id, versioned, settings);
        v["mixers"] = json!(0);
        f.push(v);
    };
    if fx.denoise {
        add("Rauschunterdrückung", "noise_suppress_filter", "noise_suppress_filter_v2", json!({ "method": "rnnoise" }));
    }
    if fx.gate.enabled {
        add(
            "Noise-Gate",
            "noise_gate_filter",
            "noise_gate_filter",
            json!({ "open_threshold": fx.gate.threshold_db, "close_threshold": fx.gate.threshold_db - 6.0 }),
        );
    }
    if fx.eq.enabled {
        add("Equalizer", "basic_eq_filter", "basic_eq_filter", json!({ "low": fx.eq.low_db, "mid": fx.eq.mid_db, "high": fx.eq.high_db }));
    }
    if fx.comp.enabled {
        add(
            "Kompressor",
            "compressor_filter",
            "compressor_filter",
            json!({
                "ratio": fx.comp.ratio,
                "threshold": fx.comp.threshold_db,
                "attack_time": fx.comp.attack_ms,
                "release_time": fx.comp.release_ms,
                "output_gain": fx.comp.makeup_db
            }),
        );
    }
    if t.volume_db.abs() > 0.05 {
        add("Lautstärke", "gain_filter", "gain_filter", json!({ "db": t.volume_db }));
    }
    f
}

/// Effekte, die OBS ohne Zusatz-Plugins nicht kennt (gehen beim Export verloren).
pub fn obs_unsupported(p: &Project) -> Vec<String> {
    let mut v = Vec::new();
    for t in &p.tracks {
        let fx = &t.fx;
        let mut lost = Vec::new();
        if fx.pitch.enabled {
            lost.push("Tonhöhe");
        }
        if fx.voice.character != Character::Off {
            lost.push("Stimm-Charakter");
        }
        if fx.echo.enabled {
            lost.push("Echo");
        }
        if fx.reverb.enabled {
            lost.push("Hall");
        }
        if !lost.is_empty() {
            v.push(format!("{}: {}", t.name, lost.join(", ")));
        }
    }
    v
}

/// Baut eine Szenensammlung, die OBS Studio über „Szenensammlung → Importieren“ öffnet.
pub fn to_obs(p: &Project, name: &str) -> Value {
    let salt = 0x0B5u64;
    let mut sources: Vec<Value> = Vec::new();
    let mut by_key: HashMap<String, (String, String)> = HashMap::new(); // Quelle → (Name, UUID)
    let mut used_names: HashMap<String, usize> = HashMap::new();
    let mut unique = |n: &str| {
        let c = used_names.entry(n.to_string()).or_insert(0);
        *c += 1;
        if *c == 1 { n.to_string() } else { format!("{n} {}", c) }
    };

    // Szenen-Namen zuerst reservieren, Quellen dürfen nicht gleich heißen.
    let scene_names: Vec<String> = p.scenes.iter().map(|s| unique(&s.name)).collect();

    let mut scene_objs = Vec::new();
    for (si, sc) in p.scenes.iter().enumerate() {
        let mut items = Vec::new();
        for (ii, it) in sc.items.iter().enumerate() {
            let key = format!("{}|{}", it.kind.key(), if matches!(it.kind, SourceKind::Color { .. } | SourceKind::Text { .. }) { it.id } else { 0 });
            // Verschachtelte Szene: verweist in OBS direkt auf die Szene.
            let scene_ref = if let SourceKind::SceneRef { scene } = &it.kind {
                p.scenes.iter().position(|x| x.id == *scene).map(|i| (scene_names[i].clone(), uuid_from(p.scenes[i].id, salt ^ 0x5CE)))
            } else {
                None
            };
            if matches!(it.kind, SourceKind::SceneRef { .. }) && scene_ref.is_none() {
                continue;
            }
            let (src_name, src_uuid) = if let Some(r) = scene_ref { r } else { by_key
                .entry(key)
                .or_insert_with(|| {
                    let n = unique(&it.name);
                    let u = uuid_from(it.id, salt);
                    let (id, ver, settings) = match &it.kind {
                        SourceKind::Monitor { index, cursor } => (
                            "monitor_capture",
                            "monitor_capture",
                            json!({ "monitor": index.saturating_sub(1), "capture_cursor": cursor, "method": 0 }),
                        ),
                        SourceKind::Window { title, process, cursor, client_area } => (
                            "window_capture",
                            "window_capture",
                            json!({ "window": obs_window(title, process), "cursor": cursor, "client_area": client_area, "method": 0, "priority": 2 }),
                        ),
                        SourceKind::Webcam { name, res, fps, .. } => (
                            "dshow_input",
                            "dshow_input",
                            match res {
                                Some((w, h)) => json!({
                                    "video_device_id": format!("{name}:"),
                                    "res_type": 1,
                                    "resolution": format!("{w}x{h}"),
                                    "frame_interval": if *fps > 0 { 10_000_000 / *fps as i64 } else { -1 }
                                }),
                                None => json!({ "video_device_id": format!("{name}:"), "res_type": 0 }),
                            },
                        ),
                        SourceKind::Image { path } => ("image_source", "image_source", json!({ "file": path })),
                        SourceKind::Text { text, size, color, shadow, ext } => ("text_gdiplus", "text_gdiplus_v3", obs_text(text, *size, *color, *shadow, ext)),
                        SourceKind::Clock(c) => (
                            "text_gdiplus",
                            "text_gdiplus_v3",
                            obs_text(&crate::sources::clock::text_at(c, chrono::Local::now(), 0), c.size, c.color, c.shadow, &c.ext),
                        ),
                        SourceKind::Media(m) if m.files.len() > 1 => (
                            "vlc_source",
                            "vlc_source",
                            json!({
                                "playlist": m.files.iter().map(|f| json!({ "value": f, "hidden": false, "selected": false })).collect::<Vec<_>>(),
                                "loop": m.looping,
                                "shuffle": m.shuffle,
                                "playback_behavior": if m.restart_on_active { "stop_restart" } else { "always_play" }
                            }),
                        ),
                        SourceKind::Media(m) => {
                            let f = m.files.first().cloned().unwrap_or_default();
                            let url = crate::sources::media::is_url(&f);
                            (
                                "ffmpeg_source",
                                "ffmpeg_source",
                                json!({
                                    "is_local_file": !url,
                                    "local_file": if url { String::new() } else { f.clone() },
                                    "input": if url { f } else { String::new() },
                                    "looping": m.looping,
                                    "restart_on_activate": m.restart_on_active,
                                    "clear_on_media_end": m.hide_at_end,
                                    "close_when_inactive": m.close_when_inactive,
                                    "hw_decode": m.hw_decode,
                                    "speed_percent": m.speed,
                                    "reconnect_delay_sec": m.reconnect_s
                                }),
                            )
                        }
                        SourceKind::Slideshow(c) => (
                            "slideshow",
                            "slideshow",
                            json!({
                                "files": c.files.iter().map(|f| json!({ "value": f, "hidden": false, "selected": false })).collect::<Vec<_>>(),
                                "slide_time": c.interval_ms,
                                "transition_speed": c.transition_ms,
                                "transition": match c.transition {
                                    crate::model::SlideTransition::Cut => "cut",
                                    crate::model::SlideTransition::Fade => "fade",
                                    crate::model::SlideTransition::Slide => "slide",
                                    crate::model::SlideTransition::Swipe => "swipe",
                                },
                                "loop": c.looping,
                                "hide": c.hide_when_done,
                                "randomize": c.shuffle,
                                "slide_mode": if c.manual { "mode_manual" } else { "mode_auto" },
                                "playback_behavior": match c.visibility {
                                    crate::model::Visibility::Continue => "always_play",
                                    crate::model::Visibility::Pause => "pause_unpause",
                                    crate::model::Visibility::Restart => "stop_restart",
                                }
                            }),
                        ),
                        SourceKind::Game(g) => (
                            "game_capture",
                            "game_capture",
                            match &g.window {
                                Some((t, pr)) => json!({ "capture_mode": "window", "window": obs_window(t, pr), "capture_cursor": g.cursor }),
                                None => json!({ "capture_mode": "any_fullscreen", "capture_cursor": g.cursor }),
                            },
                        ),
                        SourceKind::Browser(b) => {
                            let local = !b.url.contains("://");
                            (
                                "browser_source",
                                "browser_source",
                                json!({
                                    "url": if local { String::new() } else { b.url.clone() },
                                    "is_local_file": local,
                                    "local_file": if local { b.url.clone() } else { String::new() },
                                    "width": b.width,
                                    "height": b.height,
                                    "shutdown": b.shutdown_when_hidden,
                                    "restart_when_active": b.refresh_on_active
                                }),
                            )
                        }
                        SourceKind::AudioIn { device, .. } => ("wasapi_input_capture", "wasapi_input_capture", json!({ "device_id": device.clone().unwrap_or_else(|| "default".into()) })),
                        SourceKind::AudioOut { device, .. } => ("wasapi_output_capture", "wasapi_output_capture", json!({ "device_id": device.clone().unwrap_or_else(|| "default".into()) })),
                        SourceKind::SceneRef { .. } => ("scene", "scene", json!({})),
                        SourceKind::AppAudio { exe, .. } => ("wasapi_process_output_capture", "wasapi_process_output_capture", json!({ "window": format!("::{exe}"), "priority": 2 })),
                        SourceKind::Color { color } => (
                            "color_source",
                            "color_source_v3",
                            json!({ "color": obs_color(*color), "width": it.w.round() as i64, "height": it.h.round() as i64 }),
                        ),
                        SourceKind::Network { .. } => (
                            "color_source",
                            "color_source_v3",
                            json!({ "color": 0xFF20_2020u64, "width": it.w.round() as i64, "height": it.h.round() as i64 }),
                        ),
                        SourceKind::TestPattern => (
                            "color_source",
                            "color_source_v3",
                            json!({ "color": 0xFF40_4040u64, "width": it.w.round() as i64, "height": it.h.round() as i64 }),
                        ),
                    };
                    sources.push(obs_source(&n, &u, id, ver, settings));
                    (n, u)
                })
                .clone() };
            items.push(json!({
                "name": src_name,
                "source_uuid": src_uuid,
                "visible": it.visible,
                "locked": it.locked,
                "rot": 0.0,
                "pos": { "x": it.x, "y": it.y },
                "scale": { "x": 1.0, "y": 1.0 },
                "align": 5,
                "bounds_type": 2,
                "bounds_align": 0,
                "bounds_crop": false,
                "bounds": { "x": it.w, "y": it.h },
                "crop_left": it.crop.left as i64,
                "crop_top": it.crop.top as i64,
                "crop_right": it.crop.right as i64,
                "crop_bottom": it.crop.bottom as i64,
                "id": ii + 1,
                "group_item_backup": false,
                "scale_filter": "disable",
                "blend_method": "default",
                "blend_type": "normal",
                "show_transition": { "duration": 0 },
                "hide_transition": { "duration": 0 },
                "private_settings": {}
            }));
        }
        let mut scene = obs_source(
            &scene_names[si],
            &uuid_from(sc.id, salt ^ 0x5CE),
            "scene",
            "scene",
            json!({ "id_counter": items.len(), "custom_size": false, "items": items }),
        );
        scene["mixers"] = json!(0);
        scene_objs.push(scene);
    }
    // OBS speichert Szenen in umgekehrter Reihenfolge der Darstellung nicht – die Liste
    // `scene_order` bestimmt die Reihenfolge.
    let mut all = sources;
    all.extend(scene_objs);

    let mut out = json!({
        "name": name,
        "current_scene": scene_names.get(p.active).cloned().unwrap_or_default(),
        "current_program_scene": scene_names.get(p.active).cloned().unwrap_or_default(),
        "scene_order": scene_names.iter().map(|n| json!({ "name": n })).collect::<Vec<_>>(),
        "sources": all,
        "groups": [],
        "quick_transitions": [],
        "transitions": [],
        "saved_projectors": [],
        "current_transition": if p.settings.transition_ms > 0 { "Überblenden" } else { "Schnitt" },
        "transition_duration": p.settings.transition_ms.max(50),
        "preview_locked": false,
        "scaling_enabled": false,
        "modules": {}
    });

    // Audio: die ersten Spuren auf die globalen Audiogeräte von OBS legen.
    let (mut desk, mut aux) = (0, 0);
    for t in &p.tracks {
        let (slot, id, dev) = match &t.kind {
            TrackKind::Desktop { device } => {
                desk += 1;
                if desk > 2 {
                    continue;
                }
                (format!("DesktopAudioDevice{desk}"), "wasapi_output_capture", device.clone())
            }
            TrackKind::Input { device } => {
                aux += 1;
                if aux > 4 {
                    continue;
                }
                (format!("AuxAudioDevice{aux}"), "wasapi_input_capture", device.clone())
            }
            TrackKind::Network { .. } | TrackKind::Media { .. } | TrackKind::App { .. } => continue,
        };
        // Audioquellen einer Szene stecken dort bereits als Quelle.
        if t.source_uid.is_some() {
            continue;
        }
        let mut src = obs_source(&t.name, &uuid_from(t.id, salt ^ 0xA0D), id, id, json!({ "device_id": dev.unwrap_or_else(|| "default".into()) }));
        src["muted"] = json!(t.muted);
        src["monitoring_type"] = json!(if t.monitor { 2 } else { 0 });
        src["filters"] = json!(obs_audio_filters(t));
        out[slot] = src;
    }
    out
}

fn obs_window(title: &str, process: &str) -> String {
    format!("{}::{}", title.replace(':', "#3A"), process)
}

/// Einstellungen einer OBS-Textquelle (GDI+).
fn obs_text(text: &str, size: f32, color: [u8; 4], shadow: bool, ext: &crate::model::TextExt) -> serde_json::Value {
    use crate::model::{HAlign, TextCase, VAlign};
    let face = if ext.font.is_empty() {
        "Segoe UI".to_string()
    } else {
        std::path::Path::new(&ext.font).file_stem().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| "Segoe UI".into())
    };
    let mut v = json!({
        "text": text,
        "font": { "face": face, "size": size.round() as i64, "style": "Bold", "flags": 1 },
        "color": obs_color(color),
        "opacity": (color[3] as u32 * 100 / 255),
        "align": match ext.align { HAlign::Left => "left", HAlign::Center => "center", HAlign::Right => "right" },
        "valign": match ext.valign { VAlign::Top => "top", VAlign::Middle => "center", VAlign::Bottom => "bottom" },
        "outline": ext.outline || shadow,
        "outline_size": if ext.outline { ext.outline_size.round() as i64 } else { 2 },
        "outline_color": obs_color(ext.outline_color),
        "transform": match ext.case { TextCase::None => 0, TextCase::Upper => 1, TextCase::Lower => 2, TextCase::Title => 3 },
        "vertical": ext.vertical,
        "gradient": ext.gradient,
        "gradient_color": obs_color(ext.color2),
        "gradient_opacity": (ext.color2[3] as u32 * 100 / 255),
        "bk_color": obs_color(ext.bg),
        "bk_opacity": (ext.bg[3] as u32 * 100 / 255),
        "antialiasing": ext.antialias,
        "read_from_file": !ext.from_file.is_empty(),
        "file": ext.from_file,
        "chatlog": ext.chatlog,
        "chatlog_lines": ext.chatlog_lines
    });
    if let Some((w, h)) = ext.extents {
        v["extents"] = json!(true);
        v["extents_cx"] = json!(w);
        v["extents_cy"] = json!(h);
        v["extents_wrap"] = json!(ext.wrap);
    }
    v
}

// ---------------------------------------------------------------- mlgrt-Paket

pub const PACKAGE_EXT: &str = "klarsicht";

#[derive(Serialize, Deserialize, Clone)]
pub struct Package {
    pub format: String,
    pub from: String,
    pub scenes: Vec<Scene>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    /// Eingebettete Bilddateien: ursprünglicher Pfad → Base64-Inhalt.
    #[serde(default)]
    pub assets: HashMap<String, String>,
}

impl Package {
    pub fn summary(&self) -> String {
        let items: usize = self.scenes.iter().map(|s| s.items.len()).sum();
        let mut s = format!("{} Szene(n) mit {} Quelle(n)", self.scenes.len(), items);
        if !self.tracks.is_empty() {
            s.push_str(&format!(", {} Audiospur(en) mit Effekten", self.tracks.len()));
        }
        s
    }
}

/// Packt die gewählten Szenen (und optional die Audiospuren) samt Bildern zusammen.
pub fn make_package(p: &Project, scene_ids: &[u64], with_tracks: bool, from: &str) -> Package {
    let scenes: Vec<Scene> = p.scenes.iter().filter(|s| scene_ids.contains(&s.id)).cloned().collect();
    let mut assets = HashMap::new();
    for sc in &scenes {
        for it in &sc.items {
            if let SourceKind::Image { path } = &it.kind {
                if let Ok(bytes) = std::fs::read(path) {
                    // Sehr große Dateien nicht einbetten.
                    if bytes.len() < 40 * 1024 * 1024 {
                        assets.insert(path.clone(), base64::engine::general_purpose::STANDARD.encode(bytes));
                    }
                }
            }
        }
    }
    Package {
        format: "klarsicht-paket-1".into(),
        from: from.into(),
        scenes,
        tracks: if with_tracks { p.tracks.clone() } else { vec![] },
        assets,
    }
}

fn asset_dir() -> PathBuf {
    let d = crate::storage::dir().join("Bilder");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Fügt ein Paket ins Projekt ein. Vorhandenes bleibt erhalten, IDs werden neu vergeben.
pub fn import_package(p: &mut Project, pkg: &Package) -> String {
    // Bilder ablegen und Pfade umschreiben.
    let mut new_paths: HashMap<String, String> = HashMap::new();
    for (orig, b64) in &pkg.assets {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else { continue };
        let name = Path::new(orig).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "bild.png".into());
        let mut target = asset_dir().join(&name);
        let mut n = 1;
        while target.exists() && std::fs::read(&target).map(|b| b != bytes).unwrap_or(true) {
            n += 1;
            target = asset_dir().join(format!("{n}-{name}"));
        }
        if std::fs::write(&target, &bytes).is_ok() {
            new_paths.insert(orig.clone(), target.to_string_lossy().to_string());
        }
    }
    let existing: Vec<String> = p.scenes.iter().map(|s| s.name.clone()).collect();
    let mut count = 0;
    for sc in &pkg.scenes {
        let mut sc = sc.clone();
        sc.id = p.new_id();
        if existing.contains(&sc.name) {
            sc.name = format!("{} (importiert)", sc.name);
        }
        for it in sc.items.iter_mut() {
            it.id = p.new_id();
            if let SourceKind::Image { path } = &mut it.kind {
                if let Some(np) = new_paths.get(path) {
                    *path = np.clone();
                }
            }
        }
        p.scenes.push(sc);
        count += 1;
    }
    let mut tcount = 0;
    for t in &pkg.tracks {
        // Gleichnamige Spur: nur die Effekte übernehmen, sonst neue Spur anlegen.
        if let Some(own) = p.tracks.iter_mut().find(|o| o.name == t.name) {
            own.fx = t.fx.clone();
        } else {
            let mut t = t.clone();
            t.id = p.new_id();
            p.tracks.push(t);
        }
        tcount += 1;
    }
    let mut msg = format!("{count} Szene(n) importiert");
    if tcount > 0 {
        msg.push_str(&format!(", {tcount} Audiospur(en)"));
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obs_export_has_scenes_and_sources() {
        let p = Project::default_project();
        let v = to_obs(&p, "Test");
        let sources = v["sources"].as_array().unwrap();
        let scenes: Vec<_> = sources.iter().filter(|s| s["id"] == "scene").collect();
        assert_eq!(scenes.len(), p.scenes.len());
        assert_eq!(v["scene_order"].as_array().unwrap().len(), p.scenes.len());
        // Jede Szene verweist nur auf vorhandene Quellen.
        for sc in scenes {
            for it in sc["settings"]["items"].as_array().unwrap() {
                let uuid = it["source_uuid"].as_str().unwrap();
                assert!(sources.iter().any(|s| s["uuid"] == uuid && s["id"] != "scene"));
            }
        }
        assert!(v.get("AuxAudioDevice1").is_some());
        assert!(v.get("DesktopAudioDevice1").is_some());
    }

    #[test]
    fn package_roundtrip_gives_new_ids() {
        let mut p = Project::default_project();
        let ids: Vec<u64> = p.scenes.iter().map(|s| s.id).collect();
        let pkg = make_package(&p, &ids[..1], true, "Test");
        let json = serde_json::to_string(&pkg).unwrap();
        let back: Package = serde_json::from_str(&json).unwrap();
        let before = p.scenes.len();
        import_package(&mut p, &back);
        assert_eq!(p.scenes.len(), before + 1);
        let last = p.scenes.last().unwrap();
        assert!(last.name.ends_with("(importiert)"));
        assert!(!ids.contains(&last.id));
    }
}
