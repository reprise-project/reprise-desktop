//! Clean Up: what the Recycle Bin, the thumbnail cache, the user's cache folder, crash dumps,
//! unused Flatpak runtimes, the package cache and old system logs take, and removing them.
//!
//! A folder part is emptied only from inside itself: opened without following a link, the user's
//! own, and with no link followed or mounted drive entered below it. [`Places::refuse_kept`] says
//! which folders are refused.
//!
//! Flatpak decides which runtimes are unused: a removal asks it again and removes only the
//! confirmed ones it still calls unused. Crash dumps are only counted, as the system owns their
//! files. The package cache and old logs go through the system's own tools, run as root by pkexec
//! with constant command lines: nothing counted here reaches them.

use crate::ops::at::{c_path, cwd, open_dir, stat_fd};
use crate::ops::{Failures, entries_at, erase_all_at};
use crate::trash::{Bins, Counted};
use crate::{pkexec, subprocess};
use reprisebus::polkit::Verdict;
use std::collections::HashSet;
use std::ffi::{CStr, OsStr, OsString};
use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    RecycleBin,
    Thumbnails,
    Coredumps,
    Flatpak,
    Packages,
    Journals,
    Caches,
}

impl Part {
    pub const ALL: [Part; 7] = [
        Part::RecycleBin,
        Part::Thumbnails,
        Part::Coredumps,
        Part::Flatpak,
        Part::Packages,
        Part::Journals,
        Part::Caches,
    ];

    /// Whether its box is checked when Clean Up opens.
    pub fn checked_first(self) -> bool {
        matches!(self, Part::RecycleBin | Part::Thumbnails)
    }

    /// Whether [`Places::clean`] runs the system's own tool as root for it, through pkexec.
    pub fn as_root(self) -> bool {
        matches!(self, Part::Packages | Part::Journals)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Bytes on disk.
    pub size: u64,
    /// False for crash dumps, a folder [`Places::refuse_kept`] refuses, and what is `held`.
    pub removable: bool,
    /// The packages are those of an update that installs at the next restart.
    pub held: bool,
    /// The folder a folder part empties.
    pub folder: Option<PathBuf>,
    /// The Recycle Bin's items, which are all that go.
    pub bin: Counted,
    /// The runtimes Flatpak calls unused.
    pub items: Vec<Runtime>,
    /// The cache folder's entries, largest first.
    pub caches: Vec<Cache>,
}

/// Why [`Places::clean`] left something of a part.
#[derive(Debug)]
pub enum Uncleaned {
    /// The password prompt was dismissed: nothing to tell.
    Dismissed,
    /// polkit refused.
    NotAllowed,
    /// See [`Found::held`].
    Held,
    Failed(io::Error),
}

impl From<io::Error> for Uncleaned {
    fn from(e: io::Error) -> Self {
        Uncleaned::Failed(e)
    }
}

impl Found {
    fn nothing(removable: bool) -> Found {
        Found {
            removable,
            ..Found::default()
        }
    }

    /// The names of the cache folder's entries it holds.
    fn names(&self) -> impl Iterator<Item = &OsStr> {
        (self.caches.iter().flat_map(|c| &c.names)).map(OsString::as_os_str)
    }
}

/// How many entries of the cache folder stand on their own; the rest are one [`Cache`].
const CACHE_ROWS: usize = 10;

/// An entry of the cache folder, or the many small ones after the largest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cache {
    pub names: Vec<OsString>,
    pub size: u64,
}

impl Cache {
    /// The one entry's name; None for the small ones together.
    pub fn name(&self) -> Option<&OsStr> {
        match &self.names[..] {
            [one] => Some(one),
            _ => None,
        }
    }
}

