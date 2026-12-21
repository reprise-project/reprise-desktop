//! A program's command bar, for a look that draws one in place of a row of push buttons: the kit's
//! [`Commandbar`] with the pointer, the keys and the access keys wired, each command's id the
//! program's. A command runs on its release over it; a menu command, a split command's drop and »
//! ask the program for their menu on the press. The labels carry `&` access keys, which Alt+letter presses whether or not the
//! bar has the keyboard; the bar draws them plain.

use crate::keys::dialog_key;
use crate::{BTN_LEFT, KeyInput, PointerInput};
use reprisekit::access::{Tree, accesskit::NodeId};
use reprisekit::controls::commandbar::{self, Commandbar, Drop, Hit, Item, Key, Layout};
use reprisekit::controls::form;
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::menubar;
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::style::Part;
use reprisekit::text::{TextRenderer, access_key, split_mnemonic};
use reprisekit::textedit::keysym;
use reprisekit::theme::Theme;

/// Whether `theme`'s look draws a command bar.
pub fn shown(theme: &Theme) -> bool {
    (theme.look.style()).is_some_and(|st| st.has_parts(&[Part::CommandBar]))
}

/// Whether a program's menu bar shows: always in a look without a command bar; in one with it,
/// while Alt, F10 or a menu's access key has `menus` active, or while the program `kept` it shown.
pub fn menu_shown(theme: &Theme, menus: &menubar::Bar, kept: bool) -> bool {
    !shown(theme) || kept || menus.is_active()
}

/// A menu row and what it runs, `None` for a separator or a greyed row.
pub type MenuRow<A> = (MenuItem, Option<A>);

/// A folded command's part of the » menu.
pub enum Fold<A> {
    /// The row its press runs.
    Row(MenuRow<A>),
    /// Its menu's rows.
    Menu(Vec<MenuRow<A>>),
}

/// The » menu from the folded commands in bar order: neighbouring command rows run on, a
/// separator sets each menu apart, and `last` (File's Exit) closes it behind one. No separator
/// leads, trails or doubles.
pub fn more_menu<A>(
    parts: impl IntoIterator<Item = Fold<A>>,
    last: Vec<MenuRow<A>>,
) -> Vec<MenuRow<A>> {
    fn push<A>(rows: &mut Vec<MenuRow<A>>, row: MenuRow<A>) {
        let gap = matches!(rows.last(), None | Some((MenuItem::Separator, _)));
        if !(gap && matches!(row.0, MenuItem::Separator)) {
            rows.push(row);
        }
    }
    let mut rows = Vec::new();
    let mut after_row = false;
    for part in parts {
        if matches!(&part, Fold::Menu(menu) if menu.is_empty()) {
            continue;
        }
        let row = matches!(part, Fold::Row(_));
        if !(row && after_row) {
            push(&mut rows, (MenuItem::Separator, None));
        }
        match part {
            Fold::Row(r) => push(&mut rows, r),
            Fold::Menu(menu) => menu.into_iter().for_each(|r| push(&mut rows, r)),
        }
        after_row = row;
    }
    if !last.is_empty() {
        push(&mut rows, (MenuItem::Separator, None));
    }
    last.into_iter().for_each(|r| push(&mut rows, r));
    if matches!(rows.last(), Some((MenuItem::Separator, _))) {
        rows.pop();
    }
    rows
}

/// The bar's height in `forms`, the theme a program's forms draw with.
pub fn height(forms: &Theme) -> i32 {
    commandbar::height(&forms.controls())
}

/// What an input on the bar asks of the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    None,
    Redraw,
    /// The command with this id.
    Run(u32),
    /// » was pressed: the folded commands' menu ([`Bar::folded`]) opens under this box.
    More(Rect),
    /// The [`Drop::Menu`] command or the split command's drop with this id was pressed: its menu
    /// opens under this box.
    Menu(u32, Rect),
}

#[derive(Clone, Debug, Default)]
pub struct Bar {
    pub bar: Commandbar,
    /// Each command's label with its `&`.
    marked: Vec<String>,
}

impl Bar {
    /// Shows `commands`: an `&`-marked label, the program's id and whether it is live, each.
    pub fn set(&mut self, commands: Vec<(String, u32, bool)>) {
        let items = (commands.into_iter())
            .map(|(label, id, on)| (label, Item::new("", id).enabled(on)))
            .collect();
        self.set_items(items);
    }

    /// Shows `items`, each under its `&`-marked label: [`Bar::set`] for commands with a drop.
    pub fn set_items(&mut self, items: Vec<(String, Item)>) {
        let (marked, items) = (items.into_iter())
            .map(|(label, item)| {
                let shown = split_mnemonic(&label).0;
                (
                    label,
                    Item {
                        label: shown,
                        ..item
                    },
                )
            })
            .unzip();
        self.marked = marked;
        self.bar.set_left(items);
    }

