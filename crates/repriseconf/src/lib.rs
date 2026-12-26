//! `config.toml`: [`config`] reads and validates it with every default, [`current`] is a
//! program's read of it, and the rest edits it in place: `toml_edit` keeps comments, key order and
//! unknown tables, so a program editing a few keys leaves the rest of the file byte-identical.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("repriseconf");

use reprisekit::tr;
pub use rewrite::change;
use std::path::{Path, PathBuf};
use toml_edit::{Document, DocumentMut, Item, TableLike, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub table: &'static str,
    pub name: &'static str,
}

pub const fn key(table: &'static str, name: &'static str) -> Key {
    Key { table, name }
}

pub struct Lens<S, T> {
    /// The field's.
    pub name: &'static str,
    get: fn(&S) -> &T,
    get_mut: fn(&mut S) -> &mut T,
}

impl<S, T> Lens<S, T> {
    pub const fn new(name: &'static str, get: fn(&S) -> &T, get_mut: fn(&mut S) -> &mut T) -> Self {
        Lens { name, get, get_mut }
    }

    pub fn get<'a>(&self, s: &'a S) -> &'a T {
        (self.get)(s)
    }

    pub fn get_mut<'a>(&self, s: &'a mut S) -> &'a mut T {
        (self.get_mut)(s)
    }
}

#[macro_export]
macro_rules! lens {
    ($field:ident) => {
        $crate::Lens::new(stringify!($field), |s| &s.$field, |s| &mut s.$field)
    };
}

/// The config file ([`reprisefs::configfile::path`]), `reprise --config`'s included.
pub fn config_path() -> PathBuf {
    reprisefs::configfile::path()
}

/// The compositor's state file, `$XDG_STATE_HOME/reprise/state.toml`.
pub fn state_path() -> PathBuf {
    statefile::path("state")
}

/// Where the compositor keeps copies of the configured backgrounds ([`reprisefs::keptpicture`]).
pub fn backgrounds_path() -> PathBuf {
    state_path().with_file_name("backgrounds")
}

/// The compositor state file's key naming the picture the running slideshow shows on every desktop
/// and output without a picture of its own; absent while no slideshow runs.
pub const SLIDESHOW_PICTURE: &str = "slideshow_picture";

pub fn slideshow_picture(path: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(path).ok()?;
    let table: toml::Table = toml::from_str(&text).ok()?;
    Some(PathBuf::from(table.get(SLIDESHOW_PICTURE)?.as_str()?))
}

/// The config as the compositor reads it ([`config::lenient_over`]): a key that fails keeps its
/// value from this thread's last read, or its default; an unreadable file keeps the last read
/// whole, an absent one reads as all defaults. Read again only once the file's size, time or inode
/// changes. A worker looks at the file for [`reprisexdg::worker::WAIT`]; past it (a home on a dead
/// network mount) the last read stands.
pub fn current() -> std::rc::Rc<config::Config> {
    static CHECKS: std::sync::LazyLock<reprisexdg::worker::Worker> =
        std::sync::LazyLock::new(|| reprisexdg::worker::Worker::new("config"));
    current_at(config_path(), &CHECKS, reprisexdg::worker::WAIT)
}

/// What the last [`current`] was built from.
fn current_table() -> toml::Table {
    LAST.with_borrow(|last| last.as_ref().map(|l| l.table.clone()).unwrap_or_default())
}

thread_local! {
    static LAST: std::cell::RefCell<Option<Last>> = const { std::cell::RefCell::new(None) };
}

struct Last {
    path: PathBuf,
    stamp: Option<FileStamp>,
    cfg: std::rc::Rc<config::Config>,
    /// The table `cfg` was built from, the base of the next read.
    table: toml::Table,
}

fn current_at(
    path: PathBuf,
    checks: &reprisexdg::worker::Worker,
    wait: std::time::Duration,
) -> std::rc::Rc<config::Config> {
    LAST.with_borrow_mut(|last| {
        let last_here = last.as_ref().filter(|l| l.path == path);
        let had = last_here.map(|l| l.stamp);
        let asked = path.clone();
        let (stamp, text) = match checks.ask(wait, move || check(&asked, had)) {
            Some((stamp, Some(text))) => (stamp, text),
            _ => return last_here.map_or_else(unread, |l| l.cfg.clone()),
        };
        let base = last_here.map(|l| (l.cfg.clone(), l.table.clone()));
        let (cfg, table) = parsed(&path, text, base);
        let next = Last { path, stamp, cfg: cfg.clone(), table };
        *last = Some(next);
        cfg
    })
}

