use crate::acting::Action;
use crate::dialogs::Dialog;
use crate::place::Place;
use crate::shares::Asking;
use crate::{Explorer, Focus};
use repriseapp::{Ctx, KeyInput, Reply};
use reprisefs::batchrename::{self, Naming};
use reprisefs::bydate::{Beside, Date, Photo, Said};
use reprisefs::deadline::Gate;
use reprisefs::listing::Item;
use reprisefs::names::{self, Ending, Verdict, ending, failed_text, verdict};
use reprisefs::ops::unfit::Picky;
use reprisefs::undo::{FileId, Undoable, file_id};
use reprisekit::controls::batchrename as renamebox;
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::controls::{addressbar, navrow, searchfield, shellview};
use reprisekit::textedit::{EditKey, TextEdit, keysym};
use reprisekit::tr;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The text field a Ctrl+V or a middle press asked the clipboard for. A rename box and an Address edit carry
/// [`Explorer::renames`] and [`Explorer::address_resets`] at the ask, so the answer reaches only
/// that box or edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PasteField {
    Rename(u64),
    Address(u64),
    Search,
}

/// Where the open rename box stands: on the list's row `i`, or on a Folders node. The box itself
/// lives on the control that draws it (`sv.edit`, `tree.edit`), and opens only through
/// [`Explorer::put_rename_box`], which closes the other: at most one is ever open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RenameBox {
    List(usize),
    Tree(Vec<usize>),
}

/// A name typed in a rename box for the item at `from`, the Folders tree's box when `tree`.
pub struct Typed {
    tree: bool,
    from: PathBuf,
    text: String,
}

impl Explorer {
    /// `from` was renamed to `to`, the item there now having `id` ([`reprisefs::undo::file_id`]):
    /// recorded for Undo and followed ([`Explorer::follow_rename`]). Some when the view moved.
    pub(crate) fn after_rename(
        &mut self,
        from: &Path,
        to: &Path,
        id: Option<FileId>,
        ctx: &mut Ctx,
    ) -> Option<Reply> {
        let renamed = Undoable::Rename {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            id,
        };
        self.record_undos(ctx, move |undos| undos.push(renamed));
        self.follow_rename(from, to, ctx)
    }

    /// The item at `from` is at `to` now, renamed in a box or a Properties sheet, or by Undo or
    /// Redo of a rename. A folder's or compressed folder's Folders nodes and their reads in
    /// flight, the history, the other tabs and the view follow it to its new path, and the node
    /// holding it reads again. Some when the view moved.
    pub(crate) fn follow_rename(&mut self, from: &Path, to: &Path, ctx: &mut Ctx) -> Option<Reply> {
        if crate::foldertree::follow_rename(&mut self.tree_places, from, to) {
            self.fills_follow_rename(from, to, ctx);
            if let Some(parent) = to.parent() {
                self.refill_tree_node(&Place::from_path(parent), ctx);
            }
        }
        self.history.rewrite(|p| p.renamed(from, to));
        self.tabs_follow_rename(from, to, ctx);
        let moved = self.place.renamed(from, to)?;
        Some(self.show(moved, ctx))
    }

    /// The text field with the keyboard: the rename box, else the Address or Search field while
    /// it has the focus. Its clipboard keys go there; a paste goes where its Ctrl+V or middle
    /// press asked for it.
    pub(crate) fn text_field(&self) -> Option<&TextEdit> {
        if let Some(e) = self.rename_edit() {
            return Some(e);
        }
        match self.focus {
            Focus::Address => self.address.combo.edit.as_ref(),
            Focus::Search => Some(&self.navrow.search.edit),
            _ => None,
        }
    }

    /// Notes the field a Ctrl+V or a middle press asks the clipboard for: [`Explorer::text_field`]'s.
    pub(crate) fn ask_paste(&mut self) {
        self.paste_field = match (self.renaming(), self.focus) {
            (true, _) => Some(PasteField::Rename(self.renames)),
            (false, Focus::Address) => Some(PasteField::Address(self.address_resets)),
            (false, Focus::Search) => Some(PasteField::Search),
            _ => None,
        };
    }

    /// The text field with the keyboard ([`Explorer::text_field`]), to edit.
    pub(crate) fn text_field_mut(&mut self) -> Option<&mut TextEdit> {
        if self.renaming() {
            return self.rename_edit_mut();
        }
        match self.focus {
            Focus::Address => self.address.combo.edit.as_mut(),
            Focus::Search => Some(&mut self.navrow.search.edit),
            _ => None,
        }
    }

    /// Whether a rename box is open, the list's or the Folders tree's: it owns the keyboard.
    pub(crate) fn renaming(&self) -> bool {
        self.rename_edit().is_some()
    }

    pub(crate) fn rename_box(&self) -> Option<RenameBox> {
        self.check_one_box();
        match (&self.sv.edit, &self.tree.edit) {
            (Some((i, _)), _) => Some(RenameBox::List(*i)),
            (None, Some((path, _))) => Some(RenameBox::Tree(path.clone())),
            (None, None) => None,
        }
    }

    fn rename_edit(&self) -> Option<&TextEdit> {
        self.check_one_box();
        match (&self.sv.edit, &self.tree.edit) {
            (Some((_, e)), _) | (None, Some((_, e))) => Some(e),
            (None, None) => None,
        }
    }

    pub(crate) fn rename_edit_mut(&mut self) -> Option<&mut TextEdit> {
        self.check_one_box();
        match (&mut self.sv.edit, &mut self.tree.edit) {
            (Some((_, e)), _) | (None, Some((_, e))) => Some(e),
            (None, None) => None,
        }
    }

    fn check_one_box(&self) {
        debug_assert!(
            self.sv.edit.is_none() || self.tree.edit.is_none(),
            "one rename box at a time"
        );
    }

    /// Opens the rename box `at` holding `edit`, closing any other without renaming: the box
    /// takes the keyboard.
    fn put_rename_box(&mut self, at: RenameBox, edit: TextEdit) {
        self.drop_rename_box();
        self.renames += 1;
        self.relabeling = None;
        self.rename_balloon = None;
        match at {
            RenameBox::List(i) => {
                self.focus = Focus::View;
                self.sv.edit = Some((i, edit));
            }
            RenameBox::Tree(path) => {
                self.focus = Focus::Tree;
                self.tree.edit = Some((path, edit));
            }
        }
    }

    fn take_rename_box(&mut self) -> Option<(RenameBox, TextEdit)> {
        let list = self.sv.edit.take().map(|(i, e)| (RenameBox::List(i), e));
        let tree = self.tree.edit.take().map(|(p, e)| (RenameBox::Tree(p), e));
        list.or(tree)
    }

    /// Closes the open rename box, keeping the old name.
    pub(crate) fn drop_rename_box(&mut self) {
        self.take_rename_box();
    }

    /// The byte of the open rename box under (`x`, `y`), while the box holds the point.
    pub(crate) fn rename_index_at(&self, x: i32, y: i32, ctx: &Ctx) -> Option<usize> {
        let px = ctx.theme.fonts.size_px;
        match self.rename_box()? {
            RenameBox::Tree(_) => {
                let tl = self.tree_layout(ctx)?;
                (self.tree).edit_index_at(&tl, (x, y), &ctx.text, px)
            }
            RenameBox::List(i) => {
                let view = self.layout(ctx).view;
                let sl = self.view_layout(view, ctx);
                let on = view.contains(x, y)
                    && shellview::rename_rect(&self.sv, &sl, i, &ctx.text, px)
                        .is_some_and(|r| r.contains(x, y));
                on.then(|| shellview::edit_index_at(&self.sv, &sl, x, y, &ctx.text, px))
                    .flatten()
            }
        }
    }

    /// A middle press on the rename box, or with none up on the Address or Search field: the
    /// field takes the keyboard and asks for the primary selection's text at the press, which
    /// [`Explorer::paste_text`] puts there. None off them.
    pub(crate) fn field_middle_press(&mut self, x: i32, y: i32, ctx: &Ctx) -> Option<Reply> {
        let took = if self.renaming() {
            let at = self.rename_index_at(x, y, ctx);
            match (at, self.rename_edit_mut()) {
                (Some(at), Some(ed)) => ed.press_middle(at),
                _ => false,
            }
        } else {
            let to = match self.shell_layout(ctx) {
                Some(sl) => self.nav_row_middle_press(&sl.navrow(), x, y, ctx),
                None => self.toolbar_middle_press(x, y, ctx),
            };
            if let Some(f) = to {
                self.focus = f;
            }
            to.is_some()
        };
        if !took {
            return None;
        }
        self.ask_paste();
        repriseapp::keys::note_paste_primary();
        Some(Reply::redraw())
    }

    /// A shell window's nav row: the Address while it edits, and the Search field.
    fn nav_row_middle_press(
        &mut self,
        row: &navrow::Layout,
        x: i32,
        y: i32,
        ctx: &Ctx,
    ) -> Option<Focus> {
        let (text, px, cm) = (&ctx.text, ctx.theme.fonts.size_px, ctx.theme.controls());
        let field = (self.focus == Focus::Address).then_some(&self.address);
        let hit = navrow::hit(&self.navrow, row, field, text, px, &cm, x, y)?;
        let (search, address) = (&mut self.navrow.search, &mut self.address);
        match navrow::press_middle(search, address, hit, x, row, text, px, &cm)? {
            navrow::Focus::Address => Some(Focus::Address),
            navrow::Focus::Search => Some(Focus::Search),
        }
    }

    /// The classic toolbar's Address and Search fields.
    fn toolbar_middle_press(&mut self, x: i32, y: i32, ctx: &Ctx) -> Option<Focus> {
        let px = ctx.theme.fonts.size_px;
        if let Some(al) = self.address_layout(ctx) {
            let hit = addressbar::hit(&self.address, &al, x, y);
            if self.address.press_middle(hit, x, &al, &ctx.text, px, 1) {
                return Some(Focus::Address);
            }
        }
        let f = crate::window::search_field(self, ctx).filter(|&f| searchfield::hit(f, x, y))?;
        let at = self.navrow.search.caret_at(f, x, &ctx.text, px, 1);
        self.navrow
            .search
            .edit
            .press_middle(at)
            .then_some(Focus::Search)
    }

