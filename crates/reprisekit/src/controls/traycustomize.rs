//! The tray's Customize Notifications dialog: the tray items in two groups (registered now, then
//! past ones that still carry a choice), each with its icon, name and behaviour. The selected row's
//! behaviour cell turns into a combo box. The same dialog lists the system icons
//! ([`List::System`]), each On or Off. The host lists the entries and acts on [`Event`].
//!
//! Classic is a dialog, Glass a settings page; the sizes are in `geometry`. A page wider or taller
//! than the room its host has ([`TrayCustomize::fit`]) narrows its list and wraps its text, then
//! stacks each row's combo under its name, and scrolls above the button band; Classic's list grows
//! shorter.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::classic::widgets::BarHit;
use crate::controls::combo::{self, Combo};
use crate::controls::metrics::ControlMetrics;
use crate::controls::scrollbar::{PageScroll, ThumbDrag};
use crate::icon::IconSource;
use crate::pointer::Pointer;
use crate::theme::Theme;
use geometry::{CLASSIC, GLASS, Geometry};

mod access_tree;
mod draw;
mod geometry;
mod input;
mod layout;
pub use layout::Layout;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Behaviour {
    /// Behind the ^ cell while the item's status is Passive, on the bar otherwise.
    #[default]
    Auto,
    /// Behind the ^ cell whatever its status; its balloons still show.
    Hide,
    /// On the bar whatever its status.
    Show,
    /// Behind the ^ cell, and its balloons do not show.
    Mute,
}

impl Behaviour {
    /// Whether an item whose status is `passive` waits behind the ^ cell.
    pub fn hidden(self, passive: bool) -> bool {
        match self {
            Behaviour::Auto => passive,
            Behaviour::Show => false,
            Behaviour::Hide | Behaviour::Mute => true,
        }
    }

    pub fn balloons(self) -> bool {
        self != Behaviour::Mute
    }
}

/// `Classic` is Blue's too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wording {
    Classic,
    Glass,
}

impl Wording {
    pub fn of(theme: &Theme) -> Wording {
        if theme.glass().is_some() {
            Wording::Glass
        } else {
            Wording::Classic
        }
    }

    fn geometry(self) -> &'static Geometry {
        match self {
            Wording::Classic => &CLASSIC,
            Wording::Glass => &GLASS,
        }
    }
}

/// Of the system icons ([`crate::trayart::SystemIcon`]), `Show` stands for On and `Hide` for Off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum List {
    #[default]
    Items,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Words {
    pub wording: Wording,
    pub list: List,
}

impl Words {
    pub fn choices(self) -> &'static [Behaviour] {
        match (self.list, self.wording) {
            (List::System, _) => &[Behaviour::Show, Behaviour::Hide],
            (List::Items, Wording::Classic) => &[
                Behaviour::Auto,
                Behaviour::Hide,
                Behaviour::Show,
                Behaviour::Mute,
            ],
            (List::Items, Wording::Glass) => &[Behaviour::Show, Behaviour::Mute, Behaviour::Hide],
        }
    }

    /// Glass has no row of its own for Auto and shows what the status does now.
    pub fn index(self, b: Behaviour, passive: bool) -> usize {
        let shown = match (self.list, self.wording, b) {
            (List::Items, Wording::Glass, Behaviour::Auto) if passive => Behaviour::Hide,
            (List::Items, Wording::Glass, Behaviour::Auto) => Behaviour::Show,
            (_, _, b) => b,
        };
        self.choices().iter().position(|&c| c == shown).unwrap_or(0)
    }

    pub fn label(self, b: Behaviour) -> String {
        match (self.list, self.wording, b) {
            (List::System, _, Behaviour::Hide) => tr!("traycustomize-off"),
            (List::System, ..) => tr!("traycustomize-on"),
            (List::Items, Wording::Classic, Behaviour::Auto) => tr!("traycustomize-classic-auto"),
            (List::Items, Wording::Classic, Behaviour::Hide) => tr!("traycustomize-classic-hide"),
            (List::Items, Wording::Classic, Behaviour::Show) => tr!("traycustomize-classic-show"),
            (List::Items, Wording::Classic, Behaviour::Mute) => tr!("traycustomize-classic-mute"),
            (List::Items, Wording::Glass, Behaviour::Show | Behaviour::Auto) => {
                tr!("traycustomize-glass-show")
            }
            (List::Items, Wording::Glass, Behaviour::Mute) => tr!("traycustomize-glass-mute"),
            (List::Items, Wording::Glass, Behaviour::Hide) => tr!("traycustomize-glass-hide"),
        }
    }

    pub fn title(self) -> String {
        match (self.list, self.wording) {
            (List::System, _) => tr!("traycustomize-title-system"),
            (List::Items, Wording::Classic) => tr!("traycustomize-title-classic"),
            (List::Items, Wording::Glass) => tr!("traycustomize-title-glass"),
        }
    }

    fn intro(self) -> String {
        match (self.list, self.wording) {
            (List::Items, Wording::Classic) => tr!("traycustomize-intro-classic"),
            (List::Items, Wording::Glass) => tr!("traycustomize-intro-glass"),
            (List::System, Wording::Classic) => tr!("traycustomize-intro-system-classic"),
            (List::System, Wording::Glass) => tr!("traycustomize-intro-system-glass"),
        }
    }

    fn heading(self) -> String {
        match self.list {
            List::Items => tr!("traycustomize-heading"),
            List::System => tr!("traycustomize-heading-system"),
        }
    }

    fn prompt(self) -> String {
        match (self.list, self.wording) {
            (List::System, _) => tr!("traycustomize-prompt-system"),
            (List::Items, Wording::Classic) => tr!("traycustomize-prompt-classic"),
            (List::Items, Wording::Glass) => tr!("traycustomize-prompt-glass"),
        }
    }

    fn columns(self) -> [String; 2] {
        match self.wording {
            Wording::Classic => [tr!("traycustomize-name"), tr!("traycustomize-behavior")],
            Wording::Glass => [tr!("traycustomize-icons"), tr!("traycustomize-behaviors")],
        }
    }

    fn restore(self) -> String {
        match self.wording {
            Wording::Classic => tr!("traycustomize-restore-classic"),
            Wording::Glass => tr!("traycustomize-restore-glass"),
        }
    }

    /// Classic's push button, Glass's link.
    fn system(self) -> String {
        match self.wording {
            Wording::Classic => tr!("traycustomize-system-button"),
            Wording::Glass => tr!("traycustomize-system-link"),
        }
    }
}

