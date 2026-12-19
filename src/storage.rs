//! Speichern und Laden von Projekt und Fenster-Layout als JSON.

use crate::model::Project;
use std::path::PathBuf;

pub fn dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let d = base.join("mlgrt-Broadcast");
    // Einstellungen der Vorgängerversion („Klarsicht“) einmalig übernehmen.
    let old = base.join(concat!("Klar", "sicht"));
    if !d.exists() && old.exists() {
        let _ = std::fs::create_dir_all(&d);
        for name in ["projekt.json", "layout.json"] {
            let _ = std::fs::copy(old.join(name), d.join(name));
        }
    }
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn load_project() -> Project {
    let mut p = std::fs::read_to_string(dir().join("projekt.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Project>(&s).ok())
        .unwrap_or_else(Project::default_project);
    p.settings.migrate();
    p
}

pub fn save_project(p: &Project) {
    write_atomic("projekt.json", &serde_json::to_string_pretty(p).unwrap_or_default());
}

pub fn load_layout<T: serde::de::DeserializeOwned>() -> Option<T> {
    std::fs::read_to_string(dir().join("layout.json")).ok().and_then(|s| serde_json::from_str(&s).ok())
}

pub fn save_layout<T: serde::Serialize>(l: &T) {
    write_atomic("layout.json", &serde_json::to_string(l).unwrap_or_default());
}

fn write_atomic(name: &str, content: &str) {
    let d = dir();
    let tmp = d.join(format!("{name}.tmp"));
    if std::fs::write(&tmp, content).is_ok() {
        let _ = std::fs::rename(&tmp, d.join(name));
    }
}

/// Sicherung des eigenen Projekts, bevor ein fremdes übernommen wird.
pub fn backup_project(p: &Project) {
    write_atomic("projekt-sicherung.json", &serde_json::to_string_pretty(p).unwrap_or_default());
}
