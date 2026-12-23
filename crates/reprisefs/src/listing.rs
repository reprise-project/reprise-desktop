//! Reading a directory the way Explorer does: folders first (a symlink
//! to a folder is a shortcut and sorts among the files), then by name
//! ([`reprisekit::names::natural_key`]), hidden entries (a leading dot, or a line
//! of the folder's `.hidden`) kept but flagged (the file dialog hides
//! them), and each entry's kind and date text formatted for
//! display. A host maps [`Item`] to the row type it draws and fills in
//! the icon.

use crate::apps::MimeDb;
use crate::{hidden, locale, places, props, recent};
use reprisebus::mutex::lock;
use reprisekit::tr;
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub path: PathBuf,
    /// Opens as a folder: a folder, or a symlink to one. Whether it
    /// lists as a folder is [`Item::is_folder`].
    pub is_dir: bool,
    pub is_link: bool,
    /// A symlink to nothing. One whose target has not answered in time is not told apart from a
    /// working one, as it may be.
    pub broken_link: bool,
    pub exec: bool,
    /// Runs when opened ([`crate::program::program`]), so it wears a program's icon. A listing
    /// reads a file's for at most [`PROGRAM_WAIT`] and a symlink's within [`LINK_WAIT`]; one past
    /// that lists with None.
    pub program: Option<crate::program::Program>,
    pub hidden: bool,
    /// Bytes and the modification time; a symlink's are its own, not
    /// its target's.
    pub size: u64,
    pub modified: Option<i64>,
    /// When a file, a link's target, last changed in any way (its ctime, seconds and nanoseconds):
    /// other bytes under the same size and modification time still move it. None for a folder, and
    /// where the listing reads no file.
    pub changed: Option<(i64, i64)>,
    pub mime: Option<String>,
    /// The Type column: [`shortcut_text`] or [`web_shortcut_text`] for a shortcut
    /// or a symlink, as its Properties sheet reads, else [`kind_outside_home`]'s.
    pub kind: String,
    /// The type only home's mime database could describe: `kind` is the generic type until the
    /// host reads the description ([`Item::describe`]).
    pub describing: Option<String>,
    pub drive: Option<crate::places::DriveKind>,
    /// A file system is mounted here, or it is a row of Computer for a folder of another person. It
    /// may never answer, so the listing gives its cached attributes and reads nothing inside it.
    pub mount_root: bool,
    /// A regular file of this user's with its write bit, through a link
    /// ([`crate::zipwrite::takes_writes`]): a zip that files go into.
    pub takes_writes: bool,
    /// A zip that takes writes and flags an encrypted entry
    /// ([`crate::archive::zip_flags_encryption`]).
    pub has_password: bool,
    /// An item listed in the Recycle Bin: where it was deleted from and
    /// when, as its `.trashinfo` records them. Boxed so every other
    /// listing's items stay small.
    pub trashed: Option<Box<crate::trash::Trashed>>,
    /// A launcher or a web link ([`crate::apps::shortcut_at`]): listed by
    /// its own name and icon. Boxed as `trashed` is.
    pub shortcut: Option<Box<crate::apps::Shortcut>>,
    /// An application `.desktop` file Allow Launching applies to
    /// ([`crate::apps::Launchable::Asks`]), read with the listing so a menu reads no file.
    pub allow_launching: bool,
    /// A folder whose bytes `size` holds: one in the Recycle Bin with a current `directorysizes`
    /// line ([`read_bin`]), 0 bytes for an empty one. Any other folder lists no size.
    pub folder_sized: bool,
}

impl Item {
    /// Types the item by the description [`Item::describing`] names, which may wait on home's
    /// mime database.
    pub fn describe(&mut self, db: &MimeDb) {
        if let Some(d) = self.describing.take().and_then(|m| db.description(&m)) {
            self.kind = d;
        }
    }

    /// The name it is shown under: a shortcut's own, a Recycle Bin item's original
    /// ([`crate::trash::Trashed::name`]), else its file name.
    pub fn label(&self) -> &str {
        match (&self.shortcut, &self.trashed) {
            (Some(s), _) => s.name(),
            (None, Some(t)) => &t.name,
            (None, None) => &self.name,
        }
    }

    /// Lists as a folder: sorts among the folders, stands in the Folders tree and shows no size
    /// unless [`Item::folder_sized`]. A symlink to a folder is a shortcut,
    /// listed among the files with its own size, though it still opens
    /// as the folder ([`Item::is_dir`]).
    pub fn is_folder(&self) -> bool {
        self.is_dir && !self.is_link
    }

    /// A file whose MIME type is a picture: Thumbnails and Tiles decode it.
    pub fn is_image(&self) -> bool {
        !self.is_dir
            && self
                .mime
                .as_deref()
                .is_some_and(|m| m.starts_with("image/"))
    }

    /// A file Thumbnails and Tiles show a thumbnail of: a picture, or a type an installed
    /// thumbnailer takes ([`crate::thumbnailers`]).
    pub fn thumbnailable(&self) -> bool {
        self.is_image()
            || !self.is_dir
                && (self.mime.as_deref())
                    .is_some_and(|m| crate::thumbnailers::installed().for_mime(m).is_some())
    }
}

/// Everything in `dir`, folders ([`Item::is_folder`]) first then
/// case-insensitively by name.
/// `globs` is `apps::mime_globs()`; pass `MimeDb::empty()` to skip MIME.
/// A symlink whose target has not answered within [`LINK_WAIT`] (one into a dead mount) lists as a
/// link to a plain file would, and the folder is due again through [`Relist`] once the target answers.
pub fn read_dir(dir: &Path, globs: &MimeDb) -> Vec<Item> {
    read_dir_with(dir, globs, link_target_of, LINK_WAIT)
}

/// [`read_dir`], or why `dir` itself could not be read (gone, denied, a mount that dropped).
pub fn try_read_dir(dir: &Path, globs: &MimeDb) -> std::io::Result<Vec<Item>> {
    let entries = try_entries_with(dir, globs, link_target_of, LINK_WAIT)?;
    Ok(entries.into_iter().map(|(i, _)| i).collect())
}

/// A trash's `files/` as [`read_dir`] lists it, each item with its record
/// ([`crate::trash::trashed`]) and a file typed by its original name, which a numbered entry
/// stands for. An item without a record stays as listed. A folder with a current
/// `directorysizes` line ([`crate::bincap::cached_sizes`]) lists its bytes, [`Item::folder_sized`].
pub fn read_bin(dir: &Path, globs: &MimeDb) -> Vec<Item> {
    let mut items = read_dir(dir, globs);
    let sizes = match items.iter().any(Item::is_folder) {
        true => dir
            .parent()
            .map(crate::bincap::cached_sizes)
            .unwrap_or_default(),
        false => Default::default(),
    };
    for it in &mut items {
        if it.is_folder() {
            let line = (it.path.file_name()).and_then(|n| sizes.get(n));
            (it.size, it.folder_sized) = line.map_or((0, false), |s| (*s, true));
        }
        it.trashed = crate::trash::trashed(&it.path).ok().map(Box::new);
        if let Some(t) = &it.trashed
            && !it.is_dir
            && !it.is_link
            && it.shortcut.is_none()
        {
            it.mime = (!globs.is_empty())
                .then(|| globs.mime_of_name(&t.name))
                .flatten();
            (it.kind, it.describing) =
                kind_outside_home(globs, Path::new(&t.name), false, it.mime.as_deref());
        }
    }
    items
}

/// How long a listing waits on its symlinks' targets after the last one answered.
pub const LINK_WAIT: Duration = Duration::from_secs(2);

/// Past this many stuck targets ([`stuck_key`]) a listing lists its links unfollowed, so blocked
/// threads stay bounded.
const MAX_STUCK_LINKS: usize = 8;

/// The links whose follow outlasted its wait and has not returned yet, by [`stuck_key`]. One
/// blocked thread stands behind each key; a link with its key here is not followed again until
/// that thread returns.
static STUCK: Mutex<Stuck> = Mutex::new(Stuck {
    keys: BTreeMap::new(),
    capped: BTreeSet::new(),
});

struct Stuck {
    /// Each key's folders that listed a link behind it unfollowed: they go to the [`Relist`]s
    /// when its follow returns.
    keys: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    /// The folders that listed their links unfollowed past [`MAX_STUCK_LINKS`]: they go along
    /// when any follow returns.
    capped: BTreeSet<PathBuf>,
}

fn stuck() -> MutexGuard<'static, Stuck> {
    lock(&STUCK)
}

fn folder_of(link: &Path) -> PathBuf {
    link.parent().unwrap_or(Path::new("/")).to_path_buf()
}

/// A host's ear for links listed unfollowed: once a blocked follow returns, the folders that
/// listed a link behind it unfollowed are due a fresh listing, which [`Relist::take`] gives.
/// Dropping it stops the calls.
pub struct Relist(Arc<Listener>);

struct Listener {
    due: Mutex<BTreeSet<PathBuf>>,
    wake: Box<dyn Fn() + Send + Sync>,
}

static RELISTS: Mutex<Vec<std::sync::Weak<Listener>>> = Mutex::new(Vec::new());

impl Relist {
    /// `wake` runs on the thread whose follow returned, so it only wakes the host's loop.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Relist {
        let l = Arc::new(Listener {
            due: Mutex::default(),
            wake: Box::new(wake),
        });
        let mut all = lock(&RELISTS);
        all.retain(|w| w.strong_count() > 0);
        all.push(Arc::downgrade(&l));
        Relist(l)
    }

    /// The folders due a fresh listing since the last take.
    pub fn take(&self) -> BTreeSet<PathBuf> {
        std::mem::take(&mut lock(&self.0.due))
    }
}

fn relist(dirs: BTreeSet<PathBuf>) {
    if dirs.is_empty() {
        return;
    }
    let live: Vec<Arc<Listener>> = lock(&RELISTS)
        .iter()
        .filter_map(std::sync::Weak::upgrade)
        .collect();
    for l in live {
        let mut due = lock(&l.due);
        due.extend(dirs.iter().cloned());
        drop(due);
        (l.wake)();
    }
}

