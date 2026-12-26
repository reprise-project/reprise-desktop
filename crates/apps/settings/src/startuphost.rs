//! Startup's Add...: the program chooser, whose Browse... takes a desktop entry or a program file
//! that no menu lists.

use crate::homeread::Then;
use crate::registry::{self, Page};
use crate::{Chooser, Choosing, Reply, SettingsApp, autostart};
use repriseapp::openwith::ChooserInput;
use reprisefs::apps::DesktopId;
use reprisekit::controls::openwith::{OpenWith, Program, Target};
use reprisekit::tr;
use std::path::{Path, PathBuf};

/// The entries the Start menu shows, each with its desktop entry's file.
pub(crate) fn installed_in(dirs: &[PathBuf]) -> Vec<(Program, PathBuf)> {
    let (apps, files) = reprisefs::apps::scan_files(dirs);
    let (_, others, _) = reprisefs::apps::chooser_groups(&apps, None, None);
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

/// What [`installed_in`] lists, less what autostart has a file for already.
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

/// `games/foo.desktop` is `games-foo.desktop`.
pub(crate) fn id_under(dirs: &[PathBuf], path: &Path) -> Option<DesktopId> {
    dirs.iter().find_map(|d| {
        let parts: Option<Vec<&str>> =
            (path.strip_prefix(d).ok()?.components()).map(|c| c.as_os_str().to_str()).collect();
        DesktopId::from_file_name(&parts?.join("-"))
    })
}

impl SettingsApp {
    /// A read past its wait greys Add... and offers the programs when it lands.
    pub(crate) fn open_startup_chooser(&mut self) -> Reply {
        let dirs = self.app_dirs.clone();
        let user = self.user_autostart();
        let config_dirs = self.autostart_config_dirs.clone();
        let read = move || startable(&dirs, &user, &config_dirs);
        match self.ask_home("startup-programs", read, Self::startup_programs_landed) {
            Some(programs) => self.offer_startup(programs),
            None => {
                self.startup_reading = true;
                self.sync_startup_buttons();
            }
        }
        Reply::redraw_all()
    }

    /// The chooser opens only while the Startup page still shows and no dialog covers it.
    pub(crate) fn startup_programs_landed(&mut self, programs: Vec<(Program, PathBuf)>) {
        self.startup_reading = false;
        self.sync_startup_buttons();
        if registry::open(&self.sheet) == Page::Startup && self.dialogs_up().next().is_none() {
            self.offer_startup(programs);
        }
    }

    pub(crate) fn offer_startup(&mut self, programs: Vec<(Program, PathBuf)>) {
        let files = (programs.iter()).map(|(p, path)| (p.id.clone(), path.clone())).collect();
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

    /// An entry from an applications folder keeps its desktop id.
    pub(crate) fn browsed_startup(&mut self, path: &Path) {
        let id = id_under(&self.app_dirs, path);
        self.add_startup(path, id.as_ref());
    }

    /// Added under `id`, else the file's stem. A close holds an add past its wait;
    /// [`SettingsApp::startup_added`] takes it when it lands.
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

    /// A failure says why; the list is read again.
    pub(crate) fn startup_added(&mut self, path: &Path, added: std::io::Result<()>) {
        if let Err(e) = added {
            log::warn!("add {}: {e}", path.display());
            self.startup_new = None;
            // A close held for the write shows the sheet again, under its box.
            self.stay_open();
            self.fail(&tr!(
                "filepick-cannot-add",
                path = path.display().to_string(),
                folder = self.user_autostart().display().to_string(),
                why = reprisekit::ioerr::why(&e)
            ));
        }
        self.rescan();
    }
}
