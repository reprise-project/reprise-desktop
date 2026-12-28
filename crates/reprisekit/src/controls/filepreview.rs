//! File preview: one file as its picture, its text or a card of its facts, in a window of its own
//! or in a pane beside a folder's view ([`draw_pane`]). The host reads the file.

use crate::access::{self, Tree, accesskit};
use crate::controls::multiedit::{self, Metrics, MultiEdit, View};
use crate::controls::scrollbar::ThumbDrag;
use crate::look::widgets::item;
use crate::paint::Paint;
use crate::pointer::{Axis, Pointer, ScrollHit};
use crate::raster::{Canvas, Rect, fit_size};
use crate::text::{Align, TextRenderer};
use crate::textedit::Caret;
use crate::textedit::keysym;
use crate::theme::TextUnits;
use accesskit::{Node, NodeId, Role};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

/// Bytes of a text file read for its preview.
pub const TEXT_BYTES: usize = 256 << 10;
/// Read to tell a file of unknown type for text.
pub const SNIFF_BYTES: usize = 8 << 10;
pub const PAD: i32 = 8;
pub const ICON_PX: i32 = 48;
pub const CARD: (i32, i32) = (360, ICON_PX + 2 * PAD + 24);
/// The smallest client a picture gets, so a 16 px icon file still has a window to grab.
pub const MIN_PICTURE: (i32, i32) = (200, 120);
/// What the text box is sized for before the work area caps it.
pub const TEXT_COLS: i32 = 80;
pub const TEXT_ROWS: i32 = 30;
const CARD_GAP: i32 = 12;
const CARD_LINE: i32 = 16;

/// How a file's preview is read. A sniffed file that is no text shows its cached thumbnail or its
/// card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Picture,
    /// Its cached thumbnail, else its source.
    Svg,
    Text,
    Font,
    Other,
}

/// An unknown type is sniffed.
pub fn route(mime: Option<&str>) -> Route {
    let Some(m) = mime else {
        return Route::Other;
    };
    let text_app = [
        "application/json",
        "application/xml",
        "application/javascript",
        "application/x-shellscript",
        "application/toml",
        "application/x-yaml",
        "application/yaml",
        "application/x-desktop",
        "application/x-perl",
        "application/x-ruby",
        "application/sql",
        "application/x-subrip",
    ];
    let font_app =
        ["application/x-font-ttf", "application/x-font-otf", "application/vnd.ms-opentype"];
    if m == "image/svg+xml" {
        Route::Svg
    } else if m.starts_with("font/") || font_app.contains(&m) {
        Route::Font
    } else if m.starts_with("image/") {
        Route::Picture
    } else if m.starts_with("text/") || text_app.contains(&m) || m.ends_with("+xml") {
        Route::Text
    } else {
        Route::Other
    }
}

/// No NUL, and UTF-8 save for a character the read cut in two at the end.
pub fn looks_text(head: &[u8]) -> bool {
    if head.contains(&0) {
        return false;
    }
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    }
}

/// Invalid UTF-8 is replaced, and a character cut at the end dropped.
pub fn text_of(bytes: &[u8]) -> String {
    let end = match std::str::from_utf8(bytes) {
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        _ => bytes.len(),
    };
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// `size` is `None` for a folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub name: String,
    pub kind: String,
    pub size: Option<String>,
    pub modified: String,
}

impl Facts {
    fn lines(&self) -> Vec<String> {
        let mut out = vec![tr!("filepreview-type", kind = self.kind.as_str())];
        if let Some(s) = &self.size {
            out.push(tr!("filepreview-size", size = s.as_str()));
        }
        if !self.modified.is_empty() {
            out.push(tr!("filepreview-modified", modified = self.modified.as_str()));
        }
        out
    }
}

