//! Which process and which app a session bus peer is ([`app_identity`]), and whether it runs in a
//! Flatpak sandbox, which may own any name under its app id.
//!
//! A file a Flatpak peer names opens inside its sandbox's root ([`Identities::files`]). The peer is
//! often the app's `xdg-dbus-proxy`, whose root shows the host's folders, so the root comes from
//! `$XDG_RUNTIME_DIR/.flatpak/<instance>/bwrapinfo.json`, which only programs outside the sandbox
//! can write. Its `child-pid` counts only while that process shows the same app and instance in the
//! recorded mount namespace, not the host's, and still runs once its root is open. That namespace
//! must also be the peer's own, unless the peer is the proxy, which runs outside it.

use crate::mutex::lock;
use std::collections::HashMap;
use std::io::Read;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use zbus::Connection;
use zbus::fdo::ConnectionCredentials;
use zbus::message::Header;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppIdentity {
    /// A Flatpak app by its app id, or a strictly confined snap by `<snap>_<app>`, the id of the
    /// desktop entry snapd exports for it. The sandbox set it; the app can't change it.
    Sandboxed { app_id: String },
    /// Outside any sandbox, so trusted as the user is; `desktop_id` names the Reprise app scope it
    /// runs in (no `.desktop`), which whatever that program starts shares.
    Host { desktop_id: Option<String> },
    /// Gone, or showing too little of itself to tell; never trusted.
    Unknown,
}

/// Which app `peer` on `conn` is, read through the pidfd the bus gives for it (dbus-broker and
/// dbus-daemon 1.15+ do). A peer without one, or gone, is [`AppIdentity::Unknown`].
pub async fn app_identity(conn: &Connection, peer: &str) -> AppIdentity {
    identity_under(conn, peer, Path::new("/proc")).await
}

async fn identity_under(conn: &Connection, peer: &str, proc: &Path) -> AppIdentity {
    let seen = seen_peer(conn, peer, proc).await;
    seen.map_or(AppIdentity::Unknown, |s| s.placement().into())
}

/// [`app_identity`] for a grant: a sandboxed peer counts only as the Flatpak app
/// [`scoped_flatpak_app`] reads, never as a snap.
pub(crate) async fn granted_identity_under(
    conn: &Connection,
    peer: &str,
    proc: &Path,
) -> AppIdentity {
    let Some(seen) = seen_peer(conn, peer, proc).await else {
        return AppIdentity::Unknown;
    };
    match seen.placement() {
        Placement::Host { desktop_id } => AppIdentity::Host { desktop_id },
        _ => (seen.scoped_flatpak_app())
            .map_or(AppIdentity::Unknown, |app_id| AppIdentity::Sandboxed { app_id }),
    }
}

impl From<Placement> for AppIdentity {
    fn from(placement: Placement) -> Self {
        match placement {
            Placement::Host { desktop_id } => AppIdentity::Host { desktop_id },
            Placement::Flatpak { app_id: Some(app_id) }
            | Placement::Snap { app_id: Some(app_id) } => AppIdentity::Sandboxed { app_id },
            _ => AppIdentity::Unknown,
        }
    }
}

/// Where a process runs, by the rules of docs/security.md, "Sandboxed programs".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Outside any sandbox; `desktop_id` names the Reprise app scope it runs in (no `.desktop`).
    Host { desktop_id: Option<String> },
    /// Its root holds Flatpak's `/.flatpak-info`, or it runs in an `app-flatpak-*` scope; `app_id`
    /// is None when neither names an app.
    Flatpak { app_id: Option<String> },
    /// A strict or devmode snap: a `snap.*` AppArmor profile, else a `snap.*` scope, but not a
    /// classic snap, which shares our mount namespace and has no enforced profile; `app_id`,
    /// `<snap>_<app>`, is None when neither names an app.
    Snap { app_id: Option<String> },
    /// Gone by the time it was read, or hiding its root inside a pid namespace.
    Unknown,
}

/// Where the process `pidfd` names, `pid` here, runs, read from `proc`. The reads count only if it
/// still runs after them, so `pid` was not reused.
pub fn placement(pidfd: BorrowedFd<'_>, pid: i32, proc: &Path) -> Placement {
    seen_live(pidfd, pid, proc).map_or(Placement::Unknown, |s| s.placement())
}

/// The Flatpak app the process `pidfd` names runs as, read as [`placement`] does but only from
/// what the app can't write ([`Seen::scoped_flatpak_app`]). A grant reads this one.
pub fn scoped_flatpak_app(pidfd: BorrowedFd<'_>, pid: i32, proc: &Path) -> Option<String> {
    seen_live(pidfd, pid, proc)?.scoped_flatpak_app()
}

/// The Flatpak app process `pid` belongs to: [`scoped_flatpak_app`]'s, or the one whose calls it
/// passes on as its `xdg-dbus-proxy`. The process is the one that holds `pid` now.
pub fn calling_flatpak_app(pid: u32, proc: &Path) -> Option<String> {
    let pidfd = crate::pidfd::open(pid).ok()?;
    seen_live(pidfd.as_fd(), i32::try_from(pid).ok()?, proc)?.flatpak_app()
}

/// The Flatpak app id or snap `<snap>_<app>`, a classic snap's too, of the process `pidfd` names,
/// by its cgroup and AppArmor label alone: a name to show, never a grant. The root is left out, as
/// it may lie on a mount that never answers.
pub fn unit_app(pidfd: BorrowedFd<'_>, pid: i32, proc: &Path) -> Option<String> {
    let seen = seen(pidfd, pid, proc, |_| None)?;
    // Without the mount namespace a classic snap reads as any other.
    let named = Seen { host_mnt: None, ..seen };
    match named.placement() {
        Placement::Flatpak { app_id } | Placement::Snap { app_id } => app_id,
        Placement::Host { .. } | Placement::Unknown => None,
    }
}

fn seen_live(pidfd: BorrowedFd<'_>, pid: i32, proc: &Path) -> Option<Seen> {
    seen(pidfd, pid, proc, |dir| {
        let root = open_at(dir, c"root", libc::O_PATH | libc::O_DIRECTORY);
        root.as_ref().and_then(flatpak_info_at)
    })
}

fn seen(
    pidfd: BorrowedFd<'_>,
    pid: i32,
    proc: &Path,
    info: impl FnOnce(&std::fs::File) -> Option<Option<String>>,
) -> Option<Seen> {
    let dir = std::fs::File::open(proc.join(pid.to_string())).ok()?;
    let mnt_ns = ns_at(&dir, c"ns/mnt");
    let ours = std::fs::File::open(proc.join("self")).ok().and_then(|own| ns_at(&own, c"ns/mnt"));
    let seen = Seen {
        flatpak_info: info(&dir),
        cgroup: read_at(&dir, c"cgroup"),
        label: read_at(&dir, c"attr/apparmor/current"),
        pid_namespaced: read_at(&dir, c"status").map(|s| pid_namespaced(&s)),
        mnt_ns,
        host_mnt: mnt_ns.zip(ours).map(|(theirs, ours)| theirs == ours),
    };
    let running = read_at(&dir, c"stat").is_some_and(|s| runs(&s));
    (running && alive(pidfd)).then_some(seen)
}

