//! OK, Apply and Cancel: writing `config.toml`, the autostart files, the proxy and the machine
//! settings, and rereading them.

use crate::applyjob::{Autostart, Pressed, Sent, Writes};
use crate::backgroundpage::{self, OwnKey};
use crate::backuphost::Then;
use crate::homeread::{self, GONE_WAIT};
use crate::registry::{self, Page};
use crate::{
    SettingsApp, autostart, config_text, defaultspage, displaypage, menupage, model, pages,
    quickpage, rulespage, startmenu,
};
use repriseapp::listjob::landed;
use repriseconf::Key;
use reprisekit::controls::form::Control;
use reprisekit::controls::msgbox::Message;
use reprisekit::controls::propsheet;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use repriseapp::{Ctx, Event, Reply, WinId};
use reprisekit::tr;

pub(crate) fn run_as_question() -> String {
    tr!("apply-run-as-question")
}

/// What Restore Defaults takes out of `config.toml` on a page: keys, connected monitors' own
/// wallpaper keys as (connector, key), and the ids of role combos `mimeapps.list` sets apart.
#[derive(Debug, Default)]
pub(crate) struct Restorable {
    pub keys: Vec<Key>,
    pub outputs: Vec<(String, OwnKey)>,
    pub kinds: Vec<&'static str>,
}

impl Restorable {
    fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.outputs.is_empty() && self.kinds.is_empty()
    }
}

/// Each setting goes by its control's label; a monitor's own picture reads "Pictures (DP-1)".
pub(crate) fn restore_question(p: Page, r: &Restorable) -> Message {
    let mut names = pages::key_labels(p, &r.keys);
    for (monitor, key) in &r.outputs {
        let label = p.control_label(key.key()).unwrap_or(key.key());
        names.push(tr!(
            "apply-restore-monitor-setting",
            setting = label,
            monitor = monitor.as_str()
        ));
    }
    names.extend((r.kinds.iter()).map(|id| p.control_label(id).unwrap_or(id).to_string()));
    let lines: Vec<String> = names.iter().map(|n| format!("    {n}")).collect();
    Message::list(&lines, 0)
        .within(|settings| tr!("apply-restore-question", page = p.label(), settings = settings))
}

/// Leaves out one a unit of the session starts (`units` holds their programs): its check could not
/// stop the unit.
pub(crate) fn startup_entries(
    config_dirs: &[PathBuf],
    home: &Path,
    units: &HashSet<PathBuf>,
) -> Vec<reprisefs::autostart::Entry> {
    use reprisefs::autostart::{find_program, left_to_systemd, scan};
    let mut entries = scan(config_dirs, home);
    entries.retain(|e| !left_to_systemd(e, units, find_program));
    entries
}

/// Keys off the defaults of the file's interface and of Classic, worked out once a sync.
#[derive(Default)]
struct Apart([Option<Vec<Key>>; 2]);

/// Where `it`, which stood at row `i`, is in `now`; None when it went.
pub(crate) fn row_now<T: PartialEq>(it: &T, i: usize, now: &[T]) -> Option<usize> {
    match now.get(i) {
        Some(n) if n == it => Some(i),
        _ => now.iter().position(|n| n == it),
    }
}

impl SettingsApp {
    pub(crate) fn user_autostart(&self) -> PathBuf {
        autostart::user_dir(&self.autostart_home)
    }

    /// An unapplied check stays on its entry.
    pub(crate) fn rescan(&mut self) {
        let units = self.session_units.clone();
        let home = self.autostart_home.clone();
        let config_dirs = self.autostart_config_dirs.clone();
        let scan = move || startup_entries(&config_dirs, &home, &units);
        if let Some(entries) = self.ask_home("autostart", scan, Self::scanned) {
            self.scanned(entries);
        }
    }

