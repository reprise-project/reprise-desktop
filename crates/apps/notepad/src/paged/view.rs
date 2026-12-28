//! The window over a [`Paged`] file, and the box a long walk shows with its Cancel.

use super::walk::{Found, Outcome, Task, Walk};
use super::{Change, Page, Paged};
use crate::{Ask, Notepad, Stamp};
use repriseapp::{Reply, WinId};
use reprisefs::netshare::shown_path;
use reprisekit::controls::multiedit::{self, FindOpts, MultiEdit, MultiKey, Pos, View};
use reprisekit::tr;
use reprisexdg::worker::WAIT;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// After a Cancel, before the window says the read is stuck.
const STUCK_AFTER: Duration = Duration::from_secs(2);

/// Where a page turn puts the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum At {
    Top,
    /// The start of the last line.
    Bottom,
    End,
    Line(usize),
    /// Or as near as the page has.
    Pos(Pos),
}

/// A walk under way and what its end does.
pub(crate) struct Walking {
    walk: Walk,
    then: Then,
    /// The box's text, without the percent.
    doing: String,
    /// The window that asked, whose boxes its end raises.
    over: WinId,
    cancelled_at: Option<Instant>,
}

enum Then {
    /// Select a found match; `goto` closes Go To.
    Turn {
        k: usize,
        at: At,
        select: Option<(Pos, Pos)>,
        goto: bool,
    },
    GoTo,
    Find(String, FindOpts),
    Copy(PathBuf),
}

impl Notepad {
    /// On the loop and without a size check; `page_bytes` is a multiple of 4.
    #[cfg(test)]
    pub(crate) fn open_paged_with(
        &mut self,
        path: &Path,
        read_as: Option<crate::document::Encoding>,
        page_bytes: u64,
    ) {
        match Paged::open(path, read_as, page_bytes) {
            Ok(mut p) => {
                let first = p.read(0);
                self.show_paged_from(p, first, path, Stamp::of(path));
            }
            Err(e) => self.open_failed(path, &e, None, None),
        }
    }

    /// `first` is the first page. False, saying why, for a failed read.
    pub(crate) fn show_paged_from(
        &mut self,
        paged: Paged,
        first: io::Result<Page>,
        path: &Path,
        stamp: Option<Stamp>,
    ) -> bool {
        let page = match first {
            Ok(page) => page,
            Err(e) => {
                self.paged_failed(&e);
                return false;
            }
        };
        self.recent.record(path);
        self.format = paged.format();
        self.stamped_anew(stamp);
        self.adopt_origin(None);
        self.path = Some(path.to_path_buf());
        self.open = None;
        self.paged = Some(paged);
        self.show_page(page, At::Top, None);
        true
    }

    fn show_page(&mut self, page: Page, at: At, select: Option<(Pos, Pos)>) {
        self.edit = MultiEdit::new(&page.text);
        self.edit.set_read_only(true);
        let lines = self.edit.lines();
        let last = lines.len() - 1;
        let pos = match at {
            At::Top => Pos::default(),
            At::Bottom => Pos { line: last, col: 0 },
            At::End => Pos { line: last, col: lines[last].len() },
            At::Line(line) => Pos { line: line.min(last), col: 0 },
            At::Pos(pos) => {
                let line = pos.line.min(last);
                Pos { line, col: pos.col.min(lines[line].len()) }
            }
        };
        let select = select.map(|(s, e)| {
            let end = lines.get(e.line).map_or(e.col, String::len);
            let e = Pos { col: e.col.min(end), ..e };
            (s, e)
        });
        self.edit.place(pos, false);
        if let Some((s, e)) = select {
            self.edit.select(s, e);
        }
        self.view = View::default();
        self.sync_menus();
    }

    /// Reads page `k` on a walk that first counts the pages before it. A counted page is waited for
    /// up to [`WAIT`], so a turn on a disk that answers shows at once. False when the read failed:
    /// the page shown stays.
    pub(crate) fn turn_to(&mut self, k: usize, at: At) -> bool {
        self.turn_selecting(k, at, None)
    }

    fn turn_selecting(&mut self, k: usize, at: At, select: Option<(Pos, Pos)>) -> bool {
        self.turn(k, at, select, false, Instant::now() + WAIT)
    }

