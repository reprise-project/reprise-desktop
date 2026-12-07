//! A line holding right-to-left text draws its level runs in the order the Unicode bidi algorithm
//! gives them, and a right-to-left run's grapheme clusters from right to left with mirrored
//! characters swapped. Its paragraph direction is the first strong character's, or the one the
//! renderer was given ([`crate::text::TextRenderer::paragraph`]). Explicit embeddings, overrides
//! and isolates are read as neutrals, so a name like `invoice\u{202E}fdp.exe` draws in its own
//! order. A line without right-to-left characters, in a paragraph not set right to left, draws
//! in its own order without analysis. The text, and so what a screen reader reads, stays logical.

use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::ops::Range;
use std::rc::Rc;
use unicode_bidi::{BidiClass, BidiInfo, Direction, Level, bidi_class};
use unicode_segmentation::UnicodeSegmentation;

/// A grapheme cluster of a line as it draws: its bytes, and whether it sits in a right-to-left run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Cluster {
    pub bytes: Range<usize>,
    pub rtl: bool,
}

/// Whether `text` holds a character of a right-to-left script or an Arabic digit.
pub(crate) fn has_rtl(text: &str) -> bool {
    use BidiClass::{AL, AN, R};
    text.chars()
        .any(|c| c >= '\u{0590}' && matches!(bidi_class(c), R | AL | AN))
}

/// Whether `text`'s first strong character, if any, is right to left.
pub(crate) fn rtl_paragraph(text: &str) -> bool {
    unicode_bidi::get_base_direction(neutral(text).as_ref()) == Direction::Rtl
}

/// Explicit embeddings, overrides (U+202A..U+202E) and isolates (U+2066..U+2069).
fn explicit(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// `text` with each explicit formatting character as U+200B, a boundary neutral of the same
/// three UTF-8 bytes, so byte offsets hold.
fn neutral(text: &str) -> Cow<'_, str> {
    if !text.chars().any(explicit) {
        return Cow::Borrowed(text);
    }
    text.chars()
        .map(|c| if explicit(c) { '\u{200b}' } else { c })
        .collect()
}

/// A text's cache key: a slot (a line's paragraph direction, a run's shaping face), its length
/// and a 128-bit hash under a seed drawn per process, so a cache holds no text (a shown
/// password's prefixes included).
pub(super) type Key = (u8, usize, u64, u64);

/// Lines laid out so far, with the bytes of text they stand for.
#[derive(Default)]
struct Laid {
    lines: FxHashMap<Key, Rc<[Cluster]>>,
    bytes: usize,
}

/// Bytes of laid-out text kept before the cache starts over; a longer line is never kept.
const KEPT_BYTES: usize = 64 * 1024;
const LONGEST_KEPT: usize = 4096;

thread_local! {
    static LAID: RefCell<Laid> = RefCell::default();
    static SEED: (RandomState, RandomState) = (RandomState::new(), RandomState::new());
}

pub(super) fn key(text: &str, slot: u8) -> Key {
    let (a, b) = SEED.with(|(a, b)| (a.hash_one(text), b.hash_one(text)));
    (slot, text.len(), a, b)
}

/// `text`'s clusters in the order they draw, left to right, its paragraph right to left when
/// `rtl` is `Some(true)`, left to right when `Some(false)`, else as its first strong character
/// says. A line up to [`LONGEST_KEPT`] bytes is analysed once and kept.
pub(crate) fn clusters(text: &str, rtl: Option<bool>) -> Rc<[Cluster]> {
    let slot = match rtl {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    if text.len() > LONGEST_KEPT {
        return order(text, rtl).into();
    }
    let k = key(text, slot);
    if let Some(laid) = LAID.with_borrow(|m| m.lines.get(&k).cloned()) {
        return laid;
    }
    let laid: Rc<[Cluster]> = order(text, rtl).into();
    LAID.with_borrow_mut(|m| {
        if m.bytes + text.len() > KEPT_BYTES {
            *m = Laid::default();
        }
        m.bytes += text.len();
        m.lines.insert(k, Rc::clone(&laid));
    });
    laid
}

#[cfg(test)]
fn kept_bytes() -> usize {
    LAID.with_borrow(|m| m.bytes)
}

fn order(text: &str, rtl: Option<bool>) -> Vec<Cluster> {
    let plain = neutral(text);
    let level = rtl.map(|r| if r { Level::rtl() } else { Level::ltr() });
    let info = BidiInfo::new(&plain, level);
    let mut out = Vec::new();
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        for run in runs {
            let rtl = levels[run.start].is_rtl();
            let at = run.start;
            let clusters = text[run].grapheme_indices(true).map(|(i, g)| Cluster {
                bytes: at + i..at + i + g.len(),
                rtl,
            });
            if rtl {
                out.extend(clusters.rev());
            } else {
                out.extend(clusters);
            }
        }
    }
    out
}

