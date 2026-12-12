//! A restart or log off the running session needs that no install here asked for: a kernel
//! package update removed the running kernel's modules folder, a package left
//! `/run/reboot-required`, or the installed Reprise is not the version this session runs, which
//! logging off and back on is enough for.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use inotify::{EventMask, Inotify, WatchMask};

/// Where to look, the running kernel's release (`uname -r`) and the session's Reprise version
/// included.
#[derive(Clone, Debug)]
pub struct Paths {
    pub modules: PathBuf,
    pub release: String,
    pub flag: PathBuf,
    /// The packages that asked for the restart, one per line, beside `flag`.
    pub pkgs: PathBuf,
    /// The installed `reprise`, whose `--version` is compared with `session`: the file the
    /// session's compositor started from ([`reprisefs::sysinfo::EXE_ENV`]), else the one on PATH.
    pub installed: PathBuf,
    /// The version the session's compositor runs ([`reprisefs::sysinfo::VERSION_ENV`]); none
    /// outside a Reprise session.
    pub session: Option<String>,
}

/// Why a restart is due.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    System,
    /// Reprise was upgraded: the session runs the old programs until it logs off.
    Reprise,
}

impl Paths {
    pub fn system() -> Option<Paths> {
        let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").ok()?;
        Some(Paths {
            modules: "/usr/lib/modules".into(),
            release: release.trim().to_string(),
            flag: "/run/reboot-required".into(),
            pkgs: "/run/reboot-required.pkgs".into(),
            installed: std::env::var_os(reprisefs::sysinfo::EXE_ENV)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .or_else(|| reprisefs::autostart::find_program("reprise"))
                .unwrap_or_else(|| "/usr/bin/reprise".into()),
            session: std::env::var(reprisefs::sysinfo::VERSION_ENV)
                .ok()
                .filter(|v| !v.is_empty()),
        })
    }

    pub fn due(&self) -> Option<Due> {
        if modules_gone(&self.modules, &self.release) {
            return Some(Due::System);
        }
        if self.flag.exists() && !only_reprise_asked(&self.pkgs) {
            return Some(Due::System);
        }
        let session = self.session.as_deref()?;
        match installed_version(&self.installed) {
            Some(v) if v != session => Some(Due::Reprise),
            _ => None,
        }
    }
}

/// The name older Reprise packages wrote into `reboot-required.pkgs` on an upgrade, which the
/// version check covers.
const PACKAGE: &str = "reprise";

fn only_reprise_asked(pkgs: &Path) -> bool {
    let pkgs = std::fs::read_to_string(pkgs).unwrap_or_default();
    let mut named = pkgs.lines().map(str::trim).filter(|l| !l.is_empty());
    named.next() == Some(PACKAGE) && named.all(|p| p == PACKAGE)
}

/// How long `reprise --version` may take before the installed version counts as unknown.
const VERSION_WAIT: Duration = Duration::from_secs(5);

/// The version `reprise --version` prints after the program's name, as the compositor exports
/// it; none while the binary is mid-install, missing or silent.
fn installed_version(bin: &Path) -> Option<String> {
    // A test's stand-in is a script read by sh: running a file this process just wrote can fail
    // with ETXTBSY while another test thread forks.
    let mut cmd = match cfg!(test) {
        true => {
            let mut c = Command::new("sh");
            c.arg(bin);
            c
        }
        false => Command::new(bin),
    };
    let mut child = cmd
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + VERSION_WAIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let mut out = String::new();
    child
        .stdout
        .take()?
        .take(256)
        .read_to_string(&mut out)
        .ok()?;
    let version = out.trim().strip_prefix("reprise ")?;
    status.success().then(|| version.to_string())
}

/// The release's folder is missing while another kernel's is there: a modules folder with no
/// kernel in it is a system that keeps none.
fn modules_gone(modules: &Path, release: &str) -> bool {
    !modules.join(release).is_dir()
        && std::fs::read_dir(modules)
            .is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| e.path().is_dir())))
}

