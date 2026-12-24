use super::{CHROME_ORDER, DlgMode, Event, FOCUS_ORDER, FileDlg, Focus, TOOLBAR_VIEWS};
use crate::controls::combo;
use crate::controls::form;
use crate::controls::iconview::IconMove;
use crate::controls::metrics::ControlMetrics;
use crate::controls::shellview;
use crate::pointer::Nav;
use crate::raster::Rect;
use crate::selection::Mods;
use crate::text::access_key;
use crate::textedit::{EditKey, TextEdit, keysym};

/// Hosts send Left, Right, Home, End and typed letters as edit keys, which only File name edits
/// with.
fn flat(key: form::Key) -> form::Key {
    match key {
        form::Key::Edit(ek) => form::flat_key(&ek).unwrap_or(form::Key::Edit(ek)),
        k => k,
    }
}

fn redraw_unless_none(a: combo::Act) -> Event {
    match a {
        combo::Act::None => Event::None,
        _ => Event::Redraw,
    }
}

impl FileDlg {
    fn lookin_key(&mut self, key: form::Key) -> Event {
        match self.lookin.key(key) {
            combo::Act::Picked(i) => match self.lookin_target(i) {
                Some(id) => Event::NeedListing(id),
                None => Event::Redraw,
            },
            a => redraw_unless_none(a),
        }
    }

    /// Alt+letter; a letter no label has goes to the extra rows.
    fn access_press(&mut self, ch: char) -> Event {
        let key = Some(ch.to_lowercase().next().unwrap_or(ch));
        let labels = self.labels();
        let focus = match () {
            _ if key == access_key(&labels.lookin) && !self.glass() => Focus::LookIn,
            _ if key == access_key(&labels.filename) => Focus::FileName,
            _ if key == access_key(&labels.filetype) && self.has_types() => Focus::FileType,
            _ if key == access_key(&labels.accept) => Focus::Accept,
            _ => {
                let taken = self
                    .extra
                    .as_mut()
                    .is_some_and(|(f, _)| f.key(form::Key::Access(ch)) != form::Event::None);
                if !taken {
                    return Event::None;
                }
                Focus::Extra
            }
        };
        self.lookin.open = None;
        self.filetype.open = None;
        self.focus = focus;
        if focus == Focus::Accept {
            return self.activate(true);
        }
        Event::Redraw
    }

    fn toolbar_key(&mut self, key: form::Key, space: bool) -> Event {
        let Some(at) = self.toolbar_stop() else {
            return Event::None;
        };
        let to = match key {
            form::Key::Left | form::Key::Right => self.toolbar.step(at, key == form::Key::Left),
            form::Key::Home => self.toolbar.first_live(),
            form::Key::End => self.toolbar.step(self.toolbar.items.len(), true),
            _ => None,
        };
        match key {
            form::Key::Left | form::Key::Right | form::Key::Home | form::Key::End => match to {
                Some(i) if i != at => {
                    self.toolbar_at = i;
                    Event::Redraw
                }
                _ => Event::None,
            },
            form::Key::Down if at == TOOLBAR_VIEWS => self.toolbar_click(at),
            form::Key::Enter => self.toolbar_key_click(at),
            _ if space => self.toolbar_key_click(at),
            _ => Event::None,
        }
    }

    /// New Folder hands the keyboard to the list, so the Enter that commits the name does not make
    /// another folder.
    fn toolbar_key_click(&mut self, at: usize) -> Event {
        let ev = self.toolbar_click(at);
        if matches!(ev, Event::CreateFolder(_)) {
            self.focus = Focus::Shell;
        }
        ev
    }

    fn advance_focus(&mut self, back: bool, r: Rect, cm: &ControlMetrics) {
        if self.focus == Focus::Extra
            && let Some((f, _)) = &mut self.extra
            && f.tab_no_wrap(back)
        {
            return;
        }
        self.step_focus(back);
        if self.focus == Focus::Extra {
            let entered = match &mut self.extra {
                Some((f, _)) => f.focus_edge(back),
                None => false,
            };
            if !entered {
                self.step_focus(back);
            }
        }
        if self.focus == Focus::Places {
            // The focus mark starts on the folder shown.
            self.places.cursor = None;
            if let Some(i) = self.places.keyed() {
                let bar = self.places_rect(r, cm);
                self.places.reveal(i, bar, cm);
            }
        }
    }

