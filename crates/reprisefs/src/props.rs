//! The data behind Properties' General tab, and the writes the sheet and Open With make.

use crate::apps::{self, AppEntry, MimeDb};
use crate::mimetree::MimeTree;
use crate::progress::{Meter, Phase, Totals};
use crate::rights::{Picked, Rights};
use crate::stillfile::StillKind;
use crate::undo::ItemId;
use reprisekit::controls::filesheet::Fixed;
pub use reprisekit::i18n::{short_size, short_size_floor};
use reprisekit::tr;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, OsStr};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileInfo {
    /// The name the icon shows: the file name less a hidden extension, or a launcher's `Name=`.
    pub name: String,
    /// `name` is the launcher's or web link's `Name=`, which a rename changes instead of the file's.
    pub labelled: bool,
    /// The extension the icon hides (".txt"), or ""; a rename puts it back.
    pub hidden_ext: String,
    pub path: PathBuf,
    pub is_dir: bool,
    /// A symlink to a folder, for which `is_dir` is false.
    pub links_folder: bool,
    pub type_name: String,
    pub opens_with: Option<String>,
    pub opens_with_icon: Option<String>,
    pub location: String,
    pub size: u64,
    pub on_disk: u64,
    /// A folder's "Contains" counts; `None` for a file and for a folder `glance` has not walked yet.
    pub contains: Option<(u64, u64)>,
    /// The folder walk stopped short ([`FolderTotals::partial`]): sizes and counts are floors.
    pub partial: bool,
    /// The folder cannot be opened ([`FolderTotals::denied`]): its sizes and counts are unknown.
    pub denied: bool,
    /// Seconds since the epoch; None for none or 0 (gvfs's camera and phone folders).
    pub created: Option<i64>,
    pub modified: Option<i64>,
    pub accessed: Option<i64>,
    pub read_only: bool,
    /// A file's owner execute bit; false for a folder.
    pub executable: bool,
    /// Whether the Executable box can change it ([`can_set_executable`]).
    pub can_set_executable: bool,
    /// Read-only and Hidden, where this user cannot change them ([`fixed`]).
    pub fixed: Fixed,
    pub hidden: bool,
    pub listed: bool,
    /// A symlink or a launcher: the second tab is Compatibility, not Summary.
    pub is_shortcut: bool,
    /// A symlink whose target is gone.
    pub broken_link: bool,
    /// Whether backups and indexers take it ([`crate::meta::BACKUP`], [`crate::meta::INDEX`]); None
    /// on a file system without user attributes.
    pub robots: Option<[bool; 2]>,
    pub summary: Option<[String; 6]>,
    pub own_icon: Option<String>,
    /// A folder's picture ([`crate::meta::folder_look`]).
    pub own_picture: Option<std::path::PathBuf>,
    /// A shortcut's keys, for its Shortcut tab (launcher, symlink) or Web Document tab (web link).
    pub launcher: Option<crate::launcher::Launcher>,
    /// A shortcut's name, or what a symlink points at: for a file, the program that opens it.
    pub description: Option<String>,
    /// Its owner and permissions, None where they cannot be told.
    pub rights: Option<Rights>,
    /// When a photo was taken and its camera, for a host that asks [`crate::media::picture`].
    pub taken: Option<i64>,
    pub camera: Option<String>,
}

/// Entries a folder walk visits before giving up on an exact count.
const WALK_LIMIT: u64 = 50_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FolderTotals {
    pub files: u64,
    pub folders: u64,
    pub size: u64,
    pub on_disk: u64,
    /// The walk stopped at `WALK_LIMIT`, or a folder below may not be opened: every count is a floor.
    pub partial: bool,
    /// The folder itself may not be opened, so nothing was counted.
    pub denied: bool,
}

impl FileInfo {
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.name.clone())
    }

    pub fn add_totals(&mut self, t: FolderTotals) {
        self.size = t.size;
        self.on_disk = t.on_disk;
        self.contains = Some((t.files, t.folders));
        self.partial = t.partial;
        self.denied = t.denied;
    }
}

/// Facts about several files and folders at once, for the combined Properties sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetInfo {
    pub paths: Vec<PathBuf>,
    pub has_dir: bool,
    pub files: u64,
    pub folders: u64,
    pub size: u64,
    pub on_disk: u64,
    pub type_name: Option<String>,
    pub location: Option<String>,
    pub read_only: Option<bool>,
    pub hidden: Option<bool>,
    /// What this user can change on none of the items.
    pub fixed: Fixed,
    /// What every item agrees on, None inside where they differ; None where one has no user
    /// attributes.
    pub robots: Option<[Option<bool>; 2]>,
    pub has_shortcut: bool,
    /// A launcher or a link to a program is among them.
    pub has_program: bool,
    pub has_document: bool,
    /// A folder has not been walked yet: the totals lack it until [`SetInfo::add_totals`].
    pub walking: bool,
    /// A folder walk stopped short: the totals are floors.
    pub partial: bool,
    /// The owner and permissions the items share, None when one has none to show.
    pub rights: Option<Rights>,
}

pub fn glance_set(items: &[FileInfo]) -> SetInfo {
    fn shared<T: PartialEq>(mut it: impl Iterator<Item = T>) -> Option<T> {
        let first = it.next()?;
        it.all(|v| v == first).then_some(first)
    }
    let mut set = SetInfo {
        paths: items.iter().map(|i| i.path.clone()).collect(),
        has_dir: items.iter().any(|i| i.is_dir),
        files: 0,
        folders: 0,
        size: 0,
        on_disk: 0,
        type_name: shared(items.iter().map(|i| &i.type_name)).cloned(),
        location: shared(items.iter().map(|i| &i.location)).cloned(),
        read_only: shared(items.iter().map(|i| i.read_only)),
        hidden: shared(items.iter().map(|i| i.hidden)),
        fixed: Fixed {
            read_only: items.iter().all(|i| i.fixed.read_only),
            hidden: items.iter().all(|i| i.fixed.hidden),
        },
        robots: items
            .iter()
            .map(|i| i.robots)
            .collect::<Option<Vec<_>>>()
            .map(|all| [0, 1].map(|k| shared(all.iter().map(|r| r[k])))),
        has_shortcut: items.iter().any(|i| i.is_shortcut),
        has_program: (items.iter().filter(|i| !i.is_dir))
            .filter_map(|i| i.launcher.as_ref())
            .any(|l| l.runs || l.kind == crate::launcher::Kind::Program),
        has_document: items.iter().any(|i| !i.is_shortcut && !i.is_dir),
        walking: false,
        partial: items.iter().any(|i| i.partial || i.denied),
        rights: Rights::shared(items.iter().map(|i| i.rights.as_ref())),
    };
    for i in items {
        if i.is_dir {
            set.folders += 1;
            match i.contains {
                Some((files, folders)) => {
                    set.files += files;
                    set.folders += folders;
                }
                None => set.walking = true,
            }
        } else {
            set.files += 1;
        }
        set.size += i.size;
        set.on_disk += i.on_disk;
    }
    set
}

impl SetInfo {
    pub fn add_totals(&mut self, t: FolderTotals) {
        self.files += t.files;
        self.folders += t.folders;
        self.size += t.size;
        self.on_disk += t.on_disk;
        self.walking = false;
        self.partial |= t.partial || t.denied;
    }

    pub fn count_text(&self) -> String {
        format_contains(self.files, self.folders, self.partial)
    }

    pub fn type_text(&self) -> String {
        match &self.type_name {
            Some(t) => tr!("props-all-of-type", type = t.as_str()),
            None => tr!("props-multiple-types"),
        }
    }

    /// Where the items are, the folder they share as `shown` writes it.
    pub fn location_text(&self, shown: impl Fn(&Path) -> String) -> String {
        match &self.location {
            Some(dir) => tr!("props-all-in", dir = shown(Path::new(dir))),
            None => tr!("props-various-folders"),
        }
    }
}

pub fn inspect(path: &Path, name: &str, apps: &[AppEntry]) -> std::io::Result<FileInfo> {
    let mut info = glance(path, name, apps)?;
    if info.is_dir {
        info.add_totals(folder_totals(path));
    }
    Ok(info)
}

/// `inspect` without the folder walk: a folder's sizes are 0 and `contains` None until
/// [`FileInfo::add_totals`].
pub fn glance(path: &Path, name: &str, apps: &[AppEntry]) -> std::io::Result<FileInfo> {
    let db = apps::mime_globs();
    glance_in(path, name, apps, &db, Some(&Defaults::read()))
}

