//! What a test does inside the session [`crate::test_session`] gives its binary: icons, scratch
//! folders, a process of its own and a mount that does not answer.

use crate::testbus::CEILING;
pub use reprisexdg::testsession::dir;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// The icon and cursor theme for preview tests to draw, put in the session's data folder at the
/// first call.
pub fn icons() -> &'static str {
    static THEME: OnceLock<&str> = OnceLock::new();
    THEME.get_or_init(|| {
        let name = "reprise-fixture";
        fixture_theme(&dir().join("share/icons").join(name));
        name
    })
}

const FIXTURE: &str = "crates/reprisebus/tests/fixtures/icons/reprise-fixture";

/// The checkout's [`FIXTURE`]: above the crate cargo names to the running test, as cargo reuses
/// a unit compiled in another checkout and nextest runs an archive moved to another, else the
/// one reprisebus was compiled in.
fn fixture() -> Option<PathBuf> {
    let running = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
    let compiled = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    (running.iter().chain([&compiled]))
        .flat_map(|d| d.ancestors())
        .map(|d| d.join(FIXTURE))
        .find(|d| d.is_dir())
}

fn fixture_theme(theme: &Path) {
    let _ = std::fs::create_dir_all(theme);
    let entries = fixture().and_then(|d| std::fs::read_dir(d).ok());
    for entry in entries.into_iter().flatten().flatten() {
        let _ = std::os::unix::fs::symlink(entry.path(), theme.join(entry.file_name()));
    }
}

/// Set in the process that runs one test for [`alone`].
const ALONE: &str = "REPRISE_TEST_ALONE";

/// True in a process that runs the calling test and no other. Else starts one, with what `set`
/// gives it, fails unless the test passes there within [`CEILING`], and is false.
#[track_caller]
pub fn alone(set: impl FnOnce(&mut Command)) -> bool {
    run_again(&[], set)
}

/// [`alone`] under German, whose messages are `files` (domain and text): a domain is read once.
#[track_caller]
pub fn alone_in_german(files: &[(&str, &str)]) -> bool {
    alone(|c| {
        let root = dir().join(std::thread::current().name().expect("a test's own thread"));
        for (domain, text) in files {
            root.file(format!("de/{domain}.ftl"), text);
        }
        c.env("REPRISE_LOCALE_DIR", root).env("REPRISE_TEST_LOCALE", "1");
        c.env("LC_ALL", "de_XX").env_remove("LANGUAGE");
    })
}

/// [`alone`] as root of a user and mount namespace of its own, for a [`StoppedMount`]; false, as
/// [`no_mounts`] reports, where the host allows no namespace or no FUSE mount.
#[track_caller]
pub fn alone_with_mounts() -> bool {
    // Without `--fork`, unshare becomes the test, so killing the child kills the test.
    const UNSHARE: [&str; 4] = ["unshare", "--user", "--map-root-user", "--mount"];
    if std::env::var_os(ALONE).is_some() {
        let mounted = StoppedMount::try_over(&dir().folder("probe"), c"stopped");
        return mounted.map_err(|e| no_mounts(&format!("no FUSE mount here: {e}"))).is_ok();
    }
    let probe = Command::new(UNSHARE[0]).args(&UNSHARE[1..]).arg("true").status();
    if !probe.is_ok_and(|s| s.success()) {
        no_mounts("no user and mount namespace here");
        return false;
    }
    run_again(&UNSHARE, |_| ())
}

/// A new empty folder at each call, also for the same `name`. It goes with the session.
#[track_caller]
pub fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    dir().folder(format!("scratch/{name}-{}", NEXT.fetch_add(1, Relaxed)))
}

