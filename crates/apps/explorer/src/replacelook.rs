//! What Confirm File Replace learns of its two files while it is up, none of which it waits
//! for: their pictures, made as the view's thumbnails are, a picture's width and height, read as
//! the Dimensions column reads them, and whether both hold the same bytes
//! ([`reprisefs::replace::same_contents`]). The prompt closing stops the comparison at its next
//! read and drops the pictures not started.
//!
//! An answer that also skips the later files with the same contents waits behind the prompt until
//! those are compared ([`Explorer::compare_later`]).

use crate::Explorer;
use crate::dialogs::Dialog;
use crate::fileops::ReadSide;
use repriseapp::listjob::Job;
use repriseapp::thumbs::{self, HELD_MAX, Held, Thumbs};
use repriseapp::{Ctx, Reply};
use reprisefs::replace::{FileAt, PartRead, Same};
use reprisekit::controls::{replacebox, shellview};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A picture's width and height.
type Dims = Option<(u32, u32)>;

/// The files of the prompt up, the one there first, and the comparison under way.
pub(crate) struct Look {
    paths: [PathBuf; 2],
    same: Option<Job<bool>>,
    dims: Option<Job<[Dims; 2]>>,
    stop: Arc<AtomicBool>,
}

/// The later files of a put that hold the same contents as the files there.
pub(crate) type Sames = BTreeMap<FileAt, Same>;

/// The later files being compared, and the answer that waits for them.
pub(crate) struct Comparing {
    choice: replacebox::Choice,
    job: Job<Sames>,
    /// How many are done, and of how many.
    done: Arc<AtomicUsize>,
    of: usize,
    stop: Arc<AtomicBool>,
}

impl Drop for Comparing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// How often the comparison of the later files wakes the window to show how far it is.
const SHOWN_EVERY: Duration = Duration::from_millis(200);

impl Drop for Look {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Explorer {
    /// Starts reading what the prompt on `sides` shows later, and whether either may have a
    /// picture.
    pub(crate) fn look_at(&mut self, sides: &[ReadSide; 2], ctx: &Ctx) -> (Option<Look>, bool) {
        let wanted: Vec<&ReadSide> = sides.iter().filter(|s| self.pictured(s)).collect();
        self.look_generation += 1;
        self.end_look();
        if !wanted.is_empty() {
            let thumbs = self.look_thumbs.get_or_insert_with(|| {
                let setting = repriseconf::current().thumbnail_cache;
                Thumbs::new(
                    Arc::new(repriseapp::decode::Decoders::default_set()),
                    thumbs::cache_for(setting),
                    setting.external_thumbnailers,
                    ctx.wake.clone(),
                )
            });
            for side in &wanted {
                let (path, scale) = (side.path.clone(), ctx.icons.scale());
                match (&side.held, side.path.parent()) {
                    (Some((entry, size)), Some(archive)) => {
                        let held = Held {
                            archive: archive.to_path_buf(),
                            entry: entry.clone(),
                            listings: self.archives.clone(),
                            size: *size,
                        };
                        thumbs.request_held(path, held, self.look_generation, scale);
                    }
                    _ => thumbs.request(path, self.look_generation, scale),
                }
            }
        }
        let paths = sides.each_ref().map(|s| s.path.clone());
        let measured = (sides.each_ref())
            .map(|s| (s.held.is_none() && self.is_image(s)).then(|| s.path.clone()));
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let dims = measured.iter().any(Option::is_some).then(|| {
            self.spawn_read(ctx, move || {
                measured.map(|path| {
                    let path = path?;
                    let at = path.clone();
                    // A link's size line gives its own size, not that of the picture it leads to.
                    let head = move || {
                        let link = std::fs::symlink_metadata(&at)?.is_symlink();
                        Ok((!link).then(|| reprisefs::media::picture(&at)).flatten())
                    };
                    let head = read_in_turn(&path, &stopped, TURN_WITHIN, head).ok()??;
                    head.dimensions
                })
            })
        });
        let same = (sides[0].size == sides[1].size && sides.iter().all(|s| s.held.is_none()))
            .then(|| compare(paths.clone(), stop.clone(), ctx))
            .flatten();
        let look = Look {
            paths,
            same,
            dims,
            stop,
        };
        (Some(look), !wanted.is_empty())
    }

