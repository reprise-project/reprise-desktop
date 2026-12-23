use crate::controls::arrange;
use crate::controls::combo::Act;
use crate::controls::hotkey;
use crate::controls::iconlist;
use crate::controls::listbox;
use crate::controls::multiedit;
use crate::controls::treeview;
use crate::textedit::EditKey;

use super::item::Item;
use super::layout::icon_list_layout;
use super::state::toggle_check;
use super::{Control, Event, Form};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Tab {
        back: bool,
    },
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Space,
    Enter,
    Escape,
    Backspace,
    /// Alt+Left, which presses the round Back button ([`Item::nav_back`]) wherever the focus is.
    GoBack,
    Char(char),
    /// Alt+letter: the access key, whichever control has the focus. A
    /// bare `Char` reaches a focused edit field, list or combo first;
    /// this never does (Alt+B on Run presses Browse...).
    Access(char),
    Edit(EditKey),
    Drop,
    /// Ctrl+Enter, which a host reads only for a form: a new line in a
    /// focused memo (Enter in one whose `enter_breaks` is on), and Enter anywhere else.
    NewLine,
    /// Ctrl+Home, or Ctrl+End when `end`, Shift to `select`: a focused
    /// memo's caret to its first or last character, and Home or End
    /// anywhere else.
    DocEdge {
        end: bool,
        select: bool,
    },
}

/// The dialog key a keysym stands for before any editing-key reading, or `None`; one table for every host.
pub fn special_key(sym: u32, shift: bool, alt: bool) -> Option<Key> {
    use crate::textedit::keysym;
    Some(match sym {
        keysym::TAB => Key::Tab { back: shift },
        keysym::ISO_LEFT_TAB => Key::Tab { back: true },
        keysym::RETURN | keysym::KP_ENTER => Key::Enter,
        keysym::ESCAPE => Key::Escape,
        keysym::UP | keysym::KP_UP => Key::Up,
        keysym::DOWN | keysym::KP_DOWN if alt => Key::Drop,
        keysym::DOWN | keysym::KP_DOWN => Key::Down,
        keysym::PAGE_UP | keysym::KP_PAGE_UP => Key::PageUp,
        keysym::PAGE_DOWN | keysym::KP_PAGE_DOWN => Key::PageDown,
        keysym::F4 => Key::Drop,
        _ => return None,
    })
}

/// The way Ctrl+arrow `sym` moves a focused arrangement's picked tile
/// ([`Form::shove`]), or `None` for any other press.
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

/// What `key` stands for with Ctrl held, for a host reading a form:
/// Ctrl+Enter is [`Key::NewLine`] and Ctrl+Home / Ctrl+End are
/// [`Key::DocEdge`], which `textedit::key_for` folds into Home and End.
pub fn ctrl_key(key: Key) -> Key {
    match key {
        Key::Enter => Key::NewLine,
        Key::Edit(EditKey::Home { select }) => Key::DocEdge { end: false, select },
        Key::Edit(EditKey::End { select }) => Key::DocEdge { end: true, select },
        k => k,
    }
}

/// The flat dialog key an editing key stands for when it is not going into an edit field,
/// or `None`. Public so a host with a control of its own beside a form degrades keys the same way.
pub fn flat_key(k: &EditKey) -> Option<Key> {
    Some(match k {
        EditKey::Left { .. } => Key::Left,
        EditKey::Right { .. } => Key::Right,
        EditKey::Home { .. } => Key::Home,
        EditKey::End { .. } => Key::End,
        EditKey::Backspace { .. } => Key::Backspace,
        // Space works the focused control; as Key::Char(' ') it would be taken for an access key.
        EditKey::Insert(s) if s == " " => Key::Space,
        // A one-character insert is an access key or a combo's
        // type-ahead; anything longer (a paste) is not.
        EditKey::Insert(s) => {
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Key::Char(c),
                _ => return None,
            }
        }
        EditKey::Delete { .. }
        | EditKey::SelectAll
        | EditKey::Copy
        | EditKey::Cut
        | EditKey::Paste
        | EditKey::Undo
        | EditKey::Redo
        | EditKey::DeleteSurrounding { .. } => return None,
    })
}

