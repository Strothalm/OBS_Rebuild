//! iPadOS: Kamera (AVFoundation), Audio-Sitzung und Aufnahme mit dem Hardware-Encoder (AVAssetWriter).
//!
//! Alle Objective-C-Konstanten werden zur Laufzeit per `dlsym` geholt: so startet die App auch auf
//! iPadOS 15/16, obwohl z. B. externe USB-C-Kameras (Capture-Sticks) erst ab iPadOS 17 gehen.

#![allow(non_upper_case_globals, clippy::missing_safety_doc)]

use crate::output::{Sink, SinkStatus, StatusRef};
use crate::shared::SourceSlot;
use crossbeam_channel::{bounded, Sender, TrySendError};
use objc2::encode::{Encode, Encoding};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, Bool, NSObject};
use objc2::{class, define_class, msg_send, AllocAnyThread, DefinedClass};
use objc2_foundation::NSString;
use std::ffi::{c_char, c_void, CString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[link(name = "AVFoundation", kind = "framework")]
#[link(name = "CoreMedia", kind = "framework")]
#[link(name = "CoreVideo", kind = "framework")]
#[link(name = "CoreFoundation", kind = "framework")]
#[link(name = "UIKit", kind = "framework")]
extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dispatch_queue_create(label: *const c_char, attr: *mut c_void) -> *mut AnyObject;
    fn CFRelease(o: *const c_void);
    fn CMSampleBufferGetImageBuffer(sbuf: *mut c_void) -> *mut c_void;
    fn CVPixelBufferLockBaseAddress(pb: *mut c_void, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(pb: *mut c_void, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddress(pb: *mut c_void) -> *mut u8;
    fn CVPixelBufferGetBytesPerRow(pb: *mut c_void) -> usize;
    fn CVPixelBufferGetWidth(pb: *mut c_void) -> usize;
    fn CVPixelBufferGetHeight(pb: *mut c_void) -> usize;
    fn CVPixelBufferPoolCreatePixelBuffer(alloc: *const c_void, pool: *mut c_void, out: *mut *mut c_void) -> i32;
    fn CVPixelBufferCreate(alloc: *const c_void, w: usize, h: usize, fmt: u32, attrs: *const c_void, out: *mut *mut c_void) -> i32;
    fn CMVideoFormatDescriptionGetDimensions(desc: *mut c_void) -> CMVideoDimensions;
    fn CMAudioFormatDescriptionCreate(
        alloc: *const c_void,
        asbd: *const Asbd,
        layout_size: usize,
        layout: *const c_void,
        cookie_size: usize,
        cookie: *const c_void,
        ext: *const c_void,
        out: *mut *mut c_void,
    ) -> i32;
    fn CMBlockBufferCreateWithMemoryBlock(
        alloc: *const c_void,
        mem: *mut c_void,
        len: usize,
        block_alloc: *const c_void,
        custom: *const c_void,
        offset: usize,
        data_len: usize,
        flags: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn CMBlockBufferReplaceDataBytes(src: *const c_void, dst: *mut c_void, offset: usize, len: usize) -> i32;
    fn CMAudioSampleBufferCreateReadyWithPacketDescriptions(
        alloc: *const c_void,
        data: *mut c_void,
        fmt: *mut c_void,
        frames: isize,
        pts: CMTime,
        packets: *const c_void,
        out: *mut *mut c_void,
    ) -> i32;
}

const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
const BGRA: u32 = 0x4247_5241;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CMTime {
    pub value: i64,
    pub timescale: i32,
    pub flags: u32,
    pub epoch: i64,
}
unsafe impl Encode for CMTime {
    const ENCODING: Encoding = Encoding::Struct("?", &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING]);
}
pub(crate) fn cmtime(value: i64, timescale: i32) -> CMTime {
    CMTime { value, timescale, flags: 1, epoch: 0 }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CMVideoDimensions {
    width: i32,
    height: i32,
}

#[repr(C)]
struct Asbd {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}

/// Objective-C-Objekt, das zwischen Threads weitergegeben werden darf (AVFoundation ist dafür ausgelegt).
struct Obj(Retained<AnyObject>);
unsafe impl Send for Obj {}

/// Wert einer NSString-Konstante aus einem Framework, oder `None`, wenn es sie (auf dieser Version) nicht gibt.
pub(crate) fn sym(name: &str) -> Option<&'static AnyObject> {
    let c = CString::new(name).ok()?;
    unsafe {
        let p = dlsym(RTLD_DEFAULT, c.as_ptr()) as *const *const AnyObject;
        if p.is_null() || (*p).is_null() {
            None
        } else {
            Some(&**p)
        }
    }
}

pub(crate) fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn string_of(o: Option<Retained<AnyObject>>) -> String {
    match o {
        Some(o) => {
            let p: *const c_char = unsafe { msg_send![&*o, UTF8String] };
            if p.is_null() {
                String::new()
            } else {
                unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().to_string()
            }
        }
        None => String::new(),
    }
}

pub(crate) fn num_u32(v: u32) -> Retained<AnyObject> {
    unsafe { msg_send![class!(NSNumber), numberWithUnsignedInt: v] }
}
fn num_i64(v: i64) -> Retained<AnyObject> {
    unsafe { msg_send![class!(NSNumber), numberWithLongLong: v] }
}
pub(crate) fn num_f64(v: f64) -> Retained<AnyObject> {
    unsafe { msg_send![class!(NSNumber), numberWithDouble: v] }
}

/// Wörterbuch aus (Schlüsselkonstante, Wert). Fehlende Konstanten werden übersprungen.
pub(crate) fn dict(pairs: &[(&str, &AnyObject)]) -> Retained<AnyObject> {
    unsafe {
        let d: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), new];
        for (k, v) in pairs {
            if let Some(key) = sym(k) {
                let _: () = msg_send![&*d, setObject: *v, forKey: key];
            }
        }
        d
    }
}

fn os_major() -> u32 {
    unsafe {
        let dev: Option<Retained<AnyObject>> = msg_send![class!(UIDevice), currentDevice];
        let v = dev.map(|d| {
            let s: Option<Retained<AnyObject>> = msg_send![&*d, systemVersion];
            string_of(s)
        });
        v.and_then(|v| v.split('.').next().and_then(|m| m.parse().ok())).unwrap_or(15)
    }
}

// ---------------------------------------------------------------- Protokoll

/// Meldungen von eframe/wgpu/winit in `Library/Application Support/mlgrt-Broadcast/ios.log` und auf stderr.
struct FileLog(parking_lot::Mutex<Option<std::fs::File>>);

impl log::Log for FileLog {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info || m.target().starts_with("mlgrt")
    }
    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let line = format!("[{}] {}: {}\n", r.level(), r.target(), r.args());
        eprint!("{line}");
        if let Some(f) = self.0.lock().as_mut() {
            use std::io::Write;
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
    }
    fn flush(&self) {}
}

