//! Editing the desktop icons: inline rename, the file clipboard and the keys on the icons.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use reprisefs::dropdata::Mark;
use reprisefs::itemmenu::Verb;
use reprisefs::names::Ending;
use reprisefs::ops;
use reprisefs::undo::{EntryId, Hold, SharedUndo, Undoable, item_id};
use reprisekit::gridstep::Step;
use reprisekit::selection::Mods;
use reprisekit::textedit::{EditKey, FieldPress};
use reprisekit::tr;
use smithay::input::keyboard::Keycode;

use crate::{
    clipboard::{FileClip, file_offers},
    compositor::State,
    desktop::{self, DesktopEntry, NotRenamed},
    desktopview::DesktopCommand::{self, Item},
    desktopview::aimed_in,
    dialog::Dialog,
    dragview::{DragSource, DropOp, DropTarget},
    fsjobs::Action,
    keys,
    menuview::Rows,
};

/// A path with an icon on the desktop pastes as that icon (Documents is a place, not a file), any
/// other as a file.
pub fn clip_sources(entries: &[DesktopEntry], paths: &[PathBuf]) -> Vec<DragSource> {
    paths
        .iter()
        .map(|p| match entries.iter().find(|e| e.path == *p) {
            Some(e) => DragSource::Icon {
                id: e.id(),
                path: e.path.clone(),
                name: e.shortcut_base().to_string(),
            },
            None => DragSource::File {
                path: p.clone(),
                name: p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            },
        })
        .collect()
}

/// A cut file that moved leaves `clip`, and a cut with nothing left is gone. A copy stays whole.
fn after_move(mut clip: FileClip, moved: &[PathBuf]) -> Option<FileClip> {
    if clip.cut {
        clip.paths.retain(|p| !moved.contains(p));
    }
    (!clip.paths.is_empty()).then_some(clip)
}

fn properties_row(menu: Rows<DesktopCommand>) -> Option<DesktopCommand> {
    menu.into_iter()
        .filter_map(|(_, c)| c)
        .find(|c| matches!(c, Item(Verb::Properties) | DesktopCommand::BinProperties))
}

/// For `DesktopView::rename_serial`.
static RENAMES: AtomicU64 = AtomicU64::new(0);

impl State {
    pub fn is_renaming(&self) -> bool {
        self.desktop.as_ref().is_some_and(|d| d.rename.is_some())
    }

    pub(crate) fn select_all_icons(&mut self) {
        if let Some(view) = self.desktop.as_mut() {
            view.selection.select_all(view.entries.len());
        }
        self.relayout_desktop();
    }

    /// By the icons' on-screen positions; a Shift range runs down the columns. The focus ring shows
    /// from now on.
    pub(crate) fn navigate(&mut self, dir: Step, mods: Mods) {
        self.filejobs.keep_selection();
        let Some(v) = self.desktop.as_mut() else {
            return;
        };
        v.focus_ring = true;
        if let Some(to) = desktop::move_free_selection(v.selection.focus, &v.cells, dir) {
            let order = desktop::free_order(&v.cells);
            v.selection.move_focus_in(&order, to, mods);
        }
        self.relayout_desktop();
    }

    /// Ctrl+Space; the first icon down the columns takes the focus when none has it.
    pub(crate) fn toggle_focused_icon(&mut self) {
        let Some(v) = self.desktop.as_mut() else {
            return;
        };
        v.focus_ring = true;
        if v.selection.focus.is_none() {
            v.selection.focus = desktop::free_order(&v.cells).first().copied();
        }
        if let Some(i) = v.selection.focus {
            let ctrl = Mods { ctrl: true, shift: false };
            v.selection.click(i, ctrl);
        }
        self.relayout_desktop();
    }

    /// Picks among the labels read down the columns, left to right ([`desktop::free_order`]).
    pub(crate) fn type_ahead_icon(&mut self, ch: char) {
        let Some(v) = self.desktop.as_mut() else {
            return;
        };
        let order = desktop::free_order(&v.cells);
        let mut shown = v.selection.clone();
        shown.reorder(&order);
        let labels = order.iter().map(|&i| v.entries[i].label.as_str());
        let Some(k) = v.typed.find_in(labels, &shown, ch) else {
            return;
        };
        self.filejobs.keep_selection();
        v.focus_ring = true;
        v.selection.set_only(Some(order[k]));
        self.relayout_desktop();
    }

    pub(crate) fn open_key_menu(&mut self, focus: Option<usize>) {
        let cell = focus.and_then(|i| Some((i, *self.desktop.as_ref()?.cells.get(i)?)));
        match cell {
            Some((i, c)) => self.open_icon_menu(i, (c.x + c.width / 2, c.y + c.height / 2)),
            None => {
                let area = self.desktop_area();
                self.open_desktop_menu((area.x, area.y));
            }
        }
        if !self.menus.is_empty() {
            self.enter_menu_keys();
            self.light_first_row(0);
        }
    }

