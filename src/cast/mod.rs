// SPDX-License-Identifier: GPL-3.0-only AND BSD-3-Clause

//! Google Cast: finding devices, starting their mirroring app and streaming to it.
//!
//! This uses the live mirroring protocol browsers use (app `0F5096E8`), not the
//! default media receiver, which plays files and buffers for seconds.

mod channel;
pub mod sender;
mod wire;

use std::net::{IpAddr, SocketAddr};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::{info, warn};

use crate::media::{Codec, Kind};
use channel::{Channel, Incoming};
use sender::{StreamConfig, Transport};

const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const NS_WEBRTC: &str = "urn:x-cast:com.google.cast.webrtc";
const MIRRORING_APP: &str = "0F5096E8";
/// The ID that Google gave to our own receiver app, whose page is in `receiver/`. This is the
/// only place to put it. Until Google has published the app, it starts only on devices that are
/// registered for testing.
const RECEIVER_APP: &str = "5FB39F59";
/// What the page and we say goes under this name. `receiver/receiver.js` has it too.
const NS_OURS: &str = "urn:x-cast:io.github.dziurka.screenlob";
/// DashCast, a public receiver app that opens any web page. Run by volunteers:
/// <https://github.com/madmod/dashcast>.
const PAGE_APP: &str = "84912283";
const NS_PAGE: &str = "urn:x-cast:com.madmod.dashcast";
const PLATFORM: &str = "receiver-0";
pub const DEFAULT_PORT: u16 = 8009;

const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// Long, because the TV may ask its owner to allow the connection.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(60);
/// The same for an app that the device says it does not have, unless it then shows a sign.
const DOUBTFUL_TIMEOUT: Duration = Duration::from_secs(10);

// Android TV receivers insist on these payload types whatever the codec, so Chrome
// always sends them.
const AUDIO_PAYLOAD_TYPE: u8 = 127;
const VIDEO_PAYLOAD_TYPE: u8 = 96;

#[derive(Debug, Clone)]
pub struct Device {
    /// Stays the same whatever network interface the device was seen on.
    pub id: String,
    pub name: String,
    pub model: String,
    pub addr: SocketAddr,
}

pub fn discover(wait: Duration) -> Result<Vec<Device>> {
    let daemon = mdns_sd::ServiceDaemon::new()?;
    let events = daemon.browse("_googlecast._tcp.local.")?;
    let deadline = Instant::now() + wait;
    let mut devices: Vec<Device> = Vec::new();
    while let Ok(event) = events.recv_deadline(deadline) {
        let mdns_sd::ServiceEvent::ServiceResolved(service) = event else {
            continue;
        };
        let Some(ip) = service.get_addresses_v4().into_iter().next() else {
            continue;
        };
        // Speakers take sound only.
        const PICTURE: u32 = 1;
        let abilities = service
            .get_property_val_str("ca")
            .and_then(|c| c.parse::<u32>().ok());
        if abilities.is_some_and(|a| a & PICTURE == 0) {
            continue;
        }
        let device = Device {
            id: service
                .get_property_val_str("id")
                .unwrap_or(service.get_fullname())
                .to_owned(),
            name: service
                .get_property_val_str("fn")
                .unwrap_or(service.get_fullname())
                .to_owned(),
            model: service
                .get_property_val_str("md")
                .unwrap_or_default()
                .to_owned(),
            addr: SocketAddr::new(IpAddr::V4(*ip), service.get_port()),
        };
        if !devices.iter().any(|d| d.id == device.id) {
            devices.push(device);
        }
    }
    let _ = daemon.shutdown();
    Ok(devices)
}

/// The app on the TV that opens our page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Receiver {
    /// Our own, by its ID.
    Ours(String),
    /// Only if asked for, in case ours does not work.
    DashCast,
}

impl Receiver {
    fn id(&self) -> &str {
        match self {
            Self::Ours(id) => id,
            Self::DashCast => PAGE_APP,
        }
    }

    /// Whether the TV loads the page from this computer.
    pub fn needs_server(&self) -> bool {
        *self == Self::DashCast
    }
}

/// An empty name is for the built-in one.
impl std::str::FromStr for Receiver {
    type Err = anyhow::Error;

    fn from_str(name: &str) -> Result<Self> {
        let name = if name.is_empty() { RECEIVER_APP } else { name };
        if name.eq_ignore_ascii_case("dashcast") {
            return Ok(Self::DashCast);
        }
        let is_id = name.len() == 8 && name.bytes().all(|b| b.is_ascii_alphanumeric());
        ensure!(is_id, "an app ID has 8 letters and digits, unlike {name}");
        Ok(Self::Ours(name.to_ascii_uppercase()))
    }
}

