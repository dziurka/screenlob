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
    /// Best first: how it feels on a Samsung S90F.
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

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub source: Source,
    pub sound_on_tv: bool,
    /// The best one that works, if not given.
    pub protocol: Option<Protocol>,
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
            protocol: options.protocol,
            wanted: options.protocol,
            failed: None,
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
    /// What happened since the last time. Called every second.
    fn measure(&mut self, pipeline: &Pipeline) -> Quality;
    /// Returns what went wrong, if anything did. Called often.
    fn check(&mut self, pipeline: &Pipeline) -> Result<()>;
}

struct WebLink {
    server: Arc<web::Server>,
    app: Page,
    codec: Codec,
    settings: VideoSettings,
    last_shown: Instant,
}

impl Link for WebLink {
    fn sink(&self) -> Arc<dyn FrameSink> {
        self.server.feed(self.codec)
    }

    fn settings(&self) -> VideoSettings {
        self.settings.clone()
    }

    fn measure(&mut self, _: &Pipeline) -> Quality {
        let mut stats = self.server.take_stats();
        let sent = Quality {
            fps: stats.frames,
            delay_ms: None,
        };
        self.server.take_shown().map_or(sent, |(fps, shown)| {
            stats.encode_us.sort_unstable();
            let encode = stats.encode_us.get(stats.encode_us.len() / 2);
            Quality {
                fps,
                delay_ms: Some(shown + encode.unwrap_or(&0) / 1000),
            }
        })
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

    fn measure(&mut self, _: &Pipeline) -> Quality {
        Quality {
            fps: self.sender.take_stats().frames,
            delay_ms: None,
        }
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

    fn measure(&mut self, pipeline: &Pipeline) -> Quality {
        let skipped = pipeline.take_skipped() > 0;
        let Some(stats) = self.transport.take_stats(Kind::Video) else {
            return Quality::default();
        };
        let kbps = self.rate.update(skipped, stats.retransmitted, stats.frames);
        if let Some(kbps) = kbps {
            pipeline.set_bitrate(kbps);
        }
        Quality {
            fps: stats.frames,
            delay_ms: None,
        }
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
    Found(Tv, Network),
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
        let _ = news.send(News::Found(self.tv.clone(), network));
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
        ensure!(connection.abilities(receiver)?.1, cast::NoSuchApp);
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
        let sender = airplay::Sender::new(
            Duration::from_millis(40),
            self.options.size,
            Some(airplay::SOUND_DELAY),
        );
        let open = |again| -> Result<airplay::Session> {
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
            airplay::Session::open(&tv, &sender)
        };
        let session = match open(false) {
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
            settings: self.settings(encoder, 20_000),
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
            target_delay: Duration::from_millis(120),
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
                Some(picture) => picture.capture,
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
        let settings = self.picture.take().map(|p| p.settings);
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
    cast.picture = None;
    cast.stage(Stage::Stopped(why, detail));
    cast.relay.set(None);
    cast.link = None;
}

/// What to try, best first.
fn candidates(tv: &Tv, wanted: Option<Protocol>) -> Vec<Protocol> {
    let all = Protocol::ALL.into_iter();
    all.filter(|p| wanted.is_none_or(|w| w == *p) && p.works_with(tv))
        .collect()
}

fn cast_until_stopped(
    cast: &mut Cast,
    tv: Tv,
    network: Option<Network>,
    options: Options,
    commands: &Receiver<Command>,
) -> Result<()> {
    gstreamer::init()?;
    let protocols = candidates(&tv, options.protocol);
    let mut connector = Connector {
        tv,
        network,
        options,
        server: Arc::default(),
    };
    cast.stage(Stage::Connecting);
    let mut attempt = Some(connector.start(protocols));
    // The one to go back to if the one we are switching to does not work.
    let mut before: Option<Protocol> = None;
    // Set while going back to it.
    let mut returning = false;
    // Set while the TV is away: when to give up, and when to try next.
    let mut patience: Option<(Instant, Instant)> = None;
    let mut measured = Instant::now();
    loop {
        match commands.recv_timeout(Duration::from_millis(50)) {
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Ok(Command::Show(source)) => {
                cast.status.failed = None;
                cast.change_source(source)?;
            }
            Ok(Command::Sound(on_tv)) => {
                cast.status.failed = None;
                cast.change_sound(on_tv);
            }
            Ok(Command::Protocol(wanted)) if cast.status.stage == Stage::Casting => {
                cast.status.wanted = wanted;
                cast.status.failed = None;
                let current = cast.status.protocol;
                let mut protocols = candidates(&connector.tv, wanted);
                // What comes after the one we have is no improvement.
                if let Some(at) = protocols.iter().position(|p| Some(*p) == current) {
                    protocols.truncate(at);
                }
                if let Some(&first) = protocols.first() {
                    info!("switching to {}", first.name());
                    // A TV shows one thing at a time, so the old one has to end first.
                    cast.disconnect();
                    before = current;
                    cast.status.protocol = Some(first);
                    cast.status.step = Step::Opening;
                    cast.stage(Stage::Connecting);
                    attempt = Some(connector.start(protocols));
                } else {
                    (cast.report)(&cast.status);
                }
            }
            Ok(Command::Protocol(_)) => {}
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
                connector.tv = tv;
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
                cast.show(link)?;
                cast.stage(Stage::Casting);
            }
            Some(Ok(News::Done(Err(e)))) => {
                attempt = None;
                if let Some((_, next)) = &mut patience {
                    *next = Instant::now() + Duration::from_secs(1);
                } else if let Some(old) = before.take() {
                    info!("going back to {}", old.name());
                    cast.status.failed = cast.status.protocol.map(|p| (p, reason(&e)));
                    cast.status.protocol = Some(old);
                    cast.status.step = Step::Opening;
                    cast.stage(Stage::Connecting);
                    attempt = Some(connector.start(vec![old]));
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
                    cast.status.quality = Some(link.measure(&picture.pipeline));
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
