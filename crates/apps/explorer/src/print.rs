//! Print on a file's menu: each selected file goes to the default printer as its own job, through
//! repriseapp's CUPS client. A folder, a FIFO or a device among them prints nothing.

use std::path::{Path, PathBuf};

use repriseapp::print::{cups, http::Server, login_name};
use reprisekit::tr;

/// Why the files of a Print did not all print.
#[derive(Debug, PartialEq)]
pub(crate) enum Failed {
    /// cupsd has no default printer, or could not be asked for it; nothing was sent.
    NoDefault {
        files: Vec<PathBuf>,
        why: Option<cups::Error>,
    },
    /// The files refused before anything was sent, or that cupsd did not take.
    Files(Vec<(PathBuf, Why)>),
}

#[derive(Debug, PartialEq)]
pub(crate) enum Why {
    Refused(cups::Refused),
    Cups(cups::Error),
}

/// Prints `paths` on the default printer. Blocks on cupsd.
pub(crate) fn print(paths: &[PathBuf]) -> Result<(), Failed> {
    let refused: Vec<_> = (paths.iter())
        .filter_map(|p| {
            let why = cups::not_printable(&std::fs::metadata(p).ok()?)?;
            Some((p.clone(), Why::Refused(why)))
        })
        .collect();
    if !refused.is_empty() {
        return Err(Failed::Files(refused));
    }
    let (server, user) = (Server::find(), login_name());
    let queue = match cups::default_queue(&server, &user) {
        Ok(Some(q)) => q,
        Ok(None) => return Err(no_default(paths, None)),
        Err(e) => return Err(no_default(paths, Some(e))),
    };
    let failed: Vec<_> = (paths.iter())
        .filter_map(|p| {
            let why = match cups::print_file(&server, &user, &queue, p).err()? {
                cups::FileError::Refused(r) => Why::Refused(r),
                cups::FileError::Cups(e) => Why::Cups(e),
            };
            Some((p.clone(), why))
        })
        .collect();
    match failed.is_empty() {
        true => Ok(()),
        false => Err(Failed::Files(failed)),
    }
}

fn no_default(paths: &[PathBuf], why: Option<cups::Error>) -> Failed {
    Failed::NoDefault {
        files: paths.to_vec(),
        why,
    }
}

/// The error box's title and text: one sentence per file that did not print.
pub(crate) fn failed_box(failed: &Failed) -> (String, String) {
    let (files, text) = match failed {
        Failed::NoDefault { files, why: None } => (files.len(), tr!("print-no-default")),
        Failed::NoDefault {
            files,
            why: Some(e),
        } => (files.len(), e.text()),
        Failed::Files(f) => {
            let lines: Vec<String> = f.iter().map(|(p, why)| sentence(p, why)).collect();
            (f.len(), lines.join("\n"))
        }
    };
    let first = match failed {
        Failed::NoDefault { files, .. } => files.first(),
        Failed::Files(f) => f.first().map(|(p, _)| p),
    };
    let file = first.map(|p| name(p)).unwrap_or_default();
    (tr!("print-failed", count = files, file = file), text)
}

fn sentence(path: &Path, why: &Why) -> String {
    let file = name(path);
    match why {
        Why::Refused(cups::Refused::Folder) => tr!("print-why-folder", file = file),
        Why::Refused(cups::Refused::NotFile) => tr!("print-why-not-file", file = file),
        Why::Refused(cups::Refused::TooBig) => tr!(
            "print-why-too-big",
            file = file,
            mb = cups::MAX_DOCUMENT >> 20
        ),
        Why::Refused(cups::Refused::Unreadable(e)) => {
            tr!("print-why-unreadable", file = file, why = e.as_str())
        }
        Why::Cups(e) => tr!("print-why-cups", file = file, why = e.text()),
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy())
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_failure_is_named_in_the_title_and_several_are_counted_one_line_each() {
        let one = Failed::Files(vec![(
            "/home/ann/sub".into(),
            Why::Refused(cups::Refused::Folder),
        )]);
        assert_eq!(
            failed_box(&one),
            (
                "Could not print sub".to_string(),
                "sub is a folder, and only files print.".to_string()
            )
        );
        let two = Failed::Files(vec![
            ("/a/pipe".into(), Why::Refused(cups::Refused::NotFile)),
            ("/a/b.txt".into(), Why::Cups(cups::Error::NotRunning)),
        ]);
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
    fn no_default_printer_is_one_sentence_for_every_file() {
        let none = Failed::NoDefault {
            files: vec!["/a/note.txt".into()],
            why: None,
        };
        assert_eq!(
            failed_box(&none),
            (
                "Could not print note.txt".to_string(),
                "There is no default printer. Set one in Printers.".to_string()
            )
        );
    }

    #[test]
    fn a_folder_among_the_files_prints_nothing() {
        let dir =
            std::env::temp_dir().join(format!("reprise-explorer-print-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, b"a").unwrap();
        let r = print(&[file, dir.clone()]);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(
            r,
            Err(Failed::Files(vec![(
                dir,
                Why::Refused(cups::Refused::Folder)
            )]))
        );
    }
}
