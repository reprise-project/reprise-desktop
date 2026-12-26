//! The menu bar's rows, what each does, and the edit box's context menu.

use super::*;
use reprisekit::controls::accel::{self, Accel};

fn mi(label: &str, shortcut: Option<&str>) -> MenuItem {
    MenuItem::item(label).shortcut(shortcut.map(str::to_string))
}

/// The Ctrl keys that run a row without the menu, and those rows' shortcut text.
const KEYS: &[(Accel, (usize, usize))] = &[
    (Accel::ctrl(0x6e), (title::FILE, row::NEW)),
    (Accel::ctrl(0x6f), (title::FILE, row::OPEN)),
    (Accel::ctrl(0x73), (title::FILE, row::SAVE)),
    (Accel::ctrl_shift(0x73), (title::FILE, row::SAVE_AS)),
    (Accel::ctrl(0x70), (title::FILE, row::PRINT)),
    (Accel::ctrl(0x66), (title::EDIT, row::FIND)),
    (Accel::ctrl(0x68), (title::EDIT, row::REPLACE)),
    (Accel::ctrl(0x67), (title::EDIT, row::GOTO)),
];

pub(crate) mod title {
    pub const FILE: usize = 0;
    pub const EDIT: usize = 1;
    pub const FORMAT: usize = 2;
    pub const VIEW: usize = 3;
    pub const HELP: usize = 4;
}

pub(crate) mod row {
    pub const NEW: usize = 0;
    pub const OPEN: usize = 1;
    pub const SAVE: usize = 2;
    pub const SAVE_AS: usize = 3;
    pub const PAGE_SETUP: usize = 5;
    pub const PREVIEW: usize = 6;
    pub const PRINT: usize = 7;
    /// The first recent file's row, and Exit's while there are none ([`MenuFiles`]).
    pub const RECENT: usize = 9;
    pub const UNDO: usize = 0;
    pub const REDO: usize = 1;
    pub const CUT: usize = 3;
    pub const COPY: usize = 4;
    pub const PASTE: usize = 5;
    pub const DELETE: usize = 6;
    pub const FIND: usize = 8;
    pub const FIND_NEXT: usize = 9;
    pub const FIND_PREVIOUS: usize = 10;
    pub const REPLACE: usize = 11;
    pub const GOTO: usize = 12;
    pub const SELECT_ALL: usize = 14;
    pub const TIME_DATE: usize = 15;
    pub const WORD_WRAP: usize = 0;
    pub const FONT: usize = 1;
    pub const READ_AGAIN: usize = 2;
    pub const ZOOM: usize = 0;
    pub const STATUS_BAR: usize = 1;
    pub const ABOUT: usize = repriseapp::about::HELP_ABOUT;
}

pub(crate) mod zoom {
    pub const IN: usize = 0;
    pub const OUT: usize = 1;
    pub const RESET: usize = 2;
}

/// Percent.
pub(crate) const ZOOM_STEP: u32 = 10;
pub(crate) const ZOOM_MIN: u32 = 10;
pub(crate) const ZOOM_MAX: u32 = 500;

pub(crate) fn menus() -> Vec<(String, MenuTree)> {
    let mut view = MenuTree::new();
    view.push_sub(
        mi(&tr!("menu-zoom"), None),
        MenuTree::flat(vec![
            mi(&tr!("menu-zoom-in"), Some("Ctrl+Plus")),
            mi(&tr!("menu-zoom-out"), Some("Ctrl+Minus")),
            mi(&tr!("menu-zoom-reset"), Some("Ctrl+0")),
        ]),
    );
    view.push(mi(&tr!("menu-status-bar"), None));
    let mut format =
        MenuTree::flat(vec![mi(&tr!("menu-word-wrap"), None), mi(&tr!("menu-font"), None)]);
    format.push_sub(mi(&tr!("menu-read-again"), None), MenuTree::flat(encoding_rows().collect()));
    let flat = |title: String, items: Vec<MenuItem>| (title, MenuTree::flat(items));
    let (help, help_rows) = repriseapp::about::help_menu(&tr!("menu-about"));
    vec![
        flat(
            tr!("menu-file"),
            vec![
                accel::item(&tr!("menu-new"), KEYS, (title::FILE, row::NEW)),
                accel::item(&tr!("menu-open"), KEYS, (title::FILE, row::OPEN)),
                accel::item(&tr!("menu-save"), KEYS, (title::FILE, row::SAVE)),
                accel::item(&tr!("menu-save-as"), KEYS, (title::FILE, row::SAVE_AS)),
                MenuItem::Separator,
                mi(&tr!("menu-page-setup"), None),
                mi(&tr!("menu-print-preview"), None),
                accel::item(&tr!("menu-print"), KEYS, (title::FILE, row::PRINT)),
                MenuItem::Separator,
                mi(&tr!("menu-exit"), None),
            ],
        ),
        flat(
            tr!("menu-edit"),
            vec![
                mi(&tr!("menu-undo"), Some("Ctrl+Z")),
                mi(&tr!("menu-redo"), Some("Ctrl+Y")),
                MenuItem::Separator,
                mi(&tr!("menu-cut"), Some("Ctrl+X")),
                mi(&tr!("menu-copy"), Some("Ctrl+C")),
                mi(&tr!("menu-paste"), Some("Ctrl+V")),
                mi(&tr!("menu-delete"), Some("Del")),
                MenuItem::Separator,
                accel::item(&tr!("menu-find"), KEYS, (title::EDIT, row::FIND)),
                mi(&tr!("menu-find-next"), Some("F3")),
                mi(&tr!("menu-find-previous"), Some("Shift+F3")),
                accel::item(&tr!("menu-replace"), KEYS, (title::EDIT, row::REPLACE)),
                accel::item(&tr!("menu-go-to"), KEYS, (title::EDIT, row::GOTO)),
                MenuItem::Separator,
                mi(&tr!("menu-select-all"), Some("Ctrl+A")),
                mi(&tr!("menu-time-date"), Some("F5")),
            ],
        ),
        (tr!("menu-format"), format),
        (tr!("menu-view"), view),
        flat(help, help_rows),
    ]
}

