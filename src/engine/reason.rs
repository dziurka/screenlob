// SPDX-License-Identifier: GPL-3.0-only

use crate::airplay;
use crate::cast::{self, EndedOnTv};

/// Why casting ended, in a word that other programs can rely on.
#[derive(Debug)]
pub struct Reason(pub &'static str);

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

pub fn reason(error: &anyhow::Error) -> &'static str {
    if let Some(reason) = error.downcast_ref::<Reason>() {
        reason.0
    } else if error.is::<EndedOnTv>() {
        "ended_on_tv"
    } else if error.is::<airplay::Refused>() || error.is::<cast::NotAllowed>() {
        "refused"
    } else if error.is::<cast::NoSuchApp>() {
        "receiver_unavailable"
    } else if error.is::<airplay::Unsupported>() {
        "not_supported"
    } else {
        "tv_unreachable"
    }
}

/// Whether not even a refusal came back.
pub fn nobody_there(error: &anyhow::Error) -> bool {
    use std::io::ErrorKind::{HostUnreachable, NetworkUnreachable, TimedOut};
    let mut causes = error
        .chain()
        .filter_map(|c| c.downcast_ref::<std::io::Error>());
    causes.any(|e| matches!(e.kind(), HostUnreachable | NetworkUnreachable | TimedOut))
}
