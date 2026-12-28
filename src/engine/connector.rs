// SPDX-License-Identifier: GPL-3.0-only

use std::net::SocketAddr;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use tracing::{info, warn};

use super::Options;
use super::link::{AirplayLink, CastLink, Link, WebLink};
use super::reason::{Reason, nobody_there, reason};
use super::route::{Protocol, Route};
use super::status::Step;
use crate::cast::{self, Connection, Offer};
use crate::media::{self, Codec, EncoderChoice, VideoSettings};
use crate::network::Network;
use crate::page::Page;
use crate::rate::RateControl;
use crate::sync::lock;
use crate::tv::{self, Tv};
use crate::{airplay, size, web};

/// How long to search for a TV that is not known to be there.
const SEARCH: Duration = Duration::from_secs(4);

/// What a thread that connects tells the main one.
pub enum News {
    NeedsPin,
    Trying(Protocol),
    Step(Step),
    /// Where the TV is now, on which network.
    Found(Box<Tv>, Network),
    Done(Result<Box<dyn Link>>),
}

/// Everything it takes to connect. That takes a while, so it has its own thread.
#[derive(Clone)]
pub struct Connector {
    pub tv: Tv,
    /// Where the address of the TV is known to be right.
    pub network: Option<Network>,
    pub options: Options,
    /// The page keeps its address, so that it can come back after a break.
    pub server: Arc<Mutex<Option<Arc<web::Server>>>>,
}

/// Held while connecting. An attempt we gave up on has to end, and close what it opened on
/// the TV, before the next one starts.
static TURN: Mutex<()> = Mutex::new(());

impl Connector {
    /// The PIN goes to the sender that comes back.
    pub fn start(&self, protocols: Vec<Protocol>) -> (Receiver<News>, Sender<String>) {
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
        let found = tv::find(&self.tv, SEARCH).context("the TV is not on this network")?;
        if found != self.tv {
            // It answers only the address the TV had before.
            *lock(&self.server) = None;
        }
        self.tv = found;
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
        if !connection.abilities(receiver)?.page {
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
            connection.abilities(&self.options.receiver)?.live_screen,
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
        let transport = session.transport();
        let encoder = *encoders
            .iter()
            .find(|e| e.codec == agreed.codec)
            .context("the TV chose a codec that was not offered")?;
        let kbps = agreed
            .limits
            .max_bitrate
            .map_or(kbps, |b| kbps.min(b / 1000));
        let (width, height) = size::fit((width, height), agreed.limits.max_size);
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
