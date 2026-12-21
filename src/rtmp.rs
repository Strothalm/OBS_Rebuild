//! Schlanker RTMP-Sender (ohne ffmpeg): Handshake, connect/createStream/publish, FLV-Video (H.264)
//! und -Audio (AAC). Wird auf dem iPad benutzt, wo kein ffmpeg laufen darf.

#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

// ---------------------------------------------------------------- AMF0

#[derive(Clone, Debug, PartialEq)]
pub enum Amf {
    Num(f64),
    Bool(bool),
    Str(String),
    Obj(Vec<(String, Amf)>),
    Null,
    Undefined,
    EcmaArray(Vec<(String, Amf)>),
}

impl Amf {
    pub fn write(&self, out: &mut Vec<u8>) {
        match self {
            Amf::Num(n) => {
                out.push(0);
                out.extend_from_slice(&n.to_be_bytes());
            }
            Amf::Bool(b) => {
                out.push(1);
                out.push(*b as u8);
            }
            Amf::Str(s) => {
                out.push(2);
                out.extend_from_slice(&(s.len() as u16).to_be_bytes());
                out.extend_from_slice(s.as_bytes());
            }
            Amf::Obj(props) | Amf::EcmaArray(props) => {
                if let Amf::EcmaArray(_) = self {
                    out.push(8);
                    out.extend_from_slice(&(props.len() as u32).to_be_bytes());
                } else {
                    out.push(3);
                }
                for (k, v) in props {
                    out.extend_from_slice(&(k.len() as u16).to_be_bytes());
                    out.extend_from_slice(k.as_bytes());
                    v.write(out);
                }
                out.extend_from_slice(&[0, 0, 9]);
            }
            Amf::Null => out.push(5),
            Amf::Undefined => out.push(6),
        }
    }

