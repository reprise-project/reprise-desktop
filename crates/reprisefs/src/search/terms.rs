//! Terms in a search's text that narrow it beyond the name: `kind:`, `size:` and `modified:`,
//! each one word, the other words the name to match. Every term must hold. A word that is no term
//! (an unknown key, or a value its key does not take) stays in the name; a key alone is dropped.
//! Keys and values are the same in every language, so a typed query works under any locale;
//! docs/programs.md lists them.

use super::{Filter, Stamp};
use crate::apps::MimeDb;
use crate::icons::{generic_icon, media_icon};
use crate::mimetree::{MimeTree, PACKAGE_ICON};
use reprisekit::controls::calendar::DateOrder;
use std::path::Path;
use std::sync::Arc;

pub const KIND: &str = "kind:";
pub const SIZE: &str = "size:";
pub const MODIFIED: &str = "modified:";

/// What a file is, as its icon shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Document,
    Picture,
    Music,
    Video,
    Program,
    Archive,
}

impl Kind {
    pub const ALL: [Kind; 7] = [
        Kind::Folder,
        Kind::Document,
        Kind::Picture,
        Kind::Music,
        Kind::Video,
        Kind::Program,
        Kind::Archive,
    ];

    /// The value a `kind:` term names it by.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Folder => "folder",
            Kind::Document => "document",
            Kind::Picture => "picture",
            Kind::Music => "music",
            Kind::Video => "video",
            Kind::Program => "program",
            Kind::Archive => "archive",
        }
    }

    /// The kind of an entry that lists as a folder or runs when opened, else of its type
    /// ([`generic_icon`] in `tree`, else its [`media_icon`]; no type is a document). A font is none
    /// of them.
    pub fn of(folder: bool, program: bool, mime: Option<&str>, tree: &MimeTree) -> Option<Kind> {
        if folder {
            return Some(Kind::Folder);
        }
        if program {
            return Some(Kind::Program);
        }
        let Some(mime) = mime else {
            return Some(Kind::Document);
        };
        let icon = match generic_icon(tree, mime) {
            // A disc, a mail or a program icon names no kind.
            icon if icon.ends_with("-x-generic") || icon.starts_with("x-office-") => icon,
            _ => media_icon(mime),
        };
        match icon {
            "image-x-generic" => Some(Kind::Picture),
            "audio-x-generic" => Some(Kind::Music),
            "video-x-generic" => Some(Kind::Video),
            "font-x-generic" => None,
            PACKAGE_ICON => Some(Kind::Archive),
            _ => Some(Kind::Document),
        }
    }

    /// [`Kind::of`] for the file at `path`, links followed, its type read from its name in
    /// `globs`. Reads a file with an execute bit's first bytes.
    pub fn at(path: &Path, meta: &std::fs::Metadata, globs: &MimeDb) -> Option<Kind> {
        let mime = (path.file_name()).and_then(|n| globs.mime_of_name(&n.to_string_lossy()));
        let program = !meta.is_dir() && crate::program::is_program(path, meta);
        Kind::of(meta.is_dir(), program, mime.as_deref(), &MimeTree::shared())
    }
}

/// The sizes `size:` names; folders have none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeRange {
    Empty,
    Tiny,
    Small,
    Medium,
    Large,
    Huge,
}

const KB: u64 = 1024;
const MB: u64 = KB * 1024;
const GB: u64 = MB * 1024;

impl SizeRange {
    pub const ALL: [SizeRange; 6] = [
        SizeRange::Empty,
        SizeRange::Tiny,
        SizeRange::Small,
        SizeRange::Medium,
        SizeRange::Large,
        SizeRange::Huge,
    ];

    pub fn word(self) -> &'static str {
        match self {
            SizeRange::Empty => "empty",
            SizeRange::Tiny => "tiny",
            SizeRange::Small => "small",
            SizeRange::Medium => "medium",
            SizeRange::Large => "large",
            SizeRange::Huge => "huge",
        }
    }

    /// Its bytes, both ends in.
    pub fn bytes(self) -> (u64, u64) {
        match self {
            SizeRange::Empty => (0, 0),
            SizeRange::Tiny => (1, 16 * KB),
            SizeRange::Small => (16 * KB + 1, MB),
            SizeRange::Medium => (MB + 1, 128 * MB),
            SizeRange::Large => (128 * MB + 1, GB),
            SizeRange::Huge => (GB + 1, u64::MAX),
        }
    }
}

/// The spans `modified:` names, each up to the end of today.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Today,
    Yesterday,
    /// Since the locale's first day of this week.
    Week,
    Month,
    Year,
}

