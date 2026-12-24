//! The Shortcuts page's list and the Keyboard page's layouts, and their dialogs.

use crate::registry::Page;
use crate::{SettingsApp, layoutdlg, model, pages, shortcutdlg, take};
use repriseapp::keys::form_input;
use repriseapp::{Ctx, Event, Reply};
use reprisebus::locale::Keyboard;
use reprisekit::controls::listview;
use reprisekit::tr;

/// localed's keyboard; None when it names none or cannot be read.
pub(crate) fn read_localed() -> Option<Keyboard> {
    let read =
        reprisebus::system().and_then(|conn| reprisebus::wait(reprisebus::locale::keyboard(&conn)));
    read.unwrap_or_else(|e| {
        log::warn!("localed's keyboard: {e}");
        None
    })
}

impl SettingsApp {
    /// localed's keyboard was read: an empty Layouts list names it.
    pub(crate) fn take_localed(&mut self) -> bool {
        let Some(rx) = &self.localed_reading else {
            return false;
        };
        let read = match take(rx) {
            Ok(None) => return false,
            Ok(Some(read)) => read,
            Err(()) => None,
        };
        self.localed_reading = None;
        self.system_layout = pages::system_layout(None, read.as_ref());
        if self.want.layouts().is_empty() {
            self.layouts_changed(None);
        }
        true
    }

    pub(crate) fn fill_shortcuts(&mut self) {
        let held = self.desktop_keys();
        let names = &self.app_names;
        pages::fill_shortcuts(&mut self.shortcuts, &self.want, &held, &|app| {
            names.get(app).cloned().unwrap_or_else(|| app.to_string())
        });
        pages::show_keys(&mut self.sheet, &self.want.shortcuts);
    }

    /// The High Contrast and MouseKeys shortcuts while they are on, which the desktop takes
    /// before any bind, each under the text that names it.
    pub(crate) fn desktop_keys(&self) -> Vec<model::Shortcut> {
        let (high_contrast, mouse_keys) = self.desktop_keys_on();
        let high_contrast = high_contrast.then(|| {
            let what = tr!("keyboardhost-high-contrast", page = Page::TextKeys.label());
            model::Shortcut::new("Super+Alt+h", &what, "")
        });
        // Num Lock with Shift is Pointer_EnableKeys under the keypad:pointerkeys option.
        let mouse_keys = mouse_keys.then(|| {
            let what = tr!("keyboardhost-mouse-keys", page = Page::TextKeys.label());
            ["Alt+Shift+Num_Lock", "Alt+Shift+Pointer_EnableKeys"]
                .map(|keys| model::Shortcut::new(keys, &what, ""))
        });
        (high_contrast.into_iter())
            .chain(mouse_keys.into_iter().flatten())
            .collect()
    }

    /// Which of [`Self::desktop_keys`] are on: (High Contrast, MouseKeys).
    pub(crate) fn desktop_keys_on(&self) -> (bool, bool) {
        (self.want.high_contrast_shortcut, self.want.key_shortcuts)
    }

    /// Every key taken but `row`'s; a program's is under its list text so the conflict note names
    /// it, as are the [`Self::desktop_keys`].
    pub(crate) fn taken_keys(&self, row: Option<model::Row>) -> Vec<model::Shortcut> {
        let binds = (self.want.shortcuts.iter().enumerate())
            .filter(|(i, _)| row != Some(model::Row::Bind(*i)))
            .map(|(_, o)| o.clone());
        let name = |app: &str| {
            self.app_names
                .get(app)
                .cloned()
                .unwrap_or_else(|| app.to_string())
        };
        let programs = (self.want.programs.iter().enumerate())
            .filter(|(i, p)| row != Some(model::Row::Program(*i)) && !p.keys.is_empty())
            .map(|(_, p)| {
                model::Shortcut::new(&p.keys, &model::program_text(p, &name(&p.app)), "")
            });
        (binds.chain(programs).chain(self.desktop_keys())).collect()
    }

    pub(crate) fn open_shortcut(&mut self, row: Option<usize>) {
        let target = row.map(model::Row::Bind);
        let sc = row.and_then(|i| self.want.shortcuts.get(i));
        let others = self.taken_keys(target);
        self.shortcut = Some(shortcutdlg::ShortcutDialog::new(sc, others));
        self.shortcut_target = target;
    }

    pub(crate) fn edit_shortcut(&mut self) -> Reply {
        let Some(i) = self.shortcuts.selection.picked() else {
            return Reply::none();
        };
        match model::row(&self.want, i) {
            Some(model::Row::Bind(j)) => self.open_shortcut(Some(j)),
            Some(r @ model::Row::Program(j)) => {
                let others = self.taken_keys(Some(r));
                let keys = &self.want.programs[j].keys;
                self.shortcut = Some(shortcutdlg::ShortcutDialog::for_program(keys, others));
                self.shortcut_target = Some(r);
            }
            Some(model::Row::Denied(_)) | None => return Reply::none(),
        }
        Reply::redraw_all()
    }

