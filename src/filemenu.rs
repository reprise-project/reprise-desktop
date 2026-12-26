//! The icon menu (`desktopview::icon_menu`) for a file or folder found by search: with Open file
//! location added, and Rename greyed, as a search row has no field to rename in.

use std::path::{Path, PathBuf};

use reprisefs::apps;
use reprisefs::dropdata::Mark;
use reprisefs::itemmenu::{Facts, Kind, Verb};
use reprisefs::program::{Confirm, ScriptOpen};
use reprisefs::props::Opening;
use reprisekit::controls::menu::MenuItem;
use reprisekit::tr;

use crate::compositor::State;
use crate::desktop::{self, Target};
use crate::desktopview::DesktopCommand::{self, Item};
use crate::desktopview::{entry, icon_menu, kind_of, pastes};
use crate::dragview::{DragSource, DropOp, DropTarget};
use crate::menuview::{Rows, split};

pub fn file_menu(f: &Facts) -> Rows<DesktopCommand> {
    let mut rows = icon_menu(f);
    let after_open =
        rows.iter().position(|(i, _)| matches!(i, MenuItem::Separator)).unwrap_or(rows.len());
    let location = entry(&tr!("start-open-location"));
    rows.insert(after_open, (location, Some(DesktopCommand::OpenFileLocation)));
    for (item, command) in &mut rows {
        if *command == Some(Item(Verb::Rename)) {
            *item = item.clone().enabled(false);
        }
    }
    rows
}

fn found_menu(
    path: &Path,
    facts: &desktop::FileFacts,
    script_open: ScriptOpen,
    mime: Option<&str>,
    has_lp: bool,
) -> Facts {
    let compress = (facts.compress.clone()).filter(|_| mime != Some("application/zip"));
    if facts.is_dir {
        return Facts { compress, ..Facts::new(Kind::Folder) };
    }
    Facts {
        print: reprisefs::props::prints(mime, has_lp),
        edit: reprisefs::props::editor(path, mime).is_some(),
        background: crate::desktopview::is_background(&facts.target),
        allow_launching: facts.allow_launching,
        compress,
        disk_image: matches!(facts.target, Target::Open(_))
            && mime.is_some_and(reprisefs::udisks::is_disk_image),
        ..Facts::new(kind_of(false, &facts.target, script_open))
    }
}

impl State {
    /// `facts` come from the search's read.
    pub(crate) fn file_menu_rows(
        &self,
        path: &Path,
        facts: &desktop::FileFacts,
    ) -> Rows<DesktopCommand> {
        let mime = (!facts.is_dir)
            .then(|| path.file_name())
            .flatten()
            .and_then(|n| self.with_mime(|db| db.mime_of_name(&n.to_string_lossy())));
        let tools = self.apps_watch.tools;
        file_menu(&Facts {
            paste: pastes(facts.is_dir, &facts.target, None, self.clip_pastable()),
            no_bsdtar: !tools.bsdtar,
            ..found_menu(path, facts, self.config.script_open, mime.as_deref(), tools.lp)
        })
    }

    pub(crate) fn found_file_menu(
        &self,
        search: &crate::search::FileSearch,
        section: usize,
        row: usize,
    ) -> Option<(Vec<MenuItem>, crate::menuview::MenuKind)> {
        let path = search.path(section, row)?.to_path_buf();
        let facts = search.facts_of(&path);
        let (items, commands) = split(self.file_menu_rows(&path, &facts));
        let facts = Box::new(facts);
        let kind = crate::menuview::MenuKind::File { commands, path, facts };
        Some((items, kind))
    }

    /// As its icon on the desktop would. A file opens through [`State::open_document`], a launcher
    /// through [`State::launch_launcher`].
    fn found_opening(&self, facts: &desktop::FileFacts) -> Result<Opening, apps::ExecRefused> {
        Ok(match &facts.target {
            Target::Open(dir) if facts.is_dir => {
                Opening { argv: apps::open_folder_argv(dir), app: None, dir: None }
            }
            target => self.with_mime(|db| {
                desktop::opening(target, db, &self.app_index, &self.config.terminal)
            })?,
        })
    }

