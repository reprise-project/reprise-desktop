//! The Shortcuts page's list and the Keyboard page's layouts, and their dialogs.

use crate::registry::Page;
use crate::{SettingsApp, layoutdlg, model, pages, shortcutdlg};
use repriseapp::keys::dialog_input;
use repriseapp::listjob::landed;
use repriseapp::{Ctx, Event, Reply};
use reprisebus::locale::Keyboard;
use reprisekit::controls::{form, listview};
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
        let Some(read) = landed(&mut self.localed_reading, || None) else {
            return false;
        };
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
        // The file may hold the keys typed into the open box by now.
        if let Some((mut dialog, row)) = self.shortcut.take() {
            let rows = model::rows(&self.want);
            let at = row.as_ref().and_then(|r| rows.iter().position(|o| o == r));
            dialog.set_others(self.taken_keys(at));
            self.shortcut = Some((dialog, row));
        }
    }

    /// The desktop takes these before any bind, each under the text that names it.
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
        (high_contrast.into_iter()).chain(mouse_keys.into_iter().flatten()).collect()
    }

    /// (High Contrast, MouseKeys).
    pub(crate) fn desktop_keys_on(&self) -> (bool, bool) {
        (self.want.high_contrast_shortcut, self.want.key_shortcuts)
    }

    /// But those of list row `at`. All but the binds go by their text, so the conflict note names
    /// them.
    pub(crate) fn taken_keys(&self, at: Option<usize>) -> Vec<model::Shortcut> {
        let binds = (self.want.shortcuts.iter().enumerate())
            .filter(|(i, _)| at != Some(*i))
            .map(|(_, o)| o.clone());
        let name = |app: &str| self.app_names.get(app).cloned().unwrap_or_else(|| app.to_string());
        let first = self.want.shortcuts.len();
        let programs = (self.want.programs.iter().enumerate())
            .filter(|(i, p)| at != Some(first + i) && !p.keys.is_empty())
            .map(|(_, p)| {
                model::Shortcut::new(&p.keys, &model::program_text(p, &name(&p.app)), "")
            });
        (binds.chain(programs).chain(self.desktop_keys())).collect()
    }

    pub(crate) fn open_shortcut(&mut self, at: Option<usize>) {
        let sc = at.and_then(|i| self.want.shortcuts.get(i));
        let dialog = shortcutdlg::ShortcutDialog::new(sc, self.taken_keys(at));
        let row = at.and_then(|i| model::rows(&self.want).into_iter().nth(i));
        self.shortcut = Some((dialog, row));
    }

    pub(crate) fn edit_shortcut(&mut self) -> Reply {
        let Some(i) = self.shortcuts.selection.picked() else {
            return Reply::none();
        };
        match model::rows(&self.want).into_iter().nth(i) {
            Some(model::Row::Bind(_)) => self.open_shortcut(Some(i)),
            Some(r @ model::Row::Program { .. }) => {
                let others = self.taken_keys(Some(i));
                let keys = &self.want.programs[i - self.want.shortcuts.len()].keys;
                let dialog = shortcutdlg::ShortcutDialog::for_program(keys, others);
                self.shortcut = Some((dialog, Some(r)));
            }
            Some(model::Row::Denied(_)) | None => return Reply::none(),
        }
        Reply::redraw_all()
    }

    /// Replaces the row the dialog was opened on or goes after the binds; a "none" row on its chord
    /// goes. Returns its list row.
    pub(crate) fn accept_shortcut(&mut self, sc: model::Shortcut) -> usize {
        let row = self.shortcut.take().and_then(|(_, row)| row);
        let target = row.and_then(|r| model::rows(&self.want).iter().position(|o| *o == r));
        let freed = (self.want.shortcuts.iter().enumerate()).position(|(i, o)| {
            target != Some(i)
                && o.action == repriseconf::keybind::NONE
                && repriseconf::keybind::same(&o.keys, &sc.keys)
        });
        let target = match (target, freed) {
            (Some(i), Some(j)) if i < self.want.shortcuts.len() => {
                self.want.shortcuts.remove(j);
                Some(if j < i { i - 1 } else { i })
            }
            (None, Some(j)) => Some(j),
            (target, _) => target,
        };
        let binds = self.want.shortcuts.len();
        match target {
            Some(i) if i < binds => model::replace(&mut self.want, i, sc),
            Some(i) => self.want.programs[i - binds].keys = sc.keys,
            None => self.want.shortcuts.push(sc),
        }
        self.fill_shortcuts();
        target.unwrap_or(binds)
    }

    /// The box says that the entry it was opened on, `row`, left config.toml. With `sc`, what was
    /// typed, it goes on as Add Shortcut; a program alone adds its own.
    fn shortcut_gone(&mut self, row: &model::Row, sc: &model::Shortcut) {
        if matches!(row, model::Row::Program { .. }) {
            self.fail(&tr!("keyboardhost-program-shortcut-gone"));
            return;
        }
        let mut dialog = shortcutdlg::ShortcutDialog::new(Some(sc), self.taken_keys(None));
        dialog.title = tr!("shortcutdlg-add-shortcut");
        self.shortcut = Some((dialog, None));
        self.fail(&tr!("keyboardhost-shortcut-gone"));
    }

    /// The next step: install squeekboard, then start it at log on.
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

    pub(crate) fn sync_shortcut_buttons(&mut self) {
        let on = self.shortcuts.selection.picked().is_some();
        let page = &mut self.sheet.pages[Page::Shortcuts.index()];
        page.set_enabled(pages::SC_EDIT, on);
        page.set_enabled(pages::SC_REMOVE, on);
    }

    pub(crate) fn remove_shortcut(&mut self) -> Reply {
        let Some(i) = self.shortcuts.selection.picked() else {
            return Reply::none();
        };
        model::forget(&mut self.want, i);
        self.fill_shortcuts();
        self.sync_apply();
        Reply::redraw()
    }

    pub(crate) fn shortcut_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some((d, _)) = self.shortcut.as_mut() else {
            return Reply::none();
        };
        let pressed = matches!(ev, Event::Key(_) | Event::SuperKey(_));
        let ev = dialog_input(&mut d.form, &ev, ctx);
        if ev == form::Event::Changed(shortcutdlg::KEYS) {
            let place = ctx.stands_for.filter(|_| pressed);
            d.stands_for = place.and_then(repriseconf::keybind::key_name);
        }
        let out = d.event(ev);
        match out {
            shortcutdlg::Outcome::None => Reply::none(),
            shortcutdlg::Outcome::Redraw => Reply::redraw(),
            shortcutdlg::Outcome::Cancel => {
                self.shortcut = None;
                Reply::redraw_all()
            }
            shortcutdlg::Outcome::Accept(sc) => {
                let row = self.shortcut.as_ref().and_then(|(_, row)| row.clone());
                if let Some(row) = row.filter(|r| !model::rows(&self.want).contains(r)) {
                    self.shortcut_gone(&row, &sc);
                    return Reply::redraw_all();
                }
                let row = self.accept_shortcut(sc);
                let lay = listview::layout(
                    &self.shortcuts,
                    self.sheet.on_page(pages::shortcuts(self.area())),
                    &ctx.forms().controls(),
                );
                self.shortcuts.select(Some(row), &lay);
                self.sync_apply();
                Reply::redraw_all()
            }
        }
    }

    pub(crate) fn layouts_changed(&mut self, select: Option<usize>) -> Reply {
        pages::fill_layouts(&mut self.sheet, &self.want, &self.xkb, &self.system_layout, select);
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
        let Some(d) = self.add_layout.as_mut() else {
            return Reply::none();
        };
        let ev = dialog_input(&mut d.form, &ev, ctx);
        let out = d.event(ev);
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
