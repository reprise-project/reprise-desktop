//! Recently used files in the freedesktop `recently-used.xbel`, where GTK and KDE record them
//! and [`record`] adds the files Reprise opens.

use crate::apps::{self, AppEntry};
use crate::listing;
use crate::places::RECENT;
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::HashSet;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `current` parses the file again only when its mtime or size changed: it often runs to megabytes.
#[derive(Debug)]
pub struct RecentFiles {
    path: Option<PathBuf>,
    stamp: Option<(std::time::SystemTime, u64)>,
    parsed: Vec<Bookmark>,
}

pub fn xbel_path() -> Option<PathBuf> {
    reprisexdg::data_home().map(|d| d.join("recently-used.xbel"))
}

impl RecentFiles {
    pub fn new() -> RecentFiles {
        RecentFiles::at(xbel_path())
    }

    pub fn at(path: Option<PathBuf>) -> RecentFiles {
        RecentFiles { path, stamp: None, parsed: Vec::new() }
    }

    /// Without the private ones, which only a program that recorded them may list.
    pub fn current(&mut self, limit: usize) -> Vec<PathBuf> {
        self.used_by(limit, |b| !b.private)
    }

    /// A taskbar button's jump list: the files a program `entry` recorded using ([`used_by_app`]).
    pub fn for_app(&mut self, limit: usize, entry: &AppEntry) -> Vec<PathBuf> {
        self.used_by(limit, |b| used_by_entry(b, entry))
    }

    /// The files that are there. One on a mount that does not answer is left out.
    fn used_by(&mut self, limit: usize, keep: impl Fn(&Bookmark) -> bool) -> Vec<PathBuf> {
        self.answering(limit, keep, Path::is_file, listing::LINK_WAIT, &listing::network_now())
    }

    fn answering(
        &mut self,
        limit: usize,
        keep: impl Fn(&Bookmark) -> bool,
        is_file: fn(&Path) -> bool,
        wait: Duration,
        network: &HashSet<PathBuf>,
    ) -> Vec<PathBuf> {
        let listed: Vec<PathBuf> =
            (self.bookmarks().iter()).filter(|b| keep(b)).map(|b| b.path.clone()).collect();
        let mut found = Vec::new();
        for run in listed.chunks(limit) {
            let there = listing::read_paths(run, Path::new(RECENT), is_file, wait, network);
            found.extend(run.iter().zip(there).filter(|(_, there)| *there).map(|(p, _)| p.clone()));
            if found.len() >= limit {
                found.truncate(limit);
                break;
            }
        }
        found
    }

    /// Newest first, whether or not the file still exists. Stats and reads only the xbel file.
    pub fn bookmarks(&mut self) -> &[Bookmark] {
        let Some(path) = &self.path else {
            return &[];
        };
        // Stat before reading: a write in between leaves an old stamp, so
        // the next call parses again.
        let stamp = std::fs::metadata(path).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        if stamp.is_none() || stamp != self.stamp {
            self.parsed = std::fs::read_to_string(path).map(|t| parse_xbel(&t)).unwrap_or_default();
            self.stamp = stamp;
        }
        &self.parsed
    }
}

pub fn used_by_entry(b: &Bookmark, entry: &AppEntry) -> bool {
    b.apps.iter().any(|(name, exec)| used_by_app(name, exec, entry))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub path: PathBuf,
    pub apps: Vec<(String, String)>,
    /// For the lists of the programs in `apps` alone.
    pub private: bool,
}

const BOOKMARK_NS: &str = "http://www.freedesktop.org/standards/desktop-bookmarks";
const MIME_NS: &str = "http://www.freedesktop.org/standards/shared-mime-info";

/// `text` with every byte at its place, but the references to control characters blanked: GLib
/// writes them into a title and the parser refuses them.
fn legal(text: &str) -> String {
    let mut out = text.to_string();
    for (at, _) in text.match_indices("&#x") {
        if let Some((code, _)) = text[at + 3..].split_once(';')
            && matches!(u32::from_str_radix(code, 16), Ok(1..=8 | 11 | 12 | 14..=31))
        {
            let len = "&#x;".len() + code.len();
            out.replace_range(at..at + len, &" ".repeat(len));
        }
    }
    out
}

/// `text` is [`legal`]. None when it is no XML.
fn parsed(text: &str) -> Option<Document<'_>> {
    let options = ParsingOptions { allow_dtd: true, ..ParsingOptions::default() };
    Document::parse_with_options(text, options).ok()
}

fn bookmarks<'a>(doc: &'a Document) -> impl Iterator<Item = Node<'a, 'a>> {
    doc.descendants().filter(|n| n.has_tag_name("bookmark"))
}

fn applications<'a>(el: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> {
    el.descendants().filter(|n| n.has_tag_name((BOOKMARK_NS, "application")))
}

fn attr<'a>(el: Node<'a, 'a>, name: &str) -> &'a str {
    el.attribute(name).unwrap_or_default()
}

/// The local file a bookmark's href names; None for another scheme.
fn bookmark_file(el: Node) -> Option<PathBuf> {
    crate::dropdata::file_uri_path(el.attribute("href")?)
}

/// The `file://` bookmarks, newest `modified` first; none of a file that is no XML.
pub fn parse_xbel(text: &str) -> Vec<Bookmark> {
    let text = legal(text);
    let Some(doc) = parsed(&text) else {
        return Vec::new();
    };
    let mut found: Vec<(&str, Bookmark)> = bookmarks(&doc)
        .filter_map(|el| {
            let path = bookmark_file(el)?;
            let used = |a| (attr(a, "name").to_string(), attr(a, "exec").to_string());
            let apps = applications(el).map(used).collect();
            let private = el.descendants().any(|n| n.has_tag_name((BOOKMARK_NS, "private")));
            Some((attr(el, "modified"), Bookmark { path, apps, private }))
        })
        .collect();
    found.sort_by(|a, b| stamp_order(b.0).cmp(&stamp_order(a.0)));
    found.into_iter().map(|(_, b)| b).collect()
}

