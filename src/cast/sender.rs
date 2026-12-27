// SPDX-License-Identifier: GPL-3.0-only AND BSD-3-Clause

//! Sends encoded frames over UDP and keeps resending what the receiver is missing.
//!
//! In Cast Streaming every delta frame builds on the previous one and the stream
//! has no periodic key frames, so a frame that got encoded must also be delivered.
//! When the network cannot keep up, the place to drop is before the encoder: see
//! [`Transport::congested`].

use std::collections::VecDeque;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result};
use tracing::{debug, trace, warn};

use super::wire::{self, Feedback, Nack, RtpPacket};
use crate::media::{EncodedFrame, FrameSink, Kind, now_ns};

const MS: u64 = 1_000_000;
const REPORT_INTERVAL: u64 = 500 * MS;
/// Frame IDs are 8 bits on the wire, so older frames would become ambiguous.
const MAX_UNACKED_FRAMES: i64 = 120;
/// Packets go out in small bursts, so a key frame does not overrun the Wi-Fi queue.
/// 16 packets per millisecond is about 190 Mbit/s.
const BURST_PACKETS: usize = 16;
const BURST_INTERVAL: u64 = MS;
const MIN_RESEND_GAP: u64 = 5 * MS;
const NTP_UNIX_OFFSET: u64 = 2_208_988_800;

pub struct StreamConfig {
    pub kind: Kind,
    pub payload_type: u8,
    pub sender_ssrc: u32,
    pub receiver_ssrc: u32,
    pub clock_rate: u32,
    pub aes_key: [u8; 16],
    pub aes_iv_mask: [u8; 16],
}

struct Pending {
    id: i64,
    key_frame: bool,
    new_delay_ms: Option<u16>,
    rtp_timestamp: u32,
    captured: u64,
    enqueued: u64,
    /// Encrypted payload.
    data: Vec<u8>,
    /// When each packet was last sent; 0 means never.
    sent: Vec<u64>,
    /// Packets waiting to be sent, in order.
    queue: VecDeque<u16>,
    acked: bool,
}

struct Stream {
    config: StreamConfig,
    /// Frames past the checkpoint, oldest first, with consecutive IDs.
    frames: VecDeque<Pending>,
    checkpoint: i64,
    last_frame: i64,
    last_rtp: Option<u32>,
    /// Newest frame the receiver has shown to know about.
    last_expected: i64,
    needs_key_frame: bool,
    /// Goes out with the next frame.
    new_delay_ms: Option<u16>,
    sequence: u16,
    packets: u32,
    octets: u32,
    next_report: u64,
    rtt: u64,
    stats: StreamStats,
}

/// Counters since the last call to [`Transport::take_stats`].
#[derive(Debug, Default, Clone)]
pub struct StreamStats {
    pub frames: u32,
    pub key_frames: u32,
    pub bytes: u64,
    pub retransmitted: u32,
    /// Capture to encoded frame, per frame, in microseconds.
    pub encode_us: Vec<u32>,
    /// Encoded frame to acknowledged by the receiver, per frame, in microseconds.
    pub deliver_us: Vec<u32>,
    /// Capture to acknowledged by the receiver, in microseconds.
    pub arrive_us: Vec<u32>,
    /// Pictures the receiver reports showing at all, and late.
    pub shown: u32,
    pub shown_late: u32,
    pub rtt_us: u32,
    /// The delay the receiver says it is using.
    pub receiver_delay_ms: u16,
    pub in_flight: usize,
}

impl StreamStats {
    fn delivered(&mut self, frame: &Pending, now: u64) {
        let us = |since: u64| (now.saturating_sub(since) / 1000) as u32;
        self.deliver_us.push(us(frame.enqueued));
        self.arrive_us.push(us(frame.captured));
    }
}

struct State {
    streams: Vec<Stream>,
    last_heard: u64,
}

