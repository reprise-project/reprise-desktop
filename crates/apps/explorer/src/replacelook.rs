//! What Confirm File Replace learns of its two files while it is up, without waiting for it: their
//! pictures, a picture's dimensions and whether both hold the same bytes. An answer that skips the
//! later files with the same contents waits until those are compared ([`Explorer::compare_later`]).

use crate::Explorer;
use crate::dialogs::Dialog;
use crate::fileops::ReadSide;
use repriseapp::listjob::Job;
use repriseapp::thumbs::{self, HELD_MAX, Held, Thumbs, WITHIN, named_read_in_turn};
use repriseapp::{Ctx, Reply, Waker};
use reprisefs::replace::{FileAt, PartRead, same_bytes};
use reprisekit::controls::form;
use reprisekit::controls::{replacebox, shellview};
use reprisexdg::worker::StopOnDrop;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

type Dims = Option<(u32, u32)>;

/// `paths` starts with the file already there.
pub(crate) struct Look {
    paths: [PathBuf; 2],
    same: Option<Job<bool>>,
    dims: Option<Job<[Dims; 2]>>,
    stop: StopOnDrop,
}

/// The later files of a put that hold the same contents as the files there.
pub(crate) type Sames = BTreeSet<FileAt>;

/// The later files being compared, and the answer that waits for them.
pub(crate) struct Comparing {
    choice: replacebox::Answer,
    job: Job<Sames>,
    count: Count,
    _stop: StopOnDrop,
}

/// How often a read of many files wakes the window to show how far it is.
const SHOWN_EVERY: Duration = Duration::from_millis(200);

/// How many files of a read are done, and of how many: 0 of 0 until it has listed them.
#[derive(Default)]
pub(crate) struct Count {
    pub(crate) at: Arc<[AtomicUsize; 2]>,
    pub(crate) shown: (usize, usize),
}

impl Count {
    /// Whether what is shown changed.
    pub(crate) fn moved(&mut self) -> bool {
        let [done, of] = &*self.at;
        let now = (done.load(Ordering::Relaxed), of.load(Ordering::Relaxed));
        std::mem::replace(&mut self.shown, now) != now
    }

    pub(crate) fn counter(&self, ctx: &Ctx) -> Counter {
        Counter { at: self.at.clone(), woke: Instant::now(), wake: ctx.wake.clone() }
    }
}

/// Counts for a [`Count`] on the thread that reads.
pub(crate) struct Counter {
    at: Arc<[AtomicUsize; 2]>,
    woke: Instant,
    wake: Waker,
}

impl Counter {
    pub(crate) fn start(&self, of: usize) {
        self.at[1].store(of, Ordering::Relaxed);
    }

    pub(crate) fn done(&mut self) {
        self.at[0].fetch_add(1, Ordering::Relaxed);
        if self.woke.elapsed() >= SHOWN_EVERY {
            self.woke = Instant::now();
            self.wake.wake();
        }
    }
}

impl Explorer {
    /// The bool says whether either side may have a picture.
    pub(crate) fn look_at(&mut self, sides: &[ReadSide; 2], ctx: &Ctx) -> (Option<Look>, bool) {
        let wanted: Vec<&ReadSide> = sides.iter().filter(|s| self.pictured(s)).collect();
        self.look_generation += 1;
        self.end_look();
        if !wanted.is_empty() {
            let thumbs = self.look_thumbs.get_or_insert_with(|| {
                let setting = repriseconf::current().thumbnail_cache;
                Thumbs::with_setting(setting, ctx.wake.clone())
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
        let stop = StopOnDrop::default();
        let stopped = stop.flag();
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
                    named_read_in_turn(&path, WITHIN, TURN_WITHIN, &stopped, head).ok()??.dimensions
                })
            })
        });
        let same = (sides[0].size == sides[1].size && sides.iter().all(|s| s.held.is_none()))
            .then(|| compare(paths.clone(), stop.flag(), ctx))
            .flatten();
        let look = Look { paths, same, dims, stop };
        (Some(look), !wanted.is_empty())
    }

    pub(crate) fn end_look(&mut self) {
        if let Some(thumbs) = &mut self.look_thumbs {
            thumbs.cancel_all(self.look_generation);
        }
    }

    fn mime_of_side(&self, side: &ReadSide) -> Option<String> {
        let name = side.path.file_name().unwrap_or_default().to_string_lossy();
        self.globs.mime_of_name(&name).filter(|_| !side.is_dir)
    }

    fn is_image(&self, side: &ReadSide) -> bool {
        self.mime_of_side(side).is_some_and(|m| m.starts_with("image/"))
    }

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

    /// Whether anything [`Explorer::look_at`] started has come into the prompt.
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

