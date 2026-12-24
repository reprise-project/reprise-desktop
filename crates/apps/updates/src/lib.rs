//! reprise-updates: Software Updates.
//!
//! One process for the session, autostarted hidden with `--tray`. Closing the window hides it; an
//! install carries on behind it.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("updates");

mod access;
mod flatpak;
mod flatpakrun;
mod fwupd;
mod guard;
mod installer;
mod leftover;
mod model;
mod ownsettings;
mod packagekit;
mod pkgfile;
mod programlist;
mod programs;
mod restart;
mod snap;
mod startcalls;
mod startplace;
mod stillopen;
mod tray;
mod window;
mod wineprograms;
mod worker;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use repriseapp::keys::{dialog_key, form_input};
use repriseapp::{App, BTN_LEFT, Ctx, Event, PointerInput, Reply, WinId};
use reprisekit::access::Tree;
use reprisekit::raster::Canvas;
use reprisekit::theme::TextUnits;
use reprisekit::tr;

use model::{Announced, Change, Phase, Restart, Update};

const ICON: &str = "system-software-update";

struct UpdatesApp {
    tray: Option<reprisetray::TrayHandle>,
    msgs: Option<Receiver<reprisetray::Msg>>,
    worker: Option<Receiver<worker::Msg>>,
    jobs: Option<worker::Jobs>,
    phase: Phase,
    updates: Vec<Update>,
    announced: Announced,
    /// The ready balloon still in the tray's list: whether its headline names security updates.
    news_security: Option<bool>,
    /// An install just ended: its result stays up through the check that follows it.
    hold: bool,
    /// What an earlier install asked for; a later one, dismissed or failed, leaves it owed.
    owed: Restart,
    /// The phase tells why an install failed, which a check has not replaced yet.
    install_failed: bool,
    /// Updates this account can't install are only shown, and leave the ready balloon out.
    rights: model::Rights,
    /// Flatpak operations a stopped install named, each with its row: the next Install brings along
    /// the ones still checked.
    brought: Vec<(model::Op, Update)>,
    tray_state: Option<model::TrayLook>,
    /// What the restart watch last said, and `[updates] restart_notice`, reread on each config change.
    restart_due: Option<restart::Due>,
    notice_on: bool,
    config: Option<repriseconf::ConfigWatch>,
    /// The once-a-boot mark of the restart balloon, and this boot's id.
    mark: PathBuf,
    boot: String,
    /// Reads and writes the mark, which may lie on a home that stopped answering.
    marks: reprisexdg::worker::Worker,
    /// The balloons a mark's read past its wait owes, once it lands.
    late_balloons: (Sender<restart::Due>, Receiver<restart::Due>),
    waker: Option<repriseapp::Waker>,
    /// Asks the compositor to restart; a test puts a stand-in here.
    restarter: fn() -> zbus::Result<()>,

    window: window::Window,
    icon_loaded: bool,
    hidden: bool,
    tray_only: bool,
    /// The text size at the last event, which `initial_size` grows the window by.
    units: TextUnits,
    /// The client size last asked for the window.
    asked: (i32, i32),
    /// The one asked for a text that has to show whole.
    grown: (i32, i32),
}

impl UpdatesApp {
    fn new(tray_only: bool) -> UpdatesApp {
        UpdatesApp {
            tray: None,
            msgs: None,
            worker: None,
            jobs: None,
            phase: Phase::Unchecked,
            updates: Vec::new(),
            announced: Announced::default(),
            news_security: None,
            hold: false,
            owed: Restart::None,
            install_failed: false,
            rights: model::Rights::ALL,
            brought: Vec::new(),
            tray_state: None,
            restart_due: None,
            notice_on: repriseconf::current().restart_notice,
            config: None,
            mark: restart::mark_path(),
            boot: restart::boot_id(),
            marks: reprisexdg::worker::Worker::new("restart-mark"),
            late_balloons: channel(),
            waker: None,
            restarter: reprisebus::tray::restart,
            window: window::Window::new(None, reprisefs::sysinfo::family()),
            units: TextUnits::ONE,
            asked: window::CLIENT,
            grown: (0, 0),
            icon_loaded: false,
            hidden: tray_only,
            tray_only,
        }
    }

    /// The tray shows the phase first, so the balloon wears its picture. The ready balloon is
    /// resident, so a withdraw still finds it after a click.
    fn notify(&mut self, (summary, body): (String, String), tag: u32) {
        self.push_state();
        if let Some(t) = &self.tray {
            if tag == tray::NEWS_BALLOON {
                t.notify_resident(&summary, &body, tag, &[]);
            } else {
                t.notify_clickable(&summary, &body, tag);
            }
        }
    }

    fn push_state(&mut self) {
        let next = model::tray_look(&self.phase, &self.updates, self.window.skipped);
        if self.tray_state.as_ref() == Some(&next) {
            return;
        }
        if let Some(t) = &self.tray {
            t.set_state(tray::shown(&next));
        }
        self.tray_state = Some(next);
    }

    /// A restart or log off an install asked for holds until it happens: later checks leave it up.
    fn waits_on_restart(&self) -> bool {
        matches!(
            self.phase,
            Phase::Installed(Restart::System | Restart::Session) | Phase::RestartDue(_)
        )
    }

    fn settled(&self) -> Phase {
        match self.owed {
            Restart::None => Phase::Ready,
            r => Phase::Installed(r),
        }
    }

    /// A restart the system needs shows until it happens, and balloons once a boot. An install's
    /// result says it instead; a running install, or one stopped to name what it brings along,
    /// holds it.
    fn settle_restart(&mut self) {
        let Some(due) = self.restart_due.filter(|_| self.notice_on) else {
            if matches!(self.phase, Phase::RestartDue(_)) {
                self.phase = self.settled();
            }
            return;
        };
        match self.phase {
            Phase::Checking | Phase::Installing { .. } | Phase::Needs(..) => return,
            Phase::RestartDue(_) => {
                self.phase = Phase::RestartDue(due);
                return;
            }
            Phase::Installed(Restart::System) => {
                self.mark_boot(None);
                return;
            }
            Phase::Installed(_) => self.phase = Phase::Installed(Restart::System),
            // The failure shows until the next check; the balloon tells the restart meanwhile.
            Phase::Failed(_) if self.install_failed => {}
            Phase::Unchecked | Phase::Ready | Phase::Failed(_) => {
                self.phase = Phase::RestartDue(due)
            }
        }
        self.mark_boot(Some(due));
    }

