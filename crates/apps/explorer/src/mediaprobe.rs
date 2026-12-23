//! A sound or video file's length and a song's tags, for the details panes, a Music folder's
//! Artist, Album and Length columns and a Videos folder's Length, and a picture's date taken and
//! size, read off its first bytes, for a picture folder's Date Taken and Dimensions. One batch at a
//! time reads the selection once it has rested on it for [`SETTLE`] and a pane shows the answer,
//! then, while Details shows a song or picture column or the view sorts by one, the listing's files
//! in order, up to [`BATCH`] a batch, or as many pictures as fit in [`PICTURES_FOR`]. A new listing or selection stops a column batch; the files it
//! did not reach go first in the next.
//! Answers outlive the listing, so going back to a folder reads none of its songs again; F5 reads
//! the shown files anew.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use repriseapp::thumbs::named_read;
use repriseapp::{Ctx, Reply};
use reprisefs::listing::Item;
use reprisefs::media::{BATCH, Media, Probe};
use reprisekit::controls::shellview::{Entry, Field, Mode};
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

/// A file's size, modification time and [`Item::changed`]: an answer holds while all stay.
type Stamp = (u64, Option<i64>, Option<(i64, i64)>);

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
    /// The files the song columns still lack, read after `wanted` in the listing's order.
    queue: VecDeque<Want>,
    /// Bumped by each listing.
    listing: u64,
    /// The listing `queue` was built for, and whether the songs' tags and the pictures' facts
    /// were wanted.
    queued_for: Option<(u64, bool, bool)>,
    /// An answer landed since the listing was last sorted by a song or picture column.
    unsorted: bool,
    sorted_at: Instant,
    settle: Duration,
    retry: Duration,
    resort_every: Duration,
    probe: Arc<ProbeFn>,
    #[cfg(test)]
    resorts: usize,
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
            queue: VecDeque::new(),
            listing: 0,
            queued_for: None,
            unsorted: false,
            sorted_at: Instant::now(),
            settle: SETTLE,
            retry: RETRY,
            resort_every: RESORT_EVERY,
            probe: Arc::new(|files: &[(&Path, bool)], stop: &AtomicBool| {
                reprisefs::media::probe(files, stop)
            }),
            #[cfg(test)]
            resorts: 0,
        }
    }
}

impl MediaProbes {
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
            Probe::Later => return None,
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

    /// A listing of `items` replaces the last. Past [`KEEP`] answers, every answer for a file
    /// outside it is dropped at once. A listing of another place stops the running batch; one of
    /// the same place lets it finish, as a folder being written to relists every second and its
    /// answers are checked against the files' stamps as they land.
    pub(crate) fn relisted(&mut self, items: &[Item], same_place: bool) {
        self.listing += 1;
        if !same_place {
            self.stop_batch();
        }
        self.later.clear();
        if self.known.len() > KEEP {
            let now: HashSet<&Path> = items.iter().map(|it| it.path.as_path()).collect();
            (self.known).retain(|path, _| now.contains(path.as_path()));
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
    /// file not read yet; None stops asking. Then queues the files a song column lacks. An answer
    /// fills the item's song cells and rebuilds the panes when it is the selection's.
    pub(crate) fn read_media(&mut self, sel: Option<usize>, ctx: &Ctx) {
        let want = (sel.and_then(|i| self.items.get(i)))
            .and_then(want_of)
            .filter(|w| self.media.lacks(w) && self.details_shown(ctx));
        if want != self.media.wanted {
            self.media.generation.fetch_add(1, Ordering::Relaxed);
            self.media.wanted = want.clone();
            if let Some(want) = want {
                match self.media.running {
                    true => self.media.stop_batch(),
                    false => self.start_probe(vec![want], Some(self.media.settle), ctx),
                }
            }
        }
        self.read_song_cells(ctx);
    }

    /// Reads, a batch at a time, the files a song or picture column lacks while
    /// [`Self::songs_wanted`] or [`Self::pictures_wanted`]; the column hidden, or the view leaving
    /// Details and that sort, stops it.
    pub(crate) fn read_song_cells(&mut self, ctx: &Ctx) {
        self.queue_song_cells();
        self.next_column_probe(ctx);
    }

    /// Whether the songs' tags are wanted: a song column shows in Details, or the view sorts by
    /// one in any mode.
    fn songs_wanted(&self) -> bool {
        self.column_wanted(&SONG_FIELDS)
    }

    /// [`Self::songs_wanted`] of the picture columns.
    fn pictures_wanted(&self) -> bool {
        self.column_wanted(&PICTURE_FIELDS)
    }

    fn column_wanted(&self, of: &[Field]) -> bool {
        self.sorted_by(of)
            || (self.sv.mode == Mode::Details && self.sv.fields.iter().any(|f| of.contains(f)))
    }

    fn sorted_by(&self, of: &[Field]) -> bool {
        let sorted = (self.sv.sort).and_then(|(col, _)| self.sv.fields.get(col));
        sorted.is_some_and(|f| of.contains(f))
    }

    /// Queues every sound and video file not read yet while [`Self::songs_wanted`], and every
    /// picture while [`Self::pictures_wanted`]; empties the queue otherwise. The queue stays while
    /// the listing and those answers do.
    fn queue_song_cells(&mut self) {
        let (songs, pictures) = (self.songs_wanted(), self.pictures_wanted());
        let key = Some((self.media.listing, songs, pictures));
        if self.media.queued_for == key {
            return;
        }
        self.media.queued_for = key;
        self.media.sorted_at = Instant::now();
        let queue = (self.items.iter())
            .filter_map(|it| match want_of(it) {
                Some(w) => songs.then_some(w),
                None => picture_of(it).filter(|_| pictures),
            })
            .filter(|w| self.media.lacks(w))
            .collect();
        self.media.queue = queue;
    }

    /// Starts the next batch while nothing runs: up to [`BATCH`] queued files, or [`PICTURES`],
    /// still listed and unread, in the queue's order, pictures apart from the rest.
    fn next_column_probe(&mut self, ctx: &Ctx) {
        if self.media.running {
            return;
        }
        let mut batch: Vec<Want> = Vec::new();
        let mut rows = HashSet::new();
        let picture = |w: &Want| w.kind == As::Picture;
        let most = |batch: &[Want]| match batch.first().is_some_and(picture) {
            true => PICTURES,
            false => BATCH,
        };
        while batch.len() < most(&batch)
            && let Some(w) = (self.media.queue)
                .pop_front_if(|w| batch.first().is_none_or(|b| picture(b) == picture(w)))
        {
            if let Some(i) = self.listed(&w)
                && self.media.lacks(&w)
                && rows.insert(i)
            {
                batch.push(w);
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
    /// [`MediaProbes::stop_batch`].
    fn start_probe(&mut self, wants: Vec<Want>, settle: Option<Duration>, ctx: &Ctx) {
        self.media.running = true;
        let halt = Arc::new(AtomicBool::new(false));
        self.media.halt = settle.is_none().then(|| halt.clone());
        let generation = self.media.generation.clone();
        let asked = generation.load(Ordering::Relaxed);
        let probe = self.media.probe.clone();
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
                    probe(&files, &halt)
                });
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| ex.media_landed(wants, got, ctx))
        });
    }

