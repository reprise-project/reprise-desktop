//! The Start menu's own rows edited where they show: Rename and Delete on a row's menu, F2 and
//! Delete on the lit row, and a row dragged to another place or into a folder, with a mark where
//! it would land. A rename box saves its name when its menu closes, Escape drops it. Each edit is
//! written as Settings' Start Menu page writes it (`configwrite::save_start_edit`); after a rename
//! or a move the config watch's reload opens the menu again on the new rows
//! ([`State::reopen_start_menu`]) with the renamed or moved row lit, after a Delete the menus stay
//! closed. The rows Reprise fills (All Programs, Recent Items) are no rows of the file: they offer
//! neither and do not move. The Settings pages on a Control Panel built from the changes offer
//! Delete only, which hides the page.

use repriseconf::startmenu::{RowEdit, RowPath};
use reprisekit::textedit::TextEdit;
use smithay::utils::{Logical, Point};

use crate::{
    compositor::State,
    config::{MenuEntry, MenuTarget},
    dialogview::DialogKey,
    input::{Hit, Interaction},
    keys,
    startmenu::{KeyStops, RowDrop, step_selection},
};

use super::*;

/// How far a finger holding a Start menu row travels before it drags the row; a mouse goes
/// `desktop::DRAG_PX`.
const TOUCH_DRAG_PX: i32 = 12;

/// A Start menu row held by the left button: where it is, and where a drop now would put it.
pub struct StartDrag {
    depth: usize,
    row: usize,
    from: RowPath,
    /// The move a drop now makes, and the menu whose rows it was read from.
    to: Option<(usize, RowEdit)>,
}

/// A row of the Start menu to light when it opens again: in the folder reached through the
/// labels `folders`, outermost first, the row at `index` when it is labelled `label`, else the
/// first row so labelled, else the row at `index` or the last one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartLit {
    folders: Vec<String>,
    label: String,
    index: usize,
}

impl StartLit {
    /// The row at `at` in the file, lit under the label `label`.
    fn at(at: &RowPath, label: String) -> Option<Self> {
        let ((index, _), folders) = at.split_last()?;
        let folders = folders.iter().map(|(_, l)| l.clone()).collect();
        Some(StartLit {
            folders,
            label,
            index: *index,
        })
    }
}

/// What [`State::reopen_start_menu`] opens again: the bar whose Start menu is open, the labels
/// of its folders open over it, outermost first, and its lit row.
pub struct StartReopen {
    bar: TreeId,
    open: Vec<String>,
    lit: Option<StartLit>,
}

impl State {
    /// The file's place of the folder menu `depth` lists, empty for the Start menu itself, when
    /// it and every menu under it list the Start menu's own rows.
    pub(crate) fn start_folder_path(&self, depth: usize) -> Option<RowPath> {
        let first = self.menus.first()?;
        if first.from != MenuFrom::Bar || !matches!(first.kind, MenuKind::Entries(_)) {
            return None;
        }
        let mut path = Vec::new();
        for d in 1..=depth {
            let m = self.menus.get(d)?;
            let (MenuKind::Entries(above), MenuKind::Entries(_)) =
                (&self.menus[d - 1].kind, &m.kind)
            else {
                return None;
            };
            let row = m.parent_row?;
            let MenuEntry::Item { label, .. } = above.get(row)? else {
                return None;
            };
            path.push((row, label.clone()));
        }
        Some(path)
    }

    /// The file's place of row `row` of menu `depth`, a row of the Start menu's own.
    pub(crate) fn start_row_path(&self, depth: usize, row: usize) -> Option<RowPath> {
        let mut path = self.start_folder_path(depth)?;
        let MenuKind::Entries(entries) = &self.menus.get(depth)?.kind else {
            return None;
        };
        let MenuEntry::Item { label, .. } = entries.get(row)? else {
            return None;
        };
        path.push((row, label.clone()));
        Some(path)
    }

    /// The Hide that leaves out row `row` of menu `depth` when it is a Settings page on a
    /// Control Panel built from the changes.
    pub(crate) fn start_page_hide(&self, depth: usize, row: usize) -> Option<RowEdit> {
        let m = self.menus.get(depth)?;
        let MenuKind::Programs(apps) = &m.kind else {
            return None;
        };
        let id = apps.page(row)?;
        let parent = m.parent_row?;
        let MenuKind::Entries(above) = &self.menus.get(depth.checked_sub(1)?)?.kind else {
            return None;
        };
        let Some(MenuEntry::Item {
            target: MenuTarget::Settings(Some(_)),
            ..
        }) = above.get(parent)
        else {
            return None;
        };
        Some(RowEdit::Hide {
            folder: self.start_row_path(depth - 1, parent)?,
            row: id.to_string(),
        })
    }

    pub(crate) fn save_start_edit(&mut self, edit: RowEdit) {
        crate::configwrite::save_start_edit(&self.config_path, edit);
    }

    /// The menu `depth` holding a rename box.
    pub(crate) fn start_renaming(&self) -> Option<usize> {
        self.menus.iter().position(|m| m.rename.is_some())
    }

    /// Row `row` of menu `depth` turns into a rename box holding its label as the file has it,
    /// access key marker and `{user}` included.
    pub(crate) fn begin_start_rename(&mut self, depth: usize, row: usize) {
        let Some(label) = self
            .start_row_path(depth, row)
            .and_then(|p| p.last().cloned())
        else {
            return;
        };
        self.cancel_start_rename();
        self.close_menus_above(depth);
        self.menus[depth].rename = Some((row, TextEdit::new(label.1, true)));
        self.set_menu_hover(depth, Some(row));
        self.restart_caret();
        self.redraw_menu(depth);
    }

