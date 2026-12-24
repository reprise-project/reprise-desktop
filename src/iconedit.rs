//! Editing the desktop icons: inline rename, the file clipboard (Cut, Copy, Paste, Paste Shortcut) and the
//! keys on the icons. Delete and Properties go through `desktopfiles`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use reprisefs::dropdata::Mark;
use reprisefs::names::Ending;
use reprisefs::undo::{EntryId, Hold, NoBin, SharedUndo, Undoable, file_id};
use reprisekit::selection::Mods;
use reprisekit::textedit::EditKey;
use reprisekit::tr;
use smithay::input::keyboard::Keycode;

use crate::{
    clipboard::{FileClip, file_offers},
    compositor::State,
    desktop::{self, DesktopEntry, IconMove},
    desktopview::{DesktopCommand, aimed_in},
    dialog::Dialog,
    dragview::{DragSource, DropOp, DropTarget},
    fsjobs::Action,
    keys,
};

/// What a Paste of `paths` drops: a path with an icon on the desktop as
/// that icon (Documents is a place, not a file), any other as a file
/// named after itself.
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
                name: p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            },
        })
        .collect()
}

/// What is left of clipboard `clip` once `moved` went elsewhere: a cut
/// file that moved leaves it, and a cut with nothing left is gone. A
/// copy stays whole.
fn after_move(mut clip: FileClip, moved: &[PathBuf]) -> Option<FileClip> {
    if clip.cut {
        clip.paths.retain(|p| !moved.contains(p));
    }
    (!clip.paths.is_empty()).then_some(clip)
}

pub fn properties_row(commands: &[Option<DesktopCommand>]) -> Option<DesktopCommand> {
    use DesktopCommand::*;
    commands
        .iter()
        .flatten()
        .find(|c| matches!(c, IconProperties | BinProperties))
        .cloned()
}

