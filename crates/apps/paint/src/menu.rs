//! The menu bar's rows, what each does, and the keys that reach them without the menu.

use super::*;
use crate::dialogs::{Fx, Kind};
use crate::mapping::Zoom;
use repriseapp::picture::Effect;
use reprisefs::stillfile::{PngLevel, Still};
use reprisekit::controls::accel::{self, Accel};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::multiedit::MultiKey;
use reprisekit::textedit::EditKey;
use reprisekit::textedit::keysym::{KP_0, KP_1, KP_ADD, KP_SUBTRACT};

const PLUS: u32 = 0x2b;
const EQUAL: u32 = 0x3d;
const MINUS: u32 = 0x2d;
const ZERO: u32 = 0x30;
const ONE: u32 = 0x31;

fn mi(label: &str, shortcut: Option<&str>) -> MenuItem {
    MenuItem::item(label).shortcut(shortcut.map(str::to_string))
}

/// The rows with a Ctrl key, which also gives their shortcut text.
const KEYS: &[(Accel, (usize, usize))] = &[
    (Accel::ctrl(0x6e), (title::FILE, row::NEW)),
    (Accel::ctrl(0x6f), (title::FILE, row::OPEN)),
    (Accel::ctrl(0x73), (title::FILE, row::SAVE)),
    (Accel::ctrl_shift(0x73), (title::FILE, row::SAVE_AS)),
    (Accel::ctrl(0x70), (title::FILE, row::PRINT)),
    (Accel::ctrl(0x7a), (title::EDIT, row::UNDO)),
    (Accel::ctrl(0x79), (title::EDIT, row::REDO)),
    (Accel::ctrl_shift(0x7a), (title::EDIT, row::REDO)),
    (Accel::ctrl(0x78), (title::EDIT, row::CUT)),
    (Accel::ctrl(0x63), (title::EDIT, row::COPY)),
    (Accel::ctrl(0x76), (title::EDIT, row::PASTE)),
    (Accel::ctrl(0x61), (title::EDIT, row::SELECT_ALL)),
    // Shift is free on the edit keys, as in the text box.
    (Accel::ctrl_shift(0x78), (title::EDIT, row::CUT)),
    (Accel::ctrl_shift(0x63), (title::EDIT, row::COPY)),
    (Accel::ctrl_shift(0x76), (title::EDIT, row::PASTE)),
    (Accel::ctrl_shift(0x61), (title::EDIT, row::SELECT_ALL)),
    (Accel::ctrl(0x67), (title::VIEW, row::GRID)),
    (Accel::ctrl(0x72), (title::IMAGE, row::FLIP)),
    (Accel::ctrl(0x77), (title::IMAGE, row::STRETCH)),
    (Accel::ctrl(0x69), (title::IMAGE, row::INVERT)),
    (Accel::ctrl(0x65), (title::IMAGE, row::ATTRIBUTES)),
    (Accel::ctrl_shift(0x6e), (title::IMAGE, row::CLEAR_IMAGE)),
];

pub(crate) mod title {
    pub const FILE: usize = 0;
    pub const EDIT: usize = 1;
    pub const VIEW: usize = 2;
    pub const IMAGE: usize = 3;
    pub const COLORS: usize = 4;
    pub const HELP: usize = 5;
}

pub(crate) mod row {
    pub const NEW: usize = 0;
    pub const OPEN: usize = 1;
    pub const SAVE: usize = 2;
    pub const SAVE_AS: usize = 3;
    pub const SCAN: usize = 5;
    pub const BACKGROUND: usize = 7;
    pub const PAGE_SETUP: usize = 9;
    pub const PREVIEW: usize = 10;
    pub const PRINT: usize = 11;
    /// The first recent file's row, and Exit's while there are none ([`MenuFiles`]).
    pub const RECENT: usize = 13;

    pub const UNDO: usize = 0;
    pub const REDO: usize = 1;
    pub const CUT: usize = 3;
    pub const COPY: usize = 4;
    pub const PASTE: usize = 5;
    pub const CLEAR_SELECTION: usize = 6;
    pub const SELECT_ALL: usize = 7;
    pub const COPY_TO: usize = 9;
    pub const PASTE_FROM: usize = 10;

