//! xdg-activation-v1. A trusted token focuses the window; any other only flags
//! the taskbar button. Trust is stamped at mint ([`Trust`]), or granted by [`Raises`]. A token
//! raises a window only until the user turns to another program ([`token_raises`], [`Turns`]),
//! except a client's token for a first map by another program than the minter ([`Minter`]), a
//! launched process, which keeps the token's whole lifetime since a slow launch needs it.

use std::time::{Duration, Instant};

use smithay::{
    input::Seat,
    reexports::wayland_server::{
        Client, DisplayHandle, Resource, backend::ClientId, protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Serial},
    wayland::xdg_activation::{
        XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
    },
};

use crate::compositor::State;
use crate::fsjobs::Queue;
use reprisebus::mutex::lock;
use reprisefs::apps::{AppId, DesktopId};

const TOKEN_LIFETIME: Duration = Duration::from_secs(30);

/// The most live tokens one client holds; Smithay drops a token `token_created` refuses.
const TOKENS_PER_CLIENT: usize = 32;

/// Logical px on either axis that the second tap of a finger may miss the first by.
const SAME_SPOT: f64 = 30.0;

/// Why a token is trusted, stamped at mint with [`Turns::count`] then.
#[derive(Debug)]
enum Trust {
    /// Reprise minted it for the user's own act (a launch, a tray click, a notification action) or
    /// for a process the keyboard's holder started; it raises a window while the count is `turns`.
    Reprise { turns: u64 },
    /// A client's token minted on the user's input.
    Input { turns: u64, minter: Option<Minter> },
}

/// The program behind a connection: the connection, its process and its Flatpak app. Another
/// connection of the same process or the same Flatpak app is the same program; an unsandboxed
/// helper process is not.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Minter {
    client: ClientId,
    pid: Option<i32>,
    app: Option<String>,
}

impl Minter {
    pub(crate) fn same_program(&self, other: &Minter) -> bool {
        self.client == other.client || self.runs_as(other.pid, other.app.as_deref())
    }

    /// Whether process `pid`, of Flatpak app `app`, is the same program.
    pub(crate) fn runs_as(&self, pid: Option<i32>, app: Option<&str>) -> bool {
        self.pid.is_some() && self.pid == pid || self.app.is_some() && self.app.as_deref() == app
    }

    /// Whether its connection is still open.
    pub(crate) fn connected(&self, dh: &DisplayHandle) -> bool {
        dh.backend_handle().get_client_data(self.client.clone()).is_ok()
    }
}

/// How long a verdict to raise a window holds: for the token's or grant's lifetime, or only while
/// [`Turns::count`] stays at a count. A program's raise of its own window (`OwnWhileTurns`) also
/// yields while a prompt of another program holds the keyboard ([`State::keyboard_prompt`]),
/// unless it is the prompt `over`, which held it as Reprise granted the raise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    Lifetime,
    WhileTurns(u64),
    OwnWhileTurns { turns: u64, over: Option<crate::window::WindowId> },
}

impl Hold {
    fn own(turns: u64) -> Hold {
        Hold::OwnWhileTurns { turns, over: None }
    }

    /// Whether the user raised the window while `prompt` had the keyboard.
    fn over(self, prompt: Option<crate::window::WindowId>) -> bool {
        matches!(self, Hold::OwnWhileTurns { over: Some(p), .. } if Some(p) == prompt)
    }

    /// Whether the verdict still holds at `turns`, with `prompt` the prompt of another program
    /// that holds the keyboard.
    fn holds(self, turns: u64, prompt: Option<crate::window::WindowId>) -> bool {
        match self {
            Hold::Lifetime => true,
            Hold::WhileTurns(n) => n == turns,
            Hold::OwnWhileTurns { turns: n, over } => {
                n == turns && prompt.is_none_or(|p| Some(p) == over)
            }
        }
    }
}

/// A trusted activation asked before its window mapped: when the token or grant behind it was
/// made, and how long its verdict holds ([`honoured_at_map`]).
#[derive(Clone, Copy, Debug)]
pub struct Ask {
    pub made: Instant,
    pub hold: Hold,
    /// The drop a token trusted on it was minted on: it holds only while that drop is live
    /// ([`LastPress::drop_live`]).
    pub drop: Option<u64>,
}

/// Whether a `live` token minted with `trust` (None: untrusted or revoked) focuses a window of
/// program `window` when the user has turned to another program `turns` times ([`Turns`]), and
/// for how long. A client's token does for its lifetime for a window's first map (not yet
/// `mapped`) by another program than the minter; otherwise a token does while the user has not
/// turned since mint.
fn token_raises(
    trust: Option<&Trust>,
    live: bool,
    mapped: bool,
    window: Option<&Minter>,
    turns: u64,
) -> Option<Hold> {
    match trust.filter(|_| live)? {
        Trust::Input { minter, .. }
            if !mapped
                && minter.as_ref().is_none_or(|m| !window.is_some_and(|w| m.same_program(w))) =>
        {
            Some(Hold::Lifetime)
        }
        Trust::Input { turns: at_mint, .. } => (*at_mint == turns).then_some(Hold::own(turns)),
        Trust::Reprise { turns: at_mint } => (*at_mint == turns).then_some(Hold::WhileTurns(turns)),
    }
}

/// Hands `argv`, started as `entry`, and `handoff` to the entry's running copy when
/// [`reprisefs::apps::bus_start`] says how (with `files`, also a start that opens files). None
/// when it does not; blocks on the bus, so for off the loop.
fn hand_to_running(
    entry: &reprisefs::apps::AppEntry,
    argv: &[std::ffi::OsString],
    terminal: &str,
    handoff: &reprisebus::instance::Handoff,
    files: bool,
) -> Option<reprisebus::application::Outcome> {
    use reprisebus::application::{Outcome, activate_blocking};
    let bus =
        reprisefs::apps::bus_start(entry, argv, terminal).filter(|b| files || b.uris.is_empty())?;
    let handed = activate_blocking(&bus.name, &bus.uris, handoff);
    match handed {
        Outcome::Handed => log::info!("handed a start to the running {}", bus.name),
        Outcome::NotThere => log::info!("{} took no start; starting it", bus.name),
    }
    Some(handed)
}

/// Set on every live token when a lock engages: trust minted before the lock is over.
struct Revoked;

/// Set on a token trusted only for the drop its client took ([`LastPress::drop_token`]): it
/// raises a window only while that drop is live.
struct ByDrop(u64);

/// A client's new token earns trust only with an input serial on our seat from the client's
/// [`KeyboardTurn`] and a surface of the client holding keyboard focus; a pointer enter alone
/// yields a valid serial.
fn client_token_trusted(
    serial_ok: bool,
    token_client: Option<ClientId>,
    focus_client: Option<ClientId>,
) -> bool {
    serial_ok && token_client.is_some() && token_client == focus_client
}

/// The client holding the keyboard and the enter that gave it the keyboard. The keyboard moving
/// between that client's surfaces (to its menu and back, from a closed dialog to its window) keeps
/// the enter, so an input on the menu or the dialog still counts; a move to another client or to
/// no surface starts a new turn.
#[derive(Default)]
pub struct KeyboardTurn {
    turn: Option<(ClientId, Serial)>,
}

impl KeyboardTurn {
    /// The keyboard entered a surface of `client` on `serial`.
    pub fn entered(&mut self, client: Option<ClientId>, serial: Option<Serial>) {
        match (client, serial) {
            (Some(c), _) if self.turn.as_ref().is_some_and(|(held, _)| *held == c) => {}
            (Some(c), Some(s)) => self.turn = Some((c, s)),
            _ => self.turn = None,
        }
    }

    /// The keyboard left every surface.
    pub fn left(&mut self) {
        *self = Self::default();
    }

    /// The enter that started `client`'s turn, when the turn is its.
    fn since(&self, client: Option<&ClientId>) -> Option<Serial> {
        (self.turn.as_ref()).filter(|(held, _)| Some(held) == client).map(|(_, s)| *s)
    }
}

/// How often the user has turned to another program: a press, tap or key that goes to another
/// client than the last one did, or to Reprise itself (a taskbar, tray or Start pick, Alt+Tab, a
/// desktop switch, an overview pick).
/// The keyboard falling back once its holder's window goes is no turn, so a launcher that closes
/// as it starts a program leaves the program's token good. Input to reprise-portal's dialogs is
/// none either: the Open With chooser hands its caller's token to the program picked.
#[derive(Default)]
pub struct Turns {
    /// Where the last press or key went: a client, or None for Reprise.
    last: Option<Option<ClientId>>,
    /// The process of the client in `last`, read as the input went to it.
    last_pid: Option<i32>,
    count: u64,
    /// When the last press or key went to a client.
    client_input: Option<Instant>,
    /// When the last press or key went anywhere.
    input: Option<Instant>,
    /// When and where the last two presses, touches or taps came, the older first.
    presses: [Option<(Instant, Point<f64, Logical>)>; 2],
    /// The count when the act whose job answer runs now queued it ([`State::as_of`]).
    act: Option<u64>,
    /// Every input but a key into a client, turn or not: presses, touches, taps and input to
    /// Reprise.
    others: u64,
    /// The keys into a client, turn or not.
    keys: u64,
    /// [`Turns::acts`].
    acts: u64,
    /// The turns that went into a prompt's window ([`crate::mapfocus::is_prompt`]).
    prompts: u64,
    /// The client that heard the newest input, a turn or not.
    newest: Option<ClientId>,
    /// The client that heard a letter, and since then no press and no key that answers a box
    /// ([`Turns::answered`]).
    unsent: Option<ClientId>,
    /// The newest input was a press, touch or tap.
    pressed: bool,
    /// The last input was for a program that joins networks, or since then for prompts alone.
    joining: bool,
    /// The window that the newest input, an Enter, went into, and when, since boot.
    pub enter: Option<(crate::window::WindowId, Duration)>,
}

/// Where [`Turns`] stood as a job was queued, for its answer ([`Turns::answer_at`]).
#[derive(Clone, Copy, Debug)]
pub struct Queued {
    /// [`Turns::at_act`] then.
    act: u64,
    count: u64,
    prompts: u64,
}

/// Where [`Turns`] stood at a moment, for [`Turns::only_keys_into`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    count: u64,
    others: u64,
}

/// A start Explorer asked for ([`State::start_asked`]) and its answer `done`, taken by whichever
/// answers first: the start's job, or its wait limit while it has not `began`.
struct Asked<F> {
    done: Option<F>,
    began: bool,
}

impl<F> Asked<F> {
    /// False once the wait limit answered.
    fn begin(&mut self) -> bool {
        self.began = self.done.is_some();
        self.began
    }
}

#[cfg(test)]
thread_local! {
    /// Start wait limits this test thread saw run out ([`State::start_asked`]).
    static START_TIMERS_FIRED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The count before the user's first press or key: a start the session makes on its own is
/// stamped with it ([`crate::spawn::Launch::at_login`]).
pub const LOGIN_TURNS: u64 = 0;

impl Turns {
    /// The user's press, touch or tap goes to `client`, or input to Reprise for None. A press
    /// counts before Reprise acts on it, so what is minted on it counts from it.
    pub fn input_to(&mut self, client: Option<&Client>) {
        self.heard(client, false, false);
    }

    /// A press, touch or tap comes, once for each and before anything acts on it.
    pub fn pressed(&mut self, at: Point<f64, Logical>) {
        self.presses = [self.presses[1], Some((Instant::now(), at))];
    }

    /// Whether another press came within `within` before `now` and [`SAME_SPOT`] of the newest.
    pub fn press_follows(&self, within: Duration, now: Instant) -> bool {
        let [Some((at, first)), Some((_, last))] = self.presses else {
            return false;
        };
        let near = |a: f64, b: f64| (a - b).abs() <= SAME_SPOT;
        now.saturating_duration_since(at) < within && near(first.x, last.x) && near(first.y, last.y)
    }

    /// The user's key goes to `client`, or to Reprise for None. It `types` a letter or picks one.
    pub fn key_to(&mut self, client: Option<&Client>, types: bool) {
        self.heard(client, true, types);
    }

    fn heard(&mut self, client: Option<&Client>, key: bool, types: bool) {
        self.input = Some(Instant::now());
        self.enter = None;
        if client.is_some() {
            self.client_input = self.input;
        }
        self.newest = client.map(|c| c.id());
        self.pressed = !key;
        if types && client.is_some() {
            self.unsent = self.newest.clone();
        } else if client.is_none() || !key {
            self.unsent = None;
        }
        self.joining &= client.is_some();
        let portal = || client.is_some_and(crate::sandbox::is_portal_client);
        if self.moved(client.map(|c| c.id()), key, portal) {
            self.last_pid = (client.and_then(|c| c.get_data::<crate::compositor::ClientState>()))
                .and_then(|d| d.peer_pid());
            let prompt = self.last_pid.is_some_and(crate::mapfocus::is_prompt);
            if prompt {
                self.prompts += 1;
            }
            self.joining = self.last_pid.is_some_and(crate::mapfocus::joins_networks)
                || self.joining
                    && (prompt || self.last_pid.is_some_and(crate::mapfocus::runs_prompter));
        }
        if client.is_none() || !types {
            self.acts = self.inputs();
        }
    }

    /// The user's pick in Reprise (a tray icon, a balloon) went on to process `pid`.
    pub fn picked_for(&mut self, pid: i32) {
        self.joining = crate::mapfocus::joins_networks(pid);
    }

    /// Whether the user turned to nothing else since they last used a program that joins networks
    /// ([`crate::mapfocus::joins_networks`]).
    pub fn joining(&self) -> bool {
        self.joining
    }

    /// [`Turns::moved_to`], counting into `keys` a `key` into a client and into `others` all other
    /// input.
    fn moved(
        &mut self,
        client: Option<ClientId>,
        key: bool,
        portal: impl FnOnce() -> bool,
    ) -> bool {
        match key && client.is_some() {
            true => self.keys += 1,
            false => self.others += 1,
        }
        self.moved_to(client, portal)
    }

    /// What a turn is, and whether this input is one. A key into the window that kept the keyboard
    /// after a key to Reprise (a launch by key) is one, so that launch's window opens behind
    /// (docs/security.md "Focus").
    fn moved_to(&mut self, client: Option<ClientId>, portal: impl FnOnce() -> bool) -> bool {
        if self.last.as_ref() == Some(&client) || portal() {
            return false;
        }
        self.last = Some(client);
        self.count += 1;
        true
    }

    /// A press gave the keyboard to the desktop: a turn, also after other input to Reprise, so
    /// a launch asked for before it opens behind.
    pub fn pressed_desktop(&mut self) {
        self.last = None;
        self.heard(None, false, false);
    }

    /// A program acted with no input of the user's, as a close a script sends through a taskbar
    /// protocol or Reprise's bus: the user's next input is a turn wherever it goes.
    pub fn acted_outside(&mut self) {
        self.last = None;
    }

    pub fn mark(&self) -> Mark {
        Mark { count: self.count, others: self.others }
    }

    /// How many presses, touches, taps and keys the user made, turns or not: it moves also as they
    /// type on in one window or in reprise-portal's dialog, which leave [`Turns::mark`] alone.
    pub fn inputs(&self) -> u64 {
        self.others + self.keys
    }

    /// [`Turns::inputs`] as of the newest input that can have asked for a start: any but a letter
    /// typed into a client. A letter typed before a start is noted so counts as typed after it.
    pub fn acts(&self) -> u64 {
        self.acts
    }

    /// Whether every input since `m` was a key, and any turn among them a key into `client`: the
    /// user typed on into the window the keyboard fell to, and pressed nothing.
    pub fn only_keys_into(&self, m: Mark, client: Option<&ClientId>) -> bool {
        let into = || client.is_some() && self.last.as_ref().map(Option::as_ref) == Some(client);
        self.others == m.others && (self.count == m.count || self.count == m.count + 1 && into())
    }

    /// The newest key, one that may answer a box: Enter, Esc or an access key.
    pub fn answered(&mut self) {
        self.unsent = None;
    }

    pub fn unsent(&self) -> Option<&ClientId> {
        self.unsent.as_ref()
    }

    /// Whether `client` heard the user's newest input, within [`PICK_GRACE`] before `now`: what it
    /// asks for is their pick.
    pub fn just_used(&self, client: &ClientId, now: Instant) -> bool {
        self.newest.as_ref() == Some(client) && self.input_within(PICK_GRACE, now)
    }

    /// Whether the user's newest input was a press, touch or tap, within [`PICK_GRACE`] before
    /// `now`. No key counts: an Enter ends any line of text.
    pub fn just_pressed(&self, now: Instant) -> bool {
        self.pressed && self.input_within(PICK_GRACE, now)
    }

    /// The process the user's last press or key went to, when it went to a program: no turn has
    /// come since that program last heard the user.
    pub fn last_pid(&self) -> Option<i32> {
        self.last_pid
    }

    /// Where the user's last press or key went: a client, or Reprise for `Some(None)`.
    pub fn last_to(&self) -> Option<Option<&ClientId>> {
        self.last.as_ref().map(Option::as_ref)
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    /// The count a launch or token made now carries: the act's that queued the job whose answer
    /// runs now, else the current one.
    pub fn at_act(&self) -> u64 {
        self.act.unwrap_or(self.count)
    }

    /// Whether the answer of a job runs now ([`State::as_of`]).
    pub fn answers_job(&self) -> bool {
        self.act.is_some()
    }

    /// Where the turns stand as a job is queued.
    pub fn queued(&self) -> Queued {
        Queued { act: self.at_act(), count: self.count, prompts: self.prompts }
    }

    /// The count the answer of a job queued at `q` acts as of: the act's, moved on past the turns
    /// made since only when every one went into a prompt's window, such as the password box a
    /// step of the job asked for. Any other turn since leaves it at the act's.
    pub fn answer_at(&self, q: Queued) -> u64 {
        let since = self.count - q.count;
        match self.prompts - q.prompts == since {
            true => q.act + since,
            false => q.act,
        }
    }

    /// Moves the last presses and keys `by` into the past.
    #[cfg(test)]
    pub fn age_client_input(&mut self, by: Duration) {
        self.client_input = self.client_input.map(|at| at - by);
        self.input = self.input.map(|at| at - by);
        self.presses = self.presses.map(|p| p.map(|(at, spot)| (at - by, spot)));
    }

    /// Whether the user pressed or typed into a client within `within` before `now`.
    pub fn client_input_within(&self, within: Duration, now: Instant) -> bool {
        self.client_input.is_some_and(|at| now.saturating_duration_since(at) < within)
    }

    /// Whether the user pressed or typed anything within `within` before `now`.
    pub fn input_within(&self, within: Duration, now: Instant) -> bool {
        self.input.is_some_and(|at| now.saturating_duration_since(at) < within)
    }
}

/// How long the client that took a drop, or heard the seat's newest press, may raise a window or
/// open a menu: the drop or the press is the user's intent, though the keyboard is elsewhere.
pub(crate) const PICK_GRACE: Duration = Duration::from_secs(3);

/// Whether `client` is `by`, whose drop or press came `at`, within [`PICK_GRACE`] before `now`.
fn picked(by: &ClientId, at: Instant, client: Option<&ClientId>, now: Instant) -> bool {
    Some(by) == client && now.saturating_duration_since(at) < PICK_GRACE
}

/// Trusted tokens one press may mint; a launcher may ask twice for one start.
const TOKENS_PER_PRESS: u8 = 2;

/// The seat's newest press (a finger down, a pointer button, a pen tip or a stylus button) and the
/// client that heard it, until input goes to another client or to Reprise, or a lock engages. A
/// panel that takes no keyboard may raise a window on that press's serial or open a menu.
#[derive(Default)]
pub struct LastPress {
    press: Option<Press>,
    /// The last drop and the client that took it, until any press, input to another client or to
    /// Reprise, or a lock: its drop menu and token rights.
    took_drop: Option<TookDrop>,
    /// Drops taken so far, numbering each [`TookDrop`].
    drops_taken: u64,
}

struct TookDrop {
    client: ClientId,
    at: Instant,
    nth: u64,
    /// Whether its drop menu opened.
    menu: bool,
    /// Whether a token was trusted on it.
    minted: bool,
}

impl TookDrop {
    /// Whether `client` took it within [`PICK_GRACE`] before `now`.
    fn fresh(&self, client: Option<&ClientId>, now: Instant) -> bool {
        picked(&self.client, self.at, client, now)
    }
}

struct Press {
    client: ClientId,
    serial: Serial,
    at: Instant,
    /// Trusted tokens minted on it so far.
    spent: u8,
}

impl LastPress {
    /// `client` heard a press on `serial`; None, a press Reprise kept, ends the last.
    pub fn heard(&mut self, client: Option<ClientId>, serial: Serial) {
        self.press = client.map(|client| Press { client, serial, at: Instant::now(), spent: 0 });
    }

    /// Input went to `client`, or to Reprise itself for None: a press or drop on any other client
    /// is over.
    pub fn input_to(&mut self, client: Option<&ClientId>) {
        if self.press.as_ref().is_some_and(|p| Some(&p.client) != client) {
            self.press = None;
        }
        if self.took_drop.as_ref().is_some_and(|t| Some(&t.client) != client) {
            self.took_drop = None;
        }
    }

    pub fn end(&mut self) {
        self.press = None;
        self.took_drop = None;
    }

    /// `client` took a drag dropped on it.
    pub fn took_drop(&mut self, client: ClientId) {
        self.drops_taken += 1;
        self.took_drop = Some(TookDrop {
            client,
            at: Instant::now(),
            nth: self.drops_taken,
            menu: false,
            minted: false,
        });
    }

    /// The drop a token `client` mints at `now` is trusted on: the last one, when `client` took
    /// it within [`PICK_GRACE`] and no token was trusted on it yet. Spends it.
    fn drop_token(&mut self, client: Option<&ClientId>, now: Instant) -> Option<u64> {
        let t = (self.took_drop.as_mut()).filter(|t| !t.minted && t.fresh(client, now))?;
        t.minted = true;
        Some(t.nth)
    }

    /// Whether drop `nth` ([`LastPress::drop_token`]) is still the last, and no input ended it.
    pub fn drop_live(&self, nth: u64) -> bool {
        self.took_drop.as_ref().is_some_and(|t| t.nth == nth)
    }

    /// Moves the last drop `by` into the past.
    #[cfg(test)]
    pub fn age_drop(&mut self, by: Duration) {
        if let Some(t) = &mut self.took_drop {
            t.at -= by;
        }
    }

    /// Whether `client` may open its drop menu: it took the last drop within [`PICK_GRACE`]
    /// before `now`, and no input ended that since. Spends the menu.
    pub fn take_drop(&mut self, client: &ClientId, now: Instant) -> bool {
        let Some(t) = (self.took_drop.as_mut()).filter(|t| !t.menu && t.fresh(Some(client), now))
        else {
            return false;
        };
        t.menu = true;
        true
    }

    /// Whether `client` heard the press still current within [`PICK_GRACE`] before `now`, and
    /// `serial` is its own or a later one (some toolkits name the release).
    pub fn heard_by(&self, client: &ClientId, serial: Serial, now: Instant) -> bool {
        (self.press.as_ref()).is_some_and(|p| {
            picked(&p.client, p.at, Some(client), now) && serial.is_no_older_than(&p.serial)
        })
    }

    /// Whether the press trusts `client`'s token on `serial`: the exact serial it was sent, within
    /// [`PICK_GRACE`], fewer than [`TOKENS_PER_PRESS`] minted on it.
    fn trusts(&mut self, serial: Option<Serial>, client: Option<&ClientId>, now: Instant) -> bool {
        let Some(press) = self.press.as_mut() else {
            return false;
        };
        if serial != Some(press.serial) || !picked(&press.client, press.at, client, now) {
            return false;
        }
        press.spent += 1;
        if press.spent >= TOKENS_PER_PRESS {
            self.press = None;
        }
        true
    }
}

/// Programs Reprise just asked to act, for those the token never reaches: a search provider call
/// carries none, some programs drop a notification action's, and some answer a tray click with a
/// token of their own. A grant names the program by desktop id, its process, or both, and is
/// spent as a token is ([`token_raises`]), once.
#[derive(Default)]
pub struct Raises {
    grants: Vec<Grant>,
    made: u64,
}

/// Which grant [`Raises::grant`] made, so a later word about the ask completes that grant only.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stamp(u64);

/// The window an activation asks to raise, as [`Raises::take`] weighs it. A sandboxed process,
/// or a child of a granted one, takes no grant by process.
struct Asking<'a> {
    app: Option<&'a DesktopId>,
    pid: Option<i32>,
    sandboxed: bool,
    mapped: bool,
}

struct Grant {
    app: Option<DesktopId>,
    pid: Option<i32>,
    turns: u64,
    /// The prompt that held the keyboard as Reprise granted the raise, which it may raise over.
    over: Option<crate::window::WindowId>,
    at: Instant,
    stamp: Stamp,
    /// The program was not running when asked (a search provider the pick started): a first map
    /// of any of its windows is its start and keeps the lifetime.
    starting: bool,
}

impl Grant {
    fn names(&self, app: Option<&DesktopId>, pid: Option<i32>) -> bool {
        (app.is_some() && self.app.as_ref() == app) || (pid.is_some() && self.pid == pid)
    }
}

impl Raises {
    /// A newer grant replaces one that names the same app or process.
    fn grant(
        &mut self,
        app: Option<DesktopId>,
        pid: Option<i32>,
        turns: u64,
        over: Option<crate::window::WindowId>,
        now: Instant,
    ) -> Stamp {
        self.made += 1;
        let stamp = Stamp(self.made);
        if app.is_none() && pid.is_none() {
            return stamp;
        }
        let live = |g: &Grant| now.saturating_duration_since(g.at) < TOKEN_LIFETIME;
        (self.grants).retain(|g| !g.names(app.as_ref(), pid) && live(g));
        (self.grants).push(Grant { app, pid, turns, over, at: now, stamp, starting: false });
        stamp
    }

    /// Names the process that heard the ask in the grant `stamp` made, if still live, or marks
    /// the program as one the ask started (`pid` None); the grant keeps its time and turn count.
    fn heard(&mut self, stamp: Stamp, pid: Option<i32>) {
        if let Some(g) = (self.grants.iter_mut()).find(|g| g.stamp == stamp) {
            g.pid = pid;
            g.starting = pid.is_none();
        }
    }

    /// Uses up the live grant for `window`'s app, else for its process, that raises it as a token
    /// would ([`token_raises`]), the granted process standing for the minter. A sandboxed window
    /// takes a grant only by its own Flatpak app, so it is the granted program whatever pid the
    /// grant names (its bus peer's, a proxy's); so is any window of a program granted by app
    /// alone, unless the ask started it.
    fn take(&mut self, window: &Asking, turns: u64, now: Instant) -> Option<Ask> {
        (self.grants).retain(|g| now.saturating_duration_since(g.at) < TOKEN_LIFETIME);
        let other = |p: i32| !window.sandboxed && window.pid.is_some_and(|o| o != p);
        let launched = |g: &Grant| g.starting || g.pid.is_some_and(other);
        let hold = |g: &Grant| {
            if !window.mapped && launched(g) {
                Some(Hold::Lifetime)
            } else {
                (g.turns == turns).then_some(Hold::OwnWhileTurns { turns, over: g.over })
            }
        };
        let by_app = (window.app).and_then(|app| {
            (self.grants.iter()).position(|g| g.names(Some(app), None) && hold(g).is_some())
        });
        let pid = window.pid.filter(|_| !window.sandboxed);
        let by_pid = || {
            pid.and_then(|pid| {
                (self.grants.iter()).position(|g| g.names(None, Some(pid)) && hold(g).is_some())
            })
        };
        let g = self.grants.remove(by_app.or_else(by_pid)?);
        Some(Ask { made: g.at, hold: hold(&g)?, drop: None })
    }

    pub fn clear(&mut self) {
        self.grants.clear();
    }
}

impl XdgActivationHandler for State {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.activation
    }

    fn token_created(&mut self, _token: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        prune(&mut self.activation);
        let held = (self.activation.tokens())
            .filter(|(_, d)| d.client_id.is_some() && d.client_id == data.client_id)
            .count();
        if held >= TOKENS_PER_CLIENT {
            return false;
        }
        let focus_client = self.keyboard_client();
        let since = (self.keyboard_turn.since(focus_client.as_ref()))
            .or_else(|| self.keyboard().last_enter());
        let serial = (data.serial.as_ref())
            .filter(|(_, seat)| Seat::<State>::from_resource(seat).as_ref() == Some(&self.seat))
            .map(|(serial, _)| *serial);
        let serial_ok = (serial.zip(since)).is_some_and(|(s, since)| s.is_no_older_than(&since));
        let now = Instant::now();
        // The client is checked, not the token's surface: a launcher panel without the keyboard
        // names none. In lock mode the console stays locked while the remote side's presses reach
        // the desktop, so the desktop's lock decides.
        let pressed = !self.desktop_locked()
            && (self.last_press).trusts(serial, data.client_id.as_ref(), now);
        let token_client = data.surface.as_ref().and_then(|s| s.client()).map(|c| c.id());
        let input = pressed || client_token_trusted(serial_ok, token_client.clone(), focus_client);
        let dropped = match input {
            true => None,
            false => self.last_press.drop_token(token_client.as_ref(), now),
        };
        if let Some(nth) = dropped {
            data.user_data.insert_if_missing(|| ByDrop(nth));
        }
        if input || dropped.is_some() {
            let turns = self.turns.count();
            let minter = (data.client_id.as_ref()).map(|id| self.program_of(id));
            data.user_data.insert_if_missing(|| Trust::Input { turns, minter });
        }
        true
    }

    /// Focus the window for a trusted token, else flag it. A window not yet mapped keeps a
    /// trusted verdict for `map_managed` ([`honoured_at_map`]).
    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        self.activation.remove_token(&token);
        let root = crate::constraint::root_of(&surface);
        if let Some(w) = self.window_for_surface(&root) {
            self.present_token(w, root, data);
        }
    }
}

impl State {
    /// X11 window `w` presents startup id `id`: a live token's focuses or flags it as
    /// [`State::request_activation`] says, any other id does nothing.
    pub fn present_startup_id(&mut self, w: crate::window::WindowId, id: &str) {
        let token = XdgActivationToken::from(id.to_string());
        let Some(data) = self.activation.data_for_token(&token).cloned() else {
            return;
        };
        self.activation.remove_token(&token);
        if let Some(root) = self.win(w).map(|x| x.wl_surface().clone()) {
            self.present_token(w, root, data);
        }
    }

