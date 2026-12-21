#![allow(deprecated)] // egui::Id::new ist als veraltet markiert, aber für feste IDs weiterhin richtig.
//! mlgrt-Broadcast – schlankes Studio zum Aufnehmen und Streamen im Liquid-Glass-Look.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod audio;
mod backup;
mod compositor;
mod exchange;
mod feeds;
mod hotkeys;
#[cfg(target_os = "ios")]
mod ios_av;
mod model;
mod net;
mod output;
mod pick;
mod rtmp;
mod shared;
mod sources;
mod storage;
mod ui;
mod vfx;
mod watchdog;

fn main() -> eframe::Result {
    #[cfg(target_os = "ios")]
    ios_av::setup_audio_session();
    let project = storage::load_project();
    let shared = shared::Shared::new(project);
    compositor::spawn(shared.clone());
    audio::spawn(shared.clone());
    let net = net::spawn(shared.clone());
    feeds::spawn(shared.clone());
    watchdog::spawn(shared.clone());

    // Start im kleinen Ladefenster (außer im Vorführmodus für Screenshots).
    let demo = std::env::var("KLARSICHT_DEMO").is_ok();
    let (size, min) = if demo { ([1440.0, 900.0], [980.0, 620.0]) } else { (ui::splash::SIZE, ui::splash::SIZE) };
    let options = eframe::NativeOptions {
        centered: true,
        viewport: egui::ViewportBuilder::default()
            .with_title("mlgrt-Broadcast")
            .with_inner_size(size)
            .with_min_inner_size(min)
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(true),
        ..Default::default()
    };
    eframe::run_native("mlgrt-Broadcast", options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, shared, net)))))
}
