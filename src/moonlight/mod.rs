//! Serves the screen to Moonlight clients, the way Sunshine does.
//!
//! The client starts everything: it pairs over HTTP with a PIN, asks for a stream over
//! HTTPS, agrees on its details over RTSP, and then keeps a control connection (ENet) while
//! video goes out over RTP. Unlike a Cast device it shows each picture as soon as it can.
//!
//! The wire formats follow <https://github.com/hgaiser/moonshine> (BSD-2-Clause, see
//! `LICENSE-moonshine`) and <https://github.com/moonlight-stream/moonlight-common-c>.

mod control;
mod http;
mod identity;
mod rtsp;
mod video;

use std::net::{IpAddr, TcpListener, UdpSocket};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result};
use mdns_sd::{ServiceDaemon, ServiceInfo};
use tracing::info;

use identity::Identity;
pub use video::{PARITY, VideoSender};

const HTTP: u16 = 47989;
const HTTPS: u16 = 47984;
const RTSP: u16 = 48010;
const VIDEO: u16 = 47998;
const CONTROL: u16 = 47999;
/// Only advertised, so that clients have somewhere to ask for sound.
const AUDIO: u16 = 48000;

/// What a client asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub kbps: u32,
    packet_size: usize,
    min_parity: usize,
}

pub enum Event {
    /// A client wants to pair and shows a PIN. It has to come back through [`Host::pair`].
    PinWanted,
    Paired,
    Start(Request, Arc<VideoSender>),
    Stop,
}

/// A stream between the client asking for it and it ending.
struct Session {
    client: IpAddr,
    key: [u8; 16],
    request: Option<Request>,
}

struct Shared {
    identity: Mutex<Identity>,
    session: Mutex<Option<Session>>,
    pairing: Mutex<Option<identity::Pairing>>,
    events: Sender<Event>,
    video: UdpSocket,
}

/// A panic in one connection must not take the others down.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Host {
    shared: Arc<Shared>,
    events: Mutex<Receiver<Event>>,
    mdns: ServiceDaemon,
}

impl Host {
    /// Starts answering clients. `name` is what they show in their list.
    pub fn start(name: &str) -> Result<Self> {
        let busy = "is Sunshine still running?";
        let tcp = |port| {
            TcpListener::bind(("0.0.0.0", port)).with_context(|| format!("port {port}: {busy}"))
        };
        let udp = |port| {
            UdpSocket::bind(("0.0.0.0", port)).with_context(|| format!("port {port}: {busy}"))
        };
        let (http, https, rtsp) = (tcp(HTTP)?, tcp(HTTPS)?, tcp(RTSP)?);
        let (video, control) = (udp(VIDEO)?, udp(CONTROL)?);

        let (events, receiver) = channel();
        let identity = Identity::load_or_create()?;
        let tls = http::tls_config(&identity)?;
        let shared = Arc::new(Shared {
            identity: Mutex::new(identity),
            session: Mutex::new(None),
            pairing: Mutex::new(None),
            events,
            video,
        });
        http::serve(http, None, name, &shared);
        http::serve(https, Some(tls), name, &shared);
        rtsp::serve(rtsp, &shared);
        control::run(control, &shared)?;

        let mdns = ServiceDaemon::new()?;
        let host = format!("{}.local.", name.to_lowercase());
        let none: &[(&str, &str)] = &[];
        mdns.register(
            ServiceInfo::new("_nvstream._tcp.local.", name, &host, "", HTTP, none)?
                .enable_addr_auto(),
        )?;
        info!("waiting for Moonlight; this computer is called \"{name}\" there");
        if let Some(address) = local_address() {
            info!("if it is not in the list, add it by its address: {address}");
        }
        Ok(Self {
            shared,
            events: Mutex::new(receiver),
            mdns,
        })
    }

    pub fn next_event(&self, timeout: Duration) -> Option<Event> {
        lock(&self.events).recv_timeout(timeout).ok()
    }

    /// Passes on the PIN the client shows.
    pub fn pair(&self, pin: &str) {
        if let Some(pairing) = lock(&self.shared.pairing).as_mut() {
            pairing.set_pin(pin);
        }
    }
}

/// The address other computers reach us at. Connecting a UDP socket sends nothing.
fn local_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip())
}

impl Drop for Host {
    fn drop(&mut self) {
        // Tell the client, or it would wait for pictures until it times out.
        *lock(&self.shared.session) = None;
        std::thread::sleep(Duration::from_millis(50));
        let _ = self.mdns.shutdown();
    }
}
