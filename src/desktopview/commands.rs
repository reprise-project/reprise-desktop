use std::path::{Path, PathBuf};

use reprisefs::appimage::OpenIn;
use reprisefs::apps::AppEntry;
use reprisefs::program::{Asked, Confirm, LauncherAsk, Program, Question, ScriptOpen, Shown};
use reprisefs::undo::{SharedUndo, Undoable, file_id};
use reprisefs::{apps, ops, udisks};
use reprisekit::tr;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::{
    compositor::State,
    desktop::{self, IconId, Target},
    dialog::{Dialog, InImage},
    dragview::DropTarget,
    fsjobs::Action,
};

use super::{DeskCell, DesktopCommand};

fn is_gone(path: &Path) -> bool {
    std::fs::metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// Whether no entry is at `path`. A link whose target is gone is one.
pub(crate) fn entry_gone(path: &Path) -> bool {
    !path.is_symlink() && reprisefs::apps::file_gone(path)
}

impl State {
    fn send_to(&mut self, index: usize, row: usize) {
        let Some(view) = self.desktop.as_ref() else {
            return;
        };
        let sources = self.aimed_sources(index, true);
        let beside = view.cells.get(index).map(|c| (c.x, c.y));
        let folder = self.sends_folder(index);
        self.send_sources_to(row, &sources, beside, folder);
    }

    /// Whether the icons a Send To aimed at icon `index` sends hold a folder, which greys Mail
    /// Recipient.
    pub(crate) fn sends_folder(&self, index: usize) -> bool {
        let Some(view) = self.desktop.as_ref() else {
            return false;
        };
        let aimed =
            super::select::aimed_in(&view.entries, &self.selection_around(index), index, true);
        aimed.into_iter().any(|i| view.entries[i].is_dir)
    }

    /// Send To row `row` (of the rows the submenu last listed) for `sources`:
    /// a zip, a desktop shortcut on the cell nearest `beside` (else the first
    /// free one), a mail (none for a `folder` among them), a copy or a share to a phone.
    pub(crate) fn send_sources_to(
        &mut self,
        row: usize,
        sources: &[crate::dragview::DragSource],
        beside: Option<(i32, i32)>,
        folder: bool,
    ) {
        use reprisefs::sendto::SendTo;
        let Some(dest) = (self.desktop.as_ref())
            .and_then(|v| v.send_to.get(row))
            .map(|r| r.dest.clone())
        else {
            return;
        };
        let paths: Vec<PathBuf> = sources.iter().map(|s| s.path().to_path_buf()).collect();
        match dest {
            SendTo::Zip => self.zip_files(paths),
            SendTo::DesktopShortcut => {
                let area = self.desktop_area();
                let (x, y) = beside.unwrap_or((area.x, area.y));
                if let Some(target) = self.desktop_drop_at(x, y) {
                    self.perform_all(sources, &target, crate::dragview::DropOp::Shortcut);
                }
            }
            SendTo::Mail if folder => {}
            SendTo::Mail => self.mail(&paths),
            SendTo::Phone(id) => reprisefs::sendto::send_to_phone(id, &paths),
            SendTo::Folder(dir) => {
                use crate::dragview::DropOp;
                // A copy onto a drive that stopped answering would hold a file action until it
                // answers: a fresh stat of the drive goes first, and one out already sends nothing.
                match self.desktop.as_mut().and_then(|v| v.drives.send_stat(&dir)) {
                    None => self.perform_all(sources, &DropTarget::Folder(dir), DropOp::Copy),
                    Some(false) => self.send_to_not_responding(&dir),
                    Some(true) => {
                        let sources = sources.to_vec();
                        let settled = self.send_to_deadline(dir.clone());
                        self.stat_drive(dir.clone(), move |state, usable| {
                            if !settled.swap(true, std::sync::atomic::Ordering::AcqRel) && usable {
                                state.perform_all(&sources, &DropTarget::Folder(dir), DropOp::Copy);
                            }
                        });
                    }
                }
            }
        }
    }

    /// Arms the deadline of a send waiting on drive `dir`'s stat. The flag settles once, by the
    /// stat landing or the deadline passing; past the deadline the send is dropped.
    fn send_to_deadline(&mut self, dir: PathBuf) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        let settled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let watch = std::sync::Arc::clone(&settled);
        let timer = Timer::from_duration(self.fsjobs.deadline());
        let armed = self.handle.insert_source(timer, move |_, _, state| {
            if !watch.swap(true, std::sync::atomic::Ordering::AcqRel) {
                state.send_to_not_responding(&dir);
            }
            TimeoutAction::Drop
        });
        if let Err(e) = armed {
            log::warn!("send to: no deadline: {}", e.error);
        }
        settled
    }

    /// Mail Recipient: a new mail with `paths` attached, or a box saying why none can be written.
    pub(super) fn mail(&mut self, paths: &[PathBuf]) {
        use reprisefs::sendto::{self, Mail};
        let lists = self.mime_lists.get();
        let handler = self.mime_lists.landed().then(|| {
            (lists.default_app(sendto::MAILTO, &self.app_index)).map(|i| &self.app_index[i])
        });
        let text = match sendto::mail(handler, paths) {
            Mail::Spawn(argv) => return self.spawn_argv_activated(&argv),
            Mail::NoXdgEmail => tr!("desk-mail-no-xdg-email"),
            Mail::NoMailProgram => tr!("desk-mail-no-program"),
            Mail::WebBrowser(name) => tr!("desk-mail-web-browser", name = name),
        };
        let d = crate::dialog::Dialog::error(&tr!("desk-mail-recipient"), text);
        self.open_dialog(d);
    }

    fn send_to_not_responding(&mut self, dir: &Path) {
        log::warn!("send to: {} is not answering; nothing sent", dir.display());
        let text = crate::fsjobs::Action::reads("Send To").not_responding(false);
        self.open_dialog(crate::dialog::Dialog::error(&tr!("desk-send-to"), text));
    }

    /// Allow Launching from the menu of the `.desktop` file at `path`: the launcher box opening
    /// it raises, read off the loop, whose Allow Launching marks only the bytes it showed.
    pub(crate) fn ask_allow_launching(&mut self, path: PathBuf) {
        let terminal = self.config.terminal.clone();
        self.spawn_job(move || {
            let found = launcher_found(&path, &terminal);
            Box::new(move |state: &mut State| {
                if let Some(found) = found {
                    state.raise_launcher(path, found);
                }
            })
        });
    }

    /// The box for what [`launcher_found`] read of the `.desktop` file at `path`.
    fn raise_launcher(&mut self, path: PathBuf, found: LauncherFound) {
        match found {
            LauncherFound::Ask(ask) => self.ask_launcher(path, &ask),
            LauncherFound::Refused => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = reprisefs::program::launcher_refused_text(&name);
                let d = Dialog::error(&reprisefs::program::ask_title(), text);
                self.open_dialog(d);
            }
        }
    }

    /// The launcher box `ask`'s Allow Launching on the `.desktop` file at `path`: marked while it
    /// holds the bytes the box showed and the plan the box showed launched, or asked about again
    /// on a fresh box when the file holds others ([`apps::allow_shown`]).
    pub(crate) fn allow_shown(&mut self, path: PathBuf, ask: LauncherAsk) {
        let Some(plan) = ask.plan else {
            return;
        };
        let history = self.desktop_history();
        let terminal = self.config.terminal.clone();
        let action = Action::changes("Allow Launching", State::rescan_desktop);
        self.spawn_fs_action(action, move |gate| {
            if !gate.change(&path) {
                return Box::new(|_| {});
            }
            let allowed = apps::allow_shown(&path, &ask.digest).map(|allowed| match allowed {
                apps::Allowed::Launches(_) => Ok(plan),
                apps::Allowed::Changed(found) => {
                    Err(Box::new(LauncherAsk::new(&path, &found, &terminal)))
                }
            });
            if matches!(allowed, Ok(Ok(_))) {
                history.iter().for_each(SharedUndo::clear);
            }
            Box::new(move |state: &mut State| {
                match allowed {
                    Ok(Ok(plan)) => state.launch_plan(&plan),
                    Ok(Err(ask)) => state.ask_launcher(path.clone(), &ask),
                    Err(e) => state.allow_failed(&path, &e),
                }
                state.rescan_desktop();
            })
        });
    }

    /// Raise the launcher box `ask` for the `.desktop` file at `path`.
    fn ask_launcher(&mut self, path: PathBuf, ask: &LauncherAsk) {
        let t = &self.config.theme;
        let (px, u) = (t.fonts.size_px, t.text);
        let d = Dialog::ask_launcher(path, ask, &self.text, px, u);
        self.open_dialog(d);
    }

    /// The error box for Allow Launching on `path` failing with `e`.
    fn allow_failed(&mut self, path: &Path, e: &std::io::Error) {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        let text = tr!(
            "desk-allow-launching-failed",
            name = name.as_ref(),
            error = apps::allow_failed_why(e)
        );
        let d = crate::dialog::Dialog::error(&tr!("desk-allow-launching"), text);
        self.open_dialog(d);
    }

    /// The folder icon `index` opens: a folder's or a place's, None for any other icon.
    fn icon_folder(&self, index: usize) -> Option<PathBuf> {
        let entry = self.desktop.as_ref()?.entries.get(index)?;
        match &entry.target {
            Target::Open(dir) if entry.is_dir || matches!(entry.kind, desktop::Kind::Place(_)) => {
                Some(dir.clone())
            }
            _ => None,
        }
    }

    pub fn open_icon(&mut self, index: usize) {
        let how = Confirm::on_open(self.config.confirm_scripts);
        self.open_icon_as(index, self.config.script_open, how);
    }

    /// [`Self::open_icon`], a script running as `open` says and asking first as `how` says.
    fn open_icon_as(&mut self, index: usize, open: ScriptOpen, how: Confirm) {
        let Some(view) = self.desktop.as_ref() else {
            return;
        };
        let Some(entry) = view.entries.get(index) else {
            return;
        };
        let argv: Vec<std::ffi::OsString> = match &entry.target {
            Target::Launch(app) => {
                let (app, pin) = (app.clone(), crate::dialog::Pin::Icon(entry.path.clone()));
                let start = app.clone();
                return self.start_pin(*app, pin, move |state: &mut State| {
                    state.launch_launcher(*start)
                });
            }
            Target::Uri(_) => match desktop::place_argv(entry) {
                Some(argv) => argv.into_iter().map(Into::into).collect(),
                None => return,
            },
            Target::Run(file, program) => {
                let (file, program) = (file.clone(), *program);
                return self.run_program(&file, program, open, how);
            }
            // No stat: the file or folder may be on a mount that does not answer.
            Target::Open(dir) if entry.is_dir => apps::open_folder_argv(dir),
            Target::Open(file) => {
                let file = file.clone();
                return self.open_document(&file, None, how, false);
            }
        };
        self.spawn_argv_activated(&argv);
    }

    /// Open `path` in `with`, else its type's default program, asking first as security.md
    /// "Launchers and scripts" says; without `with`, a launcher allowed to launch does, and one not
    /// allowed yet asks with [`Dialog::ask_launcher`]. The disk checks run off the loop.
    pub(crate) fn open_document(
        &mut self,
        path: &Path,
        with: Option<AppEntry>,
        how: Confirm,
        recent: bool,
    ) {
        self.open_document_at(path.to_path_buf().into(), with, how, recent)
    }

    /// [`State::open_document`] on what a document shortcut names, a folder in Explorer.
    pub(crate) fn open_document_at(
        &mut self,
        doc: apps::Document,
        with: Option<AppEntry>,
        how: Confirm,
        recent: bool,
    ) {
        let programs = with.is_none().then(|| self.app_index.clone());
        let open = self.config.script_open;
        let terminal = self.config.terminal.clone();
        self.spawn_job(move || {
            if with.is_none() && reprisefs::appimage::gone_from_its_entry(&doc.file) {
                return Box::new(move |state: &mut State| {
                    state.open_dialog(Dialog::ask_remove_from_start(doc.file))
                });
            }
            if with.is_none() && is_gone(&doc.file) {
                return Box::new(move |state: &mut State| {
                    state.open_dialog(Dialog::file_gone(&doc.file))
                });
            }
            let doc = match with
                .is_none()
                .then(|| apps::reached(doc.clone(), &terminal))
            {
                Some(apps::Reached::File(doc)) => doc,
                Some(apps::Reached::Shortcut(opening)) => {
                    return Box::new(move |state: &mut State| match opening {
                        Ok(opening) => state.spawn_opening_activated(&opening),
                        Err(refused) => state.exec_refused(&refused),
                    });
                }
                None => doc,
            };
            let path = doc.file.clone();
            if with.is_none() && path.is_dir() {
                return Box::new(move |state: &mut State| {
                    state.spawn_argv_activated(&apps::open_folder_argv(&path))
                });
            }
            if let Err(e) = how.holds(&path) {
                return Box::new(move |state: &mut State| state.run_failed(&path, &e));
            }
            let program = (std::fs::metadata(&path).ok())
                .and_then(|m| reprisefs::program::program(&path, &m));
            let mime = apps::mime_of_file(&apps::mime_globs(), &path);
            let image = with.is_none() && mime.as_deref().is_some_and(udisks::is_disk_image);
            let archive = with.is_none()
                && (mime.as_deref().zip(programs.as_ref()))
                    .is_some_and(|(m, apps)| reprisefs::archive::opens_as_folder(m, apps));
            let launcher = (with.is_none() && program.is_none())
                .then(|| launcher_found(&path, &terminal))
                .flatten();
            let with = with.or_else(|| {
                reprisefs::props::opener(&path, mime.as_deref(), programs.as_ref()?).cloned()
            });
            let asked = (program.is_none() && !image)
                .then(|| Asked::opening(&path, mime.as_deref(), with.as_ref(), how))
                .flatten()
                .map(|asked| Question::new(&path, asked));
            Box::new(move |state: &mut State| {
                if let Some(program) = program {
                    return state.run_program(&path, program, open, how);
                }
                if let Some(found) = launcher {
                    return state.raise_launcher(path, found);
                }
                if image {
                    return state.open_dialog(Dialog::ask_mount(path));
                }
                if let Some(q) = asked {
                    let d = match q.asked {
                        Asked::Allow => Dialog::ask_allow(path, open, &q),
                        Asked::CannotRun { .. } => {
                            Dialog::error(&reprisefs::program::ask_title(), q.text(&path))
                        }
                        _ => Dialog::ask_open(path, with.map(|e| e.id), recent, &q),
                    };
                    return state.open_dialog(d);
                }
                if archive {
                    return state.browse_archive(&path);
                }
                let Some(app) = &with else {
                    return state.choose_program(&path);
                };
                if let Some(image) = reprisefs::appimage::of_entry(app) {
                    let how = match how {
                        Confirm::Answered(_) => Confirm::Ask,
                        how => how,
                    };
                    let open = InImage {
                        image,
                        docs: vec![path],
                        recent,
                    };
                    return state.open_in_image(open, how);
                }
                let terminal = &state.config.terminal;
                match reprisefs::props::open_document(&doc, mime.as_deref(), app, terminal) {
                    Ok(opening) => state.spawn_opening_activated(&opening),
                    Err(refused) => return state.exec_refused(&refused),
                }
                if recent {
                    state.record_recent(vec![path], with);
                }
            }) as crate::fsjobs::OnLoop
        });
    }

    /// Takes the AppImage at `path` out of the Start menu ([`Dialog::ask_remove_from_start`]).
    pub(crate) fn remove_from_start(&mut self, path: PathBuf) {
        self.spawn_job(move || {
            let done = reprisefs::appimage::remove(&path);
            Box::new(move |state: &mut State| {
                if let Err(e) = done {
                    let (title, text) = reprisefs::appimage::failed_box(&path, &e);
                    state.open_dialog(Dialog::error(&title, text));
                }
            })
        });
    }

    /// Sends the desktop icon at `path`, its box having asked, or the user's own menu entry there to
    /// the Recycle Bin. Without a bin for it, Delete asks again, as the icon would go for good.
    pub(crate) fn recycle_icon(&mut self, path: PathBuf) {
        self.recycle(vec![path], |_| true);
    }

    /// [`State::recycle_icon`] on the Start menu entries `left`, but for one whose program is back
    /// since the box asked.
    pub(crate) fn recycle_leftovers(&mut self, left: Vec<reprisefs::wine::Leftover>) {
        let files = left.into_iter().map(|l| l.file).collect();
        self.recycle(files, reprisefs::wine::is_left);
    }

    /// Sends those of `files` that `still` holds for, asked off the loop, to the Recycle Bin. One
    /// that is gone already asks nothing, and the programs are scanned again, as they still list it.
    fn recycle(&mut self, mut files: Vec<PathBuf>, still: fn(&Path) -> bool) {
        self.spawn_job(move || {
            let before = files.len();
            files.retain(|f| !entry_gone(f));
            let stale = files.len() < before;
            files.retain(|f| {
                still(f)
                    && reprisefs::trash::trash(f, None)
                        .inspect_err(|e| log::warn!("{}: {e}", f.display()))
                        .is_err()
            });
            Box::new(move |state: &mut State| {
                if stale {
                    crate::appindex::arm(state);
                }
                if !files.is_empty() {
                    state.trash_files(files);
                }
            })
        });
    }

    /// Open on the disk image at icon `index` ([`State::open_image_in_program`]).
    fn open_in_program(&mut self, index: usize) {
        let path = (self.desktop.as_ref())
            .and_then(|v| v.entries.get(index))
            .map(|e| e.path.clone());
        if let Some(path) = path {
            self.open_image_in_program(&path);
        }
    }

    /// Open on the disk image at `path`: its type's program, past the Mount default; with none
    /// set, the Open With chooser.
    pub(crate) fn open_image_in_program(&mut self, path: &Path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let app =
            (self.with_mime(|db| db.mime_of_name(&name))).and_then(|m| self.default_program(&m));
        match app {
            Some(app) => {
                let how = Confirm::on_open(self.config.confirm_scripts);
                self.open_document(path, Some(app), how, true);
            }
            None => self.choose_program(path),
        }
    }

    /// Disk Usage on the folder `dir`.
    pub(crate) fn spawn_disk_usage(&mut self, dir: PathBuf) {
        self.spawn_argv_activated(&[std::ffi::OsString::from("reprise-diskusage"), dir.into()]);
    }

    /// Mount: the disk image at `path` set up read-only and mounted as Explorer's Mount does, then
    /// its folder opened; a failure raises a box. UDisks2 is a bus call, so it runs off the loop.
    pub(crate) fn mount_image(&mut self, path: &Path) {
        let path = path.to_path_buf();
        self.spawn_job(move || {
            let mounted = match reprisefs::udisks::Udisks::system() {
                Some(udisks) => udisks.mount_image(&path).map_err(|e| (e.kind, e.message)),
                None => Err((
                    reprisefs::udisks::ErrorKind::Other,
                    tr!("desk-udisks-not-running"),
                )),
            };
            Box::new(move |state: &mut State| match mounted {
                Ok(at) => state.spawn_argv_activated(&apps::open_folder_argv(&at)),
                Err((reprisefs::udisks::ErrorKind::Cancelled, _)) => {}
                Err((_, text)) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let title = tr!("desk-mount-failed-title", name = name.as_ref());
                    state.open_dialog(Dialog::error(&title, text));
                }
            }) as crate::fsjobs::OnLoop
        });
    }

    /// Allow and Run on the program at `path` while it is the file `shown`
    /// ([`reprisefs::program::allow_running`]), off the loop: it then runs as
    /// [`State::run_program`] runs it, unasked, or an error box says why not.
    pub(crate) fn allow_and_run(&mut self, path: PathBuf, open: ScriptOpen, shown: Shown) {
        self.spawn_job(move || {
            let allowed = reprisefs::program::allow_running(&path, shown).map(|allowed| {
                let program = reprisefs::program::program_at(&path).unwrap_or(Program::Binary);
                (program, Confirm::Answered(allowed))
            });
            Box::new(move |state: &mut State| match allowed {
                Ok((program, how)) => state.run_program(&path, program, open, how),
                Err(e) => state.run_failed(&path, &e),
            }) as crate::fsjobs::OnLoop
        });
    }

    /// Opens the documents of `open` in its AppImage ([`reprisefs::appimage::open_in`]), its
    /// question first as `how` says.
    pub(crate) fn open_in_image(&mut self, open: InImage, how: Confirm) {
        self.start_in_image(open, move |image, docs| {
            reprisefs::appimage::open_in(image, docs, how)
        })
    }

    /// [`State::open_in_image`] after Allow and Run on the AppImage as it was `shown`.
    pub(crate) fn allow_and_open_in(&mut self, open: InImage, shown: Shown) {
        self.start_in_image(open, move |image, docs| {
            reprisefs::appimage::allow_and_open_in(image, docs, shown)
        })
    }

    fn start_in_image(
        &mut self,
        open: InImage,
        read: impl FnOnce(&Path, &[PathBuf]) -> std::io::Result<OpenIn> + Send + 'static,
    ) {
        let launch = crate::spawn::Launch {
            tells: Some(self.start_name(None, std::slice::from_ref(&open.image.clone().into()))),
            ..self.new_launch()
        };
        let env = self.env.clone();
        self.spawn_job(move || {
            let image = open.image.as_path();
            let started = read(image, &open.docs).and_then(|how| match how {
                OpenIn::Ask(q) => Ok(Some(q)),
                OpenIn::Run(argv, how) => {
                    let name = image.file_name().unwrap_or_default().to_string_lossy();
                    let app = apps::AppId::new(&name);
                    how.holds(image)?;
                    let dir = image.parent();
                    crate::spawn::try_spawn_held(&argv, app.as_ref(), dir, &env, Some(&launch))?;
                    Ok(None)
                }
            });
            let gone = started.is_err() && reprisefs::appimage::gone_from_its_entry(image);
            Box::new(move |state: &mut State| match started {
                Ok(None) if open.recent => {
                    let app = (state.app_index.iter())
                        .find(|a| reprisefs::appimage::of_entry(a).as_ref() == Some(&open.image))
                        .cloned();
                    state.record_recent(open.docs, app);
                }
                Ok(None) => {}
                Ok(Some(q)) => state.open_dialog(Dialog::ask_open_in(open, &q)),
                Err(_) if gone => state.open_dialog(Dialog::ask_remove_from_start(open.image)),
                Err(e) => state.run_failed(&open.image, &e),
            }) as crate::fsjobs::OnLoop
        });
    }

    /// The error box for the program at `path` that did not start with `e`.
    fn run_failed(&mut self, path: &Path, e: &std::io::Error) {
        log::warn!("run {}: {e}", path.display());
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let text = reprisefs::program::run_failed_text(&name, e);
        self.open_dialog(Dialog::error(&name, text));
    }

    /// Run the program file at `path` in its own folder and an app scope named after it, a script
    /// bare or in the terminal as `open` says. A program `how` asks about first raises
    /// [`Dialog::ask_run`] instead. The exec waits on the file's mount, so it runs off the
    /// loop; a program that does not start gets an error box.
    pub(crate) fn run_program(
        &mut self,
        path: &Path,
        program: Program,
        open: ScriptOpen,
        how: Confirm,
    ) {
        let path = path.to_path_buf();
        let launch = crate::spawn::Launch {
            tells: Some(self.start_name(None, std::slice::from_ref(&path.clone().into()))),
            ..self.new_launch()
        };
        let env = self.env.clone();
        let (terminal, end) = (self.config.terminal.clone(), self.config.script_terminal);
        self.spawn_job(move || {
            if reprisefs::program::asks_first(&path, how) {
                let q = Question::new(&path, Asked::of(program));
                return Box::new(move |state: &mut State| {
                    let d = Dialog::ask_run(path, open, program, &q);
                    state.open_dialog(d);
                }) as crate::fsjobs::OnLoop;
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let app = reprisefs::apps::AppId::new(&name);
            let started =
                reprisefs::program::run_argv(&path, open, &terminal, end).and_then(|argv| {
                    how.holds(&path)?;
                    let dir = path.parent();
                    crate::spawn::try_spawn_held(&argv, app.as_ref(), dir, &env, Some(&launch))
                });
            Box::new(move |state: &mut State| {
                if let Err(e) = started {
                    state.run_failed(&path, &e);
                }
            })
        });
    }

    /// A script's Run row: the icon `index` it was aimed at runs unasked as `open` says; the rest
    /// of the selection opens as a double-click would.
    fn run_aimed(&mut self, index: usize, open: ScriptOpen) {
        let how = Confirm::on_open(self.config.confirm_scripts);
        for i in self.selection_around(index) {
            let how = if i == index { Confirm::Skip } else { how };
            self.open_icon_as(i, open, how);
        }
    }

    pub(crate) fn open_selection(&mut self, index: usize) {
        let how = Confirm::on_open(self.config.confirm_scripts);
        self.open_selection_as(index, self.config.script_open, how);
    }

    /// Opens every icon of the selection around `index`, a script running as `open` says and
    /// asking first as `how` says.
    pub(crate) fn open_selection_as(&mut self, index: usize, open: ScriptOpen, how: Confirm) {
        for i in self.selection_around(index) {
            self.open_icon_as(i, open, how);
        }
    }

    /// A new item `name` exists on disk, its Undo New pushed ([`record_new`]): land it in the cell
    /// under `at` (Auto Arrange flows it on that output), then rescan once; the scan that lists it
    /// selects it and begins its rename.
    fn created(&mut self, name: &str, at: Option<(i32, i32)>) {
        if let Some(view) = self.desktop.as_mut() {
            view.made = Some(name.to_string());
        }
        if let Some(cell) = at.and_then(|(x, y)| self.desk_cell_at(x, y)) {
            self.land_icon(name, cell);
        }
        self.rescan_desktop();
    }

    /// Paste of a picture alone on the clipboard: a new file in `[screenshot] format`
    /// ([`reprisefs::stillfile::pasted_file`]) in the folder `target` names, or in its desktop
    /// cell, selected with its rename begun as New's item is. The encode runs on a file job of its
    /// own: a JPEG XL takes past an action's deadline.
    pub(crate) fn paste_image(&mut self, target: DropTarget) {
        let (dir, cell) = match target {
            DropTarget::Desktop(cell) => match self.desktop.as_ref() {
                Some(v) => (v.dir.clone(), Some(cell)),
                None => return,
            },
            DropTarget::Folder(dir) => (dir, None),
            _ => return,
        };
        let how = self.config.screenshot.still();
        self.clip_image(move |state, mime, bytes| {
            state.spawn_fs_job(move || {
                let file = reprisefs::stillfile::pasted_file(&bytes, Some(mime), &how);
                Box::new(move |state: &mut State| state.write_pasted(dir, cell, file))
            });
        });
    }

    fn write_pasted(
        &mut self,
        dir: PathBuf,
        cell: Option<DeskCell>,
        file: std::io::Result<(Vec<u8>, &'static str)>,
    ) {
        let history = self.desktop_history();
        let secs = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH))
            .map_or(0, |d| d.as_secs() as i64);
        let action = Action::changes("Paste", State::rescan_desktop);
        self.spawn_fs_action(action, move |gate| {
            if !gate.change(&dir) {
                return Box::new(|_| {});
            }
            let made = file
                .and_then(|(file, ext)| reprisefs::stillfile::write_pasted(&dir, &file, ext, secs));
            if let Ok(path) = &made {
                record_new(&history, path);
            }
            Box::new(move |state: &mut State| match made {
                Ok(path) => state.pasted_landed(&path, cell),
                Err(e) => {
                    log::warn!("desktop: paste of a picture: {e}");
                    let text = tr!("desk-paste-picture-failed", error = e.to_string());
                    state.open_dialog(Dialog::error(&tr!("desk-paste"), text));
                }
            })
        });
    }

    /// A pasted picture landed at `path`: on the desktop it takes `cell` and New's selection.
    fn pasted_landed(&mut self, path: &Path, cell: Option<DeskCell>) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let Some(view) = self
            .desktop
            .as_mut()
            .filter(|v| path.parent() == Some(&*v.dir))
        else {
            return;
        };
        view.made = Some(name.to_string());
        if let Some(cell) = cell {
            self.land_icon(&name, cell);
        }
        self.rescan_desktop();
    }

    /// Create a new folder with a unique name ("New Folder", "New Folder (2)", ...)
    /// in the cell under `at` or the next free one. Does nothing while the desktop's
    /// files are off.
    fn new_folder(&mut self, at: Option<(i32, i32)>) {
        if !self.config.desktop_icons {
            return;
        }
        let Some(view) = self.desktop.as_ref() else {
            return;
        };
        let existing: Vec<String> = view.entries.iter().map(|e| e.name.clone()).collect();
        let dir = view.dir.clone();
        let history = self.desktop_history();
        let action = Action::changes("New Folder", State::rescan_desktop);
        self.spawn_fs_action(action, move |gate| {
            if !gate.change(&dir) {
                return Box::new(|_| {});
            }
            let made = reprisefs::dialogops::new_folder(&dir, "New Folder", &existing);
            if let Ok(name) = &made {
                record_new(&history, &dir.join(name));
            }
            Box::new(move |state: &mut State| match made {
                Ok(name) => state.created(&name, at),
                Err(e) => state.create_failed(&tr!("desk-new-folder"), e),
            })
        });
    }

    /// New > `what`: a file holding `body` at the first free `name`, `name (2)`, ..., claimed
    /// with `O_EXCL`, in the cell under `at` as New Folder places its folder. A file whose write
    /// fails is removed. Does nothing while the desktop's files are off.
    fn new_file(
        &mut self,
        what: String,
        name: &'static str,
        body: &'static [u8],
        at: Option<(i32, i32)>,
    ) {
        if !self.config.desktop_icons {
            return;
        }
        let Some(view) = self.desktop.as_ref() else {
            return;
        };
        let dir = view.dir.clone();
        let history = self.desktop_history();
        let action = Action::changes(&what, State::rescan_desktop);
        self.spawn_fs_action(action, move |gate| {
            if !gate.change(&dir) {
                return Box::new(|_| {});
            }
            let made = ops::create_new_numbered(&dir, name).and_then(|(mut f, p)| {
                match std::io::Write::write_all(&mut f, body) {
                    Ok(()) => Ok(p),
                    Err(e) => {
                        let _ = std::fs::remove_file(&p);
                        Err(e)
                    }
                }
            });
            if let Ok(path) = &made {
                record_new(&history, path);
            }
            Box::new(move |state: &mut State| match made {
                Ok(path) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    state.created(&name, at)
                }
                Err(e) => state.create_failed(&what, e),
            })
        });
    }

    /// A copy of `template` named after it ([`reprisefs::templates::make`]), in the cell under
    /// `at` as New Folder places its folder. Does nothing while the desktop's files are off.
    fn new_from_template(&mut self, template: PathBuf, at: Option<(i32, i32)>) {
        if !self.config.desktop_icons {
            return;
        }
        let Some(view) = self.desktop.as_ref() else {
            return;
        };
        let dir = view.dir.clone();
        let history = self.desktop_history();
        let action = Action::changes("New", State::rescan_desktop);
        self.spawn_fs_action(action, move |gate| {
            if !gate.change(&dir) {
                return Box::new(|_| {});
            }
            let made = reprisefs::templates::make(&template, &dir);
            if let Ok(path) = &made {
                record_new(&history, path);
            }
            let what = template.file_name().unwrap_or_default().to_string_lossy();
            let what = what.into_owned();
            Box::new(move |state: &mut State| match made {
                Ok(path) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    state.created(&name, at)
                }
                Err(e) => state.create_failed(&what, e),
            })
        });
    }

    /// A New the desktop's folder refused, in an error box.
    fn create_failed(&mut self, what: &str, e: std::io::Error) {
        log::warn!("desktop: could not create a {what}: {e}");
        let text = tr!("desk-create-failed", what = what, error = e.to_string());
        self.open_dialog(crate::dialog::Dialog::error(what, text));
    }

    /// Open each of `paths` in program `app` (a desktop-file id).
    pub(crate) fn open_files_with(&mut self, paths: Vec<PathBuf>, app: &apps::DesktopId) {
        let Some(app) = self.app_index.iter().find(|a| a.id == *app).cloned() else {
            return;
        };
        if let Some(image) = reprisefs::appimage::of_entry(&app) {
            let how = Confirm::on_open(self.config.confirm_scripts);
            let open = InImage {
                image,
                docs: paths,
                recent: true,
            };
            return self.open_in_image(open, how);
        }
        for path in &paths {
            match apps::open_argv(&app, &self.config.terminal, path) {
                Ok(argv) => self.spawn_app_activated(&argv, &app.id.app_id(), app.path.as_deref()),
                Err(refused) => return self.exec_refused(&refused),
            }
        }
        self.record_recent(paths, Some(app));
    }

    /// Puts `path` in the Start menu, or takes it out, on a file job; nothing of it runs. A box says
    /// in which folder it is.
    pub(crate) fn put_in_start_menu(&mut self, path: PathBuf, add: bool) {
        use reprisefs::startentry;
        self.spawn_fs_job(move || {
            let done = match add {
                true => startentry::add(&path).map(Some),
                false => startentry::remove(&path).map(|()| None),
            };
            Box::new(move |state: &mut State| {
                let said = match done {
                    Ok(None) => return,
                    Ok(Some(a)) => Dialog::notice(
                        &tr!("desk-start-menu-added-title"),
                        tr!(
                            "desk-start-menu-added",
                            name = a.name.as_str(),
                            folder = a.folder
                        ),
                    ),
                    Err(e) => {
                        let (title, text) = reprisefs::appimage::failed_box(&path, &e);
                        Dialog::error(&title, text)
                    }
                };
                state.open_dialog(said);
            })
        });
    }

    /// Print `paths` (files, not folders) through Explorer ([`State::print_files`]), or open each
    /// in its editor ([`reprisefs::props::editor`]): a picture Paint saves in Paint, text in the
    /// text/plain default, without one Open With asking for a program; a file with no editor is
    /// left out.
    pub(crate) fn print_or_edit(&mut self, paths: Vec<PathBuf>, print: bool) {
        use reprisefs::props::Editor;
        if print {
            return self.print_files(&paths);
        }
        let mut text_editor = None;
        let mut in_image: Option<InImage> = None;
        for path in paths {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let mime = self.with_mime(|db| db.mime_of_name(&name));
            match reprisefs::props::editor(&path, mime.as_deref()) {
                Some(Editor::Paint) => {
                    let paint = apps::AppId::from_static("reprise-paint");
                    let argv = reprisefs::program::paint_argv(&path);
                    self.spawn_app_activated(&argv, &paint, None);
                    continue;
                }
                Some(Editor::Text) => {}
                None => continue,
            }
            let editor = text_editor.get_or_insert_with(|| self.default_program("text/plain"));
            let Some(editor) = editor else {
                self.choose_program(&path);
                continue;
            };
            if let Some(image) = reprisefs::appimage::of_entry(editor) {
                let open = in_image.get_or_insert_with(|| InImage {
                    image,
                    docs: Vec::new(),
                    recent: false,
                });
                open.docs.push(path);
                continue;
            }
            match reprisefs::props::open_file(&path, editor, &self.config.terminal) {
                Ok(open) => self.spawn_opening_activated(&open),
                Err(refused) => return self.exec_refused(&refused),
            }
        }
        if let Some(open) = in_image {
            let how = Confirm::on_open(self.config.confirm_scripts);
            self.open_in_image(open, how);
        }
    }

    /// Set as Desktop Background on the picture at `path`, off the loop as a by-hand action: the
    /// config's file changes and the watch shows it. A failure raises a box.
    pub(crate) fn set_background(&mut self, path: PathBuf) {
        let config = self.config_path.clone();
        let title = tr!("desk-background-failed-title");
        let action = crate::fsjobs::Action::changes(title.clone(), |_| {});
        let spawned = self.spawn_fs_action(action, move |gate| -> crate::fsjobs::OnLoop {
            let desktop = &repriseconf::wallpaper::Screens::Desktop;
            match repriseconf::wallpaper::set_background(&config, &path, desktop, gate) {
                Ok(()) => Box::new(|_| {}),
                Err(e) => {
                    log::warn!("set {} as the background: {e}", path.display());
                    Box::new(move |state: &mut crate::compositor::State| {
                        let text = tr!("desk-background-failed", error = e);
                        state.open_dialog(crate::dialog::Dialog::error(&title, text));
                    })
                }
            }
        });
        if !spawned {
            log::warn!("set as the background: no thread to write the config on");
        }
    }

    /// Run a desktop-menu command; `aim` is the icon it was aimed at, which may have
    /// since gone.
    pub fn desktop_command(&mut self, cmd: DesktopCommand, aim: Option<IconId>) {
        use DesktopCommand as Dc;
        let target = match &aim {
            Some(id) => {
                let found = self
                    .desktop
                    .as_ref()
                    .and_then(|v| desktop::find(&v.entries, id));
                if found.is_none() {
                    return;
                }
                found
            }
            None => None,
        };
        match cmd {
            Dc::Refresh => self.rescan_desktop(),
            Dc::Undo(entry) => self.undo_icons(entry),
            Dc::NextBackground => self.next_slide(),
            Dc::NewFolder => self.new_folder(self.desktop_menu_at),
            Dc::NewShortcut => self.new_shortcut(self.desktop_menu_at),
            Dc::NewTextDocument => self.new_file(
                tr!("desk-new-text-document"),
                "New Text Document.txt",
                b"",
                self.desktop_menu_at,
            ),
            Dc::NewCompressedFolder => self.new_file(
                tr!("desk-new-compressed-folder"),
                "New Compressed (zipped) Folder.zip",
                &reprisefs::zipwrite::EMPTY_ZIP,
                self.desktop_menu_at,
            ),
            Dc::NewFrom(template) => self.new_from_template(template, self.desktop_menu_at),
            Dc::Open => {
                if let Some(i) = target {
                    self.open_selection(i);
                }
            }
            Dc::Run(open) => {
                if let Some(i) = target {
                    self.run_aimed(i, open);
                }
            }
            Dc::OpenInProgram => {
                if let Some(i) = target {
                    self.open_in_program(i);
                }
            }
            Dc::Mount => {
                if let Some(path) = target
                    .and_then(|i| self.desktop.as_ref()?.entries.get(i))
                    .map(|e| e.path.clone())
                {
                    self.mount_image(&path);
                }
            }
            Dc::DiskUsage => {
                if let Some(dir) = target.and_then(|i| self.icon_folder(i)) {
                    self.spawn_disk_usage(dir);
                }
            }
            Dc::Compress => {
                if let Some(i) = target {
                    self.zip_files(self.aimed_paths(i));
                }
            }
            Dc::Rotate(cw) => {
                if let Some(i) = target {
                    self.rotate_files(self.aimed_files(i), cw);
                }
            }
            Dc::Play | Dc::Enqueue => {
                if let Some((songs, _)) = target.and_then(|i| self.playable(i)) {
                    self.play_files(&songs, cmd == Dc::Enqueue);
                }
            }
            Dc::CopyAsPath => {
                if let Some(i) = target {
                    self.copy_paths(&self.aimed_paths(i));
                }
            }
            Dc::Explore => {
                if let Some(i) = target {
                    self.open_icon(i);
                }
            }
            Dc::OpenTerminal => {
                let dir = match target {
                    Some(i) => self.icon_folder(i),
                    None => self.desktop.as_ref().map(|v| v.dir.clone()),
                };
                if let Some(dir) = dir {
                    self.spawn_terminal_in(&dir);
                }
            }
            Dc::Pin(pin) => {
                if let Some(dir) = target.and_then(|i| self.icon_folder(i)) {
                    let file = (self.dialogs.pins.as_ref())
                        .map_or_else(reprisefs::pins::bookmarks_file, |p| p.file().to_path_buf());
                    crate::state::run_in_order(move || {
                        reprisefs::pins::set_pinned(&file, &dir, pin)
                    });
                }
            }
            Dc::Trash => {
                if let Some(i) = target {
                    self.trash_selection(i);
                }
            }
            Dc::Rename => {
                if let Some(i) = target {
                    self.begin_rename(i);
                }
            }
            Dc::CreateShortcut => {
                if let Some(i) = target {
                    let sources = self.drag_sources(i);
                    self.shortcuts_beside(i, &sources);
                }
            }
            Dc::Cut | Dc::Copy => {
                if let Some(i) = target {
                    self.copy_icons(i, cmd == Dc::Cut);
                }
            }
            Dc::Paste | Dc::PasteShortcut => {
                // The same as dropping the files on the cell under the
                // right click.
                let area = self.desktop_area();
                let at = self.desktop_menu_at.unwrap_or((area.x, area.y));
                if let Some(target) = self.desktop_drop_at(at.0, at.1) {
                    self.paste_files(target, cmd == Dc::PasteShortcut);
                }
            }
            Dc::PasteInto => {
                let into = target
                    .and_then(|i| self.desktop.as_ref()?.entries.get(i))
                    .map(|e| match e.zip {
                        Some(_) => DropTarget::Zip(e.path.clone()),
                        None => DropTarget::Folder(e.path.clone()),
                    });
                if let Some(into) = into {
                    self.paste_files(into, false);
                }
            }
            Dc::PasteOpen => {
                let app = target
                    .and_then(|i| self.desktop.as_ref()?.entries.get(i))
                    .and_then(|e| match &e.target {
                        Target::Launch(app) => Some((**app).clone()),
                        _ => None,
                    });
                if let Some(app) = app {
                    self.paste_open(app);
                }
            }
            Dc::AllowLaunching => {
                let path = target
                    .and_then(|i| self.desktop.as_ref()?.entries.get(i))
                    .filter(|e| e.allow_launching)
                    .map(|e| e.path.clone());
                if let Some(path) = path {
                    self.ask_allow_launching(path);
                }
            }
            Dc::DesktopProperties => {
                self.spawn_argv_activated(&["reprise-settings", "--page", "background"])
            }
            Dc::RepriseSettings => self.spawn_argv_activated(&["reprise-settings"]),
            Dc::AboutReprise => self.spawn_argv_activated(&["reprise-about"]),
            Dc::OpenWithApp(app) => {
                let Some(i) = target else {
                    return;
                };
                self.open_files_with(self.aimed_files(i), &app);
            }
            Dc::EditText => {
                let Some(i) = target else {
                    return;
                };
                for path in self.aimed_launchers(i) {
                    self.spawn_argv_activated(&reprisefs::program::notepad_argv(&path));
                }
            }
            Dc::StartMenu(add) => {
                let entry = target.and_then(|i| self.desktop.as_ref()?.entries.get(i));
                if let Some(path) = entry.map(|e| e.path.clone()) {
                    self.put_in_start_menu(path, add);
                }
            }
            Dc::Print | Dc::Edit => {
                let Some(i) = target else {
                    return;
                };
                self.print_or_edit(self.aimed_files(i), cmd == Dc::Print);
            }
            Dc::SetBackground => {
                if let Some(path) = target
                    .and_then(|i| self.desktop.as_ref()?.entries.get(i))
                    .map(|e| e.path.clone())
                {
                    self.set_background(path);
                }
            }
            Dc::ArrangeBy(by) => self.arrange_by(by),
            Dc::AutoArrange => self.toggle_auto_arrange(),
            Dc::DropCopy | Dc::DropMove | Dc::DropShortcut => {
                use crate::dragview::DropOp;
                let op = match cmd {
                    Dc::DropCopy => DropOp::Copy,
                    Dc::DropMove => DropOp::Move,
                    _ => DropOp::Shortcut,
                };
                // Another program's drop hears the answer first, and one
                // its source does not allow is cancelled.
                if let Some((sources, target)) = self.drags.pending_drop.take()
                    && self.drop_menu_answered(Some(op))
                {
                    self.perform_all(&sources, &target, op);
                }
            }
            Dc::DropCancel => {
                self.drags.pending_drop = None;
                self.drop_menu_answered(None);
            }
            Dc::SendToDest(row) => {
                if let Some(i) = target {
                    self.send_to(i, row);
                }
            }
            Dc::Extract(at) => {
                if let Some(i) = target {
                    self.extract_files(at, self.aimed_files(i));
                }
            }
            Dc::ZipPassword(rekey) => {
                if let Some(path) = target
                    .and_then(|i| self.desktop.as_ref()?.entries.get(i))
                    .map(|e| e.path.clone())
                {
                    self.zip_password(rekey, path);
                }
            }
            // Only ever a submenu opener; picking it does nothing.
            Dc::ArrangeIcons | Dc::Widgets | Dc::New | Dc::OpenWith | Dc::SendTo => {}
            Dc::ToggleWidget(kind) | Dc::RemoveWidget(kind) => self.toggle_widget(kind),
            Dc::ClockFace(_) | Dc::ClockSeconds | Dc::MeterLook(_) => self.widget_option(&cmd),
            // Only the launcher's file menu (`filemenu`) has this row.
            Dc::OpenFileLocation => {}
            Dc::IconProperties => {
                if let Some(i) = target {
                    self.open_icon_properties(i);
                }
            }
            Dc::ChooseProgram => {
                if let Some(i) = target {
                    self.open_icon_chooser(i);
                }
            }
            Dc::BinProperties => self.open_bin_properties(),
            Dc::EmptyBin => self.empty_bin(),
        }
    }
}

/// Pushes New's undo for the item it made at `path`, from the action's thread.
fn record_new(history: &Option<SharedUndo>, path: &Path) {
    if let Some(h) = history {
        h.push(Undoable::New(path.to_path_buf(), file_id(path)));
    }
}

/// A `.desktop` file not allowed to launch yet, as read for its box ([`launcher_found`]).
enum LauncherFound {
    Ask(Box<LauncherAsk>),
    Refused,
}

/// What the `.desktop` file at `path` is to Allow Launching, its box worked out with a
/// `Terminal=true` entry under `terminal`; None when it is no such file. Reads the file, so off
/// the loop.
fn launcher_found(path: &Path, terminal: &str) -> Option<LauncherFound> {
    match apps::launchable(path) {
        apps::Launchable::Asks(found) => Some(LauncherFound::Ask(Box::new(LauncherAsk::new(
            path, &found, terminal,
        )))),
        apps::Launchable::Refused => Some(LauncherFound::Refused),
        apps::Launchable::No => None,
    }
}