    fn step_focus(&mut self, back: bool) {
        let order: &[Focus] = match self.glass() {
            true => &CHROME_ORDER,
            false => &FOCUS_ORDER,
        };
        let i = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        let n = order.len() as i32;
        let step = if back { -1 } else { 1 };
        let next = (i as i32 + step).rem_euclid(n);
        self.focus = order[next as usize];
        let skip = match self.focus {
            Focus::FileType => !self.has_types(),
            Focus::ToolBar => self.toolbar_stop().is_none(),
            Focus::NavPane => !self.chrome.pane,
            Focus::Places => !self.places_shown(),
            _ => false,
        };
        if skip {
            return self.step_focus(back);
        }
        match self.focus {
            Focus::Address => self.chrome.nav.crumbs.start_edit(),
            Focus::Search => self.chrome.nav.search.focus(),
            Focus::ToolBar => self.toolbar_at = self.toolbar.first_live().unwrap_or(0),
            Focus::Commands if self.chrome.bar.focus.is_none() => {
                self.chrome.bar.focus = Some(crate::controls::commandbar::Hit::Item(0));
            }
            _ => {}
        }
    }

    /// Folder mode has no Files of type row.
    pub(super) fn has_types(&self) -> bool {
        self.fields.mode != DlgMode::Folder
    }

    /// The default action: opens a selected folder, else accepts the field's names, else the
    /// focused file, else in folder mode the open folder as `.`.
    pub(super) fn activate(&mut self, from_button: bool) -> Event {
        if self.focus == Focus::Places {
            return match self.places.keyed() {
                Some(i) => {
                    self.places.pick(i);
                    Event::NeedPlace(i)
                }
                None => Event::None,
            };
        }
        // `shell_click` writes the selection into the field, so a folder whose name the field holds
        // is opened, not accepted as a file. A typed name wins, except over Enter in Save's list,
        // where the field keeps the typed name while a folder is selected.
        let folder_pick = self.fields.mode == DlgMode::Folder && from_button;
        let in_list =
            self.fields.mode == DlgMode::Save && self.focus == Focus::Shell && !from_button;
        let focused = self.shell.selection.picked();
        if let Some(entry) = focused.and_then(|i| self.shell.entries.get(i))
            && entry.is_dir
            && (in_list || self.filename.text().is_empty() || self.filename.text() == entry.name)
        {
            if folder_pick {
                return Event::Accept(vec![self.pick_name(entry)]);
            }
            let (id, name) = (entry.id, entry.name.clone());
            return self.enter(id, &name);
        }
        let names = self.names();
        if let [name] = &names[..]
            && let Some(ev) = self.take_wildcard(name)
        {
            return ev;
        }
        if !names.is_empty() {
            return Event::Accept(self.pick_names(names));
        }
        if let Some(entry) = focused.and_then(|i| self.shell.entries.get(i)) {
            if !entry.is_dir {
                return Event::Accept(vec![self.pick_name(entry)]);
            }
            let (id, name) = (entry.id, entry.name.clone());
            return self.enter(id, &name);
        }
        if self.fields.mode == DlgMode::Folder {
            return Event::Accept(vec![".".into()]);
        }
        Event::None
    }

    /// Whether the last part of `name` holds `*` or `?` and no listed entry has that name. Folder
    /// mode takes no pattern.
    pub(super) fn is_pattern(&self, name: &str) -> bool {
        let pattern = name.rsplit('/').next().unwrap_or(name);
        self.fields.mode != DlgMode::Folder
            && pattern.contains(['*', '?'])
            && !self.reads_as_one()
            && !self.shell.entries.iter().any(|e| e.name == name)
    }

    fn take_wildcard(&self, name: &str) -> Option<Event> {
        let dir = name.rfind('/').map_or("", |i| &name[..=i]);
        self.is_pattern(name).then(|| Event::Wildcard {
            dir: dir.to_string(),
            name: name.to_string(),
        })
    }

    /// `ch` is the keystroke's literal character, for the shell view's type-ahead; `r` is the rect
    /// `draw` was given.
    pub fn key(&mut self, r: Rect, key: form::Key, ch: Option<char>, mods: Mods) -> Event {
        let before = self.filetype.selected;
        let cm = self.drawn.0.get();
        let ev = self.key_inner(r, key, ch, mods, &cm);
        self.filter_event(before, ev)
    }

    /// `ev`, or `FilterChanged` when Files of type moved, which also drops a typed pattern.
    pub(super) fn filter_event(&mut self, before: usize, ev: Event) -> Event {
        let ev = self.left_address(ev);
        self.match_name_and_type(before);
        if self.filetype.selected != before && matches!(ev, Event::Redraw | Event::None) {
            self.wildcard = None;
            self.end_found_for_relist();
            Event::FilterChanged(self.filetype.selected)
        } else {
            ev
        }
    }

