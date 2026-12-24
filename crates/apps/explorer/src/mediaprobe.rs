//! A sound or video file's length and a song's tags, for the details panes, a Music folder's
//! Track, Title, Artist, Album and Length columns and a Videos folder's Length, and a picture's date taken and
//! size, read off its first bytes, for a picture folder's Date Taken and Dimensions. One batch at a
//! time reads the selection once it has rested on it for [`SETTLE`] and a pane shows the answer,
//! then, while Details shows a song or picture column, the files on and near the view, and while the
//! view sorts by one, in any mode, the listing's others in order: up to [`BATCH`] a batch, or as
//! many pictures as fit in [`PICTURES_FOR`]. A new listing or selection stops a column batch; the
//! files it did not reach go first in the next.
//! Answers outlive the listing, so going back to a folder reads none of its songs again; F5 reads
//! them anew. What `ffprobe` read is also kept on disk ([`MediaCache`]) and taken from there before
//! the first batch in a folder.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use repriseapp::thumbs::{WITHIN, named_read};
use repriseapp::{Ctx, Reply};
use reprisefs::listing::Item;
use reprisefs::media::{BATCH, Media, Probe};
use reprisefs::mediacache::{Kept, MediaCache, Stamp};
use reprisekit::controls::shellview::{self, Entry, Field, Mode};
use reprisekit::names::{NaturalKey, folded_key};
use reprisekit::tr;

use crate::Explorer;
use crate::settings::{PICTURE_FIELDS, SONG_FIELDS};

/// How long the selection rests on a file before it is probed, so holding an arrow key down a
/// folder probes only the row it stops on.
const SETTLE: Duration = Duration::from_millis(300);

/// How long a probe that found the thumbnailers' slots busy, or ran out of time, waits before it
/// asks once more.
const RETRY: Duration = Duration::from_secs(2);

/// How often a listing sorted by a song column takes the answers landed so far into its order
/// while the column's reads run; it takes the rest as the last one lands.
const RESORT_EVERY: Duration = Duration::from_secs(1);

/// The most pictures in a batch, and how long it reads on before the rest wait for the next: a
/// header takes well under a millisecond on a disk, and any time at all on a network drive.
const PICTURES: usize = 256;
const PICTURES_FOR: Duration = Duration::from_millis(250);

/// How many answers outlive their listing: past it, a new listing keeps only its own.
const KEEP: usize = 10_000;

fn stamp(it: &Item) -> Stamp {
    (it.size, it.modified, it.changed)
}

/// What a [`Want`] reads its file as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum As {
    Sound,
    Video,
    Picture,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Want {
    path: PathBuf,
    kind: As,
    stamp: Stamp,
}

pub(crate) struct MediaProbes {
    /// Answers by path with the stamp they were read at; None where `ffprobe` read nothing.
    known: HashMap<PathBuf, (Stamp, Option<Media>)>,
    /// Answers F5 asked to read again: still shown and sorted by until the new one lands.
    stale: HashSet<PathBuf>,
    /// The file the selection last asked for.
    wanted: Option<Want>,
    /// Bumped as `wanted` changes: a probe that wakes from [`SETTLE`] to another number skips
    /// `ffprobe`.
    generation: Arc<AtomicU64>,
    /// A probe job is out.
    running: bool,
    /// Stops the column batch that is out, so a new listing or selection need not wait for it.
    halt: Option<Arc<AtomicBool>>,
    /// How many reads of a file found the slots busy or ran out of time in this listing: one is
    /// asked once more, two stop asking until the next listing.
    later: HashMap<PathBuf, u8>,
    /// The files on and near the view that a column lacks, those on it first, read after `wanted`.
    near: VecDeque<Want>,
    /// The rows, columns and view `near` was built for.
    near_for: Option<(u64, Columns, Rc<shellview::Layout>)>,
    /// The listing's files that a sort by a column lacks, in its order, read after `near`.
    rest: VecDeque<Want>,
    /// The listing and sort `rest` was built for.
    rest_for: Option<(u64, Columns)>,
    /// Files asked for once in vain, read after `rest`, one marked true in a batch of its own.
    again: VecDeque<(Want, bool)>,
    /// Bumped by each listing.
    listing: u64,
    /// Bumped as the listing's rows change or move.
    rows: u64,
    /// The answers on disk; None with thumbnails not kept there either.
    cache: Option<Arc<MediaCache>>,
    /// The folders whose answers on disk were asked for, and those of them not asked for yet.
    folders: HashSet<PathBuf>,
    unloaded: Vec<PathBuf>,
    /// An answer landed since the listing was last sorted by a song or picture column.
    unsorted: bool,
    sorted_at: Instant,
    settle: Duration,
    retry: Duration,
    resort_every: Duration,
    keep: usize,
    probe: Arc<ProbeFn>,
    #[cfg(test)]
    resorts: usize,
}

/// Which columns' facts are wanted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Columns {
    songs: bool,
    pictures: bool,
}

impl Columns {
    fn of(self, kind: As) -> bool {
        match kind {
            As::Picture => self.pictures,
            As::Sound | As::Video => self.songs,
        }
    }

    /// What a column of these lacks of `it`, when it shows anything of it.
    fn want(self, it: &Item) -> Option<Want> {
        match want_of(it) {
            Some(w) => self.songs.then_some(w),
            None => picture_of(it).filter(|_| self.pictures),
        }
    }
}

/// Reads files' details: [`reprisefs::media::probe`], or a stand-in under test.
type ProbeFn = dyn Fn(&[(&Path, bool)], &AtomicBool) -> Vec<Probe> + Send + Sync;

impl Default for MediaProbes {
    fn default() -> MediaProbes {
        MediaProbes {
            known: HashMap::new(),
            stale: HashSet::new(),
            wanted: None,
            generation: Arc::default(),
            running: false,
            halt: None,
            later: HashMap::new(),
            near: VecDeque::new(),
            near_for: None,
            rest: VecDeque::new(),
            rest_for: None,
            again: VecDeque::new(),
            listing: 0,
            rows: 0,
            cache: None,
            folders: HashSet::new(),
            unloaded: Vec::new(),
            unsorted: false,
            sorted_at: Instant::now(),
            settle: SETTLE,
            retry: RETRY,
            resort_every: RESORT_EVERY,
            keep: KEEP,
            probe: Arc::new(|files: &[(&Path, bool)], stop: &AtomicBool| {
                reprisefs::media::probe(files, stop)
            }),
            #[cfg(test)]
            resorts: 0,
        }
    }
}

impl MediaProbes {
    /// Keeps answers on disk too when `kept`.
    pub(crate) fn new(kept: bool) -> MediaProbes {
        let mut probes = MediaProbes::default();
        probes.cache = (kept.then(MediaCache::system).flatten()).map(Arc::new);
        probes
    }

    /// `it`'s details, if they were read at its current size and date.
    pub(crate) fn of(&self, it: &Item) -> Option<&Media> {
        let (at, media) = self.known.get(&it.path)?;
        (*at == stamp(it)).then_some(media.as_ref()).flatten()
    }

    #[cfg(test)]
    pub(crate) fn put(&mut self, it: &Item, media: Media) {
        (self.known).insert(it.path.clone(), (stamp(it), Some(media)));
    }

    /// Keeps what [`read_picture`] read of `it`, unless it ran out of time, and gives its facts.
    pub(crate) fn picture_read(&mut self, it: &Item, read: Probe) -> Option<Media> {
        let media = match read {
            Probe::Read(m) => Some(m),
            Probe::Nothing => None,
            Probe::Later | Probe::Alone | Probe::Skipped => return None,
        };
        self.stale.remove(&it.path);
        (self.known).insert(it.path.clone(), (stamp(it), media.clone()));
        media
    }

    /// Whether `it` is a sound or video file with no answer at its size and date that this
    /// listing still means to read.
    pub(crate) fn unread(&self, it: &Item) -> bool {
        want_of(it).is_some_and(|w| self.outstanding(&w))
    }

    /// [`MediaProbes::unread`] of a picture.
    pub(crate) fn unread_picture(&self, it: &Item) -> bool {
        picture_of(it).is_some_and(|w| self.outstanding(&w))
    }

    fn outstanding(&self, w: &Want) -> bool {
        (self.known.get(&w.path)).is_none_or(|(at, _)| *at != w.stamp)
            && self.later.get(&w.path).is_none_or(|&n| n < 2)
    }

    fn knows(&self, w: &Want) -> bool {
        !self.stale.contains(&w.path)
            && (self.known.get(&w.path)).is_some_and(|(at, _)| *at == w.stamp)
    }

    /// Whether `w` is still worth asking for in this listing: not read, and not given up on.
    fn lacks(&self, w: &Want) -> bool {
        !self.knows(w) && self.later.get(&w.path).is_none_or(|&n| n < 2)
    }

    /// [`MediaProbes::lacks`] of a file not asked for in vain yet; one that was is in `again`.
    fn fresh(&self, w: &Want) -> bool {
        !self.knows(w) && !self.later.contains_key(&w.path)
    }

