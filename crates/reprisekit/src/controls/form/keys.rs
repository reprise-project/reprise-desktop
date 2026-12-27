use crate::controls::arrange;
use crate::controls::combo::Act;
use crate::controls::hotkey;
use crate::controls::listbox;
use crate::controls::multiedit;
use crate::controls::treeview;
use crate::gridstep::Step;
use crate::textedit::EditKey;

use super::item::Item;
use super::layout::icon_list_layout;
use super::state::toggle_check;
use super::{Control, Event, Form, Key, flat_key};

/// The stop Tab goes to from `at`. Loops for ever unless some stop is `focusable`.
pub fn next_focus<F: Copy + PartialEq>(
    order: &[F],
    at: F,
    back: bool,
    focusable: impl Fn(F) -> bool,
) -> F {
    let n = order.len();
    let mut i = order.iter().position(|&f| f == at).unwrap_or(0);
    loop {
        i = (if back { i + n - 1 } else { i + 1 }) % n;
        if focusable(order[i]) {
            return order[i];
        }
    }
}

/// The way Ctrl+arrow moves a focused arrangement's picked tile ([`Form::shove`]).
pub fn shove_dir(sym: u32, ctrl: bool, shift: bool, alt: bool) -> Option<arrange::Dir> {
    use crate::textedit::keysym;
    if !ctrl || shift || alt {
        return None;
    }
    Some(match sym {
        keysym::LEFT | keysym::KP_LEFT => arrange::Dir::Left,
        keysym::RIGHT | keysym::KP_RIGHT => arrange::Dir::Right,
        keysym::UP | keysym::KP_UP => arrange::Dir::Up,
        keysym::DOWN | keysym::KP_DOWN => arrange::Dir::Down,
        _ => return None,
    })
}

/// What `key` stands for with Ctrl held: `textedit::key_for` folds Ctrl+Home and Ctrl+End into Home
/// and End.
pub fn ctrl_key(key: Key) -> Key {
    match key {
        Key::Enter => Key::NewLine,
        Key::Edit(EditKey::Home { select }) => Key::DocEdge { end: false, select },
        Key::Edit(EditKey::End { select }) => Key::DocEdge { end: true, select },
        k => k,
    }
}

fn grid_step(key: &Key) -> Option<Step> {
    Some(match key {
        Key::Up => Step::Up,
        Key::Down => Step::Down,
        Key::Left => Step::Left,
        Key::Right => Step::Right,
        Key::Home => Step::First,
        Key::End => Step::Last,
        _ => return None,
    })
}

impl Form {
    fn track_keyed(&mut self, i: usize, moved: bool) -> Event {
        if moved {
            self.rehit_thumb(i);
        }
        Event::changed(self.items[i].id, moved)
    }

    /// False while a drop-down is open over it.
    pub fn hotkey_focused(&self) -> bool {
        let at = self.focus.filter(|_| self.open_combo().is_none());
        matches!(at.and_then(|i| self.items.get(i)), Some(Item { control: Control::HotKey(_), .. }))
    }

    /// The window lost the keyboard: a focused hot-key field forgets the modifiers it saw go down,
    /// whose releases go elsewhere. `true` when one was focused.
    pub fn blur_hotkey(&mut self) -> bool {
        match self.focus.and_then(|i| self.items.get_mut(i)) {
            Some(Item { control: Control::HotKey(h), .. }) => {
                h.blur();
                true
            }
            _ => false,
        }
    }

    /// A raw key for a focused hot-key field. Hosts call this before reading a dialog key, and read
    /// it as one only on `None`. `name` is xkb's lower-case keysym name, `held` the seat's
    /// modifiers.
    pub fn hotkey_key(
        &mut self,
        sym: u32,
        name: &str,
        held: hotkey::Mods,
        down: bool,
    ) -> Option<Event> {
        let i = self.focus.filter(|_| self.open_combo().is_none())?;
        let Control::HotKey(h) = &mut self.items[i].control else {
            return None;
        };
        match h.key(sym, name, held, down) {
            hotkey::Took::Pass => None,
            hotkey::Took::Redraw => Some(Event::Redraw),
            hotkey::Took::Changed => Some(Event::Changed(self.items[i].id)),
        }
    }

