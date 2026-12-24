//! Tips for text cut short: labels, list box rows, drop-down values, and the cells a list view
//! offers ([`OfferedTip`]).

use super::item::Item;
use super::{Control, Event, Form};
use crate::controls::listbox;
use crate::raster::{Rect, ReportedTip};

/// An item, and its row in a list box.
pub(super) type TipOn = (usize, Option<usize>);

/// The label the pointer rests on, and for how many blinks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct LabelTip {
    item: Option<TipOn>,
    ticks: u8,
}

impl LabelTip {
    /// Keeps the tip on its label as `moved` maps the items' indices.
    pub(super) fn move_item(&mut self, moved: impl Fn(usize) -> usize) {
        self.item = self.item.map(|(i, row)| (moved(i), row));
    }
}

/// How long a tip stays up: about 5 s of the host's 530 ms blinks.
pub(super) const TIP_TICKS: u8 = 10;

/// A tip a drawing offered ([`Canvas::offer_tip`](crate::raster::Canvas::offer_tip)) and the blinks
/// it has been on offer. The host keeps it between frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferedTip {
    tip: ReportedTip,
    ticks: u8,
}

impl OfferedTip {
    /// The offer a frame made after `was`: the same tip keeps its count.
    pub fn follow(was: Option<OfferedTip>, offered: Option<ReportedTip>) -> Option<OfferedTip> {
        let tip = offered?;
        let ticks = was.filter(|w| w.tip == tip).map_or(0, |w| w.ticks);
        Some(OfferedTip { tip, ticks })
    }

    /// True when the tip came or went.
    pub fn tick(&mut self) -> bool {
        let before = self.shown().is_some();
        self.ticks = self.ticks.saturating_add(1);
        before != self.shown().is_some()
    }

    /// The tip is still to come or up: the host keeps counting blinks.
    pub fn waiting(&self) -> bool {
        self.ticks <= TIP_TICKS
    }

    pub fn shown(&self) -> Option<&ReportedTip> {
        (1..=TIP_TICKS).contains(&self.ticks).then_some(&self.tip)
    }
}

impl Form {
    /// The label, drop-down list, check box, radio or live list box row at (`x`, `y`).
    pub(super) fn label_at(&self, x: i32, y: i32) -> Option<TipOn> {
        let cm = self.rendered.controls.get();
        let shown = |it: &Item| self.clip_of(it).is_none_or(|c| c.contains(x, y));
        let label = self.items.iter().position(|it| {
            let says = match &it.control {
                Control::Label { text, .. } => !text.is_empty(),
                Control::Combo(_) => true,
                _ => false,
            };
            says && self.at(it).contains(x, y) && shown(it)
        });
        let choices = self.rendered.choice_labels.borrow();
        label
            .or_else(|| {
                choices.iter().find_map(|&(i, d)| {
                    let it = self.items.get(i)?;
                    let r = self.at(it);
                    let over = Rect::new(r.x + d.x, r.y + d.y, d.width, d.height).contains(x, y);
                    (over && shown(it)).then_some(i)
                })
            })
            .map(|i| (i, None))
            .or_else(|| {
                self.items.iter().enumerate().find_map(|(i, it)| {
                    let Control::ListBox { list, .. } = &it.control else {
                        return None;
                    };
                    let r = self.at(it);
                    if !list.enabled || !r.contains(x, y) || !shown(it) {
                        return None;
                    }
                    match listbox::hit(list, &listbox::layout(list, r, &cm), x, y)? {
                        listbox::Hit::Row(row) => Some((i, Some(row))),
                        _ => None,
                    }
                })
            })
    }

    /// A new rest starts the count again; while a popup is open the pointer rests on nothing.
    /// Whether a shown tip went away.
    pub(super) fn rest_tip(&mut self, on: Option<TipOn>) -> bool {
        let on = on.filter(|_| !self.popup_open());
        if self.tip.item == on {
            return false;
        }
        let was = self.tip_shown();
        self.tip = LabelTip { item: on, ticks: 0 };
        was
    }

