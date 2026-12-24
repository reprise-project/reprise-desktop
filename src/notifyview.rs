//! Desktop notifications: a tray balloon or a stack of sheets, the rest queued, and the history
//! popup. One stays open while shown, queued or in the history, so its actions still run there.

mod access;
mod clock;
mod layout;
pub(crate) mod motion;
mod paint;
mod pointer;
mod reply;
mod stack;
mod warm;

#[cfg(test)]
mod tests;

pub use access::access;
pub use pointer::{cancel_press, drag, hover, press, release};
pub use reply::{
    blink, blur, follow_keyboard, key, paste, reply_edit, reply_focused, reply_serial, take_pick,
};
pub use stack::{output_removed, reposition};

use reprisekit::controls::notifysheet::{SheetGlass, SheetOpening, has_sheets};
use reprisekit::controls::tooltip::{NotifyHit, ReplyField};
use reprisekit::style::SheetShape;
use reprisekit::taskbar::Edge;
use reprisekit::tr;
use reprisescene::{BufferId, TreeId};
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::time::{Duration, Instant};

use crate::compositor::{SceneOwner, State};
use crate::glass::{Backdrop, Pane};
use crate::notifylog::{Log, Suppress, shows_balloon};
use crate::raster::{Canvas, Rect, Target};
use crate::startmenu::MenuItem;
use crate::theme::Color;
use crate::tray::notify::{DEFAULT_ACTION, INLINE_REPLY, Picture, Urgency};
use crate::tray::{Notification, TrayCommand};

pub use clock::input;
use clock::{Clock, reply_idle_ms, restart};
use layout::{Drawn, Painted, sheet_tint};
use motion::{Motion, destroy, drop_leaving, leave};
pub(crate) use paint::icons_landed;
use paint::paint;
use reply::start_reply;
use stack::{
    Arrivals, Item, close_dropped, display_next, enqueue, fold, foldable, in_burst, slot_of,
    take_all,
};

/// How long a balloon stays up, ms. A request of 0 ("never") is held to `MAX_MS`, a time the sender
/// names to `ASKED_MAX_MS`; a critical one that names none stays until dealt with.
const DEFAULT_MS: i32 = 7000;
const MIN_MS: i32 = 3000;
const MAX_MS: i32 = 20000;
const ASKED_MAX_MS: i32 = 30000;
/// How long an untimed critical balloon holds its slot before it steps aside for the queue
/// ([`stack::step_aside`]).
const CRITICAL_YIELD_MS: i32 = MAX_MS;

/// An open reply row untouched this long collapses, so the queue behind it moves.
const REPLY_IDLE: Duration = Duration::from_secs(120);

/// How often a sheet's app line ("2 min ago") is redrawn.
const AGE_TICK: Duration = Duration::from_secs(60);

/// Logical px.
const TINT_PX: i32 = 48;

/// For a notification without an icon of its own: the first of these that draws.
const INFO_ICONS: [&str; 2] = ["dialog-information", "help-about"];
/// Reprise's own warning sign when the theme has neither.
const WARNING_ICONS: [&str; 2] = ["dialog-warning", "dialog-error"];

pub(crate) fn stock_icon(
    icons: &mut crate::icontheme::IconCache,
    urgency: Urgency,
    px: i32,
) -> Option<Canvas> {
    let critical = urgency == Urgency::Critical;
    let names = if critical { WARNING_ICONS } else { INFO_ICONS };
    crate::icon::unread_first(icons, names, px)
        .map(std::sync::Arc::unwrap_or_clone)
        .or_else(|| critical.then(|| reprisekit::art::standin::draw(&names, px, 1)))
}

/// freedesktop `NotificationClosed` reason codes.
pub const REASON_EXPIRED: u32 = 1;
pub const REASON_DISMISSED: u32 = 2;
pub const REASON_CLOSED: u32 = 3;
pub const REASON_UNDEFINED: u32 = 4;

/// Balloons waiting behind the ones shown; each holds the screen at least `MIN_MS`, so a flood must
/// not park for hours.
const MAX_QUEUED: usize = 8;

/// How many balloons one program raises within `BURST_WINDOW` before the next folds them into one
/// "N new from App" balloon.
const BURST_AFTER: usize = 3;
const BURST_WINDOW: Duration = Duration::from_secs(10);
const BURST_LINES: usize = 3;
/// So one long title leaves room for the others.
const BURST_LINE_CHARS: usize = 63;

