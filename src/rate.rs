// SPDX-License-Identifier: GPL-3.0-only

//! Picks the video bitrate from how well the network keeps up.

/// Seconds of clean delivery before trying a higher bitrate.
const PATIENCE: u32 = 5;
const MIN_KBPS: u32 = 2_000;

pub struct RateControl {
    current: u32,
    max: u32,
    clean: u32,
}

impl RateControl {
    pub fn new(max: u32) -> Self {
        Self {
            current: max,
            max,
            clean: 0,
        }
    }

    /// Call once a second. Returns the new bitrate if it should change. Steps are large
    /// and rare, because the encoder may answer each with a costly key frame.
    pub fn update(&mut self, skipped: bool, resent: u32, frames: u32) -> Option<u32> {
        // A few resent packets are normal on Wi-Fi; several per frame mean overload.
        let overloaded = skipped || (frames > 0 && resent > frames * 3);
        let next = if overloaded {
            self.clean = 0;
            self.current * 7 / 10
        } else {
            self.clean += 1;
            if self.clean < PATIENCE {
                return None;
            }
            self.clean = 0;
            self.current * 13 / 10
        };
        let next = next.clamp(MIN_KBPS.min(self.max), self.max);
        if next == self.current {
            return None;
        }
        self.current = next;
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backs_off_at_once_and_recovers_slowly() {
        let mut rate = RateControl::new(10_000);
        assert_eq!(rate.update(true, 0, 60), Some(7_000));
        for _ in 0..PATIENCE - 1 {
            assert_eq!(rate.update(false, 0, 60), None);
        }
        assert_eq!(rate.update(false, 0, 60), Some(9_100));
    }

    #[test]
    fn stays_within_limits() {
        let mut rate = RateControl::new(3_000);
        assert_eq!(rate.update(false, 10, 60), None);
        assert_eq!(rate.update(true, 0, 60), Some(2_100));
        assert_eq!(rate.update(true, 0, 60), Some(2_000));
        assert_eq!(rate.update(true, 0, 60), None);
    }

    #[test]
    fn heavy_resending_counts_as_overload() {
        assert_eq!(RateControl::new(10_000).update(false, 500, 60), Some(7_000));
    }
}
