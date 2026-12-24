//! Session restore: the apps open when the session ends start again at the
//! next login or the restart after a crash (`crash`), each from its desktop entry: once per
//! window that named an argument through `reprise_reopen_v1`, with that argument, and once
//! plainly for all those naming none, so an app that brings back its own windows does the rest
//! and one that doesn't comes back with one. `MAX_STARTS` per app and `MAX_RESTORE_STARTS` in all
//! bound every start. Each window that comes back takes one of its app's saved windows
//! ([`Pending`]) and opens on that window's virtual desktop, in its frame, maximized when it was.
//!
//! The list is taken when Log Off, Turn Off or Restart starts, before the
//! windows are asked to close (`sessionend`), as a signal or a lost GPU ends the session
//! (`sessionend::quit`), or as a window leaves while that signal still waits for the loop, before
//! the programs the same signal reaches close their windows, and `SAVE_EVERY` after a change
//! (`TITLES_EVERY` when only titles changed) while the session runs, so a crash leaves a fresh one. It lives in the state file.
//!
//! Tab groups come back too: each saved group's windows, matched by app id
//! (and title, when a window maps with the one it had) as they map, join in their old tab order on the group's desktop and in
//! the group's own frame, and the tab that showed shows again once its
//! window is back. A window that took a slot by map order alone moves to the
//! slot saved with the title it takes in `GUESS_SETTLE`, or out of the
//! group when that title was one of its app's windows outside any group.
//! `RESTART_SETTLE` after a window of a restored app in a tab or snap group maps, it starts
//! again plainly for each empty slot or missing outside window no start in flight will fill.
//! Snap groups come back as well (`sessionsnap`).
//! Each window back takes its task button's saved rank among those already back, those its app's
//! own autostart brings back included, and the window active at the end comes back active
//! ([`took_back`]).
//! A start whose last restore never finished (`session_restoring` still set) restores nothing, so
//! an app that brings Reprise down is not started into it again; a notice offers to open them
//! ([`offer_skipped`]).
//! A restore waiting for the app index's first scan or the state file (`startread`) runs when
//! both landed, less the windows already open; past `RESTORE_HOLD` it starts nothing, and the
//! running session's list is taken instead.

use crate::compositor::State;
use crate::sessionsnap::{PendingSnaps, SavedSnap};
use crate::window::WindowId;
use crate::windowrules::Remembered;
use reprisefs::apps::AppEntry;
use reprisefs::autostart::Entry;
use reprisekit::tr;
use serde::{Deserialize, Serialize};
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use std::time::{Duration, Instant};

/// How long after login a restored app's first window still goes to its old
/// desktop; a later window is taken to have been started by hand.
pub(crate) const DESKTOP_WINDOW: Duration = Duration::from_secs(120);

/// How long after a window of a restored app in a tab or snap group maps its other saved
/// windows have to come back before it is started again for them.
pub const RESTART_SETTLE: Duration = Duration::from_secs(4);

/// How long after a window takes a tab slot by map order alone a title it
/// takes can still move it.
const GUESS_SETTLE: Duration = Duration::from_secs(10);

/// How long a restore waits for the app index's first scan: about a login's length, after which
/// the user is working and the last session's apps would start unasked.
pub const RESTORE_HOLD: Duration = if cfg!(test) {
    Duration::from_secs(1)
} else {
    Duration::from_secs(60)
};

/// How long after a change (`Session::owe`) the running session's list is taken again, written
/// only when it differs.
pub const SAVE_EVERY: Duration = if cfg!(test) {
    Duration::from_millis(20)
} else {
    Duration::from_secs(5)
};

/// How long after a new title the list is taken again when nothing else changed: a spinner or an
/// elapsed time in a title would else have the state file written every `SAVE_EVERY`.
const TITLES_EVERY: Duration = if cfg!(test) {
    Duration::from_millis(200)
} else {
    Duration::from_secs(60)
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedApp {
    /// Its windows' app_id (for X11, the class).
    pub app_id: String,
    /// The id of the desktop entry that starts it.
    pub entry: String,
    /// The virtual desktop its newest window was on, from 0: where its window goes back when
    /// `windows` is empty, as in a file an older session wrote.
    #[serde(default)]
    pub desktop: usize,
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
    /// What it named through `reprise_reopen_v1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reopen: Option<String>,
    /// Of its title.
    #[serde(default, skip_serializing_if = "TitleMark::is_empty")]
    pub mark: TitleMark,
    /// The virtual desktop it was on, from 0.
    #[serde(default)]
    pub desktop: usize,
    /// Its frame on the output it was on, and whether it was maximized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Remembered>,
    /// It was in a tab group, which is saved with its own place.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tabbed: bool,
    /// It was in a snap group, which is saved with its zones.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub snapped: bool,
    /// Its task button's rank in the row among the saved windows, from 0.
    #[serde(default)]
    pub task: usize,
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

    /// Whether it has a window naming no argument, or, as an older session's entry, none.
    fn plain(&self) -> bool {
        self.windows.is_empty() || self.windows.iter().any(|w| w.reopen.is_none())
    }

    /// Its windows, or for an older session's entry that kept none, one on `desktop`.
    fn saved_windows(&self) -> Vec<SavedWindow> {
        match self.windows.is_empty() {
            true => vec![SavedWindow {
                desktop: self.desktop,
                ..SavedWindow::default()
            }],
            false => self.windows.clone(),
        }
    }

    /// The title marks of its windows outside the tab groups.
    pub fn loose(&self) -> impl Iterator<Item = TitleMark> {
        (self.windows.iter()).filter(|w| !w.tabbed).map(|w| w.mark)
    }
}

fn excluded(exclude: &[String], app_id: &str) -> bool {
    exclude.iter().any(|g| crate::windowrules::glob(g, app_id))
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
    let unit = path
        .rsplit('/')
        .find(|p| p.ends_with(".service") || p.ends_with(".scope"));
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
    (
        TEST_RESTORED_DEMO_PID,
        r"app-reprise-gtk3\x2ddemo-s2x1ax2x0.scope",
    ),
];

/// The apps to save from the `open` windows, as (app_id, window) oldest first: one per app, in
/// the order its first window came, with its windows and its newest window's desktop. Apps
/// without an entry in `apps`, and excluded ones, are left out. A window past an app's first
/// `MAX_STARTS - 1` naming an argument counts as naming none. Only an app with two or more
/// windows keeps their titles' marks, which tell them apart.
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
                let Some(e) = reprisefs::apps::AppId::new(app_id)
                    .and_then(|a| reprisefs::apps::entry_for_app_id(apps, &a, |_| true))
                else {
                    continue;
                };
                saved.push(SavedApp {
                    app_id: app_id.clone(),
                    entry: e.id.to_string(),
                    desktop: w.desktop,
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
        s.desktop = w.desktop;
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

/// A tab group the session ended with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTabs {
    /// Its windows' app ids, in tab order.
    pub apps: Vec<String>,
    /// Its windows' title marks, in tab order.
    #[serde(default)]
    pub marks: Vec<TitleMark>,
    /// The index in `apps` of the tab that showed.
    pub shown: usize,
    /// The virtual desktop the group was on, from 0.
    pub desktop: usize,
    /// The group's frame, on the output it was on.
    #[serde(default)]
    pub frame: Option<Remembered>,
}

/// The tab groups to save from `groups`: windows of apps not in `saved`
/// (an empty app id for a window not saved) are left out, and so is a group
/// left with fewer than two.
pub fn pick_tabs(groups: &[SavedTabs], saved: &[SavedApp]) -> Vec<SavedTabs> {
    groups
        .iter()
        .filter_map(|g| {
            let apps = &g.apps;
            let keep = |a: &String| saved.iter().any(|s| s.app_id == *a);
            let kept: Vec<String> = apps.iter().filter(|a| keep(a)).cloned().collect();
            let marks = apps.iter().zip(&g.marks);
            let marks = marks.filter(|(a, _)| keep(a)).map(|(_, m)| *m);
            let shown = apps
                .get(g.shown)
                .filter(|a| keep(a))
                .map_or(0, |_| apps[..g.shown].iter().filter(|a| keep(a)).count());
            (kept.len() >= 2).then(|| SavedTabs {
                apps: kept,
                marks: marks.collect(),
                shown,
                ..g.clone()
            })
        })
        .collect()
}

/// The program an `Exec` line runs, without its directory; None for one of
/// [`reprisefs::apps::LAUNCHERS`].
pub(crate) fn program(exec: &str) -> Option<String> {
    let argv = reprisefs::apps::exec_argv(exec);
    let first = argv.first()?;
    let name = first.rsplit('/').next().unwrap_or(first);
    (!reprisefs::apps::LAUNCHERS.contains(&name)).then(|| name.to_string())
}

/// The saved apps to start, each with its entry: those still installed and
/// not excluded now. An app autostart has just started, by the same entry
/// or program, is not started twice.
pub fn to_start<'a>(
    saved: &'a [SavedApp],
    apps: &'a [AppEntry],
    exclude: &[String],
    autostarted: &[Entry],
) -> Vec<(&'a SavedApp, &'a AppEntry)> {
    installed(saved, apps, exclude)
        .filter(|(_, e)| !autostarted_by(e, autostarted))
        .collect()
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

/// Whether autostart, which started `autostarted`, started entry `e`, by the same entry or
/// program.
fn autostarted_by(e: &AppEntry, autostarted: &[Entry]) -> bool {
    let prog = program(&e.exec_line);
    let app = e.id.app_id();
    (autostarted.iter())
        .any(|a| app == a.id.as_str() || (prog.is_some() && program(&a.exec) == prog))
}

/// The saved windows the restored apps' windows go back to, while the login is recent.
///
/// A window takes its app's first saved window not yet back that named its argument; failing
/// that, one that named none, ranked by: saved with its title, in the same tab or snap group as
/// the window goes into, maximized as its client asked, saved without a title (so a titled one
/// stays for its window), then in order. It opens on that window's desktop, in its frame. One
/// naming an argument no saved window has, as a folder gone by login that opens Home does, is
/// a stray: it takes none, and goes to the desktop of its app's first saved window not back when
/// it is the app's first window and some start is still out. Once every start of an app is back,
/// only a window mapping within `RESTART_SETTLE` of the app's last one takes a saved window, so
/// one opened by hand later opens as a new window.
///
/// A window whose own app id has no saved window left, and whose client runs in an app scope of
/// a restored app's entry, counts as that app's when its own app id names that entry or none
/// ([`Pending::app_of`]): a program saved under its X11 class can come back natively under
/// another id.
///
/// The saved windows of apps autostart brought back, which the restore did not start, take back
/// only their task button's rank and activity ([`Pending::own_mapped`]), by argument, then title,
/// then in order.
#[derive(Debug, Default)]
pub struct Pending {
    windows: Vec<Awaited>,
    own: Vec<Awaited>,
    /// Each restored app's id, with the app id of the entry it starts from, which names the app
    /// scopes its starts run in.
    launched: Vec<(String, reprisefs::apps::AppId)>,
    /// The app id of each stray mapped: a start that brought back no window of its own.
    strays: Vec<String>,
    /// The app id of each plain restart (`settle_restart`).
    restarts: Vec<String>,
    /// When each app's last restored window mapped.
    last_map: Vec<(String, Instant)>,
    until: Option<Instant>,
}

#[derive(Debug)]
struct Awaited {
    app: String,
    saved: SavedWindow,
    back: bool,
    window: Option<WindowId>,
    /// When `window` took it by order alone, while its title may still move it.
    guessed: Option<Instant>,
    /// Where `window` stood once it mapped or a title moved it: elsewhere, the user moved it.
    put: Option<Standing>,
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
    /// It goes into a saved tab group.
    pub tabbed: bool,
    /// It goes into a saved snap group's zone.
    pub snapped: bool,
    /// Its client asked to open maximized.
    pub maximized: bool,
}

/// What a window back from the last session takes back besides its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Back {
    /// [`SavedWindow::task`].
    pub task: usize,
    pub active: bool,
}

impl Back {
    fn of(s: &SavedWindow) -> Back {
        Back {
            task: s.task,
            active: s.active,
        }
    }
}

/// Where a restored window opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed<'a> {
    pub desktop: usize,
    pub frame: Option<&'a Remembered>,
    /// Matched by argument or title, so its saved state holds over its client's ask.
    pub sure: bool,
}

