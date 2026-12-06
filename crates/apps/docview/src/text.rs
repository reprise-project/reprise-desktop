//! A page's text layer, built from the glyphs the renderer reads off it ([`proto::Glyph`]).
//!
//! Lines are grouped in the order the page draws its glyphs. A glyph across the page joins the
//! line so far when its middle falls inside the line's height and it does not step back left
//! past the line's last glyph, or steps left right next to the line's left edge or its last
//! glyph where either is right-to-left (text drawn in reading order); a glyph starting a
//! left-to-right run there also joins by the run's right end, a shorter step ([`RUN_GAP`]).
//! A glyph that writes down the page joins the column so far when its middle falls inside the
//! column's width and it does not step back up. A gap wider than [`WORD_GAP`] ems between two
//! glyphs of a line is a space.
//!
//! The text is kept in reading order. A line holding right-to-left letters drawn left to right
//! (visual order) is turned around. A right-to-left line, one whose letters at both ends read
//! right to left (or, when the ends differ, most of its letters), reads from its right end,
//! left-to-right runs in it (Latin words, numbers) from their left, numbers with no Latin
//! letter among them, each on its own unless one separator (`-`, `,`, `.`, ...) joins them,
//! with the signs next to it (`%`, `$`, `°`, ...) unless it is Arabic (Arabic-Indic digits, or
//! after an Arabic letter); any other line reads from its left, each right-to-left run from
//! its right. Columns that follow one another over the same height read right to left.
//! Mirrored brackets and runs nested deeper than one level stay in the order this gives.
//!
//! The layer maps a point on the page to a caret between glyphs or to the word or line under it,
//! the glyphs between two carets to their text and their boxes, and finds a query in the text.
//! [`Texts`] holds the layers read within a budget.

use std::collections::HashMap;
use std::ops::Range;

use icu_normalizer::DecomposingNormalizerBorrowed;
use icu_normalizer::properties::CanonicalCombiningClassMapBorrowed;

use reprisekit::textedit::words;

use crate::proto::Glyph;

/// The gap between two glyphs of a line that reads as a space, in ems of the line's height.
const WORD_GAP: f32 = 0.15;
/// How far left of the line's last glyph a right-to-left glyph drawn in reading order may
/// start, ems.
const RTL_STEP: f32 = 3.0;
/// How far left of a right-to-left line a left-to-right run in it (a number, a Latin word)
/// may end, ems: under a column gutter, so a column beside the line stays apart. A run whose
/// first glyph ends within [`RTL_STEP`] ems joins as a glyph does.
const RUN_GAP: f32 = 1.5;

/// The bytes of text layers a viewer holds, past the pages it still wants.
pub const TEXT_BYTES: usize = 64 << 20;

#[derive(Debug, Default)]
pub struct PageText {
    /// The renderer could not read the page: it has no glyphs.
    pub lost: bool,
    /// Each glyph's box, points, in reading order.
    boxes: Vec<[f32; 4]>,
    /// The page's text, with the spaces and line breaks the glyphs' places imply.
    text: String,
    /// Where each glyph's text starts in `text`, then the text's length.
    at: Vec<usize>,
    /// Each glyph's own text's length, bytes: a space or line break after it was inserted.
    lens: Vec<u8>,
    lines: Vec<Line>,
}

#[derive(Debug)]
struct Line {
    glyphs: Range<usize>,
    rect: [f32; 4],
    /// A column of text written down the page.
    down: bool,
}

/// Which way a glyph's letters read.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Dir {
    Ltr,
    Rtl,
    /// Spaces, punctuation, marks: the way of the letters around them.
    Neutral,
}

/// The way `s` reads: that of its first letter or digit.
fn dir(s: &str) -> Dir {
    s.chars()
        .find_map(|c| match c {
            _ if c.is_numeric() => Some(Dir::Ltr),
            '\u{590}'..='\u{8ff}'
            | '\u{fb1d}'..='\u{fdff}'
            | '\u{fe70}'..='\u{feff}'
            | '\u{10800}'..='\u{10fff}'
            | '\u{1e800}'..='\u{1efff}' => Some(Dir::Rtl),
            _ if c.is_alphabetic() => Some(Dir::Ltr),
            _ => None,
        })
        .unwrap_or(Dir::Neutral)
}

/// A line's glyphs in drawing order, each with whether a gap that reads as a space comes before
/// it; its box and whether it is a column.
struct Drawn {
    glyphs: Vec<(usize, bool)>,
    rect: [f32; 4],
    down: bool,
}

