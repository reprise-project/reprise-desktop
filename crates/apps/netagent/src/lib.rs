//! reprise-netagent: NetworkManager's secret agent for one logind session. When a connection the
//! user starts needs a key nobody stored, NetworkManager asks the agents of the user; this one
//! asks in a box, and hands every request it may not box on to the next agent.
//!
//! No main window: the process lives for the session, and each request that gets a box opens a
//! modal one, one at a time; the rest queue. Each box is a new window, so the next one never takes
//! over the focus a closed one had.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("netagent");

mod agent;
mod dict;
mod model;
mod need;
mod wifi;

use std::collections::HashMap;
use std::sync::mpsc::Receiver;

use repriseapp::keys::{form_clipboard, form_input};
use repriseapp::oneshot;
use repriseapp::{App, Child, Ctx, Event, Reply, WinId};
use reprisekit::access::Tree;
use reprisekit::controls::form;
use reprisekit::controls::hosted::Hosted;
use reprisekit::look::Paint;
use reprisekit::raster::Canvas;
use reprisekit::theme::TextUnits;
use reprisekit::tr;
use zeroize::Zeroizing;

use agent::Msg;
use model::{Answer, Id, Replies, Requests};
use wifi::WifiBox;

/// The window of request `id`'s box.
fn box_win(id: Id) -> WinId {
    repriseapp::window_id(id as usize)
}

#[derive(Default)]
struct NetAgent {
    msgs: Option<Receiver<Msg>>,
    requests: Requests,
    /// Each pending request's reply channel, by id.
    waiting: HashMap<Id, async_channel::Sender<Answer>>,
    /// The box and the request it shows.
    shown: Option<(Id, WifiBox)>,
    /// The text size the box opened at.
    units: TextUnits,
    /// A box closed since the last reply: the pastes it asked for must not reach the next one.
    ended: bool,
    /// The system bus closed: the program ends.
    closed: bool,
}

impl NetAgent {
    fn handle(&mut self, m: Msg) {
        let replies = match m {
            Msg::Get { ask, done } => {
                self.waiting.insert(ask.id, done);
                self.requests.get(ask)
            }
            Msg::Cancel(key) => self.requests.cancel(&key),
            Msg::CancelAll => self.requests.cancel_all(),
            Msg::Expired(id) => {
                self.waiting.remove(&id);
                self.requests.expired(id)
            }
            Msg::Facts(facts) => self.requests.session(facts),
            Msg::Closed => {
                self.closed = true;
                self.requests.cancel_all()
            }
        };
        self.send(replies);
    }

    fn send(&mut self, replies: Replies) {
        for (id, answer) in replies {
            if let Some(done) = self.waiting.remove(&id) {
                let _ = done.try_send(answer);
            }
        }
    }

    /// Closes the box whose request ended, and opens one for the request now open.
    fn sync_box(&mut self, ctx: &mut Ctx) {
        let open = self.requests.open().map(|a| a.id);
        if self.shown.as_ref().map(|(id, _)| *id) == open {
            return;
        }
        if self.shown.take().is_some() {
            self.ended = true;
        }
        let Some(ask) = self.requests.open() else {
            return;
        };
        let forms = ctx.forms();
        let (px, width) = (forms.fonts.size_px, forms.text.len(wifi::INTRO_W));
        let intro = wifi::intro(&ask.network, ask.again);
        let lines = reprisekit::text::wrap(&ctx.text, &intro, width, px);
        let icon = ctx.icons.get(wifi::ICON_NAME, 32);
        let b = WifiBox::new(wifi::title(&ask.network), &lines, icon, ask.secret);
        self.shown = Some((ask.id, b));
        self.units = forms.text;
    }