    /// The clipboard's text into the field its Ctrl+V or middle press asked for, while that
    /// rename box is still up or the Address still holds that edit; a name takes no `/`.
    pub(crate) fn paste_text(&mut self, text: &str) -> Reply {
        let field = match self.paste_field {
            Some(PasteField::Rename(n)) if n == self.renames => {
                self.rename_edit_mut().map(|e| (e, &['/'][..]))
            }
            Some(PasteField::Address(n)) if n == self.address_resets => {
                self.address.combo.edit.as_mut().map(|e| (e, &[][..]))
            }
            Some(PasteField::Search) => Some((&mut self.navrow.search.edit, &[][..])),
            _ => None,
        };
        let Some((edit, refused)) = field else {
            log::debug!(
                "paste for {:?} dropped: its field is gone",
                self.paste_field
            );
            return Reply::none();
        };
        let pasted = edit.paste_cut(text, refused);
        if matches!(self.paste_field, Some(PasteField::Rename(_))) {
            let balloon = self.limit_balloon(pasted.cut);
            if balloon != self.rename_balloon {
                self.rename_balloon = balloon;
                return Reply::redraw();
            }
        }
        if pasted.edited {
            Reply::redraw()
        } else {
            Reply::none()
        }
    }

    /// Puts the place's own text back in the Address field, ending the edit a paste may wait for.
    pub(crate) fn reset_address(&mut self, text: &str, icon: Option<reprisekit::raster::Canvas>) {
        self.sync_nav_place(text, icon.clone());
        self.address.set_place(text, icon);
        self.address_resets += 1;
        self.address_placed = text.to_string();
    }

    /// [`Explorer::reset_address`] with the text and icon of the place shown.
    pub(crate) fn reset_address_here(&mut self, ctx: &mut repriseapp::Ctx) {
        let icon = self.address_icon(ctx);
        let text = self.place.address_in(&self.shares.shares);
        self.reset_address(&text, icon);
    }

    /// Whether the Address `bar` holds an edit since [`Explorer::reset_address`] last put the
    /// place's text in it: a key, paste or drop (even one undone), another text (a row of the
    /// drop list, which leaves no undo step), or a paste on its way.
    pub(crate) fn address_edited(
        &self,
        bar: &reprisekit::controls::addressbar::AddressBar,
    ) -> bool {
        let edited = (bar.combo.edit.as_ref()).is_some_and(|e| e.can_undo() || e.can_redo());
        edited
            || bar.text() != self.address_placed
            || self.paste_field == Some(PasteField::Address(self.address_resets))
    }

    /// The rename box on the list's selection; nothing while a box is open (the menu bar's Rename
    /// over the Folders tree's box would drop what was typed there).
    pub fn begin_rename(&mut self, ctx: &mut Ctx) -> Reply {
        if self.renaming() {
            return Reply::none();
        }
        if let Some(i) = self.sv.selection.single() {
            if let Some(v) = self.relabel_target(i) {
                let label = crate::volumes::label_text(&v);
                return self.open_relabel_box(i, v, &label, ctx);
            }
            if self.system_drive(i) {
                return self.message_box(
                    &tr!("rename-begin-rename-rename"),
                    crate::volumes::system_drive(),
                    ctx,
                );
            }
            if let Some(name) = self.read_only_drive(i) {
                return self.message_box(
                    &tr!("rename-begin-rename-rename"),
                    crate::volumes::read_only_drive(&name),
                    ctx,
                );
            }
        }
        let in_zip = self.zip_view().is_some();
        if self.place.read_only() && !in_zip {
            return Reply::none();
        }
        if self.sv.selection.len() > 1 {
            return match in_zip {
                true => Reply::none(),
                false => self.begin_batch_rename(ctx),
            };
        }
        let Some(i) = self.sv.selection.single() else {
            return Reply::none();
        };
        let Some(it) = self.items.get(i).filter(|_| self.shell_row(i).is_none()) else {
            return Reply::none();
        };
        let shown = self.shown_name(it);
        let whole = it.is_dir || it.shortcut.is_some() || shown != it.label();
        self.open_rename_box(i, &shown, whole, ctx)
    }

    /// The rename box on drive row `i` holding `text`, which renames volume `v`.
    pub(crate) fn open_relabel_box(
        &mut self,
        i: usize,
        v: reprisefs::udisks::Volume,
        text: &str,
        ctx: &mut Ctx,
    ) -> Reply {
        self.open_rename_box(i, text, true, ctx);
        if let (Some(limit), Some((_, ed))) = (
            reprisefs::udisks::label_limit(&v.fs_type),
            self.sv.edit.as_mut(),
        ) {
            ed.set_limit(limit);
        }
        self.relabeling = Some(v);
        Reply::redraw()
    }

    fn open_rename_box(&mut self, i: usize, text: &str, whole: bool, ctx: &mut Ctx) -> Reply {
        self.put_rename_box(RenameBox::List(i), TextEdit::rename(text, whole));
        self.refresh_chrome(ctx);
        Reply::redraw()
    }

    /// Tab commits rather than moving the focus: the box owns the keyboard.
    pub fn rename_key(&mut self, k: &KeyInput, ctx: &mut Ctx) -> Option<Reply> {
        if !self.renaming() {
            return None;
        }
        if matches!(
            k.sym,
            keysym::RETURN | keysym::KP_ENTER | keysym::TAB | keysym::ISO_LEFT_TAB
        ) {
            return Some(self.commit_rename(ctx));
        }
        if k.sym == keysym::ESCAPE {
            self.drop_rename_box();
            return Some(Reply::redraw());
        }
        let key = k.edit.clone()?;
        if let Some(ed) = self.rename_edit_mut() {
            let full = matches!(&key, EditKey::Insert(s) if !s.is_empty() && !ed.fits(s));
            ed.key(key);
            self.rename_balloon = self.limit_balloon(full);
        }
        Some(Reply::redraw())
    }

    /// The balloon a drive's Rename box shows after a key or a paste its name had no room for.
    fn limit_balloon(&self, full: bool) -> Option<String> {
        let v = self.relabeling.as_ref()?;
        let limit = reprisefs::udisks::label_limit(&v.fs_type)?;
        full.then(|| crate::volumes::label_limit_text(limit.max()))
    }

    /// Ends the in-place edit at once, the list's or the Folders tree's; its item keeps the old
    /// name until the rename lands.
    pub fn commit_rename(&mut self, ctx: &mut Ctx) -> Reply {
        let renamed = match self.take_rename_box() {
            Some((RenameBox::List(i), ed)) => self.rename_to(i, ed.text(), ctx),
            Some((RenameBox::Tree(path), ed)) => self.rename_node_to(&path, ed.text(), ctx),
            None => return Reply::none(),
        };
        Reply::redraw().and(renamed)
    }

    fn rename_to(&mut self, i: usize, text: &str, ctx: &mut Ctx) -> Reply {
        if self.place == crate::place::Place::Computer {
            return match self.relabeling.take() {
                Some(v) => self.relabel(i, v, text, ctx),
                None => Reply::none(),
            };
        }
        let Some(it) = self.items.get(i).cloned() else {
            return Reply::none();
        };
        if it.shortcut.is_some() {
            return self.rename_shortcut(&it, text.trim(), ctx);
        }
        let typed = text.to_string();
        // A hidden extension goes back on the typed name; an empty one stays empty, so it cancels.
        let shown = self.shown_name(&it);
        let text = match (it.name.strip_prefix(shown.as_str()), text.trim()) {
            (Some(ext), typed) if !ext.is_empty() && !typed.is_empty() => format!("{typed}{ext}"),
            _ => text.to_string(),
        };
        let (text, loses) = match ending(&it.name, &text, &self.globs) {
            _ if it.is_dir => (text, None),
            Ending::Stays => (text, None),
            Ending::PutOn(name) => (name, None),
            Ending::Changes(old) => (text, Some(old)),
        };
        // Search results list several folders: only the item's own holds a clash.
        let existing: Vec<String> = (self.all_items().iter())
            .filter(|x| x.path.parent() == it.path.parent())
            .map(|x| x.name.clone())
            .collect();
        match (verdict(&it.name, &text, &existing), loses) {
            (Verdict::Cancel, _) => Reply::none(),
            (Verdict::Refuse(why), _) => {
                self.open_rename_box(i, &typed, true, ctx);
                self.message_box(&tr!("rename-to-rename"), why, ctx)
            }
            (Verdict::Rename(name), loses) => {
                let typed = Typed {
                    tree: false,
                    from: it.path,
                    text: typed,
                };
                match loses {
                    Some(old) => {
                        let text = names::new_ending_text(&name, &old);
                        let about = Asking::NewEnding(typed, name);
                        self.ask_yes_no(tr!("rename-to-rename"), text, about, ctx)
                    }
                    None => self.rename_listed(typed, name, ctx),
                }
            }
        }
    }

    /// The answer to the question about `name`'s ending; No opens the box again on what was typed.
    pub(crate) fn new_ending_answered(
        &mut self,
        yes: bool,
        t: Typed,
        name: String,
        ctx: &mut Ctx,
    ) -> Reply {
        if yes {
            return self.rename_listed(t, name, ctx);
        }
        match self.index_of(&t.from) {
            Some(i) if !self.renaming() => {
                self.sv.selection.set_only(Some(i));
                self.open_rename_box(i, &t.text, true, ctx)
            }
            _ => Reply::none(),
        }
    }

    /// Renames the listed item `t.from` to `name`, in its compressed folder in one.
    fn rename_listed(&mut self, t: Typed, name: String, ctx: &mut Ctx) -> Reply {
        if self.zip_view().is_some() {
            return match self.place.archive_entry(&t.from) {
                Some((_, from)) => self.rename_in_zip(from, name, ctx),
                None => Reply::none(),
            };
        }
        let Some(to) = t.from.parent().map(|dir| dir.join(&name)) else {
            return Reply::none();
        };
        self.rename_path(t, to, ctx)
    }