    /// Alt+Enter: nothing for an icon whose menu has no Properties row.
    pub(crate) fn properties_key(&mut self, index: usize) {
        let Some(id) = self.desktop.as_ref().and_then(|d| d.entries.get(index)).map(|e| e.id())
        else {
            return;
        };
        if let Some(cmd) = self.icon_menu_rows(index).and_then(properties_row) {
            self.desktop_command(cmd, Some(id));
        }
    }

    /// As a right-drag "Create Shortcuts Here" onto the icon's own cell would: each takes the free
    /// cell nearest it.
    pub fn shortcuts_beside(&mut self, index: usize, sources: &[DragSource]) {
        let Some(cell) = self.desktop.as_ref().and_then(|v| v.cells.get(index)).copied() else {
            return;
        };
        if let Some(target) = self.desktop_drop_at(cell.x, cell.y) {
            self.perform_all(sources, &target, DropOp::Shortcut);
        }
    }

    /// With the other files of its selection, `index` first.
    pub fn copy_icons(&mut self, index: usize, cut: bool) {
        if self.desktop_locked() {
            return;
        }
        let paths = self.aimed_paths(index);
        if let Some(offers) = file_offers(&FileClip { paths, cut }) {
            self.clip_offer_each(offers, Mark::Host);
        }
    }

    /// Of the file icons a command at `index` takes: the selection around it.
    pub(crate) fn aimed_paths(&self, index: usize) -> Vec<std::path::PathBuf> {
        let Some(view) = self.desktop.as_ref() else {
            return Vec::new();
        };
        aimed_in(&view.entries, &self.selection_around(index), index, true)
            .into_iter()
            .map(|i| view.entries[i].path.clone())
            .collect()
    }

    /// As shell words ([`reprisefs::ops::shell_paths`]).
    pub(crate) fn copy_paths(&mut self, paths: &[std::path::PathBuf]) {
        if self.desktop_locked() || paths.is_empty() {
            return;
        }
        self.clip_copy(&reprisefs::ops::shell_paths(paths.iter().map(|p| p.as_path())));
    }

    /// From the first free cell at the top left; a cut icon already on the desktop keeps its cell.
    pub fn paste_on_desktop(&mut self) {
        let area = self.desktop_area();
        if let Some(target) = self.desktop_drop_at(area.x, area.y) {
            self.paste_onto(target, false, true);
        }
    }

    /// As a drop on `target` would; with `shortcut` each file gets a launcher instead. The files
    /// may come from a client, so they land once its pipe has closed.
    pub fn paste_files(&mut self, target: DropTarget, shortcut: bool) {
        self.paste_onto(target, shortcut, false);
    }

    /// With `keep_here`, cut files already in the desktop folder stay where they are.
    fn paste_onto(&mut self, target: DropTarget, shortcut: bool, keep_here: bool) {
        if self.desktop_locked() {
            return;
        }
        if !shortcut && !self.clip_has_files() && self.clip_has_image() {
            return self.paste_image(target);
        }
        self.at_paste(self.drop_dir(&target), move |state, into| {
            state.clip_files(move |state, clip| {
                state.paste_clip(clip, (&target, into), shortcut, keep_here)
            });
        });
    }

    /// [`State::at_click`] for a paste. A copy made while the folder was read is not what it meant.
    pub(crate) fn at_paste(
        &mut self,
        dir: Option<PathBuf>,
        then: impl FnOnce(&mut State, Option<ops::Target>) + Send + 'static,
    ) {
        let changes = self.clip.changes;
        self.at_click(dir, tr!("desk-paste"), move |state, into| {
            if state.clip.changes == changes {
                return then(state, into);
            }
            let text = tr!("desk-paste-clipboard-changed");
            state.open_dialog(Dialog::error(&tr!("desk-paste"), text));
        });
    }

    /// As a drop on the launcher would open them.
    pub fn paste_open(&mut self, app: reprisefs::apps::AppEntry) {
        if self.desktop_locked() {
            return;
        }
        self.clip_files(move |state, clip| state.open_files_in(app, clip.paths.clone()));
    }

    /// For a launcher, whose program is checked first ([`reprisefs::apps::launch_plan`]).
    pub fn open_files_in(&mut self, app: reprisefs::apps::AppEntry, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if let Some(image) = reprisefs::appimage::of_entry(&app) {
            let how = reprisefs::program::Confirm::on_open(self.config.confirm_scripts);
            let open = crate::dialog::InImage { image, docs: paths, recent: false };
            return self.open_in_image(open, how);
        }
        let terminal = self.config.terminal.clone();
        self.spawn_job(move || {
            let plan = reprisefs::apps::launch_plan(&app, &terminal);
            Box::new(move |state: &mut State| match plan {
                Ok(plan) => {
                    for argv in plan.open_argvs(&paths) {
                        state.spawn_app_activated(&argv, &plan.app_id(), plan.dir.as_deref());
                    }
                }
                Err(refused) => state.exec_refused(&refused),
            })
        });
    }

