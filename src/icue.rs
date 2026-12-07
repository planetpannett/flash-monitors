//! Switch iCUE profiles live, through Corsair's own Stream Deck plugin.
//!
//! iCUE has no public way to change profiles, but Corsair's iCUE plugin for the Elgato
//! Stream Deck can (its "Profiles" action). Stream Deck plugins are separate programs that
//! talk to the Stream Deck app over a local WebSocket using Elgato's documented protocol.
//!
//! Flash Monitors plays the part of the Stream Deck app: it starts Corsair's plugin, accepts its
//! connection, and "presses" a Profiles button with the profile we want. iCUE keeps running
//! and switches profile immediately. The Stream Deck app itself doesn't need to be running;
//! only the plugin needs to be installed.
use crate::log::trace;
use crate::settings::Profile;
use base64::Engine;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const PLUGIN_UUID: &str = "com.corsair.icue";
const PROFILE_ACTION: &str = "com.corsair.icue.activate-profile";
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const DEVICE_ID: &str = "GAMEMONITOR0000000000000000000001";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Re-apply the game profile once after this long, in case iCUE reverted it.
const REASSERT_AFTER: Duration = Duration::from_secs(8);

fn appdata() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default())
}

fn profiles_dir() -> PathBuf {
    appdata().join("Corsair").join("CUE5").join("profiles")
}

/// Corsair's iCUE plugin as installed by the Stream Deck app.
pub fn find_plugin_dir() -> Option<PathBuf> {
    let p = appdata().join("Elgato").join("StreamDeck").join("Plugins").join("com.corsair.icue.sdPlugin");
    if p.join("icue_streamdeck_plugin.exe").is_file() {
        Some(p)
    } else {
        None
    }
}

fn profile_files() -> Vec<PathBuf> {
    std::fs::read_dir(profiles_dir())
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().map(|x| x.eq_ignore_ascii_case("cueprofiledata")).unwrap_or(false))
                .collect()
        })
        .unwrap_or_default()
}

/// True if iCUE 5 is installed for this user (its profile folder has profiles).
pub fn icue_installed() -> bool {
    !profile_files().is_empty()
}

/// (ok, reason) – why iCUE profile switching is or isn't available on this PC.
pub fn status() -> (bool, &'static str) {
    if !icue_installed() {
        return (false, "iCUE 5 isn't installed");
    }
    if find_plugin_dir().is_none() {
        return (false, "needs Corsair's iCUE plugin for Stream Deck");
    }
    (true, "")
}

fn html_unescape(s: &str) -> String {
    let re = regex::Regex::new(r"&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);").unwrap();
    re.replace_all(s, |c: &regex::Captures| {
        let e = &c[1];
        match e {
            "amp" => "&".to_string(),
            "lt" => "<".to_string(),
            "gt" => ">".to_string(),
            "quot" => "\"".to_string(),
            "apos" => "'".to_string(),
            _ => {
                let n = if let Some(h) = e.strip_prefix("#x") {
                    u32::from_str_radix(h, 16).ok()
                } else {
                    e[1..].parse().ok()
                };
                n.and_then(char::from_u32).map(|c| c.to_string()).unwrap_or_else(|| c[0].to_string())
            }
        }
    })
    .into_owned()
}

/// (name, id) for the iCUE 5 profiles on this PC, read from iCUE's profile files.
pub fn list_profiles() -> Vec<(String, String)> {
    let name_re = regex::Regex::new(r"<name>(.*?)</name>").unwrap();
    let id_re = regex::Regex::new(r"<id>(\{[0-9a-fA-F-]{36}\})</id>").unwrap();
    let mut found = Vec::new();
    for path in profile_files() {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        let head: String = text.split_inclusive('\n').take(40).collect();
        if let (Some(n), Some(i)) = (name_re.captures(&head), id_re.captures(&head)) {
            found.push((html_unescape(&n[1]), i[1].to_string()));
        }
    }
    found.sort_by_key(|(n, _)| n.to_lowercase());
    found
}

// ------------------------------------------------------------------ minimal WebSocket server

