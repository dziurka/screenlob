// SPDX-License-Identifier: GPL-3.0-only

//! Screen capture sources. All of them end up as a GStreamer source element.

mod shell;

use std::collections::HashMap;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedFd, OwnedObjectPath, OwnedValue, Value};

type Options<'a> = HashMap<&'a str, Value<'a>>;

/// Where an extra monitor goes, seen from the built-in one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Place {
    #[default]
    Above,
    Below,
    Left,
    Right,
}

impl std::str::FromStr for Place {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        Ok(match s {
            "above" => Self::Above,
            "below" => Self::Below,
            "left" => Self::Left,
            "right" => Self::Right,
            _ => bail!("no such place: {s}"),
        })
    }
}

/// What to show. All but the portal are set up directly with GNOME Shell, without a dialog.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// Ask with the system dialog which monitor to show. The answer is remembered.
    Portal,
    /// An extra virtual monitor, and how much larger things are to be on it than its pixels.
    /// Without a number, as on the main monitor.
    Virtual(Place, Option<f64>),
    /// A monitor by the name of its connector, such as `eDP-1`.
    Monitor(String),
    /// A window by the number GNOME Shell has for it.
    Window(u64),
    /// A moving test picture.
    Test,
}

impl std::str::FromStr for Source {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        Ok(match s.split_once(':') {
            None => match s {
                "portal" => Self::Portal,
                "virtual" => Self::Virtual(Place::default(), None),
                "test" => Self::Test,
                _ => bail!("no such source"),
            },
            Some(("virtual", place)) => Self::Virtual(place.parse()?, None),
            Some(("monitor", connector)) => Self::Monitor(connector.to_owned()),
            Some(("window", id)) => Self::Window(id.parse()?),
            Some(_) => bail!("no such source"),
        })
    }
}

/// Why a picture source ended without us asking for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The window we were showing is gone.
    WindowClosed,
    /// Somebody clicked the sharing icon in the top bar, or the like.
    ByUser,
}

pub struct Capture {
    input: Input,
    source: Source,
}

enum Input {
    Portal {
        node: u32,
        fd: OwnedFd,
        /// The capture lasts as long as this connection.
        _connection: Connection,
    },
    Shell(shell::Stream),
    Test,
}

impl Capture {
    pub fn open(source: &Source, forget: bool) -> Result<Self> {
        Ok(Self {
            input: match source {
                Source::Portal => portal(forget)?,
                Source::Test => Input::Test,
                _ => Input::Shell(shell::Stream::open(source)?),
            },
            source: source.clone(),
        })
    }

    pub fn ended(&self) -> Option<Ended> {
        match &self.input {
            Input::Shell(stream) if stream.closed() => Some(match self.source {
                Source::Window(id) if !shell::has_window(id) => Ended::WindowClosed,
                _ => Ended::ByUser,
            }),
            _ => None,
        }
    }

    /// For when dropping it takes too long.
    pub fn abandon(&self) {
        if let Input::Shell(stream) = &self.input {
            stream.abandon();
        }
    }

    pub fn window_exists(id: u64) -> bool {
        shell::has_window(id)
    }

    pub fn is_window(&self) -> bool {
        matches!(self.source, Source::Window(_))
    }

    pub fn source_element(&self, width: u32, height: u32, fps: u32) -> String {
        // The compositor sends a picture only when something changes. Repeating the last
        // one lets a still picture sharpen up, and replaces one the gate has dropped.
        const PIPEWIRE: &str = "pipewiresrc do-timestamp=true keepalive-time=100";
        match (&self.input, &self.source) {
            (Input::Portal { node, fd, .. }, _) => {
                format!("{PIPEWIRE} fd={} path={node}", fd.as_raw_fd())
            }
            // A virtual monitor takes the size the consumer asks for.
            (Input::Shell(stream), Source::Virtual(..)) => format!(
                "{PIPEWIRE} path={} ! capsfilter caps=\"\
                 video/x-raw(memory:DMABuf),width={width},height={height},max-framerate={fps}/1;\
                 video/x-raw,width={width},height={height},max-framerate={fps}/1\"",
                stream.node()
            ),
            (Input::Shell(stream), _) => format!("{PIPEWIRE} path={}", stream.node()),
            (Input::Test, _) => format!(
                "videotestsrc is-live=true do-timestamp=true pattern=ball \
                 ! video/x-raw,format=NV12,width={width},height={height},framerate={fps}/1 \
                 ! timeoverlay font-desc=\"Sans 48\""
            ),
        }
    }
}

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

