// SPDX-License-Identifier: GPL-3.0-only AND MIT

//! Sends the screen to an AirPlay 2 TV. It shows each picture at the time written on it, on
//! our clock, so the delay is ours to choose. Formats follow
//! [omarchy-airplay](https://github.com/jonspinks/omarchy-airplay).

#[cfg(feature = "appletv")]
mod appletv;
#[cfg(not(feature = "appletv"))]
#[path = "no_appletv.rs"]
mod appletv;
mod control;
mod pairing;
mod sound;
mod sps;

use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream, UdpSocket};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use aws_lc_rs::aead::{Aad, LessSafeKey};
use plist::{Dictionary, Value};
use tracing::{debug, info, warn};

use crate::media::{EncodedFrame, FrameSink, Kind, SoundFormat, nal_kind, nal_units, now_ns};
use appletv::AppleTv;
use control::{Answered, Control};
use pairing::{Credentials, cipher, derive};

pub use pairing::{Refused, Stranger};

const PORT: u16 = 7000;
const HEADER: usize = 128;
/// From capture to being heard. Less than this breaks up over wifi, others found.
pub const SOUND_DELAY: Duration = Duration::from_millis(200);
/// A picture that the TV has not taken after this long means the network is behind.
const BEHIND: Duration = Duration::from_millis(50);
/// After this long the TV will not take it any more. That happened on an S90F.
const STUCK: Duration = Duration::from_millis(2500);

/// A bit of `features`: the TV can protect what it gets with Apple's FairPlay.
const FAIRPLAY: u32 = 14;

fn has(features: u64, bit: u32) -> bool {
    features >> bit & 1 == 1
}

/// The TV needs something that is not there, so trying again does not help.
#[derive(Debug)]
pub struct Unsupported(&'static str);

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "this receiver is not supported: {}", self.0)
    }
}

impl std::error::Error for Unsupported {}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone)]
pub struct Device {
    /// Stays the same when the address changes.
    pub id: String,
    pub name: String,
    pub model: String,
    /// The version of what runs on it.
    pub software: String,
    pub addr: SocketAddr,
}

pub fn discover(wait: Duration) -> Result<Vec<Device>> {
    let daemon = mdns_sd::ServiceDaemon::new()?;
    let events = daemon.browse("_airplay._tcp.local.")?;
    let deadline = Instant::now() + wait;
    let mut devices: Vec<Device> = Vec::new();
    while let Ok(event) = events.recv_deadline(deadline) {
        let mdns_sd::ServiceEvent::ServiceResolved(service) = event else {
            continue;
        };
        let Some(ip) = service.get_addresses_v4().into_iter().next() else {
            continue;
        };
        let name = service.get_fullname();
        // Speakers take sound only.
        const SCREEN: u64 = 1 << 7;
        let features = service
            .get_property_val_str("features")
            .and_then(|f| f.split(',').next()?.strip_prefix("0x"))
            .and_then(|f| u64::from_str_radix(f, 16).ok());
        if features.is_some_and(|f| f & SCREEN == 0) {
            continue;
        }
        let device = Device {
            id: service
                .get_property_val_str("deviceid")
                .unwrap_or(name)
                .to_owned(),
            name: name.split("._airplay.").next().unwrap_or(name).to_owned(),
            model: service
                .get_property_val_str("model")
                .unwrap_or_default()
                .to_owned(),
            // TVs by others give the firmware, those by Apple the system.
            software: service
                .get_property_val_str("fv")
                .or(service.get_property_val_str("osvers"))
                .unwrap_or_default()
                .to_owned(),
            addr: SocketAddr::new(IpAddr::V4(*ip), service.get_port()),
        };
        if !devices.iter().any(|d| d.name == device.name) {
            devices.push(device);
        }
    }
    let _ = daemon.shutdown();
    Ok(devices)
}

