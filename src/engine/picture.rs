// SPDX-License-Identifier: GPL-3.0-only

//! The picture and sound of this computer, which outlive the connections to the TV.

use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tracing::warn;

use crate::capture::Capture;
use crate::media::{EncodedFrame, FrameSink, Kind, Pipeline, SoundFormat, VideoSettings};
use crate::sync::lock;

/// Gets the frames and hands them to the current connection, if there is one. So capture
/// can go on while the TV is away.
#[derive(Default)]
pub struct Relay(Mutex<Target>);

#[derive(Default)]
struct Target {
    sink: Option<Arc<dyn FrameSink>>,
    /// A new connection cannot do anything with a picture that builds on others.
    fresh: bool,
}

impl Relay {
    pub fn set(&self, sink: Option<Arc<dyn FrameSink>>) {
        *lock(&self.0) = Target { sink, fresh: true };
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
        self.sink().map_or(SoundFormat::Opus, |s| s.sound_format())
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

/// Runs it in a thread of its own, and returns whether it was done in time.
fn in_time(limit: Duration, work: impl FnOnce() + Send + 'static) -> bool {
    let (done, wait) = channel();
    std::thread::spawn(move || {
        work();
        let _ = done.send(());
    });
    wait.recv_timeout(limit) != Err(RecvTimeoutError::Timeout)
}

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

    #[test]
    fn nothing_waits_for_what_hangs() {
        assert!(in_time(Duration::from_secs(5), || {}));
        let hang = || std::thread::sleep(Duration::from_secs(5));
        assert!(!in_time(Duration::from_millis(20), hang));
    }
}