fn handshake(sock: &mut TcpStream) -> std::io::Result<()> {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = sock.read(&mut buf)?;
        if n == 0 {
            return Err(std::io::Error::other("closed during handshake"));
        }
        data.extend_from_slice(&buf[..n]);
    }
    let text = String::from_utf8_lossy(&data);
    let key = text
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case("sec-websocket-key").then(|| v.trim().to_string())
        })
        .ok_or_else(|| std::io::Error::other("no Sec-WebSocket-Key"))?;
    let digest = sha1_smol::Sha1::from(format!("{key}{WS_GUID}")).digest().bytes();
    let accept = base64::engine::general_purpose::STANDARD.encode(digest);
    let reply = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    sock.write_all(reply.as_bytes())
}

fn send_frame(sock: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut frame = vec![0x80 | opcode];
    let n = payload.len();
    if n < 126 {
        frame.push(n as u8);
    } else if n < 65536 {
        frame.push(126);
        frame.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(n as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    sock.write_all(&frame)
}

type Writer = Arc<Mutex<Option<TcpStream>>>;

/// Next text message (handles ping/close/fragmentation).
fn recv_message(sock: &mut TcpStream, writer: &Writer) -> std::io::Result<String> {
    let mut message = Vec::new();
    loop {
        let mut hdr = [0u8; 2];
        sock.read_exact(&mut hdr)?;
        let fin = hdr[0] & 0x80 != 0;
        let opcode = hdr[0] & 0x0F;
        let mut len = (hdr[1] & 0x7F) as u64;
        if len == 126 {
            let mut b = [0u8; 2];
            sock.read_exact(&mut b)?;
            len = u16::from_be_bytes(b) as u64;
        } else if len == 127 {
            let mut b = [0u8; 8];
            sock.read_exact(&mut b)?;
            len = u64::from_be_bytes(b);
        }
        let mut mask = [0u8; 4];
        if hdr[1] & 0x80 != 0 {
            sock.read_exact(&mut mask)?;
        }
        if len > 16 * 1024 * 1024 {
            return Err(std::io::Error::other("frame too large"));
        }
        let mut payload = vec![0u8; len as usize];
        sock.read_exact(&mut payload)?;
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
        match opcode {
            0x8 => return Err(std::io::Error::other("closed by plugin")),
            0x9 => {
                if let Ok(mut w) = writer.lock() {
                    if let Some(s) = w.as_mut() {
                        let _ = send_frame(s, 0xA, &payload);
                    }
                }
                continue;
            }
            0xA => continue,
            _ => {}
        }
        message.extend_from_slice(&payload);
        if fin {
            return Ok(String::from_utf8_lossy(&message).into_owned());
        }
    }
}

// ------------------------------------------------------------------ the host

pub struct Host {
    dir: PathBuf,
    child: Option<Child>,
    writer: Writer,
}

fn random_hex() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for i in 0..2u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        out.push_str(&format!("{:016X}", h.finish()));
    }
    out
}

impl Host {
    pub fn new(dir: PathBuf) -> Self {
        Host { dir, child: None, writer: Arc::new(Mutex::new(None)) }
    }

    pub fn running(&mut self) -> bool {
        let connected = self.writer.lock().map(|w| w.is_some()).unwrap_or(false);
        let alive = match self.child.as_mut() {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => false,
        };
        connected && alive
    }

    fn send_json(&self, v: &Value) -> bool {
        let text = v.to_string();
        match self.writer.lock() {
            Ok(mut w) => match w.as_mut() {
                Some(s) => send_frame(s, 0x1, text.as_bytes()).is_ok(),
                None => false,
            },
            Err(_) => false,
        }
    }