struct Shared {
    socket: UdpSocket,
    state: Mutex<State>,
    work: Condvar,
    stop: AtomicBool,
    /// Monotonic time that RTP timestamp 0 stands for.
    epoch: u64,
    /// Unix time at `epoch`, in nanoseconds.
    epoch_unix: u64,
    /// In nanoseconds.
    target_delay: AtomicU64,
}

pub struct Transport {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl Transport {
    pub fn start(
        local: SocketAddr,
        remote: SocketAddr,
        target_delay: Duration,
        streams: Vec<StreamConfig>,
    ) -> Result<Self> {
        let socket = UdpSocket::bind((local.ip(), 0))?;
        socket.connect(remote)?;
        socket.set_read_timeout(Some(Duration::from_millis(200)))?;
        prioritize(&socket);
        let now = now_ns();
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("system clock is before 1970")?;
        let shared = Arc::new(Shared {
            socket,
            state: Mutex::new(State {
                streams: streams.into_iter().map(Stream::new).collect(),
                last_heard: now,
            }),
            work: Condvar::new(),
            stop: AtomicBool::new(false),
            epoch: now,
            epoch_unix: unix.as_nanos() as u64,
            target_delay: AtomicU64::new(target_delay.as_nanos() as u64),
        });
        let spawn = |name: &str, body: fn(&Shared)| {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name(name.into())
                .spawn(move || body(&shared))
        };
        let threads = vec![
            spawn("rtp-send", send_loop)?,
            spawn("rtcp-recv", receive_loop)?,
        ];
        Ok(Self { shared, threads })
    }

    pub fn take_stats(&self, kind: Kind) -> Option<StreamStats> {
        let mut state = self.shared.lock();
        let stream = state.streams.iter_mut().find(|s| s.config.kind == kind)?;
        let mut stats = std::mem::take(&mut stream.stats);
        stats.rtt_us = (stream.rtt / 1000) as u32;
        stats.in_flight = stream.frames.iter().filter(|f| !f.acked).count();
        stream.stats.receiver_delay_ms = stats.receiver_delay_ms;
        Some(stats)
    }

    /// Asks the receiver to show everything this long after capture, from the next frame.
    pub fn set_delay(&self, ms: u16) {
        for stream in &mut self.shared.lock().streams {
            stream.new_delay_ms = Some(ms);
        }
        self.shared
            .target_delay
            .store(u64::from(ms) * MS, Ordering::Relaxed);
    }

    /// How long the receiver has been silent.
    pub fn silence(&self) -> Duration {
        Duration::from_nanos(now_ns().saturating_sub(self.shared.lock().last_heard))
    }
}

impl FrameSink for Transport {
    fn push(&self, frame: EncodedFrame) {
        let now = now_ns();
        let mut state = self.shared.lock();
        let Some(stream) = state
            .streams
            .iter_mut()
            .find(|s| s.config.kind == frame.kind)
        else {
            return;
        };
        if stream.enqueue(frame, now, self.shared.epoch) {
            drop(state);
            self.shared.work.notify_one();
        }
    }

    fn congested(&self) -> bool {
        let state = self.shared.lock();
        let Some(video) = state.streams.iter().find(|s| s.config.kind == Kind::Video) else {
            return false;
        };
        let limit = (self.shared.delay() * 2 / 3).max(30 * MS);
        video.oldest_unacked_age(now_ns()) > limit
    }

