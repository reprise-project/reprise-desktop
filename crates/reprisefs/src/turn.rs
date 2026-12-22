//! Rotate on picture files: a JPEG faces another way by its Exif orientation alone
//! ([`orient::turned_jpeg`]), so nothing is coded again. Any other file is left as it is and named.

use crate::orient::{self, Orient, Stuck};
use crate::undo::{Changed, Fnv, Replaced, Since, Stamp, Undoable};
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;
use std::fs::{File, Metadata};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

/// The largest JPEG read to turn it.
const MAX_FILE: u64 = 512 << 20;

/// How much later than the picture it replaces a turned one is dated at least: caches tell the two
/// apart by whole seconds, and FAT keeps every other one.
const LATER: Duration = Duration::from_secs(2);

/// Why a file was not turned.
#[derive(Debug)]
pub enum NotTurned {
    /// Not a JPEG: no other type turns without coding its picture again.
    Type,
    Exif(Stuck),
    ReadOnly,
    /// Written by another program between the read and the write.
    Changed,
    Io(io::Error),
}

impl From<io::Error> for NotTurned {
    fn from(e: io::Error) -> NotTurned {
        NotTurned::Io(e)
    }
}

impl std::fmt::Display for NotTurned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let why = match self {
            NotTurned::Type => "type",
            NotTurned::Exif(Stuck::Unreadable) => "exif",
            NotTurned::Exif(Stuck::Full) => "exif-full",
            NotTurned::Exif(Stuck::Conflict) => "exif-conflict",
            NotTurned::ReadOnly => "read-only",
            NotTurned::Changed => "changed",
            NotTurned::Io(e) => return f.write_str(&reprisekit::ioerr::why(e)),
        };
        f.write_str(&tr!("not-turned-why", why = why))
    }
}

/// What [`turn_all`] did: an undo entry per file it turned and the files that replaced, for
/// [`crate::undo::SharedUndo::push_turned`], and the files it left alone.
#[derive(Debug, Default)]
pub struct Turned {
    pub undos: Vec<Undoable>,
    pub replaced: Vec<Replaced>,
    pub left: Vec<(PathBuf, NotTurned)>,
}

/// Held over a whole batch: a second batch on the same files, or an Undo, starts from what the
/// first one wrote, so the undo entries come off in the order they went on.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static TURNING: Mutex<()> = Mutex::new(());
    TURNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Turns each picture in `paths` a quarter, clockwise when `cw`; a link turns its target, and a
/// file named twice turns once. Blocks on the files.
pub fn turn_all(paths: &[PathBuf], cw: bool) -> Turned {
    let _held = one_at_a_time();
    let mut out = Turned::default();
    let mut seen = std::collections::HashSet::new();
    for path in paths {
        let done = (std::fs::canonicalize(path).map_err(NotTurned::Io)).and_then(|real| match seen
            .insert(real.clone())
        {
            true => turn(&real, cw, None).map(Some),
            false => Ok(None),
        });
        match done {
            Ok(done) => {
                let (undo, replaced) = done.unzip();
                out.undos.extend(undo);
                out.replaced.extend(replaced);
            }
            Err(why) => {
                log::warn!("rotate {}: {why}", path.display());
                out.left.push((path.clone(), why));
            }
        }
    }
    out
}

/// Reverses a turn that left `path` holding bytes of the fingerprint `left`: what reverses it
/// again. A file changed since is refused.
pub(crate) fn turn_back(path: &Path, cw: bool, left: u64) -> io::Result<(Undoable, Replaced)> {
    let _held = one_at_a_time();
    turn(path, !cw, Some(left)).map_err(|why| match why {
        NotTurned::Io(e) => e,
        NotTurned::Changed => Changed::error(path, Since::Turned, false),
        why => io::Error::other(why.to_string()),
    })
}

