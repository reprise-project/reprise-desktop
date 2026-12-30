//! The Start Menu and Quick Launch pages with their Add Item and Rename dialogs.

use crate::homeread::Then;
use crate::registry::{self, Page};
use crate::{SettingsApp, additem, backuphost, menupage, pages, quickpage, renamedlg, startmenu};
use repriseapp::keys::dialog_input;
use repriseapp::{Ctx, Event, Reply};
use reprisekit::controls::openwith;
use reprisekit::controls::{grouplist, listbox, listview, treeview};
use reprisekit::{ioerr, tr};

impl SettingsApp {
    pub(crate) fn clear_recent(&mut self) {
        let xbel = reprisefs::recent::xbel_path().unwrap_or_default();
        let clear = move || {
            // Without a Reprise desktop the lines typed in Run are in its state file alone.
            let typed = reprisebus::tray::clear_run_history().or_else(|e| {
                log::info!("the Run history is cleared in its file: {e}");
                repriseconf::statefile::drop_key(&repriseconf::state_path(), "run_history")
            });
            repriseconf::statefile::clear_recent(&xbel).and(typed)
        };
        let what = "clearing the recent items".to_string();
        if let Some(cleared) = self.write_on_home(what, Then::RecentCleared, clear) {
            self.recent_cleared(cleared);
        }
    }

    pub(crate) fn recent_cleared(&mut self, cleared: std::io::Result<()>) {
        match cleared {
            Ok(()) => {
                self.sheet.pages[Page::StartMenu.index()].set_enabled(menupage::CLEAR_RECENT, false)
            }
            Err(e) => {
                log::warn!("recent items: {e}");
                self.stay_open();
                self.fail(&tr!("menuhost-recent-not-cleared", why = ioerr::why(&e)));
            }
        }
    }

    pub(crate) fn menu_button(&mut self, id: &str) -> Reply {
        let (page, menu, cm) = (
            &mut self.sheet.pages[Page::StartMenu.index()],
            &mut self.want.startmenu,
            &self.controls,
        );
        let done = match id {
            menupage::FOLDER if menupage::new_folder(page, menu, cm) => {
                self.ask_name();
                true
            }
            menupage::REMOVE => menupage::remove(page, menu, cm),
            menupage::UP => menupage::shift(page, menu, -1, cm),
            menupage::DOWN => menupage::shift(page, menu, 1, cm),
            _ => false,
        };
        self.menu_changed(done)
    }

    /// Opens the Rename box on the picked row.
    pub(crate) fn ask_name(&mut self) -> Reply {
        let page = &self.sheet.pages[Page::StartMenu.index()];
        match menupage::selected_label(page, &self.want.startmenu) {
            Some(l) => {
                self.rename = Some(renamedlg::NameBox::new(&l));
                Reply::redraw_all()
            }
            None => Reply::none(),
        }
    }

    fn menu_changed(&mut self, done: bool) -> Reply {
        if !done {
            return Reply::redraw();
        }
        self.menu_icons_due = true;
        self.sync_apply();
        Reply::redraw_all()
    }

