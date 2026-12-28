// SPDX-License-Identifier: GPL-3.0-only

//! Sends what the computer plays to the TV instead of its own speakers. While casting there
//! is an extra output in the sound settings, and it is the chosen one. PipeWire goes back to
//! the previous output by itself if the program dies.

use std::io::{ErrorKind, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use tracing::{debug, info, warn};

use crate::state;
use crate::sync::lock;

/// The name PipeWire knows our output by. Our own recording goes by the name of the program,
/// so it has to be another one.
pub const OUTPUT: &str = concat!(env!("CARGO_PKG_NAME"), "-output");
const CHOSEN: &str = "default.configured.audio.sink";
/// The output in use, which WirePlumber works out from the chosen one.
const USED: &str = "default.audio.sink";

/// While this exists, sound goes to our output.
pub struct Speaker {
    /// The output lasts as long as this program.
    maker: Child,
    /// What the user had chosen, if anything.
    before: Option<String>,
    /// Programs that had picked an output for themselves, and what was written down about
    /// that, if anything.
    moved: Vec<Pick>,
    /// Whether the music plays on here in the end. Otherwise WirePlumber pauses it, as when
    /// headphones are unplugged.
    plays_on: bool,
}

/// An output that was picked for one program: its number, or a name.
type Target = (String, String);

/// A program by its number in PipeWire, and what it had picked.
type Pick = (u32, Option<Target>);

const TARGET: &str = "target.object";

/// What PipeWire has, as `pw-dump` tells it.
fn everything() -> Result<Vec<Value>> {
    let out = Command::new("pw-dump")
        .output()
        .context("cannot run pw-dump, which is part of PipeWire")?;
    ensure!(out.status.success(), "pw-dump failed");
    Ok(serde_json::from_slice(&out.stdout)?)
}

/// The programs in `all` that play to an output of their own choice, so that they would not
/// follow the chosen one, and the number of our output.
fn stubborn(all: &[Value]) -> Option<(u64, Vec<Pick>)> {
    let ours = all.iter().find_map(|o| {
        let props = &o["info"]["props"];
        (props["node.name"] == OUTPUT).then(|| props["object.serial"].as_u64())?
    })?;
    let picked = |id: u64| {
        all.iter()
            .filter_map(|o| o["metadata"].as_array())
            .flatten()
            .find(|m| m["subject"].as_u64() == Some(id) && m["key"] == TARGET)
            .map(|m| {
                let value = match &m["value"] {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                (value, m["type"].as_str().unwrap_or("Spa:Id").to_owned())
            })
    };
    let found = all.iter().filter_map(|o| {
        let props = &o["info"]["props"];
        if props["media.class"] != "Stream/Output/Audio" {
            return None;
        }
        let id = o["id"].as_u64()?;
        let picked = picked(id);
        let own = [TARGET, "node.target"].iter().any(|k| !props[k].is_null());
        (own || picked.is_some()).then_some((u32::try_from(id).ok()?, picked))
    });
    Some((ours, found.collect()))
}

/// Whether a program had picked our output, which goes by its number or its name.
fn is_ours(target: &str, number: u64) -> bool {
    target == OUTPUT || target.parse() == Ok(number)
}

/// Whether a program plays to our output.
fn is_played_to(all: &[Value]) -> bool {
    let ours = |o: &&Value| o["info"]["props"]["node.name"] == OUTPUT;
    let Some(ours) = all.iter().find(ours).map(|o| &o["id"]) else {
        return false;
    };
    all.iter()
        .any(|o| o["type"] == "PipeWire:Interface:Link" && o["info"]["input-node-id"] == *ours)
}

/// Waits until the programs play to the output that was chosen before ours.
fn wait_until_left() -> Result<()> {
    let until = Instant::now() + Duration::from_secs(1);
    while is_played_to(&everything()?) {
        ensure!(Instant::now() < until, "some programs stay with our output");
        std::thread::sleep(Duration::from_millis(20));
    }
    // WirePlumber learns of it a moment later than we do.
    std::thread::sleep(Duration::from_millis(100));
    Ok(())
}

fn metadata(args: &[&str]) -> Result<String> {
    let out = Command::new("pw-metadata")
        .args(args)
        .output()
        .context("cannot run pw-metadata, which is part of PipeWire")?;
    ensure!(out.status.success(), "pw-metadata failed");
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The value of a setting, out of what `pw-metadata` prints.
fn value<'a>(listing: &'a str, key: &str) -> Option<&'a str> {
    let line = listing
        .lines()
        .find(|l| l.contains(&format!("key:'{key}'")))?;
    Some(line.split_once("value:'")?.1.rsplit_once("' type:")?.0)
}

/// The chosen output, out of what `pw-metadata` prints.
fn chosen(listing: &str) -> Option<&str> {
    // Ours, if the program died last time.
    value(listing, CHOSEN).filter(|v| !v.contains(&format!("\"{OUTPUT}\"")))
}

/// How many times we have changed the output. Whoever writes the settings holds it.
static CHANGES: Mutex<u64> = Mutex::new(0);

/// Changes the chosen output, and makes sure that everyone learns of it.
fn choose(args: &[&str]) -> Result<()> {
    let mut changes = lock(&CHANGES);
    metadata(args)?;
    *changes += 1;
    let ours = *changes;
    std::thread::spawn(move || {
        // More than once, since this can get lost in the same way.
        for wait in [500, 1500, 3000] {
            std::thread::sleep(Duration::from_millis(wait));
            let changes = lock(&CHANGES);
            if *changes != ours {
                return;
            }
            if let Err(e) = tell_again() {
                debug!("cannot tell the output in use again: {e:#}");
            }
        }
    });
    Ok(())
}

/// Tells everyone again which output is in use. If a program connects to PipeWire at the moment
/// of a change, those that were there before are not told of it (`metadata_property` in its
/// module-metadata). GNOME sometimes missed our output that way, and its volume keys then
/// changed the speakers for the whole cast. The same value in other words is a change too, but
/// for whoever knows the output there is nothing new in it, so the sound goes on.
fn tell_again() -> Result<()> {
    let listing = metadata(&["0", USED])?;
    if let Some(other) = value(&listing, USED).and_then(in_other_words) {
        metadata(&["0", USED, &other, "Spa:String:JSON"])?;
    }
    Ok(())
}

/// The same JSON with or without spaces, whichever it is not yet.
fn in_other_words(json: &str) -> Option<String> {
    let value: Value = serde_json::from_str(json).ok()?;
    let name = value["name"].as_str()?;
    let short = serde_json::json!({ "name": name }).to_string();
    Some(if json == short {
        short.replacen(':', ": ", 1)
    } else {
        short
    })
}

fn make() -> Result<Child> {
    let mut command = Command::new("pw-cli");
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: prctl is safe to call between fork and exec.
    unsafe {
        command.pre_exec(|| {
            // Go away with us, however we end. This counts for the thread that calls `make`.
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            // Ctrl+C is for us, and we still need the output while stopping.
            libc::setpgid(0, 0);
            Ok(())
        });
    }
    let mut child = command
        .spawn()
        .context("cannot run pw-cli, which is part of PipeWire")?;
    let node = format!(
        "create-node adapter {{ factory.name=support.null-audio-sink node.name={OUTPUT} \
         node.description={} media.class=Audio/Sink audio.rate=48000 \
         audio.position=[FL FR] monitor.channel-volumes=true }}\n",
        crate::NAME
    );
    let sent = child
        .stdin
        .as_mut()
        .context("no input")
        .and_then(|i| Ok(i.write_all(node.as_bytes())?));
    if let Err(e) = sent {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    Ok(child)
}

fn exists() -> Result<bool> {
    let out = Command::new("pw-cli").args(["info", OUTPUT]).output()?;
    Ok(String::from_utf8_lossy(&out.stdout).contains("Audio/Sink"))
}

/// Whether another cast has the output. One that has just ended leaves it behind for a moment.
fn is_taken() -> bool {
    let until = Instant::now() + Duration::from_secs(1);
    while exists().unwrap_or(false) {
        if Instant::now() > until {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// Where the user's choice is written down while ours is in its place.
fn note() -> Result<PathBuf> {
    state::path("sound-before")
}

/// Puts back what the user had chosen, unless they have picked something else since.
fn restore(before: Option<&str>) -> Result<()> {
    let listing = metadata(&["0", CHOSEN])?;
    // It is not there while the session starts or ends.
    ensure!(listing.contains("Found"), "PipeWire has no settings now");
    if listing.contains(&format!("\"{OUTPUT}\"")) {
        match before {
            Some(before) => choose(&["0", CHOSEN, before, "Spa:String:JSON"])?,
            None => choose(&["-d", "0", CHOSEN])?,
        }
    }
    std::fs::remove_file(note()?)?;
    Ok(())
}

/// Does what the last run could not, for example because the user logged out while casting.
/// PipeWire remembers its settings, and our output would stay the chosen one.
/// A cast that is still running, for example from the command line, is left alone.
pub fn recover() {
    let Some(before) = note().ok().and_then(|n| std::fs::read_to_string(n).ok()) else {
        return;
    };
    if is_taken() {
        return;
    }
    let before = Some(before.trim()).filter(|b| !b.is_empty());
    if let Err(e) = restore(before) {
        warn!("cannot restore the sound output: {e:#}");
    }
}

impl Speaker {
    pub fn start() -> Result<Self> {
        ensure!(!is_taken(), "another cast has the sound");
        recover();
        let before = chosen(&metadata(&["0", CHOSEN])?).map(str::to_owned);
        let mut this = Self {
            maker: make()?,
            before,
            moved: Vec::new(),
            plays_on: false,
        };
        let until = Instant::now() + Duration::from_secs(3);
        while !exists()? {
            if Instant::now() > until {
                bail!("PipeWire did not make a sound output");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let before = this.before.as_deref().unwrap_or_default();
        state::save(&note()?, before.as_bytes())?;
        let ours = format!("{{\"name\":\"{OUTPUT}\"}}");
        choose(&["0", CHOSEN, &ours, "Spa:String:JSON"])?;
        if let Err(e) = this.fetch() {
            warn!("some programs may go on playing here: {e:#}");
        }
        Ok(this)
    }

    /// Moves the programs over that already play and have picked an output for themselves.
    fn fetch(&mut self) -> Result<()> {
        let (ours, stubborn) = stubborn(&everything()?).context("our output is gone")?;
        let ours = ours.to_string();
        for (id, picked) in stubborn {
            metadata(&[&id.to_string(), TARGET, &ours, "Spa:Id"])?;
            self.moved.push((id, picked));
        }
        if !self.moved.is_empty() {
            info!("moved {} more to the TV", self.moved.len());
        }
        Ok(())
    }

    /// Ends it without a pause in the music.
    pub fn hand_back(mut self) {
        self.plays_on = true;
        if let Err(e) = self.release() {
            warn!("some programs may stay with our output: {e:#}");
        }
    }

    /// Lets go of the programs that were given our output during the cast, for example in the
    /// sound settings. They would not follow the chosen one.
    fn release(&self) -> Result<()> {
        let (ours, stubborn) = stubborn(&everything()?).context("our output is gone")?;
        for (id, picked) in stubborn {
            let known = self.moved.iter().any(|(moved, _)| *moved == id);
            if !known && picked.is_some_and(|(target, _)| is_ours(&target, ours)) {
                metadata(&["-d", &id.to_string(), TARGET])?;
            }
        }
        Ok(())
    }

    fn give_back(&mut self) {
        for (id, picked) in self.moved.drain(..) {
            let id = id.to_string();
            let done = match &picked {
                Some((value, kind)) => metadata(&[&id, TARGET, value, kind]),
                None => metadata(&["-d", &id, TARGET]),
            };
            if let Err(e) = done {
                warn!("cannot give a program its output back: {e:#}");
            }
        }
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.give_back();
        if let Err(e) = restore(self.before.as_deref()) {
            warn!("cannot restore the sound output: {e:#}");
        }
        if self.plays_on
            && let Err(e) = wait_until_left()
        {
            warn!("the music may pause: {e:#}");
        }
        match self.maker.kill() {
            Err(e) if e.kind() != ErrorKind::InvalidInput => warn!("sound output: {e}"),
            _ => {}
        }
        let _ = self.maker.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_who_does_not_follow() {
        let stream = |id: u32, own: Value| {
            let mut props = serde_json::json!({"media.class": "Stream/Output/Audio"});
            if !own.is_null() {
                props[TARGET] = own;
            }
            serde_json::json!({"id": id, "info": {"props": props}})
        };
        let all = [
            serde_json::json!({"id": 9, "info": {"props": {"node.name": OUTPUT, "object.serial": 90}}}),
            stream(1, Value::Null),
            stream(2, "headphones".into()),
            stream(3, Value::Null),
            serde_json::json!({"id": 4, "metadata": [
                {"subject": 0, "key": CHOSEN, "type": "Spa:String:JSON", "value": {"name": "x"}},
                {"subject": 3, "key": TARGET, "type": "Spa:Id", "value": 55},
            ]}),
        ];
        let (ours, found) = stubborn(&all).unwrap();
        assert_eq!(ours, 90);
        let picked = Some(("55".to_owned(), "Spa:Id".to_owned()));
        assert_eq!(found, [(2, None), (3, picked)]);
        assert!(stubborn(&all[1..]).is_none());
    }

    #[test]
    fn says_the_same_in_other_words() {
        let short = r#"{"name":"a:b"}"#;
        let long = in_other_words(short).unwrap();
        assert_eq!(long, r#"{"name": "a:b"}"#);
        assert_eq!(in_other_words(&long).unwrap(), short);
        assert_eq!(in_other_words(r#"{ "name": "a:b" }"#).unwrap(), short);
        assert!(in_other_words("").is_none());
        assert!(in_other_words("{}").is_none());
    }

    #[test]
    fn knows_our_output() {
        assert!(is_ours("90", 90));
        assert!(is_ours(OUTPUT, 90));
        assert!(!is_ours("55", 90));
        assert!(!is_ours("headphones", 90));
    }

    #[test]
    fn finds_who_still_plays() {
        let link = |to: u32| serde_json::json!({"id": 7, "type": "PipeWire:Interface:Link", "info": {"input-node-id": to}});
        let ours = serde_json::json!({"id": 9, "info": {"props": {"node.name": OUTPUT}}});
        assert!(is_played_to(&[link(9), ours.clone()]));
        assert!(!is_played_to(&[link(8), ours]));
        assert!(!is_played_to(&[link(9)]));
    }

    #[test]
    fn finds_what_was_chosen() {
        let line = |name: &str| {
            format!(
                "Found \"default\" metadata 41\nupdate: id:0 \
                 key:'default.configured.audio.sink' value:'{{\"name\":\"{name}\"}}' \
                 type:'Spa:String:JSON'\n"
            )
        };
        assert_eq!(chosen(&line("laptop")), Some("{\"name\":\"laptop\"}"));
        assert_eq!(chosen(&line(OUTPUT)), None);
        assert_eq!(chosen("Found \"default\" metadata 41\n"), None);
    }
}
