//! The notification history popup the tray's bell opens: a "Do not disturb"
//! check box, the notifications grouped per program in a list, and a Clear All
//! button, on the look's flyout panel ([`crate::flyout`]). The host fills the
//! entries, says which it can still act on, and decides what a pick does.
//!
//! - **Panel**: 380 px wide, 8 px padding, a `WindowRaised` edge; inside
//!   a wider flyout border the panel grows by the difference each side. It
//!   narrows to a smaller work area and shows fewer rows in a shorter one.
//! - **Check box**: the look's box (13 px) centred in its 17 px row, its
//!   label the look's offset in from the box's left edge (18 px in
//!   Classic, 16 in Blue). The box, its label's offset and the fold arrows
//!   grow by the whole multiple the text grows by.
//! - **List**: a [`grouplist`] 6 px under the check row, ten 25 px rows
//!   tall. Each program heads its group: its icon, its name and how many
//!   it sent, an arrow that points down while the group is open and
//!   right while it is folded, and a 44x23 Clear button at the row's
//!   right end. The group's notifications follow, newest first: the
//!   message, its body's first line in grey after it, and the time each
//!   came right-aligned in grey, after "Replied," once answered from its
//!   balloon. The group with the newest notification comes first. A
//!   notification its row cuts short shows whole in an info tip under its row
//!   (over it near the list's foot) while the pointer rests on the row or the
//!   tip, or while the keyboard holds the list and selected it last, its
//!   message and body wrapped, at most [`WHOLE_LINES`] lines. A reader hears
//!   the message as the row's name and the whole body in its description.
//! - **Action buttons**: the selected notification, and the one the pointer
//!   rests on, show the buttons of the actions it can still run in place of
//!   its time: at most [`ROW_BUTTONS`], each 88x23 (narrower so the
//!   text keeps 2/5 of the row), 4 px apart, ending where a group's Clear
//!   ends. They draw over a tip and take a click there. A click on the rest
//!   of the row still runs its default action. While the pointer rests on a
//!   button the row shows no tip; a button that cuts its label shows it whole
//!   in an info tip under the button (over it near the list's foot).
//! - **Clear All**: a 75x23 push button 8 px under the list, greyed with
//!   nothing to clear.
//! - **Keys**: Tab and Shift+Tab walk the check box, the list and Clear All
//!   (skipped while greyed), the selected notification's action buttons
//!   between the list and Clear All while its row is in view; the list holds the keyboard as the
//!   panel opens. Space flips the check box, Enter or Space presses Clear
//!   All or an action button, and a group's Clear is Delete on its header.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Instant;

use crate::classic::widgets::{BUTTON_H, BUTTON_W, draw_arrow_h, draw_arrow_v, draw_label};
use crate::controls::grouplist::{self, GroupList, Row, Shown};
use crate::controls::infotip;
use crate::controls::metrics::ControlMetrics;
use crate::controls::scrollbar::RowBar;
use crate::cues::Cues;
use crate::flyout;
use crate::look::widgets::{draw_button, draw_checkbox, draw_disabled_label, draw_focus_ring};
use crate::pointer::{Interaction, Pointer};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer, wrap_capped};
use crate::theme::{TextUnits, Theme};

