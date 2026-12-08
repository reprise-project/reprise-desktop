//! A reader for the GLib key files VPN plugins write: their `.name` files and the external UI
//! mode's answer. Groups keep their order; a group named twice gains the later keys, and a key
//! named twice keeps its last value. Values are unescaped as GLib's `get_string` does. Locale
//! keys (`Label[de]`) are kept under their full name, so a lookup of `Label` skips them.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;

use zeroize::Zeroizing;

/// The most groups a file holds.
pub const GROUPS_MAX: usize = 64;

/// Why a file can't be read.
#[derive(Debug, PartialEq, Eq)]
pub enum Bad {
    NotText,
    TooManyGroups,
    /// Line `n` (from 1) is no group, key, comment or blank line, or comes before any group.
    Line(usize),
    /// A value in group `.0` under key `.1` has an escape GLib refuses.
    Escape(String, String),
}

impl fmt::Display for Bad {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Bad::NotText => f.write_str("not UTF-8"),
            Bad::TooManyGroups => write!(f, "more than {GROUPS_MAX} groups"),
            Bad::Line(n) => write!(f, "line {n} is not a key file line"),
            Bad::Escape(g, k) => write!(f, "[{g}] {k} has a bad escape"),
        }
    }
}

/// One group's keys, in the order they first came.
pub type Group = Vec<(String, Zeroizing<String>)>;

/// A read key file. Values may be secrets, so they wipe when dropped and never print.
#[derive(Default)]
pub struct KeyFile {
    groups: Vec<(String, Group)>,
}

impl fmt::Debug for KeyFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = self.groups.iter().map(|(name, g)| {
            let keys: Vec<&str> = g.iter().map(|(k, _)| k.as_str()).collect();
            (name, keys)
        });
        f.debug_map().entries(names).finish()
    }
}

impl KeyFile {
    pub fn parse(bytes: &[u8]) -> Result<KeyFile, Bad> {
        let text = std::str::from_utf8(bytes).map_err(|_| Bad::NotText)?;
        let mut out = KeyFile::default();
        let mut current: Option<usize> = None;
        // Where each (group, key) sits in its group.
        let mut index: HashMap<(usize, &str), usize> = HashMap::new();
        for (n, line) in text.split('\n').enumerate() {
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some(name) = trimmed
                .strip_prefix('[')
                .and_then(|s| s.trim_end().strip_suffix(']'))
            {
                if name.contains(['[', ']']) || name.chars().any(char::is_control) {
                    return Err(Bad::Line(n + 1));
                }
                current = Some(match out.groups.iter().position(|(g, _)| g == name) {
                    Some(i) => i,
                    None if out.groups.len() >= GROUPS_MAX => return Err(Bad::TooManyGroups),
                    None => {
                        out.groups.push((name.to_owned(), Group::new()));
                        out.groups.len() - 1
                    }
                });
                continue;
            }
            let (Some(i), Some((key, value))) = (current, trimmed.split_once('=')) else {
                return Err(Bad::Line(n + 1));
            };
            let key = key.trim_end();
            if key.is_empty() {
                return Err(Bad::Line(n + 1));
            }
            let value = Zeroizing::new(value.trim_start().to_owned());
            let group = &mut out.groups[i].1;
            match index.entry((i, key)) {
                Entry::Occupied(at) => group[*at.get()].1 = value,
                Entry::Vacant(at) => {
                    at.insert(group.len());
                    group.push((key.to_owned(), value));
                }
            }
        }
        Ok(out)
    }

    /// The group names, in order.
    pub fn groups(&self) -> impl Iterator<Item = &str> {
        self.groups.iter().map(|(name, _)| name.as_str())
    }

    fn raw(&self, group: &str, key: &str) -> Option<&str> {
        let (_, g) = self.groups.iter().find(|(name, _)| name == group)?;
        g.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// `group.key` unescaped; None when missing.
    pub fn string(&self, group: &str, key: &str) -> Result<Option<Zeroizing<String>>, Bad> {
        let Some(raw) = self.raw(group, key) else {
            return Ok(None);
        };
        unescape(raw)
            .map(Some)
            .ok_or_else(|| Bad::Escape(group.to_owned(), key.to_owned()))
    }

    /// `group.key` as GLib reads a boolean (`true`/`1`, `false`/`0`); None when missing or not one.
    pub fn boolean(&self, group: &str, key: &str) -> Option<bool> {
        match self.raw(group, key)?.trim_end() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        }
    }

    pub fn integer(&self, group: &str, key: &str) -> Option<i64> {
        self.raw(group, key)?.trim().parse().ok()
    }
}