/// `path`'s stamp, with its text unless the stamp is `had`, a thread's last read.
fn check(
    path: &Path,
    had: Option<Option<FileStamp>>,
) -> (Option<FileStamp>, Option<Result<String, String>>) {
    let stamp = FileStamp::of(path);
    if had == Some(stamp) {
        return (stamp, None);
    }
    let text = match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.to_string()),
    };
    (stamp, Some(text))
}

fn unread() -> std::rc::Rc<config::Config> {
    std::rc::Rc::new(config::Config::unread())
}

/// `path`'s `text` read over `last`, the config and table of the last read of it.
fn parsed(
    path: &Path,
    text: Result<String, String>,
    last: Option<(std::rc::Rc<config::Config>, toml::Table)>,
) -> (std::rc::Rc<config::Config>, toml::Table) {
    let base = last.as_ref().map(|(_, t)| t.clone()).unwrap_or_default();
    let read = text.and_then(|text| {
        config::lenient_over(&text, &base, config::Config::from_file).map_err(|e| e.to_string())
    });
    match (read, last) {
        (Ok((cfg, _, table)), _) => (std::rc::Rc::new(cfg), table),
        (Err(e), Some(last)) => {
            log::warn!("{}: {e}; keeping the settings read before", path.display());
            last
        }
        (Err(e), None) => {
            log::warn!("{}: {e}; every key reads at its default", path.display());
            (unread(), toml::Table::new())
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    dev: u64,
    ino: u64,
    len: u64,
    /// Moves with the rights too, which can make a file readable.
    ctime: (i64, i64),
}

impl FileStamp {
    fn of(path: &Path) -> Option<FileStamp> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(path).ok()?;
        Some(FileStamp {
            dev: m.dev(),
            ino: m.ino(),
            len: m.len(),
            ctime: (m.ctime(), m.ctime_nsec()),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThumbnailCache {
    pub enabled: bool,
    /// The cap in MiB; past it the least recently used thumbnails go, whichever program wrote them.
    #[serde(deserialize_with = "max_mb")]
    pub max_mb: u32,
    pub external_thumbnailers: bool,
}

fn max_mb<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    const LO: i64 = *ThumbnailCache::MAX_MB.start() as i64;
    const HI: i64 = *ThumbnailCache::MAX_MB.end() as i64;
    config::read::clamped::<LO, HI, _, _>(d)
}

impl Default for ThumbnailCache {
    fn default() -> Self {
        ThumbnailCache::DEFAULT
    }
}

impl ThumbnailCache {
    pub const DEFAULT: ThumbnailCache =
        ThumbnailCache { enabled: true, max_mb: 512, external_thumbnailers: true };
    /// A thumbnail is at most 64 KiB of pixels at scale 1, 256 KiB at scale 2 and 1 MiB
    /// at its largest.
    pub const MAX_MB: std::ops::RangeInclusive<u32> = 1..=4096;

    pub const fn max_bytes(self) -> u64 {
        (self.max_mb as u64) << 20
    }
}

pub const LOW_SPACE_PERCENT: u8 = 5;
pub const LOW_SPACE_MAX: u8 = 50;

/// In percent, 0 for off; warns again once charged [`BT_BATTERY_REARM`] points past it.
pub const BT_BATTERY_WARNING: u8 = 15;
pub const BT_BATTERY_MAX: u8 = 50;
pub const BT_BATTERY_REARM: u8 = 5;

/// Saves `[bluetooth] battery_warning`, the default as no key.
pub fn save_bt_battery_warning(percent: u8) -> Result<(), String> {
    save_key(
        "bluetooth",
        "battery_warning",
        (percent != BT_BATTERY_WARNING).then(|| Value::from(i64::from(percent))),
    )
}

/// Saves `[bluetooth] receive_files`, off as no key.
pub fn save_bt_receive_files(on: bool) -> Result<(), String> {
    save_key("bluetooth", "receive_files", on.then(|| Value::from(true)))
}

/// Saves `[sounds] on_connect`, the default as no key.
pub fn save_sounds_on_connect(c: config::OnConnect) -> Result<(), String> {
    let default = config::SoundsConfig::default().on_connect;
    save_key("sounds", "on_connect", (c != default).then(|| Value::from(c.name())))
}

/// Saves `[time_zone] automatic`, off as no key.
pub fn save_auto_time_zone(on: bool) -> Result<(), String> {
    save_key("time_zone", "automatic", on.then(|| Value::from(true)))
}

fn save_key(table: &'static str, name: &'static str, value: Option<Value>) -> Result<(), String> {
    edit_config(&config_path(), |text| with_key(text, table, name, value)).map(drop)
}

/// `text` with `[table] name` set to `value`, or removed for None.
fn with_key(
    text: &str,
    table: &'static str,
    name: &'static str,
    value: Option<Value>,
) -> Result<String, String> {
    let k = key(table, name);
    change(text, |doc| match value {
        Some(v) => set(doc, &k, v),
        None => {
            remove(doc, &k);
            Ok(())
        }
    })
}

pub type ConfigWatch = reprisefs::folderwatch::Watch;

pub fn watch(wake: impl Fn() + Send + Sync + 'static) -> Option<ConfigWatch> {
    reprisefs::configfile::watch(&config_path(), wake)
}

pub use reprisefs::configfile::watch_targets;

/// A refresh in Hz with the decimals it needs: `60`, `59.94`.
pub fn hz_string(refresh_mhz: i32) -> String {
    let hz = format!("{:.3}", refresh_mhz as f64 / 1000.0);
    hz.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    reprisefs::ops::write_atomic(path, text.as_bytes())
}

fn bad_copy(path: &Path, n: usize) -> PathBuf {
    let mut copy = path.as_os_str().to_owned();
    copy.push(match n {
        1 => ".bad".to_owned(),
        n => format!(".bad-{n}"),
    });
    copy.into()
}

/// Deletes the copies that [`keep_bad`] made of `path`.
fn delete_bad(path: &Path) -> std::io::Result<()> {
    for n in 1.. {
        match std::fs::remove_file(bad_copy(path, n)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            deleted => deleted?,
        }
    }
    Ok(())
}

/// Copies the settings file at `path` to `PATH.bad`, before a write over what did not read.
/// An older copy stays, and the next is `PATH.bad-2`.
pub fn keep_bad(path: &Path) -> std::io::Result<PathBuf> {
    let bytes = std::fs::read(path)?;
    let mut n = 1;
    loop {
        let copy = bad_copy(path, n);
        match std::fs::read(&copy) {
            Ok(kept) if kept == bytes => return Ok(copy),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                reprisefs::ops::write_private(&copy, &bytes)?;
                return Ok(copy);
            }
            Ok(_) => n += 1,
            // Only a copy that is there is passed over: on a drive that is gone each name fails.
            Err(_) => {
                std::fs::symlink_metadata(&copy)?;
                n += 1;
            }
        }
    }
}

/// Reads, edits and writes `path` atomically under a lock beside it.
pub fn edit<E>(
    path: &Path,
    edit: impl FnOnce(&str) -> Result<String, E>,
) -> std::io::Result<Result<String, E>> {
    reprisefs::ops::locked_edit(path, false, edit)
}

/// [`edit`] of config.toml. Err is the text of an error box: `edit`'s own, or why the file could
/// not be saved.
pub fn edit_config(
    path: &Path,
    edit: impl FnOnce(&str) -> Result<String, String>,
) -> Result<String, String> {
    self::edit(path, edit).map_err(|e| {
        log::warn!("{}: {e}", path.display());
        tr!("config-not-saved", why = reprisefs::ops::save_why(path, &e))
    })?
}

/// config.toml's `text`. Err, worded for an error box, names the line of the first mistake.
pub fn parse(text: &str) -> Result<DocumentMut, String> {
    spanned(text).map(Document::into_mut)
}

/// [`parse`], each piece with its place in `text`.
fn spanned(text: &str) -> Result<Document<&str>, String> {
    Document::parse(text).map_err(|e| {
        let before = e.span().and_then(|at| text.get(..at.start)).unwrap_or_default();
        let line = before.matches('\n').count() + 1;
        let what = e.message().lines().next().unwrap_or_default().trim_end_matches('.');
        tr!("config-mistake", line = line.to_string(), what = what)
    })
}

/// [`edit`] for a file whose text can be rebuilt: one that is not UTF-8 reads as empty and is
/// overwritten.
pub fn edit_or_reset<E>(
    path: &Path,
    edit: impl FnOnce(&str) -> Result<String, E>,
) -> std::io::Result<Result<String, E>> {
    reprisefs::ops::locked_edit(path, true, edit)
}

pub fn get<'a>(doc: &'a DocumentMut, key: &Key) -> Option<&'a Item> {
    table_of(doc, key.table)?.get(key.name)
}

fn segments(path: &str) -> impl Iterator<Item = &str> {
    path.split('.').filter(|s| !s.is_empty())
}

fn table_of<'a>(doc: &'a DocumentMut, path: &str) -> Option<&'a dyn TableLike> {
    let mut t: &dyn TableLike = doc.as_table();
    for seg in segments(path) {
        t = t.get(seg)?.as_table_like()?;
    }
    Some(t)
}