/// An ISO 8601 stamp as a key that sorts by time: whole seconds, then nanoseconds if any.
fn stamp_order(stamp: &str) -> (&str, String) {
    let end = stamp.find(['.', 'Z']).unwrap_or(stamp.len());
    let digits = (stamp[end..].strip_prefix('.'))
        .map_or("", |f| &f[..f.find(|c: char| !c.is_ascii_digit()).unwrap_or(f.len())]);
    (&stamp[..end], format!("{digits:0<9}"))
}

/// Whether an xbel application entry is the program `entry` starts: what `exec` runs
/// ([`program_of`]) or `name`, against the entry's `Exec` or `Name`, case-insensitively.
pub fn used_by_app(name: &str, exec: &str, entry: &AppEntry) -> bool {
    // GLib records exec shell-quoted as a whole: 'gedit %u'.
    let exec = exec.trim();
    let exec = exec.strip_prefix('\'').and_then(|e| e.strip_suffix('\'')).unwrap_or(exec);
    let recorded = program_of(&apps::exec_argv(exec));
    let program = program_of(&apps::exec_argv(&entry.exec_line));
    let label = entry.name.to_lowercase();
    let name = name.trim().to_lowercase();
    let is_it = |w: &str| Some(w) == program.as_deref() || w == label;
    recorded.as_deref().is_some_and(is_it) || (!name.is_empty() && is_it(&name))
}

/// The first word's file name, lowercased, past a leading `env` with its options and VAR=value; for
/// `flatpak run`, the app id after its options.
pub fn program_of(argv: &[String]) -> Option<String> {
    let base = |p: &str| p.rsplit('/').next().unwrap_or(p).to_lowercase();
    let mut args = argv.iter().map(String::as_str);
    let mut first = args.next()?;
    if base(first) == "env" {
        first = args.find(|a| !a.starts_with('-') && !a.contains('='))?;
    }
    if base(first) == "flatpak" {
        let mut rest = args.skip_while(|a| a.starts_with('-'));
        if rest.next() == Some("run") {
            return rest.find(|a| !a.starts_with('-')).map(str::to_lowercase);
        }
    }
    Some(base(first)).filter(|p| !p.is_empty())
}

/// Bookmarks [`record`] keeps; the oldest by `modified` go first.
pub const MAX_BOOKMARKS: usize = 500;

/// A `recently-used.xbel` larger than this is left alone.
const MAX_XBEL_BYTES: u64 = 32 * 1024 * 1024;

const XBEL_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<xbel version=\"1.0\"\n      \
xmlns:bookmark=\"http://www.freedesktop.org/standards/desktop-bookmarks\"\n      \
xmlns:mime=\"http://www.freedesktop.org/standards/shared-mime-info\"\n>";

/// A file that was opened, the desktop entry that opened it, and its mime type.
pub type Opening<'a> = (&'a Path, Option<&'a AppEntry>, Option<&'a str>);

/// Records each opened regular file in the session's xbel, in one rewrite. A copy out of a
/// compressed folder ([`crate::archive::is_copy`]) is left out: its folder goes a day later.
pub fn record(opened: &[Opening]) -> io::Result<()> {
    let xbel = xbel_path().ok_or_else(|| io::Error::other("no data directory"))?;
    record_at(&xbel, opened)
}

/// [`record`] into the xbel file at `xbel`, each path made [`absolute`].
pub fn record_at(xbel: &Path, opened: &[Opening]) -> io::Result<()> {
    let absolute: Vec<_> = opened
        .iter()
        .filter_map(|o| absolute(o.0).map(|p| (p, o.1, o.2)))
        .filter(|o| o.0.is_file() && !crate::archive::is_copy(&o.0))
        .collect();
    if absolute.is_empty() {
        return Ok(());
    }
    let opened: Vec<Opening> = absolute.iter().map(|(p, a, m)| (p.as_path(), *a, *m)).collect();
    record_in(xbel, &opened, std::time::SystemTime::now)
}

/// `path` joined to the current directory with `.` and `..` dropped by name, as GLib's writers
/// record it; when dropping a `..` past a symlink would name another file, the folder is resolved.
fn absolute(path: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let joined = std::path::absolute(path).ok()?;
    let clean = crate::ops::lexical(&joined);
    let inode = |p: &Path| std::fs::metadata(p).map(|m| (m.dev(), m.ino())).ok();
    let same = clean == joined || inode(&clean).is_some_and(|i| inode(&joined) == Some(i));
    if same {
        return Some(clean);
    }
    let folder = joined.parent()?.canonicalize().ok()?;
    Some(folder.join(joined.file_name()?))
}

/// [`record`] into the xbel file at `xbel`, stamped `now()` once the lock is held. A damaged one
/// is kept beside it and starts over.
pub fn record_in(
    xbel: &Path,
    opened: &[Opening],
    now: impl FnOnce() -> std::time::SystemTime,
) -> io::Result<()> {
    make(xbel)?;
    edit_xbel(xbel, true, |old| {
        let stamp = iso8601(now());
        let add = |new: String, &(path, app, mime): &Opening| {
            let app = app.map(|e| (e.name.as_str(), format!("'{}'", e.exec_line)));
            let app = app.as_ref().map(|(n, e)| (*n, e.as_str()));
            recorded(&new, path, app, mime, &stamp)
        };
        let on = |old: &str| opened.iter().try_fold(old.to_string(), add);
        let new = on(old);
        // One that is not UTF-8 comes as no text.
        if new.is_none() || old.is_empty() && std::fs::metadata(xbel)?.len() > 0 {
            crate::ops::keep_bad(xbel)?;
        }
        new.or_else(|| on("")).ok_or_else(unreadable)
    })
}

/// Takes `path` off `entry`'s jump list; its bookmark goes once no program is left on it.
pub fn forget_at(xbel: &Path, path: &Path, entry: &AppEntry) -> io::Result<()> {
    edit_present(xbel, |old| forgotten(old, path, |name, exec| used_by_app(name, exec, entry)))
}

/// `old` with the application entries `used` picks (by name and exec) taken off `path`'s
/// bookmarks, one left with none taken out whole, every other byte kept; None for no xbel.
pub fn forgotten(old: &str, path: &Path, used: impl Fn(&str, &str) -> bool) -> Option<String> {
    let text = legal(old);
    let doc = parsed(&text)?;
    let mut edits = Vec::new();
    for el in bookmarks(&doc).filter(|el| bookmark_file(*el).as_deref() == Some(path)) {
        let (taken, left): (Vec<_>, Vec<_>) =
            applications(el).partition(|a| used(attr(*a, "name"), attr(*a, "exec")));
        let gone = if left.is_empty() && !taken.is_empty() { vec![el] } else { taken };
        edits.extend(gone.iter().map(|n| cut(old, n)));
    }
    Some(with_edits(old, edits))
}

