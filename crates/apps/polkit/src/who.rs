//! The box's first line: which program asks. A program of the person can pass as another that is
//! installed, by joining its scope or running it after it asked. Of its own it can show only a path
//! outside the system's folders, which the line says, and a Flatpak app's ID.

use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use reprisefs::flatpak::valid_app_id;
use reprisefs::listing::statx;
use reprisekit::person::printable;
use reprisekit::tr;

use crate::taskmgr::{euid, root_parent};

/// Characters of a name or an app id that the box shows.
const NAME_MAX: usize = 40;
const PATH_MAX: usize = 160;
/// Root-owned, unlike the user's directory and `XDG_DATA_DIRS`.
const SYSTEM_APPS: [&str; 2] = ["usr/share/applications", "usr/local/share/applications"];
/// Where only an administrator puts programs.
const INSTALLED: [&str; 4] = ["usr", "opt", "snap", "var/lib/snapd/snap"];

/// `caller` has polkit check `subject`, as polkitd names both; `flatpak` is the app id from
/// [`crate::agent::flatpak_app`]. Tests have a `root` of their own.
pub fn line(
    root: &Path,
    caller: Option<u32>,
    subject: Option<u32>,
    flatpak: Option<&str>,
) -> String {
    if let Some(app) = flatpak.filter(|app| valid_app_id(app)) {
        return tr!("polkit-asked-by-flatpak", app = printable(app, NAME_MAX));
    }
    let proc = &root.join("proc");
    match own_caller(proc, caller).or(subject).and_then(|pid| Some((pid, program_file(proc, pid)?)))
    {
        Some((pid, file)) if INSTALLED.iter().any(|dir| file.starts_with(root.join(dir))) => {
            // What a launcher starts can be pkexec itself, whose parent is then the launcher.
            let pkexec = caller.filter(|&c| root_parent(proc, c) == Some(pid));
            let name = program_name(root, pid, pkexec.unwrap_or(pid), &file);
            tr!("polkit-asked-by", program = printable(&name, NAME_MAX))
        }
        Some((_, file)) => {
            tr!("polkit-asked-by-own", path = printable(&file.to_string_lossy(), PATH_MAX))
        }
        None => tr!("polkit-asked-by-unknown"),
    }
}

/// The `caller` that is a program of the person. It may name any other as the subject
/// (`pkcheck -p`), so it is who asks.
pub fn own_caller(proc: &Path, caller: Option<u32>) -> Option<u32> {
    let me = rustix::process::getuid().as_raw();
    caller.filter(|&c| euid(proc, c) == Some(me))
}

/// None when the file is on another mount than the folder of its path here: in a mount namespace of
/// its own a program can give its file any path.
fn program_file(proc: &Path, pid: u32) -> Option<PathBuf> {
    let mut held = std::fs::OpenOptions::new();
    let held = held.read(true).custom_flags(libc::O_PATH).open(proc.join(format!("{pid}/exe")));
    let held = held.ok()?;
    let fd = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    let file = fd.read_link().ok()?;
    let mount = |p| Some(statx(p, libc::AT_STATX_DONT_SYNC, libc::STATX_MNT_ID)?.stx_mnt_id);
    (mount(&fd)? == mount(file.parent()?)?).then_some(file)
}

/// The desktop entry's name of the Reprise program `pid` runs or of the app scope `scoped` is in,
/// else the name of `file`.
fn program_name(root: &Path, pid: u32, scoped: u32, file: &Path) -> String {
    let own = i32::try_from(pid).ok().and_then(reprisefs::multicall::program_of);
    let scope = || {
        let cgroup = std::fs::read_to_string(root.join(format!("proc/{scoped}/cgroup"))).ok()?;
        entry_name(root, &cgroup.trim_end().split('/').find_map(reprisebus::peer::scope_app)?)
    };
    let file = || {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        name.strip_suffix(" (deleted)").unwrap_or(&name).to_owned()
    };
    own.and_then(|own| entry_name(root, own)).or_else(scope).unwrap_or_else(file)
}