#[track_caller]
fn run_again(wrap: &[&str], set: impl FnOnce(&mut Command)) -> bool {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    if std::env::var_os(ALONE).is_some() {
        return true;
    }
    let name = std::thread::current().name().expect("a test's own thread").to_string();
    std::fs::create_dir_all(dir()).unwrap();
    let said = dir().join(format!("alone-{}", NEXT.fetch_add(1, Relaxed)));
    let out = File::create(&said).unwrap();
    let exe = std::env::current_exe().unwrap().into_os_string();
    let mut words = wrap.iter().map(Into::into).chain([exe]);
    let mut command = Command::new(words.next().unwrap());
    command.args(words).args(["--exact", &name, "--quiet", "--nocapture"]);
    command.env(ALONE, "1").stdout(out.try_clone().unwrap()).stderr(out);
    set(&mut command);
    let mut child = command.spawn().unwrap();
    let end = Instant::now() + CEILING;
    while child.try_wait().unwrap().is_none() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = child.kill();
    let status = child.wait().unwrap();
    let said = String::from_utf8_lossy(&std::fs::read(said).unwrap()).into_owned();
    assert!(status.success() && said.contains("1 passed"), "{name} alone, {status}:\n{said}");
    for skip in said.lines().filter(|l| l.contains("skipped: ")) {
        past_capture(skip);
    }
    false
}

/// Reports a test that gets no mount of its own here: fails it where `REPRISE_TEST_MOUNTS` is set
/// to anything but 0.
#[track_caller]
fn no_mounts(why: &str) {
    let required = std::env::var_os("REPRISE_TEST_MOUNTS").is_some_and(|v| v != "0");
    assert!(!required, "{why}, and REPRISE_TEST_MOUNTS is set");
    past_capture(&format!("skipped: {why}"));
}

/// Prints `line` where a passing run's log shows it too.
fn past_capture(line: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{line}");
}

