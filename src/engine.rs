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
use crate::page::Page;
use crate::rate::RateControl;
use crate::tv::Tv;
use crate::{airplay, fit, web};

/// How long to look for a TV that went away. Meanwhile the extra monitor stays.
const PATIENCE: Duration = Duration::from_secs(30);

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
    pub size: (u32, u32),
    pub bitrate_kbps: Option<u32>,
}

pub enum Command {
    Show(Source),
    Sound(bool),
    Pin(String),
    Stop,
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
    pub protocol: Option<Protocol>,
    /// Only while casting.
    pub quality: Option<Quality>,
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
    } else if error.is::<airplay::Refused>() {
        "refused"
    } else {
        "tv_unreachable"
    }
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
    Done(Result<Box<dyn Link>>),
}

/// Everything it takes to connect. That takes a while, so it has its own thread.
#[derive(Clone)]
struct Connector {
    tv: Tv,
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
        let this = self.clone();
        std::thread::spawn(move || {
            let _turn = lock(&TURN);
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
                        let stop = matches!(reason(&e), "wrong_pin");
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

    fn connect(
        &self,
        protocol: Protocol,
        news: &Sender<News>,
        pins: &Receiver<String>,
    ) -> Result<Box<dyn Link>> {
        let cast = || Ok::<_, anyhow::Error>(self.tv.cast.as_ref().context("no Cast")?.addr);
        Ok(match protocol {
            Protocol::Web => Box::new(self.web(cast()?)?),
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

    fn web(&self, addr: SocketAddr) -> Result<WebLink> {
        let encoders = web::encoders(None)?;
        let server = {
            let mut server = lock(&self.server);
            match &*server {
                Some(server) => server.clone(),
                None => {
                    let settings = |port| web::Settings {
                        port: cast::receiver().is_none().then_some(port),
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
        ensure!(connection.abilities()?.1, "the TV does not open our page");
        let mut app = Page::open(connection, server.clone())?;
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
            connection.abilities()?.0,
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
pub fn run(tv: Tv, options: Options, commands: &Receiver<Command>, report: &dyn Fn(&Status)) {
    let mut cast = Cast {
        status: Status {
            stage: Stage::Connecting,
            source: options.source.clone(),
            sound_on_tv: options.sound_on_tv,
            protocol: options.protocol,
            quality: None,
        },
        wants_sound: options.sound_on_tv,
        report,
        relay: Arc::default(),
        picture: None,
        link: None,
    };
    let (why, detail) = match cast_until_stopped(&mut cast, tv, options, commands) {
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

fn cast_until_stopped(
    cast: &mut Cast,
    tv: Tv,
    options: Options,
    commands: &Receiver<Command>,
) -> Result<()> {
    gstreamer::init()?;
    let protocols: Vec<_> = match options.protocol {
        Some(protocol) => vec![protocol],
        None => Protocol::ALL.to_vec(),
    };
    let protocols: Vec<_> = protocols
        .into_iter()
        .filter(|p| p.works_with(&tv))
        .collect();
    let connector = Connector {
        tv,
        options,
        server: Arc::default(),
    };
    cast.stage(Stage::Connecting);
    let mut attempt = Some(connector.start(protocols));
    // Set while the TV is away: when to give up, and when to try next.
    let mut patience: Option<(Instant, Instant)> = None;
    let mut measured = Instant::now();
    loop {
        match commands.recv_timeout(Duration::from_millis(50)) {
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Ok(Command::Show(source)) => cast.change_source(source)?,
            Ok(Command::Sound(on_tv)) => cast.change_sound(on_tv),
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
                cast.update_sound();
                (cast.report)(&cast.status);
            }
            Some(Ok(News::NeedsPin)) => {
                patience = None;
                cast.stage(Stage::NeedsPin);
            }
            Some(Ok(News::Done(Ok(link)))) => {
                attempt = None;
                patience = None;
                cast.show(link)?;
                cast.stage(Stage::Casting);
            }
            Some(Ok(News::Done(Err(e)))) => {
                attempt = None;
                match &mut patience {
                    Some((_, next)) => *next = Instant::now() + Duration::from_secs(1),
                    None => return Err(e),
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
            cast.relay.set(None);
            cast.link = None;
            let now = Instant::now();
            patience = Some((now + PATIENCE, now));
            let until = SystemTime::now() + PATIENCE;
            let until = until.duration_since(SystemTime::UNIX_EPOCH)?.as_secs();
            cast.stage(Stage::Reconnecting(until as i64));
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
