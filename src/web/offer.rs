// SPDX-License-Identifier: GPL-3.0-only

//! Agrees with a browser on WebRTC.

use std::net::{IpAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::Instant;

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
        let socket = UdpSocket::bind((local, 0))?;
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