/// `radio`: one of them is marked.
fn encoding_rows() -> impl Iterator<Item = MenuItem> {
    (READ_AS.iter()).map(|&(key, _)| MenuItem::entry(shown_encoding(key)).radio(true))
}

fn mark_encoding(rows: &mut [MenuItem], encoding: Encoding) {
    for (row, (_, e)) in rows.iter_mut().zip(READ_AS) {
        row.set_checked(e == encoding);
    }
}

impl Notepad {
    /// An accelerator reaches here without the menu, so a greyed row refuses it too.
    pub(crate) fn command(&mut self, title: usize, row: usize, ctx: &Ctx) -> Reply {
        if !matches!(self.bar.menus[title][row], MenuItem::Entry { enabled: true, .. }) {
            return Reply::none();
        }
        if title == title::FILE
            && let Some(path) = self.menu_files.file_at(row)
        {
            let path = path.to_path_buf();
            return self.confirm_then(PendingAction::OpenRecent(path));
        }
        let mut reply = Reply::redraw();
        match (title, row) {
            (title::FILE, row::NEW) => return self.confirm_then(PendingAction::New),
            (title::FILE, row::OPEN) => return self.confirm_then(PendingAction::Open),
            // `save` also returns false for a failed write, whose error box Save As must not cover.
            (title::FILE, row::SAVE) => {
                if self.path.is_none() {
                    self.saveas_dialog();
                } else {
                    self.save();
                }
            }
            (title::FILE, row::SAVE_AS) => self.saveas_dialog(),
            (title::FILE, row::PAGE_SETUP) => self.printing.page_setup(),
            (title::FILE, row::PREVIEW) => self.open_preview(ctx),
            (title::FILE, row::PRINT) => self.open_print(ctx),
            (title::FILE, r) if r == self.menu_files.exit_row() => {
                return self.confirm_then(PendingAction::Quit);
            }
            (title::EDIT, row::UNDO) => {
                self.edit_key(MultiKey::Edit(EditKey::Undo), ctx);
            }
            (title::EDIT, row::REDO) => {
                self.edit_key(MultiKey::Edit(EditKey::Redo), ctx);
            }
            (title::EDIT, row::CUT) => {
                reply.copy = Some(self.edit.selected_text());
                self.edit_key(MultiKey::Edit(EditKey::Cut), ctx);
            }
            (title::EDIT, row::COPY) => reply.copy = Some(self.edit.selected_text()),
            (title::EDIT, row::PASTE) => reply.paste = true,
            (title::EDIT, row::DELETE) => {
                self.edit_key(MultiKey::Edit(EditKey::Delete { word: false }), ctx);
            }
            (title::EDIT, row::FIND) => reply.raise = self.open_finder(FIND),
            (title::EDIT, row::REPLACE) => reply.raise = self.open_finder(REPLACE_WIN),
            (title::EDIT, row::FIND_NEXT | row::FIND_PREVIOUS) => {
                if self.last_query.is_none() {
                    reply.raise = self.open_finder(FIND);
                } else if self.find_next(row == row::FIND_PREVIOUS) {
                    self.scroll_to_caret(ctx);
                }
            }
            (title::EDIT, row::SELECT_ALL) => self.edit.select_all(),
            (title::EDIT, row::TIME_DATE) => self.insert_time_date(ctx),
            (title::EDIT, row::GOTO) => {
                let at = (self.file_line() + 1).to_string();
                self.goto = Some(goto_form(&at));
            }
            (title::FORMAT, row::WORD_WRAP) => {
                self.settings.word_wrap = !self.settings.word_wrap;
                self.sync_toggles();
                self.save_settings();
                self.scroll_to_caret(ctx);
            }
            (title::FORMAT, row::FONT) => self.open_font(),
            (title::VIEW, row::ZOOM) | (title::FORMAT, row::READ_AGAIN) => {}
            (title::VIEW, row::STATUS_BAR) => {
                self.settings.status_bar = !self.settings.status_bar;
                self.sync_toggles();
                self.save_settings();
            }
            (title::HELP, row::ABOUT) => (self.about).open(
                tr!("title-about"),
                &tr!("name"),
                repriseapp::program_icon("accessories-text-editor"),
            ),
            _ => {}
        }
        reply
    }

