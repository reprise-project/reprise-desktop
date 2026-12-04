//! The window over a [`Paged`] file: opening it, turning pages, Find, Go To and Save As, and the
//! box a long walk shows with its Cancel.

use super::walk::{Found, Outcome, Task, Walk};
use super::{Change, PAGE_BYTES, Page, Paged};
use crate::document::{Encoding, MAX_OPEN_BYTES};
use crate::{Ask, Notepad, Stamp, ok_box};
use repriseapp::Reply;
use reprisekit::controls::multiedit::{self, FindOpts, MultiEdit, MultiKey, Pos, View};
use reprisekit::tr;
use reprisexdg::worker::WAIT;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a cancelled walk may take to stop before the window says its read is stuck.
const STUCK_AFTER: Duration = Duration::from_secs(2);

/// Where [`Notepad::turn_to`] puts the caret on the page it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum At {
    Top,
    /// The start of the last line.
    Bottom,
    End,
    Line(usize),
    /// `Pos` on the page, or as near as the page has.
    Pos(Pos),
}

/// A walk under way and what its end does.
pub(crate) struct Walking {
    walk: Walk,
    then: Then,
    /// The box's text without the percent: what the walk does.
    doing: String,
    cancelled_at: Option<Instant>,
}

enum Then {
    /// Show page `k` with the caret `at`, select a found match, and with `goto` close Go To.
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

/// A recovery file opened a page at a time, with its first page read.
pub(crate) type Opened = io::Result<(Paged, io::Result<Page>)>;

/// Opens recovery file `file` a page at a time and reads its first page, never through a link.
/// Off the loop: the file lies under home.
pub(crate) fn page_recovered(file: &Path) -> Opened {
    let mut p = Paged::from_file(
        reprisefs::ops::open_regular_nofollow(file)?,
        file,
        None,
        PAGE_BYTES,
    )?;
    let first = p.read(0);
    Ok((p, first))
}

impl Notepad {
    /// Opens `path`, a file over the open limit, read-only a page at a time. A file whose size
    /// says it is within the limit, though it read past it, has no pages to show.
    pub(crate) fn open_paged(&mut self, path: &Path, read_as: Option<Encoding>) {
        let opened = Paged::open(path, read_as, PAGE_BYTES).and_then(|p| match p.len() {
            0..=MAX_OPEN_BYTES => Err(io::ErrorKind::FileTooLarge.into()),
            _ => Ok(p),
        });
        match opened {
            Ok(p) => {
                self.show_paged(p, Some(path));
            }
            Err(e) => self.open_failed(path, &e),
        }
    }

    /// Opens recovery file `file`, too large to read whole, read-only a page at a time as an
    /// Untitled document it owns, from its first page as [`page_recovered`] read it: its Save As
    /// copies the text out and then lets the file go. A failure leaves the file for the next
    /// start.
    pub(crate) fn open_paged_recovered(&mut self, file: PathBuf, name: &str, opened: Opened) {
        match opened {
            Ok((p, first)) => {
                if self.show_paged_from(p, first, None) {
                    self.rescued = Some(file);
                }
            }
            Err(e) => {
                log::warn!("recover {}: {e}", file.display());
                let text = tr!("recovered-unread", name = name, error = e.to_string());
                self.fail(&text);
            }
        }
    }

    /// [`Notepad::open_paged`] with pages of `page_bytes`, a multiple of 4, and no size check.
    #[cfg(test)]
    pub(crate) fn open_paged_with(
        &mut self,
        path: &Path,
        read_as: Option<Encoding>,
        page_bytes: u64,
    ) {
        match Paged::open(path, read_as, page_bytes) {
            Ok(p) => {
                self.show_paged(p, Some(path));
            }
            Err(e) => self.open_failed(path, &e),
        }
    }

    /// Shows the first page of `paged`, the file `path` (`None` for Untitled). Whether it did; a
    /// failed read says why.
    fn show_paged(&mut self, mut paged: Paged, path: Option<&Path>) -> bool {
        let first = paged.read(0);
        self.show_paged_from(paged, first, path)
    }

