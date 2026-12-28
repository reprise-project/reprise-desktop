//! Computer's drive space: each listed drive's mount is read on a listing thread of its own, so a
//! drive that does not answer (a dead mount) stays blank without holding the others. Every
//! Computer listing reads afresh; a read still out from an earlier listing is joined, not repeated.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::Explorer;
use crate::place::Place;
use repriseapp::Ctx;
use repriseapp::listjob::Job;
use reprisekit::controls::shellview::{self, Field, Space};

/// How long a Computer listing waits for the drives' space before it shows them blank.
const SPACE_WAIT: Duration = if cfg!(test) { Duration::ZERO } else { Duration::from_millis(100) };

/// `(total, free)` bytes of a file system.
type Totals = (u64, u64);

pub(crate) type Statvfs = fn(&Path) -> Option<Totals>;

#[derive(Default)]
pub(crate) struct Spaces {
    pub read: HashMap<PathBuf, Totals>,
    /// The reads still out, and whether the last listing started each.
    out: Vec<(PathBuf, Job<Option<Totals>>, bool)>,
}

impl Spaces {
    /// The bytes `field` shows; 0 while the drive's space is blank.
    pub(crate) fn key(&self, path: &Path, field: Field) -> u64 {
        match (self.read.get(path), field) {
            (Some(&(total, _)), Field::Total) => total,
            (Some(&(_, free)), Field::Free) => free,
            _ => 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn out_for(&self, at: &Path) -> usize {
        self.out.iter().filter(|(m, ..)| m == at).count()
    }
}

/// What the drive of the folder shown still takes.
#[derive(Clone, Copy)]
pub(crate) enum Room {
    Free(u64),
    ReadOnly,
}

/// For the status bar. One read is out at a time, so a dead mount holds one thread.
#[derive(Default)]
pub(crate) struct FolderFree {
    pub read: Option<(PathBuf, Room)>,
    out: Option<(PathBuf, Job<Option<Room>>)>,
}

impl FolderFree {
    pub(crate) fn of(&self, dir: &Path) -> Option<Room> {
        (self.read.as_ref()).and_then(|(at, room)| (at == dir).then_some(*room))
    }
}

pub(crate) fn space((total, free): Totals) -> Space {
    Space {
        total,
        free,
        total_text: reprisefs::props::short_size(total),
        free_text: reprisefs::props::short_size_floor(free),
    }
}

impl Explorer {
    /// Waits [`SPACE_WAIT`]; the rest land at a wake ([`Explorer::take_space`]).
    pub(crate) fn read_space(&mut self, ctx: &Ctx) {
        self.spaces.read.clear();
        for (.., fresh) in &mut self.spaces.out {
            *fresh = false;
        }
        let mounts: Vec<PathBuf> = (self.items.iter())
            .filter(|it| it.drive.is_some() && self.drives.iter().any(|d| d.mount == it.path))
            .map(|it| it.path.clone())
            .collect();
        for m in mounts {
            if self.spaces.out.iter().any(|(at, ..)| *at == m) {
                continue;
            }
            let stat = self.statvfs;
            let at = m.clone();
            let job = self.spawn_read(ctx, move || stat(&at));
            self.spaces.out.push((m, job, true));
        }
        self.take_space(SPACE_WAIT);
    }

    /// Waits [`SPACE_WAIT`]; a later answer lands at a wake ([`Explorer::take_folder_free`]).
    pub(crate) fn read_folder_free(&mut self, ctx: &mut Ctx) {
        let Some(dir) = self.free_dir() else {
            return;
        };
        if self.folder_free.out.is_none() {
            let stat = self.statvfs;
            let at = dir.clone();
            let read = move || match reprisefs::ops::check_write(&at) {
                Err(e) if e.kind() == std::io::ErrorKind::ReadOnlyFilesystem => {
                    Some(Room::ReadOnly)
                }
                // A file system with nothing to measure (a pseudo or an empty one) reads 0 bytes.
                _ => stat(&at).filter(|&(total, _)| total > 0).map(|(_, free)| Room::Free(free)),
            };
            self.folder_free.out = Some((dir, self.spawn_read(ctx, read)));
        }
        self.take_folder_free(SPACE_WAIT, ctx);
    }

    fn free_dir(&self) -> Option<PathBuf> {
        (self.place != Place::RecycleBin).then(|| self.place.path()).flatten()
    }

    /// Lands the free-space read if it answered within `wait`; an answer for a folder left since
    /// starts a read of the one shown. Whether the status bar changes.
    pub(crate) fn take_folder_free(&mut self, wait: Duration, ctx: &mut Ctx) -> bool {
        let Some((at, job)) = &self.folder_free.out else {
            return false;
        };
        let Some(answer) = job.wait(wait) else {
            return false;
        };
        let at = at.clone();
        self.folder_free.out = None;
        if self.free_dir().as_ref() != Some(&at) {
            self.read_folder_free(ctx);
            return false;
        }
        self.folder_free.read = answer.map(|room| (at, room));
        self.refresh_chrome(ctx);
        true
    }

    /// Waits up to `wait` only for the reads the last listing started: an older one is still out on
    /// a mount that did not answer. Returns whether any landed.
    pub(crate) fn take_space(&mut self, wait: Duration) -> bool {
        if self.spaces.out.is_empty() {
            return false;
        }
        let until = Instant::now() + wait;
        let mut landed = Vec::new();
        self.spaces.out.retain(|(at, job, fresh)| {
            let answer = match fresh {
                true => job.wait(until.saturating_duration_since(Instant::now())),
                false => job.take(),
            };
            match answer {
                Some(answer) => {
                    landed.push((at.clone(), answer));
                    false
                }
                None => true,
            }
        });
        if landed.is_empty() || self.place != Place::Computer {
            return false;
        }
        for (at, answer) in landed {
            // A drive with nothing on it to measure (an empty card reader) reads 0 bytes.
            let Some(sp) = answer.filter(|&(total, _)| total > 0) else {
                continue;
            };
            self.spaces.read.insert(at.clone(), sp);
            let Some(&i) = self.item_index.get(&at) else {
                continue;
            };
            if let Some(e) = self.sv.entries.get_mut(i) {
                e.space = Some(space(sp));
                e.detail = shellview::tile_detail(e);
            }
        }
        let field = self.sv.sort.and_then(|(col, _)| self.sv.fields.get(col));
        if matches!(field, Some(Field::Total | Field::Free)) {
            self.resort();
        }
        true
    }
}
