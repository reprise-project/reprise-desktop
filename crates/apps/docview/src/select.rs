//! Picked text and Find. A drag over a page picks text, a double click a word and a triple click
//! a line: the selection runs between two spots on the pages and is resolved to carets between
//! glyphs, words or lines once those pages' text is read ([`PageText`]); a drag beside the pages
//! pans them. Shift and the arrows move the selection's end. A pick by the pointer or the keys
//! is offered as the primary selection when the drag ends or Shift is let go. Find Next searches
//! from the selection, or from the current page, page by page round the document, asking the
//! renderer for each page's text as it goes, and picks and shows the match. A copy takes the
//! selection's text page by page as it is read, so the text layers it passed can go.

use std::collections::HashMap;
use std::ops::Range;

use super::*;
use repriseapp::keys::{form_clipboard, form_input};
use repriseapp::oneshot;
use reprisekit::access::{self, accesskit::NodeId};
use reprisekit::controls::finddlg::{self, FindFields};
use reprisekit::controls::form::{self, Control};
use reprisekit::controls::imageview;
use reprisekit::controls::pagecolumn;
use reprisekit::frame::{Chrome, FrameGeometry};
use reprisekit::toolplace;

/// Pages a waiting Find Next, or a waiting copy, asks the text of at once.
const SEEK_AHEAD: usize = 4;

/// The most text a copy takes, bytes.
pub(crate) const COPY_BYTES: usize = 64 << 20;

/// One end of a selection: a point on a page (points), or a caret between its glyphs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Spot {
    At { page: u32, x: f32, y: f32 },
    Caret { page: u32, at: usize },
}

impl Spot {
    fn page(self) -> u32 {
        match self {
            Spot::At { page, .. } | Spot::Caret { page, .. } => page,
        }
    }
}

/// What a selection's ends take in: the caret at each, or with a double or triple click the
/// word or line under each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Unit {
    #[default]
    Caret,
    Word,
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Selection {
    pub(crate) anchor: Spot,
    pub(crate) head: Spot,
    pub(crate) unit: Unit,
}

/// What the Find dialog holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Query {
    pub(crate) text: String,
    pub(crate) match_case: bool,
    pub(crate) up: bool,
}

/// A Find Next under way.
pub(crate) struct Seek {
    query: Query,
    page: u32,
    /// Where on `page` the search starts; the page's start (its end, going up) when `None`.
    from: Option<usize>,
    /// Pages still to search, the first one again last.
    left: usize,
    /// The pages passed over because their text could not be read.
    lost: usize,
}

/// The Find hits lit on the pages in view: every match of the query whose Find Next picked
/// the selection, while it stays picked.
#[derive(Default)]
pub(crate) struct Hits {
    found: Option<(Selection, Query)>,
    /// The boxes of the hits on the pages in view whose text is read, but those that meet the
    /// current one, points.
    pages: HashMap<u32, Vec<[f32; 4]>>,
}

/// A copy waiting on pages' text: the selection's text before page `next`.
pub(crate) struct Copying {
    next: u32,
    text: String,
    /// Pages left out because their text could not be read.
    lost: usize,
    /// Edit > Copy asked for it.
    clipboard: bool,
    /// A pick by the pointer or the keys offers it as the primary selection.
    primary: bool,
}

impl Viewer {
    /// Puts `s` in place of the selection, dropping a copy waiting on the one before, a running
    /// Find and what the keys left to do for the last.
    pub(crate) fn select(&mut self, s: Option<Selection>) {
        self.selection = s;
        self.copying = None;
        self.seek = None;
        self.follow_head = false;
        self.keys_picked = false;
    }

    /// The glyphs spot `s` takes in as `unit` has it, once its page's text is read: none at a
    /// caret, the word or line under a point.
    fn span(&self, s: Spot, unit: Unit) -> Option<(u32, Range<usize>)> {
        let t = self.texts.get(s.page())?;
        let glyphs = match (s, unit) {
            (Spot::Caret { at, .. }, _) => {
                let at = at.min(t.len());
                at..at
            }
            (Spot::At { x, y, .. }, Unit::Caret) => {
                let at = t.caret_at(x, y);
                at..at
            }
            (Spot::At { x, y, .. }, Unit::Word) => t.word_at(x, y),
            (Spot::At { x, y, .. }, Unit::Line) => t.line_at(x, y),
        };
        Some((s.page(), glyphs))
    }

