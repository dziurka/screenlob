// SPDX-License-Identifier: GPL-3.0-only

//! The picture and sound of this computer, which outlive the connections to the TV.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tracing::warn;

use crate::capture::Capture;
use crate::media::{EncodedFrame, FrameSink, Kind, Pipeline, Sound, SoundFormat, VideoSettings};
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
            // From before the TV or the protocol changed. Raw samples would stay out of step
            // for good after an odd number of other bytes.
            if frame.sound.is_some_and(|s| s != target.sound) {
                return;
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

    /// The sound goes first, as only the picture needs GNOME Shell.
    pub fn end(self, sound: Option<Sound>) {
        let capture = Arc::downgrade(&self.capture);
        in_time(ENDING, move || {
            drop(sound);
            drop(self);
        });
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
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    struct Tv(SoundFormat, Mutex<Vec<EncodedFrame>>);

    fn tv(sound: SoundFormat) -> Arc<Tv> {
        Arc::new(Tv(sound, Mutex::default()))
    }

    impl FrameSink for Tv {
        fn push(&self, frame: EncodedFrame) {
            lock(&self.1).push(frame);
        }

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
        relay.set(Some(tv(SoundFormat::Pcm)));
        relay.set(None);
        assert_eq!(relay.sound_format(), SoundFormat::Pcm);
        relay.set(Some(tv(SoundFormat::Opus)));
        assert_eq!(relay.sound_format(), SoundFormat::Opus);
    }

    #[test]
    fn no_tv_gets_sound_meant_for_another() {
        let formats = [SoundFormat::Opus, SoundFormat::Pcm];
        let relay = Relay::default();
        let over = AtomicBool::new(false);
        let tvs: Vec<_> = (0..200).map(|i| tv(formats[i % 2])).collect();
        std::thread::scope(|threads| {
            for format in formats {
                let (relay, over) = (&relay, &over);
                threads.spawn(move || {
                    while !over.load(Ordering::Relaxed) {
                        relay.push(EncodedFrame {
                            kind: Kind::Audio,
                            captured: 0,
                            key_frame: true,
                            sound: Some(format),
                            data: Vec::new(),
                        });
                    }
                });
            }
            for tv in &tvs {
                relay.set(Some(tv.clone()));
                while lock(&tv.1).len() < 20 {
                    std::thread::yield_now();
                }
            }
            over.store(true, Ordering::Relaxed);
        });
        for tv in &tvs {
            assert!(lock(&tv.1).iter().all(|f| f.sound == Some(tv.0)));
        }
    }
}
