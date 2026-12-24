//! The context menu of a file or folder found by search: the desktop's icon menu
//! (`desktopview::icon_menu`), acting on the path as its icon would, with Open file
//! location after its Open group. Rename is greyed, as a search row has no field to
//! rename in.

use std::path::{Path, PathBuf};

use reprisefs::apps;
use reprisefs::dropdata::Mark;
use reprisefs::program::{Confirm, Program, ScriptOpen};
use reprisefs::props::Opening;
use reprisekit::controls::menu::MenuItem;
use reprisekit::tr;

use crate::compositor::State;
use crate::desktop::{self, Target};
use crate::desktopview::{DesktopCommand, IconMenu, entry, icon_menu};
use crate::dragview::{DragSource, DropOp, DropTarget};

/// The icon menu `m` of a found folder or file, with Open file location and Rename greyed.
pub fn file_menu(m: IconMenu) -> (Vec<MenuItem>, Vec<Option<DesktopCommand>>) {
    let (mut items, mut commands) = icon_menu(m);
    let after_open = items
        .iter()
        .position(|i| matches!(i, MenuItem::Separator))
        .unwrap_or(items.len());
    items.insert(after_open, entry(&tr!("dlg-menu-open-file-location")));
    commands.insert(after_open, Some(DesktopCommand::OpenFileLocation));
    for (item, command) in items.iter_mut().zip(&commands) {
        if *command == Some(DesktopCommand::Rename) {
            *item = item.clone().enabled(false);
        }
    }
    (items, commands)
}

/// The rows of a found `path` of type `mime` from its `facts`: the file verbs, and Allow
/// Launching for an untrusted application `.desktop` file, Run as... for a trusted one.
fn found_menu(
    path: &Path,
    facts: &desktop::FileFacts,
    script_open: ScriptOpen,
    mime: Option<&str>,
) -> IconMenu {
    let compress = (facts.compress.clone()).filter(|_| mime != Some("application/zip"));
    if facts.is_dir {
        return IconMenu {
            is_dir: true,
            compress,
            ..IconMenu::default()
        };
    }
    IconMenu {
        print: reprisefs::props::prints(mime, reprisefs::props::has_lp()),
        edit: reprisefs::props::editor(path, mime).is_some(),
        background: crate::desktopview::is_background(&facts.target),
        allow_launching: facts.allow_launching,
        launcher: matches!(facts.target, Target::Launch(_)),
        takes_files: matches!(&facts.target, Target::Launch(app) if app.opens_files()),
        script: matches!(facts.target, Target::Run(_, Program::Script)).then_some(script_open),
        compress,
        disk_image: matches!(facts.target, Target::Open(_))
            && mime.is_some_and(reprisefs::udisks::is_disk_image),
        ..IconMenu::default()
    }
}

impl State {
    /// The menu of a found `path`, built from the `facts` its search read.
    pub(crate) fn file_menu_rows(
        &self,
        path: &Path,
        facts: &desktop::FileFacts,
    ) -> (Vec<MenuItem>, Vec<Option<DesktopCommand>>) {
        let mime = (!facts.is_dir)
            .then(|| path.file_name())
            .flatten()
            .and_then(|n| self.with_mime(|db| db.mime_of_name(&n.to_string_lossy())));
        let m = IconMenu {
            paste: self.clip_pastable(),
            no_bsdtar: !reprisefs::archive::has_bsdtar(),
            ..found_menu(path, facts, self.config.script_open, mime.as_deref())
        };
        file_menu(m)
    }

    /// The menu of found file `row` of `section` in `search`, its commands carrying the path
    /// and the facts the search read.
    pub(crate) fn found_file_menu(
        &self,
        search: &crate::search::FileSearch,
        section: usize,
        row: usize,
    ) -> Option<(Vec<MenuItem>, crate::menuview::MenuKind)> {
        let path = search.path(section, row)?.to_path_buf();
        let facts = search.facts_of(&path);
        let (items, commands) = self.file_menu_rows(&path, &facts);
        let facts = Box::new(facts);
        let kind = crate::menuview::MenuKind::File {
            commands,
            path,
            facts,
        };
        Some((items, kind))
    }

    /// How a found folder, program or web link opens, from its `facts`: as its icon on the desktop
    /// would. A file opens through [`State::open_document`], a launcher through
    /// [`State::launch_launcher`].
    fn found_opening(&self, facts: &desktop::FileFacts) -> Result<Opening, apps::ExecRefused> {
        Ok(match &facts.target {
            Target::Open(dir) if facts.is_dir => Opening {
                argv: apps::open_folder_argv(dir),
                app: None,
                dir: None,
            },
            target => self.with_mime(|db| {
                desktop::opening(target, db, &self.app_index, &self.config.terminal)
            })?,
        })
    }

    /// Open a found path as its `facts` say: a program runs, a file opens as
    /// [`State::open_document`] says and goes into the recent files once it does.
    pub(crate) fn open_found(&mut self, facts: &desktop::FileFacts) {
        let how = Confirm::on_open(self.config.confirm_scripts);
        self.open_found_as(facts, self.config.script_open, how);
    }

