// SPDX-License-Identifier: GPL-3.0-only

//! Shows something on a TV from start to stop, whatever the protocol, and connects again
//! when the TV goes away. This is what the service runs.

use std::net::SocketAddr;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail, ensure};
use tracing::{info, warn};

use crate::capture::{Capture, Ended, Source};
use crate::cast::{self, Connection, EndedOnTv, Offer};
use crate::media::{
    self, Codec, EncodedFrame, EncoderChoice, FrameSink, Kind, Pipeline, SoundFormat, VideoSettings,
};
use crate::network::Network;
use crate::page::Page;
use crate::rate::RateControl;
use crate::tv::{self, Tv};
use crate::{airplay, fit, web};

/// How long to look for a TV that went away. Meanwhile the extra monitor stays.
const PATIENCE: Duration = Duration::from_secs(30);
/// How long to search for a TV that is not known to be there.
const SEARCH: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Web,
    Airplay,
    Cast,
}

impl Protocol {
    pub const ALL: [Self; 3] = [Self::Web, Self::Airplay, Self::Cast];

    pub fn name(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Airplay => "airplay",
            Self::Cast => "cast",
        }
    }

    pub fn works_with(self, tv: &Tv) -> bool {
        match self {
            Self::Web | Self::Cast => tv.cast.is_some(),
            Self::Airplay => tv.airplay.is_some(),
        }
    }
}

/// What the TV is used for, which decides what matters more: a short delay or smooth motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Purpose {
    #[default]
    Work,
    Film,
}

impl Purpose {
    pub const ALL: [Self; 2] = [Self::Work, Self::Film];

    pub fn name(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Film => "film",
        }
    }
}

/// Best first: how it feels on a Samsung S90F, for work and for films.
const ORDER: [Protocol; 3] = [Protocol::Web, Protocol::Airplay, Protocol::Cast];

/// How to choose the way to the TV.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Route {
    /// Only this one, with the shortest delay. Otherwise the best one that works.
    pub protocol: Option<Protocol>,
    pub purpose: Purpose,
    /// To be tried before the others, for `purpose`.
    pub prefer: Option<Protocol>,
    /// Instead of what `delay` has for films.
    pub film_delay: Option<Duration>,
}

impl Route {
    /// None if the protocol was chosen by hand.
    pub fn purpose(&self) -> Option<Purpose> {
        self.protocol.is_none().then_some(self.purpose)
    }

    /// How long after being captured a picture is to be shown. The more, the longer a hiccup
    /// of the network can be without anybody noticing. The page counts from when it gets the
    /// picture. The numbers for films are guesses, not tried on a TV yet.
    fn delay(&self, protocol: Protocol) -> Duration {
        let film = self.purpose() == Some(Purpose::Film);
        if film && let Some(delay) = self.film_delay {
            return delay;
        }
        Duration::from_millis(match (protocol, film) {
            (Protocol::Web, false) => 0,
            (Protocol::Web, true) => 250,
            (Protocol::Airplay, false) => 40,
            (Protocol::Airplay, true) => 300,
            (Protocol::Cast, false) => 120,
            (Protocol::Cast, true) => 600,
        })
    }

