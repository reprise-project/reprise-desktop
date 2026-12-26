//! The command bar that stands in for the toolbar in a look with one. The menu bar then shows only
//! while Alt, F10 or File > Menu Bar has it. Each command runs a menu bar row and greys with it.

use super::*;
use menu::{row, title};
use repriseapp::cmdbar::{self, Fold, MenuRow, Out};
use repriseapp::{KeyInput, PointerInput};
use reprisekit::controls::commandbar::{self, Drop, Item, RightItem};
use reprisekit::controls::editmenu;
use reprisekit::textedit::keysym;

/// A command: its label, the row its press runs (none for a menu) and the rows of its menu.
type Command = (fn() -> String, Option<(usize, usize)>, &'static [Option<(usize, usize)>]);

/// The recent files and below them Exit, which the » menu keeps last.
const RECENT: Option<(usize, usize)> = Some((title::FILE, row::RECENT));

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
            RECENT,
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

    fn command_rows(&self, command: u32) -> Vec<(MenuItem, Option<(usize, usize)>)> {
        let rows = COMMANDS.get(command as usize).map_or(&[][..], |c| c.2);
        let recent = (row::RECENT..=self.menu_files.exit_row()).map(|r| Some((title::FILE, r)));
        (rows.iter())
            .flat_map(|at| match *at {
                RECENT => recent.clone().collect(),
                at => vec![at],
            })
            .map(|at| match at {
                Some((title::COMMAND_BAR, r)) => {
                    let item = MenuItem::item(&tr!("command-menu-bar")).checked(self.bars.menu_bar);
                    (item, Some((title::COMMAND_BAR, r)))
                }
                Some((t, r)) => self.bar.row(t, r),
                None => (MenuItem::Separator, None),
            })
            .collect()
    }

    /// The folded commands' rows in bar order, with File's Exit last.
    pub(crate) fn folded_rows(&self, l: &commandbar::Layout) -> Vec<MenuRow<(usize, usize)>> {
        let mut exit = Vec::new();
        let parts: Vec<_> = (self.commands.bar.folded(l))
            .map(|i| match COMMANDS[i].1 {
                Some((t, r)) => Fold::Row(self.bar.row(t, r)),
                None => {
                    let mut menu = self.command_rows(i as u32);
                    if COMMANDS[i].2.last() == Some(&RECENT) {
                        exit = menu.split_off(menu.len() - 1);
                    }
                    Fold::Menu(menu)
                }
            })
            .collect();
        cmdbar::more_menu(parts, exit)
    }

    /// A menu holds the part that opened it until the menu closes.
    fn command_out(&mut self, out: Out, by_keyboard: bool, ctx: &Ctx) -> Reply {
        let (rows, under) = match out {
            Out::None => return Reply::none(),
            Out::Redraw => return Reply::redraw(),
            Out::Run(i) => {
                return match COMMANDS.get(i as usize).and_then(|c| c.1) {
                    Some((t, r)) => Reply { redraw: true, ..self.command(t, r, ctx) },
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
            Some((t, r)) => Reply { redraw: true, ..self.command(t, r, ctx) },
            None => Reply::redraw(),
        })
    }
}
