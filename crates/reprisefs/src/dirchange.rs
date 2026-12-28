//! Waits on a thread for any of a set of directories to gain, lose or rewrite an entry, so its
//! host can read again what it read from them.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind, PipeReader, PipeWriter};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;

use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask};
use reprisekit::icontheme::IconTheme;

const MASK: WatchMask = WatchMask::CREATE
    .union(WatchMask::DELETE)
    .union(WatchMask::MOVE)
    .union(WatchMask::CLOSE_WRITE)
    .union(WatchMask::DELETE_SELF)
    .union(WatchMask::MOVE_SELF);

/// On a directory above a path not made yet: only an entry appearing there matters.
const APPEAR: WatchMask = WatchMask::CREATE.union(WatchMask::MOVED_TO).union(WatchMask::ONLYDIR);

/// Held by whoever started a [`wait`]: dropping it ends the wait at once.
pub struct Stop {
    _writer: PipeWriter,
}

/// The read end of a [`Stop`]'s pipe, which hangs up when the `Stop` drops.
pub struct Stopped(PipeReader);

pub fn stop() -> io::Result<(Stop, Stopped)> {
    let (reader, writer) = io::pipe()?;
    Ok((Stop { _writer: writer }, Stopped(reader)))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Woke {
    Changed,
    Stopped,
}

/// What one watch descriptor stands for.
#[derive(Default)]
struct Watched {
    /// One of the directories asked for: any change of an entry counts.
    whole: bool,
    /// Paths not made yet, each with its next component below this directory.
    awaited: Vec<(OsString, PathBuf)>,
}

struct Watches {
    inotify: Inotify,
    by_wd: HashMap<WatchDescriptor, Watched>,
}

impl Watches {
    fn add(&mut self, dir: &Path, mask: WatchMask) -> Option<WatchDescriptor> {
        self.inotify.watches().add(dir, mask | WatchMask::MASK_ADD).ok()
    }

    fn whole(&mut self, dir: &Path) -> bool {
        let Some(wd) = self.add(dir, MASK) else {
            return false;
        };
        self.by_wd.entry(wd).or_default().whole = true;
        true
    }

    /// Watches the closest directory above `path` for the next component. True once `path` is
    /// there, false while it is awaited, None when nothing above it could be watched.
    fn await_path(&mut self, path: &Path) -> Option<bool> {
        loop {
            if path.is_dir() {
                return Some(true);
            }
            let above = path.ancestors().skip(1).find(|p| p.is_dir())?;
            let next = path.strip_prefix(above).ok()?.components().next()?;
            let next = next.as_os_str().to_os_string();
            let wd = self.add(above, APPEAR)?;
            // Made between the check and the watch: go on down.
            if above.join(&next).is_dir() {
                continue;
            }
            let awaited = &mut self.by_wd.entry(wd).or_default().awaited;
            if !awaited.iter().any(|(_, p)| p == path) {
                awaited.push((next, path.to_path_buf()));
            }
            return Some(false);
        }
    }

    /// Whether the event on `wd` changes what the wait is for.
    fn changes(&mut self, wd: &WatchDescriptor, mask: EventMask, name: Option<&OsStr>) -> bool {
        if mask.contains(EventMask::Q_OVERFLOW) {
            return true;
        }
        if mask.contains(EventMask::IGNORED) {
            let Some(gone) = self.by_wd.remove(wd) else {
                return false;
            };
            return gone.whole || self.await_all(gone.awaited);
        }
        let Some(watched) = self.by_wd.get_mut(wd) else {
            return false;
        };
        if watched.whole {
            return true;
        }
        if !mask.intersects(EventMask::CREATE | EventMask::MOVED_TO) {
            return false;
        }
        let (made, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut watched.awaited)
            .into_iter()
            .partition(|(next, _)| Some(next.as_os_str()) == name);
        watched.awaited = waiting;
        self.await_all(made)
    }

    /// [`Watches::await_path`] for each awaited path; true when one is there now.
    fn await_all(&mut self, awaited: Vec<(OsString, PathBuf)>) -> bool {
        let mut there = false;
        for (_, path) in awaited {
            there |= self.await_path(&path) == Some(true);
        }
        there
    }
}

/// Until what [`arm`] watches changed and then nothing did for `settle`. A `read` elsewhere holds a
/// [`Stopped`] that ends with it, and whether it found anything, which is a change.
fn wait(
    armed: Armed,
    settle: Duration,
    stopped: &Stopped,
    read: Option<(Stopped, impl FnOnce() -> bool)>,
) -> io::Result<Woke> {
    let (ended, mut found) = read.unzip();
    let ends = |i: usize| i == 0 || found.take().is_some_and(|f| f());
    let stops: Vec<&Stopped> = std::iter::once(stopped).chain(&ended).collect();
    match watch(armed, settle, &stops, ends)? {
        Some(0) => Ok(Woke::Stopped),
        _ => Ok(Woke::Changed),
    }
}

/// One package install is one reload.
const ICONS_SETTLE: Duration = Duration::from_millis(500);

/// Warms `theme` on a thread. Each time a directory it reads changes, or home's roots answer for a
/// theme read without them, `changed` gets the one before with the one read afresh, which is warm.
pub fn watch_icons(
    mut theme: Arc<IconTheme>,
    changed: impl Fn(Weak<IconTheme>, Arc<IconTheme>) + Send + 'static,
) -> Option<Stop> {
    let (stop, stopped) = self::stop().inspect_err(|e| log::warn!("icon theme watch: {e}")).ok()?;
    reprisebus::thread::start("icon-watch", move || {
        let mut before = None;
        loop {
            // Before the folders are listed, so no change falls between the two.
            let armed = arm(&theme.watch_dirs());
            theme.warm();
            let read = theme.home_read().and_then(|read| {
                let (stop, ended) = self::stop().ok()?;
                read.late.on_end(stop);
                Some((ended, move || read.found()))
            });
            let watched = Arc::downgrade(&theme);
            match before.replace(watched.clone()) {
                Some(before) => changed(before, theme),
                None => drop(theme),
            }
            let woke = armed.and_then(|armed| wait(armed, ICONS_SETTLE, &stopped, read));
            let (Ok(Woke::Changed), Some(old)) = (woke, watched.upgrade()) else {
                return;
            };
            theme = Arc::new(old.reload());
        }
    });
    Some(stop)
}

/// How many directories are watched, or awaited through one above them.
struct Armed(Watches, usize);

/// Err when inotify fails. A change from then on ends the [`watch`] of what is given back.
fn arm(dirs: &[PathBuf]) -> io::Result<Armed> {
    let mut watches = Watches { inotify: Inotify::init()?, by_wd: HashMap::new() };
    let mut watched = 0;
    for dir in dirs {
        let armed = match watches.await_path(dir) {
            Some(true) => watches.whole(dir),
            Some(false) => true,
            None => false,
        };
        watched += usize::from(armed);
    }
    Ok(Armed(watches, watched))
}

/// None once a change settled, else the index of the first of `stops` that hung up and `ends`. Err
/// once nothing is watched and only the first stop is left.
fn watch(
    Armed(mut watches, watched): Armed,
    settle: Duration,
    stops: &[&Stopped],
    mut ends: impl FnMut(usize) -> bool,
) -> io::Result<Option<usize>> {
    let settle = settle.as_millis().min(i32::MAX as u128) as i32;
    let mut timeout = -1;
    let mut buf = [0u8; 4096];
    let mut live: Vec<usize> = (0..stops.len()).collect();
    loop {
        if watched == 0 && live.len() == 1 {
            return Err(io::Error::new(ErrorKind::NotFound, "no directory to watch"));
        }
        let fds = std::iter::once(watches.inotify.as_raw_fd())
            .chain(live.iter().map(|&i| stops[i].0.as_raw_fd()));
        let mut polls: Vec<libc::pollfd> =
            (fds.map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 })).collect();
        // SAFETY: `polls` holds `polls.len()` valid pollfds.
        match unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, timeout) } {
            0 => return Ok(None),
            n if n < 0 => {
                let e = io::Error::last_os_error();
                if e.kind() != ErrorKind::Interrupted {
                    return Err(e);
                }
                continue;
            }
            _ => {
                if let Some(k) = polls[1..].iter().position(|p| p.revents != 0) {
                    let i = live.remove(k);
                    if ends(i) {
                        return Ok(Some(i));
                    }
                    continue;
                }
            }
        }
        let mut changed = false;
        for e in watches.inotify.read_events(&mut buf)? {
            changed |= watches.changes(&e.wd, e.mask, e.name);
        }
        if changed {
            timeout = settle;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::{CEILING, until};
    use reprisebus::testsession::TestDir as _;
    use std::sync::mpsc;

    fn wait_for(dirs: &[PathBuf], settle: Duration, stopped: &Stopped) -> io::Result<Woke> {
        wait(arm(dirs)?, settle, stopped, None::<(_, fn() -> bool)>)
    }

    /// Waits until an inotify watch of this process is on `dir`.
    fn armed(dir: &Path) {
        use std::os::unix::fs::MetadataExt;
        let ino = format!(" ino:{:x} ", std::fs::metadata(dir).unwrap().ino());
        let on_dir = |fd: std::fs::DirEntry| {
            std::fs::read_to_string(fd.path()).is_ok_and(|info| {
                info.lines().any(|l| l.starts_with("inotify ") && l.contains(&ino))
            })
        };
        until(&format!("{} is watched", dir.display()), || {
            (std::fs::read_dir("/proc/self/fdinfo").unwrap().flatten()).any(on_dir)
        });
    }

    #[test]
    fn a_file_made_in_a_watched_directory_ends_the_wait() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.folder("48x48/apps");
        let dirs = vec![dir.path().to_path_buf(), sub.clone()];
        let (stop, stopped) = stop().unwrap();
        let waiting =
            std::thread::spawn(move || wait_for(&dirs, Duration::from_millis(50), &stopped));
        armed(&sub);
        sub.file("a.png", "");
        assert_eq!(waiting.join().unwrap().unwrap(), Woke::Changed);
        drop(stop);
    }

    #[test]
    fn a_file_made_before_the_wait_begins_ends_it_once_the_directory_is_armed() {
        let dir = tempfile::tempdir().unwrap();
        let (_stop, stopped) = stop().unwrap();
        let armed = arm(&[dir.path().to_path_buf()]).unwrap();
        dir.file("a.png", "");
        let woke = wait(armed, Duration::ZERO, &stopped, None::<(_, fn() -> bool)>);
        assert_eq!(woke.unwrap(), Woke::Changed);
    }

    #[test]
    fn a_changed_icon_theme_comes_read_afresh_and_needs_no_disk() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let root = std::env::temp_dir().join("watched-icons");
        let index = "[Icon Theme]\nName=Test\nDirectories=16x16/apps\n\n[16x16/apps]\nSize=16\n";
        root.file("test/index.theme", index);
        let apps = root.folder("test/16x16/apps");
        let theme = Arc::new(IconTheme::load("test", std::slice::from_ref(&root)));
        let (tx, rx) = mpsc::channel();
        let late = apps.join("late.png");
        let making = late.clone();
        // Made once the first of the two is listed and before its host has it.
        let changed = move |_, fresh| {
            if !making.exists() {
                std::fs::write(&making, "").expect("write");
            }
            _ = tx.send(fresh);
        };
        let stop = watch_icons(theme.clone(), changed);
        armed(&apps);
        let tool = apps.file("tool.png", "");
        let read = || rx.recv_timeout(CEILING).expect("the theme read afresh");
        let (first, second) = (read(), read());
        let stopped = reprisebus::testsession::StoppedMount::over(&root);
        assert_eq!(first.lookup("tool", 16, 1), Some(tool));
        assert_eq!(second.lookup("late", 16, 1), Some(late));
        drop((stopped, stop));
    }

    #[test]
    fn dropping_the_stop_ends_the_wait_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = vec![dir.path().to_path_buf()];
        let (stop, stopped) = stop().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || tx.send(wait_for(&dirs, Duration::ZERO, &stopped).unwrap()));
        drop(stop);
        assert_eq!(
            rx.recv_timeout(CEILING),
            Ok(Woke::Stopped),
            "a stopped wait returns though no directory changed"
        );
    }

    #[test]
    fn a_read_that_found_something_ends_the_wait_and_one_that_found_nothing_does_not() {
        let (_stop, stopped) = stop().unwrap();
        let (read, ended) = stop().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let woke = wait(arm(&[]).unwrap(), Duration::ZERO, &stopped, Some((ended, || true)));
            tx.send(woke.unwrap())
        });
        drop(read);
        assert_eq!(rx.recv_timeout(CEILING), Ok(Woke::Changed));

        let dir = tempfile::tempdir().unwrap();
        let dirs = vec![dir.path().to_path_buf()];
        let (read, ended) = stop().unwrap();
        let (stop, stopped) = stop().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let woke = wait(arm(&dirs).unwrap(), Duration::ZERO, &stopped, Some((ended, || false)));
            tx.send(woke.unwrap())
        });
        drop(read);
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(300)),
            Err(mpsc::RecvTimeoutError::Timeout),
            "the wait goes on for the directories"
        );
        drop(stop);
        assert_eq!(rx.recv_timeout(CEILING), Ok(Woke::Stopped));
    }

    #[test]
    fn a_change_settling_when_a_read_ends_with_nothing_still_ends_the_wait() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = vec![dir.path().to_path_buf()];
        let (read, ended) = stop().unwrap();
        let (_stop, stopped) = stop().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let read = Some((ended, || false));
            tx.send(wait(arm(&dirs).unwrap(), Duration::from_millis(300), &stopped, read).unwrap())
        });
        armed(dir.path());
        std::fs::write(dir.path().join("a.png"), b"").unwrap();
        drop(read);
        assert_eq!(rx.recv_timeout(CEILING), Ok(Woke::Changed));
    }

    #[test]
    fn a_missing_directory_ends_the_wait_once_made_and_nothing_else_beside_it_does() {
        let home = tempfile::tempdir().unwrap();
        let icons = home.path().join(".local/share/icons");
        let (stop, stopped) = stop().unwrap();
        let (tx, rx) = mpsc::channel();
        let dirs = vec![icons.clone()];
        std::thread::spawn(move || {
            tx.send(wait_for(&dirs, Duration::from_millis(50), &stopped).unwrap())
        });
        armed(home.path());
        std::fs::write(home.path().join("notes.txt"), b"").unwrap();
        std::fs::create_dir(home.path().join(".cache")).unwrap();
        std::fs::create_dir_all(home.path().join(".local/share/applications")).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(500)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        std::fs::create_dir(&icons).unwrap();
        assert_eq!(rx.recv_timeout(CEILING), Ok(Woke::Changed));
        drop(stop);
    }

    #[test]
    fn a_path_without_a_watchable_directory_above_it_returns_at_once() {
        let (_stop, stopped) = stop().unwrap();
        assert_eq!(
            wait_for(&[PathBuf::from("relative/icons")], Duration::ZERO, &stopped)
                .unwrap_err()
                .kind(),
            ErrorKind::NotFound
        );
    }
}