/// `entries` largest first: the [`CACHE_ROWS`] largest that take space, then the rest as one.
fn caches(mut entries: Vec<(OsString, u64)>) -> Vec<Cache> {
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let own = (entries.iter().take(CACHE_ROWS))
        .take_while(|(_, size)| *size > 0)
        .count();
    let rest = entries.split_off(own);
    let mut caches: Vec<Cache> = (entries.into_iter())
        .map(|(name, size)| Cache {
            names: vec![name],
            size,
        })
        .collect();
    if !rest.is_empty() {
        caches.push(Cache {
            size: rest.iter().map(|(_, size)| size).sum(),
            names: rest.into_iter().map(|(name, _)| name).collect(),
        });
    }
    caches
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runtime {
    pub id: String,
    pub arch: String,
    pub branch: String,
    /// In the system installation, not the user's.
    pub system: bool,
}

impl Runtime {
    pub fn full_ref(&self) -> String {
        format!("runtime/{}/{}/{}", self.id, self.arch, self.branch)
    }
}

const THUMBNAILS: &CStr = c"thumbnails";

/// What Program caches leaves in the cache folder, neither counted nor removed: the thumbnails, a
/// part of their own, and the files nothing makes again. Those are the copies Undo puts back into
/// zips ([`crate::undo::SharedUndo::kept_dir`]), files opened or copied out of archives
/// ([`crate::archive::scratch`]), files received over Bluetooth and not saved yet, what rclone has
/// not uploaded yet, the state of its two-way syncs, the Local History of JetBrains programs and
/// Android Studio, the words IBus's Pinyin and Bopomofo learned, and Evolution's mail, contacts
/// and calendars, which hold changes made offline. A `*` is any one name; [`caches_kept`] resolves it.
const CACHES_KEEP: [&str; 16] = [
    "thumbnails",
    "obexd",
    "reprise/zip-undo",
    "reprise/archives",
    "rclone/vfs",
    "rclone/vfsMeta",
    "rclone/bisync",
    "JetBrains/*/LocalHistory",
    "Google/*/LocalHistory",
    "ibus/libpinyin",
    "ibus/libbopomofo",
    "evolution/addressbook",
    "evolution/calendar",
    "evolution/mail",
    "evolution/memos",
    "evolution/tasks",
];

/// [`CACHES_KEEP`] in the cache folder `cache`, relative to it, each `*` as the names whose path is
/// there now. What cannot be read is taken as there, and a folder that cannot be listed is kept
/// whole.
fn caches_kept(cache: &Path) -> Vec<PathBuf> {
    let gone = |e: &io::Error| {
        matches!(
            e.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
        )
    };
    let mut kept = Vec::new();
    for path in CACHES_KEEP {
        let Some((above, below)) = path.split_once("/*/") else {
            kept.push(path.into());
            continue;
        };
        let names: io::Result<Vec<_>> = std::fs::read_dir(cache.join(above))
            .and_then(|dir| dir.map(|e| Ok(e?.file_name())).collect());
        match names {
            Ok(names) => kept.extend(
                (names.iter())
                    .map(|name| Path::new(above).join(name).join(below))
                    .filter(
                        |path| !matches!(cache.join(path).symlink_metadata(), Err(e) if gone(&e)),
                    ),
            ),
            Err(e) if gone(&e) => {}
            Err(_) => kept.push(above.into()),
        }
    }
    kept
}

/// The package cache, by the tool that empties it.
#[derive(Clone, Debug)]
pub enum Packages {
    /// pacman's, by pacman-contrib's `paccache`.
    Pacman { paccache: PathBuf },
    /// apt's, by `apt-get clean`, which keeps no package, not even those of the offline update
    /// PackageKit prepared there: `prepared` tells of one, and while it does nothing is removed.
    Apt {
        apt_get: PathBuf,
        /// `/var/cache/apt`.
        cache: PathBuf,
        prepared: fn() -> bool,
    },
}

/// `paccache -k2`'s dry run, listing each file it would remove by its path, and its removal.
const PACCACHE_LIST: [&str; 3] = ["-dvv", "-k2", "--nocolor"];
const PACCACHE_REMOVE: [&str; 2] = ["-r", "-k2"];
const APT_CLEAN: [&str; 1] = ["clean"];

impl Packages {
    fn system() -> Option<Packages> {
        let pacman = installed("/usr/bin/pacman").is_some();
        match (
            installed("/usr/bin/paccache"),
            installed("/usr/bin/apt-get"),
        ) {
            (Some(paccache), _) if pacman => Some(Packages::Pacman { paccache }),
            (_, Some(apt_get)) if !pacman => Some(Packages::Apt {
                apt_get,
                cache: "/var/cache/apt".into(),
                prepared: update_prepared,
            }),
            _ => None,
        }
    }

    /// Whether an update waits in the cache for a restart.
    fn held(&self) -> bool {
        matches!(self, Packages::Apt { prepared, .. } if prepared())
    }

    /// The bytes on disk of the files it would remove, of those the user may see.
    fn size(&self) -> u64 {
        match self {
            Packages::Pacman { paccache } => match run(paccache, &PACCACHE_LIST) {
                Ok(ran) => (ran.stdout.lines().filter(|l| l.starts_with('/')))
                    .filter_map(|l| std::fs::symlink_metadata(l).ok())
                    .map(|m| m.blocks() * 512)
                    .sum(),
                Err(e) => {
                    log::warn!("clean up: paccache: {e}");
                    0
                }
            },
            Packages::Apt { cache, .. } => {
                let archives = cache.join("archives");
                files_size(&archives, |name, _| name != "lock")
                    + files_size(&archives.join("partial"), |_, _| true)
                    + files_size(cache, |name, _| {
                        name == "pkgcache.bin" || name == "srcpkgcache.bin"
                    })
            }
        }
    }
}

/// PackageKit's mark of a prepared offline update.
const PREPARED_UPDATE: &str = "/var/lib/PackageKit/prepared-update";

/// Falls back to PackageKit's mark on disk when it does not answer.
fn update_prepared() -> bool {
    let status = reprisebus::system()
        .ok()
        .and_then(|bus| reprisebus::wait(reprisebus::offline::status(&bus)));
    match status {
        Some(s) => s.prepared,
        None => Path::new(PREPARED_UPDATE).exists(),
    }
}

/// The system's journal files.
#[derive(Clone, Debug)]
pub struct Journals {
    pub journalctl: PathBuf,
    /// This machine's folders of them, on disk and in memory.
    pub folders: Vec<PathBuf>,
}

/// Archived journal files whose first entry is older go, with their younger entries: `journalctl`
/// judges a file by its first alone. journald starts a new file after a month unless
/// `MaxFileSec=` says otherwise.
pub const JOURNAL_DAYS: u64 = 45;
const JOURNAL_VACUUM: [&str; 1] = ["--vacuum-time=45days"];

impl Journals {
    fn system() -> Option<Journals> {
        let id = std::fs::read_to_string("/etc/machine-id").ok()?;
        let at = |root: &str| Path::new(root).join(id.trim());
        Some(Journals {
            journalctl: installed("/usr/bin/journalctl")?,
            folders: vec![at("/var/log/journal"), at("/run/log/journal")],
        })
    }

    /// The bytes on disk of the files begun more than [`JOURNAL_DAYS`] before `now`.
    fn size(&self, now: SystemTime) -> u64 {
        let age = Duration::from_secs(JOURNAL_DAYS * 24 * 60 * 60);
        let Some(limit) = now.checked_sub(age) else {
            return 0;
        };
        let old = |name: &OsStr, m: &Metadata| {
            let named = name.to_str().and_then(archived_since);
            // The file's own times count too, where they are older than the name's.
            named.is_some_and(|t| {
                t < limit
                    || [m.modified(), m.created()]
                        .into_iter()
                        .flatten()
                        .any(|t| t < limit)
            })
        };
        self.folders.iter().map(|f| files_size(f, old)).sum()
    }
}

/// When the file's first entry was written, as journald puts it in the name:
/// `system@SOURCE-SEQNUM-TIME.journal`, or `system@TIME-RANDOM.journal~` for a damaged file. None
/// for a file in use and for other files.
fn archived_since(name: &str) -> Option<SystemTime> {
    let (stem, damaged) = match name.strip_suffix(".journal~") {
        Some(stem) => (stem, true),
        None => (name.strip_suffix(".journal")?, false),
    };
    let fields: Vec<&str> = stem.rsplit_once('@')?.1.split('-').collect();
    let usec = match (damaged, &fields[..]) {
        (false, [_, _, time]) | (true, [time, _]) => u64::from_str_radix(time, 16).ok()?,
        _ => return None,
    };
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_micros(usec))
}

