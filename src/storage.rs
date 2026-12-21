//! Speichern und Laden von Projekt und Fenster-Layout als JSON.

use crate::model::Project;
use std::path::PathBuf;

pub fn dir() -> PathBuf {
    #[cfg(target_os = "ios")]
    let base = crate::pick::app_support_dir();
    #[cfg(not(target_os = "ios"))]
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

/// Szenensammlung wie in OBS: Szenen, Quellen, Audiospuren und Übergänge.
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Collection {
    pub scenes: Vec<crate::model::Scene>,
    pub active: usize,
    pub tracks: Vec<crate::model::Track>,
    #[serde(default)]
    pub transitions: Vec<crate::model::Transition>,
    #[serde(default)]
    pub current_transition: u64,
}

impl Collection {
    pub fn of(p: &Project) -> Self {
        Self {
            scenes: p.scenes.clone(),
            active: p.active,
            tracks: p.tracks.clone(),
            transitions: p.settings.transitions.clone(),
            current_transition: p.settings.current_transition,
        }
    }
    pub fn apply(self, p: &mut Project) {
        p.scenes = self.scenes;
        p.active = self.active.min(p.scenes.len().saturating_sub(1));
        p.tracks = self.tracks;
        if !self.transitions.is_empty() {
            p.settings.transitions = self.transitions;
            p.settings.current_transition = self.current_transition;
        }
    }
}

fn collections_dir() -> PathBuf {
    let d = dir().join("Szenensammlungen");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn safe(name: &str) -> String {
    name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect::<String>().trim().to_string()
}

/// Namen aller gespeicherten Sammlungen (die aktive ist immer dabei).
pub fn list_collections(current: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(collections_dir())
        .map(|rd| rd.flatten().filter_map(|e| e.path().file_stem().map(|x| x.to_string_lossy().to_string())).collect())
        .unwrap_or_default();
    if !v.iter().any(|n| n == current) {
        v.push(current.to_string());
    }
    v.sort_by_key(|n| n.to_lowercase());
    v.dedup();
    v
}

pub fn save_collection(name: &str, c: &Collection) {
    let path = collections_dir().join(format!("{}.json", safe(name)));
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_string_pretty(c).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

pub fn load_collection(name: &str) -> Option<Collection> {
    std::fs::read_to_string(collections_dir().join(format!("{}.json", safe(name)))).ok().and_then(|s| serde_json::from_str(&s).ok())
}

pub fn remove_collection(name: &str) {
    let _ = std::fs::remove_file(collections_dir().join(format!("{}.json", safe(name))));
}

pub fn rename_collection(old: &str, new: &str) {
    let _ = std::fs::rename(collections_dir().join(format!("{}.json", safe(old))), collections_dir().join(format!("{}.json", safe(new))));
}

/// Pfad der Logdatei dieser Sitzung.
pub fn log_path() -> PathBuf {
    dir().join("logs").join("mlgrt-broadcast.log")
}
