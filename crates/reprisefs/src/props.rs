//! What the file Properties sheet's General tab shows, read from the file system and formatted for display, plus the writes the sheet and the Open With chooser make.

use crate::apps::{self, AppEntry, MimeDb};
use crate::mimetree::MimeTree;
use crate::rights::{Picked, Rights};
use crate::stillfile::StillKind;
use reprisekit::controls::filesheet::Fixed;
pub use reprisekit::i18n::{short_size, short_size_floor};
use reprisekit::tr;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileInfo {
    /// The name the icon shows: the file name less a hidden extension, or a launcher's `Name=`.
    pub name: String,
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
    /// This user may not open the folder ([`FolderTotals::denied`]): its sizes and counts are not known.
    pub denied: bool,
    /// Seconds since the epoch; None when the file system gives none or 0 (gvfs for a camera's
    /// or phone's folders).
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
    /// Whether backups and search indexers take it ([`crate::meta::BACKUP`], [`crate::meta::INDEX`]); `None` on a file system without user attributes.
    pub robots: Option<[bool; 2]>,
    pub summary: Option<[String; 6]>,
    pub own_icon: Option<String>,
    /// A folder's picture ([`crate::meta::folder_picture`]).
    pub own_picture: Option<std::path::PathBuf>,
    /// A shortcut's own keys, shown on its Shortcut tab (launcher, symlink) or Web Document tab (web link); None for anything else.
    pub launcher: Option<crate::launcher::Launcher>,
    /// A shortcut's "Description": its name, or what a symlink points at; a symlink to a file some program opens shows that program instead.
    pub description: Option<String>,
    /// The type only home's mime database could describe: the Type line, or a shortcut's Target
    /// type, is blank until the host reads it ([`MimeDb::description`]).
    pub describing: Option<String>,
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
    /// The robots flags every item agrees on (`None` inside where they differ), or `None` when an item's file system has no user attributes.
    pub robots: Option<[Option<bool>; 2]>,
    pub has_shortcut: bool,
    /// A launcher or a link to a program is among them.
    pub has_program: bool,
    pub has_document: bool,
    /// A folder of the set has not been walked: the totals hold only what [`glance_set`] was handed until [`SetInfo::add_totals`].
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

/// `inspect` without the folder walk: a folder's sizes read 0 and its `contains` stays `None` until [`FileInfo::add_totals`].
pub fn glance(path: &Path, name: &str, apps: &[AppEntry]) -> std::io::Result<FileInfo> {
    let db = apps::mime_globs();
    if let Some(mime) = apps::mime_of_in(&db, path) {
        db.description(&mime);
    }
    glance_in(path, name, apps, &db, Some(&Defaults::read()))
}

/// [`glance`] with the types in `db` and the default programs in `defaults`, which when None (not
/// read yet) leave a typed file's Opens with blank. Reads no description under home: see `describing`.
pub fn glance_in(
    path: &Path,
    name: &str,
    apps: &[AppEntry],
    db: &MimeDb,
    defaults: Option<&Defaults>,
) -> std::io::Result<FileInfo> {
    use crate::launcher::{Kind, Launcher};
    use std::os::unix::fs::MetadataExt;
    let link = std::fs::symlink_metadata(path)?;
    let symlink = link.file_type().is_symlink();
    let followed = std::fs::metadata(path);
    let broken = symlink && matches!(&followed, Err(e) if crate::listing::is_gone(e));
    let meta = followed.unwrap_or_else(|_| link.clone());
    let is_dir = meta.is_dir() && !symlink;
    // An untrusted `.desktop` file is a plain file here as in a listing and on the desktop, but for
    // the user's own Start menu entries ([`apps::own_entry_text`]).
    let mut describing = None;
    let mut outside_home = |to: &Path, is_dir: bool, mime: Option<&str>| {
        let text = crate::listing::kind_text_outside_home(db, to, is_dir, mime);
        if text.is_none() {
            describing = mime.map(str::to_string);
        }
        text.unwrap_or_default()
    };
    let launcher = Launcher::at_typed(path, db, &mut outside_home);
    let is_shortcut = symlink || launcher.is_some();
    let mime = if is_shortcut {
        None
    } else {
        apps::mime_of_in(db, path)
    };
    let type_name = match &launcher {
        Some(l) if l.kind == Kind::Web => crate::listing::web_shortcut_text(),
        _ if broken => crate::listing::broken_shortcut_text(),
        _ if is_shortcut => crate::listing::shortcut_text(),
        _ => outside_home(path, is_dir, mime.as_deref()),
    };
    let target_mime = match &launcher {
        Some(l) if l.kind == Kind::Symlink && meta.is_file() => std::fs::canonicalize(path)
            .ok()
            .and_then(|to| apps::mime_of_in(db, &to)),
        _ => None,
    };
    // A program runs when opened, so it opens with nothing; its sheet names it instead.
    let program = !is_dir && crate::program::is_program(path, &meta);
    // A type no program opens still gets its row, so Change... can pick one.
    let typed = !is_dir
        && !program
        && (mime.is_some() || !is_shortcut && apps::ending_type(path).is_some());
    let opens_with_entry = match defaults {
        Some(d) if !is_dir && !program => {
            let mime = mime.or(target_mime);
            (mime.is_some() || typed)
                .then(|| d.opener(path, mime.as_deref(), apps))
                .flatten()
        }
        _ => None,
    };
    let opens_with = match (opens_with_entry, defaults) {
        (Some(a), _) => Some(a.name.clone()),
        (None, Some(_)) => typed.then(|| tr!("props-no-program")),
        (None, None) => typed.then(String::new),
    };
    let opens_with_icon = opens_with_entry.and_then(|a| a.icon.clone());
    let description = match &launcher {
        Some(l) if opens_with.is_none() => Some(match l.kind {
            Kind::Symlink => {
                let to = std::fs::read_link(path).unwrap_or_default();
                to.file_name()
                    .unwrap_or(to.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            }
            _ => name.to_string(),
        }),
        _ if program => Some(name.to_string()),
        _ => None,
    };
    let own = if symlink { &link } else { &meta };
    let (mount, listed) = (Mount::of(path), crate::hidden::is_listed(path));
    let (size, on_disk) = if is_dir {
        (0, 0)
    } else {
        (own.len(), own.blocks() * 512)
    };
    let secs = |t: std::io::Result<std::time::SystemTime>| {
        (t.ok().map(crate::listing::unix_secs)).filter(|&s| s != 0)
    };
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let hidden_ext = file_name
        .strip_prefix(name)
        .filter(|ext| ext.starts_with('.'))
        .unwrap_or("")
        .to_string();
    let (own_icon, own_picture) = match is_dir {
        true => crate::meta::folder_look(path),
        false => (None, None),
    };
    Ok(FileInfo {
        name: name.to_string(),
        hidden_ext,
        path: path.to_path_buf(),
        is_dir,
        links_folder: symlink && meta.is_dir(),
        type_name,
        opens_with,
        opens_with_icon,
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
        can_set_executable: !is_dir && !is_shortcut && can_set_executable(meta.uid(), mount),
        fixed: Fixed {
            read_only: !can_set_mode(meta.uid(), mount),
            hidden: !can_set_hidden(path, own.uid(), listed),
        },
        hidden: crate::hidden::is_hidden(path),
        listed,
        is_shortcut,
        broken_link: broken,
        robots: crate::meta::robots(path, crate::meta::BACKUP)
            .zip(crate::meta::robots(path, crate::meta::INDEX))
            .map(|(b, i)| [b, i]),
        summary: (!is_dir && !is_shortcut)
            .then(|| crate::meta::summary(path))
            .flatten(),
        own_icon,
        own_picture,
        taken: None,
        camera: None,
        launcher,
        description,
        describing,
        rights: Rights::read(path),
    })
}

/// Write the Read-only attribute of `path`, or of what it links to, as [`crate::readonly::set`] does.
pub fn set_read_only(path: &Path, on: bool) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let held = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(path)?;
    crate::readonly::set(&held, on)
}

/// Write the Executable attribute: setting gives the owner execute, and group and other execute
/// where they can read; clearing takes every execute bit. A file system that keeps no execute
/// bit can report success and change nothing, so the mode is read back.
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
    if on {
        mode | 0o100 | ((mode & 0o044) >> 2)
    } else {
        mode & !0o111
    }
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
    /// FAT, exFAT or NTFS, or a `fuseblk` mount whose driver was not asked to keep modes: modes
    /// are fixed by the mount options.
    pub fixed_modes: bool,
    /// A server's files or a FUSE program's ([`crate::rights::REMOTE`]), whose owner numbers do not
    /// tell whether this user may change them.
    pub remote: bool,
}

