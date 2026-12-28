#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("accounts");

mod acct;
mod adduser;
mod fingers;
mod keepfiles;
mod navhost;
mod passwd;
mod picture;
mod props;
mod rdpassword;
mod remote;
mod users;
pub mod welcome;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use repriseapp::asks::{self, Asks};
use repriseapp::ctxmenu::{self, Menu, Popup};
use repriseapp::filedlg::{Driven, Host};
use repriseapp::formscroll;
use repriseapp::keys::{
    dialog_input, dialog_key, form_input, has_password_field, sheet_dialog_input,
};
use repriseapp::listjob::thread;
use repriseapp::oneshot::{self, MsgBox, NoticeBox};
use repriseapp::{
    App, BTN_LEFT, BTN_RIGHT, Child, Ctx, DropForm, Event, FileDrop, MAIN, PointerInput, Poster,
    Reader, Reply, WinId,
};
use reprisebus::fprint::{Adding, Refusal};
use reprisekit::access::Tree;
use reprisekit::controls::addfinger::{self, AddFinger, Scanned};
use reprisekit::controls::editmenu;
use reprisekit::controls::filedlg::{self, DlgMode, Fields as FileFields, FileDlg};
use reprisekit::controls::fingerprints;
use reprisekit::controls::hosted::Hosted;

use reprisekit::controls::remotepassword;
use reprisekit::controls::shellview::Mode;
use reprisekit::controls::{form, propsheet};
use reprisekit::interface::Interface;
use reprisekit::look::widgets::page;
use reprisekit::raster::Canvas;
use reprisekit::theme::{TextUnits, Theme};
use reprisekit::{kit_tr, tr};

use acct::{Op, User};
use navhost::Pick;
use rdpassword::RdPasswordDialog;
use reprisefs::owners::Others;
use repriselogin::account::AccountRefusal;

const PROPS: WinId = WinId::named("props");
const ADD: WinId = WinId::named("add");
const KEEP_FILES: WinId = WinId::named("keep_files");
const BROWSE: WinId = WinId::named("browse");

const RD_PASSWORD: WinId = WinId::named("rd_password");
const ADD_FINGER: WinId = WinId::named("add_finger");

fn title() -> String {
    tr!("accounts-title")
}

const ROW_PX: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum After {
    Read,
    /// Apply or OK of sheet number `sheet` (see `sheets`), for account `uid`.
    Props {
        close: bool,
        /// A new password is one of the changes.
        password: bool,
        sheet: u64,
        uid: u32,
    },
    Add {
        dialog: u64,
    },
    Remove,
    /// Log Off before a Delete of account `uid`: the Delete question follows once it is done.
    LogOff(u32),
}

type Answer = (Result<(), acct::Failure>, zbus::Result<Vec<User>>);

/// Other people's files in a home, and the folders next to it.
type Around = (Others, Vec<PathBuf>);

#[derive(Debug, PartialEq, Eq)]
enum Ask {
    Remove(u32),
    /// Log the account off first?, before Delete Account? for a logged-on account.
    LogOff(u32),
    ClearFingers,
    /// Make your own account a standard one, with this Apply or OK of the open sheet?
    OwnStandard(propsheet::Event),
    /// Leave the changes in the open sheet for the Properties of this account?
    Properties(u32),
}

struct AccountsApp {
    accounts: acct::Sources,
    users: users::Users,
    props: Option<props::Props>,
    /// How many Properties sheets have opened: the open one's number.
    sheets: u64,
    add: Option<adduser::AddUser>,
    keep_files: Option<keepfiles::KeepFiles>,
    /// How many Add Account dialogs have opened: the open one's number.
    adds: u64,
    browse: Option<FileDlg>,
    browse_host: Host,
    asking: Asks<Ask>,
    error: NoticeBox,
    job: Option<(Receiver<Answer>, After)>,
    /// A read of the open sheet's password mode, and the Apply or OK waiting on it.
    mode_read: Option<(Receiver<zbus::Result<acct::PasswordMode>>, Option<propsheet::Event>)>,
    told: Option<Receiver<acct::Told>>,
    /// An account was added or deleted while a job was out: read the list again after it.
    reread: bool,
    /// The forms theme at the last event, which a worker's answer lays the pictures out with.
    forms: Theme,
    remote: remote::Remote,
    sources: remote::Sources,
    rd_password: Option<RdPasswordDialog>,
    /// Open your Properties on Password once the accounts are read.
    open_yours: bool,
    /// The program is your Properties alone: the list stays hidden and Accounts ends with the
    /// sheet. Dropped, showing the list, when the read finds no account of yours.
    sheet_only: bool,
    /// Ask Delete Account? for this account at the next event: it has logged off.
    remove_next: Option<u32>,
    /// The look around the home of an account to delete, before the question.
    looking: Option<(u32, Receiver<Around>)>,
    fingers: fingers::Fingers,
    finger_sources: fingers::Sources,
    add_finger: Option<AddFinger>,
    /// The window closed while a job was out: Accounts ends once it landed and any error is read.
    closing: bool,
    menu: Option<Popup<Pick>>,
    admin: bool,
}

impl AccountsApp {
    fn new() -> AccountsApp {
        AccountsApp {
            accounts: acct::Sources::default(),
            users: users::Users::new(),
            props: None,
            sheets: 0,
            add: None,
            keep_files: None,
            adds: 0,
            browse: None,
            browse_host: Host::default(),
            asking: Asks::default(),
            error: NoticeBox::default(),
            job: None,
            mode_read: None,
            told: None,
            reread: false,
            forms: Theme::default(),
            remote: remote::Remote::default(),
            sources: remote::Sources::default(),
            rd_password: None,
            open_yours: false,
            sheet_only: false,
            remove_next: None,
            looking: None,
            fingers: fingers::Fingers::default(),
            finger_sources: fingers::Sources::default(),
            add_finger: None,
            closing: false,
            menu: None,
            admin: true,
        }
    }

    /// Whether Accounts ends once its jobs land.
    fn ending(&self) -> bool {
        self.closing || (self.sheet_only && !self.open_yours && self.props.is_none())
    }

    fn working(&self) -> bool {
        self.job.is_some() || self.fingers.add.is_some() || self.fingers.deleting.is_some()
    }

