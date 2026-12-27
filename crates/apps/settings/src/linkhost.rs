//! The link rows and page buttons that start a program from its desktop entry, in its app scope;
//! a program without a shown entry greys its row or button.

use crate::SettingsApp;
use crate::pages::{OPTION_LIST, PROGRAM_BUTTONS};
use crate::registry::Page;
use repriseapp::Reply;
use repriseconf::pages::{PROGRAMS, links};
use reprisefs::apps::{
    AppEntry, DesktopId, find_file_in, parse_desktop, program_argv, read_desktop_file,
};
use std::path::PathBuf;

/// The first of `dirs` holding the file decides; None when that one is not shown (`NoDisplay`,
/// `Hidden`, `OnlyShowIn`, `NotShowIn`) or does not parse.
pub(crate) fn find(id: &str, dirs: &[PathBuf]) -> Option<AppEntry> {
    let id = DesktopId::from_file_name(id)?;
    let path = find_file_in(dirs, &id)?;
    parse_desktop(&read_desktop_file(&path).ok()?, &id)
}

pub(crate) fn launch(entry: &AppEntry, terminal: &str) -> Reply {
    match program_argv(entry, terminal) {
        Ok(argv) => Reply {
            spawn: vec![argv],
            spawn_app: Some(entry.id.app_id()),
            spawn_dir: entry.path.clone(),
            ..Reply::redraw()
        },
        Err(refused) => {
            log::warn!("{refused}");
            Reply::redraw()
        }
    }
}

/// The shown entries: each link row's in [`links`] order, whether each of [`PROGRAM_BUTTONS`]'
/// programs has one, and that of every program a row, button or search opens.
#[derive(Default)]
pub(crate) struct Links {
    pub(crate) rows: Vec<Option<AppEntry>>,
    pub(crate) buttons: Vec<bool>,
    programs: Vec<(&'static str, AppEntry)>,
}

impl Links {
    /// Blocks: `dirs` may lie under home.
    fn read(dirs: &[PathBuf]) -> Links {
        let mut ids: Vec<&'static str> = (PROGRAMS.iter().map(|p| p.id))
            .chain(PROGRAM_BUTTONS.iter().map(|(_, program, _)| *program))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let programs: Vec<_> =
            (ids.into_iter()).filter_map(|id| Some((id, find(id, dirs)?))).collect();
        let entry = |id: &str| programs.iter().find(|(i, _)| *i == id).map(|(_, e)| e);
        Links {
            rows: links().map(|p| entry(p.id).cloned()).collect(),
            buttons: (PROGRAM_BUTTONS.iter())
                .map(|(_, program, _)| entry(program).is_some())
                .collect(),
            programs,
        }
    }

    /// None until the read landed.
    fn program(&self, desktop_id: &str) -> Option<&AppEntry> {
        (self.programs.iter()).find(|(id, _)| *id == desktop_id).map(|(_, e)| e)
    }
}

impl SettingsApp {
    /// On the home worker. Past [`crate::homeread::HOME_WAIT`] they stay greyed until the read
    /// lands.
    pub(crate) fn find_links(&mut self) {
        let dirs = self.app_dirs.clone();
        let land = |a: &mut SettingsApp, found| {
            a.links = found;
            a.show_links();
        };
        match self.ask_home("links", move || Links::read(&dirs), land) {
            Some(found) => land(self, found),
            None => self.show_links(),
        }
    }

    pub(crate) fn show_links(&mut self) {
        for (i, (button, ..)) in PROGRAM_BUTTONS.iter().enumerate() {
            let shown = self.links.buttons.get(i).copied().unwrap_or(false);
            for page in &mut self.sheet.pages {
                page.set_enabled(button, shown);
            }
        }
        self.sheet.pages[Page::Advanced.index()]
            .set_enabled(OPTION_LIST, self.option_list.is_file());
        let Some(list) = self.sheet.list_mut() else {
            return;
        };
        for i in 0..links().count() {
            list.set_link_enabled(i, matches!(self.links.rows.get(i), Some(Some(_))));
        }
    }

    /// Does nothing for a greyed row.
    pub(crate) fn open_link(&mut self, i: usize) -> Reply {
        match self.links.rows.get(i) {
            Some(Some(e)) => launch(e, &self.loaded.terminal),
            _ => Reply::none(),
        }
    }

    /// Does nothing without a shown entry, or before [`SettingsApp::find_links`]' read landed.
    pub(crate) fn open_program(&mut self, desktop_id: &str, args: &[&str]) -> Reply {
        let Some(e) = self.links.program(desktop_id) else {
            return Reply::none();
        };
        let mut reply = launch(e, &self.loaded.terminal);
        if let Some(argv) = reply.spawn.first_mut() {
            argv.extend(args.iter().map(|a| (*a).into()));
        }
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const SHOWN: &str = "[Desktop Entry]\nType=Application\nName=N\nExec=";

    fn dir(tag: &str, files: &[(&str, String)]) -> PathBuf {
        let d = std::env::temp_dir()
            .join(format!("reprise-settings-links-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for (name, text) in files {
            std::fs::write(d.join(name), text).unwrap();
        }
        d
    }

    #[test]
    fn a_link_finds_its_shown_entry_only() {
        let d = dir(
            "first",
            &[
                ("reprise-network.desktop", format!("{SHOWN}reprise-network\n")),
                ("reprise-printers.desktop", format!("{SHOWN}reprise-printers\nNoDisplay=true\n")),
            ],
        );
        let d2 =
            dir("second", &[("reprise-printers.desktop", format!("{SHOWN}reprise-printers\n"))]);
        assert_eq!(
            find("reprise-network.desktop", std::slice::from_ref(&d)).map(|e| e.exec_line),
            Some("reprise-network".into())
        );
        assert_eq!(
            find("reprise-printers.desktop", &[d.clone(), d2.clone()]),
            None,
            "the first dir's hidden copy wins"
        );
        assert!(find("reprise-printers.desktop", &[d2]).is_some());
        assert_eq!(find("reprise-updates.desktop", &[d]), None);
    }

    #[test]
    fn an_entry_that_opens_a_file_starts_nothing_from_a_link() {
        // It hands a file to `xdg-open`, which would run it unasked.
        let text = format!("{SHOWN}xdg-open /home/u/a.exe\n");
        let d = dir("document", &[("reprise-sound.desktop", text)]);
        let entry = find("reprise-sound.desktop", &[d]).unwrap();
        assert!(launch(&entry, "foot").spawn.is_empty());
    }

    #[test]
    fn every_link_rows_program_ships_a_shown_entry() {
        let apps = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../data/apps");
        for p in links() {
            assert!(
                find(p.id, std::slice::from_ref(&apps)).is_some(),
                "{} is missing or hidden",
                p.id
            );
        }
    }
}