fn entry_name(root: &Path, id: &str) -> Option<String> {
    use reprisefs::apps::{DesktopId, find_file_in, parse_desktop_any, read_desktop_file};
    let id = DesktopId::named(id)?;
    let text =
        read_desktop_file(&find_file_in(&SYSTEM_APPS.map(|dir| root.join(dir)), &id)?).ok()?;
    Some(parse_desktop_any(&text, &id)?.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;
    use std::os::unix::fs::symlink;

    /// Above `pid_max`, so that none runs.
    const ASKER: u32 = 5_000_001;
    const OTHER: u32 = 5_000_002;
    const CHECKER: u32 = 5_000_003;

    fn process(root: &Path, pid: u32, uid: u32, parent: u32, exe: &str, unit: &str) {
        let dir = root.folder(format!("proc/{pid}"));
        symlink(root.join(exe), dir.join("exe")).unwrap();
        dir.file("cgroup", format!("0::/user.slice/app.slice/{unit}\n"));
        dir.file("status", format!("PPid:\t{parent}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n"));
    }

    #[test]
    fn the_first_line_names_who_asks() {
        let root = &std::env::temp_dir().join(format!("reprise-polkit-who-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(root);
        let entry = "[Desktop Entry]\nType=Application\nName=GParted\nExec=gparted\n";
        root.file("usr/share/applications/gparted.desktop", entry);
        let me = rustix::process::getuid().as_raw();
        let bash = "usr/bin/bash";
        let gparted = "app-reprise-gparted-s2x1.scope";
        let (daemon, other) = ("usr/lib/daemon", "usr/bin/other");
        for exe in [
            bash,
            "usr/bin/foot (deleted)",
            "snap/code/1/code",
            "home/a/GParted",
            daemon,
            other,
            "usr/bin/pkexec",
        ] {
            root.file(exe, "");
        }
        process(root, CHECKER, 0, 1, daemon, "daemon.service");
        process(root, OTHER, me, 1, other, "other.service");
        let daemon = |flatpak| line(root, Some(CHECKER), Some(ASKER), flatpak);

        let own = root.join("home/a/GParted");
        let own = format!("Asked by a program that no administrator installed: {}", own.display());
        let rows = [
            (bash, gparted, "Asked by: GParted"),
            (bash, "app-reprise-unknown-s2x1.scope", "Asked by: bash"),
            ("usr/bin/foot (deleted)", "x.service", "Asked by: foot"),
            ("snap/code/1/code", "x.service", "Asked by: code"),
            ("home/a/GParted", gparted, &own),
            // Like a file on a mount of its own, it is on another mount than its folder.
            ("/proc", gparted, "Reprise cannot tell which program asks for this."),
        ];
        for (exe, unit, said) in rows {
            process(root, ASKER, me, 1, exe, unit);
            assert_eq!(daemon(None), said, "{exe} {unit}");
            assert_eq!(daemon(Some("org.example.App")), "Asked by: org.example.App (Flatpak)");
            assert_eq!(daemon(Some("Any Text")), said, "not an ID that Flatpak takes");
            let pkcheck = line(root, Some(OTHER), Some(ASKER), None);
            assert_eq!(pkcheck, "Asked by: other", "it names another as the subject");
            std::fs::remove_dir_all(root.join(format!("proc/{ASKER}"))).unwrap();
        }
        assert_eq!(daemon(None), "Reprise cannot tell which program asks for this.");

        process(root, ASKER, 0, OTHER, "usr/bin/pkexec", gparted);
        let launched = line(root, Some(ASKER), Some(OTHER), None);
        assert_eq!(launched, "Asked by: GParted", "a launcher's child that is pkexec itself");
        let _ = std::fs::remove_dir_all(root);
    }
}
