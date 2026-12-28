// SPDX-License-Identifier: GPL-3.0-only

//! The TVs we know. One that speaks both Cast and AirPlay is one TV here.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::{airplay, cast, state};

/// Looks for everything that is there now.
pub fn search(wait: Duration) -> (Result<Vec<cast::Device>>, Result<Vec<airplay::Device>>) {
    let airplay = std::thread::spawn(move || airplay::discover(wait));
    let cast = cast::discover(wait);
    let airplay = airplay
        .join()
        .unwrap_or_else(|_| Err(anyhow!("the search for AirPlay has crashed")));
    (cast, airplay)
}

/// Looks for a TV whose address may be out of date. Returns it with the address it has now.
/// Another device may have the old address, above all on another network.
pub fn find(tv: &Tv, wait: Duration) -> Option<Tv> {
    let until = Instant::now() + wait;
    while Instant::now() < until {
        let (cast, airplay) = search(Duration::from_secs(1));
        let same = |service: &Option<Service>, found: Vec<(String, SocketAddr)>| {
            let id = &service.as_ref()?.id;
            found.into_iter().find(|(i, _)| i == id).map(|(_, a)| a)
        };
        let cast = same(
            &tv.cast,
            cast.unwrap_or_default()
                .into_iter()
                .map(|d| (d.id, d.addr))
                .collect(),
        );
        let airplay = same(
            &tv.airplay,
            airplay
                .unwrap_or_default()
                .into_iter()
                .map(|d| (d.id, d.addr))
                .collect(),
        );
        if let Some(moved) = tv.moved(cast, airplay) {
            return Some(moved);
        }
    }
    None
}

