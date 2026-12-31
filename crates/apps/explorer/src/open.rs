//! Opening the selected items: folders, programs and files.

use crate::acting::Action;
use crate::place::Place;
use crate::{
    Explorer, Follow, Launch, Opened, Opening, copydlg, fileops, place, spawn_in, volumes,
};
use repriseapp::{Ctx, Reply};
use reprisebus::instance::Handoff;
use reprisefs::deadline::Gate;
use reprisefs::listing::Item;
use reprisefs::program::{Confirm, ScriptOpen};
use reprisekit::controls::shellview::Field;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

impl Explorer {
    /// The one selected item, when it opens as a folder.
    pub(crate) fn selected_folder(&self) -> Option<&Item> {
        let i = self.sv.selection.single()?;
        self.items.get(i).filter(|it| it.is_dir)
    }

    /// Where the one selected folder is, a server or share in Network by its address; None for an
    /// unmounted drive or phone, which has no folder yet.
    pub(crate) fn selected_target(&self) -> Option<reprisefs::pins::Target> {
        use reprisefs::pins::Target;
        let it = self.selected_folder()?;
        let target = Target::of(it.path.clone());
        (place::on_disk(it) || matches!(target, Target::Uri(_))).then_some(target)
    }

    /// Opens folder item `it` here or in a new tab. A symlink opens its target, resolved off the
    /// loop since its mount may be dead; a late answer is dropped if the window has moved on.
    pub(crate) fn open_folder(&mut self, it: &Item, to: Follow, ctx: &mut Ctx) -> Reply {
        if let Some((file, inner)) = self.place.archive_entry(&it.path) {
            return self.followed(Place::Archive(file.to_path_buf(), inner), to, ctx);
        }
        if !it.is_link {
            return self.followed(Place::from_path(&it.path), to, ctx);
        }
        let (path, from) = (it.path.clone(), self.place.clone());
        let resolve = move |_: &Gate| std::fs::canonicalize(&path).unwrap_or(path);
        self.act(ctx, Action::reads(it.label()), resolve, move |ex, target, ctx| {
            match ex.place == from {
                true => ex.followed(Place::from_path(&target), to, ctx),
                false => Reply::none(),
            }
        })
    }

    pub(crate) fn followed(&mut self, place: Place, to: Follow, ctx: &mut Ctx) -> Reply {
        match (to, place.path()) {
            (Follow::OwnWindow, Some(dir)) => spawn_in(
                &[std::ffi::OsStr::new("reprise-explorer"), dir.as_os_str()],
                "reprise-explorer",
            ),
            (Follow::NewWindow, _) => self.window_on(&place),
            (Follow::NewTab, _) => self.open_in_new_tab(place, ctx),
            (Follow::Here | Follow::OwnWindow, _) => self.go(place, ctx),
        }
    }

    /// In the Recycle Bin an item opens its Properties (its menu's default
    /// row): a deleted file is not opened until restored.
    pub fn open_selected(&mut self, ctx: &mut Ctx) -> Reply {
        let how = Confirm::on_open(repriseconf::current().confirm_scripts);
        self.open_selection(repriseconf::current().script_open, how, ctx)
    }

    pub(crate) fn open_selection(
        &mut self,
        open: ScriptOpen,
        how: Confirm,
        ctx: &mut Ctx,
    ) -> Reply {
        if self.sv.selection.len() > 1 && self.place != Place::RecycleBin {
            return self.open_picked(self.apart(), false, ctx);
        }
        self.open_lone(open, how, ctx)
    }

    /// [`Explorer::open_selected`] from a Run row: a script runs as `open` says, unasked, and only
    /// one picked alone.
    pub fn open_selected_as(&mut self, open: ScriptOpen, ctx: &mut Ctx) -> Reply {
        self.open_lone(open, Confirm::Skip, ctx)
    }

    fn open_lone(&mut self, open: ScriptOpen, how: Confirm, ctx: &mut Ctx) -> Reply {
        if self.place == Place::RecycleBin && !self.sv.selection.is_empty() {
            return self.properties(ctx);
        }
        let Some(it) = (self.sv.selection.single()).and_then(|i| self.items.get(i).cloned()) else {
            return Reply::none();
        };
        match self.open_unmounted(ctx) {
            Some(reply) => reply,
            None => self.open_item(it, open, how, Follow::Here, ctx),
        }
    }

