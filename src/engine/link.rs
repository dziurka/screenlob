// SPDX-License-Identifier: GPL-3.0-only

//! Connections that a TV shows a picture from, one kind for each protocol.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};

use super::status::Quality;
use crate::media::{Codec, FrameSink, Kind, Pipeline, VideoSettings};
use crate::page::Page;
use crate::rate::RateControl;
use crate::{airplay, cast, web};

/// What a connection tells about the last second.
pub struct Measured {
    pub quality: Quality,
    /// Whether it went badly. None if there was too little motion to tell.
    pub bad: Option<bool>,
}

impl Measured {
    /// A still screen is sent about 10 times per second.
    fn new(quality: Quality, wanted: u64, bad: bool) -> Self {
        Self {
            quality,
            bad: (wanted >= 15).then_some(bad),
        }
    }
}

/// A connection that the TV is showing a picture from. Dropping it ends it.
pub trait Link: Send {
    fn sink(&self) -> Arc<dyn FrameSink>;
    fn settings(&self) -> VideoSettings;
    /// Whether the TV takes sound.
    fn has_sound(&self) -> bool {
        true
    }
    /// What happened since the last time. Called every second. Only the page tells what is on
    /// the TV. The others know just whether the network kept up.
    fn measure(&mut self, pipeline: &Pipeline) -> Measured;
    /// Returns what went wrong, if anything did. Called often.
    fn check(&mut self) -> Result<()>;

    /// Shows pictures this long after they were captured from now on. Returns whether that
    /// works without a new connection.
    fn set_delay(&mut self, _: Duration) -> bool {
        false
    }
}

pub struct WebLink {
    pub server: Arc<web::Server>,
    pub app: Page,
    pub codec: Codec,
    pub settings: VideoSettings,
    pub delay: Duration,
    pub last_shown: Instant,
}

impl Link for WebLink {
    fn sink(&self) -> Arc<dyn FrameSink> {
        self.server.feed(self.codec)
    }

    fn settings(&self) -> VideoSettings {
        self.settings.clone()
    }

    fn measure(&mut self, pipeline: &Pipeline) -> Measured {
        let mut stats = self.server.take_stats();
        let wanted = u64::from(stats.frames) + pipeline.take_skipped();
        let Some(shown) = self.server.take_shown() else {
            let quality = Quality {
                fps: stats.frames,
                delay_ms: None,
            };
            return Measured { quality, bad: None };
        };
        stats.encode_us.sort_unstable();
        let encode = stats.encode_us.get(stats.encode_us.len() / 2);
        let quality = Quality {
            fps: shown.fps,
            delay_ms: Some(shown.took_ms + encode.unwrap_or(&0) / 1000),
        };
        let bad = stats.late > 0
            || shown.freezes > 0
            || shown.took_ms > web::too_late(self.delay)
            || u64::from(shown.fps) * 10 < wanted * 6;
        Measured::new(quality, wanted, bad)
    }

    fn check(&mut self) -> Result<()> {
        self.app.check()?;
        if self.server.showing() {
            self.last_shown = Instant::now();
        }
        // The page gets a moment to come back by itself.
        ensure!(
            self.last_shown.elapsed() < Duration::from_secs(4),
            "the page on the TV is gone"
        );
        Ok(())
    }

    fn set_delay(&mut self, delay: Duration) -> bool {
        self.server.set_buffer(delay);
        self.delay = delay;
        true
    }
}

pub struct AirplayLink {
    pub session: airplay::Session,
    pub sender: Arc<airplay::Sender>,
    pub settings: VideoSettings,
}

impl Link for AirplayLink {
    fn sink(&self) -> Arc<dyn FrameSink> {
        self.sender.clone()
    }

    fn settings(&self) -> VideoSettings {
        self.settings.clone()
    }

    fn has_sound(&self) -> bool {
        self.sender.has_sound()
    }

    fn measure(&mut self, pipeline: &Pipeline) -> Measured {
        let fps = self.sender.take_stats().frames;
        let skipped = pipeline.take_skipped();
        let quality = Quality {
            fps,
            delay_ms: None,
        };
        Measured::new(quality, u64::from(fps) + skipped, skipped > 0)
    }

    fn check(&mut self) -> Result<()> {
        self.session.check()
    }
}

pub struct CastLink {
    pub session: cast::Session,
    pub transport: Arc<cast::sender::Transport>,
    pub settings: VideoSettings,
    pub rate: RateControl,
}

impl Link for CastLink {
    fn sink(&self) -> Arc<dyn FrameSink> {
        self.transport.clone()
    }

    fn settings(&self) -> VideoSettings {
        self.settings.clone()
    }

    fn measure(&mut self, pipeline: &Pipeline) -> Measured {
        let skipped = pipeline.take_skipped();
        let Some(stats) = self.transport.take_stats(Kind::Video) else {
            return Measured::new(Quality::default(), 0, false);
        };
        let kbps = self
            .rate
            .update(skipped > 0, stats.retransmitted, stats.frames);
        if let Some(kbps) = kbps {
            pipeline.set_bitrate(kbps);
        }
        let quality = Quality {
            fps: stats.frames,
            delay_ms: None,
        };
        Measured::new(quality, u64::from(stats.frames) + skipped, skipped > 0)
    }

    fn check(&mut self) -> Result<()> {
        self.session.check()
    }
}
