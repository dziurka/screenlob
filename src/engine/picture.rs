// SPDX-License-Identifier: GPL-3.0-only

//! The picture and sound of this computer, which outlive the connections to the TV.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tracing::warn;

use crate::capture::Capture;
use crate::media::{EncodedFrame, FrameSink, Kind, Pipeline, SoundFormat, VideoSettings};
use crate::sync::{in_time, lock};

/// Gets the frames and hands them to the current connection, if there is one. So capture
/// can go on while the TV is away.
#[derive(Default)]
pub struct Relay(Mutex<Target>);

#[derive(Default)]
struct Target {
    sink: Option<Arc<dyn FrameSink>>,
    /// A new connection cannot do anything with a picture that builds on others.
    fresh: bool,
    /// Of the last connection. The TV will most likely want the same when it is back.
    sound: SoundFormat,
}

impl Relay {
    pub fn set(&self, sink: Option<Arc<dyn FrameSink>>) {
        let mut target = lock(&self.0);
        if let Some(sink) = &sink {
            target.sound = sink.sound_format();
        }
        target.sink = sink;
        target.fresh = true;
    }

    fn sink(&self) -> Option<Arc<dyn FrameSink>> {
        lock(&self.0).sink.clone()
    }
}

impl FrameSink for Relay {
    fn push(&self, frame: EncodedFrame) {
        let sink = {
            let mut target = lock(&self.0);
            if frame.kind == Kind::Video {
                if target.fresh && !frame.key_frame {
                    return;
                }
                target.fresh = false;
            }
            target.sink.clone()
        };
        if let Some(sink) = sink {
            sink.push(frame);
        }
    }

    fn congested(&self) -> bool {
        self.sink().is_none_or(|s| s.congested())
    }

    fn sound_format(&self) -> SoundFormat {
        lock(&self.0).sound
    }

    fn needs_key_frame(&self) -> bool {
        lock(&self.0).fresh || self.sink().is_some_and(|s| s.needs_key_frame())
    }
}

pub struct Picture {
    pub pipeline: Pipeline,
    pub capture: Arc<Capture>,
    pub settings: VideoSettings,
}

/// How long GStreamer, PipeWire and GNOME Shell together may take to end something. They have
/// been seen to hang on a busy computer, and nobody could stop casting then.
const ENDING: Duration = Duration::from_secs(4);

impl Picture {
    /// Ends what makes the picture, and leaves the capture as it is.
    pub fn into_capture(self) -> Arc<Capture> {
        let Self {
            pipeline, capture, ..
        } = self;
        if !in_time(ENDING, move || drop(pipeline)) {
            warn!("the old picture does not end");
        }
        capture
    }

    pub fn end(self) {
        let capture = Arc::downgrade(&self.capture);
        in_time(ENDING, move || drop(self));
        // Still there if this hangs, or if an earlier picture of the same capture does.
        let Some(capture) = capture.upgrade() else {
            return;
        };
        warn!("the picture does not end, so its capture is taken away");
        in_time(Duration::from_secs(1), move || capture.abandon());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tv(SoundFormat);

    impl FrameSink for Tv {
        fn push(&self, _: EncodedFrame) {}

        fn congested(&self) -> bool {
            false
        }

        fn needs_key_frame(&self) -> bool {
            false
        }

        fn sound_format(&self) -> SoundFormat {
            self.0
        }
    }

    #[test]
    fn sound_that_starts_without_the_tv_suits_it() {
        let relay = Relay::default();
        relay.set(Some(Arc::new(Tv(SoundFormat::Pcm))));
        relay.set(None);
        assert_eq!(relay.sound_format(), SoundFormat::Pcm);
        relay.set(Some(Arc::new(Tv(SoundFormat::Opus))));
        assert_eq!(relay.sound_format(), SoundFormat::Opus);
    }
}
