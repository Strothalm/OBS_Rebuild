//! Zusammenarbeit über Kabel/LAN oder Internet.
//!
//! Ein Gerät ist Gastgeber, die anderen verbinden sich mit seiner Adresse und dem Raumcode.
//! Szenen, Quellen und die aktive Szene werden zwischen allen Geräten abgeglichen; wer zuletzt
//! ändert, gewinnt. Außerdem lassen sich Pakete (ausgewählte Szenen) direkt verschicken.
//! Audio-Spuren und Einstellungen (Streamschlüssel!) bleiben auf jedem Gerät für sich.

use crate::exchange::Package;
use crate::model::Scene;
use crate::shared::Shared;
use crossbeam_channel::{unbounded, Receiver, Sender};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const DEFAULT_PORT: u16 = 47_800;
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "t")]
enum Msg {
    Hello { name: String, code: String, version: u32 },
    Welcome { host: String },
    Reject { reason: String },
    State { from: String, scenes: Vec<Scene>, active: usize },
    Offer { from: String, package: Package },
    Peers { names: Vec<String> },
    Bye,
}

#[derive(Clone, PartialEq)]
pub enum Mode {
    Off,
    Hosting,
    Connecting,
    Connected,
}

#[derive(Clone)]
pub struct NetView {
    pub mode: Mode,
    pub peers: Vec<String>,
    pub error: Option<String>,
    pub host_name: String,
    pub live_sync: bool,
    pub local_ips: Vec<String>,
    pub port: u16,
}

impl Default for NetView {
    fn default() -> Self {
        Self { mode: Mode::Off, peers: vec![], error: None, host_name: String::new(), live_sync: true, local_ips: vec![], port: DEFAULT_PORT }
    }
}

pub enum Cmd {
    Host { name: String, code: String, port: u16 },
    Join { name: String, code: String, addr: String },
    Stop,
    SendPackage(Package),
}

pub struct Net {
    pub view: Mutex<NetView>,
    pub offers: Mutex<Vec<(String, Package)>>,
    tx: Sender<Cmd>,
}

