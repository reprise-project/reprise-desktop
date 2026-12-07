//! Task Manager's side of reprise-taskmgr-helper, the root helper behind File > Show details for
//! all processes and End Process on another user's process. [`Reader`] is the one place a page
//! asks for what `/proc` hides from the user: it reads `/proc` itself first, and asks the helper
//! where that is denied while the helper runs: disk counters, a details sheet's denied fields,
//! the program file Open File Location and Properties take, and the holders of sockets no
//! process of the user's holds.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub use reprise_taskmgr_helper::privs::Run;
use reprise_taskmgr_helper::privs::{Ends, MAX_TARGETS, Target};
use reprise_taskmgr_helper::proto::{
    self, Ended, FactsReply, Fields, GREETING, Request, Signal, SocketOwner,
};

use crate::details::read::{Got, OpenFile, Reading, Rollup, fd_kind, printable};
use crate::procfs::{self, IoBytes};
use crate::sample::Key;
use crate::sample::watch::Sockets;
use crate::sockets::socket_inode;

const PKEXEC: &str = "/usr/bin/pkexec";

/// How long a stopped helper has to exit before pkexec is killed and the helper left to exit
/// on its own.
const STOP_WAIT: Duration = Duration::from_secs(2);

/// How long the helper may go silent mid-reply before it is let go: longer than its own
/// watchdog, so a helper stalled in the kernel has ended itself by then.
const REPLY_WAIT: Duration =
    Duration::from_secs(reprise_taskmgr_helper::serve::REQUEST_LIMIT.as_secs() + 2);

/// The groups whose members polkit asks for their own password: `wheel` on Arch, `sudo` and the
/// legacy `admin` on Ubuntu.
const ADMIN_GROUPS: [&str; 3] = ["wheel", "sudo", "admin"];

/// Why the helper did not start.
#[derive(Debug)]
pub enum Failure {
    /// pkexec did not run, so neither did the helper.
    NoPkexec(String),
    Dismissed,
    NotAllowed,
    /// The helper exited 1 or 2 without greeting: it could not confine itself, or its arguments
    /// were out of place, so it signalled nothing.
    NoGreeting(String),
    Other(String),
}

/// A running helper, spoken to over one end of a socket pair whose other end is its stdin and
/// stdout. A socket, unlike a pipe, cannot be reopened through `/proc/<pid>/fd`, so no other
/// process of the user can write requests to the helper or keep it running. Dropping it shuts
/// the socket, on which the helper exits.
pub struct Helper {
    conn: UnixStream,
    child: Option<Child>,
}

/// Runs `program` with one end of a new socket pair as its stdin and stdout, and returns the
/// other end. Both ends are close-on-exec; the child's copies on 0 and 1 are not. Its stderr is
/// /dev/null: Task Manager's may be a pipe another process can fill, which would block a root
/// helper's error message.
fn launch<S: AsRef<std::ffi::OsStr>>(program: &str, args: &[S]) -> io::Result<(UnixStream, Child)> {
    let (ours, theirs) = UnixStream::pair()?;
    let theirs = OwnedFd::from(theirs);
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::from(theirs.try_clone()?))
        .stdout(Stdio::from(theirs))
        .stderr(Stdio::null())
        .spawn()?;
    Ok((ours, child))
}

impl Helper {
    /// Starts the helper for `run` through pkexec; blocks until the password prompt is answered.
    pub fn start(run: Run) -> Result<Helper, Failure> {
        let mut args = vec![reprise_taskmgr_helper::PATH.to_string()];
        args.extend(run.args());
        let (conn, mut child) =
            launch(PKEXEC, &args).map_err(|e| Failure::NoPkexec(format!("{PKEXEC}: {e}")))?;
        match Helper::over(conn) {
            Ok(mut h) => {
                h.child = Some(child);
                Ok(h)
            }
            Err(e) => Err(match child.wait() {
                Ok(s) => failure(s.code(), e),
                Err(e) => Failure::Other(e.to_string()),
            }),
        }
    }

    /// The helper speaking over `conn`, once it greeted. The greeting waits on the password
    /// prompt, so only the replies after it are timed ([`REPLY_WAIT`]).
    pub fn over(conn: UnixStream) -> io::Result<Helper> {
        let mut hello = [0u8; GREETING.len()];
        (&conn).read_exact(&mut hello)?;
        if hello != GREETING {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not the helper of this build",
            ));
        }
        conn.set_read_timeout(Some(REPLY_WAIT))?;
        conn.set_write_timeout(Some(REPLY_WAIT))?;
        Ok(Helper { conn, child: None })
    }

    fn ask(&mut self, r: Request) -> io::Result<Vec<u8>> {
        (&self.conn).write_all(&r.encode())?;
        proto::read_reply(&mut &self.conn)
    }

    /// Ends the helper's input and waits up to `wait` for it to exit. Past that, pkexec is
    /// killed if it still runs as the user, and the helper is reaped on a thread of its own,
    /// so a stop never blocks for longer.
    fn stop(&mut self, wait: Duration) {
        let _ = self.conn.shutdown(std::net::Shutdown::Write);
        let Some(mut child) = self.child.take() else {
            return;
        };
        if !exits_within(&child, wait) {
            log::warn!("the details helper did not exit when asked to");
            let _ = child.kill();
            std::thread::spawn(move || child.wait());
            return;
        }
        let _ = child.wait();
    }

    pub fn facts(&mut self, pid: i32, fields: Fields) -> io::Result<FactsReply> {
        let pid = u32::try_from(pid).map_err(|_| io::ErrorKind::InvalidInput)?;
        FactsReply::decode(&self.ask(Request::Facts { pid, fields })?)
    }

    pub fn sockets(&mut self) -> io::Result<Vec<SocketOwner>> {
        proto::decode_sockets(&self.ask(Request::Sockets)?)
    }

    /// The next reply of a helper started for `--end-process`, one per process it lists.
    pub fn ended(&mut self) -> io::Result<Ended> {
        Ended::decode(&proto::read_reply(&mut &self.conn)?)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.stop(STOP_WAIT);
    }
}

/// Whether `child` exits within `wait`, watched through a pidfd; false when none can be opened.
fn exits_within(child: &Child, wait: Duration) -> bool {
    // SAFETY: pidfd_open takes a pid and flags, no pointers. The child is not reaped yet, so its
    // pid names it.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id() as libc::pid_t, 0) };
    let Ok(fd) = i32::try_from(fd) else {
        return false;
    };
    if fd < 0 {
        return false;
    }
    // SAFETY: the kernel just returned this descriptor, owned by nothing else.
    let pidfd = unsafe { <OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd) };
    let mut p = libc::pollfd {
        fd: pidfd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let ms = libc::c_int::try_from(wait.as_millis()).unwrap_or(libc::c_int::MAX);
    loop {
        // SAFETY: `p` is one live pollfd.
        match unsafe { libc::poll(&mut p, 1, ms) } {
            -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
            n => return n == 1,
        }
    }
}

/// How often the helper is asked for every process's sockets at most, while a socket no process
/// of the user's holds is new since the last ask.
const SOCKETS_EVERY: Duration = Duration::from_secs(2);
/// How often it is asked again while a socket it named no holder for is still listed: the holder
/// may have started after the list, or past the list's bound. Also the longest wait after a slow
/// list ([`SOCKETS_SPACING`]).
const SOCKETS_AGAIN: Duration = Duration::from_secs(30);
/// The next ask for a new socket waits this many times as long as the last list took, so the
/// helper is out on socket lists at most 1/20 of the time: the samples and sheets meanwhile read
/// nothing through it.
const SOCKETS_SPACING: u32 = 20;

/// How old a program file the helper gave may grow before it is asked again: `arg_start` reads 0
/// for another user's process, so an exec that keeps the comm shows only in the file's device
/// and inode.
const EXE_AGAIN: Duration = Duration::from_secs(30);
/// A recheck of a program file holds off the next for this many times as long as it took, and
/// a sample runs at most one, the longest unchecked, so rechecks never cost a round trip per
/// hidden process per sample and every hidden process takes its turn.
const EXE_SPACING: u32 = 20;

