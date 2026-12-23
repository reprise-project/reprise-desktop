//! A drag over a program's form ([`crate::Extended::drop_form`]): its single-line edit fields take
//! text, and files as their paths on one line. The host shows the drop caret, scrolls a field
//! while the drag rests at its edge, puts a drop in at the drop caret, and tells the program
//! with `Event::FieldDropped`. A field that names one file takes the first file dropped in place of
//! its text. A file dialog's File name field ([`crate::Extended::drop_file_dialog`])
//! takes text the same way, and files as their names; its file list goes to a dropped folder or
//! file, whose name it fills in. Neither the dialog nor a field that names one file takes a file out
//! of a compressed folder: its path is a scratch copy's, which is deleted later and must not run.
//! The field and its caret are picked where the drop lands and kept until the data arrives, which a
//! second drag can come before.

use std::collections::HashMap;
use std::path::Path;

use reprisefs::archive::is_copy;

use crate::{Accept, Actions, DragAction, DropId, DropKind, Dropped, Event, Reply};
use reprisekit::controls::filedlg::{FileDlg, NameLanding};
use reprisekit::controls::form::{self, Form};
use reprisekit::raster::Rect;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::DropLine;

/// A form whose edit fields take drops, and the font size it is drawn at when that is not the
/// theme's at the text size the form was last drawn at.
pub struct DropForm<'a> {
    pub form: &'a mut Form,
    pub px: Option<u32>,
}

/// A file dialog whose File name field takes drops, and the host that knows its open folder and
/// decodes its pictures.
pub struct FileDrop<'a> {
    pub dlg: &'a mut FileDlg,
    pub host: &'a mut crate::filedlg::Host,
}

/// What a drag over a [`Target`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    Text,
    Files,
    /// Files out of a compressed folder ([`is_copy`]).
    Copies,
}

/// What takes a drag: a form's fields or a file dialog's File name.
pub(crate) trait Target {
    /// Shows the drop caret at (`x`, `y`) when a field there takes the drag of `held`.
    fn drag_over(&mut self, held: Held, x: i32, y: i32, text: &TextRenderer, px: u32) -> bool;
    fn drag_leave(&mut self) -> bool;
    /// The drag rests in a field's edge band with text hidden past it.
    fn scrolls(&self, text: &TextRenderer, px: u32) -> bool;
    fn drag_tick(&mut self, text: &TextRenderer, px: u32) -> bool;
    /// The drag was dropped and ends: where its data goes, None when nothing takes it.
    fn land(&mut self, text: &TextRenderer, px: u32) -> Option<Landing>;
    /// Puts `data` where its drop landed: `Changed` with the field's id, else `None`.
    fn drop(&mut self, at: Landing, data: &Dropped) -> form::Event;
}

/// Where a drop on a form or a file dialog landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Landing {
    Field(form::FieldLanding),
    Name(NameLanding),
}

impl Target for Form {
    fn drag_over(&mut self, held: Held, x: i32, y: i32, text: &TextRenderer, px: u32) -> bool {
        let takes = Form::drag_over(self, x, y, text, px);
        if takes && held == Held::Copies && self.drag_names_a_file() {
            Form::drag_leave(self);
            return false;
        }
        takes
    }
    fn drag_leave(&mut self) -> bool {
        Form::drag_leave(self)
    }
    fn scrolls(&self, text: &TextRenderer, px: u32) -> bool {
        self.drag_scroll(text, px).is_some()
    }
    fn drag_tick(&mut self, text: &TextRenderer, px: u32) -> bool {
        Form::drag_tick(self, text, px)
    }
    fn land(&mut self, text: &TextRenderer, px: u32) -> Option<Landing> {
        self.land_drop(text, px).map(Landing::Field)
    }
    fn drop(&mut self, at: Landing, data: &Dropped) -> form::Event {
        match at {
            Landing::Field(at) => {
                let file = match data {
                    Dropped::Files(paths) => paths.first(),
                    _ => None,
                };
                if file.is_some_and(|p| is_copy(p)) && self.lands_on_file_field(at) {
                    return form::Event::None;
                }
                file.and_then(|p| self.drop_file(at, p))
                    .unwrap_or_else(|| self.drop_landed(at, &line(data)))
            }
            Landing::Name(_) => form::Event::None,
        }
    }
}