    /// The bar laid out over `r` in `forms`.
    pub fn layout(&self, r: Rect, forms: &Theme, text: &TextRenderer) -> Layout {
        commandbar::layout(&self.bar, r, text, forms.fonts.size_px, &forms.controls())
    }

    pub fn draw(&self, c: &mut Canvas, text: &TextRenderer, forms: &Theme, l: &Layout) {
        let p = Paint {
            s: 1,
            ..forms.paint()
        };
        commandbar::draw(c, text, &p, &self.bar, l, forms.fonts.size_px);
    }

    /// The bar's toolbar under `parent`, and the button the keyboard is on while it has it.
    pub fn access(&self, l: &Layout, tree: &mut Tree, parent: NodeId) -> Option<NodeId> {
        let id = commandbar::access(&self.bar, l, tree, parent, "commandbar");
        commandbar::focused_node(&self.bar, id)
    }

    /// The bar has the keyboard.
    pub fn focused(&self) -> bool {
        self.bar.focus.is_some()
    }

    /// Tab onto the bar: its first stop, or its last when `back`. False when it has none.
    pub fn take_focus(&mut self, l: &Layout, back: bool) -> bool {
        let stops = self.bar.stops(l);
        self.bar.focus = match back {
            true => stops.last().copied(),
            false => stops.first().copied(),
        };
        self.focused()
    }

    pub fn blur(&mut self) {
        self.bar.focus = None;
    }

    /// A menu the bar asked for closed: the part that opened it stops showing held, and nothing
    /// stays lit until the pointer moves over the bar, as the open menu took the window's leave.
    pub fn menu_closed(&mut self) {
        if self.menu_open() {
            (self.bar.pressed, self.bar.hot) = (None, None);
        }
    }

    /// A menu the bar asked for is open: the part that opened it shows held.
    pub fn menu_open(&self) -> bool {
        self.bar.pressed.is_some_and(|h| self.opens_menu(h))
    }

    /// Whether pressing `h` opens a menu rather than holding a command.
    fn opens_menu(&self, h: Hit) -> bool {
        match h {
            Hit::Item(i) => self.bar.left.get(i).is_some_and(|c| c.drop == Drop::Menu),
            Hit::ItemDrop(_) | Hit::More => true,
            _ => false,
        }
    }

    /// `h`'s menu, held while it is open: [`Out::More`] or [`Out::Menu`] under its box, or None
    /// for a part with no menu or a greyed command.
    fn open(&mut self, h: Hit, l: &Layout) -> Option<Out> {
        let live = |i: usize| {
            self.bar
                .left
                .get(i)
                .filter(|c| c.enabled)
                .map(|c| c.command)
        };
        let out = match h {
            Hit::More => Out::More(l.more?),
            Hit::Item(i) if self.opens_menu(h) => Out::Menu(live(i)?, l.items.get(i)?.main),
            Hit::ItemDrop(i) => Out::Menu(live(i)?, l.items.get(i)?.drop?),
            _ => return None,
        };
        self.bar.pressed = Some(h);
        Some(out)
    }

