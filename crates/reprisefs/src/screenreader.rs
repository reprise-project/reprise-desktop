//! Orca as a process: whether it is installed or running, and ending it.

use reprisexdg::mutex::lock;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const PROGRAM: &str = "orca";
pub const APP: crate::apps::AppId = crate::apps::AppId::from_static(PROGRAM);

pub fn installed() -> bool {
    crate::autostart::find_program(PROGRAM).is_some()
}

pub fn running() -> Vec<i32> {
    // SAFETY: getuid has no failure mode.
    let uid = unsafe { libc::getuid() };
    running_in(Path::new("/proc"), uid)
}

/// Zombies are left out.
fn running_in(proc: &Path, uid: u32) -> Vec<i32> {
    let Ok(rd) = std::fs::read_dir(proc) else {
        return Vec::new();
    };
    let mut pids: Vec<i32> = rd
        .flatten()
        .filter_map(|e| {
            let pid: i32 = e.file_name().to_str()?.parse().ok()?;
            let dir = e.path();
            if std::fs::metadata(&dir).ok()?.uid() != uid {
                return None;
            }
            let stat = std::fs::read_to_string(dir.join("stat")).ok()?;
            live_reader(&stat).then_some(pid)
        })
        .collect();
    pids.sort_unstable();
    pids
}

/// Whether a `/proc/<pid>/stat` line is a live [`PROGRAM`]: its name sits between the first `(`
/// and the last `)`, the state letter right after.
fn live_reader(stat: &str) -> bool {
    let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
        return false;
    };
    let state = stat[close + 1..].split_whitespace().next();
    &stat[open + 1..close] == PROGRAM && !matches!(state, Some("Z" | "X") | None)
}

/// A start takes a moment to show in `/proc`. False when `within` passes first.
pub fn wait_for_start(within: Duration) -> bool {
    // SAFETY: getuid has no failure mode.
    let uid = unsafe { libc::getuid() };
    wait_in(Path::new("/proc"), uid, true, within)
}

fn wait_in(proc: &Path, uid: u32, on: bool, within: Duration) -> bool {
    let end = Instant::now() + within;
    loop {
        if running_in(proc, uid).is_empty() != on {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The readers that an earlier [`stop`] asked to quit and that still ran at its end.
static ASKED: Mutex<Vec<i32>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    NoneRan,
    /// The reader says that it is off as it goes.
    Quit,
    /// A reader that said nothing, since it had not answered the call before.
    Killed,
    /// Asked, and still there after the wait: the next [`stop`] kills it.
    StillRuns,
}

pub fn stop(within: Duration) -> Stopped {
    // SAFETY: getuid has no failure mode.
    let uid = unsafe { libc::getuid() };
    let mut asked = lock(&ASKED);
    stop_in(Path::new("/proc"), uid, &mut asked, within)
}

fn stop_in(proc: &Path, uid: u32, asked: &mut Vec<i32>, within: Duration) -> Stopped {
    let pids = running_in(proc, uid);
    if pids.is_empty() {
        return Stopped::NoneRan;
    }
    let mut killed = false;
    for &pid in &pids {
        let hung = asked.contains(&pid);
        killed |= hung;
        let signal = if hung { libc::SIGKILL } else { libc::SIGTERM };
        // SAFETY: kill only sends a signal; a pid that has exited since the read fails with ESRCH.
        if unsafe { libc::kill(pid, signal) } != 0 {
            log::warn!("screen reader {pid}: {}", std::io::Error::last_os_error());
        }
    }
    if !wait_in(proc, uid, false, within) {
        *asked = pids;
        return Stopped::StillRuns;
    }
    asked.clear();
    if killed { Stopped::Killed } else { Stopped::Quit }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};

    fn proc_with(entries: &[(&str, &str)]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for (name, stat) in entries {
            let dir = root.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("stat"), stat).unwrap();
        }
        root
    }

    #[test]
    fn running_lists_the_live_readers_of_the_user_alone() {
        let root = proc_with(&[
            ("40", "40 (orca) S 1 40 40 0 -1"),
            ("7", "7 (orca) R 1 7 7 0 -1"),
            ("41", "41 (orca) Z 1 41 41 0 -1"),
            ("42", "42 (orca-helper) S 1 42 42 0 -1"),
            ("43", "43 (a (orca)) S 1 43 43 0 -1"),
            ("self", "44 (orca) S 1 44 44 0 -1"),
        ]);
        // SAFETY: getuid has no failure mode.
        let me = unsafe { libc::getuid() };
        assert_eq!(running_in(root.path(), me), [7, 40]);
        assert_eq!(running_in(root.path(), me + 1), Vec::<i32>::new());
    }

    #[test]
    fn waiting_ends_once_the_readers_are_as_asked_or_the_time_is_up() {
        let root = proc_with(&[("40", "40 (orca) S 1 40 40 0 -1")]);
        // SAFETY: getuid has no failure mode.
        let me = unsafe { libc::getuid() };
        let long = Duration::from_secs(5);
        assert!(wait_in(root.path(), me, true, long));
        assert!(wait_in(root.path(), me + 1, false, long));
        assert!(!wait_in(root.path(), me, false, Duration::from_millis(60)));
    }

    #[test]
    fn a_reader_that_ignores_the_first_stop_is_killed_by_the_next() {
        let mut child = Command::new("sh")
            .args(["-c", "printf orca >/proc/$$/comm; trap '' TERM; echo; read line"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdout.as_mut().unwrap().read_exact(&mut [0]).unwrap();
        let root = tempfile::tempdir().unwrap();
        let pid = child.id().to_string();
        std::os::unix::fs::symlink(Path::new("/proc").join(&pid), root.path().join(&pid)).unwrap();
        // SAFETY: getuid has no failure mode.
        let me = unsafe { libc::getuid() };
        let mut asked = Vec::new();
        let mut stop = |within| stop_in(root.path(), me, &mut asked, within);
        assert_eq!(stop(Duration::from_millis(60)), Stopped::StillRuns);
        assert_eq!(child.try_wait().unwrap(), None);
        assert_eq!(stop(Duration::from_secs(60)), Stopped::Killed);
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
    }
}
