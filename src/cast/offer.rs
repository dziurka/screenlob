// SPDX-License-Identifier: GPL-3.0-only AND BSD-3-Clause

//! What we offer to stream, and what the device answers.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::sender::StreamConfig;
use crate::hex;
use crate::media::{Codec, Kind};

// Android TV receivers insist on these payload types whatever the codec, so Chrome
// always sends them.
const AUDIO_PAYLOAD_TYPE: u8 = 127;
const VIDEO_PAYLOAD_TYPE: u8 = 96;

pub struct Offer {
    pub codecs: Vec<Codec>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub max_bitrate: u32,
    pub target_delay: Duration,
    pub audio: bool,
}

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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub udp_port: u16,
    pub send_indexes: Vec<usize>,
    pub ssrcs: Vec<u32>,
    #[serde(default)]
    pub constraints: Value,
}

pub struct Offered {
    pub config: StreamConfig,
    pub codec: Option<Codec>,
}

pub fn build_offer(offer: &Offer) -> (Vec<(usize, Offered)>, Value) {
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
            "aesKey": hex::encode(&config.aes_key),
            "aesIvMask": hex::encode(&config.aes_iv_mask),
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

pub fn video_limits(video: &Value) -> VideoLimits {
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
}
