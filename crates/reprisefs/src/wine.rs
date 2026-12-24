//! Wine where its package brings no desktop entry, as Debian's and Ubuntu's does not: an entry of
//! Reprise's own, kept in the index of the desktop and Explorer, which ask before they open a
//! program in it. It is never a file, as `xdg-open`, GIO and other desktops would start it
//! without a question.

use crate::apps::{self, AppEntry};
use crate::rights::only_ours;
use std::path::{Path, PathBuf};

/// The entry's desktop-file id, which no file has.
pub(crate) const ID: &str = "reprise-wine.desktop";

/// Whether `app` is the entry [`entry`] makes.
pub fn is_own_entry(app: &AppEntry) -> bool {
    app.id == ID
}

/// The program's name in those packages, then its common one.
pub const NAMES: [&str; 2] = ["wine-stable", "wine"];

const EXE_TYPES: [&str; 4] = [
    "application/x-ms-dos-executable",
    "application/x-msdownload",
    "application/x-dosexec",
    crate::program::PORTABLE_EXECUTABLE,
];

const OTHER_TYPES: [&str; 3] = [
    "application/x-msi",
    "application/x-ms-shortcut",
    "application/x-bat",
];

/// The entry for the Wine on `PATH`, None without one. Stats the folders of `PATH`.
pub fn entry() -> Option<AppEntry> {
    entry_on(|program| crate::autostart::find_program(program).is_some())
}

fn entry_on(installed: impl Fn(&str) -> bool) -> Option<AppEntry> {
    let name = NAMES.into_iter().find(|n| installed(n))?;
    let types = [&EXE_TYPES[..], &OTHER_TYPES].concat().join(";");
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Wine\nExec={name} start /unix %f\nIcon=wine\n\
         StartupNotify=true\nNoDisplay=true\nMimeType={types};\n"
    );
    apps::parse_desktop_any(&text, &ID.parse().ok()?)
}

/// Whether Wine's menu builder wrote the user's own menu entry in `file`, as it does for each
/// program installed under Wine.
pub fn wrote_entry(file: &apps::EntryFile) -> bool {
    apps::is_below(file, "applications/wine")
}

/// The shortcut in a Wine prefix that an entry of the menu builder's starts.
struct Shortcut {
    prefix: PathBuf,
    /// The drive's name below the prefix's `dosdevices`, as `c:`.
    drive: String,
    /// The folders from the drive's root down, then the `.lnk`.
    steps: Vec<String>,
}

impl Shortcut {
    /// The one `entry` starts by `env WINEPREFIX=PREFIX wine C:\FOLDER\NAME.lnk`. None for any
    /// other command, and for a path Wine reads as another name than it spells, as a short one with
    /// a `~`.
    fn of(entry: &AppEntry) -> Option<Shortcut> {
        let argv = apps::exec_argv(&entry.exec_line);
        let [env, prefix, wine, link] = argv.as_slice() else {
            return None;
        };
        let prefix = PathBuf::from(prefix.strip_prefix("WINEPREFIX=")?);
        let runs_wine = matches!(env.as_str(), "env" | "/usr/bin/env")
            && wine.rsplit('/').next()?.starts_with("wine");
        let (drive, path) = link.split_once(":\\")?;
        let steps: Vec<String> = path.split('\\').map(String::from).collect();
        let plain = |s: &String| {
            !s.is_empty()
                && !s.ends_with(['.', ' '])
                && !s.contains(['/', ':', '~', '?', '*', char::REPLACEMENT_CHARACTER])
        };
        let known = runs_wine
            && prefix.is_absolute()
            && drive.len() == 1
            && drive.as_bytes()[0].is_ascii_alphabetic()
            && steps.len() > 1
            && steps.iter().all(plain)
            && steps.last()?.to_ascii_lowercase().ends_with(".lnk");
        known.then(|| Shortcut {
            prefix,
            drive: format!("{}:", drive.to_ascii_lowercase()),
            steps,
        })
    }

