//! The details panes' length, title and artist of a sound or video file. `ffprobe` reads one file
//! at a time, once the selection has rested on it for [`SETTLE`] and a pane shows the answer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use repriseapp::{Ctx, Reply};
use reprisefs::listing::Item;
use reprisefs::media::{Media, Probe};

use crate::Explorer;

/// How long the selection rests on a file before it is probed, so holding an arrow key down a
/// folder probes only the row it stops on.
const SETTLE: Duration = Duration::from_millis(300);

/// How long a probe that found the thumbnailers' slots busy, or ran out of time, waits before it
/// asks once more.
const RETRY: Duration = Duration::from_secs(2);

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
    /// The file the selection last asked for.
    wanted: Option<Want>,
    /// Bumped as `wanted` changes: a probe that wakes from [`SETTLE`] to another number skips
    /// `ffprobe`.
    generation: Arc<AtomicU64>,
    /// A probe job is out.
    running: bool,
    /// `wanted` was asked again after a busy slot or a timeout; a second one stops asking until the
    /// selection asks anew.
    retried: bool,
    settle: Duration,
    retry: Duration,
    probe: Arc<ProbeFn>,
}

/// Reads a file's details: [`reprisefs::media::probe`], or a stand-in under test.
type ProbeFn = dyn Fn(&Path, bool) -> Probe + Send + Sync;

impl Default for MediaProbes {
    fn default() -> MediaProbes {
        MediaProbes {
            known: HashMap::new(),
            wanted: None,
            generation: Arc::default(),
            running: false,
            retried: false,
            settle: SETTLE,
            retry: RETRY,
            probe: Arc::new(reprisefs::media::probe),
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

    fn knows(&self, w: &Want) -> bool {
        self.known
            .get(&w.path)
            .is_some_and(|(at, _)| *at == w.stamp)
    }

    /// A listing of `items` replaces the last: answers for files left at the same size and date
    /// stay when it is the same place.
    pub(crate) fn relisted(&mut self, same_place: bool, items: &[Item]) {
        if !same_place {
            self.known.clear();
            return;
        }
        let now: HashMap<&Path, Stamp> = (items.iter())
            .map(|it| (it.path.as_path(), stamp(it)))
            .collect();
        (self.known).retain(|path, (at, _)| now.get(path.as_path()) == Some(at));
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
    /// file not read yet; None stops asking. Each answer rebuilds the panes.
    pub(crate) fn read_media(&mut self, sel: Option<usize>, ctx: &Ctx) {
        let want = (sel.and_then(|i| self.items.get(i)))
            .filter(|it| !it.is_dir)
            .and_then(|it| {
                let mime = it.mime.as_deref()?;
                let audio = reprisefs::media::is_audio(mime);
                (audio || reprisefs::media::is_video(mime)).then(|| Want {
                    path: it.path.clone(),
                    audio,
                    stamp: stamp(it),
                })
            })
            .filter(|w| !self.media.knows(w) && self.details_shown(ctx));
        if want == self.media.wanted {
            return;
        }
        self.media.generation.fetch_add(1, Ordering::Relaxed);
        self.media.wanted = want.clone();
        self.media.retried = false;
        if let Some(want) = want
            && !self.media.running
        {
            self.start_probe(want, self.media.settle, ctx);
        }
    }

    fn start_probe(&mut self, want: Want, settle: Duration, ctx: &Ctx) {
        self.media.running = true;
        let generation = self.media.generation.clone();
        let asked = generation.load(Ordering::Relaxed);
        let probe = self.media.probe.clone();
        self.spawn_read_job(ctx, move || {
            std::thread::sleep(settle);
            let got = (generation.load(Ordering::Relaxed) == asked)
                .then(|| probe(&want.path, want.audio));
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| ex.media_landed(want, got, ctx))
        });
    }

    /// `want`'s answer, None when the selection moved on before it was probed. An answer for a
    /// file since changed or gone is dropped; then the probe the selection wants now starts. A
    /// busy slot or a timeout asks once more after [`RETRY`]; a second one forgets `wanted`, so
    /// the next rebuild of the panes (a selection, a resize or a refresh) asks again.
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
            (self.media.known).insert(want.path.clone(), (want.stamp, media));
            shows
        });
        let later = matches!(got, Some(Probe::Later));
        if let Some(next) = self.media.wanted.clone()
            && !self.media.knows(&next)
        {
            if got.is_none() || next != want {
                self.start_probe(next, self.media.settle, ctx);
            } else if later && !std::mem::replace(&mut self.media.retried, true) {
                self.start_probe(next, self.media.retry, ctx);
            } else if later {
                self.media.wanted = None;
            }
        }
        match stored {
            Some(true) => {
                self.sync_details(ctx);
                self.build_taskpane(ctx);
                Reply::redraw()
            }
            _ => Reply::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::Place;
    use crate::tests::{test_ctx, test_explorer};
    use std::sync::Mutex;

    fn song() -> Media {
        Media {
            length: Some(Duration::from_secs(3)),
            title: Some("Song".into()),
            artist: None,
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
    fn a_busy_probe_is_asked_once_more_then_again_only_when_the_selection_asks() {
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