pub fn install_logger() {
    let path = crate::pick::app_support_dir().join("ios.log");
    let f = std::fs::File::create(path).ok();
    let logger: &'static FileLog = Box::leak(Box::new(FileLog(parking_lot::Mutex::new(f))));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    log::info!("mlgrt-Broadcast {} startet (iPadOS {})", env!("CARGO_PKG_VERSION"), os_major());
}

// ---------------------------------------------------------------- Audio-Sitzung

/// Wiedergabe und Aufnahme gleichzeitig, auch mit Kopfhörern/Bluetooth, ohne andere Apps zu stoppen.
pub fn setup_audio_session() {
    unsafe {
        let Some(sess): Option<Retained<AnyObject>> = msg_send![class!(AVAudioSession), sharedInstance] else { return };
        let Some(cat) = sym("AVAudioSessionCategoryPlayAndRecord") else { return };
        // MixWithOthers | AllowBluetooth | DefaultToSpeaker | AllowBluetoothA2DP
        let opts: usize = 1 | 4 | 8 | 32;
        let mut err: *mut AnyObject = std::ptr::null_mut();
        let _: Bool = msg_send![&*sess, setCategory: cat, withOptions: opts, error: &mut err];
        let _: Bool = msg_send![&*sess, setPreferredSampleRate: 48_000.0f64, error: &mut err];
        let _: Bool = msg_send![&*sess, setActive: Bool::YES, error: &mut err];
    }
}

// ---------------------------------------------------------------- Kameras

pub struct Camera {
    pub id: String,
    pub name: String,
}

fn discovery_devices() -> Vec<Retained<AnyObject>> {
    let mut types = vec!["AVCaptureDeviceTypeBuiltInWideAngleCamera", "AVCaptureDeviceTypeBuiltInUltraWideCamera", "AVCaptureDeviceTypeBuiltInTelephotoCamera"];
    if os_major() >= 17 {
        types.push("AVCaptureDeviceTypeExternal");
        types.push("AVCaptureDeviceTypeContinuityCamera");
    }
    unsafe {
        let arr: Retained<AnyObject> = msg_send![class!(NSMutableArray), new];
        for t in types {
            if let Some(v) = sym(t) {
                let _: () = msg_send![&*arr, addObject: v];
            }
        }
        let Some(video) = sym("AVMediaTypeVideo") else { return vec![] };
        // Position 0 = beliebig (vorne, hinten, extern).
        let ds: Option<Retained<AnyObject>> =
            msg_send![class!(AVCaptureDeviceDiscoverySession), discoverySessionWithDeviceTypes: &*arr, mediaType: video, position: 0isize];
        let Some(ds) = ds else { return vec![] };
        let Some(devs): Option<Retained<AnyObject>> = msg_send![&*ds, devices] else { return vec![] };
        let n: usize = msg_send![&*devs, count];
        (0..n).filter_map(|i| msg_send![&*devs, objectAtIndex: i]).collect()
    }
}

pub fn list_cameras() -> Vec<Camera> {
    discovery_devices()
        .into_iter()
        .map(|d| unsafe {
            let id: Option<Retained<AnyObject>> = msg_send![&*d, uniqueID];
            let name: Option<Retained<AnyObject>> = msg_send![&*d, localizedName];
            let pos: isize = msg_send![&*d, position];
            let mut name = string_of(name);
            match pos {
                1 => name.push_str(" (hinten)"),
                2 => name.push_str(" (vorne)"),
                _ => {}
            }
            Camera { id: string_of(id), name }
        })
        .collect()
}

fn find_device(index: u32, name: &str) -> Option<Retained<AnyObject>> {
    let devs = discovery_devices();
    let cams = list_cameras();
    if let Some(i) = cams.iter().position(|c| !name.is_empty() && c.name == name) {
        return devs.into_iter().nth(i);
    }
    let i = index as usize;
    let n = devs.len();
    devs.into_iter().nth(if i < n { i } else { 0 })
}

/// Auflösungen der Kamera (Breite, Höhe, höchste fps).
pub fn formats(index: u32) -> Vec<(u32, u32, u32)> {
    let Some(dev) = find_device(index, "") else { return vec![] };
    let mut v = vec![];
    unsafe {
        let Some(fmts): Option<Retained<AnyObject>> = msg_send![&*dev, formats] else { return v };
        let n: usize = msg_send![&*fmts, count];
        for i in 0..n {
            let f: Retained<AnyObject> = msg_send![&*fmts, objectAtIndex: i];
            let desc: *mut c_void = msg_send![&*f, formatDescription];
            if desc.is_null() {
                continue;
            }
            let d = CMVideoFormatDescriptionGetDimensions(desc);
            v.push((d.width as u32, d.height as u32, max_fps(&f)));
        }
    }
    v.sort_by(|a, b| (b.0 * b.1, b.2).cmp(&(a.0 * a.1, a.2)));
    v.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    v
}

unsafe fn max_fps(f: &AnyObject) -> u32 {
    let ranges: Option<Retained<AnyObject>> = msg_send![f, videoSupportedFrameRateRanges];
    let Some(ranges) = ranges else { return 30 };
    let n: usize = msg_send![&*ranges, count];
    let mut best = 0.0f64;
    for i in 0..n {
        let r: Retained<AnyObject> = msg_send![&*ranges, objectAtIndex: i];
        let m: f64 = msg_send![&*r, maxFrameRate];
        best = best.max(m);
    }
    best.round() as u32
}

pub struct CamIvars {
    slot: Arc<SourceSlot>,
    stop: Arc<AtomicBool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "MlgrtCameraDelegate"]
    #[ivars = CamIvars]
    struct CamDelegate;

    impl CamDelegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(&self, _out: *mut AnyObject, sbuf: *mut c_void, _conn: *mut AnyObject) {
            let iv = self.ivars();
            if iv.stop.load(Ordering::Relaxed) || sbuf.is_null() {
                return;
            }
            unsafe {
                let pb = CMSampleBufferGetImageBuffer(sbuf);
                if pb.is_null() {
                    return;
                }
                CVPixelBufferLockBaseAddress(pb, 1);
                let base = CVPixelBufferGetBaseAddress(pb);
                let (w, h, stride) = (CVPixelBufferGetWidth(pb), CVPixelBufferGetHeight(pb), CVPixelBufferGetBytesPerRow(pb));
                if !base.is_null() && w > 0 && h > 0 {
                    let src = std::slice::from_raw_parts(base, stride * h);
                    iv.slot.put_with(w as u32, h as u32, false, |buf| {
                        buf.resize(w * h * 4, 255);
                        for y in 0..h {
                            let row = &src[y * stride..y * stride + w * 4];
                            let dst = &mut buf[y * w * 4..(y + 1) * w * 4];
                            for (d, s) in dst.chunks_exact_mut(4).zip(row.chunks_exact(4)) {
                                d[0] = s[2];
                                d[1] = s[1];
                                d[2] = s[0];
                                d[3] = 255;
                            }
                        }
                    });
                }
                CVPixelBufferUnlockBaseAddress(pb, 1);
            }
        }
    }
);

