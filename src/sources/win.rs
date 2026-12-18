//! Windows-Quellen: Bildschirm und Fenster über Windows Graphics Capture,
//! Webcam über Media Foundation.

use super::Choice;
use crate::model::SourceKind;
use crate::shared::SourceSlot;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings,
    SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

type BoxErr = Box<dyn std::error::Error + Send + Sync>;

struct Grabber {
    slot: Arc<SourceSlot>,
    scratch: Vec<u8>,
}

impl GraphicsCaptureApiHandler for Grabber {
    type Flags = Arc<SourceSlot>;
    type Error = BoxErr;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self { slot: ctx.flags, scratch: Vec::new() })
    }

    fn on_frame_arrived(&mut self, frame: &mut Frame, _ctl: InternalCaptureControl) -> Result<(), Self::Error> {
        let (w, h) = (frame.width(), frame.height());
        let fb = frame.buffer()?;
        let data = fb.as_nopadding_buffer(&mut self.scratch);
        self.slot.put_with(w, h, false, |dst| {
            dst.clear();
            dst.extend_from_slice(data);
        });
        if !self.slot.status.lock().is_empty() {
            self.slot.set_status("");
        }
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        self.slot.set_status("Quelle wurde geschlossen");
        Ok(())
    }
}

fn settings<T>(item: T, slot: Arc<SourceSlot>) -> Settings<Arc<SourceSlot>, T>
where
    T: TryInto<windows_capture::settings::GraphicsCaptureItemType>,
{
    Settings::new(
        item,
        CursorCaptureSettings::WithCursor,
        DrawBorderSettings::WithoutBorder,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Custom(Duration::from_millis(15)),
        DirtyRegionSettings::Default,
        ColorFormat::Rgba8,
        slot,
    )
}

pub fn start_monitor(index: usize, slot: Arc<SourceSlot>) -> Option<Box<dyn FnOnce() + Send>> {
    let monitor = match Monitor::from_index(index.max(1)) {
        Ok(m) => m,
        Err(e) => {
            slot.set_status(format!("Bildschirm {index} nicht gefunden: {e}"));
            return None;
        }
    };
    slot.set_status("Startet …");
    match Grabber::start_free_threaded(settings(monitor, slot.clone())) {
        Ok(ctl) => Some(Box::new(move || {
            let _ = ctl.stop();
        })),
        Err(e) => {
            slot.set_status(format!("Aufnahme fehlgeschlagen: {e}"));
            None
        }
    }
}

fn find_window(title: &str, process: &str) -> Option<Window> {
    if let Ok(w) = Window::from_name(title) {
        return Some(w);
    }
    let all = Window::enumerate().ok()?;
    all.into_iter().find(|w| !process.is_empty() && w.process_name().map(|p| p == process).unwrap_or(false))
}

pub fn start_window(title: String, process: String, slot: Arc<SourceSlot>) -> Option<Box<dyn FnOnce() + Send>> {
    // Fenster können später erscheinen: im Hintergrund weiter suchen.
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let handle: Arc<parking_lot::Mutex<Option<Box<dyn FnOnce() + Send>>>> = Arc::new(parking_lot::Mutex::new(None));
    let h2 = handle.clone();
    std::thread::spawn(move || {
        while !stop2.load(Ordering::Relaxed) {
            if let Some(win) = find_window(&title, &process) {
                match Grabber::start_free_threaded(settings(win, slot.clone())) {
                    Ok(ctl) => {
                        *h2.lock() = Some(Box::new(move || {
                            let _ = ctl.stop();
                        }));
                        return;
                    }
                    Err(e) => slot.set_status(format!("Aufnahme fehlgeschlagen: {e}")),
                }
            } else {
                slot.set_status(format!("Warte auf Fenster „{title}“"));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
    Some(Box::new(move || {
        stop.store(true, Ordering::Relaxed);
        if let Some(s) = handle.lock().take() {
            s();
        }
    }))
}

pub fn start_webcam(index: u32, slot: Arc<SourceSlot>) -> Option<Box<dyn FnOnce() + Send>> {
    use nokhwa::pixel_format::RgbAFormat;
    use nokhwa::utils::{CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution};

    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    slot.set_status("Kamera startet …");
    std::thread::spawn(move || {
        let fmt = RequestedFormat::new::<RgbAFormat>(RequestedFormatType::Closest(CameraFormat::new(
            Resolution::new(1280, 720),
            FrameFormat::MJPEG,
            30,
        )));
        let mut cam = match nokhwa::Camera::new(CameraIndex::Index(index), fmt) {
            Ok(c) => c,
            Err(e) => {
                slot.set_status(format!("Kamera nicht verfügbar: {e}"));
                return;
            }
        };
        if let Err(e) = cam.open_stream() {
            slot.set_status(format!("Kamera lässt sich nicht öffnen: {e}"));
            return;
        }
        slot.set_status("");
        while !stop2.load(Ordering::Relaxed) {
            match cam.frame() {
                Ok(buf) => {
                    let res = buf.resolution();
                    if let Ok(img) = buf.decode_image::<RgbAFormat>() {
                        slot.put(res.width(), res.height(), img.into_raw(), false);
                    }
                }
                Err(e) => {
                    slot.set_status(format!("Kamera-Fehler: {e}"));
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        }
        let _ = cam.stop_stream();
    });
    Some(Box::new(move || stop.store(true, Ordering::Relaxed)))
}

pub fn list_monitors() -> Vec<Choice> {
    Monitor::enumerate()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, m)| {
            let name = m.name().unwrap_or_else(|_| format!("Bildschirm {}", i + 1));
            let res = format!("{}×{}", m.width().unwrap_or(0), m.height().unwrap_or(0));
            Choice { label: format!("{} · {name} ({res})", i + 1), kind: SourceKind::Monitor { index: i + 1 } }
        })
        .collect()
}

pub fn list_windows() -> Vec<Choice> {
    let mut v: Vec<Choice> = Window::enumerate()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|w| {
            let title = w.title().ok()?;
            if title.trim().is_empty() {
                return None;
            }
            let process = w.process_name().unwrap_or_default();
            Some(Choice { label: format!("[{process}] {title}"), kind: SourceKind::Window { title, process } })
        })
        .collect();
    v.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    v
}

pub fn list_webcams() -> Vec<Choice> {
    nokhwa::query(nokhwa::utils::ApiBackend::MediaFoundation)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|c| {
            let index = match c.index() {
                nokhwa::utils::CameraIndex::Index(i) => *i,
                _ => return None,
            };
            let name = c.human_name();
            Some(Choice { label: name.clone(), kind: SourceKind::Webcam { index, name } })
        })
        .collect()
}