/// Google does not let the device start the app: it has no such ID, has disabled it, or has
/// not published it and the device is not registered for testing.
#[derive(Debug)]
pub struct NoSuchApp;

impl std::fmt::Display for NoSuchApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Google does not offer our receiver app to this device")
    }
}

/// Somebody at the device said no.
#[derive(Debug)]
pub struct NotAllowed;

impl std::fmt::Display for NotAllowed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the device did not allow it")
    }
}

pub struct Offer {
    pub codecs: Vec<Codec>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub max_bitrate: u32,
    pub target_delay: Duration,
    pub audio: bool,
}

/// What the receiver agreed to.
pub struct Agreed {
    pub codec: Codec,
    pub audio: bool,
    pub limits: VideoLimits,
}

#[derive(Debug, Default, PartialEq)]
pub struct VideoLimits {
    pub max_size: Option<(u32, u32)>,
    pub max_fps: Option<u32>,
    pub max_bitrate: Option<u32>,
}

pub struct Connection {
    channel: Channel,
    remote: IpAddr,
    next_request: u32,
    /// Whether the device says that it does not have the page we asked about.
    doubtful: bool,
}

impl Connection {
    pub fn open(addr: SocketAddr) -> Result<Self> {
        let channel = Channel::connect(addr)?;
        channel.open(PLATFORM)?;
        Ok(Self {
            channel,
            remote: addr.ip(),
            next_request: 1,
            doubtful: false,
        })
    }

    /// Our own address, as seen from the device.
    pub fn local_ip(&self) -> IpAddr {
        self.channel.local_addr.ip()
    }

    /// Whether the device can show a live screen, and whether it says that it can open our
    /// page. A TV may say no and still do it, so only starting the app tells for sure.
    pub fn abilities(&mut self, receiver: &Receiver) -> Result<(bool, bool)> {
        let page = receiver.id();
        let reply = self.request(json!({
            "type": "GET_APP_AVAILABILITY",
            "appId": [MIRRORING_APP, page],
        }))?;
        info!("the device says about its apps: {reply}");
        let has = |app: &str| reply["availability"][app] == "APP_AVAILABLE";
        self.doubtful = !has(page);
        Ok((has(MIRRORING_APP), has(page)))
    }

    pub fn status(&mut self) -> Result<Value> {
        self.request(json!({"type": "GET_STATUS"}))
    }

    fn request(&mut self, mut body: Value) -> Result<Value> {
        let id = self.next_request;
        self.next_request += 1;
        body["requestId"] = id.into();
        self.channel.send(PLATFORM, NS_RECEIVER, &body)?;
        self.wait(REPLY_TIMEOUT, |m| {
            Ok((m.body["requestId"] == id).then_some(m.body))
        })
        .with_context(|| format!("no reply to {}", body["type"]))
    }

