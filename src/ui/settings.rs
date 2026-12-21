//! Einstellungen, aufgebaut wie in OBS: Kategorien links, Inhalt rechts,
//! unten OK / Abbrechen / Übernehmen.

use super::glass;
use super::icons::{self, Icon};
use super::UiState;
use crate::hotkeys::{self, Action, Combo};
use crate::model::{Codec, Encoder, MixerLayout, RateControl, RecFormat, ScaleFilter, Settings, Speed};
use crate::shared::Shared;
use egui::{CornerRadius, RichText, Sense, Vec2};
use parking_lot::Mutex;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Page {
    #[default]
    General,
    Appearance,
    Stream,
    Output,
    Audio,
    Video,
    Hotkeys,
    Accessibility,
    Advanced,
}

const PAGES: [(Page, &str, Icon); 9] = [
    (Page::General, "Allgemein", Icon::Gear),
    (Page::Appearance, "Erscheinungsbild", Icon::Eye),
    (Page::Stream, "Stream", Icon::Antenna),
    (Page::Output, "Ausgabe", Icon::Record),
    (Page::Audio, "Audio", Icon::Speaker),
    (Page::Video, "Video", Icon::Monitor),
    (Page::Hotkeys, "Hotkeys", Icon::Keyboard),
    (Page::Accessibility, "Barrierefreiheit", Icon::Person),
    (Page::Advanced, "Erweitert", Icon::Wrench),
];

pub fn page_by_index(i: usize) -> Page {
    PAGES.get(i).map(|p| p.0).unwrap_or_default()
}

#[derive(Default)]
pub struct SettingsUi {
    pub page: Page,
    pub capture: Option<Action>,
    pub filter: String,
    pub show_key: bool,
    pub probe: Arc<Mutex<Option<Result<Vec<(String, bool)>, String>>>>,
    pub probing: bool,
}

/// Abschnitt mit Überschrift, wie die grauen Kästen in OBS.
fn section(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    let w = ui.available_width();
    egui::Frame::new().fill(glass::fg(7)).stroke(egui::Stroke::new(1.0, glass::fg(14))).corner_radius(10).inner_margin(12.0).show(ui, |ui| {
        ui.set_width(w - 24.0);
        ui.label(RichText::new(title).strong().size(14.0));
        ui.add_space(6.0);
        add(ui);
    });
    ui.add_space(8.0);
}
type Ui = egui::Ui;

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized([210.0, 22.0], egui::Label::new(RichText::new(label).color(glass::dim())).halign(egui::Align::RIGHT));
        ui.add_space(6.0);
        add(ui);
    });
}

fn note(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(216.0);
        ui.label(RichText::new(text).size(11.0).color(glass::dim()));
    });
}

fn res_combo(ui: &mut Ui, id: &str, w: &mut u32, h: &mut u32, allow_same: bool) {
    let label = if allow_same && *w == 0 { "Wie Leinwand".to_string() } else { format!("{w}×{h}") };
    egui::ComboBox::from_id_salt(id).selected_text(label).width(160.0).show_ui(ui, |ui| {
        if allow_same && ui.selectable_label(*w == 0, "Wie Leinwand").clicked() {
            *w = 0;
            *h = 0;
        }
        for (rw, rh, name) in [
            (1280, 720, "HD"),
            (1600, 900, ""),
            (1920, 1080, "Full HD"),
            (2560, 1440, "WQHD"),
            (3840, 2160, "4K"),
            (1080, 1920, "Hochformat (Story/Shorts)"),
            (1080, 1080, "Quadrat"),
        ] {
            let text = if name.is_empty() { format!("{rw}×{rh}") } else { format!("{rw}×{rh}  ({name})") };
            if ui.selectable_label(*w == rw && *h == rh, text).clicked() {
                *w = rw;
                *h = rh;
            }
        }
    });
    if !allow_same || *w != 0 {
        ui.add(egui::DragValue::new(w).range(16..=7680).suffix(" px"));
        ui.label("×");
        ui.add(egui::DragValue::new(h).range(16..=4320).suffix(" px"));
    }
}

