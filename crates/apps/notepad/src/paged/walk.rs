//! A walk over a [`Paged`] file (a page turn, a count, Go To, Find, a copy) on a thread of its
//! own, through its own fd, with how far it got and a cancel. The window takes back the counts
//! the walk made, and a change to the file it saw, when it ends.

use super::{Page, Paged};
use crate::Stamp;
use reprisekit::controls::multiedit::{self, FindOpts, MultiEdit, Pos};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

/// How often a walk wakes the window to show how far it got, a walk stuck in a read included.
const WAKE_EVERY: Duration = Duration::from_millis(100);
/// How long a program quitting mid-walk waits for a copy to remove its temp file.
const QUIT_WAIT: Duration = Duration::from_secs(3);
/// What a copy writes between two looks at the cancel.
const COPY_STEP: u64 = 16 << 20;

pub(crate) enum Task {
    /// Count the pages up to page `k` and read it.
    Turn(usize),
    /// Find the page of 0-based line `line`.
    GoTo(u64),
    /// Find `query` in every page but `shown`, in the search's order from it.
    Find {
        query: String,
        opts: FindOpts,
        shown: usize,
    },
    /// Copy the file's bytes, up to its size when opened, to the file at `to`, unless `to` is
    /// that file, and open the copy as the view goes on from it.
    Copy(PathBuf),
}

/// What a Find walk found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// A match on page `k`.
    Hit(usize, (Pos, Pos)),
    /// A match starting on page `k` at a place on its last line and going on on the next page.
    Across(usize, Pos),
    Miss,
}

pub(crate) enum Outcome {
    /// The page a turn read.
    Page(Page),
    /// The page and line of a Go To; `None` past the last line.
    Located(Option<(usize, usize)>),
    Found(Found),
    /// The copy, opened, and its stamp.
    Copied(Box<io::Result<(Paged, Option<Stamp>)>>),
    Cancelled,
    Failed(io::Error),
}

/// What the walk shares with the window.
struct Shared {
    cancel: AtomicBool,
    done: AtomicU64,
    /// The walk ended or the window let it go: the wakes stop.
    over: AtomicBool,
}

pub(crate) struct Walk {
    shared: Arc<Shared>,
    total: u64,
    ended: Receiver<(Paged, Outcome)>,
    started: Instant,
    /// Given up as stuck: dropping it does not wait for it.
    abandoned: bool,
}

