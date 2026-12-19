//! The queue, the stack of shown balloons and bursts folding one program's notifications.

use reprisekit::controls::notifysheet::{SheetGlass, SheetOpening, has_sheets};
use reprisekit::icon::IconSource;
use reprisekit::style::SheetShape;
use reprisekit::tr;
use reprisekit::trayart::TrayArt;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use crate::compositor::State;
use crate::notifylog::Suppress;
use crate::raster::Canvas;
use crate::theme::Theme;
use crate::tray::notify::Urgency;
use crate::tray::{NoticeIcon, Notification};

use super::clock::{Clock, held, restart};
use super::layout::sheet_tint;
use super::motion::{Motion, destroy, drop_leaving, leave, restack};
use super::paint::paint;
use super::reply::collapse_idle;
use super::{
    BURST_AFTER, BURST_LINE_CHARS, BURST_LINES, BURST_WINDOW, Balloon, CRITICAL_YIELD_MS,
    DEFAULT_MS, MAX_QUEUED, NotifyView, REASON_EXPIRED, REASON_UNDEFINED, balloon_tree, cap,
    clock_ms, close_transient, droplets, hovered, is_own, replying, sheets, take_down, timeout_ms,
};

#[derive(Clone, Debug)]
pub(super) enum Item {
    Note(Notification),
    Burst(Burst),
}

#[derive(Clone, Debug, Default)]
pub(super) struct Burst {
    /// The program's [`Notification::key`]; `app` is its name.
    pub(super) key: String,
    pub(super) app: String,
    icon: Vec<IconSource>,
    icon_art: Option<TrayArt>,
    app_icon: Vec<IconSource>,
    app_art: Option<TrayArt>,
    /// Oldest first.
    pub(super) ids: Vec<u32>,
    /// The newest summaries, newest first.
    pub(super) lines: VecDeque<String>,
}

impl Burst {
    pub(super) fn new(key: &str, app: &str) -> Burst {
        Burst {
            key: key.to_string(),
            app: app.to_string(),
            ..Burst::default()
        }
    }

    pub(super) fn add(&mut self, n: &Notification) {
        if self.icon().is_empty() {
            let icon = n.balloon_icon();
            (self.icon, self.icon_art) = (icon.sent.to_vec(), icon.art);
        }
        if self.app_icon().is_empty() {
            (self.app_icon, self.app_art) = (n.app_icon.clone(), n.art);
        }
        self.ids.push(n.id);
        let line = if n.summary.is_empty() {
            n.body.lines().next().unwrap_or_default()
        } else {
            &n.summary
        };
        self.lines.push_front(reprisekit::elide::shorten(
            line.to_string(),
            BURST_LINE_CHARS,
        ));
        self.lines.truncate(BURST_LINES);
    }

    fn icon(&self) -> NoticeIcon<'_> {
        NoticeIcon {
            sent: &self.icon,
            art: self.icon_art,
        }
    }

    fn app_icon(&self) -> NoticeIcon<'_> {
        NoticeIcon {
            sent: &self.app_icon,
            art: self.app_art,
        }
    }

    pub(super) fn title(&self) -> String {
        tr!(
            "notify-burst-title",
            count = self.ids.len().to_string(),
            app = self.app.as_str()
        )
    }
}

impl Item {
    /// Calls program `key` `app`, as a notice and as a burst; whether it is that program's.
    pub(super) fn rename(&mut self, key: &str, app: &str) -> bool {
        let named = match self {
            Item::Note(n) if n.key == key => &mut n.app,
            Item::Burst(b) if b.key == key => &mut b.app,
            _ => return false,
        };
        *named = app.to_string();
        true
    }

    pub(super) fn note(&self) -> Option<&Notification> {
        match self {
            Item::Note(n) => Some(n),
            Item::Burst(_) => None,
        }
    }