fn encoder_combo(ui: &mut Ui, id: &str, e: &mut Encoder, allow_mf: bool) {
    egui::ComboBox::from_id_salt(id).selected_text(e.label()).width(260.0).show_ui(ui, |ui| {
        let mut list = vec![Encoder::Auto, Encoder::Nvenc, Encoder::Amf, Encoder::Qsv, Encoder::X264];
        if allow_mf && cfg!(windows) {
            list.insert(1, Encoder::MediaFoundation);
        }
        for x in list {
            ui.selectable_value(e, x, x.label());
        }
    });
}

fn rate_combo(ui: &mut Ui, id: &str, r: &mut RateControl, allow_cqp: bool) {
    let label = |r: RateControl| match r {
        RateControl::Cbr => "CBR (konstante Bitrate)",
        RateControl::Vbr => "VBR (variable Bitrate)",
        RateControl::Cqp => "Feste Qualität (CQP/CRF)",
    };
    egui::ComboBox::from_id_salt(id).selected_text(label(*r)).width(260.0).show_ui(ui, |ui| {
        for x in [RateControl::Cbr, RateControl::Vbr, RateControl::Cqp] {
            if x == RateControl::Cqp && !allow_cqp {
                continue;
            }
            ui.selectable_value(r, x, label(x));
        }
    });
}

pub fn show(ctx: &egui::Context, s: &Arc<Shared>, st: &mut UiState) {
    let Some(mut set) = st.settings.take() else { return };
    let mut close = false;
    let mut apply = false;
    let mut ui_state = std::mem::take(&mut st.settings_ui);
    let busy = {
        let o = s.outputs.lock();
        o.rec.is_some() || o.stream.is_some()
    };
    let sr = ctx.content_rect();
    // Passt sich an kleine Fenster an, wird aber nie größer als nötig.
    let win_w = (sr.width() - 40.0).clamp(440.0, 1040.0);
    let win_h = (sr.height() - 90.0).clamp(300.0, 700.0);
    let nav_w = if win_w < 720.0 { 136.0 } else { 180.0 };
    egui::Window::new(RichText::new("Einstellungen").strong())
        .collapsible(false)
        .resizable(false)
        // Feste Größe: das Fenster springt beim Wechseln der Kategorie nicht mehr in der Breite.
        .fixed_size([win_w, win_h])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .frame(
            egui::Frame::window(&egui::Style::default())
                .fill(if glass::is_light() { egui::Color32::from_rgb(248, 248, 250) } else { egui::Color32::from_rgb(14, 14, 16) })
                .stroke(egui::Stroke::new(1.0, glass::fg(28)))
                .corner_radius(16)
                .inner_margin(14),
        )
        .show(ctx, |ui| {
            ui.set_width(win_w);
            let total_h = win_h;
            ui.horizontal_top(|ui| {
                // --- Kategorien
                egui::Frame::new().fill(glass::fg(6)).corner_radius(10).inner_margin(6.0).show(ui, |ui| {
                    ui.set_width(nav_w);
                    ui.set_min_height(total_h - 60.0);
                    // Wichtig: senkrecht anordnen (der umgebende Bereich ist waagerecht).
                    ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (page, label, icon) in PAGES {
                        let sel = ui_state.page == page;
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(nav_w, 32.0), Sense::click());
                        let p = ui.painter();
                        if sel {
                            p.rect_filled(r, CornerRadius::same(8), glass::accent());
                        } else if resp.hovered() {
                            p.rect_filled(r, CornerRadius::same(8), glass::fg(16));
                        }
                        let col = if sel { egui::Color32::WHITE } else { glass::text() };
                        icons::paint(p, egui::Rect::from_center_size(r.left_center() + Vec2::new(18.0, 0.0), Vec2::splat(16.0)), icon, col);
                        p.text(r.left_center() + Vec2::new(36.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(if nav_w < 150.0 { 12.0 } else { 13.5 }), col);
                        if resp.clicked() {
                            ui_state.page = page;
                            ui_state.capture = None;
                        }
                    }
                    });
                });
                ui.add_space(8.0);
                // --- Inhalt
                ui.vertical(|ui| {
                    let content_w = win_w - nav_w - 12.0 - 8.0 - 4.0;
                    ui.set_width(content_w);
                    egui::ScrollArea::both().max_height(total_h - 60.0).max_width(content_w).auto_shrink([false, false]).show(ui, |ui| {
                        match ui_state.page {
                            Page::General => {
                                if general(ui, &mut set) {
                                    s.alerts.test_beep();
                                }
                            }
                            Page::Appearance => appearance(ui, &mut set),
                            Page::Stream => stream(ui, &mut set, &mut ui_state),
                            Page::Output => output_page(ui, &mut set, &mut ui_state),
                            Page::Audio => audio(ui, &mut set),
                            Page::Video => video(ui, &mut set, busy),
                            Page::Hotkeys => {
                                let items: Vec<(u64, String)> = s.project.read().scenes.iter().flat_map(|sc| sc.items.iter().map(move |i| (i.id, format!("{} · {}", sc.name, i.name)))).collect();
                                hotkeys_page(ui, &mut set, &mut ui_state, &items)
                            }
                            Page::Accessibility => accessibility(ui, &mut set),
                            Page::Advanced => advanced(ui, &mut set),
                        }
                    });
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if glass::button(ui, &st.tex, "Übernehmen", None, false, 110.0).clicked() {
                        apply = true;
                    }
                    if glass::button(ui, &st.tex, "Abbrechen", None, false, 100.0).clicked() {
                        close = true;
                    }
                    if glass::button(ui, &st.tex, "OK", Some(glass::accent()), true, 90.0).clicked() {
                        apply = true;
                        close = true;
                    }
                });
            });
        });

    // Taste für ein Tastenkürzel aufnehmen.
    if let Some(action) = ui_state.capture {
        let got = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            })
        });
        if let Some((key, m)) = got {
            if key == egui::Key::Escape {
                ui_state.capture = None;
            } else {
                let combo = Combo::new(key.name(), m.command, m.shift, m.alt);
                if let Some(b) = set.hotkeys.iter_mut().find(|b| b.action == action) {
                    b.combo = combo;
                } else {
                    set.hotkeys.push(crate::hotkeys::Binding { action, combo });
                }
                ui_state.capture = None;
            }
        }
    }

    st.settings_ui = ui_state;
    if apply {
        if let Err(e) = apply_settings(s, &set, busy) {
            st.toast(e, true);
        } else if !close {
            st.toast("Einstellungen übernommen", false);
        }
    }
    if !close {
        st.settings = Some(set);
    } else {
        st.settings_ui.capture = None;
    }
}

