//! Session restore. The apps open when the session ends start again at the next login or the
//! restart after a crash (`crash`), each from its desktop entry: once per window that named an
//! argument through `reprise_window_v1`, and once plainly for all those naming none. Each window
//! that comes back takes the place of one of its app's saved windows ([`Pending`]).
//!
//! The list is taken before an end asks the windows to close (`sessionend`), and a while after a
//! change while the session runs, so a crash leaves a fresh one. It lives in the state file.
//!
//! A start whose restore never finished (`session_restoring` still set) restores nothing, so an
//! app that brings Reprise down is not started into it again; a notice offers it
//! ([`offer_skipped`]). A restore waits `RESTORE_HOLD` for the app index and the state file.

use crate::compositor::State;
use crate::mapfocus::NOTE_APP_ID;
use crate::sessionsnap::{Resnap, SavedSnap};
use crate::window::WindowId;
use crate::windowrules::Remembered;
use reprisefs::apps::AppEntry;
use reprisefs::autostart::Entry;
use reprisekit::tr;
use serde::{Deserialize, Serialize};
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::TimeoutAction;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long after login a restored app's first window still goes to its old
/// desktop; a later window is taken to have been started by hand.
pub(crate) const DESKTOP_WINDOW: Duration = Duration::from_secs(120);

/// How long after a window of a restored app in a tab or snap group maps its other saved
/// windows have to come back before it is started again for them.
pub const RESTART_SETTLE: Duration = Duration::from_secs(4);

/// How long after a window takes a place by order alone a title it takes can still move it.
const GUESS_SETTLE: Duration = Duration::from_secs(10);

/// How long a restore waits for the app index's first scan: about a login's length, after which
/// the user is working and the last session's apps would start unasked.
pub const RESTORE_HOLD: Duration = Duration::from_secs(60);

/// How long after a change (`Session::owe`) the running session's list is taken again, written
/// only when it differs.
pub const SAVE_EVERY: Duration = Duration::from_secs(5);

/// How long after a new title the list is taken again when nothing else changed: a spinner or an
/// elapsed time in a title would else have the state file written every `SAVE_EVERY`.
const TITLES_EVERY: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedApp {
    /// Its windows' app_id (for X11, the class).
    pub app_id: String,
    /// The id of the desktop entry that starts it.
    pub entry: String,
    /// Its windows, in the order they came.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<SavedWindow>,
}

/// The random number a session file's [`TitleMark`]s are made with, in its `session_salt` key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct TitleSalt(u64);

/// A new random one.
impl Default for TitleSalt {
    fn default() -> Self {
        use std::hash::BuildHasher;
        TitleSalt(std::collections::hash_map::RandomState::new().hash_one(0u8))
    }
}

/// One that does not read gives a new one, which no saved mark matches.
impl From<String> for TitleSalt {
    fn from(hex: String) -> Self {
        u64::from_str_radix(&hex, 16).map_or_else(|_| TitleSalt::default(), TitleSalt)
    }
}

impl From<TitleSalt> for String {
    fn from(s: TitleSalt) -> String {
        format!("{:016x}", s.0)
    }
}

/// A window title as the session file keeps it: a salted hash, to compare with another title's,
/// as titles name private pages and documents. 0 for no title. Another Rust release may hash
/// differently: the windows of one login then go back in order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct TitleMark(u64);

impl TitleMark {
    pub fn of(title: &str, salt: TitleSalt) -> TitleMark {
        use std::hash::{Hash, Hasher};
        if title.is_empty() {
            return TitleMark::default();
        }
        let mut h = std::hash::DefaultHasher::new();
        (salt.0, title).hash(&mut h);
        TitleMark(h.finish().max(1))
    }

    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }
}

/// One that does not read counts as no title.
impl From<String> for TitleMark {
    fn from(hex: String) -> Self {
        TitleMark(u64::from_str_radix(&hex, 16).unwrap_or(0))
    }
}

impl From<TitleMark> for String {
    fn from(m: TitleMark) -> String {
        match m.is_empty() {
            true => String::new(),
            false => format!("{:016x}", m.0),
        }
    }
}

/// One window of a saved app.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedWindow {
    /// What it named through `reprise_window_v1`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reopen: Option<String>,
    /// Of its title.
    #[serde(default, skip_serializing_if = "TitleMark::is_empty")]
    pub mark: TitleMark,
    /// The virtual desktop it was on, from 0.
    #[serde(default)]
    pub desktop: usize,
    /// Its frame on the output it was on, and whether it was maximized.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<Remembered>,
    /// Its frame from before it was snapped; a tab's is that of the one that showed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Remembered>,
    #[serde(default, skip_serializing_if = "Place::is_loose")]
    pub place: Place,
    /// Its task button's rank in the row among the saved windows, from 0.
    #[serde(default)]
    pub task: usize,
    /// Its place in the stack among the saved windows, 0 the lowest. A minimized one lies under
    /// all that showed, a hidden tab where its group's shown one does.
    #[serde(default)]
    pub stack: usize,
    /// It was the active window.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub active: bool,
}

impl SavedApp {
    /// The argument of each start that brings it back: one per window naming one, even when
    /// two name the same, then none once for the windows naming none.
    pub fn starts(&self) -> Vec<Option<&str>> {
        let named = self.windows.iter().filter_map(|w| w.reopen.as_deref());
        let mut starts: Vec<Option<&str>> = named.map(Some).collect();
        if self.plain() {
            starts.push(None);
        }
        starts
    }

    /// Whether it has a window naming no argument.
    fn plain(&self) -> bool {
        self.windows.iter().any(|w| w.reopen.is_none())
    }
}

impl SavedWindow {
    fn back(&self) -> Back {
        Back { task: self.task, active: self.active }
    }
}

/// Which group a saved window was in, in the order its app's windows go back by when neither
/// argument nor title says which is which.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// Of the tab group with this index, the tab with this one.
    Tab(usize, usize),
    /// Of the snap group with this index, the zone with this one.
    Zone(usize, usize),
    #[default]
    Loose,
}

impl Place {
    fn is_loose(&self) -> bool {
        *self == Place::Loose
    }

    /// Its index or zone in its group.
    fn at(self) -> Option<usize> {
        match self {
            Place::Tab(_, at) | Place::Zone(_, at) => Some(at),
            Place::Loose => None,
        }
    }

    /// Whether both are in one group.
    fn shares(self, other: Place) -> bool {
        match (self, other) {
            (Place::Tab(g, _), Place::Tab(h, _)) | (Place::Zone(g, _), Place::Zone(h, _)) => g == h,
            _ => false,
        }
    }
}

fn excluded(exclude: &[String], app_id: &str) -> bool {
    exclude.iter().any(|g| reprisekit::glob::whole(g, app_id))
}

/// Whether a window is saved: its app has an entry the Start menu shows (`shown`), or its client
/// (cgroup text `cgroup()`) runs in a scope, an `app-*` service, `own`, or no readable unit.
fn saves(shown: bool, cgroup: impl FnOnce() -> String, own: &str) -> bool {
    fn path_of(cgroup: &str) -> Option<&str> {
        cgroup.lines().find_map(|l| l.strip_prefix("0::"))
    }
    if shown {
        return true;
    }
    let cgroup = cgroup();
    let Some(path) = path_of(&cgroup) else {
        return true;
    };
    let unit = path.rsplit('/').find(|p| p.ends_with(".service") || p.ends_with(".scope"));
    let Some(unit) = unit else {
        return true;
    };
    unit.ends_with(".scope") || unit.starts_with("app-") || path_of(own) == Some(path)
}

/// The `/proc/<pid>/cgroup` text of process `pid`, empty when it can't be read.
fn cgroup_of(pid: i32) -> String {
    #[cfg(test)]
    if let Some((_, unit)) = TEST_UNITS.iter().find(|(p, _)| *p == pid) {
        return format!("0::{TEST_APP_SLICE}/{unit}\n");
    }
    std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default()
}

#[cfg(test)]
const TEST_APP_SLICE: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice";

/// Where dbus-broker runs the keyring's prompter it activated, under the user manager's app.slice.
#[cfg(test)]
const TEST_BUS_HELPER_UNIT: &str = r"app-dbus\x2d:1.5\x2dorg.gnome.keyring.SystemPrompter.slice/dbus-:1.5-org.gnome.keyring.SystemPrompter@0.service";

/// Where dbus-broker runs an app it activated to open a file.
#[cfg(test)]
const TEST_BUS_APP_UNIT: &str =
    r"app-dbus\x2d:1.6\x2dorg.gnome.Papers.slice/dbus-:1.6-org.gnome.Papers@0.service";

#[cfg(test)]
const TEST_BUS_HELPER_PID: i32 = i32::MAX - 20;
#[cfg(test)]
const TEST_SCOPED_PID: i32 = i32::MAX - 21;
#[cfg(test)]
const TEST_BUS_APP_PID: i32 = i32::MAX - 22;
#[cfg(test)]
const TEST_FILE_MANAGER_PID: i32 = i32::MAX - 23;
#[cfg(test)]
const TEST_RESTORED_DEMO_PID: i32 = i32::MAX - 24;

/// In tests, the unit under the user manager's app.slice [`cgroup_of`] gives each test pid.
#[cfg(test)]
const TEST_UNITS: [(i32, &str); 5] = [
    (TEST_BUS_HELPER_PID, TEST_BUS_HELPER_UNIT),
    (TEST_SCOPED_PID, "app-reprise-gimp-s2x1ax2x0.scope"),
    (TEST_BUS_APP_PID, TEST_BUS_APP_UNIT),
    (TEST_FILE_MANAGER_PID, "reprise-file-manager.service"),
    (TEST_RESTORED_DEMO_PID, r"app-reprise-gtk3\x2ddemo-s2x1ax2x0.scope"),
];

/// `open` is (app_id, window), oldest first. Only an app with two or more windows keeps their
/// titles' marks, which tell them apart.
pub fn pick(
    open: &[(String, SavedWindow)],
    apps: &[AppEntry],
    exclude: &[String],
) -> Vec<SavedApp> {
    let mut saved: Vec<SavedApp> = Vec::new();
    for (app_id, w) in open {
        let i = match saved.iter().position(|s| s.app_id == *app_id) {
            Some(i) => i,
            None => {
                if excluded(exclude, app_id) {
                    continue;
                }
                let Some(e) = reprisefs::apps::entry_named(apps, app_id) else {
                    continue;
                };
                saved.push(SavedApp {
                    app_id: app_id.clone(),
                    entry: e.id.to_string(),
                    windows: Vec::new(),
                });
                saved.len() - 1
            }
        };
        let s = &mut saved[i];
        let named = s.windows.iter().filter(|k| k.reopen.is_some()).count();
        let mut w = w.clone();
        if named >= MAX_STARTS - 1 {
            w.reopen = None;
        }
        s.windows.push(w);
    }
    for s in saved.iter_mut().filter(|s| s.windows.len() == 1) {
        s.windows[0].mark = TitleMark::default();
    }
    saved
}

/// The most times restore starts one app, plain restarts included.
pub const MAX_STARTS: usize = 32;

/// The most starts one restore makes, all apps together.
pub const MAX_RESTORE_STARTS: usize = 64;

/// What restore starts of `s` with `left` starts to spare, which it lowers: its windows naming
/// an argument while it has fewer than `MAX_STARTS` starts, and those naming none when their one
/// start fits. None when no start fits.
fn capped(s: &SavedApp, left: &mut usize) -> Option<SavedApp> {
    let mut room = MAX_STARTS.min(*left).checked_sub(usize::from(s.plain()))?;
    if room == 0 && !s.plain() {
        return None;
    }
    let mut s = s.clone();
    s.windows.retain(|w| {
        let keep = w.reopen.is_none() || room > 0;
        room -= usize::from(w.reopen.is_some() && keep);
        keep
    });
    *left -= s.starts().len();
    Some(s)
}

/// What the windows of a tab group the session ended with share ([`Place::Tab`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTabs {
    /// The index of the tab that showed.
    pub shown: usize,
    /// The virtual desktop the group was on, from 0.
    pub desktop: usize,
    /// The snap group with this index, and the zone in it.
    pub zone: Option<(usize, usize)>,
    /// The group's frame, on the output it was on.
    pub frame: Option<Remembered>,
}

/// The groups of `tabs` with two or more windows in `saved` and those of `snaps` with one or a tab
/// group, which the windows' places then name.
fn pick_groups(
    saved: &mut [SavedApp],
    tabs: Vec<SavedTabs>,
    snaps: Vec<SavedSnap>,
) -> (Vec<SavedTabs>, Vec<SavedSnap>) {
    let mut windows: Vec<&mut SavedWindow> =
        saved.iter_mut().flat_map(|s| &mut s.windows).collect();
    // Where in group `g` its windows are, `least` or more of which make it group `to`.
    let mut renumber = |kind: fn(usize, usize) -> Place, g: usize, to: usize, least: usize| {
        let ours = |w: &&mut SavedWindow| w.place.shares(kind(g, 0));
        let at: Vec<usize> =
            windows.iter().filter(|w| ours(w)).filter_map(|w| w.place.at()).collect();
        for w in windows.iter_mut().filter(|w| ours(w)) {
            w.place = match w.place.at().filter(|_| at.len() >= least) {
                Some(i) => kind(to, i),
                None => Place::Loose,
            };
        }
        (at.len() >= least).then_some(at)
    };
    let (mut kept_tabs, mut kept_snaps) = (Vec::new(), Vec::new());
    for (g, mut t) in tabs.into_iter().enumerate() {
        if let Some(at) = renumber(Place::Tab, g, kept_tabs.len(), 2) {
            if !at.contains(&t.shown) {
                t.shown = at.into_iter().min().unwrap_or_default();
            }
            kept_tabs.push(t);
        }
    }
    for (g, s) in snaps.into_iter().enumerate() {
        let to = kept_snaps.len();
        let tabbed = (kept_tabs.iter_mut().filter_map(|t| t.zone.as_mut()))
            .filter(|z| z.0 == g)
            .map(|z| z.0 = to)
            .count();
        if renumber(Place::Zone, g, to, usize::from(tabbed == 0)).is_some() {
            kept_snaps.push(s);
        }
    }
    (kept_tabs, kept_snaps)
}

/// The program an `Exec` line runs, without its directory; None for one of
/// [`reprisefs::apps::LAUNCHERS`] and for a variable, whose value may be a password with a slash.
pub(crate) fn program(exec: &str) -> Option<String> {
    let argv = reprisefs::apps::exec_argv(exec);
    let first = argv.first()?;
    if first.split('/').next()?.contains('=') {
        return None;
    }
    let name = first.rsplit('/').next().unwrap_or(first);
    (!reprisefs::apps::LAUNCHERS.contains(&name)).then(|| name.to_string())
}

/// The saved apps to start, each with its entry: those still installed and not excluded now. An app
/// autostart has just started, by the same entry or program, is not started twice.
pub fn to_start<'a>(
    saved: &'a [SavedApp],
    apps: &'a [AppEntry],
    exclude: &[String],
    autostarted: &[Entry],
) -> Vec<(&'a SavedApp, &'a AppEntry)> {
    installed(saved, apps, exclude).filter(|(_, e)| !autostarted_by(e, autostarted)).collect()
}

/// The saved apps still installed and not excluded, each with its entry.
fn installed<'a, 'b>(
    saved: &'a [SavedApp],
    apps: &'a [AppEntry],
    exclude: &'b [String],
) -> impl Iterator<Item = (&'a SavedApp, &'a AppEntry)> + use<'a, 'b> {
    (saved.iter())
        .filter(|s| !excluded(exclude, &s.app_id))
        .filter_map(|s| Some((s, apps.iter().find(|e| e.id == s.entry)?)))
}

/// Whether autostart, which started `autostarted`, started entry `e`, by the same entry or program.
fn autostarted_by(e: &AppEntry, autostarted: &[Entry]) -> bool {
    let prog = program(&e.exec_line);
    let app = e.id.app_id();
    (autostarted.iter())
        .any(|a| app == a.id.as_str() || (prog.is_some() && program(&a.exec) == prog))
}

/// The saved windows the apps' windows go back to while the login is recent.
#[derive(Debug, Default)]
pub struct Pending {
    windows: Vec<Awaited>,
    tabs: Vec<SavedTabs>,
    snaps: Vec<SavedSnap>,
    /// Of each app the restore started.
    starts: Vec<Starts>,
    /// Restarts left within `MAX_RESTORE_STARTS`, all apps together.
    budget: usize,
    /// The windows that changed places since [`Pending::moved`], with the place each left.
    moved: Vec<(WindowId, Place)>,
    until: Option<Instant>,
}

#[derive(Debug)]
struct Awaited {
    app: String,
    saved: SavedWindow,
    /// Its app's own autostart brings it back.
    own: bool,
    holder: Option<Holder>,
    /// Its holder closed: it waits for no other.
    gone: bool,
}

/// The window back as a saved one.
#[derive(Debug)]
struct Holder {
    id: WindowId,
    /// When it took its place by order alone, while its title may still move it.
    guessed: Option<Instant>,
    /// Where it stood once it mapped or a title moved it: elsewhere, the user moved it.
    put: Option<Standing>,
    /// The user used it since: it no longer lies where the restore put it.
    used: bool,
}

