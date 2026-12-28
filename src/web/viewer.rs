// SPDX-License-Identifier: GPL-3.0-only

//! The page that has the picture, and how it gets there: over WebRTC, or as a film.

use std::collections::VecDeque;
use std::io::ErrorKind;
use std::net::{SocketAddr, UdpSocket};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use str0m::media::{Frequency, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::{Event, IceConnectionState, Input, Output, Rtc};
use tracing::info;

use crate::media::{Codec, EncodedFrame, now_ns};
use crate::sync::lock;

/// One browser that has the page open.
pub struct Viewer {
    pub codec: Codec,
    /// Set until a key frame has gone out. Pictures build on each other, so there is no
    /// use in sending others before.
    key_frame: AtomicBool,
    connected: AtomicBool,
    over: AtomicBool,
    way: Way,
}

pub enum Way {
    Rtc(Box<Rtp>),
    Media(Film),
}

pub struct Rtp {
    pub socket: UdpSocket,
    pub address: SocketAddr,
    pub buffer: Mutex<Duration>,
    pub max_playout_delay: Duration,
    pub mid: Mid,
    pub pt: Pt,
    pub rtc: Mutex<Rtc>,
    pub brake: Mutex<Brake>,
    pub sound: Option<Sound>,
}

pub struct Sound {
    mid: Mid,
    pt: Pt,
    /// Of the next frame, in samples.
    time: AtomicU64,
    /// The page would play it at once, so we keep it until the picture is due.
    held: Mutex<VecDeque<EncodedFrame>>,
}

impl Sound {
    pub fn new(mid: Mid, pt: Pt) -> Self {
        Self {
            mid,
            pt,
            time: AtomicU64::new(0),
            held: Mutex::default(),
        }
    }

    /// Frames follow each other without a gap, whatever the capture times say, unless the
    /// two are far apart.
    fn next_time(&self, captured: u64) -> u64 {
        const FRAME: u64 = 480;
        let real = captured / 1000 * 48 / 1000;
        let next = self.time.load(Ordering::Relaxed);
        let time = if next.abs_diff(real) > 4 * FRAME {
            real
        } else {
            next
        };
        self.time.store(time + FRAME, Ordering::Relaxed);
        time
    }
}

/// Takes the sound that was captured `buffer` ago. What is much older was left over when the
/// sound was turned off, and is dropped.
fn take_due(held: &mut VecDeque<EncodedFrame>, now: u64, buffer: Duration) -> Vec<EncodedFrame> {
    let buffer = buffer.as_nanos() as u64;
    let age = |frame: &EncodedFrame| now.saturating_sub(frame.captured);
    let due = held.iter().take_while(|f| age(f) >= buffer).count();
    held.drain(..due)
        .filter(|f| buffer == 0 || age(f) < buffer + 200_000_000)
        .collect()
}

/// Halves the picture rate for a while after the page says that it is behind. It never stops
/// the picture, whatever the page says or fails to say.
#[derive(Default)]
pub struct Brake {
    until: Option<Instant>,
    sent: Option<Instant>,
}

impl Brake {
    /// Between one and two pictures at 60 per second.
    const APART: Duration = Duration::from_millis(25);

    fn skip(&self, now: Instant) -> bool {
        self.until.is_some_and(|u| now < u) && self.sent.is_some_and(|s| now < s + Self::APART)
    }
}

pub struct Film {
    frames: SyncSender<EncodedFrame>,
    waiting: AtomicUsize,
    last_key: Mutex<Instant>,
}

impl Film {
    pub fn new(frames: SyncSender<EncodedFrame>) -> Self {
        Self {
            frames,
            waiting: AtomicUsize::new(0),
            last_key: Mutex::new(Instant::now()),
        }
    }
}

/// The player forgets old pictures only back to a key frame.
const FILM_KEY_INTERVAL: Duration = Duration::from_secs(10);

impl Viewer {
    pub fn new(codec: Codec, way: Way) -> Self {
        Self {
            codec,
            key_frame: AtomicBool::new(true),
            connected: AtomicBool::new(matches!(way, Way::Media(_))),
            over: AtomicBool::new(false),
            way,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    pub fn is_over(&self) -> bool {
        self.over.load(Ordering::Relaxed)
    }

    /// Makes the thread that serves this page stop.
    pub fn end(&self) {
        self.over.store(true, Ordering::Relaxed);
    }

    pub fn set_buffer(&self, buffer: Duration) {
        if let Way::Rtc(rtp) = &self.way {
            *lock(&rtp.buffer) = buffer;
            if let Some(sound) = &rtp.sound {
                // It would come late now, or all at once.
                lock(&sound.held).clear();
            }
        }
    }

    /// Returns whether it does. A film is never slowed down.
    pub fn slow_down(&self, hold: Duration) -> bool {
        let Way::Rtc(rtp) = &self.way else {
            return false;
        };
        lock(&rtp.brake).until = Some(Instant::now() + hold);
        true
    }

    /// One picture of the film has gone out to the player.
    pub fn film_written(&self) {
        if let Way::Media(film) = &self.way {
            film.waiting.fetch_sub(1, Ordering::Relaxed);
        }
    }

    pub fn congested(&self) -> bool {
        !self.is_connected()
            || match &self.way {
                Way::Rtc(rtp) => lock(&rtp.brake).skip(Instant::now()),
                Way::Media(film) => film.waiting.load(Ordering::Relaxed) > 2,
            }
    }

    pub fn needs_key_frame(&self) -> bool {
        self.key_frame.load(Ordering::Relaxed)
            || matches!(&self.way, Way::Media(f) if lock(&f.last_key).elapsed() > FILM_KEY_INTERVAL)
    }

    pub fn send_sound(&self, frame: EncodedFrame) -> Result<()> {
        let Way::Rtc(rtp) = &self.way else {
            return Ok(());
        };
        let Some(sound) = &rtp.sound else {
            return Ok(());
        };
        if !self.is_connected() {
            return Ok(());
        }
        let buffer = *lock(&rtp.buffer);
        let due = {
            let mut held = lock(&sound.held);
            held.push_back(frame);
            take_due(&mut held, now_ns(), buffer)
        };
        for frame in due {
            self.write_sound(rtp, sound, frame, buffer)?;
        }
        Ok(())
    }

    fn write_sound(
        &self,
        rtp: &Rtp,
        sound: &Sound,
        frame: EncodedFrame,
        held: Duration,
    ) -> Result<()> {
        // Going by when it is sent. The page would take the time that we held it for a slow
        // network, and add a buffer of that size.
        let time = sound.next_time(frame.captured + held.as_nanos() as u64);
        let mut rtc = lock(&rtp.rtc);
        let now = Instant::now();
        rtc.writer(sound.mid).context("no sound agreed")?.write(
            sound.pt,
            now,
            MediaTime::new(time, Frequency::FORTY_EIGHT_KHZ),
            frame.data,
        )?;
        rtc.handle_input(Input::Timeout(now))?;
        self.drain(rtp, &mut rtc)?;
        Ok(())
    }

    /// Returns whether the picture went out.
    pub fn send(&self, frame: EncodedFrame) -> Result<bool> {
        if !self.is_connected() {
            return Ok(false);
        }
        match &self.way {
            Way::Rtc(rtp) => {
                if frame.key_frame {
                    self.key_frame.store(false, Ordering::Relaxed);
                }
                let mut rtc = lock(&rtp.rtc);
                let now = Instant::now();
                let buffer = *lock(&rtp.buffer);
                let longest = rtp.max_playout_delay.max(buffer);
                let min = MediaTime::from_millis(buffer.as_millis() as u64);
                let max = MediaTime::from_millis(longest.as_millis() as u64);
                let time = MediaTime::from_90khz(frame.captured / 1000 * 9 / 100);
                rtc.writer(rtp.mid)
                    .context("no video agreed")?
                    .playout_delay(min, max)
                    .write(rtp.pt, now, time, frame.data)?;
                lock(&rtp.brake).sent = Some(now);
                rtc.handle_input(Input::Timeout(now))?;
                self.drain(rtp, &mut rtc)?;
            }
            Way::Media(film) => {
                if frame.key_frame {
                    self.key_frame.store(false, Ordering::Relaxed);
                    *lock(&film.last_key) = Instant::now();
                } else if self.key_frame.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                film.waiting.fetch_add(1, Ordering::Relaxed);
                if film.frames.try_send(frame).is_err() {
                    film.waiting.fetch_sub(1, Ordering::Relaxed);
                    self.key_frame.store(true, Ordering::Relaxed);
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Sends what is due, and returns when there will be more.
    fn drain(&self, rtp: &Rtp, rtc: &mut Rtc) -> Result<Instant> {
        loop {
            match rtc.poll_output()? {
                Output::Timeout(at) => return Ok(at),
                Output::Transmit(packet) => {
                    // Lost packets are asked for again.
                    let _ = rtp.socket.send_to(&packet.contents, packet.destination);
                }
                Output::Event(Event::Connected) => {
                    info!("the page is connected");
                    self.connected.store(true, Ordering::Relaxed);
                    self.key_frame.store(true, Ordering::Relaxed);
                }
                Output::Event(Event::KeyframeRequest(_)) => {
                    self.key_frame.store(true, Ordering::Relaxed);
                }
                Output::Event(Event::IceConnectionStateChange(
                    IceConnectionState::Disconnected,
                )) => self.end(),
                Output::Event(_) => {}
            }
        }
    }

    pub fn run(&self) -> Result<()> {
        let Way::Rtc(rtp) = &self.way else {
            return Ok(());
        };
        let started = Instant::now();
        let mut buffer = vec![0; 2048];
        let mut heard = false;
        while !self.is_over() {
            if !self.is_connected() && started.elapsed() > Duration::from_secs(20) {
                bail!(
                    "the browser never connected; {}",
                    if heard {
                        "it did send something"
                    } else {
                        "nothing came from it"
                    }
                );
            }
            let next = {
                let mut rtc = lock(&rtp.rtc);
                rtc.handle_input(Input::Timeout(Instant::now()))?;
                self.drain(rtp, &mut rtc)?
            };
            // Sending a picture can bring the next deadline forward, so do not sleep long.
            let wait = next
                .saturating_duration_since(Instant::now())
                .clamp(Duration::from_millis(1), Duration::from_millis(10));
            rtp.socket.set_read_timeout(Some(wait))?;
            let (n, source) = match rtp.socket.recv_from(&mut buffer) {
                Ok(got) => got,
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::ConnectionRefused
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let Ok(contents) = buffer[..n].try_into() else {
                continue;
            };
            let input = Input::Receive(
                Instant::now(),
                Receive {
                    proto: Protocol::Udp,
                    source,
                    destination: rtp.address,
                    contents,
                },
            );
            let mut rtc = lock(&rtp.rtc);
            // The page before had the same port, and may not have noticed its end.
            if !rtc.accepts(&input) {
                continue;
            }
            heard = true;
            rtc.handle_input(input)?;
            self.drain(rtp, &mut rtc)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::media::{Kind, SoundFormat};

    #[test]
    fn sound_has_even_times() {
        let sound = Sound::new("0".into(), 1.into());
        let ms = 1_000_000;
        assert_eq!(sound.next_time(1000 * ms), 48_000);
        assert_eq!(sound.next_time(1013 * ms), 48_480);
        assert_eq!(sound.next_time(1019 * ms), 48_960);
        assert_eq!(sound.next_time(1500 * ms), 72_000, "after a pause");
    }

    #[test]
    fn sound_waits_for_the_picture() {
        let frame = |ms: u64| EncodedFrame {
            kind: Kind::Audio,
            sound: Some(SoundFormat::Opus),
            data: Vec::new(),
            key_frame: true,
            captured: ms * 1_000_000,
        };
        let mut held: VecDeque<_> = [100, 400, 410, 700].map(frame).into();
        let buffer = Duration::from_millis(250);
        let due = take_due(&mut held, 660_000_000, buffer);
        let times: Vec<_> = due.iter().map(|f| f.captured / 1_000_000).collect();
        assert_eq!(times, [400, 410]);
        assert_eq!(held.len(), 1);
        assert_eq!(take_due(&mut held, 700_000_000, Duration::ZERO).len(), 1);
    }

    #[test]
    fn brake_halves_the_rate_and_lets_go() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut brake = Brake {
            until: None,
            sent: Some(at(0)),
        };
        assert!(!brake.skip(at(16)));
        brake.until = Some(at(400));
        assert!(brake.skip(at(16)) && !brake.skip(at(33)));
        assert!(!brake.skip(at(400)));
        brake.sent = None;
        assert!(!brake.skip(at(1)));
    }
}
