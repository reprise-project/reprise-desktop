//! What survives a restart without living in the config. A save rewrites only the keys it owns,
//! leaving the rest of the file as it is.

use crate::taskbar::Bands;
use reprisebus::mutex::lock;
use reprisexdg::worker::Queue;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use toml::Value;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Persisted {
    /// Absent means locked, the default.
    pub taskbar_locked: Option<bool>,
    pub bands: Bands,
    /// Toolbars > Quick Launch; absent means shown.
    pub quicklaunch_shown: Option<bool>,
    pub auto_arrange: bool,
    pub desktop_sort: crate::desktop::ArrangeBy,
    /// Desktop icon file name, or `desktop::Kind::system_key`, to its grid cell (column, row).
    pub desktop_cells: BTreeMap<String, (i32, i32)>,
    /// Keyed as `desktop_cells`; an icon absent stands on the primary output.
    pub desktop_screens: BTreeMap<String, crate::outputset::MonitorId>,
    /// Commands typed into Run, newest first.
    pub run_history: Vec<String>,
    /// Labels after an F2 rename, by `system_icons` name; absent means the default label.
    pub system_icon_names: BTreeMap<String, String>,
    /// The apps open when the last session ended, started again at login.
    pub session: Vec<crate::session::SavedApp>,
    pub session_tabs: Vec<crate::session::SavedTabs>,
    pub session_snaps: Vec<crate::sessionsnap::SavedSnap>,
    /// What the session's title marks were made with ([`crate::session::TitleMark`]).
    pub session_salt: Option<crate::session::TitleSalt>,
    /// Desktop file ids.
    pub start_pins: Vec<String>,
    /// The default web browser, which is pinned unasked.
    pub start_browser_unpinned: bool,
    /// Desktop file ids, newest first.
    pub launches: Vec<String>,
    /// Files, by desktop file id (`jumppins`).
    pub jump_pins: crate::jumppins::JumpPins,
    /// The tray Customize dialog's choices, by tray item key.
    pub tray_icons: BTreeMap<String, crate::tray::Remembered>,
    /// Tray item keys left to right, as the user arranged them.
    pub tray_row: Vec<String>,
    /// The filter `color-filter` turns back on, by its config name.
    pub color_filter_last: Option<String>,
    /// Set at lock, cleared at unlock: a restart after a crash while it is set starts locked.
    pub screen_locked: bool,
    /// Set while restored apps' first windows are awaited: a start that finds it set restores
    /// nothing, so an app whose window ends the compositor is not started into it again.
    pub session_restoring: bool,
}

/// In tests a file of the test process's own, or the test thread's `OWN_PATH`.
pub fn path() -> PathBuf {
    #[cfg(test)]
    return OWN_PATH
        .with_borrow(Clone::clone)
        .unwrap_or_else(|| crate::harness::scratch().join("state.toml"));
    #[cfg(not(test))]
    repriseconf::state_path()
}

/// A key that does not parse falls back to its default, and the file is copied to `state.toml.bad`.
pub fn load() -> Persisted {
    load_from(&path())
}

pub fn load_from(path: &Path) -> Persisted {
    try_load_from(path).unwrap_or_default()
}

/// [`load_from`], Err when the file is there and does not read: a mount that stopped answering.
pub fn try_load_from(path: &Path) -> std::io::Result<Persisted> {
    let mut p = read_from(path)?;
    p.rename_system_icons();
    Ok(p)
}

/// `path`'s text; empty when there is none, or when it is not UTF-8 (no parse would take it).
pub fn text_of(path: &Path) -> std::io::Result<String> {
    use std::io::ErrorKind::{InvalidData, NotFound};
    match std::fs::read_to_string(path) {
        Err(e) if matches!(e.kind(), NotFound | InvalidData) => Ok(String::new()),
        read => read,
    }
}

/// A state file this session read. A save of what the file holds takes one, so none goes out over
/// a file not read yet (`startread`); `State::state_read` gives it.
#[derive(Clone, Copy)]
pub struct Read(());

impl Read {
    pub fn of(persisted: Option<&Persisted>) -> Option<Read> {
        persisted.map(|_| Read(()))
    }
}

