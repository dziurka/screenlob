//! Shows the screen on a web page, over WebRTC. Any browser can open it, and a Cast TV can
//! be told to, so nothing has to be installed on the TV.

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use str0m::change::SdpOffer;
use str0m::format::Codec;
use str0m::media::{MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::rtp::Extension;
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig};
use tracing::{debug, info, warn};

use crate::media::{EncodedFrame, FrameSink, Kind, now_ns};

const PAGE: &str = include_str!("page.html");
const MAX_REQUEST: usize = 256 * 1024;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Server {
    /// Part of the address. Without it, anyone on the network could watch.
    code: String,
    port: u16,
    /// The longest a browser may keep a picture back to smooth out motion.
    max_playout_delay: Duration,
    print: bool,
    viewer: Mutex<Option<Arc<Viewer>>>,
    opened: AtomicBool,
    stats: Mutex<Stats>,
}

#[derive(Default)]
pub struct Stats {
    pub frames: u32,
    pub key_frames: u32,
    pub bytes: usize,
    /// Capture to encoded, in microseconds.
    pub encode_us: Vec<u32>,
}

impl Server {
    /// `print` shows what the page measures.
    pub fn start(port: u16, max_playout_delay: Duration, print: bool) -> Result<Arc<Self>> {
        let listener =
            TcpListener::bind(("0.0.0.0", port)).with_context(|| format!("port {port}"))?;
        // No letters that look alike, since somebody may have to type it with a remote.
        let letters = b"abcdefghjkmnpqrstuvwxyz";
        let server = Arc::new(Self {
            code: (0..8)
                .map(|_| char::from(letters[rand::random_range(0..letters.len())]))
                .collect(),
            port: listener.local_addr()?.port(),
            max_playout_delay,
            print,
            viewer: Mutex::new(None),
            opened: AtomicBool::new(false),
            stats: Mutex::default(),
        });
        let shared = server.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let server = shared.clone();
                std::thread::spawn(move || {
                    if let Err(e) = server.connection(stream) {
                        debug!("web request failed: {e:#}");
                    }
                });
            }
        });
        Ok(server)
    }

    pub fn address(&self, ip: IpAddr) -> String {
        format!("http://{}/{}", SocketAddr::new(ip, self.port), self.code)
    }

    /// Whether anybody has opened the page yet.
    pub fn opened(&self) -> bool {
        self.opened.load(Ordering::Relaxed)
    }

    pub fn watched(&self) -> bool {
        lock(&self.viewer).is_some()
    }

    pub fn take_stats(&self) -> Stats {
        std::mem::take(&mut lock(&self.stats))
    }

    fn connection(self: &Arc<Self>, mut stream: TcpStream) -> Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        let request = read_request(&mut stream)?;
        let (status, kind, body) = match self.route(&request, stream.local_addr()?.ip()) {
            Ok(Some((kind, body))) => ("200 OK", kind, body),
            Ok(None) => {
                // Makes guessing the code hopeless.
                std::thread::sleep(Duration::from_millis(500));
                ("404 Not Found", "text/plain", String::new())
            }
            Err(e) => {
                warn!("{} {}: {e:#}", request.method, request.path);
                ("500 Error", "text/plain", format!("{e:#}"))
            }
        };
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )?;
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
                Some(("text/html", PAGE.into()))
            }
            ("POST", "/offer") => {
                let answer = self.answer(&request.body, local)?;
                Some(("application/json", answer))
            }
            ("POST", "/log") => {
                let text: String = request.body.chars().filter(|c| !c.is_control()).collect();
                if self.print || text.contains("\"error\"") {
                    println!("  page: {text}");
                } else {
                    debug!("page: {text}");
                }
                Some(("text/plain", String::new()))
            }
            _ => None,
        })
    }

    fn answer(self: &Arc<Self>, offer: &str, local: IpAddr) -> Result<String> {
        let offer: SdpOffer = serde_json::from_str(offer).context("bad offer")?;
        let mut rtc = RtcConfig::new()
            .clear_codecs()
            .enable_h264(true)
            .set_extension(12, Extension::PlayoutDelay)
            .build(Instant::now());
        let socket = UdpSocket::bind((local, 0))?;
        let address = socket.local_addr()?;
        rtc.add_local_candidate(Candidate::host(address, "udp")?);
        let answer = serde_json::to_string(&rtc.sdp_api().accept_offer(offer)?)?;
        let viewer = Arc::new(Viewer {
            socket,
            address,
            max_playout_delay: self.max_playout_delay,
            connection: Mutex::new(Connection {
                rtc,
                video: None,
                connected: false,
            }),
            key_frame: AtomicBool::new(true),
            over: AtomicBool::new(false),
        });
        // One at a time: the newest wins, for example after the page was reloaded.
        if let Some(old) = lock(&self.viewer).replace(viewer.clone()) {
            old.over.store(true, Ordering::Relaxed);
        }
        let server = self.clone();
        std::thread::spawn(move || {
            if let Err(e) = viewer.run() {
                debug!("viewer: {e:#}");
            }
            let mut current = lock(&server.viewer);
            if current.as_ref().is_some_and(|v| Arc::ptr_eq(v, &viewer)) {
                info!("the page has gone");
                *current = None;
            }
        });
        Ok(answer)
    }
}