/// [`glance`] with the types in `db` and the default programs in `defaults`, which when None (not
/// read yet) leave a typed file's Opens with blank.
pub fn glance_in(
    path: &Path,
    name: &str,
    apps: &[AppEntry],
    db: &MimeDb,
    defaults: Option<&Defaults>,
) -> std::io::Result<FileInfo> {
    use crate::launcher::Kind;
    let (mut info, meta, mime) = read_item(path, name, db, &mut Folders::default())?;
    if info.can_set_executable && Mount::of(path).fixed_modes {
        info.can_set_executable = false;
    }
    if info.is_dir {
        (info.own_icon, info.own_picture) = crate::meta::folder_look(path);
        return Ok(info);
    }
    if !info.is_shortcut {
        info.summary = crate::meta::summary(path);
    }
    // A program runs when opened, so it opens with nothing; its sheet names it instead.
    let program = crate::program::is_program(path, &meta);
    if !program {
        let target_mime = match &info.launcher {
            Some(l) if l.kind == Kind::Symlink && meta.is_file() => {
                std::fs::canonicalize(path).ok().and_then(|to| apps::mime_of_in(db, &to))
            }
            _ => None,
        };
        // A type no program opens still gets its row, so Change... can pick one.
        let typed = mime.is_some() || !info.is_shortcut && apps::ending_type(path).is_some();
        let mime = mime.or(target_mime);
        let entry = (defaults.filter(|_| mime.is_some() || typed))
            .and_then(|d| d.opener(path, mime.as_deref(), apps));
        info.opens_with = match (entry, defaults) {
            (Some(a), _) => Some(a.name.clone()),
            (None, Some(_)) => typed.then(|| tr!("props-no-program")),
            (None, None) => typed.then(String::new),
        };
        info.opens_with_icon = entry.and_then(|a| a.icon.clone());
    }
    info.description = match &info.launcher {
        Some(l) if info.opens_with.is_none() => Some(match l.kind {
            Kind::Symlink => {
                let to = std::fs::read_link(path).unwrap_or_default();
                to.file_name().unwrap_or(to.as_os_str()).to_string_lossy().into_owned()
            }
            _ => name.to_string(),
        }),
        _ if program => Some(name.to_string()),
        _ => None,
    };
    Ok(info)
}

/// What the items of a sheet have in common by their folder, each asked once: a server answers no
/// `statfs` from memory.
#[derive(Default)]
pub struct Folders(HashMap<PathBuf, Folder>);

struct Folder {
    hidden: crate::hidden::Listed,
    /// This user may add and rename in it, and rename what is another's.
    writable: bool,
    any_owner: bool,
    /// The mount of each device its items are on.
    mounts: HashMap<u64, Mount>,
}

impl Folders {
    fn of(&mut self, item: &Path) -> &mut Folder {
        let dir = item.parent().unwrap_or(item);
        self.0.entry(dir.to_path_buf()).or_insert_with(|| Folder::read(dir))
    }
}

impl Folder {
    fn read(dir: &Path) -> Folder {
        use std::os::unix::fs::MetadataExt;
        // A sticky one that is not [`Mount::remote`] lets only the owner of either rename.
        let any_owner = |d: std::fs::Metadata| {
            d.mode() & libc::S_ISVTX == 0 || owns(d.uid()) || Mount::by_statfs(dir).remote
        };
        Folder {
            hidden: crate::hidden::Listed::read(dir),
            writable: crate::ops::can_write(dir),
            any_owner: std::fs::metadata(dir).is_ok_and(any_owner),
            mounts: HashMap::new(),
        }
    }

    /// Hiding renames the item of `owner` (a uid), or on a `listed` one edits the folder's
    /// `.hidden`.
    fn lets_hide(&self, owner: u32, listed: bool) -> bool {
        self.writable && (listed || self.any_owner || owns(owner))
    }

    /// [`Mount::by_statfs`] of `path`, which `meta` follows to its target.
    fn mount(&mut self, path: &Path, meta: &std::fs::Metadata) -> Mount {
        use std::os::unix::fs::MetadataExt;
        *self.mounts.entry(meta.dev()).or_insert_with(|| Mount::by_statfs(path))
    }
}

/// [`glance_in`] for the sheet of several items, without what only the sheet of one shows. It does
/// not look for ntfs-3g's driver, so `can_set_executable` may be wrong on such a drive.
pub fn glance_among(
    path: &Path,
    name: &str,
    db: &MimeDb,
    folders: &mut Folders,
) -> std::io::Result<FileInfo> {
    read_item(path, name, db, folders).map(|(info, ..)| info)
}

/// [`glance_among`], and what `path` leads to with the type of a file that is no shortcut.
fn read_item(
    path: &Path,
    name: &str,
    db: &MimeDb,
    folders: &mut Folders,
) -> std::io::Result<(FileInfo, std::fs::Metadata, Option<String>)> {
    use crate::launcher::{Kind, Launcher};
    use std::os::unix::fs::MetadataExt;
    let link = std::fs::symlink_metadata(path)?;
    let symlink = link.file_type().is_symlink();
    let followed = std::fs::metadata(path);
    let folder = folders.of(path);
    let mount = followed.as_ref().map(|to| folder.mount(path, to)).unwrap_or_default();
    let broken = symlink && matches!(&followed, Err(e) if crate::listing::is_gone(e));
    let meta = followed.unwrap_or_else(|_| link.clone());
    let is_dir = meta.is_dir() && !symlink;
    // An untrusted `.desktop` file is a plain file here as in a listing and on the desktop, but for
    // the user's own Start menu entries ([`apps::own_entry_text`]).
    let kind_of = |to: &Path, is_dir: bool, mime: Option<&str>| {
        let program = || (!is_dir).then(|| crate::program::program_at(to)).flatten();
        let mime = mime.or_else(|| program().map(|_| crate::program::EXECUTABLE));
        crate::listing::kind_text_in(db, to, is_dir, mime)
    };
    let launcher = Launcher::at_typed(path, db, kind_of);
    let is_shortcut = symlink || launcher.is_some();
    let mime = if is_shortcut { None } else { apps::mime_of_in(db, path) };
    let type_name = match &launcher {
        Some(l) if l.kind == Kind::Web => crate::listing::web_shortcut_text(),
        _ if broken => crate::listing::broken_shortcut_text(),
        _ if is_shortcut => crate::listing::shortcut_text(),
        _ => kind_of(path, is_dir, mime.as_deref()),
    };
    let own = if symlink { &link } else { &meta };
    let listed = path.file_name().is_some_and(|name| folder.hidden.contains(name));
    let modeless = mount.fuse && crate::ops::on_a_gadget(path);
    let (size, on_disk) = if is_dir { (0, 0) } else { (own.len(), own.blocks() * 512) };
    let secs = |t: std::io::Result<std::time::SystemTime>| {
        (t.ok().map(crate::listing::unix_secs)).filter(|&s| s != 0)
    };
    let file_name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    let hidden_ext =
        file_name.strip_prefix(name).filter(|ext| ext.starts_with('.')).unwrap_or("").to_string();
    let info = FileInfo {
        name: name.to_string(),
        labelled: crate::apps::shortcut_at(path, &meta).is_some(),
        hidden_ext,
        path: path.to_path_buf(),
        is_dir,
        links_folder: symlink && meta.is_dir(),
        type_name,
        opens_with: None,
        opens_with_icon: None,
        location: crate::netshare::shown_location(path),
        size,
        on_disk,
        contains: None,
        partial: false,
        denied: false,
        created: secs(own.created()),
        modified: secs(own.modified()),
        accessed: secs(own.accessed()),
        read_only: meta.mode() & 0o200 == 0,
        executable: !is_dir && meta.mode() & 0o100 != 0,
        can_set_executable: !is_dir
            && !is_shortcut
            && !modeless
            && can_set_executable(meta.uid(), mount),
        fixed: Fixed {
            read_only: modeless || !can_set_mode(meta.uid(), mount),
            hidden: !folder.lets_hide(own.uid(), listed),
        },
        hidden: listed || file_name.starts_with('.'),
        listed,
        is_shortcut,
        broken_link: broken,
        robots: crate::meta::robots(path, crate::meta::BACKUP)
            .zip(crate::meta::robots(path, crate::meta::INDEX))
            .map(|(b, i)| [b, i]),
        summary: None,
        own_icon: None,
        own_picture: None,
        taken: None,
        camera: None,
        launcher,
        description: None,
        rights: match mount.remote && !symlink {
            true => Some(Rights::unkept()),
            false => Rights::read(path),
        },
    };
    Ok((info, meta, mime))
}

/// Writes the Read-only attribute of what `path` leads to ([`crate::readonly::set`]).
pub fn set_read_only(path: &Path, on: bool) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let held = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH).open(path)?;
    crate::readonly::set(&held, on)
}

/// Setting gives the owner execute, and group and other where they can read; clearing takes every
/// execute bit. Some file systems report success and change nothing, so the mode is read back.
pub fn set_executable(path: &Path, on: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)?.permissions().mode();
    let new = executable_mode(mode, on);
    if new == mode {
        return Ok(());
    }
    std::fs::set_permissions(path, PermissionsExt::from_mode(new))?;
    let now = std::fs::metadata(path)?.permissions().mode();
    if now & 0o111 != new & 0o111 {
        return Err(std::io::Error::other(tr!("no-executable-bit")));
    }
    Ok(())
}

fn executable_mode(mode: u32, on: bool) -> u32 {
    if on { mode | 0o100 | ((mode & 0o044) >> 2) } else { mode & !0o111 }
}

/// `statfs` types whose modes are fixed by the mount options.
pub(crate) const FIXED_MODES: [libc::__fsword_t; 4] = [
    0x4d44,      // FAT
    0x2011_bab0, // exFAT
    0x7366_746e, // NTFS (ntfs3)
    0x5346_544e, // NTFS (ntfs)
];

/// The `statfs` type of every FUSE mount.
pub(crate) const FUSE: libc::__fsword_t = 0x6573_5546;