    /// [`Self::open_found`], a script running as `open` says.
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

    /// Row `cmd` of `file_menu` picked for `path`, whose `facts` built the menu.
    pub(crate) fn file_command(
        &mut self,
        cmd: DesktopCommand,
        path: PathBuf,
        facts: &desktop::FileFacts,
    ) {
        use DesktopCommand as Dc;
        let source = || vec![DragSource::file(path.clone())];
        match cmd {
            Dc::Open | Dc::Explore => self.open_found(facts),
            Dc::Run(open) => self.open_found_as(facts, open, Confirm::Skip),
            Dc::AllowLaunching => {
                if facts.allow_launching {
                    self.ask_allow_launching(path);
                }
            }
            Dc::OpenFileLocation => self.open_file_location(&path),
            Dc::DiskUsage => {
                if facts.is_dir {
                    self.spawn_disk_usage(path);
                }
            }
            Dc::CopyAsPath => self.copy_paths(&[path]),
            Dc::Compress => {
                if facts.compress.is_some() {
                    self.zip_files(vec![path]);
                }
            }
            Dc::Mount => self.mount_image(&path),
            Dc::OpenInProgram => self.open_image_in_program(&path),
            Dc::OpenTerminal => {
                if facts.is_dir {
                    self.spawn_terminal_in(&path);
                }
            }
            Dc::EditText => {
                self.spawn_argv_activated(&reprisefs::program::notepad_argv(&path));
            }
            Dc::StartMenu(add) => self.put_in_start_menu(path, add),
            Dc::Print | Dc::Edit => self.print_or_edit(vec![path], cmd == Dc::Print),
            Dc::SetBackground => self.set_background(path),
            Dc::OpenWithApp(app) => self.open_files_with(vec![path], &app),
            Dc::ChooseProgram => self.choose_program(&path),
            Dc::SendToDest(row) => {
                self.send_sources_to(row, &[DragSource::file(path)], None, facts.is_dir)
            }
            Dc::Cut | Dc::Copy => {
                if self.desktop_locked() {
                    return;
                }
                let clip = crate::clipboard::FileClip {
                    paths: vec![path],
                    cut: cmd == Dc::Cut,
                };
                if let Some(offers) = crate::clipboard::file_offers(&clip) {
                    self.clip_offer_each(offers, Mark::Host);
                }
            }
            Dc::PasteInto => self.paste_files(DropTarget::Folder(path), false),
            Dc::PasteOpen => {
                if let Target::Launch(app) = &facts.target {
                    self.paste_open((**app).clone());
                }
            }
            Dc::CreateShortcut => {
                if let Some(dir) = path.parent().map(Path::to_path_buf) {
                    self.perform_all(&source(), &DropTarget::Folder(dir), DropOp::Shortcut);
                }
            }
            Dc::Trash => self.delete_files(vec![path], false),
            Dc::IconProperties => self.show_properties(&[path]),
            _ => {}
        }
    }

    /// Explorer on `path`'s folder with `path` selected; the launcher's
    /// Ctrl+Enter too.
    pub(crate) fn open_file_location(&mut self, path: &Path) {
        self.spawn_argv_activated(&apps::open_location_argv(path));
    }

    /// `f` over the desktop's MIME database, an empty one without a desktop.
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

    fn labels(items: &[MenuItem]) -> Vec<(String, bool)> {
        items
            .iter()
            .filter_map(|i| match i {
                MenuItem::Entry { label, enabled, .. } => Some((label.clone(), *enabled)),
                _ => None,
            })
            .collect()
    }

    /// A found path's menu comes from the facts its search read, with no stat: a path that is
    /// gone keeps the folder or launcher rows it was found with.
    #[test]
    fn a_found_paths_menu_comes_from_its_facts() {
        let gone = Path::new("/nonexistent/reprise-found/tool.desktop");
        let rows = |facts: &desktop::FileFacts| {
            file_menu(found_menu(gone, facts, ScriptOpen::Run, None)).1
        };
        let folder = desktop::FileFacts {
            is_dir: true,
            ..desktop::FileFacts::plain(gone)
        };
        assert!(rows(&folder).contains(&Some(DesktopCommand::Explore)));
        let untrusted = desktop::FileFacts {
            allow_launching: true,
            ..desktop::FileFacts::plain(gone)
        };
        assert!(rows(&untrusted).contains(&Some(DesktopCommand::AllowLaunching)));
        assert!(
            !rows(&desktop::FileFacts::plain(gone)).contains(&Some(DesktopCommand::AllowLaunching))
        );
        let script = |program| desktop::FileFacts {
            target: Target::Run(gone.to_path_buf(), program),
            ..desktop::FileFacts::plain(gone)
        };
        assert_eq!(
            rows(&script(Program::Script))[..2],
            [
                Some(DesktopCommand::Run(ScriptOpen::Run)),
                Some(DesktopCommand::Run(ScriptOpen::Terminal))
            ]
        );
        assert_eq!(
            rows(&script(Program::Binary))[0],
            Some(DesktopCommand::Open)
        );
    }

