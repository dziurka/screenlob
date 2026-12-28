// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Parts: Copyright (C) 2026 The RustPlay contributors

//! What the computer plays, sent to an AirPlay TV next to the picture: uncompressed sound
//! in ALAC frames, each in an encrypted RTP packet. Packets on a second port tell the TV
//! when to play which sample. Formats follow omarchy-airplay (MIT).

use std::collections::VecDeque;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use aws_lc_rs::aead::{Aad, LessSafeKey};
use tracing::{debug, info};

use super::control;
use super::pairing::cipher;
use crate::ntp;
use crate::sync::lock;

pub const RATE: u32 = 44_100;
/// Samples in a packet.
pub const FRAME: usize = 352;
/// Two channels of 16 bits.
const FRAME_BYTES: usize = FRAME * 4;
/// How often to tell the time again, in samples.
const TELL: u32 = RATE;
/// The TV hears about a jump of the clock larger than this at once.
const JUMP: i64 = 100_000_000;
/// Smaller ones get spread over this many packets, about half a second. The TV would speed
/// up or slow down the sound for each, and that can be heard.
const SMOOTH: i64 = 64;
/// How often a packet is sent again along with later ones, in case it gets lost.
pub const REPEAT: usize = 2;
/// Packets kept in case the TV asks for them again, about a second.
const KEEP: usize = 128;

type Packets = Mutex<VecDeque<(u16, Vec<u8>)>>;

pub struct Sound {
    data: UdpSocket,
    control: Arc<UdpSocket>,
    control_to: SocketAddr,
    key: LessSafeKey,
    /// From capture to being heard, in samples.
    delay: u32,
    waiting: Vec<u8>,
    /// Packets so far. Numbers everything else.
    count: u64,
    /// When the next sample ought to be captured, going by those so far.
    expected: Option<u64>,
    /// Which sample was last at the front of a packet that told the time.
    told: u32,
    packets: Arc<Packets>,
    over: Arc<AtomicBool>,
}

impl Sound {
    /// `control` is the socket whose port the TV was told.
    pub fn new(
        control: UdpSocket,
        data_to: SocketAddr,
        control_to: SocketAddr,
        key: &[u8; 32],
        delay: Duration,
    ) -> Result<Self> {
        let data = UdpSocket::bind("0.0.0.0:0")?;
        data.connect(data_to).context("sound channel")?;
        control.set_read_timeout(Some(Duration::from_millis(200)))?;
        let this = Self {
            data,
            control: Arc::new(control),
            control_to,
            key: cipher(key),
            delay: samples(delay),
            waiting: Vec::new(),
            count: 0,
            expected: None,
            told: 0,
            packets: Arc::default(),
            over: Arc::default(),
        };
        let (socket, packets, over) = (
            this.control.clone(),
            this.packets.clone(),
            this.over.clone(),
        );
        std::thread::spawn(move || send_again(&socket, control_to, &packets, &over));
        Ok(this)
    }

    /// Takes stereo samples of 16 bits, and when the first of them was captured.
    pub fn push(&mut self, data: &[u8], captured: u64) {
        let before = self.waiting.len() / 4;
        self.waiting.extend_from_slice(data);
        let mut time = captured.saturating_sub(nanos(before));
        let whole = self.waiting.len() / FRAME_BYTES * FRAME_BYTES;
        let rest = self.waiting.split_off(whole);
        let ready = std::mem::replace(&mut self.waiting, rest);
        for pcm in ready.as_chunks::<FRAME_BYTES>().0 {
            // A lost packet is a click, and not worth ending the picture for.
            if let Err(e) = self.send(pcm, time) {
                debug!("sound: {e:#}");
            }
            time += nanos(FRAME);
        }
    }

    fn send(&mut self, pcm: &[u8], captured: u64) -> Result<()> {
        let number = self.count as u16;
        let at = (self.count * FRAME as u64) as u32;
        let steady = self.expected.and_then(|expected| {
            let off = captured.cast_signed() - expected.cast_signed();
            (off.abs() < JUMP).then(|| expected.saturating_add_signed(off / SMOOTH))
        });
        let first = steady.is_none();
        let time = steady.unwrap_or(captured);
        self.expected = Some(time + nanos(FRAME));
        if first || at.wrapping_sub(self.told) >= TELL {
            if first {
                info!("the sound starts, or goes on after a gap");
            }
            self.control.send_to(
                &time_packet(first, at, self.delay, ntp::timestamp(time)),
                self.control_to,
            )?;
            self.told = at;
        }
        let packet = packet(&self.key, self.count, number, at, pcm)?;
        self.count += 1;
        let mut packets = lock(&self.packets);
        let sent = self.data.send(&packet);
        for (_, before) in packets.iter().rev().take(REPEAT) {
            let _ = self.data.send(before);
        }
        packets.push_back((number, packet));
        if packets.len() > KEEP {
            packets.pop_front();
        }
        sent?;
        Ok(())
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
    }
}