    /// Where several folders open beside this one: in windows with `[folders] new_window`.
    pub(crate) fn apart(&self) -> Follow {
        match self.folders.new_window {
            true => Follow::OwnWindow,
            false => Follow::NewTab,
        }
    }

    /// Opens the picked row in this tab when it has no folder yet: a server or share in Network
    /// connects first, an unmounted drive or phone mounts. None for any other row.
    pub(crate) fn open_unmounted(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        if let Some(uri) = self.selected_network() {
            return Some(self.open_network(&uri, ctx));
        }
        if let Some(v) = self.selected_unmounted() {
            return Some(self.mount_and_open(v, ctx));
        }
        let device = self.selected_unmounted_device()?;
        Some(self.mount_device_and_open(device, ctx))
    }

    /// Opens `it` as a double click does: a disk image asks to mount, a folder shows, a
    /// launcher runs and a file opens with its program; an archive that opens as a folder shows `to`
    /// this tab or one of its own.
    pub(crate) fn open_item(
        &mut self,
        it: Item,
        open: ScriptOpen,
        how: Confirm,
        to: Follow,
        ctx: &mut Ctx,
    ) -> Reply {
        if self.place.archive_entry(&it.path).is_none() && volumes::is_disk_image(&it) {
            return self.ask_mount_image(it.path, ctx);
        }
        if it.is_dir {
            let to = match self.folders.new_window {
                true => Follow::OwnWindow,
                false => Follow::Here,
            };
            return self.open_folder(&it, to, ctx);
        }
        if let Some(shortcut) = it.shortcut.as_deref() {
            let (shortcut, terminal) = (shortcut.clone(), repriseconf::current().terminal.clone());
            let by_type = self.opening(true, open, to);
            let open = move || match shortcut.opens(&terminal) {
                Some(doc) => Opened::Target(doc.file.clone(), Box::new(by_type(doc, how))),
                None => Opened::Open(shortcut.opening(&terminal)),
            };
            return self.open_off_loop(it.path, true, open, ctx);
        }
        if let Some((file, path)) = self.place.archive_entry(&it.path) {
            let entry = reprisefs::archive::Entry {
                path,
                kind: reprisefs::archive::Kind::File,
                size: it.size,
                modified: it.modified,
                mode: 0o644,
                crc: None,
            };
            let (file, by_type) = (file.to_path_buf(), self.opening(false, open, to));
            // A second double click waits for the copy of the first.
            if self.opening.iter().any(|o| o.at == it.path) {
                return Reply::none();
            }
            let from = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let meter = Arc::<reprisefs::progress::Meter>::default();
            let m = meter.clone();
            let archives = self.archives.clone();
            let (globs, apps) = (self.globs.clone(), self.app_index.clone());
            let copy = move || {
                let store = reprisefs::archive::Store::of(&file);
                let dir = match reprisefs::archive::scratch(&store) {
                    Ok(dir) => dir,
                    Err(e) => return Opened::NotCopied(reprisekit::ioerr::why_ended(&e)),
                };
                let key = archives.key(&file);
                let copied = reprisefs::archive::copy_out((&file, key.as_ref()), &entry, &dir, &m);
                drop(key);
                let copy = match copied {
                    Ok(copy) => copy,
                    Err(why) => {
                        reprisefs::archive::discard(&dir);
                        return Opened::NotCopied(why);
                    }
                };
                if let Err(e) = reprisefs::archivecopy::set_origin(&copy, &file, &entry.path) {
                    log::debug!("{} keeps no note of {}: {e}", copy.display(), file.display());
                }
                let name = entry.path.file_name().unwrap_or_default().to_string_lossy();
                let mime = globs.mime_of_name(&name);
                let runs = reprisefs::archive::runs_as_a_program(&copy, mime.as_deref(), &apps);
                if runs && !reprisefs::program::shows_as_text(&copy) {
                    reprisefs::archive::discard(&dir);
                    return Opened::Runs;
                }
                reprisefs::archive::seal(&dir);
                if runs {
                    let asked = reprisefs::program::Asked::Zipped;
                    let question = reprisefs::program::Question::new(&copy, asked);
                    return Opened::Copied(copy, Box::new(Opened::Ask(open, question)));
                }
                Opened::Copied(copy.clone(), Box::new(by_type(copy.into(), how)))
            };
            let reply = self.open_off_loop(it.path.clone(), false, copy, ctx);
            if let Some(opening) = self.opening.iter_mut().find(|o| o.at == it.path) {
                let to = tr!("extracting-to-open");
                let kind = reprisekit::controls::copyprogress::Kind::Extract;
                opening.progress = Some(copydlg::Progress::new(meter, kind, from, to));
                fileops::wake_to_show(ctx);
            }
            return reply;
        }
        self.open_file(&it.path, it.exec, open, how, to, ctx)
    }