    /// [`Form::hotkey_key`] for a wheel turn anywhere or a button press on the field.
    pub fn hotkey_mouse(
        &mut self,
        input: hotkey::MouseInput,
        held: hotkey::Mods,
        (x, y): (i32, i32),
    ) -> Option<Event> {
        let i = self.focus.filter(|_| self.open_combo().is_none())?;
        let it = &self.items[i];
        let on = self.at(it).contains(x, y) && self.clip_of(it).is_none_or(|v| v.contains(x, y));
        if matches!(input, hotkey::MouseInput::Press(_)) && !on {
            return None;
        }
        let Control::HotKey(h) = &mut self.items[i].control else {
            return None;
        };
        match h.mouse(input, held) {
            hotkey::Took::Pass => None,
            hotkey::Took::Redraw => Some(Event::Redraw),
            hotkey::Took::Changed => Some(Event::Changed(self.items[i].id)),
        }
    }

    /// Moves a focused arrangement's picked tile; `None` when something else has the focus.
    pub fn shove(&mut self, dir: arrange::Dir) -> Option<Event> {
        let i = self.focus.filter(|_| self.open_combo().is_none())?;
        let id = self.items[i].id;
        let Control::Arrange(a) = &mut self.items[i].control else {
            return None;
        };
        Some(if a.enabled && a.shove(dir) { Event::Changed(id) } else { Event::None })
    }

    /// `Event::None` for a key that is no arrow, page, Home or End.
    fn step_list(&mut self, i: usize, k: &Key) -> Event {
        let rect = self.at(&self.items[i]);
        let cm = self.rendered.controls.get();
        let Control::ListBox { list, .. } = &mut self.items[i].control else {
            return Event::None;
        };
        let visible = listbox::layout(list, rect, &cm).visible;
        let delta = match k {
            Key::Up => -1,
            Key::Down => 1,
            Key::PageUp => -(visible as i64),
            Key::PageDown => visible as i64,
            Key::Home => i64::MIN / 2,
            Key::End => i64::MAX / 2,
            _ => return Event::None,
        };
        let moved = list.step(delta, visible);
        Event::changed(self.items[i].id, moved)
    }

    pub fn key(&mut self, key: Key) -> Event {
        // An editing key that no field takes comes again as its flat key, and scrolls as that.
        let scroll = match key {
            Key::PageUp => Some(true),
            Key::PageDown => Some(false),
            Key::Edit(_) => return self.keyed(key),
            _ => None,
        };
        let e = self.keyed(key);
        self.scroll_buttons(scroll, e)
    }

    fn keyed(&mut self, key: Key) -> Event {
        let e = self.holding_tip(|f| f.key_now(key));
        self.follow_row();
        e
    }

    /// On a box that scrolls its buttons, after a key that `e` came of: a page `back` or on when no
    /// control took it, else the way to the button that the focus moved to or that did not show.
    fn scroll_buttons(&mut self, back: Option<bool>, e: Event) -> Event {
        let moved = self.with_fit(|fit, form| match (&e, back) {
            _ if !fit.scrolls_buttons() => false,
            (Event::None, Some(back)) => fit.turn_page(form, back),
            (Event::Redraw, _) => fit.reveal_focus(form),
            _ => false,
        });
        if moved == Some(true) { Event::Redraw } else { e }
    }

    /// Button `i`, which has the focus. One scrolled out of view shows first, so that all above it
    /// went by; the default answers from anywhere.
    fn press_by_key(&self, i: usize) -> Event {
        let hidden =
            (self.fit.as_ref()).is_some_and(|fit| fit.scrolls_buttons() && fit.hides_focus(self));
        match hidden && self.default_button() != Some(i) {
            true => Event::Redraw,
            false => Event::Pressed(self.items[i].id),
        }
    }