/// Take `path` off the recent files for every program: each bookmark of it goes whole.
pub fn remove_at(xbel: &Path, path: &Path) -> io::Result<()> {
    edit_present(xbel, |old| removed(old, path))
}

/// `old` with every bookmark of `path` taken out whole, every other byte kept; None for no xbel.
pub fn removed(old: &str, path: &Path) -> Option<String> {
    let text = legal(old);
    let doc = parsed(&text)?;
    let gone = bookmarks(&doc).filter(|el| bookmark_file(*el).as_deref() == Some(path));
    Some(with_edits(old, gone.map(|el| cut(old, &el)).collect()))
}

/// What to put where in a text.
type Edit = (Range<usize>, String);

/// Every byte outside the edits stays.
fn with_edits(text: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|(at, _)| at.start);
    let mut out = text.to_string();
    for (at, new) in edits.into_iter().rev() {
        out.replace_range(at, &new);
    }
    out
}

/// Takes `el` out from where its line begins, its line break included, so no blank one is left.
fn cut(old: &str, el: &Node) -> Edit {
    let before = old[..el.range().start].trim_end_matches([' ', '\t']);
    (before.strip_suffix('\n').unwrap_or(before).len()..el.range().end, String::new())
}

fn unreadable() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unreadable recently-used.xbel")
}

/// Replaces `xbel` with what `edit` makes of it under its lock; with `reset` one that is not UTF-8
/// comes as no text. GLib's writers take no lock, so a bookmark one writes meanwhile is lost.
fn edit_xbel(
    xbel: &Path,
    reset: bool,
    edit: impl FnOnce(&str) -> io::Result<String>,
) -> io::Result<()> {
    let now = std::fs::metadata(xbel)?;
    if !now.is_file() || now.len() > MAX_XBEL_BYTES {
        return Err(unreadable());
    }
    crate::ops::locked_edit(xbel, reset, edit)?.map(drop)
}

/// [`edit_xbel`], with nothing to take from no xbel; None from `edit` is no readable one.
fn edit_present(xbel: &Path, edit: impl FnOnce(&str) -> Option<String>) -> io::Result<()> {
    match edit_xbel(xbel, false, |old| edit(old).ok_or_else(unreadable)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        edited => edited,
    }
}

/// Makes a missing `xbel`, empty and 0600; a link's target too, but no folder past the link.
fn make(xbel: &Path) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = xbel.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let at = crate::ops::real_path(xbel)?;
    match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(at) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

/// Leaves `xbel` with no bookmarks, for GTK and KDE programs too; what it held is not read.
pub fn clear_at(xbel: &Path) -> io::Result<()> {
    let empty = format!("{XBEL_HEAD}\n</xbel>\n");
    make(xbel)?;
    crate::ops::locked_with(xbel, || crate::ops::write_atomic(xbel, empty.as_bytes()))?
}

/// `t` in UTC to the microsecond, as GLib writes xbel stamps: `2026-10-26T09:05:00.250000Z`.
fn iso8601(t: std::time::SystemTime) -> String {
    format!("{:.6}", jiff::Timestamp::try_from(t).unwrap_or_default())
}

fn xml_escape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

const FREEDESKTOP: &str = "http://freedesktop.org";

fn mime_entry(mime: &str) -> String {
    format!("\n          <mime:mime-type type=\"{}\"/>", xml_escape(mime))
}

fn app_entry(name: &str, exec: &str, stamp: &str, count: u64) -> String {
    format!(
        "<bookmark:application name=\"{}\" exec=\"{}\" modified=\"{stamp}\" count=\"{count}\"/>",
        xml_escape(name),
        xml_escape(exec)
    )
}

/// Sets attribute `name` of `el`, which has others, to `value`, an escaped string.
fn set_attr(el: Node, name: &str, value: &str) -> Option<Edit> {
    if let Some(a) = el.attribute_node(name) {
        return Some((a.range_value(), value.to_string()));
    }
    let end = el.attributes().next_back()?.range().end;
    Some((end..end, format!(" {name}=\"{value}\"")))
}

/// Where the end tag of `el` begins; None for an element without one.
fn end_tag(old: &str, el: Node) -> Option<usize> {
    old[el.range()].rfind("</").map(|at| el.range().start + at)
}

fn list_end(old: &str, el: Node) -> Option<usize> {
    let mut lists = el.descendants().filter(|n| n.has_tag_name((BOOKMARK_NS, "applications")));
    lists.find_map(|n| end_tag(old, n))
}

fn count(app: Node) -> u64 {
    attr(app, "count").parse().unwrap_or(0)
}

/// Moves the programs of `others`, bookmarks of the same file, to `el`; one in several adds the
/// counts.
fn merged(old: &str, el: Node, others: &[Node]) -> Option<Vec<Edit>> {
    let mut edits: Vec<Edit> = others.iter().map(|other| cut(old, other)).collect();
    let own = applications(el).count();
    let all: Vec<Node> =
        applications(el).chain(others.iter().flat_map(|other| applications(*other))).collect();
    for (i, a) in all.iter().enumerate() {
        let same = |b: &&Node| attr(**b, "name") == attr(*a, "name");
        if all[..i].iter().any(|b| same(&b)) {
            continue;
        }
        let sum: u64 = all.iter().filter(same).map(|b| count(*b)).sum();
        let (at, sum) = set_attr(*a, "count", &sum.to_string())?;
        edits.push(if i < own {
            (at, sum)
        } else {
            let (entry, end) = (a.range(), list_end(old, el)?);
            let at = at.start - entry.start..at.end - entry.start;
            (end..end, format!("  {}\n          ", with_edits(&old[entry], vec![(at, sum)])))
        });
    }
    Some(edits)
}

