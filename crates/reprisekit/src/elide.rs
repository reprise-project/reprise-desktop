//! Text cut to a number of chars for a title or a label.

use crate::text::first_graphemes;
use crate::textedit::words::{cluster_ceil, cluster_floor};
use std::borrow::Cow;

/// `text` whole when it has at most `n` grapheme clusters, else fewer and "...", `n` in all.
pub fn cut_to(text: &str, n: usize) -> Cow<'_, str> {
    match first_graphemes(text, n).len() < text.len() {
        true => format!("{}...", first_graphemes(text, n - 3).trim_end()).into(),
        false => text.into(),
    }
}

/// `s` cut to at most `max` chars, a cut one ending in "...". The cut falls before the word it
/// would split, or mid-word when that word alone is longer than the room left.
pub fn shorten(mut s: String, max: usize) -> String {
    if let Some((i, _)) = s.char_indices().nth(max) {
        let room = max.saturating_sub(3);
        let keep = s[..i].char_indices().nth_back(2).map_or(0, |(j, _)| j);
        let keep = word_cut(&s, keep, room).unwrap_or_else(|| cluster_floor(&s, keep));
        s.truncate(keep);
        s.truncate(s.trim_end().len());
        s.push_str("...");
        s.shrink_to_fit();
    }
    s
}

/// `s` whole when it has at most `max` chars, else without its middle, "..." in its place and at
/// most `end` chars after that: what tells a file's type or a link's host stays.
pub fn cut_middle(s: &str, max: usize, end: usize) -> Cow<'_, str> {
    let n = s.chars().count();
    if n <= max {
        return s.into();
    }
    let at = |n| s.char_indices().nth(n).map_or(s.len(), |(i, _)| i);
    let start = &s[..cluster_floor(s, at(max - end - 3))];
    format!("{start}...{}", &s[cluster_ceil(s, at(n - end))..]).into()
}

/// The most characters of a file's name in a menu row, and how many of them after the cut.
const MENU_CHARS: usize = 40;
const MENU_END: usize = 14;

/// A file's or folder's name for a menu row: a long one without its middle.
pub fn menu_cut(name: &str) -> Cow<'_, str> {
    cut_middle(name, MENU_CHARS, MENU_END)
}

/// [`menu_cut`] for a row's label, where no letter of the name is an access key.
pub fn menu_name(name: &str) -> String {
    crate::text::escape_mnemonic(&menu_cut(name))
}

/// The byte offset where the word `cut` would split starts, when that leaves text before it and
/// the word fits in `room` chars.
fn word_cut(s: &str, cut: usize, room: usize) -> Option<usize> {
    if s[cut..].starts_with(char::is_whitespace) {
        return Some(cut);
    }
    let start =
        s[..cut].char_indices().rfind(|(_, c)| c.is_whitespace()).map(|(j, c)| j + c.len_utf8())?;
    let word = s[start..].split(char::is_whitespace).next().unwrap_or_default();
    (!s[..start].trim_end().is_empty() && word.chars().count() <= room).then_some(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_text_ends_in_dots_and_keeps_an_emoji_sequence_whole() {
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        let three = family.repeat(3);
        for (text, n, want) in [
            ("abcdef", 6, "abcdef"),
            ("abcdefg", 6, "abc..."),
            ("ab cdefg", 6, "ab..."),
            (&format!("ab{three}"), 5, &format!("ab{three}")),
            (&format!("ab{three}xy"), 6, &format!("ab{family}...")),
        ] {
            assert_eq!(cut_to(text, n), want);
        }
        assert_eq!(shorten(three, 12), format!("{family}..."));
    }

    #[test]
    fn a_text_cut_in_its_middle_keeps_its_end_and_whole_emoji() {
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        for (text, want) in [
            ("holiday.jpg", "holiday.jpg"),
            ("holidays.jpg", "holi....jpg"),
            (&format!("ab{family}xyz.jpg"), "ab....jpg"),
            (&format!("abcdefgh{family}jpg"), "abcd...jpg"),
        ] {
            assert_eq!(cut_middle(text, 11, 4), want);
        }
    }

    #[test]
    fn shorten_releases_the_cut_off_capacity() {
        let kept = shorten("x".repeat(1 << 20), 255).capacity();
        assert!(kept < 1024, "shorten kept {kept}");
    }

    #[test]
    fn shorten_ends_a_cut_text_in_dots_before_the_word_it_would_split() {
        assert_eq!(shorten("short".into(), 5), "short");
        assert_eq!(shorten("abcdefgh".into(), 6), "abc...");
        assert_eq!(shorten("héllo wörld".into(), 8), "héllo...");
        assert_eq!(shorten("ab cdefgh".into(), 6), "ab...", "no space before the dots");
        assert_eq!(shorten("日本語のテキストです".into(), 7), "日本語の...");
        assert_eq!(
            shorten("a long wörds here".into(), 12),
            "a long...",
            "cuts before the word it would split"
        );
        assert_eq!(shorten("aaa bbb ccc".into(), 10), "aaa bbb...");
        assert_eq!(shorten("x https://example.org/a".into(), 12), "x https:/...");
        assert_eq!(shorten("  abcdefgh".into(), 8), "  abc...");
        assert_eq!(shorten("日本語 のテキストです".into(), 8), "日本語 の...");
        let long = shorten("é".repeat(1000), 255);
        assert_eq!(long.chars().count(), 255);
        assert!(long.ends_with("..."));
    }
}