/// What a file's mount allows of its mode, from `statfs` (and mountinfo for fuse).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mount {
    pub read_only: bool,
    pub noexec: bool,
    /// FAT, exFAT or NTFS, or a `fuseblk` mount whose driver was not asked to keep modes.
    pub fixed_modes: bool,
    pub fuse: bool,
    /// A server's files or a FUSE program's ([`crate::rights::REMOTE`]), whose owner numbers do not
    /// tell whether this user may change them.
    pub remote: bool,
}

impl Mount {
    pub fn of(path: &Path) -> Mount {
        let mount = Mount::by_statfs(path);
        Mount { fixed_modes: mount.fixed_modes || mount.fuse && fuseblk_fixed_modes(path), ..mount }
    }

    /// Everything allowed where it cannot be read; a write then reports what went wrong.
    /// `fixed_modes` is false for every FUSE mount.
    pub(crate) fn by_statfs(path: &Path) -> Mount {
        use std::os::unix::ffi::OsStrExt;
        let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return Mount::default();
        };
        let mut vfs = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: `c` is NUL-terminated and each out-param points at room for its struct.
        let read = unsafe {
            libc::statvfs(c.as_ptr(), vfs.as_mut_ptr()) == 0
                && libc::statfs(c.as_ptr(), fs.as_mut_ptr()) == 0
        };
        if !read {
            return Mount::default();
        }
        // SAFETY: both calls returned 0, so they filled their structs.
        let (vfs, fs) = unsafe { (vfs.assume_init(), fs.assume_init()) };
        let kind = fs.f_type;
        #[cfg(test)]
        let kind = DRIVER_ASKED.get().map_or(kind, |_| FUSE);
        Mount {
            read_only: vfs.f_flag & libc::ST_RDONLY != 0,
            noexec: vfs.f_flag & libc::ST_NOEXEC != 0,
            fixed_modes: FIXED_MODES.contains(&kind),
            fuse: kind == FUSE,
            remote: crate::rights::REMOTE.contains(&(kind as u32)),
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: with Some every drive is one mounted by ntfs-3g, whose command line was looked for
    /// this often.
    static DRIVER_ASKED: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// Only ntfs-3g's `permissions` or `acl` keeps modes on a `fuseblk` mount; mountinfo does not show
/// either, so the driver's command line is read from /proc.
fn fuseblk_fixed_modes(path: &Path) -> bool {
    #[cfg(test)]
    if let Some(n) = DRIVER_ASKED.get() {
        DRIVER_ASKED.set(Some(n + 1));
        return true;
    }
    let Some((source, target)) = fuseblk(path) else {
        return false;
    };
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return true;
    };
    !procs.flatten().any(|e| {
        std::fs::read(e.path().join("cmdline")).is_ok_and(|cmd| {
            let args: Vec<&str> =
                cmd.split(|&b| b == 0).filter_map(|a| std::str::from_utf8(a).ok()).collect();
            keeps_modes(&args, &source, &target)
        })
    })
}

/// The source and mount point of the `fuseblk` mount `path` is on; None on any other.
pub(crate) fn fuseblk(path: &Path) -> Option<(String, String)> {
    use std::os::unix::fs::MetadataExt;
    let dev = std::fs::metadata(path).ok()?.dev();
    fuseblk_mount(&std::fs::read("/proc/self/mountinfo").ok()?, dev)
}

/// The source and mount point of the `fuseblk` mount of device `dev` in `info`; None for a name
/// that is not UTF-8.
fn fuseblk_mount(info: &[u8], dev: u64) -> Option<(String, String)> {
    let mount = crate::places::mountinfo(info).find(|m| m.dev == dev && m.fs == b"fuseblk")?;
    Some((mount.source().into_string().ok()?, mount.point().into_os_string().into_string().ok()?))
}

/// Whether `args` is an ntfs-3g mounting `source` on `target` with `permissions` or `acl`.
fn keeps_modes(args: &[&str], source: &str, target: &str) -> bool {
    if !(args.contains(&source) && args.contains(&target)) {
        return false;
    }
    let mut opts = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if *a == "-o" {
            opts.extend(it.next());
        } else if let Some(o) = a.strip_prefix("-o") {
            opts.push(o);
        }
    }
    opts.iter().flat_map(|o| o.split(',')).any(|o| o == "permissions" || o == "acl")
}

/// The user may change the file's mode, and the mount runs programs and keeps modes.
pub fn can_set_executable(owner: u32, mount: Mount) -> bool {
    can_set_mode(owner, mount) && !mount.noexec && !mount.fixed_modes
}

/// Its owner or root may, or anyone on a [`Mount::remote`] one, where a write tells.
fn can_set_mode(owner: u32, mount: Mount) -> bool {
    !mount.read_only && (mount.remote || owns(owner))
}

/// Whether `owner` (a uid) is this user, or this user is root.
fn owns(owner: u32) -> bool {
    let me = rustix::process::geteuid().as_raw();
    owner == me || me == 0
}

/// What a write to an item and to everything in it could not change.
#[derive(Default)]
struct Unchanged {
    first: Option<(PathBuf, std::io::Error)>,
    /// Every one of them, by its path under the item: one that keeps two attributes counts once.
    items: HashSet<PathBuf>,
}

impl Unchanged {
    /// `rel` is empty for the item itself. What went since its folder was listed is left out.
    fn note(&mut self, rel: &Path, done: std::io::Result<()>) {
        let Err(e) = done else { return };
        if !rel.as_os_str().is_empty() && e.kind() == std::io::ErrorKind::NotFound {
            return;
        }
        log::warn!("properties: could not change an item: {e}");
        self.items.insert(rel.to_path_buf());
        self.first.get_or_insert_with(|| (rel.to_path_buf(), e));
    }

    /// The first failure, naming its item by its path; with more than one, how many there are too.
    fn told(self) -> std::io::Result<()> {
        let Some((rel, e)) = self.first else {
            return Ok(());
        };
        if self.items.len() < 2 {
            return Err(crate::ops::in_tree(&rel, e));
        }
        let own = self.items.contains(Path::new(""));
        let text = tr!(
            "attr-items-unchanged",
            own = if rel.as_os_str().is_empty() { "yes" } else { "no" },
            count = self.items.len() - usize::from(own),
            path = crate::ops::on_a_line(&rel.to_string_lossy()),
            why = reprisekit::ioerr::why(&e)
        );
        Err(crate::ops::of_entry(e.kind(), text))
    }
}

/// `O_DIRECTORY | O_NOFOLLOW` answers a symlink with `ENOTDIR` or `ELOOP`.
fn not_a_dir(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP))
}

/// A folder and not a symlink to one: what a tree write and a folder walk may enter.
pub fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// An open folder of a tree walk.
struct TreeDir {
    fd: std::fs::File,
    /// Its path under the top, empty for the top itself.
    rel: PathBuf,
    /// The top's.
    mount: crate::ops::Mount,
}

impl TreeDir {
    /// The path of `name` in it, under the top.
    fn below(&self, name: &CStr) -> PathBuf {
        self.rel.join(OsStr::from_bytes(name.to_bytes()))
    }

    /// `name` in it, held open; None for a link and what is mounted there. A `folder` is open for
    /// listing.
    fn entry(&self, name: &CStr, folder: bool) -> std::io::Result<Option<std::fs::File>> {
        use crate::ops::at::{open_at, open_dir, stat_fd};
        #[cfg(test)]
        if let Some(mut hook) = BEFORE_ENTRY.take() {
            hook(name);
            BEFORE_ENTRY.set(Some(hook));
        }
        let held = match folder {
            true => open_dir(self.fd.as_fd(), name, false),
            false => open_at(self.fd.as_fd(), name, libc::O_PATH | libc::O_NOFOLLOW),
        };
        let held = match held {
            Err(e) if not_a_dir(&e) => return Ok(None),
            held => held?,
        };
        let st = stat_fd(held.as_fd())?;
        let link = st.st_mode & libc::S_IFMT == libc::S_IFLNK;
        let here = crate::ops::Mount::with(held.as_fd(), &st) == self.mount;
        Ok((!link && here).then(|| held.into()))
    }
}

#[cfg(test)]
type EntryHook = Box<dyn FnMut(&CStr)>;

#[cfg(test)]
thread_local! {
    /// Tests: runs with each name of a listed folder a tree walk is about to open.
    static BEFORE_ENTRY: std::cell::Cell<Option<EntryHook>> = const { std::cell::Cell::new(None) };
}

/// The boxes on the file or folder `held`. Every write is tried, Read-only on last.
fn write_boxes(held: &std::fs::File, moves: &AttrMoves) -> std::io::Result<()> {
    let mut done = match moves.read_only {
        Some(false) => crate::readonly::set(held, false),
        _ => Ok(()),
    };
    let kind = held.metadata()?.file_type();
    // A pipe, a socket or a device takes no `user.` attribute.
    if kind.is_file() || kind.is_dir() {
        let at = crate::ops::at::proc_path(held.as_fd());
        for (name, on) in moves.robots() {
            done = done.and(crate::meta::set_robots(&at, name, on));
        }
    }
    match moves.read_only {
        Some(true) => done.and(crate::readonly::set(held, true)),
        _ => done,
    }
}

/// A folder whose changes go to everything in it too, on a job
/// ([`crate::removal::Removal::Attrs`]).
#[derive(Clone, Debug)]
pub struct Inside {
    pub path: PathBuf,
    /// The folder they were asked for: another one that has its name by then gets none.
    id: ItemId,
    moves: AttrMoves,
    hidden: Option<bool>,
}

