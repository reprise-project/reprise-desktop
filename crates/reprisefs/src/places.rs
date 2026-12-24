//! Places: the freedesktop trash, the user's home-relative directories and
//! mounted removable drives.

use reprisekit::tr;
use std::collections::HashSet;
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// The freedesktop trash, `$XDG_DATA_HOME/Trash` (or `~/.local/share/Trash`), holding `files/` and `info/`.
pub fn trash_root() -> Option<PathBuf> {
    Some(reprisexdg::data_home()?.join("Trash"))
}

pub fn trash_dir() -> Option<PathBuf> {
    Some(trash_root()?.join("files"))
}

/// The folders to watch so the trash at `root` is seen filling, arriving and leaving: its files
/// folder (every entry), then each existing folder above it up to `root`'s parent, for the one
/// entry on the way down. A missing parent is stood in for by its nearest existing ancestor, so a
/// first trashing on a fresh account is seen.
pub fn trash_watches(root: &Path) -> Vec<(PathBuf, Option<OsString>)> {
    let files = root.join("files");
    let mut out = Vec::new();
    if files.is_dir() {
        out.push((files.clone(), None));
    }
    let mut child = files.as_path();
    while let Some(dir) = child.parent() {
        if dir.is_dir() {
            out.push((dir.to_path_buf(), child.file_name().map(OsString::from)));
            if !dir.starts_with(root) {
                break;
            }
        }
        child = dir;
    }
    out
}

/// Whether the trash's files folder has anything in it.
pub fn trash_empty(files: &Path) -> bool {
    match std::fs::read_dir(files) {
        Ok(mut rd) => rd.next().is_none(),
        Err(_) => true,
    }
}

/// `$XDG_CONFIG_HOME/user-dirs.dirs`, which names the user's folders.
pub fn user_dirs_file() -> PathBuf {
    reprisexdg::config_home()
        .unwrap_or_default()
        .join("user-dirs.dirs")
}

/// `XDG_<key>_DIR` from `$XDG_CONFIG_HOME/user-dirs.dirs`, else `$HOME/<fallback>`; `None` without a home.
pub fn user_dir(key: &str, fallback: &str) -> Option<PathBuf> {
    UserDirs::read().dir(key, fallback)
}

/// `user-dirs.dirs` as read once, so a host can read it off its loop ([`UserDirs::read`]) and
/// look its folders up on it. The default is the file not read: every folder at its fallback
/// under home.
#[derive(Clone, Debug)]
pub struct UserDirs {
    home: Option<PathBuf>,
    text: String,
}

impl UserDirs {
    pub fn read() -> UserDirs {
        let file = user_dirs_file();
        let text = std::fs::read_to_string(&file)
            .inspect_err(|e| log::debug!("{}: {e}", file.display()))
            .unwrap_or_default();
        UserDirs {
            text,
            ..UserDirs::default()
        }
    }

    /// [`user_dir`] in this read.
    pub fn dir(&self, key: &str, fallback: &str) -> Option<PathBuf> {
        let home = self.home.as_ref()?;
        Some(parse_user_dir(&self.text, home, key).unwrap_or_else(|| home.join(fallback)))
    }

    /// Folder `dir` as every window writes it, the address bar among them: home, Documents and the
    /// desktop folder by name, one on a share or phone by that one's name and the path below it
    /// ([`crate::netshare::shown_path`]), any other by its path.
    pub fn shown(&self, dir: &Path) -> String {
        let is = |key, fallback| self.dir(key, fallback).as_deref() == Some(dir);
        if self.home.as_deref() == Some(dir) {
            home_label()
        } else if is("DOCUMENTS", "Documents") {
            tr!("places-documents")
        } else if is("DESKTOP", "Desktop") {
            tr!("places-desktop")
        } else {
            crate::netshare::shown_path(dir)
        }
    }

    /// The user directories with their icon names, whether or not they exist, without a stat: the
    /// Start menus' document folders, and what a listing matches its folders against.
    pub fn document_dirs(&self) -> Vec<(PathBuf, &'static str)> {
        const DIRS: [(&str, &str, &str); 5] = [
            ("DOCUMENTS", "Documents", "folder-documents"),
            ("PICTURES", "Pictures", "folder-pictures"),
            ("MUSIC", "Music", "folder-music"),
            ("VIDEOS", "Videos", "folder-videos"),
            ("DOWNLOAD", "Downloads", "folder-download"),
        ];
        (DIRS.iter())
            .filter_map(|(key, fallback, icon)| Some((self.dir(key, fallback)?, *icon)))
            .collect()
    }

    /// [`special_folders`] in this read.
    pub fn special_folders(&self) -> Vec<(PathBuf, &'static str)> {
        let home = self.home.clone().map(|h| (h, "user-home"));
        let desktop = self.dir("DESKTOP", "Desktop").map(|d| (d, "user-desktop"));
        let shared = [
            ("TEMPLATES", "Templates", "folder-templates"),
            ("PUBLICSHARE", "Public", "folder-publicshare"),
        ];
        let shared = (shared.into_iter())
            .filter_map(|(key, fallback, icon)| Some((self.dir(key, fallback)?, icon)));
        (home.into_iter().chain(desktop))
            .chain(self.document_dirs())
            .chain(shared)
            .collect()
    }
}

impl Default for UserDirs {
    fn default() -> UserDirs {
        UserDirs {
            home: std::env::var_os("HOME").map(PathBuf::from),
            text: String::new(),
        }
    }
}

/// Where a program's file dialog opens with no folder of its own to start in: [`user_dir`]
/// `key` while it is a folder, else home, else `/`.
pub fn dialog_start(key: &str, fallback: &str) -> PathBuf {
    start_in(
        user_dir(key, fallback),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

/// [`dialog_start`] for a user folder `dir` and a home `home`.
pub fn start_in(dir: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    (dir.filter(|d| d.is_dir()))
        .or(home)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Where screenshots are saved: `Screenshots` in the Pictures folder when there is one, else in
/// home.
pub fn screenshots_dir() -> Option<PathBuf> {
    let pictures = user_dir("PICTURES", "Pictures").filter(|p| p.is_dir());
    screenshots_in(pictures, std::env::var_os("HOME").map(PathBuf::from))
}

/// [`screenshots_dir`] for a Pictures folder `pictures` and a home `home`.
pub fn screenshots_in(pictures: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    pictures.or(home).map(|d| d.join("Screenshots"))
}

pub fn parse_user_dir(text: &str, home: &Path, key: &str) -> Option<PathBuf> {
    let prefix = format!("XDG_{key}_DIR=");
    for line in text.lines() {
        let line = line.trim();
        let Some(value) = line.strip_prefix(prefix.as_str()) else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        let expanded = match value.strip_prefix("$HOME") {
            Some(rest) => format!("{}{}", home.display(), rest),
            None => value.to_string(),
        };
        let p = PathBuf::from(expanded);
        return if p.is_absolute() { Some(p) } else { None };
    }
    None
}

/// The folders a listing gives their own icon, home (`user-home`) first: every XDG user folder,
/// [`UserDirs::document_dirs`] among them.
/// Reads `user-dirs.dirs`, which blocks on a dead mount, so a host calls it off its loop.
pub fn special_folders() -> Vec<(PathBuf, &'static str)> {
    UserDirs::read().special_folders()
}

/// The name of the recently used files' place, in the places bar as in Start.
pub fn recent_label() -> String {
    tr!("places-recent")
}

/// The name of the place that lists the drives, `/` in a dialog.
pub fn computer_label() -> String {
    tr!("places-computer")
}

/// The folder path the Recent Items tile stands for. It is no real
/// folder (every listed folder is absolute): [`is_recent`] tells it apart and
/// `listing::dialog_rows` lists the recently used files for it.
pub const RECENT: &str = "recent:";

pub fn is_recent(p: &Path) -> bool {
    p == Path::new(RECENT)
}

/// The folder a dialog's Up goes to; None at `/` and in Recent Items.
pub fn dialog_parent(dir: &Path) -> Option<&Path> {
    if is_recent(dir) { None } else { dir.parent() }
}

pub fn dialog_label(dir: &Path) -> String {
    if is_recent(dir) {
        return recent_label();
    }
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.display().to_string())
}

/// What a Look in row stands for, which picks its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    Recent,
    Home,
    Computer,
    Drive(DriveKind),
    Folder,
}

/// One row of a dialog's Look in list ([`dialog_chain`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ChainLink {
    pub dir: PathBuf,
    pub label: String,
    pub depth: usize,
    pub kind: LinkKind,
}

/// A dialog's Look in rows for folder `dir`: Recent Items while it is shown, then Home, then
/// Computer (`/`) with each of `drives` under it as Computer lists them, hard disks first, by
/// [`Drive::name`]. The deepest of Home, a drive and `/` that holds `dir` gets the folders down to
/// `dir` beneath it, one level deeper each.
pub fn dialog_chain(dir: &Path, home: Option<&Path>, drives: &[Drive]) -> Vec<ChainLink> {
    let link = |dir: &Path, label: String, depth, kind| ChainLink {
        dir: dir.to_path_buf(),
        label,
        depth,
        kind,
    };
    let root = Path::new("/");
    let home = home.filter(|h| h.is_absolute() && *h != root);
    let holder = (home.iter().copied())
        .chain(drives.iter().map(|d| d.mount.as_path()))
        .chain([root])
        .filter(|base| dir.starts_with(base))
        .max_by_key(|base| base.components().count());
    let below = |base: &Path, depth: usize| -> Vec<ChainLink> {
        if holder != Some(base) {
            return Vec::new();
        }
        let mut at = base.to_path_buf();
        let rest = dir.strip_prefix(base).unwrap_or(Path::new(""));
        (rest.components().enumerate())
            .map(|(i, c)| {
                at.push(c);
                let label = c.as_os_str().to_string_lossy().into_owned();
                link(&at, label, depth + i, LinkKind::Folder)
            })
            .collect()
    };
    let mut rows = Vec::new();
    if is_recent(dir) {
        rows.push(link(dir, recent_label(), 0, LinkKind::Recent));
    } else if holder.is_none() {
        return vec![link(dir, dialog_label(dir), 0, LinkKind::Folder)];
    }
    if let Some(h) = home {
        rows.push(link(h, home_label(), 0, LinkKind::Home));
        rows.extend(below(h, 1));
    }
    rows.push(link(root, computer_label(), 0, LinkKind::Computer));
    // A drive mounted at `/` takes the folders under it.
    if !drives.iter().any(|d| d.mount == root) {
        rows.extend(below(root, 1));
    }
    let fixed = |d: &&Drive| d.kind().fixed();
    let ordered = drives
        .iter()
        .filter(fixed)
        .chain(drives.iter().filter(|d| !fixed(d)));
    for d in ordered {
        rows.push(link(&d.mount, d.name(), 1, LinkKind::Drive(d.kind())));
        rows.extend(below(&d.mount, 2));
    }
    rows
}

