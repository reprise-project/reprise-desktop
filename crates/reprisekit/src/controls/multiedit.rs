use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{
    self, Axis, BarHit, ScrollHit, ScrollParts, axis_lit, scrollbar_parts,
};
use crate::controls::scrollbar::{Press, ThumbDrag};
use crate::look::Paint;
use crate::look::widgets::{draw_edit_frame, draw_hscrollbar, draw_scroll_corner, draw_scrollbar};
use crate::pointer::{Pointer, Shape};
use crate::raster::{Canvas, Rect};
use crate::text::{CaretBar, FaceStamp, TextRenderer, highlight_by};
use crate::textedit::{
    Caret, Doc, Edit, EditKey, Op, Preedit, Spot, Surrounding, TextSpot, Undo, index_at_weight,
    words,
};
use accesskit::{NodeId, Role};
use std::cell::{Cell, Ref, RefCell};
use std::rc::Rc;
pub use wrap::{Row, breaks, take_wrapped};

mod shown;
mod wrap;
pub use shown::{Shown, shown};

/// A place in the text: line index and byte offset on that line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Spot for Pos {
    fn after(self, s: &str) -> Pos {
        match s.rfind('\n') {
            None => Pos {
                line: self.line,
                col: self.col + s.len(),
            },
            Some(i) => Pos {
                line: self.line + s.bytes().filter(|&b| b == b'\n').count(),
                col: s.len() - i - 1,
            },
        }
    }
}

/// How a search runs: a Match case check and an Up/Down group. Nothing wraps around.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindOpts {
    pub match_case: bool,
    pub down: bool,
}

/// Byte length of `needle` if it matches at byte `i` of `hay`; compared per char because case
/// folding can change byte lengths. A match that starts or ends inside a grapheme cluster is no
/// match, so a plain thumb is not found in a skin-toned one.
fn match_at(hay: &str, i: usize, needle: &str, match_case: bool) -> Option<usize> {
    let mut h = hay[i..].chars();
    let mut used = 0;
    for nc in needle.chars() {
        let hc = h.next()?;
        let same = if match_case {
            hc == nc
        } else {
            hc.to_lowercase().eq(nc.to_lowercase())
        };
        if !same {
            return None;
        }
        used += hc.len_utf8();
    }
    (words::is_cluster_boundary(hay, i) && words::is_cluster_boundary(hay, i + used))
        .then_some(used)
}

/// The first match at or after `from` when `o.down`, else the last one before it. `None` is a miss.
pub fn find(lines: &[String], query: &str, from: Pos, o: &FindOpts) -> Option<(Pos, Pos)> {
    if query.is_empty() || lines.is_empty() {
        return None;
    }
    let start_line = from.line.min(lines.len() - 1);
    if o.down {
        for (line, s) in lines.iter().enumerate().skip(start_line) {
            let lo = if line == from.line {
                from.col.min(s.len())
            } else {
                0
            };
            for col in lo..=s.len() {
                if !s.is_char_boundary(col) {
                    continue;
                }
                if let Some(len) = match_at(s, col, query, o.match_case) {
                    return Some((
                        Pos { line, col },
                        Pos {
                            line,
                            col: col + len,
                        },
                    ));
                }
            }
        }
    } else {
        for (line, s) in lines[..=start_line].iter().enumerate().rev() {
            let hi = if line == from.line {
                from.col.min(s.len())
            } else {
                s.len() + 1
            };
            let mut best = None;
            for col in 0..hi.min(s.len() + 1) {
                if !s.is_char_boundary(col) {
                    continue;
                }
                if let Some(len) = match_at(s, col, query, o.match_case) {
                    best = Some((
                        Pos { line, col },
                        Pos {
                            line,
                            col: col + len,
                        },
                    ));
                }
            }
            if best.is_some() {
                return best;
            }
        }
    }
    None
}

/// Replace every match in the whole document and report how many; `o.down` is ignored.
/// Each line is scanned once, left to right, so a replacement containing the query terminates.
pub fn replace_all(lines: &mut [String], query: &str, with: &str, o: &FindOpts) -> usize {
    let mut n = 0;
    for line in lines.iter_mut() {
        if let Some((out, k)) = replace_in(line, query, with, o) {
            *line = out;
            n += k;
        }
    }
    n
}

/// `line` with every match replaced and the match count; `None` when nothing matches.
fn replace_in(line: &str, query: &str, with: &str, o: &FindOpts) -> Option<(String, usize)> {
    if query.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(line.len());
    let (mut i, mut n) = (0, 0);
    while i < line.len() {
        if let Some(used) = match_at(line, i, query, o.match_case) {
            out.push_str(with);
            i += used;
            n += 1;
        } else {
            let ch = line[i..]
                .chars()
                .next()
                .expect("i is a char boundary in the line");
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    (n > 0).then_some((out, n))
}

/// The 1-based character column of byte offset `col`, for the status bar.
/// A tab counts as one character: `ab` + Tab + `c` is Col 5.
pub fn char_col(line: &str, col: usize) -> usize {
    let mut end = col.min(line.len());
    while end > 0 && !line.is_char_boundary(end) {
        end -= 1;
    }
    line[..end].chars().count() + 1
}

/// A key the multi-line edit takes: the single-line keys, plus the vertical moves and the line
/// break.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MultiKey {
    Edit(EditKey),
    Up { select: bool },
    Down { select: bool },
    PageUp { select: bool, rows: usize },
    PageDown { select: bool, rows: usize },
    DocHome { select: bool },
    DocEnd { select: bool },
    Enter,
    Tab,
}

pub use crate::textedit::Took;

/// The text with its caret and anchor; `caret == anchor` means nothing is selected. A `read_only`
/// edit refuses every key, paste and drop that would change its text; the caret, the selection
/// and Copy work as ever. Invariant: `lines` holds at least one line, and both positions sit on a char boundary of one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiEdit {
    lines: Vec<String>,
    caret: Pos,
    anchor: Pos,
    /// The x the caret aims for on vertical moves (px).
    pub goal_x: Option<i32>,
    undo: Undo<Pos>,
    /// Bumped by every change to `lines`, so `key` reports a change without comparing documents.
    edits: u64,
    /// Per-line widths and looks; an edit forgets only the lines it touched. Boxed, like `wraps`.
    widths: RefCell<Box<Widths>>,
    /// Boxed, so an enum holding a `MultiEdit` stays small.
    wraps: RefCell<Box<wrap::Wraps>>,
    read_only: bool,
    /// The line breaks only lay the text out in rows: Copy leaves them out ([`MultiEdit::copy_text`]).
    soft_breaks: bool,
    /// A pick by the pointer or Shift waits to be offered ([`MultiEdit::settle_pick`]).
    picked: bool,
    composed: RefCell<Option<Box<Composed>>>,
}

/// The caret's line with the text being composed in it, shown in place of that line: the rest of a
/// long text is never copied.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Composed {
    /// The [`MultiEdit::edits`], the caret and the text being composed it was made of.
    of: (u64, Pos, Preedit),
    /// That line alone; its positions count lines from it.
    edit: MultiEdit,
    run: (Pos, Pos),
    bar_on: bool,
    seen: Cell<Option<Seen>>,
}

/// The last frame drawn with text being composed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    /// The host's, for the text without it.
    lay: Layout,
    view: View,
    shown: View,
    s: i32,
}

impl Composed {
    /// The frame's layout and view for the host's `lay` and `view`: scrolled to the caret when none
    /// was `seen`, and since then only as far as the host's view moved.
    fn placed(
        &self,
        text: &TextRenderer,
        m: &Metrics,
        own: &MultiEdit,
        (lay, view): (&Layout, View),
        s: i32,
        seen: Option<Seen>,
    ) -> (Layout, View) {
        let body = Body {
            own,
            composed: Some(self),
        };
        let laid = lay_out(text, m, body, lay.frame, s);
        let mut to = view;
        let Some(seen) = seen else {
            to.follow_caret(text, m, body, &laid, s);
            return (laid, to);
        };
        let ends = |(rows, total): (usize, usize)| total.saturating_sub(rows) as i32;
        to.top = moved(
            seen.shown.top as i32,
            (seen.view.top as i32, view.top as i32),
            ends(vextent(text, m, own.into(), lay)),
            ends(vextent(text, m, body, &laid)),
        ) as usize;
        let px = |left: i32| left * s / seen.s;
        to.left = moved(
            px(seen.shown.left),
            (px(seen.view.left), view.left),
            ends(hextent(text, m, own.into(), lay, s)),
            ends(hextent(text, m, body, &laid, s)),
        );
        (laid, to)
    }

    /// `p` in the text without the composed part, which stands at the caret.
    fn own_pos(&self, p: Pos) -> Pos {
        let (from, to) = self.run;
        let caret = self.of.1;
        let col = match p {
            _ if p <= from => p.col,
            _ if p < to => caret.col,
            _ => p.col - to.col + caret.col,
        };
        Pos { col, ..caret }
    }

    /// Column `col` of the caret's line, in the line with the composed part.
    fn shown_pos(&self, col: usize) -> Pos {
        let (from, to) = self.run;
        match col <= from.col {
            true => Pos { line: 0, col },
            false => Pos {
                line: to.line,
                col: col - from.col + to.col,
            },
        }
    }
}

/// Where a view at `shown` goes, of at most `end`, when the host's goes from `was` to `now`, of at
/// most `max`: as far, and to an end with it.
fn moved(shown: i32, (was, now): (i32, i32), max: i32, end: i32) -> i32 {
    match now {
        _ if now == was => shown,
        _ if now <= 0 => 0,
        _ if now >= max => end,
        _ => (shown + now - was).clamp(0, end),
    }
}

/// The rows a frame shows: `own`'s, those of the caret's line as `composed` has it.
#[derive(Clone, Copy)]
struct Body<'a> {
    own: &'a MultiEdit,
    composed: Option<&'a Composed>,
}

impl<'a> From<&'a MultiEdit> for Body<'a> {
    fn from(own: &'a MultiEdit) -> Self {
        Body {
            own,
            composed: None,
        }
    }
}

impl<'a> Body<'a> {
    /// The first row of the line `composed` replaces, the rows it takes in `own` and those shown.
    fn replaced(
        &self,
        text: &TextRenderer,
        m: &Metrics,
        wrap: Option<i32>,
    ) -> (usize, usize, usize) {
        let Some(c) = self.composed else {
            return (0, 0, 0);
        };
        let line = c.of.1.line;
        let row = |col| self.own.row_of(text, m, wrap, Pos { line, col });
        let first = row(0);
        let own = row(self.own.lines[line].len()) + 1 - first;
        (first, own, c.edit.row_count(text, m, wrap))
    }

    fn total(&self, text: &TextRenderer, m: &Metrics, wrap: Option<i32>) -> usize {
        let (_, own, shown) = self.replaced(text, m, wrap);
        self.own.row_count(text, m, wrap) - own + shown
    }

    fn widest(&self, text: &TextRenderer, m: &Metrics) -> i32 {
        let composed = self.composed.map_or(0, |c| widest_px(text, m, &c.edit));
        widest_px(text, m, self.own).max(composed)
    }

