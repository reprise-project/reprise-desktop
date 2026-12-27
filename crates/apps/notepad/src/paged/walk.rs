//! A walk over a [`Paged`] file on a thread of its own, through its own fd, with progress and a
//! cancel. The window takes back the counts it made when it ends.

use super::{Page, Paged};
use crate::Stamp;
use reprisekit::controls::multiedit::{self, FindOpts, MultiEdit, Pos};
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

/// Also while a walk is stuck in a read.
const WAKE_EVERY: Duration = Duration::from_millis(100);
/// How long a program quitting mid-walk waits for a copy to remove its temp file.
const QUIT_WAIT: Duration = Duration::from_secs(3);
/// What a copy writes between two looks at the cancel.
const COPY_STEP: u64 = 16 << 20;

pub(crate) enum Task {
    /// Count the pages up to page `k` and read it.
    Turn(usize),
    /// 0-based.
    GoTo(u64),
    /// Find `query` in every page but `shown`, in the search's order from it. With `past` a match
    /// that runs from the end of `shown` into the next page comes last.
    Find { query: String, opts: FindOpts, shown: usize, past: bool },
    /// Copy the bytes up to the file's size when opened, unless the target is that file, and open
    /// the copy. It replaces only the file given, None for a free name.
    Copy(PathBuf, Option<std::fs::Metadata>),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// A match on page `k`.
    Hit(usize, (Pos, Pos)),
    /// A match starting on page `k` at a place on its last line and going on on the next page.
    Across(usize, Pos),
    Miss,
}

pub(crate) enum Outcome {
    Page(Page),
    /// The page and line of a Go To; `None` past the last line.
    Located(Option<(usize, usize)>),
    Found(Found),
    Copied(Box<io::Result<(Paged, Option<Stamp>)>>),
    /// Another file has the copy's name by now, and stays.
    Taken,
    /// The text of its box.
    NotCopied(String),
    Cancelled,
    Failed(io::Error),
}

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
    /// Stuck: dropping it does not wait.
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

    /// The work waits for a send on `gate` first.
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

    /// `work` is `total` steps long.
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
        let ctl = Ctl { shared: shared.clone() };
        let (ticks, tick) = (shared.clone(), wake.clone());
        std::thread::Builder::new().name("notepad-walk-tick".into()).spawn(move || {
            std::thread::sleep(WAKE_EVERY);
            while !ticks.over.load(Ordering::Relaxed) {
                tick();
                std::thread::sleep(WAKE_EVERY);
            }
        })?;
        let walking = shared.clone();
        let spawned = std::thread::Builder::new().name("notepad-walk".into()).spawn(move || {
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
        Ok(Walk { shared, total, ended, started: Instant::now(), abandoned: false })
    }

    /// The view has the counts the walk made. A walk whose thread died ends failed.
    pub(crate) fn poll(&mut self) -> Option<(Option<Paged>, Outcome)> {
        match self.ended.try_recv() {
            Ok((p, outcome)) => Some((Some(p), outcome)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some((None, lost())),
        }
    }

    pub(crate) fn wait_for(&mut self, wait: Duration) -> Option<(Option<Paged>, Outcome)> {
        match self.ended.recv_timeout(wait) {
            Ok((p, outcome)) => Some((Some(p), outcome)),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some((None, lost())),
        }
    }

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

    pub(crate) fn percent(&self) -> u64 {
        let done = self.shared.done.load(Ordering::Relaxed);
        (done.saturating_mul(100) / self.total.max(1)).min(100)
    }

    pub(crate) fn started(&self) -> Instant {
        self.started
    }

    /// Stuck in a read: dropping it no longer waits.
    pub(crate) fn abandon(&mut self) {
        self.abandoned = true;
    }
}

/// Waits a moment for a copy to clean up. A stuck walk goes on alone, and its fd closes when its
/// read returns.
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

fn total(p: &Paged, task: &Task) -> u64 {
    match task {
        Task::Turn(k) => (*k as u64 + 2).saturating_sub(p.counted() as u64),
        Task::GoTo(_) | Task::Find { .. } => p.count() as u64,
        Task::Copy(..) => p.len(),
    }
}

fn lost() -> Outcome {
    Outcome::Failed(io::Error::other(reprisekit::tr!("read-stopped")))
}

/// Cancelled even when the work read on past the Cancel, but for a copy that finished: its target
/// is written.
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

    /// Fails once the walk is cancelled.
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
        Task::Find { query, opts, shown, past } => {
            find(p, &query, &opts, shown, past, ctl).map(Outcome::Found)
        }
        Task::Copy(to, there) => {
            let fill = |out: &std::fs::File| copy(p, out, ctl);
            if !p.is(&to)
                && let Err(e) = reprisefs::ops::write_document_with(&to, there.as_ref(), fill)
            {
                return match e.kind() {
                    io::ErrorKind::UnexpectedEof | io::ErrorKind::Interrupted => Err(e),
                    io::ErrorKind::WouldBlock => Ok(Outcome::Taken),
                    // The file stands where the copy ended: a read that fails there ended it.
                    _ => (&p.file)
                        .read(&mut [0])
                        .map(|_| Outcome::NotCopied(crate::saving::unsaved(&to, &e))),
                };
            }
            let opened = Paged::open(&to, Some(p.encoding()), p.page_bytes())
                .map(|copy| (copy, Stamp::of(&to)));
            Ok(Outcome::Copied(Box::new(opened)))
        }
    }
}

