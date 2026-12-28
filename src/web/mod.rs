// SPDX-License-Identifier: GPL-3.0-only

//! Shows the screen on a web page, over WebRTC. Any browser can open it, and a Cast TV can
//! be told to, so nothing has to be installed on the TV.
//!
//! A browser that cannot do that gets the picture through its media player instead, as an
//! endless MP4 file. That has more delay, but plays H.264 wherever films play.

mod feed;
mod film;
mod http;
mod mp4;
mod offer;
mod viewer;

use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tracing::{debug, info, warn};

use crate::media::{self, Codec, EncoderChoice};
use crate::sync::lock;
use feed::{Feed, Stats};
use http::{Request, read_request, write_response};
use viewer::Viewer;

const PAGE: &str = include_str!("page.html");
/// The part that our receiver page has too.
const PLAYER: &str = include_str!("../../receiver/player.js");

/// How the picture gets to the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Through {
    /// WebRTC, or the media player if that does not work
    Auto,
    Webrtc,
    Media,
}

pub struct Settings {
    /// Where the page is served. Nothing listens without it.
    pub port: Option<u16>,
    pub through: Through,
    /// What we can encode, best first.
    pub codecs: Vec<Codec>,
    pub size: (u32, u32),
    /// The longest a browser may keep a picture back to smooth out motion.
    pub max_playout_delay: Duration,
    /// The TV. Nobody else gets an answer, even with the right address.
    pub only: Option<IpAddr>,
    pub sound: bool,
    /// Print what the page measures.
    pub print: bool,
}

pub struct Server {
    /// Part of the address. Without it, anyone on the network could watch.
    code: String,
    secret: String,
    /// How long the page keeps pictures and sound back, so that a hiccup does not show.
    buffer: Mutex<Duration>,
    settings: Settings,
    viewer: Mutex<Option<Arc<Viewer>>>,
    opened: AtomicBool,
    stats: Mutex<Stats>,
    shown: Mutex<Option<Shown>>,
}

/// What the page tells about the last second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    pub fps: u32,
    /// How long it took to show a picture, in milliseconds.
    pub took_ms: u32,
    /// How often the picture stood still for much longer than usual.
    pub freezes: u32,
}

fn shown(report: &str) -> Option<Shown> {
    let report: Value = serde_json::from_str(report).ok()?;
    let number = |name| {
        let number = report.get(name)?.as_f64()?;
        (0.0..60_000.0).contains(&number).then_some(number as u32)
    };
    Some(Shown {
        fps: number("fps")?,
        took_ms: number("shown_ms")?,
        freezes: number("freezes").unwrap_or(0),
    })
}

/// From this many milliseconds on, a picture is shown clearly later than it should be.
pub fn too_late(buffer: Duration) -> u32 {
    buffer.as_millis() as u32 + 150
}

/// Where the page is, unless that is taken.
pub const PORT: u16 = 8770;

/// Encoders for the page, best first.
pub fn encoders(codec: Option<Codec>) -> Result<Vec<EncoderChoice>> {
    let mut found = match codec {
        Some(codec) => media::find_encoders(&[codec]),
        None => media::find_encoders(&[Codec::H264, Codec::Vp9, Codec::Vp8]),
    };
    // VP9 looks better than VP8, but not many GPUs encode it, and a CPU struggles with it.
    found.sort_by_key(|e| !e.uses_gpu());
    ensure!(
        !found.is_empty(),
        "no working video encoder; install the GStreamer VA, x264 or VPX plugin"
    );
    Ok(found)
}

/// In kbit/s. Devices that take only VP8 decode it without help from the hardware. The S90F
/// falls behind above some 10 Mbit/s, and encoders overshoot.
pub fn bitrate(codec: Codec) -> u32 {
    match codec {
        Codec::Vp8 => 6_000,
        _ => 20_000,
    }
}

impl Server {
    pub fn start(mut settings: Settings) -> Result<Arc<Self>> {
        let listener = settings
            .port
            .map(|p| TcpListener::bind(("0.0.0.0", p)).with_context(|| format!("port {p}")))
            .transpose()?;
        if let Some(listener) = &listener {
            settings.port = Some(listener.local_addr()?.port());
        }
        // No letters that look alike, since somebody may have to type it with a remote.
        let letters = b"abcdefghjkmnpqrstuvwxyz";
        let server = Arc::new(Self {
            code: (0..8)
                .map(|_| char::from(letters[rand::random_range(0..letters.len())]))
                .collect(),
            secret: format!("{:032x}", rand::random::<u128>()),
            buffer: Mutex::default(),
            settings,
            viewer: Mutex::new(None),
            opened: AtomicBool::new(false),
            stats: Mutex::default(),
            shown: Mutex::default(),
        });
        let Some(listener) = listener else {
            return Ok(server);
        };
        // The port closes when nobody uses the server any more.
        let shared = Arc::downgrade(&server);
        listener.set_nonblocking(true)?;
        std::thread::spawn(move || {
            while let Some(server) = shared.upgrade() {
                let Ok((stream, from)) = listener.accept() else {
                    drop(server);
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                };
                if server.settings.only.is_some_and(|tv| tv != from.ip()) {
                    warn!("turned away {}, which is not the TV", from.ip());
                    continue;
                }
                std::thread::spawn(move || {
                    if let Err(e) = server.connection(stream) {
                        debug!("web request failed: {e:#}");
                    }
                });
            }
        });
        Ok(server)
    }