    /// The selection's anchor and head as carets, each at the far side of what it takes in,
    /// once the text under both is read.
    fn ends(&self) -> Option<((u32, usize), (u32, usize))> {
        let s = self.selection?;
        let ((pa, a), (ph, h)) = (self.span(s.anchor, s.unit)?, self.span(s.head, s.unit)?);
        Some(match (pa, a.start) <= (ph, h.start) {
            true => ((pa, a.start), (ph, h.end)),
            false => ((pa, a.end), (ph, h.start)),
        })
    }

    /// The selection's ends in order, once the text under both is read.
    pub(crate) fn picked(&self) -> Option<((u32, usize), (u32, usize))> {
        let (a, b) = self.ends()?;
        Some(if a <= b { (a, b) } else { (b, a) })
    }

    /// The glyphs of page `i` the selection covers.
    pub(crate) fn picked_on(&self, i: u32) -> Option<Range<usize>> {
        let (a, b) = self.picked()?;
        if i < a.0 || i > b.0 {
            return None;
        }
        let len = self.texts.get(i)?.len();
        let start = if i == a.0 { a.1 } else { 0 };
        let end = if i == b.0 { b.1 } else { len };
        (start < end).then_some(start..end)
    }

    /// No text is picked: no selection, or one whose pages are all read and hold none of it. A
    /// page whose text could not be read may hold some, so a copy can say it was left out.
    pub(crate) fn picks_nothing(&self) -> bool {
        let Some(s) = self.selection else {
            return true;
        };
        if s.anchor == s.head && s.unit == Unit::Caret {
            return true;
        }
        let Some((a, b)) = self.picked() else {
            return false;
        };
        (a.0..=b.0)
            .all(|p| self.texts.get(p).is_some_and(|t| !t.lost) && self.picked_on(p).is_none())
    }

    /// The boxes the selection fills on page `i`, points.
    pub(crate) fn picked_boxes(&self, i: u32) -> Vec<[f32; 4]> {
        match (self.picked_on(i), self.texts.get(i)) {
            (Some(r), Some(t)) => t.boxes(r),
            _ => Vec::new(),
        }
    }

    /// The query whose hits are lit: the one whose Find Next picked the selection.
    fn lit_query(&self) -> Option<&Query> {
        let (s, q) = self.hits.found.as_ref()?;
        (self.selection == Some(*s)).then_some(q)
    }

    /// Finds the lit query's hits on the pages of `shown` whose text is read and that have
    /// none yet, and forgets those of pages out of view.
    pub(crate) fn find_hits(&mut self, shown: Range<usize>) {
        let Some(q) = self.lit_query().cloned() else {
            self.hits.pages.clear();
            return;
        };
        self.hits
            .pages
            .retain(|p, _| shown.contains(&(*p as usize)));
        for p in shown.map(|p| p as u32) {
            let Some(t) = self.texts.get(p).filter(|t| !t.lost) else {
                continue;
            };
            if self.hits.pages.contains_key(&p) {
                continue;
            }
            let current = self.picked_on(p);
            let apart = |h: &Range<usize>| {
                current
                    .as_ref()
                    .is_none_or(|c| h.end <= c.start || c.end <= h.start)
            };
            let boxes = (t.hits(&q.text, q.match_case).into_iter())
                .filter(apart)
                .flat_map(|h| t.boxes(h))
                .collect();
            self.hits.pages.insert(p, boxes);
        }
    }

    /// The boxes the lit hits on page `i` fill but for those meeting the current one, points.
    pub(crate) fn hit_boxes(&self, i: u32) -> &[[f32; 4]] {
        self.hits.pages.get(&i).map_or(&[], Vec::as_slice)
    }

    /// Edit > Copy: the selection's text on the clipboard once every page it covers is read. A
    /// copy that waits redraws, so the draw asks for those pages.
    pub(crate) fn copy(&mut self) -> Reply {
        self.take_text(true)
    }

    /// The selection's text, once read, as the primary selection: a pick by the pointer or the
    /// keys offers it. Nothing for an empty pick.
    pub(crate) fn offer_primary(&mut self) -> Reply {
        match self.picks_nothing() {
            true => Reply::none(),
            false => self.take_text(false),
        }
    }