    /// Waits for a counted page until `until`; `goto` closes Go To once the page shows.
    fn turn(
        &mut self,
        k: usize,
        at: At,
        select: Option<(Pos, Pos)>,
        goto: bool,
        until: Instant,
    ) -> bool {
        let Some(p) = self.paged.as_ref() else {
            return false;
        };
        let k = k.min(p.count() - 1);
        let counted = p.first_line(k).is_some();
        let doing = self.walk_doing(counted);
        let then = Then::Turn { k, at, select, goto };
        let started = self.walk(Task::Turn(k), then, doing);
        if started && counted {
            self.settle_walk(until);
        }
        started
    }

    fn walk_doing(&self, counted: bool) -> String {
        match counted {
            true => tr!("paged-reading", name = self.doc_name()),
            false => tr!("paged-counting", name = self.doc_name()),
        }
    }

    /// Waits until `until` for the walk under way to end. A walk that its end starts shares the
    /// wait.
    fn settle_walk(&mut self, until: Instant) {
        let wait = until.saturating_duration_since(Instant::now());
        let ended = (self.walking.as_mut()).and_then(|w| w.walk.wait_for(wait));
        if let Some((counted, outcome)) = ended {
            self.walk_ended(counted, outcome, Some(until));
        }
    }

    /// Ctrl+Home and Ctrl+End. Whether the key was taken.
    pub(crate) fn paged_jump(&mut self, key: &MultiKey) -> bool {
        let Some((page, count)) = self.paged.as_ref().map(|p| (p.page, p.count())) else {
            return false;
        };
        let (to, at) = match key {
            MultiKey::DocHome { select: false } => (0, At::Top),
            MultiKey::DocEnd { select: false } => (count - 1, At::End),
            _ => return false,
        };
        to != page && self.turn_to(to, at)
    }

    /// A move that left the caret in place at an edge of the page shows the next page that way.
    /// Whether it did.
    pub(crate) fn paged_edge(&mut self, key: &MultiKey) -> bool {
        let Some((page, count)) = self.paged.as_ref().map(|p| (p.page, p.count())) else {
            return false;
        };
        match key {
            MultiKey::Down { select: false } | MultiKey::PageDown { select: false, .. }
                if page + 1 < count =>
            {
                self.turn_to(page + 1, At::Top)
            }
            MultiKey::Up { select: false } | MultiKey::PageUp { select: false, .. } if page > 0 => {
                self.turn_to(page - 1, At::Bottom)
            }
            _ => false,
        }
    }

    fn paged_failed(&mut self, e: &io::Error) {
        log::warn!("read a page: {e}");
        let text = tr!(
            "paged-read-failed",
            name = self.doc_name(),
            error = reprisekit::ioerr::why_ended(e)
        );
        self.fail(&text);
    }

    /// Once, for a change a walk saw.
    fn note_change(&mut self) {
        let Some(change) = self.paged.as_mut().and_then(Paged::take_change) else {
            return;
        };
        let how = match change {
            Change::Grown => "grown",
            Change::Other => "other",
        };
        let text = tr!("paged-changed", name = self.doc_name(), how = how);
        self.fail(&text);
    }

    /// The page shown from the selection on, then on a walk the other pages in the search's
    /// direction, then the page shown from its other end. Whether a match is selected now; a walk
    /// selects one when it ends.
    pub(crate) fn find_paged(&mut self, query: &str, opts: &FindOpts) -> Option<bool> {
        let shown = self.paged.as_ref()?.page;
        let (start, end) = self.edit.selection();
        let from = if opts.down { end } else { start };
        if let Some((s, e)) = multiedit::find(self.edit.lines(), query, from, opts) {
            self.edit.select(s, e);
            return Some(true);
        }
        let doing = tr!("paged-searching", name = self.doc_name(), query = query);
        let past = opts.down && from == self.edit.end();
        let task = Task::Find { query: query.to_string(), opts: opts.clone(), shown, past };
        self.walk(task, Then::Find(query.to_string(), opts.clone()), doing);
        Some(false)
    }

    /// The other pages had no match: the page shown from its other end.
    fn find_around(&mut self, query: &str, opts: &FindOpts) {
        let lines = self.edit.lines();
        let around = match opts.down {
            true => Pos::default(),
            false => Pos { line: lines.len() - 1, col: lines.last().map_or(0, String::len) },
        };
        if let Some((s, e)) = multiedit::find(lines, query, around, opts) {
            self.edit.select(s, e);
            return;
        }
        let b = self.notfound_box(query);
        self.ask(b, Ask::NotFound);
    }

