//! Task Manager's side of reprise-taskmgr-helper, the root helper behind File > Show details for
//! all processes and End Process on another user's process. [`Reader`] reads `/proc` first and asks
//! the helper only where that is denied.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

pub use reprise_taskmgr_helper::privs::Run;
use reprise_taskmgr_helper::privs::{Ends, MAX_TARGETS, Target};
use reprise_taskmgr_helper::procread::socket_inode;
use reprise_taskmgr_helper::proto::{
    self, Ended, FactsReply, Fields, GREETING, Io, Request, Signal, SocketOwner,
};
use repriseapp::Poster;
use reprisefs::pkexec;

use crate::details::read::{Got, OpenFile, Reading, fd_kind, printable};
use crate::procfs;
use crate::sample::Key;
use crate::sample::watch::Sockets;

/// How long a stopped helper has to exit before pkexec is killed.
const STOP_WAIT: Duration = Duration::from_secs(if cfg!(test) { 60 } else { 2 });

/// Longer than the helper's own watchdog, so one stalled in the kernel has ended itself by then.
const REPLY_WAIT: Duration =
    Duration::from_secs(reprise_taskmgr_helper::serve::REQUEST_LIMIT.as_secs() + 2);

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// Nothing was signalled: pkexec did not start, or the helper ended before its greeting.
    NotRun(String),
    Dismissed,
    NotAllowed,
    Other(String),
}

/// A running helper, spoken to over a socket pair: unlike a pipe, a socket cannot be reopened
/// through `/proc/<pid>/fd`, so no other process of the user can write it requests. Dropping it
/// shuts the socket, on which the helper exits.
#[derive(Debug)]
pub struct Helper {
    conn: UnixStream,
    child: Option<Child>,
}

/// Returns the other end of the socket pair on `program`'s stdin and stdout. Its stderr is
/// /dev/null: a full pipe there would block a root helper's error message.
fn launch(mut cmd: Command) -> io::Result<(UnixStream, Child)> {
    let (ours, theirs) = UnixStream::pair()?;
    let theirs = OwnedFd::from(theirs);
    let child = cmd
        .stdin(Stdio::from(theirs.try_clone()?))
        .stdout(Stdio::from(theirs))
        .stderr(Stdio::null())
        .spawn()?;
    Ok((ours, child))
}

impl Helper {
    /// Blocks until the password prompt is answered.
    pub fn start(run: Run) -> Result<Helper, Failure> {
        let helper = pkexec::command(Path::new(reprise_taskmgr_helper::PATH));
        let started = helper.and_then(|mut cmd| {
            cmd.args(run.args());
            launch(cmd)
        });
        let (conn, mut child) =
            started.map_err(|e| Failure::NotRun(format!("{}: {e}", pkexec::PATH)))?;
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

    /// The greeting waits on the password prompt, so only the replies after it are timed.
    pub fn over(conn: UnixStream) -> io::Result<Helper> {
        let mut hello = [0u8; GREETING.len()];
        (&conn).read_exact(&mut hello)?;
        if hello != GREETING {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "not the helper of this build"));
        }
        conn.set_read_timeout(Some(REPLY_WAIT))?;
        conn.set_write_timeout(Some(REPLY_WAIT))?;
        Ok(Helper { conn, child: None })
    }

    fn ask(&mut self, r: Request) -> io::Result<Vec<u8>> {
        (&self.conn).write_all(&r.encode())?;
        proto::read_reply(&mut &self.conn)
    }

    /// Waits up to `wait` for the helper to exit. Past that pkexec is killed, if it still runs as
    /// the user, and a thread reaps the helper.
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

fn exits_within(child: &Child, wait: Duration) -> bool {
    // The child is not reaped yet, so its pid names it.
    let pidfd = reprisebus::pidfd::open(child.id());
    pidfd.is_ok_and(|fd| matches!(reprisebus::ready(fd, libc::POLLIN, Some(wait)), Ok(1..)))
}

/// The least wait between asks while a socket is new.
const SOCKETS_EVERY: Duration = Duration::from_secs(2);
/// The wait between asks while a listed socket stays without a holder, which may have started after
/// the list or lie past its bound. Also the longest wait after a slow list.
const SOCKETS_AGAIN: Duration = Duration::from_secs(30);
/// The next ask for a new socket waits this many times as long as the last list took, so the helper
/// is out on lists at most 1/20 of the time.
const SOCKETS_SPACING: u32 = 20;

