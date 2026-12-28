//! Network shares: Connect to Server, typed addresses and the Network place connect through
//! `netshare::mount`, whose prompts show here as boxes; Computer's Network Locations disconnect.

use reprisekit::tr;
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use repriseapp::listjob::Job;
use repriseapp::{Ctx, Event, Reply};
use reprisefs::listing::Item;
use reprisefs::netshare::mount::{self, Answer, Connecting, Credentials, Failed, Step};
use reprisefs::netshare::{self, Address, Problem, Snapshot};
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::netconnect::{self as nc, Login};

use crate::dialogs::Dialog;
use crate::icons::IconSlot;
use crate::place::{self, Found, Place};
use crate::{AfterRead, Explorer};

/// Connect to Server, kept while a connection is under way so it can show again between the
/// boxes it raises.
pub struct ConnectBox {
    pub form: Form,
    then: Then,
    /// The status unwrapped, wrapped again at each text size.
    status: String,
    pub(crate) icon: IconSlot,
}

/// What a connection is for: what happens in the folder it mounts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Then {
    #[default]
    Open,
    DiskUsage,
}

pub struct LoginBox {
    pub form: Form,
    pub host: String,
    /// The message unwrapped, wrapped again at each text size.
    message: String,
    /// The last password typed was wrong.
    retry: bool,
    pub(crate) icon: IconSlot,
}

pub(crate) struct Connection {
    /// `None` in a test.
    conn: Option<Connecting>,
    steps: Receiver<Step>,
    addr: Address,
    then: Then,
    /// Connect to Server, while the boxes it raises are up.
    connect: Option<ConnectBox>,
    /// Once mounted: the path the address leads to, and what is there.
    look: Option<(PathBuf, Job<Found>)>,
}

/// `text` wrapped to the boxes' message width at `ctx`'s text size, at most three lines.
fn wrapped(text: &str, ctx: &Ctx) -> Vec<String> {
    wrapped_to((nc::MSG_W, nc::MSG_LINES), text, ctx)
}

/// `text` wrapped to `width` design px at `ctx`'s text size, at most `most` lines.
fn wrapped_to((width, most): (i32, usize), text: &str, ctx: &Ctx) -> Vec<String> {
    let (forms, text) = (ctx.forms(), text.lines().filter(|l| !l.trim().is_empty()));
    let (width, px) = (forms.text.len(width), forms.fonts.size_px);
    let text = text.collect::<Vec<_>>().join("\n");
    reprisekit::text::wrap_capped(&ctx.text, &text, width, px, false, most)
}

fn slot(ctx: &mut Ctx, name: &str) -> IconSlot {
    let px = ctx.forms().text.len(32);
    IconSlot::chrome(&mut ctx.icons, &[name], px)
}

impl ConnectBox {
    fn open(address: &str, ctx: &mut Ctx) -> ConnectBox {
        let icon = slot(ctx, nc::CONNECT_ICON);
        let form = nc::connect_form(&wrapped(&nc::connect_message(), ctx), address, icon.icon());
        ConnectBox { form, then: Then::default(), status: String::new(), icon }
    }

    fn rewrap(&mut self, ctx: &Ctx) {
        self.form.set_lines("message", &wrapped(&nc::connect_message(), ctx));
        let room = (nc::STATUS_W, nc::STATUS_LINES);
        nc::set_status(&mut self.form, &wrapped_to(room, &self.status, ctx));
    }

    /// Shows `status`, greyed but for Cancel while `busy`.
    fn tell(&mut self, busy: bool, status: String, ctx: &Ctx) {
        nc::set_busy(&mut self.form, busy, &status);
        self.status = status;
        self.rewrap(ctx);
    }
}

impl LoginBox {
    fn open(l: &mount::Login, host: &str, ctx: &mut Ctx) -> LoginBox {
        let icon = slot(ctx, nc::LOGIN_ICON);
        let lines = wrapped(&l.message, ctx);
        let form = nc::login_form(
            &Login {
                lines: &lines,
                user: &l.user,
                asks_user: l.asks_user,
                domain: l.domain.as_deref(),
                remember: l.remember,
            },
            icon.icon(),
        );
        LoginBox { form, host: host.to_string(), message: l.message.clone(), retry: l.retry, icon }
    }

    /// Read as the box draws.
    pub(crate) fn set_caps_lock(&mut self, on: bool) {
        // One line: Caps Lock's note stands in for the wrong password's until it goes.
        let status = match (on, self.retry) {
            (true, _) => reprisekit::kit_tr!("caps-lock-on"),
            (false, true) => nc::wrong(),
            (false, false) => String::new(),
        };
        self.form.set_text(nc::STATUS, &status);
    }

    fn credentials(&self) -> Credentials {
        Credentials {
            user: self.form.edit_text(nc::USER).to_string(),
            domain: self.form.edit_text(nc::DOMAIN).to_string(),
            password: self.form.edit_text(nc::PASSWORD).to_string().into(),
            remember: self.form.checked(nc::REMEMBER) == Some(true),
        }
    }
}

/// What a question box asks about.
pub enum Asking {
    /// A server's question during a connection.
    Connection,
    /// Whether to drop what is still open on a share and unmount it.
    Disconnect(netshare::Share),
    /// Whether to drop what is still open on a phone or camera and eject it.
    Eject(reprisefs::portable::Device),
    /// Whether the file typed over takes this name, which ends as another type.
    NewEnding(crate::rename::Typed, String),
    /// Whether to drop the open sheet's changes and show this sheet.
    Discard(Box<crate::props_host::SheetRead>),
    /// Whether to open these many items.
    OpenMany(Vec<Item>, crate::Follow),
}

impl Asking {
    /// The button Enter presses among `n`: the last, Cancel, so Enter never accepts an unknown
    /// host key (gvfs makes its Cancel last), forces an unmount or takes a file its type.
    pub fn default_choice(&self, n: usize) -> usize {
        n.saturating_sub(1)
    }
}

/// The box title for a password asked by `host`.
pub fn login_title(host: &str) -> String {
    tr!("shares-login-title-connect-to-host", host = host)
}

/// Connect to Server's status line for `problem` connecting to `host`.
fn problem_text(problem: &Problem, host: &str) -> String {
    match problem {
        Problem::NoGio => tr!("shares-problem-no-gio"),
        Problem::UnknownHost => tr!("shares-problem-unknown-host", host = host),
        Problem::Unclear => tr!("shares-problem-unclear", host = host),
        Problem::Refused => tr!("shares-problem-refused", host = host),
        Problem::Denied => tr!("shares-problem-denied", host = host),
        Problem::NoAnswer => tr!("shares-problem-no-answer", host = host),
        Problem::NoFolder => tr!("shares-problem-no-folder"),
        Problem::Other(detail) => tr!("shares-problem-other", host = host, detail = detail),
    }
}