impl Persisted {
    fn rename_system_icons(&mut self) {
        let names = std::mem::take(&mut self.system_icon_names);
        for (name, label) in names {
            if let Some(name) = repriseconf::system_icons::current(&name) {
                self.system_icon_names.insert(name.to_string(), label);
            }
        }
    }
}

fn read_from(path: &Path) -> std::io::Result<Persisted> {
    let parsed = match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Persisted::default()),
        read => String::from_utf8(read?).map_err(|_| "not UTF-8".to_string()),
    };
    let (p, dropped) = match parsed.and_then(|text| parse_lenient(&text)) {
        Ok((p, dropped)) if dropped.is_empty() => return Ok(p),
        Ok((p, dropped)) => (p, dropped),
        Err(e) => (Persisted::default(), vec![("the file".to_string(), e)]),
    };
    for (key, e) in &dropped {
        log::warn!("state {}: {key}: {e}; using its default", path.display());
    }
    // A copy rather than a rename: `load` runs more than once per login.
    let bad = path.with_extension("toml.bad");
    if let Err(e) = std::fs::copy(path, &bad) {
        log::warn!("state: could not keep {}: {e}", bad.display());
    }
    Ok(p)
}

/// Every key that fails on its own (top-level, or one inside a table) is left at its default and
/// returned with its error; Err only when `text` is not TOML.
fn parse_lenient(text: &str) -> Result<(Persisted, Vec<(String, String)>), String> {
    use toml::Table;
    let not_toml = |e| repriseconf::config::ParseError::of(text, &e).to_string();
    let mut table: Table = toml::from_str(text).map_err(not_toml)?;
    let parse = |t: Table| -> Result<Persisted, String> {
        t.try_into().map_err(|e: toml::de::Error| e.to_string().trim_end().to_string())
    };
    let alone = |key: &str, value: Value| parse(Table::from_iter([(key.to_string(), value)]));
    let mut dropped = Vec::new();
    for (key, value) in table.iter_mut() {
        let Err(e) = alone(key, value.clone()) else {
            continue;
        };
        match value {
            Value::Table(inner) => inner.retain(|k, v| {
                let one = Value::Table(Table::from_iter([(k.to_string(), v.clone())]));
                let kept = alone(key, one);
                if let Err(e) = &kept {
                    dropped.push((format!("{key}.{k}"), e.clone()));
                }
                kept.is_ok()
            }),
            _ => dropped.push((key.clone(), e)),
        }
    }
    table.retain(|key, _| !dropped.iter().any(|(k, _)| k == key));
    Ok((parse(table)?, dropped))
}

/// Queues a write of `keys`, the rest of the file as it is; none when TOML cannot hold one.
fn save<const N: usize>(keys: [(&str, Result<Value, toml::ser::Error>); N]) {
    let keys = keys.into_iter().map(|(key, v)| Ok((key.to_string(), v?)));
    match keys.collect::<Result<toml::Table, toml::ser::Error>>() {
        Ok(keys) => {
            let path = path();
            run_in_order(move || {
                let mut known = lock(&KNOWN);
                patch(&path, known.entry(path.clone()).or_default(), keys);
            });
        }
        Err(e) => log::warn!("could not serialize: {e}"),
    }
}

pub fn save_desktop(
    (auto_arrange, sort): (bool, crate::desktop::ArrangeBy),
    positions: &BTreeMap<String, (i32, i32)>,
    screens: &BTreeMap<String, crate::outputset::MonitorId>,
) {
    save([
        ("auto_arrange", Ok(auto_arrange.into())),
        ("desktop_sort", Value::try_from(sort)),
        ("desktop_cells", Value::try_from(positions)),
        ("desktop_screens", Value::try_from(screens)),
    ]);
}

/// The apps, tab groups and snap groups the session ended with, and the salt of their title marks.
pub fn save_session(_: Read, salt: crate::session::TitleSalt, lists: &crate::session::Lists) {
    save([
        ("session", Value::try_from(&lists.apps)),
        ("session_tabs", Value::try_from(&lists.tabs)),
        ("session_snaps", Value::try_from(&lists.snaps)),
        ("session_salt", Ok(String::from(salt).into())),
    ]);
}

pub fn save_screen_locked(locked: bool) {
    #[cfg(test)]
    SCREEN_LOCKED.set(Some(locked));
    save([("screen_locked", Ok(locked.into()))]);
}