/// Where the files a peer names by path are, read afresh for each use.
#[derive(Debug)]
pub enum Files {
    /// Outside any sandbox: the user's own.
    Host,
    /// A Flatpak app's: what lies under its sandbox's root, held open, is what it can open.
    /// The root is the app's own, never that of the `xdg-dbus-proxy` the bus may name.
    Flatpak { app_id: String, root: OwnedFd },
    /// A snap's, `app_id` `<snap>_<app>`: it sees the whole home, so only `snap`'s own folders
    /// count. `snap` is the instance name.
    Snap { app_id: String, snap: String },
    /// Gone, or not told apart: none.
    Unknown,
}

/// What `/proc/<pid>` showed of a live process. A non-dumpable process hides its root and
/// AppArmor label; its cgroup and status stay readable.
#[derive(Debug, Default)]
struct Seen {
    /// The text of the `/.flatpak-info` at its root, empty when it can't be read; Some(None)
    /// when there is none, None when that can't be told.
    flatpak_info: Option<Option<String>>,
    cgroup: Option<String>,
    label: Option<String>,
    /// Whether it runs in a pid namespace of its own, as bubblewrap puts every Flatpak app.
    pid_namespaced: Option<bool>,
    /// The inode of its mount namespace.
    mnt_ns: Option<u64>,
    /// Whether that is our own mount namespace, taken for the host's; None when either is hidden.
    host_mnt: Option<bool>,
}

impl Seen {
    fn placement(&self) -> Placement {
        let scopes = || self.cgroup.as_deref().into_iter().flat_map(units);
        if let Some(Some(info)) = &self.flatpak_info {
            let app_id = app_of_flatpak_info(info);
            return Placement::Flatpak { app_id };
        }
        if let Some(unit) =
            scopes().find(|u| u.starts_with("app-flatpak-") && u.ends_with(".scope"))
        {
            let app_id = flatpak_scope_app(unit);
            return Placement::Flatpak { app_id };
        }
        if let Some(app_id) = self.snap() {
            return Placement::Snap { app_id };
        }
        let host = Placement::Host { desktop_id: scopes().find_map(scope_app) };
        match self.flatpak_info {
            Some(_) => host,
            None if self.cgroup.is_some() && self.pid_namespaced == Some(false) => host,
            None => Placement::Unknown,
        }
    }

    /// The strict or devmode snap it runs in, by its AppArmor label and only without one by its
    /// scope; the inner None when that names no app. snapd puts a classic snap's profile in
    /// complain mode, as a devmode one's, but gives only the classic snap no mount namespace of
    /// its own.
    fn snap(&self) -> Option<Option<String>> {
        let host_mnt = self.host_mnt == Some(true);
        match self.label.as_deref().map(str::trim) {
            Some(label) => {
                let classic = host_mnt && label.ends_with("(complain)");
                (label.starts_with("snap.") && !classic).then(|| snap_of_label(label))
            }
            None if host_mnt => None,
            None => (self.cgroup.as_deref().into_iter().flat_map(units))
                .find(|u| u.starts_with("snap.") && u.ends_with(".scope"))
                .map(snap_of_scope),
        }
    }

    /// [`Seen::flatpak_app`] of a process in a pid namespace, which the app's bus proxy is not.
    fn scoped_flatpak_app(&self) -> Option<String> {
        self.flatpak_app().filter(|_| self.pid_namespaced == Some(true))
    }

    /// The app of the user manager's `app-flatpak-<id>-<n>.scope` it runs in, in no snap, with a
    /// readable `/.flatpak-info` naming the same app.
    fn flatpak_app(&self) -> Option<String> {
        if self.snap().is_some() {
            return None;
        }
        let app = self.cgroup.as_deref()?.lines().find_map(user_flatpak_scope_app)?;
        let Some(Some(info)) = &self.flatpak_info else {
            return None;
        };
        (app_of_flatpak_info(info).as_ref() == Some(&app)).then_some(app)
    }
}

/// The most of a `.flatpak-info` read; Flatpak writes a few KiB.
const INFO_BYTES: u64 = 64 * 1024;

/// [`Seen::flatpak_info`] under the root `root`. Whether it is there is told without following a
/// link; its text is read only from a regular file, opened without blocking on a FIFO.
fn flatpak_info_at(root: &OwnedFd) -> Option<Option<String>> {
    const INFO: &std::ffi::CStr = c".flatpak-info";
    // SAFETY: an all-zero stat is valid for fstatat to fill.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `INFO` is NUL-terminated, `st` live, `root` an open directory.
    let r = unsafe {
        libc::fstatat(root.as_raw_fd(), INFO.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW)
    };
    if r != 0 {
        let absent = std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT);
        return absent.then_some(None);
    }
    Some(Some(read_small_at(root, INFO, INFO_BYTES).unwrap_or_default()))
}

/// At most `max` bytes of regular file `name` in `dir`; `O_NONBLOCK` so a FIFO can't hold it.
fn read_small_at(dir: &impl AsRawFd, name: &std::ffi::CStr, max: u64) -> Option<String> {
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    let file = std::fs::File::from(open_at(dir, name, flags)?);
    let mut text = String::new();
    let regular = file.metadata().is_ok_and(|m| m.is_file());
    (regular && file.take(max).read_to_string(&mut text).is_ok()).then_some(text)
}

/// The inode of the namespace `name` (`ns/mnt`) in a `/proc/<pid>` folder `dir`.
fn ns_at(dir: &impl AsRawFd, name: &std::ffi::CStr) -> Option<u64> {
    // SAFETY: an all-zero stat is valid for fstatat to fill.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `name` is NUL-terminated, `st` live, `dir` an open directory.
    let r = unsafe { libc::fstatat(dir.as_raw_fd(), name.as_ptr(), &mut st, 0) };
    (r == 0).then_some(st.st_ino)
}

