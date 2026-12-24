//! Export and Import: the files in [`ENTRIES`] in one TOML bundle, each file's text under its
//! name, so a bundle carries Reprise's settings and remembered places to another account or machine.

use reprisefs::names::first_free;
use reprisefs::ops::{create_temp_beside, locked_with, read_regular, rename_numbered};
use reprisekit::tr;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table, Value};

/// The table naming a bundle and its format; a TOML file without it is not one.
const HEADER: &str = "reprise_settings";
const VERSION: i64 = 1;
const FILES: &str = "files";
/// The keys of entries that had no file when the bundle was made, which Import removes.
const ABSENT: &str = "absent";

/// Which XDG directory a file lives under, in its `reprise` folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Root {
    Config,
    State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    /// Every file directly inside the folder; Import replaces the folder's files whole.
    Folder,
}

/// One file or folder a bundle carries; `what` is the line the Backup page and Import show for it.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub root: Root,
    pub name: &'static str,
    pub kind: Kind,
    pub what: fn() -> String,
}

impl PartialEq for Entry {
    fn eq(&self, o: &Entry) -> bool {
        (self.root, self.name, self.kind) == (o.root, o.name, o.kind)
    }
}

impl Eq for Entry {}

/// What a bundle carries. Left out on purpose:
/// - `state.toml`: the session's open programs and the Run history.
/// - `location.toml` and `polkit.toml`: location answers and password prompts of this machine.
/// - `trust.key`: a per-user secret.
/// - `volume.toml`: this machine's sound devices.
/// - `widgets.toml`: the compositor holds it in memory and would write over an import.
/// - `notes` and `docview.toml`: the person's own text and the documents they read.
/// - `calc.toml`, `paint.toml`, `settings.toml`, `taskmgr.toml` and the state folder's
///   `terminal.toml`: how a window was last left.
pub const ENTRIES: &[Entry] = &[
    Entry {
        root: Root::Config,
        name: "config.toml",
        kind: Kind::File,
        what: || tr!("backup-settings-and-keyboard-shortcuts-config-toml"),
    },
    Entry {
        root: Root::Config,
        name: "terminal.toml",
        kind: Kind::File,
        what: || tr!("backup-terminal-options"),
    },
    Entry {
        root: Root::Config,
        name: "notepad.toml",
        kind: Kind::File,
        what: || tr!("backup-notepad-options"),
    },
    Entry {
        root: Root::Config,
        name: "quicklaunch",
        kind: Kind::Folder,
        what: || tr!("backup-quick-launch-buttons"),
    },
    Entry {
        root: Root::State,
        name: "windows.toml",
        kind: Kind::File,
        what: || tr!("backup-where-each-programs-windows-open"),
    },
    // Keyed by monitor id: a layout from another machine applies only to the same monitors.
    Entry {
        root: Root::State,
        name: "displays.toml",
        kind: Kind::File,
        what: || tr!("backup-display-arrangements"),
    },
    Entry {
        root: Root::State,
        name: "filedialog.toml",
        kind: Kind::File,
        what: || tr!("backup-file-dialog-folders-views-and-sizes"),
    },
    Entry {
        root: Root::State,
        name: "explorer.toml",
        kind: Kind::File,
        what: || tr!("backup-explorer-view-settings"),
    },
    Entry {
        root: Root::State,
        name: "imageviewer.toml",
        kind: Kind::File,
        what: || tr!("backup-image-viewer-slide-show-options"),
    },
];

/// The first name an import keeps the replaced files under; later ones are numbered.
const BEFORE_IMPORT: &str = "reprise-settings-before-import.toml";

/// The `reprise` folders under `$XDG_CONFIG_HOME` and `$XDG_STATE_HOME`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roots {
    pub config: PathBuf,
    pub state: PathBuf,
}

impl Roots {
    pub fn current() -> Roots {
        Roots {
            config: reprisexdg::config_home()
                .unwrap_or_default()
                .join("reprise"),
            state: reprisexdg::state_home().unwrap_or_default().join("reprise"),
        }
    }

