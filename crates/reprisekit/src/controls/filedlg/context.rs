//! The dialog's menu: an entry's (Select, Pin to Places, Delete, Rename), the list background's
//! (View, Refresh, New), a pinned places tile's (Open, Unpin, Move Up/Down) or one of
//! [`super::chrome::Menu`]. One submenu level. Its keys go by the layout last drawn, for want of a
//! text renderer.

use super::chrome::Menu;
use super::keys::flat;
use super::{Event, FileDlg, Focus, FolderId, Hit, views_items};
use crate::controls::form;
use crate::controls::menu::{
    KeyAct, KeyStops, MenuItem, MenuKey, MenuLayout, MenuStyle, key_act, key_act_in, place_submenu,
    row_has_submenu, step_selection,
};
use crate::controls::shellview::{self, Mode};
use crate::raster::Rect;
use crate::text::TextRenderer;
use crate::theme::TextUnits;

/// What a row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cmd {
    Select,
    Delete,
    Rename,
    Refresh,
    NewFolder,
    View(Mode),
    ToggleHidden,
    Pin(bool),
    OpenPlace,
    Unpin,
    Shift(bool),
    SelectAll,
    /// Organize > Layout > Navigation pane.
    TogglePane,
    /// A chevron's, the recent places' or «'s row: the folder it names.
    Go(FolderId),
    /// A recent place this many steps ahead, or behind when negative.
    Jump(isize),
    /// »'s Organize row: the Organize menu opens in its place.
    Organize,
    /// A greyed row with nothing to do: a chevron's "(Empty)".
    Nothing,
}

/// A row: its item, and what it does or the rows of the submenu it opens.
pub(super) enum Row {
    Cmd(MenuItem, Cmd),
    Sub(MenuItem, Vec<(MenuItem, Option<Cmd>)>),
    Separator,
}

impl Row {
    pub(super) fn item(&self) -> MenuItem {
        match self {
            Row::Cmd(item, _) | Row::Sub(item, _) => item.clone(),
            Row::Separator => MenuItem::Separator,
        }
    }
}

/// The open menu.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Context {
    /// The selected entries' menu, else the background's.
    on_item: bool,
    /// A pinned places tile's menu, which wins over `on_item`.
    pub(super) place: Option<usize>,
    /// Where it was asked for: its top-left corner, slid inside the client.
    pub(super) at: (i32, i32),
    /// Where a host showing the levels on popups put each ([`super::Popped`]).
    pub(super) placed: [Option<(i32, i32)>; 2],
    /// The root row whose submenu is open.
    pub(super) sub: Option<usize>,
    /// The lit row of each level.
    pub(super) hot: [Option<usize>; 2],
    /// The top row of each level, 0 in one that does not scroll.
    pub(super) first: [usize; 2],
    /// Opened from the keyboard: its access keys underline.
    pub(super) keys: bool,
    /// A menu of the shell chrome's, which wins over the others.
    pub(super) menu: Option<Menu>,
}

impl Context {
    /// Its rows act on the selected entries.
    pub(super) fn on_selection(&self) -> bool {
        self.on_item || self.menu == Some(Menu::Organize)
    }
}

/// One level as the dialog lays it out: its rect in the client and its rows.
pub(super) struct Level {
    pub(super) rect: Rect,
    pub(super) layout: MenuLayout,
    pub(super) items: Vec<MenuItem>,
    pub(super) hot: Option<usize>,
}

