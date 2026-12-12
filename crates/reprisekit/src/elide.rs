//! Text cut to a number of chars for a title or a label.

/// `s` cut to at most `max` chars, a cut one ending in "...". The cut falls before the word it
/// would split, or mid-word when that word alone is longer than the room left.
pub fn shorten(mut s: String, max: usize) -> String {
    if let Some((i, _)) = s.char_indices().nth(max) {
        let room = max.saturating_sub(3);
        let keep = s[..i].char_indices().nth_back(2).map_or(0, |(j, _)| j);
        let keep = word_cut(&s, keep, room).unwrap_or(keep);
        s.truncate(keep);
        s.truncate(s.trim_end().len());
        s.push_str("...");
        s.shrink_to_fit();
    }
    s
}

/// The byte offset where the word `cut` would split starts, when that leaves text before it and
/// the word fits in `room` chars.
fn word_cut(s: &str, cut: usize, room: usize) -> Option<usize> {
    if s[cut..].starts_with(char::is_whitespace) {
        return Some(cut);
    }
    let start = s[..cut]
        .char_indices()
        .rfind(|(_, c)| c.is_whitespace())
        .map(|(j, c)| j + c.len_utf8())?;
    let word = s[start..]
        .split(char::is_whitespace)
        .next()
        .unwrap_or_default();
    (!s[..start].trim_end().is_empty() && word.chars().count() <= room).then_some(start)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            shorten("ab cdefgh".into(), 6),
            "ab...",
            "no space before the dots"
        );
        assert_eq!(shorten("日本語のテキストです".into(), 7), "日本語の...");
        assert_eq!(
            shorten("a long wörds here".into(), 12),
            "a long...",
            "cuts before the word it would split"
        );
        assert_eq!(shorten("aaa bbb ccc".into(), 10), "aaa bbb...");
        assert_eq!(
            shorten("x https://example.org/a".into(), 12),
            "x https:/..."
        );
        assert_eq!(shorten("  abcdefgh".into(), 8), "  abc...");
        assert_eq!(shorten("日本語 のテキストです".into(), 8), "日本語 の...");
        let long = shorten("é".repeat(1000), 255);
        assert_eq!(long.chars().count(), 255);
        assert!(long.ends_with("..."));
    }
}
