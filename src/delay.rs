// SPDX-License-Identifier: GPL-3.0-only

//! Finds the shortest playout delay the network and the TV can keep up with.
//!
//! Nearly all of the delay is the time the TV holds each picture before showing it.
//! Too much feels sluggish; too little and pictures miss their moment.

/// Time the TV gets to decode a picture that has just arrived. Open Screen's receiver
/// assumes the same.
const DECODE_MS: u32 = 50;
const MAX_MS: u32 = 400;
const STEP_DOWN_MS: u32 = 10;
/// Lasting trouble climbs fast, a single bad second costs little.
const STEP_UP_MS: u32 = 30;
/// Seconds without trouble before trying a shorter delay.
const PATIENCE: u32 = 3;
/// Seconds to stay clear of a delay that turned out too short.
const MEMORY: u32 = 60;

pub struct DelayControl {
    current: u32,
    calm: u32,
    /// The shortest delay to try for now, and for how many more seconds.
    floor: (u32, u32),
}

impl DelayControl {
    pub fn new(start_ms: u32) -> Self {
        Self {
            current: start_ms.clamp(DECODE_MS, MAX_MS),
            calm: 0,
            floor: (0, 0),
        }
    }

    /// Call once a second with the capture-to-arrival times, in microseconds, and how many
    /// of the pictures the TV reports on it showed late. Returns the new delay if it should
    /// change.
    pub fn update(&mut self, arrive_us: &[u32], late: u32, shown: u32) -> Option<u32> {
        self.floor.1 = self.floor.1.saturating_sub(1);
        if self.floor.1 == 0 {
            self.floor.0 = 0;
        }
        // One picture in twenty may miss its moment: a rare hiccup is not worth making
        // the cursor slower all the time.
        let mut sorted = arrive_us.to_vec();
        sorted.sort_unstable();
        let slow = *sorted.get(sorted.len().checked_sub(1)? * 95 / 100)?;
        let needed = slow / 1000 + DECODE_MS;
        let next = if late * 20 > shown || needed > self.current {
            self.calm = 0;
            self.floor = (self.current + STEP_DOWN_MS, MEMORY);
            self.current + STEP_UP_MS
        } else {
            self.calm += 1;
            if self.calm < PATIENCE {
                return None;
            }
            self.calm = 0;
            // Never up from here: the floor only stops the descent.
            (self.current - STEP_DOWN_MS)
                .max(needed)
                .max(self.floor.0)
                .min(self.current)
        }
        .min(MAX_MS);
        (next != self.current).then(|| {
            self.current = next;
            next
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(control: &mut DelayControl, arrive_ms: u32, seconds: u32) -> u32 {
        for _ in 0..seconds {
            control.update(&[arrive_ms * 1000; 60], 0, 60);
        }
        control.current
    }

    #[test]
    fn creeps_down_to_what_delivery_needs() {
        let mut control = DelayControl::new(120);
        assert_eq!(settle(&mut control, 15, 3), 110);
        assert_eq!(settle(&mut control, 15, 60), 65);
    }

    #[test]
    fn steps_up_when_late_and_does_not_retry_at_once() {
        let mut control = DelayControl::new(80);
        assert_eq!(control.update(&[10_000; 60], 4, 60), Some(110));
        assert_eq!(settle(&mut control, 10, 50), 90);
        assert_eq!(settle(&mut control, 10, 60), 60);
    }

    #[test]
    fn lasting_slowness_climbs_and_stops_at_the_limit() {
        let mut control = DelayControl::new(100);
        assert_eq!(settle(&mut control, 150, 4), 220);
        assert_eq!(settle(&mut control, 5000, 20), MAX_MS);
        assert_eq!(control.update(&[], 0, 0), None);
    }

    #[test]
    fn ignores_a_rare_late_picture() {
        let mut arrive = [10_000; 60];
        arrive[7] = 300_000;
        let mut control = DelayControl::new(100);
        assert_eq!(control.update(&arrive, 1, 60), None);
        assert_eq!(control.current, 100);
    }
}