/// The bytes on disk of the files right in `folder` that `counts` picks by name.
fn files_size(folder: &Path, counts: impl Fn(&OsStr, &Metadata) -> bool) -> u64 {
    let Ok(rd) = std::fs::read_dir(folder) else {
        return 0;
    };
    rd.flatten()
        .filter_map(|e| Some((e.file_name(), e.metadata().ok()?)))
        .filter(|(name, m)| m.is_file() && counts(name, m))
        .map(|(_, m)| m.blocks() * 512)
        .sum()
}

fn installed(path: &str) -> Option<PathBuf> {
    Some(PathBuf::from(path)).filter(|p| p.is_file())
}

/// Flatpak's installations, by the option that picks each.
const INSTALLATIONS: [(&str, bool); 2] = [("--user", false), ("--system", true)];

/// The polkit action that Flatpak's helper checks for a runtime of the system installation.
const RUNTIME_UNINSTALL: &str = "org.freedesktop.Flatpak.runtime-uninstall";

const LIST_DEADLINE: Duration = Duration::from_secs(60);
/// Long enough for a password asked for the system installation.
const REMOVE_DEADLINE: Duration = Duration::from_secs(15 * 60);

/// The user's folders a cache folder must not be or hold, by `user-dirs.dirs` key and fallback.
const USER_DIRS: [(&str, &str); 8] = [
    ("DESKTOP", "Desktop"),
    ("DOCUMENTS", "Documents"),
    ("DOWNLOAD", "Downloads"),
    ("MUSIC", "Music"),
    ("PICTURES", "Pictures"),
    ("PUBLICSHARE", "Public"),
    ("TEMPLATES", "Templates"),
    ("VIDEOS", "Videos"),
];