    /// Whose row `i` is, `own`'s with None, and which of its rows; the last row past the end.
    fn row(
        &self,
        text: &TextRenderer,
        m: &Metrics,
        wrap: Option<i32>,
        i: usize,
    ) -> (Option<&'a Composed>, usize) {
        let i = i.min(self.total(text, m, wrap) - 1);
        let (first, own, shown) = self.replaced(text, m, wrap);
        match i {
            _ if i < first => (None, i),
            _ if i < first + shown => (self.composed, i - first),
            _ => (None, i - shown + own),
        }
    }

    /// The row `p` of `own` shows on, and its place in the edit whose row that is.
    fn at(&self, text: &TextRenderer, m: &Metrics, wrap: Option<i32>, p: Pos) -> (usize, Pos) {
        let (first, own, shown) = self.replaced(text, m, wrap);
        let row = self.own.row_of(text, m, wrap, p);
        match self.composed {
            Some(c) if p.line == c.of.1.line => {
                let p = c.shown_pos(p.col);
                (first + c.edit.row_of(text, m, wrap, p), p)
            }
            Some(c) if p.line > c.of.1.line => (row - own + shown, p),
            _ => (row, p),
        }
    }

    /// The row the caret shows on, and the edit it is the caret of.
    fn caret(&self, text: &TextRenderer, m: &Metrics, wrap: Option<i32>) -> (usize, &'a MultiEdit) {
        let edit = self.composed.map_or(self.own, |c| &c.edit);
        let (first, ..) = self.replaced(text, m, wrap);
        (first + edit.row_of(text, m, wrap, edit.caret), edit)
    }
}

/// The widths of the last two fonts asked for (a form draws at device px and is read at 1x),
/// and each line's look, which no font changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Widths {
    slots: [WidthSlot; 2],
    recent: usize,
    looks: Vec<Option<Look>>,
}

/// Each line's width measured by one face at one font px, weight and tab stop.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct WidthSlot {
    key: Option<(FaceStamp, u32, bool, usize)>,
    px: Vec<Option<i32>>,
    widest: Option<i32>,
    /// Per long line, its [`Steps`].
    steps: Vec<Option<Steps>>,
}

impl Widths {
    /// The slot measured by `text` with `m` for `n` lines, else the older slot emptied for it.
    fn fit(&mut self, text: &TextRenderer, m: &Metrics, n: usize) -> &mut WidthSlot {
        let key = Some((text.face_stamp(), m.font_px, m.bold, m.tab_cols));
        let found = self.slots.iter().position(|s| s.key == key);
        let i = found.unwrap_or(1 - self.recent);
        let slot = &mut self.slots[i];
        if found.is_none() || slot.px.len() != n {
            *slot = WidthSlot {
                key,
                px: vec![None; n],
                widest: None,
                steps: vec![None; n],
            };
        }
        self.recent = i;
        slot
    }
}

/// What a line decides for each of its rows: the paragraph direction when it holds right-to-left
/// text, and the language its CJK chars draw in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Look {
    rtl: Option<bool>,
    lang: Option<crate::text::Lang>,
}

impl Look {
    fn of(line: &str) -> Look {
        #[cfg(test)]
        crate::text::scanned(line.len());
        Look {
            rtl: crate::text::has_rtl(line).then(|| crate::text::rtl_paragraph(line)),
            lang: crate::text::Lang::guess(line),
        }
    }

    fn apply(self, text: &TextRenderer) -> &TextRenderer {
        let text = match self.rtl {
            Some(rtl) => text.paragraph(rtl),
            None => text,
        };
        text.pinned(text.lang_for("").or(self.lang))
    }
}

/// Whether taking `s` out of a left-to-right line or putting it in leaves the line's [`Look`].
fn plain(s: &str) -> bool {
    !crate::text::has_rtl(s) && crate::text::Lang::guess(s).is_none()
}

impl Doc<Pos> for MultiEdit {
    fn put(&mut self, at: Pos, s: &str) {
        self.put_at(at, s);
    }

    fn cut(&mut self, at: Pos, s: &str) {
        self.cut_range(at, at.after(s));
    }
}

impl Default for MultiEdit {
    fn default() -> Self {
        MultiEdit::new("")
    }
}

impl MultiEdit {
    /// `text` split on line breaks (`\r\n` and `\n`), the caret at the start.
    pub fn new(text: &str) -> MultiEdit {
        let lines: Vec<String> = text
            .replace("\r\n", "\n")
            .split('\n')
            .map(str::to_string)
            .collect();
        MultiEdit {
            lines,
            caret: Pos::default(),
            anchor: Pos::default(),
            goal_x: None,
            undo: Undo::default(),
            edits: 0,
            widths: RefCell::default(),
            wraps: RefCell::default(),
            read_only: false,
            soft_breaks: false,
            picked: false,
            composed: RefCell::default(),
        }
    }

    pub fn set_read_only(&mut self, on: bool) {
        self.read_only = on;
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Mark the line breaks as layout only, for text broken into rows to fit its box.
    pub fn set_soft_breaks(&mut self, on: bool) {
        self.soft_breaks = on;
    }

    pub fn has_soft_breaks(&self) -> bool {
        self.soft_breaks
    }

    /// The selection as Copy hands it out: without the line breaks when they are soft.
    pub fn copy_text(&self) -> String {
        let text = self.selected_text();
        match self.soft_breaks {
            true => text.replace('\n', ""),
            false => text,
        }
    }

    /// Replace every match ([`replace_all`]) as one undo step, returning the count; a read-only
    /// edit replaces none.
    pub fn replace_all(&mut self, query: &str, with: &str, o: &FindOpts) -> usize {
        if self.read_only {
            return 0;
        }
        let any = FindOpts { down: true, ..*o };
        if find(&self.lines, query, Pos::default(), &any).is_none() {
            return 0;
        }
        self.checkpoint(Edit::None);
        let mut n = 0;
        for line in 0..self.lines.len() {
            let Some((new, k)) = replace_in(&self.lines[line], query, with, o) else {
                continue;
            };
            n += k;
            let at = Pos { line, col: 0 };
            let old = std::mem::replace(&mut self.lines[line], new);
            self.undo.record(Op::Delete { at, text: old });
            self.undo.record(Op::Insert {
                at,
                text: self.lines[line].clone(),
            });
        }
        self.replaced_lines();
        self.caret = self.clamp(self.caret);
        self.anchor = self.caret;
        self.goal_x = None;
        n
    }

    /// The lines, without their breaks; never empty.
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// How many changes were made to the text since [`MultiEdit::new`], undos and redos included.
    pub fn edits(&self) -> u64 {
        self.edits
    }

    /// Where the caret is; the selection runs from here to the anchor.
    pub fn caret(&self) -> Pos {
        self.caret
    }

    /// What an input method gets of this edit filling `field`, its caret drawn at `caret`: the
    /// caret's line, the anchor on it only when the selection starts and ends there.
    pub fn spot(&self, field: Rect, caret: Rect) -> TextSpot {
        let line = &self.lines[self.caret.line];
        let anchor = if self.anchor.line == self.caret.line {
            self.anchor.col
        } else {
            self.caret.col
        };
        TextSpot {
            field,
            home: field,
            caret,
            surrounding: Some(Surrounding::around(line, self.caret.col, anchor)),
            secret: false,
            multiline: true,
            can_undo: self.can_undo(),
            can_redo: self.can_redo(),
            selected: self.has_selection(),
            read_only: self.read_only,
            digits: false,
        }
    }

    /// This edit with `p` put in at its caret, for a host that wraps the text being composed with
    /// the rest: the edit to draw (nothing selected), where the preedit starts and ends, and
    /// whether the caret bar shows.
    pub fn compose(&self, p: &Preedit) -> (MultiEdit, (Pos, Pos), bool) {
        let mut e = MultiEdit {
            lines: self.lines.clone(),
            widths: self.widths.clone(),
            wraps: self.wraps.clone(),
            ..MultiEdit::default()
        };
        let from = self.caret;
        let to = e.put_at(from, &p.text);
        e.caret = p.cursor.map_or(to, |at| from.after(&p.text[..at]));
        e.anchor = e.caret;
        (e, (from, to), p.cursor.is_some())
    }

    /// What a frame shows of `p`; None, and the one kept is gone, while nothing is composed.
    fn composed(&self, p: Option<&Preedit>) -> Option<Ref<'_, Composed>> {
        let of = p.map(|p| (self.edits, self.caret, p.clone()));
        let mut kept = self.composed.borrow_mut();
        if kept.as_ref().map(|c| &c.of) != of.as_ref() {
            *kept = of.map(|of| {
                let (edit, run, bar_on) = self.caret_line().compose(&of.2);
                Box::new(Composed {
                    of,
                    edit,
                    run,
                    bar_on,
                    seen: Cell::new(None),
                })
            });
        }
        drop(kept);
        self.composing()
    }

