//! Finding the URL a Ctrl+click lands on in a row of text.

const SCHEMES: [&str; 5] = ["https://", "http://", "file://", "ftp://", "mailto:"];
/// Ends a URL: whitespace and the marks that commonly wrap one in prose.
const STOPS: &str = "<>\"'`{}|\\^";
/// Left off a URL's end, as punctuation of the sentence around it. A closing bracket goes too, but
/// not one that the URL opens.
const TRAILING: &str = ".,;:!?";

pub fn at(line: &str, col: usize) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let ends = |c: char| c.is_whitespace() || c.is_control() || STOPS.contains(c);
    let mut start = col.min(chars.len());
    while start > 0 && !ends(chars[start - 1]) {
        start -= 1;
    }
    let mut end = col;
    while end < chars.len() && !ends(chars[end]) {
        end += 1;
    }
    if col >= end {
        return None;
    }
    let word: String = chars[start..end].iter().collect();
    let (offset, scheme) =
        SCHEMES.iter().filter_map(|s| word.find(s).map(|i| (i, *s))).min_by_key(|&(i, _)| i)?;
    let url = trimmed(&word[offset..]);
    let first = start + word[..offset].chars().count();
    let last = first + url.chars().count();
    (url.len() > scheme.len() && (first..last).contains(&col)).then(|| url.to_owned())
}

fn trimmed(mut url: &str) -> &str {
    let unopened =
        |open, close| url.matches(close).count().saturating_sub(url.matches::<char>(open).count());
    let (mut round, mut square) = (unopened('(', ')'), unopened('[', ']'));
    while let Some(last) = url.chars().next_back() {
        match last {
            ')' if round > 0 => round -= 1,
            ']' if square > 0 => square -= 1,
            c if TRAILING.contains(c) => {}
            _ => break,
        }
        url = &url[..url.len() - 1];
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_under_ctrl_click() {
        let line = "see (https://x.y/a?b=c).,  done";
        let url = Some("https://x.y/a?b=c".to_owned());
        assert_eq!(at(line, 5), url, "its first char");
        assert_eq!(at(line, 21), url, "its last char");
        assert_eq!(at(line, 22), None, "the closing paren past it");
        assert_eq!(at(line, 4), None, "the opening paren before it");
        assert_eq!(at(line, 1), None, "a plain word");
        assert_eq!(at(line, 26), None, "a blank");
        assert_eq!(at("http://", 2), None, "a scheme alone");
        assert_eq!(at("go to file:///tmp/a.txt.", 10), Some("file:///tmp/a.txt".into()));
        for (line, url) in [
            ("https://x/Foo_(bar)", "https://x/Foo_(bar)"),
            ("(https://x/Foo_(bar)).", "https://x/Foo_(bar)"),
            ("[t](https://x/a)", "https://x/a"),
            ("http://[::1]", "http://[::1]"),
            ("(http://[::1]:80/).", "http://[::1]:80/"),
            ("[http://[::1]]", "http://[::1]"),
        ] {
            assert_eq!(at(line, line.find("://").unwrap()).as_deref(), Some(url), "{line}");
        }
    }
}