/// Also searches where a page cut inside a line meets the next one, the page shown last.
fn find(
    p: &mut Paged,
    query: &str,
    opts: &FindOpts,
    shown: usize,
    past: bool,
    ctl: &Ctl,
) -> io::Result<Found> {
    let n = p.count();
    let order: Box<dyn Iterator<Item = usize>> = match opts.down {
        true => Box::new((shown + 1..n).chain(0..shown)),
        false => Box::new((0..shown).rev().chain((shown + 1..n).rev())),
    };
    let here = (shown, p.read(shown)?);
    let (mut last, mut behind) = (None, None);
    for (done, k) in order.enumerate() {
        ctl.step(done as u64)?;
        let page = (k, p.read(k)?);
        match seam(last.as_ref().unwrap_or(&here), &page, query, opts) {
            met if past && last.is_none() => behind = met,
            Some(found) => return Ok(found),
            None => {}
        }
        if may_hold(&page.1.text, query, opts.match_case) {
            let held = MultiEdit::new(&page.1.text);
            let lines = held.lines();
            let from = match opts.down {
                true => Pos::default(),
                false => Pos { line: lines.len() - 1, col: lines.last().map_or(0, String::len) },
            };
            if let Some(hit) = multiedit::find(lines, query, from, opts) {
                return Ok(Found::Hit(k, hit));
            }
        }
        last = Some(page);
    }
    // The window looks through the page shown after a miss, and a match there comes before.
    let behind = behind.filter(|_| !may_hold(&here.1.text, query, opts.match_case));
    Ok(last.and_then(|last| seam(&last, &here, query, opts)).or(behind).unwrap_or(Found::Miss))
}

/// The match between two numbered pages searched one after the other, when they meet in the file.
fn seam(
    before: &(usize, Page),
    after: &(usize, Page),
    query: &str,
    opts: &FindOpts,
) -> Option<Found> {
    let ((k, page), (next_k, next)) = match opts.down {
        true => (before, after),
        false => (after, before),
    };
    (k + 1 == *next_k).then(|| across(page, next, query, opts))?.map(|at| Found::Across(*k, at))
}

/// Where on `page`, cut inside its last line, a match starts that ends on the `next` one.
fn across(page: &Page, next: &Page, query: &str, opts: &FindOpts) -> Option<Pos> {
    let reach = query.chars().count().saturating_sub(1);
    if reach == 0 || !page.cut {
        return None;
    }
    let last = page.text.rsplit('\n').next().unwrap_or("");
    let tail_at = last.char_indices().rev().nth(reach - 1).map_or(0, |(i, _)| i);
    let tail = &last[tail_at..];
    let head: String = next.text.chars().take_while(|&c| c != '\n').take(reach).collect();
    let seam = [format!("{tail}{head}")];
    let mut from = Pos::default();
    let forward = FindOpts { down: true, ..opts.clone() };
    while let Some((s, e)) = multiedit::find(&seam, query, from, &forward) {
        if s.col >= tail.len() {
            break;
        }
        if e.col > tail.len() {
            return Some(Pos {
                line: page.text.matches('\n').count(),
                col: last.len() - tail.len() + s.col,
            });
        }
        from =
            Pos { line: 0, col: s.col + seam[0][s.col..].chars().next().map_or(1, char::len_utf8) };
    }
    None
}

/// Up to the size when opened; a file that shrank since fails the copy.
fn copy(p: &Paged, out: &std::fs::File, ctl: &Ctl) -> io::Result<()> {
    use std::io::Seek;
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

/// Never false when [`multiedit::find`] would find a match, as both compare by each character's
/// lowercase.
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