    /// Whether `token` is not used up and younger than [`TOKEN_LIFETIME`].
    pub fn token_live(&self, token: &str) -> bool {
        (self.activation.data_for_token(&token.to_string().into()))
            .is_some_and(|d| d.timestamp.elapsed() < TOKEN_LIFETIME)
    }

    /// Window `w`, whose surface is `root`, presents the token `data` was made for.
    fn present_token(
        &mut self,
        w: crate::window::WindowId,
        root: WlSurface,
        data: XdgActivationTokenData,
    ) {
        let live = data.timestamp.elapsed() < TOKEN_LIFETIME;
        let drop = data.user_data.get::<ByDrop>().map(|d| d.0);
        let trust = (data.user_data.get::<Trust>())
            .filter(|_| data.user_data.get::<Revoked>().is_none())
            .filter(|_| drop.is_none_or(|nth| self.last_press.drop_live(nth)));
        crate::tray::restore::asked(self, w);
        let mapped = self.win(w).is_some_and(|win| win.mapped);
        let turns = self.turns.count();
        let program = self.program_of_surface(&root);
        let by_token = token_raises(trust, live, mapped, program.as_ref(), turns).map(|hold| Ask {
            made: data.timestamp,
            hold,
            drop,
        });
        let sandboxed = crate::sandbox::resource_sandboxed(&root);
        let ask = by_token.or_else(|| live.then(|| self.take_raise(w, sandboxed)).flatten());
        if !mapped {
            if let Some(win) = self.win_mut(w) {
                win.activate_on_map = ask.or(win.activate_on_map);
            }
        } else {
            self.raise_or_flag(w, ask);
        }
    }

    /// [`State::raise_by`], else mapped `w`'s task button flashes.
    pub(crate) fn raise_or_flag(&mut self, w: crate::window::WindowId, ask: Option<Ask>) {
        if !self.raise_by(w, ask) && self.focused != Some(w) {
            self.ask_attention(w);
            self.redraw_taskbars();
        }
    }

    /// Uses up the grant ([`State::grant_raise`]), the drop, the start or the command typed in a
    /// terminal that window `w` asks to be raised by.
    pub(crate) fn take_raise(
        &mut self,
        w: crate::window::WindowId,
        sandboxed: bool,
    ) -> Option<Ask> {
        let app = self.app_of(w);
        let (mapped, pid) = (self.win(w)?.mapped, self.client_pid(w));
        let window = Asking { app: app.as_ref(), pid, sandboxed, mapped };
        let (turns, now) = (self.turns.count(), Instant::now());
        let granted = self.raises.take(&window, turns, now);
        // One yet to map is weighed by what follows then, with the input made meanwhile.
        if granted.is_some() || !mapped {
            return granted;
        }
        let dropped = self.dropped_on(w, now);
        if dropped {
            self.drop_handover = None;
        }
        let started = |id| crate::mapfocus::take_app_start(&id, turns, self.turns.inputs());
        let typed = self.typed(w);
        let given = dropped || app.is_some_and(started) || typed.is_some();
        typed.into_iter().for_each(crate::mapfocus::Typed::came_up);
        given.then_some(Ask { made: now, hold: Hold::own(turns), drop: None })
    }

    /// Brings up mapped `w` as `ask` says, to wait under a prompt of another program. False where
    /// `ask` does not hold or the desktop is locked.
    pub(crate) fn raise_by(&mut self, w: crate::window::WindowId, ask: Option<Ask>) -> bool {
        let prompt = self.keyboard_prompt(w);
        let trusted =
            ask.is_some_and(|a| a.hold.holds(self.turns.count(), prompt)) && !self.queues_behind(w);
        let app_id = self.win(w).map(|x| x.app_id()).unwrap_or_default();
        log::info!("activation of {w:?} ({app_id:?}): trusted {trusted}");
        if !trusted {
            return false;
        }
        let over_prompt = ask.is_some_and(|a| a.hold.over(self.focused));
        if self.focused != Some(w) && !over_prompt && self.held_under_prompt(w) {
            self.wait_under_prompt(w);
            return true;
        }
        if self.desktop_locked() {
            return false;
        }
        let minimized = self.win(w).is_some_and(|x| x.minimized);
        if minimized || !self.raise_unfocused(w, true) {
            self.bring_up_named(w);
        }
        true
    }
}

/// Whether a trusted activation asked before its window mapped still focuses the window as it
/// maps, when the user has turned to another program `turns` times, `prompt` is the prompt of
/// another program that holds the keyboard and `press` the seat's last press and drop: within the
/// lifetime of the token or grant, while its verdict holds and its drop is live.
pub fn honoured_at_map(
    ask: Option<Ask>,
    turns: u64,
    prompt: Option<crate::window::WindowId>,
    press: &LastPress,
) -> bool {
    ask.is_some_and(|a| {
        a.made.elapsed() < TOKEN_LIFETIME
            && a.hold.holds(turns, prompt)
            && a.drop.is_none_or(|nth| press.drop_live(nth))
    })
}

/// A lock engaged: no token minted before it focuses a window; each still flags its window.
pub fn revoke_trust(activation: &XdgActivationState) {
    for (_, data) in activation.tokens() {
        data.user_data.insert_if_missing(|| Revoked);
    }
}

/// Drop expired tokens. Runs as each token is made, so what stays is at most the tokens made in
/// the [`TOKEN_LIFETIME`] before the newest, and no timer wakes an idle loop.
fn prune(activation: &mut XdgActivationState) {
    activation.retain_tokens(|_, d| d.timestamp.elapsed() < TOKEN_LIFETIME);
}

impl State {
    /// A token for the user's act on Reprise itself, or for a process the keyboard's holder
    /// started: it raises a window only until the user turns to another program
    /// ([`token_raises`]). Minted after the act's own press or key counted ([`Turns::input_to`]).
    pub fn new_activation_token(&mut self) -> String {
        let turns = self.turns.at_act();
        self.mint(Trust::Reprise { turns })
    }

    /// Runs `answer`, a job's answer to an act whose job was queued at `queued`: what it
    /// launches or mints carries the act's count, so a turn made while the job ran counts against
    /// it, unless it went into a prompt ([`Turns::answer_at`]). A panic in `answer` still puts the
    /// outer count back before it unwinds on.
    pub fn as_of(&mut self, queued: Queued, answer: impl FnOnce(&mut State)) {
        let turns = self.turns.answer_at(queued);
        let outer = self.turns.act.replace(turns);
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| answer(self)));
        self.turns.act = outer;
        if let Err(panic) = ran {
            std::panic::resume_unwind(panic);
        }
    }

    fn mint(&mut self, trust: Trust) -> String {
        prune(&mut self.activation);
        let (token, data) = self.activation.create_external_token(None);
        data.user_data.insert_if_missing(|| trust);
        token.to_string()
    }

    /// Lets the program `app` names, or process `pid`, raise a window once ([`Raises`]).
    pub fn grant_raise(&mut self, app: Option<DesktopId>, pid: Option<i32>) -> Stamp {
        let turns = self.turns.count();
        let over = self.focused.filter(|&f| self.prompt_window(f));
        (self.raises).grant(app, pid, turns, over, Instant::now())
    }

    /// Completes the raise grant `stamp` made with the process that heard the ask, or marks it as
    /// started by the ask (`pid` None) ([`Raises`]).
    pub fn raise_heard(&mut self, stamp: Stamp, pid: Option<i32>) {
        self.raises.heard(stamp, pid);
    }

    /// The desktop entry app id `app_id` names in the app index.
    pub fn desktop_id_of(&self, app_id: &str) -> Option<DesktopId> {
        reprisefs::apps::entry_named(&self.app_index, app_id).map(|e| e.id.clone())
    }

    /// The desktop entry window `w`'s app id names, for a sandboxed one only if its sandbox brought
    /// it.
    pub(crate) fn app_of(&self, w: crate::window::WindowId) -> Option<DesktopId> {
        let win = self.win(w)?;
        self.desktop_id_of(&win.app_id()).filter(|id| crate::sandbox::may_claim(win, id))
    }

    /// The program behind connection `id`. Xwayland's and Reprise's own connections carry no
    /// `ClientState`, so they get no pid or app and match only themselves.
    pub(crate) fn program_of(&self, id: &ClientId) -> Minter {
        let data = self.dh.backend_handle().get_client_data(id.clone()).ok();
        let state =
            (data.as_deref()).and_then(|d| d.downcast_ref::<crate::compositor::ClientState>());
        Minter {
            client: id.clone(),
            pid: state.and_then(|_| self.pid_of_client(id)),
            app: state.map(|s| &s.sandbox).and_then(|s| s.flatpak_app().filter(|_| s.sandboxed())),
        }
    }

    /// The program behind `surface`'s connection, None for none. An X11 window's carries the
    /// process Xwayland named for it ([`State::client_pid`]), which Xwayland's connection lacks.
    pub(crate) fn program_of_surface(&self, surface: &WlSurface) -> Option<Minter> {
        let mut program = self.program_of(&surface.client()?.id());
        if program.pid.is_none()
            && let Some(w) = self.window_for_surface(surface).and_then(|w| self.win(w))
            && matches!(w.kind, crate::window::Kind::X11(_))
        {
            program.pid = self.client_pid(w.id);
        }
        Some(program)
    }

    /// Whether `other` is `program`, or its process descends from `program`'s or sits in the
    /// session it leads: whose new window takes the keyboard from it on map
    /// ([`crate::mapfocus::takes_focus`]).
    pub(crate) fn program_or_child(&self, program: &Minter, other: &Minter) -> bool {
        program.same_program(other)
            || (program.pid.zip(other.pid)).is_some_and(|(parent, pid)| {
                let (lineage, session) = crate::mapfocus::lineage(pid);
                let holder = crate::mapfocus::Holder { pid: Some(parent), ..Default::default() };
                crate::mapfocus::holds_focus(&lineage, session, Some(holder))
            })
    }

    /// The prompt window ([`State::prompt_window`]) of another program than `w`'s that holds the
    /// keyboard. An X11 window is no program's here, so it is always another one.
    pub(crate) fn keyboard_prompt(
        &self,
        w: crate::window::WindowId,
    ) -> Option<crate::window::WindowId> {
        let program = |w| (self.win(w)?.wl_client()).map(|c| self.program_of(&c.id()));
        (self.focused).filter(|&f| {
            f != w
                && self.prompt_window(f)
                && !(program(f).zip(program(w))).is_some_and(|(p, q)| p.same_program(&q))
        })
    }

    /// The client whose surface has the keyboard.
    pub(crate) fn keyboard_client(&self) -> Option<ClientId> {
        self.keyboard().current_focus().and_then(|s| s.client()).map(|c| c.id())
    }

    /// A token for a program started now, marked by key when the last input was a keystroke, on
    /// [`State::input_output`]'s screen.
    pub fn new_launch(&mut self) -> crate::spawn::Launch {
        crate::spawn::Launch {
            token: Some(self.new_activation_token()),
            by_key: self.key_input.last_key_input,
            output: self.input_output().map(|o| o.name()),
            ..crate::spawn::Launch::bare(self.turns.at_act())
        }
    }

    /// In its [`crate::spawn::command_app`] scope. An entry's own start, with no file, goes as in
    /// [`State::spawn_app_activated`]; a file is left to the shell, which may expand it.
    pub fn spawn_command_activated(&mut self, cmd: &str) {
        let app = crate::spawn::command_app(cmd, &self.app_index);
        let tells = app.as_ref().and_then(|a| self.told_of_line(cmd, a));
        let launch = crate::spawn::Launch { tells, ..self.new_launch() };
        if let Some(app) = &app {
            self.note_start(app, &launch);
        }
        if let Some((app, entry)) = app.as_ref().and_then(|a| Some((a, self.bus_entry(a)?))) {
            let argv: Vec<std::ffi::OsString> =
                (reprisefs::apps::exec_argv(cmd).into_iter()).map(Into::into).collect();
            let shell = OffBus::Shell(cmd.to_string());
            self.start_on_bus(entry, argv, app.clone(), None, launch, shell);
            return;
        }
        crate::spawn::spawn_in(cmd, app.as_ref(), &self.env, Some(&launch));
    }

    /// The configured terminal on its own in `dir`, in its [`crate::spawn::command_app`] scope.
    pub fn spawn_terminal_in(&mut self, dir: &std::path::Path) {
        let terminal = self.config.terminal.clone();
        let app = crate::spawn::command_app(&terminal, &self.app_index);
        let launch = self.new_launch();
        if let Some(app) = &app {
            self.note_start(app, &launch);
        }
        let argv = reprisefs::apps::terminal_argv(&terminal);
        self.spawn_in_folder(&argv, app.as_ref(), Some(dir), &launch, |_, _| {});
    }

    /// Opens or runs what the line typed in Run box `from` names, read off the loop, as a mount may
    /// be silent. An OK on a line that is being checked does nothing.
    pub fn run_line_activated(&mut self, cmd: &str, from: u64) {
        if self.dialogs.checking.get(&from).is_some_and(|line| line == cmd) {
            return;
        }
        let typed = cmd.to_string();
        let address = reprisefs::apps::unquoted(cmd.trim()).unwrap_or(cmd.trim().to_string());
        let file = reprisefs::dropdata::file_uri_path(&address);
        if file.is_none()
            && let Some(line) = address_line(&address)
        {
            return self.run_line_checked(&address, from, line);
        }
        let cmd = &file
            .map_or(typed.clone(), |p| format!("'{}'", p.to_string_lossy().replace('\'', r"'\''")));
        let named = reprisefs::apps::named(&self.app_index, cmd).map(|i| self.app_index[i].clone());
        let web = bare_address(&address);
        let own = own_address(&address).filter(|_| named.is_none());
        let below = below_home(cmd).filter(|_| named.is_none() && web.is_none());
        let cmd = &below.unwrap_or_else(|| cmd.clone());
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let folder = crate::spawn::command_folder(cmd, home.as_deref());
        let program = crate::spawn::command_program(cmd, home.as_deref());
        let path = std::env::var_os("PATH");
        let whole = (folder.clone()).or_else(|| reprisefs::apps::typed_path(cmd, home.as_deref()));
        let mime = (whole.as_ref().and_then(|d| d.file_name()))
            .and_then(|n| self.with_mime(|db| db.mime_of_name(&n.to_string_lossy())));
        let archives = folder.as_deref().map_or_else(Vec::new, |d| self.archives_above(d));
        let apps = match archives.is_empty() && own.is_none() {
            true => Vec::new(),
            false => self.app_index.clone(),
        };
        let cmd = cmd.to_string();
        let terminal = self.config.terminal.clone();
        self.check_run_line(typed, from, move || {
            if let Some((handler, address)) = own {
                if reprisefs::props::default_app(&handler, &apps).is_some() {
                    return RunLine::Address(vec!["xdg-open".into(), address.into()]);
                }
                if web.is_none() {
                    return RunLine::NoOpener(reprisefs::netshare::without_password(&address));
                }
            }
            let quoted = reprisefs::apps::unquoted(cmd.trim());
            // What `sh` would expand inside double quotes is its own to read.
            let expands = cmd.trim().starts_with('"') && cmd.contains(['$', '`', '\\']);
            let bare = folder.is_some() && quoted.is_none();
            let folder = folder.or_else(|| crate::spawn::spaced_path(&cmd, home.as_deref()));
            match (folder, program) {
                (Some(dir), _) => match std::fs::metadata(&dir) {
                    Ok(m) if m.is_dir() => RunLine::Folder(dir),
                    Ok(m) => {
                        let fixed_modes = reprisefs::props::Mount::of(&dir).fixed_modes;
                        match names_a_document(&m, mime.as_deref(), fixed_modes) {
                            true => RunLine::Document(dir),
                            false if bare => RunLine::Command,
                            // `sh` runs the lines of any file with an execute bit.
                            false if reprisefs::program::is_program(&dir, &m) => RunLine::Instead(
                                reprisefs::ops::shell_quote(&dir.to_string_lossy()),
                            ),
                            false => RunLine::Document(dir),
                        }
                    }
                    Err(e) => {
                        use std::io::ErrorKind::{NotADirectory, NotFound};
                        let absent = matches!(e.kind(), NotFound | NotADirectory);
                        if absent && names_a_compressed_folder(&dir, &archives, &apps) {
                            RunLine::Folder(dir)
                        } else if expands || !absent && quoted.is_none() {
                            RunLine::Command
                        } else {
                            RunLine::Missing(quoted.unwrap_or_else(|| cmd.trim().to_string()))
                        }
                    }
                },
                (None, Some((word, p))) => {
                    match program_line(&cmd, word, p.missing(path.as_deref()), &terminal, named) {
                        missing @ RunLine::Missing(_) => {
                            place_line(&cmd, home.as_deref(), web).unwrap_or(missing)
                        }
                        line => line,
                    }
                }
                (None, None) => match crate::spawn::quoted_program(&cmd, home.as_deref()) {
                    Some((program, word, args)) => quoted_line(&program, word, args),
                    None => match shell_line(&cmd, &terminal, named) {
                        RunLine::Command => {
                            place_line(&cmd, home.as_deref(), web).unwrap_or(RunLine::Command)
                        }
                        line => line,
                    },
                },
            }
        });
    }

    /// `read` looks `typed` up on a thread. A place silent for [`LINE_WAIT`] still opens once it
    /// answers, unless an OK on another line came first.
    fn check_run_line(
        &mut self,
        typed: String,
        from: u64,
        read: impl FnOnce() -> RunLine + Send + 'static,
    ) {
        self.dialogs.checking.insert(from, typed.clone());
        let line = typed.clone();
        let started = self.try_job(move || {
            let found = read();
            Box::new(move |state: &mut State| {
                if state.dialogs.checking.get(&from) == Some(&typed) {
                    state.run_line_checked(&typed, from, found);
                }
            })
        });
        if !started {
            self.dialogs.checking.remove(&from);
            return;
        }
        crate::timers::once(&self.handle, LINE_WAIT, move |state| {
            if state.dialogs.checking.get(&from) == Some(&line)
                && state.dialog_index(from).is_some()
            {
                state.open_answer_over(crate::dialog::Dialog::run_waits(), from);
            }
        });
    }

    /// Open Run box `d` (Run, or Task Manager's New Task) with the Start menu names its
    /// completion lists.
    pub fn open_run_box(&mut self, mut d: crate::dialog::Dialog) {
        let listed = reprisefs::apps::one_per_name(&self.app_index);
        let names =
            (self.app_index.iter().zip(listed)).filter(|(_, l)| *l).map(|(a, _)| a.name.clone());
        d.set_run_names(names.collect());
        self.open_dialog(d);
    }

    /// The steps of `path`, itself included, whose names give them an archive's type, with it:
    /// the archives a Run line may name a compressed folder of.
    fn archives_above(&self, path: &std::path::Path) -> Vec<(std::path::PathBuf, String)> {
        self.with_mime(|db| {
            (path.ancestors())
                .filter_map(|a| Some((a, db.mime_of_name(&a.file_name()?.to_string_lossy())?)))
                .filter(|(_, mime)| reprisefs::extract::is_archive(mime))
                .map(|(a, mime)| (a.to_path_buf(), mime))
                .collect()
        })
    }

    fn run_line_checked(&mut self, cmd: &str, from: u64, line: RunLine) {
        self.dialogs.checking.remove(&from);
        // The notice that its place was silent.
        if let Some(i) = self.dialogs.views.iter().position(|v| v.parent == Some(from)) {
            self.close_dialog_at(i);
        }
        let Some(i) = self.dialog_index(from) else {
            return;
        };
        let refused = match &line {
            RunLine::Missing(word) => Some(crate::dialog::Dialog::run_not_found(word)),
            RunLine::OtherComputer(address, share) => {
                Some(crate::dialog::Dialog::run_other_computer(address, share))
            }
            RunLine::NoOpener(address) => Some(crate::dialog::Dialog::run_no_opener(address)),
            _ => None,
        };
        if let Some(d) = refused {
            return self.open_answer_over(d, from);
        }
        self.close_dialog_at(i);
        let mut history = std::mem::take(&mut self.dialogs.run_history);
        crate::dialog::remember(&mut history, cmd);
        self.keep_run_history(history);
        match line {
            RunLine::Folder(dir) => {
                self.spawn_argv_activated(&reprisefs::apps::open_folder_argv(&dir))
            }
            RunLine::Document(path) => {
                let how = reprisefs::program::Confirm::on_open(self.config.confirm_scripts);
                self.open_document(&path, None, how, true);
            }
            RunLine::Instead(line) => {
                self.spawn_command_activated(&line);
            }
            RunLine::Named(app) => self.launch_entry(&app),
            RunLine::Address(argv) => self.spawn_argv_activated(&argv),
            RunLine::Command
            | RunLine::Missing(_)
            | RunLine::OtherComputer(..)
            | RunLine::NoOpener(_) => {
                self.spawn_command_activated(cmd);
            }
        }
    }

    pub fn spawn_argv_activated<S: AsRef<std::ffi::OsStr> + std::fmt::Debug>(
        &mut self,
        argv: &[S],
    ) {
        let launch = self.new_launch();
        let argv: Vec<std::ffi::OsString> = argv.iter().map(|a| a.as_ref().to_owned()).collect();
        self.spawn_in_folder(&argv, None, None, &launch, |_, _| {});
    }

    /// Open a path as `open` says, in its program's app scope when it has one.
    pub fn spawn_opening_activated(&mut self, open: &reprisefs::props::Opening) {
        match &open.app {
            Some(app) => self.spawn_app_activated(&open.argv, &app.app_id(), open.dir.as_deref()),
            None => self.spawn_argv_activated(&open.argv),
        }
    }

    /// `spawn_argv_activated` for a command built from the desktop entry `app`, in its `Path=`
    /// folder `dir`. A `dir` that is no folder fails the start with the error box a launcher
    /// refused for its folder gets. Every start of a desktop entry the compositor makes comes here:
    /// one the entry's running instance can take over D-Bus ([`reprisefs::apps::bus_start`]) goes
    /// there first, except on the login screen, which starts no program.
    pub fn spawn_app_activated<S: AsRef<std::ffi::OsStr> + std::fmt::Debug>(
        &mut self,
        argv: &[S],
        app: &AppId,
        dir: Option<&std::path::Path>,
    ) {
        let launch = crate::spawn::Launch { entry: true, ..self.new_launch() };
        self.note_start(app, &launch);
        let argv: Vec<std::ffi::OsString> = argv.iter().map(|a| a.as_ref().to_owned()).collect();
        match self.bus_entry(app) {
            Some(entry) => {
                let dir = dir.map(std::path::Path::to_path_buf);
                self.start_on_bus(entry, argv, app.clone(), dir, launch, OffBus::Exec)
            }
            None => self.exec_app(&argv, app, dir, &launch),
        }
    }

    /// Records `launch`, a start of the desktop entry `app`, for its program's next window
    /// ([`crate::mapfocus::app_started`]).
    fn note_start(&mut self, app: &AppId, launch: &crate::spawn::Launch) {
        let entry = reprisefs::apps::entry_named(&self.app_index, app.as_str());
        if let Some(entry) = entry {
            self.tell_minimized(entry);
            let id = entry.id.clone();
            crate::sessionend::started_by_hand(self, &id);
            crate::mapfocus::app_started(id, launch, self.turns.acts());
        }
    }

    /// `app`'s entry when a start of it may go to its running instance over D-Bus
    /// ([`reprisefs::apps::bus_entry`]); never on the login screen, which starts no program.
    fn bus_entry(&self, app: &AppId) -> Option<reprisefs::apps::AppEntry> {
        if self.env.refuses_programs {
            return None;
        }
        reprisefs::apps::bus_entry(&self.app_index, app).cloned()
    }

    /// Off the loop, hands `argv`, started as `entry`, and `launch`'s token to the entry's running
    /// instance when [`reprisefs::apps::bus_start`] says how and `off` lets it. Back on the loop,
    /// a start none took runs as [`State::exec_app`] does, and one that never went there as `off`
    /// says, each with the same `launch`.
    fn start_on_bus(
        &mut self,
        entry: reprisefs::apps::AppEntry,
        argv: Vec<std::ffi::OsString>,
        app: AppId,
        dir: Option<std::path::PathBuf>,
        launch: crate::spawn::Launch,
        off: OffBus,
    ) {
        let handoff =
            reprisebus::instance::Handoff { token: launch.token.clone(), by_key: launch.by_key };
        let terminal = self.config.terminal.clone();
        let inline = (argv.clone(), app.clone(), dir.clone(), launch.clone(), off.clone());
        let started = self.try_job(move || {
            use reprisebus::application::Outcome;
            let files = off == OffBus::Exec;
            let handed = hand_to_running(&entry, &argv, &terminal, &handoff, files);
            Box::new(move |state: &mut State| match handed {
                Some(Outcome::Handed) => {}
                Some(Outcome::NotThere) => state.exec_app(&argv, &app, dir.as_deref(), &launch),
                None => state.start_off_bus(off, &argv, &app, dir.as_deref(), &launch),
            })
        });
        if !started {
            let (argv, app, dir, launch, off) = inline;
            self.start_off_bus(off, &argv, &app, dir.as_deref(), &launch);
        }
    }

    fn start_off_bus(
        &mut self,
        off: OffBus,
        argv: &[std::ffi::OsString],
        app: &AppId,
        dir: Option<&std::path::Path>,
        launch: &crate::spawn::Launch,
    ) {
        match off {
            OffBus::Exec => self.exec_app(argv, app, dir, launch),
            OffBus::Shell(cmd) => {
                crate::spawn::spawn_in(&cmd, Some(app), &self.env, Some(launch));
            }
        }
    }

    /// The launch of a start the process `lineage` and `session` describe asks for: one while it
    /// kept the keyboard, or while the user's start of that process itself still waits for a
    /// window, as Explorer's does when it plays the desktop's songs and shows none.
    fn asked_launch(
        &mut self,
        lineage: &[i32],
        session: Option<i32>,
    ) -> Option<crate::spawn::Launch> {
        if self.kept_keyboard(lineage, session) {
            return Some(self.new_launch());
        }
        let asker = *lineage.first().filter(|_| !self.desktop_locked())?;
        let own =
            crate::mapfocus::waiting_launch(asker, self.turns.count()).filter(|l| !l.at_login())?;
        Some(crate::spawn::Launch { output: own.output, ..self.new_launch() })
    }

    /// Makes `start` off the loop as a launch while the asker may hand one on
    /// ([`State::asked_launch`]), else tokenless; `done` hears how it went, `ETIMEDOUT` past
    /// [`crate::fsjobs::START_WAIT`] without a thread.
    pub fn start_asked(
        &mut self,
        start: reprisebus::tray::Start,
        lineage: &[i32],
        session: Option<i32>,
        done: impl FnOnce(std::io::Result<()>) + Send + 'static,
    ) {
        let launch = (self.asked_launch(lineage, session)).map(|mut launch| {
            launch.by_key |= start.by_key;
            launch.entry = start.entry;
            launch
        });
        let app = start.app.as_deref().and_then(AppId::new);
        if let Some((app, launch)) = app.as_ref().filter(|_| start.entry).zip(launch.as_ref()) {
            self.note_start(app, launch);
        }
        let entry = (app.as_ref().filter(|_| start.entry)).and_then(|a| self.bus_entry(a));
        let app = app.or_else(|| start.argv.first().and_then(|p| crate::spawn::program_app(p)));
        let launch = launch.map(|launch| crate::spawn::Launch {
            tells: Some(self.told(app.as_ref(), &start.argv, start.dir.as_deref())),
            ..launch
        });
        let (env, terminal) = (self.env.clone(), self.config.terminal.clone());
        let (argv, dir) = (start.argv, start.dir);
        let asked =
            std::sync::Arc::new(std::sync::Mutex::new(Asked { done: Some(done), began: false }));
        let timer = self.time_out_start(&asked, argv.first().cloned());
        let answer = asked.clone();
        let unanswered = asked.clone();
        let wanted = Box::new(move || lock(&unanswered).done.is_some());
        let queued = self.spawn_queued(
            Queue::Starts,
            move || {
                if !lock(&answer).begin() {
                    return Box::new(|_| {});
                }
                let handoff = reprisebus::instance::Handoff {
                    token: launch.as_ref().and_then(|l| l.token.clone()),
                    by_key: launch.as_ref().is_some_and(|l| l.by_key),
                };
                let handed = (entry.as_ref())
                    .and_then(|e| hand_to_running(e, &argv, &terminal, &handoff, true))
                    == Some(reprisebus::application::Outcome::Handed);
                if !handed {
                    lock(&answer).began = false;
                    let _ = dir.as_ref().map(|dir| dir.is_dir());
                    crate::spawn::await_program(&argv);
                    if !lock(&answer).begin() {
                        return Box::new(|_| {});
                    }
                }
                let started = match handed {
                    true => Ok(()),
                    false => crate::spawn::try_spawn_held(
                        &argv,
                        app.as_ref(),
                        dir.as_deref(),
                        &env,
                        launch.as_ref(),
                    )
                    .map(drop),
                };
                if let Err(e) = &started {
                    log::warn!("start {:?} for Explorer: {e}", argv.first());
                }
                Box::new(move |state: &mut State| {
                    state.handle.remove(timer);
                    if let Some(done) = lock(&answer).done.take() {
                        done(started);
                    }
                })
            },
            wanted,
        );
        if !queued {
            self.handle.remove(timer);
            if let Some(done) = lock(&asked).done.take() {
                done(Err(std::io::Error::other("no thread to start it on")));
            }
        }
    }

    /// Answers `asked` with `ETIMEDOUT` and drops it once it has waited
    /// [`crate::fsjobs::START_WAIT`] for a thread or for the folders of its program.
    fn time_out_start<F: FnOnce(std::io::Result<()>) + Send + 'static>(
        &mut self,
        asked: &std::sync::Arc<std::sync::Mutex<Asked<F>>>,
        what: Option<std::ffi::OsString>,
    ) -> smithay::reexports::calloop::RegistrationToken {
        let asked = asked.clone();
        let wait = self.fsjobs.start_wait();
        crate::timers::once(&self.handle, wait, move |state| {
            #[cfg(test)]
            START_TIMERS_FIRED.with(|n| n.set(n.get() + 1));
            let late = {
                let mut a = lock(&asked);
                (!a.began).then(|| a.done.take()).flatten()
            };
            if let Some(done) = late {
                log::warn!("start {what:?} for Explorer waited {wait:?}; not made");
                done(Err(std::io::Error::from_raw_os_error(libc::ETIMEDOUT)));
                state.fsjobs.drop_unwanted();
            }
        })
    }

    /// Starts `argv` as the desktop entry `app` by its `Exec`, as [`State::spawn_app_activated`]
    /// says.
    fn exec_app(
        &mut self,
        argv: &[std::ffi::OsString],
        app: &AppId,
        dir: Option<&std::path::Path>,
        launch: &crate::spawn::Launch,
    ) {
        let entry = app.clone();
        let no_folder = move |state: &mut State, dir: std::path::PathBuf| {
            let name = reprisefs::apps::entry_for_app_id(&state.app_index, &entry, |_| true)
                .map_or_else(|| entry.as_str().to_string(), |e| e.name.clone());
            state.exec_refused(&reprisefs::apps::ExecRefused {
                name,
                why: Box::new(reprisefs::apps::Refusal::Folder(dir)),
            });
        };
        self.spawn_in_folder(argv, Some(app), dir, launch, no_folder);
    }

    /// [`crate::spawn::spawn_argv_in`], off the loop where the exec waits on a mount. `no_folder`
    /// runs when `dir` is no folder. A box says why a start of the user's was not made.
    pub fn spawn_in_folder(
        &mut self,
        argv: &[std::ffi::OsString],
        app: Option<&AppId>,
        dir: Option<&std::path::Path>,
        launch: &crate::spawn::Launch,
        no_folder: impl FnOnce(&mut State, std::path::PathBuf) + Send + 'static,
    ) {
        use reprisefs::deadline::Landing;
        // A start with no token is the session's own: nobody waits for it.
        let (by_hand, turns) = (launch.token.is_some(), launch.turns);
        let program = argv.first().and_then(|p| crate::spawn::program_app(p));
        let told = self.told(app.or(program.as_ref()), argv, dir);
        let name = by_hand.then(|| told.name.clone());
        let launch = crate::spawn::Launch { tells: Some(told), ..launch.clone() };
        let tell = move |state: &mut State, text: &dyn Fn(&str) -> String| {
            if let Some(name) = name {
                state.tell_start_failed(&name, text(&name), turns);
            }
        };
        let refused = |e: &std::io::Error| {
            let why = reprisekit::ioerr::start_why(e);
            move |name: &str| reprisekit::tr!("start-refused", name = name, why = why.as_str())
        };
        if dir.is_none() && !crate::spawn::waits_on_program(argv, app) {
            if let Err(e) = crate::spawn::spawn_argv_in(argv, app, None, &self.env, Some(&launch)) {
                tell(self, &refused(&e));
            }
            return;
        }
        let dir = dir.map(std::path::Path::to_path_buf);
        let (argv, app) = (argv.to_vec(), app.cloned());
        let env = self.env.clone();
        let program = argv.first().cloned();
        let gate = crate::fsjobs::Gate::default();
        self.fsjobs.drop_unwanted();
        let silent = tell.clone();
        self.time_out_folder_start(&gate, program.clone(), move |state| {
            silent(state, &|name| reprisekit::tr!("start-silent", name = name));
        });
        let (made, waited, failed) = (gate.clone(), gate.clone(), tell.clone());
        let queued = self.spawn_queued(
            Queue::FolderStarts,
            move || {
                if !by_hand {
                    made.land();
                }
                let gone = dir.clone().filter(|dir| !dir.is_dir());
                if gone.is_none() {
                    crate::spawn::await_program(&argv);
                }
                if made.land() != Landing::Landed {
                    return Box::new(|_| {});
                }
                if let Some(dir) = gone {
                    log::warn!("start {:?}: its folder is gone", argv.first());
                    return Box::new(move |state: &mut State| no_folder(state, dir));
                }
                let (app, dir) = (app.as_ref(), dir.as_deref());
                match crate::spawn::spawn_argv_in(&argv, app, dir, &env, Some(&launch)) {
                    Ok(()) => Box::new(|_| {}),
                    Err(e) => Box::new(move |state: &mut State| failed(state, &refused(&e))),
                }
            },
            Box::new(move || !waited.given_up()),
        );
        if !queued {
            log::error!("start {program:?}: no thread to start it on");
            gate.land();
            tell(self, &|name| reprisekit::tr!("start-no-thread", name = name));
        }
    }

    /// Gives `gate`'s start up after [`crate::fsjobs::START_WAIT`] and runs `silent`.
    pub(crate) fn time_out_folder_start(
        &mut self,
        gate: &crate::fsjobs::Gate,
        program: Option<std::ffi::OsString>,
        silent: impl FnOnce(&mut State) + 'static,
    ) {
        let (gate, wait) = (gate.clone(), self.fsjobs.start_wait());
        crate::timers::once(&self.handle, wait, move |state| {
            if gate.give_up().is_some() {
                log::warn!("start {program:?}: no answer from its folders in {wait:?}; not made");
                state.fsjobs.drop_unwanted();
                silent(state);
            }
        });
    }

    /// Start the desktop entry `app` with no file ([`State::spawn_launcher_activated`]).
    pub fn launch_entry(&mut self, app: &reprisefs::apps::AppEntry) {
        match reprisefs::apps::launch_argv(app, &self.config.terminal) {
            Ok(argv) => self.spawn_launcher_activated(&argv, &app.id.app_id(), app.path.as_deref()),
            Err(refused) => self.exec_refused(&refused),
        }
    }

    /// Launch `app`, read from a launcher file, as its plan says ([`reprisefs::apps::LaunchPlan`]),
    /// or say why it can't. The plan stats the program's path, so it is built off the loop.
    pub fn launch_launcher(&mut self, app: reprisefs::apps::AppEntry) {
        let terminal = self.config.terminal.clone();
        self.spawn_job(move || {
            let plan = reprisefs::apps::launch_plan(&app, &terminal);
            Box::new(move |state: &mut State| match plan {
                Ok(plan) => state.launch_plan(&plan),
                Err(refused) => state.exec_refused(&refused),
            })
        });
    }

    /// Run action `id` of `app`, read from a launcher file, as its plan says, one that is a
    /// document shortcut as [`State::open_shortcut`] does.
    pub fn launch_launcher_action(&mut self, app: reprisefs::apps::AppEntry, id: String) {
        let terminal = self.config.terminal.clone();
        self.spawn_job(move || {
            let plan = reprisefs::apps::launch_plan(&app, &terminal);
            Box::new(move |state: &mut State| match plan {
                Ok(plan) => match (plan.action_opens(&id), plan.action_argv(&id)) {
                    (Some(doc), _) => state.open_shortcut(doc.clone()),
                    (None, Some(argv)) => {
                        state.spawn_app_activated(&argv, &plan.app_id(), plan.dir.as_deref())
                    }
                    (None, None) => {}
                },
                Err(refused) => state.exec_refused(&refused),
            })
        });
    }

    /// Start the launcher `plan` in its app scope and folder, or open what a document shortcut
    /// names ([`State::open_shortcut`]).
    pub fn launch_plan(&mut self, plan: &reprisefs::apps::LaunchPlan) {
        match plan.opens() {
            Some(doc) => self.open_shortcut(doc.clone()),
            None => self.spawn_app_activated(&plan.argv(), &plan.app_id(), plan.dir.as_deref()),
        }
    }

    /// Run `app`'s desktop action `action`, as [`State::launch_entry`] starts the app.
    pub fn launch_action(
        &mut self,
        app: &reprisefs::apps::AppEntry,
        action: &reprisefs::apps::DesktopAction,
    ) {
        match reprisefs::apps::action_argv(app, action, &self.config.terminal) {
            Ok(argv) => self.spawn_launcher_activated(&argv, &app.id.app_id(), app.path.as_deref()),
            Err(refused) => self.exec_refused(&refused),
        }
    }

    /// The error box for a desktop entry Reprise refuses to run; nothing runs.
    pub fn exec_refused(&mut self, refused: &reprisefs::apps::ExecRefused) {
        let refused = reprisefs::apps::ExecRefused {
            name: crate::dialog::shown_program(&refused.name),
            why: refused.why.clone(),
        };
        let d = crate::dialog::Dialog::error(&refused.name, refused.to_string());
        self.open_dialog(d);
    }

    /// [`State::spawn_app_activated`] for the command line `argv` of the desktop entry `app` itself,
    /// with no file handed to it: what a document shortcut ([`reprisefs::apps::document_file`])
    /// names opens as [`State::open_shortcut`] says.
    pub fn spawn_launcher_activated(
        &mut self,
        argv: &[std::ffi::OsString],
        app: &AppId,
        dir: Option<&std::path::Path>,
    ) {
        match reprisefs::apps::document_file(argv, dir) {
            Ok(None) => self.spawn_app_activated(argv, app, dir),
            Ok(Some(doc)) => self.open_shortcut(doc),
            Err(why) => self.exec_refused(&reprisefs::apps::ExecRefused {
                name: app.as_str().to_string(),
                why: Box::new(why),
            }),
        }
    }

    /// Open what a document shortcut names: a file as its desktop icon does, a folder in Explorer.
    fn open_shortcut(&mut self, doc: reprisefs::apps::Document) {
        let how = reprisefs::program::Confirm::on_open(self.config.confirm_scripts);
        self.open_document_at(doc, None, how, false)
    }
}