    pub const ZOOM_IN: usize = 0;
    pub const ZOOM_OUT: usize = 1;
    pub const ACTUAL_SIZE: usize = 2;
    pub const FIT: usize = 3;
    pub const GRID: usize = 5;
    pub const TEXT_TOOLBAR: usize = 6;
    pub const STATUS_BAR: usize = 7;

    pub const FLIP: usize = 0;
    pub const STRETCH: usize = 1;
    pub const INVERT: usize = 2;
    pub const ATTRIBUTES: usize = 3;
    pub const CLEAR_IMAGE: usize = 4;
    pub const CROP: usize = 5;
    pub const GRAYSCALE: usize = 7;
    pub const SEPIA: usize = 8;
    pub const BRIGHTNESS: usize = 9;
    pub const BLUR: usize = 10;
    pub const SHARPEN: usize = 11;
    pub const HUE: usize = 12;

    pub const EDIT_COLORS: usize = 0;

    pub const ABOUT: usize = 0;
}

pub(crate) fn menus() -> Vec<(String, Vec<MenuItem>)> {
    vec![
        (
            tr!("menu-file"),
            vec![
                accel::item(&tr!("menu-new"), KEYS, (title::FILE, row::NEW)),
                accel::item(&tr!("menu-open"), KEYS, (title::FILE, row::OPEN)),
                accel::item(&tr!("menu-save"), KEYS, (title::FILE, row::SAVE)),
                accel::item(&tr!("menu-save-as"), KEYS, (title::FILE, row::SAVE_AS)),
                MenuItem::Separator,
                mi(&tr!("menu-scan"), None),
                MenuItem::Separator,
                mi(&tr!("menu-background"), None),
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
                accel::item(&tr!("menu-undo"), KEYS, (title::EDIT, row::UNDO)),
                accel::item(&tr!("menu-redo"), KEYS, (title::EDIT, row::REDO)),
                MenuItem::Separator,
                accel::item(&tr!("menu-cut"), KEYS, (title::EDIT, row::CUT)),
                accel::item(&tr!("menu-copy"), KEYS, (title::EDIT, row::COPY)),
                accel::item(&tr!("menu-paste"), KEYS, (title::EDIT, row::PASTE)),
                mi(&tr!("menu-clear-selection"), Some("Del")),
                accel::item(&tr!("menu-select-all"), KEYS, (title::EDIT, row::SELECT_ALL)),
                MenuItem::Separator,
                mi(&tr!("menu-copy-to"), None),
                mi(&tr!("menu-paste-from"), None),
            ],
        ),
        (
            tr!("menu-view"),
            vec![
                mi(&tr!("menu-zoom-in"), Some("Ctrl++")),
                mi(&tr!("menu-zoom-out"), Some("Ctrl+-")),
                mi(&tr!("menu-actual-size"), Some("Ctrl+0")),
                mi(&tr!("menu-fit"), Some("Ctrl+1")),
                MenuItem::Separator,
                accel::item(&tr!("menu-grid"), KEYS, (title::VIEW, row::GRID)),
                mi(&tr!("menu-text-toolbar"), None),
                mi(&tr!("menu-status-bar"), None),
            ],
        ),
        (
            tr!("menu-image"),
            vec![
                accel::item(&tr!("menu-flip-rotate"), KEYS, (title::IMAGE, row::FLIP)),
                accel::item(&tr!("menu-stretch"), KEYS, (title::IMAGE, row::STRETCH)),
                accel::item(&tr!("menu-invert"), KEYS, (title::IMAGE, row::INVERT)),
                accel::item(&tr!("menu-attributes"), KEYS, (title::IMAGE, row::ATTRIBUTES)),
                accel::item(&tr!("menu-clear-image"), KEYS, (title::IMAGE, row::CLEAR_IMAGE)),
                mi(&tr!("menu-crop"), None),
                MenuItem::Separator,
                mi(&tr!("menu-grayscale"), None),
                mi(&tr!("menu-sepia"), None),
                mi(&tr!("menu-brightness"), None),
                mi(&tr!("menu-blur"), None),
                mi(&tr!("menu-sharpen"), None),
                mi(&tr!("menu-hue"), None),
            ],
        ),
        (tr!("menu-colors"), vec![mi(&tr!("menu-edit-colors"), None)]),
        (tr!("menu-help"), vec![mi(&tr!("menu-about"), None)]),
    ]
}