struct Balloon {
    item: Item,
    /// The canvas's top-left for a balloon, the footprint's for a sheet; logical.
    at: (i32, i32),
    /// What it last drew for, at the scale it opened at: [`State::target_keeping`].
    target: Target,
    tree: TreeId,
    glass_tree: TreeId,
    backdrop: Option<Backdrop>,
    buffer: BufferId,
    shown_at: Instant,
    /// Kept through a replace: a critical one steps aside by it.
    up_since: Instant,
    clock: Clock,
    motion: Motion,
    /// As last painted; hits and the "..." menu read it.
    drawn: Option<Drawn>,
    /// `motion.open` as last painted.
    open_drawn: f64,
    /// The glass under the sheet at rest, logical px from `glass_tree`.
    pane: Option<Pane>,
    held: Option<(NotifyHit, bool)>,
    hot: Option<NotifyHit>,
    reply: Option<ReplyField>,
    pointer_in: bool,
    /// So each balloon is a new node to a screen reader.
    serial: u64,
    /// `None` until read under a look with sheets.
    tint: Option<Option<Color>>,
    opening: SheetOpening,
    /// The glass bead a Droplet drips from while it arrives.
    bead: Option<Bead>,
    /// A result for an earlier job is dropped.
    warm_gen: u64,
    glass: SheetGlass,
    /// What the buffer shows; `None` redraws it on the next paint.
    painted: Option<Painted>,
}

/// `body` and `size` are logical, `body` from the canvas's top-left.
struct Bead {
    buffer: BufferId,
    body: Rect,
    size: (i32, i32),
}

impl Balloon {
    /// Where the pointer finds it at `now`: `at` moved by the slide still running, logical.
    fn hit_at(&self, now: Instant) -> (i32, i32) {
        (
            self.at.0,
            self.at.1 + self.motion.offset(now).round() as i32,
        )
    }
}

/// The "+N more" chip past a full stack of sheets.
struct Chip {
    tree: TreeId,
    buffer: BufferId,
    /// Logical.
    at: (i32, i32),
    size: (i32, i32),
    more: usize,
    hot: bool,
}

#[derive(Default)]
pub struct NotifyView {
    /// Newest first, nearest the tray.
    stack: Vec<Balloon>,
    leaving: Vec<Balloon>,
    chip: Option<Chip>,
    queue: VecDeque<Item>,
    /// Critical notes that stepped aside for the queue, oldest first.
    parked: Vec<Notification>,
    recent: Arrivals,
    /// Text typed into reply rows that collapsed idle, by notification id; Reply brings it back.
    drafts: Vec<(u32, ReplyField)>,
    /// The actions of the compositor's own notices by id and key, while the history holds them.
    own_actions: Vec<(u32, String, OwnAction)>,
    /// The id the last own notice took; 0 before the first.
    own_last: u32,
    /// The id the last own notice that keeps its entry counted down to; 0 before the first.
    own_counted: u32,
    /// The latest balloon of each kind that keeps its entries, which the next one replaces.
    own_shown: Vec<(Own, u32)>,
    timer: Option<RegistrationToken>,
    /// The user's last input while a balloon with buttons showed ([`clock::input`]).
    last_input: Option<Instant>,
    input_timer: Option<RegistrationToken>,
    age_timer: Option<RegistrationToken>,
    /// While `[notifications] quiet_hours` is set.
    minute_timer: Option<RegistrationToken>,
    dnd_timer: Option<RegistrationToken>,
    /// The bar edge the stack was last placed by.
    edge: Option<Edge>,
    /// Where the stack was last placed; its sheets and chip draw only inside it.
    output: Option<Output>,
    /// Outputs the stack left that still show it until their next frame.
    left: Vec<Output>,
    /// As of the pointer's last move, press or paint, so a sheet sliding into a closed one's slot
    /// keeps the stack held.
    pointer_on: bool,
    warm_queued: bool,
    /// Started by the first warm job.
    warmer: Option<std::sync::mpsc::Sender<warm::WarmSend>>,
    warm_source: Option<RegistrationToken>,
    /// Past [`warm::WARM_SPAWNS`] every opening paints in frame.
    warm_spawns: u32,
    pub log: Log,
    pub center: Option<crate::notifycenter::CenterView>,
    pub center_wheel: reprisekit::pointer::WheelCarry,
    shown: u64,
    /// The automatic conditions only, as last checked: `manual` stays false.
    pub quiet: Suppress,
    /// Open [`hold`] scopes, and the paint and history refresh owed when the outermost ends.
    held: u32,
    owed_paint: bool,
    owed_center: bool,
    /// Whether the last paint lit the reply field for typing ([`reply::reply_takes_typing`]).
    reply_keyed: bool,
    #[cfg(test)]
    paints: usize,
}