    /// What the last frame shows composed, until an edit. The pointer selects nothing meanwhile: no
    /// selection is drawn then, and the composed text would replace it.
    fn composing(&self) -> Option<Ref<'_, Composed>> {
        Ref::filter_map(self.composed.borrow(), Option::as_deref)
            .ok()
            .filter(|c| c.of.0 == self.edits)
    }

    /// The caret's line alone, with what is known of its widths.
    fn caret_line(&self) -> MultiEdit {
        fn at<T: Clone>(all: &[Option<T>], li: usize) -> Vec<Option<T>> {
            vec![all.get(li).cloned().flatten()]
        }
        let Pos { line: li, col } = self.caret;
        let w = self.widths.borrow();
        let slot = |s: &WidthSlot| WidthSlot {
            key: s.key.clone(),
            px: at(&s.px, li),
            widest: None,
            steps: at(&s.steps, li),
        };
        let widths = Widths {
            slots: [slot(&w.slots[0]), slot(&w.slots[1])],
            recent: w.recent,
            looks: at(&w.looks, li),
        };
        MultiEdit {
            lines: vec![self.lines[li].clone()],
            caret: Pos { line: 0, col },
            widths: RefCell::new(Box::new(widths)),
            ..MultiEdit::default()
        }
    }

    /// The whole text, lines joined by `\n`.
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    pub fn can_undo(&self) -> bool {
        self.undo.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.undo.can_redo()
    }

    /// The text now is the saved one: undoing or redoing back to it leaves it unmodified.
    pub fn mark_saved(&mut self) {
        self.undo.mark_saved();
    }

    /// The text is unsaved until the next [`Self::mark_saved`], whatever is undone.
    pub fn mark_unsaved(&mut self) {
        self.undo.mark_unsaved();
    }

    /// Whether the text differs from the one last marked saved, or from the text it was made
    /// with when none was.
    pub fn modified(&self) -> bool {
        self.undo.modified()
    }

    /// The selected range, ordered.
    pub fn selection(&self) -> (Pos, Pos) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn selected_text(&self) -> String {
        let (a, b) = self.selection();
        if a == b {
            return String::new();
        }
        if a.line == b.line {
            return self.lines[a.line][a.col..b.col].to_string();
        }
        let mut out = self.lines[a.line][a.col..].to_string();
        for l in &self.lines[a.line + 1..b.line] {
            out.push('\n');
            out.push_str(l);
        }
        out.push('\n');
        out.push_str(&self.lines[b.line][..b.col]);
        out
    }

    pub fn select_all(&mut self) {
        self.anchor = Pos::default();
        self.caret = self.end();
        self.picked = false;
        self.goal_x = None;
    }

    fn end(&self) -> Pos {
        let line = self.lines.len() - 1;
        Pos {
            line,
            col: self.lines[line].len(),
        }
    }

    /// Every line may have changed: a change to report, and no width to trust.
    fn replaced_lines(&mut self) {
        self.edits += 1;
        **self.widths.get_mut() = Widths::default();
        self.wraps.get_mut().clear();
    }

    fn forget_widths(&mut self, at: usize, old: usize, new: usize) {
        let w = self.widths.get_mut();
        for s in &mut w.slots {
            if at + old <= s.px.len() {
                s.px.splice(at..at + old, std::iter::repeat_n(None, new));
                s.steps.splice(at..at + old, std::iter::repeat_n(None, new));
            }
            s.widest = None;
        }
        if at + old <= w.looks.len() {
            w.looks.splice(at..at + old, std::iter::repeat_n(None, new));
        }
        self.wraps.get_mut().forget(at, old, new);
    }

    /// Bytes `col..col + old` of line `li` were replaced by `new` bytes. The line keeps its look
    /// and its steps, patched at the next layout, when the bytes taken out and put in are `plain`.
    fn edited_line(&mut self, li: usize, col: usize, old: usize, new: usize, plain: bool) {
        let w = self.widths.get_mut();
        for s in &mut w.slots {
            if let Some(px) = s.px.get_mut(li) {
                *px = None;
            }
            if let Some(steps) = s.steps.get_mut(li) {
                *steps = steps
                    .take()
                    .filter(|_| plain)
                    .map(|s| s.edited(col, old, new));
            }
            s.widest = None;
        }
        if let Some(look) = w.looks.get_mut(li) {
            *look = look.filter(|l| plain && l.rtl.is_none());
        }
        self.wraps.get_mut().forget(li, 1, 1);
    }

    fn look(&self, li: usize) -> Look {
        let mut w = self.widths.borrow_mut();
        if w.looks.len() != self.lines.len() {
            w.looks = vec![None; self.lines.len()];
        }
        *w.looks[li].get_or_insert_with(|| Look::of(&self.lines[li]))
    }

    /// [`line_text`] of line `li`, its scan kept until the line changes.
    fn line_text<'t>(&self, text: &'t TextRenderer, li: usize) -> &'t TextRenderer {
        self.look(li).apply(text)
    }

    /// Line `li`'s width in px at `m.font_px`.
    fn line_px(&self, text: &TextRenderer, m: &Metrics, li: usize) -> i32 {
        {
            let mut w = self.widths.borrow_mut();
            if let Some(px) = w.fit(text, m, self.lines.len()).px[li] {
                return px;
            }
        }
        let px = match self.line_steps(text, m, li) {
            Some(b) => b[b.len() - 1].1,
            None => text.measure(&expand(&self.lines[li], m.tab_cols), m.bold, m.font_px),
        };
        self.widths.borrow_mut().fit(text, m, self.lines.len()).px[li] = Some(px);
        px
    }

    /// The [`bounds`] of line `li` when it is longer than [`CUT_MIN`] bytes and in its own order:
    /// such a line draws and reads only its steps in view.
    fn line_steps(&self, text: &TextRenderer, m: &Metrics, li: usize) -> Option<Bounds> {
        let line = &self.lines[li];
        if line.len() <= CUT_MIN || self.look(li).rtl.is_some() {
            return None;
        }
        let rt = self.line_text(text, li);
        if rt.bidi("") {
            return None;
        }
        let mut w = self.widths.borrow_mut();
        let slot = w.fit(text, m, self.lines.len());
        let steps = slot.steps[li].get_or_insert_with(|| Steps {
            bounds: bounds(rt, m, line).into(),
            dirty: None,
        });
        Some(steps.laid_out(rt, m, line))
    }

    /// [`Self::line_steps`] of `row`'s line when `row` is the whole line.
    fn row_steps(&self, text: &TextRenderer, m: &Metrics, row: &Row) -> Option<Bounds> {
        let whole = row.start == 0 && row.end == self.lines[row.line].len();
        whole.then(|| self.line_steps(text, m, row.line)).flatten()
    }

    /// The steps of a long `row` that `view` shows; `None` when all of the row draws.
    fn part_in_view(
        &self,
        text: &TextRenderer,
        m: &Metrics,
        row: &Row,
        view: View,
        lay: &Layout,
        s: i32,
    ) -> Option<Part> {
        let bounds = self.row_steps(text, m, row)?;
        let margin = 4 * m.line_h * s;
        let to = view.left + text_clip(lay.inner, s).width + margin;
        Some(part_in(&bounds, view.left - margin, to))
    }

    fn checkpoint(&mut self, kind: Edit) {
        self.undo.checkpoint(kind, self.caret, self.anchor);
    }

    /// Remove `a..b` without logging it.
    fn cut_range(&mut self, a: Pos, b: Pos) {
        self.edits += 1;
        if a.line == b.line {
            let plain = plain(&self.lines[a.line][a.col..b.col]);
            self.lines[a.line].replace_range(a.col..b.col, "");
            self.edited_line(a.line, a.col, b.col - a.col, 0, plain);
            return;
        }
        let tail = self.lines[b.line][b.col..].to_string();
        self.lines[a.line].truncate(a.col);
        self.lines[a.line].push_str(&tail);
        self.lines.drain(a.line + 1..=b.line);
        self.forget_widths(a.line, b.line - a.line + 1, 1);
    }

    /// Put `s` (`\n` line breaks) in at `p` without logging it, returning where it ends.
    fn put_at(&mut self, p: Pos, s: &str) -> Pos {
        self.edits += 1;
        let Pos { line, col } = p;
        if !s.contains('\n') {
            self.lines[line].insert_str(col, s);
            self.edited_line(line, col, 0, s.len(), plain(s));
            return Pos {
                line,
                col: col + s.len(),
            };
        }
        let tail = self.lines[line].split_off(col);
        let mut parts: Vec<String> = s.split('\n').map(str::to_string).collect();
        let last = parts.len() - 1;
        let end = parts[last].len();
        parts[last].push_str(&tail);
        self.lines[line].push_str(&parts[0]);
        // In one go: an insert per line moves every line below it once per line.
        self.lines.splice(line + 1..line + 1, parts.drain(1..));
        self.forget_widths(line, 1, last + 1);
        Pos {
            line: line + last,
            col: end,
        }
    }

    fn delete_selection(&mut self) {
        let (a, b) = self.selection();
        if a == b {
            return;
        }
        let text = self.selected_text();
        self.undo.record(Op::Delete { at: a, text });
        self.cut_range(a, b);
        self.caret = a;
        self.anchor = a;
    }

    fn insert(&mut self, s: &str) {
        self.delete_selection();
        if s.is_empty() {
            return;
        }
        let normalised = s.replace("\r\n", "\n");
        let at = self.caret;
        let end = self.put_at(at, &normalised);
        self.undo.record(Op::Insert {
            at,
            text: normalised,
        });
        self.caret = end;
        self.anchor = end;
    }

    /// Ctrl+Z or Ctrl+Y: replay the undo log on the lines.
    fn step_undo(&mut self, redo: bool) {
        self.picked = false;
        let mut undo = std::mem::take(&mut self.undo);
        let to = if redo {
            undo.redo(self).map(|c| (c, c))
        } else {
            undo.undo(self)
        };
        self.undo = undo;
        if let Some((caret, anchor)) = to {
            self.caret = self.clamp(caret);
            self.anchor = self.clamp(anchor);
        }
    }

    /// One scalar back, a line break counting as one.
    fn prev(&self, p: Pos) -> Pos {
        self.back(p, words::prev_char)
    }

    fn next(&self, p: Pos) -> Pos {
        self.on(p, words::next_char)
    }

    /// One grapheme cluster back, a line break counting as one.
    fn prev_cluster(&self, p: Pos) -> Pos {
        self.back(p, words::prev_cluster)
    }

    fn next_cluster(&self, p: Pos) -> Pos {
        self.on(p, words::next_cluster)
    }

    fn back(&self, p: Pos, step: fn(&str, usize) -> usize) -> Pos {
        if p.col > 0 {
            let col = step(&self.lines[p.line], p.col);
            Pos { line: p.line, col }
        } else if p.line > 0 {
            Pos {
                line: p.line - 1,
                col: self.lines[p.line - 1].len(),
            }
        } else {
            p
        }
    }

    fn on(&self, p: Pos, step: fn(&str, usize) -> usize) -> Pos {
        let line = &self.lines[p.line];
        if p.col < line.len() {
            let col = step(line, p.col);
            Pos { line: p.line, col }
        } else if p.line + 1 < self.lines.len() {
            Pos {
                line: p.line + 1,
                col: 0,
            }
        } else {
            p
        }
    }

    fn word_left(&self, p: Pos) -> Pos {
        if p.col == 0 {
            return self.prev(p);
        }
        Pos {
            line: p.line,
            col: words::word_left(&self.lines[p.line], p.col),
        }
    }

    fn word_right(&self, p: Pos) -> Pos {
        let line = &self.lines[p.line];
        if p.col >= line.len() {
            return self.next(p);
        }
        Pos {
            line: p.line,
            col: words::word_right(line, p.col),
        }
    }

    fn move_to(&mut self, to: Pos, select: bool) {
        self.caret = to;
        self.picked = select;
        if !select {
            self.anchor = to;
        }
    }

    /// Put the caret at `p` (a click), extending from the anchor when `extend`.
    pub fn place(&mut self, p: Pos, extend: bool) -> bool {
        let before = (self.caret, self.anchor);
        let p = self.clamp(p);
        let extend = extend && self.composing().is_none();
        self.move_to(p, extend);
        self.goal_x = None;
        self.undo.last = Edit::None;
        (self.caret, self.anchor) != before
    }

    fn clamp(&self, p: Pos) -> Pos {
        let line = p.line.min(self.lines.len() - 1);
        let text = &self.lines[line];
        let col = words::cluster_floor(text, p.col);
        Pos { line, col }
    }

    /// Select the word at `p` (a double click), with its trailing spaces.
    pub fn select_word_at(&mut self, p: Pos) {
        if self.composing().is_some() {
            return;
        }
        let p = self.clamp(p);
        let span = words::word_span_at(&self.lines[p.line], p.col);
        self.anchor = Pos {
            line: p.line,
            col: span.start,
        };
        self.caret = Pos {
            line: p.line,
            col: span.end,
        };
        self.undo.last = Edit::None;
        self.picked = true;
    }

    /// Select `from..to` for the program (a Find match, a Go To target): no pick, so nothing is
    /// offered as the primary selection.
    pub fn select(&mut self, from: Pos, to: Pos) {
        self.place(from, false);
        self.place(to, true);
        self.picked = false;
    }

    /// The text of a pick by the pointer or Shift, once it settles, as Copy hands it out: the
    /// host calls this on the button's release and on Shift's, and offers the text as the primary
    /// selection. A drag's steps and a held key's repeats offer it once. None with no selection.
    pub fn settle_pick(&mut self) -> Option<String> {
        let picked = std::mem::take(&mut self.picked);
        (picked && self.has_selection()).then(|| self.copy_text())
    }

    /// A middle press at `p`: the caret moves there for the primary selection's text, which the
    /// host pastes ([`MultiEdit::paste`]) when it lands. False on a read-only edit.
    pub fn press_middle(&mut self, p: Pos) -> bool {
        if self.read_only {
            return false;
        }
        self.place(p, false);
        true
    }

    /// Paste `text` over the selection (all its lines).
    pub fn paste(&mut self, text: &str) -> bool {
        let clean = printable(text);
        if clean.is_empty() || self.read_only {
            return false;
        }
        self.checkpoint(Edit::None);
        self.insert(&clean);
        self.goal_x = None;
        true
    }

    /// Insert dropped `text` at `p`, leaving the selection alone and selecting what landed.
    pub fn drop_text(&mut self, p: Pos, text: &str) -> bool {
        let clean = printable(text);
        if clean.is_empty() || self.read_only {
            return false;
        }
        self.checkpoint(Edit::None);
        let p = self.clamp(p);
        (self.caret, self.anchor) = (p, p);
        self.insert(&clean);
        self.anchor = p;
        self.goal_x = None;
        true
    }

    /// `p` moved `n` bytes, a line break counting as one byte; a count ending inside a char takes
    /// it whole.
    fn walk(&self, mut p: Pos, mut n: usize, fwd: bool) -> Pos {
        while n > 0 {
            let q = if fwd { self.next(p) } else { self.prev(p) };
            if q == p {
                break;
            }
            let bytes = if q.line == p.line {
                q.col.abs_diff(p.col)
            } else {
                1
            };
            n = n.saturating_sub(bytes);
            p = q;
        }
        p
    }

    fn delete_surrounding(&mut self, before: usize, after: usize) {
        let (a, b) = self.selection();
        let (from, to) = (self.walk(a, before, false), self.walk(b, after, true));
        if (from, to) == (a, b) {
            return;
        }
        let caret_first = self.caret == a;
        self.checkpoint(Edit::None);
        (self.anchor, self.caret) = (b, to);
        self.delete_selection();
        (self.anchor, self.caret) = (from, a);
        self.delete_selection();
        let end = if b.line == a.line {
            Pos {
                line: from.line,
                col: from.col + b.col - a.col,
            }
        } else {
            Pos {
                line: b.line - (a.line - from.line),
                col: b.col,
            }
        };
        (self.caret, self.anchor) = if caret_first {
            (from, end)
        } else {
            (end, from)
        };
    }

    /// Up or Down to row `to`, aiming for the goal x.
    fn vertical(&mut self, to: usize, select: bool, text: &TextRenderer, m: &Metrics) {
        let wrap = self.wrap_width(m);
        let goal = self
            .goal_x
            .unwrap_or_else(|| row_x(text, m, self, wrap, self.caret));
        let row = self.row(text, m, wrap, to);
        let col = row_col(text, m, self, row, goal);
        self.move_to(
            Pos {
                line: row.line,
                col,
            },
            select,
        );
        self.goal_x = Some(goal);
    }

    fn apply_edit(&mut self, k: EditKey) {
        if self.read_only && k.edits() {
            return;
        }
        match k {
            EditKey::Insert(s) => {
                let single = s.chars().count() == 1;
                if single && !self.has_selection() {
                    self.checkpoint(Edit::Typing);
                } else {
                    self.checkpoint(Edit::None);
                }
                self.insert(&s);
                if single {
                    self.undo.last = Edit::Typing;
                }
            }
            EditKey::Backspace { word } => {
                if self.has_selection() {
                    self.checkpoint(Edit::None);
                    self.delete_selection();
                } else if self.caret != Pos::default() {
                    self.checkpoint(Edit::Deleting);
                    let from = if word {
                        self.word_left(self.caret)
                    } else {
                        self.prev(self.caret)
                    };
                    self.anchor = from;
                    self.delete_selection();
                }
            }
            EditKey::Delete { word } => {
                if self.has_selection() {
                    self.checkpoint(Edit::None);
                    self.delete_selection();
                } else if self.caret != self.end() {
                    self.checkpoint(Edit::Deleting);
                    let to = if word {
                        self.word_right(self.caret)
                    } else {
                        self.next_cluster(self.caret)
                    };
                    self.anchor = to;
                    self.delete_selection();
                }
            }
            EditKey::Left { select, word } => {
                let to = if word {
                    self.word_left(self.caret)
                } else if self.has_selection() && !select {
                    self.selection().0
                } else {
                    self.prev_cluster(self.caret)
                };
                self.move_to(to, select);
            }
            EditKey::Right { select, word } => {
                let to = if word {
                    self.word_right(self.caret)
                } else if self.has_selection() && !select {
                    self.selection().1
                } else {
                    self.next_cluster(self.caret)
                };
                self.move_to(to, select);
            }
            EditKey::Home { select } => {
                let to = Pos {
                    line: self.caret.line,
                    col: 0,
                };
                self.move_to(to, select);
            }
            EditKey::End { select } => {
                let to = Pos {
                    line: self.caret.line,
                    col: self.lines[self.caret.line].len(),
                };
                self.move_to(to, select);
            }
            EditKey::SelectAll => self.select_all(),
            EditKey::Cut => {
                if self.has_selection() {
                    self.checkpoint(Edit::None);
                    self.delete_selection();
                }
            }
            EditKey::Copy | EditKey::Paste => {}
            EditKey::Undo => self.step_undo(false),
            EditKey::Redo => self.step_undo(true),
            EditKey::DeleteSurrounding { before, after } => {
                self.delete_surrounding(before, after);
            }
        }
    }

    /// [`MultiEdit::key`] for an editing key alone, for hosts without a text renderer (a form's
    /// memo).
    pub fn edit_key(&mut self, k: EditKey) -> Took {
        let before = (self.edits, self.caret, self.anchor, self.goal_x);
        self.apply_edit(k);
        self.goal_x = None;
        self.took(before)
    }

    pub fn step_lines(&mut self, down: bool, n: usize) -> bool {
        let line = if down {
            (self.caret.line + n).min(self.lines.len() - 1)
        } else {
            self.caret.line.saturating_sub(n)
        };
        let chars = self.lines[self.caret.line][..self.caret.col]
            .chars()
            .count();
        let target = &self.lines[line];
        let col = target
            .char_indices()
            .nth(chars)
            .map_or(target.len(), |(i, _)| i);
        let to = Pos { line, col };
        let changed = to != self.caret || self.has_selection();
        self.move_to(to, false);
        self.goal_x = None;
        changed
    }

    /// Take `key`; Up, Down, Home and End go by the rows of the last layout when wrapping.
    pub fn key(&mut self, key: MultiKey, text: &TextRenderer, m: &Metrics) -> Took {
        let before = (self.edits, self.caret, self.anchor, self.goal_x);
        let mut keep_goal = false;
        let wrap = self.wrap_width(m);
        let row = self.row_of(text, m, wrap, self.caret);
        match key {
            MultiKey::Edit(EditKey::Home { select }) => {
                let r = self.row(text, m, wrap, row);
                self.move_to(
                    Pos {
                        line: r.line,
                        col: r.start,
                    },
                    select,
                );
            }
            MultiKey::Edit(EditKey::End { select }) => {
                let r = self.row(text, m, wrap, row);
                let col = r.end_col(&self.lines[r.line]);
                self.move_to(Pos { line: r.line, col }, select);
            }
            MultiKey::Edit(k) => self.apply_edit(k),
            MultiKey::Up { select } => {
                keep_goal = true;
                self.vertical(row.saturating_sub(1), select, text, m);
            }
            MultiKey::Down { select } => {
                keep_goal = true;
                self.vertical(row + 1, select, text, m);
            }
            MultiKey::PageUp { select, rows } => {
                keep_goal = true;
                self.vertical(row.saturating_sub(rows.max(1)), select, text, m);
            }
            MultiKey::PageDown { select, rows } => {
                keep_goal = true;
                self.vertical(row + rows.max(1), select, text, m);
            }
            MultiKey::DocHome { select } => self.move_to(Pos::default(), select),
            MultiKey::DocEnd { select } => {
                let to = self.end();
                self.move_to(to, select);
            }
            MultiKey::Enter | MultiKey::Tab if self.read_only => {}
            MultiKey::Enter => {
                self.checkpoint(Edit::None);
                self.insert("\n");
            }
            MultiKey::Tab => {
                self.checkpoint(Edit::None);
                self.insert("\t");
            }
        }
        if !keep_goal {
            self.goal_x = None;
        }
        self.took(before)
    }

    /// The end of a key taken from `before` (edits, caret, anchor, goal); a key that left the
    /// text alone ends a typing run.
    fn took(&mut self, before: (u64, Pos, Pos, Option<i32>)) -> Took {
        if self.edits != before.0 {
            return Took::Edited;
        }
        self.undo.last = Edit::None;
        if (self.caret, self.anchor, self.goal_x) != (before.1, before.2, before.3) {
            Took::Moved
        } else {
            Took::Same
        }
    }
}