    pub(crate) fn scanned(&mut self, entries: Vec<reprisefs::autostart::Entry>) {
        let pending = self.pending_checks();
        let picked =
            (self.list.selection.picked()).and_then(|i| self.entries.get(i)).map(|e| e.id.clone());
        self.entries = entries;
        // Checked means it starts here: a system entry fenced off by
        // `OnlyShowIn` is listed unchecked, the way the compositor skips it.
        self.applied_checks = self.entries.iter().map(|e| e.runs_on(&self.desktops)).collect();
        let row = |id: &String| self.entries.iter().position(|e| e.id == *id);
        if let Some(i) = self.startup_new.as_ref().and_then(row) {
            self.startup_new = None;
            self.list.selection.set_only(Some(i));
            self.found_row_due = registry::open(&self.sheet) == Page::Startup;
        } else if let Some(id) = picked {
            // Another entry may stand in its row, where Delete would remove that one.
            match row(&id) {
                Some(i) => self.list.selection.set_only(Some(i)),
                None => self.list.selection.set.clear(),
            }
        }
        self.show_startup(&pending);
        self.find_gone();
    }

    /// On a worker of its own, as a program on a mount that stopped answering holds the look for
    /// good.
    fn find_gone(&mut self) {
        let entries = self.entries.clone();
        let look = move || -> HashSet<String> {
            (entries.into_iter()).filter(|e| e.gone()).map(|e| e.id).collect()
        };
        let landed = self.late.landed.clone();
        let programs = self.programs();
        let found =
            homeread::ask(programs, "startup-gone", GONE_WAIT, &landed, look, Self::gone_found);
        if let Some(gone) = found {
            self.gone_found(gone);
        }
    }

    pub(crate) fn gone_found(&mut self, gone: HashSet<String>) {
        let pending = self.pending_checks();
        self.startup_gone = gone;
        self.show_startup(&pending);
    }

    pub(crate) fn units_done(&mut self) -> bool {
        let Some(units) = landed(&mut self.units_reading, HashSet::new) else {
            return false;
        };
        self.session_units = units;
        self.rescan();
        true
    }

    /// By entry id.
    pub(crate) fn pending_checks(&self) -> Vec<(String, bool)> {
        let checks = self.list.checks.iter().flatten();
        (self.entries.iter().zip(checks).zip(&self.applied_checks))
            .filter(|((_, want), have)| want != have)
            .map(|((e, want), _)| (e.id.clone(), *want))
            .collect()
    }

    pub(crate) fn show_startup(&mut self, pending: &[(String, bool)]) {
        let mut checks = self.applied_checks.clone();
        for (id, want) in pending {
            if let Some(i) = self.entries.iter().position(|e| e.id == *id) {
                checks[i] = *want;
            }
        }
        pages::fill_list(&mut self.list, &self.entries, &self.startup_gone, &checks);
        self.sync_startup_buttons();
        self.show_osk_note();
    }

    /// Password Prompt going off flips back on until the question's OK.
    pub(crate) fn startup_toggled(&mut self, row: usize) {
        if registry::open(&self.sheet) != Page::Startup
            || self.entries.get(row).is_none_or(|e| e.id != autostart::RUN_AS)
            || self.list.checks.as_ref().and_then(|c| c.get(row)) != Some(&false)
        {
            return;
        }
        self.list.toggle(row);
        self.ask(run_as_question().into(), Then::StopAutostart(autostart::RUN_AS.into()));
    }

    fn checks(&self) -> Vec<bool> {
        self.list.checks.clone().unwrap_or_default()
    }

    /// `glass_custom` is no key, so a custom colour picked and then left writes nothing.
    fn keys_moved(&self) -> bool {
        let mut want = self.want.clone();
        want.glass_custom.clone_from(&self.loaded.glass_custom);
        want != self.loaded
    }

    pub(crate) fn dirty(&self) -> bool {
        self.keys_moved()
            || self.checks() != self.applied_checks
            || self.display.model.dirty()
            || self.defaults.as_ref().is_some_and(|d| d.dirty())
            || self.login_dirty()
            || self.proxy_dirty()
            || self.region.as_ref().is_some_and(|r| r.dirty())
    }

    /// The picked entry when Remove works on it: the user's own only; a system entry, or a user
    /// file standing in for one, is unchecked instead.
    fn removable(&self) -> Option<&reprisefs::autostart::Entry> {
        (self.list.selection.picked())
            .and_then(|i| self.entries.get(i))
            .filter(|e| e.user && !e.stand_in)
    }

