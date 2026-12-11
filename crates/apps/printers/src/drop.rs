//! Files dropped on a printer row print there, and on the list's empty space or the taskbar button
//! on the default printer, else the only one ([`crate::folder::Folder::drop_target`]); with
//! several and no default, or none, a box says so. A folder, a FIFO or a device among them is
//! skipped and named in a box; a drag that leaves or is cancelled sends nothing.

use std::path::PathBuf;

use repriseapp::print::cups::{self as print, NoTarget};
use repriseapp::{Accept, Actions, App, Ctx, DragAction, DropKind, Dropped, Event, Reply};
use reprisekit::tr;

use crate::PrintersApp;
use crate::worker::Cmd;

/// The folders, FIFOs and devices among `paths`, each with why it cannot print. A path that
/// cannot be read goes on, for the print to name.
fn refused(paths: &[PathBuf]) -> Vec<(&PathBuf, print::Refused)> {
    (paths.iter())
        .filter_map(|p| Some((p, print::not_printable(&std::fs::metadata(p).ok()?)?)))
        .collect()
}

/// The drag answer over a printer row: a copy, `Ask` answered as one.
fn accept() -> Accept {
    Accept {
        kind: DropKind::Files,
        actions: Actions {
            copy: true,
            move_: false,
            ask: true,
        },
        preferred: Some(DragAction::Copy),
    }
}

impl PrintersApp {
    /// A drag event on the main window; None for any other event.
    pub(crate) fn drag_event(&mut self, ev: &Event, ctx: &Ctx) -> Option<Reply> {
        let reply = match *ev {
            Event::DragEnter { x, y, offered, .. } => {
                let modal = self.children().iter().any(|c| c.modal);
                self.drag_files = offered.files && !offered.link && !modal;
                self.drag_to(Some((x, y)), ctx)
            }
            Event::DragMotion { x, y, .. } => self.drag_to(Some((x, y)), ctx),
            Event::DragLeave { .. } => self.drag_to(None, ctx),
            Event::DragDrop {
                x,
                y,
                ref data,
                action,
                ..
            } => {
                self.folder.drop_target(Some((x, y)), ctx);
                let printer = self.folder.drop_printer().map(str::to_owned);
                let nowhere = self.folder.drop_nowhere();
                self.folder.drop_target(None, ctx);
                let files = self.drag_files;
                self.drag_files = false;
                match (printer, nowhere, data) {
                    (Some(p), _, Dropped::Files(paths)) if files => {
                        let mut reply = self.print_dropped(p, paths);
                        if action == DragAction::Ask {
                            reply.answer_drop = Some(Some(DragAction::Copy));
                        }
                        reply
                    }
                    (None, Some(no), Dropped::Files(paths)) if files && !paths.is_empty() => {
                        let mut reply = self.refuse_nowhere(no, paths);
                        if action == DragAction::Ask {
                            reply.answer_drop = Some(None);
                        }
                        reply
                    }
                    _ => Reply::redraw(),
                }
            }
            _ => return None,
        };
        Some(reply)
    }

    fn drag_to(&mut self, at: Option<(i32, i32)>, ctx: &Ctx) -> Reply {
        let at = at.filter(|_| self.drag_files);
        let lit = self.folder.drop_target(at, ctx);
        let takes = self.folder.drop_printer().is_some() || self.folder.drop_nowhere().is_some();
        let accept = takes.then(accept);
        Reply {
            redraw: lit,
            ..Reply::drag_accept(accept)
        }
    }

    /// Sends one print job per file to `printer`, skipping the folders, FIFOs and devices among
    /// `paths`: then a box names them and what was sent, and takes the keyboard from the drag's
    /// source. A path that cannot be read goes on, for the worker's box to name.
    fn print_dropped(&mut self, printer: String, paths: &[PathBuf]) -> Reply {
        let refused = refused(paths);
        let files: Vec<&PathBuf> = (paths.iter())
            .filter(|p| !refused.iter().any(|(r, _)| r == p))
            .collect();
        for path in &files {
            self.send(Cmd::PrintFile {
                printer: printer.clone(),
                path: path.to_path_buf(),
            });
        }
        let Some((first, _)) = refused.first() else {
            return Reply::redraw();
        };
        let title = print::failed_title(first, refused.len());
        let mut lines: Vec<String> = (refused.iter())
            .map(|(p, why)| print::refusal_text(why, p))
            .collect();
        if !files.is_empty() {
            let files: Vec<PathBuf> = files.into_iter().cloned().collect();
            lines.push(print::sent_text(&files, &printer));
        }
        self.box_over_drop(&title, lines.join("\n"))
    }