fn apply_settings(s: &Arc<Shared>, new: &Settings, busy: bool) -> Result<(), String> {
    let mut p = s.project.write();
    let res_changed = p.settings.width != new.width || p.settings.height != new.height;
    let out_changed = p.settings.output_size() != new.output_size() || p.settings.fps != new.fps;
    if busy && (res_changed || out_changed) {
        return Err("Auflösung und Bildrate lassen sich während Aufnahme oder Stream nicht ändern".into());
    }
    if res_changed {
        // Quellen proportional mitskalieren.
        let (sx, sy) = (new.width as f32 / p.settings.width as f32, new.height as f32 / p.settings.height as f32);
        for sc in p.scenes.iter_mut() {
            for it in sc.items.iter_mut() {
                it.x *= sx;
                it.w *= sx;
                it.y *= sy;
                it.h *= sy;
            }
        }
    }
    p.settings = new.clone();
    p.settings.migrate();
    drop(p);
    s.touch();
    Ok(())
}

// ---------------------------------------------------------------- Seiten

fn general(ui: &mut Ui, set: &mut Settings) -> bool {
    let mut test_beep = false;
    let g = &mut set.general;
    section(ui, "Ausgabe", |ui| {
        ui.checkbox(&mut g.confirm_stream_start, "Bestätigungsdialog beim Starten des Streams anzeigen");
        ui.checkbox(&mut g.confirm_stream_stop, "Bestätigungsdialog beim Beenden des Streams anzeigen");
        ui.checkbox(&mut g.confirm_rec_stop, "Bestätigungsdialog beim Beenden der Aufnahme anzeigen");
        ui.checkbox(&mut g.auto_record_with_stream, "Automatisch aufnehmen beim Streamen");
        ui.add_enabled(g.auto_record_with_stream, egui::Checkbox::new(&mut g.stop_record_with_stream, "Aufnahme mit dem Stream beenden"));
    });
    section(ui, "Quellenausrichtung", |ui| {
        ui.checkbox(&mut g.snap, "Aktivieren");
        ui.add_enabled_ui(g.snap, |ui| {
            row(ui, "Ausrichtungsempfindlichkeit", |ui| {
                ui.add(egui::DragValue::new(&mut g.snap_px).range(1.0..=50.0).speed(0.2).suffix(" px"));
            });
            ui.checkbox(&mut g.snap_edges, "Quellen am Bildschirmrand ausrichten");
            ui.checkbox(&mut g.snap_sources, "Quellen an anderen Quellen ausrichten");
            ui.checkbox(&mut g.snap_center, "Quellen an der Mitte ausrichten");
        });
    });
    section(ui, "Sicherheit für lange Einsätze", |ui| {
        let sf = &mut set.safety;
        row(ui, "Signalausfall nach", |ui| {
            ui.add(egui::Slider::new(&mut sf.signal_timeout_sec, 1.0..=10.0).step_by(0.5).suffix(" s"));
        });
        note(ui, "Dann wird auf die Fehlerscreen-Szene geschaltet (Rechtsklick auf eine Szene → „Als technischen Fehlerscreen verwenden“).");
        ui.checkbox(&mut sf.auto_return, "Zurückschalten, sobald das Signal wieder da ist");
        ui.checkbox(&mut sf.stream_reconnect, "Abgebrochenen Stream automatisch neu starten");
        row(ui, "Aufnahmen aufteilen alle", |ui| {
            ui.add(egui::DragValue::new(&mut sf.split_minutes).range(0..=240).suffix(" Min."));
            ui.label(RichText::new("0 = nicht aufteilen").size(11.0).color(glass::dim()));
        });
        row(ui, "Speicher-Warnung unter", |ui| {
            ui.add(egui::DragValue::new(&mut sf.disk_warn_gb).range(1..=500).suffix(" GB"));
        });
        ui.checkbox(&mut sf.warn_performance, "Warnen bei Überlastung und Akkubetrieb");
        ui.checkbox(&mut sf.warn_sounds, "Warntöne abspielen");
        row(ui, "Lautstärke der Warntöne", |ui| {
            ui.add(egui::Slider::new(&mut sf.warn_volume, 0.05..=1.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
            if ui.button("Test").clicked() {
                test_beep = true;
            }
        });
        note(ui, "Warntöne kommen über den Standard-Lautsprecher, unabhängig von stummgeschalteten Spuren im Mixer.");
    });
    section(ui, "Start", |ui| {
        ui.checkbox(&mut set.ask_role, "Bei jedem Start fragen, wofür dieser Laptop ist (Superquelle / Empfänger)");
        let mut show = !set.hide_tutorial;
        if ui.checkbox(&mut show, "Einführung beim Start anzeigen").changed() {
            set.hide_tutorial = !show;
        }
    });
    test_beep
}

fn appearance(ui: &mut Ui, set: &mut Settings) {
    section(ui, "Design", |ui| {
        row(ui, "Farbschema", |ui| {
            ui.radio_value(&mut set.light, false, "Schwarz (Standard)");
            ui.radio_value(&mut set.light, true, "Hell");
        });
        row(ui, "Größe der Oberfläche", |ui| {
            ui.add(egui::Slider::new(&mut set.look.ui_scale, 0.75..=1.75).step_by(0.05).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
        });
        row(ui, "Audio-Mixer", |ui| {
            ui.radio_value(&mut set.look.mixer, MixerLayout::Vertical, "Senkrecht (Pegel nach oben)");
            ui.radio_value(&mut set.look.mixer, MixerLayout::Horizontal, "Waagerecht");
        });
        ui.checkbox(&mut set.look.show_ram, "Arbeitsspeicher oben rechts anzeigen");
    });
}

fn stream(ui: &mut Ui, set: &mut Settings, us: &mut SettingsUi) {
    section(ui, "Dienst", |ui| {
        row(ui, "Vorlage", |ui| {
            for (name, url) in [
                ("Twitch", "rtmp://live.twitch.tv/app"),
                ("YouTube", "rtmp://a.rtmp.youtube.com/live2"),
                ("Kick", "rtmps://fa723fc1b171.global-contribute.live-video.net/app"),
                ("Facebook", "rtmps://live-api-s.facebook.com:443/rtmp"),
                ("Instagram", "rtmps://live-upload.instagram.com:443/rtmp/"),
                ("TikTok", "rtmp://push.tiktokcdn.com/live/"),
            ] {
                if ui.selectable_label(set.stream_server == url, name).clicked() {
                    set.stream_server = url.into();
                }
            }
        });
        row(ui, "Server", |ui| {
            ui.add(egui::TextEdit::singleline(&mut set.stream_server).desired_width(420.0));
        });
        row(ui, "Streamschlüssel", |ui| {
            ui.add(egui::TextEdit::singleline(&mut set.stream_key).password(!us.show_key).desired_width(330.0));
            ui.toggle_value(&mut us.show_key, "Anzeigen");
        });
        note(ui, "Unterstützt: RTMP, RTMPS, SRT, RIST, UDP und WHIP (http/https, braucht ffmpeg 7.1+).");
        note(ui, "Instagram: Server und Schlüssel stehen in Instagram unter „Live“ → „Streaming-Software“ (Live Producer).");
        row(ui, "Verzögerung", |ui| {
            ui.add(egui::Slider::new(&mut set.out.stream_delay_sec, 0..=60).suffix(" s"));
        });
        note(ui, "Die Zuschauer sehen alles so viele Sekunden später. Gut, um Pannen vor dem Stream abzufangen.");
    });
    section(ui, "Weitere Ziele (Multistream)", |ui| {
        ui.add(
            egui::TextEdit::multiline(&mut set.extra_streams)
                .hint_text("Eine vollständige Adresse pro Zeile, z. B.\nrtmp://server/app/schlüssel\nsrt://server:9000?streamid=…")
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        ui.label(RichText::new("Kodiert wird nur einmal, das Bild geht an alle Ziele gleichzeitig. Fällt ein Ziel aus, laufen die anderen weiter.").size(11.0).color(glass::dim()));
    });
}

fn output_page(ui: &mut Ui, set: &mut Settings, us: &mut SettingsUi) {
    section(ui, "Empfehlung", |ui| {
        ui.label("Für Schul- und Vereinsstreams in Full HD mit 30 Bildern/s:");
        ui.label(RichText::new("• Grafikkarte von NVIDIA: NVENC  •  AMD: AMF  •  Intel: QuickSync  •  ohne: x264").size(12.5));
        ui.label(RichText::new("• Stream: CBR mit 4500–6000 kbit/s, Keyframe alle 2 s  •  Aufnahme: feste Qualität 18–20 oder 15000+ kbit/s").size(12.5));
        ui.label(RichText::new("„Automatisch“ prüft beim Start, welcher Encoder auf diesem PC läuft, und nimmt den schnellsten.").size(11.0).color(glass::dim()));
        ui.horizontal(|ui| {
            if ui.button("Verfügbare Encoder prüfen").clicked() && !us.probing {
                us.probing = true;
                *us.probe.lock() = None;
                let cfg = set.clone();
                let slot = us.probe.clone();
                std::thread::spawn(move || *slot.lock() = Some(crate::output::probe_encoders(&cfg)));
            }
            match us.probe.lock().as_ref() {
                None if us.probing => {
                    ui.spinner();
                    ui.label("prüfe …");
                }
                Some(Ok(list)) => {
                    us.probing = false;
                    for (name, ok) in list {
                        ui.label(RichText::new(format!("{} {name}", if *ok { "✓" } else { "–" })).color(if *ok { glass::OK } else { glass::dim() }));
                    }
                }
                Some(Err(e)) => {
                    us.probing = false;
                    ui.label(RichText::new(e).color(glass::WARN));
                }
                None => {}
            }
        });
    });
    let o = &mut set.out;
    section(ui, "Streaming", |ui| {
        row(ui, "Video-Encoder", |ui| encoder_combo(ui, "s-enc", &mut o.stream_encoder, false));
        row(ui, "Codec", |ui| {
            ui.radio_value(&mut set.codec, Codec::H264, "H.264 (für alle Plattformen)");
            ui.radio_value(&mut set.codec, Codec::Hevc, "HEVC");
        });
        row(ui, "Ratenkontrolle", |ui| rate_combo(ui, "s-rate", &mut o.stream_rate, false));
        row(ui, "Bitrate", |ui| {
            ui.add(egui::DragValue::new(&mut set.bitrate_kbps).range(300..=50000).speed(50).suffix(" kbit/s"));
        });
        row(ui, "Keyframe-Intervall", |ui| {
            ui.add(egui::DragValue::new(&mut o.keyint_sec).range(1..=10).suffix(" s"));
        });
        row(ui, "Voreinstellung", |ui| {
            ui.radio_value(&mut o.speed, Speed::Quality, "Qualität");
            ui.radio_value(&mut o.speed, Speed::Balanced, "Ausgewogen");
            ui.radio_value(&mut o.speed, Speed::Performance, "Leistung");
        });
        row(ui, "Audio-Bitrate", |ui| {
            egui::ComboBox::from_id_salt("abr").selected_text(format!("{} kbit/s", o.audio_kbps)).show_ui(ui, |ui| {
                for b in [96, 128, 160, 192, 256, 320] {
                    ui.selectable_value(&mut o.audio_kbps, b, format!("{b} kbit/s"));
                }
            });
        });
    });
    section(ui, "Aufnahme", |ui| {
        row(ui, "Aufnahmepfad", |ui| {
            ui.add(egui::TextEdit::singleline(&mut set.record_dir).desired_width(330.0));
            if ui.button("Durchsuchen").clicked() {
                if let Some(d) = crate::pick::FileDialog::new().pick_folder() {
                    set.record_dir = d.to_string_lossy().to_string();
                }
            }
        });
        row(ui, "Dateiname", |ui| {
            ui.add(egui::TextEdit::singleline(&mut o.filename).desired_width(330.0));
        });
        note(ui, &format!("Beispiel: {}   ·   Platzhalter: %Y %m %d %H %M %S, %SZENE", crate::output::file_name(&o.filename, "Hauptszene")));
        row(ui, "Video-Encoder", |ui| encoder_combo(ui, "r-enc", &mut o.rec_encoder, true));
        let mf = o.rec_encoder == Encoder::MediaFoundation;
        if mf {
            note(ui, "Windows-Hardware nimmt ohne ffmpeg als MP4 auf, mit der Bitrate unten.");
        }
        ui.add_enabled_ui(!mf, |ui| {
            row(ui, "Format", |ui| {
                for (f, label) in [(RecFormat::Mkv, "MKV (sicherste Wahl)"), (RecFormat::Mp4, "MP4"), (RecFormat::Mov, "MOV"), (RecFormat::Flv, "FLV")] {
                    ui.radio_value(&mut o.rec_format, f, label);
                }
            });
            row(ui, "Ratenkontrolle", |ui| rate_combo(ui, "r-rate", &mut o.rec_rate, true));
        });
        if o.rec_rate == RateControl::Cqp && !mf {
            row(ui, "Qualitätsstufe", |ui| {
                ui.add(egui::Slider::new(&mut o.rec_cq, 12..=32));
                ui.label(RichText::new("kleiner = besser, größere Dateien").size(11.0).color(glass::dim()));
            });
        } else {
            row(ui, "Bitrate", |ui| {
                ui.add(egui::DragValue::new(&mut o.rec_bitrate_kbps).range(1000..=200000).speed(100).suffix(" kbit/s"));
            });
        }
    });
    section(ui, "Tonspuren der Aufnahme", |ui| {
        row(ui, "Spuren", |ui| {
            for i in 0..6u8 {
                let mut on = set.out.rec_tracks & (1 << i) != 0;
                if ui.checkbox(&mut on, format!("{}", i + 1)).changed() {
                    if on {
                        set.out.rec_tracks |= 1 << i;
                    } else {
                        set.out.rec_tracks &= !(1 << i);
                    }
                }
            }
        });
        ui.label(RichText::new("Wie in OBS: Jede Spur im Audio-Mixer (⋯ → Erweiterte Audioeigenschaften) wählt, auf welche Spuren sie kommt. So liegen z. B. Mikrofon und Desktop-Audio im Schnitt getrennt vor. Mehrere Spuren: MKV oder MP4 mit ffmpeg.").size(11.0).color(glass::dim()));
    });
    section(ui, "Wiederholungspuffer", |ui| {
        row(ui, "Maximale Zeit", |ui| {
            ui.add(egui::DragValue::new(&mut set.out.replay_s).range(5..=21_600).speed(1).suffix(" s"));
        });
        ui.label(RichText::new("Starten unter „Steuerung“. Mit F8 (Hotkeys) werden die letzten Sekunden als „Wiederholung …mp4“ im Aufnahmeordner gespeichert – z. B. für ein Tor oder einen besonderen Moment. Nutzt dieselbe Qualität wie die Aufnahme.").size(11.0).color(glass::dim()));
    });
}

fn audio(ui: &mut Ui, set: &mut Settings) {
    section(ui, "Allgemein", |ui| {
        row(ui, "Abtastrate", |ui| {
            ui.label("48 kHz (fest, Standard für Video)");
        });
        row(ui, "Kanäle", |ui| {
            ui.label("Stereo");
        });
    });
    section(ui, "Erweitert", |ui| {
        row(ui, "Gerät zum Mithören", |ui| {
            let cur = set.out.monitor_device.clone().unwrap_or_else(|| "Standard".into());
            egui::ComboBox::from_id_salt("mon-dev").selected_text(cur).width(320.0).show_ui(ui, |ui| {
                if ui.selectable_label(set.out.monitor_device.is_none(), "Standard").clicked() {
                    set.out.monitor_device = None;
                }
                for d in crate::audio::list_output_devices() {
                    if ui.selectable_label(set.out.monitor_device.as_deref() == Some(d.as_str()), &d).clicked() {
                        set.out.monitor_device = Some(d);
                    }
                }
            });
        });
        note(ui, "Tipp: Mithören über Kopfhörer, sonst nimmt das Desktop-Audio den Ton ein zweites Mal auf.");
    });
    section(ui, "Spuren", |ui| {
        ui.label(RichText::new("Mikrofone und Systemton fügst du im Audio-Mixer hinzu. Dort wählst du auch das Gerät jeder Spur (Menü mit den drei Punkten).").color(glass::dim()));
    });
}

fn video(ui: &mut Ui, set: &mut Settings, busy: bool) {
    if busy {
        ui.label(RichText::new("Während Aufnahme oder Stream lassen sich Auflösung und Bildrate nicht ändern.").color(glass::WARN));
    }
    ui.add_enabled_ui(!busy, |ui| {
        section(ui, "Video", |ui| {
            row(ui, "Basis-Auflösung (Leinwand)", |ui| res_combo(ui, "base", &mut set.width, &mut set.height, false));
            row(ui, "Ausgabeauflösung (skaliert)", |ui| res_combo(ui, "outres", &mut set.out.out_width, &mut set.out.out_height, true));
            row(ui, "Herunterskalierungsfilter", |ui| {
                egui::ComboBox::from_id_salt("down").selected_text(set.out.downscale.label()).width(220.0).show_ui(ui, |ui| {
                    for f in ScaleFilter::ALL {
                        ui.selectable_value(&mut set.out.downscale, f, f.label());
                    }
                });
            });
            row(ui, "Bilder pro Sekunde", |ui| {
                for f in [24, 25, 30, 48, 50, 60] {
                    ui.radio_value(&mut set.fps, f, f.to_string());
                }
            });
            note(ui, "Die Leinwand ist die Fläche, auf der du baust. Die Ausgabe ist das, was gestreamt und aufgenommen wird.");
        });
    });
}

fn hotkeys_page(ui: &mut Ui, set: &mut Settings, us: &mut SettingsUi, items: &[(u64, String)]) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Suchen").color(glass::dim()));
        ui.add(egui::TextEdit::singleline(&mut us.filter).desired_width(260.0));
        if ui.button("Standard wiederherstellen").clicked() {
            set.hotkeys = hotkeys::defaults();
        }
    });
    ui.label(RichText::new("Auf ein Kürzel klicken und die neue Taste drücken. Esc bricht ab. Mit ✕ wird die Belegung entfernt.").size(11.0).color(glass::dim()));
    ui.add_space(6.0);
    let filter = us.filter.to_lowercase();
    let mut groups: Vec<&str> = vec![];
    for a in hotkeys::all_actions() {
        if !groups.contains(&a.group()) {
            groups.push(a.group());
        }
    }
    for g in groups {
        let actions: Vec<Action> = hotkeys::all_actions().into_iter().filter(|a| a.group() == g && a.label().to_lowercase().contains(&filter)).collect();
        if actions.is_empty() {
            continue;
        }
        section(ui, g, |ui| {
            for a in actions {
                let combo = hotkeys::combo_for(&set.hotkeys, a);
                let dup = !combo.key.is_empty() && set.hotkeys.iter().filter(|b| b.combo == combo).count() > 1;
                ui.horizontal(|ui| {
                    ui.add_sized([300.0, 22.0], egui::Label::new(a.label()).halign(egui::Align::LEFT));
                    let capturing = us.capture == Some(a);
                    let text = if capturing { "Taste drücken …".to_string() } else { combo.label() };
                    let mut rt = RichText::new(text).monospace();
                    if dup {
                        rt = rt.color(glass::WARN);
                    }
                    if ui.add_sized([200.0, 24.0], egui::Button::new(rt).selected(capturing)).clicked() {
                        us.capture = Some(a);
                    }
                    if ui.small_button("✕").on_hover_text("Belegung entfernen").clicked() {
                        if let Some(b) = set.hotkeys.iter_mut().find(|b| b.action == a) {
                            b.combo = Combo::default();
                        }
                    }
                    if dup {
                        ui.label(RichText::new("doppelt belegt").size(11.0).color(glass::WARN));
                    }
                });
            }
        });
    }
    // Je Quelle ein eigenes Kürzel zum Ein-/Ausblenden.
    let list: Vec<&(u64, String)> = items.iter().filter(|(_, n)| n.to_lowercase().contains(&filter)).collect();
    if !list.is_empty() {
        section(ui, "Quellen ein-/ausblenden", |ui| {
            for (id, name) in list {
                let a = Action::ToggleItem(*id);
                let combo = hotkeys::combo_for(&set.hotkeys, a);
                ui.horizontal(|ui| {
                    ui.add_sized([300.0, 22.0], egui::Label::new(name).truncate().halign(egui::Align::LEFT));
                    let capturing = us.capture == Some(a);
                    let text = if capturing { "Taste drücken …".to_string() } else { combo.label() };
                    if ui.add_sized([200.0, 24.0], egui::Button::new(RichText::new(text).monospace()).selected(capturing)).clicked() {
                        us.capture = Some(a);
                    }
                    if ui.small_button("✕").on_hover_text("Belegung entfernen").clicked() {
                        set.hotkeys.retain(|b| b.action != a);
                    }
                });
            }
        });
    }
}

fn accessibility(ui: &mut Ui, set: &mut Settings) {
    section(ui, "Darstellung", |ui| {
        row(ui, "Größe der Oberfläche", |ui| {
            ui.add(egui::Slider::new(&mut set.look.ui_scale, 0.75..=1.75).step_by(0.05).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
        });
        ui.checkbox(&mut set.look.high_contrast, "Hoher Kontrast (kräftigere Ränder und Texte)");
        ui.checkbox(&mut set.look.reduce_motion, "Bewegungen reduzieren (kein Blinken bei ON AIR und REC)");
    });
    section(ui, "Bedienung", |ui| {
        ui.label(RichText::new("Alle Funktionen haben Tastenkürzel (Hotkeys). F1 zeigt die aktuelle Belegung.").color(glass::dim()));
    });
}

fn advanced(ui: &mut Ui, set: &mut Settings) {
    section(ui, "Leistung", |ui| {
        ui.checkbox(&mut set.suspend_hidden, "Quellen nicht sichtbarer Szenen anhalten (spart Arbeitsspeicher und Prozessor)");
        note(ui, "Ausschalten, wenn Kameras beim Szenenwechsel sofort ohne Anlaufzeit da sein sollen.");
    });
    section(ui, "ffmpeg", |ui| {
        row(ui, "Pfad zu ffmpeg", |ui| {
            ui.add(egui::TextEdit::singleline(&mut set.ffmpeg_path).hint_text("automatisch suchen").desired_width(330.0));
            if ui.button("Durchsuchen").clicked() {
                if let Some(f) = crate::pick::FileDialog::new().pick_file() {
                    set.ffmpeg_path = f.to_string_lossy().to_string();
                }
            }
        });
        let found = crate::output::find_ffmpeg(set);
        note(
            ui,
            &match found {
                Some(p) => format!("Gefunden: {}", p.display()),
                None => "Nicht gefunden. Für Streams und ffmpeg-Aufnahmen ffmpeg.exe neben mlgrt-Broadcast.exe legen.".into(),
            },
        );
    });
    section(ui, "Dateien", |ui| {
        let dir = crate::storage::dir();
        row(ui, "Einstellungsordner", |ui| {
            ui.label(RichText::new(dir.display().to_string()).monospace().size(11.5));
            if ui.button("Öffnen").clicked() {
                open_folder(&dir);
            }
        });
        row(ui, "Aufnahmeordner", |ui| {
            if ui.button("Öffnen").clicked() {
                open_folder(std::path::Path::new(&set.record_dir));
            }
        });
    });
}

pub fn open_folder(p: &std::path::Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}
