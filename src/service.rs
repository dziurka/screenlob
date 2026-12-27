// SPDX-License-Identifier: GPL-3.0-only

//! The service that a desktop extension controls over the session bus. It finds the TVs,
//! and casts to one at a time. It is started when needed, and ends when nobody needs it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use tracing::{info, warn};
use zbus::blocking::{Connection, MessageIterator, connection, fdo::DBusProxy};
use zbus::fdo;
use zbus::message::Header;
use zbus::zvariant::{OwnedValue, Value};

use crate::capture::{Place, Source};
use crate::engine::{
    self, Command, Options, Protocol, Purpose, Quality, Route, Stage, Status, Step,
};
use crate::network::Network;
use crate::tv::{Tv, Tvs};
use crate::{airplay, cast};

/// The name on the bus, and of the interface. The attribute further down needs it once more,
/// and a test checks that they are the same. The file in `data/` has it too.
const BUS: &str = "io.github.dziurka.Screenlob.Engine1";
const PATH: &str = "/io/github/dziurka/Screenlob/Engine1";
/// Goes up when programs written for the old one would break.
const VERSION: u32 = 1;
/// How long to stay when there is nothing to do.
const IDLE: Duration = Duration::from_secs(60);
/// How long stopping may take when the bus is gone.
const PATIENCE: Duration = Duration::from_secs(5);

type Dict = HashMap<String, OwnedValue>;

fn value<'a>(value: impl Into<Value<'a>>) -> OwnedValue {
    // Only file descriptors can fail, and there are none.
    value.into().try_to_owned().expect("no descriptors")
}

fn dict<const N: usize>(entries: [(&str, OwnedValue); N]) -> Dict {
    entries.map(|(k, v)| (k.to_owned(), v)).into()
}

/// What we tell about the TVs that are there.
fn describe(tvs: &[Tv]) -> Vec<Dict> {
    tvs.iter()
        .map(|tv| {
            let protocols: HashMap<&str, HashMap<&str, bool>> = Protocol::ALL
                .into_iter()
                .filter(|p| p.works_with(tv))
                .map(|protocol| {
                    let unknown = match (protocol, &tv.airplay) {
                        (Protocol::Airplay, Some(s)) => !airplay::is_paired(&s.id, s.addr),
                        _ => false,
                    };
                    let about = HashMap::from([("sound", true), ("needs_pairing", unknown)]);
                    (protocol.name(), about)
                })
                .collect();
            let protocols: HashMap<&str, HashMap<&str, Value>> = protocols
                .into_iter()
                .map(|(k, v)| (k, v.into_iter().map(|(k, v)| (k, v.into())).collect()))
                .collect();
            let mut all = dict([
                ("id", value(tv.id.as_str())),
                ("name", value(tv.name.as_str())),
                ("protocols", value(protocols)),
            ]);
            for (key, about) in [("model", tv.model()), ("software", tv.software())] {
                if let Some(about) = about {
                    all.insert(key.into(), value(about));
                }
            }
            all
        })
        .collect()
}

fn mode(source: &Source) -> &'static str {
    match source {
        Source::Monitor(_) | Source::Portal => "mirror",
        Source::Window(_) => "window",
        Source::Virtual(..) | Source::Test => "desktop",
    }
}

fn describe_status(device: &str, status: &Status) -> Dict {
    let name = match status.stage {
        Stage::Connecting => "connecting",
        Stage::NeedsPin => "needs_pin",
        Stage::Casting => "casting",
        Stage::Reconnecting(_) => "reconnecting",
        Stage::Stopped(..) => "stopped",
    };
    let sound = if status.sound_on_tv { "tv" } else { "computer" };
    let mut all = dict([
        ("state", value(name)),
        ("device", value(device)),
        ("mode", value(mode(&status.source))),
        ("sound", value(sound)),
    ]);
    if let Some(protocol) = status.protocol {
        all.insert("protocol".into(), value(protocol.name()));
    }
    let wanted = status.wanted.map_or("", Protocol::name);
    all.insert("protocol_wanted".into(), value(wanted));
    let purpose = status.purpose.map_or("", Purpose::name);
    all.insert("purpose".into(), value(purpose));
    if let Some(failed) = status.failed_purpose {
        all.insert("purpose_failed".into(), value(failed.name()));
    }
    if let Some(other) = status.suggested {
        all.insert("suggested".into(), value(other.name()));
    }
    if let Some(failed) = status.failed {
        all.insert("protocol_failed".into(), value(failed.0.name()));
        all.insert("protocol_failed_reason".into(), value(failed.1));
    }
    match &status.stage {
        Stage::Connecting => {
            let step = match status.step {
                Step::Finding => "finding",
                Step::Opening => "opening",
                Step::Waiting => "waiting_for_picture",
            };
            all.insert("step".into(), value(step));
        }
        Stage::Reconnecting(until) => {
            all.insert("deadline".into(), value(*until));
        }
        Stage::Stopped(reason, detail) => {
            all.insert("reason".into(), value(*reason));
            all.insert("detail".into(), value(detail.as_str()));
        }
        _ => {}
    }
    all
}