pub enum Body {
    /// Shows until the read lands, and for a file that has no preview.
    Card,
    /// Fitted to the work area; its logical size is its size in the window.
    Picture(Canvas),
    /// Read-only.
    Text(MultiEdit),
    /// A pane's words in place of a file, blank while the read is out.
    Note(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Close,
    /// Open the file in its program, then close.
    Open,
    /// Move the folder's selection this many items along the view's order, held to its ends.
    Step(i64),
    /// Scroll text by pages, or to an end.
    Page(i64),
    Copy,
    SelectAll,
    None,
}

pub fn key(sym: u32, ctrl: bool, alt: bool) -> Action {
    if alt {
        return Action::None;
    }
    match sym {
        keysym::SPACE | keysym::ESCAPE => Action::Close,
        keysym::RETURN | keysym::KP_ENTER => Action::Open,
        keysym::HOME | keysym::KP_HOME if ctrl => Action::Page(i64::MIN / 2),
        keysym::END | keysym::KP_END if ctrl => Action::Page(i64::MAX / 2),
        0x41 | 0x61 if ctrl => Action::SelectAll,
        0x43 | 0x63 if ctrl => Action::Copy,
        _ if ctrl => Action::None,
        keysym::LEFT | keysym::KP_LEFT | keysym::UP | keysym::KP_UP => Action::Step(-1),
        keysym::RIGHT | keysym::KP_RIGHT | keysym::DOWN | keysym::KP_DOWN => Action::Step(1),
        keysym::HOME | keysym::KP_HOME => Action::Step(i64::MIN / 2),
        keysym::END | keysym::KP_END => Action::Step(i64::MAX / 2),
        keysym::PAGE_UP | keysym::KP_PAGE_UP => Action::Page(-1),
        keysym::PAGE_DOWN | keysym::KP_PAGE_DOWN => Action::Page(1),
        _ => Action::None,
    }
}

/// A picture shrunk to a width, height and scale.
type Fitted = ((i32, i32, i32), Canvas);

pub struct FilePreview {
    pub facts: Facts,
    /// [`ICON_PX`] square.
    pub icon: Option<Rc<Canvas>>,
    body: Body,
    pub view: View,
    pub thumb: ThumbDrag,
    /// Follows the pointer only while an arrow is held.
    bars: Pointer<(Axis, ScrollHit)>,
    /// Where the pointer is while a press on the text is held.
    selecting: Option<(i32, i32)>,
    /// That is where a tick scrolls the text.
    scrolling: bool,
    /// The picture at the size it last drew at.
    fitted: RefCell<Option<Fitted>>,
}

impl FilePreview {
    /// The card for `facts`, until the host's read lands a body.
    pub fn new(facts: Facts, icon: Option<Rc<Canvas>>) -> FilePreview {
        FilePreview {
            facts,
            icon,
            body: Body::Card,
            view: View::default(),
            thumb: ThumbDrag::default(),
            bars: Pointer::new(),
            selecting: None,
            scrolling: false,
            fitted: RefCell::new(None),
        }
    }

    pub fn body(&self) -> &Body {
        &self.body
    }

    pub fn set_body(&mut self, body: Body) {
        self.body = body;
        self.view = View::default();
        self.thumb = ThumbDrag::default();
        (self.selecting, self.scrolling) = (None, false);
        self.fitted.replace(None);
    }

    /// Made once per size and scale.
    fn fitted(&self, pic: &Canvas, w: i32, h: i32) -> std::cell::Ref<'_, Canvas> {
        let key = (w, h, pic.scale());
        let fresh = matches!(&*self.fitted.borrow(), Some((k, _)) if *k == key);
        if !fresh {
            let c = pic.resample_box(w as u32, h as u32);
            self.fitted.replace(Some((key, c)));
        }
        std::cell::Ref::map(self.fitted.borrow(), |f| &f.as_ref().expect("just made").1)
    }

    /// The size the window opens at, inside `within`, the work area's share.
    pub fn size(
        &self,
        u: TextUnits,
        mono: &TextRenderer,
        m: &Metrics,
        within: (i32, i32),
    ) -> (i32, i32) {
        let card = u.size(CARD);
        let want = match &self.body {
            Body::Card | Body::Note(_) => card,
            Body::Picture(p) => (
                (p.width as i32 + 2 * PAD).max(MIN_PICTURE.0),
                (p.height as i32 + 2 * PAD).max(MIN_PICTURE.1),
            ),
            Body::Text(_) => {
                let col = mono.advance('0', false, m.font_px).max(1);
                // The edge (2 px a side), the text's 1 px inset, a bar each way and the margin.
                let w = TEXT_COLS * col + 6 + m.bar + 2 * PAD;
                let h = TEXT_ROWS * m.line_h + 6 + m.bar + 2 * PAD;
                (w, h)
            }
        };
        (want.0.min(within.0.max(card.0)), want.1.min(within.1.max(card.1)))
    }

    /// `None` without text.
    pub fn text_layout(
        &self,
        mono: &TextRenderer,
        m: &Metrics,
        r: Rect,
    ) -> Option<multiedit::Layout> {
        let Body::Text(edit) = &self.body else {
            return None;
        };
        Some(multiedit::layout(mono, m, edit, r.inset(PAD), 1))
    }

    /// `by` is in rows. True when it moved.
    pub fn scroll(&mut self, by: i64, mono: &TextRenderer, m: &Metrics, r: Rect) -> bool {
        let Some(lay) = self.text_layout(mono, m, r) else {
            return false;
        };
        self.view.scroll_lines(by, &lay)
    }