    /// A cut file leaves Reprise's clipboard only once it has moved, so a move that fails keeps it.
    /// A file gone since stays in, so the job says so.
    fn paste_clip(
        &mut self,
        clip: FileClip,
        (target, into): (&DropTarget, Option<ops::Target>),
        shortcut: bool,
        keep_here: bool,
    ) {
        let dir = self.desktop.as_ref().map(|v| v.dir.clone());
        let target = target.clone();
        // A clipboard file may sit on a mount that never answers.
        self.spawn_fs_action(Action::reads(tr!("desk-paste")), move |gate| {
            let looked = |dir: &PathBuf| crate::dragview::in_folder(clip.paths.clone(), dir);
            let found = gate.steps.over(|| dir.as_ref().map(looked)).unwrap_or_default();
            Box::new(move |state: &mut State| {
                state.paste_found(
                    clip.paths,
                    clip.cut,
                    &found,
                    (&target, into),
                    shortcut,
                    keep_here,
                )
            })
        });
    }

    /// `found`: what `paths` are on disk against the desktop folder.
    fn paste_found(
        &mut self,
        paths: Vec<PathBuf>,
        cut: bool,
        found: &crate::dragview::Found,
        (target, into): (&DropTarget, Option<ops::Target>),
        shortcut: bool,
        keep_here: bool,
    ) {
        let (kept, paths): (Vec<PathBuf>, Vec<PathBuf>) = (paths.into_iter())
            .partition(|p| keep_here && cut && !shortcut && found.here.contains(p));
        self.cut_moved(&kept);
        if paths.is_empty() {
            return;
        }
        let sources = match self.desktop.as_ref() {
            Some(view) => clip_sources(&view.entries, &paths),
            None => clip_sources(&[], &paths),
        };
        let op = match (shortcut, cut) {
            (true, _) => DropOp::Shortcut,
            (_, true) => DropOp::Move,
            (_, false) => DropOp::Copy,
        };
        self.put_all(&sources, target, into, op, found);
        if op == DropOp::Move && matches!(target, DropTarget::Desktop(_)) {
            let in_place: Vec<PathBuf> =
                paths.into_iter().filter(|p| found.here.contains(p)).collect();
            self.cut_moved(&in_place);
        }
    }

    /// Reprise's clipboard empties once none is left.
    pub fn cut_moved(&mut self, moved: &[PathBuf]) {
        let Some(clip) = self.own_file_clip() else {
            return;
        };
        let left = after_move(clip.clone(), moved);
        if left.as_ref() == Some(&clip) {
            return;
        }
        match left.as_ref().and_then(file_offers) {
            Some(offers) => self.clip_offer_each(offers, Mark::Host),
            None => self.clip_clear(),
        }
    }

    /// The Recycle Bin keeps its name.
    pub fn begin_rename(&mut self, index: usize) {
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        let Some(entry) = view.entries.get(index) else {
            return;
        };
        if entry.kind == desktop::Kind::RecycleBin {
            return;
        }
        view.rename = Some((
            index,
            desktop::rename_edit(
                entry,
                reprisefs::names::Extensions::hidden(self.config.folders.hide_extensions),
            ),
        ));
        view.rename_ext = entry.hidden_ext().to_string();
        view.rename_serial = RENAMES.fetch_add(1, Ordering::Relaxed);
        view.rename_press = FieldPress::default();
        view.rename_drop = None;
        view.selection.set_only(Some(index));
        self.filejobs.keep_selection();
        self.restart_caret();
        self.relayout_desktop();
    }

    pub(crate) fn rename_key(&mut self, code: Keycode, syms: &[u32]) {
        for &sym in syms {
            match sym {
                keys::KEY_Return | keys::KEY_KP_Enter | keys::KEY_Tab | keys::KEY_ISO_Left_Tab => {
                    return self.commit_rename();
                }
                keys::KEY_Escape => return self.cancel_rename(),
                _ => {}
            }
        }
        let keyboard = self.keyboard();
        let Some(key) = crate::editkeys::from_keyboard(&keyboard, self, code) else {
            return;
        };
        self.rename_edit(key);
    }

    /// Typed, or the input method's delete or commit.
    pub(crate) fn rename_edit(&mut self, key: EditKey) {
        let Some((_, edit)) = self.desktop.as_ref().and_then(|d| d.rename.as_ref()) else {
            return;
        };
        match key {
            EditKey::Paste => self.clip_edit_key(&key),
            EditKey::Copy | EditKey::Cut => {
                let text = edit.selected_text().to_string();
                self.clip_copy(&text);
            }
            _ => {}
        }
        if let Some((_, edit)) = self.desktop.as_mut().and_then(|d| d.rename.as_mut()) {
            edit.key(key);
        }
        self.restart_caret();
        self.relayout_desktop();
    }

    /// Layout coordinates. A press in the edit box moves the caret there, unless it is inside the
    /// selection, and `true` leaves the box to its edit menu; elsewhere [`Self::rename_press`]
    /// decides.
    pub fn rename_right_press(&mut self, lx: f64, ly: f64) -> bool {
        let Some(i) = self.rename_index_at(lx, ly) else {
            return false;
        };
        if let Some((_, edit)) = self.desktop.as_mut().and_then(|d| d.rename.as_mut()) {
            edit.press_for_menu(i);
        }
        self.restart_caret();
        self.relayout_desktop();
        true
    }

