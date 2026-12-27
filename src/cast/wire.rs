// SPDX-License-Identifier: GPL-3.0-only AND BSD-3-Clause

//! Cast Streaming wire format: frame encryption, RTP packets and RTCP reports.
//!
//! Follows Open Screen's `cast/streaming/impl` (rtp_defines.h, frame_crypto.cc,
//! compound_rtcp_parser.cc), the reference implementation of the protocol.

use aes::cipher::{KeyIvInit, StreamCipher};

type AesCtr = ctr::Ctr128BE<aes::Aes128>;

/// 1500-byte Ethernet MTU minus IPv4 and UDP headers.
const MAX_PACKET_SIZE: usize = 1472;
const RTP_HEADER_SIZE: usize = 19;
const LATENCY_EXTENSION_SIZE: usize = 4;
pub const MAX_PAYLOAD_SIZE: usize = MAX_PACKET_SIZE - RTP_HEADER_SIZE - LATENCY_EXTENSION_SIZE;

const ALL_PACKETS_LOST: u16 = 0xffff;
const CAST: u32 = u32::from_be_bytes(*b"CAST");
const CST2: u32 = u32::from_be_bytes(*b"CST2");

/// Encrypts one whole frame in place. The nonce depends on the frame ID only.
pub fn encrypt_frame(key: &[u8; 16], iv_mask: &[u8; 16], frame_id: u32, data: &mut [u8]) {
    let mut nonce = [0u8; 16];
    nonce[8..12].copy_from_slice(&frame_id.to_be_bytes());
    for (n, m) in nonce.iter_mut().zip(iv_mask) {
        *n ^= m;
    }
    AesCtr::new(key.into(), &nonce.into()).apply_keystream(data);
}

pub fn packet_count(frame_len: usize) -> usize {
    frame_len.div_ceil(MAX_PAYLOAD_SIZE).max(1)
}

pub struct RtpPacket<'a> {
    pub payload_type: u8,
    pub sequence: u16,
    pub rtp_timestamp: u32,
    pub ssrc: u32,
    pub key_frame: bool,
    pub frame_id: u32,
    pub referenced_frame_id: u32,
    pub packet_id: u16,
    /// Tells the receiver to change its playout delay from this frame on.
    pub new_delay_ms: Option<u16>,
    /// The complete encrypted frame this packet carries a slice of.
    pub frame: &'a [u8],
}

impl RtpPacket<'_> {
    pub fn write(&self, out: &mut Vec<u8>) {
        let last = packet_count(self.frame.len()) as u16 - 1;
        let start = usize::from(self.packet_id) * MAX_PAYLOAD_SIZE;
        let end = (start + MAX_PAYLOAD_SIZE).min(self.frame.len());
        let marker = if self.packet_id == last { 0x80 } else { 0 };
        const HAS_REFERENCE: u8 = 0x40;

        out.clear();
        out.extend([0x80, marker | self.payload_type]);
        out.extend(self.sequence.to_be_bytes());
        out.extend(self.rtp_timestamp.to_be_bytes());
        out.extend(self.ssrc.to_be_bytes());
        // An extension belongs in the first packet of a frame only.
        let delay = self.new_delay_ms.filter(|_| self.packet_id == 0);
        let extensions = u8::from(delay.is_some());
        out.push(if self.key_frame { 0x80 } else { 0 } | HAS_REFERENCE | extensions);
        out.push(self.frame_id as u8);
        out.extend(self.packet_id.to_be_bytes());
        out.extend(last.to_be_bytes());
        out.push(self.referenced_frame_id as u8);
        if let Some(delay) = delay {
            // Type 1 in the top 6 bits, then the size of the value.
            out.extend((1u16 << 10 | 2).to_be_bytes());
            out.extend(delay.to_be_bytes());
        }
        out.extend(&self.frame[start..end]);
    }
}