    fn dir(&self, root: Root) -> &Path {
        match root {
            Root::Config => &self.config,
            Root::State => &self.state,
        }
    }

    fn path(&self, e: &Entry) -> PathBuf {
        self.dir(e.root).join(e.name)
    }

    /// `e` has no file: the file is not there, or the folder holds none.
    fn missing(&self, e: &Entry) -> std::io::Result<bool> {
        let path = self.path(e);
        match e.kind {
            Kind::File => match std::fs::symlink_metadata(&path) {
                Ok(_) => Ok(false),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(true),
                Err(err) => Err(err),
            },
            Kind::Folder => Ok(folder_files(&path)?.is_empty()),
        }
    }

    /// Where the next Import keeps the files it replaces, as a bundle Import takes back: the first
    /// free name, so each import's copy stays.
    pub fn before_import(&self) -> PathBuf {
        let name = first_free(OsStr::new(BEFORE_IMPORT), |n| {
            self.config.join(n).symlink_metadata().is_ok()
        });
        self.config.join(name)
    }
}

/// The name Export suggests: `reprise-settings-YYYY-MM-DD.toml`, today's local date.
pub fn suggested_name(today: (i32, u32, u32)) -> String {
    let (y, m, d) = today;
    format!("reprise-settings-{y:04}-{m:02}-{d:02}.toml")
}

/// Today's local date, for [`suggested_name`].
pub fn today() -> (i32, u32, u32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let tm = reprisefs::locale::localtime(secs);
    (tm.tm_year + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32)
}

/// A file's key in a bundle: `config/config.toml`, `config/quicklaunch/x.desktop`.
fn key(e: &Entry, child: Option<&str>) -> String {
    let root = match e.root {
        Root::Config => "config",
        Root::State => "state",
    };
    match child {
        Some(c) => format!("{root}/{}/{c}", e.name),
        None => format!("{root}/{}", e.name),
    }
}

/// The key [`ABSENT`] names an entry by: the file's key, or a folder's with a trailing `/`.
fn absent_key(e: &Entry) -> String {
    match e.kind {
        Kind::File => key(e, None),
        Kind::Folder => key(e, Some("")),
    }
}

/// The entry and, inside a folder, the file name that `key` stands for; `None` for any key no
/// entry gives, so a bundle never names a path outside [`ENTRIES`].
fn entry_of(key_: &str) -> Option<(&'static Entry, Option<&str>)> {
    ENTRIES.iter().find_map(|e| {
        if key_ == key(e, None) && e.kind == Kind::File {
            return Some((e, None));
        }
        let child = key_.strip_prefix(&key(e, Some("")))?;
        let plain = !child.is_empty() && !child.contains('/') && child != "." && child != "..";
        (e.kind == Kind::Folder && plain).then_some((e, Some(child)))
    })
}

/// Why a file was not taken as a bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    NotToml(String),
    NotABundle,
    NewerVersion(i64),
    UnknownFile(String),
    BadConfig(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::NotToml(e) => write!(f, "The file is not a Reprise settings file: {e}"),
            Refused::NotABundle => write!(f, "The file is not a Reprise settings file."),
            Refused::NewerVersion(v) => write!(
                f,
                "The file was exported by a newer Reprise (format {v}); this one reads format {VERSION}."
            ),
            Refused::UnknownFile(k) => {
                write!(f, "The file holds {k}, which Reprise does not import.")
            }
            Refused::BadConfig(e) => write!(f, "The file's config.toml does not parse: {e}"),
        }
    }
}

/// The files of one export, by key, and the entries that had none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bundle {
    files: BTreeMap<String, String>,
    absent: BTreeSet<String>,
}

impl Bundle {
    /// Read every entry under `roots`; a missing file or folder is left out, a file that is not
    /// UTF-8 text is skipped with a warning.
    pub fn gather(roots: &Roots) -> std::io::Result<Bundle> {
        let mut files = BTreeMap::new();
        let mut take = |path: &Path, k: String| -> std::io::Result<()> {
            match std::fs::read(path) {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) => {
                        files.insert(k, text);
                    }
                    Err(_) => log::warn!("{} is not text; not exported", path.display()),
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            Ok(())
        };
        for e in ENTRIES {
            let path = roots.path(e);
            match e.kind {
                Kind::File => take(&path, key(e, None))?,
                Kind::Folder => {
                    for name in folder_files(&path)? {
                        take(&path.join(&name), key(e, Some(&name)))?;
                    }
                }
            }
        }
        Ok(Bundle {
            files,
            absent: BTreeSet::new(),
        })
    }

