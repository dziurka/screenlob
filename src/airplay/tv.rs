// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Parts: Copyright (C) 2026 The RustPlay contributors

//! A TV to send to, and the keys of those that we have paired with.

use std::collections::BTreeMap;
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use plist::Value;
use tracing::{debug, info, warn};

use super::appletv::AppleTv;
use super::control::{self, Answered, Control};
use super::pairing::{self, Credentials};
use super::{FAIRPLAY, Unsupported, has};
use crate::state;

pub fn dial(addr: SocketAddr) -> Result<Control> {
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .context("cannot connect to the TV")?;
    Control::new(stream)
}

fn path() -> Result<PathBuf> {
    state::path("airplay.json")
}

fn paired() -> Result<BTreeMap<String, Credentials>> {
    match std::fs::read(path()?) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .with_context(|| format!("{} is damaged", path().unwrap_or_default().display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.into()),
    }
}

/// Whether we have paired with this TV before.
pub fn is_paired(id: &str, addr: SocketAddr) -> bool {
    let ip = addr.ip().to_string();
    paired().is_ok_and(|all| all.keys().any(|k| k.eq_ignore_ascii_case(id) || *k == ip))
}

/// A TV we are paired with.
pub struct Tv {
    pub(super) addr: SocketAddr,
    pub(super) saved: Credentials,
    pub(super) apple: Option<AppleTv>,
    features: u64,
}

impl Tv {
    /// Pairs if that has not been done yet. `pin` is called when the TV shows a PIN.
    pub fn new(
        addr: SocketAddr,
        again: bool,
        pin: impl FnOnce() -> Result<String>,
    ) -> Result<Self> {
        let mut control = dial(addr)?;
        // Addresses change, so remember the TV by its own number if it tells.
        let about = control
            .request("GET", "/info", &[], &[])
            .and_then(|body| control::dictionary(&body))
            .inspect_err(|e| debug!("the TV tells nothing about itself: {e:#}"))
            .unwrap_or_default();
        let id = about
            .get("deviceID")
            .and_then(Value::as_string)
            .map_or_else(|| addr.ip().to_string(), str::to_owned);
        let features = about.get("features").map_or(0, |f| {
            f.as_unsigned_integer()
                .or_else(|| f.as_signed_integer().map(i64::cast_unsigned))
                .unwrap_or_default()
        });
        let apple = AppleTv::new(&about, features)?;
        let mut all = paired()?;
        if !again && let Some(saved) = all.get(&id) {
            return Ok(Self {
                addr,
                saved: saved.clone(),
                apple,
                features,
            });
        }
        let mut control = dial(addr)?;
        control.apple = apple;
        let saved = pairing::pair(&mut control, pin)?;
        info!("paired with the TV");
        all.insert(id, saved.clone());
        state::save(&path()?, &serde_json::to_vec_pretty(&all)?)?;
        Ok(Self {
            addr,
            saved,
            apple,
            features,
        })
    }

    /// Tells in the log what may be behind it when the TV turns a session down.
    pub(super) fn explain(&self, error: anyhow::Error) -> anyhow::Error {
        if !error.is::<Answered>() || !has(self.features, FAIRPLAY) {
            return error;
        }
        warn!("{error:#}; the TV knows FairPlay and may demand it, which is not there");
        match self.apple {
            Some(_) => error.context(Unsupported("it may demand FairPlay")),
            None => error,
        }
    }
}
