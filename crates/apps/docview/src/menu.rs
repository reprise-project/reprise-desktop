//! The menu bar's rows and what each does.

use super::*;

fn mi(label: &str, shortcut: Option<&str>) -> MenuItem {
    MenuItem::item(label).shortcut(shortcut.map(str::to_string))
}

pub(crate) mod title {
    pub const FILE: usize = 0;
    pub const EDIT: usize = 1;
    pub const VIEW: usize = 2;
}

pub(crate) mod row {
    pub const OPEN: usize = 0;
    pub const PAGE_SETUP: usize = 2;
    pub const PREVIEW: usize = 3;
    pub const PRINT: usize = 4;
    pub const EXIT: usize = 6;
    pub const COPY: usize = 0;
    pub const SELECT_ALL: usize = 1;
    pub const FIND: usize = 3;
    pub const FIND_NEXT: usize = 4;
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
    pub const STATUS_BAR: usize = 15;
}

pub(crate) fn menus() -> Vec<(String, Vec<MenuItem>)> {
    vec![
        (
            tr!("menu-file"),
            vec![
                mi(&tr!("menu-open"), Some("Ctrl+O")),
                MenuItem::Separator,
                mi(&tr!("menu-page-setup"), None),
                mi(&tr!("menu-print-preview"), None),
                mi(&tr!("menu-print"), Some("Ctrl+P")),
                MenuItem::Separator,
                mi(&tr!("menu-exit"), None),
            ],
        ),
        (
            tr!("menu-edit"),
            vec![
                mi(&tr!("menu-copy"), Some("Ctrl+C")),
                mi(&tr!("menu-select-all"), Some("Ctrl+A")),
                MenuItem::Separator,
                mi(&tr!("menu-find"), Some("Ctrl+F")),
                mi(&tr!("menu-find-next"), Some("F3")),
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
                mi(&tr!("menu-go-to"), Some("Ctrl+G")),
                MenuItem::Separator,
                mi(&tr!("menu-zoom-in"), Some("Ctrl++")),
                mi(&tr!("menu-zoom-out"), Some("Ctrl+-")),
                mi(&tr!("menu-actual-size"), Some("Ctrl+0")),
                mi(&tr!("menu-fit-page"), Some("Ctrl+1")).checked(false),
                mi(&tr!("menu-fit-width"), Some("Ctrl+2")).checked(true),
                MenuItem::Separator,
                mi(&tr!("menu-status-bar"), None).checked(true),
            ],
        ),
    ]
}

impl Viewer {
    pub(crate) fn row_live(&self, t: usize, r: usize) -> bool {
        matches!(self.bar.menus[t][r], MenuItem::Entry { enabled: true, .. })
    }

    /// An accelerator reaches here without the menu, so a greyed row refuses it too.
    pub(crate) fn command(&mut self, title: usize, row: usize, ctx: &Ctx) -> Reply {
        if !self.row_live(title, row) {
            return Reply::none();
        }
        let n = self.page_count();
        match (title, row) {
            (title::FILE, row::OPEN) => self.open_dialog(),
            (title::FILE, row::PAGE_SETUP) => self.printing.page_setup(ctx),
            (title::FILE, row::PREVIEW) => self.open_preview(ctx),
            (title::FILE, row::PRINT) => self.open_print(ctx),
            (title::FILE, row::EXIT) => {
                return Reply {
                    quit: true,
                    ..Reply::none()
                };
            }
            (title::EDIT, row::COPY) => return self.copy(),
            (title::EDIT, row::SELECT_ALL) => self.select_all(),
            (title::EDIT, row::FIND) => {
                self.open_find();
                return Reply::redraw_all();
            }
            (title::EDIT, row::FIND_NEXT) => {
                self.find_next();
                return Reply::redraw_all();
            }
            (title::VIEW, row::THUMBNAILS) => self.toggle_side(Side::Thumbnails, ctx),
            (title::VIEW, row::BOOKMARKS) => self.toggle_side(Side::Bookmarks, ctx),
            (title::VIEW, row::PREVIOUS) => self.go_to(self.current.saturating_sub(1), ctx),
            (title::VIEW, row::NEXT) => self.go_to(self.current + 1, ctx),
            (title::VIEW, row::FIRST) => self.go_to(0, ctx),
            (title::VIEW, row::LAST) => self.go_to(n.saturating_sub(1), ctx),
            (title::VIEW, row::GO_TO) => self.focus_field(),
            (title::VIEW, row::ZOOM_IN) => self.zoom_step(true, None, ctx),
            (title::VIEW, row::ZOOM_OUT) => self.zoom_step(false, None, ctx),
            (title::VIEW, row::ACTUAL) => self.set_zoom(Zoom::Ratio(1.0), None),
            (title::VIEW, row::FIT_PAGE) => self.set_zoom(Zoom::Page, None),
            (title::VIEW, row::FIT_WIDTH) => self.set_zoom(Zoom::Width, None),
            (title::VIEW, row::STATUS_BAR) => self.status_bar = !self.status_bar,
            _ => {}
        }
        Reply::redraw()
    }

    /// Grey the rows that cannot act on what shows, and tick the ones that are on.
    pub(crate) fn sync_menus(&mut self) {
        let shown = self.doc.is_some();
        let n = self.page_count();
        let outline = self.doc.as_ref().is_some_and(|d| !d.outline.is_empty());
        let picked = shown && self.selection.is_some_and(|s| s.anchor != s.head);
        let (first, last) = (self.current == 0, self.current + 1 >= n);
        let live = [
            (title::FILE, row::PREVIEW, shown),
            (title::FILE, row::PRINT, shown),
            (title::EDIT, row::COPY, picked),
            (title::EDIT, row::SELECT_ALL, shown),
            (title::EDIT, row::FIND, shown),
            (title::EDIT, row::FIND_NEXT, shown),
            (title::VIEW, row::THUMBNAILS, shown),
            (title::VIEW, row::BOOKMARKS, outline),
            (title::VIEW, row::PREVIOUS, shown && !first),
            (title::VIEW, row::NEXT, shown && !last),
            (title::VIEW, row::FIRST, shown && !first),
            (title::VIEW, row::LAST, shown && !last),
            (title::VIEW, row::GO_TO, shown),
            (title::VIEW, row::ZOOM_IN, shown),
            (title::VIEW, row::ZOOM_OUT, shown),
            (title::VIEW, row::ACTUAL, shown),
            (title::VIEW, row::FIT_PAGE, shown),
            (title::VIEW, row::FIT_WIDTH, shown),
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
            (row::STATUS_BAR, self.status_bar),
        ];
        for (r, on) in checks {
            self.bar.menus[title::VIEW][r].set_checked(on);
        }
        self.sync_toolbar();
    }
}
