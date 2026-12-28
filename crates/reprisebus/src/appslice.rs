//! The cgroups of a user's running programs: the units under the `app.slice` of its user manager.

use std::path::{Path, PathBuf};

use crate::peer::{flatpak_scope_app, scope_app, snap_of_scope};

/// The desktop entry id a Reprise or snap app scope `unit` was started from. snapd moves a snap's
/// app from the scope it was launched in to one of its own.
pub fn app_of(unit: &str) -> Option<String> {
    scope_app(unit).or_else(|| snap_of_scope(unit))
}

/// The snap's instance name.
pub fn snap_of(unit: &str) -> Option<&str> {
    snap_of_scope(unit)?;
    Some(unit.strip_prefix("snap.")?.split_once('.')?.0)
}

/// `known` gets the path under `slice` of each unit that holds a process, and the desktop entry id
/// (no `.desktop`) of the program Reprise, snapd or Flatpak runs in it.
pub fn running<T>(slice: &Path, known: impl Fn(&str, &str) -> Option<T>) -> Vec<T> {
    let names = |dir: &Path| {
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        entries.filter_map(|e| e.file_name().into_string().ok())
    };
    // systemd 263 puts a Flatpak's scope into a slice of its app.
    let units = names(slice).flat_map(|name| {
        let inside = name.starts_with("app-") && name.ends_with(".slice");
        match inside {
            true => names(&slice.join(&name)).map(|unit| format!("{name}/{unit}")).collect(),
            false => vec![name],
        }
    });
    let holds_a_process = |unit: &Path| {
        let events = std::fs::read_to_string(unit.join("cgroup.events"));
        events.is_ok_and(|t| t.lines().any(|l| l == "populated 1"))
    };
    units
        .filter_map(|unit| {
            let name = unit.rsplit('/').next()?;
            let app = app_of(name).or_else(|| flatpak_scope_app(name))?;
            known(&unit, &app).filter(|_| holds_a_process(&slice.join(&unit)))
        })
        .collect()
}

/// The processes in scope `unit` under `slice`; None when they cannot be read, as once the scope
/// is gone.
pub fn pids(slice: &Path, unit: &str) -> Option<Vec<i32>> {
    let procs = std::fs::read_to_string(slice.join(unit).join("cgroup.procs")).ok()?;
    let pids = procs.lines().filter_map(|l| l.trim().parse().ok());
    Some(pids.collect())
}

/// From a `/proc/<pid>/cgroup` text of a process under a user manager
/// (`0::/user.slice/.../user@1000.service/...`).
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

pub fn own_slice() -> PathBuf {
    let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let uid = rustix::process::getuid().as_raw();
    user_slice(&cgroup, uid, Path::new("/sys/fs/cgroup"))
}

/// The `app.slice` under `root` of the process's own user manager, else (a login session's scope,
/// or outside the user's tree) of the one logind starts for `uid`, which may come only later.
pub fn user_slice(cgroup: &str, uid: u32, root: &Path) -> PathBuf {
    app_slice(cgroup, root).unwrap_or_else(|| {
        root.join(format!("user.slice/user-{uid}.slice/user@{uid}.service/app.slice"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsession::TestDir as _;

    #[test]
    fn a_scope_unit_names_its_app() {
        assert_eq!(app_of("app-reprise-org.kde.ark-1ax2x3.scope").as_deref(), Some("org.kde.ark"));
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
    fn the_app_slice_sits_under_the_user_manager() {
        let cg =
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-reprise-x-1.scope\n";
        assert_eq!(
            app_slice(cg, Path::new("/sys/fs/cgroup")),
            Some(PathBuf::from(
                "/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice"
            ))
        );
        assert_eq!(app_slice("0::/system.slice/sshd.service\n", Path::new("/")), None);
    }

    #[test]
    fn a_process_outside_the_user_manager_reads_its_users_app_slice() {
        let root = tempfile::tempdir().unwrap();
        let slice = root.path().join("user.slice/user-1000.slice/user@1000.service/app.slice");
        std::fs::create_dir_all(&slice).unwrap();
        let session = "0::/user.slice/user-1000.slice/session-55.scope\n";
        assert_eq!(user_slice(session, 1000, root.path()), slice);
        assert_eq!(user_slice("", 1000, root.path()), slice, "no cgroup read");
        assert_eq!(
            user_slice(session, 1001, root.path()),
            root.path().join("user.slice/user-1001.slice/user@1001.service/app.slice"),
            "a manager that starts with a later login"
        );
        let own =
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-reprise-x-1.scope\n";
        assert_eq!(user_slice(own, 1001, root.path()), slice, "its own first");
    }

    #[test]
    fn a_program_runs_while_a_scope_of_it_holds_a_process() {
        let slice = tempfile::tempdir().unwrap();
        for (unit, populated) in [
            ("app-reprise-xfce4\\x2dterminal-1ax2x3.scope", 1),
            ("app-reprise-org.kde.ark-1ax2x3.scope", 0),
            ("app-flatpak-com.github.tchx84.Flatseal-4242.scope", 1),
            ("app-org.example.Calc.slice/app-flatpak-org.example.Calc-77.scope", 1),
            ("app-org.example.Shut.slice/app-flatpak-org.example.Shut-78.scope", 0),
            (
                "snap.gnome-characters.gnome-characters-8e9cd6a2-e943-4957-ace9-1bdf78a5316c.scope",
                1,
            ),
            ("dbus.service", 1),
        ] {
            let dir = slice.path().join(unit);
            std::fs::create_dir_all(&dir).unwrap();
            let events = format!("populated {populated}\nfrozen 0\n");
            std::fs::write(dir.join("cgroup.events"), events).unwrap();
        }
        let mut apps = running(slice.path(), |unit, app| {
            assert!(slice.path().join(unit).is_dir());
            Some((app.to_string(), snap_of(unit).map(String::from)))
        });
        apps.sort();
        let plain = |app: &str| (app.to_string(), None);
        assert_eq!(
            apps,
            [
                plain("com.github.tchx84.Flatseal"),
                ("gnome-characters_gnome-characters".into(), Some("gnome-characters".into())),
                plain("org.example.Calc"),
                plain("xfce4-terminal"),
            ],
            "nothing is in the scopes of org.kde.ark and org.example.Shut"
        );
        assert!(running(&slice.path().join("none"), |_, _| Some(())).is_empty());
    }

    #[test]
    fn a_scopes_processes_are_those_it_holds_when_read_and_none_once_it_is_gone() {
        let slice = tempfile::tempdir().unwrap();
        let unit = "app-reprise-org.kde.ark-1ax2x3.scope";
        let dir = slice.folder(unit);
        dir.file("cgroup.procs", "4242\n");
        assert_eq!(pids(slice.path(), unit), Some(vec![4242]));
        dir.file("cgroup.procs", "4242\n4250\n");
        assert_eq!(pids(slice.path(), unit), Some(vec![4242, 4250]));
        dir.file("cgroup.procs", "");
        assert_eq!(pids(slice.path(), unit), Some(Vec::new()));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(pids(slice.path(), unit), None);
    }
}