/// Where the parts are on this system; a part with no place is not offered.
#[derive(Clone, Debug)]
pub struct Places {
    /// `$XDG_CACHE_HOME`.
    pub cache: Option<PathBuf>,
    pub bins: Option<Bins>,
    pub flatpak: Option<PathBuf>,
    /// Asked about only while it exists: `flatpak --user` creates a missing one.
    pub flatpak_user: Option<PathBuf>,
    pub coredumpctl: Option<PathBuf>,
    /// Runs the tools behind the next two; without it neither is offered.
    pub pkexec: Option<PathBuf>,
    pub packages: Option<Packages>,
    pub journals: Option<Journals>,
    pub uid: u32,
    /// `$HOME`: a cache folder there or above it is refused.
    pub home: Option<PathBuf>,
    /// Folders a cache folder must not be or hold.
    pub kept: Vec<PathBuf>,
}

impl Places {
    pub fn system() -> Places {
        let program = crate::autostart::find_program;
        let kept = [
            reprisexdg::config_home(),
            reprisexdg::data_home(),
            reprisexdg::state_home(),
        ];
        let user_dirs = USER_DIRS.map(|(key, fallback)| crate::places::user_dir(key, fallback));
        Places {
            cache: reprisexdg::cache_home(),
            bins: Bins::system(),
            flatpak: program("flatpak"),
            flatpak_user: flatpak_user(),
            coredumpctl: program("coredumpctl"),
            pkexec: installed(pkexec::PATH),
            packages: Packages::system(),
            journals: Journals::system(),
            // SAFETY: getuid cannot fail.
            uid: unsafe { libc::getuid() },
            home: std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|h| h.is_absolute()),
            kept: kept.into_iter().chain(user_dirs).flatten().collect(),
        }
    }

    /// The parts this system has, in [`Part::ALL`] order.
    pub fn parts(&self) -> Vec<Part> {
        let has = |p: Part| match p {
            Part::RecycleBin => self.bins.is_some(),
            Part::Thumbnails | Part::Caches => self.cache.is_some(),
            Part::Coredumps => self.coredumpctl.is_some(),
            Part::Flatpak => self.flatpak.is_some(),
            Part::Packages => self.pkexec.is_some() && self.packages.is_some(),
            Part::Journals => self.pkexec.is_some() && self.journals.is_some(),
        };
        Part::ALL.into_iter().filter(|p| has(*p)).collect()
    }

    /// A long count gives up, with what it has, once `stop` is set.
    pub fn measure(&self, part: Part, stop: &AtomicBool) -> Found {
        match part {
            Part::RecycleBin => match &self.bins {
                Some(bins) => {
                    let bin = bins.counted();
                    Found {
                        size: (bin.bins().iter())
                            .map(|b| crate::bincap::used(b.root()))
                            .sum(),
                        bin,
                        ..Found::nothing(true)
                    }
                }
                None => Found::nothing(false),
            },
            Part::Thumbnails => self.measure_folder(true, stop),
            Part::Caches => self.measure_folder(false, stop),
            Part::Coredumps => Found {
                size: (self.coredumpctl.as_deref()).map_or(0, |p| coredumps(p, self.uid)),
                ..Found::nothing(false)
            },
            Part::Flatpak => match &self.flatpak {
                Some(p) => unused_runtimes(p, installations(self.flatpak_user.as_deref()), stop),
                None => Found::nothing(false),
            },
            Part::Packages => {
                let held = self.packages.as_ref().is_some_and(Packages::held);
                Found {
                    size: self.packages.as_ref().map_or(0, Packages::size),
                    held,
                    ..Found::nothing(!held)
                }
            }
            Part::Journals => Found {
                size: (self.journals.as_ref()).map_or(0, |j| j.size(SystemTime::now())),
                ..Found::nothing(true)
            },
        }
    }

    /// For the Recycle Bin, Flatpak and the cache folder only what `confirmed` lists goes. One item
    /// that fails does not stop the rest; the error is the first failure.
    pub fn clean(&self, part: Part, confirmed: &Found) -> Result<(), Uncleaned> {
        match part {
            Part::RecycleBin => confirmed.bin.erase().map(|_| ())?,
            Part::Thumbnails => {
                let (fd, path) = self.thumbnails()?;
                empty_folder(fd.as_fd(), &path, &[], &|_| true)?;
            }
            Part::Caches => {
                let (fd, path) = self.cache()?;
                let names: HashSet<&OsStr> = confirmed.names().collect();
                empty_folder(fd.as_fd(), &path, &caches_kept(&path), &|name| {
                    names.contains(name)
                })?;
            }
            Part::Coredumps => return Err(io::Error::from(io::ErrorKind::PermissionDenied).into()),
            Part::Flatpak => {
                if let Some(p) = &self.flatpak {
                    remove_confirmed(p, &confirmed.items, crate::flatpak::verdict)?;
                }
            }
            Part::Packages => match &self.packages {
                Some(Packages::Pacman { paccache }) => self.as_root(paccache, &PACCACHE_REMOVE)?,
                Some(p) if p.held() => return Err(Uncleaned::Held),
                Some(Packages::Apt { apt_get, .. }) => self.as_root(apt_get, &APT_CLEAN)?,
                None => {}
            },
            Part::Journals => {
                if let Some(j) = &self.journals {
                    self.as_root(&j.journalctl, &JOURNAL_VACUUM)?;
                }
            }
        }
        Ok(())
    }

    /// pkexec's prompt shows the command line.
    fn as_root(&self, program: &Path, args: &[&str]) -> Result<(), Uncleaned> {
        let pkexec = (self.pkexec.as_deref()).ok_or(io::Error::from(io::ErrorKind::NotFound))?;
        let mut cmd = pkexec::command_by(pkexec, program)?;
        let ran = output(quiet(&mut cmd, args), REMOVE_DEADLINE)?;
        if ran.status.success() {
            return Ok(());
        }
        let e = failure(&ran);
        let program = program.display();
        log::warn!("clean up: pkexec {program} {}: {e}", args.join(" "));
        let code = ran.status.code();
        Err(match code {
            Some(pkexec::DISMISSED) => Uncleaned::Dismissed,
            _ if pkexec::not_authorized(code, &ran.stderr) => Uncleaned::NotAllowed,
            _ => Uncleaned::Failed(e),
        })
    }

    /// What is left of `confirmed` after a [`Places::clean`] of `part` that failed.
    pub fn left(&self, part: Part, confirmed: &Found) -> u64 {
        let stop = AtomicBool::new(false);
        if part != Part::Caches {
            return self.measure(part, &stop).size;
        }
        let names: HashSet<&OsStr> = confirmed.names().collect();
        let Ok((_, path)) = self.cache() else {
            return 0;
        };
        (entry_sizes(&path, &caches_kept(&path), &stop).iter())
            .filter(|(name, _)| names.contains(name.as_os_str()))
            .map(|(_, size)| size)
            .sum()
    }

    fn cache(&self) -> io::Result<(OwnedFd, PathBuf)> {
        let path = self.cache.clone().ok_or(io::ErrorKind::NotFound)?;
        if !path.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let fd = own_folder(self.uid, cwd(), &c_path(&path)?)?;
        self.refuse_kept(fd.as_fd(), &path)?;
        Ok((fd, path))
    }

    fn thumbnails(&self) -> io::Result<(OwnedFd, PathBuf)> {
        let (cache, path) = self.cache()?;
        let fd = own_folder(self.uid, cache.as_fd(), THUMBNAILS)?;
        let path = path.join(OsStr::from_bytes(THUMBNAILS.to_bytes()));
        self.refuse_kept(fd.as_fd(), &path)?;
        Ok((fd, path))
    }

    /// Refuses the folder open as `fd` (at `path`) when there is no `$HOME`, or it is `$HOME` or
    /// above it, a drive's root other than `$HOME/.cache` itself, or one of [`Places::kept`] or
    /// above one (as written or with its links resolved), comparing device and inode.
    fn refuse_kept(&self, fd: BorrowedFd, path: &Path) -> io::Result<()> {
        let refused = Err(io::ErrorKind::PermissionDenied.into());
        let Some(home) = &self.home else {
            return refused;
        };
        let st = stat_fd(fd)?;
        let key = (st.st_dev, st.st_ino);
        let key_of = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
        let is_it = |p: &Path| key_of(p) == Some(key);
        let above = |p: &PathBuf| {
            p.ancestors().any(is_it) || p.canonicalize().is_ok_and(|c| c.ancestors().any(is_it))
        };
        let up = stat_fd(open_dir(fd, c"..", false)?.as_fd())?;
        let mounted = crate::ops::refuse_mount_point(path).is_err();
        let default_cache = std::fs::symlink_metadata(home.join(".cache"))
            .ok()
            .map(|m| (m.dev(), m.ino()));
        let up = (up.st_dev, up.st_ino);
        if foreign_root(key, up, mounted, default_cache)
            || above(home)
            || self.kept.iter().any(above)
        {
            return refused;
        }
        Ok(())
    }

    fn measure_folder(&self, thumbnails: bool, stop: &AtomicBool) -> Found {
        let opened = match thumbnails {
            true => self.thumbnails(),
            false => self.cache(),
        };
        match opened {
            Ok((_, path)) => {
                let keep = match thumbnails {
                    true => Vec::new(),
                    false => caches_kept(&path),
                };
                let entries = entry_sizes(&path, &keep, stop);
                Found {
                    size: entries.iter().map(|(_, size)| size).sum(),
                    folder: Some(path),
                    caches: match thumbnails {
                        true => Vec::new(),
                        false => caches(entries),
                    },
                    ..Found::nothing(true)
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Found::nothing(true),
            Err(e) => {
                let named = self.cache.as_ref().map(|c| match thumbnails {
                    true => c.join(OsStr::from_bytes(THUMBNAILS.to_bytes())),
                    false => c.clone(),
                });
                log::warn!("clean up: {named:?} is left alone: {e}");
                Found::nothing(false)
            }
        }
    }
}

/// Whether a folder with device and inode `at`, whose `..` is `up`, is a drive's root Clean Up
/// refuses: any but `default_cache` (`$HOME/.cache`), which may be a subvolume or tmpfs of its own.
fn foreign_root(
    at: (u64, u64),
    up: (u64, u64),
    mounted: bool,
    default_cache: Option<(u64, u64)>,
) -> bool {
    let root = mounted || up.0 != at.0 || up.1 == at.1;
    root && default_cache != Some(at)
}

/// Folder `name` in `at`, opened without following a link; one that is not `uid`'s is refused.
fn own_folder(uid: u32, at: BorrowedFd, name: &CStr) -> io::Result<OwnedFd> {
    let fd = open_dir(at, name, false)?;
    if stat_fd(fd.as_fd())?.st_uid != uid {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(fd)
}

/// What [`empty_folder`] leaves for `keep` is left out, a file with several links counts once,
/// links are not followed and mounted drives not counted. Stops with what it has once `stop` is
/// set.
fn entry_sizes(root: &Path, keep: &[PathBuf], stop: &AtomicBool) -> Vec<(OsString, u64)> {
    let keep: Vec<PathBuf> = keep.iter().map(|k| root.join(k)).collect();
    let mut sizes: Vec<(OsString, u64)> = Vec::new();
    let Ok(top) = std::fs::symlink_metadata(root) else {
        return sizes;
    };
    let mut linked = HashSet::new();
    // Each folder with the index in `sizes` of the entry it is under; None for `root`.
    let mut stack = vec![(root.to_path_buf(), None)];
    while let Some((dir, under)) = stack.pop() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let path = e.path();
            if keep.contains(&path) {
                continue;
            }
            let holds_kept = keep.iter().any(|k| k.starts_with(&path));
            let Ok(m) = e.metadata() else {
                continue;
            };
            if m.dev() != top.dev() {
                continue;
            }
            let entry = under.unwrap_or_else(|| {
                sizes.push((e.file_name(), 0));
                sizes.len() - 1
            });
            if m.nlink() > 1 && !m.is_dir() && !linked.insert(m.ino()) {
                continue;
            }
            if !holds_kept {
                let size = &mut sizes[entry].1;
                *size = size.saturating_add(m.blocks() * 512);
            }
            if m.is_dir() {
                stack.push((path, Some(entry)));
            }
        }
    }
    sizes
}