    /// What to try, best first.
    fn candidates(&self, tv: &Tv) -> Vec<Protocol> {
        let mut all = match self.protocol {
            Some(only) => vec![only],
            None => self.prefer.into_iter().chain(ORDER).collect(),
        };
        let mut seen = Vec::new();
        all.retain(|p| {
            let new = !seen.contains(p);
            seen.push(*p);
            new && p.works_with(tv)
        });
        all
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub source: Source,
    pub sound_on_tv: bool,
    pub route: Route,
    /// What opens our page on the TV.
    pub receiver: cast::Receiver,
    pub size: (u32, u32),
    pub bitrate_kbps: Option<u32>,
}

pub enum Command {
    Show(Source),
    Sound(bool),
    /// An empty one gives up on it.
    Pin(String),
    /// Switch to this one, or to the best one that works.
    Protocol(Option<Protocol>),
    /// Switch to the best one for this, and try the other one first, if given.
    Purpose(Purpose, Option<Protocol>),
    Stop,
}

/// What connecting is busy with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Searching for the TV on the network.
    Finding,
    Opening,
    /// The page on the TV is loading.
    Waiting,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    Connecting,
    NeedsPin,
    Casting,
    /// Until this many seconds after 1970.
    Reconnecting(i64),
    Stopped(&'static str, String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub stage: Stage,
    pub source: Source,
    pub sound_on_tv: bool,
    /// The one in use, or being tried.
    pub protocol: Option<Protocol>,
    /// What was asked for. None is for the best one that works.
    pub wanted: Option<Protocol>,
    /// Did not work when it was switched to, and why, so the one before came back.
    pub failed: Option<(Protocol, &'static str)>,
    /// None if the protocol was chosen by hand.
    pub purpose: Option<Purpose>,
    /// Was asked for, but none of its protocols worked, so all is as before.
    pub failed_purpose: Option<Purpose>,
    /// Another one that may be better, once the current one went badly for a while.
    pub suggested: Option<Protocol>,
    /// Matters only while connecting.
    pub step: Step,
    /// Only while casting.
    pub quality: Option<Quality>,
}

impl Status {
    pub fn new(options: &Options) -> Self {
        Self {
            stage: Stage::Connecting,
            source: options.source.clone(),
            sound_on_tv: options.sound_on_tv,
            protocol: options.route.protocol,
            wanted: options.route.protocol,
            failed: None,
            purpose: options.route.purpose(),
            failed_purpose: None,
            suggested: None,
            step: Step::Opening,
            quality: None,
        }
    }
}

/// How well it goes, measured over a second.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Quality {
    /// Pictures per second. A still screen needs only a few.
    pub fps: u32,
    /// From capture to the picture being on the TV, without the way through the network.
    /// Most TVs do not tell.
    pub delay_ms: Option<u32>,
}

/// What a connection tells about the last second.
struct Measured {
    quality: Quality,
    /// Whether it went badly. None if there was too little motion to tell.
    bad: Option<bool>,
}

impl Measured {
    /// A still screen is sent about 10 times per second.
    fn new(quality: Quality, wanted: u64, bad: bool) -> Self {
        Self {
            quality,
            bad: (wanted >= 15).then_some(bad),
        }
    }
}

/// Counts the seconds that went badly against those that went well.
#[derive(Default)]
struct Trouble(u32);

impl Trouble {
    /// Returns whether there has been so much that the user must have noticed.
    fn add(&mut self, bad: Option<bool>) -> bool {
        match bad {
            Some(true) => self.0 += 1,
            Some(false) => self.0 = self.0.saturating_sub(1),
            None => {}
        }
        self.0 >= 10
    }
}

/// Why casting ended, in a word that other programs can rely on.
#[derive(Debug)]
struct Reason(&'static str);

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

fn reason(error: &anyhow::Error) -> &'static str {
    if let Some(reason) = error.downcast_ref::<Reason>() {
        reason.0
    } else if error.is::<EndedOnTv>() {
        "ended_on_tv"
    } else if error.is::<airplay::Refused>() || error.is::<cast::NotAllowed>() {
        "refused"
    } else if error.is::<cast::NoSuchApp>() {
        "receiver_unavailable"
    } else if error.is::<airplay::Unsupported>() {
        "not_supported"
    } else {
        "tv_unreachable"
    }
}

/// Whether not even a refusal came back.
fn nobody_there(error: &anyhow::Error) -> bool {
    use std::io::ErrorKind::{HostUnreachable, NetworkUnreachable, TimedOut};
    let mut causes = error
        .chain()
        .filter_map(|c| c.downcast_ref::<std::io::Error>());
    causes.any(|e| matches!(e.kind(), HostUnreachable | NetworkUnreachable | TimedOut))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Gets the frames and hands them to the current connection, if there is one. So capture
/// can go on while the TV is away.
#[derive(Default)]
struct Relay(Mutex<Target>);

#[derive(Default)]
struct Target {
    sink: Option<Arc<dyn FrameSink>>,
    /// A new connection cannot do anything with a picture that builds on others.
    fresh: bool,
}

impl Relay {
    fn set(&self, sink: Option<Arc<dyn FrameSink>>) {
        *lock(&self.0) = Target { sink, fresh: true };
    }

    fn sink(&self) -> Option<Arc<dyn FrameSink>> {
        lock(&self.0).sink.clone()
    }
}

impl FrameSink for Relay {
    fn push(&self, frame: EncodedFrame) {
        let sink = {
            let mut target = lock(&self.0);
            if frame.kind == Kind::Video {
                if target.fresh && !frame.key_frame {
                    return;
                }
                target.fresh = false;
            }
            target.sink.clone()
        };
        if let Some(sink) = sink {
            sink.push(frame);
        }
    }

    fn congested(&self) -> bool {
        self.sink().is_none_or(|s| s.congested())
    }

    fn sound_format(&self) -> SoundFormat {
        self.sink().map_or(SoundFormat::Opus, |s| s.sound_format())
    }

    fn needs_key_frame(&self) -> bool {
        lock(&self.0).fresh || self.sink().is_some_and(|s| s.needs_key_frame())
    }
}

/// A connection that the TV is showing a picture from. Dropping it ends it.
trait Link: Send {
    fn sink(&self) -> Arc<dyn FrameSink>;
    fn settings(&self) -> VideoSettings;
    /// Whether the TV takes sound.
    fn has_sound(&self) -> bool {
        true
    }
    /// What happened since the last time. Called every second. Only the page tells what is on
    /// the TV. The others know just whether the network kept up.
    fn measure(&mut self, pipeline: &Pipeline) -> Measured;
    /// Returns what went wrong, if anything did. Called often.
    fn check(&mut self, pipeline: &Pipeline) -> Result<()>;

    /// Shows pictures this long after they were captured from now on. Returns whether that
    /// works without a new connection.
    fn set_delay(&mut self, _: Duration) -> bool {
        false
    }
}

struct WebLink {
    server: Arc<web::Server>,
    app: Page,
    codec: Codec,
    settings: VideoSettings,
    delay: Duration,
    last_shown: Instant,
}

impl Link for WebLink {
    fn sink(&self) -> Arc<dyn FrameSink> {
        self.server.feed(self.codec)
    }

    fn settings(&self) -> VideoSettings {
        self.settings.clone()
    }

    fn measure(&mut self, pipeline: &Pipeline) -> Measured {
        let mut stats = self.server.take_stats();
        let wanted = u64::from(stats.frames) + pipeline.take_skipped();
        let Some(shown) = self.server.take_shown() else {
            let quality = Quality {
                fps: stats.frames,
                delay_ms: None,
            };
            return Measured { quality, bad: None };
        };
        stats.encode_us.sort_unstable();
        let encode = stats.encode_us.get(stats.encode_us.len() / 2);
        let quality = Quality {
            fps: shown.fps,
            delay_ms: Some(shown.took_ms + encode.unwrap_or(&0) / 1000),
        };
        let bad = stats.late > 0
            || shown.freezes > 0
            || shown.took_ms > web::too_late(self.delay)
            || u64::from(shown.fps) * 10 < wanted * 6;
        Measured::new(quality, wanted, bad)
    }

    fn check(&mut self, _: &Pipeline) -> Result<()> {
        self.app.check()?;
        if self.server.showing() {
            self.last_shown = Instant::now();
        }
        // The page gets a moment to come back by itself.
        ensure!(
            self.last_shown.elapsed() < Duration::from_secs(4),
            "the page on the TV is gone"
        );
        Ok(())
    }

    fn set_delay(&mut self, delay: Duration) -> bool {
        self.server.set_buffer(delay);
        self.delay = delay;
        true
    }
}

struct AirplayLink {
    session: airplay::Session,
    sender: Arc<airplay::Sender>,
    settings: VideoSettings,
}

impl Link for AirplayLink {
    fn sink(&self) -> Arc<dyn FrameSink> {
        self.sender.clone()
    }

    fn settings(&self) -> VideoSettings {
        self.settings.clone()
    }

    fn has_sound(&self) -> bool {
        self.sender.has_sound()
    }

    fn measure(&mut self, pipeline: &Pipeline) -> Measured {
        let fps = self.sender.take_stats().frames;
        let skipped = pipeline.take_skipped();
        let quality = Quality {
            fps,
            delay_ms: None,
        };
        Measured::new(quality, u64::from(fps) + skipped, skipped > 0)
    }

    fn check(&mut self, _: &Pipeline) -> Result<()> {
        self.session.check()
    }
}

struct CastLink {
    session: cast::Session,
    transport: Arc<cast::sender::Transport>,
    settings: VideoSettings,
    rate: RateControl,
}

impl Link for CastLink {
    fn sink(&self) -> Arc<dyn FrameSink> {
        self.transport.clone()
    }

    fn settings(&self) -> VideoSettings {
        self.settings.clone()
    }

    fn measure(&mut self, pipeline: &Pipeline) -> Measured {
        let skipped = pipeline.take_skipped();
        let Some(stats) = self.transport.take_stats(Kind::Video) else {
            return Measured::new(Quality::default(), 0, false);
        };
        let kbps = self
            .rate
            .update(skipped > 0, stats.retransmitted, stats.frames);
        if let Some(kbps) = kbps {
            pipeline.set_bitrate(kbps);
        }
        let quality = Quality {
            fps: stats.frames,
            delay_ms: None,
        };
        Measured::new(quality, u64::from(stats.frames) + skipped, skipped > 0)
    }

    fn check(&mut self, _: &Pipeline) -> Result<()> {
        self.session.check()
    }
}

/// What a thread that connects tells the main one.
enum News {
    NeedsPin,
    Trying(Protocol),
    Step(Step),
    /// Where the TV is now, on which network.
    Found(Box<Tv>, Network),
    Done(Result<Box<dyn Link>>),
}

/// Everything it takes to connect. That takes a while, so it has its own thread.
#[derive(Clone)]
struct Connector {
    tv: Tv,
    /// Where the address of the TV is known to be right.
    network: Option<Network>,
    options: Options,
    /// The page keeps its address, so that it can come back after a break.
    server: Arc<Mutex<Option<Arc<web::Server>>>>,
}

/// Held while connecting. An attempt we gave up on has to end, and close what it opened on
/// the TV, before the next one starts.
static TURN: Mutex<()> = Mutex::new(());

impl Connector {
    /// The PIN goes to the sender that comes back.
    fn start(&self, protocols: Vec<Protocol>) -> (Receiver<News>, Sender<String>) {
        let (news, listen) = channel();
        let (pin, pins) = channel();
        let mut this = self.clone();
        std::thread::spawn(move || {
            let _turn = lock(&TURN);
            if let Err(e) = this.locate(&news) {
                let _ = news.send(News::Done(Err(e)));
                return;
            }
            let mut failed = None;
            for protocol in protocols {
                // Nobody waits for us any more.
                if news.send(News::Trying(protocol)).is_err() {
                    return;
                }
                info!("connecting over {}", protocol.name());
                match this.connect(protocol, &news, &pins) {
                    Ok(link) => {
                        // If nobody takes it, it is dropped here, which ends it.
                        let _ = news.send(News::Done(Ok(link)));
                        return;
                    }
                    Err(e) => {
                        warn!("{}: {e:#}", protocol.name());
                        // Other ways to the same address would only take longer to fail.
                        let stop = reason(&e) == "wrong_pin" || nobody_there(&e);
                        failed = Some(e);
                        if stop {
                            break;
                        }
                    }
                }
            }
            let failed = failed.unwrap_or_else(|| anyhow::anyhow!("this TV has no such protocol"));
            let _ = news.send(News::Done(Err(failed)));
        });
        (listen, pin)
    }

    /// Makes sure that the address is that of our TV and not of somebody else's.
    fn locate(&mut self, news: &Sender<News>) -> Result<()> {
        let network = Network::current();
        if self.network.as_ref() == Some(&network) || self.tv.is_local() {
            return Ok(());
        }
        let _ = news.send(News::Step(Step::Finding));
        info!("looking for {}", self.tv.name);
        self.tv = tv::find(&self.tv, SEARCH).context("the TV is not on this network")?;
        let _ = news.send(News::Found(Box::new(self.tv.clone()), network));
        Ok(())
    }

    fn connect(
        &self,
        protocol: Protocol,
        news: &Sender<News>,
        pins: &Receiver<String>,
    ) -> Result<Box<dyn Link>> {
        let cast = || Ok::<_, anyhow::Error>(self.tv.cast.as_ref().context("no Cast")?.addr);
        Ok(match protocol {
            Protocol::Web => Box::new(self.web(cast()?, news)?),
            Protocol::Cast => Box::new(self.cast(cast()?)?),
            Protocol::Airplay => {
                let addr = self.tv.airplay.as_ref().context("no AirPlay")?.addr;
                Box::new(self.airplay(addr, news, pins)?)
            }
        })
    }

    fn settings(&self, encoder: EncoderChoice, kbps: u32) -> VideoSettings {
        VideoSettings {
            encoder,
            width: self.options.size.0,
            height: self.options.size.1,
            fps: 60,
            bitrate_kbps: self.options.bitrate_kbps.unwrap_or(kbps),
            full_range: false,
        }
    }

    fn encoders(codecs: &[Codec]) -> Result<Vec<EncoderChoice>> {
        let found = media::find_encoders(codecs);
        ensure!(!found.is_empty(), Reason("no_encoder"));
        Ok(found)
    }

    fn web(&self, addr: SocketAddr, news: &Sender<News>) -> Result<WebLink> {
        let encoders = web::encoders(None)?;
        let server = {
            let mut server = lock(&self.server);
            match &*server {
                Some(server) => server.clone(),
                None => {
                    let settings = |port| web::Settings {
                        port: self.options.receiver.needs_server().then_some(port),
                        through: web::Through::Webrtc,
                        codecs: encoders.iter().map(|e| e.codec).collect(),
                        size: self.options.size,
                        max_playout_delay: Duration::ZERO,
                        only: Some(addr.ip()),
                        sound: true,
                        print: false,
                    };
                    let new = web::Server::start(settings(web::PORT))
                        .or_else(|_| web::Server::start(settings(0)))?;
                    server.insert(new).clone()
                }
            }
        };
        let mut connection = Connection::open(addr)?;
        let receiver = &self.options.receiver;
        if !connection.abilities(receiver)?.1 {
            ensure!(!receiver.needs_server(), cast::NoSuchApp);
            info!("the device does not offer our receiver app, trying to start it anyway");
        }
        let delay = self.options.route.delay(Protocol::Web);
        server.set_buffer(delay);
        server.forget_page();
        let mut app = Page::open(connection, receiver, server.clone())?;
        let _ = news.send(News::Step(Step::Waiting));
        let until = Instant::now() + Duration::from_secs(20);
        while !server.showing() {
            app.check()?;
            ensure!(Instant::now() < until, "the page on the TV did not connect");
            std::thread::sleep(Duration::from_millis(50));
        }
        let codec = server.wanted().context("the page is gone")?;
        let encoder = *encoders
            .iter()
            .find(|e| e.codec == codec)
            .context("no encoder for the page")?;
        Ok(WebLink {
            settings: self.settings(encoder, web::bitrate(codec)),
            server,
            app,
            codec,
            delay,
            last_shown: Instant::now(),
        })
    }

    fn airplay(
        &self,
        addr: SocketAddr,
        news: &Sender<News>,
        pins: &Receiver<String>,
    ) -> Result<AirplayLink> {
        let encoder = Self::encoders(&[Codec::H264])?[0];
        let route = &self.options.route;
        let delay = route.delay(Protocol::Airplay);
        // As far behind the picture as when that is shown as soon as possible, which is how
        // it was tuned by ear.
        let shortest = Route {
            protocol: Some(Protocol::Airplay),
            ..*route
        };
        let later = delay.saturating_sub(shortest.delay(Protocol::Airplay));
        let sound_delay = Some(airplay::SOUND_DELAY + later);
        let open = |again| -> Result<(airplay::Session, Arc<airplay::Sender>)> {
            let mut asked = false;
            let tv = airplay::Tv::new(addr, again, || {
                asked = true;
                news.send(News::NeedsPin).ok().context("stopped")?;
                match pins.recv_timeout(Duration::from_secs(180)) {
                    Err(RecvTimeoutError::Timeout) => bail!(Reason("refused")),
                    Ok(pin) if pin.is_empty() => bail!(Reason("refused")),
                    pin => pin.context("stopped"),
                }
            });
            let tv = tv.map_err(|e| match asked && e.is::<airplay::Refused>() {
                true => e.context(Reason("wrong_pin")),
                false => e,
            })?;
            let sender = airplay::Sender::new(&tv, delay, self.options.size, sound_delay);
            Ok((airplay::Session::open(&tv, &sender)?, sender))
        };
        let (session, sender) = match open(false) {
            // The TV has forgotten us. The new code also proves that it is the right TV.
            Err(e)
                if reason(&e) != "wrong_pin"
                    && (e.is::<airplay::Refused>() || e.is::<airplay::Stranger>()) =>
            {
                open(true)?
            }
            other => other?,
        };
        Ok(AirplayLink {
            session,
            sender,
            settings: VideoSettings {
                // As from Apple's own devices. TVs take it for that even if told otherwise.
                full_range: true,
                ..self.settings(encoder, 20_000)
            },
        })
    }

    fn cast(&self, addr: SocketAddr) -> Result<CastLink> {
        let encoders = Self::encoders(&[Codec::H264, Codec::Hevc])?;
        let mut connection = Connection::open(addr)?;
        ensure!(
            connection.abilities(&self.options.receiver)?.0,
            "the TV cannot show a live screen"
        );
        let (width, height) = self.options.size;
        let kbps = self.options.bitrate_kbps.unwrap_or(20_000);
        let (session, agreed) = connection.start(&Offer {
            codecs: encoders.iter().map(|e| e.codec).collect(),
            width,
            height,
            fps: 60,
            max_bitrate: kbps * 1000,
            target_delay: self.options.route.delay(Protocol::Cast),
            // It can be turned on later.
            audio: true,
        })?;
        let transport = session.transport().context("no transport")?;
        let encoder = *encoders
            .iter()
            .find(|e| e.codec == agreed.codec)
            .context("the TV chose a codec that was not offered")?;
        let kbps = agreed
            .limits
            .max_bitrate
            .map_or(kbps, |b| kbps.min(b / 1000));
        let (width, height) = fit((width, height), agreed.limits.max_size);
        Ok(CastLink {
            session,
            transport,
            settings: VideoSettings {
                encoder,
                width,
                height,
                fps: agreed.limits.max_fps.unwrap_or(60).min(60),
                bitrate_kbps: kbps,
                full_range: false,
            },
            rate: RateControl::new(kbps),
        })
    }
}

struct Picture {
    pipeline: Pipeline,
    capture: Arc<Capture>,
    settings: VideoSettings,
}

/// How long GStreamer, PipeWire and GNOME Shell together may take to end something. They have
/// been seen to hang on a busy computer, and nobody could stop casting then.
const ENDING: Duration = Duration::from_secs(4);

/// Runs it in a thread of its own, and returns whether it was done in time.
fn in_time(limit: Duration, work: impl FnOnce() + Send + 'static) -> bool {
    let (done, wait) = channel();
    std::thread::spawn(move || {
        work();
        let _ = done.send(());
    });
    wait.recv_timeout(limit) != Err(RecvTimeoutError::Timeout)
}

impl Picture {
    /// Ends what makes the picture, and leaves the capture as it is.
    fn into_capture(self) -> Arc<Capture> {
        let Self {
            pipeline, capture, ..
        } = self;
        if !in_time(ENDING, move || drop(pipeline)) {
            warn!("the old picture does not end");
        }
        capture
    }

    fn end(self) {
        let capture = Arc::downgrade(&self.capture);
        in_time(ENDING, move || drop(self));
        // Still there if this hangs, or if an earlier picture of the same capture does.
        let Some(capture) = capture.upgrade() else {
            return;
        };
        warn!("the picture does not end, so its capture is taken away");
        in_time(Duration::from_secs(1), move || capture.abandon());
    }
}

struct Cast<'a> {
    status: Status,
    wants_sound: bool,
    report: &'a dyn Fn(&Status),
    relay: Arc<Relay>,
    picture: Option<Picture>,
    link: Option<Box<dyn Link>>,
}

impl Cast<'_> {
    fn stage(&mut self, stage: Stage) {
        self.status.quality = None;
        self.status.stage = stage;
        (self.report)(&self.status);
    }