/// The id [`FileDrop`] reports a changed File name with.
pub const FILE_NAME: &str = "filename";

impl FileDrop<'_> {
    fn client(&self) -> Rect {
        let (w, h) = self.dlg.client();
        Rect::new(0, 0, w, h)
    }
}

impl Target for FileDrop<'_> {
    fn drag_over(&mut self, held: Held, x: i32, y: i32, text: &TextRenderer, px: u32) -> bool {
        let r = self.client();
        match held {
            Held::Files => self.dlg.drag_files_over(text, px, r, x, y),
            Held::Text => self.dlg.drag_over(text, px, r, x, y),
            Held::Copies => {
                self.dlg.drag_leave();
                false
            }
        }
    }
    fn drag_leave(&mut self) -> bool {
        self.dlg.drag_leave()
    }
    fn scrolls(&self, text: &TextRenderer, px: u32) -> bool {
        self.dlg.drag_scroll(text, px, self.client()).is_some()
    }
    fn drag_tick(&mut self, text: &TextRenderer, px: u32) -> bool {
        let r = self.client();
        self.dlg.drag_tick(text, px, r)
    }
    fn land(&mut self, text: &TextRenderer, px: u32) -> Option<Landing> {
        let r = self.client();
        self.dlg.land_drop(text, px, r).map(Landing::Name)
    }
    fn drop(&mut self, at: Landing, data: &Dropped) -> form::Event {
        let took = match (at, data) {
            (_, Dropped::Files(paths)) if paths.iter().any(|p| is_copy(p)) => false,
            (Landing::Name(NameLanding::Pane), Dropped::Files(paths)) => {
                self.host.pin_dropped(paths);
                false
            }
            (Landing::Name(NameLanding::List), Dropped::Files(paths)) => {
                self.host.go_to_dropped(paths);
                false
            }
            (Landing::Name(NameLanding::Name(at)), Dropped::Text(t)) => {
                self.dlg.drop_text_at(at, &DropLine::Text(t.clone()))
            }
            (Landing::Name(NameLanding::Name(_)), Dropped::Files(paths)) => {
                let dir = self.host.folder.and_then(|id| self.host.folders.path(id));
                self.dlg.set_dropped_names(&file_names(paths, dir))
            }
            _ => false,
        };
        match took {
            true => form::Event::Changed(FILE_NAME),
            false => form::Event::None,
        }
    }
}

/// Dropped files as File name takes them: a file in the open folder `dir` by its name, any
/// other by its full path.
pub fn file_names(paths: &[std::path::PathBuf], dir: Option<&Path>) -> Vec<String> {
    paths
        .iter()
        .map(|p| match p.file_name() {
            Some(name) if dir.is_some() && p.parent() == dir => name.to_string_lossy().into_owned(),
            _ => p.to_string_lossy().into_owned(),
        })
        .collect()
}

/// A drag over a window with a drop form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hover {
    kind: Option<DropKind>,
    /// Its files come out of a compressed folder, known once [`Event::DragFiles`] names them.
    copies: bool,
    /// It also offers text, read when its URI list names no files.
    text: bool,
    source: Actions,
    at: (i32, i32),
}

/// What a field reads a drag as: a file manager's files as paths, anything else with text as
/// its text (a browser's link included).
pub fn kind_for(o: crate::Offered) -> Option<DropKind> {
    if o.files && !o.link {
        Some(DropKind::Files)
    } else if o.text {
        Some(DropKind::Text)
    } else {
        None
    }
}

/// What the field answers: a copy, or a move of text the source lets go; `Ask` is answered
/// as a copy.
fn accept(h: &Hover) -> Option<Accept> {
    Some(accept_as(h.kind?, h.source))
}

/// A field's answer to a drag read as `kind` from a source allowing `source`.
pub fn accept_as(kind: DropKind, source: Actions) -> Accept {
    Accept {
        kind,
        actions: Actions {
            copy: true,
            move_: kind == DropKind::Text && source.move_,
            ask: true,
        },
        preferred: Some(DragAction::Copy),
        in_place: false,
    }
}

