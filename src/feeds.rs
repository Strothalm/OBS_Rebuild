//! Superquelle: Ein Laptop nimmt Signale an (HDMI-Funkempfänger, Capture-Karten, Kameras …)
//! und verteilt sie live per LAN an andere Laptops. Jeder Empfänger baut daraus eigene Szenen,
//! z. B. 16:9 für den Beamer und 9:16 für einen Hochkant-Stream.
//!
//! Übertragung: eine TCP-Verbindung pro abonniertem Feed. Bilder als JPEG (schnell, wenig
//! Bandbreite), Ton als unkomprimiertes 48-kHz-Stereo in 10-ms-Blöcken.
//! Superquellen melden sich per UDP-Broadcast im Netz, damit Empfänger sie automatisch finden.

use crate::shared::{Shared, SourceSlot};
use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const PORT: u16 = 47_900;
pub const DISCOVERY_PORT: u16 = 47_901;
pub const PROGRAM_FEED: &str = "Programm";
pub const PROGRAM_AUDIO: &str = "Ton: Programm";
const MAGIC: &str = "mlgrt-broadcast-1";

const KIND_VIDEO: u8 = 1;
const KIND_AUDIO: u8 = 2;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FeedInfo {
    pub name: String,
    pub audio: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Beacon {
    pub app: String,
    pub name: String,
    pub port: u16,
    pub feeds: Vec<FeedInfo>,
    #[serde(default)]
    pub needs_code: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t")]
enum Request {
    List,
    Sub { feed: String, max_w: u32, code: String },
}

#[derive(Clone, Debug)]
pub struct Found {
    pub addr: SocketAddr,
    pub beacon: Beacon,
    pub seen: Instant,
}

type Packet = Arc<Vec<u8>>;

#[derive(Default)]
struct VideoHub {
    /// Abonnenten: Kanal, gewünschte Breite, noch verbunden?
    subs: Vec<(Sender<Packet>, u32, Arc<AtomicBool>)>,
    running: bool,
}

/// Zustand der Superquelle (Senderseite) und der Suche (Empfängerseite).
#[derive(Default)]
pub struct Feeds {
    video: Mutex<HashMap<String, VideoHub>>,
    /// Abonnenten je Ton-Feed. Der Audio-Thread schreibt hier hinein.
    pub audio_subs: Mutex<HashMap<String, Vec<Sender<Packet>>>>,
    /// Bild-Ablagen der freigegebenen Quellen (vom Compositor gefüllt).
    pub slots: Mutex<HashMap<String, Arc<SourceSlot>>>,
    /// Programmbild (wird nur kopiert, solange jemand zusieht).
    pub program: Arc<SourceSlot>,
    pub program_wanted: AtomicBool,
    pub found: Mutex<HashMap<SocketAddr, Found>>,
    pub server_error: Mutex<Option<String>>,
    pub server_running: AtomicBool,
    pub viewers: Mutex<HashMap<String, usize>>,
    pub sent_bytes: std::sync::atomic::AtomicU64,
}

impl Feeds {
    pub fn catalog(shared: &Shared) -> Vec<FeedInfo> {
        let p = shared.project.read();
        let f = &p.settings.feeds;
        let mut v = vec![];
        if f.share_program {
            v.push(FeedInfo { name: PROGRAM_FEED.into(), audio: false });
        }
        for s in &f.shares {
            v.push(FeedInfo { name: s.name.clone(), audio: false });
        }
        if f.share_program_audio {
            v.push(FeedInfo { name: PROGRAM_AUDIO.into(), audio: true });
        }
        for t in p.tracks.iter().filter(|t| f.audio_tracks.contains(&t.id)) {
            v.push(FeedInfo { name: format!("Ton: {}", t.name), audio: true });
        }
        v
    }

    /// Schickt einen 10-ms-Tonblock an alle Abonnenten eines Ton-Feeds.
    pub fn push_audio(&self, feed: &str, pcm: &[f32]) {
        let mut subs = self.audio_subs.lock();
        let Some(list) = subs.get_mut(feed) else { return };
        if list.is_empty() {
            return;
        }
        let mut payload = Vec::with_capacity(pcm.len() * 4);
        for s in pcm {
            payload.extend_from_slice(&s.to_le_bytes());
        }
        let pkt = Arc::new(packet(KIND_AUDIO, 0, 0, &payload));
        list.retain(|tx| !matches!(tx.try_send(pkt.clone()), Err(TrySendError::Disconnected(_))));
    }

    pub fn audio_wanted(&self) -> Vec<String> {
        self.audio_subs.lock().iter().filter(|(_, v)| !v.is_empty()).map(|(k, _)| k.clone()).collect()
    }
}

fn packet(kind: u8, w: u16, h: u16, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(17 + payload.len());
    v.push(kind);
    v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as u64).unwrap_or(0);
    v.extend_from_slice(&ts.to_le_bytes());
    v.extend_from_slice(&w.to_le_bytes());
    v.extend_from_slice(&h.to_le_bytes());
    v.extend_from_slice(payload);
    v
}

/// JPEG kodieren (RGBA → JPEG), bei Bedarf vorher verkleinern.
pub fn encode_jpeg(rgba: &[u8], w: u32, h: u32, max_w: u32, quality: u8, resizer: &mut fast_image_resize::Resizer, scratch: &mut Vec<u8>) -> Option<(Vec<u8>, u32, u32)> {
    use fast_image_resize::images::{Image, ImageRef};
    let (mut tw, mut th) = (w, h);
    let mut data = rgba;
    if max_w > 0 && w > max_w {
        tw = max_w & !1;
        th = ((h as u64 * tw as u64 / w as u64) as u32).max(2) & !1;
        scratch.resize((tw * th * 4) as usize, 0);
        let src = ImageRef::new(w, h, rgba, fast_image_resize::PixelType::U8x4).ok()?;
        let mut dst = Image::from_slice_u8(tw, th, scratch, fast_image_resize::PixelType::U8x4).ok()?;
        let opts = fast_image_resize::ResizeOptions::new()
            .resize_alg(fast_image_resize::ResizeAlg::Convolution(fast_image_resize::FilterType::Bilinear))
            .use_alpha(false);
        resizer.resize(&src, &mut dst, &opts).ok()?;
        data = scratch;
    }
    if tw == 0 || th == 0 || tw > 65_000 || th > 65_000 {
        return None;
    }
    let mut out = Vec::with_capacity((tw * th / 4) as usize);
    let enc = jpeg_encoder::Encoder::new(&mut out, quality.clamp(30, 98));
    enc.encode(data, tw as u16, th as u16, jpeg_encoder::ColorType::Rgba).ok()?;
    Some((out, tw, th))
}

pub fn decode_jpeg(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), opts);
    let data = d.decode().ok()?;
    let (w, h) = d.output_dimensions()?;
    if data.len() != w * h * 4 {
        return None;
    }
    Some((w as u32, h as u32, data))
}