    fn needs_key_frame(&self) -> bool {
        let state = self.shared.lock();
        state
            .streams
            .iter()
            .any(|s| s.config.kind == Kind::Video && s.needs_key_frame)
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.work.notify_all();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn delay(&self) -> u64 {
        self.target_delay.load(Ordering::Relaxed)
    }

    fn ntp(&self, now: u64) -> u64 {
        let unix = self.epoch_unix + (now - self.epoch);
        let seconds = unix / 1_000_000_000 + NTP_UNIX_OFFSET;
        let fraction = ((unix % 1_000_000_000) << 32) / 1_000_000_000;
        seconds << 32 | fraction
    }
}

fn rtp_time(clock_rate: u32, since_epoch: u64) -> u32 {
    (u128::from(since_epoch) * u128::from(clock_rate) / 1_000_000_000) as u32
}

impl Stream {
    fn new(config: StreamConfig) -> Self {
        Self {
            config,
            frames: VecDeque::new(),
            checkpoint: -1,
            last_frame: -1,
            last_rtp: None,
            last_expected: -1,
            needs_key_frame: true,
            new_delay_ms: None,
            sequence: rand::random(),
            packets: 0,
            octets: 0,
            next_report: 0,
            rtt: 0,
            stats: StreamStats::default(),
        }
    }

    fn enqueue(&mut self, frame: EncodedFrame, now: u64, epoch: u64) -> bool {
        if self.needs_key_frame && !frame.key_frame {
            return false;
        }
        if self.last_frame - self.checkpoint >= MAX_UNACKED_FRAMES {
            // Everything after a lost frame is undecodable until the next key frame.
            self.needs_key_frame = true;
            return false;
        }
        let mut rtp_timestamp =
            rtp_time(self.config.clock_rate, frame.captured.saturating_sub(epoch));
        if let Some(last) = self.last_rtp {
            // The receiver requires strictly increasing timestamps.
            if rtp_timestamp.wrapping_sub(last) as i32 <= 0 {
                rtp_timestamp = last.wrapping_add(1);
            }
        }
        self.last_rtp = Some(rtp_timestamp);
        self.needs_key_frame = false;
        self.last_frame += 1;

        let mut data = frame.data;
        wire::encrypt_frame(
            &self.config.aes_key,
            &self.config.aes_iv_mask,
            self.last_frame as u32,
            &mut data,
        );
        self.stats.frames += 1;
        self.stats.key_frames += u32::from(frame.key_frame);
        self.stats.bytes += data.len() as u64;
        self.stats
            .encode_us
            .push((now.saturating_sub(frame.captured) / 1000) as u32);
        let count = wire::packet_count(data.len());
        self.frames.push_back(Pending {
            id: self.last_frame,
            key_frame: frame.key_frame,
            new_delay_ms: self.new_delay_ms.take(),
            rtp_timestamp,
            captured: frame.captured,
            enqueued: now,
            data,
            sent: vec![0; count],
            queue: (0..count as u16).collect(),
            acked: false,
        });
        true
    }

    fn oldest_unacked_age(&self, now: u64) -> u64 {
        self.frames
            .iter()
            .find(|f| !f.acked)
            .map_or(0, |f| now.saturating_sub(f.captured))
    }

    /// Writes the next packet that needs sending into `out`.
    fn next_packet(&mut self, now: u64, target_delay: u64, out: &mut Vec<u8>) -> bool {
        let Some(frame) = self.frames.iter_mut().find(|f| !f.queue.is_empty()) else {
            return self.nudge(now, target_delay, out);
        };
        let Some(packet_id) = frame.queue.pop_front() else {
            return false;
        };
        self.stats.retransmitted += u32::from(frame.sent[usize::from(packet_id)] != 0);
        let id = frame.id;
        self.write_packet(id, packet_id, now, out)
    }

    /// If the receiver seems unaware of the newest frame, resends its last packet:
    /// the receiver cannot ask for something it does not know exists.
    fn nudge(&mut self, now: u64, target_delay: u64, out: &mut Vec<u8>) -> bool {
        match self.nudge_at(target_delay) {
            Some((id, packet_id, at)) if at <= now => {
                self.stats.retransmitted += 1;
                self.write_packet(id, packet_id, now, out)
            }
            _ => false,
        }
    }