/// `c` as a right-to-left run draws it: its mirror for the common paired brackets, quotes and
/// relations of Bidi_Mirroring_Glyph, else itself.
pub(crate) fn mirrored(c: char) -> char {
    const PAIRS: [(char, char); 20] = [
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('<', '>'),
        ('«', '»'),
        ('‹', '›'),
        ('≤', '≥'),
        ('≪', '≫'),
        ('∈', '∋'),
        ('⊂', '⊃'),
        ('⊆', '⊇'),
        ('⌈', '⌉'),
        ('⌊', '⌋'),
        ('⁅', '⁆'),
        ('⁽', '⁾'),
        ('₍', '₎'),
        ('⟨', '⟩'),
        ('⦅', '⦆'),
        ('〈', '〉'),
        ('《', '》'),
    ];
    for (a, b) in PAIRS {
        if c == a {
            return b;
        }
        if c == b {
            return a;
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(text: &str, rtl: Option<bool>) -> Vec<(String, bool)> {
        let mut out: Vec<(String, bool)> = Vec::new();
        for c in clusters(text, rtl).iter() {
            match out.last_mut() {
                Some((s, r)) if *r == c.rtl => s.push_str(&text[c.bytes.clone()]),
                _ => out.push((text[c.bytes.clone()].into(), c.rtl)),
            }
        }
        out
    }

    fn want(runs: &[(&str, bool)]) -> Vec<(String, bool)> {
        runs.iter().map(|&(s, r)| (s.into(), r)).collect()
    }

    #[test]
    fn a_latin_line_has_no_rtl() {
        assert!(!has_rtl("Reprise 2026 (beta)"));
        assert!(!has_rtl("invoice\u{202e}fdp.exe"));
        assert!(has_rtl("Reprise שלום"));
    }

    #[test]
    fn a_number_after_hebrew_in_a_latin_paragraph_draws_left_of_it() {
        assert_eq!(
            runs("Reprise שלום 2026", None),
            want(&[("Reprise 2026", false), (" םולש", true)])
        );
    }

    #[test]
    fn a_hebrew_paragraph_draws_its_latin_run_on_the_left() {
        assert_eq!(
            runs("שלום Reprise", None),
            want(&[("Reprise", false), (" םולש", true)])
        );
    }

    #[test]
    fn a_line_set_right_to_left_draws_a_latin_start_on_the_right() {
        assert_eq!(
            runs("world עולם", Some(true)),
            want(&[("םלוע ", true), ("world", false)])
        );
        assert_eq!(
            runs("world עולם", None),
            want(&[("world ", false), ("םלוע", true)])
        );
        assert!(rtl_paragraph("שלום world"));
        assert!(!rtl_paragraph("\u{202e}world"));
    }

    #[test]
    fn an_override_or_isolate_reorders_nothing() {
        for text in [
            "invoice\u{202e}fdp.exe",
            "a\u{2067}b c\u{2069}d",
            "x\u{202b}y z\u{202c}",
        ] {
            assert_eq!(runs(text, None), want(&[(text, false)]), "{text:?}");
        }
    }

    #[test]
    fn a_long_line_is_not_kept() {
        let long = "שלום ".repeat(2000);
        let before = kept_bytes();
        let laid = clusters(&long, None);
        assert_eq!(laid.len(), 10_000);
        assert_eq!(kept_bytes(), before, "a line over {LONGEST_KEPT} bytes");
        for i in 0..200 {
            clusters(&format!("{i} {}", "שלום ".repeat(80)), None);
            assert!(kept_bytes() <= KEPT_BYTES);
        }
    }

    #[test]
    fn a_hebrew_letter_keeps_its_points_in_one_cluster() {
        let text = "שָׁלוֹם";
        let laid = clusters(text, None);
        assert_eq!(laid.len(), 4);
        assert_eq!(
            &text[laid[3].bytes.clone()],
            "שָׁ",
            "the first letter draws rightmost"
        );
    }
}