/// The program file of a process `/proc` hides it for, as the helper read it under the comm and
/// argument address it had then: a change of either reads it again at once, and a recheck past
/// [`EXE_AGAIN`] keeps the path while the file's device and inode stay.
struct Exe {
    comm: String,
    arg_start: u64,
    /// The device and inode the helper gave with the path; None where it gave no file or the
    /// user reads the link.
    id: Option<(u64, u64)>,
    path: Option<PathBuf>,
    at: Instant,
}

/// The last ask for every process's sockets: when, the sockets it was asked for, and their owners
/// from the last answer in.
#[derive(Default)]
struct SocketAsk {
    at: Option<Instant>,
    looked_for: HashSet<u64>,
    owners: HashMap<u64, Key>,
    /// The answer to the ask still out, from the thread asking it.
    out: Option<Receiver<Listed>>,
    /// How long the helper took over the last list.
    took: Duration,
    /// The system refused the last thread asked for; it is warned of once until one starts.
    warned: bool,
}

/// A socket list's holders by inode, and how long the helper took over it.
struct Listed {
    owners: HashMap<u64, Key>,
    took: Duration,
}

impl SocketAsk {
    /// The least time between asks for a new socket, [`SOCKETS_SPACING`] times the last list's.
    fn every(&self) -> Duration {
        (self.took * SOCKETS_SPACING).clamp(SOCKETS_EVERY, SOCKETS_AGAIN)
    }

    /// Takes in the answer to the ask out, once there; waits for it if `wait`.
    fn take_answer(&mut self, wait: bool) {
        let Some(rx) = &self.out else { return };
        let got = if wait {
            rx.recv().map_err(|_| TryRecvError::Disconnected)
        } else {
            rx.try_recv()
        };
        match got {
            Ok(l) => {
                self.owners = l.owners;
                self.took = l.took;
                self.out = None;
            }
            Err(TryRecvError::Disconnected) => self.out = None,
            Err(TryRecvError::Empty) => {}
        }
    }
}

/// Asks the helper behind `link` for every process's sockets on a thread of its own, once the
/// helper is in, and names the holder among `procs` of each. Nothing comes when the ask fails.
fn list_sockets(link: Arc<Link>, root: PathBuf, procs: Vec<Key>) -> io::Result<Receiver<Listed>> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let ask = move || {
        let Some(mut taken) = Taken::new(&link) else {
            return;
        };
        let t = Instant::now();
        let owners = match taken.helper().sockets() {
            Ok(o) => o,
            Err(e) => return taken.fail(e),
        };
        let took = t.elapsed();
        taken.give_back();
        let owners = holders(&root, owners, &procs);
        let _ = tx.send(Listed { owners, took });
    };
    std::thread::Builder::new()
        .name("helper sockets".into())
        .spawn(ask)?;
    Ok(rx)
}

/// The process among `procs` holding each socket in `owners`, by inode. `procs` was read before
/// the list, so a pid still running with the same start was the one the helper named; one that
/// started again since leaves a shared socket to the others.
fn holders(root: &Path, owners: Vec<SocketOwner>, procs: &[Key]) -> HashMap<u64, Key> {
    let keys: HashMap<i32, Key> = procs.iter().map(|k| (k.0, *k)).collect();
    let mut still: HashMap<Key, bool> = HashMap::new();
    let mut by_inode = HashMap::new();
    for o in owners {
        let Some(&k) = i32::try_from(o.pid).ok().and_then(|p| keys.get(&p)) else {
            continue;
        };
        let runs = *still.entry(k).or_insert_with(|| {
            procfs::read_process(root, k.0).is_some_and(|p| p.stat.start == k.1)
        });
        if runs {
            crate::sockets::claim(&mut by_inode, o.inode, k);
        }
    }
    by_inode
}

/// The running helper, shared by the sampler, the details sheets' reading threads and the socket
/// list's ([`list_sockets`]). No side holds the lock across an ask: it takes the helper out,
/// asks, and puts it back. The sampler takes it only while it is in, so another's ask stuck in
/// the kernel never holds up the process list; the other threads wait while the helper is out.
pub struct Link {
    slot: Mutex<Slot>,
    back: Condvar,
    /// The helper's socket, which a stop shuts to end an ask stuck while the helper is out.
    conn: UnixStream,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Link")
    }
}

enum Slot {
    In(Helper),
    Out,
    /// Stopped, or failed while out (`lost`).
    Off {
        lost: bool,
    },
}

impl Link {
    fn new(h: Helper) -> io::Result<Arc<Link>> {
        Ok(Arc::new(Link {
            conn: h.conn.try_clone()?,
            slot: Mutex::new(Slot::In(h)),
            back: Condvar::new(),
        }))
    }

    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The helper, taken out; None once stopped, or while it is out unless `wait`.
    fn take(&self, wait: bool) -> Option<Helper> {
        let mut slot = self.slot();
        loop {
            match &*slot {
                Slot::In(_) => {
                    let Slot::In(h) = std::mem::replace(&mut *slot, Slot::Out) else {
                        unreachable!()
                    };
                    return Some(h);
                }
                Slot::Out if wait => {
                    slot = self.back.wait(slot).unwrap_or_else(PoisonError::into_inner);
                }
                Slot::Out | Slot::Off { .. } => return None,
            }
        }
    }

    /// Puts `h` back after an ask; it ends here if the helper was stopped meanwhile.
    fn give_back(&self, h: Helper) {
        let mut slot = self.slot();
        if matches!(*slot, Slot::Out) {
            *slot = Slot::In(h);
            self.back.notify_all();
            return;
        }
        drop(slot);
        drop(h);
    }

    /// Ends `h`, which failed with `e` while out.
    fn fail(&self, mut h: Helper, e: io::Error) {
        log::warn!("the details helper failed: {e}");
        let mut slot = self.slot();
        if matches!(*slot, Slot::Out) {
            *slot = Slot::Off { lost: true };
        }
        self.back.notify_all();
        drop(slot);
        h.stop(Duration::ZERO);
    }

    /// Whether the helper failed while out.
    fn lost(&self) -> bool {
        matches!(*self.slot(), Slot::Off { lost: true })
    }

    /// Stops the helper: at once while in, else by ending the ask it is out on.
    fn stop(&self) {
        let was = std::mem::replace(&mut *self.slot(), Slot::Off { lost: false });
        self.back.notify_all();
        match was {
            Slot::In(h) => drop(h),
            Slot::Out => {
                let _ = self.conn.shutdown(std::net::Shutdown::Both);
            }
            Slot::Off { .. } => {}
        }
    }
}

/// The helper taken out of a [`Link`] by a thread other than the sampler. Dropped while still
/// held, as when the ask panics, it fails the link, so the slot never stays out.
struct Taken<'a> {
    link: &'a Link,
    h: Option<Helper>,
}

impl<'a> Taken<'a> {
    /// Waits while the helper is out; None once stopped.
    fn new(link: &'a Link) -> Option<Taken<'a>> {
        let h = link.take(true)?;
        Some(Taken { link, h: Some(h) })
    }

    fn helper(&mut self) -> &mut Helper {
        self.h.as_mut().expect("held until given back")
    }

    fn give_back(mut self) {
        if let Some(h) = self.h.take() {
            self.link.give_back(h);
        }
    }

    fn fail(mut self, e: io::Error) {
        if let Some(h) = self.h.take() {
            self.link.fail(h, e);
        }
    }
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        if let Some(h) = self.h.take() {
            self.link
                .fail(h, io::Error::other("the ask did not finish"));
        }
    }
}