impl CamDelegate {
    fn new(iv: CamIvars) -> Retained<Self> {
        let this = Self::alloc().set_ivars(iv);
        unsafe { msg_send![super(this), init] }
    }
}

type Stop = Box<dyn FnOnce() + Send>;

pub fn start_camera(index: u32, name: String, res: Option<(u32, u32)>, fps: u32, slot: Arc<SourceSlot>) -> Option<Stop> {
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = bounded::<Obj>(1);
    let s2 = stop.clone();
    std::thread::spawn(move || unsafe {
        let Some(dev) = find_device(index, &name) else {
            slot.set_status("Keine Kamera gefunden (USB-C-Capture-Sticks gehen ab iPadOS 17)");
            return;
        };
        let session: Retained<AnyObject> = msg_send![class!(AVCaptureSession), new];
        let _: () = msg_send![&*session, beginConfiguration];
        let mut err: *mut AnyObject = std::ptr::null_mut();
        let input: Option<Retained<AnyObject>> = msg_send![class!(AVCaptureDeviceInput), deviceInputWithDevice: &*dev, error: &mut err];
        let Some(input) = input else {
            slot.set_status("Kamera nicht erlaubt – Einstellungen › mlgrt-Broadcast › Kamera einschalten");
            return;
        };
        let ok: Bool = msg_send![&*session, canAddInput: &*input];
        if !ok.as_bool() {
            slot.set_status("Kamera wird gerade von einer anderen App benutzt");
            return;
        }
        let _: () = msg_send![&*session, addInput: &*input];
        // Gewünschte Auflösung/Bildrate einstellen (sonst die größte bis 1080p).
        let want = res.unwrap_or((1920, 1080));
        let fmts: Option<Retained<AnyObject>> = msg_send![&*dev, formats];
        if let Some(fmts) = fmts {
            let n: usize = msg_send![&*fmts, count];
            let mut best: Option<(Retained<AnyObject>, u32)> = None;
            for i in 0..n {
                let f: Retained<AnyObject> = msg_send![&*fmts, objectAtIndex: i];
                let desc: *mut c_void = msg_send![&*f, formatDescription];
                if desc.is_null() {
                    continue;
                }
                let d = CMVideoFormatDescriptionGetDimensions(desc);
                if (d.width as u32, d.height as u32) == want {
                    let m = max_fps(&f);
                    if best.as_ref().is_none_or(|(_, b)| m > *b && (fps == 0 || *b < fps)) {
                        best = Some((f, m));
                    }
                }
            }
            if let Some((f, m)) = best {
                let locked: Bool = msg_send![&*dev, lockForConfiguration: &mut err];
                if locked.as_bool() {
                    let _: () = msg_send![&*dev, setActiveFormat: &*f];
                    let rate = if fps > 0 { fps.min(m) } else { m.min(60) }.max(1);
                    let dur = cmtime(1, rate as i32);
                    let _: () = msg_send![&*dev, setActiveVideoMinFrameDuration: dur];
                    let _: () = msg_send![&*dev, setActiveVideoMaxFrameDuration: dur];
                    let _: () = msg_send![&*dev, unlockForConfiguration];
                }
            }
        }
        let output: Retained<AnyObject> = msg_send![class!(AVCaptureVideoDataOutput), new];
        let settings = dict(&[("kCVPixelBufferPixelFormatTypeKey", &*num_u32(BGRA))]);
        let _: () = msg_send![&*output, setVideoSettings: &*settings];
        let _: () = msg_send![&*output, setAlwaysDiscardsLateVideoFrames: Bool::YES];
        let delegate = CamDelegate::new(CamIvars { slot: slot.clone(), stop: s2.clone() });
        let q = dispatch_queue_create(c"mlgrt.kamera".as_ptr(), std::ptr::null_mut());
        let _: () = msg_send![&*output, setSampleBufferDelegate: &*delegate, queue: q];
        let ok: Bool = msg_send![&*session, canAddOutput: &*output];
        if !ok.as_bool() {
            slot.set_status("Kamerabild lässt sich nicht abgreifen");
            return;
        }
        let _: () = msg_send![&*session, addOutput: &*output];
        let _: () = msg_send![&*session, commitConfiguration];
        let _: () = msg_send![&*session, startRunning];
        slot.set_status("");
        std::mem::forget(delegate); // lebt so lange wie die Sitzung
        let _ = tx.send(Obj(session));
    });
    Some(Box::new(move || {
        stop.store(true, Ordering::Relaxed);
        if let Ok(Obj(session)) = rx.recv_timeout(Duration::from_secs(5)) {
            unsafe {
                let _: () = msg_send![&*session, stopRunning];
            }
        }
    }))
}

// ---------------------------------------------------------------- Aufnahme (Hardware-Encoder)

enum Msg {
    Video(Vec<u8>, Duration),
    Audio(Vec<f32>),
}

pub struct Recorder {
    tx: Option<Sender<Msg>>,
    status: StatusRef,
    w: u32,
    h: u32,
    t0: Instant,
}