/// Removes every entry `takes` picks by name of the folder open as `dir` (at `path`), through
/// [`erase_all_at`], but the paths `keep` in it and the folders above them. A link or a mounted
/// drive where such a folder would be is left alone. Each entry that keeps something is logged
/// once; the error is the first failure.
fn empty_folder(
    dir: BorrowedFd,
    path: &Path,
    keep: &[PathBuf],
    takes: &dyn Fn(&OsStr) -> bool,
) -> io::Result<()> {
    let mut first = None;
    for (name, _) in entries_at(dir)? {
        let entry = OsStr::from_bytes(name.to_bytes());
        if !takes(entry) {
            continue;
        }
        let at = path.join(entry);
        let below: Vec<PathBuf> = (keep.iter())
            .filter_map(|k| Some(k.strip_prefix(entry).ok()?.to_path_buf()))
            .collect();
        if below.iter().any(|k| k.as_os_str().is_empty()) {
            continue;
        }
        if !below.is_empty() {
            if crate::ops::refuse_mount_point(&at).is_ok()
                && let Ok(fd) = open_dir(dir, &name, false)
                && let Err(e) = empty_folder(fd.as_fd(), &at, &below, &|_| true)
            {
                first.get_or_insert(e);
            }
            continue;
        }
        let mut failed = Failures::default();
        if let Err(e) = erase_all_at(dir, &name, &at, &mut failed)
            && e.kind() != io::ErrorKind::NotFound
        {
            failed.add(e);
        }
        if let Some(e) = failed.first {
            let n = failed.count;
            log::warn!(
                "clean up: {} is not all removed, {n} failed, the first: {e}",
                at.display()
            );
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}

/// Nothing on stdin, so a question is answered no; the C locale, as its output is read.
fn run(program: &Path, args: &[&str]) -> io::Result<subprocess::Ran> {
    let mut cmd = Command::new(program);
    output(quiet(&mut cmd, args).env("LC_ALL", "C"), LIST_DEADLINE)
}

/// Its output read, nothing to read itself.
fn quiet<'a>(cmd: &'a mut Command, args: &[&str]) -> &'a mut Command {
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
}