pub fn sender_report(ssrc: u32, ntp: u64, rtp: u32, packets: u32, octets: u32) -> [u8; 28] {
    let mut p = [0u8; 28];
    p[0] = 0x80;
    p[1] = 200;
    p[2..4].copy_from_slice(&6u16.to_be_bytes());
    p[4..8].copy_from_slice(&ssrc.to_be_bytes());
    p[8..16].copy_from_slice(&ntp.to_be_bytes());
    p[16..20].copy_from_slice(&rtp.to_be_bytes());
    p[20..24].copy_from_slice(&packets.to_be_bytes());
    p[24..28].copy_from_slice(&octets.to_be_bytes());
    p
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Nack {
    Packet(i64, u16),
    WholeFrame(i64),
}

/// What one RTCP packet from the receiver says about one of our streams.
#[derive(Debug, Default, PartialEq)]
pub struct Feedback {
    /// Every frame up to and including this one has arrived.
    pub checkpoint: Option<i64>,
    pub playout_delay_ms: u16,
    /// Frames past the checkpoint that have arrived as well.
    pub acks: Vec<i64>,
    pub nacks: Vec<Nack>,
    pub picture_lost: bool,
    /// How late each picture was shown, in milliseconds; 0 is on time. Only from
    /// receivers that keep an event log.
    pub shown_late_ms: Vec<u16>,
    /// (middle 32 bits of the last sender report's NTP time, delay since then in 1/65536 s)
    pub last_report: Option<(u32, u32)>,
}

/// Parses a compound RTCP packet. Returns `None` if it is malformed.
/// `last_frame` is the newest frame sent, used to expand 8-bit frame IDs.
pub fn parse_rtcp(
    mut data: &[u8],
    sender_ssrc: u32,
    receiver_ssrc: u32,
    last_frame: i64,
) -> Option<Feedback> {
    let mut out = Feedback::default();
    while !data.is_empty() {
        let header = take(&mut data, 4)?;
        if header[0] >> 6 != 2 {
            return None;
        }
        let subtype = header[0] & 0x1f;
        let len = usize::from(u16::from_be_bytes([header[2], header[3]])) * 4;
        let mut body = take(&mut data, len)?;
        match (header[1], subtype) {
            (201, blocks) => {
                if be32(&mut body)? != receiver_ssrc {
                    continue;
                }
                for _ in 0..blocks {
                    let mut block = take(&mut body, 24)?;
                    if be32(&mut block)? == sender_ssrc {
                        take(&mut block, 12)?;
                        let id = be32(&mut block)?;
                        let delay = be32(&mut block)?;
                        out.last_report = (id != 0).then_some((id, delay));
                    }
                }
            }
            (204, 2) => {
                if be32(&mut body)? == receiver_ssrc && be32(&mut body)? == CAST {
                    parse_event_log(body, &mut out)?;
                }
            }
            (206, 1) => {
                if be32(&mut body)? == receiver_ssrc && be32(&mut body)? == sender_ssrc {
                    out.picture_lost = true;
                }
            }
            (206, 15) => {
                if be32(&mut body)? != receiver_ssrc || be32(&mut body)? != sender_ssrc {
                    continue;
                }
                parse_cast_feedback(body, last_frame, &mut out)?;
            }
            _ => {}
        }
    }
    Some(out)
}

fn parse_event_log(mut body: &[u8], out: &mut Feedback) -> Option<()> {
    while !body.is_empty() {
        let head = take(&mut body, 8)?;
        for _ in 0..=head[4] {
            let event = take(&mut body, 4)?;
            // 2, 6 and 12: played out, as audio, as video and in the unified numbering.
            if matches!(event[2] >> 4, 2 | 6 | 12) {
                let late = i16::from_be_bytes([event[0], event[1]]);
                out.shown_late_ms.push(late.max(0) as u16);
            }
        }
    }
    Some(())
}

fn parse_cast_feedback(mut body: &[u8], last_frame: i64, out: &mut Feedback) -> Option<()> {
    if be32(&mut body)? != CAST {
        return None;
    }
    let head = take(&mut body, 4)?;
    let checkpoint = last_frame - i64::from((last_frame as u8).wrapping_sub(head[0]));
    out.checkpoint = Some(checkpoint);
    out.playout_delay_ms = u16::from_be_bytes([head[2], head[3]]);
    for _ in 0..head[1] {
        let loss = take(&mut body, 4)?;
        let ahead = loss[0].wrapping_sub(checkpoint as u8);
        let frame = checkpoint + if ahead == 0 { 256 } else { i64::from(ahead) };
        let packet = u16::from_be_bytes([loss[1], loss[2]]);
        if packet == ALL_PACKETS_LOST {
            out.nacks.push(Nack::WholeFrame(frame));
            continue;
        }
        out.nacks.push(Nack::Packet(frame, packet));
        for bit in 0..8 {
            if loss[3] >> bit & 1 == 1 {
                let packet = packet.checked_add(bit + 1)?;
                out.nacks.push(Nack::Packet(frame, packet));
            }
        }
    }
    // The frame-level ACK vector is optional.
    if body.len() < 6 || be32(&mut body)? != CST2 {
        return Some(());
    }
    let octets = take(&mut body, 2)?[1];
    for (i, byte) in take(&mut body, octets.into())?.iter().enumerate() {
        for bit in 0..8 {
            if byte >> bit & 1 == 1 {
                out.acks.push(checkpoint + 2 + i as i64 * 8 + bit);
            }
        }
    }
    Some(())
}

fn take<'a>(data: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = data.split_at_checked(n)?;
    *data = tail;
    Some(head)
}

