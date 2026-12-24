//! `Place`: everywhere Explorer's address bar and tree can point. `Folder` is any
//! real directory; the others are the shell's special places, of which `Computer`
//! and `Network` have no backing directory.

use crate::mediaprobe::{MediaProbes, SongKey, picture_key, song_key};
use crate::space::Spaces;
use repriseapp::listicons::ReadIcons;
use reprisefs::listing::Item;
use reprisefs::netshare::browse::{self, ROOT};
use reprisefs::netshare::{Address, Problem, Share};
use reprisefs::opened::Opened;
use reprisefs::places::{Drive, DriveKind, home_label};
use reprisefs::portable::{self, Device};
use reprisefs::udisks::{Disk, Snapshot, Volume};
use reprisekit::controls::shellview::Field;
use reprisekit::names::natural_key;
use reprisekit::tr;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Folder(PathBuf),
    Desktop,
    Documents,
    Home,
    Computer,
    RecycleBin,
    /// The servers on the network ([`reprisefs::netshare::browse::ROOT`]), or one SMB server's
    /// shares, by address.
    Network(String),
    /// A compressed folder: the archive file and a folder inside it (empty at its top), listed
    /// by [`reprisefs::archive`]. Its items' paths are the archive's path joined with theirs, so
    /// a file operation a guard misses fails on the archive, a file, as a folder.
    Archive(PathBuf, PathBuf),
    /// A phone or camera not mounted, by its gio address and the name Computer lists it under: its
    /// Folders node, which mounts on opening. It has no folder until then. It is equal and hashes
    /// by its address alone, so a renamed device keeps its node.
    Device {
        uri: String,
        name: DeviceName,
    },
}

/// A [`Place::Device`]'s name, which equality and hashing pass over.
#[derive(Clone, Debug)]
pub struct DeviceName(pub String);

impl PartialEq for DeviceName {
    fn eq(&self, _: &DeviceName) -> bool {
        true
    }
}

impl Eq for DeviceName {}

impl std::hash::Hash for DeviceName {
    fn hash<H: std::hash::Hasher>(&self, _: &mut H) {}
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Woken when a [`HomeRead`] that missed its wait lands, once a window set it.
static HOME_WAKE: std::sync::OnceLock<repriseapp::Waker> = std::sync::OnceLock::new();

/// Files under home read once per process on a listing thread: the first ask waits
/// [`repriseapp::listjob::WAIT`], and each ask gets None until the read lands.
struct HomeRead<T> {
    value: std::sync::OnceLock<T>,
    asked: std::sync::Once,
}

impl<T: Send + Sync + 'static> HomeRead<T> {
    const fn new() -> HomeRead<T> {
        HomeRead {
            value: std::sync::OnceLock::new(),
            asked: std::sync::Once::new(),
        }
    }

    fn get(&'static self, read: fn() -> T) -> Option<&'static T> {
        self.asked.call_once(|| {
            let job = repriseapp::listjob::Job::spawn(None, move || {
                match std::panic::catch_unwind(read) {
                    Ok(value) => drop(self.value.set(value)),
                    Err(_) => {
                        log::warn!("explorer: a read under home panicked; its fallback stays")
                    }
                }
                if let Some(wake) = HOME_WAKE.get() {
                    wake.wake();
                }
            });
            job.wait(repriseapp::listjob::WAIT);
        });
        self.value.get()
    }

    fn landed(&self) -> bool {
        self.value.get().is_some()
    }
}

/// `user-dirs.dirs` with the [`crate::pane::Roots`] it names, resolved.
static USER_DIRS: HomeRead<(reprisefs::places::UserDirs, crate::pane::Roots)> = HomeRead::new();

fn read_user_dirs() -> (reprisefs::places::UserDirs, crate::pane::Roots) {
    let dirs = reprisefs::places::UserDirs::read();
    let roots = crate::pane::Roots::of(&dirs.special_folders(), |p| std::fs::canonicalize(p).ok());
    (dirs, roots)
}

static FALLBACK_DIRS: std::sync::LazyLock<reprisefs::places::UserDirs> =
    std::sync::LazyLock::new(reprisefs::places::UserDirs::default);

/// `user-dirs.dirs` ([`HomeRead`]); every folder is at its fallback until the read lands.
pub(crate) fn user_dirs() -> &'static reprisefs::places::UserDirs {
    USER_DIRS
        .get(read_user_dirs)
        .map_or(&FALLBACK_DIRS, |(d, _)| d)
}

/// Folder `dir` as the address bar writes it, for every other text that names one.
pub(crate) fn shown(dir: &Path) -> String {
    user_dirs().shown(dir)
}

/// The Pictures and Music folders as listed and as resolved ([`crate::pane::Roots`]), read
/// with [`user_dirs`]; until that read lands, the fallback's, unresolved.
pub(crate) fn roots() -> crate::pane::Roots {
    match USER_DIRS.get(read_user_dirs) {
        Some((_, roots)) => roots.clone(),
        None => crate::pane::Roots::of(&FALLBACK_DIRS.special_folders(), |_| None),
    }
}

/// Has a [`HomeRead`] that lands after this call wake the loop through `wake`.
pub(crate) fn wake_on_home_reads(wake: &repriseapp::Waker) {
    let _ = HOME_WAKE.set(wake.clone());
}

/// Whether [`user_dirs`] holds the read rather than the fallback.
pub(crate) fn user_dirs_landed() -> bool {
    USER_DIRS.landed()
}

static GLOBS: HomeRead<std::sync::Arc<reprisefs::apps::MimeDb>> = HomeRead::new();

/// The shared-mime-info globs ([`HomeRead`]); until the read lands, those outside home.
pub(crate) fn globs() -> std::sync::Arc<reprisefs::apps::MimeDb> {
    use reprisefs::apps::MimeDb;
    static OUTSIDE: std::sync::LazyLock<std::sync::Arc<MimeDb>> =
        std::sync::LazyLock::new(|| std::sync::Arc::new(reprisefs::apps::system_mime_globs()));
    let read = GLOBS.get(|| std::sync::Arc::new(reprisefs::apps::mime_globs()));
    read.cloned().unwrap_or_else(|| OUTSIDE.clone())
}

/// Whether [`globs`] holds the read rather than the fallback.
pub(crate) fn globs_landed() -> bool {
    GLOBS.landed()
}

/// The Templates folder's files, read on a worker of their own so a folder's listing never waits
/// on them past [`repriseapp::listjob::WAIT`]: past it the listing lands with the last read. While
/// a read has not answered no other starts, so a Templates folder that stopped answering holds one
/// thread per process.
pub(crate) fn templates() -> Vec<reprisefs::templates::Template> {
    static WORKER: std::sync::LazyLock<reprisexdg::worker::Worker> =
        std::sync::LazyLock::new(|| reprisexdg::worker::Worker::new("templates"));
    static LAST: std::sync::Mutex<Vec<reprisefs::templates::Template>> =
        std::sync::Mutex::new(Vec::new());
    let last = || LAST.lock().unwrap_or_else(|e| e.into_inner());
    let read = WORKER.ask(repriseapp::listjob::WAIT, move || {
        let found = read_templates();
        *last() = found.clone();
        found
    });
    read.unwrap_or_else(|| last().clone())
}

/// Held by a test to stand for a Templates folder that does not answer.
#[cfg(test)]
pub(crate) static TEMPLATES_HELD: std::sync::RwLock<()> = std::sync::RwLock::new(());

fn read_templates() -> Vec<reprisefs::templates::Template> {
    #[cfg(test)]
    drop(TEMPLATES_HELD.read());
    let dir = reprisefs::templates::dir_in(user_dirs());
    dir.map(|d| reprisefs::templates::list(&d))
        .unwrap_or_default()
}

/// The Desktop folder, `XDG_DESKTOP_DIR` else `~/Desktop` ([`user_dirs`]).
fn desktop() -> Option<PathBuf> {
    user_dirs().dir("DESKTOP", "Desktop")
}

/// The Documents folder, `XDG_DOCUMENTS_DIR` else `~/Documents` ([`user_dirs`]).
fn documents() -> Option<PathBuf> {
    user_dirs().dir("DOCUMENTS", "Documents")
}

/// `f` over the session's special folders; `None` without `$HOME`.
fn with_specials<T>(f: impl FnOnce(&Specials) -> T) -> Option<T> {
    let home = home()?;
    Some(f(&Specials {
        home: &home,
        documents: documents().as_deref(),
        desktop: desktop().as_deref(),
        trash: reprisefs::places::trash_dir().as_deref(),
    }))
}

/// The real folders that stand for a shell place.
pub struct Specials<'a> {
    pub home: &'a Path,
    pub documents: Option<&'a Path>,
    pub desktop: Option<&'a Path>,
    pub trash: Option<&'a Path>,
}

/// `p` as the address bar writes it: inside a mounted share or device, its name and the path
/// below its folder ("Test Phone/Internal shared storage"), else the path itself.
fn named_address(p: &Path, shares: &[Share]) -> String {
    let inside = (shares.iter()).find_map(|s| Some((&s.name, p.strip_prefix(&s.path).ok()?)));
    match inside {
        Some((name, rest)) if rest.as_os_str().is_empty() => name.clone(),
        Some((name, rest)) => format!("{name}/{}", rest.display()),
        None => p.display().to_string(),
    }
}

/// The folder typed text written as [`named_address`] writes it stands for.
fn named_path(text: &str, shares: &[Share]) -> Option<PathBuf> {
    (shares.iter()).find_map(|s| match text.strip_prefix(s.name.as_str())? {
        "" => Some(s.path.clone()),
        rest => Some(s.path.join(rest.strip_prefix('/')?)),
    })
}

/// Where `p` is after `from` was renamed or moved to `to`; None when it is not `from` nor under it.
pub fn renamed_path(p: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = p.strip_prefix(from).ok()?;
    Some(match rest.as_os_str().is_empty() {
        true => to.to_path_buf(),
        false => to.join(rest),
    })
}

impl Place {
    /// `p` compared exactly (nothing canonicalised) against `$HOME`, the Documents
    /// and Desktop folders and the trash's `files/`.
    pub fn from_path(p: &Path) -> Place {
        with_specials(|at| Self::from_path_in(p, at))
            .unwrap_or_else(|| Place::of_row(p).unwrap_or_else(|| Place::Folder(p.to_path_buf())))
    }

    /// `from_path` against explicit folders, so a test need not touch `$HOME`. A
    /// Documents folder set to `$HOME` itself is Home; a Desktop row's path is its place.
    pub fn from_path_in(p: &Path, at: &Specials) -> Place {
        if let Some(place) = Place::of_row(p) {
            place
        } else if p == at.home {
            Place::Home
        } else if at.documents == Some(p) {
            Place::Documents
        } else if at.desktop == Some(p) {
            Place::Desktop
        } else if at.trash == Some(p) {
            Place::RecycleBin
        } else {
            Place::Folder(p.to_path_buf())
        }
    }

    /// The place this one is after folder `from` was renamed or moved to `to`; None when it is
    /// not `from` nor under it. The Documents folder renamed is a plain folder by its new name;
    /// the Desktop and Home stay, as the tree is built on them.
    pub fn renamed(&self, from: &Path, to: &Path) -> Option<Place> {
        match self {
            Place::Folder(p) => Some(Place::from_path(&renamed_path(p, from, to)?)),
            Place::Documents => Some(Place::from_path(&renamed_path(&documents()?, from, to)?)),
            Place::Archive(file, inner) => {
                Some(Place::Archive(renamed_path(file, from, to)?, inner.clone()))
            }
            _ => None,
        }
    }

    /// The key a folder's own sort is kept under ([`crate::settings::Settings::sorts`]): its
    /// path. None for the Recycle Bin and places without a folder.
    pub fn sort_key(&self) -> Option<String> {
        let path = self.path().filter(|_| *self != Place::RecycleBin)?;
        Some(path.to_string_lossy().into_owned())
    }

    pub fn path(&self) -> Option<PathBuf> {
        match self {
            Place::Folder(p) => Some(p.clone()),
            Place::Desktop => desktop(),
            Place::Documents => documents(),
            Place::Home => home(),
            Place::RecycleBin => reprisefs::places::trash_dir(),
            Place::Computer | Place::Network(_) | Place::Archive(..) | Place::Device { .. } => None,
        }
    }