    /// OK in the Shortcut dialog: `sc` replaces the row it was opened on or is added after the binds, and a "none" row on its chord goes. Returns its list row.
    pub(crate) fn accept_shortcut(&mut self, sc: model::Shortcut) -> usize {
        let target = self.shortcut_target.take();
        let freed = (self.want.shortcuts.iter().enumerate()).position(|(i, o)| {
            target != Some(model::Row::Bind(i))
                && o.action == repriseconf::keybind::NONE
                && repriseconf::keybind::same(&o.keys, &sc.keys)
        });
        let target = match (target, freed) {
            (Some(model::Row::Bind(i)), Some(j)) if i < self.want.shortcuts.len() => {
                self.want.shortcuts.remove(j);
                Some(model::Row::Bind(if j < i { i - 1 } else { i }))
            }
            (None, Some(j)) => Some(model::Row::Bind(j)),
            (target, _) => target,
        };
        let row = match target {
            Some(model::Row::Program(j)) if j < self.want.programs.len() => {
                self.want.programs[j].keys = sc.keys;
                self.want.shortcuts.len() + j
            }
            Some(model::Row::Bind(i)) if i < self.want.shortcuts.len() => {
                model::replace(&mut self.want, i, sc);
                i
            }
            _ => {
                self.want.shortcuts.push(sc);
                self.want.shortcuts.len() - 1
            }
        };
        self.shortcut = None;
        self.fill_shortcuts();
        row
    }

    /// The On-screen keyboard note names the next step: install squeekboard, then start it at log
    /// on.
    pub(crate) fn show_osk_note(&mut self) {
        let note = if !self.osk_installed {
            tr!("pages-input-osk-note")
        } else if !crate::autostart::osk_at_logon(&self.entries, &self.desktops) {
            tr!("pages-input-osk-add")
        } else {
            tr!("pages-input-osk-starts")
        };
        self.sheet.pages[Page::Keyboard.index()].set_text("osk_note", &note);
    }

    /// Edit and Delete act on the picked shortcut, so they grey without one.
    pub(crate) fn sync_shortcut_buttons(&mut self) {
        let on = (self.shortcuts.selection.picked())
            .and_then(|i| model::row(&self.want, i))
            .is_some();
        let page = &mut self.sheet.pages[Page::Shortcuts.index()];
        page.set_enabled(pages::SC_EDIT, on);
        page.set_enabled(pages::SC_REMOVE, on);
    }

    pub(crate) fn remove_shortcut(&mut self) -> Reply {
        let Some(r) = (self.shortcuts.selection.picked()).and_then(|i| model::row(&self.want, i))
        else {
            return Reply::none();
        };
        model::forget(&mut self.want, r);
        self.fill_shortcuts();
        self.sync_apply();
        Reply::redraw()
    }

    pub(crate) fn shortcut_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let out = {
            let Some(d) = self.shortcut.as_mut() else {
                return Reply::none();
            };
            match ev {
                Event::CloseRequest => shortcutdlg::Outcome::Cancel,
                Event::Blink => {
                    d.form.blink(ctx.caret_on);
                    return Reply::redraw();
                }
                ev => match form_input(&mut d.form, &ev, ctx) {
                    Some(ev) => d.event(ev),
                    None => return Reply::none(),
                },
            }
        };
        match out {
            shortcutdlg::Outcome::None => Reply::none(),
            shortcutdlg::Outcome::Redraw => Reply::redraw(),
            shortcutdlg::Outcome::Cancel => {
                self.shortcut = None;
                self.shortcut_target = None;
                Reply::redraw_all()
            }
            shortcutdlg::Outcome::Accept(sc) => {
                let row = self.accept_shortcut(sc);
                let lay = listview::layout(
                    &self.shortcuts,
                    self.on_page(pages::shortcuts(self.area())),
                    &ctx.forms().controls(),
                );
                self.shortcuts.select(Some(row), &lay);
                self.sync_apply();
                Reply::redraw_all()
            }
        }
    }

    pub(crate) fn layouts_changed(&mut self, select: Option<usize>) -> Reply {
        pages::fill_layouts(
            &mut self.sheet,
            &self.want,
            &self.xkb,
            &self.system_layout,
            select,
        );
        self.sync_apply();
        Reply::redraw()
    }

    pub(crate) fn remove_layout(&mut self) -> Reply {
        let Some(i) = pages::layout_selection(&self.sheet) else {
            return Reply::none();
        };
        self.want.remove_layout(i);
        let left = self.want.layouts().len();
        self.layouts_changed((left > 0).then(|| i.min(left - 1)))
    }

    pub(crate) fn move_layout_up(&mut self) -> Reply {
        match pages::layout_selection(&self.sheet) {
            Some(i) if self.want.move_layout_up(i) => self.layouts_changed(Some(i - 1)),
            _ => Reply::none(),
        }
    }

    pub(crate) fn move_layout_down(&mut self) -> Reply {
        match pages::layout_selection(&self.sheet) {
            Some(i) if self.want.move_layout_down(i) => self.layouts_changed(Some(i + 1)),
            _ => Reply::none(),
        }
    }

    pub(crate) fn add_layout_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let out = {
            let Some(d) = self.add_layout.as_mut() else {
                return Reply::none();
            };
            match ev {
                Event::CloseRequest => layoutdlg::Outcome::Cancel,
                ev => match form_input(&mut d.form, &ev, ctx) {
                    Some(ev) => d.event(ev),
                    None => return Reply::none(),
                },
            }
        };
        match out {
            layoutdlg::Outcome::None => Reply::none(),
            layoutdlg::Outcome::Redraw => Reply::redraw(),
            layoutdlg::Outcome::Cancel => {
                self.add_layout = None;
                Reply::redraw_all()
            }
            layoutdlg::Outcome::Accept(layout, variant) => {
                self.add_layout = None;
                if self.want.add_layout(&layout, &variant, &self.system_layout) {
                    let last = self.want.layouts().len() - 1;
                    self.layouts_changed(Some(last));
                }
                Reply::redraw_all()
            }
        }
    }
}