    /// The answers for `wants`, in order and maybe fewer: None when the selection moved on before
    /// it was probed. The files a column batch did not reach go first in the queue. An answer for a file
    /// since changed or gone is dropped; then the probe the selection wants now starts. A busy
    /// slot or a timeout asks once more, the selection's after [`RETRY`] and a column's after the
    /// rest of the queue; a second one gives the file up until the next listing.
    fn media_landed(&mut self, wants: Vec<Want>, got: Option<Vec<Probe>>, ctx: &mut Ctx) -> Reply {
        self.media.running = false;
        let column = self.media.halt.take().is_some();
        let got = got.unwrap_or_default();
        if column {
            for w in wants[got.len().min(wants.len())..].iter().rev() {
                self.media.queue.push_front(w.clone());
            }
        }
        let mut shown = Vec::new();
        for (want, probe) in wants.iter().zip(&got) {
            let row = self.listed(want);
            let read = match probe {
                Probe::Read(m) => Some(Some(m.clone())),
                Probe::Nothing => Some(None),
                Probe::Later => None,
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
            if *probe == Probe::Later {
                let n = self.media.later.entry(want.path.clone()).or_default();
                *n += 1;
                if *n == 1 && row.is_some() && self.media.wanted.as_ref() != Some(want) {
                    self.media.queue.push_back(want.clone());
                }
            }
        }
        if let Some(next) = self.media.wanted.clone()
            && !self.media.knows(&next)
        {
            match wants.iter().zip(&got).find(|(w, _)| **w == next) {
                None => self.start_probe(vec![next], Some(self.media.settle), ctx),
                Some((_, Probe::Later)) if self.media.lacks(&next) => {
                    self.start_probe(vec![next], Some(self.media.retry), ctx);
                }
                Some(_) => self.media.wanted = None,
            }
        }
        self.next_column_probe(ctx);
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
        let drained = !self.media.running && self.media.queue.is_empty();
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

/// Fills `e`'s Artist, Album and Length cells from `media`, blank where it has none.
pub(crate) fn song_cells(e: &mut Entry, media: Option<&Media>) {
    let tag = |t: Option<&String>| t.cloned().unwrap_or_default();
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

/// `field`'s sort key for a probed file: a song's artist or album as names sort
/// ([`folded_key`], so case and accent twins tie and fall to the track, then the name), the
/// album then by track, its length; files not read sort as blank. None for any other field.
pub(crate) fn song_key(field: Field, media: Option<&Media>) -> Option<SongKey> {
    let text = |t: Option<&String>| folded_key(t.map_or("", String::as_str));
    Some(match field {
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
        ex.run(Command::Mode(Mode::Details), &mut ctx);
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
        ex.run(Command::Mode(Mode::Details), &mut ctx);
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
        ex.run(Command::Mode(Mode::Details), &mut ctx);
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
        assert_eq!(state.songs, SONG_FIELDS);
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
        assert!(
            !ex.run(Command::ToggleColumn(Field::Artist), &mut ctx)
                .redraw
        );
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
}