pub fn samples(time: Duration) -> u32 {
    (time.as_millis() as u64 * u64::from(RATE) / 1000) as u32
}

fn nanos(samples: usize) -> u64 {
    samples as u64 * 1_000_000_000 / u64::from(RATE)
}

/// Says that the sample `at` was captured at `time`, and is to be heard `delay` later.
fn time_packet(first: bool, at: u32, delay: u32, time: u64) -> [u8; 20] {
    let mut packet = [0; 20];
    packet[..4].copy_from_slice(&[if first { 0x90 } else { 0x80 }, 0xd4, 0, 4]);
    packet[4..8].copy_from_slice(&at.wrapping_sub(delay).to_be_bytes());
    packet[8..16].copy_from_slice(&time.to_be_bytes());
    packet[16..].copy_from_slice(&at.to_be_bytes());
    packet
}

fn packet(key: &LessSafeKey, count: u64, number: u16, at: u32, pcm: &[u8]) -> Result<Vec<u8>> {
    let mut packet = vec![0x80, 0x60];
    packet.extend(number.to_be_bytes());
    packet.extend(at.to_be_bytes());
    packet.extend([0; 4]);
    let mut body = alac(pcm);
    key.seal_in_place_append_tag(
        control::counter(count),
        Aad::from(&packet[4..12]),
        &mut body,
    )?;
    packet.extend(body);
    packet.extend(count.to_le_bytes());
    Ok(packet)
}

/// An ALAC frame that holds the samples as they are: 23 bits that say so, the samples with
/// the high byte first, and three ones at the end.
fn alac(pcm: &[u8]) -> Vec<u8> {
    let mut out = vec![0x20, 0, 0x02];
    // The samples start one bit before the end of a byte.
    for sample in pcm.as_chunks::<2>().0 {
        for byte in [sample[1], sample[0]] {
            if let Some(last) = out.last_mut() {
                *last |= byte >> 7;
            }
            out.push(byte << 1);
        }
    }
    if let Some(last) = out.last_mut() {
        *last |= 1;
    }
    out.push(0xc0);
    out
}

/// Sends packets again that the TV did not get.
fn send_again(socket: &UdpSocket, tv: SocketAddr, packets: &Packets, over: &AtomicBool) {
    let mut buffer = [0; 256];
    while !over.load(Ordering::Relaxed) {
        let n = match socket.recv_from(&mut buffer) {
            Ok((n, from)) if from.ip() == tv.ip() => n,
            _ => continue,
        };
        let Some((first, count)) = asked_for(&buffer[..n]) else {
            continue;
        };
        debug!("the TV misses {count} sound packets");
        let packets = lock(packets);
        for (_, packet) in packets
            .iter()
            .filter(|(number, _)| number.wrapping_sub(first) < count)
        {
            let mut again = vec![0x80, 0xd6, 0, 1];
            again.extend(packet);
            let _ = socket.send_to(&again, tv);
        }
    }
}

fn asked_for(request: &[u8]) -> Option<(u16, u16)> {
    let request = request.get(..8)?;
    let number = |i: usize| u16::from_be_bytes([request[i], request[i + 1]]);
    (request[1] & 0x7f == 0x55).then(|| (number(4), number(6)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_hold_the_samples() {
        let pcm: Vec<u8> = (0..FRAME_BYTES).map(|i| (i * 7) as u8).collect();
        let frame = alac(&pcm);
        assert_eq!(frame.len(), 1412);
        let bit = |i: usize| u32::from(frame[i / 8] >> (7 - i % 8) & 1);
        let bits = |from: usize, n: usize| (from..from + n).fold(0, |v, i| v << 1 | bit(i));
        assert_eq!(bits(0, 23), 1 << 20 | 1);
        for (i, sample) in pcm.as_chunks::<2>().0.iter().enumerate() {
            let value = u16::from_le_bytes(*sample);
            assert_eq!(bits(23 + i * 16, 16), u32::from(value));
        }
        assert_eq!(bits(23 + FRAME_BYTES * 8, 3), 7);
    }

    #[test]
    fn tells_when_to_play() {
        let packet = time_packet(true, 100, 200, 5);
        assert_eq!(packet[..4], [0x90, 0xd4, 0, 4]);
        assert_eq!(packet[4..8], 100u32.wrapping_sub(200).to_be_bytes());
        assert_eq!(packet[16..], [0, 0, 0, 100]);
    }

    #[test]
    fn understands_what_is_missing() {
        assert_eq!(asked_for(&[0x80, 0xd5, 0, 1, 1, 0, 0, 3]), Some((256, 3)));
        assert_eq!(asked_for(&[0x80, 0xd4, 0, 1, 1, 0, 0, 3]), None);
        assert_eq!(asked_for(&[0x80]), None);
    }
}
