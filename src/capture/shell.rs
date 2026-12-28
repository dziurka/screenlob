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
        Ok(self.state()?.connectors())
    }

    /// Moves the monitor that is not in `before` to its place, once it is there. That takes
    /// until somebody asks for its picture.
    fn settle(
        &self,
        before: &Before,
        place: Place,
        scale: Option<f64>,
        closed: &AtomicBool,
    ) -> Result<()> {
        let until = Instant::now() + Duration::from_secs(60);
        while Instant::now() < until && !closed.load(Ordering::Relaxed) {
            // Often, as GNOME may have changed the scale of the others until then.
            std::thread::sleep(Duration::from_millis(30));
            let state = self.state()?;
            let new = state.logical.iter().position(|l| {
                l.5.iter()
                    .any(|m| !before.connectors.contains(&m.0) && m.0.starts_with("Meta-"))
            });
            let Some(new) = new else { continue };
            return self.arrange(&state, before, new, place, scale);
        }
        debug!("no extra monitor appeared");
        Ok(())
    }

    /// Gives the extra monitor its place and scale, and the others what they had before it.
    /// GNOME makes up a new layout when a monitor appears, or takes one it has saved, and
    /// both may come with other scales.
    fn arrange(
        &self,
        state: &State,
        before: &Before,
        new: usize,
        place: Place,
        scale: Option<f64>,
    ) -> Result<()> {
        let mut now = Layout::new(state)?;
        let given = now.screens[new].scale;
        let extra = now.screens.remove(new);
        let connected = state.connectors();
        let mut layout = match &before.layout {
            // Unless somebody has unplugged one meanwhile.
            Some(old) if before.connectors.is_subset(&connected) => {
                if old.screens != now.screens {
                    let scales = |l: &Layout| l.screens.iter().map(|s| s.scale).collect::<Vec<_>>();
                    info!(
                        "GNOME had changed the other monitors, from scale {:?} to {:?}",
                        scales(old),
                        scales(&now),
                    );
                }
                old.clone()
            }
            _ => now,
        };
        let anchor = (layout.screens.iter().position(|s| s.built_in))
            .or_else(|| layout.screens.iter().position(|s| s.primary))
            .unwrap_or(0);
        let main = layout.screens.iter().find(|s| s.primary);
        let main = main.or(layout.screens.get(anchor));
        // Some programs cannot make up their mind about their size between monitors that
        // want things in different sizes.
        let wanted = scale
            .or(main.map(|s| s.scale))
            .context("it is the only monitor")?;
        let own = nearest(&extra.scales, wanted);
        layout.screens.push(Screen {
            scale: own,
            primary: false,
            ..extra
        });
        let mut areas: Vec<Area> = layout.screens.iter().map(|s| s.area(layout.mode)).collect();
        if !put(&mut areas, layout.screens.len() - 1, anchor, place) {
            bail!("another monitor is in the way");
        }
        for (screen, area) in layout.screens.iter_mut().zip(areas) {
            (screen.x, screen.y) = (area.x, area.y);
        }
        self.apply(state, &layout)?;
        info!("the extra monitor is in its place, at scale {own}, before that {given}");
        Ok(())
    }

    /// Until the next change of monitors, and nothing that GNOME remembers.
    fn apply(&self, state: &State, layout: &Layout) -> Result<()> {
        const TEMPORARY: u32 = 1;
        let logical: Vec<_> = (layout.screens.iter())
            .map(|s| {
                let monitors: Vec<_> = (s.monitors.iter())
                    .map(|(connector, mode)| (connector.as_str(), mode.as_str(), Options::new()))
                    .collect();
                (s.x, s.y, s.scale, s.transform, s.primary, monitors)
            })
            .collect();
        let mut options = Options::new();
        let can_change = state
            .properties
            .get("supports-changing-layout-mode")
            .is_some_and(|v| bool::try_from(v) == Ok(true));
        if can_change {
            options.insert("layout-mode", Value::from(layout.mode));
        }
        self.0.call::<_, _, ()>(
            "ApplyMonitorsConfig",
            &(state.serial, TEMPORARY, logical, options),
        )?;
        Ok(())
    }

    /// Whether the monitors have the same scales as in `layout`.
    fn has_scales_of(&self, layout: &Layout) -> bool {
        let now = self.state().and_then(|state| Layout::new(&state));
        now.is_ok_and(|now| {
            (layout.screens.iter()).all(|old| {
                let same = now.screens.iter().find(|s| s.monitors == old.monitors);
                same.is_some_and(|s| s.scale == old.scale)
            })
        })
    }

    /// Gives the monitors what they had, now that the extra one is gone.
    fn give_back(&self, before: &Before) -> Result<()> {
        let state = self.state()?;
        let Some(old) = &before.layout else {
            return Ok(());
        };
        if state.connectors() == before.connectors && Layout::new(&state)? != *old {
            info!("giving the monitors their layout back");
            self.apply(&state, old)?;
        }
        Ok(())
    }
}

