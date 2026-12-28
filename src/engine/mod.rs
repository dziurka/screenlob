// SPDX-License-Identifier: GPL-3.0-only

//! Shows something on a TV from start to stop, whatever the protocol, and connects again
//! when the TV goes away. This is what the service runs.

mod connector;
mod link;
mod picture;
mod reason;
mod route;
mod status;

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail, ensure};
use tracing::{info, warn};

use crate::capture::{Capture, Ended, Source};
use crate::cast::{self, EndedOnTv};
use crate::media::{Pipeline, Sound, VideoSettings};
use crate::network::Network;
use crate::tv::Tv;
use connector::{Connector, News};
use link::{Link, Measured};
use picture::{Picture, Relay};
use reason::{Reason, reason};

pub use route::{Protocol, Purpose, Route};
pub use status::{Quality, Stage, Status, Step};

/// How long to look for a TV that went away. Meanwhile the extra monitor stays.
const PATIENCE: Duration = Duration::from_secs(30);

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

/// How badly it has been going, counted in seconds.
#[derive(Default)]
struct Trouble {
    bad: u32,
    /// How long all has been well, or still.
    calm: u32,
}

impl Trouble {
    fn add(&mut self, bad: Option<bool>) {
        match bad {
            Some(true) => self.bad += 1,
            Some(false) => self.bad = self.bad.saturating_sub(1),
            None => {}
        }
        self.calm = if bad == Some(true) { 0 } else { self.calm + 1 };
        if self.is_over() {
            self.bad = 0;
        }
    }

    /// So much that the user must have noticed.
    fn lasts(&self) -> bool {
        self.bad >= 10
    }

    fn is_over(&self) -> bool {
        self.calm >= 30
    }
}

/// What to go back to if a switch does not work.
struct Before {
    protocol: Protocol,
    route: Route,
    /// What was asked for before, if it is to be shown again.
    wanted: Option<Protocol>,
    failed_purpose: Option<Purpose>,
}

/// While the TV is away.
struct Patience {
    ends: Instant,
    next_try: Instant,
}

struct Cast<'a> {
    status: Status,
    wants_sound: bool,
    report: &'a dyn Fn(&Status),
    relay: Arc<Relay>,
    picture: Option<Picture>,
    /// One for the whole cast.
    sound: Option<Sound>,
    link: Option<Box<dyn Link>>,
    connector: Connector,
    /// Set while connecting: what comes from there, and where a PIN goes.
    attempt: Option<(Receiver<News>, Sender<String>)>,
    before: Option<Before>,
    /// Set while going back to it.
    returning: bool,
    patience: Option<Patience>,
    measured: Instant,
    trouble: Trouble,
    has_suggested: bool,
}