    fn key_inner(
        &mut self,
        r: Rect,
        key: form::Key,
        ch: Option<char>,
        mods: Mods,
        cm: &ControlMetrics,
    ) -> Event {
        if matches!(key, form::Key::Escape) && (self.cancel_marquee() || self.cancel_column()) {
            return Event::Redraw;
        }
        if self.context.is_some() {
            return self.context_key(key);
        }
        if self.shell.edit.is_some() {
            return self.rename_key(key);
        }
        if self.views_open {
            return match key {
                form::Key::Escape | form::Key::Drop => {
                    self.views_open = false;
                    Event::Redraw
                }
                _ => Event::None,
            };
        }
        if let form::Key::Access(ch) = key {
            return self.access_press(ch);
        }
        if !matches!(key, form::Key::Tab { .. })
            && let Some(ev) = self.chrome_key(&key, r)
        {
            return ev;
        }
        if self.focus == Focus::FileName && self.complete.nav_key(&mut self.filename, &key) {
            return Event::Redraw;
        }
        // A dropped list owns the keyboard.
        if self.lookin.open.is_some() {
            return self.lookin_key(flat(key));
        }
        if self.filetype.open.is_some() {
            return redraw_unless_none(self.filetype.key(flat(key)));
        }
        if self.focus == Focus::Extra && !matches!(key, form::Key::Tab { .. }) {
            let open = self.extra_list_open();
            match key {
                form::Key::Escape | form::Key::Enter if !open => {}
                _ => {
                    return match &mut self.extra {
                        Some((f, _)) => match f.key(key) {
                            form::Event::None => Event::None,
                            _ => Event::Redraw,
                        },
                        None => Event::None,
                    };
                }
            }
        }
        if matches!(key, form::Key::Escape) {
            return Event::Cancel;
        }
        if let form::Key::Tab { back } = key {
            self.advance_focus(back, r, cm);
            return Event::Redraw;
        }
        // Hosts send Space as typed text, which File name keeps; a push button takes it as Enter.
        let space = match &key {
            form::Key::Space => true,
            form::Key::Edit(EditKey::Insert(s)) => s == " ",
            _ => false,
        };
        if !matches!(self.focus, Focus::FileName | Focus::Address | Focus::Search)
            && matches!(
                key,
                form::Key::Backspace | form::Key::Edit(EditKey::Backspace { .. })
            )
        {
            return self.up();
        }
        if self.focus == Focus::ToolBar {
            return self.toolbar_key(flat(key), space);
        }
        let pressed = matches!(key, form::Key::Enter)
            || (space && matches!(self.focus, Focus::Accept | Focus::Cancel | Focus::Places));
        if pressed && self.focus != Focus::Cancel {
            return self.activate(false);
        }
        if pressed && self.focus == Focus::Cancel {
            return Event::Cancel;
        }
        match self.focus {
            Focus::FileName => match key {
                form::Key::Edit(ek) => {
                    if self.complete.edit(&mut self.filename, ek) {
                        self.typed = self.filename.text().to_string();
                        Event::Redraw
                    } else {
                        Event::None
                    }
                }
                _ => Event::None,
            },
            Focus::FileType => redraw_unless_none(self.filetype.key(flat(key))),
            Focus::LookIn => self.lookin_key(flat(key)),
            Focus::Accept
            | Focus::Cancel
            | Focus::Extra
            | Focus::Address
            | Focus::Search
            | Focus::Commands
            | Focus::NavPane
            | Focus::ToolBar => Event::None,
            Focus::Places => {
                let next = match key {
                    form::Key::Up => self.places.step(false),
                    form::Key::Down => self.places.step(true),
                    _ => None,
                };
                match next {
                    Some(i) => {
                        let bar = self.places_rect(r, cm);
                        self.places.reveal(i, bar, cm);
                        Event::Redraw
                    }
                    None => Event::None,
                }
            }
            Focus::Shell => {
                let lay = self.shell_layout(r, cm);
                self.shell_key(key, ch, &lay, mods)
            }
        }
    }