/// A zero line pitch or tab width is read as 1. `font_px` is device px at the layout's scale; only
/// the logical sizes (pitch, bars, padding) scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub font_px: u32,
    /// The text is measured, wrapped and drawn at the renderer's bold weight.
    pub bold: bool,
    pub line_h: i32,
    pub tab_cols: usize,
    /// Always reserve both scrollbars (a bar whose text fits draws disabled); off, a bar shows only
    /// on overflow.
    pub bars_always: bool,
    /// Always reserve the vertical scrollbar alone, as a dialog's comment box does; the horizontal
    /// one shows on overflow.
    pub vbar_always: bool,
    /// The scrollbars' thickness, logical px: the look's
    /// [`ControlMetrics::scroll`](crate::controls::metrics::ControlMetrics::scroll).
    pub bar: i32,
    /// The scrollbars' shortest thumb, logical px: the look's
    /// [`ControlMetrics::thumb_min`](crate::controls::metrics::ControlMetrics::thumb_min).
    pub thumb_min: i32,
    /// No sunken edge: the text box fills its whole rect in `cs.window`, for a host that draws
    /// its own surround (a sticky note).
    pub flat: bool,
    /// Soft-wrap lines at the box's width ([`breaks`]): no horizontal scrollbar, and the view
    /// scrolls by rows.
    pub wrap: bool,
}

impl Default for Metrics {
    fn default() -> Self {
        Metrics {
            font_px: 13,
            bold: false,
            line_h: 13,
            tab_cols: 8,
            bars_always: true,
            vbar_always: false,
            bar: crate::controls::metrics::ControlMetrics::CLASSIC.scroll,
            thumb_min: crate::controls::metrics::ControlMetrics::CLASSIC.thumb_min,
            flat: false,
            wrap: false,
        }
    }
}

impl Metrics {
    /// The defaults with `font` at `px`, each line as tall as the font's line.
    pub fn for_font(font: &TextRenderer, px: u32) -> Metrics {
        let line_h = font
            .line(Rect::default(), false, px)
            .map_or(px as i32, |(_, h)| h);
        Metrics {
            font_px: px,
            line_h: line_h.max(px as i32),
            ..Metrics::default()
        }
    }