    pub(crate) fn take_settings(&mut self, s: Settings) {
        if let Some(page) = &s.page {
            self.printing.setup = page.clone();
        }
        self.saved_settings = Arc::new(Mutex::new(s.clone()));
        self.settings = s;
        self.mono = edit_font(&self.settings);
        self.sync_toggles();
    }

    pub(crate) fn sync_toggles(&mut self) {
        self.metrics.wrap = self.settings.word_wrap;
        let rows = [
            (title::FORMAT, row::WORD_WRAP, self.metrics.wrap),
            (title::VIEW, row::STATUS_BAR, self.settings.status_bar),
        ];
        for (t, r, on) in rows {
            self.bar.menus[t][r].set_checked(on);
        }
    }

    /// `path` is a row, or a row of a submenu.
    pub(crate) fn chosen(&mut self, title: usize, path: &[usize], ctx: &Ctx) -> Reply {
        match path {
            [row::ZOOM, z] if title == title::VIEW => self.zoom_by(*z, ctx),
            [row::READ_AGAIN, i] if title == title::FORMAT => self.read_again(*i),
            _ => self.command(title, path[0], ctx),
        }
    }

    pub(crate) fn zoom_by(&mut self, z: usize, ctx: &Ctx) -> Reply {
        self.zoom_step(z, ctx);
        self.scroll_to_caret(ctx);
        Reply::redraw()
    }

    /// A step a notch. The text stays where it was scrolled to.
    pub(crate) fn zoom_wheel(&mut self, rows: i32, ctx: &Ctx) -> Reply {
        let notches = self.zoom_rows.notches(rows);
        for _ in 0..notches.abs() {
            self.zoom_step(if notches < 0 { zoom::IN } else { zoom::OUT }, ctx);
        }
        self.hold_caret(ctx);
        Reply::redraw()
    }

    fn zoom_step(&mut self, z: usize, ctx: &Ctx) {
        self.zoom = match z {
            zoom::IN => (self.zoom + ZOOM_STEP).min(ZOOM_MAX),
            zoom::OUT => self.zoom.saturating_sub(ZOOM_STEP).max(ZOOM_MIN),
            _ => 100,
        };
        self.follow(ctx);
    }