impl State {
    fn connectors(&self) -> HashSet<String> {
        self.monitors.iter().map(|m| m.0.0.clone()).collect()
    }
}

/// The monitors as they were before we added one.
#[derive(Clone)]
struct Before {
    connectors: HashSet<String>,
    layout: Option<Layout>,
}

impl Before {
    fn new(state: &State) -> Self {
        Self {
            connectors: state.connectors(),
            layout: Layout::new(state).ok(),
        }
    }
}

/// Where the monitors are.
#[derive(Debug, Clone, PartialEq)]
struct Layout {
    /// Whether places count pixels, or pixels divided by the scale.
    mode: u32,
    screens: Vec<Screen>,
}

/// One area of the desktop, which several monitors may show.
#[derive(Debug, Clone, PartialEq)]
struct Screen {
    x: i32,
    y: i32,
    scale: f64,
    transform: u32,
    primary: bool,
    built_in: bool,
    /// By connector, with the name of the mode of each.
    monitors: Vec<(String, String)>,
    /// In pixels.
    size: (i32, i32),
    /// Those it can have.
    scales: Vec<f64>,
}

impl Layout {
    const LOGICAL: u32 = 1;

    fn new(state: &State) -> Result<Self> {
        let is = |properties: &Properties, name: &str| {
            (properties.get(name)).is_some_and(|v| bool::try_from(v) == Ok(true))
        };
        let screens = state.logical.iter().map(|l| {
            let mut monitors = Vec::new();
            let (mut size, mut scales, mut built_in) = (None, Vec::new(), false);
            for (connector, ..) in &l.5 {
                let monitor = state.monitors.iter().find(|m| m.0.0 == *connector);
                let mode = monitor
                    .and_then(|m| m.1.iter().find(|mode| is(&mode.6, "is-current")))
                    .context("a monitor without a mode")?;
                built_in |= monitor.is_some_and(|m| is(&m.2, "is-builtin"));
                if size.is_none() {
                    size = Some((mode.1, mode.2));
                    scales.clone_from(&mode.5);
                }
                monitors.push((connector.clone(), mode.0.clone()));
            }
            Ok(Screen {
                x: l.0,
                y: l.1,
                scale: l.2,
                transform: l.3,
                primary: l.4,
                built_in,
                monitors,
                size: size.context("an area without a monitor")?,
                scales,
            })
        });
        Ok(Self {
            mode: (state.properties.get("layout-mode"))
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(Self::LOGICAL),
            screens: screens.collect::<Result<_>>()?,
        })
    }
}

impl Screen {
    fn area(&self, mode: u32) -> Area {
        let scale = if mode == Layout::LOGICAL {
            self.scale
        } else {
            1.0
        };
        let side = |n: i32| (f64::from(n) / scale).round() as i32;
        let (width, height) = match self.transform % 2 {
            0 => (side(self.size.0), side(self.size.1)),
            _ => (side(self.size.1), side(self.size.0)),
        };
        Area {
            x: self.x,
            y: self.y,
            width,
            height,
        }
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
        let monitors =
            (self.before.as_ref()).and_then(|_| Monitors::new(self.session.connection()).ok());
        // Somebody may have changed them on purpose meanwhile.
        let untouched = match (&self.before, &monitors) {
            (
                Some(Before {
                    layout: Some(old), ..
                }),
                Some(monitors),
            ) => monitors.has_scales_of(old),
            _ => false,
        };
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