/// `glyphs` grouped into lines and columns in drawing order (see the module doc), columns that
/// follow one another over the same height ordered right to left.
fn group(glyphs: &[Glyph]) -> Vec<Drawn> {
    let mut lines: Vec<Drawn> = Vec::new();
    for (i, g) in glyphs.iter().enumerate() {
        let r = g.rect;
        let joined = lines.last_mut().and_then(|line| {
            let &(prev, _) = line.glyphs.last()?;
            let (last, l) = (glyphs[prev].rect, line.rect);
            if line.down != g.vertical {
                return None;
            }
            let (on, gap, em) = if line.down {
                let em = (l[2] - l[0]).max(r[2] - r[0]).max(f32::EPSILON);
                let mid = (r[0] + r[2]) / 2.0;
                let on = (l[0]..=l[2]).contains(&mid) && r[1] >= last[1] - em / 2.0;
                (on, r[1] - last[3], em)
            } else {
                let em = (l[3] - l[1]).max(r[3] - r[1]).max(f32::EPSILON);
                let mid = (r[1] + r[3]) / 2.0;
                let rtl = dir(&g.text) == Dir::Rtl || dir(&glyphs[prev].text) == Dir::Rtl;
                let forward = r[0] >= last[0] - em / 2.0;
                let run = rtl && !forward && dir(&g.text) != Dir::Rtl;
                let (end, step) = match run {
                    true => (run_end(&glyphs[i..], l, em), RUN_GAP),
                    false => (r[2], RTL_STEP),
                };
                let window = |step: f32| -em / 2.0..=step * em;
                let (from_line, from_last) = (l[0] - end, last[0] - end);
                let back = match rtl && window(step).contains(&from_line) {
                    true => from_line,
                    false => from_last,
                };
                let short = run && window(RTL_STEP).contains(&(last[0] - r[2]));
                let reading = rtl && (window(step).contains(&back) || short);
                let on = (l[1]..=l[3]).contains(&mid) && (forward || reading);
                (on, (r[0] - last[2]).max(back), em)
            };
            on.then(|| {
                let spaced = glyphs[prev].text.ends_with(char::is_whitespace)
                    || g.text.starts_with(char::is_whitespace);
                line.glyphs.push((i, gap > WORD_GAP * em && !spaced));
                line.rect = union(l, r);
            })
        });
        if joined.is_none() {
            lines.push(Drawn {
                glyphs: vec![(i, false)],
                rect: r,
                down: g.vertical,
            });
        }
    }
    let mut start = 0;
    while start < lines.len() {
        let mut end = start + 1;
        if lines[start].down {
            let (mut top, mut bottom) = (lines[start].rect[1], lines[start].rect[3]);
            while let Some(next) = lines.get(end).filter(|l| l.down)
                && next.rect[1] <= bottom
                && next.rect[3] >= top
            {
                (top, bottom) = (top.min(next.rect[1]), bottom.max(next.rect[3]));
                end += 1;
            }
            lines[start..end]
                .sort_by(|a, b| (b.rect[0] + b.rect[2]).total_cmp(&(a.rect[0] + a.rect[2])));
        }
        start = end;
    }
    lines
}

/// The right end of the glyphs from `glyphs[0]` on that are not right-to-left and step on
/// rightwards inside the height of line `l`, less than [`RTL_STEP`] ems apart: a number or
/// Latin word drawn left to right.
fn run_end(glyphs: &[Glyph], l: [f32; 4], em: f32) -> f32 {
    let mut last = glyphs[0].rect;
    let mut end = last[2];
    for g in &glyphs[1..] {
        let r = g.rect;
        let mid = (r[1] + r[3]) / 2.0;
        if g.vertical
            || dir(&g.text) == Dir::Rtl
            || !(l[1]..=l[3]).contains(&mid)
            || r[0] < last[0] - em / 2.0
            || r[0] - last[2] > RTL_STEP * em
        {
            break;
        }
        end = end.max(r[2]);
        last = r;
    }
    end
}

/// One place on a line: a glyph, or a space its gap reads as.
#[derive(Clone, Copy)]
enum Item {
    Glyph(usize),
    Space,
}

