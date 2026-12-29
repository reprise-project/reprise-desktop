//! The menu bar's rows and what each does.

use super::*;
use reprisefs::orient::Orient;
use reprisekit::controls::accel::{self, Accel};
use std::ffi::OsString;

fn mi(label: &str, shortcut: Option<&str>) -> MenuItem {
    MenuItem::item(label).shortcut(shortcut.map(str::to_string))
}

/// The Ctrl keys that run a row without the menu, and the shortcut text of those rows.
pub(crate) const KEYS: &[(Accel, (usize, usize))] = &[
    (Accel::ctrl(0x6f), (title::FILE, row::OPEN)),
    (Accel::ctrl(0x73), (title::FILE, row::SAVE_AS)),
    // Ctrl+Shift+S saves as, as in Notepad and Paint.
    (Accel::ctrl_shift(0x73), (title::FILE, row::SAVE_AS)),
    (Accel::ctrl(0x70), (title::FILE, row::PRINT)),
    (Accel::ctrl(0x63), (title::EDIT, row::COPY)),
    // Shift is free on Copy, as in a text box.
    (Accel::ctrl_shift(0x63), (title::EDIT, row::COPY)),
    (Accel::ctrl(0x2b), (title::VIEW, row::ZOOM_IN)),
    (Accel::ctrl(0x2d), (title::VIEW, row::ZOOM_OUT)),
    (Accel::ctrl(0x30), (title::VIEW, row::ACTUAL)),
    (Accel::ctrl(0x31), (title::VIEW, row::FIT)),
    (Accel::ctrl(0x72), (title::IMAGE, row::ROTATE_CW)),
    (Accel::ctrl(0x6c), (title::IMAGE, row::ROTATE_CCW)),
];

pub(crate) mod title {
    pub const FILE: usize = 0;
    pub const EDIT: usize = 1;
    pub const VIEW: usize = 2;
    pub const IMAGE: usize = 3;
    pub const HELP: usize = 4;
    /// The command bar's own rows, past the menu bar's titles.
    pub const LAYOUT: usize = 5;
    /// The slideshow menu's rows ([`crate::slides::row`]).
    pub const SLIDESHOW: usize = 6;
}

pub(crate) mod row {
    pub const OPEN: usize = 0;
    pub const SAVE_AS: usize = 1;
    pub const EDIT_PICTURE: usize = 3;
    pub const SHOW_IN_FOLDER: usize = 4;
    pub const BACKGROUND: usize = 5;
    pub const PAGE_SETUP: usize = 7;
    pub const PREVIEW: usize = 8;
    pub const PRINT: usize = 9;
    pub const PROPERTIES: usize = 11;
    /// The first recent picture; Exit while there is none.
    pub const RECENT: usize = 13;
    pub const COPY: usize = 0;
    pub const DELETE: usize = 1;
    pub const PREVIOUS: usize = 0;
    pub const NEXT: usize = 1;
    pub const FIRST: usize = 2;
    pub const LAST: usize = 3;
    pub const ZOOM_IN: usize = 5;
    pub const ZOOM_OUT: usize = 6;
    pub const FIT: usize = 7;
    pub const ACTUAL: usize = 8;
    pub const FULL_SCREEN: usize = 10;
    pub const SLIDESHOW: usize = 11;
    pub const STATUS_BAR: usize = 13;
    pub const ROTATE_CW: usize = 0;
    pub const ROTATE_CCW: usize = 1;
    pub const FLIP_H: usize = 3;
    pub const FLIP_V: usize = 4;
    pub const RESIZE: usize = 6;
    pub const CROP: usize = 7;
    pub const ABOUT: usize = repriseapp::about::HELP_ABOUT;
    pub const MENU_BAR: usize = 0;
}

