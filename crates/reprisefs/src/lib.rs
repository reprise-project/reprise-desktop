//! The file-system side of the shell, shared by the compositor (desktop icons, Send To, Properties,
//! the launcher's file search) and the programs. Nothing here knows about a display, a seat or the
//! compositor.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("reprisefs");

// Marks the pin crate used for cargo's unused_dependencies lint (see Cargo.toml).
use repriseapp_pins as _;

pub mod appimage;
pub mod apps;
pub mod archive;
pub mod archivecopy;
pub mod autostart;
pub mod batchrename;
pub mod binage;
pub mod bincap;
mod bindir;
pub mod bydate;
pub mod checksum;
pub mod cleanup;
pub mod cmdline;
pub mod complete;
pub mod compress;
pub mod configfile;
pub mod confined;
pub mod deadline;
pub mod dialogops;
pub mod dirchange;
pub mod dragpicture;
pub mod drawncache;
pub mod dropdata;
pub mod exif;
pub mod extract;
pub mod filechild;
pub mod fileclip;
pub mod film;
pub mod flatpak;
pub mod flock;
pub mod folders;
pub mod folderwatch;
pub mod gpucopy;
pub mod gvfsmeta;
pub(crate) mod heif;
pub mod hidden;
pub mod icc;
pub mod ico;
pub mod icons;
pub mod imagesize;
pub mod itemmenu;
pub mod jobs;
pub mod journal;
pub mod keptpicture;
pub mod launcher;
pub mod listing;
pub mod locale;
pub mod malloc;
pub mod media;
pub mod mediacache;
pub mod meta;
pub mod mimetree;
pub mod multicall;
mod namedate;
pub mod names;
pub mod namewatch;
pub mod netshare;
pub mod netspeed;
pub mod newshortcut;
pub mod notes;
pub mod opened;
pub mod ops;
pub mod orient;
pub mod owners;
pub mod phototext;
pub mod pictures;
pub mod pins;
pub mod pipe;
pub mod pkexec;
pub mod places;
pub mod pngturn;
pub mod portable;
pub mod printserver;
pub mod program;
pub mod progress;
pub mod props;
pub mod proxy;
pub mod pty;
pub mod quicklaunch;
mod readonly;
pub mod recent;
pub mod recovery;
pub mod region;
pub mod removal;
pub mod replace;
pub mod rights;
pub mod scope;
pub mod screenreader;
pub mod search;
pub mod searchproviders;
pub mod sendto;
pub mod shortcuticon;
pub mod software;
pub mod startentry;
pub mod stillfile;
pub mod subfolderwatch;
pub mod subprocess;
pub mod sysinfo;
pub mod templates;
pub mod thumbnailers;
pub mod thumbnails;
pub mod thumbpipe;
pub mod tifftext;
pub mod trash;
pub mod turn;
pub mod udisks;
pub mod undo;
pub mod usage;
pub mod wine;
pub mod xkb;
pub mod zipwrite;

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../reprisebus/tests/fixtures/secrets.rs"]
mod fakesecrets;
#[cfg(test)]
pub(crate) mod testfs {
    use std::os::unix::fs::MetadataExt;
    /// Two temp folders, each on a file system of its own.
    pub fn two_drives() -> (tempfile::TempDir, tempfile::TempDir) {
        let (near, far) = (tempfile::tempdir(), tempfile::tempdir_in("/dev/shm"));
        let drives = (near.unwrap(), far.unwrap());
        let dev = |t: &tempfile::TempDir| t.path().metadata().unwrap().dev();
        assert_ne!(
            dev(&drives.0),
            dev(&drives.1),
            "TMPDIR has to be on another file system than /dev/shm"
        );
        drives
    }

    /// What `printf %s` started behind `scope`, a `systemd-run` prefix, prints for `arg`; None where
    /// no user manager runs a scope. A [`reprisebus::test_session`] hides the manager, so the
    /// child gets the user's own runtime folder.
    pub fn printed_in_scope<S: AsRef<std::ffi::OsStr>>(scope: &[S], arg: &str) -> Option<String> {
        let runtime = format!("/run/user/{}", rustix::process::getuid().as_raw());
        let run = |c: &mut std::process::Command| {
            let out = c.env("XDG_RUNTIME_DIR", &runtime).output().ok()?;
            out.status.success().then_some(out.stdout)
        };
        let mut probe = std::process::Command::new("systemd-run");
        if run(probe.args(["--user", "--scope", "--quiet", "--collect", "true"])).is_none() {
            eprintln!("SKIPPED: no systemd user manager runs a scope here");
            return None;
        }
        let mut c = std::process::Command::new(&scope[0]);
        let out = run(c.args(&scope[1..]).args(["printf", "%s", arg])).expect("the scope runs");
        Some(String::from_utf8(out).unwrap())
    }

