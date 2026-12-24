//! A single-line edit field's state and keys (text, caret, selection anchor), plus what edits share with an input method: [`Caret`], [`Preedit`], [`TextSpot`].

use crate::pointer::{Click, DoubleClick};
use zeroize::Zeroize;
pub(crate) mod mask;

/// A secret field's reservation, so typing a password does not outgrow its buffer.
const SECRET_CAPACITY: usize = 256;

/// Most text a single-line edit holds, in bytes; a paste is cut on a char boundary to fit.
pub const MAX_LEN: usize = 32_767;

/// A field's cap below [`MAX_LEN`], in the unit its text is stored in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Bytes(usize),
    Utf16(usize),
}

impl Limit {
    pub fn count(self, text: &str) -> usize {
        match self {
            Limit::Bytes(_) => text.len(),
            Limit::Utf16(_) => text.encode_utf16().count(),
        }
    }

    pub fn max(self) -> usize {
        match self {
            Limit::Bytes(n) | Limit::Utf16(n) => n,
        }
    }

    pub fn fits(self, text: &str) -> bool {
        self.count(text) <= self.max()
    }
}

/// Text with a caret and a selection anchor, byte offsets on char boundaries; `caret == anchor` means nothing selected. A `secret` edit holds a password: no undo snapshot, no buffer freed without zeroizing, zeroized on drop, `Debug` redacted, drawn as bullets unless [`TextEdit::set_shown`]. A `read_only` edit refuses every key that would change its text; the caret, the selection and Copy work as ever.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct TextEdit {
    /// Changed only through the undo log, [`TextEdit::set_text`] or an unlogged completion tail.
    text: String,
    caret: usize,
    anchor: usize,
    undo: Undo<usize>,
    secret: bool,
    shown: bool,
    read_only: bool,
    cue: String,
    limit: Option<Limit>,
    /// A pick by the pointer or Shift waits to be offered ([`TextEdit::settle_pick`]).
    picked: bool,
}

impl std::fmt::Debug for TextEdit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("TextEdit");
        if self.secret {
            d.field("text", &"<redacted>").field("undo", &"<redacted>");
        } else {
            d.field("text", &self.text).field("undo", &self.undo);
        }
        d.field("caret", &self.caret)
            .field("anchor", &self.anchor)
            .field("secret", &self.secret)
            .field("shown", &self.shown)
            .field("read_only", &self.read_only)
            .field("cue", &self.cue)
            .field("picked", &self.picked)
            .finish()
    }
}

impl Drop for TextEdit {
    fn drop(&mut self) {
        if self.secret {
            self.text.zeroize();
        }
    }
}

/// What the last edit was, so a run of typing (or deleting) is one undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Edit {
    #[default]
    None,
    Typing,
    Deleting,
}

/// A text position an undo log can step over inserted text with.
pub(crate) trait Spot: Copy + Eq {
    /// Where `s` ends when it starts here.
    fn after(self, s: &str) -> Self;
}

impl Spot for usize {
    fn after(self, s: &str) -> usize {
        self + s.len()
    }
}

/// The text an undo log replays its ops on.
pub(crate) trait Doc<P> {
    fn put(&mut self, at: P, s: &str);
    /// Remove `s`, which starts at `at`.
    fn cut(&mut self, at: P, s: &str);
}

impl Doc<usize> for String {
    fn put(&mut self, at: usize, s: &str) {
        self.insert_str(at, s);
    }

    fn cut(&mut self, at: usize, s: &str) {
        self.replace_range(at..at + s.len(), "");
    }
}

/// One change to the text, holding only the text it put in or took out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Op<P> {
    Insert { at: P, text: String },
    Delete { at: P, text: String },
}

impl<P> Op<P> {
    fn text(&self) -> &str {
        match self {
            Op::Insert { text, .. } | Op::Delete { text, .. } => text,
        }
    }
}

/// One undo step: its ops in order, and the caret and anchor before the first. `id` names the
/// text after it ([`Undo::mark_saved`]).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Step<P> {
    id: u64,
    ops: Vec<Op<P>>,
    caret: P,
    anchor: P,
}

impl<P> Step<P> {
    fn bytes(&self) -> usize {
        self.ops.iter().map(|op| op.text().len()).sum()
    }
}

/// Most undo steps kept; the oldest go first.
const UNDO_STEPS: usize = 1000;
/// Most text the undo steps hold, in bytes. The newest step stays whatever its size.
const UNDO_BYTES: usize = 8 << 20;

/// Undo and redo for the single- and multi-line edits: a log of the [`Op`]s each step made, so a
/// step holds the text it changed and never a copy of the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Undo<P> {
    done: std::collections::VecDeque<Step<P>>,
    undone: Vec<Step<P>>,
    /// Text held by `done`, in bytes.
    bytes: usize,
    /// The caret and anchor a fresh step starts from, set by a checkpoint that begins one.
    fresh: Option<(P, P)>,
    pub last: Edit,
    /// The id of the text with no step done: 0, or the last step dropped for room.
    base: u64,
    next_id: u64,
    /// The id of the text last saved; None when no undo or redo reaches it.
    saved: Option<u64>,
}

impl<P> Default for Undo<P> {
    fn default() -> Self {
        Undo {
            done: Default::default(),
            undone: Vec::new(),
            bytes: 0,
            fresh: None,
            last: Edit::None,
            base: 0,
            next_id: 1,
            saved: Some(0),
        }
    }
}

impl<P: Spot> Undo<P> {
    /// Before an edit of `kind`: anything but a continued run of typing or deleting starts a
    /// new step, which opens with the next recorded op.
    pub fn checkpoint(&mut self, kind: Edit, caret: P, anchor: P) {
        if kind == Edit::None || kind != self.last || self.done.is_empty() {
            self.fresh = Some((caret, anchor));
        }
        self.last = kind;
    }

    /// Log an op the edit just made; a new edit drops whatever was undone.
    pub fn record(&mut self, op: Op<P>) {
        if op.text().is_empty() {
            return;
        }
        self.undone.clear();
        self.bytes += op.text().len();
        let saved = self.saved;
        let step = match (self.fresh.take(), self.done.back_mut()) {
            // The saved step stays as saved: what follows it is a step of its own.
            (None, Some(step)) if saved != Some(step.id) => step,
            (fresh, _) => {
                let (caret, anchor) = fresh.unwrap_or(match &op {
                    Op::Insert { at, .. } | Op::Delete { at, .. } => (*at, *at),
                });
                self.next_id += 1;
                self.done.push_back(Step {
                    id: self.next_id - 1,
                    ops: Vec::new(),
                    caret,
                    anchor,
                });
                self.done.back_mut().expect("just pushed")
            }
        };
        match (step.ops.last_mut(), op) {
            (Some(Op::Insert { at, text }), Op::Insert { at: next, text: t })
                if at.after(text) == next =>
            {
                text.push_str(&t);
            }
            (Some(Op::Delete { at, text }), Op::Delete { at: next, text: t })
                if next.after(&t) == *at =>
            {
                text.insert_str(0, &t);
                *at = next;
            }
            (Some(Op::Delete { at, text }), Op::Delete { at: next, text: t }) if next == *at => {
                text.push_str(&t);
            }
            (_, op) => step.ops.push(op),
        }
        while self.done.len() > 1 && (self.done.len() > UNDO_STEPS || self.bytes > UNDO_BYTES) {
            let old = self.done.pop_front().expect("more than one step");
            self.bytes -= old.bytes();
            self.base = old.id;
        }
    }

    fn now(&self) -> u64 {
        self.done.back().map_or(self.base, |s| s.id)
    }

    /// The text now is the saved one, which undo and redo find again.
    pub fn mark_saved(&mut self) {
        self.saved = Some(self.now());
    }

    /// No undo or redo reaches the saved text, as when the text was not loaded from the file.
    pub fn mark_unsaved(&mut self) {
        self.saved = None;
    }

    /// Whether the text differs from the one last marked saved.
    pub fn modified(&self) -> bool {
        self.saved != Some(self.now())
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// Ctrl+Z: take the last step back out of `doc`, returning the caret and anchor it started
    /// from; `None` with nothing to undo.
    pub fn undo(&mut self, doc: &mut impl Doc<P>) -> Option<(P, P)> {
        let step = self.done.pop_back()?;
        self.bytes -= step.bytes();
        for op in step.ops.iter().rev() {
            match op {
                Op::Insert { at, text } => doc.cut(*at, text),
                Op::Delete { at, text } => doc.put(*at, text),
            }
        }
        let back = (step.caret, step.anchor);
        self.undone.push(step);
        self.fresh = None;
        self.last = Edit::None;
        Some(back)
    }

    /// Ctrl+Y: make the last undone step again, returning where the caret ends up.
    pub fn redo(&mut self, doc: &mut impl Doc<P>) -> Option<P> {
        let step = self.undone.pop()?;
        let mut caret = step.caret;
        for op in &step.ops {
            caret = match op {
                Op::Insert { at, text } => {
                    doc.put(*at, text);
                    at.after(text)
                }
                Op::Delete { at, text } => {
                    doc.cut(*at, text);
                    *at
                }
            };
        }
        self.bytes += step.bytes();
        self.done.push_back(step);
        self.fresh = None;
        self.last = Edit::None;
        Some(caret)
    }

    /// Forget every step, zeroizing the text they held.
    pub fn clear(&mut self) {
        for step in self.done.iter_mut().chain(self.undone.iter_mut()) {
            for op in &mut step.ops {
                match op {
                    Op::Insert { text, .. } | Op::Delete { text, .. } => text.zeroize(),
                }
            }
        }
        let modified = self.modified();
        *self = Undo::default();
        if modified {
            self.mark_unsaved();
        }
    }

    #[cfg(test)]
    pub fn held(&self) -> (usize, usize) {
        (self.done.iter().map(|s| s.ops.len()).sum(), self.bytes)
    }
}

/// Cluster and word bounds for the edit keys and double clicks: a word is a run of letters and
/// digits, of punctuation or of white space.
pub mod words {
    use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

    /// The scalar before `i`, for Backspace, which takes a cluster apart one scalar at a time.
    pub fn prev_char(text: &str, i: usize) -> usize {
        text[..i].char_indices().last().map_or(0, |(j, _)| j)
    }

    pub fn next_char(text: &str, i: usize) -> usize {
        text[i..].chars().next().map_or(i, |c| i + c.len_utf8())
    }

    /// The grapheme cluster boundary before `i`, so the caret never rests inside a cluster.
    pub fn prev_cluster(text: &str, i: usize) -> usize {
        GraphemeCursor::new(i, text.len(), true)
            .prev_boundary(text, 0)
            .ok()
            .flatten()
            .unwrap_or(0)
    }

    pub fn next_cluster(text: &str, i: usize) -> usize {
        GraphemeCursor::new(i, text.len(), true)
            .next_boundary(text, 0)
            .ok()
            .flatten()
            .unwrap_or(text.len())
    }

    /// Whether `i` is a char boundary that no grapheme cluster straddles.
    pub fn is_cluster_boundary(text: &str, i: usize) -> bool {
        text.is_char_boundary(i)
            && !matches!(
                GraphemeCursor::new(i, text.len(), true).is_boundary(text, 0),
                Ok(false)
            )
    }

    /// `i` moved back to the start of the cluster it falls inside.
    pub fn cluster_floor(text: &str, i: usize) -> usize {
        let i = text.floor_char_boundary(i);
        match is_cluster_boundary(text, i) {
            false => prev_cluster(text, i),
            true => i,
        }
    }