    /// Tests run `job` at once.
    fn spawn<T: Send + 'static>(&self, job: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
        if cfg!(test) {
            let (tx, rx) = channel();
            let _ = tx.send(job());
            return rx;
        }
        thread("accounts-job", Some(&repriseapp::waker()), job)
    }

    /// `wait` comes first.
    fn read_remote(&mut self, wait: Duration) {
        if self.remote.reading.is_some() {
            return;
        }
        let src = self.sources.clone();
        self.remote.reading = Some(self.spawn(move || {
            std::thread::sleep(wait);
            remote::read(&src)
        }));
    }

    fn show_remote(&mut self) {
        if let Some(p) = &mut self.props {
            let facts = self.remote.facts(p.user.you);
            let mut section = facts.as_ref().and_then(remotepassword::section);
            if let (Some(s), Some(found)) = (&mut section, &self.remote.found)
                && p.user.you
                && matches!(found.access, remotepassword::Access::NotInGroup(_))
                && props::may_log_on(&p.user, &found.log_on)
            {
                s.note = Some(props::log_on_unticked());
            }
            p.show_remote(section);
            if let Some(found) = &self.remote.found {
                p.show_log_on(&found.log_on);
            }
        }
    }

    /// A login manager that did not answer is asked again while your own sheet is open. True when
    /// anything changed.
    fn remote_done(&mut self) -> bool {
        let mut changed = false;
        if let Some(found) = self.remote.read_landed() {
            changed = true;
            if found.silent() && self.props.as_ref().is_some_and(|p| p.user.you) {
                self.read_remote(self.sources.retry);
            }
        }
        if let Some((from, ended)) = self.remote.change_landed() {
            changed = true;
            let sender = self.rd_password.take_if(|d| d.generation == from);
            if let remote::Ended::Refused(r) = ended {
                // A failure may be a reply that came too late for a change the daemon made.
                if r == AccountRefusal::Failed {
                    self.remote.reading = None;
                    self.read_remote(Duration::ZERO);
                }
                if let Some(mut d) = sender {
                    d.refused(r);
                    self.rd_password = Some(d);
                }
            }
        }
        if changed {
            self.show_remote();
        }
        changed
    }

    fn open_rd_password(&mut self, action: remotepassword::Action) -> Reply {
        self.remote.opened += 1;
        self.rd_password = Some(RdPasswordDialog::new(action, self.remote.opened));
        Reply::redraw_all()
    }

    fn read_fingers(&mut self) {
        if self.fingers.reading.is_some() {
            return;
        }
        let read = self.finger_sources.read;
        self.fingers.reading = Some(self.spawn(read));
    }

    fn show_fingers(&mut self) {
        if let Some(p) = &mut self.props {
            let facts = self.fingers.facts(p.user.you);
            p.show_fingers(fingerprints::section(&facts));
        }
    }

    /// A finished delete or add reads your fingers again. True when anything changed.
    fn fingers_done(&mut self) -> bool {
        let mut changed = self.fingers.read_landed();
        let mut reread = false;
        if let Some(done) = self.fingers.delete_landed() {
            changed = true;
            reread = true;
            if let Err(r) = done {
                self.fail_over(PROPS, fingers::refusal(r, false));
            }
        }
        if let Some((from, steps, ended)) = self.fingers.add_landed() {
            changed = true;
            // A queued start owns the dialog: the earlier add's last steps are not its own.
            let queued = self.fingers.queued.is_some();
            let dialog = self.add_finger.as_mut().filter(|d| d.generation == from && !queued);
            if let Some(d) = dialog {
                for step in steps {
                    match step {
                        Adding::Started => d.started(),
                        Adding::Status { result, .. } => {
                            d.scanned(Scanned::named(&result).unwrap_or(Scanned::Error))
                        }
                    }
                }
                if let Some(Err(r)) = ended {
                    d.refused(fingers::refusal(r, true));
                }
            }
            reread |= ended.is_some();
            if ended.is_some()
                && let Some((from, finger)) = self.fingers.queued.take()
                && self.add_finger.as_ref().is_some_and(|d| d.generation == from)
            {
                self.start_add(finger);
            }
        }
        if reread {
            // A read under way may predate the change.
            self.fingers.reading = None;
            self.read_fingers();
            self.fingers.read_landed();
        }
        if changed {
            self.show_fingers();
        }
        changed
    }

    fn fingers_action(&mut self, a: fingerprints::Action) -> Reply {
        match a {
            fingerprints::Action::Add => {
                let added = self.props.as_ref().map(|p| p.fingers().to_vec());
                let (scan, stages) = self.fingers.scan();
                self.fingers.opened += 1;
                let from = self.fingers.opened;
                self.add_finger =
                    Some(AddFinger::new(added.unwrap_or_default(), scan, stages, from));
            }
            fingerprints::Action::Delete(f) => self.delete_fingers(Some(f)),
            fingerprints::Action::DeleteAll => {
                let b = MsgBox::ask(
                    tr!("accounts-delete-fingerprints-title"),
                    tr!("accounts-delete-fingerprints-text"),
                    Some(repriseapp::box_icon(repriseapp::QUESTION_ICON)),
                )
                .buttons(vec![tr!("accounts-delete-all"), kit_tr!("cancel")], 1);
                self.asking.ask_over(PROPS, b, Ask::ClearFingers);
            }
        }
        Reply::redraw_all()
    }

    /// Every finger with `None`.
    fn delete_fingers(&mut self, finger: Option<fingerprints::Finger>) {
        if self.fingers.deleting.is_some() || self.fingers.add.is_some() {
            return;
        }
        let delete = self.finger_sources.delete;
        self.fingers.deleting = Some(self.spawn(move || delete(finger.map(|f| f.key()))));
        self.show_fingers();
    }

    fn add_finger_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.add_finger.as_mut() else {
            return Reply::none();
        };
        let e = dialog_input(&mut d.form, &ev, ctx);
        match d.event(e) {
            addfinger::Outcome::None => Reply::none(),
            addfinger::Outcome::Redraw => Reply::redraw(),
            addfinger::Outcome::Start(f) => {
                self.start_add(f);
                Reply::redraw_all()
            }
            addfinger::Outcome::Stop | addfinger::Outcome::Close => {
                self.close_add_finger();
                Reply::redraw_all()
            }
        }
    }

    /// Stops its add if one runs: the add's end still lands and reads the fingers again.
    fn close_add_finger(&mut self) {
        self.add_finger = None;
        self.fingers.queued = None;
        if let Some(a) = &self.fingers.add {
            a.stop.stop();
        }
    }

    fn start_add(&mut self, finger: fingerprints::Finger) {
        let Some(from) = self.add_finger.as_ref().map(|d| d.generation) else {
            return;
        };
        if self.fingers.deleting.is_some() {
            if let Some(d) = &mut self.add_finger {
                d.refused(fingers::refusal(Refusal::InUse, true));
            }
            return;
        }
        if self.fingers.add.is_some() {
            self.fingers.queued = Some((from, finger));
            return;
        }
        let (poster, rx) = Poster::channel(repriseapp::waker());
        let (stop, stopped) = reprisebus::fprint::Stop::new();
        let add = self.finger_sources.add;
        std::thread::spawn(move || {
            let ended = add(finger.key(), stopped, &mut |a| poster.post(fingers::Msg::Step(a)));
            poster.post(fingers::Msg::Ended(ended));
        });
        self.fingers.add = Some(fingers::Add { from, rx, stop });
        self.show_fingers();
    }

    fn rd_password_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.rd_password.as_mut() else {
            return Reply::none();
        };
        let e = dialog_input(&mut d.form, &ev, ctx);
        let out = d.event(e);
        self.rd_password_outcome(out)
    }

    /// A Cancel drops the dialog and its fields; a request under way still lands.
    fn rd_password_outcome(&mut self, out: rdpassword::Outcome) -> Reply {
        match out {
            rdpassword::Outcome::None => Reply::none(),
            rdpassword::Outcome::Redraw => Reply::redraw(),
            rdpassword::Outcome::Cancel => {
                self.rd_password = None;
                Reply::redraw_all()
            }
            rdpassword::Outcome::Send(req) => {
                let Some(d) = &self.rd_password else {
                    return Reply::none();
                };
                let (action, from) = (d.action, d.generation);
                let path = self.sources.socket.clone();
                let rx = self.spawn(move || remote::ask(&path, &req, remote::TIMEOUT));
                self.remote.change = Some(remote::Change { action, from, rx });
                self.show_remote();
                Reply::redraw_all()
            }
        }
    }

    /// No `ops` is a plain read. A second job at a time is dropped with its saved pictures.
    fn run(&mut self, ops: Vec<Op>, after: After) -> bool {
        if self.job.is_some() {
            acct::remove_pictures(&ops);
            return false;
        }
        let src = self.accounts;
        self.users.set_status(ops.iter().find_map(|op| match op {
            Op::Delete { .. } => Some(tr!("accounts-deleting")),
            _ => None,
        }));
        let rx = self.spawn(move || {
            let done = if ops.is_empty() { Ok(()) } else { (src.apply)(&ops) };
            let mut read = (src.read)();
            if let (Ok(()), Ok(rows)) = (&done, &mut read) {
                for u in rows {
                    u.expired = acct::switches_off(&ops, u);
                }
            }
            (done, read)
        });
        self.job = Some((rx, after));
        self.set_busy(true);
        true
    }

    /// Cancel in the window whose change, `mine`, is under way: left up, its password prompt would
    /// be behind the main window.
    fn cancelled(&self, mine: impl Fn(After) -> bool) {
        if self.job.as_ref().is_some_and(|(_, after)| mine(*after)) {
            (self.accounts.withdraw)();
        }
    }

    fn set_busy(&mut self, busy: bool) {
        self.users.set_busy(busy);
        let held = matches!(self.mode_read, Some((_, Some(_))));
        if let Some(p) = &mut self.props {
            p.set_busy(busy || held);
        }
        if let Some(d) = &mut self.add {
            d.set_busy(busy);
        }
    }

    fn fail(&mut self, text: String) {
        let icon = Some(repriseapp::box_icon(repriseapp::ERROR_ICON));
        self.error.show(&title(), text, icon);
    }

    /// The box covers and leaves with `win` while that is open, else it covers the main window.
    fn fail_over(&mut self, win: WinId, text: String) {
        let open = match win {
            PROPS => self.props.is_some(),
            ADD => self.add.is_some(),
            _ => false,
        };
        match open {
            true => {
                let icon = Some(repriseapp::box_icon(repriseapp::ERROR_ICON));
                self.error.show_over(win, &title(), text, icon);
            }
            false => self.fail(text),
        }
    }

    fn user(&self, uid: u32) -> Option<&User> {
        self.users.rows.iter().find(|u| u.uid == uid)
    }

    fn last_admin(&self, uid: u32) -> bool {
        let admins: Vec<u32> =
            self.users.rows.iter().filter(|u| u.admin && !u.off).map(|u| u.uid).collect();
        admins == [uid]
    }

    fn wake(&mut self) -> Reply {
        let remote = self.remote_done();
        let fingers = self.fingers_done();
        // The job's read may be older than a mode read that lands with it: the mode read goes last.
        let accounts = self.accounts_done();
        let moved = self.told();
        let mode = self.mode_done();
        if accounts || remote || fingers || moved || mode {
            Reply::redraw_all()
        } else {
            Reply::none()
        }
    }

    /// Holds `then` (an Apply or OK) until the read is in. A read already out is dropped.
    fn read_mode(&mut self, then: Option<propsheet::Event>) {
        let Some(p) = &self.props else {
            return;
        };
        let (read, path, you) = (self.accounts.password_mode, p.user.path.clone(), p.user.you);
        let rx = self.spawn(move || read(&path, you));
        let held = then.is_some();
        self.mode_read = Some((rx, then));
        if held {
            self.set_busy(self.job.is_some());
        }
    }

    /// Reads the open sheet's password mode again, keeping an Apply or OK that waits, or the
    /// accounts, after the job that is out. True when either read started.
    fn told(&mut self) -> bool {
        let Some(rx) = &self.told else {
            return false;
        };
        let mut moved = Vec::new();
        for t in rx.try_iter() {
            match t {
                acct::Told::Mode(path) => moved.push(path),
                acct::Told::Accounts => self.reread = true,
            }
        }
        let reread = self.reread && self.job.is_none();
        if reread {
            self.reread = false;
            self.run(Vec::new(), After::Read);
        }
        let ours = self.props.as_ref().is_some_and(|p| moved.contains(&p.user.path));
        if ours {
            let then = self.mode_read.take().and_then(|(_, then)| then);
            self.read_mode(then);
        }
        ours || reread
    }

    /// Decides the Apply or OK it held. A failed read leaves the mode the sheet had.
    fn mode_done(&mut self) -> bool {
        let read = match &self.mode_read {
            Some((rx, _)) => match rx.try_recv() {
                Ok(read) => read,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Err(zbus::Error::Failure("no answer".into())),
            },
            None => return false,
        };
        let then = self.mode_read.take().and_then(|(_, then)| then);
        if then.is_some() {
            self.set_busy(self.job.is_some());
        }
        let Some(p) = &mut self.props else {
            return true;
        };
        match read {
            Ok(mode) => p.set_password_mode(mode),
            Err(e) => log::warn!("reading the account's password mode: {e}"),
        }
        if let Some(ev) = then {
            let out = p.event(ev, picture::save);
            self.submitted(out);
        }
        true
    }

    /// The accounts job came back: show the accounts and what it did. True when it had.
    fn accounts_done(&mut self) -> bool {
        let Some((rx, after)) = &self.job else {
            return false;
        };
        let (done, read) = match rx.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                (Err(acct::Failure::Dismissed), Err(zbus::Error::Failure("no answer".into())))
            }
        };
        let after = *after;
        self.job = None;
        self.users.set_status(None);
        self.set_busy(false);
        match read {
            Ok(mut rows) => {
                for u in &mut rows {
                    let known = self.user(u.uid).is_some_and(|was| was.expired);
                    u.expired = u.off && (u.expired || known);
                }
                let pictures = self.row_pictures(&rows);
                self.users.refresh(rows, pictures);
                let rows = &self.users.rows;
                let over = self.asking.withdraw(|a| match a {
                    Ask::LogOff(uid) => !rows.iter().any(|u| u.uid == *uid && u.online),
                    Ask::Remove(uid) | Ask::Properties(uid) => !rows.iter().any(|u| u.uid == *uid),
                    Ask::ClearFingers | Ask::OwnStandard(_) => false,
                });
                self.remove_next = over.into_iter().find_map(|a| match a {
                    Ask::LogOff(uid) => Some(uid),
                    _ => None,
                });
                self.keep_files.take_if(|d| !d.lists(rows));
            }
            Err(e) => {
                log::error!("AccountsService does not answer: {e}");
                // An open sheet would close with what is typed in it.
                if after == After::Read && !self.users.rows.is_empty() {
                    return true;
                }
                self.users.fail(match reprisebus::error::not_installed(&e) {
                    true => tr!("accounts-unreadable"),
                    false => tr!("accounts-unread"),
                });
            }
        }
        let mine = |sheet| matches!(after, After::Props { sheet: s, .. } if s == sheet);
        let ours = mine(self.sheets) && self.props.is_some();
        // Being let log on remotely, or no more, decides the Password page's section.
        let mut reread_remote = ours && done.is_ok();
        if let Some(p) = &self.props {
            let uid = p.user.uid;
            let last = self.last_admin(uid);
            match self.user(uid).cloned() {
                None => self.close_props(),
                Some(u) => {
                    let p = self.props.as_mut().expect("checked above");
                    p.set_last_admin(last);
                    p.set_password_mode(u.password_mode);
                    let mut off = Some((u.off, u.expired));
                    if let After::Props { close, password, .. } = after
                        && ours
                    {
                        if done.is_ok() {
                            off = None;
                            p.applied(u);
                            if close {
                                self.close_props();
                            } else if password {
                                let icon = Some(repriseapp::box_icon(repriseapp::INFO_ICON));
                                let text = tr!("account-password-set");
                                self.error.inform_over(PROPS, &title(), text, icon);
                            }
                        } else {
                            if let Err(acct::Failure::Partly { picture, expired, .. }) = done {
                                reread_remote = p.user.remote != u.remote;
                                p.partly_applied(u, picture, expired);
                            }
                            p.unapplied();
                        }
                    }
                    if let (Some((off, expired)), Some(p)) = (off, &mut self.props) {
                        p.set_off(off, expired);
                    }
                }
            }
        }
        if reread_remote && self.props.is_some() {
            self.remote.reading = None;
            self.read_remote(Duration::ZERO);
        }
        if let (After::LogOff(uid), Ok(())) = (after, &done) {
            self.remove_next = Some(uid);
        }
        let added = after == After::Add { dialog: self.adds } && self.add.is_some();
        if added && done.is_ok() {
            self.close_add();
        }
        let taken = self.add.is_some().then(|| self.taken());
        if let (Some(d), Some(taken)) = (&mut self.add, taken) {
            d.set_taken(taken);
        }
        if let Some(why) = done.err().and_then(acct::Failure::text) {
            // An Apply from a sheet closed since says whose account it was for.
            let whose = match after {
                After::Props { uid, .. } if !ours => self.user(uid).map(User::named),
                _ => None,
            };
            match (whose, after) {
                (Some(name), _) => {
                    self.fail(tr!("accounts-account-failed", name = name, why = why))
                }
                (None, After::Props { .. }) if ours => self.fail_over(PROPS, why),
                (None, After::Add { .. }) if added => self.fail_over(ADD, why),
                (None, _) => self.fail(why),
            }
        }
        if std::mem::take(&mut self.open_yours) {
            match self.users.rows.iter().find(|u| u.you).map(|u| u.uid) {
                Some(uid) => {
                    self.open_props(uid);
                    if let Some(p) = &mut self.props {
                        p.sheet.tabs.open = props::TAB_PASSWORD;
                    }
                }
                None => self.sheet_only = false,
            }
        }
        true
    }

    fn row_pictures(&self, rows: &[User]) -> Vec<Canvas> {
        let px = self.forms.text.px(ROW_PX);
        rows.iter().map(|u| picture::of_user(u, self.interface(), px)).collect()
    }

    fn interface(&self) -> Interface {
        reprisekit::interfaces::interface_of(&self.forms)
    }

    /// For a new text size or interface.
    fn regrow(&mut self) {
        self.users.pictures = self.row_pictures(&self.users.rows);
        let interface = self.interface();
        if let Some(p) = &mut self.props {
            p.regrow(self.forms.text, |u, px| picture::of_user(u, interface, px));
        }
    }

    fn open_props(&mut self, uid: u32) {
        if self.props.as_ref().is_some_and(|p| p.user.uid == uid) {
            return;
        }
        if let Some(p) = self.props.as_ref().filter(|p| p.dirty()) {
            let b = MsgBox::discard_changes(title(), &p.user.named());
            return self.asking.ask(b, Ask::Properties(uid));
        }
        let Some(u) = self.user(uid).cloned() else {
            return;
        };
        let px = self.forms.text.px(props::PREVIEW_PX);
        let (face, stock) = picture::own(&u, self.interface(), px);
        let last = self.last_admin(uid);
        self.sheets += 1;
        let mut p = props::Props::new(u, face, last, self.forms.text);
        p.pick_stock(stock);
        p.set_busy(self.job.is_some());
        p.shield_apply(self.admin);
        self.props = Some(p);
        self.read_mode(None);
        self.show_remote();
        self.read_remote(Duration::ZERO);
        self.show_fingers();
        if self.user(uid).is_some_and(|u| u.you) {
            self.read_fingers();
        }
    }

    /// A session still open (a lingering account's) is told, not offered Log Off again.
    fn remove_after_log_off(&mut self, uid: u32) {
        if let Some(u) = self.user(uid).filter(|u| u.online) {
            let why = acct::logged_on_text(u);
            return self.fail(why);
        }
        self.ask_remove(uid);
    }

    fn ask_remove(&mut self, uid: u32) {
        let Some(u) = self.user(uid).filter(|u| !u.you) else {
            return;
        };
        if u.online {
            let on = if u.logged_on { "yes" } else { "no" };
            let b = MsgBox::warn(
                tr!("accounts-delete-title"),
                tr!("accounts-log-off-first", name = u.named(), on = on),
                Some(repriseapp::box_icon(repriseapp::WARNING_ICON)),
            )
            .buttons(vec![tr!("accounts-log-off"), kit_tr!("cancel")], 1)
            .shielded(!self.admin);
            return self.asking.ask(b, Ask::LogOff(uid));
        }
        let (acct::Sources { others, beside, .. }, home) = (self.accounts, PathBuf::from(&u.home));
        let look = move || (others(std::slice::from_ref(&home), uid), beside(&home, uid));
        self.looking = Some((uid, self.spawn(look)));
        self.looked();
    }

    /// The look for a Delete question came back: ask it. True when it had.
    fn looked(&mut self) -> bool {
        let Some((uid, rx)) = &self.looking else {
            return false;
        };
        let (uid, (others, beside)) = match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            read => (*uid, read.unwrap_or_default()),
        };
        self.looking = None;
        let Some(u) = self.user(uid) else {
            return false;
        };
        let mut text = tr!("accounts-delete-text", name = u.named(), home = u.home.as_str());
        if let Some(more) = others_text(&others) {
            text.push('\n');
            text.push_str(&more);
        }
        if !beside.is_empty() {
            let folders: Vec<_> = beside.iter().map(|p| p.to_string_lossy()).collect();
            text.push('\n');
            text.push_str(&tr!(
                "accounts-delete-beside",
                folders = folders.join(", "),
                count = beside.len(),
                uid = uid.to_string()
            ));
        }
        let buttons =
            vec![tr!("accounts-delete-files"), tr!("accounts-keep-files"), kit_tr!("cancel")];
        let icon = Some(repriseapp::box_icon(repriseapp::QUESTION_ICON));
        // It comes by itself, maybe where a click for Log Off is on its way.
        let mut b =
            MsgBox::ask(tr!("accounts-delete-title"), text, icon).buttons(buttons, 2).armed();
        b.fields.shield = [!self.admin, !self.admin, false];
        self.asking.ask(b, Ask::Remove(uid));
        true
    }

    fn close_props(&mut self) {
        self.props = None;
        self.mode_read = None;
        self.browse = None;
        self.rd_password = None;
        self.close_add_finger();
        self.asking.withdraw(|a| {
            matches!(a, Ask::ClearFingers | Ask::OwnStandard(_) | Ask::Properties(_))
        });
        self.error.withdraw(|w| w == PROPS);
    }

    /// passwd does not list an account that another service keeps.
    fn taken(&self) -> Vec<String> {
        let mut taken = (self.accounts.names)();
        taken.extend(self.users.rows.iter().map(|u| u.login.clone()));
        taken
    }

    fn open_add(&mut self) -> Reply {
        if self.add.is_none() {
            let mut d = adduser::AddUser::new(self.taken());
            d.set_busy(self.job.is_some());
            d.shield_create(self.admin);
            self.add = Some(d);
            self.adds += 1;
        }
        Reply::redraw_all()
    }

    fn create(&mut self, op: Op) -> Reply {
        self.run(vec![op], After::Add { dialog: self.adds });
        Reply::redraw_all()
    }

    fn close_add(&mut self) {
        self.add = None;
        self.error.withdraw(|w| w == ADD);
    }

    fn main_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        self.users.fit(ctx.size, ctx.forms().text);
        match ctxmenu::event(&mut self.menu, &ev, ctx) {
            Menu::Passed => {}
            Menu::Taken(reply) => return *reply,
            Menu::Closed => {
                self.users.nav.menu_closed();
                return Reply::redraw();
            }
            Menu::Chosen(Pick::Go(argv)) => {
                self.users.nav.menu_closed();
                return navhost::spawn(Some(argv));
            }
            Menu::Chosen(Pick::Account(out)) => return self.outcome(out),
        }
        let (row, nav_lit) = self.nav_event(&ev, ctx);
        if let Some(r) = row {
            return r;
        }
        let cm = ctx.theme.controls();
        let list_r = self.users.list_rect();
        let lit = {
            let list = &mut self.users.list;
            let changed = match &ev {
                Event::Pointer(PointerInput::Motion { x, y }) => list.hover(list_r, *x, *y, &cm),
                Event::Pointer(PointerInput::Leave) => list.leave(),
                Event::Pointer(PointerInput::Release { button: BTN_LEFT, .. }) => list.release(),
                _ => false,
            };
            changed && ctx.styled()
        };
        let out = match ev {
            Event::CloseRequest => users::Outcome::Close,
            Event::Pointer(PointerInput::Press { x, y, button: BTN_LEFT, time, .. })
                if list_r.contains(x, y) =>
            {
                let at = ctx.theme.metrics.click(x, y, time);
                self.users.list_press(at, &cm)
            }
            Event::Pointer(PointerInput::Motion { y, .. })
                if self.users.list.drag(list_r, y, &cm) =>
            {
                users::Outcome::Redraw
            }
            Event::Tick if self.users.list.tick(Instant::now(), list_r, cm.text) => {
                users::Outcome::Redraw
            }
            Event::Pointer(PointerInput::Scroll { rows, .. }) => {
                if self.users.list.scroll(rows, list_r, cm.text) {
                    users::Outcome::Redraw
                } else {
                    users::Outcome::None
                }
            }
            Event::Pointer(PointerInput::Press { x, y, button: BTN_RIGHT, .. })
                if list_r.contains(x, y) =>
            {
                return match self.users.list_pick(x, y, &cm) {
                    true => self.open_row_menu((x, y), ctx, false),
                    false => Reply::none(),
                };
            }
            Event::Key(ref k) if self.users.list_focus && k.is_delete() => self.users.delete_key(),
            Event::Key(ref k) if self.users.list_focus && editmenu::opens(k.sym, k.mods.shift) => {
                let at = self.users.list.menu_anchor(list_r, &cm);
                return self.open_row_menu(at, ctx, true);
            }
            ev => {
                let from_list = match &ev {
                    Event::Key(k) => match dialog_key(k) {
                        Some(form::Key::Tab { back }) => {
                            self.users.tab(back);
                            Some(users::Outcome::Redraw)
                        }
                        Some(key) if self.users.list_focus => self.users.list_key(&key, &cm),
                        _ => None,
                    },
                    Event::Pointer(PointerInput::Press { .. }) => {
                        self.users.list_focus = false;
                        None
                    }
                    _ => None,
                };
                match from_list {
                    Some(out) => out,
                    None => match form_input(&mut self.users.form, &ev, ctx) {
                        Some(e) => self.users.event(e),
                        None => users::Outcome::None,
                    },
                }
            }
        };
        let mut reply = self.outcome(out);
        reply.redraw |= lit || nav_lit;
        reply.tick |= self.users.list.bar.ticking();
        reply
    }

    fn open_row_menu(&mut self, (x, y): (i32, i32), ctx: &Ctx, by_keyboard: bool) -> Reply {
        self.menu = Popup::open(self.users.row_menu(), x, y, ctx, by_keyboard);
        Reply::redraw()
    }

    fn outcome(&mut self, out: users::Outcome) -> Reply {
        match out {
            users::Outcome::None => Reply::none(),
            users::Outcome::Redraw => Reply::redraw(),
            users::Outcome::Close if self.working() => {
                self.closing = true;
                self.close_props();
                self.close_add();
                Reply::redraw_all()
            }
            users::Outcome::Close => Reply::quit(),
            users::Outcome::Add => self.open_add(),
            users::Outcome::Remove(uid) => {
                self.ask_remove(uid);
                Reply::redraw_all()
            }
            users::Outcome::Properties(uid) => {
                self.open_props(uid);
                Reply::redraw_all()
            }
        }
    }

    fn props_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(p) = self.props.as_mut() else {
            return Reply::none();
        };
        let e = sheet_dialog_input(&mut p.sheet, &ev, ctx);
        self.sheet_event(e, ctx)
    }

    fn sheet_event(&mut self, e: propsheet::Event, ctx: &mut Ctx) -> Reply {
        let Some(p) = self.props.as_mut() else {
            return Reply::none();
        };
        if p.gives_up_admin(&e) {
            let b = MsgBox::warn(
                tr!("accounts-own-standard-title"),
                tr!("accounts-own-standard-text"),
                Some(repriseapp::box_icon(repriseapp::WARNING_ICON)),
            )
            .buttons(vec![tr!("accounts-own-standard"), kit_tr!("cancel")], 1);
            self.asking.ask_over(PROPS, b, Ask::OwnStandard(e));
            return Reply::redraw_all();
        }
        if p.applies_password(&e) {
            self.read_mode(Some(e));
            return Reply::redraw();
        }
        let out = p.event(e, picture::save);
        self.props_outcome(out, ctx)
    }

    fn props_outcome(&mut self, out: props::Outcome, ctx: &mut Ctx) -> Reply {
        match out {
            props::Outcome::Browse => self.open_browse(ctx.forms().text),
            props::Outcome::RemotePassword(action) => self.open_rd_password(action),
            props::Outcome::Fingers(a) => self.fingers_action(a),
            out => self.submitted(out),
        }
    }

    fn submitted(&mut self, out: props::Outcome) -> Reply {
        let Some(p) = self.props.as_ref() else {
            return Reply::none();
        };
        let (sheet, uid) = (self.sheets, p.user.uid);
        let close = matches!(out, props::Outcome::ApplyAndClose(_));
        match out {
            props::Outcome::None
            | props::Outcome::Browse
            | props::Outcome::RemotePassword(_)
            | props::Outcome::Fingers(_) => Reply::none(),
            props::Outcome::Redraw => Reply::redraw(),
            props::Outcome::Apply(ops) | props::Outcome::ApplyAndClose(ops) => {
                let password = ops.iter().any(Op::sets_password);
                if !self.run(ops, After::Props { close, password, sheet, uid })
                    && let Some(p) = &mut self.props
                {
                    p.unapplied();
                }
                Reply::redraw_all()
            }
            props::Outcome::Refuse(why) => {
                self.fail_over(PROPS, why);
                Reply::redraw_all()
            }
            props::Outcome::Close => {
                self.cancelled(
                    |after| matches!(after, After::Props { sheet: s, .. } if s == sheet),
                );
                self.close_props();
                Reply::redraw_all()
            }
        }
    }

    fn add_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.add.as_mut() else {
            return Reply::none();
        };
        formscroll::follow(&mut d.fit, &mut d.form, ctx);
        if let Some(r) = formscroll::bar_input(&mut d.fit, &mut d.form, &ev) {
            return r;
        }
        let before = formscroll::focus(&d.form);
        let e = dialog_input(&mut d.form, &ev, ctx);
        let reply = match d.event(e) {
            adduser::Outcome::None => Reply::none(),
            adduser::Outcome::Redraw => Reply::redraw(),
            out => return self.add_outcome(out),
        };
        formscroll::after_input(&mut d.fit, &mut d.form, &ev, before, reply)
    }

    fn add_outcome(&mut self, out: adduser::Outcome) -> Reply {
        match out {
            adduser::Outcome::None => Reply::none(),
            adduser::Outcome::Redraw => Reply::redraw(),
            adduser::Outcome::Create(op) => self.create(op),
            adduser::Outcome::Cancel => {
                let dialog = self.adds;
                self.cancelled(|after| after == After::Add { dialog });
                self.close_add();
                Reply::redraw_all()
            }
        }
    }

    fn question_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        let (ask, button) = match self.asking.event(win, &ev, &ctx.text, &self.forms) {
            asks::Answer::None => return Reply::none(),
            asks::Answer::Redraw => return Reply::redraw(),
            asks::Answer::Closed(ask, button) => (ask, button),
        };
        self.answered(ask, button);
        Reply::redraw_all()
    }

    fn delete(&mut self, op: Op) {
        if !self.run(vec![op], After::Remove) {
            self.fail(tr!("accounts-busy"));
        }
    }

    fn keep_files_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.keep_files.as_mut() else {
            return Reply::none();
        };
        let out = match ev {
            Event::Pointer(PointerInput::Press { x, y, button: BTN_LEFT, time, .. }) => {
                let px = d.form.units().px(ctx.base_px());
                let hit = d.form.hit(x, y, &ctx.text, px);
                d.press(hit, ctx.theme.metrics.click(x, y, time))
            }
            ev => {
                let e = dialog_input(&mut d.form, &ev, ctx);
                d.event(e)
            }
        };
        match out {
            keepfiles::Outcome::None => return Reply::none(),
            keepfiles::Outcome::Redraw => return Reply::redraw(),
            keepfiles::Outcome::Cancel => self.keep_files = None,
            keepfiles::Outcome::Delete(op) => {
                self.keep_files = None;
                self.delete(op);
            }
        }
        Reply::redraw_all()
    }

    /// `button` is None when dismissed.
    fn answered(&mut self, ask: Ask, button: Option<usize>) {
        match (ask, button) {
            (Ask::Remove(uid), Some(0)) => {
                let files = acct::Files::Remove;
                self.delete(Op::Delete { uid, files });
            }
            (Ask::Remove(uid), Some(1)) => {
                if let Some(gone) = self.user(uid) {
                    let mut d = keepfiles::KeepFiles::new(gone, &self.users.rows);
                    d.shield(self.admin);
                    self.keep_files = Some(d);
                }
            }
            (Ask::LogOff(uid), Some(0)) => {
                if !self.run(vec![Op::LogOff { uid }], After::LogOff(uid)) {
                    self.fail(tr!("accounts-busy"));
                }
            }
            (Ask::ClearFingers, Some(0)) => self.delete_fingers(None),
            (Ask::OwnStandard(e), Some(0)) => self.read_mode(Some(e)),
            (Ask::Properties(uid), Some(0)) => {
                self.close_props();
                self.open_props(uid);
            }
            _ => {}
        }
    }

    fn open_browse(&mut self, u: TextUnits) -> Reply {
        let fields = FileFields {
            title: tr!("accounts-browse-title"),
            accept_label: reprisekit::kit_tr!("open"),
            mode: DlgMode::Open,
            filters: vec![kit_tr!("filter-pictures"), kit_tr!("filter-all-files")],
        };
        self.browse_host.first_view = Some(Mode::Thumbnails);
        self.browse = Some(self.browse_host.open_last(
            || reprisefs::places::dialog_start("PICTURES", "Pictures"),
            fields,
            u,
        ));
        Reply::redraw_all()
    }

    fn browse_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(d) = &mut self.browse else {
            return Reply::none();
        };
        let path = match self.browse_host.drive(d, &ev, ctx) {
            Driven::Reply(r) => return *r,
            Driven::Cancelled => None,
            Driven::Picked(path) => Some(path),
        };
        if let Some(path) = path {
            self.picture_picked(&path);
        }
        self.browse = None;
        Reply::redraw_all()
    }

    fn picture_picked(&mut self, path: &Path) {
        match picture::load_file(path) {
            Some(c) => {
                if let Some(p) = &mut self.props {
                    p.browsed(c);
                }
            }
            None => {
                self.fail_over(PROPS, welcome::not_a_picture(path));
            }
        }
    }
}

