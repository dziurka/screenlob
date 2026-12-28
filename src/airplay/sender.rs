// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Parts: Copyright (C) 2026 The RustPlay contributors

//! Takes the pictures and the sound from the encoder, and sends the pictures to the TV.

use std::collections::VecDeque;
use std::io::Write;
use std::net::TcpStream;
use std::os::fd::AsRawFd;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use aws_lc_rs::aead::{Aad, LessSafeKey};

use super::{Tv, control, sound, sps};
use crate::media::{EncodedFrame, FrameSink, Kind, SoundFormat, nal_kind, nal_units, now_ns};
use crate::ntp;
use crate::sync::lock;

const HEADER: usize = 128;
/// A picture that the TV has not taken after this long means the network is behind.
const BEHIND: Duration = Duration::from_millis(50);
/// After this long the TV will not take it any more. That happened on an S90F.
const STUCK: Duration = Duration::from_millis(2500);

#[derive(Default)]
pub struct Stats {
    pub frames: u32,
    pub key_frames: u32,
    pub bytes: usize,
    /// Capture to encoded, in microseconds.
    pub encode_us: Vec<u32>,
    /// Encoded to handed over to the network, in microseconds.
    pub send_us: Vec<u32>,
    /// Pictures that left after the time they should be shown at.
    pub late: u32,
}

/// Gets the pictures from the encoder, whether there is a session or not.
pub struct Sender {
    /// From capture to being shown.
    lead: Duration,
    size: (u32, u32),
    /// From capture to being heard, if there is to be any sound.
    pub(super) sound_delay: Option<Duration>,
    stream: Mutex<Option<Stream>>,
    sound: Mutex<Option<sound::Sound>>,
    failed: Mutex<Option<anyhow::Error>>,
    stats: Mutex<Stats>,
}

struct Stream {
    socket: TcpStream,
    key: LessSafeKey,
    /// Pictures carry the plain time of our clock, as from Apple's own devices.
    plain_time: bool,
    frames: u64,
    last_time: u64,
    parameters: Option<(Vec<u8>, Vec<u8>)>,
    written: u64,
    /// For each picture that the TV has not taken yet, `written` after it and when.
    unread: VecDeque<(u64, Instant)>,
}

impl Stream {
    fn new(socket: TcpStream, key: LessSafeKey, plain_time: bool) -> Self {
        Self {
            socket,
            key,
            plain_time,
            frames: 0,
            last_time: 0,
            parameters: None,
            written: 0,
            unread: VecDeque::new(),
        }
    }

    fn write(&mut self, packet: &[u8]) -> Result<()> {
        self.socket
            .write_all(packet)
            .context("the TV does not take the picture")?;
        self.written += packet.len() as u64;
        self.unread.push_back((self.written, Instant::now()));
        Ok(())
    }

    /// How long the oldest picture has been waiting for the TV to take it.
    fn waiting(&mut self) -> Duration {
        let mut queued: libc::c_int = 0;
        // SAFETY: the socket is open, and TIOCOUTQ writes one int.
        unsafe { libc::ioctl(self.socket.as_raw_fd(), libc::TIOCOUTQ, &mut queued) };
        let taken = self.written - u64::try_from(queued).unwrap_or(0).min(self.written);
        while self.unread.front().is_some_and(|(end, _)| *end <= taken) {
            self.unread.pop_front();
        }
        self.unread
            .front()
            .map_or(Duration::ZERO, |u| u.1.elapsed())
    }

    fn send(&mut self, frame: &EncodedFrame, lead: Duration, size: (u32, u32)) -> Result<bool> {
        let find = |kind| {
            nal_units(&frame.data)
                .find(|u| nal_kind(u) == kind)
                .map(<[u8]>::to_vec)
        };
        let mut time = ntp::timestamp(frame.captured + lead.as_nanos() as u64);
        if self.plain_time {
            time -= ntp::SINCE_1900 << 32;
        }
        let time = time.max(self.last_time + 1);
        if let (Some(sps), Some(pps)) = (find(7), find(8)) {
            let new = Some((sps::full_range(&sps), pps));
            if self.parameters != new {
                self.parameters = new;
                let packet = self.parameters_packet(time, size)?;
                self.write(&packet)?;
            }
        }
        if self.parameters.is_none() {
            return Ok(false);
        }
        let mut body = Vec::with_capacity(frame.data.len() + 32);
        for unit in nal_units(&frame.data).filter(|u| matches!(nal_kind(u), 1 | 5)) {
            body.extend((unit.len() as u32).to_be_bytes());
            body.extend(unit);
        }
        ensure!(!body.is_empty(), "the encoder made an empty picture");
        self.last_time = time;
        let mut packet = vec![0; HEADER];
        packet[..4].copy_from_slice(&(body.len() as u32 + 16).to_le_bytes());
        packet[5] = if frame.key_frame { 0x10 } else { 0 };
        packet[8..16].copy_from_slice(&time.to_le_bytes());
        self.key.seal_in_place_append_tag(
            control::counter(self.frames),
            Aad::from(&packet),
            &mut body,
        )?;
        self.frames += 1;
        packet.extend(body);
        self.write(&packet)?;
        Ok(true)
    }