    /// True when it moved.
    pub fn page(&mut self, pages: i64, mono: &TextRenderer, m: &Metrics, r: Rect) -> bool {
        let Some(lay) = self.text_layout(mono, m, r) else {
            return false;
        };
        let lines = lay.total as i64;
        let by = pages.saturating_mul(lay.rows as i64).clamp(-lines, lines);
        self.view.scroll_lines(by, &lay)
    }

    /// A left press on a scrollbar or on the text, where `extend` keeps the selection's anchor.
    /// True when it scrolled or the selection changed.
    pub fn press(
        &mut self,
        at: (i32, i32),
        extend: bool,
        mono: &TextRenderer,
        m: &Metrics,
        r: Rect,
    ) -> bool {
        let (Some(lay), Body::Text(edit)) = (self.text_layout(mono, m, r), &mut self.body) else {
            return false;
        };
        if let Some((bar, hit)) = multiedit::bar_hit(mono, m, edit, &lay, self.view, at.0, at.1) {
            self.thumb.press(bar, hit);
            self.bars.press_bar(hit.part().map(|p| (bar, p)));
            let to = self.view.press_bar(mono, m, edit, &lay, bar, hit);
            return std::mem::replace(&mut self.view, to) != to;
        }
        if !lay.inner.contains(at.0, at.1) {
            return false;
        }
        self.selecting = Some(at);
        let pos = multiedit::pos_at(mono, m, edit, &lay, self.view, at.0, at.1);
        edit.place(pos, extend)
    }

    /// While the left button is held. True when the thumb or the selection moved.
    pub fn motion(&mut self, at: (i32, i32), mono: &TextRenderer, m: &Metrics, r: Rect) -> bool {
        if !self.thumb.holding() && !self.thumb.ticking() && self.selecting.is_none() {
            return false;
        }
        let (Some(lay), Body::Text(edit)) = (self.text_layout(mono, m, r), &mut self.body) else {
            return false;
        };
        if let Some((x, y)) = &mut self.selecting {
            (*x, *y) = at;
            let step = multiedit::select_drag(mono, m, edit, &lay, &mut self.view, *x, *y, false);
            self.scrolling = step.scrolling;
            return step.changed;
        }
        if self.thumb.ticking() {
            let over = multiedit::bar_hit(mono, m, edit, &lay, self.view, at.0, at.1);
            self.bars.motion(over.and_then(|(bar, hit)| Some((bar, hit.part()?))));
            return false;
        }
        match multiedit::drag_bar(mono, m, edit, &lay, self.view, &self.thumb, at) {
            Some(v) if v != self.view => {
                self.view = v;
                true
            }
            _ => false,
        }
    }

    /// Whether an arrow is held or a selection drag rests at an edge: the host sends
    /// [`FilePreview::tick`].
    pub fn ticking(&self) -> bool {
        self.thumb.ticking() || self.scrolling
    }

    /// True when it scrolled.
    pub fn tick(&mut self, now: Instant, mono: &TextRenderer, m: &Metrics, r: Rect) -> bool {
        if let Some((x, y)) = self.selecting.filter(|_| self.scrolling) {
            let (Some(lay), Body::Text(edit)) = (self.text_layout(mono, m, r), &mut self.body)
            else {
                return false;
            };
            let step = multiedit::select_drag(mono, m, edit, &lay, &mut self.view, x, y, true);
            self.scrolling = step.scrolling;
            return step.changed;
        }
        let Some((bar, hit)) = self.thumb.tick(now, self.bars.lit()) else {
            return false;
        };
        let (Some(lay), Body::Text(edit)) = (self.text_layout(mono, m, r), &self.body) else {
            return false;
        };
        let to = self.view.press_bar(mono, m, edit, &lay, bar, hit);
        std::mem::replace(&mut self.view, to) != to
    }

    /// Returns the text a selection drag picked, for the primary selection.
    pub fn release(&mut self) -> Option<String> {
        self.thumb.release();
        (self.selecting, self.scrolling) = (None, false);
        match &mut self.body {
            Body::Text(edit) => edit.settle_pick(),
            _ => None,
        }
    }

    /// True when the selection changed.
    pub fn select_all(&mut self) -> bool {
        let Body::Text(edit) = &mut self.body else {
            return false;
        };
        let before = edit.selection();
        edit.select_all();
        edit.selection() != before
    }

    pub fn copy(&self) -> Option<String> {
        match &self.body {
            Body::Text(edit) if edit.has_selection() => Some(edit.copy_text()),
            _ => None,
        }
    }
}

/// The icon and the lines, the name first.
pub fn card_layout(u: TextUnits, r: Rect, lines: usize) -> (Rect, Vec<Rect>) {
    let icon = Rect::new(r.x + PAD + 4, r.y + PAD + 4, ICON_PX, ICON_PX);
    let x = icon.right() + u.len(CARD_GAP);
    let (w, line) = ((r.right() - PAD - x).max(0), u.len(CARD_LINE));
    let rows = (0..lines).map(|i| Rect::new(x, icon.y + i as i32 * line, w, line)).collect();
    (icon, rows)
}