    /// Starts a copy of the selection to the clipboard or the primary selection, or adds that
    /// board to the one waiting.
    fn take_text(&mut self, clipboard: bool) -> Reply {
        let Some(s) = self.selection else {
            return Reply::none();
        };
        let c = self.copying.get_or_insert_with(|| Copying {
            next: s.anchor.page().min(s.head.page()),
            text: String::new(),
            lost: 0,
            clipboard: false,
            primary: false,
        });
        match clipboard {
            true => c.clipboard = true,
            false => c.primary = true,
        }
        let r = self.copied();
        Reply {
            redraw: self.copying.is_some(),
            ..r
        }
    }

    /// Takes the waiting copy's pages read since, pages a line break apart; the copy once the
    /// last is in, or none when it holds no text. A copy to the clipboard past its cap
    /// (`copy_bytes`), or one that left out a page that could not be read, says so in a box.
    pub(crate) fn copied(&mut self) -> Reply {
        let Some((a, b)) = self.picked() else {
            return Reply::none();
        };
        let Some(mut c) = self.copying.take() else {
            return Reply::none();
        };
        let (mut cut, most) = (false, self.copy_bytes);
        while c.next <= b.0 && !cut {
            let Some(t) = self.texts.get(c.next) else {
                self.copying = Some(c);
                return Reply::none();
            };
            if c.next > a.0 && !c.text.ends_with('\n') {
                c.text.push('\n');
            }
            let start = if c.next == a.0 { a.1 } else { 0 };
            let end = if c.next == b.0 { b.1 } else { t.len() };
            c.text.push_str(t.text(start..end));
            c.lost += usize::from(t.lost);
            c.next += 1;
            cut = c.text.len() > most;
        }
        c.text.truncate(c.text.floor_char_boundary(most));
        c.text.truncate(c.text.trim_end_matches(['\n', ' ']).len());
        let said = match (cut, c.lost) {
            _ if !c.clipboard => None,
            (true, n) => Some(tr!("copy-cut", size = most >> 20, lost = n)),
            (false, 0) => None,
            (false, n) => Some(tr!("copy-lost", count = n)),
        };
        let boxed = said.is_some();
        if let Some(text) = said {
            let icon = self.warn_icon.clone();
            self.error.inform_over(MAIN, &tr!("name"), text, icon);
        }
        let text = (!c.text.is_empty()).then_some(c.text);
        let (copy, copy_primary) = match (c.clipboard, c.primary) {
            (true, true) => (text.clone(), text),
            (true, false) => (text, None),
            (false, _) => (None, text),
        };
        Reply {
            copy,
            copy_primary,
            redraw_all: boxed,
            ..Reply::none()
        }
    }

    /// Edit > Select All: every page's text, read as it shows or is copied.
    pub(crate) fn select_all(&mut self) {
        let last = self.page_count().saturating_sub(1) as u32;
        self.select(Some(Selection {
            anchor: Spot::Caret { page: 0, at: 0 },
            head: Spot::Caret {
                page: last,
                at: usize::MAX,
            },
            unit: Unit::Caret,
        }));
    }

    /// The spot under logical point `(x, y)`: on the page there, or with `near` on the nearest
    /// page, the point held to it.
    pub(crate) fn spot_at(&mut self, x: i32, y: i32, near: bool, ctx: &Ctx) -> Option<Spot> {
        let f = self.frame(ctx)?;
        let d = self.d();
        let (cx, cy) = (
            imageview::device(x, d) - f.origin.0,
            imageview::device(y, d) - f.origin.1,
        );
        let i = match near {
            false => pagecolumn::at(&f.col, cx, cy, 0)?,
            true => pagecolumn::near(&f.col, cx, cy)?,
        };
        let r = f.col.rects[i];
        let pt = |v: i32, o: i32, len: i32| (f64::from((v - o).clamp(0, len)) / f.scale) as f32;
        let size = self.doc.as_ref()?.pages[i];
        let (x, y) = (f.turn).back(size, (pt(cx, r.x, r.width), pt(cy, r.y, r.height)));
        Some(Spot::At {
            page: i as u32,
            x,
            y,
        })
    }

    /// A left press at `(x, y)` in the page area, the `clicks`th in a row: on a page it starts
    /// a selection there, of the word under it on a double click and of the line on a triple
    /// (with Shift, moves the selection's head there); elsewhere it drops the selection. True
    /// when it took the press.
    pub(crate) fn press_text(
        &mut self,
        x: i32,
        y: i32,
        shift: bool,
        clicks: u8,
        ctx: &Ctx,
    ) -> bool {
        let Some(spot) = self.spot_at(x, y, false, ctx) else {
            self.select(None);
            return false;
        };
        let unit = match clicks {
            2 => Unit::Word,
            3 => Unit::Line,
            _ => Unit::Caret,
        };
        let (anchor, unit) = match (shift, self.selection) {
            (true, Some(s)) => (s.anchor, s.unit),
            _ => (spot, unit),
        };
        self.select(Some(Selection {
            anchor,
            head: spot,
            unit,
        }));
        self.selecting = Some((x, y));
        true
    }

