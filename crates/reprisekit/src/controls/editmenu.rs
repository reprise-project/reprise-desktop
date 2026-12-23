//! The right-click menu of a text box: Undo, Redo, Cut, Copy, Paste, Delete and Select All, greyed
//! like an Edit menu. A host opens [`tree`] as a [`PopupMenu`] and maps the chosen path back
//! through [`command`], or holds a whole open [`Menu`] and runs a pick as its [`shortcut`].

use super::hosted::{Anchor, Chain};
use super::menu::{MenuAction, MenuCtx, MenuItem, MenuKey, MenuTree, PopupMenu};
use crate::access::Tree;
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::textedit::{TextEdit, TextSpot, keysym};
use crate::theme::Theme;
use accesskit::NodeId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

/// What the text box can do right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Live {
    pub undo: bool,
    pub redo: bool,
    pub selection: bool,
    /// The clipboard holds text.
    pub paste: bool,
    /// A password field: Cut and Copy stay greyed over a selection.
    pub secret: bool,
    /// A read-only field: only Copy and Select All are live.
    pub read_only: bool,
}

impl Live {
    /// What the focused field `spot` can do; `paste` says whether the clipboard holds text.
    pub fn of(spot: &TextSpot, paste: bool) -> Live {
        Live {
            undo: spot.can_undo,
            redo: spot.can_redo,
            selection: spot.selected,
            paste,
            secret: spot.secret,
            read_only: spot.read_only,
        }
    }

    /// What `edit` can do; `paste` says whether the clipboard holds text.
    pub fn of_edit(edit: &TextEdit, paste: bool) -> Live {
        Live {
            undo: edit.can_undo(),
            redo: edit.can_redo(),
            selection: edit.has_selection(),
            paste,
            secret: edit.is_secret(),
            read_only: edit.is_read_only(),
        }
    }
}

/// The rows top to bottom, `None` a separator.
const ROWS: [Option<Command>; 9] = [
    Some(Command::Undo),
    Some(Command::Redo),
    None,
    Some(Command::Cut),
    Some(Command::Copy),
    Some(Command::Paste),
    Some(Command::Delete),
    None,
    Some(Command::SelectAll),
];

fn label(cmd: Command) -> String {
    match cmd {
        Command::Undo => tr!("edit-undo"),
        Command::Redo => tr!("edit-redo"),
        Command::Cut => tr!("edit-cut"),
        Command::Copy => tr!("edit-copy"),
        Command::Paste => tr!("edit-paste"),
        Command::Delete => tr!("edit-delete"),
        Command::SelectAll => tr!("edit-select-all"),
    }
}

pub fn tree(live: Live) -> MenuTree {
    MenuTree::flat(items(live))
}

/// [`tree`]'s rows, for a host that opens its own menus.
pub fn items(live: Live) -> Vec<MenuItem> {
    ROWS.iter()
        .map(|row| match row {
            None => MenuItem::Separator,
            Some(cmd) => MenuItem::item(&label(*cmd)).enabled(match cmd {
                Command::Undo => live.undo && !live.read_only,
                Command::Redo => live.redo && !live.read_only,
                Command::Cut => live.selection && !live.secret && !live.read_only,
                Command::Copy => live.selection && !live.secret,
                Command::Delete => live.selection && !live.read_only,
                Command::Paste => live.paste && !live.read_only,
                Command::SelectAll => true,
            }),
        })
        .collect()
}

/// The command a chosen path (`MenuAction::Chosen`) names.
pub fn command(path: &[usize]) -> Option<Command> {
    match path {
        [i] => ROWS.get(*i).copied().flatten(),
        _ => None,
    }
}

/// Whether a key press opens the menu of the focused field: the Menu key or Shift+F10.
pub fn opens(sym: u32, shift: bool) -> bool {
    sym == keysym::MENU || (sym == keysym::F10 && shift)
}

/// Where the keyboard opens the menu: under the caret, kept inside the field.
pub fn under_caret(spot: &TextSpot) -> (i32, i32) {
    let f = spot.field;
    (
        spot.caret.x.clamp(f.x, f.right()),
        spot.caret.bottom().clamp(f.y, f.bottom()),
    )
}

/// The key press a command stands for, as (keysym, Ctrl held): a host runs a pick through the
/// field's own handling of that shortcut.
pub fn shortcut(cmd: Command) -> (u32, bool) {
    match cmd {
        Command::Undo => (0x7a, true),
        Command::Redo => (0x79, true),
        Command::Cut => (0x78, true),
        Command::Copy => (0x63, true),
        Command::Paste => (0x76, true),
        Command::Delete => (keysym::DELETE, false),
        Command::SelectAll => (0x61, true),
    }
}

/// The menu while it is open over a field.
pub struct Menu {
    tree: MenuTree,
    chain: PopupMenu,
    /// The index of the host's first row ([`Menu::open_with`], [`Menu::of_rows`]).
    first_extra: Option<usize>,
}