    /// The dialog's shortcuts, read before [`FileDlg::key`]. `None` leaves the key to it, so File
    /// name, the rename box, the menus and open lists keep their editing keys.
    pub fn shortcut(
        &mut self,
        r: Rect,
        sym: u32,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> Option<Event> {
        if self.popup_open() {
            return None;
        }
        if let Some(ev) = self.chrome_shortcut(sym, ctrl, alt) {
            return Some(ev);
        }
        let letter = |c: char| char::from_u32(sym | 0x20) == Some(c);
        let plain = !ctrl && !shift && !alt;
        match sym {
            keysym::F5 if !ctrl && !alt => return Some(Event::Refresh),
            _ if ctrl && !shift && !alt && letter('r') => return Some(Event::Refresh),
            _ if ctrl && !shift && !alt && letter('h') => return Some(self.toggle_hidden()),
            keysym::LEFT | keysym::KP_LEFT if alt && !ctrl => return Some(self.nav(Nav::Back)),
            keysym::RIGHT | keysym::KP_RIGHT if alt && !ctrl => {
                return Some(self.nav(Nav::Forward));
            }
            keysym::UP | keysym::KP_UP if alt && !ctrl => return Some(self.up()),
            _ if ctrl && shift && !alt && letter('n') => return Some(self.new_folder()),
            _ => {}
        }
        if self.focus != Focus::Shell {
            return None;
        }
        match sym {
            keysym::F2 if plain => Some(self.begin_rename()),
            keysym::DELETE | keysym::KP_DELETE if !ctrl && !alt => {
                Some(self.delete_selected(shift))
            }
            keysym::MENU => Some(self.context_from_keys(r)),
            keysym::F10 if shift && !ctrl && !alt => Some(self.context_from_keys(r)),
            _ if ctrl && !shift && !alt && letter('a') => {
                if !self.multi() {
                    return Some(Event::None);
                }
                self.shell.selection.select_all(self.shell.entries.len());
                self.sync_name_field();
                Some(Event::Redraw)
            }
            _ => None,
        }
    }

    /// Selects the name without its extension; does nothing on a search result.
    pub(super) fn begin_rename(&mut self) -> Event {
        if self.found_shown() {
            return Event::None;
        }
        let Some(i) = self.shell.selection.single() else {
            return Event::None;
        };
        let Some(e) = self.shell.entries.get(i) else {
            return Event::None;
        };
        self.focus = Focus::Shell;
        self.shell.edit = Some((i, TextEdit::rename(&e.name, e.is_dir)));
        self.renames += 1;
        Event::Redraw
    }

    pub(super) fn commit_rename(&mut self) -> Event {
        let Some((i, ed)) = self.shell.edit.take() else {
            return Event::None;
        };
        let to = ed.text().trim();
        match self.shell.entries.get(i) {
            Some(e) if !to.is_empty() && to != e.name => Event::Rename {
                from: e.name.clone(),
                to: to.to_string(),
            },
            _ => Event::Redraw,
        }
    }

    /// The rename box takes every key.
    fn rename_key(&mut self, key: form::Key) -> Event {
        let ek = match key {
            form::Key::Enter | form::Key::NewLine | form::Key::Tab { .. } => {
                return self.commit_rename();
            }
            form::Key::Escape => {
                self.shell.edit = None;
                return Event::Redraw;
            }
            form::Key::Edit(ek) => ek,
            form::Key::Backspace => EditKey::Backspace { word: false },
            form::Key::Space => EditKey::Insert(" ".into()),
            form::Key::Char(c) => EditKey::Insert(c.to_string()),
            form::Key::Left => EditKey::Left {
                select: false,
                word: false,
            },
            form::Key::Right => EditKey::Right {
                select: false,
                word: false,
            },
            form::Key::Home => EditKey::Home { select: false },
            form::Key::End => EditKey::End { select: false },
            _ => return Event::None,
        };
        let changed = self
            .shell
            .edit
            .as_mut()
            .is_some_and(|(_, ed)| ed.key(ek).changed());
        if changed { Event::Redraw } else { Event::None }
    }

    pub(super) fn delete_selected(&self, erase: bool) -> Event {
        let names: Vec<String> = self.selected().iter().map(|e| e.name.clone()).collect();
        if names.is_empty() || self.found_shown() {
            Event::None
        } else {
            Event::Delete { names, erase }
        }
    }

    fn shell_key(
        &mut self,
        key: form::Key,
        ch: Option<char>,
        lay: &shellview::Layout,
        mods: Mods,
    ) -> Event {
        if matches!(key, form::Key::Space) && self.multi() && mods.ctrl {
            if let Some(i) = self.shell.selection.focus {
                self.shell.selection.click(
                    i,
                    Mods {
                        ctrl: true,
                        shift: false,
                    },
                );
                self.sync_name_field();
                return Event::Redraw;
            }
            return Event::None;
        }
        if let Some(c) = ch.filter(|&c| c != ' ' || self.shell.typed.takes(c))
            && shellview::type_ahead(&mut self.shell, c)
        {
            shellview::follow(&mut self.shell, lay);
            self.sync_name_field();
            return Event::Redraw;
        }
        let key = flat(key);
        let dir = match key {
            form::Key::Up => IconMove::Up,
            form::Key::Down => IconMove::Down,
            form::Key::Left => IconMove::Left,
            form::Key::Right => IconMove::Right,
            form::Key::Home => IconMove::Home,
            form::Key::End => IconMove::End,
            form::Key::PageUp => IconMove::PageUp,
            form::Key::PageDown => IconMove::PageDown,
            _ => return Event::None,
        };
        let mods = self.sel_mods(mods);
        if shellview::step(&mut self.shell, dir, lay, mods) {
            self.sync_name_field();
            Event::Redraw
        } else {
            Event::None
        }
    }
}