/// Turns the JPEG at `path`, only while its bytes have the fingerprint `was` when given.
fn turn(path: &Path, cw: bool, was: Option<u64>) -> Result<(Undoable, Replaced), NotTurned> {
    let read = std::fs::metadata(path)?;
    let bytes = crate::ops::read_regular(path, MAX_FILE)?;
    if was.is_some_and(|was| was != fingerprint(&bytes)) {
        return Err(Changed::error(path, Since::Turned, false).into());
    }
    if !orient::is_jpeg(&bytes) {
        return Err(NotTurned::Type);
    }
    let by = if cw { Orient::CW } else { Orient::CCW };
    let turned = orient::turned_jpeg(&bytes, by).map_err(NotTurned::Exif)?;
    if crate::ops::is_read_only(path) {
        return Err(NotTurned::ReadOnly);
    }
    let replaced = write_over(path, &read, &turned)?;
    let undo = Undoable::Turned {
        path: path.to_path_buf(),
        cw,
        left: fingerprint(&turned),
    };
    Ok((undo, replaced))
}

/// Writes `turned` over the picture at `path`, dated [`LATER`] than it at least, only while that is
/// still the file `read` describes.
fn write_over(path: &Path, read: &Metadata, turned: &[u8]) -> Result<Replaced, NotTurned> {
    if !is_still(path, read) {
        return Err(NotTurned::Changed);
    }
    let mut changed = false;
    let was = Stamp::of(read);
    let mut left = was;
    let written = crate::ops::write_document_with(path, |mut f: &File| {
        f.write_all(turned)?;
        let least = read.modified()?.checked_add(LATER);
        if let Some(least) = least.filter(|least| SystemTime::now() < *least)
            && let Err(e) = f.set_modified(least)
        {
            log::debug!("date {}: {e}", path.display());
        }
        left = Stamp::of(&f.metadata()?);
        // Written in place, the file at `path` is `f` itself.
        if left.id != was.id {
            f.sync_all()?;
            changed = !is_still(path, read);
        }
        match changed {
            true => Err(io::Error::other("changed since it was read")),
            false => Ok(()),
        }
    });
    match changed {
        true => Err(NotTurned::Changed),
        false => Ok(written.map(|()| Replaced {
            path: path.to_path_buf(),
            read: was,
            left,
        })?),
    }
}

/// Whether the file at `path` is the one `read` describes, unchanged.
fn is_still(path: &Path, read: &Metadata) -> bool {
    std::fs::metadata(path).is_ok_and(|m| Stamp::of(&m) == Stamp::of(read))
}

fn fingerprint(bytes: &[u8]) -> u64 {
    let mut h = Fnv::default();
    h.write(bytes);
    h.0
}