/// Counts renames for the whole run: `DesktopView::rename_serial`.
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

    /// Move the icon focus with an arrow (or Home/End) by the icons' on-screen positions, `mods`
    /// deciding the selection as in Explorer's list, a Shift range running down the columns; the
    /// focus ring shows from now on.
    pub(crate) fn navigate(&mut self, dir: IconMove, mods: Mods) {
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

    /// Ctrl+Space: the focused icon joins or leaves the selection, the first icon down the columns
    /// taking the focus when none has it.
    pub(crate) fn toggle_focused_icon(&mut self) {
        let Some(v) = self.desktop.as_mut() else {
            return;
        };
        v.focus_ring = true;
        if v.selection.focus.is_none() {
            v.selection.focus = desktop::free_order(&v.cells).first().copied();
        }
        if let Some(i) = v.selection.focus {
            let ctrl = Mods {
                ctrl: true,
                shift: false,
            };
            v.selection.click(i, ctrl);
        }
        self.relayout_desktop();
    }

    /// A letter typed on the icons: the icon [`TypeAhead::find_in`] picks among the labels, read
    /// down the columns left to right ([`desktop::free_order`]), becomes the selection.
    ///
    /// [`TypeAhead::find_in`]: reprisekit::selection::TypeAhead::find_in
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

    /// Alt+Enter on icon `index`: what its menu's Properties row does. An
    /// icon whose menu has no Properties row does nothing.
    pub(crate) fn properties_key(&mut self, index: usize) {
        let Some(id) = self
            .desktop
            .as_ref()
            .and_then(|d| d.entries.get(index))
            .map(|e| e.id())
        else {
            return;
        };
        let Some((_, commands)) = self.icon_menu_rows(index) else {
            return;
        };
        if let Some(cmd) = properties_row(&commands) {
            self.desktop_command(cmd, Some(id));
        }
    }

    /// Put a launcher for each of `sources` on the desktop, as a right-drag
    /// "Create Shortcuts Here" onto icon `index`'s own cell would: each takes
    /// the free cell nearest its icon.
    pub fn shortcuts_beside(&mut self, index: usize, sources: &[DragSource]) {
        let Some(cell) = self
            .desktop
            .as_ref()
            .and_then(|v| v.cells.get(index))
            .copied()
        else {
            return;
        };
        if let Some(target) = self.desktop_drop_at(cell.x, cell.y) {
            self.perform_all(sources, &target, DropOp::Shortcut);
        }
    }

    /// Cut or Copy aimed at icon `index`: its file and the other files of
    /// its selection go on the clipboard, `index` first.
    pub fn copy_icons(&mut self, index: usize, cut: bool) {
        if self.desktop_locked() {
            return;
        }
        let set = self.selection_around(index);
        let Some(view) = self.desktop.as_ref() else {
            return;
        };
        let paths = aimed_in(&view.entries, &set, index, true)
            .into_iter()
            .map(|i| view.entries[i].path.clone())
            .collect();
        if let Some(offers) = file_offers(&FileClip { paths, cut }) {
            self.clip_offer_each(offers, Mark::Host);
        }
    }

    /// The paths of the file icons a command at `index` takes: the selection around it.
    pub(crate) fn aimed_paths(&self, index: usize) -> Vec<std::path::PathBuf> {
        let Some(view) = self.desktop.as_ref() else {
            return Vec::new();
        };
        aimed_in(&view.entries, &self.selection_around(index), index, true)
            .into_iter()
            .map(|i| view.entries[i].path.clone())
            .collect()
    }

    /// Copy as Path: `paths` on the clipboard as shell words ([`reprisefs::ops::shell_paths`]).
    pub(crate) fn copy_paths(&mut self, paths: &[std::path::PathBuf]) {
        if self.desktop_locked() || paths.is_empty() {
            return;
        }
        self.clip_copy(&reprisefs::ops::shell_paths(
            paths.iter().map(|p| p.as_path()),
        ));
    }

    /// Ctrl+V on the desktop: the clipboard's files land from the first free
    /// cell at the top left, and a cut icon already on the desktop keeps its cell.
    pub fn paste_on_desktop(&mut self) {
        let area = self.desktop_area();
        if let Some(target) = self.desktop_drop_at(area.x, area.y) {
            self.paste_onto(target, false, true);
        }
    }

    /// Paste the clipboard's files onto `target` as a drop there would:
    /// cut files move, copied ones are copied, and with `shortcut` each
    /// gets a launcher instead. The files may come from a client, so they
    /// land once its pipe has closed.
    pub fn paste_files(&mut self, target: DropTarget, shortcut: bool) {
        self.paste_onto(target, shortcut, false);
    }

    /// [`Self::paste_files`]; with `keep_here`, cut files already in the
    /// desktop folder stay where they are.
    fn paste_onto(&mut self, target: DropTarget, shortcut: bool, keep_here: bool) {
        if self.desktop_locked() {
            return;
        }
        if !shortcut && !self.clip_has_files() && self.clip_has_image() {
            return self.paste_image(target);
        }
        self.clip_files(move |state, clip| state.paste_clip(clip, &target, shortcut, keep_here));
    }

    /// Paste on a launcher: the clipboard's files open in `app`, as Open With would open them.
    pub fn paste_open(&mut self, app: reprisefs::apps::AppEntry) {
        if self.desktop_locked() {
            return;
        }
        self.clip_files(move |state, clip| state.open_files_in(app, clip.paths.clone()));
    }

    /// `paths` open in launcher `app`'s program, as Open With would open them.
    pub fn open_files_in(&mut self, app: reprisefs::apps::AppEntry, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if let Some(image) = reprisefs::appimage::of_entry(&app) {
            let how = reprisefs::program::Confirm::on_open(self.config.confirm_scripts);
            let open = crate::dialog::InImage {
                image,
                docs: paths,
                recent: false,
            };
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

    /// [`Self::paste_files`] once the files are known. A cut file leaves
    /// Reprise's clipboard once it has moved ([`Self::cut_moved`]), so a
    /// move that fails keeps it. A file gone since it was cut or copied is
    /// skipped.
    fn paste_clip(&mut self, clip: FileClip, target: &DropTarget, shortcut: bool, keep_here: bool) {
        let dir = self.desktop.as_ref().map(|v| v.dir.clone());
        let target = target.clone();
        // A clipboard file may sit on a mount that never answers.
        self.spawn_fs_action(Action::reads(tr!("dlg-edit-paste")), move |_| {
            let paths: Vec<PathBuf> = clip.paths.iter().filter(|p| p.exists()).cloned().collect();
            let found = match &dir {
                Some(dir) => crate::dragview::in_folder(paths.clone(), dir),
                None => Default::default(),
            };
            Box::new(move |state: &mut State| {
                state.paste_found(paths, clip.cut, &found, &target, shortcut, keep_here)
            })
        });
    }

    /// [`Self::paste_clip`] once `paths` holds the clipboard's files that still exist and `found`
    /// what they are on disk against the desktop folder.
    fn paste_found(
        &mut self,
        paths: Vec<PathBuf>,
        cut: bool,
        found: &crate::dragview::Found,
        target: &DropTarget,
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
        self.put_all(&sources, target, op, found);
        if op == DropOp::Move && matches!(target, DropTarget::Desktop(_)) {
            let in_place: Vec<PathBuf> = paths
                .into_iter()
                .filter(|p| found.here.contains(p))
                .collect();
            self.cut_moved(&in_place);
        }
    }

    /// Cut files a move just took elsewhere (`moved`) leave Reprise's
    /// clipboard; it empties once none is left.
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

    /// Begin renaming icon `index`: its label becomes an editable box
    /// holding the current name (`desktop::rename_edit`). The Recycle Bin keeps its name.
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
        view.rename_clicks.reset();
        view.rename_drop = None;
        view.selection.set_only(Some(index));
        self.restart_caret();
        self.relayout_desktop();
    }

    /// A key during an inline rename, whose keysyms are `syms`: Enter
    /// renames the file, Escape abandons the edit, anything else edits the
    /// name (`textedit`).
    pub(crate) fn rename_key(&mut self, code: Keycode, syms: &[u32]) {
        for &sym in syms {
            match sym {
                keys::KEY_Return | keys::KEY_KP_Enter => return self.commit_rename(),
                keys::KEY_Escape => return self.cancel_rename(),
                _ => {}
            }
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let Some(key) = crate::editkeys::from_keyboard(&keyboard, self, code) else {
            return;
        };
        self.rename_edit(key);
    }

    /// An editing key for the rename in progress: typed, or the input
    /// method's delete or commit.
    pub(crate) fn rename_edit(&mut self, key: EditKey) {
        if matches!(&key, EditKey::Insert(s) if s.contains('/')) {
            return;
        }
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

    /// A right press at layout (`lx`, `ly`) during a rename: inside the edit box the caret moves
    /// under the pointer unless the press is inside the selection, and `true` leaves the box to
    /// its edit menu; elsewhere `rename_press` decides.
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

    /// A middle press at layout (`lx`, `ly`) during a rename: inside the edit box the caret moves
    /// under the pointer and the primary selection's text pastes there; elsewhere `false`, and
    /// `rename_press` decides.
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

    /// The rename's text index under layout (`lx`, `ly`), when that is inside its edit box.
    fn rename_index_at(&self, lx: f64, ly: f64) -> Option<usize> {
        let b = self.rename_box()?;
        b.contains(lx, ly).then(|| b.index_at(&self.text, lx, ly))
    }

    /// A left press at layout (`lx`, `ly`) while a rename is in progress:
    /// inside the edit box it puts the caret under the pointer (Shift
    /// extends) or selects the word on a double click, and returns true so
    /// the caller can drag-select; elsewhere it commits the rename and
    /// returns false. False when nothing is being renamed.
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
        let shift = self
            .seat
            .get_keyboard()
            .is_some_and(|k| k.modifier_state().shift);
        let click = theme.metrics.click(lx as i32, ly as i32, time_msec);
        let mut double = false;
        if let Some(d) = self.desktop.as_mut() {
            double = d.rename_clicks.press((), click);
            if let Some((_, edit)) = d.rename.as_mut() {
                if double {
                    edit.select_word_at(i);
                } else {
                    edit.place(i, shift);
                }
            }
        }
        self.restart_caret();
        self.relayout_desktop();
        !double
    }

    /// The pointer, held since a press in the edit box, is at layout
    /// (`lx`, `ly`): extend the selection to the char under it.
    pub fn drag_rename(&mut self, lx: f64, ly: f64) {
        let Some(b) = self.rename_box() else {
            return;
        };
        let i = b.index_at(&self.text, lx, ly);
        if let Some((_, edit)) = self.desktop.as_mut().and_then(|d| d.rename.as_mut())
            && edit.place(i, true)
        {
            self.relayout_desktop();
        }
    }

    /// Clipboard text for the rename box (Ctrl+V's answer): its first line,
    /// without any `/`.
    pub fn rename_paste(&mut self, text: &str) {
        let changed = self
            .desktop
            .as_mut()
            .and_then(|d| d.rename.as_mut())
            .is_some_and(|(_, edit)| edit.paste(text, &['/']));
        if changed {
            self.relayout_desktop();
        }
    }

    /// Finish a rename: rename the file to the edited name
    /// (`desktop::rename_file`), rewrite a launcher's `Name=`, or relabel a
    /// place, unless the name is empty or unchanged. The file work runs in a file job; a name the
    /// file system refuses leaves the file as it was and an error box says why.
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
        if entry.label_is_name_key() && (typed.is_empty() || typed == entry.label) {
            self.relayout_desktop();
            return;
        }
        self.relayout_desktop();
        self.rename_entry(entry, typed, ext, false);
    }

    /// The desktop file at `path`, if it is still there, takes `name`, as the question about its
    /// ending was answered.
    pub fn rename_desktop_file(&mut self, path: &Path, name: String) {
        let entries = self.desktop.as_ref().map(|v| v.entries.as_slice());
        let entry = entries.and_then(|e| e.iter().find(|e| e.path == path));
        if let Some(entry) = entry.cloned() {
            self.rename_entry(entry, name, String::new(), true);
        }
    }

    /// Opens the rename box of the desktop file at `path` again on `typed`, unless another is open.
    /// The desktop takes the keyboard for it: a key in a window would take the name as typed.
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

    /// Renames `entry` to `typed` plus `ext`, which its rename box left off, asking first about a
    /// name of another type unless `sure`. The file may sit on a mount that never answers: the
    /// label shows the old name until the rename lands.
    fn rename_entry(
        &mut self,
        entry: DesktopEntry,
        mut typed: String,
        mut ext: String,
        sure: bool,
    ) {
        let history = self.desktop_history();
        let action = Action::changes(tr!("dlg-edit-rename"), State::rescan_desktop)
            .on_give_up(|state, _| state.desktop_rename_ended());
        self.desktop_rename_started();
        let spawned = self.spawn_fs_action(action, move |gate| {
            if !sure && !entry.label_is_name_key() {
                match desktop::new_ending(&entry, &typed, &ext, &reprisefs::apps::mime_globs()) {
                    Ending::Stays => {}
                    Ending::PutOn(name) => (typed, ext) = (name, String::new()),
                    Ending::Changes(old) => {
                        return Box::new(move |state: &mut State| {
                            let name = format!("{typed}{ext}");
                            let ask = Dialog::ask_new_ending(entry.path, name, typed, &old);
                            RenameEnds(state).open_dialog(ask);
                        });
                    }
                }
            }
            if !gate.change(&entry.path) {
                return Box::new(|_| {});
            }
            let done = if entry.label_is_name_key() {
                history.iter().for_each(SharedUndo::clear);
                // A launcher's or a link's label is its `Name=`; the file keeps its name.
                (reprisefs::apps::set_launcher_name(&entry.path, &typed))
                    .map(|()| None)
                    .map_err(|e| {
                        tr!(
                            "dlg-edit-rename-failed",
                            name = entry.label.as_str(),
                            error = e.to_string()
                        )
                    })
            } else {
                desktop::rename_file(&entry, &typed, &ext)
            };
            if let (Ok(Some(to)), Some(h)) = (&done, &history) {
                h.push(Undoable::Rename {
                    from: entry.path.clone(),
                    to: to.clone(),
                    id: file_id(to),
                });
            }
            Box::new(move |state: &mut State| {
                let mut state = RenameEnds(state);
                match done {
                    Ok(Some(to)) => state.renamed(&entry.path, &to),
                    Ok(None) => state.rescan_desktop(),
                    Err(text) => {
                        log::warn!("desktop: rename {}: {text}", entry.path.display());
                        state.open_dialog(crate::dialog::Dialog::error(
                            &tr!("dlg-edit-rename"),
                            text,
                        ));
                    }
                }
            })
        });
        if !spawned {
            self.desktop_rename_ended();
        }
    }

    pub fn cancel_rename(&mut self) {
        if let Some(view) = self.desktop.as_mut() {
            view.rename = None;
        }
        self.stop_caret();
        self.relayout_desktop();
    }

    /// A desktop file was renamed on disk by an inline rename: [`follow_rename`], then the desktop
    /// rescans.
    pub fn renamed(&mut self, from: &Path, to: &Path) {
        if let Some(view) = self.desktop.as_mut() {
            follow_rename(view, from, to);
        }
        self.rescan_desktop();
    }

    /// The session's undo history for a desktop file action's thread, which pushes the action's
    /// entry or, for one Undo cannot reverse, clears it once the change starts.
    pub(crate) fn desktop_history(&self) -> Option<SharedUndo> {
        self.desktop.as_ref().map(|v| v.undos.clone())
    }

    /// Whether a desktop Undo runs, on a file action or in Explorer, or a desktop Rotate does.
    pub(crate) fn desktop_undoing(&self) -> bool {
        self.desktop.as_ref().is_some_and(|v| v.undoing) || self.undo_job_running()
    }

    /// Ctrl+Z on the desktop: [`State::undo_icons`] of the entry the history's head names.
    pub fn undo_icons_head(&mut self) {
        if let Some((entry, _)) = self.desktop.as_ref().and_then(|v| v.undos.head()) {
            self.undo_icons(entry);
        }
    }

    /// The desktop menu's Undo row: `entry`, provided it is still the top entry of the session's
    /// undo history, is reversed, one undo at a time in the whole session and only while the
    /// desktop shows its files. The history is read on a file action, off the loop. A rename or
    /// New of the desktop's own items is instant and runs on that action, where the entry is
    /// taken, reversed and put back; what a failure leaves undone goes back on the stack and an
    /// error box says why, and an item its Recycle Bin refuses asks to be deleted for good
    /// ([`Dialog::ask_undo_erase`]). Anything else runs in Explorer
    /// ([`State::undo_in_explorer`]), with its progress and Cancel. Undo stays greyed while a
    /// reversal that outlived its deadline holds the history, and while pictures rotate in Explorer a
    /// box says so. Asked while one of the desktop's own
    /// renames has not landed, it waits for the last to land ([`DesktopView::queued_undo`]).
    pub fn undo_icons(&mut self, entry: EntryId) {
        self.undo_desktop(entry, false);
    }

    /// The erase question's Yes: `entry` is undone again, erasing what the bin refused, provided
    /// it is still the top entry.
    pub fn undo_icons_erasing(&mut self, entry: EntryId) {
        self.undo_desktop(entry, true);
    }

    fn undo_desktop(&mut self, entry: EntryId, erase: bool) {
        if self.desktop_locked() || !self.config.desktop_icons {
            return;
        }
        let held = self.desktop.as_ref().and_then(|v| v.undos.held_by_job());
        if held == Some(Hold::Rotate)
            && let Some(why) = Hold::Rotate.why()
        {
            self.open_dialog(Dialog::error(&tr!("dlg-edit-error"), why));
            return;
        }
        if self.desktop_undoing() {
            return;
        }
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        if view.renaming > 0 {
            view.queued_undo = Some((entry, erase));
            return;
        }
        let dir = view.dir.clone();
        view.undoing = true;
        let history = view.undos.clone();
        let late = |state: &mut State| {
            state.undo_ended();
            state.rescan_desktop();
        };
        // A give-up past `Gate::change` keeps Undo greyed: the work may still hold the history.
        let gave_up = |state: &mut State, changing: bool| {
            state.desktop_rename_ended();
            if !changing {
                state.undo_ended();
            }
        };
        let action = Action::changes(tr!("dlg-edit-undo"), late).on_give_up(gave_up);
        let reverse = move |gate: &crate::fsjobs::Gate| -> crate::fsjobs::OnLoop {
            if !erase {
                let top = history.top(|id, u| (id == entry, u.only_in(&dir), restored_in(u, &dir)));
                match top {
                    Some((true, true, _)) => {}
                    Some((true, false, restored)) => {
                        return Box::new(move |state: &mut State| {
                            state.undo_ended();
                            state.undo_in_explorer(entry, restored);
                        });
                    }
                    _ => return Box::new(State::undo_ended),
                }
            }
            if !gate.change(&dir) {
                return Box::new(|_| {});
            }
            let Some((undo, running)) = history.take_entry(entry) else {
                let hangs = history.held().filter(|held| *held == Hold::Room);
                return Box::new(move |state: &mut State| {
                    state.undo_ended();
                    if let Some(why) = hangs.and_then(Hold::why) {
                        state.open_dialog(Dialog::error(&tr!("dlg-edit-error"), why));
                    }
                });
            };
            let bins = reprisefs::trash::Bins::system();
            let (done, error, reversed) = undo.reverse(bins.as_ref(), erase);
            let renamed: Vec<(PathBuf, PathBuf)> = (undo.steps()[..done].iter())
                .filter_map(|step| match step {
                    Undoable::Rename { from, to, .. } => Some((to.clone(), from.clone())),
                    _ => None,
                })
                .collect();
            let question = (error.as_ref())
                .and_then(NoBin::of)
                .map(|n| n.question(false));
            let filled = reversed.filled();
            let left = history.put_back(undo, running, done, error.as_ref(), reversed);
            if let Some(bins) = &bins {
                history.make_room(bins, filled);
            }
            Box::new(move |state: &mut State| {
                state.undo_ended();
                if let Some(view) = state.desktop.as_mut() {
                    for (from, to) in &renamed {
                        follow_rename(view, from, to);
                    }
                }
                match (question.zip(left), error) {
                    (Some((text, entry)), _) => {
                        state.open_dialog(Dialog::ask_undo_erase(text, entry))
                    }
                    (None, Some(e)) => {
                        let text = tr!("dlg-edit-undo-failed", error = e.to_string());
                        state.open_dialog(Dialog::error(&tr!("dlg-edit-error"), text));
                    }
                    (None, None) => {}
                }
                state.rescan_desktop();
            })
        };
        // An undone rename is one of the desktop's own renames: no read overlaps it.
        self.desktop_rename_started();
        let spawned = self.spawn_fs_action(action, move |gate| {
            let done = reverse(gate);
            Box::new(move |state: &mut State| done(&mut RenameEnds(state)))
        });
        if !spawned {
            self.undo_ended();
            self.desktop_rename_ended();
        }
    }

    /// The last of the desktop's own renames landed or gave up: an Undo asked meanwhile runs, and
    /// finds its entry no longer on top when the history changed otherwise.
    pub(crate) fn run_queued_undo(&mut self) {
        if let Some((entry, erase)) = self.desktop.as_mut().and_then(|v| v.queued_undo.take()) {
            self.undo_desktop(entry, erase);
        }
    }

    /// The desktop's Undo landed or gave up: Ctrl+Z works again.
    fn undo_ended(&mut self) {
        if let Some(view) = self.desktop.as_mut() {
            view.undoing = false;
        }
    }
}

/// Ends one of the desktop's own renames ([`State::desktop_rename_ended`]) when dropped, so a
/// panic in its landing still ends it.
struct RenameEnds<'a>(&'a mut State);