    pub(crate) fn add_item_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.add_item.as_mut() else {
            return Reply::none();
        };
        let ev = dialog_input(&mut d.form, &ev, ctx);
        let out = d.event(ev);
        match out {
            additem::Outcome::None => Reply::none(),
            additem::Outcome::Redraw => Reply::redraw(),
            additem::Outcome::Cancel => {
                self.add_item = None;
                Reply::redraw_all()
            }
            additem::Outcome::Accept(v) if self.add_to_quick => {
                self.add_item = None;
                self.quick_add(&v)
            }
            additem::Outcome::Accept(v) => {
                self.add_item = None;
                let icon = v.icon.as_deref().unwrap_or("");
                let e = startmenu::Entry::program(&v.name, icon, v.command);
                let done = menupage::insert(
                    &mut self.sheet.pages[Page::StartMenu.index()],
                    &mut self.want.startmenu,
                    e,
                    &self.controls,
                )
                .is_some();
                self.menu_changed(done)
            }
        }
    }

    pub(crate) fn rename_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.rename.as_mut() else {
            return Reply::none();
        };
        let ev = dialog_input(&mut d.form, &ev, ctx);
        let out = d.event(ev);
        match out {
            renamedlg::Outcome::None => Reply::none(),
            renamedlg::Outcome::Redraw => Reply::redraw(),
            renamedlg::Outcome::Cancel => {
                self.rename = None;
                Reply::redraw_all()
            }
            renamedlg::Outcome::Accept(label) => {
                self.rename = None;
                let done = menupage::rename(
                    &mut self.sheet.pages[Page::StartMenu.index()],
                    &mut self.want.startmenu,
                    &label,
                );
                self.menu_changed(done)
            }
        }
    }

    /// Icons a change left missing, and the lists' and the tree's when the text size changes
    /// theirs; runs after every event.
    pub(crate) fn prime_icons(&mut self, ctx: &mut Ctx) {
        let u = ctx.forms().controls().text;
        let px = list_icon_px(ctx);
        if self.list_icon_px.replace(px).is_some_and(|was| was != px) {
            self.quick_icons_due = true;
            self.clip_icons_due = true;
            self.providers.icons_due = true;
            self.menu_icons_due = true;
            self.permission_icons_due = true;
            if let Some(d) = self.add_item.as_mut() {
                d.icons_due = true;
            }
            if let Some(d) = self.prompts_dlg.as_mut() {
                d.icons_due = true;
            }
            if let Some(c) = self.chooser.as_mut() {
                c.icons_due = true;
            }
            if self.wallpaper_icons.is_some() {
                self.load_wallpaper_icons(ctx);
            }
        }
        let menu_open = registry::open(&self.sheet) == Page::StartMenu;
        let mut get = |name: &str| ctx.icons.get(name, px);
        if menu_open && self.quick_icons_due {
            quickpage::set_icons(
                &mut self.sheet.pages[Page::StartMenu.index()],
                &self.quick,
                &mut get,
            );
            self.quick_icons_due = false;
        }
        if let Some(d) = self.add_item.as_mut().filter(|d| d.icons_due) {
            d.set_icons(&mut get);
        }
        if let Some(d) = self.prompts_dlg.as_mut().filter(|d| d.icons_due) {
            d.set_icons(&mut get);
        }
        if self.clip_icons_due {
            self.set_clip_icons(&mut get);
        }
        self.set_provider_icons(&mut get);
        let tree = menupage::has_tree(&self.sheet.pages[Page::StartMenu.index()]);
        if tree && !std::mem::replace(&mut self.menu_tree, tree) {
            self.menu_icons_due = true;
        }
        let mut get = |name: &str| ctx.icons.get(name, treeview::icon_px(u));
        if menu_open && self.menu_icons_due {
            menupage::set_icons(
                &mut self.sheet.pages[Page::StartMenu.index()],
                &self.want.startmenu,
                &mut get,
            );
            self.menu_icons_due = false;
        }
        let mut get = |name: &str| ctx.icons.get(name, listview::icon_px(u));
        if self.permission_icons_due {
            for (row, name) in self.permissions.rows.iter_mut().zip(&self.permission_icons) {
                row.icon = name
                    .as_deref()
                    .and_then(&mut get)
                    .or_else(|| get(openwith::PROGRAM_ICON))
                    .map(std::rc::Rc::new);
            }
            self.permission_icons_due = false;
        }
        let px = u.len(pages::CLICK_TEST_PX);
        let scale = ctx.icons.scale();
        if self.click_test.due(px, scale) {
            let page = &mut self.sheet.pages[Page::Mouse.index()];
            self.click_test.show(page, px, scale, |name| ctx.icons.get(name, px));
        }
        let mut get = |name: &str| ctx.icons.get(name, grouplist::icon_px(u));
        if let Some(c) = self.chooser.as_mut().filter(|c| c.icons_due) {
            c.row_icons =
                c.ow.list.rows.iter().map(|r| openwith::icon_name(r).and_then(&mut get)).collect();
            c.icon = ctx.icons.get(openwith::ICON, 32);
            c.icons_due = false;
        }
    }

    /// On the home worker. Past [`crate::homeread::HOME_WAIT`] Add... stays greyed until the list
    /// lands in [`SettingsApp::quick_listed`], so a new button is never ordered among none.
    pub(crate) fn quick_reload(&mut self, file: Option<&str>) {
        let Some(dir) = self.quick_dir.clone() else {
            self.quick_listed((None, Vec::new()));
            return;
        };
        let file = file.map(str::to_owned);
        let read = move || (file, quickpage::load(&dir));
        match self.ask_home("quick-launch", read, Self::quick_listed) {
            Some(listed) => self.quick_listed(listed),
            None => {
                log::warn!("the Quick Launch folder does not answer");
                let page = &mut self.sheet.pages[Page::StartMenu.index()];
                page.set_enabled(quickpage::ADD, false);
            }
        }
    }

    /// `file`: whose button to pick.
    pub(crate) fn quick_listed(
        &mut self,
        (file, quick): (Option<String>, Vec<quickpage::Launcher>),
    ) {
        self.quick = quick;
        let pick = file.and_then(|f| self.quick.iter().position(|l| l.file == f));
        let page = &mut self.sheet.pages[Page::StartMenu.index()];
        quickpage::fill(page, &self.quick, pick);
        page.set_enabled(quickpage::ADD, true);
        self.quick_icons_due = true;
    }

    fn quick_add(&mut self, v: &additem::NewItem) -> Reply {
        let Some(dir) = self.quick_dir.clone() else {
            return Reply::redraw_all();
        };
        let written = quickpage::add(&dir, v).and_then(|file| {
            self.quick.push(quickpage::Launcher {
                file: file.clone(),
                name: v.name.clone(),
                icon: v.icon.clone(),
            });
            quickpage::store(&dir, &self.quick).map(|()| file)
        });
        let file = match written {
            Ok(f) => Some(f),
            Err(e) => {
                log::warn!("quick launch add {:?}: {e}", v.name);
                self.fail(&tr!("menuhost-button-not-written", why = ioerr::why_ended(&e)));
                None
            }
        };
        self.quick_reload(file.as_deref());
        self.sync_apply();
        Reply::redraw_all()
    }

    fn picked_quick(&self) -> Option<usize> {
        let page = &self.sheet.pages[Page::StartMenu.index()];
        quickpage::selected(page).filter(|i| *i < self.quick.len())
    }

    /// It asks first: a button may have no other copy, and Cancel on the sheet does not bring it
    /// back.
    pub(crate) fn ask_remove_quick(&mut self) -> Reply {
        let Some(l) = self.picked_quick().map(|i| &self.quick[i]) else {
            return Reply::none();
        };
        let said = tr!("menuhost-remove-quick-question", name = l.name.clone());
        let then = backuphost::Then::RemoveQuick(l.file.clone());
        self.ask_cancel(said, tr!("backuphost-remove"), then);
        Reply::redraw_all()
    }

    /// Picks the button after it, or else the last one.
    pub(crate) fn remove_quick(&mut self, file: &str) {
        let Some(dir) = self.quick_dir.clone() else {
            return;
        };
        let Some(i) = self.quick.iter().position(|l| l.file == file) else {
            return;
        };
        self.quick.remove(i);
        let pick = self.quick.get(i).or(self.quick.last()).map(|l| l.file.clone());
        let done = quickpage::remove(&dir, file).and_then(|()| quickpage::store(&dir, &self.quick));
        self.quick_changed(done, pick.as_deref());
    }

    /// The picked one, towards the first with `up`.
    pub(crate) fn move_quick(&mut self, up: bool) -> Reply {
        let (Some(dir), Some(i)) = (self.quick_dir.clone(), self.picked_quick()) else {
            return Reply::none();
        };
        let to = if up { i.checked_sub(1) } else { Some(i + 1) };
        let Some(to) = to.filter(|to| *to < self.quick.len()) else {
            return Reply::none();
        };
        let file = self.quick[i].file.clone();
        self.quick.swap(i, to);
        self.quick_changed(quickpage::store(&dir, &self.quick), Some(&file));
        Reply::redraw()
    }

    fn quick_changed(&mut self, done: std::io::Result<()>, pick: Option<&str>) {
        if let Err(e) = done {
            log::warn!("quick launch: {e}");
            self.fail(&tr!("menuhost-folder-not-written", why = ioerr::why_ended(&e)));
        }
        self.quick_reload(pick);
        self.sync_apply();
    }
}

/// Every list and the tree share it, by the forms' text size.
pub(crate) fn list_icon_px(ctx: &Ctx) -> i32 {
    listbox::icon_px(&ctx.forms().controls())
}
