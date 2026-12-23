//! Wraps H.264 in fragmented MP4, one picture per fragment, which is what the media player
//! of a browser takes from a script.

use anyhow::{Context, Result, ensure};

const TIMESCALE: u32 = 90_000;
/// Each picture claims to last this long and is cut short by the next one. So the player
/// always has something to show, however long the screen stays still.
const DURATION: u32 = 2 * TIMESCALE;

pub struct Muxer {
    sps: Vec<u8>,
    pps: Vec<u8>,
    size: (u32, u32),
    /// Capture time of the first picture, in nanoseconds.
    start: u64,
    sequence: u32,
}

/// The parts of an H.264 byte stream between start codes.
fn units(data: &[u8]) -> impl Iterator<Item = &[u8]> {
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

fn kind(unit: &[u8]) -> u8 {
    unit[0] & 0x1f
}

fn boxed(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let len = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
    let mut out = Vec::with_capacity(len);
    out.extend((len as u32).to_be_bytes());
    out.extend(name);
    for part in parts {
        out.extend(*part);
    }
    out
}

fn numbers(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

const MATRIX: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];

impl Muxer {
    /// Needs a key frame, which holds the parameters of the stream.
    pub fn new(key_frame: &[u8], size: (u32, u32), captured: u64) -> Result<Self> {
        let find = |k: u8| {
            units(key_frame)
                .find(|u| kind(u) == k)
                .map(<[u8]>::to_vec)
                .context("the key frame has no parameters")
        };
        let (sps, pps) = (find(7)?, find(8)?);
        ensure!(sps.len() >= 4, "bad parameters");
        Ok(Self {
            sps,
            pps,
            size,
            start: captured,
            sequence: 0,
        })
    }

    pub fn content_type(&self) -> String {
        let [_, a, b, c, ..] = self.sps[..] else {
            unreachable!("checked in `new`")
        };
        format!("video/mp4; codecs=\"avc1.{a:02x}{b:02x}{c:02x}\"")
    }

    /// The part that comes before any picture.
    pub fn header(&self) -> Vec<u8> {
        let (width, height) = self.size;
        let mvhd = [
            numbers(&[0, 0, 0, TIMESCALE, 0, 0x10000, 0x0100_0000, 0, 0]),
            numbers(&MATRIX),
            numbers(&[0, 0, 0, 0, 0, 0, 2]),
        ]
        .concat();
        let tkhd = [
            numbers(&[3, 0, 0, 1, 0, 0, 0, 0, 0, 0]),
            numbers(&MATRIX),
            numbers(&[width << 16, height << 16]),
        ]
        .concat();
        let hdlr = [&numbers(&[0, 0])[..], b"vide", &numbers(&[0, 0, 0]), b"\0"].concat();
        let mut avcc = vec![1, self.sps[1], self.sps[2], self.sps[3], 0xff, 0xe1];
        avcc.extend((self.sps.len() as u16).to_be_bytes());
        avcc.extend(&self.sps);
        avcc.push(1);
        avcc.extend((self.pps.len() as u16).to_be_bytes());
        avcc.extend(&self.pps);
        let mut avc1 = numbers(&[0, 1, 0, 0, 0, 0, width << 16 | height]);
        avc1.extend(numbers(&[0x48_0000, 0x48_0000, 0]));
        avc1.extend(1u16.to_be_bytes());
        avc1.extend([0; 32]);
        avc1.extend([0, 0x18, 0xff, 0xff]);
        let stbl = boxed(
            b"stbl",
            &[
                &boxed(
                    b"stsd",
                    &[
                        &numbers(&[0, 1]),
                        &boxed(b"avc1", &[&avc1, &boxed(b"avcC", &[&avcc])]),
                    ],
                ),
                &boxed(b"stts", &[&numbers(&[0, 0])]),
                &boxed(b"stsc", &[&numbers(&[0, 0])]),
                &boxed(b"stsz", &[&numbers(&[0, 0, 0])]),
                &boxed(b"stco", &[&numbers(&[0, 0])]),
            ],
        );
        let dinf = boxed(
            b"dinf",
            &[&boxed(
                b"dref",
                &[&numbers(&[0, 1]), &boxed(b"url ", &[&numbers(&[1])])],
            )],
        );
        let minf = boxed(
            b"minf",
            &[&boxed(b"vmhd", &[&numbers(&[1, 0, 0])]), &dinf, &stbl],
        );
        let mdia = boxed(
            b"mdia",
            &[
                &boxed(b"mdhd", &[&numbers(&[0, 0, 0, TIMESCALE, 0, 0x55c4_0000])]),
                &boxed(b"hdlr", &[&hdlr]),
                &minf,
            ],
        );
        let moov = boxed(
            b"moov",
            &[
                &boxed(b"mvhd", &[&mvhd]),
                &boxed(b"trak", &[&boxed(b"tkhd", &[&tkhd]), &mdia]),
                &boxed(
                    b"mvex",
                    &[&boxed(b"trex", &[&numbers(&[0, 1, 1, 0, 0, 0])])],
                ),
            ],
        );
        let ftyp = boxed(b"ftyp", &[b"iso5", &numbers(&[512]), b"iso5iso6mp41"]);
        [ftyp, moov].concat()
    }

    pub fn fragment(&mut self, data: &[u8], key_frame: bool, captured: u64) -> Vec<u8> {
        self.sequence += 1;
        let time = captured.saturating_sub(self.start) / 1000 * 9 / 100;
        let mut picture = Vec::with_capacity(data.len() + 16);
        // The parameters are in the header, and access unit marks are of no use here.
        for unit in units(data).filter(|u| !matches!(kind(u), 7..=9)) {
            picture.extend((unit.len() as u32).to_be_bytes());
            picture.extend(unit);
        }
        let flags = if key_frame { 0x0200_0000 } else { 0x0101_0000 };
        let moof = |offset: u32| {
            let tfdt = [&numbers(&[0x0100_0000])[..], &time.to_be_bytes()].concat();
            // Data offset, duration, size and flags are given.
            let trun = numbers(&[0x701, 1, offset, DURATION, picture.len() as u32, flags]);
            boxed(
                b"moof",
                &[
                    &boxed(b"mfhd", &[&numbers(&[0, self.sequence])]),
                    &boxed(
                        b"traf",
                        &[
                            &boxed(b"tfhd", &[&numbers(&[0x2_0000, 1])]),
                            &boxed(b"tfdt", &[&tfdt]),
                            &boxed(b"trun", &[&trun]),
                        ],
                    ),
                ],
            )
        };
        let offset = moof(0).len() as u32 + 8;
        [moof(offset), boxed(b"mdat", &[&picture])].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_are_found() {
        let data = [
            0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 0, 0, 0, 1, 0x65, 0, 3, 0, 0,
        ];
        let found: Vec<_> = units(&data).collect();
        assert_eq!(found, [&[0x67, 1][..], &[0x68], &[0x65, 0, 3]]);
        assert_eq!(units(&[1, 2, 3]).count(), 0);
    }

    #[test]
    fn boxes_add_up() {
        let key = [
            0, 0, 0, 1, 0x67, 100, 0, 42, 7, 0, 0, 1, 0x68, 5, 0, 0, 1, 0x65, 9, 9,
        ];
        let mut muxer = Muxer::new(&key, (1920, 1080), 1_000_000_000).unwrap();
        assert_eq!(muxer.content_type(), "video/mp4; codecs=\"avc1.64002a\"");
        let out = [
            muxer.header(),
            muxer.fragment(&key, true, 1_000_000_000),
            muxer.fragment(&key, false, 2_000_000_000),
        ]
        .concat();
        let (mut names, mut i) = (Vec::new(), 0);
        while i < out.len() {
            let len = u32::from_be_bytes(out[i..i + 4].try_into().unwrap()) as usize;
            names.push(String::from_utf8_lossy(&out[i + 4..i + 8]).into_owned());
            i += len;
        }
        assert_eq!(i, out.len());
        assert_eq!(names, ["ftyp", "moov", "moof", "mdat", "moof", "mdat"]);
        assert!(out.ends_with(&[0, 0, 0, 3, 0x65, 9, 9]));
        assert!(Muxer::new(&key[12..], (1920, 1080), 0).is_err());
    }
}