impl Recorder {
    pub fn start(s: &crate::model::Settings, path: PathBuf, status: StatusRef) -> Result<Self, String> {
        let ((w, h), fps, br) = (s.output_size(), s.fps.max(1), s.out.rec_bitrate_kbps.max(500));
        let hevc = matches!(s.codec, crate::model::Codec::Hevc);
        let (tx, rx) = bounded::<Msg>(240);
        let (ready_tx, ready_rx) = bounded::<Result<(), String>>(1);
        let st = status.clone();
        let label = path.to_string_lossy().to_string();
        std::thread::spawn(move || unsafe {
            let _ = std::fs::remove_file(&path);
            let url: Retained<AnyObject> = msg_send![class!(NSURL), fileURLWithPath: &*ns(&label)];
            let Some(ftype) = sym("AVFileTypeMPEG4") else {
                let _ = ready_tx.send(Err("AVFoundation fehlt".into()));
                return;
            };
            let mut err: *mut AnyObject = std::ptr::null_mut();
            let alloc: Allocated<AnyObject> = msg_send![class!(AVAssetWriter), alloc];
            let writer: Option<Retained<AnyObject>> = msg_send![alloc, initWithURL: &*url, fileType: ftype, error: &mut err];
            let Some(writer) = writer else {
                let _ = ready_tx.send(Err("Aufnahmedatei lässt sich nicht anlegen".into()));
                return;
            };
            let codec = sym(if hevc { "AVVideoCodecTypeHEVC" } else { "AVVideoCodecTypeH264" });
            let Some(codec) = codec else {
                let _ = ready_tx.send(Err("Video-Encoder nicht verfügbar".into()));
                return;
            };
            let comp = dict(&[
                ("AVVideoAverageBitRateKey", &*num_i64(br as i64 * 1000)),
                ("AVVideoExpectedSourceFrameRateKey", &*num_u32(fps)),
                ("AVVideoMaxKeyFrameIntervalKey", &*num_u32(fps * 2)),
            ]);
            let vset = dict(&[
                ("AVVideoCodecKey", codec),
                ("AVVideoWidthKey", &*num_u32(w)),
                ("AVVideoHeightKey", &*num_u32(h)),
                ("AVVideoCompressionPropertiesKey", &*comp),
            ]);
            let (Some(vide), Some(soun)) = (sym("AVMediaTypeVideo"), sym("AVMediaTypeAudio")) else { return };
            let vin: Retained<AnyObject> = msg_send![class!(AVAssetWriterInput), assetWriterInputWithMediaType: vide, outputSettings: &*vset];
            let _: () = msg_send![&*vin, setExpectsMediaDataInRealTime: Bool::YES];
            let pattrs = dict(&[
                ("kCVPixelBufferPixelFormatTypeKey", &*num_u32(BGRA)),
                ("kCVPixelBufferWidthKey", &*num_u32(w)),
                ("kCVPixelBufferHeightKey", &*num_u32(h)),
            ]);
            let adaptor: Retained<AnyObject> =
                msg_send![class!(AVAssetWriterInputPixelBufferAdaptor), assetWriterInputPixelBufferAdaptorWithAssetWriterInput: &*vin, sourcePixelBufferAttributes: &*pattrs];
            let aset = dict(&[
                ("AVFormatIDKey", &*num_u32(0x6161_6320)), // 'aac '
                ("AVSampleRateKey", &*num_f64(48_000.0)),
                ("AVNumberOfChannelsKey", &*num_u32(2)),
                ("AVEncoderBitRateKey", &*num_u32(s_audio_bitrate())),
            ]);
            let ain: Retained<AnyObject> = msg_send![class!(AVAssetWriterInput), assetWriterInputWithMediaType: soun, outputSettings: &*aset];
            let _: () = msg_send![&*ain, setExpectsMediaDataInRealTime: Bool::YES];
            let ok_v: Bool = msg_send![&*writer, canAddInput: &*vin];
            let ok_a: Bool = msg_send![&*writer, canAddInput: &*ain];
            if !ok_v.as_bool() || !ok_a.as_bool() {
                let _ = ready_tx.send(Err(format!("Encoder unterstützt {w}×{h} nicht")));
                return;
            }
            let _: () = msg_send![&*writer, addInput: &*vin];
            let _: () = msg_send![&*writer, addInput: &*ain];
            let started: Bool = msg_send![&*writer, startWriting];
            if !started.as_bool() {
                let _ = ready_tx.send(Err("Encoder lässt sich nicht starten".into()));
                return;
            }
            let _: () = msg_send![&*writer, startSessionAtSourceTime: cmtime(0, 1)];
            {
                let mut s = st.lock();
                s.running = true;
                s.started = Some(Instant::now());
                s.target = label.clone();
            }
            let _ = ready_tx.send(Ok(()));

            // Tonformat: 48 kHz, Stereo, 32-Bit-Float, verschachtelt.
            let asbd = Asbd {
                sample_rate: 48_000.0,
                format_id: 0x6c70_636d, // 'lpcm'
                format_flags: 1 | 8,    // Float | Packed
                bytes_per_packet: 8,
                frames_per_packet: 1,
                bytes_per_frame: 8,
                channels: 2,
                bits: 32,
                reserved: 0,
            };
            let mut afmt: *mut c_void = std::ptr::null_mut();
            CMAudioFormatDescriptionCreate(std::ptr::null(), &asbd, 0, std::ptr::null(), 0, std::ptr::null(), std::ptr::null(), &mut afmt);
            let mut samples: i64 = 0;
            let mut bytes: u64 = 0;
            let t0 = Instant::now();
            let mut last_rate = Instant::now();
            for msg in rx {
                match msg {
                    Msg::Video(rgba, ts) => {
                        let ready: Bool = msg_send![&*vin, isReadyForMoreMediaData];
                        if !ready.as_bool() {
                            st.lock().dropped += 1;
                            continue;
                        }
                        let pool: *mut c_void = msg_send![&*adaptor, pixelBufferPool];
                        let mut pb: *mut c_void = std::ptr::null_mut();
                        if pool.is_null() || CVPixelBufferPoolCreatePixelBuffer(std::ptr::null(), pool, &mut pb) != 0 {
                            CVPixelBufferCreate(std::ptr::null(), w as usize, h as usize, BGRA, std::ptr::null(), &mut pb);
                        }
                        if pb.is_null() {
                            continue;
                        }
                        CVPixelBufferLockBaseAddress(pb, 0);
                        let base = CVPixelBufferGetBaseAddress(pb);
                        let stride = CVPixelBufferGetBytesPerRow(pb);
                        let dst = std::slice::from_raw_parts_mut(base, stride * h as usize);
                        let wu = w as usize;
                        for y in 0..h as usize {
                            let s = &rgba[y * wu * 4..(y + 1) * wu * 4];
                            let d = &mut dst[y * stride..y * stride + wu * 4];
                            for (d, s) in d.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
                                d[0] = s[2];
                                d[1] = s[1];
                                d[2] = s[0];
                                d[3] = 255;
                            }
                        }
                        CVPixelBufferUnlockBaseAddress(pb, 0);
                        let pts = cmtime(ts.as_micros() as i64, 1_000_000);
                        let ok: Bool = msg_send![&*adaptor, appendPixelBuffer: pb, withPresentationTime: pts];
                        CFRelease(pb);
                        if !ok.as_bool() {
                            let mut s = st.lock();
                            s.error = Some("Encoder-Fehler beim Schreiben".into());
                            s.running = false;
                            return;
                        }
                        bytes += (br as u64 * 1000 / 8) / fps as u64;
                    }
                    Msg::Audio(pcm) => {
                        let frames = pcm.len() / 2;
                        if frames == 0 || afmt.is_null() {
                            continue;
                        }
                        let ready: Bool = msg_send![&*ain, isReadyForMoreMediaData];
                        if !ready.as_bool() {
                            samples += frames as i64;
                            continue;
                        }
                        let len = frames * 8;
                        let mut bb: *mut c_void = std::ptr::null_mut();
                        if CMBlockBufferCreateWithMemoryBlock(std::ptr::null(), std::ptr::null_mut(), len, std::ptr::null(), std::ptr::null(), 0, len, 1, &mut bb) != 0 {
                            continue;
                        }
                        CMBlockBufferReplaceDataBytes(pcm.as_ptr() as *const c_void, bb, 0, len);
                        let mut sb: *mut c_void = std::ptr::null_mut();
                        if CMAudioSampleBufferCreateReadyWithPacketDescriptions(std::ptr::null(), bb, afmt, frames as isize, cmtime(samples, 48_000), std::ptr::null(), &mut sb) == 0 {
                            let _: Bool = msg_send![&*ain, appendSampleBuffer: sb];
                            CFRelease(sb);
                        }
                        CFRelease(bb);
                        samples += frames as i64;
                    }
                }
                if last_rate.elapsed() > Duration::from_secs(1) {
                    st.lock().kbps = (bytes as f32 * 8.0 / 1000.0) / t0.elapsed().as_secs_f32().max(0.1);
                    last_rate = Instant::now();
                }
            }
            let _: () = msg_send![&*vin, markAsFinished];
            let _: () = msg_send![&*ain, markAsFinished];
            #[allow(deprecated)]
            let done: Bool = msg_send![&*writer, finishWriting];
            if !done.as_bool() {
                st.lock().error = Some("Datei konnte nicht abgeschlossen werden".into());
            }
            st.lock().running = false;
        });
        match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(Self { tx: Some(tx), status, w, h, t0: Instant::now() }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("Encoder antwortet nicht".into()),
        }
    }
}