#[derive(Debug)]
pub struct InsideWrite {
    /// The Undo of the rights that the folder itself got.
    pub undo: Option<crate::undo::Undoable>,
    pub failed: Option<std::io::Error>,
    /// How many items the walk was done with, a folder once all in it was.
    pub reached: u64,
    /// A cancel came before the rest.
    pub cut: bool,
}

impl Inside {
    /// None for what is no folder and for a link to one: their changes go to them alone.
    pub fn of(path: &Path, moves: &AttrMoves, hidden: Option<bool>) -> Option<Inside> {
        let meta = std::fs::symlink_metadata(path).ok().filter(|m| m.is_dir())?;
        let (path, moves) = (path.to_path_buf(), moves.clone());
        Some(Inside { path, id: ItemId::of(&meta), moves, hidden })
    }

    fn open(&self) -> std::io::Result<TreeDir> {
        use crate::ops::at::{c_path, cwd, open_dir};
        let another = || std::io::Error::other(tr!("rights-another"));
        let fd = match open_dir(cwd(), &c_path(&self.path)?, false) {
            Err(e) if not_a_dir(&e) => return Err(another()),
            fd => std::fs::File::from(fd?),
        };
        let mount = crate::ops::Mount::of(fd.as_fd())?;
        match self.id.still(&ItemId::of(&fd.metadata()?), &self.path) {
            true => Ok(TreeDir { fd, rel: PathBuf::new(), mount }),
            false => Err(another()),
        }
    }

    /// Every write is tried until a cancel of `m`, which comes between two items.
    pub(crate) fn write(&self, m: &Meter) -> InsideWrite {
        let own = Path::new("");
        let before = self.moves.before(&self.path);
        let mut down = Down { of: self, m, left: Unchanged::default(), reached: 0 };
        let went = self.open().and_then(|top| {
            let mut item = self.moves.check(&self.path)?;
            if let Some(item) = item.as_mut().filter(|_| self.moves.alone(&self.path).is_some()) {
                if self.moves.read_only == Some(false) {
                    down.left.note(own, crate::readonly::set(&top.fd, false));
                }
                down.left.note(own, item.allow());
            }
            if self.hidden == Some(false) {
                down.left.note(own, crate::hidden::unlist(&self.path));
            }
            down.walk(top)
        });
        let cut = went.as_ref().is_ok_and(|whole| !whole);
        down.left.note(own, went.map(drop));
        let undo = before.and_then(|b| b.undo(&self.path));
        InsideWrite { undo, failed: down.left.told().err(), reached: down.reached, cut }
    }
}

/// The walk of [`Inside::write`].
struct Down<'a> {
    of: &'a Inside,
    m: &'a Meter,
    left: Unchanged,
    reached: u64,
}

/// A folder that the walk is in. Its own boxes come once all in it is done.
struct Level {
    dir: TreeDir,
    /// What in it is still to be done, the next one last. A folder stays until all in it is done.
    left: Vec<(CString, bool)>,
    failed: Vec<(CString, bool)>,
    /// What its `.hidden` named before; None where the walk leaves that alone.
    listed: Option<crate::hidden::Listed>,
}

fn dotted(name: &[u8]) -> bool {
    name.starts_with(b".")
}

impl Down<'_> {
    /// Goes through `top` and the folders in it, never through a link or into a mount. False at a
    /// cancel. Each item gets all of its changes or none.
    fn walk(&mut self, top: TreeDir) -> std::io::Result<bool> {
        let mount = top.mount;
        let mut levels = vec![self.begin(top)?];
        while let Some(level) = levels.last_mut() {
            let Some((name, is_dir)) = level.left.last() else {
                let done = self.end(level);
                levels.pop();
                self.settle(levels.last_mut(), done);
                continue;
            };
            if self.m.hold().is_err() {
                levels.iter().rev().for_each(|level| self.keep(level));
                return Ok(false);
            }
            let done = if *is_dir {
                match self.enter(&level.dir, name, mount) {
                    Ok(Some(below)) => {
                        levels.push(below);
                        continue;
                    }
                    entered => entered.map(drop),
                }
            } else {
                self.m.removed();
                self.reached += 1;
                self.file(&level.dir, name)
            };
            self.settle(Some(level), done);
        }
        Ok(true)
    }

    /// The next item of `level` is `done`; None for the top.
    fn settle(&mut self, level: Option<&mut Level>, done: std::io::Result<()>) {
        let Some(level) = level else {
            return self.left.note(Path::new(""), done);
        };
        let item = level.left.pop();
        if let (Err(e), Some(item)) = (done, item) {
            self.left.note(&level.dir.below(&item.0), Err(e));
            level.failed.push(item);
        }
    }

    fn enter(
        &self,
        dir: &TreeDir,
        name: &CStr,
        mount: crate::ops::Mount,
    ) -> std::io::Result<Option<Level>> {
        let below = |fd| self.begin(TreeDir { fd, rel: dir.below(name), mount });
        dir.entry(name, true)?.map(below).transpose()
    }

    /// Lists `dir` and writes its `.hidden`, never a rename. Where one of them fails, it and all in
    /// it keep what they had.
    fn begin(&self, dir: TreeDir) -> std::io::Result<Level> {
        let Inside { moves, hidden, .. } = self.of;
        let mut left = crate::ops::entries_at(dir.fd.as_fd())?;
        // Dotfiles are left alone, and so is all in a dotted folder: `.git` keeps what it had.
        let listed = match hidden.filter(|_| !dir.rel.iter().any(|n| dotted(n.as_bytes()))) {
            Some(hide) => {
                let listed = crate::hidden::Listed::of(&dir.fd)?;
                self.list(&dir, hide, left.iter().map(|(name, _)| name))?;
                Some(listed)
            }
            None => None,
        };
        left.retain(|(name, is_dir)| !is_dir || moves.boxes() || !dotted(name.to_bytes()));
        left.sort_by_key(|(_, is_dir)| !is_dir);
        Ok(Level { dir, left, failed: Vec::new(), listed })
    }

    /// Puts `names` on the `.hidden` of `dir`, or takes them off.
    fn list<'a>(
        &self,
        dir: &TreeDir,
        hide: bool,
        names: impl Iterator<Item = &'a CString>,
    ) -> std::io::Result<()> {
        let mut names: Vec<&[u8]> = names.map(|n| n.to_bytes()).filter(|n| !dotted(n)).collect();
        names.sort();
        let (add, remove) = match hide {
            true => (&names[..], &[][..]),
            false => (&[][..], &names[..]),
        };
        let edit = || crate::hidden::edit_at(&dir.fd, add, remove);
        match self.of.moves.read_only {
            Some(_) => {
                crate::meta::past_read_only(&crate::ops::at::proc_path(dir.fd.as_fd()), edit)
            }
            None => edit(),
        }
    }

    /// What is left in `level` or failed is hidden or not as it was before.
    fn keep(&mut self, level: &Level) {
        let Some((listed, hide)) = level.listed.as_ref().zip(self.of.hidden) else {
            return;
        };
        let was = |name: &CString| listed.contains(OsStr::from_bytes(name.to_bytes()));
        let names = level.left.iter().chain(&level.failed).map(|(name, _)| name);
        let done = self.list(&level.dir, !hide, names.filter(|name| was(name) != hide));
        self.left.note(&level.dir.rel, done);
    }

    /// The boxes of the folder itself.
    fn end(&mut self, level: &Level) -> std::io::Result<()> {
        self.keep(level);
        self.reached += 1;
        if !self.of.moves.boxes() {
            return Ok(());
        }
        if level.listed.is_some() {
            // The edit may have made it.
            let list = crate::hidden::FILE_C;
            self.left.note(&level.dir.below(list), self.file(&level.dir, list));
        }
        write_boxes(&level.dir.fd, &self.of.moves)
    }

    fn file(&self, dir: &TreeDir, name: &CStr) -> std::io::Result<()> {
        let moves = &self.of.moves;
        match moves.boxes().then(|| dir.entry(name, false)).transpose()?.flatten() {
            Some(held) => write_boxes(&held, moves),
            None => Ok(()),
        }
    }
}

/// The attribute changes besides Hidden ([`write_item`]); None leaves one as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttrMoves {
    pub read_only: Option<bool>,
    /// A single file's Executable box; a folder's and a set's never move.
    pub executable: Option<bool>,
    pub backup: Option<bool>,
    pub index: Option<bool>,
    /// Who can open or change it. They have their own "everything inside", which [`Inside`] leaves
    /// alone; with it, [`write_item`] writes them to files alone.
    pub allow: Option<Picked>,
}

impl AttrMoves {
    pub fn is_empty(&self) -> bool {
        !self.boxes() && self.allow.is_none()
    }

    /// Whether a box moved, whose reach into a folder is asked about.
    pub fn boxes(&self) -> bool {
        [self.read_only, self.executable, self.backup, self.index] != [None; 4]
    }

    fn robots(&self) -> impl Iterator<Item = (&'static str, bool)> {
        let robots = [(crate::meta::BACKUP, self.backup), (crate::meta::INDEX, self.index)];
        robots.into_iter().filter_map(|(name, on)| Some((name, on?)))
    }