    pub fn render(&self) -> String {
        let mut doc = DocumentMut::new();
        if !self.absent.is_empty() {
            let keys: toml_edit::Array = self.absent.iter().map(String::as_str).collect();
            doc.insert(ABSENT, Item::Value(Value::Array(keys)));
        }
        let mut header = Table::new();
        header.insert("version", Item::Value(Value::from(VERSION)));
        doc.insert(HEADER, Item::Table(header));
        let mut files = Table::new();
        for (k, text) in &self.files {
            files.insert(k, Item::Value(Value::from(text.as_str())));
        }
        doc.insert(FILES, Item::Table(files));
        doc.to_string()
    }

    pub fn parse(text: &str) -> Result<Bundle, Refused> {
        let doc = text
            .parse::<DocumentMut>()
            .map_err(|e| Refused::NotToml(e.message().to_string()))?;
        let version = doc
            .get(HEADER)
            .and_then(|h| h.get("version"))
            .and_then(Item::as_integer)
            .ok_or(Refused::NotABundle)?;
        if version > VERSION {
            return Err(Refused::NewerVersion(version));
        }
        let table = doc
            .get(FILES)
            .and_then(Item::as_table)
            .ok_or(Refused::NotABundle)?;
        let mut files = BTreeMap::new();
        for (k, item) in table.iter() {
            let text = item
                .as_str()
                .filter(|_| entry_of(k).is_some())
                .ok_or_else(|| Refused::UnknownFile(k.to_string()))?;
            files.insert(k.to_string(), text.to_string());
        }
        if let Some(config) = files.get(&key(&ENTRIES[0], None)) {
            config
                .parse::<DocumentMut>()
                .map_err(|e| Refused::BadConfig(e.message().to_string()))?;
        }
        let mut absent = BTreeSet::new();
        for item in doc
            .get(ABSENT)
            .and_then(Item::as_array)
            .into_iter()
            .flatten()
        {
            let k = item.as_str().unwrap_or_default();
            if !ENTRIES.iter().any(|e| absent_key(e) == k) {
                return Err(Refused::UnknownFile(k.to_string()));
            }
            absent.insert(k.to_string());
        }
        Ok(Bundle { files, absent })
    }

    fn holds(&self, e: &Entry) -> bool {
        (self.files.keys()).any(|k| entry_of(k).is_some_and(|(o, _)| o == e))
    }

