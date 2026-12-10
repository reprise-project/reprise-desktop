//! The key files of the XDG specs (desktop entries, icon theme indexes, thumbnailers): `[group]`
//! header lines, `key=value` lines and `#` comments. As in GLib's `GKeyFile`, a repeated header
//! adds its keys to the group and the last of a repeated key wins. Only ASCII whitespace is
//! stripped, so a key spelt with other spaces is a key of its own. A value comes with the spec's
//! escapes decoded.

use std::borrow::Cow;
use std::collections::HashMap;

/// One group's keys.
pub type Group<'a> = HashMap<&'a str, Cow<'a, str>>;

/// The keys of `text`'s group `header` (its header line, brackets included).
pub fn group<'a>(text: &'a str, header: &str) -> Group<'a> {
    let mut kv = Group::new();
    for (_, k, v) in entries(text).filter(|(h, ..)| *h == header) {
        kv.insert(k, unescape(v));
    }
    kv
}

/// [`group`], or None when `header` or a key in its group appears more than once.
pub fn sole_group<'a>(text: &'a str, header: &str) -> Option<Group<'a>> {
    if text
        .lines()
        .filter_map(header_line)
        .filter(|h| *h == header)
        .count()
        > 1
    {
        return None;
    }
    let mut kv = Group::new();
    for (_, k, v) in entries(text).filter(|(h, ..)| *h == header) {
        if kv.insert(k, unescape(v)).is_some() {
            return None;
        }
    }
    Some(kv)
}

/// Every group of `text`, by its header line.
pub fn groups(text: &str) -> HashMap<&str, Group<'_>> {
    let mut out: HashMap<&str, Group> = HashMap::new();
    for (h, k, v) in entries(text) {
        out.entry(h).or_default().insert(k, unescape(v));
    }
    out
}

/// Each key line of `text` as its group's header line ("" before the first), the key and the
/// value as written, without ASCII whitespace around them.
fn entries(text: &str) -> impl Iterator<Item = (&str, &str, &str)> {
    let mut header = "";
    text.lines().filter_map(move |line| {
        if let Some(h) = header_line(line) {
            header = h;
            return None;
        }
        let line = line.trim_start_matches(|c: char| c.is_ascii_whitespace());
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let (k, v) = line.split_once('=')?;
        Some((header, trim_ascii(k), trim_ascii(v)))
    })
}

/// `line`'s header, brackets included, when GKeyFile reads it as one: `[` after ASCII
/// whitespace, up to the first `]`, and nothing after it but spaces and tabs.
fn header_line(line: &str) -> Option<&str> {
    let line = line.trim_start_matches(|c: char| c.is_ascii_whitespace());
    if !line.starts_with('[') {
        return None;
    }
    let end = line.find(']')? + 1;
    line[end..]
        .bytes()
        .all(|b| b == b' ' || b == b'\t')
        .then(|| &line[..end])
}

fn trim_ascii(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_ascii_whitespace())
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
    fn a_group_merges_its_repeated_headers_and_decodes_escapes() {
        let text = "Name=before\n[A]\n# note\nName=a\\sb\n[B]\nName=b\n[A]\nIcon=x\n";
        let a = group(text, "[A]");
        assert_eq!(a.get("Name").map(|v| v.as_ref()), Some("a b"));
        assert_eq!(a.get("Icon").map(|v| v.as_ref()), Some("x"));
        assert_eq!(a.len(), 2);
        let all = groups(text);
        assert_eq!(all["[B]"]["Name"], "b");
        assert_eq!(all[""]["Name"], "before", "lines before the first header");
    }

    #[test]
    fn a_repeated_key_reads_its_last_value() {
        let text = "[A]\nExec=one\nExec=two\n[B]\n[A]\nExec=three\n";
        assert_eq!(group("[A]\nExec=one\nExec=two\n", "[A]")["Exec"], "two");
        assert_eq!(group(text, "[A]")["Exec"], "three");
        assert_eq!(groups(text)["[A]"]["Exec"], "three");
        assert_eq!(group("[A]\nExec=a\nExec\u{a0}=b\n", "[A]")["Exec"], "a");
        assert_eq!(
            group("[A]\nExec=a\n\u{3000}[x]=y\nExec=b\n", "[A]")["Exec"],
            "b"
        );
        assert_eq!(group("[A]\nExec=a\n [B] \t\nExec=b\n", "[A]")["Exec"], "a");
    }

    #[test]
    fn a_sole_group_refuses_a_repeated_header_or_key() {
        let one = sole_group("[A]\nX=1\nY=2\n[B]\nX=3\nX=4\n", "[A]");
        assert_eq!(one.map(|g| g.len()), Some(2));
        assert_eq!(sole_group("[A]\nX=1\nX=2\n", "[A]"), None);
        assert_eq!(sole_group("[A]\nX=1\n[B]\n[A]\nY=2\n", "[A]"), None);
        assert_eq!(sole_group("[A]\nX=1\n\u{a0}[B]=y\nX=2\n", "[A]"), None);
        assert_eq!(sole_group("[A]\nX=1\n\t[A]\nY=2\n", "[A]"), None);
    }
}
