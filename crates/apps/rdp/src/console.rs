//! Lock mode: the run of viewers that locks this computer's screen, and the layout its owner (its
//! first viewer, or one that replaced the others) publishes as `ConsoleLayout` for the portal.
//! When the owner leaves, the viewer that joined next owns the run and its layout is published.

use crate::control::Status;
use ironrdp_displaycontrol::pdu::{DisplayControlCapabilities, DisplayControlMonitorLayout};
use ironrdp_pdu::gcc;
use repriseconf::remote::{LaptopScreen, RemoteDesktop};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

/// A monitor as `ConsoleLayout` gives it: x, y, width, height and scale in percent.
pub type Monitor = (i32, i32, i32, i32, u32);

/// How long Display Control layouts must stop coming before the last one is published.
pub const SETTLE: Duration = Duration::from_millis(250);

/// The viewers shown the session together, from the first one joining until the last one's
/// display goes. One for the server, shared by every connection.
#[derive(Clone)]
pub struct Console(Arc<Shared>);

struct Shared {
    /// Its `console_layout` is kept here.
    status: watch::Sender<Status>,
    config: watch::Receiver<RemoteDesktop>,
    /// Whether `[power] locker` names another locker, which turns lock mode off.
    locker_set: Box<dyn Fn() -> bool + Send + Sync>,
    /// Whether the session is away from its seat, which turns lock mode on.
    seat_away: Box<dyn Fn() -> bool + Send + Sync>,
    run: Mutex<Run>,
}

#[derive(Default)]
struct Run {
    /// Each viewer by id, in joining order, with the layout it would publish as owner (None
    /// until a viewer that took the run over has its monitors).
    viewers: BTreeMap<u64, Option<Vec<Monitor>>>,
    lock: bool,
    /// The viewer whose layouts are published.
    owner: Option<u64>,
    /// What each viewer runs when the run passes to it from a viewer leaving.
    owning: BTreeMap<u64, Arc<dyn Fn() + Send + Sync>>,
    next: u64,
}

impl Console {
    pub fn new(
        status: watch::Sender<Status>,
        config: watch::Receiver<RemoteDesktop>,
        locker_set: impl Fn() -> bool + Send + Sync + 'static,
        seat_away: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Console {
        Console(Arc::new(Shared {
            status,
            config,
            locker_set: Box::new(locker_set),
            seat_away: Box::new(seat_away),
            run: Mutex::default(),
        }))
    }

    /// Whether a viewer joining now would be in a lock-mode run, whose screens it may come to own.
    pub fn would_lock(&self) -> bool {
        let run = self.0.run.lock().unwrap();
        match run.viewers.is_empty() {
            true => self.configured_lock(),
            false => run.lock,
        }
    }

    fn configured_lock(&self) -> bool {
        (self.0.seat_away)()
            || self.0.config.borrow().laptop_screen == LaptopScreen::Lock && !(self.0.locker_set)()
    }

    /// Joins the run of viewers, starting one with `laptop_screen` as configured now when none
    /// runs. The first viewer of a lock-mode run publishes `monitors`.
    pub fn join(&self, monitors: Vec<Monitor>) -> Joined {
        let mut run = self.0.run.lock().unwrap();
        let id = run.next;
        run.next += 1;
        if run.viewers.is_empty() {
            run.lock = self.configured_lock();
            run.owner = run.lock.then_some(id);
            if run.lock {
                self.publish(monitors.clone());
            }
        }
        run.viewers.insert(id, Some(monitors));
        Joined {
            console: self.clone(),
            id,
            lock: run.lock,
        }
    }

    /// Joins the run going on in place of its other viewers, its layout kept once
    /// [`Place::take_layout`] gives it; None when no viewer is in a run.
    pub fn take_over(&self) -> Option<Place> {
        let mut run = self.0.run.lock().unwrap();
        if run.viewers.is_empty() {
            return None;
        }
        let id = run.next;
        run.next += 1;
        run.viewers.insert(id, None);
        if run.lock {
            run.owner = Some(id);
        }
        Some(Place(Joined {
            console: self.clone(),
            id,
            lock: run.lock,
        }))
    }

    fn publish(&self, layout: Vec<Monitor>) {
        self.0.status.send_if_modified(|s| {
            let changed = s.console_layout != layout;
            s.console_layout = layout;
            changed
        });
    }

    /// Keeps `layout` as `id`'s; true if `id` owns the run, so it was published.
    fn publish_as(&self, id: u64, layout: Vec<Monitor>) -> bool {
        let mut run = self.0.run.lock().unwrap();
        let owner = run.owner == Some(id);
        if owner {
            self.publish(layout.clone());
        }
        if let Some(kept) = run.viewers.get_mut(&id) {
            *kept = Some(layout);
        }
        owner
    }
}

/// A place in a run taken over at login, until its client's monitors are known. Left when
/// dropped.
pub struct Place(Joined);

impl Place {
    /// Keeps `monitors` as its layout, published if it owns the run.
    pub fn take_layout(self, monitors: Vec<Monitor>) -> Joined {
        self.0.console.publish_as(self.0.id, monitors);
        self.0
    }
}

/// A viewer's place in its run, with its layout kept; left when dropped.
pub struct Joined {
    console: Console,
    id: u64,
    lock: bool,
}

impl Joined {
    pub fn lock(&self) -> bool {
        self.lock
    }