impl Form {
    fn track_keyed(&mut self, i: usize, moved: bool) -> Event {
        if moved {
            self.rehit_thumb(i);
        }
        self.changed(i, moved)
    }

    /// Whether a hot-key field has the focus, and no drop-down is open over it.
    pub fn hotkey_focused(&self) -> bool {
        let at = self.focus.filter(|_| self.open_combo().is_none());
        matches!(
            at.and_then(|i| self.items.get(i)),
            Some(Item {
                control: Control::HotKey(_),
                ..
            })
        )
    }

    /// The window lost the keyboard: a focused hot-key field forgets the
    /// modifiers it saw go down, whose releases go elsewhere
    /// ([`HotKey::blur`](crate::controls::hotkey::HotKey::blur)). `true` when one was focused, to be redrawn.
    pub fn blur_hotkey(&mut self) -> bool {
        match self.focus.and_then(|i| self.items.get_mut(i)) {
            Some(Item {
                control: Control::HotKey(h),
                ..
            }) => {
                h.blur();
                true
            }
            _ => false,
        }
    }

    /// A raw key for a focused hot-key field, pressed (`down`) or released. Hosts call this
    /// before reading the key as a dialog key, and read it that way only on `None`. `name` is
    /// xkb's lower-case keysym name, `held` the seat's modifiers. See [`HotKey::key`](crate::controls::hotkey::HotKey::key).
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

    /// [`Form::hotkey_key`] for a wheel turn anywhere or a button press on the field at `(x,
    /// y)` ([`hotkey::HotKey::mouse`]).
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

    /// Ctrl+arrow for a focused arrangement: its picked tile moves ([`arrange::Arrange::shove`]).
    /// `None` when something else has the focus, which then reads the press as usual.
    pub fn shove(&mut self, dir: arrange::Dir) -> Option<Event> {
        let i = self.focus.filter(|_| self.open_combo().is_none())?;
        let id = self.items[i].id;
        let Control::Arrange(a) = &mut self.items[i].control else {
            return None;
        };
        Some(if a.enabled && a.shove(dir) {
            Event::Changed(id)
        } else {
            Event::None
        })
    }