    fn disconnect(&mut self) {
        self.relay.set(None);
        self.link = None;
    }

    /// Returns when to give up, and when to try next.
    fn wait_for_tv(&mut self) -> Result<(Instant, Instant)> {
        let now = Instant::now();
        let until = SystemTime::now() + PATIENCE;
        let until = until.duration_since(SystemTime::UNIX_EPOCH)?.as_secs();
        self.stage(Stage::Reconnecting(until as i64));
        Ok((now + PATIENCE, now))
    }

    /// Shows the source through this connection. What is there already stays.
    fn show(&mut self, link: Box<dyn Link>) -> Result<()> {
        let settings = link.settings();
        self.relay.set(Some(link.sink()));
        self.link = Some(link);
        if self.picture.as_ref().is_none_or(|p| p.settings != settings) {
            let capture = match self.picture.take() {
                Some(picture) => picture.into_capture(),
                None => self.capture()?,
            };
            self.start(capture, settings)?;
        }
        Ok(())
    }

    fn capture(&self) -> Result<Arc<Capture>> {
        let capture = Capture::open(&self.status.source, false).map_err(|e| {
            e.context(Reason(match self.status.source {
                Source::Window(id) if !Capture::window_exists(id) => "window_closed",
                _ => "capture_denied",
            }))
        })?;
        Ok(Arc::new(capture))
    }

