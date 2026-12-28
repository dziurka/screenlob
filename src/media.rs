// SPDX-License-Identifier: GPL-3.0-only

//! Turns a captured screen (and system sound) into encoded frames.
//!
//! Knows nothing about the protocol: frames go to a [`FrameSink`], so another
//! protocol such as AirPlay only has to provide its own sink.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use tracing::{debug, info, warn};

use crate::capture::Capture;
use crate::sound::{OUTPUT, Speaker};
use crate::sync::in_time;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Audio,
    Video,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Codec {
    H264,
    Hevc,
    Vp9,
    Vp8,
}

impl Codec {
    pub fn name(self) -> &'static str {
        match self {
            Codec::H264 => "h264",
            Codec::Hevc => "hevc",
            Codec::Vp9 => "vp9",
            Codec::Vp8 => "vp8",
        }
    }

    pub fn profile(self) -> &'static str {
        match self {
            Codec::H264 => "high",
            Codec::Hevc => "main",
            Codec::Vp9 | Codec::Vp8 => "",
        }
    }
}

pub struct EncodedFrame {
    pub kind: Kind,
    /// When the picture was captured, on the [`now_ns`] clock.
    pub captured: u64,
    /// Decodable on its own.
    pub key_frame: bool,
    /// None for a picture.
    pub sound: Option<SoundFormat>,
    pub data: Vec<u8>,
}

pub trait FrameSink: Send + Sync {
    fn push(&self, frame: EncodedFrame);
    /// True while the network is behind and new pictures should be skipped.
    fn congested(&self) -> bool;
    /// True if the next video frame has to be a key frame.
    fn needs_key_frame(&self) -> bool;
    /// What the sound has to be when it gets here.
    fn sound_format(&self) -> SoundFormat {
        SoundFormat::Opus
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SoundFormat {
    /// 10 ms of 48 kHz stereo each.
    #[default]
    Opus,
    /// 44.1 kHz stereo, 16 bits, low byte first.
    #[cfg_attr(not(feature = "airplay"), allow(dead_code))]
    Pcm,
}

/// The parts of an H.264 byte stream between start codes.
pub fn nal_units(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i..i + 3] == [0, 0, 1] {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let ends: Vec<_> = starts.iter().skip(1).map(|s| s - 3).collect();
    let whole = data.len();
    starts
        .into_iter()
        .zip(ends.into_iter().chain([whole]))
        .map(move |(start, end)| {
            let unit = &data[start..end];
            // The zero of a four byte start code, or padding. Units never end in zero.
            let len = unit.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
            &unit[..len]
        })
        .filter(|u| !u.is_empty())
}

/// 1 and 5 are pictures, 7 and 8 the parameters.
pub fn nal_kind(unit: &[u8]) -> u8 {
    unit[0] & 0x1f
}

/// The monotonic clock, which is also what GStreamer's system clock reads.
pub fn now_ns() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is a valid place to write to; this clock always exists on Linux.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoder {
    /// Intel and AMD GPUs; frames never leave the GPU.
    Va,
    Nvidia,
    Software,
}

impl Encoder {
    fn elements(self, codec: Codec) -> &'static [&'static str] {
        match (self, codec) {
            (Encoder::Va, Codec::H264) => &["vah264enc", "vah264lpenc"],
            (Encoder::Va, Codec::Hevc) => &["vah265enc", "vah265lpenc"],
            (Encoder::Nvidia, Codec::H264) => &["nvh264enc"],
            (Encoder::Nvidia, Codec::Hevc) => &["nvh265enc"],
            (Encoder::Software, Codec::H264) => &["x264enc"],
            // Software HEVC is too slow for live use.
            (Encoder::Software, Codec::Hevc) => &[],
            (Encoder::Va, Codec::Vp9) => &["vavp9enc", "vavp9lpenc"],
            (Encoder::Va, Codec::Vp8) => &["vavp8enc"],
            (Encoder::Nvidia, Codec::Vp9 | Codec::Vp8) => &[],
            (Encoder::Software, Codec::Vp9) => &["vp9enc"],
            (Encoder::Software, Codec::Vp8) => &["vp8enc"],
        }
    }
}

/// An encoder that has proved to work on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncoderChoice {
    pub codec: Codec,
    kind: Encoder,
    element: &'static str,
}

/// Finds the best working encoder for each of the codecs, in the same order.
pub fn find_encoders(codecs: &[Codec]) -> Vec<EncoderChoice> {
    codecs
        .iter()
        .filter_map(|&codec| {
            [Encoder::Va, Encoder::Nvidia, Encoder::Software]
                .into_iter()
                .flat_map(|kind| {
                    kind.elements(codec)
                        .iter()
                        .map(move |&element| EncoderChoice {
                            codec,
                            kind,
                            element,
                        })
                })
                .find(|choice| choice.works())
        })
        .collect()
}

