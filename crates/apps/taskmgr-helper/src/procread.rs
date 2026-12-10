//! What the helper reads from `/proc`: the files it opens are [`IO`] and [`MEMORY`], the links
//! it reads are [`EXE`] (with the device and inode of the file it leads to), [`CWD`] and the
//! entries of [`FD`] (with the type of what a path among them leads to), and of each file it
//! keeps only the fields [`proto::Io`] and [`proto::Memory`] name. Nothing else under
//! `/proc/<pid>` is touched, so no environment, memory, command output or file contents can reach
//! a reply.

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::proto::{
    Exe, Facts, FactsReply, Fields, Io, MAX_FILES, MAX_PATH, MAX_SOCKETS, Memory, Open, SocketOwner,
};

pub const IO: &str = "io";
pub const MEMORY: &str = "smaps_rollup";
pub const EXE: &str = "exe";
pub const CWD: &str = "cwd";
pub const FD: &str = "fd";

/// More than `io` or `smaps_rollup` ever hold.
const MAX_FILE: u64 = 64 << 10;

/// What reading a link costs a bounded walk, in path components: the kernel builds a target one
/// component at a time, and the read itself (with the `fd` entry listed) weighs about this many.
const LINK: usize = 64;
/// The most components in a target the kernel returns, which fits PATH_MAX.
const DEEPEST: usize = libc::PATH_MAX as usize / 2;

/// The most one process's open files may cost to read ([`cost`]): [`MAX_FILES`] links of up to
/// [`LINK`] components.
const FILES_WORK: usize = 2 * LINK * MAX_FILES;

/// How long a socket list, or a process's open files, reads before it stops, whatever work is
/// left: half [`crate::serve::REQUEST_LIMIT`]. The work charge does not price everything the
/// kernel does, such as stepping through an `fd` table of many empty slots.
pub const READ_TIME: Duration = crate::serve::REQUEST_LIMIT.checked_div(2).unwrap();

/// A check of whether [`READ_TIME`] has passed since it was made.
fn timer() -> impl FnMut() -> bool {
    let until = Instant::now() + READ_TIME;
    move || Instant::now() >= until
}

fn dir(root: &Path, pid: u32) -> PathBuf {
    root.join(pid.to_string())
}

/// A file's text, up to [`MAX_FILE`] bytes. A process names itself in raw bytes, so a byte
/// outside UTF-8 reads as U+FFFD.
pub(crate) fn small_file(path: &Path) -> Option<String> {
    let mut b = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_FILE)
        .read_to_end(&mut b)
        .ok()?;
    Some(String::from_utf8_lossy(&b).into_owned())
}

fn link(path: &Path) -> Option<Vec<u8>> {
    costed_link(path).0
}