/// How long the check of a Run line may be silent before the box says so.
const LINE_WAIT: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 5000 });

/// What a Run line was found to name, off the loop.
/// How a desktop entry's start that its running instance does not take over D-Bus runs.
#[derive(Clone, Debug, PartialEq, Eq)]
enum OffBus {
    /// By its `Exec` ([`State::exec_app`]).
    Exec,
    /// As hand-typed line `cmd`, through the shell, which may expand its files; such a start goes
    /// to the instance only without a file.
    Shell(String),
}

#[derive(Debug, PartialEq)]
enum RunLine {
    Folder(std::path::PathBuf),
    Document(std::path::PathBuf),
    /// What the line names is not there.
    Missing(String),
    /// The line `sh` gets in place of the typed one: its program swapped for the Reprise one, or
    /// the program's path quoted.
    Instead(String),
    /// The Start menu entry the whole line names ([`reprisefs::apps::named`]).
    Named(Box<reprisefs::apps::AppEntry>),
    /// What opens it when it is an address ([`address_line`], [`own_address`]).
    Address(Vec<std::ffi::OsString>),
    /// An address of a kind that no program opens.
    NoOpener(String),
    /// A `file://` address of another computer, and the SMB address of the same.
    OtherComputer(String, String),
    /// Anything else, for `sh`.
    Command,
}

/// What Run does with `line` when it is an address or `C:\x`; None for an [`own_address`]. The box
/// says why a broken one opens nothing: `sh` would write it to the journal with the password in it.
fn address_line(line: &str) -> Option<RunLine> {
    use reprisefs::{dropdata, netshare};
    if let Some(server) = netshare::Address::parse(line) {
        let uri = server.uri();
        return Some(RunLine::Address(reprisefs::apps::open_folder_argv(uri.as_ref())));
    }
    if dropdata::is_web_url(line) {
        return Some(RunLine::Address(vec!["xdg-open".into(), line.into()]));
    }
    let shown = netshare::without_password(line);
    if let Some(share) = dropdata::file_uri_share(&shown) {
        return Some(RunLine::OtherComputer(shown, share));
    }
    let path = shown.trim_start_matches(['"', '\'']);
    let drive = reprisefs::apps::uri_scheme(path).filter(|s| s.len() == 1);
    if drive.is_some_and(|s| path[s.len()..].starts_with(":\\")) {
        return Some(RunLine::Missing(shown));
    }
    let word = shown.split_whitespace().next()?;
    let (scheme, _) = word.split_once("://")?;
    let named = |c: char| c.is_ascii_alphanumeric() || "+-.".contains(c);
    (!scheme.is_empty() && scheme.chars().all(named) && own_address(line).is_none())
        .then(|| RunLine::Missing(word.to_string()))
}

/// The type a program registers for the scheme of `line`, and `line` with that scheme in small
/// letters, when all of it is another program's address (`mailto:bob@nas`, `steam://run/1`).
fn own_address(line: &str) -> Option<(String, String)> {
    let typed = reprisefs::apps::uri_scheme(line)?;
    let (scheme, rest) = (typed.to_ascii_lowercase(), &line[typed.len()..]);
    let ours = ["file", "ssh"].contains(&scheme.as_str())
        || reprisefs::netshare::SCHEMES.contains(&scheme.as_str());
    let whole = rest.len() > 1 && !rest.contains(|c: char| c.is_whitespace() || c.is_control());
    // One letter is a drive's.
    (whole && !ours && scheme.len() > 1)
        .then(|| (format!("x-scheme-handler/{scheme}"), format!("{scheme}{rest}")))
}

/// First parts of an app id (`org.gnome.Calculator`) that no usual host name starts with.
const APP_ID_STARTS: [&str; 6] = ["com", "edu", "gov", "io", "net", "org"];

/// The country endings a bare address may have. `cc`, `md`, `mk`, `pm`, `ps`, `py`, `rs`, `sh`,
/// `so` and `tf` are left out: people have files that end so far more often than they type such a
/// site.
const COUNTRIES: &str = "\
    ad ae af ag ai al am ao aq ar as at au aw ax az ba bb bd be bf bg bh bi bj bl bm bn bo \
    bq br bs bt bv bw by bz ca cd cf cg ch ci ck cl cm cn co cr cu cv cw cx cy cz de dj dk \
    dm do dz ec ee eg eh er es et eu fi fj fk fm fo fr ga gb gd ge gf gg gh gi gl gm gn gp \
    gq gr gs gt gu gw gy hk hm hn hr ht hu id ie il im in io iq ir is it je jm jo jp ke kg \
    kh ki km kn kp kr kw ky kz la lb lc li lk lr ls lt lu lv ly ma mc me mf mg mh ml mm mn \
    mo mp mq mr ms mt mu mv mw mx my mz na nc ne nf ng ni nl no np nr nu nz om pa pe pf pg \
    ph pk pl pn pr pt pw qa re ro ru rw sa sb sc sd se sg si sj sk sl sm sn sr ss st su sv \
    sx sy sz tc td tg th tj tk tl tm tn to tr tt tv tw tz ua ug uk um us uy uz va vc ve \
    vg vi vn vu wf ws ye yt za zm zw";

/// The other endings a bare address may have, those a home's or a company's own network gives its
/// computers among them (`router.lan`).
const GENERAL_ENDINGS: &str = "\
    agency app arpa art biz blog cloud club com coop dev edu email gov group home info int \
    internal lan live local media mil mobi museum name net news online org page pro shop site \
    social space store studio tech top travel website wiki world xyz";

/// Run line `line` as an http address when it is one without its scheme: a host with a dot or a
/// port, and what follows it. A name that ends otherwise than [`COUNTRIES`] and
/// [`GENERAL_ENDINGS`] is a file's rather, and one like an app id a program's: each is a host
/// behind `www.`, with a port or with a path alone.
fn bare_address(line: &str) -> Option<String> {
    if line.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let host = line.split(['/', '?', '#']).next()?;
    let path = line[host.len()..].starts_with('/');
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) => (name, Some(port.parse::<u16>().ok()?)),
        None => (host, None),
    };
    let labels: Vec<&str> = name.split('.').collect();
    let label = |l: &&str| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-');
    if !labels.iter().all(label) {
        return None;
    }
    let ending = labels.last().filter(|_| labels.len() > 1);
    // An id's last part is a program's name, mostly in capitals and small letters.
    let app_id = |e: &str| {
        let title = e.starts_with(char::is_uppercase) && e.contains(char::is_lowercase);
        let starts = APP_ID_STARTS.iter().any(|s| labels[0].eq_ignore_ascii_case(s));
        labels.len() > 2 && (title || starts)
    };
    let domain = |e: &&str| {
        let word = e.chars().count() > 1 && e.chars().all(char::is_alphabetic);
        let mut endings = COUNTRIES.split(' ').chain(GENERAL_ENDINGS.split(' '));
        word && (path || !app_id(e) && endings.any(|l| e.eq_ignore_ascii_case(l)))
    };
    // Every other name in `.box` is rather a file's, as of a virtual machine.
    let lower = name.to_ascii_lowercase();
    let router = lower == "fritz.box" || lower.ends_with(".fritz.box");
    let host = port.is_some()
        || router
        || name.parse::<std::net::Ipv4Addr>().is_ok()
        || ending.is_some() && labels[0].eq_ignore_ascii_case("www")
        || ending.is_some_and(domain);
    host.then(|| format!("http://{line}"))
}

/// Run line `cmd` with `~/` before its first word when that is a path without a start
/// (`Documents/notes.txt`), for which `sh` writes its refusal to the journal alone.
fn below_home(cmd: &str) -> Option<String> {
    let cmd = cmd.trim();
    let quote = cmd.get(..1).filter(|c| ["\"", "'"].contains(c)).unwrap_or_default();
    let rest = &cmd[quote.len()..];
    let word = match quote {
        "" => rest.split_whitespace().next()?,
        quote => rest.split(quote).next()?,
    };
    let below = !word.starts_with(['/', '~']) && word.trim_end_matches('/').contains('/');
    below.then(|| format!("{quote}~/{rest}"))
}

/// What Run line `cmd`, which names no program, opens: the folder of `home` it names, by its path
/// below `home` or by its name in any case, else the web address `web`. None when anything else
/// is there by that name: a file's name never goes to the browser.
fn place_line(cmd: &str, home: Option<&std::path::Path>, web: Option<String>) -> Option<RunLine> {
    use std::path::{Component, Path};
    let name = reprisefs::apps::unquoted(cmd.trim()).unwrap_or(cmd.trim().to_string());
    let below = Path::new(name.trim_end_matches('/'));
    let named = below.is_relative() && !below.as_os_str().is_empty();
    let there = home.filter(|_| named).and_then(|home| {
        let exact = home.join(below);
        if exact.is_dir() {
            return Some(exact);
        }
        let wanted = below.to_string_lossy().to_lowercase();
        let entries = std::fs::read_dir(home).into_iter().flatten().flatten();
        (entries.filter(|e| e.file_name().to_string_lossy().to_lowercase() == wanted))
            .map(|e| e.path())
            .chain(exact.symlink_metadata().is_ok().then_some(exact))
            .min_by_key(|p| (!p.is_dir(), p.clone()))
    });
    match there {
        Some(p) if p.is_dir() => (below.components())
            .all(|c| matches!(c, Component::Normal(_)))
            .then_some(RunLine::Folder(p)),
        Some(_) => None,
        None => web.map(|url| RunLine::Address(vec!["xdg-open".into(), url.into()])),
    }
}

/// What a Run line does that starts with the path of `program` in quotes, `word`, and goes on with
/// `args`: `sh` reads no `~` inside quotes, so the program goes to it by its full path.
fn quoted_line(program: &std::path::Path, word: &str, args: &str) -> RunLine {
    match std::fs::metadata(program) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            RunLine::Missing(reprisefs::apps::unquoted(word).unwrap_or_else(|| word.to_string()))
        }
        _ => {
            // The scope is named after the program, which is read from the line as an `Exec=` one.
            let program = reprisefs::apps::exec_arg(&program.to_string_lossy());
            RunLine::Instead(format!("{program}{args}"))
        }
    }
}

/// What Run line `cmd` with program `word` does, `missing` saying whether `word` is on `PATH`. A
/// habit name starts its Reprise program, with any arguments, even when `PATH` has one of that
/// name (Wine puts a `notepad` there). Next a line that is `named`'s Start menu name starts that
/// entry, a one-word line only when no program of the name is on `PATH`: a longer one
/// (`LibreOffice Writer`) would run its first word with the rest as arguments.
fn program_line(
    cmd: &str,
    word: String,
    missing: bool,
    terminal: &str,
    named: Option<reprisefs::apps::AppEntry>,
) -> RunLine {
    match (crate::spawn::habit_line(cmd, &word, terminal), named) {
        (Some(line), _) => RunLine::Instead(line),
        (None, Some(app)) if missing || cmd.split_whitespace().nth(1).is_some() => {
            RunLine::Named(Box::new(app))
        }
        (None, _) if missing => RunLine::Missing(cmd.trim().to_string()),
        (None, _) => RunLine::Command,
    }
}

/// What a Run line `sh` reads as more than a program and its arguments does: one that starts
/// with a habit name and a space (`notepad "my notes.txt"`) starts the Reprise program, and one
/// that is `named`'s Start menu name (`Ken's Game`) starts that entry.
fn shell_line(cmd: &str, terminal: &str, named: Option<reprisefs::apps::AppEntry>) -> RunLine {
    let habit = cmd
        .split_whitespace()
        .next()
        .and_then(|word| crate::spawn::habit_line(cmd, word, terminal));
    match (habit, named) {
        (Some(line), _) => RunLine::Instead(line),
        (None, Some(app)) => RunLine::Named(Box::new(app)),
        (None, None) => RunLine::Command,
    }
}

/// Whether `path`, which is not there, reaches into one of `archives` (each with its type) that
/// opens as a compressed folder. Explorer lists the archive and says whether it holds the folder.
fn names_a_compressed_folder(
    path: &std::path::Path,
    archives: &[(std::path::PathBuf, String)],
    apps: &[reprisefs::apps::AppEntry],
) -> bool {
    let Some((file, _)) = reprisefs::archive::address(path) else {
        return false;
    };
    archives.iter().any(|(p, mime)| *p == file && reprisefs::archive::opens_as_folder(mime, apps))
}

/// Whether a Run line's path is a document to record as opened: a regular file with no execute
/// bit, since an executable it names runs instead, or, on a mount whose modes are fixed (FAT,
/// exFAT and NTFS can mark every file executable), one whose name's type `mime` is no program's.
fn names_a_document(meta: &std::fs::Metadata, mime: Option<&str>, fixed_modes: bool) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.is_file()
        && (meta.permissions().mode() & 0o111 == 0
            || fixed_modes && mime.is_some_and(|m| !PROGRAM_TYPES.contains(&m)))
}