fn table_of_mut<'a>(doc: &'a mut DocumentMut, path: &str) -> Option<&'a mut dyn TableLike> {
    let mut t: &mut dyn TableLike = doc.as_table_mut();
    for seg in segments(path) {
        t = t.get_mut(seg)?.as_table_like_mut()?;
    }
    Some(t)
}

pub fn remove(doc: &mut DocumentMut, key: &Key) {
    if let Some(t) = table_of_mut(doc, key.table) {
        t.remove(key.name);
    }
}

/// Set `key` to `value`, creating tables on the way. `Err` when a scalar sits where a table is
/// wanted or the reverse; the user wrote that, so it stays.
pub fn set(doc: &mut DocumentMut, key: &Key, value: Value) -> Result<(), String> {
    let segs: Vec<&str> = segments(key.table).collect();
    let mut t: &mut dyn TableLike = doc.as_table_mut();
    for (i, seg) in segs.iter().enumerate() {
        let no_table = || tr!("config-no-table", key = segs[..=i].join("."));
        t = reprisefs::configfile::table_in(t, seg).ok_or_else(no_table)?;
    }
    if t.get(key.name).is_some_and(|old| !old.is_value()) {
        let key = format!("{}.{}", key.table, key.name);
        return Err(tr!("config-no-value", key = key));
    }
    t.insert(key.name, Item::Value(value));
    Ok(())
}