    /// A key in the rename box: Enter saves the name, Escape drops it, any other key edits it.
    pub(crate) fn start_rename_key(&mut self, k: &DialogKey) {
        let has = |sym| k.syms.contains(&sym);
        if has(keys::KEY_Return) || has(keys::KEY_KP_Enter) {
            return self.commit_start_rename();
        }
        if has(keys::KEY_Escape) {
            return self.cancel_start_rename();
        }
        let Some(key) = &k.edit else {
            return;
        };
        self.clip_edit_key(key);
        self.start_rename_edit(|e| {
            e.key(key.clone());
        });
    }

    /// `f` on the rename box's edit, then the box redrawn.
    pub(crate) fn start_rename_edit(&mut self, f: impl FnOnce(&mut TextEdit)) {
        let Some(depth) = self.start_renaming() else {
            return;
        };
        if let Some((_, e)) = &mut self.menus[depth].rename {
            f(e);
        }
        self.restart_caret();
        self.redraw_menu(depth);
    }

    /// The rename box's byte under `pos`, when `pos` is on the box.
    fn start_rename_index_at(&self, pos: Point<f64, Logical>) -> Option<usize> {
        let m = &self.menus[self.start_renaming()?];
        let (row, edit) = m.rename.as_ref()?;
        let px = self.menu_theme(m.skin, 1).fonts.size_px;
        let x = pos.x as i32 - m.x - m.shift.0;
        m.layout.rename_index_at(*row, edit, &self.text, px, x)
    }

    /// A left press at `pos` in the rename box puts the caret there, Shift held extending the
    /// selection; the drag that follows ([`State::start_rename_drag`]) selects.
    pub(crate) fn start_rename_press(&mut self, pos: Point<f64, Logical>) {
        let Some(i) = self.start_rename_index_at(pos) else {
            return;
        };
        let shift = (self.seat.get_keyboard()).is_some_and(|k| k.modifier_state().shift);
        self.start_rename_edit(|e| {
            e.place(i, shift);
        });
        self.interaction = Interaction::FieldDrag {
            editor: crate::caret::Editor::StartRename,
        };
    }

    pub(crate) fn start_rename_drag(&mut self, pos: Point<f64, Logical>) {
        if let Some(i) = self.start_rename_index_at(pos) {
            self.start_rename_edit(|e| {
                e.place(i, true);
            });
        }
    }

    pub(crate) fn redraw_start_rename(&mut self) {
        if let Some(depth) = self.start_renaming() {
            self.redraw_menu(depth);
        }
    }

    /// The rename box closes and its name, trimmed, is saved unless empty or unchanged.
    pub(crate) fn commit_start_rename(&mut self) {
        let Some(depth) = self.start_renaming() else {
            return;
        };
        let Some((row, edit)) = self.menus[depth].rename.take() else {
            return;
        };
        self.stop_caret();
        self.redraw_menu(depth);
        self.reopen_when_stale();
        let to = edit.text.trim().to_string();
        let Some(at) = self.start_row_path(depth, row) else {
            return;
        };
        if to.is_empty() || at.last().is_some_and(|(_, l)| *l == to) {
            return;
        }
        self.start_lit = StartLit::at(&at, to.clone());
        self.save_start_edit(RowEdit::Rename { at, to });
    }

    pub(crate) fn cancel_start_rename(&mut self) {
        let Some(depth) = self.start_renaming() else {
            return;
        };
        self.menus[depth].rename = None;
        self.stop_caret();
        self.redraw_menu(depth);
        self.reopen_when_stale();
    }

    /// The box closed on rows that changed under it: the open Start menu opens again on the new
    /// ones on the next turn, outside the close that may have closed the box.
    fn reopen_when_stale(&mut self) {
        if std::mem::take(&mut self.start_rows_stale) {
            self.handle.insert_idle(|state| {
                if let Some(open) = state.open_start_folders() {
                    state.reopen_start_menu(open);
                }
            });
        }
    }

    /// Menus from `kept` up closed under a row drag: a drop target read from them is gone.
    pub(crate) fn start_drag_menus_closed(&mut self, kept: usize) {
        if let Some(d) = &mut self.start_drag
            && d.to.as_ref().is_some_and(|(depth, _)| *depth >= kept)
        {
            d.to = None;
        }
    }

    /// "Confirm Delete" on the row `edit` deletes or hides; the menus close under it.
    pub(crate) fn ask_delete_start_row(&mut self, edit: RowEdit) {
        let shown = match &edit {
            RowEdit::Delete { at } => {
                let Some((_, label)) = at.last() else {
                    return;
                };
                let user = crate::text::escape_mnemonic(&crate::lock::current_user());
                crate::text::split_mnemonic(&crate::startmenu::expand_label(label, &user)).0
            }
            RowEdit::Hide { row, .. } => match repriseconf::config::page_of_row(row) {
                Some(page) => page.label(),
                None => return,
            },
            _ => return,
        };
        self.close_menu();
        self.open_dialog(crate::dialog::Dialog::confirm_delete_start_row(
            &shown, edit,
        ));
    }

    /// F2 or Delete on row `row` of menu `depth`: true when it is a row of the Start menu's own
    /// and the key renamed or asked to delete it, or Delete on a Control Panel page asked to hide
    /// it.
    pub(super) fn start_row_key(&mut self, depth: usize, row: usize, sym: u32) -> bool {
        if sym != keys::KEY_F2 && sym != keys::KEY_Delete {
            return false;
        }
        let Some(at) = self.start_row_path(depth, row) else {
            let hide = self.start_page_hide(depth, row);
            let Some(hide) = hide.filter(|_| sym == keys::KEY_Delete) else {
                return false;
            };
            self.ask_delete_start_row(hide);
            return true;
        };
        match sym {
            keys::KEY_F2 => self.begin_start_rename(depth, row),
            _ => self.ask_delete_start_row(RowEdit::Delete { at }),
        }
        true
    }

