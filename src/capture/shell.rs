// SPDX-License-Identifier: GPL-3.0-only

//! Capture through the interface GNOME Shell has for its own tools and remote desktop.
//! Only the program that made a stream can control it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tracing::{debug, warn};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedObjectPath;

use super::monitors::{Before, Monitors};
use super::{Options, Source};

const NAME: &str = "org.gnome.Mutter.ScreenCast";

pub struct Stream {
    node: u32,
    session: Proxy<'static>,
    closed: Arc<AtomicBool>,
    /// The monitors there were before we added one.
    before: Option<Before>,
}

fn session(connection: &Connection) -> Result<Proxy<'static>> {
    let screencast = Proxy::new(connection, NAME, "/org/gnome/Mutter/ScreenCast", NAME)?;
    let path: OwnedObjectPath = screencast.call("CreateSession", &(Options::new(),))?;
    Ok(Proxy::new(
        connection,
        NAME,
        path,
        "org.gnome.Mutter.ScreenCast.Session",
    )?)
}

fn record(session: &Proxy, source: &Source) -> zbus::Result<OwnedObjectPath> {
    const CURSOR_IN_PICTURE: u32 = 1;
    let mut options = Options::from([("cursor-mode", CURSOR_IN_PICTURE.into())]);
    match source {
        Source::Monitor(connector) => session.call("RecordMonitor", &(connector, options)),
        Source::Window(id) => {
            options.insert("window-id", (*id).into());
            session.call("RecordWindow", &(options,))
        }
        _ => {
            options.insert("is-platform", true.into());
            session.call("RecordVirtual", &(options,))
        }
    }
}

/// Whether there still is a window with this number.
pub fn has_window(id: u64) -> bool {
    Connection::session()
        .map_err(anyhow::Error::from)
        .and_then(|c| {
            let session = session(&c)?;
            let found = record(&session, &Source::Window(id)).is_ok();
            let _ = session.call::<_, _, ()>("Stop", &());
            Ok(found)
        })
        .unwrap_or(false)
}

impl Stream {
    pub fn open(source: &Source) -> Result<Self> {
        let connection = Connection::session().context("no session bus")?;
        let monitors = Monitors::new(&connection);
        let before = match source {
            Source::Virtual(..) => monitors
                .as_ref()
                .ok()
                .and_then(|m| Some(Before::new(&m.state().ok()?))),
            _ => None,
        };
        let session = session(&connection)?;
        let stream = record(&session, source).context("GNOME Shell cannot record that")?;
        let stream = Proxy::new(
            &connection,
            NAME,
            stream,
            "org.gnome.Mutter.ScreenCast.Stream",
        )?;
        let mut added = stream.receive_signal("PipeWireStreamAdded")?;
        let mut ends = session.receive_signal("Closed")?;
        let closed = Arc::new(AtomicBool::new(false));
        let flag = closed.clone();
        std::thread::spawn(move || {
            ends.next();
            flag.store(true, Ordering::Relaxed);
        });
        let mut this = Self {
            node: 0,
            session,
            closed,
            before: before.clone(),
        };
        this.session.call::<_, _, ()>("Start", &())?;
        let node = added
            .next()
            .context("GNOME Shell went away")?
            .body()
            .deserialize()?;
        if let (&Source::Virtual(place, scale), Some(before), Ok(monitors)) =
            (source, before, monitors)
        {
            let closed = this.closed.clone();
            std::thread::spawn(move || {
                if let Err(e) = monitors.settle(&before, place, scale, &closed) {
                    warn!("the extra monitor stays where GNOME put it: {e:#}");
                }
            });
        }
        this.node = node;
        Ok(this)
    }

    pub fn node(&self) -> u32 {
        self.node
    }

    /// Ends the recording even if GNOME Shell does not answer now: it ends what belongs to
    /// a connection that is gone.
    pub fn abandon(&self) {
        if let Err(e) = self.session.connection().clone().close() {
            warn!("cannot leave the session bus: {e}");
        }
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        debug!("ending the recording");
        let monitors =
            (self.before.as_ref()).and_then(|_| Monitors::new(self.session.connection()).ok());
        // Somebody may have changed them on purpose meanwhile.
        let old = self.before.as_ref().and_then(|b| b.layout.as_ref());
        let untouched = old
            .zip(monitors.as_ref())
            .is_some_and(|(old, monitors)| monitors.has_scales_of(old));
        // Also ends the thread that waits for the end.
        let _ = self.session.call::<_, _, ()>("Stop", &());
        // GNOME ends other recordings when it takes a monitor away, which it does a little
        // later. Wait for that, since a new recording may come next.
        let (Some(before), Some(monitors)) = (&self.before, monitors) else {
            return;
        };
        let until = Instant::now() + Duration::from_secs(1);
        while Instant::now() < until
            && monitors
                .connectors()
                .is_ok_and(|now| !now.is_subset(&before.connectors))
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        if untouched && let Err(e) = monitors.give_back(before) {
            warn!("the monitors may have another layout than before: {e:#}");
        }
    }
}