/// `raw` with GLib's string escapes (`\s`, `\n`, `\t`, `\r`, `\\`) undone; None for any other.
fn unescape(raw: &str) -> Option<Zeroizing<String>> {
    let mut out = Zeroizing::new(String::with_capacity(raw.len()));
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next()? {
            's' => ' ',
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '\\' => '\\',
            _ => return None,
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(k: &KeyFile, g: &str, key: &str) -> Option<String> {
        k.string(g, key).unwrap().map(|v| v.to_string())
    }

    #[test]
    fn groups_keep_their_order_and_values_lose_the_space_after_the_equals_sign() {
        let k = KeyFile::parse(
            b"# a comment\n[VPN Plugin UI]\nVersion=2\nTitle = Authenticate VPN Office\n\n\
              [password]\nValue=\nIsSecret=true\n[cert-pass]\nValue=p w \n",
        )
        .unwrap();
        assert_eq!(
            k.groups().collect::<Vec<_>>(),
            ["VPN Plugin UI", "password", "cert-pass"]
        );
        assert_eq!(k.integer("VPN Plugin UI", "Version"), Some(2));
        assert_eq!(
            text(&k, "VPN Plugin UI", "Title").as_deref(),
            Some("Authenticate VPN Office")
        );
        assert_eq!(text(&k, "password", "Value").as_deref(), Some(""));
        assert_eq!(
            text(&k, "cert-pass", "Value").as_deref(),
            Some("p w "),
            "a trailing space is part of the value"
        );
        assert_eq!(text(&k, "password", "Label"), None);
    }

    #[test]
    fn glibs_escapes_are_undone_and_an_unknown_one_is_refused() {
        let k = KeyFile::parse(b"[g]\na=\\sx\\ty\\nz\\\\\nb=bad\\q\n").unwrap();
        assert_eq!(text(&k, "g", "a").as_deref(), Some(" x\ty\nz\\"));
        assert_eq!(
            k.string("g", "b").err(),
            Some(Bad::Escape("g".into(), "b".into()))
        );
        let trailing = KeyFile::parse(b"[g]\nc=x\\\n").unwrap();
        assert!(trailing.string("g", "c").is_err(), "a lone backslash");
    }

    #[test]
    fn a_group_named_twice_gains_keys_and_a_key_named_twice_keeps_the_last() {
        let k = KeyFile::parse(b"[g]\na=1\n[h]\n[g]\na=2\nb=3\n").unwrap();
        assert_eq!(k.groups().collect::<Vec<_>>(), ["g", "h"]);
        assert_eq!(text(&k, "g", "a").as_deref(), Some("2"));
        assert_eq!(text(&k, "g", "b").as_deref(), Some("3"));
    }

    #[test]
    fn booleans_read_as_glib_reads_them() {
        let k = KeyFile::parse(b"[g]\na=true\nb=0\nc=yes\nd=1  \n").unwrap();
        assert_eq!(k.boolean("g", "a"), Some(true));
        assert_eq!(k.boolean("g", "b"), Some(false));
        assert_eq!(k.boolean("g", "c"), None, "GLib takes no yes");
        assert_eq!(k.boolean("g", "d"), Some(true));
        assert_eq!(k.boolean("g", "e"), None);
    }

    #[test]
    fn a_locale_key_is_not_its_plain_key() {
        let k = KeyFile::parse(b"[g]\nLabel[de]=Passwort\n").unwrap();
        assert_eq!(text(&k, "g", "Label"), None);
    }

    #[test]
    fn what_is_no_key_file_is_refused() {
        assert_eq!(
            KeyFile::parse(b"a=1\n").err(),
            Some(Bad::Line(1)),
            "no group yet"
        );
        assert_eq!(KeyFile::parse(b"[g]\njunk\n").err(), Some(Bad::Line(2)));
        assert_eq!(KeyFile::parse(b"[g]\n=1\n").err(), Some(Bad::Line(2)));
        assert_eq!(KeyFile::parse(b"[g]]\n").err(), Some(Bad::Line(1)));
        assert_eq!(KeyFile::parse(b"[g]\n\xff=1\n").err(), Some(Bad::NotText));
    }

    #[test]
    fn groups_past_the_cap_are_refused() {
        let mut many = String::new();
        for i in 0..GROUPS_MAX {
            many.push_str(&format!("[g{i}]\n"));
        }
        assert!(KeyFile::parse(many.as_bytes()).is_ok());
        many.push_str("[one more]\n");
        assert_eq!(
            KeyFile::parse(many.as_bytes()).err(),
            Some(Bad::TooManyGroups)
        );
    }

    #[test]
    fn a_value_never_prints() {
        let k = KeyFile::parse(b"[password]\nValue=hunter22\n").unwrap();
        assert!(!format!("{k:?}").contains("hunter22"));
    }
}
