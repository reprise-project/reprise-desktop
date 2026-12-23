//! The programs an install put in Start, and the folders they are in.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use reprisefs::apps::{self, AppEntry, DesktopId, EntryFile};
use reprisefs::names::shown_line;
use reprisefs::software::Installation;
use reprisefs::sysinfo::Family;
use reprisekit::tr;

use crate::guard;
use crate::pkgfile::output;

/// The desktop entries an install brought, each with its file.
pub type Entries = HashMap<DesktopId, PathBuf>;

/// The longest program name the sheet says, in characters.
pub const NAME_MAX: usize = 60;

/// The programs Start lists of an install.
#[derive(Debug, Default, PartialEq)]
pub struct InStart {
    pub apps: Vec<AppEntry>,
    /// Their folders in its Programs menu, in the menu's order.
    pub folders: Vec<String>,
}

impl InStart {
    /// Those among `listed`, which `files` holds the files of, whose file is one of `brought`:
    /// not an entry of the same id that Start reads from another folder.
    pub fn of(
        brought: &Entries,
        listed: &[AppEntry],
        files: &HashMap<DesktopId, EntryFile>,
    ) -> InStart {
        let ours = |a: &AppEntry| match (brought.get(&a.id), files.get(&a.id)) {
            (Some(b), Some(f)) => is_file(b, &f.path),
            _ => false,
        };
        let mut found = InStart::default();
        for g in apps::group(listed) {
            let of_group = g.apps.iter().map(|&i| &listed[i]);
            let ours: Vec<AppEntry> = of_group.filter(|a| ours(a)).cloned().collect();
            if !ours.is_empty() {
                found.folders.push(g.name);
                found.apps.extend(ours);
            }
        }
        found
    }

    /// What the sheet says of where they are, naming a lone one, which is what Run starts; None
    /// without any.
    pub fn note(&self) -> Option<String> {
        let folders: Vec<&str> = self.folders.iter().map(String::as_str).collect();
        let (count, folders) = (self.apps.len(), guard::listed(&folders));
        let name = said_name(self.apps.first()?);
        Some(tr!(
            "installer-in-start",
            count = count,
            name = name,
            folders = folders
        ))
    }

    /// The one program there is, which the sheet offers to run.
    pub fn only(&self) -> Option<&AppEntry> {
        match &self.apps[..] {
            [app] => Some(app),
            _ => None,
        }
    }
}

/// The name the sheet's notes call `app`.
pub fn said_name(app: &AppEntry) -> String {
    shown_line(&app.name, NAME_MAX)
}

/// The desktop entries of the installed package `name`, as dpkg or pacman names it.
pub fn of_package(name: &str, family: Family) -> Entries {
    among(&files_of(name, family))
}

/// The files of the installed package `name`, one a line.
pub fn files_of(name: &str, family: Family) -> String {
    let (program, list) = match family {
        Family::Debian => ("dpkg-query", "-L"),
        Family::Arch => ("pacman", "-Qlq"),
    };
    let files = output(program, &[list, "--", name].map(OsStr::new));
    files.unwrap_or_else(|why| {
        log::warn!("the files of {name}: {why}");
        String::new()
    })
}

/// The desktop entries among `files`, one a line.
pub fn among(files: &str) -> Entries {
    entries_in(files, &apps::default_dirs())
}

/// The entries among `files`, one a line, in the applications folders `dirs`.
fn entries_in(files: &str, dirs: &[PathBuf]) -> Entries {
    (files.lines().map(Path::new))
        .filter(|f| f.extension().is_some_and(|e| e == "desktop"))
        .filter_map(|f| Some((apps::program_id(dirs, f)?, f.to_path_buf())))
        .collect()
}

/// Whether `a` and `b` name the same file in the same folder, however each reaches the folder.
fn is_file(a: &Path, b: &Path) -> bool {
    let folder = |p: &Path| std::fs::canonicalize(p.parent()?).ok();
    a == b || a.file_name() == b.file_name() && folder(a).is_some_and(|f| folder(b) == Some(f))
}

/// The desktop entries the apps in the Flatpak installation `at` export.
pub fn exported(at: Installation) -> Entries {
    let installs = reprisefs::flatpak::installations();
    let install = match at {
        Installation::System => installs.first(),
        Installation::User => installs.get(1),
    };
    let dir = install.map(|i| i.join("exports/share/applications"));
    let files = dir.map(|d| apps::scan_files(&[d]).1).unwrap_or_default();
    files.into_iter().map(|(id, f)| (id, f.path)).collect()
}

/// The desktop entries `app` exports in the Flatpak installation `at`.
pub fn of_app(at: Installation, app: &str) -> Entries {
    (exported(at).into_iter())
        .filter(|(_, file)| is_of_app(file, app))
        .collect()
}

/// Whether Flatpak exports the entry `file` for the app `app`.
fn is_of_app(file: &Path, app: &str) -> bool {
    let text = apps::read_desktop_file(file);
    text.is_ok_and(|t| reprisefs::software::flatpak_app(&t, file).as_deref() == Some(app))
}