impl App for AccountsApp {
    fn title(&self) -> String {
        title()
    }

    fn app_id(&self) -> String {
        "reprise.accounts".into()
    }

    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        let pane = page::inks(&ctx.theme.paint()).is_some();
        let client = if pane { users::PANE_CLIENT } else { users::CLIENT };
        let (w, h) = ctx.form_units().size(client);
        (w, h + if pane { navhost::row_height(&ctx.theme) } else { 0 })
    }

    fn children(&self, ctx: &Ctx) -> Vec<Child> {
        let (u, mut out) = (ctx.form_units(), Vec::new());
        if let Some(p) = &self.props {
            out.push(Child::sheet(PROPS, p.window_title(), u.size(p.sheet.size)));
        }
        if self.add.is_some() {
            out.push(Child::sheet(ADD, tr!("accounts-add-title"), u.size(adduser::CLIENT)));
        }
        if self.keep_files.is_some() {
            let size = u.size(keepfiles::CLIENT);
            out.push(Child::modal(KEEP_FILES, tr!("keep-files-title"), size));
        }
        if let Some(d) = &self.rd_password {
            out.push(Child::modal(RD_PASSWORD, d.title(), u.size(d.client())));
        }
        if let Some(d) = &self.add_finger {
            out.push(Child::modal(ADD_FINGER, addfinger::title(), u.size(d.client())));
        }
        if self.browse.is_some() {
            out.push(Child::resizable(
                BROWSE,
                tr!("accounts-browse-title"),
                self.browse.as_ref().map_or(filedlg::CLIENT, |d| d.client()),
            ));
        }
        out.extend(self.asking.child(ctx));
        out.extend(self.error.child(ctx));
        out
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        let (told, rx) = Poster::channel(waker);
        acct::follow(told);
        self.told = Some(rx);
        self.run(Vec::new(), After::Read);
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let was = std::mem::replace(&mut self.forms, ctx.forms());
        if self.forms.text != was.text
            || reprisekit::interfaces::interface_of(&was) != self.interface()
        {
            self.regrow();
        }
        self.users.restyle(page::inks(&self.forms.paint()).is_some());
        self.sync_row(ctx);
        let mut reply = self.dispatch(win, ev, ctx);
        reply.quit |= self.ending() && !self.working() && !self.error.is_shown();
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        let caps_lock = repriseapp::caps_lock();
        match win {
            PROPS => {
                if let Some(p) = &mut self.props {
                    p.show_caps_lock(caps_lock);
                    oneshot::draw_sheet(c, &p.sheet, ctx);
                }
            }
            ADD => {
                if let Some(d) = &mut self.add {
                    d.show_caps_lock(caps_lock);
                    formscroll::follow(&mut d.fit, &mut d.form, ctx);
                    oneshot::draw_form(c, &d.form, ctx);
                    d.fit.draw(c, &forms.paint(), &d.form);
                }
            }
            RD_PASSWORD | KEEP_FILES | ADD_FINGER => {
                if let Some(d) = &mut self.rd_password {
                    d.show_caps_lock(caps_lock);
                }
                repriseapp::draw_form_of(self, win, c, ctx);
            }
            w if self.asking.owns(w) => self.asking.draw(c, &forms, &ctx.text),
            w if self.error.owns(w) => self.error.draw(c, &forms, &ctx.text),
            _ => {
                self.users.fit(ctx.size, ctx.forms().text);
                self.users.draw(c, ctx);
            }
        }
    }
}

