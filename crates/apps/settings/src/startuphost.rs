//! Startup's Add...: the program chooser over the installed programs, by name. Its Browse...
//! opens the file dialog for a desktop entry or a program file that no menu lists.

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
    let (_, others) = reprisefs::apps::chooser_groups(&apps, None, None);
    (others.into_iter())
        .filter_map(|i| {
            let a = &apps[i];
            let program = Program {
                id: a.id.to_string(),
                name: a.name.clone(),
                icon: a.icon.clone(),
                tell: a.id.stem().into(),
            };
            Some((program, files.get(&a.id)?.path.clone()))
        })
        .collect()
}

/// The autostart entry id of desktop id `id`: its stem.
pub(crate) fn entry_id(id: &str) -> Option<String> {
    DesktopId::from_file_name(id).map(|d| d.stem().to_string())
}

impl SettingsApp {
    /// Add...: reads the installed programs on [`SettingsApp::home`] and offers them; a read
    /// past its wait offers them when it lands.
    pub(crate) fn open_startup_chooser(&mut self) {
        let dirs = self.app_dirs.clone();
        let read = move || installed_in(&dirs);
        if let Some(programs) = self.ask_home("startup-programs", |l| &l.startup_programs, read) {
            self.offer_startup(programs);
        }
    }

    /// A late read of the programs landed: the chooser opens if the Startup page still shows and
    /// no dialog covers it.
    pub(crate) fn startup_programs_landed(&mut self, programs: Vec<(Program, PathBuf)>) {
        if registry::open(&self.sheet) == Page::Startup && self.dialogs_up().next().is_none() {
            self.offer_startup(programs);
        }
    }

    /// The chooser over `programs` less those Startup lists already by their id, a system entry
    /// the user turned off included, whose entry a copy would shadow; none picked until the user
    /// picks one.
    pub(crate) fn offer_startup(&mut self, mut programs: Vec<(Program, PathBuf)>) {
        programs.retain(|(p, _)| {
            let id = entry_id(&p.id);
            !self.entries.iter().any(|e| Some(&e.id) == id.as_ref())
        });
        let files = (programs.iter())
            .map(|(p, path)| (p.id.clone(), path.clone()))
            .collect();
        let list = programs.into_iter().map(|(p, _)| p).collect();
        let mut ow = OpenWith::new("", Vec::new(), list);
        ow.target = Target::Startup;
        self.chooser = Some(Chooser {
            purpose: Choosing::Startup(files),
            ow,
            input: ChooserInput::opened(false),
            icon: None,
            row_icons: Vec::new(),
            icons_due: true,
        });
    }

    /// `path`, a desktop entry or a program file, joins the user's autostart folder under `id`,
    /// else its file's stem.
    pub(crate) fn add_startup(&mut self, path: &Path, id: Option<&str>) {
        if let Err(e) = autostart::add(&self.user_autostart(), path, id) {
            log::warn!("add {}: {e}", path.display());
            self.fail(&tr!(
                "filepick-cannot-add",
                path = path.display().to_string(),
                why = e.to_string()
            ));
        }
        self.rescan();
    }
}