    /// A burst's notes are never critical.
    pub(super) fn urgency(&self) -> Urgency {
        self.note().map_or(Urgency::Normal, |n| n.urgency)
    }

    pub(super) fn critical(&self) -> bool {
        self.urgency() == Urgency::Critical
    }

    /// Whether it stays shown and queued while the automatic Do Not Disturb is on.
    fn passes_auto_dnd(&self) -> bool {
        self.critical() || self.note().is_some_and(|n| n.passes_auto_dnd)
    }

    /// The program key of a critical note.
    fn critical_from(&self) -> Option<&str> {
        self.note()
            .filter(|n| n.urgency == Urgency::Critical)
            .map(|n| n.key.as_str())
    }

    pub(super) fn is(&self, id: u32) -> bool {
        self.note().is_some_and(|n| n.id == id)
    }

    pub(super) fn burst_has(&self, id: u32) -> bool {
        matches!(self, Item::Burst(b) if b.ids.contains(&id))
    }

    pub(super) fn burst_of(&self, key: &str) -> bool {
        matches!(self, Item::Burst(b) if b.key == key)
    }

    pub(super) fn icon(&self) -> NoticeIcon<'_> {
        match self {
            Item::Note(n) => n.balloon_icon(),
            Item::Burst(b) => b.icon(),
        }
    }

    pub(super) fn app_icon(&self) -> NoticeIcon<'_> {
        match self {
            Item::Note(n) => n.app_icon(),
            Item::Burst(b) => b.app_icon(),
        }
    }

    pub(super) fn has_app_icon(&self) -> bool {
        !self.app_icon().is_empty()
    }

    pub(super) fn image(&self) -> &[IconSource] {
        match self {
            Item::Note(n) => &n.image,
            Item::Burst(_) => &[],
        }
    }

    /// The picture a balloon shows under its text.
    pub(super) fn picture(&self) -> Option<&IconSource> {
        match self {
            Item::Note(n) => n.picture.as_deref(),
            Item::Burst(_) => None,
        }
    }

    /// Which buttons show their action's icon in place of the label.
    pub(super) fn button_icons(&self) -> Vec<bool> {
        match self {
            Item::Note(n) => n
                .button_actions()
                .map(|(k, _)| n.action_icons.contains_key(k))
                .collect(),
            Item::Burst(_) => Vec::new(),
        }
    }

    /// Each button's action icon at `px`, None for a button that keeps its label.
    pub(super) fn button_icon_canvases(&self, px: i32) -> Vec<Option<Canvas>> {
        match self {
            Item::Note(n) => n
                .button_actions()
                .map(|(k, _)| {
                    let sources = n.action_icons.get(k)?;
                    crate::tray::closest(sources, px)
                })
                .collect(),
            Item::Burst(_) => Vec::new(),
        }
    }
}

/// The queue's head while `len` shown and those taken stay under `cap`.
pub(super) fn fill(len: usize, cap: usize, queue: &mut VecDeque<Item>) -> Vec<Item> {
    let mut came = Vec::new();
    while len + came.len() < cap
        && let Some(item) = queue.pop_front()
    {
        came.push(item);
        lead(queue);
    }
    came
}

/// [`fill`] while a modal dialog has the focus: only critical notes, then transient ones, come up,
/// the rest staying queued in order.
pub(super) fn fill_over_modal(len: usize, cap: usize, queue: &mut VecDeque<Item>) -> Vec<Item> {
    let mut came = Vec::new();
    let transient = |q: &Item| q.note().is_some_and(|n| n.transient);
    while len + came.len() < cap
        && let Some(i) =
            (queue.iter().position(Item::critical)).or_else(|| queue.iter().position(transient))
    {
        came.extend(queue.remove(i));
        lead(queue);
    }
    came
}

pub(super) fn slot_of(items: &[&Item], id: u32) -> Option<usize> {
    items.iter().position(|i| i.is(id))
}

