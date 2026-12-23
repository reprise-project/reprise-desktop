//! What takes a folder's space: [`Scan`] counts it on a pool of threads into a [`Tree`] of on-disk
//! sizes. A mount point of another device is never looked at, so a dead mount under the folder
//! holds nothing up. The folder's own file system is counted whole: mounts of its device's root
//! or of a subvolume, and on btrfs subvolumes of the same file system, are entered, each once. A
//! bind mount of a folder inside the file system and a read-only subvolume (a snapshot) are left
//! as another drive, so nothing is counted twice.

use reprisebus::mutex::lock;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub type NodeId = usize;

pub const ROOT: NodeId = 0;

/// How often a scan's progress wakes its host at most.
const NOTIFY_EVERY: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Dir,
    File,
    Link,
    /// Another file system mounted here, or a folder counted elsewhere already: not entered,
    /// counted as nothing.
    Mount,
    /// A device, socket or pipe.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub name: OsString,
    pub parent: Option<NodeId>,
    pub kind: Kind,
    /// Bytes on disk of the entry and, for a folder, of everything found under it so far.
    pub size: u64,
    /// Files and links found under a folder, or 1 for one.
    pub files: u64,
    pub children: Vec<NodeId>,
    /// Listings still to come under a folder: its own and each unfinished subfolder's.
    open: u32,
    /// A folder whose listing failed (no permission).
    pub unreadable: bool,
    /// Unreadable folders at any depth under a folder, itself left out: its size misses what
    /// they hold.
    pub missed: u64,
    /// Taken out of its folder ([`Tree::remove`]): what is still found under it counts nowhere.
    removed: bool,
}

impl Node {
    fn new(name: OsString, parent: Option<NodeId>, kind: Kind, size: u64) -> Node {
        Node {
            name,
            parent,
            kind,
            size,
            files: u64::from(matches!(kind, Kind::File | Kind::Link | Kind::Other)),
            children: Vec::new(),
            open: u32::from(kind == Kind::Dir),
            unreadable: false,
            missed: 0,
            removed: false,
        }
    }

    /// The folder and everything under it is counted.
    pub fn done(&self) -> bool {
        self.open == 0
    }
}

/// How [`Tree::sorted`] orders a folder's entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Name,
    Size,
    Files,
}

#[derive(Clone, Debug)]
pub struct Tree {
    pub root: PathBuf,
    nodes: Vec<Node>,
}

