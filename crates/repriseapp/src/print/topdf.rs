//! Save as PDF, the Print dialog's target with no printer: the file dialog child (`reprise-portal
//! --file`) asks where, the pages are drawn into that file as a job's are, and a balloon names it
//! with Open and Show in Folder.

use super::doc::Laid;
use super::spool;
use reprisebus::instance::Handoff;
use reprisebus::notify::{self, Balloon};
use reprisefs::filechild::{Filter, Input, Kind, Output, Pattern};
use reprisekit::controls::printdlg::Range;
use reprisekit::tr;
use std::io::{self, BufWriter, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const OPEN: &str = "open";
const FOLDER: &str = "folder";

/// Why Save as PDF wrote nothing.
#[derive(Debug)]
pub enum Failure {
    /// The Save dialog did not start.
    NoDialog,
    /// Writing the file failed, with the system's message.
    Write(String),
}

impl Failure {
    pub fn text(&self) -> String {
        match self {
            Failure::NoDialog => tr!("print-pdf-no-dialog"),
            Failure::Write(why) => tr!("print-pdf-failed", why = why.as_str()),
        }
    }
}

/// The name Save offers for document `title`: its name with `.pdf` in place of its extension.
pub fn file_name(title: &str) -> String {
    let stem = Path::new(title)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| title.to_string());
    format!("{stem}.pdf")
}

/// The file dialog child's input: Save, on [`file_name`] in Documents, PDF files listed.
pub fn input(title: &str) -> Input {
    let documents = reprisefs::places::user_dir("DOCUMENTS", "Documents");
    Input {
        kind: Some(Kind::Save),
        title: tr!("print-save-as-pdf"),
        accept_label: tr!("print-pdf-save"),
        filters: vec![Filter {
            label: tr!("print-pdf-files"),
            patterns: vec![Pattern::Glob("*.pdf".into())],
        }],
        start: documents
            .map(|d| d.into_os_string().into_vec())
            .unwrap_or_default(),
        name: file_name(title),
        ..Default::default()
    }
}

/// Runs the file dialog child on `input`, its window handed `handoff`; the file picked, or None
/// on a cancel or a child that failed after it started. Blocks until the dialog closes.
pub fn ask(input: &Input, handoff: &Handoff) -> Result<Option<PathBuf>, Failure> {
    let Ok(text) = toml::to_string(input).map_err(|e| log::warn!("save as pdf: input: {e}")) else {
        return Err(Failure::NoDialog);
    };
    let mut cmd = Command::new("reprise-portal");
    cmd.arg("--file")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    handoff.apply(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| {
        log::error!("save as pdf: reprise-portal --file: {e}");
        Failure::NoDialog
    })?;
    if let Some(mut stdin) = child.stdin.take()
        && let Err(e) = stdin.write_all(text.as_bytes())
    {
        log::warn!("save as pdf: writing the input: {e}");
    }
    let mut answer = String::new();
    if let Some(mut out) = child.stdout.take()
        && let Err(e) = out.read_to_string(&mut answer)
    {
        log::warn!("save as pdf: reading the answer: {e}");
    }
    match child.wait() {
        Ok(status) if !status.success() => log::warn!("save as pdf: the Save dialog {status}"),
        Ok(_) => {}
        Err(e) => log::warn!("save as pdf: {e}"),
    }
    let out: Output = toml::from_str(&answer).unwrap_or_default();
    let path = out.paths.into_iter().next();
    Ok(path.map(|p| PathBuf::from(std::ffi::OsStr::from_bytes(&p))))
}

/// `laid`'s pages in `range` drawn into a PDF at `path`, and the pages (from 0) that came out
/// blank. The pages go to a new file beside `path` that replaces it once written whole, so a
/// failed write leaves a file already at `path` as it was. A replaced file keeps its permissions
/// where the folder allows them, and a symlink at `path` to an existing file keeps pointing at the
/// file written.
pub fn write(laid: &Laid, range: Range, path: &Path) -> io::Result<Vec<u32>> {
    let resolved = std::fs::canonicalize(path).ok();
    let path = resolved.as_deref().unwrap_or(path);
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    let mut partial = std::ffi::OsString::from(".");
    partial.push(name);
    partial.push(format!(".{}.partial", std::process::id()));
    let partial = dir.unwrap_or(Path::new(".")).join(partial);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial)?;
    let written = spool::spool(laid, range, BufWriter::new(file)).and_then(|(out, blank)| {
        let file = out.into_inner().map_err(io::IntoInnerError::into_error)?;
        if let Ok(old) = std::fs::metadata(path)
            && let Err(e) = file.set_permissions(old.permissions())
        {
            log::warn!("save as pdf: keeping the replaced file's permissions: {e}");
        }
        file.sync_all()?;
        std::fs::rename(&partial, path)?;
        if let Err(e) =
            std::fs::File::open(dir.unwrap_or(Path::new("."))).and_then(|d| d.sync_all())
        {
            log::warn!("save as pdf: syncing the folder: {e}");
        }
        Ok(blank)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

/// Shows the balloon for document `name` saved at `path` as program `app`, and runs its buttons
/// until it closes. Blocks, so for a thread of its own.
pub fn announce(app: &str, name: &str, path: &Path) {
    let open = tr!("print-pdf-open");
    let folder = tr!("print-pdf-show-in-folder");
    let body = tr!(
        "print-pdf-saved",
        name = name,
        path = path.display().to_string()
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
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        let laid = Laid::new(text_doc(), crate::print::locale_setup(), "report.txt");
        assert!(write(&laid, Range::All, &target).is_err());
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "nothing left beside it"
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
    fn save_offers_the_document_name_with_pdf_in_place_of_its_extension() {
        assert_eq!(
            file_name("Letter to Mr Smith.txt"),
            "Letter to Mr Smith.pdf"
        );
        assert_eq!(file_name("Untitled"), "Untitled.pdf");
        assert_eq!(file_name("photo.final.png"), "photo.final.pdf");
    }
}