impl Mount {
    /// `path`'s mount, or the default (everything allowed) where it cannot be read; a write then
    /// reports what went wrong.
    pub fn of(path: &Path) -> Mount {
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
        let fixed_modes =
            FIXED_MODES.contains(&fs.f_type) || fs.f_type == FUSE && fuseblk_fixed_modes(path);
        Mount {
            read_only: vfs.f_flag & libc::ST_RDONLY != 0,
            noexec: vfs.f_flag & libc::ST_NOEXEC != 0,
            fixed_modes,
            remote: crate::rights::REMOTE.contains(&(fs.f_type as u32)),
        }
    }
}

/// Whether `path` is on a `fuseblk` mount (ntfs-3g, exfat-fuse) whose driver keeps no modes. Only
/// ntfs-3g's `permissions` or `acl` keeps them; mountinfo does not show either, so the driver's
/// command line is read from /proc.
fn fuseblk_fixed_modes(path: &Path) -> bool {
    let Some((source, target)) = fuseblk(path) else {
        return false;
    };
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return true;
    };
    !procs.flatten().any(|e| {
        std::fs::read(e.path().join("cmdline")).is_ok_and(|cmd| {
            let args: Vec<&str> = cmd
                .split(|&b| b == 0)
                .filter_map(|a| std::str::from_utf8(a).ok())
                .collect();
            keeps_modes(&args, &source, &target)
        })
    })
}

/// The source and mount point of the `fuseblk` mount `path` is on; None on any other.
pub(crate) fn fuseblk(path: &Path) -> Option<(String, String)> {
    use std::os::unix::fs::MetadataExt;
    let dev = std::fs::metadata(path).ok()?.dev();
    let info = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    fuseblk_mount(&info, libc::major(dev), libc::minor(dev))
}

/// The source and mount point `mountinfo` (`/proc/self/mountinfo`) lists for device
/// `major:minor`, when it is a `fuseblk` mount.
fn fuseblk_mount(mountinfo: &str, major: u32, minor: u32) -> Option<(String, String)> {
    let dev = format!("{major}:{minor}");
    mountinfo.lines().find_map(|line| {
        let (head, tail) = line.split_once(" - ")?;
        let head: Vec<&str> = head.split(' ').collect();
        let mut tail = tail.split(' ');
        let (fstype, source) = (tail.next()?, tail.next()?);
        if head.get(2) != Some(&dev.as_str()) || fstype != "fuseblk" {
            return None;
        }
        let unescape =
            |f: &str| String::from_utf8(crate::places::unescape_mount(f.as_bytes())).ok();
        Some((unescape(source)?, unescape(head.get(4)?)?))
    })
}

/// Whether `args`, a process's command line, is an ntfs-3g mounting `source` on `target` with
/// `permissions` or `acl` among its `-o` options.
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
    opts.iter()
        .flat_map(|o| o.split(','))
        .any(|o| o == "permissions" || o == "acl")
}

/// Whether the Executable box takes a click on a file owned by `owner` (a uid) on `mount`: the user
/// may change its mode ([`can_set_mode`]), and the mount runs programs and keeps modes.
pub fn can_set_executable(owner: u32, mount: Mount) -> bool {
    can_set_mode(owner, mount) && !mount.noexec && !mount.fixed_modes
}