impl std::ops::Deref for RenameEnds<'_> {
    type Target = State;
    fn deref(&self) -> &State {
        self.0
    }
}

impl std::ops::DerefMut for RenameEnds<'_> {
    fn deref_mut(&mut self) -> &mut State {
        self.0
    }
}

impl Drop for RenameEnds<'_> {
    fn drop(&mut self) {
        self.0.desktop_rename_ended();
    }
}

/// The icon at `from` takes the name and path `to` and its saved cell follows, so the next read,
/// which matches icons by path, keeps it selected.
fn follow_rename(view: &mut crate::desktopview::DesktopView, from: &Path, to: &Path) {
    let (old, name) = (file_name(from), file_name(to));
    if let Some(e) = view.entries.iter_mut().find(|e| e.path == from) {
        e.name = name.clone();
        e.path = to.to_path_buf();
    }
    move_cell(view, &old, &name);
}

/// The names of the items reversing `undo` puts back in the desktop folder `dir`.
fn restored_in(undo: &Undoable, dir: &Path) -> Vec<String> {
    (undo.restores().into_iter())
        .filter(|p| p.parent() == Some(dir))
        .map(file_name)
        .collect()
}

/// The saved cell and output of the icon named `from` move to the name `to`.
fn move_cell(view: &mut crate::desktopview::DesktopView, from: &str, to: &str) {
    let (cell, screen) = (view.positions.remove(from), view.screens.remove(from));
    if cell.is_none() && screen.is_none() {
        return;
    }
    if let Some(cell) = cell {
        view.positions.insert(to.to_string(), cell);
    }
    if let Some(screen) = screen {
        view.screens.insert(to.to_string(), screen);
    }
    view.save();
}