fn visible_cap(sheets: bool) -> usize {
    if sheets { 3 } else { 1 }
}

fn sheets(state: &State) -> bool {
    has_sheets(&state.config.theme)
}

fn cap(state: &State) -> usize {
    visible_cap(sheets(state))
}

fn droplets(state: &State) -> bool {
    sheets(state) && state.config.glass.notification.shape() == SheetShape::Droplet
}

/// Left out of the glass.
fn balloon_tree(state: &mut State) -> TreeId {
    let tree = state.scene.tree_create(state.layers.balloons);
    crate::glass::leave_out(&mut state.scene, tree);
    state.scene.set_data(tree, Some(SceneOwner::Notification));
    tree
}

pub fn without_balloons<T>(state: &mut State, f: impl FnOnce(&mut State) -> T) -> T {
    let layer = state.layers.balloons;
    state.scene.set_enabled(layer, false);
    let out = f(state);
    state.scene.set_enabled(layer, true);
    out
}

/// At most one has it.
fn replying(v: &NotifyView) -> Option<usize> {
    v.stack.iter().position(|b| b.reply.is_some())
}

fn index_of(v: &NotifyView, serial: u64) -> Option<usize> {
    v.stack.iter().position(|b| b.serial == serial)
}

fn hovered(v: &NotifyView) -> bool {
    v.pointer_on && !v.stack.is_empty()
}

pub fn balloon_up(state: &State) -> bool {
    !state.notify.stack.is_empty()
}

#[cfg(test)]
pub fn balloon_origins(state: &State) -> Vec<(i32, i32)> {
    state.notify.stack.iter().map(|b| b.at).collect()
}

/// Seconds since the epoch.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// On any screen, with or without the keyboard.
fn held_by_fullscreen(state: &State) -> bool {
    state.config.notifications.auto_dnd
        && (state.windows.iter()).any(|w| w.fullscreen && state.shown_here(w.id))
}

/// Returns whether the hold started or ended.
pub fn fullscreen_changed(state: &mut State) -> bool {
    let changed = held_by_fullscreen(state) != state.notify.quiet.fullscreen;
    if changed {
        suppress_changed(state);
    }
    changed
}

/// A screen shared only with the remote desktop server does not count.
fn suppress(state: &State) -> Suppress {
    let tm = reprisefs::locale::localtime(now());
    let minute = (tm.tm_hour * 60 + tm.tm_min) as u32;
    let auto = state.config.notifications.auto_dnd;
    Suppress {
        fullscreen: held_by_fullscreen(state),
        sharing: auto
            && state.privacy.sharing_shown()
            && crate::captureborder::holds_balloons(state),
        scheduled: state.config.notifications.quiet_at(minute),
        manual: state.notify.log.dnd,
    }
}

/// While the automatic Do Not Disturb is on, the queue and the balloons on screen join the hold
/// (critical ones and those passing it stay); once nothing holds them, they show.
pub fn suppress_changed(state: &mut State) {
    let mut s = suppress(state);
    let manual = std::mem::take(&mut s.manual);
    if s != state.notify.quiet {
        state.notify.quiet = s;
        state.redraw_taskbars();
    }
    if s.automatic() {
        let queued = stack::hold_queued(state);
        if stack::hold_shown(state, s) {
            display_next(state);
        } else if queued {
            paint(state);
        }
    }
    let idle = !manual
        && !s.automatic()
        && !crate::notifycenter::is_open(state)
        && state.focused_modal().is_none();
    if !idle {
        return;
    }
    if state.notify.log.held.is_empty() {
        // The queue a modal dialog kept back.
        if !state.notify.queue.is_empty() {
            display_next(state);
        }
        return;
    }
    for n in state.notify.log.release() {
        enqueue(&mut state.notify.queue, Item::Note(n));
    }
    display_next(state);
    changed(state);
}

