// SPDX-License-Identifier: GPL-3.0-only AND BSD-2-Clause

//! Sends pictures as RTP with parity packets, so that a few lost ones do not matter.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use fec_rs::ReedSolomon;
use tracing::{debug, warn};

use super::{Request, lock};
use crate::media::{EncodedFrame, FrameSink, Kind, now_ns};

const HEADERS: usize = 32;
const FRAME_HEADER: usize = 8;
const MAX_SHARDS: usize = 255;
const MAX_BLOCKS: usize = 4;
/// Extra packets that can replace lost ones, in percent.
pub const PARITY: usize = 20;
/// Packets sent back to back before a pause, so a big frame does not overrun the Wi-Fi.
const BURST: usize = 24;

pub struct VideoSender {
    socket: UdpSocket,
    client: IpAddr,
    state: Mutex<State>,
    key_frame: AtomicBool,
}

struct State {
    peer: Option<SocketAddr>,
    packetizer: Packetizer,
    stats: Stats,
}

#[derive(Default)]
pub struct Stats {
    pub frames: u32,
    pub key_frames: u32,
    pub bytes: usize,
    /// Capture to encoded, in microseconds.
    pub encode_us: Vec<u32>,
    /// Encoded to handed to the network, in microseconds.
    pub send_us: Vec<u32>,
}

impl VideoSender {
    pub(super) fn new(socket: UdpSocket, client: IpAddr, request: &Request) -> Result<Self> {
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            client,
            state: Mutex::new(State {
                peer: None,
                packetizer: Packetizer::new(request.packet_size, request.min_parity),
                stats: Stats::default(),
            }),
            key_frame: AtomicBool::new(true),
        })
    }

    pub fn request_key_frame(&self) {
        self.key_frame.store(true, Ordering::Relaxed);
    }

    pub fn take_stats(&self) -> Stats {
        std::mem::take(&mut lock(&self.state).stats)
    }

    /// The client keeps sending pings from the port it wants the pictures on.
    fn find_peer(&self, state: &mut State) {
        let mut ping = [0; 64];
        while let Ok((_, from)) = self.socket.recv_from(&mut ping) {
            if from.ip() == self.client && state.peer != Some(from) {
                debug!("pictures go to {from}");
                state.peer = Some(from);
                self.request_key_frame();
            }
        }
    }
}

impl FrameSink for VideoSender {
    fn push(&self, frame: EncodedFrame) {
        if frame.kind != Kind::Video {
            return;
        }
        let encoded = now_ns();
        let mut guard = lock(&self.state);
        let state = &mut *guard;
        self.find_peer(state);
        let Some(peer) = state.peer else { return };
        if frame.key_frame {
            self.key_frame.store(false, Ordering::Relaxed);
        }
        let packets = match state.packetizer.split(&frame) {
            Ok(packets) => packets,
            Err(e) => {
                warn!("picture dropped: {e:#}");
                return self.request_key_frame();
            }
        };
        for (i, packet) in packets.iter().enumerate() {
            if i > 0 && i % BURST == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
            // Loss is what the parity packets and key frames are for.
            let _ = self.socket.send_to(packet, peer);
        }
        let stats = &mut state.stats;
        stats.frames += 1;
        stats.key_frames += u32::from(frame.key_frame);
        stats.bytes += packets.iter().map(Vec::len).sum::<usize>();
        let us = |from: u64, to: u64| (to.saturating_sub(from) / 1000) as u32;
        stats.encode_us.push(us(frame.captured, encoded));
        stats.send_us.push(us(encoded, now_ns()));
    }

    fn congested(&self) -> bool {
        false
    }

    fn needs_key_frame(&self) -> bool {
        self.key_frame.load(Ordering::Relaxed)
    }
}

struct Packetizer {
    /// Bytes of picture in each packet.
    payload: usize,
    min_parity: usize,
    frame: u32,
    sequence: u32,
    codes: HashMap<(usize, usize), ReedSolomon>,
}

/// The number of parity packets, and the percentage that makes the client arrive at it.
fn parity(data: usize, min: usize) -> (usize, usize) {
    let room = MAX_SHARDS.saturating_sub(data);
    let percent = (min.min(room) * 100)
        .div_ceil(data)
        .max(PARITY)
        .min(room * 100 / data)
        .min(255);
    ((data * percent).div_ceil(100), percent)
}

impl Packetizer {
    fn new(packet_size: usize, min_parity: usize) -> Self {
        Self {
            payload: packet_size - 16,
            min_parity,
            frame: 0,
            sequence: 0,
            codes: HashMap::new(),
        }
    }