fn describe_quality(quality: Option<Quality>) -> Dict {
    let Some(quality) = quality else {
        return Dict::new();
    };
    let mut all = dict([("fps", value(quality.fps))]);
    if let Some(delay) = quality.delay_ms {
        all.insert("delay".into(), value(delay));
    }
    all
}

fn text<'a>(options: &'a Dict, key: &str) -> Result<Option<&'a str>> {
    options
        .get(key)
        .map(|v| v.downcast_ref::<&str>())
        .transpose()
        .with_context(|| format!("{key} is not text"))
}

/// Any kind of number will do: programs in JavaScript have only one.
fn number(options: &Dict, key: &str) -> Result<Option<u64>> {
    let Some(value) = options.get(key) else {
        return Ok(None);
    };
    let number = match &**value {
        Value::U32(n) => Some(u64::from(*n)),
        Value::U64(n) => Some(*n),
        Value::I32(n) => u64::try_from(*n).ok(),
        Value::I64(n) => u64::try_from(*n).ok(),
        Value::F64(n) if *n >= 0.0 && n.fract() == 0.0 => Some(*n as u64),
        _ => None,
    };
    Ok(Some(
        number.with_context(|| format!("{key} is not a number"))?,
    ))
}

fn source(options: &Dict) -> Result<Source> {
    Ok(match text(options, "mode")?.unwrap_or("desktop") {
        "desktop" => {
            let place = match text(options, "position")? {
                Some(place) => place.parse()?,
                None => Place::default(),
            };
            Source::Virtual(place, scale(options)?)
        }
        // GNOME takes no name for the main monitor.
        "mirror" => Source::Monitor(text(options, "connector")?.unwrap_or_default().to_owned()),
        "window" => Source::Window(number(options, "window")?.context("which window?")?),
        other => bail!("no such mode: {other}"),
    })
}

fn sound_on_tv(name: &str) -> Result<bool> {
    match name {
        "tv" => Ok(true),
        "computer" => Ok(false),
        _ => bail!("sound is either tv or computer"),
    }
}

fn scale(options: &Dict) -> Result<Option<f64>> {
    let Some(value) = options.get("scale") else {
        return Ok(None);
    };
    let scale = f64::try_from(value).context("scale has to be a number")?;
    ensure!(
        (0.5..=4.0).contains(&scale),
        "scale has to be from 0.5 to 4"
    );
    Ok(Some(scale))
}

/// An empty name is for the best one that works.
fn protocol(name: &str) -> Result<Option<Protocol>> {
    if name.is_empty() {
        return Ok(None);
    }
    let found = Protocol::ALL.into_iter().find(|p| p.name() == name);
    Ok(Some(
        found.with_context(|| format!("no such protocol: {name}"))?,
    ))
}

fn purpose(name: &str) -> Result<Purpose> {
    let found = Purpose::ALL.into_iter().find(|p| p.name() == name);
    found.with_context(|| format!("no such purpose: {name}"))
}

fn route(options: &Dict) -> Result<Route> {
    Ok(Route {
        protocol: protocol(text(options, "protocol")?.unwrap_or_default())?,
        purpose: text(options, "purpose")?.map_or(Ok(Purpose::default()), purpose)?,
        prefer: protocol(text(options, "prefer")?.unwrap_or_default())?,
        // Only for trying what suits a TV.
        film_delay: number(options, "film_delay")?.map(|ms| Duration::from_millis(ms.min(2000))),
    })
}

fn parse(options: &Dict) -> Result<Options> {
    let receiver = text(options, "receiver")?.unwrap_or_default().parse()?;
    Ok(Options {
        source: source(options)?,
        sound_on_tv: sound_on_tv(text(options, "sound")?.unwrap_or("tv"))?,
        route: route(options)?,
        receiver,
        size: match text(options, "resolution")? {
            Some(size) => crate::parse_size(size).map_err(anyhow::Error::msg)?,
            None => (1920, 1080),
        },
        bitrate_kbps: number(options, "bitrate")?
            .map(|b| u32::try_from(b).map(|b| b.clamp(500, 100_000)))
            .transpose()?,
    })
}