    /// The mode of the item at `path` before these go to it, where Undo is to give it back.
    pub fn before(&self, path: &Path) -> Option<crate::rights::Before> {
        self.alone(path)?;
        crate::rights::Before::read(path)
    }

    /// The choices when they go to the item at `path` alone, not to everything inside it.
    fn alone(&self, path: &Path) -> Option<&Picked> {
        (self.allow.as_ref()).filter(|p| !(p.inside && is_real_dir(path)))
    }

    /// Whether `allow` is for the folder at `path` and everything inside.
    pub fn whole(&self, path: &Path) -> bool {
        self.allow.is_some() && self.alone(path).is_none()
    }

    /// An error where `path` is not an item the choices were picked for: none of these go to it.
    /// What it answers is kept until all that one step writes to the item is written.
    pub fn check(&self, path: &Path) -> std::io::Result<Option<crate::rights::Checked<'_>>> {
        self.allow.as_ref().map(|p| p.check(path)).transpose()
    }

    /// The changes as one line, such as "set read-only, hide".
    pub fn verbs(&self, hidden: Option<bool>) -> String {
        let on = |on: bool| if on { "yes" } else { "no" };
        [
            (self.read_only).map(|b| tr!("attr-change-read-only", on = on(b))),
            hidden.map(|b| tr!("attr-change-hidden", on = on(b))),
            (self.backup).map(|b| tr!("attr-change-backup", on = on(b))),
            (self.index).map(|b| tr!("attr-change-index", on = on(b))),
        ]
        .into_iter()
        .flatten()
        .reduce(|line, next| tr!("attr-changes", line = line, next = next))
        .unwrap_or_default()
    }
}

/// Where each item is now, the renames Hidden made (old path, new path, the item's
/// [`crate::undo::item_id`]), and what failed.
#[derive(Debug, Default)]
pub struct SetWrite {
    pub now: Vec<PathBuf>,
    pub renames: Vec<(PathBuf, PathBuf, Option<crate::undo::ItemId>)>,
    pub failed: Vec<(PathBuf, String)>,
    /// The folders whose icon could not be written.
    pub icons_failed: Vec<(PathBuf, std::io::Error)>,
    /// The Undo of the rights it gave or took.
    pub allowed: Vec<crate::undo::Undoable>,
    /// The folders that wait for the rest with everything inside.
    pub inside: Vec<Inside>,
    /// The folders that wait for their choices with everything inside ([`AttrMoves::whole`]).
    pub whole: Vec<PathBuf>,
    /// The items that keep what they had, by name, as [`crate::rights::Allowed`] has them.
    pub kept: Vec<(PathBuf, crate::rights::Kept)>,
    /// How many items it was done with at a cancel; None when it reached all.
    pub cut: Option<u64>,
}

/// A set's OK or Apply, past a failed write until a cancel of this thread's job. `icon` goes to
/// folders alone. With `tree` a folder waits in [`SetWrite::inside`]. Blocks on the file system.
pub fn write_set(
    paths: Vec<PathBuf>,
    icon: Option<Option<&str>>,
    moves: AttrMoves,
    hidden: Option<bool>,
    tree: bool,
) -> SetWrite {
    // One item is chosen by itself; among others a hidden one may be there with all the rest.
    let several = moves.allow.as_ref().filter(|_| paths.len() > 1);
    let mut out = SetWrite::default();
    let m = crate::progress::current().unwrap_or_default();
    m.add_totals(Totals { bytes: 0, items: paths.len() as u64 });
    m.set_phase(Phase::Copying);
    for path in paths {
        if m.hold().is_err() {
            out.cut.get_or_insert(out.now.len() as u64);
            out.now.push(path);
            continue;
        }
        m.removed();
        m.set_current(path.file_name().unwrap_or(path.as_os_str()));
        let checked = moves.check(&path);
        if let Err(e) = checked {
            out.failed.push((path.clone(), reprisekit::ioerr::why(&e)));
            out.now.push(path);
            continue;
        }
        if let Some(icon) = icon.filter(|_| is_real_dir(&path))
            && let Err(e) = crate::meta::set_folder_icon(&path, icon)
        {
            log::warn!("properties: could not set the icon of {}: {e}", path.display());
            out.icons_failed.push((path.clone(), e));
        }
        drop(checked);
        let mut moves = moves.clone();
        if let Some(why) = several.and_then(|picked| picked.leaves(&path)) {
            // Picking "Can open and change" moved Read-only for the whole set.
            (moves.allow, moves.read_only) = (None, None);
            out.kept.push((path.file_name().unwrap_or_default().into(), why));
        }
        let whole = moves.whole(&path);
        let mut inside = tree.then(|| Inside::of(&path, &moves, hidden)).flatten();
        let before = moves.before(&path).filter(|_| inside.is_none());
        if inside.is_none()
            && let Err(e) = write_item(&path, &moves, hidden)
        {
            out.failed.push((path.clone(), reprisekit::ioerr::why(&e)));
        }
        let name = path.file_name().unwrap_or_default().to_os_string();
        let wanted = hidden.map(|h| {
            let listed = crate::hidden::is_listed(&path);
            let dotted = name.as_encoded_bytes().starts_with(b".");
            hidden_name(&name, crate::hidden::wants_dot(h, dotted, listed))
        });
        match wanted.filter(|w| *w != name && !name.is_empty()) {
            Some(w) => {
                let to = path.with_file_name(w);
                match crate::hidden::rename(&path, &to) {
                    Ok(()) => {
                        let id = crate::undo::item_id(&to);
                        out.renames.push((path, to.clone(), id));
                        out.now.push(to);
                    }
                    Err(e) => {
                        log::warn!("properties: could not rename {}: {e}", path.display());
                        out.failed.push((path.clone(), reprisekit::ioerr::why(&e)));
                        out.now.push(path);
                    }
                }
            }
            None => out.now.push(path),
        }
        let now = out.now.last();
        if let (Some(inside), Some(now)) = (&mut inside, now) {
            inside.path.clone_from(now);
        }
        out.allowed.extend(before.zip(now).and_then(|(b, now)| b.undo(now)));
        out.whole.extend(now.filter(|_| whole).cloned());
        out.inside.extend(inside);
    }
    // Both name the same folders, which get no more after a cancel than the icon they have.
    let waiting = out.inside.len().max(out.whole.len()) as u64;
    if waiting > 0 && m.hold().is_err() {
        let untouched = if icon.is_some() { 0 } else { waiting };
        out.cut = Some(out.cut.unwrap_or(out.now.len() as u64) - untouched);
        (out.inside, out.whole) = Default::default();
    }
    out
}

/// To the item at `path` alone, Hidden but for its rename. Every write is tried, Read-only last.
pub fn write_item(path: &Path, moves: &AttrMoves, hidden: Option<bool>) -> std::io::Result<()> {
    let mut item = moves.check(path)?;
    let mut left = Unchanged::default();
    let mut note = |done| left.note(Path::new(""), done);
    if moves.read_only == Some(false) {
        note(set_read_only(path, false));
    }
    if let Some(on) = moves.executable {
        note(set_executable(path, on));
    }
    if let Some(item) = item.as_mut().filter(|_| moves.alone(path).is_some()) {
        note(item.allow());
    }
    for (name, on) in moves.robots() {
        note(crate::meta::set_robots(path, name, on));
    }
    if hidden == Some(false) {
        note(crate::hidden::unlist(path));
    }
    if moves.read_only == Some(true) {
        note(set_read_only(path, true));
    }
    left.told()
}

/// The name OK gives `path`: its Name field at `typed` (`ext` left off), Hidden at `hidden`,
/// `listed` in the folder's `.hidden`. Left as shown, the name keeps every byte but its leading
/// dot; a retyped one goes through [`crate::names::verdict`], whose refusal is the error. None
/// renames nothing.
pub fn rename_for(
    path: &Path,
    typed: &str,
    hidden: bool,
    listed: bool,
    ext: &str,
) -> Result<Option<std::ffi::OsString>, String> {
    let Some(name) = path.file_name() else {
        return Ok(None);
    };
    let dotted = name.as_encoded_bytes().starts_with(b".");
    let dot = crate::hidden::wants_dot(hidden, dotted, listed);
    let old = name.to_string_lossy();
    let stem = old.strip_suffix(ext).unwrap_or(&old);
    let shown = if dotted { stem.strip_prefix('.').unwrap_or(stem) } else { stem };
    if typed == shown {
        let new = hidden_name(name, dot);
        return Ok((new != name).then_some(new));
    }
    if typed.trim().is_empty() {
        return Ok(None);
    }
    let wanted = format!("{}{typed}{ext}", if dot { "." } else { "" });
    match crate::names::verdict(&old, &wanted, &[]) {
        crate::names::Verdict::Cancel => Ok(None),
        crate::names::Verdict::Refuse(text) => Err(text),
        crate::names::Verdict::Rename(n) => Ok(Some(n.into())),
    }
}

pub fn hidden_name(name: &std::ffi::OsStr, dot: bool) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStrExt;
    let bytes = name.as_bytes();
    let bare = bytes.strip_prefix(b".").unwrap_or(bytes);
    let mut out = std::ffi::OsString::with_capacity(bare.len() + 1);
    if dot {
        out.push(".");
    }
    out.push(std::ffi::OsStr::from_bytes(bare));
    out
}

