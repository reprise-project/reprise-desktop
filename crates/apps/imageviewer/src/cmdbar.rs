//! The command bar that stands in for the toolbar in a look that has one. Each command runs a menu
//! bar row and greys with it; the help mark is inert.

use super::*;
use menu::{row, title};
use repriseapp::cmdbar::{Bar, Command, MenuRow, Out, Row, Table};
use repriseapp::{KeyInput, PointerInput};
use reprisekit::controls::commandbar::{self, RightItem};
use reprisekit::textedit::keysym;

const RECENT: Row = (title::FILE, row::RECENT);

const TABLE: Table = Table { commands: &COMMANDS, recent: RECENT };

const COMMANDS: [Command; 3] = [
    (
        || tr!("command-file"),
        None,
        &[
            Some((title::FILE, row::OPEN)),
            Some((title::FILE, row::SAVE_AS)),
            Some((title::FILE, row::SHOW_IN_FOLDER)),
            Some((title::FILE, row::BACKGROUND)),
            None,
            Some((title::EDIT, row::COPY)),
            Some((title::EDIT, row::DELETE)),
            Some((title::FILE, row::PROPERTIES)),
            None,
            Some((title::LAYOUT, row::MENU_BAR)),
            None,
            Some(RECENT),
        ],
    ),
    (
        || tr!("command-print"),
        Some((title::FILE, row::PRINT)),
        &[Some((title::FILE, row::PREVIEW)), Some((title::FILE, row::PAGE_SETUP))],
    ),
    (|| tr!("command-edit"), Some((title::FILE, row::EDIT_PICTURE)), &[]),
];

pub(crate) fn new_bar() -> Bar {
    let mut b = Bar::default();
    b.bar.right = vec![RightItem::Help];
    b
}

impl Viewer {
    pub(crate) fn cmdbar_layout(&self, ctx: &Ctx) -> Option<commandbar::Layout> {
        if !self.glass(ctx) {
            return None;
        }
        let cm = ctx.theme.controls();
        let r = Rect::new(0, self.menu_h(ctx), ctx.size.0, commandbar::height(&cm));
        Some(self.commands.layout(r, &ctx.theme, &ctx.text))
    }

    pub(crate) fn sync_commands(&mut self) {
        self.commands.set_items(TABLE.items(|(t, r)| self.row_live(t, r)));
    }

    fn command_row(&self, at: Row) -> MenuRow<Row> {
        match at {
            (title::LAYOUT, _) => (
                MenuItem::item(&tr!("command-menu-bar")).checked(self.slides.kept.menu_bar),
                Some(at),
            ),
            (t, r) => self.bar.row(t, r),
        }
    }

    pub(crate) fn folded_rows(&self, l: &commandbar::Layout) -> Vec<MenuRow<Row>> {
        let exit = self.menu_files.exit_row();
        TABLE.more(self.commands.bar.folded(l), exit, |at| self.command_row(at))
    }

    /// The part that opened a menu shows held until the menu closes.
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
        self.context = Popup::open(rows, under.x, under.bottom(), ctx, by_keyboard);
        if self.context.is_none() {
            self.commands.menu_closed();
        }
        Reply::redraw()
    }

    /// `Some` for a press on the bar and the release ending a hold, which are the bar's alone;
    /// `None` with whether the bar relit for the rest.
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

    pub(crate) fn command_menu_closed(&mut self) {
        self.commands.menu_closed();
        self.tools.bar.more_held = false;
    }

    /// `None` for the keys the bar leaves to the window. Escape gives the picture the keyboard
    /// back.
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
