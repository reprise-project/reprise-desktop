//! A page's text layer, built from the glyphs the renderer reads off it ([`proto::Glyph`]) in the
//! order the page draws them. A glyph whose middle falls outside the line so far, or that steps
//! back left past the line's last glyph, starts a new line; a gap wider than [`WORD_GAP`] ems
//! between two glyphs on a line is a space. The layer maps a point on the page to a caret
//! between glyphs, the glyphs between two carets to their text and their boxes, and finds a
//! query in the text. [`Texts`] holds the layers read within a budget.

use std::collections::HashMap;
use std::ops::Range;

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

    /// The caret nearest point `(x, y)` (points): on the nearest line, before the first glyph
    /// whose middle is right of `x`, else at the line's end.
    pub fn caret_at(&self, x: f32, y: f32) -> usize {
        let off = |lo: f32, hi: f32, v: f32| (lo - v).max(v - hi).max(0.0);
        let Some((range, _)) = self.lines.iter().min_by(|(_, a), (_, b)| {
            let key = |r: &[f32; 4]| (off(r[1], r[3], y), off(r[0], r[2], x));
            key(a)
                .partial_cmp(&key(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        }) else {
            return 0;
        };
        range
            .clone()
            .find(|&i| (self.boxes[i][0] + self.boxes[i][2]) / 2.0 > x)
            .unwrap_or(range.end)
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
        let mut out = Vec::new();
        for (line, r) in &self.lines {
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
    /// that ends at or before it, as the glyphs it covers. A line break matches a space, and the
    /// zero-width joiner and non-joiner are passed over.
    pub fn find(
        &self,
        query: &str,
        match_case: bool,
        from: usize,
        down: bool,
    ) -> Option<Range<usize>> {
        let fold = |c: char| match (c == '\n', match_case) {
            (true, _) => ' ',
            (false, true) => c,
            (false, false) => c.to_lowercase().next().unwrap_or(c),
        };
        let joiner = |c: &char| matches!(c, '\u{200c}' | '\u{200d}');
        let needle: Vec<char> = query.chars().filter(|c| !joiner(c)).map(fold).collect();
        if needle.is_empty() {
            return None;
        }
        let hay: Vec<(usize, char)> = (self.text.char_indices())
            .filter(|(_, c)| !joiner(c))
            .map(|(i, c)| (i, fold(c)))
            .collect();
        let glyphs = |bytes: Range<usize>| {
            let starts = &self.at[..self.len()];
            let inside = (starts.partition_point(|&o| o <= bytes.start).checked_sub(1))
                .filter(|&i| bytes.start < starts[i] + usize::from(self.lens[i]));
            let first = inside.unwrap_or_else(|| starts.partition_point(|&o| o < bytes.start));
            first..starts.partition_point(|&o| o < bytes.end)
        };
        let mut hits = (0..hay.len().saturating_sub(needle.len() - 1))
            .filter(|&s| {
                hay[s..s + needle.len()]
                    .iter()
                    .map(|(_, c)| *c)
                    .eq(needle.iter().copied())
            })
            .map(|s| {
                let end = hay
                    .get(s + needle.len())
                    .map_or(self.text.len(), |(i, _)| *i);
                glyphs(hay[s].0..end)
            })
            .filter(|g| !g.is_empty());
        match down {
            true => hits.find(|g| g.start >= from),
            false => hits.rfind(|g| g.end <= from),
        }
    }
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
