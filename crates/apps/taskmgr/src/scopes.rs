//! The running programs: the user manager's `app-reprise-<id>-<suffix>.scope` cgroups
//! ([`reprisefs::scope`]), each with the processes in it, read from the cgroup tree.

use std::path::Path;

pub use reprisebus::appslice::{app_of, own_slice};

/// One app scope and its processes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub unit: String,
    /// The desktop entry id it was started from, without `.desktop`.
    pub app: reprisefs::apps::AppId,
    pub pids: Vec<i32>,
}

/// Whether a `/proc/<pid>/cgroup` text puts its process in a service unit: a user or system
/// service, a D-Bus activated one or a portal.
pub fn is_service(cgroup: &str) -> bool {
    (cgroup.lines())
        .find_map(|l| l.strip_prefix("0::"))
        .and_then(|path| path.rsplit('/').find(|p| !p.is_empty()))
        .is_some_and(|unit| unit.ends_with(".service"))
}

/// The processes in scope `unit` under `slice`; None when they cannot be read, as once the scope
/// is gone.
pub fn pids(slice: &Path, unit: &str) -> Option<Vec<i32>> {
    let procs = std::fs::read_to_string(slice.join(unit).join("cgroup.procs")).ok()?;
    let pids = procs.lines().filter_map(|l| l.trim().parse().ok());
    Some(pids.collect())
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
            let pids = pids(slice, &unit)?;
            (!pids.is_empty()).then_some(Scope { unit, app, pids })
        })
        .collect();
    out.sort_by(|a, b| a.unit.cmp(&b.unit));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_scopes_processes_are_those_it_holds_when_read_and_none_once_it_is_gone() {
        let slice = tempfile::tempdir().unwrap();
        let unit = "app-reprise-org.kde.ark-1ax2x3.scope";
        let dir = slice.path().join(unit);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("cgroup.procs"), "4242\n").unwrap();
        assert_eq!(pids(slice.path(), unit), Some(vec![4242]));
        std::fs::write(dir.join("cgroup.procs"), "4242\n4250\n").unwrap();
        assert_eq!(pids(slice.path(), unit), Some(vec![4242, 4250]));
        std::fs::write(dir.join("cgroup.procs"), "").unwrap();
        assert_eq!(pids(slice.path(), unit), Some(Vec::new()));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(pids(slice.path(), unit), None);
    }
}