    /// [`Notepad::show_paged`] with its first page read as `first`.
    fn show_paged_from(
        &mut self,
        paged: Paged,
        first: io::Result<Page>,
        path: Option<&Path>,
    ) -> bool {
        let page = match first {
            Ok(page) => page,
            Err(e) => {
                self.paged_failed(&e);
                return false;
            }
        };
        if let Some(p) = path {
            self.recent.record(p);
        }
        self.format = paged.format();
        self.stamp = path.and_then(Stamp::of);
        self.adopt_origin(None);
        self.path = path.map(Path::to_path_buf);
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
            At::End => Pos {
                line: last,
                col: lines[last].len(),
            },
            At::Line(line) => Pos {
                line: line.min(last),
                col: 0,
            },
            At::Pos(pos) => {
                let line = pos.line.min(last);
                Pos {
                    line,
                    col: pos.col.min(lines[line].len()),
                }
            }
        };
        let select = select.map(|(s, e)| {
            let end = lines.get(e.line).map_or(e.col, String::len);
            let e = Pos {
                col: e.col.min(end),
                ..e
            };
            (s, e)
        });
        self.edit.place(pos, false);
        if let Some((s, e)) = select {
            self.edit.place(s, false);
            self.edit.place(e, true);
        }
        self.view = View::default();
        self.sync_menus();
    }

    /// Shows page `k` with the caret `at`, read on a walk that first counts the pages before it
    /// when they are not counted. A counted page is waited for up to [`WAIT`], so a turn on a
    /// disk that answers shows at once. Whether it shows the page or reads toward it; a failed
    /// read keeps the page shown and says why.
    pub(crate) fn turn_to(&mut self, k: usize, at: At) -> bool {
        self.turn_selecting(k, at, None)
    }

    fn turn_selecting(&mut self, k: usize, at: At, select: Option<(Pos, Pos)>) -> bool {
        self.turn(k, at, select, false, Instant::now() + WAIT)
    }