    /// Shows `balloon` when this boot had none yet; past the worker's wait it goes up on the wake
    /// the mark lands on.
    fn mark_boot(&mut self, balloon: Option<restart::Due>) {
        let (mark, boot) = (self.mark.clone(), self.boot.clone());
        let first = move || restart::first_this_boot(&mark, &boot);
        let (owed, waker) = (self.late_balloons.0.clone(), self.waker.clone());
        let late = move |first: bool| {
            if let (true, Some(due)) = (first, balloon)
                && owed.send(due).is_ok()
                && let Some(w) = waker
            {
                w.wake();
            }
        };
        let wait = reprisexdg::worker::WAIT;
        if self.marks.ask_or_leave("mark", wait, first, late) == Some(true)
            && let Some(due) = balloon
        {
            self.restart_balloon(due);
        }
    }

    fn restart_balloon(&mut self, due: restart::Due) {
        self.push_state();
        if let Some(t) = &self.tray {
            let (summary, body) = model::restart_balloon(due);
            t.notify_buttons(
                &summary,
                &body,
                tray::RESTART_BALLOON,
                &tray::restart_buttons().each_ref().map(String::as_str),
            );
        }
    }

    fn check(&mut self) {
        if self.phase.busy() {
            return;
        }
        if let Some(j) = &self.jobs {
            j.send(worker::Job::Check(worker::Asked::Now));
        }
    }

    /// The checked updates, and the checked rows Flatpak installs along with them.
    fn picked(&self) -> (Vec<Update>, Vec<model::Op>) {
        let picked = (self.updates.iter())
            .filter(|u| self.window.wanted(u))
            .cloned()
            .collect();
        let allowed = (self.brought.iter())
            .filter(|(_, row)| self.window.wanted(row))
            .map(|(op, _)| op.clone())
            .collect();
        (picked, allowed)
    }

    fn install(&mut self) {
        let (picked, allowed) = self.picked();
        if self.phase.busy() || self.hold || picked.is_empty() {
            return;
        }
        self.phase = Phase::Installing {
            fraction: None,
            doing: tr!("install-preparing"),
            request: None,
        };
        if let Some(j) = &self.jobs {
            j.send(worker::Job::Install(picked, allowed));
        }
    }

    fn worker_msg(&mut self, m: worker::Msg) {
        match m {
            worker::Msg::Checking => {
                let needs = matches!(self.phase, Phase::Needs(..));
                if !self.hold && !self.waits_on_restart() && !needs {
                    self.phase = Phase::Checking;
                }
            }
            worker::Msg::Checked(found) => {
                let (updates, failed) = model::merge(&self.updates, found);
                // The names a stopped install gave stay up while the user decides, until the list
                // changes.
                if matches!(self.phase, Phase::Needs(..)) && updates != self.updates {
                    self.phase = Phase::Ready;
                    self.brought.clear();
                }
                // A check already running when Install was pressed ends before the install starts:
                // the phase stays Installing, so its progress keeps showing.
                let keep = std::mem::take(&mut self.hold)
                    || self.waits_on_restart()
                    || matches!(self.phase, Phase::Installing { .. } | Phase::Needs(..));
                // Only a background find of updates this account installs balloons: with the
                // window up, the list says it.
                let mine = self.rights.mine(&updates);
                let news = self.announced.news(&mine) && self.hidden;
                self.updates = updates;
                if let Some(why) = &failed {
                    log::warn!("checking for updates: {why}");
                }
                if !keep {
                    self.install_failed = false;
                    self.phase = match failed {
                        Some(why) => Phase::Failed(model::check_failed(&why)),
                        None => self.settled(),
                    };
                }
                // A newer ready balloon replaces the open one, and one whose headline no longer
                // holds is taken back.
                let security = model::has_security(&mine);
                if let Some(said) = self.news_security
                    && (news || mine.is_empty() || (said && !security))
                {
                    self.news_security = None;
                    if let Some(t) = &self.tray {
                        t.withdraw(tray::NEWS_BALLOON);
                    }
                }
                if news {
                    self.notify(model::news_balloon(&mine), tray::NEWS_BALLOON);
                    self.news_security = Some(security);
                }
            }
            worker::Msg::Progress { fraction, doing } => {
                if let Phase::Installing {
                    fraction: f,
                    doing: d,
                    ..
                } = &mut self.phase
                {
                    *f = fraction.or(*f);
                    *d = doing;
                }
            }
            worker::Msg::Request(r) => {
                // One to do now shows in the window; it balloons when the window is hidden or closes. One
                // that finishes the update afterwards always balloons, as the install ends with it.
                if let Some(r) = &r
                    && (self.hidden || !r.now)
                {
                    self.notify(model::request_balloon(r), 0);
                }
                if let Phase::Installing { request, .. } = &mut self.phase {
                    *request = r.filter(|r| r.now).map(|r| r.message);
                }
            }
            worker::Msg::Needs(ops) => {
                let (before, _) = self.picked();
                let more = (ops.iter())
                    .filter(|o| o.change != Change::Uninstall && !before.iter().any(|u| o.is(u)))
                    .count();
                let apps = ops.iter().filter(|o| !o.access.is_empty()).count();
                let listed: Vec<String> = self
                    .updates
                    .iter()
                    .filter(|u| ops.iter().any(|o| o.is(u)))
                    .map(Update::key)
                    .collect();
                // A line says what this answer brings, not what an earlier one did.
                (self.brought).retain(|(old, _)| !ops.iter().any(|o| o.same_ref(old)));
                let unlisted: Vec<model::Op> = (ops.iter())
                    .filter(|o| !self.updates.iter().any(|u| o.is(u)))
                    .cloned()
                    .collect();
                let names = model::needs_names(&unlisted);
                for (op, name) in unlisted.into_iter().zip(names) {
                    let row = model::brought_row(&op, name);
                    self.brought.push((op, row));
                }
                for op in ops.iter().filter(|o| o.tells()) {
                    if let Some(u) = self.updates.iter().find(|u| op.is(u)) {
                        let row = model::told_row(op, u);
                        self.brought.push((op.clone(), row));
                    }
                }
                let brought = (self.brought.iter())
                    .filter(|(b, _)| ops.contains(b))
                    .map(|(_, row)| row.key());
                let picked: Vec<String> = listed.into_iter().chain(brought).collect();
                self.window.pick(&picked);
                let first = (self.brought.iter())
                    .find(|(op, _)| ops.contains(op) && !op.access.is_empty())
                    .map(|(_, row)| row.key());
                self.window.show = first;
                self.phase = Phase::Needs(more.max(usize::from(apps == 0)), apps);
                if self.hidden {
                    let why = model::headline(&self.phase, &self.updates, 0);
                    self.notify((tr!("install-needs-title"), why), 0);
                }
            }
            worker::Msg::Installed(done) => {
                self.hold = true;
                self.brought.clear();
                self.owed = self.owed.max(done.installed.unwrap_or(Restart::None));
                let why = model::install_why(&done);
                self.install_failed = !why.is_empty();
                if self.install_failed {
                    let (title, said) = model::install_ended(&done, &why);
                    self.phase = Phase::Failed(said);
                    if self.hidden {
                        self.notify((title, why), 0);
                    }
                } else if done.installed.is_some() {
                    let mut restart = self.owed;
                    if self.restart_due.is_some() && self.notice_on {
                        restart = restart.max(Restart::System);
                    }
                    self.phase = Phase::Installed(restart);
                    if self.hidden || restart != Restart::None {
                        self.notify(model::installed_balloon(restart, self.window.skipped), 0);
                    }
                } else {
                    self.phase = self.settled();
                }
            }
            worker::Msg::RestartDue(due) => self.restart_due = due,
            worker::Msg::Skipped(skipped) => self.window.skipped.metered = skipped,
            worker::Msg::NoPackageKit(missing) => self.window.skipped.packages = missing,
            worker::Msg::Rights(rights) => {
                self.rights = rights;
                self.window.rights = rights;
            }
        }
        self.settle_restart();
    }