    /// The next file to read for a column: of the kind of `first`, the batch's first, pictures
    /// apart from the rest, and alone in its batch when marked so.
    fn next(&mut self, first: Option<&Want>) -> Option<(Want, bool)> {
        let picture = |w: &Want| w.kind == As::Picture;
        let fits = |w: &Want| first.is_none_or(|f| picture(f) == picture(w));
        while let Some(w) = self.near.pop_front_if(|w| fits(w)) {
            if self.fresh(&w) {
                return Some((w, false));
            }
        }
        while self.near.is_empty()
            && let Some(w) = self.rest.pop_front_if(|w| fits(w))
        {
            if self.fresh(&w) {
                return Some((w, false));
            }
        }
        if !self.near.is_empty() || !self.rest.is_empty() {
            return None;
        }
        (self.again).pop_front_if(|(w, alone)| fits(w) && !(*alone && first.is_some()))
    }

    /// Has the answers on disk for the folder of `w` read before the next batch, once.
    fn load_folder_of(&mut self, w: &Want) {
        if w.kind != As::Picture
            && self.cache.is_some()
            && let Some(folder) = w.path.parent()
            && !self.folders.contains(folder)
        {
            self.folders.insert(folder.to_path_buf());
            self.unloaded.push(folder.to_path_buf());
        }
    }

    /// Forgets the files asked for once in vain, for a column to ask for them afresh; the
    /// selection's own retry stands.
    fn drop_retries(&mut self) {
        self.again.clear();
        let wanted = self.wanted.as_ref().map(|w| &w.path);
        (self.later).retain(|path, n| *n > 1 || Some(path) == wanted);
    }

    /// The listing's rows changed or moved.
    pub(crate) fn rows_moved(&mut self) {
        self.rows += 1;
    }

    /// A listing of `items` replaces the last. Past [`KEEP`] answers, every answer for a file
    /// outside it is dropped at once, and its folder's are taken from the disk again when wanted. A listing of another place stops the running batch; one of
    /// the same place lets it finish, as a folder being written to relists every second and its
    /// answers are checked against the files' stamps as they land.
    pub(crate) fn relisted(&mut self, items: &[Item], same_place: bool) {
        self.listing += 1;
        if !same_place {
            self.stop_batch();
        }
        self.later.clear();
        self.again.clear();
        if self.known.len() > self.keep {
            let now: HashSet<&Path> = items.iter().map(|it| it.path.as_path()).collect();
            let folders = &mut self.folders;
            (self.known).retain(|path, _| {
                let listed = now.contains(path.as_path());
                if !listed && let Some(folder) = path.parent() {
                    folders.remove(folder);
                }
                listed
            });
            (self.stale).retain(|path| now.contains(path.as_path()));
        }
    }

    /// Stops the column batch that is out; it lands with the answers it has.
    fn stop_batch(&self) {
        if let Some(halt) = &self.halt {
            halt.store(true, Ordering::Relaxed);
        }
    }

    /// Marks the answers for `items` stale: they stay shown, and the next listing reads them anew.
    pub(crate) fn stale(&mut self, items: &[Item]) {
        (self.stale).extend(items.iter().map(|it| it.path.clone()));
    }
}

impl Drop for MediaProbes {
    fn drop(&mut self) {
        self.stop_batch();
    }
}

impl Explorer {
    /// Whether a details pane shows the selection's details: the task pane's Details, or the
    /// shell's details pane.
    fn details_shown(&self, ctx: &Ctx) -> bool {
        match self.shell_on {
            true => self.settings.details_pane,
            false => self.layout(ctx).tasks.is_some(),
        }
    }

    /// Asks for the details of item `sel`, the single selection, when it is a sound or video
    /// file not read yet; None stops asking. Then queues the files a column lacks. An answer
    /// fills the item's song cells and rebuilds the panes when it is the selection's.
    pub(crate) fn read_media(&mut self, sel: Option<usize>, ctx: &Ctx) {
        let want = (sel.and_then(|i| self.items.get(i)))
            .and_then(want_of)
            .filter(|w| self.media.lacks(w) && self.details_shown(ctx));
        if want != self.media.wanted {
            self.media.generation.fetch_add(1, Ordering::Relaxed);
            let left = std::mem::replace(&mut self.media.wanted, want.clone());
            // Asked for once in vain: its second time is a column's now.
            if let Some(left) = left.filter(|w| self.media.later.get(&w.path) == Some(&1)) {
                self.media.again.push_back((left, true));
            }
            if let Some(want) = want {
                self.media.load_folder_of(&want);
                if self.media.running {
                    self.media.stop_batch();
                } else if !self.load_kept(ctx) {
                    self.start_probe(vec![want], Some(self.media.settle), ctx);
                }
            }
        }
        self.read_song_cells(ctx);
    }

    /// Reads, a batch at a time, the files a song or picture column lacks near the view, which
    /// every frame follows, and all of them for a sort by the column; the column hidden, or the
    /// view leaving Details and that sort, stops it.
    pub(crate) fn read_song_cells(&mut self, ctx: &Ctx) {
        if self.closing {
            return;
        }
        self.queue_song_cells(ctx);
        self.next_column_probe(ctx);
    }

    /// The columns Details shows or the view sorts by.
    fn columns_wanted(&self) -> Columns {
        let shown = |of: &[Field]| {
            self.sorted_by(of)
                || (self.sv.mode == Mode::Details && self.sv.fields.iter().any(|f| of.contains(f)))
        };
        Columns {
            songs: shown(&SONG_FIELDS),
            pictures: shown(&PICTURE_FIELDS),
        }
    }

    fn sorted_by(&self, of: &[Field]) -> bool {
        let sorted = (self.sv.sort).and_then(|(col, _)| self.sv.fields.get(col));
        sorted.is_some_and(|f| of.contains(f))
    }

    /// Queues the files on and near the view that [`Self::columns_wanted`] lack, anew as the rows,
    /// the view or the columns change, and the others while the view sorts by one of these.
    fn queue_song_cells(&mut self, ctx: &Ctx) {
        let columns = self.columns_wanted();
        if columns == Columns::default() {
            self.media.near_for = None;
            self.media.near.clear();
            self.media.rest_for = None;
            self.media.rest.clear();
            self.media.drop_retries();
            return;
        }
        let lay = self.view_layout(self.layout(ctx).view, ctx);
        let follows = |(rows, of, at): &(u64, Columns, Rc<shellview::Layout>)| {
            (*rows, *of) == (self.media.rows, columns) && Rc::ptr_eq(at, &lay)
        };
        if !self.media.near_for.as_ref().is_some_and(follows) {
            let near: VecDeque<Want> = (shellview::near_view(&lay).into_iter())
                .filter_map(|i| columns.want(self.items.get(i)?))
                .filter(|w| self.media.fresh(w))
                .collect();
            near.iter().for_each(|w| self.media.load_folder_of(w));
            self.media.near = near;
            self.media.near_for = Some((self.media.rows, columns, lay));
        }
        let sorted = Columns {
            songs: self.sorted_by(&SONG_FIELDS),
            pictures: self.sorted_by(&PICTURE_FIELDS),
        };
        let rest_for = Some((self.media.listing, sorted));
        if self.media.rest_for != rest_for {
            self.media.rest_for = rest_for;
            self.media.sorted_at = Instant::now();
            let rest: VecDeque<Want> = (self.items.iter())
                .filter_map(|it| sorted.want(it))
                .filter(|w| self.media.fresh(w))
                .collect();
            rest.iter().for_each(|w| self.media.load_folder_of(w));
            self.media.rest = rest;
        }
    }