fn file_name(path: &Path) -> String {
    (path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktopview::{IconMenu, bin_menu, icon_menu, place_menu};

    fn file(name: &str) -> DesktopEntry {
        let path = PathBuf::from("/d").join(name);
        DesktopEntry {
            name: name.into(),
            label: name.into(),
            icon: "text-x-generic".into(),
            target: desktop::Target::Open(path.clone()),
            path,
            shortcut: false,
            broken: false,
            kind: desktop::Kind::File,
            is_dir: false,
            allow_launching: false,
            picture: None,
            zip: None,
            facts: Default::default(),
        }
    }

    #[test]
    fn a_cut_leaves_the_clipboard_only_once_it_moved() {
        let (a, b) = (PathBuf::from("/d/a"), PathBuf::from("/d/b"));
        let cut = FileClip {
            paths: vec![a.clone(), b.clone()],
            cut: true,
        };
        assert_eq!(after_move(cut.clone(), &[]), Some(cut.clone()));
        assert_eq!(
            after_move(cut.clone(), std::slice::from_ref(&a)),
            Some(FileClip {
                paths: vec![b.clone()],
                cut: true
            })
        );
        assert_eq!(after_move(cut, &[a.clone(), b.clone()]), None);
        let copy = FileClip {
            paths: vec![a.clone()],
            cut: false,
        };
        assert_eq!(after_move(copy.clone(), &[a]), Some(copy));
    }

    #[test]
    fn a_paste_drops_a_desktop_path_as_its_icon_and_any_other_as_a_file() {
        let docs = desktop::place("documents").unwrap();
        let docs_path = docs.path.clone();
        let entries = vec![docs, file("a.txt")];
        let paths = [
            PathBuf::from("/d/a.txt"),
            PathBuf::from("/elsewhere/b.txt"),
            docs_path.clone(),
        ];
        assert_eq!(
            clip_sources(&entries, &paths),
            vec![
                DragSource::Icon {
                    id: desktop::IconId::File("/d/a.txt".into()),
                    path: "/d/a.txt".into(),
                    name: "a.txt".into(),
                },
                DragSource::File {
                    path: "/elsewhere/b.txt".into(),
                    name: "b.txt".into(),
                },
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
        let row = |(_, c): (Vec<crate::startmenu::MenuItem>, Vec<Option<DesktopCommand>>)| {
            properties_row(&c)
        };
        assert_eq!(row(icon_menu(IconMenu::default())), Some(IconProperties));
        assert_eq!(row(bin_menu(false)), Some(BinProperties));
        assert_eq!(row(place_menu(desktop::Place::Computer, false, None)), None);
        assert_eq!(
            row(place_menu(desktop::Place::Documents, true, None)),
            Some(IconProperties)
        );
        assert_eq!(
            row(place_menu(desktop::Place::Home, true, None)),
            Some(IconProperties)
        );
    }

    #[test]
    fn a_launcher_whose_name_cannot_be_written_says_why_in_an_error_box() {
        use std::os::unix::fs::PermissionsExt;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        let desk = crate::harness::scratch().join("launcher-rename-refused");
        std::fs::create_dir_all(&desk).unwrap();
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
        assert!(
            shown.text.starts_with("Cannot rename App: "),
            "{}",
            shown.text
        );
        assert_eq!(std::fs::read_to_string(&launcher).unwrap(), text);
    }

    fn keyed(s: &State) -> bool {
        s.desktop.as_ref().unwrap().rename_keyed
    }

    /// A desktop in `folder` of the scratch dir holding one file, renamed in place and drawn
    /// with the keyboard.
    fn rename_on_desktop(h: &mut crate::harness::Harness, folder: &str) {
        let desk = crate::harness::scratch().join(folder);
        std::fs::create_dir_all(&desk).unwrap();
        std::fs::write(desk.join("a.txt"), "").unwrap();
        crate::desktopview::create(&mut h.state, desk, Default::default(), None);
        h.state.rescan_desktop();
        h.until("the file listed", |s| {
            s.desktop.as_ref().is_some_and(|d| !d.entries.is_empty())
        });
        h.state.begin_rename(0);
        h.until("drawn with the keyboard", keyed);
    }

    #[test]
    fn a_renamed_icon_stays_selected_under_its_new_name_and_f2_renames_it_again() {
        const F2: u32 = 60;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        h.state.focus_desktop();
        let desk = crate::harness::scratch().join("rename-keeps-selection");
        std::fs::create_dir_all(&desk).unwrap();
        std::fs::write(desk.join("a.txt"), "").unwrap();
        crate::desktopview::create(&mut h.state, desk, Default::default(), None);
        h.state.rescan_desktop();
        let listed = |s: &State, name: &str| {
            let view = s.desktop.as_ref().unwrap();
            (view.entries.iter()).position(|e| e.name == name && e.label.starts_with(&name[..1]))
        };
        h.until("a.txt listed", |s| listed(s, "a.txt").is_some());
        h.state.begin_rename(listed(&h.state, "a.txt").unwrap());
        h.state.rename_paste("b");
        h.state.commit_rename();
        h.until("b.txt listed", |s| listed(s, "b.txt").is_some());
        let i = listed(&h.state, "b.txt").unwrap();
        let view = h.state.desktop.as_ref().unwrap();
        assert_eq!(view.selection.set, [i].into(), "b.txt is the selection");
        assert_eq!(view.selection.focus, Some(i), "b.txt has the focus");
        h.key(F2, true);
        h.key(F2, false);
        let renaming = h
            .state
            .desktop
            .as_ref()
            .unwrap()
            .rename
            .as_ref()
            .map(|r| r.0);
        assert_eq!(renaming, Some(i), "F2 renames b.txt again");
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
        assert!(h.state.is_renaming(), "the rename waits");
    }

    #[test]
    fn the_switcher_unlights_a_rename_until_it_closes_and_the_rename_edit_menu_keeps_it_lit() {
        const ESC: u32 = 1;
        const TAB: u32 = 15;
        const ALT: u32 = 56;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.a", 300, 200);
        h.map_toplevel(&mut c, "test.b", 300, 200);
        h.dispatch();
        h.state.focus_desktop();
        rename_on_desktop(&mut h, "rename-switcher");

        h.key(ALT, true);
        h.key(TAB, true);
        h.key(TAB, false);
        assert!(h.state.switcher.is_open());
        h.until("drawn without the keyboard under the switcher", |s| {
            !keyed(s)
        });
        h.key(ESC, true);
        h.key(ESC, false);
        h.key(ALT, false);
        assert!(!h.state.switcher.is_open());
        h.until("drawn with it once the switcher closes unpicked", keyed);

        assert!(h.state.open_edit_menu(Some((10, 10))));
        h.dispatch();
        assert!(keyed(&h.state), "its own edit menu leaves the rename lit");
        h.state.close_menu();

        h.key(ALT, true);
        h.key(TAB, true);
        h.key(TAB, false);
        h.key(ALT, false);
        assert!(h.state.focused.is_some(), "the release picks a window");
        h.until("drawn without the keyboard under the window", |s| !keyed(s));
        assert!(h.state.is_renaming(), "the rename waits for the next press");
    }

    #[test]
    fn a_flyout_over_a_rename_takes_its_escape_and_gives_the_keyboard_back_to_the_rename() {
        const ESC: u32 = 1;
        const A: u32 = 30;
        const B: u32 = 48;
        let tap = |h: &mut crate::harness::Harness, code| {
            h.key(code, true);
            h.key(code, false);
        };
        let typed = |s: &State| {
            let (_, edit) = s.desktop.as_ref().unwrap().rename.as_ref().unwrap();
            edit.text().to_string()
        };
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.a", 300, 200);
        h.dispatch();
        h.state.focus_desktop();
        rename_on_desktop(&mut h, "rename-flyout");
        tap(&mut h, A);
        tap(&mut h, B);
        assert_eq!(typed(&h.state), "ab");

        let mut applet = h.connect();
        h.map_flyout(&mut applet);
        h.until("drawn without the keyboard under the flyout", |s| !keyed(s));
        tap(&mut h, ESC);
        assert!(
            h.state.is_renaming(),
            "the flyout's Esc leaves the rename open"
        );
        applet.hang_up();
        h.dispatch();
        assert!(
            h.state.layers_shell.surfaces.is_empty(),
            "the flyout is gone"
        );
        assert!(h.state.focused.is_none(), "no window takes the keyboard");
        let held = h.state.seat.get_keyboard().and_then(|k| k.current_focus());
        assert!(held.is_none(), "the desktop holds the keyboard");
        h.until("drawn with it once the flyout goes", keyed);
        assert_eq!(typed(&h.state), "ab");
        tap(&mut h, A);
        assert_eq!(typed(&h.state), "aba");
    }
}