impl Paint {
    /// A greyed row refuses its key too.
    pub(crate) fn command(&mut self, title: usize, row: usize, ctx: &Ctx) -> Reply {
        if !matches!(self.bar.menus[title][row], MenuItem::Entry { enabled: true, .. }) {
            return Reply::none();
        }
        if title == title::FILE
            && let Some(path) = self.menu_files.file_at(row)
        {
            let path = path.to_path_buf();
            return self.confirm(Then::Pick(path));
        }
        let mut reply = Reply::redraw_all();
        match (title, row) {
            (title::FILE, row::NEW) => return self.confirm(Then::New),
            (title::FILE, row::OPEN) => return self.confirm(Then::Open),
            (title::FILE, row::SAVE) => return self.save(),
            (title::FILE, row::SAVE_AS) => {
                self.saveas_dialog();
            }
            (title::FILE, row::SCAN) => return self.confirm(Then::Scan),
            (title::FILE, row::BACKGROUND) => return self.set_background(),
            (title::FILE, row::PAGE_SETUP) => self.printing.page_setup(),
            (title::FILE, row::PREVIEW) => self.open_preview(ctx),
            (title::FILE, row::PRINT) => self.open_print(ctx),
            (title::FILE, r) if r == self.menu_files.exit_row() => return self.confirm(Then::Quit),
            (title::EDIT, row::UNDO) => {
                self.commit_text();
                self.doc.undo();
                self.hold_scroll(ctx);
            }
            (title::EDIT, row::REDO) => {
                self.commit_text();
                self.doc.redo();
                self.hold_scroll(ctx);
            }
            (title::EDIT, r @ (row::CUT | row::COPY)) if self.doc.text_box.is_some() => {
                let key = if r == row::CUT { EditKey::Cut } else { EditKey::Copy };
                return reply.and(self.text_edit(MultiKey::Edit(key), ctx));
            }
            (title::EDIT, row::PASTE) if self.pastes_text() => {
                return reply.and(self.text_edit(MultiKey::Edit(EditKey::Paste), ctx));
            }
            (title::EDIT, row::CUT) => {
                reply.copy_image = self.selection_png();
                self.doc.delete_selection();
            }
            (title::EDIT, row::COPY) => reply.copy_image = self.selection_png(),
            (title::EDIT, row::PASTE) if Self::pastes_a_file() => reply.paste_files = true,
            (title::EDIT, row::PASTE) => reply.paste_image = true,
            (title::EDIT, row::CLEAR_SELECTION) => self.doc.delete_selection(),
            (title::EDIT, row::SELECT_ALL) => {
                self.commit_text();
                self.pick_tool(Tool::Select);
                self.doc.select_all();
            }
            (title::EDIT, row::COPY_TO) => self.copy_to_dialog(),
            (title::EDIT, row::PASTE_FROM) => self.paste_from_dialog(),
            (title::VIEW, row::ZOOM_IN) => self.zoom_in(ctx),
            (title::VIEW, row::ZOOM_OUT) => self.zoom_out(ctx),
            (title::VIEW, row::ACTUAL_SIZE) => self.zoom_to(view::ACTUAL, None, ctx),
            (title::VIEW, row::FIT) => self.zoom_to_fit(ctx),
            (title::VIEW, row::GRID) => self.keep(|k| k.grid = !k.grid),
            (title::VIEW, row::TEXT_TOOLBAR) => {
                self.fonts_closed = self.fonts.is_some();
                if self.fonts_closed {
                    self.fonts = None;
                } else {
                    self.open_fonts();
                }
            }
            (title::VIEW, row::STATUS_BAR) => {
                self.keep(|k| k.status_bar = !k.status_bar);
                self.hold_scroll(ctx);
            }
            (title::IMAGE, row::FLIP) => self.open_dialog(dialogs::Kind::Flip),
            (title::IMAGE, row::STRETCH) => self.open_dialog(dialogs::Kind::Stretch),
            (title::IMAGE, row::ATTRIBUTES) => self.open_dialog(dialogs::Kind::Attributes),
            (title::IMAGE, row::INVERT) => self.picture_effect(Effect::Invert),
            (title::IMAGE, row::GRAYSCALE) => self.picture_effect(Effect::Grayscale),
            (title::IMAGE, row::SEPIA) => self.picture_effect(Effect::Sepia),
            (title::IMAGE, row::BRIGHTNESS) => self.open_dialog(Kind::Effect(Fx::Brightness)),
            (title::IMAGE, row::BLUR) => self.open_dialog(Kind::Effect(Fx::Blur)),
            (title::IMAGE, row::SHARPEN) => self.open_dialog(Kind::Effect(Fx::Sharpen)),
            (title::IMAGE, row::HUE) => self.open_dialog(Kind::Effect(Fx::Hue)),
            (title::IMAGE, row::CLEAR_IMAGE) => {
                self.commit_text();
                let img = Bitmap::new(self.doc.img.w, self.doc.img.h, self.doc.secondary);
                self.doc.replace(img);
            }
            (title::IMAGE, row::CROP) => {
                self.doc.crop();
                self.hold_scroll(ctx);
            }
            (title::COLORS, row::EDIT_COLORS) => {
                self.commit_text();
                self.open_colors(false, None);
            }
            (title::HELP, row::ABOUT) => {
                let title = tr!("menu-about").replace('&', "");
                (self.about).open(title, &tr!("name"), repriseapp::program_icon("reprise-paint"))
            }
            _ => {}
        }
        reply
    }