/// Files and folders of a test below its temp folder, made with the folders above them.
pub trait TestDir: AsRef<Path> {
    #[track_caller]
    fn file(&self, name: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.as_ref().join(name);
        self.folder(path.parent().unwrap());
        std::fs::write(&path, bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        path
    }

    #[track_caller]
    fn folder(&self, name: impl AsRef<Path>) -> PathBuf {
        let path = self.as_ref().join(name);
        std::fs::create_dir_all(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        path
    }
}

impl<T: AsRef<Path> + ?Sized> TestDir for T {}

/// A FUSE mount over a folder that never answers, like a stopped network mount: a call under it
/// blocks until the drop, which fails the call with `ENOTCONN`. Later calls reach the folder.
pub struct StoppedMount {
    dir: CString,
    device: Option<File>,
}

impl StoppedMount {
    /// Behind [`alone_with_mounts`].
    #[track_caller]
    pub fn over(dir: &Path) -> StoppedMount {
        StoppedMount::try_over(dir, c"stopped").unwrap()
    }

    /// A share whose `stat`s the kernel remembers for an hour while `len` has one digit. On the
    /// server `len` is the length of every file, its last digit the folder's time and only name.
    #[track_caller]
    pub fn remembered(dir: &Path, len: Arc<AtomicU64>) -> StoppedMount {
        let mount = StoppedMount::try_over(dir, c"http://nas/").unwrap();
        let device = mount.device.as_ref().unwrap().try_clone().unwrap();
        std::thread::spawn(move || serve(device, &len));
        mount
    }

    fn try_over(dir: &Path, source: &CStr) -> std::io::Result<StoppedMount> {
        use std::os::{fd::AsRawFd, unix::ffi::OsStrExt};
        let device = File::options().read(true).write(true).open("/dev/fuse")?;
        let dir = CString::new(dir.as_os_str().as_bytes())?;
        let options = format!("fd={},rootmode=40000,user_id=0,group_id=0\0", device.as_raw_fd());
        let (name, kind, options) = (source.as_ptr(), c"fuse".as_ptr(), options.as_ptr());
        // SAFETY: every pointer is a NUL-terminated string that outlives the call.
        match unsafe { libc::mount(name, dir.as_ptr(), kind, 0, options.cast()) } {
            0 => Ok(StoppedMount { dir, device: Some(device) }),
            _ => Err(std::io::Error::last_os_error()),
        }
    }

    /// Ends its server and keeps the mount: every call at it fails with `ENOTCONN`.
    pub fn die(&mut self) {
        self.device = None;
    }
}

/// The server of [`StoppedMount::remembered`], until the unmount: the FUSE protocol, whose structs
/// are written as words of 64 bits.
fn serve(mut device: File, len: &AtomicU64) {
    use std::io::{Read, Write};
    const HOUR: u64 = 3600;
    const FILE: u64 = 2;
    let mut ask = [0; 1 << 16];
    while device.read(&mut ask).is_ok() {
        let word = |i: usize| u64::from_ne_bytes(ask[i * 8..][..8].try_into().unwrap());
        let (opcode, unique, node) = (word(0) >> 32, word(1), word(2));
        let len = len.load(Relaxed);
        let valid = if len < 10 { HOUR } else { 0 };
        let attr = |node| {
            let mode = if node == FILE { libc::S_IFREG | 0o644 } else { libc::S_IFDIR | 0o755 };
            [node, len, 0, 0, len % 10, 0, 0, u64::from(mode) << 32, 1, 0, 0]
        };
        let answer = match opcode {
            // LOOKUP
            1 => [&[FILE, 0, valid, valid, 0], &attr(FILE)[..]].concat(),
            // FORGET
            2 => continue,
            // GETATTR
            3 => [&[valid, 0], &attr(node)[..]].concat(),
            // INIT, version 7.31
            26 => vec![7 | 31 << 32, 0, 4096 << 32, 1, 0, 0, 0, 0],
            // OPENDIR
            27 => vec![0, 0],
            // READDIR, from the start
            28 if word(6) == 0 => {
                let name = u64::from_ne_bytes([b'0' + (len % 10) as u8, 0, 0, 0, 0, 0, 0, 0]);
                vec![FILE, 1, 1 | u64::from(libc::DT_REG) << 32, name]
            }
            _ => Vec::new(),
        };
        let error = if answer.is_empty() && opcode != 28 { -libc::ENOSYS } else { 0 };
        let size = 16 + 8 * answer.len() as u64;
        let answer = [&[size | u64::from(error as u32) << 32, unique], &answer[..]].concat();
        let bytes: Vec<u8> = answer.iter().flat_map(|word| word.to_ne_bytes()).collect();
        let _ = device.write_all(&bytes);
    }
}

impl Drop for StoppedMount {
    fn drop(&mut self) {
        use std::{os::unix::ffi::OsStrExt, ptr::null};
        // Off the folder first: the forced unmount fails every call at the mount before it is gone.
        let aside = CString::new(dir().folder("unmounting").as_os_str().as_bytes()).unwrap();
        let (from, to) = (self.dir.as_ptr(), aside.as_ptr());
        // SAFETY: both paths are NUL-terminated and outlive the calls; MS_MOVE reads no more.
        let moved = unsafe { libc::mount(from, to, null(), libc::MS_MOVE, null()) };
        assert_eq!(moved, 0, "{}", std::io::Error::last_os_error());
        // MNT_FORCE, as a child waiting on its exec may hold a copy of the device.
        // SAFETY: as above.
        unsafe { libc::umount2(to, libc::MNT_FORCE | libc::MNT_DETACH) };
    }
}

#[cfg(test)]
crate::test_session!();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_has_the_fixture_icons_and_no_bus() {
        let fixture = dir().join("share/icons").join(icons());
        assert!(fixture.join("index.theme").is_file());
        assert!(
            fixture.join("32x32/apps/system-run.png").is_file(),
            "the fixture icons reach reprisekit's art"
        );
        let pointers = std::fs::read_dir(fixture.join("cursors")).unwrap().count();
        let default = std::fs::read(fixture.join("cursors/default")).unwrap();
        assert_eq!(
            (pointers, &default[..4], default.len()),
            (13, &b"Xcur"[..], 16 + 12 + 36 + 32 * 32 * 4),
            "one 32 px XCursor pointer per preview role"
        );
        assert!(zbus::block_on(zbus::Connection::system()).is_err());
        assert!(zbus::block_on(zbus::Connection::session()).is_err());
    }
}