impl Tree {
    fn new(root: PathBuf) -> Tree {
        let name = root.file_name().unwrap_or(root.as_os_str()).to_os_string();
        Tree {
            root,
            nodes: vec![Node::new(name, None, Kind::Dir, 0)],
        }
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id]
    }

    pub fn path(&self, id: NodeId) -> PathBuf {
        let mut names = Vec::new();
        let mut at = id;
        while let Some(up) = self.nodes[at].parent {
            names.push(self.nodes[at].name.as_os_str());
            at = up;
        }
        let mut p = self.root.clone();
        p.extend(names.into_iter().rev());
        p
    }

    /// The node at `path`, a folder at or under the root.
    pub fn find(&self, path: &Path) -> Option<NodeId> {
        let rest = path.strip_prefix(&self.root).ok()?;
        rest.iter().try_fold(ROOT, |at, name| {
            (self.nodes[at].children.iter().copied()).find(|&c| self.nodes[c].name == name)
        })
    }

    /// `id`'s entries by `by`, largest (or A) first and ties by name; the other way round
    /// when `flipped`.
    pub fn sorted(&self, id: NodeId, by: Sort, flipped: bool) -> Vec<NodeId> {
        let mut out = self.nodes[id].children.clone();
        let name = |c: NodeId| self.nodes[c].name.to_string_lossy().to_lowercase();
        out.sort_by(|&a, &b| {
            let (na, nb) = (&self.nodes[a], &self.nodes[b]);
            let key = match by {
                Sort::Name => std::cmp::Ordering::Equal,
                Sort::Size => nb.size.cmp(&na.size),
                Sort::Files => nb.files.cmp(&na.files),
            };
            key.then_with(|| name(a).cmp(&name(b)))
        });
        if flipped {
            out.reverse();
        }
        out
    }

    /// Takes `id` (gone from disk) out of its folder, its size and files with it.
    pub fn remove(&mut self, id: NodeId) {
        let Some(parent) = self.nodes[id].parent else {
            return;
        };
        let gone = &self.nodes[id];
        let (size, files) = (gone.size, gone.files);
        let missed = gone.missed + u64::from(gone.unreadable);
        self.nodes[parent].children.retain(|&c| c != id);
        self.over(id, |n| {
            n.size = n.size.saturating_sub(size);
            n.files = n.files.saturating_sub(files);
            n.missed = n.missed.saturating_sub(missed);
        });
        self.nodes[id].removed = true;
    }

    /// Runs `f` on each folder over `id`, up to the root or a removed folder.
    fn over(&mut self, id: NodeId, f: impl Fn(&mut Node)) {
        let mut at = id;
        while !self.nodes[at].removed
            && let Some(up) = self.nodes[at].parent
        {
            f(&mut self.nodes[up]);
            at = up;
        }
    }

    fn add(&mut self, parent: NodeId, node: Node) -> NodeId {
        let (size, files) = (node.size, node.files);
        let id = self.nodes.len();
        self.nodes.push(node);
        self.nodes[parent].children.push(id);
        self.over(id, |n| {
            n.size += size;
            n.files += files;
        });
        id
    }

    /// Folder `id` cannot be listed: the folders above it miss what it holds.
    fn unreadable(&mut self, id: NodeId) {
        self.nodes[id].unreadable = true;
        self.over(id, |n| n.missed += 1);
    }

    /// `id`'s own listing is in, `subdirs` of its entries still to list.
    fn listed(&mut self, id: NodeId, subdirs: u32) {
        self.nodes[id].open += subdirs;
        let mut at = Some(id);
        while let Some(a) = at {
            let n = &mut self.nodes[a];
            n.open -= 1;
            if n.open > 0 {
                return;
            }
            at = n.parent;
        }
    }
}

struct Work {
    tree: Mutex<Tree>,
    queue: Mutex<Queue>,
    more: Condvar,
    cancel: AtomicBool,
    /// `(st_dev, st_ino)` of hard-linked files and of folders entered across a device change.
    seen: Mutex<HashSet<(u64, u64)>>,
    mounts: Mounts,
    probe: Probe,
    root: Mutex<Option<Root>>,
    notified: Mutex<Instant>,
    notify: Box<dyn Fn() + Send + Sync>,
}

impl Work {
    fn new(root: &Path, mounts: Mounts, probe: Probe, notify: Box<dyn Fn() + Send + Sync>) -> Work {
        Work {
            tree: Mutex::new(Tree::new(root.to_path_buf())),
            queue: Mutex::new(Queue {
                jobs: VecDeque::from([(ROOT, root.to_path_buf(), 0)]),
                busy: 0,
            }),
            more: Condvar::new(),
            cancel: AtomicBool::new(false),
            seen: Mutex::new(HashSet::new()),
            mounts,
            probe,
            root: Mutex::new(None),
            notified: Mutex::new(Instant::now()),
            notify,
        }
    }
}

/// A folder to list, with its `st_dev`.
type Job = (NodeId, PathBuf, u64);

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    busy: usize,
}

/// The mount points under a scan, by whether they hold the folder's own device.
#[derive(Debug, Default, PartialEq, Eq)]
struct Mounts {
    other: HashSet<PathBuf>,
    /// Each with whether it mounts its file system's root folder (mountinfo's root field `/`).
    own: HashMap<PathBuf, bool>,
}