/// The box text for `problem` disconnecting a share, or opening or ejecting a device, `name`.
pub(crate) fn gio_problem_text(problem: &Problem, name: &str) -> String {
    match problem {
        Problem::NoGio => netshare::gio_missing(),
        Problem::UnknownHost | Problem::Unclear => tr!("gio-problem-unknown-host", name = name),
        Problem::Refused => tr!("gio-problem-refused", name = name),
        Problem::Denied => tr!("gio-problem-denied", name = name),
        Problem::NoAnswer => tr!("gio-problem-no-answer", name = name),
        Problem::NoFolder => tr!("gio-problem-no-folder", name = name),
        Problem::Other(detail) => tr!("gio-problem-other", name = name, detail = detail),
    }
}

impl Explorer {
    /// Take gvfs's mounted shares as they change, so Computer gains and loses a share mounted
    /// or unmounted anywhere.
    pub(crate) fn follow_shares(&mut self, wake: repriseapp::Waker) {
        let (poster, rx) = repriseapp::Poster::channel(wake);
        netshare::follow(move |snap| poster.send(snap));
        self.share_changes = Some(rx);
    }

    /// The latest shares `follow_shares` posted, if any arrived.
    pub(crate) fn poll_shares(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let snap = self.share_changes.as_ref()?.try_iter().last()?;
        Some(self.shares_changed(snap, ctx))
    }

    /// `p`'s title, a mounted share's folder by the share's name.
    pub(crate) fn title_of(&self, p: &Place) -> String {
        p.title_in(&self.shares.shares)
    }

    /// What the window shows, its caption and its item list's name: the search results, else
    /// the place, as one to search in a window opened to search it.
    pub(crate) fn view_name(&self) -> String {
        if let Some(caption) = self.search.caption(&self.shares.shares) {
            return caption;
        }
        let place = self.title_of(&self.place);
        match self.opened_to_search {
            true => crate::search::opened_caption(place),
            false => place,
        }
    }

    /// Drops a Disconnect or Eject anyway question, up or waiting, whose folder is among `gone`: a
    /// later mount at the same folder is another mount, which an old answer must not force.
    fn drop_force_questions(&mut self, gone: &[PathBuf]) {
        let stale = |d: &Dialog| match d {
            Dialog::Question { about: Asking::Disconnect(s), .. } => gone.contains(&s.path),
            Dialog::Question { about: Asking::Eject(d), .. } => {
                d.mount.as_ref().is_some_and(|m| gone.contains(m))
            }
            _ => false,
        };
        self.dialogs.withdraw(stale);
    }

    /// Takes gvfs's mounts, its phones and cameras named after their devices.
    pub(crate) fn shares_changed(&mut self, mut snap: Snapshot, ctx: &mut Ctx) -> Reply {
        reprisefs::portable::dress(&mut snap.shares, &self.portable);
        if snap == self.shares {
            return Reply::none();
        }
        let here = self.place.on_disk();
        let holds = |s: &netshare::Share| here.as_ref().is_some_and(|h| h.starts_with(&s.path));
        let gone: Vec<&netshare::Share> =
            (self.shares.shares.iter()).filter(|s| snap.share_at(&s.path).is_none()).collect();
        let new: Vec<&netshare::Share> =
            (snap.shares.iter()).filter(|s| self.shares.share_at(&s.path).is_none()).collect();
        let (left, arrived) = (gone.iter().any(|s| holds(s)), new.iter().any(|s| holds(s)));
        // A share's folder may stand as a plain folder where the walk to it went before it was
        // listed as a share (gvfs's folder, under Local Disk): that node is read again.
        let parents: BTreeSet<PathBuf> = (gone.iter().chain(&new))
            .filter_map(|s| s.path.parent().map(Path::to_path_buf))
            .collect();
        let gone: Vec<PathBuf> = gone.iter().map(|s| s.path.clone()).collect();
        self.drop_force_questions(&gone);
        netshare::note_names(&snap.shares);
        self.shares = snap;
        self.drive_mounts = place::drive_mounts(&self.drives, &self.shares.shares);
        self.refollow |= arrived;
        self.refill_tree_node(&Place::Computer, ctx);
        for p in &parents {
            self.refill_tree_node(&Place::from_path(p), ctx);
        }
        self.build_address(ctx, true);
        self.label_share_tabs();
        // A pinned share leads to its folder or its address.
        self.refill_favorites(ctx);
        if left {
            // The share's folder is gone; its parent is gvfs's own folder, not a place to land.
            return self.go(Place::Computer, ctx);
        }
        // gvfs's folder is its own FUSE mount, which no folder watch sees change.
        let lists_one = here.as_ref().is_some_and(|h| parents.contains(h));
        if self.place == Place::Computer || lists_one {
            return self.refresh(ctx);
        }
        // A share's root now has its name and Computer above it.
        self.refresh_chrome(ctx);
        Reply::redraw_all()
    }

    /// File > Connect to Server...: the box with the last address typed.
    pub(crate) fn open_connect(&mut self, ctx: &mut Ctx) -> Reply {
        if self.connection.is_some() {
            return Reply::none();
        }
        let b = ConnectBox::open(&self.last_server, ctx);
        self.raise(Dialog::Connect(Box::new(b)))
    }

    /// Connects to `text`, an address, showing Connect to Server while it does.
    pub(crate) fn connect_to(&mut self, text: &str, ctx: &mut Ctx) -> Reply {
        self.connect_then(text, Then::Open, ctx)
    }

    /// Disk Usage on the share at address `uri`, which connects first when it is not connected.
    pub(crate) fn share_usage(&mut self, uri: &str, ctx: &mut Ctx) -> Reply {
        match netshare::folder_of(uri, &self.shares.shares) {
            Some(dir) => crate::commands::disk_usage(dir),
            None => self.connect_then(uri, Then::DiskUsage, ctx),
        }
    }

    fn connect_then(&mut self, text: &str, then: Then, ctx: &mut Ctx) -> Reply {
        let Some(addr) = Address::parse(text) else {
            return Reply::none();
        };
        if self.dialog().is_some() || self.connection.is_some() {
            return Reply::none();
        }
        let mut b = ConnectBox { then, ..ConnectBox::open(&addr.uri(), ctx) };
        self.start_connection(addr, &mut b, ctx);
        self.raise(Dialog::Connect(Box::new(b)));
        // The address bar goes back to the place shown; the address is in the box.
        self.build_address(ctx, false);
        Reply::redraw_all()
    }

    fn start_connection(&mut self, addr: Address, b: &mut ConnectBox, ctx: &Ctx) {
        b.tell(true, tr!("shares-connecting-to-host", host = addr.host.as_str()), ctx);
        let (poster, rx) = repriseapp::Poster::channel(ctx.wake.clone());
        // A test presses Connect without running gio.
        let conn = (!cfg!(test)).then(|| {
            mount::connect(addr.clone(), crate::gio_mount::start, move |step| poster.post(step))
        });
        self.connection =
            Some(Connection { conn, steps: rx, addr, then: b.then, connect: None, look: None });
    }