/// Runs at startup and on each config reload.
pub fn config_changed(state: &mut State) {
    use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
    let want = state.config.notifications.quiet_hours.is_some();
    match (want, state.notify.minute_timer.is_some()) {
        (true, false) => {
            let to_next_minute = || Duration::from_secs((60 - now().rem_euclid(60)).max(1) as u64);
            let timer = state.handle.insert_source(
                Timer::from_duration(to_next_minute()),
                move |_, _, state| {
                    suppress_changed(state);
                    TimeoutAction::ToDuration(to_next_minute())
                },
            );
            match timer {
                Ok(t) => state.notify.minute_timer = Some(t),
                Err(e) => log::warn!("notifications: no minute timer: {}", e.error),
            }
        }
        (false, true) => {
            if let Some(t) = state.notify.minute_timer.take() {
                state.handle.remove(t);
            }
        }
        _ => {}
    }
    suppress_changed(state);
}

/// A balloon the automatic Do Not Disturb holds back waits until it ends, as does one arriving
/// while a modal dialog has the focus, unless it is critical or transient. A replace swaps in
/// place, over a modal dialog too.
pub fn show(state: &mut State, n: Notification) {
    let looking = crate::notifycenter::is_open(state);
    if !n.transient {
        let sizes = crate::notifycenter::icon_sizes(state);
        for id in state.notify.log.record(&n, now(), looking, &sizes) {
            drop_balloon(state, id);
            crate::tray::notification_closed(state, id, REASON_EXPIRED);
        }
    }
    let s = suppress(state);
    let allowed = state.config.notifications.shows_balloons(&n.key);
    let shows = shows_balloon(&n, s, allowed);
    let on_screen = state.notify.stack.iter().any(|b| b.item.is(n.id));
    let waits = shows
        && n.urgency != Urgency::Critical
        && !n.transient
        && !on_screen
        && state.focused_modal().is_some();
    if looking || !shows || waits {
        drop_balloon(state, n.id);
        if !looking && (waits || s.holds(&n, allowed)) {
            state.notify.log.hold(n);
        } else if n.transient {
            crate::tray::notification_closed(state, n.id, REASON_EXPIRED);
        }
        changed(state);
        return;
    }
    state.notify.log.unhold(n.id);
    let shown: Vec<&Item> = state.notify.stack.iter().map(|b| &b.item).collect();
    if let Some(i) = slot_of(&shown, n.id) {
        replace(state, i, n);
        changed(state);
        return;
    }
    let queued = state.notify.queue.iter_mut().find(|q| q.is(n.id));
    if let Some(slot) = queued {
        *slot = Item::Note(n);
        changed(state);
        return;
    }
    if let Some(slot) = state.notify.parked.iter_mut().find(|p| p.id == n.id) {
        *slot = n;
        changed(state);
        return;
    }
    if in_burst(&state.notify, n.id) {
        changed(state);
        return;
    }
    if let Some(sound) = balloon_sound(&n, &state.config.notifications) {
        repriseaudio::sounds::play(sound.clone(), state.config.sounds.theme.clone());
    }
    if foldable(&n) {
        let v = &mut state.notify;
        let due = v.recent.arrived(&n.key, Instant::now());
        let open = v.queue.iter().any(|q| q.burst_of(&n.key))
            || v.stack.iter().any(|b| b.item.burst_of(&n.key));
        if due || open {
            fold(state, n);
            changed(state);
            return;
        }
    }
    let dropped = enqueue(&mut state.notify.queue, Item::Note(n));
    close_dropped(state, dropped);
    display_next(state);
    changed(state);
}

/// Its clock starts over, but not that of a critical one that stays untimed. A reply being typed
/// stays when `n` still offers one.
fn replace(state: &mut State, i: usize, n: Notification) {
    let ms = clock_ms(&n);
    let keeps_clock = stack::untimed(&state.notify.stack[i].item) && timeout_ms(&n).is_none();
    let scale = state.notify.stack[i].target.scale();
    let tint = sheet_tint(&state.config.theme, n.app_icon(), scale);
    let v = &mut state.notify;
    v.shown += 1;
    let serial = v.shown;
    let focused = renew(&mut v.stack[i], n, serial, tint);
    match focused {
        Some(_) => restart(v, i, reply_idle_ms()),
        None if keeps_clock => {}
        None => restart(v, i, ms),
    }
    if focused == Some(true) {
        state.restart_caret();
    }
    paint(state);
}