    /// Renames `t.from` to `to` on a job; [`Explorer::rename_done`] takes the answer.
    fn rename_path(&mut self, t: Typed, to: PathBuf, ctx: &mut Ctx) -> Reply {
        let (from, dest) = (t.from.clone(), to.clone());
        let work = move |gate: &Gate| {
            if !gate.change(&from) {
                return Ok(None);
            }
            (reprisefs::hidden::rename(&from, &dest).map(|()| file_id(&dest)))
                .map_err(|e| reprisefs::netshare::met(&from, e))
        };
        self.act(
            ctx,
            Action::changes(tr!("rename-to-rename")),
            work,
            move |ex, done, ctx| ex.rename_done(&t, to, done, ctx),
        )
    }

    /// The rename of `t.from` to `to` answered `done`. A name the folder or its drive refuses
    /// opens the box it was typed in again on what was typed, under the box saying why, unless
    /// another rename box is open by then.
    fn rename_done(
        &mut self,
        t: &Typed,
        to: PathBuf,
        done: std::io::Result<Option<FileId>>,
        ctx: &mut Ctx,
    ) -> Reply {
        let id = match done {
            Ok(id) => id,
            Err(e) => {
                log::warn!("explorer: rename {} failed: {e}", t.from.display());
                let name_refused = matches!(
                    e.kind(),
                    std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::InvalidFilename
                );
                // A rename box the user opened meanwhile keeps what they type there.
                if name_refused && !self.renaming() {
                    match t.tree {
                        false => {
                            if let Some(i) = self.index_of(&t.from) {
                                self.open_rename_box(i, &t.text, true, ctx);
                            }
                        }
                        true => {
                            if let Some(p) = self.tree_path_of(&Place::Folder(t.from.clone())) {
                                self.open_node_box(p, &t.text, ctx);
                            }
                        }
                    }
                }
                let name = t.from.file_name().unwrap_or_default().to_string_lossy();
                return self.message_box(&tr!("rename-done-rename"), failed_text(&name, &e), ctx);
            }
        };
        if let Some(moved) = self.after_rename(&t.from, &to, id, ctx) {
            return moved;
        }
        if t.tree {
            // The list shows the new name only when it shows the folder holding it.
            return match self.place.path().as_deref() == t.from.parent() {
                true => self.refresh(ctx),
                false => Reply::redraw(),
            };
        }
        let reply = self.refresh(ctx);
        self.select_renamed(to, ctx);
        reply
    }

    /// Selects the item renamed to `to` in the listing or search just asked for, which kept the
    /// selection by path and so lost it.
    pub(crate) fn select_renamed(&mut self, to: PathBuf, ctx: &mut Ctx) {
        if self.reading.is_some() {
            self.select_once_listed(self.place.clone(), vec![to], ctx);
        } else if self.search_job.is_some() {
            self.renamed = Some((to, self.selection_paths()));
        } else if let Some(j) = self.index_of(&to) {
            self.sv.selection.set_only(Some(j));
            self.refresh_chrome(ctx);
        }
    }

    /// F2 with the Folders tree focused, or its menu's Rename: the rename box on the noted node
    /// ([`Explorer::note_node_subject`]) when it is a plain folder.
    pub(crate) fn begin_node_rename(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(path) = self.subject_node().filter(|p| self.node_renames(p)) else {
            return Reply::none();
        };
        let Some(name) = (self.folder_at(&path))
            .and_then(|(dir, _)| Some(dir.file_name()?.to_string_lossy().into_owned()))
        else {
            return Reply::none();
        };
        self.open_node_box(path, &name, ctx)
    }

    /// The Folders tree's rename box on node `path`, holding `text` selected; the tree takes the
    /// keyboard.
    fn open_node_box(&mut self, path: Vec<usize>, text: &str, ctx: &Ctx) -> Reply {
        let row = self.tree.visible().iter().position(|r| r.path == path);
        if let (Some(i), Some(tl)) = (row, self.tree_layout(ctx)) {
            self.tree.reveal(i, &tl);
        }
        self.put_rename_box(RenameBox::Tree(path), TextEdit::rename(text, true));
        Reply::redraw()
    }

    /// The Folders tree's rename box on node `path` closed on `text`: judged against the folders
    /// beside it as the list's box is ([`verdict`]); a refused name opens the box again.
    fn rename_node_to(&mut self, path: &[usize], text: &str, ctx: &mut Ctx) -> Reply {
        let Some(Place::Folder(from)) = self.place_of(path) else {
            return Reply::none();
        };
        let Some(old) = from.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return Reply::none();
        };
        let up = path.split_last().map_or(&[][..], |(_, up)| up);
        let beside = self.tree.node(up).map_or(0, |n| n.children.len());
        let existing: Vec<String> = (0..beside)
            .filter_map(|i| {
                let dir = self.place_of(&[up, &[i]].concat())?.path()?;
                Some(dir.file_name()?.to_string_lossy().into_owned())
            })
            .collect();
        match verdict(&old, text, &existing) {
            Verdict::Cancel => Reply::none(),
            Verdict::Refuse(why) => {
                self.open_node_box(path.to_vec(), text, ctx);
                self.message_box(&tr!("rename-to-rename"), why, ctx)
            }
            Verdict::Rename(name) => {
                let to = from.with_file_name(&name);
                let typed = Typed {
                    tree: true,
                    from,
                    text: text.to_string(),
                };
                self.rename_path(typed, to, ctx)
            }
        }
    }

    fn rename_shortcut(&mut self, it: &Item, typed: &str, ctx: &mut Ctx) -> Reply {
        if typed.is_empty() || typed == it.label() {
            return Reply::none();
        }
        let (path, typed, undos) = (it.path.clone(), typed.to_string(), self.undos.clone());
        let work = move |gate: &Gate| {
            if !gate.change(&path) {
                return Ok(());
            }
            label_shortcut(&path, &typed, &undos)
        };
        let label = it.label().to_string();
        let path = it.path.clone();
        self.act(
            ctx,
            Action::changes(tr!("rename-shortcut-rename")),
            work,
            move |ex, done, ctx| {
                if let Err(e) = done {
                    log::warn!("explorer: rename {} failed: {e}", path.display());
                    return ex.message_box(
                        &tr!("rename-shortcut-rename"),
                        failed_text(&label, &e),
                        ctx,
                    );
                }
                ex.sync_undo();
                ex.refresh(ctx)
            },
        )
    }
}

/// Labels the shortcut at `path` `typed`, which has no undo and so ends the history `undos`: here,
/// since the answer of a rename past its deadline is dropped.
fn label_shortcut(
    path: &Path,
    typed: &str,
    undos: &reprisefs::undo::SharedUndo,
) -> std::io::Result<()> {
    reprisefs::apps::set_launcher_name(path, typed)
        .map_err(|e| reprisefs::netshare::met(path, e))?;
    undos.clear();
    Ok(())
}

/// The Rename dialog for several items: the form, and the items picked in view order with the
/// folder's other names, which the preview is planned against.
pub struct BatchRename {
    pub form: Form,
    pub(crate) fit: FormScroll,
    /// With whether each is a folder.
    picked: Vec<(PathBuf, bool)>,
    /// The pictures and films among them and in their folders, whose dates are read.
    pictures: HashSet<PathBuf>,
    folders: Folders,
    /// Those folders as far as the window shows them, until they are read: enough for a naming that
    /// takes each file by itself, whose downloads they tell.
    on_view: Vec<batchrename::Folder>,
    taken: Dates,
    changed: Dates,
    /// The items on view, and all files of the folders once these are read, each once and with
    /// whether it is a folder.
    others: Vec<(PathBuf, bool)>,
    /// The items' folders on drives that take fewer names than Linux
    /// ([`reprisefs::ops::unfit::picky`]), once the drives have answered.
    picky: HashMap<PathBuf, Picky>,
    /// Ends that read, and tells this dialog from a later one.
    stop: StopReads,
}

/// The folders of the files picked, read for the files that go along with them.
enum Folders {
    Reading(StopReads),
    Read(Vec<batchrename::Folder>),
    Failed(String),
}

/// When the items were taken or changed, read once the scheme that names by it is picked.
enum Dates {
    Unread,
    Reading(StopReads),
    Read(HashMap<PathBuf, Date>),
    Failed(String),
}

/// Ends the reads once dropped.
struct StopReads(Arc<AtomicBool>);

impl Drop for StopReads {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl BatchRename {
    fn options(&self, items: &batchrename::Items) -> batchrename::Options {
        let f = renamebox::fields(&self.form);
        batchrename::Options {
            scheme: match f.scheme {
                renamebox::Scheme::Front => batchrename::Scheme::Front(f.front),
                renamebox::Scheme::Number => batchrename::Scheme::Number {
                    base: f.base,
                    zeros: f.zeros,
                },
                renamebox::Scheme::Replace => batchrename::Scheme::Replace {
                    find: f.find,
                    with: f.with,
                    ignore_case: f.ignore_case,
                },
                renamebox::Scheme::Date | renamebox::Scheme::Changed => {
                    let dates = items.items.iter().map(|(path, _)| self.date(path));
                    batchrename::Scheme::Taken(dates.collect())
                }
            },
            keep_ext: f.keep_ext,
        }
    }

    /// The dates the picked scheme names by.
    fn dates(&self) -> Option<&Dates> {
        match renamebox::fields(&self.form).scheme {
            renamebox::Scheme::Date => Some(&self.taken),
            renamebox::Scheme::Changed => Some(&self.changed),
            _ => None,
        }
    }

    fn date(&self, path: &Path) -> Option<Date> {
        match self.dates() {
            Some(Dates::Read(dates)) => dates.get(path).copied(),
            _ => None,
        }
    }

    /// Without its extension a file says nothing of the one it belongs to, so each picked one is by
    /// itself then.
    fn naming(&self) -> Naming {
        let fields = renamebox::fields(&self.form);
        match fields.scheme {
            renamebox::Scheme::Date | renamebox::Scheme::Changed => Naming::New,
            _ if !fields.keep_ext => Naming::Apart,
            renamebox::Scheme::Number => Naming::New,
            renamebox::Scheme::Replace | renamebox::Scheme::Front => Naming::Changed,
        }
    }