    fn wake(&mut self) -> Reply {
        while let Some(m) = self.worker.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.worker_msg(m);
        }
        while let Ok(due) = self.late_balloons.1.try_recv() {
            if self.restart_due.is_some() && self.notice_on {
                self.restart_balloon(due);
            }
        }
        let msgs: Vec<tray::TrayMsg> = self
            .msgs
            .as_ref()
            .map(|rx| rx.try_iter().filter_map(tray::translate).collect())
            .unwrap_or_default();
        if self.config.as_mut().is_some_and(|w| w.take_changed()) {
            self.notice_on = repriseconf::current().restart_notice;
            self.settle_restart();
        }
        let raised = !msgs.is_empty();
        let mut shown = None;
        for msg in msgs {
            match msg {
                tray::TrayMsg::Open => {
                    self.hidden = false;
                    shown = Some(repriseapp::MAIN);
                }
                tray::TrayMsg::Check => self.check(),
                tray::TrayMsg::Restart => self.restart(),
            }
        }
        self.push_state();
        Reply {
            redraw: true,
            activate: reprisetray::handoff_for(self.tray.as_ref(), raised, shown),
            ..Reply::none()
        }
    }

    fn load_icons(&mut self, ctx: &mut Ctx) {
        if self.icon_loaded {
            return;
        }
        self.icon_loaded = true;
        if let Some(i) = ctx
            .icons
            .get(ICON, 32)
            .or_else(|| ctx.icons.get("software-update-available", 32))
        {
            self.window.set_icon(i);
        }
    }

    /// The rows that are none of the updates found.
    fn brought_keys(&self) -> BTreeSet<String> {
        (self.brought.iter())
            .filter(|(op, _)| !self.updates.iter().any(|u| op.is(u)))
            .map(|(_, row)| row.key())
            .collect()
    }

    fn rows(&self) -> Vec<Update> {
        if self.brought.is_empty() {
            return self.updates.clone();
        }
        let mut rows: Vec<Update> = (self.brought.iter()).map(|(_, row)| row.clone()).collect();
        let own = |u: &&Update| !self.brought.iter().any(|(_, row)| row.key() == u.key());
        rows.extend(self.updates.iter().filter(own).cloned());
        model::sort(&mut rows);
        rows
    }

    fn sync_window(&mut self, ctx: &Ctx) {
        self.window
            .fit(ctx.size, ctx.forms().text, &ctx.theme.controls());
        self.window.brought = self.brought_keys();
        self.window.sync(
            &self.phase,
            &self.rows(),
            self.hold,
            &ctx.text,
            &ctx.forms(),
        );
    }

    fn list_input(&mut self, ev: &Event, ctx: &Ctx) -> Option<window::Outcome> {
        use reprisekit::controls::listview::Input as ListInput;
        let cm = ctx.theme.controls();
        let input = match *ev {
            Event::Key(ref k) => return self.window.list_key(&dialog_key(k)?, &cm),
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                ..
            }) => ListInput::Press(x, y),
            Event::Pointer(PointerInput::Motion { x, y }) => ListInput::Motion(x, y),
            Event::Pointer(PointerInput::Release {
                x,
                y,
                button: BTN_LEFT,
                ..
            }) => ListInput::Release(x, y),
            Event::Pointer(PointerInput::Scroll { x, y, rows }) => ListInput::Scroll(x, y, rows),
            _ => return None,
        };
        self.window.list_pointer(input, &cm)
    }

    /// Restart Now: the compositor's Restart, so programs get to ask about unsaved work.
    fn restart(&self) {
        if let Err(e) = (self.restarter)() {
            log::warn!("the compositor did not take the restart: {e}");
        }
    }
}

impl App for UpdatesApp {
    fn title(&self) -> String {
        tray::title()
    }

    fn app_id(&self) -> String {
        "reprise.updates".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        self.units.size(window::CLIENT)
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.waker = Some(waker.clone());
        // The tray goes first: it takes the `reprise.updates` bus name, and a second instance
        // exits here once it has raised the first.
        let first = model::tray_look(&self.phase, &self.updates, self.window.skipped);
        match tray::start(waker.clone(), &first).or_exit(self.tray_only) {
            Ok(Some((t, msgs))) => {
                self.tray = Some(t);
                self.msgs = Some(msgs);
                self.tray_state = Some(first);
            }
            Ok(None) => {}
            Err(code) => return repriseapp::Start::Exit(code),
        }
        let w = waker.clone();
        self.config = repriseconf::watch(move || w.wake());
        let (rx, jobs) = worker::start(waker, !self.tray_only);
        self.worker = Some(rx);
        self.jobs = Some(jobs);
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.units = ctx.forms().text;
        let motion = match ev {
            Event::Pointer(PointerInput::Motion { x, y }) => Some((x, y)),
            _ => None,
        };
        let left = matches!(ev, Event::Pointer(PointerInput::Leave));
        let mut reply = self.dispatch(win, ev, ctx);
        if let Some((x, y)) = motion {
            reply.pointer = self.window.list_shape(x, y, &ctx.theme.controls());
            reply.redraw |= self.window.list_rest(x, y, &ctx.text, &ctx.theme);
        }
        if left {
            self.window.list_leave();
        }
        let size = self.units.size(window::CLIENT);
        reply.ask_size(&mut self.asked, size);
        match self.window.lacks() {
            0 if matches!(self.phase, Phase::Needs(..) | Phase::Failed(_)) => {}
            0 => self.grown = (0, 0),
            more => {
                let size = (ctx.size.0, ctx.size.1 + self.units.len(more));
                reply.ask_size(&mut self.grown, size);
            }
        }
        reply
    }