    fn start(&mut self, capture: Arc<Capture>, settings: VideoSettings) -> Result<()> {
        let pipeline = Pipeline::start(capture.clone(), &settings, false, self.relay.clone())
            .context(Reason("failed"))?;
        self.picture = Some(Picture {
            pipeline,
            capture,
            settings,
        });
        self.update_sound();
        Ok(())
    }

    fn change_source(&mut self, source: Source) -> Result<()> {
        if source == self.status.source {
            return Ok(());
        }
        self.status.source = source;
        // The old picture has to go first, and its virtual monitor with it.
        let settings = self.picture.take().map(|picture| {
            let settings = picture.settings.clone();
            picture.end();
            settings
        });
        if let Some(settings) = settings {
            let capture = self.capture()?;
            self.start(capture, settings)?;
        }
        (self.report)(&self.status);
        Ok(())
    }

    fn change_sound(&mut self, on_tv: bool) {
        self.wants_sound = on_tv;
        self.update_sound();
        (self.report)(&self.status);
    }

    /// Sound stays on the computer if the TV would not play it.
    fn update_sound(&mut self) {
        let on_tv = self.wants_sound && self.link.as_ref().is_none_or(|l| l.has_sound());
        self.status.sound_on_tv = on_tv;
        if let Some(picture) = &mut self.picture {
            picture.pipeline.set_sound(on_tv);
            self.status.sound_on_tv = picture.pipeline.has_sound();
        }
    }

