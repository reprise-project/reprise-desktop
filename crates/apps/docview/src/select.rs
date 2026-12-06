//! Picked text and Find. A selection runs between two spots on the pages and is resolved to
//! carets between glyphs once those pages' text is read ([`PageText`]). Find Next searches
//! from the selection, or from the current page, page by page round the document, asking the
//! renderer for each page's text as it goes, and picks and shows the match.

use std::ops::Range;

use super::*;
use repriseapp::keys::{form_clipboard, form_input};
use repriseapp::oneshot;
use reprisekit::controls::finddlg::{self, FindFields};
use reprisekit::controls::form::{self, Control};

/// Pages a waiting Find Next asks the text of at once.
const SEEK_AHEAD: usize = 4;

/// One end of a selection: a caret between a page's glyphs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Spot {
    Caret { page: u32, at: usize },
}

impl Spot {
    fn page(self) -> u32 {
        match self {
            Spot::Caret { page, .. } => page,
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

impl Viewer {
    fn caret(&self, s: Spot) -> Option<(u32, usize)> {
        let t = self.texts.get(s.page())?;
        Some(match s {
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

    /// The boxes the selection fills on page `i`, points.
    pub(crate) fn picked_boxes(&self, i: u32) -> Vec<[f32; 4]> {
        match (self.picked_on(i), self.texts.get(i)) {
            (Some(r), Some(t)) => t.boxes(r),
            _ => Vec::new(),
        }
    }

    /// The pages whose text is wanted, read or not, most wanted first: those of the selection
    /// in view, then those a waiting Find Next searches next.
    pub(crate) fn text_pages(&self) -> Vec<u32> {
        let mut pages: Vec<u32> = Vec::new();
        if let Some(s) = self.selection {
            let (a, b) = (s.anchor.page(), s.head.page());
            let (lo, hi) = (a.min(b), a.max(b));
            pages.extend(lo.max(self.shown.start)..(hi + 1).min(self.shown.end));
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
                self.selection = Some(Selection {
                    anchor: Spot::Caret {
                        page,
                        at: hit.start,
                    },
                    head: Spot::Caret { page, at: hit.end },
                });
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
