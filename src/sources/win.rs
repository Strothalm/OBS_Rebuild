//! Windows-Quellen: Bildschirm, Fenster und Spiele über Windows Graphics Capture,
//! Kameras und Capture-Sticks über Media Foundation, Webseiten über ein Edge-App-Fenster.

use super::Choice;
use crate::model::{BrowserCfg, GameCfg, SourceKind};
use crate::shared::SourceSlot;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings,
    SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

type BoxErr = Box<dyn std::error::Error + Send + Sync>;
type Stop = Box<dyn FnOnce() + Send>;

/// Was der Aufnahme-Handler mitbekommt.
#[derive(Clone)]
struct Flags {
    slot: Arc<SourceSlot>,
    /// Fenster, dessen Titelleiste und Rahmen abgeschnitten werden sollen.
    client_of: Option<usize>,
}

struct Grabber {
    f: Flags,
    scratch: Vec<u8>,
    crop: [u32; 4],
    frames: u64,
}

/// Abstände des Fensterinhalts (Clientbereich) zum sichtbaren Fensterrahmen: links, oben, rechts, unten.
fn client_crop(hwnd: usize) -> Option<[u32; 4]> {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
    let h = hwnd as windows_sys::Win32::Foundation::HWND;
    unsafe {
        let mut frame = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut frame as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32) != 0 {
            return None;
        }
        let mut cr = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if GetClientRect(h, &mut cr) == 0 {
            return None;
        }
        let mut origin = POINT { x: 0, y: 0 };
        if ClientToScreen(h, &mut origin) == 0 {
            return None;
        }
        let l = (origin.x - frame.left).max(0) as u32;
        let t = (origin.y - frame.top).max(0) as u32;
        let r = (frame.right - (origin.x + cr.right)).max(0) as u32;
        let b = (frame.bottom - (origin.y + cr.bottom)).max(0) as u32;
        Some([l, t, r, b])
    }
}

impl GraphicsCaptureApiHandler for Grabber {
    type Flags = Flags;
    type Error = BoxErr;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self { f: ctx.flags, scratch: Vec::new(), crop: [0; 4], frames: 0 })
    }

    fn on_frame_arrived(&mut self, frame: &mut Frame, _ctl: InternalCaptureControl) -> Result<(), Self::Error> {
        let (w, h) = (frame.width(), frame.height());
        if let Some(hwnd) = self.f.client_of {
            // Rahmen nicht bei jedem Bild neu abfragen.
            if self.frames % 30 == 0 {
                self.crop = client_crop(hwnd).unwrap_or([0; 4]);
            }
        }
        self.frames += 1;
        let fb = frame.buffer()?;
        let data = fb.as_nopadding_buffer(&mut self.scratch);
        let [l, t, r, b] = self.crop;
        if l + r + 2 < w && t + b + 2 < h && (l | t | r | b) != 0 {
            let (cw, ch) = (w - l - r, h - t - b);
            self.f.slot.put_with(cw, ch, false, |dst| {
                dst.clear();
                dst.reserve((cw * ch * 4) as usize);
                for y in t..t + ch {
                    let s = ((y * w + l) * 4) as usize;
                    dst.extend_from_slice(&data[s..s + (cw * 4) as usize]);
                }
            });
        } else {
            self.f.slot.put_with(w, h, false, |dst| {
                dst.clear();
                dst.extend_from_slice(data);
            });
        }
        if !self.f.slot.status.lock().is_empty() {
            self.f.slot.set_status("");
        }
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        self.f.slot.set_status("Quelle wurde geschlossen");
        Ok(())
    }
}

fn settings<T>(item: T, flags: Flags, cursor: bool) -> Settings<Flags, T>
where
    T: TryInto<windows_capture::settings::GraphicsCaptureItemType>,
{
    Settings::new(
        item,
        if cursor { CursorCaptureSettings::WithCursor } else { CursorCaptureSettings::WithoutCursor },
        DrawBorderSettings::WithoutBorder,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Custom(Duration::from_millis(15)),
        DirtyRegionSettings::Default,
        ColorFormat::Rgba8,
        flags,
    )
}

fn stopper(ctl: CaptureControl<Grabber, BoxErr>) -> Stop {
    Box::new(move || {
        let _ = ctl.stop();
    })
}

fn capture_window(win: Window, slot: &Arc<SourceSlot>, cursor: bool, client: bool) -> Result<Stop, String> {
    let flags = Flags { slot: slot.clone(), client_of: client.then_some(win.as_raw_hwnd() as usize) };
    Grabber::start_free_threaded(settings(win, flags, cursor)).map(stopper).map_err(|e| e.to_string())
}