    /// The place's name; a mounted share's folder keeps gvfs's folder name ([`Place::title_in`]).
    pub fn title(&self) -> String {
        match self {
            Place::Folder(p) => match p.file_name() {
                Some(name) => name.to_string_lossy().into_owned(),
                None => "/".to_string(),
            },
            Place::Desktop => tr!("place-title-desktop"),
            Place::Documents => tr!("place-title-documents"),
            Place::Home => home_label(),
            Place::Computer => tr!("place-title-computer"),
            Place::RecycleBin => tr!("place-title-recycle-bin"),
            Place::Network(uri) if uri == ROOT => tr!("place-title-network"),
            Place::Network(uri) => Address::parse(uri).map_or_else(|| uri.clone(), |a| a.host),
            Place::Archive(file, inner) => (inner.file_name().or(file.file_name()))
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            Place::Device { name, .. } => name.0.clone(),
        }
    }

    /// The title, the folder of one of the mounted `shares` (phones and cameras among them) by its name.
    pub fn title_in(&self, shares: &[Share]) -> String {
        match self {
            Place::Folder(p) => (shares.iter().find(|s| s.path == *p))
                .map_or_else(|| self.title(), |s| s.name.clone()),
            _ => self.title(),
        }
    }

    /// The address bar's text, the mounted `shares` (phones and cameras among them) written by name.
    pub fn address_in(&self, shares: &[Share]) -> String {
        match self {
            Place::Folder(p) => named_address(p, shares),
            Place::Network(uri) if uri != ROOT => uri.clone(),
            Place::Archive(file, inner) => named_address(&nested_path(file, inner), shares),
            _ => self.title(),
        }
    }

    /// The Network place itself.
    pub fn network() -> Place {
        Place::Network(ROOT.to_string())
    }

    /// The path of the Desktop view's row for one of [`desktop_places`]. Every system call refuses
    /// its leading NUL byte, so a file operation a row's guard misses touches nothing.
    pub fn row_path(&self) -> Option<PathBuf> {
        let name = match self {
            Place::Documents => "documents",
            Place::Home => "home",
            Place::Computer => "computer",
            Place::Network(uri) if uri == ROOT => "network",
            Place::RecycleBin => "recycle-bin",
            _ => return None,
        };
        Some(PathBuf::from(format!("\0{name}")))
    }

    /// The shell place a Desktop view row's `path` ([`Place::row_path`]) stands for.
    pub fn of_row(path: &Path) -> Option<Place> {
        if !path.as_os_str().as_encoded_bytes().starts_with(b"\0") {
            return None;
        }
        (desktop_places().into_iter()).find(|p| p.row_path().as_deref() == Some(path))
    }

    pub fn icon_name(&self) -> &'static str {
        match self {
            Place::Folder(_) => "folder",
            Place::Desktop => "user-desktop",
            Place::Documents => "folder-documents",
            Place::Home => "user-home",
            Place::Computer => "computer",
            Place::RecycleBin => "user-trash",
            Place::Network(uri) if uri == ROOT => "network-workgroup",
            Place::Network(_) => "network-server",
            Place::Archive(_, inner) if inner.as_os_str().is_empty() => "package-x-generic",
            Place::Archive(..) => "folder",
            Place::Device { .. } => "phone",
        }
    }

    pub fn shell(&self) -> Option<reprisefs::places::ShellPlace> {
        use reprisefs::places::ShellPlace;
        match self {
            Place::Documents => Some(ShellPlace::Documents),
            Place::Computer => Some(ShellPlace::Computer),
            Place::Home => Some(ShellPlace::Home),
            Place::RecycleBin => Some(ShellPlace::RecycleBin),
            Place::Folder(_)
            | Place::Desktop
            | Place::Network(_)
            | Place::Archive(..)
            | Place::Device { .. } => None,
        }
    }

    /// Whether it is a folder on a server by its address, which opening connects to rather than
    /// lists.
    pub fn connects(&self) -> bool {
        matches!(self, Place::Network(uri) if Address::parse(uri).is_some_and(|a| !a.is_server()))
    }

    /// An SMB server, which lists its shares once connected.
    pub fn is_server(&self) -> bool {
        matches!(self, Place::Network(uri) if Address::parse(uri).is_some_and(|a| a.is_server()))
    }

    /// Where a pinned folder or favorite goes: a folder, one on a server among the connected
    /// `shares`, or else its address, which opening connects to.
    pub fn of_target(target: &reprisefs::pins::Target, shares: &[Share]) -> Place {
        use reprisefs::pins::Target;
        match target {
            Target::Folder(dir) => Place::from_path(dir),
            Target::Uri(uri) => match reprisefs::netshare::folder_of(uri, shares) {
                Some(dir) => Place::Folder(dir),
                // As connecting to it names it, so the window on it is known to be there.
                None => match Address::parse(uri).filter(Address::is_server) {
                    Some(server) => Place::Network(server.uri()),
                    None => Place::Network(uri.clone()),
                },
            },
        }
    }

    /// Where Up goes, given the mount points Computer lists. A drive's root (and
    /// `/`) goes up to Computer, not the directory it is mounted in. Shell places go
    /// up to the Desktop. A compressed folder opened from inside another goes up to where it lies in
    /// that one; one whose holder is not known has no parent, as its copy's own folder is a cache
    /// that empties itself.
    pub fn parent_in(&self, mounts: &[PathBuf]) -> Option<Place> {
        match self {
            Place::Folder(p) if p == Path::new("/") || mounts.iter().any(|m| m == p) => {
                Some(Place::Computer)
            }
            Place::Folder(p) => p.parent().map(Place::from_path),
            Place::Network(uri) if uri != ROOT => Some(Place::network()),
            Place::Archive(file, inner) => match inner.parent() {
                Some(up) => Some(Place::Archive(file.clone(), up.to_path_buf())),
                None => match reprisefs::archivecopy::holder(file) {
                    Some((outer, entry)) => {
                        let up = entry.parent().unwrap_or(Path::new("")).to_path_buf();
                        Some(Place::Archive(outer, up))
                    }
                    None if reprisefs::archive::is_copy(file) => None,
                    None => file.parent().map(Place::from_path),
                },
            },
            Place::Device { .. } => Some(Place::Computer),
            Place::Documents
            | Place::Home
            | Place::Computer
            | Place::RecycleBin
            | Place::Network(_) => Some(Place::Desktop),
            Place::Desktop => None,
        }
    }

    pub fn parent(&self) -> Option<Place> {
        self.parent_in(&[])
    }

    pub fn read_only(&self) -> bool {
        matches!(
            self,
            Place::Computer
                | Place::RecycleBin
                | Place::Network(_)
                | Place::Archive(..)
                | Place::Device { .. }
        )
    }

    /// The path on disk typed text stands for when it lies in a compressed folder opened from
    /// inside another that this place is in: the text starts with that one's address.
    fn nested_typed(&self, s: &str, shares: &[Share]) -> Option<PathBuf> {
        let mut at = self.clone();
        while let Place::Archive(file, _) = at {
            let (outer, _) = reprisefs::archivecopy::holder(&file)?;
            let top = Place::Archive(file.clone(), PathBuf::new()).address_in(shares);
            if let Ok(rest) = Path::new(s).strip_prefix(&top) {
                return Some(in_archive(&file, rest));
            }
            at = Place::Archive(outer, PathBuf::new());
        }
        None
    }

    /// The archive and the path inside it of an item listed in a compressed folder.
    pub fn archive_entry(&self, item: &Path) -> Option<(&Path, PathBuf)> {
        let Place::Archive(file, _) = self else {
            return None;
        };
        let inner = item.strip_prefix(file).ok()?;
        Some((file, inner.to_path_buf()))
    }

    /// What the Details pane calls this place: a shell place is a system folder, including the
    /// three that are real writable directories, and any folder of an archive a compressed one.
    pub fn folder_kind(&self) -> FolderKind {
        match self {
            Place::Folder(_) => FolderKind::File,
            Place::Archive(..) => FolderKind::Compressed,
            _ => FolderKind::System,
        }
    }

    /// Typed address-bar text or a command-line place: "Computer", "Recycle Bin" and "Network"
    /// or their URIs `computer:`, `trash:` and `network:` (`computer:///` and so on), all
    /// case-insensitive, the text the address bar shows for `here`, a mounted share's or
    /// device's name with a path below it, `~`/`~/...`, or an absolute existing directory.
    pub fn parse_address(s: &str, here: Option<&Place>) -> Option<Place> {
        let (place, dir) = Self::read_address(s, here, &[])?;
        dir.is_none_or(|d| d.is_dir()).then_some(place)
    }

    /// [`Place::parse_address`] without touching the file system, `shares` read by name: the
    /// place, and the folder still to be checked to exist when the text is a path.
    pub fn read_address(
        s: &str,
        here: Option<&Place>,
        shares: &[Share],
    ) -> Option<(Place, Option<PathBuf>)> {
        let s = s.trim();
        let lower = s.to_lowercase();
        let scheme = (lower.split_once(':'))
            .filter(|(_, rest)| rest.bytes().all(|b| b == b'/'))
            .map(|(scheme, _)| scheme);
        for (name, uri, place) in [
            ("computer", "computer", Place::Computer),
            ("recycle bin", "trash", Place::RecycleBin),
            ("network", "network", Place::network()),
        ] {
            if lower == name || scheme == Some(uri) {
                return Some((place, None));
            }
        }
        if let Some(here) = here.filter(|p| p.address_in(shares) == s) {
            return Some((here.clone(), None));
        }
        if let Some(dir) = here.and_then(|h| h.nested_typed(s, shares)) {
            return Some((Place::from_path(&dir), Some(dir)));
        }
        if let Some(dir) = named_path(s, shares) {
            let dir: PathBuf = dir.components().collect();
            return Some((Place::from_path(&dir), Some(dir)));
        }
        let expanded = if s == "~" {
            home()?
        } else if let Some(rest) = s.strip_prefix("~/") {
            home()?.join(rest)
        } else {
            PathBuf::from(s)
        };
        // Collected from its components, a typed `~/Music/` reads as browsing writes it.
        let expanded: PathBuf = expanded.components().collect();
        expanded
            .is_absolute()
            .then(|| (Place::from_path(&expanded), Some(expanded)))
    }

    /// The places from the Desktop down to `self`: the path the Folders tree walks to
    /// reach it, given the mount points Computer lists. Each link is
    /// [`Place::parent_in`], so the walk stops at the first mount root above the
    /// place and hangs it off Computer. With `/` and `/home` mounted, `/home/u/x`
    /// comes out as Desktop, Computer, `/home`, `/home/u`, `/home/u/x`.
    ///
    /// Capped at 64 links against a pathological parent chain.
    pub fn chain_in(&self, mounts: &[PathBuf]) -> Vec<Place> {
        self.chain_by(|c| c.parent_in(mounts))
    }

    /// [`Place::chain_in`] for the address crumbs: Documents hangs off the folder holding it, unless
    /// that is Home itself.
    pub fn crumb_chain_in(&self, mounts: &[PathBuf]) -> Vec<Place> {
        with_specials(|at| self.crumb_chain_with(mounts, at))
            .unwrap_or_else(|| self.chain_in(mounts))
    }

    /// [`Place::crumb_chain_in`] against explicit folders.
    pub fn crumb_chain_with(&self, mounts: &[PathBuf], at: &Specials) -> Vec<Place> {
        self.chain_by(|c| c.crumb_parent_with(mounts, at))
    }

    /// Where Up and Backspace go: the crumb before `self` ([`Place::crumb_chain_in`]).
    pub fn up_in(&self, mounts: &[PathBuf]) -> Option<Place> {
        with_specials(|at| self.crumb_parent_with(mounts, at))
            .unwrap_or_else(|| self.parent_in(mounts))
    }

    fn crumb_parent_with(&self, mounts: &[PathBuf], at: &Specials) -> Option<Place> {
        let up = |p: &Path| p.parent().map(|q| Place::from_path_in(q, at));
        match self {
            Place::Documents => (at.documents.filter(|d| *d != at.home).and_then(up))
                .or_else(|| self.parent_in(mounts)),
            Place::Folder(p) if !(p == Path::new("/") || mounts.contains(p)) => up(p),
            _ => self.parent_in(mounts),
        }
    }

    /// [`Place::chain_in`] for the navigation pane, whose roots are Home, Computer, the Network
    /// and the Recycle Bin: Documents and the Desktop hang off the folder holding them, and no
    /// chain runs up to the Desktop.
    pub fn nav_chain_in(&self, mounts: &[PathBuf]) -> Vec<Place> {
        with_specials(|at| self.nav_chain_with(mounts, at)).unwrap_or_else(|| self.chain_in(mounts))
    }

    fn nav_chain_with(&self, mounts: &[PathBuf], at: &Specials) -> Vec<Place> {
        let special = match self {
            Place::Documents => at.documents,
            Place::Desktop => at.desktop,
            _ => None,
        };
        // xdg-user-dirs sets a folder someone dropped to Home itself.
        if special == Some(at.home) {
            return Place::Home.nav_chain_with(mounts, at);
        }
        let up = |p: &Path| p.parent().map(|q| Place::from_path_in(q, at));
        self.chain_by(|c| match c {
            Place::Documents => at.documents.and_then(up),
            Place::Desktop => at.desktop.and_then(up),
            Place::Folder(p) if !(p == Path::new("/") || mounts.contains(p)) => up(p),
            _ => c.parent_in(mounts).filter(|p| *p != Place::Desktop),
        })
    }

    /// `self` and its ancestors by `parent`, outermost first.
    fn chain_by(&self, parent: impl Fn(&Place) -> Option<Place>) -> Vec<Place> {
        let mut chain = vec![self.clone()];
        while let Some(p) = chain.last().and_then(&parent) {
            chain.push(p);
            if chain.len() > 64 {
                break;
            }
        }
        chain.reverse();
        chain
    }

    pub fn chain(&self) -> Vec<Place> {
        self.chain_in(&[])
    }
}

