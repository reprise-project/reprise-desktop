//! A click on the pinned folder of a share that is not connected connects it and opens the folder.
//! What it says and asks are boxes over the dialog, which stays as it was until then.

use std::sync::OnceLock;
use std::sync::mpsc::Receiver;

use reprisefs::netshare::Address;
use reprisefs::netshare::mount::{self, Answer, Connecting, Failed};
use reprisefs::places::DialogPlace;
use reprisekit::controls::filedlg::FileDlg;
use reprisekit::controls::form::Form;
use reprisekit::controls::netconnect as nc;

use super::{Host, Pending, Step, Then, WARNING_ICON};
use crate::filebox::LOGIN_BOX;
use crate::oneshot::MsgBox;
use crate::sharelogin::{self, LoginBox};
use crate::{Child, Ctx, Event, Reply};

static MOUNT: OnceLock<mount::Start> = OnceLock::new();

/// Without it the pin of a share that is not connected is grey, as in the portal: the program that
/// asked for that dialog could close it under a half typed password, and get the rest of the keys.
pub fn connect_shares(start: mount::Start) {
    MOUNT.get_or_init(|| start);
}

/// The share that a click on tile `p` connects.
pub(super) fn connects_to(p: &DialogPlace) -> Option<(Address, mount::Start)> {
    Some((p.unconnected()?, *MOUNT.get()?))
}

/// Dropping it ends the connection.
pub(super) struct Connection {
    /// `None` in a test.
    conn: Option<Connecting>,
    pub(super) steps: Receiver<mount::Step>,
    host: String,
    /// Up in place of the box that waits.
    login: Option<LoginBox>,
}

impl Connection {
    fn answer(&self, a: Answer) {
        if let Some(c) = &self.conn {
            c.answer(a);
        }
    }
}

impl Host {
    /// Connects to the share that tile `i` pins a folder of.
    pub(super) fn connect(&mut self, dlg: &mut FileDlg, i: usize) -> Step {
        let tiles = self.tiles();
        let Some((addr, start)) = tiles.get(i).and_then(connects_to) else {
            return Step::None;
        };
        // The press lit the pin, whose folder is not the one shown yet.
        dlg.set_place_folders(self.place_folders(&tiles));
        let host = addr.host.clone();
        let msg = MsgBox::ask(sharelogin::title(&host), sharelogin::connecting(&host), None)
            .buttons(vec![reprisekit::kit_tr!("cancel")], 0);
        self.ask.ask(msg, Pending::new(nc::CONNECT_ICON, Then::Connect));
        let (poster, steps) = crate::Poster::channel(crate::waker());
        let conn =
            (!cfg!(test)).then(|| mount::connect(addr, start, move |step| poster.post(step)));
        self.connection = Some(Connection { conn, steps, host, login: None });
        Step::Redraw
    }

    /// Takes the connection's prompts and its outcome: true when one arrived, for the box up may
    /// be another in the same window.
    pub(crate) fn land_connection(&mut self, ctx: &mut Ctx) -> bool {
        let mut landed = false;
        while let Some(c) = &mut self.connection
            && let Ok(step) = c.steps.try_recv()
        {
            landed = true;
            c.login = None;
            let title = sharelogin::title(&c.host);
            match step {
                mount::Step::Login(l) => {
                    let mut b = LoginBox::open(&l, &c.host, ctx);
                    // It comes up by itself, a while after the click.
                    b.form.set_armed();
                    c.login = Some(b);
                }
                mount::Step::Question(mut q) => {
                    // A message box holds three buttons. Enter presses the last, gvfs's Cancel.
                    q.choices.truncate(3);
                    let last = q.choices.len().saturating_sub(1);
                    let msg = MsgBox::ask(title, q.message, None).buttons(q.choices, last).armed();
                    self.ask.ask_ahead(msg, Pending::new(WARNING_ICON, Then::Choose));
                }
                mount::Step::Done(done) => {
                    let host = std::mem::take(&mut c.host);
                    self.end_connection();
                    match done {
                        Ok(Some(dir)) => self.read_instead(dir),
                        Err(Failed::Error(e)) => {
                            self.tell(&title, sharelogin::problem_text(&e, &host));
                        }
                        // A server alone has no tile.
                        Ok(None) | Err(Failed::Cancelled) => {}
                    }
                }
            }
        }
        landed
    }

    /// Button `button` of the server's question, None for Escape or the close box.
    pub(super) fn chosen(&mut self, button: Option<usize>) {
        match (button, &self.connection) {
            (Some(i), Some(c)) => c.answer(Answer::Choice(i)),
            _ => self.end_connection(),
        }
    }

    pub(super) fn end_connection(&mut self) {
        self.connection = None;
        self.ask.withdraw(|p| matches!(p.then, Then::Connect | Then::Choose));
    }

    pub(super) fn login(&mut self) -> Option<&mut LoginBox> {
        self.connection.as_mut()?.login.as_mut()
    }

    pub(super) fn login_child(&self, ctx: &Ctx) -> Option<Child> {
        let b = self.connection.as_ref()?.login.as_ref()?;
        Some(Child::modal(LOGIN_BOX, b.title(), ctx.forms().text.size(b.design_size())))
    }

    /// The password box's form as it is drawn and read.
    pub(crate) fn login_form(&mut self) -> Option<&mut Form> {
        let b = self.login()?;
        b.set_caps_lock(crate::caps_lock());
        Some(&mut b.form)
    }

    pub(crate) fn login_event(&mut self, ev: &Event, ctx: &Ctx) -> Reply {
        let Some(b) = self.login() else {
            return Reply::none();
        };
        if *ev == Event::Resized {
            b.rewrap(ctx);
        }
        let out = crate::keys::dialog_input(&mut b.form, ev, ctx);
        match b.answered(out) {
            sharelogin::Answer::None => Reply::none(),
            sharelogin::Answer::Redraw => Reply::redraw(),
            sharelogin::Answer::Cancel => {
                self.end_connection();
                Reply::redraw_all()
            }
            sharelogin::Answer::Login(login) => {
                if let Some(c) = &mut self.connection {
                    c.login = None;
                    c.answer(Answer::Login(login));
                }
                Reply::redraw_all()
            }
        }
    }
}
