// SPDX-License-Identifier: GPL-3.0-only

//! Stands in for the folder `airplay` in a build without the feature of that name. No
//! device is ever found, so nothing here can be reached further than that.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};

use crate::media::{EncodedFrame, FrameSink, SoundFormat};

pub const SOUND_DELAY: Duration = Duration::from_millis(200);

#[derive(Debug, Clone)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub model: String,
    pub software: String,
    pub addr: SocketAddr,
}

pub fn discover(_: Duration) -> Result<Vec<Device>> {
    Ok(Vec::new())
}

pub fn find(_: &str) -> Result<SocketAddr> {
    bail!("this build has no AirPlay")
}

pub fn is_paired(_: &str, _: SocketAddr) -> bool {
    false
}

macro_rules! errors {
    ($($name:ident)*) => {$(
        #[derive(Debug)]
        pub enum $name {}

        impl std::fmt::Display for $name {
            fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match *self {}
            }
        }

        impl std::error::Error for $name {}
    )*};
}
errors!(Refused Stranger Unsupported);

pub enum Tv {}

impl Tv {
    pub fn new(_: SocketAddr, _: bool, _: impl FnOnce() -> Result<String>) -> Result<Self> {
        bail!("this build has no AirPlay")
    }
}

pub enum Session {}

impl Session {
    pub fn open(tv: &Tv, _: &Arc<Sender>) -> Result<Self> {
        match *tv {}
    }

    pub fn check(&mut self) -> Result<()> {
        match *self {}
    }
}

#[derive(Default)]
pub struct Stats {
    pub frames: u32,
    pub key_frames: u32,
    pub bytes: usize,
    pub encode_us: Vec<u32>,
    pub send_us: Vec<u32>,
    pub late: u32,
}

pub enum Sender {}

impl Sender {
    pub fn new(tv: &Tv, _: Duration, _: (u32, u32), _: Option<Duration>) -> Arc<Self> {
        match *tv {}
    }

    pub fn has_sound(&self) -> bool {
        match *self {}
    }

    pub fn take_stats(&self) -> Stats {
        match *self {}
    }
}

impl FrameSink for Sender {
    fn push(&self, _: EncodedFrame) {
        match *self {}
    }

    fn congested(&self) -> bool {
        match *self {}
    }

    fn needs_key_frame(&self) -> bool {
        match *self {}
    }

    fn sound_format(&self) -> SoundFormat {
        match *self {}
    }
}