struct Casting {
    tv: Tv,
    commands: Sender<Command>,
    thread: JoinHandle<()>,
}

struct Inner {
    tvs: Tvs,
    /// Where the TVs were seen.
    network: Network,
    /// When the current search began.
    searching: Option<Instant>,
    state: Dict,
    quality: Dict,
    /// Who searches.
    searchers: Vec<String>,
    casting: Option<Casting>,
    /// Tells reports of an earlier cast from those of the current one.
    turn: u64,
    last_used: Instant,
}

impl Inner {
    /// The TVs that programs see.
    fn present(&self) -> Vec<Tv> {
        self.tvs.present(Instant::now(), self.searching)
    }

    /// Forgets who is there if the computer is on another network now. Returns whether it is.
    fn check_network(&mut self, now: Network) -> bool {
        let moved = now != self.network;
        if moved {
            info!("the network has changed");
            self.network = now;
            self.tvs.lose_all();
        }
        moved
    }
}

struct Shared {
    inner: Mutex<Inner>,
    /// Wakes the main thread, which tells the bus what changed.
    changed: Sender<()>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self) {
        let _ = self.changed.send(());
    }

    /// Stops casting, and waits until all is as before.
    fn finish(&self) {
        let casting = self.lock().casting.take();
        if let Some(casting) = casting {
            let _ = casting.commands.send(Command::Stop);
            let _ = casting.thread.join();
        }
    }

    /// Only while the TV shows the picture. Otherwise there is nothing to go back to.
    fn switch(&self, protocol: Option<Protocol>, command: Command) -> fdo::Result<()> {
        let inner = self.lock();
        let is_casting = inner
            .state
            .get("state")
            .is_some_and(|s| s.downcast_ref::<&str>().is_ok_and(|s| s == "casting"));
        let casting = inner.casting.as_ref().filter(|_| is_casting);
        let casting = casting.ok_or_else(|| fdo::Error::Failed("not casting".into()))?;
        if let Some(protocol) = protocol.filter(|p| !p.works_with(&casting.tv)) {
            let name = protocol.name();
            return Err(invalid(anyhow::anyhow!("this TV has no {name}")));
        }
        let sent = casting.commands.send(command);
        sent.map_err(|_| fdo::Error::Failed("not casting".into()))
    }

    fn command(&self, command: Command) -> fdo::Result<()> {
        let sent = self
            .lock()
            .casting
            .as_ref()
            .is_some_and(|c| c.commands.send(command).is_ok());
        match sent {
            true => Ok(()),
            false => Err(fdo::Error::Failed("not casting".into())),
        }
    }
}

struct Service(Arc<Shared>);

fn invalid(error: anyhow::Error) -> fdo::Error {
    fdo::Error::InvalidArgs(format!("{error:#}"))
}

#[zbus::interface(name = "io.github.dziurka.Screenlob.Engine1")]
impl Service {
    #[zbus(property)]
    fn version(&self) -> u32 {
        VERSION
    }

    #[zbus(property)]
    fn devices(&self) -> Vec<Dict> {
        let devices = self.0.lock().present();
        describe(&devices)
    }

    #[zbus(property)]
    fn state(&self) -> Dict {
        self.0.lock().state.clone()
    }

    /// How well casting goes. Changes every second, unlike the state. Empty when not casting.
    #[zbus(property)]
    fn quality(&self) -> Dict {
        self.0.lock().quality.clone()
    }

    fn start_discovery(&self, #[zbus(header)] header: Header<'_>) {
        let Some(who) = header.sender().map(ToString::to_string) else {
            return;
        };
        let mut inner = self.0.lock();
        let running = !inner.searchers.is_empty();
        if !inner.searchers.contains(&who) {
            inner.searchers.push(who);
        }
        // One that is about to end sees that somebody came back.
        if !running && inner.searching.is_none() {
            inner.searching = Some(Instant::now());
            let shared = self.0.clone();
            std::thread::spawn(move || search(&shared));
        }
    }

    fn stop_discovery(&self, #[zbus(header)] header: Header<'_>) {
        if let Some(who) = header.sender() {
            self.0.lock().searchers.retain(|s| s != who.as_str());
        }
    }