/// `b` shows `n` as new, on the same tree; returns its kept reply row's focus.
fn renew(
    b: &mut Balloon,
    n: Notification,
    serial: u64,
    tint: Option<Option<Color>>,
) -> Option<bool> {
    if n.reply.is_none() {
        b.reply = None;
    }
    b.item = Item::Note(n);
    b.tint = tint;
    b.shown_at = Instant::now();
    b.serial = serial;
    b.held = None;
    b.painted = None;
    b.reply.as_ref().map(|r| r.focused)
}

pub(crate) fn redraw_balloons(state: &mut State) {
    if !state.notify.stack.is_empty() {
        stack::forget_openings(&mut state.notify.stack);
        icons_landed(state);
    }
}

fn changed(state: &mut State) {
    state.redraw_taskbars();
    if state.notify.held > 0 {
        state.notify.owed_center = true;
    } else {
        crate::notifycenter::refresh(state);
    }
}

/// Holds the stack's paint, the bars' redraw and the history's refresh until the outermost scope
/// ends. Code inside reads the balloons as last painted.
pub fn hold<T>(state: &mut State, f: impl FnOnce(&mut State) -> T) -> T {
    state.hold_taskbars(|state| {
        state.notify.held += 1;
        let r = f(state);
        state.notify.held -= 1;
        if state.notify.held == 0 {
            if std::mem::take(&mut state.notify.owed_paint) {
                paint(state);
            }
            if std::mem::take(&mut state.notify.owed_center) {
                crate::notifycenter::refresh(state);
            }
        }
        r
    })
}

/// Own notices take ids from here to `u32::MAX`; the bus gives a client none of them. The top
/// [`OWN_FIXED`] are the replacing kinds' own, and the kept notices count down below them.
const OWN_FIRST: u32 = u32::MAX - 0xFFFF;
const OWN_FIXED: u32 = 16;

pub(crate) fn is_own(id: u32) -> bool {
    id >= OWN_FIRST
}

#[cfg(test)]
pub(crate) fn last_own(state: &State) -> u32 {
    state.notify.own_last
}

#[cfg(test)]
pub(crate) fn last_own_text(state: &State) -> Option<(String, String)> {
    let e = state.notify.log.get(last_own(state))?;
    Some((e.n.summary.clone(), e.n.body.clone()))
}

/// A new notice of a kind replaces the last, entry and balloon; a saved screenshot or recording
/// keeps an entry each, and only its balloon replaces the one before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    Config,
    /// The session itself: a restart after a crash, an expired password, X11 programs down.
    Session,
    Accessibility,
    Shortcuts,
    Colour,
    /// Screenshots still being written as the session ends.
    Saving,
    /// More icons on the desktop than fit.
    Desktop,
    Screenshot,
    Recording,
    /// The last session's programs were not opened.
    Restore,
}

impl Own {
    fn keeps_entries(self) -> bool {
        matches!(self, Own::Screenshot | Own::Recording)
    }

    fn fixed_id(self) -> u32 {
        u32::MAX - self as u32
    }

    /// Tells what just happened to the keyboard, so it shows over a full-screen window too.
    fn passes_auto_dnd(self) -> bool {
        matches!(self, Own::Shortcuts | Own::Accessibility)
    }
}

const OWN_APP: &str = "Reprise";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnAction {
    Run(Vec<OsString>),
    /// In its default program.
    Open(std::path::PathBuf),
    /// The programs of the last session the restore left out open.
    LastSession,
}

/// Up for the longest time a balloon stays.
pub fn notice(state: &mut State, kind: Own, summary: &str, body: &str) {
    notice_with_actions(state, kind, summary, body, Vec::new());
}

pub fn notice_with_image(state: &mut State, kind: Own, summary: &str, body: &str, image: Canvas) {
    show_own(
        state,
        kind,
        summary,
        body,
        Vec::new(),
        vec![image.into()].into(),
    );
}

/// `notice`, and a click on the balloon runs `argv`.
pub fn notice_opening(
    state: &mut State,
    kind: Own,
    summary: &str,
    body: &str,
    argv: Vec<OsString>,
) {
    let click = (
        DEFAULT_ACTION.to_string(),
        String::new(),
        OwnAction::Run(argv),
    );
    notice_with_actions(state, kind, summary, body, vec![click]);
}

/// `notice` with `actions` (key, button label, what it does); the `default` key's runs on a
/// click on the balloon.
pub fn notice_with_actions(
    state: &mut State,
    kind: Own,
    summary: &str,
    body: &str,
    actions: Vec<(String, String, OwnAction)>,
) {
    notice_with_picture(state, kind, summary, body, actions, Picture::default());
}