impl FileDlg {
    fn context_rows(&self, c: &Context) -> Vec<Row> {
        if let Some(m) = c.menu {
            return self.menu_rows(m);
        }
        if let Some(i) = c.place {
            let pinned = |i: usize| self.places.places.get(i).is_some_and(|p| p.pinned);
            let open = self.places.places.get(i).is_some_and(|p| p.enabled);
            return vec![
                Row::Cmd(
                    MenuItem::item(&tr!("filedlg-menu-open")).bold(true).enabled(open),
                    Cmd::OpenPlace,
                ),
                Row::Separator,
                Row::Cmd(MenuItem::item(&tr!("filedlg-menu-unpin")), Cmd::Unpin),
                Row::Separator,
                Row::Cmd(
                    MenuItem::item(&tr!("columnpick-move-up")).enabled(i > 0 && pinned(i - 1)),
                    Cmd::Shift(true),
                ),
                Row::Cmd(
                    MenuItem::item(&tr!("columnpick-move-down")).enabled(pinned(i + 1)),
                    Cmd::Shift(false),
                ),
            ];
        }
        if c.on_item {
            let mut rows = vec![
                Row::Cmd(MenuItem::item(&tr!("filedlg-menu-select")).bold(true), Cmd::Select),
                Row::Separator,
            ];
            if let Some(pinned) = self.pinnable() {
                let label = match pinned {
                    true => tr!("filedlg-menu-unpin"),
                    false => tr!("filedlg-menu-pin"),
                };
                let pin = Row::Cmd(MenuItem::item(&label), Cmd::Pin(!pinned));
                rows.extend([pin, Row::Separator]);
            }
            rows.extend([
                Row::Cmd(
                    MenuItem::item(&tr!("edit-delete")).enabled(self.runs(Cmd::Delete)),
                    Cmd::Delete,
                ),
                Row::Cmd(
                    MenuItem::item(&tr!("filedlg-menu-rename")).enabled(self.runs(Cmd::Rename)),
                    Cmd::Rename,
                ),
            ]);
            return rows;
        }
        let mut views: Vec<_> =
            self.view_rows().map(|(item, mode)| (item, Some(Cmd::View(mode)))).collect();
        views.extend([
            (MenuItem::Separator, None),
            (
                MenuItem::item(&tr!("filedlg-menu-hidden"))
                    .checked(self.show_hidden)
                    .shortcut(Some("Ctrl+H".into())),
                Some(Cmd::ToggleHidden),
            ),
        ]);
        vec![
            Row::Sub(MenuItem::item(&tr!("filedlg-menu-view")).submenu(true), views),
            Row::Separator,
            Row::Cmd(MenuItem::item(&tr!("filedlg-menu-refresh")), Cmd::Refresh),
            Row::Separator,
            Row::Sub(
                MenuItem::item(&tr!("filedlg-menu-new")).submenu(true),
                vec![(MenuItem::item(&tr!("filedlg-menu-new-folder")), Some(Cmd::NewFolder))],
            ),
        ]
    }

    pub(super) fn view_rows(&self) -> impl Iterator<Item = (MenuItem, Mode)> {
        let shown = self.shell.mode;
        views_items().into_iter().map(move |(name, mode)| {
            (MenuItem::entry(name).radio(true).checked(mode == shown), mode)
        })
    }

    /// Whether `cmd`'s row is live.
    pub(super) fn runs(&self, cmd: Cmd) -> bool {
        let n = self.shell.selection.len();
        match cmd {
            Cmd::Delete => n > 0 && !self.found_shown(),
            Cmd::Rename => n == 1 && !self.found_shown(),
            Cmd::SelectAll => self.multi() && !self.shell.entries.is_empty(),
            _ => true,
        }
    }

    /// Each open level's rows, root first.
    pub(super) fn context_items(&self, c: &Context) -> Vec<(Vec<MenuItem>, Vec<Option<Cmd>>)> {
        let rows = self.context_rows(c);
        let mut levels = vec![(
            rows.iter().map(Row::item).collect(),
            rows.iter()
                .map(|r| match r {
                    Row::Cmd(_, cmd) => Some(*cmd),
                    _ => None,
                })
                .collect(),
        )];
        if let Some(Row::Sub(_, sub)) = c.sub.and_then(|i| rows.get(i)) {
            levels.push((
                sub.iter().map(|(item, _)| item.clone()).collect(),
                sub.iter().map(|(_, cmd)| *cmd).collect(),
            ));
        }
        levels
    }

    /// What each open level's rows do, root first.
    pub(super) fn context_cmds(&self, c: &Context) -> Vec<Vec<Option<Cmd>>> {
        (self.context_items(c).into_iter()).map(|(_, cmds)| cmds).collect()
    }