impl FrameSink for Server {
    fn push(&self, frame: EncodedFrame) {
        if frame.kind != Kind::Video {
            return;
        }
        let encoded = now_ns();
        let Some(viewer) = lock(&self.viewer).clone() else {
            return;
        };
        let (key, size) = (frame.key_frame, frame.data.len());
        let captured = frame.captured;
        match viewer.send(frame) {
            Ok(true) => {
                let mut stats = lock(&self.stats);
                stats.frames += 1;
                stats.key_frames += u32::from(key);
                stats.bytes += size;
                let us = encoded.saturating_sub(captured) / 1000;
                stats.encode_us.push(us as u32);
            }
            Ok(false) => {}
            Err(e) => debug!("picture not sent: {e:#}"),
        }
    }

    fn congested(&self) -> bool {
        // Nothing to encode for as long as nobody watches.
        lock(&self.viewer)
            .as_ref()
            .is_none_or(|v| !lock(&v.connection).connected)
    }

    fn needs_key_frame(&self) -> bool {
        lock(&self.viewer)
            .as_ref()
            .is_some_and(|v| v.key_frame.load(Ordering::Relaxed))
    }
}

/// One browser that has the page open.
struct Viewer {
    socket: UdpSocket,
    address: SocketAddr,
    max_playout_delay: Duration,
    connection: Mutex<Connection>,
    key_frame: AtomicBool,
    over: AtomicBool,
}

struct Connection {
    rtc: Rtc,
    video: Option<(Mid, Pt)>,
    connected: bool,
}

impl Viewer {
    /// Returns whether the picture went out.
    fn send(&self, frame: EncodedFrame) -> Result<bool> {
        let mut connection = lock(&self.connection);
        let (true, Some((mid, pt))) = (connection.connected, connection.video) else {
            return Ok(false);
        };
        // Pictures build on each other, so after a gap only a key frame makes sense.
        if frame.key_frame {
            self.key_frame.store(false, Ordering::Relaxed);
        }
        let now = Instant::now();
        let max = MediaTime::from_millis(self.max_playout_delay.as_millis() as u64);
        let time = MediaTime::from_90khz(frame.captured / 1000 * 9 / 100);
        connection
            .rtc
            .writer(mid)
            .context("no video agreed")?
            .playout_delay(MediaTime::from_millis(0), max)
            .write(pt, now, time, frame.data)?;
        connection.rtc.handle_input(Input::Timeout(now))?;
        self.drain(&mut connection)?;
        Ok(true)
    }

    /// Sends what is due, and returns when there will be more.
    fn drain(&self, connection: &mut Connection) -> Result<Instant> {
        loop {
            match connection.rtc.poll_output()? {
                Output::Timeout(at) => return Ok(at),
                Output::Transmit(packet) => {
                    // Lost packets are asked for again.
                    let _ = self.socket.send_to(&packet.contents, packet.destination);
                }
                Output::Event(event) => self.event(connection, event),
            }
        }
    }

