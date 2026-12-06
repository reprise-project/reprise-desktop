//! Picked text and Find. A drag over a page picks text: the selection runs between two spots on
//! the pages and is resolved to carets between glyphs once those pages' text is read
//! ([`PageText`]); a drag beside the pages pans them. Find Next searches from the selection, or
//! from the current page, page by page round the document, asking the renderer for each page's
//! text as it goes, and picks and shows the match. A copy takes the selection's text page by
//! page as it is read, so the text layers it passed can go.

use std::ops::Range;

use super::*;
use repriseapp::keys::{form_clipboard, form_input};
use repriseapp::oneshot;
use reprisekit::controls::finddlg::{self, FindFields};
use reprisekit::controls::form::{self, Control};
use reprisekit::controls::imageview;
use reprisekit::controls::pagecolumn;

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Selection {
    pub(crate) anchor: Spot,
    pub(crate) head: Spot,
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
}

/// An Edit > Copy waiting on pages' text: the selection's text before page `next`.
pub(crate) struct Copying {
    next: u32,
    text: String,
    /// Pages left out because their text could not be read.
    lost: usize,
}

impl Viewer {
    /// Puts `s` in place of the selection, dropping a copy waiting on the one before and a
    /// running Find.
    pub(crate) fn select(&mut self, s: Option<Selection>) {
        self.selection = s;
        self.copying = None;
        self.seek = None;
    }

    fn caret(&self, s: Spot) -> Option<(u32, usize)> {
        let t = self.texts.get(s.page())?;
        Some(match s {
            Spot::At { page, x, y } => (page, t.caret_at(x, y)),
            Spot::Caret { page, at } => (page, at.min(t.len())),
        })
    }

    /// The selection's ends in order, once the text under both is read.
    pub(crate) fn picked(&self) -> Option<((u32, usize), (u32, usize))> {
        let s = self.selection?;
        let (a, b) = (self.caret(s.anchor)?, self.caret(s.head)?);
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
        if s.anchor == s.head {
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

    /// Edit > Copy: the selection's text once every page it covers is read. A copy that waits
    /// redraws, so the draw asks for those pages.
    pub(crate) fn copy(&mut self) -> Reply {
        let Some(s) = self.selection else {
            return Reply::none();
        };
        self.copying = Some(Copying {
            next: s.anchor.page().min(s.head.page()),
            text: String::new(),
            lost: 0,
        });
        let r = self.copied();
        Reply {
            redraw: self.copying.is_some(),
            ..r
        }
    }

    /// Takes the waiting copy's pages read since, pages a line break apart; the copy once the
    /// last is in, or none when it holds no text. A copy past its cap (`copy_bytes`), or one that left
    /// out a page that could not be read, says so in a box.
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
            (true, n) => Some(tr!("copy-cut", size = most >> 20, lost = n)),
            (false, 0) => None,
            (false, n) => Some(tr!("copy-lost", count = n)),
        };
        if let Some(text) = said {
            let icon = self.warn_icon.clone();
            self.error.inform_over(MAIN, &tr!("name"), text, icon);
        }
        Reply {
            copy: (!c.text.is_empty()).then_some(c.text),
            redraw_all: cut || c.lost > 0,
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
        let rects = &f.col.rects;
        let i = match near {
            false => pagecolumn::at(&f.col, cx, cy, 0)?,
            true => rects
                .partition_point(|r| r.bottom() <= cy)
                .min(rects.len().checked_sub(1)?),
        };
        let r = rects[i];
        let pt = |v: i32, o: i32, len: i32| (f64::from((v - o).clamp(0, len)) / f.scale) as f32;
        Some(Spot::At {
            page: i as u32,
            x: pt(cx, r.x, r.width),
            y: pt(cy, r.y, r.height),
        })
    }

    /// A left press at `(x, y)` in the page area: on a page it starts a selection there (with
    /// Shift, moves the selection's head there); elsewhere it drops the selection. True when it
    /// took the press.
    pub(crate) fn press_text(&mut self, x: i32, y: i32, shift: bool, ctx: &Ctx) -> bool {
        let Some(spot) = self.spot_at(x, y, false, ctx) else {
            self.select(None);
            return false;
        };
        let anchor = match (shift, self.selection) {
            (true, Some(s)) => s.anchor,
            _ => spot,
        };
        self.select(Some(Selection { anchor, head: spot }));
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

    /// The pages whose text is wanted, read or not, most wanted first: the selection's ends,
    /// the pages it covers in view while the text read of them fits the text budget, the next
    /// pages a waiting copy takes, then those a waiting Find Next searches next.
    pub(crate) fn text_pages(&self) -> Vec<u32> {
        let mut pages: Vec<u32> = Vec::new();
        if let Some(s) = self.selection {
            let (a, b) = (s.anchor.page(), s.head.page());
            let (lo, hi) = (a.min(b), a.max(b));
            pages.extend([a, b]);
            let mut held = 0;
            pages.extend(
                (lo.max(self.shown.start)..(hi + 1).min(self.shown.end)).take_while(|&p| {
                    let room = held <= self.texts.cap();
                    held += self.texts.bytes_of(p);
                    room
                }),
            );
            if let Some(c) = &self.copying {
                pages.extend((c.next..=hi).take(SEEK_AHEAD));
            }
        }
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
    /// when there is none yet.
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
                let page = s.page;
                self.seek = None;
                self.select(Some(Selection {
                    anchor: Spot::Caret {
                        page,
                        at: hit.start,
                    },
                    head: Spot::Caret { page, at: hit.end },
                }));
                self.to_reveal = Some(page);
                return true;
            }
            s.left -= 1;
            s.from = None;
            s.page = match down {
                true => (s.page + 1) % n,
                false => (s.page + n - 1) % n,
            };
            if s.left == 0 {
                let text = std::mem::take(&mut s.query.text);
                self.seek = None;
                self.not_found(text);
                return true;
            }
        }
        false
    }

    fn not_found(&mut self, text: String) {
        let icon = self.info_icon.clone();
        let over = if self.find.is_some() { FIND } else { MAIN };
        self.error
            .inform_over(over, &tr!("name"), tr!("not-found", text = text), icon);
    }

    /// Scrolls the selection on page `page` into view when it is not.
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
        let r = f.col.rects[page as usize];
        let at = |v: f32, o: i32| o + (f64::from(v) * f.scale).round() as i32;
        let (x0, y0, x1, y1) = (at(b[0], r.x), at(b[1], r.y), at(b[2], r.x), at(b[3], r.y));
        let view = f.lay.device_view();
        if y0 < self.pages.top || y1 > self.pages.top + view.height {
            self.pages.top = y0 - view.height / 3;
        }
        if x0 < self.pages.left || x1 > self.pages.left + view.width {
            self.pages.left = x0 - view.width / 4;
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
