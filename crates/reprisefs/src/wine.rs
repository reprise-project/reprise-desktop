//! Wine where its package brings no desktop entry, as Debian's and Ubuntu's does not: an entry of
//! Reprise's own, kept in the index of the desktop and Explorer, which ask before they open a
//! program in it. It is never a file, as `xdg-open`, GIO and other desktops would start it
//! without a question.

use crate::apps::{self, AppEntry};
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
