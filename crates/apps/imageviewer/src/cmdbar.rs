//! The command bar a look with one draws under the menu bar in place of the toolbar: File opens a
//! menu of the File and Edit rows and Menu Bar, Print prints with Print Preview and Page Setup on its drop,
//! Edit opens the picture in Paint. Each runs a menu bar row and greys with it; the help mark is
//! inert.

use super::*;
use menu::{row, title};
use repriseapp::cmdbar::{self, Bar, Fold, MenuRow, Out};
use repriseapp::{KeyInput, PointerInput};
use reprisekit::controls::commandbar::{self, Drop, Item, RightItem};
use reprisekit::textedit::keysym;

/// Each command, its id its place here: its label, the row its press runs (none for a menu) and the rows of its menu.
type Command = (
    fn() -> String,
    Option<(usize, usize)>,
    &'static [Option<(usize, usize)>],
);

fn file() -> String {
    tr!("command-file")
}

fn print() -> String {
    tr!("command-print")
}

fn edit() -> String {
    tr!("command-edit")
}

/// File's Exit, which the » menu keeps last.
const FILE_EXIT: Option<(usize, usize)> = Some((title::FILE, row::EXIT));

const COMMANDS: [Command; 3] = [
    (
        file,
        None,
        &[
            Some((title::FILE, row::OPEN)),
            Some((title::FILE, row::SAVE_AS)),
            Some((title::FILE, row::SHOW_IN_FOLDER)),
            Some((title::FILE, row::BACKGROUND)),
            None,
            Some((title::EDIT, row::COPY)),
            Some((title::EDIT, row::DELETE)),
            None,
            Some((title::LAYOUT, row::MENU_BAR)),
            None,
            Some((title::FILE, row::EXIT)),
        ],
    ),
    (
        print,
        Some((title::FILE, row::PRINT)),
        &[
            Some((title::FILE, row::PREVIEW)),
            Some((title::FILE, row::PAGE_SETUP)),
        ],
    ),
    (edit, Some((title::FILE, row::EDIT_PICTURE)), &[]),
];

pub(crate) fn new_bar() -> Bar {
    let mut b = Bar::default();
    b.bar.right = vec![RightItem::Help];
    b
}

impl Viewer {
    /// The bar's place under the menu bar, in a look that draws one and out of full screen.
    pub(crate) fn cmdbar_layout(&self, ctx: &Ctx) -> Option<commandbar::Layout> {
        if !self.glass(ctx) {
            return None;
        }
        let cm = ctx.theme.controls();
        let r = Rect::new(0, self.menu_h(ctx), ctx.size.0, commandbar::height(&cm));
        Some(self.commands.layout(r, &ctx.theme, &ctx.text))
    }

    /// The commands, each live while the row its press runs is.
    pub(crate) fn sync_commands(&mut self) {
        let items = (COMMANDS.iter().enumerate())
            .map(|(i, &(label, runs, rows))| {
                let drop = match (runs, rows.is_empty()) {
                    (None, _) => Drop::Menu,
                    (Some(_), false) => Drop::Split,
                    (Some(_), true) => Drop::None,
                };
                let live = runs.is_none_or(|(t, r)| self.row_live(t, r));
                (label(), Item::new("", i as u32).drop(drop).enabled(live))
            })
            .collect();
        self.commands.set_items(items);
    }

    /// The menu `command`'s press or drop opens: its rows, greyed as the menu bar's are.
    fn command_rows(&self, command: u32) -> Vec<(MenuItem, Option<(usize, usize)>)> {
        let rows = COMMANDS.get(command as usize).map_or(&[][..], |c| c.2);
        rows.iter()
            .map(|at| match *at {
                Some((title::LAYOUT, r)) => {
                    let item = MenuItem::item(&tr!("command-menu-bar")).checked(self.menu_kept);
                    (item, Some((title::LAYOUT, r)))
                }
                Some((t, r)) => {
                    let item = self.bar.menus[t][r].clone();
                    let live = matches!(item, MenuItem::Entry { enabled: true, .. });
                    (item, live.then_some((t, r)))
                }
                None => (MenuItem::Separator, None),
            })
            .collect()
    }

    /// The » menu: the folded commands' rows in bar order, as [`cmdbar::more_menu`] sets them
    /// apart, with File's Exit last.
    pub(crate) fn folded_rows(&self, l: &commandbar::Layout) -> Vec<MenuRow<(usize, usize)>> {
        let mut exit = Vec::new();
        let parts: Vec<_> = (self.commands.bar.folded(l))
            .map(|i| match COMMANDS[i].1 {
                Some((t, r)) => {
                    let item = self.bar.menus[t][r].clone();
                    let live = matches!(item, MenuItem::Entry { enabled: true, .. });
                    Fold::Row((item, live.then_some((t, r))))
                }
                None => {
                    let mut menu = self.command_rows(i as u32);
                    let exit_at = COMMANDS[i].2.iter().position(|at| *at == FILE_EXIT);
                    if let Some(at) = exit_at {
                        exit = menu.split_off(at);
                    }
                    Fold::Menu(menu)
                }
            })
            .collect();
        cmdbar::more_menu(parts, exit)
    }

    /// What the bar asked for: a command runs its row, a menu opens under its box with the part
    /// that opened it held until the menu closes.
    fn command_out(&mut self, out: Out, by_keyboard: bool, ctx: &Ctx) -> Reply {
        let (rows, under) = match out {
            Out::None => return Reply::none(),
            Out::Redraw => return Reply::redraw(),
            Out::Run(i) => {
                return match COMMANDS.get(i as usize).and_then(|c| c.1) {
                    Some((t, r)) => Reply {
                        redraw: true,
                        ..self.command(t, r, ctx)
                    },
                    None => Reply::redraw(),
                };
            }
            Out::Menu(i, under) => (self.command_rows(i), under),
            Out::More(under) => match self.cmdbar_layout(ctx) {
                Some(l) => (self.folded_rows(&l), under),
                None => return Reply::none(),
            },
        };
        self.context = Popup::open(rows, under.x, under.bottom(), ctx, by_keyboard);
        if self.context.is_none() {
            self.commands.menu_closed();
        }
        Reply::redraw()
    }

    /// The pointer in the window: Some for a press on the bar and the release ending a hold,
    /// which are the bar's alone; None with whether the bar relit for the rest.
    pub(crate) fn command_pointer(&mut self, p: &PointerInput, ctx: &Ctx) -> (Option<Reply>, bool) {
        let Some(l) = self.cmdbar_layout(ctx) else {
            return (None, false);
        };
        let (out, lit) = self.commands.window_pointer(p, &l);
        (out.map(|o| self.command_out(o, false, ctx)), lit)
    }

    pub(crate) fn command_leave(&mut self) -> bool {
        self.commands.bar.hot.take().is_some()
    }

    /// The menu a command or the toolbar's » opened closed: what opened it stops showing held.
    pub(crate) fn command_menu_closed(&mut self) {
        self.commands.menu_closed();
        self.tools.bar.more_held = false;
    }

    /// A key while the bar has the keyboard: the bar's own keys, and Escape hands the keyboard
    /// back to the picture. `None` for the keys it leaves to the window.
    pub(crate) fn command_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let l = self.cmdbar_layout(ctx)?;
        if k.sym == keysym::ESCAPE && !k.mods.ctrl && !k.mods.alt {
            self.focus_pane(strip::Pane::Picture, false, ctx);
            return Some(Reply::redraw());
        }
        let out = self.commands.key(k, &l)?;
        Some(self.command_out(out, true, ctx))
    }
}
