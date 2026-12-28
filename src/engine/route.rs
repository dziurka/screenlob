// SPDX-License-Identifier: GPL-3.0-only

//! Which protocol to use for what.

use std::time::Duration;

use crate::tv::Tv;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Web,
    Airplay,
    Cast,
}

impl Protocol {
    pub const ALL: [Self; 3] = [Self::Web, Self::Airplay, Self::Cast];

    pub fn name(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Airplay => "airplay",
            Self::Cast => "cast",
        }
    }

    pub fn works_with(self, tv: &Tv) -> bool {
        match self {
            Self::Web | Self::Cast => tv.cast.is_some(),
            Self::Airplay => tv.airplay.is_some(),
        }
    }
}

/// What the TV is used for, which decides what matters more: a short delay or smooth motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Purpose {
    #[default]
    Work,
    Film,
}

impl Purpose {
    pub const ALL: [Self; 2] = [Self::Work, Self::Film];

    pub fn name(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Film => "film",
        }
    }
}

/// Best first: how it feels on a Samsung S90F, for work and for films.
const ORDER: [Protocol; 3] = [Protocol::Web, Protocol::Airplay, Protocol::Cast];

/// How to choose the way to the TV.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Route {
    /// Only this one, with the shortest delay. Otherwise the best one that works.
    pub protocol: Option<Protocol>,
    pub purpose: Purpose,
    /// To be tried before the others, for `purpose`.
    pub prefer: Option<Protocol>,
    /// Instead of what `delay` has for films.
    pub film_delay: Option<Duration>,
}

impl Route {
    /// None if the protocol was chosen by hand.
    pub fn purpose(&self) -> Option<Purpose> {
        self.protocol.is_none().then_some(self.purpose)
    }

    /// How long after being captured a picture is to be shown. The more, the longer a hiccup
    /// of the network can be without anybody noticing. The page counts from when it gets the
    /// picture. The numbers for films are guesses, not tried on a TV yet.
    pub fn delay(&self, protocol: Protocol) -> Duration {
        let film = self.purpose() == Some(Purpose::Film);
        if film && let Some(delay) = self.film_delay {
            return delay;
        }
        Duration::from_millis(match (protocol, film) {
            (Protocol::Web, false) => 0,
            (Protocol::Web, true) => 250,
            (Protocol::Airplay, false) => 40,
            (Protocol::Airplay, true) => 300,
            (Protocol::Cast, false) => 120,
            (Protocol::Cast, true) => 600,
        })
    }

    /// What to try, best first.
    pub fn candidates(&self, tv: &Tv) -> Vec<Protocol> {
        let mut all = match self.protocol {
            Some(only) => vec![only],
            None => self.prefer.into_iter().chain(ORDER).collect(),
        };
        let mut seen = Vec::new();
        all.retain(|p| {
            let new = !seen.contains(p);
            seen.push(*p);
            new && p.works_with(tv)
        });
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tv::Service;

    #[test]
    fn the_purpose_decides_the_order() {
        use Protocol::{Airplay, Cast, Web};
        let service = |id: &str| Service {
            id: id.into(),
            addr: "10.0.0.5:7000".parse().unwrap(),
            model: String::new(),
            software: String::new(),
        };
        let mut tv = Tv {
            id: "a".into(),
            name: "TV".into(),
            cast: Some(service("c")),
            airplay: Some(service("a")),
        };
        let work = Route::default();
        let film = Route {
            purpose: Purpose::Film,
            ..work
        };
        assert_eq!(work.candidates(&tv), [Web, Airplay, Cast]);
        assert_eq!(film.candidates(&tv), [Web, Airplay, Cast]);
        let prefer = Some(Cast);
        assert_eq!(
            Route { prefer, ..film }.candidates(&tv),
            [Cast, Web, Airplay]
        );
        let protocol = Some(Airplay);
        let by_hand = Route { protocol, ..film };
        assert_eq!(by_hand.candidates(&tv), [Airplay]);
        assert_eq!(by_hand.purpose(), None);
        assert_eq!(by_hand.delay(Airplay), work.delay(Airplay));
        tv.airplay = None;
        assert_eq!(film.candidates(&tv), [Web, Cast]);
        assert!(by_hand.candidates(&tv).is_empty());
    }
}