/// A hidden process's program file, as the helper read it under this comm and argument address.
struct Exe {
    comm: String,
    arg_start: u64,
    path: Option<PathBuf>,
}

#[derive(Default)]
struct SocketAsk {
    at: Option<Instant>,
    looked_for: HashSet<u64>,
    owners: HashMap<u64, Key>,
    out: Option<Receiver<Listed>>,
    took: Duration,
}

/// The holders by inode.
struct Listed {
    owners: HashMap<u64, Key>,
    took: Duration,
}

impl SocketAsk {
    fn every(&self) -> Duration {
        (self.took * SOCKETS_SPACING).clamp(SOCKETS_EVERY, SOCKETS_AGAIN)
    }

    fn take_answer(&mut self, wait: bool) {
        let Some(rx) = &self.out else { return };
        let got =
            if wait { rx.recv().map_err(|_| TryRecvError::Disconnected) } else { rx.try_recv() };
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

/// Nothing comes when the ask fails.
fn list_sockets(link: Arc<Link>, root: PathBuf, procs: Vec<Key>) -> io::Result<Receiver<Listed>> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let ask = move || {
        let Some(mut held) = link.hold(true) else { return };
        let t = Instant::now();
        let Some(owners) = link.ask(&mut held, Helper::sockets) else { return };
        let took = t.elapsed();
        drop(held);
        let owners = holders(&root, owners, &procs);
        let _ = tx.send(Listed { owners, took });
    };
    std::thread::Builder::new().name("helper sockets".into()).spawn(ask)?;
    Ok(rx)
}

/// `procs` was read before the list, so a pid still running with the same start was the one the
/// helper named.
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

/// The running helper, shared by the sampler, which holds it for a whole sample, and the threads
/// that hold it for one ask.
#[derive(Debug)]
pub struct Link {
    /// None once it stopped.
    helper: Mutex<Option<Helper>>,
    /// A stop shuts it to end an ask stuck while the helper is held.
    conn: UnixStream,
    /// It failed by itself.
    lost: AtomicBool,
}

impl Link {
    fn new(h: Helper) -> io::Result<Arc<Link>> {
        let conn = h.conn.try_clone()?;
        Ok(Arc::new(Link { helper: Mutex::new(Some(h)), conn, lost: AtomicBool::new(false) }))
    }

    /// The sampler does not `wait`, so an ask stuck in the kernel does not hold up the process
    /// list. None as well once an ask panicked, which leaves half a reply on the socket.
    pub fn hold(&self, wait: bool) -> Option<MutexGuard<'_, Option<Helper>>> {
        let held = match wait {
            true => self.helper.lock().map_err(TryLockError::from),
            false => self.helper.try_lock(),
        };
        if let Err(TryLockError::Poisoned(_)) = held {
            self.lost.store(true, Relaxed);
        }
        held.ok()
    }

    /// `slot` is what [`Link::hold`] gave. A helper that fails is stopped and lost.
    fn ask<T>(
        &self,
        slot: &mut Option<Helper>,
        f: impl FnOnce(&mut Helper) -> io::Result<T>,
    ) -> Option<T> {
        f(slot.as_mut()?)
            .inspect_err(|e| {
                log::warn!("the details helper failed: {e}");
                self.lost.store(true, Relaxed);
                if let Some(mut h) = slot.take() {
                    h.stop(Duration::ZERO);
                }
            })
            .ok()
    }

    fn stop(&self) {
        match self.helper.try_lock() {
            Ok(mut slot) => drop(slot.take()),
            Err(_) => {
                let _ = self.conn.shutdown(std::net::Shutdown::Both);
            }
        }
    }
}

pub struct Reader {
    root: PathBuf,
    link: Option<Arc<Link>>,
    exes: HashMap<Key, Exe>,
    sockets: SocketAsk,
}

impl Reader {
    pub fn new(root: &Path) -> Reader {
        Reader {
            root: root.to_path_buf(),
            link: None,
            exes: HashMap::new(),
            sockets: SocketAsk::default(),
        }
    }

