//! The running programs: the user manager's `app-reprise-<id>-<suffix>.scope` cgroups
//! ([`reprisefs::scope`]), each with the processes in it, read from the cgroup tree.

use std::path::{Path, PathBuf};

/// One app scope and its processes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub unit: String,
    /// The desktop entry id it was started from, without `.desktop`.
    pub app: reprisefs::apps::AppId,
    pub pids: Vec<i32>,
}

/// The desktop entry id a Reprise or snap app scope `unit` was started from; None for any other
/// unit. snapd moves a snap's app from the scope it was launched in to one of its own.
pub fn app_of(unit: &str) -> Option<String> {
    reprisebus::peer::scope_app(unit).or_else(|| reprisebus::peer::snap_of_scope(unit))
}

/// The cgroup directory of the user manager's `app.slice`, from a `/proc/<pid>/cgroup` text of
/// a process under that manager (`0::/user.slice/.../user@1000.service/...`).
pub fn app_slice(cgroup: &str, root: &Path) -> Option<PathBuf> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        parts.push(part);
        if part.starts_with("user@") && part.ends_with(".service") {
            return Some(root.join(parts.join("/")).join("app.slice"));
        }
    }
    None
}

/// Whether a `/proc/<pid>/cgroup` text puts its process in a service unit: a user or system
/// service, a D-Bus activated one or a portal.
pub fn is_service(cgroup: &str) -> bool {
    (cgroup.lines())
        .find_map(|l| l.strip_prefix("0::"))
        .and_then(|path| path.rsplit('/').find(|p| !p.is_empty()))
        .is_some_and(|unit| unit.ends_with(".service"))
}

/// The app scopes under `slice` that still hold a process, sorted by unit.
pub fn read(slice: &Path) -> Vec<Scope> {
    let Ok(dir) = std::fs::read_dir(slice) else {
        return Vec::new();
    };
    let mut out: Vec<Scope> = dir
        .filter_map(|e| {
            let e = e.ok()?;
            let unit = e.file_name().into_string().ok()?;
            let app = reprisefs::apps::AppId::new(&app_of(&unit)?)?;
            let procs = std::fs::read_to_string(e.path().join("cgroup.procs")).ok()?;
            let pids: Vec<i32> = procs
                .lines()
                .filter_map(|l| l.trim().parse().ok())
                .collect();
            (!pids.is_empty()).then_some(Scope { unit, app, pids })
        })
        .collect();
    out.sort_by(|a, b| a.unit.cmp(&b.unit));
    out
}

/// The `app.slice` this process reads its app scopes from, through [`user_slice`] with its own
/// cgroup and uid under the cgroup2 mount.
pub fn own_slice() -> PathBuf {
    let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    // SAFETY: getuid has no failure case and touches no memory.
    let uid = unsafe { libc::getuid() };
    user_slice(&cgroup, uid, Path::new("/sys/fs/cgroup"))
}

/// The `app.slice` a process with `cgroup` running as `uid` reads its app scopes from under
/// `root`: its own user manager's, else, for a process in a login session's scope or outside
/// the user's tree, the one logind starts for `uid`, which may come only with a later login.
pub fn user_slice(cgroup: &str, uid: u32, root: &Path) -> PathBuf {
    app_slice(cgroup, root).unwrap_or_else(|| {
        root.join(format!(
            "user.slice/user-{uid}.slice/user@{uid}.service/app.slice"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scope_unit_names_its_app() {
        assert_eq!(
            app_of("app-reprise-org.kde.ark-1ax2x3.scope").as_deref(),
            Some("org.kde.ark")
        );
        assert_eq!(
            app_of("app-reprise-reprise\\x2dnotepad-1ax2x3.scope").as_deref(),
            Some("reprise-notepad")
        );
        assert_eq!(
            app_of("app-reprise-org.kde.ark-s7x1ax2x3.scope").as_deref(),
            Some("org.kde.ark")
        );
        assert_eq!(
            app_of("snap.firefox.firefox-8e9cd6a2-e943-4957-ace9-1bdf78a5316c.scope").as_deref(),
            Some("firefox_firefox"),
            "the name snapd gives the snap's desktop entry"
        );
        assert_eq!(app_of("app-reprise-firefox-.scope"), None);
        assert_eq!(app_of("app-gnome-firefox-12.scope"), None);
        assert_eq!(app_of("app-reprise-firefox-1a.service"), None);
    }

    #[test]
    fn a_process_in_a_service_unit_is_a_service() {
        let at = |path: &str| is_service(&format!("0::{path}\n"));
        assert!(at(
            "/user.slice/user-1000.slice/user@1000.service/app.slice/xdg-desktop-portal-gtk.service"
        ));
        assert!(at(
            "/user.slice/user-1000.slice/user@1000.service/app.slice/dbus-:1.2-org.gnome.Calculator@0.service"
        ));
        assert!(!at("/user.slice/user-1000.slice/session-3.scope"));
        assert!(!at(
            "/user.slice/user-1000.slice/user@1000.service/app.slice/app-reprise-x-1.scope"
        ));
        assert!(!is_service(""), "no cgroup read");
    }

    #[test]
    fn the_app_slice_sits_under_the_user_manager() {
        let cg =
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-reprise-x-1.scope\n";
        assert_eq!(
            app_slice(cg, Path::new("/sys/fs/cgroup")),
            Some(PathBuf::from(
                "/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice"
            ))
        );
        assert_eq!(
            app_slice("0::/system.slice/sshd.service\n", Path::new("/")),
            None
        );
    }

    #[test]
    fn a_process_outside_the_user_manager_reads_its_users_app_slice() {
        let root = tempfile::tempdir().unwrap();
        let slice = root
            .path()
            .join("user.slice/user-1000.slice/user@1000.service/app.slice");
        std::fs::create_dir_all(&slice).unwrap();
        let session = "0::/user.slice/user-1000.slice/session-55.scope\n";
        assert_eq!(user_slice(session, 1000, root.path()), slice);
        assert_eq!(user_slice("", 1000, root.path()), slice, "no cgroup read");
        assert_eq!(
            user_slice(session, 1001, root.path()),
            root.path()
                .join("user.slice/user-1001.slice/user@1001.service/app.slice"),
            "a manager that starts with a later login"
        );
        let own =
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-reprise-x-1.scope\n";
        assert_eq!(user_slice(own, 1001, root.path()), slice, "its own first");
    }

    #[test]
    fn scopes_group_their_processes_and_empty_ones_are_left_out() {
        let slice = tempfile::tempdir().unwrap();
        let mk = |unit: &str, procs: &str| {
            let d = slice.path().join(unit);
            std::fs::create_dir(&d).unwrap();
            std::fs::write(d.join("cgroup.procs"), procs).unwrap();
        };
        mk("app-reprise-org.kde.ark-1ax2x3.scope", "4242\n4250\n");
        mk("app-reprise-reprise\\x2dnotepad-2ax2x0.scope", "77\n");
        mk("app-reprise-gone-3ax1x0.scope", "");
        mk("dbus.service", "12\n");
        let got = read(slice.path());
        assert_eq!(
            got,
            [
                Scope {
                    unit: "app-reprise-org.kde.ark-1ax2x3.scope".into(),
                    app: reprisefs::apps::AppId::from_static("org.kde.ark"),
                    pids: vec![4242, 4250],
                },
                Scope {
                    unit: "app-reprise-reprise\\x2dnotepad-2ax2x0.scope".into(),
                    app: reprisefs::apps::AppId::from_static("reprise-notepad"),
                    pids: vec![77],
                },
            ]
        );
    }
}
