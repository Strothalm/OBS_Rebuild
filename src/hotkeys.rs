//! Frei belegbare Tastenkürzel. Die Standardbelegung lehnt sich an OBS an.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum Action {
    ToggleRecord,
    ToggleStream,
    Transition,
    LiveScene(u8),
    PreviewScene(u8),
    MuteMic,
    MuteDesktop,
    Screenshot,
    Undo,
    Redo,
    Copy,
    Paste,
    Duplicate,
    Delete,
    Rename,
    FitScreen,
    Stretch,
    ResetTransform,
    Properties,
    Filters,
    OnAir,
    Fullscreen,
    ZoomReset,
    Help,
    Settings,
    PushToTalk,
    PushToMute,
    MediaPlayPause,
    MediaRestart,
    MediaStop,
    MediaNext,
    MediaPrev,
    ReplaySave,
    PauseRecord,
    EditTransform,
    Multiview,
    CenterScreen,
    /// Eine bestimmte Quelle ein- bzw. ausblenden (wie „Zeigen/Verstecken“ in OBS).
    ToggleItem(u64),
}

impl Action {
    pub fn label(&self) -> String {
        match self {
            Action::ToggleRecord => "Aufnahme starten / beenden".into(),
            Action::ToggleStream => "Stream starten / beenden".into(),
            Action::Transition => "Übergang (Vorschau live schalten)".into(),
            Action::LiveScene(n) => format!("Szene {} sofort live", n + 1),
            Action::PreviewScene(n) => format!("Szene {} in die Vorschau", n + 1),
            Action::MuteMic => "Mikrofon stumm / laut".into(),
            Action::MuteDesktop => "Desktop-Audio stumm / laut".into(),
            Action::Screenshot => "Bildschirmfoto der Ausgabe".into(),
            Action::Undo => "Rückgängig".into(),
            Action::Redo => "Wiederholen".into(),
            Action::Copy => "Quelle kopieren".into(),
            Action::Paste => "Quelle einfügen".into(),
            Action::Duplicate => "Quelle duplizieren".into(),
            Action::Delete => "Quelle entfernen".into(),
            Action::Rename => "Umbenennen".into(),
            Action::FitScreen => "An Leinwand anpassen".into(),
            Action::Stretch => "Auf Leinwand strecken".into(),
            Action::ResetTransform => "Transformation zurücksetzen".into(),
            Action::Properties => "Eigenschaften".into(),
            Action::Filters => "Filter".into(),
            Action::OnAir => "ON-AIR-Fenster".into(),
            Action::Fullscreen => "ON AIR als Vollbild".into(),
            Action::ZoomReset => "Zoom der Vorschau zurücksetzen".into(),
            Action::Help => "Tastenkürzel anzeigen".into(),
            Action::Settings => "Einstellungen".into(),
            Action::PushToTalk => "Push-to-talk (gedrückt halten)".into(),
            Action::PushToMute => "Push-to-mute (gedrückt halten)".into(),
            Action::MediaPlayPause => "Medien: Abspielen / Pause".into(),
            Action::MediaRestart => "Medien: Neu starten".into(),
            Action::MediaStop => "Medien: Stopp".into(),
            Action::MediaNext => "Medien / Diashow: Weiter".into(),
            Action::MediaPrev => "Medien / Diashow: Zurück".into(),
            Action::ReplaySave => "Wiederholungspuffer speichern".into(),
            Action::PauseRecord => "Aufnahme pausieren / fortsetzen".into(),
            Action::EditTransform => "Transformieren bearbeiten".into(),
            Action::Multiview => "Multiview öffnen".into(),
            Action::CenterScreen => "Auf Leinwand zentrieren".into(),
            Action::ToggleItem(_) => "Quelle ein-/ausblenden".into(),
        }
    }