impl Period {
    pub const ALL: [Period; 5] = [
        Period::Today,
        Period::Yesterday,
        Period::Week,
        Period::Month,
        Period::Year,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Period::Today => "today",
            Period::Yesterday => "yesterday",
            Period::Week => "week",
            Period::Month => "month",
            Period::Year => "year",
        }
    }
}

/// The local calendar `modified:` reads against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calendar {
    /// Epoch seconds.
    pub now: i64,
    /// How a typed date orders day, month and year; a four-digit first number is always a year.
    pub order: DateOrder,
    /// 0 for Sunday through 6.
    pub first_weekday: u32,
}

impl Calendar {
    /// The clock and the environment's LC_TIME locale.
    pub fn local() -> Calendar {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        Calendar {
            now,
            order: crate::locale::date_names().order,
            first_weekday: crate::locale::first_weekday(),
        }
    }

    /// The local midnight starting the day `days` after the one holding `now`.
    fn midnight(&self, days: i32) -> i64 {
        let tm = crate::locale::localtime(self.now);
        crate::locale::mktime(tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday + days, 0, 0, 0)
    }

    fn span(&self, p: Period) -> (i64, i64) {
        let tm = crate::locale::localtime(self.now);
        let (y, m) = (tm.tm_year + 1900, tm.tm_mon + 1);
        let end = self.midnight(1) - 1;
        let from = match p {
            Period::Today => self.midnight(0),
            Period::Yesterday => return (self.midnight(-1), self.midnight(0) - 1),
            Period::Week => {
                let back = (tm.tm_wday as u32 + 7 - self.first_weekday % 7) % 7;
                self.midnight(-(back as i32))
            }
            Period::Month => crate::locale::mktime(y, m, 1, 0, 0, 0),
            Period::Year => crate::locale::mktime(y, 1, 1, 0, 0, 0),
        };
        (from, end)
    }

    /// The day `text` writes, from its first second to its last.
    fn day(&self, text: &str) -> Option<(i64, i64)> {
        let parts: Vec<&str> = text
            .split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .collect();
        let [a, b, c] = parts[..] else {
            return None;
        };
        let ends_ok = text.starts_with(|c: char| c.is_ascii_digit())
            && text.ends_with(|c: char| c.is_ascii_digit());
        let n = |s: &str| s.parse::<i32>().ok();
        let (y, m, d) = match (a.len() == 4, self.order) {
            (true, _) | (false, DateOrder::Ymd) => (n(a)?, n(b)?, n(c)?),
            (false, DateOrder::Mdy) => (n(c)?, n(a)?, n(b)?),
            (false, DateOrder::Dmy) => (n(c)?, n(b)?, n(a)?),
        };
        if !ends_ok || !(1000..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 {
            return None;
        }
        let from = crate::locale::mktime(y, m, d, 0, 0, 0);
        let tm = crate::locale::localtime(from);
        if from == -1 || tm.tm_mday != d || tm.tm_mon + 1 != m {
            return None;
        }
        Some((from, crate::locale::mktime(y, m, d + 1, 0, 0, 0) - 1))
    }

    /// A `modified:` value: a [`Period`], a date, or two dates joined by `..`.
    fn modified(&self, v: &str) -> Option<(i64, i64)> {
        if let Some(p) = Period::ALL.into_iter().find(|p| p.word() == v) {
            return Some(self.span(p));
        }
        match v.split_once("..") {
            Some((a, b)) => {
                let (a, b) = (self.day(a)?, self.day(b)?);
                Some((a.0.min(b.0), a.1.max(b.1)))
            }
            None => self.day(v),
        }
    }
}

/// A count of bytes with an optional unit (`B`, `KB`, `MB`, `GB`, `TB`, the `B` optional,
/// 1024 apart); a decimal point or comma.
fn bytes(v: &str) -> Option<u64> {
    let at = v
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .unwrap_or(v.len());
    let (num, unit) = v.split_at(at);
    let num: f64 = num.replace(',', ".").parse().ok()?;
    let scale = match unit {
        "" | "b" => 1,
        "k" | "kb" => KB,
        "m" | "mb" => MB,
        "g" | "gb" => GB,
        "t" | "tb" => GB * 1024,
        _ => return None,
    };
    let n = num * scale as f64;
    (n.is_finite() && n >= 0.0).then(|| n.min(u64::MAX as f64) as u64)
}

/// A `size:` value: a [`SizeRange`], or `>`, `>=`, `<` or `<=` and [`bytes`].
fn size(v: &str) -> Option<(u64, u64)> {
    if let Some(r) = SizeRange::ALL.into_iter().find(|r| r.word() == v) {
        return Some(r.bytes());
    }
    let (op, rest) = ["<=", ">=", "<", ">"]
        .into_iter()
        .find_map(|op| v.strip_prefix(op).map(|r| (op, r)))?;
    let n = bytes(rest)?;
    Some(match op {
        "<=" => (0, n),
        ">=" => (n, u64::MAX),
        // Nothing is under 0 bytes, which no range holds.
        "<" => n.checked_sub(1).map_or((1, 0), |n| (0, n)),
        _ => (n.saturating_add(1), u64::MAX),
    })
}

/// A search's text read as a name and terms.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Terms {
    /// The text with the terms taken out, the other words joined by one space; the whole text,
    /// trimmed, when it holds no term.
    pub name: String,
    /// Kinds an entry must each be: two different ones hold for nothing.
    pub kinds: Vec<Kind>,
    /// Bytes, both ends in; folders fail it.
    pub size: Option<(u64, u64)>,
    /// Modification time, epoch seconds, both ends in.
    pub modified: Option<(i64, i64)>,
}

