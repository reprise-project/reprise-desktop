//! reprise-netagent: NetworkManager's secret agent for one logind session. When a connection
//! needs a key NetworkManager doesn't keep, it asks the agents of the user; this one answers from
//! the keyring, else asks in a box, and hands every request it may not box on to the next agent.
//! It keeps the agent-owned keys in the keyring: those typed in a box, and those NetworkManager
//! saves.
//!
//! No main window: the process lives for the session, and each request that gets a box opens a
//! modal one, one at a time; the rest queue. Each box is a new window, so the next one never takes
//! over the focus a closed one had. A box takes the focus as it maps (`device-prompt`) only while
//! this session's network program still expects its connection and the request has just come
//! ([`model::TAG_WITHIN`]); any other maps behind the focused window. A slow activation can map
//! a box while the user types elsewhere, so every box is armed ([`form::Form::set_armed`]). An
//! autoconnect that needs a box gets a balloon instead, whose click starts the connection as the
//! user's ([`balloon`]).

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("netagent");

mod agent;
mod answered;
mod balloon;
mod dict;
#[cfg(test)]
mod fakesecrets;
mod keyring;
mod model;
mod need;
mod remember;
mod seen_shared;
mod statefile;
mod unproven;
mod vpn;
mod vpnbox;
mod wgbox;
mod wifi;
mod wireguard;

use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use repriseapp::keys::{form_clipboard, form_holds_back, form_input};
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
use need::Asked;
use vpnbox::VpnBox;
use wgbox::WgBox;
use wifi::WifiBox;