    /// A left press on row `row` of menu `depth`: true when it is a row of the Start menu's own,
    /// held for a drag. A folder opens on the press as before; any other row is picked on a
    /// release that stayed put.
    pub(crate) fn start_row_press(&mut self, depth: usize, row: usize) -> bool {
        let Some(from) = self.start_row_path(depth, row) else {
            return false;
        };
        if self.row_opens_submenu(depth, row) {
            self.menu_activate(depth, row);
        }
        let pos = self.pointer_location();
        self.start_drag = Some(StartDrag {
            depth,
            row,
            from,
            to: None,
        });
        self.interaction = Interaction::StartRowDrag {
            x0: pos.x,
            y0: pos.y,
            started: false,
        };
        true
    }

    /// The held row's pointer moved to `pos`: past `desktop::DRAG_PX` (`TOUCH_DRAG_PX` for a
    /// finger) the drag starts, the row under the pointer lights (opening a folder as a hover
    /// does, scrolling on a long menu's arrows) and the mark shows where a drop would put the row.
    pub(crate) fn start_row_drag_motion(&mut self, pos: Point<f64, Logical>) {
        let Interaction::StartRowDrag { x0, y0, started } = self.interaction else {
            return;
        };
        if !started {
            let slop = f64::from(match self.devices.touch.drives_pointer() {
                true => TOUCH_DRAG_PX,
                false => crate::desktop::DRAG_PX,
            });
            if (pos.x - x0).abs() < slop && (pos.y - y0).abs() < slop {
                return;
            }
            self.interaction = Interaction::StartRowDrag {
                x0,
                y0,
                started: true,
            };
        }
        if let Hit::Menu { depth, row } = self.scene_hit(pos) {
            self.menu_hover(depth, row);
            self.menu_arrow_hover(depth, pos.x, pos.y);
        }
        let Some(from) = self.start_drag.as_ref().map(|d| d.from.clone()) else {
            return;
        };
        let drop = self.start_drop_at(&from, pos);
        self.set_drop_mark(drop.as_ref().and_then(|(_, _, mark)| *mark));
        if let Some(d) = &mut self.start_drag {
            d.to = drop.map(|(depth, edit, _)| (depth, edit));
        }
    }

    /// The menu under `pos`, where the row at `from` would go with the pointer there, and the
    /// menu and slot its mark shows at: on a folder row's middle half into that folder's end (the
    /// row lights instead), else above or below the row the pointer is on.
    #[allow(clippy::type_complexity)]
    fn start_drop_at(
        &self,
        from: &RowPath,
        pos: Point<f64, Logical>,
    ) -> Option<(usize, RowEdit, Option<(usize, usize)>)> {
        let Hit::Menu {
            depth,
            row: Some(row),
        } = self.scene_hit(pos)
        else {
            return None;
        };
        let mut into = self.start_folder_path(depth)?;
        let m = &self.menus[depth];
        let MenuKind::Entries(entries) = &m.kind else {
            return None;
        };
        let folder = match entries.get(row) {
            Some(MenuEntry::Item {
                label,
                target: MenuTarget::Submenu(items),
                ..
            }) => Some((label, items.len())),
            _ => None,
        };
        let y = pos.y - f64::from(m.y + m.shift.1);
        let drop = m.layout.drop_at(row, y, folder.is_some())?;
        let (slot, mark) = match (drop, folder) {
            (RowDrop::Into(_), Some((label, len))) => {
                into.push((row, label.clone()));
                (len, None)
            }
            // The (Empty) row of an empty folder.
            _ if row >= entries.len() => (0, Some((depth, 0))),
            (RowDrop::Before(slot) | RowDrop::Into(slot), _) => (slot, Some((depth, slot))),
        };
        let at = |p: &RowPath| p.iter().map(|(i, _)| *i).collect::<Vec<_>>();
        if at(&into).starts_with(&at(from)) {
            return None;
        }
        let from = from.clone();
        Some((depth, RowEdit::Move { from, into, slot }, mark))
    }

    /// Shows the drop mark at slot `.1` of menu `.0`, and in no other menu.
    fn set_drop_mark(&mut self, mark: Option<(usize, usize)>) {
        for depth in 0..self.menus.len() {
            let want = mark.filter(|(d, _)| *d == depth).map(|(_, slot)| slot);
            if self.menus[depth].drop_mark != want {
                self.menus[depth].drop_mark = want;
                self.redraw_menu(depth);
            }
        }
    }

    /// The held row was let go: a drag that `started` moves it where its mark showed, one that
    /// never did picks it.
    pub(crate) fn start_row_drop(&mut self, started: bool) {
        let Some(drag) = self.start_drag.take() else {
            return;
        };
        self.set_drop_mark(None);
        // A Super tap or a press on Start closed the menus under the drag.
        if started && !self.menus.is_empty() {
            if let Some((_, edit)) = drag.to {
                self.start_lit = Self::moved_lit(&edit);
                self.save_start_edit(edit);
            }
        } else if self.menus.len() > drag.depth && !self.row_opens_submenu(drag.depth, drag.row) {
            self.menu_activate(drag.depth, drag.row);
        }
    }

    pub(crate) fn start_row_drag_cancel(&mut self) {
        self.start_drag = None;
        self.set_drop_mark(None);
    }

    /// The row a `Move` leaves lit: the moved row where it lands.
    fn moved_lit(edit: &RowEdit) -> Option<StartLit> {
        let RowEdit::Move { from, into, slot } = edit else {
            return None;
        };
        let ((row, label), parent) = from.split_last()?;
        // `slot` counts the rows before the move: one above it in the same folder leaves.
        let index = match parent == into.as_slice() && row < slot {
            true => slot - 1,
            false => *slot,
        };
        let folders = into.iter().map(|(_, l)| l.clone()).collect();
        Some(StartLit {
            folders,
            label: label.clone(),
            index,
        })
    }