    /// Fails if there is nothing to show any more, which connecting again cannot help.
    fn check_picture(&self) -> Result<()> {
        let Some(picture) = &self.picture else {
            return Ok(());
        };
        let ended = || {
            picture.capture.ended().map(|e| match e {
                Ended::WindowClosed => Reason("window_closed"),
                Ended::ByUser => Reason("user"),
            })
        };
        if let Some(why) = ended() {
            bail!(why);
        }
        if let Err(e) = picture.pipeline.check() {
            // The stream can break a moment before GNOME says why.
            std::thread::sleep(Duration::from_millis(300));
            return Err(e.context(ended().unwrap_or(Reason("failed"))));
        }
        Ok(())
    }
}

/// Runs until stopped, and reports every change. The last report is `Stage::Stopped`.
/// `network` is where the TV was seen lately, if it was.
pub fn run(
    tv: Tv,
    network: Option<Network>,
    options: Options,
    commands: &Receiver<Command>,
    report: &dyn Fn(&Status),
) {
    let mut cast = Cast {
        status: Status::new(&options),
        wants_sound: options.sound_on_tv,
        report,
        relay: Arc::default(),
        picture: None,
        link: None,
    };
    let (why, detail) = match cast_until_stopped(&mut cast, tv, network, options, commands) {
        Ok(()) => ("user", String::new()),
        Err(e) => (reason(&e), format!("{e:#}")),
    };
    info!("stopped: {why} {detail}");
    // The user should not have to wait for the TV to say goodbye.
    if let Some(picture) = cast.picture.take() {
        picture.end();
    }
    cast.stage(Stage::Stopped(why, detail));
    cast.relay.set(None);
    cast.link = None;
}

