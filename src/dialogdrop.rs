//! Another program's drag over one of Reprise's text fields. A dialog's field takes it as text, or
//! files as their paths on one line; the launcher's and the Start menu's search fields and a rename
//! box take files by name. The data comes over a pipe as `dnddrop`'s does; the drop is always a
//! copy.

use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use reprisefs::dropdata::{self, Dropped};
use reprisekit::textedit::DropLine;
use smithay::{
    input::dnd::{DndAction, Source},
    reexports::wayland_server::protocol::wl_data_device_manager::DndAction as WlDndAction,
    utils::{IsAlive, Logical, Point},
};

use crate::{compositor::State, dnd::DragSource as SeatSource, input::Hit};

/// The text mimes a field reads, best first.
const TEXT_MIMES: [&str; 3] = [dropdata::TEXT_UTF8, "text/plain", "UTF8_STRING"];

/// A drag over a field, and the mime the drop is read as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldOver {
    field: Field,
    mime: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    /// A dialog's field, by `DialogView::id`.
    Dialog(u64),
    Launcher,
    StartPanel,
    Rename(usize),
}

/// What a field takes of a URI list. None refuses a `sandboxed` program's that is empty or names a
/// file outside the document portal, as such a path is one inside its sandbox.
fn listed(bytes: &[u8], sandboxed: bool) -> Option<Vec<Dropped>> {
    let items = dropdata::decode(dropdata::URI_LIST, bytes);
    if !sandboxed {
        return Some(items);
    }
    let taken = |d| match d {
        Dropped::File(p) => dropdata::portal_exported(&p).map(Dropped::File),
        Dropped::Url { .. } => Some(d),
        Dropped::Picture { .. } => None,
    };
    let items: Option<Vec<Dropped>> = items.into_iter().map(taken).collect();
    items.filter(|i| !i.is_empty())
}

/// The mime a field reads a drag offering `offered` as: a file manager's URI list (its paths),
/// else UTF-8 text (a browser's link drops its text).
pub fn field_mime<S: AsRef<str>>(offered: &[S]) -> Option<&'static str> {
    let has = |mime: &str| offered.iter().any(|m| m.as_ref() == mime);
    let link = dropdata::pick_mime(offered).is_some_and(dropdata::is_link_mime);
    if has(dropdata::URI_LIST) && !link {
        return Some(dropdata::URI_LIST);
    }
    TEXT_MIMES.into_iter().find(|m| has(m))
}

/// The line a field takes for a URI list's files and links, a path holding a space quoted
/// ([`reprisekit::textedit::paths_line`]).
fn field_line(items: &[Dropped]) -> String {
    let items: Vec<String> = (items.iter())
        .map(|d| match d {
            Dropped::File(p) => p.to_string_lossy().into_owned(),
            Dropped::Url { url, .. } => url.clone(),
            Dropped::Picture { name, .. } => name.clone(),
        })
        .collect();
    reprisekit::textedit::paths_line(&items)
}

/// The line a name field (a search query, a rename box) takes for a URI list: its files by their
/// names and its links whole, space-separated.
fn name_line(items: &[Dropped]) -> String {
    let names: Vec<String> = (items.iter())
        .map(|d| match d {
            Dropped::File(p) => {
                p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()
            }
            Dropped::Url { url, .. } => url.clone(),
            Dropped::Picture { name, .. } => name.clone(),
        })
        .collect();
    names.join(" ")
}