    /// Waits for the first message `pick` returns something for.
    fn wait<T>(
        &self,
        timeout: Duration,
        mut pick: impl FnMut(Incoming) -> Result<Option<T>>,
    ) -> Result<T> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let message = self.channel.incoming.recv_timeout(left)?;
            if let Some(found) = pick(message)? {
                return Ok(found);
            }
        }
    }

    /// Starts the mirroring app on the device and agrees on the streams.
    pub fn start(self, offer: &Offer) -> Result<(Session, Agreed)> {
        let mut session = Session {
            app: self.launch(MIRRORING_APP)?,
            transport: None,
        };
        let agreed = session.negotiate(offer)?;
        Ok((session, agreed))
    }

    /// Makes the device open a web page. It stays open until the result is dropped.
    pub fn open_page(self, url: &str) -> Result<RunningApp> {
        let app = self.launch(PAGE_APP)?;
        // `force` replaces the app's own page. A frame inside it could not show ours,
        // because the app comes over HTTPS and ours does not.
        app.connection.channel.send(
            &app.app.transport_id,
            NS_PAGE,
            &json!({"url": url, "force": true, "reload": false, "reload_time": 0}),
        )?;
        Ok(app)
    }

    /// Starts our own receiver app. What its page says comes out of `RunningApp::check`.
    pub fn open_receiver(self, id: &str) -> Result<RunningApp> {
        self.launch(id)
    }

    fn launch(mut self, app_id: &str) -> Result<RunningApp> {
        let app = self.launch_app(app_id)?;
        Ok(RunningApp {
            connection: self,
            app,
            app_id: app_id.to_owned(),
        })
    }

    fn launch_app(&mut self, app_id: &str) -> Result<App> {
        let id = self.next_request;
        self.next_request += 1;
        self.channel.send(
            PLATFORM,
            NS_RECEIVER,
            &json!({"type": "LAUNCH", "requestId": id, "appId": app_id}),
        )?;
        let doubtful = self.doubtful && app_id != MIRRORING_APP;
        let mut timeout = if doubtful {
            DOUBTFUL_TIMEOUT
        } else {
            LAUNCH_TIMEOUT
        };
        let app = loop {
            // Nothing yet, but a sign that something is going on, such as a question to
            // the people at the device.
            let sign = self.wait(timeout, |m| {
                match message_type(&m.body) {
                    "LAUNCH_ERROR" => {
                        info!("the device says about the start: {}", m.body);
                        let error = anyhow!("the device refused to start the app: {}", m.body);
                        return Err(match m.body["reason"].as_str() {
                            Some("NOT_ALLOWED" | "CANCELLED") => error.context(NotAllowed),
                            Some("NOT_FOUND") => error.context(NoSuchApp),
                            _ if doubtful => error.context(NoSuchApp),
                            _ => error,
                        });
                    }
                    "LAUNCH_STATUS" => {
                        info!("the device says about the start: {}", m.body);
                        return Ok(Some(None));
                    }
                    _ => {}
                }
                Ok(running_app(&m.body, app_id).map(Some))
            });
            match sign {
                Ok(Some(app)) => break app,
                Ok(None) => timeout = LAUNCH_TIMEOUT,
                Err(e) if doubtful && e.is::<RecvTimeoutError>() => {
                    info!("the device says nothing about the start");
                    return Err(e.context(NoSuchApp));
                }
                Err(e) => return Err(e.context("the app did not start")),
            }
        };
        info!("the app is running on the device");
        self.channel.open(&app.transport_id)?;
        Ok(app)
    }
}

/// Somebody closed our app on the device, or started another.
#[derive(Debug)]
pub struct EndedOnTv;

impl std::fmt::Display for EndedOnTv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ended on the TV")
    }
}

/// An app we started on the device. Dropping it stops the app.
pub struct RunningApp {
    connection: Connection,
    app: App,
    app_id: String,
}

impl RunningApp {
    /// Ends the app and starts it anew.
    pub fn restart(&mut self) -> Result<()> {
        self.connection.request(json!({
            "type": "STOP",
            "sessionId": self.app.session_id,
        }))?;
        self.app = self.connection.launch_app(&self.app_id)?;
        Ok(())
    }

    /// The name that the page knows us by.
    pub fn sender(&self) -> &str {
        &self.connection.channel.source_id
    }

    /// Says something to the page of our own receiver app.
    pub fn tell(&self, body: &Value) -> Result<()> {
        let to = &self.app.transport_id;
        self.connection.channel.send(to, NS_OURS, body)
    }

    /// Returns what our own page has said since, or an error once the app is gone.
    pub fn check(&self) -> Result<Vec<Value>> {
        use std::sync::mpsc::TryRecvError;
        let mut said = Vec::new();
        loop {
            match self.connection.channel.incoming.try_recv() {
                // A page that has replaced the app's own one closes the app's connection.
                Ok(m)
                    if self.app_id != PAGE_APP
                        && m.source == self.app.transport_id
                        && message_type(&m.body) == "CLOSE" =>
                {
                    return Err(anyhow!("the device ended the session").context(EndedOnTv));
                }
                Ok(m)
                    if message_type(&m.body) == "RECEIVER_STATUS"
                        && running_app(&m.body, &self.app_id)
                            .is_none_or(|a| a.session_id != self.app.session_id) =>
                {
                    return Err(anyhow!("the device switched to something else").context(EndedOnTv));
                }
                Ok(m) if m.namespace == NS_OURS && m.source == self.app.transport_id => {
                    said.push(m.body);
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) => return Ok(said),
                Err(TryRecvError::Disconnected) => bail!("lost the connection to the device"),
            }
        }
    }
}