    /// Binds the folder `from` over `at`, in a test's own namespace.
    pub fn bind(from: &std::path::Path, at: &std::path::Path) {
        let c = |p: &std::path::Path| crate::ops::at::c_path(p).unwrap();
        let (from, at, none) = (c(from), c(at), std::ptr::null());
        // SAFETY: NUL-terminated strings that outlive the call; the mount is this namespace's own.
        let mounted = unsafe {
            libc::mount(from.as_ptr(), at.as_ptr(), none, libc::MS_BIND, std::ptr::null())
        };
        assert_eq!(mounted, 0, "{}", std::io::Error::last_os_error());
    }

    /// Mounts an empty tmpfs over `at`, in a test's own namespace.
    pub fn mount_tmpfs(at: &std::path::Path) {
        run_on(at, &["mount", "-t", "tmpfs", "none"]);
    }

    /// Mounts an overlay over its own lower folder `low`, in a test's own namespace.
    pub fn mount_overlay(low: &std::path::Path, up: &std::path::Path, work: &std::path::Path) {
        let [l, u, w] = [low, up, work].map(std::path::Path::display);
        let options = format!("lowerdir={l},upperdir={u},workdir={w}");
        run_on(low, &["mount", "-t", "overlay", "overlay", "-o", &options]);
    }

    pub fn unmount(at: &std::path::Path) {
        run_on(at, &["umount"]);
    }

    fn run_on(at: &std::path::Path, command: &[&str]) {
        let mut c = std::process::Command::new(command[0]);
        let done = c.args(&command[1..]).arg(at).status().unwrap();
        assert!(done.success(), "{command:?} {}", at.display());
    }