    /// Whether it is not there. False when that can't be told: a folder on the way can't be read or
    /// is a link to nothing, or its drive may be away. An empty drive counts as away.
    fn is_gone(&self) -> bool {
        let drive = self.prefix.join("dosdevices").join(&self.drive);
        absent(&drive, &self.steps)
            && !absent(&drive, &self.steps[..1])
            && apps::file_gone(&drive.join(self.steps.join("/")))
    }
}

/// Whether nothing below `dir` goes by the path `steps`, compared without case as Wine does. False
/// when a folder on the way can't be read.
fn absent(dir: &Path, steps: &[String]) -> bool {
    let [step, rest @ ..] = steps else {
        return false;
    };
    let names = |dir: &Path| -> std::io::Result<Vec<_>> {
        std::fs::read_dir(dir)?
            .map(|e| Ok(e?.file_name()))
            .collect()
    };
    let same = |name: &std::ffi::OsString| {
        let name = name.to_string_lossy();
        name.to_lowercase() == step.to_lowercase() || name.to_uppercase() == step.to_uppercase()
    };
    names(dir).is_ok_and(|names| {
        (names.iter().filter(|n| same(n))).all(|name| absent(&dir.join(name), rest))
    })
}

/// Whether the shortcut that `entry`, one of Wine's menu builder's or a copy of it, starts is gone
/// from its prefix, as its program's uninstaller takes it. False for any other entry and when this
/// can't tell. Reads the prefix, so off the event loop.
pub fn lacks_shortcut(entry: &AppEntry) -> bool {
    Shortcut::of(entry).is_some_and(|s| s.is_gone())
}

/// `dir` with drive C of the person's own Wine prefix written as the folder it is:
/// `PREFIX/dosdevices/c:` as `PREFIX/drive_c`. None for any other path. Only the link Wine makes
/// counts, and only where nobody else can replace it: every folder from the prefix up to the home
/// folder is the person's alone ([`only_ours`]). Stats them, so off the event loop.
pub(crate) fn real_drive_c(dir: &Path) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    // SAFETY: geteuid takes no argument and cannot fail.
    let uid = unsafe { libc::geteuid() };
    real_drive_c_in(dir, &home, |folder| only_ours(folder, uid))
}

/// [`real_drive_c`] below the folder `home`, `ours` telling the person's own folders.
fn real_drive_c_in(dir: &Path, home: &Path, ours: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let link = (dir.ancestors())
        .filter(|d| d.ends_with("dosdevices/c:"))
        .last()?;
    let prefix = link.parent()?.parent()?;
    if std::fs::read_link(link).ok()? != Path::new("../drive_c") {
        return None;
    }
    let real = std::fs::canonicalize(prefix).ok()?;
    let home = std::fs::canonicalize(home).ok()?;
    let drive = real.join("drive_c");
    let holds = real != home
        && real.starts_with(&home)
        && (real.ancestors().take_while(|d| d.starts_with(&home))).all(&ours)
        && ours(&real.join("dosdevices"))
        && ours(&drive)
        && std::fs::symlink_metadata(drive.join("windows")).is_ok_and(|m| m.is_dir());
    let below = dir.strip_prefix(link).ok()?;
    // As written, so a link on the way to the prefix is still there to be judged.
    holds.then(|| prefix.join("drive_c").join(below).components().collect())
}

/// The folder right below `Programs` that holds the entry the menu builder wrote in `file`. None for
/// an entry in `Programs` itself, which programs share.
pub fn program_folder(file: &apps::EntryFile) -> Option<PathBuf> {
    let programs = reprisexdg::data_home()?.join("applications/wine/Programs");
    let below = file.path.strip_prefix(&programs).ok()?;
    let mut steps = below.components();
    let (folder, _entry) = (steps.next()?, steps.next()?);
    wrote_entry(file).then(|| programs.join(folder))
}

/// A Start menu entry of a program that is gone from its Wine prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leftover {
    pub name: String,
    pub file: PathBuf,
}

