// SPDX-License-Identifier: GPL-3.0-only
// Parts: Copyright (C) 2026 The RustPlay contributors

//! Says in the parameters of an H.264 stream which colours it has. Intel's and AMD's encoders
//! leave that out, and a TV that gets the screen over AirPlay then takes the darkest grey of
//! video for grey instead of black, which looks like a white veil.

/// Reads bits, most significant first, and nothing but zeros past the end.
struct Bits<'a>(&'a [u8], usize);

impl Bits<'_> {
    fn take(&mut self, count: usize) -> u32 {
        (0..count).fold(0, |value, _| {
            let byte = self.0.get(self.1 / 8).copied().unwrap_or(0);
            let bit = byte >> (7 - self.1 % 8) & 1;
            self.1 += 1;
            value << 1 | u32::from(bit)
        })
    }

    /// A number in the exponential code of H.264.
    fn number(&mut self) -> u32 {
        let mut zeros = 0;
        while zeros < 31 && self.take(1) == 0 {
            zeros += 1;
        }
        (1 << zeros) - 1 + self.take(zeros)
    }
}

/// Goes to where the description of the picture starts. Nothing for streams that no encoder
/// of ours makes.
fn find(bits: &mut Bits) -> Option<()> {
    bits.take(8);
    let profile = bits.take(8);
    bits.take(16);
    bits.number();
    if [100, 110, 122, 244, 44, 83, 86, 118, 128].contains(&profile) {
        if bits.number() == 3 {
            bits.take(1);
        }
        bits.number();
        bits.number();
        bits.take(1);
        if bits.take(1) == 1 {
            // Scaling lists.
            return None;
        }
    }
    bits.number();
    match bits.number() {
        0 => {
            bits.number();
        }
        1 => return None,
        _ => {}
    }
    bits.number();
    bits.take(1);
    bits.number();
    bits.number();
    if bits.take(1) == 0 {
        bits.take(1);
    }
    bits.take(1);
    if bits.take(1) == 1 {
        for _ in 0..4 {
            bits.number();
        }
    }
    (bits.1 < bits.0.len() * 8).then_some(())
}

/// The parameters `sps`, saying that the colours are those of HDTV in the full range from 0 to
/// 255, as Apple's own devices send them.
pub fn full_range(sps: &[u8]) -> Vec<u8> {
    describe(sps).unwrap_or_else(|| sps.to_vec())
}

fn describe(sps: &[u8]) -> Option<Vec<u8>> {
    // Without the bytes that keep the data from looking like a start code.
    let mut plain = Vec::with_capacity(sps.len());
    for &byte in sps {
        if !(byte == 3 && plain.ends_with(&[0, 0])) {
            plain.push(byte);
        }
    }
    // Ends with a one and zeros up to the end of the byte.
    let last = plain.iter().rposition(|b| *b != 0)?;
    plain.truncate(last + 1);
    let end = plain.len() * 8 - 1 - plain[last].trailing_zeros() as usize;

    let mut bits = Bits(&plain, 0);
    find(&mut bits)?;
    let mut out: Vec<bool> = Vec::new();
    let copy = |out: &mut Vec<bool>, from: usize, to: usize| {
        let mut bits = Bits(&plain, from);
        out.extend((from..to).map(|_| bits.take(1) == 1));
    };
    let described = bits.take(1) == 1;
    copy(&mut out, 0, bits.1 - 1);
    out.push(true);
    if described {
        let start = bits.1;
        if bits.take(1) == 1 && bits.take(8) == 255 {
            bits.take(32);
        }
        if bits.take(1) == 1 {
            bits.take(1);
        }
        copy(&mut out, start, bits.1);
        if bits.take(1) == 1 {
            bits.take(4);
            if bits.take(1) == 1 {
                bits.take(24);
            }
        }
    } else {
        // No shape of pixels, no overscan.
        out.extend([false; 2]);
    }
    // Any kind of video, full range, and three times BT.709.
    let colours = 1 << 29 | 0b101 << 26 | 1 << 25 | 1 << 24 | 0x01_01_01_u32;
    out.extend((0..30).rev().map(|n| colours >> n & 1 == 1));
    if described {
        if bits.1 > end {
            return None;
        }
        copy(&mut out, bits.1, end);
    } else {
        // None of the rest: places of colours, times, buffers, fields, limits.
        out.extend([false; 6]);
    }
    out.push(true);

    let mut sealed: Vec<u8> = Vec::with_capacity(sps.len() + 8);
    let mut zeros = 0;
    for bits in out.chunks(8) {
        let byte = (0..8).fold(0, |byte, n| {
            byte << 1 | u8::from(bits.get(n).copied().unwrap_or(false))
        });
        if zeros >= 2 && byte <= 3 {
            sealed.push(3);
            zeros = 0;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        sealed.push(byte);
    }
    Some(sealed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From an Intel encoder.
    const INTEL: [u8; 33] = [
        0x27, 0x64, 0x00, 0x2a, 0xac, 0x11, 0x12, 0x80, 0x78, 0x02, 0x27, 0xe5, 0xff, 0xc0, 0x00,
        0x40, 0x00, 0x44, 0x00, 0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x01, 0xe2, 0x76, 0x82,
        0x01, 0x0b, 0x80,
    ];

    #[test]
    fn colours_are_described_once() {
        let once = full_range(&INTEL);
        assert_ne!(once, INTEL);
        // A second time there is a description already, and it is replaced.
        assert_eq!(full_range(&once), once);
        assert_eq!(once[..4], INTEL[..4]);
    }

    #[test]
    fn what_we_cannot_read_stays() {
        for broken in [&[][..], &[0x67], &[0x67, 100, 0, 42, 0xff], &[0; 40]] {
            assert_eq!(full_range(broken), broken);
        }
    }
}