    /// The open Start menu as [`State::reopen_start_menu`] opens it again, lit on the top menu's
    /// lit row.
    pub(crate) fn open_start_folders(&self) -> Option<StartReopen> {
        let (depth, path) = (0..self.menus.len())
            .rev()
            .find_map(|d| Some((d, self.start_folder_path(d)?)))?;
        let bar = self.bars.iter().find(|b| b.start_pressed)?.tree;
        let lit = (depth + 1 == self.menus.len())
            .then(|| self.menus[depth].hovered)
            .flatten()
            .and_then(|row| self.start_row_path(depth, row))
            .and_then(|at| StartLit::at(&at, at.last()?.1.clone()));
        let open = path.into_iter().map(|(_, label)| label).collect();
        Some(StartReopen { bar, open, lit })
    }

    /// The Start menu on bar `bar` opened again on the rows the config holds now, each folder of
    /// `open` opened again while one of that label is still there. The menus stand where they
    /// stood: the old ones do not fade out, the new ones do not unroll.
    /// While a rename box is open the menu waits for it to close, so typing stays in the box.
    /// A rename or move just saved lights its row, else the lit row stays lit, by its label or,
    /// when that is gone, by its place.
    pub(crate) fn reopen_start_menu(&mut self, again: StartReopen) {
        if self.start_renaming().is_some() {
            self.start_rows_stale = true;
            return;
        }
        let keys = self.menu_keys;
        let lit = self.start_lit.take().or(again.lit);
        self.open_start_menu(again.bar);
        self.open_start_folders_again(&again.open);
        if let Some(lit) = lit {
            self.light_start_row(&lit);
        }
        crate::popupfade::end_all(self);
        self.menu_open_step(std::time::Instant::now() + std::time::Duration::from_secs(1));
        if keys && !self.menus.is_empty() {
            self.enter_menu_keys();
        }
    }

    fn open_start_folders_again(&mut self, open: &[String]) {
        for (depth, want) in open.iter().enumerate() {
            let Some(row) = self.start_row_labelled(depth, want, true) else {
                return;
            };
            self.set_menu_hover(depth, Some(row));
            self.open_submenu(depth, row);
        }
    }

    /// The row of Start menu `depth` labelled `want`, a folder when `folder`.
    fn start_row_labelled(&self, depth: usize, want: &str, folder: bool) -> Option<usize> {
        let MenuKind::Entries(entries) = &self.menus.get(depth)?.kind else {
            return None;
        };
        entries.iter().position(|e| match e {
            MenuEntry::Item { label, target, .. } => {
                label == want && (!folder || matches!(target, MenuTarget::Submenu(_)))
            }
            _ => false,
        })
    }

    /// Row `row` of Start menu `depth` when it is labelled `want`.
    fn start_row_at(&self, depth: usize, row: usize, want: &str) -> Option<usize> {
        let MenuKind::Entries(entries) = &self.menus.get(depth)?.kind else {
            return None;
        };
        match entries.get(row)? {
            MenuEntry::Item { label, .. } if label == want => Some(row),
            _ => None,
        }
    }

    /// Lights `lit` in the reopened Start menu, or the folder row holding it when that folder
    /// did not open again. The menus over it close unless they are its own folder.
    fn light_start_row(&mut self, lit: &StartLit) {
        let open = (0..=lit.folders.len()).rev().find(|&d| {
            self.start_folder_path(d)
                .is_some_and(|p| p.iter().map(|(_, l)| l).eq(lit.folders[..d].iter()))
        });
        let Some(depth) = open else {
            return;
        };
        let row = match lit.folders.get(depth) {
            Some(folder) => self.start_row_labelled(depth, folder, true),
            None => self
                .start_row_at(depth, lit.index, &lit.label)
                .or_else(|| self.start_row_labelled(depth, &lit.label, false))
                .or_else(|| {
                    let items = &self.menus[depth].items;
                    let at = lit.index.min(items.len().checked_sub(1)?);
                    let stops = KeyStops::of(&self.config.theme);
                    step_selection(items, at.checked_sub(1), 1, stops)
                }),
        };
        let Some(row) = row else {
            return;
        };
        if self.menus.get(depth + 1).and_then(|m| m.parent_row) != Some(row) {
            self.close_menus_above(depth);
        }
        self.set_menu_hover(depth, Some(row));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::{Harness, LEFT};
    use crate::startmenu::StartRow;
    use repriseconf::startmenu::{Entry, read};
    use reprisekit::textedit::EditKey;

    const CLASSIC: &str = "[appearance]\ninterface = \"classic\"\n";
    const ESC: u32 = 1;

    fn key(syms: Vec<u32>, edit: Option<EditKey>) -> DialogKey {
        DialogKey {
            syms,
            mods: 0,
            edit,
        }
    }

    /// A Classic Start menu open on the default rows, its config file in scratch folder `name`.
    fn start(name: &str) -> Harness {
        let mut h = Harness::with_config(crate::config::Config::parse(CLASSIC).unwrap());
        h.output("TEST-1", 1024, 768);
        let dir = crate::harness::scratch().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        h.state.config_path = dir.join("config.toml");
        std::fs::write(&h.state.config_path, CLASSIC).unwrap();
        let bar = h.state.bars[0].tree;
        h.state.toggle_start(bar);
        h
    }

    fn row_of(h: &Harness, depth: usize, want: &str) -> usize {
        let MenuKind::Entries(entries) = &h.state.menus[depth].kind else {
            panic!("menu {depth} lists Start menu rows");
        };
        (entries.iter())
            .position(|e| matches!(e, MenuEntry::Item { label, .. } if label == want))
            .unwrap_or_else(|| panic!("a {want} row"))
    }

    /// The menu the file holds once it holds `want`.
    fn saved_with(h: &mut Harness, want: &str) -> Vec<Entry> {
        let path = h.state.config_path.clone();
        let has = |p: &std::path::Path| std::fs::read_to_string(p).is_ok_and(|t| t.contains(want));
        h.until(&format!("the file holds {want}"), |_| has(&path));
        let text = std::fs::read_to_string(&path).unwrap();
        read(&text.parse().unwrap()).expect("a Start menu in the file")
    }

    fn labels(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|e| e.label().unwrap_or("-")).collect()
    }