fn be32(data: &mut &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(take(data, 4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RX: u32 = 2;
    const TX: u32 = 1;

    fn cast_feedback(checkpoint: u8, losses: &[[u8; 4]], acks: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend(RX.to_be_bytes());
        body.extend(TX.to_be_bytes());
        body.extend(b"CAST");
        body.extend([checkpoint, losses.len() as u8, 0, 120]);
        losses.iter().for_each(|l| body.extend(l));
        if !acks.is_empty() {
            body.extend(b"CST2");
            body.extend([0, acks.len() as u8]);
            body.extend(acks);
        }
        assert_eq!(body.len() % 4, 0);
        let mut packet = vec![0x8f, 206];
        packet.extend((body.len() as u16 / 4).to_be_bytes());
        packet.extend(body);
        packet
    }

    #[test]
    fn frame_split_into_packets_reassembles() {
        let frame: Vec<u8> = (0..MAX_PAYLOAD_SIZE * 2 + 5).map(|i| i as u8).collect();
        assert_eq!(packet_count(frame.len()), 3);
        let mut joined: Vec<u8> = Vec::new();
        let mut out = Vec::new();
        for packet_id in 0..3 {
            RtpPacket {
                payload_type: 96,
                sequence: 7,
                rtp_timestamp: 1,
                ssrc: TX,
                key_frame: true,
                frame_id: 0x1ff,
                referenced_frame_id: 0x1ff,
                packet_id,
                new_delay_ms: None,
                frame: &frame,
            }
            .write(&mut out);
            assert!(out.len() <= MAX_PACKET_SIZE);
            assert_eq!(out[1], if packet_id == 2 { 0xe0 } else { 0x60 });
            assert_eq!(out[12..19], [0xc0, 0xff, 0, packet_id as u8, 0, 2, 0xff]);
            joined.extend(&out[RTP_HEADER_SIZE..]);
        }
        assert_eq!(joined, frame);
    }

    #[test]
    fn delay_change_travels_in_the_first_packet() {
        let frame = vec![7u8; MAX_PAYLOAD_SIZE + 1];
        let mut packet = RtpPacket {
            payload_type: 96,
            sequence: 0,
            rtp_timestamp: 0,
            ssrc: TX,
            key_frame: false,
            frame_id: 1,
            referenced_frame_id: 0,
            packet_id: 0,
            new_delay_ms: Some(90),
            frame: &frame,
        };
        let mut out = Vec::new();
        packet.write(&mut out);
        assert_eq!(out[12], 0x41);
        assert_eq!(out[19..24], [4, 2, 0, 90, 7]);
        assert_eq!(out.len(), MAX_PACKET_SIZE);
        packet.packet_id = 1;
        packet.write(&mut out);
        assert_eq!((out[12], out.len()), (0x40, RTP_HEADER_SIZE + 1));
    }

    #[test]
    fn event_log_says_how_late_pictures_were_shown() {
        let mut p = vec![0x82, 204, 0, 6];
        p.extend(RX.to_be_bytes());
        p.extend(b"CAST");
        p.extend([0, 0, 0, 1, 1, 0, 0, 0]);
        p.extend([0, 5, 0xc0, 0]); // played out, 5 ms late
        p.extend([0, 9, 0xb0, 0]); // acknowledged
        let f = parse_rtcp(&p, TX, RX, 0).unwrap();
        assert_eq!(f.shown_late_ms, [5]);
        assert_eq!(parse_rtcp(&p[..p.len() - 1], TX, RX, 0), None);
    }

    #[test]
    fn empty_frame_still_takes_one_packet() {
        assert_eq!(packet_count(0), 1);
    }

    #[test]
    fn encryption_is_symmetric_and_differs_per_frame() {
        let (key, iv) = ([1; 16], [2; 16]);
        let (mut a, mut b) = (vec![0u8; 40], vec![0u8; 40]);
        encrypt_frame(&key, &iv, 0, &mut a);
        encrypt_frame(&key, &iv, 1, &mut b);
        assert_ne!(a, b);
        encrypt_frame(&key, &iv, 0, &mut a);
        assert_eq!(a, vec![0u8; 40]);
    }

    #[test]
    fn checkpoint_expands_across_the_8_bit_wrap() {
        let f = parse_rtcp(&cast_feedback(0xfe, &[], &[]), TX, RX, 0x202).unwrap();
        assert_eq!(f.checkpoint, Some(0x1fe));
        assert_eq!(f.playout_delay_ms, 120);
    }

    #[test]
    fn nothing_received_yet_is_checkpoint_minus_one() {
        let f = parse_rtcp(&cast_feedback(0xff, &[], &[]), TX, RX, 3).unwrap();
        assert_eq!(f.checkpoint, Some(-1));
    }

    #[test]
    fn nacks_and_acks() {
        let p = cast_feedback(10, &[[11, 0, 5, 0b101], [12, 0xff, 0xff, 0]], &[0b10, 1]);
        let f = parse_rtcp(&p, TX, RX, 25).unwrap();
        assert_eq!(
            f.nacks,
            [
                Nack::Packet(11, 5),
                Nack::Packet(11, 6),
                Nack::Packet(11, 8),
                Nack::WholeFrame(12)
            ]
        );
        assert_eq!(f.acks, [13, 20]);
    }

    #[test]
    fn other_streams_are_ignored_and_garbage_is_rejected() {
        let p = cast_feedback(10, &[], &[]);
        assert_eq!(parse_rtcp(&p, 99, RX, 25), Some(Feedback::default()));
        for cut in 1..p.len() {
            assert_eq!(parse_rtcp(&p[..cut], TX, RX, 25), None);
        }
    }
}