    fn parameters_packet(&self, time: u64, size: (u32, u32)) -> Result<Vec<u8>> {
        let (sps, pps) = self.parameters.as_ref().context("no parameters")?;
        ensure!(sps.len() >= 4, "bad parameters");
        let mut body = vec![1, sps[1], sps[2], sps[3], 0xff, 0xe1];
        body.extend((sps.len() as u16).to_be_bytes());
        body.extend(sps);
        body.push(1);
        body.extend((pps.len() as u16).to_be_bytes());
        body.extend(pps);
        // Apple's devices send this too.
        body.extend([2, 0, 0, 0]);
        let mut packet = vec![0; HEADER];
        packet[..4].copy_from_slice(&(body.len() as u32).to_le_bytes());
        packet[4..8].copy_from_slice(&[1, 0, 0x16, 1]);
        packet[8..16].copy_from_slice(&time.to_le_bytes());
        for at in [16, 40, 56] {
            packet[at..at + 4].copy_from_slice(&(size.0 as f32).to_le_bytes());
            packet[at + 4..at + 8].copy_from_slice(&(size.1 as f32).to_le_bytes());
        }
        packet.extend(body);
        Ok(packet)
    }
}

impl Sender {
    /// `lead` can end up longer, if this TV needs that.
    pub fn new(
        tv: &Tv,
        lead: Duration,
        size: (u32, u32),
        sound_delay: Option<Duration>,
    ) -> Arc<Self> {
        Arc::new(Self {
            lead: tv.apple.map_or(lead, |a| a.lead(lead)),
            size,
            sound_delay,
            stream: Mutex::new(None),
            sound: Mutex::new(None),
            failed: Mutex::new(None),
            stats: Mutex::default(),
        })
    }

    /// Whether the TV agreed to play sound.
    pub fn has_sound(&self) -> bool {
        lock(&self.sound).is_some()
    }

    pub fn take_stats(&self) -> Stats {
        std::mem::take(&mut *lock(&self.stats))
    }

    pub(super) fn lead(&self) -> Duration {
        self.lead
    }

    /// Sends what comes from now on over this connection. `sound` is left out if none was
    /// wanted: some TVs only have to be asked for it.
    pub(super) fn start(
        &self,
        socket: TcpStream,
        key: LessSafeKey,
        plain_time: bool,
        sound: Option<sound::Sound>,
    ) -> Result<()> {
        socket.set_nodelay(true)?;
        socket.set_write_timeout(Some(STUCK))?;
        // What went wrong before this is over.
        *lock(&self.failed) = None;
        *lock(&self.stream) = Some(Stream::new(socket, key, plain_time));
        *lock(&self.sound) = sound.filter(|_| self.sound_delay.is_some());
        Ok(())
    }

    pub(super) fn stop(&self) {
        *lock(&self.stream) = None;
        *lock(&self.sound) = None;
    }

    pub(super) fn check(&self) -> Result<()> {
        if let Some(e) = lock(&self.failed).take() {
            return Err(e);
        }
        if let Some(stream) = &mut *lock(&self.stream) {
            ensure!(
                stream.waiting() < STUCK,
                "the TV stopped taking the picture"
            );
        }
        Ok(())
    }

    pub(super) fn keep_alive(&self) -> Result<()> {
        if let Some(stream) = &mut *lock(&self.stream)
            && stream.waiting() < BEHIND
        {
            let mut packet = [0; HEADER];
            packet[4] = 2;
            packet[6] = 0x1e;
            stream.write(&packet)?;
        }
        Ok(())
    }
}

impl FrameSink for Sender {
    fn push(&self, frame: EncodedFrame) {
        if frame.kind == Kind::Audio {
            if let Some(sound) = &mut *lock(&self.sound) {
                sound.push(&frame.data, frame.captured);
            }
            return;
        }
        let encoded = now_ns();
        let mut stream = lock(&self.stream);
        let Some(open) = &mut *stream else { return };
        match open.send(&frame, self.lead, self.size) {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                *stream = None;
                *lock(&self.failed) = Some(e);
                return;
            }
        }
        let sent = now_ns();
        let mut stats = lock(&self.stats);
        stats.frames += 1;
        stats.key_frames += u32::from(frame.key_frame);
        stats.bytes += frame.data.len();
        let us = |from: u64, to: u64| (to.saturating_sub(from) / 1000) as u32;
        stats.encode_us.push(us(frame.captured, encoded));
        stats.send_us.push(us(encoded, sent));
        stats.late += u32::from(sent > frame.captured + self.lead.as_nanos() as u64);
    }

    fn congested(&self) -> bool {
        lock(&self.stream)
            .as_mut()
            // With a longer lead, the TV still has pictures to show.
            .is_none_or(|s| s.waiting() > BEHIND.max(self.lead * 2 / 3))
    }

    fn needs_key_frame(&self) -> bool {
        lock(&self.stream)
            .as_ref()
            .is_some_and(|s| s.parameters.is_none())
    }

    fn sound_format(&self) -> SoundFormat {
        SoundFormat::Pcm
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_session_starts_without_the_error_of_the_last_one() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let connect = || TcpStream::connect(server.local_addr().unwrap()).unwrap();
        let key = || crate::airplay::pairing::cipher(&[0; 32]);
        let sender = Sender {
            lead: Duration::ZERO,
            size: (1920, 1080),
            sound_delay: None,
            stream: Mutex::default(),
            sound: Mutex::default(),
            failed: Mutex::default(),
            stats: Mutex::default(),
        };
        sender.start(connect(), key(), false, None).unwrap();
        // A picture without a slice cannot be sent.
        sender.push(EncodedFrame {
            kind: Kind::Video,
            sound: None,
            data: [&[0, 0, 0, 1, 0x67, 1, 2, 3][..], &[0, 0, 0, 1, 0x68, 1]].concat(),
            key_frame: true,
            captured: 0,
        });
        assert!(lock(&sender.failed).is_some());
        sender.start(connect(), key(), false, None).unwrap();
        assert!(sender.check().is_ok());
    }
}