impl Net {
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

pub fn spawn(shared: Arc<Shared>) -> Arc<Net> {
    let (tx, rx) = unbounded();
    let net = Arc::new(Net { view: Mutex::new(NetView::default()), offers: Mutex::new(vec![]), tx });
    let n2 = net.clone();
    std::thread::Builder::new().name("net".into()).spawn(move || run(shared, n2, rx)).expect("Netz-Thread");
    net
}

/// Eigene IPv4-Adressen aller Netzwerkkarten (LAN, WLAN, USB-Adapter), ohne Loopback.
pub fn local_ips() -> Vec<String> {
    let mut v: Vec<String> = if_addrs::get_if_addrs()
        .map(|l| {
            l.into_iter()
                .filter(|i| !i.is_loopback())
                .filter_map(|i| match i.addr {
                    if_addrs::IfAddr::V4(a) => Some(format!("{} ({})", a.ip, i.name)),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Broadcast-Adressen aller IPv4-Netzwerkkarten (für die automatische Suche).
pub fn broadcast_addrs() -> Vec<std::net::Ipv4Addr> {
    let mut v: Vec<std::net::Ipv4Addr> = if_addrs::get_if_addrs()
        .map(|l| {
            l.into_iter()
                .filter(|i| !i.is_loopback())
                .filter_map(|i| match i.addr {
                    if_addrs::IfAddr::V4(a) => Some(a.broadcast.unwrap_or_else(|| {
                        let ip = u32::from(a.ip);
                        let mask = u32::from(a.netmask);
                        std::net::Ipv4Addr::from(ip | !mask)
                    })),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    v.push(std::net::Ipv4Addr::BROADCAST);
    v.sort();
    v.dedup();
    v
}

struct Peer {
    name: String,
    tx: Sender<String>,
}

enum Event {
    Incoming(u64, Msg),
    Joined(u64, String, Sender<String>),
    Left(u64),
}

fn spawn_conn(id: u64, stream: TcpStream, ev: Sender<Event>, announce: bool) -> Sender<String> {
    let (wtx, wrx): (Sender<String>, Receiver<String>) = unbounded();
    if announce {
        // Erst anmelden, dann lesen: sonst könnte das „Hello“ vor der Anmeldung ankommen.
        let _ = ev.send(Event::Joined(id, String::new(), wtx.clone()));
    }
    let mut ws = stream.try_clone().expect("Socket klonen");
    std::thread::spawn(move || {
        for line in wrx {
            if ws.write_all(line.as_bytes()).is_err() || ws.write_all(b"\n").is_err() {
                break;
            }
        }
        let _ = ws.shutdown(std::net::Shutdown::Both);
    });
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if let Ok(m) = serde_json::from_str::<Msg>(line.trim_end()) {
                        if ev.send(Event::Incoming(id, m)).is_err() {
                            break;
                        }
                    }
                }
            }
        }
        let _ = ev.send(Event::Left(id));
    });
    wtx
}

fn enc(m: &Msg) -> String {
    serde_json::to_string(m).unwrap_or_default()
}

fn snapshot(shared: &Shared) -> (String, Vec<Scene>, usize) {
    let p = shared.project.read();
    let key = serde_json::to_string(&(&p.scenes, p.active)).unwrap_or_default();
    (key, p.scenes.clone(), p.active)
}

fn apply_state(shared: &Shared, scenes: Vec<Scene>, active: usize) -> String {
    let mut p = shared.project.write();
    p.active = active.min(scenes.len().saturating_sub(1));
    p.scenes = scenes;
    let key = serde_json::to_string(&(&p.scenes, p.active)).unwrap_or_default();
    drop(p);
    shared.touch();
    key
}

fn run(shared: Arc<Shared>, net: Arc<Net>, rx: Receiver<Cmd>) {
    let (ev_tx, ev_rx) = unbounded::<Event>();
    let mut peers: HashMap<u64, Peer> = HashMap::new();
    let mut host_conn: Option<Sender<String>> = None; // als Gast: Verbindung zum Gastgeber
    let mut hosting: Option<(String, String)> = None; // (eigener Name, Code)
    let mut my_name = String::new();
    let mut last_key = String::new();
    let mut last_rev = 0u64;
    let mut last_sent = Instant::now();
    let mut listener_stop: Option<Arc<std::sync::atomic::AtomicBool>> = None;

    let set_view = |f: &dyn Fn(&mut NetView)| {
        f(&mut net.view.lock());
        shared.request_repaint();
    };

    loop {
        // Befehle der Oberfläche
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Cmd::Host { name, code, port } => {
                    if let Some(s) = listener_stop.take() {
                        s.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    match TcpListener::bind(("0.0.0.0", port)) {
                        Ok(l) => {
                            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
                            listener_stop = Some(stop.clone());
                            let ev = ev_tx.clone();
                            let _ = l.set_nonblocking(true);
                            let mut id_base = 1_000_000u64;
                            std::thread::spawn(move || {
                                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                                    match l.accept() {
                                        Ok((s, _)) => {
                                            let _ = s.set_nonblocking(false);
                                            let _ = s.set_nodelay(true);
                                            id_base += 1;
                                            spawn_conn(id_base, s, ev.clone(), true);
                                        }
                                        Err(_) => std::thread::sleep(Duration::from_millis(100)),
                                    }
                                }
                            });
                            my_name = name.clone();
                            hosting = Some((name.clone(), code));
                            last_key = snapshot(&shared).0;
                            set_view(&|v| {
                                v.mode = Mode::Hosting;
                                v.error = None;
                                v.peers.clear();
                                v.host_name = name.clone();
                                v.local_ips = local_ips();
                                v.port = port;
                            });
                            shared.log(format!("Zusammenarbeit: Gastgeber auf Port {port}"));
                        }
                        Err(e) => set_view(&|v| v.error = Some(format!("Port {port} lässt sich nicht öffnen: {e}"))),
                    }
                }
                Cmd::Join { name, code, addr } => {
                    let addr = if addr.contains(':') { addr } else { format!("{addr}:{DEFAULT_PORT}") };
                    set_view(&|v| {
                        v.mode = Mode::Connecting;
                        v.error = None;
                    });
                    let res = addr
                        .parse::<std::net::SocketAddr>()
                        .map_err(|e| e.to_string())
                        .and_then(|a| TcpStream::connect_timeout(&a, Duration::from_secs(6)).map_err(|e| e.to_string()))
                        .or_else(|_| TcpStream::connect(&addr).map_err(|e| e.to_string()));
                    match res {
                        Ok(s) => {
                            let _ = s.set_nodelay(true);
                            let tx = spawn_conn(0, s, ev_tx.clone(), false);
                            let _ = tx.send(enc(&Msg::Hello { name: name.clone(), code, version: VERSION }));
                            host_conn = Some(tx);
                            my_name = name;
                        }
                        Err(e) => set_view(&|v| {
                            v.mode = Mode::Off;
                            v.error = Some(format!("Verbindung zu {addr} fehlgeschlagen: {e}"));
                        }),
                    }
                }
                Cmd::Stop => {
                    if let Some(s) = listener_stop.take() {
                        s.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    for p in peers.values() {
                        let _ = p.tx.send(enc(&Msg::Bye));
                    }
                    if let Some(h) = host_conn.take() {
                        let _ = h.send(enc(&Msg::Bye));
                    }
                    peers.clear();
                    hosting = None;
                    set_view(&|v| {
                        v.mode = Mode::Off;
                        v.peers.clear();
                    });
                }
                Cmd::SendPackage(pkg) => {
                    let line = enc(&Msg::Offer { from: my_name.clone(), package: pkg });
                    if let Some(h) = &host_conn {
                        let _ = h.send(line.clone());
                    }
                    for p in peers.values() {
                        let _ = p.tx.send(line.clone());
                    }
                }
            }
        }

        // Netzwerk-Ereignisse
        while let Ok(ev) = ev_rx.recv_timeout(Duration::from_millis(60)) {
            let live = net.view.lock().live_sync;
            match ev {
                Event::Joined(id, name, tx) => {
                    peers.insert(id, Peer { name, tx });
                }
                Event::Left(id) => {
                    if id == 0 {
                        host_conn = None;
                        set_view(&|v| {
                            if v.mode != Mode::Off {
                                v.error = Some("Verbindung zum Gastgeber getrennt".into());
                            }
                            v.mode = Mode::Off;
                            v.peers.clear();
                        });
                    } else if peers.remove(&id).is_some() {
                        let names: Vec<String> = peers.values().filter(|p| !p.name.is_empty()).map(|p| p.name.clone()).collect();
                        broadcast(&peers, None, &Msg::Peers { names: names.clone() });
                        set_view(&|v| v.peers = names.clone());
                    }
                }
                Event::Incoming(id, msg) => match msg {
                    // --- beim Gastgeber
                    Msg::Hello { name, code, version } if id != 0 => {
                        let Some((host_name, my_code)) = &hosting else { continue };
                        let Some(peer) = peers.get_mut(&id) else { continue };
                        if version != VERSION {
                            let _ = peer.tx.send(enc(&Msg::Reject { reason: "Unterschiedliche mlgrt-Broadcast-Versionen".into() }));
                            continue;
                        }
                        if !my_code.is_empty() && *my_code != code {
                            let _ = peer.tx.send(enc(&Msg::Reject { reason: "Falscher Raumcode".into() }));
                            continue;
                        }
                        peer.name = if name.trim().is_empty() { format!("Gerät {id}") } else { name };
                        let _ = peer.tx.send(enc(&Msg::Welcome { host: host_name.clone() }));
                        let (_, scenes, active) = snapshot(&shared);
                        let _ = peer.tx.send(enc(&Msg::State { from: host_name.clone(), scenes, active }));
                        let names: Vec<String> = peers.values().filter(|p| !p.name.is_empty()).map(|p| p.name.clone()).collect();
                        broadcast(&peers, None, &Msg::Peers { names: names.clone() });
                        set_view(&|v| v.peers = names.clone());
                        shared.log(format!("Zusammenarbeit: {} ist beigetreten", peers[&id].name));
                    }
                    Msg::State { from, scenes, active } => {
                        let authed = id == 0 || peers.get(&id).is_some_and(|p| !p.name.is_empty());
                        if !authed {
                            continue;
                        }
                        if live || id == 0 {
                            last_key = apply_state(&shared, scenes.clone(), active);
                            last_rev = shared.rev();
                        }
                        if hosting.is_some() {
                            broadcast(&peers, Some(id), &Msg::State { from, scenes, active });
                        }
                    }
                    Msg::Offer { from, package } => {
                        let authed = id == 0 || peers.get(&id).is_some_and(|p| !p.name.is_empty());
                        if !authed {
                            continue;
                        }
                        if hosting.is_some() {
                            broadcast(&peers, Some(id), &Msg::Offer { from: from.clone(), package: package.clone() });
                        }
                        net.offers.lock().push((from, package));
                        shared.request_repaint();
                    }
                    // --- beim Gast
                    Msg::Welcome { host } if id == 0 => {
                        // Vor dem Übernehmen das eigene Projekt sichern.
                        crate::storage::backup_project(&shared.project.read());
                        set_view(&|v| {
                            v.mode = Mode::Connected;
                            v.host_name = host.clone();
                            v.error = None;
                        });
                        shared.log(format!("Zusammenarbeit: verbunden mit {host}"));
                    }
                    Msg::Reject { reason } if id == 0 => {
                        host_conn = None;
                        set_view(&|v| {
                            v.mode = Mode::Off;
                            v.error = Some(reason.clone());
                        });
                    }
                    Msg::Peers { names } if id == 0 => set_view(&|v| v.peers = names.clone()),
                    Msg::Bye if id == 0 => {
                        host_conn = None;
                        set_view(&|v| {
                            v.mode = Mode::Off;
                            v.error = Some("Der Gastgeber hat die Sitzung beendet".into());
                            v.peers.clear();
                        });
                    }
                    _ => {}
                },
            }
        }

        // Eigene Änderungen verteilen (höchstens 20-mal pro Sekunde).
        let active_session = hosting.is_some() || host_conn.is_some();
        let live = net.view.lock().live_sync;
        if active_session && live && shared.rev() != last_rev && last_sent.elapsed() >= Duration::from_millis(50) {
            last_rev = shared.rev();
            let (key, scenes, active) = snapshot(&shared);
            if key != last_key {
                last_key = key;
                last_sent = Instant::now();
                let m = Msg::State { from: my_name.clone(), scenes, active };
                if let Some(h) = &host_conn {
                    let _ = h.send(enc(&m));
                }
                broadcast(&peers, None, &m);
            }
        }
    }
}

fn broadcast(peers: &HashMap<u64, Peer>, except: Option<u64>, m: &Msg) {
    let line = enc(m);
    for (id, p) in peers {
        if Some(*id) != except && !p.name.is_empty() {
            let _ = p.tx.send(line.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Project;

    fn wait(cond: impl Fn() -> bool) -> bool {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(5) {
            if cond() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        false
    }

    #[test]
    fn two_devices_sync_scenes_and_offers() {
        let a = Shared::new(Project::default_project());
        let b = Shared::new(Project::default_project());
        let na = spawn(a.clone());
        let nb = spawn(b.clone());
        let port = 47_911;
        na.send(Cmd::Host { name: "PC".into(), code: "1234".into(), port });
        assert!(wait(|| na.view.lock().mode == Mode::Hosting));

        // Falscher Code wird abgelehnt.
        nb.send(Cmd::Join { name: "Laptop".into(), code: "0000".into(), addr: format!("127.0.0.1:{port}") });
        assert!(wait(|| nb.view.lock().error.as_deref() == Some("Falscher Raumcode")));

        nb.send(Cmd::Join { name: "Laptop".into(), code: "1234".into(), addr: format!("127.0.0.1:{port}") });
        assert!(wait(|| nb.view.lock().mode == Mode::Connected));
        assert!(wait(|| na.view.lock().peers == vec!["Laptop".to_string()]));

        // Laptop wechselt die Szene und benennt um → PC übernimmt.
        {
            let mut p = b.project.write();
            p.active = 1;
            p.scenes[0].name = "Vom Laptop".into();
        }
        b.touch();
        assert!(wait(|| {
            let p = a.project.read();
            p.active == 1 && p.scenes[0].name == "Vom Laptop"
        }));

        // PC schiebt eine Quelle → Laptop übernimmt.
        {
            let mut p = a.project.write();
            p.scenes[0].items[0].x = 123.0;
        }
        a.touch();
        assert!(wait(|| b.project.read().scenes[0].items[0].x == 123.0));

        // Paket verschicken.
        let pkg = {
            let p = a.project.read();
            crate::exchange::make_package(&p, &[p.scenes[1].id], false, "PC")
        };
        na.send(Cmd::SendPackage(pkg));
        assert!(wait(|| nb.offers.lock().len() == 1));
        na.send(Cmd::Stop);
        assert!(wait(|| nb.view.lock().mode == Mode::Off));
    }
}