/// The shell places under the Desktop, in the tree's order (the address drop's and the Desktop
/// view's too), ahead of the Desktop folder's own items.
pub fn desktop_places() -> [Place; 5] {
    [
        Place::Documents,
        Place::Home,
        Place::Computer,
        Place::network(),
        Place::RecycleBin,
    ]
}

pub fn not_found_text(typed: &str) -> String {
    repriseapp::navrow::panel::not_found(typed)
}

/// A folder listing, or (for `Computer`) the three device groups: name and the
/// index into `items` where it starts. Empty groups are left out.
pub struct Listed {
    pub items: Vec<Item>,
    pub groups: Vec<(String, usize)>,
    /// The drives behind Computer's rows, for Details, the status bar and the tree.
    pub drives: Vec<Drive>,
    /// Why the place could not be read.
    pub error: Option<Unread>,
    /// The place is a compressed folder of a zip that files dropped, pasted or made in it go
    /// into: a zip of the user's that takes writes ([`reprisefs::zipwrite::takes_writes`]) and
    /// holds no encrypted entry.
    pub zip_writes: bool,
    /// Where a compressed folder's Extract copies entries to: the folder holding the archive, or
    /// for one opened out of another the folder holding that one, when it takes writes.
    pub extract_to: Option<PathBuf>,
    /// How many items a folder holds that are left out as they are hidden.
    pub hidden: usize,
}

impl Listed {
    /// The items `keep` marks, in the groups still holding one.
    pub(crate) fn keeping(&self, keep: &[bool]) -> Listed {
        let kept_before = |i: usize| keep[..i.min(keep.len())].iter().filter(|k| **k).count();
        let ends = (self.groups.iter().skip(1).map(|g| g.1)).chain([keep.len()]);
        let groups = (self.groups.iter().zip(ends))
            .filter(|((_, first), end)| keep.get(*first..*end).is_some_and(|k| k.contains(&true)))
            .map(|((title, first), _)| (title.clone(), kept_before(*first)))
            .collect();
        Listed {
            items: (self.items.iter().zip(keep))
                .filter(|(_, k)| **k)
                .map(|(it, _)| it.clone())
                .collect(),
            groups,
            drives: self.drives.clone(),
            error: self.error.clone(),
            zip_writes: self.zip_writes,
            extract_to: self.extract_to.clone(),
            hidden: self.hidden,
        }
    }
}

/// Why a place could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    /// A folder or server that did not list (gone, unreachable): the view says so.
    Failed,
    /// A folder this user may not open.
    Denied,
    /// A folder on a share whose server went away, which the view says in these words.
    Silent(String),
    /// Network without what finds servers; it lists what was found all the same.
    Missing(browse::Missing),
    /// An encrypted zip the window holds no password for, which a password box asks.
    Locked,
    /// What an error box says.
    Why(String),
}

impl Unread {
    /// What Network says is not installed.
    pub fn missing_text(&self) -> Option<String> {
        match self {
            Unread::Missing(browse::Missing::Gvfs) => Some(tr!("network-needs-gvfs")),
            Unread::Missing(browse::Missing::Smb) => Some(tr!("network-needs-smb")),
            _ => None,
        }
    }
}

/// Mount points of the drives and network shares Computer lists. A subvolume on the root's
/// device is not a drive.
pub fn drive_mounts(drives: &[Drive], shares: &[Share]) -> Vec<PathBuf> {
    (drives.iter().map(|d| d.mount.clone()))
        .chain(shares.iter().map(|s| s.path.clone()))
        .collect()
}

/// A tree node's child folders: `listed`'s directories (a Desktop row as its place) minus any
/// that is a drive's mount point (a drive shows once, under Computer), and the files `compressed`
/// takes for compressed folders.
pub fn tree_subfolders(
    listed: &Listed,
    mounts: &[PathBuf],
    compressed: impl Fn(&Item) -> bool,
) -> Vec<(String, Place)> {
    (listed.items.iter())
        .filter_map(|it| {
            let place = match it.is_folder() {
                true if mounts.contains(&it.path) => return None,
                true => Place::from_path(&it.path),
                false if !it.is_dir && !it.is_link && compressed(it) => {
                    Place::Archive(it.path.clone(), PathBuf::new())
                }
                false => return None,
            };
            Some((it.name.clone(), place))
        })
        .collect()
}

/// Computer's children in the Folders tree: the rows Computer's view lists, with its names and the
/// drive kind whose icon each wears. Home is its drive-less row. An unmounted volume's node is its
/// device and a phone or camera not mounted its [`Place::Device`], each of which mounts on opening.
pub fn computer_tree_children(listed: &Listed) -> Vec<(String, Place, Option<DriveKind>)> {
    (listed.items.iter())
        .filter(|it| it.path.is_absolute() || matches!(it.drive, Some(DriveKind::Portable(_))))
        .map(|it| {
            let place = match (it.drive, it.path.is_absolute()) {
                (None, _) => Place::Home,
                (Some(_), true) => Place::Folder(it.path.clone()),
                (Some(_), false) => Place::Device {
                    uri: it.path.to_string_lossy().into_owned(),
                    name: DeviceName(it.name.clone()),
                },
            };
            (it.name.clone(), place, it.drive)
        })
        .collect()
}

/// The mounted share behind Computer's row `it`.
pub fn row_share<'a>(shares: &'a [Share], it: &Item) -> Option<&'a Share> {
    (it.drive == Some(DriveKind::Network))
        .then(|| shares.iter().find(|s| s.path == it.path))
        .flatten()
}

/// The phone or camera behind Computer's row `it`, among `devices` joined with their mounts
/// ([`portable::with_mounts`]): mounted at its path, or unmounted with its URI as the path.
pub fn row_device<'a>(devices: &'a [Device], it: &Item) -> Option<&'a Device> {
    matches!(it.drive, Some(DriveKind::Portable(_)))
        .then(|| {
            devices.iter().find(|d| match &d.mount {
                Some(m) => *m == it.path,
                None => Path::new(&d.uri) == it.path,
            })
        })
        .flatten()
}

/// The UDisks2 volume behind Computer's drive row `it`: mounted at its path, or
/// unmounted with its device as the path.
pub fn row_volume<'a>(volumes: &'a Snapshot, it: &Item) -> Option<&'a Volume> {
    it.drive?;
    volume_at(volumes, &it.path)
}

/// The volume mounted at `path`, or the unmounted one whose device `path` is.
pub fn volume_at<'a>(volumes: &'a Snapshot, path: &Path) -> Option<&'a Volume> {
    volumes.volumes.iter().find(|v| {
        v.mounts.iter().any(|m| m == path) || (v.mounts.is_empty() && Path::new(&v.device) == path)
    })
}

pub fn unmounted_volume<'a>(volumes: &'a Snapshot, it: &Item) -> Option<&'a Volume> {
    row_volume(volumes, it).filter(|v| v.mounts.is_empty())
}

/// What Eject on row `it` removes: its volume and the removable drive holding it, or no drive for
/// a disk image. `None` for a fixed disk or a drive UDisks2 does not know.
pub fn eject_target<'a>(
    volumes: &'a Snapshot,
    it: &Item,
) -> Option<(&'a Volume, Option<&'a Disk>)> {
    it.drive?;
    eject_target_at(volumes, &it.path)
}

/// [`eject_target`] for the volume at `path` ([`volume_at`]).
pub fn eject_target_at<'a>(
    volumes: &'a Snapshot,
    path: &Path,
) -> Option<(&'a Volume, Option<&'a Disk>)> {
    eject_target_of(volumes, volume_at(volumes, path)?)
}

/// What Eject on the volume `v` removes ([`eject_target`]).
pub fn eject_target_of<'a>(
    volumes: &'a Snapshot,
    v: &'a Volume,
) -> Option<(&'a Volume, Option<&'a Disk>)> {
    if !volumes.removable(v) {
        return None;
    }
    match (volumes.disk_of(v), &v.image) {
        (None, None) => None,
        (disk, _) => Some((v, disk)),
    }
}