impl Awaited {
    fn free(&self) -> bool {
        self.holder.is_none() && !self.gone
    }

    fn settling(&self, now: Instant) -> bool {
        (self.holder.as_ref().and_then(|h| h.guessed)).is_some_and(|t| now <= t + GUESS_SETTLE)
    }

    /// Whether a window may take it without naming its argument: one that named an argument has a
    /// start of its own, which brings a window naming it.
    fn plain(&self) -> bool {
        self.own || self.saved.reopen.is_none()
    }

    fn titled(&self, mark: TitleMark) -> bool {
        self.plain() && !mark.is_empty() && self.saved.mark == mark
    }
}

/// The starts of one restored app.
#[derive(Debug)]
struct Starts {
    app: String,
    /// The app id of its entry, which names the app scopes its starts run in.
    entry: Option<reprisefs::apps::AppId>,
    /// Those naming no argument whose window has not mapped, restarts included.
    plain: usize,
    /// Those that brought back no window of their own.
    strays: usize,
    /// When its last restored window mapped.
    last_map: Option<Instant>,
    /// Restarts left within one start per saved window and `MAX_STARTS`; none for an app in no
    /// tab or snap group.
    left: usize,
    /// The `RESTART_SETTLE` timer runs.
    armed: bool,
}

/// Where a window stands, as far as the user changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    pub desktop: Option<usize>,
    pub at: (i32, i32),
    pub maximized: bool,
    pub fullscreen: bool,
    pub minimized: bool,
    pub snapped: bool,
}

/// What a window coming back shows of itself, to match it to one of its app's saved windows.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shown<'a> {
    pub reopen: Option<&'a str>,
    /// Of its title.
    pub mark: TitleMark,
    /// Its client asked to open maximized.
    pub maximized: bool,
}

/// What a window back from the last session takes back besides its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Back {
    /// [`SavedWindow::task`].
    pub task: usize,
    /// [`SavedWindow::active`].
    pub active: bool,
}

/// Where a restored window opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed<'a> {
    pub desktop: usize,
    pub frame: Option<&'a Remembered>,
    /// The one its snap group was on.
    pub monitor: Option<&'a crate::outputset::MonitorId>,
    /// `frame` is its tab group's.
    pub tabbed: bool,
    /// Matched by argument or title, so its saved state holds over its client's ask.
    pub sure: bool,
}

/// What a window back in a tab group does about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Claim {
    /// It is in no saved tab group.
    None,
    /// It is the first of its group back: it stands alone for now.
    First,
    /// It joins `target`'s group in front of `before` (at the end when
    /// None); `show` is the tab to show then, when it is back.
    Join { target: WindowId, before: Option<WindowId>, show: Option<WindowId> },
}

impl Pending {
    /// `apps` are those the restore started, `own` those autostart brought back, `tabs` and
    /// `snaps` the groups their windows' places name.
    pub fn new(
        apps: &[SavedApp],
        own: &[SavedApp],
        tabs: &[SavedTabs],
        snaps: &[SavedSnap],
        now: Instant,
    ) -> Pending {
        let awaited = |a: &SavedApp, own: bool| -> Vec<Awaited> {
            let windows = a.windows.iter().cloned().map(|mut saved| {
                let known = match saved.place {
                    Place::Tab(g, _) => g < tabs.len(),
                    Place::Zone(g, _) => g < snaps.len(),
                    Place::Loose => true,
                };
                if !known {
                    saved.place = Place::Loose;
                }
                Awaited { app: a.app_id.clone(), saved, own, holder: None, gone: false }
            });
            windows.collect()
        };
        let starts = |a: &SavedApp| {
            let grouped = a.windows.iter().any(|w| w.place != Place::Loose);
            let most = if grouped { a.windows.len().min(MAX_STARTS) } else { 0 };
            Starts {
                app: a.app_id.clone(),
                entry: (a.entry.parse::<reprisefs::apps::DesktopId>().ok()).map(|e| e.app_id()),
                plain: usize::from(a.plain()),
                strays: 0,
                last_map: None,
                left: most.saturating_sub(a.starts().len()),
                armed: false,
            }
        };
        let spent: usize = apps.iter().map(|a| a.starts().len()).sum();
        Pending {
            windows: (apps.iter().flat_map(|a| awaited(a, false)))
                .chain(own.iter().flat_map(|a| awaited(a, true)))
                .collect(),
            tabs: tabs.to_vec(),
            snaps: snaps.to_vec(),
            starts: apps.iter().map(starts).collect(),
            budget: MAX_RESTORE_STARTS.saturating_sub(spent),
            moved: Vec::new(),
            until: Some(now + DESKTOP_WINDOW),
        }
    }

    fn open(&self, now: Instant) -> bool {
        self.until.is_some_and(|u| now <= u)
    }

    /// The app id a window of `app_id` comes back as at `now`: `app_id` while one of its saved
    /// windows is still out, else that of a restored app with one still out in an app scope of
    /// whose entry its client runs (`cgroup()`, its `/proc/<pid>/cgroup` text) and which its own
    /// app id may name (`names(entry)`: it names that entry or none). A program started from a
    /// restored terminal, with an entry of its own, keeps its own.
    pub fn app_of<'a>(
        &'a self,
        app_id: &'a str,
        names: impl Fn(&reprisefs::apps::AppId) -> bool,
        cgroup: impl FnOnce() -> String,
        now: Instant,
    ) -> &'a str {
        if !self.open(now) || self.starts.is_empty() || self.free(app_id).next().is_some() {
            return app_id;
        }
        let cgroup = cgroup();
        let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"));
        let unit = path.and_then(|p| p.rsplit('/').find(|u| u.ends_with(".scope")));
        let Some(unit) = unit else {
            return app_id;
        };
        let ours = |s: &&Starts| {
            (s.entry.as_ref()).is_some_and(|e| reprisefs::scope::is_app_scope(unit, e) && names(e))
        };
        (self.starts.iter().filter(ours))
            .find(|s| self.free(&s.app).next().is_some())
            .map_or(app_id, |s| s.app.as_str())
    }

    fn free(&self, app_id: &str) -> impl Iterator<Item = &Awaited> {
        self.windows.iter().filter(move |a| a.free() && a.app == app_id)
    }

    /// How many starts of `s` have brought back no window yet.
    fn starts_out(&self, s: &Starts) -> usize {
        let named = self.free(&s.app).filter(|a| a.saved.reopen.is_some()).count();
        (named + s.plain).saturating_sub(s.strays)
    }

    fn landed(&self, app_id: &str) -> bool {
        self.starts.iter().all(|s| s.app != app_id || self.starts_out(s) == 0)
    }

    /// The saved window a window of `app_id` showing `w` takes at `now`, and whether by its
    /// argument or title.
    fn taken(&self, app_id: &str, w: &Shown, now: Instant) -> Option<(usize, bool)> {
        if !self.open(now) {
            return None;
        }
        let settled = |s: &Starts| {
            let recent = s.last_map.is_some_and(|t| now <= t + RESTART_SETTLE);
            s.app == app_id && !recent && self.starts_out(s) == 0
        };
        let settled = self.starts.iter().any(settled);
        // Once every start is back, one opened by hand is new, but for a group still short.
        let waits = |a: &Awaited| !settled || a.saved.place != Place::Loose;
        let mine = || (self.windows.iter().enumerate()).filter(|(_, a)| a.app == app_id);
        let names = |a: &Awaited| w.reopen.is_some() && a.saved.reopen.as_deref() == w.reopen;
        if let Some((i, _)) = mine().find(|(_, a)| a.free() && names(a) && waits(a)) {
            return Some((i, true));
        }
        if let Some(i) = self.titled(app_id, w.mark, now) {
            return waits(&self.windows[i]).then_some((i, true));
        }
        let maximized = |a: &Awaited| a.saved.frame.as_ref().is_some_and(|f| f.maximized);
        // Saved without a title first, so a titled one stays for its window.
        (mine().filter(|(_, a)| a.free() && a.plain() && waits(a)))
            .min_by_key(|(i, a)| {
                (a.saved.place, maximized(a) != w.maximized, !a.saved.mark.is_empty(), *i)
            })
            .map(|(i, _)| (i, false))
    }

    /// The saved window of `app_id` with title mark `mark`: a free one, else one held by a guess.
    fn titled(&self, app_id: &str, mark: TitleMark, now: Instant) -> Option<usize> {
        (self.windows.iter().enumerate())
            .filter(|(_, a)| a.app == app_id && a.titled(mark) && (a.free() || a.settling(now)))
            .min_by_key(|(i, a)| (!a.free(), a.saved.place, *i))
            .map(|(i, _)| i)
    }

    /// None for a loose window, not a sticky note, of an app its own autostart brings back.
    fn placed_as<'a>(&'a self, a: &'a Awaited, sure: bool) -> Option<Placed<'a>> {
        let s = &a.saved;
        let own = Placed {
            desktop: s.desktop,
            frame: s.frame.as_ref(),
            monitor: None,
            tabbed: false,
            sure,
        };
        match s.place {
            Place::Tab(g, _) => {
                let t = &self.tabs[g];
                Some(Placed { desktop: t.desktop, frame: t.frame.as_ref(), tabbed: true, ..own })
            }
            Place::Zone(g, _) => {
                let z = &self.snaps[g];
                Some(Placed { desktop: z.desktop, monitor: Some(&z.monitor), ..own })
            }
            // Its frame is remembered under its own tag, one for each set of screens.
            Place::Loose if a.app == NOTE_APP_ID => Some(Placed { frame: None, ..own }),
            Place::Loose => (!a.own).then_some(own),
        }
    }

    /// Where the next window of `app_id` goes at `now`. The app's `first` one, when it takes no
    /// saved window, goes to the desktop of the first not yet back.
    pub fn place(&self, app_id: &str, w: &Shown, first: bool, now: Instant) -> Option<Placed<'_>> {
        if let Some((i, sure)) = self.taken(app_id, w, now) {
            return self.placed_as(&self.windows[i], sure);
        }
        if !first || !self.open(now) || self.landed(app_id) {
            return None;
        }
        (self.free(app_id).next()).map(|a| Placed {
            desktop: a.saved.desktop,
            frame: None,
            monitor: None,
            tabbed: false,
            sure: false,
        })
    }

    /// Window `id` of `app_id` showing `w` has mapped at `now`: it takes its saved window, or it is
    /// a stray. Returns what the saved window it took had besides its place.
    pub fn took(&mut self, id: WindowId, app_id: &str, w: &Shown, now: Instant) -> Option<Back> {
        if self.held(id).is_some() {
            return None;
        }
        let taken = self.taken(app_id, w, now);
        let landed = self.landed(app_id);
        if taken.is_none() && landed {
            return None;
        }
        let named = taken.is_some_and(|(i, _)| self.windows[i].saved.reopen.is_some());
        if let Some(s) = self.starts.iter_mut().find(|s| s.app == app_id) {
            s.last_map = Some(now);
            match taken {
                Some(_) if named => {}
                Some(_) => s.plain = s.plain.saturating_sub(1),
                None => s.strays += 1,
            }
        }
        let (i, sure) = taken?;
        let holder = Holder { id, guessed: (!sure).then_some(now), put: None, used: false };
        if let Some(out) = self.windows[i].holder.replace(holder) {
            self.moved.push((out.id, self.windows[i].saved.place));
            if let Some((j, _)) = self.taken(app_id, &Shown::default(), now) {
                self.windows[j].holder = Some(out);
            }
        }
        Some(self.windows[i].saved.back())
    }

    pub fn place_of(&self, w: WindowId) -> Option<Place> {
        self.held(w).map(|i| self.windows[i].saved.place)
    }

    fn held(&self, w: WindowId) -> Option<usize> {
        self.windows.iter().position(|a| a.holder.as_ref().is_some_and(|h| h.id == w))
    }

    fn holders(&mut self) -> impl Iterator<Item = (Place, &mut Holder)> {
        self.windows.iter_mut().filter_map(|a| Some((a.saved.place, a.holder.as_mut()?)))
    }

    /// The windows outside the tab groups back by a guess a title may still move, and where each
    /// was put.
    pub fn guessed(&self) -> Vec<(WindowId, Option<Standing>)> {
        (self.windows.iter())
            .filter(|a| !matches!(a.saved.place, Place::Tab(..)))
            .filter_map(|a| a.holder.as_ref().filter(|h| h.guessed.is_some()))
            .map(|h| (h.id, h.put))
            .collect()
    }

    /// `w` stands at `at`, where the restore put it.
    pub fn put(&mut self, w: WindowId, at: Standing) {
        for (_, h) in self.holders().filter(|(_, h)| h.id == w) {
            h.put = Some(at);
        }
    }

    /// The user uses `w`.
    pub fn used(&mut self, w: WindowId) {
        for (_, h) in self.holders().filter(|(_, h)| h.id == w) {
            h.used = true;
        }
    }

    /// [`SavedWindow::stack`] of `w` until the user uses it.
    pub fn stack_of(&self, w: WindowId) -> Option<usize> {
        let a = &self.windows[self.held(w)?];
        a.holder.as_ref().is_some_and(|h| !h.used).then_some(a.saved.stack)
    }

    /// `w` stays with the saved window it took, but for a tab, whose group the user moves.
    pub fn stays(&mut self, w: WindowId) {
        for (place, h) in self.holders().filter(|(_, h)| h.id == w) {
            if !matches!(place, Place::Tab(..)) {
                h.guessed = None;
            }
        }
    }

    /// Window `w` of `app_id`, back by a guess, has title mark `mark` now: it trades places with
    /// the saved window of that title, when that one is still out or a guess too.
    pub fn retitle(&mut self, app_id: &str, mark: TitleMark, w: WindowId, now: Instant) {
        let Some(i) = self.held(w).filter(|&i| self.windows[i].settling(now)) else {
            return;
        };
        let named =
            if self.windows[i].titled(mark) { Some(i) } else { self.titled(app_id, mark, now) };
        let Some(j) = named else {
            return;
        };
        if let Some(h) = &mut self.windows[i].holder {
            h.guessed = None;
        }
        if i == j {
            return;
        }
        let mine = self.windows[i].holder.take();
        let theirs = std::mem::replace(&mut self.windows[j].holder, mine);
        self.moved.push((w, self.windows[i].saved.place));
        self.moved.extend(theirs.as_ref().map(|h| (h.id, self.windows[j].saved.place)));
        self.windows[i].holder = theirs;
    }

    /// The windows that lost or changed their places, with the place each left.
    pub fn moved(&mut self) -> Vec<(WindowId, Place)> {
        std::mem::take(&mut self.moved)
    }

    /// Where `w` belongs, when it is back as a saved window.
    pub fn placed(&self, w: WindowId) -> Option<Placed<'_>> {
        self.placed_as(&self.windows[self.held(w)?], true)
    }

    pub fn back(&self, w: WindowId) -> Option<Back> {
        Some(self.windows[self.held(w)?].saved.back())
    }

    /// The members of `w`'s group back, `w` included, each with its index or zone there.
    fn group_back(&self, w: WindowId) -> Vec<(usize, WindowId)> {
        let Some(place) = self.place_of(w) else {
            return Vec::new();
        };
        let mut back: Vec<(usize, WindowId)> = (self.windows.iter())
            .filter(|a| a.saved.place.shares(place))
            .filter_map(|a| Some((a.saved.place.at()?, a.holder.as_ref()?.id)))
            .collect();
        back.sort_by_key(|&(at, _)| at);
        back
    }

    /// What `w` does about its tab group, of which the others may be back.
    pub fn joining(&self, w: WindowId) -> Claim {
        let Some(Place::Tab(g, at)) = self.place_of(w) else {
            return Claim::None;
        };
        let back = self.group_back(w);
        let before = back.iter().find(|(i, _)| *i > at).map(|(_, m)| *m);
        match back.iter().find(|(_, m)| *m != w) {
            None => Claim::First,
            Some(&(_, target)) => Claim::Join {
                target,
                before,
                show: back.iter().find(|(i, _)| *i == self.tabs[g].shown).map(|(_, m)| *m),
            },
        }
    }

    /// The snap group and zone of `place`, its own or its tab group's.
    fn zone_of(&self, place: Place) -> Option<(usize, usize)> {
        match place {
            Place::Zone(g, zone) => Some((g, zone)),
            Place::Tab(g, _) => self.tabs[g].zone,
            Place::Loose => None,
        }
    }

    /// The zone `w` goes back into, when it was in a snap group, alone or with its tab group.
    pub fn resnap(&self, w: WindowId) -> Option<Resnap> {
        let a = &self.windows[self.held(w)?];
        let (g, zone) = self.zone_of(a.saved.place)?;
        let snap = self.snaps.get(g)?;
        let with = (self.windows.iter())
            .filter(|b| self.zone_of(b.saved.place).is_some_and(|z| z.0 == g))
            .filter_map(|b| b.holder.as_ref().map(|h| h.id))
            .filter(|&m| m != w)
            .collect();
        Some(Resnap {
            monitor: snap.monitor.clone(),
            desktop: snap.desktop,
            layout: snap.layout(),
            splits: snap.splits.clone(),
            zone,
            before: a.saved.before.clone(),
            with,
            guessed: a.holder.as_ref().is_some_and(|h| h.guessed.is_some()),
        })
    }

    /// Whether a start of a restored app is still awaited at `now`.
    pub fn waiting(&self, now: Instant) -> bool {
        self.open(now) && self.starts.iter().any(|s| self.starts_out(s) > 0)
    }

    /// The saved windows not back yet of the apps with a start still awaited at `now`, with their
    /// app ids.
    pub fn out(&self, now: Instant) -> impl Iterator<Item = (&str, &SavedWindow)> {
        (self.windows.iter())
            .filter(move |a| self.open(now) && a.free() && !a.own && !self.landed(&a.app))
            .map(|a| (a.app.as_str(), &a.saved))
    }

    /// How many windows of `app_id` no start has accounted for.
    fn missing(&self, s: &Starts) -> usize {
        self.free(&s.app).count().saturating_sub(s.strays)
    }

    /// A window of `app_id` has mapped: whether to arm the `RESTART_SETTLE` timer that ends in
    /// `restart`.
    pub fn settle(&mut self, app_id: &str, now: Instant) -> bool {
        let Some(i) = self.starts.iter().position(|s| s.app == app_id && s.left > 0) else {
            return false;
        };
        let short = self.open(now) && self.missing(&self.starts[i]) > 0;
        let s = &mut self.starts[i];
        if !short {
            (s.left, s.armed) = (0, false);
            return false;
        }
        !std::mem::replace(&mut s.armed, true)
    }

    /// How many more times to start `app_id` plainly once its settle has ended: one per missing
    /// window no start in flight will fill, within its cap.
    pub fn restart(&mut self, app_id: &str, now: Instant) -> usize {
        let Some(i) = self.starts.iter().position(|s| s.armed && s.app == app_id) else {
            return 0;
        };
        let s = &self.starts[i];
        let short = self.missing(s).saturating_sub(self.starts_out(s));
        let n = if self.open(now) { short.min(s.left).min(self.budget) } else { 0 };
        let s = &mut self.starts[i];
        s.armed = false;
        s.left -= n;
        s.plain += n;
        self.budget -= n;
        n
    }

    /// `w` is gone: its saved window waits for no other, and a window that joins later takes
    /// another member as its target.
    pub fn forget(&mut self, w: WindowId) {
        if let Some(i) = self.held(w) {
            self.windows[i].holder = None;
            self.windows[i].gone = true;
        }
        self.moved.retain(|&(m, _)| m != w);
    }
}

