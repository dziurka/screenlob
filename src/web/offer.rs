// SPDX-License-Identifier: GPL-3.0-only

//! Agrees with a browser on WebRTC.

use std::io::ErrorKind;
use std::net::{IpAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::Value;
use str0m::change::SdpOffer;
use str0m::format::Codec as RtcCodec;
use str0m::media::{Mid, Pt};
use str0m::rtp::Extension;
use str0m::{Candidate, Rtc, RtcConfig};
use tracing::{info, warn};

use super::viewer::{Rtp, Sound, Viewer, Way};
use super::{Server, Through};
use crate::media::Codec;
use crate::sync::lock;

/// Where the page sends to, unless that is taken. It speaks first, so a strict firewall has to
/// let it in. The clock for AirPlay has the port before.
const PORT: u16 = 60001;

/// Waits a moment for `port`, as the page before may just be letting go of it.
fn listen(local: IpAddr, port: u16) -> Result<UdpSocket> {
    let until = Instant::now() + Duration::from_millis(300);
    loop {
        match UdpSocket::bind((local, port)) {
            Err(e) if e.kind() == ErrorKind::AddrInUse && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => {
                let other = UdpSocket::bind((local, 0))?;
                warn!(
                    "UDP port {port} is not free, so the page gets {}, which a firewall may block: {e}",
                    other.local_addr()?.port()
                );
                return Ok(other);
            }
            Ok(socket) => return Ok(socket),
        }
    }
}

impl Server {
    pub(super) fn answer(self: &Arc<Self>, offer: Value, local: IpAddr) -> Result<Value> {
        if self.settings.through == Through::Media {
            bail!("WebRTC is turned off");
        }
        let offer: SdpOffer = serde_json::from_value(offer).context("bad offer")?;
        let has = |codec| self.settings.codecs.contains(&codec);
        let mut rtc = RtcConfig::new()
            .clear_codecs()
            .enable_h264(has(Codec::H264))
            .enable_vp9(has(Codec::Vp9))
            .enable_vp8(has(Codec::Vp8))
            .enable_opus(self.settings.sound, false)
            .set_extension(12, Extension::PlayoutDelay)
            .build(Instant::now());
        // The newest page wins, and it needs the port.
        self.forget_page();
        let socket = listen(local, PORT)?;
        let address = socket.local_addr()?;
        rtc.add_local_candidate(Candidate::host(address, "udp")?);
        let answer = rtc.sdp_api().accept_offer(offer)?;
        // The page asks for one picture and maybe sound.
        let text = answer.to_sdp_string();
        let mid = |kind: &str| {
            let mid = text
                .lines()
                .skip_while(|l| !l.starts_with(kind))
                .find_map(|l| l.strip_prefix("a=mid:"))?;
            Some(Mid::from(mid.trim()))
        };
        let video = mid("m=video").context("the browser asked for no video")?;
        let (pt, codec) = self.choose(&mut rtc, video)?;
        let sound = mid("m=audio").and_then(|mid| {
            let writer = rtc.writer(mid)?;
            let pt = writer
                .payload_params()
                .find(|p| p.spec().codec == RtcCodec::Opus)?
                .pt();
            Some(Sound::new(mid, pt))
        });
        if self.settings.sound && sound.is_none() {
            warn!("this browser takes no sound over WebRTC");
        }
        let answer = serde_json::to_value(&answer)?;
        let buffer = *lock(&self.buffer);
        info!("the page takes {} over WebRTC", codec.name());
        let viewer = Arc::new(Viewer::new(
            codec,
            Way::Rtc(Box::new(Rtp {
                socket,
                address,
                buffer: Mutex::new(buffer),
                max_playout_delay: self.settings.max_playout_delay,
                mid: video,
                pt,
                sound,
                rtc: Mutex::new(rtc),
                brake: Mutex::default(),
            })),
        ));
        self.admit(&viewer);
        let server = Arc::downgrade(self);
        std::thread::spawn(move || {
            if let Err(e) = viewer.run() {
                warn!("WebRTC: {e:#}");
            }
            if let Some(server) = server.upgrade() {
                server.dismiss(&viewer);
            }
        });
        Ok(answer)
    }

    /// Picks the first of our codecs that the browser takes too.
    fn choose(&self, rtc: &mut Rtc, mid: Mid) -> Result<(Pt, Codec)> {
        let writer = rtc
            .writer(mid)
            .context("the browser takes no video over WebRTC")?;
        for &codec in &self.settings.codecs {
            let best = writer
                .payload_params()
                .filter(|p| match codec {
                    Codec::H264 => {
                        p.spec().codec == RtcCodec::H264
                            && p.spec().format.packetization_mode == Some(1)
                    }
                    Codec::Vp9 => {
                        p.spec().codec == RtcCodec::Vp9
                            && p.spec().format.profile_id.unwrap_or(0) == 0
                    }
                    Codec::Vp8 => p.spec().codec == RtcCodec::Vp8,
                    Codec::Hevc => false,
                })
                // The H.264 profile is only a label here: browsers read the real one
                // from the stream. The highest is the closest to what we encode.
                .max_by_key(|p| p.spec().format.profile_level_id);
            if let Some(params) = best {
                return Ok((params.pt(), codec));
            }
        }
        bail!("the browser takes none of our codecs over WebRTC")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_is_waited_for_but_not_for_ever() {
        let local = IpAddr::from([127, 0, 0, 1]);
        let before = UdpSocket::bind((local, 0)).unwrap();
        let port = before.local_addr().unwrap().port();
        let got = |socket: UdpSocket| socket.local_addr().unwrap().port();
        assert_ne!(got(listen(local, port).unwrap()), port);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(before);
        });
        assert_eq!(got(listen(local, port).unwrap()), port);
    }
}