/// The stack notes from program `key` a new burst takes: all but a critical one and one with an
/// open reply (the bool).
pub(super) fn fold_from(items: &[(&Item, bool)], key: &str) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(_, (item, replying))| !replying && item.note().is_some_and(|n| folds(n, key)))
        .map(|(i, _)| i)
        .collect()
}

fn folds(n: &Notification, key: &str) -> bool {
    n.key == key && n.urgency != Urgency::Critical
}

pub(super) fn chip_count(queued: usize, cap: usize) -> Option<usize> {
    (queued > 0 && cap > 1).then_some(queued)
}

pub(super) fn take_all<T>(stack: &mut Vec<T>, leaving: &mut Vec<T>) -> Vec<T> {
    stack.drain(..).chain(leaving.drain(..)).collect()
}

pub(super) fn foldable(n: &Notification) -> bool {
    !n.key.is_empty() && !is_own(n.id) && n.urgency != Urgency::Critical
}

pub(super) fn in_burst(v: &NotifyView, id: u32) -> bool {
    v.stack.iter().any(|b| b.item.burst_has(id)) || v.queue.iter().any(|q| q.burst_has(id))
}

/// When each program raised its latest balloons, up to the `BURST_AFTER + 1` a burst needs, so
/// an arrival costs the same however many came before it.
#[derive(Debug, Default)]
pub(super) struct Arrivals {
    by_key: HashMap<String, VecDeque<Instant>>,
    /// `by_key` drops programs with none left in the window once it grows to this many.
    prune_at: usize,
}

impl Arrivals {
    /// Program `key` raised a balloon at `at`; true when that makes a burst.
    pub(super) fn arrived(&mut self, key: &str, at: Instant) -> bool {
        let fresh = |t: &Instant| at.duration_since(*t) <= BURST_WINDOW;
        if self.by_key.len() >= self.prune_at {
            self.by_key
                .retain(|_, times| times.back().is_some_and(fresh));
            self.prune_at = (self.by_key.len() * 2).max(16);
        }
        if !self.by_key.contains_key(key) {
            self.by_key.insert(key.to_string(), VecDeque::new());
        }
        let Some(times) = self.by_key.get_mut(key) else {
            return false;
        };
        while times.front().is_some_and(|t| !fresh(t)) {
            times.pop_front();
        }
        times.push_back(at);
        if times.len() > BURST_AFTER + 1 {
            times.pop_front();
        }
        times.len() > BURST_AFTER
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }

    #[cfg(test)]
    pub(super) fn programs(&self) -> usize {
        self.by_key.len()
    }
}

/// Fold `n` into its program's burst, shown or queued; else a new burst takes the program's notes
/// (but a reply being written), in the oldest shown one's slot or the first queued one's place.
pub(super) fn fold(state: &mut State, n: Notification) {
    let key = n.key.clone();
    let mut expired_ids = Vec::new();
    let mut dropped = Vec::new();
    if n.transient {
        expired_ids.push(n.id);
    }
    let v = &mut state.notify;
    if let Some(i) = v.stack.iter().position(|b| b.item.burst_of(&key)) {
        join_burst(&mut v.stack[i], &n, &state.config.theme);
        v.stack[i].painted = None;
        restart(v, i, Some(DEFAULT_MS));
        paint(state);
    } else if let Some(Item::Burst(b)) = v.queue.iter_mut().find(|q| q.burst_of(&key)) {
        b.add(&n);
    } else {
        let mut burst = Burst::new(&key, &n.app);
        let shown: Vec<(&Item, bool)> = v
            .stack
            .iter()
            .map(|b| (&b.item, b.reply.is_some()))
            .collect();
        let on_screen = fold_from(&shown, &key);
        for &i in on_screen.iter().rev() {
            if let Item::Note(a) = &v.stack[i].item {
                burst.add(a);
                if a.transient {
                    expired_ids.push(a.id);
                }
            }
        }
        let (taken, at) = take_queued(&mut v.queue, &key);
        for q in &taken {
            burst.add(q);
            if q.transient {
                expired_ids.push(q.id);
            }
        }
        burst.add(&n);
        if !on_screen.is_empty() {
            let b = new_balloon(state, Item::Burst(burst));
            for gone in fold_in(&mut state.notify.stack, &on_screen, b) {
                leave(state, gone);
            }
            crate::autohideview::poke(state);
        } else {
            let q = &mut state.notify.queue;
            q.insert(at.unwrap_or(q.len()), Item::Burst(burst));
            dropped = trim_queue(q);
        }
        display_next(state);
    }
    for id in expired_ids {
        crate::tray::notification_closed(state, id, REASON_EXPIRED);
    }
    close_dropped(state, dropped);
}