    /// Layout coordinates. In the edit box the primary selection pastes under the pointer;
    /// elsewhere `false`, and [`Self::rename_press`] decides.
    pub fn rename_middle_press(&mut self, lx: f64, ly: f64) -> bool {
        let Some(i) = self.rename_index_at(lx, ly) else {
            return false;
        };
        let Some(d) = self.desktop.as_mut() else {
            return false;
        };
        let serial = d.rename_serial;
        if let Some((_, edit)) = d.rename.as_mut() {
            edit.press_middle(i);
        }
        self.restart_caret();
        self.relayout_desktop();
        self.clip_paste_primary(crate::clipboard::PasteTarget::Rename(serial));
        true
    }

    /// Layout coordinates; None outside the edit box.
    fn rename_index_at(&self, lx: f64, ly: f64) -> Option<usize> {
        let b = self.rename_box()?;
        b.contains(lx, ly).then(|| b.index_at(&self.text, lx, ly))
    }

    /// Layout coordinates. In the edit box it moves the caret or selects a word and returns true so
    /// the caller can drag-select; elsewhere it commits the rename and returns false.
    pub fn rename_press(&mut self, lx: f64, ly: f64, time_msec: u32) -> bool {
        let Some(b) = self.rename_box() else {
            return false;
        };
        if !b.contains(lx, ly) {
            self.commit_rename();
            return false;
        }
        let i = b.index_at(&self.text, lx, ly);
        let theme = &self.config.theme;
        let shift = self.keyboard().modifier_state().shift;
        let click = theme.metrics.click(lx as i32, ly as i32, time_msec);
        let mut sweeps = false;
        if let Some(d) = self.desktop.as_mut()
            && let Some((_, edit)) = d.rename.as_mut()
        {
            d.rename_press.press(edit, i, click, shift);
            sweeps = d.rename_press.holding();
        }
        self.restart_caret();
        self.relayout_desktop();
        sweeps
    }

    /// The button is held since a press in the edit box; layout coordinates.
    pub fn drag_rename(&mut self, lx: f64, ly: f64) {
        let Some(b) = self.rename_box() else {
            return;
        };
        let i = b.index_at(&self.text, lx, ly);
        if let Some(d) = self.desktop.as_mut()
            && let Some((_, edit)) = d.rename.as_mut()
            && d.rename_press.motion(edit, i)
        {
            self.relayout_desktop();
        }
    }

    /// Only the first line.
    pub fn rename_paste(&mut self, text: &str) {
        let changed = self
            .desktop
            .as_mut()
            .and_then(|d| d.rename.as_mut())
            .is_some_and(|(_, edit)| edit.paste(text, &[]));
        if changed {
            self.relayout_desktop();
        }
    }

    /// Renames the file, rewrites a launcher's `Name=` or relabels a place, unless the name is
    /// empty or unchanged.
    pub fn commit_rename(&mut self) {
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        let Some((index, edit)) = view.rename.take() else {
            return;
        };
        self.stop_caret();
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        let typed = edit.text().trim().to_string();
        let ext = std::mem::take(&mut view.rename_ext);
        let Some(entry) = view.entries.get(index).cloned() else {
            self.relayout_desktop();
            return;
        };
        if let desktop::Kind::Place(place) = entry.kind {
            if desktop::rename_place(&mut view.system_names, place, &typed) {
                crate::state::save_system_names(&view.system_names);
                self.rescan_desktop();
            } else {
                self.relayout_desktop();
            }
            return;
        }
        // Untouched: a blank at an end of the name stays.
        let untouched = edit.text() == entry.label;
        if untouched || entry.label_is_name_key() && (typed.is_empty() || typed == entry.label) {
            self.relayout_desktop();
            return;
        }
        self.relayout_desktop();
        self.rename_entry(entry, typed, ext, false);
    }

    /// Once the question about its ending was answered.
    pub fn rename_desktop_file(&mut self, path: &Path, name: String) {
        let entries = self.desktop.as_ref().map(|v| v.entries.as_slice());
        let entry = entries.and_then(|e| e.iter().find(|e| e.path == path));
        if let Some(entry) = entry.cloned() {
            self.rename_entry(entry, name, String::new(), true);
        }
    }

    /// Opens the rename box again on `typed`, unless another is open. The desktop takes the
    /// keyboard for it: a key in a window would take the name as typed.
    pub fn retype_name(&mut self, path: &Path, typed: &str) {
        let Some(view) = self.desktop.as_ref().filter(|v| v.rename.is_none()) else {
            return;
        };
        let Some(i) = view.entries.iter().position(|e| e.path == path) else {
            return;
        };
        self.focus_desktop();
        self.begin_rename(i);
        if let Some((_, edit)) = self.desktop.as_mut().and_then(|v| v.rename.as_mut()) {
            *edit = reprisekit::textedit::TextEdit::rename(typed, true);
        }
        self.relayout_desktop();
    }

