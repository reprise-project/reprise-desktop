//! A sound or video file's length and a song's tags, for the details panes and a Music folder's
//! Artist, Album and Length columns. `ffprobe` reads one file at a time: the selection's once it
//! has rested on it for [`SETTLE`] and a pane shows the answer, then, while Details shows a song
//! column or the view sorts by one, each file of the listing in turn. Answers outlive the listing,
//! so going back to a folder reads none of its songs again; F5 reads the shown files anew.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use repriseapp::{Ctx, Reply};
use reprisefs::listing::Item;
use reprisefs::media::{Media, Probe};
use reprisekit::controls::shellview::{Entry, Field, Mode};
use reprisekit::names::{NaturalKey, folded_key};

use crate::Explorer;
use crate::settings::SONG_FIELDS;

/// How long the selection rests on a file before it is probed, so holding an arrow key down a
/// folder probes only the row it stops on.
const SETTLE: Duration = Duration::from_millis(300);

/// How long a probe that found the thumbnailers' slots busy, or ran out of time, waits before it
/// asks once more.
const RETRY: Duration = Duration::from_secs(2);

/// How often a listing sorted by a song column takes the answers landed so far into its order
/// while the column's reads run; it takes the rest as the last one lands.
const RESORT_EVERY: Duration = Duration::from_secs(1);

/// How many answers outlive their listing: past it, a new listing keeps only its own.
const KEEP: usize = 10_000;

/// A file's size and modification time: an answer holds while both stay.
type Stamp = (u64, Option<i64>);