/// What is under `dir`, up to `WALK_LIMIT` entries ([`FolderTotals::partial`]). Slow on a big tree:
/// run it off the event loop.
pub fn folder_totals(dir: &Path) -> FolderTotals {
    folder_totals_unless(dir, &AtomicBool::new(false)).unwrap_or_default()
}

/// [`folder_totals`], given up with `None` as soon as `stop` is set.
pub fn folder_totals_unless(dir: &Path, stop: &AtomicBool) -> Option<FolderTotals> {
    use std::os::unix::fs::MetadataExt;
    let (mut files, mut folders, mut size, mut on_disk) = (0, 0, 0, 0);
    let mut shut = false;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let entries = match std::fs::read_dir(&d) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && d == dir => {
                return Some(FolderTotals { denied: true, ..Default::default() });
            }
            Err(e) => {
                shut |= e.kind() == std::io::ErrorKind::PermissionDenied;
                continue;
            }
        };
        for e in entries.flatten() {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            if files + folders >= WALK_LIMIT {
                return Some(FolderTotals {
                    files,
                    folders,
                    size,
                    on_disk,
                    partial: true,
                    denied: false,
                });
            }
            let m = match e.metadata() {
                Ok(m) => m,
                // A folder that lists its names but may not be entered.
                Err(e) => {
                    shut |= e.kind() == std::io::ErrorKind::PermissionDenied;
                    continue;
                }
            };
            if m.is_dir() {
                folders += 1;
                stack.push(e.path());
            } else {
                files += 1;
                size += m.len();
                on_disk += m.blocks() * 512;
            }
        }
    }
    Some(FolderTotals { files, folders, size, on_disk, partial: shut, denied: false })
}

/// The folders among `paths` together, a floor where one may not be opened; None once stopped.
pub fn set_totals_unless(paths: &[PathBuf], stop: &AtomicBool) -> Option<FolderTotals> {
    let mut dirs = paths.iter().filter(|p| is_real_dir(p));
    dirs.try_fold(FolderTotals::default(), |sum, dir| {
        let t = folder_totals_unless(dir, stop)?;
        Some(FolderTotals {
            files: sum.files + t.files,
            folders: sum.folders + t.folders,
            size: sum.size + t.size,
            on_disk: sum.on_disk + t.on_disk,
            partial: sum.partial || t.partial || t.denied,
            denied: false,
        })
    })
}

/// shared-mime-info's `<comment>` in the UI language, from the first of `dirs` that has the type; a
/// broken mount is the error when none has. A zip is a compressed folder.
pub(crate) fn mime_description_in(mime: &str, dirs: &[PathBuf]) -> std::io::Result<Option<String>> {
    if mime == "application/zip" {
        return Ok(Some(tr!("compressed-folder")));
    }
    let mut failed = None;
    // The database spells a type with capitals in its globs and without them in its file names.
    let file = format!("{}.xml", mime.to_ascii_lowercase());
    for dir in dirs {
        match std::fs::read_to_string(dir.join(&file)) {
            Ok(text) => {
                if let Some(c) = comment_of(&text, reprisekit::i18n::ui_locales()) {
                    return Ok(Some(c));
                }
            }
            // A mount that dropped or stopped answering fails the read for now; any other error
            // is the folder lacking the description, as a missing file is.
            Err(e) if is_mount_failure(&e) => failed = Some(e),
            Err(_) => {}
        }
    }
    failed.map_or(Ok(None), Err)
}

fn is_mount_failure(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotConnected, TimedOut};
    let lost = |errno| errno == libc::EIO || reprisekit::ioerr::no_answer(errno);
    matches!(e.kind(), NotConnected | TimedOut) || e.raw_os_error().is_some_and(lost)
}

/// The `<comment>` that [`crate::apps::localized`] picks, their languages taken as locales.
fn comment_of(xml: &str, locales: &[String]) -> Option<String> {
    let comments: Vec<(String, &str)> = (xml.lines())
        .filter_map(|l| {
            l.trim().strip_prefix("<comment")?.split_once("</comment>")?.0.split_once('>')
        })
        .map(|(lang, text)| {
            let tag = lang.trim().strip_prefix("xml:lang=\"").and_then(|t| t.strip_suffix('"'));
            (tag.map_or("Comment".into(), |t| format!("Comment[{}]", locale_of(t))), text)
        })
        .collect();
    let kv = comments.iter().map(|(key, text)| (key.as_str(), Cow::Borrowed(*text))).collect();
    crate::apps::localized(&kv, "Comment", locales).map(str::to_string)
}

/// `zh-Hant-TW` as `zh_TW` and `sr-Latn` as `sr@latin`: a locale names no other script.
fn locale_of(tag: &str) -> String {
    let tag = tag.replace("-Latn", "@latin");
    ["-Cyrl", "-Hans", "-Hant"]
        .iter()
        .fold(tag, |t, script| t.replace(script, ""))
        .replace('-', "_")
}

pub fn generic_type_name(path: &Path) -> String {
    match path.extension().map(|e| e.to_string_lossy().to_uppercase()) {
        Some(ext) if !ext.is_empty() => tr!("props-generic-type", ext = ext),
        _ => tr!("props-generic-file"),
    }
}

/// The default for `mime` in the mime-apps lists, else its nearest parent's.
pub fn default_app_entry<'a>(mime: &str, apps: &'a [AppEntry]) -> Option<&'a AppEntry> {
    default_app(mime, apps).map(|i| &apps[i])
}

/// [`Defaults::opener`]. Reads the lists and the file.
pub fn opener<'a>(path: &Path, mime: Option<&str>, apps: &'a [AppEntry]) -> Option<&'a AppEntry> {
    Defaults::read().opener(path, mime, apps)
}

/// How a `path` the caller knows is a file opens in `app`, with no stat.
pub fn open_file(
    path: &Path,
    app: &AppEntry,
    terminal: &str,
) -> Result<Opening, apps::ExecRefused> {
    Ok(Opening::of(app, apps::open_argv(app, terminal, path)?))
}

/// [`open_file`] on a document shortcut's `doc`, of type `mime`: a program that takes an address
/// gets its part too, but for one that runs the file. Reads the file when it has a part and no type.
pub fn open_document(
    doc: &apps::Document,
    mime: Option<&str>,
    app: &AppEntry,
    terminal: &str,
) -> Result<Opening, apps::ExecRefused> {
    let runs =
        !doc.part.is_empty() && crate::program::opens_as_a_program(&doc.file, mime, Some(app));
    let part = if runs { "" } else { &doc.part };
    let argv = apps::open_address_argv(app, terminal, &doc.file, part)?;
    Ok(Opening::of(app, argv))
}

/// A command that opens a path, and the desktop entry id of its app scope, None for Explorer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opening {
    pub argv: Vec<std::ffi::OsString>,
    pub app: Option<crate::apps::DesktopId>,
    /// The entry's `Path=`, the folder the program starts in.
    pub dir: Option<PathBuf>,
}

impl Opening {
    /// `argv` built from desktop entry `app`, run as it and in its folder.
    pub fn of(app: &AppEntry, argv: Vec<std::ffi::OsString>) -> Opening {
        Opening { argv, app: Some(app.id.clone()), dir: app.path.clone() }
    }
}

/// How `path` opens: a folder in Explorer, a file in its type's default program looked up from
/// `globs` and `apps`. None for a file whose type has no program, for which the host offers its
/// Open With chooser. Everything that opens a file on its own comes here.
pub fn open_in(
    path: &Path,
    globs: &MimeDb,
    apps: &[AppEntry],
    terminal: &str,
) -> Result<Option<Opening>, apps::ExecRefused> {
    if path.is_dir() {
        return Ok(Some(Opening { argv: apps::open_folder_argv(path), app: None, dir: None }));
    }
    let mime = apps::mime_of_in(globs, path);
    opener(path, mime.as_deref(), apps).map(|app| open_file(path, app, terminal)).transpose()
}

/// What a file's Open runs: the program `found`, else Explorer with the file selected, for a type
/// with no program or a refused `Exec=`.
pub fn open_command(path: &Path, found: Result<Option<Opening>, apps::ExecRefused>) -> Opening {
    match found {
        Ok(Some(open)) => open,
        Ok(None) => shown_in_folder(path),
        Err(refused) => {
            log::warn!("{refused}");
            shown_in_folder(path)
        }
    }
}

/// Explorer on the folder `path` sits in, with `path` selected.
pub fn shown_in_folder(path: &Path) -> Opening {
    Opening { argv: apps::open_location_argv(path), app: None, dir: None }
}

pub fn default_app(mime: &str, apps: &[AppEntry]) -> Option<usize> {
    Defaults::read().default_app(mime, apps)
}

/// The mime-apps lists and the type tree they are asked with. A host reads the lists off its loop,
/// as the user's lie under home; the read starts the tree's own too.
#[derive(Clone, Debug, Default)]
pub struct Defaults {
    /// In lookup order.
    pub lists: Vec<MimeList>,
    /// None asks [`MimeTree::shared`] at each lookup.
    tree: Option<std::sync::Arc<MimeTree>>,
    /// How many of `lists`, which come first, are the user's own.
    own: usize,
}

impl Defaults {
    /// The lists; a list that cannot be read counts as none.
    pub fn read() -> Defaults {
        MimeTree::shared();
        let read = |p: PathBuf| Some((std::fs::read_to_string(&p).ok()?, p));
        let lists = mimeapps_paths().into_iter().filter_map(read).collect();
        Defaults::of(lists, reprisexdg::config_home().as_deref())
    }

