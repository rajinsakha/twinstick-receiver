//! The UDP server: pairing config, mDNS advertising, decrypt, dispatch to an Output, and the
//! 300 ms safety release. Runs on its own thread; reports what happens through a callback.

use std::collections::HashMap;
use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::output::Output;
use crate::proto::*;

const SILENCE: Duration = Duration::from_millis(300);

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    pub code: String,
    pub port: u16,
}

pub fn config_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Twinstick").join("receiver.json")
}

/// Loads the saved pairing code (or makes one). `new_code` replaces it; `port` overrides for this run only.
pub fn load_config(new_code: bool, port: Option<u16>) -> anyhow::Result<Config> {
    let path = config_path();
    let mut cfg = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Config>(&s).ok())
        .unwrap_or(Config { code: new_code_string(), port: DEFAULT_PORT });
    if new_code {
        cfg.code = new_code_string();
    }
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(&path, serde_json::to_string_pretty(&cfg)?)?;
    // The code is the pairing secret: keep the file private to this user.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    if let Some(p) = port {
        cfg.port = p;
    }
    Ok(cfg)
}

fn new_code_string() -> String {
    crate::proto::new_code()
}

fn url_escape(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

pub fn local_ip() -> String {
    local_ip_address::local_ip().map(|i| i.to_string()).unwrap_or_else(|_| "0.0.0.0".into())
}

/// The link inside the QR code.
pub fn pair_url(cfg: &Config, name: &str) -> String {
    format!("twinstick://pair?h={}&p={}&c={}&n={}", local_ip(), cfg.port, cfg.code, url_escape(name))
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Event {
    Listening { name: String, ip: String, port: u16, caps: u8 },
    Connected { phone: String, from: String },
    Disconnected,
    Quiet,
}

/// Stops the server thread when dropped or when `stop()` is called.
pub struct Handle {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Handle {
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Session {
    last_counter: u64,
    last_seen: Instant,
}

fn advertise(name: &str, port: u16) -> Option<mdns_sd::ServiceDaemon> {
    let daemon = mdns_sd::ServiceDaemon::new().ok()?;
    // Our own host name, never the computer's: claiming the computer's mDNS name makes macOS
    // rename the Mac (Rajins-MacBook-Pro-2, -3, ...).
    let slug: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let host = format!("twinstick-receiver-{}.local.", slug.trim_matches('-'));
    let props = [("v", "1"), ("name", name)];
    let info = mdns_sd::ServiceInfo::new("_twinstick._udp.local.", name, &host, "", port, &props[..]).ok()?.enable_addr_auto();
    daemon.register(info).ok()?;
    Some(daemon)
}

/// Binds the port and serves on a background thread. `make_output` runs on that thread
/// (some virtual devices must live on the thread that uses them).
pub fn start(
    cfg: Config,
    make_output: impl FnOnce() -> anyhow::Result<Box<dyn Output>> + Send + 'static,
    on_event: impl Fn(Event) + Send + 'static,
) -> anyhow::Result<Handle> {
    let sock = UdpSocket::bind(("0.0.0.0", cfg.port)).with_context(|| format!("UDP port {} is in use", cfg.port))?;
    sock.set_read_timeout(Some(Duration::from_millis(50)))?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<anyhow::Result<()>>();
    let thread = std::thread::spawn(move || {
        let mut out = match make_output() {
            Ok(o) => {
                let _ = ready_tx.send(Ok(()));
                o
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
                return;
            }
        };
        serve(sock, cfg, out.as_mut(), &stop2, &on_event);
        out.neutral();
    });
    ready_rx.recv().context("server thread ended")??;
    Ok(Handle { stop, thread: Some(thread) })
}

fn serve(sock: UdpSocket, cfg: Config, out: &mut dyn Output, stop: &AtomicBool, on_event: &dyn Fn(Event)) {
    let crypto = Crypto::new(&derive_key(&cfg.code));
    let name = crate::system::computer_name();
    let _mdns = advertise(&name, cfg.port);
    let caps = out.caps();
    on_event(Event::Listening { name: name.clone(), ip: local_ip(), port: cfg.port, caps });

    let mut sessions: HashMap<u32, Session> = HashMap::new();
    let mut active: Option<(u32, SocketAddr)> = None;
    let mut reply_counter: u64 = 1;
    let mut buf = [0u8; 1500];

    while !stop.load(Ordering::Relaxed) {
        match sock.recv_from(&mut buf) {
            Ok((n, from)) => {
                let Some(pkt) = crypto.open(&buf[..n]) else { continue };
                if pkt.session & REPLY_BIT != 0 {
                    continue;
                }
                let s = sessions.entry(pkt.session).or_insert(Session { last_counter: 0, last_seen: Instant::now() });
                if pkt.counter <= s.last_counter {
                    continue; // replayed or late
                }
                s.last_counter = pkt.counter;
                s.last_seen = Instant::now();

                // The newest phone to speak takes over; release what the previous one held.
                if active.map(|a| a.0) != Some(pkt.session) && pkt.kind != T_BYE {
                    if active.is_some() {
                        out.neutral();
                    }
                    active = Some((pkt.session, from));
                }
                match pkt.kind {
                    T_HELLO => {
                        let phone = String::from_utf8_lossy(&pkt.payload).chars().take(32).collect::<String>();
                        if sessions.len() > 64 {
                            sessions.retain(|id, _| *id == pkt.session);
                        }
                        let mut payload = vec![caps];
                        payload.extend_from_slice(name.as_bytes());
                        let reply = crypto.seal(T_WELCOME, pkt.session ^ REPLY_BIT, reply_counter, &payload);
                        reply_counter += 1;
                        let _ = sock.send_to(&reply, from);
                        if pkt.counter <= 2 {
                            on_event(Event::Connected { phone, from: from.to_string() });
                        }
                    }
                    T_PAD => {
                        if let Some(p) = Pad::parse(&pkt.payload) {
                            out.pad(&p);
                        }
                    }
                    T_KEYS => {
                        if let Ok(r) = <[u8; 8]>::try_from(&pkt.payload[..pkt.payload.len().min(8)]) {
                            out.keys(&r);
                        }
                    }
                    T_MOUSE => {
                        if let Some(m) = MouseIn::parse(&pkt.payload) {
                            out.mouse(&m);
                        }
                    }
                    T_MEDIA => {
                        if pkt.payload.len() >= 2 {
                            out.media(u16::from_le_bytes([pkt.payload[0], pkt.payload[1]]));
                        }
                    }
                    T_BYE => {
                        if active.map(|a| a.0) == Some(pkt.session) {
                            out.neutral();
                            active = None;
                            on_event(Event::Disconnected);
                        }
                        sessions.remove(&pkt.session);
                    }
                    _ => {}
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }

        // Safety: a phone that goes quiet releases everything (this frees a locked trigger too).
        if let Some((id, _)) = active {
            if sessions.get(&id).map_or(true, |s| s.last_seen.elapsed() > SILENCE) {
                out.neutral();
                active = None;
                on_event(Event::Quiet);
            }
        }
    }
}