/// The entries among `beside`, those in the [`program_folder`] of `entry`, whose own shortcut is
/// gone too ([`lacks_shortcut`]) from the same prefix.
pub fn leftovers(entry: &AppEntry, beside: Vec<(AppEntry, PathBuf)>) -> Vec<Leftover> {
    let Some(asked) = Shortcut::of(entry) else {
        return Vec::new();
    };
    (beside.into_iter())
        .filter(|(app, _)| {
            Shortcut::of(app).is_some_and(|s| s.prefix == asked.prefix && s.is_gone())
        })
        .map(|(app, file)| Leftover {
            name: app.name,
            file,
        })
        .collect()
}

/// Whether the entry in `file` still [`lacks_shortcut`], read anew.
pub fn is_left(file: &Path) -> bool {
    let entry = || {
        let id = apps::DesktopId::from_file_name(file.file_name()?.to_str()?)?;
        apps::parse_desktop_any(&apps::read_desktop_file(file).ok()?, &id)
    };
    entry().is_some_and(|e| lacks_shortcut(&e))
}

/// Whether a double-click runs a file of type `mime` in `wine` ([`entry`]) where no other program
/// opens it.
pub fn runs(wine: &AppEntry, mime: &str) -> bool {
    let tree = crate::mimetree::MimeTree::shared();
    crate::props::default_in_lists(&[], &tree, mime, std::slice::from_ref(wine)).is_some()
}

/// The folders of `PATH` a package puts a Wine in, each once: one of [`NAMES`] coming or going there
/// changes [`entry`] with no change to an applications folder. One outside `/usr` and `/opt`, as a
/// folder under home on a mount that may not answer, is left out.
pub fn watched_folders() -> Vec<std::path::PathBuf> {
    folders_on(&std::env::var_os("PATH").unwrap_or_default())
}

fn folders_on(path_var: &std::ffi::OsStr) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let system = |p: &std::path::Path| {
        ["/usr", "/opt", "/bin", "/sbin"]
            .iter()
            .any(|top| p.starts_with(top))
    };
    for dir in std::env::split_paths(path_var).filter(|p| system(p)) {
        if let Ok(real) = std::fs::canonicalize(dir)
            && !out.contains(&real)
        {
            out.push(real);
        }
    }
    out
}