// ---------------------------------------------------------------- Sender (Superquelle)

pub fn spawn(shared: Arc<Shared>) {
    std::thread::Builder::new().name("superquelle".into()).spawn(move || server_loop(shared)).expect("Superquelle-Thread");
}

fn server_loop(shared: Arc<Shared>) {
    let mut listener: Option<(u16, TcpListener)> = None;
    let mut last_beacon = Instant::now() - Duration::from_secs(10);
    let beacon_sock = UdpSocket::bind("0.0.0.0:0").ok();
    if let Some(s) = &beacon_sock {
        let _ = s.set_broadcast(true);
    }
    // Suche nach anderen Superquellen (für Empfänger).
    {
        let sh = shared.clone();
        std::thread::spawn(move || discovery_listener(sh));
    }
    loop {
        let (enabled, port, name) = {
            let p = shared.project.read();
            (p.settings.feeds.enabled, p.settings.feeds.port, p.settings.feeds.name.clone())
        };
        if !enabled {
            if listener.take().is_some() {
                shared.feeds.server_running.store(false, Ordering::Relaxed);
            }
            std::thread::sleep(Duration::from_millis(300));
            continue;
        }
        if listener.as_ref().is_none_or(|(p, _)| *p != port) {
            match TcpListener::bind(("0.0.0.0", port)) {
                Ok(l) => {
                    let _ = l.set_nonblocking(true);
                    listener = Some((port, l));
                    *shared.feeds.server_error.lock() = None;
                    shared.feeds.server_running.store(true, Ordering::Relaxed);
                    shared.log(format!("Superquelle läuft auf Port {port}"));
                }
                Err(e) => {
                    *shared.feeds.server_error.lock() = Some(format!("Port {port} lässt sich nicht öffnen: {e}"));
                    shared.feeds.server_running.store(false, Ordering::Relaxed);
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
            }
        }
        if let Some((_, l)) = &listener {
            while let Ok((stream, peer)) = l.accept() {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_nodelay(true);
                let sh = shared.clone();
                std::thread::spawn(move || handle_client(sh, stream, peer));
            }
        }
        if last_beacon.elapsed() > Duration::from_millis(1000) {
            last_beacon = Instant::now();
            if let Some(s) = &beacon_sock {
                let needs_code = !shared.project.read().settings.feeds.code.trim().is_empty();
                let b = Beacon { app: MAGIC.into(), name: name.clone(), port, feeds: Feeds::catalog(&shared), needs_code };
                if let Ok(json) = serde_json::to_vec(&b) {
                    // An jede Netzwerkkarte einzeln senden (wichtig bei Direktkabel + WLAN gleichzeitig).
                    for addr in crate::net::broadcast_addrs() {
                        let _ = s.send_to(&json, (addr, DISCOVERY_PORT));
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn handle_client(shared: Arc<Shared>, stream: TcpStream, peer: SocketAddr) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(stream.try_clone().expect("Socket"));
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut out = stream;
    let Ok(req) = serde_json::from_str::<Request>(line.trim()) else { return };
    match req {
        Request::List => {
            let needs_code = !shared.project.read().settings.feeds.code.trim().is_empty();
            let b = Beacon { app: MAGIC.into(), name: shared.project.read().settings.feeds.name.clone(), port: 0, feeds: Feeds::catalog(&shared), needs_code };
            let _ = out.write_all(serde_json::to_string(&b).unwrap_or_default().as_bytes());
            let _ = out.write_all(b"\n");
        }
        Request::Sub { feed, max_w, code } => {
            let want = shared.project.read().settings.feeds.code.trim().to_string();
            if !want.is_empty() && want != code.trim() {
                let _ = out.write_all(b"ERR Falscher Code\n");
                return;
            }
            let catalog = Feeds::catalog(&shared);
            let Some(info) = catalog.iter().find(|f| f.name == feed).cloned() else {
                let _ = out.write_all(b"ERR Feed nicht vorhanden\n");
                return;
            };
            let _ = out.write_all(b"OK\n");
            let _ = out.set_write_timeout(Some(Duration::from_secs(3)));
            let (tx, rx) = bounded::<Packet>(if info.audio { 50 } else { 2 });
            let alive = Arc::new(AtomicBool::new(true));
            if info.audio {
                shared.feeds.audio_subs.lock().entry(feed.clone()).or_default().push(tx);
            } else {
                let start = {
                    let mut hubs = shared.feeds.video.lock();
                    let hub = hubs.entry(feed.clone()).or_default();
                    hub.subs.push((tx, max_w, alive.clone()));
                    !std::mem::replace(&mut hub.running, true)
                };
                if start {
                    let sh = shared.clone();
                    let f = feed.clone();
                    std::thread::spawn(move || video_encoder(sh, f));
                }
            }
            *shared.feeds.viewers.lock().entry(feed.clone()).or_default() += 1;
            shared.log(format!("Superquelle: {peer} sieht „{feed}“"));
            // Leser im Hintergrund, damit ein Verbindungsabbruch bemerkt wird.
            {
                let a = alive.clone();
                let mut r = reader;
                std::thread::spawn(move || {
                    let mut b = [0u8; 64];
                    let _ = r.get_mut().set_read_timeout(None);
                    loop {
                        match r.read(&mut b) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {}
                        }
                    }
                    a.store(false, Ordering::Relaxed);
                });
            }
            while alive.load(Ordering::Relaxed) {
                match rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(pkt) => {
                        if out.write_all(&pkt).is_err() {
                            break;
                        }
                        shared.feeds.sent_bytes.fetch_add(pkt.len() as u64, Ordering::Relaxed);
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                    Err(_) => break,
                }
            }
            alive.store(false, Ordering::Relaxed);
            if let Some(n) = shared.feeds.viewers.lock().get_mut(&feed) {
                *n = n.saturating_sub(1);
            }
        }
    }
}

/// Kodiert einen Bild-Feed, solange jemand zusieht.
fn video_encoder(shared: Arc<Shared>, feed: String) {
    let mut resizer = fast_image_resize::Resizer::new();
    let mut scratch = Vec::new();
    let mut copy = Vec::new();
    let mut last_seq = 0u64;
    loop {
        let (max_w, any) = {
            let mut hubs = shared.feeds.video.lock();
            let Some(hub) = hubs.get_mut(&feed) else { return };
            hub.subs.retain(|(_, _, alive)| alive.load(Ordering::Relaxed));
            if hub.subs.is_empty() {
                hub.running = false;
                if feed == PROGRAM_FEED {
                    shared.feeds.program_wanted.store(false, Ordering::Relaxed);
                }
                return;
            }
            (hub.subs.iter().map(|(_, w, _)| if *w == 0 { u32::MAX } else { *w }).max().unwrap_or(0), true)
        };
        let _ = any;
        let (quality, fps) = {
            let p = shared.project.read();
            (p.settings.feeds.quality, p.settings.fps.clamp(10, 60))
        };
        let slot = if feed == PROGRAM_FEED {
            shared.feeds.program_wanted.store(true, Ordering::Relaxed);
            Some(shared.feeds.program.clone())
        } else {
            shared.feeds.slots.lock().get(&feed).cloned()
        };
        let mut sent = false;
        if let Some(slot) = slot {
            let frame = {
                let g = slot.frame.lock();
                match g.as_ref() {
                    Some(f) if f.seq != last_seq && f.w > 0 => {
                        last_seq = f.seq;
                        copy.clear();
                        copy.extend_from_slice(&f.data);
                        Some((f.w, f.h))
                    }
                    _ => None,
                }
            };
            if let Some((w, h)) = frame {
                let mw = if max_w == u32::MAX { 0 } else { max_w };
                if let Some((jpg, tw, th)) = encode_jpeg(&copy, w, h, mw, quality, &mut resizer, &mut scratch) {
                    let pkt = Arc::new(packet(KIND_VIDEO, tw as u16, th as u16, &jpg));
                    let hubs = shared.feeds.video.lock();
                    if let Some(hub) = hubs.get(&feed) {
                        for (tx, _, _) in &hub.subs {
                            let _ = tx.try_send(pkt.clone()); // voll = Bild auslassen (geringe Verzögerung)
                        }
                    }
                    sent = true;
                }
            }
        }
        std::thread::sleep(if sent { Duration::from_millis((1000 / fps as u64).saturating_sub(8).max(2)) } else { Duration::from_millis(4) });
    }
}

// ---------------------------------------------------------------- Empfänger

fn discovery_listener(shared: Arc<Shared>) {
    let sock = match UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) {
        Ok(s) => s,
        Err(e) => {
            shared.log(format!("Automatische Suche nicht möglich (Port {DISCOVERY_PORT} belegt): {e}"));
            return;
        }
    };
    let _ = sock.set_read_timeout(Some(Duration::from_secs(1)));
    let mut buf = vec![0u8; 65_000];
    loop {
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            if let Ok(b) = serde_json::from_slice::<Beacon>(&buf[..n]) {
                if b.app == MAGIC {
                    let addr = SocketAddr::new(from.ip(), b.port);
                    shared.feeds.found.lock().insert(addr, Found { addr, beacon: b, seen: Instant::now() });
                }
            }
        }
        shared.feeds.found.lock().retain(|_, f| f.seen.elapsed() < Duration::from_secs(5));
    }
}

fn parse_addr(host: &str) -> Result<SocketAddr, String> {
    use std::net::ToSocketAddrs;
    let h = if host.contains(':') { host.to_string() } else { format!("{host}:{PORT}") };
    h.to_socket_addrs().map_err(|e| format!("Adresse „{host}“ ungültig: {e}"))?.next().ok_or_else(|| format!("Adresse „{host}“ nicht gefunden"))
}

/// Fragt die Liste der Feeds einer Superquelle ab.
pub fn list(host: &str) -> Result<Beacon, String> {
    let addr = parse_addr(host)?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| format!("Keine Verbindung zu {addr}: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok();
    s.write_all(b"{\"t\":\"List\"}\n").map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).map_err(|e| e.to_string())?;
    serde_json::from_str(line.trim()).map_err(|_| "Antwort ist keine mlgrt-Superquelle".into())
}

fn subscribe(host: &str, feed: &str, max_w: u32, code: &str) -> Result<BufReader<TcpStream>, String> {
    let addr = parse_addr(host)?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| format!("Keine Verbindung: {e}"))?;
    let _ = s.set_nodelay(true);
    let req = Request::Sub { feed: feed.into(), max_w, code: code.into() };
    s.write_all(serde_json::to_string(&req).unwrap_or_default().as_bytes()).map_err(|e| e.to_string())?;
    s.write_all(b"\n").map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut r = BufReader::new(s);
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| e.to_string())?;
    let line = line.trim();
    if line != "OK" {
        return Err(line.strip_prefix("ERR ").unwrap_or(line).to_string());
    }
    Ok(r)
}

fn read_packet(r: &mut BufReader<TcpStream>, buf: &mut Vec<u8>) -> std::io::Result<(u8, u16, u16)> {
    let mut head = [0u8; 17];
    r.read_exact(&mut head)?;
    let kind = head[0];
    let len = u32::from_le_bytes(head[1..5].try_into().unwrap()) as usize;
    if len > 64 * 1024 * 1024 {
        return Err(std::io::Error::other("Paket zu groß"));
    }
    let w = u16::from_le_bytes(head[13..15].try_into().unwrap());
    let h = u16::from_le_bytes(head[15..17].try_into().unwrap());
    buf.resize(len, 0);
    r.read_exact(buf)?;
    Ok((kind, w, h))
}

/// Startet eine Netzwerk-Bildquelle (Empfänger). Gibt eine Stopp-Funktion zurück.
pub fn start_video(host: String, feed: String, code: String, slot: Arc<SourceSlot>) -> Box<dyn FnOnce() + Send> {
    let stop = Arc::new(AtomicBool::new(false));
    let st = stop.clone();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        while !st.load(Ordering::Relaxed) {
            slot.set_status(format!("Verbinde mit {host} …"));
            match subscribe(&host, &feed, 0, &code) {
                Ok(mut r) => {
                    let mut frames = 0u32;
                    let mut t = Instant::now();
                    slot.set_status("Verbunden");
                    while !st.load(Ordering::Relaxed) {
                        match read_packet(&mut r, &mut buf) {
                            Ok((KIND_VIDEO, _, _)) => {
                                if let Some((w, h, data)) = decode_jpeg(&buf) {
                                    slot.put_with(w, h, false, |d| {
                                        *d = data;
                                    });
                                    frames += 1;
                                }
                                if t.elapsed() >= Duration::from_secs(2) {
                                    slot.set_status(format!("Live von {host} · {:.0} Bilder/s", frames as f32 / t.elapsed().as_secs_f32()));
                                    frames = 0;
                                    t = Instant::now();
                                }
                            }
                            Ok(_) => {}
                            Err(e) => {
                                slot.set_status(format!("Verbindung unterbrochen: {e}"));
                                break;
                            }
                        }
                    }
                }
                Err(e) => slot.set_status(format!("{host}: {e}")),
            }
            for _ in 0..20 {
                if st.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });
    Box::new(move || stop.store(true, Ordering::Relaxed))
}

/// Netzwerk-Ton (Empfänger): liefert 48-kHz-Stereo an `push`. Läuft, bis `stop` gesetzt wird.
pub fn start_audio(host: String, feed: String, code: String, stop: Arc<AtomicBool>, status: Arc<Mutex<String>>, push: impl Fn(&[f32]) + Send + 'static) {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut pcm: Vec<f32> = Vec::new();
        while !stop.load(Ordering::Relaxed) {
            *status.lock() = format!("Verbinde mit {host} …");
            match subscribe(&host, &feed, 0, &code) {
                Ok(mut r) => {
                    *status.lock() = String::new();
                    while !stop.load(Ordering::Relaxed) {
                        match read_packet(&mut r, &mut buf) {
                            Ok((KIND_AUDIO, _, _)) => {
                                pcm.clear();
                                pcm.extend(buf.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
                                push(&pcm);
                            }
                            Ok(_) => {}
                            Err(e) => {
                                *status.lock() = format!("Verbindung unterbrochen: {e}");
                                break;
                            }
                        }
                    }
                }
                Err(e) => *status.lock() = format!("{host}: {e}"),
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

#[allow(dead_code)]
pub fn channel_pair() -> (Sender<Packet>, Receiver<Packet>) {
    bounded(4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Project, SourceKind};

    #[test]
    fn jpeg_roundtrip_keeps_size_and_colors() {
        let (w, h) = (64u32, 36u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for px in rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[200, 40, 40, 255]);
        }
        let mut rz = fast_image_resize::Resizer::new();
        let mut scratch = vec![];
        let (jpg, tw, th) = encode_jpeg(&rgba, w, h, 0, 85, &mut rz, &mut scratch).unwrap();
        assert_eq!((tw, th), (w, h));
        let (dw, dh, data) = decode_jpeg(&jpg).unwrap();
        assert_eq!((dw, dh), (w, h));
        assert!((data[0] as i32 - 200).abs() < 12 && (data[1] as i32 - 40).abs() < 12);
        // Verkleinern auf maximale Breite
        let (_, tw, th) = encode_jpeg(&rgba, w, h, 32, 85, &mut rz, &mut scratch).unwrap();
        assert_eq!((tw, th), (32, 18));
    }

    #[test]
    fn superquelle_sends_video_and_audio_to_receiver() {
        // Superquelle mit einem freigegebenen Testbild und Programm-Ton.
        let mut p = Project::default_project();
        p.settings.feeds.enabled = true;
        p.settings.feeds.port = 47_931;
        p.settings.feeds.share_program = false;
        p.settings.feeds.share_program_audio = true;
        p.settings.feeds.shares.push(crate::model::Share { id: 1, name: "HDMI 1".into(), source: SourceKind::TestPattern, audio_track: None, backup: Default::default() });
        p.settings.feeds.code = "abc".into();
        let server = Shared::new(p);
        let slot = Arc::new(SourceSlot::default());
        server.feeds.slots.lock().insert("HDMI 1".into(), slot.clone());
        spawn(server.clone());
        let t = Instant::now();
        while !server.feeds.server_running.load(Ordering::Relaxed) && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        // Katalog
        let b = list("127.0.0.1:47931").unwrap();
        assert!(b.feeds.iter().any(|f| f.name == "HDMI 1" && !f.audio));
        assert!(b.needs_code);
        // Falscher Code
        assert!(subscribe("127.0.0.1:47931", "HDMI 1", 0, "falsch").is_err());
        // Bild empfangen
        let rx_slot = Arc::new(SourceSlot::default());
        let stop = start_video("127.0.0.1:47931".into(), "HDMI 1".into(), "abc".into(), rx_slot.clone());
        let mut seq = 0;
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(8) {
            seq += 1;
            slot.put(160, 90, vec![(seq % 255) as u8; 160 * 90 * 4], false);
            std::thread::sleep(Duration::from_millis(30));
            if rx_slot.frame.lock().as_ref().is_some_and(|f| f.w == 160 && f.h == 90) {
                break;
            }
        }
        assert!(rx_slot.frame.lock().as_ref().is_some_and(|f| f.w == 160 && f.h == 90), "kein Bild angekommen: {}", rx_slot.status.lock());
        stop();
        // Ton empfangen
        let got = Arc::new(Mutex::new(0usize));
        let g2 = got.clone();
        let astop = Arc::new(AtomicBool::new(false));
        start_audio("127.0.0.1:47931".into(), PROGRAM_AUDIO.into(), "abc".into(), astop.clone(), Arc::new(Mutex::new(String::new())), move |pcm| *g2.lock() += pcm.len());
        let t = Instant::now();
        while *got.lock() < 960 * 5 && t.elapsed() < Duration::from_secs(8) {
            server.feeds.push_audio(PROGRAM_AUDIO, &[0.1; 960]);
            std::thread::sleep(Duration::from_millis(10));
        }
        astop.store(true, Ordering::Relaxed);
        assert!(*got.lock() >= 960 * 5);
    }
}