/// A window that an end which did not happen asked to close: gone by the time [`bring_back`]
/// looks, its app starts again.
#[derive(Clone, Debug)]
pub struct Returning {
    pub window: crate::window::WindowId,
    pub app_id: String,
    pub pid: Option<i32>,
    /// What it named to reopen; with nothing, a start opens whatever its program opens by
    /// itself, over what that still has open.
    pub reopen: Option<String>,
    /// The user decides how its program goes on, so it does not come back.
    pub theirs: bool,
}

impl Returning {
    pub fn of(state: &State, w: crate::window::WindowId) -> Returning {
        let win = state.win(w);
        Returning {
            window: w,
            app_id: win.map(|x| x.app()).unwrap_or_default(),
            pid: state.client_pid(w),
            reopen: win.and_then(|x| x.reopen.clone()),
            theirs: false,
        }
    }

    /// Leaves it to the user, but for a window already gone whose start names what it showed.
    pub fn take_over(&mut self, state: &State) {
        self.theirs |= self.reopen.is_none() || !closed(state, self.window);
    }

    /// Whether its program still has a window open.
    fn running(&self, state: &State) -> bool {
        (state.windows.iter()).any(|w| {
            w.mapped
                && !w.override_redirect
                && match self.pid {
                    Some(_) => state.client_pid(w.id) == self.pid,
                    None => state.client_pid(w.id).is_none() && w.app() == self.app_id,
                }
        })
    }
}

/// `State::session`: the last session's apps and tab groups (kept in the
/// state file) and the desktops and groups restored windows go back to.
#[derive(Debug, Default)]
pub struct Session {
    pub lists: Lists,
    /// The state file's `session_salt`, or a new one for the first save.
    pub salt: TitleSalt,
    pub restoring: Pending,
    /// `end` already kept this session, so the loop's own `end` at shutdown
    /// must not take the emptied screen over it.
    pub kept: bool,
    /// The windows an end asked to close, until it looks which are gone once cancelled or refused.
    pub returning: Vec<Returning>,
    /// The state file's `screen_locked` at start.
    pub was_locked: bool,
    /// The state file's `session_restoring`: the restore that `lists` is from never finished.
    pub restore_unfinished: bool,
    /// This session set `session_restoring` and has not cleared it.
    pub restore_marked: bool,
    /// `restore` ran, so the save timer may take the list.
    pub started: bool,
    /// What autostart started, while `restore` waits for the app index's first scan.
    pub held: Option<Vec<Entry>>,
    /// The restore started nothing ([`offer_skipped`]): until a list holding windows is saved, an
    /// empty one keeps the last session's.
    pub gave_up: bool,
    /// The last session's lists once this one's took their place, for [`open_skipped`].
    skipped: Option<Lists>,
    /// The window back from the last session that was active at its end.
    pub active: Option<crate::window::WindowId>,
    /// The user's turn count as the restore began: until it moves, the restored window that lay
    /// over the others takes the keyboard as it maps.
    pub restore_turns: u64,
    /// The save `settle` armed.
    pub save_timer: Option<RegistrationToken>,
    /// Whether `save_timer` runs for `owed`, not for `titles_owed` alone.
    save_soon: bool,
    /// Something the list is taken from changed since the last save.
    pub owed: bool,
    /// A window's title changed since the last save.
    titles_owed: bool,
    #[cfg(test)]
    pub passes: usize,
}

/// What a session comes back from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lists {
    pub apps: Vec<SavedApp>,
    pub tabs: Vec<SavedTabs>,
    pub snaps: Vec<SavedSnap>,
}

impl Session {
    /// A window mapped, unmapped, moved, resized or changed app id, desktop, owner, tab group or
    /// snap group, or the outputs or the app index changed: `settle` arms a save.
    pub fn owe(&mut self) {
        self.owed = true;
    }

    /// A window has another title: `settle` arms a save `TITLES_EVERY` away.
    pub fn owe_titles(&mut self) {
        self.titles_owed = true;
    }

    /// `title`'s mark in this session's file.
    pub fn mark(&self, title: &str) -> TitleMark {
        TitleMark::of(title, self.salt)
    }

    pub fn from_persisted(p: &crate::state::Persisted) -> Session {
        Session {
            lists: p.session_lists(),
            salt: p.session_salt.unwrap_or_default(),
            was_locked: p.screen_locked,
            restore_unfinished: p.session_restoring,
            ..Session::default()
        }
    }

    /// The last session's lists from a state file read after the start. Once the restore's hold
    /// ran out, this session restored nothing, so a mark the file holds is cleared.
    pub fn take_saved(&mut self, p: &crate::state::Persisted) {
        self.lists = p.session_lists();
        self.salt = p.session_salt.unwrap_or(self.salt);
        if !self.started {
            self.restore_unfinished = p.session_restoring;
        } else if p.session_restoring {
            crate::state::save_session_restoring(false);
        }
    }
}

/// Leaves the last list where this desktop cannot say what was open: lock mode, no app index or
/// state file yet, or a restore that gave up while no window is saved.
pub fn save(state: &mut State) {
    state.session.owed = false;
    state.session.titles_owed = false;
    #[cfg(test)]
    {
        state.session.passes += 1;
    }
    if crate::console::remote_side(state) {
        return;
    }
    // Without the state file a held restore's list would be written over.
    let Some(read) = state.state_read() else {
        return;
    };
    // Without a scan no window finds its entry, and the list would come out empty.
    if state.config.session.restore && !state.apps_watch.indexed() {
        return;
    }
    let lists = if state.config.session.restore {
        let own = reprisebus::logind::own_cgroup();
        let shown = |app: &str| {
            reprisefs::apps::AppId::new(app)
                .and_then(|a| reprisefs::apps::entry_for_app_id(&state.app_index, &a, |e| e.shown))
                .is_some()
        };
        let claims = |w: &crate::window::Window| {
            reprisefs::apps::entry_named(&state.app_index, &w.app())
                .is_none_or(|e| crate::sandbox::may_claim(w, &e.id))
        };
        let kept: std::collections::HashSet<crate::window::WindowId> = (state.windows.iter())
            .filter(|w| w.mapped && w.placeable() && claims(w))
            .filter(|w| match state.client_pid(w.id) {
                Some(pid) => saves(shown(&w.app()), || cgroup_of(pid), &own),
                None => true,
            })
            .map(|w| w.id)
            .collect();
        let saving = |w: &crate::window::Window| kept.contains(&w.id);
        let mut row: Vec<&crate::window::Window> =
            state.windows.iter().filter(|w| saving(w)).collect();
        row.sort_by_key(|w| row_key(state, w));
        let mut pile: Vec<&crate::window::Window> =
            crate::window::stacked(&state.scene, &state.windows).filter(|w| saving(w)).collect();
        pile.sort_by_key(|w| !w.minimized);
        let rank = |all: &[&crate::window::Window], w: WindowId| {
            all.iter().position(|x| x.id == w).unwrap_or(0)
        };
        let active = state.focused.map(|f| state.home(f));
        let restoring = &state.session.restoring;
        let out: Vec<(String, SavedWindow)> = (restoring.out(Instant::now()))
            .map(|(app, w)| {
                let active = w.active && active.is_none();
                (app.to_string(), SavedWindow { active, ..w.clone() })
            })
            .collect();
        // A group with a window still out stays as the last session left it.
        let held = |w: WindowId| {
            let place = restoring.place_of(w)?;
            out.iter().any(|(_, o)| o.place.shares(place)).then_some(place)
        };
        let zone_held = |w: WindowId| {
            let zone = restoring.zone_of(restoring.place_of(w)?)?;
            let shares =
                |o: &SavedWindow| restoring.zone_of(o.place).is_some_and(|z| z.0 == zone.0);
            out.iter().any(|(_, o)| shares(o)).then_some(zone)
        };
        let (mut tabs, mut snaps) = (restoring.tabs.clone(), restoring.snaps.clone());
        let mut places: HashMap<WindowId, Place> = HashMap::new();
        for g in state.tabs.groups.iter() {
            let short = g.members.iter().any(|&m| matches!(held(m), Some(Place::Tab(..))));
            let Some(shown) = state.win(g.shown()).filter(|_| !short) else {
                continue;
            };
            let tab = |(i, &m): (usize, &WindowId)| (m, Place::Tab(tabs.len(), i));
            places.extend(g.members.iter().enumerate().map(tab));
            let frame = state.frame_of(g.shown());
            tabs.push(SavedTabs { shown: g.shown, desktop: shown.desktop, zone: None, frame });
        }
        for (snap, members) in state.snap_arrangements() {
            for (zone, m) in members {
                // One back that the user unsnapped since stays out.
                let (g, zone) = zone_held(m).unwrap_or((snaps.len(), zone));
                match places.get(&m) {
                    Some(&Place::Tab(t, _)) => tabs[t].zone = Some((g, zone)),
                    _ => {
                        places.insert(m, Place::Zone(g, zone));
                    }
                }
            }
            snaps.push(snap);
        }
        let place = |w: WindowId| match held(w) {
            Some(tab @ Place::Tab(..)) => tab,
            _ => places.get(&w).copied().unwrap_or_default(),
        };
        let open = (state.windows.iter()).filter(|w| saving(w)).map(|w| {
            let saved = SavedWindow {
                reopen: w.reopen.clone(),
                mark: state.session.mark(&w.title()),
                desktop: w.desktop,
                frame: state.frame_of(w.id),
                before: state.frame_before_snap(state.tabs.groups.shown_of(w.id)),
                place: place(w.id),
                task: rank(&row, w.id),
                stack: rank(&pile, state.tabs.groups.shown_of(w.id)),
                active: active == Some(w.id),
            };
            (w.app(), saved)
        });
        let mut saved = pick(
            &open.chain(out.iter().cloned()).collect::<Vec<_>>(),
            &state.app_index,
            &state.config.session.exclude,
        );
        // The last session's apps never started: an empty list would drop them at the next login.
        if state.session.gave_up && saved.is_empty() {
            return;
        }
        let (tabs, snaps) = pick_groups(&mut saved, tabs, snaps);
        if std::mem::take(&mut state.session.gave_up) {
            state.session.skipped = Some(state.session.lists.clone());
        }
        Lists { apps: saved, tabs, snaps }
    } else {
        Lists::default()
    };
    restore_finished(state);
    if state.session.lists != lists {
        crate::state::save_session(read, state.session.salt, &lists);
        state.session.lists = lists;
    }
}

/// The list that the last start's unfinished restore left is replaced or off.
fn restore_finished(state: &mut State) {
    if std::mem::take(&mut state.session.restore_unfinished) {
        crate::state::save_session_restoring(false);
    }
}

/// Keep the session for the next login: the open windows' places and apps, on disk before anything
/// can stop the compositor. Once kept, the loop's stop keeps nothing more.
pub fn end(state: &mut State) {
    if state.session.kept {
        return;
    }
    // A clean end inside the restore wait shows the restored apps did not stop the compositor.
    if std::mem::take(&mut state.session.restore_marked) {
        crate::state::save_session_restoring(false);
    }
    state.remember_open_windows();
    save(state);
    crate::state::flush();
}

/// A turn's end: arm one save `SAVE_EVERY` after a change, `TITLES_EVERY` after one of titles
/// alone, while the session runs and `[session] restore` is on. Its tick passes while restored apps' first windows are still
/// awaited, which would drop them; the first tick past the wait clears `session_restoring`.
pub fn settle(state: &mut State) {
    let s = &mut state.session;
    let armed = s.save_timer.is_some() && (s.save_soon || !s.owed);
    if !(s.owed || s.titles_owed) || armed || !s.started || s.kept || !state.config.session.restore
    {
        return;
    }
    if let Some(token) = s.save_timer.take() {
        state.handle.remove(token);
    }
    s.save_soon = s.owed;
    let wait = if s.owed { SAVE_EVERY } else { TITLES_EVERY };
    state.session.save_timer = Some(crate::timers::every(&state.handle, wait, |state| {
        if state.session.restoring.waiting(Instant::now()) {
            return TimeoutAction::ToDuration(SAVE_EVERY);
        }
        state.session.save_timer = None;
        if std::mem::take(&mut state.session.restore_marked) {
            crate::state::save_session_restoring(false);
        }
        if !state.session.kept {
            save(state);
        }
        TimeoutAction::Drop
    }));
}

/// `[session] restore` turned on or off by a reload: take the list soon, or stop the armed save
/// and empty the saved list.
pub fn restore_changed(state: &mut State) {
    if !state.session.started {
        return;
    }
    if state.config.session.restore {
        state.session.owe();
        return;
    }
    if let Some(token) = state.session.save_timer.take() {
        state.handle.remove(token);
    }
    if std::mem::take(&mut state.session.restore_marked) {
        crate::state::save_session_restoring(false);
    }
    save(state);
}

/// Start the apps the last session ended with, after autostart (which started `autostarted`),
/// then keep the list fresh (`settle`). While the app index's first scan or the state file is
/// owed, the restore waits for them ([`wait_ended`]) up to `RESTORE_HOLD` ([`hold_ran_out`]) and
/// the saved list stays as it is.
pub fn restore(state: &mut State, autostarted: &[Entry]) {
    if !ready(state) {
        log::info!("session: the restore waits for the app index and the state file");
        state.session.held = Some(autostarted.to_vec());
        crate::timers::once(&state.handle, RESTORE_HOLD, hold_ran_out);
        return;
    }
    restore_now(state, autostarted);
    state.session.started = true;
    state.session.owe();
}

/// Whether the restore has what it reads: the app index's first scan and the state file.
fn ready(state: &State) -> bool {
    state.apps_watch.indexed() && state.persisted.is_some()
}

/// The app index's first scan or the state file landed: run a restore that waited for both.
pub fn wait_ended(state: &mut State) {
    if ready(state)
        && let Some(autostarted) = state.session.held.take()
    {
        restore(state, &autostarted);
    }
}

/// `RESTORE_HOLD` passed: a restore still waiting for the app index or the state file starts
/// nothing, and the running session's list is taken from now on.
pub(crate) fn hold_ran_out(state: &mut State) {
    if state.session.held.take().is_none() {
        return;
    }
    log::warn!(
        "session: the app index or the state file did not land within {RESTORE_HOLD:?}; starting none of the last session's apps"
    );
    offer_skipped(state, &tr!("pow-not-opened-late"));
    state.session.started = true;
    state.session.owe();
}