    /// Known only to us and the page that we opened.
    pub fn secret(&self) -> &str {
        &self.secret
    }

    pub fn address(&self, ip: IpAddr) -> String {
        format!(
            "http://{}/{}",
            SocketAddr::new(ip, self.settings.port.unwrap_or_default()),
            self.code
        )
    }

    pub fn opened(&self) -> bool {
        self.opened.load(Ordering::Relaxed)
    }

    /// Lets go of the page that had the picture. It can take long to notice that one is gone,
    /// and a new one is about to be opened.
    pub fn forget_page(&self) {
        if let Some(viewer) = lock(&self.viewer).take() {
            viewer.end();
        }
    }

    pub fn showing(&self) -> bool {
        lock(&self.viewer)
            .as_ref()
            .is_some_and(|v| v.is_connected())
    }

    /// The codec the open page needs, if there is one.
    pub fn wanted(&self) -> Option<Codec> {
        lock(&self.viewer).as_ref().map(|v| v.codec)
    }

    /// Where frames of this codec go.
    pub fn feed(self: &Arc<Self>, codec: Codec) -> Arc<Feed> {
        Arc::new(Feed {
            server: self.clone(),
            codec,
        })
    }

    /// Nothing if the page said nothing since the last time.
    pub fn take_shown(&self) -> Option<Shown> {
        lock(&self.shown).take()
    }

    pub fn take_stats(&self) -> Stats {
        let mut stats = lock(&self.stats);
        let next = Stats {
            last: stats.last,
            ..Stats::default()
        };
        std::mem::replace(&mut *stats, next)
    }