    pub fn set_helper(&mut self, h: Option<Helper>) {
        if let Some(l) = self.link.take() {
            l.stop();
        }
        self.link = h.and_then(|h| {
            Link::new(h).inspect_err(|e| log::warn!("the details helper's socket: {e}")).ok()
        });
        self.forget();
    }

    pub fn link(&self) -> Option<Arc<Link>> {
        self.link.clone()
    }

    fn forget(&mut self) {
        self.exes.clear();
        self.sockets = SocketAsk::default();
    }

    /// True once for a helper that failed.
    pub fn take_lost(&mut self) -> bool {
        let lost = self.link.take_if(|l| l.lost.load(Relaxed)).is_some();
        if lost {
            self.forget();
        }
        lost
    }

    /// `slot` is what [`Link::hold`] gave, None while the helper is out.
    pub fn io(&self, slot: &mut Option<Helper>, pid: i32) -> Option<Io> {
        procfs::read_io(&self.root, pid).or_else(|| {
            let got = self.link.as_ref()?.ask(slot, |h| h.facts(pid, Fields::IO))?;
            let FactsReply::Found(f) = got else { return None };
            f.io
        })
    }

    /// The program file as the helper read it once. None without a helper, where the user may read
    /// the link, and for a process with no file or a deleted one.
    pub fn exe(
        &mut self,
        slot: &mut Option<Helper>,
        key: Key,
        comm: &str,
        arg_start: u64,
    ) -> Option<PathBuf> {
        let ours = self.link.as_ref()?;
        let kept = (self.exes.get(&key)).filter(|e| e.comm == comm && e.arg_start == arg_start);
        if let Some(e) = kept {
            return e.path.clone();
        }
        slot.as_ref()?;
        let link = self.root.join(key.0.to_string()).join("exe");
        let facts = |h: &mut Helper| facts_of(h, &self.root, key, Fields::EXE);
        let got = match std::fs::read_link(link) {
            Ok(_) => None,
            Err(_) => ours.ask(slot, facts).flatten().and_then(|f| f.exe),
        };
        let path = got.and_then(|p| procfs::program_file(PathBuf::from(OsString::from_vec(p))));
        self.exes.insert(key, Exe { comm: comm.to_string(), arg_start, path: path.clone() });
        path
    }

    pub fn keep_exes(&mut self, live: impl Fn(&Key) -> bool) {
        self.exes.retain(|k, _| live(k));
    }

    /// The holders of `unnamed`, sockets no process of the user's holds, from the helper's last
    /// list. A thread asks for the list, so a sample never waits on it.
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
                }
                Err(e) => log::warn!("no thread to ask the details helper for sockets: {e}"),
            }
        }
        let listed: HashSet<&Key> = procs.iter().collect();
        (unnamed.iter())
            .filter_map(|i| Some((*i, *self.sockets.owners.get(i)?)))
            .filter(|(_, k)| listed.contains(k))
            .collect()
    }
}

/// Runs on the sheet's reading thread: it waits while the helper is out on another ask.
pub fn fill(link: &Link, root: &Path, key: Key, r: &mut Reading, sockets: Option<&Sockets>) {
    let denied = [
        (matches!(r.exe, Got::Denied), Fields::EXE),
        (matches!(r.cwd, Got::Denied), Fields::CWD),
        (matches!(r.io, Got::Denied), Fields::IO),
        (matches!(r.rollup, Some(Got::Denied)), Fields::MEMORY),
        (matches!(r.files, Got::Denied), Fields::FILES),
    ];
    let Some(fields) =
        (denied.into_iter()).filter_map(|(d, f)| d.then_some(f)).reduce(Fields::with)
    else {
        return;
    };
    let Some(mut held) = link.hold(true) else { return };
    let got = link.ask(&mut held, |h| facts_of(h, root, key, fields));
    drop(held);
    if let Some(Some(f)) = got {
        with_facts(r, f, sockets);
    }
}

/// The folder under `root` is held open around the ask: a process reaped meanwhile reads nothing
/// through it, so a reused pid gives None.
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
    let started = || procfs::read_stat(&stat).is_ok_and(|s| s.is_some_and(|s| s.start == start));
    if !started() {
        return Ok(None);
    }
    let FactsReply::Found(f) = h.facts(pid, fields)? else {
        return Ok(None);
    };
    Ok(started().then_some(*f))
}