pub(crate) fn menus() -> Vec<(String, Vec<MenuItem>)> {
    vec![
        (
            tr!("menu-file"),
            vec![
                accel::item(&tr!("menu-open"), KEYS, (title::FILE, row::OPEN)),
                accel::item(&tr!("menu-save-as"), KEYS, (title::FILE, row::SAVE_AS)),
                MenuItem::Separator,
                mi(&tr!("menu-edit-picture"), None),
                mi(&tr!("menu-show-in-folder"), None),
                mi(&tr!("menu-set-background"), None),
                MenuItem::Separator,
                mi(&tr!("menu-page-setup"), None),
                mi(&tr!("menu-print-preview"), None),
                accel::item(&tr!("menu-print"), KEYS, (title::FILE, row::PRINT)),
                MenuItem::Separator,
                mi(&tr!("menu-properties"), Some("Alt+Enter")),
                MenuItem::Separator,
                mi(&tr!("menu-exit"), None),
            ],
        ),
        (
            tr!("menu-edit"),
            vec![
                accel::item(&tr!("menu-copy"), KEYS, (title::EDIT, row::COPY)),
                mi(&tr!("menu-delete"), Some("Del")),
            ],
        ),
        (
            tr!("menu-view"),
            vec![
                mi(&tr!("menu-previous"), Some("Left")),
                mi(&tr!("menu-next"), Some("Right")),
                mi(&tr!("menu-first"), Some("Home")),
                mi(&tr!("menu-last"), Some("End")),
                MenuItem::Separator,
                accel::item(&tr!("menu-zoom-in"), KEYS, (title::VIEW, row::ZOOM_IN)),
                accel::item(&tr!("menu-zoom-out"), KEYS, (title::VIEW, row::ZOOM_OUT)),
                accel::item(&tr!("menu-fit"), KEYS, (title::VIEW, row::FIT)),
                accel::item(&tr!("menu-actual-size"), KEYS, (title::VIEW, row::ACTUAL)),
                MenuItem::Separator,
                mi(&tr!("menu-full-screen"), Some("F11")),
                mi(&tr!("menu-slide-show"), Some("F5")),
                MenuItem::Separator,
                mi(&tr!("menu-status-bar"), None).checked(true),
            ],
        ),
        (
            tr!("menu-image"),
            vec![
                accel::item(&tr!("menu-rotate-cw"), KEYS, (title::IMAGE, row::ROTATE_CW)),
                accel::item(&tr!("menu-rotate-ccw"), KEYS, (title::IMAGE, row::ROTATE_CCW)),
                MenuItem::Separator,
                mi(&tr!("menu-flip-horizontal"), None),
                mi(&tr!("menu-flip-vertical"), None),
                MenuItem::Separator,
                mi(&tr!("menu-resize"), None),
                mi(&tr!("menu-crop"), None),
            ],
        ),
        repriseapp::about::help_menu(&tr!("menu-about")),
    ]
}

impl Viewer {
    /// An accelerator reaches here without the menu, so a greyed row refuses it too.
    pub(crate) fn command(&mut self, title: usize, row: usize, ctx: &Ctx) -> Reply {
        if (title, row) == (title::LAYOUT, row::MENU_BAR) {
            self.keep(|k| k.menu_bar = !k.menu_bar);
            return Reply::redraw();
        }
        if title == title::SLIDESHOW {
            return self.slide_command(row);
        }
        match (title, row) {
            // Greyed or not, as a key pressed too early is told so.
            (title::EDIT, row::COPY) => return self.copy(),
            (title::EDIT, row::DELETE) => return self.ask_delete(false),
            _ => {}
        }
        if !matches!(self.bar.menus[title][row], MenuItem::Entry { enabled: true, .. }) {
            return Reply::none();
        }
        if title == title::FILE
            && let Some(path) = self.menu_files.file_at(row)
        {
            let path = path.to_path_buf();
            return self.leave(save::Leave::Show(path));
        }
        match (title, row) {
            (title::FILE, row::OPEN) => self.open_dialog(),
            (title::FILE, row::SAVE_AS) if self.crop.is_some() => self.save_crop(),
            (title::FILE, row::SAVE_AS) => self.saveas_dialog(),
            (title::FILE, row::EDIT_PICTURE) => {
                return self.spawn_on_current(reprisefs::program::paint_argv);
            }
            (title::FILE, row::SHOW_IN_FOLDER) => {
                return self.spawn_on_current(reprisefs::apps::open_location_argv);
            }
            (title::FILE, row::BACKGROUND) => return self.set_background(ctx),
            (title::FILE, row::PAGE_SETUP) => self.open_page_setup(),
            (title::FILE, row::PREVIEW) => self.open_preview(ctx),
            (title::FILE, row::PRINT) => self.open_print(ctx),
            (title::FILE, row::PROPERTIES) => {
                return self.spawn_on_current(reprisefs::apps::properties_argv);
            }
            (title::FILE, r) if r == self.menu_files.exit_row() => {
                return self.leave(save::Leave::Quit);
            }
            (title::VIEW, row::PREVIOUS) => return self.go(Step::Previous),
            (title::VIEW, row::NEXT) => return self.go(Step::Next),
            (title::VIEW, row::FIRST) => return self.go(Step::First),
            (title::VIEW, row::LAST) => return self.go(Step::Last),
            (title::VIEW, row::ZOOM_IN) => self.zoom_step(true, None, ctx),
            (title::VIEW, row::ZOOM_OUT) => self.zoom_step(false, None, ctx),
            (title::VIEW, row::FIT) => self.view.fit(),
            (title::VIEW, row::ACTUAL) => {
                let lay = self.view_layout(ctx);
                self.view.zoom_to(1.0, None, &lay);
            }
            (title::VIEW, row::FULL_SCREEN) => return self.full_screen(!self.full),
            (title::VIEW, row::SLIDESHOW) => return self.slideshow(true),
            (title::VIEW, row::STATUS_BAR) => self.keep(|k| k.status_bar = !k.status_bar),
            (title::IMAGE, row::ROTATE_CW) => return self.turn(Orient::CW),
            (title::IMAGE, row::ROTATE_CCW) => return self.turn(Orient::CCW),
            (title::IMAGE, row::FLIP_H) => return self.turn(Orient::FLIP_H),
            (title::IMAGE, row::FLIP_V) => return self.turn(Orient::FLIP_V),
            (title::IMAGE, row::RESIZE) => self.resize_dialog(),
            (title::IMAGE, row::CROP) => return self.start_crop(ctx),
            (title::HELP, row::ABOUT) => {
                let icon = repriseapp::program_icon("image-x-generic");
                self.about.open(tr!("title-about"), &tr!("name"), icon);
            }
            _ => {}
        }
        Reply::redraw()
    }

