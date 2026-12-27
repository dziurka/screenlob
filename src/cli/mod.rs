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
use crate::service;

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
    let wait = Duration::from_secs(3);
    let airplay = std::thread::spawn(move || crate::airplay::discover(wait));
    let devices = discover(wait)?;
    let airplay = airplay.join().unwrap_or_else(|_| bail!("search failed"))?;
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

fn find(device: &str) -> Result<SocketAddr> {
    if let Ok(addr) = device.parse::<SocketAddr>() {
        return Ok(addr);
    }
    if let Ok(ip) = device.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, DEFAULT_PORT));
    }
    let wanted = device.to_lowercase();
    let found = discover(Duration::from_secs(3))?;
    let mut matching = found.iter().filter(|d| {
        d.name.to_lowercase().contains(&wanted) || d.model.to_lowercase().contains(&wanted)
    });
    let first = matching
        .next()
        .with_context(|| format!("no Cast device called \"{device}\" on this network"))?;
    if matching.next().is_some() {
        bail!("more than one device matches \"{device}\"; use its full name or address");
    }
    info!("found {} at {}", first.name, first.addr);
    Ok(first.addr)
}

fn probe(device: &str, receiver: &Receiver) -> Result<()> {
    let mut connection = Connection::open(find(device)?)?;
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
