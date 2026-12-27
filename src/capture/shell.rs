// SPDX-License-Identifier: GPL-3.0-only

//! Capture through the interface GNOME Shell has for its own tools and remote desktop.
//! Only the program that made a stream can control it.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use tracing::{debug, info, warn};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Type, Value};

use super::{Options, Place, Source};

const NAME: &str = "org.gnome.Mutter.ScreenCast";

pub struct Stream {
    node: u32,
    session: Proxy<'static>,
    closed: Arc<AtomicBool>,
    /// The monitors there were before we added one.
    before: Option<HashSet<String>>,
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
            Source::Virtual(..) => monitors.as_ref().ok().and_then(|m| m.connectors().ok()),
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

type Mode = (
    String,
    i32,
    i32,
    f64,
    f64,
    Vec<f64>,
    std::collections::HashMap<String, OwnedValue>,
);
type Properties = std::collections::HashMap<String, OwnedValue>;

/// Which one it is (first its connector), and what it can show.
type Connected = ((String, String, String, String), Vec<Mode>, Properties);

#[derive(Deserialize, Type)]
struct State {
    serial: u32,
    monitors: Vec<Connected>,
    logical: Vec<Logical>,
    properties: Properties,
}

/// Position, scale, transform, whether it is the primary one, and its monitors.
type Logical = (
    i32,
    i32,
    f64,
    u32,
    bool,
    Vec<(String, String, String, String)>,
    Properties,
);

#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// The arrangement of the monitors, as in the display settings.
struct Monitors(Proxy<'static>);

impl Monitors {
    fn new(connection: &Connection) -> Result<Self> {
        const NAME: &str = "org.gnome.Mutter.DisplayConfig";
        let path = "/org/gnome/Mutter/DisplayConfig";
        Ok(Self(Proxy::new(connection, NAME, path, NAME)?))
    }

    fn state(&self) -> Result<State> {
        Ok(self
            .0
            .call_method("GetCurrentState", &())?
            .body()
            .deserialize()?)
    }

    fn connectors(&self) -> Result<HashSet<String>> {
        Ok(self.state()?.monitors.into_iter().map(|m| m.0.0).collect())
    }

    /// Moves the monitor that is not in `before` to its place, once it is there. That takes
    /// until somebody asks for its picture.
    fn settle(
        &self,
        before: &HashSet<String>,
        place: Place,
        scale: Option<f64>,
        closed: &AtomicBool,
    ) -> Result<()> {
        let until = Instant::now() + Duration::from_secs(60);
        while Instant::now() < until && !closed.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
            let state = self.state()?;
            let new = state.logical.iter().position(|l| {
                l.5.iter()
                    .any(|m| !before.contains(&m.0) && m.0.starts_with("Meta-"))
            });
            let Some(new) = new else { continue };
            return self.arrange(&state, new, place, scale);
        }
        debug!("no extra monitor appeared");
        Ok(())
    }

    fn arrange(&self, state: &State, new: usize, place: Place, scale: Option<f64>) -> Result<()> {
        const LOGICAL: u32 = 1;
        const TEMPORARY: u32 = 1;
        let layout = state
            .properties
            .get("layout-mode")
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(LOGICAL);
        let current = |connector: &str| {
            let monitor = state.monitors.iter().find(|m| m.0.0 == connector)?;
            let is = |m: &Mode| {
                m.6.get("is-current")
                    .is_some_and(|v| bool::try_from(v) == Ok(true))
            };
            monitor.1.iter().find(|m| is(m))
        };
        let built_in = |l: &Logical| {
            l.5.iter().any(|m| {
                state.monitors.iter().any(|s| {
                    s.0.0 == m.0
                        && s.2
                            .get("is-builtin")
                            .is_some_and(|v| bool::try_from(v) == Ok(true))
                })
            })
        };
        let next_to = |test: &dyn Fn(&Logical) -> bool| {
            (0..state.logical.len()).find(|&i| i != new && test(&state.logical[i]))
        };
        let anchor = next_to(&built_in)
            .or_else(|| next_to(&|l| l.4))
            .or_else(|| next_to(&|_| true))
            .context("it is the only monitor")?;
        // Some programs cannot make up their mind about their size between monitors that
        // want things in different sizes.
        let main = next_to(&|l| l.4).unwrap_or(anchor);
        let wanted = scale.unwrap_or(state.logical[main].2);
        let own = state.logical[new].5.first().and_then(|m| current(&m.0));
        let own = own.map_or(1.0, |mode| nearest(&mode.5, wanted));
        let scales: Vec<f64> = (0..state.logical.len())
            .map(|i| if i == new { own } else { state.logical[i].2 })
            .collect();
        let mut areas = Vec::new();
        for ((x, y, _, transform, _, monitors, _), scale) in state.logical.iter().zip(&scales) {
            let mode = monitors
                .first()
                .and_then(|m| current(&m.0))
                .context("a monitor without a mode")?;
            let scale = if layout == LOGICAL { *scale } else { 1.0 };
            let side = |n: i32| (f64::from(n) / scale).round() as i32;
            let (width, height) = match transform % 2 {
                0 => (side(mode.1), side(mode.2)),
                _ => (side(mode.2), side(mode.1)),
            };
            areas.push(Area {
                x: *x,
                y: *y,
                width,
                height,
            });
        }
        if !put(&mut areas, new, anchor, place) {
            bail!("another monitor is in the way");
        }
        let mut logical = Vec::new();
        for ((l, area), scale) in state.logical.iter().zip(&areas).zip(&scales) {
            let mut monitors = Vec::new();
            for m in &l.5 {
                let mode = current(&m.0).context("a monitor without a mode")?;
                monitors.push((m.0.as_str(), mode.0.as_str(), Options::new()));
            }
            logical.push((area.x, area.y, *scale, l.3, l.4, monitors));
        }
        let mut options = Options::new();
        let can_change = state
            .properties
            .get("supports-changing-layout-mode")
            .is_some_and(|v| bool::try_from(v) == Ok(true));
        if can_change {
            options.insert("layout-mode", Value::from(layout));
        }
        self.0.call::<_, _, ()>(
            "ApplyMonitorsConfig",
            &(state.serial, TEMPORARY, logical, options),
        )?;
        let given = state.logical[new].2;
        info!("the extra monitor is in its place, at scale {own}; GNOME gave it {given}");
        Ok(())
    }
}

/// The one of the scales a monitor can have that is closest to `wanted`.
fn nearest(scales: &[f64], wanted: f64) -> f64 {
    let far = |s: &f64| (s - wanted).abs();
    let best = scales.iter().min_by(|a, b| far(a).total_cmp(&far(b)));
    best.copied().unwrap_or(1.0)
}

/// Moves one area next to another, and then all so that they start at zero, as GNOME wants
/// it. Returns false if it would cover something.
fn put(areas: &mut [Area], new: usize, anchor: usize, place: Place) -> bool {
    let (a, mut n) = (areas[anchor], areas[new]);
    let middle = |start: i32, long: i32, short: i32| start + (long - short) / 2;
    (n.x, n.y) = match place {
        Place::Above => (middle(a.x, a.width, n.width), a.y - n.height),
        Place::Below => (middle(a.x, a.width, n.width), a.y + a.height),
        Place::Left => (a.x - n.width, a.y),
        Place::Right => (a.x + a.width, a.y),
    };
    let covers = |o: &Area| {
        n.x < o.x + o.width && o.x < n.x + n.width && n.y < o.y + o.height && o.y < n.y + n.height
    };
    if (0..areas.len()).any(|i| i != new && covers(&areas[i])) {
        return false;
    }
    areas[new] = n;
    let left = areas.iter().map(|a| a.x).min().unwrap_or(0);
    let top = areas.iter().map(|a| a.y).min().unwrap_or(0);
    for area in areas {
        area.x -= left;
        area.y -= top;
    }
    true
}

impl Drop for Stream {
    fn drop(&mut self) {
        debug!("ending the recording");
        // Also ends the thread that waits for the end.
        let _ = self.session.call::<_, _, ()>("Stop", &());
        // GNOME ends other recordings when it takes a monitor away, which it does a little
        // later. Wait for that, since a new recording may come next.
        let Some(before) = &self.before else { return };
        let Ok(monitors) = Monitors::new(self.session.connection()) else {
            return;
        };
        let until = Instant::now() + Duration::from_secs(1);
        while Instant::now() < until
            && monitors
                .connectors()
                .is_ok_and(|now| !now.is_subset(before))
        {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_is_one_the_monitor_can_have() {
        assert_eq!(nearest(&[1.0, 1.2467, 1.5], 1.25), 1.2467);
        assert_eq!(nearest(&[1.0], 2.0), 1.0);
        assert_eq!(nearest(&[], 2.0), 1.0);
    }

    #[test]
    fn extra_monitor_goes_where_asked() {
        let area = |x, y, width, height| Area {
            x,
            y,
            width,
            height,
        };
        let laptop = area(0, 0, 1536, 960);
        let extra = area(1536, 0, 1920, 1080);
        let mut areas = [laptop, extra];
        assert!(put(&mut areas, 1, 0, Place::Above));
        assert_eq!(areas, [area(192, 1080, 1536, 960), area(0, 0, 1920, 1080)]);
        let mut areas = [laptop, extra];
        assert!(put(&mut areas, 1, 0, Place::Left));
        assert_eq!(areas, [area(1920, 0, 1536, 960), area(0, 0, 1920, 1080)]);
        let mut areas = [laptop, extra, area(0, -1000, 1000, 1000)];
        assert!(!put(&mut areas, 1, 0, Place::Above));
        assert_eq!(areas[1], extra);
    }
}