/// Whether a file owned by `owner` (a uid) on `mount` takes a mode from this user: its owner or
/// root, or anyone on a [`Mount::remote`] one, where a write tells.
fn can_set_mode(owner: u32, mount: Mount) -> bool {
    !mount.read_only && (mount.remote || owns(owner))
}

/// Whether `owner` (a uid) is this user, or this user is root.
fn owns(owner: u32) -> bool {
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    owner == me || me == 0
}

/// Whether the Hidden box can change `path`, owned by `owner`: it renames the item, which a sticky
/// folder that is not [`Mount::remote`] allows only the owner of either, or, on a `listed` one,
/// edits the folder's `.hidden`.
fn can_set_hidden(path: &Path, owner: u32, listed: bool) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some(dir) = path.parent().filter(|d| crate::ops::can_write(d)) else {
        return false;
    };
    listed
        || owns(owner)
        || std::fs::metadata(dir).is_ok_and(|d| d.mode() & libc::S_ISVTX == 0 || owns(d.uid()))
        || Mount::of(dir).remote
}

/// `set_read_only` down a whole tree. The walk goes by directory fd and never follows a link, so an entry swapped for a symlink mid-walk is skipped; a symlink at `path` gets only [`set_read_only`]. A folder on another device (a drive or share mounted inside) is left alone, its own mode included. A folder whose listing fails keeps what is in it, and the first such error is returned, naming the folder.
pub fn set_read_only_tree(path: &Path, on: bool) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let top = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(top) => top,
        Err(e) if not_a_dir(&e) => return set_read_only(path, on),
        Err(e) => return Err(e),
    };
    crate::readonly::set(&top, on)?;
    let dev = device_of(&top)?;
    let mut pending = Vec::new();
    let mut first = push_tree_entries(TreeDir::top(top), on, &mut pending).err();
    while let Some((parent, name)) = pending.pop() {
        let Some(dir) = open_sub_dir(&parent, &name, dev) else {
            continue;
        };
        if let Err(e) = crate::readonly::set(&dir.fd, on) {
            log::warn!("properties: could not set read-only: {e}");
        }
        if let Err(e) = push_tree_entries(dir, on, &mut pending) {
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}

/// An `O_DIRECTORY | O_NOFOLLOW` open's refusal of a file or a symlink: Linux answers a symlink with `ENOTDIR` or `ELOOP`.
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
}

impl TreeDir {
    fn top(fd: std::fs::File) -> TreeDir {
        TreeDir {
            fd,
            rel: PathBuf::new(),
        }
    }

    /// The folder at `path`, `top` or below it; None when that is no folder or cannot be opened.
    fn below(top: &Path, path: &Path) -> Option<TreeDir> {
        use crate::ops::at::{c_path, cwd, open_dir};
        let fd = open_dir(cwd(), &c_path(path).ok()?, false).ok()?;
        Some(TreeDir {
            fd: fd.into(),
            rel: path.strip_prefix(top).ok()?.to_path_buf(),
        })
    }

    /// The names in it; the error of a listing that fails names the folder.
    fn names(&self) -> std::io::Result<Vec<std::ffi::CString>> {
        use std::os::fd::AsFd;
        let entries = crate::ops::entries_at(self.fd.as_fd())
            .map_err(|e| crate::ops::in_tree(&self.rel, e))?;
        Ok(entries.into_iter().map(|(name, _)| name).collect())
    }
}

type PendingDir = (std::rc::Rc<TreeDir>, std::ffi::CString);

fn push_tree_entries(dir: TreeDir, on: bool, pending: &mut Vec<PendingDir>) -> std::io::Result<()> {
    let names = dir.names()?;
    let dir = std::rc::Rc::new(dir);
    for name in names {
        let Ok(mode) = mode_at(&dir.fd, &name) else {
            continue;
        };
        match mode & libc::S_IFMT {
            libc::S_IFDIR => pending.push((dir.clone(), name)),
            libc::S_IFLNK => {}
            _ => {
                if let Err(e) = set_read_only_at(&dir.fd, &name, on) {
                    log::warn!("properties: could not set read-only: {e}");
                }
            }
        }
    }
    Ok(())
}

fn device_of(file: &std::fs::File) -> std::io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(file.metadata()?.dev())
}

/// Folder `name` in `dir` for a tree walk that stays on device `dev`; None (logged) when it cannot
/// be opened or is on another device.
fn open_sub_dir(dir: &TreeDir, name: &std::ffi::CStr, dev: u64) -> Option<TreeDir> {
    use std::os::unix::ffi::OsStrExt;
    let sub = open_dir_at(&dir.fd, name)
        .inspect_err(|e| log::warn!("properties: could not open {name:?}: {e}"))
        .ok()?;
    match device_of(&sub) {
        Ok(d) if d == dev => Some(TreeDir {
            fd: sub,
            rel: dir.rel.join(std::ffi::OsStr::from_bytes(name.to_bytes())),
        }),
        Ok(_) => {
            log::info!("properties: {name:?} is another drive, left alone");
            None
        }
        Err(e) => {
            log::warn!("properties: could not read {name:?}: {e}");
            None
        }
    }
}

fn open_dir_at(dir: &std::fs::File, name: &std::ffi::CStr) -> std::io::Result<std::fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `dir` is an open fd and `name` a NUL-terminated string that
    // outlives the call.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `openat` returned a fresh fd that nothing else owns.
    Ok(unsafe { std::fs::File::from_raw_fd(fd) })
}