/// [`read_dir`] with `follow` reading the symlinks' targets on a thread of their own.
fn read_dir_with(
    dir: &Path,
    globs: &MimeDb,
    follow: fn(&Path) -> Target,
    wait: Duration,
) -> Vec<Item> {
    entries_with(dir, globs, follow, wait)
        .into_iter()
        .map(|(i, _)| i)
        .collect()
}

/// [`read_dir_with`]'s items, each with whether its target answered: false for a symlink listed
/// unfollowed, whose type nobody knows yet.
fn entries_with(
    dir: &Path,
    globs: &MimeDb,
    follow: fn(&Path) -> Target,
    wait: Duration,
) -> Vec<(Item, bool)> {
    try_entries_with(dir, globs, follow, wait).unwrap_or_default()
}

/// [`entries_with`], or the error that kept `dir` from being read.
fn try_entries_with(
    dir: &Path,
    globs: &MimeDb,
    follow: fn(&Path) -> Target,
    wait: Duration,
) -> std::io::Result<Vec<(Item, bool)>> {
    let mut items = entries_of(dir, std::fs::read_dir(dir)?, globs, follow, wait)?;
    read_programs(
        items.iter_mut().map(|(it, _)| it),
        Instant::now() + PROGRAM_WAIT,
    );
    Ok(items)
}

/// How long a folder listing reads its executable files' first bytes ([`Item::program`]) once
/// the rest is listed: on a network share each read is a round trip.
pub const PROGRAM_WAIT: Duration = Duration::from_millis(250);

/// Fills [`Item::program`] of the executable files among `items`, in order, until `until`. A
/// symlink's was read with its target ([`link_target_of`]), under the follow's wait.
fn read_programs<'a>(items: impl IntoIterator<Item = &'a mut Item>, until: Instant) {
    for it in items.into_iter().filter(|it| it.exec && !it.is_link) {
        if Instant::now() >= until {
            break;
        }
        read_program(it);
    }
}

fn read_program(it: &mut Item) {
    if it.exec {
        it.program = crate::program::program_at(&it.path);
    }
}

/// `dir`'s listing from `entries`, its read, with [`Item::program`] unread. A failed read fails
/// it, so a folder whose read breaks off never lists as empty or partial.
fn entries_of(
    dir: &Path,
    entries: impl IntoIterator<Item = std::io::Result<std::fs::DirEntry>>,
    globs: &MimeDb,
    follow: fn(&Path) -> Target,
    wait: Duration,
) -> std::io::Result<Vec<(Item, bool)>> {
    let entries = entries.into_iter().collect::<std::io::Result<Vec<_>>>()?;
    let listed = hidden::Listed::read(dir);
    // The entry's own type is free on Linux.
    let (links, plain): (Vec<_>, Vec<_>) = entries
        .iter()
        .map(|e| (e.path(), e.file_type().is_ok_and(|t| t.is_symlink())))
        .partition(|(_, is_link)| *is_link);
    let mut items: Vec<(Item, bool)> = plain
        .iter()
        .map(|(p, _)| (item_with(p, false, target_of(p), &listed, globs), true))
        .collect();
    let mut links: Vec<PathBuf> = links.into_iter().map(|(p, _)| p).collect();
    links.sort();
    let targets = follow_links(links.clone(), follow, wait, None);
    items.extend(links.iter().zip(targets).map(|(p, target)| {
        let followed = target.followed;
        (item_with(p, true, target, &listed, globs), followed)
    }));
    // Sort on the collected `Item`s: re-statting in the comparator can
    // change answers mid-sort and panic.
    // `natural_key` breaks names differing only in case on the exact name, not on read_dir's
    // order, which is the filesystem's hash order.
    items.sort_by_cached_key(|(i, _)| (!i.is_folder(), reprisekit::names::natural_key(&i.name)));
    Ok(items)
}

/// When a caller stops waiting on links: at `at`, or once `cancel` goes up.
#[derive(Clone, Copy)]
pub struct Halt<'a> {
    pub at: Instant,
    pub cancel: &'a AtomicBool,
}

impl Halt<'_> {
    fn reached(&self, now: Instant) -> bool {
        now >= self.at || self.cancel.load(Ordering::Relaxed)
    }
}

/// How often a wait with a [`Halt`] looks at its cancel flag.
const HALT_POLL: Duration = Duration::from_millis(20);

/// `follow` of each of `links`, read in order off the caller's thread; one per link. A link whose
/// follow outlasts `wait` (counted from when the thread starts that follow) gives `T::default()`
/// and the rest go on on a fresh thread; a link whose target is already stuck gives the default
/// without a follow. Once `halt` is reached, the links not answered yet give the default. A
/// thread left blocked ends when its mount answers or goes away; the folders that listed a link
/// into it unfollowed meanwhile then go to every [`Relist`].
pub fn follow_links<T: Default + Send + 'static>(
    links: Vec<PathBuf>,
    follow: fn(&Path) -> T,
    wait: Duration,
    halt: Option<Halt>,
) -> Vec<T> {
    let mut out: Vec<T> = std::iter::repeat_with(T::default)
        .take(links.len())
        .collect();
    if links.is_empty() {
        return out;
    }
    let network = places::network_mounts(std::fs::read("/proc/self/mounts").unwrap_or_default());
    let keys: Arc<Vec<PathBuf>> = Arc::new(links.iter().map(|l| stuck_key(l, &network)).collect());
    let links = Arc::new(links);
    let mut from = 0;
    loop {
        {
            let mut s = stuck();
            if from >= links.len() || halt.is_some_and(|h| h.reached(Instant::now())) {
                break;
            }
            if s.keys.len() >= MAX_STUCK_LINKS {
                s.capped.extend(links[from..].iter().map(|l| folder_of(l)));
                break;
            }
        }
        let (tx, rx) = std::sync::mpsc::channel::<(usize, Option<T>)>();
        // The link the thread is inside `follow` of and when that follow started; changed under
        // STUCK.
        let following: Arc<Mutex<Option<(usize, Instant)>>> = Arc::new(Mutex::new(None));
        // Raised under STUCK when the caller halts, so the thread starts no further follow.
        let quit = Arc::new(AtomicBool::new(false));
        let (l, k, f, q) = (links.clone(), keys.clone(), following.clone(), quit.clone());
        let spawned = std::thread::Builder::new()
            .name("listing-links".into())
            .spawn(move || {
                for i in from..l.len() {
                    let skip = {
                        let mut s = stuck();
                        if q.load(Ordering::Relaxed) {
                            break;
                        }
                        match s.keys.get_mut(&k[i]) {
                            Some(folders) => {
                                folders.insert(folder_of(&l[i]));
                                true
                            }
                            None => {
                                *lock(&f) = Some((i, Instant::now()));
                                false
                            }
                        }
                    };
                    let t = (!skip).then(|| follow(&l[i]));
                    // Held over the send, so a caller giving up on `i` sees either the answer or
                    // the follow still under way.
                    let mut s = stuck();
                    *lock(&f) = None;
                    let due = match t.as_ref().and_then(|_| s.keys.remove(&k[i])) {
                        Some(mut folders) => {
                            folders.append(&mut s.capped);
                            folders
                        }
                        None => BTreeSet::new(),
                    };
                    let sent = tx.send((i, t));
                    drop(s);
                    relist(due);
                    if sent.is_err() {
                        break;
                    }
                }
            });
        if spawned.is_err() {
            break;
        }
        let mut next = from;
        let mut since = Instant::now();
        let mut halted = false;
        while next < links.len() {
            let now = Instant::now();
            halted = halt.is_some_and(|h| h.reached(now));
            let until = since + wait;
            if !halted && now < until {
                let step = match halt {
                    Some(h) => (until.min(h.at) - now).min(HALT_POLL),
                    None => until - now,
                };
                match rx.recv_timeout(step) {
                    Ok((i, t)) => {
                        out[i] = t.unwrap_or_default();
                        next = i + 1;
                        since = Instant::now();
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        next = links.len();
                        break;
                    }
                }
                continue;
            }
            let mut s = stuck();
            if let Ok((i, t)) = rx.try_recv() {
                drop(s);
                out[i] = t.unwrap_or_default();
                next = i + 1;
                since = Instant::now();
                continue;
            }
            // A thread that has not reached `next` yet is late, not blocked.
            let started = match *lock(&following) {
                Some((i, at)) if i == next => at,
                _ => {
                    if halted {
                        quit.store(true, Ordering::Relaxed);
                        break;
                    }
                    since = Instant::now();
                    continue;
                }
            };
            if !halted && now < started + wait {
                since = started;
                continue;
            }
            (s.keys.entry(keys[next].clone()).or_default()).insert(folder_of(&links[next]));
            next += 1;
            break;
        }
        from = if halted { links.len() } else { next };
    }
    out
}

/// What a stuck follow of `link` is remembered by: the network mount its target names (read
/// without following, `..` taken lexically), so one dead mount stops every link into it, else the
/// link itself.
fn stuck_key(link: &Path, network: &std::collections::HashSet<PathBuf>) -> PathBuf {
    let Ok(target) = std::fs::read_link(link) else {
        return link.to_path_buf();
    };
    let mut lexical = PathBuf::new();
    for c in link
        .parent()
        .unwrap_or(Path::new("/"))
        .join(target)
        .components()
    {
        match c {
            std::path::Component::ParentDir => {
                lexical.pop();
            }
            std::path::Component::CurDir => {}
            c => lexical.push(c),
        }
    }
    network
        .iter()
        .filter(|m| lexical.starts_with(m))
        .max_by_key(|m| m.components().count())
        .cloned()
        .unwrap_or_else(|| link.to_path_buf())
}

pub fn item_at(path: &Path, globs: &MimeDb) -> Item {
    let listed = path.parent().map(hidden::Listed::read).unwrap_or_default();
    let mut it = item_with(path, is_link(path), target_of(path), &listed, globs);
    read_program(&mut it);
    it
}

