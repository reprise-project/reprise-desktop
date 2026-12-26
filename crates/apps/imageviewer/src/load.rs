//! Work off the UI thread: decodes, scaled copies, folder listings and deletes on one worker,
//! and the timer slideshows and moving pictures step on.

use crate::save::{Over, Rewrite, Why, fingerprint};
use repriseapp::Poster;
use repriseapp::decode::{
    Budget, Decoders, Stop, Unread, animated, dpi, frames, profile, profile_lost, read_capped_from,
};
use reprisebus::mutex::lock;
use reprisefs::icc::Embedded;
use reprisefs::owners::Others;
use reprisefs::phototext::PhotoText;
use reprisefs::progress::Meter;
use reprisekit::ioerr::why;
use reprisekit::raster::Canvas;
use reprisekit::tr;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// A decoded picture: its frames (one for a still), the file's size in bytes and the
/// resolution it states.
pub struct Picture {
    /// The file it was read from.
    pub path: PathBuf,
    pub frames: Vec<(Arc<Canvas>, u32)>,
    pub bytes: u64,
    pub dpi: Option<u32>,
    /// What a turn does to the file.
    pub rewrite: crate::save::Rewrite,
    /// Whether a turn on screen only may be written over the file.
    pub over: Over,
    /// What a copy does with the file's Exif.
    pub exif: crate::save::ExifFate,
    /// What the file says about the picture in words, which a copy carries.
    pub text: Arc<PhotoText>,
    /// The color profile the frames are in, which a copy carries.
    pub profile: Embedded,
    /// The file states a color profile no copy carries.
    pub profile_lost: bool,
    /// The file's bytes when they were read ([`crate::save::fingerprint`]).
    pub fingerprint: u64,
    pub stamp: Option<Stamp>,
    /// The Title typed in the file's Properties ([`reprisefs::meta::TITLE`]).
    pub title: Option<String>,
    /// The file holds more than one frame, also when only the first is shown.
    pub animated_file: bool,
}

/// A file's device, inode, size and time of change, which tell a later write.
pub type Stamp = (u64, u64, u64, i64, i64);

/// The seconds and nanoseconds of change that a drive tells for every file.
#[cfg(test)]
pub(crate) type Told = fn() -> (i64, i64);

#[cfg(test)]
thread_local! {
    pub(crate) static CTIME: std::cell::Cell<Option<Told>> = const { std::cell::Cell::new(None) };
}

fn stamp(m: &std::fs::Metadata) -> Stamp {
    use std::os::unix::fs::MetadataExt as _;
    let (secs, nanos) = (m.ctime(), m.ctime_nsec());
    #[cfg(test)]
    let (secs, nanos) = CTIME.get().map_or((secs, nanos), |told| told());
    (m.dev(), m.ino(), m.size(), secs, nanos)
}

/// The file behind what the box shows, as it was when it was read. A file that opened to no picture
/// has no fingerprint, and one that was not there no stamp either.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub stamp: Option<Stamp>,
    pub fingerprint: Option<u64>,
}

/// Why a file shows no picture, and the file.
pub struct Unopened {
    pub why: String,
    pub stamp: Option<Stamp>,
}

impl Picture {
    pub fn source(&self) -> Source {
        Source { stamp: self.stamp, fingerprint: Some(self.fingerprint) }
    }

    pub fn size(&self) -> (u32, u32) {
        self.frames.first().map_or((0, 0), |(c, _)| (c.width, c.height))
    }