    fn wake(&mut self) {
        while let Some(m) = self.msgs.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.handle(m);
        }
    }

    fn box_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some((_, b)) = self.shown.as_mut() else {
            if let Event::Pasted(text) = ev {
                drop(Zeroizing::new(text));
            }
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => wifi::Outcome::Cancel,
            Event::Pasted(text) => {
                let ev = b.form.paste(text);
                b.event(ev)
            }
            ev => match form_input(&mut b.form, &ev, ctx) {
                Some(ev) => b.event(ev),
                None => return Reply::none(),
            },
        };
        let answer = match out {
            wifi::Outcome::None => return Reply::none(),
            wifi::Outcome::Redraw => return Reply::redraw(),
            wifi::Outcome::Connect(key) => Answer::Secret(key),
            wifi::Outcome::Cancel => Answer::UserCanceled,
        };
        let replies = self.requests.answered(answer);
        self.send(replies);
        Reply::redraw_all()
    }
}

impl App for NetAgent {
    fn title(&self) -> String {
        tr!("netagent-title")
    }

    fn app_id(&self) -> String {
        "reprise.netagent".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        self.shown
            .as_ref()
            .map_or((wifi::CLIENT_W, 160), |(_, b)| self.units.size(b.size))
    }

    fn children(&self) -> Vec<Child> {
        self.shown
            .iter()
            .map(|(id, b)| Child {
                id: box_win(*id),
                title: b.title.clone(),
                size: self.units.size(b.size),
                fixed: true,
                modal: true,
            })
            .collect()
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        match agent::start(waker) {
            Some(rx) => {
                self.msgs = Some(rx);
                repriseapp::Start::Continue
            }
            None => repriseapp::Start::Exit(0),
        }
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let shown = self.shown.as_ref().map(|(id, _)| box_win(*id));
        let mut reply = match (win, ev) {
            (_, Event::Wake) => {
                self.wake();
                Reply {
                    quit: self.closed,
                    ..Reply::redraw_all()
                }
            }
            (win, ev) if Some(win) == shown => {
                let field = self.shown.as_ref().and_then(|(_, b)| b.form.focused_edit());
                let clip = form_clipboard(field, &ev);
                self.box_event(ev, ctx).with_clipboard(clip)
            }
            (_, Event::Pasted(text)) => {
                drop(Zeroizing::new(text));
                Reply::none()
            }
            (_, Event::CloseRequest) => Reply::redraw(),
            _ => Reply::none(),
        };
        let before = self.shown.as_ref().map(|(id, _)| *id);
        self.sync_box(ctx);
        if self.shown.as_ref().map(|(id, _)| *id) != before {
            reply = Reply::redraw_all();
        }
        reply.drop_pastes |= std::mem::take(&mut self.ended);
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        c.fill_rect(c.bounds(), forms.colors.button_face);
        if let Some((id, b)) = &self.shown
            && win == box_win(*id)
        {
            let paint = Paint {
                s: 1,
                ..forms.paint()
            };
            form::draw(c, &ctx.text, &paint, &b.form, true, forms.fonts.size_px);
        }
    }
}

impl repriseapp::Extended for NetAgent {
    fn hidden(&self) -> bool {
        true
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        if let Some((id, b)) = &self.shown
            && win == box_win(*id)
        {
            let px = b.form.units().px(ctx.base_px());
            oneshot::access_form(&b.form, tree, &ctx.text, px);
        }
    }

    fn popup(&mut self, win: WinId, _: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        let (_, b) = self.shown.as_mut().filter(|(id, _)| win == box_win(*id))?;
        Some(Box::new(&mut b.form))
    }

    /// Every request ends with AgentCanceled, so NetworkManager asks the next agent.
    fn emergency(&mut self) {
        self.shown = None;
        let replies = self.requests.cancel_all();
        self.send(replies);
        agent::unregister();
    }
}

/// A crash leaves no core, which would hold the keys typed into the box. Not `PR_SET_DUMPABLE`:
/// that hides `/proc/<pid>/exe`, which the compositor reads to know its own programs.
fn no_core_dumps() {
    let none = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: setrlimit reads the struct it is given and nothing else.
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &none) } != 0 {
        log::warn!(
            "cannot turn off core dumps: {}",
            std::io::Error::last_os_error()
        );
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(_args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    no_core_dumps();
    repriseapp::run(Box::new(NetAgent::default())).unwrap_or_else(|e| e.exit());
}