/// What a key, press or pick did to an open [`Menu`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    None,
    Redraw,
    /// It closed without a pick.
    Close,
    /// It closed on this pick.
    Run(Command),
    /// It closed on the host's row `i`: of [`Menu::open_with`]'s `extra`, or of
    /// [`Menu::of_rows`].
    Extra(usize),
}

impl Menu {
    /// Opens with its top-left at `at`; from the keyboard its first row starts picked.
    pub fn open(live: Live, at: (i32, i32), cx: &MenuCtx, by_keyboard: bool) -> Menu {
        Menu::open_with(live, Vec::new(), at, cx, by_keyboard)
    }

    /// [`Menu::open`] with the host's own rows `extra` under a separator below Select All.
    pub fn open_with(
        live: Live,
        extra: Vec<MenuItem>,
        at: (i32, i32),
        cx: &MenuCtx,
        by_keyboard: bool,
    ) -> Menu {
        let mut rows = items(live);
        let first_extra = (!extra.is_empty()).then(|| {
            rows.push(MenuItem::Separator);
            rows.len()
        });
        rows.extend(extra);
        let tree = MenuTree::flat(rows);
        let chain = PopupMenu::open(&tree, at, cx, by_keyboard);
        Menu {
            tree,
            chain,
            first_extra,
        }
    }

    /// A menu of the host's `rows` alone, for a part of its window that opens one on a press:
    /// under `part`, or over it when there is no room below.
    pub fn of_rows(rows: Vec<MenuItem>, part: Rect, cx: &MenuCtx) -> Menu {
        let tree = MenuTree::flat(rows);
        let mut chain = PopupMenu::open(&tree, (part.x, part.bottom()), cx, false);
        chain.set_anchor(Anchor::Below(part));
        Menu {
            tree,
            chain,
            first_extra: Some(0),
        }
    }

    pub fn tree(&self) -> &MenuTree {
        &self.tree
    }

    pub fn rect(&self) -> Rect {
        self.chain.rect()
    }

    /// The chain, for a host that shows each level on a surface of its own.
    pub fn chain(&self) -> &PopupMenu {
        &self.chain
    }

    /// Moves level `i` to where the host's compositor put it ([`PopupMenu::place`]).
    pub fn place(&mut self, i: usize, origin: (i32, i32)) {
        self.chain.place(i, origin);
    }

    /// Every key while the menu is open: the menu keys ([`MenuKey::from_keysym`]) work it, the
    /// rest do nothing.
    pub fn key(&mut self, sym: u32, utf8: Option<&str>, cx: &MenuCtx) -> Step {
        let Some(key) = MenuKey::from_keysym(sym, utf8) else {
            return Step::None;
        };
        let act = self.chain.key(&self.tree, key, cx);
        self.step(act)
    }

    /// A press anywhere: on a live row it picks it, off the menu it closes it.
    pub fn press(&mut self, x: i32, y: i32, cx: &MenuCtx) -> Step {
        let act = self.chain.click(&self.tree, x, y, cx);
        self.step(act)
    }

    /// `true` when the lit row changed.
    pub fn motion(&mut self, x: i32, y: i32, cx: &MenuCtx) -> bool {
        self.chain.motion(&self.tree, x, y, cx)
    }

    pub fn draw(&self, c: &mut Canvas, theme: &Theme, text: &TextRenderer, underline: bool) {
        self.chain.draw(c, theme, text, underline);
    }

    /// The menu's nodes under `parent`; the returned node takes the focus.
    pub fn access(&self, tree: &mut Tree, parent: NodeId) -> NodeId {
        self.chain.access(tree, parent, "editmenu")
    }
}

impl Chain for Menu {
    fn chain(&self) -> &PopupMenu {
        &self.chain
    }
    fn chain_mut(&mut self) -> &mut PopupMenu {
        &mut self.chain
    }
}

impl Menu {
    fn step(&self, act: MenuAction) -> Step {
        match (act, self.first_extra) {
            (MenuAction::Chosen(path), Some(first)) if path.first() >= Some(&first) => {
                Step::Extra(path[0] - first)
            }
            (act, _) => step(act),
        }
    }
}

