use crate::classic::widgets::{BarHit, LINE_H, scrollbar_parts, scrollbar_pos_at};
use crate::controls::{combo, form};
use crate::pointer::WHEEL_ROWS;
use crate::text::access_key;

use super::layout::Layout;
use super::{Event, Focus, Hit, TAB_ORDER, TrayCustomize, all_icons, redraw_if};

impl TrayCustomize {
    /// Nothing when `f` is greyed.
    fn press(&mut self, f: Focus) -> Event {
        if !self.focusable(f) {
            return Event::None;
        }
        match f {
            Focus::List | Focus::Combo => Event::None,
            Focus::AllIcons => {
                self.all_icons = self.all_icons.map(|on| !on);
                self.combo.open = None;
                self.focus = Focus::AllIcons;
                Event::Redraw
            }
            Focus::System => Event::System,
            Focus::Restore => {
                self.restore();
                Event::Redraw
            }
            Focus::Ok => {
                self.take_pick(self.combo.selected);
                Event::Accept(self.choices())
            }
            Focus::Cancel => Event::Cancel,
        }
    }

    /// A pick takes effect on the selected entry at once.
    fn combo_key(&mut self, key: form::Key) -> Event {
        match self.combo.key(key) {
            combo::Act::Picked(i) => {
                self.take_pick(i);
                Event::Redraw
            }
            combo::Act::Redraw => Event::Redraw,
            combo::Act::None => Event::None,
        }
    }

    pub fn key(&mut self, key: form::Key) -> Event {
        let ev = self.key_inner(key);
        match ev {
            Event::None | Event::Redraw if self.reveal_focus() => Event::Redraw,
            ev => ev,
        }
    }

    fn key_inner(&mut self, key: form::Key) -> Event {
        let height = self.body_height();
        use form::Key;
        if self.combo.open.is_some() {
            return self.combo_key(key);
        }
        match key {
            Key::Tab { back } => {
                if self.is_page() && self.focus == Focus::Combo {
                    let next = match (self.selected, back) {
                        (Some(i), false) if i + 1 < self.entries.len() => Some(i + 1),
                        (Some(i), true) if i > 0 => Some(i - 1),
                        _ => None,
                    };
                    if let Some(i) = next {
                        self.select(i);
                        return Event::Redraw;
                    }
                }
                let next = form::next_focus(&TAB_ORDER, self.focus, back, |f| self.focusable(f));
                self.focus = next;
                if self.focus == Focus::List && self.selected.is_none() {
                    self.select(0);
                }
                if self.is_page() && self.focus == Focus::Combo {
                    self.select(if back { self.entries.len() - 1 } else { 0 });
                }
                Event::Redraw
            }
            Key::Escape => Event::Cancel,
            Key::Enter => match self.focus {
                Focus::Cancel | Focus::System | Focus::Restore => self.press(self.focus),
                _ => self.press(Focus::Ok),
            },
            Key::Space => match self.focus {
                Focus::AllIcons | Focus::System | Focus::Restore | Focus::Ok | Focus::Cancel => {
                    self.press(self.focus)
                }
                _ => Event::None,
            },
            Key::Access(c) => {
                let (w, c) = (self.words(), c.to_lowercase().next());
                let labels = [
                    (w.restore(), Focus::Restore),
                    (all_icons(), Focus::AllIcons),
                    (w.system(), Focus::System),
                ];
                let named = labels.iter().find(|(label, _)| c == access_key(label));
                named.map_or(Event::None, |&(_, button)| self.press(button))
            }
            _ if self.focus == Focus::Combo => self.combo_key(key),
            Key::Up | Key::Down | Key::Home | Key::End | Key::PageUp | Key::PageDown
                if self.focus == Focus::List && !self.entries.is_empty() =>
            {
                let last = self.entries.len() - 1;
                let page = (height / self.geometry().row_h).max(1) as usize;
                let at = self.selected;
                let next = match key {
                    Key::Up => at.map_or(0, |i| i.saturating_sub(1)),
                    Key::Down => at.map_or(0, |i| (i + 1).min(last)),
                    Key::Home => 0,
                    Key::End => last,
                    Key::PageUp => at.map_or(0, |i| i.saturating_sub(page)),
                    _ => at.map_or(0, |i| (i + page).min(last)),
                };
                let moved = Some(next) != at;
                self.select(next);
                redraw_if(moved)
            }
            _ => Event::None,
        }
    }

    /// The list scrolls, and the page off the list or where the list stops. Nothing while a combo
    /// is open. True when anything moved.
    pub fn wheel(&mut self, hit: Option<Hit>, rows: i32) -> bool {
        if self.combo.open.is_some() {
            return false;
        }
        let on_list = matches!(hit, Some(Hit::Row(_) | Hit::List | Hit::Bar(_)));
        if (on_list || self.page_scroll.short == 0) && self.scroll(rows) {
            return true;
        }
        let to = self.page_scroll.top + rows * WHEEL_ROWS * LINE_H;
        self.scroll_page_to(to)
    }

    pub fn scroll(&mut self, rows: i32) -> bool {
        let slots = self.slots();
        let max = self.max_top(&slots, self.body_height()) as i32;
        let top = (self.top as i32 + rows).clamp(0, max) as usize;
        let moved = top != self.top;
        self.top = top;
        moved
    }