    /// `ext` is what the rename box left off. Asks first about a name of another type unless
    /// `sure`. The label shows the old name until the rename lands.
    fn rename_entry(
        &mut self,
        entry: DesktopEntry,
        mut typed: String,
        mut ext: String,
        sure: bool,
    ) {
        let history = self.desktop_history();
        let selected = self
            .desktop
            .as_ref()
            .is_some_and(|v| v.selection.single().is_some_and(|i| v.entries[i].path == entry.path));
        self.filejobs.renaming = selected.then(|| entry.path.clone());
        let asked = typed.clone();
        let action = Action::changes(tr!("dlg-edit-rename"), State::rescan_desktop);
        self.spawn_fs_action(action, move |gate| {
            if !sure && !entry.label_is_name_key() {
                match desktop::new_ending(&entry, &typed, &ext, &reprisefs::apps::mime_globs()) {
                    Ending::Stays => {}
                    Ending::PutOn(name) => (typed, ext) = (name, String::new()),
                    Ending::Changes(old) => {
                        return Box::new(move |state: &mut State| {
                            let name = format!("{typed}{ext}");
                            let ask = Dialog::ask_new_ending(entry.path, name, typed, &old);
                            state.open_dialog(ask);
                        });
                    }
                }
            }
            if !gate.change(&entry.path) {
                return Box::new(|_| {});
            }
            let done = if entry.label_is_name_key() {
                history.iter().for_each(SharedUndo::clear);
                // A launcher's or a link's label; the file keeps its name.
                (reprisefs::apps::set_launcher_name(&entry.path, &typed)).map(|()| None).map_err(
                    |e| NotRenamed {
                        why: tr!(
                            "dlg-edit-rename-failed",
                            name = entry.label.as_str(),
                            error = reprisekit::ioerr::why_ended(&e)
                        ),
                        name_refused: false,
                    },
                )
            } else {
                desktop::rename_file(&entry, &typed, &ext)
            };
            if let (Ok(Some(to)), Some(h)) = (&done, &history) {
                h.push(Undoable::Rename {
                    from: entry.path.clone(),
                    to: to.clone(),
                    id: item_id(to),
                });
            }
            Box::new(move |state: &mut State| match done {
                Ok(to) => {
                    if let Some((view, to)) = state.desktop.as_mut().zip(to) {
                        follow_rename(view, &entry.path, &to);
                        // A read that listed the new name first took the selection with the old.
                        if view.selection.is_empty()
                            && state.filejobs.renaming.take_if(|p| *p == entry.path).is_some()
                        {
                            let i = view.entries.iter().position(|e| e.path == to);
                            view.selection.set_only(i);
                        }
                    }
                    state.rescan_desktop();
                }
                Err(NotRenamed { why, name_refused }) => {
                    log::warn!("desktop: rename {}: {why}", entry.path.display());
                    // A window that took the keyboard meanwhile keeps it.
                    if name_refused && state.focused.is_none() {
                        state.retype_name(&entry.path, &asked);
                    }
                    state.open_dialog(Dialog::error(&tr!("dlg-edit-rename"), why));
                }
            })
        });
    }

    pub fn cancel_rename(&mut self) {
        if let Some(view) = self.desktop.as_mut() {
            view.rename = None;
        }
        self.stop_caret();
        self.relayout_desktop();
    }

    /// For a file action's thread, which pushes its entry or, for an action Undo cannot reverse,
    /// clears the history once the change starts.
    pub(crate) fn desktop_history(&self) -> Option<SharedUndo> {
        self.desktop.as_ref().map(|v| v.undos.clone())
    }

    /// Only while `entry` tops the session's undo history, or its Redo list with `redo`; one at a
    /// time in the whole session. Runs in Explorer, with its questions, progress and Cancel.
    pub fn undo_icons(&mut self, entry: EntryId, redo: bool) {
        if self.desktop_locked() || !self.config.desktop_icons {
            return;
        }
        let Some(view) = self.desktop.as_ref() else {
            return;
        };
        if view.undos.held_by_job() == Some(Hold::Rotate) {
            self.open_dialog(Dialog::error(&tr!("dlg-edit-error"), Hold::Rotate.why()));
            return;
        }
        if self.undo_job_running() {
            return;
        }
        let (dir, history) = (view.dir.clone(), view.undos.clone());
        // Off the loop: another process may hold the history's lock.
        let title = crate::filejobs::What::Undo { redo }.failure_title();
        self.spawn_fs_action(Action::reads(title), move |_| {
            let top = history.top_of(redo, |id, u| {
                let renamed = match u {
                    Undoable::Rename { from, to, .. } if from.parent() == Some(&dir) => {
                        Some((to.clone(), from.clone()))
                    }
                    _ => None,
                };
                (id == entry).then(|| (restored_in(u, &dir), renamed))
            });
            Box::new(move |state: &mut State| {
                if let Some((restored, renamed)) = top.flatten() {
                    state.undo_in_explorer(entry, redo, restored, renamed);
                }
            })
        });
    }
}

