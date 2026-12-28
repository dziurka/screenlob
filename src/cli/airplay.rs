// SPDX-License-Identifier: GPL-3.0-only

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use tracing::{info, warn};

use super::{End, Named, SEARCH, find, spread};
use crate::airplay::{PORT, Refused, SOUND_DELAY, Sender, Session, Tv, discover};
use crate::capture::{Capture, Source};
use crate::media::{self, Codec, Pipeline, Sound, VideoSettings};
use crate::size;
use crate::sync::stop_flag;

#[derive(clap::Args)]
pub struct Args {
    /// Part of the device name, or its IP address
    device: String,
    /// `portal`, `virtual`, `virtual:left`, `monitor:eDP-1`, `window:123` or `test`
    #[arg(long, default_value = "portal")]
    source: Source,
    /// Ask again which screen to show
    #[arg(long)]
    choose: bool,
    /// Pair again, even if this TV is known
    #[arg(long)]
    pair: bool,
    #[arg(long, default_value = "1920x1080", value_parser = size::parse)]
    size: (u32, u32),
    #[arg(long, default_value_t = 60)]
    fps: u32,
    /// Delay from capture to display to ask the TV for, in milliseconds
    #[arg(long, default_value_t = 40)]
    delay: u16,
    /// Delay from capture to being heard, in milliseconds
    #[arg(long, default_value_t = SOUND_DELAY.as_millis() as u16)]
    sound_delay: u16,
    /// Leave the sound on this computer
    #[arg(long)]
    no_sound: bool,
    /// Highest video bitrate in Mbit/s
    #[arg(long, default_value_t = 20)]
    bitrate: u32,
    /// Stop after this many seconds
    #[arg(long)]
    duration: Option<u64>,
    /// Print measurements every second
    #[arg(long)]
    stats: bool,
}

pub fn run(args: &Args) -> Result<()> {
    ensure!(cfg!(feature = "airplay"), "this build has no AirPlay");
    gstreamer::init()?;
    let stop = stop_flag()?;
    let encoder = *media::find_encoders(&[Codec::H264])
        .first()
        .context("no working H.264 encoder; install the GStreamer VA or x264 plugin")?;
    let addr = find(&args.device, "AirPlay", PORT, || {
        let found = discover(SEARCH)?.into_iter();
        Ok(found
            .map(|d| Named {
                name: d.name,
                // Not to be looked at: that of every Apple TV has "TV" in it.
                model: String::new(),
                addr: d.addr,
            })
            .collect())
    })?;
    let tv = Tv::new(addr, args.pair, || {
        println!("Type the code that the TV shows, then press Enter:");
        let mut pin = String::new();
        std::io::stdin().read_line(&mut pin)?;
        match pin.trim() {
            "" => bail!("no code given"),
            pin => Ok(pin.to_owned()),
        }
    })?;
    let capture = Capture::open(&args.source, args.choose)?;
    let settings = VideoSettings {
        encoder,
        width: args.size.0,
        height: args.size.1,
        fps: args.fps,
        bitrate_kbps: args.bitrate * 1000,
        full_range: true,
    };
    let sender = Sender::new(
        &tv,
        Duration::from_millis(args.delay.into()),
        args.size,
        (!args.no_sound).then(|| Duration::from_millis(args.sound_delay.into())),
    );
    let mut session = Some(
        Session::open(&tv, &sender).map_err(|e| match e.is::<Refused>() {
            true => e.context("cannot connect; try again with --pair"),
            false => e,
        })?,
    );
    let pipeline = Pipeline::start(capture, &settings, sender.clone())?;
    let _sound = sender.has_sound().then(|| Sound::start(sender.clone()));
    info!("the TV is showing the screen");

    let end = End::new(stop, args.duration);
    let mut reported = Instant::now();
    // TVs drop the connection now and then, so connect again, but not for ever.
    let mut lost: Option<Instant> = None;
    while !end.reached() {
        std::thread::sleep(Duration::from_millis(50));
        pipeline.check()?;
        if let Some(open) = &mut session {
            if let Err(e) = open.check() {
                warn!("{e:#}; connecting again");
                session = None;
                lost = Some(Instant::now());
            }
        } else {
            match Session::open(&tv, &sender) {
                Ok(new) => {
                    info!("connected again");
                    session = Some(new);
                }
                Err(e) if lost.is_some_and(|l| l.elapsed() > Duration::from_secs(60)) => {
                    return Err(e.context("the TV does not come back"));
                }
                Err(e) => {
                    warn!("{e:#}");
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        }
        if args.stats && reported.elapsed() >= Duration::from_secs(1) {
            reported = Instant::now();
            let stats = sender.take_stats();
            println!(
                "fps {:3}  key {}  {:6} kbit/s  encode {}  send {}  late {}  skipped {}",
                stats.frames,
                stats.key_frames,
                stats.bytes * 8 / 1000,
                spread(stats.encode_us),
                spread(stats.send_us),
                stats.late,
                pipeline.take_skipped(),
            );
        }
    }
    info!("stopping");
    Ok(())
}
