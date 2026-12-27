// SPDX-License-Identifier: GPL-3.0-only

//! Shows the screen on a web page, over WebRTC. Any browser can open it, and a Cast TV can
//! be told to, so nothing has to be installed on the TV.
//!
//! A browser that cannot do that gets the picture through its media player instead, as an
//! endless MP4 file. That has more delay, but plays H.264 wherever films play.

mod mp4;

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use str0m::change::SdpOffer;
use str0m::format::Codec as RtcCodec;
use str0m::media::{Frequency, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::rtp::Extension;
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig};
use tracing::{debug, info, warn};

use crate::media::{self, Codec, EncodedFrame, EncoderChoice, FrameSink, Kind, now_ns};

const PAGE: &str = include_str!("page.html");
/// The part that our receiver page has too.
const PLAYER: &str = include_str!("../../receiver/player.js");
const MAX_REQUEST: usize = 256 * 1024;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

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
    /// Whether to offer sound.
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

#[derive(Default)]
pub struct Stats {
    pub frames: u32,
    pub key_frames: u32,
    pub bytes: usize,
    /// Capture to encoded, in microseconds.
    pub encode_us: Vec<u32>,
    /// Times between pictures that make motion look rough, in milliseconds. A still
    /// screen is repeated every 100 ms, which does not count.
    pub gaps: Vec<u32>,
    /// How often the page said that it is behind.
    pub late: u32,
    last: u64,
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
    let report: serde_json::Value = serde_json::from_str(report).ok()?;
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

    /// Whether anybody has opened the page yet.
    pub fn opened(&self) -> bool {
        self.opened.load(Ordering::Relaxed)
    }

    /// Lets go of the page that had the picture. It can take long to notice that one is gone,
    /// and a new one is about to be opened.
    pub fn forget_page(&self) {
        if let Some(viewer) = lock(&self.viewer).take() {
            viewer.over.store(true, Ordering::Relaxed);
        }
    }

