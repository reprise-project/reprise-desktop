//! Rotate on picture files: a JPEG turns by its Exif orientation alone ([`orient::turned_jpeg`]), a
//! PNG is coded again when that loses nothing ([`pngturn::turned_png`]).

use crate::ops::{ByReason, Reason};
use crate::orient::{self, Orient, Stuck};
use crate::pngturn;
use crate::progress;
use crate::undo::{Changed, Dates, Fnv, Replaced, Since, Stamp, Undoable};
use reprisebus::mutex::lock;
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;
use std::collections::HashSet;
use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// The largest picture file read to turn it.
const MAX_FILE: u64 = 512 << 20;

/// 512 MB decoded, and the least a machine short of memory lowers that to ([`max_pixels`]).
const MAX_PIXELS: u64 = 128 << 20;
const MIN_PIXELS: u64 = 24 << 20;

/// Bytes read or written between two steps of the job.
const STEP: usize = 1 << 20;

/// The least a turned picture is dated after the one it replaces: other programs' caches compare
/// whole seconds, and FAT keeps every other one. A turn taken back gets its old date again, so this
/// program's caches compare more ([`crate::listing::Item::changed`]) and the shared one is told
/// ([`crate::thumbnails::forget`]).
const LATER: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub enum NotTurned {
    /// No JPEG or PNG.
    Type,
    Exif(Stuck),
    Png(pngturn::Stuck),
    /// Over [`max_pixels`].
    TooLarge,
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
            NotTurned::Png(pngturn::Stuck::Loses(lost)) => {
                let whys = lost.keys().map(|lost| tr!("not-turned-loses", lost = lost));
                let whys = whys.reduce(|why, more| tr!("not-turned-also", why = why, more = more));
                return f.write_str(&whys.unwrap_or_default());
            }
            NotTurned::Png(pngturn::Stuck::Coding(e)) => return f.write_str(e),
            NotTurned::Png(pngturn::Stuck::NotWhole) => "png-changes",
            NotTurned::Png(pngturn::Stuck::Never | pngturn::Stuck::Unreadable) => "png",
            NotTurned::TooLarge => "too-large",
            NotTurned::ReadOnly => "read-only",
            NotTurned::Changed => "changed",
            NotTurned::Io(e) => return f.write_str(&reprisekit::ioerr::why(e)),
        };
        f.write_str(&tr!("not-turned-why", why = why))
    }
}

pub fn turns(mime: &str) -> bool {
    matches!(mime, "image/jpeg" | "image/png")
}

/// The files a Rotate turned, for [`crate::undo::SharedUndo::push_turned`], and those it left
/// alone.
#[derive(Debug, Default)]
pub struct Turned {
    pub undos: Vec<Undoable>,
    pub replaced: Vec<Replaced>,
    pub left: Vec<(PathBuf, NotTurned)>,
}

/// Real paths, so two names of a file turn it once.
pub type Seen = Arc<Mutex<HashSet<PathBuf>>>;

/// A quarter turn, clockwise when `cw`; a link turns its target. None when `seen` holds the file.
pub(crate) fn turn_once(
    path: &Path,
    cw: bool,
    seen: &Seen,
) -> Result<Option<(Undoable, Replaced)>, NotTurned> {
    let real = std::fs::canonicalize(path)?;
    // Older undo entries know the file by the name the folder shows.
    let at = match path.is_symlink() {
        true => real.clone(),
        false => path.to_path_buf(),
    };
    let fresh = lock(seen).insert(real);
    let done = fresh.then(|| turn(&at, cw, None)).transpose()?;
    if done.is_some() && at != path {
        crate::thumbnails::forget(path);
    }
    Ok(done)
}

impl Turned {
    /// `done` is [`turn_once`]'s answer.
    pub fn turned(&mut self, done: Option<(Undoable, Replaced)>) {
        let (undo, replaced) = done.unzip();
        self.undos.extend(undo);
        self.replaced.extend(replaced);
    }
}