    /// Whether the one selected entry is a folder the menu can pin, and if so whether it is
    /// pinned; None for a file, a shortcut, several entries or a search result.
    fn pinnable(&self) -> Option<bool> {
        if self.found_shown() {
            return None;
        }
        let i = self.shell.selection.single()?;
        let e = self.shell.entries.get(i).filter(|e| e.is_dir && !e.link)?;
        Some(self.pinned_entries.contains(&e.name))
    }

    /// Opens pinned tile `i`'s menu with its corner at `at`.
    pub(super) fn open_place_context(&mut self, i: usize, at: (i32, i32), keys: bool) {
        self.open_context(false, at, keys);
        if let Some(c) = &mut self.context {
            c.place = Some(i);
            c.hot[0] = if keys { Some(0) } else { None };
        }
    }

    /// Opens the entries' menu (`on_item`) or the background's with its corner at `at`.
    pub(super) fn open_context(&mut self, on_item: bool, at: (i32, i32), keys: bool) {
        self.lookin.open = None;
        self.filetype.open = None;
        let mut c = Context {
            on_item,
            place: None,
            at,
            placed: [None; 2],
            sub: None,
            hot: [None; 2],
            first: [0; 2],
            keys,
            menu: None,
        };
        if keys {
            let items = &self.context_items(&c)[0].0;
            c.hot[0] = step_selection(items, None, 1, KeyStops::Enabled);
        }
        self.context = Some(c);
    }

    /// The open levels laid out in client `r` with text grown by `u`, root first. One too tall for
    /// [`FileDlg::set_menu_room`] wraps into columns or scrolls.
    pub(super) fn context_levels(
        &self,
        text: &TextRenderer,
        px: u32,
        r: Rect,
        u: TextUnits,
    ) -> Vec<Level> {
        let Some(c) = &self.context else {
            return Vec::new();
        };
        let theme = self.menu_theme(u);
        let room = self.menu_room.unwrap_or((r.width, r.height));
        let mut out: Vec<Level> = Vec::new();
        for (depth, (items, _)) in self.context_items(c).into_iter().enumerate() {
            let style = MenuStyle::context_for(&theme, &items);
            let mut layout = style.layout_within(text, &items, px, room);
            layout.scroll_to(c.first[depth]);
            let size = (layout.width, layout.height);
            let corner = match (c.placed[depth], out.last()) {
                (Some(at), _) => at,
                (None, None) => crate::raster::keep_inside(c.at, size, r),
                (None, Some(parent)) => {
                    let row = parent.layout.rows[c.sub.unwrap_or(0)];
                    let p = parent.rect;
                    let row = Rect::new(p.x + row.x, p.y + row.y, row.width, row.height);
                    place_submenu(p, row, size, r)
                }
            };
            out.push(Level {
                rect: Rect::new(corner.0, corner.1, size.0, size.1),
                layout,
                items,
                hot: c.hot[depth],
            });
        }
        self.drawn.menu.replace(out.iter().map(|l| l.layout.clone()).collect());
        out
    }

    /// Scrolls open level `level` as last laid out; true when it moved.
    fn scroll_level(&mut self, level: usize, by: impl FnOnce(&mut MenuLayout) -> bool) -> bool {
        let mut laid = self.drawn.menu.borrow_mut();
        let (Some(l), Some(c)) = (laid.get_mut(level), &mut self.context) else {
            return false;
        };
        let moved = by(l);
        c.first[level] = l.scroll.map_or(0, |s| s.first);
        moved
    }

    /// The level under the pointer scrolls; nothing in it is lit until the pointer moves again.
    pub(super) fn context_wheel(&mut self, hit: Option<Hit>, rows: i32) -> Event {
        let Some(Hit::Menu { level, .. }) = hit else {
            return Event::None;
        };
        if !self.scroll_level(level, |l| l.scroll_by(rows)) {
            return Event::None;
        }
        if let Some(c) = &mut self.context {
            c.hot[level] = None;
        }
        Event::Redraw
    }

