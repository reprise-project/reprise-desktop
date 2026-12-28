//! Undos and Redos whose process is killed at any step and which are tried again in any order.
//! `REPRISE_UNDO_SECONDS` keeps [`random_kills_for_a_while`] going over new seeds.

use super::*;
use crate::undo::{item_id, landed};
use reprisekit::wallpapers::noise::Rng;

const NAMES: [&str; 8] = ["a", "b", "c.txt", "d.txt", "e", "f", "g.txt", "h"];

/// The files under `to` and `src` by path, each with its text, which no two share.
type Files = BTreeMap<String, String>;

struct World {
    dir: tempfile::TempDir,
    bins: Bins,
    history: SharedUndo,
    rng: Rng,
    written: usize,
    /// The files before the first entry and after each one.
    states: Vec<Files>,
    /// How many of the entries are done.
    at: usize,
    /// The run that was killed last and not tried again since: whether it was a Redo.
    killed: Option<bool>,
    /// The other of Undo and Redo came between a killed one and its next try. Where both change one
    /// name, the files may differ from `states` from then on.
    crossed: bool,
    trail: Vec<String>,
}

impl World {
    fn new(seed: u64) -> World {
        let dir = tempfile::tempdir().unwrap();
        let bins = Bins::new(dir.path().join("Trash"), Vec::new());
        let history = SharedUndo::at(dir.path().join("reprise-undo"));
        ["src", "to"].iter().for_each(|d| std::fs::create_dir(dir.path().join(d)).unwrap());
        let rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut w = World {
            dir,
            bins,
            history,
            rng,
            written: 0,
            states: Vec::new(),
            at: 0,
            killed: None,
            crossed: false,
            trail: vec![format!("seed {seed}")],
        };
        for n in NAMES {
            if w.pick(4) > 0 {
                w.write(&w.path("to", n));
            }
        }
        w.states.push(w.files());
        for _ in 0..1 + w.pick(3) {
            let mut names = NAMES.to_vec();
            let steps: Vec<Undoable> = (0..1 + w.pick(4)).flat_map(|_| w.act(&mut names)).collect();
            if !steps.is_empty() {
                w.history.push_all(steps);
                w.states.push(w.files());
            }
        }
        w.at = w.states.len() - 1;
        w
    }

    fn pick(&mut self, n: usize) -> usize {
        (self.rng.next_u64() % n as u64) as usize
    }

    fn path(&self, dir: &str, name: &str) -> PathBuf {
        self.dir.path().join(dir).join(name)
    }

    fn write(&mut self, path: &Path) {
        self.written += 1;
        std::fs::write(path, format!("text {}", self.written)).unwrap();
    }

