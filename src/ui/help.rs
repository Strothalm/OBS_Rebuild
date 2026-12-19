//! Einführung beim Start und Übersicht der Tastenkürzel.

use super::glass;
use super::icons::{self, Icon};
use super::UiState;
use crate::shared::Shared;
use egui::{RichText, Vec2};
use std::sync::Arc;

struct Step {
    icon: Icon,
    title: &'static str,
    text: &'static str,
}

const STEPS: &[Step] = &[
    Step {
        icon: Icon::Monitor,
        title: "Willkommen bei mlgrt-Broadcast",
        text: "In ein paar Schritten siehst du, wo alles ist. Das dauert etwa eine Minute.\n\nDu kannst die Einführung jederzeit über Hilfe → Einführung wieder öffnen.",
    },
    Step {
        icon: Icon::Copy,
        title: "Szenen und Quellen",
        text: "Eine Szene ist ein fertiges Bild, z. B. „Spiel“, „Pause“ oder „Gespräch“.\n\nIn „Quellen“ fügst du mit + Bildschirm, Fenster, Kamera, Bild oder Text hinzu. In der Vorschau verschiebst du Quellen mit der Maus und ziehst an den Ecken die Größe. Mit gedrückter Umschalttaste änderst du das Seitenverhältnis frei.",
    },
    Step {
        icon: Icon::Eye,
        title: "Vorschau und Zoom",
        text: "Mit Strg + Mausrad zoomst du in die Vorschau, mit der mittleren Maustaste oder Leertaste + Ziehen verschiebst du den Ausschnitt.\n\nDer Zoom ist nur für dich: Aufnahme und Zuschauer sehen weiter das ganze Bild. Strg+0 zeigt wieder alles.",
    },
    Step {
        icon: Icon::Mic,
        title: "Ton, Effekte und Voice-Changer",
        text: "Im Audio-Mixer stellst du Lautstärke, Stummschalten und Mithören ein.\n\nÜber „FX“ öffnest du die Effekte der Spur: Rauschunterdrückung, Equalizer, Kompressor, Hall und Voice-Changer wie Roboter oder Monster. Alles wirkt sofort live.",
    },
    Step {
        icon: Icon::Speaker,
        title: "Aufnehmen und Streamen",
        text: "Unter „Steuerung“ startest du Aufnahme (F9) und Stream (F10).\n\nIn den Einstellungen trägst du den Stream-Server ein: RTMP, SRT und weitere. Unter „Weitere Ziele“ streamst du gleichzeitig an mehrere Plattformen.",
    },
    Step {
        icon: Icon::Pattern,
        title: "ON AIR: übersichtlich umschalten",
        text: "Die ON-AIR-Ansicht (Strg+O) zeigt links die Vorschau, rechts das Programm, das gerade gesendet wird.\n\nKlick auf eine Szene legt sie in die Vorschau, Leertaste schaltet sie mit dem gewählten Übergang live. Doppelklick schaltet sofort. Mit F11 gibt es die Ansicht als Vollbild, z. B. auf einem zweiten Bildschirm.",
    },
    Step {
        icon: Icon::Gear,
        title: "Dein Arbeitsplatz",
        text: "Alle Panels lassen sich am Reiter an den linken, rechten, oberen oder unteren Rand ziehen. Unter Ansicht blendest du Panels ein und aus oder setzt das Layout zurück.\n\nOben wechselst du zwischen schwarzem und hellem Design. F1 zeigt alle Tastenkürzel.",
    },
];

