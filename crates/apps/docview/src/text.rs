//! A page's text layer, built from the glyphs the renderer reads off it ([`proto::Glyph`]) in the
//! order the page draws them. A glyph whose middle falls outside the line so far, or that steps
//! back left past the line's last glyph, starts a new line; a gap wider than [`WORD_GAP`] ems
//! between two glyphs on a line is a space. The layer maps a point on the page to a caret
//! between glyphs or to the word or line under it, the glyphs between two carets to their text
//! and their boxes, and finds a query in the text. [`Texts`] holds the layers read within a budget.

use std::collections::HashMap;
use std::ops::Range;

use icu_normalizer::DecomposingNormalizerBorrowed;
use icu_normalizer::properties::CanonicalCombiningClassMapBorrowed;

use reprisekit::textedit::words;

use crate::proto::Glyph;

/// The gap between two glyphs of a line that reads as a space, in ems of the line's height.
const WORD_GAP: f32 = 0.15;

/// The bytes of text layers a viewer holds, past the pages it still wants.
pub const TEXT_BYTES: usize = 64 << 20;

#[derive(Debug, Default)]
pub struct PageText {
    /// The renderer could not read the page: it has no glyphs.
    pub lost: bool,
    /// Each glyph's box, points.
    boxes: Vec<[f32; 4]>,
    /// The page's text, with the spaces and line breaks the glyphs' places imply.
    text: String,
    /// Where each glyph's text starts in `text`, then the text's length.
    at: Vec<usize>,
    /// Each glyph's own text's length, bytes: a space or line break after it was inserted.
    lens: Vec<u8>,
    /// Each line's glyphs and its box.
    lines: Vec<(Range<usize>, [f32; 4])>,
}

impl PageText {
    pub fn new(glyphs: Vec<Glyph>) -> PageText {
        let mut t = PageText::default();
        for (i, g) in glyphs.into_iter().enumerate() {
            let r = g.rect;
            match t.lines.last_mut() {
                Some((range, line)) => {
                    let last = t.boxes[i - 1];
                    let em = (line[3] - line[1]).max(r[3] - r[1]).max(f32::EPSILON);
                    let mid = (r[1] + r[3]) / 2.0;
                    let on_line = (line[1]..=line[3]).contains(&mid) && r[0] >= last[0] - em / 2.0;
                    if on_line {
                        let spaced = t.text.ends_with(char::is_whitespace)
                            || g.text.starts_with(char::is_whitespace);
                        if r[0] - last[2] > WORD_GAP * em && !spaced {
                            t.text.push(' ');
                        }
                        range.end = i + 1;
                        *line = union(*line, r);
                    } else {
                        t.text.push('\n');
                        t.lines.push((i..i + 1, r));
                    }
                }
                None => t.lines.push((0..1, r)),
            }
            t.at.push(t.text.len());
            t.lens.push(u8::try_from(g.text.len()).unwrap_or(u8::MAX));
            t.text.push_str(&g.text);
            t.boxes.push(r);
        }
        t.at.push(t.text.len());
        t.boxes.shrink_to_fit();
        t.text.shrink_to_fit();
        t.at.shrink_to_fit();
        t.lens.shrink_to_fit();
        t.lines.shrink_to_fit();
        t
    }

    fn bytes(&self) -> usize {
        size_of::<PageText>()
            + self.boxes.capacity() * size_of::<[f32; 4]>()
            + self.text.capacity()
            + self.at.capacity() * size_of::<usize>()
            + self.lens.capacity()
            + self.lines.capacity() * size_of::<(Range<usize>, [f32; 4])>()
    }

    /// The text of a page the renderer could not read.
    pub fn unread() -> PageText {
        PageText {
            lost: true,
            ..PageText::default()
        }
    }

    pub fn len(&self) -> usize {
        self.boxes.len()
    }