/// Centred, and shrunk to fit a smaller window.
pub fn picture_rect(picture: &Canvas, r: Rect) -> Rect {
    let room = r.inset(PAD);
    let (w, h) = fit_size(
        picture.width,
        picture.height,
        (room.width.max(1) as u32, room.height.max(1) as u32),
    );
    let (w, h) = (w as i32, h as i32);
    Rect::new(room.x + (room.width - w) / 2, room.y + (room.height - h) / 2, w, h)
}

/// On the ground the caller filled `r` with; a [`Body::Note`] is centred.
#[expect(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas,
    p: &Paint,
    text: &TextRenderer,
    px: u32,
    mono: &TextRenderer,
    m: &Metrics,
    qv: &FilePreview,
    r: Rect,
) {
    let cs = p.cs;
    match &qv.body {
        Body::Note(note) => {
            let shown = text.ellipsize(note, r.inset(PAD).width, false, px);
            let ink = item::message_ink(p, cs.window_text);
            text.draw(c, r, &shown, false, ink, Align::Center, px);
        }
        Body::Picture(pic) => {
            let at = picture_rect(pic, r);
            if (at.width, at.height) == (pic.width as i32, pic.height as i32) {
                c.blit_over(at.x, at.y, pic);
            } else {
                c.blit_over(at.x, at.y, &qv.fitted(pic, at.width, at.height));
            }
        }
        Body::Text(edit) => {
            let lay = multiedit::layout(mono, m, edit, r.inset(PAD), 1);
            let paint = Paint { s: 1, ..*p };
            multiedit::draw(c, mono, &paint, m, edit, qv.view, &lay, Caret::Inert, None);
        }
        Body::Card => {
            let lines = qv.facts.lines();
            let (icon, rows) = card_layout(p.text, r, lines.len() + 1);
            if let Some(i) = &qv.icon {
                let i = crate::icon::on_canvas(i, c, (icon.x, icon.y), cs.window_text, p.s);
                c.blit_over(icon.x, icon.y, &i);
            }
            let name = text.ellipsize(&qv.facts.name, rows[0].width, true, px);
            text.draw(c, rows[0], &name, true, cs.window_text, Align::Left, px);
            for (line, row) in lines.iter().zip(&rows[1..]) {
                let shown = text.ellipsize(line, row.width, false, px);
                text.draw(c, *row, &shown, false, cs.window_text, Align::Left, px);
            }
        }
    }
}

/// Nodes under `parent`; the text box takes the focus.
pub fn access(
    tree: &mut Tree,
    parent: NodeId,
    qv: &FilePreview,
    u: TextUnits,
    mono: &TextRenderer,
    m: &Metrics,
    r: Rect,
) {
    if let Some(text) = access_pane(tree, parent, qv, u, mono, m, r) {
        tree.set_focus(text);
    }
}

/// [`access`] for a pane, which leaves the focus where it is. Returns the text box's node.
pub fn access_pane(
    tree: &mut Tree,
    parent: NodeId,
    qv: &FilePreview,
    u: TextUnits,
    mono: &TextRenderer,
    m: &Metrics,
    r: Rect,
) -> Option<NodeId> {
    match &qv.body {
        Body::Picture(pic) => {
            let at = picture_rect(pic, r);
            tree.push(parent, "picture", access::titled(Role::Image, at, &qv.facts.name));
        }
        Body::Text(edit) => {
            let lay = multiedit::layout(mono, m, edit, r.inset(PAD), 1);
            return Some(multiedit::access(edit, qv.view, &lay, m, mono, tree, parent, "text"));
        }
        Body::Note(note) if !note.is_empty() => {
            tree.push(parent, "note", value(r, note));
        }
        Body::Note(_) => {}
        Body::Card => {
            let lines = qv.facts.lines();
            let (icon, rows) = card_layout(u, r, lines.len() + 1);
            tree.push(parent, "icon", access::titled(Role::Image, icon, &qv.facts.kind));
            tree.push(parent, "name", value(rows[0], &qv.facts.name));
            for (i, (line, row)) in lines.iter().zip(&rows[1..]).enumerate() {
                tree.push(parent, ("line", i), value(*row, line));
            }
        }
    }
    None
}

/// A file name's `&` is no access key.
fn value(r: Rect, text: &str) -> Node {
    let mut n = access::node(Role::Label, r);
    n.set_value(text);
    n
}

#[cfg(test)]
#[path = "filepreview_tests.rs"]
mod tests;