    /// The pointer at row `row` of menu `depth`, `along` of the way down it.
    fn to_row(h: &mut Harness, depth: usize, row: usize, along: f64) {
        let m = &h.state.menus[depth];
        let r = m.layout.rows[row];
        let x = f64::from(m.x + m.shift.0 + r.x + r.width / 2);
        let y = f64::from(m.y + m.shift.1 + r.y) + f64::from(r.height) * along;
        h.pointer_to(x, y);
    }

    #[test]
    fn a_start_rows_menu_offers_rename_and_delete_and_a_filled_in_rows_offers_neither() {
        let mut h = start("startedit-menu");
        let help = row_of(&h, 0, "&Help and Support");
        assert!(h.state.open_row_menu(0, help, (300, 300)));
        let MenuKind::StartPanel { rows } = &h.state.menus[1].kind else {
            panic!("the row's menu");
        };
        assert_eq!(rows[0], Some(StartRow::RenameRow(0, help)));
        assert!(
            matches!(&rows[1], Some(StartRow::DeleteRow(RowEdit::Delete { at })) if at[0].0 == help)
        );
        let mut h = crate::menuview::tests::accessories_cascade();
        assert_eq!(
            h.state.start_row_path(2, 0),
            None,
            "a program of All Programs"
        );
        assert!(h.state.open_row_menu(2, 0, (300, 300)));
        let MenuKind::StartPanel { rows } = &h.state.menus[3].kind else {
            panic!("the program's menu");
        };
        assert!(
            !rows
                .iter()
                .flatten()
                .any(|r| matches!(r, StartRow::RenameRow(..)))
        );
    }

    #[test]
    fn delete_on_a_control_panel_page_hides_it_and_f2_leaves_it() {
        let mut h = start("startedit-page");
        let id = reprisefs::apps::DesktopId::from_file_name("reprise-settings.desktop").unwrap();
        let text = "[Desktop Entry]\nType=Application\nName=Reprise Settings\n\
                    Exec=reprise-settings\nCategories=Settings;\n";
        h.state.app_index = vec![reprisefs::apps::parse_desktop(text, &id).unwrap()];
        let settings = row_of(&h, 0, "&Settings");
        h.state.open_submenu(0, settings);
        h.state.open_submenu(1, 0);
        let MenuKind::Programs(apps) = &h.state.menus[2].kind else {
            panic!("Control Panel lists programs and pages");
        };
        let mouse = (0..)
            .find(|&r| apps.get(r).is_none_or(|a| a.name == "Mouse"))
            .unwrap();
        let hide = RowEdit::Hide {
            folder: vec![(settings, "&Settings".into()), (0, "&Control Panel".into())],
            row: "control-panel-mouse".into(),
        };
        assert_eq!(h.state.start_page_hide(2, mouse), Some(hide.clone()));
        assert!(!h.state.start_row_key(2, mouse, keys::KEY_F2), "no rename");
        assert!(h.state.open_row_menu(2, mouse, (300, 300)));
        let MenuKind::StartPanel { rows } = &h.state.menus[3].kind else {
            panic!("the page row's menu");
        };
        assert_eq!(rows, &[Some(StartRow::DeleteRow(hide.clone()))]);
        h.state.close_menus_above(2);
        assert!(h.state.start_row_key(2, mouse, keys::KEY_Delete));
        let asks = h
            .state
            .dialogs
            .views
            .last()
            .map(|v| &v.dialog.buttons[0].action);
        assert_eq!(
            asks,
            Some(&crate::dialog::DialogAction::DeleteStartRow(hide.clone()))
        );
        h.state
            .apply_dialog(crate::dialog::Outcome::DeleteStartRow(hide));
        let menu = saved_with(&mut h, "control-panel-mouse");
        let cp = menu[settings].items().and_then(|v| v.first()).unwrap();
        assert_eq!(cp.fixed().map(Vec::len), Some(7));
    }

    #[test]
    fn f2_renames_the_lit_row_in_place_escape_drops_it_and_enter_saves_it() {
        let mut h = start("startedit-rename");
        let help = row_of(&h, 0, "&Help and Support");
        h.state.set_menu_hover(0, Some(help));
        h.state.menu_key(keys::KEY_F2);
        assert_eq!(h.state.editor(), Some(crate::caret::Editor::StartRename));
        h.state.start_rename_key(&key(vec![keys::KEY_Escape], None));
        assert_eq!(h.state.start_renaming(), None, "Escape closes the box");
        h.state.menu_key(keys::KEY_F2);
        let typed = Some(EditKey::Insert("&Manuals".into()));
        h.state.start_rename_key(&key(Vec::new(), typed));
        h.state.start_rename_key(&key(vec![keys::KEY_Return], None));
        assert_eq!(h.state.start_renaming(), None, "Enter closes the box");
        let menu = saved_with(&mut h, "&Manuals");
        assert_eq!(menu[help].label(), Some("&Manuals"));
        assert_eq!(
            menu.len(),
            h.state.config.startmenu.len(),
            "one row changed"
        );
    }

