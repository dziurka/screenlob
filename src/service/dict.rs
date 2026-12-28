// SPDX-License-Identifier: GPL-3.0-only

//! What goes over the bus, to and from the engine's own types.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use zbus::zvariant::{OwnedValue, Value};

use crate::capture::{Place, Source};
use crate::engine::{Options, Protocol, Purpose, Quality, Route, Stage, Status, Step};
use crate::tv::Tv;
use crate::{airplay, size};

pub type Dict = HashMap<String, OwnedValue>;

pub fn value<'a>(value: impl Into<Value<'a>>) -> OwnedValue {
    // Only file descriptors can fail, and there are none.
    value.into().try_to_owned().expect("no descriptors")
}

pub fn dict<const N: usize>(entries: [(&str, OwnedValue); N]) -> Dict {
    entries.map(|(k, v)| (k.to_owned(), v)).into()
}

/// What we tell about the TVs that are there.
pub fn describe(tvs: &[Tv]) -> Vec<Dict> {
    tvs.iter()
        .map(|tv| {
            let protocols: HashMap<&str, HashMap<&str, Value>> = Protocol::ALL
                .into_iter()
                .filter(|p| p.works_with(tv))
                .map(|protocol| {
                    let unknown = match (protocol, &tv.airplay) {
                        (Protocol::Airplay, Some(s)) => !airplay::is_paired(&s.id, s.addr),
                        _ => false,
                    };
                    let about =
                        HashMap::from([("sound", true.into()), ("needs_pairing", unknown.into())]);
                    (protocol.name(), about)
                })
                .collect();
            let mut all = dict([
                ("id", value(tv.id.as_str())),
                ("name", value(tv.name.as_str())),
                ("protocols", value(protocols)),
            ]);
            for (key, about) in [("model", tv.model()), ("software", tv.software())] {
                if let Some(about) = about {
                    all.insert(key.into(), value(about));
                }
            }
            all
        })
        .collect()
}

fn mode(source: &Source) -> &'static str {
    match source {
        Source::Monitor(_) | Source::Portal => "mirror",
        Source::Window(_) => "window",
        Source::Virtual(..) | Source::Test => "desktop",
    }
}

pub fn describe_status(device: &str, status: &Status) -> Dict {
    let name = match status.stage {
        Stage::Connecting => "connecting",
        Stage::NeedsPin => "needs_pin",
        Stage::Casting => "casting",
        Stage::Reconnecting(_) => "reconnecting",
        Stage::Stopped(..) => "stopped",
    };
    let sound = if status.sound_on_tv { "tv" } else { "computer" };
    let mut all = dict([
        ("state", value(name)),
        ("device", value(device)),
        ("mode", value(mode(&status.source))),
        ("sound", value(sound)),
    ]);
    if let Some(protocol) = status.protocol {
        all.insert("protocol".into(), value(protocol.name()));
    }
    let wanted = status.wanted.map_or("", Protocol::name);
    all.insert("protocol_wanted".into(), value(wanted));
    let purpose = status.purpose.map_or("", Purpose::name);
    all.insert("purpose".into(), value(purpose));
    if let Some(failed) = status.failed_purpose {
        all.insert("purpose_failed".into(), value(failed.name()));
    }
    if let Some(other) = status.suggested {
        all.insert("suggested".into(), value(other.name()));
    }
    if let Some(failed) = status.failed {
        all.insert("protocol_failed".into(), value(failed.0.name()));
        all.insert("protocol_failed_reason".into(), value(failed.1));
    }
    match &status.stage {
        Stage::Connecting => {
            let step = match status.step {
                Step::Finding => "finding",
                Step::Opening => "opening",
                Step::Waiting => "waiting_for_picture",
            };
            all.insert("step".into(), value(step));
        }
        Stage::Reconnecting(until) => {
            all.insert("deadline".into(), value(*until));
        }
        Stage::Stopped(reason, detail) => {
            all.insert("reason".into(), value(*reason));
            all.insert("detail".into(), value(detail.as_str()));
        }
        _ => {}
    }
    all
}

pub fn describe_quality(quality: Option<Quality>) -> Dict {
    let Some(quality) = quality else {
        return Dict::new();
    };
    let mut all = dict([("fps", value(quality.fps))]);
    if let Some(delay) = quality.delay_ms {
        all.insert("delay".into(), value(delay));
    }
    all
}

fn text<'a>(options: &'a Dict, key: &str) -> Result<Option<&'a str>> {
    options
        .get(key)
        .map(|v| v.downcast_ref::<&str>())
        .transpose()
        .with_context(|| format!("{key} is not text"))
}

/// Any kind of number will do: programs in JavaScript have only one.
fn number(options: &Dict, key: &str) -> Result<Option<u64>> {
    let Some(value) = options.get(key) else {
        return Ok(None);
    };
    let number = match &**value {
        Value::U32(n) => Some(u64::from(*n)),
        Value::U64(n) => Some(*n),
        Value::I32(n) => u64::try_from(*n).ok(),
        Value::I64(n) => u64::try_from(*n).ok(),
        Value::F64(n) if *n >= 0.0 && n.fract() == 0.0 => Some(*n as u64),
        _ => None,
    };
    Ok(Some(
        number.with_context(|| format!("{key} is not a number"))?,
    ))
}