fn refs(labels: &[String]) -> Vec<&str> {
    labels.iter().map(String::as_str).collect()
}

/// The Glass check box's label.
pub fn all_icons() -> String {
    tr!("traycustomize-all-icons")
}
pub fn current() -> String {
    tr!("traycustomize-current")
}
pub fn past() -> String {
    tr!("traycustomize-past")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// What the item's choice is kept under.
    pub key: String,
    pub name: String,
    /// What its tip says; Glass draws it under the name.
    pub detail: String,
    /// At the sizes it came in; empty draws none.
    pub icon: Arc<[IconSource]>,
    /// False for a past item.
    pub passive: bool,
    pub behaviour: Behaviour,
}

/// In Tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    List,
    Combo,
    AllIcons,
    /// The way to the system icons.
    System,
    Restore,
    Ok,
    Cancel,
}

const TAB_ORDER: [Focus; 7] = [
    Focus::List,
    Focus::Combo,
    Focus::AllIcons,
    Focus::System,
    Focus::Restore,
    Focus::Ok,
    Focus::Cancel,
];

/// `Header` 0 is the current group's, 1 the past's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Header(usize),
    Row(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Row(usize),
    /// The list past its rows, or a group's header.
    List,
    Combo(combo::Hit),
    Bar(BarHit),
    PageBar(BarHit),
    AllIcons,
    System,
    Restore,
    Ok,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choices {
    pub list: List,
    pub behaviours: Vec<(String, Behaviour)>,
    pub all_icons: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    Accept(Choices),
    Cancel,
    /// The host opens the system icons' list.
    System,
}

fn redraw_if(changed: bool) -> Event {
    if changed { Event::Redraw } else { Event::None }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrayCustomize {
    pub wording: Wording,
    pub list: List,
    /// The current items, then the past ones.
    pub entries: Vec<Entry>,
    /// How many of `entries` are current.
    pub current: usize,
    pub selected: Option<usize>,
    /// The first slot in view.
    pub top: usize,
    /// Ticked when tray overflow is off; None in Classic, whose switch is the settings sheet's.
    pub all_icons: Option<bool>,
    pub focus: Focus,
    pub combo: Combo,
    /// The host sets them again when the look changes.
    pub metrics: ControlMetrics,
    pointer: Pointer<Focus>,
    /// The page row whose combo the pointer rests on (Glass).
    hot_row: Option<usize>,
    thumb: ThumbDrag,
    combo_thumb: ThumbDrag,
    /// The most client the host has room for, in px at the text size; `None` has room for all.
    pub room: Option<(i32, i32)>,
    /// As [`TrayCustomize::fit`] wrapped it; empty before.
    intro: Vec<crate::text::Cut<'static>>,
    /// As [`TrayCustomize::fit`] wrapped it; empty when it fits one line.
    heading: Vec<crate::text::Cut<'static>>,
    /// At 100%, as [`TrayCustomize::fit`] found the label needs; `None` before, as the next two.
    restore_w: Option<i32>,
    system_w: Option<i32>,
    /// The Behavior column's, for the widest behaviour.
    behaviour_w: Option<i32>,
    page_scroll: PageScroll,
}

impl TrayCustomize {
    /// Nothing selected, the focus on the list; Glass's page puts it on the first row's combo.
    pub fn new(
        wording: Wording,
        current: Vec<Entry>,
        past: Vec<Entry>,
        all_icons: Option<bool>,
        metrics: ControlMetrics,
    ) -> TrayCustomize {
        let n = current.len();
        let mut entries = current;
        entries.extend(past);
        let mut t = TrayCustomize {
            wording,
            list: List::Items,
            entries,
            current: n,
            selected: None,
            top: 0,
            all_icons,
            focus: Focus::List,
            combo: Combo::new(&[], 0, 1),
            metrics,
            pointer: Pointer::new(),
            hot_row: None,
            thumb: ThumbDrag::default(),
            combo_thumb: ThumbDrag::default(),
            room: None,
            intro: Vec::new(),
            heading: Vec::new(),
            restore_w: None,
            system_w: None,
            behaviour_w: None,
            page_scroll: PageScroll::default(),
        };
        if t.is_page() {
            t.focus = Focus::Combo;
            t.select(0);
            t.refocus();
        }
        t
    }

    /// Each entry is `Show` (On) or `Hide` (Off).
    pub fn system(wording: Wording, entries: Vec<Entry>, metrics: ControlMetrics) -> TrayCustomize {
        let mut t = TrayCustomize::new(wording, entries, Vec::new(), None, metrics);
        t.list = List::System;
        t.rebuild_combo();
        t
    }

    pub fn words(&self) -> Words {
        Words {
            wording: self.wording,
            list: self.list,
        }
    }

    /// For a look change under the open dialog: the list goes back to its top, the combo closes and
    /// the focus goes where a new dialog in that look puts it.
    pub fn set_wording(&mut self, w: Wording) {
        if w == self.wording {
            return;
        }
        self.wording = w;
        self.top = 0;
        self.page_scroll = PageScroll::default();
        self.intro.clear();
        self.heading.clear();
        self.hot_row = None;
        self.focus = if self.is_page() {
            Focus::Combo
        } else {
            Focus::List
        };
        match self.selected {
            Some(i) => self.select(i),
            None if self.is_page() => self.select(0),
            None => {}
        }
        self.refocus();
    }

    /// Laid out as Glass's settings page.
    pub fn is_page(&self) -> bool {
        self.wording == Wording::Glass
    }

    /// How many slots from `top` show whole.
    fn page(&self) -> usize {
        self.fits_from(&self.slots(), self.top, self.body_height())
    }

    /// False while the check box shows every icon anyway.
    pub fn list_enabled(&self) -> bool {
        self.all_icons != Some(true)
    }

    /// Each non-empty group's header before its rows; the page and the system icons have no
    /// headers.
    pub fn slots(&self) -> Vec<Slot> {
        if self.is_page() || self.list == List::System {
            return (0..self.entries.len()).map(Slot::Row).collect();
        }
        let mut out = Vec::with_capacity(self.entries.len() + 2);
        let groups = [(0, 0..self.current), (1, self.current..self.entries.len())];
        for (g, range) in groups {
            if range.is_empty() {
                continue;
            }
            out.push(Slot::Header(g));
            out.extend(range.map(Slot::Row));
        }
        out
    }

    fn slot_h(&self, slots: &[Slot], k: usize) -> i32 {
        let g = self.geometry();
        match slots[k] {
            Slot::Header(_) if k > 0 => g.group_h + g.group_gap,
            Slot::Header(_) => g.group_h,
            Slot::Row(_) => g.row_h,
        }
    }

    /// At least one.
    fn fits_from(&self, slots: &[Slot], top: usize, height: i32) -> usize {
        let mut y = 0;
        let mut n = 0;
        for k in top..slots.len() {
            y += self.slot_h(slots, k);
            if y > height {
                break;
            }
            n += 1;
        }
        n.max(1)
    }

    fn max_top(&self, slots: &[Slot], height: i32) -> usize {
        let mut y = 0;
        let mut top = slots.len();
        while top > 0 {
            y += self.slot_h(slots, top - 1);
            if y > height {
                break;
            }
            top -= 1;
        }
        top
    }

    fn rebuild_combo(&mut self) {
        let Some(e) = self.selected.and_then(|i| self.entries.get(i)) else {
            return;
        };
        let w = self.words();
        let labels: Vec<String> = w.choices().iter().map(|&b| w.label(b)).collect();
        self.combo = Combo::new(
            &refs(&labels),
            w.index(e.behaviour, e.passive),
            labels.len(),
        );
    }

    /// Scrolls the entry into view.
    pub fn select(&mut self, i: usize) {
        if i >= self.entries.len() {
            return;
        }
        self.selected = Some(i);
        self.rebuild_combo();
        self.show(i);
    }

    /// For a reader: scrolls row `i` of the open combo's list, else of the items, into view and
    /// picks nothing. True when it moved.
    pub fn reveal(&mut self, hit: Option<Hit>, i: usize) -> bool {
        if let Some(Hit::Combo(_)) = hit {
            return self.combo.reveal(i);
        }
        let top = self.top;
        if i < self.entries.len() {
            self.show(i);
        }
        self.top != top
    }

    /// A reader's Focus: what `hit` names takes the keyboard as Tab gives it, without opening,
    /// pressing or picking. A page row's field selects its row and focuses the combo.
    pub fn focus_on(&mut self, hit: Option<Hit>) -> Event {
        if let Some(Hit::Row(i)) = hit
            && self.is_page()
            && self.list_enabled()
        {
            self.combo.open = None;
            self.focus = Focus::Combo;
            self.select(i);
            return Event::Redraw;
        }
        let f = match hit {
            Some(Hit::Row(_) | Hit::List) => Focus::List,
            Some(Hit::Combo(_)) => Focus::Combo,
            Some(Hit::AllIcons) => Focus::AllIcons,
            Some(Hit::System) => Focus::System,
            Some(Hit::Restore) => Focus::Restore,
            Some(Hit::Ok) => Focus::Ok,
            Some(Hit::Cancel) => Focus::Cancel,
            _ => return Event::None,
        };
        if !self.focusable(f) || self.focus == f {
            return Event::None;
        }
        self.combo.open = None;
        self.focus = f;
        Event::Redraw
    }

    /// Whole, with its group's header when that comes right above.
    fn show(&mut self, i: usize) {
        let height = self.body_height();
        let slots = self.slots();
        let Some(k) = slots.iter().position(|&s| s == Slot::Row(i)) else {
            return;
        };
        let want = if k > 0 && matches!(slots[k - 1], Slot::Header(_)) {
            k - 1
        } else {
            k
        };
        if want < self.top {
            self.top = want;
        }
        while self.top < k && self.fits_from(&slots, self.top, height) <= k - self.top {
            self.top += 1;
        }
    }

    /// Keeps the behaviour when row `i` is the one already shown.
    fn take_pick(&mut self, i: usize) {
        let w = self.words();
        if let Some(e) = self.selected.and_then(|s| self.entries.get_mut(s))
            && w.index(e.behaviour, e.passive) != i
            && let Some(&b) = w.choices().get(i)
        {
            e.behaviour = b;
        }
    }

    fn restore(&mut self) {
        let b = match self.list {
            List::Items => Behaviour::Auto,
            List::System => Behaviour::Show,
        };
        for e in &mut self.entries {
            e.behaviour = b;
        }
        self.rebuild_combo();
    }

    /// `b` was chosen outside the dialog (a drag on the bar), so an OK keeps it. Whether any row
    /// changed.
    pub fn set_behaviour(&mut self, key: &str, b: Behaviour) -> bool {
        let mut changed = false;
        for e in self.entries.iter_mut().filter(|e| e.key == key) {
            changed |= std::mem::replace(&mut e.behaviour, b) != b;
        }
        if changed {
            self.rebuild_combo();
        }
        changed
    }

    pub fn choices(&self) -> Choices {
        Choices {
            list: self.list,
            behaviours: self
                .entries
                .iter()
                .map(|e| (e.key.clone(), e.behaviour))
                .collect(),
            all_icons: self.all_icons,
        }
    }

    fn focusable(&self, f: Focus) -> bool {
        match f {
            Focus::List => !self.is_page() && self.list_enabled() && !self.entries.is_empty(),
            Focus::Combo => self.list_enabled() && self.selected.is_some(),
            Focus::AllIcons => self.all_icons.is_some(),
            Focus::System => self.list == List::Items,
            Focus::Restore => self.list_enabled(),
            Focus::Ok | Focus::Cancel => true,
        }
    }

    fn refocus(&mut self) {
        if !self.focusable(self.focus) {
            self.focus = Focus::Ok;
        }
    }
}

#[cfg(test)]
mod tests;