/// The desktop entries snapd wrote for the snap `name`.
pub fn of_snap_named(name: &str) -> Entries {
    of_snap(&Path::new(reprisefs::software::SNAP_APPS).join("-"), name)
}

/// The desktop entries of the snap `name`, in the folder snapd wrote the entry `file` of it to.
pub fn of_snap(file: &Path, name: &str) -> Entries {
    let dir = file.parent().map(Path::to_path_buf);
    let files = dir.map(|d| apps::scan_files(&[d]).1).unwrap_or_default();
    (files.into_iter().map(|(id, f)| (id, f.path)))
        .filter(|(_, file)| {
            let text = apps::read_desktop_file(file);
            text.is_ok_and(|t| reprisefs::software::snap_name(&t, file).as_deref() == Some(name))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, text: &str) -> AppEntry {
        let text = format!("[Desktop Entry]\nType=Application\nName={id}\nExec=true\n{text}");
        apps::parse_desktop_any(&text, &format!("{id}.desktop").parse().unwrap()).unwrap()
    }

    #[test]
    fn the_sheet_names_the_start_folders_of_what_was_installed_and_runs_a_lone_program() {
        let listed = [
            entry("writer", "Categories=Office;\n"),
            entry("draw", "Categories=Graphics;\n"),
            entry("helper", "Categories=Office;\nNoDisplay=true\n"),
            entry("other", "Categories=Game;\n"),
        ];
        let id = |i: &str| -> DesktopId { format!("{i}.desktop").parse().unwrap() };
        let file = |i: &str| PathBuf::from(format!("/no-such/applications/{i}.desktop"));
        let files = (listed.iter())
            .map(|a| {
                let read = EntryFile {
                    path: match a.id.stem() {
                        "other" => "/no-such/mine/other.desktop".into(),
                        stem => file(stem),
                    },
                    subtitle: None,
                    comment: String::new(),
                    keywords: Vec::new(),
                    generic_names: Vec::new(),
                    linked: false,
                    covers: false,
                };
                (a.id.clone(), read)
            })
            .collect();
        let of = |ids: &[&str]| {
            let brought = ids.iter().map(|i| (id(i), file(i))).collect();
            InStart::of(&brought, &listed, &files)
        };
        let one = of(&["writer", "helper"]);
        assert_eq!(one.note().unwrap(), "writer is in Start under Office.");
        assert_eq!(one.only().map(|a| a.id.stem()), Some("writer"));
        let two = of(&["writer", "draw"]);
        assert_eq!(
            two.note().unwrap(),
            "Its programs are in Start under Graphics, Office."
        );
        assert_eq!(two.only(), None);
        let none = of(&["helper", "gone"]);
        assert_eq!((none.note(), none.only()), (None, None));
        let elsewhere = of(&["other"]);
        assert_eq!(
            (elsewhere.note(), elsewhere.only()),
            (None, None),
            "Start reads that id from a file the install did not bring"
        );
    }

    #[test]
    fn a_packages_entries_are_its_desktop_files_in_the_applications_folders() {
        let dir = std::env::temp_dir().join(format!("reprise-entries-{}", std::process::id()));
        let apps = dir.join("applications");
        std::fs::create_dir_all(apps.join("kde")).unwrap();
        let root = std::fs::canonicalize(&dir).unwrap();
        let files = ["", "/a.desktop", "/kde/b.desktop", "/c.txt"]
            .map(|f| format!("{}/applications{f}\n", root.display()));
        let files = format!("{}/usr/share/xsessions/x.desktop\n", files.concat());
        let brought = [
            ("a.desktop", "a.desktop"),
            ("kde-b.desktop", "kde/b.desktop"),
        ]
        .map(|(id, f)| (id.parse().unwrap(), root.join("applications").join(f)));
        assert_eq!(entries_in(&files, &[apps]), brought.into());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_snaps_entries_are_those_snapd_wrote_for_that_instance() {
        let dir = std::env::temp_dir().join(format!("reprise-snaps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |file: &str, instance: &str| {
            let text = format!(
                "[Desktop Entry]\nType=Application\nName=x\nExec=x\nX-SnapInstanceName={instance}\n"
            );
            std::fs::write(dir.join(file), text).unwrap();
        };
        write("office_writer.desktop", "office");
        write("office_calc.desktop", "office");
        write("office+two_calc.desktop", "office_two");
        write("maps_maps.desktop", "maps");
        let entries = of_snap(&dir.join("office_writer.desktop"), "office");
        std::fs::remove_dir_all(&dir).unwrap();
        let mut ids: Vec<_> = entries.keys().map(|id| id.stem().to_string()).collect();
        ids.sort();
        assert_eq!(ids, ["office_calc", "office_writer"]);
    }

    #[test]
    fn a_flatpaks_entries_are_those_it_exports() {
        let dir = std::env::temp_dir().join(format!("reprise-exports-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("org.a.App.Calc.desktop");
        let is = |of: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName=Calc\nX-Flatpak={of}\n");
            std::fs::write(&file, text).unwrap();
            is_of_app(&file, "org.a.App")
        };
        assert!(is("org.a.App"));
        assert!(
            !is("org.a.App.Calc"),
            "an app whose id begins with the other's"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