fn empty_listed() -> Listed {
    Listed {
        items: Vec::new(),
        groups: Vec::new(),
        drives: Vec::new(),
        error: None,
        zip_writes: false,
        extract_to: None,
        hidden: 0,
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum ColumnKey {
    Name,
    Folder(PathBuf),
    Size(u64),
    Kind(String),
    Date(Option<i64>),
    Song(SongKey),
}

/// Whether row `it` stands for a file or folder on disk: not for a server or share in Network,
/// whose path is its address, nor for a drive or phone before it is mounted.
pub fn on_disk(it: &Item) -> bool {
    it.path.is_absolute() && !(it.drive.is_some() && it.path.starts_with("/dev"))
}

/// The folder an In Folder or Original Location column names: where an item in
/// the Recycle Bin was deleted from, else where it is.
pub fn folder_of(it: &Item) -> Option<&Path> {
    match &it.trashed {
        Some(t) => t.original.parent(),
        None => it.path.parent(),
    }
}

/// Whether `it`'s size shows, sorts and counts in the totals: a file's, and a Recycle Bin
/// folder's once its bin knows it ([`reprisefs::listing::read_bin`]).
pub fn sized(it: &Item) -> bool {
    !it.is_folder() || it.folder_sized
}

/// `items`' indices in the order a column showing `field` puts them. Ascending
/// lists folders ([`Item::is_folder`]) first, each part by the column's key (kind
/// case-insensitively, size and dates numerically, a folder's size as [`sized`] has it, folder
/// by path), then by name ([`natural_key`]); descending reverses that. A song or picture
/// column puts the files `media` has not read yet ([`MediaProbes::unread`]) after the other files
/// in either direction, so the rows read so far hold the top while the reads run. The Desktop's rows
/// ([`Place::of_row`]) lead either way, in the tree's order. Keys are built once per item; Total Size and Free Space read Computer's
/// drives' `spaces`, and a song column what `media` has read ([`song_key`]).
pub(crate) fn sort_order(
    items: &[Item],
    field: Field,
    asc: bool,
    spaces: &Spaces,
    media: &MediaProbes,
) -> Vec<usize> {
    let key = |i: usize| {
        let it = &items[i];
        let by = match field {
            Field::Folder => {
                ColumnKey::Folder(folder_of(it).map(Path::to_path_buf).unwrap_or_default())
            }
            Field::Size => ColumnKey::Size(if sized(it) { it.size } else { 0 }),
            Field::Kind => ColumnKey::Kind(it.kind.to_lowercase()),
            Field::Modified => ColumnKey::Date(it.modified),
            Field::Deleted => ColumnKey::Date(it.trashed.as_ref().and_then(|t| t.deleted)),
            Field::Total | Field::Free => ColumnKey::Size(spaces.key(&it.path, field)),
            Field::Track | Field::Title | Field::Artist | Field::Album | Field::Length => {
                song_key(field, media.of(it)).map_or(ColumnKey::Name, ColumnKey::Song)
            }
            Field::Taken | Field::Dimensions => ColumnKey::Song(picture_key(field, media.of(it))),
            Field::Name => ColumnKey::Name,
        };
        // An unread song or picture follows every read file either way: descending reverses the
        // keys, so there it takes the low one.
        let unread = match field {
            Field::Track | Field::Title | Field::Artist | Field::Album | Field::Length => {
                media.unread(it)
            }
            Field::Taken | Field::Dimensions => media.unread_picture(it),
            _ => false,
        };
        (!it.is_folder(), unread == asc, by, natural_key(it.label()))
    };
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_cached_key(|&i| key(i));
    if !asc {
        order.reverse();
    }
    order.sort_by_key(|&i| row_rank(&items[i]));
    order
}

/// `it`'s place among [`desktop_places`] when it is a Desktop row, else past them all.
pub(crate) fn row_rank(it: &Item) -> usize {
    (Place::of_row(&it.path))
        .and_then(|p| desktop_places().iter().position(|d| *d == p))
        .unwrap_or(usize::MAX)
}

/// [`sort_order`] run on each group's span, `firsts` being the groups' first
/// indices. An ungrouped listing (`firsts` empty) sorts whole.
pub(crate) fn sort_order_grouped(
    items: &[Item],
    firsts: &[usize],
    field: Field,
    asc: bool,
    spaces: &Spaces,
    media: &MediaProbes,
) -> Vec<usize> {
    let mut bounds: Vec<usize> = Vec::with_capacity(firsts.len() + 2);
    if firsts.first() != Some(&0) {
        bounds.push(0);
    }
    bounds.extend_from_slice(firsts);
    bounds.push(items.len());
    bounds
        .windows(2)
        .flat_map(|w| {
            sort_order(&items[w[0]..w[1]], field, asc, spaces, media)
                .into_iter()
                .map(move |i| i + w[0])
        })
        .collect()
}

pub fn bin_dirs() -> Vec<PathBuf> {
    reprisefs::trash::Bins::system()
        .map(|b| b.files_dirs())
        .unwrap_or_default()
}

/// What the Recycle Bin view watches ([`bin_watches_of`] on the system's trashes).
pub fn bin_watches() -> Vec<(PathBuf, Option<OsString>)> {
    reprisefs::trash::Bins::system()
        .map(|b| bin_watches_of(&b.roots()))
        .unwrap_or_default()
}

/// What the Recycle Bin view watches of `roots`, the home trash first: the home trash's folders
/// (`places::trash_watches`), so a trash made or moved back while it is shown lists, each other
/// drive's files folder, and each trash's `directorysizes`, which a folder's size is read from
/// once its trash operation ends.
fn bin_watches_of(roots: &[PathBuf]) -> Vec<(PathBuf, Option<OsString>)> {
    let Some((home, drives)) = roots.split_first() else {
        return Vec::new();
    };
    let drives = drives
        .iter()
        .map(|r| r.join("files"))
        .filter(|f| f.is_dir())
        .map(|f| (f, None));
    let sizes = roots
        .iter()
        .filter(|r| r.is_dir())
        .map(|r| (r.clone(), Some(OsString::from("directorysizes"))));
    reprisefs::places::trash_watches(home)
        .into_iter()
        .chain(drives)
        .chain(sizes)
        .collect()
}

/// What Computer lists besides the folders: the drives, UDisks2's volumes, gvfs's mounts (network
/// shares, phones and cameras) and the phones and cameras plugged in.
#[derive(Clone, Copy)]
pub struct Devices<'a> {
    pub drives: &'a [Drive],
    pub volumes: &'a Snapshot,
    pub shares: &'a [Share],
    pub portable: &'a [Device],
    /// The folders of other people, for Computer's view alone: the Folders tree has none.
    pub opened: &'a [Opened],
}

/// `place`'s contents: a real directory read (for `RecycleBin` each of
/// [`bin_dirs`]) filtered by `hidden` unless `show_hidden`; `Computer` builds its
/// groups from `devices`; `Network` asks gvfs and Avahi ([`browse::list`]).
pub fn list(
    place: &Place,
    globs: &reprisefs::apps::MimeDb,
    show_hidden: bool,
    devices: Devices,
) -> Listed {
    match place {
        Place::Computer => list_computer(devices),
        Place::Network(uri) => {
            let (entries, error) = match browse::list(uri) {
                Ok((entries, missing)) => (entries, missing.map(Unread::Missing)),
                Err(e) => {
                    log::info!("explorer: listing {uri}: {e:?}");
                    let why = match e {
                        Problem::NoGio => Unread::Missing(browse::Missing::Gvfs),
                        _ => Unread::Failed,
                    };
                    (Vec::new(), Some(why))
                }
            };
            Listed {
                items: entries.iter().map(network_item).collect(),
                groups: Vec::new(),
                drives: Vec::new(),
                error,
                zip_writes: false,
                extract_to: None,
                hidden: 0,
            }
        }
        Place::RecycleBin => {
            let dirs = bin_dirs();
            let items = (dirs.iter()).flat_map(|dir| reprisefs::listing::read_bin(dir, globs));
            let (items, hidden) = less_hidden(items.collect(), show_hidden);
            Listed {
                items,
                groups: Vec::new(),
                drives: Vec::new(),
                error: None,
                zip_writes: false,
                extract_to: None,
                hidden,
            }
        }
        Place::Desktop => desktop_listing(place.path().as_deref(), globs, show_hidden),
        _ => {
            let Some(dir) = place.path() else {
                return empty_listed();
            };
            let ((items, hidden), error) = match read_folder(&dir, globs, show_hidden) {
                Ok(read) => (read, None),
                Err(e) => {
                    log::info!("explorer: listing {}: {e}", dir.display());
                    let unread = match reprisefs::netshare::silent(&dir) {
                        Some(e) => Unread::Silent(e.to_string()),
                        None if e.kind() == std::io::ErrorKind::PermissionDenied => Unread::Denied,
                        None => Unread::Failed,
                    };
                    (Default::default(), Some(unread))
                }
            };
            Listed {
                items,
                groups: Vec::new(),
                drives: Vec::new(),
                error,
                zip_writes: false,
                extract_to: None,
                hidden,
            }
        }
    }
}

/// `items` without the hidden ones unless `show_hidden`, and how many that leaves out.
fn less_hidden(mut items: Vec<Item>, show_hidden: bool) -> (Vec<Item>, usize) {
    let all = items.len();
    if !show_hidden {
        items.retain(|i| !i.hidden);
    }
    let hidden = all - items.len();
    (items, hidden)
}

/// The items of `dir`, and how many hidden ones it leaves out.
fn read_folder(
    dir: &Path,
    globs: &reprisefs::apps::MimeDb,
    show_hidden: bool,
) -> std::io::Result<(Vec<Item>, usize)> {
    let items = reprisefs::listing::try_read_dir(dir, globs)?;
    Ok(less_hidden(items, show_hidden))
}

/// The Desktop: a row for each of [`desktop_places`], then the Desktop folder `dir`'s items.
pub(crate) fn desktop_listing(
    dir: Option<&Path>,
    globs: &reprisefs::apps::MimeDb,
    show_hidden: bool,
) -> Listed {
    let mut items: Vec<Item> = desktop_places().iter().filter_map(row_item).collect();
    if let Some(dir) = dir {
        items.extend(read_folder(dir, globs, show_hidden).unwrap_or_default().0);
    }
    Listed {
        items,
        groups: Vec::new(),
        drives: Vec::new(),
        error: None,
        zip_writes: false,
        extract_to: None,
        hidden: 0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderKind {
    File,
    System,
    Compressed,
}

fn row_item(place: &Place) -> Option<Item> {
    Some(Item {
        name: place.title(),
        path: place.row_path()?,
        is_dir: true,
        is_link: false,
        broken_link: false,
        exec: false,
        program: None,
        hidden: false,
        size: 0,
        modified: None,
        mime: None,
        kind: tr!("place-row-item-system-folder"),
        describing: None,
        drive: None,
        mount_root: false,
        takes_writes: false,
        has_password: false,
        allow_launching: false,
        changed: None,
        folder_sized: false,
        trashed: None,
        shortcut: None,
    })
}

/// The folder `inner` of the archive `file`, its entries read through `archives`.
pub fn archive_listing(
    archives: &reprisefs::archive::Listings,
    (file, inner): (&Path, &Path),
    globs: &reprisefs::apps::MimeDb,
    show_hidden: bool,
) -> Listed {
    match archives.entries(file).map(|entries| {
        let children = reprisefs::archive::children(&entries, inner);
        let items = (children.iter()).map(|c| archive_item(&in_archive(file, inner), c, globs));
        less_hidden(items.collect(), show_hidden)
    }) {
        Ok((items, hidden)) => Listed {
            items,
            hidden,
            zip_writes: std::fs::symlink_metadata(file)
                .is_ok_and(|m| reprisefs::zipwrite::takes_writes(&m))
                && reprisefs::zipwrite::is_zip(file)
                && !reprisefs::archive::zip_encrypted(file),
            extract_to: reprisefs::archivecopy::dialog_folder(file)
                .filter(|d| reprisefs::ops::can_write(d)),
            ..empty_listed()
        },
        Err(why) => Listed {
            error: Some(match archives.wants_key(file) {
                true => Unread::Locked,
                false => Unread::Why(why),
            }),
            ..empty_listed()
        },
    }
}

/// What the check of a typed folder found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    Place(Place),
    /// A file, which typed text opens as a double click does.
    File(Box<Item>),
    Missing,
    /// It reaches into an archive that holds no such folder.
    NotHeld(PathBuf),
}

/// The compressed folder a typed `path` that is not a folder names: a folder inside an archive
/// that opens as one. One whose archive cannot be listed is taken, so its box says why; a
/// listing another one stopped is read again.
pub(crate) fn archive_place(
    path: &Path,
    globs: &reprisefs::apps::MimeDb,
    apps: &[reprisefs::apps::AppEntry],
    archives: &reprisefs::archive::Listings,
) -> Found {
    let Some((file, inner)) = reprisefs::archive::address(path) else {
        return Found::Missing;
    };
    let mime = file
        .file_name()
        .and_then(|n| globs.mime_of_name(&n.to_string_lossy()));
    if !mime.is_some_and(|m| reprisefs::archive::opens_as_folder(&m, apps)) {
        return Found::Missing;
    }
    let held = match (0..3).find_map(|_| archives.listing(&file)) {
        Some(Ok(entries)) => reprisefs::archive::holds_folder(&entries, &inner),
        Some(Err(_)) | None => true,
    };
    match held {
        true => Found::Place(Place::Archive(file, inner)),
        false => Found::NotHeld(path.to_path_buf()),
    }
}

/// The path standing for the folder `inner` of the archive `file`: the archive's own at its top.
pub(crate) fn in_archive(file: &Path, inner: &Path) -> PathBuf {
    match inner.as_os_str().is_empty() {
        true => file.to_path_buf(),
        false => file.join(inner),
    }
}

/// [`in_archive`] as shown: a compressed folder opened from inside another by its path in that
/// one, never by its copy's.
fn nested_path(file: &Path, inner: &Path) -> PathBuf {
    let (mut file, mut inner) = (file.to_path_buf(), inner.to_path_buf());
    while let Some((outer, entry)) = reprisefs::archivecopy::holder(&file) {
        inner = in_archive(&entry, &inner);
        file = outer;
    }
    in_archive(&file, &inner)
}

/// An entry of a compressed folder's folder `dir` as a listing item: typed by its name, as
/// nothing of it is on disk to read.
fn archive_item(
    dir: &Path,
    c: &reprisefs::archive::Child,
    globs: &reprisefs::apps::MimeDb,
) -> Item {
    let is_dir = c.kind == reprisefs::archive::Kind::Folder;
    let path = dir.join(&c.name);
    let name = c.name.to_string_lossy().into_owned();
    let mime = match is_dir {
        true => Some("inode/directory".to_string()),
        false => globs.mime_of_name(&name),
    };
    let (kind, describing) =
        reprisefs::listing::kind_outside_home(globs, &path, is_dir, mime.as_deref());
    Item {
        kind,
        describing,
        hidden: name.starts_with('.'),
        name,
        path,
        is_dir,
        is_link: false,
        broken_link: false,
        exec: false,
        program: None,
        size: c.size,
        modified: c.modified,
        mime,
        drive: None,
        mount_root: false,
        takes_writes: false,
        has_password: false,
        allow_launching: false,
        changed: None,
        folder_sized: false,
        trashed: None,
        shortcut: None,
    }
}

fn drive_item(d: &Drive) -> Item {
    Item {
        name: d.name(),
        path: d.mount.clone(),
        is_dir: true,
        is_link: false,
        broken_link: false,
        exec: false,
        program: None,
        hidden: false,
        size: d.total,
        modified: None,
        mime: None,
        kind: d.kind().label(),
        describing: None,
        drive: Some(d.kind()),
        mount_root: false,
        takes_writes: false,
        has_password: false,
        allow_launching: false,
        changed: None,
        folder_sized: false,
        trashed: None,
        shortcut: None,
    }
}

/// An unmounted removable volume's row: named and iconed like the drive it
/// becomes once mounted, with its device where the mount point would be.
pub(crate) fn volume_item(volumes: &Snapshot, v: &Volume) -> Item {
    let disk = volumes.disk_of(v);
    let optical = matches!(v.fs_type.as_str(), "iso9660" | "udf");
    let kind = if disk.is_some_and(|d| d.optical) || (v.image.is_some() && optical) {
        DriveKind::Optical
    } else {
        DriveKind::Removable
    };
    Item {
        name: format!("{} ({})", v.name(disk), v.device),
        path: PathBuf::from(&v.device),
        is_dir: true,
        is_link: false,
        broken_link: false,
        exec: false,
        program: None,
        hidden: false,
        size: v.size,
        modified: None,
        mime: None,
        kind: kind.label(),
        describing: None,
        drive: Some(kind),
        mount_root: false,
        takes_writes: false,
        has_password: false,
        allow_launching: false,
        changed: None,
        folder_sized: false,
        trashed: None,
        shortcut: None,
    }
}

fn list_computer(d: Devices) -> Listed {
    let home = home().map(|h| (h, home_label()));
    build_computer(
        d.drives.to_vec(),
        d.volumes,
        d.shares,
        d.portable,
        d.opened,
        home,
    )
}

/// A row standing for something with no folder of its own to read: a network share, or a server
/// or share in the Network place, whose path is its address.
fn remote_item(name: &str, path: PathBuf, kind: DriveKind) -> Item {
    Item {
        name: name.to_string(),
        path,
        is_dir: true,
        is_link: false,
        broken_link: false,
        exec: false,
        program: None,
        hidden: false,
        size: 0,
        modified: None,
        mime: None,
        kind: kind.label(),
        describing: None,
        drive: Some(kind),
        mount_root: true,
        takes_writes: false,
        has_password: false,
        allow_launching: false,
        changed: None,
        folder_sized: false,
        trashed: None,
        shortcut: None,
    }
}

pub(crate) fn network_item(e: &browse::Entry) -> Item {
    let kind = match e.kind {
        browse::Kind::Server => DriveKind::Server,
        browse::Kind::Share => DriveKind::Network,
    };
    remote_item(&e.name, PathBuf::from(&e.uri), kind)
}

/// Computer's row of the folder `path`, shown as `name`.
fn folder_row(name: String, path: PathBuf) -> Item {
    Item {
        name,
        path,
        is_dir: true,
        is_link: false,
        broken_link: false,
        exec: false,
        program: None,
        hidden: false,
        size: 0,
        modified: None,
        mime: None,
        kind: tr!("place-build-computer-file-folder"),
        describing: None,
        drive: None,
        mount_root: false,
        takes_writes: false,
        has_password: false,
        allow_launching: false,
        changed: None,
        folder_sized: false,
        trashed: None,
        shortcut: None,
    }
}

/// The row of a folder another person opened, of which nothing inside is read: the drive may never
/// answer, and what a `.directory` there names is a stranger's.
fn opened_row(o: &Opened) -> Item {
    Item {
        mount_root: true,
        ..folder_row(o.name.clone(), o.path.clone())
    }
}

/// The icons of `items`, read on a listing's thread; those of the folders `opened` by other people
/// are all the same one, and no file of theirs.
pub(crate) fn read_icons(
    items: &[Item],
    opened: &[Opened],
    sizes: [i32; 4],
    scale: i32,
) -> ReadIcons {
    let mut icons = ReadIcons::read(items, sizes, scale);
    for (it, own) in items.iter().zip(&mut icons.own) {
        if opened.iter().any(|o| o.path == it.path) {
            *own = Some("folder-publicshare".into());
        }
    }
    icons
}

/// Computer: "Files Stored on This Computer" (the home folder `home`),
/// "Shared with Me" (the folders other people `opened`),
/// "Hard Disk Drives" (non-removable, non-optical), "Devices with Removable
/// Storage" (removable or optical drives, then unmounted removable `volumes`),
/// "Portable Devices" (the phones and cameras plugged in or mounted), then
/// "Network Locations" (the other mounted `shares`), each omitted when empty.
/// Split from `list_computer` so a test can drive it with fake drives.
fn build_computer(
    drives: Vec<Drive>,
    volumes: &Snapshot,
    shares: &[Share],
    portable: &[Device],
    opened: &[Opened],
    home: Option<(PathBuf, String)>,
) -> Listed {
    let mut items = Vec::new();
    let mut groups = Vec::new();

    if let Some((home, label)) = home {
        groups.push((
            tr!("place-build-computer-files-stored-on-this-computer"),
            items.len(),
        ));
        items.push(folder_row(label, home));
    }
    if !opened.is_empty() {
        groups.push((tr!("place-build-computer-shared-with-me"), items.len()));
        items.extend(opened.iter().map(opened_row));
    }

    let (hard, removable): (Vec<&Drive>, Vec<&Drive>) =
        drives.iter().partition(|d| d.kind().fixed());
    if !hard.is_empty() {
        groups.push((tr!("place-build-computer-hard-disk-drives"), items.len()));
        items.extend(hard.into_iter().map(drive_item));
    }
    // A volume `drives` already lists as mounted stays out even when
    // `volumes` was read before the mount.
    let unmounted: Vec<Item> = volumes
        .unmounted()
        .into_iter()
        .filter(|v| !drives.iter().any(|d| d.device == v.device))
        .map(|v| volume_item(volumes, v))
        .collect();
    if !removable.is_empty() || !unmounted.is_empty() {
        groups.push((
            tr!("place-build-computer-devices-with-removable-storage"),
            items.len(),
        ));
        items.extend(removable.into_iter().map(drive_item));
        items.extend(unmounted);
    }
    let portable = portable::with_mounts(portable, shares);
    if !portable.is_empty() {
        groups.push((tr!("place-build-computer-portable-devices"), items.len()));
        items.extend(portable.iter().map(|d| {
            let path = d.mount.clone().unwrap_or_else(|| PathBuf::from(&d.uri));
            remote_item(&d.name, path, DriveKind::Portable(d.kind))
        }));
    }
    let shares: Vec<&Share> = shares.iter().filter(|s| !s.is_portable()).collect();
    if !shares.is_empty() {
        groups.push((tr!("place-build-computer-network-locations"), items.len()));
        items.extend(
            (shares.iter()).map(|s| remote_item(&s.name, s.path.clone(), DriveKind::Network)),
        );
    }

    Listed {
        items,
        groups,
        drives,
        error: None,
        zip_writes: false,
        extract_to: None,
        hidden: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> PathBuf {
        PathBuf::from("/home/u")
    }

    #[test]
    fn the_nav_chain_reaches_documents_and_the_desktop_through_home() {
        let (h, docs, desk) = (home(), home().join("Documents"), home().join("Desktop"));
        let at = Specials {
            home: &h,
            documents: Some(&docs),
            desktop: Some(&desk),
            trash: None,
        };
        let mounts = [PathBuf::from("/")];
        let chain = |p: Place| p.nav_chain_with(&mounts, &at);
        let deeper = Place::Folder(docs.join("h7/sub"));
        assert_eq!(
            chain(deeper.clone()),
            [
                Place::Home,
                Place::Documents,
                Place::Folder(docs.join("h7")),
                deeper
            ]
        );
        assert_eq!(chain(Place::Desktop), [Place::Home, Place::Desktop]);
        assert_eq!(chain(Place::RecycleBin), [Place::RecycleBin]);
        let folder = |p: &str| Place::Folder(PathBuf::from(p));
        assert_eq!(
            chain(folder("/usr/share")),
            [
                Place::Computer,
                folder("/"),
                folder("/usr"),
                folder("/usr/share")
            ]
        );
        let mounts = [PathBuf::from("/"), PathBuf::from("/mnt/usb")];
        assert_eq!(
            folder("/mnt/usb/photos").nav_chain_with(&mounts, &at),
            [
                Place::Computer,
                folder("/mnt/usb"),
                folder("/mnt/usb/photos")
            ]
        );
        let at = Specials {
            documents: Some(&h),
            desktop: Some(&h),
            ..at
        };
        for p in [Place::Documents, Place::Desktop] {
            assert_eq!(p.nav_chain_with(&mounts, &at), [Place::Home], "set to Home");
        }
    }

    #[test]
    fn up_goes_to_the_crumb_before_the_place() {
        let (h, docs, desk) = (home(), home().join("Documents"), home().join("Desktop"));
        let at = Specials {
            home: &h,
            documents: Some(&docs),
            desktop: Some(&desk),
            trash: None,
        };
        let mounts = [PathBuf::from("/"), PathBuf::from("/mnt/usb")];
        let folder = |p: &Path| Place::Folder(p.to_path_buf());
        for place in [
            Place::Documents,
            folder(&docs.join("h7")),
            folder(&docs.join("h7/sub")),
            Place::Home,
            Place::Computer,
            folder(Path::new("/mnt/usb/photos")),
        ] {
            let crumbs = place.crumb_chain_with(&mounts, &at);
            let before = crumbs.len().checked_sub(2).map(|i| crumbs[i].clone());
            assert_eq!(place.crumb_parent_with(&mounts, &at), before, "{place:?}");
        }
        assert_eq!(
            Place::Documents.crumb_parent_with(&mounts, &at),
            Some(Place::Home)
        );
        let at = Specials {
            documents: Some(&h),
            ..at
        };
        assert_eq!(
            Place::Documents.crumb_parent_with(&mounts, &at),
            Some(Place::Desktop),
            "Documents set to Home"
        );
    }

    #[test]
    fn from_path_recognizes_home_the_xdg_folders_and_the_trash() {
        let docs = home().join("Dokumente");
        let desk = home().join("Schreibtisch");
        let trash = home().join(".local/share/Trash/files");
        let h = home();
        let at = Specials {
            home: &h,
            documents: Some(&docs),
            desktop: Some(&desk),
            trash: Some(&trash),
        };
        let from = |p: &Path| Place::from_path_in(p, &at);
        assert_eq!(from(&home()), Place::Home);
        assert_eq!(from(&docs), Place::Documents);
        assert_eq!(
            from(&home().join("Documents")),
            Place::Folder(home().join("Documents")),
            "~/Documents is a plain folder when XDG_DOCUMENTS_DIR is elsewhere"
        );
        assert_eq!(from(&desk), Place::Desktop);
        assert_eq!(
            from(&home().join("Desktop")),
            Place::Folder(home().join("Desktop")),
            "~/Desktop is a plain folder when XDG_DESKTOP_DIR is elsewhere"
        );
        assert_eq!(from(&home().join("x")), Place::Folder(home().join("x")));
        assert_eq!(
            from(&trash),
            Place::RecycleBin,
            "the trash's files folder is the Recycle Bin, which takes no writes"
        );
        // Documents set to the home folder itself is Home.
        let same = Specials {
            documents: Some(&h),
            ..at
        };
        assert_eq!(Place::from_path_in(&h, &same), Place::Home);
    }

    /// A text that names a folder writes it as the address bar does.
    #[test]
    fn a_folder_is_written_as_in_the_address_bar() {
        let dirs = user_dirs();
        let user = [("DOCUMENTS", "Documents"), ("DESKTOP", "Desktop")];
        let user = user.map(|(key, name)| dirs.dir(key, name).expect("a home folder"));
        let letters = user[0].join("Letters");
        for dir in [home(), letters, "/srv".into()].iter().chain(&user) {
            assert_eq!(shown(dir), Place::from_path(dir).address_in(&[]));
        }
    }

    /// The shell places' names, as the title bar and the address bar
    /// show them.
    #[test]
    fn the_shell_places_are_titled_computer_documents_and_the_users_home() {
        assert_eq!(Place::Computer.title(), "Computer");
        assert_eq!(Place::Documents.title(), "Documents");
        assert_eq!(Place::Home.title(), home_label());
        assert_eq!(Place::Documents.address_in(&[]), "Documents");
        assert_eq!(Place::Home.icon_name(), "user-home");
        // A listing shows the home folder with Home's icon too.
        assert_eq!(
            reprisefs::places::special_folders().first(),
            super::home().map(|h| (h, "user-home")).as_ref()
        );
    }

    #[test]
    fn a_folder_inside_a_mount_is_addressed_by_its_name_and_read_back() {
        let root = PathBuf::from("/run/user/1000/gvfs/mtp:host=Reprise_Test_Phone");
        let names = [Share {
            name: "Test Phone".into(),
            icon: String::new(),
            path: root.clone(),
            backend: "mtp".into(),
            host: "Reprise_Test_Phone".into(),
        }];
        let inner = root.join("Internal shared storage/DCIM");
        assert_eq!(named_address(&root, &names), "Test Phone");
        assert_eq!(
            named_address(&inner, &names),
            "Test Phone/Internal shared storage/DCIM"
        );
        assert_eq!(
            named_address(Path::new("/run/user/1000/gvfs"), &names),
            "/run/user/1000/gvfs",
            "gvfs's own folder keeps its path"
        );
        assert_eq!(named_path("Test Phone", &names), Some(root.clone()));
        assert_eq!(
            named_path("Test Phone/Internal shared storage/DCIM", &names),
            Some(inner)
        );
        assert_eq!(named_path("Test Phones", &names), None);
        assert_eq!(named_path("/run/user/1000/gvfs", &names), None);
    }

    #[test]
    fn parent_chain_reaches_computer_then_desktop_then_none() {
        assert_eq!(
            Place::Folder(PathBuf::from("/")).parent(),
            Some(Place::Computer)
        );
        assert_eq!(Place::Computer.parent(), Some(Place::Desktop));
        assert_eq!(Place::Desktop.parent(), None);
        assert_eq!(Place::Documents.parent(), Some(Place::Desktop));
        assert_eq!(Place::Home.parent(), Some(Place::Desktop));
        assert_eq!(Place::RecycleBin.parent(), Some(Place::Desktop));
    }

    /// Only Computer and Recycle Bin are names; the old long names and
    /// Documents are not, outside the window already showing it.
    #[test]
    fn parse_address_matches_special_names_case_insensitively() {
        assert_eq!(
            Place::parse_address("Computer", None),
            Some(Place::Computer)
        );
        assert_eq!(
            Place::parse_address("COMPUTER", None),
            Some(Place::Computer)
        );
        assert_eq!(
            Place::parse_address("recycle bin", None),
            Some(Place::RecycleBin)
        );
        for gone in [
            "My Computer",
            "My Documents",
            "My Network Places",
            "Documents",
        ] {
            assert_eq!(Place::parse_address(gone, None), None, "{gone}");
        }
        // Enter on the address the window shows re-lists that place.
        let docs = Some(&Place::Documents);
        assert_eq!(
            Place::parse_address("Documents", docs),
            Some(Place::Documents)
        );
        let home = Place::Home;
        assert_eq!(
            Place::parse_address(&home_label(), Some(&home)),
            Some(Place::Home)
        );
    }

    #[test]
    fn parse_address_maps_place_uris_to_their_places() {
        for (uri, place) in [
            ("computer:", Place::Computer),
            ("computer:///", Place::Computer),
            ("Computer:///", Place::Computer),
            ("trash:", Place::RecycleBin),
            ("TRASH:///", Place::RecycleBin),
            ("network:", Place::network()),
            ("network:///", Place::network()),
        ] {
            assert_eq!(Place::parse_address(uri, None), Some(place), "{uri}");
        }
        for not in [
            "computer:///x",
            "trash:/a",
            "recycle bin:",
            "home:",
            "trash",
        ] {
            assert_eq!(Place::parse_address(not, None), None, "{not}");
        }
    }

    #[test]
    fn parse_address_expands_home_and_rejects_missing_paths() {
        assert_eq!(Place::parse_address("~", None), Some(Place::Home));
        assert_eq!(Place::parse_address("/no/such/dir", None), None);
        assert_eq!(
            Place::parse_address("/tmp", None),
            Some(Place::from_path(Path::new("/tmp")))
        );
    }

    #[test]
    fn a_typed_path_drops_its_trailing_slash() {
        let shares = [share()];
        let docs = format!("{}/docs", share().path.display());
        for (typed, want) in [
            ("/tmp/", "/tmp"),
            ("/usr//share/./", "/usr/share"),
            ("public on nas/docs/", docs.as_str()),
        ] {
            let (place, dir) = Place::read_address(typed, None, &shares).expect(typed);
            assert_eq!(dir.as_deref(), Some(Path::new(want)), "{typed}");
            assert_eq!(place.address_in(&[]), want, "{typed}");
        }
    }

    /// What the address bar puts in the box when the text is nowhere.
    #[test]
    fn an_unparsable_address_gets_not_found_wording() {
        assert_eq!(Place::parse_address("nowhere", None), None);
        assert_eq!(
            not_found_text("nowhere"),
            "Cannot find 'nowhere'. Check the spelling and try again."
        );
    }

    /// `/usr/share` hangs off the root drive under Computer, which is
    /// the chain `tree_follow` expands, and the root drive is a child
    /// Computer really offers.
    #[test]
    fn a_plain_folder_hangs_off_the_root_drive_under_computer() {
        assert_eq!(
            Place::Folder(PathBuf::from("/usr/share")).chain(),
            vec![
                Place::Desktop,
                Place::Computer,
                Place::Folder(PathBuf::from("/")),
                Place::Folder(PathBuf::from("/usr")),
                Place::Folder(PathBuf::from("/usr/share")),
            ]
        );
        let mounts = "/dev/sda2 / ext4 rw 0 0\n/dev/sr0 /run/media/u/DVD iso9660 ro 0 0\n";
        let labels = |_: &str| None;
        let drives = reprisefs::places::drives_from(mounts, &|_| false, &labels, &|_| {
            reprisefs::places::Space {
                total: 1000,
                free: 500,
                used: 500,
            }
        });
        let listed = build_computer(
            drives,
            &Snapshot::default(),
            &[share()],
            &[],
            &[],
            Some((PathBuf::from("/home/u"), "u's Home".to_string())),
        );
        let kids = computer_tree_children(&listed);
        assert_eq!(
            kids,
            vec![
                ("u's Home".to_string(), Place::Home, None),
                (
                    "Local Disk (/)".to_string(),
                    Place::Folder(PathBuf::from("/")),
                    Some(DriveKind::Local)
                ),
                (
                    "CD Drive".to_string(),
                    Place::Folder(PathBuf::from("/run/media/u/DVD")),
                    Some(DriveKind::Optical)
                ),
                (
                    "public on nas".to_string(),
                    Place::Folder(share().path),
                    Some(DriveKind::Network)
                ),
            ],
            "Home, the drives, then the shares"
        );
    }

    /// The Folders tree's Computer holds the rows the view lists, in its order and with its names:
    /// Home, the disks, and an unmounted drive by its device.
    #[test]
    fn computers_tree_branch_lists_the_views_rows_with_the_views_names() {
        let mounts = "/dev/sda2 / ext4 rw 0 0\n/dev/sda1 /boot vfat rw 0 0\n";
        let drives = reprisefs::places::drives_from(mounts, &|_| false, &|_| None, &|_| {
            reprisefs::places::Space {
                total: 1,
                free: 1,
                used: 0,
            }
        });
        let home = Some((PathBuf::from("/home/u"), "u's Home".to_string()));
        let listed = build_computer(drives, &udisks_snapshot(), &[], &[], &[], home);
        let rows: Vec<&str> = listed.items.iter().map(|it| it.name.as_str()).collect();
        let kids = computer_tree_children(&listed);
        let names: Vec<&str> = kids.iter().map(|(n, ..)| n.as_str()).collect();
        assert_eq!(names, rows);
        assert_eq!(
            names,
            [
                "u's Home",
                "Local Disk (/)",
                "Local Disk (/boot)",
                "KINGSTON (/dev/sdb1)"
            ]
        );
        assert_eq!(kids[0].1, Place::Home);
        assert_eq!(kids[3].1, Place::Folder(PathBuf::from("/dev/sdb1")));
        assert_eq!(kids[3].2, Some(DriveKind::Removable));
    }

    /// A machine with `/home` on its own device: everything under it
    /// hangs off that drive, `/`'s tree listing does not repeat it, and
    /// its root's Up is Computer.
    #[test]
    fn a_second_mount_owns_its_subtree_and_shows_once() {
        let mounts = vec![PathBuf::from("/"), PathBuf::from("/home")];
        assert_eq!(
            Place::Folder(PathBuf::from("/home/u/x")).chain_in(&mounts),
            vec![
                Place::Desktop,
                Place::Computer,
                Place::Folder(PathBuf::from("/home")),
                Place::Folder(PathBuf::from("/home/u")),
                Place::Folder(PathBuf::from("/home/u/x")),
            ]
        );
        assert_eq!(
            Place::Folder(PathBuf::from("/home")).parent_in(&mounts),
            Some(Place::Computer)
        );
        // Without that mount the same path walks `/` instead.
        assert_eq!(
            Place::Folder(PathBuf::from("/home")).parent_in(&[PathBuf::from("/")]),
            Some(Place::Folder(PathBuf::from("/")))
        );

        // `/`'s own tree children: `home` is the other drive's root and
        // belongs under Computer, `usr` is a plain folder.
        let dir = |name: &str| Item {
            name: name.to_string(),
            path: PathBuf::from("/").join(name),
            is_dir: true,
            is_link: false,
            broken_link: false,
            exec: false,
            program: None,
            hidden: false,
            size: 0,
            modified: None,
            mime: None,
            kind: "File Folder".to_string(),
            describing: None,
            drive: None,
            mount_root: false,
            takes_writes: false,
            has_password: false,
            allow_launching: false,
            changed: None,
            folder_sized: false,
            trashed: None,
            shortcut: None,
        };
        // A symlink to a folder is a shortcut, which the tree leaves out.
        let link = Item {
            is_link: true,
            broken_link: false,
            kind: "Shortcut".to_string(),
            ..dir("usr link")
        };
        let zip = Item {
            is_dir: false,
            kind: "Compressed Folder".to_string(),
            ..dir("a.zip")
        };
        let listed = Listed {
            items: vec![dir("home"), dir("usr"), link, zip],
            groups: Vec::new(),
            drives: Vec::new(),
            error: None,
            zip_writes: false,
            extract_to: None,
            hidden: 0,
        };
        assert_eq!(
            tree_subfolders(&listed, &mounts, |_| false),
            vec![("usr".to_string(), Place::Folder(PathBuf::from("/usr")))]
        );
        // With no second mount both are plain folders.
        assert_eq!(
            tree_subfolders(&listed, &[PathBuf::from("/")], |_| false).len(),
            2
        );
        let zips = tree_subfolders(&listed, &mounts, |it| it.name.ends_with(".zip"));
        assert_eq!(
            zips.last(),
            Some(&(
                "a.zip".to_string(),
                Place::Archive("/a.zip".into(), PathBuf::new())
            )),
            "a compressed folder is a node"
        );
    }

    #[test]
    fn the_bin_watches_the_directorysizes_of_each_trash() {
        let t = tempfile::tempdir().unwrap();
        let (home, drive) = (t.path().join("Trash"), t.path().join("stick/.Trash-1000"));
        std::fs::create_dir_all(home.join("files")).unwrap();
        std::fs::create_dir_all(drive.join("files")).unwrap();
        let watches = bin_watches_of(&[home.clone(), drive.clone()]);
        let sizes = Some(OsString::from("directorysizes"));
        for root in [&home, &drive] {
            assert!(
                watches.contains(&(root.clone(), sizes.clone())),
                "{} for directorysizes: {watches:?}",
                root.display()
            );
        }
        assert!(watches.contains(&(drive.join("files"), None)));
    }

    #[test]
    fn size_sorts_folders_by_name_whatever_their_inode_size() {
        let item = |name: &str, is_dir: bool, size: u64| Item {
            name: name.to_string(),
            path: PathBuf::from("/d").join(name),
            is_dir,
            is_link: false,
            broken_link: false,
            exec: false,
            program: None,
            hidden: false,
            size,
            modified: None,
            mime: None,
            kind: String::new(),
            describing: None,
            drive: None,
            mount_root: false,
            takes_writes: false,
            has_password: false,
            allow_launching: false,
            changed: None,
            folder_sized: false,
            trashed: None,
            shortcut: None,
        };
        let items = [
            item("b", true, 44),
            item("small", false, 10),
            item("a", true, 396),
            item("big", false, 900),
        ];
        let names = |asc| -> Vec<&str> {
            (sort_order(
                &items,
                Field::Size,
                asc,
                &Spaces::default(),
                &MediaProbes::default(),
            )
            .into_iter())
            .map(|i| items[i].name.as_str())
            .collect()
        };
        assert_eq!(names(true), ["a", "b", "small", "big"]);
        assert_eq!(names(false), ["big", "small", "b", "a"]);
    }

    #[test]
    fn songs_not_read_yet_follow_the_read_files_whichever_way_a_song_column_sorts() {
        let item = |name: &str, is_dir: bool, mime: Option<&str>| Item {
            name: name.to_string(),
            path: PathBuf::from("/d").join(name),
            is_dir,
            is_link: false,
            broken_link: false,
            exec: false,
            program: None,
            hidden: false,
            size: 1,
            modified: None,
            mime: mime.map(Into::into),
            kind: String::new(),
            describing: None,
            drive: None,
            mount_root: false,
            takes_writes: false,
            has_password: false,
            allow_launching: false,
            changed: None,
            folder_sized: false,
            trashed: None,
            shortcut: None,
        };
        let song = |name: &str| item(name, false, Some("audio/mpeg"));
        let items = [
            song("a unread.mp3"),
            item("Folder", true, None),
            song("zappa.mp3"),
            item("notes.txt", false, Some("text/plain")),
            song("abba.mp3"),
            song("b unread.mp3"),
        ];
        let mut media = MediaProbes::default();
        for (i, artist) in [(2, "Zappa"), (4, "Abba")] {
            let tags = reprisefs::media::Media {
                artist: Some(artist.into()),
                ..Default::default()
            };
            media.put(&items[i], tags);
        }
        let names = |asc| -> Vec<&str> {
            (sort_order(&items, Field::Artist, asc, &Spaces::default(), &media).into_iter())
                .map(|i| items[i].name.as_str())
                .collect()
        };
        assert_eq!(
            names(true),
            [
                "Folder",
                "notes.txt",
                "abba.mp3",
                "zappa.mp3",
                "a unread.mp3",
                "b unread.mp3"
            ]
        );
        assert_eq!(
            names(false),
            [
                "zappa.mp3",
                "abba.mp3",
                "notes.txt",
                "b unread.mp3",
                "a unread.mp3",
                "Folder"
            ]
        );
    }

    #[test]
    fn numbered_names_sort_by_their_numbers_by_name_and_within_a_type() {
        let item = |name: &str| Item {
            name: name.to_string(),
            path: PathBuf::from("/d").join(name),
            is_dir: false,
            is_link: false,
            broken_link: false,
            exec: false,
            program: None,
            hidden: false,
            size: 1,
            modified: None,
            mime: None,
            kind: "File".into(),
            describing: None,
            drive: None,
            mount_root: false,
            takes_writes: false,
            has_password: false,
            allow_launching: false,
            changed: None,
            folder_sized: false,
            trashed: None,
            shortcut: None,
        };
        let items = ["item10", "item2", "Item1", "item100"].map(item);
        let names = |field, asc| -> Vec<&str> {
            (sort_order(
                &items,
                field,
                asc,
                &Spaces::default(),
                &MediaProbes::default(),
            )
            .into_iter())
            .map(|i| items[i].name.as_str())
            .collect()
        };
        let want = ["Item1", "item2", "item10", "item100"];
        assert_eq!(names(Field::Name, true), want);
        assert_eq!(names(Field::Kind, true), want);
        assert_eq!(
            names(Field::Name, false),
            ["item100", "item10", "item2", "Item1"]
        );
    }

    #[test]
    fn read_only_matches_the_places_that_take_no_writes() {
        assert!(Place::Computer.read_only());
        assert!(Place::RecycleBin.read_only());
        // Home and Documents are real folders that take writes.
        assert!(!Place::Home.read_only());
        assert!(!Place::Documents.read_only());
        assert!(!Place::Desktop.read_only());
        assert!(!Place::Folder(PathBuf::from("/tmp")).read_only());
    }

    #[test]
    fn an_nfs_root_sits_with_the_hard_disks_and_shows_once_in_the_tree() {
        let mounts = "srv:/root / nfs4 rw 0 0\n/dev/sdb1 /run/media/u/STICK vfat rw 0 0\n";
        let drives = reprisefs::places::drives_from(mounts, &|_| true, &|_| None, &|_| {
            reprisefs::places::Space::default()
        });
        let listed = build_computer(drives, &Snapshot::default(), &[share()], &[], &[], None);
        assert_eq!(
            listed.groups,
            vec![
                ("Hard Disk Drives".to_string(), 0),
                ("Devices with Removable Storage".to_string(), 1),
                ("Network Locations".to_string(), 2),
            ]
        );
        assert_eq!(listed.items[0].name, "Network Drive (/)");
        let kids: Vec<Place> = (computer_tree_children(&listed).into_iter())
            .map(|(_, p, _)| p)
            .collect();
        assert_eq!(
            kids,
            [
                Place::Folder(PathBuf::from("/")),
                Place::Folder(PathBuf::from("/run/media/u/STICK")),
                Place::Folder(share().path),
            ]
        );
    }

    #[test]
    fn build_computer_orders_documents_then_hard_disks_then_removable() {
        let mounts = "/dev/sda2 / ext4 rw 0 0\n\
             /dev/sr0 /run/media/u/DVD iso9660 ro 0 0\n\
             tmpfs /tmp tmpfs rw 0 0\n";
        let labels = |d: &str| (d == "/dev/sr0").then(|| "MYDVD".to_string());
        let drives = reprisefs::places::drives_from(mounts, &|_| false, &labels, &|_| {
            reprisefs::places::Space {
                total: 1000,
                free: 500,
                used: 500,
            }
        });
        let listed = build_computer(
            drives,
            &Snapshot::default(),
            &[share()],
            &[],
            &[],
            Some((PathBuf::from("/home/u"), "u's Home".to_string())),
        );

        assert_eq!(
            listed.groups,
            vec![
                ("Files Stored on This Computer".to_string(), 0),
                ("Hard Disk Drives".to_string(), 1),
                ("Devices with Removable Storage".to_string(), 2),
                ("Network Locations".to_string(), 3),
            ]
        );
        let share_row = &listed.items[3];
        assert_eq!(share_row.name, "public on nas");
        assert_eq!(share_row.kind, "Network Drive");
        assert!(
            share_row.mount_root,
            "a share is never read into: its server may not answer"
        );
        assert_eq!(row_share(&[share()], share_row), Some(&share()));
        assert_eq!(row_share(&[share()], &listed.items[1]), None);
        assert_eq!(listed.items[0].name, "u's Home");
        assert_eq!(listed.items[1].name, "Local Disk (/)");
        assert_eq!(listed.items[1].kind, "Local Disk");
        assert_eq!(listed.items[2].name, "MYDVD");
        assert_eq!(listed.items[2].kind, "CD Drive");
        assert_eq!(listed.items[0].drive, None);
        assert_eq!(listed.items[2].drive, Some(DriveKind::Optical));
        assert_eq!(listed.drives.len(), 2);
    }

    #[test]
    fn computer_groups_the_folders_other_people_opened() {
        let opened = [
            ("Sam's Home", "/home/sam"),
            ("Flat (Sam)", "/home/sam/Flat"),
        ]
        .map(|(name, path)| Opened {
            name: name.into(),
            path: path.into(),
        });
        let home = Some((PathBuf::from("/home/u"), "u's Home".to_string()));
        let shares = [share()];
        let listed = build_computer(
            Vec::new(),
            &Snapshot::default(),
            &shares,
            &[],
            &opened,
            home,
        );
        let groups = [
            ("Files Stored on This Computer", 0),
            ("Shared with Me", 1),
            ("Network Locations", 3),
        ]
        .map(|(name, first)| (name.to_string(), first));
        assert_eq!(listed.groups, groups);
        for (it, opened) in listed.items[1..3].iter().zip(&opened) {
            assert_eq!((&it.name, &it.path), (&opened.name, &opened.path));
            assert!(it.is_dir && it.drive.is_none(), "it opens as a folder");
        }
    }

    #[test]
    fn a_folder_another_person_opened_wears_no_icon_or_picture_of_theirs() {
        let t = tempfile::tempdir().expect("a temp dir");
        let theirs = t.path().join("Flat");
        std::fs::create_dir(&theirs).expect("a folder");
        std::fs::write(t.path().join("me.png"), "").expect("a picture");
        let picture = t.path().join("me.png");
        let look = reprisefs::meta::FolderLook {
            icon: Some(Some("folder-music")),
            picture: Some(Some(&picture)),
        };
        reprisefs::meta::set_folder_look(&theirs, look).expect("a .directory");
        let opened = [Opened {
            name: "Flat (Sam)".into(),
            path: theirs.clone(),
        }];
        let rows = [opened_row(&opened[0])];
        let read = read_icons(&rows, &opened, [16, 32, 48, 96], 1);
        assert_eq!(read.own, [Some("folder-publicshare".to_string())]);
        assert_eq!(read.pictures, [None]);
        // Its .directory is there to be read, as any other row's is.
        let plain = [folder_row("Flat".into(), theirs)];
        let read = read_icons(&plain, &[], [16, 32, 48, 96], 1);
        assert_eq!(read.own, [Some("folder-music".to_string())]);
        assert_eq!(read.pictures, [Some(picture)]);
    }

    fn share() -> Share {
        Share {
            name: "public on nas".into(),
            icon: "folder-remote".into(),
            path: PathBuf::from("/run/user/1000/gvfs/smb-share:server=nas,share=public"),
            backend: "smb-share".into(),
            host: "nas".into(),
        }
    }

    /// A stick with an unmounted KINGSTON partition, an unmounted
    /// partition on the fixed disk, and `/dev/sdc1` mounted at
    /// `/run/media/u/CARD` on a card reader.
    fn udisks_snapshot() -> Snapshot {
        let disk = |path: &str, removable: bool| Disk {
            path: path.into(),
            vendor: "Kingston".into(),
            model: "DataTraveler".into(),
            removable,
            ..Disk::default()
        };
        let volume = |dev: &str, disk: &str, label: Option<&str>, mounts: &[&str]| Volume {
            path: format!("/v{dev}"),
            device: dev.into(),
            disk: Some(disk.into()),
            label: label.map(Into::into),
            filesystem: true,
            size: 64 << 20,
            mounts: mounts.iter().map(PathBuf::from).collect(),
            ..Volume::default()
        };
        Snapshot {
            filesystems: Vec::new(),
            disks: vec![
                disk("/stick", true),
                disk("/ssd", false),
                disk("/card", true),
            ],
            volumes: vec![
                volume("/dev/sda3", "/ssd", None, &[]),
                volume("/dev/sdb1", "/stick", Some("KINGSTON"), &[]),
                volume("/dev/sdc1", "/card", None, &["/run/media/u/CARD"]),
            ],
        }
    }

    #[test]
    fn build_computer_lists_unmounted_removable_volumes_with_the_removable_drives() {
        let mounts = "/dev/sda2 / ext4 rw 0 0\n/dev/sdc1 /run/media/u/CARD vfat rw 0 0\n";
        let removable = |d: &str| d == "sdc1";
        let drives = reprisefs::places::drives_from(mounts, &removable, &|_| None, &|_| {
            reprisefs::places::Space {
                total: 1000,
                free: 500,
                used: 500,
            }
        });
        let listed = build_computer(drives, &udisks_snapshot(), &[], &[], &[], None);

        assert_eq!(
            listed.groups,
            vec![
                ("Hard Disk Drives".to_string(), 0),
                ("Devices with Removable Storage".to_string(), 1),
            ]
        );
        let names: Vec<&str> = listed.items.iter().map(|it| it.name.as_str()).collect();
        assert_eq!(
            names,
            ["Local Disk (/)", "Removable Disk", "KINGSTON (/dev/sdb1)"],
            "the unmounted KINGSTON follows the mounted card; the fixed disk's partition stays out"
        );
        let stick = &listed.items[2];
        assert_eq!(stick.path, PathBuf::from("/dev/sdb1"));
        assert_eq!(stick.drive, Some(DriveKind::Removable));
        assert_eq!(stick.kind, "Removable Disk");
    }

    #[test]
    fn only_rows_on_a_removable_drive_have_an_eject_target() {
        let snap = udisks_snapshot();
        let row = |path: &str, drive: Option<DriveKind>| Item {
            name: String::new(),
            path: PathBuf::from(path),
            is_dir: true,
            is_link: false,
            broken_link: false,
            exec: false,
            program: None,
            hidden: false,
            size: 0,
            modified: None,
            mime: None,
            kind: String::new(),
            describing: None,
            drive,
            mount_root: false,
            takes_writes: false,
            has_password: false,
            allow_launching: false,
            changed: None,
            folder_sized: false,
            trashed: None,
            shortcut: None,
        };
        let card = row("/run/media/u/CARD", Some(DriveKind::Removable));
        let stick = row("/dev/sdb1", Some(DriveKind::Removable));
        let fixed = row("/dev/sda3", Some(DriveKind::Removable));
        let folder = row("/run/media/u/CARD", None);

        assert_eq!(
            eject_target(&snap, &card).map(|(v, d)| (v.device.as_str(), d.unwrap().path.as_str())),
            Some(("/dev/sdc1", "/card"))
        );
        assert_eq!(
            eject_target(&snap, &stick).map(|(v, _)| v.device.as_str()),
            Some("/dev/sdb1")
        );
        let listed = volume_item(&snap, snap.unmounted()[0]);
        assert_eq!(
            eject_target(&snap, &listed)
                .map(|(v, d)| (v.device.as_str(), d.unwrap().path.as_str())),
            Some(("/dev/sdb1", "/stick")),
            "an unmounted drive can be ejected again from its row in Computer"
        );
        assert!(
            eject_target(&snap, &fixed).is_none(),
            "a fixed disk has no Eject"
        );
        assert!(
            eject_target(&snap, &folder).is_none(),
            "a plain folder has no Eject"
        );
        assert_eq!(
            eject_target_at(&snap, Path::new("/run/media/u/CARD")).map(|(v, _)| v.device.as_str()),
            Some("/dev/sdc1"),
            "a drive's sheet ejects by its mount"
        );
        assert!(eject_target_at(&snap, Path::new("/")).is_none());
        assert!(unmounted_volume(&snap, &stick).is_some());
        assert!(
            unmounted_volume(&snap, &card).is_none(),
            "the card is mounted"
        );
    }

    #[test]
    fn a_mounted_disk_image_is_listed_with_the_removable_drives_and_ejects_without_a_drive() {
        let mut snap = Snapshot::default();
        snap.volumes.push(Volume {
            path: "/loop0".into(),
            device: "/dev/loop0".into(),
            label: Some("DEBIAN_13".into()),
            fs_type: "iso9660".into(),
            filesystem: true,
            mounts: vec![PathBuf::from("/run/media/u/DEBIAN_13")],
            system: true,
            image: Some(reprisefs::udisks::Image {
                file: "/home/u/debian.iso".into(),
                loop_path: "/loop0".into(),
            }),
            ..Volume::default()
        });
        let listed = build_computer(snap.image_drives(), &snap, &[], &[], &[], None);
        assert_eq!(
            listed.groups,
            [("Devices with Removable Storage".to_string(), 0)]
        );
        let row = &listed.items[0];
        assert_eq!(row.drive, Some(DriveKind::Optical));
        let (v, disk) = eject_target(&snap, row).expect("Eject");
        assert_eq!((v.device.as_str(), disk), ("/dev/loop0", None));
    }

    fn phone() -> Device {
        Device {
            name: "Pixel 7".into(),
            kind: reprisefs::places::Gadget::Phone,
            uri: "mtp://Google_Pixel_7_2A0F/".into(),
            mount: None,
        }
    }

    fn phone_mount() -> Share {
        Share {
            name: "Pixel 7".into(),
            icon: "phone".into(),
            path: PathBuf::from("/run/user/1000/gvfs/mtp:host=Google_Pixel_7_2A0F"),
            backend: "mtp".into(),
            host: "Google_Pixel_7_2A0F".into(),
        }
    }

    #[test]
    fn a_plugged_phone_lists_under_portable_devices_by_its_uri_until_mounted() {
        let listed = build_computer(
            Vec::new(),
            &Snapshot::default(),
            &[share()],
            &[phone()],
            &[],
            None,
        );
        assert_eq!(
            listed.groups,
            vec![
                ("Portable Devices".to_string(), 0),
                ("Network Locations".to_string(), 1),
            ]
        );
        let row = &listed.items[0];
        assert_eq!(row.name, "Pixel 7");
        assert_eq!(row.kind, "Mobile Phone");
        assert_eq!(row.path, PathBuf::from("mtp://Google_Pixel_7_2A0F/"));
        assert!(row.mount_root, "a device is never read into while listing");
        assert_eq!(row_device(&[phone()], row), Some(&phone()));
        assert_eq!(row_share(&[share()], row), None, "a device is no share");
        assert!(
            computer_tree_children(&listed)
                .iter()
                .any(|(n, p, _)| n == "Pixel 7"
                    && *p
                        == Place::Device {
                            uri: "mtp://Google_Pixel_7_2A0F/".into(),
                            name: DeviceName("Pixel 7".into())
                        }),
            "the tree's node is the device at its address"
        );
    }

    #[test]
    fn a_mounted_phone_opens_as_its_fuse_folder_and_leaves_network_locations() {
        let shares = [share(), phone_mount()];
        let listed = build_computer(
            Vec::new(),
            &Snapshot::default(),
            &shares,
            &[phone()],
            &[],
            None,
        );
        let row = &listed.items[0];
        assert_eq!(row.path, phone_mount().path);
        assert_eq!(listed.items.len(), 2, "the phone's mount shows once");
        assert_eq!(listed.items[1].name, "public on nas");
        let joined = portable::with_mounts(&[phone()], &shares);
        assert_eq!(
            row_device(&joined, row).and_then(|d| d.mount.clone()),
            Some(phone_mount().path)
        );
        assert_eq!(
            computer_tree_children(&listed)[0],
            (
                "Pixel 7".to_string(),
                Place::Folder(phone_mount().path),
                Some(DriveKind::Portable(reprisefs::places::Gadget::Phone))
            )
        );
    }

    #[test]
    fn build_computer_omits_empty_groups() {
        let listed = build_computer(Vec::new(), &Snapshot::default(), &[], &[], &[], None);
        assert!(listed.groups.is_empty());
        assert!(listed.items.is_empty());
    }

    /// The Desktop folder holding the folder `Projects` and the file `notes.txt`.
    fn desktop_folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir(dir.path().join("Projects")).expect("mkdir");
        std::fs::write(dir.path().join("notes.txt"), "x").expect("write");
        dir
    }

    #[test]
    fn the_desktop_lists_a_row_per_shell_place_then_its_folder() {
        let dir = desktop_folder();
        let listed = desktop_listing(Some(dir.path()), &reprisefs::apps::MimeDb::empty(), true);
        let rows: Vec<Place> = (listed.items.iter())
            .map_while(|it| Place::of_row(&it.path))
            .collect();
        assert_eq!(rows, desktop_places(), "the rows lead, in the tree's order");
        let names: Vec<&str> = listed.items.iter().map(|it| it.label()).collect();
        let home = home_label();
        assert_eq!(
            names[..5],
            [
                "Documents",
                home.as_str(),
                "Computer",
                "Network",
                "Recycle Bin"
            ]
        );
        let mut files = names[5..].to_vec();
        files.sort();
        assert_eq!(files, ["Projects", "notes.txt"]);
        for it in &listed.items[..5] {
            assert!(
                it.is_folder() && !it.hidden,
                "{} lists as a folder",
                it.name
            );
            assert_eq!(it.kind, "System Folder");
            assert_eq!(Some(Place::from_path(&it.path)), Place::of_row(&it.path));
        }
        let places: Vec<Place> = (tree_subfolders(&listed, &[], |_| false).into_iter())
            .map(|(_, p)| p)
            .collect();
        let mut tree = desktop_places().to_vec();
        tree.push(Place::from_path(&dir.path().join("Projects")));
        assert_eq!(
            places, tree,
            "the tree's Desktop node holds the view's folders"
        );
    }

    #[test]
    fn a_desktop_rows_path_is_refused_by_the_file_system() {
        for place in desktop_places() {
            let path = place.row_path().expect("a row");
            let refused = |e: std::io::Error| e.kind() == std::io::ErrorKind::InvalidInput;
            assert!(
                std::fs::metadata(&path).is_err_and(refused),
                "{path:?} is stat'ed"
            );
            assert!(
                std::fs::create_dir_all(&path).is_err_and(refused),
                "{path:?} is made"
            );
            assert!(
                std::fs::remove_file(&path).is_err_and(refused),
                "{path:?} is removed"
            );
        }
        assert_eq!(Place::Desktop.row_path(), None);
        assert_eq!(Place::Folder(PathBuf::from("/tmp")).row_path(), None);
        assert_eq!(Place::of_row(Path::new("/tmp/computer")), None);
    }

    #[test]
    fn the_desktop_rows_lead_whichever_way_it_sorts() {
        let dir = desktop_folder();
        let listed = desktop_listing(Some(dir.path()), &reprisefs::apps::MimeDb::empty(), true);
        let mut items = listed.items;
        items.reverse();
        for (field, asc) in [
            (Field::Name, true),
            (Field::Name, false),
            (Field::Size, false),
        ] {
            let order = sort_order(
                &items,
                field,
                asc,
                &Spaces::default(),
                &MediaProbes::default(),
            );
            let rows: Vec<Option<Place>> = (order[..5].iter())
                .map(|&i| Place::of_row(&items[i].path))
                .collect();
            assert_eq!(
                rows,
                desktop_places().map(Some),
                "{field:?} {asc}: the rows first, in the tree's order"
            );
        }
        let by_name = |asc| {
            let order = sort_order(
                &items,
                Field::Name,
                asc,
                &Spaces::default(),
                &MediaProbes::default(),
            );
            order[5..]
                .iter()
                .map(|&i| items[i].name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(by_name(true), ["Projects", "notes.txt"]);
        assert_eq!(by_name(false), ["notes.txt", "Projects"]);
    }

    #[test]
    fn the_documents_folder_renamed_is_a_folder_by_its_new_name() {
        let docs = Place::Documents.path().expect("a Documents folder");
        let papers = docs.with_file_name("Papers");
        assert_eq!(
            Place::Documents.renamed(&docs, &papers),
            Some(Place::Folder(papers.clone()))
        );
        assert_eq!(Place::Documents.renamed(&papers, &docs), None);
    }
}