/// One more use of the bookmark `el` by `app` at `stamp`: new times, the count bumped or an entry
/// added, `mime` added when it has none.
fn used_again(
    old: &str,
    el: Node,
    app: Option<(&str, &str)>,
    mime: Option<&str>,
    stamp: &str,
) -> Option<Vec<Edit>> {
    let mut edits = vec![set_attr(el, "modified", stamp)?, set_attr(el, "visited", stamp)?];
    let mut meta = String::new();
    if let Some(m) = mime
        && !el.descendants().any(|n| n.has_tag_name((MIME_NS, "mime-type")))
    {
        meta.push_str(&mime_entry(m));
    }
    if let Some((name, exec)) = app {
        let own = applications(el).find(|a| attr(*a, "name") == name);
        let entry = app_entry(name, exec, stamp, own.map_or(0, count) + 1);
        match (own, list_end(old, el)) {
            (Some(own), _) => edits.push((own.range(), entry)),
            (None, Some(end)) => edits.push((end..end, format!("  {entry}\n          "))),
            (None, None) => meta.push_str(&format!(
                "\n          <bookmark:applications>\n            {entry}\n          </bookmark:applications>"
            )),
        }
    }
    if meta.is_empty() {
        return Some(edits);
    }
    let children = || el.descendants().filter(|n| end_tag(old, *n).is_some());
    let of_ours = |n: &Node| n.has_tag_name("metadata") && attr(*n, "owner") == FREEDESKTOP;
    if let Some(m) = children().find(of_ours) {
        let start = m.first_child().map_or_else(|| end_tag(old, m), |c| Some(c.range().start))?;
        edits.push((start..start, meta));
        return Some(edits);
    }
    let meta = format!("  <metadata owner=\"{FREEDESKTOP}\">{meta}\n      </metadata>\n    ");
    edits.push(match children().find(|n| n.has_tag_name("info")) {
        Some(info) => end_tag(old, info).map(|end| (end..end, meta))?,
        None => {
            end_tag(old, el).map(|end| (end..end, format!("  <info>\n    {meta}</info>\n  ")))?
        }
    });
    Some(edits)
}