    /// Remove, or Delete on the Startup list. It asks first: the entry's file goes at once, and
    /// Cancel on the sheet does not bring it back.
    pub(crate) fn remove_picked(&mut self) -> Reply {
        let Some(e) = self.removable() else {
            return Reply::none();
        };
        let (id, name) = (e.id.clone(), e.name.clone());
        self.ask_remove_startup(id, &name);
        Reply::redraw_all()
    }

    /// Deletes the file of entry `id` and picks the row after it, or else the one before it.
    pub(crate) fn remove_startup(&mut self, id: &str) {
        let Some(row) = self.entries.iter().position(|e| e.id == id) else {
            return;
        };
        let e = &self.entries[row];
        match autostart::remove(&self.user_autostart(), e) {
            Ok(()) => {
                let next =
                    if row + 1 < self.entries.len() { Some(row + 1) } else { row.checked_sub(1) };
                self.list.selection.set_only(next);
                self.rescan();
                self.focus_side_list();
            }
            Err(err) => {
                log::warn!("remove {id}: {err}");
                let why = reprisekit::ioerr::why(&err);
                let text = tr!("lib-cannot-remove", name = e.name.to_string(), why = why);
                self.fail(&text);
            }
        }
        self.sync_apply();
    }

    /// Add... waits for the installed programs it asked for.
    pub(crate) fn sync_startup_buttons(&mut self) {
        let on = self.removable().is_some();
        let page = &mut self.sheet.pages[Page::Startup.index()];
        page.set_enabled(pages::REMOVE, on);
        page.set_enabled(pages::ADD, !self.startup_reading);
    }

    pub(crate) fn sync_apply(&mut self) {
        self.sync_startup_buttons();
        self.show_sound_events();
        self.sync_shortcut_buttons();
        self.follow_away();
        self.sync_forget();
        menupage::sync(&mut self.sheet.pages[Page::StartMenu.index()], &self.want.startmenu);
        quickpage::sync(&mut self.sheet.pages[Page::StartMenu.index()], self.quick.len());
        if let Some(d) = &self.defaults {
            defaultspage::sync_buttons(
                &mut self.sheet.pages[Page::DefaultPrograms.index()],
                d,
                self.types.selection.picked(),
            );
        }
        let dirty = self.dirty();
        (self.sheet).set_apply_enabled(dirty && self.display.primary_job.is_none());
        self.sheet.unapplied = dirty;
        self.sync_restore();
    }

    pub(crate) fn sync_restore(&mut self) {
        let mut apart = Apart::default();
        for p in Page::all() {
            let i = p.index();
            let keys = pages::keys_of(&self.sheet.pages[i]);
            self.sheet.set_restore(i, !keys.is_empty());
            let on = keys.iter().any(|k| self.in_file.contains(k))
                || !self.off_default(keys, &mut apart).is_empty()
                || !self.own_wallpapers(p).is_empty()
                || !self.menu_keys(p).is_empty()
                || !self.keybind_keys(p).is_empty()
                || !self.kinds_off_default(p).is_empty();
            self.sheet.pages[i].set_enabled(propsheet::RESTORE, on);
        }
    }