impl Pending {
    /// `apps` are those the restore started, `own` those autostart brought back.
    pub fn new(apps: &[&SavedApp], own: &[&SavedApp], now: Instant) -> Pending {
        let awaited = |apps: &[&SavedApp]| -> Vec<Awaited> {
            let windows = apps.iter().flat_map(|a| {
                (a.saved_windows().into_iter()).map(|saved| Awaited {
                    app: a.app_id.clone(),
                    saved,
                    back: false,
                    window: None,
                    guessed: None,
                    put: None,
                })
            });
            windows.collect()
        };
        let launched = apps.iter().filter_map(|a| {
            let entry = a.entry.parse::<reprisefs::apps::DesktopId>().ok()?;
            Some((a.app_id.clone(), entry.app_id()))
        });
        Pending {
            windows: awaited(apps),
            own: awaited(own),
            launched: launched.collect(),
            until: Some(now + DESKTOP_WINDOW),
            ..Pending::default()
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
        if !self.open(now) || self.launched.is_empty() || self.free(app_id).next().is_some() {
            return app_id;
        }
        let cgroup = cgroup();
        let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"));
        let unit = path.and_then(|p| p.rsplit('/').find(|u| u.ends_with(".scope")));
        let Some(unit) = unit else {
            return app_id;
        };
        (self.launched.iter())
            .filter(|(_, entry)| reprisefs::scope::is_app_scope(unit, entry) && names(entry))
            .find(|(app, _)| self.free(app).next().is_some())
            .map_or(app_id, |(app, _)| app.as_str())
    }

    fn free<'a>(
        &'a self,
        app_id: &'a str,
    ) -> impl Iterator<Item = (usize, &'a SavedWindow)> + Clone {
        (self.windows.iter().enumerate())
            .filter(move |(_, w)| !w.back && w.app == app_id)
            .map(|(i, w)| (i, &w.saved))
    }

    /// The saved window a window of `app_id` showing `w` takes at `now`, and whether by its
    /// argument or title.
    fn taken(&self, app_id: &str, w: &Shown, now: Instant) -> Option<(usize, bool)> {
        let recent = (self.last_map.iter()).any(|(a, t)| a == app_id && now <= *t + RESTART_SETTLE);
        if self.landed(app_id) && !recent {
            return None;
        }
        let free = self.free(app_id);
        if let Some(r) = w.reopen
            && let Some((i, _)) = free.clone().find(|(_, s)| s.reopen.as_deref() == Some(r))
        {
            return Some((i, true));
        }
        let titled = |s: &SavedWindow| !w.mark.is_empty() && s.mark == w.mark;
        let alike = |s: &SavedWindow| (s.tabbed, s.snapped) == (w.tabbed, w.snapped);
        let maximized = |s: &SavedWindow| s.frame.as_ref().is_some_and(|f| f.maximized);
        (free.filter(|(_, s)| s.reopen.is_none()))
            .min_by_key(|&(i, s)| {
                let fits = maximized(s) == w.maximized;
                (!titled(s), !alike(s), !fits, !s.mark.is_empty(), i)
            })
            .map(|(i, s)| (i, titled(s)))
    }

    /// Whether every start of `app_id` has brought back a window or a stray: one per saved
    /// window naming an argument, one for those naming none and one per plain restart.
    fn landed(&self, app_id: &str) -> bool {
        let mine = self.windows.iter().filter(|w| w.app == app_id);
        let (named, plain) = mine.partition::<Vec<_>, _>(|w| w.saved.reopen.is_some());
        let restarts = self.restarts.iter().filter(|a| *a == app_id).count();
        let plain_starts = usize::from(!plain.is_empty()) + restarts;
        let plain_back = plain.iter().filter(|w| w.back).count().min(plain_starts);
        let back = named.iter().filter(|w| w.back).count() + plain_back;
        let strays = self.strays.iter().filter(|a| *a == app_id).count();
        back + strays >= named.len() + plain_starts
    }

    /// Where the next window of `app_id` showing `w` goes while the login is recent: the
    /// desktop of the saved window it takes, with that window's frame; or for the app's `first`
    /// window, a stray, its first saved window's desktop not yet back.
    pub fn place(&self, app_id: &str, w: &Shown, first: bool, now: Instant) -> Option<Placed<'_>> {
        if !self.open(now) {
            return None;
        }
        if let Some((i, sure)) = self.taken(app_id, w, now) {
            let s = &self.windows[i].saved;
            return Some(Placed {
                desktop: s.desktop,
                frame: s.frame.as_ref(),
                sure,
            });
        }
        if !first || self.landed(app_id) {
            return None;
        }
        (self.free(app_id).next()).map(|(_, s)| Placed {
            desktop: s.desktop,
            frame: None,
            sure: false,
        })
    }

    #[cfg(test)]
    pub fn mapped(&mut self, app_id: &str, w: &Shown, now: Instant) -> Option<Back> {
        self.took(None, app_id, w, now)
    }

    /// Window `id` of `app_id` showing `w` has mapped at `now`: it takes its saved window, or it is
    /// a stray. Returns what the saved window it took had besides its place.
    pub fn took(
        &mut self,
        id: Option<WindowId>,
        app_id: &str,
        w: &Shown,
        now: Instant,
    ) -> Option<Back> {
        let taken = self.taken(app_id, w, now);
        match taken {
            Some((i, sure)) => {
                let a = &mut self.windows[i];
                (a.back, a.window) = (true, id);
                a.guessed = (!sure).then_some(now);
            }
            None if self.free(app_id).next().is_some() && !self.landed(app_id) => {
                self.strays.push(app_id.to_string())
            }
            None => return None,
        }
        self.last_map.retain(|(a, _)| a != app_id);
        self.last_map.push((app_id.to_string(), now));
        taken.map(|(i, _)| Back::of(&self.windows[i].saved))
    }

    /// The windows back by a guess a title may still move, and where each was put.
    pub fn guessed(&self) -> impl Iterator<Item = (WindowId, Option<Standing>)> {
        (self.windows.iter())
            .filter(|a| a.guessed.is_some())
            .filter_map(|a| Some((a.window?, a.put)))
    }

    /// Whether `w` is back by a guess still settling.
    fn unsure(&self, w: WindowId, now: Instant) -> bool {
        (self.windows.iter()).any(|a| a.window == Some(w) && settling(a.guessed, now))
    }

    /// `w` stands at `at`, where the restore put it.
    pub fn put(&mut self, w: WindowId, at: Standing) {
        if let Some(a) = self.windows.iter_mut().find(|a| a.window == Some(w)) {
            a.put = Some(at);
        }
    }

    /// `w` stays with the saved window it took.
    pub fn stays(&mut self, w: WindowId) {
        for a in self.windows.iter_mut().filter(|a| a.window == Some(w)) {
            a.guessed = None;
        }
    }

    /// The windows to place again ([`Pending::placed`]): `w` trades saved windows with the one
    /// whose title it has now, when that one is still out or a guess too.
    pub fn retitle(
        &mut self,
        app_id: &str,
        mark: TitleMark,
        w: WindowId,
        now: Instant,
    ) -> Vec<WindowId> {
        let mine = |a: &Awaited| a.window == Some(w) && settling(a.guessed, now);
        let Some(i) = self.windows.iter().position(mine) else {
            return Vec::new();
        };
        if mark.is_empty() {
            return Vec::new();
        }
        if self.windows[i].saved.mark == mark {
            self.windows[i].guessed = None;
            return Vec::new();
        }
        let named = |a: &Awaited| {
            let free = !a.back || settling(a.guessed, now);
            a.app == app_id && a.saved.reopen.is_none() && a.saved.mark == mark && free
        };
        let Some(j) = self.windows.iter().position(named) else {
            return Vec::new();
        };
        let mine = std::mem::take(&mut self.windows[i].saved);
        let theirs = std::mem::replace(&mut self.windows[j].saved, mine);
        self.windows[i].saved = theirs;
        self.windows[i].guessed = None;
        [i, j]
            .iter()
            .filter_map(|&k| self.windows[k].window)
            .collect()
    }

    /// The saved window that `w` came back as.
    pub fn placed(&self, w: WindowId) -> Option<&SavedWindow> {
        let mine = |a: &&Awaited| a.window == Some(w);
        self.windows.iter().find(mine).map(|a| &a.saved)
    }

    /// A window of `app_id` showing `w`, which autostart brought back, has mapped for the first
    /// time at `now`: what the saved window it takes had besides its place.
    pub fn own_mapped(&mut self, app_id: &str, w: &Shown, now: Instant) -> Option<Back> {
        if !self.open(now) {
            return None;
        }
        let named = |s: &SavedWindow| w.reopen.is_some() && s.reopen.as_deref() == w.reopen;
        let titled = |s: &SavedWindow| !w.mark.is_empty() && s.mark == w.mark;
        let u = (self.own.iter_mut())
            .filter(|u| !u.back && u.app == app_id)
            .min_by_key(|u| (!named(&u.saved), !titled(&u.saved)))?;
        u.back = true;
        Some(Back::of(&u.saved))
    }

    /// The saved windows not back yet of the apps with a start still awaited, with their app ids.
    pub fn out(&self) -> impl Iterator<Item = (&str, &SavedWindow)> {
        (self.windows.iter())
            .filter(|w| !w.back && !self.landed(&w.app))
            .map(|w| (w.app.as_str(), &w.saved))
    }

    /// `app_id` has started again plainly `n` times for its missing windows.
    pub fn restarted(&mut self, app_id: &str, n: usize) {
        self.restarts
            .extend(std::iter::repeat_n(app_id.to_string(), n));
    }

    /// Whether a start of a restored app is still awaited at `now`.
    pub fn waiting(&self, now: Instant) -> bool {
        self.open(now) && self.windows.iter().any(|w| !self.landed(&w.app))
    }
}

/// What a mapped window does about the saved tab groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Claim<T> {
    /// It fills no saved group's slot.
    None,
    /// It is the first of its group back: it stands alone for now.
    First,
    /// It joins `target`'s group in front of `before` (at the end when
    /// None); `show` is the tab to show then, when it is back.
    Join {
        target: T,
        before: Option<T>,
        show: Option<T>,
    },
}

#[derive(Debug)]
struct Slot<T> {
    /// The app id it waits for; empty once its window closed.
    app: String,
    /// Of the saved title.
    mark: TitleMark,
    window: Option<T>,
    /// When `window` took it by map order alone, while its title may still move it.
    guessed: Option<Instant>,
}

#[derive(Debug)]
struct Regroup<T> {
    slots: Vec<Slot<T>>,
    shown: usize,
    desktop: usize,
    frame: Option<Remembered>,
}

/// The saved tab groups waiting for their windows, while the login is recent.
#[derive(Debug)]
pub struct PendingTabs<T> {
    groups: Vec<Regroup<T>>,
    /// Restored apps' windows outside any group, as (app id, title mark).
    loose: Vec<(String, TitleMark)>,
    /// Windows a claim or retitle moved besides its own, for `moved`.
    bumped: Vec<T>,
    until: Option<Instant>,
    restarts: Vec<Restart>,
    /// Restarts left within `MAX_RESTORE_STARTS`, all apps together.
    budget: usize,
}

/// A restored app in a tab or snap group that may start again for its empty tab slots and
/// missing loose windows.
#[derive(Debug)]
struct Restart {
    app: String,
    /// Starts left within the cap of one per saved window and `MAX_STARTS`, the first ones
    /// included.
    left: usize,
    /// Its saved loose windows not back yet.
    loose: usize,
    /// Starts whose window has not mapped yet.
    in_flight: usize,
    armed: bool,
}

impl<T> Default for PendingTabs<T> {
    fn default() -> Self {
        PendingTabs {
            groups: Vec::new(),
            loose: Vec::new(),
            bumped: Vec::new(),
            until: None,
            restarts: Vec::new(),
            budget: 0,
        }
    }
}

impl<T: Copy + Eq> PendingTabs<T> {
    pub fn new(tabs: &[SavedTabs], apps: &[SavedApp], now: Instant) -> PendingTabs<T> {
        let slot = |(i, a): (usize, &String), t: &SavedTabs| Slot {
            app: a.clone(),
            mark: t.marks.get(i).copied().unwrap_or_default(),
            window: None,
            guessed: None,
        };
        let loose = (apps.iter()).flat_map(|a| a.loose().map(|m| (a.app_id.clone(), m)));
        PendingTabs {
            groups: tabs
                .iter()
                .map(|t| Regroup {
                    slots: t.apps.iter().enumerate().map(|a| slot(a, t)).collect(),
                    shown: t.shown,
                    desktop: t.desktop,
                    frame: t.frame.clone(),
                })
                .collect(),
            loose: loose.collect(),
            bumped: Vec::new(),
            until: Some(now + DESKTOP_WINDOW),
            restarts: Vec::new(),
            budget: MAX_RESTORE_STARTS,
        }
    }

    /// Restore has started `app_id`, an app in a tab or snap group, `starts` times: it may
    /// start again for empty slots and missing loose windows, at most once per window it had
    /// and `MAX_STARTS` times, those first starts included.
    pub fn started(&mut self, app_id: &str, starts: usize) {
        let loose = self.loose.iter().filter(|(a, _)| a == app_id).count();
        let windows = (self.free_slots(app_id) + loose).min(MAX_STARTS);
        if windows > starts {
            self.restarts.push(Restart {
                app: app_id.to_string(),
                left: windows - starts,
                loose,
                in_flight: starts,
                armed: false,
            });
        }
    }

    fn free_slots(&self, app_id: &str) -> usize {
        let slots = self.groups.iter().flat_map(|r| &r.slots);
        slots
            .filter(|s| s.window.is_none() && s.app == app_id)
            .count()
    }

    /// `app_id`'s windows still missing: its empty slots and loose windows not back.
    fn missing(&self, app_id: &str) -> usize {
        let loose = self.restarts.iter().find(|r| r.app == app_id);
        self.free_slots(app_id) + loose.map_or(0, |r| r.loose)
    }

    /// A window of `app_id` came back outside every group.
    fn loose_back(&mut self, app_id: &str) {
        if let Some(r) = self.restarts.iter_mut().find(|r| r.app == app_id) {
            r.loose = r.loose.saturating_sub(1);
        }
    }

