// SPDX-License-Identifier: GPL-3.0-only

//! Sends what the computer plays to the TV instead of its own speakers. While casting there
//! is an extra output in the sound settings, and it is the chosen one. PipeWire goes back to
//! the previous output by itself if the program dies.

use std::io::{ErrorKind, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use tracing::warn;

/// The name PipeWire knows our output by. Our own recording goes by the name of the program,
/// so it has to be another one.
pub const OUTPUT: &str = concat!(env!("CARGO_PKG_NAME"), "-output");
const CHOSEN: &str = "default.configured.audio.sink";

/// While this exists, sound goes to our output.
pub struct Speaker {
    /// The output lasts as long as this program.
    maker: Child,
    /// What the user had chosen, if anything.
    before: Option<String>,
}

fn metadata(args: &[&str]) -> Result<String> {
    let out = Command::new("pw-metadata")
        .args(args)
        .output()
        .context("cannot run pw-metadata, which is part of PipeWire")?;
    ensure!(out.status.success(), "pw-metadata failed");
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The chosen output, out of what `pw-metadata` prints.
fn chosen(listing: &str) -> Option<&str> {
    let line = listing
        .lines()
        .find(|l| l.contains(&format!("key:'{CHOSEN}'")))?;
    let (value, _) = line.split_once("value:'")?.1.rsplit_once("' type:")?;
    // Ours, if the program died last time.
    (!value.contains(&format!("\"{OUTPUT}\""))).then_some(value)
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

/// Where the user's choice is written down while ours is in its place.
fn note() -> Result<PathBuf> {
    Ok(crate::capture::state_dir()
        .context("no home directory")?
        .join("sound-before"))
}

/// Puts back what the user had chosen, unless they have picked something else since.
fn restore(before: Option<&str>) -> Result<()> {
    let listing = metadata(&["0", CHOSEN])?;
    // It is not there while the session starts or ends.
    ensure!(listing.contains("Found"), "PipeWire has no settings now");
    if listing.contains(&format!("\"{OUTPUT}\"")) {
        match before {
            Some(before) => metadata(&["0", CHOSEN, before, "Spa:String:JSON"])?,
            None => metadata(&["-d", "0", CHOSEN])?,
        };
    }
    std::fs::remove_file(note()?)?;
    Ok(())
}

/// Does what the last run could not, for example because the user logged out while casting.
/// PipeWire remembers its settings, and our output would stay the chosen one.
pub fn recover() {
    let Some(before) = note().ok().and_then(|n| std::fs::read_to_string(n).ok()) else {
        return;
    };
    let before = Some(before.trim()).filter(|b| !b.is_empty());
    if let Err(e) = restore(before) {
        warn!("cannot restore the sound output: {e:#}");
    }
}

impl Speaker {
    pub fn start() -> Result<Self> {
        recover();
        let before = chosen(&metadata(&["0", CHOSEN])?).map(str::to_owned);
        let this = Self {
            maker: make()?,
            before,
        };
        let until = Instant::now() + Duration::from_secs(3);
        while !exists()? {
            if Instant::now() > until {
                bail!("PipeWire did not make a sound output");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let before = this.before.as_deref().unwrap_or_default();
        crate::capture::save_secret(&note()?, before.as_bytes())?;
        let ours = format!("{{\"name\":\"{OUTPUT}\"}}");
        metadata(&["0", CHOSEN, &ours, "Spa:String:JSON"])?;
        Ok(this)
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        if let Err(e) = restore(self.before.as_deref()) {
            warn!("cannot restore the sound output: {e:#}");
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