impl EncoderChoice {
    pub fn uses_gpu(&self) -> bool {
        self.kind != Encoder::Software
    }

    /// Encodes a few frames, since drivers can list an encoder that then fails.
    fn works(&self) -> bool {
        if gst::ElementFactory::find(self.element).is_none() {
            return false;
        }
        let video = VideoSettings {
            encoder: *self,
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: 10_000,
            full_range: false,
        };
        let description = format!(
            "videotestsrc num-buffers=5 ! video/x-raw,format=NV12,width=1920,height=1080,\
             framerate=60/1 ! {} ! fakesink",
            encode_branch(&video)
        );
        let result = gst::parse::launch(&description).map(|pipeline| {
            let _ = pipeline.set_state(gst::State::Playing);
            let done = pipeline.bus().and_then(|bus| {
                bus.timed_pop_filtered(
                    gst::ClockTime::from_seconds(3),
                    &[gst::MessageType::Error, gst::MessageType::Eos],
                )
            });
            let _ = pipeline.set_state(gst::State::Null);
            done.is_some_and(|m| m.type_() == gst::MessageType::Eos)
        });
        let works = result.unwrap_or(false);
        debug!(element = self.element, works, "tried encoder");
        works
    }
}

#[derive(Clone, PartialEq)]
pub struct VideoSettings {
    pub encoder: EncoderChoice,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// Black is 0 and white 255, and not 16 and 235 as is usual for video.
    pub full_range: bool,
}

pub struct Pipeline {
    pipeline: gst::Pipeline,
    encoder: gst::Element,
    /// Keeps the screen capture session open.
    _capture: Arc<Capture>,
    skipped: Arc<AtomicU64>,
}

/// Takes the sound of this computer to the TV while it exists. Not tied to a [`Pipeline`], as
/// music players stop when their output goes away.
pub struct Sound {
    /// Dropped before the output that it records.
    recording: Recording,
    speaker: Speaker,
}

impl Sound {
    /// Returns None if the sound has to stay on this computer. A silent picture is better
    /// than none.
    pub fn start(sink: Arc<dyn FrameSink>) -> Option<Self> {
        let start = || {
            let speaker = Speaker::start()?;
            anyhow::Ok(Self {
                recording: Recording::start(sink)?,
                speaker,
            })
        };
        start()
            .inspect_err(|e| warn!("the sound stays on this computer: {e:#}"))
            .ok()
    }

    /// The same for another TV, which may want another format.
    pub fn go_on(mut self, sink: Arc<dyn FrameSink>) -> Option<Self> {
        if sink.sound_format() != self.recording.format || self.recording.has_failed() {
            self.recording = Recording::start(sink)
                .inspect_err(|e| warn!("the sound goes back to this computer: {e:#}"))
                .ok()?;
        }
        Some(self)
    }

    /// Ends it, and the music plays on here. It pauses if this is just dropped.
    pub fn hand_back(self) {
        drop(self.recording);
        self.speaker.hand_back();
    }
}

struct Recording {
    pipeline: gst::Pipeline,
    format: SoundFormat,
}

impl Recording {
    fn start(sink: Arc<dyn FrameSink>) -> Result<Self> {
        let format = sink.sound_format();
        let pipeline = parse(&audio_branch(format))?;
        let this = Self { pipeline, format };
        deliver(&this.pipeline, "audio", Some(format), sink)?;
        this.pipeline.set_state(gst::State::Playing)?;
        Ok(this)
    }

    /// For example because the sound server was restarted.
    fn has_failed(&self) -> bool {
        self.pipeline
            .bus()
            .is_some_and(|b| b.pop_filtered(&[gst::MessageType::Error]).is_some())
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        debug!("ending the sound");
        let pipeline = self.pipeline.clone();
        // Casting goes on meanwhile, so this must not hang.
        let ended = in_time(Duration::from_secs(2), move || {
            let _ = pipeline.set_state(gst::State::Null);
        });
        if !ended {
            warn!("the sound does not end");
        }
    }
}

fn parse(description: &str) -> Result<gst::Pipeline> {
    let pipeline = gst::parse::launch(description)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("not a pipeline"))?;
    // Capture times must be on the clock `now_ns` reads.
    pipeline.use_clock(Some(&gst::SystemClock::obtain()));
    Ok(pipeline)
}