/// Announcements get lost, so a TV may stay silent for a few rounds of searching.
const GONE: Duration = Duration::from_secs(15);
/// How long to believe that a TV is still there when nobody searches. Cast devices ask others
/// to forget their address after this long.
const EXPIRES: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Service {
    pub id: String,
    pub addr: SocketAddr,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub software: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tv {
    /// Stays the same for good, whichever service was found first.
    pub id: String,
    pub name: String,
    pub cast: Option<Service>,
    pub airplay: Option<Service>,
}

impl Tv {
    /// With the addresses its services were found at. If only one was, the other is at the
    /// same address, since that is what made them one TV.
    fn moved(&self, cast: Option<SocketAddr>, airplay: Option<SocketAddr>) -> Option<Self> {
        let ip = cast.or(airplay)?.ip();
        let mut tv = self.clone();
        for (service, found) in [(&mut tv.cast, cast), (&mut tv.airplay, airplay)] {
            if let Some(service) = service {
                service.addr = found.unwrap_or(SocketAddr::new(ip, service.addr.port()));
            }
        }
        Some(tv)
    }

    /// The first that says so. AirPlay goes first, since Cast names may be just "Smart TV".
    fn about(&self, what: impl Fn(&Service) -> &str) -> Option<&str> {
        let mut services = self.airplay.iter().chain(&self.cast);
        services.find_map(|s| Some(what(s)).filter(|w| !w.is_empty()))
    }

    pub fn model(&self) -> Option<&str> {
        self.about(|s| &s.model)
    }

    pub fn software(&self) -> Option<&str> {
        self.about(|s| &s.software)
    }

    /// A pretend TV on this computer, which no search finds.
    pub fn is_local(&self) -> bool {
        let mut services = self.cast.iter().chain(&self.airplay);
        services.any(|s| s.addr.ip().is_loopback())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    Cast,
    Airplay,
}

const FILE: &str = "tvs.json";

#[derive(Default)]
pub struct Tvs {
    all: Vec<(Tv, Option<Instant>)>,
}

impl Tvs {
    pub fn load() -> Self {
        let all: Vec<Tv> = state::path(FILE)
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
            state::path(FILE).and_then(|p| state::save(&p, &serde_json::to_vec_pretty(&all)?));
        if let Err(e) = saved {
            warn!("cannot remember the TVs: {e:#}");
        }
    }

    pub fn get(&self, id: &str) -> Option<&Tv> {
        self.all.iter().map(|(tv, _)| tv).find(|tv| tv.id == id)
    }

    /// Those that were on the network lately. `searching` is when the current search began,
    /// if there is one: only a search can tell that a TV is gone.
    pub fn present(&self, now: Instant, searching: Option<Instant>) -> Vec<Tv> {
        let there = |seen: Instant| {
            now < seen + EXPIRES && searching.is_none_or(|began| now < seen.max(began) + GONE)
        };
        self.all
            .iter()
            .filter(|(_, seen)| seen.is_some_and(there))
            .map(|(tv, _)| tv.clone())
            .collect()
    }

    /// The network has changed, so nobody is known to be there.
    pub fn lose_all(&mut self) {
        for (_, seen) in &mut self.all {
            *seen = None;
        }
    }

    pub fn saw_cast(&mut self, device: cast::Device, now: Instant) -> bool {
        let service = Service {
            id: device.id,
            addr: device.addr,
            model: device.model,
            software: String::new(),
        };
        self.saw(Found::Cast, device.name, service, now)
    }

    pub fn saw_airplay(&mut self, device: airplay::Device, now: Instant) -> bool {
        let service = Service {
            id: device.id,
            addr: device.addr,
            model: device.model,
            software: device.software,
        };
        self.saw(Found::Airplay, device.name, service, now)
    }

    /// Returns whether there is something new to remember.
    fn saw(&mut self, by: Found, name: String, service: Service, now: Instant) -> bool {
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
            .position(|(tv, _)| own(tv).is_some_and(|s| s.id == service.id))
            .or_else(|| {
                // The same TV by its other service, if that is where we last saw it.
                self.all.iter().position(|(tv, seen)| {
                    own(tv).is_none()
                        && seen.is_some_and(|s| now < s + GONE)
                        && other(tv).is_some_and(|s| s.addr.ip() == service.addr.ip())
                })
            });
        let at = at.unwrap_or_else(|| {
            let tv = Tv {
                id: service.id.clone(),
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
            Found::Cast => tv.cast = Some(service),
            Found::Airplay => tv.airplay = Some(service),
        }
        tv.name = name;
        *tv != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(id: &str, addr: &str) -> Service {
        Service {
            id: id.into(),
            addr: addr.parse().unwrap(),
            model: String::new(),
            software: String::new(),
        }
    }

    #[test]
    fn two_services_are_one_tv() {
        let now = Instant::now();
        let mut tvs = Tvs::default();
        let mut saw = |by, id: &str, addr: &str, now| {
            tvs.saw(by, "TV".into(), service(id, addr), now);
            tvs.present(now, Some(now - GONE))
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

    #[test]
    fn tvs_do_not_stay_for_ever() {
        let now = Instant::now();
        let mut tvs = Tvs::default();
        let seen = service("a", "10.0.0.5:7000");
        tvs.saw(Found::Airplay, "TV".into(), seen, now);
        let later = now + GONE;
        assert_eq!(tvs.present(later, None).len(), 1);
        // A new search gets time to find it.
        assert_eq!(tvs.present(later, Some(later)).len(), 1);
        assert_eq!(tvs.present(later, Some(now)).len(), 0);
        assert_eq!(tvs.present(now + EXPIRES, None).len(), 0);
        tvs.lose_all();
        assert_eq!(tvs.present(now, None).len(), 0);
        assert!(tvs.get("a").is_some());
    }

    #[test]
    fn a_tv_moves_with_both_services() {
        let service = |id: &str, addr: &str| Some(service(id, addr));
        let tv = Tv {
            id: "a".into(),
            name: "TV".into(),
            cast: service("c", "10.0.0.5:8009"),
            airplay: service("a", "10.0.0.5:7000"),
        };
        let moved = tv.moved(Some("10.0.0.9:8009".parse().unwrap()), None);
        let moved = moved.unwrap();
        assert_eq!(moved.cast, service("c", "10.0.0.9:8009"));
        assert_eq!(moved.airplay, service("a", "10.0.0.9:7000"));
        assert_eq!(tv.moved(None, None), None);
    }
}
