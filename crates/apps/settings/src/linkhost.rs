//! The link rows and page buttons that start a program from its desktop entry, in its app scope;
//! a program without a shown entry greys its row or button.

use crate::SettingsApp;
use crate::pages::PROGRAM_BUTTONS;
use repriseapp::Reply;
use repriseconf::pages::{PROGRAMS, links};
use reprisefs::apps::{
    AppEntry, DesktopId, find_file_in, parse_desktop, program_argv, read_desktop_file,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The entry `id` names: the first of `dirs` holding the file decides; `None` when that one is
/// not shown (`NoDisplay`, `Hidden`, `OnlyShowIn`, `NotShowIn`) or does not parse.
pub(crate) fn find(id: &str, dirs: &[PathBuf]) -> Option<AppEntry> {
    let id = DesktopId::from_file_name(id)?;
    let path = find_file_in(dirs, &id)?;
    parse_desktop(&read_desktop_file(&path).ok()?, &id)
}

/// Start `entry` in its app scope.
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

/// How [`start`] went.
#[derive(Debug, PartialEq)]
pub(crate) enum Start {
    Started,
    /// The program has no shown entry, or its start failed.
    Failed,
    /// The entry was not read, or the program not started, within [`reprisexdg::worker::WAIT`].
    Unread,
}

/// Start program `id`'s shown entry in its app scope, from a process with no Settings window,
/// handed this process's own token.
pub(crate) fn start(id: &str) -> Start {
    let handoff = reprisebus::instance::Handoff::from_env();
    let (job_id, dirs) = (id.to_string(), dirs());
    let read = move || find(&job_id, &dirs);
    let terminal = repriseconf::current().terminal.clone();
    start_in(id, read, terminal, handoff, reprisexdg::worker::WAIT)
}

/// Reads the entry with `read` and starts it, both on a worker: the read and a look at the
/// entry's `Path=` folder may block on files under home. Past `wait` the worker is left on them
/// and the program is not started.
fn start_in(
    id: &str,
    read: impl FnOnce() -> Option<AppEntry> + Send + 'static,
    terminal: String,
    handoff: reprisebus::instance::Handoff,
    wait: std::time::Duration,
) -> Start {
    let id = id.to_string();
    let gave_up = Arc::new(AtomicBool::new(false));
    let late = gave_up.clone();
    let job = move || {
        let Some(e) = read() else {
            return Start::Failed;
        };
        let Ok(argv) = program_argv(&e, &terminal) else {
            return Start::Failed;
        };
        // The forked child enters `Path=` and would outlive Settings if that blocked, so a stall
        // there is taken on this thread.
        if let Some(dir) = &e.path {
            let _ = std::fs::metadata(dir);
        }
        if late.load(Ordering::Acquire) {
            return Start::Unread;
        }
        match repriseapp::spawn_handed(&argv, e.path.as_deref(), Some(&e.id.app_id()), &handoff) {
            Ok(()) => Start::Started,
            Err(err) => {
                log::warn!("start {id}: {err}");
                Start::Failed
            }
        }
    };
    let worker = reprisexdg::worker::Worker::new("settings-entry");
    worker.ask(wait, job).unwrap_or_else(|| {
        gave_up.store(true, Ordering::Release);
        Start::Unread
    })
}

/// Where Settings looks for desktop entries; none under test.
pub(crate) fn dirs() -> Vec<PathBuf> {
    if cfg!(test) {
        Vec::new()
    } else {
        reprisefs::apps::default_dirs()
    }
}

/// Each link row's shown entry, in [`links`] order, whether each of [`PROGRAM_BUTTONS`]'
/// programs has one, and the shown entry of every program a row, button or search opens.
#[derive(Default)]
pub(crate) struct Links {
    pub(crate) rows: Vec<Option<AppEntry>>,
    pub(crate) buttons: Vec<bool>,
    programs: Vec<(&'static str, AppEntry)>,
}

impl Links {
    /// Blocks on the files in `dirs`, which may lie under home.
    fn read(dirs: &[PathBuf]) -> Links {
        let mut ids: Vec<&'static str> = (PROGRAMS.iter().map(|p| p.id))
            .chain(PROGRAM_BUTTONS.iter().map(|(_, program, _)| *program))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let programs: Vec<_> = (ids.into_iter())
            .filter_map(|id| Some((id, find(id, dirs)?)))
            .collect();
        let entry = |id: &str| programs.iter().find(|(i, _)| *i == id).map(|(_, e)| e);
        Links {
            rows: links().map(|p| entry(p.id).cloned()).collect(),
            buttons: (PROGRAM_BUTTONS.iter())
                .map(|(_, program, _)| entry(program).is_some())
                .collect(),
            programs,
        }
    }

    /// Program `desktop_id`'s shown entry, once the read landed.
    fn program(&self, desktop_id: &str) -> Option<&AppEntry> {
        (self.programs.iter())
            .find(|(id, _)| *id == desktop_id)
            .map(|(_, e)| e)
    }
}

impl SettingsApp {
    /// Looks up the link rows' and page buttons' entries on the home worker. Past
    /// [`crate::homeread::HOME_WAIT`] they stay greyed until the read lands.
    pub(crate) fn find_links(&mut self) {
        let dirs = self.app_dirs.clone();
        if let Some(found) = self.ask_home("links", |l| &l.links, move || Links::read(&dirs)) {
            self.links = found;
        }
        self.show_links();
    }

    /// Grey each link row and page button whose program has no shown entry.
    pub(crate) fn show_links(&mut self) {
        for (i, (button, ..)) in PROGRAM_BUTTONS.iter().enumerate() {
            let shown = self.links.buttons.get(i).copied().unwrap_or(false);
            for page in &mut self.sheet.pages {
                page.set_enabled(button, shown);
            }
        }
        let Some(list) = self.sheet.list_mut() else {
            return;
        };
        for i in 0..links().count() {
            list.set_link_enabled(i, matches!(self.links.rows.get(i), Some(Some(_))));
        }
    }

    /// Start link row `i`'s program; nothing for a greyed row.
    pub(crate) fn open_link(&mut self, i: usize) -> Reply {
        match self.links.rows.get(i) {
            Some(Some(e)) => launch(e, &self.loaded.terminal),
            _ => Reply::none(),
        }
    }

    /// Start `desktop_id`'s shown entry with `args` after its command line; nothing when it has
    /// none, or before [`SettingsApp::find_links`]' read landed.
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
        let d = std::env::temp_dir().join(format!(
            "reprise-settings-links-{tag}-{}",
            std::process::id()
        ));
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
                (
                    "reprise-network.desktop",
                    format!("{SHOWN}reprise-network\n"),
                ),
                (
                    "reprise-printers.desktop",
                    format!("{SHOWN}reprise-printers\nNoDisplay=true\n"),
                ),
            ],
        );
        let d2 = dir(
            "second",
            &[(
                "reprise-printers.desktop",
                format!("{SHOWN}reprise-printers\n"),
            )],
        );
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
    fn a_start_with_no_window_hands_on_its_token() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("start", &[]);
        let script = d.join("show-token");
        std::fs::write(
            &script,
            "#!/bin/sh\nprintf %s \"${XDG_ACTIVATION_TOKEN-none}\" >part && mv part token\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let entry = format!("{SHOWN}{}\nPath={}\n", script.display(), d.display());
        std::fs::write(d.join("reprise-test-token.desktop"), entry).unwrap();
        let handoff = reprisebus::instance::Handoff {
            token: Some("t1".into()),
            by_key: false,
        };
        let dirs = vec![d.clone()];
        let read = move || find("reprise-test-token.desktop", &dirs);
        let wait = std::time::Duration::from_secs(60);
        assert_eq!(
            start_in("t", read, String::new(), handoff, wait),
            Start::Started
        );
        let token = d.join("token");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !token.exists() {
            assert!(std::time::Instant::now() < end, "the program started");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(token).unwrap(), "t1");
    }

    /// A copy in the person's folder that hands a file to `xdg-open`, which would run it unasked.
    #[test]
    fn an_entry_that_opens_a_file_starts_nothing_from_a_link_or_a_start() {
        let text = format!("{SHOWN}xdg-open /home/u/a.exe\n");
        let d = dir("document", &[("reprise-sound.desktop", text)]);
        let entry = find("reprise-sound.desktop", &[d]).unwrap();
        assert!(launch(&entry, "foot").spawn.is_empty());
        let handoff = reprisebus::instance::Handoff::default();
        let wait = std::time::Duration::from_secs(60);
        assert_eq!(
            start_in("t", move || Some(entry), String::new(), handoff, wait),
            Start::Failed
        );
    }

    #[test]
    fn a_start_whose_entry_is_unread_within_the_wait_starts_nothing() {
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let read = move || {
            let _ = gate.recv();
            None
        };
        let handoff = reprisebus::instance::Handoff::default();
        let wait = std::time::Duration::from_millis(20);
        assert_eq!(
            start_in("a.desktop", read, String::new(), handoff, wait),
            Start::Unread
        );
        drop(go);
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