    /// The line nearest point `(x, y)` (points): nearest down the page, then across.
    fn line_near(&self, x: f32, y: f32) -> Option<&Range<usize>> {
        let off = |lo: f32, hi: f32, v: f32| (lo - v).max(v - hi).max(0.0);
        let (range, _) = self.lines.iter().min_by(|(_, a), (_, b)| {
            let key = |r: &[f32; 4]| (off(r[1], r[3], y), off(r[0], r[2], x));
            key(a)
                .partial_cmp(&key(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })?;
        Some(range)
    }

    /// The caret on the glyphs `line` before the first glyph whose middle is right of `x`, else
    /// at its end.
    fn caret_on(&self, line: &Range<usize>, x: f32) -> usize {
        line.clone()
            .find(|&i| (self.boxes[i][0] + self.boxes[i][2]) / 2.0 > x)
            .unwrap_or(line.end)
    }

    /// The caret nearest point `(x, y)` (points): on the nearest line, before the first glyph
    /// whose middle is right of `x`, else at the line's end.
    pub fn caret_at(&self, x: f32, y: f32) -> usize {
        self.line_near(x, y)
            .map_or(0, |line| self.caret_on(line, x))
    }

    /// The glyphs of the word under point `(x, y)` on the nearest line, with the white space
    /// after it ([`words::word_span_at`]).
    pub fn word_at(&self, x: f32, y: f32) -> Range<usize> {
        let Some(line) = self.line_near(x, y) else {
            return 0..0;
        };
        let g = (line.clone().find(|&i| self.boxes[i][2] > x)).unwrap_or(line.end - 1);
        let w = self.glyphs(words::word_span_at(&self.text, self.at[g]));
        w.start.max(line.start)..w.end.min(line.end)
    }

    /// The glyphs of the line nearest point `(x, y)`.
    pub fn line_at(&self, x: f32, y: f32) -> Range<usize> {
        self.line_near(x, y).cloned().unwrap_or(0..0)
    }

    /// The line holding caret `c`: the one whose first glyph it is before, or the last.
    fn line_of(&self, c: usize) -> Option<usize> {
        let last = self.lines.len().checked_sub(1)?;
        Some((self.lines.partition_point(|(r, _)| r.end <= c)).min(last))
    }

    /// The box of the line holding caret `c`, points.
    pub fn line_box(&self, c: usize) -> Option<[f32; 4]> {
        Some(self.lines[self.line_of(c)?].1)
    }

    /// Caret `c` moved a glyph, or with `word` a word ([`words::word_left`] and
    /// [`words::word_right`]), right or left; None past the page's start or end.
    pub fn step(&self, c: usize, right: bool, word: bool) -> Option<usize> {
        let c = c.min(self.len());
        if (right && c == self.len()) || (!right && c == 0) {
            return None;
        }
        Some(match (right, word) {
            (true, false) => c + 1,
            (false, false) => c - 1,
            (true, true) => self.caret_of(words::word_right(&self.text, self.at[c])),
            (false, true) => self.caret_of(words::word_left(&self.text, self.at[c])),
        })
    }

    /// Caret `c` moved to the line below or above, nearest the x it is at; None past the page's
    /// last or first line.
    pub fn line_step(&self, c: usize, down: bool) -> Option<usize> {
        let k = self.line_of(c)?;
        let to = match down {
            true => k + 1,
            false => k.checked_sub(1)?,
        };
        let (line, _) = self.lines.get(to)?;
        Some(self.caret_on(line, self.x_of(c)))
    }

    /// Where caret `c` stands across the page, points.
    pub fn x_of(&self, c: usize) -> f32 {
        match self.boxes.get(c) {
            Some(b) => b[0],
            None => self.boxes.last().map_or(0.0, |b| b[2]),
        }
    }

    /// The caret before the first glyph whose text starts at or after byte `b` of the text.
    fn caret_of(&self, b: usize) -> usize {
        self.at[..self.len()].partition_point(|&o| o < b)
    }

    /// The text of the glyphs `range` covers, with the breaks between them.
    pub fn text(&self, range: Range<usize>) -> &str {
        let (a, b) = (range.start.min(self.len()), range.end.min(self.len()));
        match a < b {
            true => &self.text[self.at[a]..self.at[b]],
            false => "",
        }
    }

    /// The boxes the glyphs `range` covers fill, one per line.
    pub fn boxes(&self, range: Range<usize>) -> Vec<[f32; 4]> {
        let first = self
            .lines
            .partition_point(|(line, _)| line.end <= range.start);
        let mut out = Vec::new();
        for (line, r) in &self.lines[first..] {
            if line.start >= range.end {
                break;
            }
            let (a, b) = (line.start.max(range.start), line.end.min(range.end));
            if a >= b {
                continue;
            }
            let (x0, x1) = (self.boxes[a][0], self.boxes[b - 1][2]);
            out.push([x0.min(x1), r[1], x0.max(x1), r[3]]);
        }
        out
    }

    /// The first match of `query` whose glyphs start at or after `from` (`down`), or the last
    /// that ends at or before it, as the glyphs it covers ([`PageText::hits`]).
    pub fn find(
        &self,
        query: &str,
        match_case: bool,
        from: usize,
        down: bool,
    ) -> Option<Range<usize>> {
        let mut hits = self.hits(query, match_case).into_iter();
        match down {
            true => hits.find(|g| g.start >= from),
            false => hits.rfind(|g| g.end <= from),
        }
    }

    /// Every match of `query` in the text, in order, as the glyphs each covers. Text and query
    /// are compared as [`folded`] leaves them.
    pub fn hits(&self, query: &str, match_case: bool) -> Vec<Range<usize>> {
        let needle: Vec<char> = (folded(query, match_case).into_iter())
            .map(|(_, c)| c)
            .collect();
        let n = needle.len();
        if n == 0 {
            return Vec::new();
        }
        let hay = folded(&self.text, match_case);
        let marks = CanonicalCombiningClassMapBorrowed::new();
        let marked = |at: usize| hay.get(at).is_some_and(|(_, c)| marks.get_u8(*c) != 0);
        (0..hay.len().saturating_sub(n - 1))
            .filter(|&s| {
                hay[s..s + n]
                    .iter()
                    .map(|(_, c)| *c)
                    .eq(needle.iter().copied())
                    && !marked(s + n)
            })
            .map(|s| self.glyphs(hay[s].0.start..hay[s + n - 1].0.end))
            .filter(|g| !g.is_empty())
            .collect()
    }

    /// The glyphs whose text the bytes `bytes` of the text touch; a range that starts on an
    /// inserted space or line break starts at the glyph after it.
    fn glyphs(&self, bytes: Range<usize>) -> Range<usize> {
        let starts = &self.at[..self.len()];
        let inside = (starts.partition_point(|&o| o <= bytes.start).checked_sub(1))
            .filter(|&i| bytes.start < starts[i] + usize::from(self.lens[i]));
        let first = inside.unwrap_or_else(|| starts.partition_point(|&o| o < bytes.start));
        first..starts.partition_point(|&o| o < bytes.end)
    }
}

/// `s` as Find compares it, each char with the bytes of `s` it came from: its compatibility
/// decomposition (a ligature its letters, a no-break space a space, an accented letter the
/// letter and its marks). Unless `match_case`, lower-cased and without its [`accent`]s, so an
/// accented letter matches its bare letter; a match that a mark it keeps follows is none
/// ([`PageText::hits`]). A line break is a space, and the zero-width joiner and non-joiner
/// are passed over.
fn folded(s: &str, match_case: bool) -> Vec<(Range<usize>, char)> {
    let nfkd = DecomposingNormalizerBorrowed::new_nfkd();
    let mut out = Vec::with_capacity(s.len());
    let mut buf = [0; 4];
    for (i, c) in s.char_indices() {
        let from = i..i + c.len_utf8();
        match c {
            '\u{200c}' | '\u{200d}' => {}
            '\n' => out.push((from, ' ')),
            _ => {
                for d in nfkd.normalize(c.encode_utf8(&mut buf)).chars() {
                    match match_case {
                        true => out.push((from.clone(), d)),
                        false if accent(d) => {}
                        false => out.extend(d.to_lowercase().map(|l| (from.clone(), l))),
                    }
                }
            }
        }
    }
    out
}

/// Whether `c` is in a Combining Diacritical Marks block: the accents a search without Match
/// case drops. Other scripts' marks (a virama, a Thai tone mark) stay, as they change the word.
fn accent(c: char) -> bool {
    matches!(
        c,
        '\u{300}'..='\u{36f}'
            | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}'
            | '\u{20d0}'..='\u{20ff}'
            | '\u{fe20}'..='\u{fe2f}'
    )
}

/// Pages' text layers by page, at most `cap` bytes of them: past it the least recently read
/// page goes first, but never one the viewer still wants.
pub struct Texts {
    pages: HashMap<u32, (PageText, u64)>,
    bytes: usize,
    cap: usize,
    clock: u64,
}

impl Texts {
    pub fn new(cap: usize) -> Texts {
        Texts {
            pages: HashMap::new(),
            bytes: 0,
            cap,
            clock: 0,
        }
    }

