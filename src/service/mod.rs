// SPDX-License-Identifier: GPL-3.0-only

//! The service that a desktop extension controls over the session bus. It finds the TVs,
//! and casts to one at a time. It is started when needed, and ends when nobody needs it.

mod dict;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tracing::{info, warn};
use zbus::blocking::{Connection, MessageIterator, connection, fdo::DBusProxy};
use zbus::fdo;
use zbus::message::Header;
use zbus::zvariant::OwnedValue;

use crate::engine::{self, Command, Protocol, Stage, Status};
use crate::network::Network;
use crate::sync::{in_time, lock, stop_flag};
use crate::tv::{self, Tv, Tvs};
use dict::{
    Dict, describe, describe_quality, describe_status, dict, parse, protocol, sound_on_tv, source,
    value,
};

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
    /// Of the last cast, with the TV it is for. None until there is one.
    status: Option<(String, Status)>,
    /// Who searches.
    searchers: Vec<String>,
    casting: Option<Casting>,
    /// Tells reports of an earlier cast from those of the current one.
    turn: u64,
    last_used: Instant,
}

impl Inner {
    fn state(&self) -> Dict {
        match &self.status {
            Some((device, status)) => describe_status(device, status),
            None => dict([("state", value("idle"))]),
        }
    }

    fn quality(&self) -> Dict {
        describe_quality(self.status.as_ref().and_then(|(_, status)| status.quality))
    }

    fn send(&self, command: Command) -> fdo::Result<()> {
        let casting = self.casting.as_ref().ok_or_else(not_casting)?;
        casting.commands.send(command).map_err(|_| not_casting())
    }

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
        lock(&self.inner)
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
        let (Some(casting), Some((_, status))) = (&inner.casting, &inner.status) else {
            return Err(not_casting());
        };
        if status.stage != Stage::Casting {
            return Err(not_casting());
        }
        if let Some(protocol) = protocol.filter(|p| !p.works_with(&casting.tv)) {
            let name = protocol.name();
            return Err(invalid(anyhow::anyhow!("this TV has no {name}")));
        }
        inner.send(command)
    }

    fn command(&self, command: Command) -> fdo::Result<()> {
        self.lock().send(command)
    }
}

struct Service(Arc<Shared>);

fn not_casting() -> fdo::Error {
    fdo::Error::Failed("not casting".into())
}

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
        self.0.lock().state()
    }

    /// How well casting goes. Changes every second, unlike the state. Empty when not casting.
    #[zbus(property)]
    fn quality(&self) -> Dict {
        self.0.lock().quality()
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
        inner.status = Some((device.to_owned(), Status::new(&options)));
        // Otherwise the engine looks for it first.
        let there = inner.present().contains(&tv);
        let network = there.then(|| inner.network.clone());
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
                inner.status = Some((device.clone(), status.clone()));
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
        let wanted = dict::protocol(protocol).map_err(invalid)?;
        self.0.switch(wanted, Command::Protocol(wanted))
    }

    /// The same for what the TV is used for: `work` or `film`. The protocol is automatic
    /// then, and `prefer` is the one to try first, if not empty.
    fn set_purpose(&self, purpose: &str, prefer: &str) -> fdo::Result<()> {
        let purpose = dict::purpose(purpose).map_err(invalid)?;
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
        let (cast, airplay) = tv::search(wait);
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
        if !in_time(PATIENCE, move || shared.finish()) {
            warn!("casting did not stop in time");
        }
        std::process::exit(0);
    });
}

pub fn run() -> Result<()> {
    let (changed, changes): (_, Receiver<()>) = channel();
    let shared = Arc::new(Shared {
        inner: Mutex::new(Inner {
            tvs: Tvs::load(),
            network: Network::current(),
            searching: None,
            status: None,
            searchers: Vec::new(),
            casting: None,
            turn: 0,
            last_used: Instant::now(),
        }),
        changed,
    });
    let mut state = shared.lock().state();
    // PipeWire may need a moment after logging in, and nobody should wait for that.
    std::thread::spawn(crate::sound::recover);
    let stop = stop_flag()?;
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
                inner.state(),
                inner.quality(),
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
        let file = include_str!("../../data/io.github.dziurka.Screenlob.Engine1.service");
        assert!(file.contains(&format!("Name={BUS}\n")));
    }
}