    /// Defaults over the user's own `lists`, in lookup order.
    pub fn from_lists(lists: Vec<MimeList>, tree: std::sync::Arc<MimeTree>) -> Defaults {
        let own = lists.len();
        Defaults { lists, tree: Some(tree), own }
    }

    /// Each of `lists` is a text and its file; those in the folder `config` are the user's own.
    fn of(lists: Vec<(String, PathBuf)>, config: Option<&Path>) -> Defaults {
        let own = |(_, p): &&(String, PathBuf)| p.parent() == config;
        let parse = |(text, p): &(String, PathBuf)| MimeList {
            shipped: p.ends_with("reprise-mimeapps.list") && p.parent() != config,
            ..MimeList::parse(text)
        };
        Defaults {
            own: lists.iter().take_while(own).count(),
            lists: lists.iter().map(parse).collect(),
            tree: None,
        }
    }

    /// None when a list lies on a broken mount, for a host to keep its last read.
    pub fn try_read() -> Option<Defaults> {
        MimeTree::shared();
        let lists = lists_unless_broken(&mimeapps_paths(), |p| std::fs::read_to_string(p))?;
        Some(Defaults::of(lists, reprisexdg::config_home().as_deref()))
    }

    /// [`default_of_names`] for the first type of the [`MimeTree::lineage`] that has one. NoDisplay
    /// programs count too, as GIO picks.
    pub fn default_app(&self, mime: &str, apps: &[AppEntry]) -> Option<usize> {
        let (lists, tree) = (refs(&self.lists), self.tree());
        let mut seen: Vec<String> = Vec::new();
        for step in tree.lineage(mime) {
            let canonical = tree.canonical(&step);
            if seen.contains(&canonical) {
                continue;
            }
            seen.push(canonical);
            let found = default_of_names(&lists, &tree.names(&step), apps, |_| true);
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// The program that opens `path`: for no type the one kept for its ending
    /// ([`apps::ending_type`]); for a script that opens as text
    /// ([`crate::program::is_script_to_read`]) its type's ([`script_app`]), else the user's text
    /// editor, else Notepad; else [`Defaults::default_app`]. Reads the file.
    pub fn opener<'a>(
        &self,
        path: &Path,
        mime: Option<&str>,
        apps: &'a [AppEntry],
    ) -> Option<&'a AppEntry> {
        let script = || {
            let tree = self.tree();
            // Reprise's list is for the programs that read only the lists.
            let lists: Vec<&MimeList> = self.lists.iter().filter(|l| !l.shipped).collect();
            let editor = || chosen_in(&refs(&self.lists[..self.own]), &tree, "text/plain", apps);
            (mime.and_then(|m| script_app(&lists, &tree, m, apps)))
                .or_else(editor)
                .or_else(|| apps.iter().position(is_notepad))
        };
        if mime.is_none()
            && let Some(kept) = apps::ending_type(path)
            && let Some(i) = self.own_default_app(&kept, apps)
        {
            return Some(&apps[i]);
        }
        crate::program::is_script_to_read(path, mime)
            .then(script)
            .flatten()
            .or_else(|| self.default_app(mime?, apps))
            .map(|i| &apps[i])
    }

    /// [`Defaults::default_app`] for `mime` itself, never a parent type's: a type with no program
    /// of its own (say text/calendar) gets none rather than the text editor.
    pub fn own_default_app(&self, mime: &str, apps: &[AppEntry]) -> Option<usize> {
        default_of_names(&refs(&self.lists), &self.tree().names(mime), apps, |_| true)
    }

    /// The default the user chose, where [`Defaults::default_app`] also takes any program declaring
    /// the type.
    pub fn chosen_default(&self, mime: &str, apps: &[AppEntry]) -> Option<usize> {
        chosen_in(&refs(&self.lists), &self.tree(), mime, apps)
    }

    pub fn tree(&self) -> std::sync::Arc<MimeTree> {
        self.tree.clone().unwrap_or_else(MimeTree::shared)
    }
}

/// In the spec's order, then each applications folder's `mimeinfo.cache`, there or not.
pub fn mimeapps_paths() -> Vec<PathBuf> {
    let names: Vec<String> = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .filter(|d| !d.is_empty())
        .map(|d| format!("{}-mimeapps.list", d.to_lowercase()))
        .chain(std::iter::once("mimeapps.list".to_string()))
        .collect();
    let dirs: Vec<PathBuf> =
        reprisexdg::config_home().into_iter().chain(apps::default_dirs()).collect();
    let caches = apps::default_dirs().into_iter().map(|d| d.join("mimeinfo.cache"));
    (dirs.iter()).flat_map(|d| names.iter().map(move |n| d.join(n))).chain(caches).collect()
}

/// Each of `paths` that `read` reads, with its text; None when one fails as a broken network mount
/// does. Any other error counts as no list there.
fn lists_unless_broken(
    paths: &[PathBuf],
    read: impl Fn(&Path) -> std::io::Result<String>,
) -> Option<Vec<(String, PathBuf)>> {
    let mut lists = Vec::new();
    for p in paths {
        match read(p) {
            Ok(text) => lists.push((text, p.clone())),
            Err(e) if is_mount_failure(&e) => {
                log::warn!("mime-apps list {}: {e}", p.display());
                return None;
            }
            Err(_) => {}
        }
    }
    Some(lists)
}

/// The list the user's own choices go in; no other list is ever written.
pub fn user_mimeapps() -> std::io::Result<PathBuf> {
    reprisexdg::config_home()
        .map(|c| c.join("mimeapps.list"))
        .ok_or_else(|| std::io::Error::other("no home directory"))
}

/// One mime-apps list or `mimeinfo.cache`, parsed: the ids each group's line names per type.
#[derive(Clone, Debug, Default)]
pub struct MimeList {
    /// Keyed by group and lowercased type; the first line of a type in a group counts.
    ids: HashMap<(String, String), Vec<String>>,
    /// The list Reprise installs, `data/reprise-mimeapps.list`.
    shipped: bool,
}

impl MimeList {
    pub fn parse(text: &str) -> MimeList {
        let mut ids: HashMap<(String, String), Vec<String>> = HashMap::new();
        let mut group = None;
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix('[') {
                group = name.strip_suffix(']').map(String::from);
                continue;
            }
            let (Some(g), Some((k, v))) = (&group, line.split_once('=')) else {
                continue;
            };
            let key = (g.clone(), k.trim().to_ascii_lowercase());
            ids.entry(key).or_insert_with(|| apps::split_list(Some(v)));
        }
        MimeList { ids, shipped: false }
    }

    pub fn ids(&self, group: &str, mime: &str) -> &[String] {
        let key = (group.to_string(), mime.to_ascii_lowercase());
        self.ids.get(&key).map_or(&[], Vec::as_slice)
    }
}

fn refs(lists: &[MimeList]) -> Vec<&MimeList> {
    lists.iter().collect()
}

fn is_notepad(app: &AppEntry) -> bool {
    app.id.stem() == "reprise-notepad"
}

/// The program for a script of type `mime` that opens as text, for it and then each script type
/// above: the default a list names, else the first program with a window that declares it. None for
/// plain text, whose program is the text editor.
fn script_app(
    lists: &[&MimeList],
    tree: &MimeTree,
    mime: &str,
    apps: &[AppEntry],
) -> Option<usize> {
    // A terminal program, as kitty, declares scripts to run them.
    let runs =
        |a: &AppEntry| a.in_category("TerminalEmulator") || crate::program::is_wine_association(a);
    let shows = |a: &AppEntry| !a.terminal && !is_notepad(a) && !runs(a);
    (tree.lineage(mime).iter().enumerate())
        .filter(|(i, step)| *i == 0 || crate::program::is_script_type(tree, step))
        .filter(|(_, step)| tree.canonical(step) != "text/plain")
        .find_map(|(_, step)| {
            let names = tree.names(step);
            listed_in(lists, "Default Applications", &names, apps, |_| true)
                .or_else(|| default_of_names(lists, &names, apps, shows))
        })
}

/// What a list names for one of `names` (a type and its aliases), else the first in a
/// `mimeinfo.cache`, else the first by name that declares one, of those `takes` lets through.
fn default_of_names(
    lists: &[&MimeList],
    names: &[String],
    apps: &[AppEntry],
    takes: impl Fn(&AppEntry) -> bool,
) -> Option<usize> {
    let installed = |id: &str| apps.iter().position(|a| a.id == id && takes(a));
    let removed = |id: &str| removed_in(lists, names, id);
    let listed = |group| listed_in(lists, group, names, apps, &takes);
    let cached = || {
        (lists.iter())
            .flat_map(|l| names.iter().flat_map(move |m| l.ids("MIME Cache", m)))
            .filter(|id| !removed(id))
            .find_map(|id| installed(id))
    };
    let declared = || {
        apps.iter()
            .enumerate()
            .filter(|(_, a)| {
                a.offered()
                    && takes(a)
                    && !removed(a.id.as_str())
                    && a.mime_types.iter().any(|m| names.contains(&m.to_ascii_lowercase()))
            })
            .min_by_key(|(_, a)| a.name.to_lowercase())
            .map(|(i, _)| i)
    };
    listed("Default Applications")
        .or_else(|| listed("Added Associations"))
        .or_else(cached)
        .or_else(declared)
}

