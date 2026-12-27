// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tracing::info;

use super::{End, spread};
use crate::capture::{Capture, Source};
use crate::media::{self, Codec, Pipeline, VideoSettings};
use crate::moonlight::{Event, Host, PARITY, VideoSender};
use crate::sync::stop_flag;

#[derive(clap::Args)]
pub struct Args {
    /// `portal`, `virtual`, `virtual:left`, `monitor:eDP-1`, `window:123` or `test`
    #[arg(long, default_value = "portal")]
    source: Source,
    /// Ask again which screen to show
    #[arg(long)]
    choose: bool,
    /// The name Moonlight shows for this computer
    #[arg(long, default_value = crate::NAME)]
    name: String,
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
    let encoder = *media::find_encoders(&[Codec::H264])
        .first()
        .context("no working H.264 encoder; install the GStreamer VA or x264 plugin")?;
    // The first dialog comes before the client can be left waiting for a picture.
    let mut capture = Some(Capture::open(&args.source, args.choose)?);
    let host = Arc::new(Host::start(&args.name)?);
    let mut stream: Option<(Pipeline, Arc<VideoSender>)> = None;
    let end = End::new(stop, args.duration);
    let mut reported = Instant::now();
    while !end.reached() {
        match host.next_event(Duration::from_millis(200)) {
            Some(Event::PinWanted) => {
                println!("Type the PIN that Moonlight shows, then press Enter:");
                let host = host.clone();
                std::thread::spawn(move || {
                    let mut pin = String::new();
                    if std::io::stdin().read_line(&mut pin).is_ok() {
                        host.pair(pin.trim());
                    }
                });
            }
            Some(Event::Paired) => println!("Paired. Start \"Desktop\" in Moonlight."),
            Some(Event::Start(request, video)) => {
                // Leave room for the parity packets in the bitrate the client asked for.
                let kbps = request.kbps * 100 / (100 + PARITY as u32);
                info!(
                    "streaming {}x{}@{} at up to {kbps} kbit/s",
                    request.width, request.height, request.fps
                );
                let settings = VideoSettings {
                    encoder,
                    width: request.width & !1,
                    height: request.height & !1,
                    fps: request.fps,
                    bitrate_kbps: kbps,
                    full_range: false,
                };
                let capture = match capture.take() {
                    Some(capture) => capture,
                    None => Capture::open(&args.source, false)?,
                };
                let pipeline = Pipeline::start(capture, &settings, false, video.clone())?;
                stream = Some((pipeline, video));
            }
            Some(Event::Stop) => {
                info!("the stream has ended");
                stream = None;
            }
            None => {}
        }
        let Some((pipeline, video)) = &stream else {
            continue;
        };
        pipeline.check()?;
        if args.stats && reported.elapsed() >= Duration::from_secs(1) {
            reported = Instant::now();
            let stats = video.take_stats();
            println!(
                "fps {:3}  key {}  {:6} kbit/s  encode {}  send {}",
                stats.frames,
                stats.key_frames,
                stats.bytes * 8 / 1000,
                spread(stats.encode_us),
                spread(stats.send_us),
            );
        }
    }
    info!("stopping");
    Ok(())
}