/// Takes the `taken` indices (ascending) out of `stack` and puts `burst` in the slot of the last.
pub(super) fn fold_in<T>(stack: &mut Vec<T>, taken: &[usize], burst: Option<T>) -> Vec<T> {
    let gone: Vec<T> = taken.iter().rev().map(|&i| stack.remove(i)).collect();
    if let (Some(b), Some(&oldest)) = (burst, taken.last()) {
        stack.insert(oldest + 1 - taken.len(), b);
    }
    gone
}

pub(super) fn take_queued(
    queue: &mut VecDeque<Item>,
    key: &str,
) -> (Vec<Notification>, Option<usize>) {
    let mut taken = Vec::new();
    let mut at = None;
    let mut i = 0;
    queue.retain(|q| {
        let mine = q.note().is_some_and(|n| folds(n, key));
        if mine {
            at.get_or_insert(i);
            if let Item::Note(n) = q {
                taken.push(n.clone());
            }
        } else {
            i += 1;
        }
        !mine
    });
    (taken, at)
}

/// Shows the queue's next items in every free slot, nearest the tray, then the parked critical
/// notes once nothing queued would come up; repaints the stack and chip.
pub(super) fn display_next(state: &mut State) {
    hold_queued(state);
    step_aside(state);
    let cap = cap(state);
    let modal = state.focused_modal().is_some();
    loop {
        let (len, queue) = (state.notify.stack.len(), &mut state.notify.queue);
        let came = match modal {
            true => fill_over_modal(len, cap, queue),
            false => fill(len, cap, queue),
        };
        if came.is_empty() {
            let v = &mut state.notify;
            if comes_up(&v.queue, modal) || v.parked.is_empty() || v.stack.len() >= cap {
                break;
            }
            let n = v.parked.remove(0);
            if let Some(b) = new_balloon(state, Item::Note(n)) {
                insert(state, 0, b);
            }
            continue;
        }
        for item in came {
            if let Some(b) = new_balloon(state, item) {
                insert(state, 0, b);
            }
        }
    }
    paint(state);
}

/// With a queued item waiting on a full stack of untimed critical balloons, the one up longest
/// (20 s at least, no reply open, the pointer off the stack) parks, still open; true if one did.
pub(super) fn step_aside(state: &mut State) -> bool {
    let (cap, modal) = (cap(state), state.focused_modal().is_some());
    let v = &mut state.notify;
    if hovered(v) || !comes_up(&v.queue, modal) {
        return false;
    }
    let shown: Vec<(&Item, Option<Instant>)> = (v.stack.iter())
        .map(|b| (&b.item, b.reply.is_none().then_some(b.up_since)))
        .collect();
    let Some(i) = yielder(&shown, cap, Instant::now()) else {
        return false;
    };
    let b = v.stack.remove(i);
    if let Item::Note(n) = &b.item {
        v.parked.push(n.clone());
    }
    leave(state, b);
    true
}

