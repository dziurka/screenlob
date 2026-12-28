// SPDX-License-Identifier: GPL-3.0-only

//! What can be done from the command line.

mod airplay;
mod cast;
mod moonlight;
mod web;

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use tracing::info;

use crate::cast::{Connection, DEFAULT_PORT, Device, Receiver, discover};
use crate::{service, tv};

/// How long devices have to answer.
const SEARCH: Duration = Duration::from_secs(3);

#[derive(Parser)]
#[command(version, about = "Cast the screen to a TV with low delay")]
pub struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List Cast and AirPlay devices on the network
    List,
    /// Check whether a device can show a live screen, without starting anything on it
    Probe {
        /// Part of the device name, or its IP address
        device: String,
        /// The app to ask for: its ID, or `dashcast`
        #[arg(long, env = "SCREENLOB_RECEIVER", default_value = "")]
        receiver: Receiver,
    },
    /// Show the screen on a device until Ctrl+C
    Cast(cast::Args),
    /// Wait on the session bus for the desktop to say what to show where
    Serve,
    /// Show the screen on an AirPlay TV until Ctrl+C
    Airplay(airplay::Args),
    /// Serve the screen to the Moonlight app, which shows it with less delay than Cast
    Moonlight(moonlight::Args),
    /// Show the screen on a web page, which a Cast device or any browser can open
    Web(web::Args),
}

impl Cli {
    pub fn run(self) -> Result<()> {
        match self.command {
            Command::List => list(),
            Command::Probe { device, receiver } => probe(&device, &receiver),
            Command::Cast(args) => cast::run(&args),
            Command::Serve => service::run(),
            Command::Airplay(args) => airplay::run(&args),
            Command::Moonlight(args) => moonlight::run(&args),
            Command::Web(args) => web::run(&args),
        }
    }
}

fn list() -> Result<()> {
    let (cast, airplay) = tv::search(SEARCH);
    let (devices, airplay) = (cast?, airplay?);
    if devices.is_empty() && airplay.is_empty() {
        bail!("no Cast or AirPlay devices found on this network");
    }
    for Device {
        name, model, addr, ..
    } in devices
    {
        println!("cast\t{name}\t{model}\t{addr}");
    }
    for device in airplay {
        println!(
            "airplay\t{}\t{}\t{}",
            device.name, device.model, device.addr
        );
    }
    Ok(())
}

/// What one can call a device on the command line.
struct Named {
    name: String,
    model: String,
    addr: SocketAddr,
}

fn find_cast(device: &str) -> Result<SocketAddr> {
    find(device, "Cast", DEFAULT_PORT, || {
        let found = discover(SEARCH)?.into_iter();
        Ok(found
            .map(|d| Named {
                name: d.name,
                model: d.model,
                addr: d.addr,
            })
            .collect())
    })
}

/// Takes part of a name, or an address, for which there is no need to search.
fn find(
    device: &str,
    kind: &str,
    port: u16,
    search: impl FnOnce() -> Result<Vec<Named>>,
) -> Result<SocketAddr> {
    if let Ok(addr) = device.parse::<SocketAddr>() {
        return Ok(addr);
    }
    if let Ok(ip) = device.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    let found = search()?;
    let wanted = device.to_lowercase();
    let is_full = |name: &str| name.to_lowercase() == wanted;
    let is_part = |name: &str| name.to_lowercase().contains(&wanted);
    // The full name of one may be part of another's.
    let has_full = found.iter().any(|d| is_full(&d.name));
    let mut matching = found.iter().filter(|d| match has_full {
        true => is_full(&d.name),
        false => is_part(&d.name) || is_part(&d.model),
    });
    let first = matching
        .next()
        .with_context(|| format!("no {kind} device called \"{device}\" on this network"))?;
    if matching.next().is_some() {
        bail!("more than one device matches \"{device}\"; use its full name or address");
    }
    info!("found {} at {}", first.name, first.addr);
    Ok(first.addr)
}

fn probe(device: &str, receiver: &Receiver) -> Result<()> {
    let mut connection = Connection::open(find_cast(device)?)?;
    println!("connected");
    let abilities = connection.abilities(receiver)?;
    let word = |yes| if yes { "yes" } else { "no" };
    println!("live screen mirroring: {}", word(abilities.live_screen));
    println!("says it can open our page: {}", word(abilities.page));
    println!("status: {}", connection.status()?["status"]);
    Ok(())
}

/// When to stop: on Ctrl+C, or after the time that was asked for.
struct End {
    stop: Arc<AtomicBool>,
    at: Option<Instant>,
}

impl End {
    /// `duration` is in seconds, from now.
    fn new(stop: Arc<AtomicBool>, duration: Option<u64>) -> Self {
        let at = duration.and_then(|d| Instant::now().checked_add(Duration::from_secs(d)));
        Self { stop, at }
    }

    fn reached(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.at.is_some_and(|at| Instant::now() >= at)
    }
}

/// Median and 99th percentile, in milliseconds.
fn spread(mut us: Vec<u32>) -> String {
    us.sort_unstable();
    let at = |p: usize| {
        let i = (us.len() * p / 100).min(us.len().saturating_sub(1));
        us.get(i).map_or(f64::NAN, |&v| f64::from(v) / 1000.0)
    };
    format!("{:.1}/{:.1} ms", at(50), at(99))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_name_wins_over_a_part_of_one() {
        let found = |wanted: &str| {
            find(wanted, "Cast", 1, || {
                let names = [("TV", "S90F", 1), ("TV 2", "Q60", 2), ("Bedroom", "Q60", 3)];
                Ok(names
                    .map(|(name, model, n)| Named {
                        name: name.into(),
                        model: model.into(),
                        addr: SocketAddr::from(([10, 0, 0, n], 1)),
                    })
                    .into())
            })
            .map(|addr| addr.to_string())
        };
        assert_eq!(found("tv").unwrap(), "10.0.0.1:1");
        assert_eq!(found("tv 2").unwrap(), "10.0.0.2:1");
        assert_eq!(found("s90").unwrap(), "10.0.0.1:1");
        assert_eq!(found("10.0.0.9").unwrap(), "10.0.0.9:1");
        assert!(found("q60").is_err() && found("kitchen").is_err());
    }
}