pub fn source(options: &Dict) -> Result<Source> {
    Ok(match text(options, "mode")?.unwrap_or("desktop") {
        "desktop" => {
            let place = match text(options, "position")? {
                Some(place) => place.parse()?,
                None => Place::default(),
            };
            Source::Virtual(place, scale(options)?)
        }
        // GNOME takes no name for the main monitor.
        "mirror" => Source::Monitor(text(options, "connector")?.unwrap_or_default().to_owned()),
        "window" => Source::Window(number(options, "window")?.context("which window?")?),
        other => bail!("no such mode: {other}"),
    })
}

pub fn sound_on_tv(name: &str) -> Result<bool> {
    match name {
        "tv" => Ok(true),
        "computer" => Ok(false),
        _ => bail!("sound is either tv or computer"),
    }
}

fn scale(options: &Dict) -> Result<Option<f64>> {
    let Some(value) = options.get("scale") else {
        return Ok(None);
    };
    let scale = f64::try_from(value).context("scale has to be a number")?;
    ensure!(
        (0.5..=4.0).contains(&scale),
        "scale has to be from 0.5 to 4"
    );
    Ok(Some(scale))
}

/// An empty name is for the best one that works.
pub fn protocol(name: &str) -> Result<Option<Protocol>> {
    if name.is_empty() {
        return Ok(None);
    }
    let found = Protocol::ALL.into_iter().find(|p| p.name() == name);
    Ok(Some(
        found.with_context(|| format!("no such protocol: {name}"))?,
    ))
}

pub fn purpose(name: &str) -> Result<Purpose> {
    let found = Purpose::ALL.into_iter().find(|p| p.name() == name);
    found.with_context(|| format!("no such purpose: {name}"))
}

fn route(options: &Dict) -> Result<Route> {
    Ok(Route {
        protocol: protocol(text(options, "protocol")?.unwrap_or_default())?,
        purpose: text(options, "purpose")?.map_or(Ok(Purpose::default()), purpose)?,
        prefer: protocol(text(options, "prefer")?.unwrap_or_default())?,
        // Only for trying what suits a TV.
        film_delay: number(options, "film_delay")?.map(|ms| Duration::from_millis(ms.min(2000))),
    })
}

pub fn parse(options: &Dict) -> Result<Options> {
    let receiver = text(options, "receiver")?.unwrap_or_default().parse()?;
    Ok(Options {
        source: source(options)?,
        sound_on_tv: sound_on_tv(text(options, "sound")?.unwrap_or("tv"))?,
        route: route(options)?,
        receiver,
        size: match text(options, "resolution")? {
            Some(size) => size::parse(size).map_err(anyhow::Error::msg)?,
            None => (1920, 1080),
        },
        bitrate_kbps: number(options, "bitrate")?
            .map(|b| u32::try_from(b).map(|b| b.clamp(500, 100_000)))
            .transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(status: &Status) -> Vec<(String, String)> {
        let mut all: Vec<_> = describe_status("tv-1", status)
            .into_iter()
            .map(|(key, value)| (key, value.to_string()))
            .collect();
        all.sort();
        all
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        let own = |(key, value): &(&str, &str)| ((*key).to_owned(), (*value).to_owned());
        expected.iter().map(own).collect()
    }

    /// Extensions that are already installed go by these names.
    #[test]
    fn a_status_keeps_its_names() {
        let options = parse(&dict([("purpose", value("film"))])).unwrap();
        let mut status = Status::new(&options);
        let connecting = pairs(&[
            ("device", "\"tv-1\""),
            ("mode", "\"desktop\""),
            ("protocol_wanted", "\"\""),
            ("purpose", "\"film\""),
            ("sound", "\"tv\""),
            ("state", "\"connecting\""),
            ("step", "\"opening\""),
        ]);
        assert_eq!(told(&status), connecting);

        status.stage = Stage::Stopped("refused", "no".into());
        status.protocol = Some(Protocol::Cast);
        status.failed = Some((Protocol::Airplay, "wrong_pin"));
        status.failed_purpose = Some(Purpose::Work);
        status.suggested = Some(Protocol::Web);
        let stopped = pairs(&[
            ("detail", "\"no\""),
            ("device", "\"tv-1\""),
            ("mode", "\"desktop\""),
            ("protocol", "\"cast\""),
            ("protocol_failed", "\"airplay\""),
            ("protocol_failed_reason", "\"wrong_pin\""),
            ("protocol_wanted", "\"\""),
            ("purpose", "\"film\""),
            ("purpose_failed", "\"work\""),
            ("reason", "\"refused\""),
            ("sound", "\"tv\""),
            ("state", "\"stopped\""),
            ("suggested", "\"web\""),
        ]);
        assert_eq!(told(&status), stopped);
    }
}
