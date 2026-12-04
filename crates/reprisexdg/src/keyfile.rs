//! The key files of the XDG specs (desktop entries, icon theme indexes, thumbnailers): `[group]`
//! header lines, `key=value` lines and `#` comments. The first of a repeated key in a group wins,
//! and a value comes with the spec's escapes decoded.

use std::borrow::Cow;
use std::collections::HashMap;

/// One group's keys.
pub type Group<'a> = HashMap<&'a str, Cow<'a, str>>;

/// The keys of `text`'s group `header` (its header line, brackets included).
pub fn group<'a>(text: &'a str, header: &str) -> Group<'a> {
    let mut kv = Group::new();
    for (_, k, v) in entries(text).filter(|(h, ..)| *h == header) {
        kv.entry(k).or_insert_with(|| unescape(v));
    }
    kv
}

/// Every group of `text`, by its header line.
pub fn groups(text: &str) -> HashMap<&str, Group<'_>> {
    let mut out: HashMap<&str, Group> = HashMap::new();
    for (h, k, v) in entries(text) {
        (out.entry(h).or_default().entry(k)).or_insert_with(|| unescape(v));
    }
    out
}

/// Each key line of `text`, trimmed, as its group's header line ("" before the first), the key
/// and the value as written.
fn entries(text: &str) -> impl Iterator<Item = (&str, &str, &str)> {
    let mut header = "";
    text.lines().filter_map(move |line| {
        let line = line.trim();
        if line.starts_with('[') {
            header = line;
            return None;
        }
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let (k, v) = line.split_once('=')?;
        Some((header, k.trim(), v.trim()))
    })
}

/// A string value with the spec's escapes decoded: `\s`, `\n`, `\t`,
/// `\r` and `\\`. Any other backslash pair stays as written: `\;` is
/// the list syntax's, and older files put a lone `\"` in `Exec`.
fn unescape(v: &str) -> Cow<'_, str> {
    if !v.contains('\\') {
        return Cow::Borrowed(v);
    }
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(n) => {
                out.push('\\');
                out.push(n);
            }
            None => out.push('\\'),
        }
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_keeps_the_first_of_a_repeated_key_and_decodes_escapes() {
        let text = "Name=before\n[A]\n# note\nName=a\\sb\nName=second\n[B]\nName=b\n[A]\nIcon=x\n";
        let a = group(text, "[A]");
        assert_eq!(a.get("Name").map(|v| v.as_ref()), Some("a b"));
        assert_eq!(a.get("Icon").map(|v| v.as_ref()), Some("x"));
        assert_eq!(a.len(), 2);
        let all = groups(text);
        assert_eq!(all["[B]"]["Name"], "b");
        assert_eq!(all[""]["Name"], "before", "lines before the first header");
    }
}