fn open_at(dir: &impl AsRawFd, name: &std::ffi::CStr, flags: libc::c_int) -> Option<OwnedFd> {
    // SAFETY: `name` is NUL-terminated and `dir` an open directory.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags | libc::O_CLOEXEC) };
    // SAFETY: a fresh fd nothing else owns.
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Not only UTF-8: `stat` and `status` hold the name, which the kernel cuts inside a letter.
fn read_at(dir: &impl AsRawFd, name: &std::ffi::CStr) -> Option<String> {
    let mut bytes = Vec::new();
    std::fs::File::from(open_at(dir, name, libc::O_RDONLY)?).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Whether the process `pidfd` names has not been reaped.
fn alive(pidfd: BorrowedFd<'_>) -> bool {
    crate::pidfd::signal(&pidfd, 0).is_ok()
}

fn app_of_flatpak_info(info: &str) -> Option<String> {
    key_of_flatpak_info(info, "[Application]", "name")
}

fn key_of_flatpak_info(info: &str, header: &str, key: &str) -> Option<String> {
    let value = reprisexdg::keyfile::group(info, header).remove(key)?;
    (!value.is_empty()).then(|| value.into_owned())
}

/// The number `key` is set to at the top level of a `bwrapinfo.json`, which bubblewrap writes
/// as one flat object of numbers.
fn json_number(json: &str, key: &str) -> Option<u64> {
    let at = json.find(&format!("\"{key}\""))? + key.len() + 2;
    let value = json[at..].trim_start().strip_prefix(':')?.trim_start();
    let digits = value.bytes().take_while(u8::is_ascii_digit).count();
    value[..digits].parse().ok()
}

/// The systemd unit each line of a `/proc/<pid>/cgroup` puts the process in.
fn units(cgroup: &str) -> impl Iterator<Item = &str> {
    cgroup.lines().map(|l| l.rsplit('/').next().unwrap_or(""))
}

/// The app of a cgroup v2 line that puts the process right in a Flatpak scope in a user manager's
/// app.slice, or since systemd 263 in that app's own `app-<app id>.slice` there.
fn user_flatpak_scope_app(line: &str) -> Option<String> {
    let rest = line.strip_prefix("0::/user.slice/user-")?;
    let (uid, rest) = rest.split_once(".slice/user@")?;
    let (manager, path) = rest.split_once(".service/app.slice/")?;
    let uid_ok = !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit()) && uid == manager;
    let (slice, unit) = path.rsplit_once('/').map_or((None, path), |(s, u)| (Some(s), u));
    let app = flatpak_scope_app(unit)?;
    let own = |slice: &str| {
        let named = slice.strip_prefix("app-").and_then(|s| s.strip_suffix(".slice"));
        named.is_some_and(|id| crate::services::unescape(id) == app)
    };
    (uid_ok && slice.is_none_or(own)).then_some(app)
}

/// The app id in the scope Flatpak runs an app in, `app-flatpak-<app id>-<pid>.scope`, which
/// writes a `-` in the id as `\x2d`.
pub(crate) fn flatpak_scope_app(unit: &str) -> Option<String> {
    let named = unit.strip_prefix("app-flatpak-")?.strip_suffix(".scope")?;
    let (app, pid) = named.rsplit_once('-')?;
    let pid = !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit());
    (pid && !app.is_empty()).then(|| crate::services::unescape(app))
}

/// `<snap>_<app>` from a snap's AppArmor label, `snap.<snap>.<app> (enforce)`.
fn snap_of_label(label: &str) -> Option<String> {
    snap_app(label.split_whitespace().next()?.strip_prefix("snap.")?)
}

/// `<snap>_<app>` from the scope snapd runs a snap's app in, `snap.<snap>.<app>-<uuid>.scope`.
pub fn snap_of_scope(unit: &str) -> Option<String> {
    const UUID_CHARS: usize = 36;
    let named = unit.strip_prefix("snap.")?.strip_suffix(".scope")?;
    let cut = named.len().checked_sub(UUID_CHARS + 1)?;
    (named.as_bytes()[cut] == b'-').then(|| snap_app(&named[..cut]))?
}

fn snap_app(snap_dot_app: &str) -> Option<String> {
    let (snap, app) = snap_dot_app.split_once('.')?;
    (!snap.is_empty() && !app.is_empty()).then(|| format!("{snap}_{app}"))
}

/// The desktop entry id in a Reprise app scope unit, `app-reprise-<id>-<suffix>.scope`, unescaped.
/// The id is unit-escaped and the suffix joined by `x`, so the id ends at the last dash.
pub fn scope_app(unit: &str) -> Option<String> {
    let rest = unit.strip_prefix("app-reprise-")?.strip_suffix(".scope")?;
    let (id, suffix) = rest.rsplit_once('-')?;
    if id.is_empty() || suffix.is_empty() {
        return None;
    }
    Some(crate::services::unescape(id))
}

/// Whether `/proc/<pid>/status` gives the process more than one pid (`NSpid`), one per nested
/// pid namespace.
fn pid_namespaced(status: &str) -> bool {
    status
        .lines()
        .find_map(|l| l.strip_prefix("NSpid:"))
        .is_some_and(|pids| pids.split_whitespace().count() > 1)
}

/// Whether `/proc/<pid>/stat` describes a process that has not exited: its state, after the
/// command's closing parenthesis, is neither zombie nor dead.
fn runs(stat: &str) -> bool {
    stat.rsplit_once(')')
        .and_then(|(_, rest)| rest.trim_start().chars().next())
        .is_some_and(|state| !matches!(state, 'Z' | 'X' | 'x'))
}

/// [`app_identity`] kept per unique bus name, which the bus never hands out twice. A well-known
/// name is looked up by its current owner. [`Identities::forget`] a name once it leaves the bus.
pub struct Identities {
    proc: PathBuf,
    /// `$XDG_RUNTIME_DIR`, where Flatpak records each sandbox it runs.
    runtime: Option<PathBuf>,
    known: Mutex<HashMap<String, AppIdentity>>,
}

impl Default for Identities {
    fn default() -> Self {
        Self::under("/proc")
    }
}

impl Identities {
    /// Identities read from the process tree at `proc` in place of `/proc`.
    pub fn under(proc: impl Into<PathBuf>) -> Self {
        Identities {
            proc: proc.into(),
            runtime: reprisexdg::runtime_dir(),
            known: Mutex::default(),
        }
    }

    /// Reads Flatpak's records from `runtime` in place of `$XDG_RUNTIME_DIR`.
    pub fn with_runtime_dir(self, runtime: impl Into<PathBuf>) -> Self {
        Identities { runtime: Some(runtime.into()), ..self }
    }

    pub async fn of(&self, conn: &Connection, peer: &str) -> AppIdentity {
        // A peer-to-peer connection has no bus to ask.
        if conn.unique_name().is_none() {
            return AppIdentity::Unknown;
        }
        let unique = match peer.starts_with(':') {
            true => peer.to_string(),
            false => match crate::name_owner(conn, peer).await {
                Some(owner) => owner,
                None => return AppIdentity::Unknown,
            },
        };
        if let Some(known) = lock(&self.known).get(&unique) {
            return known.clone();
        }
        let identity = identity_under(conn, &unique, &self.proc).await;
        // Unknown may be a bus hiccup, so it is asked again next time.
        if identity != AppIdentity::Unknown {
            lock(&self.known).insert(unique, identity.clone());
        }
        identity
    }

    /// What a share of `sender`, a unique name, is counted under: a sandboxed app is one however
    /// many connections it opens.
    pub async fn cap_key(&self, conn: &Connection, sender: &str) -> String {
        match self.of(conn, sender).await {
            AppIdentity::Sandboxed { app_id } => app_id,
            AppIdentity::Host { .. } => sender.to_string(),
            // A sandboxed app may keep a connection whose process is gone, so these share as well.
            AppIdentity::Unknown => String::new(),
        }
    }

    pub fn forget(&self, name: &str) {
        lock(&self.known).remove(name);
    }

    /// Forget every name, for a new connection: it never hears of names that left before it.
    pub fn clear(&self) {
        lock(&self.known).clear();
    }