    /// A window of `app_id` has mapped (after its `claim`), landing one of
    /// its starts: whether to arm the `RESTART_SETTLE` timer that ends in
    /// `restart`.
    pub fn settle(&mut self, app_id: &str, now: Instant) -> bool {
        let (open, missing) = (self.open(now), self.missing(app_id));
        let Some(i) = self.restarts.iter().position(|r| r.app == app_id) else {
            return false;
        };
        if !open || missing == 0 {
            self.restarts.remove(i);
            return false;
        }
        let r = &mut self.restarts[i];
        r.in_flight = r.in_flight.saturating_sub(1);
        !std::mem::replace(&mut r.armed, true)
    }

    /// `app_id`'s settle has ended: how many more times to start it, one per
    /// missing window no start in flight will fill, within its cap. The next
    /// settle waits for its next window.
    pub fn restart(&mut self, app_id: &str, now: Instant) -> usize {
        let (open, missing) = (self.open(now), self.missing(app_id));
        let Some(i) = self
            .restarts
            .iter()
            .position(|r| r.armed && r.app == app_id)
        else {
            return 0;
        };
        let r = &mut self.restarts[i];
        r.armed = false;
        let n = if open {
            (missing.saturating_sub(r.in_flight).min(r.left)).min(self.budget)
        } else {
            0
        };
        self.budget -= n;
        r.left -= n;
        r.in_flight += n;
        if !open || r.left == 0 {
            self.restarts.remove(i);
        }
        n
    }

    fn open(&self, now: Instant) -> bool {
        self.until.is_some_and(|u| now <= u)
    }

    /// Whether the next window of `app_id` with title mark `mark` goes into a saved tab group at
    /// `now`.
    pub fn slotted(&self, app_id: &str, mark: TitleMark, now: Instant) -> bool {
        self.open(now) && self.slot_for(app_id, mark, now).is_some()
    }

    /// The group and slot the next window of `app_id` with title mark `mark` takes
    /// at `now`: one saved with that title, free or held by a guess; else,
    /// unless the title is one of the app's loose windows', its first free one.
    fn slot_for(&self, app_id: &str, mark: TitleMark, now: Instant) -> Option<(usize, usize)> {
        self.titled(app_id, mark, now, None).or_else(|| {
            let loose = self.is_loose(app_id, mark);
            self.slots(app_id)
                .find(|&(g, s)| !loose && self.groups[g].slots[s].window.is_none())
        })
    }

    fn slots(&self, app_id: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
        let app = app_id.to_string();
        self.groups.iter().enumerate().flat_map(move |(g, r)| {
            let app = app.clone();
            let mine = r
                .slots
                .iter()
                .enumerate()
                .filter(move |(_, s)| s.app == app);
            mine.map(move |(s, _)| (g, s))
        })
    }

    /// The slot of `app_id` saved with `mark`, other than `but`: a free one
    /// first, else one a window holds by a guess still settling at `now`.
    fn titled(
        &self,
        app_id: &str,
        mark: TitleMark,
        now: Instant,
        but: Option<(usize, usize)>,
    ) -> Option<(usize, usize)> {
        if mark.is_empty() {
            return None;
        }
        let at = |&(g, s): &(usize, usize)| &self.groups[g].slots[s];
        let named: Vec<(usize, usize)> = self
            .slots(app_id)
            .filter(|gs| Some(*gs) != but && at(gs).mark == mark)
            .collect();
        let free = named.iter().find(|gs| at(gs).window.is_none());
        free.or_else(|| named.iter().find(|gs| settling(at(gs).guessed, now)))
            .copied()
    }

    fn is_loose(&self, app_id: &str, mark: TitleMark) -> bool {
        !mark.is_empty() && self.loose.iter().any(|(a, m)| a == app_id && *m == mark)
    }

    fn take_loose(&mut self, app_id: &str, mark: TitleMark) -> bool {
        let i = (self.loose.iter()).position(|(a, m)| a == app_id && *m == mark);
        i.map(|i| self.loose.remove(i)).is_some()
    }

    /// Whether `w` holds a saved group's slot.
    pub fn holds(&self, w: T) -> bool {
        self.holding(w).is_some()
    }

    fn holding(&self, w: T) -> Option<(usize, usize)> {
        self.groups.iter().enumerate().find_map(|(g, r)| {
            let s = r.slots.iter().position(|s| s.window == Some(w))?;
            Some((g, s))
        })
    }

    /// Put `w` into slot `(g, s)`, out of any it held. A window guessed into
    /// that slot moves to its app's first free slot, or out of every one, and
    /// waits in `bumped`.
    fn put(&mut self, (g, s): (usize, usize), w: T, guessed: Option<Instant>) {
        if let Some(was) = self.holding(w) {
            self.groups[was.0].slots[was.1].window = None;
        }
        let slot = &mut self.groups[g].slots[s];
        let out = slot.window.replace(w).filter(|&o| o != w);
        let out_guessed = std::mem::replace(&mut slot.guessed, guessed);
        let Some(o) = out else {
            return;
        };
        let app = slot.app.clone();
        let free = self
            .slots(&app)
            .find(|&(g, s)| self.groups[g].slots[s].window.is_none());
        if let Some((g, s)) = free {
            let slot = &mut self.groups[g].slots[s];
            slot.window = Some(o);
            slot.guessed = out_guessed;
        }
        self.bumped.push(o);
    }

    /// Where the window in slot `(g, s)` goes among the members of its group back.
    fn joining(&self, (g, s): (usize, usize)) -> Claim<T> {
        let r = &self.groups[g];
        let back = |range: &[Slot<T>]| range.iter().find_map(|s| s.window);
        let target = back(&r.slots[..s]).or_else(|| back(&r.slots[s + 1..]));
        match target {
            None => Claim::First,
            Some(target) => Claim::Join {
                target,
                before: back(&r.slots[s + 1..]),
                show: r.slots.get(r.shown).and_then(|s| s.window),
            },
        }
    }

    /// The desktop the next window of `app_id` with title mark `mark` goes to,
    /// when it is back for a saved group.
    pub fn desktop(&self, app_id: &str, mark: TitleMark, now: Instant) -> Option<usize> {
        if !self.open(now) {
            return None;
        }
        self.slot_for(app_id, mark, now)
            .map(|(g, _)| self.groups[g].desktop)
    }

    /// The frame the next window of `app_id` with title mark `mark` opens in, when
    /// it is back for a saved group that kept one.
    pub fn frame(&self, app_id: &str, mark: TitleMark, now: Instant) -> Option<&Remembered> {
        if !self.open(now) {
            return None;
        }
        let (g, _) = self.slot_for(app_id, mark, now)?;
        self.groups[g].frame.as_ref()
    }

    /// Window `w` of `app_id` with title mark `mark` has mapped: it takes its
    /// `slot_for`, and joins the members of that group already back. A
    /// window it takes the slot from is in `moved`.
    pub fn claim(&mut self, app_id: &str, mark: TitleMark, w: T, now: Instant) -> Claim<T> {
        if !self.open(now) {
            return Claim::None;
        }
        let Some(gs) = self.slot_for(app_id, mark, now) else {
            self.take_loose(app_id, mark);
            self.loose_back(app_id);
            return Claim::None;
        };
        let by_title = self.groups[gs.0].slots[gs.1].mark == mark && !mark.is_empty();
        self.put(gs, w, (!by_title).then_some(now));
        self.joining(gs)
    }

    /// Window `w` of `app_id`, in a slot by a guess still settling, has title
    /// mark `mark` now: it moves to the slot saved with that title, or out of its
    /// group when that is a loose window's title. Whether it moved; the
    /// windows to place again are in `moved`.
    pub fn retitle(&mut self, app_id: &str, mark: TitleMark, w: T, now: Instant) -> bool {
        let Some(gs) = self.holding(w).filter(|_| self.open(now)) else {
            return false;
        };
        let slot = &mut self.groups[gs.0].slots[gs.1];
        if !settling(slot.guessed, now) {
            return false;
        }
        if slot.mark == mark {
            slot.guessed = None;
            return false;
        }
        if let Some(to) = self.titled(app_id, mark, now, Some(gs)) {
            self.put(to, w, None);
        } else if self.take_loose(app_id, mark) {
            let slot = &mut self.groups[gs.0].slots[gs.1];
            slot.window = None;
            slot.guessed = None;
            self.loose_back(app_id);
        } else {
            return false;
        }
        self.bumped.retain(|&o| o != w);
        self.bumped.insert(0, w);
        true
    }

    /// The groups still short of a window of one of the apps `out` names, with the window in each
    /// slot.
    pub fn short(&self, out: impl Fn(&str) -> bool) -> Vec<(SavedTabs, Vec<Option<T>>)> {
        (self.groups.iter())
            .filter(|r| r.slots.iter().any(|s| s.window.is_none() && out(&s.app)))
            .map(|r| {
                let saved = SavedTabs {
                    apps: r.slots.iter().map(|s| s.app.clone()).collect(),
                    marks: r.slots.iter().map(|s| s.mark).collect(),
                    shown: r.shown,
                    desktop: r.desktop,
                    frame: r.frame.clone(),
                };
                (saved, r.slots.iter().map(|s| s.window).collect())
            })
            .collect()
    }

    /// The windows a claim or retitle moved, to place again with `placing`.
    pub fn moved(&mut self) -> Vec<T> {
        std::mem::take(&mut self.bumped)
    }

    /// Where moved window `w` goes now: `Claim::None` when it holds no slot.
    pub fn placing(&self, w: T) -> Claim<T> {
        self.holding(w).map_or(Claim::None, |gs| self.joining(gs))
    }

    /// `w` is gone: its slot stays empty for good, and a window that joins
    /// later takes another member as its target.
    pub fn forget(&mut self, w: T) {
        for slot in self.groups.iter_mut().flat_map(|r| &mut r.slots) {
            if slot.window == Some(w) {
                slot.app.clear();
                slot.window = None;
                slot.guessed = None;
            }
        }
    }
}