/// The glyphs of `line`, a line across the page, in reading order, each with whether a space
/// comes before it (see the module doc).
fn reading_order(glyphs: &[Glyph], line: &Drawn) -> Vec<(usize, bool)> {
    let text_of = |item: &Item| match item {
        Item::Glyph(i) => glyphs[*i].text.as_str(),
        Item::Space => " ",
    };
    let sign = |item: &Item| {
        let t = text_of(item);
        !t.is_empty() && t.chars().all(number_sign)
    };
    let separator = |item: &Item| {
        matches!(
            text_of(item),
            "+" | "-" | "\u{2212}" | "." | "," | "/" | ":"
        )
    };
    let mut steps = 0i32;
    for w in line.glyphs.windows(2) {
        let (a, b) = (&glyphs[w[0].0], &glyphs[w[1].0]);
        if dir(&a.text) == Dir::Rtl && dir(&b.text) == Dir::Rtl {
            steps += if b.rect[0] >= a.rect[0] { 1 } else { -1 };
        }
    }
    let letters: Vec<Dir> = (line.glyphs.iter())
        .filter(|(i, _)| !glyphs[*i].text.starts_with(char::is_numeric))
        .map(|(i, _)| dir(&glyphs[*i].text))
        .filter(|d| *d != Dir::Neutral)
        .collect();
    let rtl = letters.iter().filter(|d| **d == Dir::Rtl).count();
    if rtl == 0 || steps < 0 {
        return line.glyphs.clone();
    }
    let rtl_line = match (letters.first(), letters.last()) {
        (Some(a), Some(b)) if a == b => *a == Dir::Rtl,
        _ => 2 * rtl > letters.len(),
    };
    // Each place with its way and whether it is part of a number.
    let mut items: Vec<(Item, Dir, bool)> = Vec::new();
    for &(i, spaced) in &line.glyphs {
        if spaced {
            items.push((Item::Space, Dir::Neutral, false));
        }
        let t = &glyphs[i].text;
        items.push((Item::Glyph(i), dir(t), t.starts_with(char::is_numeric)));
    }
    let keep = match rtl_line {
        true => {
            items.reverse();
            Dir::Ltr
        }
        false => Dir::Rtl,
    };
    // Signs next to a European number join it, as the number reads left to right; after an
    // Arabic letter, or with Arabic-Indic digits, the number is Arabic and its signs stay apart.
    let mut k = 0;
    // The last letter before `k`: signs and numbers are none.
    let mut letter = None;
    while k < items.len() {
        if !sign(&items[k].0) {
            if items[k].1 != Dir::Neutral && !items[k].2 {
                letter = Some(text_of(&items[k].0));
            }
            k += 1;
            continue;
        }
        let mut e = k;
        while e + 1 < items.len() && sign(&items[e + 1].0) {
            e += 1;
        }
        let numbers =
            [k.checked_sub(1), Some(e + 1)].map(|j| j.and_then(|j| items.get(j)).filter(|n| n.2));
        let european = numbers
            .iter()
            .flatten()
            .all(|n| !text_of(&n.0).chars().any(arabic_digit));
        if numbers.iter().any(Option::is_some) && european && !letter.is_some_and(arabic) {
            for item in &mut items[k..=e] {
                (item.1, item.2) = (Dir::Ltr, true);
            }
        }
        k = e + 1;
    }
    let mut i = 0;
    while i < items.len() {
        if items[i].1 != keep {
            i += 1;
            continue;
        }
        let mut end = i;
        for (j, item) in items.iter().enumerate().skip(i + 1) {
            match item.1 {
                Dir::Neutral => {}
                d if d == keep => end = j,
                _ => break,
            }
        }
        let letters = (items[i..=end].iter()).any(|&(_, d, number)| d == Dir::Ltr && !number);
        if keep == Dir::Ltr && !letters {
            let mut a = i;
            while a <= end {
                let mut b = a;
                loop {
                    if b < end && items[b + 1].1 == Dir::Ltr {
                        b += 1;
                    } else if b + 1 < end
                        && separator(&items[b + 1].0)
                        && items[b + 2].1 == Dir::Ltr
                    {
                        b += 2;
                    } else {
                        break;
                    }
                }
                items[a..=b].reverse();
                a = b + 1;
                while a <= end && items[a].1 != Dir::Ltr {
                    a += 1;
                }
            }
        } else {
            items[i..=end].reverse();
        }
        i = end + 1;
    }
    let mut out = Vec::with_capacity(line.glyphs.len());
    let mut spaced = false;
    for (item, ..) in items {
        match item {
            Item::Space => spaced = !out.is_empty(),
            Item::Glyph(g) => {
                out.push((g, spaced));
                spaced = false;
            }
        }
    }
    out
}

/// A sign that is part of a European number next to it: the common signs of Unicode's bidi
/// class ET (`%`, `$`, `°`, ...).
fn number_sign(c: char) -> bool {
    matches!(
        c,
        '#' | '$'
            | '%'
            | '\u{a2}'..='\u{a5}'
            | '\u{b0}'
            | '\u{b1}'
            | '\u{2030}'..='\u{2034}'
            | '\u{20a0}'..='\u{20cf}'
            | '\u{2213}'
            | '\u{fe5f}'
            | '\u{fe69}'
            | '\u{fe6a}'
            | '\u{ff03}'..='\u{ff05}'
            | '\u{ffe0}'
            | '\u{ffe1}'
            | '\u{ffe5}'
            | '\u{ffe6}'
    )
}