    fn spawn_on_current(&self, argv: fn(&Path) -> Vec<OsString>) -> Reply {
        let Some(path) = self.given() else {
            return Reply::none();
        };
        Reply { spawn: vec![argv(path)], ..Reply::none() }
    }

    pub(crate) fn context_rows(&self) -> Vec<(MenuItem, Option<(usize, usize)>)> {
        let rows = [
            Some((title::FILE, row::EDIT_PICTURE)),
            Some((title::FILE, row::SHOW_IN_FOLDER)),
            None,
            Some((title::IMAGE, row::FLIP_H)),
            Some((title::IMAGE, row::FLIP_V)),
            None,
            Some((title::IMAGE, row::RESIZE)),
            Some((title::IMAGE, row::CROP)),
            None,
            Some((title::EDIT, row::COPY)),
            Some((title::EDIT, row::DELETE)),
            None,
            Some((title::FILE, row::BACKGROUND)),
            None,
            Some((title::FILE, row::PROPERTIES)),
        ];
        rows.into_iter()
            .map(|at| match at {
                Some((t, r)) => self.bar.row(t, r),
                None => (MenuItem::Separator, None),
            })
            .collect()
    }

    pub(crate) fn sync_menus(&mut self) {
        // The rows of an open menu name these by their number.
        if self.context.is_none() {
            self.menu_files.show(&mut self.bar.menus[title::FILE], self.recent.files());
        }
        let status_bar = self.slides.kept.status_bar;
        self.bar.menus[title::VIEW][row::STATUS_BAR].set_checked(status_bar);
        let file = self.folder.current().is_some();
        let given = self.file().is_some();
        let shown = self.picture.is_some();
        let many = self.folder.pictures.len() > 1;
        // A picture out of a compressed folder is a copy; deleting it, or typing a title into it,
        // would leave the zip as is.
        let own = given && self.walk.is_none();
        let deletes = own && self.delete.is_empty();
        // The view only turns, so a flip greys where the file stays as it is.
        let flips = self.rewrite() == Some(save::Rewrite::Exif);
        // The frame is on the picture as it faces and sits in the window.
        let framed = self.crop.is_some();
        let background = self.folder.current().is_some_and(reprisefs::pictures::is_picture);
        let live = [
            (title::FILE, row::SAVE_AS, file && shown),
            (title::FILE, row::EDIT_PICTURE, file && shown),
            (title::FILE, row::SHOW_IN_FOLDER, given),
            (title::FILE, row::BACKGROUND, shown && background),
            (title::FILE, row::PREVIEW, shown),
            (title::FILE, row::PRINT, shown),
            (title::FILE, row::PROPERTIES, own),
            (title::EDIT, row::COPY, given),
            (title::EDIT, row::DELETE, deletes),
            (title::VIEW, row::PREVIOUS, many),
            (title::VIEW, row::NEXT, many),
            (title::VIEW, row::FIRST, many),
            (title::VIEW, row::LAST, many),
            (title::VIEW, row::ZOOM_IN, shown),
            (title::VIEW, row::ZOOM_OUT, shown),
            (title::VIEW, row::FIT, shown),
            (title::VIEW, row::ACTUAL, shown),
            (title::VIEW, row::FULL_SCREEN, !framed),
            (title::VIEW, row::SLIDESHOW, file && !framed),
            (title::IMAGE, row::ROTATE_CW, shown && !framed),
            (title::IMAGE, row::ROTATE_CCW, shown && !framed),
            (title::IMAGE, row::FLIP_H, flips && !framed),
            (title::IMAGE, row::FLIP_V, flips && !framed),
            (title::IMAGE, row::RESIZE, file && shown && !framed),
            (title::IMAGE, row::CROP, file && shown && !framed),
        ];
        for (t, r, on) in live {
            if let MenuItem::Entry { enabled, .. } = &mut self.bar.menus[t][r] {
                *enabled = on;
            }
        }
        let other_type = (shown && !background).then(|| tr!("menu-set-background-other-type"));
        let stays = match self.rewrite() {
            Some(save::Rewrite::ScreenOnly(why)) => Some(tr!("turned-on-screen", why = why.key())),
            _ => None,
        };
        let details = [
            (title::FILE, row::BACKGROUND, other_type),
            (title::IMAGE, row::FLIP_H, stays.clone()),
            (title::IMAGE, row::FLIP_V, stays),
        ];
        for (t, r, why) in details {
            if let MenuItem::Entry { detail, .. } = &mut self.bar.menus[t][r] {
                *detail = why;
            }
        }
        self.sync_toolbar();
        self.sync_commands();
    }
}
