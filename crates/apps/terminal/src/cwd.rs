//! Where a tab's shell is and what runs in its foreground, from `/proc`.

use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::escapes;
use crate::newtab::Runs;
use crate::tab::is_shell;
use reprisefs::program::held_waits;

pub fn cwd_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// Field `n` of `/proc/PID/stat` after the name, which may hold spaces.
fn stat(pid: u32, n: usize) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    let field: i64 = rest.split_whitespace().nth(n)?.parse().ok()?;
    u32::try_from(field).ok().filter(|&v| v > 0)
}

fn parent(pid: u32) -> Option<u32> {
    stat(pid, 1)
}

/// None on a kernel built without the list, too.
fn child(pid: u32) -> Option<u32> {
    let children = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).ok()?;
    children.split_whitespace().next()?.parse().ok()
}

/// The process group in the foreground of `pid`'s terminal.
fn fg_pgrp(pid: u32) -> Option<u32> {
    stat(pid, 5)
}

/// The process a tab started, and so its terminal's session leader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Leader {
    pub pid: u32,
    pub runs: Runs,
}

impl Leader {
    /// The tab's shell while group `fg` holds the foreground. A wrapper's program that shares its
    /// group, as any but a shell does, counts as the wrapper.
    fn shell_under(self, fg: u32) -> u32 {
        let mut at = fg;
        while self.runs == Runs::Profile && at != self.pid {
            match parent(at) {
                Some(p) if p == self.pid => return at,
                Some(p) => at = p,
                // The group's own leader has ended.
                None => break,
            }
        }
        self.pid
    }

    /// The process whose folder is the tab's: its shell, or the program a wrapper runs in its own
    /// group.
    pub fn at_work(self) -> u32 {
        let shell = fg_pgrp(self.pid).map_or(self.pid, |fg| self.shell_under(fg));
        match self.runs == Runs::Profile && shell == self.pid {
            true => child(shell).unwrap_or(shell),
            false => shell,
        }
    }

    /// Whether closing it would end more than a shell at its prompt.
    pub fn busy(self) -> bool {
        let Some(fg) = fg_pgrp(self.pid) else {
            return false;
        };
        let shell = self.shell_under(fg);
        match self.runs {
            _ if fg != shell => true,
            Runs::Shell => false,
            // The wrapper of a profile or a launcher waits after a failure.
            _ if waits_for_a_key(shell) => false,
            Runs::Profile if shell == self.pid => child(shell).is_some(),
            Runs::Profile | Runs::Command => !at_prompt(shell),
        }
    }

    /// The group in the foreground while it is not the shell's; None once the process is gone.
    pub fn front(self) -> Option<u32> {
        fg_pgrp(self.pid).filter(|&fg| fg != self.shell_under(fg))
    }
}

/// Whether `pid` is the wrapper of [`reprisefs::program::held`] after its program has ended.
fn waits_for_a_key(pid: u32) -> bool {
    let waits = |p: u32| held_waits(&args(p));
    match child(pid) {
        // bash reads a command's output through a copy of itself, dash without one. A copy alone is
        // a subshell, or a program on its way up.
        Some(copy) if args(copy) == args(pid) => child(copy).is_some_and(waits),
        Some(c) => waits(c),
        None => false,
    }
}

/// Whether `pid` is a shell of /etc/shells that runs neither a script nor a `-c` line.
fn at_prompt(pid: u32) -> bool {
    let shells = std::fs::read_to_string("/etc/shells").unwrap_or_default();
    let exe = std::fs::read_link(format!("/proc/{pid}/exe"));
    let args = args(pid);
    exe.is_ok_and(|exe| is_shell(&exe.to_string_lossy(), &shells))
        && args.iter().skip(1).all(|a| a.starts_with('-'))
}

pub fn comm(pid: u32) -> Option<String> {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    Some(name.trim_end_matches('\n').to_owned()).filter(|n| !n.is_empty())
}

/// The most of a command line [`args`] reads, in bytes: a title shows its start alone.
const ARGS_MAX: u64 = 4096;

/// The program first; empty once the process has exited.
pub fn args(pid: u32) -> Vec<String> {
    let mut line = Vec::new();
    if let Ok(file) = File::open(format!("/proc/{pid}/cmdline")) {
        let _ = file.take(ARGS_MAX).read_to_end(&mut line);
    }
    let line = String::from_utf8_lossy(&line);
    let args = line.trim_end_matches('\0').split('\0');
    args.map(str::to_owned).filter(|a| !a.is_empty()).collect()
}