/// [`item_at`]'s label without typing the item: a shortcut's name, else the file name.
pub fn label_at(path: &Path) -> String {
    match target_of(path).shortcut {
        Some(s) => s.name().to_string(),
        None => (path.file_name()).map_or(String::new(), |n| n.to_string_lossy().into_owned()),
    }
}

/// [`item_at`] of each of `paths`, in order, with the symlinks followed as a listing follows
/// them ([`follow_links`], up to `halt`), so a link into a dead mount reads unfollowed instead of
/// waiting.
pub fn items_at(paths: &[PathBuf], globs: &MimeDb, halt: Option<Halt>) -> Vec<Item> {
    let is_links: Vec<bool> = paths.iter().map(|p| is_link(p)).collect();
    let links = (paths.iter().zip(&is_links))
        .filter(|(_, l)| **l)
        .map(|(p, _)| p.clone())
        .collect();
    let mut targets = follow_links(links, link_target_of, LINK_WAIT, halt).into_iter();
    let mut lists: std::collections::HashMap<PathBuf, hidden::Listed> = Default::default();
    let mut items = (paths.iter().zip(is_links))
        .map(|(p, is_link)| {
            let dir = p.parent().unwrap_or(Path::new("/"));
            let listed =
                (lists.entry(dir.to_path_buf())).or_insert_with(|| hidden::Listed::read(dir));
            let target = match is_link {
                true => targets.next().unwrap_or_default(),
                false => target_of(p),
            };
            item_with(p, is_link, target, listed, globs)
        })
        .collect::<Vec<_>>();
    read_programs(&mut items, Instant::now() + PROGRAM_WAIT);
    items
}

/// Whether `p` itself is a symlink, from cached attributes: a mount root's own lstat would wait on
/// its file system.
fn is_link(p: &Path) -> bool {
    cached_statx(p, libc::AT_SYMLINK_NOFOLLOW, libc::STATX_TYPE)
        .is_some_and(|s| u32::from(s.stx_mode) & libc::S_IFMT == libc::S_IFLNK)
}

/// What an entry's listing reads through a symlink: everything that may wait on the target's
/// file system. The default is a link whose target never answered.
#[derive(Default)]
struct Target {
    /// A folder's or a mount root's attributes, which `meta` then leaves out.
    stat: Option<Stat>,
    mount_root: bool,
    meta: Option<std::fs::Metadata>,
    shortcut: Option<crate::apps::Shortcut>,
    allow_launching: bool,
    /// Read only through [`link_target_of`].
    program: Option<crate::program::Program>,
    /// Nothing is there: a link's target is missing, or the link leads to itself.
    gone: bool,
    followed: bool,
}

/// One stat follows a link for its folder-ness and what opens it. A mount root is described from
/// its cached attributes, and a folder from a [`statx`], since std's stat mounts an automount
/// point.
fn target_of(p: &Path) -> Target {
    let cached = cached_statx(p, 0, STAT_MASK);
    let mount_root = cached.as_ref().is_some_and(is_mount_root_stx);
    let stat = match &cached {
        Some(s) if mount_root => Some(Stat::of(s)),
        Some(s) if Stat::of(s).is_dir => statx(p, 0, STAT_MASK).map(|s| Stat::of(&s)),
        _ => None,
    };
    let (meta, gone) = match stat.is_none().then(|| std::fs::metadata(p)) {
        None => (None, false),
        Some(Ok(m)) => (Some(m), false),
        Some(Err(e)) => (None, is_gone(&e)),
    };
    let shortcut = meta.as_ref().and_then(|m| crate::apps::shortcut_at(p, m));
    let allow_launching = shortcut.is_none()
        && meta.as_ref().is_some_and(|m| m.is_file())
        && matches!(crate::apps::launchable(p), crate::apps::Launchable::Asks(_));
    Target {
        stat,
        mount_root,
        meta,
        shortcut,
        allow_launching,
        program: None,
        gone,
        followed: true,
    }
}

/// [`target_of`] a symlink, with its program read ([`Item::program`]) on the follow's thread, so
/// a target that hangs on its open is cut off by the follow's wait.
fn link_target_of(p: &Path) -> Target {
    let target = target_of(p);
    let program = (target.meta.as_ref())
        .filter(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .and_then(|_| crate::program::program_at(p));
    Target { program, ..target }
}

/// The size and modification time (seconds since the epoch) the Size and Date Modified columns
/// show for `p`: a link's own (lstat), else `meta`, what the listing read. None without either.
pub fn own_size_modified(
    p: &Path,
    is_link: bool,
    meta: Option<&std::fs::Metadata>,
) -> Option<(u64, Option<i64>)> {
    let read;
    let own = if is_link {
        read = std::fs::symlink_metadata(p).ok();
        read.as_ref()
    } else {
        meta
    }?;
    let modified = own.modified().ok().and_then(|t| dated(unix_secs(t)));
    Some((own.len(), modified))
}

/// `t` in whole seconds from 1970, negative before it.
pub(crate) fn unix_secs(t: std::time::SystemTime) -> i64 {
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => {
            let d = e.duration();
            -(d.as_secs() as i64) - i64::from(d.subsec_nanos() > 0)
        }
    }
}

/// A modification time as the Date Modified column shows it: 0 is none in every folder. gvfs gives
/// it a camera's or phone's folder that has no date; a flatpak or ostree tree dates every file 0
/// on purpose, which reads blank too.
fn dated(secs: i64) -> Option<i64> {
    (secs != 0).then_some(secs)
}

/// The size and date the columns show are a symlink's own, a shortcut's as its Properties sheet
/// reads them. `listed` is the folder's `.hidden`.
fn item_with(
    p: &Path,
    is_link: bool,
    target: Target,
    listed: &hidden::Listed,
    globs: &MimeDb,
) -> Item {
    let Target {
        stat,
        mount_root,
        meta,
        shortcut,
        allow_launching,
        program,
        gone,
        followed: _,
    } = target;
    let is_dir = match &stat {
        Some(s) => s.is_dir,
        None => meta.as_ref().is_some_and(|m| m.is_dir()),
    };
    let exec = meta
        .as_ref()
        .is_some_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    let takes_writes = meta.as_ref().is_some_and(crate::zipwrite::takes_writes);
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let hidden = p.file_name().is_some_and(|n| listed.hides(n));
    let (size, modified) = match (&stat, own_size_modified(p, is_link, meta.as_ref())) {
        (Some(s), None) => (s.size, dated(s.modified)),
        (_, own) => own.unwrap_or((0, None)),
    };
    let mime = if globs.is_empty() || is_dir {
        None
    } else {
        p.file_name()
            .and_then(|n| globs.mime_of_name(&n.to_string_lossy()))
    };
    let changed = (meta.as_ref().filter(|m| m.is_file())).map(|m| (m.ctime(), m.ctime_nsec()));
    let has_password = takes_writes
        && mime.as_deref() == Some("application/zip")
        && crate::archive::zip_flags_encryption(p);
    let shortcut = shortcut.map(Box::new);
    let (kind, describing) = match is_link && gone {
        true => (broken_shortcut_text(), None),
        false => type_text_outside_home(
            globs,
            p,
            (is_dir, is_link),
            shortcut.as_deref(),
            mime.as_deref(),
        ),
    };
    Item {
        name,
        path: p.to_path_buf(),
        is_dir,
        is_link,
        broken_link: is_link && gone,
        exec,
        program,
        hidden,
        size,
        modified,
        changed,
        mime,
        kind,
        describing,
        drive: None,
        mount_root,
        takes_writes,
        has_password,
        trashed: None,
        shortcut,
        allow_launching,
        folder_sized: false,
    }
}

/// The type, size and date a listing reads for a folder or a mount root. A mount root's are as
/// last cached, which a mount that stopped answering still gives.
struct Stat {
    is_dir: bool,
    size: u64,
    modified: i64,
}

impl Stat {
    fn of(stx: &libc::statx) -> Stat {
        Stat {
            is_dir: u32::from(stx.stx_mode) & libc::S_IFMT == libc::S_IFDIR,
            size: stx.stx_size,
            modified: stx.stx_mtime.tv_sec,
        }
    }
}

const STAT_MASK: libc::c_uint = libc::STATX_TYPE | libc::STATX_SIZE | libc::STATX_MTIME;

/// Whether a file system is mounted on `p` (following a link), asked without waiting on it: only
/// the mount table and cached attributes. An idle automount point, an autofs mount of its own, is
/// one.
pub fn is_mount_root(p: &Path) -> bool {
    cached_statx(p, 0, libc::STATX_TYPE).is_some_and(|s| is_mount_root_stx(&s))
}

fn is_mount_root_stx(stx: &libc::statx) -> bool {
    stx.stx_attributes & libc::STATX_ATTR_MOUNT_ROOT as u64 != 0
}

/// [`statx`] from cached attributes (`AT_STATX_DONT_SYNC`).
fn cached_statx(p: &Path, flags: libc::c_int, mask: libc::c_uint) -> Option<libc::statx> {
    statx(p, flags | libc::AT_STATX_DONT_SYNC, mask)
}

/// `statx` of `p` with `flags`, leaving an automount point unmounted (`AT_NO_AUTOMOUNT`).
fn statx(p: &Path, flags: libc::c_int, mask: libc::c_uint) -> Option<libc::statx> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    let flags = flags | libc::AT_NO_AUTOMOUNT;
    #[cfg(test)]
    tests::STATX_CALLS.with_borrow_mut(|c| c.push((p.to_path_buf(), flags)));
    let mut stx = std::mem::MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: `c` is a NUL-terminated path and `stx` a writable statx buffer.
    let r = unsafe { libc::statx(libc::AT_FDCWD, c.as_ptr(), flags, mask, stx.as_mut_ptr()) };
    // SAFETY: statx filled `stx` on success.
    (r == 0).then(|| unsafe { stx.assume_init() })
}

/// A file dialog's listed item and its Date Modified text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub item: Item,
    pub modified: String,
}

