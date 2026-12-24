//! Save as PDF, the Print dialog's target with no printer: the file dialog child (`reprise-portal
//! --file`) asks where, the pages are drawn into that file as a job's are, and a balloon names it
//! with Open and Show in Folder. `reprise-portal --saved-pdf` takes the balloon and hands it to the
//! portal, so its buttons outlive the program that printed.

use super::doc::{Laid, Missed};
use super::spool;
use reprisebus::instance::Handoff;
use reprisebus::notify::{self, Balloon};
use reprisefs::filechild::{self, Answer, Filter, Input, Kind, Pattern};
use reprisefs::places::UserDirs;
use reprisekit::controls::printdlg::Range;
use reprisekit::tr;
use serde::{Deserialize, Serialize};
use std::io::{self, Seek, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const OPEN: &str = "open";
const FOLDER: &str = "folder";

/// Why Save as PDF wrote nothing.
#[derive(Debug)]
pub enum Failure {
    /// The Save dialog did not start.
    NoDialog,
    /// The Save dialog started and then failed or was killed.
    DialogFailed,
    /// Writing the file failed, with the system's message.
    Write(String),
}

impl Failure {
    pub fn text(&self) -> String {
        match self {
            Failure::NoDialog => tr!("print-pdf-no-dialog"),
            Failure::DialogFailed => tr!("print-pdf-dialog-failed"),
            Failure::Write(why) => tr!("print-pdf-failed", why = why.as_str()),
        }
    }
}

/// The name Save offers for document `title`: its name with `.pdf` in place of its extension,
/// and for a PDF a name of its own, so accepting it never replaces the document printed.
pub fn file_name(title: &str) -> String {
    let path = Path::new(title);
    let stem = (path.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| title.to_string());
    let pdf = (path.extension()).is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if pdf {
        format!(
            "{}.pdf",
            tr!("print-pdf-printed-name", name = stem.as_str())
        )
    } else {
        format!("{stem}.pdf")
    }
}

/// The folder Save opens in: the last PDF's folder, else the document's, else Documents; the
/// first of them still a folder.
pub fn start_folder(last: Option<&Path>, document: Option<&Path>) -> Option<PathBuf> {
    let documents = reprisefs::places::user_dir("DOCUMENTS", "Documents");
    (last.map(Path::to_path_buf).into_iter())
        .chain(document.map(Path::to_path_buf))
        .chain(documents)
        .find(|d| d.is_dir())
}

/// The file dialog child's input: Save, on [`file_name`] in `start`, PDF files listed, modal to
/// the window exported as `parent`, under this program's app id so it wears the program's icon.
pub fn input(title: &str, start: Option<PathBuf>, parent: Option<String>) -> Input {
    Input {
        modal: parent.is_some(),
        parent,
        app_id: crate::filedlg::remembered_app(),
        kind: Some(Kind::Save),
        title: tr!("print-save-as-pdf"),
        accept_label: tr!("print-pdf-save"),
        filters: vec![Filter {
            label: tr!("print-pdf-files"),
            patterns: vec![Pattern::Glob("*.pdf".into())],
        }],
        start: start
            .map(|d| d.into_os_string().into_vec())
            .unwrap_or_default(),
        name: file_name(title),
        ..Default::default()
    }
}

/// Runs the file dialog child on `input`, its window handed `handoff`; the file picked, or None
/// on a cancel. Blocks until the dialog closes; the dialog closes with this program.
pub fn ask(input: &Input, handoff: &Handoff) -> Result<Option<PathBuf>, Failure> {
    let mut cmd = Command::new("reprise-portal");
    cmd.arg("--file")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    handoff.apply(&mut cmd);
    reprisefs::subprocess::die_with_thread(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| {
        log::error!("save as pdf: reprise-portal --file: {e}");
        Failure::NoDialog
    })?;
    match filechild::exchange(&mut child, input) {
        Answer::Picked(out) => {
            Ok((out.paths.into_iter().next())
                .map(|p| PathBuf::from(std::ffi::OsStr::from_bytes(&p))))
        }
        Answer::Cancelled => Ok(None),
        Answer::Failed(why) => {
            log::warn!("save as pdf: the Save dialog failed: {why}");
            Err(Failure::DialogFailed)
        }
    }
}

/// `laid`'s pages in `range` drawn into a PDF at `path`, and what came out blank or was left out.
/// Written as every document is ([`reprisefs::ops::write_document_with`]), once the PDF is whole
/// in a file of its own: a save may rewrite the old file in place, which must not wait on the
/// drawing. A failed write, or one with no page, leaves what is at `path` as it was.
pub fn write(laid: &Laid, range: Range, path: &Path) -> io::Result<Missed> {
    let (mut pdf, missed) = spool::to_file(laid, range)?;
    if !missed.nothing {
        pdf.rewind()?;
        reprisefs::ops::write_document_with(path, |mut f| io::copy(&mut pdf, &mut f).map(drop))?;
    }
    Ok(missed)
}

/// What `reprise-portal --saved-pdf` reads as TOML on stdin: the balloon's program, document and
/// file.
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct Saved {
    pub app: String,
    pub name: String,
    pub path: Vec<u8>,
}

/// Starts `reprise-portal --saved-pdf` for document `name` saved at `path` as program `app`, and
/// returns: the helper has the portal show the balloon and run its buttons, or does so itself.
pub fn announce(app: &str, name: &str, path: &Path) {
    let saved = Saved {
        app: app.into(),
        name: name.into(),
        path: path.as_os_str().as_bytes().to_vec(),
    };
    let text = match toml::to_string(&saved) {
        Ok(t) => t,
        Err(e) => return log::warn!("save as pdf: balloon input: {e}"),
    };
    let child = Command::new("reprise-portal")
        .arg("--saved-pdf")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return log::warn!("save as pdf: reprise-portal --saved-pdf: {e}"),
    };
    if let Some(mut stdin) = child.stdin.take()
        && let Err(e) = stdin.write_all(text.as_bytes())
    {
        log::warn!("save as pdf: balloon input: {e}");
    }
    std::thread::spawn(move || child.wait());
}