impl Cast<'_> {
    fn run(&mut self, commands: &Receiver<Command>) -> Result<()> {
        gstreamer::init()?;
        let options = &self.connector.options;
        let protocols = options.route.candidates(&self.connector.tv);
        self.stage(Stage::Connecting);
        self.connect(protocols);
        loop {
            match commands.recv_timeout(Duration::from_millis(50)) {
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Ok(command) => self.obey(command)?,
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.check_picture()?;
            match self.attempt.as_ref().map(|(news, _)| news.try_recv()) {
                Some(Ok(news)) => self.hear(news)?,
                Some(Err(TryRecvError::Disconnected)) => bail!("connecting failed"),
                Some(Err(TryRecvError::Empty)) | None => {}
            }
            self.measure();
            self.check_link()?;
            self.try_again()?;
        }
    }

    fn obey(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Show(source) => {
                self.forget_failure();
                self.change_source(source)?;
            }
            Command::Sound(on_tv) => {
                self.forget_failure();
                self.change_sound(on_tv);
            }
            Command::Protocol(protocol) => {
                let old = self.connector.options.route;
                self.switch(Route { protocol, ..old }, None);
            }
            Command::Purpose(purpose, prefer) => {
                let route = Route {
                    protocol: None,
                    purpose,
                    prefer,
                    ..self.connector.options.route
                };
                self.switch(route, Some(purpose));
            }
            Command::Pin(pin) => {
                if self.status.stage == Stage::NeedsPin
                    && let Some((_, pins)) = &self.attempt
                {
                    let _ = pins.send(pin);
                    self.stage(Stage::Connecting);
                }
            }
            Command::Stop => {}
        }
        Ok(())
    }

    fn forget_failure(&mut self) {
        self.status.failed = None;
        self.status.failed_purpose = None;
    }

    /// `purpose` is set if that is what was asked for, and not a protocol.
    fn switch(&mut self, route: Route, purpose: Option<Purpose>) {
        let Some(current) = self.status.protocol else {
            return;
        };
        if self.status.stage != Stage::Casting {
            return;
        }
        let old = std::mem::replace(&mut self.connector.options.route, route);
        let asked_before = std::mem::replace(&mut self.status.wanted, route.protocol);
        self.status.purpose = route.purpose();
        self.status.suggested = None;
        self.forget_failure();
        let mut protocols = route.candidates(&self.connector.tv);
        // What comes after the one we have is no improvement. That one itself is needed only
        // if it has to start anew, as it cannot change its delay.
        let at = protocols.iter().position(|p| *p == current);
        let delay = route.delay(current);
        let fits = at.is_some() && delay == old.delay(current)
            || at == Some(0) && self.link.as_mut().is_some_and(|l| l.set_delay(delay));
        if let Some(at) = at {
            protocols.truncate(if fits { at } else { at + 1 });
        }
        let Some(&first) = protocols.first() else {
            self.report();
            return;
        };
        info!("switching to {}", first.name());
        // A TV shows one thing at a time, so the old one has to end first.
        self.disconnect();
        let undo = purpose.filter(|_| !fits);
        self.before = Some(Before {
            protocol: current,
            route: if fits { route } else { old },
            wanted: match undo {
                Some(_) => asked_before,
                None => route.protocol,
            },
            failed_purpose: undo,
        });
        self.open(first);
        self.connect(protocols);
    }

    fn hear(&mut self, news: News) -> Result<()> {
        match news {
            News::Trying(protocol) => {
                self.status.protocol = Some(protocol);
                self.status.step = Step::Opening;
                self.update_sound();
                // The one before may have asked for a PIN.
                if self.status.stage == Stage::NeedsPin {
                    self.status.stage = Stage::Connecting;
                }
                self.report();
            }
            News::Step(step) => {
                self.status.step = step;
                self.report();
            }
            News::Found(tv, network) => {
                self.connector.tv = *tv;
                self.connector.network = Some(network);
            }
            News::NeedsPin => {
                self.patience = None;
                self.stage(Stage::NeedsPin);
            }
            News::Done(Ok(link)) => {
                self.attempt = None;
                self.patience = None;
                self.before = None;
                self.returning = false;
                self.trouble = Trouble::default();
                self.show(link)?;
                self.stage(Stage::Casting);
            }
            News::Done(Err(e)) => {
                self.attempt = None;
                self.not_connected(e)?;
            }
        }
        Ok(())
    }

    /// Fails if there is nothing left to try.
    fn not_connected(&mut self, error: anyhow::Error) -> Result<()> {
        if let Some(patience) = &mut self.patience {
            patience.next_try = Instant::now() + Duration::from_secs(1);
        } else if let Some(old) = self.before.take() {
            info!("going back to {}", old.protocol.name());
            self.status.failed = self.status.protocol.map(|p| (p, reason(&error)));
            self.status.failed_purpose = old.failed_purpose;
            self.status.wanted = old.wanted;
            self.status.purpose = old.route.purpose();
            self.connector.options.route = old.route;
            self.open(old.protocol);
            self.connect(vec![old.protocol]);
            self.returning = true;
        } else if self.returning {
            // It worked a moment ago, so it may just take longer.
            self.returning = false;
            self.wait_for_tv()?;
        } else {
            return Err(error);
        }
        Ok(())
    }

    fn measure(&mut self) {
        let (Some(link), Some(picture)) = (&mut self.link, &self.picture) else {
            return;
        };
        if self.measured.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.measured = Instant::now();
        let Measured { quality, bad, why } = link.measure(&picture.pipeline);
        self.status.quality = Some(quality);
        self.trouble.add(bad);
        if self.trouble.lasts() && !self.has_suggested {
            self.suggest(&why);
        }
        if self.trouble.is_over() && self.status.suggested.take().is_some() {
            info!("this goes well again");
            self.has_suggested = false;
        }
        self.report();
    }

    fn suggest(&mut self, why: &str) {
        let current = self.status.protocol;
        let failed = self.status.failed.map(|(p, _)| p);
        // Whatever was chosen by hand, there may be something better.
        let any = Route {
            protocol: None,
            ..self.connector.options.route
        };
        let mut others = any.candidates(&self.connector.tv).into_iter();
        if let Some(other) = others.find(|p| Some(*p) != current && Some(*p) != failed) {
            info!("this goes badly ({why}), {} may be better", other.name());
            self.has_suggested = true;
            self.status.suggested = Some(other);
        }
    }

    fn check_link(&mut self) -> Result<()> {
        let Some(Err(e)) = self.link.as_mut().map(|l| l.check()) else {
            return Ok(());
        };
        if e.is::<EndedOnTv>() {
            return Err(e);
        }
        warn!("lost the TV: {e:#}");
        self.disconnect();
        self.wait_for_tv()
    }

    fn try_again(&mut self) -> Result<()> {
        let Some(patience) = &self.patience else {
            return Ok(());
        };
        let now = Instant::now();
        ensure!(now < patience.ends, "the TV did not come back");
        if self.attempt.is_none() && now >= patience.next_try {
            self.connect(self.status.protocol.into_iter().collect());
        }
        Ok(())
    }

    fn report(&self) {
        (self.report)(&self.status);
    }

    fn stage(&mut self, stage: Stage) {
        self.status.quality = None;
        self.status.stage = stage;
        self.report();
    }

    /// Tells that this protocol is about to be tried.
    fn open(&mut self, protocol: Protocol) {
        self.status.protocol = Some(protocol);
        self.status.step = Step::Opening;
        self.stage(Stage::Connecting);
    }

    fn connect(&mut self, protocols: Vec<Protocol>) {
        self.attempt = Some(self.connector.start(protocols));
    }

    fn disconnect(&mut self) {
        self.relay.set(None);
        self.link = None;
    }

    fn wait_for_tv(&mut self) -> Result<()> {
        let until = SystemTime::now() + PATIENCE;
        let until = until.duration_since(SystemTime::UNIX_EPOCH)?.as_secs();
        self.stage(Stage::Reconnecting(until as i64));
        let now = Instant::now();
        self.patience = Some(Patience {
            ends: now + PATIENCE,
            next_try: now,
        });
        Ok(())
    }

    /// Shows the source through this connection. What is there already stays.
    fn show(&mut self, link: Box<dyn Link>) -> Result<()> {
        let settings = link.settings();
        // The old picture ends first, or this TV would get the last bit of it, which may be in
        // a format that it cannot play.
        let capture = match self.picture.take_if(|p| p.settings != settings) {
            Some(old) => Some(old.into_capture()),
            None if self.picture.is_none() => Some(self.capture()?),
            None => None,
        };
        self.relay.set(Some(link.sink()));
        self.link = Some(link);
        match capture {
            Some(capture) => self.start(capture, settings)?,
            None => self.update_sound(),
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
        let pipeline = Pipeline::start(capture.clone(), &settings, self.relay.clone())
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
            picture.end(None);
            settings
        });
        if let Some(settings) = settings {
            let capture = self.capture()?;
            self.start(capture, settings)?;
        }
        self.report();
        Ok(())
    }

    fn change_sound(&mut self, on_tv: bool) {
        self.wants_sound = on_tv;
        self.update_sound();
        self.report();
    }

    /// Sound stays on the computer if the TV would not play it.
    fn update_sound(&mut self) {
        let on_tv = self.wants_sound && self.link.as_ref().is_none_or(|l| l.has_sound());
        self.status.sound_on_tv = on_tv;
        // There is nothing to hear before the first picture.
        if self.picture.is_some() {
            let relay = self.relay.clone();
            self.sound = match self.sound.take() {
                Some(sound) if on_tv => sound.go_on(relay),
                Some(sound) => {
                    sound.hand_back();
                    None
                }
                None if on_tv => Sound::start(relay),
                None => None,
            };
            self.status.sound_on_tv = self.sound.is_some();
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
        sound: None,
        link: None,
        connector: Connector {
            tv,
            network,
            options,
            server: Arc::default(),
        },
        attempt: None,
        before: None,
        returning: false,
        patience: None,
        measured: Instant::now(),
        trouble: Trouble::default(),
        has_suggested: false,
    };
    let (why, detail) = match cast.run(commands) {
        Ok(()) => ("user", String::new()),
        Err(e) => (reason(&e), format!("{e:#}")),
    };
    info!("stopped: {why} {detail}");
    // Whoever is still connecting learns that nobody waits any more.
    cast.attempt = None;
    // The user should not have to wait for the TV to say goodbye.
    let sound = cast.sound.take();
    match cast.picture.take() {
        Some(picture) => picture.end(sound),
        None => drop(sound),
    }
    cast.stage(Stage::Stopped(why, detail));
    cast.disconnect();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trouble_has_to_last() {
        let mut trouble = Trouble::default();
        // A rough moment now and then, and a still screen.
        for _ in 0..50 {
            for bad in [Some(true), Some(false), None] {
                trouble.add(bad);
                assert!(!trouble.lasts());
            }
        }
        let lasted = (1..).find(|_| {
            trouble.add(Some(true));
            trouble.lasts()
        });
        assert_eq!(lasted, Some(10));
        assert!(!trouble.is_over());
    }

    #[test]
    fn trouble_passes() {
        let mut trouble = Trouble::default();
        (0..20).for_each(|_| trouble.add(Some(true)));
        (0..29).for_each(|_| trouble.add(None));
        assert!(trouble.lasts() && !trouble.is_over());
        trouble.add(None);
        assert!(!trouble.lasts() && trouble.is_over());
    }
}
