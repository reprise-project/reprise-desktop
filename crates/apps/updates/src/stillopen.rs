//! Whether a program is open that an uninstall takes away.

use std::path::{Path, PathBuf};

use reprisebus::appslice;
use reprisefs::apps;
use reprisefs::names::shown_line;

use crate::startplace::{Entries, NAME_MAX, said_name};

/// The programs an uninstall takes away: the one it was asked for first, then the others of its
/// Flatpak app, snap or package.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Programs {
    /// Each one's desktop entry id (no `.desktop`), or its Flatpak app's id, and its name.
    named: Vec<(String, String)>,
    /// The snap they are of, by its instance name.
    pub snap: Option<String>,
}

impl Programs {
    /// The program with desktop entry `id`, called `name`.
    pub fn new(id: &str, name: &str) -> Programs {
        Programs {
            named: vec![(id.into(), shown_line(name, NAME_MAX))],
            snap: None,
        }
    }

    /// Adds those of `entries`.
    pub fn add(&mut self, entries: &Entries) {
        let read = |(id, file): (&apps::DesktopId, &PathBuf)| {
            let text = apps::read_desktop_file(file).ok()?;
            let entry = apps::parse_desktop_any(&text, id)?;
            Some((id.stem().to_string(), said_name(&entry)))
        };
        let mut more: Vec<_> = entries.iter().filter_map(read).collect();
        more.sort();
        more.retain(|(id, _)| self.named.iter().all(|(n, _)| n != id));
        self.named.extend(more);
    }

    /// Adds the Flatpak app `id`, which names the scopes Flatpak makes: a program of it that has
    /// no entry of that id goes by the name of the one asked for.
    pub fn add_app(&mut self, id: &str) {
        if let Some((_, name)) = self.named.first()
            && self.named.iter().all(|(n, _)| n != id)
        {
            self.named.push((id.into(), name.clone()));
        }
    }

    /// The name of the first of them that is open, by the scopes under `slice`.
    pub fn open(&self, slice: &Path) -> Option<&str> {
        let known = |unit: &str, app: &str| {
            let of_snap = || self.snap.is_some() && self.snap.as_deref() == appslice::snap_of(unit);
            (self.named.iter().position(|(id, _)| id == app)).or_else(|| of_snap().then_some(0))
        };
        let first = appslice::running(slice, known).into_iter().min()?;
        self.named.get(first).map(|(_, name)| name.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A folder of its own, gone with it.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Folder {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let name = (std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            let dir = std::env::temp_dir().join(format!("reprise-open-{}-{}", name.0, name.1));
            std::fs::create_dir(&dir).unwrap();
            Folder(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The program of `programs` that is open with a process in a scope of each of `units`.
    fn open(programs: &Programs, units: &[&str]) -> Option<String> {
        let slice = Folder::new();
        for unit in units {
            let dir = slice.0.join(unit);
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("cgroup.events"), "populated 1\n").unwrap();
        }
        programs.open(&slice.0).map(String::from)
    }

    #[test]
    fn another_program_of_the_app_counts_as_open_and_is_named() {
        let dir = Folder::new();
        let entries: Entries = [("org.example.App", "App"), ("org.example.App.Tool", "Tool")]
            .map(|(id, name)| {
                let file = dir.0.join(format!("{id}.desktop"));
                let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=x\n");
                std::fs::write(&file, text).unwrap();
                (format!("{id}.desktop").parse().unwrap(), file)
            })
            .into();
        let mut programs = Programs::new("org.example.App", "App");
        programs.add(&entries);
        programs.add_app("org.example.App");
        let tool = "app-reprise-org.example.App.Tool-1ax2x3.scope";
        let app = "app-flatpak-org.example.App-42.scope";
        let other = "app-reprise-org.example.Apple-1ax2x3.scope";
        assert_eq!(open(&programs, &[tool, other]).as_deref(), Some("Tool"));
        let both = open(&programs, &[tool, app]);
        assert_eq!(both.as_deref(), Some("App"), "the one asked for");
        assert_eq!(open(&programs, &[other]), None);

        let mut tool = Programs::new("org.example.App.Tool", "Tool");
        tool.add_app("org.example.App");
        assert_eq!(open(&tool, &[app]).as_deref(), Some("Tool"));
    }

    #[test]
    fn an_app_of_the_snap_without_an_entry_counts_and_one_of_another_instance_does_not() {
        let uuid = "8e9cd6a2-e943-4957-ace9-1bdf78a5316c";
        let programs = Programs {
            snap: Some("maps".into()),
            ..Programs::new("maps_maps", "Maps")
        };
        let open = |app: &str| open(&programs, &[&format!("snap.{app}-{uuid}.scope")]);
        assert_eq!(open("maps.helper").as_deref(), Some("Maps"));
        assert_eq!(open("maps_two.maps"), None);

        let dir = Folder::new();
        let file = dir.0.join("maps_atlas.desktop");
        let text = "[Desktop Entry]\nType=Application\nName=Atlas\nExec=x\n";
        std::fs::write(&file, text).unwrap();
        let mut programs = programs.clone();
        programs.add(&[("maps_atlas.desktop".parse().unwrap(), file)].into());
        let open =
            |app: &str| super::tests::open(&programs, &[&format!("snap.{app}-{uuid}.scope")]);
        assert_eq!(open("maps.atlas").as_deref(), Some("Atlas"));
    }
}