/// A path stays the kernel's bytes until the sheet draws it through [`printable`]; a file's link is
/// made printable here, as the sheet's own reads are.
pub fn with_facts(r: &mut Reading, f: proto::Facts, sockets: Option<&Sockets>) {
    let path = |b: Vec<u8>| PathBuf::from(OsString::from_vec(b));
    if let (Got::Denied, Some(exe)) = (&r.exe, f.exe) {
        r.exe = Got::Value(path(exe));
    }
    if let (Got::Denied, Some(cwd)) = (&r.cwd, f.cwd) {
        r.cwd = Got::Value(path(cwd));
    }
    if let (Got::Denied, Some(io)) = (&r.io, f.io) {
        r.io = Got::Value(io);
    }
    if let (Some(Got::Denied), Some(m)) = (&r.rollup, f.memory) {
        r.rollup = Some(Got::Value(m));
    }
    if let (Got::Denied, Some(files)) = (&r.files, f.files) {
        r.files_cut = files.cut;
        let files = (files.open.into_iter())
            .filter_map(|o| {
                let target = String::from_utf8_lossy(&o.target);
                let socket = (sockets.zip(socket_inode(&o.target)))
                    .and_then(|(s, inode)| s.get(inode).cloned());
                Some(OpenFile {
                    fd: i32::try_from(o.fd).ok()?,
                    kind: fd_kind(&target, || o.file_type),
                    target: printable(&target),
                    socket,
                })
            })
            .collect();
        r.files = Got::Value(files);
    }
}

/// An [`end_all`] call's number, the processes the helper signalled, and why it left the rest.
pub type Signalled = (u64, Vec<Key>, Option<Failure>);

/// Signals off the event loop what of `procs` runs on past `after`, one password prompt for each
/// [`MAX_TARGETS`], and reports to `told` once. After a dismissed or refused one the rest are left.
pub fn end_all(call: u64, procs: Vec<Key>, sig: i32, after: Duration, told: Poster<Signalled>) {
    end_all_with(PathBuf::from("/proc"), call, procs, sig, after, told, end_set);
}