    pub(crate) fn sync_menus(&mut self) {
        self.menu_files.show(&mut self.bar.menus[title::FILE], self.recent.files());
        let selected = self.doc.sel.is_some();
        let pending = self.doc.text_box.is_some() || self.doc.pending();
        let picked = self.doc.text_box.is_some() && self.text.edit.has_selection();
        let pastes = self.pastes_text() || Self::pastes_a_file() || repriseapp::clipboard().image;
        let live = [
            (title::EDIT, row::UNDO, self.doc.hist.can_undo() || pending || self.floating()),
            (title::EDIT, row::REDO, self.doc.hist.can_redo()),
            (title::EDIT, row::CUT, selected || picked),
            (title::EDIT, row::COPY, selected || picked),
            (title::EDIT, row::PASTE, pastes),
            (title::EDIT, row::CLEAR_SELECTION, selected),
            (title::EDIT, row::COPY_TO, selected),
            (title::IMAGE, row::CROP, selected),
            (title::VIEW, row::ZOOM_IN, Some(&self.zoom) < view::ZOOMS.last()),
            (title::VIEW, row::ZOOM_OUT, Some(&self.zoom) > view::ZOOMS.first()),
            (title::VIEW, row::TEXT_TOOLBAR, self.tool == Tool::Text),
        ];
        for (t, r, on) in live {
            if let MenuItem::Entry { enabled, .. } = &mut self.bar.menus[t][r] {
                *enabled = on;
            }
        }
        let ticks = [
            (title::VIEW, row::GRID, self.kept.grid),
            (title::VIEW, row::TEXT_TOOLBAR, self.fonts.is_some()),
            (title::VIEW, row::STATUS_BAR, self.kept.status_bar),
        ];
        for (t, r, on) in ticks {
            self.bar.menus[t][r].set_checked(on);
        }
    }

    fn picture_effect(&mut self, e: Effect) {
        self.commit_text();
        self.keep_effect(e);
    }

    fn floating(&self) -> bool {
        self.doc.sel.as_ref().is_some_and(|s| s.float.is_some())
    }

    fn pastes_text(&self) -> bool {
        self.doc.text_box.is_some() && repriseapp::clipboard().text
    }

