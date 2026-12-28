// SPDX-License-Identifier: GPL-3.0-only

//! What the engine tells about itself.

use super::Options;
use super::route::{Protocol, Purpose};
use crate::capture::Source;

/// What connecting is busy with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Searching for the TV on the network.
    Finding,
    Opening,
    /// The page on the TV is loading.
    Waiting,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    Connecting,
    NeedsPin,
    Casting,
    /// Until this many seconds after 1970.
    Reconnecting(i64),
    Stopped(&'static str, String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub stage: Stage,
    pub source: Source,
    pub sound_on_tv: bool,
    /// The one in use, or being tried.
    pub protocol: Option<Protocol>,
    /// What was asked for. None is for the best one that works.
    pub wanted: Option<Protocol>,
    /// Did not work when it was switched to, and why, so the one before came back.
    pub failed: Option<(Protocol, &'static str)>,
    /// None if the protocol was chosen by hand.
    pub purpose: Option<Purpose>,
    /// Was asked for, but none of its protocols worked, so all is as before.
    pub failed_purpose: Option<Purpose>,
    /// Another one that may be better, once the current one went badly for a while.
    pub suggested: Option<Protocol>,
    /// Matters only while connecting.
    pub step: Step,
    /// Only while casting.
    pub quality: Option<Quality>,
}

impl Status {
    pub fn new(options: &Options) -> Self {
        Self {
            stage: Stage::Connecting,
            source: options.source.clone(),
            sound_on_tv: options.sound_on_tv,
            protocol: options.route.protocol,
            wanted: options.route.protocol,
            failed: None,
            purpose: options.route.purpose(),
            failed_purpose: None,
            suggested: None,
            step: Step::Opening,
            quality: None,
        }
    }
}

/// How well it goes, measured over a second.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Quality {
    /// Pictures per second. A still screen needs only a few.
    pub fps: u32,
    /// From capture to the picture being on the TV, without the way through the network.
    /// Most TVs do not tell.
    pub delay_ms: Option<u32>,
}
