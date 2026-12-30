//! The text tool's box, at `Doc::text_box` on the picture. Its lines wrap at its width and it grows
//! down as rows are added; a box a click opened also widens with its widest line, up to the
//! picture's right edge.

use crate::bitmap::{Bitmap, normal};
use reprisekit::controls::multiedit::{self, Metrics, MultiEdit, MultiKey, Pos, View};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{Align, TextRenderer};
use reprisekit::textedit::Preedit;
use reprisekit::theme::{Color, FontConfig};
use std::cell::RefCell;
use std::cmp::Ordering;

pub const SIZES: [u32; 18] =
    [8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 36, 48, 72, 96, 144, 200, 300];

/// The largest size the toolbar's Size field takes: a headline on a camera's picture.
pub const MAX_SIZE: u32 = 999;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Font {
    pub family: String,
    pub px: u32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// The secondary colour fills the box behind the text.
    pub opaque: bool,
}

impl Default for Font {
    fn default() -> Font {
        Font {
            family: "DejaVu Sans".into(),
            px: 16,
            bold: false,
            italic: false,
            underline: false,
            opaque: false,
        }
    }
}

/// The kit's edit wraps a row this far short of its width.
const CARET_ROOM: i32 = 3;

/// A clicked box's first width.
const CLICKED_EMS: i32 = 4;

/// The bytes at each end of a line read for the ink its end glyphs lean past its advances.
const INK_ENDS: usize = 256;

/// Px of font size for each px of thickness, at least one.
const UNDERLINE_PER_PX: u32 = 16;

/// The text with the input method's put in at the caret.
struct Composed {
    preedit: Preedit,
    edit: MultiEdit,
    /// Where the composed text starts and ends.
    run: (Pos, Pos),
    caret_shows: bool,
}

pub struct TextBox {
    pub edit: MultiEdit,
    /// What the box shows in place of `edit` until the input method commits its text.
    composed: Option<Composed>,
    pub font: Font,
    /// The widest a clicked box may grow, in picture px.
    grow: Option<i32>,
    renderer: RefCell<Option<(String, TextRenderer)>>,
}

impl Default for TextBox {
    fn default() -> TextBox {
        TextBox {
            edit: MultiEdit::new(""),
            composed: None,
            font: Font::default(),
            grow: None,
            renderer: RefCell::new(None),
        }
    }
}

impl TextBox {
    /// Slanted when the font is italic.
    fn with_renderer<T>(&self, f: impl FnOnce(&TextRenderer) -> T) -> T {
        self.load_renderer();
        let slot = self.renderer.borrow();
        let (_, r) = slot.as_ref().expect("loaded above");
        f(self.face(r))
    }