    /// Starts the configured terminal in `dir`, in its program's app scope, once its token is in
    /// ([`Explorer::launch`]).
    pub(crate) fn open_terminal(&mut self, dir: &Path) -> Reply {
        self.app_index.ready();
        let terminal = repriseconf::current().terminal.clone();
        let app = reprisefs::apps::terminal_app(&terminal, &self.app_index);
        let argv = reprisefs::apps::terminal_argv(&terminal);
        let entry = (app.as_ref())
            .and_then(|a| reprisefs::apps::entry_for_app_id(&self.app_index, a, |_| true));
        let name = entry.map(|e| e.name.clone()).unwrap_or_else(|| {
            let program = argv.first().map(Path::new).and_then(Path::file_name);
            program.unwrap_or_default().to_string_lossy().into_owned()
        });
        self.launches.push_back(Launch::Terminal(argv, dir.to_path_buf(), app, name));
        Reply { handoffs: 1, ..Reply::none() }
    }

    /// Starts the oldest launch waiting with `handoff`, the token its reply asked for, or by
    /// Reprise ([`repriseapp::start_handed`]). The spawn runs on a listing thread: it waits for the
    /// child's chdir, which never returns on a dead mount, and a run's for its app scope on the
    /// session bus.
    pub(crate) fn launch(&mut self, handoff: Handoff, ctx: &mut Ctx) -> Reply {
        match self.launches.pop_front() {
            None => Reply::none(),
            Some(Launch::Print) => {
                self.printing.handoff(handoff);
                Reply::none()
            }
            Some(Launch::Terminal(argv, dir, app, name)) => {
                let at = dir.clone();
                let run = move || match repriseapp::start_handed(
                    &argv,
                    Some(&dir),
                    app.as_ref(),
                    app.is_some(),
                    &handoff,
                ) {
                    Ok(()) => Opened::Ran(Ok(())),
                    Err(e) => Opened::NotStarted(name, e),
                };
                self.open_off_loop(at, false, run, ctx)
            }
            Some(Launch::Run(path, argv, scope, how)) => {
                let at = path.clone();
                let run = move || {
                    let ran = how.holds(&path).and_then(|()| {
                        repriseapp::start_handed(
                            &argv,
                            path.parent(),
                            scope.as_ref(),
                            false,
                            &handoff,
                        )
                    });
                    Opened::Ran(ran)
                };
                self.open_off_loop(at, false, run, ctx)
            }
            Some(Launch::App { argv, dir, scope, name, bus, answered }) => {
                let at = match &answered {
                    Some((file, _)) => file.clone(),
                    None => argv.first().map(PathBuf::from).unwrap_or_default(),
                };
                let run = move || {
                    if let Some((file, how)) = &answered
                        && let Err(e) = how.holds(file)
                    {
                        return Opened::Ran(Err(e));
                    }
                    let start = reprisebus::tray::Start {
                        argv: argv.clone(),
                        dir: dir.clone(),
                        app: scope.as_ref().map(|a| a.as_str().to_string()),
                        entry: scope.is_some(),
                        by_key: handoff.by_key,
                    };
                    let started = repriseapp::start_by_reprise(&start).unwrap_or_else(|| {
                        let bus = bus.and_then(|b| reprisefs::apps::bus_start(&b.0, &argv, &b.1));
                        if let Some(bus) = bus {
                            use reprisebus::application::{Outcome, activate_blocking};
                            if activate_blocking(&bus.name, &bus.uris, &handoff) == Outcome::Handed
                            {
                                return Ok(());
                            }
                            log::info!("explorer: {} took no start", bus.name);
                        }
                        repriseapp::spawn_handed(&argv, dir.as_deref(), scope.as_ref(), &handoff)
                    });
                    match started {
                        Ok(()) => Opened::Ran(Ok(())),
                        // Its folder may be on the mount that stopped answering.
                        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                            Opened::NotStarted(name, e)
                        }
                        Err(_) if dir.as_ref().is_some_and(|d| !d.is_dir()) => {
                            Opened::Open(Err(reprisefs::apps::ExecRefused {
                                name,
                                why: Box::new(reprisefs::apps::Refusal::Folder(
                                    dir.unwrap_or_default(),
                                )),
                            }))
                        }
                        Err(e) => Opened::NotStarted(name, e),
                    }
                };
                self.open_off_loop(at, false, run, ctx)
            }
        }
    }

    /// Starts each of `argvs` in `app`'s scope and in `dir`, the folder its entry, named `name`,
    /// starts in. With a folder, or for an entry whose running instance may take the start over
    /// D-Bus ([`reprisefs::apps::bus_entry`]), Explorer starts them itself once their tokens are in
    /// ([`Explorer::launch`]), so a start that fails raises a box. So does Explorer running for one
    /// job, which asks before it quits: a start a quitting program makes has no token, and the
    /// player already running would stay behind.
    pub(crate) fn start_app(
        &mut self,
        argvs: Vec<Vec<std::ffi::OsString>>,
        app: Option<reprisefs::apps::AppId>,
        dir: Option<PathBuf>,
        name: &str,
    ) -> Reply {
        self.start_answered(argvs, app, dir, name, None)
    }

    /// [`Explorer::start_app`], with `answered`, a file and the answer to its question, only while
    /// that holds, checked once the token is in.
    fn start_answered(
        &mut self,
        argvs: Vec<Vec<std::ffi::OsString>>,
        app: Option<reprisefs::apps::AppId>,
        dir: Option<PathBuf>,
        name: &str,
        answered: Option<(PathBuf, Confirm)>,
    ) -> Reply {
        self.app_index.land();
        let terminal = repriseconf::current().terminal.clone();
        let bus = (app.as_ref())
            .and_then(|app| reprisefs::apps::bus_entry(&self.app_index, app))
            .map(|e| std::sync::Arc::new((e.clone(), terminal)));
        if dir.is_none() && bus.is_none() && answered.is_none() && !self.alone {
            return Reply { spawn: argvs, spawn_app: app, ..Reply::none() };
        }
        let handoffs = argvs.len();
        for argv in argvs {
            self.launches.push_back(Launch::App {
                argv,
                dir: dir.clone(),
                scope: app.clone(),
                name: name.to_string(),
                bus: bus.clone(),
                answered: answered.clone(),
            });
        }
        Reply { handoffs, ..Reply::none() }
    }

    /// The launcher box `ask`'s Allow Launching on the `.desktop` file at `path`: marked while it
    /// holds the bytes the box showed and the plan the box showed launched (a document shortcut's
    /// file opened as [`Explorer::open_item`] opens it), or asked about again on a fresh box when
    /// the file holds others ([`reprisefs::apps::allow_shown`]). Off the loop, like an open.
    pub(crate) fn allow_shown(
        &mut self,
        path: &Path,
        ask: reprisefs::program::LauncherAsk,
        ctx: &mut Ctx,
    ) -> Reply {
        use reprisefs::apps::Allowed;
        let Some(plan) = ask.plan else {
            return Reply::none();
        };
        let terminal = repriseconf::current().terminal.clone();
        let how = Confirm::on_open(repriseconf::current().confirm_scripts);
        let by_type = self.opening(true, repriseconf::current().script_open, Follow::Here);
        let at = path.to_path_buf();
        let path = at.clone();
        let allow = move || match reprisefs::apps::allow_shown(&path, &ask.digest) {
            Ok(Allowed::Launches(_)) => match plan.opens().cloned() {
                Some(doc) => Opened::Target(doc.file.clone(), Box::new(by_type(doc, how))),
                None => Opened::Open(Ok(plan.opening())),
            },
            Ok(Allowed::Changed(found)) => Opened::Launcher(Box::new(
                reprisefs::program::LauncherAsk::new(&path, &found, &terminal),
            )),
            Err(e) => Opened::NotAllowed(reprisefs::apps::allow_failed_why(&e)),
        };
        self.open_off_loop(at, true, allow, ctx)
    }

    /// Runs the program file at `path`, or opens another file in its type's program, unless `how`
    /// asks first ([`Explorer::ask_run`]). Reads the file off the loop ([`Explorer::take_opened`]).
    pub(crate) fn open_file(
        &mut self,
        path: &Path,
        exec: bool,
        open: ScriptOpen,
        how: Confirm,
        to: Follow,
        ctx: &mut Ctx,
    ) -> Reply {
        let (path, open) = (path.to_path_buf(), self.opening(exec, open, to));
        let at = path.clone();
        self.open_off_loop(at, true, move || open(path.into(), how), ctx)
    }

    /// Allow and Run on the program at `path`, while it is the file `shown`: its execute bit set,
    /// then run, a script as `open` says, on a listing thread
    /// ([`reprisefs::program::allow_running`]).
    pub(crate) fn allow_and_run(
        &mut self,
        path: PathBuf,
        open: ScriptOpen,
        shown: reprisefs::program::Shown,
        ctx: &mut Ctx,
    ) -> Reply {
        let (at, run) = (path.clone(), self.opening(true, open, Follow::Here));
        let allow = move || match reprisefs::program::allow_running(&path, shown) {
            Ok(allowed) => run(path.into(), Confirm::Answered(allowed)),
            Err(e) => Opened::Ran(Err(e)),
        };
        self.open_off_loop(at, true, allow, ctx)
    }

    /// Opens `docs` in the AppImage `image` ([`reprisefs::appimage::open_in`]), read on a listing
    /// thread.
    pub(crate) fn open_in_image(
        &mut self,
        image: PathBuf,
        docs: Vec<PathBuf>,
        how: Confirm,
        ctx: &mut Ctx,
    ) -> Reply {
        let at = image.clone();
        let record = self.records_in(&image);
        let read = move || {
            let how = reprisefs::appimage::open_in(&image, &docs, how);
            record(&docs, &how);
            Opened::in_image(&image, docs, how)
        };
        self.open_off_loop(at, true, read, ctx)
    }

    /// Puts a lone document into the recent files once `image` opens it, its question answered; a
    /// list of songs is left out.
    fn records_in(
        &mut self,
        image: &Path,
    ) -> impl FnOnce(&[PathBuf], &std::io::Result<reprisefs::appimage::OpenIn>) + Send + 'static
    {
        let app = (self.app_index.iter())
            .find(|a| reprisefs::appimage::of_entry(a).as_deref() == Some(image))
            .cloned();
        let globs = self.globs.clone();
        move |docs, how| {
            let runs = matches!(how, Ok(reprisefs::appimage::OpenIn::Run(..)));
            let ([doc], true, true) = (docs, runs, repriseconf::current().recent_files) else {
                return;
            };
            let mime = reprisefs::apps::mime_of_in(&globs, doc);
            if let Err(e) = reprisefs::recent::record(&[(doc, app.as_ref(), mime.as_deref())]) {
                log::warn!("recent files: could not record a file: {e}");
            }
        }
    }

    /// [`Explorer::open_in_image`] after Allow and Run on `image` as it was `shown`.
    pub(crate) fn allow_and_open_in(
        &mut self,
        image: PathBuf,
        docs: Vec<PathBuf>,
        shown: reprisefs::program::Shown,
        ctx: &mut Ctx,
    ) -> Reply {
        let at = image.clone();
        let record = self.records_in(&image);
        let read = move || {
            let how = reprisefs::appimage::allow_and_open_in(&image, &docs, shown);
            record(&docs, &how);
            Opened::in_image(&image, docs, how)
        };
        self.open_off_loop(at, true, read, ctx)
    }

    /// What opening a file comes to, for a listing thread: [`Explorer::open_file`]'s reading of it,
    /// and with `exec` a launcher the person allowed launches and a folder a document shortcut
    /// names opens in Explorer. An archive opens `to` a tab.
    fn opening(
        &mut self,
        exec: bool,
        open: ScriptOpen,
        to: Follow,
    ) -> impl FnOnce(reprisefs::apps::Document, Confirm) -> Opened + Send + 'static {
        let by_type = self.by_type(exec, open, to);
        let terminal = repriseconf::current().terminal.clone();
        move |doc: reprisefs::apps::Document, how: Confirm| {
            use reprisefs::apps::{Reached, reached};
            if !exec {
                return by_type(doc, how);
            }
            match reached(doc.clone(), &terminal) {
                Reached::Shortcut(open) => Opened::Open(open),
                Reached::File(to) if to.file != doc.file => {
                    Opened::Target(to.file.clone(), Box::new(by_type(to, how)))
                }
                Reached::File(to) => by_type(to, how),
            }
        }
    }

    fn by_type(
        &mut self,
        exec: bool,
        open: ScriptOpen,
        to: Follow,
    ) -> impl FnOnce(reprisefs::apps::Document, Confirm) -> Opened + Send + 'static {
        self.app_index.ready();
        let (globs, apps) = (self.globs.clone(), self.app_index.clone());
        let (terminal, end) =
            (repriseconf::current().terminal.clone(), repriseconf::current().script_terminal);
        use reprisefs::program::{Asked, Question};
        move |doc: reprisefs::apps::Document, how: Confirm| {
            let path = doc.file.clone();
            let folder = match path.is_dir() {
                true => Some(path.clone()),
                false => reprisefs::netshare::not_connected(&path).map(PathBuf::from),
            };
            if let Some(folder) = folder.filter(|_| exec) {
                return Opened::Open(Ok(reprisefs::props::Opening {
                    argv: reprisefs::apps::open_folder_argv(&folder),
                    app: None,
                    dir: None,
                }));
            }
            if let Err(e) = how.holds(&path) {
                return Opened::Ran(Err(e));
            }
            let program = exec
                .then(|| std::fs::metadata(&path).ok())
                .flatten()
                .and_then(|m| reprisefs::program::program(&path, &m));
            let Some(program) = program else {
                match reprisefs::apps::launchable(&path) {
                    reprisefs::apps::Launchable::Asks(found) => {
                        let ask = reprisefs::program::LauncherAsk::new(&path, &found, &terminal);
                        return Opened::Launcher(Box::new(ask));
                    }
                    reprisefs::apps::Launchable::Refused => return Opened::Refused,
                    reprisefs::apps::Launchable::No => {}
                }
                let mime = reprisefs::apps::mime_of_file(&globs, &path);
                let app = reprisefs::props::opener(&path, mime.as_deref(), &apps);
                if let Some(asked) = Asked::opening(&path, mime.as_deref(), app, how) {
                    return Opened::Ask(open, Question::new(&path, asked));
                }
                if mime.as_deref().is_some_and(|m| reprisefs::archive::opens_as_folder(m, &apps)) {
                    return Opened::Browse(to);
                }
                if let Some(image) = app.and_then(reprisefs::appimage::of_entry) {
                    let how = match how {
                        Confirm::Answered(_) => Confirm::Ask,
                        how => how,
                    };
                    return Opened::InImage(image, how);
                }
                let open = app
                    .map(|a| reprisefs::props::open_document(&doc, mime.as_deref(), a, &terminal));
                let Some(open) = open else {
                    return Opened::Choose;
                };
                if let Ok(open) = &open
                    && repriseconf::current().recent_files
                {
                    let app = (open.app.as_ref()).and_then(|id| apps.iter().find(|a| a.id == *id));
                    if let Err(e) = reprisefs::recent::record(&[(&path, app, mime.as_deref())]) {
                        log::warn!("recent files: could not record a file: {e}");
                    }
                }
                return match (open, how) {
                    (Ok(open), Confirm::Answered(_)) => Opened::OpenAnswered(open, how),
                    (open, _) => Opened::Open(open),
                };
            };
            if reprisefs::program::asks_first(&path, how) {
                return Opened::Ask(open, Question::new(&path, Asked::of(program)));
            }
            let scope =
                (path.file_name()).and_then(|n| reprisefs::apps::AppId::new(&n.to_string_lossy()));
            match reprisefs::program::run_argv(&path, open, &terminal, end) {
                Ok(argv) => Opened::Run(argv, scope, how),
                Err(e) => Opened::Ran(Err(e)),
            }
        }
    }

    /// `read` runs on a listing thread, answered now or, late, by [`Explorer::take_opened`]. A
    /// start, or a copy with a progress dialog, may be slow where `at` answers and never `tells`.
    fn open_off_loop(
        &mut self,
        at: PathBuf,
        tells: bool,
        read: impl FnOnce() -> Opened + Send + 'static,
        ctx: &mut Ctx,
    ) -> Reply {
        match self.read_job(ctx, read) {
            Ok(opened) => self.opened(&at, opened, ctx),
            Err(job) => {
                let tells = if tells { self.tells(ctx) } else { None };
                self.opening.push(Opening { at, job, tells, progress: None });
                Reply::none()
            }
        }
    }

    /// Says once for all files still out that their location does not answer. They still open once
    /// it does.
    pub(crate) fn tell_unopened(&mut self, ctx: &mut Ctx) -> Reply {
        let now = Instant::now();
        let Some(silent) = self.opening.iter().find(|o| o.tells.is_some_and(|at| at <= now)) else {
            return Reply::none();
        };
        let name = silent.at.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.opening.iter_mut().for_each(|o| o.tells = None);
        self.tell_silent(&name, ctx)
    }

    /// Takes the openings ([`Explorer::open_file`]) that answered late, their spawns joined as
    /// [`Reply::and`] joins them.
    pub(crate) fn take_opened(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let mut done = Vec::new();
        self.opening.retain(|o| match o.job.take() {
            Some(opened) => {
                let cancelled = o.progress.as_ref().is_some_and(|p| p.meter.cancelled());
                done.push((o.at.clone(), (!cancelled).then_some(opened)));
                false
            }
            None => true,
        });
        if done.is_empty() {
            return None;
        }
        // The dialog goes on to the next copy.
        self.show_progress_dialogs();
        self.publish_task_progress();
        let mut reply = Reply::redraw();
        for (path, opened) in done {
            if let Some(opened) = opened {
                reply = reply.and(self.opened(&path, opened, ctx));
            }
        }
        Some(reply)
    }

    /// The Image Viewer, which walks the opened picture's folder in this window's sort.
    pub(crate) const SORTED_VIEWER: &str = "reprise-imageviewer";

    /// The most bytes of found pictures' paths handed over each side of the one opened: a command
    /// line holds 2 MB.
    const FOUND_BYTES: usize = 256 << 10;

    /// `open`, which opens the file at `path`, with what the Image Viewer steps through when it
    /// starts that program from its own entry: the pictures a search shown here found, else the
    /// folder in this window's sort ([`Field::sort_arg`]) when the window shows that (a grouped
    /// view keeps its own order).
    fn hand_order(&self, path: &Path, open: &mut reprisefs::props::Opening) {
        let entry = (open.app.as_ref()).is_some_and(|a| a.stem() == Self::SORTED_VIEWER);
        let program = (open.argv.first().map(Path::new))
            .and_then(Path::file_name)
            .is_some_and(|n| n == Self::SORTED_VIEWER);
        if !entry || !program {
            return;
        }
        open.argv.extend(self.viewer_order(self.found_around(path)));
    }

    /// The Image Viewer's arguments to step through `pictures`, or without any through the folder
    /// ([`Explorer::sort_arg`]).
    pub(crate) fn viewer_order(
        &self,
        mut pictures: Vec<std::ffi::OsString>,
    ) -> Vec<std::ffi::OsString> {
        if pictures.is_empty() {
            return self.sort_arg().into_iter().map(Into::into).collect();
        }
        pictures.insert(0, "--found".into());
        pictures
    }

    /// The pictures of the search shown, in the list's order, round the one at `path`
    /// ([`Explorer::around`]); empty without a search or that picture.
    pub(crate) fn found_around(&self, path: &Path) -> Vec<std::ffi::OsString> {
        if self.search.shown().is_none() {
            return Vec::new();
        }
        let pictures: Vec<&Path> = (self.items.iter())
            .filter(|it| !it.is_dir && repriseapp::decode::is_viewable(&it.path))
            .map(|it| it.path.as_path())
            .collect();
        let at = pictures.iter().position(|p| *p == path);
        at.map_or_else(Vec::new, |at| Self::around(&pictures, at))
    }

    /// As many of `pictures` round the one at `at` as [`Explorer::FOUND_BYTES`] holds.
    pub(crate) fn around(pictures: &[&Path], at: usize) -> Vec<std::ffi::OsString> {
        let fits = || {
            let mut room = Self::FOUND_BYTES;
            move |p: &&&Path| {
                let left = room.checked_sub(p.as_os_str().len() + 1);
                room = left.unwrap_or(0);
                left.is_some()
            }
        };
        let before = pictures[..at].iter().rev().take_while(fits()).count();
        let after = pictures[at..].iter().take_while(fits()).count();
        (pictures[at - before..at + after].iter()).map(|p| p.as_os_str().to_owned()).collect()
    }

    /// The Image Viewer's argument for this window's sort ([`Field::sort_arg`]), when the window
    /// shows one (a listing with its own groups keeps its own order).
    pub(crate) fn sort_arg(&self) -> Option<String> {
        let (col, asc) = self.sv.sort.filter(|_| !self.listed_groups)?;
        let field = self.sv.fields.get(col).copied().unwrap_or(Field::Name);
        Some(field.sort_arg(asc))
    }

    /// Starts what opening the file at `path` came to ([`Explorer::start_answered`]).
    fn start_opening(
        &mut self,
        path: &Path,
        mut open: reprisefs::props::Opening,
        answered: Option<(PathBuf, Confirm)>,
    ) -> Reply {
        self.hand_order(path, &mut open);
        let name = (open.app.as_ref())
            .and_then(|id| self.app_index.iter().find(|e| e.id == *id))
            .map_or_else(
                || path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                |e| e.name.clone(),
            );
        let app = open.app.map(|a| a.app_id());
        Reply {
            redraw: true,
            ..self.start_answered(vec![open.argv], app, open.dir, &name, answered)
        }
    }

    fn opened(&mut self, path: &Path, opened: Opened, ctx: &mut Ctx) -> Reply {
        if let Some(pick) = self.picks.iter_mut().find(|p| p.paths.contains(path)) {
            match &opened {
                Opened::Open(Ok(_)) | Opened::OpenAnswered(..) | Opened::Run(..) => {
                    pick.ready.push((path.to_path_buf(), opened));
                    return Reply::none();
                }
                Opened::Copied(on, _) | Opened::Target(on, _) | Opened::InImage(on, _) => {
                    pick.paths.insert(on.clone());
                }
                _ => {}
            }
        }
        self.go_on(path, opened, ctx)
    }

    /// [`Explorer::opened`] past the wait for the other items of a [`openmany::Pick`].
    pub(crate) fn go_on(&mut self, path: &Path, opened: Opened, ctx: &mut Ctx) -> Reply {
        match opened {
            Opened::Open(Ok(open)) => self.start_opening(path, open, None),
            Opened::OpenAnswered(open, how) => {
                self.start_opening(path, open, Some((path.to_path_buf(), how)))
            }
            Opened::Open(Err(refused)) => self.exec_refused(&refused, ctx),
            Opened::Browse(to) => {
                self.followed(Place::Archive(path.to_path_buf(), PathBuf::new()), to, ctx)
            }
            Opened::Choose => self.choose_program_for(path, None, ctx),
            Opened::Copied(file, opened) | Opened::Target(file, opened) => {
                self.opened(&file, *opened, ctx)
            }
            Opened::Runs => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = tr!("archive-runs", name = &*name);
                self.message_box(&tr!("archive-open-failed-title"), text, ctx)
            }
            Opened::NotCopied(why) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = tr!("archive-copy-failed", name = &*name, why = why);
                self.message_box(&tr!("archive-open-failed-title"), text, ctx)
            }
            Opened::Run(argv, scope, how) => {
                self.launches.push_back(Launch::Run(path.to_path_buf(), argv, scope, how));
                Reply { handoffs: 1, ..Reply::redraw() }
            }
            Opened::Ran(Ok(())) => Reply::redraw(),
            Opened::Ask(open, question) => self.ask_run(path, Vec::new(), open, question, ctx),
            Opened::InImage(image, how) => {
                self.open_in_image(image, vec![path.to_path_buf()], how, ctx)
            }
            Opened::AskIn(docs, question) => {
                self.ask_run(path, docs, ScriptOpen::Run, question, ctx)
            }
            Opened::Launcher(ask) => self.ask_launcher(path, *ask, ctx),
            Opened::Refused => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = reprisefs::program::launcher_refused_text(&name);
                self.message_box(&reprisefs::program::ask_title(), text, ctx)
            }
            Opened::NotAllowed(error) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = tr!("launcher-allow-failed", name = &*name, error = error);
                self.message_box(&tr!("launcher-allow-failed-title"), text, ctx)
            }
            Opened::Ran(Err(e)) => {
                log::warn!("run {}: {e}", path.display());
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = reprisefs::program::run_failed_text(&name, &e);
                self.message_box(&name, text, ctx)
            }
            Opened::NotStarted(name, e) => {
                log::warn!("start {name}: {e}");
                let text = reprisefs::program::run_failed_text(&name, &e);
                self.message_box(&name, text, ctx)
            }
        }
    }
}