/// Adds `wine` ([`entry`]) to the index `apps`, last, for the types no entry there names; not at
/// all when one opens an `.exe`.
pub fn add(apps: &mut Vec<AppEntry>, wine: Option<AppEntry>) {
    let Some(mut wine) = wine else {
        return;
    };
    let named = |mime: &str| {
        (apps.iter()).any(|a| a.mime_types.iter().any(|m| m.eq_ignore_ascii_case(mime)))
    };
    if EXE_TYPES.into_iter().any(named) {
        return;
    }
    wine.mime_types.retain(|m| !named(m));
    apps.push(wine);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mimetree::MimeTree;
    use crate::program::{Asked, Confirm};

    fn other(types: &str) -> AppEntry {
        let text =
            format!("[Desktop Entry]\nType=Application\nName=O\nExec=o %f\nMimeType={types};\n");
        apps::parse_desktop(&text, &"o.desktop".parse().unwrap()).unwrap()
    }

    #[test]
    fn an_exe_opens_in_a_wine_with_no_entry_and_asks_first() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("a b.exe");
        std::fs::write(&exe, b"MZ").unwrap();
        assert_eq!(entry_on(|_| false), None);
        for (there, runs) in [("wine-stable", "wine-stable"), ("wine", "wine")] {
            let mut index = vec![other("text/plain")];
            add(&mut index, entry_on(|p| p == there));
            let tree = MimeTree::parse(
                ["application/x-ms-dos-executable application/x-msdownload\n"],
                [&*format!("{} application/x-msdownload\n", EXE_TYPES[3])],
            );
            for mime in EXE_TYPES.iter().chain(&OTHER_TYPES) {
                let default = crate::props::default_in_lists(&[], &tree, mime, &index);
                assert_eq!(default, Some(1), "{mime} opens in it");
                let listed = apps::open_with_in(&index, &tree, mime, None, &|_| false);
                assert!(listed.contains(&1), "{mime}: Open With lists it");
            }
            let wine = index.last().unwrap();
            assert!(!wine.shown, "kept out of the menus");
            assert!(EXE_TYPES.iter().all(|mime| super::runs(wine, mime)));
            assert!(!super::runs(wine, "text/plain"));
            let argv = apps::open_argv(wine, "foot", &exe).unwrap();
            let shown = exe.to_string_lossy();
            assert_eq!(argv, [runs, "start", "/unix", &shown]);
            for mime in &wine.mime_types {
                let asked = Asked::opening(&exe, Some(mime), Some(wine), Confirm::Ask);
                assert_eq!(asked, Some(Asked::Typed), "{mime}");
            }
        }
    }

    /// An entry as the menu builder writes it for `link` in `prefix`.
    fn started(prefix: &Path, link: &str) -> AppEntry {
        let link = link.replace('\\', r"\\\\").replace(' ', r"\\ ");
        let prefix = prefix.display();
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=T\nExec=env WINEPREFIX=\"{prefix}\" wine {link}\n"
        );
        apps::parse_desktop(&text, &"t.desktop".parse().unwrap()).unwrap()
    }

    /// A prefix whose drive C has `folder`.
    fn prefix(folder: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let menu = dir.path().join("drive_c").join(folder);
        std::fs::create_dir_all(&menu).unwrap();
        std::fs::create_dir(dir.path().join("dosdevices")).unwrap();
        std::os::unix::fs::symlink("../drive_c", dir.path().join("dosdevices/c:")).unwrap();
        (dir, menu)
    }

    #[test]
    fn a_shortcut_is_gone_only_once_its_folder_can_be_read_without_it() {
        let (dir, menu) = prefix("users/u/Start Menu/PuTTY");
        let gone = |link: &str| lacks_shortcut(&started(dir.path(), link));
        let link = r"C:\Users\U\start menu\putty\PSFTP.lnk";
        assert!(gone(link));
        std::fs::write(menu.join("psftp.LNK"), "").unwrap();
        assert!(!gone(link), "there under another case");
        std::fs::remove_file(menu.join("psftp.LNK")).unwrap();
        std::os::unix::fs::symlink("/nowhere", menu.join("PSFTP.lnk")).unwrap();
        assert!(!gone(link), "a link to nothing");
        std::fs::remove_dir_all(&menu).unwrap();
        assert!(gone(link), "its folder went with it");
        std::os::unix::fs::symlink("/media/none", &menu).unwrap();
        assert!(!gone(link), "its folder is a link to a drive that is away");
    }

    #[test]
    fn a_shortcut_that_cannot_be_looked_up_is_not_gone() {
        let (dir, _) = prefix("users/u");
        let gone = |link: &str| lacks_shortcut(&started(dir.path(), link));
        assert!(gone(r"C:\users\u\x.lnk"));
        for link in [
            r"D:\users\u\x.lnk",
            r"C:\none\x.lnk",
            r"C:\users\PROGRA~1\x.lnk",
            r"C:\users\u\..\x.lnk",
            r"C:\users\\x.lnk",
            r"C:\x.lnk",
            r"C:\users\u\x.exe",
            r"C:\users\u\x.lnk /arg",
            "/users/u/x.lnk",
        ] {
            assert!(!gone(link), "{link}");
        }
        let no_prefix = started(Path::new("/nowhere"), r"C:\users\u\x.lnk");
        assert!(!lacks_shortcut(&no_prefix));
        let relative = started(Path::new("prefix"), r"C:\users\u\x.lnk");
        assert!(!lacks_shortcut(&relative));

        std::fs::remove_dir_all(dir.path().join("drive_c/users")).unwrap();
        assert!(!gone(r"C:\users\u\x.lnk"), "an empty drive");
    }

    #[test]
    fn an_unreadable_folder_leaves_its_shortcut_not_known_to_be_gone() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, menu) = prefix("users/u");
        let mode = |m| std::fs::set_permissions(&menu, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o000);
        // Root reads it all the same.
        let readable = std::fs::read_dir(&menu).is_ok();
        let gone = lacks_shortcut(&started(dir.path(), r"C:\users\u\x.lnk"));
        mode(0o700);
        assert_eq!(gone, readable);
    }

    #[test]
    fn leftovers_are_the_entries_of_one_prefix_whose_own_shortcut_is_gone() {
        let (dir, menu) = prefix("users/u");
        let (other, _) = prefix("users/u");
        std::fs::write(menu.join("there.lnk"), "").unwrap();
        let of = |prefix: &Path, name: &str| {
            let app = started(prefix, &format!(r"C:\users\u\{name}.lnk"));
            let name = name.to_string();
            let file = PathBuf::from(format!("/apps/{name}.desktop"));
            (AppEntry { name, ..app }, file)
        };
        let by_hand = apps::parse_desktop(
            "[Desktop Entry]\nType=Application\nName=By hand\nExec=/nowhere/tool\n",
            &"hand.desktop".parse().unwrap(),
        );
        let beside = vec![
            of(dir.path(), "a"),
            of(dir.path(), "there"),
            of(other.path(), "elsewhere"),
            (by_hand.unwrap(), "/apps/hand.desktop".into()),
            of(dir.path(), "b"),
        ];
        let names = |i: usize| -> Vec<String> {
            let left = leftovers(&beside[i].0, beside.clone());
            left.into_iter().map(|l| l.name).collect()
        };
        assert_eq!(names(0), ["a", "b"]);
        assert_eq!(names(3), [""; 0], "an entry Wine did not write");
    }

    fn mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn link(to: impl AsRef<Path>, at: &Path) {
        let _ = std::fs::remove_file(at);
        std::os::unix::fs::symlink(to, at).unwrap();
    }

    /// `home/.wine` as Wine makes it, with `Program Files/App` on drive C, and whose user that is.
    fn wine_in(home: &Path) -> (PathBuf, u32) {
        use std::os::unix::fs::MetadataExt;
        let wine = home.join(".wine");
        for folder in ["dosdevices", "drive_c/windows", "drive_c/Program Files/App"] {
            std::fs::create_dir_all(wine.join(folder)).unwrap();
        }
        for folder in ["", ".wine", ".wine/dosdevices", ".wine/drive_c"] {
            mode(&home.join(folder), 0o755);
        }
        link("../drive_c", &wine.join("dosdevices/c:"));
        link("/", &wine.join("dosdevices/z:"));
        (wine, std::fs::metadata(home).unwrap().uid())
    }

    #[test]
    fn drive_c_is_its_real_folder_only_where_the_person_alone_can_replace_the_link() {
        let t = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(t.path()).unwrap();
        let (wine, uid) = wine_in(&home);
        let c = wine.join("dosdevices/c:");
        let app = c.join("Program Files/App");
        let read = |dir: &Path| real_drive_c_in(dir, &home, |f| only_ours(f, uid));
        let real = Some(wine.join("drive_c/Program Files/App"));
        assert_eq!(read(&app), real);
        assert_eq!(read(&c), Some(wine.join("drive_c")), "the drive itself");

        link("../drive_c", &wine.join("dosdevices/d:"));
        for other in ["z:/srv", "d:/Program Files/App", "C:/Program Files/App"] {
            assert_eq!(read(&wine.join("dosdevices").join(other)), None, "{other}");
        }
        assert_eq!(read(&wine.join("drive_c/Program Files/App")), None);

        let someone_else = |f: &Path| only_ours(f, uid + 1);
        assert_eq!(real_drive_c_in(&app, &home, someone_else), None);
        for folder in ["", ".wine", ".wine/dosdevices", ".wine/drive_c"] {
            // Joined to nothing, a path would end in a slash.
            let folder: PathBuf = home.join(folder).components().collect();
            let but_one = |f: &Path| f != folder && only_ours(f, uid);
            assert_eq!(real_drive_c_in(&app, &home, but_one), None, "{folder:?}");
            for open in [0o757, 0o777, 0o1777] {
                mode(&folder, open);
                assert_eq!(read(&app), None, "{folder:?} {open:o}");
            }
            mode(&folder, 0o755);
        }
        for home in [wine.as_path(), &wine.join("drive_c"), Path::new("/usr")] {
            let below = real_drive_c_in(&app, home, |f| only_ours(f, uid));
            assert_eq!(below, None, "not below {home:?}");
        }

        std::fs::create_dir(home.join("other")).unwrap();
        for to in [
            Path::new("/"),
            Path::new("../../other"),
            Path::new("../drive_c/windows/.."),
            &wine.join("drive_c"),
        ] {
            link(to, &c);
            assert_eq!(read(&app), None, "c: leads to {to:?}");
        }
        link("../drive_c", &c);
        assert_eq!(read(&app), real);

        std::fs::rename(wine.join("drive_c/windows"), wine.join("drive_c/w")).unwrap();
        assert_eq!(read(&app), None, "no Wine prefix");
        std::fs::rename(wine.join("drive_c/w"), wine.join("drive_c/windows")).unwrap();
        std::fs::rename(wine.join("drive_c"), home.join("moved")).unwrap();
        link("../moved", &wine.join("drive_c"));
        assert_eq!(read(&app), None, "drive C is a link itself");
    }

    /// Runs again in a process of its own, as the rule reads `$HOME`.
    #[test]
    fn a_desktop_icon_wine_wrote_asks_once_and_starts_in_the_real_folder() {
        use crate::apps::{LaunchPlan, Launchable, Refusal, Shortcut};
        use crate::program::LauncherAsk;
        const NAME: &str =
            "wine::tests::a_desktop_icon_wine_wrote_asks_once_and_starts_in_the_real_folder";
        const INSIDE: &str = "REPRISE_WINE_HOME_TEST";
        if std::env::var_os(INSIDE).is_none() {
            let home = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--quiet", "--nocapture"])
                .envs([(INSIDE, "1".as_ref()), ("HOME", home.path().as_os_str())])
                .status()
                .unwrap();
            assert!(status.success(), "passes with a home of its own");
            return;
        }
        let home = std::fs::canonicalize(std::env::var_os("HOME").unwrap()).unwrap();
        let (wine, _) = wine_in(&home);
        let c = wine.join("dosdevices/c:");
        let real = wine.join("drive_c/Program Files/App");
        let planned = |exec: &str, dir: &Path| {
            let text = format!(
                "[Desktop Entry]\nType=Application\nName=App\nExec={exec}\nPath={}\n",
                dir.display()
            );
            let entry = apps::parse_desktop(&text, &"App.desktop".parse().unwrap()).unwrap();
            LaunchPlan::of(&entry, "xterm")
        };
        let started_in = |dir: &Path| planned("env true", dir).map(|p| p.dir);

        let below = wine.join("drive_c/Program Files/elsewhere");
        link(&home, &below);
        let (alias, z) = (home.join("alias"), wine.join("dosdevices/z:"));
        link(&wine, &alias);
        for (dir, why) in [
            (z.join("usr"), Refusal::Link(z)),
            (c.join("Program Files/elsewhere"), Refusal::Link(below)),
            (alias.join("dosdevices/c:/windows"), Refusal::Link(alias)),
            (c.join("Program Files/../windows"), Refusal::Dots),
            (c.join("gone"), Refusal::Folder(wine.join("drive_c/gone"))),
        ] {
            assert_eq!(started_in(&dir), Err(why), "{dir:?}");
        }
        for open in [&wine, &home] {
            mode(open, 0o777);
            assert_eq!(started_in(&c), Err(Refusal::Link(c.clone())), "{open:?}");
            mode(open, 0o755);
        }

        let tool = real.join("tool");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        mode(&tool, 0o755);
        let through = c.join("Program Files/App/tool");
        assert_eq!(
            planned(&format!("\"{}\"", through.display()), &home).map(|p| p.main.program),
            Err(Refusal::Link(c.clone())),
            "a program is not run through the drive"
        );
        assert_eq!(
            planned("./tool", through.parent().unwrap()).map(|p| p.main.program),
            Ok(tool),
            "but by its real path in a folder on it"
        );

        let icon = home.join("App.desktop");
        let text = format!(
            "[Desktop Entry]\nName=Notepad++\nExec=env WINEPREFIX=\"{}\" wine \
             C:\\\\\\\\users\\\\\\\\Public\\\\\\\\Desktop\\\\\\\\Notepad++.lnk\n\
             Type=Application\nStartupNotify=true\nPath={}\nIcon=1BC2_notepad++.0\n",
            wine.display(),
            through.parent().unwrap().display()
        );
        std::fs::write(&icon, text).unwrap();
        mode(&icon, 0o755);
        let ask = || match apps::launchable(&icon) {
            Launchable::Asks(found) => LauncherAsk::new(&icon, &found, "xterm"),
            other => panic!("not allowed yet: {other:?}"),
        };
        let shown = ask();
        assert!(
            shown.text.contains(real.to_str().unwrap()),
            "{}",
            shown.text
        );
        assert!(!shown.text.contains("dosdevices"), "{}", shown.text);

        std::fs::create_dir(home.join("other")).unwrap();
        link("../../other", &c);
        let plan = shown.plan.expect("Allow Launching");
        assert_eq!(
            plan.opening().dir.as_ref(),
            Some(&real),
            "as the box showed"
        );
        assert!(!ask().allows(), "and nothing to allow in a box after that");
        link("../drive_c", &c);

        if let Err(e) = apps::allow_shown(&icon, &shown.digest) {
            assert_eq!(e.raw_os_error(), Some(libc::EOPNOTSUPP));
            eprintln!("SKIPPED: {} takes no user xattrs", home.display());
            return;
        }
        let launcher = || {
            let meta = std::fs::metadata(&icon).unwrap();
            apps::shortcut_at(&icon, &meta).expect("allowed")
        };
        let opened = || launcher().opening("xterm");
        assert!(matches!(launcher(), Shortcut::App(_)));
        assert_eq!(launcher().name(), "Notepad++");
        assert_eq!(launcher().icon(), "1BC2_notepad++.0");
        assert_eq!(apps::launchable(&icon), Launchable::No, "it asks no more");
        assert_eq!(opened().unwrap().dir.as_ref(), Some(&real));
        link("../../other", &c);
        let refused = opened().expect_err("the drive leads elsewhere");
        assert_eq!(*refused.why, Refusal::Link(c.clone()));
        link("../drive_c", &c);
        assert_eq!(opened().unwrap().dir.as_ref(), Some(&real));
    }

    #[test]
    fn a_wine_is_watched_for_once_in_each_system_folder_of_path() {
        let bin = std::fs::canonicalize("/usr/bin").unwrap();
        let path = "/home/u/.local/bin:/usr/bin:/usr/bin/:/usr/reprise-none/bin:bin:";
        assert_eq!(folders_on(path.as_ref()), [bin]);
    }

    #[test]
    fn an_entry_that_opens_these_files_keeps_them() {
        let wine = || entry_on(|_| true);
        for mime in EXE_TYPES {
            let mut index = vec![other(mime)];
            add(&mut index, wine());
            assert_eq!(index.len(), 1, "{mime}");
        }
        let mut index = vec![other("application/x-msi")];
        add(&mut index, wine());
        let types = &index[1].mime_types;
        assert!(!types.iter().any(|m| m == "application/x-msi"), "{types:?}");
        assert!(types.iter().any(|m| m == "application/x-msdownload"));
    }
}