/// The name and the first word after it (`python3 serve.py`), as [`reprisefs::cmdline::hint`] picks
/// one.
pub fn command(comm: &str, args: &[String]) -> String {
    let file = |a: &str| a.rsplit('/').next().is_some_and(|f| f.starts_with(comm));
    // A script's process is named after the script, which follows its interpreter and the one
    // option a `#!` line holds.
    let script = match args {
        [program, rest @ ..] if !file(program) => rest.iter().take(2).position(|a| file(a)),
        _ => None,
    };
    let args = &args[script.map_or(0, |i| i + 1)..];
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match reprisefs::cmdline::hint(&args) {
        Some(word) => format!("{comm} {word}"),
        None => comm.to_owned(),
    }
}

/// The directory a `file://host/path` URI names, when `host` is empty, `localhost` or `local`.
pub fn file_uri_path(uri: &str, local: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let (host, path) = rest.split_at(rest.find('/')?);
    if !(host.is_empty() || host == "localhost" || host == local) {
        return None;
    }
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    use std::os::unix::ffi::OsStringExt;
    Some(std::ffi::OsString::from_vec(out).into())
}

/// A dead network mount never answers. Tests stat only local folders, which a loaded machine may
/// still answer past 200 ms.
const CHECK_WAIT: Duration =
    if cfg!(test) { Duration::from_secs(30) } else { Duration::from_millis(200) };

/// The folder `pid` is in while it still exists; home when the stat takes past [`CHECK_WAIT`].
pub fn start_dir(pid: u32) -> Option<PathBuf> {
    within(CHECK_WAIT, move || cwd_of(pid).filter(|d| d.is_dir()))
        .unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from))
}

/// None past [`CHECK_WAIT`] too.
pub fn folder(dir: PathBuf) -> Option<PathBuf> {
    within(CHECK_WAIT, move || dir.is_dir().then_some(dir)).flatten()
}

/// None once `wait` passes; the thread is left behind.
fn within<T: Send + 'static>(wait: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned =
        std::thread::Builder::new().name("reprise-terminal-cwd".into()).spawn(move || tx.send(f()));
    spawned.ok()?;
    rx.recv_timeout(wait).ok()
}

/// The PTY's reader. Its thread also writes the keys, so it touches no file system.
pub struct Reader {
    file: File,
    filter: escapes::Filter,
    /// What the filter passed on; `out[sent..]` did not fit the caller's buffer yet.
    out: Vec<u8>,
    sent: usize,
}

impl Reader {
    pub fn new(file: File) -> Self {
        Reader { file, filter: Default::default(), out: Vec::new(), sent: 0 }
    }

    pub fn opened(&self) -> Arc<std::sync::atomic::AtomicUsize> {
        self.filter.opened()
    }
}

impl Read for Reader {
    /// A read reports `WouldBlock` only when nothing waits, as alacritty's loop then blocks on the
    /// terminal.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.sent == self.out.len() {
            let n = self.file.read(buf)?;
            self.out.clear();
            self.sent = 0;
            self.filter.feed(&buf[..n], &mut self.out);
        }
        let n = buf.len().min(self.out.len() - self.sent);
        buf[..n].copy_from_slice(&self.out[self.sent..][..n]);
        self.sent += n;
        Ok(n)
    }
}

pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|h| h.trim().to_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cwd_of_reads_proc() {
        assert_eq!(
            cwd_of(std::process::id()),
            std::env::current_dir().ok(),
            "this process's own directory"
        );
        assert_eq!(cwd_of(u32::MAX), None);
    }

    #[test]
    fn fg_pgrp_of_a_process_without_a_terminal_is_none() {
        assert_eq!(fg_pgrp(u32::MAX), None);
    }

    #[test]
    fn only_the_start_of_a_long_command_line_is_read() {
        let mut child = std::process::Command::new("cat")
            .args(["-", &"x".repeat(100_000)])
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // spawn returns during the exec: /proc first shows this test's arguments, then none.
        let end = std::time::Instant::now() + Duration::from_secs(10);
        let args = loop {
            let args = args(child.id());
            if args.first().is_some_and(|a| a == "cat") || std::time::Instant::now() > end {
                break args;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(args[..2], ["cat", "-"]);
        assert_eq!(args[2].len(), 4096 - "cat -\0".len());
    }

    #[test]
    fn a_command_is_its_name_and_the_first_word_after_it() {
        for (comm, args, shown) in [
            ("sleep", "sleep 300", "sleep 300"),
            ("python3", "/usr/bin/python3 jobs/serve.py 8000", "python3 serve.py"),
            ("top", "top", "top"),
            ("less", "less -R log.txt", "less"),
            ("mysql", "mysql -psecret db", "mysql"),
            ("job.py", "/usr/bin/python3 ./job.py", "job.py"),
            ("job.py", "/usr/bin/python3 ./job.py a.csv", "job.py a.csv"),
            ("a-long-job-name", "/bin/sh -e ./a-long-job-name.sh a.csv", "a-long-job-name a.csv"),
            ("bash", "-bash", "bash"),
            ("make", "make DEPLOY_TOKEN=abc deploy", "make"),
            ("curl", "curl https://hooks.example/T0/SECRET", "curl"),
            ("sleep", "", "sleep"),
        ] {
            let args: Vec<String> = args.split_whitespace().map(str::to_owned).collect();
            assert_eq!(command(comm, &args), shown, "{args:?}");
        }
    }

    #[test]
    fn a_wrappers_child_is_the_shell_of_what_runs_under_it() {
        let me = std::process::id();
        let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let above = parent(me).unwrap();
        let shell = |pid, runs, fg| Leader { pid, runs }.shell_under(fg);
        assert_eq!(shell(me, Runs::Profile, me), me);
        assert_eq!(shell(me, Runs::Profile, child.id()), child.id());
        assert_eq!(shell(above, Runs::Profile, child.id()), me, "a program the shell started");
        assert_eq!(shell(me, Runs::Shell, child.id()), me, "no wrapper");
        assert_eq!(shell(child.id(), Runs::Profile, me), child.id(), "not under it");
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(shell(me, Runs::Profile, child.id()), me, "its leader has ended");
    }

    fn reader(rx: std::os::unix::net::UnixStream) -> Reader {
        Reader::new(File::from(std::os::fd::OwnedFd::from(rx)))
    }

    #[test]
    fn a_held_escape_comes_back_within_the_buffer() {
        use std::io::Write;
        use std::os::unix::net::UnixStream;
        let (mut tx, rx) = UnixStream::pair().unwrap();
        let mut r = reader(rx);
        let osc = b"\x1b]7;file:///tmp\x07";
        let mut buf = [0u8; 20];
        tx.write_all(&osc[..10]).unwrap();
        assert_eq!(r.read(&mut buf).unwrap(), 0, "an unended OSC is held");
        tx.write_all(&osc[10..]).unwrap();
        tx.write_all(b"after").unwrap();
        let mut got = Vec::new();
        while got.len() < osc.len() + 5 {
            let n = r.read(&mut buf).unwrap();
            got.extend_from_slice(&buf[..n]);
        }
        assert_eq!(got, [&osc[..], b"after"].concat());
    }

    #[test]
    fn a_read_stops_only_once_nothing_waits_even_past_a_held_escape() {
        use std::io::Write;
        use std::os::unix::net::UnixStream;
        let (mut tx, rx) = UnixStream::pair().unwrap();
        rx.set_nonblocking(true).unwrap();
        let mut r = reader(rx);
        let sent = [&b"\x1b]7;file:///tmp\x07"[..], b"after"].concat();
        tx.write_all(&sent).unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 4];
        loop {
            match r.read(&mut buf) {
                Ok(n) => got.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => panic!("{e}"),
            }
        }
        assert_eq!(got, sent, "a 4-byte buffer takes every waiting byte");
    }

    #[test]
    fn a_check_past_its_wait_gives_up() {
        let slow = || std::thread::sleep(Duration::from_secs(1));
        assert_eq!(within(Duration::from_millis(20), slow), None);
        assert_eq!(within(Duration::from_secs(5), || 7), Some(7));
    }

    #[test]
    fn file_uris_are_local_and_decoded() {
        let p = |u: &str| file_uri_path(u, "box");
        assert_eq!(p("file://box/home/u"), Some("/home/u".into()));
        assert_eq!(p("file:///tmp"), Some("/tmp".into()));
        assert_eq!(p("file://localhost/a%20b"), Some("/a b".into()));
        assert_eq!(p("file://other/home/u"), None, "another machine's path");
        assert_eq!(p("http://box/x"), None);
    }
}