    /// The pointer held from a press on a page moves the selection's head. True while it is
    /// past the view's edge, where ticks scroll the pages ([`Viewer::autoscroll`]).
    pub(crate) fn drag_text(&mut self, x: i32, y: i32, ctx: &Ctx) -> bool {
        self.selecting = Some((x, y));
        self.head_to(x, y, ctx);
        self.frame(ctx)
            .is_some_and(|f| past_edge(f.lay.view, x, y) != (0, 0))
    }

    fn head_to(&mut self, x: i32, y: i32, ctx: &Ctx) {
        if let (Some(head), Some(s)) = (self.spot_at(x, y, true, ctx), self.selection) {
            self.select(Some(Selection { head, ..s }));
        }
    }

    /// A tick while a drag holds the pointer past the view's edge: the pages scroll by how
    /// far past it is, and the selection's head follows.
    pub(crate) fn autoscroll(&mut self, ctx: &Ctx) -> Reply {
        let (Some((x, y)), Some(f)) = (self.selecting, self.frame(ctx)) else {
            return Reply::none();
        };
        let (dx, dy) = past_edge(f.lay.view, x, y);
        if (dx, dy) == (0, 0) {
            return Reply::none();
        }
        let d = self.d();
        if (self.pages).pan(imageview::device(dx, d), imageview::device(dy, d), &f.lay) {
            self.scrolled(ctx);
        }
        self.head_to(x, y, ctx);
        Reply {
            tick: true,
            ..Reply::redraw()
        }
    }

    /// Shift+Left or Right moves the selection's head a glyph (with Ctrl a word), Shift+Up or
    /// Down a line, onto the next page past either end of one; the pages scroll to show it.
    /// Letting Shift go offers the pick as the primary selection ([`Viewer::shift_up`]), so a
    /// held arrow reads its text once. None for another key or with no selection; a selection
    /// whose text is unread stays.
    pub(crate) fn extend_key(&mut self, sym: u32, ctrl: bool, ctx: &Ctx) -> Option<Reply> {
        use reprisekit::textedit::keysym;
        enum Step {
            Glyph(bool),
            Line(bool),
        }
        let step = match sym {
            keysym::LEFT | keysym::KP_LEFT => Step::Glyph(false),
            keysym::RIGHT | keysym::KP_RIGHT => Step::Glyph(true),
            keysym::UP | keysym::KP_UP => Step::Line(false),
            keysym::DOWN | keysym::KP_DOWN => Step::Line(true),
            _ => return None,
        };
        self.selection?;
        let Some(((anchor_page, anchor_at), (page, at))) = self.ends() else {
            return Some(Reply::none());
        };
        let t = self.texts.get(page)?;
        let last = self.page_count().saturating_sub(1) as u32;
        let next = |down: bool| match down {
            true => (page < last).then_some(page + 1),
            false => page.checked_sub(1),
        };
        let head = match step {
            Step::Glyph(right) => match (t.step(at, right, ctrl), next(right)) {
                (Some(at), _) => Spot::Caret { page, at },
                (None, Some(p)) if right => Spot::Caret { page: p, at: 0 },
                (None, Some(p)) => Spot::Caret {
                    page: p,
                    at: usize::MAX,
                },
                (None, None) => return Some(Reply::none()),
            },
            Step::Line(down) => match (t.line_step(at, down), next(down)) {
                (Some(at), _) => Spot::Caret { page, at },
                (None, Some(p)) => {
                    let x = t.x_of(at);
                    let bottom = self.doc.as_ref()?.pages[p as usize].1;
                    let y = if down { 0.0 } else { bottom };
                    Spot::At { page: p, x, y }
                }
                (None, None) => return Some(Reply::none()),
            },
        };
        self.select(Some(Selection {
            anchor: Spot::Caret {
                page: anchor_page,
                at: anchor_at,
            },
            head,
            unit: Unit::Caret,
        }));
        self.keys_picked = true;
        self.follow_head = true;
        self.show_head(ctx);
        Some(Reply::redraw())
    }