    pub fn start(&mut self) -> bool {
        if self.running() {
            return true;
        }
        self.stop();
        let listener = match TcpListener::bind("127.0.0.1:0") {
            Ok(l) => l,
            Err(e) => {
                trace(&format!("iCUE: couldn't open a local port: {e}"));
                return false;
            }
        };
        let port = match listener.local_addr() {
            Ok(a) => a.port(),
            Err(_) => return false,
        };
        let (reg_tx, reg_rx): (Sender<()>, Receiver<()>) = mpsc::channel();
        let writer = self.writer.clone();
        let _ = thread::Builder::new().name("iCUE-plugin".into()).spawn(move || {
            // wait (up to 20 s) for the plugin to connect, then read its messages
            let _ = listener.set_nonblocking(true);
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut sock = loop {
                match listener.accept() {
                    Ok((s, _)) => break s,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(50));
                    }
                    Err(_) => return,
                }
            };
            drop(listener);
            let _ = sock.set_nonblocking(false);
            let _ = sock.set_nodelay(true);
            if let Err(e) = handshake(&mut sock) {
                trace(&format!("iCUE: handshake failed: {e}"));
                return;
            }
            match sock.try_clone() {
                Ok(w) => {
                    if let Ok(mut slot) = writer.lock() {
                        *slot = Some(w);
                    }
                }
                Err(_) => return,
            }
            loop {
                match recv_message(&mut sock, &writer) {
                    Ok(msg) => {
                        let Ok(data) = serde_json::from_str::<Value>(&msg) else { continue };
                        if data.get("event").and_then(|e| e.as_str()) == Some("registerPlugin") {
                            trace("iCUE: plugin registered");
                            let _ = reg_tx.send(());
                        }
                    }
                    Err(e) => {
                        trace(&format!("iCUE: connection ended: {e}"));
                        if let Ok(mut slot) = writer.lock() {
                            *slot = None;
                        }
                        return;
                    }
                }
            }
        });

        let info = json!({
            "application": {"font": "", "language": "en", "platform": "windows",
                            "platformVersion": "10.0", "version": "6.8.0"},
            "plugin": {"uuid": PLUGIN_UUID, "version": "1.7.250"},
            "devicePixelRatio": 1,
            "colors": {},
            "devices": [{"id": DEVICE_ID, "name": "Flash Monitors",
                         "size": {"columns": 5, "rows": 3}, "type": 0}],
        });
        let exe = self.dir.join("icue_streamdeck_plugin.exe");
        trace(&format!("iCUE: starting plugin on port {port}"));
        let child = Command::new(&exe)
            .args(["-port", &port.to_string(), "-pluginUUID", PLUGIN_UUID, "-registerEvent", "registerPlugin", "-info"])
            .arg(info.to_string())
            .current_dir(&self.dir)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        match child {
            Ok(c) => self.child = Some(c),
            Err(e) => {
                trace(&format!("iCUE: couldn't start the plugin: {e}"));
                return false;
            }
        }
        if reg_rx.recv_timeout(Duration::from_secs(15)).is_err() {
            trace("iCUE: plugin did not register in time");
            self.stop();
            return false;
        }
        self.send_json(&json!({"event": "deviceDidConnect", "device": DEVICE_ID, "deviceInfo": info["devices"][0]}));
        thread::sleep(Duration::from_millis(1000)); // give the plugin a moment to connect to iCUE
        true
    }

    pub fn stop(&mut self) {
        if let Ok(mut w) = self.writer.lock() {
            if let Some(s) = w.take() {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        }
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn button_settings(id: &str, name: &str) -> Value {
        let title = json!({"alignment": "top", "color": "#ffffff", "fontFamily": "Arial", "fontSize": 9,
                           "fontStyle": ["bold"], "fontUnderline": false, "showTitle": true});
        json!({
            "configurations": [
                {"customNameParameters": title.clone(),
                 "profile": {"id": id, "name": name},
                 "profileCustomName": null},
                {"profiles": [{"customName": null, "customNameParameters": title.clone(), "name": null},
                              {"customName": null, "customNameParameters": title, "name": null}]},
            ],
            "selectedConfiguration": 0,
            "version": 2,
        })
    }

    /// "Press" a Profiles button set to the given iCUE profile.
    pub fn activate_profile(&mut self, id: &str, name: &str) -> bool {
        if !self.running() && !self.start() {
            return false;
        }
        let context = random_hex();
        let payload = json!({"settings": Self::button_settings(id, name),
                             "coordinates": {"column": 0, "row": 0}, "state": 0,
                             "isInMultiAction": false, "controller": "Keypad"});
        let msg = |event: &str| {
            json!({"action": PROFILE_ACTION, "context": context, "device": DEVICE_ID,
                   "event": event, "payload": payload})
        };
        let mut ok = self.send_json(&msg("willAppear"));
        thread::sleep(Duration::from_millis(400));
        ok &= self.send_json(&msg("keyDown"));
        thread::sleep(Duration::from_millis(100));
        ok &= self.send_json(&msg("keyUp"));
        thread::sleep(Duration::from_millis(300));
        self.send_json(&msg("willDisappear"));
        trace(&format!("iCUE profile -> {}", if name.is_empty() { id } else { name }));
        ok
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

// ------------------------------------------------------------------ background switcher

enum Req {
    Warmup,
    Switch(&'static str),
    Stop(Sender<()>),
}

pub type ProfileFn = Arc<dyn Fn(&str) -> Option<Profile> + Send + Sync>;

/// Runs profile switches on a background thread so game launches aren't delayed.
/// Only the latest request matters: if several queue up, the last one wins.
#[derive(Clone)]
pub struct Switcher {
    tx: Sender<Req>,
    last: Arc<Mutex<Option<&'static str>>>,
}

impl Switcher {
    pub fn new(get_profile: ProfileFn) -> Self {
        let (tx, rx) = mpsc::channel::<Req>();
        let _ = thread::Builder::new().name("iCUE-switcher".into()).spawn(move || {
            let mut host: Option<Host> = None;
            while let Ok(mut req) = rx.recv() {
                // collapse a backlog: only the newest request matters (a stop is never dropped)
                let mut stop_reply: Option<Sender<()>> = None;
                while let Ok(next) = rx.try_recv() {
                    match next {
                        Req::Stop(reply) => stop_reply = Some(reply),
                        other => req = other,
                    }
                }
                if let Req::Stop(reply) = req {
                    if let Some(mut h) = host.take() {
                        h.stop();
                    }
                    let _ = reply.send(());
                    return;
                }
                let work = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if !status().0 {
                        return;
                    }
                    if host.is_none() {
                        match find_plugin_dir() {
                            Some(dir) => host = Some(Host::new(dir)),
                            None => return,
                        }
                    }
                    let h = host.as_mut().unwrap();
                    match req {
                        Req::Warmup => {
                            h.start();
                        }
                        Req::Switch(which) => {
                            if let Some(p) = get_profile(which) {
                                if !h.activate_profile(&p.id, &p.name) {
                                    trace(&format!("iCUE switch to {} failed", p.name));
                                }
                            }
                        }
                        Req::Stop(_) => {}
                    }
                }));
                if work.is_err() {
                    trace("iCUE switch failed (panic)");
                }
                if let Some(reply) = stop_reply {
                    if let Some(mut h) = host.take() {
                        h.stop();
                    }
                    let _ = reply.send(());
                    return;
                }
            }
        });
        Switcher { tx, last: Arc::new(Mutex::new(None)) }
    }

    /// Start Corsair's plugin in advance so the first switch is quick.
    pub fn warm_up(&self) {
        let _ = self.tx.send(Req::Warmup);
    }

    /// Switch to the "game" or "desktop" profile.
    pub fn switch(&self, which: &'static str) {
        if let Ok(mut l) = self.last.lock() {
            *l = Some(which);
        }
        let _ = self.tx.send(Req::Switch(which));
        if which == "game" {
            let me = self.clone();
            let _ = thread::Builder::new().name("iCUE-reassert".into()).spawn(move || {
                thread::sleep(REASSERT_AFTER);
                let still_game = me.last.lock().map(|l| *l == Some("game")).unwrap_or(false);
                if still_game {
                    let _ = me.tx.send(Req::Switch("game"));
                }
            });
        }
    }

    /// Finish any pending switch, then close the plugin.
    pub fn stop(&self) {
        let (reply_tx, reply_rx) = mpsc::channel();
        if self.tx.send(Req::Stop(reply_tx)).is_ok() {
            let _ = reply_rx.recv_timeout(Duration::from_secs(8));
        }
    }
}