impl Pipeline {
    pub fn start(
        capture: impl Into<Arc<Capture>>,
        video: &VideoSettings,
        sink: Arc<dyn FrameSink>,
    ) -> Result<Self> {
        info!(encoder = video.encoder.element, "encoding");
        let capture = capture.into();
        // One frame of slack at most: an old picture is worth less than a new one.
        let description = format!(
            "{} ! queue leaky=downstream max-size-buffers=1 max-size-bytes=0 max-size-time=0 \
             {}! {} ! appsink name=video sync=false ",
            capture.source_element(video.width, video.height, video.fps),
            match (capture.is_window(), video.encoder.kind) {
                (false, _) => "",
                (true, Encoder::Va) => WINDOW_ON_GPU,
                (true, _) => WINDOW,
            },
            encode_branch(video)
        );
        let pipeline = parse(&description)?;

        let encoder = pipeline.by_name("encoder").context("no encoder")?;
        let skipped = Arc::new(AtomicU64::new(0));
        gate(
            &pipeline,
            &encoder,
            video.fps,
            sink.clone(),
            skipped.clone(),
        )?;
        if capture.is_window() {
            follow_window(&pipeline, (video.width, video.height))?;
        }
        deliver(&pipeline, "video", None, sink)?;
        let this = Self {
            pipeline,
            encoder,
            _capture: capture,
            skipped,
        };
        if this.pipeline.set_state(gst::State::Playing).is_err() {
            this.check()?;
            bail!("the video pipeline did not start");
        }
        Ok(this)
    }

    pub fn set_bitrate(&self, kbps: u32) {
        if self.encoder.has_property("bitrate") {
            self.encoder.set_property("bitrate", kbps);
        } else {
            self.encoder
                .set_property("target-bitrate", kbps as i32 * 1000);
        }
    }

    /// Pictures skipped because the network was behind, since the last call.
    pub fn take_skipped(&self) -> u64 {
        self.skipped.swap(0, Ordering::Relaxed)
    }