fn mode_at(dir: &std::fs::File, name: &std::ffi::CStr) -> std::io::Result<u32> {
    use std::os::fd::AsRawFd;
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `dir` is an open fd, `name` NUL-terminated, and `st` points
    // at room for one `stat`.
    let rc = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            st.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fstatat` returned 0, so it filled `st`.
    Ok(unsafe { st.assume_init() }.st_mode)
}

/// Write the Read-only attribute of `name` in `dir`, unless a link took its place since [`mode_at`].
fn set_read_only_at(dir: &std::fs::File, name: &std::ffi::CStr, on: bool) -> std::io::Result<()> {
    use std::os::fd::AsFd;
    let held = crate::ops::at::open_at(dir.as_fd(), name, libc::O_PATH | libc::O_NOFOLLOW)?;
    let held = std::fs::File::from(held);
    match held.metadata()?.is_symlink() {
        true => Err(std::io::Error::from_raw_os_error(libc::ELOOP)),
        false => crate::readonly::set(&held, on),
    }
}

/// Hide down a whole tree through `.hidden` lists, never a rename. Dotfiles are left alone and dotted folders not entered, so `.git` keeps what it had; `path` itself keeps its own rename. The walk goes by directory fd, never enters a link (`path` included) and stays on `path`'s device.
pub fn set_hidden_tree(path: &Path, hide: bool) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let top = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(top) => top,
        Err(e) if not_a_dir(&e) => return Ok(()),
        Err(e) => return Err(e),
    };
    let dev = device_of(&top)?;
    let mut pending = Vec::new();
    let mut first = list_entries(TreeDir::top(top), hide, &mut pending).err();
    while let Some((parent, name)) = pending.pop() {
        if let Some(dir) = open_sub_dir(&parent, &name, dev)
            && let Err(e) = list_entries(dir, hide, &mut pending)
        {
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}

fn list_entries(dir: TreeDir, hide: bool, pending: &mut Vec<PendingDir>) -> std::io::Result<()> {
    let names = dir.names()?;
    let dir = std::rc::Rc::new(dir);
    let mut shown: Vec<&std::ffi::CStr> = names
        .iter()
        .filter(|n| !n.to_bytes().starts_with(b"."))
        .map(|n| n.as_c_str())
        .collect();
    shown.sort();
    let bytes: Vec<&[u8]> = shown.iter().map(|n| n.to_bytes()).collect();
    let (add, remove) = if hide {
        (&bytes[..], &[][..])
    } else {
        (&[][..], &bytes[..])
    };
    let written = crate::hidden::edit_at(&dir.fd, add, remove)
        .inspect_err(|e| log::warn!("properties: could not write a folder's .hidden: {e}"));
    for name in shown {
        if mode_at(&dir.fd, name).is_ok_and(|m| m & libc::S_IFMT == libc::S_IFDIR) {
            pending.push((dir.clone(), name.to_owned()));
        }
    }
    written
}

pub fn attr_verbs(read_only: Option<bool>, hidden: Option<bool>) -> String {
    AttrMoves {
        read_only,
        ..Default::default()
    }
    .verbs(hidden)
}

/// The attribute changes besides Hidden (which renames and lists, see [`write_hidden`]); `None` leaves an attribute as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttrMoves {
    pub read_only: Option<bool>,
    /// A single file's Executable box; a folder's and a set's never move.
    pub executable: Option<bool>,
    pub backup: Option<bool>,
    pub index: Option<bool>,
    /// The choices of who can open or change it. They have their own "everything inside", which
    /// the `tree` of [`write_attrs`] leaves alone; with it, [`write_attrs`] writes them to files
    /// alone.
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

    /// An error where the item at `path` is not one the choices were picked for: none of these go
    /// to it then.
    pub fn check(&self, path: &Path) -> std::io::Result<()> {
        self.allow.as_ref().map_or(Ok(()), |p| p.check(path))
    }

    pub fn verbs(&self, hidden: Option<bool>) -> String {
        let one = |on: bool, what: &str| format!("{}set {what}", if on { "" } else { "un" });
        [
            self.read_only.map(attr_verb),
            hidden.map(|h| if h { "hide" } else { "unhide" }.to_string()),
            self.backup.map(|on| one(on, "archive")),
            self.index.map(|on| one(on, "index")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
    }
}

/// Write `moves` to `path`, and with `tree` to everything under it on its device (symlinks and mounted drives left alone). Every write is tried; the first failure is returned.
pub fn write_attrs(path: &Path, moves: &AttrMoves, tree: bool) -> std::io::Result<()> {
    let mut first = None;
    let mut note = |r: std::io::Result<()>| {
        if let Err(e) = r {
            log::warn!("properties: could not write an attribute: {e}");
            first.get_or_insert(e);
        }
    };
    if let Some(on) = moves.read_only {
        note(if tree {
            set_read_only_tree(path, on)
        } else {
            set_read_only(path, on)
        });
    }
    if let Some(on) = moves.executable {
        note(set_executable(path, on));
    }
    if let Some(picked) = moves.alone(path) {
        note(crate::rights::allow(path, picked));
    }
    let robots = [
        (crate::meta::BACKUP, moves.backup),
        (crate::meta::INDEX, moves.index),
    ];
    if robots.iter().any(|(_, m)| m.is_some()) {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;
        let dev = std::fs::metadata(path).map(|m| m.dev());
        let mut todo = vec![path.to_path_buf()];
        while let Some(p) = todo.pop() {
            for (name, on) in robots {
                if let Some(on) = on {
                    note(crate::meta::set_robots(&p, name, on));
                }
            }
            if !tree {
                continue;
            }
            let names = TreeDir::below(path, &p).map_or(Ok(Vec::new()), |dir| dir.names());
            for name in names.unwrap_or_else(|e| {
                note(Err(e));
                Vec::new()
            }) {
                let child = p.join(std::ffi::OsStr::from_bytes(name.to_bytes()));
                let here = std::fs::symlink_metadata(&child).is_ok_and(|m| {
                    !m.file_type().is_symlink() && dev.as_ref().is_ok_and(|&d| m.dev() == d)
                });
                if here {
                    todo.push(child);
                }
            }
        }
    }
    first.map_or(Ok(()), Err)
}

pub fn attr_verb(read_only: bool) -> String {
    if read_only {
        "set read-only".to_string()
    } else {
        "unset read-only".to_string()
    }
}

/// What [`write_set`] did: where each item is now, the renames Hidden made (old path first, then the
/// new one and the [`crate::undo::file_id`] of the item there), and the first failure.
#[derive(Clone, Debug, Default)]
pub struct SetWrite {
    pub now: Vec<PathBuf>,
    pub renames: Vec<(PathBuf, PathBuf, Option<crate::undo::FileId>)>,
    pub failed: Vec<(PathBuf, String)>,
    /// The Undo of the rights it gave or took.
    pub allowed: Vec<crate::undo::Undoable>,
    /// The folders that wait for their choices with everything inside ([`AttrMoves::whole`]).
    pub whole: Vec<PathBuf>,
    /// The items that keep what they had, by name, as [`crate::rights::Allowed`] has them.
    pub kept: Vec<(PathBuf, crate::rights::Kept)>,
}

/// A set's Properties OK or Apply: `moves` and Hidden's lists on every item. A failed write is logged and noted in [`SetWrite::failed`] and the rest go ahead. Blocks on the file system, so run it off the event loop.
pub fn write_set(
    paths: Vec<PathBuf>,
    moves: AttrMoves,
    hidden: Option<bool>,
    tree: bool,
) -> SetWrite {
    // One item is chosen by itself; among others a hidden one may be there with all the rest.
    let several = moves.allow.as_ref().filter(|_| paths.len() > 1);
    let mut out = SetWrite::default();
    let mut undos = Vec::new();
    for path in paths {
        if let Err(e) = moves.check(&path) {
            out.failed.push((path.clone(), reprisekit::ioerr::why(&e)));
            out.now.push(path);
            undos.push(None);
            continue;
        }
        let mut moves = moves.clone();
        if let Some(why) = several.and_then(|picked| picked.leaves(&path)) {
            // Picking "Can open and change" moved Read-only for the whole set.
            (moves.allow, moves.read_only) = (None, None);
            out.kept
                .push((path.file_name().unwrap_or_default().into(), why));
        }
        let whole = moves.whole(&path);
        let before = moves.before(&path);
        if let Err(e) = write_item(&path, &moves, hidden, tree) {
            out.failed.push((path.clone(), reprisekit::ioerr::why(&e)));
        }
        undos.push(before);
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
                        let id = crate::undo::file_id(&to);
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
        out.whole.extend(out.now.last().filter(|_| whole).cloned());
    }
    let undos = undos.iter().zip(&out.now);
    out.allowed = undos.filter_map(|(b, now)| b.as_ref()?.undo(now)).collect();
    out
}

/// Hidden's writes besides the item's own rename: a shown item leaves its folder's `.hidden`, and with `tree` the names under a folder go on or off its lists ([`set_hidden_tree`]).
pub fn write_hidden(path: &Path, hide: bool, tree: bool) -> std::io::Result<()> {
    let mut first = None;
    if !hide && let Err(e) = crate::hidden::unlist(path) {
        log::warn!("properties: could not show {}: {e}", path.display());
        first = Some(e);
    }
    if tree && let Err(e) = set_hidden_tree(path, hide) {
        log::warn!("properties: could not hide under {}: {e}", path.display());
        first.get_or_insert(e);
    }
    first.map_or(Ok(()), Err)
}

/// One item's attribute and Hidden writes; `tree` reaches under a real folder only, never through a symlink.
pub fn write_item(
    path: &Path,
    moves: &AttrMoves,
    hidden: Option<bool>,
    tree: bool,
) -> std::io::Result<()> {
    let tree = tree && is_real_dir(path);
    let lock = moves.read_only == Some(true);
    let before = AttrMoves {
        read_only: moves.read_only.filter(|_| !lock),
        ..moves.clone()
    };
    let mut first = write_attrs(path, &before, tree).err();
    if let Some(h) = hidden
        && let Err(e) = write_hidden(path, h, tree)
    {
        first.get_or_insert(e);
    }
    if lock {
        let last = AttrMoves {
            read_only: Some(true),
            ..Default::default()
        };
        if let Err(e) = write_attrs(path, &last, tree) {
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}

/// The name a Properties sheet's OK gives `path`, its Name field at `typed` (the name shown, `ext`
/// left off) and Hidden at `hidden`; `listed` when the folder's `.hidden` lists it. Left as shown,
/// the name keeps every byte and only gains or loses its leading dot; a retyped one goes through
/// [`crate::names::verdict`], whose refusal text is the error. `None` renames nothing.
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
    let shown = if dotted {
        stem.strip_prefix('.').unwrap_or(stem)
    } else {
        stem
    };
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

/// Files, folders, bytes and bytes on disk under `dir`, stopping with [`FolderTotals::partial`] set at `WALK_LIMIT` entries. Slow on a big tree with a cold cache; run it off the event loop.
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
                return Some(FolderTotals {
                    denied: true,
                    ..Default::default()
                });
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
    Some(FolderTotals {
        files,
        folders,
        size,
        on_disk,
        partial: shut,
        denied: false,
    })
}

/// The totals of the folders among `paths` together, a floor where one of them may not be opened;
/// None as soon as `stop` is set.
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

/// The MIME type's description from shared-mime-info (the untranslated `<comment>`), from the
/// first database folder ([`crate::apps::mime_dirs_home_last`]) that has it: a listing asks for
/// each type it shows. A zip is a compressed folder.
pub(crate) fn mime_description(mime: &str) -> std::io::Result<Option<String>> {
    mime_description_in(mime, &crate::apps::mime_dirs_home_last())
}

/// [`mime_description`] from the database folders `dirs`; a folder on a mount that failed the
/// read is the error when no folder has the description.
pub(crate) fn mime_description_in(mime: &str, dirs: &[PathBuf]) -> std::io::Result<Option<String>> {
    if mime == "application/zip" {
        return Ok(Some(tr!("compressed-folder")));
    }
    let mut failed = None;
    for dir in dirs {
        match std::fs::read_to_string(dir.join(format!("{mime}.xml"))) {
            Ok(text) => {
                if let Some(c) = comment_of(&text) {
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
    matches!(e.kind(), NotConnected | TimedOut) || e.raw_os_error() == Some(libc::EIO)
}

pub fn comment_of(xml: &str) -> Option<String> {
    xml.lines().find_map(|l| {
        let l = l.trim();
        let rest = l.strip_prefix("<comment>")?;
        let (c, _) = rest.split_once("</comment>")?;
        Some(c.to_string())
    })
}

pub fn generic_type_name(path: &Path) -> String {
    match path.extension().map(|e| e.to_string_lossy().to_uppercase()) {
        Some(ext) if !ext.is_empty() => tr!("props-generic-type", ext = ext),
        _ => tr!("props-generic-file"),
    }
}

/// The program registered as the default for `mime` in the mime-apps lists, in the spec's order (user config, applications dir; `<desktop>-mimeapps.list` before `mimeapps.list`). A type without its own program takes its nearest parent's default ([`default_in_lists`]).
pub fn default_app_entry<'a>(mime: &str, apps: &'a [AppEntry]) -> Option<&'a AppEntry> {
    default_app(mime, apps).map(|i| &apps[i])
}

/// The program that opens the file at `path` of type `mime` ([`Defaults::opener`]). Reads the lists
/// and the file.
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

/// A command that opens a path, and the desktop entry id it runs as (its app scope): the default
/// program's, None for Explorer.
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
        Opening {
            argv,
            app: Some(app.id.clone()),
            dir: app.path.clone(),
        }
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
        return Ok(Some(Opening {
            argv: apps::open_folder_argv(path),
            app: None,
            dir: None,
        }));
    }
    let mime = apps::mime_of_in(globs, path);
    opener(path, mime.as_deref(), apps)
        .map(|app| open_file(path, app, terminal))
        .transpose()
}

/// What a file's Open runs, given `found`, what [`open_in`] picked for `path`: that program,
/// else Explorer on the file's folder with the file selected, for a type no program opens or a
/// program whose `Exec=` is refused.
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
    Opening {
        argv: apps::open_location_argv(path),
        app: None,
        dir: None,
    }
}

pub fn default_app(mime: &str, apps: &[AppEntry]) -> Option<usize> {
    Defaults::read().default_app(mime, apps)
}

/// What a type's default program is looked up in: the mime-apps lists, and at lookup the type
/// tree ([`MimeTree::shared`]). A host reads the lists off its loop, as the user's lie under home,
/// and looks up on it; the read starts the tree's own, so a lookup does not wait on it.
#[derive(Clone, Debug, Default)]
pub struct Defaults {
    lists: Vec<MimeList>,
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
    pub fn from_lists(lists: Vec<MimeList>) -> Defaults {
        let own = lists.len();
        Defaults { lists, own }
    }

    /// Defaults over `lists`, each a text and its file; those in the folder `config` are the
    /// user's own.
    fn of(lists: Vec<(String, PathBuf)>, config: Option<&Path>) -> Defaults {
        let own = |(_, p): &&(String, PathBuf)| p.parent() == config;
        let parse = |(text, p): &(String, PathBuf)| MimeList {
            shipped: p.ends_with("reprise-mimeapps.list") && p.parent() != config,
            ..MimeList::parse(text)
        };
        Defaults {
            own: lists.iter().take_while(own).count(),
            lists: lists.iter().map(parse).collect(),
        }
    }

    /// [`Defaults::read`], or None when a list lies on a broken mount, for a host to keep its last
    /// read in place of one missing the user's choices.
    pub fn try_read() -> Option<Defaults> {
        MimeTree::shared();
        let lists = lists_unless_broken(&mimeapps_paths(), |p| std::fs::read_to_string(p))?;
        Some(Defaults::of(lists, reprisexdg::config_home().as_deref()))
    }

    /// [`default_app`] in these lists and tree.
    pub fn default_app(&self, mime: &str, apps: &[AppEntry]) -> Option<usize> {
        default_in_lists(&self.lists, &self.tree(), mime, apps)
    }

    /// The program that opens the file at `path` of type `mime`: for one of no type the one kept for
    /// its ending ([`apps::ending_type`]); for a script that opens as text
    /// ([`crate::program::is_script_to_read`]) the one for its type ([`script_app`]), else the text
    /// editor the user's own lists name, else Notepad; for any other file
    /// [`Defaults::default_app`]. Reads the file's first bytes.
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
            let editor = || chosen_in_lists(&self.lists[..self.own], &tree, "text/plain", apps);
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
        own_default_in_lists(&self.lists, &self.tree(), mime, apps)
    }

    /// [`chosen_default`] in these lists and tree.
    pub fn chosen_default(&self, mime: &str, apps: &[AppEntry]) -> Option<usize> {
        chosen_in_lists(&self.lists, &self.tree(), mime, apps)
    }

    pub fn tree(&self) -> std::sync::Arc<MimeTree> {
        MimeTree::shared()
    }

    /// [`default_type_in_lists`] in these lists and tree.
    pub fn default_type(&self, mime: &str, apps: &[AppEntry]) -> String {
        default_type_in_lists(&self.lists, &self.tree(), mime, apps)
    }

    /// [`removed_in_lists`] in these lists and tree.
    pub fn removed(&self, mime: &str, id: &apps::DesktopId) -> bool {
        removed_in_lists(&self.lists, &self.tree(), mime, id)
    }
}

/// Whether `lists` take `id` off `mime` (or an alias of it) under `[Removed Associations]`, no
/// list at or above naming it back ([`default_in_lists`]'s rule). A twin standing in for a default
/// asks this of [`default_type_in_lists`].
pub fn removed_in_lists(
    lists: &[MimeList],
    tree: &MimeTree,
    mime: &str,
    id: &apps::DesktopId,
) -> bool {
    removed_in(&refs(lists), &tree.names(mime), id.as_str())
}

/// Every mime-apps list a default is looked up in, in the spec's order, then each applications
/// folder's `mimeinfo.cache`, whether it exists or not.
pub fn mimeapps_paths() -> Vec<PathBuf> {
    let names: Vec<String> = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .filter(|d| !d.is_empty())
        .map(|d| format!("{}-mimeapps.list", d.to_lowercase()))
        .chain(std::iter::once("mimeapps.list".to_string()))
        .collect();
    let dirs: Vec<PathBuf> = reprisexdg::config_home()
        .into_iter()
        .chain(apps::default_dirs())
        .collect();
    let caches = apps::default_dirs()
        .into_iter()
        .map(|d| d.join("mimeinfo.cache"));
    (dirs.iter())
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .chain(caches)
        .collect()
}

/// The text of each of `paths` that `read` reads, with its path, or None when one fails as a broken network mount
/// does (`ENOTCONN`, `EIO`, `ESTALE`, `ETIMEDOUT`, and CIFS's `EHOSTDOWN` and `ECONNABORTED`). Any
/// other error counts as no list there.
fn lists_unless_broken(
    paths: &[PathBuf],
    read: impl Fn(&Path) -> std::io::Result<String>,
) -> Option<Vec<(String, PathBuf)>> {
    let mut lists = Vec::new();
    for p in paths {
        match read(p) {
            Ok(text) => lists.push((text, p.clone())),
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(
                        libc::ENOTCONN
                            | libc::EIO
                            | libc::ESTALE
                            | libc::ETIMEDOUT
                            | libc::EHOSTDOWN
                            | libc::ECONNABORTED
                    )
                ) =>
            {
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
        MimeList {
            ids,
            shipped: false,
        }
    }

    /// The ids `group`'s line for `mime` names, in its order.
    pub fn ids(&self, group: &str, mime: &str) -> &[String] {
        let key = (group.to_string(), mime.to_ascii_lowercase());
        self.ids.get(&key).map_or(&[], Vec::as_slice)
    }
}

/// [`default_app`] over `lists` (in precedence order) for a file of type `mime`. Walks the type's [`MimeTree::lineage`]: per type, first the `[Default Applications]` ids, then `[Added Associations]`, then the programs in `mimeinfo.cache`'s `[MIME Cache]` order, NoDisplay ones too, as GIO picks, then the first by name of those whose `MimeType=` names it. Every step skips a program a list's `[Removed Associations]` takes off the type, unless that list or one above it names it as added or default. Only a type with none goes on to its parent.
pub fn default_in_lists(
    lists: &[MimeList],
    tree: &MimeTree,
    mime: &str,
    apps: &[AppEntry],
) -> Option<usize> {
    default_step(lists, tree, mime, apps).map(|(i, _)| i)
}

/// The type of `mime`'s lineage that [`default_in_lists`] finds the default on, `mime` itself when
/// none has one: a twin standing in for the default is one the lists keep for that type.
pub fn default_type_in_lists(
    lists: &[MimeList],
    tree: &MimeTree,
    mime: &str,
    apps: &[AppEntry],
) -> String {
    default_step(lists, tree, mime, apps).map_or_else(|| mime.to_string(), |(_, step)| step)
}

/// [`default_in_lists`]'s pick and the lineage step it was found on.
fn default_step(
    lists: &[MimeList],
    tree: &MimeTree,
    mime: &str,
    apps: &[AppEntry],
) -> Option<(usize, String)> {
    let lists = refs(lists);
    let mut seen: Vec<String> = Vec::new();
    for step in tree.lineage(mime) {
        let canonical = tree.canonical(&step);
        if seen.contains(&canonical) {
            continue;
        }
        seen.push(canonical);
        if let Some(found) = default_of_names(&lists, &tree.names(&step), apps, |_| true) {
            return Some((found, step));
        }
    }
    None
}

fn refs(lists: &[MimeList]) -> Vec<&MimeList> {
    lists.iter().collect()
}

fn is_notepad(app: &AppEntry) -> bool {
    app.id.stem() == "reprise-notepad"
}

/// The program for a script of type `mime` that opens as text, for `mime` and then each script type
/// above it: the default a list names, else the first program with a window that declares it. One
/// that runs in a terminal opens a script only as a default. None for plain text, whose program is
/// the text editor.
fn script_app(
    lists: &[&MimeList],
    tree: &MimeTree,
    mime: &str,
    apps: &[AppEntry],
) -> Option<usize> {
    let shows =
        |a: &AppEntry| !a.terminal && !is_notepad(a) && !crate::program::is_wine_association(a);
    (tree.lineage(mime).iter().enumerate())
        .filter(|(i, step)| *i == 0 || crate::program::is_script_type(tree, step))
        .filter(|(_, step)| tree.canonical(step) != "text/plain")
        .find_map(|(_, step)| {
            let names = tree.names(step);
            listed_in(lists, "Default Applications", &names, apps, |_| true)
                .or_else(|| default_of_names(lists, &names, apps, shows))
        })
}

/// The program the lists name for one of `names` (a type and its aliases), else the first one a
/// `mimeinfo.cache` lists, else the first by name of the offered programs declaring one, of those
/// that `takes` lets through.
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
                    && a.mime_types
                        .iter()
                        .any(|m| names.contains(&m.to_ascii_lowercase()))
            })
            .min_by_key(|(_, a)| a.name.to_lowercase())
            .map(|(i, _)| i)
    };
    listed("Default Applications")
        .or_else(|| listed("Added Associations"))
        .or_else(cached)
        .or_else(declared)
}

/// Whether a list takes `id` off one of `names` under `[Removed Associations]` with no list at or
/// above it naming it back under `[Added Associations]` or `[Default Applications]`. A removal
/// reaches every program, whichever data dir holds its desktop file: a simpler reach than the
/// spec's per-directory one.
fn removed_in(lists: &[&MimeList], names: &[String], id: &str) -> bool {
    let names_it = |l: &MimeList, group| {
        names
            .iter()
            .any(|m| l.ids(group, m).iter().any(|i| i == id))
    };
    (lists.iter().enumerate()).any(|(at, l)| {
        names_it(l, "Removed Associations")
            && !lists[..=at]
                .iter()
                .any(|h| names_it(h, "Added Associations") || names_it(h, "Default Applications"))
    })
}

/// The first installed program a list's `group` names for one of `names`, in list order, that
/// `takes` lets through and [`removed_in`] does not take off.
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

/// [`Defaults::own_default_app`] over `lists`, as [`default_in_lists`] is to [`default_app`].
pub fn own_default_in_lists(
    lists: &[MimeList],
    tree: &MimeTree,
    mime: &str,
    apps: &[AppEntry],
) -> Option<usize> {
    default_of_names(&refs(lists), &tree.names(mime), apps, |_| true)
}

/// The program a mimeapps.list `[Default Applications]` line names for `mime` or an alias: a
/// default the user chose, where [`default_app`] also takes any program declaring the type.
pub fn chosen_default(mime: &str, apps: &[AppEntry]) -> Option<usize> {
    // None can be named, and the lists lie under home.
    if apps.is_empty() {
        return None;
    }
    let lists: Vec<MimeList> = mimeapps_paths()
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .map(|t| MimeList::parse(&t))
        .collect();
    chosen_in_lists(&lists, &MimeTree::shared(), mime, apps)
}

/// [`chosen_default`] over `lists`, as [`default_in_lists`] is to [`default_app`].
pub fn chosen_in_lists(
    lists: &[MimeList],
    tree: &MimeTree,
    mime: &str,
    apps: &[AppEntry],
) -> Option<usize> {
    let names = tree.names(mime);
    listed_in(&refs(lists), "Default Applications", &names, apps, |_| true)
}

/// Whether a file of `mime` gets Print: text, images and PDFs, when `lp` is installed.
pub fn prints(mime: Option<&str>, has_lp: bool) -> bool {
    mime.is_some_and(|m| {
        m.starts_with("text/") || m.starts_with("image/") || m == "application/pdf"
    }) && has_lp
}

/// The program Edit opens a file in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editor {
    /// Paint, through [`crate::program::paint_argv`].
    Paint,
    /// The default program for plain text.
    Text,
}

/// The photo types Paint opens but saves only under a new name.
const PHOTO_EXTS: [&str; 4] = ["heic", "heif", "tif", "tiff"];

/// Edit's program for the file at `path` of type `mime`: Paint for a picture of a type it saves
/// ([`StillKind::of_name`]) or a photo, the text editor for text; None when the file gets no Edit.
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

/// Make `edits` in the user's `mimeapps.list` ([`edit_defaults_in`]).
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

/// `text` with `edits` made in turn: `(mime, Some(id))` sets the default ([`with_default`]), `(mime, None)` drops the user's default ([`without_default`]).
pub fn with_edits(text: &str, edits: &[(String, Option<String>)]) -> String {
    edits
        .iter()
        .fold(text.to_string(), |t, (mime, id)| match id {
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
            !(in_defaults && t.split_once('=').is_some_and(|(k, _)| k.trim() == mime))
        })
        .collect();
    if kept.is_empty() {
        return String::new();
    }
    let mut s = kept.join("\n");
    s.push('\n');
    s
}

/// `text` with `mime=id` set under `[Default Applications]`: replaced where it exists, else added, the section created when missing.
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
        } else if in_defaults && t.split_once('=').is_some_and(|(k, _)| k.trim() == mime) {
            if !placed {
                out.push(line.clone());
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

/// The size text: "0 bytes" under a kilobyte, else three significant digits of KB / MB / GB, rounded up, then the byte count: "1.24 KB (1,260 bytes)".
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
    tr!(
        "size-with-bytes",
        size = short_size_floor(bytes),
        bytes = bytes
    )
}

/// `n` with its digits grouped as the locale groups them: "13,207,024,435".
pub fn thousands(n: u64) -> String {
    tr!("count", n = n)
}

/// "3 Files, 1 Folder"; "At least ..." when `partial` ([`FolderTotals::partial`]).
pub fn format_contains(files: u64, folders: u64, partial: bool) -> String {
    let partial = if partial { "yes" } else { "no" };
    tr!(
        "props-contains",
        files = files,
        folders = folders,
        partial = partial
    )
}

/// A formatted `size` worded as a floor when its walk stopped short ([`FolderTotals::partial`]).
pub fn at_least_size(size: String, partial: bool) -> String {
    if partial {
        tr!("props-size-at-least", size = size)
    } else {
        size
    }
}

/// The Properties sheet's date: "Today, September 10, 2026, 9:32:37 PM" (24-hour when `is_12h` is false).
pub fn format_time(secs: i64, is_12h: bool) -> String {
    long_date(secs, is_12h, true)
}

/// The same date without seconds, as the task pane's Details section writes it.
pub fn format_pane_time(secs: i64, is_12h: bool) -> String {
    long_date(secs, is_12h, false)
}

/// A local date's day number from 1970-01-01, so subtracting two gives the days between across month and year boundaries.
fn civil_day(t: &libc::tm) -> i64 {
    let (y, m, d) = (
        t.tm_year as i64 + 1900,
        t.tm_mon as i64 + 1,
        t.tm_mday as i64,
    );
    // March-based years, so a leap day falls at the end.
    let y = y - i64::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn long_date(secs: i64, is_12h: bool, seconds: bool) -> String {
    static TIME_LOCALE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let locale = TIME_LOCALE.get_or_init(crate::locale::time_locale);
    long_date_in(secs, now_secs(), is_12h, seconds, locale)
}

/// The long date ([`crate::locale::long_date`]) with "Today" or "Yesterday" for the weekday where
/// they apply at `now` and the UI words them in the language of `locale`, the LC_TIME locale,
/// then the clock. `seconds` adds `:%S`.
fn long_date_in(secs: i64, now: i64, is_12h: bool, seconds: bool, locale: &str) -> String {
    let then = crate::locale::localtime(secs);
    let today = crate::locale::localtime(now);
    let words = |id| crate::i18n::STRINGS.words_in(id, locale);
    // Days apart on the civil calendar rather than by seconds, so a DST shift cannot move a date across midnight.
    let named_day = match civil_day(&today) - civil_day(&then) {
        0 if words("date-today") => Some(tr!("date-today")),
        1 if words("date-yesterday") => Some(tr!("date-yesterday")),
        _ => None,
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
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests;