pub fn save_session_restoring(on: bool) {
    save([("session_restoring", Ok(on.into()))]);
}

/// None, or a name that is not UTF-8, takes the key out.
pub fn save_slideshow_picture(picture: Option<&Path>) {
    let key = repriseconf::SLIDESHOW_PICTURE;
    match picture.and_then(Path::to_str) {
        Some(p) => save([(key, Ok(p.into()))]),
        None => drop_key(key),
    }
}

pub fn save_color_filter_last(name: &str) {
    save([("color_filter_last", Ok(name.into()))]);
}

pub fn save_dialogs(_: Read, run_history: &[String]) {
    save([("run_history", Value::try_from(run_history))]);
}

/// Takes out a top-level key this build no longer keeps here.
pub fn drop_key(name: &'static str) {
    let path = path();
    run_in_order(move || unpatch(&path, name));
}

fn unpatch(path: &Path, name: &str) {
    if held(path) {
        return;
    }
    if let Err(e) = repriseconf::statefile::drop_key(path, name) {
        log::warn!("state: could not write {}: {e}", path.display());
    }
}

pub fn save_start(_: Read, l: &crate::launches::Launches) {
    let list = |v: &[reprisefs::apps::DesktopId]| -> Value {
        v.iter().map(|id| id.as_str()).collect::<Vec<_>>().into()
    };
    save([
        ("start_pins", Ok(list(&l.pins))),
        ("start_browser_unpinned", Ok(l.browser_unpinned.into())),
        ("launches", Ok(list(&l.recent))),
    ]);
}

pub fn save_jump_pins(_: Read, pins: &crate::jumppins::JumpPins) {
    save([("jump_pins", Value::try_from(pins))]);
}

pub fn save_tray_icons(_: Read, choices: &BTreeMap<String, crate::tray::Remembered>) {
    save([("tray_icons", Value::try_from(choices))]);
}

pub fn save_tray_order(_: Read, order: &crate::tray::Order) {
    save([("tray_row", Value::try_from(order.keys()))]);
}

pub fn save_system_names(names: &BTreeMap<String, String>) {
    save([("system_icon_names", Value::try_from(names))]);
}

impl Persisted {
    pub fn session_lists(&self) -> crate::session::Lists {
        crate::session::Lists {
            apps: self.session.clone(),
            tabs: self.session_tabs.clone(),
            snaps: self.session_snaps.clone(),
        }
    }
}

pub fn save_taskbar(_: Read, locked: bool, bands: Bands, quick_shown: bool) {
    save([
        ("taskbar_locked", Ok(locked.into())),
        ("bands", Value::try_from(bands)),
        ("quicklaunch_shown", Ok(quick_shown.into())),
    ]);
}

/// The saved files the start could neither read nor move aside (`startread::or_lasting`).
static HELD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Saves skip `path` until [`unhold`].
pub fn hold(path: &Path) {
    let mut held = lock(&HELD);
    if !held.iter().any(|p| p == path) {
        held.push(path.to_path_buf());
    }
}

pub fn unhold(path: &Path) {
    let mut held = lock(&HELD);
    held.retain(|p| p != path);
}

/// For the writers, on the writer thread.
pub fn held(path: &Path) -> bool {
    let held = lock(&HELD);
    held.iter().any(|p| p == path)
}

/// Tables of rows that a second session of the same person changes on its own: a save writes only
/// the rows that this session changed.
const BY_ROW: [&str; 5] =
    ["desktop_cells", "desktop_screens", "jump_pins", "system_icon_names", "tray_icons"];

/// The [`BY_ROW`] tables of each state file as this session last read or wrote them.
static KNOWN: Mutex<BTreeMap<PathBuf, toml::Table>> = Mutex::new(BTreeMap::new());

/// Call before the read that the session starts from, so that no row another session writes in
/// between counts as one that this session took out.
pub fn know(path: &Path) {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut known: toml::Table = toml::from_str(&text).unwrap_or_default();
    known.retain(|key, _| BY_ROW.contains(&key));
    lock(&KNOWN).insert(path.to_path_buf(), known);
}