/// `old` with `path` recorded at `stamp` as opened by `app` (`(name, exec)`). A bookmark already
/// there keeps everything it holds and gets new times and a count up by one. Past [`MAX_BOOKMARKS`]
/// the oldest go. None when `old` cannot be read as xbel.
pub fn recorded(
    old: &str,
    path: &Path,
    app: Option<(&str, &str)>,
    mime: Option<&str>,
    stamp: &str,
) -> Option<String> {
    let old = if old.trim().is_empty() { "<xbel/>" } else { old };
    let again = |old: String| recorded(&old, path, app, mime, stamp);
    let text = legal(old);
    let doc = parsed(&text)?;
    let root = doc.root_element();
    if !root.has_tag_name("xbel") {
        return None;
    }
    let names = [("bookmark", BOOKMARK_NS), ("mime", MIME_NS)];
    let known = names.iter().all(|(p, ns)| root.lookup_namespace_uri(Some(p)) == Some(ns));
    let Some(end) = end_tag(old, root).filter(|_| known) else {
        let held = root.first_child().zip(root.last_child());
        let held = held.map_or("", |(a, b)| &old[a.range().start..b.range().end]);
        return again(format!("{XBEL_HEAD}{held}\n</xbel>\n"));
    };
    let (ours, mut kept): (Vec<Node>, Vec<Node>) =
        bookmarks(&doc).partition(|el| bookmark_file(*el).as_deref() == Some(path));
    let whole = || ours.iter().filter(|el| end_tag(old, **el).is_some());
    let Some(el) = whole().find(|el| list_end(old, **el).is_some()).or(whole().next()).copied()
    else {
        let uri = xml_escape(&crate::thumbnails::file_uri(path));
        let added = ours.first().and_then(|el| el.attribute("added")).unwrap_or(stamp);
        let bare = format!(
            "\n  <bookmark href=\"{uri}\" added=\"{added}\">\n    <info>\n      \
             <metadata owner=\"{FREEDESKTOP}\">\n      </metadata>\n    </info>\n  </bookmark>\n"
        );
        let at = old[..end].trim_end().len()..end;
        return again(with_edits(old, vec![(at, bare)]));
    };
    let others: Vec<Node> = ours.into_iter().filter(|other| *other != el).collect();
    if !others.is_empty() {
        return again(with_edits(old, merged(old, el, &others)?));
    }
    let mut edits = used_again(old, el, app, mime, stamp)?;
    kept.sort_by(|a, b| stamp_order(attr(*b, "modified")).cmp(&stamp_order(attr(*a, "modified"))));
    edits.extend(kept.iter().skip(MAX_BOOKMARKS - 1).map(|el| cut(old, el)));
    Some(with_edits(old, edits))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn recent_files_follow_the_xbel_file() {
        let dir = std::env::temp_dir().join(format!("reprise-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, "").unwrap();
        std::fs::write(&b, "").unwrap();
        let xbel = dir.join("recently-used.xbel");
        let mark = |p: &Path, t: &str| {
            format!(r#"<bookmark href="file://{}" modified="{t}"/>"#, p.display())
        };
        let doc = |marks: String| format!("<xbel>{marks}</xbel>");
        std::fs::write(&xbel, doc(mark(&a, "1"))).unwrap();
        let mut recent = RecentFiles::at(Some(xbel.clone()));
        assert_eq!(recent.current(10), vec![a.clone()]);
        std::fs::write(&xbel, doc(mark(&a, "1") + &mark(&b, "2"))).unwrap();
        assert_eq!(recent.current(10), [b.clone(), a.clone()]);
        assert_eq!(recent.current(1), vec![b.clone()]);
        std::fs::remove_file(&b).unwrap();
        assert_eq!(recent.current(10), vec![a.clone()]);
        std::fs::remove_file(&xbel).unwrap();
        assert!(recent.current(10).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stamp_without_a_fraction_sorts_before_one_later_in_its_second() {
        let mark =
            |name: &str, t: &str| format!(r#"<bookmark href="file:///{name}" modified="{t}"/>"#);
        let xbel = [
            mark("whole", "2026-10-26T09:05:00Z"),
            mark("quarter", "2026-10-26T09:05:00.250000Z"),
            mark("half", "2026-10-26T09:05:00.5Z"),
            mark("next", "2026-10-26T09:05:01Z"),
        ]
        .concat();
        let order: Vec<_> =
            (parse_xbel(&format!("<xbel>{xbel}</xbel>")).into_iter()).map(|b| b.path).collect();
        let want = ["/next", "/half", "/quarter", "/whole"].map(PathBuf::from);
        assert_eq!(order, want);
    }

    #[test]
    fn clearing_leaves_an_xbel_with_no_bookmarks_and_its_mode() {
        let dir = tempfile::tempdir().unwrap();
        let (a, xbel) = (dir.path().join("a.txt"), dir.path().join("recently-used.xbel"));
        std::fs::write(&a, "").unwrap();
        record_at(&xbel, &[(&a, None, Some("text/plain"))]).unwrap();
        assert_eq!(RecentFiles::at(Some(xbel.clone())).current(10), [a]);
        clear_at(&xbel).unwrap();
        assert!(RecentFiles::at(Some(xbel.clone())).current(10).is_empty());
        let text = std::fs::read_to_string(&xbel).unwrap();
        assert!(text.starts_with(XBEL_HEAD) && !text.contains("<bookmark "), "{text}");
        let mode = std::fs::metadata(&xbel).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn recent_files_filter_by_the_application_that_used_them() {
        let dir = std::env::temp_dir().join(format!("reprise-recent-app-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = |n: &str| {
            let p = dir.join(n);
            std::fs::write(&p, "").unwrap();
            p
        };
        let (notes, todo, pic, both) =
            (file("notes.txt"), file("todo.txt"), file("pic.png"), file("both.txt"));
        let mark = |p: &Path, t: &str, apps: &[(&str, &str)]| {
            let apps: String = apps
                .iter()
                .map(|(n, e)| {
                    format!(
                        "<bookmark:application name=\"{n}\" exec=\"{e}\" modified=\"{t}\" count=\"1\"/>"
                    )
                })
                .collect();
            format!(
                "<bookmark href=\"file://{}\" added=\"{t}\" modified=\"{t}\">\
                 <info><metadata owner=\"http://freedesktop.org\">\
                 <bookmark:applications>{apps}</bookmark:applications>\
                 </metadata></info></bookmark>\n",
                p.display()
            )
        };
        let xbel = dir.join("recently-used.xbel");
        let text = mark(&notes, "2026-01-01T00:00:00Z", &[("gedit", "&apos;gedit %u&apos;")])
            + &mark(
                &pic,
                "2026-01-02T00:00:00Z",
                &[("Image Viewer", "&apos;/usr/bin/eog %U&apos;")],
            )
            + &mark(&todo, "2026-01-03T00:00:00Z", &[("org.gnome.gedit", "&apos;gedit %u&apos;")])
            + &mark(&both, "2026-01-04T00:00:00Z", &[("Image Viewer", "eog"), ("gedit", "gedit")]);
        std::fs::write(&xbel, format!("{XBEL_HEAD}{text}</xbel>")).unwrap();
        let entry = |name: &str, exec: &str| {
            apps::parse_desktop(
                &format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n"),
                &"x.desktop".parse().unwrap(),
            )
            .unwrap()
        };
        let gedit = entry("Text Editor", "gedit %U");
        let eog = entry("Image Viewer", "eog-wrapper %U");
        let mut recent = RecentFiles::at(Some(xbel));
        assert_eq!(recent.for_app(10, &gedit), [both.clone(), todo.clone(), notes.clone()]);
        assert_eq!(recent.for_app(1, &gedit), std::slice::from_ref(&both));
        // By Name: the recorded exec's program differs from the entry's.
        assert_eq!(recent.for_app(10, &eog), [both.clone(), pic.clone()]);
        let private = text.replacen("</metadata>", "<bookmark:private/></metadata>", 1);
        std::fs::write(recent.path.as_ref().unwrap(), format!("{XBEL_HEAD}{private}</xbel>"))
            .unwrap();
        assert_eq!(recent.for_app(10, &gedit), [both.clone(), todo.clone(), notes]);
        assert_eq!(recent.current(10), [both, todo, pic], "notes.txt is gedit's alone");
        assert!(recent.for_app(10, &entry("Terminal", "foot")).is_empty());
        // `env`, `flatpak run` and a quoted path with spaces name the program they run.
        let wrapped = |exec: &str| used_by_app("", exec, &gedit);
        assert!(wrapped("'env LANG=C GTK_THEME=x gedit %u'"));
        assert!(wrapped("'/usr/bin/env -i PATH=/bin /usr/bin/gedit'"));
        assert!(wrapped("'\"/opt/My Apps/gedit\" %u'"));
        assert!(!wrapped("'env LANG=C eog %u'"));
        assert!(!wrapped("'\"/opt/My gedit/eog\" %u'"));
        let flat = entry(
            "Builder",
            "/usr/bin/flatpak run --branch=stable --arch=x86_64 --command=gnome-builder org.gnome.Builder @@u %U @@",
        );
        assert!(used_by_app("", "'flatpak run org.gnome.Builder %U'", &flat));
        assert!(used_by_app("org.gnome.Builder", "'gnome-builder'", &flat));
        assert!(!used_by_app("", "'flatpak run org.gnome.gedit'", &flat));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn editor() -> AppEntry {
        apps::parse_desktop(
            "[Desktop Entry]\nType=Application\nName=Text & Notes\nExec=notes %U\n",
            &"notes.desktop".parse().unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn a_recorded_file_parses_back_with_its_program() {
        let dir = std::env::temp_dir().join(format!("reprise-recent-rec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let doc = dir.file("Fish & chips.txt", "");
        let xbel = dir.join("share/recently-used.xbel");
        let at = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        let notes = editor();
        record_in(&xbel, &[(&doc, Some(&notes), Some("text/plain"))], || at(1_800_000_000))
            .unwrap();
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(&xbel).unwrap().permissions(),
        );
        assert_eq!(mode & 0o777, 0o600, "only its owner reads the new list");
        let text = std::fs::read_to_string(&xbel).unwrap();
        assert!(
            text.contains("href=\"file://") && text.contains("Fish%20&amp;%20chips.txt\""),
            "the space is percent-encoded and the & escaped: {text}"
        );
        assert!(text.contains("name=\"Text &amp; Notes\""), "{text}");
        assert!(text.contains("<mime:mime-type type=\"text/plain\"/>"), "{text}");
        assert!(text.contains("modified=\"2027-01-15T08:00:00.000000Z\""), "{text}");
        let mut recent = RecentFiles::at(Some(xbel.clone()));
        assert_eq!(recent.current(10), vec![doc.clone()]);
        assert_eq!(recent.for_app(10, &notes), vec![doc.clone()]);

        let other = dir.file("other.txt", "");
        record_in(&xbel, &[(&other, None, None)], || at(1_800_000_100)).unwrap();
        record_in(&xbel, &[(&doc, Some(&notes), None)], || at(1_800_000_200)).unwrap();
        let text = std::fs::read_to_string(&xbel).unwrap();
        assert_eq!(text.matches("<bookmark ").count(), 2, "one bookmark per file: {text}");
        assert!(text.contains("count=\"2\""), "a second open counts up: {text}");
        assert!(text.contains("added=\"2027-01-15T08:00:00.000000Z\""), "{text}");
        assert_eq!(recent.current(10), [doc.clone(), other.clone()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recording_keeps_other_programs_and_caps_the_bookmarks() {
        let gtk = r#"<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0"
      xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks"
      xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info"
>
  <bookmark href="file:///home/u/a.txt" added="2026-01-01T00:00:00Z" modified="2026-01-01T00:00:00Z" visited="2026-01-01T00:00:00Z">
    <info>
      <metadata owner="http://freedesktop.org">
        <mime:mime-type type="text/plain"/>
        <bookmark:applications>
          <bookmark:application name="gedit" exec="&apos;gedit %u&apos;" modified="2026-01-01T00:00:00Z" count="3"/>
        </bookmark:applications>
      </metadata>
    </info>
  </bookmark>
</xbel>"#;
        let notes = editor();
        let exec = format!("'{}'", notes.exec_line);
        let app = Some((notes.name.as_str(), exec.as_str()));
        let a = Path::new("/home/u/a.txt");
        let out = recorded(gtk, a, app, Some("text/plain"), "2026-02-01T00:00:00Z").unwrap();
        let marks = parse_xbel(&out);
        assert_eq!(marks.len(), 1);
        let names: Vec<&str> = marks[0].apps.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["gedit", "Text & Notes"]);
        assert!(out.contains("count=\"3\""), "gedit's count stays: {out}");
        assert!(out.contains("added=\"2026-01-01T00:00:00Z\""), "{out}");

        let mut many = String::new();
        for i in 0..MAX_BOOKMARKS + 5 {
            let stamp = format!("2026-01-01T00:{:02}:{:02}Z", i / 60, i % 60);
            let mark = format!("<bookmark href=\"file:///f/{i}\" modified=\"{stamp}\"/>\n");
            many.push_str(&mark);
        }
        let doc = format!("{}\n{many}</xbel>", XBEL_HEAD);
        let out = recorded(&doc, Path::new("/f/new"), None, None, "2027-01-01T00:00:00Z").unwrap();
        let marks = parse_xbel(&out);
        assert_eq!(marks.len(), MAX_BOOKMARKS);
        assert_eq!(marks[0].path, Path::new("/f/new"));
        assert!(marks.iter().all(|b| b.path != Path::new("/f/5")), "the oldest go");
        assert!(marks.iter().any(|b| b.path == Path::new("/f/6")));
        assert!(recorded("<xbel><bookmark href=\"x\">", a, None, None, "t").is_none());
    }

    #[test]
    fn a_damaged_list_starts_over_and_stays_as_a_copy() {
        let t = tempfile::tempdir().unwrap();
        let a = t.file("a.txt", "");
        let xbel = t.path().join("recently-used.xbel");
        record_at(&xbel, &[(&a, None, None)]).unwrap();
        let whole = std::fs::read(&xbel).unwrap();
        let half = &whole[..whole.len() / 2];
        for (bad, copy) in [
            (half, Some("bad")),
            (&[0; 9], Some("bad-2")),
            (&[half, b"\xff"].concat(), Some("bad-3")),
            (b"", None),
        ] {
            std::fs::write(&xbel, bad).unwrap();
            record_at(&xbel, &[(&a, None, None)]).unwrap();
            assert_eq!(
                RecentFiles::at(Some(xbel.clone())).current(10),
                std::slice::from_ref(&a),
                "{copy:?}"
            );
            let copy = xbel.with_extension(format!("xbel.{}", copy.unwrap_or("bad-4")));
            assert_eq!(std::fs::read(copy).unwrap_or_default(), bad);
        }
        assert!(!xbel.with_extension("xbel.bad-4").exists());
    }

    #[test]
    fn relative_and_dotdot_past_a_symlink_paths_record_the_file_reached() {
        let dir = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(dir.path()).unwrap();
        let doc = dir.file("a.txt", "");
        let up: PathBuf =
            std::env::current_dir().unwrap().components().skip(1).map(|_| "..").collect();
        let relative = up.join(doc.strip_prefix("/").unwrap());
        std::fs::create_dir_all(dir.join("deep/inner")).unwrap();
        dir.file("deep/b.txt", "");
        dir.file("b.txt", "");
        std::os::unix::fs::symlink(dir.join("deep/inner"), dir.join("link")).unwrap();
        let past_link = dir.join("link/../b.txt");
        let xbel = dir.join("recently-used.xbel");
        let notes = editor();
        record_at(&xbel, &[(&relative, Some(&notes), None), (&past_link, Some(&notes), None)])
            .unwrap();
        let mut paths: Vec<_> = parse_xbel(&std::fs::read_to_string(&xbel).unwrap())
            .into_iter()
            .map(|b| b.path)
            .collect();
        paths.sort();
        assert_eq!(paths, [doc, dir.join("deep/b.txt")]);
    }

    #[test]
    fn an_updated_bookmark_keeps_its_title_groups_and_private_flag() {
        let gimp = format!(
            r#"{XBEL_HEAD}
  <bookmark href="file:///home/u/p.png" added="2026-01-01T00:00:00Z" modified="2026-01-01T00:00:00Z" visited="2026-01-01T00:00:00Z">
    <title>Holiday&#x1;</title>
    <info>
      <metadata owner="http://freedesktop.org">
        <mime:mime-type type="image/png"/>
        <bookmark:groups>
          <bookmark:group>Graphics</bookmark:group>
        </bookmark:groups>
        <bookmark:applications>
          <bookmark:application name="GNU Image Manipulation Program" exec="&apos;gimp %U&apos;" modified="2026-01-01T00:00:00Z" count="2"/>
          <bookmark:application name="Text &amp; Notes" exec="&apos;notes&apos;" modified="2026-01-01T00:00:00Z" count="4"/>
        </bookmark:applications>
        <bookmark:private/>
      </metadata>
    </info>
  </bookmark>
</xbel>"#
        );
        let notes = editor();
        let exec = format!("'{}'", notes.exec_line);
        let app = Some((notes.name.as_str(), exec.as_str()));
        let p = Path::new("/home/u/p.png");
        let out = recorded(&gimp, p, app, Some("text/plain"), "2026-02-01T00:00:00Z").unwrap();
        for kept in [
            "<title>Holiday&#x1;</title>",
            "<bookmark:group>Graphics</bookmark:group>",
            "<bookmark:private/>",
            "count=\"2\"",
            "added=\"2026-01-01T00:00:00Z\"",
            "<mime:mime-type type=\"image/png\"/>",
        ] {
            assert!(out.contains(kept), "{kept} is kept: {out}");
        }
        assert!(!out.contains("text/plain"), "an existing mime type stays: {out}");
        assert!(out.contains("count=\"5\""), "our count goes from 4 to 5: {out}");
        assert!(out.contains("visited=\"2026-02-01T00:00:00Z\""), "{out}");
        let marks = parse_xbel(&out);
        assert_eq!(marks.len(), 1);
        let names: Vec<&str> = marks[0].apps.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["GNU Image Manipulation Program", "Text & Notes"]);

        let other = Some(("Viewer", "'viewer %f'"));
        let out = recorded(&gimp, p, other, None, "2026-02-01T00:00:00Z").unwrap();
        let names: Vec<String> = parse_xbel(&out)[0].apps.iter().map(|(n, _)| n.clone()).collect();
        assert_eq!(names.len(), 3, "a new program joins the list: {out}");
        assert!(out.contains("<bookmark:private/>"));
    }

    #[test]
    fn two_bookmarks_for_one_file_become_one_holding_both_programs() {
        let mark = |apps: &str| {
            format!(
                r#"<bookmark href="file:///home/u/p.png" added="1" modified="1" visited="1">
    <info>
      <metadata owner="http://freedesktop.org">
        <bookmark:applications>
          {apps}
        </bookmark:applications>
      </metadata>
    </info>
  </bookmark>"#
            )
        };
        let entry = |name: &str, count: u32| {
            format!(
                r#"<bookmark:application name="{name}" exec="'{name}'" modified="1" count="{count}"/>"#
            )
        };
        let bare = r#"<bookmark href="file:///home/u/p.png" added="1"/>"#;
        let last = mark(&(entry("Viewer", 3) + &entry("Paint", 5) + &entry("Gimp", 4)));
        let old = format!(
            "{XBEL_HEAD}\n  {bare}\n  {}\n  {last}\n</xbel>",
            mark(&(entry("Gimp", 2) + &entry("Viewer", 1)))
        );
        let p = Path::new("/home/u/p.png");
        let out = recorded(&old, p, Some(("Gimp", "'Gimp'")), None, "2").unwrap();
        assert_eq!(parse_xbel(&out).len(), 1, "{out}");
        let doc = Document::parse(&out).unwrap();
        let used: Vec<_> =
            applications(doc.root()).map(|a| (attr(a, "name"), attr(a, "count"))).collect();
        assert_eq!(used, [("Gimp", "7"), ("Viewer", "4"), ("Paint", "5")]);
    }

    #[test]
    fn forgetting_a_file_takes_only_that_programs_entry_off_its_bookmark() {
        let mail = "<bookmark:application name=\"Mail\" exec=\"&apos;mail %u&apos;\" modified=\"2026-01-01T00:00:00Z\" count=\"1\"/>";
        let mark = |file: &str, apps: &str| {
            format!(
                "  <bookmark href=\"file:///home/u/{file}\" added=\"2026-01-01T00:00:00Z\" modified=\"2026-01-01T00:00:00Z\">\n    <info>\n      <metadata owner=\"http://freedesktop.org\">\n          <bookmark:applications>{apps}\n          </bookmark:applications>\n      </metadata>\n    </info>\n  </bookmark>\n"
            )
        };
        let paint = "\n            <bookmark:application name=\"Paint\" exec=\"&apos;paint %u&apos;\" modified=\"2026-01-01T00:00:00Z\" count=\"2\"/>";
        let doc = |marks: &str| format!("{XBEL_HEAD}\n{marks}</xbel>\n");
        let both = format!("\n            {mail}{paint}");
        let old = doc(&(mark("a.txt", &format!("\n            {mail}")) + &mark("b.png", &both)));
        let is_mail = |name: &str, _: &str| name == "Mail";
        let a = forgotten(&old, Path::new("/home/u/a.txt"), is_mail).unwrap();
        assert_eq!(a, doc(&mark("b.png", &both)), "a bookmark left with no program goes whole");
        let b = forgotten(&old, Path::new("/home/u/b.png"), is_mail).unwrap();
        assert_eq!(
            b,
            doc(&(mark("a.txt", &format!("\n            {mail}")) + &mark("b.png", paint)))
        );
        let parsed = parse_xbel(&b);
        assert_eq!(parsed.iter().find(|m| m.path.ends_with("b.png")).unwrap().apps.len(), 1);
        let none = forgotten(&old, Path::new("/home/u/c.txt"), is_mail).unwrap();
        assert_eq!(none, old, "a file it holds no bookmark of leaves every byte");
        let other = forgotten(&old, Path::new("/home/u/a.txt"), |n, _| n == "Paint").unwrap();
        assert_eq!(other, old, "a program that never used the file leaves it");
        let spelled = old.replace("file:///home/u/a.txt", "file:///home/u/a%2Etxt");
        assert_eq!(
            forgotten(&spelled, Path::new("/home/u/a.txt"), is_mail).unwrap(),
            doc(&mark("b.png", &both)),
            "another spelling of the file's href matches"
        );
    }

    #[test]
    fn removing_a_file_takes_each_of_its_bookmarks_out_whole() {
        let mark = |href: &str| {
            format!(
                "  <bookmark href=\"{href}\" added=\"2026-01-01T00:00:00Z\" modified=\"2026-01-01T00:00:00Z\">\n    <info>\n      <metadata owner=\"http://freedesktop.org\">\n          <bookmark:applications>\n            <bookmark:application name=\"Mail\" exec=\"&apos;mail %u&apos;\" modified=\"2026-01-01T00:00:00Z\" count=\"1\"/>\n          </bookmark:applications>\n      </metadata>\n    </info>\n  </bookmark>\n"
            )
        };
        let bare =
            "  <bookmark href=\"file:///home/u/a%20b.txt\" modified=\"2026-01-02T00:00:00Z\"/>\n";
        let doc = |marks: &str| format!("{XBEL_HEAD}\n{marks}</xbel>\n");
        let (ab, ab2, c) = (
            mark("file:///home/u/a%20b.txt"),
            mark("file:///home/u/a b.txt"),
            mark("file:///home/u/c.txt"),
        );
        let old = doc(&format!("{ab}{c}{bare}{ab2}"));
        assert_eq!(
            removed(&old, Path::new("/home/u/a b.txt")).unwrap(),
            doc(&c),
            "every spelling of the file goes, with no blank line left"
        );
        assert_eq!(
            removed(&old, Path::new("/home/u/d.txt")).unwrap(),
            old,
            "a file it holds no bookmark of leaves every byte"
        );
        let open = format!("{XBEL_HEAD}\n  <bookmark href=\"file:///home/u/c.txt\">\n");
        assert_eq!(removed(&open, Path::new("/home/u/c.txt")), None);
    }

    #[test]
    fn removing_rewrites_the_xbel_only_when_a_bookmark_goes() {
        let dir = tempfile::tempdir().unwrap();
        let file = |n: &str| {
            let p = dir.path().join(n);
            std::fs::write(&p, "").unwrap();
            p
        };
        let (a, b) = (file("a.txt"), file("b.txt"));
        let xbel = dir.path().join("recently-used.xbel");
        record_at(&xbel, &[(&a, None, None), (&b, None, None)]).unwrap();
        std::fs::set_permissions(&xbel, std::fs::Permissions::from_mode(0o640)).unwrap();
        remove_at(&xbel, &a).unwrap();
        assert_eq!(RecentFiles::at(Some(xbel.clone())).current(10), std::slice::from_ref(&b));
        let mode = std::fs::metadata(&xbel).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        use std::os::unix::fs::MetadataExt;
        let inode = || std::fs::metadata(&xbel).unwrap().ino();
        let before = inode();
        remove_at(&xbel, &a).unwrap();
        assert_eq!(inode(), before, "nothing to take leaves the file unwritten");
        std::fs::remove_file(&xbel).unwrap();
        remove_at(&xbel, &b).unwrap();
        assert!(!xbel.exists());
    }

    #[test]
    fn a_mount_that_does_not_answer_costs_its_own_files_and_one_blocked_read() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        static ANSWERS: AtomicBool = AtomicBool::new(false);
        fn is_file(p: &Path) -> bool {
            if p.starts_with("/net/away") {
                ASKED.fetch_add(1, SeqCst);
                reprisebus::testbus::until("the mount answers", || ANSWERS.load(SeqCst));
            }
            true
        }
        let dir = tempfile::tempdir().unwrap();
        let xbel = dir.path().join("recently-used.xbel");
        let marks: String = ["/net/away/a", "/home/u/1", "/net/away/b", "/home/u/2", "/home/u/3"]
            .iter()
            .enumerate()
            .map(|(i, p)| format!("<bookmark href=\"file://{p}\" modified=\"{}\"/>", 9 - i))
            .collect();
        std::fs::write(&xbel, format!("{XBEL_HEAD}{marks}</xbel>")).unwrap();
        let network = HashSet::from([PathBuf::from("/net/away")]);
        let mut files = RecentFiles::at(Some(xbel));
        let mut read =
            || files.answering(2, |_| true, is_file, Duration::from_millis(20), &network);
        let relist = listing::Relist::new(|| ());
        for _ in 0..2 {
            assert_eq!(read(), ["/home/u/1", "/home/u/2"].map(PathBuf::from));
        }
        assert_eq!(ASKED.load(SeqCst), 1);
        ANSWERS.store(true, SeqCst);
        reprisebus::testbus::until("Recent Items is due", || {
            relist.take().contains(Path::new(RECENT))
        });
        assert_eq!(read(), ["/net/away/a", "/home/u/1"].map(PathBuf::from));
    }

    #[test]
    fn xbel_bookmarks_come_newest_first_and_decoded() {
        let text = r#"<?xml version="1.0"?>
<!DOCTYPE xbel>
<xbel version="1.0">
  <title>&#x1;</title>
  <!-- <bookmark href="file:///home/u/gone.txt"/> -->
  <bookmark href='file:///home/u/old.txt' added="2026-01-01T00:00:00Z" modified="2026-01-01T00:00:00Z"/>
  <bookmark href="file:///home/u/a%20b.mp4" added="2026-03-01T00:00:00Z" modified="2026-03-05T10:00:00Z">
    <info/>
  </bookmark>
  <bookmark href="https://example.com/" modified="2026-04-01T00:00:00Z"/>
  <bookmark href="file:///home/u/mid.pdf" modified="2026-02-01T00:00:00Z"/>
</xbel>"#;
        let got: Vec<PathBuf> = parse_xbel(text).into_iter().map(|b| b.path).collect();
        assert_eq!(
            got,
            vec![
                PathBuf::from("/home/u/a b.mp4"),
                PathBuf::from("/home/u/mid.pdf"),
                PathBuf::from("/home/u/old.txt"),
            ]
        );
        assert!(parse_xbel("").is_empty());
        use std::os::unix::ffi::OsStrExt;
        assert_eq!(
            parse_xbel(r#"<bookmark href="file:///home/u/a%FFb.txt" modified="x"/>"#)[0].path,
            Path::new(std::ffi::OsStr::from_bytes(b"/home/u/a\xffb.txt")),
            "a name that is not UTF-8 keeps its bytes"
        );
    }
}