fn output(cmd: &mut Command, within: Duration) -> io::Result<subprocess::Ran> {
    subprocess::run(cmd, within).map_err(|e| io::Error::other(e.to_string()))
}

/// Why a program that ran failed: the last line it wrote to stderr, else its exit status.
fn failure(ran: &subprocess::Ran) -> io::Error {
    let mut lines = pkexec::said(&ran.stderr).lines().rev().map(str::trim);
    let last = lines.find(|l| !l.is_empty());
    io::Error::other(last.map_or_else(|| ran.status.to_string(), str::to_string))
}

fn coredumps(coredumpctl: &Path, uid: u32) -> u64 {
    let args = ["list", "--json=short", "--no-pager", "--quiet"];
    match run(coredumpctl, &args) {
        Ok(ran) => dumps_size(&ran.stdout, uid),
        Err(e) => {
            log::warn!("clean up: coredumpctl: {e}");
            0
        }
    }
}

#[derive(serde::Deserialize)]
struct Dump {
    uid: Option<u32>,
    corefile: Option<String>,
    size: Option<u64>,
}

/// The sizes `coredumpctl list --json=short` gives the dumps of `uid` it still has, summed.
fn dumps_size(json: &str, uid: u32) -> u64 {
    let dumps: Vec<Dump> = serde_json::from_str(json.trim()).unwrap_or_default();
    (dumps.iter())
        .filter(|d| d.uid == Some(uid) && d.corefile.as_deref() == Some("present"))
        .filter_map(|d| d.size)
        .sum()
}