    #[test]
    fn a_found_file_gets_the_icon_menu_with_rename_greyed() {
        let facts = desktop::FileFacts::plain(Path::new("/found/notes.txt"));
        let found = found_menu(
            Path::new("/found/notes.txt"),
            &facts,
            ScriptOpen::Run,
            Some("text/plain"),
        );
        let (items, commands) = file_menu(found);
        let (icon, icon_commands) = icon_menu(IconMenu {
            print: reprisefs::props::prints(Some("text/plain"), reprisefs::props::has_lp()),
            edit: true,
            ..IconMenu::default()
        });
        let without_location: Vec<_> = commands
            .iter()
            .filter(|c| **c != Some(DesktopCommand::OpenFileLocation))
            .cloned()
            .collect();
        assert_eq!(without_location, icon_commands, "the icon menu's rows");
        let greyed: Vec<String> = labels(&items)
            .into_iter()
            .filter(|(_, on)| !on)
            .map(|(l, _)| l)
            .collect();
        assert_eq!(greyed, ["Rename"]);
        assert_eq!(labels(&icon).len() + 1, labels(&items).len());
        assert!(commands.contains(&Some(DesktopCommand::OpenWith)));
    }

    #[test]
    fn open_file_location_follows_the_open_group_of_a_found_file_or_folder() {
        let at = |is_dir| {
            let (items, commands) = file_menu(IconMenu {
                is_dir,
                ..IconMenu::default()
            });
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
        assert_eq!(at(false), Some(DesktopCommand::OpenWith));
        assert_eq!(at(true), Some(DesktopCommand::DiskUsage));
        let (_, desktop) = icon_menu(IconMenu::default());
        assert!(
            !desktop.contains(&Some(DesktopCommand::OpenFileLocation)),
            "a desktop icon's menu has no Open file location"
        );
    }

    #[test]
    fn a_found_folder_gets_explore_and_paste() {
        let (items, commands) = file_menu(IconMenu {
            is_dir: true,
            ..IconMenu::default()
        });
        assert!(commands.contains(&Some(DesktopCommand::Explore)));
        assert!(commands.contains(&Some(DesktopCommand::OpenTerminal)));
        assert!(commands.contains(&Some(DesktopCommand::PasteInto)));
        assert!(!commands.contains(&Some(DesktopCommand::OpenWith)));
        let rename = commands
            .iter()
            .position(|c| *c == Some(DesktopCommand::Rename))
            .unwrap();
        assert!(matches!(
            items[rename],
            MenuItem::Entry { enabled: false, .. }
        ));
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
        let menu = |mime| file_menu(found_menu(&iso, &facts, ScriptOpen::Run, mime));
        let (items, commands) = menu(Some("application/x-cd-image"));
        let compress = (commands.iter())
            .position(|c| *c == Some(DesktopCommand::Compress))
            .expect("a Compress to row");
        assert!(
            matches!(&items[compress], MenuItem::Entry { label, .. } if label.contains(&zip)),
            "the row names {zip}"
        );
        assert!(commands.contains(&Some(DesktopCommand::Mount)));
        assert!(commands.contains(&Some(DesktopCommand::OpenInProgram)));
        let (_, commands) = menu(Some("application/zip"));
        assert!(
            !commands.contains(&Some(DesktopCommand::Compress)),
            "a zip already"
        );
        assert!(!commands.contains(&Some(DesktopCommand::Mount)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_found_untrusted_desktop_file_gets_allow_launching_until_it_is_a_launcher() {
        let dir = std::env::temp_dir().join(format!("reprise-filemenu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tool.desktop");
        std::fs::write(
            &path,
            "[Desktop Entry]\nType=Application\nName=Tool\nExec=true\n",
        )
        .unwrap();
        let rows = |path: &Path| {
            let (items, commands) = file_menu(found_menu(
                path,
                &desktop::file_facts(path),
                ScriptOpen::Run,
                None,
            ));
            (labels(&items), commands)
        };
        let (items, commands) = rows(&path);
        let allow = commands
            .iter()
            .position(|c| *c == Some(DesktopCommand::AllowLaunching))
            .expect("an Allow Launching row");
        assert_eq!(commands[allow - 1], Some(DesktopCommand::OpenWith));
        assert!(!items.iter().any(|(l, _)| l == "Run as..."));

        crate::harness::trust_launcher(&path);
        let (items, commands) = rows(&path);
        assert!(!commands.contains(&Some(DesktopCommand::AllowLaunching)));
        assert!(
            items.contains(&("Run as...".to_string(), false)),
            "a greyed Run as..."
        );

        let text = dir.join("notes.txt");
        std::fs::write(&text, "x").unwrap();
        assert!(
            !rows(&text)
                .1
                .contains(&Some(DesktopCommand::AllowLaunching))
        );
        let link = dir.join("link.desktop");
        std::fs::write(
            &link,
            "[Desktop Entry]\nType=Link\nName=L\nURL=https://example.org\n",
        )
        .unwrap();
        assert!(
            !rows(&link)
                .1
                .contains(&Some(DesktopCommand::AllowLaunching))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