    /// Shift let go: the pick the keys made since it went down, offered as the primary selection.
    pub(crate) fn shift_up(&mut self) -> Reply {
        match std::mem::take(&mut self.keys_picked) {
            true => self.offer_primary(),
            false => Reply::none(),
        }
    }

    /// Scrolls the pages just far enough to show the selection's head on its line, or the top
    /// of its page when that has no text, once its page's text is read; until then each wake
    /// tries again, unless the view scrolls first.
    pub(crate) fn show_head(&mut self, ctx: &Ctx) {
        let (Some((_, (page, at))), Some(f)) = (self.ends(), self.frame(ctx)) else {
            return;
        };
        let Some(t) = self.texts.get(page) else {
            return;
        };
        self.follow_head = false;
        let (x0, y0, x1, y1) = match t.caret_box(at) {
            Some(caret) => device_box(&f, page, self.upright(page), caret),
            None => {
                let r = f.col.rects[page as usize];
                (self.pages.left, r.y, self.pages.left, r.bottom())
            }
        };
        let view = f.lay.device_view();
        let was = (self.pages.left, self.pages.top);
        self.pages.left = was.0.max(x1 - view.width).min(x0);
        self.pages.top = was.1.max(y1 - view.height).min(y0);
        if (self.pages.left, self.pages.top) != was {
            self.pages.pan(0, 0, &f.lay);
            self.scrolled(ctx);
        }
    }

    /// The pages whose text is wanted, read or not, most wanted first: the selection's ends; the
    /// pages in view it covers, or every page in view while Find's hits are lit, while the text
    /// read of them fits the text budget, and no more than [`SEEK_AHEAD`] unread ones; while an
    /// assistive technology reads the window, the other pages in view too until the text of
    /// their lines in view fills [`ACCESS_CHARS`]; the next pages a waiting copy takes, then
    /// those a waiting Find Next searches next.
    pub(crate) fn text_pages(&self) -> Vec<u32> {
        let mut pages: Vec<u32> = Vec::new();
        let shown = self.shown.clone();
        let mut covered = 0..0;
        let mut copy = None;
        if let Some(s) = self.selection {
            let (a, b) = (s.anchor.page(), s.head.page());
            let (lo, hi) = (a.min(b), a.max(b));
            pages.extend([a, b]);
            covered = match self.lit_query() {
                Some(_) => shown.clone(),
                None => lo.max(shown.start)..(hi + 1).min(shown.end),
            };
            copy = self.copying.as_ref().map(|c| c.next..=hi);
        }
        let view = match self.reader {
            true => shown,
            false => covered.clone(),
        };
        let (mut held, mut unread, mut chars) = (0, 0, 0);
        for p in view {
            if held > self.texts.cap() || unread >= SEEK_AHEAD {
                break;
            }
            if chars >= ACCESS_CHARS && !covered.contains(&p) {
                continue;
            }
            pages.push(p);
            held += self.texts.bytes_of(p);
            unread += usize::from(!self.texts.contains(p));
            if self.reader {
                let seen = self.in_view.get((p - self.shown.start) as usize);
                chars += (self.texts.get(p).zip(seen)).map_or(0, |(t, &r)| t.glyphs_in(r));
            }
        }
        pages.extend(copy.into_iter().flatten().take(SEEK_AHEAD));
        if let Some(seek) = &self.seek {
            let n = self.page_count() as u32;
            pages.extend(
                (0..seek.left.min(SEEK_AHEAD) as u32).map(|k| match seek.query.up {
                    false => (seek.page + k) % n,
                    true => (seek.page + n - k % n) % n,
                }),
            );
        }
        pages
    }

    /// The text jobs for the pages of [`Viewer::text_pages`] not yet read.
    pub(crate) fn text_jobs(&self) -> impl Iterator<Item = Job> {
        let mut pages = self.text_pages();
        pages.retain(|&p| !self.texts.contains(p));
        pages.into_iter().map(Job::Text)
    }

    /// Open the Find dialog with the last query.
    pub(crate) fn open_find(&mut self) {
        let q = &self.last_find;
        let mut form = finddlg::find_form(&FindFields {
            query: q.text.clone(),
            match_case: q.match_case,
            down: !q.up,
        });
        finddlg::focus_query(&mut form);
        self.find.get_or_insert(form);
    }

