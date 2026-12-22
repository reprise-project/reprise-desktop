//! The programs an install put in Start, and the folders they are in.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use reprisefs::apps::{self, AppEntry, DesktopId};
use reprisefs::software::Installation;
use reprisefs::sysinfo::Family;
use reprisekit::tr;

use crate::guard;
use crate::pkgfile::output;

/// The programs Start lists of an install.
#[derive(Debug, Default, PartialEq)]
pub struct InStart {
    pub apps: Vec<AppEntry>,
    /// Their folders in its Programs menu, in the menu's order.
    pub folders: Vec<String>,
}

impl InStart {
    /// Those with one of `ids`, among `listed`.
    pub fn of(ids: &HashSet<DesktopId>, listed: &[AppEntry]) -> InStart {
        let mut found = InStart::default();
        for g in apps::group(listed) {
            let ours = g.apps.iter().map(|&i| &listed[i]);
            let ours: Vec<AppEntry> = ours.filter(|a| ids.contains(&a.id)).cloned().collect();
            if !ours.is_empty() {
                found.folders.push(g.name);
                found.apps.extend(ours);
            }
        }
        found
    }

    /// What the sheet says of where they are; None without any.
    pub fn note(&self) -> Option<String> {
        let folders: Vec<&str> = self.folders.iter().map(String::as_str).collect();
        let (count, folders) = (self.apps.len(), guard::listed(&folders));
        (count > 0).then(|| tr!("installer-in-start", count = count, folders = folders))
    }

    /// The one program there is, which the sheet offers to run.
    pub fn only(&self) -> Option<&AppEntry> {
        match &self.apps[..] {
            [app] => Some(app),
            _ => None,
        }
    }
}

/// The desktop entries of the installed package `name`, as dpkg or pacman names it.
pub fn of_package(name: &str, family: Family) -> HashSet<DesktopId> {
    let (program, list) = match family {
        Family::Debian => ("dpkg-query", "-L"),
        Family::Arch => ("pacman", "-Qlq"),
    };
    let files = output(program, &[list, "--", name].map(OsStr::new));
    let files = files.unwrap_or_else(|why| {
        log::warn!("the files of {name}: {why}");
        String::new()
    });
    entries_in(&files, &apps::default_dirs())
}

/// The entries among `files`, one a line, in the applications folders `dirs`.
fn entries_in(files: &str, dirs: &[PathBuf]) -> HashSet<DesktopId> {
    (files.lines().map(Path::new))
        .filter(|f| f.extension().is_some_and(|e| e == "desktop"))
        .filter_map(|f| apps::program_id(dirs, f))
        .collect()
}

/// The desktop entries the apps in the Flatpak installation `at` export.
pub fn exported(at: Installation) -> HashSet<DesktopId> {
    let installs = reprisefs::flatpak::installations();
    let install = match at {
        Installation::System => installs.first(),
        Installation::User => installs.get(1),
    };
    let dir = install.map(|i| i.join("exports/share/applications"));
    let entries = dir.map(|d| apps::scan(&[d])).unwrap_or_default();
    entries.into_iter().map(|e| e.id).collect()
}

/// Whether Flatpak exports the entry `id` for the app `app`: under its id, or one below it.
pub fn is_of_app(id: &DesktopId, app: &str) -> bool {
    (id.stem().strip_prefix(app)).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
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
        let of = |ids: &[&str]| {
            let ids = ids.iter().map(|i| format!("{i}.desktop").parse().unwrap());
            InStart::of(&ids.collect(), &listed)
        };
        let one = of(&["writer", "helper"]);
        assert_eq!(one.note().unwrap(), "It is in Start under Office.");
        assert_eq!(one.only().map(|a| a.id.stem()), Some("writer"));
        let two = of(&["writer", "draw"]);
        assert_eq!(
            two.note().unwrap(),
            "Its programs are in Start under Graphics, Office."
        );
        assert_eq!(two.only(), None);
        let none = of(&["helper", "gone"]);
        assert_eq!((none.note(), none.only()), (None, None));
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
        let ids = ["a.desktop", "kde-b.desktop"].map(|i| i.parse().unwrap());
        assert_eq!(entries_in(&files, &[apps]), ids.into());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_flatpaks_entries_bear_its_id() {
        let is = |id: &str| is_of_app(&format!("{id}.desktop").parse().unwrap(), "org.a.App");
        assert!(is("org.a.App") && is("org.a.App.Calc"));
        assert!(!is("org.a.Application") && !is("org.a"));
    }
}