    #[test]
    fn the_rename_box_is_an_input_method_field_while_it_is_open() {
        let mut h = start("startedit-ime");
        let help = row_of(&h, 0, "&Help and Support");
        h.state.set_menu_hover(0, Some(help));
        h.state.menu_key(keys::KEY_F2);
        let m = &h.state.menus[0];
        let origin = (m.x + m.shift.0, m.y + m.shift.1);
        let drawn = h
            .state
            .ime
            .drawn
            .as_ref()
            .expect("the box reports its field");
        assert_eq!(drawn.editor, crate::caret::Editor::StartRename);
        assert_eq!(drawn.origin, origin);
        h.state.start_rename_key(&key(vec![keys::KEY_Escape], None));
        assert!(h.state.ime.drawn.is_none(), "the field goes with the box");
    }

    #[test]
    fn a_rename_is_saved_when_its_menus_close_and_a_hover_below_leaves_it_open() {
        let mut h = start("startedit-close");
        let settings = row_of(&h, 0, "&Settings");
        h.state.open_submenu(0, settings);
        h.state.begin_start_rename(1, 0);
        h.state
            .start_rename_key(&key(Vec::new(), Some(EditKey::Insert("Mine".into()))));
        to_row(&mut h, 0, 1, 0.5);
        h.run_for(800);
        assert_eq!(h.state.start_renaming(), Some(1), "the box stays open");
        h.click(1000.0, 20.0);
        assert!(
            h.state.menus.is_empty(),
            "the press off the menus closes them"
        );
        let menu = saved_with(&mut h, "Mine");
        let folder = menu.iter().find(|e| e.label() == Some("&Settings"));
        let first = folder.and_then(|f| f.items()).and_then(|i| i.first());
        assert_eq!(first.and_then(|e| e.label()), Some("Mine"));
    }

    #[test]
    fn a_press_in_the_rename_box_places_the_caret_and_a_drag_from_it_selects() {
        let mut h = start("startedit-caret");
        let help = row_of(&h, 0, "&Help and Support");
        h.state.begin_start_rename(0, help);
        let m = &h.state.menus[0];
        let b = m.layout.rename_rect(help, 1).unwrap();
        let (x, y) = (m.x + m.shift.0 + b.x, m.y + m.shift.1 + b.y + b.height / 2);
        h.pointer_to(f64::from(x + 6), f64::from(y));
        h.button(LEFT, true);
        let edit = |h: &Harness| h.state.menus[0].rename.as_ref().unwrap().1.clone();
        assert_eq!(edit(&h).selection(), 0..0, "the caret goes to the start");
        h.pointer_to(f64::from(x + b.width - 2), f64::from(y));
        let len = edit(&h).text.len();
        assert_eq!(edit(&h).selection(), 0..len, "the drag selects to the end");
        h.button(LEFT, false);
        assert_eq!(h.state.start_renaming(), Some(0));
    }

    #[test]
    fn escape_drops_a_row_drag_and_leaves_the_menus_open() {
        let mut h = start("startedit-escape");
        let (help, documents) = (row_of(&h, 0, "&Help and Support"), 1);
        to_row(&mut h, 0, help, 0.5);
        h.button(LEFT, true);
        to_row(&mut h, 0, documents, 0.1);
        assert_eq!(h.state.menus[0].drop_mark, Some(documents));
        h.key(ESC, true);
        h.key(ESC, false);
        assert_eq!(h.state.menus[0].drop_mark, None);
        assert!(h.state.start_drag.is_none(), "no move is held");
        h.button(LEFT, false);
        assert_eq!(h.state.menus.len(), 1, "the release picks nothing");
    }

    #[test]
    fn a_finger_that_wanders_a_little_still_picks_its_row() {
        let mut h = start("startedit-touch");
        h.add_touchscreen();
        let run = row_of(&h, 0, "&Run...");
        let m = &h.state.menus[0];
        let r = m.layout.rows[run];
        let x = f64::from(m.x + m.shift.0 + r.x + r.width / 2);
        let y = f64::from(m.y + m.shift.1 + r.y + r.height / 2);
        h.finger_down(0, x, y);
        h.finger_to(0, x + 8.0, y);
        h.finger_up(0);
        assert!(h.state.menus.is_empty(), "the lift picks Run...");
    }

    #[test]
    fn a_reload_while_a_box_is_open_waits_for_it_and_its_name_is_saved() {
        let mut h = start("startedit-reload-box");
        let help = row_of(&h, 0, "&Help and Support");
        h.state.begin_start_rename(0, help);
        let typed = Some(EditKey::Insert("Mine".into()));
        h.state.start_rename_key(&key(Vec::new(), typed));
        let edit = RowEdit::Rename {
            at: vec![(0, "&Programs".to_string())],
            to: "&Apps".into(),
        };
        let text = repriseconf::startmenu::edit_text(CLASSIC, &edit).unwrap();
        crate::configwatch::reload(&mut h.state, crate::config::Config::parse(&text).unwrap());
        assert_eq!(h.state.start_renaming(), Some(0), "the box stays open");
        assert_eq!(
            row_of(&h, 0, "&Programs"),
            0,
            "on the rows it was opened on"
        );
        h.state.start_rename_key(&key(vec![keys::KEY_Return], None));
        h.dispatch();
        assert_eq!(
            row_of(&h, 0, "&Apps"),
            0,
            "then the menu opens on the new rows"
        );
        let menu = saved_with(&mut h, "Mine");
        assert_eq!(menu[help].label(), Some("Mine"));
    }