    /// Find Next with the last query, from the selection or the current page; Find opens
    /// when there is none yet. A page whose text could not be read is read once more per open
    /// document, on the first Find Next after it failed.
    pub(crate) fn find_next(&mut self) {
        if self.last_find.text.is_empty() {
            self.open_find();
            return;
        }
        self.copying = None;
        let n = self.page_count();
        if n == 0 {
            return;
        }
        for p in self.texts.lost() {
            if self.retried.insert(p) {
                self.texts.remove(p);
            }
        }
        let up = self.last_find.up;
        let (page, from) = match self.picked() {
            Some((a, b)) => match up {
                false => (b.0, Some(b.1)),
                true => (a.0, Some(a.1)),
            },
            None => (self.current as u32, None),
        };
        self.seek = Some(Seek {
            query: self.last_find.clone(),
            page,
            from,
            left: n + 1,
            lost: 0,
        });
        self.go_on_seeking();
    }

    /// Searches the pages whose text is read, in turn, until a match, the end, or a page
    /// still to read. True when the search ended. The next draw of the main window scrolls
    /// to a match.
    pub(crate) fn go_on_seeking(&mut self) -> bool {
        let n = self.page_count() as u32;
        while let Some(s) = &mut self.seek {
            let Some(t) = self.texts.get(s.page) else {
                return false;
            };
            let (q, down) = (&s.query, !s.query.up);
            let from = s.from.unwrap_or(if down { 0 } else { t.len() });
            if let Some(hit) = t.find(&q.text, q.match_case, from, down) {
                let (page, query) = (s.page, s.query.clone());
                self.seek = None;
                let found = Selection {
                    anchor: Spot::Caret {
                        page,
                        at: hit.start,
                    },
                    head: Spot::Caret { page, at: hit.end },
                    unit: Unit::Caret,
                };
                self.select(Some(found));
                self.hits = Hits {
                    found: Some((found, query)),
                    pages: HashMap::new(),
                };
                self.to_reveal = Some(page);
                return true;
            }
            s.lost += usize::from(t.lost && s.left > 1);
            s.left -= 1;
            s.from = None;
            s.page = match down {
                true => (s.page + 1) % n,
                false => (s.page + n - 1) % n,
            };
            if s.left == 0 {
                let (text, lost) = (std::mem::take(&mut s.query.text), s.lost);
                self.seek = None;
                self.not_found(text, lost);
                return true;
            }
        }
        false
    }

    /// Says a Find Next found no match, and how many pages it could not search.
    fn not_found(&mut self, text: String, lost: usize) {
        let icon = self.info_icon.clone();
        let over = if self.find.is_some() { FIND } else { MAIN };
        let said = match lost {
            0 => reprisekit::kit_tr!("find-not-found", text = text),
            n => tr!("find-not-found-lost", text = text, count = n),
        };
        self.error.inform_over(over, &tr!("name"), said, icon);
    }

    /// Where the open Find dialog covers the viewer, logical px: the compositor's report
    /// ([`Ctx::child_over`]), else the [`toolplace`] corner unless every place leaves room beside.
    pub(crate) fn find_cover(&self, ctx: &Ctx) -> Option<Rect> {
        self.find.as_ref()?;
        if let Some(r) = ctx.child_over(FIND) {
            let own = Rect::new(0, 0, ctx.size.0, ctx.size.1);
            return r.intersects(own).then(|| r.intersect(&own));
        }
        let m = &ctx.theme.metrics;
        let dialog = toolplace::frame_size(m, self.forms.text.size(finddlg::FIND_CLIENT));
        let own = FrameGeometry::layout(m, ctx.size.0, ctx.size.1, false, Chrome::WINDOW).total;
        let cornered = ctx.maximized
            || (ctx.output_size).is_none_or(|out| !toolplace::room_everywhere(own, dialog, out));
        if !cornered {
            return None;
        }
        let bar = toolplace::owner_bar(&ctx.theme.controls());
        let inner = Rect::new(0, bar, ctx.size.0, ctx.size.1 - bar);
        Some(toolplace::corner(inner, dialog))
    }

