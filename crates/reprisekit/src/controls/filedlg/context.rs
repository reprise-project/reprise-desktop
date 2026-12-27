//! The dialog's open menu: its rows, and what each one does. One submenu level.

use super::keys::flat;
use super::{Event, FileDlg, Focus, FolderId, Hit, views_items};
use crate::controls::form;
use crate::controls::hosted::Chain;
use crate::controls::menu::{MenuAction, MenuCtx, MenuItem, MenuKey, MenuTree, PopupMenu};
use crate::controls::shellview::{self, Mode};
use crate::raster::Rect;

/// `More` is »'s, `Folded` is «'s, and `Chevron` follows the crumb at its index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Menu {
    /// The selected entries'.
    Entries,
    /// The list background's.
    Background,
    /// A pinned places tile's.
    Place(usize),
    Organize,
    Views,
    More,
    Recent,
    Chevron(usize),
    Folded,
}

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
    Sub(MenuItem, Vec<Row>),
    Separator,
}

/// What the rows of a menu do, by path.
type Cmds = Vec<(Vec<usize>, Cmd)>;

/// The menu of `rows`, which stand at `at`. Their commands join `cmds`.
fn tree_of(rows: Vec<Row>, at: &[usize], cmds: &mut Cmds) -> MenuTree {
    let mut tree = MenuTree::new();
    for (i, row) in rows.into_iter().enumerate() {
        let path = [at, &[i]].concat();
        match row {
            Row::Cmd(item, cmd) => {
                tree.push(item);
                cmds.push((path, cmd));
            }
            Row::Sub(item, rows) => tree.push_sub(item, tree_of(rows, &path, cmds)),
            Row::Separator => tree.push(MenuItem::Separator),
        }
    }
    tree
}

/// The open menu.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Context {
    pub(super) of: Menu,
    /// Where it was asked for.
    pub(super) at: (i32, i32),
    tree: MenuTree,
    cmds: Cmds,
    pub(super) chain: PopupMenu,
}

impl Context {
    /// Its rows act on the selected entries.
    pub(super) fn on_selection(&self) -> bool {
        matches!(self.of, Menu::Entries | Menu::Organize)
    }

    /// The pointer is off the menu, where a lit row stays lit.
    pub(super) fn leave(&mut self) -> bool {
        self.chain.hovered().is_none() && self.chain.leave()
    }
}

impl Chain for Context {
    fn chain(&self) -> &PopupMenu {
        &self.chain
    }
    fn chain_mut(&mut self) -> &mut PopupMenu {
        &mut self.chain
    }
}

impl FileDlg {
    pub(super) fn entry_rows(&self) -> Vec<Row> {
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
        rows
    }

    pub(super) fn background_rows(&self) -> Vec<Row> {
        let mut views: Vec<_> =
            self.view_rows().map(|(item, mode)| Row::Cmd(item, Cmd::View(mode))).collect();
        views.extend([
            Row::Separator,
            Row::Cmd(
                MenuItem::item(&tr!("filedlg-menu-hidden"))
                    .checked(self.show_hidden)
                    .shortcut(Some("Ctrl+H".into())),
                Cmd::ToggleHidden,
            ),
        ]);
        let folder =
            MenuItem::item(&tr!("filedlg-menu-new-folder")).enabled(self.runs(Cmd::NewFolder));
        vec![
            Row::Sub(MenuItem::item(&tr!("filedlg-menu-view")), views),
            Row::Separator,
            Row::Cmd(MenuItem::item(&tr!("filedlg-menu-refresh")), Cmd::Refresh),
            Row::Separator,
            Row::Sub(
                MenuItem::item(&tr!("filedlg-menu-new")),
                vec![Row::Cmd(folder, Cmd::NewFolder)],
            ),
        ]
    }

    pub(super) fn place_rows(&self, i: usize) -> Vec<Row> {
        let pinned = |i: usize| self.places.places.get(i).is_some_and(|p| p.pinned);
        let open = self.places.places.get(i).is_some_and(|p| p.enabled);
        vec![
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
            Cmd::Delete => n > 0 && self.edits_entries(),
            Cmd::Rename => n == 1 && self.edits_entries(),
            Cmd::NewFolder => self.used_aside.is_none(),
            Cmd::SelectAll => self.multi() && !self.shell.entries.is_empty(),
            _ => true,
        }
    }

    /// False on a list of entries from elsewhere: search results and Recent Items.
    pub(super) fn edits_entries(&self) -> bool {
        !self.found_shown() && self.used_aside.is_none()
    }

