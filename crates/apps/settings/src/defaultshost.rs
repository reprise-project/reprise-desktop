use crate::homeread::HOME_WAIT;
use crate::registry::Page;
use crate::{
    Chooser, Choosing, SettingsApp, defaultspage, filepick::Pick, pages, registry, sidelists,
};
use repriseapp::openwith::ChooserInput;
use repriseapp::{Ctx, Event, Reply};
use reprisekit::controls::form;
use reprisekit::controls::openwith::{self, OpenWith, Program};
use reprisekit::tr;
use std::sync::mpsc::TryRecvError;

/// The type-to-program changes an Apply writes, in order: a program id, or None to drop the
/// user's choice.
type Edits = Vec<(String, Option<String>)>;

/// A Default Programs Apply's write of `mimeapps.list`, and the file as it left it.
pub(crate) struct DefaultsWrite {
    edits: Edits,
    written: reprisexdg::worker::Answer<std::io::Result<String>>,
}

impl SettingsApp {
    /// Reads the Default Programs page's programs and lists on [`SettingsApp::home`] once the
    /// page opens, waiting [`HOME_WAIT`]; past it the page fills on the wake the read lands on.
    pub(crate) fn ensure_defaults(&mut self) {
        if registry::open(&self.sheet) != Page::DefaultPrograms {
            self.defaults_panicked = false;
            return;
        }
        if self.defaults.is_some() || self.defaults_read.is_some() || self.defaults_panicked {
            return;
        }
        let home = self.home();
        let stuck = home.stuck();
        let read = home.send(defaultspage::Defaults::load);
        match (!stuck).then(|| read.wait(HOME_WAIT)).flatten() {
            Some(d) => {
                self.defaults = Some(d);
                self.refill_defaults();
            }
            None => self.defaults_read = Some(read),
        }
    }