    /// The entries this bundle writes files for, in [`ENTRIES`]' order.
    pub fn replaces(&self) -> Vec<&'static Entry> {
        ENTRIES.iter().filter(|e| self.holds(e)).collect()
    }

    /// The entries whose files this bundle removes: they had none when it was made.
    pub fn removes(&self) -> Vec<&'static Entry> {
        (ENTRIES.iter())
            .filter(|e| !self.holds(e) && self.absent.contains(&absent_key(e)))
            .collect()
    }

    /// Keep what this bundle replaces or removes in [`Roots::before_import`], as a bundle that
    /// undoes the import, then write its files; a folder entry loses the files the bundle does
    /// not hold. A file that cannot be kept stops it before anything is written. Returns where the
    /// old files went.
    pub fn import(&self, roots: &Roots) -> Result<PathBuf, Stopped> {
        let kept = self
            .keep(roots)
            .map_err(|why| Stopped { why, kept: None })?;
        match self.put(roots) {
            Ok(()) => Ok(kept),
            Err(why) => Err(Stopped {
                why,
                kept: Some(kept),
            }),
        }
    }

    fn touched(&self) -> Vec<&'static Entry> {
        [self.replaces(), self.removes()].concat()
    }

    fn keep(&self, roots: &Roots) -> std::io::Result<PathBuf> {
        let mut kept = Bundle::default();
        for e in self.touched() {
            let path = roots.path(e);
            let mut hold = |path: &Path, k: String| -> std::io::Result<()> {
                if let Some(text) = text_to_keep(path)? {
                    kept.files.insert(k, text);
                }
                Ok(())
            };
            match e.kind {
                Kind::File => hold(&path, key(e, None))?,
                Kind::Folder => {
                    // The bundle's own names too: one may be a link here, which is written through.
                    let mut names: BTreeSet<String> = folder_files(&path)?.into_iter().collect();
                    names.extend(
                        (self.files.keys().filter_map(|k| entry_of(k)))
                            .filter(|(o, _)| *o == e)
                            .filter_map(|(_, child)| child.map(str::to_string)),
                    );
                    for name in names {
                        hold(&path.join(&name), key(e, Some(&name)))?;
                    }
                }
            }
            if !kept.holds(e) && roots.missing(e)? {
                kept.absent.insert(absent_key(e));
            }
        }
        std::fs::create_dir_all(&roots.config)?;
        write_numbered(&roots.config.join(BEFORE_IMPORT), &kept.render())
    }

    fn put(&self, roots: &Roots) -> std::io::Result<()> {
        for e in self.removes() {
            if e.kind == Kind::File {
                let path = roots.path(e);
                match locked_with(&path, || std::fs::remove_file(&path))? {
                    Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
                    _ => {}
                }
            }
        }
        for e in self.touched() {
            let path = roots.path(e);
            if e.kind == Kind::Folder {
                std::fs::create_dir_all(&path)?;
                for name in folder_files(&path)? {
                    if !self.files.contains_key(&key(e, Some(&name))) {
                        std::fs::remove_file(path.join(name))?;
                    }
                }
            }
        }
        for (k, text) in &self.files {
            match entry_of(k) {
                // No lock: its file would stay in the folder and go into the next bundle.
                Some((e, Some(child))) => write_changed(&roots.path(e).join(child), text)?,
                Some((e, None)) => {
                    let path = roots.path(e);
                    locked_with(&path, || write_changed(&path, text))??;
                }
                None => {}
            }
        }
        Ok(())
    }
}

/// Why an import stopped, and where the files as they were are kept when it got that far.
#[derive(Debug)]
pub struct Stopped {
    pub why: std::io::Error,
    pub kept: Option<PathBuf>,
}

/// The most a file an import replaces may hold.
const KEPT_MAX: u64 = 16 << 20;

/// The text of the file at `path`, links followed, for the kept copy: None when none is there, an
/// error naming it when a bundle cannot carry it.
fn text_to_keep(path: &Path) -> std::io::Result<Option<String>> {
    let read = match read_regular(path, KEPT_MAX) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => Err(e.to_string()),
        Ok(bytes) => String::from_utf8(bytes).map_err(|_| tr!("backup-not-text")),
    };
    read.map(Some).map_err(|why| {
        let path = path.display().to_string();
        std::io::Error::other(tr!("backup-cannot-keep", path = path, why = why))
    })
}

/// Write `text` to `path` unless it holds that already: a new file would lose the mark that lets
/// a Quick Launch button's launcher start.
fn write_changed(path: &Path, text: &str) -> std::io::Result<()> {
    if std::fs::read(path).is_ok_and(|now| now == text.as_bytes()) {
        return Ok(());
    }
    repriseconf::write_atomic(path, text)
}

/// Write `text` whole to the first free name of `path`'s numbering, never over a file; returns
/// that name.
fn write_numbered(path: &Path, text: &str) -> std::io::Result<PathBuf> {
    let (mut file, tmp) = create_temp_beside(path, None)?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| rename_numbered(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    let to = written?;
    if let Some(dir) = to.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(to)
}

/// The plain files directly in `dir`, by name; none when it is missing.
fn folder_files(dir: &Path) -> std::io::Result<Vec<String>> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut names = Vec::new();
    for entry in rd {
        let entry = entry?;
        if entry.file_type()?.is_file()
            && let Some(name) = entry.file_name().to_str()
        {
            names.push(name.to_string());
        }
    }
    names.sort();
    Ok(names)
}