    /// Reads the answers on disk for the folders not asked for yet; false when there are none.
    fn load_kept(&mut self, ctx: &Ctx) -> bool {
        let folders = std::mem::take(&mut self.media.unloaded);
        let Some(cache) = (self.media.cache.clone()).filter(|_| !folders.is_empty()) else {
            return false;
        };
        self.media.running = true;
        self.spawn_read_job(ctx, move || {
            let root = cache.root().to_path_buf();
            let started = Instant::now();
            let load = move || {
                // Folders past the time a read has go without: their files are read anew.
                Ok((folders.into_iter())
                    .take_while(|_| started.elapsed() < WITHIN / 2)
                    .map(|folder| (cache.load(&folder), folder))
                    .collect())
            };
            let kept = named_read(&root, load).unwrap_or_default();
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| ex.kept_landed(kept, ctx))
        });
        true
    }

    /// Takes the answers on disk for whole `folders`, but for files this window has read, and goes
    /// on to the first probe.
    fn kept_landed(&mut self, folders: Vec<(Kept, PathBuf)>, ctx: &mut Ctx) -> Reply {
        self.media.running = false;
        let mut taken = HashSet::new();
        for (kept, folder) in folders {
            for (name, (at, media)) in kept {
                let path = folder.join(name);
                (self.media.known).entry(path).or_insert((at, Some(media)));
            }
            taken.insert(folder);
        }
        let rows: Vec<usize> = (self.items.iter().enumerate())
            .filter(|(_, it)| it.path.parent().is_some_and(|p| taken.contains(p)))
            .filter(|(_, it)| want_of(it).is_some() && self.media.of(it).is_some())
            .map(|(i, _)| i)
            .collect();
        self.media.unsorted |= !rows.is_empty() && self.sorted_by(&SONG_FIELDS);
        match self.media.wanted.clone() {
            Some(next) if !self.media.knows(&next) => {
                self.start_probe(vec![next], Some(self.media.settle), ctx);
            }
            _ => self.read_song_cells(ctx),
        }
        self.show_answers(rows, ctx)
    }

    /// Starts the next batch while nothing runs: up to [`BATCH`] queued files, or [`PICTURES`],
    /// still listed and unread, after the answers on disk for their folders.
    fn next_column_probe(&mut self, ctx: &Ctx) {
        if self.media.running || self.load_kept(ctx) {
            return;
        }
        let mut batch: Vec<Want> = Vec::new();
        let mut rows = HashSet::new();
        let most = |batch: &[Want]| match batch.first() {
            Some(w) if w.kind == As::Picture => PICTURES,
            _ => BATCH,
        };
        while batch.len() < most(&batch)
            && let Some((w, alone)) = self.media.next(batch.first())
        {
            if let Some(i) = self.listed(&w)
                && self.media.lacks(&w)
                && rows.insert(i)
            {
                batch.push(w);
                if alone {
                    break;
                }
            }
        }
        if !batch.is_empty() {
            self.start_probe(batch, None, ctx);
        }
    }

    /// Where the listing holds `w`'s file at the size and date it was asked at.
    fn listed(&self, w: &Want) -> Option<usize> {
        let i = self.index_of(&w.path)?;
        let it = self.items.get(i)?;
        (it.path == w.path && stamp(it) == w.stamp).then_some(i)
    }

    /// Probes `wants` on a listing thread: the selection's after `settle`, skipped when the
    /// selection moved on meanwhile; a column's batch (`settle` None) at once, until
    /// [`MediaProbes::stop_batch`]. What `ffprobe` read is kept on disk.
    fn start_probe(&mut self, wants: Vec<Want>, settle: Option<Duration>, ctx: &Ctx) {
        self.media.running = true;
        let halt = Arc::new(AtomicBool::new(false));
        self.media.halt = settle.is_none().then(|| halt.clone());
        let generation = self.media.generation.clone();
        let asked = generation.load(Ordering::Relaxed);
        let probe = self.media.probe.clone();
        let cache = self.media.cache.clone();
        self.spawn_read_job(ctx, move || {
            if let Some(settle) = settle {
                std::thread::sleep(settle);
            }
            let got =
                (settle.is_none() || generation.load(Ordering::Relaxed) == asked).then(|| {
                    if wants.iter().all(|w| w.kind == As::Picture) {
                        return read_pictures(&wants, &halt);
                    }
                    let files: Vec<(&Path, bool)> = (wants.iter())
                        .map(|w| (w.path.as_path(), w.kind == As::Sound))
                        .collect();
                    let got = probe(&files, &halt);
                    if let Some(cache) = cache {
                        keep(cache, &wants, &got);
                    }
                    got
                });
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| ex.media_landed(wants, got, ctx))
        });
    }

    /// The answers for `wants`, in order and maybe fewer: None when the selection moved on before
    /// it was probed. The files a column batch did not reach are queued again. An answer for a file
    /// since changed or gone is dropped; then the probe the selection wants now starts. A busy
    /// slot or a timeout asks once more, the selection's after [`RETRY`] and a column's after the
    /// rest of the queue; a second one gives the file up until the next listing.
    fn media_landed(&mut self, wants: Vec<Want>, got: Option<Vec<Probe>>, ctx: &mut Ctx) -> Reply {
        self.media.running = false;
        let column = self.media.halt.take().is_some();
        let mut got = got.unwrap_or_default();
        got.resize(wants.len(), Probe::Skipped);
        if column && got.contains(&Probe::Skipped) {
            // The view's own are found again as it is looked at anew.
            self.media.near_for = None;
            let sorted = self.media.rest_for.map(|(_, by)| by).unwrap_or_default();
            for (w, _) in (wants.iter().zip(&got).rev()).filter(|(_, p)| **p == Probe::Skipped) {
                if sorted.of(w.kind) {
                    self.media.rest.push_front(w.clone());
                }
            }
        }
        let mut shown = Vec::new();
        for (want, probe) in wants.iter().zip(&got) {
            let row = self.listed(want);
            let read = match probe {
                Probe::Read(m) => Some(Some(m.clone())),
                Probe::Nothing => Some(None),
                Probe::Later | Probe::Alone | Probe::Skipped => None,
            };
            if let Some((row, media)) = row.zip(read) {
                // One without facts too: it leaves the files not read yet.
                self.media.unsorted |=
                    self.sorted_by(&SONG_FIELDS) || self.sorted_by(&PICTURE_FIELDS);
                if media.is_some() {
                    shown.push(row);
                }
                self.media.stale.remove(&want.path);
                (self.media.known).insert(want.path.clone(), (want.stamp, media));
            }
            if matches!(probe, Probe::Later | Probe::Alone) && row.is_some() {
                let n = self.media.later.entry(want.path.clone()).or_default();
                *n += 1;
                if *n == 1 && self.media.wanted.as_ref() != Some(want) {
                    let alone = *probe == Probe::Alone;
                    self.media.again.push_back((want.clone(), alone));
                }
            }
        }
        if let Some(next) = self.media.wanted.clone()
            && !self.media.knows(&next)
        {
            match wants.iter().zip(&got).find(|(w, _)| **w == next) {
                None | Some((_, Probe::Skipped)) => {
                    self.start_probe(vec![next], Some(self.media.settle), ctx);
                }
                Some((_, Probe::Later | Probe::Alone))
                    if self.media.lacks(&next) && self.listed(&next).is_some() =>
                {
                    self.start_probe(vec![next], Some(self.media.retry), ctx);
                }
                Some(_) => self.media.wanted = None,
            }
        }
        self.read_song_cells(ctx);
        self.show_answers(shown, ctx)
    }

    /// Fills the cells of the items at `shown`, whose answers landed, and takes the answers into a
    /// sort by their column once the last or [`RESORT_EVERY`] is in.
    fn show_answers(&mut self, shown: Vec<usize>, ctx: &mut Ctx) -> Reply {
        let mut reply = Reply::none();
        let is_12h = reprisefs::locale::is_12h();
        for &i in &shown {
            reply = Reply::redraw();
            let media = self.items.get(i).and_then(|it| self.media.of(it));
            if let Some(e) = self.sv.entries.get_mut(i) {
                song_cells(e, media);
                picture_cells(e, media, is_12h);
            }
        }
        if (self.sv.selection.single()).is_some_and(|i| shown.contains(&i)) {
            self.sync_details(ctx);
            self.build_taskpane(ctx);
        }
        let drained = !self.media.running
            && self.media.near.is_empty()
            && self.media.rest.is_empty()
            && self.media.again.is_empty();
        if self.media.unsorted
            && !self.holds_pointer()
            && (drained || self.media.sorted_at.elapsed() >= self.media.resort_every)
        {
            self.resort_songs();
            reply = Reply::redraw();
        }
        reply
    }

    /// Takes the answers a held pointer kept out of the order, once it lets go: a marquee and a
    /// Shift anchor hold row numbers.
    pub(crate) fn take_held_resort(&mut self) {
        if self.media.unsorted && !self.holds_pointer() {
            self.resort_songs();
        }
    }

    fn resort_songs(&mut self) {
        self.media.unsorted = false;
        self.media.sorted_at = Instant::now();
        #[cfg(test)]
        {
            self.media.resorts += 1;
        }
        self.resort();
    }
}

/// Keeps on `cache`'s disk what `ffprobe` read of `wants`, but for files it may not hold anything of
/// ([`MediaCache::may_keep`]), for as long as [`named_read`] waits.
fn keep(cache: Arc<MediaCache>, wants: &[Want], got: &[Probe]) {
    let mut folders: HashMap<&Path, Vec<(PathBuf, Stamp, Media)>> = HashMap::new();
    for (w, probe) in wants.iter().zip(got) {
        if let (Probe::Read(media), Some(folder)) = (probe, w.path.parent()) {
            let songs = folders.entry(folder).or_default();
            songs.push((w.path.clone(), w.stamp, media.clone()));
        }
    }
    // Asked under the songs' own mount, so that one which does not answer blocks no read of the
    // cache's.
    let read: Vec<(PathBuf, Stamp, Media)> = (folders.into_iter())
        .flat_map(|(folder, mut songs)| {
            let cache = cache.clone();
            let kept = named_read(folder, move || {
                songs.retain(|(path, ..)| cache.may_keep(path));
                Ok(songs)
            });
            kept.unwrap_or_default()
        })
        .collect();
    if read.is_empty() {
        return;
    }
    let root = cache.root().to_path_buf();
    let kept = named_read(&root, move || {
        let answers: Vec<(&Path, Stamp, &Media)> = (read.iter())
            .map(|(path, at, media)| (path.as_path(), *at, media))
            .collect();
        cache.keep(&answers)
    });
    if let Err(e) = kept {
        log::debug!("media: answers not kept in {}: {e}", root.display());
    }
}