impl State {
    /// The field under `pos` takes another program's drag: it shows the drop caret where it has
    /// one, and the source hears a copy. Returns the copy cursor, or None where no field takes it.
    pub fn field_over(
        &mut self,
        source: &SeatSource,
        hit: &Hit,
        pos: Point<f64, Logical>,
    ) -> Option<&'static [&'static str]> {
        let taken = self.field_under(source, hit, pos);
        let Some(over) = taken else {
            self.field_left();
            return None;
        };
        self.target_left();
        let before = self.dnd.drops.field.replace(over);
        if let Some(b) = before
            && b.field != over.field
        {
            self.field_let_go(b);
        }
        if before.map(|b| b.mime) != Some(over.mime) {
            source.accepted(Some(over.mime.to_string()));
            source.choose_action(DndAction::Copy);
        }
        Some(crate::dnd::cursor_for(true, DndAction::Copy, false))
    }

    fn field_under(
        &mut self,
        source: &SeatSource,
        hit: &Hit,
        pos: Point<f64, Logical>,
    ) -> Option<FieldOver> {
        if self.desktop_locked() {
            return None;
        }
        let meta = source.metadata()?;
        let mime = field_mime(&meta.mime_types)?;
        let allowed = crate::dnddrop::source_actions(&meta.dnd_actions);
        if !allowed.contains(WlDndAction::Copy) {
            return None;
        }
        let field = match *hit {
            Hit::Dialog { index, .. } => self.dialog_field_under(index, pos)?,
            Hit::Launcher { hit: reprisekit::controls::launcher::Hit::Field } => Field::Launcher,
            Hit::StartPanel { spot: Some(reprisekit::startpanel::Spot::Search) } => {
                Field::StartPanel
            }
            Hit::Desktop { .. } => self.rename_field_under(pos)?,
            _ => return None,
        };
        Some(FieldOver { field, mime })
    }

    fn dialog_field_under(&mut self, index: usize, pos: Point<f64, Logical>) -> Option<Field> {
        if index + 1 != self.dialogs.views.len() {
            return None;
        }
        let v = &mut self.dialogs.views[index];
        let px = self.config.theme.fonts.size_px;
        let at = (pos.x as i32 - v.x, pos.y as i32 - v.y);
        let takes = v.dialog.drag_over(at.0, at.1, &self.text, px);
        let field = Field::Dialog(v.id);
        if takes || self.dnd.drops.field.is_some_and(|f| f.field == field) {
            self.redraw_dialog(index);
        }
        takes.then_some(field)
    }

    /// The rename box under `pos`: it shows a drop caret at the character there.
    fn rename_field_under(&mut self, pos: Point<f64, Logical>) -> Option<Field> {
        let b = self.rename_box()?;
        if !b.contains(pos.x, pos.y) {
            return None;
        }
        let at = b.index_at(&self.text, pos.x, pos.y);
        let view = self.desktop.as_mut()?;
        let index = view.rename.as_ref()?.0;
        if view.rename_drop.replace(at) != Some(at) {
            self.relayout_desktop();
        }
        Some(Field::Rename(index))
    }

    /// The drag left the field: its drop caret goes, and the source hears nothing takes it here.
    pub fn field_left(&mut self) {
        let Some(was) = self.dnd.drops.field.take() else {
            return;
        };
        self.field_let_go(was);
        if let Some(source) = self.drag_source() {
            source.forget_target();
            source.choose_action(DndAction::None);
        }
    }

    /// The drag timer: a drag resting at a dialog field's edge scrolls it a step.
    pub fn field_tick(&mut self) {
        let Some(FieldOver { field: Field::Dialog(id), .. }) = self.dnd.drops.field else {
            return;
        };
        let Some(i) = self.dialog_index(id) else {
            return;
        };
        let v = &mut self.dialogs.views[i];
        let px = self.config.theme.fonts.size_px;
        if v.dialog.drag_tick(&self.text, px) {
            self.redraw_dialog(i);
        }
    }

    /// When `dropped`, the data is asked for from an idle, as this runs under the pointer's lock;
    /// the field keeps its drop caret and view until it is in.
    pub fn field_drag_ended(&mut self, source: &SeatSource, dropped: bool) -> bool {
        let Some(over) = self.dnd.drops.field.take() else {
            return false;
        };
        if dropped {
            let source = source.clone();
            self.handle.insert_idle(move |state| state.field_released(source, over));
        } else {
            self.field_let_go(over);
        }
        true
    }

    fn field_let_go(&mut self, over: FieldOver) {
        match over.field {
            Field::Dialog(id) => {
                if let Some(i) = self.dialog_index(id)
                    && self.dialogs.views[i].dialog.drag_leave()
                {
                    self.redraw_dialog(i);
                }
            }
            Field::Rename(_) => {
                if self.desktop.as_mut().is_some_and(|d| d.rename_drop.take().is_some()) {
                    self.relayout_desktop();
                }
            }
            Field::Launcher | Field::StartPanel => {}
        }
    }

    fn field_alive(&self, field: Field) -> bool {
        match field {
            Field::Dialog(id) => self.dialog_index(id).is_some(),
            Field::Launcher => self.launcher.is_some(),
            Field::StartPanel => self.start_panel.is_some(),
            Field::Rename(i) => {
                self.desktop.as_ref().and_then(|d| d.rename.as_ref()).is_some_and(|(r, _)| *r == i)
            }
        }
    }

    fn field_released(&mut self, source: SeatSource, over: FieldOver) {
        if !source.alive() {
            self.field_let_go(over);
            return;
        }
        if self.desktop_locked() || !self.field_alive(over.field) {
            source.refuse();
            self.field_let_go(over);
            return;
        }
        source.drop_performed();
        self.field_read(source, over);
    }

    /// Reads on a drop read's thread, then hands the data to `field_received`. A read still waiting
    /// for a thread after [`crate::fsjobs::FsJobs::drop_wait`] is refused, as a failed one is, and
    /// never runs.
    fn field_read(&mut self, source: SeatSource, over: FieldOver) {
        let (read, write) = match std::io::pipe() {
            Ok((r, w)) => (OwnedFd::from(r), OwnedFd::from(w)),
            Err(e) => {
                log::warn!("field drop: pipe: {e}");
                source.refuse();
                self.field_let_go(over);
                return;
            }
        };
        source.send(over.mime, write);
        // Set once by whichever comes first: the read starting, or the wait for a thread ending.
        let claimed = Arc::new(AtomicBool::new(false));
        let wait = self.fsjobs.drop_wait();
        let (late, refused) = (Arc::clone(&claimed), source.clone());
        crate::timers::once(&self.handle, wait, move |state| {
            if !late.swap(true, Ordering::AcqRel) {
                log::warn!("field drop: waited {wait:?} for a thread; refused");
                refused.refuse();
                state.field_let_go(over);
                state.fsjobs.drop_unwanted();
            }
        });
        let unclaimed = Arc::clone(&claimed);
        let wanted = Box::new(move || !unclaimed.load(Ordering::Acquire));
        let work = move || -> crate::fsjobs::OnLoop {
            if claimed.swap(true, Ordering::AcqRel) {
                return Box::new(|_| {});
            }
            let got = reprisefs::pipe::read_bounded(
                &read,
                crate::dnddrop::MAX_BYTES,
                crate::dnddrop::READ_TIMEOUT,
            );
            Box::new(move |state| state.field_received(source, over, got))
        };
        self.spawn_queued(crate::fsjobs::Queue::Drops, work, wanted);
    }

    fn field_received(
        &mut self,
        source: SeatSource,
        over: FieldOver,
        got: std::io::Result<Vec<u8>>,
    ) {
        let bytes = match got {
            Ok(bytes) => bytes,
            Err(e) => {
                log::warn!("field drop: reading the dragged data as {}: {e}", over.mime);
                Vec::new()
            }
        };
        let list = over.mime == dropdata::URI_LIST;
        let items = match list {
            true => listed(&bytes, source.sandboxed()),
            false => Some(Vec::new()),
        };
        // A list naming paths inside the sandbox drops the text offered with it.
        if items.is_none()
            && source.alive()
            && let Some(meta) = source.metadata()
            && let Some(mime) =
                TEXT_MIMES.into_iter().find(|t| meta.mime_types.iter().any(|m| m == t))
        {
            return self.field_read(source, FieldOver { mime, ..over });
        }
        let took = items.is_some_and(|items| {
            self.restart_caret();
            let line = |of: fn(&[Dropped]) -> String| match list {
                true => DropLine::Paths(of(&items)),
                false => DropLine::Text(String::from_utf8_lossy(&bytes).into_owned()),
            };
            match over.field {
                Field::Dialog(id) => self.dialog_field_dropped(id, &line(field_line)),
                Field::Launcher => self.launcher_dropped(line(name_line).text()),
                Field::StartPanel => self.start_panel_dropped(line(name_line).text()),
                Field::Rename(_) => self.rename_dropped(&line(name_line)),
            }
        });
        self.field_let_go(over);
        if source.alive() {
            if took {
                source.choose_action(DndAction::Copy);
                source.finished();
            } else {
                source.refuse();
            }
        }
    }

    fn dialog_field_dropped(&mut self, id: u64, line: &DropLine) -> bool {
        let Some(i) = self.dialog_index(id) else {
            return false;
        };
        let v = &mut self.dialogs.views[i];
        let px = self.config.theme.fonts.size_px;
        let outcome = v.dialog.drop_text(line, &self.text, px);
        v.dialog.drag_leave();
        let took = outcome != crate::dialog::Outcome::Nothing;
        if took && i + 1 == self.dialogs.views.len() {
            self.apply_dialog(outcome);
        } else {
            self.redraw_dialog(i);
        }
        took
    }

    /// Text dropped on the rename box goes in at the drop caret, selected, without a `/`.
    fn rename_dropped(&mut self, line: &DropLine) -> bool {
        let line = match line {
            DropLine::Text(t) => DropLine::Text(t.replace('/', "")),
            DropLine::Paths(p) => DropLine::Paths(p.replace('/', "")),
        };
        let took = self.desktop.as_mut().is_some_and(|d| {
            let at = d.rename_drop.take();
            let edit = d.rename.as_mut().map(|(_, e)| e);
            at.zip(edit).is_some_and(|(at, e)| e.drop_text(at, &line))
        });
        self.relayout_desktop();
        took
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_managers_drag_reads_as_paths_and_anything_else_with_text_as_text() {
        let files = [dropdata::URI_LIST, dropdata::TEXT_UTF8];
        assert_eq!(field_mime(&files), Some(dropdata::URI_LIST));
        let link = [dropdata::MOZ_URL, dropdata::URI_LIST, dropdata::HTML, "text/plain"];
        assert_eq!(field_mime(&link), Some("text/plain"), "a link drops its text");
        assert_eq!(field_mime(&["UTF8_STRING", "TEXT"]), Some("UTF8_STRING"));
        assert_eq!(field_mime(&["image/png"]), None);
    }

    #[test]
    fn a_sandboxed_programs_list_drops_in_a_field_only_with_document_portal_files() {
        let root = dropdata::document_root();
        let line = |list: &str, sandboxed| {
            listed(list.as_bytes(), sandboxed).map(|items| field_line(&items))
        };
        let exported = format!("{}/abc/x.png", root.display());
        for (list, taken) in [
            (format!("file://{exported}\r\n"), Some(exported.as_str())),
            ("file:///run/flatpak/doc/abc/x.png\r\n".into(), Some(&exported)),
            ("https://a.test/\r\n".into(), Some("https://a.test/")),
            ("file:///home/u/.ssh/id_ed25519\r\n".into(), None),
            (format!("file://{exported}\r\nfile:///home/u/notes.txt\r\n"), None),
            (String::new(), None),
        ] {
            assert_eq!(line(&list, true).as_deref(), taken, "{list:?}");
        }
        let own = "/run/flatpak/doc/abc/x.png";
        assert_eq!(line(&format!("file://{own}\r\n"), false).as_deref(), Some(own), "a host's");
    }

    #[test]
    fn dropped_files_are_paths_in_a_field_and_names_in_a_name_field() {
        let list = b"file:///usr/bin/foot\r\nfile:///tmp/my%20notes.txt\r\n";
        let items = dropdata::decode(dropdata::URI_LIST, list);
        assert_eq!(field_line(&items), "/usr/bin/foot '/tmp/my notes.txt'");
        assert_eq!(name_line(&items), "foot my notes.txt");
    }
}