fn stamp(it: &Item) -> Stamp {
    (it.size, it.modified)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Want {
    path: PathBuf,
    audio: bool,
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
    /// How many reads of a file found the slots busy or ran out of time in this listing: one is
    /// asked once more, two stop asking until the next listing.
    later: HashMap<PathBuf, u8>,
    /// The files the song columns still lack, read after `wanted` in the listing's order.
    queue: VecDeque<Want>,
    /// Bumped by each listing.
    listing: u64,
    /// The listing `queue` was built for, and whether the songs' tags were wanted.
    queued_for: Option<(u64, bool)>,
    /// A song answer landed since the listing was last sorted by a song column.
    unsorted: bool,
    sorted_at: Instant,
    settle: Duration,
    retry: Duration,
    resort_every: Duration,
    probe: Arc<ProbeFn>,
    #[cfg(test)]
    resorts: usize,
}

/// Reads a file's details: [`reprisefs::media::probe`], or a stand-in under test.
type ProbeFn = dyn Fn(&Path, bool) -> Probe + Send + Sync;

impl Default for MediaProbes {
    fn default() -> MediaProbes {
        MediaProbes {
            known: HashMap::new(),
            stale: HashSet::new(),
            wanted: None,
            generation: Arc::default(),
            running: false,
            later: HashMap::new(),
            queue: VecDeque::new(),
            listing: 0,
            queued_for: None,
            unsorted: false,
            sorted_at: Instant::now(),
            settle: SETTLE,
            retry: RETRY,
            resort_every: RESORT_EVERY,
            probe: Arc::new(reprisefs::media::probe),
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

    /// Whether `it` is a sound or video file with no answer at its size and date that this
    /// listing still means to read.
    pub(crate) fn unread(&self, it: &Item) -> bool {
        want_of(it).is_some_and(|w| {
            (self.known.get(&w.path)).is_none_or(|(at, _)| *at != w.stamp)
                && self.later.get(&w.path).is_none_or(|&n| n < 2)
        })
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
    /// outside it is dropped at once.
    pub(crate) fn relisted(&mut self, items: &[Item]) {
        self.listing += 1;
        self.later.clear();
        if self.known.len() > KEEP {
            let now: HashSet<&Path> = items.iter().map(|it| it.path.as_path()).collect();
            (self.known).retain(|path, _| now.contains(path.as_path()));
            (self.stale).retain(|path| now.contains(path.as_path()));
        }
    }

    /// Marks the answers for `items` stale: they stay shown, and the next listing reads them anew.
    pub(crate) fn stale(&mut self, items: &[Item]) {
        (self.stale).extend(items.iter().map(|it| it.path.clone()));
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
            if let Some(want) = want
                && !self.media.running
            {
                self.start_probe(want, Some(self.media.settle), ctx);
            }
        }
        self.read_song_cells(ctx);
    }

    /// Reads, one file at a time, the files a song column lacks while [`Self::songs_wanted`];
    /// the column hidden, or the view leaving Details and the song sort, stops it.
    pub(crate) fn read_song_cells(&mut self, ctx: &Ctx) {
        self.queue_song_cells();
        self.next_column_probe(ctx);
    }

    /// Whether the songs' tags are wanted: a song column shows in Details, or the view sorts by
    /// one in any mode.
    fn songs_wanted(&self) -> bool {
        let sorted = (self.sv.sort).and_then(|(col, _)| self.sv.fields.get(col));
        sorted.is_some_and(|f| SONG_FIELDS.contains(f))
            || (self.sv.mode == Mode::Details
                && self.sv.fields.iter().any(|f| SONG_FIELDS.contains(f)))
    }

    /// Queues every sound and video file not read yet while [`Self::songs_wanted`]; empties the
    /// queue otherwise. The queue stays while the listing and that answer do.
    fn queue_song_cells(&mut self) {
        let wanted = self.songs_wanted();
        let key = Some((self.media.listing, wanted));
        if self.media.queued_for == key {
            return;
        }
        self.media.queued_for = key;
        self.media.sorted_at = Instant::now();
        let queue = (self.items.iter())
            .filter(|_| wanted)
            .filter_map(want_of)
            .filter(|w| self.media.lacks(w))
            .collect();
        self.media.queue = queue;
    }

    /// Starts the next queued read while nothing runs.
    fn next_column_probe(&mut self, ctx: &Ctx) {
        while !self.media.running
            && let Some(w) = self.media.queue.pop_front()
        {
            let current = (self.items.iter()).any(|it| it.path == w.path && stamp(it) == w.stamp);
            if current && self.media.lacks(&w) {
                self.start_probe(w, None, ctx);
            }
        }
    }

    /// Probes `want` on a listing thread: the selection's after `settle`, skipped when the
    /// selection moved on meanwhile; a column's (`settle` None) at once.
    fn start_probe(&mut self, want: Want, settle: Option<Duration>, ctx: &Ctx) {
        self.media.running = true;
        let generation = self.media.generation.clone();
        let asked = generation.load(Ordering::Relaxed);
        let probe = self.media.probe.clone();
        self.spawn_read_job(ctx, move || {
            if let Some(settle) = settle {
                std::thread::sleep(settle);
            }
            let got = (settle.is_none() || generation.load(Ordering::Relaxed) == asked)
                .then(|| probe(&want.path, want.audio));
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| ex.media_landed(want, got, ctx))
        });
    }

    /// `want`'s answer, None when the selection moved on before it was probed. An answer for a
    /// file since changed or gone is dropped; then the probe the selection wants now starts. A
    /// busy slot or a timeout asks once more, the selection's after [`RETRY`] and a column's
    /// after the rest of the queue; a second one gives the file up until the next listing.
    fn media_landed(&mut self, want: Want, got: Option<Probe>, ctx: &mut Ctx) -> Reply {
        self.media.running = false;
        let read = match &got {
            Some(Probe::Read(m)) => Some(Some(m.clone())),
            Some(Probe::Nothing) => Some(None),
            Some(Probe::Later) | None => None,
        };
        let current = (self.items.iter()).any(|it| it.path == want.path && stamp(it) == want.stamp);
        let stored = read.filter(|_| current).map(|media| {
            let shows = media.is_some();
            self.media.stale.remove(&want.path);
            (self.media.known).insert(want.path.clone(), (want.stamp, media));
            shows
        });
        let later = matches!(got, Some(Probe::Later));
        if later {
            let n = self.media.later.entry(want.path.clone()).or_default();
            *n += 1;
            if *n == 1 && current && self.media.wanted.as_ref() != Some(&want) {
                self.media.queue.push_back(want.clone());
            }
        }
        if let Some(next) = self.media.wanted.clone()
            && !self.media.knows(&next)
        {
            if got.is_none() || next != want {
                self.start_probe(next, Some(self.media.settle), ctx);
            } else if later && self.media.lacks(&next) {
                self.start_probe(next, Some(self.media.retry), ctx);
            } else {
                self.media.wanted = None;
            }
        }
        self.next_column_probe(ctx);
        let mut reply = Reply::none();
        if stored == Some(true) {
            reply = Reply::redraw();
            if let Some(i) = self.items.iter().position(|it| it.path == want.path) {
                let media = self.media.of(&self.items[i]).cloned();
                if let Some(e) = self.sv.entries.get_mut(i) {
                    song_cells(e, media.as_ref());
                }
                let sorted = (self.sv.sort).and_then(|(col, _)| self.sv.fields.get(col));
                self.media.unsorted |= sorted.is_some_and(|f| SONG_FIELDS.contains(f));
            }
            let selected = (self.sv.selection.single()).and_then(|i| self.items.get(i));
            if selected.is_some_and(|it| it.path == want.path) {
                self.sync_details(ctx);
                self.build_taskpane(ctx);
            }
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
        audio,
        stamp: stamp(it),
    })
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
        ex.media.probe = Arc::new(move |path: &Path, _| {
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
        ex.media.probe = Arc::new(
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
        ex.media.probe = Arc::new(move |path: &Path, _| {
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
        ex.media.probe = Arc::new(|path: &Path, _| {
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
        ex.media.probe = Arc::new(move |path: &Path, _| {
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
    fn artist_and_album_sort_their_numbers_by_value_as_names_do() {
        let (_dir, mut ex, mut ctx, _probed) = music_folder(&["a.mp3", "b.mp3", "c.mp3"]);
        ex.media.probe = Arc::new(|path: &Path, _| {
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
        ex.media.probe = Arc::new(|path: &Path, _| {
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
        assert!(state.songs);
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
            audio: true,
            stamp: (it.size + 1, it.modified),
        };
        let _ = ex.media_landed(stale, Some(Probe::Read(song())), &mut ctx);
        assert_eq!(details_of(&ex, "a.mp3"), None);
    }
}