    /// Returns the error that stopped the pipeline, if any.
    pub fn check(&self) -> Result<()> {
        let bus = self.pipeline.bus().context("pipeline has no bus")?;
        let Some(message) = bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos])
        else {
            return Ok(());
        };
        match message.view() {
            gst::MessageView::Error(e) => bail!(
                "{}: {} ({})",
                message.src().map(|s| s.path_string()).unwrap_or_default(),
                e.error(),
                e.debug().unwrap_or_default()
            ),
            _ => bail!("the screen capture ended"),
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        debug!("ending the picture");
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

fn encode_branch(video: &VideoSettings) -> String {
    let VideoSettings {
        width,
        height,
        bitrate_kbps: rate,
        encoder: EncoderChoice {
            codec,
            kind,
            element,
        },
        full_range,
        ..
    } = video;
    let colours = match full_range {
        true => ",colorimetry=1:3:5:1",
        false => "",
    };
    let size = format!("width={width},height={height},pixel-aspect-ratio=1/1{colours}");
    // The bitrate buffer caps how far one frame can outgrow its share, and with it
    // how long the frame takes to get through the network.
    let cpb = rate / 8;
    // Variable bitrate throughout: desktops are mostly still, and constant bitrate would
    // pad every frame to full size.
    // Intel's HEVC encoder fails with a single reference frame at the faster setting.
    let usage = match codec {
        Codec::Hevc => 4,
        _ => 6,
    };
    // The encoders for VP8 and VP9 have no such settings.
    let references = match codec {
        Codec::H264 | Codec::Hevc => "b-frames=0 ref-frames=1 ",
        Codec::Vp9 | Codec::Vp8 => "",
    };
    let encode = match kind {
        Encoder::Software if matches!(codec, Codec::Vp9 | Codec::Vp8) => format!(
            "videoconvertscale name=gate add-borders=true ! video/x-raw,format=I420,{size} \
             ! {element} name=encoder target-bitrate={bits} end-usage=vbr deadline=1 cpu-used=8 \
               lag-in-frames=0 threads=8 buffer-size=250 buffer-initial-size=125 \
               buffer-optimal-size=125 keyframe-max-dist=100000",
            bits = rate * 1000
        ),
        Encoder::Va => format!(
            "vapostproc name=gate add-borders=true \
             ! video/x-raw(memory:VAMemory),format=NV12,{size} \
             ! {element} name=encoder rate-control=vbr target-percentage=100 bitrate={rate} cpb-size={cpb} \
               target-usage={usage} {references}key-int-max=1024"
        ),
        Encoder::Nvidia => format!(
            "videoconvertscale name=gate add-borders=true ! video/x-raw,format=NV12,{size} \
             ! {element} name=encoder rc-mode=cbr bitrate={rate} zerolatency=true \
               preset=p3 tune=ultra-low-latency bframes=0 gop-size=-1"
        ),
        Encoder::Software => format!(
            "videoconvertscale name=gate add-borders=true ! video/x-raw,format=I420,{size} \
             ! {element} name=encoder bitrate={rate} vbv-buf-capacity=125 tune=zerolatency \
               speed-preset=superfast key-int-max=100000"
        ),
    };
    let output = match codec {
        Codec::H264 => "video/x-h264,stream-format=byte-stream,alignment=au",
        Codec::Hevc => "video/x-h265,stream-format=byte-stream,alignment=au",
        Codec::Vp9 => "video/x-vp9",
        Codec::Vp8 => "video/x-vp8",
    };
    format!("{encode} ! {output}")
}

/// The picture of a window is as large as the monitor, and says which part the window
/// covers. What scales the picture to the size of the TV cannot tell, and would stretch it.
/// Without a word about the shape of the pixels, PipeWire makes one up.
const WINDOW_ON_GPU: &str = "! video/x-raw(ANY),pixel-aspect-ratio=1/1 ! vapostproc name=window ! capsfilter name=fit \
     caps=\"video/x-raw(memory:VAMemory)\" ";
const WINDOW: &str = "! video/x-raw ! videocrop name=window ";

/// Keeps cutting out the window while its size changes.
fn follow_window(pipeline: &gst::Pipeline, screen: (u32, u32)) -> Result<()> {
    let cut = pipeline.by_name("window").context("no window")?;
    let fit = pipeline.by_name("fit");
    let pad = cut.static_pad("sink").context("no pad")?;
    // A new size asks everything before it for another format, and PipeWire's source then
    // connects anew. If it is stopped before that is done, it hangs for 30 seconds. What cuts
    // out the window takes any size, so the source need not know.
    pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, |_, info| {
        match info.event().map(|e| e.type_()) {
            Some(gst::EventType::Reconfigure) => gst::PadProbeReturn::Drop,
            _ => gst::PadProbeReturn::Ok,
        }
    });
    let last = AtomicU64::new(0);
    // It owns the pad, so holding it from there would keep it for ever.
    let cut = cut.downgrade();
    pad.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
        let area = info
            .buffer()
            .and_then(|b| b.meta::<gst_video::VideoCropMeta>())
            .map(|m| m.rect());
        let Some((x, y, width, height)) = area.filter(|a| a.2 > 1 && a.3 > 1) else {
            return gst::PadProbeReturn::Ok;
        };
        let size = u64::from(width) << 32 | u64::from(height);
        if last.swap(size, Ordering::Relaxed) == size {
            return gst::PadProbeReturn::Ok;
        }
        if let Some(fit) = &fit {
            let (width, height) = fill((width, height), screen);
            let caps = gst::Caps::builder("video/x-raw")
                .features(["memory:VAMemory"])
                .field("width", width as i32)
                .field("height", height as i32)
                .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
                .build();
            fit.set_property("caps", caps);
        } else if let Some(cut) = cut.upgrade()
            && let Some(whole) = pad
                .current_caps()
                .and_then(|c| gst_video::VideoInfo::from_caps(&c).ok())
        {
            let rest = |all: u32, start: u32, size: u32| all.saturating_sub(start + size) as i32;
            cut.set_property("left", x as i32);
            cut.set_property("top", y as i32);
            cut.set_property("right", rest(whole.width(), x, width));
            cut.set_property("bottom", rest(whole.height(), y, height));
        }
        gst::PadProbeReturn::Ok
    });
    Ok(())
}

/// The largest size that fits in `screen` and has the shape of `size`.
fn fill(size: (u32, u32), screen: (u32, u32)) -> (u32, u32) {
    let scale =
        (f64::from(screen.0) / f64::from(size.0)).min(f64::from(screen.1) / f64::from(size.1));
    let side = |n: u32, max: u32| ((f64::from(n) * scale / 2.0).round() as u32 * 2).clamp(16, max);
    (side(size.0, screen.0), side(size.1, screen.1))
}

/// Records what is played to our own sound output, in short pieces to keep the delay low.
/// The buffer costs no delay. It has to hold what PipeWire gives at once, which is up to
/// 170 ms when a program asks for that.
fn audio_branch(format: SoundFormat) -> String {
    let format = match format {
        SoundFormat::Opus => {
            "audio/x-raw,rate=48000,channels=2 \
             ! opusenc bitrate=128000 frame-size=10 audio-type=restricted-lowdelay"
        }
        SoundFormat::Pcm => "audio/x-raw,format=S16LE,rate=44100,channels=2,layout=interleaved",
    };
    format!(
        "pulsesrc device={OUTPUT}.monitor buffer-time=400000 latency-time=10000 \
         ! queue ! audioconvert ! audioresample ! {format} ! appsink name=audio sync=false "
    )
}