pub fn start_monitor(index: usize, cursor: bool, slot: Arc<SourceSlot>) -> Option<Stop> {
    let monitor = match Monitor::from_index(index.max(1)) {
        Ok(m) => m,
        Err(e) => {
            slot.set_status(format!("Bildschirm {index} nicht gefunden: {e}"));
            return None;
        }
    };
    slot.set_status("Startet …");
    match Grabber::start_free_threaded(settings(monitor, Flags { slot: slot.clone(), client_of: None }, cursor)) {
        Ok(ctl) => Some(stopper(ctl)),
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

fn hwnd_alive(hwnd: usize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow};
    let h = hwnd as windows_sys::Win32::Foundation::HWND;
    unsafe { IsWindow(h) != 0 && IsIconic(h) == 0 }
}

/// Gemeinsamer Ablauf für Quellen, deren Fenster erst gesucht werden muss und wechseln kann.
/// `pick` liefert das gewünschte Fenster (oder `None`); bei Wechsel wird neu aufgenommen.
fn follow_window(
    slot: Arc<SourceSlot>,
    cursor: bool,
    client: bool,
    waiting: String,
    mut pick: impl FnMut(Option<usize>) -> Option<Window> + Send + 'static,
) -> Stop {
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let current: Arc<Mutex<Option<(usize, Stop)>>> = Arc::new(Mutex::new(None));
    let cur2 = current.clone();
    std::thread::spawn(move || {
        while !stop2.load(Ordering::Relaxed) {
            // Fenster weg oder minimiert: Aufnahme beenden.
            let cur_hwnd = cur2.lock().as_ref().map(|c| c.0);
            if let Some(h) = cur_hwnd {
                if !hwnd_alive(h) {
                    if let Some((_, s)) = cur2.lock().take() {
                        s();
                    }
                    slot.put(2, 2, vec![0; 16], true);
                }
            }
            let cur_hwnd = cur2.lock().as_ref().map(|c| c.0);
            match pick(cur_hwnd) {
                Some(win) => {
                    let h = win.as_raw_hwnd() as usize;
                    if Some(h) != cur_hwnd && hwnd_alive(h) {
                        if let Some((_, s)) = cur2.lock().take() {
                            s();
                        }
                        match capture_window(win, &slot, cursor, client) {
                            Ok(s) => *cur2.lock() = Some((h, s)),
                            Err(e) => slot.set_status(format!("Aufnahme fehlgeschlagen: {e}")),
                        }
                    }
                }
                None => {
                    if cur2.lock().is_none() {
                        slot.set_status(waiting.clone());
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(1000));
        }
        if let Some((_, s)) = cur2.lock().take() {
            s();
        }
    });
    Box::new(move || {
        stop.store(true, Ordering::Relaxed);
        if let Some((_, s)) = current.lock().take() {
            s();
        }
    })
}

pub fn start_window(title: String, process: String, cursor: bool, client: bool, slot: Arc<SourceSlot>) -> Option<Stop> {
    let waiting = format!("Warte auf Fenster „{title}“");
    Some(follow_window(slot, cursor, client, waiting, move |cur| {
        // Läuft schon: dabei bleiben.
        if let Some(h) = cur {
            return Some(Window::from_raw_hwnd(h as *mut _));
        }
        find_window(&title, &process)
    }))
}

/// Ist das Vordergrundfenster eine Vollbild-Anwendung (deckt seinen Bildschirm ganz ab)?
fn fullscreen_foreground() -> Option<Window> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowRect};
    unsafe {
        let h = GetForegroundWindow();
        if h.is_null() {
            return None;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(h, cls.as_mut_ptr(), cls.len() as i32);
        let class = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
        // Desktop und Taskleiste sind kein Spiel.
        if ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&class.as_str()) {
            return None;
        }
        let win = Window::from_raw_hwnd(h);
        if win.process_id().ok() == Some(std::process::id()) {
            return None;
        }
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if GetWindowRect(h, &mut r) == 0 {
            return None;
        }
        let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return None;
        }
        let m = mi.rcMonitor;
        (r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom).then_some(win)
    }
}

/// Spielaufnahme: beliebige Vollbild-Anwendung (die zuletzt erkannte bleibt) oder ein bestimmtes Fenster.
pub fn start_game(cfg: GameCfg, slot: Arc<SourceSlot>) -> Option<Stop> {
    match cfg.window.clone() {
        Some((title, process)) => start_window(title, process, cfg.cursor, cfg.client_area, slot),
        None => Some(follow_window(slot, cfg.cursor, false, "Warte auf ein Spiel im Vollbild …".into(), move |cur| {
            match fullscreen_foreground() {
                Some(w) => Some(w),
                None => cur.map(|h| Window::from_raw_hwnd(h as *mut _)),
            }
        })),
    }
}

