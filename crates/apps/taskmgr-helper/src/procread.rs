//! What the helper reads from `/proc`: the files it opens are [`IO`] and [`MEMORY`], the links
//! it reads are [`EXE`], [`CWD`] and the entries of [`FD`], and of each file it keeps only the
//! fields [`proto::Io`] and [`proto::Memory`] name. Nothing else under `/proc/<pid>` is touched,
//! so no environment, memory, command output or file contents can reach a reply.

use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::proto::{
    Facts, FactsReply, Fields, Io, MAX_FILES, MAX_PATH, MAX_SOCKETS, Memory, Open, SocketOwner,
};

pub const IO: &str = "io";
pub const MEMORY: &str = "smaps_rollup";
pub const EXE: &str = "exe";
pub const CWD: &str = "cwd";
pub const FD: &str = "fd";

/// More than `io` or `smaps_rollup` ever hold.
const MAX_FILE: u64 = 64 << 10;

fn dir(root: &Path, pid: u32) -> PathBuf {
    root.join(pid.to_string())
}

/// A file's text, up to [`MAX_FILE`] bytes.
pub(crate) fn small_file(path: &Path) -> Option<String> {
    let mut s = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_FILE)
        .read_to_string(&mut s)
        .ok()?;
    Some(s)
}

fn link(path: &Path) -> Option<Vec<u8>> {
    let target = std::fs::read_link(path).ok()?;
    let bytes = target.as_os_str().as_bytes();
    (bytes.len() <= MAX_PATH).then(|| bytes.to_vec())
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

    /// The open descriptors and their links' targets, up to [`MAX_FILES`].
    fn files(&self) -> Option<Vec<Open>> {
        self.note(FD);
        let mut open: Vec<Open> = std::fs::read_dir(self.path.join(FD))
            .ok()?
            .filter_map(|e| {
                let fd: u32 = e.ok()?.file_name().to_str()?.parse().ok()?;
                let target = self.link(&format!("{FD}/{fd}"))?;
                Some(Open { fd, target })
            })
            .take(MAX_FILES)
            .collect();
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
        exe: (fields.has(Fields::EXE)).then(|| d.link(EXE)).flatten(),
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

/// Every process's sockets under `root`, up to [`MAX_SOCKETS`].
pub fn sockets(root: &Path) -> Vec<SocketOwner> {
    let Ok(procs) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let pids = procs.filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok());
    let mut owners = Vec::new();
    for pid in pids {
        let Ok(fds) = std::fs::read_dir(dir(root, pid).join(FD)) else {
            continue;
        };
        for e in fds.flatten() {
            let Some(inode) = link(&e.path()).and_then(|t| socket_inode(&t)) else {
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
        symlink("/usr/bin/sshd", d.join("exe")).unwrap();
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
        assert_eq!(f.exe.as_deref(), Some(&b"/usr/bin/sshd"[..]));
        assert_eq!(f.cwd.as_deref(), Some(&b"/var/lib/sshd"[..]));
        let fds: Vec<(u32, &[u8])> = (f.files.iter().flatten())
            .map(|o| (o.fd, &o.target[..]))
            .collect();
        assert_eq!(
            fds,
            [
                (0, &b"/dev/null"[..]),
                (3, b"socket:[777]"),
                (4, b"pipe:[778]")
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
}