/// The panel's width at 100% text inside Classic's flyout edge.
pub const W: i32 = 380;
const PAD: i32 = 8;
const CHECK_ROW: i32 = 17;
const LIST_GAP: i32 = 6;
pub const ROWS: i32 = 10;
/// A list row: a push button's height and a pixel above and below it, so an action button holds
/// its label and focus ring at every text size.
const ROW_H: i32 = BUTTON_H + 2;
/// A group's Clear button: 44 px wide at 100% text and 2 px shorter than its row, 2 px in from
/// the row's right end and 1 px down; the fold arrow's 11 px cell 3 px left of it, both
/// [`TextUnits::small`] times that.
const GROUP_CLEAR_W: i32 = 44;
const GROUP_CLEAR_INSET: i32 = 2;
const ARROW_CELL: i32 = 11;
const ARROW_GAP: i32 = 3;
const GROUP_TRAIL: i32 = GROUP_CLEAR_INSET + GROUP_CLEAR_W + ARROW_GAP + ARROW_CELL + 4;
/// A notification's time: right-aligned 4 px in from the row's end, in a
/// 60 px column its message stays clear of.
const TIME_W: i32 = 60;
/// A replied notification's time column, room for "Replied, 12:59 PM".
const REPLIED_TIME_W: i32 = 110;
const TIME_INSET: i32 = 4;
/// The most lines a notification's tip takes.
const WHOLE_LINES: usize = 6;
/// The most action buttons a notification row shows; its menu lists them all.
pub const ROW_BUTTONS: usize = 3;
const ROW_BUTTON_W: i32 = 88;
const ROW_BUTTON_GAP: i32 = 4;
/// The room between a row's text and its first action button.
const ROW_BUTTON_LEAD: i32 = 4;
/// An action button's label keeps this far in from each side.
const ROW_BUTTON_PAD: i32 = 4;
fn dnd_text() -> String {
    tr!("notifyhistory-dnd-label")
}
fn clear_label() -> String {
    tr!("notifyhistory-clear-label")
}
fn group_clear_label() -> String {
    tr!("notifyhistory-group-clear-label")
}
fn empty_label() -> String {
    tr!("notifyhistory-empty-label")
}
const COLLAPSED_LABEL: &str = "collapsed";
fn replied_label() -> String {
    tr!("notifyhistory-replied-label")
}
/// A group's name when the program gave none.
fn no_app() -> String {
    tr!("notifyhistory-no-app")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: u32,
    /// The program, which groups entries; `app` is its name, the newest one's heading the group.
    pub key: String,
    pub app: String,
    /// The newest one's heads its group.
    pub icon: Option<Rc<Canvas>>,
    pub message: String,
    pub time: String,
    pub live: bool,
    pub replied: bool,
    /// The body's first line, grey after the message.
    pub body: String,
    /// The actions it can still run as buttons, (key, label): every one but the default action.
    pub actions: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Meta {
    Header {
        key: String,
        open: bool,
    },
    Note {
        id: u32,
        time: String,
        live: bool,
        replied: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct History {
    pub dnd: bool,
    /// The end time of a timed Do Not Disturb, as the clock shows it; the check box says it.
    pub dnd_until: Option<String>,
    pub list: GroupList<u32>,
    meta: Vec<Meta>,
    icons: Vec<Option<Rc<Canvas>>>,
    entries: Vec<Entry>,
    folded: BTreeSet<String>,
    /// The check box, Clear All or a group's Clear the pointer holds down.
    pointer: Pointer<Held>,
    bar: RowBar,
    /// The work area's width the panel narrows to; `None` keeps it whole.
    max_width: Option<i32>,
    /// The list rows in view: [`ROWS`], fewer in a short work area.
    page: usize,
    /// The notification row the pointer rests on, shown whole in a tip when its row cuts it.
    pointed: Option<Pointed>,
    /// The tipped row and its tip as last drawn, logical px: a click on the tip lands on its row.
    tip: Cell<Option<(usize, Rect)>>,
    /// The pointer came onto a row after the last key: its row's tip wins over the selection's.
    pointer_last: bool,
    focus: Stop,
    /// Opened by key it rings the list's row at once; opened by the pointer, from the first key.
    pub cues: Cues,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pointed {
    row: usize,
    /// The row's action button under the pointer.
    button: Option<usize>,
    /// The list's top at the time.
    top: usize,
}

/// The parts Tab walks, in order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stop {
    Dnd,
    #[default]
    List,
    /// The selected notification's action button `k`.
    Action(usize),
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    Dnd,
    Clear,
    GroupClear(usize),
    Action(usize, usize),
}

impl Held {
    fn of(hit: Hit) -> Option<Held> {
        match hit {
            Hit::Dnd => Some(Held::Dnd),
            Hit::Clear => Some(Held::Clear),
            Hit::GroupClear(i) => Some(Held::GroupClear(i)),
            Hit::Action(i, k) => Some(Held::Action(i, k)),
            _ => None,
        }
    }
}

impl Default for History {
    fn default() -> Self {
        History::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub check: Rect,
    pub label: Rect,
    pub list: Rect,
    pub clear: Rect,
    pub width: i32,
    pub height: i32,
}

/// The panel's width in a look with controls `cm`: [`W`] grown with the text, and as much again
/// as a wider flyout border takes on each side.
pub fn width(cm: &ControlMetrics) -> i32 {
    cm.text.len(W) + 2 * (cm.flyout_border - flyout::EDGE)
}

/// `h`'s panel parts at control sizes `cm`, no wider than its work area ([`History::fit`]); inside a
/// wider flyout border everything moves in by the difference.
pub fn layout(h: &History, cm: &ControlMetrics) -> Layout {
    let pad = PAD + cm.flyout_border - flyout::EDGE;
    let w = h.max_width.map_or(width(cm), |mw| width(cm).min(mw));
    let u = cm.text;
    let check_row = u.len(CHECK_ROW);
    let check = Rect::new(pad, pad + (check_row - cm.check) / 2, cm.check, cm.check);
    let label_x = check.x + cm.check_label;
    let label = Rect::new(label_x, pad, u.len(200).min(w - pad - label_x), check_row);
    let list_h = 2 + h.page as i32 * u.len(ROW_H) + 2;
    let list = Rect::new(pad, pad + check_row + LIST_GAP, w - 2 * pad, list_h);
    let (bw, bh) = u.size((BUTTON_W, BUTTON_H));
    let clear = Rect::new(w - pad - bw, list.bottom() + PAD, bw, bh);
    Layout {
        check,
        label,
        list,
        clear,
        width: w,
        height: clear.bottom() + pad,
    }
}

fn time_w(replied: bool) -> i32 {
    if replied { REPLIED_TIME_W } else { TIME_W }
}

/// A notification's grey time text, "Replied, " ahead of it once answered.
fn time_text(time: &str, replied: bool) -> std::borrow::Cow<'_, str> {
    if replied {
        tr!(
            "notifyhistory-replied-at",
            replied = replied_label().as_str(),
            time = time
        )
        .into()
    } else {
        time.into()
    }
}

/// A header row's Clear button and fold arrow cell, for `row` at text units `u`.
fn header_parts(row: Rect, u: TextUnits) -> (Rect, Rect) {
    let k = u.small();
    let w = u.len(GROUP_CLEAR_W);
    let clear = Rect::new(
        row.right() - GROUP_CLEAR_INSET - w,
        row.y + 1,
        w,
        row.height - 2,
    );
    let arrow = Rect::new(
        clear.x - k * (ARROW_GAP + ARROW_CELL),
        row.y,
        k * ARROW_CELL,
        row.height,
    );
    (clear, arrow)
}

/// A notification row's `n` action buttons, for `row` at text units `u`, and the trail they keep
/// clear of its text, 100% px.
fn action_parts(row: Rect, n: usize, u: TextUnits) -> (Vec<Rect>, i32) {
    if n == 0 {
        return (Vec::new(), 0);
    }
    let n = n as i32;
    let gaps = (n - 1) * ROW_BUTTON_GAP;
    let room = u.within(row.width) * 3 / 5 - GROUP_CLEAR_INSET - ROW_BUTTON_LEAD - gaps;
    let bw = (room / n).clamp(1, ROW_BUTTON_W);
    let trail = ROW_BUTTON_LEAD + n * bw + gaps + GROUP_CLEAR_INSET;
    let (w, h, gap) = (u.len(bw), u.len(BUTTON_H), u.len(ROW_BUTTON_GAP));
    let right = row.right() - u.len(GROUP_CLEAR_INSET);
    let buttons = (0..n)
        .map(|k| {
            let x = right - (n - k) * w - (n - 1 - k) * gap;
            Rect::new(x, row.y + (row.height - h) / 2, w, h)
        })
        .collect();
    (buttons, trail)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Dnd,
    List(grouplist::Hit),
    GroupClear(usize),
    /// Row `.0`'s action button `.1`.
    Action(usize, usize),
    Clear,
    Panel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    /// Left folds the group, from its header or any of its rows; Right
    /// opens a folded one.
    Left,
    Right,
    Enter,
    Delete,
    /// The Menu key: the selected notification's actions menu, or on a header its program's.
    Menu,
    Escape,
    Tab {
        back: bool,
    },
    Space,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    Dnd,
    Clear,
    /// A group's Clear was released over, or Delete pressed on its
    /// header: the host dismisses every notification from that program.
    ClearGroup(String),
    Dismiss(u32),
    Invoke(u32),
    /// Notification `id`'s action `key` from its button.
    Action {
        id: u32,
        key: String,
    },
    /// Open notification `id`'s actions menu under its row (the Menu key).
    Menu(u32),
    /// Open program `key`'s menu under its header (the Menu key).
    GroupMenu(String),
    Close,
}

impl History {
    pub fn new() -> History {
        History {
            dnd: false,
            dnd_until: None,
            list: GroupList::new(Vec::new()),
            meta: Vec::new(),
            icons: Vec::new(),
            entries: Vec::new(),
            folded: BTreeSet::new(),
            pointer: Pointer::new(),
            bar: RowBar::default(),
            max_width: None,
            page: ROWS as usize,
            pointed: None,
            tip: Cell::new(None),
            pointer_last: false,
            focus: Stop::List,
            cues: Cues::NONE,
        }
    }

    /// Fits the panel in the work area `room` (logical width, height) at control sizes `cm`: row
    /// text ellipsizes in a narrower one, the list shows the rows that fit in a shorter one.
    pub fn fit(&mut self, room: (i32, i32), cm: &ControlMetrics) {
        self.max_width = Some(room.0);
        self.page = ROWS as usize;
        let over = (layout(self, cm).height - room.1).max(0);
        let row_h = cm.text.len(ROW_H);
        self.page = (ROWS - (over + row_h - 1) / row_h).max(1) as usize;
        let n = self.list.rows.len();
        self.list.top = self.list.top.min(n.saturating_sub(self.page));
        if let Some(i) = self.list.selected {
            self.list.select(i, self.page);
        }
    }

    /// Each row's icon; a header shows its newest notification's.
    pub fn icons(&self) -> &[Option<Rc<Canvas>>] {
        &self.icons
    }

    /// New entries, newest first. The selection stays on its header or notification
    /// while it is still there, scrolled into view, folded groups folded. A list scrolled
    /// down keeps its top row in place as rows come and go above it; at its top it shows
    /// the newest. When its whole group is gone, the selection moves to the next group's
    /// header (the previous one's after the last group), scrolled into view.
    pub fn set_entries(&mut self, entries: Vec<Entry>) {
        self.entries = entries;
        self.rebuild();
        if self.list.rows.is_empty() {
            self.focus = Stop::List;
        }
        self.keep_focus();
    }

    fn rebuild(&mut self) {
        self.pointed = None;
        let picked = self.list.selected.and_then(|i| self.meta.get(i).cloned());
        let picked_app = self
            .list
            .selected
            .and_then(|i| self.key_of(i))
            .map(str::to_string);
        let old_apps: Vec<String> = self.headers().map(str::to_string).collect();
        let below_top: Vec<Meta> = match self.list.top {
            0 => Vec::new(),
            top => self.meta.get(top..).unwrap_or_default().to_vec(),
        };
        let mut keys: Vec<&str> = Vec::new();
        for e in &self.entries {
            if !keys.contains(&e.key.as_str()) {
                keys.push(&e.key);
            }
        }
        let (mut rows, mut meta, mut icons, mut trail, mut detail) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for key in keys {
            let notes: Vec<&Entry> = self.entries.iter().filter(|e| e.key == key).collect();
            let open = !self.folded.contains(key);
            let app = notes.first().map_or("", |e| e.app.as_str());
            let name = if app.is_empty() { &no_app() } else { app };
            rows.push(Row::Group(tr!(
                "notifyhistory-group",
                name = name,
                count = notes.len() as i64
            )));
            meta.push(Meta::Header {
                key: key.to_string(),
                open,
            });
            icons.push(notes.first().and_then(|e| e.icon.clone()));
            trail.push(GROUP_TRAIL);
            detail.push(String::new());
            if !open {
                continue;
            }
            for e in notes {
                rows.push(Row::Item {
                    name: e.message.clone(),
                    data: e.id,
                });
                meta.push(Meta::Note {
                    id: e.id,
                    time: e.time.clone(),
                    live: e.live,
                    replied: e.replied,
                });
                icons.push(None);
                trail.push(time_w(e.replied));
                detail.push(e.body.clone());
            }
        }
        let n = rows.len();
        let top = self.list.top;
        let old = self.list.selected;
        self.list = GroupList::new(rows);
        self.list.trail = trail;
        self.list.detail = detail;
        self.meta = meta;
        self.icons = icons;
        let row_of = |m: &Meta| self.meta.iter().position(|r| same_row(m, r));
        let kept = picked.as_ref().and_then(row_of);
        let top = below_top.iter().find_map(row_of).unwrap_or(top);
        self.list.top = top.min(n.saturating_sub(self.page));
        let gone = picked_app.filter(|a| !self.headers().any(|h| h == a));
        if kept.is_none()
            && let Some(app) = gone
        {
            self.list.selected = None;
            if let Some(h) = neighbour_group(&old_apps, &app, |a| self.header_row(a)) {
                self.list.select(h, self.page);
            }
        } else {
            self.list.selected = kept
                .or_else(|| old.map(|i| i.min(n.saturating_sub(1))))
                .filter(|_| n > 0);
            if let Some(i) = self.list.selected {
                self.list.reveal(i, self.page);
            }
        }
        // A rebuilt list may have moved a held group's Clear or action button.
        if matches!(
            self.pointer.held(),
            Some(Held::GroupClear(_) | Held::Action(..))
        ) {
            self.pointer.clear();
        }
    }

    fn headers(&self) -> impl Iterator<Item = &str> {
        self.meta.iter().filter_map(|m| match m {
            Meta::Header { key, .. } => Some(key.as_str()),
            Meta::Note { .. } => None,
        })
    }

    fn header_row(&self, key: &str) -> Option<usize> {
        self.meta
            .iter()
            .position(|m| matches!(m, Meta::Header { key: k, .. } if k == key))
    }

    /// The program row `i` heads, when it is a group's header.
    pub fn group_at(&self, i: usize) -> Option<&str> {
        match self.meta.get(i)? {
            Meta::Header { key, .. } => Some(key),
            Meta::Note { .. } => None,
        }
    }

    pub fn note_at(&self, i: usize) -> Option<u32> {
        match self.meta.get(i)? {
            Meta::Note { id, .. } => Some(*id),
            Meta::Header { .. } => None,
        }
    }

    fn key_of(&self, i: usize) -> Option<&str> {
        self.meta[..=i.min(self.meta.len().checked_sub(1)?)]
            .iter()
            .rev()
            .find_map(|m| match m {
                Meta::Header { key, .. } => Some(key.as_str()),
                Meta::Note { .. } => None,
            })
    }

    pub fn is_live(&self, i: usize) -> bool {
        matches!(self.meta.get(i), Some(Meta::Note { live: true, .. }))
    }

    /// Row `i`'s action buttons when it is a notification, at most [`ROW_BUTTONS`].
    fn actions_of(&self, i: usize) -> &[(String, String)] {
        let id = self.note_at(i);
        let all = (self.entries.iter().find(|e| Some(e.id) == id)).map_or(&[][..], |e| &e.actions);
        &all[..all.len().min(ROW_BUTTONS)]
    }

    /// Row `i`'s action buttons while they show: it is selected or the pointer rests on it.
    fn shown_actions(&self, i: usize) -> &[(String, String)] {
        match self.list.selected == Some(i) || self.pointed() == Some(i) {
            true => self.actions_of(i),
            false => &[],
        }
    }

    /// The rows that may show their action buttons: the selected one and the pointed one.
    fn button_rows(&self) -> impl Iterator<Item = usize> {
        let pointed = self.pointed().filter(|&p| Some(p) != self.list.selected);
        self.list.selected.into_iter().chain(pointed)
    }

    /// Row `i`'s action buttons in view, panel px.
    fn buttons(&self, i: usize, cm: &ControlMetrics) -> Vec<Rect> {
        let n = self.shown_actions(i).len();
        (self.row_rect(i, cm)).map_or_else(Vec::new, |r| action_parts(r, n, cm.text).0)
    }

    /// The list as drawn: a row showing its action buttons keeps its text clear of them.
    fn drawn_list(&self, cm: &ControlMetrics) -> std::borrow::Cow<'_, GroupList<u32>> {
        let mut list = std::borrow::Cow::Borrowed(&self.list);
        for i in self.button_rows() {
            let n = self.shown_actions(i).len();
            if let (Some(row), true) = (self.row_rect(i, cm), n > 0) {
                let trail = action_parts(row, n, cm.text).1;
                if let Some(t) = list.to_mut().trail.get_mut(i) {
                    *t = trail;
                }
            }
        }
        list
    }

    fn run_action(&self, i: usize, k: usize) -> Event {
        match (self.note_at(i), self.actions_of(i).get(k)) {
            (Some(id), Some((key, _))) => Event::Action {
                id,
                key: key.clone(),
            },
            _ => Event::None,
        }
    }

    /// How many of row `i`'s action buttons the keyboard reaches: none while it is scrolled out
    /// of view.
    fn keyed_actions(&self, i: usize) -> usize {
        let top = self.list.top;
        match (top..top + self.page).contains(&i) {
            true => self.actions_of(i).len(),
            false => 0,
        }
    }

    /// An action button the selected row no longer shows gives the keyboard back to the list.
    fn keep_focus(&mut self) {
        if let Stop::Action(k) = self.focus
            && (self.list.selected).is_none_or(|i| k >= self.keyed_actions(i))
        {
            self.focus = Stop::List;
        }
    }

    fn set_open(&mut self, app: &str, open: bool) -> Event {
        let changed = if open {
            self.folded.remove(app)
        } else {
            self.folded.insert(app.to_string())
        };
        let header = self.header_row(app);
        if let Some(h) = header {
            self.list.selected = Some(h);
        }
        if changed {
            self.rebuild();
        }
        if let Some(i) = self.list.selected {
            self.list.select(i, self.page);
        }
        Event::Redraw
    }

    /// Open program `key`'s group and select its newest notification,
    /// scrolled so the header shows above it: where a click on its "new
    /// from" balloon lands.
    pub fn reveal(&mut self, key: &str) {
        self.reveal_row(key, |h, i| h.note_at(i).is_some());
    }

    /// Open notification `id`'s group and select it, scrolled so the header shows above it when
    /// both fit: where the notifications key lands.
    pub fn reveal_note(&mut self, id: u32) {
        let Some(key) = (self.entries.iter().find(|e| e.id == id)).map(|e| e.key.clone()) else {
            return;
        };
        self.reveal_row(&key, |h, i| h.note_at(i) == Some(id));
    }

    /// Opens `key`'s group and selects its first row `pick` takes, else its header.
    fn reveal_row(&mut self, key: &str, pick: impl Fn(&History, usize) -> bool) {
        self.folded.remove(key);
        self.rebuild();
        let Some(h) = self.header_row(key) else {
            return;
        };
        let row = (h + 1..self.meta.len())
            .take_while(|&i| self.group_at(i).is_none())
            .find(|&i| pick(self, i))
            .unwrap_or(h);
        self.list.top = h.min(self.list.rows.len().saturating_sub(self.page));
        self.list.select(row, self.page);
    }

    /// The part with the keyboard: Clear All gives it to the list when it fires or greys.
    pub fn focus(&self) -> Stop {
        self.focus
    }

    fn tab(&mut self, back: bool) -> Event {
        let buttons = self.list.selected.map_or(0, |i| self.keyed_actions(i));
        let mut stops = vec![Stop::Dnd, Stop::List];
        stops.extend((0..buttons).map(Stop::Action));
        if !self.list.rows.is_empty() {
            stops.push(Stop::Clear);
        }
        let at = stops.iter().position(|&s| s == self.focus()).unwrap_or(1);
        let n = stops.len();
        self.focus = stops[if back { (at + n - 1) % n } else { (at + 1) % n }];
        Event::Redraw
    }

    pub fn key(&mut self, key: Key) -> Event {
        let unringed = self.cues.key(false);
        self.pointer_last = false;
        self.keep_focus();
        match (key, self.focus()) {
            (Key::Escape, _) => return Event::Close,
            (Key::Tab { back }, _) => return self.tab(back),
            (Key::Space, Stop::Dnd) => {
                self.dnd = !self.dnd;
                return Event::Dnd;
            }
            (Key::Space | Key::Enter, Stop::Clear) => {
                self.focus = Stop::List;
                return Event::Clear;
            }
            (Key::Space | Key::Enter, Stop::Action(k)) => {
                return self
                    .list
                    .selected
                    .map_or(Event::None, |i| self.run_action(i, k));
            }
            (Key::Menu, Stop::Action(_)) => {
                let id = self.list.selected.and_then(|i| self.note_at(i));
                return id.map_or(Event::None, Event::Menu);
            }
            (_, Stop::Dnd | Stop::Clear | Stop::Action(_)) | (Key::Space, Stop::List) => {
                return Event::None;
            }
            (_, Stop::List) => {}
        }
        let page = self.page as i64;
        let step = match key {
            Key::Up => -1,
            Key::Down => 1,
            Key::PageUp => -page,
            Key::PageDown => page,
            Key::Home => i64::MIN / 2,
            Key::End => i64::MAX / 2,
            Key::Enter | Key::Left | Key::Right | Key::Delete | Key::Menu => {
                // With nothing picked the ring is on the first row, so the key is that row's.
                let ringed = self.list.selected.is_none() && !self.list.rows.is_empty();
                if ringed {
                    let unseen = unringed || self.list.top > 0;
                    self.list.select(0, self.page);
                    if unseen && key == Key::Delete {
                        return Event::Redraw;
                    }
                }
                let Some(i) = self.list.selected else {
                    return Event::None;
                };
                return match self.act(i, key) {
                    Event::None if ringed => Event::Redraw,
                    event => event,
                };
            }
            Key::Escape | Key::Tab { .. } | Key::Space => return Event::None,
        };
        if self.list.step(step, self.page) {
            Event::Redraw
        } else {
            Event::None
        }
    }

    fn act(&mut self, i: usize, key: Key) -> Event {
        let Some(app) = self.key_of(i).map(str::to_string) else {
            return Event::None;
        };
        match (self.meta[i].clone(), key) {
            (Meta::Header { open, .. }, Key::Enter) => self.set_open(&app, !open),
            (Meta::Header { open: false, .. }, Key::Right) => self.set_open(&app, true),
            (_, Key::Left) => self.set_open(&app, false),
            (Meta::Header { .. }, Key::Delete) => Event::ClearGroup(app),
            (Meta::Header { .. }, Key::Menu) => Event::GroupMenu(app),
            (Meta::Note { id, live: true, .. }, Key::Enter) => Event::Invoke(id),
            (Meta::Note { id, .. }, Key::Delete) => Event::Dismiss(id),
            (Meta::Note { id, .. }, Key::Menu) => Event::Menu(id),
            _ => Event::None,
        }
    }

    /// A left press at `hit`. The check box, Clear All and a group's
    /// Clear only hold down here; they act on a release over them
    /// (`release`). A press on a header folds or opens its group.
    pub fn press(&mut self, hit: Hit) -> Event {
        match hit {
            Hit::Dnd => self.focus = Stop::Dnd,
            Hit::Clear if !self.list.rows.is_empty() => self.focus = Stop::Clear,
            Hit::List(_) | Hit::GroupClear(_) => self.focus = Stop::List,
            Hit::Action(_, k) => self.focus = Stop::Action(k),
            _ => {}
        }
        match hit {
            Hit::Dnd => self.hold(Held::Dnd),
            Hit::Clear if !self.list.rows.is_empty() => self.hold(Held::Clear),
            Hit::GroupClear(i) => self.hold(Held::GroupClear(i)),
            Hit::Action(i, k) => {
                self.list.select(i, self.page);
                self.hold(Held::Action(i, k))
            }
            Hit::List(grouplist::Hit::Row(i)) => match self.meta.get(i).cloned() {
                Some(Meta::Header { key, open }) => self.set_open(&key, !open),
                Some(Meta::Note { .. }) => {
                    self.list.select(i, self.page);
                    Event::Redraw
                }
                None => Event::None,
            },
            Hit::List(h) => {
                let by = h.bar().map_or(0, |b| self.bar.press(b, self.page as _));
                if self.scroll_list(by as i32) {
                    Event::Redraw
                } else {
                    Event::None
                }
            }
            _ => Event::None,
        }
    }

    fn hold(&mut self, part: Held) -> Event {
        self.pointer.press(Some(part), false);
        Event::Redraw
    }

    pub fn holding(&self) -> bool {
        self.pointer.holding() || self.bar.holding()
    }

    /// The pointer at (`x`, `y`) with the list's bar held: the list follows a held thumb
    /// wherever the pointer goes, and a held arrow repeats only while the pointer is on it. True
    /// when the list moved.
    pub fn drag(&mut self, x: i32, y: i32, cm: &ControlMetrics) -> bool {
        let ll = self.list_layout(cm);
        let on = grouplist::hit(&self.list, &ll, x, y).and_then(grouplist::Hit::bar);
        self.bar.hover(on);
        let Some(grab) = self.bar.grab() else {
            return false;
        };
        let top = grouplist::top_at(&self.list, &ll, y, grab);
        let moved = top != self.list.top;
        self.list.top = top;
        self.keep_focus();
        moved
    }

    /// A host tick at `now`: a held arrow of the list's bar steps once it repeats. True when the
    /// list moved.
    pub fn tick(&mut self, now: Instant) -> bool {
        let rows = self.bar.tick(now) as i32;
        rows != 0 && self.scroll_list(rows)
    }

    /// The pointer moved onto `hit` while holding a part, which draws
    /// pressed only while the pointer is on it. True when that changed.
    pub fn motion(&mut self, hit: Hit) -> bool {
        self.pointer.holding() && self.pointer.motion(Held::of(hit))
    }

    /// The pointer let go over `hit`: the held check box flips, or a
    /// Clear clears, when the release lands on it; off it, it pops back
    /// up.
    pub fn release(&mut self, hit: Hit) -> Event {
        if self.bar.release() || !self.pointer.holding() {
            return Event::None;
        }
        self.pointer.motion(Held::of(hit));
        let acted = self.pointer.release();
        self.pointer.leave();
        match acted {
            Some(Held::Dnd) => {
                self.dnd = !self.dnd;
                Event::Dnd
            }
            Some(Held::Clear) => {
                self.focus = Stop::List;
                Event::Clear
            }
            Some(Held::GroupClear(i)) => match self.meta.get(i) {
                Some(Meta::Header { key, .. }) => Event::ClearGroup(key.clone()),
                _ => Event::Redraw,
            },
            Some(Held::Action(i, k)) => self.run_action(i, k),
            None => Event::Redraw,
        }
    }

    pub fn cancel_press(&mut self) -> bool {
        self.bar.release();
        self.pointer.clear()
    }

    /// Select row `i`, scrolled into view, folding no header. True when the selection moved.
    pub fn select(&mut self, i: usize) -> bool {
        let was = self.list.selected;
        self.list.select(i, self.page);
        self.keep_focus();
        self.list.selected != was
    }

    pub fn scroll(&mut self, rows: i64) -> bool {
        let rows = rows.clamp(i32::MIN.into(), i32::MAX.into()) as i32;
        self.scroll_list(rows)
    }

    /// Scrolls the list by `rows`; an action button scrolled out of view gives the keyboard back
    /// to the list.
    fn scroll_list(&mut self, rows: i32) -> bool {
        let moved = self.list.scroll(rows, self.page);
        self.keep_focus();
        moved
    }

    /// The pointer moved onto `hit` without a button held, `None` off the panel: a notification
    /// row under it shows its tip. True when that changed.
    pub fn hover(&mut self, hit: Option<Hit>) -> bool {
        let part = match hit {
            Some(Hit::List(grouplist::Hit::Row(i))) => Some((i, None)),
            Some(Hit::Action(i, k)) => Some((i, Some(k))),
            _ => None,
        };
        let pointed =
            (part.filter(|&(i, _)| self.note_at(i).is_some())).map(|(row, button)| Pointed {
                row,
                button,
                top: self.list.top,
            });
        if self.pointed == pointed {
            return false;
        }
        self.pointer_last |= pointed.is_some();
        self.pointed = pointed;
        self.tip.set(None);
        true
    }

    /// The notification row whose tip shows when its row cuts it: the selection while the
    /// keyboard holds the list and moved after the pointer, else the pointed row unless the
    /// pointer rests on one of its buttons.
    fn tipped(&self) -> Option<usize> {
        let keyed = self.cues.focus && !self.pointer_last && self.focus() == Stop::List;
        match keyed {
            true => self.list.selected.filter(|&i| self.note_at(i).is_some()),
            false => self
                .pointed_part()
                .filter(|p| p.button.is_none())
                .map(|p| p.row),
        }
    }

    /// The pointed row and button, while the list has not scrolled since by any path (wheel,
    /// keys, a press, the bar, a resize): a scroll moves the row away from the pointer.
    fn pointed_part(&self) -> Option<Pointed> {
        self.pointed.filter(|p| p.top == self.list.top)
    }

    fn pointed(&self) -> Option<usize> {
        self.pointed_part().map(|p| p.row)
    }

    fn list_layout(&self, cm: &ControlMetrics) -> grouplist::Layout {
        grouplist::layout_rows(&self.list, layout(self, cm).list, cm, ROW_H)
    }

    /// Row `i`'s rect while it is scrolled into view.
    pub fn row_rect(&self, i: usize, cm: &ControlMetrics) -> Option<Rect> {
        grouplist::row_rect(&self.list, &self.list_layout(cm), i)
    }

    /// Where the Menu key opens the selected row's menu, panel px: under its label's left end.
    pub fn menu_point(&self, cm: &ControlMetrics) -> Option<(i32, i32)> {
        let icons: Vec<Option<&Canvas>> = self.icons.iter().map(|i| i.as_deref()).collect();
        let label = grouplist::label_rect(
            &self.list,
            &self.list_layout(cm),
            &icons,
            self.list.selected?,
        )?;
        Some((label.x, label.bottom()))
    }
}

/// Whether `a` and `b` are the same program's header or the same notification.
fn same_row(a: &Meta, b: &Meta) -> bool {
    match (a, b) {
        (Meta::Header { key: a, .. }, Meta::Header { key: b, .. }) => a == b,
        (Meta::Note { id: a, .. }, Meta::Note { id: b, .. }) => a == b,
        _ => false,
    }
}

/// The row of the first group after `app` in `order` that `row_of` still finds, else of the
/// nearest one before it.
fn neighbour_group(
    order: &[String],
    app: &str,
    row_of: impl Fn(&str) -> Option<usize>,
) -> Option<usize> {
    let at = order.iter().position(|a| a == app)?;
    let after = order[at + 1..].iter().find_map(|a| row_of(a));
    after.or_else(|| order[..at].iter().rev().find_map(|a| row_of(a)))
}

fn dnd_label(h: &History) -> String {
    match &h.dnd_until {
        Some(t) if h.dnd => tr!(
            "notifyhistory-dnd-until",
            dnd = dnd_text().as_str(),
            time = t.as_str()
        ),
        _ => dnd_text(),
    }
}

pub fn hit(h: &History, x: i32, y: i32, cm: &ControlMetrics) -> Hit {
    let lay = layout(h, cm);
    let check_row = Rect::new(
        lay.check.x,
        lay.label.y,
        lay.label.right() - lay.check.x,
        lay.label.height,
    );
    if check_row.contains(x, y) {
        return Hit::Dnd;
    }
    if lay.clear.contains(x, y) {
        return Hit::Clear;
    }
    for i in h.button_rows() {
        if let Some(k) = h.buttons(i, cm).iter().position(|r| r.contains(x, y)) {
            return Hit::Action(i, k);
        }
    }
    if let Some((i, tip)) = h.tip.get()
        && tip.contains(x, y)
    {
        return Hit::List(grouplist::Hit::Row(i));
    }
    let ll = h.list_layout(cm);
    match grouplist::hit(&h.list, &ll, x, y) {
        Some(grouplist::Hit::Row(i)) => {
            let on_clear = matches!(h.meta.get(i), Some(Meta::Header { .. }))
                && grouplist::row_rect(&h.list, &ll, i)
                    .is_some_and(|r| header_parts(r, cm.text).0.contains(x, y));
            if on_clear {
                Hit::GroupClear(i)
            } else {
                Hit::List(grouplist::Hit::Row(i))
            }
        }
        Some(part) => Hit::List(part),
        // The list's frame, the strip under its rows, or off the list.
        None => Hit::Panel,
    }
}

/// Draw the panel at `theme`'s scale, as a flyout ([`crate::flyout`]); the
/// canvas reaches the look's shadow past the panel.
pub fn draw(theme: &Theme, text: &TextRenderer, h: &History) -> Canvas {
    let p = &theme.paint();
    let (cs, s) = (p.cs, p.s);
    let px = theme.fonts.size_px;
    let cm = theme.controls();
    let lay = layout(h, &cm);
    let mut c = Canvas::new((lay.width * s) as u32, (lay.height * s) as u32);
    let all = c.bounds();
    flyout::draw_panel(
        theme,
        &mut c,
        all,
        cs.button_face,
        flyout::Backdrop::Blurred,
    );
    let dnd = h.pointer.of(Held::Dnd);
    draw_checkbox(&mut c, p, lay.check.scaled(s), h.dnd, dnd);
    let label = lay.label.scaled(s);
    draw_label(
        &mut c,
        text,
        label,
        &dnd_label(h),
        false,
        cs.button_text,
        Align::Left,
        px,
        s,
    );
    if h.focus() == Stop::Dnd {
        let w = (text.measure(&dnd_label(h), false, px) + 4 * s).min(label.width + s);
        draw_focus_ring(
            &mut c,
            p,
            Rect::new(label.x - s, label.y, w, label.height),
            cs.button_text,
        );
    }
    let ll = h.list_layout(&cm);
    let icons: Vec<Option<&Canvas>> = h.icons.iter().map(|i| i.as_deref()).collect();
    let shown = match h.focus() {
        Stop::List if h.cues.focus => Shown::Cued,
        Stop::List => Shown::Focused,
        _ => Shown::Away,
    };
    let list = h.drawn_list(&cm);
    grouplist::draw(&mut c, text, p, &list, &ll, &icons, shown, px);
    for (i, m) in h.meta.iter().enumerate() {
        let Some(row) = grouplist::row_rect(&h.list, &ll, i) else {
            continue;
        };
        match m {
            Meta::Header { open, .. } => {
                let (clear, arrow) = header_parts(row, cm.text);
                let arrow = arrow.scaled(s);
                let g = s * cm.text.small();
                if *open {
                    draw_arrow_v(&mut c, arrow, g, true, cs.button_text);
                } else {
                    draw_arrow_h(&mut c, arrow, g, true, cs.button_text);
                }
                draw_button(
                    &mut c,
                    text,
                    p,
                    clear.scaled(s),
                    &group_clear_label(),
                    false,
                    h.pointer.of(Held::GroupClear(i)),
                    true,
                    false,
                    px,
                );
            }
            Meta::Note { .. } if !h.shown_actions(i).is_empty() => {}
            Meta::Note { time, replied, .. } => {
                let w = cm.text.len(time_w(*replied));
                let r = Rect::new(row.right() - w, row.y, w - TIME_INSET, row.height);
                text.draw(
                    &mut c,
                    r.scaled(s),
                    &time_text(time, *replied),
                    false,
                    cs.gray_text,
                    Align::Right,
                    px,
                );
            }
        }
    }
    h.tip
        .set(draw_whole(&mut c, theme, text, h, &list, &ll, &icons));
    let pointed_button = h.pointed_part().and_then(|p| Some((p.row, p.button?)));
    let mut cut = None;
    // Over the tip, where they take a click (`hit`).
    for i in h.button_rows() {
        let buttons = h.buttons(i, &cm);
        for (k, (r, (_, whole))) in buttons.iter().zip(h.shown_actions(i)).enumerate() {
            let r = r.scaled(s);
            let room = r.width - 2 * ROW_BUTTON_PAD * s;
            let label = text.ellipsize(whole, room, false, px);
            if pointed_button == Some((i, k)) && label.text != whole.as_str() {
                cut = Some((r, whole.as_str()));
            }
            draw_button(
                &mut c,
                text,
                p,
                r,
                &label.text,
                false,
                h.pointer.of(Held::Action(i, k)),
                true,
                h.focus() == Stop::Action(k) && h.list.selected == Some(i),
                px,
            );
        }
    }
    if let Some((button, whole)) = cut {
        draw_label_tip(&mut c, theme, text, button, whole, ll.inner.scaled(s));
    }
    if h.list.rows.is_empty() {
        let first = Rect::new(ll.inner.x, ll.inner.y + 4, ll.inner.width, ll.row_h);
        draw_disabled_label(
            &mut c,
            text,
            p,
            first.scaled(s),
            &empty_label(),
            Align::Center,
            px,
            None,
        );
    }
    let enabled = !h.list.rows.is_empty();
    draw_button(
        &mut c,
        text,
        p,
        lay.clear.scaled(s),
        &clear_label(),
        false,
        Interaction::pressed_if(h.pointer.of(Held::Clear) == Interaction::Pressed && enabled),
        enabled,
        h.focus() == Stop::Clear,
        px,
    );
    flyout::shadowed(theme, c)
}

/// The tipped notification's ([`History::tipped`]) message and body, wrapped in an info tip
/// under its row, over it where the list's foot is nearer, when the row cuts them short; the tip
/// keeps inside the list. Returns its row and the tip's rect, logical px.
fn draw_whole(
    c: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    h: &History,
    list: &GroupList<u32>,
    ll: &grouplist::Layout,
    icons: &[Option<&Canvas>],
) -> Option<(usize, Rect)> {
    let (s, px) = (theme.scale.max(1), theme.fonts.size_px);
    let i = h.tipped()?;
    let e = (h.note_at(i)).and_then(|id| h.entries.iter().find(|e| e.id == id))?;
    let label = grouplist::label_rect(list, ll, icons, i)?;
    if grouplist::shows_whole(list, ll, icons, text, i, s, px) {
        return None;
    }
    let inner = ll.inner.scaled(s);
    let x = (label.x - 2) * s;
    let wrap_w = inner.right() - x - 2 * (infotip::PAD + 1) * s - 2 * s;
    let whole = [e.message.as_str(), e.body.as_str()]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let text = text.lang_of(&whole);
    let lines = tip_lines(text, theme, &whole, wrap_w, inner.height);
    let (w, tip_h) = infotip::size(text, theme, &lines);
    let x = x.min(inner.right() - w - s).max(inner.x);
    let y = tip_y(label.scaled(s), tip_h, inner);
    let tip = infotip::draw(theme, text, &lines, s);
    c.blit_over(x, y, &tip.copy_rect(Rect::new(0, 0, w, tip_h)));
    let r = Rect::new(x / s, y / s, (w + s - 1) / s, (tip_h + s - 1) / s);
    Some((i, r))
}

/// `whole`, the label the pointed action button at `button` cuts, in an info tip under it, over
/// it where the list's foot is nearer, inside the list's `inner` rect (device px).
fn draw_label_tip(
    c: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    button: Rect,
    whole: &str,
    inner: Rect,
) {
    let s = theme.scale.max(1);
    let text = text.lang_of(whole);
    let wrap_w = inner.width - 2 * (infotip::PAD + 1) * s - 2 * s;
    let lines = tip_lines(text, theme, whole, wrap_w, inner.height);
    let (w, tip_h) = infotip::size(text, theme, &lines);
    let x = button.x.min(inner.right() - w - s).max(inner.x);
    let y = tip_y(button, tip_h, inner);
    let tip = infotip::draw(theme, text, &lines, s);
    c.blit_over(x, y, &tip.copy_rect(Rect::new(0, 0, w, tip_h)));
}

/// `whole` wrapped at `wrap_w` (device px) into at most [`WHOLE_LINES`] lines, fewer where their
/// info tip would be taller than `room`.
fn tip_lines(
    text: &TextRenderer,
    theme: &Theme,
    whole: &str,
    wrap_w: i32,
    room: i32,
) -> Vec<String> {
    let px = theme.fonts.size_px;
    let mut cap = WHOLE_LINES;
    loop {
        let lines = wrap_capped(text, whole, wrap_w, px, false, cap);
        let lines: Vec<String> = lines.into_iter().map(String::from).collect();
        if cap == 1 || infotip::size(text, theme, &lines).1 <= room {
            break lines;
        }
        cap -= 1;
    }
}

/// Where a tip `tip_h` tall goes beside `anchor`: under it, else over it, inside `inner`.
fn tip_y(anchor: Rect, tip_h: i32, inner: Rect) -> i32 {
    match anchor.bottom() + tip_h <= inner.bottom() {
        true => anchor.bottom(),
        false => (anchor.y - tip_h).max(inner.y),
    }
}

/// The panel's `access` part: headers hold their Clear, notifications carry their time and their
/// action buttons while those show. Returns the focused node: the check box, an action button or
/// Clear All when Tab put the keyboard there, else the selected row, else the list.
pub fn access(
    h: &History,
    cm: &ControlMetrics,
    tree: &mut crate::access::Tree,
    parent: crate::access::accesskit::NodeId,
) -> crate::access::accesskit::NodeId {
    use crate::access::{self, accesskit::Action, accesskit::Role, accesskit::Toggled};
    let lay = layout(h, cm);
    let check_row = Rect::new(
        lay.check.x,
        lay.label.y,
        lay.label.right() - lay.check.x,
        lay.label.height,
    );
    let dnd = access::toggle(
        Role::CheckBox,
        check_row,
        &dnd_label(h),
        Toggled::from(h.dnd),
        true,
    );
    let dnd = tree.push(parent, "dnd", dnd);
    let ll = h.list_layout(cm);
    let name = tr!("notifyhistory-list");
    let mut focus = grouplist::access(&h.list, &ll, &name, tree, parent, "list");
    let mut button = None;
    let list = crate::access::Tree::id_of(parent, "list");
    let rows = tree
        .get(list)
        .map(|n| n.children().to_vec())
        .unwrap_or_default();
    for (i, (&id, m)) in rows.iter().zip(&h.meta).enumerate() {
        let shown = grouplist::row_rect(&h.list, &ll, i);
        if let Some(n) = tree.get_mut(id) {
            n.add_action(Action::Focus);
            n.add_action(Action::Click);
            match m {
                Meta::Header { open, .. } => {
                    n.set_expanded(*open);
                    n.add_action(Action::ShowContextMenu);
                    // The AT-SPI bridge maps no `expanded`; screen readers hear the fold here.
                    if !open {
                        n.set_description(COLLAPSED_LABEL);
                    }
                }
                Meta::Note {
                    id, time, replied, ..
                } => {
                    let time = time_text(time, *replied);
                    let body = h
                        .entries
                        .iter()
                        .find(|e| e.id == *id)
                        .map(|e| e.body.as_str());
                    match body.filter(|b| !b.is_empty()) {
                        Some(body) => n.set_description(tr!(
                            "notifyhistory-note-detail",
                            body = body,
                            time = time.as_ref()
                        )),
                        None => n.set_description(time),
                    }
                    n.add_action(Action::ShowContextMenu);
                }
            }
        }
        let actions = h.buttons(i, cm).into_iter().zip(h.shown_actions(i));
        for (k, (r, (_, label))) in actions.enumerate() {
            let b = tree.push(id, ("action", k), access::button(r, label, true, false));
            if h.focus() == Stop::Action(k) && h.list.selected == Some(i) {
                button = Some(b);
            }
        }
        if let (Meta::Header { .. }, Some(row)) = (m, shown) {
            let clear = access::button(
                header_parts(row, cm.text).0,
                &group_clear_label(),
                true,
                false,
            );
            tree.push(id, "clear", clear);
        }
    }
    if h.list.rows.is_empty() {
        let first = Rect::new(ll.inner.x, ll.inner.y + 4, ll.inner.width, ll.row_h);
        tree.push(list, "empty", access::label(first, &empty_label(), false));
        focus = list;
    }
    let enabled = !h.list.rows.is_empty();
    let clear = tree.push(
        parent,
        "clear",
        access::button(lay.clear, &clear_label(), enabled, false),
    );
    match h.focus() {
        Stop::Dnd => dnd,
        Stop::Clear => clear,
        Stop::List => focus,
        Stop::Action(_) => button.unwrap_or(focus),
    }
}

/// Four notifications from three programs, the older Mail one replied, Updates' with a body,
/// Calendar's folded, the newest Mail one selected with its two action buttons and Do not disturb
/// on: what the gallery and preview test draw.
pub fn sample() -> History {
    let entry = |id, app: &str, message: &str, time: &str, live| Entry {
        id,
        key: app.into(),
        app: app.into(),
        icon: None,
        message: message.into(),
        time: time.into(),
        live,
        replied: false,
        body: String::new(),
        actions: Vec::new(),
    };
    let mut h = History::new();
    h.folded.insert("Calendar".into());
    h.set_entries(vec![
        Entry {
            actions: vec![
                ("open".into(), "Open".into()),
                ("archive".into(), "Archive".into()),
            ],
            ..entry(4, "Mail", "3 new messages", "4:12 PM", true)
        },
        Entry {
            body: "Restart to finish installing 3 updates.".into(),
            ..entry(3, "Updates", "Updates are ready", "3:58 PM", true)
        },
        Entry {
            replied: true,
            ..entry(2, "Mail", "Lunch on Friday?", "1:05 PM", false)
        },
        entry(1, "Calendar", "Stand-up in 5 minutes", "9:55 AM", false),
    ]);
    h.list.select(1, ROWS as usize);
    h.dnd = true;
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::FontConfig;

    #[test]
    fn at_200_percent_text_the_rows_button_and_width_grow_and_the_panel_pins_in_every_look() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let big = Theme::default().with_text_size(200).controls();
        let lay = layout(&History::new(), &big);
        assert_eq!(width(&big), 2 * W);
        assert_eq!(lay.label.height, 2 * CHECK_ROW);
        assert_eq!(lay.list.height, 2 + ROWS * 2 * ROW_H + 2);
        assert_eq!(
            (lay.clear.width, lay.clear.height),
            (2 * BUTTON_W, 2 * BUTTON_H)
        );
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for scale in [1, 2] {
                let theme = crate::interfaces::theme_for(look)
                    .with_text_size(200)
                    .scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let c = draw(&theme, &text, &sample());
                got.push((format!("{look:?}@{scale}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("notify_history_text_200", &got);
    }

    /// The sample with a two-line build notice from a third program on top, selected.
    fn long_body() -> History {
        let mut h = sample();
        let mut entries = h.entries.clone();
        entries.insert(
            0,
            Entry {
                id: 9,
                key: "Builds".into(),
                app: "Builds".into(),
                icon: None,
                message: "reprise built".into(),
                time: "4:20 PM".into(),
                live: true,
                replied: false,
                body: "reprise built in 3m 12s with a failing test\nSee the log for the test's output."
                    .into(),
                actions: Vec::new(),
            },
        );
        h.set_entries(entries);
        h.list.select(1, ROWS as usize);
        h.hover(Some(Hit::List(grouplist::Hit::Row(1))));
        h
    }

    #[test]
    fn a_notification_its_row_cuts_short_shows_whole_under_it_while_pointed_at() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        let mut h = long_body();
        assert_eq!(h.note_at(1), Some(9));
        let ll = h.list_layout(&cm);
        let row = h.row_rect(1, &cm).unwrap();
        let shown = draw(&theme, &text, &h);
        assert!(h.hover(None));
        let header = draw(&theme, &text, &h);
        let tip = shown.differing_rect(&header);
        assert!(
            tip.y <= row.bottom() && tip.bottom() > row.bottom() + 2 * ll.row_h,
            "two lines and more under the row: {tip:?} under {row:?}"
        );
        assert!(
            tip.right() <= ll.inner.right() && tip.x >= ll.inner.x,
            "inside the list"
        );
        let mut short = sample();
        short.hover(Some(Hit::List(grouplist::Hit::Row(1))));
        let picked = draw(&theme, &text, &short).differing_rect(&draw(&theme, &text, &sample()));
        let short_row = short.row_rect(1, &cm).unwrap();
        assert!(
            picked.bottom() <= short_row.bottom(),
            "a row shown whole gets no tip: {picked:?}"
        );
    }

    #[test]
    fn a_selection_made_before_any_key_shows_no_tip_over_the_rows_below() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        let mut h = long_body();
        h.hover(None);
        let selected = draw(&theme, &text, &h);
        h.list.selected = Some(0);
        let moved = selected.differing_rect(&draw(&theme, &text, &h));
        assert!(
            moved.bottom() <= h.row_rect(1, &cm).unwrap().bottom(),
            "only the two rows' highlight moves: {moved:?}"
        );
    }

    #[test]
    fn a_notification_the_keys_select_shows_whole_under_its_row_until_the_pointer_moves() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        let mut h = long_body();
        h.hover(Some(Hit::List(grouplist::Hit::Row(3))));
        h.list.select(0, ROWS as usize);
        assert_eq!(h.key(Key::Down), Event::Redraw);
        assert_eq!(h.list.selected, Some(1));
        draw(&theme, &text, &h);
        let (row, tip) = h.tip.get().expect("the selection's tip");
        assert_eq!(row, 1);
        let r = h.row_rect(1, &cm).unwrap();
        assert!(
            tip.y > r.y && tip.bottom() > r.bottom() + r.height,
            "the whole text under the row: {tip:?} under {r:?}"
        );
        h.hover(Some(Hit::List(grouplist::Hit::Row(4))));
        draw(&theme, &text, &h);
        assert_eq!(h.tip.get(), None, "the pointed row shows whole: no tip");
        h.hover(None);
        draw(&theme, &text, &h);
        assert_eq!(h.tip.get(), None, "the pointer had the last word");
        h.key(Key::Up);
        h.key(Key::Down);
        draw(&theme, &text, &h);
        assert_eq!(h.tip.get().map(|t| t.0), Some(1), "a key gives it back");
        h.key(Key::Tab { back: false });
        draw(&theme, &text, &h);
        assert_eq!(h.tip.get(), None, "the list gave up the keyboard");
    }

    #[test]
    fn a_click_on_the_tip_lands_on_its_row() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        let h = long_body();
        let row = h.row_rect(1, &cm).unwrap();
        let below = (row.x + 60, row.bottom() + ROW_H + 4);
        assert_eq!(
            hit(&h, below.0, below.1, &cm),
            Hit::List(grouplist::Hit::Row(3)),
            "the row under it before the tip shows"
        );
        draw(&theme, &text, &h);
        assert_eq!(
            hit(&h, below.0, below.1, &cm),
            Hit::List(grouplist::Hit::Row(1))
        );
    }

    #[test]
    fn the_selected_rows_buttons_show_and_take_a_click_over_a_pointed_rows_tip() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        let mut h = long_body();
        h.list.selected = Some(3);
        assert_eq!(h.note_at(3), Some(4), "the mail notice with two buttons");
        let b = h.buttons(3, &cm)[0];
        let (x, y) = (b.x + b.width / 2, b.y + b.height / 2);
        let tipped = draw(&theme, &text, &h);
        assert!(
            h.tip.get().is_some_and(|(_, t)| t.contains(x, y)),
            "the tip reaches over the button"
        );
        assert_eq!(hit(&h, x, y, &cm), Hit::Action(3, 0));
        h.hover(None);
        let plain = draw(&theme, &text, &h);
        assert_eq!(
            tipped.copy_rect(b),
            plain.copy_rect(b),
            "the button draws whole over the tip"
        );
    }

    /// [`long_body`] with its long notice selected and two buttons on it, the second cutting its
    /// label.
    fn cut_button() -> History {
        let mut h = long_body();
        let mut entries = h.entries.clone();
        entries[0].actions = vec![
            ("open".into(), "Open".into()),
            ("later".into(), "Remind me again tomorrow morning".into()),
        ];
        h.set_entries(entries);
        h.list.select(1, ROWS as usize);
        assert_eq!(h.note_at(1), Some(9));
        h
    }

    #[test]
    fn resting_on_a_button_shows_its_cut_label_whole_in_place_of_the_rows_tip() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        let mut h = cut_button();
        let [open, later] = h.buttons(1, &cm)[..] else {
            panic!("the selected row shows two buttons");
        };
        let plain = draw(&theme, &text, &h);

        h.hover(Some(Hit::Action(1, 1)));
        let tipped = draw(&theme, &text, &h);
        assert_eq!(h.tip.get(), None, "the row shows no tip");
        let tip = tipped.differing_rect(&plain);
        assert!(
            tip.y >= later.bottom() - 1 && tip.height < 2 * cm.text.len(ROW_H),
            "one line under the button: {tip:?} under {later:?}"
        );
        assert!(
            tip.width > later.width,
            "the whole label is wider than its button: {tip:?}"
        );
        let ll = h.list_layout(&cm);
        assert!(
            tip.x >= ll.inner.x && tip.right() <= ll.inner.right(),
            "inside the list: {tip:?}"
        );

        assert!(h.hover(Some(Hit::Action(1, 0))));
        assert!(
            draw(&theme, &text, &h) == plain,
            "Open shows whole on {open:?}, so no tip"
        );
    }

    #[test]
    fn a_long_cut_labels_tip_keeps_inside_a_two_row_list() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        let mut h = cut_button();
        let mut entries = h.entries.clone();
        entries[0].actions[1].1 = "Remind me again tomorrow morning ".repeat(8);
        h.set_entries(entries);
        h.page = 2;
        h.list.select(1, h.page);
        let plain = draw(&theme, &text, &h);
        h.hover(Some(Hit::Action(1, 1)));
        let tip = draw(&theme, &text, &h).differing_rect(&plain);
        let ll = h.list_layout(&cm);
        assert!(
            tip.height > ll.row_h,
            "the label wraps to more than one line: {tip:?}"
        );
        assert!(
            tip.y >= ll.inner.y && tip.bottom() <= ll.inner.bottom(),
            "{tip:?} inside the list's {:?}",
            ll.inner
        );
    }

    #[test]
    fn a_scroll_by_the_keys_or_the_wheel_drops_the_pointed_rows_tip() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let mut h = many(20);
        let entries = (h.entries.iter().cloned())
            .map(|e| Entry {
                body: "a body too long for its row to show\nand a second line".into(),
                ..e
            })
            .collect();
        h.set_entries(entries);
        h.hover(Some(Hit::List(grouplist::Hit::Row(1))));
        h.select(1);
        draw(&theme, &text, &h);
        assert!(h.tip.get().is_some(), "the pointed row's tip shows");
        while h.list.top == 0 {
            assert_eq!(h.key(Key::Down), Event::Redraw);
        }
        draw(&theme, &text, &h);
        assert_eq!(
            h.tip.get().map(|t| t.0),
            h.list.selected,
            "the keys scrolled the row off the pointer: the selection shows its tip"
        );

        h.hover(Some(Hit::List(grouplist::Hit::Row(5))));
        draw(&theme, &text, &h);
        assert!(
            h.tip.get().is_some(),
            "the row now under the pointer shows its tip"
        );
        assert!(h.scroll(1));
        draw(&theme, &text, &h);
        assert_eq!(
            h.tip.get(),
            None,
            "the wheel scrolled the row off the pointer"
        );
    }

    #[test]
    fn near_the_lists_foot_the_tip_goes_over_the_row_inside_the_list() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        let mut h = long_body();
        h.page = 3;
        let ll = h.list_layout(&cm);
        let row = h.row_rect(1, &cm).unwrap();
        let shown = draw(&theme, &text, &h);
        h.hover(None);
        let tip = shown.differing_rect(&draw(&theme, &text, &h));
        assert!(
            tip.bottom() <= ll.inner.bottom(),
            "{tip:?} in {:?}",
            ll.inner
        );
        assert!(
            tip.y < row.y && tip.bottom() > row.bottom(),
            "over the row: {tip:?}, {row:?}"
        );
    }

    #[test]
    fn a_reader_hears_a_notifications_whole_body_and_time() {
        let cm = ControlMetrics::CLASSIC;
        let h = long_body();
        let mut t = crate::access::Tree::window("", (width(&cm), layout(&h, &cm).height));
        access(&h, &cm, &mut t, crate::access::ROOT);
        let row = t.find(
            crate::access::accesskit::Role::ListBoxOption,
            "reprise built",
        );
        let n = t.get(row.expect("the row")).unwrap();
        assert_eq!(
            n.description(),
            Some(
                "reprise built in 3m 12s with a failing test\nSee the log for the test's output., 4:20 PM"
            )
        );
    }

    #[test]
    fn tab_walks_the_check_box_the_list_and_clear_all_and_skips_a_greyed_clear_all() {
        let mut h = sample();
        h.select(2);
        h.dnd = false;
        assert_eq!(
            h.focus(),
            Stop::List,
            "the list has the keyboard as it opens"
        );
        let tab = |h: &mut History, back| {
            h.key(Key::Tab { back });
            h.focus()
        };
        assert_eq!(tab(&mut h, false), Stop::Clear);
        assert_eq!(tab(&mut h, false), Stop::Dnd);
        assert_eq!(tab(&mut h, false), Stop::List);
        assert_eq!(tab(&mut h, true), Stop::Dnd);
        assert_eq!(h.key(Key::Down), Event::None, "arrows stay off the list");
        assert_eq!(h.key(Key::Space), Event::Dnd);
        assert!(h.dnd);
        assert_eq!(tab(&mut h, true), Stop::Clear);
        assert_eq!(h.key(Key::Space), Event::Clear);
        assert_eq!(
            h.focus(),
            Stop::List,
            "Clear All gives the keyboard back as it fires"
        );
        assert_eq!(tab(&mut h, false), Stop::Clear);
        let kept = h.entries.clone();
        h.set_entries(Vec::new());
        assert_eq!(
            h.focus(),
            Stop::List,
            "a greyed Clear All gives the keyboard back"
        );
        h.set_entries(kept);
        assert_eq!(
            h.focus(),
            Stop::List,
            "a new notification leaves the keyboard on the list"
        );
        h.set_entries(Vec::new());
        assert_eq!(tab(&mut h, false), Stop::Dnd);
        assert_eq!(tab(&mut h, true), Stop::List);
    }

    #[test]
    fn the_reader_follows_tab_onto_the_check_box_and_clear_all() {
        let cm = Theme::default().controls();
        let focused = |h: &History| {
            let mut tree = crate::access::Tree::window("", (W, 400));
            let focus = access(h, &cm, &mut tree, crate::access::ROOT);
            tree.get(focus)
                .map(|n| (n.role(), n.label().map(str::to_string)))
        };
        let mut h = sample();
        h.key(Key::Tab { back: true });
        let (role, _) = focused(&h).expect("a node");
        assert_eq!(role, crate::access::accesskit::Role::CheckBox);
        h.key(Key::Tab { back: true });
        assert_eq!(
            focused(&h),
            Some((crate::access::accesskit::Role::Button, Some(clear_label())))
        );
    }

    #[test]
    fn the_list_with_the_keyboard_and_nothing_picked_rings_its_first_row_once_cued() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        let mut h = History::new();
        h.set_entries(sample().entries);
        assert_eq!((h.focus(), h.list.selected), (Stop::List, None));
        let by_pointer = draw(&theme, &text, &h);
        h.cues = Cues::opened(true);
        let by_key = draw(&theme, &text, &h);
        h.key(Key::Tab { back: true });
        let away = draw(&theme, &text, &h);
        let differs = |a: &Canvas, r: Rect| {
            (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| a.get(x, y) != away.get(x, y)))
        };
        let first = h.row_rect(0, &cm).unwrap();
        assert!(
            !differs(&by_pointer, first),
            "opened by the pointer, no row is ringed"
        );
        assert!(
            differs(&by_key, first),
            "opened by key, the first row is ringed"
        );
        for i in 1..h.list.rows.len() {
            assert!(
                !differs(&by_key, h.row_rect(i, &cm).unwrap()),
                "row {i} is not"
            );
        }
        h.key(Key::Tab { back: false });
        assert_eq!(h.key(Key::Down), Event::Redraw);
        assert_eq!(h.list.selected, Some(0), "Down picks the ringed row");
    }

    #[test]
    fn the_ringed_first_heading_answers_its_keys_before_an_arrow_picks_it() {
        let opened = |by_key| {
            let mut h = History::new();
            h.set_entries(sample().entries);
            h.cues = Cues::opened(by_key);
            let app = h.group_at(0).unwrap().to_string();
            (h, app)
        };
        for by_key in [true, false] {
            let (mut h, app) = opened(by_key);
            assert_eq!(h.key(Key::Menu), Event::GroupMenu(app));
            assert_eq!(h.list.selected, Some(0));
        }
        let (mut h, app) = opened(true);
        assert_eq!(h.key(Key::Delete), Event::ClearGroup(app));
        let (mut h, app) = opened(false);
        assert_eq!(h.key(Key::Delete), Event::Redraw, "no ring said which row");
        assert_eq!(h.key(Key::Delete), Event::ClearGroup(app));
        let (mut h, app) = opened(true);
        h.page = 2;
        assert!(h.scroll(1));
        assert_eq!(h.key(Key::Delete), Event::Redraw, "the ring is out of view");
        assert_eq!((h.list.selected, h.list.top), (Some(0), 0));
        assert_eq!(h.key(Key::Delete), Event::ClearGroup(app));
        let mut empty = History::new();
        assert_eq!(empty.key(Key::Menu), Event::None);
    }

    /// The focus boxes on the check box and on Clear All in every look at scale 1 and 2.
    #[test]
    fn the_check_box_and_clear_all_focus_boxes_pin_in_every_look_at_scale_1_and_2() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for scale in [1, 2] {
                let theme = crate::interfaces::theme_for(look).scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let mut h = sample();
                let list = crate::pins::fnv(&draw(&theme, &text, &h));
                for (name, back) in [("dnd", true), ("clear", true)] {
                    h.key(Key::Tab { back });
                    let c = draw(&theme, &text, &h);
                    assert_ne!(crate::pins::fnv(&c), list, "{look:?}@{scale} {name}");
                    got.push((format!("{look:?}@{scale} {name}"), crate::pins::fnv(&c)));
                }
            }
        }
        crate::pins::check("notify_history_focus", &got);
    }

    /// The cut button label's tip in every look at scale 1 and 2.
    #[test]
    fn a_cut_button_labels_tip_pins_in_every_look_at_scale_1_and_2() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let mut h = cut_button();
        h.hover(Some(Hit::Action(1, 1)));
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for scale in [1, 2] {
                let theme = crate::interfaces::theme_for(look).scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let c = draw(&theme, &text, &h);
                got.push((format!("{look:?}@{scale}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("notify_history_button_tip", &got);
    }

    /// The long notice's tip in every look at scale 1 and 2.
    #[test]
    fn the_pointed_notifications_tip_pins_in_every_look_at_scale_1_and_2() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for scale in [1, 2] {
                let theme = crate::interfaces::theme_for(look).scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let c = draw(&theme, &text, &long_body());
                got.push((format!("{look:?}@{scale}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("notify_history_whole", &got);
    }

    #[test]
    fn a_small_work_area_narrows_and_shortens_the_panel_in_every_look() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let room = (720, 300);
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = crate::interfaces::theme_for(look).with_text_size(200);
            let cm = theme.controls();
            let mut roomy = sample();
            roomy.fit((1920, 1080), &cm);
            assert_eq!(layout(&roomy, &cm), layout(&sample(), &cm), "{look:?}");
            let mut h = sample();
            h.fit(room, &cm);
            let lay = layout(&h, &cm);
            assert_eq!(lay.width, room.0, "{look:?}");
            assert!(lay.height <= room.1, "{look:?}: {} tall", lay.height);
            assert!(h.page < h.list.rows.len(), "{look:?}: the list scrolls");
            assert!(lay.clear.right() < lay.width, "{look:?}: Clear All");
            assert!(
                lay.label.right() < lay.width,
                "{look:?}: the check box label"
            );
            let ll = h.list_layout(&cm);
            assert!(ll.scrollbar.is_some(), "{look:?}");
            for i in 0..h.page {
                let row = h.row_rect(i, &cm).unwrap();
                assert!(row.right() <= ll.inner.right(), "{look:?}: row {i}");
                if h.group_at(i).is_some() {
                    let (clear, arrow) = header_parts(row, cm.text);
                    assert!(arrow.x > row.x && clear.right() <= row.right());
                }
            }
            for scale in [1, 2] {
                let theme = theme.scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let c = draw(&theme, &text, &h);
                got.push((format!("{look:?}@{scale}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("notify_history_small_room", &got);
    }

    fn labels(h: &History) -> Vec<&str> {
        h.list.rows.iter().map(Row::label).collect()
    }

    #[test]
    fn the_parts_stack_down_the_panel() {
        let lay = layout(&History::new(), &ControlMetrics::CLASSIC);
        assert_eq!(lay.check, Rect::new(8, 10, 13, 13));
        assert_eq!(lay.label.x, 8 + 13 + 5);
        // Two px of frame each side of ten 25 px rows.
        assert_eq!(lay.list, Rect::new(8, 31, 364, 4 + 10 * 25));
        assert_eq!(
            lay.clear,
            Rect::new(380 - 8 - 75, lay.list.bottom() + 8, 75, 23)
        );
        assert_eq!(lay.height, lay.clear.bottom() + 8);
    }

    /// A header per program, the program with the newest notification
    /// first, each saying how many it holds; a folded group shows its
    /// header alone.
    #[test]
    fn notifications_group_under_their_program_newest_first() {
        let h = sample();
        assert_eq!(
            labels(&h),
            [
                "Mail (2)",
                "3 new messages",
                "Lunch on Friday?",
                "Updates (1)",
                "Updates are ready",
                "Calendar (1)",
            ]
        );
        assert_eq!(h.note_at(1), Some(4));
        assert_eq!(h.note_at(0), None);
        assert_eq!(h.list.trail[0], GROUP_TRAIL);
        assert_eq!(h.list.trail[1], TIME_W);
    }

    fn many(n: u32) -> History {
        let mut h = History::new();
        h.set_entries(
            (0..n)
                .map(|i| Entry {
                    id: i,
                    key: "mail".into(),
                    app: "Mail".into(),
                    icon: None,
                    message: format!("note {i}"),
                    time: "1:00 PM".into(),
                    live: true,
                    replied: false,
                    body: String::new(),
                    actions: Vec::new(),
                })
                .collect(),
        );
        h
    }

    #[test]
    fn the_lists_thumb_dragged_to_the_bars_end_shows_the_last_row_and_the_release_lets_go() {
        let cm = ControlMetrics::CLASSIC;
        let mut h = many(30);
        let last = h.list.rows.len() - ROWS as usize;
        let sb = h.list_layout(&cm).scrollbar.unwrap();
        let (x, y) = (sb.x + 3, sb.y + sb.width + 2);
        let press = hit(&h, x, y, &cm);
        assert!(
            matches!(
                press,
                Hit::List(grouplist::Hit::Bar(crate::classic::widgets::BarHit::Thumb(
                    _
                )))
            ),
            "{press:?}"
        );
        h.press(press);
        assert!(h.holding());
        assert!(
            h.drag(x + 200, sb.bottom() + 40, &cm),
            "off the bar it still steers"
        );
        assert_eq!(h.list.top, last, "the last row shows");
        assert_eq!(h.release(hit(&h, x, y, &cm)), Event::None);
        assert!(!h.holding());
        assert!(!h.drag(x, y, &cm), "released: the list stays");
        assert_eq!(h.list.top, last);
    }

    #[test]
    fn a_held_arrow_of_the_list_steps_on_the_hosts_ticks() {
        let cm = ControlMetrics::CLASSIC;
        let mut h = many(30);
        let sb = h.list_layout(&cm).scrollbar.unwrap();
        let down = hit(&h, sb.x + 3, sb.bottom() - 3, &cm);
        assert_eq!(
            down,
            Hit::List(grouplist::Hit::Bar(
                crate::classic::widgets::BarHit::Forward
            ))
        );
        assert_eq!(h.press(down), Event::Redraw);
        assert_eq!(h.list.top, 1);
        let t0 = Instant::now();
        assert!(!h.tick(t0));
        assert!(h.tick(t0 + crate::controls::scrollbar::REPEAT_AFTER));
        assert_eq!(h.list.top, 2);
        assert!(h.cancel_press() || !h.holding());
        assert!(!h.holding());
    }

    #[test]
    fn a_program_with_no_name_groups_as_other() {
        let mut h = History::new();
        h.set_entries(vec![Entry {
            id: 1,
            key: String::new(),
            app: String::new(),
            icon: None,
            message: "Hi".into(),
            time: "1:00 PM".into(),
            live: true,
            replied: false,
            body: String::new(),
            actions: Vec::new(),
        }]);
        assert_eq!(labels(&h), ["Other (1)", "Hi"]);
    }

    /// A press on a header folds its group and another opens it; Left
    /// folds from any row in it, Right opens, and the selection rests on
    /// the header.
    #[test]
    fn headers_fold_and_open_their_groups() {
        let mut h = sample();
        assert_eq!(h.press(Hit::List(grouplist::Hit::Row(0))), Event::Redraw);
        assert_eq!(
            labels(&h)[..3],
            ["Mail (2)", "Updates (1)", "Updates are ready"]
        );
        assert_eq!(h.list.selected, Some(0));
        h.press(Hit::List(grouplist::Hit::Row(0)));
        assert_eq!(labels(&h).len(), 6, "open again");
        h.list.select(2, ROWS as usize);
        assert_eq!(h.key(Key::Left), Event::Redraw);
        assert_eq!((labels(&h).len(), h.list.selected), (4, Some(0)));
        assert_eq!(h.key(Key::Right), Event::Redraw);
        assert_eq!(labels(&h).len(), 6);
        h.list.select(5, ROWS as usize);
        assert_eq!(h.key(Key::Enter), Event::Redraw, "Enter opens Calendar");
        assert_eq!(labels(&h).last(), Some(&"Stand-up in 5 minutes"));
    }

    #[test]
    fn enter_runs_a_live_notification_and_delete_dismisses() {
        let mut h = sample();
        assert_eq!(h.key(Key::Enter), Event::Invoke(4));
        assert_eq!(h.key(Key::Delete), Event::Dismiss(4));
        assert_eq!(
            h.key(Key::Menu),
            Event::Menu(4),
            "the Menu key opens its actions"
        );
        assert_eq!(h.key(Key::Up), Event::Redraw);
        assert_eq!(h.key(Key::Delete), Event::ClearGroup("Mail".into()));
        let mut dead = sample();
        dead.reveal("Calendar");
        assert_eq!(dead.list.selected, Some(6));
        assert_eq!(dead.key(Key::Enter), Event::None, "not live");
        assert_eq!(dead.key(Key::Escape), Event::Close);
    }

    #[test]
    fn revealing_a_note_opens_its_folded_group_and_selects_it_under_its_header() {
        let mut h = sample();
        h.press(Hit::List(grouplist::Hit::Row(0)));
        assert_eq!(labels(&h).len(), 4, "Mail folded");
        h.reveal_note(2);
        assert_eq!(labels(&h)[2], "Lunch on Friday?");
        assert_eq!((h.list.selected, h.list.top), (Some(2), 0));
        h.reveal_note(1);
        assert_eq!(labels(&h)[6], "Stand-up in 5 minutes", "Calendar opens");
        assert_eq!(h.list.selected, Some(6));
        h.reveal_note(u32::MAX);
        assert_eq!(h.list.selected, Some(6), "an id it lacks moves nothing");
    }

    #[test]
    fn the_menu_key_on_a_header_opens_its_programs_menu() {
        let mut h = sample();
        h.list.select(3, ROWS as usize);
        assert_eq!(h.group_at(3), Some("Updates"));
        assert_eq!(h.group_at(4), None, "a notification row");
        assert_eq!(h.key(Key::Menu), Event::GroupMenu("Updates".into()));
    }

    #[test]
    fn programs_group_by_key_under_the_newest_name() {
        let entry = |id, key: &str, app: &str| Entry {
            id,
            key: key.into(),
            app: app.into(),
            icon: None,
            message: format!("m{id}"),
            time: String::new(),
            live: true,
            replied: false,
            body: String::new(),
            actions: Vec::new(),
        };
        let mut h = History::new();
        h.set_entries(vec![
            entry(3, "org.example.Mail", "Mail"),
            entry(2, "mail", "Mail"),
            entry(1, "org.example.Mail", "Old Mail"),
        ]);
        assert_eq!(labels(&h), ["Mail (2)", "m3", "m1", "Mail (1)", "m2"]);
        assert_eq!(h.group_at(3), Some("mail"));
    }

    /// A group's Clear holds down on the press and clears that program
    /// on the release over it; dragged off, it does nothing.
    #[test]
    fn a_groups_clear_acts_on_the_release_over_it() {
        let cm = ControlMetrics::CLASSIC;
        let mut h = sample();
        let ll = h.list_layout(&cm);
        let row = grouplist::row_rect(&h.list, &ll, 3).unwrap();
        let (clear, _) = header_parts(row, TextUnits::ONE);
        assert_eq!(clear, Rect::new(row.right() - 46, row.y + 1, 44, 23));
        let at = hit(&h, clear.x + 5, clear.y + 5, &cm);
        assert_eq!(at, Hit::GroupClear(3));
        assert_eq!(h.press(at), Event::Redraw);
        assert!(h.holding());
        assert_eq!(h.release(at), Event::ClearGroup("Updates".into()));
        h.press(at);
        assert!(h.motion(Hit::Panel));
        assert_eq!(h.release(Hit::Panel), Event::Redraw, "released off it");
        assert_eq!(
            hit(&h, row.x + 30, row.y + 5, &cm),
            Hit::List(grouplist::Hit::Row(3)),
            "the header's name is its row"
        );
    }

    #[test]
    fn new_entries_keep_the_selection_on_its_notification() {
        let mut h = sample();
        h.list.select(2, ROWS as usize);
        let mut entries = h.entries.clone();
        entries.insert(
            0,
            Entry {
                id: 5,
                key: "Chat".into(),
                app: "Chat".into(),
                icon: None,
                message: "Hey".into(),
                time: "4:20 PM".into(),
                live: true,
                replied: false,
                body: String::new(),
                actions: Vec::new(),
            },
        );
        h.set_entries(entries);
        assert_eq!(h.note_at(h.list.selected.unwrap()), Some(2));
        h.set_entries(Vec::new());
        assert_eq!(h.list.selected, None);
    }

    fn note(id: u32, app: &str) -> Entry {
        Entry {
            id,
            key: app.into(),
            app: app.into(),
            icon: None,
            message: format!("{app} {id}"),
            time: "1:00 PM".into(),
            live: true,
            replied: false,
            body: String::new(),
            actions: Vec::new(),
        }
    }

    fn in_view(h: &History) -> Vec<&str> {
        labels(h)[h.list.top..]
            .iter()
            .take(h.page)
            .copied()
            .collect()
    }

    #[test]
    fn a_program_arriving_above_a_scrolled_list_keeps_the_rows_in_view() {
        let mut h = History::new();
        h.set_entries((0..30).rev().map(|i| note(i, "Mail")).collect());
        assert_eq!(h.key(Key::End), Event::Redraw);
        let (shown, picked) = (
            in_view(&h).join("|"),
            h.list.selected.and_then(|i| h.note_at(i)),
        );
        let mut entries = h.entries.clone();
        entries.insert(0, note(100, "Chat"));
        h.set_entries(entries);
        assert_eq!(labels(&h)[0], "Chat (1)");
        assert_eq!(in_view(&h).join("|"), shown);
        assert_eq!(h.list.selected.and_then(|i| h.note_at(i)), picked);
    }

    #[test]
    fn a_list_at_its_top_shows_a_program_arriving_above() {
        let mut h = History::new();
        h.set_entries((0..30).rev().map(|i| note(i, "Mail")).collect());
        let mut entries = h.entries.clone();
        entries.insert(0, note(100, "Chat"));
        h.set_entries(entries);
        assert_eq!(h.list.top, 0);
        assert_eq!(in_view(&h)[..2], ["Chat (1)", "Chat 100"]);
    }

    #[test]
    fn a_notification_pushing_the_selected_row_down_scrolls_it_back_into_view() {
        let mut h = History::new();
        h.set_entries((0..30).rev().map(|i| note(i, "Mail")).collect());
        let last = h.page - 1;
        h.list.select(last, h.page);
        let picked = h.note_at(last);
        let mut entries = h.entries.clone();
        entries.insert(0, note(100, "Chat"));
        h.set_entries(entries);
        let i = h.list.selected.unwrap();
        assert_eq!(h.note_at(i), picked);
        assert!(
            (h.list.top..h.list.top + h.page).contains(&i),
            "row {i} shows from {}",
            h.list.top
        );
    }

    /// Clearing the selected program's group moves the selection to the next
    /// group's header, after the last group to the previous one's, scrolled
    /// into view; with nothing left there is none.
    #[test]
    fn clearing_the_selected_group_selects_the_next_header() {
        let without = |h: &History, app: &str| -> Vec<Entry> {
            h.entries.iter().filter(|e| e.key != app).cloned().collect()
        };
        let mut h = sample();
        h.list.select(2, ROWS as usize);
        h.set_entries(without(&h, "Mail"));
        assert_eq!(labels(&h)[0], "Updates (1)");
        assert_eq!(h.list.selected, Some(0), "the next group's header");

        let mut h = sample();
        h.list.select(5, ROWS as usize);
        h.set_entries(without(&h, "Calendar"));
        assert_eq!(
            h.list.selected,
            Some(3),
            "Updates' header, the group before"
        );

        let mut h = History::new();
        let entries: Vec<Entry> = (0..24)
            .map(|i| Entry {
                id: 100 - i,
                key: if i < 15 { "Chat" } else { "Mail" }.into(),
                app: if i < 15 { "Chat" } else { "Mail" }.into(),
                icon: None,
                message: format!("m{i}"),
                time: String::new(),
                live: true,
                replied: false,
                body: String::new(),
                actions: Vec::new(),
            })
            .collect();
        h.set_entries(entries);
        h.list.select(20, ROWS as usize);
        assert_eq!(h.list.top, 11);
        h.set_entries(without(&h, "Mail"));
        assert_eq!(h.list.selected, Some(0), "Chat's header");
        assert_eq!(h.list.top, 0, "scrolled to it");

        let mut h = sample();
        h.list.select(1, ROWS as usize);
        h.set_entries(Vec::new());
        assert_eq!(h.list.selected, None);
    }

    #[test]
    fn reveal_opens_the_group_and_picks_its_newest() {
        let mut h = sample();
        h.reveal("Calendar");
        assert_eq!(h.note_at(h.list.selected.unwrap()), Some(1));
        assert!(h.list.top <= 5, "its header in view");
    }

    #[test]
    fn clear_all_only_holds_down_with_rows_to_clear() {
        let mut h = sample();
        assert_eq!(h.press(Hit::Clear), Event::Redraw);
        assert!(h.holding());
        assert_eq!(h.release(Hit::Clear), Event::Clear);
        let mut empty = History::new();
        assert_eq!(empty.press(Hit::Clear), Event::None);
        assert!(!empty.holding());
    }

    /// The check box flips on the release over it, as Clear All acts: a
    /// release after dragging off leaves it, and back on it arms again.
    #[test]
    fn do_not_disturb_flips_on_the_release_over_it() {
        let mut h = History::new();
        assert_eq!(h.press(Hit::Dnd), Event::Redraw, "the press holds it");
        assert_eq!(h.pointer.of(Held::Dnd), Interaction::Pressed);
        assert!(!h.dnd, "the press waits for the release");
        assert_eq!(h.release(Hit::Dnd), Event::Dnd);
        assert!(h.dnd);
        assert_eq!(h.pointer.of(Held::Dnd), Interaction::Idle, "nothing lit");
        h.press(Hit::Dnd);
        assert!(h.motion(Hit::Panel), "dragged off");
        assert_eq!(h.release(Hit::Panel), Event::Redraw);
        assert!(h.dnd, "released off it, unchanged");
        h.press(Hit::Dnd);
        assert!(h.cancel_press());
        assert_eq!(h.release(Hit::Dnd), Event::None, "a cancelled press");
        assert!(h.dnd);
    }

    /// Under Blue the Do not disturb box stays 13 px and its label starts
    /// 16 px in from the box's left edge.
    #[test]
    fn a_blue_do_not_disturb_label_starts_16_px_in() {
        let blue = crate::interfaces::theme_for(crate::interface::Interface::Blue);
        let cm = blue.look.controls_at_100();
        let lay = layout(&History::new(), &cm);
        assert_eq!(lay.check, Rect::new(8, 10, 13, 13));
        assert_eq!(lay.label.x, 8 + 16);
    }

    /// The panel's pixels: a ticked box, an open group's down arrow and a
    /// folded one's right arrow in button text, each header's Clear a
    /// raised button, a grey time right-aligned on a notification's row
    /// and the selected notification's highlight.
    #[test]
    fn the_panel_draws_its_groups() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let h = sample();
        let c = draw(&theme, &text, &h);
        let lay = layout(&History::new(), &ControlMetrics::CLASSIC);
        let cs = &theme.colors;
        assert_eq!((c.width as i32, c.height as i32), (W, lay.height));
        assert_eq!(c.get(5, 1), cs.button_hilight.argb(), "the raised edge");
        let b = lay.check;
        assert!((b.x + 3..b.x + 10).any(|x| c.get(x, b.y + 7) == cs.window_text.argb()));
        let ll = h.list_layout(&ControlMetrics::CLASSIC);
        let row = |i| grouplist::row_rect(&h.list, &ll, i).unwrap();
        let ink = cs.button_text.argb();
        // Mail's arrow points down: rows of 7, 5, 3, 1, centred in the row.
        let (clear, arrow) = header_parts(row(0), TextUnits::ONE);
        let (ax, ay) = (arrow.x + 2, arrow.y + (ROW_H - 4) / 2);
        assert!(
            (0..7).all(|i| c.get(ax + i, ay) == ink),
            "the down arrow's top row"
        );
        assert_eq!(c.get(ax + 3, ay + 3), ink);
        assert_ne!(c.get(ax, ay + 3), ink);
        // Calendar's, folded, points right: its first column 7 tall.
        let (_, folded) = header_parts(row(5), TextUnits::ONE);
        let fx = folded.x + (ARROW_CELL - 4) / 2;
        let fy = folded.y + (ROW_H - 7) / 2;
        assert!(
            (0..7).all(|i| c.get(fx, fy + i) == ink),
            "the right arrow's first column"
        );
        assert_ne!(c.get(fx + 3, fy), ink);
        // The Clear button: a white top edge, its label's ink inside.
        assert_eq!(c.get(clear.x + 5, clear.y), cs.button_hilight.argb());
        assert!(
            (clear.x..clear.right()).any(|x| (clear.y..clear.bottom()).any(|y| c.get(x, y) == ink))
        );
        // The selected notification (row 1) wears the highlight and shows its buttons where its
        // time was; the next one's time stays grey on white to the right.
        let r1 = row(1);
        assert_eq!(c.get(r1.x + 44, r1.y + 2), cs.hilight.argb());
        let read = h.buttons(1, &ControlMetrics::CLASSIC)[1];
        assert_eq!(c.get(read.x + 5, read.y), cs.button_hilight.argb());
        let r2 = row(2);
        let time = Rect::new(r2.right() - TIME_W, r2.y, TIME_W - TIME_INSET, ROW_H);
        let grey = cs.gray_text.argb();
        let xs: Vec<i32> = (time.x..r2.right())
            .filter(|&x| (time.y..time.bottom()).any(|y| c.get(x, y) == grey))
            .collect();
        // The advance ends at the column's right edge; the last glyph's
        // side bearing leaves a pixel or two.
        let last = xs.last().copied().unwrap_or(0);
        assert!(
            (time.right() - 3..time.right()).contains(&last),
            "right-aligned: {last}"
        );
        assert_eq!(c.get(r2.right() - 2, r2.y + 2), cs.window.argb());
    }

    #[test]
    fn a_replied_notification_says_so_ahead_of_its_time() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let h = sample();
        let c = draw(&theme, &text, &h);
        let ll = h.list_layout(&ControlMetrics::CLASSIC);
        let r2 = grouplist::row_rect(&h.list, &ll, 2).unwrap();
        assert_eq!(labels(&h)[2], "Lunch on Friday?");
        let grey = theme.colors.gray_text.argb();
        let inked =
            |x0: i32, x1: i32| (x0..x1).any(|x| (r2.y..r2.bottom()).any(|y| c.get(x, y) == grey));
        let label = text.measure("Replied, 12:59 PM", false, theme.fonts.size_px);
        assert!(
            label <= REPLIED_TIME_W - TIME_INSET,
            "the column fits: {label}"
        );
        assert!(
            inked(r2.right() - REPLIED_TIME_W, r2.right() - TIME_W),
            "grey left of the plain time column"
        );
        assert!(!inked(r2.x, r2.right() - REPLIED_TIME_W));
        assert_eq!(
            h.list.trail[2], REPLIED_TIME_W,
            "the message stays clear of the label"
        );
        assert_eq!(h.list.trail[1], TIME_W);
    }

    /// Blue and Glass draw the panel through their own button and check
    /// box parts; the rows sit where Classic's do.
    #[test]
    fn every_interface_draws_the_panel() {
        use crate::interface::Interface;
        let text = TextRenderer::load(&FontConfig::default());
        for iface in [Interface::Blue, Interface::Glass] {
            let theme = crate::interfaces::theme_for(iface);
            let c = draw(&theme, &text, &sample());
            let cm = theme.look.controls_at_100();
            let lay = layout(&History::new(), &cm);
            let m = flyout::margin(&theme);
            assert_eq!(
                (c.width as i32, c.height as i32),
                (width(&cm) + m.left + m.right, lay.height + m.top + m.bottom),
                "{iface:?}"
            );
            let h = sample();
            let ll = h.list_layout(&cm);
            let r1 = grouplist::row_rect(&h.list, &ll, 1).unwrap();
            assert_eq!(
                c.get(m.left + r1.x + 44, m.top + r1.y + 2),
                theme.colors.hilight.argb(),
                "{iface:?}: the selected notification"
            );
        }
    }

    #[test]
    fn under_glass_the_panel_is_a_flyout_with_its_contents_6_px_further_in() {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
        let text = TextRenderer::load(&FontConfig::default());
        let cm = theme.look.controls_at_100();
        let c = draw(&theme, &text, &sample());
        let lay = layout(&History::new(), &cm);
        let classic = layout(
            &History::new(),
            &ControlMetrics {
                flyout_border: 2,
                ..cm
            },
        );
        assert_eq!(width(&cm), 392);
        assert_eq!(lay.height, classic.height + 12);
        assert_eq!(lay.list.x, classic.list.x + 6);
        assert_eq!(lay.list.width, classic.list.width);
        assert_eq!(lay.clear.x, classic.clear.x + 6);
        let m = crate::flyout::margin(&theme);
        assert_eq!(
            (c.width as i32, c.height as i32),
            (392 + m.left + m.right, lay.height + m.top + m.bottom),
            "the panel and its shadow"
        );
        // White inside the border, between it and the list.
        assert_eq!(c.get(m.left + 9, m.top + lay.list.y + 20), 0xFFFF_FFFF);
        assert!(
            c.get(m.left + 3, m.top + 100) >> 24 < 0xFF,
            "the glass border"
        );
    }

    /// Writes target/notifyhistory-preview.png for a visual check.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_notify_history() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        crate::raster::write_preview(&draw(&theme, &text, &sample()), "notifyhistory-preview.png");
        crate::raster::write_preview(
            &draw(&theme, &text, &History::new()),
            "notifyhistory-empty-preview.png",
        );
    }

    #[test]
    fn a_timed_do_not_disturb_says_until_when_while_on() {
        let mut h = History::new();
        h.dnd_until = Some("09:00".into());
        assert_eq!(dnd_label(&h), "Do not disturb", "off, the time goes unsaid");
        h.dnd = true;
        assert_eq!(dnd_label(&h), "Do not disturb until 09:00");
        let text = TextRenderer::load(&FontConfig::default());
        let px = Theme::default().fonts.size_px;
        h.dnd_until = Some("12:59 PM".into());
        let cm = ControlMetrics::CLASSIC;
        assert!(
            text.measure(&dnd_label(&h), false, px) <= layout(&History::new(), &cm).label.width,
            "the label holds a 12-hour time"
        );
        let mut tree = crate::access::Tree::window("", (W, layout(&History::new(), &cm).height));
        access(&h, &cm, &mut tree, crate::access::ROOT);
        let root = tree.get(crate::access::ROOT).unwrap().children().to_vec();
        assert_eq!(
            tree.get(root[0]).unwrap().label(),
            Some("Do not disturb until 12:59 PM")
        );
    }

    #[test]
    fn the_panel_tree_groups_its_rows_under_headers() {
        use crate::access::accesskit::{Action, Role, Toggled};
        let h = sample();
        let cm = ControlMetrics::CLASSIC;
        let mut tree = crate::access::Tree::window("", (W, layout(&History::new(), &cm).height));
        let focus = access(&h, &cm, &mut tree, crate::access::ROOT);
        let root = tree.get(crate::access::ROOT).unwrap().children().to_vec();
        let dnd = tree.get(root[0]).unwrap();
        assert_eq!(
            (dnd.role(), dnd.label(), dnd.toggled()),
            (Role::CheckBox, Some("Do not disturb"), Some(Toggled::True))
        );
        let clear_all = tree.get(root[2]).unwrap();
        assert_eq!(
            (clear_all.role(), clear_all.label()),
            (Role::Button, Some("Clear All"))
        );
        assert!(!clear_all.is_disabled());
        assert_eq!(tree.get(root[1]).unwrap().label(), Some("Notifications"));
        let rows = tree.get(root[1]).unwrap().children().to_vec();
        assert_eq!(rows.len(), 6);
        let mail = tree.get(rows[0]).unwrap();
        assert_eq!(
            (mail.label(), mail.is_expanded()),
            (Some("Mail (2)"), Some(true))
        );
        let clear = tree.get(mail.children()[0]).unwrap();
        assert_eq!((clear.role(), clear.label()), (Role::Button, Some("Clear")));
        let ll = h.list_layout(&cm);
        let row = grouplist::row_rect(&h.list, &ll, 0).unwrap();
        assert_eq!(
            clear.bounds(),
            Some(crate::access::bounds(header_parts(row, TextUnits::ONE).0))
        );
        let calendar = tree.get(rows[5]).unwrap();
        assert_eq!(calendar.is_expanded(), Some(false), "Calendar is folded");
        assert_eq!(calendar.description(), Some("collapsed"));
        assert_eq!(mail.description(), None, "an open group says nothing");
        assert_eq!(focus, rows[1], "the selected notification");
        let note = tree.get(rows[1]).unwrap();
        assert_eq!(note.label(), Some("3 new messages"));
        assert_eq!(note.description(), Some("4:12 PM"));
        let replied = tree.get(rows[2]).unwrap();
        assert_eq!(replied.description(), Some("Replied, 1:05 PM"));
        assert!(note.supports_action(Action::ShowContextMenu));
        assert!(note.supports_action(Action::Focus) && note.supports_action(Action::Click));
        assert!(
            mail.supports_action(Action::ShowContextMenu),
            "a header has its program's menu"
        );
    }

    #[test]
    fn an_empty_panel_says_so_and_greys_clear_all() {
        let h = History::new();
        let cm = ControlMetrics::CLASSIC;
        let mut tree = crate::access::Tree::window("", (W, layout(&History::new(), &cm).height));
        let focus = access(&h, &cm, &mut tree, crate::access::ROOT);
        let list = tree.get(focus).unwrap();
        let empty = tree.get(list.children()[0]).unwrap();
        assert_eq!(empty.value(), Some("No notifications"));
        let root = tree.get(crate::access::ROOT).unwrap().children().to_vec();
        assert!(tree.get(root[2]).unwrap().is_disabled());
    }

    #[test]
    fn select_moves_to_a_header_without_folding_it() {
        let mut h = sample();
        assert!(h.select(0));
        assert_eq!((h.list.selected, labels(&h).len()), (Some(0), 6));
        assert!(!h.select(0), "already there");
    }

    /// The sample with a Snooze button on the replied Mail note, which is not selected.
    fn snoozable() -> History {
        let mut h = sample();
        let mut entries = h.entries.clone();
        entries[2].actions = vec![("snooze".into(), "Snooze".into())];
        h.set_entries(entries);
        h
    }

    #[test]
    fn the_selected_and_the_pointed_notification_show_their_action_buttons_and_a_release_runs_one()
    {
        let cm = Theme::default().controls();
        let mut h = snoozable();
        assert_eq!(h.list.selected, Some(1));
        assert_eq!(h.buttons(1, &cm).len(), 2, "the selected row's two");
        assert!(
            h.buttons(2, &cm).is_empty(),
            "none on a row neither picked nor pointed"
        );
        let row = h.row_rect(2, &cm).unwrap();
        assert!(h.hover(Some(hit(&h, row.x + 30, row.y + 4, &cm))));
        let snooze = h.buttons(2, &cm);
        assert_eq!(snooze.len(), 1, "the pointed row's one");
        let b = snooze[0];
        assert_eq!(b.right(), row.right() - GROUP_CLEAR_INSET);
        assert_eq!((b.y, b.height), (row.y + 1, row.height - 2));
        let on = hit(&h, b.x + 2, b.y + 2, &cm);
        assert_eq!(on, Hit::Action(2, 0));
        h.hover(Some(on));
        assert_eq!(
            h.pointed(),
            Some(2),
            "the pointer on the button still rests on its row"
        );
        let ll = h.list_layout(&cm);
        let label = grouplist::label_rect(&h.drawn_list(&cm), &ll, &[], 2).unwrap();
        assert!(label.right() < b.x, "the message stops short of the button");

        h.press(on);
        assert_eq!(
            h.list.selected,
            Some(2),
            "the press selects the button's row"
        );
        assert_eq!(h.focus(), Stop::Action(0));
        assert_eq!(
            h.release(on),
            Event::Action {
                id: 2,
                key: "snooze".into()
            }
        );
        h.press(on);
        assert_eq!(
            h.release(Hit::Panel),
            Event::Redraw,
            "a release off it runs nothing"
        );
    }

    #[test]
    fn a_row_shows_three_buttons_at_most_and_keeps_two_fifths_of_its_width_for_the_text() {
        let row = Rect::new(10, 0, 300, 18);
        let (b, trail) = action_parts(row, 3, TextUnits::ONE);
        assert!(trail <= 300 * 3 / 5, "trail {trail}");
        assert!(b[0].x >= row.right() - trail, "inside the trail");
        assert_eq!(b[1].x - b[0].right(), ROW_BUTTON_GAP);
        assert!(b.iter().all(|r| r.width == b[0].width), "equal widths");
        let (b, _) = action_parts(Rect::new(0, 0, 760, 36), 2, TextUnits::new(22, 11));
        assert_eq!(
            b[0].width,
            2 * ROW_BUTTON_W,
            "a roomy row's buttons grow with the text"
        );

        let cm = Theme::default().controls();
        let mut h = sample();
        let mut entries = h.entries.clone();
        entries[0].actions = (0..5)
            .map(|k| (format!("k{k}"), format!("Do {k}")))
            .collect();
        h.set_entries(entries);
        assert_eq!(h.buttons(1, &cm).len(), ROW_BUTTONS);
    }

    #[test]
    fn tab_stops_on_the_selected_notifications_buttons_and_enter_runs_the_one_with_the_keyboard() {
        let cm = Theme::default().controls();
        let focused = |h: &History| {
            let mut tree = crate::access::Tree::window("", (W, 400));
            let focus = access(h, &cm, &mut tree, crate::access::ROOT);
            tree.get(focus)
                .map(|n| (n.role(), n.label().map(str::to_string)))
        };
        let mut h = sample();
        let tab = |h: &mut History, back| {
            h.key(Key::Tab { back });
            h.focus()
        };
        assert_eq!(tab(&mut h, false), Stop::Action(0));
        assert_eq!(tab(&mut h, false), Stop::Action(1));
        assert_eq!(
            focused(&h),
            Some((
                crate::access::accesskit::Role::Button,
                Some("Archive".into())
            ))
        );
        assert_eq!(tab(&mut h, false), Stop::Clear);
        assert_eq!(tab(&mut h, true), Stop::Action(1));
        assert_eq!(h.key(Key::Down), Event::None, "arrows stay off the list");
        assert_eq!(
            h.key(Key::Menu),
            Event::Menu(4),
            "the Menu key lists them all"
        );
        assert_eq!(
            h.key(Key::Enter),
            Event::Action {
                id: 4,
                key: "archive".into()
            }
        );
        let mut entries = h.entries.clone();
        entries[0].actions.clear();
        h.set_entries(entries);
        assert_eq!(
            h.focus(),
            Stop::List,
            "buttons gone, the list takes the keyboard back"
        );
        assert_eq!(tab(&mut h, false), Stop::Clear);
    }

    #[test]
    fn the_buttons_of_a_selected_row_scrolled_out_of_view_take_no_keys() {
        let mut h = sample();
        h.page = 2;
        h.list.select(1, h.page);
        assert_eq!(h.note_at(1), Some(4), "the mail notice with two buttons");
        h.key(Key::Tab { back: false });
        assert_eq!(
            h.focus(),
            Stop::Action(0),
            "in view, Tab reaches its buttons"
        );
        assert!(h.scroll(3), "the wheel scrolls the row away");
        assert_eq!(
            h.focus(),
            Stop::List,
            "the list takes the keyboard back as the row scrolls away"
        );
        assert_eq!(
            h.key(Key::Enter),
            Event::Invoke(4),
            "the list takes Enter for its selected row"
        );
        assert_eq!(h.focus(), Stop::List);
        h.key(Key::Tab { back: false });
        assert_eq!(h.focus(), Stop::Clear, "Tab passes over the buttons");
        h.key(Key::Tab { back: true });
        assert_eq!(h.focus(), Stop::List, "and so does a Tab back");
    }

    #[test]
    fn action_buttons_pin_in_every_look_at_scale_1_and_2() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for scale in [1, 2] {
                let theme = crate::interfaces::theme_for(look).scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let mut h = snoozable();
                h.hover(Some(Hit::List(grouplist::Hit::Row(2))));
                h.key(Key::Tab { back: false });
                let c = draw(&theme, &text, &h);
                got.push((format!("{look:?}@{scale} focused"), crate::pins::fnv(&c)));
                h.press(Hit::Action(2, 0));
                let c = draw(&theme, &text, &h);
                got.push((format!("{look:?}@{scale} pressed"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("notify_history_actions", &got);
    }

    #[test]
    fn an_action_button_is_a_push_buttons_height_and_holds_its_label_in_every_look_and_size() {
        use crate::interface::Interface;
        crate::pins::fonts();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for size in [100, 150, 200] {
                let theme = crate::interfaces::theme_for(look).with_text_size(size);
                let (cm, px) = (theme.controls(), theme.fonts.size_px);
                let text = TextRenderer::load(&theme.fonts);
                let h = snoozable();
                let b = h.buttons(1, &cm)[0];
                assert_eq!(b.height, cm.text.len(BUTTON_H), "{look:?} {size}%");
                let row = h.row_rect(1, &cm).unwrap();
                assert!(b.y > row.y && b.bottom() < row.bottom(), "inside its row");
                let bottom = text.line_bottom(b, false, px).expect("a line");
                let top = bottom - text.line_box(Rect::new(0, 0, 1, 1), false, px).height;
                assert!(
                    top >= b.y + 2 && bottom <= b.bottom() - 2,
                    "{look:?} {size}%: rows {top}..{bottom} in button {b:?}"
                );
            }
        }
    }
}