    /// `line` is 1-based from the file's start. Whether Go To closed now; else the walk's end
    /// closes it.
    pub(crate) fn go_to_paged(&mut self, line: u64) -> Option<bool> {
        let counted = self.paged.as_ref()?.counted_page_of(line - 1).is_some();
        let doing = self.walk_doing(counted);
        if self.walk(Task::GoTo(line - 1), Then::GoTo, doing) && counted {
            self.settle_walk(Instant::now() + WAIT);
        }
        Some(self.goto.is_none())
    }

    /// 0-based, in the whole file.
    pub(crate) fn file_line(&self) -> u64 {
        let first =
            (self.paged.as_ref()).and_then(|p| p.first_line(p.page)).map_or(0, |(line, _)| line);
        first + self.edit.caret().line as u64
    }

    /// A line longer than a page starts on an earlier page: its characters there.
    pub(crate) fn file_col_before(&self) -> u64 {
        match self.edit.caret().line {
            0 => (self.paged.as_ref()).and_then(|p| p.first_line(p.page)).map_or(0, |(_, col)| col),
            _ => 0,
        }
    }

    /// Copies the bytes on disk, up to the size when opened, on a walk and opens the copy; no copy
    /// when `path` is that very file. The copy replaces only `there`.
    pub(crate) fn saveas_paged(
        &mut self,
        path: PathBuf,
        there: Option<std::fs::Metadata>,
    ) -> Option<Reply> {
        self.paged.as_ref()?;
        let doing = tr!("paged-copying", name = self.doc_name(), path = shown_path(&path));
        self.walk(Task::Copy(path.clone(), there), Then::Copy(path), doing);
        Some(Reply::redraw_all())
    }

    /// The view goes on from the copy, on the same page.
    fn copied(&mut self, path: PathBuf, opened: io::Result<(Paged, Option<Stamp>)>) {
        self.recent.record(&path);
        self.adopt_copy(&path, opened);
        self.close_saveas();
    }

    pub(super) fn adopt_copy(&mut self, path: &Path, opened: io::Result<(Paged, Option<Stamp>)>) {
        let Some(old) = self.paged.take() else {
            return;
        };
        let (k, caret) = (old.page, self.edit.caret());
        match opened {
            Ok((mut p, stamp)) => {
                p.take_counts(&old);
                self.paged = Some(p);
                self.path = Some(path.to_path_buf());
                self.stamped_anew(stamp);
                self.turn_to(k, At::Pos(caret));
            }
            Err(e) => {
                log::warn!("reopen {}: {e}", path.display());
                let text = tr!(
                    "paged-follow-failed",
                    name = self.doc_name(),
                    path = shown_path(path),
                    error = reprisekit::ioerr::why_ended(&e)
                );
                self.paged = Some(old);
                self.fail(&text);
            }
        }
    }