/// `picture` is as `tray::notify::canvas_sources` gives.
pub fn notice_with_picture(
    state: &mut State,
    kind: Own,
    summary: &str,
    body: &str,
    actions: Vec<(String, String, OwnAction)>,
    picture: Picture,
) {
    show_own(state, kind, summary, body, actions, picture);
}

/// For a kind that replaces its last notice.
pub fn withdraw(state: &mut State, kind: Own) {
    close(state, kind.fixed_id(), REASON_CLOSED);
}

/// A kind that keeps its entries takes the next counted id, and its last balloon comes down.
fn show_own(
    state: &mut State,
    kind: Own,
    summary: &str,
    body: &str,
    actions: Vec<(String, String, OwnAction)>,
    picture: Picture,
) {
    let id = if kind.keeps_entries() {
        let top = u32::MAX - OWN_FIXED;
        let id = match state.notify.own_counted {
            last if last > OWN_FIRST && last <= top => last - 1,
            _ => top,
        };
        state.notify.own_counted = id;
        let at = state.notify.own_shown.iter().position(|(k, _)| *k == kind);
        if let Some(i) = at {
            let (_, last) = state.notify.own_shown.remove(i);
            drop_balloon(state, last);
        }
        state.notify.own_shown.push((kind, id));
        id
    } else {
        kind.fixed_id()
    };
    let v = &mut state.notify;
    v.own_last = id;
    let log = &v.log;
    v.own_actions
        .retain(|(i, ..)| *i != id && log.get(*i).is_some());
    let mut buttons = Vec::new();
    for (key, label, act) in actions {
        buttons.push((key.clone(), label));
        v.own_actions.push((id, key, act));
    }
    let mut n = Notification::new(id, summary.to_string(), body.to_string());
    n.app = OWN_APP.to_string();
    n.key = OWN_APP.to_string();
    n.expire_timeout = 0;
    n.passes_auto_dnd = kind.passes_auto_dnd();
    n.actions = buttons;
    n.image = picture.sources;
    n.picture = picture.whole.map(std::sync::Arc::new);
    show(state, n);
}

/// `REASON_CLOSED`, the sender's own close, takes it out of the history too.
pub fn close(state: &mut State, id: u32, reason: u32) {
    let mut open = drop_balloon(state, id);
    let log = &mut state.notify.log;
    open |= if reason == REASON_CLOSED {
        log.remove(id)
    } else {
        log.close(id)
    };
    if open {
        crate::tray::notification_closed(state, id, reason);
    }
    changed(state);
}

/// The connection `sender` closes its resident notification `id` again after the user closed it:
/// the news no longer holds, so its row leaves the history too. A row of any other stays.
pub fn take_back(state: &mut State, id: u32, sender: &str) {
    let row = state.notify.log.get(id).map(|e| &e.n);
    if row.is_some_and(|n| n.resident && n.sender == sender) {
        close(state, id, REASON_CLOSED);
    }
}

/// For Delete on its row in the history.
pub fn forget(state: &mut State, id: u32) {
    let open = drop_balloon(state, id) | state.notify.log.remove(id);
    if open {
        crate::tray::notification_closed(state, id, REASON_DISMISSED);
    }
    changed(state);
}

/// Leaves the notification open; true when it had a balloon of its own.
fn drop_balloon(state: &mut State, id: u32) -> bool {
    let v = &mut state.notify;
    v.log.unhold(id);
    if let Some(i) = v.stack.iter().position(|b| b.item.is(id)) {
        let b = v.stack.remove(i);
        leave(state, b);
        display_next(state);
        return true;
    }
    if let Some(i) = v.stack.iter().position(|b| b.item.burst_has(id)) {
        let mut empty = false;
        if let Item::Burst(b) = &mut v.stack[i].item {
            b.ids.retain(|&i| i != id);
            empty = b.ids.is_empty();
        }
        if empty {
            let b = v.stack.remove(i);
            leave(state, b);
            display_next(state);
        } else {
            paint(state);
        }
        return false;
    }
    if let Some(i) = v.parked.iter().position(|n| n.id == id) {
        v.parked.remove(i);
        paint(state);
        return true;
    }
    let mut own = false;
    let before = v.queue.len();
    v.queue.retain_mut(|q| match q {
        Item::Note(n) => {
            own |= n.id == id;
            n.id != id
        }
        Item::Burst(b) => {
            b.ids.retain(|&i| i != id);
            !b.ids.is_empty()
        }
    });
    if v.queue.len() != before {
        paint(state);
    }
    own
}