/// Whether a list takes `id` off one of `names` with none at or above it naming it back. A removal
/// reaches every program, whichever data dir holds it: simpler than the spec's per-directory one.
fn removed_in(lists: &[&MimeList], names: &[String], id: &str) -> bool {
    let names_it =
        |l: &MimeList, group| names.iter().any(|m| l.ids(group, m).iter().any(|i| i == id));
    (lists.iter().enumerate()).any(|(at, l)| {
        names_it(l, "Removed Associations")
            && !lists[..=at]
                .iter()
                .any(|h| names_it(h, "Added Associations") || names_it(h, "Default Applications"))
    })
}

/// The first installed program `group` names that `takes` lets through and is not removed.
fn listed_in(
    lists: &[&MimeList],
    group: &str,
    names: &[String],
    apps: &[AppEntry],
    takes: impl Fn(&AppEntry) -> bool,
) -> Option<usize> {
    (lists.iter())
        .flat_map(|l| names.iter().flat_map(move |m| l.ids(group, m)))
        .filter(|id| !removed_in(lists, names, id))
        .find_map(|id| apps.iter().position(|a| a.id == *id && takes(a)))
}

pub fn chosen_default(mime: &str, apps: &[AppEntry]) -> Option<usize> {
    // None can be named, and the lists lie under home.
    if apps.is_empty() {
        return None;
    }
    Defaults::read().chosen_default(mime, apps)
}

fn chosen_in(lists: &[&MimeList], tree: &MimeTree, mime: &str, apps: &[AppEntry]) -> Option<usize> {
    listed_in(lists, "Default Applications", &tree.names(mime), apps, |_| true)
}

/// Whether a file of `mime` gets Print: text, images and PDFs, when `lp` is installed.
pub fn prints(mime: Option<&str>, has_lp: bool) -> bool {
    mime.is_some_and(|m| {
        m.starts_with("text/") || m.starts_with("image/") || m == "application/pdf"
    }) && has_lp
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editor {
    Paint,
    /// The default program for plain text.
    Text,
}

/// The photo types Paint opens but saves only under a new name.
const PHOTO_EXTS: [&str; 4] = ["heic", "heif", "tif", "tiff"];

/// Paint for a picture it saves ([`StillKind::of_name`]) or a photo, the text editor for text.
pub fn editor(path: &Path, mime: Option<&str>) -> Option<Editor> {
    let photo = (path.extension().and_then(|e| e.to_str()))
        .is_some_and(|e| PHOTO_EXTS.iter().any(|p| p.eq_ignore_ascii_case(e)));
    if photo || StillKind::of_name(path).is_some() {
        Some(Editor::Paint)
    } else if mime.is_some_and(|m| m.starts_with("text/")) {
        Some(Editor::Text)
    } else {
        None
    }
}

pub fn has_lp() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("lp").is_file()))
}

/// Make `id` the default program for `mime` in the user's `mimeapps.list`, keeping the rest.
pub fn set_default_app(mime: &str, id: &crate::apps::DesktopId) -> std::io::Result<()> {
    edit_defaults(&[(mime.to_string(), Some(id.to_string()))])
}

pub fn edit_defaults(edits: &[(String, Option<String>)]) -> std::io::Result<()> {
    edit_defaults_in(&user_mimeapps()?, edits)
}

/// Make `edits` in the `mimeapps.list` at `path` ([`with_edits`]) under the lock every Reprise
/// writer of it takes ([`crate::ops::locked_edit`]); an unreadable file is left alone.
fn edit_defaults_in(path: &Path, edits: &[(String, Option<String>)]) -> std::io::Result<()> {
    crate::ops::locked_edit(path, false, |text| {
        Ok::<_, std::convert::Infallible>(with_edits(text, edits))
    })
    .map(|_| ())
}

/// `Some(id)` sets the type's default ([`with_default`]), None drops it ([`without_default`]).
pub fn with_edits(text: &str, edits: &[(String, Option<String>)]) -> String {
    edits.iter().fold(text.to_string(), |t, (mime, id)| match id {
        Some(id) => with_default(&t, mime, id),
        None => without_default(&t, mime),
    })
}

pub fn without_default(text: &str, mime: &str) -> String {
    let mut in_defaults = false;
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| {
            let t = l.trim();
            if t.starts_with('[') {
                in_defaults = t == "[Default Applications]";
                return true;
            }
            !(in_defaults
                && t.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(mime)))
        })
        .collect();
    if kept.is_empty() {
        return String::new();
    }
    let mut s = kept.join("\n");
    s.push('\n');
    s
}

/// Sets `mime=id` under `[Default Applications]`, which is made when missing.
pub fn with_default(text: &str, mime: &str, id: &str) -> String {
    let line = format!("{mime}={id}");
    let mut out: Vec<String> = Vec::new();
    let mut in_defaults = false;
    let mut placed = false;
    let mut seen_section = false;
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            if in_defaults && !placed {
                let at = out.len() - out.iter().rev().take_while(|l| l.trim().is_empty()).count();
                out.insert(at, line.clone());
                placed = true;
            }
            in_defaults = t == "[Default Applications]";
            seen_section |= in_defaults;
        } else if in_defaults
            && let Some((k, _)) = t.split_once('=')
            && k.trim().eq_ignore_ascii_case(mime)
        {
            if !placed {
                // GLib tells types apart by their case.
                out.push(format!("{}={id}", k.trim()));
                placed = true;
            }
            continue;
        }
        out.push(l.to_string());
    }
    if !placed {
        if seen_section {
            out.push(line);
        } else {
            let mut head = vec!["[Default Applications]".to_string(), line, String::new()];
            head.extend(out);
            out = head;
        }
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

pub fn default_in_list(text: &str, mime: &str) -> Option<String> {
    let list = MimeList::parse(text);
    list.ids("Default Applications", mime).first().cloned()
}

/// Three significant digits, rounded up, then the count: "1.24 KB (1,260 bytes)".
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        return short_size(bytes);
    }
    tr!("size-with-bytes", size = short_size(bytes), bytes = bytes)
}

/// [`format_size`] for a free space, cut as [`short_size_floor`] cuts.
pub fn format_size_floor(bytes: u64) -> String {
    if bytes < 1024 {
        return short_size_floor(bytes);
    }
    tr!("size-with-bytes", size = short_size_floor(bytes), bytes = bytes)
}

/// `n` with its digits grouped as the locale groups them: "13,207,024,435".
pub fn thousands(n: u64) -> String {
    tr!("count", n = n)
}

/// "3 Files, 1 Folder"; "At least ..." when `partial` ([`FolderTotals::partial`]).
pub fn format_contains(files: u64, folders: u64, partial: bool) -> String {
    let partial = if partial { "yes" } else { "no" };
    tr!("props-contains", files = files, folders = folders, partial = partial)
}

pub fn at_least_size(size: String, partial: bool) -> String {
    if partial { tr!("props-size-at-least", size = size) } else { size }
}

/// The Properties sheet's date: "Today, September 10, 2026, 9:32:37 PM" (24-hour when `is_12h` is false).
pub fn format_time(secs: i64, is_12h: bool) -> String {
    long_date(secs, is_12h, true)
}

/// The same date without seconds, as the task pane's Details section writes it.
pub fn format_pane_time(secs: i64, is_12h: bool) -> String {
    long_date(secs, is_12h, false)
}

/// None for a year past 9999.
fn civil_day(t: &libc::tm) -> Option<jiff::civil::Date> {
    let year = i16::try_from(i64::from(t.tm_year) + 1900).ok()?;
    jiff::civil::Date::new(year, t.tm_mon as i8 + 1, t.tm_mday as i8).ok()
}

fn long_date(secs: i64, is_12h: bool, seconds: bool) -> String {
    static TIME_LOCALE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let locale = TIME_LOCALE.get_or_init(crate::locale::time_locale);
    long_date_in(secs, now_secs(), is_12h, seconds, locale)
}

/// [`crate::locale::long_date`] and the clock, with "Today" or "Yesterday" for the weekday where
/// the UI words them in the language of `locale` (LC_TIME). `seconds` adds `:%S`.
fn long_date_in(secs: i64, now: i64, is_12h: bool, seconds: bool, locale: &str) -> String {
    let then = crate::locale::localtime(secs);
    let today = crate::locale::localtime(now);
    let words = |id| crate::i18n::STRINGS.words_in(id, locale);
    // Calendar days, not seconds, so a DST shift cannot move a date across midnight.
    let (today, then_day) = (civil_day(&today), civil_day(&then));
    let named_day = if then_day == today && words("date-today") {
        Some(tr!("date-today"))
    } else if then_day.and_then(|d| d.tomorrow().ok()) == today && words("date-yesterday") {
        Some(tr!("date-yesterday"))
    } else {
        None
    };
    let mut date = crate::locale::long_date_format();
    if let Some(day) = named_day {
        date = date.replace("%A", &day.replace('%', "%%"));
    }
    let clock = crate::locale::clock_format(is_12h, seconds).to_string_lossy();
    let fmt = std::ffi::CString::new(format!("{date}, {clock}").replace('\0', ""))
        .expect("the format holds no NUL");
    crate::locale::strftime(&then, &fmt).replace(",  ", ", ")
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests;
