//! The menu bar's rows and what each does.

use super::*;
use reprisekit::controls::accel::{self, Accel};

fn mi(label: &str, shortcut: Option<&str>) -> MenuItem {
    MenuItem::item(label).shortcut(shortcut.map(str::to_string))
}

/// The Ctrl keys that run a row without the menu, and the shortcut text of those rows.
pub(crate) const KEYS: &[(Accel, (usize, usize))] = &[
    (Accel::ctrl(0x6f), (title::FILE, row::OPEN)),
    (Accel::ctrl(0x73), (title::FILE, row::SAVE_COPY)),
    (Accel::ctrl_shift(0x73), (title::FILE, row::SAVE_COPY)),
    (Accel::ctrl(0x70), (title::FILE, row::PRINT)),
    (Accel::ctrl(0x63), (title::EDIT, row::COPY)),
    (Accel::ctrl(0x61), (title::EDIT, row::SELECT_ALL)),
    // Shift is free on the edit keys, as in a text box.
    (Accel::ctrl_shift(0x63), (title::EDIT, row::COPY)),
    (Accel::ctrl_shift(0x61), (title::EDIT, row::SELECT_ALL)),
    (Accel::ctrl(0x66), (title::EDIT, row::FIND)),
    (Accel::ctrl(0x67), (title::VIEW, row::GO_TO)),
    (Accel::ctrl(0x2b), (title::VIEW, row::ZOOM_IN)),
    (Accel::ctrl(0x2d), (title::VIEW, row::ZOOM_OUT)),
    (Accel::ctrl(0x30), (title::VIEW, row::ACTUAL)),
    (Accel::ctrl(0x31), (title::VIEW, row::FIT_PAGE)),
    (Accel::ctrl(0x32), (title::VIEW, row::FIT_WIDTH)),
    (Accel::ctrl(0x6c), (title::VIEW, row::ROTATE_LEFT)),
    (Accel::ctrl(0x72), (title::VIEW, row::ROTATE_RIGHT)),
];

pub(crate) mod title {
    pub const FILE: usize = 0;
    pub const EDIT: usize = 1;
    pub const VIEW: usize = 2;
    pub const HELP: usize = 3;
    /// The command bar's own rows, past the menu bar's titles.
    pub const COMMAND_BAR: usize = 4;
}

pub(crate) mod row {
    pub const OPEN: usize = 0;
    pub const SAVE_COPY: usize = 1;
    pub const SHOW_IN_FOLDER: usize = 2;
    pub const PAGE_SETUP: usize = 4;
    pub const PREVIEW: usize = 5;
    pub const PRINT: usize = 6;
    /// The first recent file; Exit while there is none.
    pub const RECENT: usize = 8;
    pub const COPY: usize = 0;
    pub const SELECT_ALL: usize = 1;
    pub const FIND: usize = 3;
    pub const FIND_NEXT: usize = 4;
    pub const FIND_PREVIOUS: usize = 5;
    pub const THUMBNAILS: usize = 0;
    pub const BOOKMARKS: usize = 1;
    pub const PREVIOUS: usize = 3;
    pub const NEXT: usize = 4;
    pub const FIRST: usize = 5;
    pub const LAST: usize = 6;
    pub const GO_TO: usize = 7;
    pub const ZOOM_IN: usize = 9;
    pub const ZOOM_OUT: usize = 10;
    pub const ACTUAL: usize = 11;
    pub const FIT_PAGE: usize = 12;
    pub const FIT_WIDTH: usize = 13;
    pub const TWO_PAGES: usize = 15;
    pub const ROTATE_LEFT: usize = 16;
    pub const ROTATE_RIGHT: usize = 17;
    pub const FULL_SCREEN: usize = 19;
    pub const STATUS_BAR: usize = 20;
    pub const ABOUT: usize = repriseapp::about::HELP_ABOUT;
    pub const MENU_BAR: usize = 0;
}