impl Drop for RunningApp {
    fn drop(&mut self) {
        let stop = json!({
            "type": "STOP",
            "requestId": self.connection.next_request,
            "sessionId": self.app.session_id,
        });
        if let Err(error) = self.connection.channel.send(PLATFORM, NS_RECEIVER, &stop) {
            warn!("cannot stop the app on the device: {error:#}");
        }
    }
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct App {
    session_id: String,
    transport_id: String,
}

fn message_type(body: &Value) -> &str {
    body["type"]
        .as_str()
        .or(body["responseType"].as_str())
        .unwrap_or_default()
}

fn running_app(body: &Value, app_id: &str) -> Option<App> {
    let apps = body["status"]["applications"].as_array()?;
    let app = apps.iter().find(|a| a["appId"] == app_id)?;
    serde_json::from_value(app.clone()).ok()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    udp_port: u16,
    send_indexes: Vec<usize>,
    ssrcs: Vec<u32>,
    #[serde(default)]
    constraints: Value,
}

struct Offered {
    config: StreamConfig,
    codec: Option<Codec>,
}

pub struct Session {
    app: RunningApp,
    transport: Option<std::sync::Arc<Transport>>,
}

impl Session {
    pub fn transport(&self) -> Option<std::sync::Arc<Transport>> {
        self.transport.clone()
    }

    fn negotiate(&mut self, offer: &Offer) -> Result<Agreed> {
        let (mut streams, body) = build_offer(offer);
        let seq = rand::random::<u32>() >> 1;
        let app = &self.app.app.transport_id;
        self.app.connection.channel.send(
            app,
            NS_WEBRTC,
            &json!({"type": "OFFER", "seqNum": seq, "offer": body}),
        )?;
        let answer: Answer = self
            .app
            .connection
            .wait(REPLY_TIMEOUT * 2, |m| {
                if m.namespace != NS_WEBRTC || message_type(&m.body) != "ANSWER" {
                    return Ok(None);
                }
                if m.body["result"] != "ok" {
                    bail!("the device rejected the streams: {}", m.body);
                }
                info!("device answered: {}", m.body["answer"]);
                Ok(Some(serde_json::from_value(m.body["answer"].clone())?))
            })
            .context("could not agree on the streams")?;

        let mut codec = None;
        let mut audio = false;
        let mut chosen = Vec::new();
        for (&index, &ssrc) in answer.send_indexes.iter().zip(&answer.ssrcs) {
            let position = streams
                .iter()
                .position(|(i, _)| *i == index)
                .context("the device chose a stream that was not offered")?;
            let (_, mut stream) = streams.swap_remove(position);
            stream.config.receiver_ssrc = ssrc;
            match stream.codec {
                Some(c) => codec = Some(c),
                None => audio = true,
            }
            chosen.push(stream.config);
        }
        let codec = codec.context("the device accepts none of our video codecs")?;
        self.transport = Some(std::sync::Arc::new(Transport::start(
            self.app.connection.channel.local_addr,
            SocketAddr::new(self.app.connection.remote, answer.udp_port),
            offer.target_delay,
            chosen,
        )?));
        Ok(Agreed {
            codec,
            audio,
            limits: video_limits(&answer.constraints["video"]),
        })
    }