impl repriseapp::Extended for AccountsApp {
    fn follow_scale(&mut self, win: WinId, _scale: i32, ctx: &mut Ctx) {
        if win == repriseapp::MAIN {
            self.follow_row_icon(ctx);
        }
    }

    fn fixed(&self) -> bool {
        true
    }

    /// The nav row names the window, so its caption shows neither the icon nor the title.
    fn bare_caption(&self, win: WinId, theme: &Theme) -> bool {
        let pane = page::inks(&theme.paint()).is_some();
        win == MAIN && pane && navhost::glass(theme)
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win == MAIN && self.menu.is_some() {
            return Some(Box::new(&mut self.menu));
        }
        repriseapp::reader_popup(self, win, ctx)
    }

    fn hidden(&self) -> bool {
        self.closing || self.sheet_only
    }

    fn takes_password(&self, win: WinId) -> bool {
        match win {
            PROPS => (self.props.as_ref())
                .is_some_and(|p| !p.busy() && has_password_field(p.sheet.open())),
            ADD => self.add.as_ref().is_some_and(|d| !d.busy()),
            RD_PASSWORD => self.rd_password.is_some(),
            _ => false,
        }
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        if self.error.owns(win) {
            return self.error.parent(win);
        }
        if self.asking.owns(win) {
            return self.asking.parent(win);
        }
        let from_sheet = matches!(win, RD_PASSWORD | ADD_FINGER | BROWSE);
        Some(match from_sheet && self.props.is_some() {
            true => PROPS,
            false => MAIN,
        })
    }

    fn min_size(&self, win: WinId, _ctx: &Ctx) -> Option<(i32, i32)> {
        match &self.browse {
            Some(d) if win == BROWSE => Some(d.min_client()),
            _ => None,
        }
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        let px = forms.fonts.size_px;
        match win {
            PROPS => {
                if let Some(p) = &self.props {
                    oneshot::access_sheet(&p.sheet, tree, &ctx.text, px);
                }
            }
            ADD => {
                if let Some(d) = &mut self.add {
                    formscroll::follow(&mut d.fit, &mut d.form, ctx);
                    let root = reprisekit::access::ROOT;
                    if let Some(f) = d.fit.access(&d.form, tree, root, &ctx.text, px) {
                        tree.set_focus(f);
                    }
                }
            }
            KEEP_FILES | RD_PASSWORD | ADD_FINGER => {
                repriseapp::access_form_of(self, win, tree, ctx)
            }
            w if self.asking.owns(w) => self.asking.access(tree, &ctx.text, &forms),
            w if self.error.owns(w) => self.error.access(tree, &ctx.text, &forms),
            _ => {
                self.users.access(tree, ctx);
                if let Some(m) = &self.menu {
                    let menu = m.access(tree, reprisekit::access::ROOT);
                    tree.set_focus(menu);
                }
            }
        }
    }

    fn reader(&mut self, win: WinId, act: Reader, ctx: &Ctx) -> bool {
        if let (repriseapp::MAIN, Reader::Reveal { at: (x, y), row, .. }) = (win, act) {
            let list = self.users.list_rect();
            return list.contains(x, y) && self.users.list.reveal(row, list, &ctx.theme.controls());
        }
        match (win, self.add.as_mut()) {
            (ADD, Some(d)) => formscroll::reader(Some(&mut d.fit), &mut d.form, act, ctx),
            _ => repriseapp::reader_forms(self, win, act, ctx),
        }
    }

    fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        let form = match win {
            PROPS => self.props.as_mut()?.sheet.open_mut(),
            ADD => &mut self.add.as_mut()?.form,
            KEEP_FILES => &mut self.keep_files.as_mut()?.form,
            RD_PASSWORD => &mut self.rd_password.as_mut()?.form,
            ADD_FINGER => &mut self.add_finger.as_mut()?.form,
            _ => return None,
        };
        Some(DropForm { form, px: None })
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        (win == BROWSE)
            .then_some(FileDrop { dlg: self.browse.as_mut()?, host: &mut self.browse_host })
    }
}

impl AccountsApp {
    fn dispatch(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if matches!(ev, Event::Wake) {
            let woke = self.wake();
            if let Some(uid) = self.remove_next.take() {
                self.remove_after_log_off(uid);
            }
            return match self.looked() {
                true => Reply::redraw_all(),
                false => woke,
            };
        }
        match win {
            PROPS => self.props_event(ev, ctx),
            ADD => self.add_event(ev, ctx),
            KEEP_FILES => self.keep_files_event(ev, ctx),
            RD_PASSWORD => self.rd_password_event(ev, ctx),
            ADD_FINGER => self.add_finger_event(ev, ctx),
            BROWSE => self.browse_event(ev, ctx),
            w if self.asking.owns(w) => self.question_event(w, ev, ctx),
            w if self.error.owns(w) => self.error.event(w, &ev, &ctx.text, &self.forms),
            _ => self.main_event(ev, ctx),
        }
    }
}

fn others_text(others: &Others) -> Option<String> {
    match others.names() {
        Some(people) if others.files > 0 => Some(tr!(
            "accounts-delete-others",
            people = people.as_str(),
            count = others.files,
            least = if others.at_least { "yes" } else { "no" }
        )),
        _ => (others.at_least).then(|| tr!("accounts-delete-others-unseen")),
    }
}