    /// Scrolls the selection on page `page` into view when it is not, and down clear of the
    /// Find dialog ([`Viewer::find_cover`]) when that covers it.
    pub(crate) fn reveal(&mut self, page: u32, ctx: &Ctx) {
        let Some(f) = self.frame(ctx) else {
            return;
        };
        let boxes = self.picked_boxes(page);
        let Some(b) = boxes.into_iter().reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        }) else {
            return;
        };
        let (x0, y0, x1, y1) = device_box(&f, page, self.upright(page), b);
        let view = f.lay.device_view();
        let left = self.pages.left;
        if x0 < left || x1 > left + view.width {
            self.pages.left = x0 - view.width / 4;
            self.pages.pan(0, 0, &f.lay);
        }
        let (sx, sy) = (x0 + f.origin.0 + left - self.pages.left, y0 + f.origin.1);
        let over = (self.find_cover(ctx).map(|c| c.scaled_by(self.d())))
            .filter(|c| sx < c.right() && c.x < sx + x1 - x0);
        let clear = over.map_or(0, |c| c.bottom() - view.y + (y1 - y0));
        let hidden = over.is_some_and(|c| sy < c.bottom() && c.y < sy + y1 - y0);
        if y0 < self.pages.top || y1 > self.pages.top + view.height || hidden {
            self.pages.top = y0 - clear.max(view.height / 3);
        }
        self.pages.pan(0, 0, &f.lay);
        self.scrolled(ctx);
    }

    pub(crate) fn find_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(form) = &mut self.find else {
            return Reply::none();
        };
        let clip = form_clipboard(form.focused_edit(), &ev);
        let out = match &ev {
            Event::CloseRequest => form::Event::Cancel,
            Event::Pasted(text) => form.paste(text.clone()),
            _ => match form_input(form, &ev, ctx) {
                Some(out) => out,
                None => return Reply::none(),
            },
        };
        let reply = match out {
            form::Event::Cancel | form::Event::Pressed(finddlg::CANCEL) => {
                self.find = None;
                self.seek = None;
                Reply::redraw_all()
            }
            form::Event::Default | form::Event::Pressed(finddlg::FIND_NEXT) => {
                self.last_find = Query {
                    text: form.edit_text(finddlg::QUERY).to_string(),
                    match_case: form.checked(finddlg::MATCH_CASE).unwrap_or(false),
                    up: form.checked(finddlg::UP).unwrap_or(false),
                };
                if !self.last_find.text.is_empty() {
                    self.find_next();
                }
                Reply::redraw_all()
            }
            form::Event::Changed(finddlg::QUERY) => {
                let live = !form.edit_text(finddlg::QUERY).is_empty();
                if let Some(Control::Button { enabled, .. }) =
                    form.item_mut(finddlg::FIND_NEXT).map(|i| &mut i.control)
                {
                    *enabled = live;
                }
                Reply::redraw()
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        };
        Reply {
            copy: clip.copy,
            paste: clip.paste,
            ..reply
        }
    }

    pub(crate) fn draw_find(&self, c: &mut Canvas) {
        let Some(f) = &self.find else {
            return;
        };
        let paint = Paint {
            s: 1,
            ..self.forms.paint()
        };
        c.fill_rect(c.bounds(), self.forms.colors.button_face);
        form::draw(
            c,
            &self.dialog_text,
            &paint,
            f,
            true,
            self.forms.fonts.size_px,
        );
    }

    pub(crate) fn access_find(&self, tree: &mut Tree) {
        if let Some(f) = &self.find {
            let px = self.forms.fonts.size_px;
            oneshot::access_form(f, tree, &self.dialog_text, px);
        }
    }
}

/// Most text runs the pages' text adds to one access tree, a line taking a run per way it reads
/// ([`access::run_count`]).
pub(crate) const ACCESS_RUNS: usize = 1024;
/// Most characters those runs hold.
pub(crate) const ACCESS_CHARS: usize = 16_384;