/// Calls `changed` with the restart due, at once and then each time that changes; returns only
/// when inotify fails.
pub fn watch(paths: &Paths, mut changed: impl FnMut(Option<Due>)) -> io::Result<()> {
    let mut inotify = Inotify::init()?;
    // CLOSE_WRITE for a package list appended to in place.
    let mask = WatchMask::CREATE
        | WatchMask::DELETE
        | WatchMask::MOVED_FROM
        | WatchMask::MOVED_TO
        | WatchMask::CLOSE_WRITE;
    let modules = inotify.watches().add(&paths.modules, mask);
    if let Err(e) = &modules {
        log::info!("{} is not watched: {e}", paths.modules.display());
    }
    // A package replaces the binary by a rename or by writing it in place.
    let mut names = Vec::new();
    for path in [&paths.flag, &paths.pkgs, &paths.installed] {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            continue;
        };
        match inotify.watches().add(dir, mask) {
            Ok(wd) => names.push((wd, name.to_os_string())),
            Err(e) => log::info!("{} is not watched: {e}", dir.display()),
        }
    }
    let mut due = paths.due();
    changed(due);
    let mut buf = [0u8; 4096];
    loop {
        let events = match inotify.read_events_blocking(&mut buf) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        // Of the busy `/run` and `/usr/bin`, only the watched files' names count.
        let relevant = events.into_iter().any(|e| {
            !e.mask.contains(EventMask::IGNORED)
                && (modules.as_ref().is_ok_and(|m| *m == e.wd)
                    || e.name
                        .is_some_and(|n| names.iter().any(|(wd, m)| *wd == e.wd && m == n)))
        });
        if relevant {
            let now = paths.due();
            if now != due {
                due = now;
                changed(due);
            }
        }
    }
}

pub fn boot_id() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// The restart balloon's once-a-boot mark, kept across logins: `$XDG_STATE_HOME/reprise/restart-notice`
/// holds the boot id it was last shown in.
pub fn mark_path() -> PathBuf {
    reprisexdg::state_home()
        .unwrap_or_default()
        .join("reprise")
        .join("restart-notice")
}

