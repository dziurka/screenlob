//! The TVs we know. One that speaks both Cast and AirPlay is one TV here.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::{airplay, cast};

/// Announcements get lost, so a TV may stay silent for a few rounds of searching.
const GONE: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Service {
    pub id: String,
    pub addr: SocketAddr,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tv {
    /// Stays the same for good, whichever service was found first.
    pub id: String,
    pub name: String,
    pub cast: Option<Service>,
    pub airplay: Option<Service>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    Cast,
    Airplay,
}

#[derive(Default)]
pub struct Tvs {
    all: Vec<(Tv, Option<Instant>)>,
}

fn path() -> Result<PathBuf> {
    Ok(crate::capture::state_dir()
        .context("no home directory")?
        .join("tvs.json"))
}

impl Tvs {
    pub fn load() -> Self {
        let all: Vec<Tv> = path()
            .ok()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            all: all.into_iter().map(|tv| (tv, None)).collect(),
        }
    }

    pub fn save(&self) {
        let all: Vec<_> = self.all.iter().map(|(tv, _)| tv).collect();
        let saved =
            path().and_then(|p| crate::capture::save_secret(&p, &serde_json::to_vec_pretty(&all)?));
        if let Err(e) = saved {
            warn!("cannot remember the TVs: {e:#}");
        }
    }

    pub fn get(&self, id: &str) -> Option<&Tv> {
        self.all.iter().map(|(tv, _)| tv).find(|tv| tv.id == id)
    }

    /// Those that were on the network lately.
    pub fn present(&self, now: Instant) -> Vec<Tv> {
        self.all
            .iter()
            .filter(|(_, seen)| seen.is_some_and(|s| now < s + GONE))
            .map(|(tv, _)| tv.clone())
            .collect()
    }

    pub fn saw_cast(&mut self, device: cast::Device, now: Instant) -> bool {
        self.saw(Found::Cast, device.id, device.name, device.addr, now)
    }

    pub fn saw_airplay(&mut self, device: airplay::Device, now: Instant) -> bool {
        self.saw(Found::Airplay, device.id, device.name, device.addr, now)
    }

    /// Returns whether there is something new to remember.
    fn saw(&mut self, by: Found, id: String, name: String, addr: SocketAddr, now: Instant) -> bool {
        let own = |tv: &Tv| match by {
            Found::Cast => tv.cast.clone(),
            Found::Airplay => tv.airplay.clone(),
        };
        let other = |tv: &Tv| match by {
            Found::Cast => tv.airplay.clone(),
            Found::Airplay => tv.cast.clone(),
        };
        let at = self
            .all
            .iter()
            .position(|(tv, _)| own(tv).is_some_and(|s| s.id == id))
            .or_else(|| {
                // The same TV by its other service, if that is where we last saw it.
                self.all.iter().position(|(tv, seen)| {
                    own(tv).is_none()
                        && seen.is_some_and(|s| now < s + GONE)
                        && other(tv).is_some_and(|s| s.addr.ip() == addr.ip())
                })
            });
        let service = Some(Service {
            id: id.clone(),
            addr,
        });
        let at = at.unwrap_or_else(|| {
            let tv = Tv {
                id,
                name: name.clone(),
                cast: None,
                airplay: None,
            };
            self.all.push((tv, None));
            self.all.len() - 1
        });
        let (tv, seen) = &mut self.all[at];
        let before = tv.clone();
        *seen = Some(now);
        match by {
            Found::Cast => tv.cast = service,
            Found::Airplay => tv.airplay = service,
        }
        tv.name = name;
        *tv != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_services_are_one_tv() {
        let now = Instant::now();
        let mut tvs = Tvs::default();
        let mut saw = |by, id: &str, addr: &str, now| {
            tvs.saw(by, id.into(), "TV".into(), addr.parse().unwrap(), now);
            tvs.present(now)
        };
        saw(Found::Airplay, "a", "10.0.0.5:7000", now);
        let all = saw(Found::Cast, "c", "10.0.0.5:8009", now);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, "a");
        assert!(all[0].cast.is_some() && all[0].airplay.is_some());
        // It gets another address, and another TV gets its old one.
        let later = now + Duration::from_secs(60);
        let all = saw(Found::Cast, "c", "10.0.0.6:8009", later);
        assert_eq!((all.len(), all[0].id.as_str()), (1, "a"));
        let all = saw(Found::Cast, "d", "10.0.0.5:8009", later);
        assert_eq!(all.len(), 2);
        assert!(saw(Found::Cast, "d", "10.0.0.5:8009", later + GONE).len() == 1);
    }
}