/// The line a field takes for `data`: text as it came, files as their paths
/// ([`reprisekit::textedit::paths_line`]).
pub fn line(data: &Dropped) -> DropLine {
    match data {
        Dropped::Text(t) => DropLine::Text(t.clone()),
        Dropped::Files(paths) => DropLine::Paths(reprisekit::textedit::paths_line(paths)),
        Dropped::Uris(_) => DropLine::Text(String::new()),
    }
}

/// The answer to a drag at `h.at`: taken where a field lies under it, a tick asked for while
/// it rests in a field's edge band.
fn over(form: &mut dyn Target, h: &Hover, text: &TextRenderer, px: u32) -> Reply {
    let held = match h.kind {
        Some(DropKind::Files) if h.copies => Held::Copies,
        Some(DropKind::Files) => Held::Files,
        _ => Held::Text,
    };
    let takes = h.kind.is_some() && form.drag_over(held, h.at.0, h.at.1, text, px);
    Reply {
        redraw: true,
        tick: takes && form.scrolls(text, px),
        ..Reply::drag_accept(accept(h).filter(|_| takes))
    }
}

/// One event of a drag over `form`, or a tick while one rests on it. The reply, and what a drop
/// changed for the program to hear as `Event::FieldDropped`; None for an event this does not
/// handle, which goes to the program. `landed` keeps the drops waiting for their data.
pub(crate) fn event(
    form: &mut dyn Target,
    hover: &mut Option<Hover>,
    landed: &mut HashMap<DropId, Landing>,
    ev: &Event,
    text: &TextRenderer,
    px: u32,
) -> Option<(Reply, form::Event)> {
    let reply = match ev {
        Event::DragEnter {
            x,
            y,
            offered,
            source,
            ..
        } => {
            let h = Hover {
                kind: kind_for(*offered),
                copies: false,
                text: offered.text,
                source: *source,
                at: (*x, *y),
            };
            *hover = Some(h);
            over(form, &h, text, px)
        }
        Event::DragMotion { x, y, .. } => {
            let h = hover.as_mut()?;
            h.at = (*x, *y);
            let h = *h;
            over(form, &h, text, px)
        }
        // Web addresses only: their text, or nothing.
        Event::DragFiles { paths } if paths.is_empty() => {
            let h = hover.as_mut()?;
            h.kind = h.text.then_some(DropKind::Text);
            let h = *h;
            over(form, &h, text, px)
        }
        Event::DragFiles { paths } if paths.iter().any(|p| is_copy(p)) => {
            let h = hover.as_mut()?;
            h.copies = true;
            let h = *h;
            over(form, &h, text, px)
        }
        Event::DragFiles { .. } => Reply::none(),
        Event::Tick if hover.is_some() => {
            if !form.drag_tick(text, px) {
                return None;
            }
            let h = (*hover)?;
            Reply {
                tick: form.scrolls(text, px),
                ..over(form, &h, text, px)
            }
        }
        Event::DragLeave { landed: Some(drop) } => {
            landed.remove(drop);
            Reply::none()
        }
        Event::DragLeave { landed: None } => {
            *hover = None;
            Reply {
                redraw: form.drag_leave(),
                ..Reply::none()
            }
        }
        Event::DragLanded { drop, .. } => {
            *hover = None;
            if let Some(at) = form.land(text, px) {
                landed.insert(*drop, at);
            }
            Reply::redraw()
        }
        Event::DragDrop {
            data, action, drop, ..
        } => {
            let changed = (landed.remove(drop)).map_or(form::Event::None, |at| form.drop(at, data));
            let mut reply = Reply::redraw();
            if *action == DragAction::Ask {
                let took = changed != form::Event::None;
                reply.answer_drop = Some(took.then_some(DragAction::Copy));
            }
            return Some((reply, changed));
        }
        _ => return None,
    };
    Some((reply, form::Event::None))
}

