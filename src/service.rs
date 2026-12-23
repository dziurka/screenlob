//! The service that a desktop extension controls over the session bus. It finds the TVs,
//! and casts to one at a time. It is started when needed, and ends when nobody needs it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use tracing::{info, warn};
use zbus::blocking::{Connection, MessageIterator, connection, fdo::DBusProxy};
use zbus::fdo;
use zbus::message::Header;
use zbus::zvariant::{OwnedValue, Value};

use crate::capture::{Place, Source};
use crate::engine::{self, Command, Options, Protocol, Quality, Stage, Status};
use crate::tv::{Tv, Tvs};
use crate::{airplay, cast};

/// The name on the bus, and of the interface.
const BUS: &str = "org.screenlob.Engine1";
const PATH: &str = "/org/screenlob/Engine1";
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
            dict([
                ("id", value(tv.id.as_str())),
                ("name", value(tv.name.as_str())),
                ("protocols", value(protocols)),
            ])
        })
        .collect()
}

fn mode(source: &Source) -> &'static str {
    match source {
        Source::Monitor(_) | Source::Portal => "mirror",
        Source::Window(_) => "window",
        Source::Virtual(_) | Source::Test => "desktop",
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
    match &status.stage {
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
        "desktop" => Source::Virtual(match text(options, "position")? {
            Some(place) => place.parse()?,
            None => Place::default(),
        }),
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

fn parse(options: &Dict) -> Result<Options> {
    let protocol = text(options, "protocol")?
        .map(|name| {
            let found = Protocol::ALL.into_iter().find(|p| p.name() == name);
            found.with_context(|| format!("no such protocol: {name}"))
        })
        .transpose()?;
    Ok(Options {
        source: source(options)?,
        sound_on_tv: sound_on_tv(text(options, "sound")?.unwrap_or("tv"))?,
        protocol,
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
    commands: Sender<Command>,
    thread: JoinHandle<()>,
}

struct Inner {
    tvs: Tvs,
    /// What programs see. Kept so that TVs do not disappear when the search ends.
    devices: Vec<Tv>,
    state: Dict,
    quality: Dict,
    /// Who searches.
    searchers: Vec<String>,
    casting: Option<Casting>,
    /// Tells reports of an earlier cast from those of the current one.
    turn: u64,
    last_used: Instant,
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

#[zbus::interface(name = "org.screenlob.Engine1")]
impl Service {
    #[zbus(property)]
    fn version(&self) -> u32 {
        VERSION
    }

    #[zbus(property)]
    fn devices(&self) -> Vec<Dict> {
        let devices = self.0.lock().devices.clone();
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
        if !running {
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
        let mut inner = self.0.lock();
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
        let connecting = Status {
            stage: Stage::Connecting,
            source: options.source.clone(),
            sound_on_tv: options.sound_on_tv,
            protocol: options.protocol,
            quality: None,
        };
        inner.state = describe_status(device, &connecting);
        inner.quality.clear();
        let (commands, listen) = channel();
        let shared = self.0.clone();
        let device = device.to_owned();
        let thread = std::thread::spawn(move || {
            // One at a time: there is one virtual monitor and one sound output.
            if let Some(before) = before {
                let _ = before.thread.join();
            }
            engine::run(tv, options, &listen, &|status| {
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
        inner.casting = Some(Casting { commands, thread });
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
        let mut inner = shared.lock();
        let now = Instant::now();
        let mut news = false;
        for device in cast.unwrap_or_default() {
            news |= inner.tvs.saw_cast(device, now);
        }
        for device in airplay.unwrap_or_default() {
            news |= inner.tvs.saw_airplay(device, now);
        }
        if news {
            inner.tvs.save();
        }
        inner.devices = inner.tvs.present(now);
        inner.last_used = now;
        let done = inner.searchers.is_empty();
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
            devices: Vec::new(),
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
        let (new_state, new_quality, tvs, searchers, busy, last_used) = {
            let inner = shared.lock();
            (
                inner.state.clone(),
                inner.quality.clone(),
                inner.devices.clone(),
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