    /// After a list box scrolled under the pointer.
    pub(super) fn follow_row(&mut self) {
        if let (Some((_, Some(_))), Some((x, y))) = (self.tip.item, self.point) {
            self.rest_tip(self.label_at(x, y));
        }
    }

    fn tip_shown(&self) -> bool {
        !self.popup_open()
            && self.tip.item.is_some_and(|on| {
                self.own_tip(on).is_some() || self.rendered.ellipsized.borrow().contains(&on)
            })
            && (1..=TIP_TICKS).contains(&self.tip.ticks)
    }

    /// The tip a host gave a list box row, a label or a check box.
    fn own_tip(&self, (i, row): TipOn) -> Option<&String> {
        let it = self.items.get(i)?;
        match (&it.control, row) {
            (Control::ListBox { list, .. }, Some(row)) => {
                list.tips.get(row).filter(|t| !t.is_empty())
            }
            (Control::Label { .. } | Control::Check { .. }, None) => it.tip.as_ref(),
            _ => None,
        }
    }

    /// Runs `event`; a popup it opens restarts the tip's wait, even when it closes before the next
    /// blink.
    pub(super) fn holding_tip(&mut self, event: impl FnOnce(&mut Form) -> Event) -> Event {
        let was = self.popup_open();
        let e = event(self);
        if !was && self.popup_open() {
            self.hold_tip();
        }
        e
    }

    /// Restarts the wait of a tip still to come or up.
    fn hold_tip(&mut self) {
        if self.tip.ticks <= TIP_TICKS {
            self.tip.ticks = 0;
        }
    }

    /// One caret blink went by: the tip comes up on the next, for [`TIP_TICKS`] blinks. Whether it
    /// came or went.
    pub fn tip_tick(&mut self) -> bool {
        let before = self.tip_shown();
        if self.popup_open() {
            self.hold_tip();
        } else if self.tip.item.is_some() {
            self.tip.ticks = self.tip.ticks.saturating_add(1);
        }
        before != self.tip_shown()
    }

    /// The host keeps calling [`Form::tip_tick`] while this holds.
    pub fn tip_waiting(&self) -> bool {
        self.tip.item.is_some() && self.tip.ticks <= TIP_TICKS
    }

    /// A blink for a host that times the caret. Whether the tip came or went.
    pub fn blink(&mut self, on: bool) -> bool {
        self.caret = on;
        self.tip_tick()
    }

    /// For a host that hands the form no other pointer input. Whether a shown tip went away.
    pub fn rest_pointer(&mut self, at: Option<(i32, i32)>) -> bool {
        self.point = at;
        self.rest_tip(at.and_then(|(x, y)| self.label_at(x, y)))
    }

    /// When the host builds the same form again; the label is matched by id.
    pub fn carry_tip(&mut self, old: &Form) {
        self.point = old.point;
        let id = old
            .tip
            .item
            .and_then(|(i, row)| Some((old.items.get(i)?.id, row)));
        self.tip = LabelTip {
            item: id.and_then(|(id, row)| Some((self.index_of(id)?, row))),
            ticks: old.tip.ticks,
        };
    }

    /// The text of the tip that is up.
    pub fn label_tip(&self) -> Option<String> {
        if !self.tip_shown() {
            return None;
        }
        let on = self.tip.item?;
        if let Some(tip) = self.own_tip(on) {
            return Some(tip.clone());
        }
        let (i, row) = on;
        match (&self.items.get(i)?.control, row) {
            (
                Control::Label { text, .. }
                | Control::Check { label: text, .. }
                | Control::Radio { label: text, .. },
                None,
            ) => Some(crate::text::split_mnemonic(text).0),
            (Control::Combo(combo), None) => Some(combo.text().to_string()),
            (Control::ListBox { list, .. }, Some(row)) => list.items.get(row).cloned(),
            _ => None,
        }
    }
}
