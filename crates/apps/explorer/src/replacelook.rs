//! What Confirm File Replace learns of its two files while it is up, neither of which it waits
//! for: their pictures, made as the view's thumbnails are, and whether both hold the same bytes
//! ([`reprisefs::replace::same_contents`]). The prompt closing stops the comparison at its next
//! read and drops the pictures not started.

use crate::Explorer;
use crate::dialogs::Dialog;
use crate::fileops::ReadSide;
use repriseapp::Ctx;
use repriseapp::listjob::Job;
use repriseapp::thumbs::{self, HELD_MAX, Held, Thumbs};
use reprisekit::controls::{replacebox, shellview};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The files of the prompt up, the one there first, and the comparison under way.
pub(crate) struct Look {
    paths: [PathBuf; 2],
    same: Option<Job<bool>>,
    stop: Arc<AtomicBool>,
}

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
        let stop = Arc::new(AtomicBool::new(false));
        let same = (sides[0].size == sides[1].size && sides.iter().all(|s| s.held.is_none()))
            .then(|| compare(paths.clone(), stop.clone(), ctx))
            .flatten();
        (Some(Look { paths, same, stop }), !wanted.is_empty())
    }

    /// Drops the pictures not started, as the prompt they are for closes.
    pub(crate) fn end_look(&mut self) {
        if let Some(thumbs) = &mut self.look_thumbs {
            thumbs.cancel_all(self.look_generation);
        }
    }

    /// Whether the view would show a thumbnail of the file.
    fn pictured(&self, side: &ReadSide) -> bool {
        let name = side.path.file_name().unwrap_or_default().to_string_lossy();
        let Some(mime) = self.globs.mime_of_name(&name).filter(|_| !side.is_dir) else {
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

/// Reads both files on a thread of its own until `stop`.
fn compare([a, b]: [PathBuf; 2], stop: Arc<AtomicBool>, ctx: &Ctx) -> Option<Job<bool>> {
    let (tx, job) = Job::pair();
    let wake = ctx.wake.clone();
    let read = move || {
        let same = reprisefs::replace::same_contents(&a, &b, &stop, thumbs::named_read);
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