    /// Whether a page is showing the picture now.
    pub fn showing(&self) -> bool {
        lock(&self.viewer)
            .as_ref()
            .is_some_and(|v| v.connected.load(Ordering::Relaxed))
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
        std::mem::take(&mut *lock(&self.stats))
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
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: keep-alive\r\n\r\n{body}",
                body.len()
            )?;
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
                let answer = self.answer(&request.body, local)?;
                Some(("application/json", answer))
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
        if let Some(Way::Rtc(rtp)) = lock(&self.viewer).as_deref().map(|v| &v.way) {
            *lock(&rtp.buffer) = buffer;
            if let Some(sound) = &rtp.sound {
                // It would come late now, or all at once.
                lock(&sound.held).clear();
            }
        }
    }

    /// The page says that it is behind.
    fn late(&self) {
        // With a buffer, the time to show a picture goes up and down, and the page takes
        // that for being late. `note` looks at the average instead.
        if lock(&self.buffer).is_zero() {
            self.slow_down(Brake::HOLD);
        }
    }

    fn slow_down(&self, hold: Duration) {
        if let Some(Way::Rtc(rtp)) = lock(&self.viewer).as_deref().map(|v| &v.way) {
            lock(&rtp.brake).until = Some(Instant::now() + hold);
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
                let answer = self.answer(&said["description"].to_string(), local);
                let answer = answer.and_then(|a| Ok(serde_json::from_str::<Value>(&a)?));
                Some(match answer {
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
            old.over.store(true, Ordering::Relaxed);
        }
    }

    fn dismiss(&self, viewer: &Arc<Viewer>) {
        let mut current = lock(&self.viewer);
        if current.as_ref().is_some_and(|v| Arc::ptr_eq(v, viewer)) {
            info!("the page has gone");
            *current = None;
        }
    }

    fn answer(self: &Arc<Self>, offer: &str, local: IpAddr) -> Result<String> {
        if self.settings.through == Through::Media {
            bail!("WebRTC is turned off");
        }
        let offer: SdpOffer = serde_json::from_str(offer).context("bad offer")?;
        let has = |codec| self.settings.codecs.contains(&codec);
        let mut rtc = RtcConfig::new()
            .clear_codecs()
            .enable_h264(has(Codec::H264))
            .enable_vp9(has(Codec::Vp9))
            .enable_vp8(has(Codec::Vp8))
            .enable_opus(self.settings.sound, false)
            .set_extension(12, Extension::PlayoutDelay)
            .build(Instant::now());
        let socket = UdpSocket::bind((local, 0))?;
        let address = socket.local_addr()?;
        rtc.add_local_candidate(Candidate::host(address, "udp")?);
        let answer = rtc.sdp_api().accept_offer(offer)?;
        // The page asks for one picture and maybe sound.
        let text = answer.to_sdp_string();
        let mid = |kind: &str| {
            let mid = text
                .lines()
                .skip_while(|l| !l.starts_with(kind))
                .find_map(|l| l.strip_prefix("a=mid:"))?;
            Some(Mid::from(mid.trim()))
        };
        let video = mid("m=video").context("the browser asked for no video")?;
        let (pt, codec) = self.choose(&mut rtc, video)?;
        let sound = mid("m=audio").and_then(|mid| {
            let writer = rtc.writer(mid)?;
            let pt = writer
                .payload_params()
                .find(|p| p.spec().codec == RtcCodec::Opus)?
                .pt();
            Some(Sound {
                mid,
                pt,
                time: AtomicU64::new(0),
                held: Mutex::default(),
            })
        });
        if self.settings.sound && sound.is_none() {
            warn!("this browser takes no sound over WebRTC");
        }
        let answer = serde_json::to_string(&answer)?;
        let buffer = *lock(&self.buffer);
        info!("the page takes {} over WebRTC", codec.name());
        let viewer = Arc::new(Viewer::new(
            codec,
            Way::Rtc(Box::new(Rtp {
                socket,
                address,
                buffer: Mutex::new(buffer),
                max_playout_delay: self.settings.max_playout_delay,
                mid: video,
                pt,
                sound,
                rtc: Mutex::new(rtc),
                brake: Mutex::default(),
            })),
        ));
        self.admit(&viewer);
        let server = Arc::downgrade(self);
        std::thread::spawn(move || {
            if let Err(e) = viewer.run() {
                warn!("WebRTC: {e:#}");
            }
            if let Some(server) = server.upgrade() {
                server.dismiss(&viewer);
            }
        });
        Ok(answer)
    }

    /// Picks the first of our codecs that the browser takes too.
    fn choose(&self, rtc: &mut Rtc, mid: Mid) -> Result<(Pt, Codec)> {
        let writer = rtc
            .writer(mid)
            .context("the browser takes no video over WebRTC")?;
        for &codec in &self.settings.codecs {
            let best = writer
                .payload_params()
                .filter(|p| match codec {
                    Codec::H264 => {
                        p.spec().codec == RtcCodec::H264
                            && p.spec().format.packetization_mode == Some(1)
                    }
                    Codec::Vp9 => {
                        p.spec().codec == RtcCodec::Vp9
                            && p.spec().format.profile_id.unwrap_or(0) == 0
                    }
                    Codec::Vp8 => p.spec().codec == RtcCodec::Vp8,
                    Codec::Hevc => false,
                })
                // The H.264 profile is only a label here: browsers read the real one
                // from the stream. The highest is the closest to what we encode.
                .max_by_key(|p| p.spec().format.profile_level_id);
            if let Some(params) = best {
                return Ok((params.pt(), codec));
            }
        }
        bail!("the browser takes none of our codecs over WebRTC")
    }

    /// Answers with a film that never ends.
    fn media(self: &Arc<Self>, mut stream: TcpStream) -> Result<()> {
        if self.settings.through == Through::Webrtc || !self.settings.codecs.contains(&Codec::H264)
        {
            write!(
                stream,
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n"
            )?;
            return Ok(());
        }
        warn!("SLOW ROUTE: the page plays the picture as a film, about a second late");
        let (frames, incoming) = sync_channel(8);
        let viewer = Arc::new(Viewer::new(
            Codec::H264,
            Way::Media(Film {
                frames,
                waiting: AtomicUsize::new(0),
                last_key: Mutex::new(Instant::now()),
            }),
        ));
        self.admit(&viewer);
        let result = self.film(&mut stream, &viewer, &incoming);
        self.dismiss(&viewer);
        result
    }

    fn film(
        &self,
        stream: &mut TcpStream,
        viewer: &Viewer,
        incoming: &Receiver<EncodedFrame>,
    ) -> Result<()> {
        stream.set_nodelay(true)?;
        let mut muxer: Option<mp4::Muxer> = None;
        while !viewer.over.load(Ordering::Relaxed) {
            let Ok(frame) = incoming.recv_timeout(Duration::from_millis(500)) else {
                continue;
            };
            let mut out = Vec::new();
            let muxer = match &mut muxer {
                Some(muxer) => muxer,
                None => {
                    let new = mp4::Muxer::new(&frame.data, self.settings.size, frame.captured)?;
                    write!(
                        out,
                        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nCache-Control: no-store\r\n\
                         Connection: close\r\n\r\n",
                        new.content_type()
                    )?;
                    out.extend(new.header());
                    muxer.insert(new)
                }
            };
            out.extend(muxer.fragment(&frame.data, frame.key_frame, frame.captured));
            stream.write_all(&out)?;
            if let Way::Media(film) = &viewer.way {
                film.waiting.fetch_sub(1, Ordering::Relaxed);
            }
        }
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.forget_page();
    }
}

/// Passes frames of one codec on to the open page.
pub struct Feed {
    server: Arc<Server>,
    codec: Codec,
}

impl Feed {
    /// Nobody, if the page has meanwhile asked for another codec.
    fn viewer(&self) -> Option<Arc<Viewer>> {
        lock(&self.server.viewer)
            .clone()
            .filter(|v| v.codec == self.codec)
    }
}

impl FrameSink for Feed {
    fn push(&self, frame: EncodedFrame) {
        if frame.kind == Kind::Audio {
            if let Some(viewer) = self.viewer()
                && let Err(e) = viewer.send_sound(frame)
            {
                debug!("sound not sent: {e:#}");
            }
            return;
        }
        let encoded = now_ns();
        let Some(viewer) = self.viewer() else { return };
        let (key, size, captured) = (frame.key_frame, frame.data.len(), frame.captured);
        match viewer.send(frame) {
            Ok(true) => {
                let mut stats = lock(&self.server.stats);
                stats.frames += 1;
                stats.key_frames += u32::from(key);
                stats.bytes += size;
                let us = encoded.saturating_sub(captured) / 1000;
                stats.encode_us.push(us as u32);
                let gap = captured.saturating_sub(stats.last) / 1_000_000;
                if (25..95).contains(&gap) {
                    stats.gaps.push(gap as u32);
                }
                stats.last = captured;
            }
            Ok(false) => {}
            Err(e) => debug!("picture not sent: {e:#}"),
        }
    }

    fn congested(&self) -> bool {
        // Nothing to encode for as long as nobody watches.
        self.viewer().is_none_or(|v| v.congested())
    }

    fn needs_key_frame(&self) -> bool {
        self.viewer().is_some_and(|v| v.needs_key_frame())
    }
}

/// One browser that has the page open.
struct Viewer {
    codec: Codec,
    /// Set until a key frame has gone out. Pictures build on each other, so there is no
    /// use in sending others before.
    key_frame: AtomicBool,
    connected: AtomicBool,
    over: AtomicBool,
    way: Way,
}

enum Way {
    Rtc(Box<Rtp>),
    Media(Film),
}

struct Rtp {
    socket: UdpSocket,
    address: SocketAddr,
    buffer: Mutex<Duration>,
    max_playout_delay: Duration,
    mid: Mid,
    pt: Pt,
    rtc: Mutex<Rtc>,
    brake: Mutex<Brake>,
    sound: Option<Sound>,
}

struct Sound {
    mid: Mid,
    pt: Pt,
    /// Of the next frame, in samples.
    time: AtomicU64,
    /// The page would play it at once, so we keep it until the picture is due.
    held: Mutex<VecDeque<EncodedFrame>>,
}

impl Sound {
    /// Frames follow each other without a gap, whatever the capture times say, unless the
    /// two are far apart.
    fn next_time(&self, captured: u64) -> u64 {
        const FRAME: u64 = 480;
        let real = captured / 1000 * 48 / 1000;
        let next = self.time.load(Ordering::Relaxed);
        let time = if next.abs_diff(real) > 4 * FRAME {
            real
        } else {
            next
        };
        self.time.store(time + FRAME, Ordering::Relaxed);
        time
    }
}

/// Takes the sound that was captured `buffer` ago. What is much older was left over when the
/// sound was turned off, and is dropped.
fn take_due(held: &mut VecDeque<EncodedFrame>, now: u64, buffer: Duration) -> Vec<EncodedFrame> {
    let buffer = buffer.as_nanos() as u64;
    let age = |frame: &EncodedFrame| now.saturating_sub(frame.captured);
    let due = held.iter().take_while(|f| age(f) >= buffer).count();
    held.drain(..due)
        .filter(|f| buffer == 0 || age(f) < buffer + 200_000_000)
        .collect()
}

/// Halves the picture rate for a while after the page says that it is behind. It never stops
/// the picture, whatever the page says or fails to say.
#[derive(Default)]
struct Brake {
    until: Option<Instant>,
    sent: Option<Instant>,
}

impl Brake {
    const HOLD: Duration = Duration::from_millis(400);
    /// Between one and two pictures at 60 per second.
    const APART: Duration = Duration::from_millis(25);

    fn skip(&self, now: Instant) -> bool {
        self.until.is_some_and(|u| now < u) && self.sent.is_some_and(|s| now < s + Self::APART)
    }
}

struct Film {
    frames: SyncSender<EncodedFrame>,
    waiting: AtomicUsize,
    last_key: Mutex<Instant>,
}

/// The player forgets old pictures only back to a key frame.
const FILM_KEY_INTERVAL: Duration = Duration::from_secs(10);

impl Viewer {
    fn new(codec: Codec, way: Way) -> Self {
        Self {
            codec,
            key_frame: AtomicBool::new(true),
            connected: AtomicBool::new(matches!(way, Way::Media(_))),
            over: AtomicBool::new(false),
            way,
        }
    }

    fn congested(&self) -> bool {
        !self.connected.load(Ordering::Relaxed)
            || match &self.way {
                Way::Rtc(rtp) => lock(&rtp.brake).skip(Instant::now()),
                Way::Media(film) => film.waiting.load(Ordering::Relaxed) > 2,
            }
    }

    fn needs_key_frame(&self) -> bool {
        self.key_frame.load(Ordering::Relaxed)
            || matches!(&self.way, Way::Media(f) if lock(&f.last_key).elapsed() > FILM_KEY_INTERVAL)
    }

    fn send_sound(&self, frame: EncodedFrame) -> Result<()> {
        let Way::Rtc(rtp) = &self.way else {
            return Ok(());
        };
        let Some(sound) = &rtp.sound else {
            return Ok(());
        };
        if !self.connected.load(Ordering::Relaxed) {
            return Ok(());
        }
        let buffer = *lock(&rtp.buffer);
        let due = {
            let mut held = lock(&sound.held);
            held.push_back(frame);
            take_due(&mut held, now_ns(), buffer)
        };
        for frame in due {
            self.write_sound(rtp, sound, frame, buffer)?;
        }
        Ok(())
    }

    fn write_sound(
        &self,
        rtp: &Rtp,
        sound: &Sound,
        frame: EncodedFrame,
        held: Duration,
    ) -> Result<()> {
        // Going by when it is sent. The page would take the time that we held it for a slow
        // network, and add a buffer of that size.
        let time = sound.next_time(frame.captured + held.as_nanos() as u64);
        let mut rtc = lock(&rtp.rtc);
        let now = Instant::now();
        rtc.writer(sound.mid).context("no sound agreed")?.write(
            sound.pt,
            now,
            MediaTime::new(time, Frequency::FORTY_EIGHT_KHZ),
            frame.data,
        )?;
        rtc.handle_input(Input::Timeout(now))?;
        self.drain(rtp, &mut rtc)?;
        Ok(())
    }

    /// Returns whether the picture went out.
    fn send(&self, frame: EncodedFrame) -> Result<bool> {
        if !self.connected.load(Ordering::Relaxed) {
            return Ok(false);
        }
        match &self.way {
            Way::Rtc(rtp) => {
                if frame.key_frame {
                    self.key_frame.store(false, Ordering::Relaxed);
                }
                let mut rtc = lock(&rtp.rtc);
                let now = Instant::now();
                let buffer = *lock(&rtp.buffer);
                let longest = rtp.max_playout_delay.max(buffer);
                let min = MediaTime::from_millis(buffer.as_millis() as u64);
                let max = MediaTime::from_millis(longest.as_millis() as u64);
                let time = MediaTime::from_90khz(frame.captured / 1000 * 9 / 100);
                rtc.writer(rtp.mid)
                    .context("no video agreed")?
                    .playout_delay(min, max)
                    .write(rtp.pt, now, time, frame.data)?;
                lock(&rtp.brake).sent = Some(now);
                rtc.handle_input(Input::Timeout(now))?;
                self.drain(rtp, &mut rtc)?;
            }
            Way::Media(film) => {
                if frame.key_frame {
                    self.key_frame.store(false, Ordering::Relaxed);
                    *lock(&film.last_key) = Instant::now();
                } else if self.key_frame.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                film.waiting.fetch_add(1, Ordering::Relaxed);
                if film.frames.try_send(frame).is_err() {
                    film.waiting.fetch_sub(1, Ordering::Relaxed);
                    self.key_frame.store(true, Ordering::Relaxed);
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Sends what is due, and returns when there will be more.
    fn drain(&self, rtp: &Rtp, rtc: &mut Rtc) -> Result<Instant> {
        loop {
            match rtc.poll_output()? {
                Output::Timeout(at) => return Ok(at),
                Output::Transmit(packet) => {
                    // Lost packets are asked for again.
                    let _ = rtp.socket.send_to(&packet.contents, packet.destination);
                }
                Output::Event(Event::Connected) => {
                    info!("the page is connected");
                    self.connected.store(true, Ordering::Relaxed);
                    self.key_frame.store(true, Ordering::Relaxed);
                }
                Output::Event(Event::KeyframeRequest(_)) => {
                    self.key_frame.store(true, Ordering::Relaxed);
                }
                Output::Event(Event::IceConnectionStateChange(
                    IceConnectionState::Disconnected,
                )) => self.over.store(true, Ordering::Relaxed),
                Output::Event(_) => {}
            }
        }
    }

    fn run(&self) -> Result<()> {
        let Way::Rtc(rtp) = &self.way else {
            return Ok(());
        };
        let started = Instant::now();
        let mut buffer = vec![0; 2048];
        let mut heard = false;
        while !self.over.load(Ordering::Relaxed) {
            if !self.connected.load(Ordering::Relaxed)
                && started.elapsed() > Duration::from_secs(20)
            {
                bail!(
                    "the browser never connected; {}",
                    if heard {
                        "it did send something"
                    } else {
                        "nothing came from it"
                    }
                );
            }
            let next = {
                let mut rtc = lock(&rtp.rtc);
                rtc.handle_input(Input::Timeout(Instant::now()))?;
                self.drain(rtp, &mut rtc)?
            };
            // Sending a picture can bring the next deadline forward, so do not sleep long.
            let wait = next
                .saturating_duration_since(Instant::now())
                .clamp(Duration::from_millis(1), Duration::from_millis(10));
            rtp.socket.set_read_timeout(Some(wait))?;
            let (n, source) = match rtp.socket.recv_from(&mut buffer) {
                Ok(got) => got,
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::ConnectionRefused
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            heard = true;
            let Ok(contents) = buffer[..n].try_into() else {
                continue;
            };
            let mut rtc = lock(&rtp.rtc);
            rtc.handle_input(Input::Receive(
                Instant::now(),
                Receive {
                    proto: Protocol::Udp,
                    source,
                    destination: rtp.address,
                    contents,
                },
            ))?;
            self.drain(rtp, &mut rtc)?;
        }
        Ok(())
    }
}

struct Request {
    method: String,
    path: String,
    body: String,
}

/// Returns nothing if the other side has no more to ask.
fn read_request(stream: &mut impl Read) -> Result<Option<Request>> {
    let mut data = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        if let Some(request) = parse_request(&data)? {
            return Ok(Some(request));
        }
        let n = stream.read(&mut chunk)?;
        if n == 0 && data.is_empty() {
            return Ok(None);
        }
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
    fn sound_has_even_times() {
        let sound = Sound {
            mid: "0".into(),
            pt: 1.into(),
            time: AtomicU64::new(0),
            held: Mutex::default(),
        };
        let ms = 1_000_000;
        assert_eq!(sound.next_time(1000 * ms), 48_000);
        assert_eq!(sound.next_time(1013 * ms), 48_480);
        assert_eq!(sound.next_time(1019 * ms), 48_960);
        assert_eq!(sound.next_time(1500 * ms), 72_000, "after a pause");
    }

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
    fn sound_waits_for_the_picture() {
        let frame = |ms: u64| EncodedFrame {
            kind: Kind::Audio,
            data: Vec::new(),
            key_frame: true,
            captured: ms * 1_000_000,
        };
        let mut held: VecDeque<_> = [100, 400, 410, 700].map(frame).into();
        let buffer = Duration::from_millis(250);
        let due = take_due(&mut held, 660_000_000, buffer);
        let times: Vec<_> = due.iter().map(|f| f.captured / 1_000_000).collect();
        assert_eq!(times, [400, 410]);
        assert_eq!(held.len(), 1);
        assert_eq!(take_due(&mut held, 700_000_000, Duration::ZERO).len(), 1);
    }

    #[test]
    fn brake_halves_the_rate_and_lets_go() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut brake = Brake {
            until: None,
            sent: Some(at(0)),
        };
        assert!(!brake.skip(at(16)));
        brake.until = Some(at(400));
        assert!(brake.skip(at(16)) && !brake.skip(at(33)));
        assert!(!brake.skip(at(400)));
        brake.sent = None;
        assert!(!brake.skip(at(1)));
    }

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