/// The restore starts nothing: the saved list outlives an empty one, and a notice says `why` and
/// offers to open the programs.
fn offer_skipped(state: &mut State, why: &str) {
    state.session.gave_up = true;
    // An unread state file may hold some.
    let none = state.persisted.is_some() && state.session.lists.apps.is_empty();
    if none || !state.config.session.restore {
        return;
    }
    use crate::notifyview::{Own, OwnAction, notice_with_actions};
    let open = ("open".to_string(), tr!("pow-open-them"), OwnAction::LastSession);
    let title = tr!("pow-not-opened");
    notice_with_actions(state, Own::Restore, &title, why, vec![open]);
}

/// Open the last session's programs the restore left out, less what is open.
pub(crate) fn open_skipped(state: &mut State) {
    // Asked for, they are a restore under way: the mark goes once their windows are back.
    let s = &mut state.session;
    s.restore_marked |= std::mem::take(&mut s.restore_unfinished);
    if !ready(state) {
        // `wait_ended` starts them.
        state.session.held = Some(Vec::new());
        return;
    }
    let skipped = state.session.skipped.take();
    let now = skipped.map(|s| std::mem::replace(&mut state.session.lists, s));
    start_missing(state, &[], Some);
    if state.session.restoring.waiting(Instant::now()) {
        state.session.gave_up = false;
    }
    if let Some(now) = now {
        state.session.lists = now;
    }
    save(state);
}

/// `s` less one saved window per window of its app already open (`open`: app id and argument):
/// the one naming the same argument, else its last. None once no window is left to start.
fn without_open(s: &SavedApp, open: &[(String, Option<String>)]) -> Option<SavedApp> {
    let open: Vec<&Option<String>> =
        (open.iter()).filter(|(app, _)| *app == s.app_id).map(|(_, reopen)| reopen).collect();
    if open.is_empty() {
        return Some(s.clone());
    }
    let mut windows = s.windows.clone();
    for reopen in open {
        let at = windows.iter().position(|w| w.reopen == *reopen);
        windows.remove(at.or(windows.len().checked_sub(1))?);
    }
    (!windows.is_empty()).then(|| SavedApp { windows, ..s.clone() })
}

fn restore_now(state: &mut State, autostarted: &[Entry]) {
    if !state.config.session.restore {
        restore_finished(state);
        return;
    }
    if state.session.restore_unfinished {
        // The mark stays with the list, so the next login does not start them by itself either.
        log::warn!("session: the last restore never finished; starting none of its apps");
        offer_skipped(state, &tr!("pow-not-opened-unfinished"));
        return;
    }
    start_missing(state, autostarted, Some);
}

/// Whether a cancelled session end starts what closed again: lock mode saves no list
/// ([`save`]), and the one from before it may name other files.
pub(crate) fn brings_back(state: &State) -> bool {
    state.config.session.restore && !crate::console::remote_side(state)
}

/// Whether a window asked to close has done so.
pub(crate) fn closed(state: &State, w: crate::window::WindowId) -> bool {
    state.win(w).is_none_or(|w| !w.mapped)
}

/// The user goes on by hand with what `which` picks of the windows a cancelled end may bring
/// back ([`Returning::take_over`]). With no other left the session saves go on.
pub(crate) fn taken_over(state: &mut State, which: impl Fn(&Returning) -> bool) {
    let mut returning = std::mem::take(&mut state.session.returning);
    if returning.is_empty() {
        return;
    }
    (returning.iter_mut().filter(|r| which(r))).for_each(|r| r.take_over(state));
    // An end that went on leaves the desktop empty, which must not replace the kept list.
    let ending = state.ending.is_some() || state.powering.went_on;
    if !ending && returning.iter().all(|r| r.theirs) {
        state.session.kept = false;
        state.session.owe();
        return;
    }
    state.session.returning = returning;
}

/// Whether a start of the desktop entry `id` stands in for the one that would bring `r` back.
pub(crate) fn stands_in(state: &State, id: &reprisefs::apps::DesktopId, r: &Returning) -> bool {
    let entry = (state.session.lists.apps.iter()).any(|s| s.app_id == r.app_id && *id == s.entry);
    entry && r.reopen.is_none() && closed(state, r.window)
}

/// Start again the apps a cancelled session end closed, each window of the kept list that is no
/// longer open in its place, and go on saving. A program that still has a window starts only for
/// those that named what they showed. An end that began meanwhile keeps that list, and
/// so does a signal that ends the session, whose windows are closing.
pub(crate) fn bring_back(state: &mut State) {
    if state.ending.is_some() || state.powering.went_on || crate::crash::is_ending() {
        return;
    }
    let asked = std::mem::take(&mut state.session.returning);
    if asked.is_empty() {
        return;
    }
    let (mut back, mut theirs) = (Vec::new(), Vec::new());
    for r in asked.into_iter().filter(|r| closed(state, r.window)) {
        match (&r.reopen, r.theirs) {
            (Some(_), true) => theirs.push((r.app_id, r.reopen)),
            (Some(_), false) => back.push(r),
            (None, theirs) if !theirs && !r.running(state) => back.push(r),
            (None, _) => {}
        }
    }
    let apps: Vec<&str> = back.iter().map(|r| r.app_id.as_str()).collect();
    if !apps.is_empty() && brings_back(state) {
        log::info!("session: bringing back {apps:?}");
        start_missing(state, &[], |s| {
            let mut s = without_open(&s, &theirs)?;
            let of_app = || back.iter().filter(|r| r.app_id == s.app_id);
            of_app().next()?;
            if of_app().all(|r| r.reopen.is_some()) {
                s.windows.retain(|w| w.reopen.is_some());
                return (!s.windows.is_empty()).then_some(s);
            }
            Some(s)
        });
    }
    state.session.kept = false;
    state.session.owe();
}

/// Start the saved apps that `autostarted` did not start, less their windows already open and
/// what `which` leaves out, and wait for their windows. At the session's start a crash meanwhile
/// keeps the next one from starting them; later they have run before, and it brings them back.
fn start_missing(
    state: &mut State,
    autostarted: &[Entry],
    which: impl Fn(SavedApp) -> Option<SavedApp>,
) {
    let open: Vec<(String, Option<String>)> = (state.windows.iter())
        .filter(|w| w.mapped && w.placeable())
        .map(|w| (w.app(), w.reopen.clone()))
        .collect();
    let start: Vec<(SavedApp, &AppEntry)> = to_start(
        &state.session.lists.apps,
        &state.app_index,
        &state.config.session.exclude,
        autostarted,
    )
    .into_iter()
    .filter_map(|(s, e)| Some((which(without_open(s, &open)?)?, e)))
    .collect();
    if !start.is_empty() && !state.session.started {
        state.session.restore_marked = true;
        crate::state::save_session_restoring(true);
        crate::state::flush();
    }
    let now = Instant::now();
    let mut left = MAX_RESTORE_STARTS;
    let start: Vec<(SavedApp, &AppEntry)> =
        (start.into_iter()).filter_map(|(s, e)| Some((capped(&s, &mut left)?, e))).collect();
    let started: Vec<SavedApp> = start.iter().map(|(s, _)| s.clone()).collect();
    let own: Vec<SavedApp> =
        (installed(&state.session.lists.apps, &state.app_index, &state.config.session.exclude))
            .filter(|(_, e)| autostarted_by(e, autostarted))
            .map(|(s, _)| s.clone())
            .collect();
    let argvs: Vec<_> = (start.iter())
        .map(|(s, e)| {
            let argvs = start_argvs(s, e, &state.config.terminal);
            (argvs, e.id.clone(), e.path.clone())
        })
        .collect();
    for (s, (argvs, id, dir)) in started.iter().zip(&argvs) {
        log::info!("session: restoring {} ({id})", s.app_id);
        for argv in argvs {
            let launch = crate::spawn::Launch::restored(id);
            state.spawn_in_folder(argv, Some(&id.app_id()), dir.as_deref(), &launch, |_, _| {});
        }
    }
    await_windows(state, &started, &own, now);
}

/// The command lines that start `s` again from its entry `e`, one per [`SavedApp::starts`]; a
/// refused entry gives none, nor does a document shortcut, whose file may be a program nobody is
/// there to be asked about.
fn start_argvs(s: &SavedApp, e: &AppEntry, terminal: &str) -> Vec<Vec<std::ffi::OsString>> {
    let argv = |reopen: Option<&str>| match reopen {
        Some(a) => reprisefs::apps::reopen_argv(e, terminal, a),
        None => reprisefs::apps::launch_argv(e, terminal),
    };
    s.starts()
        .into_iter()
        .filter_map(|r| argv(r).ok())
        .filter(|argv| reprisefs::apps::document_file(argv, e.path.as_deref()) == Ok(None))
        .collect()
}

/// Wait for the windows of `started`, the saved apps restore has just started, and of `own`, those
/// autostart brought back ([`Pending`]).
pub(crate) fn await_windows(
    state: &mut State,
    started: &[SavedApp],
    own: &[SavedApp],
    now: Instant,
) {
    let turns = state.turns.count();
    let s = &mut state.session;
    s.restoring = Pending::new(started, own, &s.lists.tabs, &s.lists.snaps, now);
    s.active = None;
    s.restore_turns = turns;
}

/// Window `w` has mapped as one of the last session's, taking back `b`: its task button goes to
/// its saved rank among those already back, and when it was active, the restore's other windows
/// map behind it.
pub(crate) fn took_back(state: &mut State, w: crate::window::WindowId, b: Back) {
    if let Some(win) = state.win_mut(w) {
        win.restored_rank = Some(b.task);
    }
    if b.active {
        state.session.active = Some(w);
    }
    rerank(state);
}

/// How a window of the last session weighs the keyboard as it maps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RestoredFocus {
    /// The user has not turned since the restore began, and it was active at the end or lay over
    /// the restored window with the keyboard: it takes the keyboard.
    Front,
    /// The window active at the end, or one of its dialogs, holds the keyboard, or a restored one
    /// in sight lay over it: it maps behind, unflagged, unless the user started or activated it.
    Behind,
}

impl State {
    fn standing(&self, w: WindowId) -> Option<Standing> {
        let win = self.win(w)?;
        Some(Standing {
            desktop: self.desktop_of(w),
            at: (win.x, win.y),
            maximized: win.maximized,
            fullscreen: win.fullscreen,
            minimized: win.minimized,
            snapped: win.snapped.is_some(),
        })
    }

    /// The restore has put `w` where it stands.
    pub(crate) fn restored_stands(&mut self, w: WindowId) {
        if let Some(at) = self.standing(w) {
            self.session.restoring.put(w, at);
        }
    }

    /// The keyboard goes to `to` or leaves its window: once the user has turned since the restore
    /// began, both are in use, and no window that comes back later goes over them.
    pub(crate) fn restored_used(&mut self, to: Option<WindowId>) {
        if restore_unturned(self) {
            return;
        }
        for w in [self.focused, to].into_iter().flatten() {
            let home = self.home(w);
            self.session.restoring.used(home);
        }
    }

    /// Puts restored `w` right over the highest window it lay over that is not `used` since, else
    /// under all, also in `focus_order`. Only a sticky note goes over the window with the keyboard.
    pub(crate) fn stack_restored(&mut self, w: WindowId) {
        let unturned = restore_unturned(self);
        let restoring = &self.session.restoring;
        let front = self.keyed_window().map(|f| self.home(f));
        let Some((rank, tree)) = restoring.stack_of(w).zip(self.win(w).map(|x| x.tree)) else {
            return;
        };
        let layer = self.scene.parent(tree);
        let pile = || {
            crate::window::stacked(&self.scene, &self.windows)
                .filter(|x| x.id != w && self.scene.parent(x.tree) == layer)
        };
        if front == Some(w) {
            let notes: Vec<WindowId> = pile()
                .filter(|x| unturned && x.is_note() && restoring.stack_of(x.id) > Some(rank))
                .map(|x| x.id)
                .collect();
            notes.into_iter().for_each(|n| self.raise_over_focus(n));
            return;
        }
        let under = |x: WindowId| restoring.stack_of(x).is_some_and(|r| r <= rank);
        let over_front = unturned && self.win(w).is_some_and(crate::window::Window::is_note);
        let floor =
            pile().rfind(|x| under(x.id) && (over_front || front != Some(x.id))).map(|x| x.tree);
        let order: Vec<WindowId> = self.focus_order.iter().copied().filter(|&x| x != w).collect();
        let next = (order.iter()).rposition(|&x| front != Some(x) && under(x)).map_or(0, |i| i + 1);
        match floor {
            Some(floor) => self.scene.place_above(tree, floor),
            None => self.scene.lower_to_bottom(tree),
        }
        self.queue_focus(w, order.get(next).copied());
        // The windows used since come after it in `focus_order`; it is no newcomer to the others.
        if let Some(x) = self.win_mut(w) {
            x.behind = false;
        }
    }

    /// The user places `w`: no title moves it any more.
    pub(crate) fn stays_restored(&mut self, w: WindowId) {
        self.session.restoring.stays(w);
    }

    /// The restored windows back by a guess that no longer stand where the restore put them: the
    /// user moved them, and no title does.
    pub(crate) fn keep_user_places(&mut self) {
        for (w, put) in self.session.restoring.guessed() {
            if put.is_none() || put != self.standing(w) {
                self.stays_restored(w);
            }
        }
    }

    /// `w`'s title changed: back by a guess, it trades places with the saved window of that title.
    pub(crate) fn restored_retitled(&mut self, w: WindowId) {
        let Some((app, mark)) = (self.win(w).filter(|x| x.mapped))
            .map(|x| (x.session_app(), self.session.mark(&x.title())))
        else {
            return;
        };
        self.keep_user_places();
        self.session.restoring.retitle(&app, mark, w, Instant::now());
        self.place_moved();
    }

    /// The restored windows that changed places among each other, each to its own.
    pub(crate) fn place_moved(&mut self) {
        let moved = self.session.restoring.moved();
        let zoned = |s: &State, was: Place| s.session.restoring.zone_of(was).is_some();
        // The other tabs of a tab group keep its zone.
        for &(w, was) in &moved {
            if zoned(self, was) && self.tabs.groups.group_of(w).is_none() {
                self.wm.snap.leave_group(w);
            }
        }
        for (w, was) in moved {
            log::info!("{w:?} changes its place for another window's");
            if !self.rejoin_tabs(w, matches!(was, Place::Tab(..)))
                && self.tabs.groups.group_of(w).is_none()
            {
                let app = self.win(w).map(|x| x.session_app()).unwrap_or_default();
                match self.session.restoring.resnap(w) {
                    Some(r) => {
                        self.move_to_desktop(&[w], r.desktop);
                        self.snap_back(w, &app, r);
                    }
                    None => {
                        if zoned(self, was) {
                            self.unsnap(w);
                        }
                        self.place_again(w);
                    }
                }
            }
            self.restored_stands(w);
            if let Some(b) = self.session.restoring.back(w) {
                took_back(self, w, b);
                self.stack_restored(w);
            }
        }
    }

    /// Mapped window `w` to the desktop and frame of the saved window it came back as.
    fn place_again(&mut self, w: WindowId) {
        let Some(p) = self.session.restoring.placed(w) else {
            return;
        };
        let (desktop, frame) = (p.desktop, p.frame.cloned());
        self.move_to_desktop(&[w], desktop);
        if let Some(f) = frame.filter(|_| self.config.remember_windows) {
            self.move_to_frame(w, &f);
        }
    }
}

/// Whether the user has not turned since the restore began.
fn restore_unturned(state: &State) -> bool {
    state.turns.count() == state.session.restore_turns
}

/// How window `w`, taking back `b` as it maps, weighs the keyboard; None as any window.
pub(crate) fn restored_focus(
    state: &State,
    w: crate::window::WindowId,
    b: Back,
) -> Option<RestoredFocus> {
    if b.active {
        // The box that says why a Turn Off failed keeps the Enter meant for it.
        if state.dialogs.active {
            return Some(RestoredFocus::Behind);
        }
        return restore_unturned(state).then_some(RestoredFocus::Front);
    }
    let front = state.focused.map(|f| state.home(f));
    let lay = |x: WindowId| state.session.restoring.stack_of(x);
    // A sticky note takes no keyboard by itself, so it keeps none from the window under it.
    let over =
        |x: &crate::window::Window| !x.is_note() && state.shown_here(x.id) && lay(x.id) > lay(w);
    if front.is_some() && front == state.session.active || state.windows.iter().any(over) {
        return Some(RestoredFocus::Behind);
    }
    let note = state.win(w).is_some_and(crate::window::Window::is_note);
    let under = front.and_then(lay).is_some_and(|f| Some(f) < lay(w));
    (!note && under && restore_unturned(state)).then_some(RestoredFocus::Front)
}

/// What the task row orders `w`'s button by, as `taskbar::merge_row` does.
fn row_key(state: &State, w: &crate::window::Window) -> (usize, u64) {
    let pins = match state.config.taskbar.pinned {
        true => state.quicklaunch.len(),
        false => 0,
    };
    (w.anchor.min(pins), w.seq)
}