/// The warning box, title and text, naming the files `left` alone and why; None with none.
pub fn left_box(left: &[(PathBuf, NotTurned)]) -> Option<(String, Message)> {
    let named = crate::ops::LeftOut::NAMED;
    let lines: Vec<String> = (left.iter().take(named))
        .map(|(p, why)| format!("{}: {why}", crate::bincap::label(p)))
        .collect();
    (!left.is_empty()).then(|| {
        let text = Message::list(&lines, left.len().saturating_sub(named))
            .within(|items| tr!("not-turned", count = left.len(), items = items));
        (tr!("not-turned-title"), text)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::undo::{Label, SharedUndo, landed};
    use std::os::unix::fs::MetadataExt;

    fn jpeg() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbImage::from_fn(5, 3, |x, y| image::Rgb([x as u8 * 60, y as u8 * 120, 90]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        bytes
    }

    fn facing(path: &Path) -> Option<Orient> {
        let bytes = std::fs::read(path).unwrap();
        orient::jpeg_exif(&bytes).and_then(orient::exif_facing)
    }

    #[test]
    fn two_rotates_of_a_set_undo_and_redo_one_after_the_other() {
        let t = tempfile::tempdir().unwrap();
        let paths = ["a.jpg", "b.jpg"].map(|n| t.path().join(n));
        paths
            .iter()
            .for_each(|p| std::fs::write(p, jpeg()).unwrap());
        let undos = SharedUndo::at(t.path().join("undo"));
        for _ in 0..2 {
            let turned = turn_all(&paths, true);
            assert!(turned.left.is_empty(), "{:?}", turned.left);
            undos.push_turned(turned.undos, &turned.replaced);
        }
        assert_eq!(undos.label(), Some(Label::Rotate));
        let both = |want: Orient| paths.iter().all(|p| facing(p) == Some(want));
        assert!(both(Orient::turns(2)));
        for want in [Orient::CW, Orient::UPRIGHT] {
            let (undo, running) = undos.take().unwrap();
            let (done, error, reversed) = undo.reverse(None, false);
            assert_eq!((done, error.map(|e| e.to_string())), (2, None));
            undos.put_back(undo, running, done, None, reversed);
            assert!(both(want), "{want:?}");
        }
        let (id, label) = undos.redo_head().unwrap();
        assert_eq!(label, Label::Rotate);
        let (redo, running) = undos.take_redo(id).unwrap();
        let (done, error, reversed) = redo.reverse(None, false);
        assert_eq!((done, error.map(|e| e.to_string())), (2, None));
        undos.put_back(redo, running, done, None, reversed);
        assert!(both(Orient::CW));
        assert_eq!(undos.label(), Some(Label::Rotate));
    }

    #[test]
    fn an_undo_leaves_a_picture_changed_since_as_it_is() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("a.jpg");
        std::fs::write(&path, jpeg()).unwrap();
        let turned = turn_all(std::slice::from_ref(&path), false);
        std::fs::write(&path, jpeg()).unwrap();
        let mut out = crate::undo::Reversed::default();
        let e = turned.undos[0].reverse(None, false, Since::Copied, &mut out);
        assert_eq!(
            e.unwrap_err().to_string(),
            "'a.jpg' has changed since it was rotated"
        );
        assert_eq!(std::fs::read(&path).unwrap(), jpeg());
    }

    #[test]
    fn an_undo_past_a_picture_that_is_gone_turns_the_others_back() {
        let t = tempfile::tempdir().unwrap();
        let [a, b, c] = ["a.jpg", "b.jpg", "c.jpg"].map(|n| t.path().join(n));
        let paths = [a.clone(), b.clone(), c.clone()];
        paths
            .iter()
            .for_each(|p| std::fs::write(p, jpeg()).unwrap());
        let undos = SharedUndo::at(t.path().join("undo"));
        let turned = turn_all(&paths, true);
        undos.push_turned(turned.undos, &turned.replaced);
        std::fs::remove_file(&b).unwrap();
        let mut errors = Vec::new();
        while let Some((undo, running)) = undos.take() {
            let (done, error, reversed) = undo.reverse(None, false);
            errors.extend(error.as_ref().map(|e| e.to_string()));
            undos.put_back(undo, running, done, error.as_ref(), reversed);
        }
        assert_eq!(errors.len(), 1, "{errors:?}");
        let upright = Some(Orient::UPRIGHT);
        assert_eq!((facing(&a), facing(&c)), (upright, upright));
    }

    /// Undoes (or redoes) the newest entry whole, giving what stopped it.
    fn step(undos: &SharedUndo, redo: bool) -> Option<String> {
        step_in(undos, redo, None)
    }

    fn step_in(
        undos: &SharedUndo,
        redo: bool,
        bins: Option<&crate::trash::Bins>,
    ) -> Option<String> {
        let (undo, running) = match redo {
            true => undos.take_redo(undos.redo_head().unwrap().0).unwrap(),
            false => undos.take().unwrap(),
        };
        let (done, error, reversed) = undo.reverse(bins, false);
        undos.put_back(undo, running, done, error.as_ref(), reversed);
        error.map(|e| e.to_string())
    }

    fn rename(from: &Path, to: &Path) -> Undoable {
        std::fs::rename(from, to).unwrap();
        Undoable::Rename {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            id: crate::undo::file_id(to),
        }
    }

    #[test]
    fn a_rename_undoes_and_redoes_past_the_turns_made_after_it() {
        let t = tempfile::tempdir().unwrap();
        let [a, b, c] = ["a.jpg", "b.jpg", "c.jpg"].map(|n| t.path().join(n));
        std::fs::write(&a, jpeg()).unwrap();
        let undos = SharedUndo::at(t.path().join("undo"));
        undos.push(rename(&a, &b));
        let turned = turn_all(std::slice::from_ref(&b), true);
        let ids = &turned.replaced[0];
        assert_ne!(
            ids.read.id, ids.left.id,
            "the turn puts a new file at the name"
        );
        assert_eq!(crate::undo::file_id(&b), Some(ids.left.id));
        undos.push_turned(turned.undos, &turned.replaced);
        undos.push(rename(&b, &c));
        for _ in 0..2 {
            for _ in 0..3 {
                assert_eq!(step(&undos, false), None);
            }
            assert_eq!(facing(&a), Some(Orient::UPRIGHT));
            for _ in 0..3 {
                assert_eq!(step(&undos, true), None);
            }
            assert_eq!(facing(&c), Some(Orient::CW));
        }
    }

    #[test]
    fn a_batch_move_with_turned_pictures_undoes_in_one_step() {
        let t = tempfile::tempdir().unwrap();
        let into = t.path().join("into");
        std::fs::create_dir(&into).unwrap();
        let undos = SharedUndo::at(t.path().join("undo"));
        let names = ["a.jpg", "b.jpg", "c.jpg"];
        let moves = names.map(|n| {
            let (from, to) = (t.path().join(n), into.join(n));
            std::fs::write(&from, jpeg()).unwrap();
            std::fs::rename(&from, &to).unwrap();
            let id = crate::undo::file_id(&to);
            Undoable::Move {
                from,
                to,
                listed: false,
                id,
                left: None,
                link: None,
            }
        });
        undos.push_all(moves.into());
        let turned = turn_all(&[into.join("a.jpg"), into.join("b.jpg")], true);
        undos.push_turned(turned.undos, &turned.replaced);
        assert_eq!(step(&undos, false), None, "the turn");
        assert_eq!(step(&undos, false), None, "the whole move");
        for n in names {
            assert!(t.path().join(n).exists() && !into.join(n).exists(), "{n}");
        }
        assert_eq!(undos.label(), None);
    }

    #[test]
    fn a_foreign_file_at_the_name_is_refused_though_it_was_turned() {
        let t = tempfile::tempdir().unwrap();
        let [a, b, kept] = ["a.jpg", "b.jpg", "kept.jpg"].map(|n| t.path().join(n));
        std::fs::write(&a, jpeg()).unwrap();
        let undos = SharedUndo::at(t.path().join("undo"));
        undos.push(rename(&a, &b));
        // Kept elsewhere, so the foreign file cannot get its inode.
        std::fs::rename(&b, &kept).unwrap();
        std::fs::write(&b, jpeg()).unwrap();
        let turned = turn_all(std::slice::from_ref(&b), true);
        undos.push_turned(turned.undos, &turned.replaced);
        assert_eq!(step(&undos, false), None, "the turn");
        assert!(step(&undos, false).is_some(), "the rename");
        assert!(b.exists() && !a.exists());
    }

    /// The file system gives the turned picture the inode a file renamed earlier had, gone from the
    /// name since.
    #[test]
    fn a_foreign_file_turned_onto_a_reused_inode_is_refused_by_the_older_rename() {
        let t = tempfile::tempdir().unwrap();
        let [a, b] = ["a.jpg", "b.jpg"].map(|n| t.path().join(n));
        std::fs::write(&b, jpeg()).unwrap();
        let undos = SharedUndo::at(t.path().join("undo"));
        let turned = turn_all(std::slice::from_ref(&b), true);
        undos.push(Undoable::Rename {
            from: a.clone(),
            to: b.clone(),
            id: Some(turned.replaced[0].left.id),
        });
        undos.push_turned(turned.undos, &turned.replaced);
        assert_eq!(step(&undos, false), None, "the turn");
        assert!(step(&undos, false).is_some(), "the rename");
        assert!(b.exists() && !a.exists());
    }

    /// Each way an item lands with its fingerprint, holding a picture or being one.
    fn landings(t: &Path) -> [(PathBuf, Undoable); 4] {
        let [copy, folder, zip, back] = ["a.jpg", "copy", "zip", "b.jpg"].map(|n| t.join(n));
        let mut pictures = vec![copy.clone(), back.clone()];
        for d in [&folder, &zip] {
            std::fs::create_dir_all(d.join("sub")).unwrap();
            std::fs::write(d.join("notes.txt"), "notes").unwrap();
            pictures.push(d.join("sub/c.jpg"));
        }
        for p in &pictures {
            std::fs::write(p, jpeg()).unwrap();
        }
        [
            (copy.clone(), Undoable::Copied(copy.clone(), landed(&copy))),
            (
                folder.join("sub/c.jpg"),
                Undoable::Copied(folder.clone(), landed(&folder)),
            ),
            (
                zip.join("sub/c.jpg"),
                Undoable::Extracted(zip.clone(), landed(&zip).unwrap()),
            ),
            (
                back.clone(),
                Undoable::Batch(vec![Undoable::Restored(back.clone(), landed(&back))]),
            ),
        ]
    }

    /// Whether the undo of what landed would find it as it landed.
    fn as_landed(u: &Undoable) -> bool {
        match u {
            Undoable::Copied(p, l) | Undoable::Restored(p, l) => landed(p) == *l,
            Undoable::Extracted(p, l) => landed(p) == Some(*l),
            Undoable::Batch(items) => items.iter().all(as_landed),
            _ => false,
        }
    }

    #[test]
    fn what_landed_with_a_picture_undoes_past_its_turn_and_the_turns_undo() {
        let t = tempfile::tempdir().unwrap();
        for (i, (picture, entry)) in landings(t.path()).into_iter().enumerate() {
            let undos = SharedUndo::at(t.path().join(format!("undo{i}")));
            undos.push(entry);
            let turned = turn_all(std::slice::from_ref(&picture), true);
            undos.push_turned(turned.undos, &turned.replaced);
            assert_eq!(step(&undos, false), None, "{picture:?}");
            assert_eq!(facing(&picture), Some(Orient::UPRIGHT));
            assert_eq!(undos.top(|_, u| as_landed(u)), Some(true), "{picture:?}");
        }
    }

    #[test]
    fn what_landed_is_followed_through_a_later_rename() {
        let t = tempfile::tempdir().unwrap();
        let [a, b] = ["a", "b"].map(|n| t.path().join(n));
        std::fs::create_dir(&a).unwrap();
        std::fs::write(a.join("c.jpg"), jpeg()).unwrap();
        let undos = SharedUndo::at(t.path().join("undo"));
        undos.push(Undoable::Copied(a.clone(), landed(&a)));
        undos.push(rename(&a, &b));
        let turned = turn_all(&[b.join("c.jpg")], true);
        undos.push_turned(turned.undos, &turned.replaced);
        assert_eq!(step(&undos, false), None, "the turn");
        assert_eq!(step(&undos, false), None, "the rename");
        assert_eq!(undos.top(|_, u| as_landed(u)), Some(true));
    }

    #[test]
    fn a_folder_pasted_before_a_picture_was_pasted_into_it_undoes_past_its_turn() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        let picture = a.join("x.jpg");
        std::fs::create_dir(&a).unwrap();
        std::fs::write(a.join("notes.txt"), "notes").unwrap();
        let undos = SharedUndo::at(t.path().join("undo"));
        undos.push(Undoable::Copied(a.clone(), landed(&a)));
        std::fs::write(&picture, jpeg()).unwrap();
        undos.push(Undoable::Copied(picture.clone(), landed(&picture)));
        let turned = turn_all(std::slice::from_ref(&picture), true);
        undos.push_turned(turned.undos, &turned.replaced);
        let bins = crate::trash::Bins::new(t.path().join("Trash"), Vec::new());
        for undone in ["the turn", "the picture", "the folder"] {
            assert_eq!(step_in(&undos, false, Some(&bins)), None, "{undone}");
        }
        assert!(!a.exists());
    }

    #[test]
    fn what_landed_with_a_picture_edited_before_its_turn_stays_changed() {
        let t = tempfile::tempdir().unwrap();
        for (i, (picture, entry)) in landings(t.path()).into_iter().enumerate() {
            let undos = SharedUndo::at(t.path().join(format!("undo{i}")));
            undos.push(entry);
            let mut edited = jpeg();
            edited.extend_from_slice(b"more");
            std::fs::write(&picture, edited).unwrap();
            let turned = turn_all(std::slice::from_ref(&picture), true);
            assert!(turned.left.is_empty(), "{:?}", turned.left);
            undos.push_turned(turned.undos, &turned.replaced);
            assert_eq!(step(&undos, false), None, "{picture:?}");
            assert_eq!(undos.top(|_, u| as_landed(u)), Some(false), "{picture:?}");
        }
    }

    #[test]
    fn a_rename_made_while_the_rest_of_a_rotate_runs_undoes() {
        let t = tempfile::tempdir().unwrap();
        let [a, b] = ["a.jpg", "b.jpg"].map(|n| t.path().join(n));
        std::fs::write(&a, jpeg()).unwrap();
        let undos = SharedUndo::at(t.path().join("undo"));
        let turned = turn_all(std::slice::from_ref(&a), true);
        let renamed = rename(&a, &b);
        undos.push(renamed);
        undos.push_turned(turned.undos, &turned.replaced);
        assert!(
            step(&undos, false).is_some(),
            "the turn, its picture renamed"
        );
        assert_eq!(step(&undos, false), None, "the rename");
        assert_eq!(facing(&a), Some(Orient::CW));
    }

    #[test]
    fn each_turn_dates_the_picture_to_a_later_second() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("a.jpg");
        std::fs::write(&path, jpeg()).unwrap();
        let second = || std::fs::metadata(&path).unwrap().mtime();
        let mut last = second();
        for _ in 0..3 {
            let turned = turn_all(std::slice::from_ref(&path), true);
            assert!(turned.left.is_empty(), "{:?}", turned.left);
            assert!(second() > last, "{} after {last}", second());
            last = second();
        }
    }

    #[test]
    fn a_picture_written_while_it_turns_keeps_that_write_and_is_named() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("a.jpg");
        std::fs::write(&path, jpeg()).unwrap();
        crate::ops::AFTER_STAT.set(Some(|p| std::fs::write(p, "newer").unwrap()));
        let turned = turn_all(std::slice::from_ref(&path), true);
        crate::ops::AFTER_STAT.set(None);
        assert!(turned.undos.is_empty());
        assert!(matches!(turned.left[..], [(_, NotTurned::Changed)]));
        assert_eq!(std::fs::read(&path).unwrap(), b"newer");
        let kept = std::fs::read_dir(t.path()).unwrap().count();
        assert_eq!(kept, 1, "no half-written copy stays");
    }

    #[test]
    fn what_does_not_turn_keeps_its_bytes_and_is_named() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
        std::fs::write(at("a.jpg"), jpeg()).unwrap();
        std::fs::write(at("b.png"), &png).unwrap();
        std::fs::write(at("c.jpg"), jpeg()).unwrap();
        std::fs::set_permissions(at("c.jpg"), std::fs::Permissions::from_mode(0o444)).unwrap();
        std::os::unix::fs::symlink(at("a.jpg"), at("e.jpg")).unwrap();
        let paths = ["a.jpg", "b.png", "c.jpg", "d.jpg", "e.jpg"].map(at);
        let turned = turn_all(&paths, true);
        assert_eq!(turned.undos.len(), 1);
        assert_eq!(facing(&at("a.jpg")), Some(Orient::CW), "turned once");
        assert!(at("e.jpg").is_symlink());
        assert_eq!(std::fs::read(at("b.png")).unwrap(), png);
        assert_eq!(std::fs::read(at("c.jpg")).unwrap(), jpeg());
        let (_, text) = left_box(&turned.left).unwrap();
        assert_eq!(
            text,
            "3 pictures were not rotated:\n\n\
             b.png: Only a JPEG can be rotated here\n\
             c.jpg: The file is read-only\n\
             d.jpg: The file or folder no longer exists"
        );
        assert!(left_box(&[]).is_none());
        let many: Vec<_> = (0..66)
            .map(|n| (at(&format!("{n}.png")), NotTurned::Type))
            .collect();
        let (_, text) = left_box(&many).unwrap();
        assert!(text.ends_with("\nand 2 more items"), "{}", &*text);
    }
}