    /// Take the look's scrollbar thickness and shortest thumb from `cm`.
    pub fn follow_look(&mut self, cm: &crate::controls::metrics::ControlMetrics) {
        self.bar = cm.scroll;
        self.thumb_min = cm.thumb_min;
    }
}

pub(crate) fn expand(line: &str, tab_cols: usize) -> String {
    let tab_cols = tab_cols.max(1);
    let mut out = String::with_capacity(line.len());
    let mut col = 0;
    for ch in line.chars() {
        if ch == '\t' {
            let n = tab_cols - col % tab_cols;
            out.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else {
            out.push(ch);
            col += 1;
        }
    }
    out
}

fn expanded_col(line: &str, col: usize, tab_cols: usize) -> usize {
    let tab_cols = tab_cols.max(1);
    let (mut e, mut vcol) = (0, 0);
    for ch in line[..col.min(line.len())].chars() {
        if ch == '\t' {
            let n = tab_cols - vcol % tab_cols;
            e += n;
            vcol += n;
        } else {
            e += ch.len_utf8();
            vcol += 1;
        }
    }
    e
}

fn raw_col(line: &str, ecol: usize, tab_cols: usize) -> usize {
    let tab_cols = tab_cols.max(1);
    let mut e = 0;
    let mut vcol = 0;
    for (i, ch) in line.char_indices() {
        if e >= ecol {
            return i;
        }
        let n = if ch == '\t' {
            tab_cols - vcol % tab_cols
        } else {
            1
        };
        let width = if ch == '\t' { n } else { ch.len_utf8() };
        if ecol < e + width {
            return if ecol - e < e + width - ecol {
                i
            } else {
                i + ch.len_utf8()
            };
        }
        e += width;
        vcol += n;
    }
    line.len()
}

/// The scroll state of a view onto a `MultiEdit`: the first row shown (a line unless wrapping) and
/// the horizontal offset in px.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub top: usize,
    pub left: i32,
    /// The part of either scrollbar the pointer rests on or holds, which the host tracks and `draw`
    /// lights.
    pub bars: Pointer<(Axis, ScrollHit)>,
}

/// The x of `p` in px from the start of the row `lay` draws it on.
pub fn x_of(text: &TextRenderer, m: &Metrics, edit: &MultiEdit, lay: &Layout, p: Pos) -> i32 {
    row_x(text, m, edit, lay.wrap, p)
}

fn row_x(text: &TextRenderer, m: &Metrics, edit: &MultiEdit, wrap: Option<i32>, p: Pos) -> i32 {
    let p = edit.clamp(p);
    let row = edit.row(text, m, wrap, edit.row_of(text, m, wrap, p));
    let col = p.col.max(row.start);
    let (bytes, pen) = match edit.row_steps(text, m, &row) {
        Some(b) => {
            let part = part_at(&b, col);
            (part.bytes, part.pen)
        }
        None => (row.start..row.end, 0),
    };
    let raw = &edit.lines[row.line][bytes.clone()];
    let e = expanded_col(raw, col - bytes.start, m.tab_cols);
    let rt = edit.line_text(text, row.line);
    pen + rt.pen_at(&expand(raw, m.tab_cols), e, m.bold, m.font_px)
}

/// The renderer that lays out the rows of `line`, as one paragraph in the line's direction and
/// its CJK in the line's language.
pub fn line_text<'t>(text: &'t TextRenderer, line: &str) -> &'t TextRenderer {
    Look::of(line).apply(text)
}

/// The column on `row` nearest `x` px from the row's start.
fn row_col(text: &TextRenderer, m: &Metrics, edit: &MultiEdit, row: Row, x: i32) -> usize {
    let line = &edit.lines[row.line];
    let (bytes, x) = match edit.row_steps(text, m, &row) {
        Some(b) => {
            let part = part_in(&b, x, x + 1);
            (part.bytes, x - part.pen)
        }
        None => (row.start..row.end, x),
    };
    let raw = &line[bytes.clone()];
    let e = expand(raw, m.tab_cols);
    let col = bytes.start
        + raw_col(
            raw,
            index_at_weight(edit.line_text(text, row.line), &e, x, m.bold, m.font_px),
            m.tab_cols,
        );
    col.min(row.end_col(line))
}

/// Below the caret's row, inside the box: where Shift+F10 and the Menu key open a context menu.
pub fn caret_point(
    text: &TextRenderer,
    m: &Metrics,
    edit: &MultiEdit,
    lay: &Layout,
    view: View,
) -> (i32, i32) {
    let x = x_of(text, m, edit, lay, edit.caret) - view.left;
    let row = edit.row_of(text, m, lay.wrap, edit.caret);
    let below = row.saturating_sub(view.top) as i32 + 1;
    let i = lay.inner;
    (
        (i.x + 1 + x).min(i.right()).max(i.x),
        (i.y + 1 + below * m.line_h).min(i.bottom()).max(i.y),
    )
}

/// Line `li`'s width in px at `m.font_px`, kept until the line changes.
pub fn line_px(text: &TextRenderer, m: &Metrics, edit: &MultiEdit, li: usize) -> i32 {
    edit.line_px(text, m, li)
}

/// The widest line's width in px at `m.font_px`.
pub fn widest_px(text: &TextRenderer, m: &Metrics, edit: &MultiEdit) -> i32 {
    {
        let mut w = edit.widths.borrow_mut();
        if let Some(widest) = w.fit(text, m, edit.lines.len()).widest {
            return widest;
        }
    }
    let widest = (0..edit.lines.len())
        .map(|li| edit.line_px(text, m, li))
        .max()
        .unwrap_or(0);
    edit.widths
        .borrow_mut()
        .fit(text, m, edit.lines.len())
        .widest = Some(widest);
    widest
}

/// The layout of a multi-line edit filling `r`: the sunken edge, the white box, where the text
/// starts and which scrollbars show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub frame: Rect,
    /// The white box inside the 2 px edge.
    pub inner: Rect,
    /// The rows of text that fit.
    pub rows: usize,
    /// The rows the text takes in all: its lines, or the rows they wrap into.
    pub total: usize,
    /// With [`Metrics::wrap`], the width in px rows wrap at: the text's room less the caret's.
    pub wrap: Option<i32>,
    pub vscroll: Option<Rect>,
    pub hscroll: Option<Rect>,
}

/// Lay the control out in `r` at scale `s` for `edit`'s size: a vertical scrollbar when the lines
/// outgrow the box and a horizontal one when the widest line does (both, always, with
/// `m.bars_always`). With `m.wrap` there is no horizontal one.
pub fn layout(text: &TextRenderer, m: &Metrics, edit: &MultiEdit, r: Rect, s: i32) -> Layout {
    let lay = lay_out(text, m, edit.into(), r, s);
    if lay.wrap.is_some() {
        edit.wraps.borrow_mut().laid = lay.wrap;
    }
    lay
}

fn lay_out(text: &TextRenderer, m: &Metrics, body: Body, r: Rect, s: i32) -> Layout {
    let inner = if m.flat { r } else { r.inset(2 * s) };
    let line_h = m.line_h.max(1) * s;
    let mut rows = (inner.height / line_h).max(1) as usize;
    let mut box_w = inner.width;
    let mut box_h = inner.height;
    let sb = m.bar * s;
    if m.wrap {
        let width = |box_w: i32| box_w - 3 * s;
        let mut vscroll = m.bars_always || m.vbar_always;
        if vscroll {
            box_w -= sb;
        }
        let mut total = body.total(text, m, Some(width(box_w)));
        if !vscroll && total > rows {
            vscroll = true;
            box_w -= sb;
            total = body.total(text, m, Some(width(box_w)));
        }
        let box_w = box_w.max(0);
        return Layout {
            frame: r,
            inner: Rect::new(inner.x, inner.y, box_w, box_h),
            rows,
            total,
            wrap: Some(width(box_w)),
            vscroll: vscroll.then(|| Rect::new(inner.x + box_w, inner.y, sb, box_h)),
            hscroll: None,
        };
    }
    let (widest, total) = (body.widest(text, m), body.total(text, m, None));
    let mut vscroll = m.bars_always || m.vbar_always || total > rows;
    let mut hscroll = m.bars_always || widest + 2 * s > box_w;
    if vscroll {
        box_w -= sb;
        hscroll = hscroll || widest + 2 * s > box_w;
    }
    if hscroll {
        box_h -= sb;
        rows = (box_h / line_h).max(1) as usize;
        if !vscroll && total > rows {
            vscroll = true;
            box_w -= sb;
        }
    }
    let (box_w, box_h) = (box_w.max(0), box_h.max(0));
    let inner_box = Rect::new(inner.x, inner.y, box_w, box_h);
    Layout {
        frame: r,
        inner: inner_box,
        rows,
        total,
        wrap: None,
        vscroll: vscroll.then(|| Rect::new(inner.x + box_w, inner.y, sb, box_h)),
        hscroll: hscroll.then(|| Rect::new(inner.x, inner.y + box_h, box_w, sb)),
    }
}

impl Layout {
    /// The box where the two scrollbars meet, when both show: the host draws
    /// `look::widgets::draw_scroll_corner` there with its grip while its window can be resized
    /// (plain face when maximized).
    pub fn corner(&self) -> Option<Rect> {
        match (self.vscroll, self.hscroll) {
            (Some(v), Some(h)) => Some(Rect::new(v.x, h.y, v.width, h.height)),
            _ => None,
        }
    }
}

/// Which of the control's scrollbars a point is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollBar {
    Vertical,
    Horizontal,
}

impl ScrollBar {
    /// Which of the view's bars this is.
    pub fn axis(self) -> Axis {
        match self {
            ScrollBar::Vertical => Axis::Vertical,
            ScrollBar::Horizontal => Axis::Horizontal,
        }
    }
}

fn vextent(text: &TextRenderer, m: &Metrics, body: Body, lay: &Layout) -> (usize, usize) {
    (lay.rows, body.total(text, m, lay.wrap))
}

fn hextent(text: &TextRenderer, m: &Metrics, body: Body, lay: &Layout, s: i32) -> (usize, usize) {
    let visible = lay.inner.width.max(1) as usize;
    if lay.wrap.is_some() {
        return (visible, visible);
    }
    let total = body.widest(text, m) + 2 * s;
    (visible, total.max(1) as usize)
}

/// The parts of one bar in logical coordinates, if the layout has it.
pub fn bar_parts(
    text: &TextRenderer,
    m: &Metrics,
    edit: &MultiEdit,
    lay: &Layout,
    view: View,
    bar: ScrollBar,
) -> Option<ScrollParts> {
    match bar {
        ScrollBar::Vertical => {
            let (visible, total) = vextent(text, m, edit.into(), lay);
            Some(scrollbar_parts(
                lay.vscroll?,
                1,
                view.top,
                visible,
                total,
                false,
                m.thumb_min,
            ))
        }
        ScrollBar::Horizontal => {
            let (visible, total) = hextent(text, m, edit.into(), lay, 1);
            let pos = view.left.max(0) as usize;
            Some(scrollbar_parts(
                lay.hscroll?,
                1,
                pos,
                visible,
                total,
                true,
                m.thumb_min,
            ))
        }
    }
}