#[derive(Clone, Debug, PartialEq)]
pub struct DialogPlace {
    pub label: String,
    pub icon: &'static str,
    /// None without a home directory, or for a pinned folder that is not there: drawn greyed
    /// and never entered.
    pub dir: Option<PathBuf>,
    /// The folder a pinned tile stands for, there or not ([`crate::pins`]).
    pub pin: Option<crate::pins::Target>,
}

/// The home folder's name, its user's ([`crate::sysinfo::own_name`]): "Emma Kid's Home".
pub fn home_label() -> String {
    match crate::sysinfo::own_name() {
        Some(user) => tr!("places-home-of", user = user),
        None => tr!("places-home"),
    }
}

/// The icon names of [`dialog_places`]' tiles, in order, for a caller that needs no folders.
pub const DIALOG_PLACE_ICONS: [&str; 6] = [
    "document-open-recent",
    "user-home",
    "user-desktop",
    "folder-documents",
    "folder-download",
    "computer",
];

/// The Open and Save dialogs' places bar, top to bottom: Recent Items,
/// home ([`home_label`]), Desktop, Documents, Downloads and
/// Computer (`/`). Shared by every program's dialog and the compositor's
/// Browse. Without `recent` (`[privacy] recent_files = false`) the Recent
/// Items tile is greyed.
pub fn dialog_places(recent: bool) -> Vec<DialogPlace> {
    dialog_places_in(recent, &UserDirs::read())
}

/// [`dialog_places`] with the user folders `dirs` names.
pub fn dialog_places_in(recent: bool, dirs: &UserDirs) -> Vec<DialogPlace> {
    let tiles = [
        (recent_label(), recent.then(|| PathBuf::from(RECENT))),
        (home_label(), std::env::var_os("HOME").map(PathBuf::from)),
        (tr!("places-desktop"), dirs.dir("DESKTOP", "Desktop")),
        (tr!("places-documents"), dirs.dir("DOCUMENTS", "Documents")),
        (tr!("places-downloads"), dirs.dir("DOWNLOAD", "Downloads")),
        (computer_label(), Some(PathBuf::from("/"))),
    ];
    (tiles.into_iter().zip(DIALOG_PLACE_ICONS))
        .map(|((label, dir), icon)| DialogPlace {
            label,
            icon,
            dir,
            pin: None,
        })
        .collect()
}

/// [`dialog_places_in`] and then a tile for each of `pins`, greyed where its folder is not there
/// or its share is not among the connected `shares`.
/// A pin of a folder a built-in tile already shows (Ubuntu's default bookmarks name Documents and
/// Downloads) or of a bare server, which holds no file, is left out.
pub fn dialog_places_with(
    recent: bool,
    dirs: &UserDirs,
    pins: &[crate::pins::Pin],
    shares: &[crate::netshare::Share],
) -> Vec<DialogPlace> {
    use crate::pins::Target;
    let mut places = dialog_places_in(recent, dirs);
    let built_in: Vec<PathBuf> = places.iter().filter_map(|p| p.dir.clone()).collect();
    let new = pins
        .iter()
        .filter(|p| !matches!(&p.target, Target::Folder(dir) if built_in.contains(dir)))
        .filter(|p| !p.target.is_server());
    places.extend(new.map(|p| DialogPlace {
        label: p.label.clone(),
        icon: "folder",
        dir: match &p.target {
            Target::Folder(dir) => p.present.then(|| dir.clone()),
            Target::Uri(uri) => crate::netshare::folder_of(uri, shares),
        },
        pin: Some(p.target.clone()),
    }));
    places
}

/// Writable mount points under `/run/media/<user>` and `/media`, sorted by name.
/// Read-only mounts are left out rather than offered and failed, and so are
/// network mounts: a `stat` on a wedged one blocks the caller's loop. A folder
/// there that is no mount point (one left behind by an unmount) is no drive.
pub fn mounted_drives() -> Vec<PathBuf> {
    MountedDrives::new().current().to_vec()
}

/// [`mounted_drives`] for a long-lived process: `listed` walks the mount roots again only when the
/// mount table changed.
#[derive(Debug)]
pub struct MountedDrives {
    mounts_file: PathBuf,
    roots: Vec<PathBuf>,
    mounts: Option<Vec<u8>>,
    listed: Vec<PathBuf>,
    /// `listed` filtered by [`usable_drive`], None until `current` asks after a table change.
    drives: Option<Vec<PathBuf>>,
}

impl MountedDrives {
    pub fn new() -> MountedDrives {
        let mut roots = vec![PathBuf::from("/media")];
        if let Some(user) = std::env::var_os("USER") {
            roots.insert(0, PathBuf::from("/run/media").join(user));
        }
        MountedDrives::at("/proc/self/mounts".into(), roots)
    }

    pub fn at(mounts_file: PathBuf, roots: Vec<PathBuf>) -> MountedDrives {
        MountedDrives {
            mounts_file,
            roots,
            mounts: None,
            listed: Vec::new(),
            drives: None,
        }
    }

    /// The local mount points under the roots, sorted, before [`usable_drive`] looks at them:
    /// nothing here touches a drive, so a drive that never answers cannot hold it.
    pub fn listed(&mut self) -> &[PathBuf] {
        let mounts = std::fs::read(&self.mounts_file).unwrap_or_default();
        if self.mounts.as_ref() == Some(&mounts) {
            return &self.listed;
        }
        let remote = network_mounts(&mounts);
        let mounted: HashSet<PathBuf> = mount_table(&mounts).into_iter().map(|(p, _)| p).collect();
        self.listed = self
            .roots
            .iter()
            .filter_map(|r| std::fs::read_dir(r).ok())
            .flatten()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| mounted.contains(p) && !remote.contains(p))
            .collect();
        self.listed.sort();
        self.mounts = Some(mounts);
        self.drives = None;
        &self.listed
    }

    pub fn current(&mut self) -> &[PathBuf] {
        self.listed();
        let listed = &self.listed;
        self.drives
            .get_or_insert_with(|| listed.iter().filter(|p| usable_drive(p)).cloned().collect())
    }
}

/// Whether the mount point `top` is a folder this process may write to (`faccessat`, so not a
/// read-only mount or another owner's folder). It waits for as long as the drive does not answer.
pub fn usable_drive(top: &Path) -> bool {
    std::fs::metadata(top).is_ok_and(|m| m.is_dir()) && crate::ops::can_write(top)
}

/// The drives Computer lists ([`drives`], and the disk images opened) for a long-lived process,
/// without their sizes: `listed` reads them again only when the mount table changed. Nothing here
/// touches a drive's file system, so a drive that never answers cannot hold it.
#[derive(Debug, Default)]
pub struct ComputerDrives {
    mounts: Option<Vec<u8>>,
    drives: Vec<Drive>,
}

impl ComputerDrives {
    pub fn listed(&mut self) -> &[Drive] {
        let mounts = std::fs::read("/proc/self/mounts").unwrap_or_default();
        if self.mounts.as_ref() != Some(&mounts) {
            let label = |device: &str| disk_label(device).or_else(|| image_name(device));
            self.drives = drives_and_images(&mounts, &sys_removable, &label);
            self.mounts = Some(mounts);
        }
        &self.drives
    }
}

impl Default for MountedDrives {
    fn default() -> MountedDrives {
        MountedDrives::new()
    }
}

/// The mount points in `mounts` (a `/proc/mounts` table) on a network file system.
pub fn network_mounts(mounts: impl AsRef<[u8]>) -> HashSet<PathBuf> {
    mount_lines(mounts.as_ref())
        .filter(|(device, _, fs)| is_network(device, fs))
        .map(|(_, mount, _)| mount_path(mount))
        .collect()
}

/// Whether `path`, with no link left in it, is a share's root in `mounts` (a `/proc/mounts`
/// table): a network mount point, or a folder of gvfs's FUSE mount, which holds every share it
/// mounted as one folder each.
pub fn is_share_root(mounts: impl AsRef<[u8]>, path: &Path) -> bool {
    mount_lines(mounts.as_ref()).any(|(device, mount, fs)| {
        let mount = mount_path(mount);
        (is_network(device, &fs) && mount == path)
            || (fs == "fuse.gvfsd-fuse" && path.parent() == Some(&mount))
    })
}

/// Each mount point in `mounts` with its file system type, in table order, unescaped.
pub fn mount_table(mounts: &[u8]) -> Vec<(PathBuf, String)> {
    mount_lines(mounts)
        .map(|(_, mount, fs)| (mount_path(mount), fs))
        .collect()
}

/// A kernel file system type as people know the format: `vfat` is FAT; others keep their name.
pub fn fs_name(fs: &str) -> &str {
    match fs {
        "vfat" | "msdos" => "FAT",
        "exfat" => "exFAT",
        "ntfs" | "ntfs3" => "NTFS",
        fs => fs,
    }
}

