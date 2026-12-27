// SPDX-License-Identifier: GPL-3.0-only

#[cfg(feature = "airplay")]
mod airplay;
#[cfg(not(feature = "airplay"))]
#[path = "no_airplay.rs"]
mod airplay;
mod capture;
mod cast;
mod delay;
mod engine;
mod hex;
mod media;
mod moonlight;
mod network;
mod ntp;
mod page;
mod rate;
mod service;
mod sound;
mod state;
mod sync;
mod tv;
mod web;

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use tracing::{info, warn};

use capture::{Capture, Source};
use cast::{Connection, Device, Offer};
use delay::DelayControl;
use media::{Codec, FrameSink, Kind, Pipeline, VideoSettings};
use page::Page;
use rate::RateControl;

/// What people see. The names of the package in `Cargo.toml` and of the files in `data/`
/// have to follow.
pub const NAME: &str = "Screenlob";
/// The same for machines.
pub const ID: &str = env!("CARGO_PKG_NAME");

#[derive(Parser)]
#[command(version, about = "Cast the screen to a TV with low delay")]
struct Cli {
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
        receiver: cast::Receiver,
    },
    /// Show the screen on a device until Ctrl+C
    Cast(CastArgs),
    /// Wait on the session bus for the desktop to say what to show where
    Serve,
    /// Show the screen on an AirPlay TV until Ctrl+C
    Airplay(AirplayArgs),
    /// Serve the screen to the Moonlight app, which shows it with less delay than Cast
    Moonlight(MoonlightArgs),
    /// Show the screen on a web page, which a Cast device or any browser can open
    Web(WebArgs),
}

#[derive(Args)]
struct CastArgs {
    /// Part of the device name, or its IP address
    device: String,
    /// `portal`, `virtual`, `virtual:left`, `monitor:eDP-1`, `window:123` or `test`
    #[arg(long, default_value = "portal")]
    source: Source,
    /// Ask again which screen to show
    #[arg(long)]
    choose: bool,
    /// Picture size; the device may lower it
    #[arg(long, default_value = "1920x1080", value_parser = parse_size)]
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

#[derive(Args)]
struct MoonlightArgs {
    /// `portal`, `virtual`, `virtual:left`, `monitor:eDP-1`, `window:123` or `test`
    #[arg(long, default_value = "portal")]
    source: Source,
    /// Ask again which screen to show
    #[arg(long)]
    choose: bool,
    /// The name Moonlight shows for this computer
    #[arg(long, default_value = NAME)]
    name: String,
    /// Stop after this many seconds
    #[arg(long)]
    duration: Option<u64>,
    /// Print measurements every second
    #[arg(long)]
    stats: bool,
}

#[derive(Args)]
struct AirplayArgs {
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
    #[arg(long, default_value = "1920x1080", value_parser = parse_size)]
    size: (u32, u32),
    #[arg(long, default_value_t = 60)]
    fps: u32,
    /// Delay from capture to display to ask the TV for, in milliseconds
    #[arg(long, default_value_t = 40)]
    delay: u16,
    /// Delay from capture to being heard, in milliseconds
    #[arg(long, default_value_t = airplay::SOUND_DELAY.as_millis() as u16)]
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

#[derive(Args)]
struct WebArgs {
    /// What opens the page on the TV: the ID of a Cast app, or `dashcast`.
    #[arg(long, env = "SCREENLOB_RECEIVER", default_value = "")]
    receiver: cast::Receiver,
    /// Cast device that should open the page: part of its name, or its IP address.
    /// Without one, open the address that is printed
    device: Option<String>,
    /// `portal`, `virtual`, `virtual:left`, `monitor:eDP-1`, `window:123` or `test`
    #[arg(long, default_value = "portal")]
    source: Source,
    /// Ask again which screen to show
    #[arg(long)]
    choose: bool,
    #[arg(long, default_value = "1920x1080", value_parser = parse_size)]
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

fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let (w, h) = text.split_once('x').ok_or("expected WIDTHxHEIGHT")?;
    let parse = |s: &str| {
        s.parse::<u32>()
            .ok()
            // The encoders need even sizes.
            .filter(|n| (64..=8192).contains(n) && n % 2 == 0)
            .ok_or("sizes must be even numbers from 64 to 8192")
    };
    Ok((parse(w)?, parse(h)?))
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| format!("{ID}=info").into()),
        )
        .with_writer(std::io::stderr)
        .init();
    match Cli::parse().command {
        Command::List => list(),
        Command::Probe { device, receiver } => probe(&device, &receiver),
        Command::Cast(args) => cast(&args),
        Command::Serve => service::run(),
        Command::Airplay(args) => airplay(&args),
        Command::Moonlight(args) => serve_moonlight(&args),
        Command::Web(args) => serve_web(&args),
    }
}