    fn menu_ctx<'a>(&self, ctx: &'a Ctx) -> MenuCtx<'a> {
        MenuCtx { text: &ctx.text, theme: &ctx.theme, within: ctx.menu_within() }
    }

    /// `at` is its top-left.
    pub(crate) fn open_context(&mut self, at: (i32, i32), by_keyboard: bool, ctx: &Ctx) -> Reply {
        let live = editmenu::Live {
            undo: self.edit.can_undo(),
            redo: self.edit.can_redo(),
            selection: self.edit.has_selection(),
            paste: repriseapp::clipboard().text,
            secret: false,
            read_only: self.edit.is_read_only(),
        };
        self.context = Some(editmenu::Menu::open(live, at, &self.menu_ctx(ctx), by_keyboard));
        Reply::redraw()
    }

    /// Opens Read Again As off the status bar's panel `part`.
    pub(crate) fn open_encodings(&mut self, part: Rect, ctx: &Ctx) {
        let mut rows = vec![MenuItem::heading(tr!("read-again-heading"))];
        rows.extend(encoding_rows());
        mark_encoding(&mut rows[1..], self.format.encoding);
        self.context = Some(editmenu::Menu::of_rows(rows, part, &self.menu_ctx(ctx)));
    }

    /// `i` is a row of [`READ_AS`]; unsaved changes are asked about first.
    fn read_again(&mut self, i: usize) -> Reply {
        let (Some(path), Some(&(_, encoding))) = (self.path.clone(), READ_AS.get(i)) else {
            return Reply::redraw();
        };
        self.confirm_then(PendingAction::Pick(path, Some(encoding)))
    }

    /// Where Shift+F10 and the Menu key open the context menu.
    pub(crate) fn caret_point(&self, ctx: &Ctx) -> (i32, i32) {
        let el = self.edit_layout(ctx);
        multiedit::caret_point(self.mono.get(), &self.metrics, &self.edit, &el, self.view)
    }

    fn context_step(&mut self, step: editmenu::Step, ctx: &Ctx) -> Reply {
        let cmd = match step {
            editmenu::Step::Run(cmd) => cmd,
            editmenu::Step::Close => {
                self.context = None;
                return Reply::redraw();
            }
            editmenu::Step::Extra(i) => {
                self.context = None;
                // The heading is row 0.
                return self.read_again(i - 1);
            }
            editmenu::Step::Redraw => return Reply::redraw(),
            editmenu::Step::None => return Reply::none(),
        };
        self.context = None;
        let row = match cmd {
            editmenu::Command::Undo => row::UNDO,
            editmenu::Command::Redo => row::REDO,
            editmenu::Command::Cut => row::CUT,
            editmenu::Command::Copy => row::COPY,
            editmenu::Command::Paste => row::PASTE,
            editmenu::Command::Delete => row::DELETE,
            editmenu::Command::SelectAll => row::SELECT_ALL,
        };
        Reply { redraw: true, ..self.command(title::EDIT, row, ctx) }
    }

    /// A press anywhere picks a row or closes the menu.
    pub(crate) fn context_pointer(&mut self, p: PointerInput, ctx: &Ctx) -> Reply {
        let cx = self.menu_ctx(ctx);
        let Some(menu) = self.context.as_mut() else {
            return Reply::none();
        };
        match p {
            PointerInput::Press { x, y, .. } => {
                let step = menu.press(x, y, &cx);
                self.context_step(step, ctx)
            }
            PointerInput::Motion { x, y } if menu.motion(x, y, &cx) => Reply::redraw(),
            _ => Reply::none(),
        }
    }

    /// Keys the menu has no use for do nothing.
    pub(crate) fn context_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Reply {
        let cx = self.menu_ctx(ctx);
        let Some(menu) = self.context.as_mut() else {
            return Reply::none();
        };
        let step = menu.key(k.sym, k.utf8.as_deref(), &cx);
        self.context_step(step, ctx)
    }

    /// A file shown a page at a time takes no edits, no Save and no printing.
    pub(crate) fn sync_menus(&mut self) {
        self.menu_files.show(&mut self.bar.menus[title::FILE], self.recent.files());
        let has_text = self.paged.is_some() || self.edit.lines().iter().any(|l| !l.is_empty());
        let selected = self.edit.has_selection();
        let editable = self.paged.is_none();
        let live = [
            (title::FILE, row::SAVE, editable),
            (title::FILE, row::PREVIEW, editable),
            (title::FILE, row::PRINT, editable),
            (title::EDIT, row::UNDO, self.edit.can_undo()),
            (title::EDIT, row::REDO, self.edit.can_redo()),
            (title::EDIT, row::CUT, selected && editable),
            (title::EDIT, row::COPY, selected),
            (title::EDIT, row::PASTE, editable && repriseapp::clipboard().text),
            (title::EDIT, row::DELETE, selected && editable),
            (title::EDIT, row::FIND, has_text),
            (title::EDIT, row::FIND_NEXT, has_text),
            (title::EDIT, row::FIND_PREVIOUS, has_text),
            (title::EDIT, row::REPLACE, editable),
            (title::EDIT, row::TIME_DATE, editable),
            (title::FORMAT, row::READ_AGAIN, self.path.is_some()),
        ];
        for (t, r, on) in live {
            if let MenuItem::Entry { enabled, .. } = &mut self.bar.menus[t][r] {
                *enabled = on;
            }
        }
        if let Some(rows) = self.bar.menus[title::FORMAT].child_mut(row::READ_AGAIN) {
            mark_encoding(rows, self.format.encoding);
        }
    }

    /// repriseapp routes keys only to the focused window, so a modeless Find hands these back here.
    pub(crate) fn accel(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        if k.mods.ctrl {
            // Plus is Shift+= on most layouts, so = zooms in too.
            let z = match k.sym {
                0x2b | 0x3d | keysym::KP_ADD => Some(zoom::IN),
                0x2d | keysym::KP_SUBTRACT => Some(zoom::OUT),
                0x30 | keysym::KP_0 => Some(zoom::RESET),
                _ => None,
            };
            if let Some(z) = z {
                return Some(self.zoom_by(z, ctx));
            }
            if let Some((t, r)) = accel::find(KEYS, k.mods.into(), k.sym) {
                return Some(self.command(t, r, ctx));
            }
        }
        if k.sym == keysym::F3 {
            let r = if k.mods.shift { row::FIND_PREVIOUS } else { row::FIND_NEXT };
            return Some(self.command(title::EDIT, r, ctx));
        }
        if k.sym == keysym::F5 {
            return Some(self.command(title::EDIT, row::TIME_DATE, ctx));
        }
        None
    }
}