    /// Fills the page from a read that landed late; one that panicked lets the page read again
    /// once it is opened again. Whether the page changed.
    pub(crate) fn take_defaults(&mut self) -> bool {
        let Some(read) = &self.defaults_read else {
            return false;
        };
        let d = match read.try_take() {
            Ok(d) => d,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                log::warn!("the read of the default programs panicked");
                self.defaults_read = None;
                self.defaults_panicked = true;
                return false;
            }
        };
        self.defaults_read = None;
        self.defaults = Some(d);
        self.refill_defaults();
        true
    }

    /// Writes the page's changes on [`SettingsApp::home`]; false when it failed within
    /// [`HOME_WAIT`]. Past it a close waits for the write, and a failure is told when it lands.
    pub(crate) fn apply_defaults(&mut self) -> bool {
        let Some(d) = self.defaults.as_ref().filter(|d| d.dirty()) else {
            return true;
        };
        let edits = d.edits.clone();
        if self
            .defaults_writes
            .last()
            .is_some_and(|w| w.edits == edits)
        {
            return true;
        }
        self.write_defaults(edits)
    }

    /// Writes `edits` into `mimeapps.list` on [`SettingsApp::home`], as [`Self::apply_defaults`]
    /// does; the edits not among them stay waiting.
    pub(crate) fn write_defaults(&mut self, edits: Edits) -> bool {
        let sent = edits.clone();
        let home = self.home();
        let stuck = home.stuck();
        let written = home.send(move || {
            reprisefs::props::edit_defaults(&sent)?;
            std::fs::read_to_string(reprisefs::props::user_mimeapps()?)
        });
        if !stuck && let Some(now) = written.wait(HOME_WAIT) {
            return self.defaults_written(&edits, now);
        }
        self.defaults_writes.push(DefaultsWrite { edits, written });
        true
    }

    /// The Default Programs writes that landed since, in order. Whether one did.
    pub(crate) fn take_defaults_written(&mut self) -> bool {
        let mut landed = false;
        while let Some(w) = self.defaults_writes.first() {
            let now = match w.written.try_take() {
                Ok(now) => now,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => Err(std::io::ErrorKind::Interrupted.into()),
            };
            let w = self.defaults_writes.remove(0);
            self.defaults_written(&w.edits, now);
            landed = true;
        }
        landed
    }

    fn defaults_written(&mut self, edits: &Edits, now: std::io::Result<String>) -> bool {
        match now {
            Ok(now) => {
                if let Some(d) = self.defaults.as_mut() {
                    d.applied(now, edits);
                }
                self.refill_defaults();
                self.sync_apply();
                true
            }
            Err(e) => {
                log::warn!("mimeapps.list: {e}");
                // A close held for the write shows the sheet again, with its changes.
                self.closing = false;
                self.close_by = None;
                self.fail(&tr!("apply-the-default-programs-could-not-be"));
                false
            }
        }
    }

    pub(crate) fn refill_defaults(&mut self) {
        let Some(d) = &self.defaults else {
            return;
        };
        let keep = defaultspage::picked(&self.types, d).map(|t| t.mime.clone());
        defaultspage::fill_list(&mut self.types, d, keep.as_deref());
        defaultspage::fill(
            &mut self.sheet.pages[Page::DefaultPrograms.index()],
            d,
            &self.want.terminal,
            self.types.selection.picked(),
        );
    }

    pub(crate) fn focus_types(&mut self, on: bool) {
        sidelists::hand_focus(&mut self.sheet, &mut self.types, &mut self.types_focus, on);
    }

    pub(crate) fn defaults_changed(&mut self, id: &str) -> Reply {
        if [
            defaultspage::DRIVE_INSERT,
            defaultspage::SCRIPT_OPEN,
            defaultspage::SCRIPT_END,
            defaultspage::CONFIRM_SCRIPTS,
        ]
        .contains(&id)
        {
            pages::read_one(&self.sheet, id, &mut self.want);
            self.sync_apply();
            return Reply::redraw();
        }
        let page = &self.sheet.pages[Page::DefaultPrograms.index()];
        if id == defaultspage::TERMINAL_ARGS {
            if let Some(form::Control::Edit { edit, .. }) = page.item(id).map(|i| &i.control) {
                let program = defaultspage::split_command(&self.want.terminal).0;
                self.want.terminal = defaultspage::join_command(&program, edit.text());
            }
            self.sync_apply();
            return Reply::redraw();
        }
        let Some(d) = self.defaults.as_mut() else {
            return Reply::redraw();
        };
        if id == defaultspage::FILTER {
            if let Some(form::Control::Edit { edit, .. }) = page.item(id).map(|i| &i.control) {
                d.set_filter(edit.text());
            }
            let keep = defaultspage::picked(&self.types, d).map(|t| t.mime.clone());
            defaultspage::fill_list(&mut self.types, d, keep.as_deref());
            self.types.top = 0;
            self.sync_apply();
            return Reply::redraw();
        }
        let row = page.combo_selected(id).unwrap_or(0);
        if id == defaultspage::TERMINAL {
            if let Some(t) = d.terminal_pick(row) {
                let args = defaultspage::split_command(&self.want.terminal).1;
                self.want.terminal = defaultspage::join_command(t, args);
            }
        } else if let Some(k) = defaultspage::KINDS.iter().find(|k| k.id == id) {
            d.pick(k, row);
        }
        self.refill_defaults();
        self.sync_apply();
        Reply::redraw()
    }

    pub(crate) fn restore_default(&mut self) -> Reply {
        let Some(d) = self.defaults.as_mut() else {
            return Reply::none();
        };
        let Some(mime) = defaultspage::picked(&self.types, d).map(|t| t.mime.clone()) else {
            return Reply::none();
        };
        d.set_row(&mime, None);
        self.refill_defaults();
        self.sync_apply();
        Reply::redraw()
    }

    /// Change...: the Open With chooser over the picked type, "Always use" ticked and fixed.
    pub(crate) fn open_chooser(&mut self) -> Reply {
        let Some(d) = &self.defaults else {
            return Reply::none();
        };
        let Some(t) = defaultspage::picked(&self.types, d) else {
            return Reply::none();
        };
        let apps = &d.apps;
        let current = d.current(&t.mime);
        let removed = |id: &reprisefs::apps::DesktopId| d.removed(&t.mime, id);
        let (recommended, others, default) =
            reprisefs::apps::chooser_groups(apps, Some(&t.mime), current, &removed);
        let listed: Vec<usize> = recommended.iter().chain(&others).copied().collect();
        let loaded = d.loaded_current(&t.mime);
        let twin = loaded.map(|l| reprisefs::apps::listed_as(apps, &listed, l, &removed));
        let stand_in = reprisefs::apps::StandIn::new(apps, loaded, twin);
        let names: std::collections::HashMap<usize, String> = (listed.iter().copied())
            .zip(reprisefs::apps::shown_names(apps, &listed))
            .collect();
        let program = |i: usize| Program {
            id: apps[i].id.to_string(),
            name: names[&i].clone(),
            icon: apps[i].icon.clone(),
            tell: apps[i].id.stem().into(),
        };
        let name = match &t.ext {
            Some(e) => format!("{} ({e})", t.description),
            None => t.description.clone(),
        };
        let mut ow = OpenWith::new(
            &name,
            recommended.into_iter().map(program).collect(),
            others.into_iter().map(program).collect(),
        );
        if let Some(i) = default {
            ow.select_id(apps[i].id.as_str());
        }
        ow.always = openwith::Check {
            on: true,
            enabled: false,
        };
        self.chooser = Some(Chooser {
            purpose: Choosing::Default(t.mime.clone()),
            stand_in,
            ow,
            input: ChooserInput::opened(false),
            icon: None,
            row_icons: Vec::new(),
            icons_due: true,
        });
        Reply::redraw_all()
    }

    /// The chooser fits its window's client, which the work area may hold shorter than the box.
    pub(crate) fn fit_chooser(&mut self, ctx: &Ctx) {
        if let Some(c) = self.chooser.as_mut() {
            c.ow.room = Some(ctx.size.1);
        }
    }

    pub(crate) fn chooser_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        self.fit_chooser(ctx);
        let dt = self.dialog_theme(&ctx.theme);
        let Some(c) = self.chooser.as_mut() else {
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => openwith::Event::Cancel,
            ev => {
                let lay =
                    c.ow.layout(&self.dialog_text, dt.fonts.size_px, (0, 0), &dt.controls());
                c.input.event(&mut c.ow, &lay, &ev, &ctx.theme.metrics)
            }
        };
        match out {
            openwith::Event::None => Reply::none(),
            openwith::Event::Browse => {
                let pick = match c.purpose {
                    Choosing::Default(_) => Pick::Program,
                    Choosing::Startup(_) => Pick::Autostart,
                };
                self.open_add(pick);
                Reply::redraw_all()
            }
            openwith::Event::Redraw => Reply::redraw(),
            openwith::Event::Cancel => {
                self.close_chooser();
                Reply::redraw_all()
            }
            openwith::Event::Choose { id, .. } => {
                let mime = match &c.purpose {
                    Choosing::Default(mime) => mime.clone(),
                    Choosing::Startup(files) => {
                        let path = files.iter().find(|(i, _)| *i == id).map(|f| f.1.clone());
                        self.close_chooser();
                        if let Some(path) = path {
                            let id = reprisefs::apps::DesktopId::from_file_name(&id);
                            self.add_startup(&path, id.as_ref());
                        }
                        self.sync_apply();
                        return Reply::redraw_all();
                    }
                };
                let id = (c.stand_in.as_ref())
                    .and_then(|s| s.picked(&id))
                    .map_or(id, |default| default.to_string());
                self.close_chooser();
                let dir = reprisefs::apps::user_applications_dir();
                let chosen = match self.defaults.as_mut() {
                    Some(d) => d.chosen(&id, &mime, dir.as_deref()),
                    None => Ok(id.clone()),
                };
                let id = match chosen {
                    Ok(id) => id,
                    Err(e) => {
                        log::warn!("no desktop entry for {id}: {e}");
                        self.fail(&tr!(
                            "defaultshost-cannot-use",
                            id = id.to_string(),
                            why = e.to_string()
                        ));
                        return Reply::redraw_all();
                    }
                };
                if let Some(d) = self.defaults.as_mut() {
                    d.set_row(&mime, Some(&id));
                }
                self.refill_defaults();
                self.sync_apply();
                Reply::redraw_all()
            }
        }
    }

    /// The chooser closes, and its Browse... file dialog with it.
    fn close_chooser(&mut self) {
        self.chooser = None;
        if matches!(self.add_for, Pick::Program | Pick::Autostart) {
            self.add = None;
        }
    }

    /// Browse... picked `path`: it joins the chooser's list, selected.
    pub(crate) fn browsed_program(&mut self, path: &std::path::Path) {
        let Some(c) = self.chooser.as_mut() else {
            return;
        };
        match repriseapp::openwith::program_pick(path) {
            Some(p) => {
                c.ow.add_program(p);
                c.icons_due = true;
            }
            None => log::warn!("{} is not UTF-8, cannot run it", path.display()),
        }
    }
}