/// Hand the task row places (anchor and seq) of the windows a restore brought back out again in
/// the order of their saved ranks, so windows outside the restore keep theirs.
pub(crate) fn rerank(state: &mut State) {
    let mut back: Vec<_> = (state.windows.iter())
        .filter_map(|w| Some((w.restored_rank?, row_key(state, w), (w.anchor, w.seq), w.id)))
        .collect();
    back.sort_unstable_by_key(|&(_, key, _, _)| key);
    let places: Vec<(usize, u64)> = back.iter().map(|b| b.2).collect();
    back.sort_by_key(|&(rank, key, _, _)| (rank, key));
    for ((_, _, _, id), (anchor, seq)) in back.into_iter().zip(places) {
        if let Some(win) = state.win_mut(id) {
            (win.anchor, win.seq) = (anchor, seq);
        }
    }
}

/// The app id window `w` of `app_id` comes back as in a restore at `now` ([`Pending::app_of`]),
/// before it maps; a mapped one keeps the answer as [`crate::window::Window::restored_as`].
pub(crate) fn restored_app<'a>(
    state: &'a State,
    w: Option<crate::window::WindowId>,
    app_id: &'a str,
    now: Instant,
) -> &'a str {
    restored_app_of(state, || w.and_then(|w| state.client_pid(w)), app_id, now)
}

/// [`restored_app`] for a window whose client is `pid()`.
pub(crate) fn restored_app_of<'a>(
    state: &'a State,
    pid: impl FnOnce() -> Option<i32>,
    app_id: &'a str,
    now: Instant,
) -> &'a str {
    use reprisefs::apps::{AppId, entry_for_app_id};
    let id = AppId::new(app_id);
    let names = |entry: &AppId| {
        id.as_ref().is_none_or(|id| {
            let index = &state.app_index;
            entry_for_app_id(index, id, |e| e.id.app_id() == *entry).is_some()
                || entry_for_app_id(index, id, |_| true).is_none()
        })
    };
    let cgroup = || pid().map(cgroup_of).unwrap_or_default();
    state.session.restoring.app_of(app_id, names, cgroup, now)
}

/// A window of `app_id` has mapped: when restore started it, it is in a tab or snap group and
/// some of its saved windows are still missing, start it again for those after `RESTART_SETTLE`.
pub fn settle_restart(state: &mut State, app_id: &str) {
    if !state.session.restoring.settle(app_id, Instant::now()) {
        return;
    }
    let app = app_id.to_string();
    crate::timers::once(&state.handle, RESTART_SETTLE, move |state| {
        let n = state.session.restoring.restart(&app, Instant::now());
        let entry = state.session.lists.apps.iter().find(|s| s.app_id == app);
        let entry = entry.and_then(|s| state.app_index.iter().find(|e| e.id == s.entry));
        let (Some(e), true) = (entry, n > 0) else {
            return;
        };
        log::info!(
            "session: {app} is {n} window(s) short {RESTART_SETTLE:?} after a window, starting it again"
        );
        let Ok(argv) = reprisefs::apps::launch_argv(e, &state.config.terminal) else {
            return;
        };
        let (id, dir) = (e.id.app_id(), e.path.clone());
        let launch = crate::spawn::Launch::restored(&e.id);
        if reprisefs::apps::document_file(&argv, dir.as_deref()) != Ok(None) {
            return;
        }
        for _ in 0..n {
            state.spawn_in_folder(&argv, Some(&id), dir.as_deref(), &launch, |_, _| {});
        }
    });
}