    fn files(&self) -> Files {
        let dirs = ["src", "to"].map(|d| self.dir.path().join(d).read_dir().unwrap());
        let read = |e: io::Result<std::fs::DirEntry>| {
            let path = e.unwrap().path();
            let name = path.strip_prefix(self.dir.path()).unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(path).unwrap())
        };
        dirs.into_iter().flatten().map(read).collect()
    }

    /// One change that a person makes to one of `names` in `to`, as its entry records it.
    fn act(&mut self, names: &mut Vec<&str>) -> Vec<Undoable> {
        let name = names.swap_remove(self.pick(names.len()));
        let at = self.path("to", name);
        let there = at.exists();
        let moved = |from: PathBuf, to: &Path| {
            std::fs::rename(&from, to).unwrap();
            let (to, id) = (to.to_path_buf(), item_id(to));
            match from.parent() == to.parent() {
                true => Undoable::Rename { from, to, id },
                false => Undoable::Move { from, to, listed: false, id, left: None, link: None },
            }
        };
        let kind = self.pick(7);
        self.trail.push(format!("{kind} on {name}, there: {there}"));
        let mut steps = Vec::new();
        match kind {
            // A copy, a paste out of the bin or a move from `src`, over the file there if any.
            0..=3 => {
                if there {
                    let old = self.bins.trash_only(&at, None).unwrap();
                    steps.push(Undoable::displaced(old, at.clone()));
                }
                if kind == 0 {
                    self.write(&at);
                    steps.push(Undoable::Landed(at.clone(), landed(&at), Label::Copy));
                    return steps;
                }
                let from = self.path("src", &format!("{name}{}", self.written));
                self.write(&from);
                if kind == 1 {
                    let was = self.bins.trash_only(&from, None).unwrap();
                    std::fs::rename(&was.files, &at).unwrap();
                    std::fs::remove_file(&was.info).unwrap();
                    steps.push(Undoable::Unbinned { was, landed: landed(&at), at });
                } else {
                    let (name, text) = self.files().pop_first().expect("the file in src");
                    // It was there all along.
                    self.states.iter_mut().for_each(|s| _ = s.insert(name.clone(), text.clone()));
                    steps.push(moved(from, &at));
                }
            }
            4 if there => {
                steps.push(Undoable::trashed(self.bins.trash_only(&at, None).unwrap()));
            }
            5 if !there => {
                self.write(&at);
                steps.push(Undoable::New(at.clone(), item_id(&at)));
            }
            // Two files that swap their names.
            6 if there => {
                let other = names.swap_remove(self.pick(names.len()));
                let other = self.path("to", other);
                if other.exists() {
                    let between = self.path("to", "between");
                    steps.push(moved(at.clone(), &between));
                    steps.push(moved(other.clone(), &at));
                    steps.push(moved(between, &other));
                }
            }
            _ => {}
        }
        steps
    }

    /// The records in the bin, by path.
    fn records(&self) -> Vec<(PathBuf, String)> {
        let dir = self.dir.path().join("Trash/info").read_dir().into_iter().flatten();
        dir.map(|e| e.unwrap().path())
            .map(|p| (p.clone(), std::fs::read_to_string(p).unwrap()))
            .collect()
    }

    /// Runs the next Undo or Redo, killed on the way or to its end.
    fn turn(&mut self, redo: bool, kill: bool) {
        let taken = match redo {
            true => self.history.heads().1.and_then(|(id, _)| self.history.take_redo(id).unwrap()),
            false => self.history.take(),
        };
        let Some((undo, running)) = taken else {
            return;
        };
        self.crossed |= self.killed.is_some_and(|was| was != redo);
        let what = if redo { "Redo" } else { "Undo" };
        if kill {
            let steps = undo.run(false);
            let went = self.pick(steps.len() + 1);
            // Killed between a file and its record, as one of them left the bin or came there.
            let half = self.pick(3) == 0;
            self.trail.push(format!("{what} killed after {went} of {}, {half}", steps.len()));
            for (i, step) in steps.iter().take(went).enumerate() {
                let records = self.records();
                let done = step.reverse(Some(&self.bins), &mut Reversed::default());
                assert!(done.is_ok() || self.crossed, "{done:?} {self}");
                if half && i + 1 == went {
                    for (record, _) in self.records().iter().filter(|r| !records.contains(r)) {
                        let item = record.with_extension("");
                        let item =
                            self.dir.path().join("Trash/files").join(item.file_name().unwrap());
                        std::fs::rename(&item, step.step.path()).unwrap();
                    }
                    for (path, text) in records.into_iter().filter(|(p, _)| !p.exists()) {
                        std::fs::write(path, text).unwrap();
                    }
                }
            }
            self.killed = Some(redo);
            return;
        }
        self.trail.push(what.into());
        let (done, error, reversed) = undo.reverse(Some(&self.bins), false);
        let said: Vec<_> = reversed.passed.iter().map(|p| p.line.clone()).collect();
        self.history.put_back(undo, running, done, error.as_ref(), reversed);
        self.killed = None;
        if !self.crossed {
            self.at = if redo { self.at + 1 } else { self.at - 1 };
            assert!(error.is_none() && said.is_empty(), "{error:?} {said:?} {self}");
            assert_eq!(self.files(), self.states[self.at], "{self}");
        }
    }

    /// Every text is there once, in a folder or in the bin.
    fn check_end(&self) {
        let (files, bin) = (self.files(), self.dir.path().join("Trash/files"));
        let binned = bin.read_dir().into_iter().flatten().map(|e| e.unwrap().path());
        let binned: Vec<_> = binned.map(|p| std::fs::read_to_string(p).unwrap()).collect();
        for n in 1..=self.written {
            let text = format!("text {n}");
            let there = files.values().chain(&binned).filter(|t| **t == text).count();
            assert_eq!(there, 1, "{text} {self}");
        }
    }

    fn run(seed: u64) {
        let mut w = World::new(seed);
        for _ in 0..8 {
            let (redo, kill) = (w.pick(2) == 0, w.pick(2) == 0);
            // One that was killed is mostly tried again at once.
            let redo = if w.pick(4) > 0 { w.killed.unwrap_or(redo) } else { redo };
            w.turn(redo, kill);
        }
        // An entry that fails for now stays, however often it is tried.
        for _ in 0..20 {
            w.turn(false, false);
        }
        assert!(w.crossed || w.at == 0, "{w}");
        w.check_end();
    }
}

impl std::fmt::Display for World {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "after {:#?}", self.trail)
    }
}

#[test]
fn an_undo_or_redo_killed_at_any_step_ends_as_if_it_had_not_been() {
    (0..150).for_each(World::run);
}

#[test]
#[ignore = "keeps the CPU busy for REPRISE_UNDO_SECONDS; run it in a small scope"]
fn random_kills_for_a_while() {
    let seconds = std::env::var("REPRISE_UNDO_SECONDS").expect("REPRISE_UNDO_SECONDS");
    let end = Instant::now() + Duration::from_secs(seconds.parse().expect("a number of seconds"));
    let ran = (1_000..).take_while(|_| Instant::now() < end).map(World::run).count();
    println!("{ran} histories");
}