    fn menu_tree(&self, of: Menu) -> (MenuTree, Cmds) {
        let mut cmds = Vec::new();
        (tree_of(self.menu_rows(of), &[], &mut cmds), cmds)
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

    /// Opens menu `of` with its corner at `at`.
    pub(super) fn open_context(&mut self, of: Menu, at: (i32, i32), keys: bool) {
        self.lookin.open = None;
        self.filetype.open = None;
        let (tree, cmds) = self.menu_tree(of);
        let theme = self.menu_theme(self.drawn.controls.get().text);
        let chain = PopupMenu::open(&tree, at, &self.drawn.fit.menu_ctx(&theme), keys);
        self.context = Some(Context { of, at, tree, cmds, chain });
    }

    /// The open menu shows its rows as they are now, or closes when one does something else.
    pub(super) fn refresh_menu(&mut self) {
        let Some(mut c) = self.context.take() else {
            return;
        };
        let (tree, cmds) = self.menu_tree(c.of);
        if cmds == c.cmds {
            c.chain.retree(&tree);
            c.tree = tree;
            self.context = Some(c);
        }
    }

    fn on_menu<T>(
        &mut self,
        act: impl FnOnce(&mut PopupMenu, &MenuTree, &MenuCtx) -> T,
    ) -> Option<T> {
        let theme = self.menu_theme(self.drawn.controls.get().text);
        let cx = self.drawn.fit.menu_ctx(&theme);
        self.context.as_mut().map(|c| act(&mut c.chain, &c.tree, &cx))
    }

    /// A press while the menu is open: a row picks, its border does nothing, anywhere else closes
    /// the menu and goes no further. Delete with Shift held deletes for good.
    pub(super) fn context_click(&mut self, hit: Option<Hit>, shift: bool) -> Event {
        let act = match hit {
            Some(Hit::Menu { level, row: Some(row) }) => {
                self.on_menu(|m, tree, cx| match m.pick(tree, level, row, cx) {
                    // The submenu that a press opens has its first row lit.
                    MenuAction::Redraw => m.key(tree, MenuKey::Home, cx),
                    act => act,
                })
            }
            Some(Hit::Menu { row: None, .. }) => None,
            _ => Some(MenuAction::Close),
        };
        self.menu_did(act, shift)
    }

    pub(super) fn context_motion(&mut self, x: i32, y: i32) -> Event {
        let lit = match &mut self.context {
            Some(c) if !c.chain.contains(x, y) => c.leave(),
            _ => self.on_menu(|m, tree, cx| m.motion(tree, x, y, cx)) == Some(true),
        };
        if lit { Event::Redraw } else { Event::None }
    }

    pub fn menu_open(&self) -> bool {
        self.context.is_some()
    }

    /// The open menu takes every key; `typed` is the character the key types.
    pub(super) fn context_key(&mut self, key: form::Key, typed: Option<char>) -> Event {
        let key = match flat(key) {
            form::Key::Up => MenuKey::Up,
            form::Key::Down => MenuKey::Down,
            form::Key::Left => MenuKey::Left,
            form::Key::Right => MenuKey::Right,
            form::Key::Home => MenuKey::Home,
            form::Key::End => MenuKey::End,
            form::Key::Enter | form::Key::Space => MenuKey::Enter,
            form::Key::Escape => MenuKey::Escape,
            form::Key::Char(ch) => MenuKey::Char(ch),
            form::Key::Access(latin) => match typed.filter(|&c| c != latin) {
                Some(typed) => MenuKey::Twin { typed, latin },
                None => MenuKey::Char(latin),
            },
            _ => return Event::None,
        };
        let act = self.on_menu(|m, tree, cx| m.key(tree, key, cx));
        self.menu_did(act, false)
    }

    fn menu_did(&mut self, act: Option<MenuAction>, shift: bool) -> Event {
        let path = match act {
            None | Some(MenuAction::None) => return Event::None,
            Some(MenuAction::Redraw) => return Event::Redraw,
            Some(MenuAction::Close) => {
                self.context = None;
                return Event::Redraw;
            }
            Some(MenuAction::Chosen(path)) => path,
        };
        let Some(c) = self.context.take() else {
            return Event::None;
        };
        let cmd = c.cmds.iter().find(|(p, _)| *p == path).map(|&(_, cmd)| cmd);
        match (c.of, cmd) {
            (_, Some(Cmd::Organize)) => {
                self.open_context(Menu::Organize, c.at, c.chain.keys);
                Event::Redraw
            }
            (Menu::Place(tile), Some(cmd)) => self.run_place_cmd(tile, cmd),
            (_, Some(cmd)) => self.run_cmd(cmd, shift),
            (_, None) => Event::None,
        }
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
        let (of, at) = match focused {
            Some(i) => {
                shellview::ensure_visible(&mut self.shell, i, &lay);
                let lay = self.shell_layout(r, &cm);
                let cell = lay.cells.get(i).copied().unwrap_or(lay.body);
                (Menu::Entries, (cell.x + 8, cell.bottom()))
            }
            None => (Menu::Background, (lay.body.x + 8, lay.body.y + 8)),
        };
        self.open_context(of, at, true);
        Event::Redraw
    }
}