    fn draw(&mut self, _win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.sync_window(ctx);
        self.window
            .draw(c, &ctx.text, &ctx.theme, &ctx.forms(), &self.phase);
    }
}

impl repriseapp::Extended for UpdatesApp {
    fn min_size(&self, _win: WinId) -> Option<(i32, i32)> {
        Some(self.units.size(window::LEAST))
    }

    fn hidden(&self) -> bool {
        self.hidden
    }

    fn access(&mut self, _win: WinId, tree: &mut Tree, ctx: &Ctx) {
        self.window.access(
            tree,
            &ctx.text,
            ctx.forms().fonts.size_px,
            &ctx.theme.controls(),
        );
    }

    fn reader(&mut self, _win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        let px = ctx.forms().fonts.size_px;
        (self.window).reader(act, &ctx.text, px, &ctx.theme.controls())
    }
}

impl UpdatesApp {
    fn dispatch(&mut self, _win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if matches!(ev, Event::Wake) {
            let reply = self.wake();
            // A window never shown has no checks to keep: until then its fonts and icons wait.
            if !self.hidden || self.icon_loaded {
                self.load_icons(ctx);
                self.sync_window(ctx);
            }
            return reply;
        }
        self.load_icons(ctx);
        self.sync_window(ctx);
        let out = match self.list_input(&ev, ctx) {
            Some(out) => out,
            None => match ev {
                Event::CloseRequest => window::Outcome::Close,
                ev => match form_input(&mut self.window.form, &ev, ctx) {
                    Some(ev) => self.window.event(ev),
                    None => return Reply::none(),
                },
            },
        };
        let reply = match out {
            window::Outcome::None => return Reply::none(),
            window::Outcome::Redraw => Reply::redraw(),
            window::Outcome::Check => {
                self.check();
                Reply::redraw()
            }
            window::Outcome::Programs => Reply {
                spawn: vec![PROGRAM_LIST.map(Into::into).to_vec()],
                spawn_app: reprisefs::apps::AppId::new("reprise-install"),
                ..Reply::redraw()
            },
            window::Outcome::Install => {
                self.install();
                self.push_state();
                Reply::redraw()
            }
            window::Outcome::Restart => {
                self.restart();
                Reply::none()
            }
            window::Outcome::Close => {
                self.window.let_go();
                if let Some(balloon) = model::closed_balloon(&self.phase) {
                    self.notify(balloon, 0);
                }
                self.hidden = true;
                Reply::redraw()
            }
        };
        self.sync_window(ctx);
        reply
    }
}

const PROGRAM_LIST: [&str; 2] = ["reprise-updates", "--uninstall"];