/// The pointer at `(x, y)`: the I-beam over the text box.
pub fn shape(lay: &Layout, x: i32, y: i32) -> Shape {
    if lay.inner.contains(x, y) {
        Shape::Text
    } else {
        Shape::Default
    }
}

/// The scrollbar part under (`x`, `y`) and which bar; `None` off the bars and on the bare track of
/// a bar with no thumb.
pub fn bar_hit(
    text: &TextRenderer,
    m: &Metrics,
    edit: &MultiEdit,
    lay: &Layout,
    view: View,
    x: i32,
    y: i32,
) -> Option<(ScrollBar, BarHit)> {
    for bar in [ScrollBar::Vertical, ScrollBar::Horizontal] {
        let horizontal = bar == ScrollBar::Horizontal;
        let rect = if horizontal { lay.hscroll } else { lay.vscroll };
        if !rect.is_some_and(|r| r.contains(x, y)) {
            continue;
        }
        let p = bar_parts(text, m, edit, lay, view, bar)?;
        return match widgets::bar_hit(&p, x, y, horizontal) {
            BarHit::Track => None,
            hit => Some((bar, hit)),
        };
    }
    None
}

/// The view a thumb held in `thumb` scrolls to with the pointer at (`x`, `y`): a line for the
/// vertical bar, px for the horizontal.
pub fn drag_bar(
    text: &TextRenderer,
    m: &Metrics,
    edit: &MultiEdit,
    lay: &Layout,
    view: View,
    thumb: &ThumbDrag,
    at: (i32, i32),
) -> Option<View> {
    let bar = if thumb.grab(Axis::Vertical).is_some() {
        ScrollBar::Vertical
    } else {
        ScrollBar::Horizontal
    };
    bar_span(text, m, edit, lay, view, bar)?.drag(view, thumb, at)
}

/// One bar as a held thumb runs along it: track and thumb length, and the lines (vertical) or px
/// (horizontal) in view and in all. None of it changes while the thumb is held, so a host without a
/// `TextRenderer` at hand keeps the press's span and drags with [`BarSpan::drag`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarSpan {
    bar: ScrollBar,
    parts: ScrollParts,
    visible: usize,
    total: usize,
}

/// `bar`'s span as `lay` and `view` lay it out at 1x, if the layout has the bar.
pub fn bar_span(
    text: &TextRenderer,
    m: &Metrics,
    edit: &MultiEdit,
    lay: &Layout,
    view: View,
    bar: ScrollBar,
) -> Option<BarSpan> {
    let parts = bar_parts(text, m, edit, lay, view, bar)?;
    let (visible, total) = match bar {
        ScrollBar::Vertical => vextent(text, m, edit.into(), lay),
        ScrollBar::Horizontal => hextent(text, m, edit.into(), lay, 1),
    };
    Some(BarSpan {
        bar,
        parts,
        visible,
        total,
    })
}

impl BarSpan {
    pub fn axis(&self) -> Axis {
        self.bar.axis()
    }

    /// The view this bar's thumb, held in `thumb`, scrolls `view` to with the pointer at (`x`,
    /// `y`).
    pub fn drag(&self, view: View, thumb: &ThumbDrag, at: (i32, i32)) -> Option<View> {
        let pos = thumb.pos(self.axis(), &self.parts, at, self.visible, self.total)?;
        let mut v = view;
        match self.bar {
            ScrollBar::Vertical => v.top = pos,
            ScrollBar::Horizontal => v.left = pos as i32,
        }
        Some(v)
    }
}

impl View {
    /// The view a press on part `hit` of `bar` scrolls to, at 1x: a line (a character cell
    /// sideways) per arrow and a page per press on the track, held to the text's ends.
    pub fn press_bar(
        self,
        text: &TextRenderer,
        m: &Metrics,
        edit: &MultiEdit,
        lay: &Layout,
        bar: ScrollBar,
        hit: BarHit,
    ) -> View {
        let (line, page) = match bar {
            ScrollBar::Vertical => (1, lay.rows as i32),
            ScrollBar::Horizontal => (text.measure("M", m.bold, m.font_px).max(1), lay.inner.width),
        };
        let by = Press::of(hit).by(line as i64, page as i64) as i32;
        let mut v = self;
        match bar {
            ScrollBar::Vertical => {
                v.scroll_lines(by as i64, lay);
            }
            ScrollBar::Horizontal => {
                let max = (widest_px(text, m, edit) + 2 - lay.inner.width).max(0);
                v.left = (v.left + by).clamp(0, max);
            }
        }
        v
    }

    /// Scroll `by` rows (down positive), held so the last row stays at the bottom of the box; the
    /// caret stays put, as under the wheel.
    pub fn scroll_lines(&mut self, by: i64, lay: &Layout) -> bool {
        let max = lay.total.saturating_sub(lay.rows) as i64;
        let to = (self.top as i64 + by).clamp(0, max) as usize;
        let moved = to != self.top;
        self.top = to;
        moved
    }

    /// Scroll `cols` character cells sideways (right positive), as the arrows step, held to the
    /// text's ends; nothing moves while the box has no horizontal bar.
    pub fn scroll_across(
        &mut self,
        cols: i32,
        text: &TextRenderer,
        m: &Metrics,
        edit: &MultiEdit,
        lay: &Layout,
    ) -> bool {
        if lay.hscroll.is_none() {
            return false;
        }
        let cell = text.measure("M", m.bold, m.font_px).max(1);
        let max = (widest_px(text, m, edit) + 2 - lay.inner.width).max(0);
        let to = (self.left + cols.saturating_mul(cell)).clamp(0, max);
        let moved = to != self.left;
        self.left = to;
        moved
    }

    /// Scroll so the caret is inside the box.
    pub fn follow(
        &mut self,
        text: &TextRenderer,
        m: &Metrics,
        edit: &MultiEdit,
        lay: &Layout,
        s: i32,
    ) {
        self.follow_caret(text, m, edit.into(), lay, s);
    }

    fn follow_caret(&mut self, text: &TextRenderer, m: &Metrics, body: Body, lay: &Layout, s: i32) {
        let (row, edit) = body.caret(text, m, lay.wrap);
        if row < self.top {
            self.top = row;
        } else if row >= self.top + lay.rows {
            self.top = row + 1 - lay.rows;
        }
        if lay.wrap.is_some() {
            self.left = 0;
            return;
        }
        let x = x_of(text, m, edit, lay, edit.caret);
        let w = lay.inner.width - 2 * s;
        if x < self.left {
            self.left = x;
        } else if x >= self.left + w {
            self.left = x - w + s;
        }
    }
}

/// The box the text draws in: 1 px (at scale `s`) inside the white box, unclamped.
fn text_clip(inner: Rect, s: i32) -> Rect {
    Rect::new(
        inner.x + s,
        inner.y + s,
        inner.width - 2 * s,
        inner.height - 2 * s,
    )
}

fn printable(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect()
}

/// Rows of whole lines longer than this many bytes draw and read only the steps in view.
const CUT_MIN: usize = 4096;
/// The bytes a step of a long row spans at least ([`step_end`]).
const STEP: usize = 512;

/// Bytes `bytes` of a row, from `pen` to `end` px past the row's pen.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Part {
    bytes: std::ops::Range<usize>,
    pen: i32,
    end: i32,
}

/// Where the step of `row` from byte `at` (on a tab stop) ends: at least [`STEP`] bytes on, on a
/// tab stop between two ASCII chars, so the step lays out and expands its tabs alone as in the
/// row. Within another `STEP` it ends after a space if it can, so a word's glyphs spread at scale
/// 2 as in the row.
fn step_end(row: &str, at: usize, tab_cols: usize) -> usize {
    let tab = tab_cols.max(1);
    let (mut vcol, mut prev, mut first) = (0, None::<char>, None);
    for (i, ch) in row[at..].char_indices() {
        if i >= 2 * STEP
            && let Some(first) = first
        {
            return first;
        }
        if i >= STEP && vcol % tab == 0 && ch.is_ascii() && prev.is_some_and(|p| p.is_ascii()) {
            if matches!(prev, Some(' ' | '\t')) {
                return at + i;
            }
            first.get_or_insert(at + i);
        }
        vcol += if ch == '\t' { tab - vcol % tab } else { 1 };
        prev = Some(ch);
    }
    first.unwrap_or(row.len())
}

type Bounds = Rc<[(usize, i32)]>;

/// A long line's [`bounds`], and the edits to the line since they were laid out.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Steps {
    bounds: Bounds,
    dirty: Option<Dirty>,
}

/// Edits within one line, as one: bytes `lo..hi` of the line replaced bytes `lo..old_hi`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dirty {
    lo: usize,
    hi: usize,
    old_hi: usize,
}

impl Steps {
    /// These steps once bytes `at..at + old` of their line are replaced by `new` bytes.
    fn edited(self, at: usize, old: usize, new: usize) -> Steps {
        let d = self.dirty.unwrap_or(Dirty {
            lo: at,
            hi: at,
            old_hi: at,
        });
        let end = d.hi.max(at + old);
        let dirty = Dirty {
            lo: d.lo.min(at),
            hi: end - old + new,
            old_hi: end - d.hi + d.old_hi,
        };
        Steps {
            dirty: Some(dirty),
            ..self
        }
    }

    /// The bounds of `line`, laid out by `rt`, with the edits patched in.
    fn laid_out(&mut self, rt: &TextRenderer, m: &Metrics, line: &str) -> Bounds {
        if let Some(d) = self.dirty.take() {
            self.bounds = patched(rt, m, line, &self.bounds, d).into();
        }
        self.bounds.clone()
    }
}

/// Where each step of `line` ([`step_end`]) laid out by `rt` starts, in bytes and px past the
/// line's pen, then the line's end and width.
fn bounds(rt: &TextRenderer, m: &Metrics, line: &str) -> Vec<(usize, i32)> {
    lay_steps(rt, m, line, vec![(0, 0)], None)
}

/// [`bounds`] of `line` from `old`, the bounds it had before an edit `dirty` ([`Steps`]): the
/// steps from before the edit are laid out again until one ends where an old one did, and the
/// old ones past it move by the bytes and px the edit added.
fn patched(
    rt: &TextRenderer,
    m: &Metrics,
    line: &str,
    old: &[(usize, i32)],
    dirty: Dirty,
) -> Vec<(usize, i32)> {
    // A step's end depends on at most its first 2 * STEP bytes and one char more.
    let clean = dirty.lo.saturating_sub(2 * STEP + 4);
    let j = old[..old.len() - 1].partition_point(|&(b, _)| b <= clean) - 1;
    lay_steps(rt, m, line, old[..=j].to_vec(), Some((old, dirty)))
}