/// How long a read waits for a place among the window's other reads of its drive.
const TURN_WITHIN: Duration = Duration::from_secs(2);

impl Explorer {
    /// Carries out the answer `c` once the later files are compared, without those with the same
    /// contents.
    pub(crate) fn compare_later(&mut self, c: replacebox::Answer, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::Replace(r)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        if let Some(look) = &r.look {
            look.stop.flag().store(true, Ordering::Relaxed);
        }
        let files: Vec<_> =
            (r.asker.later_files().into_iter()).map(|at| (r.pending.files(&at), at)).collect();
        let of = files.len();
        let stop = StopOnDrop::default();
        let count = Count::default();
        let (stopped, mut counter) = (stop.flag(), count.counter(ctx));
        counter.start(of);
        let job = self.spawn_read(ctx, move || {
            // On a drive that answers no more, one read waits for its turn, not every one.
            let within = Cell::new(TURN_WITHIN);
            let read = |path: &Path, read: PartRead| {
                let answer = named_read_in_turn(path, WITHIN, within.get(), &stopped, read);
                if matches!(&answer, Err(e) if thumbs::budget_full(e)) {
                    within.set(Duration::ZERO);
                }
                answer
            };
            let mut same = Sames::new();
            for ([src, dest], at) in files {
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
                if same_bytes(&src, &dest, &stopped, read) {
                    same.insert(at);
                }
                counter.done();
            }
            same
        });
        if let Some(same) = job.wait(self.list_wait()) {
            return self.replace_decided(c, Some(same), ctx);
        }
        if let Some(Dialog::Replace(r)) = self.dialogs.up_mut() {
            r.fields.comparing = Some((0, of));
            r.focus = None;
            r.comparing = Some(Comparing { choice: c, job, count, _stop: stop });
        }
        Reply::redraw_all()
    }

    /// A comparison that broke off asks about every file.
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
        let c = r.comparing.as_mut()?;
        let same = match c.job.try_take() {
            Ok(same) => same,
            Err(TryRecvError::Disconnected) => Sames::new(),
            Err(TryRecvError::Empty) => {
                let moved = c.count.moved();
                r.fields.comparing = Some(c.count.shown);
                return moved.then(Reply::redraw_all);
            }
        };
        let choice = c.choice;
        let reply = self.replace_decided(choice, Some(same), ctx);
        // The next question comes up by itself: an Enter typed before it is seen must not be its Yes.
        let focus = Some(form::CANCEL);
        match self.dialogs.up_mut() {
            Some(Dialog::Replace(r)) => r.focus = focus,
            Some(Dialog::Reading(r)) => r.0.focus = focus,
            _ => {}
        }
        Some(reply)
    }
}

fn compare([a, b]: [PathBuf; 2], stop: Arc<AtomicBool>, ctx: &Ctx) -> Option<Job<bool>> {
    let (tx, job) = Job::pair();
    let wake = ctx.wake.clone();
    let read = move || {
        let read = |path: &Path, read: PartRead| {
            named_read_in_turn(path, WITHIN, TURN_WITHIN, &stop, read)
        };
        let same = same_bytes(&a, &b, &stop, read);
        if tx.send(same).is_ok() {
            wake.wake();
        }
    };
    (std::thread::Builder::new().name("compare".into()).spawn(read))
        .map_err(|e| log::warn!("no thread to compare two files: {e}"))
        .ok()
        .map(|_| job)
}

#[cfg(test)]
#[path = "replacelook_tests.rs"]
mod tests;