    fn nudge_at(&self, target_delay: u64) -> Option<(i64, u16, u64)> {
        let frame = self.frames.back()?;
        if frame.acked || self.last_expected >= frame.id || !frame.queue.is_empty() {
            return None;
        }
        let packet_id = frame.sent.len() as u16 - 1;
        let sent = frame.sent[usize::from(packet_id)];
        Some((
            frame.id,
            packet_id,
            sent + (target_delay / 20).max(self.rtt * 2),
        ))
    }

    fn write_packet(&mut self, id: i64, packet_id: u16, now: u64, out: &mut Vec<u8>) -> bool {
        let Some(frame) = self.frames.iter_mut().find(|f| f.id == id) else {
            return false;
        };
        frame.sent[usize::from(packet_id)] = now;
        RtpPacket {
            payload_type: self.config.payload_type,
            sequence: self.sequence,
            rtp_timestamp: frame.rtp_timestamp,
            ssrc: self.config.sender_ssrc,
            key_frame: frame.key_frame,
            frame_id: id as u32,
            referenced_frame_id: (if frame.key_frame { id } else { id - 1 }) as u32,
            packet_id,
            new_delay_ms: frame.new_delay_ms,
            frame: &frame.data,
        }
        .write(out);
        self.sequence = self.sequence.wrapping_add(1);
        self.packets = self.packets.wrapping_add(1);
        self.octets = self.octets.wrapping_add(out.len() as u32);
        true
    }

    fn has_work(&self) -> bool {
        self.frames.iter().any(|f| !f.queue.is_empty())
    }

    fn on_feedback(&mut self, feedback: &Feedback, now: u64, ntp_now: u64) {
        if let Some((report, held)) = feedback.last_report {
            // Both in 1/65536 s, wrapping.
            let elapsed = ((ntp_now >> 16) as u32).wrapping_sub(report);
            let rtt = u64::from(elapsed.saturating_sub(held)) * 1_000_000_000 / 65536;
            if rtt < 1000 * MS {
                self.rtt = match self.rtt {
                    0 => rtt,
                    old if rtt > old => (old + rtt) / 2,
                    old => (old * 7 + rtt) / 8,
                };
            }
        }
        if let Some(checkpoint) = feedback.checkpoint {
            self.stats.receiver_delay_ms = feedback.playout_delay_ms;
            self.last_expected = self.last_expected.max(checkpoint);
            while self.frames.front().is_some_and(|f| f.id <= checkpoint) {
                if let Some(frame) = self.frames.pop_front()
                    && !frame.acked
                {
                    self.stats.delivered(&frame, now);
                }
            }
            self.checkpoint = self.checkpoint.max(checkpoint);
        }
        for &id in &feedback.acks {
            self.last_expected = self.last_expected.max(id.min(self.last_frame));
            if let Some(frame) = self.frames.iter_mut().find(|f| f.id == id && !f.acked) {
                frame.acked = true;
                frame.queue.clear();
                self.stats.delivered(frame, now);
            }
        }
        for &nack in &feedback.nacks {
            self.on_nack(nack, now);
        }
        self.stats.shown += feedback.shown_late_ms.len() as u32;
        let late = feedback.shown_late_ms.iter().filter(|&&ms| ms > 0);
        self.stats.shown_late += late.count() as u32;
        if feedback.picture_lost {
            // Ignore it while a key frame is already on its way.
            let coming = self.frames.iter().any(|f| f.key_frame && !f.acked);
            if !coming {
                debug!("receiver lost the picture");
                self.needs_key_frame = true;
            }
        }
    }

