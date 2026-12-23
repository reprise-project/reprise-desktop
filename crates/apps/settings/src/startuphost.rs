//! Startup's Add...: the program chooser over the installed programs, by name. Its Browse...
//! opens the file dialog for a desktop entry or a program file that no menu lists.

use crate::homeread::Then;
use crate::registry::{self, Page};
use crate::{Chooser, Choosing, SettingsApp, autostart};
use repriseapp::openwith::ChooserInput;
use reprisefs::apps::DesktopId;
use reprisekit::controls::openwith::{OpenWith, Program, Target};
use reprisekit::tr;
use std::path::{Path, PathBuf};

/// The programs the chooser lists, by name, each with its desktop entry's file: the shown entries
/// under `dirs`, as the Start menu lists them.
pub(crate) fn installed_in(dirs: &[PathBuf]) -> Vec<(Program, PathBuf)> {
    let (apps, files) = reprisefs::apps::scan_files(dirs);
    let (_, others, _) = reprisefs::apps::chooser_groups(&apps, None, None, &|_| false);
    (others.into_iter())
        .filter_map(|i| {
            let a = &apps[i];
            let program = Program {
                id: a.id.to_string(),
                name: reprisefs::apps::shown_name(&apps, a),
                icon: a.icon.clone(),
                tell: a.id.stem().into(),
            };
            Some((program, files.get(&a.id)?.path.clone()))
        })
        .collect()
}

/// The programs Add... offers: those [`installed_in`] `dirs` lists, less those autostart has a file
/// for in the user's folder `user` or a system folder under `config_dirs`
/// ([`autostart::existing`]).
pub(crate) fn startable(
    dirs: &[PathBuf],
    user: &Path,
    config_dirs: &[PathBuf],
) -> Vec<(Program, PathBuf)> {
    let mut programs = installed_in(dirs);
    programs.retain(|(p, _)| {
        DesktopId::from_file_name(&p.id)
            .is_some_and(|id| autostart::existing(user, config_dirs, id.stem()).is_none())
    });
    programs
}

/// The desktop id `path` has under one of the applications folders `dirs`: `games/foo.desktop`
/// is `games-foo.desktop`.
pub(crate) fn id_under(dirs: &[PathBuf], path: &Path) -> Option<DesktopId> {
    dirs.iter().find_map(|d| {
        let parts: Option<Vec<&str>> = (path.strip_prefix(d).ok()?.components())
            .map(|c| c.as_os_str().to_str())
            .collect();
        DesktopId::from_file_name(&parts?.join("-"))
    })
}

impl SettingsApp {
    /// Add...: reads the installed programs on [`SettingsApp::home`] and offers them; a read
    /// past its wait greys Add... and offers them when it lands.
    pub(crate) fn open_startup_chooser(&mut self) {
        let dirs = self.app_dirs.clone();
        let user = self.user_autostart();
        let config_dirs = self.autostart_config_dirs.clone();
        let read = move || startable(&dirs, &user, &config_dirs);
        match self.ask_home("startup-programs", |l| &l.startup_programs, read) {
            Some(programs) => self.offer_startup(programs),
            None => {
                self.startup_reading = true;
                self.sync_startup_buttons();
            }
        }
    }

    /// A late read of the programs landed: Add... is live again, and the chooser opens if the
    /// Startup page still shows and no dialog covers it.
    pub(crate) fn startup_programs_landed(&mut self, programs: Vec<(Program, PathBuf)>) {
        self.startup_reading = false;
        self.sync_startup_buttons();
        if registry::open(&self.sheet) == Page::Startup && self.dialogs_up().next().is_none() {
            self.offer_startup(programs);
        }
    }

    /// The chooser over `programs`, none picked until the user picks one.
    pub(crate) fn offer_startup(&mut self, programs: Vec<(Program, PathBuf)>) {
        let files = (programs.iter())
            .map(|(p, path)| (p.id.clone(), path.clone()))
            .collect();
        let list = programs.into_iter().map(|(p, _)| p).collect();
        let mut ow = OpenWith::new("", Vec::new(), list);
        ow.target = Target::Startup;
        self.chooser = Some(Chooser {
            purpose: Choosing::Startup(files),
            stand_in: None,
            ow,
            input: ChooserInput::opened(false),
            icon: None,
            row_icons: Vec::new(),
            icons_due: true,
        });
    }

    /// Browse... picked `path`: an entry from an applications folder keeps its desktop id.
    pub(crate) fn browsed_startup(&mut self, path: &Path) {
        let id = id_under(&self.app_dirs, path);
        self.add_startup(path, id.as_ref());
    }

    /// `path`, a desktop entry or a program file, joins the user's autostart folder under `id`,
    /// else its file's stem, on [`SettingsApp::home`]; an add past its wait is a write a close
    /// holds, taken in by [`SettingsApp::startup_added`] when it lands.
    pub(crate) fn add_startup(&mut self, path: &Path, id: Option<&DesktopId>) {
        let user = self.user_autostart();
        let config_dirs = self.autostart_config_dirs.clone();
        self.startup_new = autostart::entry_id(path, id).ok();
        let (file, id) = (path.to_path_buf(), id.cloned());
        let add = move || autostart::add(&user, &file, id.as_ref(), &config_dirs).map(drop);
        let what = format!("the autostart entry for {}", path.display());
        let then = Then::StartupAdded(path.to_path_buf());
        if let Some(added) = self.write_on_home(what, then, add) {
            self.startup_added(path, added);
        }
    }

    /// The add of `path` landed: a failure says why, and the list is read again.
    pub(crate) fn startup_added(&mut self, path: &Path, added: std::io::Result<()>) {
        if let Err(e) = added {
            log::warn!("add {}: {e}", path.display());
            self.startup_new = None;
            // A close held for the write shows the sheet again, under its box.
            self.closing = false;
            self.close_by = None;
            self.fail(&tr!(
                "filepick-cannot-add",
                path = path.display().to_string(),
                why = e.to_string()
            ));
        }
        self.rescan();
    }
}
