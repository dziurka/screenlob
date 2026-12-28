// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Parts: Copyright (C) 2026 The RustPlay contributors

//! Agrees with the TV on a session, and keeps it going.

use std::net::{Shutdown, SocketAddr, TcpStream, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use plist::{Dictionary, Value};
use tracing::{debug, info, warn};

use super::body::{dict, port, stream_port, streams};
use super::clock::Clock;
use super::control::{Answered, Control};
use super::pairing::{self, cipher, derive, uuid};
use super::sound::{self, Sound};
use super::tv::dial;
use super::{PORT, SOUND_DELAY, Sender, Tv, appletv};

/// A connection to the TV, from set-up to the first problem.
pub struct Session {
    // Dropped in this order.
    _events: Events,
    _clock: Clock,
    control: Control,
    sender: Arc<Sender>,
    uri: String,
    id: String,
    over: Arc<AtomicBool>,
    last_feedback: Instant,
}

impl Session {
    pub fn open(tv: &Tv, sender: &Arc<Sender>) -> Result<Self> {
        let mut opening = Opening::new(tv)?;
        let over = Arc::new(AtomicBool::new(false));
        let clock = Clock::start(over.clone())?;
        let answer = opening.ask_for_session(clock.port()?)?;
        if let Some(port) = port(&answer, "timingPort") {
            clock.ask(opening.at(port))?;
        }
        let events = opening.listen(&answer, over.clone())?;

        let record = answer.get("skipRecord").and_then(Value::as_boolean) != Some(true);
        // Apple's want to know all streams first.
        if record && tv.apple.is_none() {
            opening.record();
        }
        // Sound goes first: some TVs want it that way.
        let mut sound = sender.sound_delay.and_then(|delay| {
            opening
                .ask_for_sound(delay)
                .inspect_err(|e| warn!("the sound stays on this computer: {e:#}"))
                .ok()
        });
        let (port, stream) = match opening.ask_for_picture(sender.lead()) {
            Ok(found) => found,
            Err(e) if sound.is_none() => {
                debug!("picture without sound: {e:#}");
                sound = Some(opening.ask_for_sound(SOUND_DELAY)?);
                opening.ask_for_picture(sender.lead())?
            }
            Err(e) => return Err(tv.explain(e)),
        };
        let data = TcpStream::connect_timeout(&opening.at(port), Duration::from_secs(5))
            .context("picture channel")?;
        if tv.apple.is_some() {
            if record {
                opening.record();
            }
            let sound = if sound.is_some() { "with" } else { "without" };
            info!("the receiver takes the picture, {sound} sound");
        }
        let key = cipher(&opening.picture_key(stream));
        sender.start(data, key, tv.apple.is_some(), sound)?;

        let Opening {
            mut control,
            uri,
            id,
            ..
        } = opening;
        control.set_timeout(Duration::from_secs(4));
        Ok(Self {
            _events: events,
            _clock: clock,
            control,
            sender: sender.clone(),
            uri,
            id,
            over,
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
        self.sender.stop();
        if !failed {
            self.control.set_timeout(Duration::from_secs(1));
            let session = [("Session", self.id.as_str())];
            if let Err(e) = self.control.request("TEARDOWN", &self.uri, &session, &[]) {
                debug!("{e:#}");
            }
        }
    }
}

/// The channel on which the TV tells about events, answered by a thread.
struct Events {
    stream: TcpStream,
    over: Arc<AtomicBool>,
}

impl Drop for Events {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

/// What the requests that open a session have in common.
struct Opening<'a> {
    tv: &'a Tv,
    control: Control,
    shared: [u8; 32],
    /// The keys of the control channel. The picture uses a part of them too.
    write: [u8; 32],
    read: [u8; 32],
    host: SocketAddr,
    session: u64,
    uri: String,
    id: String,
}

impl<'a> Opening<'a> {
    fn new(tv: &'a Tv) -> Result<Self> {
        let mut control = dial(tv.addr)?;
        control.apple = tv.apple;
        let shared = pairing::connect(&mut control, &tv.saved)?;
        let key = |name| derive(&shared, "Control-Salt", name);
        let write = key("Control-Write-Encryption-Key");
        let read = key("Control-Read-Encryption-Key");
        control.encrypt(&write, &read);
        control.request("GET", "/info", &[], &[])?;
        let host = SocketAddr::new(tv.addr.ip(), PORT);
        let session = number();
        Ok(Self {
            tv,
            control,
            shared,
            write,
            read,
            host,
            session,
            uri: format!("rtsp://{host}/{session}"),
            id: uuid(),
        })
    }

    /// Another port of the TV.
    fn at(&self, port: u16) -> SocketAddr {
        SocketAddr::new(self.tv.addr.ip(), port)
    }

    fn ask_for_session(&mut self, time_port: u16) -> Result<Dictionary> {
        let mac: Vec<_> = rand::random::<[u8; 5]>()
            .iter()
            .map(|b| format!(":{b:02X}"))
            .collect();
        let mac = format!("02{}", mac.concat());
        let answer = self.control.setup(
            &self.uri,
            dict(vec![
                ("deviceID", mac.clone().into()),
                ("macAddress", mac.into()),
                ("sessionUUID", self.id.clone().into()),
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
        let answer = answer.map_err(|e| self.tv.explain(e))?;
        if self.tv.apple.is_some() {
            info!("the receiver agreed to a session");
        }
        Ok(answer)
    }

    /// Sets `over` when the TV closes the channel.
    fn listen(&self, answer: &Dictionary, over: Arc<AtomicBool>) -> Result<Events> {
        let port = port(answer, "eventPort").context("the TV has no event channel")?;
        let stream = TcpStream::connect_timeout(&self.at(port), Duration::from_secs(5))
            .context("event channel")?;
        let mut channel = Control::new(stream.try_clone()?)?;
        let key = |name| derive(&self.shared, "Events-Salt", name);
        // The names are from where the TV stands, as it asks and we answer.
        channel.encrypt(
            &key("Events-Read-Encryption-Key"),
            &key("Events-Write-Encryption-Key"),
        );
        let ended = over.clone();
        std::thread::spawn(move || {
            if let Err(e) = channel.answer_events()
                && !ended.swap(true, Ordering::Relaxed)
            {
                warn!("event channel: {e:#}");
            }
        });
        Ok(Events { stream, over })
    }

    /// When the TV refuses this, the session goes on all the same.
    fn record(&mut self) {
        let headers = [
            ("Session", self.id.as_str()),
            ("Range", "npt=0-"),
            ("RTP-Info", "seq=0;rtptime=0"),
        ];
        match self.control.request("RECORD", &self.uri, &headers, &[]) {
            Err(e) if self.tv.apple.is_some() => warn!("{e:#}"),
            Err(e) => debug!("{e:#}"),
            Ok(_) => {}
        }
    }

    fn ask_for_sound(&mut self, delay: Duration) -> Result<Sound> {
        let socket = UdpSocket::bind("0.0.0.0:0")?;
        let key: [u8; 32] = rand::random();
        // Apple's want the first stream to go by the name of the session.
        let (to, connection) = match self.tv.apple {
            Some(_) => (self.uri.clone(), self.session),
            None => (format!("rtsp://{}/{}", self.host, number()), number()),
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
        let mut answer = self.ask_until_taken(&to, stream)?;
        appletv::plain_ports(&mut answer);
        let to = |name| {
            let port = stream_port(&answer, name).context("the TV does not take sound")?;
            anyhow::Ok(self.at(port))
        };
        Sound::new(socket, to("dataPort")?, to("controlPort")?, &key, delay)
    }

    /// Apple's do not agree on how to be asked for a stream of sound.
    fn ask_until_taken(&mut self, to: &str, stream: Dictionary) -> Result<Dictionary> {
        let mut ways = match self.tv.apple {
            Some(apple) => apple.sound(&stream),
            None => vec![stream],
        }
        .into_iter();
        loop {
            let way = ways.next().context("no way to ask for sound")?;
            match self.control.setup(to, streams(way)) {
                Err(e) if e.is::<Answered>() && ways.len() > 0 => {
                    info!("{e:#}; asking for sound another way");
                }
                other => return other,
            }
        }
    }

    /// Returns the port to send the picture to, and the number of the stream.
    fn ask_for_picture(&mut self, lead: Duration) -> Result<(u16, u64)> {
        let stream = number();
        let names = ["SubSu", "BePxT", "AfPxT", "BefEn", "EmEnc"]
            .map(|n| Value::Dictionary(dict(vec![("name", n.into())])));
        let answer = self.control.setup(
            &format!("rtsp://{}/{stream}", self.host),
            streams(dict(vec![
                ("type", 110u64.into()),
                ("streamConnectionID", stream.into()),
                ("latencyMs", (lead.as_millis() as u64).into()),
                ("timestampInfo", Value::Array(names.to_vec())),
                ("shk", Value::Data(self.write[..16].to_vec())),
                ("shiv", Value::Data(self.read[..16].to_vec())),
            ])),
        )?;
        let port = stream_port(&answer, "dataPort").context("the TV does not take a picture")?;
        Ok((port, stream))
    }

    fn picture_key(&self, stream: u64) -> [u8; 32] {
        derive(
            &self.shared,
            &format!("DataStream-Salt{stream}"),
            "DataStream-Output-Encryption-Key",
        )
    }
}

/// Fits a signed number as well.
fn number() -> u64 {
    rand::random::<u64>() >> 1
}