pub(crate) fn menus() -> Vec<(String, Vec<MenuItem>)> {
    vec![
        (
            tr!("menu-file"),
            vec![
                accel::item(&tr!("menu-open"), KEYS, (title::FILE, row::OPEN)),
                accel::item(&tr!("menu-save-copy"), KEYS, (title::FILE, row::SAVE_COPY)),
                mi(&tr!("menu-show-in-folder"), None),
                MenuItem::Separator,
                mi(&tr!("menu-page-setup"), None),
                mi(&tr!("menu-print-preview"), None),
                accel::item(&tr!("menu-print"), KEYS, (title::FILE, row::PRINT)),
                MenuItem::Separator,
                mi(&tr!("menu-exit"), None),
            ],
        ),
        (
            tr!("menu-edit"),
            vec![
                accel::item(&tr!("menu-copy"), KEYS, (title::EDIT, row::COPY)),
                accel::item(&tr!("menu-select-all"), KEYS, (title::EDIT, row::SELECT_ALL)),
                MenuItem::Separator,
                accel::item(&tr!("menu-find"), KEYS, (title::EDIT, row::FIND)),
                mi(&tr!("menu-find-next"), Some("F3")),
                mi(&tr!("menu-find-previous"), Some("Shift+F3")),
            ],
        ),
        (
            tr!("menu-view"),
            vec![
                mi(&tr!("menu-thumbnails"), None).checked(false),
                mi(&tr!("menu-bookmarks"), None).checked(false),
                MenuItem::Separator,
                mi(&tr!("menu-previous"), Some("Left")),
                mi(&tr!("menu-next"), Some("Right")),
                mi(&tr!("menu-first"), Some("Home")),
                mi(&tr!("menu-last"), Some("End")),
                accel::item(&tr!("menu-go-to"), KEYS, (title::VIEW, row::GO_TO)),
                MenuItem::Separator,
                accel::item(&tr!("menu-zoom-in"), KEYS, (title::VIEW, row::ZOOM_IN)),
                accel::item(&tr!("menu-zoom-out"), KEYS, (title::VIEW, row::ZOOM_OUT)),
                accel::item(&tr!("menu-actual-size"), KEYS, (title::VIEW, row::ACTUAL)),
                accel::item(&tr!("menu-fit-page"), KEYS, (title::VIEW, row::FIT_PAGE))
                    .checked(false),
                accel::item(&tr!("menu-fit-width"), KEYS, (title::VIEW, row::FIT_WIDTH))
                    .checked(true),
                MenuItem::Separator,
                mi(&tr!("menu-two-pages"), None).checked(false),
                accel::item(&tr!("menu-rotate-left"), KEYS, (title::VIEW, row::ROTATE_LEFT)),
                accel::item(&tr!("menu-rotate-right"), KEYS, (title::VIEW, row::ROTATE_RIGHT)),
                MenuItem::Separator,
                mi(&tr!("menu-full-screen"), Some("F11")),
                mi(&tr!("menu-status-bar"), None).checked(true),
            ],
        ),
        repriseapp::about::help_menu(&tr!("menu-about")),
    ]
}

impl Viewer {
    pub(crate) fn row_live(&self, t: usize, r: usize) -> bool {
        matches!(self.bar.menus[t][r], MenuItem::Entry { enabled: true, .. })
    }

    /// An accelerator reaches here without the menu, so a greyed row refuses it too.
    pub(crate) fn command(&mut self, title: usize, row: usize, ctx: &Ctx) -> Reply {
        if (title, row) == (title::COMMAND_BAR, row::MENU_BAR) {
            self.keep_bars(|b| b.menu_bar = !b.menu_bar);
            return Reply::redraw();
        }
        // A fitted zoom's room to step comes from the layout, which a resize since the last draw
        // has moved.
        if title == title::VIEW && matches!(row, row::ZOOM_IN | row::ZOOM_OUT) {
            self.frame(ctx);
            self.sync_menus();
        }
        if !self.row_live(title, row) {
            return Reply::none();
        }
        if title == title::FILE
            && let Some(path) = self.menu_files.file_at(row)
        {
            let path = path.to_path_buf();
            return self.open_picked(path);
        }
        let n = self.page_count();
        match (title, row) {
            (title::FILE, row::OPEN) => self.open_dialog(),
            (title::FILE, row::SAVE_COPY) => self.save_copy_dialog(),
            (title::FILE, row::SHOW_IN_FOLDER) => {
                let spawn = self.path.iter().map(|p| reprisefs::apps::open_location_argv(p));
                return Reply { spawn: spawn.collect(), ..Reply::none() };
            }
            (title::FILE, row::PAGE_SETUP) => self.printing.page_setup(),
            (title::FILE, row::PREVIEW) => self.open_preview(ctx),
            (title::FILE, row::PRINT) => self.open_print(ctx),
            (title::FILE, r) if r == self.menu_files.exit_row() => return Reply::quit(),
            (title::EDIT, row::COPY) => return self.copy(),
            (title::EDIT, row::SELECT_ALL) => self.select_all(),
            (title::EDIT, row::FIND) => {
                self.open_find();
                return Reply::redraw_all();
            }
            (title::EDIT, row::FIND_NEXT | row::FIND_PREVIOUS) => {
                self.find_next(row == row::FIND_PREVIOUS);
                return Reply::redraw_all();
            }
            (title::VIEW, row::THUMBNAILS) => self.toggle_side(Side::Thumbnails, ctx),
            (title::VIEW, row::BOOKMARKS) => self.toggle_side(Side::Bookmarks, ctx),
            (title::VIEW, row::PREVIOUS) => {
                let row = self.current / self.spread.across();
                self.go_to(row.saturating_sub(1) * self.spread.across(), ctx);
            }
            (title::VIEW, row::NEXT) => {
                let row = self.current / self.spread.across();
                self.go_to((row + 1) * self.spread.across(), ctx);
            }
            (title::VIEW, row::FIRST) => self.go_to(0, ctx),
            (title::VIEW, row::LAST) => self.go_to(n.saturating_sub(1), ctx),
            (title::VIEW, row::GO_TO) => self.focus_field(),
            (title::VIEW, row::ZOOM_IN) => self.zoom_step(true, None, ctx),
            (title::VIEW, row::ZOOM_OUT) => self.zoom_step(false, None, ctx),
            (title::VIEW, row::ACTUAL) => self.set_zoom(Zoom::Ratio(1.0), None),
            (title::VIEW, row::FIT_PAGE) => {
                self.set_zoom(Zoom::Page, None);
                self.go_to(self.current, ctx);
            }
            (title::VIEW, row::FIT_WIDTH) => self.set_zoom(Zoom::Width, None),
            (title::VIEW, row::TWO_PAGES) => self.toggle_spread(ctx),
            (title::VIEW, row::ROTATE_LEFT) => self.rotate(false, ctx),
            (title::VIEW, row::ROTATE_RIGHT) => self.rotate(true, ctx),
            (title::VIEW, row::FULL_SCREEN) => return self.full_screen(!self.full),
            (title::VIEW, row::STATUS_BAR) => self.keep_bars(|b| b.status_bar = !b.status_bar),
            (title::HELP, row::ABOUT) => {
                (self.about).open(
                    tr!("title-about"),
                    &tr!("name"),
                    repriseapp::program_icon("x-office-document"),
                );
            }
            _ => {}
        }
        Reply::redraw()
    }