/// Drops pictures ahead of the encoder: those above the frame rate, and all of them
/// while the network is behind. Later is too late, since each encoded frame is needed
/// to decode the next.
fn gate(
    pipeline: &gst::Pipeline,
    encoder: &gst::Element,
    fps: u32,
    sink: Arc<dyn FrameSink>,
    skipped: Arc<AtomicU64>,
) -> Result<()> {
    let pad = pipeline
        .by_name("gate")
        .and_then(|e| e.static_pad("sink"))
        .context("no gate")?;
    // Allow for jitter, or a steady 60 fps source would lose every other frame.
    let min_gap = 1_000_000_000 / u64::from(fps.max(1)) * 3 / 4;
    let last = AtomicU64::new(0);
    let asked = AtomicU64::new(0);
    // The VA encoders hold on to finished frames, for throughput, unless the source is
    // live. PipeWire cannot say so yet when they ask, so answer for it.
    if let Some(input) = encoder.static_pad("sink") {
        input.add_probe(gst::PadProbeType::QUERY_UPSTREAM, |_, info| {
            if let Some(query) = info.query_mut()
                && let gst::QueryViewMut::Latency(latency) = query.view_mut()
            {
                latency.set(true, gst::ClockTime::ZERO, gst::ClockTime::NONE);
                return gst::PadProbeReturn::Handled;
            }
            gst::PadProbeReturn::Ok
        });
    }
    let encoder = encoder.clone();
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
        let now = now_ns();
        if now - last.load(Ordering::Relaxed) < min_gap {
            return gst::PadProbeReturn::Drop;
        }
        if sink.congested() {
            skipped.fetch_add(1, Ordering::Relaxed);
            return gst::PadProbeReturn::Drop;
        }
        last.store(now, Ordering::Relaxed);
        // Leave the encoder time to answer before asking again.
        if sink.needs_key_frame() && now - asked.load(Ordering::Relaxed) > 200_000_000 {
            asked.store(now, Ordering::Relaxed);
            encoder.send_event(
                gst_video::UpstreamForceKeyUnitEvent::builder()
                    .all_headers(true)
                    .build(),
            );
        }
        gst::PadProbeReturn::Ok
    });
    Ok(())
}

fn deliver(
    pipeline: &gst::Pipeline,
    name: &str,
    sound: Option<SoundFormat>,
    sink: Arc<dyn FrameSink>,
) -> Result<()> {
    let kind = match sound {
        Some(_) => Kind::Audio,
        None => Kind::Video,
    };
    let appsink = pipeline
        .by_name(name)
        .and_then(|e| e.downcast::<gst_app::AppSink>().ok())
        .context("no appsink")?;
    // The pipeline owns the sink, so holding it from there would keep both for ever.
    let pipeline = pipeline.downgrade();
    appsink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(move |appsink| {
                let sample = appsink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                let map = buffer.map_readable().map_err(|_| gst::FlowError::Error)?;
                // Some encoders shift timestamps to keep them positive; the segment
                // undoes that.
                let running = sample
                    .segment()
                    .and_then(|s| s.downcast_ref::<gst::ClockTime>())
                    .and_then(|s| s.to_running_time(buffer.pts()));
                let captured = running
                    .zip(pipeline.upgrade().and_then(|p| p.base_time()))
                    .map_or_else(now_ns, |(pts, base)| (pts + base).nseconds());
                sink.push(EncodedFrame {
                    kind,
                    captured,
                    key_frame: kind == Kind::Audio
                        || !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT),
                    sound,
                    data: map.as_slice().to_vec(),
                });
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_keep_their_shape() {
        assert_eq!(fill((750, 550), (1920, 1080)), (1472, 1080));
        assert_eq!(fill((1000, 100), (1920, 1080)), (1920, 192));
        assert_eq!(fill((3000, 2), (1920, 1080)), (1920, 16));
    }

    #[test]
    fn units_are_found() {
        let data = [
            0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 0, 0, 0, 1, 0x65, 0, 3, 0, 0,
        ];
        let found: Vec<_> = nal_units(&data).collect();
        assert_eq!(found, [&[0x67, 1][..], &[0x68], &[0x65, 0, 3]]);
        assert_eq!(nal_units(&[1, 2, 3]).count(), 0);
    }
}