/// A link's target in one read. `std::fs::read_link` reads a long target again into a larger
/// buffer, and the kernel builds the whole target for each read. A target that fills the buffer
/// may be cut short, so it fails as ENAMETOOLONG.
fn read_link(path: &Path) -> io::Result<Vec<u8>> {
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut buf = [0u8; libc::PATH_MAX as usize];
    // SAFETY: readlink takes a nul-terminated path and writes at most `buf.len()` bytes to `buf`.
    let n = unsafe { libc::readlink(path.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
    let n = usize::try_from(n).map_err(|_| io::Error::last_os_error())?;
    if n == buf.len() {
        return Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
    }
    Ok(buf[..n].to_vec())
}

/// What a link read costs a bounded walk: [`LINK`], and a component per `/` of the target. A read
/// that fails is charged [`LINK`], except one whose target outgrew PATH_MAX, which the kernel
/// built as far as [`DEEPEST`] components.
fn cost(read: &io::Result<Vec<u8>>) -> usize {
    match read {
        Ok(t) => LINK + t.iter().filter(|&&b| b == b'/').count(),
        Err(e) if e.raw_os_error() == Some(libc::ENAMETOOLONG) => LINK + DEEPEST,
        Err(_) => LINK,
    }
}

/// [`link`], and what reading it cost.
fn costed_link(path: &Path) -> (Option<Vec<u8>>, usize) {
    let read = read_link(path);
    let cost = cost(&read);
    (read.ok().filter(|t| t.len() <= MAX_PATH), cost)
}

/// `statx` of `path` under `dir` (the working directory for `AT_FDCWD`) with `flags`, from the
/// kernel's cache, so a stopped network or FUSE mount is never asked; None unless it gave `mask`.
fn statx_cached(dir: i32, path: &std::ffi::CStr, flags: i32, mask: u32) -> Option<libc::statx> {
    // SAFETY: an all-zero statx is a valid value for statx to fill.
    let mut st: libc::statx = unsafe { std::mem::zeroed() };
    // SAFETY: statx takes a directory fd, a nul-terminated path and a statx to fill.
    let r = unsafe {
        libc::statx(
            dir,
            path.as_ptr(),
            flags | libc::AT_STATX_DONT_SYNC,
            mask,
            &mut st,
        )
    };
    (r == 0 && st.stx_mask & mask == mask).then_some(st)
}

/// The `S_IFMT` bits of what link `path` leads to ([`statx_cached`]); 0 where it does not say.
fn file_type(path: &Path) -> u32 {
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return 0;
    };
    statx_cached(libc::AT_FDCWD, &path, 0, libc::STATX_TYPE)
        .map_or(0, |st| u32::from(st.stx_mode) & libc::S_IFMT)
}

#[cfg(test)]
thread_local! {
    /// The names under `/proc/<pid>` that [`Pinned`] read on this thread.
    static READ: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A process's directory held open. Its files are read through `/proc/self/fd/<fd>`, which
/// stays on the process the directory was opened for, so a pid reused mid-read reads nothing.
struct Pinned {
    dir: File,
    path: PathBuf,
}

impl Pinned {
    fn open(root: &Path, pid: u32) -> Option<Pinned> {
        let dir = File::open(dir(root, pid)).ok()?;
        dir.metadata().ok()?.is_dir().then_some(())?;
        let path = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
        Some(Pinned { dir, path })
    }

    fn note(&self, _name: &str) {
        #[cfg(test)]
        READ.with(|r| r.borrow_mut().push(_name.to_owned()));
    }

    fn file(&self, name: &str) -> Option<String> {
        self.note(name);
        small_file(&self.path.join(name))
    }

    fn link(&self, name: &str) -> Option<Vec<u8>> {
        self.note(name);
        link(&self.path.join(name))
    }

    /// The program file: the file [`EXE`] leads to, opened as a path only (no file is opened,
    /// though a network file system may revalidate its attributes), its name read from that
    /// descriptor's link and its device and inode from the descriptor ([`statx_cached`]), so all
    /// three are of the one file though the process execs meanwhile. None for a target that is no
    /// absolute path.
    fn exe(&self) -> Option<Exe> {
        self.note(EXE);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH)
            .open(self.path.join(EXE))
            .ok()?;
        let path = link(Path::new(&format!("/proc/self/fd/{}", file.as_raw_fd())))?;
        if path.first() != Some(&b'/') {
            return None;
        }
        let st = statx_cached(file.as_raw_fd(), c"", libc::AT_EMPTY_PATH, libc::STATX_INO)?;
        Some(Exe {
            path,
            dev: libc::makedev(st.stx_dev_major, st.stx_dev_minor),
            ino: st.stx_ino,
        })
    }

    /// The type of what link `name` leads to ([`file_type`]).
    fn file_type(&self, name: &str) -> u32 {
        self.note(name);
        file_type(&self.path.join(name))
    }

    /// The open descriptors and their links' targets, up to [`MAX_FILES`] of them,
    /// [`FILES_WORK`] of reading and [`READ_TIME`].
    fn files(&self) -> Option<Vec<Open>> {
        self.files_within(FILES_WORK, timer())
    }

    /// [`Self::files`] reading links until they cost `budget` ([`cost`]) or `late` says the
    /// time is up.
    fn files_within(&self, budget: usize, mut late: impl FnMut() -> bool) -> Option<Vec<Open>> {
        self.note(FD);
        let mut work = 0;
        let mut open = Vec::new();
        for e in std::fs::read_dir(self.path.join(FD)).ok()?.flatten() {
            if work >= budget || open.len() == MAX_FILES || late() {
                break;
            }
            let Some(fd) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            let name = format!("{FD}/{fd}");
            self.note(&name);
            let (target, spent) = costed_link(&self.path.join(&name));
            work += spent;
            let Some(target) = target else { continue };
            let file_type = match target.first() {
                Some(b'/') => self.file_type(&name),
                _ => 0,
            };
            open.push(Open {
                fd,
                target,
                file_type,
            });
        }
        open.sort_by_key(|o| o.fd);
        Some(open)
    }

    /// Whether `/proc/<pid>` is still the directory held: not gone, nor another process's.
    fn still(&self, root: &Path, pid: u32) -> bool {
        let (Ok(held), Ok(now)) = (self.dir.metadata(), std::fs::metadata(dir(root, pid))) else {
            return false;
        };
        (held.dev(), held.ino()) == (now.dev(), now.ino())
    }
}

/// `key: value` lines, the value's first word as a number.
fn values<'a>(text: &'a str) -> impl Iterator<Item = (&'a str, u64)> + 'a {
    text.lines().filter_map(|l| {
        let (k, v) = l.split_once(':')?;
        Some((k, v.split_whitespace().next()?.parse().ok()?))
    })
}

pub fn parse_io(text: &str) -> Option<Io> {
    let mut io = Io::default();
    let mut seen = 0;
    for (k, v) in values(text) {
        let slot = match k {
            "rchar" => &mut io.rchar,
            "wchar" => &mut io.wchar,
            "syscr" => &mut io.syscr,
            "syscw" => &mut io.syscw,
            "read_bytes" => &mut io.read_bytes,
            "write_bytes" => &mut io.write_bytes,
            "cancelled_write_bytes" => &mut io.cancelled_write_bytes,
            _ => continue,
        };
        *slot = v;
        seen += 1;
    }
    (seen > 0).then_some(io)
}

/// `smaps_rollup`'s sizes; None for a kernel thread, whose file holds no lines.
pub fn parse_memory(text: &str) -> Option<Memory> {
    let mut m = Memory::default();
    let mut seen = 0;
    for (k, v) in values(text) {
        let slot = match k {
            "Rss" => &mut m.rss,
            "Pss" => &mut m.pss,
            "Pss_Anon" => &mut m.pss_anon,
            "Pss_File" => &mut m.pss_file,
            "Pss_Shmem" => &mut m.pss_shmem,
            "Shared_Clean" => &mut m.shared_clean,
            "Shared_Dirty" => &mut m.shared_dirty,
            "Private_Clean" => &mut m.private_clean,
            "Private_Dirty" => &mut m.private_dirty,
            "Swap" => &mut m.swap,
            "SwapPss" => &mut m.swap_pss,
            _ => continue,
        };
        *slot = v;
        seen += 1;
    }
    (seen > 0).then_some(m)
}

pub fn facts(root: &Path, pid: u32, fields: Fields) -> FactsReply {
    let Some(d) = Pinned::open(root, pid) else {
        return FactsReply::Gone;
    };
    let reply = Facts {
        io: (fields.has(Fields::IO))
            .then(|| parse_io(&d.file(IO)?))
            .flatten(),
        memory: (fields.has(Fields::MEMORY))
            .then(|| parse_memory(&d.file(MEMORY)?))
            .flatten(),
        exe: (fields.has(Fields::EXE)).then(|| d.exe()).flatten(),
        cwd: (fields.has(Fields::CWD)).then(|| d.link(CWD)).flatten(),
        files: (fields.has(Fields::FILES)).then(|| d.files()).flatten(),
    };
    if !d.still(root, pid) {
        return FactsReply::Gone;
    }
    FactsReply::Found(Box::new(reply))
}

/// The inode of a `socket:[N]` link target.
pub fn socket_inode(target: &[u8]) -> Option<u64> {
    let n = target.strip_prefix(b"socket:[")?.strip_suffix(b"]")?;
    std::str::from_utf8(n).ok()?.parse().ok()
}

/// The most one socket list spends reading one process's links ([`cost`]).
pub const PROCESS_WORK: usize = LINK << 16;
/// The most one socket list spends in all, a process's descriptor count and its `fd` folder
/// costing [`LINK`] each. [`READ_TIME`] bounds how long it takes.
pub const ALL_WORK: usize = LINK << 18;

/// Every process's sockets under `root`, up to [`MAX_SOCKETS`], [`PROCESS_WORK`],
/// [`ALL_WORK`] and [`READ_TIME`].
pub fn sockets(root: &Path) -> Vec<SocketOwner> {
    sockets_within(root, PROCESS_WORK, ALL_WORK, fd_count, timer())
}

/// The descriptors an `fd` folder holds, which its `stat` gives as its size since Linux 6.2;
/// 0 before.
fn fd_count(fd: &Path) -> u64 {
    std::fs::metadata(fd).map_or(0, |m| m.size())
}

/// [`sockets`] spending at most `per_process` in a process and `all` in all, until `late` says
/// the time is up, processes whose `fd` folder holds the fewest descriptors (`count`) first, then
/// lowest pids: a process holding millions of them is cut, rather than running the request into
/// its watchdog or hiding every process after it.
fn sockets_within(
    root: &Path,
    per_process: usize,
    all: usize,
    count: impl Fn(&Path) -> u64,
    mut late: impl FnMut() -> bool,
) -> Vec<SocketOwner> {
    let Ok(procs) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut work = 0;
    let mut pids: Vec<(u64, u32)> = Vec::new();
    for pid in procs.filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok()) {
        if work >= all || late() {
            break;
        }
        work += LINK;
        pids.push((count(&dir(root, pid).join(FD)), pid));
    }
    pids.sort_unstable();
    let mut owners = Vec::new();
    for (_, pid) in pids {
        if work >= all || late() {
            break;
        }
        work += LINK;
        let Ok(fds) = std::fs::read_dir(dir(root, pid).join(FD)) else {
            continue;
        };
        let mut spent = 0;
        for e in fds.flatten() {
            if spent >= per_process || work >= all || late() {
                break;
            }
            let (target, cost) = costed_link(&e.path());
            spent += cost;
            work += cost;
            let Some(inode) = target.and_then(|t| socket_inode(&t)) else {
                continue;
            };
            if owners.len() == MAX_SOCKETS {
                return owners;
            }
            owners.push(SocketOwner { inode, pid });
        }
    }
    owners
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const SECRET: &str = "hunter2-secret";

    /// A process 42 whose every file under its directory, allowed or not, holds [`SECRET`]
    /// beside the fields the helper reads.
    fn root() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let d = root.path().join("42");
        std::fs::create_dir_all(d.join("fd")).unwrap();
        std::fs::write(
            d.join("io"),
            format!("rchar: 10\nwchar: 20\nread_bytes: 4096\nwrite_bytes: 8192\n{SECRET}: 1\n"),
        )
        .unwrap();
        std::fs::write(
            d.join("smaps_rollup"),
            format!(
                "55d0-7ffd ---p 00000000 00:00 0 [rollup]\nRss: 2048 kB\nPss: 1024 kB\n\
                 Pss_Anon: 512 kB\nSwap: 64 kB\n{SECRET}: 9 kB\n"
            ),
        )
        .unwrap();
        for name in ["environ", "mem", "cmdline", "maps", "stack", "auxv"] {
            std::fs::write(d.join(name), SECRET).unwrap();
        }
        std::fs::write(root.path().join("sshd"), SECRET).unwrap();
        symlink(root.path().join("sshd"), d.join("exe")).unwrap();
        symlink("/var/lib/sshd", d.join("cwd")).unwrap();
        symlink("/dev/null", d.join("fd/0")).unwrap();
        symlink("socket:[777]", d.join("fd/3")).unwrap();
        symlink("pipe:[778]", d.join("fd/4")).unwrap();
        std::fs::write(d.join("fd/not-a-number"), SECRET).unwrap();
        root
    }

    #[test]
    fn facts_carry_only_the_allowed_fields_and_never_a_files_contents() {
        let root = root();
        READ.with(|r| r.borrow_mut().clear());
        let FactsReply::Found(f) = facts(root.path(), 42, Fields::ALL) else {
            panic!("process 42 is there");
        };
        let read = READ.with(|r| r.take());
        assert_eq!(
            read.iter().filter(|n| *n == "fd/0").count(),
            2,
            "fd 0's link and its file's type are both read through the folder held"
        );
        let fd_entry = |n: &str| {
            n.strip_prefix("fd/")
                .is_some_and(|fd| fd.parse::<u32>().is_ok())
        };
        assert!(
            (read.iter()).all(|n| [IO, MEMORY, EXE, CWD, FD].contains(&n.as_str()) || fd_entry(n)),
            "only io, smaps_rollup, exe, cwd and the fd links are read: {read:?}"
        );
        assert_eq!(
            f.io,
            Some(Io {
                rchar: 10,
                wchar: 20,
                read_bytes: 4096,
                write_bytes: 8192,
                ..Io::default()
            })
        );
        let m = f.memory.unwrap();
        assert_eq!((m.rss, m.pss, m.pss_anon, m.swap), (2048, 1024, 512, 64));
        let program = std::fs::canonicalize(root.path().join("sshd")).unwrap();
        let meta = std::fs::metadata(&program).unwrap();
        let exe = f.exe.as_ref().unwrap();
        assert_eq!(exe.path, program.as_os_str().as_bytes());
        assert_eq!(
            (exe.dev, exe.ino),
            (meta.dev(), meta.ino()),
            "the file's own"
        );
        assert_eq!(f.cwd.as_deref(), Some(&b"/var/lib/sshd"[..]));
        let fds: Vec<(u32, &[u8], u32)> = (f.files.iter().flatten())
            .map(|o| (o.fd, &o.target[..], o.file_type))
            .collect();
        assert_eq!(
            fds,
            [
                (0, &b"/dev/null"[..], libc::S_IFCHR),
                (3, b"socket:[777]", 0),
                (4, b"pipe:[778]", 0)
            ]
        );
        let wire = FactsReply::Found(f).encode();
        assert!(
            !wire.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()),
            "no byte of a file's other contents reaches the reply"
        );
    }

    #[test]
    fn a_pid_reused_while_its_facts_are_read_is_gone() {
        let root = root();
        let d = Pinned::open(root.path(), 42).unwrap();
        assert!(d.still(root.path(), 42));
        std::fs::rename(root.path().join("42"), root.path().join("old")).unwrap();
        std::fs::create_dir(root.path().join("42")).unwrap();
        assert!(!d.still(root.path(), 42), "another directory at the pid");
        assert!(d.file(IO).is_some(), "reads stay on the directory held");
    }

    #[test]
    fn facts_hold_only_the_fields_asked_and_a_missing_process_is_gone() {
        let root = root();
        let FactsReply::Found(f) = facts(root.path(), 42, Fields::IO) else {
            panic!("process 42 is there");
        };
        assert!(f.io.is_some());
        assert_eq!((f.memory, f.exe, f.cwd, f.files), (None, None, None, None));
        assert_eq!(facts(root.path(), 43, Fields::ALL), FactsReply::Gone);
    }

    #[test]
    fn a_kernel_threads_empty_files_give_no_io_memory_or_links() {
        let root = tempfile::tempdir().unwrap();
        let d = root.path().join("2");
        std::fs::create_dir_all(d.join("fd")).unwrap();
        std::fs::write(d.join("io"), "").unwrap();
        std::fs::write(d.join("smaps_rollup"), "").unwrap();
        assert_eq!(
            facts(root.path(), 2, Fields::ALL),
            FactsReply::Found(Box::new(Facts {
                files: Some(Vec::new()),
                ..Facts::default()
            }))
        );
    }

    #[test]
    fn the_socket_list_names_each_sockets_process() {
        let root = root();
        let d = root.path().join("7");
        std::fs::create_dir_all(d.join("fd")).unwrap();
        symlink("socket:[900]", d.join("fd/5")).unwrap();
        std::fs::create_dir(root.path().join("self")).unwrap();
        let mut got = sockets(root.path());
        got.sort_by_key(|o| o.inode);
        assert_eq!(
            got,
            [
                SocketOwner {
                    inode: 777,
                    pid: 42
                },
                SocketOwner { inode: 900, pid: 7 }
            ]
        );
        assert_eq!(socket_inode(b"socket:[12]"), Some(12));
        for t in [&b"pipe:[12]"[..], b"socket:[x]", b"/run/socket:[1]"] {
            assert_eq!(socket_inode(t), None);
        }
    }

    /// The `fd` count a kernel since Linux 6.2 gives as the folder's size.
    fn entries(fd: &Path) -> u64 {
        std::fs::read_dir(fd).map_or(0, |d| d.count() as u64)
    }

    /// A clock whose time is up from its check after the `n`th on.
    fn after(n: usize) -> impl FnMut() -> bool {
        let mut checks = 0;
        move || {
            checks += 1;
            checks > n
        }
    }

    /// Process 10 holding six sockets and process 20 two.
    fn six_and_two() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for (pid, n) in [(10, 6), (20, 2)] {
            let fd = root.path().join(format!("{pid}/fd"));
            std::fs::create_dir_all(&fd).unwrap();
            for i in 0..n {
                symlink(
                    format!("socket:[{}]", pid * 100 + i),
                    fd.join(i.to_string()),
                )
                .unwrap();
            }
        }
        root
    }

    /// How many sockets of processes 10 and 20 `got` names.
    fn of_10_and_20(got: &[SocketOwner]) -> (usize, usize) {
        let of = |pid| got.iter().filter(|o| o.pid == pid).count();
        (of(10), of(20))
    }

    #[test]
    fn the_socket_list_reads_the_fewest_descriptors_first_and_stops_at_its_work() {
        let root = six_and_two();
        let count = |per_process: usize, all: usize, sizes: fn(&Path) -> u64| {
            let got = sockets_within(root.path(), per_process * LINK, all * LINK, sizes, || false);
            of_10_and_20(&got)
        };
        assert_eq!(count(100, 100, entries), (6, 2));
        assert_eq!(count(4, 100, entries), (4, 2), "four links a process");
        assert_eq!(
            count(100, 7, entries),
            (1, 2),
            "seven links' worth: two counts, process 20's folder and two links, then process 10's \
             folder and a link"
        );
        assert_eq!(
            count(100, 7, |_| 0),
            (4, 0),
            "with no counts, lowest pids first"
        );
        assert_eq!(
            count(100, 2, entries),
            (0, 0),
            "each process's count costs a read, so a crowd of processes ends the walk early"
        );
    }

    #[test]
    fn the_socket_list_stops_once_its_time_is_up_whatever_work_is_left() {
        let root = six_and_two();
        let count = |checks| {
            let got = sockets_within(root.path(), PROCESS_WORK, ALL_WORK, entries, after(checks));
            of_10_and_20(&got)
        };
        assert_eq!(count(usize::MAX), (6, 2));
        assert_eq!(count(2), (0, 0), "up after the two counts");
        assert_eq!(
            count(5),
            (0, 2),
            "up after the two counts, process 20's folder and its two links"
        );
        assert_eq!(
            count(7),
            (1, 2),
            "then process 10's folder and one of its links"
        );
        assert!(!timer()(), "a timer just made has time left");
    }

    #[test]
    fn a_link_costs_the_socket_list_by_its_components_and_a_failed_one_by_why() {
        let wide = format!("/{}", format!("{}/", "x".repeat(250)).repeat(15));
        assert_eq!(
            cost(&Ok(wide.into_bytes())),
            LINK + 16,
            "long names cost nothing more"
        );
        assert_eq!(cost(&Ok(b"socket:[12]".to_vec())), LINK);
        let failed = |errno| cost(&Err(io::Error::from_raw_os_error(errno)));
        assert_eq!(failed(libc::ENOENT), LINK);
        assert_eq!(
            failed(libc::ENAMETOOLONG),
            LINK + 2048,
            "the kernel built DEEPEST components"
        );

        let root = tempfile::tempdir().unwrap();
        let fd = |pid: u32| root.path().join(format!("{pid}/fd"));
        for pid in [10, 20] {
            std::fs::create_dir_all(fd(pid)).unwrap();
        }
        symlink("socket:[2000]", fd(20).join("0")).unwrap();
        let deep = format!("/{}", "d/".repeat(1999));
        symlink(&deep, fd(10).join("0")).unwrap();
        assert_eq!(cost(&read_link(&fd(10).join("0"))), LINK + 2000);
        let reaches_20 = |all| !sockets_within(root.path(), all, all, |_| 0, || false).is_empty();
        assert!(
            !reaches_20(5 * LINK + 2000),
            "two counts, process 10's folder and its deep link, then process 20's folder"
        );
        assert!(reaches_20(5 * LINK + 2001));
        std::fs::remove_file(fd(10).join("0")).unwrap();
        std::fs::write(fd(10).join("0"), SECRET).unwrap();
        assert!(
            !reaches_20(5 * LINK),
            "a link that fails to read costs one read"
        );
        assert!(reaches_20(5 * LINK + 1));
    }

    #[test]
    fn deep_links_buy_no_more_than_the_bounds_allow() {
        let deepest = LINK + DEEPEST;
        assert_eq!(ALL_WORK / LINK, 262_144, "shallow links in one socket list");
        assert_eq!(
            ALL_WORK.div_ceil(deepest),
            7_944,
            "deep links in one socket list"
        );
        assert_eq!(
            PROCESS_WORK.div_ceil(deepest),
            1_986,
            "deep links in one process"
        );
        assert_eq!(
            FILES_WORK.div_ceil(deepest),
            249,
            "deep links in a sheet's open files"
        );
        assert_eq!(
            FILES_WORK / (LINK + LINK),
            MAX_FILES,
            "every open file a sheet shows, to a depth of 64"
        );
    }

    #[test]
    fn a_processs_open_files_stop_at_their_work() {
        let root = root();
        let fd = root.path().join("42/fd");
        std::fs::remove_dir_all(&fd).unwrap();
        std::fs::create_dir(&fd).unwrap();
        let deep = format!("/{}", "d/".repeat(1999));
        for i in 0..3 {
            symlink(&deep, fd.join(i.to_string())).unwrap();
        }
        let d = Pinned::open(root.path(), 42).unwrap();
        assert_eq!(
            d.files_within(2 * (LINK + 2000), || false).unwrap().len(),
            2,
            "read while under the budget"
        );
        assert_eq!(d.files_within(FILES_WORK, || false).unwrap().len(), 3);
        assert_eq!(
            d.files_within(FILES_WORK, after(2)).unwrap().len(),
            2,
            "read until the time is up"
        );
        for i in 0..3 {
            std::fs::remove_file(fd.join(i.to_string())).unwrap();
            std::fs::write(fd.join(i.to_string()), SECRET).unwrap();
        }
        READ.with(|r| r.borrow_mut().clear());
        assert_eq!(d.files_within(2 * LINK, || false), Some(Vec::new()));
        let tried = READ
            .with(|r| r.take())
            .iter()
            .filter(|n| n.starts_with("fd/"))
            .count();
        assert_eq!(tried, 2, "a failed read counts as one read");
    }

    #[test]
    fn a_program_link_that_leads_to_no_file_is_left_out() {
        let root = root();
        std::fs::remove_file(root.path().join("42/exe")).unwrap();
        symlink("--select", root.path().join("42/exe")).unwrap();
        let FactsReply::Found(f) = facts(root.path(), 42, Fields::EXE) else {
            panic!("process 42 is there");
        };
        assert_eq!(f.exe, None);
    }
}