/// A file that is not TOML is replaced, as the next load would read it as the defaults.
fn patch(path: &Path, known: &mut toml::Table, keys: toml::Table) {
    if held(path) {
        return;
    }
    let by_row = BY_ROW.into_iter().filter(|key| keys.contains_key(*key));
    let base: toml::Table = by_row
        .map(|key| {
            let rows = known.get(key).cloned().unwrap_or_else(|| toml::Table::new().into());
            (key.to_string(), rows)
        })
        .collect();
    match repriseconf::statefile::try_save_changes(path, &base, &keys) {
        Ok(()) => known.extend(keys.into_iter().filter(|(key, _)| base.contains_key(key))),
        Err(e) => log::warn!("could not write {}: {e}", path.display()),
    }
}

enum Job {
    Run(Box<dyn FnOnce() + Send>),
    /// A flush's number and its answer.
    Flush(u64, Sender<()>),
}

static WRITER: LazyLock<Queue<Job>> = LazyLock::new(|| Queue::new("statewrite", run));
/// The writes queued and not finished.
static PENDING: AtomicUsize = AtomicUsize::new(0);
/// Jobs finished, flushes included: a flush waits on while this moves.
static DONE: AtomicU64 = AtomicU64::new(0);
/// The flushes queued, and the last one the writer reached.
static FLUSHES: AtomicU64 = AtomicU64::new(0);
static FLUSHED: AtomicU64 = AtomicU64::new(0);
/// The last flush a wait gave up on, and [`DONE`] then. The writer thread is never joined: one
/// stuck in the kernel on a dead mount would hold the exit.
static GIVEN_UP: AtomicU64 = AtomicU64::new(0);
static DONE_AT_GIVE_UP: AtomicU64 = AtomicU64::new(0);

/// How long a flush waits with no write finishing before it gives up on the writer.
pub const FLUSH_WAIT: Duration = Duration::from_secs(3);
/// How long a flush waits on a writer that keeps finishing writes.
pub const FLUSH_MOST: Duration = Duration::from_secs(20);

/// On the writer thread, in order: for a small write whose fsync would stall the event loop.
pub fn run_in_order(work: impl FnOnce() + Send + 'static) {
    #[cfg(test)]
    QUEUED.with(|n| n.set(n.get() + 1));
    PENDING.fetch_add(1, Ordering::AcqRel);
    queue(Job::Run(Box::new(work)));
}

