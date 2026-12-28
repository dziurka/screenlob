// SPDX-License-Identifier: GPL-3.0-only

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tracing::info;

use super::{End, find_cast, spread};
use crate::capture::{Capture, Source};
use crate::cast::{Connection, Receiver};
use crate::media::{Codec, Pipeline, Sound, VideoSettings};
use crate::network::local_address;
use crate::page::Page;
use crate::sync::stop_flag;
use crate::{size, web};

#[derive(clap::Args)]
pub struct Args {
    /// What opens the page on the TV: the ID of a Cast app, or `dashcast`.
    #[arg(long, env = "SCREENLOB_RECEIVER", default_value = "")]
    receiver: Receiver,
    /// Cast device that should open the page: part of its name, or its IP address.
    /// Without one, open the address that is printed
    device: Option<String>,
    /// `portal`, `virtual`, `virtual:left`, `monitor:eDP-1`, `window:123` or `test`
    #[arg(long, default_value = "portal")]
    source: Source,
    /// Ask again which screen to show
    #[arg(long)]
    choose: bool,
    #[arg(long, default_value = "1920x1080", value_parser = size::parse)]
    size: (u32, u32),
    #[arg(long, default_value_t = 60)]
    fps: u32,
    /// Highest video bitrate in Mbit/s [default: 6 for VP8, otherwise 20]
    #[arg(long)]
    bitrate: Option<u32>,
    /// How the picture gets to the page
    #[arg(long, value_enum, default_value = "auto")]
    through: web::Through,
    /// Use only this codec
    #[arg(long, value_enum)]
    codec: Option<Codec>,
    /// Leave the sound on this computer
    #[arg(long)]
    no_sound: bool,
    /// The longest the browser may keep a picture back to smooth out motion, in milliseconds
    #[arg(long, default_value_t = 0)]
    smooth: u16,
    #[arg(long, default_value_t = web::PORT)]
    port: u16,
    /// Stop after this many seconds
    #[arg(long)]
    duration: Option<u64>,
    /// Print measurements every second, also those of the page
    #[arg(long)]
    stats: bool,
}

pub fn run(args: &Args) -> Result<()> {
    gstreamer::init()?;
    let stop = stop_flag()?;
    let encoders = web::encoders(args.codec)?;
    let device = args.device.as_deref().map(find_cast).transpose()?;
    let mut capture = Some(Capture::open(&args.source, args.choose)?);
    let receiver = &args.receiver;
    let server = web::Server::start(web::Settings {
        // Our own receiver page needs no port.
        port: (device.is_none() || receiver.needs_server()).then_some(args.port),
        through: args.through,
        codecs: encoders.iter().map(|e| e.codec).collect(),
        size: args.size,
        max_playout_delay: Duration::from_millis(args.smooth.into()),
        only: device.map(|d| d.ip()),
        sound: !args.no_sound,
        print: args.stats,
    })?;

    let by_hand = |ip| println!("Open {} in the browser on the TV.", server.address(ip));
    let mut app = None;
    if let Some(device) = device {
        let mut connection = Connection::open(device)?;
        // One that says no may still open our own app.
        if connection.abilities(receiver)?.page || !receiver.needs_server() {
            app = Some(Page::open(connection, receiver, server.clone())?);
        } else {
            println!("This device does not open web pages by itself.");
            by_hand(connection.local_ip());
        }
    } else {
        by_hand(local_address().context("not connected to a network")?);
    }

    let started = Instant::now();
    let end = End::new(stop, args.duration);
    let mut reported = Instant::now();
    let mut warned = app.is_none();
    let mut pipeline: Option<(Pipeline, Option<Sound>, Codec)> = None;
    while !end.reached() {
        std::thread::sleep(Duration::from_millis(50));
        let wanted = server
            .wanted()
            .and_then(|codec| encoders.iter().find(|e| e.codec == codec));
        if let Some(&encoder) = wanted
            && pipeline
                .as_ref()
                .is_none_or(|(_, _, c)| *c != encoder.codec)
        {
            // Only the page can tell which codec it takes.
            drop(pipeline.take());
            let capture = match capture.take() {
                Some(capture) => capture,
                None => Capture::open(&args.source, false)?,
            };
            let settings = VideoSettings {
                full_range: false,
                encoder,
                width: args.size.0,
                height: args.size.1,
                fps: args.fps,
                bitrate_kbps: args
                    .bitrate
                    .map_or(web::bitrate(encoder.codec), |b| b * 1000),
            };
            let feed = server.feed(encoder.codec);
            let new = Pipeline::start(capture, &settings, feed.clone())?;
            let sound = (!args.no_sound).then(|| Sound::start(feed)).flatten();
            pipeline = Some((new, sound, encoder.codec));
        }
        if let Some((pipeline, ..)) = &pipeline {
            pipeline.check()?;
        }
        if let Some(app) = &mut app {
            app.check()?;
        }
        if !warned && !server.opened() && started.elapsed() > Duration::from_secs(20) {
            warned = true;
            println!("The device has not opened the page.");
            if receiver.needs_server() {
                println!("A firewall on this computer may block port {}.", args.port);
            }
        }
        if args.stats && server.wanted().is_some() && reported.elapsed() >= Duration::from_secs(1) {
            reported = Instant::now();
            let stats = server.take_stats();
            println!(
                "fps {:3}  key {}  {:6} kbit/s  encode {}  gaps {} (max {} ms)  skipped {}  late {}",
                stats.frames,
                stats.key_frames,
                stats.bytes * 8 / 1000,
                spread(stats.encode_us),
                stats.gaps.len(),
                stats.gaps.iter().max().unwrap_or(&0),
                pipeline.as_ref().map_or(0, |(p, ..)| p.take_skipped()),
                stats.late,
            );
        }
    }
    info!("stopping");
    Ok(())
}