fn s_audio_bitrate() -> u32 {
    160_000
}

impl Sink for Recorder {
    fn video(&mut self, rgba: &[u8], w: u32, h: u32, _ts: Duration) {
        if w != self.w || h != self.h {
            return;
        }
        if let Some(tx) = &self.tx {
            if let Err(TrySendError::Full(_)) = tx.try_send(Msg::Video(rgba.to_vec(), self.t0.elapsed())) {
                self.status.lock().dropped += 1;
            }
        }
    }
    fn audio(&mut self, pcm: &[f32]) {
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(Msg::Audio(pcm.to_vec()));
        }
    }
    fn stop(mut self: Box<Self>) {
        self.tx.take();
    }
    fn status(&self) -> StatusRef {
        self.status.clone()
    }
}

#[allow(dead_code)]
fn _unused(_: SinkStatus) {}

// ---------------------------------------------------------------- Livestream (VideoToolbox + AAC + eigener RTMP-Sender)

#[link(name = "VideoToolbox", kind = "framework")]
#[link(name = "AudioToolbox", kind = "framework")]
#[link(name = "CFNetwork", kind = "framework")]
extern "C" {
    fn VTCompressionSessionCreate(
        alloc: *const c_void,
        w: i32,
        h: i32,
        codec: u32,
        spec: *const c_void,
        src_attrs: *const c_void,
        data_alloc: *const c_void,
        cb: extern "C" fn(*mut c_void, *mut c_void, i32, u32, *mut c_void),
        refcon: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
    fn VTSessionSetProperty(s: *mut c_void, key: *const AnyObject, value: *const AnyObject) -> i32;
    fn VTCompressionSessionPrepareToEncodeFrames(s: *mut c_void) -> i32;
    fn VTCompressionSessionGetPixelBufferPool(s: *mut c_void) -> *mut c_void;
    fn VTCompressionSessionEncodeFrame(s: *mut c_void, pb: *mut c_void, pts: CMTime, dur: CMTime, props: *const c_void, refcon: *mut c_void, flags: *mut u32) -> i32;
    fn VTCompressionSessionCompleteFrames(s: *mut c_void, until: CMTime) -> i32;
    fn VTCompressionSessionInvalidate(s: *mut c_void);
    fn CMSampleBufferGetDataBuffer(s: *mut c_void) -> *mut c_void;
    fn CMSampleBufferGetFormatDescription(s: *mut c_void) -> *mut c_void;
    fn CMSampleBufferGetPresentationTimeStamp(s: *mut c_void) -> CMTime;
    fn CMSampleBufferGetSampleAttachmentsArray(s: *mut c_void, create: u8) -> *const c_void;
    fn CMBlockBufferGetDataLength(b: *mut c_void) -> usize;
    fn CMBlockBufferCopyDataBytes(b: *mut c_void, off: usize, len: usize, dst: *mut c_void) -> i32;
    fn CMVideoFormatDescriptionGetH264ParameterSetAtIndex(d: *mut c_void, i: usize, ptr: *mut *const u8, size: *mut usize, count: *mut usize, nal_len: *mut i32) -> i32;
    fn CFArrayGetCount(a: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(a: *const c_void, i: isize) -> *const c_void;
    fn CFDictionaryGetValue(d: *const c_void, k: *const c_void) -> *const c_void;
    fn AudioConverterNew(src: *const Asbd, dst: *const Asbd, out: *mut *mut c_void) -> i32;
    fn AudioConverterSetProperty(c: *mut c_void, id: u32, size: u32, data: *const c_void) -> i32;
    fn AudioConverterFillComplexBuffer(
        c: *mut c_void,
        input: extern "C" fn(*mut c_void, *mut u32, *mut AudioBufferList, *mut *mut c_void, *mut c_void) -> i32,
        user: *mut c_void,
        packets: *mut u32,
        out: *mut AudioBufferList,
        descs: *mut c_void,
    ) -> i32;
    fn AudioConverterDispose(c: *mut c_void) -> i32;
    fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, enc: u32) -> *const c_void;
    fn CFStreamCreatePairWithSocketToHost(alloc: *const c_void, host: *const c_void, port: u32, r: *mut *mut c_void, w: *mut *mut c_void);
    fn CFReadStreamSetProperty(s: *mut c_void, k: *const AnyObject, v: *const AnyObject) -> u8;
    fn CFWriteStreamSetProperty(s: *mut c_void, k: *const AnyObject, v: *const AnyObject) -> u8;
    fn CFReadStreamOpen(s: *mut c_void) -> u8;
    fn CFWriteStreamOpen(s: *mut c_void) -> u8;
    fn CFReadStreamRead(s: *mut c_void, buf: *mut u8, len: isize) -> isize;
    fn CFWriteStreamWrite(s: *mut c_void, buf: *const u8, len: isize) -> isize;
    fn CFReadStreamClose(s: *mut c_void);
    fn CFWriteStreamClose(s: *mut c_void);
}

#[repr(C)]
struct AudioBuffer {
    channels: u32,
    size: u32,
    data: *mut c_void,
}
#[repr(C)]
struct AudioBufferList {
    n: u32,
    buffers: [AudioBuffer; 1],
}

/// Verschlüsselte Verbindung (RTMPS, z. B. Instagram/Facebook) über CFStream mit TLS.
struct TlsConn {
    r: *mut c_void,
    w: *mut c_void,
}
unsafe impl Send for TlsConn {}

impl TlsConn {
    fn open(host: &str, port: u16) -> Result<Self, String> {
        unsafe {
            let c = CString::new(host).map_err(|_| "Ungültiger Servername")?;
            let h = CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), 0x0800_0100);
            let (mut r, mut w) = (std::ptr::null_mut(), std::ptr::null_mut());
            CFStreamCreatePairWithSocketToHost(std::ptr::null(), h, port as u32, &mut r, &mut w);
            CFRelease(h);
            if r.is_null() || w.is_null() {
                return Err("Keine Verbindung möglich".into());
            }
            if let (Some(k), Some(v)) = (sym("kCFStreamPropertySocketSecurityLevel"), sym("kCFStreamSocketSecurityLevelNegotiatedSSL")) {
                CFReadStreamSetProperty(r, k, v);
                CFWriteStreamSetProperty(w, k, v);
            }
            if CFReadStreamOpen(r) == 0 || CFWriteStreamOpen(w) == 0 {
                return Err(format!("Keine sichere Verbindung zu {host}:{port}"));
            }
            Ok(Self { r, w })
        }
    }
}