impl Walk {
    /// Starts `task` on a clone of `paged`; `wake` is called as it goes and once it ends.
    pub(crate) fn start(
        paged: &Paged,
        task: Task,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Walk> {
        let p = paged.try_clone()?;
        let total = total(&p, &task);
        Walk::spawn(p, total, move |p, ctl| run(p, task, ctl), wake)
    }

    /// [`Walk::start`] whose work waits for a send on `gate` first, as a disk that does not
    /// answer would.
    #[cfg(test)]
    pub(crate) fn gated(
        paged: &Paged,
        task: Task,
        gate: std::sync::mpsc::Receiver<()>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Walk> {
        let p = paged.try_clone()?;
        let total = total(&p, &task);
        let work = move |p: &mut Paged, ctl: &Ctl| {
            let _ = gate.recv();
            run(p, task, ctl)
        };
        Walk::spawn(p, total, work, wake)
    }

    /// Runs `work` over `p` on a thread of its own, `total` steps long, and wakes the window
    /// every [`WAKE_EVERY`] until it ends.
    pub(super) fn spawn(
        mut p: Paged,
        total: u64,
        work: impl FnOnce(&mut Paged, &Ctl) -> io::Result<Outcome> + Send + 'static,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Walk> {
        let shared = Arc::new(Shared {
            cancel: AtomicBool::new(false),
            done: AtomicU64::new(0),
            over: AtomicBool::new(false),
        });
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let (tx, ended) = std::sync::mpsc::channel();
        let ctl = Ctl {
            shared: shared.clone(),
        };
        let (ticks, tick) = (shared.clone(), wake.clone());
        std::thread::Builder::new()
            .name("notepad-walk-tick".into())
            .spawn(move || {
                std::thread::sleep(WAKE_EVERY);
                while !ticks.over.load(Ordering::Relaxed) {
                    tick();
                    std::thread::sleep(WAKE_EVERY);
                }
            })?;
        let walking = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("notepad-walk".into())
            .spawn(move || {
                let outcome = ended_as(work(&mut p, &ctl), ctl.cancelled());
                if !ctl.cancelled() {
                    p.look_for_change();
                }
                walking.over.store(true, Ordering::Relaxed);
                let _ = tx.send((p, outcome));
                wake();
            });
        if let Err(e) = spawned {
            shared.over.store(true, Ordering::Relaxed);
            return Err(e);
        }
        Ok(Walk {
            shared,
            total,
            ended,
            started: Instant::now(),
            abandoned: false,
        })
    }

    /// The walk's end once it came, with the view it counted in; a walk whose thread died
    /// ends failed.
    pub(crate) fn poll(&mut self) -> Option<(Option<Paged>, Outcome)> {
        match self.ended.try_recv() {
            Ok((p, outcome)) => Some((Some(p), outcome)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some((None, lost())),
        }
    }

    /// The walk's end if it comes within `wait`, as [`Walk::poll`] gives it.
    pub(crate) fn wait_for(&mut self, wait: Duration) -> Option<(Option<Paged>, Outcome)> {
        match self.ended.recv_timeout(wait) {
            Ok((p, outcome)) => Some((Some(p), outcome)),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some((None, lost())),
        }
    }

    /// Waits for the walk's end.
    #[cfg(test)]
    pub(crate) fn wait(&mut self) -> (Option<Paged>, Outcome) {
        match self.ended.recv() {
            Ok((p, outcome)) => (Some(p), outcome),
            Err(_) => (None, lost()),
        }
    }

    pub(crate) fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }

    pub(crate) fn abandoned(&self) -> bool {
        self.abandoned
    }

    /// How far it got, in percent.
    pub(crate) fn percent(&self) -> u64 {
        let done = self.shared.done.load(Ordering::Relaxed);
        (done.saturating_mul(100) / self.total.max(1)).min(100)
    }

    pub(crate) fn started(&self) -> Instant {
        self.started
    }

    /// Lets a walk stuck in a read go: dropping it no longer waits, and its end is never taken.
    pub(crate) fn abandon(&mut self) {
        self.abandoned = true;
    }
}

/// A program quitting mid-walk cancels it and waits a moment for a copy to clean up; a walk
/// given up as stuck goes on alone, and its fd closes when its read returns.
impl Drop for Walk {
    fn drop(&mut self) {
        self.cancel();
        self.shared.over.store(true, Ordering::Relaxed);
        if self.abandoned {
            return;
        }
        match self.ended.recv_timeout(QUIT_WAIT) {
            Ok(_) | Err(RecvTimeoutError::Disconnected) => {}
            Err(RecvTimeoutError::Timeout) => log::warn!("a walk did not stop in time"),
        }
    }
}

/// How many steps `task` takes over `p`.
fn total(p: &Paged, task: &Task) -> u64 {
    match task {
        Task::Turn(k) => (*k as u64 + 2).saturating_sub(p.counted() as u64),
        Task::GoTo(_) | Task::Find { .. } => p.count() as u64,
        Task::Copy(_) => p.len(),
    }
}

fn lost() -> Outcome {
    Outcome::Failed(io::Error::other("the walk stopped"))
}

/// How a walk whose work gave `ran` ended: a cancelled walk was cancelled, even one that read
/// on past the Cancel, but for a copy that finished, whose target is written.
pub(super) fn ended_as(ran: io::Result<Outcome>, cancelled: bool) -> Outcome {
    match ran {
        Ok(Outcome::Copied(c)) => Outcome::Copied(c),
        Ok(_) | Err(_) if cancelled => Outcome::Cancelled,
        Ok(o) => o,
        Err(e) => Outcome::Failed(e),
    }
}

/// The walk's side of [`Shared`].
pub(super) struct Ctl {
    shared: Arc<Shared>,
}

impl Ctl {
    fn cancelled(&self) -> bool {
        self.shared.cancel.load(Ordering::Relaxed)
    }

    /// `done` of the walk's total is done; fails once the walk is cancelled.
    fn step(&self, done: u64) -> io::Result<()> {
        self.shared.done.store(done, Ordering::Relaxed);
        match self.cancelled() {
            true => Err(io::ErrorKind::Interrupted.into()),
            false => Ok(()),
        }
    }
}

fn run(p: &mut Paged, task: Task, ctl: &Ctl) -> io::Result<Outcome> {
    match task {
        Task::Turn(k) => {
            let from = p.counted();
            while p.counted() <= k.min(p.count() - 1) {
                ctl.step((p.counted() - from) as u64)?;
                p.count_next()?;
            }
            ctl.step((p.counted() - from) as u64)?;
            p.read(k).map(Outcome::Page)
        }
        Task::GoTo(line) => loop {
            ctl.step(p.counted() as u64)?;
            match p.locate(line)? {
                Some(at) => return Ok(Outcome::Located(at)),
                None => p.count_next()?,
            }
        },
        Task::Find { query, opts, shown } => find(p, &query, &opts, shown, ctl).map(Outcome::Found),
        Task::Copy(to) => {
            if !p.is(&to) {
                reprisefs::ops::write_document_with(&to, |out| copy(p, out, ctl))?;
            }
            let opened = Paged::open(&to, Some(p.encoding()), p.page_bytes())
                .map(|copy| (copy, Stamp::of(&to)));
            Ok(Outcome::Copied(Box::new(opened)))
        }
    }
}

/// Searches every page but `shown` in the search's order from it, and the place where each page
/// cut inside a line meets the next.
fn find(p: &mut Paged, query: &str, opts: &FindOpts, shown: usize, ctl: &Ctl) -> io::Result<Found> {
    let n = p.count();
    let order: Box<dyn Iterator<Item = usize>> = match opts.down {
        true => Box::new((shown + 1..n).chain(0..shown)),
        false => Box::new((0..shown).rev().chain((shown + 1..n).rev())),
    };
    if opts.down
        && let Some(at) = across(p, shown, query, opts)?
    {
        return Ok(Found::Across(shown, at));
    }
    for (done, k) in order.enumerate() {
        ctl.step(done as u64)?;
        if !opts.down
            && let Some(at) = across(p, k, query, opts)?
        {
            return Ok(Found::Across(k, at));
        }
        let page = p.read(k)?;
        if may_hold(&page.text, query, opts.match_case) {
            let held = MultiEdit::new(&page.text);
            let lines = held.lines();
            let from = match opts.down {
                true => Pos::default(),
                false => Pos {
                    line: lines.len() - 1,
                    col: lines.last().map_or(0, String::len),
                },
            };
            if let Some(hit) = multiedit::find(lines, query, from, opts) {
                return Ok(Found::Hit(k, hit));
            }
        }
        if opts.down
            && let Some(at) = across(p, k, query, opts)?
        {
            return Ok(Found::Across(k, at));
        }
    }
    Ok(Found::Miss)
}

/// A match of `query` that starts on page `k`'s last line and ends on the next page, where page
/// `k` is cut inside a line: where on page `k` it starts.
fn across(p: &mut Paged, k: usize, query: &str, opts: &FindOpts) -> io::Result<Option<Pos>> {
    let reach = query.chars().count().saturating_sub(1);
    if reach == 0 || k + 1 >= p.count() {
        return Ok(None);
    }
    let page = p.read(k)?;
    if !page.cut {
        return Ok(None);
    }
    let next = p.read(k + 1)?;
    let last = page.text.rsplit('\n').next().unwrap_or("");
    let tail_at = last
        .char_indices()
        .rev()
        .nth(reach - 1)
        .map_or(0, |(i, _)| i);
    let tail = &last[tail_at..];
    let head: String = next
        .text
        .chars()
        .take_while(|&c| c != '\n')
        .take(reach)
        .collect();
    let seam = [format!("{tail}{head}")];
    let mut from = Pos::default();
    let forward = FindOpts {
        down: true,
        ..opts.clone()
    };
    while let Some((s, e)) = multiedit::find(&seam, query, from, &forward) {
        if s.col >= tail.len() {
            break;
        }
        if e.col > tail.len() {
            return Ok(Some(Pos {
                line: page.text.matches('\n').count(),
                col: last.len() - tail.len() + s.col,
            }));
        }
        from = Pos {
            line: 0,
            col: s.col + seam[0][s.col..].chars().next().map_or(1, char::len_utf8),
        };
    }
    Ok(None)
}

/// Copies the file's bytes up to its size when opened into `out`, in steps that look at the
/// cancel; a file that shrank since fails the copy.
fn copy(p: &Paged, out: &std::fs::File, ctl: &Ctl) -> io::Result<()> {
    use std::io::{Read, Seek};
    let mut src = &p.file;
    src.seek(io::SeekFrom::Start(0))?;
    let mut done = 0;
    while done < p.len() {
        ctl.step(done)?;
        let step = (p.len() - done).min(COPY_STEP);
        let copied = io::copy(&mut src.take(step), &mut { out })?;
        if copied == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the file shrank since it was opened",
            ));
        }
        done += copied;
    }
    Ok(())
}

/// Whether `text` may hold a match of `query`: never false when [`multiedit::find`] would find
/// one, as both compare by each character's lowercase.
pub(super) fn may_hold(text: &str, query: &str, match_case: bool) -> bool {
    if match_case {
        return text.contains(query);
    }
    let fold = |s: &str| match s.is_ascii() {
        true => s.to_ascii_lowercase(),
        false => s.chars().flat_map(char::to_lowercase).collect(),
    };
    fold(text).contains(&fold(query))
}