/// Whether `s` holds an Arabic letter: a number after one is an Arabic number.
fn arabic(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c, '\u{600}'..='\u{7bf}' | '\u{860}'..='\u{8ff}' | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
            && !c.is_numeric()
    })
}

/// An Arabic-Indic digit, which always reads as an Arabic number.
fn arabic_digit(c: char) -> bool {
    matches!(c, '\u{660}'..='\u{669}')
}

/// How far `v` lies outside `lo..=hi`.
fn off(lo: f32, hi: f32, v: f32) -> f32 {
    (lo - v).max(v - hi).max(0.0)
}

impl PageText {
    pub fn new(mut glyphs: Vec<Glyph>) -> PageText {
        let mut t = PageText::default();
        for line in group(&glyphs) {
            let order = match line.down {
                true => line.glyphs.clone(),
                false => reading_order(&glyphs, &line),
            };
            if !t.lines.is_empty() {
                t.text.push('\n');
            }
            let first = t.boxes.len();
            for (g, spaced) in order {
                let g = std::mem::take(&mut glyphs[g]);
                if spaced
                    && !t.text.ends_with(char::is_whitespace)
                    && !g.text.starts_with(char::is_whitespace)
                {
                    t.text.push(' ');
                }
                t.at.push(t.text.len());
                t.lens.push(u8::try_from(g.text.len()).unwrap_or(u8::MAX));
                t.text.push_str(&g.text);
                t.boxes.push(g.rect);
            }
            t.lines.push(Line {
                glyphs: first..t.boxes.len(),
                rect: line.rect,
                down: line.down,
            });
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
            + self.lines.capacity() * size_of::<Line>()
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

    /// How many glyphs the lines meeting box `r` (points) hold.
    pub fn glyphs_in(&self, r: [f32; 4]) -> usize {
        (self.lines.iter())
            .filter(|l| {
                l.rect[0] < r[2] && r[0] < l.rect[2] && l.rect[1] < r[3] && r[1] < l.rect[3]
            })
            .map(|l| l.glyphs.len())
            .sum()
    }

    /// Whether glyph `i` reads right to left.
    fn rtl(&self, i: usize) -> bool {
        let at = self.at[i];
        dir(&self.text[at..at + usize::from(self.lens[i])]) == Dir::Rtl
    }

    /// The line nearest point `(x, y)` (points): nearest across its run, then along it.
    fn line_near(&self, x: f32, y: f32) -> Option<&Line> {
        let key = |l: &Line| {
            let r = l.rect;
            let (across, along) = (off(r[1], r[3], y), off(r[0], r[2], x));
            match l.down {
                true => (along, across),
                false => (across, along),
            }
        };
        self.lines.iter().min_by(|a, b| {
            key(a)
                .partial_cmp(&key(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    }

    /// The glyph of `line` under point `(x, y)`, else the nearest along the line.
    fn glyph_on(&self, line: &Line, x: f32, y: f32) -> usize {
        let along = |i: &usize| {
            let b = self.boxes[*i];
            match line.down {
                true => off(b[1], b[3], y),
                false => off(b[0], b[2], x),
            }
        };
        line.glyphs
            .clone()
            .min_by(|a, b| along(a).total_cmp(&along(b)))
            .unwrap_or(line.glyphs.start)
    }

    /// The caret on `line` at the side of the glyph under `(x, y)` the point is nearer, by
    /// which way the glyph reads.
    fn caret_on(&self, line: &Line, x: f32, y: f32) -> usize {
        if line.glyphs.is_empty() {
            return line.glyphs.end;
        }
        let i = self.glyph_on(line, x, y);
        let b = self.boxes[i];
        let before = match line.down {
            true => y < (b[1] + b[3]) / 2.0,
            false => (x < (b[0] + b[2]) / 2.0) != self.rtl(i),
        };
        if before { i } else { i + 1 }
    }

    /// The caret nearest point `(x, y)` (points): on the nearest line, at the nearer side of the
    /// glyph under the point or nearest it.
    pub fn caret_at(&self, x: f32, y: f32) -> usize {
        self.line_near(x, y)
            .map_or(0, |line| self.caret_on(line, x, y))
    }

    /// The glyphs of the word under point `(x, y)` on the nearest line, with the white space
    /// after it ([`words::word_span_at`]).
    pub fn word_at(&self, x: f32, y: f32) -> Range<usize> {
        let Some(line) = self.line_near(x, y) else {
            return 0..0;
        };
        let g = self.glyph_on(line, x, y);
        let w = self.glyphs(words::word_span_at(&self.text, self.at[g]));
        w.start.max(line.glyphs.start)..w.end.min(line.glyphs.end)
    }

    /// The glyphs of the line nearest point `(x, y)`.
    pub fn line_at(&self, x: f32, y: f32) -> Range<usize> {
        self.line_near(x, y)
            .map_or(0..0, |line| line.glyphs.clone())
    }

    /// The line holding caret `c`: the one whose first glyph it is before, or the last.
    fn line_of(&self, c: usize) -> Option<usize> {
        let last = self.lines.len().checked_sub(1)?;
        Some((self.lines.partition_point(|l| l.glyphs.end <= c)).min(last))
    }

    /// Where caret `c` stands, points: a stroke across its line, along a line or down a column.
    pub fn caret_box(&self, c: usize) -> Option<[f32; 4]> {
        let line = &self.lines[self.line_of(c)?];
        let ((x, y), r) = (self.spot(c), line.rect);
        Some(match line.down {
            true => [r[0], y, r[2], y],
            false => [x, r[1], x, r[3]],
        })
    }

    /// Caret `c` moved a glyph, or with `word` a word ([`words::word_left`] and
    /// [`words::word_right`]), on or back in reading order; None past the page's start or end.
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

    /// Caret `c` moved to the next or the previous line, nearest where it stands; None past the
    /// page's last or first line.
    pub fn line_step(&self, c: usize, down: bool) -> Option<usize> {
        let k = self.line_of(c)?;
        let to = match down {
            true => k + 1,
            false => k.checked_sub(1)?,
        };
        let line = self.lines.get(to)?;
        let (x, y) = self.spot(c);
        Some(self.caret_on(line, x, y))
    }

    /// Where caret `c` stands across the page, points.
    pub fn x_of(&self, c: usize) -> f32 {
        self.spot(c).0
    }

    /// Where caret `c` stands on the page, points: the edge of the glyph after it that reads
    /// first, at the middle of its line; the page's last caret after its last glyph.
    fn spot(&self, c: usize) -> (f32, f32) {
        let Some(line) = self.line_of(c).map(|k| &self.lines[k]) else {
            return (0.0, 0.0);
        };
        let (i, after) = match c < line.glyphs.end {
            true => (c, false),
            false => (line.glyphs.end - 1, true),
        };
        let (b, r) = (self.boxes[i], line.rect);
        match line.down {
            true => ((r[0] + r[2]) / 2.0, if after { b[3] } else { b[1] }),
            false => {
                let x = if self.rtl(i) != after { b[2] } else { b[0] };
                (x, (r[1] + r[3]) / 2.0)
            }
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

    /// The boxes the glyphs `range` covers fill, one per line: the span of its glyphs along the
    /// line, the line's height across it.
    pub fn boxes(&self, range: Range<usize>) -> Vec<[f32; 4]> {
        let first = self.lines.partition_point(|l| l.glyphs.end <= range.start);
        let mut out = Vec::new();
        for line in &self.lines[first..] {
            if line.glyphs.start >= range.end {
                break;
            }
            let (a, b) = (
                line.glyphs.start.max(range.start),
                line.glyphs.end.min(range.end),
            );
            if a >= b {
                continue;
            }
            let span = self.boxes[a..b]
                .iter()
                .fold(self.boxes[a], |s, &g| union(s, g));
            let r = line.rect;
            out.push(match line.down {
                true => [r[0], span[1], r[2], span[3]],
                false => [span[0], r[1], span[2], r[3]],
            });
        }
        out
    }

    /// The page's text, its lines broken by `\n`.
    pub fn all(&self) -> &str {
        &self.text
    }

    /// Where caret `c` stands in the text, bytes.
    pub fn byte_of(&self, c: usize) -> usize {
        self.at[c.min(self.len())]
    }

    /// Each line: the bytes of its text without its break, its box, and whether it is a column.
    pub fn line_texts(&self) -> impl Iterator<Item = (Range<usize>, [f32; 4], bool)> + '_ {
        self.lines.iter().map(|l| {
            let last = l.glyphs.end - 1;
            let bytes = self.at[l.glyphs.start]..self.at[last] + usize::from(self.lens[last]);
            (bytes, l.rect, l.down)
        })
    }

    /// The box byte `b` of the text is drawn in, points: its glyph's, or for an inserted space
    /// the gap between the glyphs either side of it, as wide as the line is across it.
    pub fn byte_box(&self, b: usize, down: bool) -> [f32; 4] {
        let Some(g) = self.at[..self.len()]
            .partition_point(|&o| o <= b)
            .checked_sub(1)
        else {
            return self.boxes.first().copied().unwrap_or_default();
        };
        let p = self.boxes[g];
        let Some(&n) = self
            .boxes
            .get(g + 1)
            .filter(|_| b >= self.at[g] + usize::from(self.lens[g]))
        else {
            return p;
        };
        let (lo, hi) = match down {
            true => (1, 3),
            false => (0, 2),
        };
        let line = self
            .line_of(g)
            .map_or(0..0, |k| self.lines[k].glyphs.clone());
        // A space beside glyphs reading against its way (a number in a right-to-left line) sits
        // beside them all: edge `end` of the glyphs from `k`, on or back, each `left` of the last.
        let edge = |k: usize, forward: bool, left: bool, end: usize| {
            let (mut k, mut e) = (k, self.boxes[k][end]);
            loop {
                let next = match forward {
                    true => k + 1,
                    false => k.wrapping_sub(1),
                };
                if !line.contains(&next) || (self.boxes[next][lo] < self.boxes[k][lo]) != left {
                    return e;
                }
                k = next;
                e = match end == lo {
                    true => e.min(self.boxes[k][lo]),
                    false => e.max(self.boxes[k][hi]),
                };
            }
        };
        let (from, to) = match (n[lo] >= p[hi], p[lo] >= n[hi]) {
            (true, _) => (edge(g, false, false, hi), edge(g + 1, true, true, lo)),
            (_, true) => (edge(g + 1, true, false, hi), edge(g, false, true, lo)),
            _ => (n[lo], n[lo]),
        };
        let mut gap = union(p, n);
        (gap[lo], gap[hi]) = (from, to);
        gap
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

    /// The pages held whose text could not be read.
    pub fn lost(&self) -> Vec<u32> {
        (self.pages.iter())
            .filter(|(_, (t, _))| t.lost)
            .map(|(&p, _)| p)
            .collect()
    }

    pub fn remove(&mut self, page: u32) {
        if let Some((t, _)) = self.pages.remove(&page) {
            self.bytes -= t.bytes();
        }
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
                        vertical: false,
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
            vertical: false,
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
            vertical: false,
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
            vertical: false,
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
            vertical: false,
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

    /// One glyph per char of `s` but spaces, 6 pt wide on a 10 pt line, from x 10 rightwards
    /// or, with `leftwards`, from x 200 leftwards.
    fn drawn(s: &str, leftwards: bool) -> Vec<Glyph> {
        let mut x = if leftwards { 194.0 } else { 10.0 };
        let mut g = Vec::new();
        for c in s.chars() {
            if c != ' ' {
                g.push(Glyph {
                    text: c.to_string(),
                    rect: [x, 0.0, x + 6.0, 10.0],
                    vertical: false,
                });
            }
            x += if leftwards { -6.0 } else { 6.0 };
        }
        g
    }

    fn reversed(s: &str) -> String {
        s.chars().rev().collect()
    }

    #[test]
    fn right_to_left_text_drawn_left_to_right_reads_from_its_right_end() {
        let read = |visual: &str| {
            let t = PageText::new(drawn(visual, false));
            t.text(0..t.len()).to_string()
        };
        let (peace, world) = (
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd}",
            "\u{5e2}\u{5d5}\u{5dc}\u{5dd}",
        );
        assert_eq!(
            read(&reversed(&format!("{peace} {world}"))),
            format!("{peace} {world}")
        );
        assert_eq!(
            read(&format!("123 {}", reversed(peace))),
            format!("{peace} 123"),
            "a number keeps its order"
        );
        assert_eq!(
            read(&format!("see {} {} now", reversed(world), reversed(peace))),
            format!("see {peace} {world} now"),
            "a right-to-left run in a left-to-right line"
        );
        assert_eq!(
            read(&format!("20 - 10 {}", reversed(peace))),
            format!("{peace} 10 - 20"),
            "numbers apart read right to left"
        );
        assert_eq!(
            read(&format!("1,000 {}", reversed(peace))),
            format!("{peace} 1,000"),
            "a separator keeps a number whole"
        );
    }

    #[test]
    fn a_right_to_left_line_drawn_in_reading_order_keeps_a_number_in_it() {
        let g = |c: char, x: f32| Glyph {
            text: c.to_string(),
            rect: [x, 0.0, x + 6.0, 10.0],
            vertical: false,
        };
        // The letters drawn leftwards from x 194, then the number left of them, left to right.
        let mut glyphs: Vec<Glyph> = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}"
            .chars()
            .enumerate()
            .map(|(k, c)| g(c, 194.0 - 6.0 * k as f32))
            .collect();
        glyphs.extend(
            "123"
                .chars()
                .enumerate()
                .map(|(k, c)| g(c, 152.0 + 6.0 * k as f32)),
        );
        let t = PageText::new(glyphs);
        assert_eq!(t.text(0..t.len()), "\u{5e9}\u{5dc}\u{5d5}\u{5dd} 123");
        assert_eq!(t.line_texts().count(), 1, "one line");
    }

    #[test]
    fn a_number_wider_than_the_reading_step_stays_on_its_right_to_left_line() {
        let g = |c: char, x: f32| Glyph {
            text: c.to_string(),
            rect: [x, 0.0, x + 6.0, 10.0],
            vertical: false,
        };
        let leftwards = |s: &str, from: f32| {
            (s.chars().enumerate())
                .map(|(k, c)| g(c, from - 6.0 * k as f32))
                .collect::<Vec<_>>()
        };
        let (peace, world, phone) = (
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd}",
            "\u{5e2}\u{5d5}\u{5dc}\u{5dd}",
            "0501234567",
        );
        // A word, the 60 pt number left of it drawn left to right, a word left of that.
        let mut glyphs = leftwards(peace, 194.0);
        glyphs.extend((phone.chars().enumerate()).map(|(k, c)| g(c, 110.0 + 6.0 * k as f32)));
        glyphs.extend(leftwards(world, 98.0));
        let t = PageText::new(glyphs);
        assert_eq!(t.line_texts().count(), 1, "one line");
        assert_eq!(t.text(0..t.len()), format!("{peace} {phone} {world}"));
        assert_eq!(
            t.byte_box(9, false),
            [110.0, 0.0, 116.0, 10.0],
            "the first digit"
        );
        assert_eq!(
            t.byte_box(8, false),
            [170.0, 0.0, 176.0, 10.0],
            "the space before the number, right of its last digit"
        );
        assert_eq!(
            t.byte_box(19, false),
            [104.0, 0.0, 110.0, 10.0],
            "the space after it, left of its first digit"
        );
    }

    #[test]
    fn a_short_number_two_ems_left_of_a_right_to_left_line_joins_it() {
        let g = |c: char, x: f32| Glyph {
            text: c.to_string(),
            rect: [x, 0.0, x + 6.0, 10.0],
            vertical: false,
        };
        let leftwards = |s: &str, from: f32| {
            (s.chars().enumerate())
                .map(|(k, c)| g(c, from - 6.0 * k as f32))
                .collect::<Vec<_>>()
        };
        let (peace, world) = (
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd}",
            "\u{5e2}\u{5d5}\u{5dc}\u{5dd}",
        );
        // A word, "12" ending 20 pt left of it, a word left of that.
        let mut glyphs = leftwards(peace, 194.0);
        glyphs.extend([g('1', 144.0), g('2', 150.0)]);
        glyphs.extend(leftwards(world, 126.0));
        let t = PageText::new(glyphs);
        assert_eq!(t.line_texts().count(), 1, "one line");
        assert_eq!(t.text(0..t.len()), format!("{peace} 12 {world}"));
    }

    #[test]
    fn a_space_beside_a_right_to_left_word_in_a_left_to_right_line_sits_outside_the_word() {
        let g = |c: char, x: f32| Glyph {
            text: c.to_string(),
            rect: [x, 0.0, x + 6.0, 10.0],
            vertical: false,
        };
        let peace = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
        // "hello" at 10..40, the word drawn leftwards from x 70 to 52, "world" from x 82.
        let mut glyphs: Vec<Glyph> = ("hello".chars().enumerate())
            .map(|(k, c)| g(c, 10.0 + 6.0 * k as f32))
            .collect();
        glyphs.extend((peace.chars().enumerate()).map(|(k, c)| g(c, 70.0 - 6.0 * k as f32)));
        glyphs.extend(("world".chars().enumerate()).map(|(k, c)| g(c, 82.0 + 6.0 * k as f32)));
        let t = PageText::new(glyphs);
        assert_eq!(t.text(0..t.len()), format!("hello {peace} world"));
        assert_eq!(
            t.byte_box(5, false),
            [40.0, 0.0, 52.0, 10.0],
            "the space before the word, left of its last letter"
        );
        assert_eq!(
            t.byte_box(14, false),
            [76.0, 0.0, 82.0, 10.0],
            "the space after it, right of its first letter"
        );
    }

    #[test]
    fn a_left_column_line_beside_a_right_to_left_line_stays_its_own_line() {
        let g = |c: char, x: f32| Glyph {
            text: c.to_string(),
            rect: [x, 0.0, x + 6.0, 10.0],
            vertical: false,
        };
        let peace = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
        // The right column's line drawn leftwards from x 118, then the left column's line
        // ending at x 82, an 18 pt gutter left of it.
        let mut glyphs: Vec<Glyph> = (peace.chars().enumerate())
            .map(|(k, c)| g(c, 118.0 - 6.0 * k as f32))
            .collect();
        glyphs.extend(("Hello".chars().enumerate()).map(|(k, c)| g(c, 52.0 + 6.0 * k as f32)));
        let t = PageText::new(glyphs);
        assert_eq!(t.line_texts().count(), 2, "{:?}", t.all());
    }

    #[test]
    fn a_sign_next_to_a_number_in_a_right_to_left_line_reads_with_it() {
        let read = |visual: &str| {
            let t = PageText::new(drawn(visual, false));
            t.text(0..t.len()).to_string()
        };
        let peace = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
        for number in ["50%", "$5", "20\u{b0}", "\u{20ac}1,000", "#3"] {
            assert_eq!(
                read(&format!("{number} {}", reversed(peace))),
                format!("{peace} {number}")
            );
        }
        assert_eq!(
            read(&format!("% 50 {}", reversed(peace))),
            format!("{peace} 50 %"),
            "a sign a space away is not part of the number"
        );
    }

    #[test]
    fn a_sign_next_to_an_arabic_number_reads_on_its_own() {
        let read = |visual: &str| {
            let t = PageText::new(drawn(visual, false));
            t.text(0..t.len()).to_string()
        };
        let word = "\u{643}\u{644}\u{645}\u{629}";
        assert_eq!(
            read(&format!("%50 {}", reversed(word))),
            format!("{word} 50%"),
            "European digits after an Arabic letter"
        );
        assert_eq!(
            read(&format!("\u{66a}\u{665}\u{660} {}", reversed(word))),
            format!("{word} \u{665}\u{660}\u{66a}"),
            "Arabic-Indic digits"
        );
        assert_eq!(
            read(&format!("%\u{665}\u{660} {}", reversed(word))),
            format!("{word} \u{665}\u{660}%"),
        );
    }

    #[test]
    fn right_to_left_text_drawn_in_reading_order_stays_one_line_in_that_order() {
        let peace = "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd}";
        let t = PageText::new(drawn(peace, true));
        assert_eq!(t.text(0..t.len()), peace);
    }

    #[test]
    fn a_right_to_left_line_takes_carets_and_boxes_from_its_right() {
        let peace = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
        let t = PageText::new(drawn(&reversed(peace), false));
        // The first letter is drawn rightmost, at 28..34.
        assert_eq!(t.caret_at(33.0, 5.0), 0, "right half of the first letter");
        assert_eq!(t.caret_at(29.0, 5.0), 1, "its left half");
        assert_eq!(t.caret_at(0.0, 5.0), 4, "left of the line, its end");
        assert_eq!(
            t.x_of(1),
            28.0,
            "a caret stands at the right of the glyph after it"
        );
        assert_eq!(t.boxes(0..2), [[22.0, 0.0, 34.0, 10.0]]);
    }

    #[test]
    fn vertical_columns_read_down_then_right_to_left() {
        let g = |c: char, x: f32, y: f32| Glyph {
            text: c.to_string(),
            rect: [x, y, x + 10.0, y + 10.0],
            vertical: true,
        };
        // The left column drawn first.
        let t = PageText::new(vec![
            g('\u{4e09}', 80.0, 10.0),
            g('\u{56db}', 80.0, 20.0),
            g('\u{4e00}', 100.0, 10.0),
            g('\u{4e8c}', 100.0, 20.0),
        ]);
        assert_eq!(t.text(0..4), "\u{4e00}\u{4e8c}\n\u{4e09}\u{56db}");
        assert_eq!(
            t.caret_at(105.0, 17.0),
            1,
            "the lower half of the first glyph"
        );
        assert_eq!(t.caret_at(85.0, 12.0), 2, "the left column");
        assert_eq!(
            t.line_step(1, true),
            Some(3),
            "the next column, as far down"
        );
        assert_eq!(
            t.boxes(1..3),
            [[100.0, 20.0, 110.0, 30.0], [80.0, 10.0, 90.0, 20.0]]
        );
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

    #[test]
    fn a_byte_is_drawn_in_its_glyph_or_an_inserted_space_in_the_gap_it_reads() {
        let t = page(&["ab cd"]);
        assert_eq!(t.byte_box(1, false), [16.0, 10.0, 22.0, 20.0], "b");
        assert_eq!(t.byte_box(2, false), [22.0, 10.0, 28.0, 20.0], "the space");
        let peace = "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd}";
        let t = PageText::new(drawn(&reversed(peace), false));
        assert_eq!(t.all(), peace);
        assert_eq!(
            t.byte_box(8, false),
            [34.0, 0.0, 40.0, 10.0],
            "a space between right-to-left words"
        );
        let g = |y: f32| Glyph {
            text: "\u{4e00}".into(),
            rect: [100.0, y, 110.0, y + 10.0],
            vertical: true,
        };
        let t = PageText::new(vec![g(10.0), g(30.0)]);
        assert_eq!(t.all(), "\u{4e00} \u{4e00}");
        assert_eq!(
            t.byte_box(3, true),
            [100.0, 20.0, 110.0, 30.0],
            "down a column"
        );
    }
}