/// `dir` as a file dialog lists it: [`read_dir`]'s order, hidden entries
/// dropped unless `hidden`, and only the entries `keep` accepts, plus the links listed
/// unfollowed, which may yet open as folders. The Recent Items
/// place ([`places::RECENT`]) lists the recently used files instead.
pub fn dialog_rows(
    dir: &Path,
    globs: &MimeDb,
    hidden: bool,
    keep: impl FnMut(&Item) -> bool,
) -> std::io::Result<Vec<Row>> {
    dialog_rows_with(dir, globs, hidden, keep, link_target_of, LINK_WAIT)
}

fn dialog_rows_with(
    dir: &Path,
    globs: &MimeDb,
    hidden: bool,
    keep: impl FnMut(&Item) -> bool,
    follow: fn(&Path) -> Target,
    wait: Duration,
) -> std::io::Result<Vec<Row>> {
    if places::is_recent(dir) {
        let files = recent::RecentFiles::new().current(RECENT_LIMIT);
        return Ok(recent_rows(&files, globs, hidden, keep));
    }
    Ok(rows(
        try_entries_with(dir, globs, follow, wait)?,
        hidden,
        keep,
    ))
}

const RECENT_LIMIT: usize = 50;

/// `files` (newest first) as Recent Items lists them: each row's
/// `path` is the file's own, and a name already listed (the same name in
/// another folder) is left out, so a name picks one file.
fn recent_rows(
    files: &[PathBuf],
    globs: &MimeDb,
    hidden: bool,
    keep: impl FnMut(&Item) -> bool,
) -> Vec<Row> {
    let mut seen = std::collections::HashSet::new();
    let items = files
        .iter()
        .map(|p| item_at(p, globs))
        .filter(|i| seen.insert(i.name.clone()))
        .map(|i| (i, true));
    rows(items, hidden, keep)
}

/// The `paths` a search found as a file dialog lists them: hidden entries dropped unless
/// `hidden`, and only those `keep` accepts. A name may repeat, from another folder.
pub fn found_rows<'a>(
    paths: impl IntoIterator<Item = &'a Path>,
    globs: &MimeDb,
    hidden: bool,
    keep: impl FnMut(&Item) -> bool,
) -> Vec<Row> {
    let paths: Vec<PathBuf> = paths.into_iter().map(Path::to_path_buf).collect();
    let items = items_at(&paths, globs, None).into_iter().map(|i| (i, true));
    rows(items, hidden, keep)
}

/// `entries` a dialog lists: those not hidden (any, with `hidden`) that `keep` accepts or whose
/// target never answered.
fn rows(
    entries: impl IntoIterator<Item = (Item, bool)>,
    hidden: bool,
    mut keep: impl FnMut(&Item) -> bool,
) -> Vec<Row> {
    let is_12h = locale::is_12h();
    entries
        .into_iter()
        .filter(|(i, followed)| (hidden || !i.hidden) && (!followed || keep(i)))
        .map(|(item, _)| Row {
            modified: item
                .modified
                .map(|s| date_text(s, is_12h))
                .unwrap_or_default(),
            item,
        })
        .collect()
}

/// The type a listing and the Properties sheet give a program launcher
/// or a symlink, whatever it points at.
pub fn shortcut_text() -> String {
    tr!("type-shortcut")
}

/// The type a listing and the Properties sheet give a symlink to nothing.
pub fn broken_shortcut_text() -> String {
    tr!("type-broken-shortcut")
}

/// Whether following a link failed with `e` because nothing is there.
pub fn is_gone(e: &std::io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP)
    )
}

/// The type a listing and the Properties sheet give a web link.
pub fn web_shortcut_text() -> String {
    tr!("type-web-shortcut")
}

/// The Type column's text for `p`: a shortcut's own (a symlink is one), else [`kind_text_in`].
pub fn type_text(
    globs: &MimeDb,
    p: &Path,
    (is_dir, is_link): (bool, bool),
    shortcut: Option<&crate::apps::Shortcut>,
    mime: Option<&str>,
) -> String {
    match shortcut {
        Some(crate::apps::Shortcut::Link(_)) => web_shortcut_text(),
        Some(crate::apps::Shortcut::App(_)) => shortcut_text(),
        None if is_link => shortcut_text(),
        None => kind_text_in(globs, p, is_dir, mime),
    }
}

/// [`type_text`] and [`Item::describing`], typed by [`kind_outside_home`].
fn type_text_outside_home(
    globs: &MimeDb,
    p: &Path,
    (is_dir, is_link): (bool, bool),
    shortcut: Option<&crate::apps::Shortcut>,
    mime: Option<&str>,
) -> (String, Option<String>) {
    match shortcut {
        Some(crate::apps::Shortcut::Link(_)) => (web_shortcut_text(), None),
        Some(crate::apps::Shortcut::App(_)) => (shortcut_text(), None),
        None if is_link => (shortcut_text(), None),
        None => kind_outside_home(globs, p, is_dir, mime),
    }
}

/// A folder's type, the MIME comment (`props::comment_of`) when
/// shared-mime-info has one, else "TXT File" / "File".
pub fn kind_text_in(db: &MimeDb, path: &Path, is_dir: bool, mime: Option<&str>) -> String {
    if is_dir {
        return tr!("type-folder");
    }
    mime.and_then(|m| db.description(m))
        .unwrap_or_else(|| props::generic_type_name(path))
}

/// [`kind_text_in`] with no read under home: None while only the user's mime database could
/// describe `mime` ([`MimeDb::description_outside_home`]).
pub fn kind_text_outside_home(
    db: &MimeDb,
    path: &Path,
    is_dir: bool,
    mime: Option<&str>,
) -> Option<String> {
    if is_dir {
        return Some(tr!("type-folder"));
    }
    let described = match mime {
        Some(m) => db.description_outside_home(m)?,
        None => None,
    };
    Some(described.unwrap_or_else(|| props::generic_type_name(path)))
}

/// A listing's type text and [`Item::describing`]: [`kind_text_outside_home`]'s, or the generic
/// type and `mime` while only home's mime database could describe it.
pub fn kind_outside_home(
    db: &MimeDb,
    path: &Path,
    is_dir: bool,
    mime: Option<&str>,
) -> (String, Option<String>) {
    match kind_text_outside_home(db, path, is_dir, mime) {
        Some(text) => (text, None),
        None => (props::generic_type_name(path), mime.map(str::to_string)),
    }
}