    pub fn animated(&self) -> bool {
        self.frames.len() > 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderKey {
    pub generation: u64,
    pub turns: u8,
    pub size: (i32, i32),
}

pub enum Job {
    Open {
        generation: u64,
        path: PathBuf,
    },
    /// Copy the picture `entry` out of `zip`, then open the copy.
    OpenEntry {
        generation: u64,
        zip: PathBuf,
        entry: reprisefs::archive::Entry,
    },
    /// Read the picture shown again if its file is no longer as `was`.
    Reread {
        generation: u64,
        path: PathBuf,
        was: Option<Stamp>,
    },
    List(PathBuf, crate::folder::Order),
    ListArchive {
        zip: PathBuf,
        inner_dir: PathBuf,
    },
    Render {
        key: RenderKey,
        picture: Arc<Canvas>,
    },
    Fate {
        path: PathBuf,
        erase: bool,
        /// What the box showed when Delete was pressed.
        seen: Source,
    },
    Delete {
        path: PathBuf,
        erase: bool,
        /// [`Msg::Fate`]'s.
        seen: Source,
    },
}

pub enum Msg {
    Opened {
        generation: u64,
        picture: Result<Picture, Unopened>,
        copied: Option<crate::walk::Copied>,
    },
    /// The file is a picture again or another one.
    Reread {
        generation: u64,
        picture: Picture,
    },
    /// The file is as it was, or gone, or the folder could not be listed.
    Unchanged,
    /// The file is another one that does not read as a picture.
    Unread {
        generation: u64,
        file: Unopened,
    },
    Listed {
        dir: PathBuf,
        order: crate::folder::Order,
        /// In name order, to step through until the listing in `order` has read each picture.
        early: bool,
        pictures: Vec<PathBuf>,
    },
    ListedArchive {
        zip: PathBuf,
        inner_dir: PathBuf,
        pictures: Vec<reprisefs::archive::Entry>,
    },
    Rendered {
        key: RenderKey,
        canvas: Canvas,
    },
    /// Whether Delete erases and asks, as the Recycle Bin settings, the drive and whose file it is
    /// have it.
    Fate {
        path: PathBuf,
        mode: reprisefs::bincap::DeleteMode,
        others: Others,
        /// The job's, stamped as the file is now.
        seen: Source,
    },
    /// Nothing was deleted, as the file is no longer the one the box showed.
    Another(PathBuf),
    Deleted {
        path: PathBuf,
        result: Result<(), String>,
    },
    /// A deadline given to [`Timer::set`] passed.
    Due,
}

/// The viewer's count of opens, which its worker reads too, and what the worker's last copy out of
/// an archive goes by.
#[derive(Clone, Default)]
pub struct Generation(Arc<AtomicU64>, Arc<Mutex<Arc<Meter>>>);

impl Generation {
    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }

    pub fn next(&self) {
        self.0.fetch_add(1, Ordering::Release);
        lock(&self.1).cancel();
    }

    /// For a copy out of an archive: cancelled once [`Generation::passed`] turns true.
    fn copying(&self, generation: u64) -> Arc<Meter> {
        let mut copying = lock(&self.1);
        *copying = Default::default();
        if self.get() != generation {
            copying.cancel();
        }
        copying.clone()
    }

    /// True once the viewer waits for another picture than the one opened at `generation`.
    pub fn passed(&self, generation: u64) -> Stop {
        let newest = self.clone();
        Arc::new(move || newest.get() != generation)
    }
}

pub fn cannot_open() -> String {
    tr!("cannot-open")
}

pub fn not_found() -> String {
    reprisekit::kit_tr!("file-not-found")
}

pub fn too_large() -> String {
    tr!("too-large")
}

/// The error itself goes to the log.
fn read_error(path: &std::path::Path, e: std::io::Error) -> String {
    log::warn!("open {}: {e}", path.display());
    match e.kind() {
        std::io::ErrorKind::NotFound => not_found(),
        std::io::ErrorKind::FileTooLarge => too_large(),
        _ => tr!("unread", why = reprisekit::ioerr::why(&e).trim_end_matches('.')),
    }
}

fn open_stamped(path: &std::path::Path) -> (std::io::Result<std::fs::File>, Option<Stamp>) {
    let (file, stat) = reprisefs::ops::open_regular_stat(path);
    (file, stat.as_ref().map(stamp))
}

fn open(path: &std::path::Path, stop: Stop) -> Result<Picture, Unopened> {
    let (file, stamp) = open_stamped(path);
    read(path, file, stamp, stop).map_err(|why| Unopened { why, stamp })
}

fn read(
    path: &std::path::Path,
    file: std::io::Result<std::fs::File>,
    stamp: Option<Stamp>,
    stop: Stop,
) -> Result<Picture, String> {
    let budget = Budget::viewer();
    let bytes =
        file.and_then(|f| read_capped_from(f, budget.file)).map_err(|e| read_error(path, e))?;
    let mut p = picture(&bytes, budget, stop)?;
    p.path = path.to_path_buf();
    p.stamp = stamp;
    p.title = reprisefs::meta::get(path, reprisefs::meta::TITLE)
        .ok()
        .flatten()
        .and_then(|t| reprisefs::meta::title_line(&t));
    if reprisefs::ops::is_read_only(path) {
        if p.rewrite == Rewrite::Exif {
            p.rewrite = Rewrite::ScreenOnly(Why::ReadOnly);
        }
        p.over = Over::Never;
    }
    Ok(p)
}

pub(crate) fn picture(bytes: &[u8], budget: Budget, stop: Stop) -> Result<Picture, String> {
    let len = bytes.len() as u64;
    let over = Over::of(bytes);
    if let Some(f) = frames(bytes, budget) {
        let frames: Vec<_> = f.into_iter().map(|f| (Arc::new(f.canvas), f.delay_ms)).collect();
        let profile = profile(bytes);
        return Ok(Picture {
            path: PathBuf::new(),
            animated_file: frames.len() > 1,
            frames,
            bytes: len,
            dpi: dpi(bytes),
            rewrite: Rewrite::of(bytes),
            over,
            exif: crate::save::ExifFate::of(bytes),
            text: PhotoText::of(bytes).into(),
            profile_lost: profile_lost(bytes, &profile),
            profile,
            fingerprint: fingerprint(bytes),
            stamp: None,
            title: None,
        });
    }
    let d =
        Decoders::viewer_set_until(stop).decode_to_save(bytes, budget).map_err(|e| match e {
            Unread::TooLarge => too_large(),
            Unread::Unreadable => cannot_open(),
            Unread::NoDecoder => reprisekit::kit_tr!("no-heic-decoder"),
        })?;
    Ok(Picture {
        path: PathBuf::new(),
        rewrite: Rewrite::of(bytes),
        over,
        exif: crate::save::ExifFate::of(bytes),
        text: PhotoText::of(bytes).into(),
        profile_lost: profile_lost(bytes, &d.profile),
        profile: d.profile,
        fingerprint: fingerprint(bytes),
        stamp: None,
        title: None,
        animated_file: animated(bytes),
        frames: vec![(Arc::new(d.canvas), 0)],
        bytes: len,
        dpi: dpi(bytes),
    })
}

fn fate(path: &std::path::Path, erase: bool, others: &Others) -> reprisefs::bincap::DeleteMode {
    let mut mode = reprisefs::dialogops::delete_mode(&[path.to_path_buf()], erase);
    mode.ask |= others.ask();
    mode
}

/// `seen` stamped as the file at `path` is now, or `None` when that is another one. The same bytes
/// under another stamp are the same file: a turn, a Title or other rights moved it.
fn still(path: &std::path::Path, mut seen: Source) -> std::io::Result<Option<Source>> {
    std::fs::symlink_metadata(path)?;
    // The bytes can take long to read, so the stamp has to hold still after them.
    for _ in 0..3 {
        let (file, now) = open_stamped(path);
        let held = now.is_some() && now == seen.stamp;
        let Some(was) = seen.fingerprint else {
            return Ok(held.then_some(seen));
        };
        // Whole seconds, as sshfs and FAT tell, hide a second write within one.
        let fine = now.is_some_and(|(.., nanos)| nanos != 0);
        if held && fine && file.is_ok() {
            return Ok(Some(seen));
        }
        match file.and_then(|f| read_capped_from(f, Budget::viewer().file)) {
            Ok(bytes) if fingerprint(&bytes) == was && held => return Ok(Some(seen)),
            Ok(bytes) if fingerprint(&bytes) == was => seen.stamp = now,
            Ok(_) => return Ok(None),
            Err(e) => {
                log::warn!("read {} again: {e}", path.display());
                return Ok(None);
            }
        }
    }
    // A drive that tells another stamp at each look, always with the same bytes.
    Ok(Some(seen))
}

/// `then` with [`still`]'s answer, or why the file at `path` stays.
fn while_still(path: PathBuf, seen: Source, then: impl FnOnce(PathBuf, Source) -> Msg) -> Msg {
    match still(&path, seen) {
        Ok(Some(seen)) => then(path, seen),
        Ok(None) => Msg::Another(path),
        Err(e) => Msg::Deleted { path, result: Err(why(&e)) },
    }
}

fn delete(path: &std::path::Path, erase: bool) -> Result<(), String> {
    if erase {
        return std::fs::remove_file(path).map_err(|e| why(&e));
    }
    reprisefs::trash::trash(path).map(drop).map_err(|e| why(&e))
}

/// Starts the worker. Jobs run in order, less those [`replaces`] drops. A listing that reads each
/// picture runs on a thread of its own and posts the folder in name order first.
pub fn spawn(post: Poster<Msg>, newest: Generation) -> Sender<Job> {
    let (tx, rx) = channel::<Job>();
    std::thread::Builder::new()
        .name("imageviewer-load".into())
        .spawn(move || work(rx, post, newest))
        .expect("spawn the picture loader");
    tx
}

fn work(rx: Receiver<Job>, post: Poster<Msg>, newest: Generation) {
    let mut queue = VecDeque::new();
    loop {
        if queue.is_empty() {
            match rx.recv() {
                Ok(j) => queue.push_back(j),
                Err(_) => return,
            }
        }
        queue.extend(rx.try_iter());
        let Some(job) = queue.pop_front() else {
            continue;
        };
        if queue.iter().any(|later| replaces(later, &job)) {
            continue;
        }
        match job {
            Job::List(ref dir, order) if crate::folder::reads_pictures(order.0) => {
                let (own, newest) = (post.clone(), newest.clone());
                let dir = dir.clone();
                let listing = std::thread::Builder::new().name("imageviewer-list".into());
                if let Err(e) = listing.spawn(move || {
                    if let Ok(pictures) = crate::folder::list(&dir, crate::folder::BY_NAME) {
                        own.post(Msg::Listed { dir, order, early: true, pictures });
                    }
                    own.post(run(job, &newest));
                }) {
                    log::warn!("imageviewer: list the folder: {e}");
                }
            }
            job => post.post(run(job, &newest)),
        }
    }
}

/// Whether `later` makes the result of the earlier `job` one the viewer drops: an open raises the
/// generation, and each other job is asked for the file, the folder or the view as it is now.
fn replaces(later: &Job, job: &Job) -> bool {
    matches!(
        (later, job),
        (
            Job::Open { .. } | Job::OpenEntry { .. },
            Job::Open { .. } | Job::OpenEntry { .. } | Job::Reread { .. }
        ) | (Job::Reread { .. }, Job::Reread { .. })
            | (Job::Render { .. }, Job::Render { .. })
            | (Job::List(..), Job::List(..))
    )
}

/// An open ends early once `newest` has passed the job's.
pub fn run(job: Job, newest: &Generation) -> Msg {
    match job {
        Job::Open { generation, path } => Msg::Opened {
            generation,
            picture: open(&path, newest.passed(generation)),
            copied: None,
        },
        Job::OpenEntry { generation, zip, entry } => {
            let meter = newest.copying(generation);
            match crate::walk::copy_out(&zip, &entry, Budget::viewer().file, &meter) {
                Ok(copied) => Msg::Opened {
                    generation,
                    picture: open(&copied.path, newest.passed(generation)),
                    copied: Some(copied),
                },
                Err(why) => Msg::Opened {
                    generation,
                    picture: Err(Unopened { why, stamp: None }),
                    copied: None,
                },
            }
        }
        Job::Reread { generation, path, was } => {
            let now = std::fs::metadata(&path).ok().as_ref().map(stamp);
            if now.is_none() || now == was {
                return Msg::Unchanged;
            }
            match open(&path, newest.passed(generation)) {
                Ok(picture) => Msg::Reread { generation, picture },
                Err(file) => Msg::Unread { generation, file },
            }
        }
        Job::List(dir, order) => match crate::folder::list(&dir, order) {
            Ok(pictures) => Msg::Listed { dir, order, early: false, pictures },
            Err(e) => {
                log::warn!("imageviewer: list the folder: {e}");
                Msg::Unchanged
            }
        },
        Job::ListArchive { zip, inner_dir } => {
            Msg::ListedArchive { pictures: crate::walk::list(&zip, &inner_dir), zip, inner_dir }
        }
        Job::Render { key, picture } => {
            let (w, h) = (key.size.0.max(1) as u32, key.size.1.max(1) as u32);
            Msg::Rendered {
                key,
                canvas: reprisekit::controls::imageview::render(&picture, key.turns, (w, h)),
            }
        }
        Job::Fate { path, erase, seen } => while_still(path, seen, |path, seen| {
            let others = reprisefs::owners::others(std::slice::from_ref(&path));
            Msg::Fate { mode: fate(&path, erase, &others), path, others, seen }
        }),
        Job::Delete { path, erase, seen } => {
            while_still(path, seen, |path, _| Msg::Deleted { result: delete(&path, erase), path })
        }
    }
}

/// One deadline at a time: [`Msg::Due`] is posted once it passes.
pub struct Timer(Sender<Option<Instant>>);

impl Timer {
    pub fn spawn(post: Poster<Msg>) -> Timer {
        let (tx, rx) = channel::<Option<Instant>>();
        std::thread::Builder::new()
            .name("imageviewer-timer".into())
            .spawn(move || {
                let mut due: Option<Instant> = None;
                loop {
                    let got = match due {
                        None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                        Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
                    };
                    match got {
                        Ok(next) => due = next,
                        Err(RecvTimeoutError::Timeout) => {
                            due = None;
                            post.post(Msg::Due);
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            })
            .expect("spawn the viewer's timer");
        Timer(tx)
    }

    /// Replaces the deadline before; `None` clears it.
    pub fn set(&self, at: Option<Instant>) {
        let _ = self.0.send(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn never() -> Stop {
        Generation::default().passed(0)
    }

    #[test]
    fn queued_opens_and_listings_post_one_answer_each() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, b"not a picture").unwrap();
        let (tx, rx) = channel();
        let open = |generation| Job::Open { generation, path: path.clone() };
        let list = || Job::List(dir.path().into(), crate::folder::BY_NAME);
        tx.send(open(1)).unwrap();
        tx.send(list()).unwrap();
        tx.send(open(2)).unwrap();
        tx.send(list()).unwrap();
        tx.send(open(3)).unwrap();
        drop(tx);
        let (post, posted) = Poster::channel(repriseapp::waker());
        work(rx, post, Generation::default());
        let posted: Vec<_> = posted
            .try_iter()
            .map(|m| match m {
                Msg::Opened { generation, .. } => format!("opened {generation}"),
                Msg::Listed { .. } => "listed".into(),
                _ => "other".into(),
            })
            .collect();
        assert_eq!(posted, ["listed", "opened 3"]);
    }

    #[test]
    fn a_step_to_another_picture_stops_a_copy_out_of_an_archive() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.png"), "a").unwrap();
        let mut pack = std::process::Command::new("bsdtar");
        pack.current_dir(dir.path()).args(["-a", "-cf", "a.zip", "a.png"]);
        assert!(pack.status().expect("bsdtar runs").success());
        let zip = dir.path().join("a.zip");
        let entry = crate::walk::list(&zip, "".as_ref()).remove(0);
        let newest = Generation::default();
        let running = newest.copying(0);
        let copied = |generation| {
            let job = Job::OpenEntry { generation, zip: zip.clone(), entry: entry.clone() };
            matches!(run(job, &newest), Msg::Opened { copied: Some(_), .. })
        };
        assert!(copied(0) && !running.cancelled());
        let running = newest.copying(0);
        newest.next();
        assert!(running.cancelled() && !copied(0));
    }

    #[test]
    fn a_listing_that_reads_the_pictures_comes_in_name_order_first() {
        let dir = tempfile::tempdir().unwrap();
        let png = |name: &str, side: u32| {
            let path = dir.path().join(name);
            image::RgbImage::new(side, side).save(&path).unwrap();
            path
        };
        let (a, b, c) = (png("a.png", 5), png("b.png", 9), png("c.png", 1));
        let by_size = (reprisekit::controls::shellview::Field::Dimensions, true);
        let (tx, rx) = channel();
        tx.send(Job::List(dir.path().into(), by_size)).unwrap();
        drop(tx);
        let (post, posted) = Poster::channel(repriseapp::waker());
        work(rx, post, Generation::default());
        let listed: Vec<_> = (posted.iter())
            .map(|m| match m {
                Msg::Listed { order, early, pictures, .. } => (order, early, pictures),
                _ => panic!("a listing"),
            })
            .collect();
        assert_eq!(
            listed,
            [
                (by_size, true, vec![a.clone(), b.clone(), c.clone()]),
                (by_size, false, vec![c, a, b])
            ]
        );
    }

    #[test]
    fn a_file_that_is_no_picture_says_it_cannot_be_shown() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("broken.png");
        std::fs::write(&p, b"not a picture").unwrap();
        assert_eq!(open(&p, never()).err().map(|e| e.why), Some(cannot_open()));
        assert!(open(&dir.path().join("gone.png"), never()).is_err());
        let denied = std::io::ErrorKind::PermissionDenied.into();
        let why = "Image Viewer can't read this picture: Access is denied.";
        assert_eq!(read(&p, Err(denied), None, never()).err().as_deref(), Some(why));
    }

    #[test]
    fn a_fifo_named_like_a_picture_is_not_opened() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("pipe.png");
        let made = std::process::Command::new("mkfifo").arg(&p).status();
        assert!(made.is_ok_and(|s| s.success()), "mkfifo");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(open(&p, never()).err().map(|e| e.why)));
        let opened = rx.recv_timeout(std::time::Duration::from_secs(60));
        assert_eq!(
            opened.expect("the open returns without a writer").as_deref(),
            Some("Image Viewer can't read this picture: not a regular file.")
        );
    }

    #[test]
    fn a_picture_past_the_thumbnail_budget_opens_and_one_past_the_viewer_budget_is_too_large() {
        let (w, h) = (4096, (Budget::THUMBNAIL.pixels / 4 / 4096) as u32 + 1);
        let mut pam =
            format!("P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n")
                .into_bytes();
        pam.resize(pam.len() + (w * h * 4) as usize, 0xff);
        assert_eq!(
            Decoders::default_set().decode(&pam, (96, 96), Budget::THUMBNAIL).err(),
            Some(Unread::TooLarge)
        );
        let viewer = Budget { file: 1 << 30, pixels: 4 * Budget::THUMBNAIL.pixels };
        let p = picture(&pam, viewer, never()).unwrap();
        assert_eq!(p.size(), (w, h));
        drop(p);
        let huge =
            "P7\nWIDTH 65535\nHEIGHT 65535\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n";
        assert_eq!(
            picture(huge.as_bytes(), Budget::viewer(), never()).err().as_deref(),
            Some(too_large().as_str())
        );
    }
}