fn meet<T: Ord + Copy>(had: Option<(T, T)>, new: (T, T)) -> Option<(T, T)> {
    Some(match had {
        Some((a, b)) => (a.max(new.0), b.min(new.1)),
        None => new,
    })
}

impl Terms {
    pub fn parse(text: &str, cal: &Calendar) -> Terms {
        let mut t = Terms::default();
        let mut words = Vec::new();
        let mut any = false;
        for w in text.split_whitespace() {
            let lower = w.to_lowercase();
            let taken = if [KIND, SIZE, MODIFIED].contains(&lower.as_str()) {
                // A key whose value is still to come narrows by nothing.
                Some(())
            } else if let Some(v) = lower.strip_prefix(KIND) {
                (Kind::ALL.into_iter().find(|k| k.word() == v)).map(|k| t.kinds.push(k))
            } else if let Some(v) = lower.strip_prefix(SIZE) {
                size(v).map(|r| t.size = meet(t.size, r))
            } else if let Some(v) = lower.strip_prefix(MODIFIED) {
                cal.modified(v).map(|r| t.modified = meet(t.modified, r))
            } else {
                None
            };
            match taken {
                Some(()) => any = true,
                None => words.push(w),
            }
        }
        t.name = match any {
            true => words.join(" "),
            false => text.trim().to_string(),
        };
        t
    }

    /// Whether any term narrows beyond the name.
    pub fn narrows(&self) -> bool {
        !self.kinds.is_empty() || self.size.is_some() || self.modified.is_some()
    }

    /// Whether an entry of `kind` that lists as a `folder`, `size` bytes, modified at `modified`
    /// holds every term.
    pub fn admits(
        &self,
        kind: Option<Kind>,
        folder: bool,
        size: u64,
        modified: Option<i64>,
    ) -> bool {
        self.kinds.iter().all(|k| kind == Some(*k))
            && self
                .size
                .is_none_or(|(min, max)| !folder && (min..=max).contains(&size))
            && self
                .modified
                .is_none_or(|(from, to)| modified.is_some_and(|t| (from..=to).contains(&t)))
    }

    /// Narrows `filter` by the terms, a kind read through `globs`.
    pub fn narrow(&self, filter: &mut Filter, globs: &Arc<MimeDb>) {
        filter.size = self.size;
        filter.time = self.modified.map(|(a, b)| (Stamp::Modified, a, b));
        filter.kind = (!self.kinds.is_empty()).then(|| KindIs {
            kinds: self.kinds.clone(),
            globs: globs.clone(),
        });
    }
}

/// The kinds a [`Filter`] asks a hit to be ([`Kind::at`]).
#[derive(Clone)]
pub struct KindIs {
    pub kinds: Vec<Kind>,
    pub globs: Arc<MimeDb>,
}

impl KindIs {
    pub(super) fn admits(&self, path: &Path, meta: &std::fs::Metadata) -> bool {
        let kind = Kind::at(path, meta, &self.globs);
        self.kinds.iter().all(|k| kind == Some(*k))
    }
}

impl PartialEq for KindIs {
    fn eq(&self, o: &KindIs) -> bool {
        self.kinds == o.kinds && Arc::ptr_eq(&self.globs, &o.globs)
    }
}

impl Eq for KindIs {}

impl std::fmt::Debug for KindIs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("KindIs").field(&self.kinds).finish()
    }
}

#[cfg(test)]
mod tests;