fn step(act: MenuAction) -> Step {
    match act {
        MenuAction::Chosen(path) => command(&path).map_or(Step::Close, Step::Run),
        MenuAction::Close => Step::Close,
        MenuAction::Redraw => Step::Redraw,
        MenuAction::None => Step::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled(t: &MenuTree) -> Vec<Option<bool>> {
        t.iter()
            .map(|item| match item {
                MenuItem::Entry { enabled, .. } => Some(*enabled),
                MenuItem::Separator | MenuItem::Heading(_) => None,
            })
            .collect()
    }

    #[test]
    fn rows_grey_with_nothing_to_act_on_but_select_all() {
        let none = tree(Live::default());
        assert_eq!(
            enabled(&none),
            [
                Some(false),
                Some(false),
                None,
                Some(false),
                Some(false),
                Some(false),
                Some(false),
                None,
                Some(true)
            ]
        );
        let all = tree(Live {
            undo: true,
            redo: true,
            selection: true,
            paste: true,
            secret: false,
            read_only: false,
        });
        assert!(enabled(&all).iter().flatten().all(|on| *on));
        let paste = tree(Live {
            paste: true,
            ..Live::default()
        });
        assert_eq!(
            enabled(&paste)[5],
            Some(true),
            "Paste follows the clipboard"
        );
        assert_eq!(enabled(&paste)[4], Some(false), "Copy needs a selection");
    }

    #[test]
    fn a_chosen_row_names_its_command_and_a_separator_none() {
        let t = tree(Live::default());
        let labels: Vec<_> = t
            .iter()
            .filter_map(|item| match item {
                MenuItem::Entry { label, .. } => Some(label.as_str()),
                MenuItem::Separator | MenuItem::Heading(_) => None,
            })
            .collect();
        assert_eq!(
            labels,
            [
                "Undo",
                "Redo",
                "Cut",
                "Copy",
                "Paste",
                "Delete",
                "Select All"
            ]
        );
        assert_eq!(command(&[0]), Some(Command::Undo));
        assert_eq!(command(&[1]), Some(Command::Redo));
        assert_eq!(command(&[2]), None);
        assert_eq!(command(&[5]), Some(Command::Paste));
        assert_eq!(command(&[8]), Some(Command::SelectAll));
        assert_eq!(command(&[9]), None);
        assert_eq!(command(&[4, 0]), None);
    }

    #[test]
    fn a_host_row_under_the_edit_rows_comes_back_as_its_own_index() {
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        let theme = Theme::default();
        let cx = MenuCtx {
            text: &text,
            theme: &theme,
            px: theme.fonts.size_px,
            within: Rect::new(0, 0, 800, 600),
        };
        let extra = vec![MenuItem::item("&Green"), MenuItem::item("&Blue")];
        let mut m = Menu::open_with(Live::default(), extra, (10, 10), &cx, true);
        assert_eq!(m.tree().iter().count(), 12, "a separator and the two rows");
        assert_eq!(m.key(0, Some("b"), &cx), Step::Extra(1));
        let mut m = Menu::open_with(Live::default(), Vec::new(), (10, 10), &cx, true);
        assert_eq!(m.tree().iter().count(), 9, "no separator without rows");
        assert_eq!(m.key(0, Some("a"), &cx), Step::Run(Command::SelectAll));
    }

    #[test]
    fn a_menu_of_the_hosts_rows_opens_off_its_part_and_gives_back_their_index() {
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        let theme = Theme::default();
        let cx = MenuCtx {
            text: &text,
            theme: &theme,
            px: theme.fonts.size_px,
            within: Rect::new(0, 0, 800, 600),
        };
        let part = Rect::new(20, 30, 100, 18);
        let rows = vec![MenuItem::heading("Colors"), MenuItem::item("&Undo")];
        let mut m = Menu::of_rows(rows, part, &cx);
        assert_eq!((m.rect().x, m.rect().y), (20, 48));
        assert_eq!(m.chain().spots()[0].anchor, Anchor::Below(part));
        assert_eq!(m.key(0, Some("u"), &cx), Step::Extra(1));
    }

    #[test]
    fn a_password_greys_cut_and_copy_but_not_delete_or_paste() {
        let mut pw = TextEdit::secret();
        pw.paste("pw", &[]);
        pw.select_all();
        let r = Rect::new(10, 10, 100, 20);
        let live = Live::of(&pw.spot(r, r), true);
        assert_eq!(
            live,
            Live::of_edit(&pw, true),
            "the spot says what the edit does"
        );
        assert_eq!(
            enabled(&tree(live)),
            [
                Some(false),
                Some(false),
                None,
                Some(false),
                Some(false),
                Some(true),
                Some(true),
                None,
                Some(true)
            ]
        );
    }

    #[test]
    fn a_read_only_field_keeps_copy_and_select_all_live() {
        let mut shown = TextEdit::new("3F:9A", false);
        shown.set_read_only(true);
        shown.select_all();
        let r = Rect::new(10, 10, 100, 20);
        let live = Live::of(&shown.spot(r, r), true);
        assert_eq!(live, Live::of_edit(&shown, true));
        let on: Vec<bool> = enabled(&tree(live)).into_iter().flatten().collect();
        assert_eq!(
            on,
            [false, false, false, true, false, false, true],
            "Undo, Redo, Cut, Paste and Delete greyed; Copy and Select All live"
        );
    }

    #[test]
    fn the_menu_key_and_shift_f10_open_it_under_the_caret() {
        assert!(opens(keysym::MENU, false));
        assert!(opens(keysym::F10, true));
        assert!(!opens(keysym::F10, false), "F10 alone is the menu bar's");
        let mut spot =
            TextEdit::new("x", false).spot(Rect::new(10, 10, 100, 20), Rect::new(30, 12, 1, 16));
        assert_eq!(under_caret(&spot), (30, 28));
        spot.caret.x = 200;
        assert_eq!(under_caret(&spot), (110, 28), "kept inside the field");
    }
}