/// `end_set` answers whether each was signalled. A pid the helper would refuse, or one [`gone`]
/// right before the prompt, is left out.
fn end_all_with(
    root: PathBuf,
    call: u64,
    procs: Vec<Key>,
    sig: i32,
    after: Duration,
    told: Poster<Signalled>,
    end_set: fn(&Ends) -> Result<Vec<bool>, Failure>,
) -> Option<std::thread::JoinHandle<()>> {
    let signal = Signal::of(sig)?;
    Some(std::thread::spawn(move || {
        std::thread::sleep(after);
        let mut seen = HashSet::new();
        let mut left = (procs.into_iter())
            .filter(|&(pid, _)| u32::try_from(pid).is_ok_and(|p| p > 1) && seen.insert(pid));
        let mut signalled = Vec::new();
        let mut failure = None;
        loop {
            let running = left.by_ref().filter(|&key| !gone(&root, key));
            let set: Vec<Key> = running.take(MAX_TARGETS).collect();
            if set.is_empty() {
                break;
            }
            let ends = Ends {
                signal,
                targets: (set.iter())
                    .map(|&(pid, start)| Target { pid: pid as u32, start })
                    .collect(),
            };
            match end_set(&ends) {
                Ok(each) => signalled
                    .extend(set.into_iter().zip(each).filter_map(|(key, s)| s.then_some(key))),
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
        told.post((call, signalled, failure));
    }))
}

/// A missing entry counts only while pid 1's shows, else `root` may hide processes.
fn gone(root: &Path, (pid, start): Key) -> bool {
    match procfs::read_stat(&root.join(pid.to_string()).join("stat")) {
        Ok(stat) => stat.is_some_and(|s| s.start != start),
        Err(e) => e.kind() == io::ErrorKind::NotFound && root.join("1").exists(),
    }
}

/// Once a reply fails, the rest are not read.
fn end_set(ends: &Ends) -> Result<Vec<bool>, Failure> {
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

fn failure(code: Option<i32>, e: io::Error) -> Failure {
    match code {
        Some(pkexec::DISMISSED) => Failure::Dismissed,
        Some(pkexec::FAILED) => Failure::NotAllowed,
        Some(1) if e.kind() == io::ErrorKind::UnexpectedEof => {
            Failure::NotRun("the helper could not confine itself (exit 1)".into())
        }
        Some(2) if e.kind() == io::ErrorKind::UnexpectedEof => Failure::NotRun(
            "the helper refused its command line (exit 2); an installed helper of another \
             version than Task Manager's does"
                .into(),
        ),
        _ => Failure::Other(format!("helper ended ({code:?}): {e}")),
    }
}

/// An unknown outcome (a helper of another version, a missing reply) counts as signalled, so End
/// Now still follows if the process outlives the wait.
fn outcome(
    ends: &Ends,
    came: Result<Vec<io::Result<Ended>>, Failure>,
) -> Result<Vec<bool>, Failure> {
    let pids: Vec<u32> = ends.targets.iter().map(|t| t.pid).collect();
    let replies = match came {
        Ok(replies) => replies,
        Err(Failure::Other(why)) => {
            log::warn!("End Process {pids:?}: {why}");
            return Ok(vec![true; pids.len()]);
        }
        Err(e) => {
            log::info!("End Process {pids:?}: {e:?}; the rest are left");
            return Err(e);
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
    Ok(told.collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::details::read::FdKind;
    use reprisebus::testbus::until;
    use std::os::unix::fs::symlink;

    fn asleep() -> Command {
        let mut cmd = Command::new("sleep");
        cmd.arg("600");
        cmd
    }

    /// A `/proc` holding `procs`, each with a stat and an empty `fd` folder.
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
            rollup: Some(Got::Denied),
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
        assert_eq!(got.io, Got::Value(Io { read_bytes: 4096, write_bytes: 8192 }));
        let split = proto::Memory { rss: 300, pss: 200, private: 120, shared: 15 };
        assert_eq!(got.rollup, Some(Got::Value(split)));
        let Got::Value(files) = &got.files else {
            panic!("the helper lists its files");
        };
        let kinds: Vec<(i32, FdKind)> = files.iter().map(|f| (f.fd, f.kind)).collect();
        assert_eq!(kinds, [(0, FdKind::Device), (3, FdKind::Socket)]);
        let mut reused = denied();
        fill((9, 78), &mut reused);
        assert_eq!(reused, denied(), "pid 9 is another process now");
        let mut own = Reading { exe: Got::Value("/usr/bin/foot".into()), ..Reading::default() };
        fill((9, 77), &mut own);
        assert_eq!(own.exe, Got::Value("/usr/bin/foot".into()), "what /proc gave stays");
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
        assert_eq!(r.exe(&mut None, (9, 77), "sshd", 1), None, "no helper");
        r.set_helper(Some(served(roots.path())));
        let link = r.link().unwrap();
        let slot = &mut *link.hold(false).unwrap();
        assert_eq!(r.exe(slot, (9, 77), "sshd", 1), Some(real.clone()));
        assert_eq!(r.exe(slot, (10, 80), "foot", 1), None, "the user reads its own");
        let other = roots.path().join("other");
        std::fs::write(&other, "").unwrap();
        let other = std::fs::canonicalize(other).unwrap();
        std::fs::remove_file(roots.path().join("9/exe")).unwrap();
        symlink(&other, roots.path().join("9/exe")).unwrap();
        assert_eq!(
            r.exe(slot, (9, 77), "sshd", 1),
            Some(real),
            "read once while it runs the same program"
        );
        assert_eq!(r.exe(slot, (9, 77), "sshd", 2), Some(other), "an exec reads it again");
        std::fs::remove_file(roots.path().join("9/exe")).unwrap();
        symlink("/usr/bin/sshd (deleted)", roots.path().join("9/exe")).unwrap();
        assert_eq!(r.exe(slot, (9, 77), "sshd", 3), None, "its file was deleted");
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
        assert_eq!(settled(&mut r, t2, &[555, 558], &procs).get(&558), Some(&(12, 90)));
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
        let reused = std::fs::read_to_string(&stat).unwrap().replace(" 77 ", " 78 ");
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

    fn settled(r: &mut Reader, now: Instant, unnamed: &[u64], procs: &[Key]) -> HashMap<u64, Key> {
        r.socket_owners(now, unnamed, procs);
        r.sockets.take_answer(true);
        r.socket_owners(now, unnamed, procs)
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
        assert_eq!(settled(&mut r, t0, &[555], &procs), HashMap::from([(555, (9, 77))]));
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
        assert_eq!(asked(), 2, "a slow list is not asked again after SOCKETS_EVERY");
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
            let ask = SocketAsk { took: Duration::from_millis(ms), ..SocketAsk::default() };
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
        let reused = std::fs::read_to_string(&stat).unwrap().replace(" 77 ", " 78 ");
        let h = served_with(roots.path(), move |asked| match asked {
            true => std::fs::write(&stat, &reused),
            false => Ok(()),
        });
        let mut r = Reader::new(ours.path());
        r.set_helper(Some(h));
        let mut got = Reading { exe: Got::Denied, ..Reading::default() };
        fill(&r.link().unwrap(), ours.path(), (9, 77), &mut got, None);
        assert_eq!(got.exe, Got::Denied, "pid 9 started again while it was read");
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
                let mut got = Reading { io: Got::Denied, ..Reading::default() };
                fill(&link, &root, (9, 77), &mut got, None);
                got.io
            })
        };
        until("the sheet asks", || link.hold(false).is_none());
        let t = Instant::now();
        r.set_helper(None);
        assert_eq!(sheet.join().unwrap(), Got::Denied);
        assert!(t.elapsed() < REPLY_WAIT, "turning the helper off ends the stuck ask");
        assert!(!r.take_lost(), "a helper turned off is not lost");
        let (h, theirs) = silent();
        drop(theirs);
        r.set_helper(Some(h));
        let mut got = Reading { io: Got::Denied, ..Reading::default() };
        fill(&r.link().unwrap(), ours.path(), (9, 77), &mut got, None);
        assert!(r.take_lost(), "a helper that failed on a sheet's ask is lost");
        assert!(r.link().is_none());
    }

    static ENDED: Mutex<Vec<Vec<u32>>> = Mutex::new(Vec::new());
    static ENDED_ROOT: Mutex<Option<PathBuf>> = Mutex::new(None);

    #[test]
    fn one_prompt_ends_up_to_sixteen_running_and_a_dismissed_one_leaves_the_rest_unsignalled() {
        let (told, reports) = Poster::channel(repriseapp::waker());
        let mut procs: Vec<Key> = (100..140).map(|pid| (pid, 7)).collect();
        procs.insert(3, (1, 10));
        procs.insert(5, (101, 8));
        let running =
            (100..140).filter(|&pid| pid != 105).map(|pid| (pid, if pid == 104 { 9 } else { 7 }));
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
            match pids.contains(&130) {
                true => Err(Failure::Dismissed),
                false => Ok(pids.iter().map(|p| p % 2 == 0).collect()),
            }
        };
        let (at, now) = (root.path().to_owned(), Duration::ZERO);
        let thread = end_all_with(at, 3, procs.clone(), libc::SIGTERM, now, told, end_set);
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
        let reports: Vec<Signalled> = reports.try_iter().collect();
        let even: Vec<Key> =
            (sets[0].iter().filter(|p| *p % 2 == 0)).map(|&p| (p as i32, 7)).collect();
        let left = Some(Failure::Dismissed);
        assert_eq!(reports, [(3, even, left)], "nothing of the dismissed prompt's set or after it");
    }

    #[test]
    fn a_process_that_ends_within_the_wait_is_not_asked_about() {
        let (told, reports) = Poster::channel(repriseapp::waker());
        let root = proc_dirs(&[(1, 1), (300, 400)]);
        let stat = root.path().join("300/stat");
        std::fs::remove_file(&stat).unwrap();
        reprisebus::testbus::mkfifo(&stat);
        let (at, after) = (root.path().to_owned(), Duration::from_millis(50));
        let begun = Instant::now();
        let thread = end_all_with(at, 0, vec![(300, 400)], libc::SIGTERM, after, told, |e| {
            panic!("a password is asked for {e:?}")
        });
        let other = std::fs::read(proc_dirs(&[(300, 401)]).path().join("300/stat")).unwrap();
        // Waits until the thread reads it.
        std::fs::write(&stat, other).unwrap();
        assert!(begun.elapsed() >= after, "looked at only after the wait");
        thread.unwrap().join().unwrap();
        assert_eq!(reports.try_iter().collect::<Vec<_>>(), [(0, Vec::new(), None)]);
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
            Ok(vec![true, false, true]),
            "each target by its own reply, one that did not come as signalled"
        );
        assert_eq!(
            exited(0, other()),
            Ok(vec![true; 3]),
            "a helper of another version signals before Task Manager reads its greeting"
        );
        assert_eq!(
            exited(1, other()),
            Ok(vec![true; 3]),
            "and fails writing its reply once Task Manager let go"
        );
        for code in [1, 2] {
            assert!(
                matches!(exited(code, unsaid()), Err(Failure::NotRun(_))),
                "a helper that exits {code} without greeting signalled nothing"
            );
        }
        assert_eq!(exited(127, unsaid()), Err(Failure::NotAllowed));
        assert_eq!(exited(126, unsaid()), Err(Failure::Dismissed));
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
        assert_eq!(r.io(&mut None, 9), None, "no helper, no root's process");
        r.set_helper(Some(served(roots.path())));
        let link = r.link().unwrap();
        let slot = &mut *link.hold(false).unwrap();
        assert_eq!(r.io(slot, 5), Some(Io { read_bytes: 1, write_bytes: 2 }));
        let root = Some(Io { read_bytes: 4096, write_bytes: 8192 });
        assert_eq!(r.io(slot, 9), root);
        assert!(!r.take_lost());
        let (ours_end, theirs) = UnixStream::pair().unwrap();
        let mut hello = theirs.try_clone().unwrap();
        hello.write_all(&GREETING).unwrap();
        drop((hello, theirs));
        r.set_helper(Some(Helper::over(ours_end).unwrap()));
        let link = r.link().unwrap();
        assert_eq!(r.io(&mut link.hold(false).unwrap(), 9), None);
        assert!(r.take_lost(), "a helper that went away is reported once");
        assert!(!r.take_lost());
    }

    #[test]
    fn a_helper_that_stops_answering_is_let_go_and_reaped_without_waiting_on_it() {
        let empty = tempfile::tempdir().unwrap();
        let greeted = served(empty.path());
        assert_eq!(greeted.conn.read_timeout().unwrap(), Some(REPLY_WAIT));
        assert_eq!(greeted.conn.write_timeout().unwrap(), Some(REPLY_WAIT));
        let (conn, child) = launch(asleep()).unwrap();
        let proc = PathBuf::from(format!("/proc/{}", child.id()));
        conn.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        let h = Helper { conn, child: Some(child) };
        let mut r = Reader::new(empty.path());
        r.set_helper(Some(h));
        let link = r.link().unwrap();
        let t = Instant::now();
        assert_eq!(r.io(&mut link.hold(false).unwrap(), 9), None);
        assert!(t.elapsed() < STOP_WAIT / 2, "{:?}", t.elapsed());
        assert!(r.take_lost(), "a silent helper counts as lost");
        assert!(link.hold(false).unwrap().is_none());
        until("it is killed and reaped", || !proc.exists());
    }

    #[test]
    fn no_other_process_can_reopen_the_helpers_socket_and_a_stop_ends_its_input() {
        let (conn, mut child) = launch(Command::new("cat")).unwrap();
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
            let e =
                (std::fs::OpenOptions::new().read(!write).write(write)).open(&ours).unwrap_err();
            assert_eq!(e.raw_os_error(), Some(libc::ENXIO), "write {write}");
        }
        for fd in [0, 1] {
            let t = std::fs::read_link(format!("/proc/{}/fd/{fd}", child.id())).unwrap();
            assert!(t.to_string_lossy().starts_with("socket:["), "fd {fd}: {t:?}");
        }
        (&conn).write_all(b"ping").unwrap();
        let mut back = [0; 4];
        (&conn).read_exact(&mut back).unwrap();
        assert_eq!(&back, b"ping");
        conn.shutdown(std::net::Shutdown::Write).unwrap();
        assert!(exits_within(&child, reprisebus::testbus::CEILING));
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn a_helper_that_does_not_exit_never_holds_up_its_stop() {
        let (conn, child) = launch(asleep()).unwrap();
        let proc = PathBuf::from(format!("/proc/{}", child.id()));
        let mut h = Helper { conn, child: Some(child) };
        let t = Instant::now();
        h.stop(Duration::from_millis(100));
        assert!(t.elapsed() < reprisebus::testbus::CEILING / 2, "{:?}", t.elapsed());
        drop(h);
        until("it is killed and reaped", || !proc.exists());
    }
}