/// Shows the balloon for document `name` saved at `path` as program `app`, and runs its buttons
/// until it closes. Blocks.
pub fn follow_saved(app: &str, name: &str, path: &Path) {
    let open = tr!("print-pdf-open");
    let folder = tr!("print-pdf-show-in-folder");
    let body = tr!(
        "print-pdf-saved",
        name = name,
        file = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        folder = UserDirs::read().shown(path.parent().unwrap_or(path))
    );
    let summary = tr!("print-pdf-saved-title");
    let b = Balloon {
        app,
        icon: "printer",
        summary: &summary,
        body: &body,
        actions: &[(OPEN, open.as_str()), (FOLDER, folder.as_str())],
    };
    let shown = notify::follow(&b, |key, token| {
        run(
            key,
            path,
            &Handoff {
                token,
                by_key: false,
            },
        )
    });
    if let Err(e) = shown {
        log::warn!("save as pdf: balloon: {e}");
    }
}

/// What button `key` of the balloon opens for `path`: the PDF in its type's program, or Explorer
/// with it selected.
fn run(key: &str, path: &Path, handoff: &Handoff) {
    let opening = match key {
        OPEN => {
            let apps = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
            let globs = reprisefs::apps::mime_globs();
            let terminal = repriseconf::current().terminal.clone();
            let found = reprisefs::props::open_in(path, &globs, &apps, &terminal);
            reprisefs::props::open_command(path, found)
        }
        FOLDER => reprisefs::props::shown_in_folder(path),
        _ => return,
    };
    crate::spawn_opening(&opening, handoff);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_doc() -> crate::print::Doc {
        crate::print::Doc::Text {
            font: crate::print::TextFont {
                family: String::new(),
                bold: false,
                italic: false,
                pt: 10,
            },
            lines: vec!["text".into()],
        }
    }

    #[test]
    fn a_failed_write_leaves_the_file_it_would_replace_as_it_was() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("report.pdf");
        std::fs::write(&target, b"old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o444)).unwrap();
        let laid = Laid::new(text_doc(), crate::print::locale_setup(), "report.txt");
        assert!(write(&laid, Range::All, &target).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        assert!(write(&laid, Range::All, &dir.path().join("new.pdf")).is_err());
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "nothing left beside it"
        );
    }

    #[test]
    fn a_file_rewritten_in_place_keeps_its_text_until_the_pages_are_drawn() {
        let dir = tempfile::tempdir().unwrap();
        let (target, twin) = (dir.path().join("a.pdf"), dir.path().join("twin.pdf"));
        std::fs::write(&target, b"old").unwrap();
        std::fs::hard_link(&target, &twin).unwrap();
        let (tx, held) = std::sync::mpsc::channel();
        let read = target.clone();
        let draw = move |_, (w, h)| {
            let _ = tx.send(std::fs::read(&read).unwrap());
            Some(reprisekit::raster::Canvas::new(w, h))
        };
        let doc = crate::print::Doc::Pages {
            sizes: vec![(72.0, 72.0)],
            draw: std::sync::Arc::new(draw),
            copy: None,
            protected: false,
        };
        let laid = Laid::new(doc, crate::print::locale_setup(), "a.pdf");
        write(&laid, Range::All, &target).expect("the PDF is written");
        assert_eq!(held.recv().unwrap(), b"old");
        let written = std::fs::read(&twin).unwrap();
        assert!(written.starts_with(b"%PDF") && written.ends_with(b"%%EOF\n"));
    }

    #[test]
    fn a_name_as_long_as_a_name_may_be_saves() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join(format!("{}.pdf", "n".repeat(246)));
        std::fs::write(&target, b"old").unwrap();
        let laid = Laid::new(text_doc(), crate::print::locale_setup(), "report.txt");
        write(&laid, Range::All, &target).expect("the PDF is written");
        assert!(std::fs::read(&target).unwrap().starts_with(b"%PDF"));
    }

    #[test]
    fn pictures_none_of_which_read_write_no_pdf_and_leave_the_file_there_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fake.jpg");
        std::fs::write(&fake, b"not a picture").unwrap();
        let doc = crate::print::Doc::Files(vec![fake]);
        let laid = Laid::new(doc, crate::print::locale_setup(), "fake.jpg");
        let (kept, fresh) = (dir.path().join("kept.pdf"), dir.path().join("fresh.pdf"));
        std::fs::write(&kept, b"old").unwrap();
        let link = dir.path().join("link.pdf");
        std::os::unix::fs::symlink("fresh.pdf", &link).unwrap();
        for target in [&kept, &fresh, &link] {
            let missed = write(&laid, Range::All, target).expect("nothing fails");
            assert!(missed.nothing, "no page to save");
        }
        assert_eq!(std::fs::read(&kept).unwrap(), b"old");
        assert!(!fresh.exists(), "no file where none was");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            3,
            "nothing left beside them"
        );
    }

    #[test]
    fn a_replaced_pdf_keeps_its_permissions_and_the_symlink_to_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("report.pdf");
        let link = dir.path().join("latest.pdf");
        std::fs::write(&target, b"old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink("report.pdf", &link).unwrap();
        let laid = Laid::new(text_doc(), crate::print::locale_setup(), "report.txt");
        write(&laid, Range::All, &link).expect("the PDF is written");
        assert!(
            link.symlink_metadata().unwrap().is_symlink(),
            "the link stays"
        );
        let written = std::fs::read(&target).unwrap();
        assert!(written.starts_with(b"%PDF"), "the link's file is replaced");
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn save_opens_in_the_last_pdf_folder_else_the_document_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (last, doc) = (dir.path().join("last"), dir.path().join("doc"));
        std::fs::create_dir(&last).unwrap();
        std::fs::create_dir(&doc).unwrap();
        let start = |l: Option<&Path>, d: Option<&Path>| start_folder(l, d);
        assert_eq!(start(Some(&last), Some(&doc)), Some(last.clone()));
        assert_eq!(start(None, Some(&doc)), Some(doc.clone()));
        let gone = dir.path().join("gone");
        assert_eq!(
            start(Some(&gone), Some(&doc)),
            Some(doc),
            "a removed folder is passed over"
        );
    }

    #[test]
    fn save_is_modal_to_the_window_it_opens_over() {
        let input = input("a.txt", None, Some("h".into()));
        assert_eq!(input.parent.as_deref(), Some("h"));
        assert!(input.modal);
        assert!(
            !super::input("a.txt", None, None).modal,
            "no owner, nothing to block"
        );
    }

    #[test]
    fn save_offers_a_printed_pdf_a_name_of_its_own() {
        assert_eq!(file_name("report.pdf"), "report (printed).pdf");
        assert_eq!(file_name("Report.PDF"), "Report (printed).pdf");
        assert_eq!(file_name("notes.txt"), "notes.pdf");
    }

    #[test]
    fn a_save_dialog_that_failed_says_no_pdf_was_written() {
        assert_eq!(
            Failure::DialogFailed.text(),
            "The Save dialog closed unexpectedly, so no PDF was written."
        );
    }

    #[test]
    fn save_offers_the_document_name_with_pdf_in_place_of_its_extension() {
        assert_eq!(
            file_name("Letter to Mr Smith.txt"),
            "Letter to Mr Smith.pdf"
        );
        assert_eq!(file_name("Untitled"), "Untitled.pdf");
        assert_eq!(file_name("photo.final.png"), "photo.final.pdf");
    }
}