/// Reads process facts from `/proc`, and through the helper while one runs.
pub struct Reader {
    root: PathBuf,
    link: Option<Arc<Link>>,
    /// The helper while the sampler holds it, between [`Reader::begin`] and [`Reader::end`].
    helper: Option<Helper>,
    /// The helper failed since [`Reader::take_lost`] was last asked.
    lost: bool,
    exes: HashMap<Key, Exe>,
    /// The earliest sample a program file may be rechecked in ([`EXE_SPACING`]).
    exe_next: Option<Instant>,
    /// The sample the recheck was last picked for, and the process it picked ([`Reader::exe_due`]).
    exe_pick: Option<(Instant, Option<Key>)>,
    sockets: SocketAsk,
}

impl Reader {
    pub fn new(root: &Path) -> Reader {
        Reader {
            root: root.to_path_buf(),
            link: None,
            helper: None,
            lost: false,
            exes: HashMap::new(),
            exe_next: None,
            exe_pick: None,
            sockets: SocketAsk::default(),
        }
    }

    pub fn set_helper(&mut self, h: Option<Helper>) {
        self.end();
        if let Some(l) = self.link.take() {
            l.stop();
        }
        self.link = h.and_then(|h| {
            Link::new(h)
                .inspect_err(|e| log::warn!("the details helper's socket: {e}"))
                .ok()
        });
        self.forget();
    }

    /// The helper for the details sheets' reading threads ([`fill`]).
    pub fn link(&self) -> Option<Arc<Link>> {
        self.link.clone()
    }

    /// Takes the helper for a sample's asks, unless another thread's ask (a sheet's or the socket
    /// list's) has it out; notes a helper that failed on such an ask as lost.
    pub fn begin(&mut self) {
        let Some(l) = &self.link else { return };
        if l.lost() {
            self.link = None;
            self.forget();
            self.lost = true;
            return;
        }
        self.helper = l.take(false);
    }

    /// Puts the helper back for the other threads once the sample's own asks are done.
    pub fn end(&mut self) {
        if let (Some(l), Some(h)) = (&self.link, self.helper.take()) {
            l.give_back(h);
        }
    }

    fn forget(&mut self) {
        self.exes.clear();
        self.sockets = SocketAsk::default();
    }

    /// Whether the helper failed, and was let go, since the last ask.
    pub fn take_lost(&mut self) -> bool {
        std::mem::take(&mut self.lost)
    }

    fn facts(&mut self, pid: i32, fields: Fields) -> Option<proto::Facts> {
        let h = self.helper.as_mut()?;
        match h.facts(pid, fields) {
            Ok(FactsReply::Found(f)) => Some(*f),
            Ok(FactsReply::Gone) => None,
            Err(e) => {
                self.let_go(e);
                None
            }
        }
    }

    fn let_go(&mut self, e: io::Error) {
        log::warn!("the details helper failed: {e}");
        if let Some(mut h) = self.helper.take() {
            h.stop(Duration::ZERO);
        }
        if let Some(l) = self.link.take() {
            l.stop();
        }
        self.forget();
        self.lost = true;
    }

    /// [`facts_of`] through the helper the sampler holds.
    fn facts_of(&mut self, key: Key, fields: Fields) -> Option<proto::Facts> {
        let h = self.helper.as_mut()?;
        match facts_of(h, &self.root, key, fields) {
            Ok(f) => f,
            Err(e) => {
                self.let_go(e);
                None
            }
        }
    }

    /// [`procfs::read_io`], or the helper's where that is denied.
    pub fn io(&mut self, pid: i32) -> Option<IoBytes> {
        procfs::read_io(&self.root, pid).or_else(|| {
            let io = self.facts(pid, Fields::IO)?.io?;
            Some(IoBytes {
                read: io.read_bytes,
                write: io.write_bytes,
            })
        })
    }

    /// The program file of process `key`, running with `comm` and its arguments at `arg_start`
    /// in the sample taken at `now`, read through the helper where `/proc` does not give it:
    /// None without a helper, for a process whose file the user may read, one with none (a
    /// kernel thread), or one deleted ([`procfs::program_file`]).
    pub fn exe(&mut self, key: Key, comm: &str, arg_start: u64, now: Instant) -> Option<PathBuf> {
        self.link.as_ref()?;
        let due = self.exe_due(now) == Some(key) && self.helper.is_some();
        let same = (self.exes.get(&key)).filter(|e| e.comm == comm && e.arg_start == arg_start);
        if let Some(e) = same
            && !due
        {
            return e.path.clone();
        }
        let kept = same.and_then(|e| Some((e.id?, e.path.clone())));
        let rechecking = same.is_some();
        self.helper.as_ref()?;
        let asked = Instant::now();
        let link = self.root.join(key.0.to_string()).join("exe");
        let got = (std::fs::read_link(link).is_err())
            .then(|| self.facts_of(key, Fields::EXE)?.exe)
            .flatten();
        if rechecking {
            self.exe_next = Some(now + asked.elapsed() * EXE_SPACING);
        }
        let id = got.as_ref().map(|e| (e.dev, e.ino));
        let path = match kept {
            Some((was, path)) if Some(was) == id => path,
            _ => got.and_then(|e| procfs::program_file(PathBuf::from(OsString::from_vec(e.path)))),
        };
        let exe = Exe {
            comm: comm.to_string(),
            arg_start,
            id,
            path: path.clone(),
            at: now,
        };
        self.exes.insert(key, exe);
        path
    }

    /// The process whose program file the sample at `now` rechecks: of those the helper gave one
    /// for, the one asked longest ago, once past [`EXE_AGAIN`] and [`EXE_SPACING`]. Picked once a
    /// sample.
    fn exe_due(&mut self, now: Instant) -> Option<Key> {
        if self.exe_pick.is_none_or(|(at, _)| at != now) {
            let spaced = self.exe_next.is_none_or(|t| now > t);
            let oldest = (self.exes.iter())
                .filter(|(_, e)| e.id.is_some() && now.saturating_duration_since(e.at) >= EXE_AGAIN)
                .min_by_key(|(_, e)| e.at)
                .map(|(k, _)| *k);
            self.exe_pick = Some((now, oldest.filter(|_| spaced)));
        }
        self.exe_pick?.1
    }

    /// Forgets the program files of processes no longer running.
    pub fn keep_exes(&mut self, live: impl Fn(&Key) -> bool) {
        self.exes.retain(|k, _| live(k));
    }

    /// The process among `procs` holding each of `unnamed`, sockets no process of the user's
    /// holds, by inode, from the helper's last list of every process's sockets. The list is asked
    /// on a thread, so a sample never waits on it. It is asked again when a socket is new since
    /// the last ask, at most every [`SOCKETS_EVERY`] or [`SOCKETS_SPACING`] times as long as the
    /// last list took, up to [`SOCKETS_AGAIN`]; else every [`SOCKETS_AGAIN`] while one is left
    /// without a holder.
    pub fn socket_owners(
        &mut self,
        now: Instant,
        unnamed: &[u64],
        procs: &[Key],
    ) -> HashMap<u64, Key> {
        let Some(link) = self.link.as_ref().filter(|_| !unnamed.is_empty()) else {
            return HashMap::new();
        };
        self.sockets.take_answer(false);
        let new = unnamed.iter().any(|i| !self.sockets.looked_for.contains(i));
        let missed = unnamed.iter().any(|i| !self.sockets.owners.contains_key(i));
        let every = self.sockets.every();
        let due = self.sockets.out.is_none()
            && match self.sockets.at.map(|t| now.saturating_duration_since(t)) {
                None => true,
                Some(since) => (new && since >= every) || (missed && since >= SOCKETS_AGAIN),
            };
        if due {
            self.sockets.at = Some(now);
            let (root, keys) = (self.root.clone(), procs.to_vec());
            match list_sockets(Arc::clone(link), root, keys) {
                Ok(rx) => {
                    self.sockets.out = Some(rx);
                    self.sockets.looked_for = unnamed.iter().copied().collect();
                    self.sockets.warned = false;
                }
                Err(e) if !self.sockets.warned => {
                    log::warn!("no thread to ask the details helper for sockets: {e}");
                    self.sockets.warned = true;
                }
                Err(_) => {}
            }
        }
        let listed: HashSet<&Key> = procs.iter().collect();
        (unnamed.iter())
            .filter_map(|i| Some((*i, *self.sockets.owners.get(i)?)))
            .filter(|(_, k)| listed.contains(k))
            .collect()
    }
}