    fn start(&self, device: &str, options: Dict) -> fdo::Result<()> {
        let options = parse(&options).map_err(invalid)?;
        let network = Network::current();
        let mut inner = self.0.lock();
        inner.check_network(network);
        let tv = inner
            .tvs
            .get(device)
            .cloned()
            .ok_or_else(|| fdo::Error::InvalidArgs("no such device".into()))?;
        inner.turn += 1;
        let turn = inner.turn;
        let before = inner.casting.take();
        if let Some(before) = &before {
            let _ = before.commands.send(Command::Stop);
        }
        inner.state = describe_status(device, &Status::new(&options));
        // Otherwise the engine looks for it first.
        let there = inner.present().contains(&tv);
        let network = there.then(|| inner.network.clone());
        inner.quality.clear();
        let (commands, listen) = channel();
        let shared = self.0.clone();
        let device = device.to_owned();
        let casting_to = tv.clone();
        let thread = std::thread::spawn(move || {
            // One at a time: there is one virtual monitor and one sound output.
            if let Some(before) = before {
                let _ = before.thread.join();
            }
            engine::run(tv, network, options, &listen, &|status| {
                let mut inner = shared.lock();
                if inner.turn != turn {
                    return;
                }
                inner.state = describe_status(&device, status);
                inner.quality = describe_quality(status.quality);
                inner.last_used = Instant::now();
                drop(inner);
                shared.change();
            });
        });
        inner.casting = Some(Casting {
            tv: casting_to,
            commands,
            thread,
        });
        drop(inner);
        self.0.change();
        Ok(())
    }

    fn set_mode(&self, options: Dict) -> fdo::Result<()> {
        self.0
            .command(Command::Show(source(&options).map_err(invalid)?))
    }

    fn set_sound(&self, sound: &str) -> fdo::Result<()> {
        self.0
            .command(Command::Sound(sound_on_tv(sound).map_err(invalid)?))
    }

    /// Changes only the way to the TV. If the new one does not work, the old one comes back.
    fn set_protocol(&self, protocol: &str) -> fdo::Result<()> {
        let wanted = self::protocol(protocol).map_err(invalid)?;
        self.0.switch(wanted, Command::Protocol(wanted))
    }

    /// The same for what the TV is used for: `work` or `film`. The protocol is automatic
    /// then, and `prefer` is the one to try first, if not empty.
    fn set_purpose(&self, purpose: &str, prefer: &str) -> fdo::Result<()> {
        let purpose = self::purpose(purpose).map_err(invalid)?;
        let prefer = protocol(prefer).map_err(invalid)?;
        self.0.switch(None, Command::Purpose(purpose, prefer))
    }

    /// An empty PIN gives up on the protocol that asked for it.
    fn submit_pin(&self, pin: &str) -> fdo::Result<()> {
        self.0.command(Command::Pin(pin.trim().to_owned()))
    }

    /// Fine to call at any time.
    fn stop(&self) {
        let _ = self.0.command(Command::Stop);
    }
}

/// Runs until nobody searches any more.
fn search(shared: &Shared) {
    // The first rounds are short, since somebody is looking at an empty list.
    let mut rounds = [1, 2].into_iter();
    loop {
        let wait = Duration::from_secs(rounds.next().unwrap_or(3));
        let searched = Network::current();
        let airplay = std::thread::spawn(move || airplay::discover(wait));
        let cast = cast::discover(wait);
        let airplay = airplay
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("search failed")));
        let failed = cast.is_err() || airplay.is_err();
        for e in [cast.as_ref().err(), airplay.as_ref().err()]
            .into_iter()
            .flatten()
        {
            warn!("cannot search: {e:#}");
        }
        let network = Network::current();
        let mut inner = shared.lock();
        inner.check_network(network);
        let now = Instant::now();
        let mut news = false;
        // The answers may be from the network before.
        if inner.network == searched {
            for device in cast.unwrap_or_default() {
                news |= inner.tvs.saw_cast(device, now);
            }
            for device in airplay.unwrap_or_default() {
                news |= inner.tvs.saw_airplay(device, now);
            }
        }
        if news {
            inner.tvs.save();
        }
        inner.last_used = now;
        let done = inner.searchers.is_empty();
        if done {
            inner.searching = None;
        }
        drop(inner);
        shared.change();
        if done {
            return;
        }
        if failed {
            std::thread::sleep(wait);
        }
    }
}

/// Tells programs what changed since the last time.
fn announce(connection: &Connection, name: &str, new: OwnedValue) {
    let changed = HashMap::from([(name, new)]);
    let sent = connection.emit_signal(
        None::<&str>,
        PATH,
        "org.freedesktop.DBus.Properties",
        "PropertiesChanged",
        &(BUS, changed, Vec::<&str>::new()),
    );
    if let Err(e) = sent {
        warn!("cannot tell what changed: {e}");
    }
}