/// `ActivationToken` goes out before `ActionInvoked`. The sender's next window may take focus, and
/// its program may raise a window it has without the token ([`crate::activation::Raises`]).
pub fn invoke(state: &mut State, id: u32, key: &str) {
    if key == INLINE_REPLY {
        start_reply(state, id);
        return;
    }
    let v = &state.notify;
    let on_screen = v
        .stack
        .iter()
        .filter_map(|b| b.item.note())
        .find(|n| n.id == id && n.has_action(key));
    let logged = v.log.get(id).filter(|e| e.can_invoke(key)).map(|e| &e.n);
    let Some(n) = on_screen.or(logged) else {
        return;
    };
    let (resident, pid) = (n.resident, n.pid);
    let app = match &n.app_id {
        Some(id) => state.desktop_id_of(id),
        None => state.desktop_id_of(&n.key),
    };
    if is_own(id) {
        let own = (state.notify.own_actions.iter()).find(|(i, k, _)| *i == id && k == key);
        match own.map(|(.., a)| a.clone()) {
            Some(OwnAction::Run(argv)) => state.spawn_argv_activated(&argv),
            Some(OwnAction::Open(path)) => {
                let how = reprisefs::program::Confirm::on_open(state.config.confirm_scripts);
                state.open_document(&path, None, how, true)
            }
            Some(OwnAction::LastSession) => crate::session::open_skipped(state),
            None => {}
        }
    } else {
        if let Some(pid) = pid {
            crate::mapfocus::grant(pid, state.turns.at_act());
        }
        state.grant_raise(app, pid);
        let key = key.to_string();
        let token = Some(state.new_activation_token());
        crate::tray::send(state, TrayCommand::ActionInvoked { id, key, token });
    }
    if resident {
        drop_balloon(state, id);
        changed(state);
    } else {
        close(state, id, REASON_DISMISSED);
    }
}

pub fn clear_history(state: &mut State) {
    let ids = state.notify.log.clear();
    dismiss_cleared(state, ids);
}

pub fn clear_app(state: &mut State, key: &str) {
    let ids = state.notify.log.clear_app(key);
    dismiss_cleared(state, ids);
}

/// For programs the app index named after their notifications came: (key, name).
pub fn rename(state: &mut State, names: &[(String, String)]) {
    let v = &mut state.notify;
    for (key, app) in names {
        let notes = (v.log.entries.iter_mut().map(|e| &mut e.n)).chain(v.log.held.iter_mut());
        for n in notes.filter(|n| n.key == *key) {
            n.app = app.clone();
        }
        for b in v.stack.iter_mut().chain(v.leaving.iter_mut()) {
            if b.item.rename(key, app) {
                b.painted = None;
            }
        }
        for item in &mut v.queue {
            item.rename(key, app);
        }
        for n in v.parked.iter_mut().filter(|n| n.key == *key) {
            n.app = app.clone();
        }
    }
    paint(state);
    changed(state);
}

/// `ids` just left the history: their balloons go and those still open are dismissed.
fn dismiss_cleared(state: &mut State, ids: Vec<u32>) {
    for id in ids {
        drop_balloon(state, id);
        crate::tray::notification_closed(state, id, REASON_DISMISSED);
    }
    drop_leaving(state);
    changed(state);
}

/// On for good, or off.
pub fn set_dnd(state: &mut State, on: bool) {
    set_dnd_until(state, on, None);
}

/// `until` in seconds since the epoch, None for good. The balloons it takes down stay open in the
/// history.
pub fn set_dnd_until(state: &mut State, on: bool, until: Option<i64>) {
    state.notify.log.dnd = on;
    state.notify.log.dnd_until = until.filter(|_| on);
    arm_dnd_timer(state);
    if on {
        let v = &mut state.notify;
        v.log.held.clear();
        let manual = Suppress {
            manual: true,
            ..Suppress::default()
        };
        let held = |item: &Item| match item {
            Item::Burst(_) => true,
            Item::Note(n) => !shows_balloon(n, manual, true) && !n.transient,
        };
        v.queue.retain(|q| !held(q));
        let (gone, kept): (Vec<Balloon>, Vec<Balloon>) = std::mem::take(&mut v.stack)
            .into_iter()
            .partition(|b| held(&b.item));
        v.stack = kept;
        for b in gone {
            destroy(state, b);
        }
        drop_leaving(state);
        display_next(state);
    }
    match state.notify.log.dnd_until {
        Some(t) => log::info!("do not disturb on until {}", crate::taskbar::time_text(t)),
        None => log::info!("do not disturb {}", if on { "on" } else { "off" }),
    }
    changed(state);
}