impl Mounts {
    /// Groups `mountinfo`'s (`/proc/self/mountinfo`) points by source: those of the block device
    /// `root` lies on are `own`. A source that is no device path (`tmpfs`, `proc`) is never shared.
    fn grouped(mountinfo: &[u8], root: &Path) -> Mounts {
        let mounts: HashMap<PathBuf, (Vec<u8>, bool)> = (mountinfo.split(|&b| b == b'\n'))
            .filter_map(|line| {
                let mut fields = line.split(|&b| b == b' ');
                let fs_root = fields.nth(3)?;
                let point = crate::places::mount_path(fields.next()?);
                // The file system type and source follow the ` - ` that ends the optional fields.
                let at = line.windows(3).position(|w| w == b" - ")?;
                let source = line[at + 3..].split(|&b| b == b' ').nth(1)?;
                let source = crate::places::unescape_mount(source);
                Some((point, (source, fs_root == b"/")))
            })
            .collect();
        let points: Vec<PathBuf> = mounts.keys().cloned().collect();
        let home = crate::places::mount_point_of(&points, root);
        let device = (mounts.get(&home).map(|(d, _)| d.clone())).filter(|d| d.starts_with(b"/"));
        let mut m = Mounts::default();
        for (point, (d, whole)) in mounts {
            if Some(&d) == device.as_ref() {
                m.own.insert(point, whole);
            } else {
                m.other.insert(point);
            }
        }
        m
    }
}

/// A btrfs subvolume's root folder.
#[derive(Clone, Copy, Debug)]
struct Subvolume {
    fsid: [u8; 16],
    /// A snapshot, as snapper and btrbk take them.
    read_only: bool,
}

/// The subvolume whose root folder a path is: None for any other folder, an error when the
/// folder cannot be opened. [`subvolume`] asks btrfs; tests pass their own.
type Probe = fn(&Path) -> std::io::Result<Option<Subvolume>>;

#[derive(Clone, Copy)]
struct Root {
    dev: u64,
    /// The btrfs file system's uuid, when the folder is on btrfs.
    fsid: Option<[u8; 16]>,
}

/// A running scan, cancelled when dropped.
pub struct Scan {
    work: Arc<Work>,
}

impl Scan {
    /// Starts counting `root` on `threads` threads (mount points of other devices left out),
    /// calling `notify` from them as sizes come in and once when the scan ends.
    pub fn start(root: &Path, threads: usize, notify: impl Fn() + Send + Sync + 'static) -> Scan {
        let table = std::fs::read("/proc/self/mountinfo").unwrap_or_default();
        let mounts = Mounts::grouped(&table, root);
        Scan::start_with(root, threads, mounts, subvolume, Box::new(notify))
    }

    fn start_with(
        root: &Path,
        threads: usize,
        mounts: Mounts,
        probe: Probe,
        notify: Box<dyn Fn() + Send + Sync>,
    ) -> Scan {
        let work = Arc::new(Work::new(root, mounts, probe, notify));
        for _ in 0..threads.max(1) {
            let w = work.clone();
            let spawned = std::thread::Builder::new()
                .name("usage-scan".into())
                .spawn(move || run(&w));
            if let Err(e) = spawned {
                log::warn!("usage: no scan thread: {e}");
            }
        }
        Scan { work }
    }

    pub fn tree(&self) -> MutexGuard<'_, Tree> {
        lock(&self.work.tree)
    }

    /// The whole folder is counted.
    pub fn done(&self) -> bool {
        self.tree().node(ROOT).done()
    }

    /// Whether the folder itself has been looked at: false while it does not answer.
    pub fn answered(&self) -> bool {
        lock(&self.work.root).is_some() || self.done()
    }
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.work.cancel.store(true, Ordering::Release);
        let _q = lock(&self.work.queue);
        self.work.more.notify_all();
    }
}

