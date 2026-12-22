//! Wine where its package brings no desktop entry, as Debian's and Ubuntu's does not: an entry of
//! Reprise's own, kept in the index of the desktop and Explorer, which ask before they open a
//! program in it. It is never a file, as `xdg-open`, GIO and other desktops would start it
//! without a question.

use crate::apps::{self, AppEntry};

/// The entry's desktop-file id, which no file has.
pub(crate) const ID: &str = "reprise-wine.desktop";

/// The program's name in those packages, then its common one.
const NAMES: [&str; 2] = ["wine-stable", "wine"];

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
            let argv = apps::open_argv(wine, "foot", &exe).unwrap();
            let shown = exe.to_string_lossy();
            assert_eq!(argv, [runs, "start", "/unix", &shown]);
            for mime in &wine.mime_types {
                let asked = Asked::opening(&exe, Some(mime), Some(wine), Confirm::Ask);
                assert_eq!(asked, Some(Asked::Typed), "{mime}");
            }
        }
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