    fn on_nack(&mut self, nack: Nack, now: u64) {
        let (Nack::Packet(id, _) | Nack::WholeFrame(id)) = nack;
        // Feedback arrives far more often than resending helps, and before the first
        // measurement the round trip is unknown.
        let rtt = self.rtt.max(MIN_RESEND_GAP);
        let Some(frame) = self.frames.iter_mut().find(|f| f.id == id && !f.acked) else {
            return;
        };
        self.last_expected = self.last_expected.max(id);
        let packets = match nack {
            Nack::Packet(_, p) => p..p.saturating_add(1),
            Nack::WholeFrame(_) => 0..frame.sent.len() as u16,
        };
        for packet in packets {
            // A packet sent less than a round trip ago may simply not have arrived yet.
            let sent = frame.sent.get(usize::from(packet)).copied().unwrap_or(0);
            if sent != 0 && sent + rtt <= now && !frame.queue.contains(&packet) {
                frame.queue.push_back(packet);
            }
        }
    }
}

fn send_loop(shared: &Shared) {
    let mut packet = Vec::with_capacity(1500);
    let mut state = shared.lock();
    while !shared.stop.load(Ordering::Relaxed) {
        let now = now_ns();
        for stream in &mut state.streams {
            // Reports map the media clock to wall time, so playback needs one first.
            if stream.last_frame >= 0 && now >= stream.next_report {
                stream.next_report = now + REPORT_INTERVAL;
                let report = wire::sender_report(
                    stream.config.sender_ssrc,
                    shared.ntp(now),
                    rtp_time(stream.config.clock_rate, now - shared.epoch),
                    stream.packets,
                    stream.octets,
                );
                send(shared, &report);
            }
        }
        let mut sent = 0;
        while sent < BURST_PACKETS
            && state
                .streams
                .iter_mut()
                .any(|s| s.next_packet(now, shared.delay(), &mut packet))
        {
            send(shared, &packet);
            sent += 1;
        }
        let wake_at = if state.streams.iter().any(Stream::has_work) {
            now + BURST_INTERVAL
        } else {
            state
                .streams
                .iter()
                .filter(|s| s.last_frame >= 0)
                .flat_map(|s| {
                    let nudge = s.nudge_at(shared.delay()).map(|n| n.2);
                    [Some(s.next_report), nudge]
                })
                .flatten()
                .min()
                .unwrap_or(now + REPORT_INTERVAL)
        };
        let wait = Duration::from_nanos(wake_at.saturating_sub(now_ns()));
        if sent == BURST_PACKETS {
            // Pacing: do not let a new frame cut the gap short.
            drop(state);
            std::thread::sleep(wait);
            state = shared.lock();
        } else if !wait.is_zero() {
            state = match shared.work.wait_timeout(state, wait) {
                Ok((state, _)) => state,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
    }
}

fn send(shared: &Shared, packet: &[u8]) {
    if let Err(error) = shared.socket.send(packet) {
        // Lost packets get resent when the receiver asks for them.
        trace!("UDP send failed: {error}");
    }
}

fn receive_loop(shared: &Shared) {
    let mut buffer = [0u8; 2048];
    while !shared.stop.load(Ordering::Relaxed) {
        let Ok(len) = shared.socket.recv(&mut buffer) else {
            continue;
        };
        let now = now_ns();
        let ntp_now = shared.ntp(now);
        let mut state = shared.lock();
        for stream in &mut state.streams {
            let config = &stream.config;
            let feedback = wire::parse_rtcp(
                &buffer[..len],
                config.sender_ssrc,
                config.receiver_ssrc,
                stream.last_frame,
            );
            let Some(feedback) = feedback else {
                debug!(len, "malformed RTCP packet");
                break;
            };
            stream.on_feedback(&feedback, now, ntp_now);
        }
        state.last_heard = now;
        let work = state.streams.iter().any(Stream::has_work);
        drop(state);
        if work {
            shared.work.notify_one();
        }
    }
}

/// Marks packets as interactive video, which Wi-Fi maps to its video queue.
fn prioritize(socket: &UdpSocket) {
    use std::os::fd::AsRawFd;
    let dscp_af41: libc::c_int = 34 << 2;
    // SAFETY: the pointer and length describe a live c_int for the whole call.
    let result = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::IPPROTO_IP,
            libc::IP_TOS,
            (&raw const dscp_af41).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if result != 0 {
        warn!(
            "cannot set packet priority: {}",
            std::io::Error::last_os_error()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream() -> Stream {
        Stream::new(StreamConfig {
            kind: Kind::Video,
            payload_type: 96,
            sender_ssrc: 1,
            receiver_ssrc: 2,
            clock_rate: 90_000,
            aes_key: [0; 16],
            aes_iv_mask: [0; 16],
        })
    }

    fn frame(captured: u64, key_frame: bool, len: usize) -> EncodedFrame {
        EncodedFrame {
            kind: Kind::Video,
            captured,
            key_frame,
            data: vec![0; len],
        }
    }

    fn drain(s: &mut Stream, now: u64) -> usize {
        let mut out = Vec::new();
        let mut n = 0;
        while s.has_work() && s.next_packet(now, 120 * MS, &mut out) {
            n += 1;
        }
        n
    }

    #[test]
    fn stream_must_start_with_a_key_frame() {
        let mut s = stream();
        assert!(!s.enqueue(frame(1, false, 10), 1, 0));
        assert!(s.enqueue(frame(2, true, 10), 2, 0));
        assert!(s.enqueue(frame(3, false, 10), 3, 0));
    }

    #[test]
    fn nack_resends_only_after_a_round_trip() {
        let mut s = stream();
        s.rtt = 10 * MS;
        s.enqueue(frame(1, true, 4000), 1, 0);
        assert_eq!(drain(&mut s, 100 * MS), 3);
        let nack = Feedback {
            nacks: vec![Nack::Packet(0, 1)],
            ..Default::default()
        };
        s.on_feedback(&nack, 105 * MS, 0);
        assert_eq!(drain(&mut s, 105 * MS), 0);
        s.on_feedback(&nack, 111 * MS, 0);
        s.on_feedback(&nack, 111 * MS, 0);
        assert_eq!(drain(&mut s, 111 * MS), 1);
        assert_eq!(s.stats.retransmitted, 1);
    }

    #[test]
    fn checkpoint_and_acks_release_frames() {
        let mut s = stream();
        for i in 0..4 {
            s.enqueue(frame(i + 1, i == 0, 10), i + 1, 0);
        }
        s.on_feedback(
            &Feedback {
                checkpoint: Some(0),
                acks: vec![2],
                ..Default::default()
            },
            10,
            0,
        );
        assert_eq!(s.frames.iter().filter(|f| !f.acked).count(), 2);
        assert_eq!(s.oldest_unacked_age(102), 100);
        assert_eq!(s.stats.deliver_us.len(), 2);
        s.on_feedback(
            &Feedback {
                checkpoint: Some(3),
                ..Default::default()
            },
            10,
            0,
        );
        assert!(s.frames.is_empty());
        assert_eq!(s.stats.deliver_us.len(), 4);
    }

    #[test]
    fn running_out_of_frame_ids_asks_for_a_key_frame() {
        let mut s = stream();
        for i in 0..MAX_UNACKED_FRAMES as u64 {
            assert!(s.enqueue(frame(i + 1, i == 0, 10), i + 1, 0));
        }
        assert!(!s.enqueue(frame(500, false, 10), 500, 0));
        assert!(s.needs_key_frame);
    }

    #[test]
    fn silent_receiver_gets_the_last_packet_again() {
        let mut s = stream();
        s.enqueue(frame(1, true, 4000), 1, 0);
        drain(&mut s, 100 * MS);
        let mut out = Vec::new();
        assert!(!s.next_packet(105 * MS, 120 * MS, &mut out));
        assert!(s.next_packet(106 * MS, 120 * MS, &mut out));
        assert_eq!(out[15], 2);
    }

    #[test]
    fn timestamps_always_move_forward() {
        let mut s = stream();
        s.enqueue(frame(1000, true, 1), 1, 0);
        s.enqueue(frame(1000, false, 1), 2, 0);
        assert!(s.frames[1].rtp_timestamp > s.frames[0].rtp_timestamp);
    }
}