    /// The pointer over the bar laid out as `l`: a box lights under it, a press holds it and the
    /// release over it runs the command; a press on a part with a menu asks for it.
    pub fn pointer(&mut self, ev: &PointerInput, l: &Layout) -> Out {
        let at = |x, y| commandbar::hit(&self.bar, l, x, y);
        match *ev {
            PointerInput::Motion { x, y } => self.light(at(x, y)),
            PointerInput::Leave => self.light(None),
            PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                ..
            } => match at(x, y) {
                Some(h) if self.opens_menu(h) => self.open(h, l).unwrap_or(Out::None),
                Some(h @ Hit::Item(_)) => {
                    self.bar.pressed = Some(h);
                    Out::Redraw
                }
                _ => Out::None,
            },
            PointerInput::Release {
                x,
                y,
                button: BTN_LEFT,
                ..
            } => match (self.bar.pressed, at(x, y)) {
                (Some(held), _) if self.opens_menu(held) => Out::None,
                (Some(held), over) => {
                    self.bar.pressed = None;
                    match (held, over) {
                        (Hit::Item(i), Some(Hit::Item(j))) if i == j => self.run(i),
                        _ => Out::Redraw,
                    }
                }
                (None, _) => Out::None,
            },
            _ => Out::None,
        }
    }

    fn light(&mut self, hot: Option<Hit>) -> Out {
        match std::mem::replace(&mut self.bar.hot, hot) == hot {
            true => Out::None,
            false => Out::Redraw,
        }
    }

    fn run(&self, i: usize) -> Out {
        match self.bar.left.get(i) {
            Some(item) if item.enabled => Out::Run(item.command),
            _ => Out::None,
        }
    }

    /// A key while the bar has the keyboard: Left and Right walk it, Home and End go to its ends,
    /// Enter or Space runs a command or opens its menu, Down opens a menu, Up does nothing, Escape
    /// hands the keyboard back.
    /// None for the keys it leaves to the program, Tab among them.
    pub fn key(&mut self, k: &KeyInput, l: &Layout) -> Option<Out> {
        if !self.focused() || k.mods.alt || k.mods.ctrl {
            return None;
        }
        let step = match k.sym {
            keysym::LEFT | keysym::KP_LEFT => Key::Prev,
            keysym::RIGHT | keysym::KP_RIGHT => Key::Next,
            keysym::HOME | keysym::KP_HOME => Key::First,
            keysym::END | keysym::KP_END => Key::Last,
            keysym::RETURN | keysym::KP_ENTER | keysym::SPACE => Key::Activate,
            keysym::DOWN | keysym::KP_DOWN => Key::Drop,
            keysym::UP | keysym::KP_UP => return Some(Out::None),
            keysym::ESCAPE => {
                self.blur();
                return Some(Out::Redraw);
            }
            _ => return None,
        };
        Some(match self.bar.key(step, l) {
            None => Out::Redraw,
            Some(h) if self.opens_menu(h) => self.open(h, l).unwrap_or(Out::None),
            Some(Hit::Item(i)) => self.run(i),
            Some(_) => Out::None,
        })
    }

    /// A key in a window whose keyboard is the bar's or one other part's (its list): Alt with a
    /// command's letter runs it anywhere, Tab and Shift+Tab swap the bar and that part, and the
    /// bar takes its own keys while it has the keyboard. None for the rest.
    pub fn window_key(&mut self, k: &KeyInput, l: &Layout) -> Option<Out> {
        if let Some(out) = self.access_out(k, l) {
            return Some(out);
        }
        let tab = matches!(k.sym, keysym::TAB | keysym::ISO_LEFT_TAB);
        if tab && !k.mods.ctrl && !k.mods.alt {
            match self.focused() {
                true => self.blur(),
                false => {
                    let back = k.sym == keysym::ISO_LEFT_TAB || k.mods.shift;
                    self.take_focus(l, back);
                }
            }
            return Some(Out::Redraw);
        }
        self.key(k, l)
    }

    /// The pointer in a window topped by the bar: Some for a press on the bar and for the release
    /// that ends a hold, which are the bar's alone; None with whether it relit for the rest, which
    /// go on to the window's other parts.
    pub fn window_pointer(&mut self, p: &PointerInput, l: &Layout) -> (Option<Out>, bool) {
        let out = self.pointer(p, l);
        match *p {
            PointerInput::Press { x, y, .. } if l.bar.contains(x, y) => (Some(out), false),
            PointerInput::Release { .. } if out != Out::None => (Some(out), false),
            _ => (None, out == Out::Redraw),
        }
    }

    /// Alt+letter: the live command whose label marks that letter, folded or not.
    pub fn access_key(&self, k: &KeyInput) -> Option<u32> {
        let Some(form::Key::Access(ch)) = dialog_key(k) else {
            return None;
        };
        let ch = ch.to_lowercase().next()?;
        (self.marked.iter().zip(&self.bar.left))
            .find(|(label, item)| item.enabled && access_key(label) == Some(ch))
            .map(|(_, item)| item.command)
    }

    /// Alt+letter as [`Bar::access_key`] finds it: a [`Drop::Menu`] command opens its menu under
    /// its box, or under » while folded, and that box shows held as a click holds it; any other
    /// runs.
    pub fn access_out(&mut self, k: &KeyInput, l: &Layout) -> Option<Out> {
        let id = self.access_key(k)?;
        let i = self.bar.left.iter().position(|it| it.command == id)?;
        if self.bar.left[i].drop != Drop::Menu {
            return Some(Out::Run(id));
        }
        let (held, under) = match l.items.get(i) {
            Some(slot) => (Hit::Item(i), slot.main),
            None => (Hit::More, l.more?),
        };
        self.bar.pressed = Some(held);
        Some(Out::Menu(id, under))
    }

    /// The » menu's rows: the folded commands, with their access keys and shields.
    pub fn folded(&self, l: &Layout) -> Vec<(MenuItem, Option<u32>)> {
        (self.bar.folded(l))
            .filter_map(|i| Some((self.marked.get(i)?, self.bar.left.get(i)?)))
            .map(|(label, item)| {
                let row = crate::ctxmenu::item(label, item.enabled).shield(item.shield);
                (row, item.enabled.then_some(item.command))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