    #[test]
    fn a_menu_under_a_rename_box_does_not_scroll() {
        let programs = (1..=60)
            .map(|i| MenuEntry::spawn(&format!("Program {i:02}"), "utilities-terminal", "true"))
            .collect();
        let inner = MenuEntry::item("Inner", "folder", MenuTarget::Submenu(programs));
        let mut rows: Vec<MenuEntry> = vec![inner];
        rows.extend((1..=60).map(|i| {
            MenuEntry::spawn(
                &format!("Test Tool Number {i:02} With A Long Name"),
                "folder",
                "true",
            )
        }));
        let config = crate::config::Config {
            startmenu: vec![MenuEntry::item("Long", "folder", MenuTarget::Submenu(rows))],
            ..Default::default()
        };
        let mut h = Harness::with_config(config);
        h.output("TEST-1", 800, 300);
        let bar = h.state.bars[0].tree;
        h.state.open_start_menu(bar);
        h.state.open_submenu(0, 0);
        assert!(
            h.state.menus[1].layout.scroll.is_some(),
            "the folder scrolls"
        );
        h.state.open_submenu(1, 0);
        h.state.begin_start_rename(2, 0);
        assert_eq!(h.state.start_renaming(), Some(2));
        h.state.menu_wheel(1, 120, 0.0);
        let first = h.state.menus[1].layout.scroll.map(|sc| sc.first);
        assert_eq!(first, Some(0), "the wheel leaves the folder be");
        assert_eq!(h.state.start_renaming(), Some(2), "and the box open");
    }

    #[test]
    fn a_cancelled_finger_drops_its_row_drag() {
        let mut h = start("startedit-touch-cancel");
        h.add_touchscreen();
        let (help, documents) = (row_of(&h, 0, "&Help and Support"), 1);
        let m = &h.state.menus[0];
        let (r, d) = (m.layout.rows[help], m.layout.rows[documents]);
        let x = f64::from(m.x + m.shift.0 + r.x + r.width / 2);
        let y = |r: crate::raster::Rect| f64::from(m.y + m.shift.1 + r.y + r.height / 2);
        let (from, to) = (y(r), y(d) - f64::from(d.height) * 0.4);
        h.finger_down(0, x, from);
        h.finger_to(0, x, to);
        assert!(
            matches!(
                h.state.interaction,
                Interaction::StartRowDrag { started: true, .. }
            ),
            "the finger drags the row"
        );
        h.finger_cancel(0);
        assert!(h.state.start_drag.is_none());
        assert_eq!(h.state.menus.len(), 1, "nothing is picked");
        h.run_for(200);
        let text = std::fs::read_to_string(&h.state.config_path).unwrap();
        assert_eq!(text, CLASSIC, "nothing is moved");
    }

    #[test]
    fn a_drop_target_goes_with_the_menu_it_was_read_from() {
        let mut h = start("startedit-target-closed");
        let settings = row_of(&h, 0, "&Settings");
        let help = row_of(&h, 0, "&Help and Support");
        h.state.open_submenu(0, settings);
        to_row(&mut h, 0, help, 0.5);
        h.button(LEFT, true);
        to_row(&mut h, 1, 0, 0.1);
        assert!(h.state.start_drag.as_ref().is_some_and(|d| d.to.is_some()));
        h.state.close_menus_above(0);
        assert!(h.state.start_drag.as_ref().is_some_and(|d| d.to.is_none()));
    }

    #[test]
    fn a_dragged_row_moves_between_rows_or_into_a_folder_where_its_mark_shows() {
        let mut h = start("startedit-drag");
        let (help, documents) = (row_of(&h, 0, "&Help and Support"), 1);
        to_row(&mut h, 0, help, 0.5);
        h.button(LEFT, true);
        to_row(&mut h, 0, documents, 0.1);
        assert_eq!(
            h.state.menus[0].drop_mark,
            Some(documents),
            "above Documents"
        );
        h.button(LEFT, false);
        assert_eq!(h.state.menus[0].drop_mark, None);
        let menu = saved_with(&mut h, "[[startmenu_changes]]");
        assert_eq!(
            labels(&menu)[..3],
            ["&Programs", "&Help and Support", "&Documents"]
        );

        let mut h = start("startedit-into");
        let (run, settings) = (row_of(&h, 0, "&Run..."), row_of(&h, 0, "&Settings"));
        to_row(&mut h, 0, run, 0.5);
        h.button(LEFT, true);
        to_row(&mut h, 0, settings, 0.5);
        assert_eq!(
            h.state.menus[0].drop_mark, None,
            "the folder lights instead"
        );
        h.button(LEFT, false);
        let menu = saved_with(&mut h, "[[startmenu_changes]]");
        let folder = menu
            .iter()
            .find(|e| e.label() == Some("&Settings"))
            .unwrap();
        assert_eq!(labels(folder.items().unwrap()).last(), Some(&"&Run..."));
        assert!(!labels(&menu).contains(&"&Run..."), "{:?}", labels(&menu));
    }

    /// The config watch's reload of what the file holds now.
    fn reload_file(h: &mut Harness) {
        let text = std::fs::read_to_string(&h.state.config_path).unwrap();
        crate::configwatch::reload(&mut h.state, crate::config::Config::parse(&text).unwrap());
    }

    #[test]
    fn a_row_renamed_with_enter_stays_lit_when_the_menu_opens_again() {
        let mut h = start("startedit-rename-lit");
        let documents = row_of(&h, 0, "&Documents");
        h.state.set_menu_hover(0, Some(documents));
        h.state.menu_key(keys::KEY_F2);
        let typed = Some(EditKey::Insert("&Papers".into()));
        h.state.start_rename_key(&key(Vec::new(), typed));
        h.state.start_rename_key(&key(vec![keys::KEY_Return], None));
        saved_with(&mut h, "&Papers");
        reload_file(&mut h);
        assert_eq!(h.state.menus[0].hovered, Some(row_of(&h, 0, "&Papers")));
        assert!(h.state.menu_keys, "the keys still drive the menu");
        h.state.menu_key(keys::KEY_Down);
        assert_eq!(h.state.menus[0].hovered, Some(documents + 1));
    }