    /// List box `i` moved by an arrow, page, Home or End key; `Event::None` for any other key.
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
        let ch = list.step(delta, visible);
        self.changed(i, ch)
    }

    pub fn key(&mut self, key: Key) -> Event {
        let e = self.holding_tip(|f| f.key_now(key));
        self.follow_row();
        e
    }

    fn key_now(&mut self, key: Key) -> Event {
        if key == Key::Edit(EditKey::Paste) {
            self.ask_paste();
        }
        if self.completion_key(&key) {
            return Event::Redraw;
        }
        // A control greyed through `item_mut` keeps the focus but takes no key. `set_enabled`
        // parks the focus instead, and a parked Enter below presses nothing either.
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
                        multiedit::Pos {
                            line: usize::MAX,
                            col: usize::MAX,
                        }
                    } else {
                        multiedit::Pos::default()
                    };
                    return if m.edit.place(to, select) {
                        Event::Redraw
                    } else {
                        Event::None
                    };
                }
                Key::Edit(if end {
                    EditKey::End { select }
                } else {
                    EditKey::Home { select }
                })
            }
            k => k,
        };
        if key == Key::Enter && self.retype_submit() {
            return Event::Redraw;
        }
        // Typing into an editable combo closes its list.
        if matches!(
            key,
            Key::Edit(_) | Key::Char(_) | Key::Space | Key::Backspace | Key::Access(_)
        ) && let Some(i) = self.open_combo()
            && let Control::Combo(c) = &mut self.items[i].control
            && c.edit.is_some()
        {
            c.open = None;
        }
        // An editing key goes to a focused edit field or spinner that takes it; elsewhere it
        // degrades to its flat key. Above the popup guard, since an open drop-list takes these keys too.
        if let Key::Edit(k) = &key {
            let open = self.open_combo().is_some();
            if !open
                && let Some(i) = self.focus
                && let Control::UpDown(u) = &mut self.items[i].control
                && let Some(ch) = u.key(k)
            {
                return self.changed(i, ch);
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
                    Event::Pressed(self.items[i].id)
                }
                _ => Event::Default,
            },
            Key::Char(ch) => self.char_key(ch),
            Key::Access(ch) => self.access_key(ch),
            Key::GoBack => self.press_nav_back(),
            Key::Backspace
                if self.nav_back().is_some()
                    && !(self.focus)
                        .is_some_and(|i| matches!(self.items[i].control, Control::UpDown(_))) =>
            {
                self.press_nav_back()
            }
            Key::Edit(k) => {
                // The guard at the top of `key` sends editing keys only to a
                // focused edit, memo or editable combo.
                let i = self
                    .focus
                    .expect("an editing key only reaches a focused control");
                let id = self.items[i].id;
                let changed = match &mut self.items[i].control {
                    Control::Edit { edit, .. } => edit.key(k).edited(),
                    Control::Memo(m) => m.edit.edit_key(k).edited(),
                    Control::Combo(_) => return self.combo_edit(i, k),
                    _ => unreachable!("an editing key only reaches an edit, memo or combo"),
                };
                if changed {
                    Event::Changed(id)
                } else {
                    Event::Redraw
                }
            }
            other => {
                let Some(i) = self.focus else {
                    return Event::None;
                };
                if other == Key::Space
                    && let Some(ev) = self.combo_typed(i, " ")
                {
                    return ev;
                }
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
                    (Control::Memo(m), Key::Space) => {
                        if m.edit.edit_key(EditKey::Insert(" ".into())).edited() {
                            Event::Changed(id)
                        } else {
                            Event::Redraw
                        }
                    }
                    (
                        Control::IconList(l),
                        key @ (Key::Up | Key::Down | Key::Left | Key::Right | Key::Home | Key::End),
                    ) => {
                        let step = match key {
                            Key::Up => iconlist::Step::Up,
                            Key::Down => iconlist::Step::Down,
                            Key::Left => iconlist::Step::Left,
                            Key::Right => iconlist::Step::Right,
                            Key::Home => iconlist::Step::Home,
                            _ => iconlist::Step::End,
                        };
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
                            Key::Up | Key::Left => arrange::Step::Back,
                            Key::Down | Key::Right => arrange::Step::Forward,
                            Key::Home => arrange::Step::First,
                            _ => arrange::Step::Last,
                        };
                        if a.step(step) {
                            Event::Changed(id)
                        } else {
                            Event::None
                        }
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
                    (Control::Button { .. }, Key::Space) if plain || refusing => Event::Pressed(id),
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
                        // With nothing picked, Space acts on the first row, where the mark sits.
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
                        let ch = self.pick_radio(i);
                        self.changed(i, ch)
                    }
                    (Control::Radio { .. }, Key::Up | Key::Left) if plain => {
                        match self.next_radio(i, true) {
                            Some(j) => {
                                self.set_focus(Some(j));
                                let ch = self.pick_radio(j);
                                self.changed(j, ch)
                            }
                            None => Event::None,
                        }
                    }
                    (Control::Radio { .. }, Key::Down | Key::Right) if plain => {
                        match self.next_radio(i, false) {
                            Some(j) => {
                                self.set_focus(Some(j));
                                let ch = self.pick_radio(j);
                                self.changed(j, ch)
                            }
                            None => Event::None,
                        }
                    }
                    (Control::Color(b), Key::Space | Key::Drop) => {
                        b.open = true;
                        b.at = None;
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
                                let ch = tv.collapse_selected(&lay);
                                return self.changed(i, ch);
                            }
                            _ => return Event::None,
                        };
                        self.changed(i, ch)
                    }
                    (Control::Calendar(cal), k) => {
                        let delta = match k {
                            Key::Left => -1,
                            Key::Right => 1,
                            Key::Up => -7,
                            Key::Down => 7,
                            _ => return Event::None,
                        };
                        let ch = cal.step_day(delta);
                        self.changed(i, ch)
                    }
                    (Control::Time(tf), k) => match k {
                        Key::Up | Key::Down => {
                            let ch = tf.step(if k == Key::Up { 1 } else { -1 });
                            self.changed(i, ch)
                        }
                        Key::Left | Key::Right => {
                            tf.move_part(if k == Key::Left { -1 } else { 1 });
                            Event::Redraw
                        }
                        Key::Space => {
                            let ch = tf.char(' ');
                            self.changed(i, ch)
                        }
                        _ => Event::None,
                    },
                    (Control::UpDown(u), Key::Up) => {
                        let ch = u.step(1);
                        self.changed(i, ch)
                    }
                    (Control::UpDown(u), Key::Down) => {
                        let ch = u.step(-1);
                        self.changed(i, ch)
                    }
                    (Control::UpDown(u), Key::Backspace) => {
                        let ch = u.backspace();
                        self.changed(i, ch)
                    }
                    (Control::UpDown(u), k @ (Key::Left | Key::Right | Key::Home | Key::End)) => {
                        let k = match k {
                            Key::Left => EditKey::Left {
                                select: false,
                                word: false,
                            },
                            Key::Right => EditKey::Right {
                                select: false,
                                word: false,
                            },
                            Key::Home => EditKey::Home { select: false },
                            _ => EditKey::End { select: false },
                        };
                        u.key(&k);
                        Event::Redraw
                    }
                    (Control::TrackBar(t), Key::Left | Key::Down) => {
                        let ch = t.step(-1);
                        self.track_keyed(i, ch)
                    }
                    (Control::TrackBar(t), Key::Right | Key::Up) => {
                        let ch = t.step(1);
                        self.track_keyed(i, ch)
                    }
                    (Control::TrackBar(t), Key::Home) => {
                        let ch = t.set(0);
                        self.track_keyed(i, ch)
                    }
                    (Control::TrackBar(t), Key::End) => {
                        let ch = t.set(t.count - 1);
                        self.track_keyed(i, ch)
                    }
                    (Control::TrackBar(t), Key::PageUp) => {
                        let ch = t.step(-(t.page as i32));
                        self.track_keyed(i, ch)
                    }
                    (Control::TrackBar(t), Key::PageDown) => {
                        let ch = t.step(t.page as i32);
                        self.track_keyed(i, ch)
                    }
                    // A space in a field is text; it only presses or
                    // toggles the controls that have nothing to type in.
                    (Control::Edit { edit, .. }, Key::Space) => {
                        let changed = edit.key(EditKey::Insert(" ".into())).edited();
                        if changed {
                            Event::Changed(id)
                        } else {
                            Event::Redraw
                        }
                    }
                    _ => Event::None,
                }
            }
        }
    }

    /// A typed character: a digit into a spinner, a letter into a combo, list box or tree
    /// (type-ahead), else an access key, except on a consent form, which takes those with Alt only.
    fn char_key(&mut self, ch: char) -> Event {
        if let Some(i) = self.focus {
            if let Some(ev) = self.combo_typed(i, &ch.to_string()) {
                return ev;
            }
            let id = self.items[i].id;
            let rect = self.at(&self.items[i]);
            match &mut self.items[i].control {
                Control::Memo(m) => {
                    let changed = m.edit.edit_key(EditKey::Insert(ch.to_string())).edited();
                    return if changed {
                        Event::Changed(id)
                    } else {
                        Event::Redraw
                    };
                }
                Control::Edit { edit, .. } => {
                    let changed = edit.key(EditKey::Insert(ch.to_string())).edited();
                    return if changed {
                        Event::Changed(id)
                    } else {
                        Event::Redraw
                    };
                }
                Control::Time(tf) if tf.enabled && (ch.is_ascii_alphanumeric() || ch == ':') => {
                    let changed = tf.char(ch);
                    return self.changed(i, changed);
                }
                Control::UpDown(u) if ch.is_ascii_digit() => {
                    let changed = u.digit(ch);
                    return if changed {
                        Event::Changed(id)
                    } else {
                        Event::Redraw
                    };
                }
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
                        // The letter belongs to a row's name: it is no access key.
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

    /// The round Back button's index ([`Item::nav_back`]), if the form has one.
    pub fn nav_back(&self) -> Option<usize> {
        self.items.iter().position(|it| it.nav_back)
    }

    /// Alt+Left or a Backspace outside an edit field: the round Back button pressed while it is
    /// live.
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
                if ch {
                    Event::Changed(id)
                } else {
                    Event::Redraw
                }
            }
            Control::Button { .. } => {
                self.set_focus(Some(i));
                Event::Pressed(id)
            }
            Control::Label { .. } => self.focus_after(i),
            _ => Event::None,
        }
    }
}