/// Reverses a turn that left the fingerprint `left` and returns what reverses it again. Refuses a
/// file changed since. The picture gets its old date back, unless something dated it since.
pub(crate) fn turn_back(
    path: &Path,
    cw: bool,
    left: u64,
    dates: Dates,
) -> io::Result<(Undoable, Replaced)> {
    turn(path, !cw, Some((left, dates))).map_err(|why| match why {
        NotTurned::Io(e) => e,
        NotTurned::Changed => Changed::error(path, Since::Turned, false),
        why => io::Error::other(why.to_string()),
    })
}

/// With `back`, the fingerprint and dates of the turn taken back, only while the bytes match it.
fn turn(
    path: &Path,
    cw: bool,
    back: Option<(u64, Dates)>,
) -> Result<(Undoable, Replaced), NotTurned> {
    let read = std::fs::metadata(path)?;
    let bytes = read_in_steps(path)?;
    if back.is_some_and(|(left, _)| left != fingerprint(&bytes)) {
        return Err(Changed::error(path, Since::Turned, false).into());
    }
    // Before a large PNG is decoded and packed again.
    if crate::ops::is_read_only(path) {
        return Err(NotTurned::ReadOnly);
    }
    let by = if cw { Orient::CW } else { Orient::CCW };
    let turned = if orient::is_jpeg(&bytes) {
        orient::turned_jpeg(&bytes, by).map_err(NotTurned::Exif)?
    } else if pngturn::is_png(&bytes) {
        turned_png(&bytes, by, max_pixels(crate::sysinfo::mem_total()))?
    } else {
        return Err(NotTurned::Type);
    };
    // By the second: a network drive may keep less of a date than it first tells.
    let date = back.filter(|(_, dates)| dates.left.0 == read.mtime());
    let replaced = write_over(path, &read, &turned, date.map(|(_, dates)| dates.was))?;
    crate::thumbnails::forget(path);
    let undo = Undoable::Turned {
        path: path.to_path_buf(),
        cw,
        dev: replaced.left.id.file.0,
        left: fingerprint(&turned),
        dates: Dates { was: replaced.read.mtime, left: replaced.left.mtime },
    };
    Ok((undo, replaced))
}

/// At 4 bytes a pixel an eighth of the machine's memory, as Image Viewer opens, within bounds.
fn max_pixels(mem_total: Option<u64>) -> u64 {
    mem_total.map_or(MAX_PIXELS, |m| (m / 8 / 4).clamp(MIN_PIXELS, MAX_PIXELS))
}

/// Refuses a PNG over `most` pixels before decoding it.
fn turned_png(bytes: &[u8], by: Orient, most: u64) -> Result<Vec<u8>, NotTurned> {
    if crate::imagesize::dimensions(bytes).is_some_and(|(w, h)| u64::from(w) * u64::from(h) > most)
    {
        return Err(NotTurned::TooLarge);
    }
    let encode: pngturn::Encoder = |px, w, h, how, profile| {
        crate::stillfile::encode_in(px, w, h, how, profile).map_err(|e| e.to_string())
    };
    // Coding a large picture takes longer than a file may stand still.
    progress::flushing(|| pngturn::turned_png(bytes, by, encode)).map_err(NotTurned::Png)
}

/// Waits while its job is paused; Interrupted once that is cancelled.
fn read_in_steps(path: &Path) -> io::Result<Vec<u8>> {
    let f = crate::ops::open_regular(path)?;
    let too_large = || Err(io::ErrorKind::FileTooLarge.into());
    let len = f.metadata()?.len();
    if len > MAX_FILE {
        return too_large();
    }
    // One byte more tells a file that grew since.
    let mut f = f.take(MAX_FILE + 1);
    let mut bytes = Vec::with_capacity(len as usize);
    loop {
        hold()?;
        if (&mut f).take(STEP as u64).read_to_end(&mut bytes)? == 0 {
            break;
        }
    }
    match bytes.len() as u64 > MAX_FILE {
        true => too_large(),
        false => Ok(bytes),
    }
}