/// Takes part of a name, or an address.
pub fn find(device: &str) -> Result<SocketAddr> {
    if let Ok(addr) = device.parse::<SocketAddr>() {
        return Ok(addr);
    }
    if let Ok(ip) = device.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, PORT));
    }
    let wanted = device.to_lowercase();
    let found = discover(Duration::from_secs(3))?;
    let mut matching = found
        .iter()
        .filter(|d| d.name.to_lowercase().contains(&wanted));
    let first = matching
        .next()
        .with_context(|| format!("no AirPlay device called \"{device}\" on this network"))?;
    if matching.next().is_some() {
        bail!("more than one device matches \"{device}\"; use its full name or address");
    }
    info!("found {} at {}", first.name, first.addr);
    Ok(first.addr)
}

fn dial(addr: SocketAddr) -> Result<Control> {
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .context("cannot connect to the TV")?;
    Control::new(stream)
}

fn path() -> Result<PathBuf> {
    Ok(crate::capture::state_dir()
        .context("no home directory")?
        .join("airplay.json"))
}

fn paired() -> Result<BTreeMap<String, Credentials>> {
    match std::fs::read(path()?) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .with_context(|| format!("{} is damaged", path().unwrap_or_default().display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.into()),
    }
}

/// Whether we have paired with this TV before.
pub fn is_paired(id: &str, addr: SocketAddr) -> bool {
    let ip = addr.ip().to_string();
    paired().is_ok_and(|all| all.keys().any(|k| k.eq_ignore_ascii_case(id) || *k == ip))
}

/// A TV we are paired with.
pub struct Tv {
    addr: SocketAddr,
    saved: Credentials,
    apple: Option<AppleTv>,
    features: u64,
}

impl Tv {
    /// Pairs if that has not been done yet. `pin` is called when the TV shows a PIN.
    pub fn new(
        addr: SocketAddr,
        again: bool,
        pin: impl FnOnce() -> Result<String>,
    ) -> Result<Self> {
        let mut control = dial(addr)?;
        // Addresses change, so remember the TV by its own number if it tells.
        let about = control
            .request("GET", "/info", &[], &[])
            .and_then(|body| control::dictionary(&body))
            .inspect_err(|e| debug!("the TV tells nothing about itself: {e:#}"))
            .unwrap_or_default();
        let id = about
            .get("deviceID")
            .and_then(Value::as_string)
            .map_or_else(|| addr.ip().to_string(), str::to_owned);
        let features = about.get("features").map_or(0, |f| {
            f.as_unsigned_integer()
                .or_else(|| f.as_signed_integer().map(i64::cast_unsigned))
                .unwrap_or_default()
        });
        let apple = AppleTv::new(&about, features)?;
        let mut all = paired()?;
        if !again && let Some(saved) = all.get(&id) {
            return Ok(Self {
                addr,
                saved: saved.clone(),
                apple,
                features,
            });
        }
        let mut control = dial(addr)?;
        control.apple = apple;
        let saved = pairing::pair(&mut control, pin)?;
        info!("paired with the TV");
        all.insert(id, saved.clone());
        crate::capture::save_secret(&path()?, &serde_json::to_vec_pretty(&all)?)?;
        Ok(Self {
            addr,
            saved,
            apple,
            features,
        })
    }
}

impl Tv {
    /// Tells in the log what may be behind it when the TV turns a session down.
    fn explain(&self, error: anyhow::Error) -> anyhow::Error {
        if !error.is::<Answered>() || !has(self.features, FAIRPLAY) {
            return error;
        }
        warn!("{error:#}; the TV knows FairPlay and may demand it, which is not there");
        match self.apple {
            Some(_) => error.context(Unsupported("it may demand FairPlay")),
            None => error,
        }
    }
}

fn dict(entries: Vec<(&str, Value)>) -> Dictionary {
    entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
}

fn streams(stream: Dictionary) -> Dictionary {
    let list = Value::Array(vec![Value::Dictionary(stream)]);
    dict(vec![("streams", list)])
}

fn port(answer: &Dictionary, name: &str) -> Option<u16> {
    let value = answer.get(name)?;
    let port = value
        .as_unsigned_integer()
        .or_else(|| value.as_signed_integer()?.try_into().ok())?;
    u16::try_from(port).ok().filter(|p| *p != 0)
}

fn stream_port(answer: &Dictionary, name: &str) -> Option<u16> {
    let streams = answer.get("streams").and_then(Value::as_array)?;
    streams
        .iter()
        .filter_map(Value::as_dictionary)
        .find_map(|s| port(s, name))
}