/// Which of `shown` (each with when it came up, `None` with a reply open) steps aside at `now`:
/// the one up longest past `CRITICAL_YIELD_MS`, when all `cap` slots hold untimed critical notes.
pub(super) fn yielder(
    shown: &[(&Item, Option<Instant>)],
    cap: usize,
    now: Instant,
) -> Option<usize> {
    if shown.len() < cap || !shown.iter().all(|(item, _)| untimed(item)) {
        return None;
    }
    let held = Duration::from_millis(CRITICAL_YIELD_MS as u64);
    (shown.iter().enumerate())
        .filter_map(|(i, (_, at))| {
            at.filter(|&at| now.duration_since(at) >= held)
                .map(|at| (i, at))
        })
        .min_by_key(|&(_, at)| at)
        .map(|(i, _)| i)
}

/// A critical note that stays until dealt with.
pub(super) fn untimed(item: &Item) -> bool {
    item.note().is_some_and(|n| timeout_ms(n).is_none())
}

/// Whether a queued item would come up: over a modal dialog only a critical or transient one.
fn comes_up(queue: &VecDeque<Item>, modal: bool) -> bool {
    let over_modal = |q: &Item| q.critical() || q.note().is_some_and(|n| n.transient);
    queue.iter().any(|q| !modal || over_modal(q))
}

/// While the automatic Do Not Disturb is on, the queue keeps only the items that pass it, as
/// [`super::show`] would have for them: a note it holds goes into the log's hold ahead of the held
/// ones, a transient one closes, and the rest (bursts too) stay in the history only. Returns
/// whether the queue changed.
pub(super) fn hold_queued(state: &mut State) -> bool {
    if state.notify.queue.iter().all(Item::passes_auto_dnd) {
        return false;
    }
    let s = super::suppress(state);
    if !s.automatic() {
        return false;
    }
    let (mut held, mut gone) = (Vec::new(), Vec::new());
    for item in std::mem::take(&mut state.notify.queue) {
        match item {
            _ if item.passes_auto_dnd() => state.notify.queue.push_back(item),
            Item::Note(n) if s.holds(&n, state.config.notifications.shows_balloons(&n.key)) => {
                held.push(n);
            }
            item => gone.push(item),
        }
    }
    state.notify.log.hold_before(held);
    close_transient(state, &gone);
    true
}

/// The automatic Do Not Disturb `s` started: the stack keeps only the items that pass it. A note
/// it holds comes down at once into the log's hold, ahead of the queue's, with the time it had
/// left (its typed reply kept as a draft); a transient one closes, and the rest (bursts too) stay
/// in the history only. Returns whether one came down.
pub(super) fn hold_shown(state: &mut State, s: Suppress) -> bool {
    let v = &mut state.notify;
    if v.stack.iter().all(|b| b.item.passes_auto_dnd()) {
        return false;
    }
    if replying(v).is_some_and(|i| !v.stack[i].item.passes_auto_dnd()) {
        collapse_idle(state);
    }
    let now = Instant::now();
    let (gone, kept): (Vec<Balloon>, Vec<Balloon>) = std::mem::take(&mut state.notify.stack)
        .into_iter()
        .partition(|b| !b.item.passes_auto_dnd());
    state.notify.stack = kept;
    let (mut held, mut closed) = (Vec::new(), Vec::new());
    for b in gone.into_iter().rev() {
        match &b.item {
            Item::Note(n) if s.holds(n, state.config.notifications.shows_balloons(&n.key)) => {
                let mut n = n.clone();
                if let Some(left) = b.clock.left(now) {
                    n.expire_timeout = (left.as_millis() as i32).max(1);
                }
                held.push(n);
            }
            item => closed.push(item.clone()),
        }
        destroy(state, b);
    }
    state.notify.log.hold_before(held);
    close_transient(state, &closed);
    true
}

/// Queues `item` last, where [`lead`] may move it up. Returns what [`trim_queue`] dropped.
pub(super) fn enqueue(queue: &mut VecDeque<Item>, item: Item) -> Vec<u32> {
    queue.push_back(item);
    lead(queue);
    trim_queue(queue)
}