    fn event(&self, connection: &mut Connection, event: Event) {
        match event {
            Event::Connected => {
                info!("the page is connected");
                connection.connected = true;
                self.key_frame.store(true, Ordering::Relaxed);
            }
            Event::MediaAdded(media) => {
                let Some(writer) = connection.rtc.writer(media.mid) else {
                    return;
                };
                // The profile is only a label here: browsers read the real one from the
                // stream. The highest one offered is the closest to what the encoder makes.
                let best = writer
                    .payload_params()
                    .filter(|p| p.spec().codec == Codec::H264)
                    .filter(|p| p.spec().format.packetization_mode == Some(1))
                    .max_by_key(|p| p.spec().format.profile_level_id)
                    .map(|p| p.pt());
                match best {
                    Some(pt) => connection.video = Some((media.mid, pt)),
                    None => warn!("this browser cannot play H.264"),
                }
            }
            Event::KeyframeRequest(_) => self.key_frame.store(true, Ordering::Relaxed),
            Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                self.over.store(true, Ordering::Relaxed);
            }
            _ => {}
        }
    }

    fn run(&self) -> Result<()> {
        let started = Instant::now();
        let mut buffer = vec![0; 2048];
        while !self.over.load(Ordering::Relaxed) {
            let next = {
                let mut connection = lock(&self.connection);
                ensure!(
                    connection.connected || started.elapsed() < Duration::from_secs(20),
                    "the browser never connected"
                );
                connection
                    .rtc
                    .handle_input(Input::Timeout(Instant::now()))?;
                self.drain(&mut connection)?
            };
            // Sending a picture can bring the next deadline forward, so do not sleep long.
            let wait = next
                .saturating_duration_since(Instant::now())
                .clamp(Duration::from_millis(1), Duration::from_millis(10));
            self.socket.set_read_timeout(Some(wait))?;
            let (n, source) = match self.socket.recv_from(&mut buffer) {
                Ok(got) => got,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    continue;
                }
                Err(e) if e.kind() == ErrorKind::ConnectionRefused => continue,
                Err(e) => return Err(e.into()),
            };
            let Ok(contents) = buffer[..n].try_into() else {
                continue;
            };
            let mut connection = lock(&self.connection);
            connection.rtc.handle_input(Input::Receive(
                Instant::now(),
                Receive {
                    proto: Protocol::Udp,
                    source,
                    destination: self.address,
                    contents,
                },
            ))?;
            self.drain(&mut connection)?;
        }
        Ok(())
    }
}

struct Request {
    method: String,
    path: String,
    body: String,
}

fn read_request(stream: &mut impl Read) -> Result<Request> {
    let mut data = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        if let Some(request) = parse_request(&data)? {
            return Ok(request);
        }
        let n = stream.read(&mut chunk)?;
        ensure!(n > 0 && data.len() < MAX_REQUEST, "bad request");
        data.extend_from_slice(&chunk[..n]);
    }
}

/// Returns nothing while the request is not complete.
fn parse_request(data: &[u8]) -> Result<Option<Request>> {
    let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let head = std::str::from_utf8(&data[..end])?;
    let length: usize = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .map_or(Ok(0), |(_, v)| v.trim().parse())?;
    ensure!(length < MAX_REQUEST, "too long");
    let Some(body) = data.get(end + 4..end + 4 + length) else {
        return Ok(None);
    };
    let mut first = head.lines().next().unwrap_or_default().split(' ');
    let method = first.next().unwrap_or_default().to_owned();
    let target = first.next().context("no path")?;
    Ok(Some(Request {
        method,
        path: target.split('?').next().unwrap_or_default().to_owned(),
        body: String::from_utf8_lossy(body).into_owned(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_arrive_in_pieces() {
        let whole = b"POST /abc/offer?x=1 HTTP/1.1\r\ncontent-length: 4\r\n\r\nbody";
        for n in 0..whole.len() {
            assert!(parse_request(&whole[..n]).unwrap().is_none());
        }
        let r = parse_request(whole).unwrap().unwrap();
        assert_eq!(
            (&*r.method, &*r.path, &*r.body),
            ("POST", "/abc/offer", "body")
        );
        assert!(parse_request(b"POST / HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n").is_err());
    }

    #[test]
    fn only_the_code_opens_the_page() {
        let server = Server::start(0, Duration::ZERO, false).unwrap();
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
        assert!(server.congested() && !server.watched());
    }
}