    /// The menu's part at (`x`, `y`), deepest level first: `Some(None)` on a level's border or a
    /// separator.
    pub(super) fn context_hit(&self, levels: &[Level], x: i32, y: i32) -> Option<Hit> {
        levels.iter().enumerate().rev().find_map(|(level, l)| {
            l.rect
                .contains(x, y)
                .then(|| Hit::Menu { level, row: l.layout.hit(x - l.rect.x, y - l.rect.y) })
        })
    }

    /// A press while the menu is open: a row picks, its border does nothing, anywhere else closes
    /// the menu and goes no further.
    pub(super) fn context_click(&mut self, hit: Option<Hit>, shift: bool) -> Event {
        match hit {
            Some(Hit::Menu { level, row: Some(row) }) => self.context_pick(level, row, shift),
            Some(Hit::Menu { row: None, .. }) => Event::None,
            _ => {
                self.context = None;
                Event::Redraw
            }
        }
    }

    /// The pointer over the menu lights the row under it; resting on a submenu's row opens it,
    /// and on another row of the root closes it again.
    pub(super) fn context_hover(&mut self, hit: Option<Hit>) -> Event {
        let (Some(Hit::Menu { level, row }), Some(c)) = (hit, &self.context) else {
            return Event::None;
        };
        let root = self.context_items(c).swap_remove(0).0;
        let mut next = c.clone();
        next.hot[level] = row;
        if level == 0 {
            let opens = row.filter(|&r| row_has_submenu(&root, r));
            if next.sub != opens {
                next.sub = opens;
                next.hot[1] = None;
                next.first[1] = 0;
                next.placed[1] = None;
            }
        }
        if self.context.as_ref() == Some(&next) {
            return Event::None;
        }
        self.context = Some(next);
        Event::Redraw
    }

    /// A key while the menu is open does what [`key_act_in`] says. It takes every key.
    pub(super) fn context_key(&mut self, key: form::Key) -> Event {
        let Some(c) = &self.context else {
            return Event::None;
        };
        let mut levels = self.context_items(c);
        let depth = levels.len() - 1;
        let items = levels.swap_remove(depth).0;
        let key = match flat(key) {
            form::Key::Up => MenuKey::Up,
            form::Key::Down => MenuKey::Down,
            form::Key::Left => MenuKey::Left,
            form::Key::Right => MenuKey::Right,
            form::Key::Home => MenuKey::Home,
            form::Key::End => MenuKey::End,
            form::Key::Enter | form::Key::Space => MenuKey::Enter,
            form::Key::Escape => MenuKey::Escape,
            form::Key::Char(ch) | form::Key::Access(ch) => MenuKey::Char(ch),
            _ => return Event::None,
        };
        let act = match self.drawn.menu.borrow().get(depth) {
            Some(l) => key_act_in(&items, l, c.hot[depth], key, KeyStops::Enabled, depth > 0),
            None => key_act(&items, c.hot[depth], key, KeyStops::Enabled),
        };
        match act {
            KeyAct::Nothing => return Event::None,
            KeyAct::Select(row) => {
                if let Some(c) = &mut self.context {
                    c.hot[depth] = row;
                }
                if let Some(row) = row {
                    self.scroll_level(depth, |l| l.scroll_to_show(row));
                }
            }
            KeyAct::OpenSubmenu(row) | KeyAct::Activate(row) => {
                return self.context_pick(depth, row, false);
            }
            KeyAct::CloseTopmost if depth == 0 => self.context = None,
            KeyAct::CloseSubmenu if depth == 0 => return Event::None,
            KeyAct::CloseTopmost | KeyAct::CloseSubmenu => {
                if let Some(c) = &mut self.context {
                    c.sub = None;
                    c.hot[1] = None;
                    c.placed[1] = None;
                }
            }
        }
        Event::Redraw
    }