/// The icon goes on under the new name in its cell, also when a read has seen that name first and
/// parked the cell.
pub(crate) fn follow_rename(view: &mut crate::desktopview::DesktopView, from: &Path, to: &Path) {
    let (old, name) = (reprisefs::names::of(from), reprisefs::names::of(to));
    if let Some(e) = view.entries.iter_mut().find(|e| e.path == from) {
        (e.name, e.path) = (name.clone(), to.to_path_buf());
    }
    let cell = view.positions.remove(&old).or_else(|| view.parked.remove(&old));
    let screen = view.screens.remove(&old).or_else(|| view.parked_screens.remove(&old));
    view.positions.extend(cell.map(|c| (name.clone(), c)));
    view.screens.extend(screen.map(|s| (name, s)));
    view.save();
}

/// Of the items reversing `undo` puts back in `dir`.
fn restored_in(undo: &Undoable, dir: &Path) -> Vec<String> {
    (undo.restores().into_iter())
        .filter(|p| p.parent() == Some(dir))
        .map(reprisefs::names::of)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::tests::file;
    use crate::desktopview::{bin_menu, icon_menu, place_menu};
    use crate::harness::keys::*;
    use reprisefs::itemmenu::{Facts, Kind};

    #[test]
    fn a_cut_leaves_the_clipboard_only_once_it_moved() {
        let (a, b) = (PathBuf::from("/d/a"), PathBuf::from("/d/b"));
        let cut = FileClip { paths: vec![a.clone(), b.clone()], cut: true };
        assert_eq!(after_move(cut.clone(), &[]), Some(cut.clone()));
        assert_eq!(
            after_move(cut.clone(), std::slice::from_ref(&a)),
            Some(FileClip { paths: vec![b.clone()], cut: true })
        );
        assert_eq!(after_move(cut, &[a.clone(), b.clone()]), None);
        let copy = FileClip { paths: vec![a.clone()], cut: false };
        assert_eq!(after_move(copy.clone(), &[a]), Some(copy));
    }

    #[test]
    fn a_paste_drops_a_desktop_path_as_its_icon_and_any_other_as_a_file() {
        let docs = desktop::place("documents").unwrap();
        let docs_path = docs.path.clone();
        let entries = vec![docs, file("a.txt")];
        let paths =
            [PathBuf::from("/d/a.txt"), PathBuf::from("/elsewhere/b.txt"), docs_path.clone()];
        assert_eq!(
            clip_sources(&entries, &paths),
            vec![
                DragSource::Icon {
                    id: desktop::IconId::File("/d/a.txt".into()),
                    path: "/d/a.txt".into(),
                    name: "a.txt".into(),
                },
                DragSource::File { path: "/elsewhere/b.txt".into(), name: "b.txt".into() },
                DragSource::Icon {
                    id: desktop::IconId::System(desktop::Kind::Place(desktop::Place::Documents)),
                    path: docs_path,
                    name: "Documents".into(),
                },
            ]
        );
    }

    #[test]
    fn alt_enter_takes_the_properties_row_of_each_icon_menu() {
        use DesktopCommand::*;
        assert_eq!(
            properties_row(icon_menu(&Facts::new(Kind::File))),
            Some(Item(Verb::Properties))
        );
        assert_eq!(properties_row(bin_menu(false)), Some(BinProperties));
        assert_eq!(properties_row(place_menu(desktop::Place::Computer, false, None)), None);
        assert_eq!(
            properties_row(place_menu(desktop::Place::Documents, true, None)),
            Some(Item(Verb::Properties))
        );
        assert_eq!(
            properties_row(place_menu(desktop::Place::Home, true, None)),
            Some(Item(Verb::Properties))
        );
    }

    #[test]
    fn a_launcher_whose_name_cannot_be_written_says_why_in_an_error_box() {
        use std::os::unix::fs::PermissionsExt;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        let desk = crate::harness::scratch_dir("launcher-rename-refused");
        let launcher = desk.join("app.desktop");
        let text = "[Desktop Entry]\nType=Application\nName=App\nExec=true\n";
        std::fs::write(&launcher, text).unwrap();
        crate::harness::trust_launcher(&launcher);
        crate::desktopview::create(&mut h.state, desk.clone(), Default::default(), None);
        h.state.rescan_desktop();
        let listed = |s: &State| {
            (s.desktop.as_ref().unwrap().entries.iter()).position(|e| e.path == launcher)
        };
        h.until("the launcher listed", |s| listed(s).is_some());
        let i = listed(&h.state).unwrap();
        assert!(h.state.desktop.as_ref().unwrap().entries[i].label_is_name_key());
        std::fs::set_permissions(&desk, std::fs::Permissions::from_mode(0o555)).unwrap();
        h.state.begin_rename(i);
        h.state.rename_paste("Renamed");
        h.state.commit_rename();
        h.until("the error box", |s| {
            (s.dialogs.views.last()).is_some_and(|v| v.dialog.title == "Rename")
        });
        std::fs::set_permissions(&desk, std::fs::Permissions::from_mode(0o755)).unwrap();
        let shown = &h.state.dialogs.views.last().unwrap().dialog;
        assert!(shown.text.starts_with("Cannot rename App: "), "{}", shown.text);
        assert_eq!(std::fs::read_to_string(&launcher).unwrap(), text);
    }

    fn keyed(s: &State) -> bool {
        s.desktop.as_ref().unwrap().rename_keyed
    }

    /// One file on a desktop in `folder` of the scratch dir, renamed by keyboard.
    fn rename_on_desktop(h: &mut crate::harness::Harness, folder: &str) {
        let desk = crate::harness::scratch_dir(folder);
        std::fs::write(desk.join("a.txt"), "").unwrap();
        crate::desktopview::create(&mut h.state, desk, Default::default(), None);
        h.state.rescan_desktop();
        h.until("the file listed", |s| s.desktop.as_ref().is_some_and(|d| !d.entries.is_empty()));
        h.state.begin_rename(0);
        h.until("drawn with the keyboard", keyed);
    }

    #[test]
    fn a_window_that_comes_up_by_itself_leaves_the_keyboard_with_the_field_typed_into() {
        use crate::harness::{Harness, TestClient};
        const PROGRAM: i32 = i32::MAX - 651;
        let marked = &*reprisebus::tagmark::UNASKED.onto("prompt");
        let nothing: fn(&mut Harness, &mut TestClient) = |_, _| {};
        let name_box = |h: &mut Harness, _: &mut TestClient| rename_on_desktop(h, "over-a-name");
        let run_box = |h: &mut Harness, _: &mut TestClient| {
            h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        };
        let field = |h: &mut Harness, c: &mut TestClient| {
            h.map_toplevel(c, "test.field", 300, 200);
            let i = c.text_input();
            h.roundtrip(c);
            c.side.text_inputs[i].enable();
            c.side.text_inputs[i].commit();
            h.roundtrip(c);
        };
        for (what, open, started, tag, takes) in [
            ("nothing", nothing, true, marked, true),
            ("nothing", nothing, false, "", true),
            ("a name box", name_box, true, "prompt", true),
            ("a name box", name_box, true, marked, false),
            ("a name box", name_box, false, "", false),
            ("the Run box", run_box, true, "prompt", true),
            ("the Run box", run_box, true, marked, false),
            ("its own field", field, false, "prompt", true),
            ("its own field", field, false, marked, false),
        ] {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            crate::fsjobs::setup(&mut h.state);
            let mut c = h.connect_as(PROGRAM);
            open(&mut h, &mut c);
            if started {
                crate::mapfocus::grant(PROGRAM, h.state.turns.count());
            }
            let w = h.map_dialog(&mut c, "test.progress", None, tag, (300, 150));
            let took = h.state.focused == Some(w.id);
            assert_eq!(took, takes, "{what}, started {started}, tag {tag:?}");
        }
    }

    #[test]
    fn a_renamed_icon_stays_selected_under_its_new_name_and_f2_renames_it_again() {
        const F2: u32 = 60;
        for read_first in [false, true] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            h.state.focus_desktop();
            let desk = crate::harness::scratch_dir("rename-keeps-selection");
            std::fs::write(desk.join("a.txt"), "").unwrap();
            crate::desktopview::create(&mut h.state, desk.clone(), Default::default(), None);
            h.state.rescan_desktop();
            let listed = |s: &State, name: &str| {
                let mut entries = s.desktop.as_ref().unwrap().entries.iter();
                entries.position(|e| e.name == name && e.label.starts_with(&name[..1]))
            };
            h.state.place_icon("a.txt", (3, 3).into());
            std::fs::write(desk.join("a.txt"), "saved since the listing").unwrap();
            crate::fsjobs::setup(&mut h.state);
            h.state.begin_rename(listed(&h.state, "a.txt").unwrap());
            h.state.rename_paste("b");
            h.state.commit_rename();
            if read_first {
                while !desk.join("b.txt").exists() {
                    std::thread::yield_now();
                }
                // Without its threads the read lands before the rename's answer.
                let threads = std::mem::take(&mut h.state.fsjobs);
                h.state.rescan_desktop();
                h.state.fsjobs = threads;
                assert_eq!(listed(&h.state, "a.txt"), None);
            }
            h.until("b.txt in its cell", |s| {
                let cell = s.desktop.as_ref().unwrap().positions.get("b.txt");
                listed(s, "b.txt").is_some() && cell == Some(&(3, 3))
            });
            let i = listed(&h.state, "b.txt").unwrap();
            let view = h.state.desktop.as_ref().unwrap();
            assert_eq!(view.selection.set, [i].into(), "read first: {read_first}");
            assert_eq!(view.selection.focus, Some(i), "read first: {read_first}");
            h.tap_key(F2);
            let renaming = h.state.desktop.as_ref().unwrap().rename.as_ref().map(|r| r.0);
            assert_eq!(renaming, Some(i), "F2 renames b.txt again");
        }
    }

    #[test]
    fn a_refused_name_comes_back_in_its_box_unless_a_window_took_the_keyboard() {
        const SLASH: u32 = 53;
        let (mut h, _c, _) = crate::harness::Harness::new().screen_and_window("test.a", 300, 200);
        h.dispatch();
        let window = h.state.focused.expect("the window has the keyboard");
        h.state.focus_desktop();
        rename_on_desktop(&mut h, "rename-refused");
        let view = h.state.desktop.as_ref().unwrap();
        let desk = view.dir.clone();
        // The places come first.
        let file = view.entries.iter().position(|e| e.name == "a.txt").unwrap();
        h.state.begin_rename(file);
        for taken in ["bb", "bb.txt"] {
            std::fs::write(desk.join(taken), "").unwrap();
        }
        let tap = |h: &mut crate::harness::Harness, code| {
            h.tap_key(code);
        };
        let box_text = |s: &State| {
            let (_, edit) = s.desktop.as_ref().unwrap().rename.as_ref()?;
            Some((edit.text().to_string(), edit.selected_text().to_string()))
        };
        for (typed, keys) in [("bb", [KEY_B, KEY_B, KEY_TAB]), ("b/", [KEY_B, SLASH, KEY_ENTER])] {
            h.state.rename_edit(EditKey::SelectAll);
            for k in keys {
                tap(&mut h, k);
            }
            assert_eq!(h.state.dialogs.views.len(), 1, "{typed}: the box that says why");
            tap(&mut h, KEY_ENTER);
            assert_eq!(h.state.dialogs.views.len(), 0, "{typed}");
            assert_eq!(box_text(&h.state), Some((typed.into(), typed.into())));
        }
        h.state.focus_window(window);
        h.state.commit_rename();
        assert_eq!(h.state.dialogs.views.len(), 1);
        assert_eq!(box_text(&h.state), None);
        assert!(desk.join("a.txt").exists());
    }

    #[test]
    fn a_waiting_rename_box_redraws_without_the_keyboard_under_the_launcher_or_a_dialog() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        rename_on_desktop(&mut h, "rename-keyboard");
        h.state.toggle_launcher();
        h.until("drawn without it under the launcher", |s| !keyed(s));
        h.state.toggle_launcher();
        h.until("drawn with it once the launcher closes", keyed);
        let leave = crate::console::leave_offered(&h.state);
        h.state.open_dialog(crate::dialog::Dialog::log_off(leave));
        h.until("drawn without it under a dialog", |s| !keyed(s));
        assert!(h.state.is_renaming());
    }

    #[test]
    fn the_switcher_unlights_a_rename_until_it_closes_and_the_rename_edit_menu_keeps_it_lit() {
        let (mut h, mut c, _) =
            crate::harness::Harness::new().screen_and_window("test.a", 300, 200);
        h.map_toplevel(&mut c, "test.b", 300, 200);
        h.dispatch();
        h.state.focus_desktop();
        rename_on_desktop(&mut h, "rename-switcher");

        h.key(KEY_LEFTALT, true);
        h.tap_key(KEY_TAB);
        assert!(h.state.switcher.is_open());
        h.until("drawn without the keyboard under the switcher", |s| !keyed(s));
        h.tap_key(KEY_ESC);
        h.key(KEY_LEFTALT, false);
        assert!(!h.state.switcher.is_open());
        h.until("drawn with it once the switcher closes unpicked", keyed);

        assert!(h.state.open_edit_menu(Some((10, 10))));
        h.dispatch();
        assert!(keyed(&h.state));
        h.state.close_menu();

        h.key(KEY_LEFTALT, true);
        h.tap_key(KEY_TAB);
        h.key(KEY_LEFTALT, false);
        assert!(h.state.focused.is_some(), "the release picks a window");
        h.until("drawn without the keyboard under the window", |s| !keyed(s));
        assert!(h.state.is_renaming(), "the rename waits for the next press");
    }

    #[test]
    fn a_flyout_over_a_rename_takes_its_escape_and_gives_the_keyboard_back_to_the_rename() {
        let tap = |h: &mut crate::harness::Harness, code| {
            h.tap_key(code);
        };
        let typed = |s: &State| {
            let (_, edit) = s.desktop.as_ref().unwrap().rename.as_ref().unwrap();
            edit.text().to_string()
        };
        let (mut h, _c, _) = crate::harness::Harness::new().screen_and_window("test.a", 300, 200);
        h.dispatch();
        h.state.focus_desktop();
        rename_on_desktop(&mut h, "rename-flyout");
        tap(&mut h, KEY_A);
        tap(&mut h, KEY_B);
        assert_eq!(typed(&h.state), "ab");

        let mut applet = h.connect();
        h.map_flyout(&mut applet);
        h.until("drawn without the keyboard under the flyout", |s| !keyed(s));
        tap(&mut h, KEY_ESC);
        assert!(h.state.is_renaming(), "the flyout's Esc leaves the rename open");
        applet.hang_up();
        h.dispatch();
        assert!(h.state.layers_shell.surfaces.is_empty());
        assert!(h.state.focused.is_none());
        let held = h.state.keyboard().current_focus();
        assert!(held.is_none(), "the desktop holds the keyboard");
        h.until("drawn with it once the flyout goes", keyed);
        assert_eq!(typed(&h.state), "ab");
        tap(&mut h, KEY_A);
        assert_eq!(typed(&h.state), "aba");
    }
}