fn hold() -> io::Result<()> {
    progress::current().map_or(Ok(()), |job| job.hold())
}

/// Seconds and nanoseconds since 1970; `secs` is negative before it.
fn time((secs, nanos): (i64, i64)) -> Option<SystemTime> {
    let whole = Duration::from_secs(secs.unsigned_abs());
    let second = match secs < 0 {
        true => SystemTime::UNIX_EPOCH.checked_sub(whole),
        false => SystemTime::UNIX_EPOCH.checked_add(whole),
    };
    second?.checked_add(Duration::from_nanos(nanos.unsigned_abs()))
}

/// Writes only while the file is still the one `read` describes and the job is not cancelled.
/// Without `date` it is dated [`LATER`] than the picture at least.
fn write_over(
    path: &Path,
    read: &Metadata,
    turned: &[u8],
    date: Option<(i64, i64)>,
) -> Result<Replaced, NotTurned> {
    hold()?;
    if crate::ops::listed_other(path, read).is_some() {
        return Err(NotTurned::Changed);
    }
    let was = Stamp::of(read);
    let mut left = was;
    let fill = |mut f: &File| {
        // No pause from here on: a file written in place is half written.
        for part in turned.chunks(STEP) {
            f.write_all(part)?;
            progress::step();
        }
        let least = read.modified()?.checked_add(LATER);
        let least = least.filter(|least| SystemTime::now() < *least);
        if let Some(date) = date.and_then(time).or(least)
            && let Err(e) = f.set_modified(date)
        {
            log::debug!("date {}: {e}", path.display());
        }
        left = Stamp::of(&f.metadata()?);
        crate::ops::sync_written(f)?;
        // A job past its deadline is cancelled and told as not responding, so a call that returns
        // later must replace nothing. Written in place, the file at `path` is `f` itself.
        let gone = progress::current().is_some_and(|job| job.cancelled());
        match gone && left.id != was.id {
            true => Err(io::ErrorKind::Interrupted.into()),
            false => Ok(()),
        }
    };
    // A slow drive may hold a write, sync or rename past the deadline of a file. The picture was
    // read outside of this, so a read that hangs still ends the job.
    match progress::flushing(|| crate::ops::write_document_with(path, Some(read), fill)) {
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Err(NotTurned::Changed),
        written => Ok(written.map(|()| Replaced { path: path.to_path_buf(), read: was, left })?),
    }
}

fn fingerprint(bytes: &[u8]) -> u64 {
    let mut h = Fnv::default();
    h.write(bytes);
    h.0
}

/// Title and text; None with no file.
pub fn left_box(left: &[(PathBuf, NotTurned)]) -> Option<(String, Message)> {
    let whys: Vec<String> = left.iter().map(|(_, why)| why.to_string()).collect();
    let shared = whys.len() > 1 && whys.iter().all(|why| *why == whys[0]);
    let mut items = ByReason::default();
    for ((p, _), why) in left.iter().zip(whys) {
        let name = crate::bincap::label(p);
        let line = format!("{name}: {why}");
        let reason = match shared {
            true => Reason::RotateAll(why),
            false => Reason::Rotate(why),
        };
        items.add(reason, name, || line);
    }
    (!left.is_empty()).then(|| {
        let text = match shared {
            true => items.message(),
            false => (items.message())
                .within(|items| tr!("not-turned", count = left.len(), items = items)),
        };
        (tr!("not-turned-title"), text)
    })
}