    /// Row `row` of level `level` picked: a submenu's row opens it, lighting its first row, a
    /// greyed row or a separator does nothing, and any other closes the menu and does its work.
    /// Delete clicked with Shift held deletes for good.
    pub(super) fn context_pick(&mut self, level: usize, row: usize, shift: bool) -> Event {
        let Some(c) = self.context.clone() else {
            return Event::None;
        };
        let levels = self.context_items(&c);
        let Some((items, cmds)) = levels.get(level) else {
            return Event::None;
        };
        if !items.get(row).is_some_and(MenuItem::selectable) {
            return Event::None;
        }
        if let Some(cmd) = cmds.get(row).copied().flatten() {
            self.context = None;
            if cmd == Cmd::Organize {
                let under = Rect::new(c.at.0, c.at.1, 0, 0);
                self.open_menu(Menu::Organize, under, c.keys);
                return Event::Redraw;
            }
            if let Some(tile) = c.place {
                return self.run_place_cmd(tile, cmd);
            }
            return self.run_cmd(cmd, shift);
        }
        if level != 0 || !row_has_submenu(items, row) {
            return Event::None;
        }
        let mut next = c;
        next.hot[0] = Some(row);
        if next.sub != Some(row) {
            next.sub = Some(row);
            next.first[1] = 0;
            next.placed[1] = None;
        }
        let sub = self.context_items(&next).swap_remove(1).0;
        next.hot[1] = step_selection(&sub, None, 1, KeyStops::Enabled);
        self.context = Some(next);
        Event::Redraw
    }

    fn run_place_cmd(&mut self, tile: usize, cmd: Cmd) -> Event {
        match cmd {
            Cmd::OpenPlace => {
                self.focus = match self.glass() {
                    true => Focus::NavPane,
                    false => Focus::Places,
                };
                self.places.pick(tile);
                Event::NeedPlace(tile)
            }
            Cmd::Unpin => Event::UnpinPlace(tile),
            Cmd::Shift(up) => Event::ShiftPlace { tile, up },
            _ => Event::None,
        }
    }

    fn run_cmd(&mut self, cmd: Cmd, shift: bool) -> Event {
        match cmd {
            Cmd::Select => {
                self.focus = Focus::Shell;
                self.activate(false)
            }
            Cmd::Delete => self.delete_selected(shift),
            Cmd::Rename => self.begin_rename(),
            Cmd::Refresh => Event::Refresh,
            Cmd::NewFolder => self.new_folder(),
            Cmd::SelectAll => {
                self.focus = Focus::Shell;
                self.shell.selection.select_all(self.shell.entries.len());
                self.sync_name_field();
                Event::Redraw
            }
            Cmd::TogglePane => {
                self.chrome.pane = !self.chrome.pane;
                if !self.chrome.pane && self.focus == Focus::NavPane {
                    self.focus = Focus::Shell;
                }
                Event::Redraw
            }
            Cmd::Nothing => Event::None,
            Cmd::Go(id) => Event::NeedListing(id),
            Cmd::Jump(steps) => self.jump(steps),
            Cmd::Organize => Event::None,
            Cmd::View(mode) => {
                self.pick_view(mode);
                Event::Redraw
            }
            Cmd::ToggleHidden => self.toggle_hidden(),
            Cmd::Pin(pin) => {
                match self.shell.selection.single().and_then(|i| self.shell.entries.get(i)) {
                    Some(e) => Event::PinEntry { name: e.name.clone(), pin },
                    None => Event::None,
                }
            }
            Cmd::OpenPlace | Cmd::Unpin | Cmd::Shift(_) => Event::None,
        }
    }

    /// Shift+F10 or the Menu key in the list: the entries' menu under the focused entry when
    /// it is selected, else the background's at the list's corner.
    pub(super) fn context_from_keys(&mut self, r: Rect) -> Event {
        let cm = self.drawn.controls.get();
        let lay = self.shell_layout(r, &cm);
        let focused = self.shell.selection.focus.filter(|&i| self.shell.selection.is(i));
        let (on_item, at) = match focused {
            Some(i) => {
                shellview::ensure_visible(&mut self.shell, i, &lay);
                let lay = self.shell_layout(r, &cm);
                let cell = lay.cells.get(i).copied().unwrap_or(lay.body);
                (true, (cell.x + 8, cell.bottom()))
            }
            None => (false, (lay.body.x + 8, lay.body.y + 8)),
        };
        self.open_context(on_item, at, true);
        Event::Redraw
    }
}
