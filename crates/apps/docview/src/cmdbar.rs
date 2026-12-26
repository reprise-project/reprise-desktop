//! The command bar that stands in for the toolbar in a look with one. The menu bar then shows only
//! while Alt, F10 or File > Menu Bar has it. Each command runs a menu bar row and greys with it.

use super::*;
use menu::{row, title};
use repriseapp::cmdbar::{Command, MenuRow, Out, Row, Table};
use repriseapp::ctxmenu::{self, Menu};
use repriseapp::{KeyInput, PointerInput};
use reprisekit::controls::commandbar::{self, RightItem};
use reprisekit::controls::editmenu;
use reprisekit::textedit::keysym;

const RECENT: Row = (title::FILE, row::RECENT);

const TABLE: Table = Table { commands: &COMMANDS, recent: RECENT };

const COMMANDS: [Command; 6] = [
    (
        || tr!("command-file"),
        None,
        &[
            Some((title::FILE, row::OPEN)),
            Some((title::FILE, row::SAVE_COPY)),
            Some((title::FILE, row::SHOW_IN_FOLDER)),
            None,
            Some((title::EDIT, row::COPY)),
            Some((title::EDIT, row::SELECT_ALL)),
            None,
            Some((title::EDIT, row::FIND)),
            Some((title::EDIT, row::FIND_NEXT)),
            Some((title::EDIT, row::FIND_PREVIOUS)),
            None,
            Some((title::COMMAND_BAR, row::MENU_BAR)),
            None,
            Some(RECENT),
        ],
    ),
    (
        || tr!("command-print"),
        Some((title::FILE, row::PRINT)),
        &[Some((title::FILE, row::PREVIEW)), Some((title::FILE, row::PAGE_SETUP))],
    ),
    (|| tr!("command-previous"), Some((title::VIEW, row::PREVIOUS)), &[]),
    (|| tr!("command-next"), Some((title::VIEW, row::NEXT)), &[]),
    (
        || tr!("command-zoom"),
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
        || tr!("command-view"),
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
            Some((title::VIEW, row::FULL_SCREEN)),
            Some((title::VIEW, row::STATUS_BAR)),
        ],
    ),
];

/// The context menu's rows. Full screen shows no picked text and no match, and takes the middle
/// ones alone.
const CONTEXT: [&[(usize, usize)]; 3] = [
    &[(title::EDIT, row::COPY), (title::EDIT, row::SELECT_ALL), (title::EDIT, row::FIND)],
    &[
        (title::VIEW, row::ROTATE_LEFT),
        (title::VIEW, row::ROTATE_RIGHT),
        (title::VIEW, row::FULL_SCREEN),
    ],
    &[(title::FILE, row::PRINT)],
];

impl Viewer {
    /// Always in a look without a command bar.
    pub(crate) fn menu_shown(&self, ctx: &Ctx) -> bool {
        !self.full && repriseapp::cmdbar::menu_shown(&ctx.theme, &self.bar, self.bars.menu_bar)
    }

    pub(crate) fn cmdbar_layout(&self, ctx: &Ctx) -> Option<commandbar::Layout> {
        if self.full || !repriseapp::cmdbar::shown(&ctx.theme) {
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

    pub(crate) fn sync_commands(&mut self) {
        self.commands.set_items(TABLE.items(|(t, r)| self.row_live(t, r)));
    }

    fn command_row(&self, at: Row) -> MenuRow<Row> {
        match at {
            (title::COMMAND_BAR, _) => {
                (MenuItem::item(&tr!("command-menu-bar")).checked(self.bars.menu_bar), Some(at))
            }
            (t, r) => self.bar.row(t, r),
        }
    }

    pub(crate) fn folded_rows(&self, l: &commandbar::Layout) -> Vec<MenuRow<Row>> {
        let exit = self.menu_files.exit_row();
        TABLE.more(self.commands.bar.folded(l), exit, |at| self.command_row(at))
    }

    /// A menu holds the part that opened it until the menu closes.
    fn command_out(&mut self, out: Out, by_keyboard: bool, ctx: &Ctx) -> Reply {
        let (rows, under) = match out {
            Out::None => return Reply::none(),
            Out::Redraw => return Reply::redraw(),
            Out::Run(i) => {
                return match TABLE.runs(i) {
                    Some((t, r)) => Reply { redraw: true, ..self.command(t, r, ctx) },
                    None => Reply::redraw(),
                };
            }
            Out::Menu(i, under) => {
                let exit = self.menu_files.exit_row();
                (TABLE.menu(i, exit, |at| self.command_row(at)), under)
            }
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

    /// Some for a press on the bar and the release ending a hold, which are the bar's alone; else
    /// None, with whether the bar relit.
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

    /// The bar's first command, or its last when `back`.
    pub(crate) fn focus_commands(&mut self, back: bool, ctx: &Ctx) {
        if let Some(l) = self.cmdbar_layout(ctx) {
            self.commands.take_focus(&l, back);
        }
    }

    /// Escape hands the keyboard back to the pages. `None` for the keys left to the window.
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

    pub(crate) fn open_context(&mut self, x: i32, y: i32, by_keyboard: bool, ctx: &Ctx) -> Reply {
        let groups = if self.full { &CONTEXT[1..2] } else { &CONTEXT[..] };
        let groups: Vec<Vec<_>> = (groups.iter())
            .map(|rows| rows.iter().map(|&(t, r)| self.bar.row(t, r)).collect())
            .collect();
        self.bar.close();
        self.pages.release();
        let picked = self.drag_ended();
        let rows = groups.join(&(MenuItem::Separator, None));
        self.command_menu = Popup::open(rows, x, y, ctx, by_keyboard);
        Reply::redraw().and(picked)
    }

    /// The Menu key and Shift+F10, in the middle of the view.
    pub(crate) fn context_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let v = self.frame(ctx).filter(|_| editmenu::opens(k.sym, k.mods.shift))?.lay.view;
        Some(self.open_context(v.x + v.width / 2, v.y + v.height / 2, true, ctx))
    }

    pub(crate) fn command_menu_event(&mut self, ev: &Event, ctx: &Ctx) -> Option<Reply> {
        let chosen = match ctxmenu::event(&mut self.command_menu, ev, ctx) {
            Menu::Passed => return None,
            Menu::Taken(reply) => return Some(*reply),
            Menu::Closed => None,
            Menu::Chosen(at) => Some(at),
        };
        self.commands.menu_closed();
        Some(match chosen {
            Some((t, r)) => Reply { redraw: true, ..self.command(t, r, ctx) },
            None => Reply::redraw(),
        })
    }
}