#[cfg(test)]
thread_local! {
    pub(crate) static QUEUED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// For a test that reads back a key other tests write.
    pub(crate) static OWN_PATH: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
    pub(crate) static SCREEN_LOCKED: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

pub fn flush() {
    // In a test, one fsync on a busy disk can outlast FLUSH_WAIT.
    wait_flushed(if cfg!(test) { FLUSH_MOST } else { FLUSH_WAIT }, FLUSH_MOST);
}

/// For the panic hook.
pub fn flush_within(limit: Duration) {
    wait_flushed(limit, limit);
}

/// Gives up after `idle` with no job finished or `most` in all; returns at once while [`stuck`].
fn wait_flushed(idle: Duration, most: Duration) {
    let pending = || PENDING.load(Ordering::Acquire);
    if stuck() {
        let n = pending();
        return log::warn!("state: home still does not answer; {n} queued writes wait on it");
    }
    let (tx, rx) = channel();
    let seq = FLUSHES.fetch_add(1, Ordering::AcqRel) + 1;
    queue(Job::Flush(seq, tx));
    let until = Instant::now() + most;
    loop {
        let done = DONE.load(Ordering::Acquire);
        let left = until.saturating_duration_since(Instant::now());
        match rx.recv_timeout(idle.min(left)) {
            Ok(()) => return,
            Err(RecvTimeoutError::Disconnected) => {
                let n = pending();
                return log::warn!("state: the writer ended; {n} queued writes are lost");
            }
            Err(RecvTimeoutError::Timeout) => {
                let moved = DONE.load(Ordering::Acquire) != done;
                if moved && Instant::now() < until {
                    continue;
                }
                DONE_AT_GIVE_UP.store(DONE.load(Ordering::Acquire), Ordering::Release);
                GIVEN_UP.fetch_max(seq, Ordering::AcqRel);
                let n = pending();
                match moved {
                    true => log::warn!("state: writes still going after {most:?}; {n} left"),
                    false => log::warn!(
                        "state: home did not answer within {idle:?}; {n} queued writes wait on it"
                    ),
                }
                return;
            }
        }
    }
}

/// The writer has neither reached the flush given up on nor finished a job since.
fn stuck() -> bool {
    FLUSHED.load(Ordering::Acquire) < GIVEN_UP.load(Ordering::Acquire)
        && DONE.load(Ordering::Acquire) == DONE_AT_GIVE_UP.load(Ordering::Acquire)
}

/// With no thread to be had, the caller runs `job`.
fn queue(job: Job) {
    if let Err(job) = WRITER.send(job) {
        run(job);
    }
}

/// On drop, so a panicking write counts too.
struct Finished;

impl Drop for Finished {
    fn drop(&mut self) {
        PENDING.fetch_sub(1, Ordering::AcqRel);
        DONE.fetch_add(1, Ordering::AcqRel);
    }
}

fn run(job: Job) {
    match job {
        Job::Run(work) => {
            let _finished = Finished;
            work();
        }
        Job::Flush(seq, done) => {
            FLUSHED.fetch_max(seq, Ordering::AcqRel);
            DONE.fetch_add(1, Ordering::AcqRel);
            let _ = done.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;

    #[test]
    fn a_flush_gives_up_on_a_writer_that_finishes_nothing_for_its_wait() {
        use reprisebus::testsession::StoppedMount;
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let dir = scratch("stuck-writer");
        let stopped = StoppedMount::over(&dir);
        OWN_PATH.set(Some(dir.join("state.toml")));
        save_screen_locked(true);
        let started = Instant::now();
        wait_flushed(FLUSH_WAIT, FLUSH_MOST);
        let took = started.elapsed();
        assert!(
            took >= FLUSH_WAIT && took < FLUSH_MOST,
            "the flush gives up after FLUSH_WAIT, took {took:?}"
        );
        assert_eq!(PENDING.load(Ordering::Acquire), 1, "the write still waits");
        assert!(
            reprisebus::testbus::quickest(flush) < FLUSH_WAIT,
            "a later flush waits on nothing"
        );
        drop(stopped);
        reprisebus::testbus::until("the writer goes on once the mount is gone", || !stuck());
    }

    #[test]
    fn a_flush_waits_on_a_slow_writer_while_it_finishes_writes() {
        use std::sync::Arc;
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        let (idle, step) = (Duration::from_secs(1), Duration::from_millis(300));
        let finished = Arc::new(AtomicUsize::new(0));
        for _ in 0..5 {
            let finished = finished.clone();
            run_in_order(move || {
                std::thread::sleep(step);
                finished.fetch_add(1, Ordering::AcqRel);
            });
        }
        wait_flushed(idle, Duration::from_secs(10));
        assert_eq!(finished.load(Ordering::Acquire), 5, "every write landed");
        assert!(!stuck(), "the writer is not given up");
    }

    fn scratch(name: &str) -> PathBuf {
        crate::harness::scratch_dir(&format!("state-{name}"))
    }

    /// What loads after `save` ran in a session that started from a file of `text`.
    fn saved(name: &str, text: &str, save: impl FnOnce()) -> Persisted {
        let dir = scratch(name);
        let path = dir.file("state.toml", text);
        OWN_PATH.set(Some(path.clone()));
        know(&path);
        save();
        flush();
        let back = load_from(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        back
    }

    #[test]
    fn load_drops_only_the_keys_that_fail_and_keeps_the_file_as_bad() {
        let dir = scratch("bad");
        let path = dir.join("state.toml");
        let text = "auto_arrange = \"yes\"\n\
                    [desktop_cells]\n\"Reports\" = [2, 1]\n\"Notes\" = \"oops\"\n";
        std::fs::write(&path, text).unwrap();
        let p = load_from(&path);
        assert_eq!(p.desktop_cells, BTreeMap::from([("Reports".to_string(), (2, 1))]));
        assert!(!p.auto_arrange);
        assert_eq!(std::fs::read_to_string(dir.join("state.toml.bad")).unwrap(), text);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_snap_group_with_a_layout_no_zone_can_be_cut_from_is_not_restored() {
        let path = scratch("bands").join("state.toml");
        let snaps = |bands: &str| {
            let head = "[[session_snaps]]\nmonitor = \"A\"\ndesktop = 0\ncolumns = true\n";
            std::fs::write(&path, format!("{head}bands = {bands}\n")).unwrap();
            load_from(&path).session_snaps.len()
        };
        assert_eq!(snaps("[[1.0, 1], [2.0, 6]]"), 1);
        for bad in ["[]", "[[1.0, 0]]", "[[1.0, 7]]", "[[0.0, 1]]", "[[nan, 1]]", "[[inf, 1]]"] {
            assert_eq!(snaps(bad), 0, "{bad}");
        }
        assert_eq!(snaps(&format!("[{}]", "[1.0, 1], ".repeat(7))), 0);
    }

    #[test]
    fn a_state_file_that_is_not_toml_is_told_without_its_text() {
        let e = parse_lenient("auto_arrange = true\ntitle = \"secret page\n").unwrap_err();
        assert!(e.starts_with("line 2, column "), "{e}");
        assert!(!e.contains("secret"), "{e}");
    }

    #[test]
    fn a_state_file_that_is_not_utf8_loads_as_the_defaults_and_is_kept_as_bad() {
        let dir = scratch("not-utf8");
        let path = dir.join("state.toml");
        let bytes = b"auto_arrange = true\n\xff\xfe\n";
        std::fs::write(&path, bytes).unwrap();
        let p = load_from(&path);
        assert!(!p.auto_arrange);
        assert_eq!(std::fs::read(dir.join("state.toml.bad")).unwrap(), bytes);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_older_files_place_labels_load_under_their_current_names() {
        let mut p = Persisted {
            system_icon_names: BTreeMap::from([
                ("my-documents".to_string(), "Docs".to_string()),
                ("my-network-places".to_string(), "LAN".to_string()),
            ]),
            ..Persisted::default()
        };
        p.rename_system_icons();
        assert_eq!(
            p.system_icon_names,
            BTreeMap::from([("documents".to_string(), "Docs".to_string())])
        );
    }

    #[test]
    fn two_sessions_keep_each_others_rows() {
        let path = scratch("two-sessions").file("state.toml", "[jump_pins]\nold = [\"/o\"]\n");
        let table = |text: &str| toml::from_str::<toml::Table>(text).unwrap();
        let read = || table(&std::fs::read_to_string(&path).unwrap());
        let (mut first, mut second) = (read(), read());
        patch(&path, &mut first, table("[jump_pins]\nold = [\"/o\"]\na = [\"/a\"]\n"));
        patch(&path, &mut second, table("start_pins = [\"b\"]\n[jump_pins]\nb = [\"/b\"]\n"));
        patch(&path, &mut second, table("tray_icons.b.name = \"B\"\n"));
        patch(&path, &mut first, table("tray_icons.a.name = \"A\"\n"));
        assert_eq!(
            read(),
            table(
                "start_pins = [\"b\"]\njump_pins = { a = [\"/a\"], b = [\"/b\"] }\n\
                 tray_icons = { a.name = \"A\", b.name = \"B\" }\n"
            )
        );
    }

    #[test]
    fn the_tray_choices_round_trip_and_keep_the_desktop() {
        use reprisekit::controls::traycustomize::Behaviour;
        let dir = scratch("tray");
        let path = dir.file("state.toml", "auto_arrange = true\n");
        let choices = BTreeMap::from([
            (
                "nm-applet".to_string(),
                crate::tray::Remembered {
                    behaviour: Behaviour::Hide,
                    name: "Network".into(),
                    icon: Some("network-wired".into()),
                    icon_trusted: true,
                    app_id: None,
                    art: Some("phone".into()),
                },
            ),
            (
                "mail".to_string(),
                crate::tray::Remembered {
                    behaviour: Behaviour::Mute,
                    name: "Mail".into(),
                    icon: None,
                    icon_trusted: true,
                    app_id: None,
                    art: None,
                },
            ),
        ]);
        OWN_PATH.set(Some(path.clone()));
        save_tray_icons(Read(()), &choices);
        flush();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[tray_icons.nm-applet]"), "{text}");
        assert!(text.contains("behaviour = \"mute\""), "{text}");
        assert!(text.contains("art = \"phone\""), "{text}");
        let back = load_from(&path);
        assert_eq!(back.tray_icons, choices);
        assert!(back.auto_arrange);
    }

    #[test]
    fn the_tray_order_round_trips_and_a_file_without_it_reads() {
        let dir = scratch("tray-order");
        let path = dir.file("state.toml", "[tray_icons.nm-applet]\nbehaviour = \"hide\"\n");
        assert!(load_from(&path).tray_row.is_empty());
        let mut order = crate::tray::Order::new(vec!["nm-applet".into(), "reprise-sound".into()]);
        order.move_key("reprise-sound", Some("nm-applet"), None);
        OWN_PATH.set(Some(path.clone()));
        save_tray_order(Read(()), &order);
        flush();
        let back = load_from(&path);
        assert_eq!(back.tray_row, ["reprise-sound", "nm-applet"]);
        assert_eq!(back.tray_icons.len(), 1, "the choices stay");
    }

    #[test]
    fn a_session_save_round_trips_and_keeps_the_desktop() {
        let frame = crate::windowrules::Remembered {
            output: "DP-1".into(),
            x: 20,
            y: 30,
            width: 800,
            height: 600,
            maximized: true,
            text_size: 100,
            client: false,
            picked: false,
            asked: None,
        };
        let salt = crate::session::TitleSalt::default();
        let mark = |t: &str| crate::session::TitleMark::of(t, salt);
        let apps = vec![crate::session::SavedApp {
            app_id: "foot".into(),
            entry: "foot.desktop".into(),
            windows: vec![
                crate::session::SavedWindow {
                    reopen: Some("/d/a b.txt".into()),
                    mark: mark("a b.txt"),
                    desktop: 2,
                    frame: Some(frame.clone()),
                    before: Some(frame.clone()),
                    place: crate::session::Place::Zone(0, 2),
                    task: 1,
                    stack: 1,
                    active: true,
                },
                crate::session::SavedWindow {
                    reopen: None,
                    mark: mark("~/notes"),
                    desktop: 1,
                    frame: None,
                    before: None,
                    place: crate::session::Place::Tab(0, 1),
                    ..Default::default()
                },
            ],
        }];
        let work = crate::raster::Rect::new(0, 0, 1920, 1040);
        let tabs = vec![crate::session::SavedTabs {
            shown: 1,
            desktop: 1,
            zone: Some((0, 1)),
            frame: Some(frame),
        }];
        let snaps = vec![crate::sessionsnap::SavedSnap {
            monitor: "Dell|U2720Q|1".into(),
            desktop: 1,
            columns: true,
            bands: vec![(2.0, 1), (1.0, 2)],
            splits: Some(crate::snap::Splits::new(&crate::snap::quarters(), work)),
        }];
        let lists = crate::session::Lists { apps, tabs, snaps };
        let back =
            saved("session", "auto_arrange = true\n", || save_session(Read(()), salt, &lists));
        assert_eq!(back.session_lists(), lists);
        assert_eq!(back.session_salt, Some(salt));
        assert!(back.auto_arrange);
    }

    #[test]
    fn a_session_saved_with_window_titles_still_loads_and_the_next_save_drops_them() {
        let dir = scratch("titled-session");
        let path = dir.join("state.toml");
        let text = r#"
[[session]]
app_id = "foot"
entry = "foot.desktop"
desktop = 1

[[session.windows]]
title = "secret page"
desktop = 2

[[session_tabs]]
apps = ["foot", "foot"]
titles = ["secret page", "~"]
shown = 0
desktop = 1

[[session_snaps]]
monitor = "Dell|U2720Q|1"
desktop = 1
columns = true
bands = [[1.0, 1], [1.0, 1]]

[[session_snaps.members]]
zone = 1
app = "foot"
title = "secret page"
"#;
        std::fs::write(&path, text).unwrap();
        let old = load_from(&path);
        assert!(!path.with_extension("toml.bad").exists(), "every key reads");
        assert_eq!(old.session[0].windows[0].desktop, 2);
        assert!(old.session[0].windows[0].mark.is_empty());
        assert_eq!((old.session_tabs.len(), old.session_snaps.len()), (1, 1));
        assert_eq!(old.session_salt, None);
        let salt = crate::session::TitleSalt::default();
        OWN_PATH.set(Some(path.clone()));
        save_session(Read(()), salt, &old.session_lists());
        flush();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("secret"), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_desktop_save_keeps_the_other_keys() {
        let dir = scratch("patch");
        let path = dir.file(
            "state.toml",
            "desktop_cells_from = \"1059e4e9340c49f8\"\nrun_history = [\"calc\"]\n\
             taskbar_locked = false\n\n[desktop_cells]\nNotes = [4, 0]\n\n\
             [desktop_positions]\nNotes = [6, 0]\n",
        );
        know(&path);
        // As a build of 1 December 2026 wrote it.
        let old = load_from(&path);
        let cells = BTreeMap::from([("Notes".to_string(), (4, 0))]);
        assert_eq!((old.desktop_cells, old.desktop_screens), (cells, BTreeMap::new()));
        let cells = BTreeMap::from([("Reports".to_string(), (2, 1))]);
        let sort = crate::desktop::ArrangeBy::Modified;
        let screens = BTreeMap::from([("Reports".to_string(), "Reprise|Test|7".into())]);
        OWN_PATH.set(Some(path.clone()));
        save_desktop((true, sort), &cells, &screens);
        let names = BTreeMap::from([("documents".to_string(), "Papers".to_string())]);
        save_system_names(&names);
        flush();
        let back = load_from(&path);
        assert!(back.auto_arrange);
        assert_eq!(back.desktop_sort, crate::desktop::ArrangeBy::Modified);
        assert_eq!(back.desktop_cells, cells);
        assert_eq!(back.desktop_screens, screens);
        assert_eq!(back.system_icon_names, names, "a renamed place is kept");
        let table: toml::Table = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(table["taskbar_locked"], toml::Value::Boolean(false));
        assert_eq!(table["run_history"], toml::Value::Array(vec!["calc".into()]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_key_taken_out_leaves_every_other_and_an_absent_one_writes_nothing() {
        let dir = scratch("taken-out");
        let path = dir.join("state.toml");
        let old =
            "run_history = [\"calc\"]\nnot_known_here = 7\nslideshow_picture = \"/p/a.png\"\n";
        std::fs::write(&path, old).unwrap();
        unpatch(&path, "absent");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), old);
        unpatch(&path, "slideshow_picture");
        let left = "run_history = [\"calc\"]\nnot_known_here = 7\n";
        let table = |text: &str| toml::from_str::<toml::Table>(text).unwrap();
        assert_eq!(table(&std::fs::read_to_string(&path).unwrap()), table(left));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_start_save_loads_back_and_keeps_the_other_keys() {
        let l = crate::launches::Launches {
            pins: vec!["a.desktop".parse().unwrap()],
            recent: vec!["b.desktop".parse().unwrap(), "a.desktop".parse().unwrap()],
            browser: None,
            browser_unpinned: true,
        };
        let back = saved("start", "run_history = [\"calc\"]\n", || save_start(Read(()), &l));
        assert_eq!(back.start_pins, ["a.desktop"]);
        assert_eq!(back.launches, ["b.desktop", "a.desktop"]);
        let again = crate::launches::Launches::from_saved(
            &back.start_pins,
            &back.launches,
            back.start_browser_unpinned,
        );
        assert_eq!(again, l);
        assert_eq!(back.run_history, ["calc"]);
    }

    #[test]
    fn jump_pins_save_and_load_back() {
        let mut pins = crate::jumppins::JumpPins::default();
        pins.pin("org.reprise.Notepad.desktop", Path::new("/home/u/todo.txt"));
        let back =
            saved("jump-pins", "run_history = [\"calc\"]\n", || save_jump_pins(Read(()), &pins));
        assert_eq!(back.jump_pins, pins);
        assert_eq!(back.run_history, ["calc"]);
    }

    #[test]
    fn a_taskbar_save_loads_back_and_keeps_the_desktop_keys() {
        let bands = Bands { tasks_first: true, first_width: Some(425) };
        let back = saved("taskbar", "auto_arrange = true\n", || {
            save_taskbar(Read(()), false, bands, false)
        });
        assert_eq!(back.taskbar_locked, Some(false));
        assert_eq!(back.bands, bands);
        assert_eq!(back.quicklaunch_shown, Some(false));
        assert!(back.auto_arrange);
    }
}
