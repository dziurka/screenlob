// SPDX-License-Identifier: GPL-3.0-only
// Parts: Copyright (C) 2026 The RustPlay contributors

//! What Apple's own receivers want done another way than TVs by others. Message formats
//! follow [RustPlay](https://github.com/alvarilloo/rustplay), GPL-3.0-or-later.
//!
//! There is no FairPlay here, so receivers that ask for it are turned down with
//! [`Unsupported`]. `no_appletv.rs` takes the place of this file in a build without it.

use std::time::Duration;

use anyhow::{Result, bail};
use plist::{Dictionary, Value};
use tracing::info;

use super::body::dict;
use super::{FAIRPLAY, Unsupported, has};

/// Any of these stands for pairing as HomeKit does it, after which no FairPlay is needed.
const HOMEKIT: [u32; 4] = [38, 43, 46, 48];
/// The ports of a stream are told by connection.
const BY_CONNECTION: u32 = 59;
/// Less may be too short for a picture to get there and be decoded.
const LEAD: Duration = Duration::from_millis(75);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppleTv {
    by_connection: bool,
}

impl AppleTv {
    /// `info` is what the receiver tells about itself. Nothing if it is not by Apple.
    pub fn new(info: &Dictionary, features: u64) -> Result<Option<Self>> {
        let text = |name| info.get(name).and_then(Value::as_string).unwrap_or("?");
        let model = text("model");
        // Macs can receive as well, and do it the same way.
        if !model.starts_with("AppleTV") && !model.contains("Mac") {
            return Ok(None);
        }
        let status = info.get("statusFlags").and_then(Value::as_unsigned_integer);
        info!(
            "Apple receiver: {model}, version {}, features {features:#x}, status {:#x}",
            text("sourceVersion"),
            status.unwrap_or_default(),
        );
        if features != 0 && !HOMEKIT.iter().any(|bit| has(features, *bit)) {
            bail!(Unsupported(match has(features, FAIRPLAY) {
                true => "it demands FairPlay, as it has no HomeKit pairing",
                false => "it has no HomeKit pairing",
            }));
        }
        Ok(Some(Self {
            by_connection: has(features, BY_CONNECTION),
        }))
    }

    pub fn lead(self, wanted: Duration) -> Duration {
        wanted.max(LEAD)
    }

    /// Who we are, for requests about pairing.
    pub fn headers(self, path: &str, id: &str) -> Vec<(&'static str, String)> {
        let mut headers = vec![
            ("X-Apple-Client-Name", crate::NAME.to_owned()),
            ("X-Apple-Client-ID", id.to_owned()),
        ];
        if path == "/pair-verify" {
            headers.push(("X-Apple-PD", "1".to_owned()));
        }
        headers
    }

    /// The ways to ask for sound, the likely one first. `stream` is what other TVs want.
    pub fn sound(self, stream: &Dictionary) -> Vec<Dictionary> {
        let mut plain = stream.clone();
        plain.insert(
            "redundantAudio".into(),
            (super::sound::REPEAT as u64).into(),
        );
        let mut by_connection = plain.clone();
        let port = by_connection.remove("controlPort").unwrap_or(0u64.into());
        let one = |name, value| Value::Dictionary(dict(vec![(name, value)]));
        by_connection.extend(dict(vec![
            ("isMedia", false.into()),
            ("supportsDynamicStreamID", true.into()),
            (
                "streamConnections",
                Value::Dictionary(dict(vec![
                    (
                        "streamConnectionTypeRTP",
                        one("streamConnectionKeyUseStreamEncryptionKey", true.into()),
                    ),
                    (
                        "streamConnectionTypeRTCP",
                        one("streamConnectionKeyPort", port),
                    ),
                ])),
            ),
        ]));
        match self.by_connection {
            true => vec![by_connection, plain],
            false => vec![plain, by_connection],
        }
    }
}

/// Puts ports that are told by connection where other TVs have them.
pub fn plain_ports(answer: &mut Dictionary) {
    let streams = answer.get_mut("streams").and_then(Value::as_array_mut);
    for stream in streams
        .into_iter()
        .flatten()
        .filter_map(Value::as_dictionary_mut)
    {
        let port = |stream: &Dictionary, kind| {
            let connections = stream.get("streamConnections")?.as_dictionary()?;
            let connection = connections.get(kind)?.as_dictionary()?;
            connection.get("streamConnectionKeyPort").cloned()
        };
        for (kind, name) in [
            ("streamConnectionTypeRTP", "dataPort"),
            ("streamConnectionTypeRTCP", "controlPort"),
        ] {
            if let Some(port) = port(stream, kind) {
                stream.insert(name.into(), port);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::airplay::body::{stream_port, streams};

    fn about(model: &str) -> Dictionary {
        dict(vec![("model", model.into())])
    }

    #[test]
    fn only_apple_is_treated_as_apple() {
        let homekit = 1 << 38 | 1 << FAIRPLAY;
        assert_eq!(AppleTv::new(&about("S90F"), homekit).unwrap(), None);
        assert_eq!(AppleTv::new(&about("S90F"), 1 << FAIRPLAY).unwrap(), None);
        assert!(
            AppleTv::new(&about("AppleTV14,1"), homekit)
                .unwrap()
                .is_some()
        );
        let old = AppleTv::new(&about("AppleTV3,2"), 1 << FAIRPLAY).unwrap_err();
        assert!(old.is::<Unsupported>() && old.to_string().contains("FairPlay"));
    }

    #[test]
    fn ports_by_connection_are_found() {
        let stream = dict(vec![("controlPort", 5u64.into()), ("ct", 2u64.into())]);
        let apple = AppleTv {
            by_connection: true,
        };
        let asks = apple.sound(&stream);
        assert!(asks[0].get("controlPort").is_none() && asks[1].get("controlPort").is_some());
        let mut answer = streams(asks[0].clone());
        plain_ports(&mut answer);
        assert_eq!(stream_port(&answer, "controlPort"), Some(5));
    }
}