/// The rows of `flatpak uninstall`'s table of changes: ` 1.     ID [ARCH] BRANCH r`, the arch
/// column shown only when a row's differs from `arch`, the machine's. A row whose operation is
/// not a removal is not one.
fn unused_rows(table: &str, arch: &str, system: bool) -> Vec<Runtime> {
    table
        .lines()
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let (num, rest) = words.split_first()?;
            let n = num.strip_suffix('.')?;
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let (id, arch, branch) = match rest {
                [id, branch, "r"] => (id, arch, branch),
                [id, arch, branch, "r"] => (id, *arch, branch),
                _ => return None,
            };
            Some(Runtime {
                id: id.to_string(),
                arch: arch.to_string(),
                branch: branch.to_string(),
                system,
            })
        })
        .collect()
}

fn ask(flatpak: &Path, args: &[&str]) -> io::Result<subprocess::Ran> {
    output(
        quiet(&mut crate::flatpak::command(flatpak), args),
        LIST_DEADLINE,
    )
}

/// With nothing on its input `flatpak uninstall --unused` lists the changes and declines them.
fn unused_in(flatpak: &Path, option: &str, system: bool) -> io::Result<Vec<Runtime>> {
    let arch = ask(flatpak, &["--default-arch"])?;
    let arch = arch.stdout.trim();
    if !arch.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') || arch.is_empty() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let args = ["uninstall", "--unused", option];
    let table = ask(flatpak, &args)?.stdout;
    Ok(unused_rows(&table, arch, system))
}

/// The user's Flatpak installation, there or not.
fn flatpak_user() -> Option<PathBuf> {
    (std::env::var_os("FLATPAK_USER_DIR").map(PathBuf::from))
        .or_else(|| reprisexdg::data_home().map(|d| d.join("flatpak")))
}

/// The installations to list, by the option that picks each: the `user`'s only while it exists.
fn installations(user: Option<&Path>) -> impl Iterator<Item = (&'static str, bool)> + use<> {
    let user = user.is_some_and(Path::exists);
    INSTALLATIONS
        .into_iter()
        .filter(move |&(_, system)| system || user)
}