    pub fn get(&self, page: u32) -> Option<&PageText> {
        self.pages.get(&page).map(|(t, _)| t)
    }

    pub fn contains(&self, page: u32) -> bool {
        self.pages.contains_key(&page)
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn cap(&self) -> usize {
        self.cap
    }

    /// The bytes page `page`'s text takes; 0 when it is not held.
    pub fn bytes_of(&self, page: u32) -> usize {
        self.get(page).map_or(0, PageText::bytes)
    }

    pub fn clear(&mut self) {
        self.pages.clear();
        self.bytes = 0;
    }

    /// Takes `t` as page `page`'s text, then drops the least recently read pages past the
    /// cap, but for `page` and the pages in `keep`.
    pub fn insert(&mut self, page: u32, t: PageText, keep: &[u32]) {
        self.clock += 1;
        self.bytes += t.bytes();
        if let Some((old, _)) = self.pages.insert(page, (t, self.clock)) {
            self.bytes -= old.bytes();
        }
        while self.bytes > self.cap {
            let Some(gone) = (self.pages.iter())
                .filter(|(p, _)| **p != page && !keep.contains(p))
                .min_by_key(|(_, (_, used))| *used)
                .map(|(p, _)| *p)
            else {
                break;
            };
            if let Some((t, _)) = self.pages.remove(&gone) {
                self.bytes -= t.bytes();
            }
        }
    }
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Glyphs of `lines` set on lines 20 pt apart from the top, letters 6 pt wide on a 10 pt
    /// line, words a letter apart.
    fn page(lines: &[&str]) -> PageText {
        let mut g = Vec::new();
        for (row, line) in lines.iter().enumerate() {
            let y = 10.0 + 20.0 * row as f32;
            let mut x = 10.0;
            for c in line.chars() {
                if c != ' ' {
                    g.push(Glyph {
                        text: c.to_string(),
                        rect: [x, y, x + 6.0, y + 10.0],
                    });
                }
                x += 6.0;
            }
        }
        PageText::new(g)
    }

    #[test]
    fn lines_and_words_are_read_from_where_the_glyphs_sit() {
        let t = page(&["one two", "three"]);
        assert_eq!(t.text(0..t.len()), "one two\nthree");
        assert_eq!(
            t.text(3..6),
            "two\n",
            "a range takes the break before the glyph after it"
        );
        assert_eq!(
            t.text(Range { start: 4, end: 2 }),
            "",
            "a reversed range is empty"
        );
    }

    #[test]
    fn a_glyph_that_spaces_itself_gets_no_second_space() {
        let g = |text: &str, x: f32| Glyph {
            text: text.into(),
            rect: [x, 0.0, x + 6.0, 10.0],
        };
        let t = PageText::new(vec![g("a", 0.0), g(" ", 20.0), g("b", 40.0)]);
        assert_eq!(t.text(0..3), "a b");
    }

    #[test]
    fn a_point_takes_the_caret_on_the_nearest_line_by_the_glyph_middles() {
        let t = page(&["one two", "three"]);
        assert_eq!(t.caret_at(12.0, 15.0), 0, "left half of the o");
        assert_eq!(t.caret_at(14.0, 15.0), 1, "right half of the o");
        assert_eq!(t.caret_at(500.0, 15.0), 6, "past the line's end");
        assert_eq!(t.caret_at(0.0, 34.0), 6, "left of the second line");
        assert_eq!(t.caret_at(20.0, 500.0), 8, "below the last line, by x");
        assert_eq!(t.caret_at(0.0, 0.0), 0);
        assert_eq!(PageText::default().caret_at(1.0, 1.0), 0);
    }

    #[test]
    fn a_range_fills_a_box_per_line() {
        let t = page(&["one two", "three"]);
        assert_eq!(
            t.boxes(4..8),
            [[40.0, 10.0, 52.0, 20.0], [10.0, 30.0, 22.0, 40.0]]
        );
    }

    #[test]
    fn find_steps_down_and_up_by_case_and_across_a_line_break() {
        let t = page(&["One two one", "two"]);
        assert_eq!(t.find("one", false, 0, true), Some(0..3));
        assert_eq!(t.find("one", false, 1, true), Some(6..9));
        assert_eq!(t.find("One", true, 1, true), None);
        assert_eq!(t.find("one", false, 9, false), Some(6..9));
        assert_eq!(t.find("one", false, 8, false), Some(0..3));
        assert_eq!(
            t.find("one two", false, 1, true),
            Some(6..12),
            "the break is a space"
        );
        assert_eq!(t.find("", false, 0, true), None);
    }

    #[test]
    fn find_takes_a_match_inside_a_glyph_of_several_letters_whole() {
        let g = |text: &str, x: f32| Glyph {
            text: text.into(),
            rect: [x, 0.0, x + 6.0, 10.0],
        };
        let t = PageText::new(vec![g("o", 0.0), g("ffi", 6.0), g("c", 12.0), g("e", 18.0)]);
        assert_eq!(t.find("fice", false, 0, true), Some(1..4));
        assert_eq!(t.find("fi", false, 0, true), Some(1..2));
    }

    #[test]
    fn find_starts_a_match_on_an_inserted_space_at_the_glyph_after_it() {
        let t = page(&["one two", "three"]);
        assert_eq!(t.find(" two", false, 0, true), Some(3..6));
        assert_eq!(
            t.find(" three", false, 0, true),
            Some(6..11),
            "a line break"
        );
    }

    #[test]
    fn find_passes_over_the_joiners_the_text_keeps() {
        let g = |text: &str, x: f32| Glyph {
            text: text.into(),
            rect: [x, 0.0, x + 6.0, 10.0],
        };
        let t = PageText::new(vec![g("a\u{200c}", 0.0), g("b", 6.0)]);
        assert_eq!(t.text, "a\u{200c}b");
        assert_eq!(t.find("ab", false, 0, true), Some(0..2));
    }

    #[test]
    fn find_matches_ligatures_accents_and_no_break_spaces_by_their_letters() {
        let g = |text: &str, x: f32| Glyph {
            text: text.into(),
            rect: [x, 0.0, x + 6.0, 10.0],
        };
        let t = PageText::new(vec![
            g("\u{fb01}", 0.0),
            g("e", 6.0),
            g("\u{301}", 12.0),
            g("\u{a0}", 18.0),
            g("X", 24.0),
        ]);
        assert_eq!(t.find("fi", false, 0, true), Some(0..1), "a ligature");
        assert_eq!(t.find("f", false, 0, true), Some(0..1), "half a ligature");
        assert_eq!(
            t.find("\u{e9}", true, 0, true),
            Some(1..3),
            "a composed accent"
        );
        assert_eq!(t.find("\u{e9}", false, 0, true), Some(1..2), "its letter");
        assert_eq!(
            t.find("\u{e9} x", false, 0, true),
            Some(1..5),
            "a no-break space"
        );
        assert_eq!(t.find("\u{fb01}", true, 0, true), Some(0..1));
        assert_eq!(t.find(" x", true, 0, true), None, "the case kept");
    }

    #[test]
    fn match_case_keeps_accents_apart_and_without_it_they_fold_to_their_letters() {
        let t = page(&["r\u{e9}sum\u{e9} resume"]);
        assert_eq!(t.hits("resume", false), [0..6, 6..12]);
        assert_eq!(t.hits("R\u{c9}SUM\u{c9}", false), [0..6, 6..12]);
        assert_eq!(t.hits("resume", true), vec![6..12]);
        assert_eq!(t.hits("r\u{e9}sum\u{e9}", true), vec![0..6]);
        assert_eq!(t.hits("re", true), vec![6..8], "the e of an \u{e9} is no e");
        let t = page(&["\u{915}\u{94d} \u{915}"]);
        assert_eq!(t.hits("\u{915}", false), vec![2..3], "a virama stays");
        assert_eq!(t.hits("\u{915}\u{94d}", false), vec![0..2]);
    }

    #[test]
    fn hits_are_every_match_in_order() {
        let t = page(&["one two one", "one"]);
        assert_eq!(t.hits("ONE", false), [0..3, 6..9, 9..12]);
        assert!(t.hits("", false).is_empty());
    }

    #[test]
    fn texts_hold_their_budget_dropping_the_page_read_longest_ago_but_those_kept() {
        let one = page(&["abc"]).bytes();
        let mut t = Texts::new(3 * one);
        for p in 0..5 {
            t.insert(p, page(&["abc"]), &[0]);
        }
        assert_eq!(t.bytes(), 3 * one);
        let held: Vec<bool> = (0..5).map(|p| t.contains(p)).collect();
        assert_eq!(
            held,
            [true, false, false, true, true],
            "the kept page stays"
        );
        t.insert(9, page(&["a long line of text"; 4]), &[]);
        assert!(t.contains(9), "the page read last stays past the cap");
        assert!(!t.contains(0), "and drops the pages kept before");
    }
}