/// Seconds from the start of NTP's time to that of ours.
const SINCE_1900: u64 = 2_208_988_800;

/// Time as NTP writes it: seconds and their fraction, 32 bits each.
fn ntp(ns: u64) -> u64 {
    let fraction = ((ns % 1_000_000_000) << 32) / 1_000_000_000;
    (ns / 1_000_000_000 + SINCE_1900) << 32 | fraction
}

/// Tells the TV what time it is here.
fn time_reply(request: &[u8], now: u64) -> Option<[u8; 32]> {
    let mut reply: [u8; 32] = request.get(..32)?.try_into().ok()?;
    if reply[..2] != [0x80, 0xd2] {
        return None;
    }
    reply[1] = 0xd3;
    reply.copy_within(24..32, 8);
    reply[16..24].copy_from_slice(&ntp(now).to_be_bytes());
    reply[24..32].copy_from_slice(&ntp(now).to_be_bytes());
    Some(reply)
}

/// A connection to the TV, from set-up to the first problem.
pub struct Session {
    control: Control,
    sender: Arc<Sender>,
    uri: String,
    id: String,
    over: Arc<AtomicBool>,
    events: TcpStream,
    clock: Arc<UdpSocket>,
    last_feedback: Instant,
}

impl Session {
    pub fn open(tv: &Tv, sender: &Arc<Sender>) -> Result<Self> {
        let mut control = dial(tv.addr)?;
        control.apple = tv.apple;
        let shared = pairing::connect(&mut control, &tv.saved)?;
        let keys = |name| derive(&shared, "Control-Salt", name);
        let write = keys("Control-Write-Encryption-Key");
        let read = keys("Control-Read-Encryption-Key");
        control.encrypt(
            &shared,
            "Control-Salt",
            "Control-Write-Encryption-Key",
            "Control-Read-Encryption-Key",
        );
        control.request("GET", "/info", &[], &[])?;

        // Known to get through on this port; any other will do as well.
        let clock =
            UdpSocket::bind(("0.0.0.0", 60000)).or_else(|_| UdpSocket::bind("0.0.0.0:0"))?;
        let clock = Arc::new(clock);
        let over = Arc::new(AtomicBool::new(false));
        tell_time(clock.clone(), over.clone());

        let number = || rand::random::<u64>() >> 1;
        let host = SocketAddr::new(tv.addr.ip(), PORT);
        let session = number();
        let uri = format!("rtsp://{host}/{session}");
        let id = uuid();
        let mac: Vec<_> = rand::random::<[u8; 5]>()
            .iter()
            .map(|b| format!(":{b:02X}"))
            .collect();
        let mac = format!("02{}", mac.concat());
        let time_port = clock.local_addr()?.port();
        let answer = control.setup(
            &uri,
            dict(vec![
                ("deviceID", mac.clone().into()),
                ("macAddress", mac.into()),
                ("sessionUUID", id.clone().into()),
                ("sourceVersion", "980.71.1".into()),
                ("isScreenMirroringSession", true.into()),
                ("timingProtocol", "NTP".into()),
                ("timingPort", u64::from(time_port).into()),
                ("osBuildVersion", "13F69".into()),
                ("model", "Linux".into()),
                ("name", crate::NAME.into()),
                ("updateSessionRequest", false.into()),
                ("combinedGetInfoWithControlSetup", true.into()),
            ]),
        );
        // From here on, leaving early has to stop the clock.
        let guard = Guard(over.clone());
        let answer = answer.map_err(|e| tv.explain(e))?;
        if tv.apple.is_some() {
            info!("the receiver agreed to a session");
        }
        if let Some(port) = port(&answer, "timingPort") {
            let mut ask = [0; 32];
            ask[..2].copy_from_slice(&[0x80, 0xd2]);
            for n in 1..=3u8 {
                ask[3] = n;
                ask[24..].copy_from_slice(&ntp(now_ns()).to_be_bytes());
                clock.send_to(&ask, (tv.addr.ip(), port))?;
            }
        }
        let events = port(&answer, "eventPort").context("the TV has no event channel")?;
        let events = TcpStream::connect_timeout(
            &SocketAddr::new(tv.addr.ip(), events),
            Duration::from_secs(5),
        )
        .context("event channel")?;
        let mut channel = Control::new(events.try_clone()?)?;
        channel.encrypt(
            &shared,
            "Events-Salt",
            "Events-Read-Encryption-Key",
            "Events-Write-Encryption-Key",
        );
        let ended = over.clone();
        std::thread::spawn(move || {
            if let Err(e) = channel.answer_events()
                && !ended.swap(true, Ordering::Relaxed)
            {
                warn!("event channel: {e:#}");
            }
        });
        let skip = answer.get("skipRecord").and_then(Value::as_boolean);
        let record = |control: &mut Control| {
            if skip == Some(true) {
                return;
            }
            let headers = [
                ("Session", id.as_str()),
                ("Range", "npt=0-"),
                ("RTP-Info", "seq=0;rtptime=0"),
            ];
            match control.request("RECORD", &uri, &headers, &[]) {
                Err(e) if tv.apple.is_some() => warn!("{e:#}"),
                Err(e) => debug!("{e:#}"),
                Ok(_) => {}
            }
        };
        // Apple's want to know all streams first.
        if tv.apple.is_none() {
            record(&mut control);
        }

        let video = |control: &mut Control| -> Result<(u16, u64)> {
            let stream = number();
            let names = ["SubSu", "BePxT", "AfPxT", "BefEn", "EmEnc"]
                .map(|n| Value::Dictionary(dict(vec![("name", n.into())])));
            let answer = control.setup(
                &format!("rtsp://{host}/{stream}"),
                streams(dict(vec![
                    ("type", 110u64.into()),
                    ("streamConnectionID", stream.into()),
                    ("latencyMs", (sender.lead.as_millis() as u64).into()),
                    ("timestampInfo", Value::Array(names.to_vec())),
                    ("shk", Value::Data(write[..16].to_vec())),
                    ("shiv", Value::Data(read[..16].to_vec())),
                ])),
            )?;
            let port =
                stream_port(&answer, "dataPort").context("the TV does not take a picture")?;
            Ok((port, stream))
        };
        let audio = |control: &mut Control, delay: Duration| -> Result<sound::Sound> {
            let socket = UdpSocket::bind("0.0.0.0:0")?;
            let key: [u8; 32] = rand::random();
            // Apple's want the first stream to go by the name of the session.
            let (to, connection) = match tv.apple {
                Some(_) => (uri.clone(), session),
                None => (format!("rtsp://{host}/{}", number()), number()),
            };
            let stream = dict(vec![
                ("type", 96u64.into()),
                ("streamConnectionID", connection.into()),
                ("ct", 2u64.into()),
                ("spf", (sound::FRAME as u64).into()),
                ("sr", u64::from(sound::RATE).into()),
                ("audioFormat", 0x40000u64.into()),
                ("audioMode", "default".into()),
                ("usingScreen", true.into()),
                ("latencyMin", 0u64.into()),
                ("latencyMax", u64::from(sound::samples(delay)).into()),
                ("controlPort", u64::from(socket.local_addr()?.port()).into()),
                ("shk", Value::Data(key.to_vec())),
            ]);
            let mut ways = tv
                .apple
                .map_or_else(|| vec![stream.clone()], |a| a.sound(&stream))
                .into_iter();
            let mut answer = loop {
                let way = ways.next().context("no way to ask for sound")?;
                match control.setup(&to, streams(way)) {
                    Err(e) if e.is::<Answered>() && ways.len() > 0 => {
                        info!("{e:#}; asking for sound another way");
                    }
                    other => break other?,
                }
            };
            appletv::plain_ports(&mut answer);
            let to = |name| {
                let found = stream_port(&answer, name).context("the TV does not take sound")?;
                anyhow::Ok(SocketAddr::new(tv.addr.ip(), found))
            };
            let (data, control) = (to("dataPort")?, to("controlPort")?);
            sound::Sound::new(socket, data, control, &key, delay)
        };
        // Sound goes first: some TVs want it that way.
        let mut sound = sender.sound_delay.and_then(|delay| {
            audio(&mut control, delay)
                .inspect_err(|e| warn!("the sound stays on this computer: {e:#}"))
                .ok()
        });
        let (port, stream) = match video(&mut control) {
            Ok(found) => found,
            Err(e) if sound.is_none() => {
                debug!("picture without sound: {e:#}");
                sound = Some(audio(&mut control, Duration::from_millis(200))?);
                video(&mut control)?
            }
            Err(e) => return Err(tv.explain(e)),
        };
        let data = TcpStream::connect_timeout(
            &SocketAddr::new(tv.addr.ip(), port),
            Duration::from_secs(5),
        )
        .context("picture channel")?;
        data.set_nodelay(true)?;
        data.set_write_timeout(Some(STUCK))?;
        let key = derive(
            &shared,
            &format!("DataStream-Salt{stream}"),
            "DataStream-Output-Encryption-Key",
        );
        if tv.apple.is_some() {
            record(&mut control);
            let sound = if sound.is_some() { "with" } else { "without" };
            info!("the receiver takes the picture, {sound} sound");
        }
        *lock(&sender.stream) = Some(Stream::new(data, cipher(&key), tv.apple.is_some()));
        *lock(&sender.sound) = sound.filter(|_| sender.sound_delay.is_some());
        control.set_timeout(Duration::from_secs(4));
        std::mem::forget(guard);
        Ok(Self {
            control,
            sender: sender.clone(),
            uri,
            id,
            over,
            events,
            clock,
            last_feedback: Instant::now(),
        })
    }