    /// Whether this viewer's layout is the one published now.
    pub fn owns(&self) -> bool {
        self.console.0.run.lock().unwrap().owner == Some(self.id)
    }

    /// This viewer's kept layout: its last settled Display Control layout, else the monitors it
    /// joined with.
    pub fn layout(&self) -> Vec<Monitor> {
        let run = self.console.0.run.lock().unwrap();
        let kept = run.viewers[&self.id].clone();
        kept.expect("a joined viewer's layout is kept from its joining on")
    }

    /// Runs `owning` each time the run passes to this viewer as the one owning it leaves.
    pub fn on_owning(&self, owning: impl Fn() + Send + Sync + 'static) {
        let mut run = self.console.0.run.lock().unwrap();
        run.owning.insert(self.id, Arc::new(owning));
    }

    /// Keeps the last of each burst of `layouts` once none came for [`SETTLE`] as this viewer's
    /// layout, published while it owns the run, and passes each to `settled`. Ends with the
    /// channel.
    pub fn follow(
        &self,
        mut layouts: mpsc::UnboundedReceiver<Vec<Monitor>>,
        settled: impl Fn(&[Monitor]) + Send + 'static,
    ) {
        let (console, id) = (self.console.clone(), self.id);
        tokio::spawn(async move {
            while let Some(mut last) = layouts.recv().await {
                loop {
                    match tokio::time::timeout(SETTLE, layouts.recv()).await {
                        Ok(Some(newer)) => last = newer,
                        Ok(None) => return,
                        Err(_) => break,
                    }
                }
                match console.publish_as(id, last.clone()) {
                    true => log::info!("Display Control layout applied: {}", described(&last)),
                    false => log::info!(
                        "Display Control layout kept until this viewer owns the screens: {}",
                        described(&last)
                    ),
                }
                settled(&last);
            }
        });
    }
}

impl Drop for Joined {
    fn drop(&mut self) {
        let mut run = self.console.0.run.lock().unwrap();
        run.viewers.remove(&self.id);
        run.owning.remove(&self.id);
        let mut owning = None;
        if run.owner == Some(self.id) {
            run.owner = None;
            let next = (run.viewers.first_key_value()).map(|(&id, layout)| (id, layout.clone()));
            if let Some((next, layout)) = next {
                run.owner = Some(next);
                owning = run.owning.get(&next).cloned();
                if let Some(layout) = layout {
                    log::info!("the next viewer owns the screens: {}", described(&layout));
                    self.console.publish(layout);
                }
            }
        }
        if run.viewers.is_empty() {
            self.console.publish(Vec::new());
        }
        // Outside the run's lock: `owning` may wait on a lock whose holder takes the run's.
        drop(run);
        if let Some(owning) = owning {
            owning();
        }
    }
}

/// The pixels a published monitor may have on a side, as the compositor takes them.
const SIDES: std::ops::RangeInclusive<i32> = 200..=8192;
/// The farthest a published monitor may start from the origin on either axis.
const MAX_COORD: i32 = 8192 * 16;

pub fn described(monitors: &[Monitor]) -> String {
    let screens: Vec<String> = (monitors.iter())
        .map(|(x, y, w, h, scale)| format!("{w}x{h} at ({x}, {y}) {scale}%"))
        .collect();
    screens.join(", ")
}

/// Why the compositor would refuse `client`'s monitors as a layout, if it would.
pub fn publishable(client: &[gcc::Monitor]) -> Result<(), &'static str> {
    let side = |min: i32, max: i32| i64::from(max) - i64::from(min) + 1;
    let fits = |m: &gcc::Monitor| {
        let sides = (side(m.left, m.right), side(m.top, m.bottom));
        let sides = (i32::try_from(sides.0), i32::try_from(sides.1));
        let start =
            (-MAX_COORD..=MAX_COORD).contains(&m.left) && (-MAX_COORD..=MAX_COORD).contains(&m.top);
        matches!(sides, (Ok(w), Ok(h)) if SIDES.contains(&w) && SIDES.contains(&h)) && start
    };
    match client.iter().all(fits) {
        true => Ok(()),
        false => Err("a monitor has a side outside 200 to 8192 or starts past 131072"),
    }
}

