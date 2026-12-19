//! Austausch: Export als OBS-Szenensammlung und Klarsicht-Pakete zum Weitergeben.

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
            let (src_name, src_uuid) = by_key
                .entry(key)
                .or_insert_with(|| {
                    let n = unique(&it.name);
                    let u = uuid_from(it.id, salt);
                    let (id, ver, settings) = match &it.kind {
                        SourceKind::Monitor { index } => (
                            "monitor_capture",
                            "monitor_capture",
                            json!({ "monitor": index.saturating_sub(1), "capture_cursor": true, "method": 0 }),
                        ),
                        SourceKind::Window { title, process } => (
                            "window_capture",
                            "window_capture",
                            json!({ "window": format!("{}::{}", title.replace(':', "#3A"), process), "cursor": true, "method": 0, "priority": 2 }),
                        ),
                        SourceKind::Webcam { name, .. } => (
                            "dshow_input",
                            "dshow_input",
                            json!({ "video_device_id": format!("{name}:"), "res_type": 0 }),
                        ),
                        SourceKind::Image { path } => ("image_source", "image_source", json!({ "file": path })),
                        SourceKind::Text { text, size, color, shadow } => (
                            "text_gdiplus",
                            "text_gdiplus_v3",
                            json!({
                                "text": text,
                                "font": { "face": "Segoe UI", "size": size.round() as i64, "style": "Bold", "flags": 1 },
                                "color": obs_color(*color),
                                "opacity": 100,
                                "align": "center",
                                "outline": shadow,
                                "outline_size": 2,
                                "outline_color": 0xFF00_0000u64
                            }),
                        ),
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
                .clone();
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
            TrackKind::Network { .. } => continue,
        };
        let mut src = obs_source(&t.name, &uuid_from(t.id, salt ^ 0xA0D), id, id, json!({ "device_id": dev.unwrap_or_else(|| "default".into()) }));
        src["muted"] = json!(t.muted);
        src["monitoring_type"] = json!(if t.monitor { 2 } else { 0 });
        src["filters"] = json!(obs_audio_filters(t));
        out[slot] = src;
    }
    out
}

// ---------------------------------------------------------------- Klarsicht-Paket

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
