// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Parts: Copyright (C) 2026 The RustPlay contributors

//! Sends the screen to an AirPlay 2 TV. It shows each picture at the time written on it, on
//! our clock, so the delay is ours to choose. Formats follow
//! [omarchy-airplay](https://github.com/jonspinks/omarchy-airplay).

#[cfg(feature = "appletv")]
mod appletv;
#[cfg(not(feature = "appletv"))]
#[path = "no_appletv.rs"]
mod appletv;
mod body;
mod clock;
mod control;
mod pairing;
mod search;
mod sender;
mod session;
mod sound;
mod sps;
mod tv;

use std::time::Duration;

pub use pairing::{Refused, Stranger};
pub use search::{Device, discover};
pub use sender::Sender;
pub use session::Session;
pub use tv::{Tv, is_paired};

pub const PORT: u16 = 7000;
/// From capture to being heard. Less than this breaks up over wifi, others found.
pub const SOUND_DELAY: Duration = Duration::from_millis(200);
/// A bit of `features`: the TV can protect what it gets with Apple's FairPlay.
const FAIRPLAY: u32 = 14;

fn has(features: u64, bit: u32) -> bool {
    features >> bit & 1 == 1
}

/// The TV needs something that is not there, so trying again does not help.
#[derive(Debug)]
pub struct Unsupported(&'static str);

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "this receiver is not supported: {}", self.0)
    }
}

impl std::error::Error for Unsupported {}