/// Whether the list of texts `key` names `item`.
pub fn on_list(doc: &DocumentMut, key: &Key, item: &str) -> bool {
    get(doc, key)
        .and_then(Item::as_array)
        .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(item)))
}

/// Puts `item` on the list of texts `key`, or takes it off; an empty list goes.
pub fn put_on_list(doc: &mut DocumentMut, key: &Key, item: &str, on: bool) {
    if on == on_list(doc, key, item) {
        return;
    }
    let all = get(doc, key).and_then(Item::as_array).into_iter().flatten();
    let mut left: Vec<String> = all.filter_map(|v| v.as_str().map(String::from)).collect();
    left.retain(|a| a != item);
    if on {
        left.push(item.into());
    }
    if left.is_empty() {
        remove(doc, key);
    } else {
        // Fails only where a value stands for the table; that is the person's own and stays.
        let _ = set(doc, key, Value::Array(left.into_iter().collect()));
    }
}

pub mod appforget;
pub mod config;
pub mod displays;
pub mod fields;
pub mod filedialog;
pub mod keybind;
pub mod location;
pub mod look;
pub mod outputs;
pub mod pages;
pub mod projection;
pub mod recording;
pub mod remote;
mod rewrite;
pub mod search;
pub mod startmenu;
pub mod statefile;
pub mod wallpaper;
pub mod welcome;

pub mod system_icons {
    /// An older name that no longer names an icon, so `current_list` drops it.
    pub fn retired(name: &str) -> bool {
        current(name).is_none()
    }

    pub fn current(name: &str) -> Option<&str> {
        match name {
            "my-documents" => Some("documents"),
            "my-computer" => Some("computer"),
            "my-network-places" => None,
            name => Some(name),
        }
    }

