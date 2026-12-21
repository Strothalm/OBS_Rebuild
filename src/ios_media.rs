//! iPadOS: Medienquelle über AVAssetReader (statt ffmpeg). Bild als BGRA, Ton als 48 kHz Stereo-Float.
//! Wird aus `sources::media` heraus benutzt; Wiedergabeliste, Befehle und Sichtbarkeit regelt dort `run`.

use super::{is_active, is_shown, AudioBuf, Cmd, Ctl, End, Probe};
use crate::ios_av::{cmtime, dict, num_f64, num_u32, ns, sym, CMTime};
use crate::model::MediaCfg;
use crate::shared::SourceSlot;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{class, msg_send, sel};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

extern "C" {
    fn objc_msgSend();
    fn CFRelease(o: *const c_void);
    fn CMSampleBufferGetImageBuffer(sbuf: *mut c_void) -> *mut c_void;
    fn CMSampleBufferGetDataBuffer(s: *mut c_void) -> *mut c_void;
    fn CMSampleBufferGetPresentationTimeStamp(s: *mut c_void) -> CMTime;
    fn CMBlockBufferGetDataLength(b: *mut c_void) -> usize;
    fn CMBlockBufferCopyDataBytes(b: *mut c_void, off: usize, len: usize, dst: *mut c_void) -> i32;
    fn CVPixelBufferLockBaseAddress(pb: *mut c_void, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(pb: *mut c_void, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddress(pb: *mut c_void) -> *mut u8;
    fn CVPixelBufferGetBytesPerRow(pb: *mut c_void) -> usize;
    fn CVPixelBufferGetWidth(pb: *mut c_void) -> usize;
    fn CVPixelBufferGetHeight(pb: *mut c_void) -> usize;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CMTimeRange {
    start: CMTime,
    duration: CMTime,
}
unsafe impl objc2::encode::Encode for CMTimeRange {
    const ENCODING: objc2::encode::Encoding = objc2::encode::Encoding::Struct("?", &[CMTime::ENCODING, CMTime::ENCODING]);
}

/// `copyNextSampleBuffer` gibt ein CoreMedia-Objekt (+1) zurück, kein Objective-C-Objekt.
unsafe fn copy_next(out: &AnyObject) -> *mut c_void {
    let f: unsafe extern "C" fn(*const AnyObject, Sel) -> *mut c_void = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
    f(out, sel!(copyNextSampleBuffer))
}

fn secs(t: CMTime) -> f64 {
    if t.timescale > 0 && t.flags & 1 == 1 {
        t.value as f64 / t.timescale as f64
    } else {
        0.0
    }
}

fn asset(input: &str) -> Option<Retained<AnyObject>> {
    unsafe {
        let url: Option<Retained<AnyObject>> = if super::is_url(input) {
            msg_send![class!(NSURL), URLWithString: &*ns(input)]
        } else {
            msg_send![class!(NSURL), fileURLWithPath: &*ns(input)]
        };
        let url = url?;
        let none: *const AnyObject = std::ptr::null();
        msg_send![class!(AVURLAsset), URLAssetWithURL: &*url, options: none]
    }
}

unsafe fn track(a: &AnyObject, kind: &str) -> Option<Retained<AnyObject>> {
    let t = sym(kind)?;
    #[allow(deprecated)]
    let arr: Option<Retained<AnyObject>> = msg_send![a, tracksWithMediaType: t];
    let arr = arr?;
    let n: usize = msg_send![&*arr, count];
    if n == 0 {
        None
    } else {
        msg_send![&*arr, objectAtIndex: 0usize]
    }
}

pub fn probe(input: &str) -> Result<Probe, String> {
    let a = asset(input).ok_or("Datei lässt sich nicht öffnen")?;
    unsafe {
        let dur: CMTime = msg_send![&*a, duration];
        let v = track(&a, "AVMediaTypeVideo");
        let au = track(&a, "AVMediaTypeAudio");
        if v.is_none() && au.is_none() {
            return Err("Format wird auf dem iPad nicht unterstützt (MP4/MOV/M4A/MP3/WAV gehen)".into());
        }
        Ok(Probe { dur: secs(dur), video: v.map(|_| (0, 0)), alpha: false, audio: au.is_some() })
    }
}

struct Reader {
    reader: Retained<AnyObject>,
    vout: Option<Retained<AnyObject>>,
    aout: Option<Retained<AnyObject>>,
}

fn open(input: &str, start: f64, with_audio: bool) -> Result<Reader, String> {
    let a = asset(input).ok_or("Datei lässt sich nicht öffnen")?;
    unsafe {
        let mut err: *mut AnyObject = std::ptr::null_mut();
        let alloc: Allocated<AnyObject> = msg_send![class!(AVAssetReader), alloc];
        let reader: Option<Retained<AnyObject>> = msg_send![alloc, initWithAsset: &*a, error: &mut err];
        let reader = reader.ok_or("Datei lässt sich nicht lesen (geschützt oder Stream?)")?;
        let mut vout = None;
        let mut aout = None;
        if let Some(t) = track(&a, "AVMediaTypeVideo") {
            let set = dict(&[("kCVPixelBufferPixelFormatTypeKey", &*num_u32(0x4247_5241))]);
            let o: Retained<AnyObject> = msg_send![class!(AVAssetReaderTrackOutput), assetReaderTrackOutputWithTrack: &*t, outputSettings: &*set];
            let _: () = msg_send![&*o, setAlwaysCopiesSampleData: Bool::NO];
            let ok: Bool = msg_send![&*reader, canAddOutput: &*o];
            if ok.as_bool() {
                let _: () = msg_send![&*reader, addOutput: &*o];
                vout = Some(o);
            }
        }
        if with_audio {
            if let Some(t) = track(&a, "AVMediaTypeAudio") {
                let yes: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: Bool::YES];
                let no: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: Bool::NO];
                let set = dict(&[
                    ("AVFormatIDKey", &*num_u32(0x6c70_636d)),
                    ("AVSampleRateKey", &*num_f64(48_000.0)),
                    ("AVNumberOfChannelsKey", &*num_u32(2)),
                    ("AVLinearPCMBitDepthKey", &*num_u32(32)),
                    ("AVLinearPCMIsFloatKey", &*yes),
                    ("AVLinearPCMIsNonInterleaved", &*no),
                    ("AVLinearPCMIsBigEndianKey", &*no),
                ]);
                let o: Retained<AnyObject> = msg_send![class!(AVAssetReaderTrackOutput), assetReaderTrackOutputWithTrack: &*t, outputSettings: &*set];
                let ok: Bool = msg_send![&*reader, canAddOutput: &*o];
                if ok.as_bool() {
                    let _: () = msg_send![&*reader, addOutput: &*o];
                    aout = Some(o);
                }
            }
        }
        if start > 0.01 {
            let inf = CMTime { value: 0, timescale: 0, flags: 1 | 4, epoch: 0 }; // +unendlich
            let r = CMTimeRange { start: cmtime((start * 1000.0) as i64, 1000), duration: inf };
            let _: () = msg_send![&*reader, setTimeRange: r];
        }
        let ok: Bool = msg_send![&*reader, startReading];
        if !ok.as_bool() {
            return Err("Wiedergabe startet nicht".into());
        }
        Ok(Reader { reader, vout, aout })
    }
}

#[allow(clippy::too_many_arguments)]
pub fn play(
    cfg: &MediaCfg,
    input: &str,
    probe: &Probe,
    start_at: f64,
    loop_file: bool,
    slot: &Arc<SourceSlot>,
    ctl: &Arc<Ctl>,
    abuf: &Arc<AudioBuf>,
    stop: &Arc<AtomicBool>,
) -> End {
    let uid = cfg.uid;
    let speed = cfg.speed.clamp(1, 200) as f64 / 100.0;
    let with_audio = probe.audio && (speed - 1.0).abs() < 0.01;
    let dur = probe.dur;
    let mut r = match open(input, start_at, with_audio) {
        Ok(r) => r,
        Err(e) => return End::Error(e),
    };
    slot.set_status("");
    let mut base = start_at;
    let mut clock = Instant::now();
    let mut paused = false;
    let mut pending: Option<(f64, *mut c_void)> = None;
    let mut v_done = r.vout.is_none();
    let mut a_done = r.aout.is_none();
    let mut a_pos = start_at;
    let mut was_active = is_active(uid);
    let restart_target = ctl.state.lock().index;
    let release = |p: &mut Option<(f64, *mut c_void)>| {
        if let Some((_, sb)) = p.take() {
            unsafe { CFRelease(sb) };
        }
    };
    loop {
        if stop.load(Ordering::Relaxed) {
            release(&mut pending);
            return End::Quit;
        }
        let pos = if paused { base } else { base + clock.elapsed().as_secs_f64() * speed };
        if let Some(cmd) = ctl.pop_cmd() {
            let st = ctl.state.lock().clone();
            let jump = match cmd {
                Cmd::Toggle | Cmd::Pause | Cmd::Play => {
                    let p = match cmd {
                        Cmd::Toggle => !paused,
                        Cmd::Pause => true,
                        _ => false,
                    };
                    if p && !paused {
                        base = pos;
                    } else if !p && paused {
                        clock = Instant::now();
                    }
                    paused = p;
                    ctl.state.lock().playing = !p;
                    None
                }
                Cmd::Stop => Some(End::Stopped),
                Cmd::Restart => Some(End::Jump(st.index, 0.0)),
                Cmd::Next => Some(End::Jump((st.index + 1) % st.count.max(1), 0.0)),
                Cmd::Prev => Some(End::Jump(if pos > 3.0 { st.index } else { (st.index + st.count.max(1) - 1) % st.count.max(1) }, 0.0)),
                Cmd::Seek(t) => Some(End::Jump(st.index, t.clamp(0.0, if dur > 0.0 { dur - 0.05 } else { t }))),
            };
            if let Some(e) = jump {
                release(&mut pending);
                return e;
            }
        }
        let active = is_active(uid);
        if !is_shown(uid) && (cfg.close_when_inactive || cfg.restart_on_active) {
            release(&mut pending);
            return End::Hidden(pos);
        }
        if active && !was_active && cfg.restart_on_active && pos > 0.3 {
            release(&mut pending);
            return End::Jump(restart_target, 0.0);
        }
        was_active = active;
        if paused {
            abuf.open.store(false, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        ctl.state.lock().pos = if loop_file && dur > 0.0 { pos % dur.max(0.01) } else { pos };
        unsafe {
            // Ton etwas vorauslesen (bis 0,3 s), dann der Mixer holt ihn ab.
            if let Some(ao) = r.aout.as_ref().filter(|_| !a_done) {
                while a_pos < pos + 0.3 && abuf.data.lock().len() < 48_000 * 2 / 2 {
                    let sb = copy_next(ao);
                    if sb.is_null() {
                        a_done = true;
                        break;
                    }
                    let bb = CMSampleBufferGetDataBuffer(sb);
                    if !bb.is_null() {
                        let len = CMBlockBufferGetDataLength(bb) / 4 * 4;
                        let mut v = vec![0f32; len / 4];
                        CMBlockBufferCopyDataBytes(bb, 0, len, v.as_mut_ptr() as *mut c_void);
                        a_pos = secs(CMSampleBufferGetPresentationTimeStamp(sb)) + v.len() as f64 / 2.0 / 48_000.0;
                        if active {
                            abuf.open.store(true, Ordering::Relaxed);
                            abuf.data.lock().extend(v);
                        } else {
                            abuf.open.store(false, Ordering::Relaxed);
                        }
                    }
                    CFRelease(sb);
                }
            }
            // Bild: nächstes holen und zeigen, sobald seine Zeit gekommen ist.
            if let Some(vo) = r.vout.as_ref().filter(|_| !v_done) {
                if pending.is_none() {
                    let sb = copy_next(vo);
                    if sb.is_null() {
                        v_done = true;
                    } else {
                        pending = Some((secs(CMSampleBufferGetPresentationTimeStamp(sb)), sb));
                    }
                }
                if let Some((t, sb)) = pending {
                    if t <= pos + 0.005 {
                        pending = None;
                        let pb = CMSampleBufferGetImageBuffer(sb);
                        if !pb.is_null() {
                            CVPixelBufferLockBaseAddress(pb, 1);
                            let base_ptr = CVPixelBufferGetBaseAddress(pb);
                            let (w, h, stride) = (CVPixelBufferGetWidth(pb), CVPixelBufferGetHeight(pb), CVPixelBufferGetBytesPerRow(pb));
                            if !base_ptr.is_null() && w > 0 && h > 0 {
                                let src = std::slice::from_raw_parts(base_ptr, stride * h);
                                slot.put_with(w as u32, h as u32, false, |buf| {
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
                        CFRelease(sb);
                        continue; // gleich das nächste Bild prüfen (aufholen)
                    }
                }
            }
        }
        // Reiner Ton läuft nach der Uhr; zu Ende, wenn alles gelesen und gespielt ist.
        let audio_left = !a_done || (abuf.data.lock().len() > 0 && active);
        if v_done && pending.is_none() && !audio_left && (r.aout.is_none() || pos >= a_pos - 0.05) {
            if loop_file {
                drop(r);
                r = match open(input, 0.0, with_audio) {
                    Ok(r) => r,
                    Err(e) => return End::Error(e),
                };
                v_done = r.vout.is_none();
                a_done = r.aout.is_none();
                base = 0.0;
                a_pos = 0.0;
                clock = Instant::now();
                continue;
            }
            let _: () = unsafe { msg_send![&*r.reader, cancelReading] };
            return End::Finished;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}