/// Fills each field `/proc` denied in `r`, process `key`'s reading under `root` (`/proc`), that
/// the helper behind `link` can read. It runs on the sheet's reading thread, which waits while
/// the helper is out on another ask. A socket among its files is looked up in `sockets` when
/// given.
pub fn fill(link: &Link, root: &Path, key: Key, r: &mut Reading, sockets: Option<&Sockets>) {
    let denied = [
        (matches!(r.exe, Got::Denied), Fields::EXE),
        (matches!(r.cwd, Got::Denied), Fields::CWD),
        (matches!(r.io, Got::Denied), Fields::IO),
        (matches!(r.rollup, Got::Denied), Fields::MEMORY),
        (matches!(r.files, Got::Denied), Fields::FILES),
    ];
    let Some(fields) = (denied.into_iter())
        .filter_map(|(d, f)| d.then_some(f))
        .reduce(Fields::with)
    else {
        return;
    };
    let Some(mut taken) = Taken::new(link) else {
        return;
    };
    match facts_of(taken.helper(), root, key, fields) {
        Ok(f) => {
            taken.give_back();
            if let Some(f) = f {
                with_facts(r, f, sockets);
            }
        }
        Err(e) => taken.fail(e),
    }
}

/// The helper's facts of process `key` while its pid names it: its folder under `root` is held
/// open around the ask, and its stat, read through the folder before and after, gives its start.
/// A process reaped meanwhile reads nothing through the folder, so a reused pid gives None.
fn facts_of(
    h: &mut Helper,
    root: &Path,
    (pid, start): Key,
    fields: Fields,
) -> io::Result<Option<proto::Facts>> {
    let Ok(dir) = std::fs::File::open(root.join(pid.to_string())) else {
        return Ok(None);
    };
    let stat = PathBuf::from(format!("/proc/self/fd/{}/stat", dir.as_raw_fd()));
    let started = || {
        let s = std::fs::read_to_string(&stat).ok();
        s.and_then(|s| procfs::parse_stat(&s))
            .is_some_and(|s| s.start == start)
    };
    if !started() {
        return Ok(None);
    }
    let FactsReply::Found(f) = h.facts(pid, fields)? else {
        return Ok(None);
    };
    Ok(started().then_some(*f))
}

/// `r` with each field `/proc` denied that `f` holds. A path stays the kernel's bytes, at most
/// [`proto::MAX_PATH`] of them, until the sheet draws it through [`printable`]; a file's link
/// is made printable here, as the sheet's own reads are.
pub fn with_facts(r: &mut Reading, f: proto::Facts, sockets: Option<&Sockets>) {
    let path = |b: Vec<u8>| PathBuf::from(OsString::from_vec(b));
    if let (Got::Denied, Some(exe)) = (&r.exe, f.exe) {
        r.exe = Got::Value(path(exe.path));
    }
    if let (Got::Denied, Some(cwd)) = (&r.cwd, f.cwd) {
        r.cwd = Got::Value(path(cwd));
    }
    if let (Got::Denied, Some(io)) = (&r.io, f.io) {
        r.io = Got::Value(IoBytes {
            read: io.read_bytes,
            write: io.write_bytes,
        });
    }
    if let (Got::Denied, Some(m)) = (&r.rollup, f.memory) {
        r.rollup = Got::Value(Rollup {
            rss: m.rss,
            pss: m.pss,
            private: m.private_clean.saturating_add(m.private_dirty),
            shared: m.shared_clean.saturating_add(m.shared_dirty),
        });
    }
    if let (Got::Denied, Some(files)) = (&r.files, f.files) {
        let files = (files.into_iter())
            .filter_map(|o| {
                let target = String::from_utf8_lossy(&o.target);
                let socket = (sockets.zip(socket_inode(&o.target)))
                    .and_then(|(s, inode)| s.get(inode).cloned());
                Some(OpenFile {
                    fd: i32::try_from(o.fd).ok()?,
                    kind: fd_kind(&target, || (o.file_type != 0).then_some(o.file_type)),
                    target: printable(&target),
                    socket,
                })
            })
            .collect();
        r.files = Got::Value(files);
    }
}

/// A process End Process gave the helper, under the number of the [`end_all`] call it came in,
/// and whether the helper signalled it.
pub type Signalled = (u64, Key, bool);

/// Sends `sig` to each of `procs` (a pid and its start time) off the event loop, through one
/// helper and one password prompt per [`MAX_TARGETS`] of them, and tells `told` of each, under
/// `call`, whether it was signalled, waking `wake`. A dismissed prompt ends the rest unsignalled.
pub fn end_all(
    call: u64,
    procs: Vec<Key>,
    sig: i32,
    told: Sender<Signalled>,
    wake: repriseapp::Waker,
) {
    end_all_with(
        PathBuf::from("/proc"),
        call,
        procs,
        sig,
        told,
        wake,
        end_set,
    );
}

/// [`end_all`] under `root` (`/proc`), ending each set of at most [`MAX_TARGETS`] processes with
/// `end_set`, which answers whether each was signalled, or None when its prompt was dismissed. A
/// pid the helper would refuse (1 or less, or one already in the call), and one [`gone`] when its
/// set is filled right before the prompt, is told unsignalled without asking.
fn end_all_with(
    root: PathBuf,
    call: u64,
    procs: Vec<Key>,
    sig: i32,
    told: Sender<Signalled>,
    wake: repriseapp::Waker,
    end_set: fn(&Ends) -> Option<Vec<bool>>,
) -> Option<std::thread::JoinHandle<()>> {
    let signal = Signal::of(sig)?;
    Some(std::thread::spawn(move || {
        let mut seen = HashSet::new();
        let (good, bad): (Vec<Key>, Vec<Key>) = procs
            .into_iter()
            .partition(|&(pid, _)| u32::try_from(pid).is_ok_and(|p| p > 1) && seen.insert(pid));
        for key in bad {
            let _ = told.send((call, key, false));
        }
        let mut left = good.into_iter();
        loop {
            let mut set = Vec::with_capacity(MAX_TARGETS);
            for key in left.by_ref() {
                if gone(&root, key) {
                    let _ = told.send((call, key, false));
                    continue;
                }
                set.push(key);
                if set.len() == MAX_TARGETS {
                    break;
                }
            }
            if set.is_empty() {
                break;
            }
            let ends = Ends {
                signal,
                targets: (set.iter())
                    .map(|&(pid, start)| Target {
                        pid: pid as u32,
                        start,
                    })
                    .collect(),
            };
            let Some(signalled) = end_set(&ends) else {
                for key in set.into_iter().chain(left) {
                    let _ = told.send((call, key, false));
                }
                break;
            };
            for (&key, s) in set.iter().zip(signalled) {
                let _ = told.send((call, key, s));
            }
        }
        wake.wake();
    }))
}

/// Whether process `key` under `root` is no longer running: its pid reads another start time, or
/// has no entry while pid 1's shows that `root` hides no process. The helper would signal neither.
fn gone(root: &Path, (pid, start): Key) -> bool {
    match std::fs::read_to_string(root.join(pid.to_string()).join("stat")) {
        Ok(stat) => procfs::parse_stat(&stat).is_some_and(|s| s.start != start),
        Err(e) => e.kind() == io::ErrorKind::NotFound && root.join("1").exists(),
    }
}