/// What to go back to if a switch does not work.
struct Before {
    protocol: Protocol,
    route: Route,
    /// What was asked for before, if it is to be shown again.
    wanted: Option<Protocol>,
    failed_purpose: Option<Purpose>,
}

fn cast_until_stopped(
    cast: &mut Cast,
    tv: Tv,
    network: Option<Network>,
    options: Options,
    commands: &Receiver<Command>,
) -> Result<()> {
    gstreamer::init()?;
    let protocols = options.route.candidates(&tv);
    let mut connector = Connector {
        tv,
        network,
        options,
        server: Arc::default(),
    };
    cast.stage(Stage::Connecting);
    let mut attempt = Some(connector.start(protocols));
    let mut before: Option<Before> = None;
    // Set while going back to it.
    let mut returning = false;
    // Set while the TV is away: when to give up, and when to try next.
    let mut patience: Option<(Instant, Instant)> = None;
    let mut measured = Instant::now();
    let mut trouble = Trouble::default();
    let mut has_suggested = false;
    loop {
        match commands.recv_timeout(Duration::from_millis(50)) {
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Ok(Command::Show(source)) => {
                cast.status.failed = None;
                cast.status.failed_purpose = None;
                cast.change_source(source)?;
            }
            Ok(Command::Sound(on_tv)) => {
                cast.status.failed = None;
                cast.status.failed_purpose = None;
                cast.change_sound(on_tv);
            }
            Ok(command @ (Command::Protocol(_) | Command::Purpose(..))) => {
                let Some(current) = cast.status.protocol else {
                    continue;
                };
                if cast.status.stage != Stage::Casting {
                    continue;
                }
                let old = connector.options.route;
                let route = match command {
                    Command::Purpose(purpose, prefer) => Route {
                        protocol: None,
                        purpose,
                        prefer,
                        ..old
                    },
                    Command::Protocol(protocol) => Route { protocol, ..old },
                    _ => continue,
                };
                let asked_before = std::mem::replace(&mut cast.status.wanted, route.protocol);
                cast.status.purpose = route.purpose();
                cast.status.failed = None;
                cast.status.failed_purpose = None;
                cast.status.suggested = None;
                connector.options.route = route;
                let mut protocols = route.candidates(&connector.tv);
                // What comes after the one we have is no improvement. That one itself is
                // needed only if it has to start anew, as it cannot change its delay.
                let at = protocols.iter().position(|p| *p == current);
                let delay = route.delay(current);
                let fits = at.is_some() && delay == old.delay(current)
                    || at == Some(0) && cast.link.as_mut().is_some_and(|l| l.set_delay(delay));
                if let Some(at) = at {
                    protocols.truncate(if fits { at } else { at + 1 });
                }
                if let Some(&first) = protocols.first() {
                    info!("switching to {}", first.name());
                    // A TV shows one thing at a time, so the old one has to end first.
                    cast.disconnect();
                    let is_purpose = matches!(command, Command::Purpose(..));
                    let undo = is_purpose && !fits;
                    before = Some(Before {
                        protocol: current,
                        route: if fits { route } else { old },
                        wanted: if undo { asked_before } else { route.protocol },
                        failed_purpose: undo.then_some(route.purpose),
                    });
                    cast.status.protocol = Some(first);
                    cast.status.step = Step::Opening;
                    cast.stage(Stage::Connecting);
                    attempt = Some(connector.start(protocols));
                } else {
                    (cast.report)(&cast.status);
                }
            }
            Ok(Command::Pin(pin)) => {
                if cast.status.stage == Stage::NeedsPin
                    && let Some((_, pins)) = &attempt
                {
                    let _ = pins.send(pin);
                    cast.stage(Stage::Connecting);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        cast.check_picture()?;

        let news = attempt.as_ref().map(|(news, _)| news.try_recv());
        match news {
            Some(Ok(News::Trying(protocol))) => {
                cast.status.protocol = Some(protocol);
                cast.status.step = Step::Opening;
                cast.update_sound();
                // The one before may have asked for a PIN.
                if cast.status.stage == Stage::NeedsPin {
                    cast.status.stage = Stage::Connecting;
                }
                (cast.report)(&cast.status);
            }
            Some(Ok(News::Step(step))) => {
                cast.status.step = step;
                (cast.report)(&cast.status);
            }
            Some(Ok(News::Found(tv, network))) => {
                connector.tv = *tv;
                connector.network = Some(network);
            }
            Some(Ok(News::NeedsPin)) => {
                patience = None;
                cast.stage(Stage::NeedsPin);
            }
            Some(Ok(News::Done(Ok(link)))) => {
                attempt = None;
                patience = None;
                before = None;
                returning = false;
                trouble = Trouble::default();
                cast.show(link)?;
                cast.stage(Stage::Casting);
            }
            Some(Ok(News::Done(Err(e)))) => {
                attempt = None;
                if let Some((_, next)) = &mut patience {
                    *next = Instant::now() + Duration::from_secs(1);
                } else if let Some(old) = before.take() {
                    info!("going back to {}", old.protocol.name());
                    cast.status.failed = cast.status.protocol.map(|p| (p, reason(&e)));
                    cast.status.failed_purpose = old.failed_purpose;
                    cast.status.wanted = old.wanted;
                    cast.status.purpose = old.route.purpose();
                    cast.status.protocol = Some(old.protocol);
                    connector.options.route = old.route;
                    cast.status.step = Step::Opening;
                    cast.stage(Stage::Connecting);
                    attempt = Some(connector.start(vec![old.protocol]));
                    returning = true;
                } else if returning {
                    // It worked a moment ago, so it may just take longer.
                    returning = false;
                    patience = Some(cast.wait_for_tv()?);
                } else {
                    return Err(e);
                }
            }
            Some(Err(TryRecvError::Disconnected)) => bail!("connecting failed"),
            Some(Err(TryRecvError::Empty)) | None => {}
        }

        let lost = match (&mut cast.link, &cast.picture) {
            (Some(link), Some(picture)) => {
                if measured.elapsed() >= Duration::from_secs(1) {
                    measured = Instant::now();
                    let Measured { quality, bad } = link.measure(&picture.pipeline);
                    cast.status.quality = Some(quality);
                    if trouble.add(bad) && !has_suggested {
                        let current = cast.status.protocol;
                        let failed = cast.status.failed.map(|(p, _)| p);
                        // Whatever was chosen by hand, there may be something better.
                        let any = Route {
                            protocol: None,
                            ..connector.options.route
                        };
                        let mut others = any.candidates(&connector.tv).into_iter();
                        let other = others.find(|p| Some(*p) != current && Some(*p) != failed);
                        if let Some(other) = other {
                            info!("this goes badly, {} may be better", other.name());
                            has_suggested = true;
                            cast.status.suggested = Some(other);
                        }
                    }
                    (cast.report)(&cast.status);
                }
                link.check(&picture.pipeline).err()
            }
            _ => None,
        };
        if let Some(e) = lost {
            if e.is::<EndedOnTv>() {
                return Err(e);
            }
            warn!("lost the TV: {e:#}");
            cast.disconnect();
            patience = Some(cast.wait_for_tv()?);
        }
        if let Some((end, next)) = patience {
            let now = Instant::now();
            ensure!(now < end, "the TV did not come back");
            if attempt.is_none() && now >= next {
                attempt = Some(connector.start(cast.status.protocol.into_iter().collect()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_purpose_decides_the_order() {
        use Protocol::{Airplay, Cast, Web};
        let service = |id: &str| tv::Service {
            id: id.into(),
            addr: "10.0.0.5:7000".parse().unwrap(),
            model: String::new(),
            software: String::new(),
        };
        let mut tv = Tv {
            id: "a".into(),
            name: "TV".into(),
            cast: Some(service("c")),
            airplay: Some(service("a")),
        };
        let work = Route::default();
        let film = Route {
            purpose: Purpose::Film,
            ..work
        };
        assert_eq!(work.candidates(&tv), [Web, Airplay, Cast]);
        assert_eq!(film.candidates(&tv), [Web, Airplay, Cast]);
        let prefer = Some(Cast);
        assert_eq!(
            Route { prefer, ..film }.candidates(&tv),
            [Cast, Web, Airplay]
        );
        let protocol = Some(Airplay);
        let by_hand = Route { protocol, ..film };
        assert_eq!(by_hand.candidates(&tv), [Airplay]);
        assert_eq!(by_hand.purpose(), None);
        assert_eq!(by_hand.delay(Airplay), work.delay(Airplay));
        tv.airplay = None;
        assert_eq!(film.candidates(&tv), [Web, Cast]);
        assert!(by_hand.candidates(&tv).is_empty());
    }

    #[test]
    fn nothing_waits_for_what_hangs() {
        assert!(in_time(Duration::from_secs(5), || {}));
        let hang = || std::thread::sleep(Duration::from_secs(5));
        assert!(!in_time(Duration::from_millis(20), hang));
    }

    #[test]
    fn trouble_has_to_last() {
        let mut trouble = Trouble::default();
        // A rough moment now and then, and a still screen.
        for _ in 0..50 {
            assert!(!trouble.add(Some(true)));
            assert!(!trouble.add(Some(false)));
            assert!(!trouble.add(None));
        }
        let lasted = (1..).find(|_| trouble.add(Some(true)));
        assert_eq!(lasted, Some(10));
    }
}