    pub(crate) fn sync_menus(&mut self) {
        // The rows of an open menu name these by their number.
        if self.command_menu.is_none() {
            self.menu_files.show(&mut self.bar.menus[title::FILE], self.recent.files());
        }
        let shown = self.doc.is_some();
        let n = self.page_count();
        let outline = self.doc.as_ref().is_some_and(|d| !d.outline.is_empty());
        let picked = shown && !self.picks_nothing();
        let (first, last) = (self.current == 0, self.current + 1 >= n);
        let across = self.spread.across();
        let (first_row, last_row) =
            (self.current < across, (self.current / across + 1) * across >= n);
        let (zoom_in, zoom_out) = self.zoom_room();
        let live = [
            // One that opens meanwhile would take its place behind the dialog.
            (title::FILE, row::SAVE_COPY, shown && self.opening.is_none()),
            (title::FILE, row::SHOW_IN_FOLDER, shown),
            (title::FILE, row::PREVIEW, shown),
            (title::FILE, row::PRINT, shown),
            (title::EDIT, row::COPY, picked),
            (title::EDIT, row::SELECT_ALL, shown),
            (title::EDIT, row::FIND, shown),
            (title::EDIT, row::FIND_NEXT, shown),
            (title::EDIT, row::FIND_PREVIOUS, shown),
            (title::VIEW, row::THUMBNAILS, shown),
            (title::VIEW, row::BOOKMARKS, outline),
            (title::VIEW, row::PREVIOUS, shown && !first_row),
            (title::VIEW, row::NEXT, shown && !last_row),
            (title::VIEW, row::FIRST, shown && !first),
            (title::VIEW, row::LAST, shown && !last),
            (title::VIEW, row::GO_TO, shown && self.field_shown),
            (title::VIEW, row::ZOOM_IN, shown && zoom_in),
            (title::VIEW, row::ZOOM_OUT, shown && zoom_out),
            (title::VIEW, row::ACTUAL, shown),
            (title::VIEW, row::FIT_PAGE, shown),
            (title::VIEW, row::FIT_WIDTH, shown),
            (title::VIEW, row::TWO_PAGES, shown),
            (title::VIEW, row::ROTATE_LEFT, shown),
            (title::VIEW, row::ROTATE_RIGHT, shown),
            (title::VIEW, row::FULL_SCREEN, shown),
        ];
        for (t, r, on) in live {
            if let MenuItem::Entry { enabled, .. } = &mut self.bar.menus[t][r] {
                *enabled = on;
            }
        }
        let side = self.side.filter(|_| shown);
        let checks = [
            (row::THUMBNAILS, side == Some(Side::Thumbnails)),
            (row::BOOKMARKS, side == Some(Side::Bookmarks)),
            (row::FIT_PAGE, self.zoom == Zoom::Page),
            (row::FIT_WIDTH, self.zoom == Zoom::Width),
            (row::TWO_PAGES, self.spread == Spread::Two),
            (row::STATUS_BAR, self.bars.status_bar),
        ];
        for (r, on) in checks {
            self.bar.menus[title::VIEW][r].set_checked(on);
        }
        self.sync_toolbar();
        self.sync_commands();
    }
}