/// What [`Part::Flatpak`] holds, without looking at the drives [`Places::system`] does.
pub fn unused_runtimes_now() -> Found {
    let Some(flatpak) = crate::autostart::find_program("flatpak") else {
        return Found::nothing(false);
    };
    let installations = installations(flatpak_user().as_deref());
    unused_runtimes(&flatpak, installations, &AtomicBool::new(false))
}

fn unused_runtimes(
    flatpak: &Path,
    installations: impl Iterator<Item = (&'static str, bool)>,
    stop: &AtomicBool,
) -> Found {
    let mut found = Found::nothing(true);
    for (option, system) in installations {
        let rows = match unused_in(flatpak, option, system) {
            Ok(rows) => rows,
            Err(e) => {
                log::warn!("clean up: flatpak uninstall --unused {option}: {e}");
                continue;
            }
        };
        for r in rows {
            if stop.load(Ordering::Relaxed) {
                return found;
            }
            let arch = format!("--arch={}", r.arch);
            let args = ["info", "--show-size", option, &arch, &r.id, &r.branch];
            let size = ask(flatpak, &args)
                .ok()
                .filter(|ran| ran.status.success())
                .and_then(|ran| ran.stdout.trim().parse::<u64>().ok());
            found.size += size.unwrap_or(0);
            found.items.push(r);
        }
    }
    found
}

/// Runs `flatpak` on a terminal, as it asks nowhere else, and says yes to its last question alone.
/// Any other question closes the terminal, which declines it.
fn proceed(flatpak: &Path, args: &[&str]) -> io::Result<subprocess::Ran> {
    let (mut master, slave) = terminal()?;
    let mut cmd = crate::flatpak::command(flatpak);
    quiet(&mut cmd, args)
        .stdin(slave.try_clone()?)
        .stdout(slave);
    let answers = std::thread::spawn(move || {
        let (mut line, mut byte) = (Vec::new(), [0u8]);
        while matches!(master.read(&mut byte), Ok(1)) {
            line.push(byte[0]);
            if byte[0] == b'\n' {
                line.clear();
            } else if line.ends_with(b"]: ") {
                if !line.starts_with(b"Proceed with these changes to ") {
                    log::warn!("flatpak asked {:?}", String::from_utf8_lossy(&line));
                    return;
                }
                let _ = master.write_all(b"y\n");
            }
        }
    });
    let ran = output(&mut cmd, REMOVE_DEADLINE);
    // Its copies of the slave end here, which ends the thread's read.
    drop(cmd);
    let _ = answers.join();
    ran
}

/// A new terminal's master and slave.
fn terminal() -> io::Result<(File, OwnedFd)> {
    let (mut master, mut slave) = (-1, -1);
    // SAFETY: the two out pointers are valid for the call, and null leaves out the name, the
    // settings and the size.
    let rc = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openpty made both descriptors and nothing else owns them.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    for fd in [&master, &slave] {
        // SAFETY: fcntl takes a descriptor owned above and plain flags.
        unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    Ok((File::from(master), slave))
}

/// Only those Flatpak still calls unused go, by full ref.
fn remove_confirmed(
    flatpak: &Path,
    confirmed: &[Runtime],
    verdict: impl Fn(&str) -> Verdict,
) -> Result<(), Uncleaned> {
    let mut first = None;
    for (option, system) in INSTALLATIONS {
        if !confirmed.iter().any(|r| r.system == system) {
            continue;
        }
        let still = match unused_in(flatpak, option, system) {
            Ok(rows) => rows,
            Err(e) => {
                first.get_or_insert(e.into());
                continue;
            }
        };
        let refs: Vec<String> = (still.iter())
            .filter(|r| confirmed.contains(r))
            .map(Runtime::full_ref)
            .collect();
        if refs.is_empty() {
            continue;
        }
        // With -y or --noninteractive polkit refuses without the password prompt that the system
        // installation needs.
        let mut args = vec!["uninstall", "--no-related", option];
        args.extend(refs.iter().map(String::as_str));
        let failed = match proceed(flatpak, &args) {
            Ok(ran) if ran.status.success() => continue,
            Ok(ran) => {
                let why = failure(&ran).to_string();
                match crate::flatpak::not_allowed(&why) {
                    true if verdict(RUNTIME_UNINSTALL) == Verdict::Refused => Uncleaned::NotAllowed,
                    true => Uncleaned::Dismissed,
                    false => io::Error::other(why.trim_start_matches("error: ").to_string()).into(),
                }
            }
            Err(e) => e.into(),
        };
        log::warn!("clean up: flatpak uninstall {option}: {failed:?}");
        first.get_or_insert(failed);
    }
    first.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests;
