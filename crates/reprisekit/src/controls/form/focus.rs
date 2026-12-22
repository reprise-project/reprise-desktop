use std::ops::Range;

use crate::controls::updown::UpDown;

use super::{Control, Event, Form, Item};

impl Form {
    pub fn default_button(&self) -> Option<usize> {
        self.items.iter().position(|i| {
            matches!(
                &i.control,
                Control::Button {
                    default: true,
                    enabled: true,
                    ..
                }
            )
        })
    }

    /// Whether push button `i` wears the default ring, which Enter presses: the focused push
    /// button, else the default one while Enter reaches it. A consent form's Enter presses its
    /// default wherever the focus is, so the ring stays there.
    pub(crate) fn ringed(&self, i: usize) -> bool {
        let on_button = |f: usize| matches!(self.items[f].control, Control::Button { .. });
        match self.focus.filter(|&f| !self.consent && on_button(f)) {
            Some(f) => f == i && self.items[i].focusable(),
            None => {
                matches!(self.items[i].control, Control::Button { default: true, .. })
                    && self.enter_presses_default()
            }
        }
    }

    /// Whether Enter on the focused control reaches the default button, which then draws its
    /// ring: not from a memo whose Enter breaks the line ([`super::Memo::enter_breaks`]).
    pub fn enter_presses_default(&self) -> bool {
        !self
            .focus
            .is_some_and(|i| matches!(&self.items[i].control, Control::Memo(m) if m.enter_breaks))
    }

    pub fn focus(&self) -> Option<usize> {
        self.focus
    }

    /// Whether greying parked the focus and the control it left can still take it back.
    pub fn parked(&self) -> bool {
        self.focus.is_none() && self.parked.is_some()
    }

    /// Moves a focus that greying parked ([`Form::set_enabled`]) to the tab stop after the
    /// control it left, else the one before; false when none was parked or no stop is live.
    pub fn hand_on_parked(&mut self) -> bool {
        let Some(from) = (self.parked)
            .filter(|_| self.focus.is_none())
            .and_then(|id| self.index_of(id))
        else {
            return false;
        };
        let next = (from + 1..self.items.len())
            .find(|&i| self.tab_stop(i))
            .or_else(|| (0..from).rev().find(|&i| self.tab_stop(i)));
        next.inspect(|&i| self.focus_by_key(i)).is_some()
    }

    /// Move the focus to item `to`, or off the form with `None`, as the keyboard does: a spinner
    /// being left shows its clamped value, one arriving selects its number, and a time field
    /// left or arriving forgets a half-typed part. `click` goes through here.
    pub fn set_focus(&mut self, to: Option<usize>) {
        self.parked = None;
        if to == self.focus {
            return;
        }
        if let Some(u) = self.updown_at(self.focus) {
            u.leave();
        }
        for i in [self.focus, to].into_iter().flatten() {
            if let Some(Control::Time(tf)) = self.items.get_mut(i).map(|it| &mut it.control) {
                tf.forget_typing();
            }
        }
        if let Some(Control::HotKey(h)) = self
            .focus
            .and_then(|i| self.items.get_mut(i))
            .map(|i| &mut i.control)
        {
            h.blur();
        }
        self.focus = to;
        if let Some(u) = self.updown_at(to) {
            u.enter();
        }
    }

    /// Focus item `i` as Tab or an access key does: an edit arriving selects all of its text,
    /// so typing replaces it.
    pub(super) fn focus_by_key(&mut self, i: usize) {
        self.set_focus(Some(i));
        if let Some(Control::Edit { edit, .. }) = self.items.get_mut(i).map(|it| &mut it.control) {
            edit.select_all();
        }
    }

    fn updown_at(&mut self, i: Option<usize>) -> Option<&mut UpDown> {
        match &mut self.items.get_mut(i?)?.control {
            Control::UpDown(u) => Some(u),
            _ => None,
        }
    }

    /// Whether control `id` is on the form and can take the keyboard.
    pub fn can_focus(&self, id: &str) -> bool {
        self.index_of(id).is_some_and(|i| self.items[i].focusable())
    }

    pub fn focus_id(&mut self, id: &str) {
        let to = self.index_of(id).filter(|&i| self.items[i].focusable());
        self.set_focus(to);
    }

    /// [`Form::focus_id`] as a key does: an edit arriving selects all of its text. Whether `id`
    /// took the focus.
    pub fn focus_id_by_key(&mut self, id: &str) -> bool {
        let to = self.index_of(id).filter(|&i| self.items[i].focusable());
        to.inspect(|&i| self.focus_by_key(i)).is_some()
    }

    pub(super) fn open_combo(&self) -> Option<usize> {
        self.items.iter().position(|i| {
            matches!(&i.control, Control::Combo(c) if c.open.is_some())
                || matches!(&i.control, Control::Color(b) if b.open)
        })
    }

    pub fn popup_open(&self) -> bool {
        self.open_combo().is_some()
    }