/// Whether a slot guessed at `at` may still move at `now`.
pub(crate) fn settling(at: Option<Instant>, now: Instant) -> bool {
    at.is_some_and(|t| now <= t + GUESS_SETTLE)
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
    pub apps: Vec<SavedApp>,
    pub tabs: Vec<SavedTabs>,
    /// The state file's `session_salt`, or a new one for the first save.
    pub salt: TitleSalt,
    pub restoring: Pending,
    pub regrouping: PendingTabs<crate::window::WindowId>,
    pub snaps: Vec<SavedSnap>,
    pub resnapping: PendingSnaps<crate::window::WindowId>,
    /// `end` already kept this session, so the loop's own `end` at shutdown
    /// must not take the emptied screen over it.
    pub kept: bool,
    /// The windows an end asked to close, until it looks which are gone once cancelled or refused.
    pub returning: Vec<Returning>,
    /// The state file's `screen_locked` at start.
    pub was_locked: bool,
    /// The state file's `session_restoring`: the restore that `apps` is from never finished.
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
    /// The user's turn count as the restore began: until it moves, the window active at the
    /// last session's end takes the keyboard as it maps.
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

/// What a session comes back from: its apps, tab groups and snap groups.
type Lists = (Vec<SavedApp>, Vec<SavedTabs>, Vec<SavedSnap>);

impl Session {
    /// Put `lists` in place of the session's, which it returns.
    fn swap(&mut self, (apps, tabs, snaps): Lists) -> Lists {
        (
            std::mem::replace(&mut self.apps, apps),
            std::mem::replace(&mut self.tabs, tabs),
            std::mem::replace(&mut self.snaps, snaps),
        )
    }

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
            apps: p.session.clone(),
            tabs: p.session_tabs.clone(),
            snaps: p.session_snaps.clone(),
            salt: p.session_salt.unwrap_or_default(),
            was_locked: p.screen_locked,
            restore_unfinished: p.session_restoring,
            ..Session::default()
        }
    }

    /// The last session's lists from a state file read after the start. Once the restore's hold
    /// ran out, this session restored nothing, so a mark the file holds is cleared.
    pub fn take_saved(&mut self, p: &crate::state::Persisted) {
        self.apps = p.session.clone();
        self.tabs = p.session_tabs.clone();
        self.snaps = p.session_snaps.clone();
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
    let (saved, tabs, snaps) = if state.config.session.restore {
        let own = reprisebus::logind::own_cgroup();
        let shown = |app: &str| {
            reprisefs::apps::AppId::new(app)
                .and_then(|a| reprisefs::apps::entry_for_app_id(&state.app_index, &a, |e| e.shown))
                .is_some()
        };
        let claims = |w: &crate::window::Window| {
            reprisefs::apps::AppId::new(&w.app())
                .and_then(|a| reprisefs::apps::entry_for_app_id(&state.app_index, &a, |_| true))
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
        let snapped = state.snap_kept_windows();
        let mut row: Vec<&crate::window::Window> =
            state.windows.iter().filter(|w| saving(w)).collect();
        row.sort_by_key(|w| row_key(state, w));
        let task = |w: &crate::window::Window| row.iter().position(|x| x.id == w.id).unwrap_or(0);
        let active = state.focused.map(|f| state.home(f));
        let waits = state.session.restoring.waiting(Instant::now());
        let out: Vec<(String, SavedWindow)> = (state.session.restoring.out())
            .filter(|_| waits)
            .map(|(app, w)| {
                let active = w.active && active.is_none();
                let w = w.clone();
                (app.to_string(), SavedWindow { active, ..w })
            })
            .collect();
        let is_out = |app: &str| out.iter().any(|(a, _)| a == app);
        let short_tabs = state.session.regrouping.short(is_out);
        let short_snaps = state.session.resnapping.short(is_out);
        let in_short_tabs = |w| short_tabs.iter().any(|(_, m)| m.contains(&Some(w)));
        let in_short_snaps = |w| short_snaps.iter().any(|(_, m)| m.contains(&Some(w)));
        let mark_now = |saved: TitleMark, w: Option<crate::window::WindowId>| {
            (w.and_then(|w| state.win(w))).map_or(saved, |w| state.session.mark(&w.title()))
        };
        let open = |tabbed: &dyn Fn(&crate::window::Window) -> bool| {
            let open = (state.windows.iter()).filter(|w| saving(w)).map(|w| {
                let saved = SavedWindow {
                    reopen: w.reopen.clone(),
                    mark: state.session.mark(&w.title()),
                    desktop: w.desktop,
                    frame: state.frame_of(w.id),
                    tabbed: tabbed(w),
                    snapped: snapped.contains(&w.id),
                    task: task(w),
                    active: active == Some(w.id),
                };
                (w.app(), saved)
            });
            pick(
                &open.chain(out.iter().cloned()).collect::<Vec<_>>(),
                &state.app_index,
                &state.config.session.exclude,
            )
        };
        let saved = open(&|_| false);
        // In a tab group with another saved window, as `pick_tabs` keeps groups.
        let tabbed = |w: &crate::window::Window| {
            let kept =
                |m: &crate::window::Window| saving(m) && saved.iter().any(|s| s.app_id == m.app());
            let live = state.tabs.groups.group_of(w.id).is_some_and(|g| {
                let members = g.members.iter().filter_map(|&m| state.win(m));
                kept(w) && members.filter(|m| kept(m)).count() >= 2
            });
            live || in_short_tabs(w.id)
        };
        let saved = open(&tabbed);
        let mut groups: Vec<SavedTabs> = state
            .tabs
            .groups
            .iter()
            .filter(|g| !g.members.iter().any(|&m| in_short_tabs(m)))
            .filter_map(|g| {
                let shown = state.win(g.shown())?;
                let members = g.members.iter().map(|&m| state.win(m));
                let members: Vec<_> = members.map(|m| m.filter(|m| saving(m))).collect();
                let apps = members
                    .iter()
                    .map(|m| m.map(|m| m.app()).unwrap_or_default());
                let marks = (members.iter()).map(|m| {
                    m.map(|m| state.session.mark(&m.title()))
                        .unwrap_or_default()
                });
                Some(SavedTabs {
                    apps: apps.collect(),
                    marks: marks.collect(),
                    shown: g.shown,
                    desktop: shown.desktop,
                    frame: state.frame_of(g.shown()),
                })
            })
            .collect();
        // The last session's apps never started: an empty list would drop them at the next login.
        if state.session.gave_up && saved.is_empty() {
            return;
        }
        groups.extend(short_tabs.iter().map(|(g, windows)| {
            let marks = g.marks.iter().zip(windows).map(|(m, w)| mark_now(*m, *w));
            SavedTabs {
                marks: marks.collect(),
                ..g.clone()
            }
        }));
        let tabs = pick_tabs(&groups, &saved);
        let mut groups = state.snap_arrangements(|w| kept.contains(&w) && !in_short_snaps(w));
        groups.extend(short_snaps.into_iter().map(|(mut g, windows)| {
            // One back that the user unsnapped since stays out.
            let members = (g.members.into_iter().zip(windows))
                .filter(|(_, w)| w.is_none_or(|w| snapped.contains(&w)));
            g.members = members
                .map(|(z, w)| crate::sessionsnap::SavedZone {
                    mark: mark_now(z.mark, w),
                    ..z
                })
                .collect();
            g
        }));
        let snaps = crate::sessionsnap::pick_snaps(&groups, &saved);
        if std::mem::take(&mut state.session.gave_up) {
            let s = &state.session;
            state.session.skipped = Some((s.apps.clone(), s.tabs.clone(), s.snaps.clone()));
        }
        (saved, tabs, snaps)
    } else {
        (Vec::new(), Vec::new(), Vec::new())
    };
    restore_finished(state);
    if state.session.apps != saved || state.session.tabs != tabs || state.session.snaps != snaps {
        log::info!(
            "session: saved {:?}, tabs {:?}, snaps {:?}",
            saved.iter().map(|s| &s.app_id).collect::<Vec<_>>(),
            tabs.iter().map(|t| &t.apps).collect::<Vec<_>>(),
            (snaps.iter())
                .map(|g| g
                    .members
                    .iter()
                    .map(|m| (m.zone, &m.app))
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>()
        );
        crate::state::save_session(read, state.session.salt, &saved, &tabs, &snaps);
        state.session.apps = saved;
        state.session.tabs = tabs;
        state.session.snaps = snaps;
    }
}

/// The list that the last start's unfinished restore left is replaced or off.
fn restore_finished(state: &mut State) {
    if std::mem::take(&mut state.session.restore_unfinished) {
        crate::state::save_session_restoring(false);
    }
}

/// Keep the session for the next login: the open windows' places and apps,
/// on disk before anything can stop the compositor. Once kept, the loop's
/// stop keeps nothing more.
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
    let armed = state
        .handle
        .insert_source(Timer::from_duration(wait), |_, _, state| {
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
        });
    match armed {
        Ok(token) => state.session.save_timer = Some(token),
        Err(e) => {
            state.session.owed = false;
            state.session.titles_owed = false;
            log::warn!("session: no save timer: {e}; the list is taken at the session's end only")
        }
    }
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
        let timer = Timer::from_duration(RESTORE_HOLD);
        let armed = state.handle.insert_source(timer, |_, _, state| {
            hold_ran_out(state);
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            log::warn!("session: no restore hold timer: {e}; the restore waits for the app index");
        }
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
    let none = state.persisted.is_some() && state.session.apps.is_empty();
    if none || !state.config.session.restore {
        return;
    }
    use crate::notifyview::{Own, OwnAction, notice_with_actions};
    let open = (
        "open".to_string(),
        tr!("pow-open-them"),
        OwnAction::LastSession,
    );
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
    let now = skipped.map(|s| state.session.swap(s));
    start_missing(state, &[], Some);
    if state.session.restoring.waiting(Instant::now()) {
        state.session.gave_up = false;
    }
    if let Some(now) = now {
        state.session.swap(now);
    }
    save(state);
}

/// `s` less one saved window per window of its app already open (`open`: app id and argument):
/// the one naming the same argument, else its last. None once no window is left to start.
fn without_open(s: &SavedApp, open: &[(String, Option<String>)]) -> Option<SavedApp> {
    let open: Vec<&Option<String>> = (open.iter())
        .filter(|(app, _)| *app == s.app_id)
        .map(|(_, reopen)| reopen)
        .collect();
    if open.is_empty() {
        return Some(s.clone());
    }
    let mut windows = s.saved_windows();
    for reopen in open {
        let at = windows.iter().position(|w| w.reopen == *reopen);
        windows.remove(at.or(windows.len().checked_sub(1))?);
    }
    (!windows.is_empty()).then(|| SavedApp {
        windows,
        ..s.clone()
    })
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
    let entry = (state.session.apps.iter()).any(|s| s.app_id == r.app_id && *id == s.entry);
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
        let closed = |app: &str| {
            let of = |w: &&crate::window::Window| w.mapped && w.placeable() && w.app() == app;
            apps.contains(&app) && !state.windows.iter().any(|w| of(&w))
        };
        // A group some of whose windows are still open would count those as missing and start
        // their apps once more.
        let s = &state.session;
        let tabs = (s.tabs.iter()).filter(|t| t.apps.iter().all(|a| closed(a)));
        let snaps = (s.snaps.iter()).filter(|g| g.members.iter().all(|m| closed(&m.app)));
        let (tabs, snaps) = (tabs.cloned().collect(), snaps.cloned().collect());
        let s = &mut state.session;
        let saved = (
            std::mem::replace(&mut s.tabs, tabs),
            std::mem::replace(&mut s.snaps, snaps),
        );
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
        (state.session.tabs, state.session.snaps) = saved;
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
        &state.session.apps,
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
    let start: Vec<(SavedApp, &AppEntry)> = (start.into_iter())
        .filter_map(|(s, e)| Some((capped(&s, &mut left)?, e)))
        .collect();
    let started: Vec<SavedApp> = start.iter().map(|(s, _)| s.clone()).collect();
    let own: Vec<SavedApp> = (installed(
        &state.session.apps,
        &state.app_index,
        &state.config.session.exclude,
    ))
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
            let bare = crate::spawn::Launch::at_login();
            state.spawn_in_folder(argv, Some(&id.app_id()), dir.as_deref(), &bare, |_, _| {});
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

/// Wait for the windows of `started`, the saved apps restore has just started: their desktops,
/// tab groups and snap groups, and of `own`, those autostart brought back: their task buttons.
/// Only an app in a tab or snap group may start again for windows its starts left out.
pub(crate) fn await_windows(
    state: &mut State,
    started: &[SavedApp],
    own: &[SavedApp],
    now: Instant,
) {
    let turns = state.turns.count();
    let s = &mut state.session;
    let mut regrouping = PendingTabs::new(&s.tabs, &s.apps, now);
    let grouped = |a: &str| {
        (s.tabs.iter()).any(|t| t.apps.iter().any(|x| x == a))
            || (s.snaps.iter().flat_map(|g| &g.members)).any(|m| m.app == a)
    };
    for a in started.iter().filter(|a| grouped(&a.app_id)) {
        regrouping.started(&a.app_id, a.starts().len());
    }
    let spent: usize = started.iter().map(|a| a.starts().len()).sum();
    regrouping.budget = MAX_RESTORE_STARTS.saturating_sub(spent);
    let started: Vec<&SavedApp> = started.iter().collect();
    let own: Vec<&SavedApp> = own.iter().collect();
    s.restoring = Pending::new(&started, &own, now);
    s.active = None;
    s.restore_turns = turns;
    s.regrouping = regrouping;
    s.resnapping = PendingSnaps::new(&s.snaps, &s.apps, now);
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
    /// It was active at the end and the user has not turned since the restore began: it takes
    /// the keyboard.
    Active,
    /// The window active at the end, or one of its dialogs, holds the keyboard: it maps behind,
    /// unflagged, unless the user started or activated it.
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

    /// The user places `w`: no title moves it any more.
    pub(crate) fn stays_restored(&mut self, w: WindowId) {
        self.session.restoring.stays(w);
        self.session.resnapping.stays(w);
    }

    /// A restored window guessed into another's place trades with it once its title says so. One
    /// the user moved since stays.
    pub(crate) fn place_retitled(&mut self, w: WindowId) {
        let s = &self.session;
        let mut guessed: Vec<(WindowId, Option<Standing>)> = s.restoring.guessed().collect();
        // One in a zone only was no window of the restore's own starts: nothing says where it stood.
        let zoned = s.resnapping.guessed();
        let zoned = zoned.filter(|z| !guessed.iter().any(|(g, _)| g == z));
        let zoned: Vec<_> = zoned.map(|z| (z, None)).collect();
        guessed.extend(zoned);
        if !guessed.iter().any(|&(g, _)| g == w) {
            return;
        }
        let Some((app, mark)) = (self.win(w).filter(|x| x.mapped))
            .map(|x| (x.session_app(), self.session.mark(&x.title())))
        else {
            return;
        };
        for (g, put) in guessed {
            if put.is_none() || put != self.standing(g) {
                self.stays_restored(g);
            }
        }
        let now = Instant::now();
        let tabbed = self.tabs.groups.group_of(w).is_some() || self.session.regrouping.holds(w);
        let outside = !tabbed && self.session.restoring.unsure(w, now);
        let zoned = (self.session.resnapping).retitle(&app, mark, w, outside, now);
        let moved = self.session.restoring.retitle(&app, mark, w, now);
        if zoned.is_empty() && moved.is_empty() {
            return;
        }
        log::info!("session: {app} {w:?} has its title: {zoned:?} change zones, {moved:?} places");
        for &z in &zoned {
            self.wm.snap.leave_group(z);
        }
        for &z in &zoned {
            match self.session.resnapping.placing(z) {
                Some(r) => {
                    self.move_to_desktop(&[z], r.desktop);
                    self.snap_back(z, &app, &r);
                }
                None => self.unsnap(z),
            }
        }
        for &m in &moved {
            let grouped = self.tabs.groups.group_of(m).is_some();
            if !grouped && self.win(m).is_some_and(|x| x.snapped.is_none()) {
                self.place_again(m);
            }
        }
        for m in zoned.into_iter().chain(moved) {
            self.restored_stands(m);
        }
    }

    /// Mapped window `w` to the desktop and frame of the saved window it came back as.
    fn place_again(&mut self, w: WindowId) {
        let Some(s) = self.session.restoring.placed(w).filter(|s| !s.tabbed) else {
            return;
        };
        let (desktop, frame) = (s.desktop, s.frame.clone());
        self.move_to_desktop(&[w], desktop);
        if let Some(f) = frame.filter(|_| self.config.remember_windows) {
            self.move_to_frame(w, &f);
        }
    }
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
        return (state.turns.count() == state.session.restore_turns)
            .then_some(RestoredFocus::Active);
    }
    let active = state.session.active.filter(|&a| a != w)?;
    (state.focused.map(|f| state.home(f)) == Some(active)).then_some(RestoredFocus::Behind)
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
    if !state.session.regrouping.settle(app_id, Instant::now()) {
        return;
    }
    let app = app_id.to_string();
    let timer = Timer::from_duration(RESTART_SETTLE);
    let armed = state.handle.insert_source(timer, move |_, _, state| {
        let n = state.session.regrouping.restart(&app, Instant::now());
        let entry = state.session.apps.iter().find(|s| s.app_id == app);
        let entry = entry.and_then(|s| state.app_index.iter().find(|e| e.id == s.entry));
        let (Some(e), true) = (entry, n > 0) else {
            return TimeoutAction::Drop;
        };
        log::info!(
            "session: {app} is {n} window(s) short {RESTART_SETTLE:?} after a window, starting it again"
        );
        let Ok(argv) = reprisefs::apps::launch_argv(e, &state.config.terminal) else {
            return TimeoutAction::Drop;
        };
        let (id, dir) = (e.id.app_id(), e.path.clone());
        if reprisefs::apps::document_file(&argv, dir.as_deref()) != Ok(None) {
            return TimeoutAction::Drop;
        }
        for _ in 0..n {
            let bare = crate::spawn::Launch::at_login();
            state.spawn_in_folder(&argv, Some(&id), dir.as_deref(), &bare, |_, _| {});
        }
        state.session.restoring.restarted(&app, n);
        TimeoutAction::Drop
    });
    if let Err(e) = armed {
        log::warn!("session: no restart timer for {app_id}: {e}");
    }
}

#[cfg(test)]
mod restore_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, exec: &str, class: Option<&str>) -> AppEntry {
        let class = class
            .map(|c| format!("StartupWMClass={c}\n"))
            .unwrap_or_default();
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
        SavedWindow {
            reopen: reopen.map(String::from),
            desktop,
            ..SavedWindow::default()
        }
    }

    /// A window titled `title` outside the tab groups, naming nothing.
    fn loose(title: &str) -> SavedWindow {
        SavedWindow {
            mark: mark(title),
            ..SavedWindow::default()
        }
    }

    fn open(v: &[(&str, usize)]) -> Vec<(String, SavedWindow)> {
        v.iter()
            .map(|&(a, d)| (a.to_string(), window(None, d)))
            .collect()
    }

    fn saved(app_id: &str, entry: &str, desktop: usize) -> SavedApp {
        SavedApp {
            app_id: app_id.into(),
            entry: entry.into(),
            desktop,
            windows: Vec::new(),
        }
    }

    /// `saved` with a window naming nothing on each of `desktops`.
    fn saved_on(app_id: &str, entry: &str, desktops: &[usize]) -> SavedApp {
        SavedApp {
            windows: desktops.iter().map(|&d| window(None, d)).collect(),
            ..saved(app_id, entry, *desktops.last().unwrap())
        }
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
            (
                format!("{user}/session.slice/xdg-desktop-portal-gtk.service\n"),
                false,
                false,
            ),
            (
                in_app("app-reprise-reprise\\x2dfonts-s2x1ax2x0.scope"),
                false,
                true,
            ),
            (
                "0::/user.slice/user-1000.slice/session-2.scope\n".to_string(),
                false,
                true,
            ),
            (
                in_app("app-gnome-org.gnome.Evince@12345.service"),
                false,
                true,
            ),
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
        let list = [
            saved("foot", "foot.desktop", 0),
            saved("gimp", "gimp.desktop", 0),
        ];
        let ids: Vec<&str> = to_start(&list, &apps, &exclude, &[])
            .iter()
            .map(|(s, _)| s.app_id.as_str())
            .collect();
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
        p.place(app, &shown(reopen, title), first, Instant::now())
            .map(|p| p.desktop)
    }

    /// A window naming `reopen`, titled `title`, in no group, its client asking nothing.
    fn shown<'a>(reopen: Option<&'a str>, title: &str) -> Shown<'a> {
        Shown {
            reopen,
            mark: mark(title),
            ..Shown::default()
        }
    }

    #[test]
    fn pending_desktops_answer_once_per_app_and_only_soon_after_login() {
        let a = saved("foot", "foot.desktop", 2);
        let b = saved("gimp", "gimp.desktop", 0);
        let t = Instant::now();
        let mut p = Pending::new(&[&a, &b], &[], t);
        assert_eq!(desk(&p, "foot", None, "", true), Some(2));
        assert_eq!(desk(&p, "gimp", None, "", true), Some(0));
        assert_eq!(desk(&p, "other", None, "", true), None);
        p.mapped("foot", &shown(None, ""), Instant::now());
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
        assert_eq!(got[1].starts(), [None], "one plain start");
    }

    #[test]
    fn only_an_app_with_two_or_more_windows_keeps_their_titles() {
        let apps = [app("ed", "ed %f", None), app("foot", "foot", None)];
        let titled = |a: &str, t: &str| (a.to_string(), loose(t));
        let got = pick(
            &[titled("ed", "a"), titled("foot", "~"), titled("ed", "b")],
            &apps,
            &[],
        );
        let marks = |s: &SavedApp| s.windows.iter().map(|w| w.mark).collect::<Vec<_>>();
        assert_eq!(marks(&got[0]), [mark("a"), mark("b")]);
        assert_eq!(
            marks(&got[1]),
            [mark("")],
            "a lone window's title leaves none"
        );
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
        assert_eq!(
            capped(&many("c"), &mut left),
            None,
            "the restore's starts are spent"
        );
        let mut left = 1;
        let one = capped(&many("d"), &mut left).unwrap();
        assert_eq!(one.starts(), [None], "the one start left is the plain one");
        let mut left = 3;
        let old = capped(&saved("e", "e.desktop", 2), &mut left).unwrap();
        assert_eq!(
            (old.starts(), left),
            (vec![None], 2),
            "an older entry starts once"
        );
    }

    #[test]
    fn a_window_back_in_or_out_of_a_group_takes_a_saved_window_alike_before_its_title() {
        let titled = |title: &str, d: usize| SavedWindow {
            mark: mark(title),
            ..window(None, d)
        };
        let ed = SavedApp {
            windows: vec![
                titled("Untitled", 0),
                SavedWindow {
                    snapped: true,
                    ..titled("Untitled", 1)
                },
                SavedWindow {
                    tabbed: true,
                    ..titled("x", 2)
                },
            ],
            ..saved("ed", "ed.desktop", 2)
        };
        let t = Instant::now();
        let mut p = Pending::new(&[&ed], &[], t);
        let at = |p: &Pending, w: Shown| p.place("ed", &w, true, t).map(|p| p.desktop);
        let snapped = Shown {
            snapped: true,
            ..shown(None, "Untitled")
        };
        assert_eq!(
            at(&p, snapped),
            Some(1),
            "the snapped one, both titled alike"
        );
        assert_eq!(at(&p, shown(None, "Untitled")), Some(0));
        let tabbed = Shown {
            tabbed: true,
            ..shown(None, "y")
        };
        assert_eq!(
            at(&p, tabbed),
            Some(2),
            "no title matches: the tab member's"
        );
        p.mapped("ed", &snapped, Instant::now());
        assert_eq!(
            at(&p, shown(None, "Untitled")),
            Some(0),
            "the loose one is left"
        );
    }

    #[test]
    fn a_window_matched_by_order_takes_a_saved_window_maximized_as_its_client_asks_and_is_unsure() {
        let max = Remembered {
            maximized: true,
            ..frame("DP-1", 0, false)
        };
        let framed = |title: &str, f: Remembered| SavedWindow {
            mark: mark(title),
            frame: Some(f),
            ..window(None, 0)
        };
        let browser = SavedApp {
            windows: vec![
                framed("news", frame("DP-1", 10, false)),
                framed("mail", max),
            ],
            ..saved("web", "web.desktop", 0)
        };
        let t = Instant::now();
        let p = Pending::new(&[&browser], &[], t);
        let asks = Shown {
            maximized: true,
            ..shown(None, "New Tab")
        };
        let got = p.place("web", &asks, true, t).unwrap();
        assert_eq!(
            (got.frame.map(|f| f.maximized), got.sure),
            (Some(true), false)
        );
        let got = p.place("web", &shown(None, "news"), true, t).unwrap();
        assert_eq!(
            (got.frame.map(|f| f.x), got.sure),
            (Some(10), true),
            "by its title"
        );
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
        let mut p = Pending::new(&[&demo], &[], t);
        let restored = in_unit(GTK3_DEMO_SCOPE);
        let elsewhere = in_unit(r"app-reprise-foot-s2x1ax2x1.scope");
        assert_eq!(
            p.app_of("org.gtk.Demo3", |_| true, elsewhere, t),
            "org.gtk.Demo3",
            "a window from another entry's scope keeps its app id"
        );
        assert_eq!(
            p.app_of("org.gtk.Demo3", |_| true, String::new, t),
            "org.gtk.Demo3",
            "a window in no scope keeps its app id"
        );
        assert_eq!(desk(&p, "org.gtk.Demo3", None, "", true), None);
        let app = p.app_of("org.gtk.Demo3", |_| true, restored, t).to_string();
        assert_eq!(app, "Gtk3-demo");
        let got = p.place(&app, &shown(None, ""), true, t).unwrap();
        assert_eq!((got.desktop, got.frame.map(|f| f.x)), (3, Some(248)));
        p.mapped(&app, &shown(None, ""), t);
        assert_eq!(
            p.app_of("org.gtk.Demo3", |_| true, restored, t),
            "org.gtk.Demo3",
            "its saved window is back"
        );
        let late = t + DESKTOP_WINDOW + Duration::from_secs(1);
        let p = Pending::new(&[&demo], &[], t);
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
        let p = Pending::new(&[&foot], &[], t);
        let in_foot = in_unit(r"app-reprise-foot-s2x1ax2x0.scope");
        let names = |id: &'static str| move |e: &reprisefs::apps::AppId| *e == id;
        assert_eq!(
            p.app_of(
                "org.gnome.TextEditor",
                names("org.gnome.TextEditor"),
                in_foot,
                t
            ),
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
        let p = Pending::new(&[&browser, &web_app], &[], t);
        let in_browser = in_unit(r"app-reprise-chromium-s2x1ax2x0.scope");
        assert_eq!(
            p.app_of("chrome-xyz-Default", |_| true, in_browser, t),
            "chrome-xyz-Default",
            "a web app the browser's process serves"
        );

        let x11 = saved_on("Gtk3-demo", "gtk3-demo.desktop", &[3]);
        let native = saved_on("gtk3-demo", "gtk3-demo.desktop", &[1]);
        let mut p = Pending::new(&[&x11, &native], &[], t);
        let scoped = in_unit(GTK3_DEMO_SCOPE);
        let first = p.app_of("gtk3-demo", |_| true, scoped, t).to_string();
        assert_eq!(
            first, "gtk3-demo",
            "two saved apps of one entry: its own first"
        );
        assert_eq!(desk(&p, &first, None, "", true), Some(1));
        p.mapped(&first, &shown(None, ""), t);
        let second = p.app_of("gtk3-demo", |_| true, scoped, t).to_string();
        assert_eq!(
            second, "Gtk3-demo",
            "then the other with a window still out"
        );
        assert_eq!(desk(&p, &second, None, "", true), Some(3));
    }

    #[test]
    fn a_window_opened_after_every_start_is_back_and_settled_takes_no_saved_window() {
        let calc = saved_on("calc", "calc.desktop", &[0, 1]);
        let t = Instant::now();
        let mut p = Pending::new(&[&calc], &[], t);
        p.mapped("calc", &shown(None, ""), t);
        let soon = t + RESTART_SETTLE;
        assert_eq!(
            p.place("calc", &shown(None, ""), false, soon)
                .map(|p| p.desktop),
            Some(1),
            "a window the app brings back itself, soon after"
        );
        let later = soon + Duration::from_millis(1);
        assert_eq!(
            p.place("calc", &shown(None, ""), false, later),
            None,
            "one opened by hand"
        );
        p.restarted("calc", 1);
        assert_eq!(
            p.place("calc", &shown(None, ""), false, later)
                .map(|p| p.desktop),
            Some(1),
            "a restart's window"
        );
    }

    #[test]
    fn each_restored_window_goes_back_to_the_desktop_saved_with_its_argument() {
        let ed = SavedApp {
            windows: vec![
                window(Some("/a"), 1),
                window(None, 2),
                window(Some("/b"), 3),
            ],
            ..saved("ed", "ed.desktop", 3)
        };
        let t = Instant::now();
        let mut p = Pending::new(&[&ed], &[], t);
        assert_eq!(
            desk(&p, "ed", Some("/b"), "", false),
            Some(3),
            "by its argument"
        );
        assert_eq!(
            desk(&p, "ed", None, "", false),
            Some(2),
            "a second window naming none"
        );
        p.mapped("ed", &shown(Some("/b"), ""), Instant::now());
        p.mapped("ed", &shown(Some("/a"), ""), Instant::now());
        assert_eq!(
            desk(&p, "ed", Some("/new"), "", true),
            Some(2),
            "an argument not saved takes the window that named none"
        );
        assert!(p.waiting(t));
        p.mapped("ed", &shown(None, ""), Instant::now());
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
            let mut p = Pending::new(&[&ed], &[], t);
            assert_eq!(
                desk(&p, "ed", one, "", true),
                Some(want(one)),
                "{one:?} first"
            );
            assert_eq!(
                desk(&p, "ed", two, "", true),
                Some(want(two)),
                "{two:?} both unmapped"
            );
            p.mapped("ed", &shown(one, ""), Instant::now());
            assert_eq!(
                desk(&p, "ed", two, "", false),
                Some(want(two)),
                "{two:?} after {one:?}"
            );
            p.mapped("ed", &shown(two, ""), Instant::now());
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
        let mut p = Pending::new(&[&explorer], &[], t);
        p.mapped("explorer", &shown(Some("/home"), "Home"), Instant::now());
        assert!(p.waiting(t), "/docs is still awaited");
        assert_eq!(desk(&p, "explorer", Some("/docs"), "", false), Some(1));
        p.mapped("explorer", &shown(Some("/docs"), ""), Instant::now());
        assert!(!p.waiting(t), "the stray accounts for /gone's start");

        let mut p = Pending::new(&[&explorer], &[], t);
        p.mapped("explorer", &shown(Some("/docs"), ""), Instant::now());
        p.mapped("explorer", &shown(Some("/home"), "Home"), Instant::now());
        assert!(!p.waiting(t), "the stray is the last start back");
        assert_eq!(desk(&p, "explorer", None, "", true), None);
    }

    #[test]
    fn windows_naming_nothing_go_back_by_title_then_in_order_each_in_its_frame() {
        let max = Remembered {
            maximized: true,
            ..frame("DP-1", 40, false)
        };
        let ed = SavedApp {
            windows: vec![
                SavedWindow {
                    mark: mark("a"),
                    frame: Some(frame("DP-1", 10, false)),
                    ..window(None, 0)
                },
                SavedWindow {
                    mark: mark("b"),
                    frame: Some(max.clone()),
                    ..window(None, 1)
                },
            ],
            ..saved("ed", "ed.desktop", 1)
        };
        let t = Instant::now();
        let mut p = Pending::new(&[&ed], &[], t);
        assert_eq!(
            p.place("ed", &shown(None, "b"), true, t)
                .map(|p| (p.desktop, p.frame)),
            Some((1, Some(&max))),
            "by its title"
        );
        p.mapped("ed", &shown(None, "b"), Instant::now());
        assert!(!p.waiting(t), "the one start is back");
        assert_eq!(
            p.place("ed", &shown(None, "Untitled"), false, t)
                .map(|p| (p.desktop, p.frame)),
            Some((0, Some(&frame("DP-1", 10, false)))),
            "the next in order"
        );
        p.mapped("ed", &shown(None, "Untitled"), Instant::now());
        assert_eq!(desk(&p, "ed", None, "c", false), None, "both are back");
    }

    #[test]
    fn pick_keeps_at_most_32_starts_the_rest_plain() {
        let apps = [app("ed", "ed %f", None)];
        let open: Vec<(String, SavedWindow)> = (0..40)
            .map(|i| ("ed".to_string(), window(Some(&format!("/{i}")), i)))
            .collect();
        let got = pick(&open, &apps, &[]);
        let mut want: Vec<SavedWindow> = (0..MAX_STARTS - 1)
            .map(|i| window(Some(&format!("/{i}")), i))
            .collect();
        want.extend((MAX_STARTS - 1..40).map(|i| window(None, i)));
        assert_eq!(got[0].windows, want, "the rest start once plainly");
        assert_eq!(got[0].starts().len(), MAX_STARTS);
    }

    #[test]
    fn restarts_stop_at_32_starts_an_app_and_at_the_restores_last_start() {
        let t = Instant::now();
        let later = t + RESTART_SETTLE;
        let group = [tabs(&["ed"; 40], 0, 0)];
        let mut p = PendingTabs::<u32>::new(&group, &[], t);
        p.started("ed", 1);
        p.claim("ed", mark(""), 1, t);
        assert!(p.settle("ed", t));
        assert_eq!(p.restart("ed", later), MAX_STARTS - 1);
        let mut p = PendingTabs::<u32>::new(&group, &[], t);
        p.budget = 5;
        p.started("ed", 1);
        p.claim("ed", mark(""), 1, t);
        assert!(p.settle("ed", t));
        assert_eq!(p.restart("ed", later), 5, "the starts restore has left");
    }

    #[test]
    fn several_starts_of_one_app_leave_restarts_only_for_windows_beyond_them() {
        let t = Instant::now();
        let group = [tabs(&["ed", "ed", "ed"], 0, 0)];
        let mut p = PendingTabs::<u32>::new(&group, &[], t);
        p.started("ed", 3);
        p.claim("ed", mark(""), 1, t);
        assert!(
            !p.settle("ed", t),
            "no restart: three starts for three slots"
        );
        let mut p = PendingTabs::<u32>::new(&group, &[], t);
        p.started("ed", 2);
        p.claim("ed", mark(""), 1, t);
        assert!(p.settle("ed", t));
        assert_eq!(
            p.restart("ed", t + RESTART_SETTLE),
            1,
            "one more for the slot the start in flight leaves"
        );
    }

    fn tabs(apps: &[&str], shown: usize, desktop: usize) -> SavedTabs {
        SavedTabs {
            apps: apps.iter().map(|a| a.to_string()).collect(),
            marks: Vec::new(),
            shown,
            desktop,
            frame: None,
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
    fn pick_tabs_keeps_saved_apps_in_order_and_drops_groups_of_one() {
        let saved = [
            saved("foot", "foot.desktop", 0),
            saved("gimp", "gimp.desktop", 1),
        ];
        let got = pick_tabs(
            &[
                SavedTabs {
                    frame: Some(frame("DP-1", 10, true)),
                    ..tabs(&["gimp", "unknown", "foot", "foot"], 3, 1)
                },
                tabs(&["foot", "unknown"], 0, 0),
                tabs(&["unknown", "gimp", "foot"], 0, 2),
            ],
            &saved,
        );
        assert_eq!(
            got,
            [
                SavedTabs {
                    frame: Some(frame("DP-1", 10, true)),
                    ..tabs(&["gimp", "foot", "foot"], 2, 1)
                },
                tabs(&["gimp", "foot"], 0, 2),
            ],
            "a left-out shown tab gives the first tab"
        );
    }

    #[test]
    fn an_app_whose_windows_all_come_back_gets_no_second_start() {
        let t = Instant::now();
        let mut p = PendingTabs::<u32>::new(&[tabs(&["firefox", "firefox"], 0, 0)], &[], t);
        p.started("firefox", 1);
        assert_eq!(p.restart("firefox", t), 0, "no window yet: no settle armed");
        let mut p = PendingTabs::<u32>::new(&[tabs(&["firefox", "firefox"], 0, 0)], &[], t);
        p.started("firefox", 1);
        p.claim("firefox", mark(""), 1, t);
        assert!(p.settle("firefox", t));
        p.claim("firefox", mark(""), 2, t);
        assert!(!p.settle("firefox", t), "the slots are full");
        assert_eq!(p.restart("firefox", t + RESTART_SETTLE), 0);
    }

    #[test]
    fn an_app_that_brings_back_one_window_is_started_for_the_rest() {
        let t = Instant::now();
        let later = t + RESTART_SETTLE;
        let saved = [
            tabs(&["foot", "foot", "gimp"], 0, 0),
            tabs(&["foot", "x"], 0, 0),
        ];
        let mut p = PendingTabs::new(&saved, &[], t);
        p.started("foot", 1);
        p.started("gimp", 1);
        p.claim("foot", mark(""), 1, t);
        assert!(p.settle("foot", t));
        assert!(!p.settle("foot", t), "one settle at a time");
        assert_eq!(p.restart("foot", later), 2, "one start per empty slot");
        p.claim("foot", mark(""), 2, later);
        assert!(!p.settle("foot", later), "three saved slots, three starts");
        assert_eq!(p.restart("foot", later + RESTART_SETTLE), 0);
        assert!(!p.settle("x", t), "an app restore did not start");
        p.claim("gimp", mark(""), 3, t);
        assert!(!p.settle("gimp", t), "gimp's one slot is full");
        let late = t + DESKTOP_WINDOW + Duration::from_secs(1);
        let mut p = PendingTabs::new(&saved, &[], t);
        p.started("foot", 1);
        p.claim("foot", mark(""), 1, t);
        assert!(p.settle("foot", t));
        assert_eq!(p.restart("foot", late), 0, "the restore window has ended");
    }

    #[test]
    fn a_window_back_outside_the_group_leaves_a_start_for_each_slot() {
        let t = Instant::now();
        let later = t + RESTART_SETTLE;
        let ed = SavedApp {
            windows: vec![loose("notes.txt")],
            ..saved("ed", "ed.desktop", 0)
        };
        let group = [titled(&["a.txt", "b.txt"])];
        let mut p = PendingTabs::new(&group, std::slice::from_ref(&ed), t);
        p.started("ed", 1);
        assert_eq!(p.claim("ed", mark("notes.txt"), 1, t), Claim::None);
        assert!(p.settle("ed", t));
        assert_eq!(p.restart("ed", later), 2, "both slots are empty");
        let mut p = PendingTabs::new(&[titled(&["a.txt"])], &[ed], t);
        p.started("ed", 1);
        p.claim("ed", mark("notes.txt"), 1, t);
        assert!(p.settle("ed", t));
        assert_eq!(p.restart("ed", later), 1, "a one-tab group's slot is empty");
    }

    fn tt() -> (SavedApp, [SavedTabs; 1]) {
        let tt = SavedApp {
            windows: vec![loose("Charlie")],
            ..saved("ed", "ed.desktop", 0)
        };
        (tt, [titled(&["Alpha", "Bravo"])])
    }

    #[test]
    fn a_loose_window_the_first_start_left_out_gets_a_start() {
        let t = Instant::now();
        let later = t + RESTART_SETTLE;
        let (tt, group) = tt();
        let mut p = PendingTabs::new(&group, std::slice::from_ref(&tt), t);
        p.started("ed", 1);
        p.claim("ed", mark("Alpha"), 1, t);
        assert!(p.settle("ed", t));
        p.claim("ed", mark("Bravo"), 2, t);
        assert!(!p.settle("ed", t), "one settle at a time");
        assert_eq!(p.restart("ed", later), 1, "Charlie is missing");
        assert_eq!(p.claim("ed", mark("Charlie"), 3, later), Claim::None);
        assert!(!p.settle("ed", later), "all three are back");
        assert_eq!(p.restart("ed", later + RESTART_SETTLE), 0);
    }

    #[test]
    fn a_loose_window_back_under_another_title_counts_as_back() {
        let t = Instant::now();
        let (tt, group) = tt();
        let mut p = PendingTabs::new(&group, std::slice::from_ref(&tt), t);
        p.started("ed", 1);
        p.claim("ed", mark("Alpha"), 1, t);
        assert!(p.settle("ed", t));
        p.claim("ed", mark("Bravo"), 2, t);
        p.settle("ed", t);
        assert_eq!(p.claim("ed", mark("Editor"), 3, t), Claim::None);
        p.settle("ed", t);
        assert_eq!(p.restart("ed", t + RESTART_SETTLE), 0);
        let mut p = PendingTabs::new(&group, &[tt], t);
        p.started("ed", 1);
        p.claim("ed", mark("Editor"), 1, t);
        assert!(p.settle("ed", t));
        p.claim("ed", mark("Bravo"), 2, t);
        p.settle("ed", t);
        assert!(p.retitle("ed", mark("Charlie"), 1, t));
        assert_eq!(
            p.restart("ed", t + RESTART_SETTLE),
            1,
            "Alpha's slot is empty"
        );
    }

    #[test]
    fn a_start_that_maps_no_window_is_not_repeated_for_a_loose_window() {
        let t = Instant::now();
        let (tt, group) = tt();
        let mut p = PendingTabs::new(&group, &[tt], t);
        p.started("ed", 1);
        p.claim("ed", mark("Alpha"), 1, t);
        assert!(p.settle("ed", t));
        p.claim("ed", mark("Bravo"), 2, t);
        p.settle("ed", t);
        assert_eq!(p.restart("ed", t + RESTART_SETTLE), 1);
        assert_eq!(
            p.restart("ed", t + RESTART_SETTLE * 2),
            0,
            "no window mapped: no settle"
        );
        assert_eq!(p.claim("ed", mark("Alpha"), 3, t), Claim::None);
        assert!(!p.settle("ed", t), "a second Alpha leaves nothing missing");
        assert_eq!(p.restart("ed", t + RESTART_SETTLE * 3), 0);
    }

    #[test]
    fn a_start_whose_window_has_not_mapped_is_not_started_again() {
        let t = Instant::now();
        let mut p = PendingTabs::new(&[tabs(&["lo", "lo", "lo", "lo"], 0, 0)], &[], t);
        p.started("lo", 1);
        p.claim("lo", mark(""), 1, t);
        assert!(p.settle("lo", t));
        p.claim("lo", mark(""), 2, t);
        assert_eq!(p.restart("lo", t + RESTART_SETTLE), 2);
        assert_eq!(
            p.restart("lo", t + RESTART_SETTLE * 2),
            0,
            "the next settle waits for a window"
        );
        p.claim("lo", mark(""), 3, t + RESTART_SETTLE * 3);
        assert!(p.settle("lo", t + RESTART_SETTLE * 3));
        assert_eq!(
            p.restart("lo", t + RESTART_SETTLE * 4),
            0,
            "one empty slot, one start still in flight"
        );
    }

    #[test]
    fn windows_regroup_in_tab_order_as_they_come_back() {
        let t = Instant::now();
        let mut p = PendingTabs::new(
            &[tabs(&["a", "b", "c"], 1, 2), tabs(&["b", "d"], 0, 0)],
            &[],
            t,
        );
        assert_eq!(p.desktop("c", mark(""), t), Some(2));
        assert_eq!(p.desktop("d", mark(""), t), Some(0));
        assert_eq!(p.claim("x", mark(""), 9, t), Claim::None);
        assert_eq!(p.claim("c", mark(""), 3, t), Claim::First);
        assert_eq!(
            p.claim("a", mark(""), 1, t),
            Claim::Join {
                target: 3,
                before: Some(3),
                show: None
            },
            "before the later tab; the shown one is not back yet"
        );
        assert_eq!(
            p.claim("b", mark(""), 2, t),
            Claim::Join {
                target: 1,
                before: Some(3),
                show: Some(2)
            }
        );
        assert_eq!(
            p.desktop("b", mark(""), t),
            Some(0),
            "the next b is the second group's"
        );
        assert_eq!(p.claim("b", mark(""), 4, t), Claim::First);
        assert_eq!(
            p.desktop("a", mark(""), t),
            None,
            "the first group is complete"
        );
        assert_eq!(p.claim("a", mark(""), 5, t), Claim::None);
    }

    #[test]
    fn a_window_back_with_its_saved_title_takes_that_slot() {
        let t = Instant::now();
        let titled = |titles: &[&str], frame_x| SavedTabs {
            marks: titles.iter().map(|t| mark(t)).collect(),
            frame: Some(frame("DP-1", frame_x, false)),
            ..tabs(&["ed", "ed"], 0, 0)
        };
        let saved = [
            titled(&["a.txt", "b.txt"], 10),
            titled(&["c.txt", "d.txt"], 300),
        ];
        let mut p = PendingTabs::new(&saved, &[], t);
        assert_eq!(p.frame("ed", mark("d.txt"), t).map(|f| f.x), Some(300));
        assert_eq!(p.claim("ed", mark("d.txt"), 4, t), Claim::First);
        assert_eq!(
            p.claim("ed", mark("Editor"), 1, t),
            Claim::First,
            "an unknown title takes the first free slot"
        );
        assert_eq!(
            p.claim("ed", mark("c.txt"), 3, t),
            Claim::Join {
                target: 4,
                before: Some(4),
                show: Some(3)
            },
            "c.txt joins d.txt, though the first group still has a free slot"
        );
        assert_eq!(
            p.claim("ed", mark(""), 2, t),
            Claim::Join {
                target: 1,
                before: None,
                show: Some(1)
            }
        );
    }

    fn titled(titles: &[&str]) -> SavedTabs {
        SavedTabs {
            marks: titles.iter().map(|t| mark(t)).collect(),
            ..tabs(&vec!["ed"; titles.len()], 0, 0)
        }
    }

    #[test]
    fn a_window_guessed_into_a_slot_moves_to_the_one_its_title_names() {
        let t = Instant::now();
        let mut p = PendingTabs::new(&[titled(&["a.txt", "b.txt", "c.txt"])], &[], t);
        assert_eq!(p.claim("ed", mark("Editor"), 1, t), Claim::First);
        assert!(matches!(
            p.claim("ed", mark("Editor"), 2, t),
            Claim::Join { .. }
        ));
        assert!(p.retitle("ed", mark("c.txt"), 1, t));
        assert_eq!(p.moved(), [1]);
        assert_eq!(
            p.placing(1),
            Claim::Join {
                target: 2,
                before: None,
                show: None
            }
        );
        assert!(p.retitle("ed", mark("a.txt"), 2, t));
        assert_eq!(p.moved(), [2]);
        assert_eq!(
            p.placing(2),
            Claim::Join {
                target: 1,
                before: Some(1),
                show: Some(2)
            }
        );
        assert_eq!(
            p.claim("ed", mark("b.txt"), 3, t),
            Claim::Join {
                target: 2,
                before: Some(1),
                show: Some(2)
            },
            "the slot the guess left"
        );
        assert!(
            !p.retitle("ed", mark("b.txt"), 1, t),
            "a window moved by its title stays"
        );
    }

    #[test]
    fn a_guess_settles_by_its_title_or_in_time() {
        let t = Instant::now();
        let mut p = PendingTabs::new(&[titled(&["a.txt", "b.txt"])], &[], t);
        p.claim("ed", mark("Editor"), 1, t);
        p.claim("ed", mark("Editor"), 2, t);
        assert!(
            !p.retitle("ed", mark("a.txt"), 1, t),
            "its own slot's title"
        );
        assert!(!p.retitle("ed", mark("b.txt"), 1, t), "and then it stays");
        let late = t + GUESS_SETTLE + Duration::from_secs(1);
        assert!(!p.retitle("ed", mark("a.txt"), 2, late));
        assert!(!p.retitle("ed", mark("x.txt"), 2, t), "a title no slot has");
        assert!(p.moved().is_empty());
    }

    #[test]
    fn a_window_back_with_a_slots_title_takes_it_from_a_guess() {
        let t = Instant::now();
        let mut p = PendingTabs::new(&[titled(&["a.txt", "b.txt"])], &[], t);
        assert_eq!(p.claim("ed", mark("Editor"), 1, t), Claim::First);
        assert_eq!(
            p.claim("ed", mark("a.txt"), 2, t),
            Claim::Join {
                target: 1,
                before: Some(1),
                show: Some(2)
            }
        );
        assert_eq!(p.moved(), [1]);
        assert_eq!(
            p.placing(1),
            Claim::Join {
                target: 2,
                before: None,
                show: Some(2)
            },
            "the guess moves to the free slot"
        );
    }

    #[test]
    fn a_loose_windows_title_keeps_its_window_out_of_the_group() {
        let t = Instant::now();
        let ed = SavedApp {
            windows: vec![loose("notes.txt")],
            ..saved("ed", "ed.desktop", 0)
        };
        let group = [titled(&["a.txt", "b.txt"])];
        let mut p = PendingTabs::new(&group, std::slice::from_ref(&ed), t);
        assert_eq!(p.desktop("ed", mark("notes.txt"), t), None);
        assert_eq!(p.claim("ed", mark("notes.txt"), 1, t), Claim::None);
        assert_eq!(
            p.claim("ed", mark("notes.txt"), 2, t),
            Claim::First,
            "one loose window was saved"
        );
        let mut p = PendingTabs::new(&group, &[ed], t);
        p.claim("ed", mark("Editor"), 1, t);
        p.claim("ed", mark("Editor"), 2, t);
        assert!(p.retitle("ed", mark("notes.txt"), 1, t));
        assert_eq!(p.moved(), [1]);
        assert_eq!(p.placing(1), Claim::None);
        assert_eq!(
            p.desktop("ed", mark("Editor"), t),
            Some(0),
            "its slot is free again"
        );
    }

    #[test]
    fn pick_tabs_keeps_the_titles_of_the_windows_it_keeps() {
        let saved = [saved("ed", "ed.desktop", 0)];
        let group = SavedTabs {
            marks: ["a", "x", "b"].map(mark).to_vec(),
            ..tabs(&["ed", "unknown", "ed"], 0, 0)
        };
        assert_eq!(pick_tabs(&[group], &saved)[0].marks, ["a", "b"].map(mark));
    }

    #[test]
    fn a_closed_member_leaves_its_slot_empty_and_the_rest_still_join() {
        let t = Instant::now();
        let mut p = PendingTabs::new(&[tabs(&["a", "b", "c"], 0, 0)], &[], t);
        assert_eq!(p.claim("a", mark(""), 1, t), Claim::First);
        p.forget(1);
        assert_eq!(p.claim("b", mark(""), 2, t), Claim::First);
        assert_eq!(
            p.claim("a", mark(""), 7, t),
            Claim::None,
            "a's slot is gone"
        );
        assert_eq!(
            p.claim("c", mark(""), 3, t),
            Claim::Join {
                target: 2,
                before: None,
                show: None
            }
        );
        assert_eq!(
            p.claim("c", mark(""), 4, t),
            Claim::None,
            "the group is done"
        );
    }

    #[test]
    fn each_group_opens_in_its_own_frame() {
        let t = Instant::now();
        let saved = [
            SavedTabs {
                frame: Some(frame("DP-1", 10, false)),
                ..tabs(&["foot", "foot"], 0, 0)
            },
            SavedTabs {
                frame: Some(frame("HDMI-A-1", 300, true)),
                ..tabs(&["foot", "foot"], 1, 1)
            },
            tabs(&["gimp", "foot"], 0, 0),
        ];
        let mut p = PendingTabs::new(&saved, &[], t);
        assert_eq!(
            p.frame("foot", mark(""), t),
            Some(&frame("DP-1", 10, false))
        );
        p.claim("foot", mark(""), 1, t);
        p.claim("foot", mark(""), 2, t);
        assert_eq!(
            p.frame("foot", mark(""), t),
            Some(&frame("HDMI-A-1", 300, true)),
            "the first group is full: the next foot opens in the second's frame"
        );
        p.claim("foot", mark(""), 3, t);
        p.claim("foot", mark(""), 4, t);
        assert_eq!(
            p.frame("foot", mark(""), t),
            None,
            "a group saved without a frame"
        );
        assert_eq!(p.frame("gimp", mark(""), t), None);
        let late = t + DESKTOP_WINDOW + Duration::from_secs(1);
        let p = PendingTabs::<u32>::new(&saved, &[], t);
        assert_eq!(p.frame("foot", mark(""), late), None);
    }

    #[test]
    fn saved_tabs_without_a_frame_still_load() {
        #[derive(Deserialize)]
        struct Wrap {
            session_tabs: Vec<SavedTabs>,
        }
        let old: Wrap = toml::from_str(
            "[[session_tabs]]\napps = [\"foot\", \"foot\"]\nshown = 1\ndesktop = 0\n",
        )
        .unwrap();
        assert_eq!(old.session_tabs, [tabs(&["foot", "foot"], 1, 0)]);
    }

    #[test]
    fn regrouping_ends_with_the_restore_window() {
        let t = Instant::now();
        let late = t + DESKTOP_WINDOW + Duration::from_secs(1);
        let mut p = PendingTabs::new(&[tabs(&["a", "b"], 0, 1)], &[], t);
        assert_eq!(p.claim("a", mark(""), 1, t), Claim::First);
        assert_eq!(p.desktop("b", mark(""), late), None);
        assert_eq!(p.claim("b", mark(""), 2, late), Claim::None);
        assert_eq!(
            PendingTabs::<u32>::default().claim("a", mark(""), 1, t),
            Claim::None
        );
    }

    #[test]
    fn saved_apps_round_trip_through_toml() {
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct Wrap {
            session: Vec<SavedApp>,
        }
        let w = Wrap {
            session: vec![saved("foot", "foot.desktop", 2)],
        };
        let text = toml::to_string(&w).unwrap();
        assert_eq!(toml::from_str::<Wrap>(&text).unwrap(), w);
        let old: Wrap =
            toml::from_str("[[session]]\napp_id = \"foot\"\nentry = \"foot.desktop\"\n").unwrap();
        assert_eq!(old.session[0].desktop, 0);
        let old: Wrap = toml::from_str(
            "[[session]]\napp_id = \"foot\"\nentry = \"foot.desktop\"\n[[session.windows]]\ntitle = \"a\"\n",
        )
        .unwrap();
        let w = &old.session[0].windows[0];
        assert_eq!(
            (w.task, w.active, w.mark),
            (0, false, TitleMark::default()),
            "a window saved with its title and without a rank"
        );
    }

    #[test]
    fn the_running_sessions_list_is_saved_on_the_timer_once_restored_windows_are_back() {
        let mut h = crate::harness::Harness::new();
        assert!(h.state.config.session.restore, "restore is on by default");
        h.state.app_index = vec![app("foot", "foot", None)];
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "foot", 300, 200);
        let foot = saved("foot", "foot.desktop", 0);
        h.state.session.restoring = Pending::new(&[&foot], &[], Instant::now());
        h.state.session.started = true;
        h.state.session.owe();
        h.run_for(100);
        assert!(
            h.state.session.apps.is_empty(),
            "nothing is saved while foot is awaited"
        );

        h.state
            .session
            .restoring
            .mapped("foot", &shown(None, ""), Instant::now());
        let queued = crate::state::QUEUED.with(|n| n.get());
        h.run_for(100);
        let ids: Vec<&str> = (h.state.session.apps.iter())
            .map(|a| a.app_id.as_str())
            .collect();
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
        assert!(
            h.state.session.save_timer.is_none(),
            "restore off arms nothing"
        );
        h.state.config.session.restore = true;
        restore_changed(&mut h.state);
        settle(&mut h.state);
        assert!(h.state.session.save_timer.is_some(), "turned on, it arms");
        h.state.config.session.restore = false;
        let passes = h.state.session.passes;
        restore_changed(&mut h.state);
        assert!(h.state.session.save_timer.is_none(), "turned off, it stops");
        assert_eq!(
            h.state.session.passes,
            passes + 1,
            "turned off, the list is emptied at once"
        );
    }

    #[test]
    fn an_idle_session_takes_no_pass_and_a_mapped_window_takes_one() {
        let mut h = crate::harness::Harness::new();
        h.state.app_index = vec![app("foot", "foot", None)];
        h.output("TEST-1", 1024, 768);
        restore(&mut h.state, &[]);
        h.run_for(100);
        let passes = h.state.session.passes;
        h.run_for(200);
        assert_eq!(h.state.session.passes, passes, "idle turns take no pass");
        assert!(h.state.session.save_timer.is_none(), "nothing is armed");

        let mut c = h.connect();
        h.map_toplevel(&mut c, "foot", 300, 200);
        h.run_for(100);
        let ids: Vec<&str> = (h.state.session.apps.iter())
            .map(|a| a.app_id.as_str())
            .collect();
        assert_eq!(ids, ["foot"]);
        let passes = h.state.session.passes;
        h.run_for(200);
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
        h.run_for(100);
        let passes = h.state.session.passes;
        let title_to = |c: &crate::harness::TestClient, title: &str| {
            c.side.shells[t.shell].toplevel.set_title(title.into());
        };
        let saved = |h: &crate::harness::Harness, title: &str| {
            let s = &h.state.session;
            s.apps[0].windows[0].mark == s.mark(title)
        };

        title_to(&c, "one");
        h.roundtrip(&mut c);
        h.dispatch();
        assert!(h.state.session.save_timer.is_none(), "the same title");

        for n in 0..5 {
            title_to(&c, &format!("spin {n}"));
            h.roundtrip(&mut c);
            h.run_for(25);
        }
        assert_eq!(h.state.session.passes, passes, "titles wait");
        assert!(saved(&h, "one"));
        h.run_for(200);
        assert_eq!(h.state.session.passes, passes + 1, "then one pass");
        assert!(saved(&h, "spin 4"));

        title_to(&c, "last");
        h.roundtrip(&mut c);
        h.dispatch();
        h.state.session.owe();
        h.run_for(60);
        assert!(saved(&h, "last"), "another change saves soon, titles too");
        h.run_for(300);
        assert_eq!(h.state.session.passes, passes + 2, "and once");
    }

    #[test]
    fn a_restore_before_the_owed_app_index_waits_for_it_and_keeps_the_saved_list() {
        let mut h = crate::harness::Harness::new();
        h.state.apps_watch = crate::appindex::AppIndexWatch::new(true);
        h.state.session.apps = vec![saved("foot", "foot.desktop", 0)];
        crate::spawn::record();
        restore(&mut h.state, &[]);
        assert!(crate::spawn::recorded().is_empty(), "nothing starts yet");
        assert!(!h.state.session.started, "the save timer takes nothing");
        end(&mut h.state);
        assert_eq!(h.state.session.apps.len(), 1, "a log off keeps the list");
        crate::appindex::indexed(&mut h.state, vec![app("foot", "foot", None)]);
        assert_eq!(crate::spawn::recorded().len(), 1, "foot starts");
        assert!(h.state.session.started);
    }

    #[test]
    fn a_restore_held_past_the_bound_starts_nothing_and_a_log_off_saves_the_open_windows() {
        let mut h = crate::harness::Harness::new();
        h.state.apps_watch = crate::appindex::AppIndexWatch::new(true);
        h.output("TEST-1", 1024, 768);
        h.state.session.apps = vec![saved("foot", "foot.desktop", 0)];
        crate::spawn::record();
        restore(&mut h.state, &[]);
        h.run_for(RESTORE_HOLD.as_millis() as u64 + 200);
        assert!(h.state.session.held.is_none(), "the hold ran out");
        assert!(h.state.session.started, "the save timer takes the session");
        end(&mut h.state);
        assert_eq!(
            h.state.session.apps.len(),
            1,
            "before the app index lands, a log off keeps the list"
        );
        let apps = vec![app("foot", "foot", None), app("calc", "calc", None)];
        crate::appindex::indexed(&mut h.state, apps);
        assert!(crate::spawn::recorded().is_empty(), "foot does not start");
        let mut c = h.connect();
        h.map_toplevel(&mut c, "calc", 300, 200);
        end(&mut h.state);
        let ids: Vec<&str> = (h.state.session.apps.iter())
            .map(|a| a.app_id.as_str())
            .collect();
        assert_eq!(ids, ["calc"], "a log off saves the window open then");
    }

    #[test]
    fn a_restore_that_gave_up_keeps_the_saved_list_until_a_window_is_saved() {
        let mut h = crate::harness::Harness::new();
        h.state.apps_watch = crate::appindex::AppIndexWatch::new(true);
        h.output("TEST-1", 1024, 768);
        h.state.session.apps = vec![saved("foot", "foot.desktop", 0)];
        crate::spawn::record();
        restore(&mut h.state, &[]);
        h.run_for(RESTORE_HOLD.as_millis() as u64 + 200);
        let apps = vec![app("foot", "foot", None), app("calc", "calc", None)];
        crate::appindex::indexed(&mut h.state, apps);
        h.run_for(200);
        end(&mut h.state);
        let ids = |h: &crate::harness::Harness| -> Vec<String> {
            (h.state.session.apps.iter())
                .map(|a| a.app_id.clone())
                .collect()
        };
        assert_eq!(ids(&h), ["foot"], "no window open keeps the last list");
        let mut c = h.connect();
        let calc = h.map_toplevel(&mut c, "calc", 300, 200);
        end(&mut h.state);
        assert_eq!(ids(&h), ["calc"], "the window open then replaces it");
        c.destroy(calc);
        h.roundtrip(&mut c);
        end(&mut h.state);
        assert!(
            ids(&h).is_empty(),
            "once a window was saved, none open saves none"
        );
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
        h.state.session.apps = vec![
            saved("foot", "foot.desktop", 0),
            saved("calc", "calc.desktop", 0),
            ed,
        ];
        crate::spawn::record();
        restore(&mut h.state, &[]);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "foot", 300, 200);
        h.map_toplevel(&mut c, "ed", 300, 200);
        let apps = ["foot", "calc", "ed"].map(|a| app(a, a, None)).to_vec();
        crate::appindex::indexed(&mut h.state, apps);
        assert_eq!(
            crate::spawn::recorded(),
            ["calc", "ed"],
            "the open foot does not start again, and ed starts for one of its two windows"
        );
        assert!(h.state.session.started);
    }

    #[test]
    fn a_restore_after_the_owed_app_index_landed_runs_at_once() {
        let mut h = crate::harness::Harness::new();
        h.state.apps_watch = crate::appindex::AppIndexWatch::new(true);
        h.state.session.apps = vec![saved("foot", "foot.desktop", 0)];
        crate::spawn::record();
        crate::appindex::indexed(&mut h.state, vec![app("foot", "foot", None)]);
        assert!(crate::spawn::recorded().is_empty());
        restore(&mut h.state, &[]);
        assert_eq!(crate::spawn::recorded().len(), 1, "foot starts");
        assert!(h.state.session.started);
    }

    #[test]
    fn a_restored_app_with_a_working_folder_waits_for_a_start_thread() {
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.env.refuses_programs = true;
        let id = "reprise-test-restore-in-folder";
        h.state.app_index = vec![AppEntry {
            path: Some(std::env::temp_dir()),
            ..app(id, id, None)
        }];
        h.state.session.apps = vec![saved(id, &format!("{id}.desktop"), 0)];
        h.state.fsjobs.hold_folder_start_threads(true);
        restore_now(&mut h.state, &[]);
        assert_eq!(
            h.state.fsjobs.folder_starts_waiting(),
            1,
            "it waits for a thread"
        );
        assert!(!crate::spawn::refused(id), "it was not started on the loop");
        h.state.fsjobs.hold_folder_start_threads(false);
        h.until("the start", |_| crate::spawn::refused(id));
    }

    #[test]
    fn a_restore_that_never_finished_starts_nothing_at_the_next_start() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.app_index = vec![app("foot", "foot", None), app("calc", "calc", None)];
        h.state.session.apps = vec![saved("foot", "foot.desktop", 0)];
        h.state.session.restore_unfinished = true;
        let queued = crate::state::QUEUED.with(|n| n.get());
        crate::spawn::record();
        restore(&mut h.state, &[]);
        assert!(
            !h.state.session.restoring.waiting(Instant::now()),
            "foot is not started"
        );
        assert!(!h.state.session.restore_marked);
        assert_eq!(
            crate::state::QUEUED.with(|n| n.get()),
            queued,
            "the mark stays with the list"
        );
        let ids = |h: &crate::harness::Harness| -> Vec<String> {
            (h.state.session.apps.iter())
                .map(|a| a.app_id.clone())
                .collect()
        };
        save(&mut h.state);
        assert_eq!(ids(&h), ["foot"], "the list outlives an empty desktop");
        assert!(h.state.session.restore_unfinished);
        let (_, said) = crate::notifyview::last_own_text(&h.state).expect("the notice");
        assert_eq!(said, tr!("pow-not-opened-unfinished"));

        let mut c = h.connect();
        h.map_toplevel(&mut c, "calc", 300, 200);
        save(&mut h.state);
        assert_eq!(ids(&h), ["calc"]);
        assert!(!h.state.session.restore_unfinished, "the list is new");
        let notice = crate::notifyview::last_own(&h.state);
        crate::notifyview::invoke(&mut h.state, notice, "open");
        assert_eq!(crate::spawn::recorded(), ["foot"], "Open Them starts it");
        assert_eq!(ids(&h), ["calc", "foot"], "and a log off now keeps both");
    }

    #[test]
    fn an_end_inside_the_restore_wait_keeps_the_programs_still_starting() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.app_index = vec![app("foot", "foot", None), app("calc", "calc", None)];
        h.state.session.apps = vec![
            saved_on("foot", "foot.desktop", &[0]),
            saved_on("calc", "calc.desktop", &[1]),
        ];
        h.state.session.tabs = vec![tabs(&["foot", "calc"], 0, 0)];
        let zone = |zone, app: &str| crate::sessionsnap::SavedZone {
            zone,
            app: app.into(),
            mark: TitleMark::default(),
        };
        h.state.session.snaps = vec![SavedSnap {
            monitor: "Gone|1|1".into(),
            desktop: 0,
            columns: true,
            bands: vec![(1.0, 1), (1.0, 1)],
            members: vec![zone(1, "calc")],
        }];
        crate::spawn::record();
        restore(&mut h.state, &[]);
        let kept = |h: &mut crate::harness::Harness| {
            end(&mut h.state);
            let s = &h.state.session;
            let apps = s.apps.iter().map(|a| a.app_id.clone());
            (apps.collect::<Vec<_>>(), s.tabs.len(), s.snaps.len())
        };
        let mut c = h.connect();
        h.map_toplevel(&mut c, "foot", 300, 200);
        let (apps, tabs, snaps) = kept(&mut h);
        assert_eq!(apps, ["foot", "calc"], "calc has no window yet");
        assert_eq!((tabs, snaps), (1, 1), "nor have its groups");
        assert_eq!(h.state.session.apps[1].windows[0].desktop, 1);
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
        h.state.session.restoring = Pending::new(&[&foot], &[], Instant::now());
        h.state.session.restore_marked = true;
        h.state.session.started = true;
        h.state.session.owe();
        h.run_for(60);
        assert!(h.state.session.restore_marked, "kept while foot is awaited");
        h.state
            .session
            .restoring
            .mapped("foot", &shown(None, ""), Instant::now());
        h.run_for(60);
        assert!(!h.state.session.restore_marked);
    }

    #[test]
    fn an_end_inside_the_restore_wait_clears_the_mark() {
        let mut h = crate::harness::Harness::new();
        let foot = saved("foot", "foot.desktop", 0);
        h.state.session.restoring = Pending::new(&[&foot], &[], Instant::now());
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
        let mut c = h.connect();
        let foot = h.map_toplevel(&mut c, "foot", 300, 200);
        let calc = h.map_toplevel(&mut c, "calc", 300, 200);
        h.run_for(100);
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
        h.run_for(100);
        assert_eq!(
            saved_ids(),
            ["foot"],
            "foot closed for the signal and stays"
        );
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
            let zero = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            let taken = libc::sigtimedwait(&set, std::ptr::null_mut(), &zero);
            libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
            taken
        };
        assert_eq!(taken, libc::SIGTERM);
        crate::sessionend::quit(&mut h.state);
        assert_eq!(
            saved_ids(),
            ["foot", "calc"],
            "calc closed as the signal came, before the loop read it"
        );
    }
}