    fn split(&mut self, frame: &EncodedFrame) -> Result<Vec<Vec<u8>>> {
        let total = FRAME_HEADER + frame.data.len();
        let last = (total - 1) % self.payload + 1;
        let mut data = Vec::with_capacity(total);
        data.extend([1, 0, 0, if frame.key_frame { 2 } else { 1 }]);
        data.extend((last as u32).to_le_bytes());
        data.extend_from_slice(&frame.data);

        let shards = total.div_ceil(self.payload);
        ensure!(shards <= MAX_BLOCKS * 1023, "too big");
        self.frame += 1;
        let blocks = shards
            .div_ceil(MAX_SHARDS * 100 / (100 + PARITY))
            .min(MAX_BLOCKS);
        let timestamp = (frame.captured / 1000 * 9 / 100) as u32;
        let mut pieces = data.chunks(self.payload);
        let mut out = Vec::with_capacity(shards * 13 / 10 + MAX_BLOCKS);
        for block in 0..blocks {
            let count = shards / blocks + usize::from(block < shards % blocks);
            let (spare, percent) = parity(count, self.min_parity);
            let block_bits = ((block << 4) | ((blocks - 1) << 6)) as u8;
            let info = |i: usize| ((i << 12) | (count << 22) | (percent << 4)) as u32;
            let mut packets = vec![vec![0; HEADERS + self.payload]; count + spare];

            for (i, packet) in packets[..count].iter_mut().enumerate() {
                let piece = pieces.next().context("miscounted")?;
                packet[0] = 0x90;
                packet[2..4].copy_from_slice(&(self.sequence as u16).to_be_bytes());
                packet[4..8].copy_from_slice(&timestamp.to_be_bytes());
                packet[16..20].copy_from_slice(&(self.sequence << 8).to_le_bytes());
                packet[20..24].copy_from_slice(&self.frame.to_le_bytes());
                // Picture data; first and last of the block.
                packet[24] = 1 | u8::from(i == 0) << 2 | u8::from(i == count - 1) << 1;
                packet[26] = 0x10;
                packet[27] = block_bits;
                packet[28..32].copy_from_slice(&info(i).to_le_bytes());
                packet[HEADERS..HEADERS + piece.len()].copy_from_slice(piece);
                self.sequence += 1;
            }
            if spare > 0 {
                let code = match self.codes.entry((count, spare)) {
                    std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::hash_map::Entry::Vacant(e) => e.insert(
                        ReedSolomon::new(count, spare)
                            .map_err(|e| anyhow::anyhow!("no parity code: {e}"))?,
                    ),
                };
                code.encode(&mut packets)
                    .map_err(|e| anyhow::anyhow!("no parity: {e}"))?;
            }
            // Parity covers the headers too. These are the fields read before it is used.
            for (i, packet) in packets.iter_mut().enumerate().skip(count) {
                packet[0] = 0x90;
                packet[1] = 0;
                packet[2..4].copy_from_slice(&(self.sequence as u16).to_be_bytes());
                packet[20..24].copy_from_slice(&self.frame.to_le_bytes());
                packet[27] = block_bits;
                packet[28..32].copy_from_slice(&info(i).to_le_bytes());
                self.sequence += 1;
            }
            out.append(&mut packets);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(len: usize) -> EncodedFrame {
        EncodedFrame {
            kind: Kind::Video,
            captured: 0,
            key_frame: true,
            sound: None,
            data: (0..len).map(|i| (i % 251) as u8).collect(),
        }
    }

    fn info(packet: &[u8]) -> (usize, usize, usize) {
        let i = u32::from_le_bytes(packet[28..32].try_into().unwrap()) as usize;
        (i >> 12 & 0x3ff, i >> 22, i >> 4 & 0xff)
    }

    #[test]
    fn frames_can_be_put_together_again() {
        for len in [1, 1368, 1369, 100_000, 600_000] {
            let mut p = Packetizer::new(1392, 2);
            let packets = p.split(&frame(len)).unwrap();
            let mut data = Vec::new();
            for packet in &packets {
                let (i, count, percent) = info(packet);
                let blocks = usize::from(packet[27] >> 6) + 1;
                assert!(count + (count * percent).div_ceil(100) <= MAX_SHARDS || blocks == 4);
                if i < count {
                    data.extend_from_slice(&packet[HEADERS..]);
                }
            }
            let last = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
            data.truncate(data.len() - 1376 + last);
            assert_eq!(data[FRAME_HEADER..], frame(len).data[..], "{len}");
            assert_eq!(data[3], 2);
        }
    }

    #[test]
    fn parity_matches_what_the_client_works_out() {
        for data in 1..=1023 {
            let (spare, percent) = parity(data, 2);
            assert_eq!(spare, (data * percent).div_ceil(100));
            assert!(spare == 0 || data + spare <= MAX_SHARDS);
            assert!(data > 200 || spare >= 2, "{data}");
        }
    }

    #[test]
    fn sequence_numbers_run_on() {
        let mut p = Packetizer::new(1392, 0);
        let all: Vec<_> = [5000, 10, 400_000]
            .iter()
            .flat_map(|&n| p.split(&frame(n)).unwrap())
            .collect();
        for (i, packet) in all.iter().enumerate() {
            assert_eq!(packet[2..4], (i as u16).to_be_bytes());
        }
    }
}