    /// [`Notepad::turn_selecting`] waiting for a counted page until `until`, closing Go To once
    /// the page shows with `goto`.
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
        let then = Then::Turn {
            k,
            at,
            select,
            goto,
        };
        let started = self.walk(Task::Turn(k), then, doing);
        if started && counted {
            self.settle_walk(until);
        }
        started
    }

    /// The walk box's text for a read of a page, `counted` or not.
    fn walk_doing(&self, counted: bool) -> String {
        match counted {
            true => tr!("paged-reading", name = self.paged_name()),
            false => tr!("paged-counting", name = self.paged_name()),
        }
    }

    /// Gives the walk under way until `until` to end, and takes its end if it did. A walk
    /// started by that end shares the same wait.
    fn settle_walk(&mut self, until: Instant) {
        let wait = until.saturating_duration_since(Instant::now());
        let ended = (self.walking.as_mut()).and_then(|w| w.walk.wait_for(wait));
        if let Some((counted, outcome)) = ended {
            self.walk_ended(counted, outcome, Some(until));
        }
    }

    /// Ctrl+Home and Ctrl+End over a file shown a page at a time show its first and last page.
    /// Whether the key was taken.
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

    /// A move that left the caret where it was, at an edge of a page of a file shown a page at
    /// a time, shows the next page that way. Whether it did.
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

    fn paged_name(&self) -> String {
        (self.path.as_deref())
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr!("untitled"))
    }

    fn paged_failed(&mut self, e: &io::Error) {
        log::warn!("read a page: {e}");
        let text = tr!(
            "paged-read-failed",
            name = self.paged_name(),
            error = e.to_string()
        );
        self.fail(&text);
    }

    /// Raises the note the first time a walk saw the file changed.
    fn note_change(&mut self) {
        let Some(change) = self.paged.as_mut().and_then(Paged::take_change) else {
            return;
        };
        let how = match change {
            Change::Grown => "grown",
            Change::Other => "other",
        };
        let text = tr!("paged-changed", name = self.paged_name(), how = how);
        self.fail(&text);
    }

    /// Find Next over a file shown a page at a time: the page shown from the selection on, then
    /// on a walk each other page in the search's direction, then the page shown from its other
    /// end. Whether a match is selected now; a walk selects one when it ends.
    pub(crate) fn find_paged(&mut self, query: &str, opts: &FindOpts) -> Option<bool> {
        let shown = self.paged.as_ref()?.page;
        let (start, end) = self.edit.selection();
        let from = if opts.down { end } else { start };
        if let Some((s, e)) = multiedit::find(self.edit.lines(), query, from, opts) {
            self.edit.place(s, false);
            self.edit.place(e, true);
            return Some(true);
        }
        let doing = tr!("paged-searching", name = self.paged_name(), query = query);
        let task = Task::Find {
            query: query.to_string(),
            opts: opts.clone(),
            shown,
        };
        self.walk(task, Then::Find(query.to_string(), opts.clone()), doing);
        Some(false)
    }

    /// The end of a Find walk that found nothing elsewhere: the page shown from its other end.
    fn find_around(&mut self, query: &str, opts: &FindOpts) -> bool {
        let lines = self.edit.lines();
        let around = match opts.down {
            true => Pos::default(),
            false => Pos {
                line: lines.len() - 1,
                col: lines.last().map_or(0, String::len),
            },
        };
        if let Some((s, e)) = multiedit::find(lines, query, around, opts) {
            self.edit.place(s, false);
            self.edit.place(e, true);
            return true;
        }
        let b = self.notfound_box(query);
        self.ask(b, Ask::NotFound);
        false
    }

    /// Go To over a file shown a page at a time: `line` (1-based) counts from the file's start.
    /// The line is found on a walk, waited for up to [`WAIT`] when its page is counted, and the
    /// walk's end closes Go To once the line shows. Whether Go To closed now.
    pub(crate) fn go_to_paged(&mut self, line: u64) -> Option<bool> {
        let counted = self.paged.as_ref()?.counted_page_of(line - 1).is_some();
        let doing = self.walk_doing(counted);
        if self.walk(Task::GoTo(line - 1), Then::GoTo, doing) && counted {
            self.settle_walk(Instant::now() + WAIT);
        }
        Some(self.goto.is_none())
    }

    /// The caret's 0-based line in the whole file.
    pub(crate) fn file_line(&self) -> u64 {
        let first = (self.paged.as_ref())
            .and_then(|p| p.first_line(p.page))
            .map_or(0, |(line, _)| line);
        first + self.edit.caret().line as u64
    }

    /// The characters before the caret's line on the pages before the one shown: a line longer
    /// than a page starts on an earlier one.
    pub(crate) fn file_col_before(&self) -> u64 {
        match self.edit.caret().line {
            0 => (self.paged.as_ref())
                .and_then(|p| p.first_line(p.page))
                .map_or(0, |(_, col)| col),
            _ => 0,
        }
    }

    /// Save As of a file shown a page at a time: a walk copying its bytes as they are on disk,
    /// up to its size when opened, and opening the copy; no copy when `path` is that very file.
    /// A file that changed since it opened raises the note when the copy ends.
    pub(crate) fn saveas_paged(&mut self, path: PathBuf) -> Option<Reply> {
        self.paged.as_ref()?;
        let doing = tr!(
            "paged-copying",
            name = self.paged_name(),
            path = path.display().to_string()
        );
        self.walk(Task::Copy(path.clone()), Then::Copy(path), doing);
        Some(Reply::redraw_all())
    }

    /// The copy at `path` landed, `opened` as the walk opened it: the view goes on from it, on
    /// the same page. A recovery file goes only once its text is in another file.
    fn copied(&mut self, path: PathBuf, opened: io::Result<(Paged, Option<Stamp>)>) -> Reply {
        self.recent.record(&path);
        if !self.rescued_is(&path) {
            self.forget_rescued();
        }
        self.adopt_copy(&path, opened);
        self.close_saveas();
        match self.pending.saved(true) {
            Some(action) => self.run_pending(action),
            None => Reply::redraw_all(),
        }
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
                self.stamp = stamp;
                self.turn_to(k, At::Pos(caret));
            }
            Err(e) => {
                log::warn!("reopen {}: {e}", path.display());
                let text = tr!(
                    "paged-follow-failed",
                    name = self.paged_name(),
                    path = path.display().to_string(),
                    error = e.to_string()
                );
                self.paged = Some(old);
                self.fail(&text);
            }
        }
    }

    /// Starts `task` on a walk whose end does `then`; its box, saying `doing`, comes up once it
    /// runs past [`SHOW_AFTER`]. Whether it started.
    fn walk(&mut self, task: Task, then: Then, doing: String) -> bool {
        let Some(p) = self.paged.as_ref() else {
            return false;
        };
        let waker = self.waker.clone();
        let wake = move || {
            if let Some(w) = &waker {
                w.wake();
            }
        };
        #[cfg(test)]
        let started = match self.walk_gate.take() {
            Some(gate) => Walk::gated(p, task, gate, wake),
            None => Walk::start(p, task, wake),
        };
        #[cfg(not(test))]
        let started = Walk::start(p, task, wake);
        match started {
            Ok(walk) => {
                self.walking = Some(Walking {
                    walk,
                    then,
                    doing,
                    cancelled_at: None,
                });
                true
            }
            Err(e) => {
                self.paged_failed(&e);
                false
            }
        }
    }

    /// Whether a walk is under way.
    #[cfg(test)]
    pub(crate) fn walking(&self) -> bool {
        self.walking.is_some()
    }

    /// Whether a walk under way holds `ev` back from the windows but the boxes': all input, but
    /// the close box once the walk was cancelled, so a read stuck on a hung disk cannot keep
    /// the window open.
    pub(crate) fn walk_holds(&self, ev: &repriseapp::Event) -> bool {
        self.walking.as_ref().is_some_and(|w| {
            w.cancelled_at.is_none() || !matches!(ev, repriseapp::Event::CloseRequest)
        })
    }

    /// On a wake: ends a walk that ended, else brings its box up on time and shows how far it
    /// got, or says a cancelled one is stuck.
    pub(crate) fn walk_woke(&mut self) -> bool {
        self.walk_woke_at(Instant::now())
    }

    pub(crate) fn walk_woke_at(&mut self, now: Instant) -> bool {
        let name = self.paged_name();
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
            let b = ok_box(tr!("paged-stuck", name = name), self.warn_icon.clone())
                .sounding(repriseapp::sound::Event::Warning);
            self.ask(b, Ask::Walk);
            return true;
        }
        let text = tr!(
            "paged-walk",
            doing = w.doing.clone(),
            percent = w.walk.percent().to_string()
        );
        let due = now.saturating_duration_since(w.walk.started()) >= SHOW_AFTER;
        let up = (self.asks.iter_mut()).find(|(_, ask)| matches!(ask, Ask::Walk));
        match up {
            Some((b, _)) => b.fields.text = text,
            None if due => {
                let mut b = ok_box(text, self.info_icon.clone());
                b.fields.buttons = vec![reprisekit::kit_tr!("cancel")];
                self.ask(b, Ask::Walk);
            }
            None => return false,
        }
        true
    }

    /// The walk's box closed: Cancel, Escape or its close box.
    pub(crate) fn walk_cancelled(&mut self) {
        if let Some(w) = &mut self.walking {
            w.walk.cancel();
            w.cancelled_at.get_or_insert_with(Instant::now);
        }
    }

    /// Takes the end of the walk under way. `settling` is the wait a page turn it starts shares:
    /// the one its end was waited for, else a [`WAIT`] of its own.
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
        self.note_change();
        match (w.then, outcome) {
            (_, Outcome::Cancelled) => {}
            (
                Then::Turn {
                    k,
                    at,
                    select,
                    goto,
                },
                Outcome::Page(page),
            ) => {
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
                        Some((
                            s,
                            Pos {
                                col: usize::MAX,
                                ..s
                            },
                        )),
                    );
                }
                Found::Miss => {
                    self.find_around(&query, &opts);
                }
            },
            (Then::Copy(path), Outcome::Copied(opened)) => {
                self.copied(path, *opened);
            }
            (Then::Copy(path), Outcome::Failed(e)) => {
                log::warn!("copy to {}: {e}", path.display());
                let text = match e.kind() {
                    io::ErrorKind::UnexpectedEof => tr!(
                        "paged-copy-shrank",
                        name = self.paged_name(),
                        path = path.display().to_string()
                    ),
                    _ => tr!("save-failed", path = path.display().to_string()),
                };
                self.fail(&text);
            }
            (_, Outcome::Failed(e)) => self.paged_failed(&e),
            (Then::GoTo, Outcome::Located(None)) => self.line_past_end(),
            (_, _) => log::warn!("a walk ended with what another asks for"),
        }
    }

    /// Runs `walk` as the walk under way, one that counts toward nothing.
    #[cfg(test)]
    pub(crate) fn walk_on(&mut self, walk: Walk) {
        self.walking = Some(Walking {
            walk,
            then: Then::GoTo,
            doing: String::new(),
            cancelled_at: None,
        });
    }

    /// Waits for the walk under way and takes its end.
    #[cfg(test)]
    pub(crate) fn finish_walk(&mut self) {
        if let Some(w) = self.walking.as_mut() {
            let (counted, outcome) = w.walk.wait();
            self.walk_ended(counted, outcome, None);
        }
    }
}

use reprisekit::controls::copyprogress::SHOW_AFTER;