    /// Drops the pictures not started, as the prompt they are for closes.
    pub(crate) fn end_look(&mut self) {
        if let Some(thumbs) = &mut self.look_thumbs {
            thumbs.cancel_all(self.look_generation);
        }
    }

    /// The type the file's name gives it; none for a folder.
    fn mime_of_side(&self, side: &ReadSide) -> Option<String> {
        let name = side.path.file_name().unwrap_or_default().to_string_lossy();
        self.globs.mime_of_name(&name).filter(|_| !side.is_dir)
    }

    fn is_image(&self, side: &ReadSide) -> bool {
        self.mime_of_side(side)
            .is_some_and(|m| m.starts_with("image/"))
    }

    /// Whether the view would show a thumbnail of the file.
    fn pictured(&self, side: &ReadSide) -> bool {
        let Some(mime) = self.mime_of_side(side) else {
            return false;
        };
        let picture = mime.starts_with("image/");
        match &side.held {
            Some((_, size)) => picture && *size <= HELD_MAX,
            None => picture || (reprisefs::thumbnailers::installed().for_mime(&mime)).is_some(),
        }
    }

    /// Puts what [`Explorer::look_at`] started and has come into the prompt up; whether anything
    /// did.
    pub(crate) fn land_look(&mut self) -> bool {
        let done = (self.look_thumbs.as_mut()).map_or_else(Vec::new, Thumbs::drain);
        let mut asks = self.dialogs.iter_mut().filter_map(|d| match d {
            Dialog::Replace(r) => Some(r),
            _ => None,
        });
        let Some(r) = asks.next() else {
            return false;
        };
        let (Some(look), replacebox::Subject::File { existing, incoming }) =
            (&mut r.look, &mut r.fields.subject)
        else {
            return false;
        };
        let mut landed = false;
        if let Some(dims) = look.dims.as_ref().and_then(Job::take) {
            look.dims = None;
            [existing.dims, incoming.dims] = dims;
            landed |= dims.iter().any(Option::is_some);
        }
        for (path, side) in look.paths.iter().zip([existing, incoming]) {
            if let Some(d) = done.iter().find(|d| d.path == *path) {
                let side_px = replacebox::PICTURE as u32;
                let c = shellview::fit_thumb(d.thumb.clone(), d.dims, side_px, d.scale);
                side.picture = Some(c);
                landed = true;
            }
        }
        if let Some(same) = look.same.as_ref().and_then(Job::take) {
            look.same = None;
            r.fields.same = same;
            landed |= same;
        }
        landed
    }
}

/// How long a read waits for its turn ([`read_in_turn`]).
const TURN_WITHIN: Duration = Duration::from_secs(2);

/// [`thumbs::named_read`], but where that refuses `call` because as many reads as may run are
/// running, as while the view's thumbnails are made, it tries again for `within` or until `stop`.
fn read_in_turn<T: Send + 'static>(
    path: &Path,
    stop: &AtomicBool,
    within: Duration,
    call: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let end = Instant::now() + within;
    let call = Arc::new(Mutex::new(Some(call)));
    loop {
        let call = call.clone();
        let once = move || {
            let call = call.lock().unwrap_or_else(PoisonError::into_inner).take();
            call.ok_or(io::ErrorKind::TimedOut)?()
        };
        match thumbs::named_read(path, once) {
            Err(e)
                if thumbs::budget_full(&e)
                    && !stop.load(Ordering::Relaxed)
                    && Instant::now() < end =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            answer => return answer,
        }
    }
}