/// `s` as plain text of at most `max` characters, the last kept "..." when cut, its control
/// characters spaces except a newline where `lines` keeps them, and the characters text never
/// draws ([`reprisekit::text::invisible`]) dropped.
pub(crate) fn shown(s: &str, max: usize, lines: bool) -> String {
    let plain: String = s
        .chars()
        .filter(|c| !reprisekit::text::invisible(*c))
        .map(|c| match c {
            '\n' if lines => '\n',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let plain = plain.trim();
    match plain.char_indices().nth(max) {
        None => plain.to_owned(),
        Some(_) => {
            let kept: String = plain.chars().take(max - 3).collect();
            format!("{}...", kept.trim_end())
        }
    }
}

/// The most lines a box's intro or note wraps to.
const INTRO_LINES: usize = 6;

/// The window of request `id`'s box.
fn box_win(id: Id) -> WinId {
    repriseapp::window_id(id as usize)
}

/// The open box.
enum Prompt {
    Wifi(WifiBox),
    WireGuard(WgBox),
    Vpn(VpnBox),
}

/// What a box made of a form event.
enum Step {
    None,
    Redraw,
    Answer(Answer),
}

impl Prompt {
    fn form(&self) -> &form::Form {
        match self {
            Prompt::Wifi(b) => &b.form,
            Prompt::WireGuard(b) => &b.form,
            Prompt::Vpn(b) => &b.form,
        }
    }

    fn form_mut(&mut self) -> &mut form::Form {
        match self {
            Prompt::Wifi(b) => &mut b.form,
            Prompt::WireGuard(b) => &mut b.form,
            Prompt::Vpn(b) => &mut b.form,
        }
    }

    fn size(&self) -> (i32, i32) {
        match self {
            Prompt::Wifi(b) => b.size,
            Prompt::WireGuard(b) => b.size,
            Prompt::Vpn(b) => b.size,
        }
    }

    fn title(&self) -> &str {
        match self {
            Prompt::Wifi(b) => &b.title,
            Prompt::WireGuard(b) => &b.title,
            Prompt::Vpn(b) => &b.title,
        }
    }

    fn set_caps_lock(&mut self, on: bool) {
        match self {
            Prompt::Wifi(b) => b.set_caps_lock(on),
            Prompt::WireGuard(b) => b.set_caps_lock(on),
            Prompt::Vpn(b) => b.set_caps_lock(on),
        }
    }

    /// Clears the box's secrets and says why: the Enter or Connect click came after keys the
    /// arm dropped ([`form::Form::take_retype`]).
    fn retyped(&mut self) {
        match self {
            Prompt::Wifi(b) => b.retyped(),
            Prompt::WireGuard(b) => b.retyped(),
            Prompt::Vpn(b) => b.retyped(),
        }
    }

    fn event(&mut self, ev: form::Event) -> Step {
        if self.form_mut().take_retype() {
            self.retyped();
            return Step::Redraw;
        }
        match self {
            Prompt::Wifi(b) => match b.event(ev) {
                wifi::Outcome::None => Step::None,
                wifi::Outcome::Redraw => Step::Redraw,
                wifi::Outcome::Connect(values, remember) => {
                    Step::Answer(Answer::Secrets { values, remember })
                }
                wifi::Outcome::Cancel => Step::Answer(Answer::UserCanceled),
            },
            Prompt::WireGuard(b) => match b.event(ev) {
                wgbox::Outcome::None => Step::None,
                wgbox::Outcome::Redraw => Step::Redraw,
                wgbox::Outcome::Connect(values, remember) => {
                    Step::Answer(Answer::Secrets { values, remember })
                }
                wgbox::Outcome::Cancel => Step::Answer(Answer::UserCanceled),
            },
            Prompt::Vpn(b) => match b.event(ev) {
                vpnbox::Outcome::None => Step::None,
                vpnbox::Outcome::Redraw => Step::Redraw,
                vpnbox::Outcome::Connect(values) => Step::Answer(Answer::Secrets {
                    values,
                    remember: false,
                }),
                vpnbox::Outcome::Cancel => Step::Answer(Answer::UserCanceled),
            },
        }
    }
}

#[derive(Default)]
struct NetAgent {
    msgs: Option<Receiver<Msg>>,
    requests: Requests,
    /// Each pending request's reply channel, by id.
    waiting: HashMap<Id, async_channel::Sender<Answer>>,
    /// The box and the request it shows.
    shown: Option<(Id, Prompt)>,
    /// The connections this session expects, shared with the agent's bus threads.
    expected: agent::Shared,
    /// The shown box takes the focus as it maps.
    tagged: bool,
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
        let icon_px = forms.text.len(wifi::ICON.width);
        let wrap =
            |s: &str| reprisekit::text::wrap_capped(&ctx.text, s, width, px, false, INTRO_LINES);
        let note = |what| {
            (ask.remember.greyed)
                .map(|g| wrap(&remember::note(g, what)))
                .unwrap_or_default()
        };
        let title = wifi::title(&ask.network);
        let mut b = match &ask.asked {
            Asked::One(secret) => {
                let intro = wifi::intro(&ask.network, &ask.identity, *secret, ask.again);
                let mut lines = wrap(&intro);
                if ask.wps {
                    lines.extend(wrap(&wifi::wps()));
                }
                let names = wifi::icon_names(ask.wired, *secret);
                let icon = names.iter().find_map(|n| ctx.icons.get(n, icon_px));
                let mut note = note(wifi::what(*secret));
                if *secret == need::Secret::MacsecCak {
                    note.extend(wrap(&wifi::macsec_note()));
                }
                let b = WifiBox::new(title, &lines, icon, *secret, ask.remember, &note);
                Prompt::Wifi(b)
            }
            Asked::Tls(secrets) => {
                let lines = wrap(&wifi::tls_intro(&ask.network, secrets, ask.again));
                let icon = ctx.icons.get(wifi::icon_name(ask.wired), icon_px);
                let fields = wifi::tls_fields(secrets);
                let note = note(fields.first().map_or("pin", |f| wifi::what(f.secret)));
                let b = WifiBox::with_fields(title, &lines, icon, fields, ask.remember, &note);
                Prompt::Wifi(b)
            }
            Asked::WireGuard(fields) => {
                let lines = wrap(&wgbox::intro(&ask.network, fields, ask.again));
                let icon = ctx.icons.get(wgbox::ICON_NAME, icon_px);
                let note = note(remember::keys(fields.len()));
                Prompt::WireGuard(WgBox::new(title, &lines, icon, fields, ask.remember, &note))
            }
            Asked::Vpn(asked) => {
                let lines =
                    vpnbox::intro_lines(&ctx.text, asked, &ask.network, ask.again, width, px);
                let icon = ctx.icons.get(vpnbox::ICON_NAME, icon_px);
                let title = vpnbox::title(asked, &ask.network);
                Prompt::Vpn(VpnBox::new(title, &lines, icon, asked))
            }
        };
        b.form_mut().set_armed();
        b.form_mut().consent_focused(Instant::now());
        self.tagged = agent::lock(&self.expected).tags(ask, Instant::now());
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
            if let Event::Pasted(text) | Event::PastedPrimary(text) = ev {
                drop(Zeroizing::new(text));
            }
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => Step::Answer(Answer::UserCanceled),
            Event::Pasted(text) | Event::PastedPrimary(text) => {
                let ev = b.form_mut().paste(text);
                b.event(ev)
            }
            ev => match form_input(b.form_mut(), &ev, ctx) {
                Some(ev) => b.event(ev),
                None => return Reply::none(),
            },
        };
        let answer = match out {
            Step::None => return Reply::none(),
            Step::Redraw => return Reply::redraw(),
            Step::Answer(a) => a,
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
            .map_or((wifi::CLIENT_W, 160), |(_, b)| self.units.size(b.size()))
    }

    fn children(&self) -> Vec<Child> {
        self.shown
            .iter()
            .map(|(id, b)| Child {
                id: box_win(*id),
                title: b.title().to_owned(),
                size: self.units.size(b.size()),
                fixed: true,
                modal: true,
            })
            .collect()
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        match agent::start(waker) {
            Some((rx, expected)) => {
                self.msgs = Some(rx);
                self.expected = expected;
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
                let field = self
                    .shown
                    .as_ref()
                    .and_then(|(_, b)| b.form().focused_edit());
                let clip = form_clipboard(field, &ev);
                self.box_event(ev, ctx).with_clipboard(clip)
            }
            (_, Event::Pasted(text) | Event::PastedPrimary(text)) => {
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
        if let Some((id, b)) = &mut self.shown
            && win == box_win(*id)
        {
            b.set_caps_lock(repriseapp::caps_lock());
            let paint = Paint {
                s: 1,
                ..forms.paint()
            };
            form::draw(c, &ctx.text, &paint, b.form(), true, forms.fonts.size_px);
        }
    }
}

impl repriseapp::Extended for NetAgent {
    fn hidden(&self) -> bool {
        true
    }

    /// A box is a dialog of its own, with no Minimize: NetworkManager waits on it.
    fn caption(&self, _win: WinId) -> repriseapp::Caption {
        repriseapp::Caption::Fixed
    }

    fn holds_back(&mut self, win: WinId, ev: &Event) -> bool {
        let b = self.shown.as_mut().filter(|(id, _)| win == box_win(*id));
        b.is_some_and(|(_, b)| form_holds_back(b.form_mut(), ev))
    }

    fn device_prompt(&self, win: WinId) -> bool {
        self.tagged
            && self
                .shown
                .as_ref()
                .is_some_and(|(id, _)| win == box_win(*id))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        if let Some((id, b)) = &self.shown
            && win == box_win(*id)
        {
            let px = b.form().units().px(ctx.base_px());
            oneshot::access_form(b.form(), tree, &ctx.text, px);
        }
    }

    fn popup(&mut self, win: WinId, _: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        let (_, b) = self.shown.as_mut().filter(|(id, _)| win == box_win(*id))?;
        Some(Box::new(b.form_mut()))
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
    let ran = {
        let _dialogs = vpn::dialog::KillLive;
        repriseapp::run(Box::new(NetAgent::default()))
    };
    ran.unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Ask, Facts, Key, TAG_WITHIN};
    use repriseapp::Extended;
    use std::time::Duration;

    fn ctx() -> Ctx {
        Ctx {
            theme: reprisekit::theme::Theme::default(),
            text: reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default())
                .into(),
            icons: reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            caret_on: true,
            size: (wifi::CLIENT_W, 160),
            maximized: false,
            origin: (0, 0),
            wake: repriseapp::Waker::noop(),
            heads: Default::default(),
            want_tick: Default::default(),
            output_size: None,
            tool_frames: Vec::new(),
            at_pick: false,
            text_size: 100,
        }
    }

    /// An expected request `id` for connection `uuid`'s Wi-Fi key, come at `at`.
    fn get(app: &mut NetAgent, id: Id, uuid: &str, at: Instant) {
        get_asked(app, id, uuid, at, Asked::One(need::Secret::Psk));
    }

    fn get_asked(app: &mut NetAgent, id: Id, uuid: &str, at: Instant, asked: Asked) {
        let ask = Ask {
            id,
            key: Key {
                path: format!("/c/{id}"),
                setting: "802-11-wireless-security".into(),
            },
            uuid: uuid.into(),
            network: uuid.into(),
            identity: String::new(),
            asked,
            again: false,
            wps: false,
            wired: false,
            expected: true,
            at,
            remember: Default::default(),
        };
        let (done, _) = async_channel::bounded(1);
        app.handle(Msg::Get { ask, done });
    }

    /// `ev` to the open box as the host hands it on: past its arm first.
    fn deliver(app: &mut NetAgent, ctx: &mut Ctx, ev: Event) {
        let win = box_win(app.shown.as_ref().expect("a box is open").0);
        if !app.holds_back(win, &ev) {
            app.event(win, ev, ctx);
        }
    }

    fn press(app: &mut NetAgent, ctx: &mut Ctx, sym: u32, ch: Option<char>) {
        let k = repriseapp::KeyInput {
            sym,
            utf8: ch.map(String::from),
            mods: Default::default(),
            edit: ch.map(|c| reprisekit::textedit::EditKey::Insert(c.into())),
        };
        deliver(app, ctx, Event::Key(k));
    }

    fn typed(app: &mut NetAgent, ctx: &mut Ctx, s: &str) {
        for c in s.chars() {
            press(app, ctx, c as u32, Some(c));
        }
    }

    fn enter(app: &mut NetAgent, ctx: &mut Ctx) {
        press(app, ctx, reprisekit::textedit::keysym::RETURN, None);
    }

    /// The open box's arm, as if it got the keyboard [`form::CONSENT_ARM`] ago.
    fn arm_passed(app: &mut NetAgent, ctx: &mut Ctx) {
        let (_, b) = app.shown.as_mut().unwrap();
        b.form_mut()
            .consent_focused(Instant::now() - form::CONSENT_ARM);
        deliver(app, ctx, Event::Tick);
    }

    fn box_text(app: &NetAgent, id: &str) -> String {
        app.shown
            .as_ref()
            .unwrap()
            .1
            .form()
            .edit_text(id)
            .to_owned()
    }

    fn status(app: &NetAgent) -> Vec<String> {
        match app
            .shown
            .as_ref()
            .unwrap()
            .1
            .form()
            .item("status")
            .map(|i| &i.control)
        {
            Some(form::Control::Lines(l)) => l.clone(),
            _ => panic!("the status is lines"),
        }
    }

    /// A session someone sees, in front of its seat.
    fn seen(app: &mut NetAgent) {
        let facts = Facts {
            locked: false,
            active: true,
            in_front: true,
            view: None,
        };
        app.handle(Msg::Facts(Some(facts)));
    }

    /// A Wi-Fi box open for a connect just started, focused as it maps.
    fn focused_box() -> (Ctx, NetAgent) {
        let (mut ctx, mut app) = (ctx(), NetAgent::default());
        seen(&mut app);
        get(&mut app, 1, "u-1", Instant::now());
        app.sync_box(&mut ctx);
        deliver(&mut app, &mut ctx, Event::Focus(true));
        (ctx, app)
    }

    #[test]
    fn keys_typed_as_the_box_takes_the_keyboard_never_land_in_it() {
        let (mut ctx, mut app) = focused_box();
        typed(&mut app, &mut ctx, "hunter22");
        enter(&mut app, &mut ctx);
        assert_eq!(box_text(&app, "key"), "", "no key lands");
        assert_eq!(
            app.shown.as_ref().map(|(id, _)| *id),
            Some(1),
            "nor answers"
        );
        let pasted = Event::Pasted("hunter22".into());
        assert!(app.holds_back(box_win(1), &pasted), "nor takes a paste");
        arm_passed(&mut app, &mut ctx);
        typed(&mut app, &mut ctx, "y");
        assert_eq!(box_text(&app, "key"), "y");
    }

    #[test]
    fn a_box_waits_again_each_time_it_gets_the_keyboard() {
        let (mut ctx, mut app) = (ctx(), NetAgent::default());
        seen(&mut app);
        let waited = Instant::now() - TAG_WITHIN - Duration::from_secs(1);
        get(&mut app, 1, "u-1", waited);
        app.sync_box(&mut ctx);
        assert!(!app.device_prompt(box_win(1)), "the box maps behind");
        arm_passed(&mut app, &mut ctx);
        deliver(&mut app, &mut ctx, Event::Focus(true));
        typed(&mut app, &mut ctx, "x");
        assert_eq!(
            box_text(&app, "key"),
            "",
            "focused later, it waits from then"
        );
        arm_passed(&mut app, &mut ctx);
        typed(&mut app, &mut ctx, "a");
        deliver(&mut app, &mut ctx, Event::Focus(false));
        deliver(&mut app, &mut ctx, Event::Focus(true));
        typed(&mut app, &mut ctx, "b");
        assert_eq!(
            box_text(&app, "key"),
            "a",
            "and again after another window had it"
        );
    }

    #[test]
    fn enter_after_keys_typed_before_the_box_was_ready_clears_the_key_and_says_so() {
        let (mut ctx, mut app) = focused_box();
        typed(&mut app, &mut ctx, "hun");
        arm_passed(&mut app, &mut ctx);
        typed(&mut app, &mut ctx, "ter22");
        enter(&mut app, &mut ctx);
        assert_eq!(
            app.shown.as_ref().map(|(id, _)| *id),
            Some(1),
            "nothing goes out"
        );
        assert_eq!(box_text(&app, "key"), "");
        assert_eq!(
            status(&app),
            [tr!("netagent-retype", what = wifi::what(need::Secret::Psk))]
        );
        typed(&mut app, &mut ctx, "h");
        assert_eq!(
            status(&app),
            [tr!("netagent-psk-rule")],
            "the note goes as the key is typed again"
        );
        typed(&mut app, &mut ctx, "unter22");
        enter(&mut app, &mut ctx);
        assert!(app.shown.is_none(), "the next Enter answers");
    }

    /// Each box kind open and still waiting, and after an Enter that followed dropped keys (the
    /// Wi-Fi box under Caps Lock, the VPN box keeping its user name), in Classic, Blue and Glass at
    /// scale 1 and 2.
    #[test]
    fn the_armed_boxes_pin_their_pixels_in_every_look() {
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let asked = |kind| match kind {
            "wifi" => Asked::One(need::Secret::Psk),
            "wireguard" => Asked::WireGuard(vec![wireguard::Field::Private]),
            "macsec" => Asked::One(need::Secret::MacsecCak),
            "card" => Asked::Tls(vec![
                (need::Secret::KeyPassword, None),
                (
                    need::Secret::CardPin {
                        object: need::CardObject::Key,
                        phase2: false,
                    },
                    Some("Card".to_owned()),
                ),
            ]),
            _ => {
                let row = |key: &str, label: &str, value: &str, secret| vpn::Row {
                    key: key.into(),
                    label: label.into(),
                    value: Zeroizing::new(value.into()),
                    secret,
                };
                Asked::Vpn(vpn::Asked {
                    rows: vec![
                        row("user", "User name", "alice", false),
                        row("password", "Password", "", true),
                    ],
                    ..Default::default()
                })
            }
        };
        let mut got = Vec::new();
        for kind in ["wifi", "card", "macsec", "wireguard", "vpn"] {
            for (look, i) in [
                ("Classic", Interface::Classic),
                ("Blue", Interface::Blue),
                ("Glass", Interface::Glass),
            ] {
                for retyped in [false, true] {
                    let mut ctx = ctx();
                    ctx.theme = reprisekit::theme::Theme {
                        access_keys: true,
                        ..reprisekit::interfaces::theme_for(i)
                    };
                    ctx.text = reprisekit::text::TextRenderer::load(&ctx.theme.fonts).into();
                    let mut app = NetAgent::default();
                    seen(&mut app);
                    get_asked(&mut app, 1, "Office", Instant::now(), asked(kind));
                    app.sync_box(&mut ctx);
                    if retyped {
                        deliver(&mut app, &mut ctx, Event::Focus(true));
                        typed(&mut app, &mut ctx, "x");
                        arm_passed(&mut app, &mut ctx);
                        typed(&mut app, &mut ctx, "y");
                        enter(&mut app, &mut ctx);
                    }
                    let (_, b) = app.shown.as_mut().unwrap();
                    b.set_caps_lock(retyped);
                    let state = if retyped { "retyped" } else { "waiting" };
                    for s in [1, 2] {
                        let (w, h) = app.units.size(b.size());
                        let mut c = Canvas::with_scale(w as u32, h as u32, s);
                        let forms = ctx.forms();
                        c.fill_rect(c.bounds(), forms.colors.button_face);
                        let px = forms.fonts.size_px;
                        form::draw(&mut c, &ctx.text, &forms.paint(), b.form(), true, px);
                        got.push((
                            format!("{kind} {state} {look} {s}"),
                            reprisekit::pins::fnv(&c),
                        ));
                    }
                }
            }
        }
        let file = reprisekit::crate_dir!().join("tests/pins/armed.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    #[test]
    fn a_box_that_waited_behind_another_opens_behind_the_focused_window() {
        let (mut ctx, mut app) = (ctx(), NetAgent::default());
        let now = Instant::now();
        let facts = Facts {
            locked: false,
            active: true,
            in_front: true,
            view: None,
        };
        agent::lock(&app.expected).facts = Some(facts);
        app.handle(Msg::Facts(Some(facts)));
        for uuid in ["u-1", "u-2"] {
            agent::lock(&app.expected).expect(uuid, now);
        }
        get(&mut app, 1, "u-1", now);
        let waited = now
            .checked_sub(TAG_WITHIN + Duration::from_secs(1))
            .unwrap();
        get(&mut app, 2, "u-2", waited);
        get(&mut app, 3, "u-3", now);
        app.sync_box(&mut ctx);
        assert!(app.device_prompt(box_win(1)), "box 1 takes the focus");

        let replies = app.requests.answered(Answer::UserCanceled);
        app.send(replies);
        app.sync_box(&mut ctx);
        assert_eq!(app.shown.as_ref().map(|(id, _)| *id), Some(2));
        assert!(!app.device_prompt(box_win(2)), "box 2 came too late");

        let replies = app.requests.answered(Answer::UserCanceled);
        app.send(replies);
        app.sync_box(&mut ctx);
        assert_eq!(app.shown.as_ref().map(|(id, _)| *id), Some(3));
        assert!(
            !app.device_prompt(box_win(3)),
            "box 3's connection is no longer expected"
        );
    }

    #[test]
    fn a_box_fetches_its_icon_at_the_text_size_and_has_no_minimize() {
        let (mut ctx, mut app) = (ctx(), NetAgent::default());
        ctx.text_size = 200;
        let theme = ctx.icons.theme();
        let icons = [32, 64]
            .map(|px| {
                (
                    "network-wireless".to_owned(),
                    px,
                    Some(Canvas::new(px as u32, px as u32)),
                )
            })
            .into();
        ctx.icons.put_icons(&theme, icons);
        let facts = Facts {
            locked: false,
            active: true,
            in_front: true,
            view: None,
        };
        app.handle(Msg::Facts(Some(facts)));
        get(&mut app, 1, "u-1", Instant::now());
        app.sync_box(&mut ctx);
        let (_, b) = app.shown.as_ref().expect("the box opened");
        let width = match b.form().item("icon").map(|i| &i.control) {
            Some(form::Control::Picture {
                canvas: Some(c), ..
            }) => c.width,
            _ => 0,
        };
        assert_eq!(width, 64, "a 32 px icon at 100% text is 64 px at 200%");
        assert_eq!(app.caption(box_win(1)), repriseapp::Caption::Fixed);
    }

    #[test]
    fn a_tls_box_has_a_key_password_row_and_a_pin_row_per_card() {
        use need::{CardObject, Secret};
        let (mut ctx, mut app) = (ctx(), NetAgent::default());
        let facts = Facts {
            locked: false,
            active: true,
            in_front: true,
            view: None,
        };
        app.handle(Msg::Facts(Some(facts)));
        let pin = |object, card: &str| {
            let pin = Secret::CardPin {
                object,
                phase2: false,
            };
            (pin, Some(card.to_owned()))
        };
        let asked = Asked::Tls(vec![
            (Secret::KeyPassword, None),
            pin(CardObject::ClientCert, "A"),
            pin(CardObject::CaCert, "A"),
            pin(CardObject::Key, "B"),
        ]);
        get_asked(&mut app, 1, "u-1", Instant::now(), asked);
        app.sync_box(&mut ctx);
        let (_, b) = app.shown.as_mut().expect("the box opened");
        let edits = (b.form().items.iter())
            .filter(|i| matches!(i.control, form::Control::Edit { .. }))
            .count();
        assert_eq!(edits, 3);
        for (id, text) in [("key", "pw"), ("key1", "1111"), ("key2", "2222")] {
            b.form_mut().focus_id(id);
            for c in text.chars() {
                let ev = b.form_mut().key(form::Key::Char(c));
                b.event(ev);
            }
        }
        let Step::Answer(Answer::Secrets { values, .. }) = b.event(form::Event::Default) else {
            panic!("Connect answers");
        };
        let values: Vec<&str> = values.iter().map(|v| v.as_str()).collect();
        assert_eq!(values, ["pw", "1111", "1111", "2222"]);
    }
}