    /// The file's interface's under the sheet's Glass style, Classic's when `keys` has the
    /// interface.
    fn defaults_for(&self, keys: &[Key]) -> &'static model::Settings {
        let (i, want) = (&self.loaded.interface, &self.want);
        let style = match want.interface == *i {
            true => &want.glass_style,
            false => &self.loaded.glass_style,
        };
        match keys.contains(&model::INTERFACE) {
            true => model::defaults("", ""),
            false => model::defaults(i, style),
        }
    }

    pub(crate) fn restorable(&self, p: Page) -> Restorable {
        let keys = pages::keys_of(&self.sheet.pages[p.index()]);
        let off = self.off_default(keys.clone(), &mut Apart::default());
        Restorable {
            keys: (keys.into_iter())
                .filter(|k| off.contains(k) || self.in_file.contains(k))
                .chain(self.menu_keys(p))
                .chain(self.keybind_keys(p))
                .collect(),
            outputs: self.own_wallpapers(p),
            kinds: self.kinds_off_default(p),
        }
    }

    fn kinds_off_default(&self, p: Page) -> Vec<&'static str> {
        match (p, &self.defaults) {
            (Page::DefaultPrograms, Some(d)) => {
                d.kinds_off_default().into_iter().map(|k| k.id).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Those the file sets, or the one Apply writes when only the sheet holds a menu off the
    /// default.
    fn menu_keys(&self, p: Page) -> Vec<Key> {
        if p != Page::StartMenu {
            return Vec::new();
        }
        let set: Vec<Key> = [startmenu::STARTMENU, startmenu::CHANGES]
            .into_iter()
            .filter(|k| self.in_file.contains(k))
            .collect();
        match set.is_empty() && self.want.startmenu != startmenu::default_menu() {
            true => vec![startmenu::CHANGES],
            false => set,
        }
    }

    fn keybind_keys(&self, p: Page) -> Vec<Key> {
        let off = self.want.shortcuts != model::default_shortcuts();
        match p == Page::Shortcuts && (off || self.in_file.contains(&model::KEYBINDS)) {
            true => vec![model::KEYBINDS],
            false => Vec::new(),
        }
    }

    /// As "All displays" takes them away: a monitor not connected keeps its own.
    fn own_wallpapers(&self, p: Page) -> Vec<(String, OwnKey)> {
        if p != Page::Background {
            return Vec::new();
        }
        let set = |name: &str, key: OwnKey| {
            [&self.loaded, &self.want].iter().any(|s| {
                (s.output_wallpapers.iter()).any(|o| o.name == name && !key.of(o).is_empty())
            })
        };
        let mut out = Vec::new();
        for name in self.display.model.connected_names() {
            for key in [OwnKey::Wallpaper, OwnKey::Position] {
                if set(&name, key) {
                    out.push((name.clone(), key));
                }
            }
        }
        out
    }

    fn off_default(&self, keys: Vec<Key>, apart: &mut Apart) -> Vec<Key> {
        let classic = keys.contains(&model::INTERFACE);
        let def = self.defaults_for(&keys);
        let off = apart.0[usize::from(classic)].get_or_insert_with(|| {
            let mut off = model::keys_apart(&self.loaded, def);
            off.extend(model::keys_apart(&self.want, def));
            off
        });
        keys.into_iter().filter(|k| off.contains(k)).collect()
    }

    pub(crate) fn show_mode_face(&mut self) {
        self.face_picked = false;
        crate::appearancepage::show_mode_face(&mut self.sheet, &self.want);
    }

    pub(crate) fn ask_restore(&mut self) -> Reply {
        let p = registry::open(&self.sheet);
        let r = self.restorable(p);
        if r.is_empty() {
            return Reply::redraw_all();
        }
        self.ask(restore_question(p, &r), Then::RestoreDefaults(p));
        Reply::redraw_all()
    }

    /// The other pages' unapplied changes stay unapplied.
    pub(crate) fn restore_defaults(&mut self, p: Page) {
        if !self.press_ready() {
            return;
        }
        let mode = self.want.mode.clone();
        let Restorable { keys, outputs, kinds } = self.restorable(p);
        let def = self.defaults_for(&keys);
        let mut next = self.loaded.clone();
        model::copy_keys(&keys, def, &mut next);
        let own = |s: &mut model::Settings| {
            for (name, key) in &outputs {
                backgroundpage::set_for_monitor(s, name, *key, String::new());
            }
        };
        own(&mut next);
        let (loaded, taken) = (self.loaded.clone(), keys.clone());
        let edit = move |text: &str| {
            model::save(text, &next, &loaded).and_then(|t| model::without_keys(&t, &taken))
        };
        let writes =
            Writes { config: Some((self.path.clone(), Box::new(edit))), ..Writes::default() };
        if self.write_home(writes, Sent::default()) != Pressed::Done(true) {
            return;
        }
        model::copy_keys(&keys, def, &mut self.want);
        own(&mut self.want);
        if keys.iter().any(|k| [startmenu::STARTMENU, startmenu::CHANGES].contains(k)) {
            self.want.startmenu = startmenu::default_menu();
        }
        if keys.contains(&model::KEYBINDS) {
            self.want.shortcuts = model::default_shortcuts();
        }
        if let Some(d) = &mut self.defaults
            && !kinds.is_empty()
        {
            let kinds: Vec<_> =
                (defaultspage::KINDS.iter()).filter(|k| kinds.contains(&k.id)).collect();
            let edits = d.restore_kinds(&kinds);
            self.write_defaults(edits);
            self.refill_defaults();
        }
        self.fill_shortcuts();
        self.config_changed();
        pages::write(&mut self.sheet, &self.want, &self.xkb, &self.system_layout);
        if p == Page::Appearance || self.want.mode != mode {
            self.show_mode_face();
        }
        self.fill_wallpapers();
        self.show_monitor();
        self.sync_apply();
    }

    /// False when a write failed or home did not answer; the sheet stays dirty. Writes still
    /// landing past their wait count as made.
    pub(crate) fn apply(&mut self) -> bool {
        if !self.press_ready() {
            return false;
        }
        if let Err(reason) = model::validate(&self.want, &self.loaded) {
            self.fail(&reason);
            return false;
        }
        let mut ok = true;
        let mut writes = Writes::default();
        let mut sent = Sent::default();
        if self.keys_moved() {
            // `model::save` rereads the file under the lock: the user's editor or reprise-power
            // may have written since the sheet opened.
            let (want, loaded) = (self.want.clone(), self.loaded.clone());
            let edit = move |text: &str| model::save(text, &want, &loaded);
            writes.config = Some((self.path.clone(), Box::new(edit)));
            sent.want = Some(self.want.clone());
        }
        let checks = self.checks();
        let moved: Vec<_> = (self.entries.iter().zip(&checks).zip(&self.applied_checks))
            .filter(|((_, want), have)| want != have)
            .map(|((e, &want), _)| (e.clone(), want))
            .collect();
        if !moved.is_empty() {
            writes.autostart = Some(Autostart {
                dir: self.user_autostart(),
                desktops: self.desktops.clone(),
                config_dirs: self.autostart_config_dirs.clone(),
                moved,
            });
        }
        match self.proxy_write() {
            Some(Ok(vars)) => {
                let named = vars.iter().map(|(k, v)| (k.to_string(), v.clone()));
                sent.proxy = Some((self.proxy.want.clone(), named.collect()));
                writes.proxy = Some((self.proxy.file.clone(), vars));
            }
            Some(Err(why)) => {
                self.fail(&why);
                ok = false;
            }
            None => {}
        }
        if let Some(r) = self.region.as_ref().filter(|r| r.dirty()) {
            writes.region = Some((self.region_conf.clone(), r.want.clone()));
            sent.region = Some(r.want.clone());
        }
        match self.write_home(writes, sent) {
            Pressed::Done(written) => ok &= written,
            // Taken in when it lands; a close waits for it.
            Pressed::Landing => {}
            Pressed::Unanswered => {
                self.sync_apply();
                return false;
            }
        }
        if !self.apply_defaults() {
            ok = false;
        }
        if !self.apply_login() {
            ok = false;
        }
        self.sync_apply();
        ok
    }

    /// Show `reason` in an error box, behind the boxes already up or waiting.
    pub(crate) fn fail(&mut self, reason: &str) {
        self.fail_with(reason.into());
    }

    pub(crate) fn fail_with(&mut self, reason: Message) {
        let over = self.dialog_up().unwrap_or(repriseapp::MAIN);
        let icon = Some(repriseapp::box_icon(repriseapp::ERROR_ICON));
        (self.error).list_over(over, &tr!("lib-reprise-settings"), reason, icon);
    }

    pub(crate) fn error_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        self.error.event(win, &ev, &ctx.text, &ctx.forms())
    }

    /// After a write from elsewhere: controls the user moved keep their values, and Apply still
    /// writes only those. False when nothing changed or the file does not parse.
    pub(crate) fn config_changed(&mut self) -> bool {
        let (path, writes) = (self.path.clone(), self.late.writes_sent);
        let read = move || (writes, config_text(&path));
        match self.ask_home("config", read, Self::config_landed) {
            Some((_, text)) => self.config_read(text),
            None => false,
        }
    }

    /// `sent`: [`crate::homeread::LateReads::writes_sent`] when the read was asked.
    pub(crate) fn config_landed(&mut self, (sent, text): (u64, std::io::Result<String>)) {
        if sent >= self.late.written {
            self.config_read(text);
        }
    }

    /// A file that is unreadable or does not parse changes nothing.
    pub(crate) fn config_read(&mut self, text: std::io::Result<String>) -> bool {
        let Ok(text) = text else {
            return false;
        };
        if text.parse::<toml_edit::DocumentMut>().is_err() {
            return false;
        }
        let in_file = model::keys_in(&text);
        let keys_moved = in_file != self.in_file;
        self.in_file = in_file;
        let fresh = model::load(&text);
        let text_moved = text != self.config_text;
        self.config_text = text;
        // The saved primary and homes come from config.toml's outputs as well as displays.toml.
        let display = std::mem::take(&mut self.config_unread) || text_moved;
        if display {
            self.saved_display_from_config();
            self.layouts_landed();
        }
        if fresh == self.loaded {
            if keys_moved {
                self.sync_restore();
            }
            return keys_moved || display;
        }
        let was = self.want.clone();
        if !model::rebase(&mut self.want, &self.loaded, &fresh) {
            self.fail(&tr!("model-startmenu-changed"));
        }
        self.loaded = fresh;
        self.follow_picks(&was);
        pages::write(&mut self.sheet, &self.want, &self.xkb, &self.system_layout);
        if self.want.mode != was.mode {
            self.show_mode_face();
        }
        self.menu_icons_due = true;
        self.read_app_names();
        self.fill_shortcuts();
        self.fill_wallpapers();
        self.show_monitor();
        self.sync_apply();
        true
    }

    /// The rows picked in the lists of `was` stay picked where the file moved them, one it dropped
    /// does not. Runs before the lists are filled again.
    fn follow_picks(&mut self, was: &model::Settings) {
        let now = &self.want;
        if let Some(i) = self.shortcuts.selection.picked() {
            let at = (model::rows(was).get(i)).and_then(|it| row_now(it, i, &model::rows(now)));
            self.shortcuts.selection.set_only(at);
        }
        let layout = pages::layout_selection(&self.sheet)
            .and_then(|i| row_now(was.layouts().get(i)?, i, &now.layouts()));
        let rule = rulespage::picked(&self.sheet.pages[Page::WindowRules.index()])
            .and_then(|i| row_now(was.window_rules.get(i)?, i, &now.window_rules));
        let picks = [
            (Page::Keyboard, pages::KB_LAYOUTS, layout),
            (Page::WindowRules, rulespage::LIST, rule),
        ];
        for (page, id, at) in picks {
            let item = self.sheet.pages[page.index()].item_mut(id);
            if let Some(Control::ListBox { list, .. }) = item.map(|i| &mut i.control) {
                list.selected = at;
            }
        }
    }

    pub(crate) fn revert(&mut self) {
        let mode = std::mem::replace(&mut self.want, self.loaded.clone()).mode;
        pages::write(&mut self.sheet, &self.want, &self.xkb, &self.system_layout);
        if self.want.mode != mode {
            self.show_mode_face();
        }
        self.menu_icons_due = true;
        self.fill_shortcuts();
        let checks = self.applied_checks.clone();
        pages::fill_list(&mut self.list, &self.entries, &self.startup_gone, &checks);
        self.display.model.reset();
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
        if let Some(d) = &mut self.defaults {
            d.revert();
        }
        self.refill_defaults();
        self.revert_login();
        self.revert_proxy();
        self.revert_region();
        self.fill_wallpapers();
        self.show_monitor();
        self.sync_apply();
    }

    pub(crate) fn wrote_config(&mut self, text: String) {
        self.in_file = model::keys_in(&text);
        self.config_text = text;
    }

    /// The scheme and unset defaults follow; picking back the loaded one restores its scheme and
    /// glass.
    pub(crate) fn interface_moved(&mut self, from: &str) {
        model::switch_interface(&mut self.want, from, &self.config_text, &self.loaded);
        pages::write_forms(&mut self.sheet, &self.want);
        self.fill_wallpapers();
    }

    /// The unset defaults follow the new style.
    pub(crate) fn style_moved(&mut self, from: &str) {
        model::switch_style(&mut self.want, from, &self.config_text);
        pages::write_forms(&mut self.sheet, &self.want);
    }
}