impl Viewer {
    /// The read text of each page in `shown` (its index and its rect in view) as text runs
    /// under its node, a child of `doc`, and the selection on `doc`; the pages' texts follow
    /// one another, each ending in a line break. Only lines in view get a run, at most
    /// [`ACCESS_RUNS`] holding [`ACCESS_CHARS`]; a page holding runs is a group.
    pub(crate) fn access_text(
        &self,
        tree: &mut Tree,
        doc: NodeId,
        f: &pages::Frame,
        shown: &[(usize, Rect)],
    ) {
        let d = self.d();
        let mut read = Vec::new();
        let mut placed = Vec::new();
        let (mut base, mut chars, mut runs) = (0, 0, 0);
        for &(i, view) in shown {
            let Some(t) = self.texts.get(i as u32).filter(|t| !t.lost && t.len() > 0) else {
                continue;
            };
            let page = f.page(i);
            let size = self.upright(i as u32);
            let px = |v: f32, o: i32| (f64::from(o) + f64::from(v) * f.scale) / d;
            let parent = Tree::id_of(doc, i);
            let before = placed.len();
            for (bytes, b, down) in t.line_texts() {
                let b = f.turn.boxed(size, b);
                let shown_down = down != (f.turn.quarters() % 2 == 1);
                let (x0, y0) = (px(b[0], page.x), px(b[1], page.y));
                let rect = Rect::new(
                    x0.floor() as i32,
                    y0.floor() as i32,
                    (px(b[2], page.x) - x0.floor()).ceil() as i32,
                    (px(b[3], page.y) - y0.floor()).ceil() as i32,
                );
                if !rect.intersects(view) {
                    continue;
                }
                if runs == ACCESS_RUNS || chars == ACCESS_CHARS {
                    break;
                }
                let line = &t.all()[bytes.clone()];
                let places: Vec<(f32, f32)> = (access::characters(line))
                    .take(ACCESS_CHARS - chars)
                    .map(|ch| {
                        let at = bytes.start + (ch.as_ptr() as usize - line.as_ptr() as usize);
                        let g = f.turn.boxed(size, t.byte_box(at, down));
                        let (from, to) = match shown_down {
                            true => (
                                px(g[1], page.y) - f64::from(rect.y),
                                px(g[3], page.y) - f64::from(rect.y),
                            ),
                            false => (
                                px(g[0], page.x) - f64::from(rect.x),
                                px(g[2], page.x) - f64::from(rect.x),
                            ),
                        };
                        (from as f32, (to - from) as f32)
                    })
                    .collect();
                let end = (access::characters(line).nth(places.len())).map_or(line.len(), |ch| {
                    ch.as_ptr() as usize - line.as_ptr() as usize
                });
                let n = places.len();
                let line = access::Placed {
                    parent,
                    line: access::Line {
                        text: &line[..end],
                        start: base + bytes.start,
                        rect,
                        hard_break: true,
                    },
                    places,
                    down: shown_down,
                };
                let more = access::run_count(&line);
                if runs + more > ACCESS_RUNS {
                    // No later line gets a run either.
                    runs = ACCESS_RUNS;
                    break;
                }
                (runs, chars) = (runs + more, chars + n);
                placed.push(line);
            }
            if placed.len() > before
                && let Some(n) = tree.get_mut(parent)
            {
                n.set_role(access::accesskit::Role::Group);
            }
            read.push((i as u32, base, t));
            base += t.all().len() + 1;
        }
        if placed.is_empty() {
            return;
        }
        let offset = |(p, c): (u32, usize)| {
            (read.iter())
                .find(|(q, ..)| p <= *q)
                .map_or(base - 1, |&(q, at, t)| {
                    at + if p == q { t.byte_of(c) } else { 0 }
                })
        };
        let (anchor, head) = self.ends().map_or((0, 0), |(a, h)| (offset(a), offset(h)));
        access::placed_runs(tree, doc, &placed, anchor, head);
    }
}

/// Box `b` on page `page`, upright `size` points, in the column, device px: left, top, right,
/// bottom.
fn device_box(f: &pages::Frame, page: u32, size: (f32, f32), b: [f32; 4]) -> (i32, i32, i32, i32) {
    let b = f.turn.boxed(size, b);
    let r = f.col.rects[page as usize];
    let at = |v: f32, o: i32| o + (f64::from(v) * f.scale).round() as i32;
    (at(b[0], r.x), at(b[1], r.y), at(b[2], r.x), at(b[3], r.y))
}

/// How far past the edges of `view` point `(x, y)` is, each axis, negative past the left or
/// top: an autoscroll tick pans the pages that far, so they scroll faster the farther out the
/// pointer is held.
fn past_edge(view: Rect, x: i32, y: i32) -> (i32, i32) {
    let past = |v: i32, lo: i32, hi: i32| (v - lo).min(0) + (v - hi).max(0);
    (
        past(x, view.x, view.right()),
        past(y, view.y, view.bottom()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_past_the_view_scrolls_by_how_far_past_it_is() {
        let view = Rect::new(10, 20, 100, 50);
        assert_eq!(past_edge(view, 50, 40), (0, 0), "inside");
        assert_eq!(past_edge(view, 50, 75), (0, 5));
        assert_eq!(past_edge(view, 50, 110), (0, 40), "farther, faster");
        assert_eq!(past_edge(view, 4, 0), (-6, -20), "up and to the left");
        assert_eq!(past_edge(view, 130, 40), (20, 0));
    }
}