    /// Liest einen Wert; gibt (Wert, verbrauchte Bytes) zurück.
    pub fn read(b: &[u8]) -> Option<(Amf, usize)> {
        let t = *b.first()?;
        let rd_str = |b: &[u8]| -> Option<(String, usize)> {
            let n = u16::from_be_bytes([*b.first()?, *b.get(1)?]) as usize;
            Some((String::from_utf8_lossy(b.get(2..2 + n)?).to_string(), 2 + n))
        };
        let rd_props = |b: &[u8]| -> Option<(Vec<(String, Amf)>, usize)> {
            let mut i = 0;
            let mut v = vec![];
            loop {
                if b.get(i..i + 3)? == [0, 0, 9] {
                    return Some((v, i + 3));
                }
                let (k, n) = rd_str(&b[i..])?;
                i += n;
                let (val, n) = Amf::read(&b[i..])?;
                i += n;
                v.push((k, val));
            }
        };
        match t {
            0 => Some((Amf::Num(f64::from_be_bytes(b.get(1..9)?.try_into().ok()?)), 9)),
            1 => Some((Amf::Bool(*b.get(1)? != 0), 2)),
            2 => rd_str(&b[1..]).map(|(s, n)| (Amf::Str(s), 1 + n)),
            3 => rd_props(&b[1..]).map(|(p, n)| (Amf::Obj(p), 1 + n)),
            5 => Some((Amf::Null, 1)),
            6 => Some((Amf::Undefined, 1)),
            8 => rd_props(b.get(5..)?).map(|(p, n)| (Amf::EcmaArray(p), 5 + n)),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Amf> {
        match self {
            Amf::Obj(p) | Amf::EcmaArray(p) => p.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

pub fn amf_all(mut b: &[u8]) -> Vec<Amf> {
    let mut v = vec![];
    while let Some((a, n)) = Amf::read(b) {
        v.push(a);
        b = &b[n..];
    }
    v
}

// ---------------------------------------------------------------- Adresse

/// rtmp://host[:port]/app[/…]/schlüssel → (host, port, app, tcUrl, schlüssel, tls)
pub fn parse_url(url: &str) -> Result<(String, u16, String, String, String, bool), String> {
    let (tls, rest) = if let Some(r) = url.strip_prefix("rtmps://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("rtmp://") {
        (false, r)
    } else {
        return Err("Adresse muss mit rtmp:// oder rtmps:// beginnen".into());
    };
    let (hostport, path) = rest.split_once('/').ok_or("Adresse ohne App-Pfad")?;
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().map_err(|_| "Ungültiger Port")?),
        None => (hostport.to_string(), if tls { 443 } else { 1935 }),
    };
    let path = path.trim_end_matches('/');
    let (app, key) = path.rsplit_once('/').ok_or("Stream-Schlüssel fehlt")?;
    if key.is_empty() {
        return Err("Stream-Schlüssel fehlt".into());
    }
    let tc = format!("{}://{}/{}", if tls { "rtmps" } else { "rtmp" }, hostport, app);
    Ok((host, port, app.to_string(), tc, key.to_string(), tls))
}

// ---------------------------------------------------------------- Verbindung

pub trait Conn: Read + Write + Send {}
impl<T: Read + Write + Send> Conn for T {}

struct InHeader {
    ts: u32,
    len: usize,
    typ: u8,
    sid: u32,
    buf: Vec<u8>,
}

pub struct Rtmp {
    io: Box<dyn Conn>,
    in_chunk: usize,
    out_chunk: usize,
    inh: HashMap<u32, InHeader>,
    stream_id: u32,
    txn: f64,
    pub sent: u64,
}

pub struct Message {
    pub typ: u8,
    pub sid: u32,
    pub ts: u32,
    pub data: Vec<u8>,
}

impl Rtmp {
    /// Baut die Verbindung auf und meldet sich zum Senden an.
    pub fn publish(url: &str, connector: impl FnOnce(&str, u16, bool) -> Result<Box<dyn Conn>, String>) -> Result<Rtmp, String> {
        let (host, port, app, tc, key, tls) = parse_url(url)?;
        let io = connector(&host, port, tls)?;
        let mut r = Rtmp { io, in_chunk: 128, out_chunk: 128, inh: HashMap::new(), stream_id: 0, txn: 1.0, sent: 0 };
        r.handshake()?;
        r.set_chunk_size(4096)?;
        r.command(0, "connect", vec![Amf::Obj(vec![
            ("app".into(), Amf::Str(app.clone())),
            ("type".into(), Amf::Str("nonprivate".into())),
            ("flashVer".into(), Amf::Str("FMLE/3.0 (compatible; mlgrt-Broadcast)".into())),
            ("tcUrl".into(), Amf::Str(tc)),
        ])])?;
        r.wait_result(1.0)?;
        r.command(0, "releaseStream", vec![Amf::Null, Amf::Str(key.clone())])?;
        r.command(0, "FCPublish", vec![Amf::Null, Amf::Str(key.clone())])?;
        let t = r.txn;
        r.command(0, "createStream", vec![Amf::Null])?;
        let res = r.wait_result(t)?;
        r.stream_id = match res.get(3) {
            Some(Amf::Num(n)) => *n as u32,
            _ => 1,
        };
        let sid = r.stream_id;
        r.command(sid, "publish", vec![Amf::Null, Amf::Str(key), Amf::Str("live".into())])?;
        // Auf „NetStream.Publish.Start“ warten.
        for _ in 0..50 {
            let m = r.read_message()?;
            if m.typ == 20 {
                let v = amf_all(&m.data);
                if v.first() == Some(&Amf::Str("onStatus".into())) {
                    let code = v.iter().find_map(|a| match a.get("code") {
                        Some(Amf::Str(s)) => Some(s.clone()),
                        _ => None,
                    });
                    match code.as_deref() {
                        Some("NetStream.Publish.Start") => return Ok(r),
                        Some(c) => return Err(format!("Server lehnt ab: {c} (Stream-Schlüssel prüfen)")),
                        None => {}
                    }
                }
                if v.first() == Some(&Amf::Str("_error".into())) {
                    return Err("Server lehnt das Senden ab (Stream-Schlüssel prüfen)".into());
                }
            }
        }
        Err("Server antwortet nicht auf „publish“".into())
    }

    fn handshake(&mut self) -> Result<(), String> {
        let mut c1 = vec![0u8; 1537];
        c1[0] = 3;
        let mut seed: u32 = 0x9e37_79b9;
        for b in c1[9..].iter_mut() {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *b = seed as u8;
        }
        self.io.write_all(&c1).map_err(|e| format!("Senden fehlgeschlagen: {e}"))?;
        let mut s = vec![0u8; 1 + 1536 + 1536];
        self.io.read_exact(&mut s).map_err(|e| format!("Server antwortet nicht (Handshake): {e}"))?;
        // C2 = S1 zurück.
        self.io.write_all(&s[1..1537]).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn set_chunk_size(&mut self, n: u32) -> Result<(), String> {
        self.send(2, 1, 0, 0, &n.to_be_bytes())?;
        self.out_chunk = n as usize;
        Ok(())
    }

    fn command(&mut self, sid: u32, name: &str, args: Vec<Amf>) -> Result<(), String> {
        let mut b = vec![];
        Amf::Str(name.into()).write(&mut b);
        Amf::Num(self.txn).write(&mut b);
        self.txn += 1.0;
        for a in args {
            a.write(&mut b);
        }
        self.send(if sid == 0 { 3 } else { 8 }, 20, sid, 0, &b)
    }

    fn wait_result(&mut self, txn: f64) -> Result<Vec<Amf>, String> {
        for _ in 0..50 {
            let m = self.read_message()?;
            if m.typ == 20 {
                let v = amf_all(&m.data);
                let is_txn = v.get(1) == Some(&Amf::Num(txn));
                match v.first() {
                    Some(Amf::Str(s)) if s == "_result" && is_txn => return Ok(v),
                    Some(Amf::Str(s)) if s == "_error" && is_txn => {
                        let desc = v.iter().find_map(|a| match a.get("description") {
                            Some(Amf::Str(s)) => Some(s.clone()),
                            _ => None,
                        });
                        return Err(format!("Server meldet Fehler: {}", desc.unwrap_or_else(|| "unbekannt".into())));
                    }
                    _ => {}
                }
            }
        }
        Err("Keine Antwort vom Server".into())
    }

    /// Eine Nachricht in Chunks senden (Kopf Typ 0, Folge-Chunks Typ 3).
    pub fn send(&mut self, csid: u8, typ: u8, sid: u32, ts: u32, data: &[u8]) -> Result<(), String> {
        let mut out = Vec::with_capacity(data.len() + 32);
        let ext = ts >= 0xFF_FFFF;
        out.push(csid & 0x3f);
        let t = if ext { 0xFF_FFFF } else { ts };
        out.extend_from_slice(&t.to_be_bytes()[1..]);
        out.extend_from_slice(&(data.len() as u32).to_be_bytes()[1..]);
        out.push(typ);
        out.extend_from_slice(&sid.to_le_bytes());
        if ext {
            out.extend_from_slice(&ts.to_be_bytes());
        }
        for (i, part) in data.chunks(self.out_chunk.max(1)).enumerate() {
            if i > 0 {
                out.push(0xC0 | (csid & 0x3f));
                if ext {
                    out.extend_from_slice(&ts.to_be_bytes());
                }
            }
            out.extend_from_slice(part);
        }
        self.io.write_all(&out).map_err(|e| format!("Verbindung unterbrochen: {e}"))?;
        self.sent += out.len() as u64;
        Ok(())
    }

    fn rd(&mut self, n: usize) -> Result<Vec<u8>, String> {
        let mut b = vec![0u8; n];
        self.io.read_exact(&mut b).map_err(|e| format!("Verbindung unterbrochen: {e}"))?;
        Ok(b)
    }

    pub fn read_message(&mut self) -> Result<Message, String> {
        loop {
            let b0 = self.rd(1)?[0];
            let fmt = b0 >> 6;
            let csid = match b0 & 0x3f {
                0 => 64 + self.rd(1)?[0] as u32,
                1 => {
                    let b = self.rd(2)?;
                    64 + b[0] as u32 + 256 * b[1] as u32
                }
                c => c as u32,
            };
            let h = self.inh.entry(csid).or_insert(InHeader { ts: 0, len: 0, typ: 0, sid: 0, buf: vec![] });
            let _ = h;
            let hdr_len = [11, 7, 3, 0][fmt as usize];
            let hb = self.rd(hdr_len)?;
            let mut ext_needed = false;
            {
                let h = self.inh.get_mut(&csid).unwrap();
                if fmt <= 2 {
                    let t = u32::from_be_bytes([0, hb[0], hb[1], hb[2]]);
                    ext_needed = t == 0xFF_FFFF;
                    if fmt == 0 {
                        h.ts = t;
                    } else {
                        h.ts = h.ts.wrapping_add(t);
                    }
                }
                if fmt <= 1 {
                    h.len = u32::from_be_bytes([0, hb[3], hb[4], hb[5]]) as usize;
                    h.typ = hb[6];
                }
                if fmt == 0 {
                    h.sid = u32::from_le_bytes([hb[7], hb[8], hb[9], hb[10]]);
                }
            }
            if ext_needed {
                let e = self.rd(4)?;
                self.inh.get_mut(&csid).unwrap().ts = u32::from_be_bytes([e[0], e[1], e[2], e[3]]);
            }
            let (len, have) = {
                let h = &self.inh[&csid];
                (h.len, h.buf.len())
            };
            let take = (len - have.min(len)).min(self.in_chunk);
            let part = self.rd(take)?;
            let h = self.inh.get_mut(&csid).unwrap();
            h.buf.extend_from_slice(&part);
            if h.buf.len() >= h.len {
                let m = Message { typ: h.typ, sid: h.sid, ts: h.ts, data: std::mem::take(&mut h.buf) };
                if m.typ == 1 && m.data.len() >= 4 {
                    self.in_chunk = (u32::from_be_bytes([m.data[0], m.data[1], m.data[2], m.data[3]]) & 0x7fff_ffff) as usize;
                }
                return Ok(m);
            }
        }
    }

    pub fn stream_id(&self) -> u32 {
        self.stream_id
    }

    pub fn metadata(&mut self, w: u32, h: u32, fps: u32, vkbps: u32, akbps: u32) -> Result<(), String> {
        let mut b = vec![];
        Amf::Str("@setDataFrame".into()).write(&mut b);
        Amf::Str("onMetaData".into()).write(&mut b);
        Amf::EcmaArray(vec![
            ("width".into(), Amf::Num(w as f64)),
            ("height".into(), Amf::Num(h as f64)),
            ("framerate".into(), Amf::Num(fps as f64)),
            ("videocodecid".into(), Amf::Num(7.0)),
            ("videodatarate".into(), Amf::Num(vkbps as f64)),
            ("audiocodecid".into(), Amf::Num(10.0)),
            ("audiodatarate".into(), Amf::Num(akbps as f64)),
            ("audiosamplerate".into(), Amf::Num(48000.0)),
            ("audiosamplesize".into(), Amf::Num(16.0)),
            ("stereo".into(), Amf::Bool(true)),
            ("encoder".into(), Amf::Str("mlgrt-Broadcast".into())),
        ])
        .write(&mut b);
        let sid = self.stream_id;
        self.send(4, 18, sid, 0, &b)
    }

    /// H.264-Konfiguration (AVCDecoderConfigurationRecord aus SPS/PPS).
    pub fn video_config(&mut self, sps: &[u8], pps: &[u8]) -> Result<(), String> {
        let mut b = vec![0x17, 0, 0, 0, 0];
        b.extend_from_slice(&avcc_record(sps, pps));
        let sid = self.stream_id;
        self.send(6, 9, sid, 0, &b)
    }

    /// Ein Videobild: NAL-Einheiten mit 4-Byte-Längen (AVCC).
    pub fn video(&mut self, ts_ms: u32, key: bool, avcc: &[u8]) -> Result<(), String> {
        let mut b = Vec::with_capacity(avcc.len() + 5);
        b.extend_from_slice(&[if key { 0x17 } else { 0x27 }, 1, 0, 0, 0]);
        b.extend_from_slice(avcc);
        let sid = self.stream_id;
        self.send(6, 9, sid, ts_ms, &b)
    }

    /// AAC-Konfiguration (AudioSpecificConfig).
    pub fn audio_config(&mut self, asc: &[u8]) -> Result<(), String> {
        let mut b = vec![0xAF, 0];
        b.extend_from_slice(asc);
        let sid = self.stream_id;
        self.send(4, 8, sid, 0, &b)
    }

    pub fn audio(&mut self, ts_ms: u32, aac: &[u8]) -> Result<(), String> {
        let mut b = Vec::with_capacity(aac.len() + 2);
        b.extend_from_slice(&[0xAF, 1]);
        b.extend_from_slice(aac);
        let sid = self.stream_id;
        self.send(4, 8, sid, ts_ms, &b)
    }

    /// Eingehende Daten verwerfen (Bestätigungen usw.), ohne zu blockieren.
    pub fn into_parts(self) -> Box<dyn Conn> {
        self.io
    }
}

pub fn avcc_record(sps: &[u8], pps: &[u8]) -> Vec<u8> {
    let mut b = vec![1, *sps.get(1).unwrap_or(&0x4d), *sps.get(2).unwrap_or(&0), *sps.get(3).unwrap_or(&0x29), 0xFF, 0xE1];
    b.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    b.extend_from_slice(sps);
    b.push(1);
    b.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    b.extend_from_slice(pps);
    b
}

/// AudioSpecificConfig für AAC-LC, 48 kHz, Stereo.
pub fn aac_lc_48k_stereo() -> [u8; 2] {
    // Objekttyp 2 (LC), Frequenzindex 3 (48 kHz), 2 Kanäle.
    let v: u16 = (2 << 11) | (3 << 7) | (2 << 3);
    v.to_be_bytes()
}

/// Normale TCP-Verbindung (RTMP).
pub fn tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    use std::net::ToSocketAddrs;
    let addr = (host, port).to_socket_addrs().map_err(|e| format!("Server „{host}“ nicht gefunden: {e}"))?.next().ok_or("Server nicht gefunden")?;
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(8)).map_err(|e| format!("Keine Verbindung zu {host}:{port}: {e}"))?;
    let _ = s.set_nodelay(true);
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
    Ok(s)
}

/// Annex-B (Startcodes) → Liste von NAL-Einheiten.
pub fn split_annexb(b: &[u8]) -> Vec<&[u8]> {
    let mut out = vec![];
    let mut i = 0;
    let mut start = None;
    while i + 3 <= b.len() {
        let sc3 = b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1;
        if sc3 {
            if let Some(s) = start {
                let mut e = i;
                while e > s && b[e - 1] == 0 {
                    e -= 1;
                }
                out.push(&b[s..e]);
            }
            i += 3;
            start = Some(i);
        } else {
            i += 1;
        }
    }
    if let Some(s) = start {
        out.push(&b[s..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_split() {
        let (h, p, app, tc, key, tls) = parse_url("rtmp://a.rtmp.youtube.com/live2/abcd-1234").unwrap();
        assert_eq!((h.as_str(), p, app.as_str(), key.as_str(), tls), ("a.rtmp.youtube.com", 1935, "live2", "abcd-1234", false));
        assert_eq!(tc, "rtmp://a.rtmp.youtube.com/live2");
        let (_, p, app, _, key, tls) = parse_url("rtmps://live-upload.instagram.com:443/rtmp/KEY?s=1").unwrap();
        assert_eq!((p, app.as_str(), key.as_str(), tls), (443, "rtmp", "KEY?s=1", true));
        assert!(parse_url("rtmp://host/app/").is_err());
    }

    #[test]
    fn amf_roundtrip() {
        let v = Amf::Obj(vec![("a".into(), Amf::Num(1.5)), ("b".into(), Amf::Str("x".into())), ("c".into(), Amf::Bool(true))]);
        let mut b = vec![];
        v.write(&mut b);
        Amf::Null.write(&mut b);
        let all = amf_all(&b);
        assert_eq!(all, vec![v, Amf::Null]);
    }

    #[test]
    fn asc() {
        assert_eq!(aac_lc_48k_stereo(), [0x11, 0x90]);
    }

    /// Ende-zu-Ende gegen ffmpeg als RTMP-Server (nur wenn ffmpeg vorhanden ist).
    #[test]
    fn publish_to_ffmpeg() {
        let ff = std::path::PathBuf::from("ffmpeg");
        if std::process::Command::new(&ff).arg("-version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("mlgrt-rtmp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let h264 = dir.join("in.h264");
        let aac = dir.join("in.aac");
        let out = dir.join("out.flv");
        let gen = std::process::Command::new(&ff)
            .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=30", "-t", "2", "-c:v", "libx264", "-bf", "0", "-g", "30", "-f", "h264"])
            .arg(&h264)
            .status();
        if !gen.map(|s| s.success()).unwrap_or(false) {
            return; // kein libx264
        }
        let gen_a = std::process::Command::new(&ff)
            .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "sine=f=440:r=48000", "-ac", "2", "-t", "2", "-c:a", "aac", "-f", "adts"])
            .arg(&aac)
            .status();
        if !gen_a.map(|s| s.success()).unwrap_or(false) {
            return;
        }
        let port = 19350 + (std::process::id() % 500) as u16;
        let mut server = std::process::Command::new(&ff)
            .args(["-y", "-loglevel", "error", "-listen", "1", "-i", &format!("rtmp://127.0.0.1:{port}/live/test"), "-c", "copy"])
            .arg(&out)
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(800));
        let mut r = Rtmp::publish(&format!("rtmp://127.0.0.1:{port}/live/test"), |h, p, _| Ok(Box::new(tcp(h, p)?) as Box<dyn Conn>)).expect("publish");
        r.metadata(320, 240, 30, 500, 128).unwrap();
        let data = std::fs::read(&h264).unwrap();
        let nals = split_annexb(&data);
        let sps = nals.iter().find(|n| n[0] & 0x1f == 7).unwrap();
        let pps = nals.iter().find(|n| n[0] & 0x1f == 8).unwrap();
        r.video_config(sps, pps).unwrap();
        r.audio_config(&aac_lc_48k_stereo()).unwrap();
        // Bilder: alle NALs bis zur nächsten Slice gruppieren.
        let mut frame = vec![];
        let mut n_frames = 0u32;
        let mut key = false;
        let adts = std::fs::read(&aac).unwrap();
        let mut ai = 0usize;
        let mut a_ts = 0f64;
        for nal in nals.iter() {
            let t = nal[0] & 0x1f;
            if t == 7 || t == 8 || t == 6 || t == 9 {
                continue;
            }
            frame.extend_from_slice(&(nal.len() as u32).to_be_bytes());
            frame.extend_from_slice(nal);
            key |= t == 5;
            if t == 1 || t == 5 {
                let ts = n_frames * 1000 / 30;
                r.video(ts, key, &frame).unwrap();
                frame.clear();
                key = false;
                n_frames += 1;
                while a_ts <= ts as f64 && ai + 7 < adts.len() {
                    let len = (((adts[ai + 3] & 3) as usize) << 11) | ((adts[ai + 4] as usize) << 3) | ((adts[ai + 5] as usize) >> 5);
                    let hl = if adts[ai + 1] & 1 == 1 { 7 } else { 9 };
                    r.audio(a_ts as u32, &adts[ai + hl..ai + len]).unwrap();
                    ai += len;
                    a_ts += 1024.0 * 1000.0 / 48000.0;
                }
            }
        }
        drop(r);
        let _ = server.wait();
        let probe = std::process::Command::new(&ff).arg("-i").arg(&out).output().unwrap();
        let info = String::from_utf8_lossy(&probe.stderr).to_string();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(info.contains("h264") && info.contains("320x240"), "Video fehlt: {info}");
        assert!(info.contains("aac") && info.contains("48000"), "Ton fehlt: {info}");
        assert!(n_frames >= 55, "zu wenige Bilder: {n_frames}");
    }
}