    /// The box for files dropped where no printer takes them: several printers and no default, or
    /// none at all.
    fn refuse_nowhere(&mut self, no: NoTarget, paths: &[PathBuf]) -> Reply {
        let title = print::failed_title(&paths[0], paths.len());
        let why = match no {
            NoTarget::NoDefault => tr!("drop-no-default"),
            NoTarget::NoPrinter => tr!("drop-no-printer"),
        };
        self.box_over_drop(&title, why)
    }

    /// A box that takes the keyboard from the drag's source.
    fn box_over_drop(&mut self, title: &str, text: String) -> Reply {
        self.notify(None, title, text);
        Reply {
            raise: self.note.win(),
            ..Reply::redraw_all()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder;
    use crate::tests::{test_ctx, two_printers};
    use crate::worker;
    use repriseapp::{MAIN, Offered};

    fn files() -> Offered {
        Offered {
            files: true,
            ..Offered::default()
        }
    }

    /// The app with its worker swapped for a channel, and that channel.
    fn app() -> (PrintersApp, std::sync::mpsc::Receiver<Cmd>, Ctx) {
        app_with_default(None)
    }

    fn app_with_default(
        default: Option<&str>,
    ) -> (PrintersApp, std::sync::mpsc::Receiver<Cmd>, Ctx) {
        app_of(&["Laser", "Inkjet"], default)
    }

    /// [`app`] with only the printers `keep` of Laser and Inkjet, and `default`.
    fn app_of(
        keep: &[&str],
        default: Option<&str>,
    ) -> (PrintersApp, std::sync::mpsc::Receiver<Cmd>, Ctx) {
        let mut app = two_printers();
        app.snapshot
            .printers
            .retain(|p| keep.contains(&p.name.as_str()));
        app.snapshot.default = default.map(str::to_owned);
        let (handle, rx) = worker::Handle::channel();
        app.worker = Some(handle);
        let mut ctx = test_ctx(folder::CLIENT);
        app.event(MAIN, Event::Blink, &mut ctx);
        (app, rx, ctx)
    }

    fn row_point(app: &PrintersApp, ctx: &Ctx, name: &str) -> (i32, i32) {
        app.folder
            .row_point(name, ctx)
            .expect("the printer has a row")
    }

    fn enter(app: &mut PrintersApp, ctx: &Ctx, (x, y): (i32, i32)) -> Reply {
        let ev = Event::DragEnter {
            x,
            y,
            offered: files(),
            source: Actions::default(),
            action: None,
            own: false,
        };
        app.drag_event(&ev, ctx).expect("a drag event")
    }

    fn drop(app: &mut PrintersApp, ctx: &Ctx, (x, y): (i32, i32), paths: Vec<PathBuf>) -> Reply {
        let ev = Event::DragDrop {
            x,
            y,
            data: Dropped::Files(paths),
            action: DragAction::Ask,
            source: Actions::default(),
            drop: repriseapp::DropId(0),
        };
        app.drag_event(&ev, ctx).expect("a drag event")
    }

    fn sent(rx: &std::sync::mpsc::Receiver<Cmd>) -> Vec<String> {
        rx.try_iter()
            .filter_map(|c| match c {
                Cmd::PrintFile { printer, path } => Some(format!("{printer} {}", path.display())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn files_dropped_on_a_printer_row_print_there_one_job_each() {
        let (mut app, rx, ctx) = app();
        let at = row_point(&app, &ctx, "Inkjet");
        let r = enter(&mut app, &ctx, at);
        assert!(
            matches!(r.drag_accept, Some(Some(_))),
            "a row takes the drag"
        );
        assert_eq!(app.folder.drop_printer(), Some("Inkjet"));
        let r = drop(
            &mut app,
            &ctx,
            at,
            vec!["/tmp/a.pdf".into(), "/tmp/b.txt".into()],
        );
        assert_eq!(r.answer_drop, Some(Some(DragAction::Copy)));
        assert_eq!(sent(&rx), ["Inkjet /tmp/a.pdf", "Inkjet /tmp/b.txt"]);
        assert_eq!(app.folder.drop_printer(), None, "the drop row is let go");
    }

    #[test]
    fn a_drag_that_leaves_sends_nothing() {
        let (mut app, rx, ctx) = app();
        let (x, _) = row_point(&app, &ctx, "Inkjet");
        let laser = row_point(&app, &ctx, "Laser");
        enter(&mut app, &ctx, laser);
        app.drag_event(&Event::DragLeave { landed: None }, &ctx);
        assert_eq!(app.folder.drop_printer(), None);
        let below = (x, folder::CLIENT.1 - 4);
        drop(&mut app, &ctx, below, vec!["/tmp/a.pdf".into()]);
        assert!(sent(&rx).is_empty(), "nothing is queued");
    }

    #[test]
    fn with_no_default_the_only_printer_takes_a_drop_on_the_empty_list() {
        let (mut app, rx, ctx) = app_of(&["Laser"], None);
        let (x, _) = row_point(&app, &ctx, "Laser");
        let empty = (x, folder::CLIENT.1 - 4);
        enter(&mut app, &ctx, empty);
        assert_eq!(
            app.folder.drop_printer(),
            Some("Laser"),
            "the only printer lights"
        );
        drop(&mut app, &ctx, empty, vec!["/tmp/a.pdf".into()]);
        assert_eq!(sent(&rx), ["Laser /tmp/a.pdf"]);
    }

    #[test]
    fn several_printers_and_no_default_take_the_drop_and_say_why_nothing_printed() {
        let (mut app, rx, ctx) = app();
        let (x, _) = row_point(&app, &ctx, "Inkjet");
        let empty = (x, folder::CLIENT.1 - 4);
        let r = enter(&mut app, &ctx, empty);
        assert!(
            matches!(r.drag_accept, Some(Some(_))),
            "the empty list takes the drag"
        );
        assert_eq!(app.folder.drop_printer(), None, "no row lights");
        let r = drop(&mut app, &ctx, empty, vec!["/tmp/a.pdf".into()]);
        assert!(sent(&rx).is_empty(), "nothing is queued");
        assert_eq!(r.answer_drop, Some(None), "the drop is declined");
        let shown = app.note.shown().expect("the box is up");
        assert_eq!(shown.title, "Could not print a.pdf");
        assert_eq!(
            shown.fields.text,
            "There is no default printer. Drop the files on a printer, or set one as the default."
        );
    }

    #[test]
    fn files_dropped_on_the_empty_list_or_the_taskbar_button_print_on_the_default_printer() {
        let (mut app, rx, ctx) = app_with_default(Some("Inkjet"));
        let (x, _) = row_point(&app, &ctx, "Inkjet");
        let empty = (x, folder::CLIENT.1 - 4);
        let r = enter(&mut app, &ctx, empty);
        assert!(
            matches!(r.drag_accept, Some(Some(_))),
            "the empty list takes the drag"
        );
        assert_eq!(
            app.folder.drop_printer(),
            Some("Inkjet"),
            "the default lights"
        );
        drop(&mut app, &ctx, empty, vec!["/tmp/a.pdf".into()]);
        let button = reprisefs::dropdata::TASK_BUTTON_POINT;
        enter(&mut app, &ctx, button);
        drop(&mut app, &ctx, button, vec!["/tmp/b.txt".into()]);
        assert_eq!(sent(&rx), ["Inkjet /tmp/a.pdf", "Inkjet /tmp/b.txt"]);
    }

    #[test]
    fn a_fifo_among_the_files_is_skipped_and_named_and_the_rest_print() {
        let (mut app, rx, ctx) = app();
        let at = row_point(&app, &ctx, "Laser");
        enter(&mut app, &ctx, at);
        let (dir, pipe) = crate::cups::tests::fifo("drop");
        drop(&mut app, &ctx, at, vec!["/tmp/a.pdf".into(), pipe]);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(sent(&rx), ["Laser /tmp/a.pdf"]);
        let shown = app.note.shown().expect("the box is up");
        assert_eq!(shown.title, "Could not print drop");
        assert_eq!(
            shown.fields.text,
            "drop is not a regular file, and only files print.\na.pdf was sent to Laser."
        );
    }

    #[test]
    fn a_folder_alone_is_refused_with_a_box_and_nothing_prints() {
        let (mut app, rx, ctx) = app();
        let at = row_point(&app, &ctx, "Laser");
        enter(&mut app, &ctx, at);
        let dir = std::env::temp_dir();
        app.warn_icon = Some(reprisekit::raster::Canvas::new(32, 32));
        let r = drop(&mut app, &ctx, at, vec![dir.clone()]);
        assert!(sent(&rx).is_empty(), "nothing is queued");
        let boxes = app.children().into_iter().filter(|c| c.modal).count();
        assert_eq!(boxes, 1, "one box says a folder cannot print");
        assert!(r.raise.is_some(), "the box takes the keyboard");
        assert_eq!(r.raise, app.note.win(), "the box is the window raised");
        let shown = app.note.shown().expect("the box is up");
        assert!(
            shown.fields.icon.is_some(),
            "the box shows the warning icon"
        );
    }
}