/// What reading `it` asks for, when it is a sound or video file.
fn want_of(it: &Item) -> Option<Want> {
    let mime = it.mime.as_deref().filter(|_| !it.is_dir)?;
    let audio = reprisefs::media::is_audio(mime);
    (audio || reprisefs::media::is_video(mime)).then(|| Want {
        path: it.path.clone(),
        kind: if audio { As::Sound } else { As::Video },
        stamp: stamp(it),
    })
}

/// What reading `it` for a picture column asks for, when it is a picture.
fn picture_of(it: &Item) -> Option<Want> {
    it.is_image().then(|| Want {
        path: it.path.clone(),
        kind: As::Picture,
        stamp: stamp(it),
    })
}

/// Each picture's facts, read without decoding it, up to the first asked for once `halt` is set or
/// [`PICTURES_FOR`] has passed. One that misses [`named_read`]'s deadline is asked again later.
fn read_pictures(wants: &[Want], halt: &AtomicBool) -> Vec<Probe> {
    let started = Instant::now();
    (wants.iter())
        .take_while(|_| !halt.load(Ordering::Relaxed) && started.elapsed() < PICTURES_FOR)
        .map(|w| read_picture(&w.path))
        .collect()
}

pub(crate) fn read_picture(path: &Path) -> Probe {
    let at = path.to_path_buf();
    match named_read(path, move || Ok(reprisefs::media::picture(&at))) {
        Ok(media) => media.map_or(Probe::Nothing, Probe::Read),
        Err(_) => Probe::Later,
    }
}

/// Fills `e`'s Track, Title, Artist, Album and Length cells from `media`, blank where it has none.
pub(crate) fn song_cells(e: &mut Entry, media: Option<&Media>) {
    let tag = |t: Option<&String>| t.cloned().unwrap_or_default();
    e.track = (media.and_then(|m| m.track))
        .map(|n| tr!("details-pane-track-value", track = n))
        .unwrap_or_default();
    e.title = tag(media.and_then(|m| m.title.as_ref()));
    e.artist = tag(media.and_then(|m| m.artist.as_ref()));
    e.album = tag(media.and_then(|m| m.album.as_ref()));
    e.length = (media.and_then(|m| m.length))
        .map(reprisefs::media::clock)
        .unwrap_or_default();
}

/// Fills `e`'s Date Taken and Dimensions cells from `media`, blank where it has none.
pub(crate) fn picture_cells(e: &mut Entry, media: Option<&Media>, is_12h: bool) {
    e.taken = (media.and_then(|m| m.taken))
        .map(|t| reprisefs::listing::date_text(t, is_12h))
        .unwrap_or_default();
    e.dimensions = (media.and_then(|m| m.dimensions))
        .map(dimensions_text)
        .unwrap_or_default();
}

pub(crate) fn dimensions_text((w, h): (u32, u32)) -> String {
    tr!("details-pane-dimensions-value", w = w, h = h)
}

/// `field`'s sort key for a read picture: Date Taken, or Dimensions by the pixel count, then the
/// width. Files without one, or not read, sort first.
pub(crate) fn picture_key(field: Field, media: Option<&Media>) -> SongKey {
    match field {
        Field::Taken => SongKey::Taken(media.and_then(|m| m.taken)),
        _ => SongKey::Pixels(media.and_then(Media::pixels)),
    }
}