    /// `i` moved on to the end of the cluster it falls inside.
    pub fn cluster_ceil(text: &str, i: usize) -> usize {
        let i = text.floor_char_boundary(i);
        match is_cluster_boundary(text, i) {
            false => next_cluster(text, i),
            true => i,
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Class {
        Space,
        Punct,
        Word,
    }

    /// A cluster's class by its first char; a word stops wherever the class changes.
    fn class(cluster: &str) -> Class {
        match cluster.chars().next() {
            Some(c) if c.is_whitespace() => Class::Space,
            Some(c) if c.is_alphanumeric() || c == '_' => Class::Word,
            _ => Class::Punct,
        }
    }

    /// The cluster ending at `i`: its start and class.
    fn before(text: &str, i: usize) -> Option<(usize, Class)> {
        text[..i]
            .grapheme_indices(true)
            .next_back()
            .map(|(j, g)| (j, class(g)))
    }

    /// The cluster starting at `i`: its end and class.
    fn after(text: &str, i: usize) -> Option<(usize, Class)> {
        text[i..]
            .graphemes(true)
            .next()
            .map(|g| (i + g.len(), class(g)))
    }

    fn back_over(text: &str, mut i: usize, k: Class) -> usize {
        while let Some((j, c)) = before(text, i)
            && c == k
        {
            i = j;
        }
        i
    }

    fn on_over(text: &str, mut i: usize, k: Class) -> usize {
        while let Some((j, c)) = after(text, i)
            && c == k
        {
            i = j;
        }
        i
    }

    /// The start of the run before `i`, over the white space in between.
    pub fn word_left(text: &str, i: usize) -> usize {
        let i = back_over(text, i, Class::Space);
        match before(text, i) {
            Some((_, k)) => back_over(text, i, k),
            None => i,
        }
    }

    /// The start of the next run after `i`'s, past the white space in between.
    pub fn word_right(text: &str, i: usize) -> usize {
        let i = match after(text, i) {
            Some((_, k)) if k != Class::Space => on_over(text, i, k),
            _ => i,
        };
        on_over(text, i, Class::Space)
    }

    /// The run of the clicked cluster's class, with the white space after it; past the end, the
    /// last cluster's.
    pub fn word_span_at(text: &str, index: usize) -> std::ops::Range<usize> {
        let index = cluster_floor(text, index.min(text.len()));
        let k = match after(text, index).or_else(|| before(text, index)) {
            Some((_, k)) => k,
            None => return index..index,
        };
        let a = back_over(text, index, k);
        let b = on_over(text, index, k);
        match k {
            Class::Space => a..b,
            _ => a..on_over(text, b, Class::Space),
        }
    }
}

/// What [`TextEdit::paste_cut`] did: whether the text changed, and whether the field's caps cut
/// the line short.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pasted {
    pub edited: bool,
    pub cut: bool,
}

/// What a key did to a [`TextEdit`] or a multi-line edit: a host redraws on anything but `Same`
/// and counts only `Edited` as a change to the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Took {
    /// The text changed (an undo step too).
    Edited,
    /// Only the caret, the selection or a multi-line edit's vertical goal moved.
    Moved,
    Same,
}

impl Took {
    pub fn edited(self) -> bool {
        self == Took::Edited
    }

    /// Anything to redraw: an edit or a move.
    pub fn changed(self) -> bool {
        self != Took::Same
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditKey {
    Insert(String),
    Backspace {
        word: bool,
    },
    Delete {
        word: bool,
    },
    Left {
        select: bool,
        word: bool,
    },
    Right {
        select: bool,
        word: bool,
    },
    Home {
        select: bool,
    },
    End {
        select: bool,
    },
    SelectAll,
    /// Ctrl+C / X / V. The model only deletes on Cut; the view moves text through the seat's clipboard.
    Copy,
    Cut,
    Paste,
    Undo,
    /// Ctrl+Y or Ctrl+Shift+Z: make the last undone step again.
    Redo,
    /// An input method's delete: `before` bytes just before the selection and `after` just after it (text-input-v3 counts bytes).
    DeleteSurrounding {
        before: usize,
        after: usize,
    },
}

impl EditKey {
    /// The key changes the text (Paste only through the [`EditKey::Insert`] its text arrives as).
    pub fn edits(&self) -> bool {
        matches!(
            self,
            EditKey::Insert(_)
                | EditKey::Backspace { .. }
                | EditKey::Delete { .. }
                | EditKey::Cut
                | EditKey::Undo
                | EditKey::Redo
                | EditKey::DeleteSurrounding { .. }
        )
    }
}

/// Whether an edit has keyboard focus and, if so, which half of the blink its caret is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Caret {
    #[default]
    Unfocused,
    Hidden,
    Shown,
    /// Read-only text the user may select: draws its selection like a focused edit, but has no
    /// caret, takes no preedit and reports no [`TextSpot`], so the input method stays on the field
    /// that has the focus.
    Inert,
}

impl Caret {
    pub fn new(focused: bool, shown: bool) -> Caret {
        match (focused, shown) {
            (false, _) => Caret::Unfocused,
            (true, false) => Caret::Hidden,
            (true, true) => Caret::Shown,
        }
    }

    pub fn focused(self) -> bool {
        matches!(self, Caret::Hidden | Caret::Shown)
    }

    /// Whether the selection draws: a focused edit's, or an [`Caret::Inert`] one's.
    pub fn shows_selection(self) -> bool {
        self != Caret::Unfocused
    }

    pub fn shown(self) -> bool {
        self == Caret::Shown
    }
}

/// Text an input method is composing: drawn underlined at the focused edit's caret, not part of the text until committed. `cursor` is the caret's byte offset in it (`None` hides the caret).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preedit {
    pub text: String,
    pub cursor: Option<usize>,
}

impl Preedit {
    /// A preedit of `text` with the caret at `end`, from text-input-v3's `begin..end`: a range is not drawn, only its end. A `begin` that is negative, past the end or inside a char hides the caret; a bad `end` puts it at `begin`.
    pub fn new(text: String, begin: i32, end: i32) -> Option<Preedit> {
        if text.is_empty() {
            return None;
        }
        let at = |i: i32| {
            usize::try_from(i)
                .ok()
                .filter(|&c| text.is_char_boundary(c))
        };
        let cursor = at(begin).map(|b| at(end).filter(|&e| e >= b).unwrap_or(b));
        Some(Preedit { text, cursor })
    }

    /// `text` with the preedit put in at byte `at`: the string to show, the preedit's byte range, and the caret's offset in the string.
    pub fn splice(&self, text: &str, at: usize) -> (String, std::ops::Range<usize>, usize) {
        let at = text.floor_char_boundary(at);
        let mut shown = String::with_capacity(text.len() + self.text.len());
        shown.push_str(&text[..at]);
        shown.push_str(&self.text);
        shown.push_str(&text[at..]);
        let run = at..at + self.text.len();
        (shown, run, at + self.cursor.unwrap_or(self.text.len()))
    }

    /// `own` with the preedit put in at its caret, for a single-line painter: the edit to draw (nothing selected), the preedit's byte range, and whether the caret bar shows.
    pub fn compose(&self, own: &TextEdit) -> (TextEdit, std::ops::Range<usize>, bool) {
        let (t, run, caret) = self.splice(&own.text, own.caret());
        let mut e = TextEdit::new(t, false);
        e.set_selection(caret, caret);
        (e, run, self.cursor.is_some())
    }

    /// The line, `thick` px and as far under `baseline`, that marks the preedit between the pens
    /// of its two ends, in either order.
    pub fn underline(a: i32, b: i32, baseline: i32, thick: i32) -> crate::raster::Rect {
        crate::raster::Rect::new(a.min(b), baseline + thick, (a - b).abs(), thick)
    }
}

/// Most surrounding text an input method takes, in bytes: what fits in one Wayland message.
pub const SURROUNDING_MAX: usize = 4000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Surrounding {
    pub text: String,
    pub cursor: usize,
    pub anchor: usize,
}

impl Surrounding {
    /// The part of `text` around `cursor` that fits in [`SURROUNDING_MAX`]: the whole selection when it fits, else the cursor alone. A cursor or anchor inside a grapheme cluster moves to its start.
    /// Each NUL becomes a space, byte for byte, since a Wayland string cannot hold one.
    pub fn around(text: &str, cursor: usize, anchor: usize) -> Surrounding {
        let cursor = words::cluster_floor(text, cursor);
        let anchor = words::cluster_floor(text, anchor);
        let (lo, hi) = (cursor.min(anchor), cursor.max(anchor));
        let anchor = if hi - lo <= SURROUNDING_MAX {
            anchor
        } else {
            cursor
        };
        let (lo, hi) = (cursor.min(anchor), cursor.max(anchor));
        // The room past the selection goes half to each side; a side short of text gives the rest to the other.
        let spare = SURROUNDING_MAX - (hi - lo);
        let right = (text.len() - hi).min(spare - (spare / 2).min(lo));
        let left = spare - right;
        let start = text.ceil_char_boundary(lo.saturating_sub(left));
        let end = text.floor_char_boundary(hi + right);
        Surrounding {
            text: text[start..end].replace('\0', " "),
            cursor: cursor - start,
            anchor: anchor - start,
        }
    }
}

/// What an input method needs from the focused edit, reported as the control draws (see [`crate::raster::Canvas::report_spot`]). Rects are in the canvas' logical px.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSpot {
    pub field: crate::raster::Rect,
    /// What tells the field from the next one: `field`, or for a box sized by its text a rect
    /// that stays as the text grows.
    pub home: crate::raster::Rect,
    pub caret: crate::raster::Rect,
    /// `None` for a secret field, which never hands its text out.
    pub surrounding: Option<Surrounding>,
    pub secret: bool,
    /// The field refuses edits: no input method turns on over it.
    pub read_only: bool,
    pub multiline: bool,
    /// The edit has a step to undo, for its edit menu's Undo.
    pub can_undo: bool,
    /// The edit has an undone step to make again, for its edit menu's Redo.
    pub can_redo: bool,
    pub selected: bool,
    /// A digits-only field (a spin box): no input method turns on over it, so its keys type
    /// the digits themselves.
    pub digits: bool,
}

impl TextSpot {
    /// Both are the same field, whatever changed in it.
    pub fn same_field(&self, other: &TextSpot) -> bool {
        (self.home, self.secret, self.multiline) == (other.home, other.secret, other.multiline)
    }
}

impl TextSpot {
    pub fn offset(mut self, dx: i32, dy: i32) -> TextSpot {
        self.field.x += dx;
        self.field.y += dy;
        self.home.x += dx;
        self.home.y += dy;
        self.caret.x += dx;
        self.caret.y += dy;
        self
    }
}

impl TextEdit {
    /// `text` with the caret at its end; all selected when `select`.
    pub fn new(text: impl Into<String>, select: bool) -> TextEdit {
        let text = text.into();
        let end = text.len();
        TextEdit {
            anchor: if select { 0 } else { end },
            caret: end,
            text,
            undo: Undo::default(),
            secret: false,
            shown: false,
            read_only: false,
            cue: String::new(),
            limit: None,
            picked: false,
        }
    }

    /// A rename box holding `name`: all of it selected when `whole`, else its stem as
    /// `Path::file_stem` has it (a leading dot is part of the stem: `.bashrc` has no extension).
    pub fn rename(name: &str, whole: bool) -> TextEdit {
        let mut ed = TextEdit::new(name, true);
        if whole {
            return ed;
        }
        let stem = std::path::Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(name);
        if !stem.is_empty() && stem.len() < name.len() {
            ed.set_selection(0, stem.len());
        }
        ed
    }

    pub fn secret() -> TextEdit {
        TextEdit {
            text: String::with_capacity(SECRET_CAPACITY),
            caret: 0,
            anchor: 0,
            undo: Undo::default(),
            secret: true,
            shown: false,
            read_only: false,
            cue: String::new(),
            limit: None,
            picked: false,
        }
    }

    /// Typing and pastes stop at `limit` (and at [`MAX_LEN`] bytes), on a char boundary.
    pub fn set_limit(&mut self, limit: Limit) {
        self.limit = Some(limit);
    }

    /// Whether `s` typed or pasted over the selection goes in whole under the caps.
    pub fn fits(&self, s: &str) -> bool {
        self.room_for(s, self.selection()) == s.len()
    }