    pub fn group(&self) -> &'static str {
        match self {
            Action::ToggleRecord | Action::ToggleStream | Action::Transition | Action::LiveScene(_) | Action::PreviewScene(_) | Action::Screenshot => "Senden",
            Action::ReplaySave | Action::PauseRecord => "Senden",
            Action::MuteMic | Action::MuteDesktop | Action::PushToTalk | Action::PushToMute => "Audio",
            Action::MediaPlayPause | Action::MediaRestart | Action::MediaStop | Action::MediaNext | Action::MediaPrev => "Medien",
            Action::Multiview => "Ansicht",
            Action::ToggleItem(_) => "Quellen ein-/ausblenden",
            Action::OnAir | Action::Fullscreen | Action::ZoomReset | Action::Help | Action::Settings => "Ansicht",
            _ => "Quellen bearbeiten",
        }
    }

    /// Funktioniert auch, während ein Textfeld aktiv ist.
    pub fn global(&self) -> bool {
        matches!(self, Action::ToggleRecord | Action::ToggleStream | Action::Help | Action::ReplaySave | Action::PauseRecord)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct Combo {
    /// Name der Taste wie in egui (z. B. "F9", "Space", "A").
    pub key: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Combo {
    pub fn new(key: &str, ctrl: bool, shift: bool, alt: bool) -> Self {
        Self { key: key.into(), ctrl, shift, alt }
    }

    pub fn label(&self) -> String {
        if self.key.is_empty() {
            return "–".into();
        }
        let mut s = String::new();
        if self.ctrl {
            s.push_str("Strg+");
        }
        if self.shift {
            s.push_str("Umschalt+");
        }
        if self.alt {
            s.push_str("Alt+");
        }
        let k = match self.key.as_str() {
            "Space" => "Leertaste",
            "Enter" => "Enter",
            "Delete" => "Entf",
            "Escape" => "Esc",
            "ArrowLeft" => "←",
            "ArrowRight" => "→",
            "ArrowUp" => "↑",
            "ArrowDown" => "↓",
            k => k.strip_prefix("Num").unwrap_or(k),
        };
        s.push_str(k);
        s
    }

    /// Taste wird gerade gehalten (für Push-to-talk).
    pub fn held(&self, i: &egui::InputState) -> bool {
        if self.key.is_empty() {
            return false;
        }
        let Some(key) = egui::Key::from_name(&self.key) else { return false };
        (!self.ctrl || i.modifiers.command) && (!self.shift || i.modifiers.shift) && (!self.alt || i.modifiers.alt) && i.key_down(key)
    }

    pub fn pressed(&self, i: &egui::InputState) -> bool {
        if self.key.is_empty() {
            return false;
        }
        let Some(key) = egui::Key::from_name(&self.key) else { return false };
        i.modifiers.command == self.ctrl && i.modifiers.shift == self.shift && i.modifiers.alt == self.alt && i.key_pressed(key)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Binding {
    pub action: Action,
    pub combo: Combo,
}

pub fn all_actions() -> Vec<Action> {
    let mut v = vec![Action::ToggleRecord, Action::ToggleStream, Action::Transition, Action::Screenshot];
    v.extend((0..9).map(Action::LiveScene));
    v.extend((0..9).map(Action::PreviewScene));
    v.extend([
        Action::MuteMic,
        Action::MuteDesktop,
        Action::Undo,
        Action::Redo,
        Action::Copy,
        Action::Paste,
        Action::Duplicate,
        Action::Delete,
        Action::Rename,
        Action::FitScreen,
        Action::Stretch,
        Action::ResetTransform,
        Action::Properties,
        Action::Filters,
        Action::OnAir,
        Action::Fullscreen,
        Action::ZoomReset,
        Action::Help,
        Action::Settings,
        Action::PushToTalk,
        Action::PushToMute,
        Action::MediaPlayPause,
        Action::MediaRestart,
        Action::MediaStop,
        Action::MediaNext,
        Action::MediaPrev,
        Action::ReplaySave,
        Action::PauseRecord,
        Action::EditTransform,
        Action::Multiview,
        Action::CenterScreen,
    ]);
    v
}

pub fn defaults() -> Vec<Binding> {
    let b = |action, key: &str, ctrl, shift, alt| Binding { action, combo: Combo::new(key, ctrl, shift, alt) };
    let mut v = vec![
        b(Action::ToggleRecord, "F9", false, false, false),
        b(Action::ToggleStream, "F10", false, false, false),
        b(Action::Transition, "Space", false, false, false),
        b(Action::Screenshot, "S", true, true, false),
        b(Action::MuteMic, "M", true, false, false),
        b(Action::MuteDesktop, "M", true, true, false),
        b(Action::Undo, "Z", true, false, false),
        b(Action::Redo, "Y", true, false, false),
        b(Action::Copy, "C", true, false, false),
        b(Action::Paste, "V", true, false, false),
        b(Action::Duplicate, "D", true, false, false),
        b(Action::Delete, "Delete", false, false, false),
        b(Action::Rename, "F2", false, false, false),
        b(Action::FitScreen, "F", true, false, false),
        b(Action::Stretch, "S", true, false, false),
        b(Action::ResetTransform, "R", true, false, false),
        b(Action::Properties, "P", true, false, false),
        b(Action::EditTransform, "E", true, false, false),
        b(Action::CenterScreen, "D", true, true, false),
        b(Action::ReplaySave, "F8", false, false, false),
        b(Action::PauseRecord, "F9", false, true, false),
        b(Action::Multiview, "M", true, true, true),
        b(Action::Filters, "F", true, true, false),
        b(Action::OnAir, "O", true, false, false),
        b(Action::Fullscreen, "F11", false, false, false),
        b(Action::ZoomReset, "0", true, false, false),
        b(Action::Help, "F1", false, false, false),
        b(Action::Settings, "Comma", true, false, false),
    ];
    for n in 0..9u8 {
        let key = format!("{}", n + 1);
        v.push(b(Action::LiveScene(n), &key, true, false, false));
        v.push(b(Action::PreviewScene(n), &key, false, false, false));
    }
    v
}

/// Ergänzt fehlende Aktionen (z. B. nach einem Update) mit ihrer Standardbelegung.
pub fn fill_defaults(list: &mut Vec<Binding>) {
    // Ab v6: Strg+E ist wie in OBS „Transformieren bearbeiten“, Eigenschaften auf Strg+P.
    if !list.iter().any(|b| b.action == Action::EditTransform) {
        for b in list.iter_mut() {
            if b.action == Action::Properties && b.combo == Combo::new("E", true, false, false) {
                b.combo = Combo::new("P", true, false, false);
            }
        }
    }
    for d in defaults() {
        if !list.iter().any(|b| b.action == d.action) {
            // Taste schon anders belegt: neue Aktion ohne Taste anlegen.
            let taken = list.iter().any(|b| b.combo == d.combo);
            list.push(if taken { Binding { action: d.action, combo: Combo::default() } } else { d });
        }
    }
}

pub fn combo_for(list: &[Binding], a: Action) -> Combo {
    list.iter().find(|b| b.action == a).map(|b| b.combo.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_keys_exist_in_egui() {
        for b in defaults() {
            assert!(egui::Key::from_name(&b.combo.key).is_some(), "Unbekannte Taste {}", b.combo.key);
        }
    }

    #[test]
    fn no_duplicate_default_combos() {
        let d = defaults();
        for (i, a) in d.iter().enumerate() {
            for b in &d[i + 1..] {
                assert!(a.combo != b.combo, "{:?} und {:?} haben dieselbe Taste", a.action, b.action);
            }
        }
    }
}