/// `--install FILE` and `--uninstall FILE` open the install sheet, `--uninstall` alone the list of
/// what can be uninstalled. `--install` without a file (a session restoring the sheet) does
/// nothing.
pub fn main(args: Vec<std::ffi::OsString>) {
    if args.len() == 1 && args[0] == "--uninstall" {
        return programlist::main();
    }
    if installer::asks_for_sheet(&args) {
        if let Some(target) = installer::target(&args) {
            installer::main(target);
        }
        return;
    }
    repriseapp::applet_main(&args, UpdatesApp::new);
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Group, Kind, Origin};
    use reprisekit::controls::form::Event::Pressed;

    fn update(name: &str) -> Update {
        Update {
            id: format!("{name};2;x86_64;core"),
            name: name.into(),
            current: String::new(),
            version: "2".into(),
            summary: String::new(),
            kind: Kind::Normal,
            origin: Origin::Package,
        }
    }

    fn found(r: Result<Vec<Update>, &str>) -> worker::Msg {
        worker::Msg::Checked(vec![(Group::Packages, r.map_err(String::from))])
    }

    fn installed(restart: Restart) -> worker::Msg {
        worker::Msg::Installed(worker::Outcome {
            installed: Some(restart),
            ..worker::Outcome::default()
        })
    }

    fn refused(why: &str) -> worker::Msg {
        worker::Msg::Installed(worker::Outcome {
            failures: vec![why.into()],
            ..worker::Outcome::default()
        })
    }

    #[test]
    fn the_window_resizes_and_its_least_size_follows_the_text() {
        use repriseapp::{Extended, MAIN};
        let mut app = UpdatesApp::new(true);
        assert!(!app.fixed(), "its border drags and it maximizes");
        assert_eq!(app.min_size(MAIN), Some(window::LEAST));
        assert!(window::LEAST.0 < window::CLIENT.0 && window::LEAST.1 < window::CLIENT.1);
        let classic = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Classic);
        app.units = classic.with_text_size(150).text;
        assert_eq!(app.min_size(MAIN), Some(app.units.size(window::LEAST)));
        assert!(app.min_size(MAIN).unwrap().0 > window::LEAST.0);
    }

    #[test]
    fn an_install_result_outlasts_the_check_after_it() {
        let mut app = UpdatesApp::new(true);
        app.worker_msg(found(Ok(vec![update("a")])));
        assert_eq!(app.phase, Phase::Ready);
        app.install();
        assert!(app.phase.busy());
        app.worker_msg(worker::Msg::Progress {
            fraction: Some(0.25),
            doing: "Installing a".into(),
        });
        app.worker_msg(worker::Msg::Progress {
            fraction: None,
            doing: "Installing b".into(),
        });
        assert_eq!(
            app.phase,
            Phase::Installing {
                fraction: Some(0.25),
                doing: "Installing b".into(),
                request: None,
            }
        );
        app.worker_msg(installed(Restart::None));
        app.worker_msg(worker::Msg::Checking);
        app.worker_msg(found(Ok(Vec::new())));
        assert_eq!(app.phase, Phase::Installed(Restart::None));
        app.worker_msg(worker::Msg::Checking);
        assert_eq!(app.phase, Phase::Checking);
        app.worker_msg(found(Ok(Vec::new())));
        assert_eq!(app.phase, Phase::Ready);
    }

    #[test]
    fn install_waits_for_the_check_after_an_install() {
        let mut app = UpdatesApp::new(true);
        app.worker_msg(found(Ok(vec![update("a")])));
        app.worker_msg(installed(Restart::None));
        let (text, theme) = window_env();
        let act = |app: &mut UpdatesApp| {
            app.window
                .sync(&app.phase, &app.updates, app.hold, &text, &theme);
            app.window.event(Pressed("act"))
        };
        assert_eq!(act(&mut app), window::Outcome::None, "the list is stale");
        app.install();
        assert_eq!(app.phase, Phase::Installed(Restart::None));
        app.worker_msg(worker::Msg::Checking);
        app.worker_msg(found(Ok(vec![update("a")])));
        assert_eq!(act(&mut app), window::Outcome::Install);
    }

    #[test]
    fn a_pending_restart_survives_later_checks() {
        let mut app = UpdatesApp::new(true);
        app.worker_msg(installed(Restart::System));
        for _ in 0..2 {
            app.worker_msg(worker::Msg::Checking);
            app.worker_msg(found(Ok(Vec::new())));
        }
        assert_eq!(app.phase, Phase::Installed(Restart::System));
        assert!(model::tray_look(&app.phase, &app.updates, app.window.skipped).active);
    }

    #[test]
    fn a_check_ending_after_install_was_pressed_leaves_it_installing() {
        let mut app = UpdatesApp::new(true);
        app.worker_msg(found(Ok(vec![update("a")])));
        app.install();
        app.worker_msg(installed(Restart::Session));
        app.worker_msg(found(Ok(vec![update("b")])));
        app.worker_msg(worker::Msg::Checking);
        app.install();
        app.worker_msg(found(Ok(vec![update("b")])));
        assert!(app.phase.busy(), "still installing, not {:?}", app.phase);
        app.worker_msg(worker::Msg::Progress {
            fraction: Some(0.5),
            doing: "Installing b".into(),
        });
        assert_eq!(
            app.phase,
            Phase::Installing {
                fraction: Some(0.5),
                doing: "Installing b".into(),
                request: None,
            }
        );
    }

    #[test]
    fn a_dismissed_install_returns_to_the_list_and_a_refused_one_says_so() {
        let mut app = UpdatesApp::new(true);
        app.worker_msg(found(Ok(vec![update("a")])));
        app.install();
        let dismissed = |installed| {
            worker::Msg::Installed(worker::Outcome {
                installed,
                dismissed: true,
                ..worker::Outcome::default()
            })
        };
        app.worker_msg(dismissed(None));
        assert_eq!(app.phase, Phase::Ready);
        assert_eq!(app.updates.len(), 1);

        app.install();
        app.worker_msg(dismissed(Some(Restart::None)));
        let some = "Some updates could not be installed. The password prompt was dismissed.";
        assert_eq!(app.phase, Phase::Failed(some.into()));

        app.install();
        app.worker_msg(refused("Failed to obtain authentication."));
        assert_eq!(
            app.phase,
            Phase::Failed(
                "The updates could not be installed. Failed to obtain authentication.".into()
            )
        );
        app.install();
        app.worker_msg(worker::Msg::Installed(worker::Outcome {
            installed: Some(Restart::None),
            late: vec![("Pinball".into(), [access::Access::Files].into())],
            ..worker::Outcome::default()
        }));
        let Phase::Failed(said) = &app.phase else {
            panic!("{:?}", app.phase);
        };
        assert!(said.starts_with("The updates were installed. Pinball can do more now"));
    }

    #[test]
    fn an_install_that_failed_in_part_says_so_and_then_shows_the_restart_it_owes() {
        let failed = || Phase::Failed("Some updates could not be installed. No network.".into());
        for watched in [false, true] {
            let (mut app, dir) = restart_app("partly", true);
            app.worker_msg(found(Ok(vec![update("a")])));
            app.install();
            if watched {
                app.worker_msg(worker::Msg::RestartDue(Some(restart::Due::System)));
            }
            let restart = if watched {
                Restart::None
            } else {
                Restart::System
            };
            app.worker_msg(worker::Msg::Installed(worker::Outcome {
                installed: Some(restart),
                failures: vec!["No network.".into()],
                ..worker::Outcome::default()
            }));
            app.worker_msg(worker::Msg::Checking);
            app.worker_msg(found(Ok(vec![update("a")])));
            assert_eq!(app.phase, failed(), "the failure shows first");
            assert_eq!(marked(&app), watched, "a balloon tells the watched restart");
            app.worker_msg(worker::Msg::Checking);
            app.worker_msg(found(Ok(vec![update("a")])));
            let then = match watched {
                true => Phase::RestartDue(restart::Due::System),
                false => Phase::Installed(Restart::System),
            };
            assert_eq!(app.phase, then);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_device_request_heads_the_window_until_the_device_carries_on() {
        let mut app = UpdatesApp::new(false);
        app.worker_msg(found(Ok(vec![update("a")])));
        app.install();
        let replug = model::Request {
            message: "Unplug Webcam and plug it back in to continue the update.".into(),
            now: true,
        };
        app.worker_msg(worker::Msg::Request(Some(replug.clone())));
        app.worker_msg(worker::Msg::Progress {
            fraction: Some(0.5),
            doing: "Waiting for you".into(),
        });
        assert_eq!(model::headline(&app.phase, &app.updates, 1), replug.message);
        app.worker_msg(worker::Msg::Request(None));
        assert!(
            model::headline(&app.phase, &app.updates, 1).starts_with("Installing updates."),
            "{:?}",
            app.phase
        );
        app.worker_msg(worker::Msg::Request(Some(model::Request {
            now: false,
            ..replug
        })));
        assert!(
            model::headline(&app.phase, &app.updates, 1).starts_with("Installing updates."),
            "a request for afterwards goes to a balloon"
        );
    }

    #[test]
    fn a_failed_check_says_so_and_keeps_the_list() {
        let mut app = UpdatesApp::new(true);
        app.worker_msg(found(Ok(vec![update("a")])));
        app.worker_msg(found(Err("No network.")));
        assert_eq!(
            app.phase,
            Phase::Failed("Reprise could not check for updates. No network.".into())
        );
        assert_eq!(app.updates.len(), 1);
    }

    fn restart_app(name: &str, notice_on: bool) -> (UpdatesApp, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("reprise-updates-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app = UpdatesApp {
            notice_on,
            mark: dir.join("restart-notice"),
            boot: "boot-1".into(),
            ..UpdatesApp::new(true)
        };
        (app, dir)
    }

    fn marked(app: &UpdatesApp) -> bool {
        std::fs::read_to_string(&app.mark).is_ok_and(|s| s.trim() == "boot-1")
    }

    #[test]
    fn a_restart_the_system_needs_holds_through_checks_until_it_goes() {
        let (mut app, dir) = restart_app("due", true);
        app.worker_msg(worker::Msg::RestartDue(Some(restart::Due::System)));
        assert_eq!(app.phase, Phase::RestartDue(restart::Due::System));
        assert!(marked(&app), "the balloon went up this boot");
        let look = model::tray_look(&app.phase, &app.updates, app.window.skipped);
        assert_eq!((look.icon, look.active), ("system-reboot", true));
        app.worker_msg(worker::Msg::Checking);
        app.worker_msg(found(Ok(vec![update("a")])));
        assert_eq!(app.phase, Phase::RestartDue(restart::Due::System));
        assert_eq!(app.updates.len(), 1);
        let (text, theme) = window_env();
        app.window
            .sync(&app.phase, &app.updates, app.hold, &text, &theme);
        assert_eq!(
            app.window.event(Pressed("act")),
            window::Outcome::Install,
            "the update found later can be installed"
        );
        assert_eq!(
            app.window.event(Pressed("restart")),
            window::Outcome::Restart
        );
        let look = model::tray_look(&app.phase, &app.updates, app.window.skipped);
        assert_eq!(look.icon, "system-reboot");
        app.worker_msg(worker::Msg::RestartDue(Some(restart::Due::Reprise)));
        assert_eq!(
            app.phase,
            Phase::RestartDue(restart::Due::Reprise),
            "the reason follows the watch"
        );
        app.worker_msg(worker::Msg::RestartDue(None));
        assert_eq!(app.phase, Phase::Ready);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_install_that_brings_along_more_stops_and_checks_each_as_a_row() {
        let (mut app, dir) = restart_app("needs", true);
        app.worker_msg(worker::Msg::RestartDue(Some(restart::Due::Reprise)));
        let system = model::Install::System;
        let telegram = Update {
            id: "app/org.telegram.desktop/x86_64/stable".into(),
            origin: Origin::App(system),
            ..update("Telegram")
        };
        let platform = Update {
            id: "runtime/org.gnome.Platform/x86_64/51".into(),
            origin: Origin::Runtime(system),
            ..update("GNOME Platform")
        };
        app.worker_msg(worker::Msg::Checked(vec![(
            Group::Flatpak,
            Ok(vec![telegram.clone(), platform.clone()]),
        )]));
        let (text, theme) = window_env();
        let cm = theme.controls();
        let sync = |app: &mut UpdatesApp| {
            let rows = app.rows();
            app.window.brought = app.brought_keys();
            app.window.sync(&app.phase, &rows, app.hold, &text, &theme);
        };
        sync(&mut app);
        app.window
            .list_key(&reprisekit::controls::form::Key::Down, &cm);
        app.window
            .list_key(&reprisekit::controls::form::Key::Space, &cm);
        assert!(!app.window.wanted(&platform), "only Telegram is picked");

        app.install();
        let op = |id: &str, name: &str| model::Op {
            install: system,
            id: id.into(),
            branch: "51".into(),
            name: name.into(),
            change: Change::Update,
            other: None,
            access: BTreeSet::new(),
        };
        let locale = op("org.gnome.Platform.Locale", "org.gnome.Platform.Locale");
        let needs = worker::Msg::Needs(vec![
            locale.clone(),
            op("org.gnome.Platform", "GNOME Platform"),
        ]);
        app.worker_msg(needs);
        assert_eq!(app.phase, Phase::Needs(2, 0));
        sync(&mut app);
        let names: Vec<String> = app.rows().into_iter().map(|u| u.name).collect();
        assert_eq!(
            names,
            ["Telegram", "GNOME Platform", "org.gnome.Platform.Locale"],
            "the unlisted one is a row of its own, the listed one is not repeated"
        );
        let locale_row = app.brought[0].1.clone();
        assert!(
            app.window.wanted(&platform),
            "the runtime's row is checked again"
        );
        assert!(app.window.wanted(&locale_row), "the brought row is checked");
        let (picked, allowed) = app.picked();
        assert_eq!(picked, [telegram.clone(), platform.clone()]);
        assert_eq!(
            allowed,
            std::slice::from_ref(&locale),
            "Install brings it along"
        );

        app.worker_msg(worker::Msg::RestartDue(Some(restart::Due::Reprise)));
        assert!(
            matches!(app.phase, Phase::Needs(..)),
            "a restart waiting leaves the headline up"
        );
        let same = app.updates.clone();
        app.worker_msg(worker::Msg::Checking);
        app.worker_msg(worker::Msg::Checked(vec![(Group::Flatpak, Ok(same))]));
        assert!(
            matches!(app.phase, Phase::Needs(..)),
            "a check finding the same updates leaves the headline up"
        );
        assert_eq!(app.brought.len(), 1, "and the brought row");

        sync(&mut app);
        app.window
            .list_key(&reprisekit::controls::form::Key::Down, &cm);
        app.window
            .list_key(&reprisekit::controls::form::Key::Space, &cm);
        assert!(!app.window.wanted(&locale_row));
        assert!(
            app.picked().1.is_empty(),
            "an unchecked brought row stays behind"
        );
        app.worker_msg(worker::Msg::Needs(vec![locale.clone()]));
        assert_eq!(
            app.brought.len(),
            1,
            "asking again does not add a second row"
        );
        assert!(app.window.wanted(&locale_row), "and checks the row again");

        sync(&mut app);
        assert_eq!(app.window.event(Pressed("act")), window::Outcome::Install);
        app.install();
        app.worker_msg(installed(Restart::None));
        assert!(app.brought.is_empty());

        app.phase = Phase::Needs(1, 0);
        app.brought = vec![(locale.clone(), model::brought_row(&locale, "Locale".into()))];
        app.worker_msg(worker::Msg::Checked(vec![(Group::Flatpak, Ok(Vec::new()))]));
        assert!(
            !matches!(app.phase, Phase::Needs(..)),
            "a changed list drops the headline"
        );
        assert!(app.brought.is_empty(), "and the brought rows");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn wide_access_an_update_asks_for_shows_on_its_line_before_a_second_install() {
        use access::Access::{Files, Windows};
        let (mut app, dir) = restart_app("access", true);
        let system = model::Install::System;
        let row = |name: &str| Update {
            id: format!("app/org.example.{name}/x86_64/stable"),
            origin: Origin::App(system),
            ..update(name)
        };
        let updates = vec![row("Editor"), row("Tool")];
        app.worker_msg(worker::Msg::Checked(vec![(Group::Flatpak, Ok(updates))]));
        let op = |access| model::Op {
            install: system,
            id: "org.example.Tool".into(),
            branch: "stable".into(),
            name: "Tool".into(),
            change: Change::Update,
            other: None,
            access: BTreeSet::from([access]),
        };
        let left = |app: &UpdatesApp, access| {
            let editor = model::Op {
                id: "org.example.Editor".into(),
                access: BTreeSet::new(),
                ..op(access)
            };
            let (picked, allowed) = app.picked();
            assert_eq!(picked.len(), 2);
            model::unpicked(&[editor, op(access)], &picked, &allowed).unwrap()
        };
        let (text, theme) = window_env();
        // The source may answer each Install with other access.
        for (access, says) in [
            (
                Windows,
                "Tool: It can read and control the windows of X11 programs.",
            ),
            (Files, "Tool: It can read and change all your files."),
        ] {
            let needs = left(&app, access);
            assert_eq!(needs, [op(access)]);
            app.worker_msg(worker::Msg::Needs(needs));
            assert_eq!(app.phase, Phase::Needs(0, 1));
            let rows = app.rows();
            assert_eq!(rows.len(), 2);
            app.window.brought = app.brought_keys();
            app.window.sync(&app.phase, &rows, false, &text, &theme);
            let line = app.window.selected().map(Update::about);
            assert_eq!(line.as_deref(), Some(says), "its row is selected");
            assert_eq!(left(&app, access), []);
        }
        assert_eq!(left(&app, Windows), [op(Windows)], "no line says it now");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_app_that_goes_for_another_one_says_so_and_waits_for_a_second_install() {
        let (mut app, dir) = restart_app("replaced", true);
        let system = model::Install::System;
        let old = Update {
            id: "app/org.example.Old/x86_64/stable".into(),
            origin: Origin::App(system),
            ..update("Old")
        };
        app.worker_msg(worker::Msg::Checked(vec![(
            Group::Flatpak,
            Ok(vec![old.clone()]),
        )]));
        let op = |id: &str, name: &str, change, other: &str| model::Op {
            install: system,
            id: id.into(),
            branch: "stable".into(),
            name: name.into(),
            change,
            other: Some(other.into()),
            access: BTreeSet::new(),
        };
        let ops = [
            op("org.example.New", "New", Change::Install, "Old"),
            op("org.example.Old", "Old", Change::Uninstall, "New"),
        ];
        let needs = model::unpicked(&ops, std::slice::from_ref(&old), &[]).unwrap();
        assert_eq!(needs, ops, "both wait");
        for _ in 0..2 {
            app.worker_msg(worker::Msg::Needs(needs.clone()));
        }
        assert_eq!(app.phase, Phase::Needs(1, 0));
        let about: Vec<String> = app.rows().iter().map(Update::about).collect();
        assert_eq!(
            about,
            [
                "New: It replaces Old.",
                "Old: Its maker replaced it by New, so Install uninstalls it."
            ]
        );
        assert_eq!(app.rows()[0].type_cell(), "Application (system)");
        let (text, theme) = window_env();
        app.window.brought = app.brought_keys();
        let rows = app.rows();
        app.window.sync(&app.phase, &rows, false, &text, &theme);
        let (picked, allowed) = app.picked();
        assert_eq!(picked, [old]);
        assert_eq!(model::unpicked(&ops, &picked, &allowed), Some(Vec::new()));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn window_env() -> (reprisekit::text::TextRenderer, reprisekit::theme::Theme) {
        let fonts = reprisekit::theme::FontConfig::default();
        (
            reprisekit::text::TextRenderer::load(&fonts),
            reprisekit::theme::Theme::default(),
        )
    }

    #[test]
    fn updates_found_before_the_window_shows_leave_fonts_and_icons_unread() {
        use reprisekit::icontheme::{IconCache, IconTheme};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let read = Arc::new(AtomicBool::new(false));
        let icons = {
            let read = read.clone();
            IconCache::deferred(move || {
                read.store(true, Ordering::Relaxed);
                IconTheme::load("test", &[])
            })
        };
        let theme = reprisekit::theme::Theme::default();
        let text = std::rc::Rc::new(reprisekit::text::TextRenderer::deferred(&theme.fonts));
        let mut ctx = Ctx::new(theme, text, icons, repriseapp::Waker::noop());
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = UpdatesApp {
            msgs: Some(rx),
            ..UpdatesApp::new(true)
        };
        app.worker_msg(found(Ok(vec![update("a")])));
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(!ctx.text.has_read_fonts() && !read.load(Ordering::Relaxed));
        tx.send(reprisetray::Rows::clicked(&tray::TrayMsg::Open))
            .unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(ctx.text.has_read_fonts() && read.load(Ordering::Relaxed));
    }

    #[test]
    fn a_restart_an_install_asked_for_outlasts_later_installs() {
        let mut app = UpdatesApp::new(true);
        app.worker_msg(installed(Restart::System));
        app.worker_msg(found(Ok(vec![update("b")])));
        app.install();
        assert!(app.phase.busy());
        app.worker_msg(worker::Msg::Installed(worker::Outcome::default()));
        assert_eq!(app.phase, Phase::Installed(Restart::System));
        app.install();
        app.worker_msg(installed(Restart::None));
        assert_eq!(app.phase, Phase::Installed(Restart::System));
        app.install();
        app.worker_msg(refused("No network."));
        app.worker_msg(found(Ok(vec![update("b")])));
        assert!(
            matches!(app.phase, Phase::Failed(_)),
            "the failure shows first"
        );
        app.worker_msg(found(Ok(vec![update("b")])));
        assert_eq!(app.phase, Phase::Installed(Restart::System));
    }

    #[test]
    fn a_restart_due_during_an_install_becomes_the_installs_restart() {
        let (mut app, dir) = restart_app("install", true);
        app.worker_msg(found(Ok(vec![update("linux")])));
        app.install();
        app.worker_msg(worker::Msg::RestartDue(Some(restart::Due::System)));
        assert!(app.phase.busy(), "the install's progress stays up");
        assert!(!marked(&app));
        app.worker_msg(installed(Restart::None));
        assert_eq!(app.phase, Phase::Installed(Restart::System));
        assert!(marked(&app), "the install's balloon said it");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_mark_that_does_not_answer_owes_the_balloon_until_it_lands() {
        let (mut app, dir) = restart_app("late-mark", true);
        let (go, gate) = channel::<()>();
        let held = app.marks.send(move || {
            let _ = gate.recv();
        });
        assert_eq!(held.wait(std::time::Duration::ZERO), None);
        let start = std::time::Instant::now();
        app.worker_msg(worker::Msg::RestartDue(Some(restart::Due::System)));
        assert!(
            start.elapsed() < reprisexdg::worker::WAIT,
            "the loop waited on the mark"
        );
        assert_eq!(app.phase, Phase::RestartDue(restart::Due::System));
        assert!(!marked(&app));

        go.send(()).unwrap();
        let owed = app
            .late_balloons
            .1
            .recv_timeout(std::time::Duration::from_secs(60));
        assert_eq!(
            owed,
            Ok(restart::Due::System),
            "the balloon is owed once marked"
        );
        assert!(marked(&app));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_restart_notice_switched_off_shows_nothing() {
        let (mut app, dir) = restart_app("off", false);
        app.worker_msg(worker::Msg::RestartDue(Some(restart::Due::System)));
        assert_eq!(app.phase, Phase::Unchecked);
        app.worker_msg(installed(Restart::None));
        assert_eq!(app.phase, Phase::Installed(Restart::None));
        assert!(!marked(&app));
        app.notice_on = true;
        app.settle_restart();
        assert_eq!(app.phase, Phase::Installed(Restart::System));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    static RESTARTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn counted_restart() -> zbus::Result<()> {
        RESTARTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    #[test]
    fn restart_now_on_the_balloon_asks_the_compositor_and_later_does_not() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = UpdatesApp {
            msgs: Some(rx),
            restarter: counted_restart,
            ..UpdatesApp::new(true)
        };
        tx.send(reprisetray::Msg::BalloonButton(tray::RESTART_BALLOON, 1))
            .unwrap();
        app.wake();
        assert_eq!(RESTARTS.load(std::sync::atomic::Ordering::SeqCst), 0);
        tx.send(reprisetray::Msg::BalloonButton(tray::RESTART_BALLOON, 0))
            .unwrap();
        app.wake();
        assert_eq!(RESTARTS.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn the_tray_shows_the_restart_before_the_balloon_about_it() {
        use reprisekit::trayart::{TrayArt, Updates};
        use reprisetray::Seen;
        let (tray, sent) = reprisetray::TrayHandle::recording();
        let mut app = UpdatesApp {
            tray: Some(tray),
            ..UpdatesApp::new(true)
        };
        app.worker_msg(installed(Restart::System));
        assert_eq!(
            sent.stream(),
            [
                Seen::State(TrayArt::Updates(Updates::Restart).id()),
                Seen::Balloon(tr!("balloon-installed-title")),
            ]
        );
    }

    #[test]
    fn the_ready_balloon_is_withdrawn_once_no_update_is_left() {
        use reprisetray::Seen;
        let (tray, sent) = reprisetray::TrayHandle::recording();
        let mut app = UpdatesApp {
            tray: Some(tray),
            ..UpdatesApp::new(true)
        };
        app.worker_msg(found(Ok(vec![update("a"), update("b")])));
        let balloons = |sent: &reprisetray::Sent| -> Vec<Seen> {
            (sent.stream().into_iter())
                .filter(|s| !matches!(s, Seen::State(_)))
                .collect()
        };
        let news = model::news_balloon(&app.updates).0;
        assert_eq!(balloons(&sent), [Seen::Resident(news)]);
        app.worker_msg(found(Ok(vec![update("b")])));
        assert_eq!(balloons(&sent), [], "one is still ready");
        app.worker_msg(installed(Restart::None));
        app.worker_msg(found(Ok(Vec::new())));
        assert_eq!(
            balloons(&sent),
            [
                Seen::Balloon(tr!("balloon-installed-title")),
                Seen::Withdrawn(tray::NEWS_BALLOON)
            ]
        );
    }

    #[test]
    fn the_security_ready_balloon_is_withdrawn_once_no_security_update_is_left() {
        use reprisetray::Seen;
        let (tray, sent) = reprisetray::TrayHandle::recording();
        let mut app = UpdatesApp {
            tray: Some(tray),
            ..UpdatesApp::new(true)
        };
        let balloons = |sent: &reprisetray::Sent| -> Vec<Seen> {
            (sent.stream().into_iter())
                .filter(|s| !matches!(s, Seen::State(_)))
                .collect()
        };
        let fix = Update {
            kind: Kind::Security,
            ..update("a")
        };
        app.worker_msg(found(Ok(vec![fix, update("b")])));
        assert_eq!(
            balloons(&sent),
            [Seen::Resident(tr!("balloon-news-security"))]
        );
        app.worker_msg(found(Ok(vec![update("b")])));
        assert_eq!(balloons(&sent), [Seen::Withdrawn(tray::NEWS_BALLOON)]);
        app.worker_msg(found(Ok(vec![update("b"), update("c")])));
        assert_eq!(balloons(&sent), [Seen::Resident(tr!("balloon-news"))]);
        app.worker_msg(found(Ok(vec![update("b"), update("c"), update("d")])));
        assert_eq!(
            balloons(&sent),
            [
                Seen::Withdrawn(tray::NEWS_BALLOON),
                Seen::Resident(tr!("balloon-news"))
            ],
            "a newer ready balloon replaces the open one"
        );
        app.worker_msg(found(Ok(Vec::new())));
        assert_eq!(balloons(&sent), [Seen::Withdrawn(tray::NEWS_BALLOON)]);
        app.worker_msg(found(Ok(Vec::new())));
        assert_eq!(balloons(&sent), [], "withdrawn once");
    }

    #[test]
    fn the_ready_balloon_counts_only_the_updates_the_account_installs() {
        use reprisetray::Seen;
        let (tray, sent) = reprisetray::TrayHandle::recording();
        let mut app = UpdatesApp {
            tray: Some(tray),
            ..UpdatesApp::new(true)
        };
        app.worker_msg(worker::Msg::Rights(model::Rights {
            packages: false,
            ..model::Rights::ALL
        }));
        let balloons = |sent: &reprisetray::Sent| -> Vec<Seen> {
            (sent.stream().into_iter())
                .filter(|s| !matches!(s, Seen::State(_)))
                .collect()
        };
        app.worker_msg(found(Ok(vec![update("a")])));
        assert_eq!(balloons(&sent), [], "a package needs an administrator");
        app.install();
        assert_eq!(app.phase, Phase::Ready);

        let runtime = Update {
            id: "runtime/org.example.Platform/x86_64/24".into(),
            origin: Origin::Runtime(model::Install::System),
            ..update("Platform")
        };
        app.worker_msg(found(Ok(vec![update("a"), runtime.clone()])));
        assert_eq!(balloons(&sent), [Seen::Resident(tr!("balloon-news"))]);
    }

    #[test]
    fn the_handoff_waits_for_the_wake_that_shows_the_window() {
        let handoff = reprisebus::instance::Handoff {
            token: Some("t".into()),
            by_key: true,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = UpdatesApp {
            tray: Some(reprisetray::TrayHandle::holding(handoff.clone())),
            msgs: Some(rx),
            ..UpdatesApp::new(true)
        };
        assert_eq!(app.wake().activate, None);
        tx.send(reprisetray::Rows::clicked(&tray::TrayMsg::Open))
            .unwrap();
        assert_eq!(app.wake().activate, Some((repriseapp::MAIN, handoff)));
    }
}
