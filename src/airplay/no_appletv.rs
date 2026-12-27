// SPDX-License-Identifier: GPL-3.0-only

//! Stands in for `appletv.rs` in a build without the feature `appletv`: every receiver is
//! treated as a TV by others.

use std::time::Duration;

use anyhow::Result;
use plist::Dictionary;

#[derive(Debug, Clone, Copy)]
pub enum AppleTv {}

impl AppleTv {
    pub fn new(_: &Dictionary, _: u64) -> Result<Option<Self>> {
        Ok(None)
    }

    pub fn lead(self, _: Duration) -> Duration {
        match self {}
    }

    pub fn headers(self, _: &str, _: &str) -> Vec<(&'static str, String)> {
        match self {}
    }

    pub fn sound(self, _: &Dictionary) -> Vec<Dictionary> {
        match self {}
    }
}

pub fn plain_ports(_: &mut Dictionary) {}