    /// Call often. Returns what went wrong, if anything did.
    pub fn check(&mut self) -> Result<()> {
        ensure!(
            !self.over.load(Ordering::Relaxed),
            "the TV ended the session"
        );
        self.sender.check()?;
        if self.last_feedback.elapsed() > Duration::from_secs(2) {
            self.last_feedback = Instant::now();
            self.control.request("POST", "/feedback", &[], &[])?;
            self.sender.keep_alive()?;
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let failed = self.over.swap(true, Ordering::Relaxed);
        *lock(&self.sender.stream) = None;
        *lock(&self.sender.sound) = None;
        if !failed {
            self.control.set_timeout(Duration::from_secs(1));
            let session = [("Session", self.id.as_str())];
            if let Err(e) = self.control.request("TEARDOWN", &self.uri, &session, &[]) {
                debug!("{e:#}");
            }
        }
        let _ = self.events.shutdown(Shutdown::Both);
        // Wait for the clock thread to let go of its port, so the next session gets it.
        let until = Instant::now() + Duration::from_secs(1);
        while Arc::strong_count(&self.clock) > 1 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Stops the threads of a session that did not get to start.
struct Guard(Arc<AtomicBool>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn uuid() -> String {
    let mut id = crate::moonlight::hex(&rand::random::<[u8; 16]>()).to_uppercase();
    for at in [20, 16, 12, 8] {
        id.insert(at, '-');
    }
    id
}

fn tell_time(socket: Arc<UdpSocket>, over: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let _ = socket.set_read_timeout(Some(Duration::from_millis(200)));
        let mut buffer = [0; 256];
        while !over.load(Ordering::Relaxed) {
            if let Ok((n, from)) = socket.recv_from(&mut buffer)
                && let Some(reply) = time_reply(&buffer[..n], now_ns())
            {
                debug!("told {from} the time");
                let _ = socket.send_to(&reply, from);
            }
        }
    });
}

#[derive(Default)]
pub struct Stats {
    pub frames: u32,
    pub key_frames: u32,
    pub bytes: usize,
    /// Capture to encoded, in microseconds.
    pub encode_us: Vec<u32>,
    /// Encoded to handed over to the network, in microseconds.
    pub send_us: Vec<u32>,
    /// Pictures that left after the time they should be shown at.
    pub late: u32,
}

/// Gets the pictures from the encoder, whether there is a session or not.
pub struct Sender {
    /// From capture to being shown.
    lead: Duration,
    size: (u32, u32),
    /// From capture to being heard, if there is to be any sound.
    sound_delay: Option<Duration>,
    stream: Mutex<Option<Stream>>,
    sound: Mutex<Option<sound::Sound>>,
    failed: Mutex<Option<anyhow::Error>>,
    stats: Mutex<Stats>,
}

struct Stream {
    socket: TcpStream,
    key: LessSafeKey,
    /// Pictures carry the plain time of our clock, as from Apple's own devices.
    plain_time: bool,
    frames: u64,
    last_time: u64,
    parameters: Option<(Vec<u8>, Vec<u8>)>,
    written: u64,
    /// For each picture that the TV has not taken yet, `written` after it and when.
    unread: VecDeque<(u64, Instant)>,
}

impl Stream {
    fn new(socket: TcpStream, key: LessSafeKey, plain_time: bool) -> Self {
        Self {
            socket,
            key,
            plain_time,
            frames: 0,
            last_time: 0,
            parameters: None,
            written: 0,
            unread: VecDeque::new(),
        }
    }

    fn write(&mut self, packet: &[u8]) -> Result<()> {
        self.socket
            .write_all(packet)
            .context("the TV does not take the picture")?;
        self.written += packet.len() as u64;
        self.unread.push_back((self.written, Instant::now()));
        Ok(())
    }

    /// How long the oldest picture has been waiting for the TV to take it.
    fn waiting(&mut self) -> Duration {
        let mut queued: libc::c_int = 0;
        // SAFETY: the socket is open, and TIOCOUTQ writes one int.
        unsafe { libc::ioctl(self.socket.as_raw_fd(), libc::TIOCOUTQ, &mut queued) };
        let taken = self.written - u64::try_from(queued).unwrap_or(0).min(self.written);
        while self.unread.front().is_some_and(|(end, _)| *end <= taken) {
            self.unread.pop_front();
        }
        self.unread
            .front()
            .map_or(Duration::ZERO, |u| u.1.elapsed())
    }

    fn send(&mut self, frame: &EncodedFrame, lead: Duration, size: (u32, u32)) -> Result<bool> {
        let find = |kind| {
            nal_units(&frame.data)
                .find(|u| nal_kind(u) == kind)
                .map(<[u8]>::to_vec)
        };
        let mut time = ntp(frame.captured + lead.as_nanos() as u64);
        if self.plain_time {
            time -= SINCE_1900 << 32;
        }
        let time = time.max(self.last_time + 1);
        if let (Some(sps), Some(pps)) = (find(7), find(8)) {
            let new = Some((sps::full_range(&sps), pps));
            if self.parameters != new {
                self.parameters = new;
                let packet = self.parameters_packet(time, size)?;
                self.write(&packet)?;
            }
        }
        if self.parameters.is_none() {
            return Ok(false);
        }
        let mut body = Vec::with_capacity(frame.data.len() + 32);
        for unit in nal_units(&frame.data).filter(|u| matches!(nal_kind(u), 1 | 5)) {
            body.extend((unit.len() as u32).to_be_bytes());
            body.extend(unit);
        }
        ensure!(!body.is_empty(), "the encoder made an empty picture");
        self.last_time = time;
        let mut packet = vec![0; HEADER];
        packet[..4].copy_from_slice(&(body.len() as u32 + 16).to_le_bytes());
        packet[5] = if frame.key_frame { 0x10 } else { 0 };
        packet[8..16].copy_from_slice(&time.to_le_bytes());
        self.key.seal_in_place_append_tag(
            control::counter(self.frames),
            Aad::from(&packet),
            &mut body,
        )?;
        self.frames += 1;
        packet.extend(body);
        self.write(&packet)?;
        Ok(true)
    }

    fn parameters_packet(&self, time: u64, size: (u32, u32)) -> Result<Vec<u8>> {
        let (sps, pps) = self.parameters.as_ref().context("no parameters")?;
        ensure!(sps.len() >= 4, "bad parameters");
        let mut body = vec![1, sps[1], sps[2], sps[3], 0xff, 0xe1];
        body.extend((sps.len() as u16).to_be_bytes());
        body.extend(sps);
        body.push(1);
        body.extend((pps.len() as u16).to_be_bytes());
        body.extend(pps);
        // Apple's devices send this too.
        body.extend([2, 0, 0, 0]);
        let mut packet = vec![0; HEADER];
        packet[..4].copy_from_slice(&(body.len() as u32).to_le_bytes());
        packet[4..8].copy_from_slice(&[1, 0, 0x16, 1]);
        packet[8..16].copy_from_slice(&time.to_le_bytes());
        for at in [16, 40, 56] {
            packet[at..at + 4].copy_from_slice(&(size.0 as f32).to_le_bytes());
            packet[at + 4..at + 8].copy_from_slice(&(size.1 as f32).to_le_bytes());
        }
        packet.extend(body);
        Ok(packet)
    }
}

impl Sender {
    /// `lead` can end up longer, if this TV needs that.
    pub fn new(
        tv: &Tv,
        lead: Duration,
        size: (u32, u32),
        sound_delay: Option<Duration>,
    ) -> Arc<Self> {
        Arc::new(Self {
            lead: tv.apple.map_or(lead, |a| a.lead(lead)),
            size,
            sound_delay,
            stream: Mutex::new(None),
            sound: Mutex::new(None),
            failed: Mutex::new(None),
            stats: Mutex::default(),
        })
    }

    /// Whether the TV agreed to play sound.
    pub fn has_sound(&self) -> bool {
        lock(&self.sound).is_some()
    }

    pub fn take_stats(&self) -> Stats {
        std::mem::take(&mut *lock(&self.stats))
    }

    fn check(&self) -> Result<()> {
        if let Some(e) = lock(&self.failed).take() {
            return Err(e);
        }
        if let Some(stream) = &mut *lock(&self.stream) {
            ensure!(
                stream.waiting() < STUCK,
                "the TV stopped taking the picture"
            );
        }
        Ok(())
    }

    fn keep_alive(&self) -> Result<()> {
        if let Some(stream) = &mut *lock(&self.stream)
            && stream.waiting() < BEHIND
        {
            let mut packet = [0; HEADER];
            packet[4] = 2;
            packet[6] = 0x1e;
            stream.write(&packet)?;
        }
        Ok(())
    }
}

impl FrameSink for Sender {
    fn push(&self, frame: EncodedFrame) {
        if frame.kind == Kind::Audio {
            if let Some(sound) = &mut *lock(&self.sound) {
                sound.push(&frame.data, frame.captured);
            }
            return;
        }
        let encoded = now_ns();
        let mut stream = lock(&self.stream);
        let Some(open) = &mut *stream else { return };
        match open.send(&frame, self.lead, self.size) {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                *stream = None;
                *lock(&self.failed) = Some(e);
                return;
            }
        }
        let sent = now_ns();
        let mut stats = lock(&self.stats);
        stats.frames += 1;
        stats.key_frames += u32::from(frame.key_frame);
        stats.bytes += frame.data.len();
        let us = |from: u64, to: u64| (to.saturating_sub(from) / 1000) as u32;
        stats.encode_us.push(us(frame.captured, encoded));
        stats.send_us.push(us(encoded, sent));
        stats.late += u32::from(sent > frame.captured + self.lead.as_nanos() as u64);
    }

    fn congested(&self) -> bool {
        lock(&self.stream)
            .as_mut()
            // With a longer lead, the TV still has pictures to show.
            .is_none_or(|s| s.waiting() > BEHIND.max(self.lead * 2 / 3))
    }

    fn needs_key_frame(&self) -> bool {
        lock(&self.stream)
            .as_ref()
            .is_some_and(|s| s.parameters.is_none())
    }

    fn sound_format(&self) -> SoundFormat {
        SoundFormat::Pcm
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntp_keeps_the_fraction() {
        assert_eq!(ntp(1_500_000_000), (2_208_988_801 << 32) | 1 << 31);
    }

    #[test]
    fn time_is_told_only_to_who_asks() {
        let mut ask = [0; 32];
        ask[..4].copy_from_slice(&[0x80, 0xd2, 0, 7]);
        ask[24..].copy_from_slice(&[5; 8]);
        let reply = time_reply(&ask, 1_000_000_000).unwrap();
        assert_eq!(reply[..4], [0x80, 0xd3, 0, 7]);
        assert_eq!(reply[8..16], [5; 8]);
        assert_eq!(reply[24..], ntp(1_000_000_000).to_be_bytes());
        ask[1] = 0xd3;
        assert!(time_reply(&ask, 0).is_none());
        assert!(time_reply(&ask[..20], 0).is_none());
    }
}
