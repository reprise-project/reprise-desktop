//! Print on a file's menu. Pictures open the Print dialog for one job, a sheet each
//! ([`Doc::Files`]). Other files each go to the default printer, else the only printer there is
//! ([`cups::target`]), as their own job through repriseapp's CUPS client. A folder, a FIFO or a
//! device among them is skipped, and the box that names it says what went to the printer.

use std::path::{Path, PathBuf};

use crate::{Explorer, Launch};
use repriseapp::print::{Doc, Step, cups, http::Server, login_name};
use repriseapp::{Ctx, Event, Reply, WinId};
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;

impl Explorer {
    /// The Print dialog for `paths`, all pictures, titled in the print queue by the one picture's
    /// name or the folder of several.
    pub(crate) fn print_pictures(&mut self, paths: Vec<PathBuf>, ctx: &Ctx) {
        let first = paths.first().map(PathBuf::as_path);
        let file = first.and_then(Path::file_name);
        let title = match paths.len() {
            1 => file,
            _ => first
                .and_then(Path::parent)
                .and_then(Path::file_name)
                .or(file),
        };
        let title = title.unwrap_or_default().to_string_lossy().into_owned();
        self.printing.from_file(first);
        self.printing.print(Doc::Files(paths), &title, ctx);
    }

    /// An event on one of Print's windows. A Print asks for a token Save as PDF's file dialog
    /// may take the focus with ([`Explorer::launch`]).
    pub(crate) fn print_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        match self.printing.event(win, &ev, ctx) {
            Step::Reply(r) => {
                self.launches.extend((0..r.handoffs).map(|_| Launch::Print));
                *r
            }
            Step::SetupChanged => Reply::redraw_all(),
        }
    }
}

/// Why the files of a Print did not all print.
#[derive(Debug, PartialEq)]
pub(crate) enum Failed {
    /// There is no printer to print on, or cupsd could not be asked for one; nothing was sent.
    Nowhere { files: Vec<PathBuf>, why: Nowhere },
    /// `failed` were skipped or not taken by cupsd; `sent` went to a printer all the same.
    Files {
        failed: Vec<(PathBuf, Why)>,
        sent: Option<Sent>,
    },
}

#[derive(Debug, PartialEq)]
pub(crate) enum Nowhere {
    Target(cups::NoTarget),
    Cups(cups::Error),
}

#[derive(Debug, PartialEq)]
pub(crate) enum Why {
    Refused(cups::Refused),
    Cups(cups::Error),
}

/// The files cupsd took, and the printer they went to.
#[derive(Debug, PartialEq)]
pub(crate) struct Sent {
    pub printer: String,
    pub files: Vec<PathBuf>,
}

/// Prints `paths` on the default printer, else the only one. Blocks on cupsd.
pub(crate) fn print(paths: &[PathBuf]) -> Result<(), Failed> {
    let (server, user) = (Server::find(), login_name());
    print_with(
        paths,
        || cups::target_queue(&server, &user),
        |queue, p| cups::print_file(&server, &user, queue, p).map(drop),
    )
}

/// [`print`] with `queue` naming the printer and `send` sending one file to it. cupsd is asked
/// for the printer only when a file is left to send.
fn print_with(
    paths: &[PathBuf],
    queue: impl FnOnce() -> Result<Result<String, cups::NoTarget>, cups::Error>,
    mut send: impl FnMut(&str, &Path) -> Result<(), cups::FileError>,
) -> Result<(), Failed> {
    let (mut failed, mut files) = (Vec::new(), Vec::new());
    for p in paths {
        match std::fs::metadata(p)
            .ok()
            .and_then(|m| cups::not_printable(&m))
        {
            Some(why) => failed.push((p.clone(), Why::Refused(why))),
            None => files.push(p),
        }
    }
    let mut sent = None;
    if !files.is_empty() {
        let printer = match queue() {
            Ok(Ok(q)) => q,
            Ok(Err(no)) => return Err(nowhere(paths, Nowhere::Target(no))),
            Err(e) => return Err(nowhere(paths, Nowhere::Cups(e))),
        };
        let mut took = Vec::new();
        for p in files {
            match send(&printer, p) {
                Ok(()) => took.push(p.clone()),
                Err(cups::FileError::Refused(r)) => failed.push((p.clone(), Why::Refused(r))),
                Err(cups::FileError::Cups(e)) => failed.push((p.clone(), Why::Cups(e))),
            }
        }
        sent = (!took.is_empty()).then_some(Sent {
            printer,
            files: took,
        });
    }
    match failed.is_empty() {
        true => Ok(()),
        false => Err(Failed::Files { failed, sent }),
    }
}

fn nowhere(paths: &[PathBuf], why: Nowhere) -> Failed {
    Failed::Nowhere {
        files: paths.to_vec(),
        why,
    }
}

/// The box's title and text: one sentence per file that did not print, then what was sent.
pub(crate) fn failed_box(failed: &Failed) -> (String, Message) {
    let (files, text) = match failed {
        Failed::Nowhere { files, why } => (
            files.len(),
            match why {
                Nowhere::Target(cups::NoTarget::NoPrinter) => tr!("print-no-printer").into(),
                Nowhere::Target(cups::NoTarget::NoDefault) => tr!("print-no-default").into(),
                Nowhere::Cups(e) => e.text().into(),
            },
        ),
        Failed::Files { failed, sent } => {
            let lines: Vec<String> = failed.iter().map(|(p, why)| sentence(p, why)).collect();
            let sent = sent.as_ref().map(|s| cups::sent_text(&s.files, &s.printer));
            let text = Message::list(&lines, 0).within(|lines| match sent {
                Some(sent) => format!("{lines}\n{sent}"),
                None => lines.to_string(),
            });
            (failed.len(), text)
        }
    };
    let first = match failed {
        Failed::Nowhere { files, .. } => files.first(),
        Failed::Files { failed, .. } => failed.first().map(|(p, _)| p),
    };
    let title = first.map_or_else(String::new, |p| cups::failed_title(p, files));
    (title, text)
}