/// Ends `ends` through a helper of its own: whether each target may have been signalled, in
/// order, or None when its prompt was dismissed. Once a reply fails, the rest are not read.
fn end_set(ends: &Ends) -> Option<Vec<bool>> {
    let came = Helper::start(Run::End(ends.clone())).map(|mut h| {
        let mut failed = false;
        (ends.targets.iter())
            .map(|_| {
                if failed {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                let r = h.ended();
                failed = r.is_err();
                r
            })
            .collect()
    });
    outcome(ends, came)
}

/// Why a helper that exited with `code` did not greet ([`Helper::over`]'s `e`).
fn failure(code: Option<i32>, e: io::Error) -> Failure {
    match code {
        // pkexec's 126: the prompt dismissed; 127: not authorized, or pkexec failed.
        Some(126) => Failure::Dismissed,
        Some(127) => Failure::NotAllowed,
        Some(1) if e.kind() == io::ErrorKind::UnexpectedEof => {
            Failure::NoGreeting("the helper could not confine itself (exit 1)".into())
        }
        Some(2) if e.kind() == io::ErrorKind::UnexpectedEof => Failure::NoGreeting(
            "the helper refused its command line (exit 2); an installed helper of another \
             version than Task Manager's does"
                .into(),
        ),
        _ => Failure::Other(format!("helper ended ({code:?}): {e}")),
    }
}

/// [`end_set`]'s answer for what came of `ends`' helper: its reply for each target in order, or
/// why it did not start. An outcome not known, such as a helper of another version or a reply
/// that did not come, counts as signalled, so End Now still follows if the process outlives the
/// wait.
fn outcome(ends: &Ends, came: Result<Vec<io::Result<Ended>>, Failure>) -> Option<Vec<bool>> {
    let pids: Vec<u32> = ends.targets.iter().map(|t| t.pid).collect();
    let all = |signalled| Some(vec![signalled; pids.len()]);
    let replies = match came {
        Ok(replies) => replies,
        Err(Failure::Dismissed) => {
            log::info!("End Process {pids:?}: the prompt was dismissed; the rest are left");
            return None;
        }
        Err(Failure::NotAllowed) => {
            log::info!("End Process {pids:?}: not allowed");
            return all(false);
        }
        Err(Failure::NoPkexec(why) | Failure::NoGreeting(why)) => {
            log::warn!("End Process {pids:?}: {why}");
            return all(false);
        }
        Err(Failure::Other(why)) => {
            log::warn!("End Process {pids:?}: {why}");
            return all(true);
        }
    };
    let signal = ends.signal.arg();
    let told = (pids.iter().zip(replies)).map(|(pid, r)| match r {
        Ok(Ended::Sent) => {
            log::info!("End Process {pid}: sent {signal}");
            true
        }
        Ok(e) => {
            log::info!("End Process {pid}: {e:?}");
            false
        }
        Err(e) => {
            log::warn!("End Process {pid}: no reply from the helper: {e}");
            true
        }
    });
    Some(told.collect())
}

/// Whether the user is an administrator to polkit, which offers them the helper.
pub fn is_admin() -> bool {
    let mut gids = vec![0 as libc::gid_t; 256];
    // SAFETY: getgroups writes at most `gids.len()` entries into `gids`.
    let n = unsafe { libc::getgroups(gids.len() as libc::c_int, gids.as_mut_ptr()) };
    let Ok(n) = usize::try_from(n) else {
        return false;
    };
    gids.truncate(n);
    // SAFETY: getegid has no failure case.
    gids.push(unsafe { libc::getegid() });
    ADMIN_GROUPS
        .iter()
        .filter_map(|name| group_id(name))
        .any(|g| gids.contains(&g))
}

fn group_id(name: &str) -> Option<libc::gid_t> {
    let name = std::ffi::CString::new(name).ok()?;
    let mut buf = vec![0u8; 16 << 10];
    // SAFETY: `libc::group` is a plain C struct; all zeroes is a valid value.
    let mut grp: libc::group = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::group = std::ptr::null_mut();
    // SAFETY: getgrnam_r writes only through the pointers passed, which point at live locals.
    let rc = unsafe {
        libc::getgrnam_r(
            name.as_ptr(),
            &mut grp,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut found,
        )
    };
    (rc == 0 && !found.is_null()).then_some(grp.gr_gid)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::details::read::FdKind;
    use std::os::unix::fs::symlink;

    /// A `/proc` in a new folder holding `procs`, each a pid and start time, with a stat and an
    /// empty `fd` folder.
    fn proc_dirs(procs: &[Key]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for &(pid, start) in procs {
            let d = root.path().join(pid.to_string());
            std::fs::create_dir_all(d.join("fd")).unwrap();
            let stat =
                format!("{pid} (sshd) S 1 1 1 0 -1 0 0 0 0 0 5 0 0 0 20 0 3 0 {start} 1000 250 0");
            std::fs::write(d.join("stat"), stat).unwrap();
        }
        root
    }

    #[test]
    fn a_sheets_fields_proc_denied_come_from_the_helper_while_its_pid_names_it() {
        let ours = proc_dirs(&[(9, 77)]);
        let roots = proc_dirs(&[(9, 77)]);
        let d = roots.path().join("9");
        std::fs::write(d.join("io"), "read_bytes: 4096\nwrite_bytes: 8192\n").unwrap();
        let rollup = "Rss: 300 kB\nPss: 200 kB\nShared_Clean: 10 kB\nShared_Dirty: 5 kB\n\
                      Private_Clean: 20 kB\nPrivate_Dirty: 100 kB\n";
        std::fs::write(d.join("smaps_rollup"), rollup).unwrap();
        let program = std::fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
        symlink(&program, d.join("exe")).unwrap();
        symlink("/", d.join("cwd")).unwrap();
        symlink("/dev/null", d.join("fd/0")).unwrap();
        symlink("socket:[555]", d.join("fd/3")).unwrap();
        let denied = || Reading {
            exe: Got::Denied,
            cwd: Got::Denied,
            io: Got::Denied,
            rollup: Got::Denied,
            files: Got::Denied,
            ..Reading::default()
        };
        let mut r = Reader::new(ours.path());
        assert!(r.link().is_none(), "no helper, nothing filled");
        r.set_helper(Some(served(roots.path())));
        let link = r.link().unwrap();
        let fill = |key, got: &mut Reading| fill(&link, ours.path(), key, got, None);
        let mut got = denied();
        fill((9, 77), &mut got);
        assert_eq!(got.exe, Got::Value(program));
        assert_eq!(got.cwd, Got::Value("/".into()));
        assert_eq!(
            got.io,
            Got::Value(IoBytes {
                read: 4096,
                write: 8192
            })
        );
        let split = Rollup {
            rss: 300,
            pss: 200,
            private: 120,
            shared: 15,
        };
        assert_eq!(got.rollup, Got::Value(split));
        let Got::Value(files) = &got.files else {
            panic!("the helper lists its files");
        };
        let kinds: Vec<(i32, FdKind)> = files.iter().map(|f| (f.fd, f.kind)).collect();
        assert_eq!(kinds, [(0, FdKind::Device), (3, FdKind::Socket)]);
        let mut reused = denied();
        fill((9, 78), &mut reused);
        assert_eq!(reused, denied(), "pid 9 is another process now");
        let mut own = Reading {
            exe: Got::Value("/usr/bin/foot".into()),
            ..Reading::default()
        };
        fill((9, 77), &mut own);
        assert_eq!(
            own.exe,
            Got::Value("/usr/bin/foot".into()),
            "what /proc gave stays"
        );
        assert!(!r.take_lost());
    }

    #[test]
    fn a_program_file_proc_hides_comes_from_the_helper_once_per_exec() {
        let ours = proc_dirs(&[(9, 77), (10, 80)]);
        symlink("/usr/bin/true", ours.path().join("10/exe")).unwrap();
        let roots = proc_dirs(&[(9, 77)]);
        let real = std::fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
        symlink(&real, roots.path().join("9/exe")).unwrap();
        let mut r = Reader::new(ours.path());
        let now = Instant::now();
        assert_eq!(r.exe((9, 77), "sshd", 1, now), None, "no helper");
        r.set_helper(Some(served(roots.path())));
        r.begin();
        assert_eq!(r.exe((9, 77), "sshd", 1, now), Some(real.clone()));
        assert_eq!(
            r.exe((10, 80), "foot", 1, now),
            None,
            "the user reads its own"
        );
        let other = roots.path().join("other");
        std::fs::write(&other, "").unwrap();
        let other = std::fs::canonicalize(other).unwrap();
        std::fs::remove_file(roots.path().join("9/exe")).unwrap();
        symlink(&other, roots.path().join("9/exe")).unwrap();
        assert_eq!(
            r.exe((9, 77), "sshd", 1, now),
            Some(real),
            "read once while it runs the same program"
        );
        assert_eq!(
            r.exe((9, 77), "sshd", 2, now),
            Some(other),
            "an exec reads it again"
        );
        std::fs::remove_file(roots.path().join("9/exe")).unwrap();
        symlink("/nonexistent/sshd", roots.path().join("9/exe")).unwrap();
        assert_eq!(r.exe((9, 77), "sshd", 3, now), None, "no file gives none");
    }

    #[test]
    fn a_program_file_is_rechecked_by_its_device_and_inode_one_process_a_sample() {
        let ours = proc_dirs(&[(9, 77), (10, 80)]);
        let roots = proc_dirs(&[(9, 77), (10, 80)]);
        let file = |name: &str| {
            let p = roots.path().join(name);
            std::fs::write(&p, name).unwrap();
            std::fs::canonicalize(p).unwrap()
        };
        let (a, c) = (file("a"), file("c"));
        let b = roots.path().join("b");
        std::fs::hard_link(&a, &b).unwrap();
        let b = std::fs::canonicalize(b).unwrap();
        let point = |pid: i32, to: &Path| {
            let link = roots.path().join(format!("{pid}/exe"));
            let _ = std::fs::remove_file(&link);
            symlink(to, link).unwrap();
        };
        point(9, &a);
        point(10, &a);
        let mut r = Reader::new(ours.path());
        r.set_helper(Some(served(roots.path())));
        r.begin();
        let t0 = Instant::now();
        let exe = |r: &mut Reader, pid, at| {
            let start = if pid == 9 { 77 } else { 80 };
            r.exe((pid, start), "sh", 0, at)
        };
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(exe(&mut r, 9, t0), Some(a.clone()));
        assert_eq!(exe(&mut r, 10, t1), Some(a.clone()));
        point(9, &b);
        point(10, &c);
        let half = t1 + EXE_AGAIN / 2;
        assert_eq!(exe(&mut r, 9, half), Some(a.clone()), "not due yet");
        let later = t1 + EXE_AGAIN;
        assert_eq!(
            exe(&mut r, 10, later),
            Some(a.clone()),
            "the longest unchecked goes first, whatever order the sample asks in"
        );
        assert_eq!(
            exe(&mut r, 9, later),
            Some(a.clone()),
            "another name for the same file keeps the entry"
        );
        let next = later + Duration::from_secs(1);
        assert_eq!(
            exe(&mut r, 9, next),
            Some(a.clone()),
            "rechecked last sample"
        );
        assert_eq!(
            exe(&mut r, 10, next),
            Some(c),
            "an exec into another file, same comm and argument address, drops it"
        );
    }

    #[test]
    fn sockets_no_process_of_the_users_holds_are_named_from_the_helpers_list() {
        let ours = proc_dirs(&[(9, 77), (12, 90)]);
        let roots = proc_dirs(&[(9, 77), (12, 90)]);
        symlink("socket:[555]", roots.path().join("9/fd/3")).unwrap();
        symlink("socket:[556]", roots.path().join("12/fd/3")).unwrap();
        let mut r = Reader::new(ours.path());
        let t0 = Instant::now();
        let procs = [(9, 77), (12, 90)];
        assert!(settled(&mut r, t0, &[555], &procs).is_empty(), "no helper");
        r.set_helper(Some(served(roots.path())));
        assert_eq!(
            settled(&mut r, t0, &[555, 556], &[(9, 77)]),
            HashMap::from([(555, (9, 77))]),
            "a holder not listed names nothing"
        );
        symlink("socket:[557]", roots.path().join("9/fd/4")).unwrap();
        assert_eq!(
            settled(&mut r, t0 + Duration::from_secs(1), &[555, 557], &procs),
            HashMap::from([(555, (9, 77))]),
            "a new socket waits for the next ask"
        );
        let t1 = t0 + r.sockets.every();
        assert_eq!(
            settled(&mut r, t1, &[555, 557], &procs),
            HashMap::from([(555, (9, 77)), (557, (9, 77))])
        );
        assert_eq!(
            settled(&mut r, t1, &[555, 558], &procs),
            HashMap::from([(555, (9, 77))]),
            "asked again for a socket new since, not before SOCKETS_EVERY"
        );
        symlink("socket:[558]", roots.path().join("12/fd/4")).unwrap();
        let t2 = t1 + r.sockets.every();
        assert_eq!(
            settled(&mut r, t2, &[555, 558], &procs).get(&558),
            Some(&(12, 90))
        );
        symlink("socket:[559]", roots.path().join("12/fd/5")).unwrap();
        let t3 = t2 + r.sockets.every();
        let mut owners = settled(&mut r, t3, &[559, 560], &procs);
        assert_eq!(owners.remove(&559), Some((12, 90)));
        symlink("socket:[560]", roots.path().join("12/fd/6")).unwrap();
        assert!(
            !settled(&mut r, t3 + SOCKETS_EVERY, &[559, 560], &procs).contains_key(&560),
            "a socket left without a holder is not looked for at every sample"
        );
        assert_eq!(
            settled(&mut r, t3 + SOCKETS_AGAIN, &[559, 560], &procs).get(&560),
            Some(&(12, 90)),
            "but again after SOCKETS_AGAIN"
        );
    }

    #[test]
    fn a_socket_holder_whose_pid_started_again_since_the_sample_is_not_named() {
        let procs = [(9, 77), (12, 80)];
        let ours = proc_dirs(&procs);
        let roots = proc_dirs(&procs);
        symlink("socket:[555]", roots.path().join("9/fd/3")).unwrap();
        symlink("socket:[556]", roots.path().join("9/fd/4")).unwrap();
        symlink("socket:[556]", roots.path().join("12/fd/3")).unwrap();
        let stat = ours.path().join("9/stat");
        let reused = std::fs::read_to_string(&stat)
            .unwrap()
            .replace(" 77 ", " 78 ");
        let h = served_with(roots.path(), move |asked| match asked {
            true => std::fs::write(&stat, &reused),
            false => Ok(()),
        });
        let mut r = Reader::new(ours.path());
        r.set_helper(Some(h));
        assert_eq!(
            settled(&mut r, Instant::now(), &[555, 556], &procs),
            HashMap::from([(556, (12, 80))]),
            "pid 9 started again while the helper listed it, and pid 12 still holds 556"
        );
    }

    /// [`Reader::socket_owners`] once the list it asked for, if any, is in.
    fn settled(r: &mut Reader, now: Instant, unnamed: &[u64], procs: &[Key]) -> HashMap<u64, Key> {
        r.socket_owners(now, unnamed, procs);
        r.sockets.take_answer(true);
        r.socket_owners(now, unnamed, procs)
    }

    #[test]
    fn an_ask_that_panics_with_the_helper_out_leaves_it_lost_not_out() {
        let ours = proc_dirs(&[]);
        let mut r = Reader::new(ours.path());
        r.set_helper(Some(served(ours.path())));
        let link = r.link().unwrap();
        let panicked = std::thread::spawn(move || {
            let _taken = Taken::new(&link);
            panic!("mid-ask");
        })
        .join();
        assert!(panicked.is_err());
        r.begin();
        assert!(r.take_lost(), "the sampler lets it go");
        assert!(r.link().is_none());
    }

    #[test]
    fn a_slow_socket_list_holds_up_no_sample_and_spaces_the_next_ask_by_its_time() {
        const SLOW: Duration = Duration::from_millis(500);
        let procs = [(9, 77)];
        let ours = proc_dirs(&procs);
        let roots = proc_dirs(&procs);
        symlink("socket:[555]", roots.path().join("9/fd/3")).unwrap();
        let asks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&asks);
        let (go, release) = std::sync::mpsc::channel::<()>();
        let h = served_with(roots.path(), move |asked| {
            let n = 1 + counted.fetch_add(usize::from(asked), std::sync::atomic::Ordering::SeqCst);
            if asked && n == 2 {
                let _ = release.recv_timeout(Duration::from_secs(10));
                std::thread::sleep(SLOW);
            }
            Ok(())
        });
        let asked = || asks.load(std::sync::atomic::Ordering::SeqCst);
        let mut r = Reader::new(ours.path());
        r.set_helper(Some(h));
        let t0 = Instant::now();
        assert_eq!(
            settled(&mut r, t0, &[555], &procs),
            HashMap::from([(555, (9, 77))])
        );
        symlink("socket:[557]", roots.path().join("9/fd/4")).unwrap();
        let t1 = t0 + r.sockets.every();
        assert_eq!(
            r.socket_owners(t1, &[555, 557], &procs),
            HashMap::from([(555, (9, 77))]),
            "the sample does not wait for the list, and the last one stays"
        );
        go.send(()).unwrap();
        r.sockets.take_answer(true);
        assert_eq!(asked(), 2);
        assert_eq!(
            r.socket_owners(t1 + Duration::from_secs(1), &[555, 557], &procs),
            HashMap::from([(555, (9, 77)), (557, (9, 77))]),
            "a later sample takes the slow list in"
        );
        let every = r.sockets.every();
        assert!(every >= SLOW * SOCKETS_SPACING, "{every:?}");
        symlink("socket:[558]", roots.path().join("9/fd/5")).unwrap();
        assert!(!settled(&mut r, t1 + SOCKETS_EVERY, &[555, 558], &procs).contains_key(&558));
        assert_eq!(
            asked(),
            2,
            "a slow list is not asked again after SOCKETS_EVERY"
        );
        assert_eq!(
            settled(&mut r, t1 + every, &[555, 558], &procs).get(&558),
            Some(&(9, 77)),
            "but SOCKETS_SPACING times as long as it took"
        );
        assert!(!r.take_lost());
    }

    #[test]
    fn the_next_ask_waits_sockets_spacing_times_the_list_between_sockets_every_and_again() {
        let spaced = |ms| {
            let ask = SocketAsk {
                took: Duration::from_millis(ms),
                ..SocketAsk::default()
            };
            ask.every()
        };
        assert_eq!(spaced(0), SOCKETS_EVERY);
        assert_eq!(spaced(100), SOCKETS_EVERY);
        assert_eq!(spaced(270), Duration::from_millis(5400));
        assert_eq!(spaced(1000), Duration::from_secs(20));
        assert_eq!(spaced(1500), SOCKETS_AGAIN);
        assert_eq!(spaced(5000), SOCKETS_AGAIN);
    }

    /// A helper served on a thread from a `/proc` at `root`, as the real one serves.
    pub(crate) fn served(root: &Path) -> Helper {
        served_with(root, |_| Ok(()))
    }

    /// [`served`], running `watch` as the helper's watchdog runs: `true` once a request is in.
    pub(crate) fn served_with(
        root: &Path,
        mut watch: impl FnMut(bool) -> io::Result<()> + Send + 'static,
    ) -> Helper {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            let mut out = theirs.try_clone().unwrap();
            out.write_all(&GREETING).unwrap();
            let mut input = theirs;
            let _ = reprise_taskmgr_helper::serve::serve(&root, &mut input, &mut out, &mut watch);
        });
        Helper::over(ours).unwrap()
    }

    #[test]
    fn a_pid_reused_while_the_helper_reads_it_fills_nothing() {
        let ours = proc_dirs(&[(9, 77)]);
        let roots = proc_dirs(&[(9, 77)]);
        symlink(std::env::current_exe().unwrap(), roots.path().join("9/exe")).unwrap();
        let stat = ours.path().join("9/stat");
        let reused = std::fs::read_to_string(&stat)
            .unwrap()
            .replace(" 77 ", " 78 ");
        let h = served_with(roots.path(), move |asked| match asked {
            true => std::fs::write(&stat, &reused),
            false => Ok(()),
        });
        let mut r = Reader::new(ours.path());
        r.set_helper(Some(h));
        let mut got = Reading {
            exe: Got::Denied,
            ..Reading::default()
        };
        fill(&r.link().unwrap(), ours.path(), (9, 77), &mut got, None);
        assert_eq!(
            got.exe,
            Got::Denied,
            "pid 9 started again while it was read"
        );
    }

    /// A helper that greets and never answers, and its other end, which keeps it from ending.
    fn silent() -> (Helper, UnixStream) {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        theirs.write_all(&GREETING).unwrap();
        (Helper::over(ours).unwrap(), theirs)
    }

    #[test]
    fn a_sheets_ask_stuck_in_the_helper_holds_up_no_sample() {
        let ours = proc_dirs(&[(9, 77)]);
        let (h, _theirs) = silent();
        let mut r = Reader::new(ours.path());
        r.set_helper(Some(h));
        let link = r.link().unwrap();
        let root = ours.path().to_path_buf();
        let sheet = {
            let link = Arc::clone(&link);
            std::thread::spawn(move || {
                let mut got = Reading {
                    io: Got::Denied,
                    ..Reading::default()
                };
                fill(&link, &root, (9, 77), &mut got, None);
                got.io
            })
        };
        while !matches!(*link.slot(), Slot::Out) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let t = Instant::now();
        r.begin();
        assert!(r.helper.is_none(), "the sheet has it out");
        assert_eq!(r.io(9), None);
        r.end();
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        r.set_helper(None);
        assert_eq!(sheet.join().unwrap(), Got::Denied);
        assert!(
            t.elapsed() < REPLY_WAIT,
            "turning the helper off ends the stuck ask"
        );
        assert!(!r.take_lost(), "a helper turned off is not lost");
        let (h, theirs) = silent();
        drop(theirs);
        r.set_helper(Some(h));
        let mut got = Reading {
            io: Got::Denied,
            ..Reading::default()
        };
        fill(&r.link().unwrap(), ours.path(), (9, 77), &mut got, None);
        r.begin();
        assert!(
            r.take_lost(),
            "a helper that failed on a sheet's ask is lost"
        );
        assert!(r.link().is_none());
    }

    static ENDED: Mutex<Vec<Vec<u32>>> = Mutex::new(Vec::new());
    static ENDED_ROOT: Mutex<Option<PathBuf>> = Mutex::new(None);

    #[test]
    fn one_prompt_ends_up_to_sixteen_running_and_a_dismissed_one_leaves_the_rest_unsignalled() {
        let (told, reports) = std::sync::mpsc::channel();
        let mut procs: Vec<Key> = (100..140).map(|pid| (pid, 7)).collect();
        procs.insert(3, (1, 10));
        procs.insert(5, (101, 8));
        let running = (100..140)
            .filter(|&pid| pid != 105)
            .map(|pid| (pid, if pid == 104 { 9 } else { 7 }));
        let root = proc_dirs(&running.chain([(1, 1)]).collect::<Vec<_>>());
        *ENDED_ROOT.lock().unwrap() = Some(root.path().to_owned());
        let end_set = |e: &Ends| {
            let pids: Vec<u32> = e.targets.iter().map(|t| t.pid).collect();
            let mut ended = ENDED.lock().unwrap();
            if ended.is_empty() {
                let root = ENDED_ROOT.lock().unwrap().clone().unwrap();
                std::fs::remove_dir_all(root.join("120")).unwrap();
            }
            ended.push(pids.clone());
            (!pids.contains(&130)).then(|| pids.iter().map(|p| p % 2 == 0).collect())
        };
        let thread = end_all_with(
            root.path().to_owned(),
            3,
            procs.clone(),
            libc::SIGTERM,
            told,
            repriseapp::Waker::noop(),
            end_set,
        );
        thread.unwrap().join().unwrap();
        let sets = ENDED.lock().unwrap().clone();
        let lens: Vec<usize> = sets.iter().map(Vec::len).collect();
        assert_eq!(lens, [MAX_TARGETS, MAX_TARGETS], "two prompts of 16 asked");
        assert_eq!(
            sets[0][..6],
            [100, 101, 102, 103, 106, 107],
            "pid 1, a pid twice, a reused pid and a gone one are left out"
        );
        assert_eq!(
            sets[1][..3],
            [118, 119, 121],
            "a process gone while the first prompt was up is left out of the second"
        );
        let got: HashMap<Key, bool> = reports
            .try_iter()
            .map(|(call, key, s)| {
                assert_eq!(call, 3);
                (key, s)
            })
            .collect();
        assert_eq!(got.len(), procs.len(), "every process is told of once");
        assert!(!got[&(1, 10)], "pid 1");
        assert!(!got[&(101, 8)], "the second entry for pid 101");
        assert!(!got[&(104, 7)] && !got[&(105, 7)] && !got[&(120, 7)]);
        assert_eq!((got[&(100, 7)], got[&(101, 7)]), (true, false));
        assert!(
            (118..140).all(|pid| !got[&(pid, 7)]),
            "the dismissed prompt's set and the rest after it are left unsignalled"
        );
    }

    #[test]
    fn a_process_is_gone_only_where_its_pid_reads_another_start_or_shows_no_entry_of_all() {
        let root = proc_dirs(&[(1, 1), (5, 7)]);
        assert!(!gone(root.path(), (5, 7)));
        assert!(gone(root.path(), (5, 8)), "another start");
        assert!(gone(root.path(), (6, 7)), "no entry");
        std::fs::remove_dir_all(root.path().join("1")).unwrap();
        assert!(!gone(root.path(), (6, 7)), "no entry where pid 1 is hidden");
    }

    #[test]
    fn an_end_whose_outcome_is_not_known_counts_as_signalled() {
        let ends = Ends {
            signal: Signal::Term,
            targets: [300, 301, 302].map(|pid| Target { pid, start: 400 }).into(),
        };
        let other = || io::Error::new(io::ErrorKind::InvalidData, "not the helper of this build");
        let unsaid = || io::Error::from(io::ErrorKind::UnexpectedEof);
        let came = |c| outcome(&ends, c);
        let exited = |code, e| came(Err(failure(Some(code), e)));
        assert_eq!(
            came(Ok(vec![Ok(Ended::Sent), Ok(Ended::Gone), Err(unsaid())])),
            Some(vec![true, false, true]),
            "each target by its own reply, one that did not come as signalled"
        );
        assert_eq!(
            exited(0, other()),
            Some(vec![true; 3]),
            "a helper of another version signals before Task Manager reads its greeting"
        );
        assert_eq!(
            exited(1, other()),
            Some(vec![true; 3]),
            "and fails writing its reply once Task Manager let go"
        );
        for code in [1, 2] {
            assert_eq!(
                exited(code, unsaid()),
                Some(vec![false; 3]),
                "a helper that exits {code} without greeting signalled nothing"
            );
        }
        assert_eq!(exited(127, unsaid()), Some(vec![false; 3]), "not allowed");
        assert_eq!(
            came(Err(Failure::NoPkexec("pkexec: not found".into()))),
            Some(vec![false; 3])
        );
        assert_eq!(exited(126, unsaid()), None, "dismissed");
    }

    #[test]
    fn io_denied_to_the_user_comes_from_the_helper_and_a_failed_one_is_let_go() {
        let ours = tempfile::tempdir().unwrap();
        let roots = tempfile::tempdir().unwrap();
        for dir in [ours.path(), roots.path()] {
            std::fs::create_dir_all(dir.join("5")).unwrap();
            std::fs::create_dir_all(dir.join("9")).unwrap();
        }
        let io = |r, w| format!("read_bytes: {r}\nwrite_bytes: {w}\n");
        std::fs::write(ours.path().join("5/io"), io(1, 2)).unwrap();
        std::fs::write(roots.path().join("9/io"), io(4096, 8192)).unwrap();
        let mut r = Reader::new(ours.path());
        assert_eq!(r.io(9), None, "no helper, no root's process");
        r.set_helper(Some(served(roots.path())));
        r.begin();
        assert_eq!(r.io(5), Some(IoBytes { read: 1, write: 2 }));
        let root = Some(IoBytes {
            read: 4096,
            write: 8192,
        });
        assert_eq!(r.io(9), root);
        assert!(!r.take_lost());
        let (ours_end, theirs) = UnixStream::pair().unwrap();
        let mut hello = theirs.try_clone().unwrap();
        hello.write_all(&GREETING).unwrap();
        drop((hello, theirs));
        r.set_helper(Some(Helper::over(ours_end).unwrap()));
        r.begin();
        assert_eq!(r.io(9), None);
        assert!(r.take_lost(), "a helper that went away is reported once");
        assert!(!r.take_lost());
    }

    #[test]
    fn a_helper_that_stops_answering_is_let_go_and_reaped_without_waiting_on_it() {
        let empty = tempfile::tempdir().unwrap();
        let greeted = served(empty.path());
        assert_eq!(greeted.conn.read_timeout().unwrap(), Some(REPLY_WAIT));
        assert_eq!(greeted.conn.write_timeout().unwrap(), Some(REPLY_WAIT));
        let (conn, child) = launch("sleep", &["60"]).unwrap();
        let proc = PathBuf::from(format!("/proc/{}", child.id()));
        conn.set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let h = Helper {
            conn,
            child: Some(child),
        };
        let mut r = Reader::new(empty.path());
        r.set_helper(Some(h));
        r.begin();
        let t = Instant::now();
        assert_eq!(r.io(9), None);
        assert!(t.elapsed() < STOP_WAIT, "{:?}", t.elapsed());
        assert!(r.take_lost(), "a silent helper counts as lost");
        assert!(r.helper.is_none());
        let deadline = Instant::now() + Duration::from_secs(10);
        while proc.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!proc.exists(), "it was killed and reaped");
    }

    #[test]
    fn no_other_process_can_reopen_the_helpers_socket_and_a_stop_ends_its_input() {
        let (conn, mut child) = launch::<&str>("cat", &[]).unwrap();
        let ours = format!("/proc/{}/fd/{}", std::process::id(), conn.as_raw_fd());
        let other = Command::new("sh")
            .args(["-c", "exec 3<>\"$0\"", &ours])
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        assert!(!other.status.success());
        let why = String::from_utf8_lossy(&other.stderr);
        assert!(why.contains("No such device or address"), "{why}");
        for write in [false, true] {
            let e = (std::fs::OpenOptions::new().read(!write).write(write))
                .open(&ours)
                .unwrap_err();
            assert_eq!(e.raw_os_error(), Some(libc::ENXIO), "write {write}");
        }
        for fd in [0, 1] {
            let t = std::fs::read_link(format!("/proc/{}/fd/{fd}", child.id())).unwrap();
            assert!(
                t.to_string_lossy().starts_with("socket:["),
                "fd {fd}: {t:?}"
            );
        }
        (&conn).write_all(b"ping").unwrap();
        let mut back = [0; 4];
        (&conn).read_exact(&mut back).unwrap();
        assert_eq!(&back, b"ping");
        conn.shutdown(std::net::Shutdown::Write).unwrap();
        assert!(
            exits_within(&child, Duration::from_secs(10)),
            "its input ended"
        );
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn a_helper_that_does_not_exit_never_holds_up_its_stop() {
        let (conn, child) = launch("sleep", &["60"]).unwrap();
        let proc = PathBuf::from(format!("/proc/{}", child.id()));
        let mut h = Helper {
            conn,
            child: Some(child),
        };
        let t = Instant::now();
        h.stop(Duration::from_millis(100));
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        drop(h);
        let deadline = Instant::now() + Duration::from_secs(10);
        while proc.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!proc.exists(), "it was killed and reaped");
    }
}