const PROGRAM_TYPES: [&str; 5] = [
    "application/x-executable",
    "application/x-pie-executable",
    "application/x-sharedlib",
    "application/x-shellscript",
    "application/x-desktop",
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::harness::keys::*;
    use crate::window::WindowId;
    use reprisebus::testsession::TestDir as _;
    use smithay::reexports::wayland_server::Display;

    fn two_clients() -> (ClientId, ClientId) {
        let display: Display<()> = Display::new().expect("display");
        let mut dh = display.handle();
        let mut id = || {
            let (a, _b) = std::os::unix::net::UnixStream::pair().expect("pair");
            dh.insert_client(a, std::sync::Arc::new(NoData)).expect("client").id()
        };
        (id(), id())
    }

    struct NoData;
    impl smithay::reexports::wayland_server::backend::ClientData for NoData {}

    const MAPPED: bool = true;

    /// An unsandboxed window of `app`, run by `pid`.
    fn asking(app: Option<&DesktopId>, pid: Option<i32>, mapped: bool) -> Asking<'_> {
        Asking { app, pid, sandboxed: false, mapped }
    }

    #[test]
    fn only_the_focused_clients_token_with_a_serial_is_trusted() {
        let (focused, other) = two_clients();
        let (focused, other) = (Some(focused), Some(other));
        for (from, serial_ok, client, focus, trusted) in [
            ("the focused client", true, &focused, &focused, true),
            ("another client", true, &other, &focused, false),
            ("no client while nothing has the focus", true, &None, &None, false),
            ("the focused client, with no serial", false, &focused, &focused, false),
        ] {
            let got = client_token_trusted(serial_ok, client.clone(), focus.clone());
            assert_eq!(got, trusted, "{from}");
        }
    }

    #[test]
    fn a_client_minting_a_hundred_tokens_holds_only_the_cap() {
        let mut h = crate::harness::Harness::new();
        let mut c = h.connect();
        for _ in 0..100 {
            c.mint_token();
        }
        h.roundtrip(&mut c);
        assert_eq!(h.state.activation.tokens().count(), TOKENS_PER_CLIENT);
    }

    #[test]
    fn a_raise_grant_lasts_a_tokens_lifetime() {
        let at = Instant::now();
        let mut r = Raises::default();
        let id = |n: &str| Some(DesktopId::from_file_name(n).unwrap());
        r.grant(id("calc.desktop"), None, 0, None, at);
        assert!(
            !r.take(&asking(id("chars.desktop").as_ref(), None, MAPPED), 0, at).is_some(),
            "another program"
        );
        assert!(
            !r.take(&asking(None, None, MAPPED), 0, at).is_some(),
            "a window of no known program"
        );
        assert!(
            !r.take(&asking(id("calc.desktop").as_ref(), None, MAPPED), 0, at + TOKEN_LIFETIME)
                .is_some(),
            "expired"
        );
        r.grant(id("calc.desktop"), None, 0, None, at);
        r.grant(id("calc.desktop"), None, 0, None, at);
        let later = at + Duration::from_secs(1);
        assert!(r.take(&asking(id("calc.desktop").as_ref(), None, MAPPED), 0, later).is_some());
        assert!(
            !r.take(&asking(id("calc.desktop").as_ref(), None, MAPPED), 0, later).is_some(),
            "a second pick of the same program renews its grant, it doesn't add one"
        );
    }

    #[test]
    fn a_raise_grant_to_a_process_covers_its_own_windows_once() {
        let at = Instant::now();
        let (pid, other) = (i32::MAX - 406, i32::MAX - 407);
        let mut r = Raises::default();
        r.grant(None, Some(pid), 0, None, at);
        assert!(!r.take(&asking(None, Some(other), MAPPED), 0, at).is_some(), "another process");
        assert!(
            !r.take(&asking(None, None, MAPPED), 0, at).is_some(),
            "a window of no known process"
        );
        assert!(r.take(&asking(None, Some(pid), MAPPED), 0, at).is_some());
        assert!(!r.take(&asking(None, Some(pid), MAPPED), 0, at).is_some(), "once");
        r.grant(None, Some(pid), 0, None, at);
        assert!(
            !r.take(&asking(None, Some(pid), MAPPED), 0, at + TOKEN_LIFETIME).is_some(),
            "expired"
        );
    }

    #[test]
    fn a_raise_grant_lapses_once_the_user_turns_elsewhere_except_for_another_processs_first_map() {
        let at = Instant::now();
        let id = |n: &str| Some(DesktopId::from_file_name(n).unwrap());
        let chat = id("chat.desktop");
        let mut r = Raises::default();
        r.grant(chat.clone(), Some(7), 3, None, at);
        assert!(!r.take(&asking(chat.as_ref(), Some(7), MAPPED), 4, at).is_some(), "moved");
        assert!(
            !r.take(&asking(chat.as_ref(), Some(7), !MAPPED), 4, at).is_some(),
            "a first map by the granted process follows the turns"
        );
        assert!(
            !r.take(&asking(chat.as_ref(), None, !MAPPED), 4, at).is_some(),
            "a first map by a process not known"
        );
        let hold = |r: &mut Raises, pid: Option<i32>, turns: u64| {
            (r.take(&asking(chat.as_ref(), pid, !MAPPED), turns, at)).map(|a| a.hold)
        };
        assert_eq!(
            hold(&mut r, Some(8), 4),
            Some(Hold::Lifetime),
            "a first map by another process of the program keeps the grant's whole lifetime"
        );
        r.grant(chat.clone(), Some(7), 3, None, at);
        assert_eq!(
            hold(&mut r, Some(7), 3),
            Some(Hold::own(3)),
            "the granted process's first map before the user turns, only until the user does"
        );
        r.grant(chat.clone(), None, 3, None, at);
        assert!(
            r.take(&asking(chat.as_ref(), Some(7), !MAPPED), 4, at).is_none(),
            "a grant naming no process: the program is the one asked"
        );
        let picked = r.grant(chat.clone(), None, 3, None, at);
        r.heard(picked, None);
        assert_eq!(
            hold(&mut r, Some(7), 4),
            Some(Hold::Lifetime),
            "a program the ask started cold"
        );
    }

    #[test]
    fn a_newer_raise_grant_replaces_one_naming_the_same_app_or_process() {
        let at = Instant::now();
        let id = |n: &str| Some(DesktopId::from_file_name(n).unwrap());
        let mut r = Raises::default();
        r.grant(id("chat.desktop"), Some(7), 0, None, at);
        r.grant(None, Some(7), 0, None, at);
        assert!(!r.take(&asking(id("chat.desktop").as_ref(), None, MAPPED), 0, at).is_some());
        assert!(r.take(&asking(None, Some(7), MAPPED), 0, at).is_some());
    }

    #[test]
    fn word_of_a_picks_ask_leaves_a_newer_grant_for_the_same_app_alone() {
        let at = Instant::now();
        let chat = Some(DesktopId::from_file_name("chat.desktop").unwrap());
        let mut r = Raises::default();
        let picked = r.grant(chat.clone(), None, 3, None, at);
        r.grant(chat.clone(), Some(7), 3, None, at);
        r.heard(picked, None);
        assert!(
            r.take(&asking(chat.as_ref(), Some(7), !MAPPED), 4, at).is_none(),
            "the tray's grant to process 7 still follows the turns"
        );
    }

    fn program(client: &ClientId, pid: Option<i32>, app: Option<&str>) -> Minter {
        Minter { client: client.clone(), pid, app: app.map(String::from) }
    }

    #[test]
    fn a_clients_token_raises_only_until_the_user_turns_except_for_another_programs_first_map() {
        let (minter, launched) = two_clients();
        let own = program(&minter, Some(7), None);
        let other = program(&launched, Some(8), None);
        let input = Trust::Input { turns: 4, minter: Some(own.clone()) };
        let reprise = Trust::Reprise { turns: 4 };
        let (live, mapped) = (true, true);
        let (own, other) = (Some(&own), Some(&other));
        let turns = Some(Hold::own(4));
        assert_eq!(token_raises(Some(&input), live, mapped, own, 4), turns);
        assert_eq!(
            token_raises(Some(&input), live, mapped, own, 5),
            None,
            "the user turned to another program"
        );
        assert_eq!(
            token_raises(Some(&input), live, !mapped, own, 4),
            turns,
            "the minter's first map, only until the user turns"
        );
        assert_eq!(
            token_raises(Some(&input), live, !mapped, own, 5),
            None,
            "the minter's first map after the user turned"
        );
        assert_eq!(
            token_raises(Some(&input), live, !mapped, other, 5),
            Some(Hold::Lifetime),
            "a launched program's first map keeps the token's whole lifetime"
        );
        assert_eq!(
            token_raises(Some(&input), live, mapped, other, 5),
            None,
            "a launched program's window already mapped"
        );
        assert_eq!(
            token_raises(Some(&reprise), live, mapped, own, 4),
            Some(Hold::WhileTurns(4)),
            "Reprise's token, from a tray click"
        );
        for mapped in [mapped, !mapped] {
            assert_eq!(
                token_raises(Some(&reprise), live, mapped, other, 5),
                None,
                "Reprise's token after the user turned, for a launch's first map too"
            );
        }
        assert_eq!(token_raises(Some(&input), !live, mapped, own, 4), None, "expired");
        assert_eq!(token_raises(Some(&reprise), !live, !mapped, own, 4), None, "expired");
        assert_eq!(token_raises(None, live, !mapped, other, 4), None, "untrusted");
    }

    #[test]
    fn only_a_programs_own_raise_yields_to_another_programs_prompt() {
        let (prompt, later) = (crate::window::WindowId::next(), crate::window::WindowId::next());
        assert!(Hold::own(4).holds(4, None));
        assert!(!Hold::own(4).holds(4, Some(prompt)));
        assert!(!Hold::own(4).holds(5, None), "turned");
        let granted = Hold::OwnWhileTurns { turns: 4, over: Some(prompt) };
        assert!(granted.holds(4, Some(prompt)), "granted over that prompt");
        assert!(!granted.holds(4, Some(later)), "another prompt took the keyboard since");
        assert!(Hold::WhileTurns(4).holds(4, Some(prompt)), "Reprise's token");
        assert!(!Hold::WhileTurns(4).holds(5, None), "turned");
        assert!(Hold::Lifetime.holds(5, Some(prompt)), "a launch's first map");
    }

    #[test]
    fn another_connection_of_the_same_process_or_sandboxed_app_is_the_same_program() {
        let (a, b) = two_clients();
        let flatpak = Some("org.example.Chat");
        assert!(program(&a, Some(7), None).same_program(&program(&b, Some(7), None)));
        assert!(program(&a, Some(7), flatpak).same_program(&program(&b, Some(8), flatpak)));
        assert!(
            !program(&a, Some(7), None).same_program(&program(&b, Some(8), None)),
            "a helper process"
        );
        assert!(!program(&a, None, None).same_program(&program(&b, None, None)), "neither known");
    }

    #[test]
    fn a_connection_without_client_state_is_its_own_minter_and_no_other() {
        let mut h = Harness::new();
        let mut sockets = Vec::new();
        let mut connect = || {
            let (a, b) = std::os::unix::net::UnixStream::pair().expect("pair");
            sockets.push(b);
            h.state.dh.insert_client(a, std::sync::Arc::new(NoData)).expect("client").id()
        };
        let (x, y) = (connect(), connect());
        let own = h.state.program_of(&x);
        let input = Trust::Input { turns: 4, minter: Some(own.clone()) };
        assert_eq!(
            token_raises(Some(&input), true, false, Some(&h.state.program_of(&x)), 5),
            None,
            "its own first map after the user turned"
        );
        assert_eq!(
            token_raises(Some(&input), true, false, Some(&h.state.program_of(&y)), 5),
            Some(Hold::Lifetime),
            "another connection of the same process"
        );
    }

    #[test]
    fn only_input_to_another_client_or_to_reprise_is_a_turn() {
        let (a, b) = two_clients();
        let (app, portal) = (|| false, || true);
        let mut turns = Turns::default();
        turns.moved_to(Some(a.clone()), app);
        turns.moved_to(Some(a.clone()), app);
        assert_eq!(turns.count(), 1, "more input to the same client");
        turns.moved_to(Some(b.clone()), portal);
        assert_eq!(turns.count(), 1, "input to the portal's dialog");
        turns.moved_to(Some(b), app);
        turns.moved_to(None, app);
        turns.moved_to(None, app);
        assert_eq!(turns.count(), 3);
        turns.moved_to(Some(a), app);
        assert_eq!(turns.count(), 4, "back to the first");
    }

    /// Program `a`'s sheet and folder, program `b`'s other window, and a token `a` minted on a
    /// click on its folder while it had the keyboard.
    struct Minted {
        h: Harness,
        a: TestClient,
        sheet: Toplevel,
        folder: Toplevel,
        b: TestClient,
        other: Toplevel,
        token: String,
    }

    fn minted() -> Minted {
        let (mut h, mut a, sheet) = Harness::new().screen_and_window("test.sheet", 300, 200);
        let folder = h.map_toplevel(&mut a, "test.folder", 300, 200);
        let (b, other) = h.client("test.other", 300, 200);
        let click = click_on(&mut h, &mut a, folder);
        a.token_on(click, folder);
        h.roundtrip(&mut a);
        let token = a.side.tokens.last().expect("a token").clone();
        Minted { h, a, sheet, folder, b, other, token }
    }

    impl Minted {
        fn present(&mut self, token: &str, t: Toplevel) {
            self.a.activate(token, t);
            self.h.roundtrip(&mut self.a);
        }

        /// A click into `other` where no window lies over it: the user turns to it.
        fn click_other(&mut self) {
            user_click(&mut self.h, &mut self.b, self.other, Corner::BottomRight);
        }
    }

    enum Corner {
        TopLeft,
        BottomRight,
    }

    /// A click near `corner` of `t`'s client area, as the user makes it: the windows cascade,
    /// so the first window's top-left and the last one's bottom-right lie clear.
    fn user_click(h: &mut Harness, c: &mut TestClient, t: Toplevel, corner: Corner) {
        let w = h.state.win(t.id).expect("the window");
        let r = w.geom.client;
        let (x, y) = match corner {
            Corner::TopLeft => (w.x + r.x + 8, w.y + r.y + 8),
            Corner::BottomRight => (w.x + r.x + r.width - 8, w.y + r.y + r.height - 8),
        };
        h.click(f64::from(x), f64::from(y));
        h.roundtrip(c);
        assert_eq!(h.state.focused, Some(t.id), "the click lands on the window");
    }

    #[test]
    fn a_token_minted_and_used_with_the_keyboard_raises_the_programs_other_window() {
        let mut m = minted();
        let token = m.token.clone();
        m.present(&token, m.sheet);
        assert_eq!(m.h.state.focused, Some(m.sheet.id));
    }

    #[test]
    fn a_token_used_after_the_keyboard_moved_on_flashes_the_task_button() {
        let mut m = minted();
        m.click_other();
        let token = m.token.clone();
        m.present(&token, m.sheet);
        assert_eq!(m.h.state.focused, Some(m.other.id));
        assert!((m.h.state.win(m.sheet.id)).is_some_and(|w| w.attention.is_some()));
    }

    #[test]
    fn a_token_reprise_minted_raises_a_window_wherever_the_keyboard_is() {
        let mut m = minted();
        m.click_other();
        let token = m.h.state.new_activation_token();
        m.present(&token, m.sheet);
        assert_eq!(m.h.state.focused, Some(m.sheet.id));
    }

    impl Minted {
        /// A polkit box maps and takes the keyboard from `a`, a while after the user's last input.
        fn prompt_maps(&mut self) -> (TestClient, Toplevel) {
            self.h.state.turns.age_client_input(crate::mapfocus::JUST_TYPED);
            let mut p = self.h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
            let prompt = self.h.map_toplevel(&mut p, "reprise.polkit", 300, 200);
            assert_eq!(self.h.state.focused, Some(prompt.id), "the box takes the keyboard");
            (p, prompt)
        }
    }

    #[test]
    fn a_token_minted_before_a_prompt_does_not_take_the_keyboard_back() {
        let mut m = minted();
        let (_p, prompt) = m.prompt_maps();
        let token = m.token.clone();
        m.present(&token, m.sheet);
        assert_eq!(m.h.state.focused, Some(prompt.id));
        assert!((m.h.state.win(m.sheet.id)).is_some_and(|w| w.attention.is_some()));
    }

    #[test]
    fn a_new_window_with_a_token_minted_before_a_prompt_maps_behind_it() {
        let mut m = minted();
        let (_p, prompt) = m.prompt_maps();
        let new = m.h.open_toplevel(&mut m.a, "test.new", |_| {});
        let token = m.token.clone();
        map_with_token(&mut m.h, &mut m.a, &token, new);
        assert_eq!(m.h.state.focused, Some(prompt.id));
    }

    #[test]
    fn a_launched_programs_first_window_opens_under_a_prompt_until_that_closes() {
        let mut m = minted();
        let (mut p, prompt) = m.prompt_maps();
        let mut launched = m.h.connect_as(i32::MAX - 403);
        let new = m.h.open_toplevel(&mut launched, "test.new", |_| {});
        map_with_token(&mut m.h, &mut launched, &m.token, new);
        assert_eq!(m.h.state.focused, Some(prompt.id));
        assert_eq!(launched.side.enters, 0);
        assert!((m.h.state.win(new.id)).is_some_and(|w| w.attention.is_some()));
        p.destroy(prompt);
        m.h.roundtrip(&mut p);
        assert_eq!(m.h.state.focused, Some(new.id));
    }

    /// Program `pid`'s `chat`, then a polkit box that takes the keyboard from it; Reprise grants
    /// the program a raise before the box maps (`before`) or while it has the keyboard. The
    /// program then asks to raise `chat` with a token that carries no trust of its own.
    fn granted_around_a_prompt(pid: i32, before: bool) -> (Harness, Toplevel, Toplevel) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut app = h.connect_as(pid);
        let chat = h.map_toplevel(&mut app, "test.chat", 300, 200);
        if before {
            h.state.grant_raise(None, Some(pid));
        }
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut p, "reprise.polkit", 300, 200);
        assert_eq!(h.state.focused, Some(prompt.id), "the box takes the keyboard");
        if !before {
            h.state.grant_raise(None, Some(pid));
        }
        app.mint_token();
        h.roundtrip(&mut app);
        let token = app.side.tokens.last().expect("a token").clone();
        app.activate(&token, chat);
        h.roundtrip(&mut app);
        (h, chat, prompt)
    }

    #[test]
    fn a_raise_granted_while_a_prompt_has_the_keyboard_raises_over_it() {
        let (h, chat, _) = granted_around_a_prompt(i32::MAX - 401, false);
        assert_eq!(h.state.focused, Some(chat.id));
    }

    #[test]
    fn a_raise_granted_before_a_prompt_took_the_keyboard_yields_to_it() {
        let (h, chat, prompt) = granted_around_a_prompt(i32::MAX - 402, true);
        assert_eq!(h.state.focused, Some(prompt.id));
        assert!((h.state.win(chat.id)).is_some_and(|w| w.attention.is_some()));
    }

    /// Program `a`, whose `folder` minted `token` on a click while it had the keyboard, and
    /// program `b`'s `other`.
    struct Left {
        h: Harness,
        a: TestClient,
        folder: Toplevel,
        /// Its client stays connected while the test runs.
        b: (TestClient, Toplevel),
        token: String,
    }

    fn desk() -> Harness {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h
    }

    fn mint_in(mut h: Harness, mut a: TestClient, b_pid: i32) -> Left {
        let folder = h.map_toplevel(&mut a, "test.folder", 300, 200);
        let mut b = h.connect_as(b_pid);
        let other = h.map_toplevel(&mut b, "test.other", 300, 200);
        let click = click_on(&mut h, &mut a, folder);
        a.token_on(click, folder);
        h.roundtrip(&mut a);
        let token = a.side.tokens.last().expect("a token").clone();
        Left { h, a, folder, b: (b, other), token }
    }

    /// [`mint_in`] for program `a` running as `a_pid`, after which the user clicked into `other`.
    fn left(a_pid: i32, b_pid: i32) -> Left {
        let mut h = desk();
        let a = h.connect_as(a_pid);
        let mut l = mint_in(h, a, b_pid);
        l.turn_away();
        l
    }

    /// `t` asks for activation on `token` before its first buffer, then maps.
    fn map_with_token(h: &mut Harness, c: &mut TestClient, token: &str, t: Toplevel) {
        ask_with_token(h, c, token, t);
        h.resize_self(c, t, 300, 200);
    }

    fn ask_with_token(h: &mut Harness, c: &mut TestClient, token: &str, t: Toplevel) {
        c.activate(token, t);
        h.roundtrip(c);
    }

    /// `c` hides `t` with a null buffer.
    pub(crate) fn hide(h: &mut Harness, c: &mut TestClient, t: Toplevel) {
        let surface = c.side.shells[t.shell].surface.clone();
        surface.attach(None, 0, 0);
        surface.commit();
        h.roundtrip(c);
        c.side.shells[t.shell].size = (0, 0);
        surface.commit();
        h.roundtrip(c);
        assert!(!h.state.win(t.id).expect("the window").mapped, "hidden");
    }

    impl Left {
        /// A click into `other` where no window lies over it.
        fn turn_away(&mut self) {
            user_click(&mut self.h, &mut self.b.0, self.b.1, Corner::BottomRight);
        }

        /// `a` hides its `folder` with a null buffer.
        fn hide_folder(&mut self) {
            hide(&mut self.h, &mut self.a, self.folder);
        }

        /// `a` shows its hidden `folder` again.
        fn show_folder(&mut self) {
            let folder = self.folder;
            self.h.resize_self(&mut self.a, folder, 300, 200);
        }

        fn flashed(&self, t: Toplevel) -> bool {
            assert_eq!(self.h.state.focused, Some(self.b.1.id), "the other keeps it");
            (self.h.state.win(t.id)).is_some_and(|w| w.attention.is_some())
        }
    }

    #[test]
    fn a_token_used_after_the_user_left_its_program_still_focuses_a_launched_programs_first_map() {
        let mut l = left(i32::MAX - 466, i32::MAX - 467);
        let mut c = l.h.connect_as(i32::MAX - 468);
        let new = l.h.open_toplevel(&mut c, "test.new", |_| {});
        map_with_token(&mut l.h, &mut c, &l.token, new);
        assert_eq!(l.h.state.focused, Some(new.id));
    }

    #[test]
    fn a_token_used_after_the_user_left_its_program_flashes_a_new_window_of_its_own() {
        let mut l = left(i32::MAX - 469, i32::MAX - 470);
        let new = l.h.open_toplevel(&mut l.a, "test.new", |_| {});
        map_with_token(&mut l.h, &mut l.a, &l.token, new);
        assert!(l.flashed(new));
    }

    #[test]
    fn a_token_used_after_the_user_left_its_program_does_not_raise_its_window_shown_again() {
        let mut l = left(i32::MAX - 471, i32::MAX - 472);
        l.hide_folder();
        let folder = l.folder;
        map_with_token(&mut l.h, &mut l.a, &l.token, folder);
        assert_eq!(l.h.state.focused, Some(l.b.1.id));
    }

    #[test]
    fn a_new_window_asked_for_before_the_user_left_its_program_and_mapped_after_flashes() {
        let mut h = desk();
        let a = h.connect_as(i32::MAX - 475);
        let mut l = mint_in(h, a, i32::MAX - 476);
        let new = l.h.open_toplevel(&mut l.a, "test.new", |_| {});
        ask_with_token(&mut l.h, &mut l.a, &l.token, new);
        l.turn_away();
        l.h.resize_self(&mut l.a, new, 300, 200);
        assert!(l.flashed(new));
    }

    #[test]
    fn a_window_asked_for_before_the_user_left_its_program_and_shown_again_after_stays_behind() {
        let mut h = desk();
        let a = h.connect_as(i32::MAX - 477);
        let mut l = mint_in(h, a, i32::MAX - 478);
        l.hide_folder();
        let folder = l.folder;
        ask_with_token(&mut l.h, &mut l.a, &l.token, folder);
        l.turn_away();
        l.h.resize_self(&mut l.a, folder, 300, 200);
        assert_eq!(l.h.state.focused, Some(l.b.1.id));
    }

    /// Program `a`'s `folder` holds the keyboard, `b`'s `other` behind it.
    fn holding(a_pid: i32, b_pid: i32) -> Left {
        let mut h = desk();
        let a = h.connect_as(a_pid);
        mint_in(h, a, b_pid)
    }

    #[test]
    fn a_window_hidden_and_shown_again_at_once_keeps_the_keyboard() {
        let mut l = holding(i32::MAX - 484, i32::MAX - 485);
        l.hide_folder();
        l.show_folder();
        assert_eq!(l.h.state.focused, Some(l.folder.id));
    }

    #[test]
    fn a_window_shown_again_at_once_after_a_click_into_another_program_maps_behind_flashing() {
        let mut l = holding(i32::MAX - 486, i32::MAX - 487);
        l.hide_folder();
        l.turn_away();
        l.show_folder();
        assert!(l.flashed(l.folder));
    }

    #[test]
    fn a_programs_next_window_after_its_window_left_with_the_keyboard_takes_it() {
        let mut l = holding(i32::MAX - 488, i32::MAX - 489);
        l.hide_folder();
        let next = l.h.map_toplevel(&mut l.a, "test.next", 300, 200);
        assert_eq!(l.h.state.focused, Some(next.id));
    }

    #[test]
    fn a_programs_next_window_after_a_click_into_the_window_that_got_the_keyboard_flashes() {
        let mut l = holding(i32::MAX - 490, i32::MAX - 491);
        l.hide_folder();
        l.turn_away();
        let next = l.h.map_toplevel(&mut l.a, "test.next", 300, 200);
        assert!(l.flashed(next));
    }

    #[test]
    fn a_window_shown_again_at_once_after_a_turn_is_weighed_as_a_new_map() {
        let mut l = holding(i32::MAX - 500, i32::MAX - 501);
        let second = l.h.map_toplevel(&mut l.a, "test.second", 300, 200);
        l.h.state.focus_window(l.folder.id);
        l.h.roundtrip(&mut l.a);
        l.hide_folder();
        assert_eq!(l.h.state.focused, Some(second.id), "the keyboard falls back");
        // A key into the other program, then one into `second`: two turns.
        for (w, c) in [(l.b.1, &mut l.b.0), (second, &mut l.a)] {
            l.h.state.focus_window(w.id);
            l.h.key(KEY_A, true);
            l.h.key(KEY_A, false);
            l.h.roundtrip(c);
        }
        l.show_folder();
        assert_eq!(
            l.h.state.focused,
            Some(l.folder.id),
            "a window of the program holding the keyboard takes it"
        );
    }

    impl Left {
        /// `folder` hides with the keyboard, which falls to `other`.
        fn hide_to_other(&mut self) {
            self.hide_folder();
            assert_eq!(self.h.state.focused, Some(self.b.1.id), "the keyboard falls");
        }

        fn key_into_other(&mut self) {
            self.h.key(KEY_A, true);
            self.h.key(KEY_A, false);
            self.h.roundtrip(&mut self.b.0);
        }
    }

    #[test]
    fn a_window_shown_again_at_once_after_keys_into_the_window_the_keyboard_fell_to_takes_it() {
        let mut l = holding(i32::MAX - 2940, i32::MAX - 2941);
        l.hide_to_other();
        l.key_into_other();
        l.key_into_other();
        l.show_folder();
        assert_eq!(l.h.state.focused, Some(l.folder.id));
    }

    #[test]
    fn a_window_shown_again_at_once_after_keys_then_a_click_into_the_same_window_flashes() {
        let mut l = holding(i32::MAX - 2942, i32::MAX - 2943);
        l.hide_to_other();
        l.key_into_other();
        user_click(&mut l.h, &mut l.b.0, l.b.1, Corner::BottomRight);
        l.show_folder();
        assert!(l.flashed(l.folder), "a click after the key ends it");
    }

    #[test]
    fn a_window_shown_again_at_once_after_a_key_reprise_kept_flashes() {
        let mut l = holding(i32::MAX - 2944, i32::MAX - 2945);
        let (mods, keysym) = crate::config::parse_keybind("Pause").expect("a key");
        let bind = crate::config::Keybind {
            mods,
            trigger: crate::config::Trigger::Key(keysym),
            action: crate::config::Action::Center,
        };
        l.h.state.config.keybinds.insert(0, bind);
        l.hide_to_other();
        l.key_into_other();
        let turns = l.h.state.turns.count();
        l.h.key(KEY_PAUSE, true);
        l.h.key(KEY_PAUSE, false);
        l.h.roundtrip(&mut l.b.0);
        assert_eq!(l.h.state.turns.count(), turns + 1);
        l.show_folder();
        assert!(l.flashed(l.folder));
    }

    #[test]
    fn a_window_shown_again_at_once_after_the_keyboard_moved_on_unasked_maps_behind() {
        let mut l = holding(i32::MAX - 2946, i32::MAX - 2947);
        l.hide_to_other();
        let mut c = l.h.connect_as(i32::MAX - 2948);
        let third = l.h.map_toplevel(&mut c, "test.third", 300, 200);
        l.h.state.focus_window(third.id);
        l.h.roundtrip(&mut c);
        let turns = l.h.state.turns.count();
        l.show_folder();
        assert_eq!(l.h.state.turns.count(), turns);
        assert_eq!(l.h.state.focused, Some(third.id));
        let folder = l.h.state.win(l.folder.id).expect("folder");
        assert!(folder.attention.is_some());
    }

    impl Left {
        /// `a` drops its `folder` with the keyboard, which falls to `other`: a toolkit hiding a
        /// window by destroying its toplevel.
        fn drop_folder(&mut self) {
            self.a.destroy(self.folder);
            self.h.roundtrip(&mut self.a);
            assert!(self.h.state.win(self.folder.id).is_none(), "gone");
            assert_eq!(self.h.state.focused, Some(self.b.1.id), "the keyboard falls");
        }

        /// `a` makes its `folder` again as a new toplevel.
        fn remake_folder(&mut self) -> Toplevel {
            self.h.map_toplevel(&mut self.a, "test.folder", 300, 200)
        }
    }

    #[test]
    fn a_window_made_again_at_once_after_keys_into_the_window_the_keyboard_fell_to_takes_it() {
        let mut l = holding(i32::MAX - 2949, i32::MAX - 2950);
        l.drop_folder();
        l.key_into_other();
        l.key_into_other();
        let again = l.remake_folder();
        assert_eq!(l.h.state.focused, Some(again.id));
    }

    #[test]
    fn a_window_made_again_after_a_click_into_the_window_the_keyboard_fell_to_flashes() {
        let mut l = holding(i32::MAX - 2951, i32::MAX - 2952);
        l.drop_folder();
        l.turn_away();
        let again = l.remake_folder();
        assert!(l.flashed(again));
    }

    #[test]
    fn another_programs_window_like_the_one_that_left_does_not_take_its_place() {
        let mut l = holding(i32::MAX - 2953, i32::MAX - 2954);
        l.drop_folder();
        let mut c = l.h.connect_as(i32::MAX - 2955);
        let stranger = l.h.map_toplevel(&mut c, "test.folder", 300, 200);
        assert!(l.flashed(stranger));
    }

    #[test]
    fn a_box_of_the_program_in_the_gap_leaves_the_place_to_the_window_made_again() {
        let mut l = holding(i32::MAX - 2956, i32::MAX - 2957);
        l.drop_folder();
        l.key_into_other();
        let dialog = l.h.map_titled(&mut l.a, "test.folder", "Saving", (200, 100));
        assert!(l.flashed(dialog));
        let again = l.remake_folder();
        assert_eq!(l.h.state.focused, Some(again.id));
    }

    #[test]
    fn a_window_made_again_past_half_a_second_after_keys_into_another_program_flashes() {
        let mut l = holding(i32::MAX - 2958, i32::MAX - 2959);
        l.drop_folder();
        l.key_into_other();
        for d in &mut l.h.state.departures {
            d.frame.at -= std::time::Duration::from_millis(500);
        }
        let again = l.remake_folder();
        assert!(l.flashed(again));
    }

    #[test]
    fn a_window_made_again_in_the_place_of_one_without_the_keyboard_is_weighed_as_new() {
        let mut l = holding(i32::MAX - 2961, i32::MAX - 2962);
        let second = l.h.map_toplevel(&mut l.a, "test.second", 300, 200);
        l.h.state.focus_window(l.folder.id);
        l.h.roundtrip(&mut l.a);
        l.a.destroy(second);
        l.h.roundtrip(&mut l.a);
        let again = l.h.map_toplevel(&mut l.a, "test.second", 300, 200);
        assert_eq!(l.h.state.focused, Some(again.id), "a window of the focused program takes it");
    }

    #[test]
    fn a_background_window_made_again_at_once_maps_behind_without_flashing() {
        let mut l = holding(i32::MAX - 2963, i32::MAX - 2964);
        let (b, other) = (&mut l.b.0, l.b.1);
        b.destroy(other);
        l.h.roundtrip(b);
        let again = l.h.map_toplevel(b, "test.other", 300, 200);
        assert_eq!(l.h.state.focused, Some(l.folder.id));
        let again = l.h.state.win(again.id).expect("again");
        assert!(again.attention.is_none());
    }

    #[test]
    fn the_next_box_after_keys_into_the_window_the_keyboard_fell_to_flashes() {
        use crate::window::FIXED_DIALOG_TAG;
        let mut h = desk();
        let mut b = h.connect_as(i32::MAX - 2965);
        let other = h.map_toplevel(&mut b, "test.other", 300, 200);
        // The next key there is no turn.
        h.tap_key(KEY_A);
        let mut job = h.connect_as(i32::MAX - 2966);
        let first = h.map_dialog(&mut job, "test.job", None, FIXED_DIALOG_TAG, (200, 100));
        h.state.focus_window(first.id);
        h.roundtrip(&mut job);
        job.destroy(first);
        h.roundtrip(&mut job);
        assert_eq!(h.state.focused, Some(other.id), "the keyboard falls");
        h.tap_key(KEY_A);
        h.roundtrip(&mut b);
        let next = h.map_dialog(&mut job, "test.job", None, FIXED_DIALOG_TAG, (200, 100));
        assert_eq!(h.state.focused, Some(other.id));
        let next = h.state.win(next.id).expect("the next box");
        assert!(next.attention.is_some());
    }

    #[test]
    fn an_x11_main_window_shown_again_at_once_takes_the_keyboard_back() {
        type Map = fn(
            &mut Harness,
            &crate::harness::x11::X11Client,
            &str,
            i32,
            i32,
        ) -> crate::window::WindowId;
        let maps: [(&str, Map); 2] =
            [("plain", Harness::map_x11), ("transient for the root", Harness::map_x11_for_root)];
        for (window, map) in maps {
            let mut h = desk();
            let x = h.connect_x11();
            let mut b = h.connect_as(i32::MAX - 2960);
            let other = h.map_toplevel(&mut b, "test.other", 300, 200);
            let game = map(&mut h, &x, "test.game", 300, 200);
            assert!(h.state.owner(game).is_none(), "{window}: a main window");
            h.state.focus_window(game);
            let xid = h.hide_x11(&x, game);
            assert_eq!(h.state.focused, Some(other.id), "{window}: the keyboard falls");
            let again = h.show_x11(&x, xid);
            assert_eq!(h.state.focused, Some(again), "{window}");
        }
    }

    #[test]
    fn every_key_and_press_counts_as_input_also_where_it_is_no_turn() {
        let (a, _) = two_clients();
        let mut turns = Turns::default();
        turns.moved(Some(a.clone()), true, || false);
        let (mark, inputs) = (turns.mark(), turns.inputs());
        turns.moved(Some(a.clone()), true, || false);
        assert_eq!(turns.inputs(), inputs + 1, "typing on in one window");
        turns.moved(Some(a), true, || true);
        assert_eq!(turns.inputs(), inputs + 2, "typing in the portal's dialog");
        assert_eq!(turns.mark(), mark);
        turns.moved(None, false, || false);
        assert_eq!(turns.inputs(), inputs + 3, "a press on Reprise");
    }

    #[test]
    fn only_keys_into_one_client_keep_a_mark() {
        let (a, b) = two_clients();
        let app = || false;
        let mut turns = Turns::default();
        turns.moved(Some(a.clone()), false, app);
        let m = turns.mark();
        assert!(turns.only_keys_into(m, Some(&b)), "no input since");
        turns.moved(Some(b.clone()), true, app);
        turns.moved(Some(b.clone()), true, app);
        assert!(turns.only_keys_into(m, Some(&b)), "keys into b");
        assert!(!turns.only_keys_into(m, Some(&a)), "keys into another than a");
        assert!(!turns.only_keys_into(m, None), "keys into a client, not Reprise");
        let mut pressed = Turns::default();
        pressed.moved(Some(a.clone()), false, app);
        let m = pressed.mark();
        pressed.moved(Some(a.clone()), false, app);
        assert_eq!(pressed.count(), m.count, "a press into the same client is no turn");
        assert!(!pressed.only_keys_into(m, Some(&a)));
        let mut reprise = Turns::default();
        let m = reprise.mark();
        reprise.moved(None, true, app);
        assert!(!reprise.only_keys_into(m, None));
        let mut back = Turns::default();
        back.moved(Some(a.clone()), true, app);
        let m = back.mark();
        back.moved(Some(b.clone()), true, app);
        back.moved(Some(a.clone()), true, app);
        assert!(!back.only_keys_into(m, Some(&a)), "two turns, back to a");
    }

    #[test]
    fn a_token_used_after_the_user_left_its_program_flashes_a_window_of_its_second_connection() {
        let mut l = left(i32::MAX - 479, i32::MAX - 480);
        let mut again = l.h.connect_as(i32::MAX - 479);
        let new = l.h.open_toplevel(&mut again, "test.new", |_| {});
        map_with_token(&mut l.h, &mut again, &l.token, new);
        assert!(l.flashed(new));
    }

    #[test]
    fn a_token_used_after_the_user_left_its_sandboxed_app_flashes_a_window_of_another_process() {
        const APP: &str = "org.example.Chat";
        let mut h = desk();
        let a = h.connect_in_flatpak_as(APP, i32::MAX - 481);
        let mut l = mint_in(h, a, i32::MAX - 482);
        l.turn_away();
        let mut helper = l.h.connect_in_flatpak_as(APP, i32::MAX - 483);
        let new = l.h.open_toplevel(&mut helper, "test.new", |_| {});
        map_with_token(&mut l.h, &mut helper, &l.token, new);
        assert!(l.flashed(new));
    }

    #[test]
    fn an_activation_asked_a_token_lifetime_before_the_first_map_flashes_the_task_button() {
        let mut m = minted();
        m.click_other();
        let mut c = m.h.connect_as(i32::MAX - 465);
        let new = m.h.open_toplevel(&mut c, "test.new", |_| {});
        let token = m.h.state.new_activation_token();
        c.activate(&token, new);
        m.h.roundtrip(&mut c);
        let win = m.h.state.win_mut(new.id).expect("the new window");
        win.activate_on_map =
            (win.activate_on_map).map(|a| Ask { made: a.made - TOKEN_LIFETIME, ..a });
        m.h.resize_self(&mut c, new, 300, 200);
        assert_eq!(m.h.state.focused, Some(m.other.id));
        assert!((m.h.state.win(new.id)).is_some_and(|w| w.attention.is_some()));
    }

    #[test]
    fn a_token_used_after_the_user_left_its_program_and_came_back_flashes() {
        let mut m = minted();
        m.click_other();
        let folder = m.folder;
        user_click(&mut m.h, &mut m.a, folder, Corner::TopLeft);
        let token = m.token.clone();
        m.present(&token, m.sheet);
        assert_eq!(m.h.state.focused, Some(folder.id));
        assert!((m.h.state.win(m.sheet.id)).is_some_and(|w| w.attention.is_some()));
    }

    #[test]
    fn a_token_from_a_launcher_that_closed_as_it_launched_raises_the_running_window() {
        let mut m = minted();
        m.a.destroy(m.folder);
        m.a.destroy(m.sheet);
        m.h.roundtrip(&mut m.a);
        assert_eq!(m.h.state.focused, Some(m.other.id), "the keyboard falls back");
        let mut c = m.h.connect();
        let running = m.h.map_toplevel(&mut c, "test.running", 300, 200);
        m.h.state.focus_window(m.other.id);
        m.h.roundtrip(&mut m.b);
        c.activate(&m.token, running);
        m.h.roundtrip(&mut c);
        assert_eq!(m.h.state.focused, Some(running.id));
    }

    impl Minted {
        /// The sheet stayed behind and asks for attention.
        fn sheet_flashed(&self) -> bool {
            self.h.state.focused != Some(self.sheet.id)
                && (self.h.state.win(self.sheet.id)).is_some_and(|w| w.attention.is_some())
        }
    }

    #[test]
    fn a_token_used_after_a_key_another_program_heard_flashes_the_task_button() {
        let mut m = minted();
        m.h.state.focus_window(m.other.id);
        m.h.roundtrip(&mut m.b);
        m.h.key(KEY_A, true);
        m.h.key(KEY_A, false);
        m.h.roundtrip(&mut m.b);
        let token = m.token.clone();
        m.present(&token, m.sheet);
        assert!(m.sheet_flashed());
    }

    #[test]
    fn a_token_used_after_a_tap_on_another_program_flashes_the_task_button() {
        let mut m = minted();
        m.h.add_touchscreen();
        m.b.bind_touch();
        m.h.roundtrip(&mut m.b);
        let w = m.h.state.win(m.other.id).expect("other");
        let r = w.geom.client;
        let (x, y) = (w.x + r.x + r.width - 8, w.y + r.y + r.height - 8);
        m.h.tap(f64::from(x), f64::from(y));
        m.h.roundtrip(&mut m.b);
        let token = m.token.clone();
        m.present(&token, m.sheet);
        assert!(m.sheet_flashed());
    }

    #[test]
    fn a_token_used_after_a_desktop_switch_by_the_wheel_flashes_the_task_button() {
        let mut m = minted();
        m.h.state.desktops.count = 2;
        m.h.state.move_to_desktop(&[m.other.id], 1);
        m.h.state.desktop_wheel(120, 0.0);
        m.h.roundtrip(&mut m.b);
        assert_eq!(m.h.state.desktops.current, 1);
        assert_eq!(m.h.state.focused, Some(m.other.id));
        let token = m.token.clone();
        m.present(&token, m.sheet);
        assert!(m.sheet_flashed());
    }

    #[test]
    fn a_token_used_after_a_tap_on_another_programs_window_under_its_modal_dialog_flashes() {
        let mut m = minted();
        m.h.add_touchscreen();
        m.b.bind_touch();
        let other = m.other;
        let modal = m.h.map_modal(&mut m.b, "test.modal", other, (100, 60));
        m.h.state.focus_window(m.folder.id);
        m.h.roundtrip(&mut m.a);
        let w = m.h.state.win(other.id).expect("other");
        let r = w.geom.client;
        let (x, y) = (w.x + r.x + r.width - 8, w.y + r.y + r.height - 8);
        let over = m.h.state.win(modal.id).expect("modal").frame_rect();
        assert!(!over.contains(x, y), "the tap lands beside the dialog");
        m.h.tap(f64::from(x), f64::from(y));
        m.h.roundtrip(&mut m.b);
        assert_eq!(m.h.state.focused, Some(modal.id));
        let token = m.token.clone();
        m.present(&token, m.sheet);
        assert!(m.sheet_flashed());
    }

    #[test]
    fn a_token_handed_on_through_the_portals_open_with_chooser_raises_the_picked_programs_window() {
        let mut m = minted();
        let mut c = m.h.connect();
        let running = m.h.map_toplevel(&mut c, "test.running", 300, 200);
        let mut portal = m.h.connect_portal();
        let chooser = m.h.map_toplevel(&mut portal, "reprise-portal", 300, 200);
        user_click(&mut m.h, &mut portal, chooser, Corner::BottomRight);
        m.h.key(KEY_A, true);
        m.h.key(KEY_A, false);
        portal.destroy(chooser);
        m.h.roundtrip(&mut portal);
        c.activate(&m.token, running);
        m.h.roundtrip(&mut c);
        assert_eq!(m.h.state.focused, Some(running.id));
    }

    /// A program running as `pid` whose `chat` waits behind another program's `busy`, which holds
    /// the keyboard, and a `token` the program mints on its own surface without the keyboard.
    /// Each test takes its own `pid`: a tray click records a launch for every test's harness.
    struct Behind {
        h: Harness,
        app: TestClient,
        chat: Toplevel,
        /// Its client stays connected while the test runs.
        busy: (TestClient, Toplevel),
        token: String,
    }

    fn own_token_behind(pid: i32, sandboxed: bool) -> Behind {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let app = match sandboxed {
            true => h.connect_sandboxed_as(pid),
            false => h.connect_as(pid),
        };
        behind(h, app, "test.chat")
    }

    /// `app`'s window `app_id` behind another program's, `busy`, which holds the keyboard.
    fn behind(mut h: Harness, mut app: TestClient, app_id: &str) -> Behind {
        let chat = h.map_toplevel(&mut app, app_id, 300, 200);
        let (mut other, busy) = h.client("test.busy", 300, 200);
        click_on(&mut h, &mut other, busy);
        let serial = app.side.button_serial;
        app.token_on(serial, chat);
        h.roundtrip(&mut app);
        let token = app.side.tokens.last().expect("a token").clone();
        Behind { h, app, chat, busy: (other, busy), token }
    }

    impl Behind {
        fn present(&mut self) {
            self.app.activate(&self.token, self.chat);
            self.h.roundtrip(&mut self.app);
        }

        fn flashed(&self) -> bool {
            assert_eq!(self.h.state.focused, Some(self.busy.1.id), "busy keeps the keyboard");
            (self.h.state.win(self.chat.id)).is_some_and(|w| w.attention.is_some())
        }
    }

    /// The tray item "chat", served by `pid`.
    fn tray_item(h: &mut Harness, pid: i32) {
        add_tray_item(h, chat_item(pid));
    }

    fn chat_item(pid: i32) -> crate::tray::TrayItem {
        crate::tray::TrayItem {
            id: "chat".into(),
            key: "chat".into(),
            pid: Some(pid),
            ..Default::default()
        }
    }

    /// Adds `item` to a headless tray; what Reprise sends the tray thread.
    fn add_tray_item(
        h: &mut Harness,
        item: crate::tray::TrayItem,
    ) -> async_channel::Receiver<crate::tray::TrayCommand> {
        let (events, heard) = crate::tray::headless(&mut h.state);
        events.emit(crate::tray::TrayEvent::Added(item));
        h.dispatch();
        heard
    }

    /// A click on the tray item `pid` serves; the press goes to Reprise. The token it sends.
    pub(crate) fn click_tray_item(h: &mut Harness, pid: i32) -> String {
        click_item(h, chat_item(pid))
    }

    fn click_item(h: &mut Harness, item: crate::tray::TrayItem) -> String {
        let heard = add_tray_item(h, item);
        h.state.turns.input_to(None);
        let output = h.state.scene.outputs()[0].clone();
        let icon = crate::raster::Rect::default();
        crate::tray::click_item(
            &mut h.state,
            output,
            "chat".into(),
            icon,
            (0, 0),
            crate::input::BTN_LEFT,
        );
        let sent = std::iter::from_fn(|| heard.try_recv().ok()).find_map(|c| match c {
            crate::tray::TrayCommand::Click { token, .. } => token,
            _ => None,
        });
        sent.expect("the click sends a token")
    }

    #[test]
    fn a_program_whose_tray_item_was_clicked_raises_its_window_on_its_own_token() {
        const PID: i32 = i32::MAX - 408;
        let mut b = own_token_behind(PID, false);
        click_tray_item(&mut b.h, PID);
        b.present();
        assert_eq!(b.h.state.focused, Some(b.chat.id));
    }

    #[test]
    fn a_program_whose_tray_item_was_not_clicked_flashes_its_task_button() {
        let mut b = own_token_behind(i32::MAX - 409, false);
        b.present();
        assert!(b.flashed());
    }

    #[test]
    fn a_tray_click_lets_no_other_process_of_its_program_raise_a_window() {
        let mut b = own_token_behind(i32::MAX - 473, false);
        b.h.state.app_index = vec![chat_entry("test.chat.desktop")];
        let item =
            crate::tray::TrayItem { app_id: Some("test.chat".into()), ..chat_item(i32::MAX - 474) };
        click_item(&mut b.h, item);
        b.present();
        assert!(b.flashed());
    }

    fn chat_entry(id: &str) -> reprisefs::apps::AppEntry {
        crate::harness::app(id, "Chat", "")
    }

    #[test]
    fn a_tray_click_lets_its_process_focus_its_next_new_window() {
        const PID: i32 = i32::MAX - 492;
        let mut b = own_token_behind(PID, false);
        click_tray_item(&mut b.h, PID);
        let new = b.h.map_toplevel(&mut b.app, "test.new", 300, 200);
        assert_eq!(b.h.state.focused, Some(new.id));
    }

    #[test]
    fn a_tray_click_then_a_click_elsewhere_leaves_the_item_process_next_window_behind() {
        const PID: i32 = i32::MAX - 493;
        let mut b = own_token_behind(PID, false);
        click_tray_item(&mut b.h, PID);
        let busy = b.busy.1;
        user_click(&mut b.h, &mut b.busy.0, busy, Corner::BottomRight);
        let new = b.h.map_toplevel(&mut b.app, "test.new", 300, 200);
        assert_eq!(b.h.state.focused, Some(busy.id));
        let flashing = b.h.state.win(new.id).is_some_and(|w| w.attention.is_some());
        assert!(flashing);
    }

    /// Another program's `busy` holds the keyboard after the user clicked it; from here on starts
    /// are recorded as process `pid`.
    fn busy_then_record(pid: i32) -> (Harness, (TestClient, Toplevel)) {
        busy_under(pid, "")
    }

    /// [`busy_then_record`] under `config`, the pointer resting over `busy`.
    fn busy_under(pid: i32, config: &str) -> (Harness, (TestClient, Toplevel)) {
        let mut h = Harness::with_toml(config);
        crate::fsjobs::setup(&mut h.state);
        h.output("TEST-1", 1024, 768);
        let (mut other, busy) = h.client("test.busy", 300, 200);
        user_click(&mut h, &mut other, busy, Corner::BottomRight);
        crate::spawn::record_as(pid);
        (h, (other, busy))
    }

    /// Run, opened over `busy`, runs `true` as process `pid` on Enter.
    fn run_by_enter(pid: i32) -> (Harness, (TestClient, Toplevel)) {
        let (mut h, busy) = busy_then_record(pid);
        h.state.open_dialog(crate::dialog::Dialog::run(&["true".to_string()]));
        tap(&mut h, KEY_ENTER);
        h.until("the line runs", |_| !crate::spawn::recorded().is_empty());
        (h, busy)
    }

    /// Process `pid` maps its first window: whether it took the keyboard. One that did not flashes.
    fn first_window_focused(h: &mut Harness, pid: i32) -> bool {
        let mut c = h.connect_as(pid);
        let new = h.map_toplevel(&mut c, "test.new", 300, 200);
        let focused = h.state.focused == Some(new.id);
        let flashing = h.state.win(new.id).is_some_and(|w| w.attention.is_some());
        assert!(focused || flashing, "a window mapped behind flashes");
        focused
    }

    #[test]
    fn a_program_run_starts_takes_the_keyboard_as_its_first_window_maps() {
        const PID: i32 = i32::MAX - 900;
        let (mut h, _busy) = run_by_enter(PID);
        assert!(first_window_focused(&mut h, PID));
    }

    /// A click on the empty desktop, where no window lies.
    fn click_desktop(h: &mut Harness) {
        h.click(1000.0, 20.0);
        assert_eq!(h.state.focused, None, "the desktop takes the keyboard");
    }

    #[test]
    fn a_program_started_from_run_maps_behind_after_a_click_on_the_desktop() {
        const PID: i32 = i32::MAX - 951;
        let (mut h, _busy) = run_by_enter(PID);
        click_desktop(&mut h);
        assert!(!first_window_focused(&mut h, PID));
        assert_eq!(h.state.focused, None);
    }

    #[test]
    fn a_program_run_after_a_click_on_the_desktop_takes_the_keyboard() {
        const PID: i32 = i32::MAX - 952;
        let (mut h, _busy) = busy_then_record(PID);
        click_desktop(&mut h);
        h.state.open_dialog(crate::dialog::Dialog::run(&["true".to_string()]));
        tap(&mut h, KEY_ENTER);
        h.until("the line runs", |_| !crate::spawn::recorded().is_empty());
        assert!(first_window_focused(&mut h, PID));
    }

    #[test]
    fn a_window_mapping_after_a_click_on_the_desktop_maps_behind() {
        let mut h = desk();
        click_desktop(&mut h);
        let mut c = h.connect_as(i32::MAX - 953);
        let new = h.map_toplevel(&mut c, "test.new", 300, 200);
        assert_eq!(h.state.focused, None);
        assert!(h.state.win(new.id).is_some_and(|w| w.attention.is_some()));
    }

    #[test]
    fn a_window_that_mapped_behind_the_desktop_gets_no_keyboard_as_a_reprise_box_closes() {
        let mut h = desk();
        let mut a = h.connect_as(i32::MAX - 961);
        h.map_toplevel(&mut a, "test.old", 300, 200);
        click_desktop(&mut h);
        let mut c = h.connect_as(i32::MAX - 962);
        let new = h.map_toplevel(&mut c, "test.new", 300, 200);
        assert_eq!(h.state.focus_order.first(), Some(&new.id), "last in line");
        h.state.open_dialog(crate::dialog::Dialog::error("Test", "A box.".into()));
        click_ok(&mut h);
        assert!(h.state.dialogs.views.is_empty());
        assert_eq!(h.state.focused, None);
    }

    /// A click on the top Reprise box's first button.
    fn click_ok(h: &mut Harness) {
        use reprisekit::controls::dlgtemplate::BUTTON_IDS;
        let v = h.state.dialogs.views.last().expect("a box");
        let form = v.dialog.form().expect("a form box").open_page();
        let r = form.rect(BUTTON_IDS[0]).expect("its first button");
        let (x, y) = (v.x + r.x + r.width / 2, v.y + r.y + r.height / 2);
        h.click(f64::from(x), f64::from(y));
    }

    /// A right-click on the empty desktop, where no window lies, opening its menu.
    fn right_click_desktop(h: &mut Harness) {
        h.pointer_to(1000.0, 20.0);
        h.button(crate::input::BTN_RIGHT, true);
        h.button(crate::input::BTN_RIGHT, false);
        assert!(!h.state.menus.is_empty(), "the desktop's menu opens");
    }

    /// A click on row `label` of open menu `depth`.
    fn pick_row(h: &mut Harness, depth: usize, label: &str) {
        let row = (h.state.menus[depth].items.iter())
            .position(|i| {
                matches!(i, reprisekit::controls::menu::MenuItem::Entry { label: l, .. }
                    if l.replace('&', "") == label)
            })
            .unwrap_or_else(|| panic!("the menu has {label}"));
        let (x, y) = (0..768)
            .step_by(2)
            .flat_map(|y| (0..1024).step_by(2).map(move |x| (f64::from(x), f64::from(y))))
            .find(|&(x, y)| h.state.menu_row_at(depth, x, y) == Some(row))
            .unwrap_or_else(|| panic!("{label} lies on TEST-1"));
        h.click(x, y);
    }

    #[test]
    fn a_program_started_from_run_maps_behind_after_refresh_from_the_desktops_menu() {
        const PID: i32 = i32::MAX - 967;
        let (mut h, _busy) = run_by_enter(PID);
        right_click_desktop(&mut h);
        pick_row(&mut h, 0, "Refresh");
        assert!(h.state.menus.is_empty());
        assert!(!first_window_focused(&mut h, PID));
        assert_eq!(h.state.focused, None);
    }

    #[test]
    fn a_window_mapping_while_a_new_folder_is_named_leaves_the_keys_in_the_name() {
        let mut h = desk();
        let dir = crate::harness::scratch_dir("desktop-hold-new-folder");
        crate::desktopview::create(&mut h.state, dir, Default::default(), None);
        right_click_desktop(&mut h);
        pick_row(&mut h, 0, "New");
        pick_row(&mut h, 1, "Folder");
        let renaming = |h: &Harness| {
            let v = h.state.desktop.as_ref().expect("the desktop");
            v.rename.as_ref().map(|(_, e)| e.text().to_string())
        };
        assert_eq!(renaming(&h).as_deref(), Some("New Folder"), "naming begins");
        let mut c = h.connect_as(i32::MAX - 968);
        let new = h.map_toplevel(&mut c, "test.new", 300, 200);
        assert_eq!(h.state.focused, None);
        assert!(h.state.win(new.id).is_some_and(|w| w.attention.is_some()));
        tap(&mut h, KEY_A);
        h.dispatch();
        assert_eq!(renaming(&h).as_deref(), Some("a"));
    }

    #[test]
    fn a_window_mapping_while_a_reprise_box_is_up_gets_no_keyboard_as_the_box_closes_by_click() {
        let mut h = desk();
        let mut a = h.connect_as(i32::MAX - 969);
        h.map_toplevel(&mut a, "test.old", 300, 200);
        click_desktop(&mut h);
        right_click_desktop(&mut h);
        pick_row(&mut h, 0, "Refresh");
        h.state.open_dialog(crate::dialog::Dialog::error("Test", "A box.".into()));
        let mut c = h.connect_as(i32::MAX - 970);
        let new = h.map_toplevel(&mut c, "test.new", 300, 200);
        assert_ne!(h.state.focused, Some(new.id));
        click_ok(&mut h);
        assert!(h.state.dialogs.views.is_empty());
        assert_eq!(h.state.focused, None);
    }

    #[test]
    fn a_box_mapping_after_a_click_on_the_desktop_stays_over_its_own_window() {
        let mut h = desk();
        let mut a = h.connect_as(i32::MAX - 971);
        let owner = h.map_toplevel(&mut a, "test.owner", 300, 200);
        let mut b = h.connect_as(i32::MAX - 972);
        let other = h.map_toplevel(&mut b, "test.other", 300, 200);
        h.state.focus_window(other.id);
        click_desktop(&mut h);
        let parent = a.side.shells[owner.shell].toplevel.clone();
        let boxed = h.map_toplevel_after(&mut a, "test.owner", 120, 60, |_, c, t| {
            c.side.shells[t.shell].toplevel.set_parent(Some(&parent));
        });
        assert_eq!(h.state.focused, None);
        let trees = h.state.scene.children(h.state.layers.windows).to_vec();
        let at = |t: Toplevel| {
            let tree = h.state.win(t.id).unwrap().tree.node();
            trees.iter().position(|&n| n == tree).unwrap()
        };
        assert_eq!(at(boxed), at(owner) + 1, "right over its own window");
        assert!(at(other) > at(boxed), "under the rest");
    }

    #[test]
    fn a_window_restoring_itself_after_a_click_on_the_desktop_stays_behind() {
        let mut h = desk();
        let mut a = h.connect_as(i32::MAX - 973);
        let w = h.map_toplevel(&mut a, "test.min", 300, 200);
        h.state.set_minimized(w.id, true);
        click_desktop(&mut h);
        h.state.restore_on_request(w.id);
        assert!(h.state.win(w.id).is_some_and(|x| !x.minimized));
        assert_eq!(h.state.focused, None);
    }

    #[test]
    fn a_window_hidden_and_shown_by_its_owner_after_a_click_on_the_desktop_moves_no_keyboard() {
        let mut h = desk();
        let mut b = h.connect_as(i32::MAX - 974);
        h.map_toplevel(&mut b, "test.other", 300, 200);
        let mut a = h.connect_as(i32::MAX - 975);
        let w = h.map_toplevel(&mut a, "test.owned", 300, 200);
        let owner = h.map_toplevel(&mut a, "test.owner", 300, 200);
        h.state.set_minimized(owner.id, true);
        click_desktop(&mut h);
        let toplevel = a.side.shells[w.shell].toplevel.clone();
        let parent = a.side.shells[owner.shell].toplevel.clone();
        toplevel.set_parent(Some(&parent));
        h.roundtrip(&mut a);
        assert!(h.state.minimized_along_chain(w.id), "hidden with its owner");
        assert_eq!(h.state.focused, None);
        toplevel.set_parent(None);
        h.roundtrip(&mut a);
        assert!(!h.state.minimized_along_chain(w.id), "shown again");
        assert_eq!(h.state.focused, None);
    }

    #[test]
    fn a_window_mapping_after_a_click_on_the_desktop_then_on_a_panel_takes_the_keyboard() {
        let mut h = desk();
        click_desktop(&mut h);
        let mut dock = h.connect_as(i32::MAX - 963);
        h.map_reserving_panel(&mut dock, 40);
        h.click(500.0, 10.0);
        h.roundtrip(&mut dock);
        let mut c = h.connect_as(i32::MAX - 964);
        let new = h.map_toplevel(&mut c, "test.new", 300, 200);
        assert_eq!(h.state.focused, Some(new.id));
    }

    #[test]
    fn a_window_mapping_after_a_click_on_the_desktop_then_a_launcher_takes_the_keyboard() {
        let mut h = desk();
        click_desktop(&mut h);
        let mut launcher = h.connect_as(i32::MAX - 965);
        h.map_flyout(&mut launcher);
        let mut c = h.connect_as(i32::MAX - 966);
        let new = h.map_toplevel(&mut c, "test.new", 300, 200);
        assert_eq!(h.state.focused, Some(new.id));
    }

    #[test]
    fn a_window_mapping_after_the_last_window_closed_takes_the_keyboard() {
        let mut h = desk();
        click_desktop(&mut h);
        let mut a = h.connect_as(i32::MAX - 954);
        let only = h.map_toplevel(&mut a, "test.only", 300, 200);
        user_click(&mut h, &mut a, only, Corner::BottomRight);
        a.destroy(only);
        h.roundtrip(&mut a);
        assert_eq!(h.state.focused, None);
        let mut c = h.connect_as(i32::MAX - 955);
        let new = h.map_toplevel(&mut c, "test.new", 300, 200);
        assert_eq!(h.state.focused, Some(new.id), "no window and no click on the desktop");
    }

    #[test]
    fn a_first_window_that_hides_with_the_keyboard_after_a_click_into_it_hands_its_launch_back() {
        const PID: i32 = i32::MAX - 949;
        let (mut h, _busy) = run_by_enter(PID);
        let mut c = h.connect_as(PID);
        let first = h.map_toplevel(&mut c, "test.first", 300, 200);
        user_click(&mut h, &mut c, first, Corner::BottomRight);
        hide(&mut h, &mut c, first);
        let turns = h.state.turns.count();
        let back = crate::mapfocus::take_recorded_launch(&[PID], None, None, turns);
        assert!(back.is_some(), "handed back as of the click");
    }

    #[test]
    fn a_first_window_that_hides_after_losing_the_keyboard_hands_no_launch_back() {
        const PID: i32 = i32::MAX - 950;
        let (mut h, (mut other, busy)) = run_by_enter(PID);
        let mut c = h.connect_as(PID);
        let first = h.map_toplevel(&mut c, "test.first", 300, 200);
        h.state.focus_window(busy.id);
        h.roundtrip(&mut other);
        user_click(&mut h, &mut c, first, Corner::BottomRight);
        hide(&mut h, &mut c, first);
        let turns = h.state.turns.count();
        assert_eq!(
            crate::mapfocus::take_recorded_launch(&[PID], None, None, turns),
            None,
            "it used its launch up as the keyboard left it"
        );
    }

    #[test]
    fn a_program_run_starts_maps_behind_after_a_click_into_another_program() {
        const PID: i32 = i32::MAX - 901;
        let (mut h, (mut other, busy)) = run_by_enter(PID);
        user_click(&mut h, &mut other, busy, Corner::BottomRight);
        assert!(!first_window_focused(&mut h, PID));
        assert_eq!(h.state.focused, Some(busy.id));
    }

    #[test]
    fn a_program_whose_launcher_ended_takes_the_keyboard_from_the_scope_of_its_start_once() {
        const LAUNCHER: i32 = i32::MAX - 990;
        const UNIT: &str = "app-reprise-codium-s3x1ax2x3.scope";
        const OTHERS: &str = "app-reprise-codium-s3x1ax2x4.scope";
        for (from, turned, takes) in
            [(UNIT, false, true), (UNIT, true, false), (OTHERS, false, false)]
        {
            let (mut h, (mut other, busy)) = busy_then_record(LAUNCHER);
            h.state.input_to_reprise();
            let turns = h.state.turns.count();
            crate::mapfocus::grant_on(LAUNCHER, turns, None, None, Some(UNIT.into()));
            if turned {
                user_click(&mut h, &mut other, busy, Corner::BottomRight);
            }
            // Its own process, whose parent and session name no start.
            let mut c = h.connect_from(LAUNCHER - 1, from);
            let first = h.map_toplevel(&mut c, "test.new", 300, 200);
            let front = if takes { first.id } else { busy.id };
            assert_eq!(h.state.focused, Some(front), "from {from}, turned {turned}");
            if takes {
                // Started by that program, it runs in the same scope.
                let mut child = h.connect_from(LAUNCHER - 2, UNIT);
                h.map_toplevel(&mut child, "test.child", 300, 200);
                assert_eq!(h.state.focused, Some(front), "one window for one start");
            }
        }
    }

    #[test]
    fn a_program_run_starts_takes_the_keyboard_after_the_pointer_only_moved() {
        const PID: i32 = i32::MAX - 902;
        let (mut h, (mut other, busy)) = run_by_enter(PID);
        let w = h.state.win(busy.id).expect("busy");
        let (x, y) = (w.x + w.geom.client.width / 2, w.y + w.geom.client.height / 2);
        h.pointer_to(f64::from(x), f64::from(y));
        h.pointer_to(f64::from(x + 20), f64::from(y + 10));
        h.roundtrip(&mut other);
        assert!(first_window_focused(&mut h, PID));
    }

    #[test]
    fn the_shortcut_that_starts_a_program_is_no_turn_against_it() {
        const PID: i32 = i32::MAX - 903;
        let (mut h, _busy) = busy_then_record(PID);
        h.key(KEY_LEFTMETA, true);
        tap(&mut h, KEY_ENTER);
        h.key(KEY_LEFTMETA, false);
        assert_eq!(crate::spawn::recorded(), ["reprise-terminal"], "Super+Return");
        assert!(first_window_focused(&mut h, PID));
    }

    /// Keys `codes` down in order, then up in reverse.
    fn press_chord(h: &mut Harness, codes: &[u32]) {
        for &c in codes {
            h.key(c, true);
        }
        for &c in codes.iter().rev() {
            h.key(c, false);
        }
    }

    #[test]
    fn a_program_run_starts_maps_behind_after_a_click_while_its_line_is_checked() {
        const PID: i32 = i32::MAX - 913;
        let (mut h, (mut other, busy)) = busy_then_record(PID);
        h.state.open_dialog(crate::dialog::Dialog::run(&["true".to_string()]));
        tap(&mut h, KEY_ENTER);
        assert!(!h.state.dialogs.checking.is_empty());
        click_unturned(&mut h, busy);
        h.roundtrip(&mut other);
        assert_eq!(h.state.focused, Some(busy.id));
        h.until("the line runs", |_| !crate::spawn::recorded().is_empty());
        assert!(!first_window_focused(&mut h, PID));
    }

    /// Queues a job that waits for the returned sender, as a step waiting on a password prompt
    /// does, and answers by starting a program; the polkit box it asks for then takes the
    /// keyboard, and a password typed into it closes it.
    fn job_behind_prompt(h: &mut Harness) -> std::sync::mpsc::Sender<()> {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        h.state.spawn_job(move || {
            let _ = wait.recv();
            Box::new(|state: &mut State| state.spawn_argv_activated(&["true"]))
                as crate::fsjobs::OnLoop
        });
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let tag = reprisebus::asker::Asker::process(std::process::id()).onto("");
        let prompt = h.map_dialog(&mut p, "reprise.polkit", None, &tag, (300, 200));
        assert_eq!(h.state.focused, Some(prompt.id), "the box takes the keyboard");
        tap(h, KEY_ENTER);
        p.destroy(prompt);
        h.roundtrip(&mut p);
        go
    }

    #[test]
    fn a_jobs_start_takes_the_keyboard_after_a_password_typed_into_the_box_it_asked_for() {
        const PID: i32 = i32::MAX - 1181;
        let (mut h, _busy) = busy_then_record(PID);
        let go = job_behind_prompt(&mut h);
        go.send(()).unwrap();
        h.until("the job's start", |_| !crate::spawn::recorded().is_empty());
        assert!(first_window_focused(&mut h, PID));
    }

    #[test]
    fn a_jobs_start_maps_behind_after_a_click_outside_the_box_it_asked_for() {
        const PID: i32 = i32::MAX - 1182;
        let (mut h, (mut other, busy)) = busy_then_record(PID);
        let go = job_behind_prompt(&mut h);
        click_unturned(&mut h, busy);
        h.roundtrip(&mut other);
        go.send(()).unwrap();
        h.until("the job's start", |_| !crate::spawn::recorded().is_empty());
        assert!(!first_window_focused(&mut h, PID));
    }

    /// A click near `t`'s bottom right corner without turning the loop, so no job's answer lands
    /// before it.
    fn click_unturned(h: &mut Harness, t: Toplevel) {
        let w = h.state.win(t.id).expect("the window");
        let r = w.geom.client;
        let at = (f64::from(w.x + r.x + r.width - 8), f64::from(w.y + r.y + r.height - 8));
        h.state.with_source(crate::inputproto::InputSource::Physical, |s| {
            s.pointer_to(at.into(), InputTime::now());
            s.settle_pointer();
            for state in [ButtonState::Pressed, ButtonState::Released] {
                s.handle_button(crate::input::BTN_LEFT, state, InputTime::now());
            }
        });
    }

    #[test]
    fn a_launched_programs_next_window_takes_the_keyboard_after_its_first_was_clicked_and_closed() {
        const PID: i32 = i32::MAX - 914;
        let (mut h, _busy) = run_by_enter(PID);
        let mut c = h.connect_as(PID);
        let chooser = h.map_toplevel(&mut c, "test.chooser", 300, 200);
        assert_eq!(h.state.focused, Some(chooser.id), "the first window");
        user_click(&mut h, &mut c, chooser, Corner::TopLeft);
        c.destroy(chooser);
        h.roundtrip(&mut c);
        let past_handover = crate::mapfocus::HANDOVER + std::time::Duration::from_millis(100);
        h.state.focus_handover.as_mut().expect("a handover").at -= past_handover;
        for d in &mut h.state.departures {
            d.frame.at -= past_handover;
        }
        let main = h.map_toplevel(&mut c, "test.main", 300, 200);
        assert_eq!(h.state.focused, Some(main.id));
    }

    #[test]
    fn typing_on_into_the_window_kept_after_a_launch_is_a_turn() {
        const PID: i32 = i32::MAX - 909;
        const BTN_BACK: u32 = 0x113;
        let bind = |keys| format!("[[keybinds]]\nkeys = \"{keys}\"\naction = \"terminal\"\n");
        type Way = fn(&mut Harness);
        let starts: [(&str, String, Way); 4] = [
            ("Super+Enter", String::new(), |h| {
                h.key(KEY_LEFTMETA, true);
                tap(h, KEY_ENTER);
                h.key(KEY_LEFTMETA, false);
            }),
            ("a chord of modifiers", bind("Shift+Alt_L"), |h| {
                press_chord(h, &[KEY_LEFTSHIFT, KEY_LEFTALT]);
            }),
            ("a mouse bind", bind("Super+Back"), |h| {
                h.key(KEY_LEFTMETA, true);
                h.button(BTN_BACK, true);
                h.button(BTN_BACK, false);
                h.key(KEY_LEFTMETA, false);
            }),
            ("a tablet pad's button", String::new(), |h| {
                h.state.pad_action(&crate::config::Action::Terminal);
            }),
        ];
        for (by, config, start) in starts {
            let (mut h, (mut other, busy)) = busy_under(PID, &config);
            start(&mut h);
            assert_eq!(crate::spawn::recorded(), ["reprise-terminal"], "{by}");
            press_chord(&mut h, &[KEY_A]);
            h.roundtrip(&mut other);
            assert!(!first_window_focused(&mut h, PID), "{by}: typing on into busy is a turn");
            assert_eq!(h.state.focused, Some(busy.id), "{by}: busy keeps the keyboard");
        }
    }

    #[test]
    fn a_run_box_a_program_asks_for_over_the_bus_is_no_turn() {
        const PID: i32 = i32::MAX - 916;
        let (mut h, _busy) = busy_then_record(PID);
        let launch = h.state.new_launch();
        assert!(crate::spawn::spawn("true", &h.state.env, Some(&launch)));
        let before = h.state.turns.count();
        crate::tray::show_run(&mut h.state, None);
        assert_eq!(h.state.dialogs.views.len(), 1);
        assert_eq!(h.state.turns.count(), before);
        let taken = crate::mapfocus::take_recorded_launch(&[PID], None, None, before);
        assert!(taken.is_some(), "the launch is still good");
    }

    /// Explorer's window, from this test's own process, holds the keyboard over another
    /// program's larger `busy` and heard a key; starts stand for process `pid`. Jobs run on the
    /// loop, so `Launch`'s start is recorded.
    fn explorer_then_record(pid: i32) -> (Harness, (TestClient, Toplevel), (TestClient, Toplevel)) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut other = h.connect_as(i32::MAX - 925);
        let busy = h.map_toplevel(&mut other, "test.busy", 500, 400);
        let (mut ex, explorer) = h.client("reprise-explorer", 300, 200);
        h.state.focus_window(explorer.id);
        h.roundtrip(&mut ex);
        tap(&mut h, KEY_A);
        assert_eq!(h.state.focused, Some(explorer.id), "Explorer has the keyboard");
        crate::spawn::record_as(pid);
        (h, (other, busy), (ex, explorer))
    }

    /// Explorer's box closes, as its OK asks for a start, and the keyboard falls back to `busy`.
    fn explorer_box_closes(
        h: &mut Harness,
        (ex, explorer): (&mut TestClient, Toplevel),
        busy: Toplevel,
    ) {
        ex.destroy(explorer);
        h.roundtrip(ex);
        assert_eq!(h.state.focused, Some(busy.id), "the keyboard falls back to busy");
    }

    /// Explorer's ask for `true` from the process lineage `asker`: its answer.
    fn explorer_starts(h: &mut Harness, asker: i32) -> reprisebus::tray::StartedWire {
        explorer_starts_in(h, vec![asker])
    }

    /// [`explorer_starts`] by the process `lineage` names first, below the rest.
    fn explorer_starts_in(h: &mut Harness, lineage: Vec<i32>) -> reprisebus::tray::StartedWire {
        let (reply, answer) = async_channel::bounded(1);
        let start = reprisebus::tray::Start { argv: vec!["true".into()], ..Default::default() };
        h.state.start_asked(start, &lineage, None, move |started| {
            let _ = reply.try_send(reprisebus::tray::started_wire(&started));
        });
        assert_eq!(crate::spawn::recorded(), ["true"]);
        answer.try_recv().expect("answered")
    }

    fn own_pid() -> i32 {
        i32::try_from(std::process::id()).expect("a pid")
    }

    #[test]
    fn a_program_explorer_starts_takes_the_keyboard_as_its_first_window_maps() {
        const PID: i32 = i32::MAX - 921;
        let (mut h, _busy, _ex) = explorer_then_record(PID);
        assert_eq!(explorer_starts(&mut h, own_pid()), (0, String::new()));
        let turns = h.state.turns.count();
        let launch = crate::mapfocus::take_recorded_launch(&[PID], None, None, turns);
        assert!(launch.is_some(), "stamped with the turn count of the ask");
        crate::mapfocus::give_back(launch.expect("the launch"), turns);
        assert!(first_window_focused(&mut h, PID));
    }

    #[test]
    fn only_a_start_of_the_entry_itself_names_the_windows_in_its_scope() {
        // Run alone: the user manager is the process's.
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        reprisexdg::runtime_dir().expect("a runtime folder").file("systemd/private", "");
        let entry = crate::harness::app("notes.desktop", "Notes", "true");
        if !reprisefs::scope::scopes(Some(&entry.id.app_id())) {
            return crate::harness::skipped("polkit takes another session of this user");
        }
        const PID: i32 = i32::MAX - 1210;
        let (mut h, _busy, _ex) = explorer_then_record(PID);
        h.state.app_index = vec![entry.clone()];
        type Act = fn(&mut Harness, &reprisefs::apps::AppEntry);
        let rows: [(&str, Act, bool); 3] = [
            ("from Start", |h, e| h.state.launch_entry(e), true),
            ("a file opened in Explorer", explorer_opens, true),
            ("typed in Run", |h, _| h.state.spawn_command_activated("true --new"), false),
        ];
        for (what, act, names) in rows {
            crate::spawn::record_as(PID);
            act(&mut h, &entry);
            let turns = h.state.turns.count();
            let launch = crate::mapfocus::take_recorded_launch(&[PID], None, None, turns);
            let unit = launch.and_then(|l| l.scope).expect(what);
            assert_eq!(reprisebus::peer::scope_app(&unit).as_deref(), Some("notes"), "{what}");
            assert_eq!(crate::startname::start_of(&[unit], "x").is_some(), names, "{what}");
        }
    }

    /// Explorer asks for a file to be opened with the desktop entry `app`; the process that starts
    /// hands it to the running copy and ends.
    fn explorer_opens(h: &mut Harness, app: &reprisefs::apps::AppEntry) {
        let start = reprisebus::tray::Start {
            argv: vec!["true".into(), "/tmp/file".into()],
            app: Some(app.id.stem().into()),
            entry: true,
            ..Default::default()
        };
        h.state.start_asked(start, &[own_pid()], None, |_| {});
        assert_eq!(crate::spawn::recorded().len(), 1, "started by its Exec");
    }

    /// [`explorer_then_record`] for `pid` with `app` in the index and its running copy, which has a
    /// window behind.
    fn runs_already(
        app: &reprisefs::apps::AppEntry,
        pid: i32,
        mut copy: impl FnMut(&mut Harness) -> TestClient,
    ) -> (Harness, (TestClient, Toplevel), [WindowId; 2], (TestClient, TestClient)) {
        let (mut h, (other, busy), (ex, explorer)) = explorer_then_record(pid);
        h.state.app_index = vec![app.clone()];
        // Every harness counts turns from 0, so a start of the last one would fit here.
        crate::mapfocus::age_app_start(&app.id);
        let mut copy = copy(&mut h);
        let open = h.map_toplevel(&mut copy, app.id.stem(), 200, 100);
        assert_eq!(h.state.focused, Some(explorer.id), "opened behind, nothing started");
        (h, (copy, open), [explorer.id, busy.id], (other, ex))
    }

    #[test]
    fn a_running_copys_window_comes_up_once_after_its_entrys_start_and_before_any_input() {
        type Act = fn(&mut Harness, &reprisefs::apps::AppEntry, [WindowId; 2]);
        let app = crate::harness::app("org.example.RunsAlready.desktop", "Runs", "true");
        let rows: [(&str, bool, Act); 12] = [
            ("Enter in Explorer", true, |h, app, _| {
                tap(h, KEY_ENTER);
                explorer_opens(h, app);
            }),
            ("a double click that is let go after the start", true, |h, app, [explorer, _]| {
                let (x, y) = h.centre(explorer);
                h.click(x, y);
                h.button(crate::input::BTN_LEFT, true);
                explorer_opens(h, app);
                h.button(crate::input::BTN_LEFT, false);
                h.pointer_to(x + 5.0, y);
            }),
            ("a finger that lifts after the start", true, |h, app, [explorer, _]| {
                h.add_touchscreen();
                let (x, y) = h.centre(explorer);
                h.finger_down(0, x, y);
                explorer_opens(h, app);
                h.finger_up(0);
            }),
            ("a pick in Start", true, |h, app, _| {
                h.state.input_to_reprise();
                h.state.launch_entry(app);
            }),
            ("a letter into Explorer before it asks", false, |h, app, _| {
                tap(h, KEY_ENTER);
                tap(h, KEY_A);
                explorer_opens(h, app);
            }),
            ("a letter into Explorer", false, |h, app, _| {
                tap(h, KEY_ENTER);
                explorer_opens(h, app);
                tap(h, KEY_A);
            }),
            ("another Enter in Explorer", false, |h, app, _| {
                tap(h, KEY_ENTER);
                explorer_opens(h, app);
                tap(h, KEY_ENTER);
            }),
            ("a click into Explorer", false, |h, app, [explorer, _]| {
                tap(h, KEY_ENTER);
                explorer_opens(h, app);
                let (x, y) = h.centre(explorer);
                h.click(x, y);
            }),
            ("a shortcut over a terminal that is typed into on", false, |h, app, [_, busy]| {
                h.state.focus_window(busy);
                tap(h, KEY_A);
                h.state.input_to_reprise();
                h.state.launch_entry(app);
                tap(h, KEY_A);
            }),
            ("Enter in a terminal before a slow start is made", false, |h, app, [_, busy]| {
                h.state.focus_window(busy);
                h.state.input_to_reprise();
                let asked = h.state.turns.queued();
                tap(h, KEY_ENTER);
                h.state.as_of(asked, |state| state.launch_entry(app));
            }),
            ("another program's start", false, |h, app, _| {
                let other = crate::harness::app("org.example.Other.desktop", "Other", "true");
                h.state.app_index = vec![other.clone(), app.clone()];
                tap(h, KEY_ENTER);
                explorer_opens(h, &other);
            }),
            ("30 seconds", false, |h, app, _| {
                tap(h, KEY_ENTER);
                explorer_opens(h, app);
                crate::mapfocus::age_app_start(&app.id);
            }),
        ];
        for (what, comes, act) in rows {
            let (mut h, (mut copy, _), front, _others) =
                runs_already(&app, i32::MAX - 1960, |h| h.connect_as(i32::MAX - 1961));
            act(&mut h, &app, front);
            let before = h.state.focused;
            let new = h.map_toplevel(&mut copy, "org.example.RunsAlready", 300, 200);
            let expected = if comes { Some(new.id) } else { before };
            assert_eq!(h.state.focused, expected, "after {what}");
            h.state.focus_window(front[0]);
            h.map_toplevel(&mut copy, "org.example.RunsAlready", 300, 200);
            assert_eq!(h.state.focused, Some(front[0]), "one window for one start: {what}");
        }
    }

    #[test]
    fn a_start_brings_up_no_running_copy_after_its_own_window_or_out_of_another_sandbox() {
        const PID: i32 = i32::MAX - 1962;
        const SECOND: i32 = i32::MAX - 1967;
        const COPY: i32 = i32::MAX - 1963;
        let app = crate::harness::app("org.example.RunsBoxed.desktop", "Runs", "true");
        let opens = |h: &mut Harness, copy: &mut TestClient| {
            tap(h, KEY_ENTER);
            explorer_opens(h, &app);
            h.map_toplevel(copy, "org.example.RunsBoxed", 300, 200)
        };
        for (flatpak, comes) in [("org.example.RunsBoxed", true), ("org.other.App", false)] {
            let (mut h, (mut copy, _), front, _others) =
                runs_already(&app, PID, |h| h.connect_in_flatpak_as(flatpak, COPY));
            let new = opens(&mut h, &mut copy);
            let expected = if comes { new.id } else { front[0] };
            assert_eq!(h.state.focused, Some(expected), "a window out of {flatpak}");
        }

        let (mut h, (mut copy, _), front, _others) =
            runs_already(&app, PID, |h| h.connect_as(COPY));
        let mut own = h.connect_as(PID);
        let first = opens(&mut h, &mut own);
        assert_eq!(h.state.focused, Some(first.id), "the start's own window");
        own.destroy(first);
        h.roundtrip(&mut own);
        assert_eq!(h.state.focused, Some(front[0]), "back to Explorer as it closes");
        h.map_toplevel(&mut copy, "org.example.RunsBoxed", 300, 200);
        assert_eq!(h.state.focused, Some(front[0]), "nothing is left for the running copy");

        tap(&mut h, KEY_ENTER);
        crate::spawn::record_as(PID);
        explorer_opens(&mut h, &app);
        crate::spawn::record_as(SECOND);
        explorer_opens(&mut h, &app);
        let mut second = h.connect_as(SECOND);
        for own in [&mut own, &mut second] {
            let new = h.map_toplevel(own, "org.example.RunsBoxed", 300, 200);
            assert_eq!(h.state.focused, Some(new.id), "each of two starts brings its window up");
        }
    }

    #[test]
    fn a_running_copy_raises_an_open_window_once_after_its_entrys_start() {
        const PID: i32 = i32::MAX - 1964;
        let app = crate::harness::app("org.example.RunsOpen.desktop", "Runs", "true");
        let (mut h, (mut copy, open), front, _others) =
            runs_already(&app, PID, |h| h.connect_as(i32::MAX - 1965));
        let mut raise = |h: &mut Harness| {
            h.state.focus_window(front[0]);
            let token = drop_token(h, &mut copy, open);
            raised(h, &mut copy, &token, open)
        };
        assert!(!raise(&mut h), "nothing started");
        tap(&mut h, KEY_ENTER);
        explorer_opens(&mut h, &app);
        assert!(raise(&mut h), "it shows the file in the window it has");
        assert!(!raise(&mut h), "once");
        h.state.focus_window(front[0]);
        tap(&mut h, KEY_ENTER);
        crate::spawn::record_as(PID);
        explorer_opens(&mut h, &app);
        tap(&mut h, KEY_A);
        assert!(!raise(&mut h), "after a letter into Explorer");
        tap(&mut h, KEY_ENTER);
        crate::spawn::record_as(PID);
        explorer_opens(&mut h, &app);
        crate::mapfocus::age_app_start(&app.id);
        assert!(!raise(&mut h), "after 30 seconds");
        tap(&mut h, KEY_ENTER);
        crate::spawn::record_as(PID);
        explorer_opens(&mut h, &app);
        h.map_toplevel_after(&mut copy, "org.example.RunsOpen", 200, 100, |h, copy, new| {
            let token = drop_token(h, copy, new);
            assert!(!raised(h, copy, &token, new), "not yet mapped");
            tap(h, KEY_A);
        });
        assert_eq!(h.state.focused, Some(front[0]), "a letter between its ask and its map");
    }

    #[test]
    fn a_program_explorer_starts_maps_behind_after_a_click_into_another_program() {
        const PID: i32 = i32::MAX - 922;
        let (mut h, (mut other, busy), _ex) = explorer_then_record(PID);
        explorer_starts(&mut h, own_pid());
        user_click(&mut h, &mut other, busy, Corner::BottomRight);
        assert!(!first_window_focused(&mut h, PID));
        assert_eq!(h.state.focused, Some(busy.id));
    }

    #[test]
    fn a_program_picked_in_an_explorer_box_that_closed_as_it_asked_takes_the_keyboard() {
        const PID: i32 = i32::MAX - 926;
        let (mut h, (_other, busy), (mut ex, explorer)) = explorer_then_record(PID);
        explorer_box_closes(&mut h, (&mut ex, explorer), busy);
        explorer_starts(&mut h, own_pid());
        assert!(first_window_focused(&mut h, PID));
    }

    #[test]
    fn a_start_asked_after_a_click_away_from_a_closed_explorer_box_maps_behind() {
        const PID: i32 = i32::MAX - 927;
        let (mut h, (mut other, busy), (mut ex, explorer)) = explorer_then_record(PID);
        explorer_box_closes(&mut h, (&mut ex, explorer), busy);
        user_click(&mut h, &mut other, busy, Corner::BottomRight);
        explorer_starts(&mut h, own_pid());
        assert!(!first_window_focused(&mut h, PID));
    }

    #[test]
    fn a_start_asked_after_the_user_last_pressed_into_the_askers_parent_maps_behind() {
        const PID: i32 = i32::MAX - 956;
        const DOCK: i32 = i32::MAX - 957;
        let (mut h, (mut other, busy), _ex) = explorer_then_record(PID);
        let mut dock = h.connect_as(DOCK);
        let bar = h.map_toplevel(&mut dock, "test.dock", 300, 200);
        h.state.focus_window(bar.id);
        h.roundtrip(&mut dock);
        user_click(&mut h, &mut dock, bar, Corner::TopLeft);
        h.state.focus_window(busy.id);
        h.roundtrip(&mut other);
        assert_eq!(h.state.turns.last_pid(), Some(DOCK));
        explorer_starts_in(&mut h, vec![own_pid(), DOCK]);
        assert!(!first_window_focused(&mut h, PID));
    }

    #[test]
    fn a_start_asked_by_the_process_that_heard_the_last_press_takes_the_keyboard() {
        const PID: i32 = i32::MAX - 958;
        const ASKER: i32 = i32::MAX - 959;
        let (mut h, (mut other, busy), _ex) = explorer_then_record(PID);
        let mut asker = h.connect_as(ASKER);
        let window = h.map_toplevel(&mut asker, "test.asker", 300, 200);
        h.state.focus_window(window.id);
        h.roundtrip(&mut asker);
        user_click(&mut h, &mut asker, window, Corner::TopLeft);
        h.state.focus_window(busy.id);
        h.roundtrip(&mut other);
        explorer_starts_in(&mut h, vec![ASKER, i32::MAX - 960]);
        assert!(first_window_focused(&mut h, PID));
    }

    /// The desktop's Play over `busy`: Explorer runs as `asker` and shows no window.
    fn desktop_plays_as(asker: i32, player: i32) -> (Harness, (TestClient, Toplevel)) {
        let (mut h, mut other, busy) = Harness::new().screen_and_window("test.busy", 300, 200);
        user_click(&mut h, &mut other, busy, Corner::BottomRight);
        crate::spawn::record_as(asker);
        h.state.input_to_reprise();
        h.state.play_files(&["/d/a.mp3".into()], false);
        assert_eq!(crate::spawn::recorded(), ["reprise-explorer"]);
        crate::spawn::record_as(player);
        (h, (other, busy))
    }

    #[test]
    fn the_player_explorer_starts_for_the_desktops_play_takes_the_keyboard() {
        const EXPLORER: i32 = i32::MAX - 983;
        const PLAYER: i32 = i32::MAX - 984;
        let (mut h, _busy) = desktop_plays_as(EXPLORER, PLAYER);
        explorer_starts(&mut h, EXPLORER);
        let turns = h.state.turns.count();
        let launch = crate::mapfocus::take_recorded_launch(&[PLAYER], None, None, turns)
            .expect("the player's launch");
        assert!(launch.token.is_some(), "a running player is handed a token");
        crate::mapfocus::give_back(launch, turns);
        assert!(first_window_focused(&mut h, PLAYER));
    }

    #[test]
    fn the_player_of_the_desktops_play_maps_behind_once_the_user_turned() {
        const EXPLORER: i32 = i32::MAX - 985;
        const PLAYER: i32 = i32::MAX - 986;
        const CHILD: i32 = i32::MAX - 987;
        let (mut h, (mut other, busy)) = desktop_plays_as(EXPLORER, PLAYER);
        explorer_starts_in(&mut h, vec![CHILD, EXPLORER]);
        assert!(!first_window_focused(&mut h, PLAYER));
        crate::spawn::record_as(PLAYER);
        user_click(&mut h, &mut other, busy, Corner::TopLeft);
        explorer_starts(&mut h, EXPLORER);
        assert!(!first_window_focused(&mut h, PLAYER));
    }

    const HELD_START_WAIT: Duration = Duration::from_millis(100);
    /// The start wait while a thread is free, long enough that it takes the start first.
    const FREE_START_WAIT: Duration = Duration::from_secs(2);

    /// Explorer asks for `program`, which the session refuses to run, while start threads are
    /// free or `held`; the answer's channel.
    fn explorer_asks_on_threads(
        h: &mut Harness,
        program: &str,
        held: bool,
    ) -> async_channel::Receiver<reprisebus::tray::StartedWire> {
        crate::fsjobs::setup(&mut h.state);
        h.state.env.refuses_programs = true;
        let wait = if held { HELD_START_WAIT } else { FREE_START_WAIT };
        h.state.fsjobs.start_wait = Some(wait);
        h.state.fsjobs.hold(Queue::Starts, held);
        let (reply, answer) = async_channel::bounded(2);
        let start = reprisebus::tray::Start { argv: vec![program.into()], ..Default::default() };
        h.state.start_asked(start, &[own_pid()], None, move |started| {
            let _ = reply.try_send(reprisebus::tray::started_wire(&started));
        });
        answer
    }

    #[test]
    fn a_start_explorer_asks_for_gets_a_thread_while_every_folder_start_thread_is_held() {
        let program = "reprise-test-start-past-held-folders";
        let mut h = desk();
        h.state.fsjobs.hold(Queue::FolderStarts, true);
        let answer = explorer_asks_on_threads(&mut h, program, false);
        h.until("the answer", |_| !answer.is_empty());
        assert_eq!(answer.try_recv().expect("answered"), (0, String::new()));
        assert!(crate::spawn::refused(program));
        h.run_for(FREE_START_WAIT.as_millis() as u64 + 200);
        assert!(answer.is_empty(), "answered once");
        assert_eq!(START_TIMERS_FIRED.get(), 0, "its wait limit went with the start");
        h.state.fsjobs.hold(Queue::FolderStarts, false);
    }

    #[test]
    fn a_terminal_in_a_folder_gets_a_thread_while_every_explorer_start_thread_is_held() {
        let mut h = desk();
        crate::fsjobs::setup(&mut h.state);
        h.state.env.refuses_programs = true;
        let terminal = "reprise-test-terminal-past-held-starts";
        h.state.config.terminal = terminal.into();
        h.state.fsjobs.hold(Queue::Starts, true);
        h.state.spawn_terminal_in(&std::env::temp_dir());
        assert_eq!(h.state.fsjobs.waiting(Queue::FolderStarts), 0);
        h.until("the terminal", |_| crate::spawn::refused(terminal));
        h.state.fsjobs.hold(Queue::Starts, false);
    }

    #[test]
    fn a_start_that_waits_too_long_for_a_thread_is_answered_timed_out_and_never_made() {
        let program = "reprise-test-start-too-late";
        let mut h = desk();
        let answer = explorer_asks_on_threads(&mut h, program, true);
        h.until("the answer", |_| !answer.is_empty());
        let (errno, _) = answer.try_recv().expect("answered");
        assert_eq!(errno, libc::ETIMEDOUT);
        assert_eq!(h.state.fsjobs.waiting(Queue::Starts), 0);
        h.state.fsjobs.hold(Queue::Starts, false);
        h.until("the waiting start's thread ends", |s| s.fsjobs.idle(Queue::Starts));
        assert!(!crate::spawn::refused(program));
        assert!(answer.is_empty(), "answered once");
    }

    /// An entry `id` running a program the session refuses, in folder `dir`.
    fn entry_in(id: &str, dir: &std::path::Path) -> reprisefs::apps::AppEntry {
        reprisefs::apps::AppEntry {
            path: Some(dir.to_path_buf()),
            ..crate::harness::app(
                &format!("{id}.desktop"),
                &format!("{id} entry"),
                &format!("{id}-program"),
            )
        }
    }

    #[test]
    fn a_start_in_a_folder_waits_for_a_start_thread_and_not_the_loop() {
        let mut h = desk();
        crate::fsjobs::setup(&mut h.state);
        h.state.env.refuses_programs = true;
        h.state.config.terminal = "reprise-test-folder-terminal".into();
        let entry = entry_in("reprise-test-folder-entry", &std::env::temp_dir());
        h.state.fsjobs.hold(Queue::FolderStarts, true);
        h.state.launch_entry(&entry);
        h.state.spawn_terminal_in(&std::env::temp_dir());
        assert_eq!(h.state.fsjobs.waiting(Queue::FolderStarts), 2);
        let app = entry.id.app_id().to_string();
        let terminal = "reprise-test-folder-terminal";
        assert!(!crate::spawn::refused(&app));
        assert!(!crate::spawn::refused(terminal));
        h.state.fsjobs.hold(Queue::FolderStarts, false);
        h.until("both starts", |_| crate::spawn::refused(&app) && crate::spawn::refused(terminal));
    }

    #[test]
    fn a_start_in_a_folder_that_is_gone_opens_the_folder_box_and_starts_nothing() {
        let mut h = desk();
        crate::fsjobs::setup(&mut h.state);
        h.state.env.refuses_programs = true;
        let gone = std::env::temp_dir().join(format!("reprise-gone-{}", std::process::id()));
        let entry = entry_in("reprise-test-gone-folder-entry", &gone);
        h.state.app_index = vec![entry.clone()];
        h.state.launch_entry(&entry);
        h.until("the box", |s| !s.dialogs.views.is_empty());
        let shown = &h.state.dialogs.views[0].dialog.title;
        assert_eq!(shown, "reprise-test-gone-folder-entry entry");
        h.until("the start thread ends", |s| s.fsjobs.idle(Queue::FolderStarts));
        assert!(!crate::spawn::refused(&entry.id.app_id().to_string()), "nothing started");
    }

    fn box_texts(h: &Harness) -> Vec<String> {
        let views = h.state.dialogs.views.iter();
        views.map(|v| v.dialog.text.clone()).collect()
    }

    #[test]
    fn a_start_in_a_folder_without_a_thread_in_time_gets_a_box_and_is_dropped() {
        let mut h = desk();
        crate::fsjobs::setup(&mut h.state);
        h.state.env.refuses_programs = true;
        h.state.fsjobs.start_wait = Some(HELD_START_WAIT);
        let entry = entry_in("reprise-test-late-folder-entry", &std::env::temp_dir());
        h.state.fsjobs.hold(Queue::FolderStarts, true);
        h.state.launch_entry(&entry);
        assert_eq!(h.state.fsjobs.waiting(Queue::FolderStarts), 1);
        h.until("the box", |s| !s.dialogs.views.is_empty());
        assert!(box_texts(&h)[0].contains("is not responding"));
        h.state.fsjobs.hold(Queue::FolderStarts, false);
        assert!(h.state.fsjobs.idle(Queue::FolderStarts), "the late start is dropped");
        assert!(!crate::spawn::refused(&entry.id.app_id().to_string()), "nothing started");

        h.state.close_all_dialogs();
        h.state.fsjobs.refuse_threads = true;
        h.state.launch_entry(&entry);
        assert!(box_texts(&h)[0].contains("Close some"), "no thread at all");
        h.state.close_all_dialogs();
        h.run_for(HELD_START_WAIT.as_millis() as u64 + 50);
        assert!(h.state.dialogs.views.is_empty(), "told once");
    }

    #[test]
    fn a_start_whose_program_answers_too_late_is_told_and_never_made() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let bin = crate::harness::scratch_dir("late-bin");
        let path = std::env::var_os("PATH").unwrap();
        let dirs = std::iter::once(bin.clone()).chain(std::env::split_paths(&path));
        // SAFETY: the child runs this test alone, before any thread of it reads the environment.
        unsafe { std::env::set_var("PATH", std::env::join_paths(dirs).unwrap()) };
        let mut h = desk();
        crate::fsjobs::setup(&mut h.state);
        h.state.env.refuses_programs = true;
        let (soon, late, asked) = ("reprise-soon", "reprise-late", "reprise-asked");
        h.state.spawn_argv_activated(&[soon]);
        h.until("a start in time", |_| crate::spawn::refused(soon));

        let stopped = reprisebus::testsession::StoppedMount::over(&bin);
        let own = "reprise-restored";
        let bare = crate::spawn::Launch::at_login();
        h.state.fsjobs.start_wait = Some(FREE_START_WAIT);
        (h.state).spawn_in_folder(&[own.into()], None, None, &bare, |_, _| {});
        h.state.fsjobs.start_wait = Some(HELD_START_WAIT);
        h.state.spawn_argv_activated(&[late]);
        h.until("the box", |s| !s.dialogs.views.is_empty());
        let told = box_texts(&h);
        assert!(told[0].starts_with("reprise-late did not start: "), "{told:?}");
        let answer = explorer_asks_on_threads(&mut h, asked, false);
        h.until("Explorer's answer", |_| !answer.is_empty());
        assert_eq!(answer.try_recv().expect("answered").0, libc::ETIMEDOUT);
        h.state.close_all_dialogs();
        h.state.fsjobs.start_wait = Some(HELD_START_WAIT);
        let entry = entry_in("reprise-pinned", &std::env::temp_dir());
        let pin = crate::dialog::Pin::Button("reprise-pinned.desktop".into());
        let pinned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ran = pinned.clone();
        let start = move |_: &mut State| ran.store(true, std::sync::atomic::Ordering::Release);
        h.state.start_pin(entry, pin, start);
        h.until("the pin's box", |s| !s.dialogs.views.is_empty());
        assert!(box_texts(&h)[0].starts_with("reprise-pinned entry did not start: "));
        drop(stopped);
        h.until("the lookups end", |s| {
            s.fsjobs.idle(Queue::FolderStarts) && s.fsjobs.idle(Queue::Starts)
        });
        h.dispatch();
        assert!(!crate::spawn::refused(late) && !crate::spawn::refused(asked));
        assert!(!pinned.load(std::sync::atomic::Ordering::Acquire));
        assert!(crate::spawn::refused(own), "a restored program comes late");
    }

    #[test]
    fn a_start_asked_for_by_a_process_without_the_keyboard_maps_behind() {
        const PID: i32 = i32::MAX - 923;
        let (mut h, _busy, _ex) = explorer_then_record(PID);
        assert_eq!(explorer_starts(&mut h, i32::MAX - 924), (0, String::new()));
        assert!(!first_window_focused(&mut h, PID));
    }

    #[test]
    fn a_start_stamped_at_login_maps_behind_once_the_user_turned() {
        const PID: i32 = i32::MAX - 912;
        let (mut h, _busy) = busy_then_record(PID);
        let at_login = crate::spawn::Launch::at_login();
        assert!(crate::spawn::spawn("true", &h.state.env, Some(&at_login)));
        assert!(!first_window_focused(&mut h, PID));
    }

    #[test]
    fn welcome_at_the_first_login_stays_in_front_of_what_starts_with_it() {
        const WELCOME: i32 = i32::MAX - 980;
        const FAST: i32 = i32::MAX - 981;
        const SLOW: i32 = i32::MAX - 982;
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        for pid in [WELCOME, FAST, SLOW] {
            crate::mapfocus::grant(pid, LOGIN_TURNS);
        }
        assert!(first_window_focused(&mut h, FAST));
        let mut c = h.connect_as(WELCOME);
        let welcome = h.map_toplevel(&mut c, "reprise.welcome", 300, 200);
        assert_eq!(h.state.focused, Some(welcome.id));
        assert!(!first_window_focused(&mut h, SLOW));
        assert_eq!(h.state.focused, Some(welcome.id));
    }

    #[test]
    fn a_tray_clicks_token_raises_its_window_until_a_click_into_another_window() {
        const PID: i32 = i32::MAX - 905;
        for turned in [false, true] {
            let mut b = own_token_behind(PID, false);
            let tray_token = click_tray_item(&mut b.h, PID);
            let busy = b.busy.1;
            if turned {
                user_click(&mut b.h, &mut b.busy.0, busy, Corner::BottomRight);
            }
            b.app.activate(&tray_token, b.chat);
            b.h.roundtrip(&mut b.app);
            match turned {
                true => assert!(b.flashed()),
                false => assert_eq!(b.h.state.focused, Some(b.chat.id), "it raises"),
            }
        }
    }

    #[test]
    fn a_window_shown_on_a_tray_clicks_token_after_a_click_elsewhere_maps_behind() {
        const PID: i32 = i32::MAX - 906;
        let mut b = own_token_behind(PID, false);
        let tray_token = click_tray_item(&mut b.h, PID);
        let busy = b.busy.1;
        user_click(&mut b.h, &mut b.busy.0, busy, Corner::BottomRight);
        let new = b.h.open_toplevel(&mut b.app, "test.new", |_| {});
        map_with_token(&mut b.h, &mut b.app, &tray_token, new);
        assert_eq!(b.h.state.focused, Some(busy.id));
        let flashing = b.h.state.win(new.id).is_some_and(|w| w.attention.is_some());
        assert!(flashing);
    }

    const FLATPAK: &str = "org.example.Chat";

    /// Flatpak app [`FLATPAK`], running as `pid`, has its window behind `busy`; its tray item was
    /// clicked, its bus peer a proxy with another pid.
    fn sandboxed_tray_click(pid: i32) -> Behind {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.app_index = vec![chat_entry("org.example.Chat.desktop")];
        let app = h.connect_in_flatpak_as(FLATPAK, pid);
        let mut b = behind(h, app, FLATPAK);
        let item = crate::tray::TrayItem {
            app_id: Some(FLATPAK.into()),
            sandboxed: true,
            ..chat_item(pid - 1)
        };
        click_item(&mut b.h, item);
        b
    }

    /// The app opens a new window, asking with a token of its own to raise it before it maps.
    fn open_on_own_token(b: &mut Behind) -> Toplevel {
        b.app.mint_token();
        b.h.roundtrip(&mut b.app);
        let token = b.app.side.tokens.last().expect("a token").clone();
        let new = b.h.open_toplevel(&mut b.app, FLATPAK, |_| {});
        map_with_token(&mut b.h, &mut b.app, &token, new);
        new
    }

    #[test]
    fn a_sandboxed_tray_items_app_raises_its_new_window_on_its_own_token() {
        let mut b = sandboxed_tray_click(i32::MAX - 496);
        let new = open_on_own_token(&mut b);
        assert_eq!(b.h.state.focused, Some(new.id));
    }

    #[test]
    fn a_sandboxed_tray_items_app_raises_no_new_window_on_its_own_token_after_a_click_elsewhere() {
        let mut b = sandboxed_tray_click(i32::MAX - 498);
        let busy = b.busy.1;
        user_click(&mut b.h, &mut b.busy.0, busy, Corner::BottomRight);
        let new = open_on_own_token(&mut b);
        assert_eq!(b.h.state.focused, Some(busy.id));
        let flashing = b.h.state.win(new.id).is_some_and(|w| w.attention.is_some());
        assert!(flashing);
    }

    #[test]
    fn a_sandboxed_program_takes_no_raise_granted_to_its_process() {
        const PID: i32 = i32::MAX - 410;
        let mut b = own_token_behind(PID, true);
        b.h.state.grant_raise(None, Some(PID));
        b.present();
        assert!(b.flashed());
    }

    #[test]
    fn a_tray_click_lets_its_program_raise_nothing_once_the_user_clicks_back_into_their_window() {
        const PID: i32 = i32::MAX - 411;
        let mut b = own_token_behind(PID, false);
        click_tray_item(&mut b.h, PID);
        let busy = b.busy.1;
        assert_eq!(b.h.state.focused, Some(busy.id));
        user_click(&mut b.h, &mut b.busy.0, busy, Corner::BottomRight);
        b.present();
        assert!(b.flashed());
    }

    /// A tray click the program answered by raising its window with the tray's token, then the
    /// keyboard moved back to `busy` without the user's input.
    fn raised_with_the_trays_token(pid: i32) -> Behind {
        let mut b = own_token_behind(pid, false);
        click_tray_item(&mut b.h, pid);
        let tray_token = b.h.state.new_activation_token();
        b.app.activate(&tray_token, b.chat);
        b.h.roundtrip(&mut b.app);
        assert_eq!(b.h.state.focused, Some(b.chat.id), "the tray's token raises");
        b
    }

    fn back_to_busy(b: &mut Behind) {
        b.h.state.focus_window(b.busy.1.id);
        b.h.roundtrip(&mut b.busy.0);
    }

    #[test]
    fn a_program_that_raised_with_the_trays_token_raises_once_more_on_its_own_before_any_input() {
        let mut b = raised_with_the_trays_token(i32::MAX - 417);
        back_to_busy(&mut b);
        b.present();
        assert_eq!(b.h.state.focused, Some(b.chat.id));
    }

    #[test]
    fn a_program_that_raised_with_the_trays_token_raises_nothing_on_its_own_after_the_next_key() {
        let mut b = raised_with_the_trays_token(i32::MAX - 418);
        b.h.key(KEY_A, true);
        b.h.key(KEY_A, false);
        b.h.roundtrip(&mut b.app);
        back_to_busy(&mut b);
        b.present();
        assert!(b.flashed(), "a key into the program is a turn from the tray");
    }

    #[test]
    fn a_lock_ends_a_tray_clicks_raise() {
        const PID: i32 = i32::MAX - 416;
        let mut b = own_token_behind(PID, false);
        click_tray_item(&mut b.h, PID);
        crate::lockview::lock(&mut b.h.state);
        b.h.dispatch();
        crate::lockview::unlock(&mut b.h.state);
        b.h.dispatch();
        b.h.state.focus_window(b.busy.1.id);
        b.h.roundtrip(&mut b.busy.0);
        b.present();
        assert!(b.flashed());
    }

    #[test]
    fn a_tray_menu_pick_over_its_programs_window_lets_it_raise_another_window_after_the_menu() {
        // The menu gives the keyboard back as it closes, after the pick asked the program.
        const PID: i32 = i32::MAX - 413;
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut app = h.connect_as(PID);
        let prefs = h.map_toplevel(&mut app, "test.prefs", 300, 200);
        let chat = h.map_toplevel(&mut app, "test.chat", 300, 200);
        user_click(&mut h, &mut app, chat, Corner::BottomRight);
        tray_item(&mut h, PID);
        h.state.open_window_menu_below(chat.id);
        h.dispatch();
        h.roundtrip(&mut app);
        let keyboard = h.state.keyboard();
        assert!(keyboard.is_withheld(), "the menu takes the keys");
        h.state.turns.input_to(None);
        let pick = crate::tray::TrayCommand::MenuEvent {
            id: "chat".into(),
            item: 1,
            token: h.state.new_activation_token(),
        };
        crate::tray::send(&mut h.state, pick);
        h.state.close_menu();
        h.dispatch();
        h.roundtrip(&mut app);
        assert!(!keyboard.is_withheld(), "the window has the keys back");
        app.mint_token();
        h.roundtrip(&mut app);
        let token = app.side.tokens.last().expect("a token").clone();
        app.activate(&token, prefs);
        h.roundtrip(&mut app);
        assert_eq!(h.state.focused, Some(prefs.id));
    }

    use crate::harness::{Harness, TestClient, Toplevel};
    use smithay::backend::input::{ButtonState, InputTime};
    use std::os::unix::fs::PermissionsExt;

    /// On a touchscreen: a program's `target` window behind `busy`, another program's, which holds
    /// the keyboard, and a launcher whose 200x30 panel in the top-left corner takes no keyboard.
    pub(crate) struct Launcher {
        pub h: Harness,
        launcher: TestClient,
        app: TestClient,
        pub target: Toplevel,
        /// Its client stays connected while the test runs.
        pub busy: (TestClient, Toplevel),
    }

    pub(crate) fn launcher() -> Launcher {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.add_touchscreen();
        let (app, target) = h.client("test.app", 300, 200);
        let (mut other, busy) = h.client("test.busy", 300, 200);
        let mut launcher = h.connect();
        h.map_panel(&mut launcher);
        launcher.bind_touch();
        h.roundtrip(&mut launcher);
        h.state.focus_window(busy.id);
        h.roundtrip(&mut other);
        Launcher { h, launcher, app, target, busy: (other, busy) }
    }

    impl Launcher {
        /// A tap on the panel; the down's serial the launcher heard.
        pub(crate) fn tap_panel(&mut self) -> u32 {
            self.h.tap(100.0, 15.0);
            self.h.roundtrip(&mut self.launcher);
            self.launcher.side.touch_down_serial
        }

        /// A click on the panel; the press's and the release's serials the launcher heard.
        fn click_panel(&mut self) -> (u32, u32) {
            self.h.pointer_to(100.0, 15.0);
            self.h.button(crate::harness::LEFT, true);
            self.h.roundtrip(&mut self.launcher);
            let press = self.launcher.side.button_serial;
            self.h.button(crate::harness::LEFT, false);
            self.h.roundtrip(&mut self.launcher);
            (press, self.launcher.side.button_serial)
        }

        /// A token the launcher asks on `serial`, naming no surface as GTK does without the
        /// keyboard.
        fn mint(&mut self, serial: u32) -> String {
            self.launcher.token_from(serial, None);
            self.h.roundtrip(&mut self.launcher);
            self.launcher.side.tokens.last().expect("a token").clone()
        }

        /// `token` presented for `target`.
        fn present(&mut self, token: &str) {
            self.app.activate(token, self.target);
            self.h.roundtrip(&mut self.app);
        }

        /// [`Launcher::mint`] on `serial`, presented for `target`.
        pub(crate) fn raise_on(&mut self, serial: u32) {
            let token = self.mint(serial);
            self.present(&token);
        }

        /// A point inside `busy`'s window, clear of the panel.
        pub(crate) fn busy_point(&self) -> (f64, f64) {
            let w = self.h.state.win(self.busy.1.id).expect("busy");
            let (x, y) = (w.x + w.geom.client.x + 20, w.y + w.geom.client.y + 40);
            (f64::from(x), f64::from(y))
        }

        pub(crate) fn keyboard_on_busy(&self) -> bool {
            self.h.state.focused == Some(self.busy.1.id)
        }
    }

    #[test]
    fn a_tap_on_a_launcher_without_the_keyboard_lets_it_raise_a_window() {
        let mut l = launcher();
        let down = l.tap_panel();
        assert_ne!(down, 0, "the panel hears the finger");
        assert_eq!(l.h.state.focused, Some(l.busy.1.id));
        l.raise_on(down);
        assert_eq!(l.h.state.focused, Some(l.target.id));
    }

    #[test]
    fn a_tap_on_a_launcher_raises_nothing_on_an_older_tap_or_after_a_tap_elsewhere() {
        let mut l = launcher();
        let first = l.tap_panel();
        let second = l.tap_panel();
        l.raise_on(first);
        assert_eq!(l.h.state.focused, Some(l.busy.1.id), "on the older tap");

        let w = l.h.state.win(l.busy.1.id).expect("busy");
        let (x, y) = (w.x + w.geom.client.x + 20, w.y + w.geom.client.y + 20);
        l.h.tap(f64::from(x), f64::from(y));
        l.raise_on(second);
        assert_eq!(l.h.state.focused, Some(l.busy.1.id), "after a finger landed elsewhere");
        assert!(l.h.state.win(l.target.id).is_some_and(|w| w.attention.is_some()));
    }

    #[test]
    fn a_program_that_was_not_tapped_raises_nothing_on_the_taps_serial() {
        let mut l = launcher();
        let down = l.tap_panel();
        l.app.token_on(down, l.target);
        l.h.roundtrip(&mut l.app);
        let token = l.app.side.tokens.last().expect("a token").clone();
        l.app.activate(&token, l.target);
        l.h.roundtrip(&mut l.app);
        assert_eq!(l.h.state.focused, Some(l.busy.1.id));
    }

    #[test]
    fn a_finger_a_drag_keeps_from_the_launcher_lets_it_raise_nothing() {
        let mut l = launcher();
        l.busy.0.bind_touch();
        l.h.roundtrip(&mut l.busy.0);
        let (x, y) = l.busy_point();
        l.h.finger_down(0, x, y);
        l.h.roundtrip(&mut l.busy.0);
        let serial = l.busy.0.side.touch_down_serial;
        let source = l.busy.0.data_source(&["text/plain"], b"x");
        let origin = l.busy.0.side.shells[l.busy.1.shell].surface.clone();
        (l.busy.0.data_device()).start_drag(Some(&source), &origin, None, serial);
        l.h.roundtrip(&mut l.busy.0);
        assert!(l.h.state.dnd.running(), "busy drags under the first finger");

        l.h.finger_down(1, 100.0, 15.0);
        l.h.roundtrip(&mut l.launcher);
        assert_eq!(l.launcher.side.touch_down_serial, 0, "the panel hears no down");
        let down = (l.h.state.seat.get_touch())
            .and_then(|t| t.last_down())
            .expect("the second finger's down");
        l.raise_on(down.into());
        assert!(l.keyboard_on_busy());
    }

    #[test]
    fn a_second_finger_on_the_launcher_lets_it_raise_a_window() {
        let mut l = launcher();
        l.busy.0.bind_touch();
        l.h.roundtrip(&mut l.busy.0);
        let (x, y) = l.busy_point();
        l.h.finger_down(0, x, y);
        l.h.finger_down(1, 100.0, 15.0);
        l.h.roundtrip(&mut l.launcher);
        let down = l.launcher.side.touch_down_serial;
        assert_ne!(down, 0, "the panel hears the second finger");
        l.raise_on(down);
        assert_eq!(l.h.state.focused, Some(l.target.id));
    }

    #[test]
    fn a_tap_on_a_launcher_raises_nothing_on_a_serial_it_was_not_sent() {
        let mut l = launcher();
        let down = l.tap_panel();
        l.raise_on(down.wrapping_add(1000));
        assert!(l.keyboard_on_busy(), "on a later serial");
    }

    #[test]
    fn a_tap_on_a_launcher_lets_it_raise_twice() {
        let mut l = launcher();
        let down = l.tap_panel();
        let tokens: Vec<String> = (0..3).map(|_| l.mint(down)).collect();
        let mut raised = Vec::new();
        for token in &tokens {
            l.h.state.focus_window(l.busy.1.id);
            l.present(token);
            raised.push(l.h.state.focused == Some(l.target.id));
        }
        assert_eq!(raised, [true, true, false]);
    }

    type Press = fn(&mut Launcher) -> u32;
    const PRESSES: [(&str, Press); 2] =
        [("a tap", Launcher::tap_panel), ("a click", |l| l.click_panel().0)];

    #[test]
    fn a_press_on_a_launcher_raises_nothing_after_a_click_elsewhere() {
        for (what, press) in PRESSES {
            let mut l = launcher();
            let serial = press(&mut l);
            let (x, y) = l.busy_point();
            l.h.click(x, y);
            l.raise_on(serial);
            assert!(l.keyboard_on_busy(), "{what}");
        }
    }

    #[test]
    fn a_press_on_a_launcher_raises_nothing_after_a_key_another_program_hears() {
        for (what, press) in PRESSES {
            let mut l = launcher();
            let serial = press(&mut l);
            l.h.key(30, true);
            l.h.key(30, false);
            l.raise_on(serial);
            assert!(l.keyboard_on_busy(), "{what}");
        }
    }

    #[test]
    fn a_press_on_a_launcher_raises_nothing_once_the_session_locked() {
        for (what, press) in PRESSES {
            let mut l = launcher();
            let serial = press(&mut l);
            crate::lockview::lock(&mut l.h.state);
            l.h.dispatch();
            let token = l.mint(serial);
            crate::lockview::unlock(&mut l.h.state);
            l.h.dispatch();
            l.h.state.focus_window(l.busy.1.id);
            l.present(&token);
            assert!(l.keyboard_on_busy(), "{what}");
        }
    }

    #[test]
    fn a_click_on_a_launcher_without_the_keyboard_lets_it_raise_a_window_on_the_press() {
        let mut l = launcher();
        let (press, _) = l.click_panel();
        assert_ne!(press, 0, "the panel hears the button");
        assert!(l.keyboard_on_busy());
        l.raise_on(press);
        assert_eq!(l.h.state.focused, Some(l.target.id));
    }

    #[test]
    fn a_click_on_a_launcher_raises_nothing_on_the_release() {
        let mut l = launcher();
        let (_, release) = l.click_panel();
        l.raise_on(release);
        assert!(l.keyboard_on_busy());
    }

    #[test]
    fn only_the_newest_press_on_a_launcher_lets_it_raise_a_window() {
        let mut l = launcher();
        let down = l.tap_panel();
        let (press, _) = l.click_panel();
        l.raise_on(down);
        assert!(l.keyboard_on_busy(), "on the tap before the click");
        l.raise_on(press);
        assert_eq!(l.h.state.focused, Some(l.target.id), "on the click");
    }

    #[test]
    fn a_token_minted_on_a_click_before_a_lock_raises_nothing_after_the_unlock() {
        let mut l = launcher();
        let (press, _) = l.click_panel();
        let token = l.mint(press);
        crate::lockview::lock(&mut l.h.state);
        l.h.dispatch();
        crate::lockview::unlock(&mut l.h.state);
        l.h.dispatch();
        l.h.state.focus_window(l.busy.1.id);
        l.present(&token);
        assert!(l.keyboard_on_busy());
        assert!(l.h.state.win(l.target.id).is_some_and(|w| w.attention.is_some()));
    }

    #[test]
    fn a_click_on_a_launcher_raises_nothing_after_a_press_on_an_overlay_above_it() {
        let mut l = launcher();
        let (press, _) = l.click_panel();
        l.h.state.open_region(false);
        assert!(l.h.state.panels.region.is_some());
        l.h.button(crate::harness::LEFT, true);
        l.raise_on(press);
        assert_ne!(l.h.state.focused, Some(l.target.id));
    }

    #[test]
    fn in_lock_mode_a_remote_click_on_a_launcher_lets_it_raise_a_window() {
        use crate::inputproto::InputSource;
        let mut h = Harness::new();
        h.output("eDP-1", 1920, 1080);
        let (_portal, _lock) = h.begin_lock_mode(&[(0, 0, 1280, 720, 100)]);
        h.remote_pointer_to(480.0, 400.0);
        let (mut app, target) = h.client("test.app", 300, 200);
        let (mut other, busy) = h.client("test.busy", 300, 200);
        let mut launcher = h.connect();
        h.map_panel(&mut launcher);
        h.state.focus_window(busy.id);
        h.roundtrip(&mut other);
        h.remote_pointer_to(100.0, 15.0);
        h.from(InputSource::Remote, |s| {
            s.handle_button(crate::harness::LEFT, ButtonState::Pressed, InputTime::now())
        });
        h.roundtrip(&mut launcher);
        let press = launcher.side.button_serial;
        assert_ne!(press, 0, "the panel on the remote side hears the button");
        assert_eq!(h.state.focused, Some(busy.id), "the panel takes no keyboard");
        launcher.token_from(press, None);
        h.roundtrip(&mut launcher);
        let token = launcher.side.tokens.last().expect("a token").clone();
        app.activate(&token, target);
        h.roundtrip(&mut app);
        assert_eq!(h.state.focused, Some(target.id));
    }

    #[test]
    fn a_press_trusts_its_client_on_its_serial_for_a_moment_and_two_tokens() {
        let (a, b) = two_clients();
        let mut p = LastPress::default();
        p.heard(Some(a.clone()), Serial::from(7));
        let now = Instant::now();
        let on = |s: u32| Some(Serial::from(s));
        assert!(!p.trusts(on(7), Some(&b), now), "another client");
        assert!(!p.trusts(on(7), None, now), "no client");
        assert!(!p.trusts(on(8), Some(&a), now), "another serial");
        assert!(!p.trusts(on(7), Some(&a), now + PICK_GRACE), "too late");
        p.input_to(Some(&a));
        assert!(p.trusts(on(7), Some(&a), now), "input to its own client");
        assert!(p.trusts(on(7), Some(&a), now));
        assert!(!p.trusts(on(7), Some(&a), now), "a third token");
        p.heard(Some(a.clone()), Serial::from(9));
        p.input_to(Some(&b));
        assert!(!p.trusts(on(9), Some(&a), now), "input to another client");
        p.heard(Some(a.clone()), Serial::from(10));
        p.heard(None, Serial::from(11));
        assert!(!p.trusts(on(10), Some(&a), now), "a press Reprise kept");
    }

    #[test]
    fn a_press_lets_its_client_name_it_or_a_later_serial_for_a_moment() {
        let (a, b) = two_clients();
        let mut p = LastPress::default();
        p.heard(Some(a.clone()), Serial::from(7));
        let now = Instant::now();
        assert!(p.heard_by(&a, Serial::from(7), now), "the press");
        assert!(p.heard_by(&a, Serial::from(8), now), "its release");
        assert!(!p.heard_by(&a, Serial::from(6), now), "an older serial");
        assert!(!p.heard_by(&b, Serial::from(7), now), "another client");
        assert!(!p.heard_by(&a, Serial::from(8), now + PICK_GRACE), "the moment has passed");
    }

    /// A click in the middle of window `t`, given the keyboard first; the serial `c` heard for it.
    fn click_on(h: &mut Harness, c: &mut TestClient, t: Toplevel) -> u32 {
        h.state.focus_window(t.id);
        h.roundtrip(c);
        let (x, y) = h.centre(t.id);
        h.click(x, y);
        h.roundtrip(c);
        c.side.button_serial
    }

    /// A token `c` asks on `serial` from `from`, presented for `raise`.
    fn raise_on(h: &mut Harness, c: &mut TestClient, serial: u32, from: Toplevel, raise: Toplevel) {
        c.token_on(serial, from);
        h.roundtrip(c);
        let token = c.side.tokens.last().expect("a token").clone();
        c.activate(&token, raise);
        h.roundtrip(c);
    }

    #[test]
    fn a_programs_activation_gives_the_keyboard_to_the_window_it_names_not_to_its_find_box() {
        let (mut h, mut c, folder) = Harness::new().screen_and_window("test.folder", 300, 200);
        let sheet = h.map_toplevel(&mut c, "test.sheet", 300, 200);
        let find = h.map_dialog(&mut c, "test.sheet", Some(sheet), "", (200, 100));
        let go = click_on(&mut h, &mut c, find);
        raise_on(&mut h, &mut c, go, find, sheet);
        assert_eq!(h.state.focused, Some(sheet.id), "from the box itself");

        type Raise = fn(&mut Harness, &mut TestClient, Toplevel);
        let raises: [(&str, Raise); 3] = [
            ("a launch's token", |h, c, t| {
                let token = h.state.new_activation_token();
                c.activate(&token, t);
                h.roundtrip(c);
            }),
            ("a startup id", |h, _, t| {
                let id = h.state.new_activation_token();
                h.state.present_startup_id(t.id, &id);
            }),
            ("its own restore", |h, _, t| h.state.restore_on_request(t.id)),
        ];
        for (how, raise) in raises {
            for minimized in [true, false] {
                if !minimized && how == "its own restore" {
                    continue;
                }
                h.state.focus_window(find.id);
                h.state.set_minimized(sheet.id, minimized);
                h.state.focus_window(folder.id);
                raise(&mut h, &mut c, sheet);
                assert_eq!(h.state.focused, Some(sheet.id), "{how}, minimized: {minimized}");
            }
        }

        let save = h.map_modal(&mut c, "test.sheet", sheet, (200, 100));
        for (how, raise) in raises {
            h.state.set_minimized(sheet.id, true);
            h.state.focus_window(folder.id);
            raise(&mut h, &mut c, sheet);
            assert_eq!(h.state.focused, Some(save.id), "{how}: the modal box");
        }
    }

    #[test]
    fn a_pick_from_a_programs_menu_raises_another_of_its_windows_after_the_menu_closes() {
        let (mut h, mut c, sheet) = Harness::new().screen_and_window("test.sheet", 300, 200);
        let folder = h.map_toplevel(&mut c, "test.folder", 300, 200);
        click_on(&mut h, &mut c, folder);
        let menu = h.map_popup(&mut c, folder, 100, 80);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&menu.surface));
        let w = h.state.win(folder.id).expect("the folder");
        let (x, y) = (w.x + w.geom.client.x + 10, w.y + w.geom.client.y + 10);
        h.click(f64::from(x), f64::from(y));
        h.roundtrip(&mut c);
        let pick = c.side.button_serial;
        let enters = c.side.enters;
        c.hide_popup(&menu);
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters + 1, "the keyboard comes back to the folder");
        raise_on(&mut h, &mut c, pick, folder, sheet);
        assert_eq!(h.state.focused, Some(sheet.id));
    }

    #[test]
    fn a_click_in_a_programs_dialog_raises_another_of_its_windows_after_the_dialog_closes() {
        let (mut h, mut c, sheet) = Harness::new().screen_and_window("test.sheet", 300, 200);
        let folder = h.map_toplevel(&mut c, "test.folder", 300, 200);
        let dialog = h.map_dialog(&mut c, "test.folder", Some(folder), "", (200, 100));
        let ok = click_on(&mut h, &mut c, dialog);
        c.destroy(dialog);
        h.roundtrip(&mut c);
        assert_eq!(h.state.focused, Some(folder.id));
        raise_on(&mut h, &mut c, ok, folder, sheet);
        assert_eq!(h.state.focused, Some(sheet.id));
    }

    #[test]
    fn a_token_minted_before_the_lock_raises_nothing_under_it() {
        let (mut h, mut c, sheet) = Harness::new().screen_and_window("test.sheet", 300, 200);
        let folder = h.map_toplevel(&mut c, "test.folder", 300, 200);
        let pick = click_on(&mut h, &mut c, folder);
        c.token_on(pick, folder);
        h.roundtrip(&mut c);
        let token = c.side.tokens.last().expect("a token").clone();
        crate::lockview::lock(&mut h.state);
        h.dispatch();
        c.activate(&token, sheet);
        h.roundtrip(&mut c);
        assert_eq!(h.state.focused, Some(folder.id));
        assert!(h.state.win(sheet.id).is_some_and(|w| w.attention.is_some()));
    }

    #[test]
    fn a_program_without_the_keyboard_raises_nothing_on_a_serial_as_new_as_the_focused_ones() {
        let (mut h, mut other, behind) = Harness::new().screen_and_window("test.other", 300, 200);
        let second = h.map_toplevel(&mut other, "test.other", 300, 200);
        let (mut c, folder) = h.client("test.folder", 300, 200);
        let click = click_on(&mut h, &mut c, folder);
        raise_on(&mut h, &mut other, click, behind, second);
        assert_eq!(h.state.focused, Some(folder.id));
        assert!(h.state.win(second.id).is_some_and(|w| w.attention.is_some()));
    }

    #[test]
    fn a_serial_from_before_the_keyboard_went_elsewhere_raises_nothing() {
        let (mut h, mut other, elsewhere) =
            Harness::new().screen_and_window("test.other", 300, 200);
        let (mut c, sheet) = h.client("test.sheet", 300, 200);
        let folder = h.map_toplevel(&mut c, "test.folder", 300, 200);
        let before = click_on(&mut h, &mut c, folder);
        click_on(&mut h, &mut other, elsewhere);
        h.state.focus_window(folder.id);
        h.roundtrip(&mut c);
        raise_on(&mut h, &mut c, before, folder, sheet);
        assert_eq!(h.state.focused, Some(folder.id), "after another program had it");

        let before = click_on(&mut h, &mut c, folder);
        h.state.focus_desktop();
        h.state.focus_window(folder.id);
        h.roundtrip(&mut c);
        raise_on(&mut h, &mut c, before, folder, sheet);
        assert_eq!(h.state.focused, Some(folder.id), "after the desktop had it");
    }

    #[test]
    fn a_run_line_opens_a_document_and_names_a_missing_program_over_the_open_box() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let run = |h: &mut crate::harness::Harness| {
            h.state.open_dialog(crate::dialog::Dialog::run(&[]));
            h.state.dialogs.views.last().expect("Run").id
        };
        crate::spawn::record();
        let from = run(&mut h);
        h.state.run_line_activated("reprise-no-such-program --flag", from);
        h.until("the notice", |s| s.dialogs.views.len() == 2);
        assert!(h.state.dialog_index(from).is_some());
        assert!(
            (h.state.dialogs.views[1].dialog.text)
                .starts_with("Reprise cannot find 'reprise-no-such-program --flag'."),
            "the notice names the whole line"
        );
        assert_eq!(crate::spawn::recorded(), Vec::<String>::new());
        h.state.close_all_dialogs();

        let dir = crate::harness::scratch_dir("run-line");
        let doc = dir.file("notes.txt", "");
        std::fs::set_permissions(&doc, std::fs::Permissions::from_mode(0o644)).unwrap();
        let from = run(&mut h);
        h.state.run_line_activated(&doc.display().to_string(), from);
        h.until("the document opens", |s| {
            s.dialog_index(from).is_none()
                && (!s.dialogs.views.is_empty() || !crate::spawn::recorded().is_empty())
        });
        assert!(
            !crate::spawn::recorded().contains(&"notes.txt".to_string()),
            "the document is not handed to the shell"
        );
    }

    /// Run with `line` in its field, its line checked on a thread, and starts recorded.
    fn run_box(line: &str) -> crate::harness::Harness {
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.output("o", 800, 600);
        h.state.open_dialog(crate::dialog::Dialog::run(&[line.to_string()]));
        crate::spawn::record();
        h
    }

    #[test]
    fn a_run_line_takes_a_path_in_quotes_or_with_its_spaces_and_says_when_it_is_missing() {
        let dir = crate::harness::scratch().join("run-spaced");
        dir.folder("my notes");
        reprisebus::testbus::script(&dir, "my tool", "");
        std::fs::create_dir_all(dir.join("my tool x")).unwrap();
        // As a folder that may not be read, but for root too.
        std::os::unix::fs::symlink("a loop", dir.join("a loop")).unwrap();
        let run = |line: String| {
            let mut h = run_box(&line);
            tap(&mut h, KEY_ENTER);
            h.until("the line is checked", |s| s.dialogs.checking.is_empty());
            let last = h.state.dialogs.views.last();
            let said = last.map(|v| v.dialog.text.clone());
            (crate::spawn::recorded(), said.unwrap_or_default())
        };
        let (dir, open) = (dir.display(), ["reprise-explorer".to_string()]);
        for line in
            [format!("\"{dir}/my notes\""), format!("'{dir}/my notes'"), format!("{dir}/my notes")]
        {
            assert_eq!(run(line.clone()).0, open, "{line}: the folder opens");
        }
        for line in
            [format!("\"{dir}/my tool\""), format!("{dir}/my tool"), format!("'{dir}/my tool'")]
        {
            assert_eq!(run(line.clone()).0, ["my tool"], "{line}: the program starts");
        }
        for quote in ['"', '\''] {
            for name in ["no notes", "a loop/x"] {
                let (ran, said) = run(format!("{quote}{dir}/{name}{quote}"));
                assert!(ran.is_empty(), "nothing runs: {ran:?}");
                let want = format!("Reprise cannot find '{dir}/{name}'.");
                assert!(said.starts_with(&want), "{said}");
            }
        }
        let (ran, said) = run("Letters/gone.txt".into());
        assert!(ran.is_empty(), "nothing runs: {ran:?}");
        assert!(said.starts_with("Reprise cannot find '~/Letters/gone.txt'."), "{said}");
    }

    #[test]
    fn a_run_path_without_a_start_is_one_below_the_home_folder() {
        for (line, below) in [
            (" Documents/notes.txt", Some("~/Documents/notes.txt")),
            ("Documents/my notes.txt", Some("~/Documents/my notes.txt")),
            ("\"my notes/x\" -v", Some("\"~/my notes/x\" -v")),
            ("'my tool' a/b", None),
            ("foot a/b", None),
            ("documents/", None),
            ("/opt/tool", None),
            ("~/tool", None),
            ("'~/tool'", None),
            ("'", None),
            ("", None),
        ] {
            assert_eq!(below_home(line).as_deref(), below, "{line}");
        }
    }

    #[test]
    fn a_run_line_opens_a_file_address_as_its_path_and_a_quoted_program_takes_arguments() {
        let dir = crate::harness::scratch_dir("run-address");
        std::fs::create_dir_all(dir.join("my notes")).unwrap();
        reprisebus::testbus::script(&dir, "my tool", "");
        let run = |line: String| {
            let mut h = run_box(&line);
            tap(&mut h, KEY_ENTER);
            h.until("the line is checked", |s| s.dialogs.checking.is_empty());
            let said = h.state.dialogs.views.last().map(|v| v.dialog.text.clone());
            (crate::spawn::recorded(), said.unwrap_or_default())
        };
        let dir = dir.display();
        for (line, starts) in [
            (format!("file://{dir}/my%20notes"), "reprise-explorer"),
            (format!("\"{dir}/my tool\" --all"), "my tool"),
            ("https://example.com/a?b=c&d".into(), "xdg-open"),
            ("www.example.com".into(), "xdg-open"),
            ("example.com/a?b=c&d".into(), "xdg-open"),
            ("localhost:8000".into(), "xdg-open"),
            ("smb://nas/public".into(), "reprise-explorer"),
            ("\"smb://nas/public\"".into(), "reprise-explorer"),
            (format!("file:{dir}/my notes"), "reprise-explorer"),
            (format!("FILE://{dir}/my%20notes"), "reprise-explorer"),
        ] {
            assert_eq!(run(line.clone()).0, [starts], "{line}");
        }
        let (ran, said) = run(format!("'{dir}/no tool' --all"));
        assert!(ran.is_empty(), "nothing runs: {ran:?}");
        let want = format!("Reprise cannot find '{dir}/no tool'.");
        assert!(said.starts_with(&want), "{said}");
        let (ran, said) = run("file://nas/share".into());
        assert!(ran.is_empty(), "nothing runs: {ran:?}");
        assert_eq!(
            said,
            "Reprise cannot open 'file://nas/share': it names a file on another computer. \
             To open a shared folder there, type smb://nas/share."
        );
    }

    #[test]
    fn a_run_address_goes_to_explorer_without_its_password_or_to_the_browser() {
        let opened = |line| match address_line(line) {
            Some(RunLine::Address(argv)) => argv.join(" ".as_ref()),
            other => panic!("{line}: {other:?}"),
        };
        let web = "https://example.com/a?b=c&d";
        assert_eq!(opened(web), *format!("xdg-open {web}"));
        assert_eq!(opened("smb://bob:pw@nas/a"), "reprise-explorer smb://bob@nas/a");
        for line in ["/tmp", "firefox", "steam://run/1", "A=smb://bob:pw@nas/a b"] {
            assert_eq!(address_line(line), None, "{line}");
        }
    }

    #[test]
    fn a_run_address_of_a_programs_own_opens_in_it_or_says_that_none_does() {
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        let list = reprisefs::props::user_mimeapps().expect("a config home");
        std::fs::create_dir_all(list.parent().unwrap()).unwrap();
        let text = "[Default Applications]\nx-scheme-handler/steam=steam.desktop\n";
        std::fs::write(&list, text).unwrap();
        let entry = "[Desktop Entry]\nType=Application\nName=Steam\nExec=steam %u\n";
        let steam =
            reprisefs::apps::parse_desktop(entry, &"steam.desktop".parse().unwrap()).unwrap();
        let none = |address: &str| {
            format!("Reprise cannot open '{address}': no installed program opens such addresses.")
        };
        for (line, starts, said) in [
            ("steam://run/1", Some("xdg-open"), String::new()),
            ("\"STEAM:run\"", Some("xdg-open"), String::new()),
            ("mailto:bob@example.com?subject=a", None, none("mailto:bob@example.com?subject=a")),
            ("rtsp://bob:pw@nas/a", None, none("rtsp://bob@nas/a")),
        ] {
            let mut h = run_box(line);
            h.state.app_index = vec![steam.clone()];
            tap(&mut h, KEY_ENTER);
            h.until("the line is checked", |s| s.dialogs.checking.is_empty());
            let box_text = h.state.dialogs.views.last().map(|v| v.dialog.text.clone());
            assert_eq!(crate::spawn::recorded(), Vec::from_iter(starts), "{line}");
            assert_eq!(box_text.unwrap_or_default(), said, "{line}");
        }
    }

    #[test]
    fn a_line_that_starts_like_an_address_is_no_programs_own() {
        for line in [r"C:\Games\a.exe", "steam:", "steam://run 1", "file:a", "smb:nas", "a/b:c"] {
            assert_eq!(own_address(line), None, "{line}");
        }
    }

    #[test]
    fn a_run_address_nothing_opens_stays_in_the_box_without_its_password() {
        for (line, word) in [
            ("sftp://bob:pw@nas:a/b", "sftp://bob@nas:a/b"),
            ("https://bob:pw@example.com and more", "https://bob@example.com"),
            ("file://localhost", "file://localhost"),
            (r"C:\x", r"C:\x"),
            (r#""d:\My Games\a.exe" -w"#, r#""d:\My Games\a.exe" -w"#),
        ] {
            let missing = RunLine::Missing(word.into());
            assert_eq!(address_line(line), Some(missing), "{line}");
        }
    }

    #[test]
    fn a_run_line_without_a_scheme_is_an_address_when_it_names_a_host() {
        for line in [
            "www.example.org",
            "WWW.notes.txt",
            "example.org",
            "example.co.uk/a?b=c&d#e",
            "example.com:8080/x",
            "localhost:8000",
            "nas:5000/photo",
            "192.168.1.1",
            "my-shop.com",
            "example.dev",
            "bbc.co.uk",
            "example.tool/",
            "de.example.org",
            "shop.example.de",
            "repubblica.it",
            "onet.pl",
            "x.ai",
            "about.me",
            "www.point.md",
            "point.md/",
            "docs.example.rs/a.html",
            "example.sh:8080",
            "org.example.Tool:80",
            "org.example.Tool/a",
            "fritz.box",
            "NAS.Fritz.box",
            "nas.local",
            "router.lan",
            "printer.home",
            "wiki.corp.internal",
        ] {
            assert_eq!(bare_address(line), Some(format!("http://{line}")), "{line}");
        }
        for line in [
            "notes.txt",
            "localhost",
            "Documents",
            "bin/tool.sh",
            "./tool",
            "~/a.b",
            "python3.12",
            "1.2",
            "nas:x",
            "bob@example.org",
            "example.org; ls",
            "my letter.doc",
            "a..org",
            "",
            "todo.md",
            "backup.tar.gz",
            "script.js",
            "main.go",
            "data.db",
            "nginx.conf",
            "config.ini",
            "game.cfg",
            "installer.run",
            "backup.sh",
            "my.notes.md",
            "main.rs",
            "main.rs?x",
            "main.tf",
            "ubuntu.box",
            "run.py",
            "org.gnome.Calculator",
            "com.example.tool",
            "com.example.app",
            "io.github.someone.tool",
            "de.example.Shortwave",
        ] {
            assert_eq!(bare_address(line), None, "{line}");
        }
    }

    #[test]
    fn a_run_line_that_names_a_folder_of_the_home_folder_opens_it() {
        let home = crate::harness::scratch().join("run-home");
        for d in ["Documents/Letters", "My Album", "Bob's", "site.org"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        let place = |line: &str| place_line(line, Some(&home), Some("http://x".into()));
        for (line, folder) in [
            ("Documents", "Documents"),
            (" documents/ ", "Documents"),
            ("Documents/Letters", "Documents/Letters"),
            ("My Album", "My Album"),
            ("'my album'", "My Album"),
            ("Bob's", "Bob's"),
            ("site.org", "site.org"),
        ] {
            let want = RunLine::Folder(home.join(folder));
            assert_eq!(place(line), Some(want), "{line}");
        }
        let web = RunLine::Address(vec!["xdg-open".into(), "http://x".into()]);
        for line in ["Letters", "Documents/None", ""] {
            assert_eq!(place(line).as_ref(), Some(&web), "{line}: no folder there");
        }
        for line in [".", "..", "../run-home"] {
            assert_eq!(place(line), None, "{line}: no name of a folder there");
        }
        assert_eq!(place_line("Letters", Some(&home), None), None);
        assert_eq!(place_line("Documents", None, None), None);
    }

    #[test]
    fn a_run_line_that_names_a_file_of_the_home_folder_is_no_address() {
        let home = crate::harness::scratch_dir("run-files");
        std::fs::create_dir_all(home.join("my.project")).unwrap();
        for f in ["Site.org", "my.project/run.sh", "setup.local"] {
            std::fs::write(home.join(f), "").unwrap();
        }
        std::os::unix::fs::symlink("gone", home.join("link.org")).unwrap();
        let place = |line: &str| {
            let web = bare_address(line);
            assert!(web.is_some(), "{line} looks like a host");
            place_line(line, Some(&home), web)
        };
        for line in [
            "Site.org",
            "site.org",
            "site.org/",
            "my.project/run.sh",
            "my.project/../Site.org",
            "link.org",
            "setup.local",
        ] {
            assert_eq!(place(line), None, "{line}");
        }
        let folder = RunLine::Folder(home.join("my.project"));
        assert_eq!(place("my.project/"), Some(folder));
        assert!(matches!(place("my.project/none"), Some(RunLine::Address(_))));
    }

    #[test]
    fn the_run_history_keeps_a_server_address_without_its_password() {
        for line in ["smb://bob:pw@nas/a", "'smb://bob:pw@nas/a'"] {
            let mut h = run_box(line);
            tap(&mut h, KEY_ENTER);
            assert_eq!(crate::spawn::recorded(), ["reprise-explorer"], "{line}");
            assert_eq!(h.state.dialogs.run_history, ["smb://bob@nas/a"]);
        }
    }

    #[test]
    fn a_run_line_in_quotes_or_with_spaces_never_runs_the_lines_of_a_document() {
        let dir = crate::harness::scratch_dir("run-document");
        for name in ["my notes.txt", "notes.txt"] {
            let doc = dir.join(name);
            std::fs::write(&doc, "touch ran\n").unwrap();
            std::fs::set_permissions(&doc, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let text = "[Desktop Entry]\nType=Application\nName=Notepad\nExec=reprise-notepad %f\n\
                    MimeType=text/plain;\n";
        let id = "reprise-notepad.desktop".parse().unwrap();
        let notepad = vec![reprisefs::apps::parse_desktop(text, &id).expect("an entry")];
        let dir = dir.display();
        for line in [
            format!("{dir}/my notes.txt"),
            format!("\"{dir}/my notes.txt\""),
            format!("'{dir}/notes.txt'"),
        ] {
            let mut h = run_box(&line);
            h.state.app_index = notepad.clone();
            tap(&mut h, KEY_ENTER);
            h.until("it opens", |_| !crate::spawn::recorded().is_empty());
            assert_eq!(crate::spawn::recorded(), ["reprise-notepad"], "{line}");
        }
    }

    #[test]
    fn a_line_that_starts_with_a_programs_path_stays_a_command() {
        let dir = crate::harness::scratch_dir("run-command");
        std::fs::create_dir_all(dir.join("tool data")).unwrap();
        let tool = dir.file("tool", "#!/bin/sh\n");
        let line = format!("{} data", tool.display());
        let mode = |m| std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o755);
        assert_eq!(crate::spawn::spaced_path(&line, None), None);
        mode(0o644);
        let folder = crate::spawn::spaced_path(&line, None);
        assert_eq!(folder, Some(dir.join("tool data")));
    }

    /// Key `code` down and up without turning the loop, so no check lands in between.
    fn tap(h: &mut crate::harness::Harness, code: u32) {
        for pressed in [true, false] {
            h.state.with_source(crate::inputproto::InputSource::Physical, |s| {
                s.handle_key((code + 8).into(), pressed, InputTime::now())
            });
        }
    }

    #[test]
    fn enter_twice_in_run_before_its_line_is_checked_runs_it_once() {
        let mut h = run_box("true");
        tap(&mut h, KEY_ENTER);
        tap(&mut h, KEY_ENTER);
        h.until("the line is checked", |s| s.dialogs.checking.is_empty());
        assert_eq!(crate::spawn::recorded().len(), 1);
        assert!(h.state.dialogs.views.is_empty());
    }

    #[test]
    fn a_silent_place_is_told_of_over_run_and_opens_late_unless_another_line_was_run() {
        /// The check of `line` in the open box, its notice up; `found` comes once the sender is gone.
        fn silent(h: &mut Harness, line: &str, found: RunLine) -> std::sync::mpsc::Sender<()> {
            let id = h.state.dialogs.views[0].id;
            let (answer, waits) = std::sync::mpsc::channel();
            h.state.check_run_line(line.into(), id, move || {
                let _ = waits.recv();
                found
            });
            h.until("the notice", |s| s.dialogs.views.len() == 2);
            answer
        }
        let mut h = run_box("true");
        drop(silent(&mut h, "late", RunLine::Command));
        h.until("it starts", |_| !crate::spawn::recorded().is_empty());
        assert_eq!(crate::spawn::recorded(), ["late"]);
        assert!(h.state.dialogs.views.is_empty(), "the notice goes with the box");

        let mut h = run_box("true");
        let first = silent(&mut h, "first", RunLine::Command);
        tap(&mut h, KEY_ENTER);
        let _second = silent(&mut h, "second", RunLine::Command);
        tap(&mut h, KEY_ENTER);
        drop(first);
        h.run_for(50);
        assert_eq!(crate::spawn::recorded(), Vec::<String>::new(), "of the line before");
        tap(&mut h, KEY_ENTER);
        h.until("the line in the field is checked", |s| s.dialogs.checking.is_empty());
        assert_eq!(crate::spawn::recorded(), ["true"]);

        let mut h = run_box("true");
        h.state.deactivate_dialogs();
        let answer = silent(&mut h, "gone", RunLine::Missing("gone".into()));
        assert!(!h.state.dialog_has_keyboard(), "the notice, over the window I went on in");
        drop(answer);
        h.until("the refusal", |s| s.dialogs.checking.is_empty());
        assert_eq!(h.state.dialogs.views.len(), 2);
        assert!(!h.state.dialog_has_keyboard(), "the refusal");
    }

    #[test]
    fn a_name_typed_from_habit_runs_its_reprise_program() {
        let mut h = run_box("mspaint");
        tap(&mut h, KEY_ENTER);
        h.until("the line is checked", |s| s.dialogs.checking.is_empty());
        assert_eq!(crate::spawn::recorded(), ["reprise-paint"]);
        assert!(h.state.dialogs.views.is_empty());
    }

    #[test]
    fn a_habit_name_beats_a_program_of_that_name_on_path() {
        let line = |cmd: &str, missing| {
            let word = cmd.split_whitespace().next().unwrap().to_string();
            program_line(cmd, word, missing, "foot", None)
        };
        let habit = |l: &str| RunLine::Instead(l.into());
        assert_eq!(line("Notepad", false), habit("reprise-notepad"));
        assert_eq!(line("notepad", true), habit("reprise-notepad"));
        assert_eq!(line("notepad /tmp/a.txt", false), habit("reprise-notepad /tmp/a.txt"));
        assert_eq!(line("CMD.exe -e top", true), habit("foot -e top"));
        assert_eq!(line("firefox", false), RunLine::Command);
        assert_eq!(line("fooberx", true), RunLine::Missing("fooberx".into()));
    }

    #[test]
    fn a_start_menu_name_runs_after_habits_and_path_and_before_cannot_find() {
        let paint = crate::harness::app("other-paint.desktop", "Paint", "other-paint");
        let line = |cmd: &str, missing| {
            let word = cmd.split_whitespace().next().unwrap().to_string();
            program_line(cmd, word, missing, "foot", Some(paint.clone()))
        };
        let named = RunLine::Named(Box::new(paint.clone()));
        assert_eq!(line("mspaint", true), RunLine::Instead("reprise-paint".into()));
        assert_eq!(line("paint", false), RunLine::Command, "a program on PATH");
        assert_eq!(line("paint", true), named);
        assert_eq!(line("Paint Shop", false), named, "a longer name before its first word on PATH");
        let kens = reprisefs::apps::AppEntry { name: "Ken's Paint".into(), ..paint.clone() };
        assert_eq!(
            shell_line("Ken's Paint", "foot", Some(kens.clone())),
            RunLine::Named(Box::new(kens))
        );
        let notepad = reprisefs::apps::AppEntry { name: "notepad \"x\"".into(), ..paint.clone() };
        assert_eq!(
            shell_line("notepad \"x\"", "foot", Some(notepad)),
            RunLine::Instead("reprise-notepad \"x\"".into())
        );
    }

    #[test]
    fn a_start_menu_name_typed_in_run_starts_its_entry() {
        let mut h = run_box("Reprise Test  thing");
        h.state.app_index = vec![crate::harness::app(
            "reprise-test-thing.desktop",
            "Reprise Test Thing",
            "reprise-test-thing-program",
        )];
        tap(&mut h, KEY_ENTER);
        h.until("the line is checked", |s| s.dialogs.checking.is_empty());
        assert_eq!(crate::spawn::recorded(), ["reprise-test-thing-program"]);
        assert!(h.state.dialogs.views.is_empty());
    }

    #[test]
    fn a_run_line_of_a_bus_entry_no_instance_takes_starts_once_as_the_entry() {
        let mut h = run_box("true");
        h.state.app_index = vec![bus_editor()];
        tap(&mut h, KEY_ENTER);
        h.until("the start", |_| !crate::spawn::recorded().is_empty());
        h.until("the line is checked", |s| s.dialogs.checking.is_empty());
        assert_eq!(
            crate::spawn::recorded(),
            ["true"],
            "the entry's argv by Exec, not a shell line, and once"
        );
    }

    #[test]
    fn a_run_line_of_a_bus_entry_with_a_file_runs_through_the_shell() {
        let mut h = run_box("true /tmp/a.txt");
        h.state.app_index = vec![bus_editor()];
        tap(&mut h, KEY_ENTER);
        h.until("the start", |_| !crate::spawn::recorded().is_empty());
        h.until("the line is checked", |s| s.dialogs.checking.is_empty());
        assert_eq!(
            crate::spawn::recorded(),
            ["org.example.Editor"],
            "the shell line, named by its app scope, not the entry's argv by Exec"
        );
    }

    /// A `DBusActivatable=true` entry running `true`, whose instance never runs in a test.
    fn bus_editor() -> reprisefs::apps::AppEntry {
        reprisefs::apps::AppEntry {
            dbus_activatable: true,
            ..crate::harness::app("org.example.Editor.desktop", "Test Editor", "true %U")
        }
    }

    #[test]
    fn a_habit_name_before_shell_syntax_runs_its_reprise_program() {
        assert_eq!(
            shell_line("notepad \"my notes.txt\"", "foot", None),
            RunLine::Instead("reprise-notepad \"my notes.txt\"".into())
        );
        assert_eq!(shell_line("notepad;true", "foot", None), RunLine::Command);
        assert_eq!(shell_line("echo \"notepad\"", "foot", None), RunLine::Command);
    }

    #[test]
    fn a_line_checked_after_run_closed_runs_nothing() {
        const ESCAPE: u32 = 1;
        let mut h = run_box("true");
        tap(&mut h, KEY_ENTER);
        tap(&mut h, ESCAPE);
        assert!(h.state.dialogs.views.is_empty());
        h.until("the line is checked", |s| s.dialogs.checking.is_empty());
        assert_eq!(crate::spawn::recorded(), Vec::<String>::new());
    }

    #[test]
    fn a_run_line_records_a_document_but_not_a_program() {
        let dir = crate::harness::scratch_dir("run-line");
        let (doc, prog) = (dir.join("notes.txt"), dir.join("backup.sh"));
        std::fs::write(&doc, "").unwrap();
        std::fs::write(&prog, "").unwrap();
        std::fs::set_permissions(&doc, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        let meta = |p: &std::path::Path| std::fs::metadata(p).unwrap();
        assert!(names_a_document(&meta(&doc), None, false), "a 0644 file is recorded");
        assert!(!names_a_document(&meta(&prog), None, false), "a 0755 file is not");
        let py = dir.file("x.py", "");
        std::fs::set_permissions(&py, std::fs::Permissions::from_mode(0o755)).unwrap();
        let fixed = reprisefs::props::Mount::of(&py).fixed_modes;
        assert!(
            !names_a_document(&meta(&py), Some("text/x-python"), fixed),
            "nor a 0755 x.py where modes are kept"
        );
        assert!(
            !names_a_document(&meta(&prog), Some("application/x-shellscript"), true),
            "nor a 0755 script where modes are fixed"
        );
        std::fs::set_permissions(&doc, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(
            names_a_document(&meta(&doc), Some("text/plain"), true),
            "a 0777 document where modes are fixed, as on vfat, is recorded"
        );
        assert!(!names_a_document(&meta(&dir), Some("text/plain"), true), "a folder is not");
    }

    #[test]
    fn a_run_line_below_an_archive_opens_in_explorer_unlisted() {
        let dir = crate::harness::scratch_dir("run-zip");
        // Not a zip at all: nothing reads it, Explorer's check does.
        let zip = dir.file("pack.zip", "not read");
        let archives = [(zip.clone(), "application/zip".to_string())];
        let names = |rest: &str| names_a_compressed_folder(&zip.join(rest), &archives, &[]);
        assert!(names("docs"));
        assert!(names("docs/deeper/"));
        assert!(!names("docs/../.."), "no step climbs out");
        assert!(
            !names_a_compressed_folder(&zip.join("docs"), &[], &[]),
            "a file whose name gives no archive type"
        );
        assert!(
            !names_a_compressed_folder(&dir.join("nope/docs"), &archives, &[]),
            "the nearest step there is a folder"
        );
    }

    /// `b` mints a token on no input from `t`'s surface.
    fn drop_token(h: &mut Harness, b: &mut TestClient, t: Toplevel) -> String {
        b.token_on(0, t);
        h.roundtrip(b);
        b.side.tokens.last().expect("a token").clone()
    }

    fn type_into(h: &mut Harness, c: &mut TestClient) {
        h.tap_key(KEY_A);
        h.roundtrip(c);
        assert!(c.side.keys.ends_with(&[(KEY_A, true), (KEY_A, false)]));
    }

    /// Whether `b` raising `t` with `token` focuses it.
    fn raised(h: &mut Harness, b: &mut TestClient, token: &str, t: Toplevel) -> bool {
        b.activate(token, t);
        h.roundtrip(b);
        h.state.focused == Some(t.id)
    }

    /// A click in the middle of the focused window, the drag's source.
    fn click_source(h: &mut Harness, a: &mut TestClient) {
        let w = (h.state.focused).and_then(|id| h.state.win(id)).expect("the source");
        let c = w.geom.client;
        let (x, y) = (w.x + c.x + c.width / 2, w.y + c.y + c.height / 2);
        h.click(f64::from(x), f64::from(y));
        h.roundtrip(a);
    }

    #[test]
    fn a_drop_targets_token_raises_its_window_only_for_a_taken_drop_before_input_elsewhere() {
        use crate::harness::{drop_from_a_onto_b, drop_from_a_onto_b_declined};
        let (mut h, _a, mut b, target) = drop_from_a_onto_b();
        let token = drop_token(&mut h, &mut b, target);
        assert!(raised(&mut h, &mut b, &token, target), "right after the drop");

        let (mut h, mut a, mut b, target) = drop_from_a_onto_b();
        type_into(&mut h, &mut a);
        let token = drop_token(&mut h, &mut b, target);
        assert!(!raised(&mut h, &mut b, &token, target), "minted after a key into the source");

        let (mut h, mut a, mut b, target) = drop_from_a_onto_b();
        let token = drop_token(&mut h, &mut b, target);
        type_into(&mut h, &mut a);
        assert!(
            !raised(&mut h, &mut b, &token, target),
            "minted at the drop, used after a key into the source"
        );

        let (mut h, _a, mut b, target) = drop_from_a_onto_b();
        let source = h.state.focused.expect("the source");
        let first = drop_token(&mut h, &mut b, target);
        for (rises, what) in [(true, "without a token of the drop"), (false, "a second time")] {
            h.state.focus_window(source);
            let token = drop_token(&mut h, &mut b, target);
            assert_eq!(raised(&mut h, &mut b, &token, target), rises, "{what}");
        }
        assert!(raised(&mut h, &mut b, &first, target), "by the drop's token");

        let (mut h, _a, mut b, target) = drop_from_a_onto_b();
        h.state.last_press.age_drop(PICK_GRACE);
        h.state.drop_handover.as_mut().expect("a drop").at -= crate::mapfocus::LAUNCH_GRACE;
        let token = drop_token(&mut h, &mut b, target);
        assert!(!raised(&mut h, &mut b, &token, target), "past both graces");

        let (mut h, _a, mut b, target) = crate::harness::drop_from_a_onto_b_taking(false);
        let token = drop_token(&mut h, &mut b, target);
        assert!(!raised(&mut h, &mut b, &token, target), "a drop the target never answered");

        let (mut h, _a, mut b, target) = drop_from_a_onto_b_declined();
        let token = drop_token(&mut h, &mut b, target);
        assert!(!raised(&mut h, &mut b, &token, target), "a drop the target declined");
    }

    #[test]
    fn a_new_window_asked_up_with_a_drop_token_maps_behind_after_a_key_into_the_source() {
        let (mut h, mut a, mut b, target) = crate::harness::drop_from_a_onto_b();
        let source = h.state.focused;
        let token = drop_token(&mut h, &mut b, target);
        let new = h.open_toplevel(&mut b, "target.new", |_| {});
        b.activate(&token, new);
        h.roundtrip(&mut b);
        type_into(&mut h, &mut a);
        h.resize_self(&mut b, new, 300, 200);
        assert_eq!(h.state.focused, source);
    }

    #[test]
    fn another_programs_first_map_on_a_drop_token_maps_behind_after_a_click_into_the_source() {
        for click in [false, true] {
            let (mut h, mut a, mut b, target) = crate::harness::drop_from_a_onto_b();
            let source = h.state.focused;
            let token = drop_token(&mut h, &mut b, target);
            let mut launched = h.connect_as(i32::MAX - 721);
            let new = h.open_toplevel(&mut launched, "launched.app", |_| {});
            launched.activate(&token, new);
            h.roundtrip(&mut launched);
            if click {
                click_source(&mut h, &mut a);
                assert_eq!(h.state.focused, source);
            }
            h.resize_self(&mut launched, new, 300, 200);
            let expected = if click { source } else { Some(new.id) };
            assert_eq!(h.state.focused, expected, "after a click: {click}");
        }
    }
}