/// As a Rotate job does.
#[cfg(test)]
fn turn_all(paths: &[PathBuf], cw: bool) -> Turned {
    let (mut out, seen) = (Turned::default(), Seen::default());
    for path in paths {
        match turn_once(path, cw, &seen) {
            Ok(done) => out.turned(done),
            Err(why) => out.left.push((path.clone(), why)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::undo::{About, Label, SharedUndo, landed};
    use reprisebus::testsession::TestDir as _;

    fn jpeg() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbImage::from_fn(5, 3, |x, y| image::Rgb([x as u8 * 60, y as u8 * 120, 90]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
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
        paths.iter().for_each(|p| std::fs::write(p, jpeg()).unwrap());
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
        let (id, label) = undos.heads().1.unwrap();
        assert_eq!(label, Label::Rotate);
        let (redo, running) = undos.take_redo(id).unwrap().unwrap();
        let (done, error, reversed) = redo.reverse(None, false);
        assert_eq!((done, error.map(|e| e.to_string())), (2, None));
        undos.put_back(redo, running, done, None, reversed);
        assert!(both(Orient::CW));
        assert_eq!(undos.label(), Some(Label::Rotate));
    }

    #[test]
    fn an_undo_leaves_a_picture_changed_since_as_it_is() {
        let t = tempfile::tempdir().unwrap();
        let path = t.file("a.jpg", jpeg());
        let turned = turn_all(std::slice::from_ref(&path), false);
        std::fs::write(&path, jpeg()).unwrap();
        let mut out = crate::undo::Reversed::default();
        let e = turned.undos[0].reverse(None, &[], false, Since::Copied, &mut out);
        assert_eq!(e.unwrap_err().to_string(), "'a.jpg' has changed since it was rotated");
        assert_eq!(std::fs::read(&path).unwrap(), jpeg());
    }

    #[test]
    fn an_undo_past_a_picture_that_is_gone_turns_the_others_back() {
        let t = tempfile::tempdir().unwrap();
        let [a, b, c] = ["a.jpg", "b.jpg", "c.jpg"].map(|n| t.path().join(n));
        let paths = [a.clone(), b.clone(), c.clone()];
        paths.iter().for_each(|p| std::fs::write(p, jpeg()).unwrap());
        let undos = SharedUndo::at(t.path().join("undo"));
        let turned = turn_all(&paths, true);
        undos.push_turned(turned.undos, &turned.replaced);
        std::fs::remove_file(&b).unwrap();
        let mut left = 0;
        while let Some((undo, running)) = undos.take() {
            let (done, error, reversed) = undo.reverse(None, false);
            left += reversed.passed.len();
            undos.put_back(undo, running, done, error.as_ref(), reversed);
        }
        assert_eq!(left, 1, "b.jpg is named");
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
            true => undos.take_redo(undos.heads().1.unwrap().0).unwrap().unwrap(),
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
            id: crate::undo::item_id(to),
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
        assert_ne!(ids.read.id, ids.left.id, "the turn puts a new file at the name");
        assert_eq!(crate::undo::item_id(&b), Some(ids.left.id));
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
        let into = t.folder("into");
        let undos = SharedUndo::at(t.path().join("undo"));
        let names = ["a.jpg", "b.jpg", "c.jpg"];
        let moves = names.map(|n| {
            let (from, to) = (t.path().join(n), into.join(n));
            std::fs::write(&from, jpeg()).unwrap();
            std::fs::rename(&from, &to).unwrap();
            let id = crate::undo::item_id(&to);
            Undoable::Move { from, to, listed: false, id, left: None, link: None }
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
        // Kept, so the foreign file cannot get its inode.
        std::fs::rename(&b, &kept).unwrap();
        std::fs::write(&b, jpeg()).unwrap();
        let turned = turn_all(std::slice::from_ref(&b), true);
        undos.push_turned(turned.undos, &turned.replaced);
        assert_eq!(step(&undos, false), None, "the turn");
        assert!(step(&undos, false).is_some(), "the rename");
        assert!(b.exists() && !a.exists());
    }

    #[test]
    fn a_foreign_file_turned_onto_a_reused_inode_is_refused_by_the_older_rename() {
        // The renamed file is gone from the name, so its inode is free to come back.
        let t = tempfile::tempdir().unwrap();
        let [a, b] = ["a.jpg", "b.jpg"].map(|n| t.path().join(n));
        std::fs::write(&b, jpeg()).unwrap();
        let undos = SharedUndo::at(t.path().join("undo"));
        let turned = turn_all(std::slice::from_ref(&b), true);
        undos.push(Undoable::Rename {
            from: a.clone(),
            to: b.clone(),
            id: Some(turned.replaced[0].left.id.file.into()),
        });
        undos.push_turned(turned.undos, &turned.replaced);
        assert_eq!(step(&undos, false), None, "the turn");
        assert!(step(&undos, false).is_some(), "the rename");
        assert!(b.exists() && !a.exists());
    }

    /// Each way an item lands with a fingerprint.
    fn landings(t: &Path) -> [(PathBuf, Undoable); 4] {
        let [copy, folder, zip, back] = ["a.jpg", "copy", "zip", "b.jpg"].map(|n| t.join(n));
        let mut pictures = vec![copy.clone(), back.clone()];
        for d in [&folder, &zip] {
            std::fs::create_dir_all(d.join("sub")).unwrap();
            d.file("notes.txt", "notes");
            pictures.push(d.join("sub/c.jpg"));
        }
        for p in &pictures {
            std::fs::write(p, jpeg()).unwrap();
        }
        [
            (copy.clone(), Undoable::Landed(copy.clone(), landed(&copy), Label::Copy)),
            (
                folder.join("sub/c.jpg"),
                Undoable::Landed(folder.clone(), landed(&folder), Label::Copy),
            ),
            (zip.join("sub/c.jpg"), Undoable::Landed(zip.clone(), landed(&zip), Label::Extract)),
            (
                back.clone(),
                Undoable::Batch(
                    About::default(),
                    vec![Undoable::Landed(back.clone(), landed(&back), Label::Restore)],
                ),
            ),
        ]
    }

    fn as_landed(u: &Undoable) -> bool {
        match u {
            Undoable::Landed(p, l, _) => landed(p) == *l,
            Undoable::Batch(_, items) => items.iter().all(as_landed),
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
        a.file("c.jpg", jpeg());
        let undos = SharedUndo::at(t.path().join("undo"));
        undos.push(Undoable::Landed(a.clone(), landed(&a), Label::Copy));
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
        a.file("notes.txt", "notes");
        let undos = SharedUndo::at(t.path().join("undo"));
        undos.push(Undoable::Landed(a.clone(), landed(&a), Label::Copy));
        std::fs::write(&picture, jpeg()).unwrap();
        undos.push(Undoable::Landed(picture.clone(), landed(&picture), Label::Copy));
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
        assert!(step(&undos, false).is_some(), "the turn, its picture renamed");
        assert_eq!(step(&undos, false), None, "the rename");
        assert_eq!(facing(&a), Some(Orient::CW));
    }

    fn dated(path: &Path) -> (i64, i64) {
        let m = std::fs::metadata(path).unwrap();
        (m.mtime(), m.mtime_nsec())
    }

    #[test]
    fn undo_and_redo_of_a_turn_give_the_picture_the_date_it_had() {
        for old in [(1_068_854_400, 123_456_789), (-86_400, 5)] {
            let t = tempfile::tempdir().unwrap();
            let path = t.file("a.jpg", jpeg());
            let f = File::options().write(true).open(&path).unwrap();
            f.set_modified(time(old).unwrap()).unwrap();
            let undos = SharedUndo::at(t.path().join("undo"));
            let mut dates = vec![dated(&path)];
            assert_eq!(dates, [old]);
            for _ in 0..2 {
                let turned = turn_all(std::slice::from_ref(&path), true);
                undos.push_turned(turned.undos, &turned.replaced);
                dates.push(dated(&path));
            }
            assert!(dates[1].0 > old.0 && dates[2].0 > dates[1].0, "{dates:?}");
            for (redo, turns) in
                [(false, 1), (false, 0), (true, 1), (true, 2), (false, 1), (false, 0)]
            {
                assert_eq!(step(&undos, redo), None);
                assert_eq!(dated(&path), dates[turns], "{turns} turns, redo: {redo}");
                assert_eq!(facing(&path), Some(Orient::turns(turns as u8)));
            }
        }
    }

    #[test]
    fn undo_of_a_turn_leaves_a_date_given_since() {
        let t = tempfile::tempdir().unwrap();
        let path = t.file("a.jpg", jpeg());
        let undos = SharedUndo::at(t.path().join("undo"));
        let turned = turn_all(std::slice::from_ref(&path), true);
        undos.push_turned(turned.undos, &turned.replaced);
        let since = (dated(&path).0 + 3600, 0);
        let f = File::options().write(true).open(&path).unwrap();
        f.set_modified(time(since).unwrap()).unwrap();
        assert_eq!(step(&undos, false), None);
        assert_eq!(facing(&path), Some(Orient::UPRIGHT));
        assert!(dated(&path).0 > since.0, "dated anew, not back");
    }

    #[test]
    fn a_picture_written_while_it_turns_keeps_that_write_and_is_named() {
        // A share tells of a save on another computer once it is asked.
        for shared in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let path = t.file("a.jpg", jpeg());
            let save = |p: &Path| std::fs::write(p, "newer").unwrap();
            let at = path.clone();
            let other = shared
                .then(|| crate::testfs::dead::during("ask", &path, move || save(&at)))
                .or_else(|| {
                    crate::ops::AFTER_STAT.set(Some(save));
                    None
                });
            let turned = turn_all(std::slice::from_ref(&path), true);
            crate::ops::AFTER_STAT.set(None);
            other.into_iter().for_each(|o| o.join().expect("the server is asked"));
            assert!(turned.undos.is_empty());
            assert!(matches!(turned.left[..], [(_, NotTurned::Changed)]));
            assert_eq!(std::fs::read(&path).unwrap(), b"newer");
            let kept = std::fs::read_dir(t.path()).unwrap().count();
            assert_eq!(kept, 1, "no half-written copy stays");
        }
    }

    #[test]
    fn a_png_turns_in_its_pixels_and_back_and_one_that_would_lose_something_stays() {
        let t = tempfile::tempdir().unwrap();
        let [a, text] = ["a.png", "text.png"].map(|n| t.path().join(n));
        let img = image::RgbaImage::from_fn(3, 2, |x, y| {
            image::Rgba([x as u8 * 60, y as u8 * 120, 90, 200 + x as u8])
        });
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let png = png.into_inner();
        std::fs::write(&a, &png).unwrap();
        let note = pngturn::chunk(*b"tEXt", b"Comment\0hello").unwrap();
        let moves = pngturn::chunk(*b"acTL", &[0; 8]).unwrap();
        let noted = pngturn::with_chunks(&png, &[note, moves]).unwrap();
        std::fs::write(&text, &noted).unwrap();
        let undos = SharedUndo::at(t.path().join("undo"));
        let turned = turn_all(&[a.clone(), text.clone()], true);
        undos.push_turned(turned.undos, &turned.replaced);
        let pixels = || image::open(&a).unwrap().into_rgba8();
        assert_eq!(pixels(), image::imageops::rotate90(&img));
        assert_eq!(step(&undos, false), None);
        assert_eq!(pixels(), img);
        assert_eq!(std::fs::read(&text).unwrap(), noted);
        let (_, said) = left_box(&turned.left).unwrap();
        assert_eq!(
            said,
            "1 picture was not rotated:\n\ntext.png: Rotating would lose details of this PNG such \
             as text. Rotating would keep only one frame of this PNG"
        );
    }

    #[test]
    fn a_png_turns_with_its_rgb_profile_and_stays_when_its_profile_is_grey() {
        use crate::stillfile::{Pixels, PngLevel, Still, encode_in};
        use image::ImageDecoder as _;
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("a.png");
        let write = |icc: &[u8]| {
            let how = Still::Png(PngLevel::Fast);
            let png = encode_in(Pixels::Rgb(&[9; 18]), 3, 2, &how, Some(icc)).unwrap();
            std::fs::write(&path, png.bytes).unwrap();
        };
        let rgb = crate::icc::test_profile(b"RGB ", 700);
        write(&rgb);
        assert!(turn_all(std::slice::from_ref(&path), true).left.is_empty());
        let file = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
        let mut turned = image::codecs::png::PngDecoder::new(file).unwrap();
        assert_eq!(turned.dimensions(), (2, 3));
        assert_eq!(turned.icc_profile().unwrap(), Some(rgb));
        write(&crate::icc::test_profile(b"GRAY", 700));
        assert_eq!(turn_all(std::slice::from_ref(&path), true).left.len(), 1);
    }

    #[test]
    fn a_png_that_states_more_pixels_than_the_memory_takes_is_named() {
        let gib = 1u64 << 30;
        assert_eq!(max_pixels(None), MAX_PIXELS);
        assert_eq!(max_pixels(Some(16 * gib)), MAX_PIXELS);
        assert_eq!(max_pixels(Some(2 * gib)), 64 << 20);
        assert_eq!(max_pixels(Some(gib / 2)), MIN_PIXELS);
        let head = |side: u32| [side.to_be_bytes(), side.to_be_bytes()].concat();
        // 100 million pixels.
        let ihdr = [&head(10_000)[..], &[8, 6, 0, 0, 0]].concat();
        let png = [
            &b"\x89PNG\r\n\x1a\n"[..],
            &pngturn::chunk(*b"IHDR", &ihdr).unwrap(),
            &pngturn::chunk(*b"IEND", b"").unwrap(),
        ]
        .concat();
        let turned = |mem| turned_png(&png, Orient::CW, max_pixels(Some(mem)));
        assert!(matches!(turned(2 * gib), Err(NotTurned::TooLarge)));
        assert!(matches!(turned(4 * gib), Err(NotTurned::Png(_))));
        let left = [("a.png".into(), turned(2 * gib).unwrap_err())];
        let (_, said) = left_box(&left).unwrap();
        assert_eq!(
            said,
            "1 picture was not rotated:\n\na.png: The picture is too large to rotate here"
        );
    }

    #[test]
    fn a_rotate_cancelled_while_it_writes_leaves_the_picture_and_no_copy() {
        let t = tempfile::tempdir().unwrap();
        let path = t.file("a.jpg", jpeg());
        crate::ops::AFTER_STAT.set(Some(|_| progress::current().unwrap().cancel()));
        let turned =
            progress::metered(&Default::default(), || turn_all(std::slice::from_ref(&path), true));
        crate::ops::AFTER_STAT.set(None);
        assert!(turned.undos.is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), jpeg());
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_hard_linked_picture_cancelled_while_it_writes_is_written_to_the_end() {
        let t = tempfile::tempdir().unwrap();
        let [a, b] = ["a.jpg", "b.jpg"].map(|n| t.path().join(n));
        std::fs::write(&a, jpeg()).unwrap();
        std::fs::hard_link(&a, &b).unwrap();
        crate::ops::AFTER_STAT.set(Some(|_| progress::current().unwrap().cancel()));
        let turned =
            progress::metered(&Default::default(), || turn_all(std::slice::from_ref(&a), true));
        crate::ops::AFTER_STAT.set(None);
        assert_eq!(turned.undos.len(), 1);
        assert_eq!((facing(&a), facing(&b)), (Some(Orient::CW), Some(Orient::CW)));
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_hard_linked_picture_saved_while_its_rotate_is_paused_keeps_that_save() {
        let t = tempfile::tempdir().unwrap();
        let [a, b] = ["a.jpg", "b.jpg"].map(|n| t.path().join(n));
        std::fs::write(&a, jpeg()).unwrap();
        std::fs::hard_link(&a, &b).unwrap();
        let read = std::fs::metadata(&a).unwrap();
        let meter = Arc::new(progress::Meter::default());
        meter.set_paused(true);
        let wrote = std::thread::scope(|s| {
            let job =
                s.spawn(|| progress::metered(&meter, || write_over(&a, &read, b"turned", None)));
            reprisebus::testbus::until("the write holds while its job is paused", || {
                assert!(!job.is_finished());
                meter.parked()
            });
            std::fs::write(&b, "newer").unwrap();
            meter.set_paused(false);
            job.join().unwrap()
        });
        assert!(matches!(wrote, Err(NotTurned::Changed)), "{wrote:?}");
        assert_eq!(std::fs::read(&a).unwrap(), b"newer");
    }

    #[test]
    fn a_picture_that_another_computer_put_behind_one_open_here_stays() {
        let t = tempfile::tempdir().unwrap();
        let path = t.file("a.jpg", jpeg());
        crate::flock::tests::on_share(t.path(), crate::flock::tests::Share::Numbered);
        let _viewer = File::open(&path).unwrap();
        let read = std::fs::metadata(&path).unwrap();
        std::fs::rename(t.file("theirs", "newer"), &path).unwrap();
        let wrote = write_over(&path, &read, b"turned", None);
        assert!(matches!(wrote, Err(NotTurned::Changed)), "{wrote:?}");
        assert_eq!(std::fs::read(&path).unwrap(), b"newer");
    }

    #[test]
    fn a_picture_is_written_under_the_longer_deadline_of_a_flush() {
        let t = tempfile::tempdir().unwrap();
        let [a, b, linked] = ["a.jpg", "b.jpg", "linked.jpg"].map(|n| t.path().join(n));
        std::fs::write(&a, jpeg()).unwrap();
        std::fs::write(&b, jpeg()).unwrap();
        std::fs::hard_link(&b, &linked).unwrap();
        let rest = || progress::current().unwrap().stirring().1;
        crate::ops::AFTER_STAT.set(Some(|p| {
            let rest = progress::current().unwrap().stirring().1;
            assert_eq!(rest, progress::Rest::Flushing);
            std::fs::write(p.with_extension("seen"), "").unwrap();
        }));
        progress::metered(&Default::default(), || {
            assert_eq!(turn_all(&[a, b], true).undos.len(), 2);
            assert_eq!(rest(), progress::Rest::No);
        });
        crate::ops::AFTER_STAT.set(None);
        for seen in ["a.seen", "b.seen"] {
            assert!(t.path().join(seen).exists(), "{seen}");
        }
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
        std::fs::write(at("c.png"), &png).unwrap();
        for n in ["c.jpg", "c.png"] {
            std::fs::set_permissions(at(n), std::fs::Permissions::from_mode(0o444)).unwrap();
        }
        std::os::unix::fs::symlink(at("a.jpg"), at("e.jpg")).unwrap();
        std::fs::write(at("empty.jpg"), "").unwrap();
        let paths = ["a.jpg", "b.png", "c.jpg", "c.png", "d.jpg", "e.jpg", "empty.jpg"].map(at);
        let turned = turn_all(&paths, true);
        assert_eq!(turned.undos.len(), 1);
        assert_eq!(facing(&at("a.jpg")), Some(Orient::CW), "turned once");
        assert!(at("e.jpg").is_symlink());
        assert_eq!(std::fs::read(at("b.png")).unwrap(), png);
        assert_eq!(std::fs::read(at("c.jpg")).unwrap(), jpeg());
        let (_, text) = left_box(&turned.left).unwrap();
        assert_eq!(
            text,
            "5 pictures were not rotated:\n\n\
             2 pictures: The file is read-only\nc.jpg\nc.png\n\n\
             b.png: This PNG cannot be read\n\
             d.jpg: The file or folder no longer exists\n\
             empty.jpg: The file holds no JPEG or PNG picture"
        );
        assert!(left_box(&[]).is_none());
        let many: Vec<_> = (0..66).map(|n| (at(&format!("{n}.png")), NotTurned::Type)).collect();
        let (_, text) = left_box(&many).unwrap();
        assert!(
            text.starts_with(
                "66 pictures were not rotated: The file holds no JPEG or PNG picture\n0.png\n"
            ),
            "{}",
            &*text
        );
        assert!(text.ends_with("\nand 2 more items"), "{}", &*text);
    }
}