/// The mount point of `points` ([`mount_table`]'s) that `path` lies under, by its name alone: `..`
/// is folded away and no link is followed, so nothing waits on a mount. `/` when none is.
pub fn mount_point_of(points: &[PathBuf], path: &Path) -> PathBuf {
    use std::path::Component;
    let mut named = PathBuf::from("/");
    for c in path.components() {
        match c {
            Component::Normal(n) => named.push(n),
            Component::ParentDir => {
                named.pop();
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    (points.iter())
        .filter(|m| named.starts_with(m))
        .max_by_key(|m| m.components().count())
        .cloned()
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Each mount point in `mounts` with its device, in table order, unescaped.
pub fn mount_devices(mounts: &[u8]) -> Vec<(PathBuf, String)> {
    mount_lines(mounts)
        .map(|(device, mount, _)| (mount_path(mount), mount_device(device)))
        .collect()
}

/// Whether `fs` can wait on a server, or is a kernel file system that never
/// holds the user's files (`proc`, `sysfs`, `autofs`...): a walk of every mount skips these.
pub fn unlisted_fs(fs: &str) -> bool {
    is_network_fs(fs)
        || matches!(
            fs,
            "proc"
                | "sysfs"
                | "devtmpfs"
                | "devpts"
                | "cgroup"
                | "cgroup2"
                | "securityfs"
                | "pstore"
                | "efivarfs"
                | "bpf"
                | "debugfs"
                | "tracefs"
                | "configfs"
                | "fusectl"
                | "mqueue"
                | "hugetlbfs"
                | "binfmt_misc"
                | "autofs"
                | "nsfs"
                | "selinuxfs"
                | "rpc_pipefs"
                | "squashfs"
        )
}

/// The device, mount point and file system fields of each line, still
/// escaped. The table is bytes: a mount point is any path the kernel accepts.
fn mount_lines(mounts: &[u8]) -> impl Iterator<Item = (&[u8], &[u8], String)> {
    mounts.split(|&b| b == b'\n').filter_map(|line| {
        let mut fields = line
            .split(u8::is_ascii_whitespace)
            .filter(|f| !f.is_empty());
        let (device, mount, fs) = (fields.next()?, fields.next()?, fields.next()?);
        Some((device, mount, String::from_utf8_lossy(fs).into_owned()))
    })
}

pub(crate) fn mount_path(field: &[u8]) -> PathBuf {
    PathBuf::from(OsString::from_vec(unescape_mount(field)))
}

/// Each mount point of device `dev` in `mountinfo` (`/proc/self/mountinfo`).
pub(crate) fn mount_points(mountinfo: &[u8], dev: u64) -> impl Iterator<Item = PathBuf> + '_ {
    let want = format!("{}:{}", libc::major(dev), libc::minor(dev));
    mountinfo.split(|&b| b == b'\n').filter_map(move |line| {
        let mut fields = line.split(|&b| b == b' ');
        let numbers = fields.nth(2)?;
        let mount = fields.nth(1)?;
        (numbers == want.as_bytes()).then(|| mount_path(mount))
    })
}

/// The mount point of the mount with id `id` (a line's first field, `statx`'s `stx_mnt_id`) in
/// `mountinfo`. Exact where a device number is not: every btrfs subvolume has a dev of its own.
pub(crate) fn mount_point_by_id(mountinfo: &[u8], id: u64) -> Option<PathBuf> {
    Some(mount_by_id(mountinfo, id)?.1)
}

/// [`mount_point_by_id`] with the device number of the mount's file system before it.
pub(crate) fn mount_by_id(mountinfo: &[u8], id: u64) -> Option<(u64, PathBuf)> {
    let want = id.to_string();
    mountinfo.split(|&b| b == b'\n').find_map(|line| {
        let mut fields = line.split(|&b| b == b' ');
        let mount_id = fields.next()?;
        let numbers = fields.nth(1)?;
        let mount = fields.nth(1)?;
        if mount_id != want.as_bytes() {
            return None;
        }
        let (major, minor) = std::str::from_utf8(numbers).ok()?.split_once(':')?;
        let dev = libc::makedev(major.parse().ok()?, minor.parse().ok()?);
        Some((dev, mount_path(mount)))
    })
}

/// The id of the mount that the mount with id `id` is mounted on, per `mountinfo`.
pub(crate) fn mount_parent_by_id(mountinfo: &[u8], id: u64) -> Option<u64> {
    let want = id.to_string();
    mountinfo.split(|&b| b == b'\n').find_map(|line| {
        let mut fields = line.split(|&b| b == b' ');
        let parent = (fields.next()? == want.as_bytes()).then(|| fields.next())??;
        std::str::from_utf8(parent).ok()?.parse().ok()
    })
}

/// What the mount with id `id` has mounted, per `mountinfo`: a device, or a share by its address.
pub(crate) fn mount_source_by_id(mountinfo: &[u8], id: u64) -> Option<String> {
    Some(mount_type_by_id(mountinfo, id)?.1)
}

/// [`mount_source_by_id`] with the file system's type before it.
pub(crate) fn mount_type_by_id(mountinfo: &[u8], id: u64) -> Option<(String, String)> {
    let want = id.to_string();
    mountinfo.split(|&b| b == b'\n').find_map(|line| {
        let mut fields = line.split(|&b| b == b' ');
        if fields.next()? != want.as_bytes() {
            return None;
        }
        // The optional fields before the dash vary in number.
        fields.find(|f| *f == b"-")?;
        let fs = String::from_utf8_lossy(fields.next()?).into_owned();
        let source = mount_path(fields.next()?);
        Some((fs, source.to_string_lossy().into_owned()))
    })
}

/// Whether the drive or share that folder `shown` was on is gone: nothing below the folder it was
/// mounted in is left. That is udisks' for a user's drives (`/run/media/USER`, `/media/USER`, or
/// the folder over it for a mount right there) or `gvfs` ([`crate::netshare::mounts_dir`]). `left`
/// is the nearest folder of the path still there, `mounted` whether it is a mount point.
pub fn mount_went(shown: &Path, left: &Path, mounted: bool, gvfs: &Path) -> bool {
    let media = |d: &Path| d == Path::new("/run/media") || d == Path::new("/media");
    let holder = (shown.ancestors().skip(1))
        .find(|&d| d == gvfs || media(d) || d.parent().is_some_and(media));
    holder.is_some_and(|h| h.starts_with(left) && (h != left || h == gvfs || !mounted))
}

/// The mount point of the udisks drive that `dir` is on. Outermost first, so that no look walks
/// through a mount that may not answer.
pub fn drive_root(dir: &Path) -> Option<PathBuf> {
    let mut at = drive_folders(dir);
    at.reverse();
    (at.into_iter().find(|d| crate::listing::is_mount_root(d))).map(Path::to_path_buf)
}

/// The folders at and above `dir` that udisks may have mounted a drive on, innermost first.
fn drive_folders(dir: &Path) -> Vec<&Path> {
    let media = |d: &Path| d == Path::new("/run/media") || d == Path::new("/media");
    (dir.ancestors())
        .filter(|d| d.ancestors().skip(1).take(2).any(media))
        .collect()
}

/// Whether `mount_point` is under `/run/media` or `/media`, where udisks mounts the drives a user
/// plugs in or opens.
pub(crate) fn drive_mount(mount_point: &Path) -> bool {
    mount_point.starts_with("/run/media") || mount_point.starts_with("/media")
}

/// Whether the mount with id `id` is a drive ([`drive_mount`]), per `mountinfo`. One the table
/// cannot place (no id, no table, no line for it) counts as a drive, so its data is flushed.
pub(crate) fn drive_mount_id(mountinfo: Option<&[u8]>, id: Option<u64>) -> bool {
    let (Some(info), Some(id)) = (mountinfo, id) else {
        return true;
    };
    mount_point_by_id(info, id).is_none_or(|point| drive_mount(&point))
}

/// Where the mount with id `id` is mounted when it is gvfs's FUSE mount, per `mountinfo`.
pub(crate) fn gvfs_root(mountinfo: &[u8], id: u64) -> Option<PathBuf> {
    let want = id.to_string();
    gvfs_mounts(mountinfo).find_map(|(id, root)| (id == want.as_bytes()).then_some(root))
}

/// The id and mount point of each gvfs FUSE mount `mountinfo` lists.
pub(crate) fn gvfs_mounts(mountinfo: &[u8]) -> impl Iterator<Item = (&[u8], PathBuf)> {
    mountinfo.split(|&b| b == b'\n').filter_map(|line| {
        let mut fields = line.split(|&b| b == b' ');
        let mount_id = fields.next()?;
        let mount = fields.nth(3)?;
        // The file system type follows the ` - ` that ends the optional fields.
        let at = line.windows(3).position(|w| w == b" - ")?;
        let fs = line[at + 3..].split(|&b| b == b' ').next()?;
        (fs == b"fuse.gvfsd-fuse").then(|| (mount_id, mount_path(mount)))
    })
}

/// The kernel names block devices in ASCII, so nothing is lost.
fn mount_device(field: &[u8]) -> String {
    String::from_utf8_lossy(&unescape_mount(field)).into_owned()
}

/// The file system type of the mount that holds every share gvfs mounted.
const GVFS_FS: &str = "fuse.gvfsd-fuse";

/// Whether a mount of `device` as `fs` can wait on a server. davfs2 mounts as plain `fuse` with
/// its URL as the device.
fn is_network(device: &[u8], fs: &str) -> bool {
    is_network_fs(fs)
        || fs == "fuse" && (device.starts_with(b"http://") || device.starts_with(b"https://"))
}

fn is_network_fs(fs: &str) -> bool {
    matches!(
        fs,
        "nfs"
            | "nfs4"
            | "cifs"
            | "smb3"
            | "afs"
            | "9p"
            | "ceph"
            | "glusterfs"
            | "ncpfs"
            | "afp"
            | "lustre"
    ) || matches!(
        fs,
        "fuse.sshfs"
            | "fuse.davfs"
            | "fuse.davfs2"
            | "fuse.gvfsd-fuse"
            | "fuse.rclone"
            | "fuse.s3fs"
            | "fuse.curlftpfs"
            | "fuse.smbnetfs"
            | "smbfs"
            | "lustre"
            | "beegfs"
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    pub mount: PathBuf,
    pub device: String,
    pub fs: String,
    pub label: Option<String>,
    pub removable: bool,
    pub optical: bool,
    pub total: u64,
    /// What an unprivileged caller may still use.
    pub free: u64,
    /// What files take, a file system's reserve for the root user not counted.
    pub used: u64,
    /// Another plugged-in drive in its list has the same label or kind ([`mark_twins`]).
    pub twin: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellPlace {
    Documents,
    Computer,
    Home,
    RecycleBin,
}

impl ShellPlace {
    pub fn tip(self) -> String {
        match self {
            ShellPlace::Documents => tr!("place-tip-documents"),
            ShellPlace::Computer => tr!("place-tip-computer"),
            ShellPlace::Home => tr!("place-tip-home"),
            ShellPlace::RecycleBin => tr!("place-tip-recycle-bin"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    Local,
    Removable,
    Optical,
    /// A share on another machine.
    Network,
    /// A server listing its shares.
    Server,
    /// A phone or camera gvfs reaches over MTP or PTP ([`crate::portable`]).
    Portable(Gadget),
}

/// What a portable device is, read off the icon gvfs gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Gadget {
    Phone,
    Camera,
    /// A media player, and an Android phone, which udev's rules mark as one.
    Player,
}

impl Gadget {
    pub fn from_icon(icon: &str) -> Gadget {
        if icon.contains("phone") {
            Gadget::Phone
        } else if icon.starts_with("camera") {
            Gadget::Camera
        } else {
            Gadget::Player
        }
    }
}

impl DriveKind {
    pub fn label(self) -> String {
        match self {
            DriveKind::Local => tr!("places-drive-local"),
            DriveKind::Removable => tr!("places-drive-removable"),
            DriveKind::Optical => tr!("places-drive-optical"),
            DriveKind::Network => tr!("places-drive-network"),
            DriveKind::Server => tr!("places-drive-server"),
            DriveKind::Portable(Gadget::Phone) => tr!("places-drive-phone"),
            DriveKind::Portable(Gadget::Camera) => tr!("places-drive-camera"),
            DriveKind::Portable(Gadget::Player) => tr!("places-drive-player"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            DriveKind::Local => "drive-harddisk",
            DriveKind::Removable => "drive-removable-media",
            DriveKind::Optical => "media-optical",
            DriveKind::Network => "folder-remote",
            DriveKind::Server => "network-server",
            DriveKind::Portable(Gadget::Phone) => "phone",
            DriveKind::Portable(Gadget::Camera) => "camera-photo",
            DriveKind::Portable(Gadget::Player) => "multimedia-player",
        }
    }

    /// A drive that stays put, a hard disk or a network drive: Computer groups it and the file
    /// dialog lists it before the removable ones.
    pub fn fixed(self) -> bool {
        matches!(self, DriveKind::Local | DriveKind::Network)
    }
}

impl Drive {
    /// A connected share as Computer lists it beside the disks, by its own name.
    pub fn of_share(share: &crate::netshare::Share) -> Drive {
        Drive {
            mount: share.path.clone(),
            device: String::new(),
            fs: GVFS_FS.into(),
            label: Some(share.name.clone()),
            removable: false,
            optical: false,
            total: 0,
            free: 0,
            used: 0,
            twin: false,
        }
    }

    pub fn kind(&self) -> DriveKind {
        if is_network(self.device.as_bytes(), &self.fs) {
            DriveKind::Network
        } else if self.optical {
            DriveKind::Optical
        } else if self.removable {
            DriveKind::Removable
        } else {
            DriveKind::Local
        }
    }

    /// The label or kind, then the mount point. A drive mounted where drives a user plugs in or
    /// opens are mounted goes by the label or kind alone, as the mount point repeats it; a
    /// [`Drive::twin`] adds its mount folder's name when that differs.
    pub fn name(&self) -> String {
        let label = self.short_name();
        let folder = self.mount.file_name().unwrap_or_default().to_string_lossy();
        let mount = match (self.plugged(), self.twin) {
            (true, true) if folder != label => folder,
            (true, _) => return label,
            (false, _) if self.fs == GVFS_FS => return label,
            (false, _) => self.mount.to_string_lossy(),
        };
        tr!(
            "places-drive-name",
            label = label,
            mount = mount.into_owned()
        )
    }

    fn short_name(&self) -> String {
        self.label.clone().unwrap_or_else(|| self.kind().label())
    }

    fn plugged(&self) -> bool {
        in_media(&self.mount)
    }
}

/// Whether `mount` is where udisks mounts the drives a user plugs in or opens.
fn in_media(mount: &Path) -> bool {
    mount.starts_with("/run/media") || mount.starts_with("/media")
}

/// Sets [`Drive::twin`] on each plugged-in drive of `drives` whose label or kind another one
/// shares, so the two names tell them apart.
pub fn mark_twins(drives: &mut [Drive]) {
    let names: Vec<Option<String>> = (drives.iter())
        .map(|d| d.plugged().then(|| d.short_name()))
        .collect();
    for (i, d) in drives.iter_mut().enumerate() {
        d.twin =
            names[i].is_some() && (names.iter().enumerate()).any(|(j, n)| j != i && *n == names[i]);
    }
}

/// The drive mounted at `mount`: one [`drives`] lists, or a block device mounted where udisks
/// mounts the drives a user plugs in or opens, such as a disk image's loop device, which
/// [`drives`] leaves out.
pub fn drive_at(mount: &Path) -> Option<Drive> {
    let mounts = std::fs::read("/proc/mounts").unwrap_or_default();
    // Only this drive is asked for its space: another may be asleep or not answering.
    let mut d = drive_at_in(&mounts, mount, &sys_removable, &disk_label, &|_| {
        Space::default()
    })?;
    let space = statvfs_space(mount).unwrap_or_default();
    (d.total, d.free, d.used) = (space.total, space.free, space.used);
    Some(d)
}

fn drive_at_in(
    mounts: &[u8],
    mount: &Path,
    sys_removable: &dyn Fn(&str) -> bool,
    labels: &dyn Fn(&str) -> Option<String>,
    stat: &dyn Fn(&Path) -> Space,
) -> Option<Drive> {
    let listed = drives_from(mounts, sys_removable, labels, stat);
    if let Some(d) = listed.into_iter().find(|d| d.mount == mount) {
        return Some(d);
    }
    let (device, fs) = (mount_lines(mounts))
        .filter(|(device, m, _)| device.starts_with(b"/dev/") && mount_path(m) == mount)
        .map(|(device, _, fs)| (mount_device(device), fs))
        .last()
        .filter(|_| in_media(mount))?;
    let Space { total, free, used } = stat(mount);
    Some(Drive {
        mount: mount.to_path_buf(),
        label: labels(&device),
        device,
        optical: fs == "iso9660" || fs == "udf",
        fs,
        removable: true,
        total,
        free,
        used,
        twin: false,
    })
}

/// [`drives_from`] and the disk images opened, which it leaves out with every other loop device.
fn drives_and_images(
    mounts: &[u8],
    sys_removable: &dyn Fn(&str) -> bool,
    labels: &dyn Fn(&str) -> Option<String>,
) -> Vec<Drive> {
    let mut drives = drives_from(mounts, sys_removable, labels, &|_| Space::default());
    let mut seen = HashSet::new();
    for (device, mount, _) in mount_lines(mounts) {
        if !device.starts_with(b"/dev/loop") || !in_media(&mount_path(mount)) {
            continue;
        }
        if seen.insert(device) {
            let image = drive_at_in(mounts, &mount_path(mount), sys_removable, labels, &|_| {
                Space::default()
            });
            drives.extend(image);
        }
    }
    mark_twins(&mut drives);
    drives
}

/// The file name of the disk image behind the loop device `device`, or behind the one it is a
/// partition of.
fn image_name(device: &str) -> Option<String> {
    let disk = resolve_disk(device.strip_prefix("/dev/")?);
    let file = loop_file(Path::new("/sys"), &disk)?;
    Some(file.file_name()?.to_string_lossy().into_owned())
}

/// The file on loop device `name` (`loop0`) as the kernel names it now: one that was deleted or
/// replaced ends in " (deleted)". `sys` is where sysfs is.
pub(crate) fn loop_file(sys: &Path, name: &str) -> Option<PathBuf> {
    let file = std::fs::read(sys.join("block").join(name).join("loop/backing_file")).ok()?;
    let file = file.strip_suffix(b"\n").unwrap_or(&file);
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(file)))
}

pub fn drives() -> Vec<Drive> {
    let mounts = std::fs::read("/proc/mounts").unwrap_or_default();
    drives_from(&mounts, &sys_removable, &disk_label, &|m| {
        statvfs_space(m).unwrap_or_default()
    })
}

fn sys_removable(basename: &str) -> bool {
    let disk = resolve_disk(basename);
    std::fs::read_to_string(format!("/sys/block/{disk}/removable")).is_ok_and(|s| s.trim() == "1")
}

/// The disk that owns `basename`: the parent of the `/sys/class/block/<basename>`
/// link target, `block` itself for a whole disk. Without `/sys`, [`disk_name`].
fn resolve_disk(basename: &str) -> String {
    match std::fs::read_link(format!("/sys/class/block/{basename}")) {
        Ok(target) => {
            match target
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
            {
                Some(name) if name != "block" => name.to_string(),
                _ => basename.to_string(),
            }
        }
        Err(_) => disk_name(basename),
    }
}

fn disk_label(device: &str) -> Option<String> {
    let dir = Path::new("/dev/disk/by-label");
    let target = Path::new(device).canonicalize().ok()?;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let link = entry.path();
        let Ok(dest) = std::fs::read_link(&link) else {
            continue;
        };
        let resolved = if dest.is_relative() {
            link.parent().map(|p| p.join(&dest)).unwrap_or(dest)
        } else {
            dest
        };
        if resolved.canonicalize().ok().as_deref() == Some(target.as_path()) {
            return Some(udev_unescape(&entry.file_name().to_string_lossy()));
        }
    }
    None
}

/// A `/dev/disk/by-label` name as the label reads: udev writes a space as `\x20`, a slash as
/// `\x2f` and other bytes it will not put in a name as `\xNN`.
fn udev_unescape(name: &str) -> String {
    let (b, mut out) = (name.as_bytes(), Vec::with_capacity(name.len()));
    let mut i = 0;
    while i < b.len() {
        let hex = (b.get(i..i + 4))
            .filter(|w| w.starts_with(b"\\x"))
            .and_then(|w| std::str::from_utf8(&w[2..]).ok())
            .filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit()))
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 4;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A file system's space in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Space {
    pub total: u64,
    /// What an unprivileged caller may still use.
    pub free: u64,
    /// What files take: the reserve for the root user, which `free` leaves out, is not counted.
    pub used: u64,
}

/// `(total, free)` bytes of [`statvfs_space`].
pub fn statvfs_totals(path: &Path) -> Option<(u64, u64)> {
    statvfs_space(path).map(|s| (s.total, s.free))
}

pub fn statvfs_space(path: &Path) -> Option<Space> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `c` is a valid NUL-terminated path and `buf` is a
    // correctly sized, writable `statvfs` that the call fills in.
    unsafe {
        let mut buf: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c.as_ptr(), &mut buf) != 0 {
            return None;
        }
        let (blocks, bfree, bavail) =
            (buf.f_blocks as u64, buf.f_bfree as u64, buf.f_bavail as u64);
        let bytes = |n: u64| n.saturating_mul(buf.f_frsize as u64);
        Some(Space {
            total: bytes(blocks),
            free: bytes(bavail),
            used: bytes(blocks.saturating_sub(bfree)),
        })
    }
}

/// `basename` with its partition number stripped (`sda2` -> `sda`,
/// `nvme0n1p2` -> `nvme0n1`). A whole disk ending in a digit (`sr0`) reads as
/// a partition, safe only because optical drives never reach `sys_removable`.
fn disk_name(basename: &str) -> String {
    if let Some(p_idx) = basename.rfind('p') {
        let (head, tail) = basename.split_at(p_idx);
        let tail = &tail[1..];
        if !tail.is_empty()
            && tail.bytes().all(|b| b.is_ascii_digit())
            && head.bytes().next_back().is_some_and(|b| b.is_ascii_digit())
        {
            return head.to_string();
        }
    }
    basename
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .to_string()
}

/// True for a device or file system Computer does not show: loopback,
/// ramdisk, zram and network-block devices, and squashfs, overlay, tmpfs and fuse mounts.
/// `fuseblk` is a disk driven through FUSE (ntfs-3g, exfat-fuse) and is shown.
fn is_pseudo(basename: &str, fs: &str) -> bool {
    const VIRTUAL_PREFIXES: [&str; 4] = ["loop", "ram", "zram", "nbd"];
    let virtual_device = VIRTUAL_PREFIXES.iter().any(|p| basename.starts_with(p));
    let virtual_fs =
        matches!(fs, "squashfs" | "overlay" | "tmpfs" | "fuse") || fs.starts_with("fuse.");
    virtual_device || virtual_fs
}

/// Undo `/proc/mounts`' octal escaping of space, tab, newline and backslash
/// (`\040`, `\011`, `\012`, `\134`) in a device or mount point field.
pub(crate) fn unescape_mount(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // Summed in u32: `\400` and up are not bytes, so any text passes through without overflow.
        let octal = |k: usize| (bytes[i + k] - b'0') as u32;
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1..i + 4].iter().all(|b| matches!(b, b'0'..=b'7'))
            && octal(1) * 64 + octal(2) * 8 + octal(3) <= 255
        {
            out.push((octal(1) * 64 + octal(2) * 8 + octal(3)) as u8);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// The drives in `mounts`: `/dev/` devices deduplicated by device (first
/// mount wins), minus `is_pseudo` ones. `sys_removable` answers for a device
/// basename, `labels` for a device and `stat` for a mount point. A mapper
/// device is never removable and an optical one always is. A `/` that is not
/// a block device (ZFS, NFS, a container's overlay) is added first, since
/// Computer is the only way into the file system.
pub fn drives_from(
    mounts: impl AsRef<[u8]>,
    sys_removable: &dyn Fn(&str) -> bool,
    labels: &dyn Fn(&str) -> Option<String>,
    stat: &dyn Fn(&Path) -> Space,
) -> Vec<Drive> {
    let mounts = mounts.as_ref();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (device_raw, mount_raw, fs) in mount_lines(mounts) {
        if !device_raw.starts_with(b"/dev/") {
            continue;
        }
        let device = mount_device(device_raw);
        if !seen.insert(device.clone()) {
            continue;
        }
        let basename = device.rsplit('/').next().unwrap_or(device.as_str());
        if is_pseudo(basename, &fs) {
            continue;
        }
        let is_mapper = device.starts_with("/dev/mapper/") || device.starts_with("/dev/dm-");
        let optical = fs == "iso9660" || fs == "udf" || basename.starts_with("sr");
        let removable = if is_mapper {
            false
        } else if optical {
            true
        } else {
            sys_removable(basename)
        };
        let mount = mount_path(mount_raw);
        let Space { total, free, used } = stat(&mount);
        let label = labels(&device);
        out.push(Drive {
            mount,
            device,
            fs,
            label,
            removable,
            optical,
            total,
            free,
            used,
            twin: false,
        });
    }
    // The Folders tree walks every absolute path up to `/`, so a root that failed the tests above is put back.
    if !out.iter().any(|d| d.mount == Path::new("/"))
        && let Some((device, fs)) = root_of(mounts)
    {
        let Space { total, free, used } = stat(Path::new("/"));
        out.insert(
            0,
            Drive {
                mount: PathBuf::from("/"),
                label: labels(&device),
                device,
                fs,
                // Nothing backing a root filesystem is removable.
                removable: false,
                optical: false,
                total,
                free,
                used,
                twin: false,
            },
        );
    }
    mark_twins(&mut out);
    out
}

/// The last device and file system `mounts` gives `/`: the initramfs writes a `rootfs` line that the real root mounts over.
fn root_of(mounts: &[u8]) -> Option<(String, String)> {
    mount_lines(mounts)
        .filter(|(_, mount, _)| unescape_mount(mount) == b"/")
        .map(|(device, _, fs)| (mount_device(device), fs))
        .last()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_is_mounted_one_or_two_folders_below_the_media_folder() {
        let of = |dir: &'static str| drive_folders(Path::new(dir));
        let stick = Path::new("/run/media/ann/STICK");
        let ann = Path::new("/run/media/ann");
        assert_eq!(of("/run/media/ann/STICK/a/b"), [stick, ann]);
        assert_eq!(of("/run/media/ann/STICK"), [stick, ann]);
        assert_eq!(of("/media/nas"), [Path::new("/media/nas")]);
        assert!(of("/run/media").is_empty());
        assert!(of("/home/ann/media/STICK").is_empty());
    }

    #[test]
    fn a_drive_or_share_went_when_nothing_is_left_below_the_folder_it_was_mounted_in() {
        let gvfs = Path::new("/run/user/1000/gvfs");
        let went = |shown: &str, left: &str, mounted| {
            mount_went(Path::new(shown), Path::new(left), mounted, gvfs)
        };
        let share = "/run/user/1000/gvfs/sftp:host=nas";
        assert!(went(&format!("{share}/a"), "/run/user/1000/gvfs", true));
        assert!(!went(&format!("{share}/a"), share, false));
        assert!(went("/run/media/ann/STICK/a", "/run/media/ann", false));
        assert!(went("/run/media/ann/STICK/a", "/run", true));
        assert!(!went(
            "/run/media/ann/STICK/a",
            "/run/media/ann/STICK",
            true
        ));
        assert!(went("/media/nas/Photos", "/media/nas", false));
        assert!(
            !went("/media/nas/Photos", "/media/nas", true),
            "a folder deleted on a server mounted right there"
        );
        assert!(
            !went("/home/ann/src/gvfs/daemon", "/home/ann/src/gvfs", false),
            "a folder that only has the name"
        );
    }

    #[test]
    fn a_dialog_starts_in_the_user_folder_else_home() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path().to_path_buf();
        let pictures = home.join("Pictures");
        let start = || start_in(Some(pictures.clone()), Some(home.clone()));
        assert_eq!(start(), home, "no Pictures folder yet");
        std::fs::create_dir(&pictures).expect("mkdir");
        assert_eq!(start(), pictures);
        assert_eq!(start_in(None, None), PathBuf::from("/"));
    }

    #[test]
    fn a_folder_is_written_by_its_name_or_its_path() {
        let dirs = UserDirs {
            home: Some("/home/u".into()),
            text: "XDG_DOCUMENTS_DIR=\"$HOME/Papers\"\n".into(),
        };
        let shown = |dir: &str| dirs.shown(Path::new(dir));
        assert_eq!(shown("/home/u"), home_label());
        assert_eq!(shown("/home/u/Papers"), "Documents");
        assert_eq!(shown("/home/u/Desktop"), "Desktop");
        for path in ["/home/u/Documents", "/home/u/Papers/Letters", "/srv"] {
            assert_eq!(shown(path), path);
        }
        let share = "/run/user/1000/gvfs/smb-share:server=nas,share=public";
        assert_eq!(shown(&format!("{share}/Letters")), "public on nas/Letters");
    }

    #[test]
    fn a_pin_of_a_folder_a_tile_shows_is_listed_once() {
        let home = PathBuf::from("/home/u");
        let dirs = UserDirs {
            home: Some(home.clone()),
            text: String::new(),
        };
        let pin = |dir: &str, label: &str| crate::pins::Pin {
            target: (&home.join(dir)).into(),
            label: label.into(),
            present: true,
        };
        let pins = [pin("Documents", "Documents"), pin("Music", "Music")];
        let places = dialog_places_with(true, &dirs, &pins, &[]);
        let pinned: Vec<&str> = places
            .iter()
            .filter(|p| p.pin.is_some())
            .map(|p| p.label.as_str())
            .collect();
        assert_eq!(pinned, ["Music"]);
        assert_eq!(places.len(), DIALOG_PLACE_ICONS.len() + 1);
    }

    #[test]
    fn a_udev_escaped_label_reads_as_written() {
        assert_eq!(udev_unescape("My\\x20Passport"), "My Passport");
        assert_eq!(udev_unescape("A\\x2fB"), "A/B");
        assert_eq!(udev_unescape("Caf\\xc3\\xa9"), "Café");
        assert_eq!(udev_unescape("plain\\x2"), "plain\\x2");
    }

    #[test]
    fn a_file_system_is_named_as_people_know_its_format() {
        let named = ["vfat", "exfat", "ntfs3", "btrfs"].map(fs_name);
        assert_eq!(named, ["FAT", "exFAT", "NTFS", "btrfs"]);
    }

    #[test]
    fn screenshots_go_under_pictures_else_home() {
        let pics = Some(PathBuf::from("/h/Pictures"));
        let home = Some(PathBuf::from("/h"));
        assert_eq!(
            screenshots_in(pics, home.clone()),
            Some(PathBuf::from("/h/Pictures/Screenshots"))
        );
        assert_eq!(
            screenshots_in(None, home),
            Some(PathBuf::from("/h/Screenshots"))
        );
        assert_eq!(screenshots_in(None, None), None);
    }

    #[test]
    fn a_mount_under_the_drive_roots_is_a_drive() {
        let info = b"36 1 8:2 / / rw - ext4 /dev/sda2 rw\n\
            90 36 8:17 / /run/media/u/STICK rw - vfat /dev/sdb1 rw\n\
            91 36 7:0 / /media/My\\040Disk rw - ext4 /dev/loop0 rw\n\
            92 36 8:3 / /home rw - ext4 /dev/sda3 rw\n\
            93 36 8:4 / /mediadata rw - ext4 /dev/sda4 rw\n";
        assert!(drive_mount_id(Some(info), Some(90)));
        assert!(drive_mount_id(Some(info), Some(91)));
        for id in [36, 92, 93] {
            assert!(!drive_mount_id(Some(info), Some(id)), "{id}");
        }
    }

    #[test]
    fn a_mount_is_found_by_its_id_where_btrfs_subvolumes_share_one_device() {
        let info = b"36 1 0:35 /@ / rw - btrfs /dev/vda3 rw\n\
            40 36 0:35 /@home /home rw - btrfs /dev/vda3 rw\n\
            95 36 0:61 / /run/media/u/My\\040SSD rw - btrfs /dev/sdb1 rw\n";
        let point = |id| mount_point_by_id(info, id);
        assert_eq!(point(36), Some(PathBuf::from("/")));
        assert_eq!(point(40), Some(PathBuf::from("/home")));
        assert_eq!(point(95), Some(PathBuf::from("/run/media/u/My SSD")));
        assert_eq!(
            point(3),
            None,
            "an id is matched whole, not as a prefix of 36"
        );
        assert_eq!(point(1), None, "the parent id is not the mount's");
        let dev = |id| mount_by_id(info, id).map(|(dev, _)| dev);
        assert_eq!(dev(36), Some(libc::makedev(0, 35)));
        assert_eq!(dev(40), dev(36));
        assert_ne!(dev(95), dev(36));
        let shared = b"95 36 0:61 / /mnt rw shared:4 - fuse.sshfs ann@nas:/my\\040files rw\n";
        let source = |info, id| mount_source_by_id(info, id);
        assert_eq!(source(info, 95).as_deref(), Some("/dev/sdb1"));
        assert_eq!(source(shared, 95).as_deref(), Some("ann@nas:/my files"));
        assert_eq!(source(info, 1), None);
        assert!(drive_mount(&point(95).unwrap()));
        assert!(!drive_mount(&point(40).unwrap()));
    }

    #[test]
    fn a_mount_the_table_cannot_place_counts_as_a_drive() {
        let info = &b"36 1 0:35 /@ / rw - btrfs /dev/vda3 rw\n\
            95 36 0:61 / /run/media/u/SSD rw - btrfs /dev/sdb1 rw\n"[..];
        assert!(!drive_mount_id(Some(info), Some(36)));
        assert!(drive_mount_id(Some(info), Some(95)));
        assert!(drive_mount_id(Some(info), Some(7)), "no line for the id");
        assert!(drive_mount_id(None, Some(36)), "no table");
        assert!(drive_mount_id(Some(info), None), "no mount id");
    }

    #[test]
    fn only_gvfs_fuse_mount_has_a_gvfs_root() {
        let info = b"36 1 8:2 / / rw - ext4 /dev/sda2 rw\n\
            30 245 0:3 / /run/user/1000/doc rw shared:417 - fuse.portal portal rw\n\
            350 245 0:72 / /run/user/1000/gvfs rw,nosuid shared:430 - fuse.gvfsd-fuse gvfsd-fuse rw\n\
            351 36 0:73 / /mnt/fuse.gvfsd-fuse rw - fuse.sshfs h:/ rw\n";
        assert_eq!(
            gvfs_root(info, 350),
            Some(PathBuf::from("/run/user/1000/gvfs"))
        );
        for id in [36, 30, 351, 99, 72] {
            assert_eq!(gvfs_root(info, id), None, "mount {id}");
        }
    }

    #[test]
    fn the_trash_is_watched_from_its_nearest_existing_folder() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join(".local/share");
        let root = data.join("Trash");
        let files = root.join("files");
        let at = |dir: &Path, name: Option<&str>| (dir.to_path_buf(), name.map(OsString::from));

        assert_eq!(
            trash_watches(&root),
            [at(home.path(), Some(".local"))],
            "no data folder yet: the home folder, for .local"
        );
        std::fs::create_dir_all(&data).unwrap();
        assert_eq!(
            trash_watches(&root),
            [at(&data, Some("Trash"))],
            "no trash yet: the data folder, for Trash"
        );
        std::fs::create_dir(&root).unwrap();
        assert_eq!(
            trash_watches(&root),
            [at(&root, Some("files")), at(&data, Some("Trash"))],
            "no files folder yet: the trash for it, the data folder for the trash leaving"
        );
        std::fs::create_dir(&files).unwrap();
        assert_eq!(
            trash_watches(&root),
            [
                at(&files, None),
                at(&root, Some("files")),
                at(&data, Some("Trash"))
            ],
        );
    }

    #[test]
    fn a_drive_is_named_and_iconed_by_what_it_is() {
        let mut d = Drive {
            mount: PathBuf::from("/"),
            device: "/dev/sda2".into(),
            fs: "ext4".into(),
            label: None,
            removable: false,
            optical: false,
            total: 0,
            free: 0,
            used: 0,
            twin: false,
        };
        assert_eq!(d.name(), "Local Disk (/)");
        assert_eq!(d.kind().icon(), "drive-harddisk");
        d.removable = true;
        assert_eq!(d.name(), "Removable Disk (/)");
        assert_eq!(d.kind().icon(), "drive-removable-media");
        d.optical = true;
        d.mount = PathBuf::from("/run/media/u/DVD");
        assert_eq!(d.name(), "CD Drive");
        assert_eq!(d.kind().icon(), "media-optical");
        d.label = Some("MYDVD".into());
        assert_eq!(d.name(), "MYDVD");
        d.mount = PathBuf::from("/mnt/dvd");
        assert_eq!(d.name(), "MYDVD (/mnt/dvd)");
    }

    #[test]
    fn plugged_in_drives_sharing_a_name_add_their_mount_folder() {
        let mounts = "/dev/sda1 / ext4 rw 0 0\n\
             /dev/sdb1 /run/media/u/STICK vfat rw 0 0\n\
             /dev/sdc1 /run/media/u/STICK1 vfat rw 0 0\n\
             /dev/sdd1 /run/media/u/1234-ABCD vfat rw 0 0\n\
             /dev/sde1 /run/media/u/5678-EF01 vfat rw 0 0\n\
             /dev/sdf1 /run/media/u/BACKUP vfat rw 0 0\n\
             /dev/sdg1 /mnt/backup ext4 rw 0 0\n";
        let labels = |d: &str| match d {
            "/dev/sdb1" | "/dev/sdc1" => Some("STICK".to_string()),
            "/dev/sdf1" | "/dev/sdg1" => Some("BACKUP".to_string()),
            _ => None,
        };
        let ds = drives_from(mounts, &|d| d != "sda1", &labels, &|_| Space::default());
        let names: Vec<String> = ds.iter().map(Drive::name).collect();
        assert_eq!(
            names,
            [
                "Local Disk (/)",
                "STICK",
                "STICK (STICK1)",
                "Removable Disk (1234-ABCD)",
                "Removable Disk (5678-EF01)",
                "BACKUP",
                "BACKUP (/mnt/backup)",
            ]
        );
    }

    #[test]
    fn a_path_lies_on_the_deepest_mount_point_its_name_is_under() {
        let mounts = b"\
/dev/sda1 / ext4 rw 0 0
u@h:/ /home/u/My\\040Box fuse.sshfs rw 0 0
/dev/sdb1 /home/u/My\\040Box/usb vfat rw 0 0
/dev/sdc1 /home/u/Mybox vfat rw 0 0
";
        let points: Vec<PathBuf> = mount_table(mounts).into_iter().map(|(m, _)| m).collect();
        let on = |p: &str| mount_point_of(&points, Path::new(p));
        assert_eq!(on("/home/u/My Box/a.png"), Path::new("/home/u/My Box"));
        assert_eq!(
            on("/home/u/My Box/usb/b/a.png"),
            Path::new("/home/u/My Box/usb")
        );
        assert_eq!(
            on("/home/u/My Boxes/a.png"),
            Path::new("/"),
            "whole names only"
        );
        assert_eq!(on("/home/u/My Box/../a.png"), Path::new("/"), "`..` folded");
        assert_eq!(mount_point_of(&[], Path::new("/a")), Path::new("/"));
    }

    #[test]
    fn network_mounts_names_the_remote_mount_points_unescaped() {
        let mounts = "\
/dev/sda1 / ext4 rw 0 0
server:/export /media/nas nfs4 rw 0 0
//box/share /run/media/u/My\\040Share cifs rw 0 0
sshfs#u@h:/ /media/ssh fuse.sshfs rw 0 0
/dev/sdb1 /media/usb vfat rw 0 0
https://dav.example.org/files /media/dav fuse rw 0 0
/dev/fuse /media/local fuse rw 0 0
";
        let remote = network_mounts(mounts);
        assert_eq!(remote.len(), 4);
        assert!(
            remote.contains(Path::new("/media/dav")),
            "davfs2 by its URL"
        );
        assert!(remote.contains(Path::new("/media/nas")));
        assert!(remote.contains(Path::new("/run/media/u/My Share")));
        assert!(remote.contains(Path::new("/media/ssh")));
        assert!(!remote.contains(Path::new("/media/usb")));
    }

    #[test]
    fn a_share_root_is_a_network_mount_point_or_a_gvfs_share_folder() {
        let mounts = "\
/dev/sda1 / ext4 rw 0 0
server:/export /media/nas nfs4 rw 0 0
gvfsd-fuse /run/user/1000/gvfs fuse.gvfsd-fuse rw 0 0
";
        let root = |p: &str| is_share_root(mounts, Path::new(p));
        assert!(root("/media/nas"));
        assert!(root(
            "/run/user/1000/gvfs/smb-share:server=nas,share=public"
        ));
        assert!(!root("/media/nas/photos"), "a folder in a share");
        assert!(!root(
            "/run/user/1000/gvfs/smb-share:server=nas,share=public/photos"
        ));
        assert!(root("/run/user/1000/gvfs"), "every share at once");
        assert!(!root("/home/u/nas"));
    }

    #[test]
    fn mounted_drives_walk_again_when_the_mount_table_changes() {
        let t = tempfile::tempdir().unwrap();
        let (root, table) = (t.path().join("media"), t.path().join("mounts"));
        std::fs::create_dir_all(root.join("STICK")).unwrap();
        let line =
            |dev: &str, name: &str| format!("{dev} {} vfat rw 0 0\n", root.join(name).display());
        let stick = line("/dev/sdb1", "STICK");
        std::fs::write(&table, &stick).unwrap();
        let mut drives = MountedDrives::at(table.clone(), vec![root.clone()]);
        assert_eq!(drives.current(), [root.join("STICK")]);
        std::fs::create_dir(root.join("CARD")).unwrap();
        assert_eq!(drives.current(), [root.join("STICK")]);
        std::fs::write(&table, stick.clone() + &line("/dev/sdc1", "CARD")).unwrap();
        assert_eq!(drives.current(), [root.join("CARD"), root.join("STICK")]);
        std::fs::write(&table, line("/dev/sdc1", "CARD")).unwrap();
        assert_eq!(
            drives.current(),
            [root.join("CARD")],
            "STICK unmounted; its folder is left behind"
        );
    }

    #[test]
    fn a_drive_counts_as_usable_only_when_this_user_may_write_to_it() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        assert!(usable_drive(t.path()));
        let file = t.path().join("file");
        std::fs::write(&file, "").unwrap();
        assert!(!usable_drive(&file), "a file is no drive");
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        assert!(
            !usable_drive(Path::new("/usr")),
            "a root-owned 0755 folder has the owner's write bit but is not this user's"
        );
        let shut = t.path().join("shut");
        std::fs::create_dir(&shut).unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(!usable_drive(&shut));
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn trash_empty_is_the_non_empty_bit_and_true_for_a_missing_folder() {
        let dir = std::env::temp_dir().join(format!("reprise-trash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(trash_empty(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(trash_empty(&dir));
        std::fs::write(dir.join("a"), "").unwrap();
        assert!(!trash_empty(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn drives_from_dedupes_by_device_and_flags_optical() {
        let mounts = "/dev/mapper/luks-x / btrfs rw 0 0\n\
             /dev/mapper/luks-x /home btrfs rw 0 0\n\
             /dev/sr0 /run/media/u/DVD iso9660 ro 0 0\n\
             tmpfs /tmp tmpfs rw 0 0\n";
        let ds = drives_from(mounts, &|_| false, &|_| None, &|_| Space {
            total: 100,
            free: 40,
            used: 50,
        });
        assert_eq!(ds.len(), 2);
        assert_eq!(ds[0].mount, PathBuf::from("/"));
        assert!(!ds[0].removable && !ds[0].optical);
        assert_eq!(ds[1].mount, PathBuf::from("/run/media/u/DVD"));
        assert!(ds[1].optical);
        assert!(ds[1].removable);
        assert_eq!(ds[1].total, 100);
        assert_eq!(ds[1].free, 40);
    }

    #[test]
    fn drives_from_asks_removable_by_full_device_basename() {
        let mounts = "/dev/sda2 / ext4 rw 0 0\n/dev/nvme0n1p2 /boot vfat rw 0 0\n";
        let asked = std::cell::RefCell::new(Vec::new());
        let sys_removable = |d: &str| {
            asked.borrow_mut().push(d.to_string());
            false
        };
        drives_from(mounts, &sys_removable, &|_| None, &|_| Space::default());
        assert_eq!(asked.into_inner(), vec!["sda2", "nvme0n1p2"]);
    }

    #[test]
    fn drives_from_never_asks_removable_for_optical() {
        let mounts = "/dev/sr0 /run/media/u/DVD iso9660 ro 0 0\n";
        let asked = std::cell::RefCell::new(Vec::new());
        let sys_removable = |d: &str| {
            asked.borrow_mut().push(d.to_string());
            false
        };
        let ds = drives_from(mounts, &sys_removable, &|_| None, &|_| Space::default());
        assert!(ds[0].removable);
        assert!(asked.into_inner().is_empty());
    }

    #[test]
    fn drives_from_excludes_loop_and_pseudo_file_systems() {
        let mounts = "/dev/loop0 /snap/core/1 squashfs ro 0 0\n\
             /dev/sda1 / ext4 rw 0 0\n";
        let ds = drives_from(mounts, &|_| false, &|_| None, &|_| Space::default());
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0].mount, PathBuf::from("/"));
    }

    #[test]
    fn an_opened_disk_image_is_listed_with_the_drives_and_a_system_one_is_not() {
        let mounts = b"/dev/sda1 / ext4 rw 0 0\n/dev/loop0 /snap/core/1 squashfs ro 0 0\n\
             /dev/loop1p1 /run/media/u/DISC iso9660 ro 0 0\n\
             /dev/loop1p1 /run/media/u/DISC1 iso9660 ro 0 0\n\
             /dev/sdb1 /run/media/u/Tools vfat rw 0 0\n\
             /dev/loop2 /media/u/Tools1 vfat rw 0 0\n";
        let label = |device: &str| match device {
            "/dev/sda1" => None,
            "/dev/loop1p1" => Some("disc.iso".into()),
            _ => Some("Tools".into()),
        };
        let drives = drives_and_images(mounts, &|d| d == "sdb1", &label);
        let named: Vec<_> = drives.iter().map(|d| (d.name(), d.kind())).collect();
        assert_eq!(
            named,
            [
                ("Local Disk (/)".into(), DriveKind::Local),
                ("Tools".into(), DriveKind::Removable),
                ("disc.iso".into(), DriveKind::Optical),
                ("Tools (Tools1)".into(), DriveKind::Removable),
            ]
        );
    }

    #[test]
    fn an_opened_disk_image_is_the_drive_at_its_mount_and_a_system_one_is_not() {
        let mounts = b"/dev/sda1 / ext4 rw 0 0\n/dev/loop0 /run/media/u/IMG vfat rw 0 0\n\
             /dev/loop1 /snap/core/1 squashfs ro 0 0\n";
        let at = |m: &str| {
            drive_at_in(mounts, Path::new(m), &|_| false, &|_| None, &|_| Space {
                total: 64,
                free: 16,
                used: 48,
            })
        };
        let img = at("/run/media/u/IMG").expect("the image");
        assert_eq!(
            (img.device.as_str(), img.fs.as_str()),
            ("/dev/loop0", "vfat")
        );
        assert!(img.removable && (img.total, img.free) == (64, 16));
        assert_eq!(at("/").map(|d| d.device), Some("/dev/sda1".into()));
        assert_eq!(at("/snap/core/1"), None);
        assert_eq!(at("/run/media/u"), None);
    }

    #[test]
    fn drives_from_lists_a_fuseblk_disk_and_leaves_other_fuse_mounts_out() {
        let mounts = "/dev/sda1 / ext4 rw 0 0\n\
             /dev/sdb1 /run/media/u/WIN fuseblk rw 0 0\n\
             /dev/sdc1 /mnt/share fuse.sshfs rw 0 0\n\
             /dev/sdd1 /mnt/raw fuse rw 0 0\n";
        let ds = drives_from(mounts, &|d| d == "sdb1", &|_| None, &|_| Space::default());
        let listed: Vec<_> = ds
            .iter()
            .map(|d| (d.mount.as_path(), d.removable))
            .collect();
        assert_eq!(
            listed,
            [
                (Path::new("/"), false),
                (Path::new("/run/media/u/WIN"), true)
            ]
        );
    }

    /// A root that is not a block device (a ZFS pool, an NFS server, a
    /// container's `overlay`) still reaches Computer.
    #[test]
    fn drives_from_lists_a_root_that_is_not_a_block_device() {
        let mounts = "overlay / overlay rw 0 0\n\
             tmpfs /tmp tmpfs rw 0 0\n\
             zroot/home /home zfs rw 0 0\n";
        let ds = drives_from(mounts, &|_| false, &|_| None, &|_| Space {
            total: 100,
            free: 40,
            used: 50,
        });
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0].mount, PathBuf::from("/"));
        assert_eq!(ds[0].device, "overlay");
        assert_eq!(ds[0].fs, "overlay");
        assert!(!ds[0].removable && !ds[0].optical);
        assert_eq!((ds[0].total, ds[0].free, ds[0].used), (100, 40, 50));

        let ds = drives_from("srv:/root / nfs4 rw 0 0\n", &|_| false, &|_| None, &|_| {
            Space::default()
        });
        assert_eq!(ds[0].kind(), DriveKind::Network, "an NFS root");
        assert_eq!(ds[0].name(), "Network Drive (/)");
    }

    /// `/proc/mounts` can name `/` twice (the initramfs `rootfs` line, then the
    /// real root): the list gets one root, a block device preferred to the placeholder.
    #[test]
    fn drives_from_lists_the_root_once_when_mounts_names_it_twice() {
        let ds = drives_from(
            "rootfs / rootfs rw 0 0\n/dev/sda1 / ext4 rw 0 0\n",
            &|_| false,
            &|_| None,
            &|_| Space::default(),
        );
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0].device, "/dev/sda1");

        // With no block device to prefer, the line that replaced the placeholder counts.
        let ds = drives_from(
            "rootfs / rootfs rw 0 0\nzroot/ROOT/default / zfs rw 0 0\n",
            &|_| false,
            &|_| None,
            &|_| Space::default(),
        );
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0].device, "zroot/ROOT/default");
    }

    #[test]
    fn drives_from_unescapes_octal_sequences_in_mount() {
        let mounts = "/dev/sdb1 /run/media/u/My\\040Disk vfat rw 0 0\n";
        let ds = drives_from(mounts, &|_| true, &|_| None, &|_| Space::default());
        assert_eq!(ds[0].mount, PathBuf::from("/run/media/u/My Disk"));
    }

    #[test]
    fn unescape_mount_handles_all_four_escapes() {
        assert_eq!(unescape_mount(b"My\\040Disk"), b"My Disk");
        assert_eq!(unescape_mount(b"a\\011b"), b"a\tb");
        assert_eq!(unescape_mount(b"a\\012b"), b"a\nb");
        assert_eq!(unescape_mount(b"a\\134b"), b"a\\b");
        assert_eq!(unescape_mount(b"/dev/sda1"), b"/dev/sda1");
        assert_eq!(unescape_mount(b"a\\777b"), b"a\\777b");
        assert_eq!(unescape_mount(b"a\\377b"), b"a\xffb");
    }

    #[test]
    fn drives_from_keeps_a_mount_point_that_is_not_utf8() {
        let ds = drives_from(
            b"/dev/sdb1 /run/media/u/Caf\xe9 vfat rw 0 0\n",
            &|_| true,
            &|_| None,
            &|_| Space::default(),
        );
        let mount = PathBuf::from(OsString::from_vec(b"/run/media/u/Caf\xe9".to_vec()));
        assert_eq!(ds[0].mount, mount);
    }

    /// A table naming a non-UTF-8 path is still read, so the network mount in it stays out of the walk.
    #[test]
    fn mounted_drives_skip_a_network_mount_in_a_table_that_is_not_utf8() {
        let t = tempfile::tempdir().unwrap();
        let (root, table) = (t.path().join("media"), t.path().join("mounts"));
        std::fs::create_dir_all(root.join("NAS")).unwrap();
        std::fs::create_dir_all(root.join("STICK")).unwrap();
        let mut text = b"/dev/sdb1 /media/Caf\xe9 vfat rw 0 0\n".to_vec();
        text.extend_from_slice(
            format!("srv:/x {} nfs4 rw 0 0\n", root.join("NAS").display()).as_bytes(),
        );
        text.extend_from_slice(
            format!("/dev/sdc1 {} vfat rw 0 0\n", root.join("STICK").display()).as_bytes(),
        );
        std::fs::write(&table, text).unwrap();
        let mut drives = MountedDrives::at(table, vec![root.clone()]);
        assert_eq!(drives.current(), [root.join("STICK")]);
    }

    #[test]
    fn disk_name_strips_common_partition_suffixes() {
        assert_eq!(disk_name("sda2"), "sda");
        assert_eq!(disk_name("nvme0n1p2"), "nvme0n1");
        assert_eq!(disk_name("mmcblk0p1"), "mmcblk0");
    }

    #[test]
    fn dialog_places_run_recent_home_desktop_documents_downloads_computer() {
        let places = dialog_places(true);
        let labels: Vec<&str> = places.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels[0], "Recent Items");
        assert!(labels[1].ends_with("Home"), "the home tile is second");
        assert_eq!(
            labels[2..],
            ["Desktop", "Documents", "Downloads", "Computer"]
        );
        assert!(is_recent(places[0].dir.as_deref().unwrap()));
        assert_eq!(
            dialog_places(false)[0].dir,
            None,
            "recent_files = false greys it"
        );
        assert_eq!(
            dialog_parent(Path::new(RECENT)),
            None,
            "Up is greyed in Recent"
        );
        assert_eq!(
            places[5].dir.as_deref(),
            Some(Path::new("/")),
            "Computer is /"
        );
    }

    #[test]
    fn look_in_hangs_the_shown_folders_parents_under_home_computer_or_its_drive() {
        let home = Some(Path::new("/home/u"));
        let mounts = "/dev/sdb1 /run/media/u/STICK vfat rw 0 0\n\
             /dev/sda2 / ext4 rw 0 0\n\
             /dev/sda1 /boot vfat rw 0 0\n";
        let removable = |b: &str| b.starts_with("sdb");
        let label = |d: &str| (d == "/dev/sdb1").then(|| "STICK".to_string());
        let drives = drives_from(mounts, &removable, &label, &|_| Space::default());
        let rows = |dir: &str| -> Vec<(String, usize, LinkKind)> {
            (dialog_chain(Path::new(dir), home, &drives).into_iter())
                .map(|l| (l.dir.display().to_string(), l.depth, l.kind))
                .collect()
        };
        let row = |dir: &str, depth, kind| (dir.to_string(), depth, kind);
        use LinkKind::*;
        let (disk, stick) = (Drive(DriveKind::Local), Drive(DriveKind::Removable));
        assert_eq!(
            rows("/home/u/Documents/Letters"),
            [
                row("/home/u", 0, Home),
                row("/home/u/Documents", 1, Folder),
                row("/home/u/Documents/Letters", 2, Folder),
                row("/", 0, Computer),
                row("/", 1, disk),
                row("/boot", 1, disk),
                row("/run/media/u/STICK", 1, stick),
            ],
            "Computer's drives, hard disks first"
        );
        assert_eq!(
            rows("/usr/share"),
            [
                row("/home/u", 0, Home),
                row("/", 0, Computer),
                row("/", 1, disk),
                row("/usr", 2, Folder),
                row("/usr/share", 3, Folder),
                row("/boot", 1, disk),
                row("/run/media/u/STICK", 1, stick),
            ],
            "the folders under / hang off its drive"
        );
        assert_eq!(
            rows("/run/media/u/STICK/photos"),
            [
                row("/home/u", 0, Home),
                row("/", 0, Computer),
                row("/", 1, disk),
                row("/boot", 1, disk),
                row("/run/media/u/STICK", 1, stick),
                row("/run/media/u/STICK/photos", 2, Folder),
            ]
        );
        assert_eq!(rows("/"), rows("/home/u"), "Home and / add no folders");
        assert_eq!(
            rows(RECENT)[..2],
            [row(RECENT, 0, Recent), row("/home/u", 0, Home)]
        );
        let labels: Vec<String> = dialog_chain(Path::new("/home/u/x"), home, &drives)
            .into_iter()
            .map(|l| l.label)
            .collect();
        assert_eq!(
            labels[1..],
            [
                "x",
                "Computer",
                "Local Disk (/)",
                "Local Disk (/boot)",
                "STICK"
            ],
            "named as Computer names them"
        );
        assert!(labels[0].ends_with("Home"), "got {}", labels[0]);
        assert_eq!(
            (dialog_chain(Path::new("/usr"), home, &[]).into_iter())
                .map(|l| (l.dir.display().to_string(), l.depth))
                .collect::<Vec<_>>(),
            [
                ("/home/u".to_string(), 0),
                ("/".to_string(), 0),
                ("/usr".to_string(), 1)
            ],
            "with no drive read, the folders hang off Computer"
        );
    }

    #[test]
    fn special_folders_hold_every_user_folder_with_home_first() {
        let dirs = UserDirs {
            home: Some(PathBuf::from("/home/u")),
            text: "XDG_DESKTOP_DIR=\"$HOME/Asztal\"\n".into(),
        };
        let specials = dirs.special_folders();
        let icon = |p: &str| {
            (specials.iter())
                .find(|(d, _)| *d == Path::new(p))
                .map(|(_, i)| *i)
        };
        assert_eq!(specials[0], (PathBuf::from("/home/u"), "user-home"));
        assert_eq!(icon("/home/u/Asztal"), Some("user-desktop"));
        assert_eq!(icon("/home/u/Documents"), Some("folder-documents"));
        assert_eq!(icon("/home/u/Templates"), Some("folder-templates"));
        assert_eq!(icon("/home/u/Public"), Some("folder-publicshare"));
        assert_eq!(specials.len(), 9);
    }

    #[test]
    fn parse_user_dir_expands_home_and_quotes() {
        let home = Path::new("/home/u");
        let text =
            "# comment\nXDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\nXDG_DESKTOP_DIR=\"$HOME/Asztal\"\n";
        assert_eq!(
            parse_user_dir(text, home, "DESKTOP"),
            Some(PathBuf::from("/home/u/Asztal"))
        );
        assert_eq!(
            parse_user_dir(text, home, "DOWNLOAD"),
            Some(PathBuf::from("/home/u/Downloads"))
        );
        assert_eq!(
            parse_user_dir("XDG_DESKTOP_DIR=\"/srv/desk\"\n", home, "DESKTOP"),
            Some(PathBuf::from("/srv/desk"))
        );
        assert_eq!(
            parse_user_dir("XDG_DOWNLOAD_DIR=\"$HOME/x\"\n", home, "DESKTOP"),
            None
        );
        assert_eq!(
            parse_user_dir("XDG_DESKTOP_DIR=\"desk\"\n", home, "DESKTOP"),
            None
        );
    }
}