/// The Date Modified text: the LC_TIME locale's [short date](locale::short_date), then the
/// [clock](locale::clock_text).
pub fn date_text(secs: i64, is_12h: bool) -> String {
    let tm = locale::localtime(secs);
    format!(
        "{} {}",
        locale::short_date(&tm),
        locale::clock_text(&tm, is_12h)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_type_only_homes_database_describes_lists_as_the_generic_type_until_it_is_read() {
        const INSIDE: &str = "REPRISE_LISTING_HOME_TYPE_TEST";
        if std::env::var_os(INSIDE).is_none() {
            crate::testfs::in_own_namespace(
                "listing::tests::a_type_only_homes_database_describes_lists_as_the_generic_type_until_it_is_read",
                INSIDE,
            );
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        // SAFETY: the child runs this one test, and no other thread reads the environment.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("XDG_DATA_HOME", home.join(".local/share"));
            std::env::set_var("XDG_DATA_DIRS", t.path().join("system"));
        }
        let local = t.path().join("local");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::write(local.join("notes.rhome"), "x").unwrap();
        std::os::unix::fs::symlink("notes.rhome", local.join("link")).unwrap();
        let db = Arc::new(MimeDb::parse(["50:application/x-reprise-home:*.rhome\n"]));
        let kinds = |items: &[Item]| -> Vec<(String, Option<String>)> {
            (items
                .iter()
                .map(|it| (it.kind.clone(), it.describing.clone())))
            .collect()
        };
        let Some(stopped) = crate::testfs::StoppedMount::over(&home) else {
            return;
        };
        let mut listed = {
            let (db, local) = (db.clone(), local.clone());
            crate::testfs::within(move || read_dir(&local, &db))
        };
        let pending = Some("application/x-reprise-home".to_string());
        assert_eq!(
            kinds(&listed),
            [(shortcut_text(), None), ("RHOME File".to_string(), pending)],
            "the link, then the file by its generic type"
        );
        let system = t.path().join("system/mime/application/x-reprise-home.xml");
        std::fs::create_dir_all(system.parent().unwrap()).unwrap();
        let xml =
            "<mime-type type=\"application/x-reprise-home\">\n<comment>System Notes</comment>\n";
        std::fs::write(&system, xml).unwrap();
        let again = {
            let (db, local) = (db.clone(), local.clone());
            crate::testfs::within(move || read_dir(&local, &db))
        };
        assert_eq!(
            kinds(&again),
            kinds(&listed),
            "the system's folders are read once per type"
        );
        std::fs::remove_file(&system).unwrap();
        drop(stopped);

        let described = home.join(".local/share/mime/application/x-reprise-home.xml");
        std::fs::create_dir_all(described.parent().unwrap()).unwrap();
        let xml =
            "<mime-type type=\"application/x-reprise-home\">\n<comment>Home Notes</comment>\n";
        std::fs::write(&described, xml).unwrap();
        listed.iter_mut().for_each(|it| it.describe(&db));
        let read = [(shortcut_text(), None), ("Home Notes".to_string(), None)];
        assert_eq!(kinds(&listed), read);
        assert_eq!(kinds(&read_dir(&local, &db)), read, "the read is kept");
    }

    #[test]
    fn try_read_dir_tells_an_unreadable_folder_from_an_empty_one() {
        let t = tempfile::tempdir().unwrap();
        let db = MimeDb::empty();
        assert!(try_read_dir(t.path(), &db).unwrap().is_empty());
        let gone = t.path().join("gone");
        assert_eq!(
            try_read_dir(&gone, &db).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        std::fs::write(&gone, "").unwrap();
        assert!(try_read_dir(&gone, &db).is_err(), "a file is no folder");
    }

    #[test]
    fn a_read_that_breaks_off_fails_the_listing() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.txt"), "").unwrap();
        let first = std::fs::read_dir(t.path()).unwrap().next().unwrap();
        let broken = [first, Err(std::io::Error::from_raw_os_error(libc::EACCES))];
        let listed = entries_of(t.path(), broken, &MimeDb::empty(), target_of, LINK_WAIT);
        assert_eq!(
            listed.map(|l| l.len()).unwrap_err().raw_os_error(),
            Some(libc::EACCES)
        );
    }

    #[test]
    fn a_listing_reads_programs_only_after_the_rest_and_until_its_wait() {
        let t = tempfile::tempdir().unwrap();
        let run = t.path().join("run.sh");
        std::fs::write(&run, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
        let read = std::fs::read_dir(t.path()).unwrap();
        let mut items = entries_of(t.path(), read, &MimeDb::empty(), target_of, LINK_WAIT).unwrap();
        assert_eq!(items[0].0.program, None, "the listing opens no file");
        let programs = |items: &mut Vec<(Item, bool)>, until| {
            read_programs(items.iter_mut().map(|(it, _)| it), until)
        };
        programs(&mut items, Instant::now());
        assert_eq!(items[0].0.program, None, "no read past the wait");
        programs(&mut items, Instant::now() + Duration::from_secs(60));
        assert_eq!(items[0].0.program, Some(crate::program::Program::Script));
    }

    #[test]
    fn a_links_program_is_read_with_its_target() {
        let t = tempfile::tempdir().unwrap();
        let run = t.path().join("run.sh");
        std::fs::write(&run, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&run, t.path().join("to-run")).unwrap();
        let read = std::fs::read_dir(t.path()).unwrap();
        let items = entries_of(t.path(), read, &MimeDb::empty(), link_target_of, LINK_WAIT);
        let got: Vec<_> = (items.unwrap().into_iter())
            .map(|(i, _)| (i.name, i.program))
            .collect();
        assert_eq!(
            got,
            [
                ("run.sh".to_string(), None),
                ("to-run".to_string(), Some(crate::program::Program::Script)),
            ]
        );
    }

    #[test]
    fn a_dialog_tells_an_unreadable_folder_from_an_empty_one() {
        let t = tempfile::tempdir().unwrap();
        let db = MimeDb::empty();
        let rows = |dir: &Path| dialog_rows(dir, &db, true, |_| true).map(|r| r.len());
        assert_eq!(rows(t.path()).unwrap(), 0);
        assert!(rows(&t.path().join("gone")).is_err(), "a folder not there");
        let shut = t.path().join("shut");
        std::fs::create_dir(&shut).unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
        let denied = rows(&shut);
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(denied.is_err(), "a folder that refuses its listing");
    }

    thread_local! {
        /// Each `statx` this thread made, with its flags.
        pub(super) static STATX_CALLS: std::cell::RefCell<Vec<(PathBuf, libc::c_int)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    #[test]
    fn a_listing_stats_its_folders_without_triggering_an_automount() {
        let t = tempfile::tempdir().unwrap();
        let share = t.path().join("share");
        std::fs::create_dir(&share).unwrap();
        std::fs::write(t.path().join("a.txt"), "").unwrap();
        STATX_CALLS.take();
        let items = try_read_dir(t.path(), &MimeDb::empty()).unwrap();
        let calls = STATX_CALLS.take();
        assert!(
            (calls.iter()).all(|(_, f)| f & libc::AT_NO_AUTOMOUNT != 0),
            "every statx leaves an automount point unmounted: {calls:?}"
        );
        assert!(
            (calls.iter()).any(|(p, f)| *p == share && f & libc::AT_STATX_DONT_SYNC == 0),
            "a folder's size and date come from a statx: {calls:?}"
        );
        assert!(items[0].is_dir && items[0].modified.is_some());
    }
    #[test]
    fn a_date_of_0_lists_as_none() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("DCIM")).unwrap();
        std::fs::write(t.path().join("a.jpg"), "").unwrap();
        for n in ["DCIM", "a.jpg"] {
            let f = std::fs::File::open(t.path().join(n)).unwrap();
            f.set_modified(std::time::UNIX_EPOCH).unwrap();
        }
        let items = try_read_dir(t.path(), &MimeDb::empty()).unwrap();
        assert_eq!(items.len(), 2);
        for it in items {
            assert_eq!(it.modified, None, "{}", it.name);
        }
    }
    #[test]
    fn folders_first_then_case_insensitive_with_hidden_flagged() {
        let t = tempfile::tempdir().unwrap();
        for n in ["b.txt", "A.txt", ".dot", "c.txt"] {
            std::fs::write(t.path().join(n), "").unwrap();
        }
        std::fs::write(t.path().join(".hidden"), "c.txt\n").unwrap();
        std::fs::create_dir(t.path().join("zdir")).unwrap();
        let items = read_dir(t.path(), &MimeDb::empty());
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            names,
            ["zdir", ".dot", ".hidden", "A.txt", "b.txt", "c.txt"]
        );
        let hidden: Vec<bool> = items.iter().map(|i| i.hidden).collect();
        assert_eq!(hidden, [false, true, true, false, false, true]);
        assert!(item_at(&t.path().join("c.txt"), &MimeDb::empty()).hidden);
        assert_eq!(items[0].kind, "File Folder");
        assert_eq!(items[4].kind, "TXT File");
    }
    #[test]
    fn a_trashed_item_is_labelled_by_its_original_name_and_one_without_a_record_by_its_own() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        for from in ["a", "b"] {
            let p = t.path().join(from).join("x.txt");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "1").unwrap();
            crate::trash::trash_in(&root, &p).unwrap();
        }
        std::fs::write(root.join("files/orphan.2.txt"), "1").unwrap();
        let items = read_bin(&root.join("files"), &MimeDb::empty());
        let got: Vec<(&str, &str)> = items.iter().map(|i| (i.name.as_str(), i.label())).collect();
        assert_eq!(
            got,
            [
                ("orphan.2.txt", "orphan.2.txt"),
                ("x.2.txt", "x.txt"),
                ("x.txt", "x.txt")
            ]
        );
    }

    #[test]
    fn a_trashed_file_is_typed_by_its_original_name() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        for name in ["notes", "a.txt"] {
            for from in ["one", "two"] {
                let p = t.path().join(from).join(name);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, "1").unwrap();
                crate::trash::trash_in(&root, &p).unwrap();
            }
        }
        std::fs::write(root.join("files/orphan.2"), "1").unwrap();
        let db = MimeDb::parse(["50:text/plain:*.txt\n"]);
        let items = read_bin(&root.join("files"), &db);
        let typed = |name: &str| {
            let it = items.iter().find(|i| i.name == name).expect(name);
            (it.mime.as_deref(), it.kind.as_str())
        };
        let text = kind_text_in(&db, Path::new("a.txt"), false, Some("text/plain"));
        assert_eq!(typed("notes.2"), (None, "File"));
        assert_eq!(typed("a.2.txt"), (Some("text/plain"), text.as_str()));
        assert_eq!(typed("orphan.2"), (None, "2 File"));
    }

    /// `name`'s size in the trash at `root` as the Recycle Bin lists it, None while unsized.
    fn bin_size(root: &Path, name: &str) -> Option<u64> {
        let items = read_bin(&root.join("files"), &MimeDb::empty());
        let it = items.iter().find(|i| i.name == name).expect(name);
        it.folder_sized.then_some(it.size)
    }

    #[test]
    fn a_trashed_folder_lists_with_the_bytes_its_cache_line_holds() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let dir = t.path().join("big");
        std::fs::create_dir_all(dir.join("inner")).unwrap();
        std::fs::write(dir.join("a"), [0u8; 100]).unwrap();
        std::fs::write(dir.join("inner/b"), [0u8; 50]).unwrap();
        std::fs::create_dir(t.path().join("empty")).unwrap();
        crate::trash::trash_in(&root, &dir).unwrap();
        crate::trash::trash_in(&root, &t.path().join("empty")).unwrap();
        assert_eq!(
            bin_size(&root, "big"),
            None,
            "without a cache line the listing walks nothing"
        );
        assert!(
            !root.join("directorysizes").exists(),
            "the listing writes nothing"
        );
        crate::bincap::used(&root);
        assert_eq!(bin_size(&root, "big"), Some(150));
        assert_eq!(bin_size(&root, "empty"), Some(0));
    }

    #[test]
    fn a_trashed_folder_whose_record_changed_since_its_cache_line_lists_unsized() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let dir = t.path().join("big");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a"), [0u8; 100]).unwrap();
        crate::trash::trash_in(&root, &dir).unwrap();
        crate::bincap::used(&root);
        assert_eq!(bin_size(&root, "big"), Some(100));
        let info = std::fs::File::options()
            .write(true)
            .open(root.join("info/big.trashinfo"))
            .unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(10);
        info.set_modified(later).unwrap();
        assert_eq!(bin_size(&root, "big"), None);
    }

    #[test]
    fn a_trusted_launcher_is_listed_by_its_name() {
        let t = tempfile::tempdir().unwrap();
        let app = "[Desktop Entry]\nType=Application\nName=Terminal\nExec=foot\nIcon=utilities-terminal\n";
        let link = "[Desktop Entry]\nType=Link\nName=Example\nURL=https://example.org/\n";
        crate::apps::write_launcher(&t.path().join("org.foot.desktop"), app).unwrap();
        crate::apps::write_launcher(&t.path().join("web.desktop"), link).unwrap();
        std::fs::write(t.path().join("plain.desktop"), app).unwrap();
        let items = read_dir(t.path(), &MimeDb::empty());
        let got: Vec<(&str, &str, Option<&str>)> = items
            .iter()
            .map(|i| {
                let icon = i.shortcut.as_ref().map(|s| s.icon());
                (i.name.as_str(), i.label(), icon)
            })
            .collect();
        assert_eq!(
            got,
            [
                ("org.foot.desktop", "Terminal", Some("utilities-terminal")),
                ("plain.desktop", "plain.desktop", None),
                ("web.desktop", "Example", Some("text-html")),
            ]
        );
    }
    #[test]
    fn a_shortcut_is_typed_as_its_sheet_types_it() {
        let t = tempfile::tempdir().unwrap();
        let app = "[Desktop Entry]\nType=Application\nName=Terminal\nExec=foot\n";
        let link = "[Desktop Entry]\nType=Link\nName=Example\nURL=https://example.org/\n";
        crate::apps::write_launcher(&t.path().join("app.desktop"), app).unwrap();
        crate::apps::write_launcher(&t.path().join("web.desktop"), link).unwrap();
        std::fs::write(t.path().join("plain.desktop"), app).unwrap();
        std::fs::create_dir(t.path().join("dir")).unwrap();
        std::fs::write(t.path().join("a.txt"), "").unwrap();
        std::os::unix::fs::symlink("dir", t.path().join("to-dir")).unwrap();
        std::os::unix::fs::symlink("a.txt", t.path().join("to-file")).unwrap();
        let kinds: Vec<(String, String)> = read_dir(t.path(), &MimeDb::empty())
            .into_iter()
            .map(|i| (i.name, i.kind))
            .collect();
        let want = [
            ("dir", "File Folder"),
            ("a.txt", "TXT File"),
            ("app.desktop", "Shortcut"),
            ("plain.desktop", "DESKTOP File"),
            ("to-dir", "Shortcut"),
            ("to-file", "Shortcut"),
            ("web.desktop", "Internet Shortcut"),
        ];
        let want: Vec<(String, String)> = want
            .iter()
            .map(|(n, k)| (n.to_string(), k.to_string()))
            .collect();
        assert_eq!(kinds, want);
    }

    #[test]
    fn items_at_keeps_the_order_and_follows_the_links() {
        let t = tempfile::tempdir().unwrap();
        let (dir, file) = (t.path().join("d"), t.path().join("f.txt"));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(&file, "x").unwrap();
        std::os::unix::fs::symlink(&dir, t.path().join("to-d")).unwrap();
        std::os::unix::fs::symlink("gone", t.path().join("dangling")).unwrap();
        let paths = ["to-d", "f.txt", "dangling", "d"].map(|n| t.path().join(n));
        let items = items_at(&paths, &MimeDb::empty(), None);
        let got: Vec<_> = (items.iter())
            .map(|i| (i.name.as_str(), i.is_link, i.is_dir))
            .collect();
        assert_eq!(
            got,
            [
                ("to-d", true, true),
                ("f.txt", false, false),
                ("dangling", true, false),
                ("d", false, true),
            ]
        );
    }

    #[test]
    fn a_symlink_lists_its_own_size_and_date() {
        let t = tempfile::tempdir().unwrap();
        let target = t.path().join("big.txt");
        std::fs::write(&target, vec![b'x'; 5000]).unwrap();
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        std::fs::File::options()
            .write(true)
            .open(&target)
            .unwrap()
            .set_modified(old)
            .unwrap();
        std::os::unix::fs::symlink("big.txt", t.path().join("link")).unwrap();
        let link = item_at(&t.path().join("link"), &MimeDb::empty());
        let own = std::fs::symlink_metadata(t.path().join("link")).unwrap();
        let sheet = props::glance(&t.path().join("link"), "link", &[]).unwrap();
        assert_eq!(link.size, "big.txt".len() as u64);
        assert_eq!(link.size, sheet.size);
        assert_ne!(link.modified, Some(1_000_000_000));
        assert_eq!(
            link.modified,
            own.modified()
                .ok()
                .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
        );
        assert_eq!(link.modified, sheet.modified);
        assert_eq!(item_at(&target, &MimeDb::empty()).size, 5000);
    }

    #[test]
    fn a_file_dated_before_1970_shows_its_date() {
        let t = tempfile::tempdir().unwrap();
        let old = t.path().join("old.txt");
        std::fs::write(&old, "x").unwrap();
        let before = |d| std::time::UNIX_EPOCH - d;
        let at = |t| {
            let file = std::fs::File::options().write(true).open(&old).unwrap();
            file.set_modified(t).unwrap();
            let sheet = props::glance(&old, "old.txt", &[]).unwrap().modified;
            let listed = item_at(&old, &MimeDb::empty()).modified;
            assert_eq!(listed, sheet, "the Properties sheet reads the same date");
            listed
        };
        assert_eq!(
            at(before(Duration::from_secs(20_822_400))),
            Some(-20_822_400)
        );
        assert_eq!(at(before(Duration::from_millis(1_500))), Some(-2));
        assert_eq!(at(std::time::UNIX_EPOCH), None);
    }
    #[test]
    fn a_symlink_to_a_folder_sorts_among_the_files() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("mfolder")).unwrap();
        std::fs::write(t.path().join("a.txt"), "x").unwrap();
        std::fs::write(t.path().join("c.txt"), "x").unwrap();
        std::os::unix::fs::symlink("mfolder", t.path().join("b link")).unwrap();
        let items = read_dir(t.path(), &MimeDb::empty());
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["mfolder", "a.txt", "b link", "c.txt"]);
        let link = &items[2];
        assert!(
            link.is_dir && !link.is_folder(),
            "opens as a folder, lists as a file"
        );
        assert_eq!(link.size, "mfolder".len() as u64);
        assert!(items[0].is_folder());
    }
    #[test]
    fn a_folder_lists_numbered_names_by_their_numbers() {
        let t = tempfile::tempdir().unwrap();
        for n in ["item10", "item2", "Item1", "item100"] {
            std::fs::write(t.path().join(n), "x").unwrap();
        }
        std::fs::create_dir(t.path().join("z9")).unwrap();
        let items = read_dir(t.path(), &MimeDb::empty());
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["z9", "Item1", "item2", "item10", "item100"]);
    }
    #[test]
    fn a_link_to_nothing_is_broken_until_its_target_is_there() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("README"), "x").unwrap();
        for (link, to) in [("works", "README"), ("gone", "nowhere"), ("loop", "loop")] {
            std::os::unix::fs::symlink(to, t.path().join(link)).unwrap();
        }
        let broken = || -> Vec<(String, String)> {
            (read_dir(t.path(), &MimeDb::empty()).into_iter())
                .filter(|i| i.broken_link)
                .map(|i| (i.name, i.kind))
                .collect()
        };
        let named = |n: &str| (n.to_string(), "Broken Shortcut".to_string());
        assert_eq!(broken(), [named("gone"), named("loop")]);
        let sheet = |n: &str| props::glance(&t.path().join(n), n, &[]).unwrap().type_name;
        assert_eq!(
            (sheet("gone"), sheet("works")),
            (broken_shortcut_text(), shortcut_text())
        );
        std::fs::write(t.path().join("nowhere"), "x").unwrap();
        assert_eq!(broken(), [named("loop")]);
    }

    #[test]
    fn a_symlink_whose_target_never_answers_lists_as_a_broken_link() {
        use std::os::unix::ffi::OsStrExt;
        // Opening a FIFO blocks until a writer comes, as a lookup on a stopped mount does.
        fn follow(p: &Path) -> Target {
            if std::fs::metadata(p).is_ok_and(|m| m.file_type().is_fifo()) {
                let _ = std::fs::File::open(p);
            }
            target_of(p)
        }
        use std::os::unix::fs::FileTypeExt;
        let t = tempfile::tempdir().unwrap();
        let fifo = t.path().join("pipe");
        let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c` is a NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        std::fs::create_dir(t.path().join("folder")).unwrap();
        std::fs::write(t.path().join("doc.txt"), "x").unwrap();
        std::os::unix::fs::symlink("folder", t.path().join("a live")).unwrap();
        std::os::unix::fs::symlink("pipe", t.path().join("b dead.txt")).unwrap();
        let started = std::time::Instant::now();
        let items = read_dir_with(
            t.path(),
            &MimeDb::empty(),
            follow,
            Duration::from_millis(200),
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        let by = |n: &str| items.iter().find(|i| i.name == n).unwrap();
        let live = by("a live");
        assert!(
            live.is_link && live.is_dir,
            "a link that answered opens as a folder"
        );
        let dead = by("b dead.txt");
        assert!(dead.is_link && !dead.is_dir && dead.shortcut.is_none());
        assert_eq!(dead.kind, shortcut_text());
        assert!(!dead.broken_link, "it may still answer");
        assert_eq!(dead.size, "pipe".len() as u64, "the link's own size");
        assert!(by("folder").is_folder());
        assert_eq!(by("doc.txt").size, 1);
        // Lets the blocked follow return.
        drop(std::fs::File::options().write(true).open(&fifo));
    }
    /// A folder in a temp dir holding `pipe`, a FIFO whose open blocks until a writer comes, as a
    /// lookup on a stopped mount does, and `folder`.
    fn dead_and_live() -> tempfile::TempDir {
        use std::os::unix::ffi::OsStrExt;
        let t = tempfile::tempdir().unwrap();
        let c = std::ffi::CString::new(t.path().join("pipe").as_os_str().as_bytes()).unwrap();
        // SAFETY: `c` is a NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        std::fs::create_dir(t.path().join("folder")).unwrap();
        t
    }

    fn unblock(fifo: &Path) {
        use std::os::unix::fs::OpenOptionsExt;
        drop(
            std::fs::File::options()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(fifo),
        );
    }

    #[test]
    fn a_dead_link_sorted_before_a_live_one_leaves_the_live_one_followed() {
        use std::os::unix::fs::FileTypeExt;
        fn follow(p: &Path) -> Target {
            if std::fs::metadata(p).is_ok_and(|m| m.file_type().is_fifo()) {
                let _ = std::fs::File::open(p);
            }
            target_of(p)
        }
        let t = dead_and_live();
        std::os::unix::fs::symlink("pipe", t.path().join("a dead")).unwrap();
        std::os::unix::fs::symlink("folder", t.path().join("b live")).unwrap();
        std::os::unix::fs::symlink("folder", t.path().join("c live")).unwrap();
        let items = read_dir_with(
            t.path(),
            &MimeDb::empty(),
            follow,
            Duration::from_millis(200),
        );
        let by = |n: &str| items.iter().find(|i| i.name == n).unwrap();
        assert!(!by("a dead").is_dir);
        assert!(by("b live").is_dir, "b live opens as a folder");
        assert!(by("c live").is_dir, "c live opens as a folder");
        unblock(&t.path().join("pipe"));
    }

    #[test]
    fn relisting_a_dead_link_twenty_times_keeps_live_links_and_one_blocked_follow() {
        use std::os::unix::fs::FileTypeExt;
        use std::sync::atomic::AtomicUsize;
        static BLOCKED: AtomicUsize = AtomicUsize::new(0);
        fn follow(p: &Path) -> Target {
            if std::fs::metadata(p).is_ok_and(|m| m.file_type().is_fifo()) {
                BLOCKED.fetch_add(1, Ordering::SeqCst);
                let _ = std::fs::File::open(p);
                BLOCKED.fetch_sub(1, Ordering::SeqCst);
            }
            target_of(p)
        }
        let t = dead_and_live();
        std::os::unix::fs::symlink("pipe", t.path().join("a dead")).unwrap();
        std::os::unix::fs::symlink("folder", t.path().join("b live")).unwrap();
        for n in 0..20 {
            let items = read_dir_with(
                t.path(),
                &MimeDb::empty(),
                follow,
                Duration::from_millis(100),
            );
            let live = items.iter().find(|i| i.name == "b live").unwrap();
            assert!(live.is_dir, "b live opens as a folder in listing {n}");
        }
        assert_eq!(
            BLOCKED.load(Ordering::SeqCst),
            1,
            "one follow stays blocked"
        );
        unblock(&t.path().join("pipe"));
    }

    #[test]
    fn a_folder_that_listed_a_dead_link_is_due_again_once_its_target_answers() {
        use std::os::unix::fs::FileTypeExt;
        fn follow(p: &Path) -> Target {
            if std::fs::metadata(p).is_ok_and(|m| m.file_type().is_fifo()) {
                let _ = std::fs::File::open(p);
            }
            target_of(p)
        }
        let t = dead_and_live();
        std::os::unix::fs::symlink("pipe", t.path().join("a dead")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let relist = Relist::new(move || {
            let _ = tx.send(());
        });
        let wait = Duration::from_millis(100);
        for _ in 0..2 {
            let items = read_dir_with(t.path(), &MimeDb::empty(), follow, wait);
            let dead = items.iter().find(|i| i.name == "a dead").unwrap();
            assert!(!dead.is_dir, "the dead link lists unfollowed");
        }
        assert!(
            !relist.take().contains(t.path()),
            "nothing is due while the target hangs"
        );
        unblock(&t.path().join("pipe"));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut due = BTreeSet::new();
        while !due.contains(t.path()) && std::time::Instant::now() < deadline {
            let _ = rx.recv_timeout(Duration::from_millis(100));
            due.extend(relist.take());
        }
        assert!(
            due.contains(t.path()),
            "the folder is due once the target answers"
        );
        drop(relist);
    }

    #[test]
    fn a_dialog_keeps_a_link_listed_unfollowed_that_its_filter_refuses() {
        use std::os::unix::fs::FileTypeExt;
        fn follow(p: &Path) -> Target {
            if std::fs::metadata(p).is_ok_and(|m| m.file_type().is_fifo()) {
                let _ = std::fs::File::open(p);
            }
            target_of(p)
        }
        let t = dead_and_live();
        std::os::unix::fs::symlink("pipe", t.path().join("dead")).unwrap();
        std::os::unix::fs::symlink("gone", t.path().join("broken")).unwrap();
        std::fs::write(t.path().join("a.png"), "").unwrap();
        std::fs::write(t.path().join("b.txt"), "").unwrap();
        let rows = dialog_rows_with(
            t.path(),
            &MimeDb::empty(),
            false,
            |i| i.is_dir || i.name.ends_with(".txt"),
            follow,
            Duration::from_millis(100),
        )
        .unwrap();
        let names: Vec<&str> = rows.iter().map(|r| r.item.name.as_str()).collect();
        assert_eq!(names, ["folder", "b.txt", "dead"]);
        unblock(&t.path().join("pipe"));
    }

    /// Follows that wait for the test: every follow is counted, and one of a link named `held*`
    /// blocks until [`open`] lets that entry (1 for the first follow of the link, 2 for the
    /// second) through, and a [`Relist`] wake run on its thread afterwards blocks until
    /// [`open_wake`] does. Any other link answers at once.
    mod gate {
        use std::cell::RefCell;
        use std::collections::{HashMap, HashSet};
        use std::path::{Path, PathBuf};
        use std::sync::Mutex;

        type Entry = (PathBuf, usize);
        static ENTERED: Mutex<Option<HashMap<PathBuf, usize>>> = Mutex::new(None);
        static OPEN: Mutex<Option<HashSet<Entry>>> = Mutex::new(None);
        static WAKE_OPEN: Mutex<Option<HashSet<Entry>>> = Mutex::new(None);
        thread_local!(static LAST: RefCell<Option<Entry>> = const { RefCell::new(None) });

        fn has(set: &Mutex<Option<HashSet<Entry>>>, e: &Entry) -> bool {
            set.lock().unwrap().as_ref().is_some_and(|s| s.contains(e))
        }

        pub fn follow(p: &Path) -> bool {
            let n = {
                let mut e = ENTERED.lock().unwrap();
                let n = e
                    .get_or_insert_default()
                    .entry(p.to_path_buf())
                    .or_default();
                *n += 1;
                *n
            };
            if !(p.file_name()).is_some_and(|n| n.to_string_lossy().starts_with("held")) {
                return true;
            }
            let e = (p.to_path_buf(), n);
            LAST.with(|l| *l.borrow_mut() = Some(e.clone()));
            reprisebus::testbus::until("the follow is let through", || has(&OPEN, &e));
            true
        }

        pub fn wake() {
            if let Some(e) = LAST.with(|l| l.borrow().clone()) {
                reprisebus::testbus::until("the wake is let through", || has(&WAKE_OPEN, &e));
            }
        }

        pub fn entered(p: &Path, n: usize) {
            reprisebus::testbus::until("the follow starts", || {
                let e = ENTERED.lock().unwrap();
                e.as_ref().and_then(|e| e.get(p)).copied() == Some(n)
            });
        }

        pub fn open(p: &Path, n: usize) {
            (OPEN.lock().unwrap().get_or_insert_default()).insert((p.to_path_buf(), n));
        }

        pub fn open_wake(p: &Path, n: usize) {
            (WAKE_OPEN.lock().unwrap().get_or_insert_default()).insert((p.to_path_buf(), n));
        }
    }

    /// Lists `links` on a thread of its own, as a second listing would while a first one runs.
    fn list_aside(links: Vec<PathBuf>, wait: Duration) -> std::thread::JoinHandle<Vec<bool>> {
        std::thread::spawn(move || follow_links(links, gate::follow, wait, None))
    }

    #[test]
    fn a_wait_running_out_after_the_last_answer_ends_the_listing() {
        let t = tempfile::tempdir().unwrap();
        let held = t.path().join("held");
        let _relist = Relist::new(gate::wake);
        let first = list_aside(vec![held.clone()], Duration::from_secs(5));
        gate::entered(&held, 1);
        // A second listing marks the link stuck while the first one's follow is under way, so
        // the first one's answer hands its folder to the wake, which then holds the thread past
        // the wait.
        let second = follow_links(
            vec![held.clone()],
            gate::follow,
            Duration::from_millis(20),
            None,
        );
        assert_eq!(second, [false], "the second listing gives up on the link");
        gate::open(&held, 1);
        let first = first.join();
        gate::open_wake(&held, 1);
        gate::open(&held, 2);
        assert_eq!(
            first.ok(),
            Some(vec![true]),
            "the first listing ends with its answer"
        );
    }

    #[test]
    fn a_link_thread_late_to_reach_a_link_leaves_it_unmarked() {
        let t = tempfile::tempdir().unwrap();
        let (held, late) = (t.path().join("held"), t.path().join("late"));
        let _relist = Relist::new(gate::wake);
        let wait = Duration::from_secs(1);
        let first = list_aside(vec![held.clone(), late.clone()], wait);
        gate::entered(&held, 1);
        let second = follow_links(
            vec![held.clone()],
            gate::follow,
            Duration::from_millis(1),
            None,
        );
        assert_eq!(second, [false], "the second listing gives up on the link");
        // The first answer's wake holds the thread before `late` for longer than the wait.
        gate::open(&held, 1);
        std::thread::sleep(wait + wait / 2);
        gate::open_wake(&held, 1);
        // The thread follows `late` once the wake lets it through, and nothing stays marked.
        assert!(first.join().unwrap()[0], "held is followed");
        gate::entered(&late, 1);
        reprisebus::testbus::until("late is not marked stuck", || {
            !stuck().keys.contains_key(&late)
        });
        gate::open(&held, 2);
    }

    #[test]
    fn a_follow_that_starts_late_gets_its_whole_wait() {
        let t = tempfile::tempdir().unwrap();
        let (held, late) = (t.path().join("held"), t.path().join("held-late"));
        let _relist = Relist::new(gate::wake);
        let wait = Duration::from_secs(5);
        let first = list_aside(vec![held.clone(), late.clone()], wait);
        gate::entered(&held, 1);
        let second = follow_links(
            vec![held.clone()],
            gate::follow,
            Duration::from_millis(1),
            None,
        );
        assert_eq!(second, [false], "the second listing gives up on the link");
        // The first answer's wake holds the thread 3.5 s before it starts on `late`, whose follow
        // then runs until 6 s: past the wait from the answer, 2.5 s inside the wait from its start.
        let answered = Instant::now();
        gate::open(&held, 1);
        std::thread::sleep(Duration::from_millis(3500));
        gate::open_wake(&held, 1);
        gate::entered(&late, 1);
        std::thread::sleep(
            (answered + Duration::from_secs(6)).saturating_duration_since(Instant::now()),
        );
        gate::open(&late, 1);
        gate::open_wake(&late, 1);
        assert_eq!(
            first.join().unwrap(),
            [true, true],
            "late answers within its wait"
        );
        gate::open(&held, 2);
    }

    #[test]
    fn a_stuck_follow_that_returns_makes_only_its_own_folders_due() {
        let (x, y) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (in_x, in_y) = (x.path().join("held"), y.path().join("held"));
        let relist = Relist::new(|| {});
        let wait = Duration::from_millis(20);
        assert_eq!(
            follow_links(vec![in_x.clone()], gate::follow, wait, None),
            [false]
        );
        assert_eq!(
            follow_links(vec![in_y.clone()], gate::follow, wait, None),
            [false]
        );
        gate::open(&in_x, 1);
        gate::open_wake(&in_x, 1);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut due = BTreeSet::new();
        while !due.contains(x.path()) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            due.extend(relist.take());
        }
        assert!(due.contains(x.path()), "x is due once its link answers");
        assert!(!due.contains(y.path()), "y's link still hangs");
        gate::open(&in_y, 1);
        gate::open_wake(&in_y, 1);
    }

    #[test]
    fn links_left_at_the_halts_deadline_come_back_unfollowed() {
        let t = tempfile::tempdir().unwrap();
        let (held, after) = (t.path().join("held"), t.path().join("after"));
        let cancel = AtomicBool::new(false);
        let halt = Halt {
            at: Instant::now() + Duration::from_millis(100),
            cancel: &cancel,
        };
        let started = Instant::now();
        let links = vec![held.clone(), after];
        let got = follow_links(links, gate::follow, Duration::from_secs(5), Some(halt));
        assert_eq!(got, [false, false]);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "well before the wait"
        );
        gate::open(&held, 1);
        gate::open_wake(&held, 1);
    }

    #[test]
    fn a_cancelled_halt_stops_waiting_on_a_link() {
        let t = tempfile::tempdir().unwrap();
        let held = t.path().join("held");
        let cancel = AtomicBool::new(false);
        let halt = Halt {
            at: Instant::now() + Duration::from_secs(60),
            cancel: &cancel,
        };
        let started = Instant::now();
        let got = std::thread::scope(|s| {
            s.spawn(|| {
                gate::entered(&held, 1);
                cancel.store(true, Ordering::Relaxed);
            });
            follow_links(
                vec![held.clone()],
                gate::follow,
                Duration::from_secs(30),
                Some(halt),
            )
        });
        assert_eq!(got, [false]);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "well before the wait"
        );
        gate::open(&held, 1);
        gate::open_wake(&held, 1);
    }

    #[test]
    fn a_stuck_follow_is_remembered_by_the_network_mount_its_target_names() {
        let t = tempfile::tempdir().unwrap();
        let network = std::collections::HashSet::from([PathBuf::from("/mnt/nas")]);
        let link = t.path().join("a");
        std::os::unix::fs::symlink("/mnt/nas/share/../x", &link).unwrap();
        assert_eq!(stuck_key(&link, &network), PathBuf::from("/mnt/nas"));
        let local = t.path().join("b");
        std::os::unix::fs::symlink("/mnt/nas2/x", &local).unwrap();
        assert_eq!(stuck_key(&local, &network), local, "not under /mnt/nas");
    }

    #[test]
    fn a_program_is_an_executable_script_or_elf_file() {
        let t = tempfile::tempdir().unwrap();
        let put = |n: &str, bytes: &[u8], m: u32| {
            std::fs::write(t.path().join(n), bytes).unwrap();
            std::fs::set_permissions(t.path().join(n), std::fs::Permissions::from_mode(m)).unwrap();
        };
        put("elf", b"\x7fELF\x02", 0o755);
        put("photo.png", b"\x89PNG", 0o755);
        put("plain.sh", b"#!/bin/sh\n", 0o644);
        put("run.sh", b"#!/bin/sh\n", 0o755);
        use crate::program::Program;
        let program: Vec<(String, Option<Program>)> = read_dir(t.path(), &MimeDb::empty())
            .into_iter()
            .map(|i| (i.name, i.program))
            .collect();
        assert_eq!(
            program,
            [
                ("elf".into(), Some(Program::Binary)),
                ("photo.png".into(), None),
                ("plain.sh".into(), None),
                ("run.sh".into(), Some(Program::Script)),
            ]
        );
    }

    #[test]
    fn exec_is_a_regular_file_with_an_execute_bit() {
        let t = tempfile::tempdir().unwrap();
        let mode = |n: &str, m: u32| {
            std::fs::write(t.path().join(n), "").unwrap();
            std::fs::set_permissions(t.path().join(n), std::fs::Permissions::from_mode(m)).unwrap();
        };
        mode("plain", 0o644);
        mode("tool", 0o755);
        mode("owner", 0o700);
        std::fs::create_dir(t.path().join("dir")).unwrap();
        let exec: Vec<(String, bool)> = read_dir(t.path(), &MimeDb::empty())
            .into_iter()
            .map(|i| (i.name, i.exec))
            .collect();
        assert_eq!(
            exec,
            [
                ("dir".into(), false),
                ("owner".into(), true),
                ("plain".into(), false),
                ("tool".into(), true),
            ]
        );
    }
    #[test]
    fn dialog_rows_drop_hidden_entries_and_what_keep_refuses() {
        let t = tempfile::tempdir().unwrap();
        for n in ["b.txt", "a.png", ".dot.txt", "listed.txt"] {
            std::fs::write(t.path().join(n), "").unwrap();
        }
        std::fs::write(t.path().join(".hidden"), "listed.txt\n").unwrap();
        std::fs::create_dir(t.path().join("dir")).unwrap();
        let rows = dialog_rows(t.path(), &MimeDb::empty(), false, |i| {
            i.is_dir || i.name.ends_with(".txt")
        })
        .unwrap();
        let names: Vec<&str> = rows.iter().map(|r| r.item.name.as_str()).collect();
        assert_eq!(names, ["dir", "b.txt"]);
        assert_eq!(rows[1].item.path, t.path().join("b.txt"));
        assert!(!rows[1].modified.is_empty(), "a file's date is formatted");
    }
    #[test]
    fn dialog_rows_keep_hidden_entries_flagged_when_asked() {
        let t = tempfile::tempdir().unwrap();
        for n in ["b.txt", ".dot.txt", "listed.txt", ".x.png"] {
            std::fs::write(t.path().join(n), "").unwrap();
        }
        std::fs::write(t.path().join(".hidden"), "listed.txt\n").unwrap();
        let rows = dialog_rows(t.path(), &MimeDb::empty(), true, |i| {
            i.name.ends_with(".txt")
        })
        .unwrap();
        let named: Vec<(&str, bool)> = (rows.iter())
            .map(|r| (r.item.name.as_str(), r.item.hidden))
            .collect();
        assert_eq!(
            named,
            [(".dot.txt", true), ("b.txt", false), ("listed.txt", true)]
        );
    }
    #[test]
    fn recent_rows_keep_each_files_path_and_the_newest_of_a_name() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("old")).unwrap();
        let (new, old, pic) = (
            t.path().join("notes.txt"),
            t.path().join("old/notes.txt"),
            t.path().join("pic.png"),
        );
        for p in [&new, &old, &pic] {
            std::fs::write(p, "").unwrap();
        }
        let rows = recent_rows(&[new.clone(), pic, old], &MimeDb::empty(), false, |i| {
            i.name.ends_with(".txt")
        });
        let got: Vec<(&str, &Path)> = rows
            .iter()
            .map(|r| (r.item.name.as_str(), r.item.path.as_path()))
            .collect();
        assert_eq!(got, [("notes.txt", new.as_path())]);
    }
    #[test]
    fn a_folder_with_a_file_system_mounted_on_it_is_a_mount_root() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("file"), "").unwrap();
        let db = MimeDb::empty();
        let proc = item_at(Path::new("/proc"), &db);
        assert!(proc.mount_root && proc.is_dir, "/proc is a mounted folder");
        assert!(is_mount_root(Path::new("/proc")));
        assert!(!item_at(t.path(), &db).mount_root, "a plain folder");
        assert!(!item_at(&t.path().join("file"), &db).mount_root, "a file");
    }

    #[test]
    fn date_text_is_the_locales_short_date_and_the_clock() {
        // 2026-09-13 20:25 local: build the epoch from the components.
        let secs = crate::locale::mktime(2026, 9, 13, 20, 25, 0);
        let date = crate::locale::short_date(&crate::locale::localtime(secs));
        assert_eq!(date_text(secs, true), format!("{date} 8:25 PM"));
        assert_eq!(date_text(secs, false), format!("{date} 20:25"));
        let early = crate::locale::mktime(2026, 12, 1, 1, 59, 0);
        let date = crate::locale::short_date(&crate::locale::localtime(early));
        assert_eq!(date_text(early, true), format!("{date} 1:59 AM"));
        assert_eq!(date_text(early, false), format!("{date} 01:59"));
    }

    #[test]
    fn a_zip_that_takes_writes_lists_whether_it_has_a_password() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::write(d.join("a.txt"), "secret").unwrap();
        let zip = |name: &str, options: &[&str]| {
            let made = std::process::Command::new("bsdtar")
                .current_dir(d)
                .args(["--format", "zip"])
                .args(options)
                .args(["-cf", name, "a.txt"])
                .status()
                .unwrap();
            assert!(made.success());
        };
        zip("plain.zip", &[]);
        zip(
            "locked.zip",
            &["--options", "zip:encryption=aes256", "--passphrase", "pw"],
        );
        zip(
            "read-only.zip",
            &["--options", "zip:encryption=aes256", "--passphrase", "pw"],
        );
        let read_only = std::fs::Permissions::from_mode(0o444);
        std::fs::set_permissions(d.join("read-only.zip"), read_only).unwrap();
        let db = MimeDb::parse(["50:application/zip:*.zip\n"]);
        let items = read_dir(d, &db);
        let has = |name: &str| {
            items
                .iter()
                .find(|i| i.name == name)
                .expect(name)
                .has_password
        };
        assert!(has("locked.zip"));
        assert!(!has("plain.zip"));
        assert!(
            !has("read-only.zip"),
            "only a zip that takes writes is read"
        );
        assert!(!has("a.txt"));
    }
}