    fn key_now(&mut self, key: Key) -> Event {
        if key == Key::Edit(EditKey::Paste) {
            self.ask_paste();
        }
        if self.completion_key(&key) {
            return Event::Redraw;
        }
        // A control greyed through `item_mut` keeps the focus but takes no key; `set_enabled` parks
        // the focus instead.
        if self.focus.is_some_and(|i| !self.items[i].focusable()) {
            return match key {
                Key::Tab { back } => self.move_focus(back),
                Key::Escape => Event::Cancel,
                Key::GoBack | Key::Backspace => self.press_nav_back(),
                Key::Access(ch) => self.access_key(ch),
                Key::Char(ch) if !self.consent => self.access_key(ch),
                Key::Edit(k) => flat_key(&k).map_or(Event::None, |flat| self.key(flat)),
                _ => Event::None,
            };
        }
        let key = match key {
            Key::NewLine | Key::Enter => match self.focus.map(|i| &self.items[i].control) {
                Some(Control::Memo(m))
                    if self.open_combo().is_none() && m.enter_breaks == (key == Key::Enter) =>
                {
                    Key::Edit(EditKey::Insert("\n".into()))
                }
                _ => Key::Enter,
            },
            Key::DocEdge { end, select } => {
                if self.open_combo().is_none()
                    && let Some(i) = self.focus
                    && let Control::Memo(m) = &mut self.items[i].control
                {
                    let to = if end {
                        multiedit::Pos { line: usize::MAX, col: usize::MAX }
                    } else {
                        multiedit::Pos::default()
                    };
                    return if m.edit.place(to, select) { Event::Redraw } else { Event::None };
                }
                Key::Edit(if end { EditKey::End { select } } else { EditKey::Home { select } })
            }
            k => k,
        };
        if key == Key::Enter && self.retype_submit() {
            return Event::Redraw;
        }
        if matches!(key, Key::Edit(_) | Key::Char(_) | Key::Space | Key::Backspace | Key::Access(_))
            && let Some(i) = self.open_combo()
            && let Control::Combo(c) = &mut self.items[i].control
            && c.edit.is_some()
        {
            c.open = None;
        }
        // A field or spinner takes the editing key; elsewhere it degrades to its flat key. Above
        // the popup guard, since an open drop-list takes these keys too.
        if let Key::Edit(k) = &key {
            let open = self.open_combo().is_some();
            if !open
                && let Some(i) = self.focus
                && let Control::UpDown(u) = &mut self.items[i].control
            {
                let changed = u.key(k);
                return Event::changed(self.items[i].id, changed);
            }
            let to_field = !open
                && self.focus.is_some_and(|i| match &self.items[i].control {
                    Control::Edit { .. } | Control::Memo(_) => true,
                    Control::Combo(c) => c.edit.is_some(),
                    _ => false,
                });
            if !to_field {
                return match flat_key(k) {
                    Some(flat) => self.key(flat),
                    None => Event::None,
                };
            }
        }
        if let Some(i) = self.open_combo() {
            let id = self.items[i].id;
            return match &mut self.items[i].control {
                Control::Combo(c) => match c.key(key) {
                    Act::Picked(_) => Event::Changed(id),
                    Act::Redraw => Event::Redraw,
                    Act::None => Event::None,
                },
                Control::Color(b) => match key {
                    Key::Enter | Key::Space if let Some(k) = b.at_swatch => {
                        Event::changed(id, b.pick(k))
                    }
                    key if let Some(step) = grid_step(&key) => {
                        b.step(step);
                        Event::Redraw
                    }
                    Key::Escape | Key::Enter | Key::Space | Key::Tab { .. } => {
                        b.open = false;
                        Event::Redraw
                    }
                    Key::Access(ch) | Key::Char(ch) if b.other_key(ch) => Event::Pressed(id),
                    _ => Event::None,
                },
                _ => Event::None,
            };
        }
        match key {
            Key::Tab { back } => self.move_focus(back),
            Key::Escape => Event::Cancel,
            Key::Enter => match self.focus {
                _ if self.parked() => Event::None,
                _ if self.consent => match self.default_button() {
                    Some(d) => Event::Pressed(self.items[d].id),
                    None => Event::Default,
                },
                Some(i)
                    if matches!(
                        self.items[i].control,
                        Control::Button { .. } | Control::Link { .. }
                    ) =>
                {
                    self.press_by_key(i)
                }
                _ => Event::Default,
            },
            Key::Char(ch) => self.char_key(ch),
            Key::Access(ch) => self.access_key(ch),
            Key::GoBack => self.press_nav_back(),
            Key::Backspace if self.nav_back().is_some() => self.press_nav_back(),
            Key::Edit(k) => {
                // The guard at the top of `key` sends editing keys only to a
                // focused edit, memo or editable combo.
                let i = self.focus.expect("an editing key only reaches a focused control");
                let id = self.items[i].id;
                let changed = match &mut self.items[i].control {
                    Control::Edit { edit, .. } => edit.key(k).edited(),
                    Control::Memo(m) => m.edit.edit_key(k).edited(),
                    Control::Combo(_) => return self.combo_edit(i, k),
                    _ => unreachable!("an editing key only reaches an edit, memo or combo"),
                };
                if changed { Event::Changed(id) } else { Event::Redraw }
            }
            other => {
                let Some(i) = self.focus else {
                    return Event::None;
                };
                let steered = match (&self.items[i].control, self.items[i].steers, &other) {
                    (
                        Control::Edit { .. },
                        Some(list),
                        Key::Up | Key::Down | Key::PageUp | Key::PageDown,
                    ) => self.index_of(list),
                    _ => None,
                };
                if let Some(list) = steered {
                    return self.step_list(list, &other);
                }
                // A consent form's keyboard grants only through an Alt access key.
                let plain = !self.consent;
                let refusing = self.default_button() == Some(i);
                let (id, grows) = (self.items[i].id, self.items[i].grows);
                let rect = self.at(&self.items[i]);
                match (&mut self.items[i].control, other) {
                    (Control::Check { checked, mixed, .. }, Key::Space) if plain => {
                        toggle_check(checked, mixed);
                        Event::Changed(id)
                    }
                    (Control::IconList(l), key) if let Some(step) = grid_step(&key) => {
                        let lay =
                            icon_list_layout(l.flow, grows, rect, &self.rendered.controls.get());
                        let moved = l.step(step, &lay);
                        l.follow(&lay);
                        match (moved, l.keyed) {
                            (false, _) => Event::None,
                            (true, Some(_)) => Event::Redraw,
                            (true, None) => Event::Changed(id),
                        }
                    }
                    (Control::IconList(l), Key::Space) if l.keyed.is_some() => {
                        if l.pick_keyed() {
                            Event::Changed(id)
                        } else {
                            Event::None
                        }
                    }
                    (
                        Control::Arrange(a),
                        key @ (Key::Up | Key::Down | Key::Left | Key::Right | Key::Home | Key::End),
                    ) => {
                        let step = match key {
                            Key::Up | Key::Left => -1,
                            Key::Down | Key::Right => 1,
                            Key::Home => i64::MIN / 2,
                            _ => i64::MAX / 2,
                        };
                        if a.step(step) { Event::Changed(id) } else { Event::None }
                    }
                    (Control::Memo(m), key @ (Key::Up | Key::Down)) => {
                        if m.edit.step_lines(key == Key::Down, 1) {
                            Event::Redraw
                        } else {
                            Event::None
                        }
                    }
                    (Control::Memo(m), key @ (Key::PageUp | Key::PageDown)) => {
                        let rows = m.rows().max(1);
                        if m.edit.step_lines(key == Key::PageDown, rows) {
                            Event::Redraw
                        } else {
                            Event::None
                        }
                    }
                    (Control::Button { .. }, Key::Space) if plain || refusing => {
                        self.press_by_key(i)
                    }
                    (Control::Link { .. }, Key::Space) if plain => Event::Pressed(id),
                    (Control::Button { .. }, Key::Left) if plain => self.next_button(i, true),
                    (Control::Button { .. }, Key::Right) if plain => self.next_button(i, false),
                    (Control::Button { .. }, key @ (Key::Up | Key::Down)) if plain => {
                        self.button_in_row(i, key == Key::Up)
                    }
                    (Control::ListBox { list, .. }, Key::Space)
                        if list.checks.is_empty() && list.typed.under_way() =>
                    {
                        let cm = self.rendered.controls.get();
                        let visible = listbox::layout(list, rect, &cm).visible;
                        match list.jump(' ', visible) {
                            Some(true) => Event::Changed(id),
                            _ => Event::Redraw,
                        }
                    }
                    (Control::ListBox { list, .. }, Key::Space) => {
                        // With nothing picked, the focus mark sits on the first row.
                        let row = list.selected.unwrap_or(0);
                        if list.toggle(row) {
                            let cm = self.rendered.controls.get();
                            let visible = listbox::layout(list, rect, &cm).visible;
                            list.select(row, visible);
                            Event::Changed(id)
                        } else {
                            Event::None
                        }
                    }
                    (Control::Radio { .. }, Key::Space) if plain => {
                        Event::changed(id, self.pick_radio(i))
                    }
                    (Control::Radio { .. }, k @ (Key::Up | Key::Left | Key::Down | Key::Right))
                        if plain =>
                    {
                        match self.next_radio(i, matches!(k, Key::Up | Key::Left)) {
                            Some(j) => {
                                self.set_focus(Some(j));
                                Event::changed(self.items[j].id, self.pick_radio(j))
                            }
                            None => Event::None,
                        }
                    }
                    (Control::Color(b), Key::Space | Key::Drop) => {
                        b.open_by_key();
                        Event::Redraw
                    }
                    (
                        Control::Combo(c),
                        k @ (Key::Drop
                        | Key::Up
                        | Key::Down
                        | Key::Left
                        | Key::Right
                        | Key::Home
                        | Key::End
                        | Key::PageUp
                        | Key::PageDown),
                    ) => match c.key(k) {
                        Act::Picked(_) => Event::Changed(id),
                        _ => Event::Redraw,
                    },
                    (Control::ListBox { .. }, k) => self.step_list(i, &k),
                    (Control::Tree(tv), k) => {
                        let lay =
                            treeview::layout_without_text(tv, rect, &self.rendered.controls.get());
                        let ch = match k {
                            Key::Up => tv.step(-1, &lay),
                            Key::Down => tv.step(1, &lay),
                            Key::PageUp => tv.step(-(lay.rows as i64), &lay),
                            Key::PageDown => tv.step(lay.rows as i64, &lay),
                            Key::Home => tv.step(i64::MIN / 2, &lay),
                            Key::End => tv.step(i64::MAX / 2, &lay),
                            Key::Space if tv.typed.takes(' ') => {
                                tv.jump(' ', &lay).unwrap_or(false)
                            }
                            Key::Right => {
                                tv.expand_selected(&lay);
                                return Event::Redraw;
                            }
                            Key::Left => {
                                return Event::changed(id, tv.collapse_selected(&lay));
                            }
                            _ => return Event::None,
                        };
                        Event::changed(id, ch)
                    }
                    (Control::Calendar(cal), k) => {
                        let delta = match k {
                            Key::Left => -1,
                            Key::Right => 1,
                            Key::Up => -7,
                            Key::Down => 7,
                            _ => return Event::None,
                        };
                        Event::changed(id, cal.step_day(delta))
                    }
                    (Control::Time(tf), k) => match k {
                        Key::Up | Key::Down => {
                            Event::changed(id, tf.step(if k == Key::Up { 1 } else { -1 }))
                        }
                        Key::Left | Key::Right => {
                            tf.move_part(if k == Key::Left { -1 } else { 1 });
                            Event::Redraw
                        }
                        Key::Space => Event::changed(id, tf.char(' ')),
                        _ => Event::None,
                    },
                    (Control::UpDown(u), Key::Up) => Event::changed(id, u.step(1)),
                    (Control::UpDown(u), Key::Down) => Event::changed(id, u.step(-1)),
                    (Control::TrackBar(t), k) => {
                        let moved = match k {
                            Key::Left | Key::Down => t.step(-1),
                            Key::Right | Key::Up => t.step(1),
                            Key::Home => t.set(0),
                            Key::End => t.set(t.count - 1),
                            Key::PageUp => t.step(-(t.page as i32)),
                            Key::PageDown => t.step(t.page as i32),
                            _ => return Event::None,
                        };
                        self.track_keyed(i, moved)
                    }
                    _ => Event::None,
                }
            }
        }
    }

