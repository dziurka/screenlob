// SPDX-License-Identifier: GPL-3.0-only

//! Takes the frames from the encoder, and counts them.

use std::sync::Arc;

use tracing::debug;

use super::Server;
use super::viewer::Viewer;
use crate::media::{Codec, EncodedFrame, FrameSink, Kind, now_ns};
use crate::sync::lock;

#[derive(Default)]
pub struct Stats {
    pub frames: u32,
    pub key_frames: u32,
    pub bytes: usize,
    /// Capture to encoded, in microseconds.
    pub encode_us: Vec<u32>,
    /// Times between pictures that make motion look rough, in milliseconds. A still
    /// screen is repeated every 100 ms, which does not count.
    pub gaps: Vec<u32>,
    /// How often the page said that it is behind.
    pub late: u32,
    pub(super) last: u64,
}

/// Passes frames of one codec on to the open page.
pub struct Feed {
    pub(super) server: Arc<Server>,
    pub(super) codec: Codec,
}

impl Feed {
    /// Nobody, if the page has meanwhile asked for another codec.
    fn viewer(&self) -> Option<Arc<Viewer>> {
        lock(&self.server.viewer)
            .clone()
            .filter(|v| v.codec == self.codec)
    }
}

impl FrameSink for Feed {
    fn push(&self, frame: EncodedFrame) {
        if frame.kind == Kind::Audio {
            if let Some(viewer) = self.viewer()
                && let Err(e) = viewer.send_sound(frame)
            {
                debug!("sound not sent: {e:#}");
            }
            return;
        }
        let encoded = now_ns();
        let Some(viewer) = self.viewer() else { return };
        let (key, size, captured) = (frame.key_frame, frame.data.len(), frame.captured);
        match viewer.send(frame) {
            Ok(true) => {
                let mut stats = lock(&self.server.stats);
                stats.frames += 1;
                stats.key_frames += u32::from(key);
                stats.bytes += size;
                let us = encoded.saturating_sub(captured) / 1000;
                stats.encode_us.push(us as u32);
                let gap = captured.saturating_sub(stats.last) / 1_000_000;
                if (25..95).contains(&gap) {
                    stats.gaps.push(gap as u32);
                }
                stats.last = captured;
            }
            Ok(false) => {}
            Err(e) => debug!("picture not sent: {e:#}"),
        }
    }

    fn congested(&self) -> bool {
        // Nothing to encode for as long as nobody watches.
        self.viewer().is_none_or(|v| v.congested())
    }

    fn needs_key_frame(&self) -> bool {
        self.viewer().is_some_and(|v| v.needs_key_frame())
    }
}