/// Whether boot `boot` has not had the balloon yet; it has once this returns.
pub fn first_this_boot(mark: &Path, boot: &str) -> bool {
    if std::fs::read_to_string(mark).is_ok_and(|s| s.trim() == boot) {
        return false;
    }
    if let Some(dir) = mark.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(mark, format!("{boot}\n")) {
        log::warn!("cannot write {}: {e}", mark.display());
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("reprise-restart-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["modules", "run", "bin"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        dir
    }

    /// A session on 0.2.0 (abc) with that version installed.
    fn paths(dir: &Path) -> Paths {
        let p = Paths {
            modules: dir.join("modules"),
            release: "6.17.1-1".into(),
            flag: dir.join("run/reboot-required"),
            pkgs: dir.join("run/reboot-required.pkgs"),
            installed: dir.join("bin/reprise"),
            session: Some("0.2.0 (abc)".into()),
        };
        install(&p, "0.2.0 (abc)");
        p
    }

    /// Replaces the installed `reprise` by a rename, as dpkg does.
    fn install(p: &Paths, version: &str) {
        let new = p.installed.with_extension("new");
        std::fs::write(&new, format!("echo 'reprise {version}'\n")).unwrap();
        std::fs::rename(&new, &p.installed).unwrap();
    }

    #[test]
    fn a_restart_is_due_once_the_running_kernels_modules_are_gone() {
        let dir = scratch("due");
        let p = paths(&dir);
        assert_eq!(p.due(), None, "no kernel's modules at all");
        std::fs::create_dir(p.modules.join("6.17.1-1")).unwrap();
        assert_eq!(p.due(), None, "the running kernel's are there");
        std::fs::create_dir(p.modules.join("6.12.9-lts")).unwrap();
        assert_eq!(p.due(), None, "a second kernel installed beside it");
        std::fs::remove_dir(p.modules.join("6.17.1-1")).unwrap();
        assert_eq!(p.due(), Some(Due::System), "only another kernel's are left");
        std::fs::create_dir(p.modules.join("6.17.1-1")).unwrap();
        std::fs::write(&p.flag, "").unwrap();
        assert_eq!(p.due(), Some(Due::System), "the flag file");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_session_older_than_the_installed_reprise_is_due_a_log_off() {
        let dir = scratch("older");
        let p = paths(&dir);
        std::fs::create_dir(p.modules.join("6.17.1-1")).unwrap();
        assert_eq!(p.due(), None, "the session runs the installed version");
        install(&p, "0.2.0 (def)");
        assert_eq!(p.due(), Some(Due::Reprise), "a new build installed");
        let fresh = Paths {
            session: Some("0.2.0 (def)".into()),
            ..p.clone()
        };
        assert_eq!(fresh.due(), None, "a session started after the upgrade");
        let elsewhere = Paths {
            session: None,
            ..p.clone()
        };
        assert_eq!(elsewhere.due(), None, "not a Reprise session");
        std::fs::remove_file(&p.installed).unwrap();
        assert_eq!(p.due(), None, "no reprise installed");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn another_packages_flag_is_due_a_restart_in_a_current_session() {
        let dir = scratch("pkgs");
        let p = paths(&dir);
        std::fs::create_dir(p.modules.join("6.17.1-1")).unwrap();
        std::fs::write(&p.flag, "").unwrap();
        std::fs::write(&p.pkgs, "linux-firmware\n").unwrap();
        assert_eq!(p.due(), Some(Due::System));
        std::fs::write(&p.pkgs, "").unwrap();
        assert_eq!(p.due(), Some(Due::System), "no package named");
        std::fs::write(&p.pkgs, "reprise\nlinux-firmware\n").unwrap();
        assert_eq!(p.due(), Some(Due::System), "another package asked too");
        std::fs::write(&p.pkgs, "reprise\n").unwrap();
        assert_eq!(p.due(), None, "only reprise is named: the versions decide");
        install(&p, "0.2.0 (def)");
        assert_eq!(p.due(), Some(Due::Reprise));
        std::fs::remove_dir(p.modules.join("6.17.1-1")).unwrap();
        std::fs::create_dir(p.modules.join("6.17.2-1")).unwrap();
        assert_eq!(p.due(), Some(Due::System), "the kernel went too");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A kernel update empties the running release's folder, removes it, then makes the new one.
    #[test]
    fn the_watch_tells_of_a_kernel_update_a_flag_file_and_a_reprise_upgrade() {
        let dir = scratch("watch");
        let p = paths(&dir);
        let old = p.modules.join("6.17.1-1");
        std::fs::create_dir_all(old.join("kernel")).unwrap();
        std::fs::write(old.join("kernel/a.ko"), "").unwrap();
        let (tx, rx) = channel();
        let watched = p.clone();
        std::thread::spawn(move || watch(&watched, |due| tx.send(due).unwrap()));
        let next = || rx.recv_timeout(Duration::from_secs(5));
        assert_eq!(next(), Ok(None));

        std::fs::write(dir.join("run/unrelated"), "").unwrap();
        std::fs::remove_dir_all(&old).unwrap();
        std::fs::create_dir(p.modules.join("6.17.2-1")).unwrap();
        assert_eq!(next(), Ok(Some(Due::System)));
        std::fs::create_dir(p.modules.join("6.17.2-1/kernel")).unwrap();
        std::fs::write(&p.flag, "").unwrap();
        std::fs::create_dir(&old).unwrap();
        std::fs::remove_file(&p.flag).unwrap();
        assert_eq!(next(), Ok(None), "the release is back and the flag gone");
        install(&p, "0.2.0 (def)");
        assert_eq!(next(), Ok(Some(Due::Reprise)), "a new build installed");
        std::fs::write(&p.pkgs, "systemd\n").unwrap();
        std::fs::write(&p.flag, "").unwrap();
        assert_eq!(next(), Ok(Some(Due::System)), "another package's flag");
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_balloon_is_due_once_a_boot() {
        let dir = scratch("mark");
        let mark = dir.join("state/reprise/restart-notice");
        assert!(first_this_boot(&mark, "boot-a"));
        assert!(
            !first_this_boot(&mark, "boot-a"),
            "a second login in that boot"
        );
        assert!(first_this_boot(&mark, "boot-b"), "after a restart");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
