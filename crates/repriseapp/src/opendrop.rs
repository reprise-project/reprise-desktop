//! A document window that opens a file dropped anywhere on it. A file manager's drag is taken as a
//! copy, `Ask` answered as one; web addresses, other data and a drag while a modal box is up are
//! refused. Of several files the first opens.

use std::path::PathBuf;

use crate::{Accept, Actions, DragAction, DropKind, Dropped, Event, Reply};

fn accept() -> Accept {
    Accept {
        kind: DropKind::Files,
        actions: Actions {
            copy: true,
            move_: false,
            ask: true,
        },
        preferred: Some(DragAction::Copy),
        in_place: false,
    }
}

/// The answer to drag event `ev`, and the file to open when `ev` drops one; None for any other
/// event. `modal` says whether a modal box is up, asked only of an entering drag or a drop.
pub fn event(ev: &Event, modal: impl FnOnce() -> bool) -> Option<(Reply, Option<PathBuf>)> {
    let reply = match ev {
        Event::DragEnter { offered, .. } => {
            let takes = offered.files && !offered.link && !modal();
            Reply::drag_accept(takes.then(accept))
        }
        Event::DragFiles { paths } if paths.is_empty() => Reply::drag_accept(None),
        Event::DragMotion { .. }
        | Event::DragFiles { .. }
        | Event::DragLeave { .. }
        | Event::DragLanded { .. } => Reply::none(),
        Event::DragDrop { data, action, .. } => {
            let path = match data {
                Dropped::Files(paths) => paths.first().filter(|_| !modal()).cloned(),
                Dropped::Uris(_) | Dropped::Text(_) => None,
            };
            let mut reply = Reply::none();
            if *action == DragAction::Ask {
                reply.answer_drop = Some(path.is_some().then_some(DragAction::Copy));
            }
            return Some((reply, path));
        }
        _ => return None,
    };
    Some((reply, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DropId, Offered};

    fn enter(files: bool, link: bool) -> Event {
        Event::DragEnter {
            x: 10,
            y: 10,
            offered: Offered {
                files,
                link,
                text: true,
            },
            source: Actions::ALL,
            action: None,
            own: false,
        }
    }

    fn dropped(data: Dropped, action: DragAction) -> Event {
        Event::DragDrop {
            x: 10,
            y: 10,
            data,
            action,
            source: Actions::ALL,
            drop: DropId(1),
        }
    }

    fn answer(ev: &Event, modal: bool) -> Option<Option<Accept>> {
        event(ev, || modal).and_then(|(r, _)| r.drag_accept)
    }

    #[test]
    fn a_file_managers_drag_is_taken_as_a_copy_unless_a_modal_box_is_up() {
        assert_eq!(answer(&enter(true, false), false), Some(Some(accept())));
        assert_eq!(answer(&enter(true, false), true), Some(None));
        assert_eq!(answer(&enter(true, true), false), Some(None), "a web link");
        assert_eq!(answer(&enter(false, false), false), Some(None), "text");
        let web = Event::DragFiles { paths: Vec::new() };
        assert_eq!(answer(&web, false), Some(None), "web addresses only");
        assert!(event(&Event::Tick, || false).is_none());
    }

    #[test]
    fn a_drop_of_files_opens_the_first_and_answers_ask_with_a_copy() {
        let files = Dropped::Files(vec!["/a.png".into(), "/b.png".into()]);
        let (reply, path) = event(&dropped(files.clone(), DragAction::Ask), || false).unwrap();
        assert_eq!(path, Some(PathBuf::from("/a.png")));
        assert_eq!(reply.answer_drop, Some(Some(DragAction::Copy)));
        let (reply, path) = event(&dropped(files, DragAction::Copy), || true).unwrap();
        assert_eq!((path, reply.answer_drop), (None, None), "a modal box is up");
        let text = dropped(Dropped::Text("x".into()), DragAction::Ask);
        let (reply, path) = event(&text, || false).unwrap();
        assert_eq!((path, reply.answer_drop), (None, Some(None)));
    }
}