    /// Into a time, type-ahead in a combo, list or tree, else an access key, which a consent form
    /// takes with Alt only.
    fn char_key(&mut self, ch: char) -> Event {
        if let Some(i) = self.focus {
            let id = self.items[i].id;
            let rect = self.at(&self.items[i]);
            match &mut self.items[i].control {
                Control::Time(tf) => return Event::changed(id, tf.char(ch)),
                Control::Combo(c) => match c.key(Key::Char(ch)) {
                    Act::Picked(_) => return Event::Changed(id),
                    Act::Redraw => return Event::Redraw,
                    Act::None => {}
                },
                Control::ListBox { list, .. } if list.typed.takes(ch) => {
                    let visible =
                        listbox::layout(list, rect, &self.rendered.controls.get()).visible;
                    match list.jump(ch, visible) {
                        Some(true) => return Event::Changed(id),
                        // The letter belongs to a row's name.
                        Some(false) => return Event::Redraw,
                        None => {}
                    }
                }
                // A letter meant for another window must not move the pick of a consent prompt.
                Control::Tree(tv) if !self.consent && tv.typed.takes(ch) => {
                    let cm = self.rendered.controls.get();
                    let lay = treeview::layout_without_text(tv, rect, &cm);
                    match tv.jump(ch, &lay) {
                        Some(true) => return Event::Changed(id),
                        Some(false) => return Event::Redraw,
                        None => {}
                    }
                }
                _ => {}
            }
        }
        if self.consent {
            return Event::None;
        }
        self.access_key(ch)
    }

    pub fn nav_back(&self) -> Option<usize> {
        self.items.iter().position(|it| it.nav_back)
    }

    fn press_nav_back(&self) -> Event {
        match self.nav_back().map(|i| &self.items[i]) {
            Some(it) if it.focusable() => Event::Pressed(it.id),
            _ => Event::None,
        }
    }

    fn access_key(&mut self, ch: char) -> Event {
        let key = ch.to_lowercase().next().unwrap_or(ch);
        let Some(i) = self.items.iter().position(|it| it.mnemonic() == Some(key)) else {
            return Event::None;
        };
        let id = self.items[i].id;
        match &mut self.items[i].control {
            Control::Check { checked, mixed, .. } => {
                toggle_check(checked, mixed);
                self.set_focus(Some(i));
                Event::Changed(id)
            }
            Control::Radio { .. } => {
                self.set_focus(Some(i));
                let ch = self.pick_radio(i);
                if ch { Event::Changed(id) } else { Event::Redraw }
            }
            Control::Button { .. } => {
                self.set_focus(Some(i));
                self.press_by_key(i)
            }
            Control::Label { .. } => self.focus_after(i),
            _ => Event::None,
        }
    }
}