/// `layout` as Client Monitor Data gives it, the first monitor primary.
pub fn client_monitors(layout: &[Monitor]) -> Vec<gcc::Monitor> {
    (layout.iter().enumerate())
        .map(|(i, &(x, y, w, h, _))| gcc::Monitor {
            left: x,
            top: y,
            right: x.saturating_add(w - 1),
            bottom: y.saturating_add(h - 1),
            flags: match i {
                0 => gcc::MonitorFlags::PRIMARY,
                _ => gcc::MonitorFlags::empty(),
            },
        })
        .collect()
}

/// The area each offered monitor may have, as MS-RDPEDISP's MaxMonitorAreaFactorA and B, as
/// the server advertises them.
const MONITOR_AREA: (u32, u32) = (3840, 2400);

/// `layout`'s monitors, primary first, each at its own scale or `scale`; why not when the layout
/// breaks MS-RDPEDISP's rules or gives more than `offered` monitors.
pub fn from_display_control(
    layout: &DisplayControlMonitorLayout,
    offered: u32,
    scale: u32,
) -> Result<Vec<Monitor>, String> {
    let count = layout.monitors().len();
    if count > usize::try_from(offered).unwrap_or(usize::MAX) {
        return Err(format!("{count} monitors, {offered} offered"));
    }
    let capabilities = DisplayControlCapabilities::new(offered, MONITOR_AREA.0, MONITOR_AREA.1);
    let fitted = (capabilities.map_err(|e| e.to_string()))
        .and_then(|c| layout.fit_to_capabilities(&c).map_err(|e| e.to_string()))?;
    let mut monitors = Vec::new();
    for m in fitted.monitors() {
        let (x, y) = m.position().ok_or("the primary monitor is not at 0,0")?;
        let (w, h) = m.dimensions();
        let own = (m.desktop_scale_factor()).filter(|_| m.device_scale_factor().is_some());
        let monitor = (x, y, w.cast_signed(), h.cast_signed(), own.unwrap_or(scale));
        monitors.push((m.is_primary(), monitor));
    }
    monitors.sort_by_key(|(primary, _)| !primary);
    Ok(monitors.into_iter().map(|(_, m)| m).collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ironrdp_displaycontrol::pdu::{DeviceScaleFactor, MonitorLayoutEntry};

    /// A console configured with `laptop_screen`, a locker set or not, and the status it
    /// publishes to, for a session on its seat.
    pub(crate) fn configured(
        laptop_screen: LaptopScreen,
        locker: bool,
    ) -> (
        Console,
        watch::Sender<RemoteDesktop>,
        watch::Receiver<Status>,
    ) {
        on_seat(laptop_screen, locker, false)
    }

    /// [`configured`] for a session `away` from its seat or not.
    fn on_seat(
        laptop_screen: LaptopScreen,
        locker: bool,
        away: bool,
    ) -> (
        Console,
        watch::Sender<RemoteDesktop>,
        watch::Receiver<Status>,
    ) {
        let (config, config_rx) = watch::channel(RemoteDesktop {
            laptop_screen,
            ..RemoteDesktop::default()
        });
        let (status, status_rx) = watch::channel(Status::default());
        (
            Console::new(status, config_rx, move || locker, move || away),
            config,
            status_rx,
        )
    }

    /// A Display Control layout of `monitors`, the first primary.
    pub(crate) fn layout(monitors: &[(i32, i32, u32, u32)]) -> DisplayControlMonitorLayout {
        let entries: Vec<MonitorLayoutEntry> = (monitors.iter().enumerate())
            .map(|(i, &(x, y, w, h))| {
                let entry = match i {
                    0 => MonitorLayoutEntry::new_primary(w, h),
                    _ => MonitorLayoutEntry::new_secondary(w, h),
                };
                entry.unwrap().with_position(x, y).unwrap()
            })
            .collect();
        DisplayControlMonitorLayout::new(&entries).unwrap()
    }

    /// A Display Control layout of `monitors` (primary, x, y, width, height) as a client may
    /// send it, unchecked.
    pub(crate) fn sent(monitors: &[(bool, i32, i32, u32, u32)]) -> DisplayControlMonitorLayout {
        let mut bytes = Vec::new();
        let mut put = |v: u32| bytes.extend_from_slice(&v.to_le_bytes());
        put(40);
        put(u32::try_from(monitors.len()).unwrap());
        for &(primary, x, y, w, h) in monitors {
            for v in [
                u32::from(primary),
                x.cast_unsigned(),
                y.cast_unsigned(),
                w,
                h,
            ] {
                put(v);
            }
            (0..5).for_each(|_| put(0));
        }
        ironrdp_core::decode(&bytes).unwrap()
    }

    const FIRST: [Monitor; 2] = [(0, 0, 2560, 1440, 100), (2560, 0, 1920, 1080, 100)];
    const SECOND: [Monitor; 1] = [(0, 0, 1280, 800, 100)];

    fn published(status: &watch::Receiver<Status>) -> Vec<Monitor> {
        status.borrow().console_layout.clone()
    }

    #[test]
    fn the_first_lock_mode_viewer_publishes_its_monitors() {
        let (console, _config, status) = configured(LaptopScreen::Lock, false);
        assert!(published(&status).is_empty(), "nothing before a viewer");
        let first = console.join(FIRST.to_vec());
        assert!(first.lock());
        assert_eq!(published(&status), FIRST);
        drop(first);
        assert!(published(&status).is_empty(), "nothing once the run ends");

        let (console, _config, status) = configured(LaptopScreen::Show, false);
        let shown = console.join(FIRST.to_vec());
        assert!(!shown.lock());
        assert!(published(&status).is_empty(), "nothing in show mode");
    }

    #[test]
    fn a_locker_set_runs_in_show_mode() {
        let (console, _config, status) = configured(LaptopScreen::Lock, true);
        assert!(!console.join(FIRST.to_vec()).lock());
        assert!(published(&status).is_empty());
    }

    #[test]
    fn a_session_away_from_the_seat_runs_lock_mode_whatever_laptop_screen_says() {
        let (console, _config, status) = on_seat(LaptopScreen::Show, true, true);
        assert!(console.would_lock());
        let joined = console.join(FIRST.to_vec());
        assert!(joined.lock());
        assert_eq!(published(&status), FIRST);
    }

    #[tokio::test(start_paused = true)]
    async fn a_display_control_layout_replaces_the_published_layout_after_the_debounce() {
        let (console, _config, status) = configured(LaptopScreen::Lock, false);
        let first = console.join(FIRST.to_vec());
        let (layouts, rx) = mpsc::unbounded_channel();
        let passed = Arc::new(Mutex::new(Vec::new()));
        let to = passed.clone();
        first.follow(rx, move |l| to.lock().unwrap().push(l.to_vec()));
        layouts.send(SECOND.to_vec()).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let last = vec![(0, 0, 1440, 900, 100)];
        layouts.send(last.clone()).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            published(&status),
            FIRST,
            "a burst still coming is not published"
        );
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(
            published(&status),
            last,
            "the burst's last layout, 250 ms after it"
        );
        assert_eq!(*passed.lock().unwrap(), [last], "and it alone is passed on");
    }

    #[tokio::test(start_paused = true)]
    async fn a_later_viewers_layout_is_not_published_but_passed_on() {
        let (console, _config, status) = configured(LaptopScreen::Lock, false);
        let first = console.join(FIRST.to_vec());
        let later = console.join(SECOND.to_vec());
        assert!(later.lock(), "a later viewer runs in its run's mode");
        assert!(first.owns() && !later.owns());
        assert_eq!(published(&status), FIRST, "its monitors are not published");
        let (layouts, rx) = mpsc::unbounded_channel();
        let passed = Arc::new(Mutex::new(Vec::new()));
        let to = passed.clone();
        later.follow(rx, move |layout| to.lock().unwrap().push(layout.to_vec()));
        let _ = layouts.send(SECOND.to_vec());
        tokio::time::sleep(SETTLE * 2).await;
        assert_eq!(
            *passed.lock().unwrap(),
            [SECOND],
            "its picture is fitted to its own layout"
        );
        assert_eq!(
            published(&status),
            FIRST,
            "nor are its Display Control layouts"
        );
        drop(later);
        assert_eq!(published(&status), FIRST, "its leaving moves nothing");
        drop(first);
        assert!(published(&status).is_empty());
    }

    #[test]
    fn the_next_viewer_owns_the_run_and_its_monitors_are_published_when_the_owner_leaves() {
        let (console, _config, status) = configured(LaptopScreen::Lock, false);
        let first = console.join(FIRST.to_vec());
        let second = console.join(SECOND.to_vec());
        let third = console.join(vec![(0, 0, 1024, 768, 100)]);
        assert_eq!(published(&status), FIRST);
        drop(first);
        assert_eq!(published(&status), SECOND, "the second viewer's monitors");
        let last = vec![(0, 0, 1440, 900, 100)];
        assert!(
            console.publish_as(second.id, last.clone()),
            "it owns the run"
        );
        assert_eq!(published(&status), last);
        drop(third);
        assert_eq!(
            published(&status),
            last,
            "a later viewer leaving moves nothing"
        );
        drop(second);
        assert!(
            published(&status).is_empty(),
            "the run ends with the last viewer"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_later_viewers_display_control_layout_is_published_once_it_owns_the_run() {
        let (console, _config, status) = configured(LaptopScreen::Lock, false);
        let first = console.join(FIRST.to_vec());
        let later = console.join(SECOND.to_vec());
        let (layouts, rx) = mpsc::unbounded_channel();
        let passed = Arc::new(Mutex::new(Vec::new()));
        let to = passed.clone();
        later.follow(rx, move |layout| to.lock().unwrap().push(layout.to_vec()));
        let resized = vec![(0, 0, 1440, 900, 100)];
        layouts.send(resized.clone()).unwrap();
        tokio::time::sleep(SETTLE * 2).await;
        assert_eq!(
            published(&status),
            FIRST,
            "the first viewer still owns the run"
        );
        drop(first);
        assert!(later.owns());
        assert_eq!(
            published(&status),
            resized,
            "its last layout, not the monitors it joined with"
        );
        let wider = vec![(0, 0, 1600, 900, 100)];
        layouts.send(wider.clone()).unwrap();
        tokio::time::sleep(SETTLE * 2).await;
        assert_eq!(
            published(&status),
            wider,
            "and the layouts it sends from then on"
        );
        assert_eq!(*passed.lock().unwrap(), [resized, wider]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_owner_leaving_mid_burst_publishes_nothing_of_it() {
        let (console, _config, status) = configured(LaptopScreen::Lock, false);
        let first = console.join(FIRST.to_vec());
        let later = console.join(SECOND.to_vec());
        let (layouts, rx) = mpsc::unbounded_channel();
        first.follow(rx, |_| {});
        layouts.send(vec![(0, 0, 1440, 900, 100)]).unwrap();
        drop(first);
        tokio::time::sleep(SETTLE * 2).await;
        assert_eq!(
            published(&status),
            SECOND,
            "the viewer left owns the run, with its own monitors"
        );
        drop(later);

        let first = console.join(FIRST.to_vec());
        let (layouts, rx) = mpsc::unbounded_channel();
        first.follow(rx, |_| {});
        layouts.send(SECOND.to_vec()).unwrap();
        drop(first);
        tokio::time::sleep(SETTLE * 2).await;
        assert!(published(&status).is_empty(), "the ended run stays empty");
    }

    #[test]
    fn a_replacing_viewer_keeps_lock_mode_and_takes_the_layout() {
        let (console, _config, status) = configured(LaptopScreen::Lock, false);
        let first = console.join(FIRST.to_vec());
        let replacing = console.take_over().expect("the run is going on");
        drop(first);
        assert!(replacing.0.lock(), "the run stays in lock mode");
        assert_eq!(
            published(&status),
            FIRST,
            "the run goes on until its monitors come"
        );
        assert!(console.publish_as(replacing.0.id, SECOND.to_vec()));
        assert_eq!(published(&status), SECOND);
        assert!(
            !console.publish_as(0, FIRST.to_vec()),
            "the replaced viewer no longer publishes"
        );
        assert_eq!(published(&status), SECOND);
    }

    #[test]
    fn a_take_over_joins_the_run_going_on_as_its_owner() {
        let (console, _config, status) = configured(LaptopScreen::Lock, false);
        assert!(console.take_over().is_none(), "no run to take over");
        let first = console.join(FIRST.to_vec());
        let replacing = console.take_over().expect("the run is going on");
        assert!(replacing.0.owns() && !first.owns());
        drop(first);
        assert!(replacing.0.lock());
        let replacing = replacing.take_layout(SECOND.to_vec());
        assert_eq!(published(&status), SECOND, "its monitors are published");
        drop(replacing);
        assert!(published(&status).is_empty(), "the run ends with it");
    }

    #[test]
    fn a_take_over_in_show_mode_owns_nothing() {
        let (console, _config, status) = configured(LaptopScreen::Show, false);
        let first = console.join(FIRST.to_vec());
        assert!(!console.would_lock());
        let replacing = console.take_over().expect("the run is going on");
        assert!(!replacing.0.owns(), "a show-mode run has no owner");
        drop(first);
        assert!(!replacing.0.lock(), "the run stays in show mode");
        replacing.take_layout(SECOND.to_vec());
        assert!(published(&status).is_empty(), "nothing is published");
    }

    #[tokio::test(start_paused = true)]
    async fn a_viewer_that_took_the_run_over_publishes_the_layouts_it_follows() {
        let (console, _config, status) = configured(LaptopScreen::Lock, false);
        let first = console.join(FIRST.to_vec());
        let later = (console.take_over().expect("the run is going on")).take_layout(FIRST.to_vec());
        let (layouts, rx) = mpsc::unbounded_channel();
        later.follow(rx, |_| {});
        drop(first);
        let last = vec![(0, 0, 1440, 900, 100)];
        layouts.send(last.clone()).unwrap();
        tokio::time::sleep(SETTLE * 2).await;
        assert_eq!(published(&status), last);
    }

    #[test]
    fn the_owning_hook_runs_once_for_the_next_viewer_when_the_owner_leaves() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let counted = |joined: &Joined| {
            let n = Arc::new(AtomicUsize::new(0));
            let counter = n.clone();
            joined.on_owning(move || {
                counter.fetch_add(1, Ordering::Relaxed);
            });
            move || n.load(Ordering::Relaxed)
        };
        let (console, _config, _status) = configured(LaptopScreen::Lock, false);
        let first = console.join(FIRST.to_vec());
        let second = console.join(SECOND.to_vec());
        let third = console.join(SECOND.to_vec());
        let fourth = console.join(SECOND.to_vec());
        let (second_ran, third_ran) = (counted(&second), counted(&third));
        drop(fourth);
        assert_eq!(
            (second_ran(), third_ran()),
            (0, 0),
            "a viewer that does not own leaves"
        );
        drop(first);
        assert_eq!(
            (second_ran(), third_ran()),
            (1, 0),
            "the next viewer owns the run"
        );

        let replacing = console.take_over().expect("the run is going on");
        drop(second);
        assert_eq!(
            (second_ran(), third_ran()),
            (1, 0),
            "the viewer a take-over replaced leaves owning nothing"
        );
        drop(replacing);
        assert_eq!(
            (second_ran(), third_ran()),
            (1, 1),
            "the run passes on when the take-over's place leaves, never to a viewer that left"
        );
        drop(third);
    }

    #[test]
    fn a_laptop_screen_change_applies_from_the_next_first_viewer() {
        let (console, config, status) = configured(LaptopScreen::Lock, false);
        let first = console.join(FIRST.to_vec());
        config.send_modify(|c| c.laptop_screen = LaptopScreen::Show);
        let later = console.join(SECOND.to_vec());
        assert!(later.lock(), "the run keeps its mode");
        assert_eq!(published(&status), FIRST);
        drop((first, later));
        assert!(!console.would_lock(), "with no run, as configured");
        assert!(!console.join(SECOND.to_vec()).lock());
        assert!(published(&status).is_empty());
    }

    #[test]
    fn a_published_layout_gives_client_monitors_with_the_first_primary() {
        use gcc::MonitorFlags;
        assert_eq!(
            client_monitors(&[(0, 0, 1280, 720, 100), (-1024, 0, 1024, 768, 150)]),
            [
                gcc::Monitor {
                    left: 0,
                    top: 0,
                    right: 1279,
                    bottom: 719,
                    flags: MonitorFlags::PRIMARY,
                },
                gcc::Monitor {
                    left: -1024,
                    top: 0,
                    right: -1,
                    bottom: 767,
                    flags: MonitorFlags::empty(),
                },
            ]
        );
    }

    #[test]
    fn a_display_control_layout_is_published_primary_first() {
        let mut dc = layout(&[(0, 0, 1920, 1080), (-1280, 0, 1280, 1024)]);
        let entries = [
            dc.monitors()[1].clone(),
            (dc.monitors()[0].clone())
                .with_device_scale_factor(DeviceScaleFactor::Scale100Percent)
                .with_desktop_scale_factor(150)
                .unwrap(),
        ];
        dc = DisplayControlMonitorLayout::new(&entries).unwrap();
        assert_eq!(
            from_display_control(&dc, 16, 125).unwrap(),
            [(0, 0, 1920, 1080, 150), (-1280, 0, 1280, 1024, 125)]
        );
    }
}