    /// Returns an error once the device has ended the session.
    pub fn check(&self) -> Result<()> {
        self.app.check()?;
        let silence = self
            .transport
            .as_ref()
            .map_or(Duration::ZERO, |t| t.silence());
        if silence > Duration::from_secs(15) {
            bail!("the device stopped responding");
        }
        Ok(())
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn build_offer(offer: &Offer) -> (Vec<(usize, Offered)>, Value) {
    let mut streams = Vec::new();
    let mut described = Vec::new();
    let mut add = |kind: Kind, codec: Option<Codec>, clock_rate: u32, mut extra: Value| {
        let config = StreamConfig {
            kind,
            payload_type: match kind {
                Kind::Audio => AUDIO_PAYLOAD_TYPE,
                Kind::Video => VIDEO_PAYLOAD_TYPE,
            },
            // Lower SSRCs mean higher priority by convention; they must only be unique.
            sender_ssrc: rand::random_range(1..50_000) + 50_000 * described.len() as u32,
            receiver_ssrc: 0,
            clock_rate,
            aes_key: rand::random(),
            aes_iv_mask: rand::random(),
        };
        let index = described.len();
        let common = json!({
            "index": index,
            "rtpProfile": "cast",
            "rtpPayloadType": config.payload_type,
            "ssrc": config.sender_ssrc,
            "targetDelay": offer.target_delay.as_millis() as u64,
            "aesKey": hex(&config.aes_key),
            "aesIvMask": hex(&config.aes_iv_mask),
            "timeBase": format!("1/{clock_rate}"),
            "receiverRtcpEventLog": true,
            "rtpExtensions": ["adaptive_playout_delay"],
        });
        if let (Value::Object(extra), Value::Object(common)) = (&mut extra, common) {
            extra.extend(common);
        }
        described.push(extra);
        streams.push((index, Offered { config, codec }));
    };
    if offer.audio {
        add(
            Kind::Audio,
            None,
            48_000,
            json!({"type": "audio_source", "codecName": "opus", "bitRate": 128_000, "channels": 2}),
        );
    }
    for &codec in &offer.codecs {
        add(
            Kind::Video,
            Some(codec),
            90_000,
            json!({
                "type": "video_source",
                "codecName": codec.name(),
                "maxFrameRate": offer.fps.to_string(),
                "maxBitRate": offer.max_bitrate,
                "profile": codec.profile(),
                "protection": "",
                "level": "",
                "errorRecoveryMode": "castv2",
                "channels": 1,
                "resolutions": [{"width": offer.width, "height": offer.height}],
            }),
        );
    }
    (
        streams,
        json!({"castMode": "mirroring", "supportedStreams": described}),
    )
}

fn video_limits(video: &Value) -> VideoLimits {
    let number = |v: &Value| v.as_f64().map(|n| n as u32).filter(|&n| n > 0);
    let max = &video["maxDimensions"];
    VideoLimits {
        max_size: number(&max["width"]).zip(number(&max["height"])),
        max_fps: match &max["frameRate"] {
            Value::String(text) => parse_rate(text),
            other => number(other),
        },
        max_bitrate: number(&video["maxBitRate"]),
    }
}

/// Frame rates come as "60" or as a fraction such as "60000/1001".
fn parse_rate(text: &str) -> Option<u32> {
    let (num, den) = text.split_once('/').unwrap_or((text, "1"));
    let rate = num.parse::<f64>().ok()? / den.parse::<f64>().ok()?;
    (rate.is_finite() && rate >= 1.0).then_some(rate.round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receivers_by_name() {
        let parse = |s: &str| s.parse::<Receiver>();
        assert_eq!(
            parse("ab12cd34").unwrap(),
            Receiver::Ours("AB12CD34".into())
        );
        assert_eq!(parse("").unwrap(), Receiver::Ours(RECEIVER_APP.into()));
        assert_eq!(parse("DashCast").unwrap(), Receiver::DashCast);
        for bad in ["AB12", "AB12CD3!", "https://example.org"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn offer_lists_streams_in_index_order() {
        let (streams, body) = build_offer(&Offer {
            codecs: vec![Codec::H264, Codec::Hevc],
            width: 1920,
            height: 1080,
            fps: 60,
            max_bitrate: 1,
            target_delay: Duration::from_millis(120),
            audio: true,
        });
        let listed = body["supportedStreams"].as_array().unwrap();
        assert_eq!(listed.len(), 3);
        for (i, (index, stream)) in streams.iter().enumerate() {
            assert_eq!(*index, i);
            assert_eq!(listed[i]["index"], i);
            assert_eq!(listed[i]["ssrc"], stream.config.sender_ssrc);
            assert_eq!(listed[i]["targetDelay"], 120);
            assert_eq!(listed[i]["aesKey"].as_str().unwrap().len(), 32);
        }
    }

    #[test]
    fn limits_are_read_from_constraints() {
        let limits = video_limits(&json!({
            "maxDimensions": {"width": 3840, "height": 2160, "frameRate": "60000/1001"},
            "maxBitRate": 20_000_000,
        }));
        assert_eq!(limits.max_size, Some((3840, 2160)));
        assert_eq!(limits.max_fps, Some(60));
        assert_eq!(limits.max_bitrate, Some(20_000_000));
        assert_eq!(video_limits(&Value::Null), VideoLimits::default());
    }

    #[test]
    fn finds_the_mirroring_app_only() {
        let status = json!({"type": "RECEIVER_STATUS", "status": {"applications": [
            {"appId": "E8C28D3C", "sessionId": "x", "transportId": "x"},
            {"appId": MIRRORING_APP, "sessionId": "s", "transportId": "t"},
        ]}});
        assert_eq!(
            running_app(&status, MIRRORING_APP).unwrap().transport_id,
            "t"
        );
        assert!(running_app(&json!({"status": {}}), MIRRORING_APP).is_none());
    }
}