    fn connection(self: &Arc<Self>, mut stream: TcpStream) -> Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        // One after another, since the page tells us about every picture it shows.
        while let Some(request) = read_request(&mut stream)? {
            // People paste logs into bug reports, and with the code anyone could watch.
            let path = request.path.replace(&self.code, "code");
            debug!("{} {path}", request.method);
            if request.method == "GET" && request.path == format!("/{}/media", self.code) {
                return self.media(stream);
            }
            let (status, kind, body) = match self.route(&request, stream.local_addr()?.ip()) {
                Ok(Some((kind, body))) => ("200 OK", kind, body),
                Ok(None) => {
                    // Makes guessing the code hopeless.
                    std::thread::sleep(Duration::from_millis(500));
                    ("404 Not Found", "text/plain", String::new())
                }
                Err(e) => {
                    warn!("{} {path}: {e:#}", request.method);
                    ("500 Error", "text/plain", format!("{e:#}"))
                }
            };
            write_response(&mut stream, status, kind, &body)?;
        }
        Ok(())
    }

    fn route(
        self: &Arc<Self>,
        request: &Request,
        local: IpAddr,
    ) -> Result<Option<(&'static str, String)>> {
        let Some(path) = request
            .path
            .strip_prefix('/')
            .and_then(|p| p.strip_prefix(self.code.as_str()))
        else {
            return Ok(None);
        };
        Ok(match (request.method.as_str(), path) {
            ("GET", "" | "/") => {
                self.opened.store(true, Ordering::Relaxed);
                Some((
                    "text/html",
                    PAGE.replace("{{NAME}}", crate::NAME)
                        .replace("{{PLAYER}}", PLAYER),
                ))
            }
            ("POST", "/offer") => {
                let offer = serde_json::from_str(&request.body).context("bad offer")?;
                let answer = self.answer(offer, local)?;
                Some(("application/json", answer.to_string()))
            }
            ("POST", "/late") => {
                self.late();
                Some(("text/plain", String::new()))
            }
            ("POST", "/log") => {
                self.note(&request.body);
                Some(("text/plain", String::new()))
            }
            _ => None,
        })
    }

    /// Holds for the page that is connected as well.
    pub fn set_buffer(&self, buffer: Duration) {
        *lock(&self.buffer) = buffer;
        if let Some(viewer) = lock(&self.viewer).as_ref() {
            viewer.set_buffer(buffer);
        }
    }

    /// The page says that it is behind.
    fn late(&self) {
        // With a buffer, the time to show a picture goes up and down, and the page takes
        // that for being late. `note` looks at the average instead.
        if lock(&self.buffer).is_zero() {
            self.slow_down(Duration::from_millis(400));
        }
    }

    fn slow_down(&self, hold: Duration) {
        let viewer = lock(&self.viewer).clone();
        if viewer.is_some_and(|v| v.slow_down(hold)) {
            lock(&self.stats).late += 1;
        }
    }

    /// Something for the log from the page.
    fn note(&self, text: &str) {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if let Some(shown) = shown(&text) {
            *lock(&self.shown) = Some(shown);
            let buffer = *lock(&self.buffer);
            if !buffer.is_zero() && shown.took_ms > too_late(buffer) {
                self.slow_down(Duration::from_secs(1));
            }
        }
        if self.settings.print || text.contains("\"error\"") || text.contains("\"webrtc_failed\"") {
            println!("  page: {text}");
        } else if text.contains("\"starter\"") {
            // Not every TV may tell its page who started it.
            info!("page: {text}");
        } else {
            debug!("page: {text}");
        }
    }

    /// Answers what the page of our own receiver app said over the Cast connection. There is
    /// no other way to get at the picture then: nothing listens on the network, and only the
    /// page that made the offer has the key to what goes out.
    pub fn respond(self: &Arc<Self>, said: &Value, local: IpAddr) -> Option<Value> {
        match said["type"].as_str()? {
            "offer" => {
                let id = &said["id"];
                Some(match self.answer(said["description"].clone(), local) {
                    Ok(answer) => json!({"type": "answer", "id": id, "description": answer}),
                    Err(e) => {
                        warn!("offer from the page: {e:#}");
                        json!({"type": "refused", "id": id, "why": format!("{e:#}")})
                    }
                })
            }
            "late" => {
                self.late();
                None
            }
            "log" => {
                self.opened.store(true, Ordering::Relaxed);
                self.note(&said["what"].to_string());
                None
            }
            "unsupported" => {
                warn!("the receiver page does not know this version of the engine");
                None
            }
            _ => None,
        }
    }

    /// Makes `viewer` the one that gets the picture. The newest wins, for example after the
    /// page was reloaded.
    fn admit(&self, viewer: &Arc<Viewer>) {
        if let Some(old) = lock(&self.viewer).replace(viewer.clone()) {
            old.end();
        }
    }

    fn dismiss(&self, viewer: &Arc<Viewer>) {
        let mut current = lock(&self.viewer);
        if current.as_ref().is_some_and(|v| Arc::ptr_eq(v, viewer)) {
            info!("the page has gone");
            *current = None;
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.forget_page();
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;
    use crate::media::FrameSink;

    #[test]
    fn answers_only_the_tv_and_closes_the_port() {
        let start = |only: &str| {
            Server::start(Settings {
                port: Some(0),
                through: Through::Auto,
                codecs: vec![Codec::H264],
                size: (1920, 1080),
                max_playout_delay: Duration::ZERO,
                only: Some(only.parse().unwrap()),
                sound: false,
                print: false,
            })
            .unwrap()
        };
        let ask = |server: &Server| {
            let mut stream =
                TcpStream::connect(("127.0.0.1", server.settings.port.unwrap())).unwrap();
            let _ = write!(stream, "GET /{} HTTP/1.1\r\n\r\n", server.code);
            let mut start = [0; 12];
            stream.read_exact(&mut start).map(|()| start)
        };
        assert_eq!(&ask(&start("127.0.0.1")).unwrap(), b"HTTP/1.1 200");
        let server = start("192.0.2.1");
        assert!(ask(&server).is_err());
        let port = server.settings.port.unwrap();
        drop(server);
        std::thread::sleep(Duration::from_millis(200));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    }

    #[test]
    fn finds_how_well_it_goes() {
        let good = Shown {
            fps: 58,
            took_ms: 50,
            freezes: 0,
        };
        assert_eq!(shown(r#"{"fps":58,"shown_ms":50}"#), Some(good));
        let bad = shown(r#"{"fps":58,"shown_ms":50,"freezes":2}"#);
        assert_eq!(bad.map(|s| s.freezes), Some(2));
        assert_eq!(shown(r#"{"fps":0,"shown_ms":null}"#), None);
        assert_eq!(shown(r#"{"fps":-1,"shown_ms":5}"#), None);
        assert_eq!(shown("nonsense"), None);
    }

    #[test]
    fn only_the_code_opens_the_page() {
        let server = Server::start(Settings {
            port: Some(0),
            through: Through::Auto,
            codecs: vec![Codec::H264],
            size: (64, 64),
            sound: true,
            max_playout_delay: Duration::ZERO,
            only: None,
            print: false,
        })
        .unwrap();
        let ip = IpAddr::from([127, 0, 0, 1]);
        let ask = |method: &str, path: String| {
            let (method, body) = (method.into(), "{}".into());
            server.route(&Request { method, path, body }, ip)
        };
        assert!(ask("GET", format!("/{}", server.code)).unwrap().is_some());
        for path in ["/", "", "/abc", "/offer"] {
            assert!(ask("GET", path.into()).unwrap().is_none());
            assert!(ask("POST", path.into()).unwrap().is_none());
        }
        assert!(ask("POST", format!("/{}/offer", server.code)).is_err());
        assert!(server.feed(Codec::H264).congested() && server.wanted().is_none());
    }
}