fn sentence(path: &Path, why: &Why) -> String {
    match why {
        Why::Refused(r) => cups::refusal_text(r, path),
        Why::Cups(e) => tr!(
            "print-why-cups",
            file = cups::file_name(path),
            why = e.text()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_failure_is_named_in_the_title_and_several_are_counted_one_line_each() {
        let one = Failed::Files {
            failed: vec![("/home/ann/sub".into(), Why::Refused(cups::Refused::Folder))],
            sent: None,
        };
        let (title, text) = failed_box(&one);
        assert_eq!(title, "Could not print sub");
        assert_eq!(text, "sub is a folder, and only files print.");
        let two = Failed::Files {
            failed: vec![
                ("/a/pipe".into(), Why::Refused(cups::Refused::NotFile)),
                ("/a/b.txt".into(), Why::Cups(cups::Error::NotRunning)),
            ],
            sent: None,
        };
        let (title, text) = failed_box(&two);
        assert_eq!(title, "Could not print 2 files");
        assert_eq!(
            text,
            format!(
                "pipe is not a regular file, and only files print.\nb.txt did not print: {}",
                cups::Error::NotRunning.text()
            )
        );
    }

    #[test]
    fn with_nowhere_to_print_one_sentence_says_why() {
        let nowhere = |no| Failed::Nowhere {
            files: vec!["/a/note.txt".into(), "/a/b.txt".into()],
            why: Nowhere::Target(no),
        };
        assert_eq!(
            failed_box(&nowhere(cups::NoTarget::NoDefault)),
            (
                "Could not print 2 files".to_string(),
                "There is no default printer. Set one in Printers.".into()
            )
        );
        assert_eq!(
            failed_box(&nowhere(cups::NoTarget::NoPrinter)).1,
            "There is no printer. Add one in Printers."
        );
    }

    #[test]
    fn print_over_a_pipe_raises_the_warning_box_naming_it() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let pipe = dir.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.is_ok_and(|s| s.success()), "mkfifo pipe");
        let mut ctx = crate::tests::test_ctx();
        let place = crate::Place::Folder(dir.path().to_path_buf());
        let mut ex = crate::tests::test_explorer(place, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.items.len() == 1);
        ex.sv.selection.set_only(Some(0));
        ex.print_selected(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
        match ex.dialog() {
            Some(crate::dialogs::Dialog::Message {
                title,
                text,
                warning,
                ..
            }) => {
                assert_eq!(title, "Could not print pipe");
                assert_eq!(text, "pipe is not a regular file, and only files print.");
                assert!(warning, "the box wears the warning icon");
            }
            _ => panic!("a message box is up"),
        }
    }

    #[test]
    fn print_on_pictures_opens_the_print_dialog_and_hands_it_its_token() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for name in ["a.jpg", "b.png"] {
            std::fs::write(dir.path().join(name), b"picture").expect("write");
        }
        let mut ctx = crate::tests::test_ctx();
        let place = crate::Place::Folder(dir.path().to_path_buf());
        let mut ex = crate::tests::test_explorer(place, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.items.len() == 2);
        ex.sv.selection.select_all(2);
        ex.print_selected(&mut ctx);
        let print = repriseapp::print::PRINT;
        assert!(
            ex.children().iter().any(|c| c.id == print),
            "the Print dialog is up"
        );
        let enter = Event::Key(repriseapp::KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: Default::default(),
            edit: None,
        });
        let reply = ex.event(print, enter, &mut ctx);
        assert_eq!(reply.handoffs, 1, "a token for Save as PDF's file dialog");
        let reply = crate::tests::hand(&mut ex, None, &mut ctx);
        assert!(reply.spawn.is_empty(), "the token starts no program");
        assert!(ex.launches.is_empty(), "the token went to Print");
    }

    #[test]
    fn a_pipe_among_the_files_is_skipped_and_the_rest_print() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (hello, pipe) = (dir.path().join("hello.txt"), dir.path().join("pipe"));
        std::fs::write(&hello, b"hello").expect("write");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.is_ok_and(|s| s.success()), "mkfifo pipe");
        let mut jobs = Vec::new();
        let r = print_with(
            &[hello.clone(), pipe.clone()],
            || Ok(Ok("PDF".into())),
            |q, p| {
                jobs.push(format!("{q} {}", cups::file_name(p)));
                Ok(())
            },
        );
        assert_eq!(jobs, ["PDF hello.txt"]);
        let failed = r.expect_err("the pipe did not print");
        let (title, text) = failed_box(&failed);
        assert_eq!(title, "Could not print pipe");
        assert_eq!(
            text,
            "pipe is not a regular file, and only files print.\nhello.txt was sent to PDF."
        );
    }

    #[test]
    fn a_folder_alone_never_asks_cupsd_for_a_printer() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let r = print_with(
            &[dir.path().to_path_buf()],
            || panic!("no printer is needed"),
            |_, _| panic!("nothing is sent"),
        );
        assert_eq!(
            r,
            Err(Failed::Files {
                failed: vec![(
                    dir.path().to_path_buf(),
                    Why::Refused(cups::Refused::Folder)
                )],
                sent: None,
            })
        );
    }
}
