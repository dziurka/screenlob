// SPDX-License-Identifier: GPL-3.0-only

#[cfg(feature = "airplay")]
mod airplay;
#[cfg(not(feature = "airplay"))]
#[path = "no_airplay.rs"]
mod airplay;
mod capture;
mod cast;
mod cli;
mod delay;
mod engine;
mod hex;
mod media;
mod moonlight;
mod network;
mod ntp;
mod page;
mod rate;
mod service;
mod size;
mod sound;
mod state;
mod sync;
mod tv;
mod web;

use anyhow::Result;
use clap::Parser;

/// What people see. The names of the package in `Cargo.toml` and of the files in `data/`
/// have to follow.
pub const NAME: &str = "Screenlob";
/// The same for machines.
pub const ID: &str = env!("CARGO_PKG_NAME");

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| format!("{ID}=info").into()),
        )
        .with_writer(std::io::stderr)
        .init();
    cli::Cli::parse().run()
}