/// `out` (bounds up to a step's start) with the steps of `line` from there on; with `old`, it
/// stops at the first end past the edit that an old step ends at, and moves the rest.
fn lay_steps(
    rt: &TextRenderer,
    m: &Metrics,
    line: &str,
    mut out: Vec<(usize, i32)>,
    old: Option<(&[(usize, i32)], Dirty)>,
) -> Vec<(usize, i32)> {
    let (mut at, mut pen) = out[out.len() - 1];
    while at < line.len() {
        let end = step_end(line, at, m.tab_cols);
        pen += rt.measure(&expand(&line[at..end], m.tab_cols), m.bold, m.font_px);
        out.push((end, pen));
        at = end;
        if let Some((old, d)) = old
            && end >= d.hi
            && let Ok(k) = old.binary_search_by_key(&(end - d.hi + d.old_hi), |&(b, _)| b)
        {
            let px = pen - old[k].1;
            out.extend(
                old[k + 1..]
                    .iter()
                    .map(|&(b, p)| (b - d.old_hi + d.hi, p + px)),
            );
            break;
        }
    }
    out
}

/// The steps of `bounds` reaching `from..to` px, joined; past the line's end, its empty end.
fn part_in(bounds: &[(usize, i32)], from: i32, to: i32) -> Part {
    let n = bounds.len() - 1;
    let a = bounds[1..].partition_point(|&(_, end)| end <= from);
    let b = bounds[..n].partition_point(|&(_, pen)| pen < to).max(a);
    Part {
        bytes: bounds[a].0..bounds[b].0,
        pen: bounds[a].1,
        end: bounds[b].1,
    }
}

/// The step of `bounds` holding the caret before byte `at`.
fn part_at(bounds: &[(usize, i32)], at: usize) -> Part {
    let k = bounds[1..]
        .partition_point(|&(end, _)| end <= at)
        .min(bounds.len() - 2);
    Part {
        bytes: bounds[k].0..bounds[k + 1].0,
        pen: bounds[k].1,
        end: bounds[k + 1].1,
    }
}

/// `parts` in byte order, those that overlap or touch joined.
fn join(mut parts: Vec<Part>) -> Vec<Part> {
    parts.sort_by_key(|p| p.bytes.start);
    let mut out: Vec<Part> = Vec::with_capacity(parts.len());
    for p in parts {
        match out.last_mut() {
            Some(q) if p.bytes.start <= q.bytes.end => {
                if p.bytes.end > q.bytes.end {
                    (q.bytes.end, q.end) = (p.bytes.end, p.end);
                }
            }
            _ => out.push(p),
        }
    }
    out
}

/// The text position under (`x`, `y`), for a click: in the space `lay` was laid out in at scale
/// `s`, with `m.font_px` the size at that scale.
#[expect(clippy::too_many_arguments)]
pub fn pos_at(
    text: &TextRenderer,
    m: &Metrics,
    edit: &MultiEdit,
    lay: &Layout,
    view: View,
    x: i32,
    y: i32,
    s: i32,
) -> Pos {
    let composed = edit.composing();
    let (lay, view) = match &composed {
        Some(c) => c.placed(text, m, edit, (lay, view), s, c.seen.get()),
        None => (*lay, view),
    };
    // A scrollbar that only the composed text needs is no place in the text: the caret stays.
    let bars = [lay.vscroll, lay.hscroll];
    if composed.is_some() && bars.iter().flatten().any(|r| r.contains(x, y)) {
        return edit.caret;
    }
    let body = Body {
        own: edit,
        composed: composed.as_deref(),
    };
    let row = ((y - lay.inner.y - s) / (m.line_h.max(1) * s)).max(0) as usize;
    let (of, row) = body.row(text, m, lay.wrap, view.top + row);
    let shown = of.map_or(edit, |c| &c.edit);
    let row = shown.row(text, m, lay.wrap, row);
    let tx = x - lay.inner.x - s + view.left;
    let at = Pos {
        line: row.line,
        col: row_col(text, m, shown, row, tx),
    };
    of.map_or(at, |c| c.own_pos(at))
}

/// The view one step on for a drag resting at (`x`, `y`), None when it stays: a line up in the top
/// row, a line down in the bottom row (and the slack), a line height sideways in a band at the left
/// or right side, never past the text's ends. The host calls it on a tick while the drag rests.
#[expect(clippy::too_many_arguments)]
pub fn drag_scroll(
    text: &TextRenderer,
    m: &Metrics,
    edit: &MultiEdit,
    lay: &Layout,
    view: View,
    x: i32,
    y: i32,
    s: i32,
) -> Option<View> {
    let i = lay.inner;
    if !i.contains(x, y) {
        return None;
    }
    let line_h = m.line_h.max(1) * s;
    let mut v = view;
    let (rows, lines) = vextent(text, m, edit.into(), lay);
    if y < i.y + s + line_h {
        v.top = v.top.saturating_sub(1);
    } else if y >= i.y + s + (rows as i32 - 1) * line_h && v.top + rows < lines {
        v.top += 1;
    }
    let (visible, total) = hextent(text, m, edit.into(), lay, s);
    let max_left = total.saturating_sub(visible) as i32;
    if x < i.x + line_h {
        v.left = (v.left - line_h).max(0);
    } else if x >= i.right() - line_h && v.left < max_left {
        v.left = (v.left + line_h).min(max_left);
    }
    (v != view).then_some(v)
}

/// What one [`select_drag`] call did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelectStep {
    pub changed: bool,
    /// The pointer rests where a tick scrolls; the host keeps ticking while it holds.
    pub scrolling: bool,
}

/// A selection drag held at (`x`, `y`), inside the edit or past any side of it. The point is taken
/// at its nearest spot in the full rows; on a `tick` the view first steps as [`drag_scroll`]
/// decides there, then the selection extends to the position under it.
#[expect(clippy::too_many_arguments)]
pub fn select_drag(
    text: &TextRenderer,
    m: &Metrics,
    edit: &mut MultiEdit,
    lay: &Layout,
    view: &mut View,
    x: i32,
    y: i32,
    s: i32,
    tick: bool,
) -> SelectStep {
    if edit.composing().is_some() {
        return SelectStep::default();
    }
    let i = lay.inner;
    let full = i.y + s + lay.rows.max(1) as i32 * m.line_h.max(1) * s - 1;
    let (x, y) = (
        x.min(i.right() - 1).max(i.x),
        y.min(full).min(i.bottom() - 1).max(i.y),
    );
    let before = *view;
    if tick && let Some(v) = drag_scroll(text, m, edit, lay, *view, x, y, s) {
        *view = v;
    }
    let pos = pos_at(text, m, edit, lay, *view, x, y, s);
    let placed = edit.place(pos, true);
    view.follow(text, m, edit, lay, s);
    SelectStep {
        changed: placed || *view != before,
        scrolling: drag_scroll(text, m, edit, lay, *view, x, y, s).is_some(),
    }
}

/// Whether the ink of `line`, a row drawn at `place`, runs past the rows beside it into what `c`
/// draws, as a pile of marks does. ASCII never does.
fn tall_ink_reaches(c: &Canvas, rt: &TextRenderer, m: &Metrics, line: &str, place: Rect) -> bool {
    if line.is_ascii() {
        return false;
    }
    let shown = expand(line, m.tab_cols);
    let (above, below) = rt.ink_past(place, &shown, m.bold, m.font_px, c.scale());
    c.reaches_rows(place, above.max(below) / c.scale() + 1)
}