/// `field`'s sort key for a probed file: a song's track, its title, artist or album as names sort
/// ([`folded_key`], so case and accent twins tie and fall to the track, then the name), the
/// album then by track, its length; files not read sort as blank. None for any other field.
pub(crate) fn song_key(field: Field, media: Option<&Media>) -> Option<SongKey> {
    let text = |t: Option<&String>| folded_key(t.map_or("", String::as_str));
    Some(match field {
        Field::Track => SongKey::Track(media.and_then(|m| m.track)),
        Field::Title => SongKey::Text(text(media.and_then(|m| m.title.as_ref()))),
        Field::Artist => SongKey::Text(text(media.and_then(|m| m.artist.as_ref()))),
        Field::Album => SongKey::Album(
            text(media.and_then(|m| m.album.as_ref())),
            media.and_then(|m| m.track),
        ),
        Field::Length => SongKey::Length(media.and_then(|m| m.length)),
        _ => return None,
    })
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SongKey {
    Track(Option<u32>),
    Text(NaturalKey),
    Album(NaturalKey, Option<u32>),
    Length(Option<Duration>),
    Taken(Option<i64>),
    Pixels(Option<(u64, u32)>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::place::Place;
    use crate::tests::{test_ctx, test_explorer};
    use reprisekit::controls::shellview;
    use std::sync::Mutex;

    fn song() -> Media {
        Media {
            length: Some(Duration::from_secs(3)),
            title: Some("Song".into()),
            ..Media::default()
        }
    }

    /// A batch stand-in answering each file with `f`.
    fn each(f: impl Fn(&Path, bool) -> Probe + Send + Sync + 'static) -> Arc<ProbeFn> {
        Arc::new(move |files: &[(&Path, bool)], _: &AtomicBool| {
            files.iter().map(|(p, a)| f(p, *a)).collect()
        })
    }

    #[test]
    fn a_song_that_may_not_be_kept_leaves_nothing_in_the_cache_folder() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let cache = Arc::new(MediaCache::at(dir.path().join("cache")));
        // A file that is gone may be on a drive that was locked.
        let (gone, here) = (dir.path().join("gone.mp3"), dir.path().join("here.mp3"));
        std::fs::write(&here, "x").expect("write");
        let want = |path: &Path| Want {
            path: path.to_path_buf(),
            kind: As::Sound,
            stamp: (1, Some(1), None),
        };
        keep(cache.clone(), &[want(&gone)], &[Probe::Read(song())]);
        assert!(!cache.root().exists());
        let wants = [want(&gone), want(&here)];
        keep(
            cache.clone(),
            &wants,
            &[Probe::Read(song()), Probe::Read(song())],
        );
        let kept = cache.load(dir.path());
        let names: Vec<_> = kept.keys().collect();
        assert_eq!(names, ["here.mp3"]);
    }

    /// An Explorer showing the task pane in a folder of `names`, whose probes answer [`song`] at once after a short
    /// settle and are listed in the returned paths.
    fn explorer(names: &[&str]) -> (tempfile::TempDir, Explorer, Ctx, Arc<Mutex<Vec<String>>>) {
        let mut ctx = test_ctx();
        let dir = tempfile::tempdir().expect("a temp dir");
        for name in names {
            std::fs::write(dir.path().join(name), name).expect("write");
        }
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.settings.folders = false;
        let probed = Arc::new(Mutex::new(Vec::new()));
        let seen = probed.clone();
        ex.media.settle = Duration::from_millis(100);
        ex.media.probe = each(move |path: &Path, _| {
            let name = path.file_name().expect("a name").to_string_lossy();
            seen.lock().unwrap().push(name.into_owned());
            Probe::Read(song())
        });
        (dir, ex, ctx, probed)
    }

    /// Selects `name` as a sound file; a test listing reads no types.
    fn select(ex: &mut Explorer, ctx: &mut Ctx, name: &str) {
        let i = (ex.items.iter().position(|it| it.name == name)).expect("listed");
        ex.items[i].mime = Some("audio/mpeg".into());
        ex.sv.selection.set_only(Some(i));
        ex.build_taskpane(ctx);
    }

    fn details_of(ex: &Explorer, name: &str) -> Option<Media> {
        let it = (ex.items.iter().find(|it| it.name == name)).expect("listed");
        ex.media.of(it).cloned()
    }

    #[test]
    fn a_run_of_selection_changes_probes_only_the_file_it_stops_on() {
        let (_dir, mut ex, mut ctx, probed) = explorer(&["a.mp3", "b.mp3", "c.mp3", "d.mp3"]);
        for name in ["a.mp3", "b.mp3", "c.mp3", "d.mp3"] {
            select(&mut ex, &mut ctx, name);
        }
        ex.finish_puts(&mut ctx);
        assert_eq!(*probed.lock().unwrap(), ["d.mp3"]);
        assert_eq!(details_of(&ex, "d.mp3"), Some(song()));
    }

    #[test]
    fn nothing_is_probed_while_the_folders_bar_hides_the_task_pane() {
        let (_dir, mut ex, mut ctx, probed) = explorer(&["a.mp3"]);
        ex.settings.folders = true;
        select(&mut ex, &mut ctx, "a.mp3");
        ex.finish_puts(&mut ctx);
        assert!(probed.lock().unwrap().is_empty());
    }

    #[test]
    fn widening_the_window_until_the_task_pane_shows_probes_the_selection() {
        let (_dir, mut ex, mut ctx, probed) = explorer(&["a.mp3"]);
        ctx.size = (300, 573);
        select(&mut ex, &mut ctx, "a.mp3");
        ex.finish_puts(&mut ctx);
        assert!(probed.lock().unwrap().is_empty(), "no task pane at 300 px");
        ctx.size = (792, 573);
        let _ = ex.event(repriseapp::MAIN, repriseapp::Event::Resized, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(*probed.lock().unwrap(), ["a.mp3"]);
        assert_eq!(details_of(&ex, "a.mp3"), Some(song()));
    }

    #[test]
    fn a_busy_probe_is_asked_once_more_then_again_only_in_the_next_listing() {
        let (_dir, mut ex, mut ctx, _probed) = explorer(&["a.mp3"]);
        let asked = Arc::new(AtomicU64::new(0));
        let count = asked.clone();
        ex.media.retry = Duration::from_millis(100);
        ex.media.probe = each(
            move |_: &Path, _| match count.fetch_add(1, Ordering::Relaxed) {
                0..3 => Probe::Later,
                _ => Probe::Read(song()),
            },
        );
        select(&mut ex, &mut ctx, "a.mp3");
        ex.finish_puts(&mut ctx);
        assert_eq!(
            asked.load(Ordering::Relaxed),
            2,
            "the first ask and one retry"
        );
        assert_eq!(details_of(&ex, "a.mp3"), None);
        ex.build_taskpane(&mut ctx);
        let _ = ex.event(repriseapp::MAIN, repriseapp::Event::Resized, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(asked.load(Ordering::Relaxed), 2, "given up in this listing");
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        select(&mut ex, &mut ctx, "a.mp3");
        ex.finish_puts(&mut ctx);
        assert_eq!(asked.load(Ordering::Relaxed), 4);
        assert_eq!(details_of(&ex, "a.mp3"), Some(song()));
    }

    #[test]
    fn a_relisting_keeps_an_unchanged_files_details_and_reads_a_changed_one_again() {
        let (dir, mut ex, mut ctx, probed) = explorer(&["a.mp3", "b.mp3"]);
        for name in ["a.mp3", "b.mp3"] {
            select(&mut ex, &mut ctx, name);
            ex.finish_puts(&mut ctx);
        }
        std::fs::write(dir.path().join("b.mp3"), "longer than it was").expect("write");
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        assert_eq!(details_of(&ex, "a.mp3"), Some(song()), "kept");
        assert_eq!(details_of(&ex, "b.mp3"), None, "its size changed");
        for name in ["a.mp3", "b.mp3"] {
            select(&mut ex, &mut ctx, name);
            ex.finish_puts(&mut ctx);
        }
        assert_eq!(*probed.lock().unwrap(), ["a.mp3", "b.mp3", "b.mp3"]);
    }

    /// Track `n` of album `album` by The Band, `secs` long.
    fn track(album: &str, n: u32, secs: u64) -> Media {
        Media {
            length: Some(Duration::from_secs(secs)),
            title: Some(format!("Song {n}")),
            artist: Some("The Band".into()),
            album: Some(album.into()),
            track: Some(n),
            ..Media::default()
        }
    }

    /// [`explorer`] over a Music folder of `names`, the `.mp3` ones typed as sound, whose probes
    /// answer `b.mp3` as track 1 and `a.mp3` as track 2 of First Light, and nothing read of any other.
    fn music_folder(names: &[&str]) -> (tempfile::TempDir, Explorer, Ctx, Arc<Mutex<Vec<String>>>) {
        let (dir, mut ex, mut ctx, probed) = explorer(names);
        // A user-dirs read landing after the roots are set would put the session's back.
        crate::tests::wake_until(&mut ex, &mut ctx, |_| crate::place::user_dirs_landed());
        ex.land_specials();
        let seen = probed.clone();
        ex.media.probe = each(move |path: &Path, _| {
            let name = path.file_name().expect("a name").to_string_lossy();
            seen.lock().unwrap().push(name.to_string());
            match &*name {
                "a.mp3" => Probe::Read(track("First Light", 2, 61)),
                "b.mp3" => Probe::Read(track("First Light", 1, 205)),
                _ => Probe::Nothing,
            }
        });
        ex.roots.music = vec![dir.path().to_path_buf()];
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        for it in ex.items.iter_mut().filter(|it| it.name.ends_with(".mp3")) {
            it.mime = Some("audio/mpeg".into());
        }
        (dir, ex, ctx, probed)
    }

    /// A BMP header `w` by `h`: all a picture column reads of it.
    fn bmp(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"BM".to_vec();
        b.resize(14, 0);
        b.extend(40u32.to_le_bytes());
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.resize(54, 0);
        b
    }

    #[test]
    fn a_picture_folder_in_details_reads_each_pictures_size_and_sorts_by_its_pixels() {
        let (dir, mut ex, mut ctx, probed) = explorer(&["a.bmp", "b.bmp", "c.bmp", "song.mp3"]);
        crate::tests::wake_until(&mut ex, &mut ctx, |_| crate::place::user_dirs_landed());
        ex.land_specials();
        for (name, w, h) in [("a.bmp", 100, 90), ("b.bmp", 20, 10)] {
            std::fs::write(dir.path().join(name), bmp(w, h)).expect("write");
        }
        ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([
            "50:image/bmp:*.bmp\n",
            "50:audio/mpeg:*.mp3\n",
        ]));
        ex.roots.pictures = vec![dir.path().to_path_buf()];
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        ex.finish_puts(&mut ctx);
        let sizes = |ex: &Explorer| -> Vec<(String, String)> {
            let row = |e: &Entry| (e.name.clone(), e.dimensions.clone());
            ex.sv.entries.iter().map(row).collect()
        };
        let blank = |names: [&str; 4]| names.map(|n| (n.to_string(), String::new())).to_vec();
        assert_eq!(
            sizes(&ex),
            blank(["a.bmp", "b.bmp", "c.bmp", "song.mp3"]),
            "nothing is read until a column shows"
        );
        assert_eq!(ex.sv.fields[1..3], PICTURE_FIELDS);
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        let at = (ex.sv.fields.iter().position(|&f| f == Field::Dimensions)).expect("shown");
        ex.run(Command::Sort(at), &mut ctx);
        assert_eq!(
            sizes(&ex),
            [
                ("c.bmp", ""),
                ("song.mp3", ""),
                ("b.bmp", "20 x 10"),
                ("a.bmp", "100 x 90")
            ]
            .map(|(n, d)| (n.to_string(), d.to_string()))
        );
        assert!(probed.lock().unwrap().is_empty(), "no song is probed");
    }

    #[test]
    fn a_picture_read_without_facts_leaves_the_pictures_not_read_yet() {
        let (dir, mut ex, mut ctx, _probed) = explorer(&["a.bmp"]);
        crate::tests::wake_until(&mut ex, &mut ctx, |_| crate::place::user_dirs_landed());
        ex.land_specials();
        ex.globs = Arc::new(reprisefs::apps::MimeDb::parse(["50:image/bmp:*.bmp\n"]));
        ex.roots.pictures = vec![dir.path().to_path_buf()];
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        ex.run(Command::Mode(Mode::Icons), &mut ctx);
        ex.run(Command::ShowInGroups, &mut ctx);
        let at = (ex.sv.fields.iter().position(|&f| f == Field::Dimensions)).expect("offered");
        ex.run(Command::Sort(at), &mut ctx);
        ex.finish_puts(&mut ctx);
        let titles: Vec<&str> = ex.sv.groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Unknown dimensions"]);
    }

    /// [`music_folder`] in Details, its `.mp3` files typed as sound by every listing.
    fn typed_music_folder(
        names: &[&str],
    ) -> (tempfile::TempDir, Explorer, Ctx, Arc<Mutex<Vec<String>>>) {
        let (dir, mut ex, mut ctx, probed) = music_folder(names);
        ex.globs = Arc::new(reprisefs::apps::MimeDb::parse(["50:audio/mpeg:*.mp3\n"]));
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        ex.finish_puts(&mut ctx);
        (dir, ex, ctx, probed)
    }

    fn times(probed: &Mutex<Vec<String>>, name: &str) -> usize {
        probed.lock().unwrap().iter().filter(|n| *n == name).count()
    }

    #[test]
    fn songs_landing_in_a_folder_sorted_by_album_resort_it_once_as_the_reads_finish() {
        let names: Vec<String> = (1..=12).map(|n| format!("s{n:02}.mp3")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&names);
        ex.media.resort_every = Duration::from_secs(3600);
        ex.media.probe = each(|path: &Path, _| {
            let name = path.file_name().expect("a name").to_string_lossy();
            let n: u32 = name[1..3].parse().expect("numbered");
            Probe::Read(track("First Light", 13 - n, 60))
        });
        let album = (ex.sv.fields.iter().position(|&f| f == Field::Album)).expect("shown");
        ex.run(Command::Sort(album), &mut ctx);
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(ex.media.resorts, 1);
        let first: Vec<&str> = cells(&ex).iter().take(2).map(|c| c.0).collect();
        assert_eq!(first, ["s12.mp3", "s11.mp3"], "by track");
    }

    #[test]
    fn going_into_an_album_and_back_reads_no_song_again() {
        let (dir, mut ex, mut ctx, probed) = typed_music_folder(&["a.mp3", "b.mp3"]);
        assert_eq!(times(&probed, "a.mp3"), 1);
        let live = dir.path().join("Live");
        std::fs::create_dir(&live).expect("mkdir");
        std::fs::write(live.join("c.mp3"), "c").expect("write");
        crate::tests::navigate(&mut ex, &live.to_string_lossy(), &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        ex.finish_puts(&mut ctx);
        ex.run(Command::Back, &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        ex.finish_puts(&mut ctx);
        assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
        assert_eq!((times(&probed, "a.mp3"), times(&probed, "b.mp3")), (1, 1));
        assert_eq!(cells(&ex)[1].0, "a.mp3");
        assert_eq!(cells(&ex)[1].2, "First Light");
    }

    #[test]
    fn f5_reads_the_shown_songs_again_though_their_size_and_date_stayed() {
        let (_dir, mut ex, mut ctx, probed) = typed_music_folder(&["a.mp3", "b.mp3"]);
        assert_eq!(times(&probed, "a.mp3"), 1);
        let _ = ex.refresh_asked(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        ex.finish_puts(&mut ctx);
        assert_eq!((times(&probed, "a.mp3"), times(&probed, "b.mp3")), (2, 2));
    }

    #[test]
    fn after_f5_a_folder_sorted_by_album_keeps_its_order_and_cells_while_the_reads_run() {
        let (_dir, mut ex, mut ctx, probed) = typed_music_folder(&["a.mp3", "b.mp3"]);
        let album = (ex.sv.fields.iter().position(|&f| f == Field::Album)).expect("shown");
        ex.run(Command::Sort(album), &mut ctx);
        let by_track = [
            ("b.mp3", "The Band", "First Light", "3:25"),
            ("a.mp3", "The Band", "First Light", "1:01"),
        ];
        assert_eq!(cells(&ex), by_track);
        let _ = ex.refresh_asked(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        assert_eq!(
            cells(&ex),
            by_track,
            "the old answers show until the new land"
        );
        ex.finish_puts(&mut ctx);
        assert_eq!(cells(&ex), by_track);
        assert_eq!(times(&probed, "a.mp3"), 2);
    }

    #[test]
    fn a_column_read_that_times_out_is_asked_once_more_per_listing() {
        let (_dir, mut ex, mut ctx, probed) = typed_music_folder(&["a.mp3"]);
        let seen = probed.clone();
        ex.media.probe = each(move |path: &Path, _| {
            let name = path.file_name().expect("a name").to_string_lossy();
            seen.lock().unwrap().push(name.to_string());
            Probe::Later
        });
        ex.media.stale(&ex.items.clone());
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        ex.finish_puts(&mut ctx);
        assert_eq!(
            times(&probed, "a.mp3"),
            3,
            "one read, then the ask and its retry"
        );
        for _ in 0..3 {
            let _ = ex.event(repriseapp::MAIN, repriseapp::Event::Resized, &mut ctx);
            ex.build_taskpane(&mut ctx);
            ex.finish_puts(&mut ctx);
        }
        assert_eq!(times(&probed, "a.mp3"), 3);
    }

    /// Each batch's names, and whether it was stopped.
    type Batches = Arc<Mutex<Vec<(Vec<String>, bool)>>>;

    /// A stand-in that records each batch and reads each file as [`song`]; a file named `*hang*`
    /// answers Later, as one that runs out of time does. With `hold`, the first batch waits until
    /// it is stopped, then answers nothing, or until `hold` is set, then reads as the rest do.
    fn batches(ex: &mut Explorer, hold: Option<Arc<AtomicBool>>) -> Batches {
        let batches = Batches::default();
        let seen = batches.clone();
        let first = AtomicBool::new(true);
        ex.media.probe = Arc::new(move |files: &[(&Path, bool)], stop: &AtomicBool| {
            let names: Vec<String> = (files.iter())
                .map(|(p, _)| p.file_name().expect("a name").to_string_lossy().into())
                .collect();
            if let Some(hold) = hold
                .as_ref()
                .filter(|_| first.swap(false, Ordering::Relaxed))
            {
                let started = Instant::now();
                while !stop.load(Ordering::Relaxed)
                    && !hold.load(Ordering::Relaxed)
                    && started.elapsed() < Duration::from_secs(10)
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                if stop.load(Ordering::Relaxed) {
                    seen.lock().unwrap().push((names, true));
                    return Vec::new();
                }
            }
            let got = (names.iter())
                .map(|n| match n.contains("hang") {
                    true => Probe::Later,
                    false => Probe::Read(song()),
                })
                .collect();
            seen.lock().unwrap().push((names, false));
            got
        });
        batches
    }

    /// Shows Details and waits for its first column batch to be out.
    fn first_batch(ex: &mut Explorer, ctx: &mut Ctx) {
        ex.run(Command::Mode(Mode::Details), ctx);
        crate::tests::wake_until(ex, ctx, |ex| ex.media.halt.is_some());
    }

    fn numbered(n: usize) -> Vec<String> {
        (1..=n).map(|n| format!("s{n:02}.mp3")).collect()
    }

    fn names_of(batches: &Batches) -> Vec<Vec<String>> {
        batches
            .lock()
            .unwrap()
            .iter()
            .map(|(n, _)| n.clone())
            .collect()
    }

    #[test]
    fn a_music_folder_is_read_in_batches_of_at_most_the_cap_in_its_order() {
        let names = numbered(BATCH + 8);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&names);
        let batches = batches(&mut ex, None);
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(names_of(&batches), [&names[..BATCH], &names[BATCH..]]);
        assert!(cells(&ex).iter().all(|c| c.3 == "0:03"), "every song read");
    }

    #[test]
    fn a_song_that_runs_out_of_time_is_asked_once_more_after_the_rest() {
        let names = ["a.mp3", "b.mp3", "c_hang.mp3", "d.mp3", "e.mp3"];
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&names);
        let batches = batches(&mut ex, None);
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(names_of(&batches), [&names[..], &["c_hang.mp3"]]);
        let lengths: Vec<&str> = cells(&ex).iter().map(|c| c.3).collect();
        assert_eq!(lengths, ["0:03", "0:03", "", "0:03", "0:03"]);
    }

    #[test]
    fn leaving_a_folder_stops_its_running_batch_and_drops_the_rest() {
        let names = numbered(BATCH + 8);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (dir, mut ex, mut ctx, _probed) = music_folder(&names);
        let batches = batches(&mut ex, Some(Arc::default()));
        first_batch(&mut ex, &mut ctx);
        let live = dir.path().join("Live");
        std::fs::create_dir(&live).expect("mkdir");
        crate::tests::navigate(&mut ex, &live.to_string_lossy(), &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        ex.finish_puts(&mut ctx);
        assert_eq!(
            *batches.lock().unwrap(),
            [(names[..BATCH].iter().map(|n| n.to_string()).collect(), true)]
        );
    }

    #[test]
    fn a_relisting_of_the_same_folder_lets_its_running_batch_finish() {
        let names = numbered(BATCH + 8);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (dir, mut ex, mut ctx, _probed) = music_folder(&names);
        ex.globs = Arc::new(reprisefs::apps::MimeDb::parse(["50:audio/mpeg:*.mp3\n"]));
        let release = Arc::new(AtomicBool::new(false));
        let batches = batches(&mut ex, Some(release.clone()));
        first_batch(&mut ex, &mut ctx);
        std::fs::write(dir.path().join("new.txt"), "x").expect("write");
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
            ex.reading.is_none() && ex.items.iter().any(|it| it.name == "new.txt")
        });
        release.store(true, Ordering::Relaxed);
        ex.finish_puts(&mut ctx);
        let batches = batches.lock().unwrap();
        assert_eq!(
            batches[0],
            (
                names[..BATCH].iter().map(|n| n.to_string()).collect(),
                false
            )
        );
        assert_eq!(batches.len(), 2, "{batches:?}");
        let songs = cells(&ex).into_iter().filter(|c| c.0.ends_with(".mp3"));
        assert!(songs.map(|c| c.3).all(|l| l == "0:03"), "every song read");
    }

    #[test]
    fn selecting_a_song_stops_the_running_batch_and_reads_the_song_first() {
        let names = numbered(BATCH + 8);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&names);
        let batches = batches(&mut ex, Some(Arc::default()));
        first_batch(&mut ex, &mut ctx);
        select(&mut ex, &mut ctx, "s20.mp3");
        ex.finish_puts(&mut ctx);
        let batches = batches.lock().unwrap();
        assert_eq!(
            batches[0],
            (names[..BATCH].iter().map(|n| n.to_string()).collect(), true)
        );
        assert_eq!(batches[1], (vec!["s20.mp3".to_string()], false));
        assert_eq!(batches[2].0, names[..BATCH], "the stopped batch again");
        assert!(cells(&ex).iter().all(|c| c.3 == "0:03"), "every song read");
    }

    fn cells(ex: &Explorer) -> Vec<(&str, &str, &str, &str)> {
        (ex.sv.entries.iter())
            .map(|e| (&*e.name, &*e.artist, &*e.album, &*e.length))
            .collect()
    }

    #[test]
    fn a_music_folder_in_details_reads_each_song_into_its_columns_and_sorts_an_album_by_track() {
        let (_dir, mut ex, mut ctx, probed) =
            music_folder(&["a.mp3", "b.mp3", "c.mp3", "notes.txt"]);
        assert_eq!(
            ex.sv.fields,
            [
                Field::Name,
                Field::Artist,
                Field::Album,
                Field::Length,
                Field::Size,
                Field::Kind,
                Field::Modified
            ]
        );
        ex.finish_puts(&mut ctx);
        assert!(
            probed.lock().unwrap().is_empty(),
            "Tiles shows no song column"
        );
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(*probed.lock().unwrap(), ["a.mp3", "b.mp3", "c.mp3"]);
        assert_eq!(
            cells(&ex),
            [
                ("a.mp3", "The Band", "First Light", "1:01"),
                ("b.mp3", "The Band", "First Light", "3:25"),
                ("c.mp3", "", "", ""),
                ("notes.txt", "", "", ""),
            ]
        );
        let album = (ex.sv.fields.iter().position(|&f| f == Field::Album)).expect("shown");
        ex.run(Command::Sort(album), &mut ctx);
        let names: Vec<&str> = cells(&ex).iter().map(|c| c.0).collect();
        assert_eq!(
            names,
            ["c.mp3", "notes.txt", "b.mp3", "a.mp3"],
            "blank first, then by track"
        );
        ex.run(Command::ToggleColumn(Field::Album), &mut ctx);
        ex.run(Command::ToggleColumn(Field::Artist), &mut ctx);
        ex.run(Command::ToggleColumn(Field::Length), &mut ctx);
        ex.finish_puts(&mut ctx);
        ex.media.known.clear();
        ex.run(Command::Mode(Mode::List), &mut ctx);
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(probed.lock().unwrap().len(), 3, "no song column shows");
    }

    #[test]
    fn a_music_folder_puts_its_songs_in_track_or_title_order_once_the_column_is_picked() {
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&["a.mp3", "b.mp3", "c.mp3"]);
        ex.media.probe = each(|path: &Path, _| {
            let name = path.file_name().expect("a name").to_string_lossy();
            Probe::Read(match &*name {
                "a.mp3" => track("First Light", 10, 60),
                "b.mp3" => track("First Light", 9, 60),
                _ => Media {
                    title: Some("Another".into()),
                    track: None,
                    ..track("First Light", 1, 60)
                },
            })
        });
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        for (field, order) in [
            (
                Field::Track,
                [("c.mp3", ""), ("b.mp3", "9"), ("a.mp3", "10")],
            ),
            (
                Field::Title,
                [
                    ("c.mp3", "Another"),
                    ("b.mp3", "Song 9"),
                    ("a.mp3", "Song 10"),
                ],
            ),
        ] {
            assert!(!ex.sv.fields.contains(&field), "{field:?} shows unasked");
            ex.run(Command::ToggleColumn(field), &mut ctx);
            let col = (ex.sv.fields.iter().position(|&f| f == field)).expect("shown");
            assert!(ex.menu_state().sort_cols.contains(&Some(col)));
            ex.run(Command::Sort(col), &mut ctx);
            let cell = |e: &Entry| match field {
                Field::Track => e.track.clone(),
                _ => e.title.clone(),
            };
            let got: Vec<(String, String)> = (ex.sv.entries.iter())
                .map(|e| (e.name.clone(), cell(e)))
                .collect();
            assert_eq!(got, order.map(|(n, c)| (n.to_string(), c.to_string())));
        }
    }

    #[test]
    fn a_videos_folder_in_details_fills_and_sorts_by_its_length_column() {
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&["a.mp3", "b.mp3"]);
        for it in &mut ex.items {
            it.mime = Some("video/mp4".into());
        }
        ex.roots.videos = std::mem::take(&mut ex.roots.music);
        ex.settings.plays = crate::pane::Plays::of(&ex.roots, &ex.place);
        ex.set_columns(&ex.place.clone());
        assert_eq!(
            ex.sv.fields,
            [
                Field::Name,
                Field::Length,
                Field::Size,
                Field::Kind,
                Field::Modified
            ]
        );
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        let lengths = |ex: &Explorer| -> Vec<_> {
            (ex.sv.entries.iter())
                .map(|e| (e.name.clone(), e.length.clone()))
                .collect()
        };
        let [a, b] =
            [("a.mp3", "1:01"), ("b.mp3", "3:25")].map(|(n, l)| (n.to_string(), l.to_string()));
        assert_eq!(lengths(&ex), [a.clone(), b.clone()]);
        ex.run(Command::Sort(1), &mut ctx);
        ex.run(Command::Sort(1), &mut ctx);
        assert_eq!(lengths(&ex), [b, a], "longest first");
    }

    #[test]
    fn artist_and_album_sort_their_numbers_by_value_as_names_do() {
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&["a.mp3", "b.mp3", "c.mp3"]);
        ex.media.probe = each(|path: &Path, _| {
            let name = path.file_name().expect("a name").to_string_lossy();
            let (artist, album) = match &*name {
                "a.mp3" => ("Band 10", "Album 10"),
                "b.mp3" => ("band 9", "Album 2"),
                _ => ("Band 1", "album 1"),
            };
            Probe::Read(Media {
                artist: Some(artist.into()),
                album: Some(album.into()),
                ..track("", 1, 60)
            })
        });
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        for field in [Field::Artist, Field::Album] {
            let col = (ex.sv.fields.iter().position(|&f| f == field)).expect("shown");
            ex.run(Command::Sort(col), &mut ctx);
            let names: Vec<&str> = cells(&ex).iter().map(|c| c.0).collect();
            assert_eq!(
                names,
                ["c.mp3", "b.mp3", "a.mp3"],
                "{field:?}: 1, 2 or 9, then 10"
            );
        }
    }

    #[test]
    fn an_album_tagged_in_other_cases_and_accents_keeps_its_track_order() {
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&["a.mp3", "b.mp3", "c.mp3"]);
        ex.media.probe = each(|path: &Path, _| {
            let name = path.file_name().expect("a name").to_string_lossy();
            Probe::Read(match &*name {
                "a.mp3" => track("abbey road", 1, 60),
                "b.mp3" => track("Abbey Road", 2, 60),
                _ => track("Abbéy Road", 3, 60),
            })
        });
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        let album = (ex.sv.fields.iter().position(|&f| f == Field::Album)).expect("shown");
        ex.run(Command::Sort(album), &mut ctx);
        let names: Vec<&str> = cells(&ex).iter().map(|c| c.0).collect();
        assert_eq!(names, ["a.mp3", "b.mp3", "c.mp3"], "by track");
    }

    #[test]
    fn a_music_folder_groups_by_album_and_arrange_icons_by_offers_its_song_columns() {
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&["a.mp3", "b.mp3", "c.mp3"]);
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        ex.run(Command::ShowInGroups, &mut ctx);
        let album = (ex.sv.fields.iter().position(|&f| f == Field::Album)).expect("shown");
        ex.run(Command::Sort(album), &mut ctx);
        let titles: Vec<&str> = ex.sv.groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["No album", "First Light"]);
        let state = ex.menu_state();
        assert_eq!(state.songs, SONG_FIELDS[2..]);
        assert_eq!(state.sort_cols[4..], [Some(1), Some(2), Some(3)]);
    }

    #[test]
    fn icons_grouped_by_artist_read_the_songs_and_head_them_by_artist() {
        let (_dir, mut ex, mut ctx, probed) = music_folder(&["a.mp3", "b.mp3", "c.mp3"]);
        ex.run(Command::Mode(Mode::Icons), &mut ctx);
        ex.run(Command::ShowInGroups, &mut ctx);
        let artist = (ex.sv.fields.iter().position(|&f| f == Field::Artist)).expect("shown");
        ex.run(Command::Sort(artist), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(probed.lock().unwrap().len(), 3);
        let titles: Vec<&str> = ex.sv.groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["No artist", "The Band"]);
    }

    #[test]
    fn a_folder_outside_music_offers_no_song_column() {
        let (_dir, mut ex, mut ctx, _probed) = explorer(&["a.mp3"]);
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        assert_eq!(ex.sv.fields, shellview::details_fields());
        for field in SONG_FIELDS {
            let reply = ex.run(Command::ToggleColumn(field), &mut ctx);
            assert!(!reply.redraw, "{field:?}");
        }
    }

    #[test]
    fn a_music_folders_details_view_and_a_songs_task_pane_details_pin_at_scale_1_and_2() {
        reprisekit::pins::fonts();
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&["a.mp3", "b.mp3", "notes.txt"]);
        // A sound type no MIME database describes, so the Type text is Reprise's own on any host.
        ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([
            "50:audio/x-reprise-song:*.mp3\n",
        ]));
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        // The date row's clock follows the local time zone; a song with no date shows none.
        let b = (ex.items.iter_mut().find(|it| it.name == "b.mp3")).expect("listed");
        b.modified = None;
        // Other Places names the parent folder and the account's own name; with the file tasks
        // shut too, Details shows whole.
        for title in ["Other Places", "File and Folder Tasks"] {
            ex.settings.pane_open.insert(title.into(), false);
        }
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        select(&mut ex, &mut ctx, "b.mp3");
        assert_eq!(details_of(&ex, "b.mp3"), Some(track("First Light", 1, 205)));
        let mut got = Vec::new();
        let lay = ex.layout(&ctx);
        let tasks = lay.tasks.expect("the task pane shows");
        let px = ctx.theme.fonts.size_px;
        let tl = reprisekit::controls::taskpane::layout(
            &ex.taskpane,
            &ctx.text,
            px,
            tasks,
            &ctx.theme.controls(),
        );
        let details = tl.bodies.last().expect("a Details section");
        assert!(
            details.bottom() <= tl.frame.bottom(),
            "the song's details rows show whole"
        );
        for s in [1, 2] {
            let mut c = reprisekit::raster::Canvas::with_scale(792, 573, s);
            ctx.at_scale(s, |ctx| crate::window::draw(&ex, &mut c, ctx));
            for (part, r) in [("view", lay.view), ("task pane", tasks)] {
                got.push((format!("{part} @{s}"), reprisekit::pins::fnv_in(&c, r)));
            }
        }
        let path = reprisekit::crate_dir!().join("tests/pins/song_columns.txt");
        reprisekit::pins::check_file(&path, &got);
    }

    #[test]
    fn an_answer_for_a_file_that_changed_since_it_was_asked_is_dropped() {
        let (_dir, mut ex, mut ctx, _probed) = explorer(&["a.mp3"]);
        let it = &ex.items[0];
        let stale = Want {
            path: it.path.clone(),
            kind: As::Sound,
            stamp: (it.size + 1, it.modified, it.changed),
        };
        let _ = ex.media_landed(vec![stale], Some(vec![Probe::Read(song())]), &mut ctx);
        assert_eq!(details_of(&ex, "a.mp3"), None);
    }

    /// A second window on the Music folder `dir`, in Details, and the songs its probes were asked for.
    fn next_window(dir: &Path) -> (Explorer, Ctx, Arc<Mutex<Vec<String>>>) {
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.to_path_buf()), &mut ctx);
        ex.settings.folders = false;
        let probed = Arc::new(Mutex::new(Vec::new()));
        let seen = probed.clone();
        ex.media.probe = each(move |path: &Path, _| {
            let name = path.file_name().expect("a name").to_string_lossy();
            seen.lock().unwrap().push(name.into_owned());
            Probe::Read(track("Second Light", 1, 30))
        });
        ex.globs = Arc::new(reprisefs::apps::MimeDb::parse(["50:audio/mpeg:*.mp3\n"]));
        ex.roots.music = vec![dir.to_path_buf()];
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        (ex, ctx, probed)
    }

    fn many(n: usize) -> Vec<String> {
        (0..n).map(|n| format!("s{n:03}.mp3")).collect()
    }

    #[test]
    fn a_long_music_folder_reads_the_songs_near_the_view_and_the_rest_as_it_scrolls_to_them() {
        let names = many(300);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_dir, mut ex, mut ctx, probed) = typed_music_folder(&names);
        let read = probed.lock().unwrap().clone();
        assert!((20..80).contains(&read.len()), "{} read", read.len());
        assert_eq!(read, names[..read.len()], "from the top");
        ex.sv.top = 200;
        ex.read_song_cells(&ctx);
        ex.finish_puts(&mut ctx);
        let later = probed.lock().unwrap()[read.len()..].to_vec();
        assert!(later.len() < 120, "{} read", later.len());
        let at = |name: &str| later.iter().position(|n| n == name);
        let (on, above) = (at("s210.mp3"), at("s185.mp3"));
        assert!(on.is_some() && above.is_some() && on < above, "{later:?}");
        assert_eq!(at("s120.mp3"), None);
    }

    #[test]
    fn a_sort_by_a_song_column_reads_every_song_the_ones_on_view_first() {
        let names = many(120);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&names);
        ex.media.resort_every = Duration::from_secs(3600);
        let batches = batches(&mut ex, None);
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        let length = (ex.sv.fields.iter().position(|&f| f == Field::Length)).expect("shown");
        ex.run(Command::Sort(length), &mut ctx);
        ex.sv.top = 60;
        ex.finish_puts(&mut ctx);
        let batches = names_of(&batches);
        assert_eq!(batches[0].len(), BATCH);
        // A row that ends at the view's edge counts as on it.
        let on_view = names[57..=60].contains(&batches[0][0].as_str());
        assert!(on_view, "{:?}", batches[0]);
        let mut read = batches.concat();
        read.sort();
        assert_eq!(read, names, "each once");
        assert_eq!(ex.media.resorts, 1);
    }

    #[test]
    fn a_new_window_takes_the_songs_read_before_from_the_disk_and_reads_only_a_changed_one() {
        let (dir, ex, _ctx, _probed) = typed_music_folder(&["a.mp3", "b.mp3", "c.mp3"]);
        let before: Vec<_> = (cells(&ex).into_iter())
            .map(|c| (c.0.to_string(), c.2.to_string(), c.3.to_string()))
            .collect();
        drop(ex);
        let (ex, _ctx, probed) = next_window(dir.path());
        // What is no song is asked about anew.
        assert_eq!(*probed.lock().unwrap(), ["c.mp3"]);
        let row = |c: &(&str, &str, &str, &str)| (c.0.into(), c.2.into(), c.3.into());
        let after: Vec<(String, String, String)> = cells(&ex).iter().map(row).collect();
        assert_eq!(after[..2], before[..2]);
        drop(ex);
        std::fs::write(dir.path().join("b.mp3"), "longer than it was").expect("write");
        let (mut ex, mut ctx, probed) = next_window(dir.path());
        assert_eq!(*probed.lock().unwrap(), ["b.mp3"]);
        assert_eq!(cells(&ex)[1].2, "Second Light");
        let _ = ex.refresh_asked(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        ex.finish_puts(&mut ctx);
        assert_eq!(times(&probed, "a.mp3"), 1, "F5 reads it anew");
        drop(ex);
        let (ex, _ctx, probed) = next_window(dir.path());
        assert!(probed.lock().unwrap().is_empty());
        assert!(cells(&ex).iter().all(|c| c.2 == "Second Light"));
    }

    #[test]
    fn a_folder_some_of_whose_answers_were_dropped_takes_them_from_the_disk_again() {
        let names = ["a.mp3", "b.mp3", "c.mp3", "d.mp3"];
        let (dir, ex, _ctx, _probed) = typed_music_folder(&names);
        drop(ex);
        let (mut ex, mut ctx, probed) = next_window(dir.path());
        let read = probed.lock().unwrap().len();
        ex.media.keep = 2;
        // As a search in the folder lists it.
        let found = ex.items[..1].to_vec();
        ex.media.relisted(&found, true);
        assert_eq!(ex.media.known.len(), 1);
        ex.refresh(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        ex.finish_puts(&mut ctx);
        assert!(cells(&ex).iter().all(|c| !c.3.is_empty()), "every cell");
        assert_eq!(probed.lock().unwrap().len(), read, "none read again");
    }

    #[test]
    fn songs_asked_for_in_vain_are_read_once_the_columns_come_back() {
        let names = numbered(BATCH + 8);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&names);
        let (asked, release) = (
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (count, go) = (asked.clone(), release.clone());
        ex.media.probe = Arc::new(move |files: &[(&Path, bool)], _: &AtomicBool| {
            let nth = count.fetch_add(1, Ordering::Relaxed);
            let started = Instant::now();
            while nth == 1
                && !go.load(Ordering::Relaxed)
                && started.elapsed() < Duration::from_secs(10)
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            match nth {
                0 => vec![Probe::Later; files.len()],
                _ => vec![Probe::Read(song()); files.len()],
            }
        });
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |_| asked.load(Ordering::Relaxed) == 2);
        assert_eq!(ex.media.later.len(), BATCH, "the slots were busy");
        ex.run(Command::Mode(Mode::Icons), &mut ctx);
        release.store(true, Ordering::Relaxed);
        ex.finish_puts(&mut ctx);
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert!(cells(&ex).iter().all(|c| c.3 == "0:03"), "every song read");
    }

    #[test]
    fn a_song_that_ends_its_batch_is_asked_again_alone_and_the_ones_it_cut_off_at_once() {
        let names = ["a.mp3", "b_ends.mp3", "c.mp3", "d.mp3", "e_ends.mp3"];
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&names);
        let batches = Batches::default();
        let seen = batches.clone();
        ex.media.probe = Arc::new(move |files: &[(&Path, bool)], _: &AtomicBool| {
            let names: Vec<String> = (files.iter())
                .map(|(p, _)| p.file_name().expect("a name").to_string_lossy().into())
                .collect();
            let end = names.iter().position(|n| n.contains("ends"));
            let got = (0..names.len())
                .map(|i| match end {
                    Some(end) if i == end => Probe::Alone,
                    Some(end) if i > end => Probe::Skipped,
                    _ => Probe::Read(song()),
                })
                .collect();
            seen.lock().unwrap().push((names, false));
            got
        });
        ex.run(Command::Mode(Mode::Details), &mut ctx);
        ex.finish_puts(&mut ctx);
        let want: [&[&str]; 4] = [&names, &names[2..], &[names[1]], &[names[4]]];
        assert_eq!(names_of(&batches), want);
        let lengths: Vec<&str> = cells(&ex).iter().map(|c| c.3).collect();
        assert_eq!(lengths, ["0:03", "", "0:03", "0:03", ""]);
    }
}