    fn folders(&self) -> &[batchrename::Folder] {
        match &self.folders {
            Folders::Read(folders) => folders,
            _ => &self.on_view,
        }
    }

    /// The items to rename: those picked, and the files that go along with them.
    fn items(&self, naming: Naming) -> batchrename::Items {
        let dated = |path: &Path| self.date(path).is_some();
        batchrename::together(&self.picked, self.folders(), naming, dated)
    }

    fn plan(&self) -> (batchrename::Items, Vec<batchrename::Row>) {
        let items = self.items(self.naming());
        let renamed: HashSet<&Path> = items.items.iter().map(|(path, _)| path.as_path()).collect();
        let others: Vec<(&Path, bool)> = (self.others.iter())
            .map(|(path, is_dir)| (path.as_path(), *is_dir))
            .filter(|(path, _)| !renamed.contains(path))
            .collect();
        let rows = batchrename::plan(&items, &others, &self.picky, &self.options(&items));
        (items, rows)
    }

    /// What the new names wait for, or why there are none.
    fn waits(&self) -> Option<Vec<String>> {
        let alone = tr!("rename-replan-each-by-itself");
        let folders = match &self.folders {
            _ if self.naming() == Naming::Apart => None,
            Folders::Reading(_) => Some(tr!("rename-replan-reading-folder")),
            Folders::Failed(why) => Some(why.clone()),
            Folders::Read(_) => None,
        };
        match (folders, self.dates()) {
            (Some(why), None) => Some(vec![why, alone]),
            (Some(why), Some(_)) => Some(vec![why]),
            (None, Some(Dates::Failed(why))) => Some(vec![why.clone()]),
            (None, Some(Dates::Unread | Dates::Reading(_))) => Some(vec![renamebox::reading()]),
            (None, _) => None,
        }
    }

    /// The preview and OK follow the fields.
    pub fn replan(&mut self) {
        renamebox::follow(&mut self.form);
        let by_date = self.dates().is_some();
        let by_change = renamebox::fields(&self.form).scheme == renamebox::Scheme::Changed;
        if let Some(why) = self.waits() {
            renamebox::set_status(&mut self.form, "");
            why.iter()
                .for_each(|line| renamebox::add_note(&mut self.form, line));
            return;
        }
        let (items, rows) = self.plan();
        // A file that belongs to one which keeps its name may change by itself.
        let goes = |i: usize| {
            let with = items.with[i].map(|lead| rows[lead].changes());
            with.is_some_and(|changes| changes == rows[i].changes())
        };
        // The photos without a date come first, each with its files, where they are seen.
        let undated = |i: usize| {
            let (path, is_dir) = &items.items[items.with[i].unwrap_or(i)];
            by_date && !(by_change && *is_dir) && self.date(path).is_none()
        };
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by_key(|&i| !undated(i));
        let shown: Vec<renamebox::Row> = (order.into_iter().map(|i| (i, &rows[i])))
            .map(|(i, r)| {
                let along = goes(i);
                let (path, is_dir) = &items.items[i];
                let undated = undated(i) && !along;
                renamebox::Row {
                    note: match (along, undated) {
                        (true, _) => Some(tr!("rename-replan-along")),
                        (_, true) => Some(tr!("rename-replan-no-date")),
                        _ if !items.picked[i] => Some(tr!("rename-replan-not-picked")),
                        _ if r.changes() && items.apart.contains(path) => {
                            Some(tr!("rename-replan-apart"))
                        }
                        _ if by_change && *is_dir => Some(tr!("rename-replan-folder")),
                        _ => self.date(path).and_then(|date| match date.said {
                            Said::InFile => Some(tr!("rename-replan-date-in-file")),
                            Said::InName | Said::DayInName => {
                                Some(tr!("rename-replan-date-in-name"))
                            }
                            Said::Changed => None,
                        }),
                    },
                    undated,
                    old: r.old.clone(),
                    new: r.new.clone(),
                    problem: r.problem.as_ref().map(|p| match p {
                        batchrename::Problem::Character(bad) => tr!(
                            "rename-replan-bad-character",
                            char = if *bad == '/' { "/" } else { "nul" }
                        ),
                        batchrename::Problem::Unfit(what) => {
                            tr!("rename-replan-unfit", char = what.word())
                        }
                        batchrename::Problem::Invalid => tr!("rename-replan-not-a-valid-name"),
                        batchrename::Problem::Taken => tr!("rename-replan-name-in-use"),
                        batchrename::Problem::OtherFile => tr!("rename-replan-other-file"),
                    }),
                }
            })
            .collect();
        renamebox::set_preview(&mut self.form, &shown, batchrename::ready(&rows));
        let along = |i: &usize| rows[*i].changes() && goes(*i);
        let along = (0..rows.len()).filter(along).count();
        let left = batchrename::left(&items, &rows, self.folders());
        renamebox::set_files(&mut self.form, along, left, items.loading.len());
    }
}

impl Explorer {
    /// F2 or Rename with several items picked. Launchers are left out: their shown name is the
    /// one inside them, not the file's.
    pub(crate) fn begin_batch_rename(&mut self, ctx: &mut Ctx) -> Reply {
        let picked: Vec<&Item> = self
            .picked()
            .map(|(_, it)| it)
            .filter(|it| it.shortcut.is_none())
            .collect();
        let Some(first) = picked.first() else {
            return Reply::none();
        };
        let base = match first.is_dir {
            true => first.name.clone(),
            false => names::stem(&first.name).to_string(),
        };
        let others = (self.items.iter())
            .map(|it| (it.path.clone(), it.is_dir))
            .collect();
        let pictures: HashSet<PathBuf> = (picked.iter().filter(|it| crate::sortphotos::dated(it)))
            .map(|it| it.path.clone())
            .collect();
        let dirs: BTreeSet<PathBuf> = (picked.iter())
            .filter(|it| !it.is_dir)
            .filter_map(|it| it.path.parent().map(Path::to_path_buf))
            .collect();
        let picked: Vec<_> = (picked.iter())
            .map(|it| (it.path.clone(), it.is_dir))
            .collect();
        let mut on_view: BTreeMap<&Path, Vec<OsString>> = BTreeMap::new();
        for it in self.items.iter().filter(|it| !it.is_dir) {
            if let (Some(dir), Some(name)) = (it.path.parent(), it.path.file_name()) {
                on_view.entry(dir).or_default().push(name.to_owned());
            }
        }
        let on_view = (dirs.iter())
            .map(|dir| batchrename::Folder {
                dir: dir.clone(),
                pictures: Vec::new(),
                beside: Beside {
                    files: on_view.remove(dir.as_path()).unwrap_or_default(),
                    ..Beside::default()
                },
            })
            .collect();
        let named = crate::sortphotos::stems(picked.iter().map(|(path, _)| path.as_path()));
        let form = renamebox::form(&renamebox::Fields {
            scheme: renamebox::Scheme::Replace,
            find: String::new(),
            with: String::new(),
            ignore_case: false,
            front: String::new(),
            base,
            zeros: false,
            keep_ext: true,
        });
        let mut form = self.built(form);
        form.focus_id(renamebox::FIND);
        form.set_enabled(renamebox::DATE, !pictures.is_empty());
        form.set_enabled(renamebox::CHANGED, picked.iter().any(|(_, is_dir)| !is_dir));
        let stop = Arc::new(AtomicBool::new(false));
        let mut b = BatchRename {
            form,
            fit: renamebox::fit(),
            picked,
            pictures,
            folders: match dirs.is_empty() {
                true => Folders::Read(Vec::new()),
                false => Folders::Reading(StopReads(stop.clone())),
            },
            on_view,
            taken: Dates::Unread,
            changed: Dates::Unread,
            others,
            picky: HashMap::new(),
            stop: StopReads(Arc::new(AtomicBool::new(false))),
        };
        let all: BTreeSet<PathBuf> = (b.picked.iter())
            .filter_map(|(path, _)| path.parent().map(Path::to_path_buf))
            .collect();
        let drives = b.stop.0.clone();
        b.replan();
        let reply = self.raise(Dialog::BatchRename(Box::new(b)));
        self.spawn_read_job(ctx, move || {
            let picky = crate::sortphotos::picky(all, &drives);
            Box::new(move |ex: &mut Explorer, _: &mut Ctx| ex.rename_drives_read(&drives, picky))
        });
        if !dirs.is_empty() {
            let globs = self.globs.clone();
            self.spawn_read_job(ctx, move || {
                let read = crate::sortphotos::folders(dirs, &named, &globs, &stop);
                Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| match read {
                    Some(read) => ex.rename_folders_read(&stop, read, ctx),
                    None => Reply::none(),
                })
            });
        }
        reply
    }

    /// The `picky` folders of the dialog `stop` belongs to; one closed meanwhile takes none.
    fn rename_drives_read(
        &mut self,
        stop: &Arc<AtomicBool>,
        picky: HashMap<PathBuf, Picky>,
    ) -> Reply {
        match self.dialogs.up_mut() {
            Some(Dialog::BatchRename(b)) if Arc::ptr_eq(&b.stop.0, stop) && !picky.is_empty() => {
                b.picky = picky;
                b.replan();
                Reply::redraw_all()
            }
            _ => Reply::none(),
        }
    }