    /// Where the files `peer` names are; a Flatpak root lives as long as its holder keeps it.
    pub async fn files(&self, conn: &Connection, peer: &str) -> Files {
        if conn.unique_name().is_none() {
            return Files::Unknown;
        }
        let Some(peer) = seen_peer(conn, peer, &self.proc).await else {
            return Files::Unknown;
        };
        match (peer.placement(), peer.flatpak_info.flatten(), peer.mnt_ns) {
            (Placement::Host { .. }, ..) => Files::Host,
            (Placement::Flatpak { app_id: Some(app_id) }, Some(info), Some(ns)) => {
                match self.flatpak_root(&app_id, &info, ns) {
                    Some(root) => Files::Flatpak { app_id, root },
                    None => Files::Unknown,
                }
            }
            (Placement::Snap { app_id: Some(app_id) }, ..) => match app_id.rsplit_once('_') {
                // An app name holds no `_`; a snap instance name may.
                Some((snap, _)) => Files::Snap { snap: snap.to_string(), app_id },
                None => Files::Unknown,
            },
            _ => Files::Unknown,
        }
    }

    /// The root of the sandbox of the `app_id` instance its peer's `.flatpak-info` `info` names,
    /// the peer in mount namespace `peer_ns`; the module doc lists what must check out.
    fn flatpak_root(&self, app_id: &str, info: &str, peer_ns: u64) -> Option<OwnedFd> {
        const RECORD_BYTES: u64 = 4096;
        let instance = key_of_flatpak_info(info, "[Instance]", "instance-id")?;
        if !instance.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let proxied =
            key_of_flatpak_info(info, "[Instance]", "session-bus-proxy").as_deref() == Some("true");
        // Never the peer's own root: it may be the app's `xdg-dbus-proxy`, which shows the host's.
        let folder = self.runtime.as_ref()?.join(".flatpak").join(&instance);
        let record = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(folder);
        let json = read_small_at(&record.ok()?, c"bwrapinfo.json", RECORD_BYTES)?;
        let child = u32::try_from(json_number(&json, "child-pid")?).ok()?;
        let recorded_ns = json_number(&json, "mnt-namespace")?;
        let pidfd = crate::pidfd::open(child).ok()?;
        let host_ns = ns_at(&std::fs::File::open(self.proc.join("self")).ok()?, c"ns/mnt")?;
        let dir = std::fs::File::open(self.proc.join(child.to_string())).ok()?;
        let root = open_at(&dir, c"root", libc::O_PATH | libc::O_DIRECTORY)?;
        let own = flatpak_info_at(&root).flatten()?;
        let same = app_of_flatpak_info(&own).as_deref() == Some(app_id)
            && key_of_flatpak_info(&own, "[Instance]", "instance-id") == Some(instance);
        let ns = ns_at(&dir, c"ns/mnt");
        // A proxied peer is the proxy, outside the sandbox; any other runs inside it.
        let peer_fits = (ns == Some(peer_ns)) != proxied;
        let walled = ns == Some(recorded_ns) && ns != Some(host_ns) && peer_fits;
        let running = read_at(&dir, c"stat").is_some_and(|s| runs(&s));
        (same && walled && running && alive(pidfd.as_fd())).then_some(root)
    }
}

/// The first peer in `name`'s queue, its owner first, that is not `sandboxed`; an error when nobody
/// owns the name.
pub(crate) async fn host_owner_by<F: Future<Output = bool>>(
    conn: &Connection,
    name: &str,
    sandboxed: impl Fn(String) -> F,
) -> zbus::Result<Option<String>> {
    let dbus = zbus::fdo::DBusProxy::new(conn).await?;
    let name = zbus::names::WellKnownName::try_from(name)?;
    for peer in dbus.list_queued_owners(name).await? {
        if !sandboxed(peer.to_string()).await {
            return Ok(Some(peer.to_string()));
        }
    }
    Ok(None)
}

/// Whether `peer` runs in a sandbox, as [`placement`] tells it. A peer the bus gives no process fd
/// for, that is gone, or whose root can't be read counts as sandboxed.
pub async fn sandboxed(conn: &Connection, peer: &str) -> bool {
    sandboxed_under(conn, peer, Path::new("/proc")).await
}

pub(crate) async fn sandboxed_under(conn: &Connection, peer: &str, proc: &Path) -> bool {
    // A hidden root leaves `flatpak_info` None, which `placement` lets pass as the host's.
    let host =
        |s: Seen| s.flatpak_info == Some(None) && matches!(s.placement(), Placement::Host { .. });
    !seen_peer(conn, peer, proc).await.is_some_and(host)
}

/// Whether `peer` on `conn` runs outside any sandbox by [`placement`] alone: unlike
/// [`sandboxed`], a hidden root (a non-dumpable process) passes when its cgroup and status do.
pub(crate) async fn on_host(conn: &Connection, peer: &str, proc: &Path) -> bool {
    let seen = seen_peer(conn, peer, proc).await;
    seen.is_some_and(|s| matches!(s.placement(), Placement::Host { .. }))
}

/// Refuses method calls from sandboxed peers with AccessDenied. Flatpak lets an app own and call
/// any name under its app id, and only its AppArmor profile keeps a snap off a name, so a service
/// on an `org.reprise.*` name checks each caller.
#[derive(Clone, Debug)]
pub struct HostOnly {
    proc: PathBuf,
}

impl Default for HostOnly {
    fn default() -> Self {
        HostOnly::under(Path::new("/proc"))
    }
}

impl HostOnly {
    /// Reads processes under `proc` instead of `/proc`.
    pub fn under(proc: &Path) -> HostOnly {
        HostOnly { proc: proc.to_path_buf() }
    }

    pub async fn sandboxed(&self, conn: &Connection, peer: &str) -> bool {
        sandboxed_under(conn, peer, &self.proc).await
    }

    /// Whose calls to `name` to trust: Flatpak lets an app with that id own the name while
    /// Reprise's service waits in its queue. An error also when nobody owns it.
    pub async fn owner_of(&self, conn: &Connection, name: &str) -> zbus::Result<Option<String>> {
        host_owner_by(conn, name, |peer| async move { self.sandboxed(conn, &peer).await }).await
    }

    pub async fn check(&self, conn: &Connection, header: &Header<'_>) -> zbus::fdo::Result<()> {
        let refused = || zbus::fdo::Error::AccessDenied("not from a sandbox".into());
        let sender = header.sender().ok_or_else(refused)?;
        if !self.sandboxed(conn, sender).await {
            return Ok(());
        }
        let member = header.member().map_or("", |m| m.as_str());
        let interface = header.interface().map_or("", |i| i.as_str());
        log::warn!("refused {interface}.{member} from sandboxed peer {sender}");
        Err(refused())
    }
}

/// Whether `peer` on `conn` is the process `pid`; not when the bus gives no process fd for it, and
/// an error when the bus doesn't answer.
pub async fn is_process(conn: &Connection, peer: &str, pid: u32) -> zbus::Result<bool> {
    let fd = process_fd(conn, peer).await?;
    // A pidfd that still names `pid` means that process is alive and is the peer.
    Ok(fd.is_some_and(|fd| pid_of(&fd) == Some(pid)))
}