/// Moves up each program's oldest queued critical note to lead the queue, ahead of the normal
/// notes and behind the critical ones already leading. A program's others wait in arrival order
/// until it leaves, so the leader is always its program's oldest.
fn lead(queue: &mut VecDeque<Item>) {
    loop {
        let run = jumped(queue);
        let leads = |key| queue.range(..run).any(|q| q.critical_from() == Some(key));
        let next =
            (run..queue.len()).find(|&i| queue[i].critical_from().is_some_and(|key| !leads(key)));
        let Some(item) = next.and_then(|i| queue.remove(i)) else {
            return;
        };
        queue.insert(run, item);
    }
}

/// How many critical notes lead the queue, one per program.
fn jumped(queue: &VecDeque<Item>) -> usize {
    let mut seen: Vec<&str> = Vec::new();
    for q in queue {
        match q.critical_from() {
            Some(key) if !seen.contains(&key) => seen.push(key),
            _ => break,
        }
    }
    seen.len()
}

/// Drops past `MAX_QUEUED`: the oldest critical note of a program with several queued (its
/// leader, as [`lead`] keeps each program's in arrival order), else the oldest normal one, else the
/// oldest. Returns the ids of the single balloons dropped; a burst's are in the history.
fn trim_queue(queue: &mut VecDeque<Item>) -> Vec<u32> {
    let mut dropped = Vec::new();
    while queue.len() > MAX_QUEUED {
        let from = |key| {
            queue
                .iter()
                .filter(|q| q.critical_from() == Some(key))
                .count()
        };
        let spare = queue
            .iter()
            .position(|q| q.critical_from().is_some_and(|key| from(key) > 1));
        let oldest = spare
            .or_else(|| queue.iter().position(|q| !q.critical()))
            .unwrap_or(0);
        if let Some(Item::Note(old)) = queue.remove(oldest) {
            dropped.push(old.id);
        }
        lead(queue);
    }
    dropped
}

/// The queue dropped `ids`: each one the history does not keep (a transient one) is closed.
pub(super) fn close_dropped(state: &mut State, ids: Vec<u32>) {
    for id in ids {
        if state.notify.log.get(id).is_none() {
            crate::tray::notification_closed(state, id, REASON_UNDEFINED);
        }
    }
}

/// A balloon for `item`, its clock started unless [`held`]; `None`
/// with no output to place it on, where a transient notification closes.
pub(super) fn new_balloon(state: &mut State, item: Item) -> Option<Balloon> {
    let Some(output) = state.first_output() else {
        // It stays open in the history unless it is transient.
        if let Some(n) = item.note().filter(|n| n.transient) {
            crate::tray::notification_closed(state, n.id, REASON_EXPIRED);
        }
        return None;
    };
    let target = state.target_at(Some(&output));
    let ms = match &item {
        Item::Note(n) => clock_ms(n),
        Item::Burst(_) => Some(DEFAULT_MS),
    };
    let now = Instant::now();
    let e = &state.config.effects;
    let motion = match (sheets(state), state.config.glass.notification.shape()) {
        (false, _) => Motion::settled_at(now),
        (true, SheetShape::Droplet) => Motion::drip(e, now),
        (true, SheetShape::Lozenge | SheetShape::Halo) => Motion::arrive(e, now),
    };
    let tint = sheet_tint(&state.config.theme, item.app_icon(), target.scale());
    let tree = balloon_tree(state);
    let glass_tree = state.scene.tree_create(tree);
    let buffer = state.scene.buffer_create(tree);
    state.notify.shown += 1;
    let mut b = Balloon {
        item,
        at: (0, 0),
        target,
        tree,
        glass_tree,
        backdrop: None,
        buffer,
        shown_at: now,
        up_since: now,
        clock: Clock::start(ms, now),
        motion,
        drawn: None,
        open_drawn: 0.0,
        pane: None,
        held: None,
        hot: None,
        reply: None,
        pointer_in: false,
        serial: state.notify.shown,
        tint,
        opening: SheetOpening::default(),
        bead: None,
        warm_gen: 0,
        glass: SheetGlass::default(),
        painted: None,
    };
    if held(&state.notify, &b, now) {
        b.clock.pause(now);
    }
    Some(b)
}

