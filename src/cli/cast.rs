// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tracing::info;

use super::{End, find_cast, spread};
use crate::capture::{Capture, Source};
use crate::cast::{Connection, Offer, Receiver};
use crate::delay::DelayControl;
use crate::media::{self, Codec, FrameSink, Kind, Pipeline, Sound, VideoSettings};
use crate::rate::RateControl;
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
    /// Picture size; the device may lower it
    #[arg(long, default_value = "1920x1080", value_parser = size::parse)]
    size: (u32, u32),
    #[arg(long, default_value_t = 60)]
    fps: u32,
    /// Delay from capture to display to ask the device for, in milliseconds
    #[arg(long, default_value_t = 120)]
    delay: u16,
    /// Keep looking for the shortest delay that works, starting from --delay
    #[arg(long)]
    auto_delay: bool,
    /// Highest video bitrate in Mbit/s; it drops by itself when the network is slow
    #[arg(long, default_value_t = 20)]
    bitrate: u32,
    /// Offer only this codec
    #[arg(long, value_enum)]
    codec: Option<Codec>,
    /// Send sound as well
    #[arg(long)]
    audio: bool,
    /// Stop after this many seconds
    #[arg(long)]
    duration: Option<u64>,
    /// Print measurements every second
    #[arg(long)]
    stats: bool,
}

pub fn run(args: &Args) -> Result<()> {
    gstreamer::init()?;
    let stop = stop_flag()?;
    let encoders = match args.codec {
        Some(codec) => media::find_encoders(&[codec]),
        None => media::find_encoders(&[Codec::H264, Codec::Hevc]),
    };
    if encoders.is_empty() {
        bail!("no working video encoder; install the GStreamer VA or x264 plugin");
    }
    let mut connection = Connection::open(find_cast(&args.device)?)?;
    if !connection.abilities(&Receiver::DashCast)?.live_screen {
        bail!("this device cannot show a live screen");
    }
    // Settle what to show first, so the TV does not sit on an empty screen meanwhile.
    let capture = Capture::open(&args.source, args.choose)?;
    let (session, agreed) = connection.start(&Offer {
        codecs: encoders.iter().map(|e| e.codec).collect(),
        width: args.size.0,
        height: args.size.1,
        fps: args.fps,
        max_bitrate: args.bitrate * 1_000_000,
        target_delay: Duration::from_millis(args.delay.into()),
        audio: args.audio,
    })?;
    let transport = session.transport();

    let (width, height) = size::fit(args.size, agreed.limits.max_size);
    let max_kbps = agreed
        .limits
        .max_bitrate
        .map_or(u32::MAX, |b| b / 1000)
        .min(args.bitrate * 1000);
    let settings = VideoSettings {
        encoder: *encoders
            .iter()
            .find(|e| e.codec == agreed.codec)
            .context("the device chose a codec that was not offered")?,
        width,
        height,
        fps: args.fps.min(agreed.limits.max_fps.unwrap_or(u32::MAX)),
        bitrate_kbps: max_kbps,
        full_range: false,
    };
    info!(
        "casting {}x{}@{} {} at up to {} kbit/s",
        settings.width,
        settings.height,
        settings.fps,
        agreed.codec.name(),
        max_kbps
    );
    let sink: Arc<dyn FrameSink> = transport.clone();
    let pipeline = Pipeline::start(capture, &settings, sink.clone())?;
    let _sound = agreed.audio.then(|| Sound::start(sink));

    let end = End::new(stop, args.duration);
    let mut rate = RateControl::new(max_kbps);
    let mut delay = args
        .auto_delay
        .then(|| DelayControl::new(args.delay.into()));
    while !end.reached() {
        std::thread::sleep(Duration::from_secs(1));
        pipeline.check()?;
        session.check()?;
        let skipped = pipeline.take_skipped();
        let Some(stats) = transport.take_stats(Kind::Video) else {
            continue;
        };
        if let Some(kbps) = rate.update(skipped > 0, stats.retransmitted, stats.frames) {
            info!("video bitrate is now {kbps} kbit/s");
            pipeline.set_bitrate(kbps);
        }
        if let Some(ms) = delay
            .as_mut()
            .and_then(|d| d.update(&stats.arrive_us, stats.shown_late, stats.shown))
        {
            info!("asking the TV for {ms} ms of delay");
            transport.set_delay(ms as u16);
        }
        if args.stats {
            println!(
                "fps {:3}  key {}  {:6} kbit/s  encode {}  deliver {}  rtt {:.1} ms  resent {}  \
                 skipped {}  in flight {}  tv delay {} ms  shown late {}/{}",
                stats.frames,
                stats.key_frames,
                stats.bytes * 8 / 1000,
                spread(stats.encode_us),
                spread(stats.deliver_us),
                f64::from(stats.rtt_us) / 1000.0,
                stats.retransmitted,
                skipped,
                stats.in_flight,
                stats.receiver_delay_ms,
                stats.shown_late,
                stats.shown,
            );
        }
    }
    info!("stopping");
    Ok(())
}