    pub fn current_list<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for name in names.into_iter().filter_map(current) {
            if !out.iter().any(|n| n == name) {
                out.push(name.to_string());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    #[test]
    fn each_broken_version_of_a_file_is_kept_once() {
        let dir = std::env::temp_dir().join(format!("repriseconf-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.toml");
        std::fs::create_dir_all(dir.join("a.toml.bad-3")).unwrap();
        for (text, copy) in
            [("x", "a.toml.bad"), ("x", "a.toml.bad"), ("y", "a.toml.bad-2"), ("z", "a.toml.bad-4")]
        {
            std::fs::write(&path, text).unwrap();
            assert_eq!(keep_bad(&path).unwrap(), dir.join(copy));
        }
        assert_eq!(std::fs::read_to_string(dir.join("a.toml.bad")).unwrap(), "x");
        let long = dir.join("a".repeat(252));
        std::fs::write(&long, "x").unwrap();
        assert!(keep_bad(&long).is_err(), "no copy's name is taken");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Each key programs read, set wrong or out of range beside one that reads.
    const BAD_VALUES: &str = r##"
terminal = "foot -o x=1"
script_terminal = "later"
script_open = "terminal"
confirm_scripts = "no"
[privacy]
recent_files = false
location = 3
[glass]
color = "#102030"
[fonts]
shell_dlg = " "
family = ["A", 3]
antialias = "yes"
[accessibility]
text_size = 140
[metrics]
double_click_ms = -1
[taskbar]
position = 1
[drives]
on_insert = "open"
[power]
locker = "  "
[storage]
low_space_percent = 90
[bluetooth]
battery_warning = -3
receive_files = "yes"
[time_zone]
automatic = true
[sounds]
allow_boost = 1
[updates]
restart_notice = false
[thumbnail_cache]
max_mb = 100000
external_thumbnailers = false
"##;

    #[test]
    fn a_program_reads_each_key_as_the_compositor_does() {
        use reprisefs::program::{ScriptEnd, ScriptOpen};
        let c = read(BAD_VALUES);
        let d = read("");
        assert_eq!(c.terminal, "foot -o x=1");
        assert_eq!(c.script_terminal, ScriptEnd::Stay);
        assert_eq!(c.script_open, ScriptOpen::Terminal);
        assert!(c.confirm_scripts);
        assert!(!c.recent_files);
        assert!(c.location);
        assert_eq!(c.glass.color, reprisekit::theme::Color::rgb(0x10, 0x20, 0x30));
        assert_eq!(c.theme.fonts.shell_dlg, None);
        assert_eq!(c.theme.fonts.family, d.theme.fonts.family);
        assert_eq!(c.theme.fonts.antialias, d.theme.fonts.antialias);
        assert_eq!(c.accessibility.text_size, 100);
        assert_eq!(c.theme.metrics.double_click_ms, 500);
        assert_eq!(c.taskbar.position, reprisekit::taskbar::Edge::Bottom);
        assert_eq!(c.drives_on_insert, config::OnInsert::Open);
        assert!(c.power.locker.trim().is_empty());
        assert_eq!(c.low_space_percent, LOW_SPACE_MAX);
        assert_eq!(c.bluetooth.battery_warning, 0);
        assert!(!c.bluetooth.receive_files);
        assert!(c.auto_time_zone);
        assert!(!c.sounds.allow_boost);
        assert!(!c.restart_notice);
        let cache = ThumbnailCache {
            max_mb: *ThumbnailCache::MAX_MB.end(),
            external_thumbnailers: false,
            ..ThumbnailCache::DEFAULT
        };
        assert_eq!(c.thumbnail_cache, cache);
        let broken = read("[fonts");
        assert_eq!(broken.terminal, d.terminal, "not TOML: defaults");
        assert!(!broken.recent_files && !broken.thumbnail_cache.enabled, "but no traces");
    }

    #[test]
    fn the_file_is_read_again_only_once_it_changes() {
        let dir = std::env::temp_dir().join(format!("repriseconf-current-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let absent = read_at(path.clone());
        assert!(std::rc::Rc::ptr_eq(&absent, &read_at(path.clone())));
        write_atomic(&path, "terminal = \"foot\"\n").unwrap();
        let first = read_at(path.clone());
        assert_eq!(first.terminal, "foot");
        assert!(std::rc::Rc::ptr_eq(&first, &read_at(path.clone())));
        write_atomic(&path, "terminal = \"st\"\n").unwrap();
        assert_eq!(read_at(path.clone()).terminal, "st");
        let set_mode = |mode| {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            let m = std::fs::metadata(&path).unwrap();
            (m.ctime(), m.ctime_nsec())
        };
        std::fs::write(&path, "terminal = \"vt\"\n").unwrap();
        let closed = set_mode(0o000);
        read_at(path.clone());
        // The clock that stamps a file moves in steps.
        while set_mode(0o600) == closed {}
        assert_eq!(read_at(path.clone()).terminal, "vt", "its rights came back");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reread_keeps_what_it_cannot_read_from_the_last_read() {
        let dir = scratch("reread");
        let path = dir.join("config.toml");
        let read = || read_at(path.clone()).remote_desktop;
        write_atomic(&path, "[remote_desktop]\nport = 70000\nmax_viewers = 3\n").unwrap();
        assert_eq!((read().port, read().max_viewers), (3389, 3), "no read before it");
        write_atomic(&path, "[remote_desktop]\nport = 4000\nmax_viewers = 2\n").unwrap();
        assert_eq!((read().port, read().max_viewers), (4000, 2));
        write_atomic(&path, "[remote_desktop]\nport = 70000\nmax_viewers = 3\n").unwrap();
        assert_eq!((read().port, read().max_viewers), (4000, 3), "the bad port keeps 4000");
        write_atomic(&path, "[remote_desktop\nport = 4001\n").unwrap();
        assert_eq!((read().port, read().max_viewers), (4000, 3), "not TOML");
        std::fs::write(&path, b"[remote_desktop]\nport = 4002\n\xff\n").unwrap();
        assert_eq!(read().port, 4000, "not UTF-8");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read(), remote::RemoteDesktop::default(), "an absent file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// [`current`]'s first read of a file holding `text`.
    fn read(text: &str) -> std::rc::Rc<config::Config> {
        static FILES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = FILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = scratch(&format!("read-{n}"));
        let path = dir.join("config.toml");
        std::fs::write(&path, text).unwrap();
        let cfg = read_at(path);
        let _ = std::fs::remove_dir_all(&dir);
        cfg
    }

    /// [`current`]'s read of `path`, its check waited for as long as it takes.
    fn read_at(path: PathBuf) -> std::rc::Rc<config::Config> {
        static CHECKS: std::sync::LazyLock<reprisexdg::worker::Worker> =
            std::sync::LazyLock::new(|| reprisexdg::worker::Worker::new("test"));
        current_at(path, &CHECKS, LONG)
    }

    const LONG: std::time::Duration = std::time::Duration::from_secs(60);

    #[test]
    fn a_config_file_that_stops_answering_keeps_the_last_read() {
        let dir = scratch("dead");
        let at = dir.join("config.toml");
        let (done, finished) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let checks = reprisexdg::worker::Worker::new("dead");
            let terminal = |wait| current_at(at.clone(), &checks, wait).terminal.clone();
            write_atomic(&at, "terminal = \"foot\"\n").unwrap();
            assert_eq!(terminal(LONG), "foot");
            // A FIFO blocks its reader as a file on a stopped network mount does.
            std::fs::remove_file(&at).unwrap();
            reprisebus::testbus::mkfifo(&at);
            assert_eq!(terminal(std::time::Duration::from_millis(50)), "foot");
            assert!(checks.stuck());
            let start = std::time::Instant::now();
            assert_eq!(terminal(LONG), "foot", "a stuck check is not waited for");
            assert!(start.elapsed() < LONG / 2);
            std::fs::write(&at, "terminal = \"st\"\n").unwrap();
            let until = std::time::Instant::now() + LONG;
            while checks.stuck() {
                assert!(std::time::Instant::now() < until, "the check never finished");
                std::thread::yield_now();
            }
            std::fs::remove_file(&at).unwrap();
            write_atomic(&at, "terminal = \"xterm\"\n").unwrap();
            assert_eq!(terminal(LONG), "xterm", "the file answers again");
            done.send(()).unwrap();
        });
        let ended = finished.recv_timeout(std::time::Duration::from_secs(30));
        assert_ne!(
            ended,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout),
            "current waits on a file that does not answer"
        );
        reader.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("repriseconf-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn older_system_icon_names_read_as_the_current_ones() {
        assert_eq!(
            system_icons::current_list([
                "my-documents",
                "my-network-places",
                "computer",
                "my-computer",
                "recycle-bin",
                "custom-x",
            ]),
            ["documents", "computer", "recycle-bin", "custom-x"]
        );
        assert_eq!(system_icons::current("home"), Some("home"));
        assert!(system_icons::retired("my-network-places"));
        assert!(!system_icons::retired("my-computer"));
    }

    #[test]
    fn saving_the_bt_battery_warning_drops_the_default() {
        let warn = |text: &str, pct: u8| {
            with_key(
                text,
                "bluetooth",
                "battery_warning",
                (pct != BT_BATTERY_WARNING).then(|| Value::from(i64::from(pct))),
            )
        };
        let set = warn("# mine\n[taskbar]\nheight = 30\n", 25).unwrap();
        assert_eq!(read(&set).bluetooth.battery_warning, 25);
        assert!(set.contains("# mine\n[taskbar]\nheight = 30\n"));
        let back = warn(&set, 15).unwrap();
        assert!(!back.contains("bluetooth"), "{back}");
        assert!(warn("[bluetooth\n", 25).is_err());
    }

    #[test]
    fn concurrent_edits_serialise_on_the_lock() {
        let dir = std::env::temp_dir().join(format!("repriseconf-edit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let slow = {
            let path = path.clone();
            std::thread::spawn(move || {
                edit::<()>(&path, |text| {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    Ok(format!("{text}a = 1\n"))
                })
                .unwrap()
                .unwrap()
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(100));
        let second = edit::<()>(&path, |text| Ok(format!("{text}b = 2\n"))).unwrap().unwrap();
        slow.join().unwrap();
        assert_eq!(second, "a = 1\nb = 2\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a = 1\nb = 2\n");
        let r = edit(&path, |_| Err::<String, _>("no")).unwrap();
        assert_eq!(r, Err("no"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a = 1\nb = 2\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_config_that_cannot_be_saved_says_why_and_stays() {
        let dir = scratch("unsaved");
        let path = dir.join("config.toml");
        for (text, why) in [
            (
                &b"a = 1\n\nb = \n"[..],
                "config.toml has a mistake in line 3: string values must be quoted, expected \
                 literal string. Correct it, then try again.",
            ),
            (
                b"[bluetooth.battery_warning]\n",
                "bluetooth.battery_warning in config.toml is a table, not a value. Correct it, \
                 then try again.",
            ),
            (
                b"# caf\xe9\na = 1\n",
                "config.toml could not be saved: stream did not contain valid UTF-8.",
            ),
        ] {
            std::fs::write(&path, text).unwrap();
            let saved = edit_config(&path, |text| {
                with_key(text, "bluetooth", "battery_warning", Some(Value::from(20)))
            });
            assert_eq!(saved, Err(why.to_string()));
            assert_eq!(std::fs::read(&path).unwrap(), text);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_edit_that_changes_nothing_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("repriseconf-noop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "a = 1\n").unwrap();
        let before = std::fs::metadata(&path).unwrap().ino();
        let r = edit::<()>(&path, |text| Ok(text.to_string())).unwrap();
        assert_eq!(r, Ok("a = 1\n".to_string()));
        assert_eq!(std::fs::metadata(&path).unwrap().ino(), before, "the file was not replaced");
        let absent = dir.join("absent.toml");
        assert_eq!(edit::<()>(&absent, |_| Ok(String::new())).unwrap(), Ok(String::new()));
        assert!(!absent.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn write_atomic_follows_a_symlink_and_keeps_the_mode() {
        let dir = std::env::temp_dir().join(format!("repriseconf-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dotfiles")).unwrap();
        let real = dir.join("dotfiles/config.toml");
        std::fs::write(&real, "old").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        let link = dir.join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        write_atomic(&link, "new").unwrap();

        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_atomic_leaves_a_planted_temp_symlink_alone() {
        let dir = std::env::temp_dir().join(format!("repriseconf-plant-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let victim = dir.join("victim");
        std::fs::write(&path, "old").unwrap();
        std::fs::write(&victim, "keep").unwrap();
        let planted = dir.join(format!(".config.toml.{}.tmp", std::process::id()));
        std::os::unix::fs::symlink(&victim, &planted).unwrap();

        write_atomic(&path, "new").unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn doc(s: &str) -> DocumentMut {
        s.parse().unwrap()
    }

    #[test]
    fn set_puts_no_table_over_a_value_and_no_value_over_a_table() {
        for (text, table, name, why) in [
            ("idle = 5\n", "idle.battery", "suspend_after", "idle in config.toml is not a table."),
            (
                "[idle.battery]\nx = 1\n",
                "idle",
                "battery",
                "idle.battery in config.toml is a table, not a value.",
            ),
        ] {
            let mut d = doc(text);
            let refused = set(&mut d, &key(table, name), Value::from(900));
            assert_eq!(refused, Err(format!("{why} Correct it, then try again.")));
            assert_eq!(d.to_string(), text, "the file is untouched");
        }
    }
}