    fn face<'r>(&self, r: &'r TextRenderer) -> &'r TextRenderer {
        match self.font.italic {
            true => r.italic(),
            false => r,
        }
    }

    /// The next draw loads the family again.
    pub fn reload_font(&self) {
        self.renderer.take();
    }

    fn load_renderer(&self) {
        let mut slot = self.renderer.borrow_mut();
        if slot.as_ref().is_none_or(|(fam, _)| *fam != self.font.family) {
            let r = TextRenderer::load(&FontConfig {
                family: vec![self.font.family.clone()],
                size_px: self.font.px,
                antialias: true,
                ..FontConfig::default()
            });
            *slot = Some((self.font.family.clone(), r));
        }
    }

    pub fn line_h(&self) -> i32 {
        let (px, bold) = (self.font.px, self.font.bold);
        self.with_renderer(|r| r.line(Rect::new(0, 0, 1, 1), bold, px).map(|(_, h)| h))
            .unwrap_or(self.font.px as i32 * 5 / 4)
            .max(1)
    }

    fn metrics(&self) -> Metrics {
        Metrics {
            font_px: self.font.px,
            bold: self.font.bold,
            line_h: self.line_h(),
            bars_always: false,
            flat: true,
            wrap: true,
            ..Metrics::default()
        }
    }

    fn shown(&self) -> &MultiEdit {
        self.composed.as_ref().map_or(&self.edit, |c| &c.edit)
    }

    /// True when that changes what the box shows.
    pub fn compose(&mut self, preedit: Option<&Preedit>) -> bool {
        if self.composed.as_ref().map(|c| &c.preedit) == preedit {
            return false;
        }
        self.composed = preedit.map(|p| {
            let (edit, run, caret_shows) = self.edit.compose(p);
            Composed { preedit: p.clone(), edit, run, caret_shows }
        });
        true
    }

    pub fn composing(&self) -> bool {
        self.composed.is_some()
    }

    /// An input method may hide the caret in the text it composes.
    pub fn caret_shows(&self) -> bool {
        self.composed.as_ref().is_none_or(|c| c.caret_shows)
    }

    /// The rows of `edit` in a box `w` px wide, which Up, Down, Home and End also move by.
    fn laid(r: &TextRenderer, m: &Metrics, edit: &MultiEdit, w: i32) -> multiedit::Layout {
        let tall = Rect::new(0, 0, w.max(1), 1 << 20);
        multiedit::layout(r, m, edit, tall, 1)
    }

    pub fn clear(&mut self) {
        self.edit = MultiEdit::new("");
        self.composed = None;
        self.grow = None;
    }

    /// A click, a 1x1 `r`, opens a box a line tall and a few characters wide that widens as text is
    /// typed, up to `room` px.
    pub fn opened(&mut self, r: Rect, room: i32) -> Rect {
        let clicked = r.width == 1 && r.height == 1;
        self.grow = clicked.then_some(room);
        if !clicked {
            return r;
        }
        let w = (self.font.px as i32 * CLICKED_EMS).min(room);
        Rect::new(r.x, r.y, w, self.line_h())
    }

    /// A key in a box `w` px wide.
    pub fn key(&mut self, key: MultiKey, w: i32) -> multiedit::Took {
        self.composed = None;
        let m = self.metrics();
        self.load_renderer();
        let slot = self.renderer.borrow();
        let (_, r) = slot.as_ref().expect("loaded above");
        let r = self.face(r);
        Self::laid(r, &m, &self.edit, w);
        self.edit.key(key, r, &m)
    }

    /// Keeps at most `max_lines` lines, and `max_lines` times the box's widest in chars: each char
    /// moves the pen at least a px, so text past that would wrap below the picture's bottom.
    pub fn paste(&mut self, text: &str, max_lines: usize, w: i32) -> bool {
        self.composed = None;
        let (from, to) = self.edit.selection();
        let kept = self.edit.lines().len() - (to.line - from.line);
        let room = max_lines.saturating_sub(kept);
        let text = match text.match_indices('\n').nth(room) {
            Some((i, _)) => &text[..i],
            None => text,
        };
        let widest = self.grow.unwrap_or(w).max(w).max(1) as usize;
        let text = match text.char_indices().nth(max_lines.saturating_mul(widest)) {
            Some((i, _)) => &text[..i],
            None => text,
        };
        self.edit.paste(text)
    }

    /// `r` grown down to hold every row, and for a clicked box right to hold its widest line.
    pub fn fit(&self, r: Rect) -> Rect {
        let m = self.metrics();
        let (w, rows) = self.with_renderer(|t| {
            let w = match self.grow {
                Some(room) => {
                    (self.widest_ink(t, &m) + CARET_ROOM).clamp(r.width, room.max(r.width))
                }
                None => r.width,
            };
            (w, Self::laid(t, &m, self.shown(), w).total)
        });
        let h = rows as i32 * self.line_h();
        Rect::new(r.x, r.y, w, r.height.max(h))
    }

    /// Ink included: a slanted last glyph leans past its advance, a slanted descender left of the
    /// pen. A line's width is kept until the line changes.
    fn widest_ink(&self, t: &TextRenderer, m: &Metrics) -> i32 {
        let (px, bold) = (self.font.px, self.font.bold);
        let edit = self.shown();
        let ink = (edit.lines().iter().enumerate()).map(|(i, l)| {
            let head = &l[..l.floor_char_boundary(INK_ENDS)];
            let tail = &l[l.ceil_char_boundary(l.len().saturating_sub(INK_ENDS))..];
            multiedit::line_px(t, m, edit, i)
                + t.ink_before(head, bold, px)
                + t.ink_after(tail, bold, px)
        });
        ink.max().unwrap_or(0)
    }

    /// A `w`x`h` box's text in `primary`, an emoji in its own colours. An underline runs one px
    /// under the baseline, as wide as the row's text; text being composed has its own.
    pub fn drawn(&self, w: i32, h: i32, primary: u32) -> Bitmap {
        let blank = || Canvas::new(w.max(1) as u32, h.max(1) as u32);
        let (mut c, mut colour) = (blank(), None);
        let lh = self.line_h();
        let (px, bold) = (self.font.px, self.font.bold);
        let (edit, m) = (self.shown(), self.metrics());
        let lines = edit.lines();
        let ink = Color::rgb(255, 255, 255);
        let thick = (px / UNDERLINE_PER_PX).max(1) as i32;
        self.with_renderer(|r| {
            let lay = Self::laid(r, &m, edit, w);
            let shown = ((h.max(1) + lh - 1) / lh) as usize;
            for i in 0..shown.min(lay.total) {
                let multiedit::Row { line, start, end, .. } = edit.row(r, &m, lay.wrap, i);
                let rect = Rect::new(0, i as i32 * lh, w, lh);
                let text = &lines[line][start..end];
                let r = multiedit::line_text(r, &lines[line]);
                r.without_colour().draw(&mut c, rect, text, bold, ink, Align::Left, px);
                if r.has_colour(text, bold, px) {
                    let c = colour.get_or_insert_with(blank);
                    r.colour_only().draw(c, rect, text, bold, ink, Align::Left, px);
                }
                if self.font.underline
                    && let Some(base) = r.baseline(rect, bold, px)
                {
                    let x = r.hook_room(text, bold, px, w);
                    let under = Rect::new(x, base + 1, r.measure(text, bold, px), thick);
                    c.fill_rect(under, ink);
                }
                if let Some(composed) = &self.composed
                    && let Some(base) = r.baseline(rect, bold, px)
                {
                    let col = |p: Pos| match p.line.cmp(&line) {
                        Ordering::Less => 0,
                        Ordering::Equal => p.col.clamp(start, end) - start,
                        Ordering::Greater => end - start,
                    };
                    let hook = r.hook_room(text, bold, px, w);
                    let pen = |p: Pos| hook + r.pen_at(text, col(p), bold, px);
                    let (from, to) = composed.run;
                    c.fill_rect(Preedit::underline(pen(from), pen(to), base, thick), ink);
                }
            }
        });
        let inked = |&p: &u32| normal(p & 0xFF00_0000 | primary & 0xFF_FFFF);
        let px = c.pixels.iter().map(inked).collect();
        let mut out = Bitmap { w: c.width as i32, h: c.height as i32, px };
        if let Some(colour) = colour {
            out.lay_over(0, 0, &Bitmap::from_canvas(&colour), |_, _| false);
        }
        out
    }

    /// One px wide and a line tall. At a soft break it starts the next row.
    pub fn caret(&self, w: i32) -> Rect {
        let edit = self.shown();
        let pos = edit.caret();
        let lh = self.line_h();
        let (px, bold) = (self.font.px, self.font.bold);
        let (lines, m) = (edit.lines(), self.metrics());
        self.with_renderer(|r| {
            let wrap = Self::laid(r, &m, edit, w).wrap;
            let row = edit.row_of(r, &m, wrap, pos);
            let multiedit::Row { line, start, end, .. } = edit.row(r, &m, wrap, row);
            let col = pos.col.clamp(start, lines[line].len());
            let rt = multiedit::line_text(r, &lines[line]);
            let hook = rt.hook_room(&lines[line][start..end], bold, px, w);
            let x = hook + rt.pen_at(&lines[line][start..end.max(col)], col - start, bold, px);
            Rect::new(x, row as i32 * lh, 1, lh)
        })
    }

    /// The place in the text by `(x, y)` in a box `w` px wide.
    pub fn pos_at(&self, x: i32, y: i32, w: i32) -> Pos {
        let (edit, m) = (&self.edit, self.metrics());
        let (px, bold) = (self.font.px, self.font.bold);
        self.with_renderer(|r| {
            let lay = Self::laid(r, &m, edit, w);
            let row = edit.row(r, &m, lay.wrap, (y / m.line_h).max(0) as usize);
            let line = &edit.lines()[row.line];
            let hook =
                multiedit::line_text(r, line).hook_room(&line[row.start..row.end], bold, px, w);
            // The kit's text starts a px into its box.
            multiedit::pos_at(r, &m, edit, &lay, View::default(), x - hook + 1, y + 1)
        })
    }

    /// What is picked of each row in a box `w` px wide.
    pub fn picked(&self, w: i32) -> Vec<Rect> {
        let (edit, m) = (self.shown(), self.metrics());
        let (px, bold) = (self.font.px, self.font.bold);
        let (from, to) = edit.selection();
        self.with_renderer(|r| {
            let wrap = Self::laid(r, &m, edit, w).wrap;
            let rows = edit.row_of(r, &m, wrap, from)..=edit.row_of(r, &m, wrap, to);
            let boxes = rows.flat_map(|i| {
                let row = edit.row(r, &m, wrap, i);
                let line = &edit.lines()[row.line];
                let text = &line[row.start..row.end];
                let r = multiedit::line_text(r, line);
                let hook = r.hook_room(text, bold, px, w);
                let picked = multiedit::selected_in(&row, row.start, text.len(), (from, to));
                let boxes = picked.map(|(cols, breaks)| {
                    multiedit::selected_boxes(r, text, cols, breaks, bold, px)
                });
                boxes.into_iter().flatten().map(move |(_, from, to)| {
                    Rect::new(hook + from, i as i32 * m.line_h, to - from, m.line_h)
                })
            });
            boxes.collect()
        })
    }

    pub fn is_empty(&self) -> bool {
        self.edit.lines().iter().all(String::is_empty)
    }
}

pub fn key_of(k: &repriseapp::KeyInput) -> Option<MultiKey> {
    use reprisekit::textedit::keysym;
    let shift = k.mods.shift;
    match k.sym {
        keysym::UP | keysym::KP_UP => Some(MultiKey::Up { select: shift }),
        keysym::DOWN | keysym::KP_DOWN => Some(MultiKey::Down { select: shift }),
        keysym::RETURN | keysym::KP_ENTER => Some(MultiKey::Enter),
        _ => k.edit.clone().map(MultiKey::Edit),
    }
}