// ---------------------------------------------------------------- Browser

fn edge_path() -> Option<std::path::PathBuf> {
    let mut c = vec![];
    for var in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Ok(p) = std::env::var(var) {
            c.push(std::path::Path::new(&p).join("Microsoft\\Edge\\Application\\msedge.exe"));
        }
    }
    c.into_iter().find(|p| p.exists())
}

/// Webseite als Quelle: Edge im App-Modus mit eigenem Profil, das Fenster wird aufgenommen.
pub fn start_browser(cfg: BrowserCfg, slot: Arc<SourceSlot>) -> Option<Stop> {
    let Some(edge) = edge_path() else {
        slot.set_status("Microsoft Edge nicht gefunden (wird für die Browserquelle gebraucht)");
        return None;
    };
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    std::thread::spawn(move || {
        let profile = std::env::temp_dir().join(format!("mlgrt-browser-{}", cfg.uid));
        let mut child: Option<std::process::Child> = None;
        let mut cap: Option<(usize, Stop)> = None;
        let mut was_active = false;
        let mut launched = Instant::now();
        let kill = |child: &mut Option<std::process::Child>, cap: &mut Option<(usize, Stop)>| {
            if let Some((_, s)) = cap.take() {
                s();
            }
            if let Some(mut c) = child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        };
        while !stop2.load(Ordering::Relaxed) {
            let shown = super::media::is_shown(cfg.uid);
            let active = super::media::is_active(cfg.uid);
            if cfg.shutdown_when_hidden && !shown {
                if child.is_some() {
                    kill(&mut child, &mut cap);
                    slot.put(2, 2, vec![0; 16], true);
                }
            } else if cfg.refresh_on_active && active && !was_active && child.is_some() {
                // Neu laden: Browser neu starten.
                kill(&mut child, &mut cap);
            }
            was_active = active;
            let need = !(cfg.shutdown_when_hidden && !shown);
            let dead = child.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_some());
            if dead {
                kill(&mut child, &mut cap);
            }
            if need && child.is_none() {
                let url = if cfg.url.contains("://") { cfg.url.clone() } else { format!("file:///{}", cfg.url.replace('\\', "/")) };
                let pos = if cfg.offscreen { "-32000,-32000" } else { "40,40" };
                let mut c = std::process::Command::new(&edge);
                c.arg(format!("--app={url}"))
                    .arg(format!("--user-data-dir={}", profile.display()))
                    .arg(format!("--window-size={},{}", cfg.width.max(64), cfg.height.max(64) + 32))
                    .arg(format!("--window-position={pos}"))
                    .args([
                        "--no-first-run",
                        "--no-default-browser-check",
                        "--new-window",
                        "--hide-scrollbars",
                        "--autoplay-policy=no-user-gesture-required",
                        "--disable-features=Translate",
                    ]);
                match c.spawn() {
                    Ok(ch) => {
                        child = Some(ch);
                        launched = Instant::now();
                        slot.set_status("Browser startet …");
                    }
                    Err(e) => {
                        slot.set_status(format!("Edge startet nicht: {e}"));
                        std::thread::sleep(Duration::from_secs(5));
                    }
                }
            }
            if let (Some(ch), None) = (&child, &cap) {
                let pid = ch.id();
                let win = Window::enumerate()
                    .unwrap_or_default()
                    .into_iter()
                    .find(|w| w.process_id().ok() == Some(pid) && w.title().map(|t| !t.is_empty()).unwrap_or(false));
                if let Some(w) = win {
                    let h = w.as_raw_hwnd() as usize;
                    match capture_window(w, &slot, false, true) {
                        Ok(s) => cap = Some((h, s)),
                        Err(e) => slot.set_status(format!("Browser-Aufnahme fehlgeschlagen: {e}")),
                    }
                } else if launched.elapsed() > Duration::from_secs(20) {
                    slot.set_status("Browserfenster nicht gefunden");
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        kill(&mut child, &mut cap);
    });
    Some(Box::new(move || stop.store(true, Ordering::Relaxed)))
}

// ---------------------------------------------------------------- Kamera / Capture-Stick

pub fn start_webcam(index: u32, name: String, res: Option<(u32, u32)>, fps: u32, slot: Arc<SourceSlot>) -> Option<Stop> {
    use nokhwa::pixel_format::RgbAFormat;
    use nokhwa::utils::{CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution};

    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    slot.set_status("Kamera startet …");
    std::thread::spawn(move || {
        // 1. Versuch: Media Foundation (schnell, ohne ffmpeg). Index u32::MAX = nur über DirectShow bekannt.
        let mut mf_ok = false;
        if index != u32::MAX {
            let (w, h) = res.unwrap_or((1920, 1080));
            let fmt = RequestedFormat::new::<RgbAFormat>(RequestedFormatType::Closest(CameraFormat::new(Resolution::new(w, h), FrameFormat::MJPEG, if fps == 0 { 30 } else { fps })));
            // Index kann sich ändern (Stick umgesteckt): passenden Namen suchen.
            let idx = nokhwa::query(nokhwa::utils::ApiBackend::MediaFoundation)
                .ok()
                .and_then(|l| l.into_iter().find(|c| c.human_name() == name).and_then(|c| if let CameraIndex::Index(i) = c.index() { Some(*i) } else { None }))
                .unwrap_or(index);
            if let Ok(mut cam) = nokhwa::Camera::new(CameraIndex::Index(idx), fmt) {
                if cam.open_stream().is_ok() {
                    slot.set_status("");
                    let mut fails = 0;
                    while !stop2.load(Ordering::Relaxed) {
                        match cam.frame() {
                            Ok(buf) => {
                                fails = 0;
                                mf_ok = true;
                                let r = buf.resolution();
                                if let Ok(img) = buf.decode_image::<RgbAFormat>() {
                                    slot.put(r.width(), r.height(), img.into_raw(), false);
                                }
                            }
                            Err(e) => {
                                fails += 1;
                                slot.set_status(format!("Kamera-Fehler: {e}"));
                                if !mf_ok && fails > 10 {
                                    break; // kommt gar kein Bild: DirectShow versuchen
                                }
                                std::thread::sleep(Duration::from_millis(200));
                            }
                        }
                    }
                    let _ = cam.stop_stream();
                }
            }
        }
        if stop2.load(Ordering::Relaxed) || mf_ok {
            return;
        }
        // 2. Versuch: DirectShow über ffmpeg (wie OBS) – findet auch Geräte, die Media Foundation nicht kennt.
        slot.set_status("Kamera über DirectShow …");
        super::camera::run_ffmpeg_capture(super::camera::dshow_input(&name, res, fps), slot, stop2, name.clone());
    });
    Some(Box::new(move || stop.store(true, Ordering::Relaxed)))
}

/// Auflösungen und Bildraten, die ein Gerät anbietet (Breite, Höhe, fps), größte zuerst.
pub fn webcam_formats(index: u32) -> Vec<(u32, u32, u32)> {
    use nokhwa::pixel_format::RgbAFormat;
    use nokhwa::utils::{CameraIndex, RequestedFormat, RequestedFormatType};
    let Ok(mut cam) = nokhwa::Camera::new(CameraIndex::Index(index), RequestedFormat::new::<RgbAFormat>(RequestedFormatType::None)) else {
        return vec![];
    };
    let mut v: Vec<(u32, u32, u32)> =
        cam.compatible_camera_formats().unwrap_or_default().into_iter().map(|f| (f.resolution().width(), f.resolution().height(), f.frame_rate())).collect();
    v.sort_by(|a, b| (b.0 * b.1, b.2).cmp(&(a.0 * a.1, a.2)));
    v.dedup();
    v
}

pub fn list_monitors() -> Vec<Choice> {
    Monitor::enumerate()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, m)| {
            let name = m.name().unwrap_or_else(|_| format!("Bildschirm {}", i + 1));
            let res = format!("{}×{}", m.width().unwrap_or(0), m.height().unwrap_or(0));
            Choice { label: format!("{} · {name} ({res})", i + 1), kind: SourceKind::Monitor { index: i + 1, cursor: true } }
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
            Some(Choice { label: format!("[{process}] {title}"), kind: SourceKind::Window { title, process, cursor: true, client_area: true } })
        })
        .collect();
    v.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    v
}

pub fn list_webcams() -> Vec<Choice> {
    let mut v: Vec<Choice> = nokhwa::query(nokhwa::utils::ApiBackend::MediaFoundation)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|c| {
            let index = match c.index() {
                nokhwa::utils::CameraIndex::Index(i) => *i,
                _ => return None,
            };
            let name = c.human_name();
            Some(Choice { label: name.clone(), kind: SourceKind::Webcam { index, name, res: None, fps: 0 } })
        })
        .collect();
    // Dazu alle Geräte, die nur DirectShow kennt (viele HDMI-Sticks, OBS Virtual Camera …).
    for name in super::camera::dshow_devices().0 {
        if !v.iter().any(|c| matches!(&c.kind, SourceKind::Webcam { name: n, .. } if *n == name)) {
            v.push(Choice { label: format!("{name}  (DirectShow)"), kind: SourceKind::Webcam { index: u32::MAX, name, res: None, fps: 0 } });
        }
    }
    v
}