/// The pool's threads: each takes a folder, lists it and queues its subfolders, until no
/// folder is queued or being listed.
fn run(w: &Work) {
    loop {
        let (id, path, dev) = {
            let mut q = lock(&w.queue);
            loop {
                if w.cancel.load(Ordering::Acquire) {
                    return;
                }
                if let Some(job) = q.jobs.pop_front() {
                    q.busy += 1;
                    break job;
                }
                if q.busy == 0 {
                    w.more.notify_all();
                    return;
                }
                q = w.more.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let subdirs = list(w, id, &path, dev);
        let mut q = lock(&w.queue);
        q.jobs.extend(subdirs);
        q.busy -= 1;
        let ended = q.jobs.is_empty() && q.busy == 0;
        w.more.notify_all();
        drop(q);
        let mut last = lock(&w.notified);
        if ended || last.elapsed() >= NOTIFY_EVERY {
            *last = Instant::now();
            drop(last);
            (w.notify)();
        }
    }
}

/// Lists folder `id` at `path` on device `dev` into the tree, returning its subfolders to list.
fn list(w: &Work, id: NodeId, path: &Path, mut dev: u64) -> Vec<Job> {
    if id == ROOT {
        match std::fs::metadata(path) {
            Ok(m) => {
                dev = m.dev();
                lock(&w.seen).insert((m.dev(), m.ino()));
                *lock(&w.root) = Some(Root {
                    dev,
                    fsid: btrfs_fsid(path).ok().flatten(),
                });
            }
            Err(_) => {
                let mut t = lock(&w.tree);
                t.unreadable(ROOT);
                t.listed(ROOT, 0);
                return Vec::new();
            }
        }
    }
    let mut found = Vec::new();
    let mut unreadable = false;
    match std::fs::read_dir(path) {
        Ok(rd) => {
            for e in rd.flatten() {
                if w.cancel.load(Ordering::Acquire) {
                    break;
                }
                let name = e.file_name();
                match entry(w, &e.path(), name.clone(), dev) {
                    Ok(e) => found.push(e),
                    Err(e) if e.kind() == ErrorKind::NotFound => {}
                    // A folder that may be listed but not searched names its entries and no more.
                    Err(e) => {
                        unreadable |= e.kind() == ErrorKind::PermissionDenied;
                        found.push((name, Kind::Other, 0, None));
                    }
                }
            }
        }
        // One deleted since its folder was listed holds nothing.
        Err(e) => unreadable = id == ROOT || e.kind() != ErrorKind::NotFound,
    }
    let mut t = lock(&w.tree);
    if unreadable {
        t.unreadable(id);
    }
    let mut subdirs = Vec::new();
    for (name, kind, size, sub) in found {
        let child = t.add(id, Node::new(name, Some(id), kind, size));
        if let Some((sub, dev)) = sub {
            subdirs.push((child, sub, dev));
        }
    }
    t.listed(id, subdirs.len() as u32);
    subdirs
}

type Found = (OsString, Kind, u64, Option<(PathBuf, u64)>);

/// An entry of a folder on device `dev`.
fn entry(w: &Work, path: &Path, name: OsString, dev: u64) -> std::io::Result<Found> {
    if w.mounts.other.contains(path) {
        return Ok((name, Kind::Mount, 0, None));
    }
    let m = std::fs::symlink_metadata(path)?;
    let ft = m.file_type();
    let size = m.blocks() * 512;
    if ft.is_dir() {
        let own = w.mounts.own.get(path).copied();
        if (own.is_some() || m.dev() != dev) && !joins(w, path, &m, own) {
            return Ok((name, Kind::Mount, 0, None));
        }
        return Ok((name, Kind::Dir, size, Some((path.to_path_buf(), m.dev()))));
    }
    let size = match m.nlink() > 1 && !lock(&w.seen).insert((m.dev(), m.ino())) {
        true => 0,
        false => size,
    };
    let kind = match () {
        _ if ft.is_symlink() => Kind::Link,
        _ if ft.is_file() => Kind::File,
        _ => Kind::Other,
    };
    Ok((name, kind, size, None))
}

/// Whether folder `path`, a mount point of the root's device (`mount` holds whether it mounts
/// the file system's root folder) or on a device its parent is not on, is part of the root's file
/// system, no snapshot and not entered yet. One that cannot be opened is not entered.
fn joins(w: &Work, path: &Path, m: &std::fs::Metadata, mount: Option<bool>) -> bool {
    let Some(root) = *lock(&w.root) else {
        return false;
    };
    let joins = match (w.probe)(path) {
        Ok(Some(s)) => !s.read_only && (mount.is_some() || Some(s.fsid) == root.fsid),
        Ok(None) => mount.unwrap_or(m.dev() == root.dev),
        Err(_) => false,
    };
    joins && lock(&w.seen).insert((m.dev(), m.ino()))
}

fn open_dir(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

/// The uuid of the btrfs file system `dir` is on; None on another file system.
pub(crate) fn fs_info(dir: &std::fs::File) -> Option<[u8; 16]> {
    use std::os::unix::io::AsRawFd;
    /// `_IOR(0x94, 31, struct btrfs_ioctl_fs_info_args)`, a 1024-byte struct with `fsid` at 16.
    const BTRFS_IOC_FS_INFO: libc::c_ulong = 0x8400_941f;
    let mut args = [0u8; 1024];
    // SAFETY: `args` is the ioctl's 1024-byte argument, zeroed so no optional fields are asked
    // for, and outlives the call.
    let r = unsafe { libc::ioctl(dir.as_raw_fd(), BTRFS_IOC_FS_INFO as _, args.as_mut_ptr()) };
    (r == 0).then(|| args[16..32].try_into().unwrap_or_default())
}

/// The [`Probe`] of a running scan.
fn subvolume(path: &Path) -> std::io::Result<Option<Subvolume>> {
    use std::os::unix::io::AsRawFd;
    /// `_IOR(0x94, 25, __u64)`; fails off a subvolume's root folder and off btrfs.
    const BTRFS_IOC_SUBVOL_GETFLAGS: libc::c_ulong = 0x8008_9419;
    const BTRFS_SUBVOL_RDONLY: u64 = 1 << 1;
    let dir = open_dir(path)?;
    let mut flags = 0u64;
    // SAFETY: `flags` is the ioctl's u64 argument and outlives the call.
    let r = unsafe { libc::ioctl(dir.as_raw_fd(), BTRFS_IOC_SUBVOL_GETFLAGS as _, &mut flags) };
    if r != 0 {
        return Ok(None);
    }
    Ok(fs_info(&dir).map(|fsid| Subvolume {
        fsid,
        read_only: flags & BTRFS_SUBVOL_RDONLY != 0,
    }))
}

/// The uuid of the btrfs file system folder `path` is on; None on another file system, an error
/// when the folder cannot be opened.
fn btrfs_fsid(path: &Path) -> std::io::Result<Option<[u8; 16]>> {
    Ok(fs_info(&open_dir(path)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::mpsc;

    fn scan(root: &Path, mounts: &[PathBuf]) -> Tree {
        let other = mounts.iter().cloned().collect();
        scan_with(
            root,
            Mounts {
                other,
                own: HashMap::new(),
            },
            no_subvolumes,
        )
    }

    fn no_subvolumes(_: &Path) -> std::io::Result<Option<Subvolume>> {
        Ok(None)
    }

    fn scan_with(root: &Path, mounts: Mounts, probe: Probe) -> Tree {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let s = Scan::start_with(
            root,
            3,
            mounts,
            probe,
            Box::new(move || {
                let _ = lock(&tx).send(());
            }),
        );
        let until = Instant::now() + Duration::from_secs(10);
        while !s.done() {
            assert!(Instant::now() < until, "the scan ends");
            let _ = rx.recv_timeout(Duration::from_millis(50));
        }
        s.tree().clone()
    }

    fn blocks(p: &Path) -> u64 {
        fs::symlink_metadata(p).unwrap().blocks() * 512
    }

    fn named(t: &Tree, path: &str) -> NodeId {
        t.find(&t.root.join(path))
            .unwrap_or_else(|| panic!("{path} found"))
    }

    #[test]
    fn a_folder_counts_what_is_on_disk_under_it_and_a_hard_link_once() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir_all(r.join("a/deep")).unwrap();
        fs::create_dir(r.join("b")).unwrap();
        fs::write(r.join("a/deep/big"), vec![7u8; 64 * 1024]).unwrap();
        fs::write(r.join("b/small"), b"x").unwrap();
        fs::hard_link(r.join("a/deep/big"), r.join("b/link")).unwrap();
        let t = scan(r, &[]);
        let big = blocks(&r.join("a/deep/big"));
        assert!(big >= 64 * 1024);
        let dirs = [".", "a", "a/deep", "b"].map(|p| blocks(&r.join(p)));
        let small = blocks(&r.join("b/small"));
        assert_eq!(
            t.node(ROOT).size,
            dirs[1] + dirs[2] + dirs[3] + big + small,
            "the link's blocks once; the root's own entry is not its content"
        );
        assert_eq!(t.node(ROOT).files, 3);
        let (a, b) = (named(&t, "a"), named(&t, "b"));
        assert_eq!(t.node(a).size + t.node(b).size, t.node(ROOT).size);
        assert!(t.node(ROOT).done() && t.node(a).done());
        assert_eq!(t.path(named(&t, "a/deep")), r.join("a/deep"));
    }

    #[test]
    fn what_is_found_under_a_folder_taken_out_counts_nowhere() {
        let dir = |parent| Node::new("d".into(), Some(parent), Kind::Dir, 10);
        let mut t = Tree::new("/r".into());
        let a = t.add(ROOT, dir(ROOT));
        t.listed(ROOT, 1);
        t.remove(a);
        // The count of `a` was under way.
        let sub = t.add(a, dir(a));
        t.listed(a, 1);
        t.add(sub, Node::new("f".into(), Some(sub), Kind::File, 5));
        t.unreadable(sub);
        assert_eq!((t.node(a).size, t.node(a).missed), (25, 1));
        let root = t.node(ROOT);
        assert_eq!((root.size, root.files, root.missed), (0, 0, 0));
        assert!(!root.done(), "its count still ends the scan's");
        t.listed(sub, 0);
        assert!(t.node(ROOT).done());
        t.unreadable(a);
        assert_eq!(t.node(ROOT).missed, 0);
    }

    #[test]
    fn a_folder_that_vanished_holds_nothing_and_one_that_cannot_be_searched_is_unreadable() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let work = Work::new(r, Mounts::default(), no_subvolumes, Box::new(|| {}));
        let gone = lock(&work.tree).add(ROOT, Node::new("gone".into(), Some(ROOT), Kind::Dir, 0));
        assert!(list(&work, gone, &r.join("gone"), 0).is_empty());
        let t = lock(&work.tree);
        assert!(!t.node(gone).unreadable);
        assert_eq!(t.node(ROOT).missed, 0);
        assert!(scan(&r.join("gone"), &[]).node(ROOT).unreadable);

        use std::os::unix::fs::PermissionsExt;
        let shut = r.join("shut");
        fs::create_dir(&shut).unwrap();
        fs::write(shut.join("f"), vec![1u8; 9000]).unwrap();
        let mode = |m| fs::set_permissions(&shut, PermissionsExt::from_mode(m)).unwrap();
        mode(0o644);
        if fs::symlink_metadata(shut.join("f")).is_ok() {
            mode(0o755);
            return; // root searches every folder
        }
        let t = scan(r, &[]);
        mode(0o755);
        assert!(t.node(named(&t, "shut")).unreadable);
        assert_eq!(t.node(ROOT).missed, 1);
    }

    #[test]
    fn a_link_loop_is_counted_as_a_link_and_not_followed() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir(r.join("a")).unwrap();
        std::os::unix::fs::symlink("..", r.join("a/up")).unwrap();
        std::os::unix::fs::symlink(r, r.join("a/abs")).unwrap();
        let t = scan(r, &[]);
        let up = named(&t, "a/up");
        assert_eq!(t.node(up).kind, Kind::Link);
        assert!(t.node(up).children.is_empty());
        assert_eq!(t.node(ROOT).files, 2);
    }

    #[test]
    fn a_mount_point_under_the_folder_is_not_entered() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir_all(r.join("media/stick")).unwrap();
        fs::write(r.join("media/stick/f"), vec![1u8; 9000]).unwrap();
        let t = scan(r, &[r.join("media/stick")]);
        let stick = named(&t, "media/stick");
        assert_eq!(t.node(stick).kind, Kind::Mount);
        assert_eq!(t.node(stick).size, 0);
        assert!(t.node(stick).children.is_empty());
        assert_eq!(t.node(ROOT).files, 0);
    }

    #[test]
    fn another_device_under_the_folder_is_not_entered() {
        // /dev holds /dev/pts and /dev/shm on file systems of their own where they are mounted.
        let (dev, pts) = (Path::new("/dev"), Path::new("/dev/pts"));
        let other = |p: &Path| fs::metadata(p).map(|m| m.dev());
        if other(pts).ok().is_none() || other(pts).ok() == other(dev).ok() {
            return;
        }
        let t = scan(dev, &[]);
        let n = t.find(pts).unwrap();
        assert_eq!(t.node(n).kind, Kind::Mount);
        assert!(t.node(n).children.is_empty());
    }

    #[test]
    fn mounts_of_the_folder_s_device_are_its_own_and_the_rest_another_drive() {
        let table = b"26 1 0:24 /@ / rw shared:1 - btrfs /dev/sda3 rw,subvol=/@\n\
            22 26 0:21 / /proc rw shared:5 - proc proc rw\n\
            30 26 0:27 / /tmp rw shared:14 - tmpfs tmpfs rw\n\
            24 26 0:23 / /run rw shared:6 - tmpfs tmpfs rw\n\
            31 26 0:24 /@home /home rw shared:15 - btrfs /dev/sda3 rw,subvol=/@home\n\
            32 26 0:24 /@snapshots /.snapshots rw shared:16 - btrfs /dev/sda3 rw\n\
            33 26 0:24 /@/var/www /srv/www rw shared:1 - btrfs /dev/sda3 rw,subvol=/@\n\
            34 26 0:24 / /mnt/top rw shared:17 - btrfs /dev/sda3 rw,subvolid=5\n\
            35 26 8:1 / /boot rw shared:18 - vfat /dev/sda1 rw\n\
            36 26 8:17 / /mnt/my\\040back rw shared:19 - ext4 /dev/sdb1 rw\n";
        let set = |ps: &[&str]| ps.iter().map(PathBuf::from).collect::<HashSet<_>>();
        let root = Mounts::grouped(table, Path::new("/"));
        let own = |ps: &[(&str, bool)]| ps.iter().map(|&(p, w)| (PathBuf::from(p), w)).collect();
        assert_eq!(
            root.own,
            own(&[
                ("/", false),
                ("/home", false),
                ("/.snapshots", false),
                ("/srv/www", false),
                ("/mnt/top", true),
            ])
        );
        assert_eq!(
            root.other,
            set(&["/proc", "/tmp", "/run", "/boot", "/mnt/my back"])
        );
        let tmp = Mounts::grouped(table, Path::new("/tmp/x"));
        assert!(tmp.own.is_empty(), "tmpfs shares no device: {:?}", tmp.own);
    }

    #[test]
    fn a_mount_of_the_folder_s_own_device_is_counted_in_it() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir_all(r.join("home/me")).unwrap();
        fs::write(r.join("home/me/f"), vec![1u8; 9000]).unwrap();
        let t = scan_with(
            r,
            Mounts {
                other: HashSet::new(),
                own: [(r.join("home"), true)].into(),
            },
            no_subvolumes,
        );
        let home = named(&t, "home");
        assert_eq!(t.node(home).kind, Kind::Dir);
        assert_eq!(t.node(home).files, 1);
        assert!(t.node(home).size >= blocks(&r.join("home/me/f")));
    }

    #[test]
    fn a_bind_mount_of_a_folder_on_the_drive_is_another_drive() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir_all(r.join("var/www")).unwrap();
        fs::create_dir_all(r.join("srv/www")).unwrap();
        fs::write(r.join("srv/www/f"), vec![1u8; 9000]).unwrap();
        let t = scan_with(
            r,
            Mounts {
                other: HashSet::new(),
                own: [(r.join("srv/www"), false)].into(),
            },
            no_subvolumes,
        );
        let www = named(&t, "srv/www");
        assert_eq!(t.node(www).kind, Kind::Mount);
        assert_eq!(t.node(ROOT).files, 0);
    }

    #[test]
    fn a_writable_subvolume_is_counted_and_a_snapshot_or_a_closed_one_is_another_drive() {
        fn probe(p: &Path) -> std::io::Result<Option<Subvolume>> {
            let read_only = match p.file_name().and_then(|n| n.to_str()) {
                Some("home") => false,
                Some("snapshot") => true,
                Some("closed") => return Err(std::io::ErrorKind::PermissionDenied.into()),
                _ => return Ok(None),
            };
            Ok(Some(Subvolume {
                fsid: [7; 16],
                read_only,
            }))
        }
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        for sub in ["home", "snapshot", "closed"] {
            fs::create_dir(r.join(sub)).unwrap();
            fs::write(r.join(sub).join("f"), vec![1u8; 9000]).unwrap();
        }
        let own = ["home", "snapshot", "closed"].map(|s| (r.join(s), false));
        let t = scan_with(
            r,
            Mounts {
                other: HashSet::new(),
                own: own.into(),
            },
            probe,
        );
        assert_eq!(t.node(named(&t, "home")).kind, Kind::Dir);
        assert_eq!(t.node(named(&t, "snapshot")).kind, Kind::Mount);
        assert_eq!(t.node(named(&t, "closed")).kind, Kind::Mount);
        assert_eq!(t.node(ROOT).files, 1);
    }

    #[test]
    fn entries_sort_by_size_files_or_name_with_ties_by_name() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::write(r.join("b"), vec![0u8; 40_000]).unwrap();
        fs::write(r.join("a"), vec![0u8; 40_000]).unwrap();
        fs::write(r.join("C"), b"c").unwrap();
        fs::create_dir(r.join("d")).unwrap();
        fs::write(r.join("d/1"), b"1").unwrap();
        fs::write(r.join("d/2"), b"2").unwrap();
        let t = scan(r, &[]);
        let names = |ids: Vec<NodeId>| -> Vec<String> {
            ids.iter()
                .map(|&i| t.node(i).name.to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(names(t.sorted(ROOT, Sort::Size, false))[..2], ["a", "b"]);
        assert_eq!(
            names(t.sorted(ROOT, Sort::Name, false)),
            ["a", "b", "C", "d"]
        );
        assert_eq!(
            names(t.sorted(ROOT, Sort::Name, true)),
            ["d", "C", "b", "a"]
        );
        assert_eq!(names(t.sorted(ROOT, Sort::Files, false))[0], "d");
        let size_up = names(t.sorted(ROOT, Sort::Size, true));
        assert_eq!(&size_up[2..], ["b", "a"], "smallest first");
    }

    #[test]
    fn a_removed_entry_takes_its_size_off_every_folder_above() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir_all(r.join("a/b")).unwrap();
        fs::write(r.join("a/b/f"), vec![0u8; 20_000]).unwrap();
        fs::write(r.join("g"), b"g").unwrap();
        let mut t = scan(r, &[]);
        let (root, a) = (t.node(ROOT).size, t.node(named(&t, "a")).size);
        let b = named(&t, "a/b");
        let gone = t.node(b).size;
        t.remove(b);
        assert_eq!(t.node(ROOT).size, root - gone);
        assert_eq!(t.node(named(&t, "a")).size, a - gone);
        assert_eq!(t.node(ROOT).files, 1);
        assert_eq!(t.find(&r.join("a/b")), None);
    }

    #[test]
    fn a_folder_that_cannot_be_read_ends_the_scan_marked() {
        let d = tempfile::tempdir().unwrap();
        let t = scan(&d.path().join("missing"), &[]);
        assert!(t.node(ROOT).unreadable);
        assert!(t.node(ROOT).done());
    }

    #[test]
    fn a_dropped_scan_stops_its_threads() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..50 {
            fs::create_dir_all(d.path().join(format!("{i}/x/y"))).unwrap();
        }
        let s = Scan::start_with(
            d.path(),
            2,
            Mounts::default(),
            no_subvolumes,
            Box::new(|| {}),
        );
        let work = Arc::downgrade(&s.work);
        drop(s);
        let until = Instant::now() + Duration::from_secs(5);
        while work.strong_count() > 0 {
            assert!(Instant::now() < until, "the threads let go of the scan");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