#[cfg(test)]
mod restore_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsjobs::Queue;

    fn app(id: &str, exec: &str, class: Option<&str>) -> AppEntry {
        let class = class.map(|c| format!("StartupWMClass={c}\n")).unwrap_or_default();
        reprisefs::apps::parse_desktop(
            &format!("[Desktop Entry]\nType=Application\nName={id}\nExec={exec}\n{class}"),
            &format!("{id}.desktop").parse().unwrap(),
        )
        .unwrap()
    }

    fn mark(title: &str) -> TitleMark {
        TitleMark::of(title, TitleSalt(7))
    }

    fn window(reopen: Option<&str>, desktop: usize) -> SavedWindow {
        SavedWindow { reopen: reopen.map(String::from), desktop, ..SavedWindow::default() }
    }

    /// A window titled `title` outside the tab groups, naming nothing.
    fn loose(title: &str) -> SavedWindow {
        SavedWindow { mark: mark(title), ..SavedWindow::default() }
    }

    fn open(v: &[(&str, usize)]) -> Vec<(String, SavedWindow)> {
        v.iter().map(|&(a, d)| (a.to_string(), window(None, d))).collect()
    }

    fn saved(app_id: &str, entry: &str, desktop: usize) -> SavedApp {
        saved_on(app_id, entry, &[desktop])
    }

    /// With a window naming nothing on each of `desktops`.
    fn saved_on(app_id: &str, entry: &str, desktops: &[usize]) -> SavedApp {
        let windows = desktops.iter().map(|&d| window(None, d)).collect();
        SavedApp { app_id: app_id.into(), entry: entry.into(), windows }
    }

    #[test]
    fn pick_keeps_one_per_app_in_first_window_order_with_each_of_its_windows() {
        let apps = [
            app("org.mozilla.firefox", "firefox %u", None),
            app("foot", "foot", None),
            app("code-oss", "code", Some("Code")),
        ];
        let got = pick(
            &open(&[
                ("foot", 0),
                ("org.mozilla.firefox", 1),
                ("foot", 2),
                ("Code", 3),
                ("unknown", 0),
            ]),
            &apps,
            &[],
        );
        assert_eq!(
            got,
            [
                saved_on("foot", "foot.desktop", &[0, 2]),
                saved_on("org.mozilla.firefox", "org.mozilla.firefox.desktop", &[1]),
                saved_on("Code", "code-oss.desktop", &[3]),
            ]
        );
    }

    #[test]
    fn only_a_window_without_a_shown_entry_whose_client_runs_in_a_service_is_left_out() {
        let user = "0::/user.slice/user-1000.slice/user@1000.service";
        let in_app = |unit: &str| format!("{user}/app.slice/{unit}\n");
        let own = in_app("reprise.service");
        let legacy = "1:name=systemd:/user.slice/user-1000.slice/user@1000.service/dbus.service\n";
        for (cgroup, shown, saved) in [
            (in_app(TEST_BUS_HELPER_UNIT), false, false),
            (in_app(TEST_BUS_APP_UNIT), true, true),
            (in_app("gnome-terminal-server.service"), true, true),
            (in_app("reprise-file-manager.service"), true, true),
            (in_app("dbus.service"), false, false),
            (in_app("dbus-broker.service"), false, false),
            (in_app("helper.service/payload"), false, false),
            (format!("{user}/session.slice/xdg-desktop-portal-gtk.service\n"), false, false),
            (in_app("app-reprise-reprise\\x2dfonts-s2x1ax2x0.scope"), false, true),
            ("0::/user.slice/user-1000.slice/session-2.scope\n".to_string(), false, true),
            (in_app("app-gnome-org.gnome.Evince@12345.service"), false, true),
            (own.clone(), false, true),
            (legacy.to_string(), false, true),
            ("0::/\n".to_string(), false, true),
            (String::new(), false, true),
        ] {
            let got = saves(shown, || cgroup.clone(), &own);
            assert_eq!(got, saved, "{cgroup:?}, shown entry {shown}");
        }
    }

    #[test]
    fn pick_and_to_start_leave_out_excluded_apps() {
        let apps = [app("foot", "foot", None), app("gimp", "gimp", None)];
        let exclude = ["f*".to_string()];
        assert_eq!(
            pick(&open(&[("foot", 0), ("gimp", 0)]), &apps, &exclude),
            [saved_on("gimp", "gimp.desktop", &[0])]
        );
        let list = [saved("foot", "foot.desktop", 0), saved("gimp", "gimp.desktop", 0)];
        let ids: Vec<&str> =
            to_start(&list, &apps, &exclude, &[]).iter().map(|(s, _)| s.app_id.as_str()).collect();
        assert_eq!(ids, ["gimp"]);
    }

    #[test]
    fn to_start_skips_uninstalled_and_autostarted_apps() {
        let apps = [
            app("foot", "foot", None),
            app("org.mozilla.firefox", "/usr/bin/firefox %u", None),
            app("reprise-power", "reprise-power", None),
            app("org.gimp.GIMP", "flatpak run org.gimp.GIMP %U", None),
        ];
        let list = [
            saved("foot", "foot.desktop", 0),
            saved("gone", "gone.desktop", 0),
            saved("org.mozilla.firefox", "org.mozilla.firefox.desktop", 1),
            saved("reprise-power", "reprise-power.desktop", 0),
            saved("org.gimp.GIMP", "org.gimp.GIMP.desktop", 0),
        ];
        let auto = |id: &str, exec: &str| {
            reprisefs::autostart::parse(id, &format!("[Desktop Entry]\nExec={exec}\n"), false)
                .unwrap()
        };
        // The same id (an autostart file's is its name without `.desktop`), and another entry
        // running the same program; a flatpak autostarted is not every flatpak.
        let autostarted = [
            auto("reprise-power", "/usr/libexec/reprise-power-tray"),
            auto("fx.desktop", "firefox --headless"),
            auto("chat.desktop", "/usr/bin/flatpak run org.chat.Chat"),
        ];
        let ids: Vec<&str> = to_start(&list, &apps, &[], &autostarted)
            .iter()
            .map(|(s, _)| s.app_id.as_str())
            .collect();
        assert_eq!(ids, ["foot", "org.gimp.GIMP"]);
    }

    /// The desktop `p` gives the next window of `app` naming `reopen`, titled `title`.
    fn desk(
        p: &Pending,
        app: &str,
        reopen: Option<&str>,
        title: &str,
        first: bool,
    ) -> Option<usize> {
        p.place(app, &shown(reopen, title), first, Instant::now()).map(|p| p.desktop)
    }

    /// The restore started `apps`, no window of which was in a group.
    fn waiting(apps: &[&SavedApp], t: Instant) -> Pending {
        let apps: Vec<SavedApp> = apps.iter().map(|&a| a.clone()).collect();
        Pending::new(&apps, &[], &[], &[], t)
    }

    /// The next window of `app` showing `w` maps.
    fn mapped(p: &mut Pending, app: &str, w: Shown, t: Instant) {
        p.took(WindowId::next(), app, &w, t);
    }

    /// The restore started the programs of `groups`, tab groups of (app, title) windows, and of
    /// `loose`.
    fn regrouping(groups: &[&[(&str, &str)]], loose: &[(&str, &str)], t: Instant) -> Pending {
        let tab = |(g, of): (usize, &&[(&str, &str)])| -> Vec<(String, SavedWindow)> {
            let at = |(i, &(app, title)): (usize, &(&str, &str))| {
                let place = Place::Tab(g, i);
                (app.to_string(), SavedWindow { place, mark: mark(title), ..window(None, 0) })
            };
            of.iter().enumerate().map(at).collect()
        };
        let loose = loose.iter().map(|&(app, title)| {
            (app.to_string(), SavedWindow { mark: mark(title), ..window(None, 5) })
        });
        let mut apps: Vec<SavedApp> = Vec::new();
        for (app, w) in groups.iter().enumerate().flat_map(tab).chain(loose) {
            match apps.iter_mut().find(|a| a.app_id == app) {
                Some(a) => a.windows.push(w),
                None => apps.push(SavedApp { windows: vec![w], ..saved(&app, "x.desktop", 0) }),
            }
        }
        Pending::new(&apps, &[], &vec![tabs(0, 0); groups.len()], &[], t)
    }

    /// Window `w` of `app` titled `title` maps: what it does about its tab group.
    fn claim(p: &mut Pending, app: &str, title: &str, w: WindowId, t: Instant) -> Claim {
        p.took(w, app, &shown(None, title), t);
        p.joining(w)
    }

    fn ids<const N: usize>() -> [WindowId; N] {
        std::array::from_fn(|_| WindowId::next())
    }

    /// A window naming `reopen`, titled `title`, its client asking nothing.
    fn shown<'a>(reopen: Option<&'a str>, title: &str) -> Shown<'a> {
        Shown { reopen, mark: mark(title), ..Shown::default() }
    }

    #[test]
    fn pending_desktops_answer_once_per_app_and_only_soon_after_login() {
        let a = saved("foot", "foot.desktop", 2);
        let b = saved("gimp", "gimp.desktop", 0);
        let t = Instant::now();
        let mut p = waiting(&[&a, &b], t);
        assert_eq!(desk(&p, "foot", None, "", true), Some(2));
        assert_eq!(desk(&p, "gimp", None, "", true), Some(0));
        assert_eq!(desk(&p, "other", None, "", true), None);
        mapped(&mut p, "foot", shown(None, ""), Instant::now());
        assert_eq!(desk(&p, "foot", None, "", true), None);
        let late = t + DESKTOP_WINDOW + Duration::from_secs(1);
        assert_eq!(p.place("gimp", &shown(None, ""), true, late), None);
        assert_eq!(desk(&Pending::default(), "gimp", None, "", true), None);
    }

    #[test]
    fn pick_keeps_each_window_and_starts_each_named_one_with_its_argument() {
        let apps = [app("ed", "ed %f", None), app("foot", "foot", None)];
        let open: Vec<(String, SavedWindow)> = [
            ("ed", 0, Some("/a")),
            ("foot", 1, None),
            ("ed", 1, None),
            ("ed", 3, Some("/b")),
            ("ed", 2, Some("/a")),
            ("ed", 4, None),
        ]
        .iter()
        .map(|&(a, d, r)| (a.to_string(), window(r, d)))
        .collect();
        let got = pick(&open, &apps, &[]);
        assert_eq!(
            got[0].windows,
            [
                window(Some("/a"), 0),
                window(None, 1),
                window(Some("/b"), 3),
                window(Some("/a"), 2),
                window(None, 4),
            ]
        );
        assert_eq!(
            got[0].starts(),
            [Some("/a"), Some("/b"), Some("/a"), None],
            "a start per named window, one plain"
        );
        assert_eq!(got[1].starts(), [None]);
    }

    #[test]
    fn only_an_app_with_two_or_more_windows_keeps_their_titles() {
        let apps = [app("ed", "ed %f", None), app("foot", "foot", None)];
        let titled = |a: &str, t: &str| (a.to_string(), loose(t));
        let got = pick(&[titled("ed", "a"), titled("foot", "~"), titled("ed", "b")], &apps, &[]);
        let marks = |s: &SavedApp| s.windows.iter().map(|w| w.mark).collect::<Vec<_>>();
        assert_eq!(marks(&got[0]), [mark("a"), mark("b")]);
        assert_eq!(marks(&got[1]), [mark("")], "a lone window's title leaves none");
    }

    #[test]
    fn restore_starts_an_app_at_most_32_times_and_all_apps_64_times() {
        let many = |id: &str| SavedApp {
            windows: (0..200)
                .map(|i| window(Some(&format!("/{i}")), 0))
                .chain([window(None, 1)])
                .collect(),
            ..saved(id, &format!("{id}.desktop"), 0)
        };
        let mut left = MAX_RESTORE_STARTS;
        let a = capped(&many("a"), &mut left).unwrap();
        assert_eq!(a.starts().len(), MAX_STARTS, "the plain start included");
        assert_eq!(a.starts().last(), Some(&None));
        let b = capped(&many("b"), &mut left).unwrap();
        assert_eq!(b.starts().len(), MAX_STARTS);
        assert_eq!(left, 0);
        assert_eq!(capped(&many("c"), &mut left), None, "the restore's starts are spent");
        let mut left = 1;
        let one = capped(&many("d"), &mut left).unwrap();
        assert_eq!(one.starts(), [None], "the one start left is the plain one");
    }

    #[test]
    fn of_windows_with_one_title_the_one_in_a_group_is_back_first() {
        let at = |title: &str, d: usize, place: Place| SavedWindow {
            mark: mark(title),
            place,
            ..window(None, d)
        };
        let ed = SavedApp {
            windows: vec![
                at("Untitled", 0, Place::Loose),
                at("Untitled", 1, Place::Zone(0, 0)),
                at("x", 2, Place::Tab(0, 0)),
            ],
            ..saved("ed", "ed.desktop", 2)
        };
        let t = Instant::now();
        let mut p = Pending::new(&[ed], &[], &[tabs(0, 2)], &[snap(1)], t);
        let at =
            |p: &Pending, title| p.place("ed", &shown(None, title), true, t).map(|p| p.desktop);
        assert_eq!(at(&p, "y"), Some(2), "no title matches: the tab's");
        assert_eq!(at(&p, "Untitled"), Some(1), "the snapped one, both titled alike");
        mapped(&mut p, "ed", shown(None, "Untitled"), t);
        assert_eq!(at(&p, "Untitled"), Some(0), "the loose one is left");
    }

    #[test]
    fn an_app_its_autostart_brings_back_places_its_windows_in_a_group_and_its_notes() {
        let window = |task: usize, place: Place| SavedWindow {
            task,
            place,
            frame: Some(frame("DP-1", 10, false)),
            ..window(None, 3)
        };
        for (app, loose) in [("ed", None), (NOTE_APP_ID, Some(3))] {
            let saved = SavedApp {
                windows: vec![
                    window(4, Place::Loose),
                    window(1, Place::Zone(0, 1)),
                    window(2, Place::Tab(0, 0)),
                ],
                ..saved(app, "ed.desktop", 0)
            };
            let t = Instant::now();
            let mut p = Pending::new(&[], &[saved], &[tabs(0, 2)], &[snap(1)], t);
            let later = t + DESKTOP_WINDOW;
            for (want, rank) in [(Some(2), 2), (Some(1), 1), (loose, 4)] {
                let at = p.place(app, &shown(None, ""), true, later);
                assert_eq!(at.map(|p| p.desktop), want, "{app}");
                let own_frame = rank == 4 && at.is_some_and(|p| p.frame.is_some());
                assert!(!own_frame, "{app}: a note keeps the frame of its tag");
                let [w] = ids();
                let back = p.took(w, app, &shown(None, ""), later).expect("a saved window");
                assert_eq!(back.task, rank, "{app}: its button's rank");
                assert_eq!(p.placed(w).map(|p| p.desktop), want, "{app}");
            }
            assert_eq!(p.out(t).count(), 0, "{app}: a save meanwhile waits for none of them");
        }
    }
    #[test]
    fn a_window_matched_by_order_takes_a_saved_window_maximized_as_its_client_asks_and_is_unsure() {
        let max = Remembered { maximized: true, ..frame("DP-1", 0, false) };
        let framed = |title: &str, f: Remembered| SavedWindow {
            mark: mark(title),
            frame: Some(f),
            ..window(None, 0)
        };
        let browser = SavedApp {
            windows: vec![framed("news", frame("DP-1", 10, false)), framed("mail", max)],
            ..saved("web", "web.desktop", 0)
        };
        let t = Instant::now();
        let p = waiting(&[&browser], t);
        let asks = Shown { maximized: true, ..shown(None, "New Tab") };
        let got = p.place("web", &asks, true, t).unwrap();
        assert_eq!((got.frame.map(|f| f.maximized), got.sure), (Some(true), false));
        let got = p.place("web", &shown(None, "news"), true, t).unwrap();
        assert_eq!((got.frame.map(|f| f.x), got.sure), (Some(10), true), "by its title");
    }

    /// A `cgroup()` for [`Pending::app_of`]: a client in app scope `unit`.
    fn in_unit(unit: &str) -> impl Fn() -> String + Copy + '_ {
        move || format!("0::{TEST_APP_SLICE}/{unit}\n")
    }

    const GTK3_DEMO_SCOPE: &str = r"app-reprise-gtk3\x2ddemo-s2x1ax2x0.scope";

    #[test]
    fn a_window_from_a_restored_entrys_scope_takes_its_saved_window_under_another_app_id() {
        let demo = SavedApp {
            windows: vec![SavedWindow {
                frame: Some(frame("DP-1", 248, false)),
                ..window(None, 3)
            }],
            ..saved("Gtk3-demo", "gtk3-demo.desktop", 3)
        };
        let t = Instant::now();
        let mut p = waiting(&[&demo], t);
        let restored = in_unit(GTK3_DEMO_SCOPE);
        let elsewhere = in_unit(r"app-reprise-foot-s2x1ax2x1.scope");
        assert_eq!(p.app_of("org.gtk.Demo3", |_| true, elsewhere, t), "org.gtk.Demo3");
        assert_eq!(p.app_of("org.gtk.Demo3", |_| true, String::new, t), "org.gtk.Demo3");
        assert_eq!(desk(&p, "org.gtk.Demo3", None, "", true), None);
        let app = p.app_of("org.gtk.Demo3", |_| true, restored, t).to_string();
        assert_eq!(app, "Gtk3-demo");
        let got = p.place(&app, &shown(None, ""), true, t).unwrap();
        assert_eq!((got.desktop, got.frame.map(|f| f.x)), (3, Some(248)));
        mapped(&mut p, &app, shown(None, ""), t);
        assert_eq!(
            p.app_of("org.gtk.Demo3", |_| true, restored, t),
            "org.gtk.Demo3",
            "its saved window is back"
        );
        let late = t + DESKTOP_WINDOW + Duration::from_secs(1);
        let p = waiting(&[&demo], t);
        assert_eq!(
            p.app_of("org.gtk.Demo3", |_| true, restored, late),
            "org.gtk.Demo3",
            "past the login"
        );
    }

    #[test]
    fn a_window_in_a_restored_entrys_scope_whose_app_id_names_another_entry_keeps_its_own() {
        let foot = saved_on("foot", "foot.desktop", &[0, 1]);
        let t = Instant::now();
        let p = waiting(&[&foot], t);
        let in_foot = in_unit(r"app-reprise-foot-s2x1ax2x0.scope");
        let names = |id: &'static str| move |e: &reprisefs::apps::AppId| *e == id;
        assert_eq!(
            p.app_of("org.gnome.TextEditor", names("org.gnome.TextEditor"), in_foot, t),
            "org.gnome.TextEditor",
            "a program started from the restored terminal"
        );
        assert_eq!(
            p.app_of("Foot", names("foot"), in_foot, t),
            "foot",
            "a window whose app id names the scope's entry"
        );
    }

    #[test]
    fn a_window_in_a_restored_entrys_scope_takes_its_own_app_ids_saved_window_first() {
        let browser = saved_on("chromium", "chromium.desktop", &[0]);
        let web_app = saved_on("chrome-xyz-Default", "chrome-xyz-Default.desktop", &[2]);
        let t = Instant::now();
        let p = waiting(&[&browser, &web_app], t);
        let in_browser = in_unit(r"app-reprise-chromium-s2x1ax2x0.scope");
        assert_eq!(
            p.app_of("chrome-xyz-Default", |_| true, in_browser, t),
            "chrome-xyz-Default",
            "a web app the browser's process serves"
        );

        let x11 = saved_on("Gtk3-demo", "gtk3-demo.desktop", &[3]);
        let native = saved_on("gtk3-demo", "gtk3-demo.desktop", &[1]);
        let mut p = waiting(&[&x11, &native], t);
        let scoped = in_unit(GTK3_DEMO_SCOPE);
        let first = p.app_of("gtk3-demo", |_| true, scoped, t).to_string();
        assert_eq!(first, "gtk3-demo", "two saved apps of one entry: its own first");
        assert_eq!(desk(&p, &first, None, "", true), Some(1));
        mapped(&mut p, &first, shown(None, ""), t);
        let second = p.app_of("gtk3-demo", |_| true, scoped, t).to_string();
        assert_eq!(second, "Gtk3-demo", "then the other with a window still out");
        assert_eq!(desk(&p, &second, None, "", true), Some(3));
    }

    #[test]
    fn a_window_opened_after_every_start_is_back_and_settled_takes_no_saved_window() {
        let calc = saved_on("calc", "calc.desktop", &[0, 1]);
        let t = Instant::now();
        let mut p = waiting(&[&calc], t);
        mapped(&mut p, "calc", shown(None, ""), t);
        let soon = t + RESTART_SETTLE;
        assert_eq!(
            p.place("calc", &shown(None, ""), false, soon).map(|p| p.desktop),
            Some(1),
            "a window the app brings back itself, soon after"
        );
        let later = soon + Duration::from_millis(1);
        assert_eq!(p.place("calc", &shown(None, ""), false, later), None, "one opened by hand");

        let mut p = regrouping(&[&[("calc", "a"), ("calc", "b")]], &[("calc", "c")], t);
        mapped(&mut p, "calc", shown(None, "a"), t);
        let at = |p: &Pending, title| {
            p.place("calc", &shown(None, title), false, later).map(|p| p.desktop)
        };
        assert_eq!(at(&p, "c"), None, "the loose one waits no longer");
        assert_eq!(at(&p, "d"), Some(0), "one in a group does");
        assert!(p.settle("calc", t));
        assert_eq!(p.restart("calc", soon), 2);
        assert_eq!(at(&p, "c"), Some(5), "a restart's window");
    }

    #[test]
    fn each_restored_window_goes_back_to_the_desktop_saved_with_its_argument() {
        let ed = SavedApp {
            windows: vec![window(Some("/a"), 1), window(None, 2), window(Some("/b"), 3)],
            ..saved("ed", "ed.desktop", 3)
        };
        let t = Instant::now();
        let mut p = waiting(&[&ed], t);
        assert_eq!(desk(&p, "ed", Some("/b"), "", false), Some(3), "by its argument");
        assert_eq!(desk(&p, "ed", None, "", false), Some(2), "a second window naming none");
        mapped(&mut p, "ed", shown(Some("/b"), ""), Instant::now());
        mapped(&mut p, "ed", shown(Some("/a"), ""), Instant::now());
        assert_eq!(
            desk(&p, "ed", Some("/new"), "", true),
            Some(2),
            "an argument not saved takes the window that named none"
        );
        assert!(p.waiting(t));
        mapped(&mut p, "ed", shown(None, ""), Instant::now());
        assert!(!p.waiting(t), "every start is back");
    }

    #[test]
    fn a_named_and_an_untitled_window_each_go_back_to_their_own_desktop_in_either_order() {
        let ed = SavedApp {
            windows: vec![window(Some("/a"), 1), window(None, 2)],
            ..saved("ed", "ed.desktop", 2)
        };
        let want = |r: Option<&str>| if r.is_some() { 1 } else { 2 };
        let t = Instant::now();
        for [one, two] in [[None, Some("/a")], [Some("/a"), None]] {
            let mut p = waiting(&[&ed], t);
            assert_eq!(desk(&p, "ed", one, "", true), Some(want(one)), "{one:?} first");
            assert_eq!(desk(&p, "ed", two, "", true), Some(want(two)), "{two:?} both unmapped");
            mapped(&mut p, "ed", shown(one, ""), Instant::now());
            assert_eq!(desk(&p, "ed", two, "", false), Some(want(two)), "{two:?} after {one:?}");
            mapped(&mut p, "ed", shown(two, ""), Instant::now());
            assert!(!p.waiting(t), "{one:?} then {two:?}: both back");
        }
    }

    #[test]
    fn a_window_naming_no_start_takes_none_of_its_siblings_starts() {
        let explorer = SavedApp {
            windows: vec![window(Some("/docs"), 1), window(Some("/gone"), 3)],
            ..saved("explorer", "explorer.desktop", 3)
        };
        let t = Instant::now();
        let mut p = waiting(&[&explorer], t);
        mapped(&mut p, "explorer", shown(Some("/home"), "Home"), Instant::now());
        assert!(p.waiting(t), "/docs is still awaited");
        assert_eq!(desk(&p, "explorer", Some("/docs"), "", false), Some(1));
        mapped(&mut p, "explorer", shown(Some("/docs"), ""), Instant::now());
        assert!(!p.waiting(t), "the stray accounts for /gone's start");

        let mut p = waiting(&[&explorer], t);
        mapped(&mut p, "explorer", shown(Some("/docs"), ""), Instant::now());
        mapped(&mut p, "explorer", shown(Some("/home"), "Home"), Instant::now());
        assert!(!p.waiting(t), "the stray is the last start back");
        assert_eq!(desk(&p, "explorer", None, "", true), None);
    }

    #[test]
    fn windows_naming_nothing_go_back_by_title_then_in_order_each_in_its_frame() {
        let max = Remembered { maximized: true, ..frame("DP-1", 40, false) };
        let ed = SavedApp {
            windows: vec![
                SavedWindow {
                    mark: mark("a"),
                    frame: Some(frame("DP-1", 10, false)),
                    ..window(None, 0)
                },
                SavedWindow { mark: mark("b"), frame: Some(max.clone()), ..window(None, 1) },
            ],
            ..saved("ed", "ed.desktop", 1)
        };
        let t = Instant::now();
        let mut p = waiting(&[&ed], t);
        assert_eq!(
            p.place("ed", &shown(None, "b"), true, t).map(|p| (p.desktop, p.frame)),
            Some((1, Some(&max))),
            "by its title"
        );
        mapped(&mut p, "ed", shown(None, "b"), Instant::now());
        assert!(!p.waiting(t), "the one start is back");
        assert_eq!(
            p.place("ed", &shown(None, "Untitled"), false, t).map(|p| (p.desktop, p.frame)),
            Some((0, Some(&frame("DP-1", 10, false)))),
            "the next in order"
        );
        mapped(&mut p, "ed", shown(None, "Untitled"), Instant::now());
        assert_eq!(desk(&p, "ed", None, "c", false), None);
    }

    #[test]
    fn pick_keeps_at_most_32_starts_the_rest_plain() {
        let apps = [app("ed", "ed %f", None)];
        let open: Vec<(String, SavedWindow)> =
            (0..40).map(|i| ("ed".to_string(), window(Some(&format!("/{i}")), i))).collect();
        let got = pick(&open, &apps, &[]);
        let mut want: Vec<SavedWindow> =
            (0..MAX_STARTS - 1).map(|i| window(Some(&format!("/{i}")), i)).collect();
        want.extend((MAX_STARTS - 1..40).map(|i| window(None, i)));
        assert_eq!(got[0].windows, want, "the rest start once plainly");
        assert_eq!(got[0].starts().len(), MAX_STARTS);
    }

    #[test]
    fn restarts_stop_at_32_starts_an_app_and_at_the_restores_last_start() {
        let t = Instant::now();
        let later = t + RESTART_SETTLE;
        for (budget, want) in [(MAX_RESTORE_STARTS, MAX_STARTS - 1), (5, 5)] {
            let mut p = regrouping(&[&[("ed", ""); 40]], &[], t);
            p.budget = budget;
            mapped(&mut p, "ed", shown(None, ""), t);
            assert!(p.settle("ed", t));
            assert_eq!(p.restart("ed", later), want);
        }
    }
    #[test]
    fn several_starts_of_one_app_leave_restarts_only_for_windows_beyond_them() {
        let t = Instant::now();
        for (named, want) in [(2, 0), (1, 1)] {
            let tab = |i: usize| SavedWindow {
                place: Place::Tab(0, i),
                ..window((i < named).then_some("/a"), 0)
            };
            let ed =
                SavedApp { windows: (0..3).map(tab).collect(), ..saved("ed", "ed.desktop", 0) };
            let mut p = Pending::new(&[ed], &[], &[tabs(0, 0)], &[], t);
            mapped(&mut p, "ed", shown(None, ""), t);
            assert_eq!(p.settle("ed", t), want > 0);
            assert_eq!(p.restart("ed", t + RESTART_SETTLE), want, "{named} starts in flight");
        }
    }
    fn tabs(shown: usize, desktop: usize) -> SavedTabs {
        SavedTabs { shown, desktop, zone: None, frame: None }
    }

    fn snap(desktop: usize) -> SavedSnap {
        SavedSnap {
            monitor: "Dell|U2720Q|1".into(),
            desktop,
            columns: true,
            bands: vec![(1.0, 1), (1.0, 1)],
            splits: None,
        }
    }

    fn frame(output: &str, x: i32, maximized: bool) -> Remembered {
        Remembered {
            output: output.into(),
            x,
            y: 40,
            width: 640,
            height: 480,
            maximized,
            text_size: 100,
            client: false,
            picked: false,
            asked: None,
        }
    }

    #[test]
    fn a_tab_group_left_with_one_window_and_a_snap_group_left_with_none_are_not_saved() {
        let at = |place: Place| SavedWindow { place, ..window(None, 0) };
        let app = |id: &str, places: &[Place]| SavedApp {
            windows: places.iter().map(|&p| at(p)).collect(),
            ..saved(id, "x.desktop", 0)
        };
        let in_zone = |t: SavedTabs, g: usize| SavedTabs { zone: Some((g, 0)), ..t };
        // The first tab of group 1 and the one that showed in group 2 are of no saved app.
        let mut apps = [
            app("foot", &[Place::Tab(0, 1), Place::Tab(1, 1), Place::Tab(2, 3), Place::Zone(1, 1)]),
            app("gimp", &[Place::Tab(2, 1), Place::Tab(1, 2), Place::Loose]),
        ];
        let got = pick_groups(
            &mut apps,
            vec![in_zone(tabs(0, 0), 0), tabs(2, 1), in_zone(tabs(0, 2), 2)],
            vec![snap(0), snap(1), snap(2)],
        );
        assert_eq!(got, (vec![tabs(2, 1), in_zone(tabs(1, 2), 1)], vec![snap(1), snap(2)]));
        let places = apps.map(|a| a.windows.iter().map(|w| w.place).collect::<Vec<_>>());
        assert_eq!(
            places,
            [
                vec![Place::Loose, Place::Tab(0, 1), Place::Tab(1, 3), Place::Zone(0, 1)],
                vec![Place::Tab(1, 1), Place::Tab(0, 2), Place::Loose],
            ]
        );
    }
    #[test]
    fn an_app_whose_windows_all_come_back_gets_no_second_start() {
        let t = Instant::now();
        let mut p = regrouping(&[&[("firefox", ""); 2]], &[], t);
        assert_eq!(p.restart("firefox", t), 0, "no window yet: no settle armed");
        mapped(&mut p, "firefox", shown(None, ""), t);
        assert!(p.settle("firefox", t));
        mapped(&mut p, "firefox", shown(None, ""), t);
        assert!(!p.settle("firefox", t));
        assert_eq!(p.restart("firefox", t + RESTART_SETTLE), 0);
    }
    #[test]
    fn an_app_that_brings_back_one_window_is_started_for_the_rest() {
        let t = Instant::now();
        let later = t + RESTART_SETTLE;
        let pending =
            || regrouping(&[&[("foot", ""), ("foot", ""), ("gimp", "")], &[("foot", "")]], &[], t);
        let mut p = pending();
        mapped(&mut p, "foot", shown(None, ""), t);
        assert!(p.settle("foot", t));
        assert!(!p.settle("foot", t), "one settle at a time");
        assert_eq!(p.restart("foot", later), 2, "one start per missing window");
        mapped(&mut p, "foot", shown(None, ""), later);
        assert!(!p.settle("foot", later), "three saved windows, three starts");
        assert_eq!(p.restart("foot", later + RESTART_SETTLE), 0);
        assert!(!p.settle("x", t), "an app restore did not start");
        mapped(&mut p, "gimp", shown(None, ""), t);
        assert!(!p.settle("gimp", t));
        let late = t + DESKTOP_WINDOW + Duration::from_secs(1);
        let mut p = pending();
        mapped(&mut p, "foot", shown(None, ""), t);
        assert!(p.settle("foot", t));
        assert_eq!(p.restart("foot", late), 0, "the login is no longer recent");
    }
    #[test]
    fn a_window_back_outside_the_group_leaves_a_start_for_each_tab() {
        let t = Instant::now();
        let mut p = regrouping(&[&[("ed", "a.txt"), ("ed", "b.txt")]], &[("ed", "notes.txt")], t);
        assert_eq!(claim(&mut p, "ed", "notes.txt", WindowId::next(), t), Claim::None);
        assert!(p.settle("ed", t));
        assert_eq!(p.restart("ed", t + RESTART_SETTLE), 2, "both tabs are missing");
    }
    /// Tabs "Alpha" and "Bravo" and a loose "Charlie" of one app.
    fn tt(t: Instant) -> Pending {
        regrouping(&[&[("ed", "Alpha"), ("ed", "Bravo")]], &[("ed", "Charlie")], t)
    }

    #[test]
    fn a_loose_window_the_first_start_left_out_gets_a_start() {
        let t = Instant::now();
        let later = t + RESTART_SETTLE;
        let mut p = tt(t);
        mapped(&mut p, "ed", shown(None, "Alpha"), t);
        assert!(p.settle("ed", t));
        mapped(&mut p, "ed", shown(None, "Bravo"), t);
        assert!(!p.settle("ed", t), "one settle at a time");
        assert_eq!(p.restart("ed", later), 1, "Charlie is missing");
        assert_eq!(p.restart("ed", later + RESTART_SETTLE), 0, "no window mapped: no settle");
        assert_eq!(claim(&mut p, "ed", "Charlie", WindowId::next(), later), Claim::None);
        assert!(!p.settle("ed", later), "all three are back");
        assert_eq!(p.restart("ed", later + RESTART_SETTLE), 0);
    }
    #[test]
    fn a_loose_window_back_under_another_title_counts_as_back() {
        let t = Instant::now();
        let mut p = tt(t);
        for (title, claimed) in [("Alpha", true), ("Bravo", true), ("Editor", false)] {
            let got = claim(&mut p, "ed", title, WindowId::next(), t);
            assert_eq!(got != Claim::None, claimed, "{title}");
            p.settle("ed", t);
        }
        assert_eq!(p.restart("ed", t + RESTART_SETTLE), 0);
        let mut p = tt(t);
        let [editor] = ids();
        claim(&mut p, "ed", "Editor", editor, t);
        assert!(p.settle("ed", t));
        mapped(&mut p, "ed", shown(None, "Bravo"), t);
        p.settle("ed", t);
        p.retitle("ed", mark("Charlie"), editor, t);
        assert_eq!(p.joining(editor), Claim::None);
        assert_eq!(p.restart("ed", t + RESTART_SETTLE), 1, "Alpha is missing");
    }
    #[test]
    fn a_start_whose_window_has_not_mapped_is_not_started_again() {
        let t = Instant::now();
        let mut p = regrouping(&[&[("lo", ""); 4]], &[], t);
        mapped(&mut p, "lo", shown(None, ""), t);
        assert!(p.settle("lo", t));
        mapped(&mut p, "lo", shown(None, ""), t);
        assert_eq!(p.restart("lo", t + RESTART_SETTLE), 2);
        assert_eq!(
            p.restart("lo", t + RESTART_SETTLE * 2),
            0,
            "the next settle waits for a window"
        );
        mapped(&mut p, "lo", shown(None, ""), t + RESTART_SETTLE * 3);
        assert!(p.settle("lo", t + RESTART_SETTLE * 3));
        assert_eq!(
            p.restart("lo", t + RESTART_SETTLE * 4),
            0,
            "one window missing, one start still in flight"
        );
    }
    #[test]
    fn windows_regroup_in_tab_order_as_they_come_back() {
        let t = Instant::now();
        let groups: [&[(&str, &str)]; 2] =
            [&[("a", ""), ("b", ""), ("c", "")], &[("b", ""), ("d", "")]];
        let mut p = regrouping(&groups, &[], t);
        (p.tabs[0], p.tabs[1]) = (tabs(1, 2), tabs(0, 0));
        let [a, b, c, other, last] = ids();
        assert_eq!(desk(&p, "c", None, "", false), Some(2));
        assert_eq!(desk(&p, "d", None, "", false), Some(0));
        assert_eq!(claim(&mut p, "x", "", other, t), Claim::None);
        assert_eq!(claim(&mut p, "c", "", c, t), Claim::First);
        assert_eq!(
            claim(&mut p, "a", "", a, t),
            Claim::Join { target: c, before: Some(c), show: None },
            "before the later tab; the shown one is not back yet"
        );
        assert_eq!(
            claim(&mut p, "b", "", b, t),
            Claim::Join { target: a, before: Some(c), show: Some(b) }
        );
        assert_eq!(desk(&p, "b", None, "", false), Some(0), "the next b is the second group's");
        assert_eq!(claim(&mut p, "b", "", last, t), Claim::First);
        assert_eq!(desk(&p, "a", None, "", false), None, "the first group is complete");
        assert_eq!(claim(&mut p, "a", "", other, t), Claim::None);
    }
    #[test]
    fn a_window_back_with_its_saved_title_takes_that_tab() {
        let t = Instant::now();
        let groups: [&[(&str, &str)]; 2] =
            [&[("ed", "a.txt"), ("ed", "b.txt")], &[("ed", "c.txt"), ("ed", "d.txt")]];
        let mut p = regrouping(&groups, &[], t);
        for (g, x) in [(0, 10), (1, 300)] {
            p.tabs[g].frame = Some(frame("DP-1", x, false));
        }
        let [a, b, c, d] = ids();
        let at = p.place("ed", &shown(None, "d.txt"), true, t).unwrap();
        assert_eq!((at.frame.map(|f| f.x), at.tabbed), (Some(300), true), "in its group's frame");
        assert_eq!(claim(&mut p, "ed", "d.txt", d, t), Claim::First);
        assert_eq!(
            claim(&mut p, "ed", "Editor", a, t),
            Claim::First,
            "an unknown title takes the first free tab"
        );
        assert_eq!(
            claim(&mut p, "ed", "c.txt", c, t),
            Claim::Join { target: d, before: Some(d), show: Some(c) },
            "c.txt joins d.txt, though the first group still has a free tab"
        );
        assert_eq!(
            claim(&mut p, "ed", "", b, t),
            Claim::Join { target: a, before: None, show: Some(a) }
        );
    }
    /// The windows [`Pending::moved`] names.
    fn moved(p: &mut Pending) -> Vec<WindowId> {
        p.moved().into_iter().map(|(w, _)| w).collect()
    }

    #[test]
    fn a_window_guessed_into_a_tab_moves_to_the_one_its_title_names() {
        let t = Instant::now();
        let mut p = regrouping(&[&[("ed", "a.txt"), ("ed", "b.txt"), ("ed", "c.txt")]], &[], t);
        let [c, a, b] = ids();
        assert_eq!(claim(&mut p, "ed", "Editor", c, t), Claim::First);
        assert!(matches!(claim(&mut p, "ed", "Editor", a, t), Claim::Join { .. }));
        p.retitle("ed", mark("c.txt"), c, t);
        assert_eq!(moved(&mut p), [c]);
        assert_eq!(p.joining(c), Claim::Join { target: a, before: None, show: None });
        p.retitle("ed", mark("a.txt"), a, t);
        assert_eq!(moved(&mut p), [a]);
        assert_eq!(p.joining(a), Claim::Join { target: c, before: Some(c), show: Some(a) });
        assert_eq!(
            claim(&mut p, "ed", "b.txt", b, t),
            Claim::Join { target: a, before: Some(c), show: Some(a) }
        );
        p.retitle("ed", mark("b.txt"), c, t);
        assert!(moved(&mut p).is_empty());
    }
    #[test]
    fn a_guess_settles_by_its_title_in_time_or_where_the_user_puts_it() {
        let t = Instant::now();
        let late = t + GUESS_SETTLE + Duration::from_secs(1);
        // In a tab group, whose windows the user moves together, and loose.
        for tabbed in [true, false] {
            let two: &[(&str, &str)] = &[("ed", "a.txt"), ("ed", "b.txt")];
            let mut p = if tabbed { regrouping(&[two], &[], t) } else { regrouping(&[], two, t) };
            let [one, two] = ids();
            for w in [one, two] {
                p.took(w, "ed", &shown(None, "Editor"), t);
            }
            p.retitle("ed", mark("a.txt"), one, t);
            p.retitle("ed", mark("b.txt"), one, t);
            p.retitle("ed", mark("a.txt"), two, late);
            p.retitle("ed", mark("x.txt"), two, t);
            assert!(moved(&mut p).is_empty(), "its own title, one too late, one nothing had");
            p.stays(two);
            p.took(WindowId::next(), "ed", &shown(None, "b.txt"), t);
            assert_eq!(moved(&mut p), if tabbed { vec![two] } else { vec![] });
        }
    }
    #[test]
    fn a_window_back_with_a_saved_title_takes_that_place_from_a_guess() {
        let t = Instant::now();
        let mut p = regrouping(&[&[("ed", "a.txt"), ("ed", "b.txt")]], &[], t);
        let [guess, a] = ids();
        assert_eq!(claim(&mut p, "ed", "Editor", guess, t), Claim::First);
        assert_eq!(
            claim(&mut p, "ed", "a.txt", a, t),
            Claim::Join { target: guess, before: Some(guess), show: Some(a) }
        );
        assert_eq!(moved(&mut p), [guess]);
        assert_eq!(
            p.joining(guess),
            Claim::Join { target: a, before: None, show: Some(a) },
            "the guess moves to the free tab"
        );
    }
    #[test]
    fn a_loose_windows_title_keeps_its_window_out_of_the_group() {
        let t = Instant::now();
        let pending =
            || regrouping(&[&[("ed", "a.txt"), ("ed", "b.txt")]], &[("ed", "notes.txt")], t);
        let [one, two] = ids();
        let mut p = pending();
        assert_eq!(desk(&p, "ed", None, "notes.txt", false), Some(5));
        assert_eq!(claim(&mut p, "ed", "notes.txt", one, t), Claim::None);
        assert_eq!(
            claim(&mut p, "ed", "notes.txt", two, t),
            Claim::First,
            "one loose window was saved"
        );
        let mut p = pending();
        claim(&mut p, "ed", "Editor", one, t);
        claim(&mut p, "ed", "Editor", two, t);
        p.retitle("ed", mark("notes.txt"), one, t);
        assert_eq!(p.moved(), [(one, Place::Tab(0, 0))]);
        assert_eq!(p.joining(one), Claim::None);
        assert_eq!(p.placed(one).map(|p| p.desktop), Some(5));
        assert_eq!(desk(&p, "ed", None, "Editor", false), Some(0), "its tab is free again");
    }
    #[test]
    fn a_closed_member_leaves_its_tab_empty_and_the_rest_still_join() {
        let t = Instant::now();
        let mut p = regrouping(&[&[("a", ""), ("b", ""), ("c", "")]], &[], t);
        let [a, b, c, again, more] = ids();
        assert_eq!(claim(&mut p, "a", "", a, t), Claim::First);
        p.forget(a);
        assert_eq!(claim(&mut p, "b", "", b, t), Claim::First);
        assert_eq!(claim(&mut p, "a", "", again, t), Claim::None);
        assert_eq!(
            claim(&mut p, "c", "", c, t),
            Claim::Join { target: b, before: None, show: None }
        );
        assert_eq!(claim(&mut p, "c", "", more, t), Claim::None, "the group is done");
    }

    #[test]
    fn a_window_of_a_snap_group_goes_back_to_its_zone_monitor_and_desktop() {
        let at = |title: &str, zone: usize| SavedWindow {
            mark: mark(title),
            place: Place::Zone(0, zone),
            ..window(None, 0)
        };
        let foot = SavedApp {
            windows: vec![at("left", 0), at("right", 1)],
            ..saved("foot", "foot.desktop", 0)
        };
        let t = Instant::now();
        let mut p = Pending::new(&[foot], &[], &[], &[snap(1)], t);
        let [right, left, other] = ids();
        let placed = p.place("foot", &shown(None, "right"), true, t).unwrap();
        assert_eq!((placed.desktop, placed.monitor), (1, Some(&snap(1).monitor)));
        let zone = |p: &mut Pending, title, w| {
            p.took(w, "foot", &shown(None, title), t);
            p.resnap(w).map(|r| (r.zone, r.with, r.guessed))
        };
        assert_eq!(zone(&mut p, "right", right), Some((1, vec![], false)));
        assert_eq!(zone(&mut p, "", left), Some((0, vec![right], true)));
        assert_eq!(zone(&mut p, "", other), None, "both zones are taken");
    }
    #[test]
    fn each_group_opens_in_its_own_frame() {
        let t = Instant::now();
        let groups: [&[(&str, &str)]; 3] =
            [&[("foot", ""); 2], &[("foot", ""); 2], &[("gimp", ""), ("foot", "")]];
        let mut p = regrouping(&groups, &[], t);
        let frames = [Some(frame("DP-1", 10, false)), Some(frame("HDMI-A-1", 300, true)), None];
        for (g, f) in p.tabs.iter_mut().zip(&frames) {
            g.frame = f.clone();
        }
        // The next foot opens in the next group's frame once the one before is full.
        for f in frames {
            let at = p.place("foot", &shown(None, ""), false, t).expect("a tab");
            assert_eq!(at.frame, f.as_ref());
            mapped(&mut p, "foot", shown(None, ""), t);
            mapped(&mut p, "foot", shown(None, ""), t);
        }
    }
    #[test]
    fn regrouping_ends_with_the_restore_window() {
        let t = Instant::now();
        let late = t + DESKTOP_WINDOW + Duration::from_secs(1);
        let mut p = regrouping(&[&[("a", ""), ("b", "")]], &[], t);
        let [a, b] = ids();
        assert_eq!(claim(&mut p, "a", "", a, t), Claim::First);
        assert_eq!(p.place("b", &shown(None, ""), true, late), None);
        assert_eq!(claim(&mut p, "b", "", b, late), Claim::None);
    }
    #[test]
    fn a_window_saved_with_its_title_and_without_a_rank_is_read() {
        #[derive(Deserialize)]
        struct Wrap {
            session: Vec<SavedApp>,
        }
        let old: Wrap = toml::from_str(
            "[[session]]\napp_id = \"foot\"\nentry = \"foot.desktop\"\n[[session.windows]]\ntitle = \"a\"\n",
        )
        .unwrap();
        let w = &old.session[0].windows[0];
        assert_eq!((w.task, w.active, w.mark), (0, false, TitleMark::default()));
    }

    /// The turn that arms a timer, then the one that finds `wait` passed.
    fn after(h: &mut crate::harness::Harness, wait: Duration) {
        h.dispatch();
        crate::harness::clock::advance(wait);
        h.dispatch();
    }

    #[test]
    fn the_running_sessions_list_is_saved_on_the_timer_once_restored_windows_are_back() {
        let mut h = crate::harness::Harness::new();
        assert!(h.state.config.session.restore, "restore is on by default");
        h.state.app_index = vec![app("foot", "foot", None)];
        h.output("TEST-1", 1024, 768);
        let (_c, _) = h.client("foot", 300, 200);
        let foot = saved("foot", "foot.desktop", 0);
        h.state.session.restoring = waiting(&[&foot], Instant::now());
        h.state.session.started = true;
        h.state.session.owe();
        after(&mut h, SAVE_EVERY);
        assert!(h.state.session.lists.apps.is_empty(), "nothing is saved while foot is awaited");

        mapped(&mut h.state.session.restoring, "foot", shown(None, ""), Instant::now());
        let queued = crate::state::QUEUED.with(|n| n.get());
        after(&mut h, SAVE_EVERY);
        after(&mut h, SAVE_EVERY);
        let ids: Vec<&str> =
            (h.state.session.lists.apps.iter()).map(|a| a.app_id.as_str()).collect();
        assert_eq!(ids, [foot.app_id.as_str()]);
        assert_eq!(
            crate::state::QUEUED.with(|n| n.get()),
            queued + 1,
            "one write, the unchanged ticks after it write nothing"
        );
    }

    #[test]
    fn the_save_timer_runs_only_while_restore_is_on() {
        let mut h = crate::harness::Harness::new();
        h.state.config.session.restore = false;
        restore(&mut h.state, &[]);
        settle(&mut h.state);
        assert!(h.state.session.save_timer.is_none(), "restore off arms nothing");
        h.state.config.session.restore = true;
        restore_changed(&mut h.state);
        settle(&mut h.state);
        assert!(h.state.session.save_timer.is_some(), "turned on, it arms");
        h.state.config.session.restore = false;
        let passes = h.state.session.passes;
        restore_changed(&mut h.state);
        assert!(h.state.session.save_timer.is_none(), "turned off, it stops");
        assert_eq!(h.state.session.passes, passes + 1, "turned off, the list is emptied at once");
    }

    #[test]
    fn an_idle_session_takes_no_pass_and_a_mapped_window_takes_one() {
        let mut h = crate::harness::Harness::new();
        h.state.app_index = vec![app("foot", "foot", None)];
        h.output("TEST-1", 1024, 768);
        restore(&mut h.state, &[]);
        after(&mut h, SAVE_EVERY);
        let passes = h.state.session.passes;
        after(&mut h, TITLES_EVERY);
        assert_eq!(h.state.session.passes, passes);
        assert!(h.state.session.save_timer.is_none());

        let (_c, _) = h.client("foot", 300, 200);
        after(&mut h, SAVE_EVERY);
        let ids: Vec<&str> =
            (h.state.session.lists.apps.iter()).map(|a| a.app_id.as_str()).collect();
        assert_eq!(ids, ["foot"]);
        let passes = h.state.session.passes;
        after(&mut h, TITLES_EVERY);
        assert_eq!(h.state.session.passes, passes, "idle again after the save");
    }

    #[test]
    fn a_changing_title_saves_the_list_seldom_and_a_repeated_one_not_at_all() {
        let mut h = crate::harness::Harness::new();
        h.state.app_index = vec![app("foot", "foot", None)];
        h.output("TEST-1", 1024, 768);
        restore(&mut h.state, &[]);
        let mut c = h.connect();
        let t = h.map_titled(&mut c, "foot", "one", (300, 200));
        h.map_titled(&mut c, "foot", "other", (300, 200));
        after(&mut h, SAVE_EVERY);
        let passes = h.state.session.passes;
        let title_to = |c: &crate::harness::TestClient, title: &str| {
            c.side.shells[t.shell].toplevel.set_title(title.into());
        };
        let saved = |h: &crate::harness::Harness, title: &str| {
            let s = &h.state.session;
            s.lists.apps[0].windows[0].mark == s.mark(title)
        };

        title_to(&c, "one");
        h.roundtrip(&mut c);
        h.dispatch();
        assert!(h.state.session.save_timer.is_none(), "the same title");

        for n in 0..5 {
            title_to(&c, &format!("spin {n}"));
            h.roundtrip(&mut c);
            after(&mut h, TITLES_EVERY / 10);
        }
        assert_eq!(h.state.session.passes, passes, "titles wait");
        assert!(saved(&h, "one"));
        after(&mut h, TITLES_EVERY);
        assert_eq!(h.state.session.passes, passes + 1, "then one pass");
        assert!(saved(&h, "spin 4"));

        title_to(&c, "last");
        h.roundtrip(&mut c);
        h.dispatch();
        h.state.session.owe();
        after(&mut h, SAVE_EVERY);
        assert!(saved(&h, "last"), "another change saves soon, titles too");
        after(&mut h, TITLES_EVERY);
        assert_eq!(h.state.session.passes, passes + 2, "and once");
    }

    #[test]
    fn a_restore_before_the_owed_app_index_waits_for_it_and_keeps_the_saved_list() {
        let mut h = crate::harness::Harness::new();
        h.state.apps_watch = crate::appindex::AppIndexWatch::new(true);
        h.state.session.lists.apps = vec![saved("foot", "foot.desktop", 0)];
        crate::spawn::record();
        restore(&mut h.state, &[]);
        assert!(crate::spawn::recorded().is_empty());
        assert!(!h.state.session.started, "the save timer takes nothing");
        end(&mut h.state);
        assert_eq!(h.state.session.lists.apps.len(), 1, "a log off keeps the list");
        crate::appindex::indexed(&mut h.state, vec![app("foot", "foot", None)]);
        assert_eq!(crate::spawn::recorded().len(), 1);
        assert!(h.state.session.started);
    }

    #[test]
    fn a_restore_held_past_the_bound_starts_nothing_and_a_log_off_saves_the_open_windows() {
        let mut h = crate::harness::Harness::new();
        h.state.apps_watch = crate::appindex::AppIndexWatch::new(true);
        h.output("TEST-1", 1024, 768);
        h.state.session.lists.apps = vec![saved("foot", "foot.desktop", 0)];
        crate::spawn::record();
        restore(&mut h.state, &[]);
        after(&mut h, RESTORE_HOLD);
        assert!(h.state.session.held.is_none(), "the hold ran out");
        assert!(h.state.session.started, "the save timer takes the session");
        end(&mut h.state);
        assert_eq!(
            h.state.session.lists.apps.len(),
            1,
            "before the app index lands, a log off keeps the list"
        );
        let apps = vec![app("foot", "foot", None), app("calc", "calc", None)];
        crate::appindex::indexed(&mut h.state, apps);
        assert!(crate::spawn::recorded().is_empty());
        let (_c, _) = h.client("calc", 300, 200);
        end(&mut h.state);
        let ids: Vec<&str> =
            (h.state.session.lists.apps.iter()).map(|a| a.app_id.as_str()).collect();
        assert_eq!(ids, ["calc"]);
    }

    #[test]
    fn a_restore_that_gave_up_keeps_the_saved_list_until_a_window_is_saved() {
        let mut h = crate::harness::Harness::new();
        h.state.apps_watch = crate::appindex::AppIndexWatch::new(true);
        h.output("TEST-1", 1024, 768);
        h.state.session.lists.apps = vec![saved("foot", "foot.desktop", 0)];
        crate::spawn::record();
        restore(&mut h.state, &[]);
        after(&mut h, RESTORE_HOLD);
        let apps = vec![app("foot", "foot", None), app("calc", "calc", None)];
        crate::appindex::indexed(&mut h.state, apps);
        after(&mut h, SAVE_EVERY);
        end(&mut h.state);
        let ids = |h: &crate::harness::Harness| -> Vec<String> {
            (h.state.session.lists.apps.iter()).map(|a| a.app_id.clone()).collect()
        };
        assert_eq!(ids(&h), ["foot"], "no window open keeps the last list");
        let (mut c, calc) = h.client("calc", 300, 200);
        end(&mut h.state);
        assert_eq!(ids(&h), ["calc"], "the window open then replaces it");
        c.destroy(calc);
        h.roundtrip(&mut c);
        end(&mut h.state);
        assert!(ids(&h).is_empty(), "once a window was saved, none open saves none");
    }

    #[test]
    fn a_late_restore_starts_only_the_saved_windows_not_already_open() {
        let mut h = crate::harness::Harness::new();
        h.state.apps_watch = crate::appindex::AppIndexWatch::new(true);
        h.output("TEST-1", 1024, 768);
        let ed = SavedApp {
            windows: vec![window(Some("/a"), 0), window(Some("/b"), 0)],
            ..saved("ed", "ed.desktop", 0)
        };
        h.state.session.lists.apps =
            vec![saved("foot", "foot.desktop", 0), saved("calc", "calc.desktop", 0), ed];
        crate::spawn::record();
        restore(&mut h.state, &[]);
        let (mut c, _) = h.client("foot", 300, 200);
        h.map_toplevel(&mut c, "ed", 300, 200);
        let apps = ["foot", "calc", "ed"].map(|a| app(a, a, None)).to_vec();
        crate::appindex::indexed(&mut h.state, apps);
        assert_eq!(crate::spawn::recorded(), ["calc", "ed"]);
        assert!(h.state.session.started);
    }

    #[test]
    fn a_restore_after_the_owed_app_index_landed_runs_at_once() {
        let mut h = crate::harness::Harness::new();
        h.state.apps_watch = crate::appindex::AppIndexWatch::new(true);
        h.state.session.lists.apps = vec![saved("foot", "foot.desktop", 0)];
        crate::spawn::record();
        crate::appindex::indexed(&mut h.state, vec![app("foot", "foot", None)]);
        assert!(crate::spawn::recorded().is_empty());
        restore(&mut h.state, &[]);
        assert_eq!(crate::spawn::recorded().len(), 1);
        assert!(h.state.session.started);
    }

    #[test]
    fn a_restored_app_with_a_working_folder_waits_for_a_start_thread() {
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.env.refuses_programs = true;
        let id = "reprise-test-restore-in-folder";
        h.state.app_index =
            vec![AppEntry { path: Some(std::env::temp_dir()), ..app(id, id, None) }];
        h.state.session.lists.apps = vec![saved(id, &format!("{id}.desktop"), 0)];
        h.state.fsjobs.hold(Queue::FolderStarts, true);
        restore_now(&mut h.state, &[]);
        assert_eq!(h.state.fsjobs.waiting(Queue::FolderStarts), 1);
        assert!(!crate::spawn::refused(id), "it was not started on the loop");
        h.state.fsjobs.hold(Queue::FolderStarts, false);
        h.until("the start", |_| crate::spawn::refused(id));
    }

    #[test]
    fn a_restore_that_never_finished_starts_nothing_at_the_next_start() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.app_index = vec![app("foot", "foot", None), app("calc", "calc", None)];
        h.state.session.lists.apps = vec![saved("foot", "foot.desktop", 0)];
        h.state.session.restore_unfinished = true;
        let queued = crate::state::QUEUED.with(|n| n.get());
        crate::spawn::record();
        restore(&mut h.state, &[]);
        assert!(!h.state.session.restoring.waiting(Instant::now()), "foot is not started");
        assert!(!h.state.session.restore_marked);
        assert_eq!(crate::state::QUEUED.with(|n| n.get()), queued, "the mark stays with the list");
        let ids = |h: &crate::harness::Harness| -> Vec<String> {
            (h.state.session.lists.apps.iter()).map(|a| a.app_id.clone()).collect()
        };
        save(&mut h.state);
        assert_eq!(ids(&h), ["foot"], "the list outlives an empty desktop");
        assert!(h.state.session.restore_unfinished);
        let (_, said) = crate::notifyview::last_own_text(&h.state).expect("the notice");
        assert_eq!(said, tr!("pow-not-opened-unfinished"));

        let (_c, _) = h.client("calc", 300, 200);
        save(&mut h.state);
        assert_eq!(ids(&h), ["calc"]);
        assert!(!h.state.session.restore_unfinished, "the list is new");
        let notice = crate::notifyview::last_own(&h.state);
        crate::notifyview::invoke(&mut h.state, notice, "open");
        assert_eq!(crate::spawn::recorded(), ["foot"]);
        assert_eq!(ids(&h), ["calc", "foot"], "and a log off now keeps both");
    }

    #[test]
    fn an_end_inside_the_restore_wait_keeps_the_programs_still_starting() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.app_index = vec![app("foot", "foot", None), app("calc", "calc", None)];
        let at = |place: Place, desktop: usize| SavedWindow { place, ..window(None, desktop) };
        h.state.session.lists.apps = vec![
            SavedApp { windows: vec![at(Place::Tab(0, 0), 0)], ..saved("foot", "foot.desktop", 0) },
            SavedApp {
                windows: vec![at(Place::Tab(0, 1), 1), at(Place::Zone(0, 1), 1)],
                ..saved("calc", "calc.desktop", 1)
            },
        ];
        h.state.session.lists.tabs = vec![tabs(0, 0)];
        h.state.session.lists.snaps = vec![snap(0)];
        crate::spawn::record();
        restore(&mut h.state, &[]);
        let kept = |h: &mut crate::harness::Harness| {
            end(&mut h.state);
            let s = &h.state.session.lists;
            let apps = s.apps.iter().map(|a| a.app_id.clone());
            (apps.collect::<Vec<_>>(), s.tabs.len(), s.snaps.len())
        };
        let (mut c, _) = h.client("foot", 300, 200);
        let (apps, tabs, snaps) = kept(&mut h);
        assert_eq!(apps, ["foot", "calc"], "calc has no window yet");
        assert_eq!((tabs, snaps), (1, 1), "nor have its groups");
        assert_eq!(h.state.session.lists.apps[1].windows[0].desktop, 1);
        let calc = h.map_toplevel(&mut c, "calc", 300, 200);
        c.destroy(calc);
        h.roundtrip(&mut c);
        assert_eq!(
            kept(&mut h),
            (vec!["foot".to_string()], 0, 0),
            "once every start landed, only what is open"
        );
    }

    #[test]
    fn the_restore_mark_clears_once_the_restored_windows_are_back() {
        let mut h = crate::harness::Harness::new();
        let foot = saved("foot", "foot.desktop", 0);
        h.state.session.restoring = waiting(&[&foot], Instant::now());
        h.state.session.restore_marked = true;
        h.state.session.started = true;
        h.state.session.owe();
        after(&mut h, SAVE_EVERY);
        assert!(h.state.session.restore_marked, "kept while foot is awaited");
        mapped(&mut h.state.session.restoring, "foot", shown(None, ""), Instant::now());
        after(&mut h, SAVE_EVERY);
        assert!(!h.state.session.restore_marked);
    }

    #[test]
    fn an_end_inside_the_restore_wait_clears_the_mark() {
        let mut h = crate::harness::Harness::new();
        let foot = saved("foot", "foot.desktop", 0);
        h.state.session.restoring = waiting(&[&foot], Instant::now());
        h.state.session.restore_marked = true;
        let queued = crate::state::QUEUED.with(|n| n.get());
        end(&mut h.state);
        assert!(!h.state.session.restore_marked);
        assert!(
            crate::state::QUEUED.with(|n| n.get()) > queued,
            "session_restoring is written false before the flush"
        );
    }

    /// A harness with foot and calc mapped and saved, writing its state file to `name`.
    fn two_saved(
        name: &str,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        crate::harness::Toplevel,
        crate::harness::Toplevel,
    ) {
        crate::state::OWN_PATH.set(Some(crate::harness::scratch().join(name)));
        let mut h = crate::harness::Harness::new();
        h.state.app_index = vec![app("foot", "foot", None), app("calc", "calc", None)];
        h.output("TEST-1", 1024, 768);
        restore(&mut h.state, &[]);
        let (mut c, foot) = h.client("foot", 300, 200);
        let calc = h.map_toplevel(&mut c, "calc", 300, 200);
        after(&mut h, SAVE_EVERY);
        assert_eq!(saved_ids(), ["foot", "calc"]);
        (h, c, foot, calc)
    }

    /// The app ids of the session list in the state file, once its writes so far are done.
    fn saved_ids() -> Vec<String> {
        crate::state::flush();
        let saved = crate::state::load_from(&crate::state::path()).session;
        saved.into_iter().map(|a| a.app_id).collect()
    }

    #[test]
    fn a_signal_end_right_after_a_window_closes_saves_the_windows_open_as_it_comes() {
        let (mut h, mut c, foot, calc) = two_saved("signal-end.toml");
        c.destroy(calc);
        h.roundtrip(&mut c);
        crate::sessionend::quit(&mut h.state);
        assert_eq!(saved_ids(), ["foot"], "calc closed before the signal");
        c.destroy(foot);
        h.roundtrip(&mut c);
        h.until("the fade", |s| s.session_fade.darkens());
        after(&mut h, SAVE_EVERY);
        assert_eq!(saved_ids(), ["foot"]);
    }

    #[test]
    fn a_window_closing_while_a_signal_waits_for_the_loop_stays_in_the_list() {
        let (mut h, mut c, _foot, calc) = two_saved("signal-waits.toml");
        // SAFETY: SIGTERM is blocked on this thread before it is raised there, then taken and the
        // old mask put back; the sets are initialised before use.
        let (set, old) = unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGTERM);
            let mut old: libc::sigset_t = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut old);
            libc::raise(libc::SIGTERM);
            (set, old)
        };
        c.destroy(calc);
        h.roundtrip(&mut c);
        // SAFETY: as above.
        let taken = unsafe {
            let zero = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            let taken = libc::sigtimedwait(&set, std::ptr::null_mut(), &zero);
            libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
            taken
        };
        assert_eq!(taken, libc::SIGTERM);
        crate::sessionend::quit(&mut h.state);
        assert_eq!(saved_ids(), ["foot", "calc"]);
    }
}