    /// What is beside the files of the dialog `stop` belongs to; one closed meanwhile takes none.
    fn rename_folders_read(
        &mut self,
        stop: &Arc<AtomicBool>,
        read: Result<Vec<batchrename::Folder>, (PathBuf, std::io::Error)>,
        ctx: &mut Ctx,
    ) -> Reply {
        let Some(Dialog::BatchRename(b)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        if !matches!(&b.folders, Folders::Reading(s) if Arc::ptr_eq(&s.0, stop)) {
            return Reply::none();
        }
        b.folders = match read {
            Ok(folders) => Folders::Read(folders),
            Err((dir, e)) => Folders::Failed(tr!(
                "rename-replan-folder-unread",
                name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy(),
                why = reprisekit::ioerr::why(&e)
            )),
        };
        // Every file that some way of naming brings.
        let items = b.items(Naming::New);
        if let Folders::Read(folders) = &b.folders {
            let known: HashSet<&Path> = b.others.iter().map(|(path, _)| path.as_path()).collect();
            let files = (folders.iter())
                .flat_map(|f| f.beside.files.iter().map(|name| f.dir.join(name)))
                .filter(|path| !known.contains(path.as_path()));
            let files: Vec<_> = files.map(|path| (path, false)).collect();
            b.others.extend(files);
            let there: HashSet<&PathBuf> = folders.iter().flat_map(|f| &f.pictures).collect();
            let brought = items.items.iter().map(|(path, _)| path);
            (b.pictures).extend(brought.filter(|path| there.contains(path)).cloned());
        }
        (b.form).set_enabled(renamebox::DATE, !b.pictures.is_empty());
        self.read_rename_dates(ctx);
        if let Some(Dialog::BatchRename(b)) = self.dialogs.up_mut() {
            b.replan();
        }
        Reply::redraw_all()
    }

    /// Starts reading the dates the Rename dialog's scheme names by, if any, unless that is under way
    /// or done; the preview follows once it is.
    fn read_rename_dates(&mut self, ctx: &Ctx) {
        let Some(Dialog::BatchRename(b)) = self.dialogs.up_mut() else {
            return;
        };
        // The photo of a file picked alone is known once the folders are read.
        if matches!(b.folders, Folders::Reading(_))
            || !matches!(b.dates(), Some(Dates::Unread | Dates::Failed(_)))
        {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let reading = Dates::Reading(StopReads(stop.clone()));
        let changed = renamebox::fields(&b.form).scheme == renamebox::Scheme::Changed;
        let paths = match changed {
            true => {
                b.changed = reading;
                let items = b.items(Naming::New).items;
                let files = items.into_iter().filter(|(_, is_dir)| !is_dir);
                files.map(|(path, _)| path).collect()
            }
            false => {
                b.taken = reading;
                b.pictures.iter().cloned().collect()
            }
        };
        self.spawn_read_job(ctx, move || {
            let read = crate::sortphotos::dates(paths, changed, &stop);
            Box::new(move |ex: &mut Explorer, _: &mut Ctx| match read {
                Some(read) => ex.rename_dates_read(&stop, read),
                None => Reply::none(),
            })
        });
    }

    /// The dates the dialog `stop` belongs to asked for; one closed meanwhile takes none.
    fn rename_dates_read(
        &mut self,
        stop: &Arc<AtomicBool>,
        read: std::io::Result<Vec<Photo>>,
    ) -> Reply {
        let Some(Dialog::BatchRename(b)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        let asked =
            |dates: &&mut Dates| matches!(dates, Dates::Reading(s) if Arc::ptr_eq(&s.0, stop));
        let Some(dates) = [&mut b.taken, &mut b.changed].into_iter().find(asked) else {
            return Reply::none();
        };
        *dates = match read {
            Ok(photos) => Dates::Read(
                (photos.into_iter())
                    .filter_map(|p| Some((p.path, p.taken?)))
                    .collect(),
            ),
            Err(e) => Dates::Failed(reprisekit::ioerr::why(&e)),
        };
        b.replan();
        Reply::redraw_all()
    }

    /// What the Rename dialog's form answered.
    pub(crate) fn batch_rename_answered(&mut self, out: form::Event, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::BatchRename(b)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        match out {
            // A row picked in the preview changes no name.
            form::Event::Changed(renamebox::PREVIEW) => Reply::redraw(),
            form::Event::Changed(id) => {
                if matches!(id, renamebox::DATE | renamebox::CHANGED) {
                    self.read_rename_dates(ctx);
                }
                if let Some(Dialog::BatchRename(b)) = self.dialogs.up_mut() {
                    b.replan();
                }
                Reply::redraw()
            }
            form::Event::Cancel | form::Event::Pressed(renamebox::CANCEL) => self.dismiss_up(ctx),
            form::Event::Default | form::Event::Pressed(renamebox::OK) => {
                if b.waits().is_some() {
                    return Reply::none();
                }
                let (items, rows) = b.plan();
                if !batchrename::ready(&rows) {
                    return Reply::none();
                }
                self.take_up();
                let dirs = items.items.iter().any(|(_, dir)| *dir);
                let paths: Vec<PathBuf> = items.items.into_iter().map(|(p, _)| p).collect();
                let tag = format!("reprise-rename-{}", std::process::id());
                let steps = batchrename::steps(&paths, &rows, &tag);
                let landed: Vec<PathBuf> = (paths.iter())
                    .zip(&rows)
                    .map(|(p, r)| p.with_file_name(&r.new))
                    .collect();
                let at = self.place.path();
                let work = move |gate: &Gate| {
                    if let Some(at) = &at
                        && !gate.change(at)
                    {
                        return (Vec::new(), None);
                    }
                    match batchrename::apply(&steps) {
                        Ok(()) => (undoables(steps), None),
                        Err(mut f) => {
                            f.error = reprisefs::netshare::met(&f.from, f.error);
                            (undoables(std::mem::take(&mut f.left)), Some(f))
                        }
                    }
                };
                let reply = self.act(
                    ctx,
                    Action::changes(tr!("rename-batch-rename-answered-rename")),
                    work,
                    move |ex, done, ctx| ex.batch_renamed(done, landed, dirs, ctx),
                );
                Reply {
                    redraw_all: true,
                    ..reply
                }
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    fn batch_renamed(
        &mut self,
        (undone, failed): (Vec<Undoable>, Option<batchrename::Failed>),
        landed: Vec<PathBuf>,
        dirs: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        self.record_undos(ctx, move |undos| undos.push_all(undone));
        if dirs && let Some(at) = self.place.path() {
            let place = crate::place::Place::from_path(&at);
            self.refill_tree_node(&place, ctx);
        }
        let reply = self.refresh(ctx);
        if let Some(f) = failed {
            log::warn!("explorer: rename {} failed: {}", f.from.display(), f.error);
            let name = f.from.file_name().unwrap_or_default().to_string_lossy();
            return self.message_box(
                &tr!("rename-batch-renamed-rename"),
                failed_text(&name, &f.error),
                ctx,
            );
        }
        if self.reading.is_none() {
            self.select_paths(&landed);
            self.refresh_chrome(ctx);
        }
        reply
    }
}

/// Renames `steps` did, each with the id of the item at its new name. Blocks on the file system.
fn undoables(steps: Vec<(PathBuf, PathBuf)>) -> Vec<Undoable> {
    (steps.into_iter())
        .map(|(from, to)| {
            let id = file_id(&to);
            Undoable::Rename { from, to, id }
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::place::Place;
    use crate::tests::{test_ctx, test_explorer};
    use reprisekit::controls::form::Control;

    fn names(dir: &std::path::Path) -> Vec<String> {
        let mut n: Vec<String> = std::fs::read_dir(dir)
            .expect("the folder")
            .map(|e| {
                e.expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        n.sort();
        n
    }

    /// The Rename dialog knows which files go along, and lists the new names.
    pub(crate) fn folders_read(ex: &mut Explorer, ctx: &mut Ctx) {
        crate::tests::wake_until(ex, ctx, |ex| match ex.dialog() {
            Some(Dialog::BatchRename(b)) => matches!(b.folders, Folders::Read(_)),
            _ => false,
        });
    }

    fn form_of(ex: &mut Explorer) -> &mut Form {
        match ex.dialogs.up_mut() {
            Some(Dialog::BatchRename(b)) => &mut b.form,
            _ => panic!("the Rename dialog is up"),
        }
    }

    fn type_into(ex: &mut Explorer, id: &'static str, text: &str, ctx: &mut Ctx) -> Reply {
        if let Some(Control::Edit { edit, .. }) = form_of(ex).item_mut(id).map(|i| &mut i.control) {
            *edit = TextEdit::new(text, false);
        }
        ex.dialog_outcome(form::Event::Changed(id), ctx)
    }

    fn preview(ex: &mut Explorer) -> Vec<String> {
        match &form_of(ex)
            .item(renamebox::PREVIEW)
            .expect("the list")
            .control
        {
            Control::ListBox { list, .. } => list.items.clone(),
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_key_past_a_drive_names_limit_raises_the_balloon_and_the_next_key_drops_it() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("a.txt"), "x").expect("write");
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let stick = reprisefs::udisks::Volume {
            fs_type: "vfat".into(),
            ..Default::default()
        };
        ex.open_relabel_box(0, stick, "HOLIDAY 202", &mut ctx);
        let typed = |ex: &mut Explorer, ctx: &mut Ctx, s: &str| {
            let k = KeyInput {
                sym: 0,
                utf8: Some(s.into()),
                mods: repriseapp::Mods::default(),
                edit: Some(EditKey::Insert(s.into())),
            };
            ex.rename_key(&k, ctx);
        };
        let (_, edit) = ex.sv.edit.as_mut().expect("the rename box");
        edit.key(EditKey::End { select: false });
        typed(&mut ex, &mut ctx, "6");
        assert_eq!(ex.sv.edit.as_ref().unwrap().1.text(), "HOLIDAY 202");
        assert_eq!(
            ex.rename_balloon.as_deref(),
            Some("This drive's name can be at most 11 characters long.")
        );
        let mut tree = reprisekit::access::Tree::window("", ctx.size);
        crate::window::access(&ex, &mut tree, &ctx);
        let said = "Name too long. This drive's name can be at most 11 characters long.";
        let role = reprisekit::access::accesskit::Role::Alert;
        assert!(
            tree.find(role, said).is_some(),
            "a reader hears the balloon"
        );
        let left = KeyInput {
            sym: keysym::LEFT,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: reprisekit::textedit::key_for(keysym::LEFT, false, false, None),
        };
        ex.rename_key(&left, &mut ctx);
        assert_eq!(ex.rename_balloon, None, "the next key drops it");
    }

    #[test]
    fn a_paste_cut_short_at_a_drive_names_limit_raises_the_balloon() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("a.txt"), "x").expect("write");
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let stick = reprisefs::udisks::Volume {
            fs_type: "vfat".into(),
            ..Default::default()
        };
        ex.open_relabel_box(0, stick, "HOLIDAY", &mut ctx);
        let (_, edit) = ex.sv.edit.as_mut().expect("the rename box");
        edit.key(EditKey::End { select: false });
        ex.ask_paste();
        assert!(ex.paste_text(" 2026 SUMMER").redraw);
        assert_eq!(ex.sv.edit.as_ref().unwrap().1.text(), "HOLIDAY 202");
        assert_eq!(
            ex.rename_balloon.as_deref(),
            Some("This drive's name can be at most 11 characters long.")
        );
        let (_, edit) = ex.sv.edit.as_mut().expect("the rename box");
        edit.key(EditKey::SelectAll);
        ex.ask_paste();
        ex.paste_text("SUMMER");
        assert_eq!(ex.rename_balloon, None, "a paste that fits drops it");
    }

    #[test]
    fn f2_on_one_item_renames_inline_and_on_several_opens_the_dialog() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for n in ["a.txt", "b.txt"] {
            std::fs::write(dir.path().join(n), "x").expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.selection.set_only(Some(0));
        ex.run(Command::Rename, &mut ctx);
        assert!(ex.sv.edit.is_some() && ex.dialog().is_none());
        ex.sv.edit = None;
        ex.run(Command::SelectAll, &mut ctx);
        ex.run(Command::Rename, &mut ctx);
        assert!(ex.sv.edit.is_none());
        assert!(matches!(ex.dialog(), Some(Dialog::BatchRename(_))));
        assert_eq!(ex.children()[0].title, "Rename");
    }

    #[test]
    fn a_rename_box_blinks_its_caret_alone_in_every_view() {
        use repriseapp::{App, Event, MAIN};
        use reprisekit::controls::shellview::Mode;
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("a.txt"), "x").expect("write");
        for mode in [
            Mode::List,
            Mode::Details,
            Mode::LargeThumbnails,
            Mode::Thumbnails,
            Mode::Tiles,
            Mode::Icons,
        ] {
            let mut ctx = test_ctx();
            let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
            ex.sv.mode = mode;
            ex.sv.selection.set_only(Some(0));
            ex.run(Command::Rename, &mut ctx);
            let mut app = crate::tests::window(ex);
            app.event(MAIN, Event::Focus(true), &mut ctx);
            let (whole, blink) = repriseapp::check_blink_for_tests(&mut app, MAIN, &mut ctx);
            assert!(blink * 50 < whole, "{mode:?}: {blink} of {whole} px");
        }
    }

    #[test]
    fn ctrl_y_renames_again_what_undo_named_back() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("a.txt"), "x").expect("write");
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.selection.set_only(Some(0));
        ex.run(Command::Rename, &mut ctx);
        let (_, edit) = ex.sv.edit.as_mut().expect("the rename box");
        *edit = TextEdit::new(edit.text().replacen('a', "b", 1), false);
        ex.commit_rename(&mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(ex.redo, None, "nothing to redo before an undo");

        ex.run(Command::Undo, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(names(dir.path()), ["a.txt"]);
        assert_eq!(
            (ex.undo, ex.redo),
            (None, Some(reprisefs::undo::Label::Rename))
        );

        ex.run(Command::Redo, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(names(dir.path()), ["b.txt"]);
        assert_eq!(
            (ex.undo, ex.redo),
            (Some(reprisefs::undo::Label::Rename), None)
        );
    }

    /// The label a shortcut's rename writes has no undo, so nothing older may be undone past it.
    #[test]
    fn a_renamed_shortcut_leaves_nothing_to_undo() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let link = dir.path().join("calc.desktop");
        let text = "[Desktop Entry]\nType=Application\nName=Calculator\nExec=calc\n";
        if let Err(e) = reprisefs::apps::write_launcher(&link, text) {
            eprintln!("SKIPPED: {} takes no user xattrs ({e})", link.display());
            return;
        }
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.undos.push(reprisefs::undo::Undoable::Rename {
            from: dir.path().join("a.txt"),
            to: dir.path().join("b.txt"),
            id: None,
        });
        ex.sync_undo();
        assert_eq!(ex.undo, Some(reprisefs::undo::Label::Rename));
        ex.sv.selection.set_only(Some(0));
        ex.run(Command::Rename, &mut ctx);
        let (_, edit) = ex.sv.edit.as_mut().expect("the rename box");
        *edit = TextEdit::new("Sums".to_string(), false);
        ex.commit_rename(&mut ctx);
        ex.finish_puts(&mut ctx);
        let text = std::fs::read_to_string(&link).expect("the shortcut");
        assert!(text.contains("Name=Sums"), "{text}");
        assert_eq!(ex.undo, None, "Undo is greyed");
    }

    #[test]
    fn a_shortcut_s_rename_ends_the_history_before_the_window_takes_its_answer() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let link = dir.path().join("calc.desktop");
        let text = "[Desktop Entry]\nType=Application\nName=Calculator\nExec=calc\n";
        if let Err(e) = reprisefs::apps::write_launcher(&link, text) {
            eprintln!("SKIPPED: {} takes no user xattrs ({e})", link.display());
            return;
        }
        let undos = reprisefs::undo::SharedUndo::default();
        undos.push(reprisefs::undo::Undoable::New(link.clone(), None));
        label_shortcut(&dir.path().join("gone.desktop"), "Sums", &undos).expect_err("no file");
        assert!(undos.label().is_some(), "nothing was renamed");
        label_shortcut(&link, "Sums", &undos).expect("renamed");
        assert_eq!(undos.label(), None);
    }

    #[test]
    fn undo_rename_leaves_a_different_file_that_took_the_new_name() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("a.txt"), "renamed").expect("write");
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.selection.set_only(Some(0));
        ex.run(Command::Rename, &mut ctx);
        let (_, edit) = ex.sv.edit.as_mut().expect("the rename box");
        *edit = TextEdit::new(edit.text().replacen('a', "b", 1), false);
        ex.commit_rename(&mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(names(dir.path()), ["b.txt"]);
        let b = dir.path().join("b.txt");
        std::fs::rename(&b, dir.path().join("c.txt")).expect("rename");
        std::fs::write(&b, "saved by another program").expect("write");

        ex.run(Command::Undo, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(names(dir.path()), ["b.txt", "c.txt"], "nothing renamed");
        assert_eq!(
            std::fs::read_to_string(&b).expect("read"),
            "saved by another program"
        );
        assert_eq!(ex.undo, None, "the entry is dropped");
    }

    #[test]
    fn numbering_renames_in_view_order_and_undo_restores_every_name() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for n in ["c.jpg", "a.png", "b.jpg", "keep.txt"] {
            std::fs::write(dir.path().join(n), n).expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let shown: Vec<String> = ex.items.iter().map(|it| it.name.clone()).collect();
        assert_eq!(shown, ["a.png", "b.jpg", "c.jpg", "keep.txt"]);
        for i in 0..3 {
            ex.sv.selection.set.insert(i);
        }
        ex.run(Command::Rename, &mut ctx);
        folders_read(&mut ex, &mut ctx);
        let f = form_of(&mut ex);
        f.set_check(renamebox::REPLACE, false);
        f.set_check(renamebox::NUMBER, true);
        ex.dialog_outcome(form::Event::Changed(renamebox::NUMBER), &mut ctx);
        type_into(&mut ex, renamebox::BASE, "Photo", &mut ctx);
        assert_eq!(
            preview(&mut ex),
            [
                "a.png  \u{2192}  Photo (1).png",
                "b.jpg  \u{2192}  Photo (2).jpg",
                "c.jpg  \u{2192}  Photo (3).jpg",
            ]
        );
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        assert!(ex.dialog().is_none());
        assert_eq!(
            names(dir.path()),
            [
                "Photo (1).png",
                "Photo (2).jpg",
                "Photo (3).jpg",
                "keep.txt"
            ]
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("Photo (3).jpg")).expect("read"),
            "c.jpg"
        );
        assert_eq!(ex.sv.selection.len(), 3, "the renamed items stay picked");
        ex.finish_puts(&mut ctx);
        assert_eq!(ex.undo, Some(reprisefs::undo::Label::Rename));

        ex.run(Command::Undo, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(names(dir.path()), ["a.png", "b.jpg", "c.jpg", "keep.txt"]);
        assert_eq!(ex.undo, None, "one undo restores the whole batch");
    }

    #[test]
    fn photos_take_their_dates_as_names_and_one_without_a_date_says_so() {
        use crate::sortphotos::tests::{folder, listed};
        let mut ctx = test_ctx();
        let (t, mut ex) = folder(&mut ctx);
        std::fs::copy(t.path().join("a.jpg"), t.path().join("b.jpg")).expect("copy");
        let before = listed(t.path());
        ex.run(Command::SelectAll, &mut ctx);
        ex.run(Command::Rename, &mut ctx);
        let form = form_of(&mut ex);
        form.set_check(renamebox::REPLACE, false);
        form.set_check(renamebox::DATE, true);
        ex.dialog_outcome(form::Event::Changed(renamebox::DATE), &mut ctx);
        let read = |ex: &Explorer| match ex.dialog() {
            Some(Dialog::BatchRename(b)) => matches!(b.taken, Dates::Read(_)),
            _ => false,
        };
        crate::tests::wake_until(&mut ex, &mut ctx, read);
        let shown = preview(&mut ex);
        assert!(
            shown[3].ends_with("2024-07-15 20.05.00 (2).jpg"),
            "{shown:?}"
        );
        let Some(Control::ListBox { list, .. }) = form_of(&mut ex)
            .item(renamebox::PREVIEW)
            .map(|i| &i.control)
        else {
            unreachable!()
        };
        let noted: Vec<&str> = (list.items.iter().zip(&list.detail))
            .filter(|(_, note)| *note == "no date")
            .filter_map(|(row, _)| row.split(' ').next())
            .collect();
        assert_eq!(noted, ["notes.txt", "undated.jpg"]);
        assert_eq!(list.detail[..2], ["no date"; 2], "the first in the list");
        assert_eq!(list.detail[2], "date in the file");
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_some());
        assert_eq!(
            listed(t.path()),
            [
                "2023-01-01 00.00.00.jpg",
                "2024-07-15 20.05.00 (2).jpg",
                "2024-07-15 20.05.00 (3).jpg",
                "2024-07-15 20.05.00.jpg",
                "notes.txt",
                "undated.jpg"
            ]
        );
        ex.run(Command::Undo, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        assert_eq!(listed(t.path()), before);
    }

    #[test]
    fn a_raw_file_without_a_type_and_its_edits_get_one_number() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for n in ["a.gpr", "a.xmp", "b.jpg"] {
            std::fs::write(dir.path().join(n), n).expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = crate::sortphotos::tests::opened(dir.path(), &mut ctx);
        for it in ex.items.iter_mut().filter(|it| it.name.starts_with('a')) {
            it.mime = None;
        }
        ex.sv.selection.set = (0..ex.items.len()).collect();
        ex.run(Command::Rename, &mut ctx);
        folders_read(&mut ex, &mut ctx);
        let form = form_of(&mut ex);
        form.set_check(renamebox::REPLACE, false);
        form.set_check(renamebox::NUMBER, true);
        ex.dialog_outcome(form::Event::Changed(renamebox::NUMBER), &mut ctx);
        assert_eq!(
            preview(&mut ex),
            [
                "a.gpr  \u{2192}  a (1).gpr",
                "a.xmp  \u{2192}  a (1).xmp",
                "b.jpg  \u{2192}  a (2).jpg",
            ]
        );
    }

    #[test]
    fn a_photo_picked_brings_its_files_and_undo_names_them_back() {
        use crate::sortphotos::tests::{listed, opened, photo};
        let dir = tempfile::tempdir().expect("a temp dir");
        let at = |n: &str| dir.path().join(n);
        for n in ["a.jpg", "b.jpg"] {
            std::fs::write(at(n), photo("2024:07:15 20:05:00")).expect("write");
        }
        for n in ["a.jpg.xmp", "a.nef", "a.nef.xmp", "b.xmp", "c.nef"] {
            std::fs::write(at(n), n).expect("write");
        }
        let before = listed(dir.path());
        let mut ctx = test_ctx();
        let mut ex = opened(dir.path(), &mut ctx);
        let pick = ["a.jpg", "b.xmp"];
        ex.sv.selection.set = (0..ex.items.len())
            .filter(|&i| pick.contains(&ex.items[i].name.as_str()))
            .collect();
        ex.run(Command::Rename, &mut ctx);
        let form = form_of(&mut ex);
        form.set_check(renamebox::REPLACE, false);
        form.set_check(renamebox::DATE, true);
        ex.dialog_outcome(form::Event::Changed(renamebox::DATE), &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| match ex.dialog() {
            Some(Dialog::BatchRename(b)) => matches!(b.taken, Dates::Read(_)),
            _ => false,
        });
        let check = |ex: &mut Explorer, id, on, ctx: &mut Ctx| {
            form_of(ex).set_check(id, on);
            ex.dialog_outcome(form::Event::Changed(id), ctx);
        };
        check(&mut ex, renamebox::DATE, false, &mut ctx);
        check(&mut ex, renamebox::NUMBER, true, &mut ctx);
        check(&mut ex, renamebox::KEEP_EXT, false, &mut ctx);
        let alone = ["a.jpg  \u{2192}  a (1)", "b.xmp  \u{2192}  a (2)"];
        assert_eq!(
            preview(&mut ex),
            alone,
            "without extensions, only what is picked"
        );
        let Control::Label { text, .. } =
            &form_of(&mut ex).item(renamebox::STATUS).unwrap().control
        else {
            unreachable!()
        };
        assert_eq!(text, "3 files named after another one keep their names.");
        check(&mut ex, renamebox::NUMBER, false, &mut ctx);
        check(&mut ex, renamebox::DATE, true, &mut ctx);
        assert_eq!(
            preview(&mut ex),
            [
                "a.jpg  \u{2192}  2024-07-15 20.05.00.jpg",
                "a.jpg.xmp  \u{2192}  2024-07-15 20.05.00.jpg.xmp",
                "a.nef  \u{2192}  2024-07-15 20.05.00.nef",
                "a.nef.xmp  \u{2192}  2024-07-15 20.05.00.nef.xmp",
                "b.jpg  \u{2192}  2024-07-15 20.05.00 (2).jpg",
                "b.xmp  \u{2192}  2024-07-15 20.05.00 (2).xmp",
            ]
        );
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_some());
        assert_eq!(
            std::fs::read_to_string(at("2024-07-15 20.05.00.nef.xmp")).expect("read"),
            "a.nef.xmp"
        );
        assert_eq!(listed(dir.path()).len(), before.len());
        ex.run(Command::Undo, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        assert_eq!(listed(dir.path()), before);
    }

    #[test]
    fn a_dialog_cut_short_keeps_its_buttons_and_takes_rows_of_the_preview() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for n in ["a.txt", "b.txt"] {
            std::fs::write(dir.path().join(n), n).expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.selection.set = [0, 1].into();
        ex.run(Command::Rename, &mut ctx);
        let win = ex.dialog_win();
        let full = renamebox::CLIENT;
        for (height, scrolls) in [(full.1, false), (full.1 - 40, false), (300, true)] {
            ctx.size = (full.0, height);
            ex.event(win, repriseapp::Event::Blink, &mut ctx);
            let Some(Dialog::BatchRename(b)) = ex.dialogs.up() else {
                panic!("the dialog is up")
            };
            assert_eq!(b.fit.scrolls(&b.form), scrolls, "{height}");
            for id in [renamebox::OK, renamebox::CANCEL] {
                let r = b.form.item(id).expect("a button").rect;
                assert!(r.bottom() < height, "{id} {r:?} in {height}");
            }
        }
    }

    #[test]
    fn subtitles_take_their_films_number_a_download_keeps_its_name_and_one_undo_takes_all_back() {
        use crate::sortphotos::tests::{listed, opened};
        let dir = tempfile::tempdir().expect("a temp dir");
        for n in [
            "a.jpg",
            "a.nef",
            "a.nef.part",
            "big.iso.part",
            "film.mkv",
            "film.srt",
        ] {
            std::fs::write(dir.path().join(n), n).expect("write");
        }
        let before = listed(dir.path());
        let mut ctx = test_ctx();
        let mut ex = opened(dir.path(), &mut ctx);
        ex.sv.selection.set = (0..ex.items.len())
            .filter(|&i| ex.items[i].name != "film.mkv")
            .collect();
        ex.run(Command::Rename, &mut ctx);
        folders_read(&mut ex, &mut ctx);
        let form = form_of(&mut ex);
        form.set_check(renamebox::REPLACE, false);
        form.set_check(renamebox::NUMBER, true);
        type_into(&mut ex, renamebox::BASE, "Movie", &mut ctx);
        assert_eq!(
            preview(&mut ex),
            [
                "a.jpg  \u{2192}  Movie (1).jpg",
                "film.mkv  \u{2192}  Movie (2).mkv",
                "film.srt  \u{2192}  Movie (2).srt",
            ]
        );
        for text in [
            "1 file goes along with the one it belongs to.",
            "2 downloads are not finished and keep their names.",
        ] {
            assert!(says(&mut ex, text), "{text}");
        }
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_some());
        let renamed = [
            "Movie (1).jpg",
            "Movie (2).mkv",
            "Movie (2).srt",
            "a.nef",
            "a.nef.part",
            "big.iso.part",
        ];
        assert_eq!(listed(dir.path()), renamed);
        ex.run(Command::Undo, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        assert_eq!(listed(dir.path()), before);
    }

    fn picks(ex: &mut Explorer, names: &[&str]) {
        ex.sv.selection.set = (0..ex.items.len())
            .filter(|&i| names.contains(&ex.items[i].name.as_str()))
            .collect();
    }

    fn enabled(ex: &mut Explorer, id: &'static str) -> bool {
        match form_of(ex).item(id).map(|i| &i.control) {
            Some(Control::Button { enabled, .. } | Control::Label { enabled, .. }) => *enabled,
            _ => panic!("{id}"),
        }
    }

    fn says(ex: &mut Explorer, text: &str) -> bool {
        let mut items = form_of(ex).items.iter().map(|it| &it.control);
        items.any(|c| matches!(c, Control::Label { text: t, .. } if t == text))
    }

    #[test]
    fn a_film_and_its_subtitles_may_take_the_name_of_a_folder() {
        use crate::sortphotos::tests::{listed, opened};
        let dir = tempfile::tempdir().expect("a temp dir");
        for n in ["clip.mkv", "clip.srt"] {
            std::fs::write(dir.path().join(n), n).expect("write");
        }
        std::fs::create_dir(dir.path().join("Holiday")).expect("mkdir");
        let mut ctx = test_ctx();
        let mut ex = opened(dir.path(), &mut ctx);
        picks(&mut ex, &["clip.mkv", "clip.srt"]);
        ex.run(Command::Rename, &mut ctx);
        folders_read(&mut ex, &mut ctx);
        type_into(&mut ex, renamebox::FIND, "clip", &mut ctx);
        type_into(&mut ex, renamebox::WITH, "Holiday", &mut ctx);
        assert!(enabled(&mut ex, renamebox::OK), "{:?}", preview(&mut ex));
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_some());
        let films = ["Holiday.mkv", "Holiday.srt"];
        assert!(
            films
                .iter()
                .all(|n| listed(dir.path()).contains(&n.to_string()))
        );
    }

    #[test]
    fn without_extensions_names_wait_for_no_folder_and_downloads_on_view_keep_theirs() {
        use crate::sortphotos::tests::{listed, opened};
        let dir = tempfile::tempdir().expect("a temp dir");
        let files = ["a.txt", "b.iso", "b.iso.part", "c.txt"];
        for n in files {
            std::fs::write(dir.path().join(n), n).expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = opened(dir.path(), &mut ctx);
        picks(&mut ex, &files[..3]);
        ex.run(Command::Rename, &mut ctx);
        form_of(&mut ex).set_check(renamebox::REPLACE, false);
        form_of(&mut ex).set_check(renamebox::NUMBER, true);
        type_into(&mut ex, renamebox::BASE, "P", &mut ctx);
        assert!(!enabled(&mut ex, renamebox::OK), "a file may bring others");
        form_of(&mut ex).set_check(renamebox::KEEP_EXT, false);
        ex.dialog_outcome(form::Event::Changed(renamebox::KEEP_EXT), &mut ctx);
        assert_eq!(preview(&mut ex), ["a.txt  \u{2192}  P (1)"]);
        assert!(says(
            &mut ex,
            "1 download is not finished and keeps its name."
        ));
        assert!(enabled(&mut ex, renamebox::OK));
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_some());
        assert_eq!(
            listed(dir.path()),
            ["P (1)", "b.iso", "b.iso.part", "c.txt"]
        );
    }

    #[test]
    fn a_folder_that_cannot_be_read_says_so_and_stops_only_names_with_extensions() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let at = dir.path().join("Photos");
        std::fs::create_dir(&at).expect("mkdir");
        for n in ["a.txt", "b.txt"] {
            std::fs::write(at.join(n), n).expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = crate::sortphotos::tests::opened(&at, &mut ctx);
        picks(&mut ex, &["a.txt", "b.txt"]);
        std::fs::rename(&at, dir.path().join("away")).expect("rename");
        ex.run(Command::Rename, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| match ex.dialog() {
            Some(Dialog::BatchRename(b)) => matches!(b.folders, Folders::Failed(_)),
            _ => false,
        });
        for text in [
            "Cannot read the folder Photos: The file or folder no longer exists",
            "With Keep extensions off, each file is renamed by itself.",
        ] {
            assert!(says(&mut ex, text), "{text}");
        }
        form_of(&mut ex).set_check(renamebox::KEEP_EXT, false);
        type_into(&mut ex, renamebox::FIND, "txt", &mut ctx);
        assert_eq!(preview(&mut ex).len(), 2);
        assert!(enabled(&mut ex, renamebox::OK));
    }

    #[test]
    fn the_preview_says_which_files_were_not_picked_and_which_go_without_theirs() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for n in ["film.en.srt", "film.mkv", "song.lrc", "song.mp3"] {
            std::fs::write(dir.path().join(n), n).expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = crate::sortphotos::tests::opened(dir.path(), &mut ctx);
        picks(&mut ex, &["film.en.srt", "song.lrc"]);
        ex.run(Command::Rename, &mut ctx);
        folders_read(&mut ex, &mut ctx);
        let notes = |ex: &mut Explorer| match &form_of(ex).item(renamebox::PREVIEW).unwrap().control
        {
            Control::ListBox { list, .. } => list.detail.clone(),
            _ => unreachable!(),
        };
        type_into(&mut ex, renamebox::FIND, ".en", &mut ctx);
        assert_eq!(notes(&mut ex), ["not picked", "", ""]);
        assert_eq!(preview(&mut ex)[1], "film.en.srt  \u{2192}  film.srt");
        let along = "1 file goes along with the one it belongs to.";
        assert!(!says(&mut ex, along), "it changes by itself");
        form_of(&mut ex).set_check(renamebox::REPLACE, false);
        form_of(&mut ex).set_check(renamebox::NUMBER, true);
        ex.dialog_outcome(form::Event::Changed(renamebox::NUMBER), &mut ctx);
        let want = ["not picked", "goes along", "without its file"];
        assert_eq!(notes(&mut ex), want);
        assert!(says(&mut ex, along));
    }

    #[test]
    fn a_text_in_front_and_leading_zeros_name_every_file_and_one_undo_takes_them_back() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for n in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(dir.path().join(n), n).expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.selection.set.extend([0, 1]);
        ex.run(Command::Rename, &mut ctx);
        folders_read(&mut ex, &mut ctx);
        let pick = |ex: &mut Explorer, scheme, ctx: &mut Ctx| {
            for id in [renamebox::REPLACE, renamebox::FRONT, renamebox::NUMBER] {
                form_of(ex).set_check(id, id == scheme);
            }
            ex.dialog_outcome(form::Event::Changed(scheme), ctx);
        };
        pick(&mut ex, renamebox::NUMBER, &mut ctx);
        assert_eq!(preview(&mut ex)[0], "a.txt  \u{2192}  a (1).txt");
        form_of(&mut ex).set_check(renamebox::ZEROS, true);
        ex.dialog_outcome(form::Event::Changed(renamebox::ZEROS), &mut ctx);
        assert_eq!(preview(&mut ex)[0], "a.txt  \u{2192}  a (01).txt");
        pick(&mut ex, renamebox::FRONT, &mut ctx);
        type_into(&mut ex, renamebox::FRONT_TEXT, "2024 ", &mut ctx);
        if let Some(Dialog::BatchRename(b)) = ex.dialogs.up_mut() {
            assert!(b.picky.is_empty());
            b.picky.insert(dir.path().to_path_buf(), Picky::Strict);
        }
        type_into(&mut ex, renamebox::FRONT_TEXT, "10:15 ", &mut ctx);
        let why = |ex: &mut Explorer| match &form_of(ex).item(renamebox::PREVIEW).unwrap().control {
            Control::ListBox { list, .. } => list.detail[0].clone(),
            _ => unreachable!(),
        };
        assert_eq!(why(&mut ex), "drive refuses :");
        type_into(&mut ex, renamebox::FRONT_TEXT, "2024 ", &mut ctx);
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        assert_eq!(names(dir.path()), ["2024 a.txt", "2024 b.txt", "c.txt"]);
        ex.run(Command::Undo, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        assert_eq!(names(dir.path()), ["a.txt", "b.txt", "c.txt"]);
    }

    #[test]
    fn any_file_takes_the_date_it_was_changed_and_a_folder_keeps_its_name() {
        use crate::sortphotos::tests::{listed, opened};
        let dir = tempfile::tempdir().expect("a temp dir");
        let at = |n: &str| dir.path().join(n);
        let when = |secs| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        for (n, secs) in [
            ("a.jpg", 1_600_000_000),
            ("a.jpg.xmp", 1_700_000_000),
            ("bill.pdf", 1_600_000_000),
            ("old.pdf", 0),
        ] {
            let file = std::fs::File::create(at(n)).expect("create");
            file.set_modified(when(secs)).expect("a date");
        }
        std::fs::create_dir(at("Bills")).expect("mkdir");
        let before = listed(dir.path());
        let mut ctx = test_ctx();
        let mut ex = opened(dir.path(), &mut ctx);
        ex.sv.selection.set = (0..ex.items.len())
            .filter(|&i| ex.items[i].name != "a.jpg.xmp")
            .collect();
        ex.run(Command::Rename, &mut ctx);
        let form = form_of(&mut ex);
        form.set_check(renamebox::REPLACE, false);
        form.set_check(renamebox::CHANGED, true);
        ex.dialog_outcome(form::Event::Changed(renamebox::CHANGED), &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| match ex.dialog() {
            Some(Dialog::BatchRename(b)) => matches!(b.changed, Dates::Read(_)),
            _ => false,
        });
        let date = reprisefs::bydate::stem(reprisefs::bydate::changed(&at("a.jpg")).unwrap());
        assert!(date.starts_with("2020-09-13"), "{date}");
        let Control::ListBox { list, .. } =
            &form_of(&mut ex).item(renamebox::PREVIEW).unwrap().control
        else {
            unreachable!()
        };
        let rows: Vec<_> = list
            .items
            .iter()
            .map(String::as_str)
            .zip(&list.detail)
            .collect();
        let row = |old: &str, new: &str| format!("{old}  \u{2192}  {new}");
        let want = [
            (row("old.pdf", "old.pdf"), "no date"),
            (row("Bills", "Bills"), "folders keep their names"),
            (row("a.jpg", &format!("{date}.jpg")), ""),
            (row("a.jpg.xmp", &format!("{date}.jpg.xmp")), "goes along"),
            (row("bill.pdf", &format!("{date}.pdf")), ""),
        ];
        let rows: Vec<_> = rows
            .into_iter()
            .map(|(r, d)| (r.to_string(), d.as_str()))
            .collect();
        assert_eq!(rows, want);
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_some());
        assert!(at(&format!("{date}.jpg.xmp")).exists());
        ex.run(Command::Undo, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        assert_eq!(listed(dir.path()), before);
    }

    #[test]
    fn a_clash_with_another_item_blocks_ok() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for n in ["x1.txt", "x2.txt", "y1.txt"] {
            std::fs::write(dir.path().join(n), "x").expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.selection.set.extend([0, 1]);
        ex.run(Command::Rename, &mut ctx);
        folders_read(&mut ex, &mut ctx);
        type_into(&mut ex, renamebox::FIND, "x", &mut ctx);
        type_into(&mut ex, renamebox::WITH, "y", &mut ctx);
        let enabled = |ex: &mut Explorer| match &form_of(ex).item(renamebox::OK).unwrap().control {
            Control::Button { enabled, .. } => *enabled,
            _ => unreachable!(),
        };
        assert!(!enabled(&mut ex), "y1.txt is kept by the item not picked");
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        assert!(
            ex.dialog().is_some(),
            "Enter does nothing while a name clashes"
        );
        assert_eq!(names(dir.path()), ["x1.txt", "x2.txt", "y1.txt"]);
        type_into(&mut ex, renamebox::WITH, "z", &mut ctx);
        assert!(enabled(&mut ex));
        ex.dialog_outcome(form::Event::Pressed(renamebox::OK), &mut ctx);
        assert_eq!(names(dir.path()), ["y1.txt", "z1.txt", "z2.txt"]);
    }

    #[test]
    fn a_late_refusal_leaves_a_rename_box_opened_since_on_its_own_item() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for name in ["a.txt", "c.txt"] {
            std::fs::write(dir.path().join(name), "x").expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let it = ex.items[0].clone();
        ex.sv.edit = Some((1, TextEdit::new("typing", false)));
        let taken = std::io::Error::from(std::io::ErrorKind::AlreadyExists);

        let typed = Typed {
            tree: false,
            from: it.path,
            text: "b.txt".into(),
        };
        ex.rename_done(&typed, dir.path().join("b.txt"), Err(taken), &mut ctx);

        assert!(ex.dialog().is_some(), "the box says why");
        let (i, edit) = ex.sv.edit.as_ref().expect("the other rename box");
        assert_eq!((*i, edit.text()), (1, "typing"));
    }
}