    /// The clipboard holds files and no picture.
    fn pastes_a_file() -> bool {
        repriseapp::clipboard().files && !repriseapp::clipboard().image
    }

    pub(crate) fn accel(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let (t, r) = if let Some(at) = accel::find(KEYS, k.mods.into(), k.sym) {
            at
        } else if k.mods.ctrl {
            // Plus is Shift+= on most layouts, so Shift is free here.
            match k.sym {
                PLUS | EQUAL | KP_ADD => (title::VIEW, row::ZOOM_IN),
                MINUS | KP_SUBTRACT => (title::VIEW, row::ZOOM_OUT),
                ZERO | KP_0 => (title::VIEW, row::ACTUAL_SIZE),
                ONE | KP_1 => (title::VIEW, row::FIT),
                _ => return None,
            }
        } else {
            if !k.is_delete() {
                return None;
            }
            (title::EDIT, row::CLEAR_SELECTION)
        };
        Some(self.command(t, r, ctx))
    }

    fn selection_png(&self) -> Option<std::sync::Arc<[u8]>> {
        let pic = self.doc.selected()?;
        match file::encode(&pic, &Still::Png(PngLevel::Fast), None) {
            Ok(png) => Some(png.bytes.into()),
            Err(e) => {
                log::warn!("copy: {e}");
                None
            }
        }
    }

    pub(crate) fn zoom_in(&mut self, ctx: &Ctx) {
        if let Some(z) = self.closer() {
            self.zoom_to(z, None, ctx);
        }
    }

    pub(crate) fn zoom_out(&mut self, ctx: &Ctx) {
        if let Some(z) = self.further() {
            self.zoom_to(z, None, ctx);
        }
    }

    fn closer(&self) -> Option<Zoom> {
        view::ZOOMS.into_iter().find(|z| *z > self.zoom)
    }

    fn further(&self) -> Option<Zoom> {
        view::ZOOMS.into_iter().rfind(|z| *z < self.zoom)
    }

    /// A step a notch, with the picture point under (`x`, `y`) held there.
    pub(crate) fn zoom_wheel(&mut self, (x, y): (i32, i32), rows: i32, ctx: &Ctx) {
        let notches = self.zoom_rows.notches(rows);
        for _ in 0..notches.abs() {
            let Some(z) = (if notches < 0 { self.closer() } else { self.further() }) else {
                return;
            };
            let l = self.lay(ctx);
            let at = self.to_picture(&l, x, y);
            self.zoom_around(z, at, Some((x - l.view.x, y - l.view.y)), ctx);
        }
    }

    /// The largest zoom up to 100% without scrollbars.
    pub(crate) fn zoom_to_fit(&mut self, ctx: &Ctx) {
        for q in 1..=view::MOST_OVER {
            self.zoom = Zoom::over(q);
            let l = self.lay(ctx);
            if l.frame.bars() == (false, false) {
                break;
            }
        }
        self.hold_scroll(ctx);
    }

    /// Shows picture point `at`, else the one there, in the view's middle.
    pub(crate) fn zoom_to(&mut self, z: Zoom, at: Option<(i32, i32)>, ctx: &Ctx) {
        let l = self.lay(ctx);
        let mid = (l.view.x + l.view.width / 2, l.view.y + l.view.height / 2);
        let at = at.unwrap_or_else(|| self.to_picture(&l, mid.0, mid.1));
        self.zoom_around(z, at, None, ctx);
    }

    /// Shows picture point `at` `from` px from the view's corner, else in its middle.
    fn zoom_around(&mut self, z: Zoom, at: (i32, i32), from: Option<(i32, i32)>, ctx: &Ctx) {
        self.zoom = z;
        let l = self.lay(ctx);
        let from = from.unwrap_or((l.view.width / 2, l.view.height / 2));
        let unit = l.map.unit();
        let on = |v: i32| (f64::from(v) * unit).round() as i32;
        self.scroll.across.top = view::MARGIN + on(at.0) - from.0;
        self.scroll.down.top = view::MARGIN + on(at.1) - from.1;
        self.hold_scroll(ctx);
    }
}

use repriseapp::KeyInput;
