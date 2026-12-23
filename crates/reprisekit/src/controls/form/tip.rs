//! The tip an ellipsized label, a list box row or a drop-down list's picked value cut short shows
//! of its whole text, the tip a list box row has of its own, and the tip a list view offers for
//! a cut cell ([`OfferedTip`]).

use super::item::Item;
use super::{Control, Event, Form};
use crate::controls::listbox;
use crate::raster::{Rect, ReportedTip};

/// What a tip shows: an item's label, or a row of a list box item.
pub(super) type TipOn = (usize, Option<usize>);

/// The label the pointer rests on and how many blinks ([`Form::tip_tick`]) it has rested there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct LabelTip {
    item: Option<TipOn>,
    ticks: u8,
}

impl LabelTip {
    /// The items moved as `moved` maps their indices: the tip stays on its label.
    pub(super) fn move_item(&mut self, moved: impl Fn(usize) -> usize) {
        self.item = self.item.map(|(i, row)| (moved(i), row));
    }
}

/// The blinks an ellipsized label's tip stays up for (about 5 s at the host's 530 ms blink).
pub(super) const TIP_TICKS: u8 = 10;

/// A tip a drawing offered ([`Canvas::offer_tip`](crate::raster::Canvas::offer_tip)) and the
/// caret blinks it has stayed on offer: it shows as an ellipsized label's does, from the next
/// blink on, for [`TIP_TICKS`] blinks. The host keeps it between frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferedTip {
    tip: ReportedTip,
    ticks: u8,
}

impl OfferedTip {
    /// The offer a frame made, after `was`: the same tip keeps its count, another starts again.
    pub fn follow(was: Option<OfferedTip>, offered: Option<ReportedTip>) -> Option<OfferedTip> {
        let tip = offered?;
        let ticks = was.filter(|w| w.tip == tip).map_or(0, |w| w.ticks);
        Some(OfferedTip { tip, ticks })
    }

    /// One caret blink went by. Whether the tip came or went.
    pub fn tick(&mut self) -> bool {
        let before = self.shown().is_some();
        self.ticks = self.ticks.saturating_add(1);
        before != self.shown().is_some()
    }

    /// The tip is still to come or up: the host keeps counting blinks.
    pub fn waiting(&self) -> bool {
        self.ticks <= TIP_TICKS
    }

    /// The tip, while it is up.
    pub fn shown(&self) -> Option<&ReportedTip> {
        (1..=TIP_TICKS).contains(&self.ticks).then_some(&self.tip)
    }
}

impl Form {
    /// The label or drop-down list, else the check box or radio, else the live list box row under
    /// (`x`, `y`), if any: an ellipsized one shows its whole text in a tip ([`Form::tip_tick`]).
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

    /// The pointer now rests on label `on` (or none): a new rest starts its count again. While a
    /// list or colour popup is open it rests on none. Whether a shown tip went away.
    pub(super) fn rest_tip(&mut self, on: Option<TipOn>) -> bool {
        let on = on.filter(|_| !self.popup_open());
        if self.tip.item == on {
            return false;
        }
        let was = self.tip_shown();
        self.tip = LabelTip { item: on, ticks: 0 };
        was
    }

    /// A list box scrolled: the pointer rests on the row that is under it now.
    pub(super) fn follow_row(&mut self) {
        if let (Some((_, Some(_))), Some((x, y))) = (self.tip.item, self.point) {
            self.rest_tip(self.label_at(x, y));
        }
    }

    /// While a list or colour popup is open no tip shows.
    fn tip_shown(&self) -> bool {
        !self.popup_open()
            && self.tip.item.is_some_and(|on| {
                self.own_tip(on).is_some() || self.rendered.ellipsized.borrow().contains(&on)
            })
            && (1..=TIP_TICKS).contains(&self.tip.ticks)
    }

    /// The tip list box row `on` has of its own ([`listbox::ListBox::tips`]), or a label's
    /// or check box's ([`Item::tip`]).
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

    /// `event`'s result; a list or colour popup it opened holds the tip ([`Form::hold_tip`]), so
    /// a popup closed again before the next blink still leaves the tip a blink to wait.
    pub(super) fn holding_tip(&mut self, event: impl FnOnce(&mut Form) -> Event) -> Event {
        let was = self.popup_open();
        let e = event(self);
        if !was && self.popup_open() {
            self.hold_tip();
        }
        e
    }

    /// A tip still to come or up goes back to the start of its rest.
    fn hold_tip(&mut self) {
        if self.tip.ticks <= TIP_TICKS {
            self.tip.ticks = 0;
        }
    }

    /// One caret blink went by: an ellipsized label the pointer rests on shows its whole text
    /// in a tip from the next blink on, for [`TIP_TICKS`] blinks. An open popup holds a tip still
    /// to come or up at the start of its rest. Whether the tip came or went.
    pub fn tip_tick(&mut self) -> bool {
        let before = self.tip_shown();
        if self.popup_open() {
            self.hold_tip();
        } else if self.tip.item.is_some() {
            self.tip.ticks = self.tip.ticks.saturating_add(1);
        }
        before != self.tip_shown()
    }

    /// Whether the pointer rests on a label whose tip is still to come or still up: a host
    /// keeps calling [`Form::tip_tick`] on each blink while this holds.
    pub fn tip_waiting(&self) -> bool {
        self.tip.item.is_some() && self.tip.ticks <= TIP_TICKS
    }

    /// A caret blink for a host that times it: the caret shows as `on`, and the label tip counts
    /// the blink ([`Form::tip_tick`]). Whether the tip came or went.
    pub fn blink(&mut self, on: bool) -> bool {
        self.caret = on;
        self.tip_tick()
    }

    /// The pointer rests at `at` (`None`: it left) for a host that hands the form no other
    /// pointer input: only the label tip follows it. Whether a shown tip went away.
    pub fn rest_pointer(&mut self, at: Option<(i32, i32)>) -> bool {
        self.point = at;
        self.rest_tip(at.and_then(|(x, y)| self.label_at(x, y)))
    }

    /// Take over `old`'s pointer rest and tip count when the host builds the same form again.
    /// The label is matched by id.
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

    /// The whole text of the ellipsized label whose tip is up ([`Form::tip_tick`]), or the list
    /// box row's own tip.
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