    pub(crate) fn open_found(&mut self, facts: &desktop::FileFacts) {
        let how = Confirm::on_open(self.config.confirm_scripts);
        self.open_found_as(facts, self.config.script_open, how);
    }

    fn open_found_as(&mut self, facts: &desktop::FileFacts, open: ScriptOpen, how: Confirm) {
        match &facts.target {
            Target::Run(file, program) => self.run_program(file, *program, open, how),
            Target::Open(file) if !facts.is_dir => self.open_document(file, None, how, true),
            Target::Launch(app) => self.launch_launcher((**app).clone()),
            _ => match self.found_opening(facts) {
                Ok(open) => self.spawn_opening_activated(&open),
                Err(refused) => self.exec_refused(&refused),
            },
        }
    }

    pub(crate) fn file_command(
        &mut self,
        cmd: DesktopCommand,
        path: PathBuf,
        facts: &desktop::FileFacts,
    ) {
        use DesktopCommand as Dc;
        let source = || vec![DragSource::file(path.clone())];
        match cmd {
            Item(Verb::Open | Verb::Explore) => self.open_found(facts),
            Item(Verb::Run(open)) => self.open_found_as(facts, open, Confirm::Skip),
            Item(Verb::AllowLaunching) => self.ask_allow_launching(path),
            Dc::OpenFileLocation => self.open_file_location(&path),
            Item(Verb::DiskUsage) => self.spawn_disk_usage(path),
            Item(Verb::CopyAsPath) => self.copy_paths(&[path]),
            Item(Verb::Compress) => self.zip_files(vec![path]),
            Item(Verb::Mount) => self.mount_image(&path),
            Dc::OpenInProgram => self.open_image_in_program(&path),
            Item(Verb::OpenTerminal) => self.spawn_terminal_in(&path),
            Item(Verb::EditText) => {
                self.spawn_argv_activated(&reprisefs::program::notepad_argv(&path));
            }
            Item(Verb::StartMenu(add)) => self.put_in_start_menu(path, add),
            Item(verb @ (Verb::Print | Verb::Edit)) => {
                self.print_or_edit(vec![path], verb == Verb::Print)
            }
            Item(Verb::Background) => self.set_background(path),
            Dc::OpenWithApp(app) => self.open_files_with(vec![path], &app),
            Dc::ChooseProgram => self.choose_program(&path),
            Dc::SendToDest(dest) => {
                self.send_sources_to(dest, &[DragSource::file(path)], None, facts.is_dir)
            }
            Item(verb @ (Verb::Cut | Verb::Copy)) => {
                if self.desktop_locked() {
                    return;
                }
                let clip = crate::clipboard::FileClip { paths: vec![path], cut: verb == Verb::Cut };
                if let Some(offers) = crate::clipboard::file_offers(&clip) {
                    self.clip_offer_each(offers, Mark::Host);
                }
            }
            Item(Verb::Paste) => self.paste_files(DropTarget::Folder(path), false),
            Dc::PasteOpen => {
                if let Target::Launch(app) = &facts.target {
                    self.paste_open((**app).clone());
                }
            }
            Item(Verb::CreateShortcut) => {
                if let Some(dir) = path.parent().map(Path::to_path_buf) {
                    self.perform_all(&source(), &DropTarget::Folder(dir), DropOp::Shortcut);
                }
            }
            Item(Verb::Delete) => self.delete_files(vec![path], false),
            Item(Verb::Properties) => self.show_properties(&[path]),
            _ => {}
        }
    }

    /// The launcher's Ctrl+Enter too.
    pub(crate) fn open_file_location(&mut self, path: &Path) {
        self.spawn_argv_activated(&apps::open_location_argv(path));
    }