/// `--remote-password` opens your Properties on Password alone, and Accounts ends with it.
pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    // `pkexec` and `passwd` get the limit too, as they get the passwords.
    reprisebus::coredump::off();
    let mut app = AccountsApp::new();
    app.admin = reprisebus::polkit::is_admin();
    app.users.shield_tasks(!app.admin);
    app.open_yours = args.iter().any(|a| a == "--remote-password");
    app.sheet_only = app.open_yours;
    repriseapp::run(Box::new(app)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::controls::tilelist;
    use reprisekit::raster::Rect;
    use reprisekit::text::TextRenderer;
    use reprisekit::textedit::keysym;

    #[test]
    fn an_apply_dropped_behind_a_job_deletes_its_picture() {
        let file = std::env::temp_dir()
            .join(format!("reprise-accounts-dropped-{}.png", std::process::id()));
        std::fs::write(&file, "png").expect("write");
        let mut app = AccountsApp::new();
        let (_tx, rx) = channel();
        app.job = Some((rx, After::Read));
        let ops = vec![Op::Picture {
            path: "/org/freedesktop/Accounts/User1000".into(),
            file: file.clone(),
            you: false,
        }];
        assert!(
            !app.run(ops, After::Props { close: false, password: false, sheet: 0, uid: 1000 }),
            "a second job is dropped"
        );
        assert!(!file.exists());
    }

    use crate::users::tests::{faces, user};
    use acct::PasswordMode::{Empty, Regular};
    use repriseapp::{Extended, KeyInput, Mods};

    fn test_ctx() -> Ctx {
        Ctx::new(
            Theme::default(),
            TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::waker(),
        )
        .with_size(users::CLIENT)
    }

    #[test]
    fn a_resize_after_an_interface_change_makes_the_pictures_layout_and_size_anew() {
        use reprisekit::art::userpic;
        let shown = User { stock: 3, ..user(1001, "user", false, false) };
        let mut app = stub_accounts(vec![shown], acct::PasswordMode::Regular);
        let stock = userpic::draw(userpic::ALL[3], ROW_PX);
        let silhouette = userpic::silhouette(ROW_PX);
        let mut ctx = test_ctx();
        for (i, want, client) in [
            (Interface::Classic, &silhouette, users::CLIENT),
            (Interface::Blue, &stock, users::CLIENT),
            (Interface::Glass, &silhouette, users::PANE_CLIENT),
            (Interface::Blue, &stock, users::CLIENT),
        ] {
            ctx.theme = reprisekit::interfaces::theme_for(i);
            app.event(MAIN, Event::Resized, &mut ctx);
            assert!(app.users.pictures[0] == *want, "{i:?} shows its own picture");
            assert_eq!(app.users.client(), client, "{i:?} lays the list out");
            let (w, h) = ctx.forms().text.size(client);
            assert_eq!(
                app.initial_size(&ctx),
                (w, h + app.users.row_height()),
                "{i:?} asks the size of its layout"
            );
        }
    }

    #[test]
    fn the_first_frame_draws_the_page_at_the_text_size() {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
        ctx.text_size = 150;
        let frame = |users: &users::Users| {
            let (w, h) = ctx.forms().text.size(users.client());
            let mut c = Canvas::new(w as u32, h as u32);
            users.draw(&mut c, &ctx);
            c.pixels
        };
        let mut users = users::Users::new();
        users.restyle(true);
        let first = frame(&users);
        assert!(first == frame(&users));
    }

    #[test]
    fn every_control_in_the_window_has_a_name() {
        for pane in [false, true] {
            let mut app = AccountsApp::new();
            app.users.refresh(
                vec![user(1000, "jo", true, true), user(1001, "al", false, false)],
                faces(2),
            );
            app.users.restyle(pane);
            let mut ctx = test_ctx();
            ctx.size = app.users.client();
            let mut tree = Tree::window("", ctx.size);
            <AccountsApp as repriseapp::Extended>::access(
                &mut app,
                repriseapp::MAIN,
                &mut tree,
                &ctx,
            );
            assert_eq!(tree.unnamed(), Vec::<String>::new(), "pane {pane}");
            let list =
                tree.find(reprisekit::access::accesskit::Role::ListBox, &tr!("accounts-list"));
            assert!(list.is_some(), "the list is named");
        }
    }

    #[test]
    fn tab_in_the_window_passes_through_the_account_list() {
        let mut app = AccountsApp::new();
        app.users
            .refresh(vec![user(1000, "jo", true, true), user(1001, "al", false, false)], faces(2));
        let mut ctx = test_ctx();
        ctx.size = app.users.client();
        let key = |sym| Event::Key(KeyInput { sym, utf8: None, mods: Mods::default(), edit: None });
        assert!(app.users.list_focus);
        app.main_event(key(keysym::TAB), &mut ctx);
        let focused = app.users.form.focus().map(|i| app.users.form.items[i].id);
        assert_eq!(focused, Some(users::ADD));
        app.users.list_focus = false;
        app.users.form.focus_id(form::CLOSE);
        app.main_event(key(keysym::TAB), &mut ctx);
        assert!(app.users.list_focus);
        app.main_event(key(keysym::ISO_LEFT_TAB), &mut ctx);
        assert!(!app.users.list_focus);
        let focused = app.users.form.focus().map(|i| app.users.form.items[i].id);
        assert_eq!(focused, Some(form::CLOSE));
    }

    fn error_text(app: &AccountsApp) -> Option<String> {
        app.error.shown().map(|b| b.fields.text.clone())
    }

    #[test]
    fn an_error_box_wears_the_error_icon_over_the_main_window_and_over_the_sheet() {
        let rows = vec![user(1000, "jo", true, true)];
        let mut app = AccountsApp::new();
        app.users.refresh(rows, faces(1));
        let mut ctx = test_ctx();
        app.event(MAIN, Event::Focus(true), &mut ctx);
        let error = reprisekit::art::standin::draw(&["dialog-error"], 32, 1);
        let icon = |app: &AccountsApp| app.error.shown().and_then(|b| b.fields.icon.clone());
        app.fail("refused".into());
        assert_eq!(icon(&app), Some(error.clone()));
        app.error.close();
        app.open_props(1000);
        app.fail_over(PROPS, "refused".into());
        assert_eq!(error_over(&app), Some(PROPS));
        assert_eq!(icon(&app), Some(error));
    }

    #[test]
    fn a_typed_address_that_names_nothing_says_it_cannot_find_it() {
        let mut app = AccountsApp::new();
        let ctx = test_ctx();
        let lay = app.users.nav.layout(&ctx);
        let reply = app.nav_out(repriseapp::navrow::Out::Go("zzz".into()), &lay, &ctx);
        assert!(reply.spawn.is_empty());
        assert_eq!(
            error_text(&app).as_deref(),
            Some("Cannot find 'zzz'. Check the spelling and try again.")
        );
        let edit = app.users.nav.row.crumbs.edit.combo.edit.as_ref();
        assert_eq!(edit.map(|e| e.selected_text()), Some("zzz"));
    }

    #[test]
    fn a_nav_search_pick_is_offered_on_shift_up_and_a_middle_click_pastes_there() {
        use reprisekit::controls::navrow::{self, Focus};
        let mut app = AccountsApp::new();
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
        app.users.restyle(true);
        app.users.set_row(navrow::height(&ctx.theme.controls()));
        app.users.nav.set_focus(Some(Focus::Search));
        let input = |sym, shift, text: Option<&str>| {
            KeyInput::pressed(sym, text, Mods { shift, ..Default::default() })
        };
        for ch in ["j", "o"] {
            app.nav_event(&Event::Key(input(ch.as_bytes()[0].into(), false, Some(ch))), &ctx);
        }
        app.nav_event(&Event::Key(input(keysym::HOME, true, None)), &ctx);
        app.nav_event(&Event::KeyUp(input(keysym::SHIFT_L, false, None)), &ctx);
        let offered = repriseapp::keys::take_clipboard_for_tests().copy_primary;
        assert_eq!(offered.as_deref(), Some("jo"));

        app.users.nav.set_focus(None);
        let search = app.users.nav.layout(&ctx).search;
        let middle = Event::Pointer(PointerInput::Press {
            x: search.x + 4,
            y: search.y + search.height / 2,
            button: repriseapp::BTN_MIDDLE,
            time: 0,
            mods: Default::default(),
        });
        assert!(app.nav_event(&middle, &ctx).0.is_some());
        assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
        app.nav_event(&Event::PastedPrimary("al".into()), &ctx);
        assert_eq!(app.users.nav.row.search.text(), "aljo");
    }

    fn type_name(app: &mut AccountsApp) {
        let p = app.props.as_mut().unwrap();
        let page = &mut p.sheet.pages[props::TAB_GENERAL];
        page.focus_id("name");
        let ev = page.key(form::Key::Edit(reprisekit::textedit::EditKey::Insert('x'.into())));
        p.event(propsheet::Event::Page(props::TAB_GENERAL, ev), |_| Err(String::new()));
    }

    #[test]
    fn a_sheet_with_changes_asks_before_another_account_s_takes_its_place() {
        let rows = vec![user(1000, "jo", true, true), user(1001, "al", false, false)];
        let mut app = AccountsApp::new();
        app.users.refresh(rows, faces(2));
        let mut ctx = test_ctx();
        app.open_props(1000);
        app.open_props(1001);
        let shown = |app: &AccountsApp| app.props.as_ref().map(|p| (p.user.uid, p.dirty()));
        assert_eq!(shown(&app), Some((1001, false)), "nothing to lose, no question");
        type_name(&mut app);
        for (sym, alt, want) in
            [(keysym::RETURN, false, (1001, true)), (u32::from(b'd'), true, (1000, false))]
        {
            app.open_props(1000);
            assert_eq!(shown(&app), Some((1001, true)));
            let win = app.asking.win().expect("a question is up");
            let key = KeyInput {
                sym,
                utf8: None,
                mods: Mods { alt, ..Default::default() },
                edit: alt.then(|| reprisekit::textedit::EditKey::Insert("d".into())),
            };
            app.event(win, Event::Key(key), &mut ctx);
            assert_eq!(shown(&app), Some(want));
            assert!(app.asking.is_empty());
        }
    }

    #[test]
    fn an_apply_from_a_closed_sheet_lands_on_no_other_sheet() {
        let rows = vec![user(1000, "jo", true, true), user(1001, "al", false, false)];
        let mut app = AccountsApp::new();
        app.users.refresh(rows.clone(), faces(2));
        app.open_props(1000);
        let after = After::Props { close: true, password: false, sheet: app.sheets, uid: 1000 };
        app.props = None;
        app.open_props(1001);
        type_name(&mut app);
        let (tx, rx) = channel();
        let failed = Err(acct::Failure::Text("Not authorized.".into()));
        tx.send((failed, Ok(rows))).unwrap();
        app.job = Some((rx, after));
        assert!(app.accounts_done());
        let p = app.props.as_ref().expect("al's sheet stays open");
        assert_eq!(p.user.uid, 1001);
        assert!(p.dirty());
        assert_eq!(error_text(&app).as_deref(), Some("The account jo:\n\nNot authorized."));
    }

    #[test]
    fn a_close_while_your_password_changes_waits_for_passwd_and_says_why_it_failed() {
        const WRONG: &str = "The current password is not correct.";
        let rows = vec![user(1000, "jo", true, true), user(1001, "al", false, false)];
        for failed in [false, true] {
            let mut app = AccountsApp::new();
            app.users.refresh(rows.clone(), faces(2));
            app.open_props(1000);
            let (tx, rx) = channel();
            let after = After::Props { close: true, password: false, sheet: app.sheets, uid: 1000 };
            app.job = Some((rx, after));
            let mut ctx = test_ctx();
            assert!(
                !app.event(MAIN, Event::CloseRequest, &mut ctx).quit,
                "failed {failed}: the close waits for passwd"
            );
            assert!(app.hidden(), "failed {failed}: the window is gone meanwhile");
            let done = match failed {
                true => Err(acct::Failure::Text(WRONG.into())),
                false => Ok(()),
            };
            tx.send((done, Ok(rows.clone()))).unwrap();
            let r = app.event(MAIN, Event::Wake, &mut ctx);
            if !failed {
                assert!(r.quit, "the password changed: Accounts ends");
                continue;
            }
            assert!(!r.quit, "the failure is read first");
            assert_eq!(
                error_text(&app).as_deref(),
                Some("The account jo:\n\nThe current password is not correct.")
            );
            let win = app.error.win().unwrap();
            assert!(
                app.event(win, Event::CloseRequest, &mut ctx).quit,
                "the box closed: Accounts ends"
            );
        }
    }

    #[test]
    fn the_delete_question_names_the_user_name_too() {
        let mut al = user(1001, "mallory", false, false);
        al.real_name = "Jo Doe".into();
        let mut app = AccountsApp::new();
        app.users.refresh(vec![user(1000, "jo", true, true), al], faces(2));
        app.ask_remove(1001);
        let text = app.asking.up().map(|(b, _)| b.fields.text.clone());
        assert!(
            text.as_deref()
                .is_some_and(|t| t.starts_with("Delete the account Jo Doe (mallory)?\n")),
            "{text:?}"
        );
    }

    #[test]
    fn the_delete_question_says_whose_files_are_in_that_home_and_what_stays() {
        let asked = |others, beside| {
            let mut sam = user(1001, "sam", false, false);
            sam.home = "/home/sam".into();
            let mut app = AccountsApp::new();
            (app.users).refresh(vec![user(1000, "jo", true, true), sam], faces(2));
            app.accounts.others = others;
            app.accounts.beside = beside;
            app.ask_remove(1001);
            let text = app.asking.up().map(|(b, _)| b.fields.text.clone());
            let text = text.expect("the question is up");
            text.split('\n').nth(2).map(str::to_string)
        };
        let ann_and_bob = |_: &[PathBuf], _| Others {
            people: vec!["Ann".into(), "Bob".into()],
            files: 3,
            ..Default::default()
        };
        let line = "3 files in it belong to Ann and Bob.";
        assert_eq!(asked(ann_and_bob, |_, _| Vec::new()).as_deref(), Some(line));
        let closed = |home: &[PathBuf], uid| Others {
            at_least: home == [PathBuf::from("/home/sam")] && uid == 1001,
            ..Default::default()
        };
        let line = "Delete Files also deletes files that other people put into this folder.";
        assert_eq!(asked(closed, |_, _| Vec::new()).as_deref(), Some(line));
        assert_eq!(asked(|_, _| Others::default(), |_, _| Vec::new()), None);
        let ann = |home: &Path, uid| match (home.to_str(), uid) {
            (Some("/home/sam"), 1001) => vec![PathBuf::from("/home/ann")],
            _ => Vec::new(),
        };
        let line = "/home/ann is theirs too. It stays, and then belongs to the user ID 1001, which no account has. To give it to somebody, an administrator changes its owner in a terminal.";
        assert_eq!(asked(|_, _| Others::default(), ann).as_deref(), Some(line));
    }

    #[test]
    fn the_delete_question_waits_for_the_look_at_the_home() {
        let mut app = AccountsApp::new();
        let rows = vec![user(1000, "jo", true, true), user(1001, "al", false, false)];
        app.users.refresh(rows, faces(2));
        let (tx, rx) = channel();
        app.looking = Some((1001, rx));
        app.event(MAIN, Event::Wake, &mut test_ctx());
        assert!(app.asking.is_empty());
        tx.send((Others::default(), Vec::new())).unwrap();
        app.event(MAIN, Event::Wake, &mut test_ctx());
        assert_eq!(app.asking.up().map(|(_, a)| a), Some(&Ask::Remove(1001)));
    }

    #[test]
    fn a_sheet_whose_account_went_closes_with_its_dialogs() {
        let rows = vec![user(1000, "jo", true, true), user(1001, "al", false, false)];
        let mut app = AccountsApp::new();
        app.users.refresh(rows.clone(), faces(2));
        app.open_props(1001);
        app.open_rd_password(remotepassword::Action::Create);
        let (tx, rx) = channel();
        tx.send((Ok(()), Ok(rows[..1].to_vec()))).unwrap();
        app.job = Some((rx, After::Remove));
        assert!(app.accounts_done());
        assert!(app.props.is_none());
        assert!(app.rd_password.is_none());
    }

    #[test]
    fn keep_files_takes_ok_and_a_double_click_on_an_account() {
        let rows = vec![
            user(1000, "jo", true, true),
            user(1001, "al", false, false),
            user(1002, "bo", false, false),
        ];
        let centre = |r: Rect| (r.x + r.width / 2, r.y + r.height / 2);
        let press = |(x, y): (i32, i32), time| {
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                time,
                mods: Default::default(),
            })
        };
        let release = |(x, y): (i32, i32)| {
            Event::Pointer(PointerInput::Release {
                x,
                y,
                button: BTN_LEFT,
                mods: Default::default(),
            })
        };
        let opened = || {
            let mut app = stub_accounts(rows.clone(), acct::PasswordMode::Regular);
            app.answered(Ask::Remove(1001), Some(1));
            app
        };
        let sent = |files| Some(vec![Op::Delete { uid: 1001, files }]);
        let ctx = test_ctx();
        let row = |app: &AccountsApp, i: i32| {
            let form = &app.keep_files.as_ref().unwrap().form;
            let list = form.item("who").unwrap().rect;
            (list.x + 20, list.y + 2 + ctx.theme.controls().list_row * i + 4)
        };

        let mut app = opened();
        let ok = centre(app.keep_files.as_ref().unwrap().form.item("ok").unwrap().rect);
        app.keep_files_event(press(ok, 1000), &ctx);
        app.keep_files_event(release(ok), &ctx);
        assert!(app.keep_files.is_none());
        assert_eq!(APPLIED.take().pop(), sent(acct::Files::Keep));

        let mut app = opened();
        let bo = row(&app, 2);
        app.keep_files_event(press(bo, 1000), &ctx);
        app.keep_files_event(release(bo), &ctx);
        assert!(app.keep_files.is_some(), "one click only picks the row");
        app.keep_files_event(press((bo.0 + 1, bo.1), 1100), &ctx);
        assert!(app.keep_files.is_none());
        assert_eq!(APPLIED.take().pop(), sent(acct::Files::Give("bo".into())));
    }

    #[test]
    fn an_account_says_switched_off_once_this_window_did_it_and_password_locked_before() {
        let row = |off| User { path: "/al".into(), off, ..user(1001, "al", false, false) };
        let rows = |off| vec![user(1000, "jo", true, true), row(off)];
        let mut app = stub_accounts(rows(true), acct::PasswordMode::Regular);
        let mut run = |ops: Vec<Op>, off| {
            ROWS.set(rows(off));
            app.run(ops, After::Read);
            assert!(app.accounts_done());
            users::caption(app.user(1001).unwrap()).replace("Standard user - al", "")
        };
        let switch_off = || Op::SwitchOff { path: "/al".into(), login: "al".into() };
        assert_eq!(run(vec![], true), " - Password locked");
        assert_eq!(run(vec![], false), "");
        assert_eq!(run(vec![switch_off()], true), " - Switched off");
        assert_eq!(run(vec![], true), " - Switched off", "read again");
        assert_eq!(run(vec![], false), "", "switched on");
        assert_eq!(run(vec![], true), " - Password locked", "locked elsewhere");
    }

    #[test]
    fn a_delete_question_about_an_account_that_leaves_the_list_is_withdrawn() {
        let rows = vec![
            user(1000, "jo", true, true),
            user(1001, "al", false, false),
            user(1002, "bo", false, false),
        ];
        let mut app = AccountsApp::new();
        app.users.refresh(rows.clone(), faces(3));
        app.ask_remove(1001);
        app.ask_remove(1002);
        let (tx, rx) = channel();
        let left = vec![rows[0].clone(), rows[2].clone()];
        tx.send((Ok(()), Ok(left))).unwrap();
        app.job = Some((rx, After::Read));
        assert!(app.accounts_done());
        assert_eq!(
            app.asking.up().map(|(_, a)| a),
            Some(&Ask::Remove(1002)),
            "bo's question is up"
        );
        assert_eq!(app.asking.len(), 1, "al's question leaves with al");
    }

    #[test]
    fn the_remote_desktop_password_box_names_the_sheet_as_its_parent() {
        let mut app = with_reader();
        app.open_props(1000);
        app.open_rd_password(remotepassword::Action::Create);
        assert_eq!(app.parent(RD_PASSWORD), Some(PROPS));
        app.open_browse(app.forms.text);
        assert_eq!(app.parent(BROWSE), Some(PROPS));
        let view = app.browse.as_ref().map(FileDlg::view);
        assert_eq!(view, Some(Mode::Thumbnails));
        app.fingers_done();
        app.fingers_action(fingerprints::Action::Add);
        assert_eq!(app.parent(ADD_FINGER), Some(PROPS));
        app.fingers_action(fingerprints::Action::DeleteAll);
        let question = app.asking.win().expect("Delete All is up");
        assert_eq!(app.parent(question), Some(PROPS));
        app.close_props();
        assert!(app.asking.is_empty());
        app.ask_remove(1001);
        let question = app.asking.win().expect("Delete Account is up");
        assert_eq!(app.parent(question), Some(MAIN));
    }

    fn job_fails(app: &mut AccountsApp, after: After, rows: Vec<User>) {
        let (tx, rx) = channel();
        let failed = Err(acct::Failure::Text("Not authorized.".into()));
        tx.send((failed, Ok(rows))).unwrap();
        app.job = Some((rx, after));
        assert!(app.accounts_done());
    }

    fn error_over(app: &AccountsApp) -> Option<WinId> {
        app.parent(app.error.win().expect("an error box is up"))
    }

    #[test]
    fn an_error_the_sheet_raises_covers_the_sheet_and_leaves_with_it() {
        let rows = vec![user(1000, "jo", true, true), user(1001, "al", false, false)];
        let mut app = AccountsApp::new();
        app.users.refresh(rows.clone(), faces(2));
        app.open_props(1000);
        app.submitted(props::Outcome::Refuse("refused".into()));
        assert_eq!(error_over(&app), Some(PROPS));
        let after = After::Props { close: true, password: false, sheet: app.sheets, uid: 1000 };
        job_fails(&mut app, after, rows.clone());
        assert!(app.props.is_some(), "a failed OK keeps the sheet");
        app.error.close();
        assert_eq!(error_text(&app).as_deref(), Some("Not authorized."));
        assert_eq!(error_over(&app), Some(PROPS), "Apply's failure covers the sheet");
        app.ask_remove(1001);
        app.fail("about the list".into());

        app.props_event(Event::CloseRequest, &mut test_ctx());
        assert!(app.props.is_none());
        assert_eq!(error_text(&app).as_deref(), Some("about the list"));
        assert_eq!(app.error.boxes().count(), 1);
        assert_eq!(error_over(&app), Some(MAIN));
    }

    #[test]
    fn after_an_apply_that_stopped_half_way_only_the_rest_is_pending() {
        let mut al = user(1001, "al", false, false);
        al.remote = Some(false);
        let mut app = AccountsApp::new();
        let rows = vec![user(1000, "jo", true, true), al.clone()];
        app.users.refresh(rows.clone(), faces(2));
        app.open_props(1001);
        let p = app.props.as_mut().unwrap();
        p.browsed(Canvas::new(4, 4));
        let page = &mut p.sheet.pages[props::TAB_GENERAL];
        page.set_check("standard", false);
        page.set_check("admin", true);
        page.set_check("remote", true);
        p.sheet.pages[props::TAB_PASSWORD].set_check("at_login", true);
        let after = After::Props { close: true, password: false, sheet: app.sheets, uid: 1001 };
        let said = "The other changes to the account were made.";
        let failed = acct::Failure::Partly { text: said.into(), picture: true, expired: true };
        // The full name is another program's change meanwhile.
        let fresh = User { admin: true, real_name: "Al Bo".into(), ..al };
        let (tx, rx) = channel();
        tx.send((Err(failed), Ok(vec![rows[0].clone(), fresh]))).unwrap();
        app.job = Some((rx, after));
        assert!(app.accounts_done());
        assert_eq!(error_text(&app).as_deref(), Some(said));
        let p = app.props.as_ref().expect("the sheet stays");
        let remote = Op::RemoteLogOn { path: p.user.path.clone(), on: true };
        assert_eq!(p.ops(|_| Err("a picture".into())), Ok(vec![remote]));
    }

    #[test]
    fn an_unreadable_picture_from_the_sheets_browse_covers_the_sheet() {
        let file = std::path::Path::new("/nonexistent/notes.png");
        let mut app = with_reader();
        app.open_props(1000);
        app.open_browse(app.forms.text);
        app.picture_picked(file);
        assert_eq!(
            error_text(&app).as_deref(),
            Some("'notes.png' is not a picture Reprise can read.")
        );
        assert_eq!(error_over(&app), Some(PROPS));
    }

    #[test]
    fn add_accounts_failed_create_covers_the_dialog_and_leaves_with_it() {
        let rows = vec![user(1000, "jo", true, true)];
        let mut app = AccountsApp::new();
        app.users.refresh(rows.clone(), faces(1));
        app.open_add();
        let after = After::Add { dialog: app.adds };
        job_fails(&mut app, after, rows.clone());
        assert!(app.add.is_some());
        assert_eq!(error_over(&app), Some(ADD));

        app.add_event(Event::CloseRequest, &test_ctx());
        assert!(app.add.is_none());
        assert!(!app.error.is_shown());
        job_fails(&mut app, after, rows);
        assert_eq!(error_over(&app), Some(MAIN), "with no dialog the main window");
    }

    fn create_op(login: &str) -> Op {
        Op::Create {
            login: login.into(),
            real_name: String::new(),
            admin: false,
            password: String::new().into(),
            expire: false,
        }
    }

    #[test]
    fn a_create_failing_after_add_account_was_opened_again_covers_the_main_window() {
        let mut app = AccountsApp::new();
        app.users.refresh(vec![user(1000, "jo", true, true)], faces(1));
        app.open_add();
        app.create(create_op("al"));
        app.add_event(Event::CloseRequest, &test_ctx());
        app.open_add();
        assert!(app.accounts_done());
        assert!(app.add.is_some());
        assert_eq!(error_text(&app).as_deref(), Some("no accounts under test"));
        assert_eq!(error_over(&app), Some(MAIN));
        app.add_event(Event::CloseRequest, &test_ctx());
        assert!(app.error.is_shown());
    }

    #[test]
    fn a_create_landing_after_add_account_was_opened_again_lists_the_account_and_leaves_the_new_dialog()
     {
        let mut app =
            stub_accounts(vec![user(1000, "jo", true, true)], acct::PasswordMode::Regular);
        app.open_add();
        ROWS.set(vec![user(1000, "jo", true, true), user(1001, "al", false, false)]);
        app.create(create_op("al"));
        app.add_event(Event::CloseRequest, &test_ctx());
        app.open_add();
        assert!(app.accounts_done());
        assert!(app.add.is_some());
        let listed: Vec<&str> = app.users.rows.iter().map(|u| u.login.as_str()).collect();
        assert_eq!(listed, ["jo", "al"]);
    }

    #[test]
    fn a_new_account_cannot_take_the_name_of_a_system_account_or_a_group() {
        let mut app =
            stub_accounts(vec![user(1000, "jo", true, true)], acct::PasswordMode::Regular);
        app.accounts.names = || {
            acct::first_fields("mail:x:8:12::/var/spool/mail:/usr/bin/nologin\naudio:x:996:sam\n")
        };
        for (login, taken) in [("jo", true), ("mail", true), ("audio", true), ("sam", false)] {
            app.open_add();
            let said = |app: &mut AccountsApp| {
                let d = app.add.as_mut().unwrap();
                d.form.focus_id("login");
                let insert = reprisekit::textedit::EditKey::Insert(login.into());
                let ev = d.form.key(form::Key::Edit(insert));
                d.event(ev);
                d.problem() == Some(tr!("add-account-name-taken"))
            };
            assert_eq!(said(&mut app), taken, "{login}");
            app.run(Vec::new(), After::Read);
            assert!(app.accounts_done());
            let still = app.add.as_ref().unwrap().problem() == Some(tr!("add-account-name-taken"));
            assert_eq!(still, taken, "{login} after the accounts are read again");
            app.close_add();
        }
    }

    #[test]
    fn a_held_arrow_scrolls_the_accounts_on_until_the_release() {
        let rows = (0..30).map(|i| user(1000 + i, "jo", i == 0, true)).collect();
        let mut app = AccountsApp::new();
        app.users.refresh(rows, faces(30));
        let mut ctx = test_ctx();
        ctx.size = app.users.client();
        app.users.fit(ctx.size, ctx.forms().text);
        let lay = tilelist::layout(&app.users.list, app.users.list_rect(), &ctx.theme.controls());
        let sb = lay.scrollbar.expect("30 accounts overflow the list");
        let down = (sb.x + 3, sb.bottom() - 3);
        repriseapp::hold_arrow_for_tests(&mut app, MAIN, down, &mut ctx, |a| a.users.list.top);
        let at = (sb.x - 20, sb.y + 20);
        let last = Reader::Reveal { at, row: 29, node: Default::default(), view: false };
        assert!(app.reader(MAIN, last, &ctx));
    }

    #[test]
    fn an_account_s_menu_opens_its_properties_and_asks_to_remove_it() {
        let rows = vec![user(1000, "jo", true, true), user(1001, "al", false, false)];
        let mut app = AccountsApp::new();
        app.users.refresh(rows, faces(2));
        let mut ctx = test_ctx();
        let key = |sym| {
            let mods = Mods::default();
            Event::Key(KeyInput { sym, utf8: None, mods, edit: None })
        };
        let cm = ctx.theme.controls();
        let lay = tilelist::layout(&app.users.list, app.users.list_rect(), &cm);
        let al = lay.slots.last().unwrap().rect;
        let mods = Mods::default();
        let press =
            PointerInput::Press { x: al.x + 9, y: al.y + 9, button: BTN_RIGHT, time: 0, mods };
        app.event(MAIN, Event::Pointer(press), &mut ctx);
        assert!(app.menu.is_some());
        app.event(MAIN, key(keysym::DOWN), &mut ctx);
        app.event(MAIN, key(keysym::DOWN), &mut ctx);
        app.event(MAIN, key(keysym::RETURN), &mut ctx);
        assert!(matches!(app.asking.up(), Some((_, Ask::Remove(1001)))));

        app.event(MAIN, key(keysym::MENU), &mut ctx);
        app.event(MAIN, key(keysym::RETURN), &mut ctx);
        assert_eq!(app.props.as_ref().map(|p| p.user.uid), Some(1001), "the first row");
    }

    #[test]
    fn delete_with_ctrl_or_alt_held_asks_nothing() {
        let rows = vec![user(1000, "jo", true, true), user(1001, "al", false, false)];
        let mut app = AccountsApp::new();
        app.users.refresh(rows, faces(2));
        app.users.list.select_row(Some(1));
        let mut ctx = test_ctx();
        ctx.size = app.users.client();
        let key = |ctrl, shift, alt| {
            Event::Key(KeyInput {
                sym: keysym::DELETE,
                utf8: None,
                mods: Mods { ctrl, shift, alt },
                edit: None,
            })
        };
        for (ctrl, alt) in [(true, true), (true, false), (false, true)] {
            for shift in [false, true] {
                app.main_event(key(ctrl, shift, alt), &mut ctx);
                assert!(app.asking.is_empty(), "{ctrl} {shift} {alt}");
            }
        }
        app.main_event(key(false, false, false), &mut ctx);
        assert!(
            matches!(app.asking.up(), Some((_, Ask::Remove(1001)))),
            "a bare Delete asks to delete the account"
        );
    }

    #[test]
    fn remove_greys_until_the_change_under_way_lands() {
        let rows = vec![user(1000, "jo", true, true), user(1001, "al", false, false)];
        let mut app = AccountsApp::new();
        app.users.refresh(rows.clone(), faces(2));
        app.users.list.select_row(Some(1));
        let (tx, rx) = channel();
        app.job = Some((rx, After::Read));
        app.set_busy(true);
        assert_eq!(app.users.delete_key(), users::Outcome::None);
        tx.send((Ok(()), Ok(rows))).unwrap();
        assert!(app.accounts_done());
        assert_eq!(app.users.delete_key(), users::Outcome::Remove(1001));
    }

    #[test]
    fn the_window_says_that_an_account_is_deleted_until_the_delete_lands() {
        let rows = vec![user(1000, "jo", true, true), user(1001, "al", false, false)];
        let mut app = stub_accounts(rows, acct::PasswordMode::Regular);
        let intro =
            |app: &AccountsApp| app.users.form.label("intro").unwrap_or_default().to_string();
        let op = Op::Delete { uid: 1001, files: acct::Files::Keep };
        assert!(app.run(vec![op], After::Remove));
        assert_eq!(intro(&app), "Deleting the account...");
        assert!(app.accounts_done());
        assert_eq!(intro(&app), "Pick an account to change, or add one for someone new.");
    }

    #[test]
    fn removing_an_account_shields_its_buttons_only_for_a_standard_account() {
        for admin in [false, true] {
            let mut al = user(1001, "al", false, false);
            (al.logged_on, al.online) = (true, true);
            let bo = user(1002, "bo", false, false);
            let rows = vec![user(1000, "jo", true, true), al, bo];
            let mut app = stub_accounts(rows, Default::default());
            app.admin = admin;
            let shield = |app: &AccountsApp| app.asking.up().map(|(b, _)| b.fields.shield);
            app.ask_remove(1001);
            assert_eq!(shield(&app), Some([!admin, false, false]), "Log Off");
            app.asking.close();
            app.ask_remove(1002);
            assert_eq!(shield(&app), Some([!admin, !admin, false]), "Delete, Keep");
        }
    }

    #[test]
    fn a_list_that_cannot_be_read_asks_for_the_package_only_when_the_service_is_missing() {
        for (reply, says) in [
            (Some("ServiceUnknown"), tr!("accounts-unreadable")),
            (Some("NameHasNoOwner"), tr!("accounts-unread")),
            (Some("NoReply"), tr!("accounts-unread")),
            // The job panicked.
            (None, tr!("accounts-unread")),
        ] {
            let mut app = AccountsApp::new();
            let (tx, rx) = channel();
            if let Some(name) = reply {
                let name = format!("org.freedesktop.DBus.Error.{name}");
                let e = reprisebus::error::reply(&name, "no answer");
                let asks = welcome::unread(&e) == tr!("accounts-picture-no-service");
                assert_eq!(asks, says == tr!("accounts-unreadable"), "Welcome: {reply:?}");
                tx.send((Ok(()), Err(e))).unwrap();
            }
            drop(tx);
            app.job = Some((rx, After::Read));
            assert!(app.accounts_done() && app.job.is_none());
            assert_eq!(app.users.blank_text(), Some(says), "{reply:?}");
        }
    }

    #[test]
    fn a_later_read_that_fails_keeps_the_list_and_what_is_typed_in_properties() {
        let rows = vec![user(1000, "jo", true, true), user(1001, "al", false, false)];
        let mut app = stub_accounts(rows, acct::PasswordMode::Regular);
        app.open_props(1001);
        type_password(&mut app, "new", "newpass1");
        app.accounts.read = || Err(zbus::Error::Failure("no answer".into()));
        app.run(Vec::new(), After::Read);
        assert!(app.accounts_done());
        assert!(app.user(1001).is_some());
        let p = app.props.as_ref().expect("the sheet stays open");
        assert_eq!(p.sheet.pages[props::TAB_PASSWORD].edit_text("new"), "newpass1");
    }

    #[test]
    fn a_logged_on_account_is_logged_off_before_the_delete_question() {
        let mut al = user(1001, "al", false, false);
        al.real_name = "Al Bo".into();
        (al.logged_on, al.online) = (true, true);
        let logged_off = User { logged_on: false, online: false, ..al.clone() };
        let mut app = stub_accounts(vec![user(1000, "jo", true, true), al], Default::default());
        app.ask_remove(1001);
        let (text, ask) = app.asking.up().map(|(b, a)| (b.fields.text.clone(), a)).unwrap();
        assert_eq!(
            text,
            "Al Bo (al) is logged on. To delete the account, log them off first. This ends every \
             session they have open, here or remote, and anything they have not saved is lost."
        );
        assert_eq!(ask, &Ask::LogOff(1001));
        app.asking.close();
        app.answered(Ask::LogOff(1001), Some(1));
        assert!(APPLIED.take().is_empty(), "Cancel logs no one off");
        ROWS.set(vec![user(1000, "jo", true, true), logged_off]);
        app.answered(Ask::LogOff(1001), Some(0));
        assert_eq!(APPLIED.take(), [vec![Op::LogOff { uid: 1001 }]]);
        app.event(MAIN, Event::Wake, &mut test_ctx());
        assert_eq!(app.asking.up().map(|(_, a)| a), Some(&Ask::Remove(1001)));
    }

    #[test]
    fn an_account_with_only_services_running_is_logged_off_before_the_delete_question() {
        let mut al = user(1001, "al", false, false);
        al.online = true;
        let mut app = stub_accounts(vec![user(1000, "jo", true, true), al], Default::default());
        app.ask_remove(1001);
        let (text, ask) = (app.asking.up()).map(|(b, a)| (b.fields.text.clone(), a)).unwrap();
        assert_eq!(ask, &Ask::LogOff(1001), "a lingering user manager or a cron job");
        assert_eq!(
            text,
            "al still has programs running, such as services or scheduled tasks. To delete the \
             account, log them off first, which ends those programs."
        );
        app.asking.close();
        app.ask_remove(1000);
        assert!(app.asking.is_empty(), "your own account is not deleted");
    }

    #[test]
    fn an_account_still_online_after_its_log_off_is_refused_not_offered_log_off_again() {
        let mut al = user(1001, "al", false, false);
        al.online = true;
        let mut app = stub_accounts(vec![user(1000, "jo", true, true), al], Default::default());
        app.answered(Ask::LogOff(1001), Some(0));
        app.event(MAIN, Event::Wake, &mut test_ctx());
        assert!(app.asking.is_empty());
        assert_eq!(
            error_text(&app).as_deref(),
            Some("al still has programs running. Delete the account once they have ended.")
        );
    }

    #[test]
    fn a_log_off_elsewhere_turns_the_open_question_into_the_delete_question() {
        let (jo, mut al) = (user(1000, "jo", true, true), user(1001, "al", false, false));
        let logged_off = al.clone();
        (al.logged_on, al.online) = (true, true);
        let mut app = stub_accounts(vec![jo.clone(), al.clone()], Default::default());
        let (tx, rx) = channel();
        app.told = Some(rx);
        app.ask_remove(1001);
        for (rows, asks) in
            [(vec![jo.clone(), al], Ask::LogOff(1001)), (vec![jo, logged_off], Ask::Remove(1001))]
        {
            ROWS.set(rows);
            tx.send(acct::Told::Accounts).unwrap();
            app.event(MAIN, Event::Wake, &mut test_ctx());
            app.event(MAIN, Event::Wake, &mut test_ctx());
            assert_eq!(app.asking.iter().map(|(_, a)| a).collect::<Vec<_>>(), [&asks]);
        }
        let delete = KeyInput {
            sym: 0x64,
            utf8: None,
            mods: Mods::ALT,
            edit: Some(reprisekit::textedit::EditKey::Insert("d".into())),
        };
        let win = app.asking.win().unwrap();
        app.event(win, Event::Focus(true), &mut test_ctx());
        app.event(win, Event::Key(delete.clone()), &mut test_ctx());
        assert!(APPLIED.take().is_empty(), "meant for the question before");
        app.event(win, Event::KeyUp(delete.clone()), &mut test_ctx());
        app.asking.up_mut().unwrap().consent_focused(Instant::now() - form::CONSENT_ARM);
        app.event(win, Event::Key(delete), &mut test_ctx());
        let op = Op::Delete { uid: 1001, files: acct::Files::Remove };
        assert_eq!(APPLIED.take(), [vec![op]]);
    }

    #[test]
    fn a_dismissed_log_off_asks_no_delete_question() {
        let mut al = user(1001, "al", false, false);
        (al.logged_on, al.online) = (true, true);
        let mut app = stub_accounts(vec![user(1000, "jo", true, true), al], Default::default());
        app.accounts.apply = |_| Err(acct::Failure::Dismissed);
        app.answered(Ask::LogOff(1001), Some(0));
        app.event(MAIN, Event::Wake, &mut test_ctx());
        assert!(app.asking.is_empty() && error_text(&app).is_none());
    }

    fn virtual_reader() -> reprisebus::fprint::Found {
        reprisebus::fprint::Found::Reader(reprisebus::fprint::Reader {
            name: "Virtual reader".into(),
            swipe: false,
            stages: 5,
            fingers: vec!["right-index-finger".into()],
        })
    }

    fn with_reader() -> AccountsApp {
        let mut app = AccountsApp::new();
        app.finger_sources = fingers::Sources {
            read: virtual_reader,
            delete: |_| Err(reprisebus::fprint::Refusal::NotAuthorized),
            add: |_, _, _| Ok(()),
        };
        app.users
            .refresh(vec![user(1000, "jo", true, true), user(1001, "al", false, false)], faces(2));
        app
    }

    #[test]
    fn only_your_own_sheet_reads_the_reader() {
        let mut app = with_reader();
        app.open_props(1001);
        assert!(app.fingers.reading.is_none());
        app.props = None;
        app.open_props(1000);
        assert!(app.fingers_done());
        assert_eq!(app.props.unwrap().fingers(), [fingerprints::Finger::RightIndex]);
    }

    #[test]
    fn a_refused_delete_says_why_and_reads_the_fingers_again() {
        let mut app = with_reader();
        app.open_props(1000);
        app.fingers.found = None;
        app.delete_fingers(Some(fingerprints::Finger::RightIndex));
        assert!(app.fingers.facts(true).busy);
        assert!(app.fingers_done());
        assert_eq!(
            error_text(&app).as_deref(),
            Some("You weren't allowed to delete the fingerprint.")
        );
        assert_eq!(error_over(&app), Some(PROPS));
        assert_eq!(app.fingers.found, Some(virtual_reader()));
        assert!(!app.fingers.facts(true).busy);
    }

    #[test]
    fn an_adds_steps_reach_only_the_dialog_that_started_it() {
        let mut app = with_reader();
        app.open_props(1000);
        app.fingers_done();
        app.fingers_action(fingerprints::Action::Add);
        let d = app.add_finger.as_mut().unwrap();
        assert_eq!(d.picked(), Some(fingerprints::Finger::LeftThumb), "right index is added");
        d.event(form::Event::Default);
        let send = |app: &mut AccountsApp, from| {
            let (tx, rx) = channel();
            let (stop, _) = reprisebus::fprint::Stop::new();
            tx.send(fingers::Msg::Step(Adding::Started)).unwrap();
            tx.send(fingers::Msg::Ended(Ok(()))).unwrap();
            app.fingers.add = Some(fingers::Add { from, rx, stop });
            app.fingers_done();
        };
        send(&mut app, 0);
        let d = app.add_finger.as_ref().unwrap();
        assert!(matches!(d.step, addfinger::Step::Waiting(_)), "{:?}", d.step);
        let from = d.generation;
        send(&mut app, from);
        let d = app.add_finger.as_ref().unwrap();
        assert!(matches!(d.step, addfinger::Step::Scanning { .. }), "{:?}", d.step);
    }

    #[test]
    fn a_start_while_the_last_add_lets_the_reader_go_waits_for_it() {
        let mut app = with_reader();
        app.open_props(1000);
        app.fingers_done();
        let (tx, rx) = channel();
        let (stop, _) = reprisebus::fprint::Stop::new();
        // Try Again: the dialog that started the add, which is still letting the reader go.
        let from = app.fingers.opened + 1;
        app.fingers.add = Some(fingers::Add { from, rx, stop });
        app.fingers_action(fingerprints::Action::Add);
        app.add_finger.as_mut().unwrap().event(form::Event::Default);
        assert_eq!(app.add_finger.as_ref().unwrap().generation, from);
        app.start_add(fingerprints::Finger::LeftThumb);
        let d = app.add_finger.as_ref().unwrap();
        assert!(
            matches!(d.step, addfinger::Step::Waiting(_)),
            "waits instead of refusing: {:?}",
            d.step
        );
        assert_eq!(app.fingers.queued, Some((from, fingerprints::Finger::LeftThumb)));
        tx.send(fingers::Msg::Step(Adding::Started)).unwrap();
        tx.send(fingers::Msg::Ended(Err(reprisebus::fprint::Refusal::Failed))).unwrap();
        app.fingers_done();
        assert_eq!(app.fingers.queued, None);
        assert_eq!(app.fingers.add.as_ref().map(|a| a.from), Some(from));
        let d = app.add_finger.as_ref().unwrap();
        assert!(
            matches!(d.step, addfinger::Step::Waiting(_)),
            "the earlier add's end is not the dialog's: {:?}",
            d.step
        );
    }

    thread_local! {
        static ROWS: std::cell::RefCell<Vec<User>> = const { std::cell::RefCell::new(Vec::new()) };
        static MODE: std::cell::Cell<acct::PasswordMode> =
            const { std::cell::Cell::new(acct::PasswordMode::Regular) };
        static APPLIED: std::cell::RefCell<Vec<Vec<Op>>> =
            const { std::cell::RefCell::new(Vec::new()) };
        static WITHDRAWN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// Reads give `ROWS` and `MODE`; what Apply runs lands in `APPLIED`.
    fn stub_accounts(rows: Vec<User>, mode: acct::PasswordMode) -> AccountsApp {
        ROWS.set(rows.clone());
        MODE.set(mode);
        let mut app = AccountsApp::new();
        app.accounts = acct::Sources {
            read: || Ok(ROWS.with_borrow(Clone::clone)),
            password_mode: |_, _| Ok(MODE.get()),
            apply: |ops| {
                APPLIED.with_borrow_mut(|a| a.push(ops.to_vec()));
                Ok(())
            },
            withdraw: || WITHDRAWN.set(WITHDRAWN.get() + 1),
            ..Default::default()
        };
        let pictures = faces(rows.len());
        app.users.refresh(rows, pictures);
        app
    }

    fn type_password(app: &mut AccountsApp, id: &str, s: &str) {
        for ch in s.chars() {
            let page = &mut app.props.as_mut().unwrap().sheet.pages[props::TAB_PASSWORD];
            page.focus_id(id);
            let ev = page.key(form::Key::Edit(reprisekit::textedit::EditKey::Insert(ch.into())));
            app.sheet_event(propsheet::Event::Page(props::TAB_PASSWORD, ev), &mut test_ctx());
        }
    }

    fn apply_lit(app: &AccountsApp) -> bool {
        app.props.as_ref().unwrap().sheet.pages[props::TAB_PASSWORD].enabled(propsheet::APPLY)
            == Some(true)
    }

    #[test]
    fn cancel_takes_the_password_prompt_of_its_own_windows_change_with_it() {
        let mut app =
            stub_accounts(vec![user(1000, "jo", true, true)], acct::PasswordMode::Regular);
        let mut ctx = test_ctx();
        let mut cancel = |app: &mut AccountsApp, win, after: fn(&AccountsApp) -> After| {
            app.open_props(1000);
            app.open_add();
            app.job = Some((channel().1, after(app)));
            app.event(win, Event::CloseRequest, &mut ctx);
            WITHDRAWN.take()
        };
        let sheet = |a: &AccountsApp| After::Props {
            close: true,
            password: false,
            sheet: a.sheets,
            uid: 1000,
        };
        let dialog = |a: &AccountsApp| After::Add { dialog: a.adds };
        assert_eq!(cancel(&mut app, PROPS, sheet), 1);
        assert_eq!(cancel(&mut app, ADD, dialog), 1);
        assert_eq!(cancel(&mut app, PROPS, dialog), 0, "another window's change goes on");
        assert_eq!(cancel(&mut app, ADD, sheet), 0);
    }

    fn you_with(mode: acct::PasswordMode) -> User {
        User { password_mode: mode, ..user(1000, "jo", true, true) }
    }

    #[test]
    fn your_own_account_becomes_a_standard_one_only_after_a_question() {
        let rows = vec![you_with(Regular), user(1001, "al", true, false)];
        let mut app = stub_accounts(rows, Regular);
        let mut ctx = test_ctx();
        let mut applied = |app: &mut AccountsApp, uid, button: Option<usize>| {
            app.open_props(uid);
            let page = &mut app.props.as_mut().unwrap().sheet.pages[props::TAB_GENERAL];
            page.focus_id("standard");
            let ev = page.key(form::Key::Space);
            app.sheet_event(propsheet::Event::Page(props::TAB_GENERAL, ev), &mut ctx);
            app.sheet_event(propsheet::Event::Ok, &mut ctx);
            let asked = matches!(app.asking.up(), Some((_, Ask::OwnStandard(_))));
            if asked {
                app.asking.drain();
                app.answered(Ask::OwnStandard(propsheet::Event::Ok), button);
                app.event(MAIN, Event::Wake, &mut ctx);
            }
            let ops = APPLIED.take().concat();
            let path = user(uid, "", true, false).path;
            app.job = None;
            app.set_busy(false);
            app.close_props();
            (asked, ops == [acct::Op::Admin { path, admin: false }])
        };
        assert_eq!(applied(&mut app, 1000, Some(1)), (true, false), "Cancel");
        assert_eq!(applied(&mut app, 1000, Some(0)), (true, true));
        assert_eq!(applied(&mut app, 1001, None), (false, true), "another's is not asked about");
    }

    #[test]
    fn a_sheet_takes_its_accounts_password_mode_as_it_is_when_it_opens() {
        let mut app = stub_accounts(vec![you_with(Regular)], Empty);
        app.open_props(1000);
        app.event(MAIN, Event::Wake, &mut test_ctx());
        assert_eq!(app.props.as_ref().unwrap().user.password_mode, Empty);
    }

    fn password_alone(rows: Vec<User>, ctx: &mut Ctx) -> AccountsApp {
        let mut app = stub_accounts(rows, acct::PasswordMode::Regular);
        app.open_yours = true;
        app.sheet_only = true;
        app.run(Vec::new(), After::Read);
        app.event(MAIN, Event::Wake, ctx);
        app
    }

    #[test]
    fn the_password_command_shows_only_your_sheet_and_ends_when_it_closes() {
        let mut ctx = test_ctx();
        let mut app = password_alone(vec![you_with(Regular)], &mut ctx);
        let p = app.props.as_ref().expect("your sheet opens");
        assert_eq!(p.sheet.tabs.open, props::TAB_PASSWORD);
        assert!(repriseapp::Extended::hidden(&app));
        assert!(app.event(PROPS, Event::CloseRequest, &mut ctx).quit);
    }

    #[test]
    fn the_password_command_shows_the_list_when_no_account_is_yours() {
        let mut ctx = test_ctx();
        let mut app = password_alone(vec![user(1001, "al", false, false)], &mut ctx);
        assert!(app.props.is_none());
        assert!(!repriseapp::Extended::hidden(&app));
        assert!(!app.event(MAIN, Event::Wake, &mut ctx).quit);
    }

    #[test]
    fn a_sheet_reads_its_password_mode_as_your_own_only_on_your_account() {
        use acct::PasswordMode::AtLogin;
        let sam = User { password_mode: AtLogin, ..user(1001, "sam", false, false) };
        let mut app = stub_accounts(vec![you_with(AtLogin), sam], AtLogin);
        app.accounts.password_mode = |_, you| Ok(if you { Empty } else { AtLogin });
        let mut ctx = test_ctx();
        for (uid, mode) in [(1000, Empty), (1001, AtLogin)] {
            app.open_props(uid);
            app.event(MAIN, Event::Wake, &mut ctx);
            assert_eq!(app.props.as_ref().unwrap().user.password_mode, mode, "{uid}");
            app.close_props();
        }
    }

    #[test]
    fn a_password_blanked_since_the_sheet_opened_is_changed_without_the_current_one() {
        let mut app = stub_accounts(vec![you_with(Regular)], Regular);
        let mut ctx = test_ctx();
        app.open_props(1000);
        app.event(MAIN, Event::Wake, &mut ctx);
        type_password(&mut app, "new", "newpass1");
        type_password(&mut app, "confirm", "newpass1");
        MODE.set(Empty);
        assert!(apply_lit(&app));
        app.sheet_event(propsheet::Event::Apply, &mut ctx);
        assert!(APPLIED.with_borrow(Vec::is_empty), "Apply waits for the mode");
        assert!(!apply_lit(&app), "Apply greys while the mode is read");
        app.event(MAIN, Event::Wake, &mut ctx);
        app.event(MAIN, Event::Wake, &mut ctx);
        assert_eq!(error_text(&app), Some(tr!("account-password-set")));
        assert!(
            app.props.as_ref().unwrap().sheet.pages[props::TAB_PASSWORD].can_focus("current"),
            "the page asks for the current password again once one is set"
        );
        assert_eq!(
            APPLIED.with_borrow(Clone::clone),
            [vec![Op::OwnPassword {
                current: zeroize::Zeroizing::new(String::new()),
                new: zeroize::Zeroizing::new("newpass1".into()),
            }]]
        );
    }

    #[test]
    fn a_password_set_since_the_sheet_opened_is_asked_for_before_apply() {
        let mut app = stub_accounts(vec![you_with(Empty)], Empty);
        let mut ctx = test_ctx();
        app.open_props(1000);
        app.event(MAIN, Event::Wake, &mut ctx);
        type_password(&mut app, "new", "newpass1");
        type_password(&mut app, "confirm", "newpass1");
        MODE.set(Regular);
        app.sheet_event(propsheet::Event::Ok, &mut ctx);
        app.event(MAIN, Event::Wake, &mut ctx);
        assert_eq!(error_text(&app).as_deref(), Some("Type your current password first."));
        assert!(APPLIED.with_borrow(Vec::is_empty));
        let p = app.props.as_ref().expect("the sheet stays open");
        assert_eq!(p.sheet.pages[props::TAB_PASSWORD].edit_text("new"), "newpass1");
    }

    #[test]
    fn an_account_added_or_deleted_elsewhere_reaches_the_open_list() {
        let (jo, al) = (user(1000, "jo", true, true), user(1001, "al", false, false));
        let mut app = stub_accounts(vec![jo.clone()], acct::PasswordMode::Regular);
        let (tx, rx) = channel();
        app.told = Some(rx);
        let mut ctx = test_ctx();
        ROWS.set(vec![jo.clone(), al.clone()]);
        tx.send(acct::Told::Accounts).unwrap();
        app.event(MAIN, Event::Wake, &mut ctx);
        app.event(MAIN, Event::Wake, &mut ctx);
        assert!(app.user(1001).is_some());

        let (job_tx, job_rx) = channel();
        app.job = Some((job_rx, After::Read));
        ROWS.set(vec![jo.clone()]);
        tx.send(acct::Told::Accounts).unwrap();
        app.event(MAIN, Event::Wake, &mut ctx);
        job_tx.send((Ok(()), Ok(vec![jo, al]))).unwrap();
        app.event(MAIN, Event::Wake, &mut ctx);
        app.event(MAIN, Event::Wake, &mut ctx);
        assert!(app.user(1001).is_none(), "a delete told while a job was out is read after it");
    }

    #[test]
    fn a_password_blanked_or_set_while_the_sheet_is_open_turns_its_page() {
        let you = you_with(Regular);
        let path = you.path.clone();
        let mut app = stub_accounts(vec![you], Regular);
        let (tx, rx) = channel();
        app.told = Some(rx);
        let mut ctx = test_ctx();
        app.open_props(1000);
        app.event(MAIN, Event::Wake, &mut ctx);
        type_password(&mut app, "new", "newpass1");
        let current = |app: &AccountsApp| {
            app.props.as_ref().unwrap().sheet.pages[props::TAB_PASSWORD].can_focus("current")
        };
        MODE.set(Empty);
        tx.send(acct::Told::Mode(path.clone())).unwrap();
        app.event(MAIN, Event::Wake, &mut ctx);
        assert!(!current(&app), "blanked: nothing to type in Current");
        MODE.set(Regular);
        tx.send(acct::Told::Mode(path)).unwrap();
        app.event(MAIN, Event::Wake, &mut ctx);
        assert!(current(&app), "set: Current is asked for again");
        assert_eq!(
            app.props.as_ref().unwrap().sheet.pages[props::TAB_PASSWORD].edit_text("new"),
            "newpass1"
        );
    }
}