impl std::io::Read for TlsConn {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = unsafe { CFReadStreamRead(self.r, buf.as_mut_ptr(), buf.len() as isize) };
        if n < 0 {
            Err(std::io::Error::other("TLS-Lesefehler"))
        } else {
            Ok(n as usize)
        }
    }
}
impl std::io::Write for TlsConn {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = unsafe { CFWriteStreamWrite(self.w, buf.as_ptr(), buf.len() as isize) };
        if n <= 0 {
            Err(std::io::Error::other("TLS-Schreibfehler"))
        } else {
            Ok(n as usize)
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl Drop for TlsConn {
    fn drop(&mut self) {
        unsafe {
            CFReadStreamClose(self.r);
            CFWriteStreamClose(self.w);
            CFRelease(self.r);
            CFRelease(self.w);
        }
    }
}

fn connect(host: &str, port: u16, tls: bool) -> Result<Box<dyn crate::rtmp::Conn>, String> {
    if tls {
        Ok(Box::new(TlsConn::open(host, port)?))
    } else {
        Ok(Box::new(crate::rtmp::tcp(host, port)?))
    }
}

/// Fertig kodierte Pakete aus dem Encoder.
enum Packet {
    Config(Vec<u8>, Vec<u8>),
    Video { ms: u32, key: bool, data: Vec<u8> },
    Audio { ms: u32, data: Vec<u8> },
}

static VT_LOGGED: AtomicBool = AtomicBool::new(false);

extern "C" fn vt_output(refcon: *mut c_void, _src: *mut c_void, status: i32, flags: u32, sbuf: *mut c_void) {
    if status != 0 || sbuf.is_null() || refcon.is_null() {
        if !VT_LOGGED.swap(true, Ordering::Relaxed) {
            log::warn!("VideoToolbox: Bild nicht kodiert (Status {status}, Flags {flags}, leer={})", sbuf.is_null());
        }
        return;
    }
    let tx = unsafe { &*(refcon as *const Sender<Packet>) };
    unsafe {
        let mut key = true;
        let att = CMSampleBufferGetSampleAttachmentsArray(sbuf, 0);
        if !att.is_null() && CFArrayGetCount(att) > 0 {
            let d = CFArrayGetValueAtIndex(att, 0);
            if let (false, Some(k)) = (d.is_null(), sym("kCMSampleAttachmentKey_NotSync")) {
                let v = CFDictionaryGetValue(d, k as *const _ as *const c_void);
                let f = sym("kCFBooleanTrue").map(|t| t as *const _ as *const c_void);
                key = v.is_null() || Some(v) != f;
            }
        }
        if key {
            let desc = CMSampleBufferGetFormatDescription(sbuf);
            let mut ps = vec![];
            for i in 0..2 {
                let (mut p, mut n, mut c, mut l) = (std::ptr::null(), 0usize, 0usize, 0i32);
                if CMVideoFormatDescriptionGetH264ParameterSetAtIndex(desc, i, &mut p, &mut n, &mut c, &mut l) == 0 && !p.is_null() {
                    ps.push(std::slice::from_raw_parts(p, n).to_vec());
                }
            }
            if ps.len() == 2 {
                let _ = tx.try_send(Packet::Config(ps[0].clone(), ps[1].clone()));
            }
        }
        let bb = CMSampleBufferGetDataBuffer(sbuf);
        if bb.is_null() {
            return;
        }
        let len = CMBlockBufferGetDataLength(bb);
        let mut data = vec![0u8; len];
        CMBlockBufferCopyDataBytes(bb, 0, len, data.as_mut_ptr() as *mut c_void);
        let pts = CMSampleBufferGetPresentationTimeStamp(sbuf);
        let ms = if pts.timescale > 0 { (pts.value * 1000 / pts.timescale as i64) as u32 } else { 0 };
        let _ = tx.try_send(Packet::Video { ms, key, data });
    }
}

struct AacIn {
    pcm: Vec<f32>,
    given: bool,
}

extern "C" fn aac_input(_c: *mut c_void, packets: *mut u32, data: *mut AudioBufferList, _d: *mut *mut c_void, user: *mut c_void) -> i32 {
    unsafe {
        let src = &mut *(user as *mut AacIn);
        if src.given || src.pcm.is_empty() {
            *packets = 0;
            return 0x6d6f_7265; // 'more': mehr Daten beim nächsten Aufruf
        }
        let frames = src.pcm.len() / 2;
        *packets = frames as u32;
        let l = &mut *data;
        l.n = 1;
        l.buffers[0] = AudioBuffer { channels: 2, size: (frames * 8) as u32, data: src.pcm.as_mut_ptr() as *mut c_void };
        src.given = true;
        0
    }
}

pub struct Streamer {
    tx: Option<Sender<Msg>>,
    status: StatusRef,
    w: u32,
    h: u32,
    t0: Instant,
}

impl Streamer {
    pub fn start(s: &crate::model::Settings, targets: Vec<String>, status: StatusRef) -> Result<Self, String> {
        let ((w, h), fps) = (s.output_size(), s.fps.max(1));
        let (vkbps, akbps) = (s.bitrate_kbps.max(300), s.out.audio_kbps.clamp(64, 320));
        let keyint = s.out.keyint_sec.clamp(1, 10) * fps;
        let delay = Duration::from_secs(s.out.stream_delay_sec as u64);
        let (tx, rx) = bounded::<Msg>(120);
        let (ready_tx, ready_rx) = bounded::<Result<(), String>>(1);
        let st = status.clone();
        std::thread::spawn(move || unsafe {
            // Verbindungen zuerst: Fehler (Schlüssel, Netz) sofort melden.
            let mut conns = vec![];
            for url in &targets {
                match crate::rtmp::Rtmp::publish(url, connect) {
                    Ok(mut r) => {
                        let _ = r.metadata(w, h, fps, vkbps, akbps);
                        let _ = r.audio_config(&crate::rtmp::aac_lc_48k_stereo());
                        conns.push(r);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("{}: {e}", crate::output::redact(url))));
                        return;
                    }
                }
            }
            let (ptx, prx) = bounded::<Packet>(600);
            let ptx_box = Box::into_raw(Box::new(ptx.clone()));
            let mut vt: *mut c_void = std::ptr::null_mut();
            // Eingangspuffer: BGRA mit IOSurface (so kann der Hardware-Encoder sie direkt lesen).
            let iosurf: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
            let src_attrs = dict(&[
                ("kCVPixelBufferPixelFormatTypeKey", &*num_u32(BGRA)),
                ("kCVPixelBufferWidthKey", &*num_u32(w)),
                ("kCVPixelBufferHeightKey", &*num_u32(h)),
                ("kCVPixelBufferIOSurfacePropertiesKey", &*iosurf),
            ]);
            let src_ptr = &*src_attrs as *const AnyObject as *const c_void;
            if VTCompressionSessionCreate(std::ptr::null(), w as i32, h as i32, 0x6176_6331, std::ptr::null(), src_ptr, std::ptr::null(), vt_output, ptx_box as *mut c_void, &mut vt) != 0 || vt.is_null() {
                let _ = ready_tx.send(Err("Video-Encoder lässt sich nicht starten".into()));
                return;
            }
            let set = |k: &str, v: &AnyObject| {
                if let Some(k) = sym(k) {
                    VTSessionSetProperty(vt, k, v);
                }
            };
            if let Some(t) = sym("kCFBooleanTrue") {
                set("kVTCompressionPropertyKey_RealTime", t);
            }
            if let Some(f) = sym("kCFBooleanFalse") {
                set("kVTCompressionPropertyKey_AllowFrameReordering", f);
            }
            if let Some(p) = sym("kVTProfileLevel_H264_High_AutoLevel") {
                set("kVTCompressionPropertyKey_ProfileLevel", p);
            }
            set("kVTCompressionPropertyKey_AverageBitRate", &num_i64(vkbps as i64 * 1000));
            set("kVTCompressionPropertyKey_MaxKeyFrameInterval", &num_u32(keyint));
            set("kVTCompressionPropertyKey_ExpectedFrameRate", &num_u32(fps));
            // Obergrenze ~1,5× Bitrate pro Sekunde, damit der Stream gleichmäßig bleibt.
            let limits: Retained<AnyObject> = msg_send![class!(NSMutableArray), new];
            let _: () = msg_send![&*limits, addObject: &*num_i64(vkbps as i64 * 1000 / 8 * 3 / 2)];
            let _: () = msg_send![&*limits, addObject: &*num_f64(1.0)];
            set("kVTCompressionPropertyKey_DataRateLimits", &limits);
            VTCompressionSessionPrepareToEncodeFrames(vt);

            // AAC-Encoder.
            let pcm_fmt = Asbd { sample_rate: 48_000.0, format_id: 0x6c70_636d, format_flags: 1 | 8, bytes_per_packet: 8, frames_per_packet: 1, bytes_per_frame: 8, channels: 2, bits: 32, reserved: 0 };
            let aac_fmt = Asbd { sample_rate: 48_000.0, format_id: 0x6161_6320, format_flags: 2, bytes_per_packet: 0, frames_per_packet: 1024, bytes_per_frame: 0, channels: 2, bits: 0, reserved: 0 };
            let mut conv: *mut c_void = std::ptr::null_mut();
            let arc = AudioConverterNew(&pcm_fmt, &aac_fmt, &mut conv);
            log::info!("Stream: verbunden mit {} Ziel(en), AAC-Encoder Status {arc}", conns.len());
            if !conv.is_null() {
                let br: u32 = akbps * 1000;
                AudioConverterSetProperty(conv, 0x6272_6174, 4, &br as *const u32 as *const c_void); // 'brat'
            }
            {
                let mut s = st.lock();
                s.running = true;
                s.started = Some(Instant::now());
                s.target = targets.iter().map(|t| crate::output::redact(t)).collect::<Vec<_>>().join(", ");
            }
            let _ = ready_tx.send(Ok(()));

            let mut pcm_buf: Vec<f32> = Vec::new();
            let mut encode_errors = 0;
            let mut frames_in: u64 = 0;
            let mut sent_v: u64 = 0;
            let mut sent_a: u64 = 0;
            let mut aac_frames: u64 = 0;
            let mut out_buf = vec![0u8; 8192];
            let mut have_config = false;
            let mut queue: std::collections::VecDeque<(Instant, Packet)> = Default::default();
            let t0 = Instant::now();
            let mut last_rate = Instant::now();
            let mut failed: Option<String> = None;
            'main: for msg in rx {
                if frames_in < 2 {
                    log::info!("Stream: Nachricht {} ({})", frames_in, if matches!(msg, Msg::Video(..)) { "Bild" } else { "Ton" });
                }
                match msg {
                    Msg::Video(rgba, ts) => {
                        let pool = VTCompressionSessionGetPixelBufferPool(vt);
                        let mut pb: *mut c_void = std::ptr::null_mut();
                        if pool.is_null() || CVPixelBufferPoolCreatePixelBuffer(std::ptr::null(), pool, &mut pb) != 0 {
                            CVPixelBufferCreate(std::ptr::null(), w as usize, h as usize, BGRA, src_ptr, &mut pb);
                        }
                        if pb.is_null() {
                            continue;
                        }
                        CVPixelBufferLockBaseAddress(pb, 0);
                        let base = CVPixelBufferGetBaseAddress(pb);
                        let stride = CVPixelBufferGetBytesPerRow(pb);
                        let wu = w as usize;
                        if !base.is_null() && stride >= wu * 4 && rgba.len() >= wu * h as usize * 4 {
                            let dst = std::slice::from_raw_parts_mut(base, stride * h as usize);
                            for y in 0..h as usize {
                                let s = &rgba[y * wu * 4..(y + 1) * wu * 4];
                                let d = &mut dst[y * stride..y * stride + wu * 4];
                                for (d, s) in d.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
                                    d[0] = s[2];
                                    d[1] = s[1];
                                    d[2] = s[0];
                                    d[3] = 255;
                                }
                            }
                        }
                        CVPixelBufferUnlockBaseAddress(pb, 0);
                        let invalid = CMTime { value: 0, timescale: 0, flags: 0, epoch: 0 };
                        let rc = VTCompressionSessionEncodeFrame(vt, pb, cmtime(ts.as_millis() as i64, 1000), invalid, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
                        if rc != 0 && encode_errors < 3 {
                            log::warn!("VideoToolbox: EncodeFrame Fehler {rc}");
                            encode_errors += 1;
                        }
                        frames_in += 1;
                        CFRelease(pb);
                    }
                    Msg::Audio(pcm) => {
                        if conv.is_null() {
                            continue;
                        }
                        pcm_buf.extend_from_slice(&pcm);
                        while pcm_buf.len() >= 2048 {
                            let mut src = AacIn { pcm: pcm_buf.drain(..2048).collect(), given: false };
                            let mut list = AudioBufferList { n: 1, buffers: [AudioBuffer { channels: 2, size: out_buf.len() as u32, data: out_buf.as_mut_ptr() as *mut c_void }] };
                            let mut packets: u32 = 1;
                            // AAC hat unterschiedlich große Pakete: der Encoder braucht Platz für ihre Beschreibung.
                            let mut desc = [0u8; 16];
                            AudioConverterFillComplexBuffer(conv, aac_input, &mut src as *mut AacIn as *mut c_void, &mut packets, &mut list, desc.as_mut_ptr() as *mut c_void);
                            if packets > 0 && list.buffers[0].size > 0 {
                                let data = out_buf[..list.buffers[0].size as usize].to_vec();
                                let ms = (aac_frames * 1024 * 1000 / 48_000) as u32;
                                aac_frames += 1;
                                let _ = ptx.try_send(Packet::Audio { ms, data });
                            }
                        }
                    }
                }
                // Kodierte Pakete (ggf. verzögert) senden.
                while let Ok(p) = prx.try_recv() {
                    queue.push_back((Instant::now() + delay, p));
                }
                while queue.front().is_some_and(|(due, _)| *due <= Instant::now()) {
                    let (_, p) = queue.pop_front().unwrap();
                    for r in conns.iter_mut() {
                        let res = match &p {
                            Packet::Config(sps, pps) => {
                                if have_config {
                                    Ok(())
                                } else {
                                    r.video_config(sps, pps)
                                }
                            }
                            Packet::Video { ms, key, data } => {
                                if have_config {
                                    r.video(*ms, *key, data)
                                } else {
                                    Ok(())
                                }
                            }
                            Packet::Audio { ms, data } => r.audio(*ms, data),
                        };
                        if let Err(e) = res {
                            failed = Some(e);
                            break 'main;
                        }
                    }
                    match &p {
                        Packet::Config(..) => {
                            if !have_config {
                                log::info!("Stream: H.264-Konfiguration gesendet");
                            }
                            have_config = true;
                        }
                        Packet::Video { .. } => sent_v += 1,
                        Packet::Audio { .. } => sent_a += 1,
                    }
                }
                if last_rate.elapsed() > Duration::from_secs(1) {
                    let sent: u64 = conns.iter().map(|r| r.sent).sum::<u64>() / conns.len().max(1) as u64;
                    st.lock().kbps = sent as f32 * 8.0 / 1000.0 / t0.elapsed().as_secs_f32().max(0.1);
                    last_rate = Instant::now();
                }
            }
            log::info!("Stream beendet: {frames_in} Bilder an den Encoder, {sent_v} Videopakete, {sent_a} Tonpakete gesendet, Fehler: {failed:?}");
            VTCompressionSessionCompleteFrames(vt, CMTime { value: 0, timescale: 0, flags: 0, epoch: 0 });
            VTCompressionSessionInvalidate(vt);
            CFRelease(vt);
            drop(Box::from_raw(ptx_box));
            if !conv.is_null() {
                AudioConverterDispose(conv);
            }
            let mut s = st.lock();
            if let Some(e) = failed {
                s.error = Some(e);
            }
            s.running = false;
        });
        // Nicht auf die Verbindung warten (die Oberfläche bliebe sonst stehen): Fehler kommen über den Status.
        {
            let mut s = status.lock();
            s.running = true;
            s.started = Some(Instant::now());
            s.target = "verbinde …".into();
        }
        let st2 = status.clone();
        std::thread::spawn(move || {
            let err = match ready_rx.recv_timeout(Duration::from_secs(25)) {
                Ok(Ok(())) => return,
                Ok(Err(e)) => e,
                Err(_) => "Server antwortet nicht".into(),
            };
            log::warn!("Stream: {err}");
            let mut s = st2.lock();
            s.error = Some(err);
            s.running = false;
        });
        Ok(Self { tx: Some(tx), status, w, h, t0: Instant::now() })
    }
}