/// A drag event for a window whose drop form or file dialog went away after a drop landed on it:
/// that drop is let go and answered here, as nothing takes it; None sends `ev` to the program.
pub(crate) fn orphan(
    landed: &mut HashMap<DropId, Landing>,
    ev: &Event,
) -> Option<(Reply, form::Event)> {
    let reply = match ev {
        Event::DragLeave { landed: Some(drop) } if landed.remove(drop).is_some() => Reply::none(),
        Event::DragDrop { action, drop, .. } if landed.remove(drop).is_some() => Reply {
            answer_drop: (*action == DragAction::Ask).then_some(None),
            ..Reply::none()
        },
        _ => return None,
    };
    Some((reply, form::Event::None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Offered;
    use reprisekit::controls::form::{Control, Item};
    use reprisekit::raster::Rect;
    use reprisekit::textedit::TextEdit;
    use std::cell::Cell;
    use std::path::PathBuf;

    const PX: u32 = 11;
    const TEXT: Offered = Offered {
        files: false,
        link: false,
        text: true,
    };
    const FILES: Offered = Offered {
        files: true,
        link: false,
        text: true,
    };

    fn tr() -> TextRenderer {
        TextRenderer::load(&reprisekit::theme::FontConfig::default())
    }

    fn field_form(value: &str) -> Form {
        let mut f = Form::new(vec![
            Item::label("lbl", Rect::new(10, 10, 60, 13), "&Open:"),
            Item::new(
                "cmd",
                Rect::new(80, 10, 100, 20),
                Control::Edit {
                    edit: TextEdit::new(value, false),
                    first: Cell::new(0),
                    enabled: true,
                },
            ),
        ]);
        f.set_focus(None);
        f
    }

    fn enter(x: i32, offered: Offered) -> Event {
        Event::DragEnter {
            x,
            y: 15,
            offered,
            source: Actions::ALL,
            action: None,
            own: false,
        }
    }

    fn drop(data: Dropped, action: DragAction) -> Event {
        Event::DragDrop {
            x: 0,
            y: 0,
            data,
            action,
            source: Actions::ALL,
            drop: crate::DropId(0),
        }
    }

    /// `ev`, a drop's data, after its landing where the drag rests.
    fn landed_event(
        form: &mut dyn Target,
        h: &mut Option<Hover>,
        l: &mut HashMap<DropId, Landing>,
        ev: &Event,
        t: &TextRenderer,
        px: u32,
    ) -> Option<(Reply, form::Event)> {
        let landed = Event::DragLanded {
            x: 0,
            y: 0,
            drop: crate::DropId(0),
        };
        event(form, h, l, &landed, t, px);
        event(form, h, l, ev, t, px)
    }

    fn field(f: &Form) -> &TextEdit {
        match &f.items[1].control {
            Control::Edit { edit, .. } => edit,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn text_over_a_field_is_taken_and_lands_at_the_drop_caret_selected() {
        let (t, mut f, mut h, mut l) = (tr(), field_form("ab"), None, HashMap::new());
        let x = 83 + t.measure("a", false, PX);
        let (r, _) = event(&mut f, &mut h, &mut l, &enter(x, TEXT), &t, PX).unwrap();
        let a = r.drag_accept.flatten().expect("the field takes text");
        assert_eq!(
            (a.kind, a.preferred),
            (DropKind::Text, Some(DragAction::Copy))
        );
        assert!(a.actions.move_, "Shift moves text");
        assert!(r.redraw, "the drop caret shows");
        let (_, changed) = landed_event(
            &mut f,
            &mut h,
            &mut l,
            &drop(Dropped::Text("X".into()), DragAction::Copy),
            &t,
            PX,
        )
        .unwrap();
        assert_eq!(changed, form::Event::Changed("cmd"));
        assert_eq!(field(&f).text(), "aXb");
        assert_eq!(field(&f).selected_text(), "X");
        assert_eq!(f.focus(), Some(1));
        assert!(h.is_none());
    }

    #[test]
    fn a_drop_goes_in_the_field_it_landed_on_when_a_second_drag_hovers_another_first() {
        let t = tr();
        let mut f = field_form("ab");
        f.items.push(Item::new(
            "arg",
            Rect::new(80, 40, 100, 20),
            Control::Edit {
                edit: TextEdit::new("cd", false),
                first: Cell::new(0),
                enabled: true,
            },
        ));
        let (mut h, mut l) = (None, HashMap::new());
        let x = 83 + t.measure("a", false, PX);
        event(&mut f, &mut h, &mut l, &enter(x, TEXT), &t, PX);
        let first = Event::DragLanded {
            x,
            y: 15,
            drop: crate::DropId(1),
        };
        event(&mut f, &mut h, &mut l, &first, &t, PX);
        assert!(h.is_none(), "the landing ends the drag");
        let second = Event::DragEnter {
            x: 120,
            y: 45,
            offered: TEXT,
            source: Actions::ALL,
            action: None,
            own: false,
        };
        let (r, _) = event(&mut f, &mut h, &mut l, &second, &t, PX).unwrap();
        assert!(
            r.drag_accept.flatten().is_some(),
            "the second field takes the drag"
        );
        let data = Event::DragDrop {
            x: 0,
            y: 0,
            data: Dropped::Text("X".into()),
            action: DragAction::Copy,
            source: Actions::ALL,
            drop: crate::DropId(1),
        };
        let (_, changed) = event(&mut f, &mut h, &mut l, &data, &t, PX).unwrap();
        assert_eq!(changed, form::Event::Changed("cmd"));
        assert_eq!(field(&f).text(), "aXb");
        assert!(h.is_some(), "the second drag still rests on its field");
        let other = |f: &Form| match &f.items[2].control {
            Control::Edit { edit, .. } => edit.text().to_string(),
            c => panic!("{c:?}"),
        };
        assert_eq!(other(&f), "cd");
    }

    #[test]
    fn a_drop_whose_data_does_not_come_leaves_the_fields_alone() {
        let (t, mut f, mut h, mut l) = (tr(), field_form("ab"), None, HashMap::new());
        event(&mut f, &mut h, &mut l, &enter(120, TEXT), &t, PX);
        let id = crate::DropId(3);
        let landed = Event::DragLanded {
            x: 120,
            y: 15,
            drop: id,
        };
        event(&mut f, &mut h, &mut l, &landed, &t, PX);
        let gone = Event::DragLeave { landed: Some(id) };
        event(&mut f, &mut h, &mut l, &gone, &t, PX);
        assert!(l.is_empty(), "the landing is let go");
        let data = Event::DragDrop {
            x: 0,
            y: 0,
            data: Dropped::Text("X".into()),
            action: DragAction::Ask,
            source: Actions::ALL,
            drop: id,
        };
        let (r, changed) = event(&mut f, &mut h, &mut l, &data, &t, PX).unwrap();
        assert_eq!(changed, form::Event::None);
        assert_eq!(r.answer_drop, Some(None));
        assert_eq!(field(&f).text(), "ab");
    }

    #[test]
    fn a_drop_landed_on_a_form_that_went_away_is_answered_and_kept_from_the_program() {
        let (t, mut f, mut h, mut l) = (tr(), field_form("ab"), None, HashMap::new());
        event(&mut f, &mut h, &mut l, &enter(120, TEXT), &t, PX);
        event(
            &mut f,
            &mut h,
            &mut l,
            &Event::DragLanded {
                x: 120,
                y: 15,
                drop: crate::DropId(0),
            },
            &t,
            PX,
        );
        assert_eq!(l.len(), 1);
        let data = drop(Dropped::Text("X".into()), DragAction::Ask);
        let (r, changed) = orphan(&mut l, &data).expect("the host answers it");
        assert_eq!(r.answer_drop, Some(None));
        assert_eq!(changed, form::Event::None);
        assert!(l.is_empty(), "the landing is let go");
        assert!(
            orphan(&mut l, &data).is_none(),
            "another drop goes to the program"
        );
    }

    #[test]
    fn a_file_managers_drag_lands_as_its_paths_on_one_line() {
        let (t, mut f, mut h, mut l) = (tr(), field_form(""), None, HashMap::new());
        let (r, _) = event(&mut f, &mut h, &mut l, &enter(120, FILES), &t, PX).unwrap();
        let a = r.drag_accept.flatten().unwrap();
        assert_eq!(a.kind, DropKind::Files);
        assert!(!a.actions.move_, "a path never moves its file");
        let paths = vec![
            PathBuf::from("/usr/bin/foot"),
            PathBuf::from("/tmp/my notes.txt"),
        ];
        let (r, _) = landed_event(
            &mut f,
            &mut h,
            &mut l,
            &drop(Dropped::Files(paths), DragAction::Ask),
            &t,
            PX,
        )
        .unwrap();
        assert_eq!(field(&f).text(), "/usr/bin/foot '/tmp/my notes.txt'");
        assert_eq!(
            r.answer_drop,
            Some(Some(DragAction::Copy)),
            "an asked drop is a copy"
        );
    }

    #[test]
    fn web_addresses_fall_back_to_their_text_or_nothing() {
        let (t, mut f, mut h, mut l) = (tr(), field_form(""), None, HashMap::new());
        event(&mut f, &mut h, &mut l, &enter(120, FILES), &t, PX);
        let files = Event::DragFiles { paths: vec![] };
        let (r, _) = event(&mut f, &mut h, &mut l, &files, &t, PX).unwrap();
        assert_eq!(
            r.drag_accept.flatten().map(|a| a.kind),
            Some(DropKind::Text)
        );
        let uris_only = Offered {
            text: false,
            ..FILES
        };
        event(&mut f, &mut h, &mut l, &enter(120, uris_only), &t, PX);
        let (r, _) = event(&mut f, &mut h, &mut l, &files, &t, PX).unwrap();
        assert_eq!(r.drag_accept, Some(None));
    }

    #[test]
    fn a_drag_off_the_fields_is_refused_and_a_drop_there_does_nothing() {
        let (t, mut f, mut h, mut l) = (tr(), field_form("ab"), None, HashMap::new());
        let (r, _) = event(&mut f, &mut h, &mut l, &enter(30, TEXT), &t, PX).unwrap();
        assert_eq!(r.drag_accept, Some(None));
        let (r, changed) = landed_event(
            &mut f,
            &mut h,
            &mut l,
            &drop(Dropped::Text("X".into()), DragAction::Ask),
            &t,
            PX,
        )
        .unwrap();
        assert_eq!(changed, form::Event::None);
        assert_eq!(
            r.answer_drop,
            Some(None),
            "an asked drop with nowhere to land is cancelled"
        );
        assert_eq!(field(&f).text(), "ab");
    }

    #[test]
    fn a_drag_resting_at_a_fields_edge_ticks_until_it_leaves() {
        let (t, mut f, mut h, mut l) = (
            tr(),
            field_form("abcdefghijklmnopqrstuvwxyz0123456789"),
            None,
            HashMap::new(),
        );
        let (r, _) = event(&mut f, &mut h, &mut l, &enter(178, TEXT), &t, PX).unwrap();
        assert!(r.tick, "the right band asks for a tick");
        let (r, _) = event(&mut f, &mut h, &mut l, &Event::Tick, &t, PX).unwrap();
        assert!(r.redraw && r.tick);
        let mid = Event::DragMotion {
            x: 130,
            y: 15,
            action: None,
        };
        let (r, _) = event(&mut f, &mut h, &mut l, &mid, &t, PX).unwrap();
        assert!(!r.tick, "the middle rests still");
        assert!(
            event(&mut f, &mut h, &mut l, &Event::Tick, &t, PX).is_none(),
            "a tick with nothing to scroll goes to the program"
        );
        event(
            &mut f,
            &mut h,
            &mut l,
            &Event::DragLeave { landed: None },
            &t,
            PX,
        );
        assert!(event(&mut f, &mut h, &mut l, &Event::Tick, &t, PX).is_none());
    }

    #[test]
    fn a_dropped_file_is_named_in_the_open_folder_and_given_by_path_from_another() {
        let dir = Path::new("/home/me/Documents");
        let paths = vec![
            PathBuf::from("/home/me/Documents/my notes.txt"),
            PathBuf::from("/etc/hosts"),
        ];
        assert_eq!(
            file_names(&paths, Some(dir)),
            ["my notes.txt", "/etc/hosts"]
        );
        assert_eq!(
            file_names(&paths, None),
            ["/home/me/Documents/my notes.txt", "/etc/hosts"]
        );
    }

    #[test]
    fn a_file_dropped_on_a_file_dialogs_name_field_replaces_it_and_its_list_takes_files_alone() {
        use reprisekit::controls::filedlg::{CLIENT, DlgMode, FIELD_X, Fields, Hit};
        let t = tr();
        let px = reprisekit::theme::Theme::default().fonts.size_px;
        let tmp = std::env::temp_dir();
        let mut host = crate::filedlg::Host::default();
        let mut dlg = host.open(
            &tmp,
            Fields {
                title: "Open".into(),
                accept_label: "Open".into(),
                filters: vec![],
                mode: DlgMode::Open,
                multiple: false,
            },
            reprisekit::theme::TextUnits::ONE,
        );
        dlg.set_file_name("old.txt");
        let r_all = Rect::new(0, 0, CLIENT.0, CLIENT.1);
        let x = FIELD_X + 20;
        let y = (0..CLIENT.1)
            .find(|&y| dlg.hit(&t, px, r_all, x, y) == Some(Hit::FileName))
            .unwrap();
        let mut file = FileDrop {
            dlg: &mut dlg,
            host: &mut host,
        };
        let (mut h, mut l) = (None, HashMap::new());
        let enter = Event::DragEnter {
            x,
            y,
            offered: FILES,
            source: Actions::ALL,
            action: None,
            own: false,
        };
        let (r, _) = event(&mut file, &mut h, &mut l, &enter, &t, px).unwrap();
        assert_eq!(
            r.drag_accept.flatten().map(|a| a.kind),
            Some(DropKind::Files)
        );
        let data = Dropped::Files(vec![tmp.join("new.txt")]);
        let (_, changed) = landed_event(
            &mut file,
            &mut h,
            &mut l,
            &drop(data, DragAction::Copy),
            &t,
            px,
        )
        .unwrap();
        assert_eq!(changed, form::Event::Changed(FILE_NAME));
        assert_eq!(dlg.file_name(), "new.txt");

        let y = (0..CLIENT.1)
            .find(|&y| matches!(dlg.hit(&t, px, r_all, x, y), Some(Hit::Shell(_))))
            .expect("the file list");
        let mut file = FileDrop {
            dlg: &mut dlg,
            host: &mut host,
        };
        for (offered, taken) in [(TEXT, None), (FILES, Some(DropKind::Files))] {
            let enter = Event::DragEnter {
                x,
                y,
                offered,
                source: Actions::ALL,
                action: None,
                own: false,
            };
            let (r, _) = event(&mut file, &mut h, &mut l, &enter, &t, px).unwrap();
            assert_eq!(r.drag_accept.flatten().map(|a| a.kind), taken);
        }
        let data = Dropped::Files(vec![tmp.clone()]);
        let ev = drop(data, DragAction::Copy);
        let (_, changed) = landed_event(&mut file, &mut h, &mut l, &ev, &t, px).unwrap();
        assert_eq!(changed, form::Event::None);
        assert!(host.goes_to_dropped(), "the list goes to the folder");
    }

    /// A file a compressed folder copies out for a drag.
    fn zip_copy() -> PathBuf {
        let cache = reprisexdg::cache_home().expect("a cache folder");
        cache.join("reprise/archives/copy-x/setup.sh")
    }

    /// What a drag of `files` at (`x`, `y`) hears once they are named, and once it moves on there.
    fn named_over(
        form: &mut dyn Target,
        (x, y): (i32, i32),
        files: Vec<PathBuf>,
        t: &TextRenderer,
        px: u32,
    ) -> [Option<DropKind>; 2] {
        let (mut h, mut l) = (None, HashMap::new());
        let enter = Event::DragEnter {
            x,
            y,
            offered: FILES,
            source: Actions::ALL,
            action: None,
            own: true,
        };
        let taken = |r: Reply| r.drag_accept.map(|a| a.map(|a| a.kind));
        let (r, _) = event(form, &mut h, &mut l, &enter, t, px).unwrap();
        let mut last = taken(r).flatten();
        assert_eq!(last, Some(DropKind::Files), "before its files are named");
        let over = Event::DragMotion { x, y, action: None };
        [Event::DragFiles { paths: files }, over].map(|ev| {
            let (r, _) = event(form, &mut h, &mut l, &ev, t, px).unwrap();
            last = taken(r).unwrap_or(last);
            last
        })
    }

    #[test]
    fn a_field_that_names_a_file_takes_none_out_of_a_compressed_folder() {
        let t = tr();
        for (names_one, taken) in [(true, None), (false, Some(DropKind::Files))] {
            let mut f = field_form("old");
            if names_one {
                f.names_a_file("cmd");
            }
            let at = (90, 15);
            let copy = vec![zip_copy()];
            assert_eq!(named_over(&mut f, at, copy.clone(), &t, PX), [taken; 2]);
            assert_eq!(f.drag_leave(), taken.is_some(), "the drop caret");
            let other = vec![PathBuf::from("/a/setup.sh")];
            assert_eq!(
                named_over(&mut f, at, other, &t, PX),
                [Some(DropKind::Files); 2]
            );
            // Dropped before its files were named.
            let (mut h, mut l) = (None, HashMap::new());
            event(&mut f, &mut h, &mut l, &enter(90, FILES), &t, PX).unwrap();
            let ev = drop(Dropped::Files(copy), DragAction::Copy);
            landed_event(&mut f, &mut h, &mut l, &ev, &t, PX).unwrap();
            assert_eq!(field(&f).text() == "old", names_one);
        }
    }

    #[test]
    fn a_file_dialog_takes_no_file_out_of_a_compressed_folder() {
        use reprisekit::controls::filedlg::{CLIENT, DlgMode, FIELD_X, Fields, Hit};
        let t = tr();
        let px = reprisekit::theme::Theme::default().fonts.size_px;
        let mut host = crate::filedlg::Host::default();
        let mut dlg = host.open(
            &std::env::temp_dir(),
            Fields {
                title: "Save As".into(),
                accept_label: "Save".into(),
                filters: vec![],
                mode: DlgMode::Save,
                multiple: false,
            },
            reprisekit::theme::TextUnits::ONE,
        );
        dlg.set_file_name("old.txt");
        let all = Rect::new(0, 0, CLIENT.0, CLIENT.1);
        let at = (0..CLIENT.1)
            .map(|y| (CLIENT.0 / 2, y))
            .find(|&(x, y)| matches!(dlg.hit(&t, px, all, x, y), Some(Hit::Shell(_))))
            .expect("the file list");
        let x = FIELD_X + 20;
        let y = (0..CLIENT.1)
            .find(|&y| dlg.hit(&t, px, all, x, y) == Some(Hit::FileName))
            .expect("File name");
        let mut file = FileDrop {
            dlg: &mut dlg,
            host: &mut host,
        };
        let copy = vec![zip_copy()];
        assert_eq!(named_over(&mut file, at, copy.clone(), &t, px), [None; 2]);
        file.drop(
            Landing::Name(NameLanding::List),
            &Dropped::Files(copy.clone()),
        );
        assert_eq!(
            named_over(&mut file, (x, y), copy.clone(), &t, px),
            [None; 2]
        );
        assert!(!Target::drag_leave(&mut file), "no drop caret is left");
        let (mut h, mut l) = (None, HashMap::new());
        let over = Event::DragEnter {
            x,
            y,
            offered: FILES,
            source: Actions::ALL,
            action: None,
            own: true,
        };
        event(&mut file, &mut h, &mut l, &over, &t, px).unwrap();
        let ev = drop(Dropped::Files(copy), DragAction::Copy);
        let (_, changed) = landed_event(&mut file, &mut h, &mut l, &ev, &t, px).unwrap();
        assert_eq!(changed, form::Event::None);
        assert_eq!(dlg.file_name(), "old.txt");
        assert!(!host.goes_to_dropped(), "dropped before it was named");
    }

    #[test]
    fn a_field_that_names_a_file_takes_the_first_file_in_place_of_its_text() {
        let (t, mut f) = (
            tr(),
            Form::new(vec![Item::edit(
                "path",
                Rect::new(0, 0, 200, 30),
                "old text",
                true,
            )]),
        );
        f.names_a_file("path");
        let (mut h, mut l) = (None, HashMap::new());
        event(&mut f, &mut h, &mut l, &enter(20, FILES), &t, PX).unwrap();
        let files = ["/a/one two.txt", "/a/three.txt"]
            .map(PathBuf::from)
            .to_vec();
        let ev = drop(Dropped::Files(files), DragAction::Copy);
        let (_, changed) = landed_event(&mut f, &mut h, &mut l, &ev, &t, PX).unwrap();
        assert_eq!(changed, form::Event::Changed("path"));
        assert_eq!(f.edit_text("path"), "'/a/one two.txt'");
    }
}