    /// The most bytes the field holds: a UTF-16 unit is at most three bytes.
    fn max_len(&self) -> usize {
        match self.limit {
            None => MAX_LEN,
            Some(Limit::Bytes(n)) => n.min(MAX_LEN),
            Some(Limit::Utf16(n)) => n.saturating_mul(3).min(MAX_LEN),
        }
    }

    /// How many bytes of `s` fit in place of `sel` under the caps.
    fn room_for(&self, s: &str, sel: std::ops::Range<usize>) -> usize {
        let kept = self.text.len() - sel.len();
        let cut = s.floor_char_boundary(self.max_len().saturating_sub(kept));
        let Some(limit @ Limit::Utf16(n)) = self.limit else {
            return cut;
        };
        let used = limit.count(&self.text[..sel.start]) + limit.count(&self.text[sel.end..]);
        let mut room = n.saturating_sub(used);
        for (i, c) in s[..cut].char_indices() {
            let Some(left) = room.checked_sub(c.len_utf16()) else {
                return i;
            };
            room = left;
        }
        cut
    }

    pub fn is_secret(&self) -> bool {
        self.secret
    }

    /// A secret field draws its value in place of bullets while `on`. It stays secret otherwise:
    /// no undo, no copy, its access value and input method still see only bullets.
    pub fn set_shown(&mut self, on: bool) {
        self.shown = on;
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// Whether the field draws bullets ([`TextEdit::masked`]) in place of its value.
    pub fn is_masked(&self) -> bool {
        self.secret && !self.shown
    }

    pub fn set_read_only(&mut self, on: bool) {
        self.read_only = on;
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Greyed text the field shows while it is empty; it is never part of the value.
    pub fn cue(&self) -> &str {
        &self.cue
    }

    pub fn set_cue(&mut self, cue: impl Into<String>) {
        self.cue = cue.into();
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn anchor(&self) -> usize {
        self.anchor
    }

    /// Select `anchor..caret`, widened out to whole grapheme clusters; a bare caret inside a
    /// cluster moves to its start.
    pub fn set_selection(&mut self, anchor: usize, caret: usize) {
        let text = &self.text;
        let snap = |i: usize, far: bool| match far {
            true => words::cluster_ceil(text, i),
            false => words::cluster_floor(text, i),
        };
        (self.anchor, self.caret) = (snap(anchor, anchor > caret), snap(caret, caret > anchor));
        self.picked = false;
    }

    fn checkpoint(&mut self, kind: Edit) {
        if !self.secret {
            self.undo.checkpoint(kind, self.caret, self.anchor);
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Puts in `text` from outside and forgets the undo log; the caret and anchor stay, clamped
    /// into the new text.
    pub fn set_text(&mut self, text: impl Into<String>) {
        if self.secret {
            self.text.zeroize();
        }
        self.text = text.into();
        self.undo.clear();
        let len = self.text.len();
        self.set_selection(self.anchor.min(len), self.caret.min(len));
    }

    /// Replaces `range` with `s` as one undo step of its own, the caret after it.
    pub fn replace_range(&mut self, range: std::ops::Range<usize>, s: impl Into<String>) -> Took {
        self.set_selection(range.start, range.end);
        self.undo.last = Edit::None;
        let took = self.key(EditKey::Insert(s.into()));
        self.undo.last = Edit::None;
        took
    }

    /// Puts `tail` in place of the text from `at` without logging it: a shown completion, which
    /// [`crate::completion::Inline`] takes off before any key reaches the edit.
    pub(crate) fn set_tail(&mut self, at: usize, tail: &str) {
        self.text.truncate(at);
        self.text.push_str(tail);
        let len = self.text.len();
        self.set_selection(self.anchor.min(len), self.caret.min(len));
    }

    pub fn set_selected(&mut self, text: impl Into<String>) {
        self.set_text(text);
        self.select_all();
    }

    /// Zeroize the text and undo log in place and leave the field empty. The buffer is kept, so a secret field's reservation outlives a retry.
    pub fn wipe(&mut self) {
        self.text.zeroize();
        self.undo.clear();
        self.caret = 0;
        self.anchor = 0;
    }

    pub fn selection(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    /// This edit as a field without the focus draws it: the selection hidden until the focus
    /// comes back, the caret where it was.
    pub fn unfocused(&self) -> std::borrow::Cow<'_, TextEdit> {
        if !self.has_selection() {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut e = self.clone();
        e.anchor = e.caret;
        std::borrow::Cow::Owned(e)
    }

    pub fn can_undo(&self) -> bool {
        self.undo.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.undo.can_redo()
    }

    /// A right press at byte `index`: inside the selection it stays for the edit menu to act
    /// on, anywhere else the caret moves there.
    pub fn press_for_menu(&mut self, index: usize) -> bool {
        let sel = self.selection();
        if self.has_selection() && (sel.start..=sel.end).contains(&index) {
            return false;
        }
        self.place(index, false)
    }

    pub fn all_selected(&self) -> bool {
        !self.text.is_empty() && self.selection() == (0..self.text.len())
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
        self.picked = false;
    }

    pub fn key(&mut self, key: EditKey) -> Took {
        if self.read_only && key.edits() {
            if let EditKey::Insert(mut s) = key {
                s.zeroize();
            }
            return Took::Same;
        }
        let (caret, anchor) = (self.caret, self.anchor);
        // Set by every arm that changes the text. Nothing here clones the edit, so a secret field's text is never copied.
        let mut edited = false;
        match key {
            EditKey::Insert(mut s) => {
                let sel = self.selection();
                s.truncate(self.room_for(&s, sel.clone()));
                if !s.is_empty() || !sel.is_empty() {
                    // A paste or replacing insert is its own undo step, but typed chars run together with the typing after them.
                    let mut chars = s.chars();
                    let single = chars.next().is_some() && chars.next().is_none();
                    if single && sel.is_empty() {
                        self.checkpoint(Edit::Typing);
                    } else {
                        self.checkpoint(Edit::None);
                    }
                    self.replace(sel.clone(), &s);
                    self.caret = sel.start + s.len();
                    self.anchor = self.caret;
                    if single {
                        self.undo.last = Edit::Typing;
                    }
                    edited = true;
                }
                if self.secret {
                    s.zeroize();
                }
            }
            EditKey::Backspace { word } => {
                if self.has_selection() {
                    self.checkpoint(Edit::None);
                    self.delete_selection();
                    edited = true;
                } else if self.caret > 0 {
                    self.checkpoint(Edit::Deleting);
                    let from = if word {
                        self.word_left()
                    } else {
                        words::prev_char(&self.text, self.caret)
                    };
                    self.replace(from..self.caret, "");
                    self.caret = from;
                    self.anchor = from;
                    edited = true;
                }
            }
            EditKey::Delete { word } => {
                if self.has_selection() {
                    self.checkpoint(Edit::None);
                    self.delete_selection();
                    edited = true;
                } else if self.caret < self.text.len() {
                    self.checkpoint(Edit::Deleting);
                    let to = if word {
                        self.word_right()
                    } else {
                        words::next_cluster(&self.text, self.caret)
                    };
                    self.replace(self.caret..to, "");
                    self.anchor = self.caret;
                    edited = true;
                }
            }
            EditKey::Left { select, word } => {
                let to = if word {
                    self.word_left()
                } else if self.has_selection() && !select {
                    self.selection().start
                } else {
                    words::prev_cluster(&self.text, self.caret)
                };
                self.move_to(to, select);
            }
            EditKey::Right { select, word } => {
                let to = if word {
                    self.word_right()
                } else if self.has_selection() && !select {
                    self.selection().end
                } else {
                    words::next_cluster(&self.text, self.caret)
                };
                self.move_to(to, select);
            }
            EditKey::Home { select } => self.move_to(0, select),
            EditKey::End { select } => self.move_to(self.text.len(), select),
            EditKey::SelectAll => self.select_all(),
            // A secret's text never reaches the clipboard, so a cut would only lose it: it does nothing, as Copy does.
            EditKey::Cut => {
                if self.has_selection() && !self.secret {
                    self.checkpoint(Edit::None);
                    self.delete_selection();
                    edited = true;
                }
            }
            EditKey::Copy | EditKey::Paste => {}
            EditKey::Undo => {
                self.picked = false;
                if let Some((caret, anchor)) = self.undo.undo(&mut self.text) {
                    self.caret = self.text.floor_char_boundary(caret);
                    self.anchor = self.text.floor_char_boundary(anchor);
                    edited = true;
                }
            }
            EditKey::Redo => {
                self.picked = false;
                if let Some(caret) = self.undo.redo(&mut self.text) {
                    self.caret = self.text.floor_char_boundary(caret);
                    self.anchor = self.caret;
                    edited = true;
                }
            }
            EditKey::DeleteSurrounding { before, after } => {
                let sel = self.selection();
                let from = self
                    .text
                    .floor_char_boundary(sel.start.saturating_sub(before));
                let to = self
                    .text
                    .ceil_char_boundary(sel.end.saturating_add(after).min(self.text.len()));
                if (from, to) != (sel.start, sel.end) {
                    self.checkpoint(Edit::None);
                    self.replace(sel.end..to, "");
                    self.replace(from..sel.start, "");
                    self.caret -= sel.start - from;
                    self.anchor -= sel.start - from;
                    edited = true;
                }
            }
        }
        if edited {
            Took::Edited
        } else {
            self.undo.last = Edit::None;
            if (self.caret, self.anchor) != (caret, anchor) {
                Took::Moved
            } else {
                Took::Same
            }
        }
    }

    // Behind bullets the whole text is one word: a stop would show where its words end.
    fn word_left(&self) -> usize {
        match self.is_masked() {
            true => 0,
            false => words::word_left(&self.text, self.caret),
        }
    }

    fn word_right(&self) -> usize {
        match self.is_masked() {
            true => self.text.len(),
            false => words::word_right(&self.text, self.caret),
        }
    }

    pub fn select_word_at(&mut self, index: usize) {
        let span = match self.is_masked() {
            true => 0..self.text.len(),
            false => words::word_span_at(&self.text, index),
        };
        self.anchor = span.start;
        self.caret = span.end;
        self.undo.last = Edit::None;
        self.picked = true;
    }

    /// The text of a pick by the pointer or Shift, once it settles: the host calls this on the
    /// button's release and on Shift's, and offers the text as the primary selection. A drag's
    /// steps and a held key's repeats offer it once. None for a secret field or no selection.
    pub fn settle_pick(&mut self) -> Option<String> {
        let picked = std::mem::take(&mut self.picked);
        (picked && self.has_selection() && !self.secret).then(|| self.selected_text().to_string())
    }

    /// A middle press at byte `index`: the caret moves there for the primary selection's text,
    /// which the host pastes when it lands. False on a read-only field, which takes no paste.
    pub fn press_middle(&mut self, index: usize) -> bool {
        if self.read_only {
            return false;
        }
        self.place(index, false);
        true
    }

    pub fn spot(&self, field: crate::raster::Rect, caret: crate::raster::Rect) -> TextSpot {
        TextSpot {
            field,
            home: field,
            caret,
            surrounding: (!self.secret)
                .then(|| Surrounding::around(&self.text, self.caret, self.anchor)),
            secret: self.secret,
            read_only: self.read_only,
            multiline: false,
            can_undo: self.can_undo(),
            can_redo: self.can_redo(),
            selected: self.has_selection(),
            digits: false,
        }
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    /// A press or a drag: what is typed next is an undo step of its own.
    pub fn place(&mut self, index: usize, extend: bool) -> bool {
        let (caret, anchor) = (self.caret, self.anchor);
        self.undo.last = Edit::None;
        let index = words::cluster_floor(&self.text, index);
        self.move_to(index, extend);
        (self.caret, self.anchor) != (caret, anchor)
    }

    /// Paste: the first line of clipboard text that fits in the field's cap, replacing the selection. Control chars and chars in `banned` are dropped. A password goes to PAM a line at a time, so a stray line break must never reach it.
    pub fn paste(&mut self, text: &str, banned: &[char]) -> bool {
        self.paste_cut(text, banned).edited
    }

    /// [`TextEdit::paste`], telling also whether the caps cut the line short.
    pub fn paste_cut(&mut self, text: &str, banned: &[char]) -> Pasted {
        let kept = |c: &char| !c.is_control() && !banned.contains(c);
        let first = text.split(['\r', '\n']).next().unwrap_or("");
        let end = first.floor_char_boundary(self.max_len());
        let over = first[end..].chars().any(|c| kept(&c));
        // Sized up front: a collect would grow through smaller buffers, each freed with a prefix of the line in it.
        let mut line = String::with_capacity(end);
        line.extend(first[..end].chars().filter(kept));
        let cut = over || !self.fits(&line);
        if line.is_empty() {
            return Pasted { edited: false, cut };
        }
        let edited = self.key(EditKey::Insert(line)).edited();
        Pasted { edited, cut }
    }

    /// A drop, taken as [`TextEdit::paste`] takes it, put in at byte `at` and selected; the selection there was is let go.
    /// Paths get a space on each side that touches a non-space char, which stays unselected.
    pub fn drop_text(&mut self, at: usize, line: &DropLine) -> bool {
        let at = words::cluster_floor(&self.text, at);
        let text = line.text();
        let (lead, trail) = match line {
            DropLine::Paths(p) if !p.is_empty() => {
                let apart = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace());
                (
                    apart(self.text[..at].chars().next_back()),
                    apart(self.text[at..].chars().next()),
                )
            }
            _ => (false, false),
        };
        let (caret, anchor) = (self.caret, self.anchor);
        (self.caret, self.anchor) = (at, at);
        self.undo.last = Edit::None;
        let padded;
        let text = match (lead, trail) {
            (false, false) => text,
            _ => {
                padded = format!(
                    "{}{text}{}",
                    if lead { " " } else { "" },
                    if trail { " " } else { "" }
                );
                padded.as_str()
            }
        };
        if !self.paste(text, &[]) {
            (self.caret, self.anchor) = (caret, anchor);
            return false;
        }
        self.anchor = (at + usize::from(lead)).min(self.caret);
        if trail && self.caret > self.anchor && self.text[..self.caret].ends_with(' ') {
            self.caret -= 1;
        }
        true
    }

    /// [`TextEdit::splice`], logged for undo unless the field is secret.
    fn replace(&mut self, range: std::ops::Range<usize>, s: &str) {
        if !self.secret {
            let at = range.start;
            self.undo.record(Op::Delete {
                at,
                text: self.text[range.clone()].to_string(),
            });
            self.undo.record(Op::Insert {
                at,
                text: s.to_string(),
            });
        }
        self.splice(range, s);
    }

    /// `replace_range`, except that a secret field outgrowing its buffer moves to a bigger one by hand and zeroizes the old.
    fn splice(&mut self, range: std::ops::Range<usize>, s: &str) {
        let need = self.text.len() - range.len() + s.len();
        if self.secret && need > self.text.capacity() {
            let mut grown = String::with_capacity(need.max(2 * self.text.capacity()));
            grown.push_str(&self.text);
            std::mem::replace(&mut self.text, grown).zeroize();
        }
        self.text.replace_range(range, s);
    }

    fn delete_selection(&mut self) {
        let sel = self.selection();
        self.replace(sel.clone(), "");
        self.caret = sel.start;
        self.anchor = sel.start;
    }

    fn move_to(&mut self, to: usize, select: bool) {
        self.caret = to;
        self.picked = select;
        if !select {
            self.anchor = to;
        }
    }
}

/// X keysym values the edit keys are recognised by; hosts pass whatever their keyboard stack reports.
pub mod keysym {
    pub const SPACE: u32 = 0x0020;
    pub const BACKSPACE: u32 = 0xff08;
    pub const TAB: u32 = 0xff09;
    pub const RETURN: u32 = 0xff0d;
    pub const ESCAPE: u32 = 0xff1b;
    pub const INSERT: u32 = 0xff63;
    pub const DELETE: u32 = 0xffff;
    pub const KP_INSERT: u32 = 0xff9e;
    pub const KP_DELETE: u32 = 0xff9f;
    pub const KP_ENTER: u32 = 0xff8d;
    pub const LEFT: u32 = 0xff51;
    pub const UP: u32 = 0xff52;
    pub const RIGHT: u32 = 0xff53;
    pub const DOWN: u32 = 0xff54;
    pub const PAGE_UP: u32 = 0xff55;
    pub const PAGE_DOWN: u32 = 0xff56;
    pub const HOME: u32 = 0xff50;
    pub const END: u32 = 0xff57;
    pub const KP_LEFT: u32 = 0xff96;
    pub const KP_UP: u32 = 0xff97;
    pub const KP_RIGHT: u32 = 0xff98;
    pub const KP_DOWN: u32 = 0xff99;
    pub const KP_PAGE_UP: u32 = 0xff9a;
    pub const KP_PAGE_DOWN: u32 = 0xff9b;
    pub const KP_HOME: u32 = 0xff95;
    pub const KP_END: u32 = 0xff9c;
    pub const F1: u32 = 0xffbe;
    pub const F2: u32 = 0xffbf;
    pub const F3: u32 = 0xffc0;
    pub const F4: u32 = 0xffc1;
    pub const F5: u32 = 0xffc2;
    pub const F6: u32 = 0xffc3;
    pub const F10: u32 = 0xffc7;
    pub const F11: u32 = 0xffc8;
    pub const MENU: u32 = 0xff67;
    pub const SHIFT_L: u32 = 0xffe1;
    pub const SHIFT_R: u32 = 0xffe2;

    /// Either Shift key: letting it go settles a pick ([`super::TextEdit::settle_pick`]).
    pub fn is_shift(sym: u32) -> bool {
        matches!(sym, SHIFT_L | SHIFT_R)
    }
    pub const CONTROL_L: u32 = 0xffe3;
    pub const CONTROL_R: u32 = 0xffe4;
    pub const KP_ADD: u32 = 0xffab;
    pub const KP_SUBTRACT: u32 = 0xffad;
    pub const KP_0: u32 = 0xffb0;
    pub const ALT_L: u32 = 0xffe9;
    pub const ALT_R: u32 = 0xffea;
    /// A seat sends Shift+Tab as this keysym rather than Tab with Shift.
    pub const ISO_LEFT_TAB: u32 = 0xfe20;
}

/// The editing key a press stands for, modifiers folded in; printable input is an insert. None for
/// keys an edit has no use for.
pub fn key_for(sym: u32, ctrl: bool, shift: bool, utf8: Option<&str>) -> Option<EditKey> {
    use keysym::*;
    let (select, word) = (shift, ctrl);
    let lower = if (0x41..=0x5a).contains(&sym) {
        sym + 0x20
    } else {
        sym
    };
    let special = match sym {
        BACKSPACE => Some(EditKey::Backspace { word }),
        INSERT | KP_INSERT => match (ctrl, shift) {
            (false, true) => Some(EditKey::Paste),
            (true, false) => Some(EditKey::Copy),
            _ => None,
        },
        DELETE | KP_DELETE if shift && !ctrl => Some(EditKey::Cut),
        DELETE | KP_DELETE => Some(EditKey::Delete { word }),
        LEFT | KP_LEFT => Some(EditKey::Left { select, word }),
        RIGHT | KP_RIGHT => Some(EditKey::Right { select, word }),
        HOME | KP_HOME => Some(EditKey::Home { select }),
        END | KP_END => Some(EditKey::End { select }),
        _ if ctrl => match lower {
            0x61 => Some(EditKey::SelectAll),
            0x63 => Some(EditKey::Copy),
            0x78 => Some(EditKey::Cut),
            0x76 => Some(EditKey::Paste),
            0x79 => Some(EditKey::Redo),
            0x7a if shift => Some(EditKey::Redo),
            0x7a => Some(EditKey::Undo),
            _ => None,
        },
        _ => None,
    };
    if special.is_some() || ctrl {
        return special;
    }
    let s = utf8?;
    if s.is_empty() || s.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(EditKey::Insert(s.to_string()))
}

/// The left button in a text field: a press places the caret, with Shift extends the selection to
/// it, a double click takes the word, and a drag from a single press sweeps a selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldPress {
    clicks: DoubleClick<()>,
    sweeping: bool,
}

impl FieldPress {
    /// A left press on byte `at` of `edit`.
    pub fn press(&mut self, edit: &mut TextEdit, at: usize, click: Click, shift: bool) {
        let double = self.clicks.press((), click);
        if double {
            edit.select_word_at(at);
        } else {
            edit.place(at, shift);
        }
        self.sweeping = !double;
    }

    /// The pointer moved to byte `at` of `edit`; `true` when a sweep moved the selection.
    pub fn motion(&self, edit: &mut TextEdit, at: usize) -> bool {
        self.sweeping && edit.place(at, true)
    }

    pub fn release(&mut self) {
        self.sweeping = false;
    }

    /// The button is down on a sweep.
    pub fn holding(&self) -> bool {
        self.sweeping
    }
}

/// Byte index of the leftmost visible character so the caret stays inside a field `inner_w` px wide: [`first_visible_at`] the caret.
pub fn edit_first_visible(
    text: &crate::text::TextRenderer,
    edit: &TextEdit,
    inner_w: i32,
    px: u32,
    first: usize,
) -> usize {
    first_visible_at(text, &edit.text, edit.caret(), inner_w, px, first)
}

/// Byte index of the leftmost visible cluster so byte `at` of `s` stays inside a field `inner_w` px
/// wide. Each walk stops once past `inner_w`; bidi text lays out whole ([`field_pen`]).
pub fn first_visible_at(
    text: &crate::text::TextRenderer,
    s: &str,
    at: usize,
    inner_w: i32,
    px: u32,
    first: usize,
) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    if text.bidi(s) {
        return bidi_first_visible(text, s, at, inner_w, px, first);
    }
    let text = text.lang_of(s);
    let width = |cluster| text.measure(cluster, false, px);
    let at = s.floor_char_boundary(at);
    let mut first = words::cluster_floor(s, first.min(at));
    let mut used = 0;
    let mut start = at;
    for (i, cluster) in s[first..at].grapheme_indices(true).rev() {
        used += width(cluster);
        if used > inner_w {
            break;
        }
        start = first + i;
    }
    first = words::cluster_floor(s, start);
    let mut tail = 0;
    for cluster in s[first..].graphemes(true) {
        tail += width(cluster);
        if tail > inner_w {
            return first;
        }
    }
    for (i, cluster) in s[..first].grapheme_indices(true).rev() {
        tail += width(cluster);
        if tail > inner_w {
            break;
        }
        first = i;
    }
    first
}

/// [`first_visible_at`] for bidi text: the piece boundary whose advances before it, as a scroll in
/// px, keep the caret before byte `at` inside the field and leave no room past the text's end.
fn bidi_first_visible(
    text: &crate::text::TextRenderer,
    s: &str,
    at: usize,
    inner_w: i32,
    px: u32,
    first: usize,
) -> usize {
    let caret = text.pen_at(s, s.floor_char_boundary(at), false, px);
    let scroll = text.prefix_widths(s, false, px);
    let x = scroll.last().map_or(0, |&(_, x)| x);
    let k = scroll.partition_point(|&(b, _)| b < first.min(s.len()));
    let k = if caret < scroll[k].1 {
        scroll.partition_point(|&(_, x)| x <= caret) - 1
    } else if caret > scroll[k].1 + inner_w {
        scroll.partition_point(|&(_, x)| x < caret - inner_w)
    } else {
        k
    };
    let fill = scroll.partition_point(|&(_, at)| at < x - inner_w);
    scroll[k.min(fill)].0
}

/// The logical x the text of field `s` scrolled to byte `first` draws from, a field's pen at 0:
/// past the text before `first`, or for bidi text laid out whole, left by its advances.
pub fn field_pen(text: &crate::text::TextRenderer, s: &str, first: usize, px: u32) -> i32 {
    match text.bidi(s) {
        true => -text.measure_to(s, first, false, px),
        false => 0,
    }
}

/// The text field `s` scrolled to byte `first` draws, in `s`'s language, and the byte it starts
/// at: where the cluster `first` falls in starts, or 0 for bidi text ([`field_pen`]).
pub fn field_shown<'s>(
    text: &crate::text::TextRenderer,
    s: &'s str,
    first: usize,
) -> (crate::text::Cut<'s>, usize) {
    let from = match text.bidi(s) {
        true => 0,
        false => words::cluster_floor(s, first),
    };
    let cut = crate::text::Cut {
        text: s[from..].into(),
        lang: text.lang_for(s),
    };
    (cut, from)
}

/// Byte index in field text `s` scrolled to byte `first` nearest `x` px from the field's pen, as [`index_at`] reads the text the field draws.
pub fn field_index_at(
    text: &crate::text::TextRenderer,
    s: &str,
    first: usize,
    x: i32,
    px: u32,
) -> usize {
    let (shown, from) = field_shown(text, s, first);
    let x = x - field_pen(text, s, first, px);
    from + index_at(text.pinned(shown.lang), &shown.text, x, px)
}

/// The scroll offset one character on for a drag resting `x` px into a field `inner_w` px wide that shows `s` from byte `first`, None when it stays: back a character in the `band` px at the left (or left of the field) while text is hidden there, on one in the band at the right while text runs past it. The host calls it on a tick while the drag rests.
pub fn drag_scroll(
    text: &crate::text::TextRenderer,
    s: &str,
    first: usize,
    inner_w: i32,
    band: i32,
    x: i32,
    px: u32,
) -> Option<usize> {
    let first = words::cluster_floor(s, first);
    if x < band {
        return (first > 0).then(|| words::prev_cluster(s, first));
    }
    if x >= inner_w - band && text.lang_of(s).measure(&s[first..], false, px) > inner_w {
        return Some(words::next_cluster(s, first));
    }
    None
}

/// What a drag drops on a field: text as it came, or a line of paths ([`paths_line`]) kept
/// apart from the text around the drop point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropLine {
    Text(String),
    Paths(String),
}

impl DropLine {
    pub fn text(&self) -> &str {
        match self {
            DropLine::Text(t) | DropLine::Paths(t) => t,
        }
    }
}

/// Dropped paths as one line for a field: space-separated, a path holding a space or a character
/// a shell reads specially in single quotes.
pub fn paths_line<P: AsRef<std::path::Path>>(paths: &[P]) -> String {
    let plain = |c: char| c.is_alphanumeric() || "/._-+,:@%=~".contains(c);
    paths
        .iter()
        .map(|p| {
            let p = p.as_ref().to_string_lossy();
            if !p.is_empty() && p.chars().all(plain) {
                p.into_owned()
            } else {
                format!("'{}'", p.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Byte index in `s` nearest to `x` px: the grapheme cluster boundary whose caret stands closest, so a click on a cluster's right half lands after it in left-to-right text; ties go earlier. Without right-to-left text the walk stops at the first prefix reaching `x`.
pub fn index_at(text: &crate::text::TextRenderer, s: &str, x: i32, px: u32) -> usize {
    index_at_weight(text, s, x, false, px)
}

/// [`index_at`] for text drawn bold when `bold`.
pub fn index_at_weight(
    text: &crate::text::TextRenderer,
    s: &str,
    x: i32,
    bold: bool,
    px: u32,
) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    if text.bidi(s) {
        let ends = s.grapheme_indices(true).map(|(i, c)| i + c.len());
        let at: Vec<usize> = std::iter::once(0).chain(ends).collect();
        let pens = text.pens_at(s, &at, bold, px);
        let nearest = (0..at.len()).min_by_key(|&k| (pens[k] - x).abs());
        return nearest.map_or(0, |k| at[k]);
    }
    let mut best = (0usize, x.abs());
    let mut pen = 0;
    for (i, cluster) in s.grapheme_indices(true) {
        if pen >= x {
            break;
        }
        pen += text.measure(cluster, bold, px);
        let d = (pen - x).abs();
        if d < best.1 {
            best = (i + cluster.len(), d);
        }
    }
    best.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scrolled_field_draws_its_kanji_slice_in_the_whole_name_s_language() {
        let r = crate::text::TextRenderer::cjk_stub(9, 12);
        let (shown, from) = field_shown(&r, "の漢字", 3);
        assert_eq!((&*shown.text, from), ("漢字", 3));
        assert_eq!(shown.lang, Some(crate::text::Lang::Ja));
        assert_eq!(r.pinned(shown.lang).measure(&shown.text, false, 11), 24);
        assert_eq!(
            field_index_at(&r, "の漢字", 3, 16, 11),
            6,
            "nearest a 12 px kanji"
        );
    }

    #[test]
    fn a_menu_press_keeps_the_selection_under_it_and_moves_the_caret_off_it() {
        let mut e = TextEdit::new("alpha beta", false);
        e.set_selection(6, 10);
        assert!(!e.press_for_menu(8));
        assert!(!e.press_for_menu(10), "its edge is inside");
        assert_eq!(e.selection(), 6..10);
        assert!(e.press_for_menu(2));
        assert_eq!((e.caret(), e.has_selection()), (2, false));
    }

    #[test]
    fn a_field_press_places_extends_sweeps_and_takes_a_word() {
        let click = |time| Click {
            x: 10,
            y: 10,
            time,
            double_ms: 500,
        };
        let mut e = TextEdit::new("alpha beta", true);
        let mut p = FieldPress::default();
        assert!(!p.motion(&mut e, 3), "nothing is held");
        assert!(e.all_selected());

        p.press(&mut e, 2, click(0), false);
        assert_eq!((e.selection(), p.holding()), (2..2, true));
        assert!(p.motion(&mut e, 4));
        assert!(!p.motion(&mut e, 4), "the same byte moves nothing");
        assert_eq!(e.selection(), 2..4);
        p.release();
        assert!(!p.motion(&mut e, 9));

        p.press(&mut e, 8, click(1000), true);
        assert_eq!(e.selection(), 2..8, "Shift extends from the anchor");
        p.release();

        p.press(&mut e, 7, click(1100), false);
        assert_eq!(e.selected_text(), "beta");
        assert!(!p.holding(), "a word taken is not swept");
        p.press(&mut e, 7, click(1200), false);
        assert_eq!(e.selection(), 7..7, "a third press starts over");
    }

    #[test]
    fn a_spot_says_whether_there_is_a_selection_and_an_undo() {
        let r = crate::raster::Rect::new(0, 0, 10, 10);
        let mut e = TextEdit::new("ab", false);
        let s = e.spot(r, r);
        assert!(!s.can_undo && !s.selected);
        e.key(EditKey::Backspace { word: false });
        e.key(EditKey::Left {
            select: true,
            word: false,
        });
        let s = e.spot(r, r);
        assert!(s.can_undo && s.selected);
    }

    #[test]
    fn words_step_over_words_and_spaces() {
        let t = "ab  cd é";
        assert_eq!(words::word_left(t, 6), 4);
        assert_eq!(words::word_left(t, 4), 0);
        assert_eq!(words::word_left(t, 0), 0);
        assert_eq!(words::word_right(t, 0), 4);
        assert_eq!(words::word_right(t, 4), 7);
        assert_eq!(words::word_right(t, 7), t.len());
        assert_eq!(words::prev_char(t, t.len()), 7, "é is two bytes");
        assert_eq!(words::next_char(t, 7), t.len());
        assert_eq!(words::word_span_at(t, 1), 0..4, "word plus its spaces");
        assert_eq!(words::word_span_at(t, 3), 2..4, "a run of spaces");
        assert_eq!(words::word_span_at(t, 99), 7..t.len(), "clamped");
    }

    const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";

    #[test]
    fn right_steps_over_a_zwj_family_and_delete_removes_it_whole() {
        let text = format!("a{FAMILY}b");
        let mut e = TextEdit::new(text.clone(), false);
        e.key(EditKey::Home { select: false });
        let right = EditKey::Right {
            select: false,
            word: false,
        };
        e.key(right.clone());
        e.key(right);
        assert_eq!(e.caret(), 1 + FAMILY.len(), "past the family");
        e.key(EditKey::Left {
            select: true,
            word: false,
        });
        assert_eq!(
            e.selection(),
            1..1 + FAMILY.len(),
            "shift+Left selects it whole"
        );
        e.key(EditKey::Left {
            select: false,
            word: false,
        });
        e.key(EditKey::Delete { word: false });
        assert_eq!(e.text, "ab");
    }

    #[test]
    fn a_caret_inside_an_emoji_sequence_steps_out_to_its_edges() {
        for seq in ["\u{1F44D}\u{1F3FD}", FAMILY, "\u{1F1ED}\u{1F1FA}"] {
            let text = format!("a{seq}b");
            let end = 1 + seq.len();
            for at in (2..end).filter(|&i| text.is_char_boundary(i)) {
                let mut e = TextEdit::new(text.clone(), false);
                (e.caret, e.anchor) = (at, at);
                e.key(EditKey::Left {
                    select: false,
                    word: false,
                });
                assert_eq!(e.caret(), 1, "{seq} byte {at}: Left to its start");
                (e.caret, e.anchor) = (at, at);
                e.key(EditKey::Right {
                    select: true,
                    word: false,
                });
                assert_eq!(e.caret(), end, "{seq} byte {at}: shift+Right to its end");
            }
        }
    }

    #[test]
    fn backspace_takes_a_cluster_apart_one_scalar_at_a_time() {
        let mut e = TextEdit::new("e\u{301}", false);
        e.key(EditKey::Backspace { word: false });
        assert_eq!(e.text, "e");
    }

    #[test]
    fn a_flag_pair_is_one_step() {
        let flag = "\u{1F1ED}\u{1F1FA}\u{1F1EB}\u{1F1F7}";
        assert_eq!(words::next_cluster(flag, 0), 8, "the first flag");
        assert_eq!(words::prev_cluster(flag, 16), 8, "the second flag");
    }

    #[test]
    fn surrounding_never_puts_the_cursor_inside_a_cluster() {
        let text = format!("a{FAMILY}");
        let s = Surrounding::around(&text, 5, 5);
        assert_eq!((s.cursor, s.anchor), (1, 1));
        let s = Surrounding::around(&text, text.len(), 5);
        assert_eq!((s.cursor, s.anchor), (text.len(), 1));
    }

    #[test]
    fn words_stop_where_space_punctuation_and_letters_meet() {
        let t = "a.b c";
        let rights: Vec<usize> = std::iter::successors(Some(0), |&i| {
            Some(words::word_right(t, i)).filter(|&j| j != i)
        })
        .collect();
        assert_eq!(rights, [0, 1, 2, 4, 5]);
        let lefts: Vec<usize> = std::iter::successors(Some(t.len()), |&i| {
            Some(words::word_left(t, i)).filter(|&j| j != i)
        })
        .collect();
        assert_eq!(lefts, [5, 4, 2, 1, 0]);
        let path = "path/to/file.txt";
        assert_eq!(words::word_left(path, path.len()), 13, "back to txt");
        assert_eq!(words::word_left(path, 12), 8, "back to file");
        assert_eq!(words::word_right(path, 0), 4, "on to the slash");
    }

    #[test]
    fn tabs_and_nbsp_separate_words() {
        assert_eq!(words::word_right("a\tb", 0), 2);
        assert_eq!(words::word_left("a\tb", 3), 2);
        let nbsp = "a\u{a0}b";
        assert_eq!(words::word_right(nbsp, 0), 3, "NBSP is two bytes");
        assert_eq!(words::word_span_at(nbsp, 0), 0..3);
    }

    #[test]
    fn double_click_selects_the_clicked_class_run() {
        let t = "foo.bar(baz)";
        assert_eq!(words::word_span_at(t, 1), 0..3);
        assert_eq!(words::word_span_at(t, 3), 3..4, "the dot alone");
        assert_eq!(words::word_span_at(t, 5), 4..7);
        assert_eq!(words::word_span_at("a.b c", 2), 2..4, "b and its space");
        assert_eq!(
            words::word_span_at("e\u{301}x y", 1),
            0..5,
            "a combining mark stays"
        );
    }

    #[test]
    fn a_rename_selects_the_stem_unless_whole() {
        assert_eq!(TextEdit::rename("notes.txt", false).selection(), 0..5);
        assert!(TextEdit::rename("Reports.d", true).all_selected());
        assert!(TextEdit::rename("README", false).all_selected());
        assert!(TextEdit::rename(".bashrc", false).all_selected());
        assert_eq!(
            TextEdit::rename("a.tar.gz", false).selection(),
            0.."a.tar".len()
        );
    }

    fn e(text: &str) -> TextEdit {
        TextEdit::new(text, false)
    }

    #[test]
    fn new_puts_the_caret_at_the_end_and_can_select_all() {
        let plain = e("abc");
        assert_eq!((plain.caret, plain.anchor), (3, 3));
        assert!(!plain.has_selection());
        let sel = TextEdit::new("abc", true);
        assert_eq!(sel.selection(), 0..3);
        assert!(sel.all_selected());
        assert!(!TextEdit::new("", true).all_selected());
    }

    #[test]
    fn a_read_only_edit_moves_and_selects_but_keeps_its_text() {
        let mut t = e("ab cd");
        t.key(EditKey::Insert("e".into()));
        t.set_read_only(true);
        for k in [
            EditKey::Insert("x".into()),
            EditKey::Backspace { word: false },
            EditKey::Delete { word: true },
            EditKey::Undo,
            EditKey::DeleteSurrounding {
                before: 1,
                after: 0,
            },
        ] {
            assert!(!t.key(k.clone()).changed(), "{k:?} is refused");
        }
        assert!(!t.paste("pasted", &[]));
        assert!(!t.drop_text(0, &DropLine::Text("dropped".into())));
        assert_eq!(t.text, "ab cde");
        assert!(
            t.key(EditKey::Left {
                select: true,
                word: true
            }) == Took::Moved
        );
        assert_eq!(t.selected_text(), "cde");
        assert!(!t.key(EditKey::Cut).changed(), "a cut keeps the text");
        assert_eq!(t.text, "ab cde");
        t.set_selected("new");
        assert!(
            t.is_read_only(),
            "replacing the text keeps the field read-only"
        );
    }

    #[test]
    fn typing_replaces_the_selection_and_backspace_clears_it() {
        let mut t = TextEdit::new("notepad", true);
        assert!(t.key(EditKey::Insert("x".into())).edited());
        assert_eq!((t.text.as_str(), t.caret, t.anchor), ("x", 1, 1));
        let mut t = TextEdit::new("notepad", true);
        t.key(EditKey::Backspace { word: false });
        assert_eq!(t.text, "");
        assert!(!t.key(EditKey::Backspace { word: false }).changed());
        assert!(!t.key(EditKey::Delete { word: false }).changed());
        assert!(
            !t.key(EditKey::Left {
                select: false,
                word: false
            })
            .changed()
        );
    }

    #[test]
    fn arrows_move_shift_extends_and_a_plain_arrow_collapses() {
        let mut t = e("abc");
        t.key(EditKey::Left {
            select: true,
            word: false,
        });
        t.key(EditKey::Left {
            select: true,
            word: false,
        });
        assert_eq!((t.caret, t.anchor), (1, 3));
        assert_eq!(t.selection(), 1..3);
        t.key(EditKey::Insert("X".into()));
        assert_eq!(t.text, "aX");
        t.key(EditKey::Home { select: true });
        assert_eq!(t.selection(), 0..2);
        t.key(EditKey::End { select: false });
        assert!(!t.has_selection());
        assert_eq!(t.caret, 2);
        t.key(EditKey::SelectAll);
        t.key(EditKey::Left {
            select: false,
            word: false,
        });
        assert_eq!((t.caret, t.anchor), (0, 0));
        t.key(EditKey::SelectAll);
        t.key(EditKey::Right {
            select: false,
            word: false,
        });
        assert_eq!((t.caret, t.anchor), (2, 2));
    }

    #[test]
    fn insert_and_delete_in_the_middle() {
        let mut t = e("ac");
        t.key(EditKey::Left {
            select: false,
            word: false,
        });
        t.key(EditKey::Insert("b".into()));
        assert_eq!((t.text.as_str(), t.caret), ("abc", 2));
        t.key(EditKey::Delete { word: false });
        assert_eq!((t.text.as_str(), t.caret), ("ab", 2));
        t.key(EditKey::Home { select: false });
        t.key(EditKey::Delete { word: false });
        assert_eq!((t.text.as_str(), t.caret), ("b", 0));
    }

    #[test]
    fn ctrl_moves_and_deletes_by_word() {
        let mut t = e("foo  bar baz");
        t.key(EditKey::Left {
            select: false,
            word: true,
        });
        assert_eq!(t.caret, 9);
        t.key(EditKey::Left {
            select: true,
            word: true,
        });
        assert_eq!(t.selection(), 5..9);
        t.key(EditKey::Home { select: false });
        t.key(EditKey::Right {
            select: false,
            word: true,
        });
        assert_eq!(t.caret, 5);
        t.key(EditKey::Delete { word: true });
        assert_eq!(t.text, "foo  baz");
        t.key(EditKey::End { select: false });
        t.key(EditKey::Backspace { word: true });
        assert_eq!(t.text, "foo  ");
        t.key(EditKey::Backspace { word: true });
        assert_eq!(t.text, "");
    }

    #[test]
    fn shift_delete_takes_nothing_out_of_a_secret_or_without_a_selection() {
        let shift_delete = || key_for(keysym::DELETE, false, true, None).expect("an edit key");
        let mut t = TextEdit::secret();
        t.paste("hunter2", &[]);
        t.key(EditKey::SelectAll);
        assert!(!t.key(shift_delete()).changed());
        assert_eq!(t.text.as_str(), "hunter2", "the text stays");
        let mut t = e("ab");
        t.place(0, false);
        assert!(!t.key(shift_delete()).changed());
        assert_eq!(t.text, "ab");
    }

    #[test]
    fn a_pick_by_shift_or_the_pointer_is_offered_once_it_settles() {
        let mut t = e("hello world");
        t.place(0, false);
        let right = EditKey::Right {
            select: true,
            word: false,
        };
        t.key(right.clone());
        t.key(right);
        assert_eq!(t.settle_pick().as_deref(), Some("he"), "Shift let go");
        assert_eq!(t.settle_pick(), None, "offered once");
        t.place(6, false);
        t.place(11, true);
        assert_eq!(
            t.settle_pick().as_deref(),
            Some("world"),
            "the drag's release"
        );
        t.select_word_at(1);
        assert_eq!(t.settle_pick().as_deref(), Some("hello "), "a double click");
        t.key(EditKey::SelectAll);
        assert_eq!(t.settle_pick(), None, "Select All is no pick");
        let mut secret = TextEdit::secret();
        secret.paste("hunter2", &[]);
        secret.key(EditKey::Home { select: true });
        assert_eq!(secret.settle_pick(), None, "a secret is never offered");
    }

    #[test]
    fn a_middle_press_puts_the_caret_where_the_primary_text_lands() {
        let mut t = e("hello world");
        t.select_all();
        assert!(t.press_middle(5));
        t.paste(" there", &[]);
        assert_eq!(t.text, "hello there world");
        let mut ro = e("hello");
        ro.set_read_only(true);
        assert!(!ro.press_middle(2), "a read-only field takes no paste");
    }

    #[test]
    fn place_paste_and_cut() {
        let mut t = e("hello world");
        assert!(t.place(5, false));
        assert_eq!((t.caret, t.anchor), (5, 5));
        assert!(t.place(0, true));
        assert_eq!(t.selection(), 0..5);
        assert_eq!(t.selected_text(), "hello");
        assert!(t.key(EditKey::Cut).edited());
        assert_eq!(t.text, " world");
        assert!(!t.key(EditKey::Copy).changed());
        assert!(t.paste("a/b\tc\nsecond", &['/']));
        assert_eq!(t.text, "abc world");
        assert!(!t.paste("\n", &[]));
        t.place(99, false);
        assert_eq!(t.caret, 9);
    }

    #[test]
    fn a_paste_stops_at_the_first_line_break_and_drops_control_chars() {
        let pasted = |s: &str| {
            let mut t = TextEdit::secret();
            t.paste(s, &[]);
            t.text.clone()
        };
        assert_eq!(pasted("pw\n"), "pw");
        assert_eq!(pasted("pw\r\n"), "pw");
        assert_eq!(pasted("a\nb"), "a");
        assert_eq!(pasted("a\rb"), "a");
        assert_eq!(pasted("a\tb\x1b"), "ab");
    }

    #[test]
    fn typing_and_pastes_stop_at_a_byte_or_utf16_limit() {
        let mut t = e("");
        t.set_limit(Limit::Bytes(4));
        assert!(t.paste("aéb", &[]));
        assert_eq!(t.text, "aéb", "four bytes");
        assert!(!t.key(EditKey::Insert("c".into())).changed());
        t.set_selected("new");
        assert!(t.paste("longer", &[]));
        assert_eq!(t.text, "long", "a text put in from outside keeps the limit");

        let mut t = e("");
        t.set_limit(Limit::Utf16(3));
        assert!(t.paste("éé😀", &[]));
        assert_eq!(t.text, "éé", "the emoji takes two units, one is left");
        assert!(t.key(EditKey::Insert("ü".into())).edited());
        assert_eq!(t.text, "ééü");
        assert!(!t.paste("x", &[]));
        t.key(EditKey::Left {
            select: true,
            word: false,
        });
        assert!(t.paste("xy", &[]), "a selected unit makes room for one");
        assert_eq!(t.text, "ééx");
    }

    #[test]
    fn a_paste_tells_when_the_limit_cut_it_short() {
        let mut t = e("");
        t.set_limit(Limit::Bytes(4));
        let whole = Pasted {
            edited: true,
            cut: false,
        };
        assert_eq!(
            t.paste_cut("ab\tc\nrest", &['/']),
            whole,
            "a tab and the next line drop"
        );
        assert_eq!(
            t.paste_cut("de", &[]),
            Pasted {
                edited: true,
                cut: true
            }
        );
        assert_eq!(t.text, "abcd");
        assert_eq!(
            t.paste_cut("f", &[]),
            Pasted {
                edited: false,
                cut: true
            }
        );
        let mut t = e("");
        t.set_limit(Limit::Bytes(2));
        assert_eq!(
            t.paste_cut("ab\t\t//", &['/']),
            whole,
            "only dropped chars past the cap"
        );
        let mut t = e("");
        t.set_limit(Limit::Bytes(2));
        assert!(t.paste_cut("ab\tc", &[]).cut, "a kept char past the cap");
    }

    #[test]
    fn a_paste_and_typing_stop_at_max_len_on_a_char_boundary() {
        let mut t = e("");
        assert!(t.paste(&"é".repeat(MAX_LEN), &[]));
        assert_eq!(t.text.len(), MAX_LEN - 1, "é is two bytes, MAX_LEN is odd");
        assert!(t.key(EditKey::Insert("a".into())).edited());
        assert_eq!(t.text.len(), MAX_LEN);
        assert!(!t.key(EditKey::Insert("b".into())).changed());
        assert!(!t.paste("more", &[]));
        assert_eq!(t.text.len(), MAX_LEN);
        t.key(EditKey::Left {
            select: true,
            word: false,
        });
        assert!(t.key(EditKey::Insert("c".into())).edited());
        assert!(t.text.ends_with('c'));
    }

    #[test]
    fn debug_redacts_a_secret_field() {
        let mut t = TextEdit::secret();
        t.paste("hunter2", &[]);
        assert!(!format!("{t:?}").contains("hunter2"));
        assert!(format!("{:?}", e("notepad")).contains("notepad"));
    }

    #[test]
    fn place_inside_a_char_floors_to_its_start() {
        let mut t = e(" é");
        t.place(2, false);
        assert_eq!((t.caret, t.anchor), (1, 1));
        t.place(3, true);
        assert_eq!(t.selected_text(), "é");
    }

    #[test]
    fn set_selection_clamps_and_floors_to_char_boundaries() {
        let mut t = e(" é");
        t.set_selection(2, 99);
        assert_eq!((t.anchor(), t.caret()), (1, 3));
        assert_eq!(t.selected_text(), "é");
    }

    const THUMB: &str = "\u{1F44D}\u{1F3FD}";

    #[test]
    fn place_inside_a_cluster_snaps_to_its_start() {
        let mut t = e(&format!("a{THUMB}{FAMILY}"));
        t.place(5, false);
        assert_eq!(t.caret, 1, "the skin tone belongs to the thumb at 1");
        t.place(9 + 7, true);
        assert_eq!((t.anchor, t.caret), (1, 9), "the family starts at 9");
    }

    #[test]
    fn set_selection_widens_to_whole_clusters() {
        let mut t = e(&format!("{THUMB} {FAMILY}"));
        t.set_selection(0, 4);
        assert_eq!(t.selected_text(), THUMB);
        t.set_selection(16, 4);
        assert_eq!(
            (t.anchor(), t.caret()),
            (27, 0),
            "anchor at the family's end"
        );
        t.set_selection(13, 13);
        assert_eq!(
            (t.anchor(), t.caret()),
            (9, 9),
            "a bare caret goes to the family's start"
        );
    }

    #[test]
    fn undo_takes_back_a_run_of_typing_and_redo_makes_it_again() {
        let mut t = TextEdit::new("notepad", true);
        t.key(EditKey::Insert("c".into()));
        t.key(EditKey::Insert("a".into()));
        t.key(EditKey::Insert("l".into()));
        assert_eq!(t.text, "cal");
        assert!(t.key(EditKey::Undo).edited());
        assert_eq!(t.text, "notepad");
        assert!(t.all_selected());
        assert!(
            !t.key(EditKey::Undo).changed(),
            "one step back is all there is"
        );
        assert!(t.can_redo());
        assert!(t.key(EditKey::Redo).edited());
        assert_eq!((t.text.as_str(), t.caret, t.anchor), ("cal", 3, 3));
        assert!(!t.key(EditKey::Redo).changed());
        t.key(EditKey::Home { select: false });
        t.key(EditKey::End { select: false });
        t.key(EditKey::Insert("c".into()));
        t.key(EditKey::Undo);
        assert_eq!(t.text, "cal");
        t.key(EditKey::Backspace { word: false });
        t.key(EditKey::Backspace { word: false });
        assert_eq!(t.text, "c");
        t.key(EditKey::Undo);
        assert_eq!(t.text, "cal");
        t.paste("xyz", &[]);
        assert_eq!(t.text, "calxyz");
        t.key(EditKey::Undo);
        assert_eq!(t.text, "cal");
        assert!(!e("").key(EditKey::Undo).changed());
    }

    #[test]
    fn a_press_or_a_drop_in_a_field_starts_an_undo_step_of_its_own() {
        let type_one = |t: &mut TextEdit, s: &str| t.key(EditKey::Insert(s.into()));
        for dropped in [false, true] {
            let mut t = e("");
            type_one(&mut t, "a");
            type_one(&mut t, "b");
            if dropped {
                t.drop_text(0, &DropLine::Text("x".into()));
            } else {
                t.place(0, false);
                type_one(&mut t, "x");
            }
            t.key(EditKey::Undo);
            assert_eq!(t.text, "ab", "dropped: {dropped}");
            t.key(EditKey::Undo);
            assert_eq!(t.text, "", "dropped: {dropped}");
        }

        let mut t = e("abcd");
        t.key(EditKey::Backspace { word: false });
        t.place(1, false);
        t.key(EditKey::Backspace { word: false });
        t.key(EditKey::Undo);
        assert_eq!(t.text, "abc");
        t.key(EditKey::Undo);
        assert_eq!(t.text, "abcd");
    }

    #[test]
    fn a_secret_behind_bullets_is_one_word() {
        for (shown, back, on, taken) in [(false, 0, 6, 0..6), (true, 5, 3, 0..3)] {
            let fresh = |at| {
                let mut t = TextEdit::secret();
                t.set_shown(shown);
                t.paste("ab cd!", &[]);
                t.place(at, false);
                t
            };
            let (select, word) = (false, true);
            let mut t = fresh(6);
            t.key(EditKey::Left { select, word });
            assert_eq!(t.caret, back, "shown: {shown}");
            let mut t = fresh(0);
            t.key(EditKey::Right { select, word });
            assert_eq!(t.caret, on, "shown: {shown}");
            let mut t = fresh(6);
            t.key(EditKey::Backspace { word });
            assert_eq!(t.text, "ab cd!"[..back], "shown: {shown}");
            let mut t = fresh(0);
            t.key(EditKey::Delete { word });
            assert_eq!(t.text, "ab cd!"[on..], "shown: {shown}");
            t = fresh(0);
            t.select_word_at(1);
            assert_eq!(t.selection(), taken, "shown: {shown}");
        }
    }

    #[test]
    fn wipe_clears_the_field_and_its_undo_log() {
        let mut t = e("secret");
        t.key(EditKey::Insert("!".into()));
        t.key(EditKey::Backspace { word: false });
        t.wipe();
        assert_eq!(t.text, "");
        assert_eq!(t.caret, 0);
        assert_eq!(t.anchor, 0);
        assert!(!t.key(EditKey::Undo).changed());
        assert_eq!(t.text, "");
    }

    #[test]
    fn undo_and_redo_walk_steps_one_at_a_time() {
        let mut t = e("");
        for c in ["a", "b"] {
            t.key(EditKey::Insert(c.into()));
        }
        t.paste("XY", &[]);
        t.key(EditKey::Backspace { word: false });
        t.key(EditKey::Backspace { word: false });
        assert_eq!(t.text, "ab");
        assert_eq!(t.undo.held().0, 3, "typing, the paste and the deleting run");
        t.key(EditKey::Undo);
        assert_eq!((t.text.as_str(), t.caret), ("abXY", 4));
        t.key(EditKey::Undo);
        assert_eq!((t.text.as_str(), t.caret), ("ab", 2));
        t.key(EditKey::Undo);
        assert_eq!(t.text, "");
        t.key(EditKey::Redo);
        t.key(EditKey::Redo);
        assert_eq!((t.text.as_str(), t.caret), ("abXY", 4));
        t.key(EditKey::Insert("z".into()));
        assert!(!t.can_redo(), "a new edit drops the undone steps");
        assert!(!t.key(EditKey::Redo).changed());
    }

    #[test]
    fn a_secret_field_logs_nothing_to_undo() {
        let mut t = TextEdit::secret();
        t.paste("hunter2", &[]);
        t.key(EditKey::Backspace { word: false });
        assert_eq!(t.undo.held(), (0, 0));
        assert!(!t.key(EditKey::Undo).changed());
    }

    #[test]
    fn the_undo_log_drops_its_oldest_steps_past_its_bound() {
        let mut u = Undo::<usize>::default();
        let mut doc = String::new();
        for i in 0..UNDO_STEPS + 5 {
            u.checkpoint(Edit::None, i, i);
            doc.push('x');
            u.record(Op::Insert {
                at: i,
                text: "x".into(),
            });
        }
        assert_eq!(u.held(), (UNDO_STEPS, UNDO_STEPS));
        while u.undo(&mut doc).is_some() {}
        assert_eq!(doc, "xxxxx", "the five oldest steps are gone");

        let mut u = Undo::<usize>::default();
        let big = "y".repeat(UNDO_BYTES / 2 + 1);
        for at in [0, big.len()] {
            u.checkpoint(Edit::None, at, at);
            u.record(Op::Insert {
                at,
                text: big.clone(),
            });
        }
        assert_eq!(
            u.held(),
            (1, big.len()),
            "over the byte bound the newest step stays"
        );
    }

    #[test]
    fn double_click_selects_the_word_and_its_trailing_spaces() {
        let mut t = e("echo  one two");
        t.select_word_at(1);
        assert_eq!(t.selected_text(), "echo  ");
        t.select_word_at(4);
        assert_eq!(t.selected_text(), "  ");
        t.select_word_at(7);
        assert_eq!(t.selected_text(), "one ");
        t.select_word_at(13);
        assert_eq!(t.selected_text(), "two");
        let mut t = e("");
        t.select_word_at(0);
        assert!(!t.has_selection());
    }

    #[test]
    fn key_for_folds_the_modifiers_in() {
        use keysym::*;
        assert_eq!(
            key_for(0x61, true, false, Some("\u{1}")),
            Some(EditKey::SelectAll)
        );
        assert_eq!(key_for(0x41, true, true, None), Some(EditKey::SelectAll));
        assert_eq!(key_for(0x7a, true, false, None), Some(EditKey::Undo));
        assert_eq!(key_for(0x79, true, false, None), Some(EditKey::Redo));
        assert_eq!(key_for(0x5a, true, true, None), Some(EditKey::Redo));
        assert_eq!(
            key_for(LEFT, true, true, None),
            Some(EditKey::Left {
                select: true,
                word: true
            })
        );
        assert_eq!(
            key_for(KP_END, false, false, None),
            Some(EditKey::End { select: false })
        );
        assert_eq!(
            key_for(0x61, false, false, Some("a")),
            Some(EditKey::Insert("a".into()))
        );
        assert_eq!(key_for(RETURN, false, false, Some("\r")), None);
        assert_eq!(
            key_for(0x62, true, false, Some("b")),
            None,
            "Ctrl+B is nothing"
        );
        assert_eq!(key_for(F10, false, false, None), None);
        for sym in [INSERT, KP_INSERT] {
            assert_eq!(key_for(sym, false, true, None), Some(EditKey::Paste));
            assert_eq!(key_for(sym, true, false, None), Some(EditKey::Copy));
            assert_eq!(key_for(sym, false, false, None), None);
            assert_eq!(key_for(sym, true, true, None), None);
        }
        for sym in [DELETE, KP_DELETE] {
            assert_eq!(key_for(sym, false, true, None), Some(EditKey::Cut));
            for shift in [false, true] {
                let word = Some(EditKey::Delete { word: true });
                assert_eq!(key_for(sym, true, shift, None), word);
            }
        }
    }

    #[test]
    fn index_at_picks_the_nearest_boundary() {
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        let px = crate::theme::Theme::default().fonts.size_px;
        let s = "New Text";
        assert_eq!(index_at(&text, s, -5, px), 0);
        assert_eq!(index_at(&text, s, 1000, px), s.len());
        let w3 = text.measure("New", false, px);
        assert_eq!(index_at(&text, s, w3, px), 3);
        assert_eq!(index_at(&text, s, w3 + 1, px), 3);
    }

    /// Reference for `index_at`: measure every prefix ending on a cluster boundary and keep the
    /// first closest.
    fn index_by_remeasure(text: &crate::text::TextRenderer, s: &str, x: i32, px: u32) -> usize {
        use unicode_segmentation::UnicodeSegmentation;
        let mut best = (0usize, i32::MAX);
        for i in s.grapheme_indices(true).map(|(i, _)| i).chain([s.len()]) {
            let d = (text.measure(&s[..i], false, px) - x).abs();
            if d < best.1 {
                best = (i, d);
            }
        }
        best.0
    }

    #[test]
    fn index_at_matches_remeasuring_every_prefix() {
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        let px = crate::theme::Theme::default().fonts.size_px;
        for s in [
            "",
            "abc",
            "C:\\Program Files\\Reprise\\notepad.exe /a /b",
            "iiiiiiiWWWWWWWiiiiiiiWWWWWWW",
            "áéíóú日本語テキストáéíóú\u{301}x\u{10FFFF}ÿ",
            "a\u{1F44D}\u{1F3FD}b\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}c\u{1F1ED}\u{1F1FA}d",
        ] {
            for x in -3..=text.measure(s, false, px) + 3 {
                assert_eq!(
                    index_at(&text, s, x, px),
                    index_by_remeasure(&text, s, x, px),
                    "{s:?} at x {x}"
                );
            }
        }
    }

    #[test]
    fn a_click_on_an_emoji_sequence_lands_at_its_start_or_end() {
        crate::pins::fonts();
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        let px = crate::theme::Theme::default().fonts.size_px;
        for seq in ["\u{1F44D}\u{1F3FD}", FAMILY, "\u{1F1ED}\u{1F1FA}"] {
            let s = format!("a{seq}b");
            let (start, end) = (
                text.measure("a", false, px),
                text.measure(&s[..1 + seq.len()], false, px),
            );
            assert_eq!(
                index_at(&text, &s, start + 1, px),
                1,
                "{seq}: its left half"
            );
            assert_eq!(
                index_at(&text, &s, end - 1, px),
                1 + seq.len(),
                "{seq}: its right half"
            );
            assert_eq!(
                index_at(&text, &s, end, px),
                1 + seq.len(),
                "{seq}: its right edge"
            );
        }
    }

    #[test]
    fn delete_surrounding_takes_bytes_around_the_selection_and_keeps_it() {
        let mut t = e("ni hao ma");
        t.set_selection(3, 6);
        assert!(
            t.key(EditKey::DeleteSurrounding {
                before: 3,
                after: 1
            })
            .edited()
        );
        assert_eq!(t.text, "haoma");
        assert_eq!(t.selected_text(), "hao");
        let mut t = e("ab");
        assert!(
            t.key(EditKey::DeleteSurrounding {
                before: 9,
                after: 9
            })
            .edited()
        );
        assert_eq!((t.text.as_str(), t.caret()), ("", 0));
        assert!(
            !t.key(EditKey::DeleteSurrounding {
                before: 1,
                after: 0
            })
            .changed()
        );
        let mut t = e("a你");
        assert!(
            t.key(EditKey::DeleteSurrounding {
                before: 1,
                after: 0
            })
            .edited()
        );
        assert_eq!(t.text, "a");
    }

    #[test]
    fn a_preedit_splices_in_at_the_caret_with_its_own_cursor() {
        let p = Preedit::new("nihao".into(), 2, 2).expect("not empty");
        assert_eq!(p.splice("ab", 1), ("anihaob".into(), 1..6, 3));
        let hidden = Preedit::new("你好".into(), -1, -1).expect("not empty");
        assert_eq!(hidden.cursor, None);
        let end = "你好".len();
        assert_eq!(hidden.splice("", 0).2, end, "at its end");
        assert_eq!(Preedit::new("你".into(), 1, 1).unwrap().cursor, None);
        assert_eq!(Preedit::new(String::new(), 0, 0), None);
    }

    #[test]
    fn a_preedit_range_puts_the_caret_at_its_end_and_selects_nothing() {
        let p = Preedit::new("nihao".into(), 0, 5).expect("not empty");
        assert_eq!(p.cursor, Some(5));
        assert_eq!(p.splice("ab", 1).2, 6);
        let mut own = TextEdit::new("ab", false);
        own.place(1, false);
        let (e, run, bar) = p.compose(&own);
        assert_eq!((e.text.as_str(), run, bar), ("anihaob", 1..6, true));
        assert_eq!((e.selection(), e.caret()), (6..6, 6));
        let mid = Preedit::new("nihao".into(), 1, 3).expect("not empty");
        assert_eq!(mid.cursor, Some(3));
        let back = Preedit::new("nihao".into(), 3, 1).expect("not empty");
        assert_eq!(back.cursor, Some(3));
        let split = Preedit::new("你好".into(), 0, 1).expect("not empty");
        assert_eq!(split.cursor, Some(0));
    }

    #[test]
    fn surrounding_text_fits_the_message_around_the_caret() {
        let s = Surrounding::around("hello", 2, 4);
        assert_eq!((s.text.as_str(), s.cursor, s.anchor), ("hello", 2, 4));
        let long = "é".repeat(5000);
        let s = Surrounding::around(&long, 5000, 5000);
        assert!(s.text.len() <= SURROUNDING_MAX);
        assert!(s.text.len() >= SURROUNDING_MAX - 2);
        assert_eq!(&s.text[..s.cursor], &long[5000 - s.cursor..5000]);
        let s = Surrounding::around(&long, 10, 10);
        assert_eq!(s.cursor, 10);
        assert!(s.text.len() >= SURROUNDING_MAX - 2);
        let a = "a".repeat(9000);
        let s = Surrounding::around(&a, 8000, 10);
        assert_eq!(s.cursor, s.anchor);
        assert_eq!(s.text.len(), SURROUNDING_MAX);
    }

    #[test]
    fn surrounding_text_has_no_nul_and_keeps_offsets() {
        let s = Surrounding::around("a\0b", 2, 2);
        assert_eq!((s.text.as_str(), s.cursor, s.anchor), ("a b", 2, 2));
    }

    #[test]
    fn a_secret_field_hands_no_text_to_an_input_method() {
        let r = crate::raster::Rect::new(0, 0, 10, 10);
        let mut t = TextEdit::secret();
        t.paste("hunter2", &[]);
        let spot = t.spot(r, r);
        assert!(spot.secret);
        assert_eq!(spot.surrounding, None);
        let spot = e("abc").spot(r, r);
        assert_eq!(spot.surrounding.map(|s| s.cursor), Some(3));
    }

    #[test]
    fn steps_whole_utf8_chars() {
        let mut t = e("aé");
        t.key(EditKey::Left {
            select: false,
            word: false,
        });
        assert_eq!(t.caret, 1);
        t.key(EditKey::Right {
            select: true,
            word: false,
        });
        assert_eq!(t.selection(), 1..3);
        t.key(EditKey::Backspace { word: false });
        assert_eq!(t.text, "a");
    }

    #[test]
    fn a_drag_resting_in_an_edge_band_scrolls_a_character_while_text_is_hidden_there() {
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        let px = crate::theme::Theme::default().fonts.size_px;
        let s = "C:/a long path/that runs/past the field";
        let w = text.measure(&s[..10], false, px);
        let step = |first, x| drag_scroll(&text, s, first, w, 8, x, px);
        assert_eq!(step(0, w / 2), None, "the middle rests still");
        assert_eq!(step(0, 2), None, "nothing hidden at the left");
        assert_eq!(step(0, w - 2), Some(1), "the right band steps on");
        assert_eq!(step(3, -4), Some(2), "left of the field counts as the band");
        let end = first_visible_at(&text, s, s.len(), w, px, 0);
        assert_eq!(step(end, w - 2), None, "the end is in view");
        assert_eq!(drag_scroll(&text, "ab", 0, w, 8, w - 2, px), None);
        let e = "aé";
        assert_eq!(
            drag_scroll(&text, e, e.len(), 0, 8, 0, px),
            Some(1),
            "back a whole char"
        );
    }

    #[test]
    fn first_visible_at_keeps_any_index_in_view() {
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        let px = crate::theme::Theme::default().fonts.size_px;
        let s = "0123456789abcdefghij";
        let w = text.measure("01234", false, px);
        assert_eq!(
            first_visible_at(&text, s, 2, w, px, 10),
            2,
            "an index left of the view pulls it back"
        );
        let first = first_visible_at(&text, s, 15, w, px, 0);
        assert!(text.measure(&s[first..15], false, px) <= w && first > 0);
        assert_eq!(
            first_visible_at(&text, s, 12, w, px, 10),
            10,
            "an index in view leaves it"
        );
        let caret = e("0123456789abcdefghij");
        assert_eq!(
            edit_first_visible(&text, &caret, w, px, 0),
            first_visible_at(&text, s, s.len(), w, px, 0),
            "the caret's view"
        );
    }

    #[test]
    fn a_kept_scroll_offset_starts_the_shown_text_at_a_whole_character() {
        crate::pins::fonts();
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        let px = crate::theme::Theme::default().fonts.size_px;
        let s = format!("é{FAMILY}e\u{301}\u{1F1ED}\u{1F1FA}b");
        for first in 0..s.len() + 3 {
            let (shown, from) = field_shown(&text, &s, first);
            assert_eq!(
                (from, &*shown.text),
                (words::cluster_floor(&s, first), &s[from..])
            );
            drag_scroll(&text, &s, first, 0, 8, 100, px);
            field_index_at(&text, &s, first, 5, px);
        }
    }

    #[test]
    fn an_emoji_sequence_scrolls_as_the_one_picture_it_draws() {
        crate::pins::fonts();
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        let px = crate::theme::Theme::default().fonts.size_px;
        let three = FAMILY.repeat(3);
        let room = 4 * text.measure(FAMILY, false, px);
        assert_eq!(
            first_visible_at(&text, &three, three.len(), room, px, 0),
            0,
            "all three fit"
        );
        for s in ["\u{1F1ED}\u{1F1FA}".repeat(9), "e\u{301}".repeat(9)] {
            for (w, at) in (0..60).flat_map(|w| (0..=s.len()).map(move |at| (w, at))) {
                let first = first_visible_at(&text, &s, at, w, px, s.len() / 2);
                assert!(words::is_cluster_boundary(&s, first), "{s} {w} {at}");
            }
        }
    }

    #[test]
    fn dropped_text_lands_at_the_drop_point_selected() {
        let mut t = TextEdit::new("hello world", true);
        assert!(t.drop_text(5, &DropLine::Text(" big\nnext line".into())));
        assert_eq!(t.text, "hello big world", "the first line, as a paste");
        assert_eq!(t.selected_text(), " big");
        assert!(t.key(EditKey::Undo).edited());
        assert_eq!(t.text, "hello world");
        let mut t = TextEdit::new("ab", false);
        assert!(!t.drop_text(1, &DropLine::Text("\u{7}".into())));
        assert_eq!(
            (t.text.as_str(), t.caret, t.anchor),
            ("ab", 2, 2),
            "nothing to drop moves nothing"
        );
    }

    fn drop_paths(text: &str, at: usize) -> (String, String) {
        let mut t = TextEdit::new(text, false);
        assert!(t.drop_text(at, &DropLine::Paths("'/tmp/a b'".into())));
        (t.text.clone(), t.selected_text().to_string())
    }

    #[test]
    fn dropped_paths_get_a_space_from_the_text_they_touch() {
        let sel = "'/tmp/a b'".to_string();
        assert_eq!(
            drop_paths("cat", 3),
            ("cat '/tmp/a b'".into(), sel.clone()),
            "at the end"
        );
        assert_eq!(
            drop_paths("cat", 0),
            ("'/tmp/a b' cat".into(), sel.clone()),
            "at the start"
        );
        assert_eq!(
            drop_paths("ab", 1),
            ("a '/tmp/a b' b".into(), sel.clone()),
            "mid-word"
        );
        assert_eq!(
            drop_paths("", 0),
            (sel.clone(), sel.clone()),
            "an empty field"
        );
        assert_eq!(
            drop_paths("a  b", 2),
            ("a '/tmp/a b' b".into(), sel),
            "between spaces"
        );
    }

    #[test]
    fn dropped_text_gets_no_space() {
        let mut t = TextEdit::new("cat", false);
        assert!(t.drop_text(3, &DropLine::Text("x".into())));
        assert_eq!(t.text, "catx");
        assert_eq!(t.selected_text(), "x");
    }

    #[test]
    fn dropped_paths_join_with_spaces_and_odd_ones_are_quoted() {
        assert_eq!(paths_line(&["/usr/bin/foot"]), "/usr/bin/foot");
        assert_eq!(
            paths_line(&["/home/u/My Files/a.txt", "/tmp/b.txt"]),
            "'/home/u/My Files/a.txt' /tmp/b.txt"
        );
        assert_eq!(paths_line(&["/tmp/it's"]), "'/tmp/it'\\''s'");
        assert_eq!(paths_line(&["/tmp/$HOME;x"]), "'/tmp/$HOME;x'");
        assert_eq!(paths_line::<&str>(&[]), "");
    }
}