    /// The box comes up once the walk runs past [`SHOW_AFTER`]. Whether the walk started.
    fn walk(&mut self, task: Task, then: Then, doing: String) -> bool {
        let Some(p) = self.paged.as_ref() else {
            return false;
        };
        let wake = repriseapp::waker().waking();
        #[cfg(test)]
        let started = match self.walk_gate.take() {
            Some(gate) => Walk::gated(p, task, gate, wake),
            None => Walk::start(p, task, wake),
        };
        #[cfg(not(test))]
        let started = Walk::start(p, task, wake);
        match started {
            Ok(walk) => {
                let over = self.event_win;
                self.walking = Some(Walking { walk, then, doing, over, cancelled_at: None });
                true
            }
            Err(e) => {
                self.paged_failed(&e);
                false
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn walking(&self) -> bool {
        self.walking.is_some()
    }

    /// All input, but the close box once the walk was cancelled, so a read stuck on a hung disk
    /// cannot keep the window open.
    pub(crate) fn walk_holds(&self, ev: &repriseapp::Event) -> bool {
        self.walking.as_ref().is_some_and(|w| {
            w.cancelled_at.is_none() || !matches!(ev, repriseapp::Event::CloseRequest)
        })
    }

    /// On a wake at `now`: ends a walk that ended, else brings up or updates its box.
    pub(crate) fn walk_woke_at(&mut self, now: Instant) -> bool {
        let name = self.doc_name();
        let Some(w) = self.walking.as_mut() else {
            return false;
        };
        if let Some((counted, outcome)) = w.walk.poll() {
            self.walk_ended(counted, outcome, None);
            return true;
        }
        if let Some(at) = w.cancelled_at {
            if w.walk.abandoned() || now.saturating_duration_since(at) < STUCK_AFTER {
                return false;
            }
            w.walk.abandon();
            let over = w.over;
            let b = self.warn_box(tr!("paged-stuck", name = name));
            self.asks.ask_over(over, b, Ask::Walk);
            return true;
        }
        let text =
            tr!("paged-walk", doing = w.doing.clone(), percent = w.walk.percent().to_string());
        let due = now.saturating_duration_since(w.walk.started()) >= SHOW_AFTER;
        let over = w.over;
        let up = (self.asks.iter_mut()).find(|(_, ask)| matches!(ask, Ask::Walk));
        match up {
            Some((b, _)) => b.fields.text = text,
            None if due => {
                let b = self.info_box(text).buttons(vec![reprisekit::kit_tr!("cancel")], 0);
                self.asks.ask_over(over, b, Ask::Walk);
            }
            None => return false,
        }
        true
    }

    /// By Cancel, Escape or its close box.
    pub(crate) fn walk_cancelled(&mut self) -> Reply {
        if let Some(w) = &mut self.walking {
            w.walk.cancel();
            w.cancelled_at.get_or_insert_with(Instant::now);
        }
        Reply::redraw_all()
    }

    /// `settling` is the wait a page turn it starts shares: the one its end was waited for, else a
    /// [`WAIT`] of its own.
    fn walk_ended(&mut self, counted: Option<Paged>, outcome: Outcome, settling: Option<Instant>) {
        let Some(w) = self.walking.take() else {
            return;
        };
        self.asks.withdraw(|ask| matches!(ask, Ask::Walk));
        let shown = match (self.paged.as_mut(), counted) {
            (Some(p), Some(counted)) => p.absorb(counted),
            (None, Some(_)) => false,
            (_, None) => true,
        };
        if !shown {
            log::warn!("a walk ended over a document it was not started on");
            return;
        }
        let event_win = std::mem::replace(&mut self.event_win, w.over);
        self.note_change();
        match (w.then, outcome) {
            (_, Outcome::Cancelled) => {}
            (Then::Turn { k, at, select, goto }, Outcome::Page(page)) => {
                if let Some(p) = self.paged.as_mut() {
                    p.page = k;
                }
                self.show_page(page, at, select);
                if goto {
                    self.goto = None;
                }
            }
            (Then::GoTo, Outcome::Located(Some((k, line)))) => {
                let until = settling.unwrap_or_else(|| Instant::now() + WAIT);
                self.turn(k, At::Line(line), None, true, until);
            }
            (Then::Find(query, opts), Outcome::Found(found)) => match found {
                Found::Hit(k, hit) => {
                    self.turn_selecting(k, At::Line(hit.0.line), Some(hit));
                }
                Found::Across(k, s) => {
                    self.turn_selecting(
                        k,
                        At::Line(s.line),
                        Some((s, Pos { col: usize::MAX, ..s })),
                    );
                }
                Found::Miss => {
                    self.find_around(&query, &opts);
                }
            },
            (Then::Copy(path), Outcome::Copied(opened)) => {
                self.copied(path, *opened);
            }
            (Then::Copy(path), Outcome::Taken) => self.ask_overwrite(path, None),
            (Then::Copy(_), Outcome::NotCopied(why)) => self.fail(&why),
            (Then::Copy(path), Outcome::Failed(e)) if e.kind() == io::ErrorKind::UnexpectedEof => {
                log::warn!("copy to {}: {e}", path.display());
                let path = shown_path(&path);
                self.fail(&tr!("paged-copy-shrank", name = self.doc_name(), path = path));
            }
            (_, Outcome::Failed(e)) => self.paged_failed(&e),
            (Then::GoTo, Outcome::Located(None)) => self.line_past_end(),
            (_, _) => log::warn!("a walk ended with what another asks for"),
        }
        self.event_win = event_win;
    }

    /// It counts toward nothing.
    #[cfg(test)]
    pub(crate) fn walk_on(&mut self, walk: Walk) {
        self.walking = Some(Walking {
            walk,
            then: Then::GoTo,
            doing: String::new(),
            over: repriseapp::MAIN,
            cancelled_at: None,
        });
    }

    #[cfg(test)]
    pub(crate) fn finish_walk(&mut self) {
        if let Some(w) = self.walking.as_mut() {
            let (counted, outcome) = w.walk.wait();
            self.walk_ended(counted, outcome, None);
        }
    }
}

use reprisekit::controls::copyprogress::SHOW_AFTER;