/// `reprise-settings --export FILE`: writes the bundle as a document save does, so a link on the
/// path is checked as Notepad checks it, also where a missing folder is made; an error line on
/// failure.
pub fn export_to(path: &Path, roots: &Roots) -> Result<(), String> {
    let bundle = Bundle::gather(roots)
        .map_err(|e| tr!("backup-cannot-read-settings", why = e.to_string()))?;
    reprisefs::ops::write_document_making_folders(path, bundle.render().as_bytes()).map_err(|e| {
        tr!(
            "backup-cannot-write",
            path = path.display().to_string(),
            why = e.to_string()
        )
    })
}

/// Read and check the bundle at `path`.
pub fn read(path: &Path) -> Result<Bundle, String> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        tr!(
            "backup-cannot-read",
            path = path.display().to_string(),
            why = e.to_string()
        )
    })?;
    Bundle::parse(&text).map_err(|e| e.to_string())
}

/// Write `bundle`'s files under `roots` and ask the compositor to reread the remembered places;
/// the compositor rereads `config.toml` on its own. Returns where the replaced files went.
pub fn import(bundle: &Bundle, roots: &Roots) -> Result<PathBuf, String> {
    let backup = bundle.import(roots).map_err(|e| match e.kept {
        Some(kept) => tr!(
            "backup-import-stopped",
            why = e.why.to_string(),
            kept = kept.display().to_string()
        ),
        None => tr!("backup-cannot-import", why = e.why.to_string()),
    })?;
    if let Err(e) = reprisebus::tray::reload_remembered() {
        log::warn!("ReloadRemembered: {e}");
    }
    Ok(backup)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(dir: &Path) -> Roots {
        Roots {
            config: dir.join("config/reprise"),
            state: dir.join("state/reprise"),
        }
    }

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read_to(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn the_bundle_carries_settings_and_remembered_places_only() {
        let names: Vec<(Root, &str)> = ENTRIES.iter().map(|e| (e.root, e.name)).collect();
        assert_eq!(
            names,
            [
                (Root::Config, "config.toml"),
                (Root::Config, "terminal.toml"),
                (Root::Config, "notepad.toml"),
                (Root::Config, "quicklaunch"),
                (Root::State, "windows.toml"),
                (Root::State, "displays.toml"),
                (Root::State, "filedialog.toml"),
                (Root::State, "explorer.toml"),
                (Root::State, "imageviewer.toml"),
            ]
        );
    }

    #[test]
    fn export_writes_as_a_document_save_so_a_hard_linked_file_keeps_its_link() {
        let a = tempfile::tempdir().unwrap();
        put(&roots(a.path()).config.join("config.toml"), "[taskbar]\n");
        let (file, other) = (a.path().join("out.reprise"), a.path().join("other"));
        put(&file, "old");
        std::fs::hard_link(&file, &other).unwrap();
        export_to(&file, &roots(a.path())).unwrap();
        assert_eq!(read_to(&other), read_to(&file));
        assert!(read_to(&other).contains("[taskbar]"));
    }

    #[test]
    fn export_into_a_folder_that_does_not_exist_makes_it() {
        let a = tempfile::tempdir().unwrap();
        put(&roots(a.path()).config.join("config.toml"), "[taskbar]\n");
        let file = a.path().join("new/deeper/out.reprise");
        export_to(&file, &roots(a.path())).unwrap();
        assert!(read_to(&file).contains("[taskbar]"));
    }

    #[test]
    fn a_bundle_round_trips_every_file_it_gathered() {
        let a = tempfile::tempdir().unwrap();
        let from = roots(a.path());
        put(
            &from.config.join("config.toml"),
            "# mine\n[taskbar]\nauto_hide = true\n",
        );
        put(
            &from.config.join("quicklaunch/a.desktop"),
            "[Desktop Entry]\nName=A\n",
        );
        put(&from.config.join("quicklaunch/.order"), "a.desktop\n");
        put(&from.state.join("windows.toml"), "[\"set\".app]\nx = 1\n");
        put(
            &from.state.join("state.toml"),
            "run_history = [\"secret\"]\n",
        );
        put(&from.config.join("other.toml"), "x = 1\n");
        let bundle = Bundle::gather(&from).unwrap();
        let text = bundle.render();
        assert!(!text.contains("secret"), "state.toml stays home: {text}");
        assert!(!text.contains("other.toml"));
        let back = Bundle::parse(&text).unwrap();
        assert_eq!(back, bundle);
        let b = tempfile::tempdir().unwrap();
        let to = roots(b.path());
        back.import(&to).unwrap();
        assert_eq!(
            read_to(&to.config.join("config.toml")),
            "# mine\n[taskbar]\nauto_hide = true\n"
        );
        assert_eq!(
            read_to(&to.config.join("quicklaunch/.order")),
            "a.desktop\n"
        );
        assert_eq!(
            read_to(&to.state.join("windows.toml")),
            "[\"set\".app]\nx = 1\n"
        );
        assert!(!to.state.join("state.toml").exists());
        let names: Vec<&str> = back.replaces().iter().map(|e| e.name).collect();
        assert_eq!(names, ["config.toml", "quicklaunch", "windows.toml"]);
    }

    #[test]
    fn import_keeps_the_files_it_replaces_as_a_bundle() {
        let a = tempfile::tempdir().unwrap();
        let r = roots(a.path());
        put(
            &r.config.join("config.toml"),
            "[taskbar]\nauto_hide = false\n",
        );
        put(&r.config.join("quicklaunch/old.desktop"), "old\n");
        put(&r.state.join("explorer.toml"), "view = \"list\"\n");
        let mut incoming = Bundle::default();
        incoming.files.insert(
            "config/config.toml".into(),
            "[taskbar]\nauto_hide = true\n".into(),
        );
        incoming
            .files
            .insert("config/quicklaunch/new.desktop".into(), "new\n".into());
        let backup = incoming.import(&r).unwrap();
        assert_eq!(backup, r.config.join("reprise-settings-before-import.toml"));
        assert_eq!(
            read_to(&r.config.join("config.toml")),
            "[taskbar]\nauto_hide = true\n"
        );
        assert!(
            !r.config.join("quicklaunch/old.desktop").exists(),
            "the folder is replaced"
        );
        assert_eq!(read_to(&r.config.join("quicklaunch/new.desktop")), "new\n");
        assert_eq!(read_to(&r.state.join("explorer.toml")), "view = \"list\"\n");
        let kept = Bundle::parse(&read_to(&backup)).unwrap();
        assert_eq!(
            kept.files.keys().collect::<Vec<_>>(),
            ["config/config.toml", "config/quicklaunch/old.desktop"],
            "only what was replaced, not explorer.toml"
        );
        kept.import(&r).unwrap();
        assert_eq!(
            read_to(&r.config.join("config.toml")),
            "[taskbar]\nauto_hide = false\n"
        );
        assert!(r.config.join("quicklaunch/old.desktop").exists());
        assert!(!r.config.join("quicklaunch/new.desktop").exists());
    }

    #[test]
    fn importing_the_kept_bundle_removes_the_files_the_import_added() {
        let a = tempfile::tempdir().unwrap();
        let r = roots(a.path());
        put(&r.state.join("explorer.toml"), "view = \"list\"\n");
        std::fs::create_dir_all(r.config.join("quicklaunch")).unwrap();
        let mut incoming = Bundle::default();
        for (k, text) in [
            ("config/config.toml", "[taskbar]\nauto_hide = true\n"),
            ("config/quicklaunch/new.desktop", "new\n"),
            ("state/displays.toml", "[a]\n"),
            ("state/explorer.toml", "view = \"icons\"\n"),
        ] {
            incoming.files.insert(k.into(), text.into());
        }
        let backup = incoming.import(&r).unwrap();
        let kept = Bundle::parse(&read_to(&backup)).unwrap();
        let names = |l: Vec<&Entry>| l.iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(names(kept.replaces()), ["explorer.toml"]);
        assert_eq!(
            names(kept.removes()),
            ["config.toml", "quicklaunch", "displays.toml"]
        );

        let kept_again = kept.import(&r).unwrap();
        assert!(!r.config.join("config.toml").exists());
        assert!(!r.config.join("quicklaunch/new.desktop").exists());
        assert!(!r.state.join("displays.toml").exists());
        assert_eq!(read_to(&r.state.join("explorer.toml")), "view = \"list\"\n");
        let again = Bundle::parse(&read_to(&kept_again)).unwrap();
        assert_eq!(
            names(again.replaces()),
            [
                "config.toml",
                "quicklaunch",
                "displays.toml",
                "explorer.toml"
            ],
            "undoing the undo brings the import back"
        );
    }

    fn one(k: &str, text: &str) -> Bundle {
        let mut b = Bundle::default();
        b.files.insert(k.into(), text.into());
        b
    }

    #[test]
    fn each_import_keeps_its_own_copy_and_the_first_brings_the_first_state_back() {
        let a = tempfile::tempdir().unwrap();
        let r = roots(a.path());
        let config = r.config.join("config.toml");
        put(&config, "x = 0\n");
        let mut kept = Vec::new();
        for text in ["x = 1\n", "x = 2\n"] {
            let shown = r.before_import();
            kept.push(one("config/config.toml", text).import(&r).unwrap());
            assert_eq!(kept.last(), Some(&shown), "the name the question shows");
        }
        assert_eq!(
            kept,
            [
                r.config.join("reprise-settings-before-import.toml"),
                r.config.join("reprise-settings-before-import (2).toml"),
            ]
        );
        for (file, text) in kept.iter().zip(["x = 0\n", "x = 1\n"]) {
            Bundle::parse(&read_to(file)).unwrap().import(&r).unwrap();
            assert_eq!(read_to(&config), text);
        }
    }

    #[test]
    fn a_failed_import_names_the_kept_file() {
        let a = tempfile::tempdir().unwrap();
        let r = roots(a.path());
        put(&r.config.join("config.toml"), "[taskbar]\n");
        std::fs::create_dir_all(r.config.join("quicklaunch")).unwrap();
        let gone = a.path().join("unmounted/b.desktop");
        std::os::unix::fs::symlink(gone, r.config.join("quicklaunch/b.desktop")).unwrap();
        let kept = r.config.join("reprise-settings-before-import.toml");
        let why = import(&one("config/quicklaunch/b.desktop", "b\n"), &r).unwrap_err();
        assert!(why.contains(&kept.display().to_string()), "{why}");
        assert!(kept.exists());
    }

    #[test]
    fn a_linked_button_an_import_writes_through_is_in_the_kept_copy() {
        let a = tempfile::tempdir().unwrap();
        let r = roots(a.path());
        let (real, link) = (
            a.path().join("dotfiles/b.desktop"),
            r.config.join("quicklaunch/b.desktop"),
        );
        put(&real, "mine\n");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let kept = one("config/quicklaunch/b.desktop", "b\n")
            .import(&r)
            .unwrap();
        assert_eq!(read_to(&real), "b\n");
        let kept = Bundle::parse(&read_to(&kept)).unwrap();
        kept.import(&r).unwrap();
        assert_eq!(read_to(&real), "mine\n");
        assert!(link.is_symlink());
    }

    #[test]
    fn a_file_that_cannot_be_kept_stops_the_import_before_anything_is_written() {
        let a = tempfile::tempdir().unwrap();
        let r = roots(a.path());
        let config = r.config.join("config.toml");
        let button = |n: &str| r.config.join("quicklaunch").join(n);
        let mut bundle = one("config/config.toml", "x = 1\n");
        (bundle.files).insert("config/quicklaunch/b.desktop".into(), "b\n".into());
        let stops = |path: &Path| {
            let before = std::fs::read(&config).unwrap();
            let why = import(&bundle, &r).unwrap_err();
            assert!(why.contains(&path.display().to_string()), "{why}");
            assert_eq!(std::fs::read(&config).unwrap(), before);
            assert!(path.exists());
            assert_eq!(r.before_import(), r.config.join(BEFORE_IMPORT), "no copy");
        };
        put(&config, "x = 0\n");
        put(&button("picture.png"), "");
        std::fs::write(button("picture.png"), b"\x89PNG\xff").unwrap();
        stops(&button("picture.png"));
        std::fs::remove_file(button("picture.png")).unwrap();
        std::fs::create_dir(button("b.desktop")).unwrap();
        stops(&button("b.desktop"));
        std::fs::remove_dir(button("b.desktop")).unwrap();
        std::fs::write(&config, b"# caf\xe9\n").unwrap();
        stops(&config);
    }

    #[test]
    fn an_import_that_kept_nothing_names_no_file() {
        let a = tempfile::tempdir().unwrap();
        let r = roots(a.path());
        put(&a.path().join("config"), "a file where the folder goes");
        let why = import(&one("config/config.toml", ""), &r).unwrap_err();
        assert!(!why.contains("before-import"), "{why}");
    }

    #[test]
    fn a_button_the_bundle_holds_unchanged_keeps_its_file() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let a = tempfile::tempdir().unwrap();
        let r = roots(a.path());
        let button = |n: &str| r.config.join("quicklaunch").join(n);
        let mut bundle = Bundle::default();
        for n in ["same.desktop", "other.desktop"] {
            put(&button(n), "old\n");
            std::fs::set_permissions(button(n), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        for (n, text) in [("same.desktop", "old\n"), ("other.desktop", "new\n")] {
            (bundle.files).insert(format!("config/quicklaunch/{n}"), text.into());
        }
        let inode = |n: &str| std::fs::metadata(button(n)).unwrap().ino();
        let (same, other) = (inode("same.desktop"), inode("other.desktop"));
        bundle.import(&r).unwrap();
        assert_eq!(inode("same.desktop"), same);
        assert_ne!(inode("other.desktop"), other);
        let mode = std::fs::metadata(button("other.desktop")).unwrap().mode();
        assert_eq!(mode & 0o777, 0o755, "a changed launcher stays refused");
        assert_eq!(
            folder_files(&r.config.join("quicklaunch")).unwrap(),
            ["other.desktop", "same.desktop"],
            "no lock file a later bundle would carry"
        );
    }

    #[test]
    fn a_bundle_naming_an_absent_file_no_entry_gives_is_refused() {
        let with =
            |k: &str| format!("absent = [{k:?}]\n[reprise_settings]\nversion = 1\n[files]\n");
        assert_eq!(
            Bundle::parse(&with("state/displays.toml")).map(|b| b.removes().len()),
            Ok(1)
        );
        for k in ["config/quicklaunch", "state/state.toml", "config/../x"] {
            assert_eq!(
                Bundle::parse(&with(k)),
                Err(Refused::UnknownFile(k.into())),
                "{k}"
            );
        }
    }

    #[test]
    fn a_corrupt_or_foreign_file_is_refused() {
        assert!(matches!(
            Bundle::parse("not = [toml"),
            Err(Refused::NotToml(_))
        ));
        assert_eq!(
            Bundle::parse("[taskbar]\nauto_hide = true\n"),
            Err(Refused::NotABundle)
        );
        assert_eq!(
            Bundle::parse("[reprise_settings]\nversion = 2\n[files]\n"),
            Err(Refused::NewerVersion(2))
        );
        for k in [
            "config/../../.bashrc",
            "config/quicklaunch/../config.toml",
            "config/quicklaunch/a/b.desktop",
            "config/windows.toml",
            "state/state.toml",
            "config/config.toml/x",
        ] {
            let text = format!("[reprise_settings]\nversion = 1\n[files]\n{k:?} = \"x\"\n");
            assert_eq!(
                Bundle::parse(&text),
                Err(Refused::UnknownFile(k.into())),
                "{k}"
            );
        }
        let bad = "[reprise_settings]\nversion = 1\n[files]\n\"config/config.toml\" = \"[x\"\n";
        assert!(matches!(Bundle::parse(bad), Err(Refused::BadConfig(_))));
    }

    #[test]
    fn export_suggests_a_dated_name() {
        assert_eq!(
            suggested_name((2026, 3, 7)),
            "reprise-settings-2026-03-07.toml"
        );
    }
}