impl Sink for Streamer {
    fn video(&mut self, rgba: &[u8], w: u32, h: u32, _ts: Duration) {
        if w != self.w || h != self.h {
            return;
        }
        if let Some(tx) = &self.tx {
            if let Err(TrySendError::Full(_)) = tx.try_send(Msg::Video(rgba.to_vec(), self.t0.elapsed())) {
                self.status.lock().dropped += 1;
            }
        }
    }
    fn audio(&mut self, pcm: &[f32]) {
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(Msg::Audio(pcm.to_vec()));
        }
    }
    fn stop(mut self: Box<Self>) {
        self.tx.take();
    }
    fn status(&self) -> StatusRef {
        self.status.clone()
    }
}

// ---------------------------------------------------------------- Selbsttest im Simulator

/// `MLGRT_SELFTEST=1`: nimmt 6 s auf, streamt 8 s an `MLGRT_SELFTEST_URL` und schreibt das Ergebnis
/// nach `Documents/selbsttest.txt` (wird vom CI-Skript ausgewertet).
pub fn selftest(shared: std::sync::Arc<crate::shared::Shared>) {
    if std::env::var("MLGRT_SELFTEST").is_err() {
        return;
    }
    std::thread::spawn(move || {
        let mut log = String::new();
        let out_path = crate::pick::documents_dir().join("selbsttest.txt");
        std::thread::sleep(Duration::from_secs(8));
        let settings = shared.project.read().settings.clone();
        // Aufnahme
        log::info!("Selbsttest: Aufnahme startet");
        let r = crate::output::start_recording(&mut shared.outputs.lock(), &settings, "Selbsttest");
        match r {
            Ok(path) => {
                std::thread::sleep(Duration::from_secs(6));
                crate::output::stop_recording(&mut shared.outputs.lock());
                std::thread::sleep(Duration::from_secs(4));
                let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                log.push_str(&format!("AUFNAHME {} {} Bytes {}\n", if len > 5_000 { "OK" } else { "FEHLER" }, len, path));
            }
            Err(e) => log.push_str(&format!("AUFNAHME FEHLER {e}\n")),
        }
        let _ = std::fs::write(&out_path, &log);
        // Stream
        if let Ok(url) = std::env::var("MLGRT_SELFTEST_URL") {
            let mut s = settings.clone();
            s.stream_server = url;
            s.stream_key = String::new();
            s.extra_streams = String::new();
            s.out.stream_delay_sec = 0;
            log::info!("Selbsttest: Stream startet");
            let started = crate::output::start_stream(&mut shared.outputs.lock(), &s);
            log::info!("Selbsttest: Stream gestartet: {:?}", started.as_ref().err());
            match started {
                Ok(()) => {
                    std::thread::sleep(Duration::from_secs(8));
                    log::info!("Selbsttest: Status abfragen");
                    let st = shared.outputs.lock().stream_status.lock().clone();
                    log::info!("Selbsttest: Stream stoppen");
                    crate::output::stop_stream(&mut shared.outputs.lock());
                    log.push_str(&format!("STREAM {} {:.0} kbit/s Fehler={:?}\n", if st.kbps > 50.0 && st.error.is_none() { "OK" } else { "FEHLER" }, st.kbps, st.error));
                }
                Err(e) => log.push_str(&format!("STREAM FEHLER {e}\n")),
            }
        }
        log.push_str("FERTIG\n");
        let _ = std::fs::write(&out_path, &log);
        log::info!("Selbsttest: {log}");
    });
}