fn portal(forget: bool) -> Result<Input> {
    let connection = Connection::session().context("no session bus")?;
    let portal = Proxy::new(
        &connection,
        PORTAL,
        PORTAL_PATH,
        "org.freedesktop.portal.ScreenCast",
    )?;

    let session = portal_request(&connection, |options| {
        options.insert("session_handle_token", crate::ID.into());
        portal.call::<_, _, OwnedObjectPath>("CreateSession", &(options,))
    })?;
    let session: String = session
        .get("session_handle")
        .context("portal returned no session")?
        .try_clone()?
        .try_into()?;
    let session = ObjectPath::try_from(session)?;

    const MONITOR: u32 = 1;
    const VIRTUAL: u32 = 4;
    const CURSOR_IN_PICTURE: u32 = 2;
    const REMEMBER_UNTIL_REVOKED: u32 = 2;
    let available: u32 = portal.get_property("AvailableSourceTypes")?;
    let token_path = token_path();
    let token = token_path
        .as_ref()
        .filter(|_| !forget)
        .and_then(|p| std::fs::read_to_string(p).ok());
    portal_request(&connection, |options| {
        options.insert("types", ((MONITOR | VIRTUAL) & available).into());
        options.insert("cursor_mode", CURSOR_IN_PICTURE.into());
        options.insert("persist_mode", REMEMBER_UNTIL_REVOKED.into());
        if let Some(token) = token {
            options.insert("restore_token", token.into());
        }
        portal.call::<_, _, OwnedObjectPath>("SelectSources", &(&session, options))
    })?;
    let started = portal_request(&connection, |options| {
        portal.call::<_, _, OwnedObjectPath>("Start", &(&session, "", options))
    })?;

    if let (Some(token), Some(path)) = (started.get("restore_token"), token_path) {
        let token: String = token.try_clone()?.try_into()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, token)?;
    }
    let streams: Vec<(u32, HashMap<String, OwnedValue>)> = started
        .get("streams")
        .context("portal returned no streams")?
        .try_clone()?
        .try_into()?;
    let (node, _) = streams.first().context("no screen was chosen")?;
    let fd: OwnedFd = portal.call("OpenPipeWireRemote", &(&session, Options::new()))?;
    Ok(Input::Portal {
        node: *node,
        fd,
        _connection: connection.clone(),
    })
}

fn token_path() -> Option<PathBuf> {
    Some(state_dir()?.join("portal-token"))
}

/// Where the program keeps what it has to remember.
pub fn state_dir() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")))?;
    Some(state.join(crate::ID))
}

/// Writes a file that only the user can read.
pub fn save_secret(path: &Path, contents: &[u8]) -> Result<()> {
    std::fs::create_dir_all(path.parent().context("no parent")?)?;
    // Written aside first, so a crash cannot damage it.
    let new = path.with_extension("new");
    let _ = std::fs::remove_file(&new);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?
        .write_all(contents)?;
    Ok(std::fs::rename(new, path)?)
}

/// Portal calls answer with a signal on an object whose path is known beforehand, so
/// subscribe first and call second.
fn portal_request(
    connection: &Connection,
    call: impl FnOnce(&mut Options) -> zbus::Result<OwnedObjectPath>,
) -> Result<HashMap<String, OwnedValue>> {
    let token = format!("{}{}", crate::ID, rand::random::<u32>());
    let sender = connection
        .unique_name()
        .context("not connected to the session bus")?
        .trim_start_matches(':')
        .replace('.', "_");
    let path = format!("{PORTAL_PATH}/request/{sender}/{token}");
    let request = Proxy::new(
        connection,
        PORTAL,
        path.as_str(),
        "org.freedesktop.portal.Request",
    )?;
    let mut responses = request.receive_signal("Response")?;
    let mut options = Options::new();
    options.insert("handle_token", token.as_str().into());
    call(&mut options)?;
    let response = responses.next().context("the portal went away")?;
    let (code, results): (u32, HashMap<String, OwnedValue>) = response.body().deserialize()?;
    match code {
        0 => Ok(results),
        1 => bail!("screen sharing was declined"),
        _ => bail!("the screen sharing dialog failed"),
    }
}