/// Ends the program when the bus is gone, which means that the user has logged out. Whoever
/// is in the middle of a call then may never get an answer, so this waits for nobody long.
fn end_with_the_bus(connection: &Connection, shared: &Arc<Shared>, lost: Arc<AtomicBool>) {
    let messages = MessageIterator::from(connection);
    let shared = shared.clone();
    std::thread::spawn(move || {
        // Ends at the first error: there is no way back after one.
        for _ in messages.take_while(|m| m.is_ok()) {}
        info!("the session bus is gone");
        lost.store(true, Ordering::Relaxed);
        shared.change();
        let (done, wait) = channel();
        std::thread::spawn(move || {
            shared.finish();
            let _ = done.send(());
        });
        if wait.recv_timeout(PATIENCE).is_err() {
            warn!("casting did not stop in time");
        }
        std::process::exit(0);
    });
}

pub fn run() -> Result<()> {
    let (changed, changes): (_, Receiver<()>) = channel();
    let mut state = dict([("state", value("idle"))]);
    let shared = Arc::new(Shared {
        inner: Mutex::new(Inner {
            tvs: Tvs::load(),
            network: Network::current(),
            searching: None,
            state: state.clone(),
            quality: Dict::new(),
            searchers: Vec::new(),
            casting: None,
            turn: 0,
            last_used: Instant::now(),
        }),
        changed,
    });
    // PipeWire may need a moment after logging in, and nobody should wait for that.
    std::thread::spawn(crate::sound::recover);
    let stop = crate::stop_flag()?;
    let connection = connection::Builder::session()
        .context("no session bus")?
        .serve_at(PATH, Service(shared.clone()))?
        .name(BUS)?
        .build()
        .context("cannot get our name on the bus; is another one running?")?;
    let bus = DBusProxy::new(&connection)?;
    info!("ready");

    let lost = Arc::new(AtomicBool::new(false));
    end_with_the_bus(&connection, &shared, lost.clone());

    let mut devices = describe(&[]);
    let mut quality = Dict::new();
    while let Ok(()) | Err(RecvTimeoutError::Timeout) =
        changes.recv_timeout(Duration::from_millis(500))
    {
        if lost.load(Ordering::Relaxed) {
            break;
        }
        let network = Network::current();
        let (new_state, new_quality, tvs, searchers, busy, last_used) = {
            let mut inner = shared.lock();
            inner.check_network(network);
            (
                inner.state.clone(),
                inner.quality.clone(),
                inner.present(),
                inner.searchers.clone(),
                inner
                    .casting
                    .as_ref()
                    .is_some_and(|c| !c.thread.is_finished()),
                inner.last_used,
            )
        };
        // Pairing changes this as well.
        let new_devices = describe(&tvs);
        if new_devices != devices {
            announce(&connection, "Devices", value(new_devices.clone()));
            devices = new_devices;
        }
        if new_state != state {
            announce(&connection, "State", value(new_state.clone()));
            state = new_state;
        }
        if new_quality != quality {
            announce(&connection, "Quality", value(new_quality.clone()));
            quality = new_quality;
        }
        // A program that crashed does not end its search.
        let gone: Vec<_> = searchers
            .iter()
            .filter(|s| {
                let name = s.as_str().try_into();
                name.is_ok_and(|n| matches!(bus.name_has_owner(n), Ok(false)))
            })
            .collect();
        if !gone.is_empty() {
            shared.lock().searchers.retain(|s| !gone.contains(&s));
        }
        if stop.load(Ordering::Relaxed) {
            info!("stopping");
            shared.finish();
            break;
        }
        if !busy && searchers.is_empty() && last_used.elapsed() > IDLE {
            info!("nothing to do");
            break;
        }
    }
    if lost.load(Ordering::Relaxed) {
        // The thread that noticed ends the program, once the sound is back.
        std::thread::sleep(PATIENCE);
        return Ok(());
    }
    connection.release_name(BUS)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_name_everywhere() {
        use zbus::object_server::Interface;
        assert_eq!(Service::name().as_str(), BUS);
        assert_eq!(PATH, format!("/{}", BUS.replace('.', "/")));
        let file = include_str!("../data/io.github.dziurka.Screenlob.Engine1.service");
        assert!(file.contains(&format!("Name={BUS}\n")));
    }
}