    /// Connect to Server's and the password box's own events.
    pub(crate) fn connect_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let resized = matches!(ev, Event::Resized);
        let form = match self.dialogs.up_mut() {
            Some(Dialog::Connect(b)) => {
                if resized {
                    b.rewrap(ctx);
                }
                &mut b.form
            }
            Some(Dialog::Login(b)) => {
                if resized {
                    let lines = wrapped(&b.message, ctx);
                    b.form.set_lines("message", &lines);
                }
                &mut b.form
            }
            _ => return Reply::none(),
        };
        match repriseapp::keys::form_input(form, &ev, ctx) {
            Some(out) => self.connect_answered(out, ctx),
            None => Reply::none(),
        }
    }

    fn connect_answered(&mut self, out: form::Event, ctx: &mut Ctx) -> Reply {
        match (self.dialogs.up_mut(), out) {
            (Some(Dialog::Connect(b)), form::Event::Changed(_)) => {
                nc::follow(&mut b.form);
                Reply::redraw()
            }
            (Some(Dialog::Login(b)), form::Event::Changed(_)) => {
                nc::follow(&mut b.form);
                Reply::redraw()
            }
            (Some(_), form::Event::Pressed(form::CANCEL) | form::Event::Cancel) => {
                self.dismiss_up(ctx)
            }
            (Some(Dialog::Connect(b)), form::Event::Pressed(form::OK) | form::Event::Default) => {
                if b.form.enabled(form::OK) != Some(true) {
                    return Reply::none();
                }
                let typed = b.form.edit_text(nc::ADDRESS).trim().to_string();
                let Some(addr) = Address::parse(&typed) else {
                    b.tell(false, tr!("shares-connect-answered-that-is-not-a-server-address"), ctx);
                    return Reply::redraw();
                };
                self.last_server = match addr.password {
                    Some(_) => addr.uri(),
                    None => typed,
                };
                let Some(Dialog::Connect(mut b)) = self.take_up() else {
                    return Reply::none();
                };
                self.start_connection(addr, &mut b, ctx);
                match self.connect_behind_held(Dialog::Connect(b)) {
                    Some(connect) => {
                        self.put_back(connect);
                        Reply::redraw()
                    }
                    None => Reply::redraw_all(),
                }
            }
            (Some(Dialog::Login(b)), form::Event::Pressed(form::OK) | form::Event::Default) => {
                if b.form.enabled(form::OK) != Some(true) {
                    return Reply::none();
                }
                let creds = b.credentials();
                nc::set_busy(&mut b.form, true, &tr!("shares-connect-answered-connecting"));
                nc::wipe(&mut b.form);
                if let Some(c) = self.connection.as_ref().and_then(|c| c.conn.as_ref()) {
                    c.answer(Answer::Login(creds));
                }
                self.show_connect_again()
            }
            (_, form::Event::None) => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    /// The question box's answer: the index of the button pressed, `None` for Cancel.
    pub(crate) fn question_answered(&mut self, choice: Option<usize>, ctx: &mut Ctx) -> Reply {
        if let Some(Dialog::Question { about, .. }) = self.dialogs.up()
            && !matches!(about, Asking::Connection)
        {
            let Some(Dialog::Question { about, .. }) = self.take_up() else {
                return Reply::none();
            };
            let reply = match (choice, about) {
                (Some(0), Asking::Disconnect(share)) => self.unmount_share(share, true, ctx),
                (Some(0), Asking::Eject(d)) => self.eject_device(d, true, ctx),
                (Some(0), Asking::Discard(read)) => self.due_sheet(*read, None, ctx),
                (Some(0), Asking::OpenMany(items, to)) => self.open_items(items, to, ctx),
                (choice, Asking::NewEnding(typed, name)) => {
                    self.new_ending_answered(choice == Some(0), typed, name, ctx)
                }
                _ => Reply::none(),
            };
            return Reply { redraw_all: true, ..reply };
        }
        match (choice, &self.connection) {
            (Some(i), Some(c)) => {
                if let Some(conn) = &c.conn {
                    conn.answer(Answer::Choice(i));
                }
                self.show_connect_again()
            }
            _ => self.cancel_connection(),
        }
    }

    /// Whether the box up is Connect to Server showing a connection under way, which takes no
    /// input but Cancel.
    pub(crate) fn connecting_up(&self) -> bool {
        self.connection.is_some() && matches!(self.dialogs.up(), Some(Dialog::Connect(_)))
    }

    /// Connect to Server, still busy, back up while the connection goes on, or behind a held box
    /// waiting ([`Explorer::connect_behind_held`]).
    fn show_connect_again(&mut self) -> Reply {
        self.take_up();
        let connect = self.connection.as_mut().and_then(|c| c.connect.take());
        match connect.and_then(|b| self.connect_behind_held(Dialog::Connect(Box::new(b)))) {
            Some(connect) => self.raise(connect),
            None => Reply::redraw_all(),
        }
    }

    pub(crate) fn cancel_connection(&mut self) -> Reply {
        if let Some(conn) = self.connection.take().and_then(|c| c.conn) {
            conn.cancel();
        }
        self.take_connection_boxes();
        Reply::redraw_all()
    }

    /// Takes Connect to Server and the connection's password and question boxes, up or waiting;
    /// the Connect to Server box if there was one.
    fn take_connection_boxes(&mut self) -> Option<ConnectBox> {
        let ours = |d: &Dialog| {
            matches!(
                d,
                Dialog::Connect(_)
                    | Dialog::Login(_)
                    | Dialog::Question { about: Asking::Connection, .. }
            )
        };
        let up = self.take_up_if(ours);
        let mut connect = None;
        for d in up.into_iter().chain(self.dialogs.withdraw(ours)) {
            if let Dialog::Connect(b) = d {
                connect = Some(*b);
            }
        }
        connect
    }

    /// The connection's next prompt or its outcome, if one arrived.
    pub(crate) fn poll_connection(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let c = self.connection.as_ref()?;
        let reply = match &c.look {
            Some((at, look)) => {
                let (at, found) = (at.clone(), look.take()?);
                self.address_found(at, found, ctx)
            }
            None => {
                let step = c.steps.try_recv().ok()?;
                self.connection_step(step, ctx)
            }
        };
        self.answer_ends();
        Some(reply)
    }

    fn connection_step(&mut self, step: Step, ctx: &mut Ctx) -> Reply {
        let host = match &self.connection {
            Some(c) => c.addr.host.clone(),
            None => return Reply::none(),
        };
        // The prompt waits behind any other box up; the busy Connect to Server is kept for after.
        let shelve = |ex: &mut Explorer| {
            if let Some(b) = ex.take_connection_boxes()
                && let Some(c) = ex.connection.as_mut()
            {
                c.connect = Some(b);
            }
        };
        match step {
            Step::Login(l) => {
                shelve(self);
                let b = LoginBox::open(&l, &host, ctx);
                self.raise(Dialog::Login(Box::new(b)))
            }
            Step::Question(mut q) => {
                shelve(self);
                // A message box holds three buttons.
                q.choices.truncate(3);
                self.raise(Dialog::Question {
                    title: login_title(&host),
                    text: q.message,
                    choices: q.choices,
                    about: Asking::Connection,
                    focus: None,
                })
            }
            Step::Done(Ok(Some(at))) => {
                // The place says itself why it cannot be read.
                let there = |at: &Path| match at.metadata() {
                    Ok(m) => m.is_dir(),
                    Err(e) => !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
                };
                let place = Place::Folder(at.clone());
                let look = self.check_place(place, at.clone(), there, Place::Network, ctx);
                if let Some(c) = &mut self.connection {
                    c.look = Some((at, look));
                }
                Reply::none()
            }
            Step::Done(Ok(None)) => {
                let Some(c) = self.connection.take() else {
                    return Reply::none();
                };
                self.take_connection_boxes();
                let place = Place::Network(c.addr.uri());
                let reply = self.arrive(place.clone(), ctx);
                self.leave_address(place, reply, ctx)
            }
            Step::Done(Err(Failed::Error(e))) => {
                self.connection_failed(problem_text(&e, &host), ctx)
            }
            Step::Done(Err(Failed::Cancelled)) => self.cancel_connection(),
        }
    }

    /// Opens what was `found` at `at`, where the address leads, or says that nothing is there.
    fn address_found(&mut self, at: PathBuf, found: Found, ctx: &mut Ctx) -> Reply {
        if let Found::Missing | Found::NotHeld(_) | Found::Place(Place::Network(_)) = found {
            let shown = netshare::shown_path(&at);
            return self.connection_failed(repriseapp::navrow::panel::not_found(&shown), ctx);
        }
        let then = self.connection.take().map(|c| c.then).unwrap_or_default();
        self.take_connection_boxes();
        self.count_as_drive(&at);
        let (place, reply) = match found {
            Found::Place(place) if then == Then::Open => (place.clone(), self.go(place, ctx)),
            Found::File(it) if then == Then::Open => {
                (self.place.clone(), self.open_named(*it, ctx))
            }
            _ => (self.place.clone(), crate::commands::disk_usage(at)),
        };
        self.leave_address(place, reply, ctx)
    }

    /// The keyboard goes to the list once `place`, which `reply` came of going to, is listed.
    fn leave_address(&mut self, place: Place, reply: Reply, ctx: &mut Ctx) -> Reply {
        let leave = AfterRead::LeaveAddress(Some(self.touches));
        let listed = self.once_listed(place, leave, ctx);
        Reply { redraw_all: true, ..reply.and(listed) }
    }

    /// Ends the connection with `text` in Connect to Server, which takes another address.
    fn connection_failed(&mut self, text: String, ctx: &mut Ctx) -> Reply {
        let Some(c) = self.connection.take() else {
            return Reply::none();
        };
        let up = matches!(self.dialogs.up(), Some(Dialog::Connect(_)));
        let shown = self.take_connection_boxes();
        let mut b = (shown.or(c.connect))
            .unwrap_or_else(|| ConnectBox { then: c.then, ..ConnectBox::open(&c.addr.uri(), ctx) });
        b.tell(false, text, ctx);
        let b = Dialog::Connect(Box::new(b));
        // Up, it stays in its window; in place of the password box or a question it maps afresh.
        if up {
            self.put_back(b);
        } else {
            self.raise(b);
        }
        Reply::redraw_all()
    }

    /// Unmounts `share` on a job; an unforced unmount that fails as if in use asks before `force`
    /// drops what is open on it.
    pub(crate) fn unmount_share(
        &mut self,
        share: netshare::Share,
        force: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        self.drive_job(vec![share.path.clone()], None, ctx, move || {
            let done = netshare::unmount(&share.path, force);
            Box::new(move |ex, _, ctx| {
                let title = tr!("shares-problem-disconnecting", name = share.name.as_str());
                match done {
                    Ok(()) => Reply::none(),
                    Err(e) if !force && e.may_be_in_use() => {
                        let title = tr!("shares-disconnect-title", name = share.name.as_str());
                        let text = tr!("shares-disconnect-busy", name = share.name.as_str());
                        ex.raise(Dialog::Question {
                            title,
                            text,
                            choices: vec![
                                tr!("commandbar-disconnect"),
                                reprisekit::kit_tr!("cancel"),
                            ],
                            about: Asking::Disconnect(share),
                            focus: None,
                        })
                    }
                    Err(e) => {
                        let text = gio_problem_text(&e, &share.name);
                        ex.message_box(&title, text, ctx)
                    }
                }
            })
        })
    }

    /// Opens a server or share listed in the Network place: an address connects first, anything
    /// else gvfs lists (a workgroup) is listed in place.
    pub(crate) fn open_network(&mut self, uri: &str, ctx: &mut Ctx) -> Reply {
        match Address::parse(uri) {
            Some(_) => self.connect_to(uri, ctx),
            None => self.go(Place::Network(uri.to_string()), ctx),
        }
    }

    /// The address of the server or share selected in the Network place.
    pub(crate) fn selected_network(&self) -> Option<String> {
        if !matches!(self.place, Place::Network(_)) {
            return None;
        }
        let it = self.items.get(self.sv.selection.single()?)?;
        Some(it.path.to_string_lossy().into_owned())
    }

    /// The selected row is a mounted share.
    pub(crate) fn share_selected(&self, i: usize) -> bool {
        self.place == Place::Computer
            && (self.items.get(i))
                .is_some_and(|it| place::row_share(&self.shares.shares, it).is_some())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::Focus;
    use crate::commands::Command;
    use crate::tests::{test_ctx, test_explorer, window_at};
    use reprisebus::testsession::TestDir as _;
    use reprisekit::textedit::keysym;
    use std::sync::mpsc::Sender;

    /// An Explorer with a connection to `uri` under way whose steps the test sends.
    pub(crate) fn connecting(uri: &str, ctx: &mut Ctx) -> (Explorer, Sender<Step>) {
        let mut ex = test_explorer(Place::Computer, ctx);
        let steps = connect_in(&mut ex, uri, ctx);
        (ex, steps)
    }

    /// Starts a connection to `uri` in `ex`, Connect to Server up and busy; the test sends its
    /// steps.
    pub(crate) fn connect_in(ex: &mut Explorer, uri: &str, ctx: &mut Ctx) -> Sender<Step> {
        let addr = Address::parse(uri).expect("an address");
        let (tx, steps) = std::sync::mpsc::channel();
        let mut b = ConnectBox::open(&addr.uri(), ctx);
        nc::set_busy(&mut b.form, true, "Connecting to nas...");
        ex.raise(Dialog::Connect(Box::new(b)));
        let then = Then::default();
        ex.connection =
            Some(Connection { conn: None, steps, addr, then, connect: None, look: None });
        tx
    }

    /// Sends that the address was mounted and leads to `at`, and wakes `ex` until it dealt with it.
    fn land(ex: &mut Explorer, tx: &Sender<Step>, at: &Path, ctx: &mut Ctx) -> Reply {
        tx.send(Step::Done(Ok(Some(at.to_path_buf())))).expect("send");
        let mut reply = Reply::none();
        reprisebus::testbus::until("the connection ends", || {
            reply = std::mem::take(&mut reply).and(ex.poll_connection(ctx).unwrap_or_default());
            ex.connection.is_none()
        });
        reply
    }

    pub(crate) fn login(retry: bool) -> mount::Login {
        mount::Login {
            message: "Password required for share private on nas".into(),
            user: "alice".into(),
            asks_user: true,
            domain: Some(String::new()),
            retry,
            remember: nc::Remember::Offered,
        }
    }

    fn status(form: &Form) -> String {
        match form.control(nc::STATUS) {
            Some(form::Control::Label { text, .. }) => text.clone(),
            Some(form::Control::Lines(lines)) => lines.join(" "),
            _ => String::new(),
        }
    }

    #[test]
    fn a_password_request_raises_the_password_box_and_ok_brings_connect_back() {
        let mut ctx = test_ctx();
        let (mut ex, tx) = connecting("smb://nas/private", &mut ctx);
        tx.send(Step::Login(login(false))).unwrap();
        ex.poll_connection(&mut ctx);
        let Some(Dialog::Login(b)) = ex.dialogs.up_mut() else {
            panic!("the password box is up");
        };
        assert_eq!(login_title(&b.host), "Connect to nas");
        assert_eq!(b.form.edit_text(nc::USER), "alice");
        assert_eq!(status(&b.form), "");
        b.form.show_edit_text(nc::PASSWORD, "secret");
        ex.connect_answered(form::Event::Default, &mut ctx);
        let Some(Dialog::Connect(b)) = ex.dialog() else {
            panic!("Connect to Server is back while the server checks the password");
        };
        assert_eq!(b.form.enabled(form::OK), Some(false), "still busy");

        tx.send(Step::Login(login(true))).unwrap();
        ex.poll_connection(&mut ctx);
        for (caps, says) in [
            (false, nc::wrong()),
            (true, reprisekit::kit_tr!("caps-lock-on")),
            (false, nc::wrong()),
        ] {
            ex.show_caps_lock(caps);
            let Some(Dialog::Login(b)) = ex.dialog() else {
                panic!("asked again");
            };
            assert_eq!(status(&b.form), says);
            assert_eq!(b.form.edit_text(nc::PASSWORD), "", "the field starts empty");
        }
    }

    #[test]
    fn a_box_raised_over_the_password_box_waits_for_its_answer() {
        let mut ctx = test_ctx();
        let (mut ex, tx) = connecting("smb://nas/private", &mut ctx);
        tx.send(Step::Login(login(false))).unwrap();
        ex.poll_connection(&mut ctx);
        ex.message_box("Error Compressing", "The disk is full.", &mut ctx);
        assert!(matches!(ex.dialog(), Some(Dialog::Login(_))));

        ex.event(ex.dialog_win(), Event::CloseRequest, &mut ctx);
        assert!(ex.connection.is_none());
        assert!(
            matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if text == "The disk is full."),
            "the error box comes up after"
        );
    }

    #[test]
    fn a_failed_connection_says_why_in_connect_to_server_and_takes_another_address() {
        let mut ctx = test_ctx();
        let (mut ex, tx) = connecting("smb://nas/public", &mut ctx);
        tx.send(Step::Done(Err(Failed::Error(Problem::Refused)))).unwrap();
        let win = ex.dialog_win();
        ex.poll_connection(&mut ctx);
        assert!(ex.connection.is_none());
        assert_eq!(ex.dialog_win(), win);
        let Some(Dialog::Connect(b)) = ex.dialog() else {
            panic!("Connect to Server stays up");
        };
        assert_eq!(status(&b.form), "'nas' refused the connection.");
        assert_eq!([nc::ADDRESS, form::OK].map(|id| b.form.enabled(id)), [Some(true); 2]);
        assert_eq!(b.form.edit_text(nc::ADDRESS), "smb://nas/public");
    }

    #[test]
    fn a_long_connection_problem_is_shown_whole_in_a_taller_box() {
        let mut ctx = test_ctx();
        let (mut ex, tx) = connecting("smb://nas/public", &mut ctx);
        let height = |ex: &Explorer| ex.children()[0].size.1;
        let short = height(&ex);
        tx.send(Step::Done(Err(Failed::Error(Problem::NoGio)))).unwrap();
        ex.poll_connection(&mut ctx);
        let Some(Dialog::Connect(b)) = ex.dialog() else {
            panic!("Connect to Server stays up");
        };
        assert_eq!(status(&b.form), tr!("shares-problem-no-gio"));
        assert!(height(&ex) > short);
        let reason = wrapped_to((nc::STATUS_W, nc::STATUS_LINES), &"No answer\n".repeat(9), &ctx);
        assert_eq!(reason, ["No answer", "No answer", "No answer", "No answer..."]);
    }

    #[test]
    fn a_problem_names_its_server_or_device_and_keeps_gios_words_last() {
        let other = |why: &str| Problem::Other(why.into());
        for (text, want) in [
            (
                problem_text(&Problem::UnknownHost, "nosuchhost"),
                "Can't find the server 'nosuchhost'. Check the name and the network.",
            ),
            (problem_text(&other("Device busy"), "nas"), "Can't connect to 'nas' (Device busy)."),
            (gio_problem_text(&Problem::NoGio, "nas"), &netshare::gio_missing()),
            (gio_problem_text(&Problem::NoAnswer, "Pixel 9"), "'Pixel 9' did not answer."),
            (
                gio_problem_text(&other("Input/output error"), "Pixel 9"),
                "Something went wrong with 'Pixel 9' (Input/output error).",
            ),
        ] {
            assert_eq!(text, want);
        }
    }

    #[test]
    fn a_question_raises_a_box_with_one_button_per_choice() {
        let mut ctx = test_ctx();
        let (mut ex, tx) = connecting("sftp://box/", &mut ctx);
        tx.send(Step::Question(mount::Question {
            message: "The identity of box is unknown.".into(),
            choices: vec!["Log In Anyway".into(), "Cancel Login".into()],
        }))
        .unwrap();
        ex.poll_connection(&mut ctx);
        let Some(Dialog::Question { title, choices, .. }) = ex.dialog() else {
            panic!("the question is up");
        };
        assert_eq!(title, "Connect to box");
        assert_eq!(choices, &["Log In Anyway", "Cancel Login"]);
        assert_eq!(Asking::Connection.default_choice(choices.len()), 1);
        ex.question_answered(Some(0), &mut ctx);
        assert!(matches!(ex.dialog(), Some(Dialog::Connect(_))));
        ex.question_answered(None, &mut ctx);
        assert!(ex.dialog().is_none() && ex.connection.is_none(), "Cancel ends it");
    }

    #[test]
    fn a_mounted_share_opens_its_folder_and_a_server_lists_its_shares() {
        let mut ctx = test_ctx();
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut ex, tx) = connecting("smb://nas/public", &mut ctx);
        land(&mut ex, &tx, dir.path(), &mut ctx);
        assert!(ex.dialog().is_none());
        assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));

        let (mut ex, tx) = connecting("smb://nas", &mut ctx);
        tx.send(Step::Done(Ok(None))).unwrap();
        ex.poll_connection(&mut ctx);
        assert_eq!(ex.place, Place::Network("smb://nas/".into()));
        assert_eq!(ex.place.title(), "nas");
        assert_eq!(ex.place.parent_in(&[]), Some(Place::network()));
    }

    #[test]
    fn an_address_opens_what_it_names_on_the_share_or_says_that_it_is_not_there() {
        use std::os::unix::fs::PermissionsExt;
        let mut ctx = test_ctx();
        let dir = tempfile::tempdir().expect("tempdir");
        let share = dir.folder("gvfs/smb-share:server=nas,share=public");
        share.folder("Letters");
        share.file("trains.txt", "x");
        let empty_zip = [&b"PK\x05\x06"[..], &[0; 18]].concat();
        share.file("c.zip", empty_zip);
        let locked = share.folder("locked");
        let mode = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(&locked, mode).expect("chmod");
        let open = |name: &str, ctx: &mut Ctx| {
            let (mut ex, tx) = connecting(&format!("smb://nas/public/{name}"), ctx);
            ex.app_index = crate::tests::opener_index();
            let reply = land(&mut ex, &tx, &share.join(name), ctx);
            (ex, reply)
        };
        for (name, place) in [
            ("Letters", Place::Folder(share.join("Letters"))),
            ("c.zip", Place::Archive(share.join("c.zip"), PathBuf::new())),
            // Its view says why it cannot be read.
            ("locked/in", Place::Folder(locked.join("in"))),
        ] {
            let (mut ex, _) = open(name, &mut ctx);
            crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.place == place);
            assert!(ex.dialog().is_none(), "{name}");
        }

        let (ex, reply) = open("trains.txt", &mut ctx);
        assert_eq!(reply.spawn, [["opener".into(), share.join("trains.txt").into_os_string()]]);
        assert!(ex.dialog().is_none() && ex.place == Place::Computer);

        for name in ["gone.txt", "gone/x.txt", "c.zip/gone"] {
            let (ex, _) = open(name, &mut ctx);
            let Some(Dialog::Connect(b)) = ex.dialog() else {
                panic!("Connect to Server takes another address than {name}");
            };
            let want =
                format!("Cannot find 'public on nas/{name}'. Check the spelling and try again.");
            assert_eq!(b.status, want);
            assert_eq!(b.form.enabled(form::OK), Some(true));
            assert_eq!(ex.place, Place::Computer);
        }
    }

    #[test]
    fn a_share_just_connected_is_not_walked_to_through_local_disk() {
        // A share opens before gvfs lists it.
        let mut ctx = test_ctx();
        let dir = tempfile::tempdir().expect("tempdir");
        let gvfs = dir.path().join("gvfs");
        let share = gvfs.join("smb-share:server=nas,share=public");
        let letters = share.folder("Letters");
        let (mut ex, tx) = connecting("smb://nas/public/Letters", &mut ctx);
        land(&mut ex, &tx, &letters, &mut ctx);
        let here = Place::Folder(letters);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.place == here && ex.filling.is_empty());
        for (dir, title) in [
            (share.clone(), "public on nas"),
            (gvfs.join("sftp:host=nas,port=2242,user=ann"), "ann on nas"),
            (dir.path().join("sftp:host=nas"), "sftp:host=nas"),
        ] {
            assert_eq!(ex.title_of(&Place::Folder(dir)), title);
        }
        let picked = |ex: &Explorer| (ex.tree.selected.as_ref()).and_then(|p| ex.place_of(p));
        assert_eq!(picked(&ex), Some(Place::Computer));
        assert_eq!(ex.tree_path_of(&Place::Folder(gvfs)), None);

        let snap = Snapshot {
            gio: true,
            shares: vec![netshare::Share {
                name: "public on nas".into(),
                icon: "folder-remote".into(),
                path: share,
                backend: "smb-share".into(),
                host: "nas".into(),
            }],
        };
        ex.shares_changed(snap, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            picked(ex) == Some(here.clone()) && ex.filling.is_empty()
        });
    }

    #[test]
    fn a_share_is_named_alike_on_its_tab_and_in_the_search_box() {
        let mut ctx = test_ctx();
        let dir = tempfile::tempdir().expect("tempdir");
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let snap = Snapshot {
            gio: true,
            shares: vec![netshare::Share {
                name: "public on nas".into(),
                icon: "folder-remote".into(),
                path: dir.path().to_path_buf(),
                backend: "smb-share".into(),
                host: "nas".into(),
            }],
        };
        ex.shares_changed(snap, &mut ctx);
        assert_eq!(ex.navrow.search.cue_label(), "Search public on nas");
        assert_eq!(ex.tabs.strip.labels, ["public on nas"]);

        ex.new_tab(&mut ctx);
        ex.go(Place::Computer, &mut ctx);
        ex.shares_changed(Snapshot::default(), &mut ctx);
        assert_eq!(
            ex.tabs.strip.labels,
            ["public on nas", "Computer"],
            "the tab behind keeps its name after Disconnect"
        );
    }

    #[test]
    fn a_pinned_share_opens_while_connected_and_connects_after() {
        let mut ctx = test_ctx();
        let dir = tempfile::tempdir().expect("tempdir");
        let share = dir.folder("gvfs/smb-share:server=nas,share=public");
        let file = dir.path().join("bookmarks");
        let mut ex = test_explorer(Place::Computer, &mut ctx);
        let pins = reprisefs::pins::Pins::start_at(file.clone(), || {});
        pins.wait_first(std::time::Duration::from_secs(5));
        ex.pins = Some(pins);
        ex.shares.shares = vec![netshare::Share {
            name: "public on nas".into(),
            icon: "folder-remote".into(),
            path: share.clone(),
            backend: "smb-share".into(),
            host: "nas".into(),
        }];
        ex.set_pinned(&share, true);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| !ex.pinned().is_empty());
        assert_eq!(
            std::fs::read_to_string(&file).expect("the bookmarks"),
            "smb://nas/public public on nas\n"
        );
        let row = |ex: &Explorer| {
            let s = crate::pane::pinned(&ex.pinned(), &ex.shares.shares);
            (s.rows[0].text.clone(), s.rows[0].cmd.clone())
        };
        let (name, cmd) = row(&ex);
        assert_eq!(name, "public on nas");
        ex.run(cmd, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.place == Place::Folder(share.clone()));

        ex.shares_changed(Snapshot::default(), &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.place == Place::Computer);
        let (name, cmd) = row(&ex);
        assert_eq!(name, "public on nas");
        ex.run(cmd, &mut ctx);
        let up = matches!(ex.dialog(), Some(Dialog::Connect(b))
            if b.form.edit_text(nc::ADDRESS) == "smb://nas/public");
        assert!(up, "it connects");
        assert_eq!(ex.place, Place::Computer);
    }

    /// The one row of server `smb://nas/`'s list: its share "public", not connected.
    fn listing_a_share(ctx: &mut Ctx) -> Explorer {
        let mut ex = test_explorer(Place::Network("smb://nas/".into()), ctx);
        ex.items = vec![place::network_item(&netshare::browse::Entry {
            name: "public".into(),
            kind: netshare::browse::Kind::Share,
            uri: "smb://nas/public".into(),
        })];
        ex.sv.selection.set_only(Some(0));
        ex
    }

    #[test]
    fn a_share_in_a_servers_list_is_pinned_by_its_address() {
        let mut ctx = test_ctx();
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("bookmarks");
        let mut ex = listing_a_share(&mut ctx);
        let pins = reprisefs::pins::Pins::start_at(file.clone(), || {});
        pins.wait_first(std::time::Duration::from_secs(5));
        ex.pins = Some(pins);
        ex.run(crate::commands::Command::Pin(true), &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| !ex.pinned().is_empty());
        let written = std::fs::read_to_string(&file).expect("the bookmarks");
        assert_eq!(written, "smb://nas/public\n");
        let mut waits = repriseapp::iconjobs::IconWaits::default();
        let menu = ex.item_menu_state(0, &mut waits, &mut ctx);
        assert_eq!(menu.facts.pinned, Some(true));
    }

    #[test]
    fn disk_usage_on_a_share_connects_and_counts_the_share() {
        let mut ctx = test_ctx();
        let dir = tempfile::tempdir().expect("tempdir");
        let at = dir.folder("gvfs/smb-share:server=nas,share=public");
        let usage = vec!["reprise-diskusage".into(), at.clone().into_os_string()];
        let mut ex = listing_a_share(&mut ctx);
        let steps = |ex: &mut Explorer| {
            let (tx, steps) = std::sync::mpsc::channel();
            ex.connection.as_mut().expect("connecting").steps = steps;
            tx
        };
        let r = ex.run(Command::DiskUsage, &mut ctx);
        assert!(r.spawn.is_empty() && matches!(ex.dialog(), Some(Dialog::Connect(_))));
        steps(&mut ex).send(Step::Done(Err(Failed::Error(Problem::Refused)))).expect("send");
        let r = ex.poll_connection(&mut ctx).expect("a step");
        assert!(r.spawn.is_empty() && matches!(ex.dialog(), Some(Dialog::Connect(_))));
        ex.connect_answered(form::Event::Default, &mut ctx);
        let tx = steps(&mut ex);
        let r = land(&mut ex, &tx, &at, &mut ctx);
        assert_eq!(r.spawn, std::slice::from_ref(&usage));
        assert!(ex.dialog().is_none());
        assert_eq!(ex.place, Place::Network("smb://nas/".into()));

        ex.shares.shares = vec![netshare::Share {
            name: "public on nas".into(),
            icon: "folder-remote".into(),
            path: at,
            backend: "smb-share".into(),
            host: "nas".into(),
        }];
        assert_eq!(ex.run(Command::DiskUsage, &mut ctx).spawn, [usage]);
    }

    #[test]
    fn a_middle_click_on_a_share_not_connected_connects_and_opens_no_tab() {
        let mut ctx = test_ctx();
        let mut ex = listing_a_share(&mut ctx);
        ex.sv.entries = vec![reprisekit::controls::shellview::Entry {
            name: "public".into(),
            is_dir: true,
            ..Default::default()
        }];
        let cell = ex.view_layout(ex.layout(&ctx).view, &ctx).cells[0];
        ex.middle_press(cell.x + 24, cell.y + 10, &mut ctx);
        assert!(matches!(ex.dialog(), Some(Dialog::Connect(_))));
        assert_eq!(ex.tabs.list.len(), 1);
    }

    #[test]
    fn a_share_not_connected_offers_what_its_address_can_do() {
        use reprisekit::controls::menu::MenuItem;
        let mut ctx = test_ctx();
        let mut ex = listing_a_share(&mut ctx);
        let enabled = |ex: &mut Explorer, ctx: &mut Ctx, cmd: Command| {
            let state = ex.item_menu_state(0, &mut repriseapp::iconjobs::IconWaits::default(), ctx);
            let menu = crate::menus::item_menu(&state, crate::menus::ItemKind::Folder, &[], &[]);
            (menu.items().iter().enumerate()).any(|(i, it)| {
                matches!(it, MenuItem::Entry { enabled: true, .. }) && menu.command(&[i]) == cmd
            })
        };
        for cmd in [Command::OpenInNewTab, Command::Pin(true), Command::DiskUsage] {
            assert!(enabled(&mut ex, &mut ctx, cmd.clone()), "{cmd:?}");
        }
        for cmd in [Command::Copy, Command::Properties, Command::Cut] {
            assert!(!enabled(&mut ex, &mut ctx, cmd.clone()), "{cmd:?}");
        }
        assert!(ex.run(Command::Copy, &mut ctx).copy_files.is_none());
        ex.run(Command::Properties, &mut ctx);
        assert!(ex.dialog().is_none());
        ex.run(Command::OpenInNewTab, &mut ctx);
        assert!(matches!(ex.dialog(), Some(Dialog::Connect(_))));
        assert_eq!(ex.tabs.list.len(), 1);

        let mut ex = listing_a_share(&mut ctx);
        ex.items[0].path = "smb://nas/".into();
        assert!(enabled(&mut ex, &mut ctx, Command::Pin(true)));
        assert!(!enabled(&mut ex, &mut ctx, Command::DiskUsage));
    }

    #[test]
    fn a_pinned_server_connects_before_it_lists_its_shares() {
        use reprisefs::pins::Target;
        let mut ctx = test_ctx();
        let go = Place::of_target(&Target::Uri("smb://nas".into()), &[]);
        let connects_to = |ex: &Explorer| match ex.dialog() {
            Some(Dialog::Connect(b)) => Some(b.form.edit_text(nc::ADDRESS).to_string()),
            _ => None,
        };
        let mut ex = test_explorer(Place::Computer, &mut ctx);
        ex.run(crate::commands::Command::GoTo(go.clone()), &mut ctx);
        assert_eq!(connects_to(&ex).as_deref(), Some("smb://nas/"));
        assert_eq!(ex.place, Place::Computer);

        let mut ex = test_explorer(Place::Computer, &mut ctx);
        ex.open_in_new_tab(go.clone(), &mut ctx);
        assert_eq!(connects_to(&ex).as_deref(), Some("smb://nas/"));
        assert_eq!(ex.tabs.list.len(), 1);

        let mut ex = test_explorer(Place::Computer, &mut ctx);
        let (_shares, job) = repriseapp::listjob::Job::pair();
        ex.reading = Some(crate::Reading::new((go.clone(), false, 1), 0, job));
        assert!(!ex.awaits_server(&go), "its shares are being read");

        let mut ex = test_explorer(Place::Computer, &mut ctx);
        (ex.place, ex.unread) = (go.clone(), None);
        assert!(!ex.awaits_server(&go), "its shares are shown");
        ex.unread = Some(place::Unread::Failed);
        ex.go(go, &mut ctx);
        assert_eq!(connects_to(&ex).as_deref(), Some("smb://nas/"));
    }

    #[test]
    fn the_list_has_the_keyboard_once_a_typed_share_is_listed() {
        let mut ctx = test_ctx();
        let dir = tempfile::tempdir().expect("tempdir");
        let mut ex = test_explorer(Place::Computer, &mut ctx);
        let connected = |ex: &mut Explorer, ctx: &mut Ctx| {
            enter_address(ex, "smb://nas/share", ctx);
            assert!(ex.focus == Focus::Address);
            let (tx, steps) = std::sync::mpsc::channel();
            ex.connection.as_mut().expect("connecting").steps = steps;
            land(ex, &tx, dir.path(), ctx);
        };
        connected(&mut ex, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        assert!(ex.focus == Focus::View && !ex.navrow.crumbs.editing());
        // The address of the share already shown.
        connected(&mut ex, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        assert!(ex.focus == Focus::View);
    }

    #[test]
    fn a_key_before_a_typed_share_is_listed_keeps_the_keyboard_in_the_address() {
        for typed in [false, true] {
            let mut ctx = test_ctx();
            let dir = tempfile::tempdir().expect("tempdir");
            let place = Place::Folder(dir.path().to_path_buf());
            let mut ex = test_explorer(Place::Computer, &mut ctx);
            ex.run(crate::commands::Command::AddressFocus, &mut ctx);
            let read = ex.reader(place.clone(), &ctx);
            let (answer, gate) = std::sync::mpsc::channel::<()>();
            ex.reading = Some(crate::Reading::new(
                (place.clone(), ex.folders.show_hidden, ctx.icons.scale()),
                0,
                repriseapp::listjob::Job::spawn(None, move || {
                    gate.recv().ok();
                    read()
                }),
            ));
            ex.once_listed(place.clone(), AfterRead::LeaveAddress(Some(ex.touches)), &mut ctx);
            assert!(ex.focus == Focus::Address, "till the folder is listed");
            if typed {
                let end = crate::tests::key_in(keysym::END);
                ex.event(repriseapp::MAIN, Event::Key(end), &mut ctx);
            }
            answer.send(()).expect("send");
            crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.place == place);
            assert_eq!(ex.focus == Focus::Address, typed);
        }
    }

    #[test]
    fn a_box_raised_after_a_connection_lands_waits_behind_a_held_box() {
        // A connection that lands opens no box of its own, so a later box of the wake must wait.
        let mut ctx = test_ctx();
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut ex, tx) = connecting("smb://nas/public", &mut ctx);
        let meter = std::sync::Arc::new(reprisefs::progress::Meter::default());
        let job = reprisefs::progress::Asked::new(meter);
        ex.ask_failed(job, "Error Copying File or Folder", "x".into(), &mut ctx);
        land(&mut ex, &tx, dir.path(), &mut ctx);
        ex.message_box("Explorer", "x", &mut ctx);
        assert!(ex.holds_a_job(), "the failure box is up");
    }

    #[test]
    fn computer_lists_a_mounted_share_and_drops_it_when_unmounted() {
        let (mut ctx, mut ex) = window_at(test_ctx(), Place::Computer);
        let share = netshare::Share {
            name: "public on nas".into(),
            icon: "folder-remote".into(),
            path: "/run/user/1000/gvfs/smb-share:server=nas,share=public".into(),
            backend: "smb-share".into(),
            host: "nas".into(),
        };
        let snap = Snapshot { gio: true, shares: vec![share.clone()] };
        ex.shares_changed(snap, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            ex.items.iter().any(|it| it.path == share.path)
        });
        let i = ex.items.iter().position(|it| it.path == share.path).unwrap();
        assert!(ex.share_selected(i));
        assert!(ex.drive_mounts.contains(&share.path), "Up from the share is Computer");
        assert_eq!(
            Place::Folder(share.path.clone()).parent_in(&ex.drive_mounts),
            Some(Place::Computer)
        );
        ex.shares_changed(Snapshot::default(), &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            !ex.items.iter().any(|it| it.path == share.path)
        });
    }

    /// Types `text` into the Address field and presses Enter, which opens Connect to Server.
    fn enter_address(ex: &mut Explorer, text: &str, ctx: &mut Ctx) {
        let key = |sym: u32, utf8: Option<String>| {
            repriseapp::KeyInput::pressed(sym, utf8.as_deref(), repriseapp::Mods::default())
        };
        ex.run(crate::commands::Command::AddressFocus, ctx);
        for ch in text.chars() {
            ex.key(key(ch as u32, Some(ch.to_string())), ctx);
        }
        ex.key(key(keysym::RETURN, None), ctx);
        assert!(matches!(ex.dialog(), Some(Dialog::Connect(_))), "Connect to Server is up");
    }

    #[test]
    fn a_cancelled_or_failed_connection_leaves_the_address_naming_the_place() {
        let (mut ctx, mut ex) = window_at(test_ctx(), Place::Computer);
        let here = Place::Computer.address_in(&[]);
        enter_address(&mut ex, "smb://nas/share", &mut ctx);
        assert_eq!(ex.address.text(), here, "the address is in the box");
        ex.cancel_connection();
        assert_eq!(ex.address.text(), here, "cancelled");

        enter_address(&mut ex, "smb://nas/share", &mut ctx);
        let (tx, steps) = std::sync::mpsc::channel();
        ex.connection.as_mut().expect("connecting").steps = steps;
        tx.send(Step::Done(Err(Failed::Error(Problem::Refused)))).unwrap();
        ex.poll_connection(&mut ctx);
        assert!(matches!(ex.dialog(), Some(Dialog::Connect(_))), "it says why");
        assert_eq!(ex.address.text(), here);
    }

    #[test]
    fn a_force_question_defaults_to_cancel_and_goes_with_its_share() {
        let (mut ctx, mut ex) = window_at(test_ctx(), Place::Computer);
        let share = netshare::Share {
            name: "public on nas".into(),
            icon: "folder-remote".into(),
            path: "/run/user/1000/gvfs/smb-share:server=nas,share=public".into(),
            backend: "smb-share".into(),
            host: "nas".into(),
        };
        let about = Asking::Disconnect(share.clone());
        assert_eq!(about.default_choice(2), 1, "Enter presses Cancel");
        let snap = Snapshot { gio: true, shares: vec![share.clone()] };
        ex.shares_changed(snap.clone(), &mut ctx);
        ex.raise(Dialog::Question {
            title: "Disconnect public on nas".into(),
            text: String::new(),
            choices: vec!["Disconnect".into(), "Cancel".into()],
            about,
            focus: None,
        });
        ex.shares_changed(snap, &mut ctx);
        assert!(ex.dialogs.up().is_some(), "still mounted: the question stays");
        ex.shares_changed(Snapshot::default(), &mut ctx);
        assert!(
            !matches!(ex.dialogs.up(), Some(Dialog::Question { .. })),
            "the share went: its question goes too"
        );
    }
}