/// `peer`'s pid, read through the pidfd the bus gives; None without one or once it is gone.
pub async fn pid(conn: &Connection, peer: &str) -> Option<u32> {
    pid_of(&process_fd(conn, peer).await.ok()??)
}

/// `peer`'s [`pid`] and [`placement`], read through one pidfd.
pub async fn placed_pid(conn: &Connection, peer: &str) -> Option<(u32, Placement)> {
    let fd = process_fd(conn, peer).await.ok()??;
    let pid = pid_of(&fd)?;
    let placed = placement(fd.as_fd(), i32::try_from(pid).ok()?, Path::new("/proc"));
    Some((pid, placed))
}

/// `peer`'s process, read under `proc` through the pidfd the bus gives; None without one or once it
/// is gone.
async fn seen_peer(conn: &Connection, peer: &str, proc: &Path) -> Option<Seen> {
    let fd = process_fd(conn, peer).await.ok()??;
    let pid = i32::try_from(pid_of(&fd)?).ok()?;
    seen_live(fd.as_fd(), pid, proc)
}

async fn process_fd(conn: &Connection, peer: &str) -> zbus::Result<Option<zbus::OwnedFd>> {
    let reply = conn
        .call_method(
            Some(crate::DBUS),
            crate::DBUS_PATH,
            Some(crate::DBUS),
            "GetConnectionCredentials",
            &(peer,),
        )
        .await?;
    let credentials = reply.body().deserialize::<ConnectionCredentials>()?;
    Ok(credentials.into_process_fd())
}