    /// `f`'s answer; panics when it takes over five seconds, as a read blocked on a FIFO does.
    pub fn within<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(reprisebus::testbus::CEILING).expect("returns without blocking")
    }

    /// The wake a job sends, and where it lands.
    pub fn waker() -> (impl Fn() + Send + Sync + 'static, std::sync::mpsc::Receiver<()>) {
        let (tx, woke) = std::sync::mpsc::channel();
        let wake = move || {
            let _ = tx.send(());
        };
        (wake, woke)
    }

    /// Whether every sender of `rx` is dropped within `bound`: a job's threads have all returned.
    pub fn released(rx: &std::sync::mpsc::Receiver<()>, bound: std::time::Duration) -> bool {
        use std::sync::mpsc::RecvTimeoutError;
        let until = std::time::Instant::now() + bound;
        loop {
            match rx.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
                Ok(()) => {}
                Err(RecvTimeoutError::Disconnected) => return true,
                Err(RecvTimeoutError::Timeout) => return false,
            }
        }
    }

    /// A stand-in for a stopped network mount, which `ops::resolved` asks before it resolves a path.
    pub mod dead {
        use std::path::{Path, PathBuf};
        use std::sync::{Condvar, Mutex};

        static DEAD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
        static ANSWERED: Condvar = Condvar::new();

        pub fn stop(dir: &Path) {
            DEAD.lock().unwrap().push(dir.to_path_buf());
        }

        pub fn resume(dir: &Path) {
            DEAD.lock().unwrap().retain(|d| d != dir);
            ANSWERED.notify_all();
        }

        /// Waits while `path` lies in a stopped folder, or a link on its way points into one.
        pub fn stall(path: &Path) {
            let mut dead = DEAD.lock().unwrap();
            while reaches(path, &dead) {
                dead = ANSWERED.wait(dead).unwrap();
            }
        }

        static HELD: Mutex<Vec<(&'static str, PathBuf)>> = Mutex::new(Vec::new());
        static LET_GO: Condvar = Condvar::new();

        /// Holds the call named `step` on `path` ([`at`]) until [`let_go`]: one that went out to a
        /// mount that stopped answering, at a point no path lookup reaches.
        pub fn hold(step: &'static str, path: &Path) {
            REACHED.lock().unwrap().retain(|(s, p)| (*s, p.as_path()) != (step, path));
            HELD.lock().unwrap().push((step, path.to_path_buf()));
        }

        pub fn let_go(step: &'static str, path: &Path) {
            HELD.lock().unwrap().retain(|(s, p)| (*s, p.as_path()) != (step, path));
            LET_GO.notify_all();
        }

        static REACHED: Mutex<Vec<(&'static str, PathBuf)>> = Mutex::new(Vec::new());
        static ARRIVED: Condvar = Condvar::new();

        pub fn at(step: &'static str, path: &Path) {
            let path = &spelled(path);
            let mut held = HELD.lock().unwrap();
            if held.iter().any(|(s, p)| (*s, p.as_path()) == (step, path)) {
                REACHED.lock().unwrap().push((step, path.to_path_buf()));
                ARRIVED.notify_all();
            }
            while held.iter().any(|(s, p)| (*s, p.as_path()) == (step, path)) {
                held = LET_GO.wait(held).unwrap();
            }
        }

        /// Waits until a call is held at `step` on `path`.
        pub fn reached(step: &'static str, path: &Path) {
            let mut reached = REACHED.lock().unwrap();
            while !reached.iter().any(|(s, p)| (*s, p.as_path()) == (step, path)) {
                reached = ARRIVED.wait(reached).unwrap();
            }
        }

        /// [`reached`], panicking after 10 s: a call that never comes there fails the test.
        pub fn reached_soon(step: &'static str, path: &Path) {
            let until = std::time::Instant::now() + reprisebus::testbus::CEILING;
            let mut reached = REACHED.lock().unwrap();
            while !reached.iter().any(|(s, p)| (*s, p.as_path()) == (step, path)) {
                let left = until.saturating_duration_since(std::time::Instant::now());
                assert!(!left.is_zero(), "nothing reached {step} on {}", path.display());
                reached = ARRIVED.wait_timeout(reached, left).unwrap().0;
            }
        }

        /// Runs `act` on a thread of its own while the call named `step` is held on `path`.
        pub fn during(
            step: &'static str,
            path: &Path,
            act: impl FnOnce() + Send + 'static,
        ) -> std::thread::JoinHandle<()> {
            hold(step, path);
            let path = path.to_path_buf();
            std::thread::spawn(move || {
                let act = std::panic::AssertUnwindSafe(|| {
                    reached_soon(step, &path);
                    act();
                });
                let acted = std::panic::catch_unwind(act);
                let_go(step, &path);
                acted.unwrap();
            })
        }

        /// `path` with a held folder's `/proc/self/fd/N` resolved to the folder's own path.
        pub(super) fn spelled(path: &Path) -> PathBuf {
            let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
                return path.to_path_buf();
            };
            match dir.starts_with("/proc/self/fd") {
                true => std::fs::canonicalize(dir).map_or(path.to_path_buf(), |d| d.join(name)),
                false => path.to_path_buf(),
            }
        }

        fn reaches(path: &Path, dead: &[PathBuf]) -> bool {
            !dead.is_empty()
                && path.ancestors().any(|at| {
                    let to = match std::fs::read_link(at) {
                        Ok(t) => at.parent().map_or(t.clone(), |p| p.join(&t)),
                        Err(_) => at.to_path_buf(),
                    };
                    dead.iter().any(|d| to.starts_with(d))
                })
        }
    }

    /// Runs `script` in the mount namespace of the test process.
    pub(crate) fn sh(script: &str) {
        let mut sh = std::process::Command::new("sh");
        assert!(sh.args(["-ec", script]).status().unwrap().success(), "{script}");
    }

    pub(crate) const PLUG_IN: &str = "mount --bind /run/stick /run/media/u/STICK";

    /// A drive for a test with mounts of its own, which holds what is in `/run/stick`.
    pub(crate) fn stick() -> std::path::PathBuf {
        stick_from("none")
    }

    /// [`stick`] with the source `device`.
    pub(crate) fn stick_from(device: &str) -> std::path::PathBuf {
        sh(&format!("mount -t tmpfs {device} /run; mkdir -p /run/media/u/STICK /run/stick"));
        sh(PLUG_IN);
        "/run/media/u/STICK".into()
    }

    /// Unplugs [`stick`] and mounts it again.
    pub(crate) fn replug() {
        sh(&format!("umount -l /run/media/u/STICK; {PLUG_IN}"));
    }

    /// The drive `id` as one of the test whose folder `dir` is in: tests that run side by side take
    /// one disk for their sticks.
    pub(crate) fn own_drive(dir: &std::fs::File, id: String) -> String {
        use std::os::fd::AsRawFd;
        let path = std::fs::read_link(format!("/proc/self/fd/{}", dir.as_raw_fd())).unwrap();
        let test = path.strip_prefix(std::env::temp_dir()).ok().and_then(|p| p.iter().next());
        format!("{id}{}", test.unwrap_or_default().display())
    }

    /// No job has left a note yet, nor used a drive in this thread.
    pub(crate) fn forget_jobs() {
        crate::ops::USED.take();
        let _ = std::fs::remove_dir_all(reprisexdg::state_home().unwrap().join("reprise"));
    }

    /// The notes of jobs that build on drives without a journal, or did not end there.
    pub(crate) fn job_notes() -> Vec<std::path::PathBuf> {
        let notes = std::fs::read_dir(reprisexdg::state_home().unwrap().join("reprise/parts"));
        let notes = notes.into_iter().flatten().map(|note| note.unwrap().path());
        notes.filter(|note| note.extension().is_some_and(|e| e == "job")).collect()
    }

    /// Whether the original of a move by another job onto `stick`, a drive of the `statfs` type
    /// `fs`, stays.
    pub(crate) fn keeps_a_later_original(stick: &std::path::Path, fs: Option<u64>) -> bool {
        let t = tempfile::tempdir().unwrap();
        let src = reprisebus::testsession::TestDir::file(&t, "later.txt", "new");
        let put = || {
            crate::ops::FS_TYPE.set(fs);
            crate::trash::CROSS_MOUNTS.set(true);
            let how = crate::ops::DropOp::Move;
            crate::ops::put_in(&src, "later.txt", false, stick, how, &[], &|_| None).unwrap();
        };
        std::thread::scope(|s| s.spawn(put).join().unwrap());
        std::fs::remove_file(stick.join("later.txt")).unwrap();
        src.exists()
    }

    /// Runs `f` on a drive of the `statfs` type `fs` that takes no flush of a file system or of a
    /// renamed item.
    pub(crate) fn unflushable<T>(fs: u64, f: impl FnOnce() -> T) -> T {
        crate::ops::FS_TYPE.set(Some(fs));
        crate::progress::FLUSH_FAULT.set(Some(crate::progress::FlushFault::Eio));
        let done = f();
        crate::progress::FLUSH_FAULT.set(None);
        crate::ops::FS_TYPE.set(None);
        done
    }

    /// Runs `f` on a [`crate::progress::FlushFault::ByHandle`] drive.
    pub(crate) fn hiding<T>(
        hidden: crate::progress::Hidden,
        left: u64,
        f: impl FnOnce() -> T,
    ) -> T {
        crate::ops::FS_TYPE.set(Some(crate::props::FUSE as u64));
        let fault = crate::progress::FlushFault::ByHandle { hidden, left };
        crate::progress::FLUSH_FAULT.set(Some(fault));
        let done = f();
        crate::progress::FLUSH_FAULT.set(None);
        crate::ops::FS_TYPE.set(None);
        done
    }

    /// Runs `f` on a drive of a FUSE program that finds files by their names, refuses
    /// `RENAME_NOREPLACE` and answers `errno` for an open file whose name is gone.
    pub(crate) fn by_name<T>(errno: i32, f: impl FnOnce() -> T) -> T {
        use crate::ops::at::{NAMELESS, NO_NOREPLACE};
        crate::ops::FS_TYPE.set(Some(crate::props::FUSE as u64));
        NO_NOREPLACE.set(true);
        NAMELESS.set(Some(errno));
        let done = f();
        NAMELESS.set(None);
        NO_NOREPLACE.set(false);
        crate::ops::FS_TYPE.set(None);
        done
    }

    /// `top` and the paths below it that [`crate::ops::sync_renamed`] flushes, in their order,
    /// while `f` runs on a drive of the `statfs` type `fs`.
    pub(crate) fn synced(fs: u64, top: &std::path::Path, f: impl FnOnce()) -> Vec<String> {
        crate::ops::SYNCED.take();
        crate::ops::FS_TYPE.set(Some(fs));
        f();
        crate::ops::FS_TYPE.set(None);
        let below = |p: &std::path::PathBuf| Some(p.strip_prefix(top).ok()?.display().to_string());
        crate::ops::SYNCED.take().iter().filter_map(below).collect()
    }

    /// Runs `f` on a FAT drive, where the file at `path` has to be open still as the one that
    /// replaces it is flushed.
    pub(crate) fn open_till_flushed(path: &std::path::Path, f: impl FnOnce()) {
        let old = crate::undo::file_id(path).expect("the file to replace");
        let id = |fd: &std::path::Path| std::fs::metadata(fd).map(|m| (m.dev(), m.ino())).ok();
        crate::ops::IN_FLUSH.set(Some(Box::new(move || {
            let mut open = std::fs::read_dir("/proc/self/fd").unwrap().flatten();
            assert!(open.any(|fd| id(&fd.path()) == Some(old)), "freed before the flush");
        })));
        synced(0x4d44, path.parent().unwrap(), f);
        assert!(crate::ops::IN_FLUSH.take().is_none(), "the new file is flushed");
    }

    /// The file at `path` as FAT shows it once the kernel read it in again: with another inode
    /// number, and its size, mode and modification time as they were.
    pub fn renumber(path: &std::path::Path) {
        let (was, twin) = (std::fs::metadata(path).unwrap(), path.with_extension("twin"));
        std::fs::copy(path, &twin).unwrap();
        let file = std::fs::File::options().write(true).open(&twin).unwrap();
        file.set_modified(was.modified().unwrap()).unwrap();
        std::fs::rename(&twin, path).unwrap();
    }

    /// Folders where each entry a walk reads ([`crawl`]) takes a set time, as on a mount where
    /// every `lstat` is a round trip, and is logged with its job's step count.
    pub mod slow {
        use std::path::{Path, PathBuf};
        use std::sync::Mutex;
        use std::time::Duration;

        struct Slow {
            dir: PathBuf,
            per: Duration,
            stirs: Vec<Option<u64>>,
        }

        static SLOW: Mutex<Vec<Slow>> = Mutex::new(Vec::new());

        pub fn set(dir: &Path, per: Duration) {
            let dir = dir.to_path_buf();
            let stirs = Vec::new();
            SLOW.lock().unwrap().push(Slow { dir, per, stirs });
        }

        /// Ends `dir`'s slowness. Returns, for each entry read in it, the step count
        /// ([`crate::progress::Meter::stirring`]) of the job the walk ran under, None outside one.
        pub fn clear(dir: &Path) -> Vec<Option<u64>> {
            let mut slow = SLOW.lock().unwrap();
            let at = slow.iter().position(|s| s.dir == dir);
            at.map(|at| slow.remove(at).stirs).unwrap_or_default()
        }

        /// Whether each entry in `stirs` ([`clear`]) ran under a job and moved its step count.
        pub fn each_stirred(stirs: &[Option<u64>]) -> bool {
            stirs.iter().all(Option::is_some) && stirs.windows(2).all(|w| w[0] < w[1])
        }

        /// Logs `path` and sleeps the set time when it lies in a slow folder.
        pub fn crawl(path: &Path) {
            let path = &super::dead::spelled(path);
            let per = {
                let mut slow = SLOW.lock().unwrap();
                let Some(s) = slow.iter_mut().find(|s| path.starts_with(&s.dir)) else {
                    return;
                };
                (s.stirs).push(crate::progress::current().map(|m| m.stirring().0));
                s.per
            };
            std::thread::sleep(per);
        }

        /// [`crawl`] of `name` in the open folder `dir`.
        pub(crate) fn crawl_at(dir: std::os::fd::BorrowedFd, name: &std::ffi::CStr) {
            use std::os::fd::AsRawFd;
            use std::os::unix::ffi::OsStrExt;
            let dir = std::fs::read_link(format!("/proc/self/fd/{}", dir.as_raw_fd())).unwrap();
            crawl(&dir.join(std::ffi::OsStr::from_bytes(name.to_bytes())));
        }
    }
}