fn list() -> Result<()> {
    let wait = Duration::from_secs(3);
    let airplay = std::thread::spawn(move || airplay::discover(wait));
    let devices = cast::discover(wait)?;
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
        return Ok(SocketAddr::new(ip, cast::DEFAULT_PORT));
    }
    let wanted = device.to_lowercase();
    let found = cast::discover(Duration::from_secs(3))?;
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

fn probe(device: &str, receiver: &cast::Receiver) -> Result<()> {
    let mut connection = Connection::open(find(device)?)?;
    println!("connected");
    let abilities = connection.abilities(receiver)?;
    let word = |yes| if yes { "yes" } else { "no" };
    println!("live screen mirroring: {}", word(abilities.live_screen));
    println!("says it can open our page: {}", word(abilities.page));
    println!("status: {}", connection.status()?["status"]);
    Ok(())
}

fn cast(args: &CastArgs) -> Result<()> {
    gstreamer::init()?;
    let stop = stop_flag()?;
    let encoders = match args.codec {
        Some(codec) => media::find_encoders(&[codec]),
        None => media::find_encoders(&[Codec::H264, Codec::Hevc]),
    };
    if encoders.is_empty() {
        bail!("no working video encoder; install the GStreamer VA or x264 plugin");
    }
    let mut connection = Connection::open(find(&args.device)?)?;
    if !connection.abilities(&cast::Receiver::DashCast)?.live_screen {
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

    let (width, height) = fit(args.size, agreed.limits.max_size);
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
    let pipeline = Pipeline::start(capture, &settings, agreed.audio, sink)?;

    let started = Instant::now();
    let mut rate = RateControl::new(max_kbps);
    let mut delay = args
        .auto_delay
        .then(|| DelayControl::new(args.delay.into()));
    while !stop.load(Ordering::Relaxed)
        && args
            .duration
            .is_none_or(|d| started.elapsed() < Duration::from_secs(d))
    {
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

/// Set once the user wants to stop.
fn stop_flag() -> Result<Arc<AtomicBool>> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    ctrlc::set_handler(move || flag.store(true, Ordering::Relaxed))?;
    Ok(stop)
}

fn serve_moonlight(args: &MoonlightArgs) -> Result<()> {
    gstreamer::init()?;
    let stop = stop_flag()?;
    let encoder = *media::find_encoders(&[Codec::H264])
        .first()
        .context("no working H.264 encoder; install the GStreamer VA or x264 plugin")?;
    // The first dialog comes before the client can be left waiting for a picture.
    let mut capture = Some(Capture::open(&args.source, args.choose)?);
    let host = Arc::new(moonlight::Host::start(&args.name)?);
    let mut stream: Option<(Pipeline, Arc<moonlight::VideoSender>)> = None;
    let started = Instant::now();
    let mut reported = Instant::now();
    while !stop.load(Ordering::Relaxed)
        && args
            .duration
            .is_none_or(|d| started.elapsed() < Duration::from_secs(d))
    {
        match host.next_event(Duration::from_millis(200)) {
            Some(moonlight::Event::PinWanted) => {
                println!("Type the PIN that Moonlight shows, then press Enter:");
                let host = host.clone();
                std::thread::spawn(move || {
                    let mut pin = String::new();
                    if std::io::stdin().read_line(&mut pin).is_ok() {
                        host.pair(pin.trim());
                    }
                });
            }
            Some(moonlight::Event::Paired) => println!("Paired. Start \"Desktop\" in Moonlight."),
            Some(moonlight::Event::Start(request, video)) => {
                // Leave room for the parity packets in the bitrate the client asked for.
                let kbps = request.kbps * 100 / (100 + moonlight::PARITY as u32);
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
            Some(moonlight::Event::Stop) => {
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

fn airplay(args: &AirplayArgs) -> Result<()> {
    gstreamer::init()?;
    let stop = stop_flag()?;
    let encoder = *media::find_encoders(&[Codec::H264])
        .first()
        .context("no working H.264 encoder; install the GStreamer VA or x264 plugin")?;
    let tv = airplay::Tv::new(airplay::find(&args.device)?, args.pair, || {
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
    let sender = airplay::Sender::new(
        &tv,
        Duration::from_millis(args.delay.into()),
        args.size,
        (!args.no_sound).then(|| Duration::from_millis(args.sound_delay.into())),
    );
    let mut session =
        Some(airplay::Session::open(&tv, &sender).map_err(
            |e| match e.is::<airplay::Refused>() {
                true => e.context("cannot connect; try again with --pair"),
                false => e,
            },
        )?);
    let pipeline = Pipeline::start(capture, &settings, sender.has_sound(), sender.clone())?;
    info!("the TV is showing the screen");

    let started = Instant::now();
    let mut reported = Instant::now();
    // TVs drop the connection now and then, so connect again, but not for ever.
    let mut lost: Option<Instant> = None;
    while !stop.load(Ordering::Relaxed)
        && args
            .duration
            .is_none_or(|d| started.elapsed() < Duration::from_secs(d))
    {
        std::thread::sleep(Duration::from_millis(50));
        pipeline.check()?;
        if let Some(open) = &mut session {
            if let Err(e) = open.check() {
                warn!("{e:#}; connecting again");
                session = None;
                lost = Some(Instant::now());
            }
        } else {
            match airplay::Session::open(&tv, &sender) {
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

/// The address other computers reach us at. Connecting a UDP socket sends nothing.
fn local_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip())
}

fn serve_web(args: &WebArgs) -> Result<()> {
    gstreamer::init()?;
    let stop = stop_flag()?;
    let encoders = web::encoders(args.codec)?;
    let device = args.device.as_deref().map(find).transpose()?;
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
    let mut reported = Instant::now();
    let mut warned = app.is_none();
    let mut pipeline: Option<(Pipeline, Codec)> = None;
    while !stop.load(Ordering::Relaxed)
        && args
            .duration
            .is_none_or(|d| started.elapsed() < Duration::from_secs(d))
    {
        std::thread::sleep(Duration::from_millis(50));
        let wanted = server
            .wanted()
            .and_then(|codec| encoders.iter().find(|e| e.codec == codec));
        if let Some(&encoder) = wanted
            && pipeline.as_ref().is_none_or(|(_, c)| *c != encoder.codec)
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
            let started = Pipeline::start(capture, &settings, !args.no_sound, feed)?;
            pipeline = Some((started, encoder.codec));
        }
        if let Some((pipeline, _)) = &pipeline {
            pipeline.check()?;
        }
        if let Some(app) = &mut app {
            app.check()?;
        }
        if !warned && !server.opened() && started.elapsed() > Duration::from_secs(20) {
            warned = true;
            println!(
                "The device has not opened the page. A firewall on this computer may block port {}.",
                args.port
            );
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
                pipeline.as_ref().map_or(0, |(p, _)| p.take_skipped()),
                stats.late,
            );
        }
    }
    info!("stopping");
    Ok(())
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

/// Shrinks `size` to fit in `max`, keeping its shape.
fn fit(size: (u32, u32), max: Option<(u32, u32)>) -> (u32, u32) {
    let Some(max) = max else { return size };
    if size.0 <= max.0 && size.1 <= max.1 {
        return size;
    }
    let scale = (f64::from(max.0) / f64::from(size.0)).min(f64::from(max.1) / f64::from(size.1));
    let even = |n: u32| (f64::from(n) * scale) as u32 & !1;
    (even(size.0), even(size.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_is_reduced_to_what_the_device_takes() {
        assert_eq!(fit((3840, 2160), Some((1920, 1080))), (1920, 1080));
        assert_eq!(fit((2560, 1600), Some((1920, 1080))), (1728, 1080));
        assert_eq!(fit((1280, 720), Some((1920, 1080))), (1280, 720));
        assert_eq!(fit((1280, 720), None), (1280, 720));
    }

    #[test]
    fn bad_sizes_are_rejected() {
        assert_eq!(parse_size("1920x1080"), Ok((1920, 1080)));
        for bad in ["1920", "1921x1080", "0x0", "ax2"] {
            assert!(parse_size(bad).is_err(), "{bad}");
        }
    }
}
