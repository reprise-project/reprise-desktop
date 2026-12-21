//! The command bar a look with one draws in place of the toolbar, the menu bar shown over it only
//! while Alt, F10 or File > Menu Bar has it: File opens a menu of the File and Edit rows and Menu
//! Bar, Print prints with Print Preview and Page Setup on its drop, Previous and Next turn the
//! page, Zoom and View open menus of the View rows. The page field and its "of N" sit at the
//! bar's right end before the inert help mark. Each command runs a menu bar row and greys with it.

use super::*;
use menu::{row, title};
use repriseapp::cmdbar::{self, Fold, MenuRow, Out};
use repriseapp::{KeyInput, PointerInput};
use reprisekit::controls::commandbar::{self, Drop, Item, RightItem};
use reprisekit::textedit::keysym;

/// A command: its label, the row its press runs (none for a menu) and the rows of its menu.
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

fn previous() -> String {
    tr!("command-previous")
}

fn next() -> String {
    tr!("command-next")
}

fn zoom() -> String {
    tr!("command-zoom")
}

fn view() -> String {
    tr!("command-view")
}

/// File's Exit, which the » menu keeps last.
const FILE_EXIT: Option<(usize, usize)> = Some((title::FILE, row::EXIT));

const COMMANDS: [Command; 6] = [
    (
        file,
        None,
        &[
            Some((title::FILE, row::OPEN)),
            None,
            Some((title::EDIT, row::COPY)),
            Some((title::EDIT, row::SELECT_ALL)),
            None,
            Some((title::EDIT, row::FIND)),
            Some((title::EDIT, row::FIND_NEXT)),
            None,
            Some((title::COMMAND_BAR, row::MENU_BAR)),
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
    (previous, Some((title::VIEW, row::PREVIOUS)), &[]),
    (next, Some((title::VIEW, row::NEXT)), &[]),
    (
        zoom,
        None,
        &[
            Some((title::VIEW, row::ZOOM_IN)),
            Some((title::VIEW, row::ZOOM_OUT)),
            None,
            Some((title::VIEW, row::ACTUAL)),
            Some((title::VIEW, row::FIT_PAGE)),
            Some((title::VIEW, row::FIT_WIDTH)),
        ],
    ),
    (
        view,
        None,
        &[
            Some((title::VIEW, row::THUMBNAILS)),
            Some((title::VIEW, row::BOOKMARKS)),
            None,
            Some((title::VIEW, row::FIRST)),
            Some((title::VIEW, row::LAST)),
            Some((title::VIEW, row::GO_TO)),
            None,
            Some((title::VIEW, row::TWO_PAGES)),
            Some((title::VIEW, row::ROTATE_LEFT)),
            Some((title::VIEW, row::ROTATE_RIGHT)),
            None,
            Some((title::VIEW, row::STATUS_BAR)),
        ],
    ),
];

impl Viewer {
    /// The menu bar shows: always in a look without a command bar, else while
    /// [`repriseapp::cmdbar::menu_shown`] shows it.
    pub(crate) fn menu_shown(&self, ctx: &Ctx) -> bool {
        repriseapp::cmdbar::menu_shown(&ctx.theme, &self.bar, self.menu_kept)
    }

    /// The bar's place under the menu bar, in a look that draws one, with room for the page field.
    pub(crate) fn cmdbar_layout(&self, ctx: &Ctx) -> Option<commandbar::Layout> {
        if !repriseapp::cmdbar::shown(&ctx.theme) {
            return None;
        }
        let cm = ctx.theme.controls();
        let top = match self.menu_shown(ctx) {
            true => reprisekit::controls::menubar::bar_h(&cm),
            false => 0,
        };
        let r = Rect::new(0, top, ctx.size.0, commandbar::height(&cm));
        // The room's width follows the text, so it is set on a copy at each layout.
        let mut bar = self.commands.bar.clone();
        bar.right = vec![RightItem::Room(self.field_room(ctx)), RightItem::Help];
        let px = ctx.theme.fonts.size_px;
        Some(commandbar::layout(&bar, r, &ctx.text, px, &cm))
    }

    /// The commands, each live while the row its press runs is; a menu always opens.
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

    /// The menu `command`'s press or drop opens: its rows, greyed and ticked as the menu bar's.
    fn command_rows(&self, command: u32) -> Vec<(MenuItem, Option<(usize, usize)>)> {
        let rows = COMMANDS.get(command as usize).map_or(&[][..], |c| c.2);
        rows.iter()
            .map(|at| match *at {
                Some((title::COMMAND_BAR, r)) => {
                    let item = MenuItem::item(&tr!("command-menu-bar")).checked(self.menu_kept);
                    (item, Some((title::COMMAND_BAR, r)))
                }
                Some((t, r)) => self.row_item(t, r),
                None => (MenuItem::Separator, None),
            })
            .collect()
    }

    pub(crate) fn row_item(&self, t: usize, r: usize) -> (MenuItem, Option<(usize, usize)>) {
        let item = self.bar.menus[t][r].clone();
        let live = matches!(item, MenuItem::Entry { enabled: true, .. });
        (item, live.then_some((t, r)))
    }

    /// The » menu: the folded commands' rows in bar order, as [`cmdbar::more_menu`] sets them
    /// apart, with File's Exit last.
    pub(crate) fn folded_rows(&self, l: &commandbar::Layout) -> Vec<MenuRow<(usize, usize)>> {
        let mut exit = Vec::new();
        let parts: Vec<_> = (self.commands.bar.folded(l))
            .map(|i| match COMMANDS[i].1 {
                Some((t, r)) => Fold::Row(self.row_item(t, r)),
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
        self.command_menu = Popup::open(rows, under.x, under.bottom(), ctx, by_keyboard);
        if self.command_menu.is_none() {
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

    /// Tab onto the bar: its first command, or its last when `back`. False without a bar.
    pub(crate) fn focus_commands(&mut self, back: bool, ctx: &Ctx) -> bool {
        let Some(l) = self.cmdbar_layout(ctx) else {
            return false;
        };
        self.commands.take_focus(&l, back)
    }

    /// A key while the bar has the keyboard: the bar's own keys, and Escape hands the keyboard
    /// back to the pages. `None` for the keys it leaves to the window.
    pub(crate) fn command_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let l = self.cmdbar_layout(ctx)?;
        if k.sym == keysym::ESCAPE && !k.mods.ctrl && !k.mods.alt {
            self.commands.blur();
            self.focus = Focus::Pages;
            return Some(Reply::redraw());
        }
        let out = self.commands.key(k, &l)?;
        Some(self.command_out(out, true, ctx))
    }

    /// An event while a command's menu is open: it takes the pointer and the keys.
    pub(crate) fn command_menu_event(&mut self, ev: &Event, ctx: &Ctx) -> Option<Reply> {
        use repriseapp::ctxmenu::Step;
        let menu = self.command_menu.as_mut()?;
        let step = match ev {
            Event::Pointer(PointerInput::Press { x, y, .. }) => menu.press(*x, *y, ctx),
            Event::Pointer(PointerInput::Motion { x, y }) => {
                return Some(match menu.motion(*x, *y, ctx) {
                    true => Reply::redraw(),
                    false => Reply::none(),
                });
            }
            Event::Key(k) => menu.key(k, ctx),
            Event::Focus(false) => Step::Closed,
            Event::Pointer(_) | Event::KeyUp(_) => return Some(Reply::none()),
            _ => return None,
        };
        let chosen = match step {
            Step::Chosen(row) => row,
            Step::Closed => None,
            Step::Redraw => return Some(Reply::redraw()),
            Step::None => return Some(Reply::none()),
        };
        self.command_menu = None;
        self.commands.menu_closed();
        Some(match chosen {
            Some((t, r)) => Reply {
                redraw: true,
                ..self.command(t, r, ctx)
            },
            None => Reply::redraw(),
        })
    }
}