pub fn tutorial(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(step) = st.tutorial else { return };
    let step = step.min(STEPS.len() - 1);
    let mut next: Option<Option<usize>> = None;
    // Hintergrund abdunkeln.
    let screen = ctx.content_rect();
    ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("tutorial-dim")))
        .rect_filled(screen, 0.0, egui::Color32::from_black_alpha(if glass::is_light() { 90 } else { 150 }));
    super::dialogs::glass_window("Einführung").order(egui::Order::Foreground).show(ctx, |ui| {
        ui.set_width(520.0);
        let st_ = &STEPS[step];
        ui.horizontal(|ui| {
            icons::show(ui, st_.icon, 28.0, glass::accent());
            ui.add_space(6.0);
            ui.label(RichText::new(st_.title).size(19.0).strong());
        });
        ui.add_space(8.0);
        ui.label(RichText::new(st_.text).size(13.5));
        ui.add_space(14.0);
        // Fortschritt
        ui.horizontal(|ui| {
            for i in 0..STEPS.len() {
                let (r, _) = ui.allocate_exact_size(Vec2::new(if i == step { 22.0 } else { 8.0 }, 8.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 4.0, if i == step { glass::accent() } else { glass::fg(40) });
            }
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if step > 0 && glass::button(ui, &st.tex, "Zurück", None, false, 90.0).clicked() {
                next = Some(Some(step - 1));
            }
            let last = step + 1 == STEPS.len();
            if glass::button(ui, &st.tex, if last { "Los geht's" } else { "Weiter" }, Some(glass::accent()), true, 110.0).clicked() {
                next = Some(if last { None } else { Some(step + 1) });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if glass::button(ui, &st.tex, "Ich weiß, was ich tue", None, false, 0.0).clicked() {
                    next = Some(None);
                }
            });
        });
        ui.add_space(8.0);
        ui.checkbox(&mut st.tutorial_never, "Nicht mehr beim Start anzeigen");
    });
    let keys = ctx.input(|i| (i.key_pressed(egui::Key::ArrowRight), i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::Escape)));
    if keys.0 && step + 1 < STEPS.len() {
        next = Some(Some(step + 1));
    }
    if keys.1 && step > 0 {
        next = Some(Some(step - 1));
    }
    if keys.2 {
        next = Some(None);
    }
    if let Some(n) = next {
        st.tutorial = n;
        if n.is_none() {
            let mut p = s.project.write();
            if p.settings.hide_tutorial != st.tutorial_never {
                p.settings.hide_tutorial = st.tutorial_never;
                drop(p);
                s.touch();
            }
        }
    }
}

pub fn shortcuts(ctx: &egui::Context, st: &mut UiState) {
    if !st.show_keys {
        return;
    }
    let mut open = true;
    super::dialogs::glass_window("Tastenkürzel").order(egui::Order::Foreground).show(ctx, |ui| {
        ui.set_width(560.0);
        egui::ScrollArea::vertical().max_height(560.0).show(ui, |ui| {
            let mut groups: Vec<&str> = vec![];
            for a in crate::hotkeys::all_actions() {
                if !groups.contains(&a.group()) {
                    groups.push(a.group());
                }
            }
            for g in groups {
                glass::section_label(ui, g);
                egui::Grid::new(g).num_columns(2).spacing([18.0, 5.0]).show(ui, |ui| {
                    for a in crate::hotkeys::all_actions().into_iter().filter(|a| a.group() == g) {
                        let k = st.key_label(a);
                        if k.is_empty() {
                            continue;
                        }
                        ui.label(RichText::new(k).monospace().strong());
                        ui.label(a.label());
                        ui.end_row();
                    }
                    if g == "Quellen bearbeiten" {
                        ui.label(RichText::new("Pfeiltasten").monospace().strong());
                        ui.label("Quelle um 1 px verschieben (mit Umschalt 10 px)");
                        ui.end_row();
                        ui.label(RichText::new("Umschalt + Ziehen").monospace().strong());
                        ui.label("Seitenverhältnis frei ändern");
                        ui.end_row();
                        ui.label(RichText::new("Alt + Ziehen").monospace().strong());
                        ui.label("Ohne Einrasten verschieben");
                        ui.end_row();
                        ui.label(RichText::new("Strg + Klick").monospace().strong());
                        ui.label("Einzelne Quelle in einer Gruppe auswählen");
                        ui.end_row();
                    }
                    if g == "Ansicht" {
                        ui.label(RichText::new("Strg + Mausrad").monospace().strong());
                        ui.label("In die Vorschau zoomen (nur für dich)");
                        ui.end_row();
                        ui.label(RichText::new("Leertaste + Ziehen").monospace().strong());
                        ui.label("Ausschnitt verschieben");
                        ui.end_row();
                    }
                });
                ui.add_space(8.0);
            }
            ui.label(RichText::new("Belegung ändern: Datei → Einstellungen → Hotkeys").size(11.0).color(glass::dim()));
        });
        if glass::button(ui, &st.tex, "Schließen", None, false, 100.0).clicked() {
            open = false;
        }
    });
    if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        st.show_keys = false;
    }
}