    pub fn click(&mut self, hit: Option<Hit>) -> Event {
        if self.combo.open.is_some() {
            match hit {
                Some(Hit::Combo(combo::Hit::Row(i))) => {
                    self.combo.pick(i);
                    self.take_pick(i);
                }
                Some(Hit::Combo(h)) if h.bar().is_some() => {
                    let bar = h.bar().unwrap_or(BarHit::Track);
                    self.combo.press_bar(bar, &mut self.combo_thumb);
                    return Event::Redraw;
                }
                _ => self.combo.open = None,
            }
            return Event::Redraw;
        }
        let Some(hit) = hit else {
            return Event::None;
        };
        match hit {
            Hit::Row(i) if self.is_page() && self.list_enabled() => {
                self.focus = Focus::Combo;
                self.select(i);
                self.combo.toggle();
                Event::Redraw
            }
            Hit::Row(i) if self.list_enabled() => {
                self.focus = Focus::List;
                if self.selected != Some(i) {
                    self.select(i);
                }
                Event::Redraw
            }
            Hit::Combo(_) if self.list_enabled() => {
                self.focus = Focus::Combo;
                self.combo.toggle();
                Event::Redraw
            }
            Hit::Bar(bar) if self.list_enabled() => {
                let page = self.page() as i64;
                let by = self.bar.press(bar).by(1, page);
                redraw_if(self.scroll(by as i32) || matches!(bar, BarHit::Thumb(_)))
            }
            Hit::PageBar(bar) => {
                let to = self.page_scroll.press(bar, self.page_geo().view_h());
                self.scroll_page_to(to);
                Event::Redraw
            }
            Hit::Button(f) => self.arm(f),
            _ => Event::None,
        }
    }

    /// A live push button or box draws pressed until the release.
    fn arm(&mut self, f: Focus) -> Event {
        if !self.focusable(f) {
            return Event::None;
        }
        if f != Focus::Ok {
            self.focus = f;
        }
        self.pointer.press(Some(f), false);
        Event::Redraw
    }

    pub fn holding(&self) -> bool {
        self.pointer.holding()
            || self.bar.holding()
            || self.combo_thumb.holding()
            || self.page_scroll.bar.holding()
    }

    /// While an arrow is held the host sends [`TrayCustomize::tick`].
    pub fn ticking(&self) -> bool {
        self.page_scroll.bar.ticking() || self.bar.ticking()
    }

    /// A held arrow steps once it repeats.
    pub fn tick(&mut self, now: std::time::Instant) -> Event {
        let (rows, to) = (self.bar.tick(now) as i32, self.page_scroll.tick(now));
        redraw_if(self.scroll(rows) || to.is_some_and(|to| self.scroll_page_to(to)))
    }

    /// `None` with no thumb held.
    pub fn drag(&mut self, lay: &Layout, y: i32) -> Option<Event> {
        if let (Some(bar), true) = (lay.page_bar, self.page_scroll.bar.grab().is_some()) {
            let g = self.page_geo();
            let (visible, total) = (g.view_h(), g.content_h());
            let parts = self.page_scroll.parts(bar, visible, total, lay.thumb_min);
            let to = self.page_scroll.drag(&parts, (bar.x, y), visible, total)?;
            return Some(redraw_if(self.scroll_page_to(to)));
        }
        if let (Some((_, cl)), true) = (&lay.combo, self.combo_thumb.holding()) {
            return Some(redraw_if(self.combo.drag_bar(cl, &self.combo_thumb, y)));
        }
        let grab = self.bar.grab()?;
        let sb = lay.vbar?;
        let slots = self.slots();
        let parts = scrollbar_parts(sb, 1, self.top, lay.page, slots.len(), false, lay.thumb_min);
        let top = scrollbar_pos_at(&parts, y - grab, lay.page, slots.len(), false)
            .min(self.max_top(&slots, lay.body.height));
        let moved = top != self.top;
        self.top = top;
        Some(redraw_if(moved))
    }

    fn button(hit: Option<Hit>) -> Option<Focus> {
        match hit {
            Some(Hit::Button(f)) => Some(f),
            _ => None,
        }
    }

    /// A held push button draws pressed only while the pointer is on it.
    pub fn motion(&mut self, hit: Option<Hit>) -> Event {
        let held = self.pointer.holding();
        let mut changed = self.pointer.motion(Self::button(hit));
        self.bar.hover(match hit {
            Some(Hit::Bar(b)) => Some(b),
            _ => None,
        });
        changed |= self.page_scroll.bar.hover(match hit {
            Some(Hit::PageBar(b)) => Some(b),
            _ => None,
        });
        if let (true, Some(open), Some(Hit::Combo(combo::Hit::Row(i)))) =
            (self.is_page(), self.combo.open, hit)
            && open != i
        {
            self.combo.open = Some(i);
            changed = true;
        }
        if !held {
            let row = match hit {
                Some(Hit::Row(i)) if self.is_page() => Some(i),
                Some(Hit::Combo(combo::Hit::Field | combo::Hit::Drop)) if self.is_page() => {
                    self.selected
                }
                _ => None,
            };
            changed |= std::mem::replace(&mut self.hot_row, row) != row;
        }
        redraw_if(changed)
    }

    pub fn leave(&mut self) -> Event {
        let changed =
            self.pointer.leave() | self.hot_row.take().is_some() | self.page_scroll.bar.leave();
        redraw_if(changed)
    }

    /// The held push button or box acts if the release lands on it.
    pub fn release(&mut self, hit: Option<Hit>) -> Event {
        if self.bar.release() | self.combo_thumb.release() | self.page_scroll.bar.release() {
            return Event::Redraw;
        }
        if !self.pointer.holding() {
            return Event::None;
        }
        self.pointer.motion(Self::button(hit));
        let Some(f) = self.pointer.release() else {
            return Event::Redraw;
        };
        match self.press(f) {
            Event::None => Event::Redraw,
            e => {
                self.refocus();
                e
            }
        }
    }
}