    /// An empty database without a desktop.
    pub(crate) fn with_mime<R>(&self, f: impl FnOnce(&apps::MimeDb) -> R) -> R {
        match self.desktop.as_ref() {
            Some(v) => f(&v.mime),
            None => f(&apps::MimeDb::empty()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisefs::program::Program;

    fn labels(items: &[MenuItem]) -> Vec<(String, bool)> {
        items
            .iter()
            .filter_map(|i| match i {
                MenuItem::Entry { label, enabled, .. } => Some((label.clone(), *enabled)),
                _ => None,
            })
            .collect()
    }

    /// No stat: a path that is gone keeps the rows it was found with.
    #[test]
    fn a_found_paths_menu_comes_from_its_facts() {
        let gone = Path::new("/nonexistent/reprise-found/tool.desktop");
        let rows = |facts: &desktop::FileFacts| {
            split(file_menu(&found_menu(gone, facts, ScriptOpen::Run, None, true))).1
        };
        let folder = desktop::FileFacts { is_dir: true, ..desktop::FileFacts::plain(gone) };
        assert!(rows(&folder).contains(&Some(Item(Verb::Explore))));
        let untrusted =
            desktop::FileFacts { allow_launching: true, ..desktop::FileFacts::plain(gone) };
        assert!(rows(&untrusted).contains(&Some(Item(Verb::AllowLaunching))));
        assert!(
            !rows(&desktop::FileFacts::plain(gone)).contains(&Some(Item(Verb::AllowLaunching)))
        );
        let script = |program| desktop::FileFacts {
            target: Target::Run(gone.to_path_buf(), program),
            ..desktop::FileFacts::plain(gone)
        };
        assert_eq!(
            rows(&script(Program::Script))[..2],
            [Some(Item(Verb::Run(ScriptOpen::Run))), Some(Item(Verb::Run(ScriptOpen::Terminal)))]
        );
        assert_eq!(rows(&script(Program::Binary))[0], Some(Item(Verb::Open)));
    }

    #[test]
    fn a_found_file_gets_the_icon_menu_with_rename_greyed() {
        let facts = desktop::FileFacts::plain(Path::new("/found/notes.txt"));
        let found = found_menu(
            Path::new("/found/notes.txt"),
            &facts,
            ScriptOpen::Run,
            Some("text/plain"),
            true,
        );
        let (items, commands) = split(file_menu(&found));
        let (icon, icon_commands) = split(icon_menu(&Facts {
            print: reprisefs::props::prints(Some("text/plain"), true),
            edit: true,
            ..Facts::new(Kind::File)
        }));
        let without_location: Vec<_> = commands
            .iter()
            .filter(|c| **c != Some(DesktopCommand::OpenFileLocation))
            .cloned()
            .collect();
        assert_eq!(without_location, icon_commands, "the icon menu's rows");
        let greyed: Vec<String> =
            labels(&items).into_iter().filter(|(_, on)| !on).map(|(l, _)| l).collect();
        assert_eq!(greyed, ["Rename"]);
        assert_eq!(labels(&icon).len() + 1, labels(&items).len());
        assert!(commands.contains(&Some(Item(Verb::OpenWith))));
    }

    #[test]
    fn open_file_location_follows_the_open_group_of_a_found_file_or_folder() {
        let at = |kind| {
            let (items, commands) = split(file_menu(&Facts::new(kind)));
            let i = commands
                .iter()
                .position(|c| *c == Some(DesktopCommand::OpenFileLocation))
                .expect("an Open file location row");
            assert!(
                matches!(&items[i], MenuItem::Entry { label, enabled: true, .. } if label == "Open file location")
            );
            assert!(matches!(items[i + 1], MenuItem::Separator));
            commands[i - 1].clone()
        };
        assert_eq!(at(Kind::File), Some(Item(Verb::OpenWith)));
        assert_eq!(at(Kind::Folder), Some(Item(Verb::DiskUsage)));
        let (_, desktop) = split(icon_menu(&Facts::new(Kind::File)));
        assert!(
            !desktop.contains(&Some(DesktopCommand::OpenFileLocation)),
            "a desktop icon's menu has no Open file location"
        );
    }

    #[test]
    fn a_found_folder_gets_explore_and_paste() {
        let folder = Facts { paste: Some(true), ..Facts::new(Kind::Folder) };
        let (items, commands) = split(file_menu(&folder));
        assert!(commands.contains(&Some(Item(Verb::Explore))));
        assert!(commands.contains(&Some(Item(Verb::OpenTerminal))));
        assert!(commands.contains(&Some(Item(Verb::Paste))));
        assert!(!commands.contains(&Some(Item(Verb::OpenWith))));
        let rename = commands.iter().position(|c| *c == Some(Item(Verb::Rename))).unwrap();
        assert!(matches!(items[rename], MenuItem::Entry { enabled: false, .. }));
    }

    #[test]
    fn a_found_file_compresses_and_a_found_disk_image_mounts() {
        let dir = crate::harness::scratch().join("filemenu-compress");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let iso = dir.join("disk.iso");
        std::fs::write(&iso, "x").unwrap();
        std::fs::write(dir.join("disk.zip"), "x").unwrap();
        let facts = desktop::file_facts(&iso);
        let zip = facts.compress.clone().expect("a zip to make");
        assert_ne!(zip, "disk.zip", "named past the zip already there");
        let menu = |mime| file_menu(&found_menu(&iso, &facts, ScriptOpen::Run, mime, true));
        let (items, commands) = split(menu(Some("application/x-cd-image")));
        let compress = (commands.iter())
            .position(|c| *c == Some(Item(Verb::Compress)))
            .expect("a Compress to row");
        assert!(
            matches!(&items[compress], MenuItem::Entry { label, .. } if label.contains(&zip)),
            "the row names {zip}"
        );
        assert!(commands.contains(&Some(Item(Verb::Mount))));
        assert!(commands.contains(&Some(DesktopCommand::OpenInProgram)));
        let (_, commands) = split(menu(Some("application/zip")));
        assert!(!commands.contains(&Some(Item(Verb::Compress))), "a zip already");
        assert!(!commands.contains(&Some(Item(Verb::Mount))));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_found_untrusted_desktop_file_gets_allow_launching_until_it_is_a_launcher() {
        let dir = std::env::temp_dir().join(format!("reprise-filemenu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tool.desktop");
        std::fs::write(&path, "[Desktop Entry]\nType=Application\nName=Tool\nExec=true\n").unwrap();
        let rows = |path: &Path| {
            let (items, commands) = split(file_menu(&found_menu(
                path,
                &desktop::file_facts(path),
                ScriptOpen::Run,
                None,
                true,
            )));
            (labels(&items), commands)
        };
        let (items, commands) = rows(&path);
        let allow = commands
            .iter()
            .position(|c| *c == Some(Item(Verb::AllowLaunching)))
            .expect("an Allow Launching row");
        assert_eq!(commands[allow - 1], Some(Item(Verb::OpenWith)));
        assert!(!items.iter().any(|(l, _)| l == "Run as..."));

        crate::harness::trust_launcher(&path);
        let (items, commands) = rows(&path);
        assert!(!commands.contains(&Some(Item(Verb::AllowLaunching))));
        assert!(items.contains(&("Run as...".to_string(), false)), "a greyed Run as...");

        let text = dir.join("notes.txt");
        std::fs::write(&text, "x").unwrap();
        assert!(!rows(&text).1.contains(&Some(Item(Verb::AllowLaunching))));
        let link = dir.join("link.desktop");
        std::fs::write(&link, "[Desktop Entry]\nType=Link\nName=L\nURL=https://example.org\n")
            .unwrap();
        assert!(!rows(&link).1.contains(&Some(Item(Verb::AllowLaunching))));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