    /// The combo whose open list closed on a row picked from it (a click, or Enter), the row
    /// already picked too, since the last call. Steps on the closed combo and Escape are no
    /// choice.
    pub fn take_chosen(&mut self) -> Option<&'static str> {
        self.items.iter_mut().find_map(|it| match &mut it.control {
            Control::Combo(c) => std::mem::take(&mut c.chosen).then_some(it.id),
            _ => None,
        })
    }

    pub(super) fn close_popups(&mut self) -> bool {
        let mut closed = false;
        for i in &mut self.items {
            match &mut i.control {
                Control::Combo(c) if c.open.is_some() => {
                    c.open = None;
                    closed = true;
                }
                Control::Color(b) if b.open => {
                    b.open = false;
                    closed = true;
                }
                _ => {}
            }
        }
        closed
    }

    pub(super) fn move_focus(&mut self, back: bool) -> Event {
        let n = self.items.len();
        if n == 0 {
            return Event::None;
        }
        let start = self.focus.unwrap_or(if back { 0 } else { n - 1 });
        for k in 1..=n {
            let i = if back {
                (start + n - k) % n
            } else {
                (start + k) % n
            };
            if self.tab_stop(i) {
                self.focus_by_key(i);
                return Event::Redraw;
            }
        }
        Event::None
    }

    /// Tab without `move_focus`'s wrap: `false` when the focus is already at that end, where a
    /// property sheet takes it onto its own OK / Cancel / Apply.
    pub fn tab_no_wrap(&mut self, back: bool) -> bool {
        match self.focus {
            Some(start) => self.step_no_wrap(start, back),
            None => false,
        }
    }

    /// [`Form::tab_no_wrap`] from the control a greying parked the focus on, as if it still
    /// held it: `false` when none was parked or no live stop lies that way.
    pub fn tab_from_parked(&mut self, back: bool) -> bool {
        match (self.parked)
            .filter(|_| self.focus.is_none())
            .and_then(|id| self.index_of(id))
        {
            Some(start) => self.step_no_wrap(start, back),
            None => false,
        }
    }

    /// Tab (`back` for Shift+Tab) in a window whose list holds the keyboard while the form has
    /// no focus: from the list to the first stop (Shift+Tab the last), and past either end back
    /// to the list. `false` when the keyboard ends on the list.
    pub fn tab_beside_list(&mut self, back: bool) -> bool {
        let moved = match self.focus {
            Some(_) => self.tab_no_wrap(back),
            None if self.parked() => self.tab_from_parked(back),
            None => return self.focus_edge(back),
        };
        if !moved {
            self.set_focus(None);
        }
        moved
    }

    /// [`Form::tab_no_wrap`] over only the stops `keep` takes, from the first or last of them
    /// while the form holds no focus: for a page cleared to its buttons. `false` past either end.
    pub fn tab_among(&mut self, back: bool, keep: impl Fn(&Item) -> bool) -> bool {
        let n = self.items.len();
        let stop = |i: &usize| self.tab_stop(*i) && keep(&self.items[*i]);
        let next = match (self.focus, back) {
            (Some(start), true) => (0..start).rev().find(stop),
            (Some(start), false) => (start + 1..n).find(stop),
            (None, true) => (0..n).rev().find(stop),
            (None, false) => (0..n).find(stop),
        };
        next.inspect(|&i| self.focus_by_key(i)).is_some()
    }

    fn step_no_wrap(&mut self, start: usize, back: bool) -> bool {
        let next = if back {
            (0..start).rev().find(|&i| self.tab_stop(i))
        } else {
            (start + 1..self.items.len()).find(|&i| self.tab_stop(i))
        };
        match next {
            Some(i) => {
                self.focus_by_key(i);
                true
            }
            None => false,
        }
    }

    /// The form opens on `id` rather than on its first Tab stop; Tab still runs in item order.
    pub fn opening_on(mut self, id: &'static str) -> Form {
        self.start = Some(id);
        self.focus_start();
        self
    }

    /// Focus the stop the form opens on: its [`Form::opening_on`] control while it takes Tab,
    /// else its first stop. Whether any took the focus.
    pub fn focus_start(&mut self) -> bool {
        match self.start.and_then(|id| self.index_of(id)) {
            Some(i) if self.tab_stop(i) => {
                self.focus_by_key(i);
                true
            }
            _ => self.focus_edge(false),
        }
    }

    /// Focus the form's first or last tab stop, for a host handing focus back. `false` if there is none.
    pub fn focus_edge(&mut self, last: bool) -> bool {
        let n = self.items.len();
        let found = if last {
            (0..n).rev().find(|&i| self.tab_stop(i))
        } else {
            (0..n).find(|&i| self.tab_stop(i))
        };
        match found {
            Some(i) => self.focus_by_key(i),
            None => self.set_focus(None),
        }
        found.is_some()
    }

    pub(super) fn focus_after(&mut self, i: usize) -> Event {
        for j in i + 1..self.items.len() {
            if self.tab_stop(j) {
                self.focus_by_key(j);
                return Event::Redraw;
            }
        }
        Event::None
    }

    pub(super) fn changed(&self, i: usize, changed: bool) -> Event {
        if changed {
            Event::Changed(self.items[i].id)
        } else {
            Event::Redraw
        }
    }

    pub(super) fn pick_radio(&mut self, i: usize) -> bool {
        let Control::Radio { group, .. } = &self.items[i].control else {
            return false;
        };
        let group = *group;
        let mut changed = false;
        for (k, it) in self.items.iter_mut().enumerate() {
            if let Control::Radio {
                group: g, checked, ..
            } = &mut it.control
            {
                if *g != group {
                    continue;
                }
                let want = k == i;
                if *checked != want {
                    *checked = want;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Whether Tab stops here. A radio group is one stop: the checked
    /// radio, or the first enabled one when none is checked.
    pub(super) fn tab_stop(&self, i: usize) -> bool {
        if !self.items[i].focusable() {
            return false;
        }
        let Control::Radio { group, .. } = &self.items[i].control else {
            return true;
        };
        let mut first = None;
        for (k, it) in self.items.iter().enumerate() {
            if let Control::Radio {
                group: g,
                checked,
                enabled,
                ..
            } = &it.control
            {
                if g != group || !*enabled {
                    continue;
                }
                if *checked {
                    return k == i;
                }
                first.get_or_insert(k);
            }
        }
        first == Some(i)
    }

    /// The next enabled radio in `from`'s group, in item order, without wrapping and excluding
    /// `from` itself; `None` at the group's ends.
    pub(super) fn next_radio(&self, from: usize, back: bool) -> Option<usize> {
        let Control::Radio { group, .. } = &self.items[from].control else {
            return None;
        };
        let same = |i: &usize| {
            matches!(
                &self.items[*i].control,
                Control::Radio {
                    group: g,
                    enabled: true,
                    ..
                } if g == group
            )
        };
        if back {
            (0..from).rev().find(same)
        } else {
            (from + 1..self.items.len()).find(same)
        }
    }

    /// Whether item `i` is a push button the arrows go to: the round Back button is not.
    fn arrow_button(&self, i: usize) -> bool {
        let it = &self.items[i];
        !it.nav_back && matches!(it.control, Control::Button { enabled: true, .. })
    }

    /// Left or Right on the push button at `from`: focus goes to the previous or next enabled
    /// push button, stopping at the row's ends.
    pub(super) fn next_button(&mut self, from: usize, back: bool) -> Event {
        let to = if back {
            (0..from).rev().find(|&i| self.arrow_button(i))
        } else {
            (from + 1..self.items.len()).find(|&i| self.arrow_button(i))
        };
        self.focus_button(to)
    }

    /// The push buttons laid out as one group with the one at `i`: the run of them around it, all
    /// on the button band or off it, and all in the page that scrolls or outside it.
    fn button_group(&self, i: usize) -> Range<usize> {
        let place = |i: usize| {
            let it = &self.items[i];
            let button = !it.nav_back && matches!(it.control, Control::Button { .. });
            let on_band = self.band.is_some_and(|b| b.y <= it.rect.y);
            let kept = self.view.is_some_and(|v| v.keep.contains(&it.id));
            button.then_some((on_band, kept))
        };
        let with = |j: &usize| place(*j) == place(i);
        let start = i - (0..i).rev().take_while(with).count();
        start..i + (i..self.items.len()).take_while(with).count()
    }

    /// Up or Down on the push button at `from`: focus goes to the nearest enabled one in the row
    /// above or below of its [`Form::button_group`], less than a button away, and stays in the
    /// last row. Beside no other row they are Left and Right.
    pub(super) fn button_in_row(&mut self, from: usize, up: bool) -> Event {
        let r = self.items[from].rect;
        let rows: Vec<(bool, i32, i32, usize)> = (self.button_group(from))
            .filter(|&i| self.arrow_button(i))
            .filter_map(|i| {
                let b = self.items[i].rect;
                let above = b.bottom() <= r.y;
                let gap = if above {
                    r.y - b.bottom()
                } else {
                    b.y - r.bottom()
                };
                let aside = ((b.x + b.width / 2) - (r.x + r.width / 2)).abs();
                (0..r.height)
                    .contains(&gap)
                    .then_some((above, gap, aside, i))
            })
            .collect();
        if rows.is_empty() {
            return self.next_button(from, up);
        }
        let to = rows.into_iter().filter(|row| row.0 == up).min();
        self.focus_button(to.map(|row| row.3))
    }

    fn focus_button(&mut self, to: Option<usize>) -> Event {
        match to {
            Some(j) => {
                self.set_focus(Some(j));
                Event::Redraw
            }
            None => Event::None,
        }
    }
}