impl Explorer {
    /// Compares the files the later questions are about, then carries out the prompt's answer `c`,
    /// which leaves out those with the same contents. The prompt stays up meanwhile unless they are
    /// compared at once.
    pub(crate) fn compare_later(&mut self, c: replacebox::Choice, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::Replace(r)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        if let Some(look) = &r.look {
            look.stop.store(true, Ordering::Relaxed);
        }
        let files: Vec<_> = (r.asker.later_files().into_iter())
            .map(|at| (r.pending.files(&at), at))
            .collect();
        let of = files.len();
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicUsize::new(0));
        let (stopped, count, wake) = (stop.clone(), done.clone(), ctx.wake.clone());
        let job = self.spawn_read(ctx, move || {
            // On a drive that answers no more, one read waits for its turn, not every one.
            let within = Cell::new(TURN_WITHIN);
            let read = |path: &Path, read: PartRead| {
                let answer = read_in_turn(path, &stopped, within.get(), read);
                if matches!(&answer, Err(e) if thumbs::budget_full(e)) {
                    within.set(Duration::ZERO);
                }
                answer
            };
            let mut same = Sames::new();
            let mut shown = Instant::now();
            for ([src, dest], at) in files {
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
                if let Some(s) = Same::of(&src, &dest, &stopped, read) {
                    same.insert(at, s);
                }
                count.fetch_add(1, Ordering::Relaxed);
                if shown.elapsed() >= SHOWN_EVERY {
                    shown = Instant::now();
                    wake.wake();
                }
            }
            same
        });
        if let Some(same) = job.wait(self.list_wait()) {
            return self.replace_decided(c, Some(same), ctx);
        }
        if let Some(Dialog::Replace(r)) = self.dialogs.up_mut() {
            r.fields.comparing = Some((0, of));
            r.focus = None;
            r.comparing = Some(Comparing {
                choice: c,
                job,
                done,
                of,
                stop,
            });
        }
        Reply {
            redraw_all: true,
            ..Reply::none()
        }
    }

    /// Shows how far [`Explorer::compare_later`] is, and carries out its answer at the end. A
    /// comparison that broke off asks about every file.
    pub(crate) fn take_compared(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let reply = self.compared_landed(ctx);
        self.answer_ends();
        reply
    }

    fn compared_landed(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        use std::sync::mpsc::TryRecvError;
        let Some(Dialog::Replace(r)) = self.dialogs.up_mut() else {
            return None;
        };
        let c = r.comparing.as_ref()?;
        let same = match c.job.try_take() {
            Ok(same) => same,
            Err(TryRecvError::Disconnected) => Sames::new(),
            Err(TryRecvError::Empty) => {
                let now = Some((c.done.load(Ordering::Relaxed), c.of));
                let moved = std::mem::replace(&mut r.fields.comparing, now) != now;
                return moved.then(|| Reply {
                    redraw_all: true,
                    ..Reply::none()
                });
            }
        };
        let choice = c.choice;
        let reply = self.replace_decided(choice, Some(same), ctx);
        // The next question comes up by itself: an Enter typed before it is seen must not be its Yes.
        let focus = Some(replacebox::CANCEL);
        match self.dialogs.up_mut() {
            Some(Dialog::Replace(r)) => r.focus = focus,
            Some(Dialog::Reading(r)) => r.0.focus = focus,
            _ => {}
        }
        Some(reply)
    }
}

/// Reads both files on a thread of its own until `stop`.
fn compare([a, b]: [PathBuf; 2], stop: Arc<AtomicBool>, ctx: &Ctx) -> Option<Job<bool>> {
    let (tx, job) = Job::pair();
    let wake = ctx.wake.clone();
    let read = move || {
        let read = |path: &Path, read: PartRead| read_in_turn(path, &stop, TURN_WITHIN, read);
        let same = reprisefs::replace::same_contents(&a, &b, &stop, read);
        if tx.send(same).is_ok() {
            wake.wake();
        }
    };
    (std::thread::Builder::new()
        .name("compare".into())
        .spawn(read))
    .map_err(|e| log::warn!("no thread to compare two files: {e}"))
    .ok()
    .map(|_| job)
}

#[cfg(test)]
#[path = "replacelook_tests.rs"]
mod tests;