/// The pid a pidfd refers to; None once the process is gone or outside this pid namespace.
fn pid_of(fd: &impl AsFd) -> Option<u32> {
    crate::pidfd::pid_of(fd).ok().flatten()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::process::{Child, Command};

    pub(crate) use crate::testbus::{Bus, bus};

    pub(crate) fn sandboxed_proc() -> tempfile::TempDir {
        proc_showing(&[("root/.flatpak-info", "[Application]\nname=x\n")])
    }

    #[test]
    fn the_app_is_named_in_the_application_group() {
        let info =
            "[Application]\nname=org.example.Sync\nruntime=runtime/x\n\n[Instance]\nname=other\n";
        assert_eq!(app_of_flatpak_info(info).as_deref(), Some("org.example.Sync"));
        assert_eq!(app_of_flatpak_info("[Instance]\nname=x\n"), None);
    }

    const USER: &str = "0::/user.slice/user-1000.slice/user@1000.service/app.slice";

    /// A `proc` folder where this process runs and shows `files`: paths under `/proc/<pid>`, texts.
    pub(crate) fn proc_showing(files: &[(&str, &str)]) -> tempfile::TempDir {
        let proc = tempfile::tempdir().unwrap();
        let dir = proc.path().join(std::process::id().to_string());
        std::fs::create_dir_all(dir.join("root")).unwrap();
        std::fs::write(dir.join("stat"), "42 (app) S 1 42\n").unwrap();
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        proc
    }

    /// What `Identities` under `proc` make of a fresh peer on `bus`, asked by its unique name and
    /// by a well-known name it owns.
    fn identity_on(bus: &Bus, proc: &Path) -> (AppIdentity, AppIdentity) {
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (us, peer) = (connect(), connect());
        let name = peer.unique_name().unwrap().to_string();
        zbus::block_on(async {
            peer.request_name("org.example.Peer").await.unwrap();
            let ids = Identities::under(proc);
            let by_unique = ids.of(&us, &name).await;
            ids.forget(&name);
            (by_unique, ids.of(&us, "org.example.Peer").await)
        })
    }

    #[test]
    fn a_flatpak_peer_is_the_app_its_flatpak_info_names() {
        let bus = bus();
        let proc = proc_showing(&[
            ("root/.flatpak-info", "[Application]\nname=org.example.Chat\n"),
            ("cgroup", &format!("{USER}/app-reprise-firefox-1ax2.scope\n")),
            ("status", "NSpid:\t4242\t2\n"),
        ]);
        let chat = AppIdentity::Sandboxed { app_id: "org.example.Chat".into() };
        assert_eq!(identity_on(&bus, proc.path()), (chat.clone(), chat));
    }

    #[test]
    fn a_host_peer_is_the_app_whose_scope_it_runs_in() {
        let bus = bus();
        let scoped = proc_showing(&[
            ("cgroup", &format!("{USER}/app-reprise-reprise\\x2dnotepad-s7x1ax2x3.scope\n")),
            ("status", "NSpid:\t4242\n"),
        ]);
        let notepad = AppIdentity::Host { desktop_id: Some("reprise-notepad".into()) };
        assert_eq!(identity_on(&bus, scoped.path()), (notepad.clone(), notepad));
        let unscoped = proc_showing(&[
            ("cgroup", "0::/user.slice/user-1000.slice/session-7.scope\n"),
            ("status", "NSpid:\t4242\n"),
        ]);
        let host = AppIdentity::Host { desktop_id: None };
        assert_eq!(identity_on(&bus, unscoped.path()), (host.clone(), host));
    }

    #[test]
    fn a_peer_gone_from_the_bus_or_its_process_is_unknown() {
        let bus = bus();
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let us = connect();
        let host = proc_showing(&[("cgroup", USER), ("status", "NSpid:\t4242\n")]);
        let ids = Identities::under(host.path());
        let leaving = connect();
        let gone = leaving.unique_name().unwrap().to_string();
        zbus::block_on(async {
            use futures_util::StreamExt;
            let dbus = zbus::fdo::DBusProxy::new(&us).await.unwrap();
            let mut left =
                dbus.receive_name_owner_changed_with_args(&[(0, gone.as_str())]).await.unwrap();
            leaving.close().await.unwrap();
            // A unique name changes owner only as it leaves.
            left.next().await.unwrap();
            assert_eq!(ids.of(&us, &gone).await, AppIdentity::Unknown, "left");
            assert_eq!(ids.of(&us, ":1.999").await, AppIdentity::Unknown);
            assert_eq!(ids.of(&us, "org.example.Nobody").await, AppIdentity::Unknown);
        });
        let zombie = proc_showing(&[("stat", "42 (app) Z 1 42\n"), ("cgroup", USER)]);
        assert_eq!(identity_on(&bus, zombie.path()).0, AppIdentity::Unknown, "exited");
    }

    /// What `Identities` under `proc`, reading Flatpak's records in `runtime`, make of the files
    /// of a fresh peer on `bus`.
    fn files_on(bus: &Bus, proc: &Path, runtime: &Path) -> Files {
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (us, peer) = (connect(), connect());
        let name = peer.unique_name().unwrap().to_string();
        let ids = Identities::under(proc).with_runtime_dir(runtime);
        zbus::block_on(ids.files(&us, &name))
    }

    const APP_INFO: &str = "[Application]\nname=org.example.App\n\n[Instance]\ninstance-id=7\n";

    /// A sleeping process standing in for a sandbox's first one, killed on drop.
    struct Sleeper(Child);

    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn sleeper() -> Sleeper {
        Sleeper(Command::new("sleep").arg("60").spawn().unwrap())
    }

    /// A `proc` where this process is the peer of instance 7 of `org.example.App` and `child` its
    /// sandbox, each root holding its files, and a runtime folder recording `child`.
    fn flatpak_run(
        child: u32,
        peer_files: &[(&str, &str)],
        child_files: &[(&str, &str)],
    ) -> (tempfile::TempDir, tempfile::TempDir) {
        let proc = proc_showing(peer_files);
        for (pid, path, text) in [
            ("self", "ns/mnt", "host"),
            (&std::process::id().to_string(), "ns/mnt", "peer"),
            (&child.to_string(), "stat", "2 (bwrap) S 1 2\n"),
            (&child.to_string(), "ns/mnt", "sandbox"),
        ] {
            let path = proc.path().join(pid).join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let root = proc.path().join(child.to_string()).join("root");
        for (path, text) in child_files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let ns = std::os::unix::fs::MetadataExt::ino(
            &std::fs::metadata(proc.path().join(format!("{child}/ns/mnt"))).unwrap(),
        );
        let runtime = tempfile::tempdir().unwrap();
        let record = runtime.path().join(".flatpak/7");
        std::fs::create_dir_all(&record).unwrap();
        let json = format!("{{\n    \"child-pid\": {child},\n    \"mnt-namespace\": {ns}\n}}\n");
        std::fs::write(record.join("bwrapinfo.json"), json).unwrap();
        (proc, runtime)
    }

    fn reads(files: Files, path: &std::ffi::CStr) -> Option<String> {
        let Files::Flatpak { app_id, root } = files else {
            panic!("a Flatpak peer's files are its sandbox's, got {files:?}");
        };
        assert_eq!(app_id, "org.example.App");
        read_at(&root, path)
    }

    #[test]
    fn a_flatpak_peers_files_are_under_its_sandboxs_root() {
        let bus = bus();
        let app = [("root/.flatpak-info", APP_INFO), ("root/app/icon.png", "inside")];
        let (proc, runtime) = flatpak_run(std::process::id(), &app, &[]);
        let files = files_on(&bus, proc.path(), runtime.path());
        assert_eq!(reads(files, c"app/icon.png").as_deref(), Some("inside"));
    }

    #[test]
    fn a_proxied_flatpak_peers_files_are_its_sandboxs_not_the_proxys() {
        let bus = bus();
        let proxied = format!("{APP_INFO}session-bus-proxy=true\n");
        let proxy = [("root/.flatpak-info", proxied.as_str()), ("root/home/u/x.png", "host")];
        let sandbox = [(".flatpak-info", APP_INFO), ("app/icon.png", "inside")];
        let child = sleeper();
        let (proc, runtime) = flatpak_run(child.0.id(), &proxy, &sandbox);
        let files = || files_on(&bus, proc.path(), runtime.path());
        assert_eq!(reads(files(), c"home/u/x.png"), None, "the proxy's host folders");
        assert_eq!(reads(files(), c"app/icon.png").as_deref(), Some("inside"));
    }

    #[test]
    fn a_flatpak_sandbox_that_doesnt_check_out_names_no_files() {
        let bus = bus();
        let child = sleeper();
        let pid = child.0.id().to_string();
        let proxied = format!("{APP_INFO}session-bus-proxy=true\n");
        let peer = [("root/.flatpak-info", proxied.as_str())];
        let us = std::process::id().to_string();
        let other_instance = APP_INFO.replace("=7", "=8");
        let other_app = APP_INFO.replace("org.example.App", "org.example.Other");
        let write = |path: PathBuf, text: &str| std::fs::write(path, text).unwrap();
        let record = |runtime: &Path| runtime.join(".flatpak/7/bwrapinfo.json");
        let info = |proc: &Path| proc.join(&pid).join("root/.flatpak-info");
        let ns = |proc: &Path| {
            let ns = proc.join(&pid).join("ns/mnt");
            std::fs::remove_file(&ns).unwrap();
            ns
        };
        type Tamper<'a> = &'a dyn Fn(&Path, &Path);
        let cases: [(&str, Tamper); 8] = [
            ("another instance", &|proc: &Path, _: &Path| write(info(proc), &other_instance)),
            ("another app", &|proc: &Path, _: &Path| write(info(proc), &other_app)),
            ("a mount namespace other than the recorded one", &|proc: &Path, _: &Path| {
                // Written beside the old file first, so the new one can't reuse its inode.
                let new = proc.join(&pid).join("ns/mnt.new");
                write(new.clone(), "replaced");
                std::fs::rename(new, proc.join(&pid).join("ns/mnt")).unwrap();
            }),
            ("the host's mount namespace", &|proc: &Path, runtime: &Path| {
                let ns = ns(proc);
                std::fs::hard_link(proc.join("self/ns/mnt"), &ns).unwrap();
                let ino = std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&ns).unwrap());
                let json = format!("{{\"child-pid\": {pid}, \"mnt-namespace\": {ino}}}");
                write(record(runtime), &json);
            }),
            ("an exited sandbox", &|proc: &Path, _: &Path| {
                write(proc.join(&pid).join("stat"), "2 (bwrap) Z 1 2\n")
            }),
            ("no record", &|_: &Path, runtime: &Path| {
                std::fs::remove_file(record(runtime)).unwrap()
            }),
            ("a record naming the proxy", &|proc: &Path, runtime: &Path| {
                let ns = proc.join(&us).join("ns/mnt");
                let ino = std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(ns).unwrap());
                let json = format!("{{\"child-pid\": {us}, \"mnt-namespace\": {ino}}}");
                write(record(runtime), &json);
            }),
            ("an unproxied peer outside the sandbox", &|proc: &Path, _: &Path| {
                write(proc.join(&us).join("root/.flatpak-info"), APP_INFO)
            }),
        ];
        for (case, tamper) in cases {
            let sandbox = [(".flatpak-info", APP_INFO), ("app/icon.png", "inside")];
            let (proc, runtime) = flatpak_run(child.0.id(), &peer, &sandbox);
            tamper(proc.path(), runtime.path());
            let files = files_on(&bus, proc.path(), runtime.path());
            assert!(matches!(files, Files::Unknown), "{case}: {files:?}");
        }
    }

    #[test]
    fn a_snap_peers_files_are_its_snaps() {
        let bus = bus();
        let proc = proc_showing(&[
            ("attr/apparmor/current", "snap.chat_beta.chat (enforce)\n"),
            ("cgroup", USER),
        ]);
        let Files::Snap { app_id, snap } = files_on(&bus, proc.path(), proc.path()) else {
            panic!("a snap peer's files are its snap's");
        };
        assert_eq!((app_id.as_str(), snap.as_str()), ("chat_beta_chat", "chat_beta"));
    }

    #[test]
    fn a_host_peers_files_are_the_users_and_a_gone_ones_none() {
        let bus = bus();
        let host = proc_showing(&[("cgroup", USER), ("status", "NSpid:\t4242\n")]);
        assert!(matches!(files_on(&bus, host.path(), host.path()), Files::Host));
        let zombie = proc_showing(&[
            ("root/.flatpak-info", "[Application]\nname=org.example.App\n"),
            ("stat", "42 (app) Z 1 42\n"),
        ]);
        assert!(matches!(files_on(&bus, zombie.path(), zombie.path()), Files::Unknown));
        let hidden =
            proc_showing(&[("cgroup", &format!("{USER}/app-flatpak-org.example.App-12.scope\n"))]);
        std::fs::remove_dir(hidden.path().join(std::process::id().to_string()).join("root"))
            .unwrap();
        assert!(
            matches!(files_on(&bus, hidden.path(), hidden.path()), Files::Unknown),
            "a Flatpak whose root can't be opened"
        );
    }

    #[test]
    fn an_identity_is_kept_until_its_name_is_forgotten() {
        let bus = bus();
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (us, peer) = (connect(), connect());
        let name = peer.unique_name().unwrap().to_string();
        let proc = proc_showing(&[("root/.flatpak-info", "[Application]\nname=org.a.A\n")]);
        let ids = Identities::under(proc.path());
        let info = proc.path().join(std::process::id().to_string()).join("root/.flatpak-info");
        zbus::block_on(async {
            let first = ids.of(&us, &name).await;
            std::fs::write(&info, "[Application]\nname=org.b.B\n").unwrap();
            assert_eq!(ids.of(&us, &name).await, first);
            ids.forget(&name);
            let app_id = "org.b.B".to_string();
            assert_eq!(ids.of(&us, &name).await, AppIdentity::Sandboxed { app_id });
        });
    }

    #[test]
    fn a_flatpak_info_that_cant_be_read_still_marks_a_sandbox() {
        let bus = bus();
        let proc = proc_showing(&[("cgroup", USER), ("status", "NSpid:\t4242\n")]);
        let info = proc.path().join(std::process::id().to_string()).join("root/.flatpak-info");
        // A socket can't be opened, even by root.
        let _socket = std::os::unix::net::UnixListener::bind(&info).unwrap();
        assert_eq!(identity_on(&bus, proc.path()).0, AppIdentity::Unknown);
    }

    fn seen(info: Option<Option<&str>>, cgroup: &str, label: Option<&str>, ns: bool) -> Placement {
        shown(info, cgroup, label, ns).placement()
    }

    fn shown(info: Option<Option<&str>>, cgroup: &str, label: Option<&str>, ns: bool) -> Seen {
        Seen {
            flatpak_info: info.map(|i| i.map(String::from)),
            cgroup: Some(cgroup.into()),
            label: label.map(Into::into),
            pid_namespaced: Some(ns),
            ..Seen::default()
        }
    }

    #[test]
    fn a_process_is_placed_by_its_root_scope_or_profile() {
        let flatpak = |id: Option<&str>| Placement::Flatpak { app_id: id.map(Into::into) };
        let snapped = |id: Option<&str>| Placement::Snap { app_id: id.map(Into::into) };
        let host = Placement::Host { desktop_id: None };
        let in_flatpak = format!("{USER}/app-flatpak-org.example.my\\x2dapp-12345.scope\n");
        let snap = format!("{USER}/snap.code.code-0f3a9c1e-2b4d-4e8a-9c2f-1d2e3f4a5b6c.scope\n");
        let foot = format!("{USER}/app-reprise-foot-3.scope\n");
        let enforce = Some("snap.code.code-insiders (enforce)\n");
        let unconfined = Some("unconfined\n");
        let info = Some(Some("[Application]\nname=org.example.App\n"));
        assert_eq!(seen(info, &foot, unconfined, true), flatpak(Some("org.example.App")));
        assert_eq!(
            seen(None, &in_flatpak, None, true),
            flatpak(Some("org.example.my-app")),
            "a hidden root in a Flatpak scope"
        );
        assert_eq!(
            seen(Some(Some("[Application]\n")), USER, None, false),
            flatpak(None),
            "a .flatpak-info naming no app"
        );
        assert_eq!(seen(Some(None), &snap, enforce, false), snapped(Some("code_code-insiders")));
        assert_eq!(
            seen(Some(None), &snap, None, false),
            snapped(Some("code_code")),
            "a snap scope without AppArmor"
        );
        assert_eq!(seen(None, &snap, None, false), snapped(Some("code_code")));
        let complain = Some("snap.code.code (complain)\n");
        let snap_in = |label: Option<&str>, host_mnt: Option<bool>| {
            let seen = shown(Some(None), &snap, label, false);
            Seen { host_mnt, ..seen }.placement()
        };
        let code = snapped(Some("code_code"));
        assert_eq!(snap_in(complain, Some(true)), host, "a classic snap");
        assert_eq!(snap_in(None, Some(true)), host, "classic, no AppArmor");
        assert_eq!(snap_in(complain, Some(false)), code, "a devmode snap");
        assert_eq!(snap_in(None, Some(false)), code, "strict, no AppArmor");
        assert_eq!(snap_in(complain, None), code, "a hidden mount namespace");
        assert_eq!(
            snap_in(Some("snap.code.code (enforce)\n"), Some(true)),
            code,
            "an enforced profile in the host's mount namespace"
        );
        let unnamed = format!("{USER}/snap.code.code.scope\n");
        assert_eq!(
            seen(Some(None), &unnamed, None, false),
            snapped(None),
            "a snap scope naming no app"
        );
        assert_eq!(
            seen(Some(None), &format!("{USER}/snap.mount\n"), None, false),
            host,
            "a unit that is no scope"
        );
        let in_foot = Placement::Host { desktop_id: Some("foot".into()) };
        assert_eq!(seen(Some(None), &foot, unconfined, false), in_foot);
        assert_eq!(seen(None, &foot, None, false), in_foot, "a hidden root");
        assert_eq!(
            seen(None, USER, None, true),
            Placement::Unknown,
            "a hidden root in a pid namespace outside any app scope"
        );
        let blind = Seen::default().placement();
        assert_eq!(blind, Placement::Unknown, "nothing readable");
    }

    #[test]
    fn a_grant_reads_the_app_from_the_flatpak_scope_alone() {
        let info = |app: &str| format!("[Application]\nname={app}\n");
        let (pass, other) = (info("org.example.Pass"), info("org.example.Other"));
        let shows = Some(Some(pass.as_str()));
        let unit = "app-flatpak-org.example.Pass-4242.scope";
        let scope = format!("{USER}/{unit}\n");
        let in_slice = |app: &str| format!("{USER}/app-{app}.slice/{unit}\n");
        let enforce = Some("snap.code.code (enforce)\n");
        let complain = Some("snap.code.code (complain)\n");
        let another_users = "0::/user.slice/user-1000.slice/user@1001.service/app.slice";
        for (name, info, cgroup, label, namespaced, granted) in [
            ("a Flatpak in its scope", shows, scope.clone(), None, true, true),
            ("in its app's slice", shows, in_slice("org.example.Pass"), None, true, true),
            ("in another app's slice", shows, in_slice("org.example.Other"), None, true, false),
            ("a hidden root", None, scope.clone(), None, true, false),
            (
                "a .flatpak-info outside a Flatpak scope",
                shows,
                format!("{USER}/app-reprise-foot-3.scope\n"),
                None,
                true,
                false,
            ),
            ("one naming another app", Some(Some(&other)), scope.clone(), None, true, false),
            ("a scope without a .flatpak-info", Some(None), scope.clone(), None, true, false),
            ("under a snap profile", shows, scope.clone(), enforce, true, false),
            ("under a devmode snap's profile", shows, scope.clone(), complain, true, false),
            ("outside a pid namespace", shows, scope.clone(), None, false, false),
            (
                "a delegated subtree",
                shows,
                format!("{USER}/podman-1.scope/{unit}\n"),
                None,
                true,
                false,
            ),
            ("a system unit", shows, format!("0::/system.slice/{unit}\n"), None, true, false),
            (
                "another user's manager",
                shows,
                format!("{another_users}/{unit}\n"),
                None,
                true,
                false,
            ),
            ("a cgroup v1 line", shows, format!("1:name=systemd:/{unit}\n"), None, true, false),
        ] {
            let seen = Seen {
                flatpak_info: info.map(|i| i.map(String::from)),
                cgroup: Some(cgroup),
                label: label.map(Into::into),
                pid_namespaced: Some(namespaced),
                ..Seen::default()
            };
            let app = |granted: bool| granted.then(|| "org.example.Pass".to_string());
            assert_eq!(seen.scoped_flatpak_app(), app(granted), "{name}");
            assert_eq!(seen.flatpak_app(), app(granted || !namespaced), "{name}, a caller");
        }
        assert_eq!(Seen::default().scoped_flatpak_app(), None, "nothing readable");
    }

    #[test]
    fn a_sandbox_naming_no_app_is_an_unknown_app() {
        let unnamed = AppIdentity::from(Placement::Flatpak { app_id: None });
        assert_eq!(unnamed, AppIdentity::Unknown);
        assert_eq!(AppIdentity::from(Placement::Snap { app_id: None }), AppIdentity::Unknown);
    }

    #[test]
    fn a_host_process_whose_name_the_kernel_cut_inside_a_letter_is_placed() {
        let proc = proc_showing(&[("cgroup", USER)]);
        let me = std::process::id();
        let dir = proc.path().join(me.to_string());
        let cut = &"Калькулятор".as_bytes()[..15];
        std::fs::write(dir.join("stat"), [b"42 (", cut, b") S 1 42\n"].concat()).unwrap();
        std::fs::write(dir.join("status"), [b"Name:\t", cut, b"\nNSpid:\t42\n"].concat()).unwrap();
        // Hidden, so that its status counts too.
        std::fs::remove_dir(dir.join("root")).unwrap();
        let pidfd = crate::pidfd::open(me).unwrap();
        let placed = placement(pidfd.as_fd(), me as i32, proc.path());
        assert_eq!(placed, Placement::Host { desktop_id: None });
    }

    #[test]
    fn nspid_counts_the_pid_namespaces() {
        assert!(!pid_namespaced("Name:\tfoot\nNSpid:\t4242\n"));
        assert!(pid_namespaced("Name:\tbwrap\nNSpid:\t4242\t2\n"));
        assert!(!pid_namespaced(""));
    }

    #[test]
    fn a_process_state_is_read_after_the_last_parenthesis() {
        assert!(runs("42 (foot) S 1 42"));
        assert!(!runs("42 (a) Z (b) Z 1"), "a command may hold a parenthesis");
        assert!(runs("42 (a) Z (b) R 1"));
        assert!(!runs("42 (foot) X 1"));
        assert!(!runs(""));
    }

    #[test]
    fn a_peer_is_judged_by_the_process_its_pidfd_names() {
        let bus = bus();
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (us, peer) = (connect(), connect());
        let name = peer.unique_name().unwrap().to_string();
        let proc = sandboxed_proc();
        let hidden = proc_showing(&[("cgroup", USER), ("status", "NSpid:\t4242\n")]);
        let root = hidden.path().join(format!("{}/root", std::process::id()));
        std::fs::remove_dir(&root).unwrap();
        // A link to itself can't be followed, even by root.
        std::os::unix::fs::symlink("root", &root).unwrap();
        zbus::block_on(async {
            assert!(!sandboxed(&us, &name).await, "this test runs outside a sandbox");
            assert!(sandboxed_under(&us, &name, proc.path()).await);
            assert!(sandboxed_under(&us, &name, hidden.path()).await, "its root can't be told");
            assert!(on_host(&us, &name, hidden.path()).await, "but its cgroup and status can");
            assert!(sandboxed(&us, ":1.999").await, "no such peer");
        });
    }

    #[test]
    fn a_strict_snap_peer_is_sandboxed_and_a_classic_one_is_not() {
        let bus = bus();
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (us, peer) = (connect(), connect());
        let name = peer.unique_name().unwrap().to_string();
        let scope = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                     snap.firefox.firefox-0b0c9f3e-6e8a-4c1a-9d0e-2f1f5a7b3c4d.scope\n";
        let status = ("status", "NSpid:\t4242\n");
        let complain = ("attr/apparmor/current", "snap.code.code (complain)\n");
        let ours = ("../self/ns/mnt", "host");
        let cases = [
            (
                "strict, by its profile",
                vec![
                    ("attr/apparmor/current", "snap.firefox.firefox (enforce)\n"),
                    ("cgroup", USER),
                    status,
                ],
                true,
            ),
            ("strict without AppArmor, by its scope", vec![("cgroup", scope), status], true),
            (
                "devmode, in a mount namespace of its own",
                vec![complain, ("cgroup", scope), status, ours, ("ns/mnt", "snap")],
                true,
            ),
            (
                "classic, in our mount namespace",
                vec![complain, ("cgroup", scope), status, ours],
                false,
            ),
            ("host", vec![("cgroup", USER), status], false),
        ];
        for (case, files, expected) in cases {
            let proc = proc_showing(&files);
            let peer = proc.path().join(std::process::id().to_string());
            if files.contains(&ours) && !peer.join("ns").exists() {
                std::fs::create_dir(peer.join("ns")).unwrap();
                std::fs::hard_link(proc.path().join("self/ns/mnt"), peer.join("ns/mnt")).unwrap();
            }
            let judged = zbus::block_on(sandboxed_under(&us, &name, proc.path()));
            assert_eq!(judged, expected, "{case}");
            if files.contains(&complain) {
                let me = std::process::id();
                let pidfd = crate::pidfd::open(me).unwrap();
                let app = unit_app(pidfd.as_fd(), me as i32, proc.path());
                assert_eq!(app.as_deref(), Some("code_code"), "{case}: its name");
            }
        }
    }

    #[test]
    fn a_peer_is_matched_to_the_process_its_pidfd_names() {
        let bus = bus();
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (us, peer) = (connect(), connect());
        let name = peer.unique_name().unwrap().to_string();
        zbus::block_on(async {
            assert_eq!(is_process(&us, &name, std::process::id()).await, Ok(true));
            assert_eq!(is_process(&us, &name, 1).await, Ok(false), "another process");
            assert!(
                is_process(&us, ":1.999", std::process::id()).await.is_err(),
                "the bus cannot answer for a peer it doesn't know"
            );
        });
    }
}
