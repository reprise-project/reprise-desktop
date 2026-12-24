//! What survives a restart without living in the config: one small TOML file under
//! `$XDG_STATE_HOME/reprise`. Every field is optional, and a save rewrites only the keys it owns,
//! leaving the rest of the file as it is.

use crate::taskbar::Bands;
use reprisexdg::worker::Queue;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Recycle Bin settings from the state file, before `[recycle_bin]`: read once and moved into
/// `config.toml` (`dialogview::take_saved`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct OldBinSettings {
    pub no_bin: bool,
    pub no_confirm: bool,
}

impl OldBinSettings {
    pub fn policy(self) -> reprisefs::bincap::Policy {
        let mut p = reprisefs::bincap::Policy {
            confirm: !self.no_confirm,
            ..Default::default()
        };
        p.global.remove_immediately = self.no_bin;
        p
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Persisted {
    /// Absent means locked, the default.
    pub taskbar_locked: Option<bool>,
    /// The Quick Launch order an older session kept here, read once into the folder's own order
    /// file (`reprisefs::quicklaunch::ORDER`) and no longer written.
    pub quicklaunch: Vec<String>,
    /// Which taskbar band comes first and how wide it is, once dragged.
    pub bands: Bands,
    /// Toolbars > Quick Launch; absent means shown.
    pub quicklaunch_shown: Option<bool>,
    /// The desktop menu's Auto Arrange; off by default.
    pub auto_arrange: bool,
    /// The desktop's last Arrange Icons By: the order the icons flow in.
    pub desktop_sort: crate::desktop::ArrangeBy,
    /// Desktop icon file name (a system icon's default label) to its grid cell (column, row) at any
    /// text size, for icons that were dragged somewhere; the rest fill in column-major. Absent
    /// until the first desktop layout converts `desktop_positions`.
    pub desktop_cells: Option<BTreeMap<String, (i32, i32)>>,
    /// The [`positions_stamp`] of the `desktop_positions` that `desktop_cells` was converted from.
    /// Another stamp means an older build moved icons since: they convert again.
    pub desktop_cells_from: Option<String>,
    /// The icons' cells as older builds saved them: cells of the 100% grid, mapped to the grown
    /// cell holding their centre. Converted into `desktop_cells` and never written, so an older
    /// build still finds them, as they stood at the update.
    pub desktop_positions: BTreeMap<String, (i32, i32)>,
    /// The output each desktop icon stands on, by the name `desktop_cells` keys it under; an icon
    /// absent stands on the primary output.
    pub desktop_screens: BTreeMap<String, crate::outputset::MonitorId>,
    /// Commands typed into Run, newest first.
    pub run_history: Vec<String>,
    /// A place icon's label after an F2 rename, by its `system_icons` name; absent means the
    /// default label.
    pub system_icon_names: BTreeMap<String, String>,
    /// Recycle Bin Properties as an older session kept it here: moved once into `[recycle_bin]` in
    /// `config.toml`, then dropped (`dialogview::take_saved`).
    pub bin: Option<OldBinSettings>,
    /// The apps open when the last session ended, started again at login.
    pub session: Vec<crate::session::SavedApp>,
    /// The tab groups open when the last session ended, regrouped at login.
    pub session_tabs: Vec<crate::session::SavedTabs>,
    /// The snap groups open when the last session ended, snapped again at login.
    pub session_snaps: Vec<crate::sessionsnap::SavedSnap>,
    /// What the session's title marks were made with ([`crate::session::TitleMark`]).
    pub session_salt: Option<crate::session::TitleSalt>,
    /// The programs pinned to the Start panel, by desktop file id.
    pub start_pins: Vec<String>,
    /// The user unpinned the default web browser from the Start panel.
    pub start_browser_unpinned: bool,
    /// Launched programs' desktop file ids, newest first.
    pub launches: Vec<String>,
    /// The files pinned to each program's jump list, by desktop file id (`jumppins`).
    pub jump_pins: BTreeMap<String, Vec<String>>,
    /// The tray Customize dialog's choices, by tray item key.
    pub tray_icons: BTreeMap<String, crate::tray::Remembered>,
    /// Tray item keys in the order the tray first saw them; the oldest absent key goes first at
    /// the cap. A file without `tray_row` sorts the row by it (`tray::Order::saved`).
    pub tray_order: Vec<String>,
    /// The tray's row of item keys, left to right as the user arranged it.
    pub tray_row: Option<Vec<String>>,
    /// The colour filter `color-filter` last turned off, by its config name: the one it turns back
    /// on.
    pub color_filter_last: Option<String>,
    /// Set at lock, cleared at unlock: a restart after a crash while it is set starts locked.
    pub screen_locked: bool,
    /// Set while restored apps' first windows are awaited: a start that finds it set restores
    /// nothing, so an app whose window ends the compositor is not started into it again.
    pub session_restoring: bool,
}

/// `$XDG_STATE_HOME/reprise/state.toml`; in tests a file of the test process's own, so no test
/// rewrites the user's, or the test thread's `OWN_PATH`.
pub fn path() -> PathBuf {
    #[cfg(test)]
    return OWN_PATH
        .with_borrow(Clone::clone)
        .unwrap_or_else(|| crate::harness::scratch().join("state.toml"));
    #[cfg(not(test))]
    repriseconf::state_path()
}

/// Read the file. A key that does not parse, or a file that is not UTF-8, falls back to its default
/// and the file is copied to `state.toml.bad`.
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
        for (old, new) in [
            ("My Documents", Some("Documents")),
            ("My Computer", Some("Computer")),
            ("My Network Places", None),
        ] {
            for cells in (self.desktop_cells.iter_mut()).chain([&mut self.desktop_positions]) {
                if let Some(cell) = cells.remove(old)
                    && let Some(new) = new
                {
                    cells.entry(new.to_string()).or_insert(cell);
                }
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

/// Where and why a state file is not TOML, with none of its text, which can hold window titles of
/// an older session.
pub(crate) fn not_toml(text: &str) -> String {
    let e = crate::config::parse_error(text, "");
    let (line, column) = e.at.unwrap_or_default();
    format!("line {line}, column {column}: {}", e.message)
}

/// Every key that fails on its own (top-level, or one inside a table) is left at its default and
/// returned with its error; Err ([`not_toml`]) only when `text` is not TOML.
fn parse_lenient(text: &str) -> Result<(Persisted, Vec<(String, String)>), String> {
    use toml::{Table, Value};
    let mut table: Table = toml::from_str(text).map_err(|_| not_toml(text))?;
    let parse = |t: Table| -> Result<Persisted, String> {
        t.try_into()
            .map_err(|e: toml::de::Error| e.to_string().trim_end().to_string())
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

/// Queue a write of the desktop's keys (`auto_arrange`, `desktop_sort`, `desktop_cells`,
/// `desktop_screens` and the stamp `from` of the `desktop_positions` they came from) into the
/// file, leaving every other key as it is.
pub fn save_desktop(
    arrange: (bool, crate::desktop::ArrangeBy),
    positions: &BTreeMap<String, (i32, i32)>,
    screens: &BTreeMap<String, crate::outputset::MonitorId>,
    from: &str,
) {
    let path = path();
    let keys = desktop_keys(arrange, positions, screens, from);
    run_in_order(move || patch(&path, keys));
}

/// Queue a write of the apps, tab groups and snap groups the session ended with (`session`,
/// `session_tabs`, `session_snaps`, and the `session_salt` of their title marks), leaving every
/// other key as it is.
pub fn save_session(
    _: Read,
    salt: crate::session::TitleSalt,
    apps: &[crate::session::SavedApp],
    tabs: &[crate::session::SavedTabs],
    snaps: &[crate::sessionsnap::SavedSnap],
) {
    let path = path();
    let keys = session_keys(salt, apps, tabs, snaps);
    run_in_order(move || patch(&path, keys));
}

/// Queue a write of `screen_locked`, leaving every other key as it is.
pub fn save_screen_locked(locked: bool) {
    #[cfg(test)]
    SCREEN_LOCKED.set(Some(locked));
    let path = path();
    let keys = toml::Table::from_iter([("screen_locked".to_string(), locked.into())]);
    run_in_order(move || patch(&path, keys));
}

/// Queue a write of `session_restoring`, leaving every other key as it is.
pub fn save_session_restoring(on: bool) {
    let path = path();
    let keys = toml::Table::from_iter([("session_restoring".to_string(), on.into())]);
    run_in_order(move || patch(&path, keys));
}

/// Queue a write of [`repriseconf::SLIDESHOW_PICTURE`], or for None (or a name that is not UTF-8)
/// taking it out, leaving every other key as it is.
pub fn save_slideshow_picture(picture: Option<&Path>) {
    let path = path();
    let key = repriseconf::SLIDESHOW_PICTURE;
    match picture.and_then(Path::to_str) {
        Some(p) => {
            let keys = toml::Table::from_iter([(key.to_string(), p.into())]);
            run_in_order(move || patch(&path, keys));
        }
        None => run_in_order(move || unpatch(&path, key)),
    }
}

/// Queue a write of `color_filter_last`, leaving every other key as it is.
pub fn save_color_filter_last(name: &str) {
    let path = path();
    let keys = toml::Table::from_iter([("color_filter_last".to_string(), name.into())]);
    run_in_order(move || patch(&path, keys));
}

fn session_keys(
    salt: crate::session::TitleSalt,
    apps: &[crate::session::SavedApp],
    tabs: &[crate::session::SavedTabs],
    snaps: &[crate::sessionsnap::SavedSnap],
) -> toml::Table {
    match (
        toml::Value::try_from(apps),
        toml::Value::try_from(tabs),
        toml::Value::try_from(snaps),
    ) {
        (Ok(a), Ok(t), Ok(n)) => toml::Table::from_iter([
            ("session".to_string(), a),
            ("session_tabs".to_string(), t),
            ("session_snaps".to_string(), n),
            ("session_salt".to_string(), String::from(salt).into()),
        ]),
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
            log::warn!("state: could not serialize the session: {e}");
            toml::Table::new()
        }
    }
}

/// Queue a write of the dialogs' key (`run_history`) into the file, leaving every other key as it
/// is.
pub fn save_dialogs(_: Read, run_history: &[String]) {
    let path = path();
    let history = toml::Value::Array(run_history.iter().map(|c| c.as_str().into()).collect());
    let keys = toml::Table::from_iter([("run_history".to_string(), history)]);
    run_in_order(move || patch(&path, keys));
}

/// Queue taking the top-level key `name` out of the file, leaving every other key as it is: one
/// this build no longer keeps here.
pub fn drop_key(name: &'static str) {
    let path = path();
    run_in_order(move || unpatch(&path, name));
}

/// Take `name` out of the file at `path`; a file without it, or one that does not parse, is left
/// alone.
fn unpatch(path: &Path, name: &str) {
    if held(path) {
        return;
    }
    let edited = repriseconf::edit(path, |text| {
        let mut table = toml::from_str::<toml::Table>(text).map_err(|_| ())?;
        if table.remove(name).is_none() {
            return Ok(text.to_string());
        }
        drop_unread(&mut table);
        toml::to_string(&table).map_err(|e| log::warn!("state: could not serialize: {e}"))
    });
    if let Err(e) = edited {
        log::warn!("state: could not write {}: {e}", path.display());
    }
}

/// Queue a write of the Start panel's pins and launch history, leaving every other key as it is.
pub fn save_start(_: Read, l: &crate::launches::Launches) {
    let path = path();
    let keys = start_keys(l);
    run_in_order(move || patch(&path, keys));
}

fn start_keys(l: &crate::launches::Launches) -> toml::Table {
    let list = |v: &[reprisefs::apps::DesktopId]| {
        toml::Value::Array(v.iter().map(|s| s.as_str().into()).collect())
    };
    toml::Table::from_iter([
        ("start_pins".to_string(), list(&l.pins)),
        (
            "start_browser_unpinned".to_string(),
            l.browser_unpinned.into(),
        ),
        ("launches".to_string(), list(&l.recent)),
    ])
}

/// Queue a write of the jump lists' pinned files (`jump_pins`), leaving every other key as it is.
pub fn save_jump_pins(_: Read, pins: &crate::jumppins::JumpPins) {
    let path = path();
    let keys = jump_pins_keys(pins);
    run_in_order(move || patch(&path, keys));
}

fn jump_pins_keys(pins: &crate::jumppins::JumpPins) -> toml::Table {
    let files = |v: &[String]| toml::Value::Array(v.iter().map(|f| f.as_str().into()).collect());
    let table: toml::Table = (pins.saved().iter())
        .map(|(id, v)| (id.clone(), files(v)))
        .collect();
    toml::Table::from_iter([("jump_pins".to_string(), table.into())])
}

/// Queue a write of the tray's choices (`tray_icons`), leaving every other key as it is.
pub fn save_tray_icons(_: Read, choices: &BTreeMap<String, crate::tray::Remembered>) {
    let path = path();
    let keys = tray_icons_keys(choices);
    run_in_order(move || patch(&path, keys));
}

fn tray_icons_keys(choices: &BTreeMap<String, crate::tray::Remembered>) -> toml::Table {
    match toml::Table::try_from(choices) {
        Ok(t) => toml::Table::from_iter([("tray_icons".to_string(), t.into())]),
        Err(e) => {
            log::warn!("state: could not serialize the tray choices: {e}");
            toml::Table::new()
        }
    }
}

/// Queue a write of the tray's `tray_row` and `tray_order`, leaving every other key as it is.
pub fn save_tray_order(_: Read, order: &crate::tray::Order) {
    let path = path();
    let keys = tray_order_keys(order);
    run_in_order(move || patch(&path, keys));
}

fn tray_order_keys(order: &crate::tray::Order) -> toml::Table {
    let list =
        |keys: &[String]| toml::Value::Array(keys.iter().map(|k| k.as_str().into()).collect());
    toml::Table::from_iter([
        ("tray_row".to_string(), list(order.keys())),
        ("tray_order".to_string(), list(order.seen())),
    ])
}

/// Queue a write of the place icons' renamed labels (`system_icon_names`), leaving every other key
/// as it is.
pub fn save_system_names(names: &BTreeMap<String, String>) {
    let path = path();
    let keys = system_names_keys(names);
    run_in_order(move || patch(&path, keys));
}

fn system_names_keys(names: &BTreeMap<String, String>) -> toml::Table {
    let names: toml::Table = names
        .iter()
        .map(|(k, v)| (k.clone(), toml::Value::String(v.clone())))
        .collect();
    toml::Table::from_iter([("system_icon_names".to_string(), names.into())])
}

/// A stamp of an older build's `desktop_positions`, the same in every build: FNV-1a over its
/// entries in key order, in hex.
pub fn positions_stamp(positions: &BTreeMap<String, (i32, i32)>) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (name, (c, r)) in positions {
        for b in name
            .bytes()
            .chain([0])
            .chain(c.to_le_bytes())
            .chain(r.to_le_bytes())
        {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

impl Persisted {
    /// The desktop icons' cells to start from, and whether they are still `desktop_positions`'
    /// 100% cells to convert: so when `desktop_cells` is absent or came from other
    /// `desktop_positions` than the file holds now.
    pub fn desktop_cells_or_old(&mut self) -> (BTreeMap<String, (i32, i32)>, bool) {
        let stamp = positions_stamp(&self.desktop_positions);
        match self.desktop_cells.take() {
            Some(cells) if self.desktop_cells_from.as_deref() == Some(&stamp) => (cells, false),
            _ => (self.desktop_positions.clone(), true),
        }
    }
}

fn desktop_keys(
    (auto_arrange, sort): (bool, crate::desktop::ArrangeBy),
    positions: &BTreeMap<String, (i32, i32)>,
    screens: &BTreeMap<String, crate::outputset::MonitorId>,
    from: &str,
) -> toml::Table {
    let screens: toml::Table = (screens.iter())
        .map(|(name, id)| (name.clone(), toml::Value::String(id.0.clone())))
        .collect();
    let cells: toml::Table = positions
        .iter()
        .map(|(name, &(col, row))| {
            let cell = toml::Value::Array(vec![col.into(), row.into()]);
            (name.clone(), cell)
        })
        .collect();
    toml::Table::from_iter([
        ("auto_arrange".to_string(), auto_arrange.into()),
        ("desktop_sort".to_string(), sort_key(sort)),
        ("desktop_cells".to_string(), cells.into()),
        ("desktop_screens".to_string(), screens.into()),
        ("desktop_cells_from".to_string(), from.into()),
    ])
}

fn sort_key(sort: crate::desktop::ArrangeBy) -> toml::Value {
    toml::Value::try_from(sort).unwrap_or_else(|e| {
        log::warn!("state: could not serialize the desktop sort: {e}");
        "name".into()
    })
}

/// Queue a write of the taskbar's keys (`taskbar_locked`, `bands`, `quicklaunch_shown`) into the
/// file, leaving every other key as it is.
pub fn save_taskbar(_: Read, locked: bool, bands: Bands, quick_shown: bool) {
    let path = path();
    let keys = taskbar_keys(locked, bands, quick_shown);
    run_in_order(move || patch(&path, keys));
}

fn taskbar_keys(locked: bool, bands: Bands, quick_shown: bool) -> toml::Table {
    let bands = toml::Value::try_from(bands).unwrap_or_else(|e| {
        log::warn!("state: could not serialize the bands: {e}");
        toml::Table::new().into()
    });
    toml::Table::from_iter([
        ("taskbar_locked".to_string(), locked.into()),
        ("bands".to_string(), bands),
        ("quicklaunch_shown".to_string(), quick_shown.into()),
    ])
}

/// The saved files the start could neither read nor move aside (`startread::or_lasting`).
static HELD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Keeps every later save off `path` until [`unhold`].
pub fn hold(path: &Path) {
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    if !held.iter().any(|p| p == path) {
        held.push(path.to_path_buf());
    }
}

/// Lets saves onto `path` again, once it read.
pub fn unhold(path: &Path) {
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    held.retain(|p| p != path);
}

/// Whether [`hold`] keeps saves off `path`: its writers check on the writer thread and skip it.
pub fn held(path: &Path) -> bool {
    let held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    held.iter().any(|p| p == path)
}

/// Set `keys` in `path` under [`repriseconf::edit`]'s lock, which Welcome's flag takes too. A file
/// that is not TOML is replaced, as the next load would read it as the defaults.
fn patch(path: &Path, keys: toml::Table) {
    if held(path) {
        return;
    }
    let edited = repriseconf::edit_or_reset(path, |text| {
        let mut table: toml::Table = toml::from_str(text).unwrap_or_default();
        table.extend(keys);
        drop_unread(&mut table);
        toml::to_string(&table).map_err(|e| log::warn!("state: could not serialize: {e}"))
    });
    if let Err(e) = edited {
        log::warn!("state: could not write {}: {e}", path.display());
    }
}

/// Takes out an older build's window places, which nothing reads: `windows.toml` (`keptframes`)
/// holds them. Every other key stays, also one this build does not know.
fn drop_unread(table: &mut toml::Table) {
    table.remove("window_geometry");
}

enum Job {
    Run(Box<dyn FnOnce() + Send>),
    /// A flush's number and its answer.
    Flush(u64, Sender<()>),
}

static WRITER: LazyLock<Queue<Job>> = LazyLock::new(|| Queue::new("statewrite", run));
/// The writes queued and not finished.
static PENDING: AtomicUsize = AtomicUsize::new(0);
/// The jobs the writer finished, flushes included: a flush waits on while this moves.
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

/// Run `work` (a small file write that fsyncs) on the writer thread, after the work queued before
/// it, so it does not stall the event loop.
pub fn run_in_order(work: impl FnOnce() + Send + 'static) {
    #[cfg(test)]
    QUEUED.with(|n| n.set(n.get() + 1));
    PENDING.fetch_add(1, Ordering::AcqRel);
    queue(Job::Run(Box::new(work)));
}

#[cfg(test)]
thread_local! {
    /// Writes this test thread queued.
    pub(crate) static QUEUED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// A state file of this test thread's own, for a test that reads back a key other tests write.
    pub(crate) static OWN_PATH: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
    /// The last `screen_locked` this test thread queued.
    pub(crate) static SCREEN_LOCKED: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

/// Waits until every write queued so far is on disk, while the writer finishes one at least every
/// [`FLUSH_WAIT`] and for [`FLUSH_MOST`] in all.
pub fn flush() {
    wait_flushed(FLUSH_WAIT, FLUSH_MOST);
}

/// `flush` waiting at most `limit` in all: from the panic hook.
pub fn flush_within(limit: Duration) {
    wait_flushed(limit, limit);
}

/// Gives up after `idle` with no job finished or `most` in all, and waits on nothing while a
/// flush given up on is still unreached and the writer has finished nothing since.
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

/// A flush gave up on the writer, which has neither reached that flush nor finished a job since.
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

/// Counts a write finished as it ends, a panicking one included.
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

    #[test]
    fn the_old_state_file_settings_become_a_policy_for_every_drive() {
        let p = OldBinSettings {
            no_bin: true,
            no_confirm: true,
        }
        .policy();
        assert!(!p.confirm && !p.independent);
        assert!(p.global.remove_immediately);
        assert_eq!(p.global.max_percent, 10);
        assert_eq!(
            OldBinSettings::default().policy(),
            reprisefs::bincap::Policy::default()
        );
    }

    #[test]
    fn a_flush_gives_up_on_a_writer_that_finishes_nothing_for_its_wait() {
        use crate::harness::{StoppedMount, in_child_with_mounts};
        if !in_child_with_mounts(
            "state::tests::a_flush_gives_up_on_a_writer_that_finishes_nothing_for_its_wait",
        ) {
            return;
        }
        let dir = scratch("stuck-writer");
        let stopped = StoppedMount::over(&dir);
        OWN_PATH.set(Some(dir.join("state.toml")));
        save_screen_locked(true);
        let started = Instant::now();
        flush();
        let took = started.elapsed();
        assert!(
            took >= FLUSH_WAIT && took < FLUSH_WAIT + Duration::from_secs(1),
            "the flush gives up after FLUSH_WAIT, took {took:?}"
        );
        assert_eq!(PENDING.load(Ordering::Acquire), 1, "the write still waits");
        let again = Instant::now();
        flush();
        assert!(
            again.elapsed() < Duration::from_millis(100),
            "a later flush waits on nothing"
        );
        drop(stopped);
        let until = Instant::now() + Duration::from_secs(5);
        while stuck() {
            assert!(
                Instant::now() < until,
                "the writer goes on once the mount is gone"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_flush_waits_on_a_slow_writer_while_it_finishes_writes() {
        use std::sync::Arc;
        if !crate::harness::in_child(
            "state::tests::a_flush_waits_on_a_slow_writer_while_it_finishes_writes",
        ) {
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
        let dir = std::env::temp_dir().join(format!("reprise-state-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn load_drops_only_the_keys_that_fail_and_keeps_the_file_as_bad() {
        let dir = scratch("bad");
        let path = dir.join("state.toml");
        let text = "auto_arrange = \"yes\"\n\
                    [desktop_positions]\n\"Reports\" = [2, 1]\n\"Notes\" = \"oops\"\n";
        std::fs::write(&path, text).unwrap();
        let p = load_from(&path);
        assert_eq!(
            p.desktop_positions,
            BTreeMap::from([("Reports".to_string(), (2, 1))])
        );
        assert!(!p.auto_arrange);
        assert_eq!(
            std::fs::read_to_string(dir.join("state.toml.bad")).unwrap(),
            text
        );
        std::fs::remove_dir_all(&dir).unwrap();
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
    fn an_older_files_place_icons_load_under_their_current_names() {
        let mut p = Persisted {
            system_icon_names: BTreeMap::from([
                ("my-documents".to_string(), "Docs".to_string()),
                ("my-network-places".to_string(), "LAN".to_string()),
            ]),
            desktop_positions: BTreeMap::from([
                ("My Computer".to_string(), (0, 2)),
                ("My Network Places".to_string(), (0, 3)),
                ("My Documents".to_string(), (1, 0)),
                ("Documents".to_string(), (4, 4)),
            ]),
            ..Persisted::default()
        };
        p.rename_system_icons();
        assert_eq!(
            p.system_icon_names,
            BTreeMap::from([("documents".to_string(), "Docs".to_string())])
        );
        assert_eq!(
            p.desktop_positions,
            BTreeMap::from([
                ("Computer".to_string(), (0, 2)),
                ("Documents".to_string(), (4, 4)),
            ]),
            "a cell already kept under the new label stays"
        );
    }

    #[test]
    fn the_tray_choices_round_trip_and_keep_the_desktop() {
        use reprisekit::controls::traycustomize::Behaviour;
        let dir = scratch("tray");
        let path = dir.join("state.toml");
        std::fs::write(&path, "auto_arrange = true\n").unwrap();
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
        let p = path.clone();
        let c = choices.clone();
        run_in_order(move || patch(&p, tray_icons_keys(&c)));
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
        let path = dir.join("state.toml");
        std::fs::write(&path, "[tray_icons.nm-applet]\nbehaviour = \"hide\"\n").unwrap();
        assert!(load_from(&path).tray_order.is_empty());
        assert_eq!(load_from(&path).tray_row, None);
        let keys = vec!["nm-applet".to_string(), "reprise-sound".into()];
        let mut order = crate::tray::Order::new(keys.clone());
        order.move_key("reprise-sound", Some("nm-applet"), None);
        let p = path.clone();
        run_in_order(move || patch(&p, tray_order_keys(&order)));
        flush();
        let back = load_from(&path);
        assert_eq!(back.tray_order, keys);
        assert_eq!(
            back.tray_row,
            Some(vec!["reprise-sound".into(), "nm-applet".into()])
        );
        assert_eq!(back.tray_icons.len(), 1, "the choices stay");
    }

    #[test]
    fn a_session_save_round_trips_and_keeps_the_desktop() {
        let dir = scratch("session");
        let path = dir.join("state.toml");
        std::fs::write(&path, "auto_arrange = true\n").unwrap();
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
            desktop: 1,
            windows: vec![
                crate::session::SavedWindow {
                    reopen: Some("/d/a b.txt".into()),
                    mark: mark("a b.txt"),
                    desktop: 2,
                    frame: Some(frame.clone()),
                    tabbed: false,
                    snapped: true,
                    task: 1,
                    active: true,
                },
                crate::session::SavedWindow {
                    reopen: None,
                    mark: mark("~/notes"),
                    desktop: 1,
                    frame: None,
                    tabbed: true,
                    snapped: false,
                    ..Default::default()
                },
            ],
        }];
        let tabs = vec![crate::session::SavedTabs {
            apps: vec!["foot".into(), "foot".into()],
            marks: vec![mark("~"), mark("~/src")],
            shown: 1,
            desktop: 1,
            frame: Some(frame),
        }];
        let snaps = vec![crate::sessionsnap::SavedSnap {
            monitor: "Dell|U2720Q|1".into(),
            desktop: 1,
            columns: true,
            bands: vec![(2.0, 1), (1.0, 2)],
            members: vec![crate::sessionsnap::SavedZone {
                zone: 2,
                app: "foot".into(),
                mark: mark("~/src"),
            }],
        }];
        let (p, a, t, n) = (path.clone(), apps.clone(), tabs.clone(), snaps.clone());
        run_in_order(move || patch(&p, session_keys(salt, &a, &t, &n)));
        flush();
        let back = load_from(&path);
        assert_eq!(back.session, apps);
        assert_eq!(back.session_tabs, tabs);
        assert_eq!(back.session_snaps, snaps);
        assert_eq!(back.session_salt, Some(salt));
        assert!(back.auto_arrange);
        std::fs::remove_dir_all(&dir).unwrap();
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
        assert_eq!(old.session_tabs[0].apps.len(), 2);
        assert_eq!(old.session_snaps[0].members[0].zone, 1);
        assert_eq!(old.session_salt, None);
        let salt = crate::session::TitleSalt::default();
        let keys = session_keys(salt, &old.session, &old.session_tabs, &old.session_snaps);
        patch(&path, keys);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("secret"), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_session_saved_one_entry_per_argument_with_loose_titles_still_loads() {
        let dir = scratch("old-session");
        let path = dir.join("state.toml");
        let text = r#"
[[session]]
app_id = "foot"
entry = "foot.desktop"
desktop = 1
loose = ["~", "~"]

[[session.windows]]
reopen = "/d/a.txt"
desktop = 2
"#;
        std::fs::write(&path, text).unwrap();
        let back = load_from(&path);
        let window = crate::session::SavedWindow {
            reopen: Some("/d/a.txt".into()),
            desktop: 2,
            ..Default::default()
        };
        assert_eq!(
            back.session,
            [crate::session::SavedApp {
                app_id: "foot".into(),
                entry: "foot.desktop".into(),
                desktop: 1,
                windows: vec![window],
            }]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The desktop's saves rewrite their keys and keep every other key of the file, those this
    /// build does not read included.
    #[test]
    fn a_desktop_save_keeps_the_other_keys() {
        let dir = scratch("patch");
        let path = dir.join("state.toml");
        std::fs::write(
            &path,
            "taskbar_locked = false\nrun_history = [\"calc\"]\n\
             [desktop_positions]\n\"Old\" = [9, 9]\n",
        )
        .unwrap();
        let cells = BTreeMap::from([("Reports".to_string(), (2, 1))]);
        let p = path.clone();
        let c = cells.clone();
        let sort = crate::desktop::ArrangeBy::Modified;
        let screens = BTreeMap::from([("Reports".to_string(), "Reprise|Test|7".into())]);
        let s = screens.clone();
        run_in_order(move || patch(&p, desktop_keys((true, sort), &c, &s, "0")));
        let names = BTreeMap::from([("documents".to_string(), "Papers".to_string())]);
        let (p, n) = (path.clone(), names.clone());
        run_in_order(move || patch(&p, system_names_keys(&n)));
        flush();
        let back = load_from(&path);
        assert!(back.auto_arrange);
        assert_eq!(back.desktop_sort, crate::desktop::ArrangeBy::Modified);
        assert_eq!(back.desktop_cells, Some(cells));
        assert_eq!(back.desktop_screens, screens);
        assert_eq!(
            back.desktop_positions,
            BTreeMap::from([("Old".to_string(), (9, 9))]),
            "the older builds' cells stay for a downgrade"
        );
        assert_eq!(back.system_icon_names, names, "a renamed place is kept");
        let table: toml::Table = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(table["taskbar_locked"], toml::Value::Boolean(false));
        assert_eq!(
            table["run_history"],
            toml::Value::Array(vec!["calc".into()])
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_next_write_drops_the_old_window_places_and_keeps_every_other_key() {
        let dir = scratch("window-places");
        let path = dir.join("state.toml");
        let old = "run_history = [\"calc\"]\nnot_known_here = 7\nslideshow_picture = \"/p/a.png\"\n\
                   [window_geometry.\"org.example.A\"]\nx = 1\ny = 2\n\
                   [desktop_positions]\n\"Old\" = [9, 9]\n";
        let read = || std::fs::read_to_string(&path).unwrap();
        let mut want: toml::Table = toml::from_str(old).unwrap();
        want.remove("window_geometry");

        std::fs::write(&path, old).unwrap();
        unpatch(&path, "absent");
        assert_eq!(read(), old, "nothing to take out writes nothing");
        patch(
            &path,
            toml::Table::from_iter([("screen_locked".to_string(), true.into())]),
        );
        want.insert("screen_locked".into(), true.into());
        assert_eq!(toml::from_str::<toml::Table>(&read()).unwrap(), want);

        std::fs::write(&path, old).unwrap();
        unpatch(&path, "slideshow_picture");
        want.remove("screen_locked");
        want.remove("slideshow_picture");
        assert_eq!(toml::from_str::<toml::Table>(&read()).unwrap(), want);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// After an update and a downgrade that moved an icon, the cells saved before the downgrade
    /// are stale: the older build's cells convert again.
    #[test]
    fn desktop_cells_hold_only_while_the_old_key_is_as_they_were_converted_from() {
        let old = BTreeMap::from([("a.txt".to_string(), (6, 0))]);
        let cells = BTreeMap::from([("a.txt".to_string(), (4, 0))]);
        let mut p = Persisted {
            desktop_positions: old.clone(),
            desktop_cells: Some(cells.clone()),
            desktop_cells_from: Some(positions_stamp(&old)),
            ..Persisted::default()
        };
        assert_eq!(p.clone().desktop_cells_or_old(), (cells.clone(), false));
        p.desktop_positions.insert("a.txt".into(), (9, 2));
        assert_eq!(
            p.clone().desktop_cells_or_old(),
            (p.desktop_positions.clone(), true),
            "an older build moved a.txt since"
        );
        p.desktop_cells_from = None;
        p.desktop_positions = old.clone();
        assert_eq!(p.desktop_cells_or_old(), (old, true), "no stamp, convert");
        assert_eq!(positions_stamp(&BTreeMap::new()), "cbf29ce484222325");
    }

    #[test]
    fn the_old_bin_key_loads_and_drops_alone() {
        let dir = scratch("bin");
        let path = dir.join("state.toml");
        std::fs::write(
            &path,
            "run_history = [\"calc\"]\n[bin]\nno_bin = true\nno_confirm = false\n",
        )
        .unwrap();
        let back = load_from(&path);
        assert_eq!(
            back.bin,
            Some(OldBinSettings {
                no_bin: true,
                no_confirm: false
            })
        );
        unpatch(&path, "bin");
        let back = load_from(&path);
        assert_eq!(back.bin, None);
        assert_eq!(back.run_history, ["calc"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_start_save_loads_back_and_keeps_the_other_keys() {
        let dir = scratch("start");
        let path = dir.join("state.toml");
        std::fs::write(&path, "run_history = [\"calc\"]\n").unwrap();
        let l = crate::launches::Launches {
            pins: vec!["a.desktop".parse().unwrap()],
            recent: vec!["b.desktop".parse().unwrap(), "a.desktop".parse().unwrap()],
            browser: None,
            browser_unpinned: true,
        };
        let p = path.clone();
        let keys = start_keys(&l);
        run_in_order(move || patch(&p, keys));
        flush();
        let back = load_from(&path);
        assert_eq!(back.start_pins, ["a.desktop"]);
        assert_eq!(back.launches, ["b.desktop", "a.desktop"]);
        let again = crate::launches::Launches::from_saved(
            &back.start_pins,
            &back.launches,
            back.start_browser_unpinned,
        );
        assert_eq!(again, l, "the ids load back as saved");
        assert_eq!(back.run_history, ["calc"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn jump_pins_save_and_load_back() {
        let dir = scratch("jump-pins");
        let path = dir.join("state.toml");
        std::fs::write(&path, "run_history = [\"calc\"]\n").unwrap();
        let mut pins = crate::jumppins::JumpPins::default();
        pins.pin("org.reprise.Notepad.desktop", Path::new("/home/u/todo.txt"));
        let (p, keys) = (path.clone(), jump_pins_keys(&pins));
        run_in_order(move || patch(&p, keys));
        flush();
        let back = load_from(&path);
        assert_eq!(crate::jumppins::JumpPins::from_saved(&back.jump_pins), pins);
        assert_eq!(back.run_history, ["calc"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_taskbar_save_loads_back_and_keeps_the_desktop_keys() {
        let dir = scratch("taskbar");
        let path = dir.join("state.toml");
        std::fs::write(&path, "auto_arrange = true\n").unwrap();
        let bands = Bands {
            tasks_first: true,
            first_width: Some(425),
        };
        let p = path.clone();
        run_in_order(move || patch(&p, taskbar_keys(false, bands, false)));
        flush();
        let back = load_from(&path);
        assert_eq!(back.taskbar_locked, Some(false));
        assert_eq!(back.bands, bands);
        assert_eq!(back.quicklaunch_shown, Some(false));
        assert!(back.auto_arrange);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