/// Wakes at least each minute, so a clock change or a resume is caught.
fn arm_dnd_timer(state: &mut State) {
    use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
    if let Some(t) = state.notify.dnd_timer.take() {
        state.handle.remove(t);
    }
    let Some(until) = state.notify.log.dnd_until else {
        return;
    };
    let wait = |until: i64| Duration::from_secs((until - now()).clamp(0, 60) as u64);
    let timer =
        state
            .handle
            .insert_source(Timer::from_duration(wait(until)), move |_, _, state| {
                if now() < until {
                    return TimeoutAction::ToDuration(wait(until));
                }
                state.notify.dnd_timer = None;
                if state.notify.log.dnd_until == Some(until) {
                    set_dnd(state, false);
                }
                TimeoutAction::Drop
            });
    match timer {
        Ok(t) => state.notify.dnd_timer = Some(t),
        Err(e) => log::warn!("notifications: no do not disturb timer: {}", e.error),
    }
}

/// Every balloon and sheet comes down at once with the chip, no exit motion; returns their items.
fn take_down(state: &mut State) -> Vec<Item> {
    let v = &mut state.notify;
    let all = take_all(&mut v.stack, &mut v.leaving);
    let mut items = Vec::with_capacity(all.len());
    for b in all {
        items.push(b.item.clone());
        destroy(state, b);
    }
    paint(state);
    items
}

fn close_transient(state: &mut State, items: &[Item]) {
    for n in items.iter().filter_map(Item::note).filter(|n| n.transient) {
        crate::tray::notification_closed(state, n.id, REASON_EXPIRED);
    }
}

pub fn hide_balloons(state: &mut State) {
    state.notify.log.held.clear();
    let v = &mut state.notify;
    let mut gone: Vec<Item> = v.queue.drain(..).collect();
    gone.extend(v.parked.drain(..).map(Item::Note));
    gone.extend(take_down(state));
    close_transient(state, &gone);
}

pub fn sender_gone(state: &mut State, sender: &str) {
    state.notify.log.sender_gone(sender);
    crate::notifycenter::refresh(state);
}

fn balloon_sound<'a>(
    n: &'a Notification,
    cfg: &crate::config::NotificationsConfig,
) -> Option<&'a repriseaudio::sounds::Sound> {
    let on = cfg.sound && cfg.plays_sounds(&n.key);
    n.sound.as_ref().filter(|_| on && n.urgency != Urgency::Low)
}

/// An untimed critical one checks at this interval whether it steps aside.
fn clock_ms(n: &Notification) -> Option<i32> {
    Some(timeout_ms(n).unwrap_or(CRITICAL_YIELD_MS))
}

/// `None` for a critical notification asking for no time, which stays until dealt with.
fn timeout_ms(n: &Notification) -> Option<i32> {
    if n.urgency == Urgency::Critical {
        return (n.expire_timeout > 0).then(|| n.expire_timeout.max(MIN_MS));
    }
    Some(match n.expire_timeout {
        t if t < 0 => DEFAULT_MS,
        0 => MAX_MS,
        t => t.clamp(MIN_MS, ASKED_MAX_MS),
    })
}

fn button_labels(n: &Notification) -> Vec<Cow<'_, str>> {
    n.button_actions()
        .map(|(k, l)| action_label(k, l))
        .collect()
}

pub fn action_label<'a>(key: &'a str, label: &'a str) -> Cow<'a, str> {
    match (label.is_empty(), key) {
        (false, _) => label.into(),
        (true, DEFAULT_ACTION) => tr!("notify-action-open").into(),
        (true, INLINE_REPLY) => tr!("notify-action-reply").into(),
        (true, _) => key.into(),
    }
}

pub fn action_items(actions: &[(String, String)]) -> Vec<MenuItem> {
    (actions.iter())
        .map(|(k, l)| MenuItem::entry(action_label(k, l).into_owned()))
        .collect()
}