/// Draw the control: edge, box, lines from `view.top`, selection on `hilight` while focused or inert, the
/// caret (a 1 px [`CaretBar`]) in the blink's shown half or, while a drag would `drop` text, the
/// same bar at that point instead, and the scrollbars the layout calls for. A row selected from its
/// start takes the inset column left of the text, so such rows share their left edge. Rows outside
/// `c`'s clip are skipped, which is what a frame for [`Shown::changed`]'s rects draws with. On a
/// blink-only frame the caret bar is the damage (an empty rect when it is scrolled out of view).
#[expect(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    m: &Metrics,
    edit: &MultiEdit,
    view: View,
    lay: &Layout,
    caret: Caret,
    drop: Option<Pos>,
) {
    let Paint { cs, s, .. } = *p;
    // The drop point's bar stands in for the caret.
    let caret = match drop {
        Some(_) => Caret::new(caret.focused(), false),
        None => caret,
    };
    // Text being composed wraps and scrolls with the rest; the host's `lay` and `view` stay as
    // they are without it.
    let composed = edit.composed(c.preedit().filter(|_| caret.focused()));
    let (lay, view) = match &composed {
        Some(composed) => {
            let seen = composed.seen.get().filter(|seen| seen.lay == *lay);
            let (laid, shown) = composed.placed(text, m, edit, (lay, view), s, seen);
            composed.seen.set(Some(Seen {
                lay: *lay,
                view,
                shown,
                s,
            }));
            (laid, shown)
        }
        None => (*lay, view),
    };
    let lay = &lay;
    let body = Body {
        own: edit,
        composed: composed.as_deref(),
    };
    if !m.flat {
        for r in lay.frame.around(&lay.inner) {
            c.fill_rect(r, cs.button_face);
        }
        draw_edit_frame(c, p, lay.frame, cs.window);
    }
    let inner = lay.inner;
    c.fill_rect(inner, cs.window);
    let line_h = m.line_h * s;
    let (a, b) = match caret.shows_selection() && composed.is_none() {
        true => edit.selection(),
        false => (edit.caret, edit.caret),
    };
    let x0 = inner.x + s - view.left;
    let clip = text_clip(inner, s);
    // A row's first glyph may ink into the inset left of it, unless the view is scrolled across.
    let left = if view.left > 0 { clip.x } else { inner.x };
    let ink_clip = Rect::new(left, clip.y, clip.right() - left, clip.height);
    // A glyph taller than its row (an accent over a capital, a descender) inks into the rows
    // beside it and the inset above and below.
    let glyph_clip = Rect::new(left, inner.y, ink_clip.width, inner.height);
    let mut caret_bar = None;
    let total = body.total(text, m, lay.wrap);
    let (caret_row, caret_edit) = body.caret(text, m, lay.wrap);
    let drop = drop.map(|at| body.at(text, m, lay.wrap, at));
    for i in 0..lay.rows {
        let ri = view.top + i;
        if ri >= total {
            break;
        }
        let (of, row) = body.row(text, m, lay.wrap, ri);
        let edit = of.map_or(edit, |c| &c.edit);
        let row = edit.row(text, m, lay.wrap, row);
        let li = row.line;
        let rt = edit.line_text(text, li);
        let line = &edit.lines[li][row.start..row.end];
        let y = inner.y + s + i as i32 * line_h;
        // The caret's row always draws: that tells the host where the caret is.
        let place = Rect::new(inner.x, y, inner.width, line_h);
        if ri != caret_row && !c.reaches_rows(place, line_h) {
            let part = edit.part_in_view(text, m, &row, view, lay, s);
            let seen = part.map_or(line, |p| &line[p.bytes]);
            if !tall_ink_reaches(c, rt, m, seen, place) {
                continue;
            }
        }
        let cut = edit.part_in_view(text, m, &row, view, lay, s);
        // The text drawn starts `off` bytes into its line, `pen` px past x0.
        let (line, off, pen) = match &cut {
            Some(p) => (&line[p.bytes.clone()], row.start + p.bytes.start, p.pen),
            None => (line, row.start, 0),
        };
        let xt = x0 + pen;
        let shown = expand(line, m.tab_cols);
        let mut row_hl = Vec::new();
        let width = match cut {
            Some(_) => edit.line_px(text, m, li),
            None => rt.measure(&shown, m.bold, m.font_px),
        };
        let r = Rect::new(x0, y, width.max(inner.right() - x0).max(1), line_h);
        let text_r = Rect { x: xt, ..r };
        // From the inset to the box's edge: fitted to its advances, a row's end glyphs would move
        // at scale 2.
        let line_r = Rect::new(x0 - s, y, r.width + s, line_h);
        if let Some((selected, breaks)) = shown::selected_in(&row, off, line.len(), (a, b)) {
            let sa = expanded_col(line, selected.start, m.tab_cols);
            let sb = expanded_col(line, selected.end, m.tab_cols);
            let (bold, px) = (m.bold, m.font_px);
            let mut boxes = rt.selection_boxes(&shown, sa..sb, bold, px);
            if boxes.is_empty() {
                let x = rt.pen_at(&shown, sa, bold, px);
                boxes.push((sa..sb, x, x));
            }
            if breaks {
                // The line's break: a space's width on the side its last cluster ends.
                let (end, pad) = (rt.pen_at(&shown, sb, bold, px), rt.measure(" ", bold, px));
                if let Some(right) = boxes.iter_mut().find(|b| b.2 == end) {
                    right.2 += pad;
                } else if let Some(left) = boxes.iter_mut().find(|b| b.1 == end) {
                    left.1 -= pad;
                }
            }
            // A pixel below the row clears a descender; the next row's text draws over it.
            let room = Rect::new(ink_clip.x, y, ink_clip.width, line_h + 1).intersect(&ink_clip);
            for (part, xa, xb) in boxes {
                let run = Rect::new(xt + xa, y, (xb - xa).max(0), line_h);
                let hl = rt.highlight(run, &shown, part, xt, line_r, bold, px, c.scale());
                let hl = hl.clear_of_ink(room);
                let hl = if off == row.start && sa == 0 && xa == 0 {
                    hl.starting_by(x0 - 1)
                } else {
                    hl
                };
                hl.fill(c, ink_clip, cs.hilight);
                row_hl.push(hl);
            }
        }
        // A column of the row, from its start, in the text drawn.
        let at = |col: usize| (row.start + col).clamp(off, off + line.len()) - off;
        let col_x = |col: usize| {
            let e = expanded_col(line, at(col), m.tab_cols);
            xt + rt.pen_at(&shown, e.min(shown.len()), m.bold, m.font_px)
        };
        let dev_x = |col: usize| {
            let e = expanded_col(line, at(col), m.tab_cols).min(shown.len());
            rt.caret_x(&shown, e, xt, m.bold, m.font_px, c.scale())
        };
        // The rows start an inset down, so the last one may end below the box.
        let bar_h = line_h.min(inner.bottom() - y).max(0);
        let row_caret = (ri == caret_row).then(|| {
            let col = edit.caret.col - row.start;
            let cx = col_x(col);
            let bar = Rect::new(cx, y, s, bar_h);
            let drawn = cx >= clip.x && cx < clip.right();
            let hl = highlight_by(&row_hl, bar);
            let placed = drawn.then(|| CaretBar::ground_at(c, bar, dev_x(col), hl, ink_clip));
            (bar, placed)
        });
        let drop_bar = drop
            .filter(|&(row, _)| row == ri)
            .map(|(_, at)| {
                let col = edit.clamp(at).col.max(row.start) - row.start;
                let x = match cut {
                    Some(_) => col_x(col),
                    None => x0 + x_of(text, m, edit, lay, at),
                };
                (Rect::new(x, y, s, bar_h), dev_x(col))
            })
            .filter(|(bar, _)| bar.x >= clip.x && bar.x < clip.right())
            .map(|(bar, x)| CaretBar::ground_at(c, bar, x, highlight_by(&row_hl, bar), ink_clip));
        rt.draw_in(
            c,
            text_r,
            Rect::new(line_r.x, inner.y, line_r.width, inner.height),
            glyph_clip,
            &shown,
            m.bold,
            cs.button_text,
            m.font_px,
        );
        for hl in &row_hl {
            rt.draw_in(
                c,
                text_r,
                line_r,
                hl.rect.intersect(&clip),
                &shown,
                m.bold,
                cs.hilight_text,
                m.font_px,
            );
            rt.draw_overhang(c, hl, line_r.intersect(&ink_clip), cs.hilight_text);
        }
        if let Some(composed) = of
            && let Some((run, _)) = shown::selected_in(&row, off, line.len(), composed.run)
        {
            let base = text
                .baseline(r, m.bold, m.font_px)
                .unwrap_or(y + line_h - 3 * s);
            let x = |i: usize| col_x(off - row.start + i);
            let ul = Preedit::underline(x(run.start), x(run.end), base, s);
            c.fill_rect(ul.intersect(&glyph_clip), cs.button_text);
        }
        if let Some((bar, placed)) = row_caret {
            let spot = Rect {
                x: bar.x.min(clip.right() - s).max(clip.x),
                ..bar
            };
            caret_bar = Some((spot, placed.as_ref().map(CaretBar::reach)));
            if let Some(placed) = &placed
                && caret.shown()
                && composed.as_ref().is_none_or(|c| c.bar_on)
            {
                placed.draw(c, cs.hilight_text);
            }
        }
        if let Some(bar) = drop_bar {
            bar.draw(c, cs.hilight_text);
        }
    }
    if caret.focused() {
        // A caret scrolled out of the box reports the nearest row, so the candidates stay by it.
        let bar = caret_bar.map(|(spot, _)| spot).unwrap_or_else(|| {
            let y = if caret_row < view.top {
                clip.y
            } else {
                clip.bottom() - line_h
            };
            let cx = x0 + x_of(text, m, caret_edit, lay, caret_edit.caret);
            Rect::new(cx.min(clip.right() - s).max(clip.x), y, s, line_h)
        });
        c.report_spot(edit.spot(lay.frame, bar));
        // A caret out of view blinks nowhere: one pixel stands for it.
        let nowhere = Rect::new(inner.x, inner.y, s, s);
        c.report_caret(caret_bar.and_then(|(_, reach)| reach).unwrap_or(nowhere));
    }
    if let Some(sb) = lay.vscroll.filter(|&r| c.reaches(r)) {
        let (visible, total) = vextent(text, m, body, lay);
        let lit = axis_lit(view.bars.lit(), Axis::Vertical);
        draw_scrollbar(c, p, sb, view.top, visible, total, lit);
    }
    if let Some(hb) = lay.hscroll.filter(|&r| c.reaches(r)) {
        let (visible, total) = hextent(text, m, body, lay, s);
        let lit = axis_lit(view.bars.lit(), Axis::Horizontal);
        draw_hscrollbar(c, p, hb, view.left.max(0) as usize, visible, total, lit);
    }
    if let Some(corner) = lay.corner() {
        draw_scroll_corner(c, p, corner, false);
    }
}

/// A document past this many bytes gives its node only the text in view as its value.
const FULL_VALUE_MAX: usize = 1 << 20;

/// The edit's `access` part: a multi-line text input, one text run per row in view and for the
/// caret's and the anchor's rows (each line's last but the document's last ending in its line
/// break) at the rect the row is drawn in, with the caret, the selection and the scroll position
/// in px.
#[allow(clippy::too_many_arguments)]
pub fn access(
    edit: &MultiEdit,
    view: View,
    lay: &Layout,
    m: &Metrics,
    text: &TextRenderer,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> NodeId {
    let count = edit.lines.len();
    let total = edit.row_count(text, m, lay.wrap);
    let shown = view.top.min(total)..(view.top + lay.rows).min(total);
    let mut n = access::node(Role::MultilineTextInput, lay.frame);
    access::focusable(&mut n, true);
    if edit.read_only {
        n.set_read_only();
    }
    let line_h = f64::from(m.line_h);
    n.set_scroll_y(view.top as f64 * line_h);
    n.set_scroll_y_min(0.0);
    n.set_scroll_y_max(total.saturating_sub(lay.rows) as f64 * line_h);
    let bytes = edit.lines.iter().map(|l| l.len() + 1).sum::<usize>();
    n.set_value(if bytes <= FULL_VALUE_MAX {
        edit.text()
    } else if shown.is_empty() {
        String::new()
    } else {
        let lines = edit.row(text, m, lay.wrap, shown.start).line
            ..=edit.row(text, m, lay.wrap, shown.end - 1).line;
        edit.lines[lines].join("\n")
    });
    let id = tree.push(parent, key, n);
    let x0 = lay.inner.x + 1 - view.left;
    let last = count.saturating_sub(1);
    let mut wanted: Vec<usize> = shown.clone().collect();
    for p in [edit.caret, edit.anchor] {
        let r = edit.row_of(text, m, lay.wrap, p);
        if !shown.contains(&r) {
            wanted.push(r);
        }
    }
    wanted.sort_unstable();
    wanted.dedup();
    let end = edit.caret.line.max(edit.anchor.line) + 1;
    let end = wanted
        .last()
        .map_or(end, |&r| end.max(edit.row(text, m, lay.wrap, r).line + 1));
    let mut starts = Vec::with_capacity(end.min(count));
    let mut at = 0;
    for line in edit.lines.iter().take(end) {
        starts.push(at);
        at += line.len() + 1;
    }
    let starts = &starts;
    let lines: Vec<access::Placed> = wanted
        .iter()
        .flat_map(|&ri| {
            let row = edit.row(text, m, lay.wrap, ri);
            let run = &edit.lines[row.line][row.start..row.end];
            let y = lay.inner.y + 1 + (ri as i32 - view.top as i32) * m.line_h;
            let rt = edit.line_text(text, row.line);
            // A long row reads the steps in view and those holding the caret and the anchor.
            let parts = match edit.row_steps(text, m, &row) {
                Some(b) => {
                    let margin = 4 * m.line_h;
                    let to = view.left + lay.inner.width + margin;
                    let mut parts = vec![part_in(&b, view.left - margin, to)];
                    for p in [edit.caret, edit.anchor]
                        .iter()
                        .filter(|p| p.line == row.line)
                    {
                        parts.push(part_at(&b, p.col));
                    }
                    join(parts)
                }
                None => vec![Part {
                    bytes: 0..run.len(),
                    pen: 0,
                    end: rt.measure(&expand(run, m.tab_cols), m.bold, m.font_px),
                }],
            };
            parts.into_iter().map(move |p| access::Placed {
                parent: id,
                line: access::Line {
                    text: &run[p.bytes.clone()],
                    start: starts[row.line] + row.start + p.bytes.start,
                    rect: Rect::new(x0 + p.pen, y, (p.end - p.pen).max(1), m.line_h),
                    hard_break: row.last && row.line < last && p.bytes.end == run.len(),
                },
                places: access::places(rt, &run[p.bytes], m.bold, m.font_px),
                down: false,
            })
        })
        .collect();
    let offset = |p: Pos| starts.get(p.line).map_or(0, |s| s + p.col);
    access::placed_runs(tree, id, &lines, offset(edit.anchor), offset(edit.caret));
    id
}

#[cfg(test)]
mod shown_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod wrap_tests;