    #[test]
    fn a_dragged_row_is_lit_where_it_lands_or_its_closed_folder_is() {
        let mut h = start("startedit-drag-lit");
        let (help, documents) = (row_of(&h, 0, "&Help and Support"), 1);
        to_row(&mut h, 0, help, 0.5);
        h.button(LEFT, true);
        to_row(&mut h, 0, documents, 0.1);
        h.button(LEFT, false);
        saved_with(&mut h, "[[startmenu_changes]]");
        reload_file(&mut h);
        assert_eq!(h.state.menus[0].hovered, Some(documents));
        assert_eq!(row_of(&h, 0, "&Help and Support"), documents);

        let mut h = start("startedit-into-lit");
        let (run, settings) = (row_of(&h, 0, "&Run..."), row_of(&h, 0, "&Settings"));
        to_row(&mut h, 0, run, 0.5);
        h.button(LEFT, true);
        to_row(&mut h, 0, settings, 0.5);
        h.button(LEFT, false);
        saved_with(&mut h, "[[startmenu_changes]]");
        reload_file(&mut h);
        let settings = row_of(&h, 0, "&Settings");
        assert_eq!(h.state.menus.len(), 1, "the folder stays closed");
        assert_eq!(h.state.menus[0].hovered, Some(settings));
    }

    #[test]
    fn a_row_dragged_down_its_folder_is_lit_where_it_lands_past_a_namesake() {
        let mut h = start("startedit-down-lit");
        let help = row_of(&h, 0, "&Help and Support");
        let edit = RowEdit::Rename {
            at: vec![(help, "&Help and Support".to_string())],
            to: "&Documents".into(),
        };
        let text = repriseconf::startmenu::edit_text(CLASSIC, &edit).unwrap();
        std::fs::write(&h.state.config_path, &text).unwrap();
        reload_file(&mut h);
        let (documents, run) = (1, row_of(&h, 0, "&Run..."));
        to_row(&mut h, 0, documents, 0.5);
        h.button(LEFT, true);
        to_row(&mut h, 0, run, 0.1);
        h.button(LEFT, false);
        let path = h.state.config_path.clone();
        let moved = |p: &std::path::Path| std::fs::read_to_string(p).is_ok_and(|t| t != text);
        h.until("the move is saved", |_| moved(&path));
        reload_file(&mut h);
        assert_eq!(
            row_of(&h, 0, "&Documents"),
            help - 1,
            "the namesake moved up"
        );
        assert_eq!(
            h.state.menus[0].hovered,
            Some(run - 1),
            "the moved row, just above Run..."
        );
    }

    #[test]
    fn a_lit_row_deleted_elsewhere_hands_the_light_to_the_next_row_or_the_last() {
        let mut h = start("startedit-delete-lit");
        let documents = row_of(&h, 0, "&Documents");
        let next = |h: &Harness| match &h.state.menus[0].kind {
            MenuKind::Entries(e) => e[documents + 1].clone(),
            _ => unreachable!(),
        };
        let MenuEntry::Item { label: after, .. } = next(&h) else {
            panic!("an item after Documents");
        };
        h.state.set_menu_hover(0, Some(documents));
        let at = vec![(documents, "&Documents".to_string())];
        let text = repriseconf::startmenu::edit_text(CLASSIC, &RowEdit::Delete { at }).unwrap();
        crate::configwatch::reload(&mut h.state, crate::config::Config::parse(&text).unwrap());
        assert_eq!(h.state.menus[0].hovered, Some(row_of(&h, 0, &after)));

        let mut h = start("startedit-delete-last-lit");
        let MenuKind::Entries(entries) = &h.state.menus[0].kind else {
            panic!("the Start menu's rows");
        };
        let last = entries.len() - 1;
        let MenuEntry::Item { label, .. } = entries[last].clone() else {
            panic!("the menu ends on an item");
        };
        h.state.set_menu_hover(0, Some(last));
        let at = vec![(last, label)];
        let text = repriseconf::startmenu::edit_text(CLASSIC, &RowEdit::Delete { at }).unwrap();
        crate::configwatch::reload(&mut h.state, crate::config::Config::parse(&text).unwrap());
        assert_eq!(h.state.menus[0].hovered, Some(last - 1));
    }

    #[test]
    fn a_press_that_stays_put_picks_the_row() {
        let mut h = start("startedit-pick");
        let run = row_of(&h, 0, "&Run...");
        to_row(&mut h, 0, run, 0.5);
        h.button(LEFT, true);
        assert!(!h.state.menus.is_empty(), "the press alone picks nothing");
        h.button(LEFT, false);
        assert!(h.state.menus.is_empty(), "the release picks Run...");
    }

    #[test]
    fn new_rows_open_the_start_menu_again_with_its_open_folder() {
        let mut h = start("startedit-reload");
        let settings = row_of(&h, 0, "&Settings");
        h.state.open_submenu(0, settings);
        let at = vec![(0, "&Programs".to_string())];
        let edit = RowEdit::Rename {
            at,
            to: "&Apps".into(),
        };
        let text = repriseconf::startmenu::edit_text(CLASSIC, &edit).unwrap();
        crate::configwatch::reload(&mut h.state, crate::config::Config::parse(&text).unwrap());
        assert_eq!(row_of(&h, 0, "&Apps"), 0);
        assert_eq!(h.state.menus.len(), 2, "the folder opens again");
        assert_eq!(h.state.menus[1].parent_row, Some(settings));
        assert!(
            h.state.menus.iter().all(|m| m.opening.is_none()),
            "the menus stand where they stood"
        );
        assert!(
            h.state.popup_fades.leaving().is_empty(),
            "the old menus do not fade"
        );
    }
}