pub(super) fn insert(state: &mut State, at: usize, b: Balloon) {
    let v = &mut state.notify;
    v.stack.insert(at.min(v.stack.len()), b);
    restack(&mut state.scene, &v.stack, &v.leaving, Instant::now());
    crate::autohideview::poke(state);
}

/// More balloons than the look shows (after an interface switch): the newest go back to the
/// queue's head, the replying one kept.
fn trim(state: &mut State) {
    let cap = cap(state);
    for b in overflow(&mut state.notify.stack, cap, |b| b.reply.is_some()) {
        state.notify.queue.push_front(b.item.clone());
        destroy(state, b);
    }
}

/// Takes the newest of `stack` (newest first) until `cap` are left, sparing those `keep` holds;
/// newest first. The queue then stays newer than the stack, which `display_next` relies on.
pub(super) fn overflow<T>(stack: &mut Vec<T>, cap: usize, keep: impl Fn(&T) -> bool) -> Vec<T> {
    let mut gone = Vec::new();
    let mut i = 0;
    while stack.len() > cap && i < stack.len() {
        if keep(&stack[i]) {
            i += 1;
        } else {
            gone.push(stack.remove(i));
        }
    }
    gone
}

/// The bar, a balloon's size, the look or the outputs changed: the stack refills to the look's cap
/// at the tray's corner, or with no output left every balloon comes down.
pub fn reposition(state: &mut State) {
    if state.first_output().is_none() {
        let gone = take_down(state);
        close_transient(state, &gone);
        return;
    }
    trim(state);
    retint(&mut state.notify.stack, &state.config.theme);
    let (sheets, droplets) = (sheets(state), droplets(state));
    shed(&mut state.notify.stack, sheets, droplets);
    for b in &mut state.notify.stack {
        b.painted = None;
    }
    display_next(state);
}

/// Frees what the look no longer draws: a Droplet's opening layers once sheets are not Droplets,
/// and the kept glass once there are no sheets.
pub(super) fn shed(stack: &mut [Balloon], sheets: bool, droplets: bool) {
    for b in stack {
        if !droplets {
            b.opening = SheetOpening::default();
        }
        if !sheets {
            b.glass = SheetGlass::default();
        }
    }
}

/// Drops each Droplet's opening layers, painted in the old fonts, and the warm jobs out for them.
pub(super) fn forget_openings(stack: &mut [Balloon]) {
    for b in stack {
        b.opening.forget_layers();
        b.warm_gen += 1;
    }
}

/// An output went away: sheets still leaving go at once (`update_layout` has moved the stack).
pub fn output_removed(state: &mut State) {
    drop_leaving(state);
}

/// The look may have changed: a balloon shown under Classic or Blue takes its Glass tint. An icon
/// is decoded only for a balloon not yet tinted, as autohide repositions often.
pub(super) fn retint(stack: &mut [Balloon], theme: &Theme) {
    let sheets = has_sheets(theme);
    for b in stack {
        if !sheets || b.tint.is_none() {
            b.tint = sheet_tint(theme, b.item.app_icon(), b.target.scale());
        }
    }
}

/// Burst `b` takes `n`; its first app icon tints it.
pub(super) fn join_burst(b: &mut Balloon, n: &Notification, theme: &Theme) {
    if let Item::Burst(burst) = &mut b.item {
        if burst.app_icon().is_empty() {
            b.tint = sheet_tint(theme, n.app_icon(), b.target.scale());
        }
        burst.add(n);
    }
}
