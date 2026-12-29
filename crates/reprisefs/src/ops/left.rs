//! What a folder copy left out, and what a move left at its source (one to another drive, or one
//! whose stop kept its old name), for the host to name once the item lands
//! ([`super::DropOp::left_out`]).

use super::DropOp;
use crate::undo::FileId;
use reprisekit::controls::msgbox::{self, Message};
use reprisekit::tr;
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Why an entry stayed out of a copy, or at the source of a move.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Why {
    /// The host answered Skip about it.
    Skipped,
    /// A FIFO, socket or device, which a copy leaves where it is.
    Special,
    /// It changed after the copy read it, so the move kept the original.
    Changed,
    /// The move copied it but could not remove it, for this reason.
    Stuck(String),
    /// The move copied it and kept the original, as this drive was unplugged ([`super::unplugged`]).
    Unplugged { drive: String, ntfs: bool },
    /// The put stopped before it, in a folder merge that keeps what it merged.
    Stopped,
    /// Extract Here, or a merge whose prompt did not ask about it, found its name taken.
    Taken,
    /// A merge did not put it over the file there, which changed after its Yes at the replace prompt.
    Kept,
    /// It failed for this reason: an entry of a folder merge that keeps what it merged, a file a
    /// restore sent to the bin and could not put back, or the flush of a move's copy.
    Failed(String),
    /// Skipped, and its unfinished copy could not be removed for this reason.
    Unfinished(String),
    /// The move landed as the job stopped, and putting it back kept the source's name as a second
    /// link to the moved file.
    LinkedBack,
}

impl Why {
    /// The box's line naming `path`, left out for this reason.
    pub(crate) fn line(&self, path: &str) -> String {
        match self {
            Why::Skipped => tr!("left-out-skipped", path = path),
            Why::Special => tr!("left-out-special", path = path),
            Why::Changed => tr!("left-out-changed", path = path),
            Why::Stuck(why) => tr!("left-out-stuck", path = path, why = why.as_str()),
            Why::Unplugged { drive, .. } => {
                tr!("left-out-unplugged", path = path, drive = drive.as_str())
            }
            Why::Stopped => tr!("left-out-stopped", path = path),
            Why::Taken => tr!("left-out-taken", path = path),
            Why::Kept => tr!("left-out-kept", path = path),
            Why::Failed(why) => tr!("left-out-failed", path = path, why = why.as_str()),
            Why::Unfinished(why) => {
                tr!("left-out-unfinished", path = path, why = why.as_str())
            }
            Why::LinkedBack => tr!("left-out-linked", path = path),
        }
    }

    /// The line over the names of the `count` entries left out for this reason.
    fn heading(&self, count: usize) -> String {
        match self {
            Why::Skipped => tr!("left-out-skipped-many", count = count),
            Why::Special => tr!("left-out-special-many", count = count),
            Why::Changed => tr!("left-out-changed-many", count = count),
            Why::Stuck(why) => tr!("left-out-stuck-many", count = count, why = why.as_str()),
            Why::Unplugged { drive, ntfs } => {
                let (drive, fs) = (drive.as_str(), kind(*ntfs));
                tr!("left-out-kept-original-many", count = count, drive = drive, fs = fs)
            }
            Why::Stopped => tr!("left-out-stopped-many", count = count),
            Why::Taken => tr!("left-out-taken-many", count = count),
            Why::Kept => tr!("left-out-kept-many", count = count),
            Why::Failed(why) => tr!("left-out-failed-many", count = count, why = why.as_str()),
            Why::Unfinished(why) => {
                tr!("left-out-unfinished-many", count = count, why = why.as_str())
            }
            Why::LinkedBack => tr!("left-out-linked-many", count = count),
        }
    }
}

/// One entry left out, by its path under the item put (empty for the item itself).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    pub path: PathBuf,
    pub why: Why,
}

/// What a move left at its source.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Stayed {
    /// Nothing: the source is gone.
    #[default]
    Nothing,
    /// The source folder, with this [`FileId`], holding what the move left in it.
    Part(FileId),
    /// The whole source: the move only made a copy, or kept the source's name as a second link.
    Whole,
}

/// The entries a put left out, the first [`LeftOut::KEPT`] by name, and what a move left at
/// its source.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub named: Vec<Left>,
    /// How many more were left out past the named ones, by reason.
    pub more: BTreeMap<Why, usize>,
    pub stayed: Stayed,
}

impl LeftOut {
    /// The most entries a box names.
    pub const NAMED: usize = 64;
    /// The most entries one keeps by name, for the copy of its box's text. An unfinished copy past
    /// them is named too: nothing else says where it is.
    pub const KEPT: usize = 10_000;

    /// A move that left its whole source, for `why`.
    pub(crate) fn whole(why: Why) -> LeftOut {
        let mut left = LeftOut { stayed: Stayed::Whole, ..LeftOut::default() };
        left.add(PathBuf::new(), why);
        left
    }

    /// The items `paths` that stay out as an earlier one of their batch has their name.
    pub fn taken(paths: impl IntoIterator<Item = PathBuf>) -> LeftOut {
        let mut left = LeftOut::default();
        for path in paths {
            left.add(path, Why::Taken);
        }
        left
    }

    pub(crate) fn add(&mut self, path: PathBuf, why: Why) {
        match self.named.len() < Self::KEPT || matches!(why, Why::Unfinished(_)) {
            true => self.named.push(Left { path, why }),
            false => *self.more.entry(why).or_default() += 1,
        }
    }

    /// Takes in `other`'s entries, which lie in folder `under`, keeping this one's `stayed`.
    pub(crate) fn absorb(&mut self, under: &Path, other: LeftOut) {
        for l in other.named {
            self.add(joined(under, &l.path), l.why);
        }
        for (why, more) in other.more {
            *self.more.entry(why).or_default() += more;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.named.is_empty() && self.more.is_empty()
    }

    /// Whether a move ended as a copy: the whole source stays, not as a second link.
    pub fn copied_only(&self) -> bool {
        self.stayed == Stayed::Whole && self.named.iter().all(|l| l.why != Why::LinkedBack)
    }

    /// The box naming what was left out of putting `name` ([`Why`] for each line).
    pub(crate) fn text(&self, name: &str, moving: bool) -> Message {
        let shown = on_a_line(name);
        if let [Left { path, why }] = &self.named[..]
            && path.as_os_str().is_empty()
            && self.stayed == Stayed::Whole
        {
            match why {
                Why::Changed => return tr!("left-out-kept-changed", name = shown.as_str()).into(),
                Why::Stuck(why) => {
                    return tr!("left-out-kept-stuck", name = shown.as_str(), why = why.as_str())
                        .into();
                }
                Why::Unplugged { drive, ntfs } => {
                    let (name, drive, fs) = (shown.as_str(), drive.as_str(), kind(*ntfs));
                    return tr!("left-out-kept-original", name = name, drive = drive, fs = fs)
                        .into();
                }
                Why::LinkedBack => {
                    return tr!("left-out-kept-linked", name = shown.as_str()).into();
                }
                Why::Stopped => return tr!("left-out-kept-stopped", name = shown.as_str()).into(),
                Why::Skipped
                | Why::Special
                | Why::Taken
                | Why::Kept
                | Why::Failed(_)
                | Why::Unfinished(_) => {}
            }
        }
        self.listed(name, |name, count, items| match moving {
            true => tr!("left-out-move", name = name, count = count, items = items),
            false => tr!("left-out-copy", name = name, count = count, items = items),
        })
    }

    /// The entries by reason, in the text `about` puts around them and their count for the item
    /// `name`.
    pub(crate) fn listed(
        &self,
        name: &str,
        about: impl Fn(&str, usize, &str) -> String,
    ) -> Message {
        let shown = on_a_line(name);
        let count = self.named.len() + self.more.values().sum::<usize>();
        let mut items = ByReason::default();
        items.left(name, self, |why| Reason::Left(Why::Failed(why)));
        let items = items.message();
        let whole = about(&shown, count, &items.whole);
        (items.within(|items| about(&shown, count, items))).whole(whole)
    }
}

/// What the items a box names under one line have in common. Each `why` is the reason their error
/// boxes give.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Reason {
    Put(DropOp, String),
    Delete(String),
    Restore(String),
    Extract(String),
    /// Pictures a Rotate left as they were, in a box that names them under several reasons.
    Rotate(String),
    /// The same for the only reason there is.
    RotateAll(String),
    /// Items a change of everything inside a folder left with the rights they had.
    Allow(String),
    /// What a job left unfinished and could not remove.
    Unfinished {
        hidden: bool,
        ntfs: bool,
    },
    /// Items that were on a drive without a journal for a while before it was unplugged.
    Unsure {
        ntfs: bool,
    },
    /// Copies the drive or server refused their dates, which are not named.
    Undated,
    /// Items answered Yes that changed since, with the ones coming in put beside them.
    Beside,
    /// Files that were to be replaced and lost their names to others.
    OldBeside,
    /// Photos and films a sort left where they were, as names of theirs are taken.
    PhotoStays,
    Left(Why),
}

impl Reason {
    fn heading(&self, count: usize) -> String {
        match self {
            Reason::Put(op, why) => {
                let why = why.as_str();
                match op {
                    DropOp::Move => tr!("move-failed-many", count = count, why = why),
                    DropOp::Copy => tr!("copy-failed-many", count = count, why = why),
                    DropOp::Shortcut => tr!("shortcut-failed-many", count = count, why = why),
                }
            }
            Reason::Delete(why) => tr!("delete-failed-many", count = count, why = why.as_str()),
            Reason::Restore(why) => tr!("restore-failed-many", count = count, why = why.as_str()),
            Reason::Extract(why) => tr!("extract-failed-many", count = count, why = why.as_str()),
            Reason::Rotate(why) => tr!("not-turned-many", count = count, why = why.as_str()),
            Reason::RotateAll(why) => tr!("not-turned-all", count = count, why = why.as_str()),
            Reason::Allow(why) => tr!("left-out-failed-many", count = count, why = why.as_str()),
            Reason::Unfinished { hidden, ntfs } => {
                let hidden = if *hidden { "yes" } else { "no" };
                tr!("half-copy-many", count = count, hidden = hidden, fs = kind(*ntfs))
            }
            Reason::Unsure { ntfs } => tr!("pulled-copy-many", count = count, fs = kind(*ntfs)),
            Reason::Undated => tr!("undated"),
            Reason::Beside => tr!("not-replaced-many", count = count),
            Reason::OldBeside => tr!("old-beside-many", count = count),
            Reason::PhotoStays => tr!("photo-stays-many", count = count),
            Reason::Left(why) => why.heading(count),
        }
    }
}

/// Items by the reason they share, for a box to say each reason once, with their count and names.
#[derive(Debug, Default)]
pub(crate) struct ByReason {
    shared: Vec<Shared>,
    /// Where in `shared` each reason is.
    at: HashMap<Reason, usize>,
}

#[derive(Debug)]
struct Shared {
    reason: Reason,
    /// The first item's own line, for a reason no other shares.
    line: String,
    names: Vec<String>,
    /// How many more have it, not named.
    more: usize,
}

impl Shared {
    fn count(&self) -> usize {
        self.names.len() + self.more
    }
}

/// The most bytes of names a box's copy holds, so that with its other lines it stays under what
/// a paste takes ([`crate::pipe::MAX_PASTE_BYTES`]).
const COPIED: usize = crate::pipe::MAX_PASTE_BYTES / 2;

/// `text`, a line of a box, with the control characters of the names in it written out: a name's
/// line break would read as another name, and its bidi control could turn round what follows.
pub fn on_a_line(text: &str) -> String {
    let breaks = |c: char| {
        c.is_control()
            || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    match text.contains(breaks) {
        true => reprisekit::text::shown_exact(text),
        false => text.to_string(),
    }
}

impl ByReason {
    fn shared(&mut self, reason: Reason, line: impl FnOnce() -> String) -> &mut Shared {
        let at = *self.at.entry(reason).or_insert_with_key(|reason| {
            self.shared.push(Shared {
                reason: reason.clone(),
                line: line(),
                names: Vec::new(),
                more: 0,
            });
            self.shared.len() - 1
        });
        &mut self.shared[at]
    }

    /// Takes in the item `name`, which `line` tells of when it is alone with its reason.
    pub(crate) fn add(&mut self, reason: Reason, name: String, line: impl FnOnce() -> String) {
        self.shared(reason, line).names.push(name);
    }

    /// Takes in what `left` left out, each entry by its path from `name` down. `failed` is the
    /// reason of an entry that failed.
    fn left(&mut self, name: &str, left: &LeftOut, failed: impl Fn(String) -> Reason) {
        let reason = |why: &Why| match why {
            Why::Failed(why) => failed(why.clone()),
            why => Reason::Left(why.clone()),
        };
        for l in &left.named {
            let path = joined(Path::new(name), &l.path);
            let path = path.to_string_lossy().into_owned();
            self.add(reason(&l.why), path.clone(), || l.why.line(&path));
        }
        for (why, more) in &left.more {
            let reason = reason(why);
            let line = reason.heading(*more);
            self.shared(reason, || line).more += more;
        }
    }

    /// The reasons with the most items first, each over its items' names, then the lines of the
    /// items alone with theirs. The box names [`LeftOut::NAMED`] items, its copy all there is
    /// room for.
    pub(crate) fn message(mut self) -> Message {
        self.shared.sort_by_key(|s| std::cmp::Reverse(s.count()));
        let mut most: usize = self.shared.iter().map(|s| s.names.len().max(1)).sum();
        // Room for one of each reason and its share of the rest.
        most = most.max(2 * self.shared.len());
        let whole = loop {
            let whole = self.naming(most);
            match whole.len() > COPIED && most > 1 {
                true => {
                    most = (most - 1)
                        .min((COPIED as u64 * most as u64 / whole.len() as u64) as usize)
                        .max(1)
                }
                false => break whole.text,
            }
        };
        self.naming(LeftOut::NAMED).whole(whole)
    }

    /// The message naming at most `most` items, at least one for each reason it has room for.
    fn naming(&self, most: usize) -> Message {
        let many = self.shared.partition_point(|s| s.count() > 1);
        let (many, lone) = self.shared.split_at(many);
        let (many, past) = many.split_at(many.len().min(most.div_ceil(2)));
        let (lone, unsaid) = lone.split_at(lone.len().min(most - many.len()));
        let more = past.iter().chain(unsaid).map(Shared::count).sum();
        // The shortest first, so that what it leaves of its share goes to the longer ones.
        let mut room = most - lone.len();
        let mut reasons: Vec<msgbox::Reason> = (many.iter().enumerate().rev())
            .map(|(before, s)| {
                let shown = s.names.len().min(room / (before + 1));
                room -= shown;
                msgbox::Reason {
                    line: on_a_line(&s.reason.heading(s.count())),
                    names: s.names[..shown].iter().map(|n| on_a_line(n)).collect(),
                    more: s.count() - shown,
                }
            })
            .collect();
        reasons.reverse();
        // Names alone say they were skipped, in a box that tells of nothing else.
        if let ([s], [reason]) = (&self.shared[..], &reasons[..])
            && s.reason == Reason::Left(Why::Skipped)
        {
            return Message::list(&reason.names, reason.more);
        }
        reasons.extend(lone.iter().map(|s| {
            let line = match (&s.reason, &s.names[..]) {
                // Beside other reasons its path alone would read as one of their names.
                (Reason::Left(Why::Skipped), [path]) if self.shared.len() > 1 => {
                    tr!("left-out-skipped-among", path = path.as_str())
                }
                _ => s.line.clone(),
            };
            msgbox::Reason { line: on_a_line(&line), ..Default::default() }
        }));
        Message::reasons(&reasons, more)
    }
}

/// The `$fs` of the texts that say what to do with a drive that was unplugged.
fn kind(ntfs: bool) -> &'static str {
    if ntfs { "ntfs" } else { "other" }
}

/// The text naming what a job left unfinished at `path`, `ntfs` on an NTFS drive.
pub(crate) fn unfinished_text(path: &Path, ntfs: bool) -> String {
    let hidden = if crate::hidden::is_hidden(path) { "yes" } else { "no" };
    let path = crate::netshare::shown_path(path);
    on_a_line(&tr!("half-copy", path = path.as_str(), hidden = hidden, fs = kind(ntfs)))
}

/// The box at a job's end: the items it failed at and what the ones that landed left out, by
/// reason ([`ByReason`]).
#[derive(Debug, Default)]
pub struct Told {
    title: Option<String>,
    items: ByReason,
    /// The box of the one item told of so far, when that one landed ([`Told::left_out`]).
    alone: Option<Message>,
    last_failed: Option<(String, String)>,
    asked: Option<Failed>,
}

/// An item as [`Told::failed`] takes it: its error box, its name and its reason.
type Failed = ((String, String), String, Reason);

impl Told {
    /// Keeps `item`, which the job's question is about, for its [`Told::skipped_all`]; None for a
    /// question about an entry in a folder, which the folder's [`LeftOut`] names.
    pub fn asks(&mut self, item: Option<Failed>) {
        self.asked = item;
    }

    /// Takes in the item asked about last ([`Told::asks`]), as its answer is Skip All.
    pub fn skipped_all(&mut self) {
        if let Some((failure, name, reason)) = self.asked.take() {
            self.failed(failure, &name, reason);
        }
    }

    /// Takes in the item `name` the job failed at for `reason`, by its error box's `title` and
    /// `line`.
    pub fn failed(&mut self, (title, line): (String, String), name: &str, reason: Reason) {
        self.title.get_or_insert_with(|| title.clone());
        self.alone = None;
        self.last_failed = Some((title, line.clone()));
        self.items.add(reason, name.to_string(), || line);
    }

    /// Takes in what a job left unfinished ([`crate::jobs::PutEvent::Unfinished`],
    /// [`crate::extract::ArchiveEvent::Unfinished`]).
    pub fn unfinished(&mut self, paths: &[PathBuf], ntfs: bool) {
        for path in paths {
            let hidden = crate::hidden::is_hidden(path);
            let failure = (tr!("unfinished-copy-title"), unfinished_text(path, ntfs));
            let path = crate::netshare::shown_path(path);
            self.failed(failure, &path, Reason::Unfinished { hidden, ntfs });
        }
    }

    /// Takes in what was written to a drive before it was unplugged
    /// ([`crate::jobs::PutEvent::Unsure`], [`crate::extract::ArchiveEvent::Unsure`]).
    pub fn unsure(&mut self, paths: &[PathBuf], ntfs: bool) {
        for path in paths {
            let path = crate::netshare::shown_path(path);
            let line = tr!("pulled-copy", path = path.as_str(), fs = kind(ntfs));
            self.failed((tr!("unsure-title"), line), &path, Reason::Unsure { ntfs });
        }
    }

    /// Takes in that copies have today's date ([`crate::jobs::PutEvent::Undated`]).
    pub fn undated(&mut self) {
        let failure = (tr!("undated-title"), tr!("undated"));
        self.failed(failure, "", Reason::Undated);
    }

    /// Takes in what the item `name` that landed left out, by the title and text of its own box.
    /// `failed` is the reason [`Told::failed`] takes for an item that fails as an entry of it did.
    pub fn left_out(
        &mut self,
        (title, text): (String, Message),
        name: &str,
        left: &LeftOut,
        failed: impl Fn(String) -> Reason,
    ) {
        self.alone = self.title.is_none().then_some(text);
        self.title.get_or_insert(title);
        self.items.left(name, left, failed);
    }

    /// The title and line of the last item the job failed at, for a balloon, which has no room for
    /// the box's.
    pub fn last_failed(&self) -> Option<&(String, String)> {
        self.last_failed.as_ref()
    }

    /// Takes in the item at `path` that was not replaced after its Yes at the replace prompt, as it
    /// changed, the one coming in being beside it as `name` ([`crate::jobs::PutEvent::Beside`]).
    pub fn beside(&mut self, path: &Path, name: &OsStr) {
        let path = crate::netshare::shown_path(path);
        let name = name.to_string_lossy();
        let line = tr!("not-replaced", path = path.as_str(), name = name.as_ref());
        self.failed((tr!("not-replaced-title"), line), &path, Reason::Beside);
    }

    /// Takes in the item that was to be replaced at `path` and is beside its own name as `name`
    /// ([`crate::jobs::PutEvent::OldBeside`]).
    pub fn old_beside(&mut self, path: &Path, name: &OsStr) {
        let path = crate::netshare::shown_path(path);
        let name = name.to_string_lossy();
        let line = tr!("old-beside", path = path.as_str(), name = name.as_ref());
        self.failed((tr!("old-beside-title"), line), &path, Reason::OldBeside);
    }

    /// Takes in the photo or film at `path`, which a sort leaves where it is with the files that go
    /// along, as `folder` has a file of one of their names.
    pub fn photo_stays(&mut self, path: &Path, folder: &str) {
        let path = crate::netshare::shown_path(path);
        let line = tr!("photo-stays", path = path.as_str(), folder = folder);
        self.failed((tr!("left-out-move-title"), line), &path, Reason::PhotoStays);
    }

    /// The box's title, the first it was given, and text; None with nothing to tell.
    pub fn into_box(self) -> Option<(String, Message)> {
        let text = (self.alone).unwrap_or_else(|| self.items.message());
        Some((self.title?, text))
    }
}

/// `path` under `dir`; `dir` itself for an empty `path`, which `Path::join` would end with a slash.
fn joined(dir: &Path, path: &Path) -> PathBuf {
    match path.as_os_str().is_empty() {
        true => dir.to_path_buf(),
        false => dir.join(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_names_the_first_ones_and_counts_the_rest() {
        let mut left = LeftOut::default();
        for n in 0..LeftOut::KEPT + 3 {
            left.add(PathBuf::from(format!("pipe{n}")), Why::Special);
        }
        assert_eq!(left.named.len(), LeftOut::KEPT);
        assert_eq!(left.more, BTreeMap::from([(Why::Special, 3)]));
        let text = left.text("proj", false);
        assert!(text.starts_with("These items of proj were not copied:"), "{text}");
        assert!(
            text.contains("10,003 items (they are not files or folders)\nproj/pipe0\nproj/pipe1\n"),
            "{text}"
        );
        assert!(text.ends_with("\nproj/pipe63\nand 9,939 more items"), "{text}");
        assert!(text.whole.ends_with("\nproj/pipe9999\nand 3 more items"));
    }

    #[test]
    fn an_entry_past_the_kept_names_counts_for_its_reason_and_an_unfinished_copy_keeps_its_name() {
        let mut left = LeftOut::default();
        for n in 0..LeftOut::KEPT {
            left.add(format!("f{n}").into(), Why::Skipped);
        }
        for n in 0..3 {
            left.add(format!("pipe{n}").into(), Why::Special);
        }
        left.add("sub/big.bin".into(), Why::Unfinished("gone".into()));
        let text = left.text("proj", false);
        for whole in [&text.text, &text.whole] {
            assert!(whole.contains("\n\n3 items (they are not files or folders)\n\n"), "{whole}");
            assert!(
                whole.ends_with("\nproj/sub/big.bin (an unfinished copy is left there: gone)"),
                "{whole}"
            );
        }
    }

    #[test]
    fn a_names_control_characters_are_written_out_in_the_box_and_its_copy() {
        let (_, text) =
            told([("a\nb", "no"), ("c\u{202e}gpj", "no"), ("d\u{1b}", "gone")]).into_box().unwrap();
        assert_eq!(
            text,
            "Cannot copy 2 items: no\na\\u{a}b\nc\\u{202e}gpj\n\nCannot copy 'd\\u{1b}': gone."
        );
        assert_eq!(text.whole, text.text);
        let mut left = LeftOut::default();
        left.add("x\ny".into(), Why::Special);
        let text = left.text("a\nb", false);
        assert_eq!(
            text,
            "This item of a\\u{a}b was not copied:\n\n\
             a\\u{a}b/x\\u{a}y (it is not a file or a folder)"
        );
        assert_eq!(text.whole, text.text);
    }

    #[test]
    fn a_copy_stays_under_what_a_paste_takes_and_counts_the_names_it_leaves_out() {
        let names: Vec<String> = (0..40_000).map(|n| format!("{n:0250}")).collect();
        let (_, text) = told(names.iter().map(|n| (&**n, "no"))).into_box().unwrap();
        assert!(text.whole.len() <= COPIED, "{}", text.whole.len());
        let (named, more) = text.whole.rsplit_once('\n').unwrap();
        let named = named.lines().count() - 1;
        assert!(named > 10_000, "{named}");
        let more: String = more.chars().filter(char::is_ascii_digit).collect();
        assert_eq!(named + more.parse::<usize>().unwrap(), names.len());
    }

    #[test]
    fn the_last_failure_is_told_alone_also_past_the_lines_the_box_names() {
        let mut told = Told::default();
        assert_eq!(told.last_failed(), None);
        for n in 0..LeftOut::NAMED + 3 {
            let failure = ("Error".into(), format!("Cannot copy #{n}"));
            told.failed(failure, &n.to_string(), copy("no"));
        }
        let last = ("Error".into(), format!("Cannot copy #{}", LeftOut::NAMED + 2));
        assert_eq!(told.last_failed(), Some(&last));
    }

    fn copy_failed(why: String) -> Reason {
        Reason::Put(DropOp::Copy, why)
    }

    fn copy(why: &str) -> Reason {
        Reason::Put(DropOp::Copy, why.into())
    }

    fn failed(why: &str) -> super::super::PutError {
        std::io::Error::other(why).into()
    }

    /// A job that failed at each of `items`, a name and why.
    fn told<'a>(items: impl IntoIterator<Item = (&'a str, &'a str)>) -> Told {
        let mut told = Told::default();
        for (name, why) in items {
            told.failed(DropOp::Copy.failure(name, &failed(why)), name, copy(why));
        }
        told
    }

    #[test]
    fn a_box_says_each_reason_once_the_one_with_the_most_items_first() {
        let mut told = told([
            ("a", "The disk is full."),
            ("b", "Access is denied."),
            ("c", "It is gone."),
            ("d", "Access is denied."),
            ("e", "It is gone."),
            ("f", "Access is denied."),
        ]);
        let mut left = LeftOut::default();
        left.add("pipe".into(), Why::Special);
        told.left_out(DropOp::Copy.left_out("proj", &left), "proj", &left, copy_failed);
        let (title, text) = told.into_box().unwrap();
        assert_eq!(title, "Error Copying File or Folder");
        assert_eq!(
            text,
            "Cannot copy 3 items: Access is denied.\nb\nd\nf\n\n\
             Cannot copy 2 items: It is gone.\nc\ne\n\n\
             Cannot copy 'a': The disk is full.\n\
             proj/pipe (it is not a file or a folder)"
        );
        assert_eq!(text.whole, text.text);
        assert!(Told::default().into_box().is_none());
    }

    #[test]
    fn a_box_of_one_failed_item_tells_it_in_its_own_line() {
        let (_, text) = told([("a", "Access is denied.")]).into_box().unwrap();
        assert_eq!(text, "Cannot copy 'a': Access is denied.");
    }

    #[test]
    fn a_long_box_names_items_of_every_reason_and_its_copy_names_all() {
        let names: Vec<String> = (0..300).map(|n| format!("f{n}")).collect();
        let why = |n| match n {
            0..200 => "Access is denied.",
            200..290 => "It is gone.",
            290..295 => "It is in use.",
            _ => "The disk is full.",
        };
        let items = names.iter().enumerate().map(|(n, name)| (&**name, why(n)));
        let (_, text) = told(items.take(296)).into_box().unwrap();
        assert_eq!(text.lines().filter(|l| l.starts_with('f')).count(), LeftOut::NAMED - 1);
        for part in [
            "Cannot copy 200 items: Access is denied.\nf0\n",
            "\nf28\nand 171 more items\n\nCannot copy 90 items: It is gone.\nf200\n",
            "\nf228\nand 61 more items\n\nCannot copy 5 items: It is in use.\nf290\n",
            "\nf294\n\nCannot copy 'f295': The disk is full.",
        ] {
            assert!(text.contains(part), "{part:?} in {text}");
        }
        let copied = text.whole.lines().filter(|l| l.starts_with('f')).count();
        assert_eq!(copied, 295);
        assert!(!text.whole.contains("more item"), "{}", text.whole);
    }

    #[test]
    fn a_box_with_more_reasons_than_it_names_items_counts_the_items_of_the_rest() {
        let whys: Vec<String> = (0..80).map(|n| format!("why {n}")).collect();
        let twice = whys.iter().chain(&whys).map(|why| ("a", &**why));
        let (_, text) = told(twice).into_box().unwrap();
        assert!(
            text.ends_with("\n\nCannot copy 2 items: why 31\na\na\n\nand 96 more items"),
            "{text}"
        );
    }

    #[test]
    fn a_folder_that_landed_has_its_own_box_alone_and_shares_reasons_among_others() {
        let mut left = LeftOut::default();
        left.add("a".into(), Why::Failed("no".into()));
        left.add("b".into(), Why::Failed("no".into()));
        let mut one = Told::default();
        one.left_out(DropOp::Copy.left_out("proj", &left), "proj", &left, copy_failed);
        assert_eq!(one.into_box(), Some(DropOp::Copy.left_out("proj", &left)));

        let mut told = told([("first", "gone"), ("last", "no")]);
        told.left_out(DropOp::Copy.left_out("proj", &left), "proj", &left, copy_failed);
        told.left_out(DropOp::Copy.left_out("docs", &left), "docs", &left, copy_failed);
        let (_, text) = told.into_box().unwrap();
        assert_eq!(
            text,
            "Cannot copy 5 items: no\nlast\nproj/a\nproj/b\ndocs/a\ndocs/b\n\nCannot copy 'first': gone."
        );
    }

    #[test]
    fn skipped_items_alone_are_named_with_no_line_over_them() {
        let mut left = LeftOut::default();
        left.add("a".into(), Why::Skipped);
        left.add("b".into(), Why::Skipped);
        assert_eq!(
            left.text("proj", false),
            "These items of proj were not copied:\n\nproj/a\nproj/b"
        );
        left.add("c".into(), Why::Special);
        assert_eq!(
            left.text("proj", false),
            "These items of proj were not copied:\n\n2 items were skipped\nproj/a\nproj/b\n\n\
             proj/c (it is not a file or a folder)"
        );
        left.named.remove(0);
        assert_eq!(
            left.text("proj", false),
            "These items of proj were not copied:\n\nproj/b (skipped)\n\
             proj/c (it is not a file or a folder)"
        );
    }

    #[test]
    fn the_item_skip_all_was_picked_at_counts_and_one_skipped_alone_does_not() {
        let mut told = Told::default();
        let item = |name: &str| {
            let failure = DropOp::Copy.failure(name, &failed("full"));
            (failure, name.to_string(), copy("full"))
        };
        told.asks(Some(item("skipped")));
        told.asks(Some(item("a")));
        told.skipped_all();
        let (failure, name, reason) = item("b");
        told.failed(failure, &name, reason);
        told.asks(Some(item("later")));
        told.asks(None);
        told.skipped_all();
        assert_eq!(told.last_failed(), Some(&item("b").0));
        let (_, text) = told.into_box().unwrap();
        assert_eq!(text, "Cannot copy 2 items: full\na\nb");
    }

    #[test]
    fn a_whole_item_kept_is_told_in_one_sentence_and_the_late_box_agrees() {
        for (why, starts, late) in [
            (Why::Changed, "report.odt changed while it was moved", "copied after all."),
            (Why::Stopped, "The move was stopped after report.odt was copied", "copied after all."),
            (Why::LinkedBack, "report.odt was moved, but it also stays", "moved after all."),
        ] {
            let left = LeftOut::whole(why);
            let text = left.text("report.odt", true);
            assert!(text.starts_with(starts), "{text}");
            let (_, text) = DropOp::Move.landed_late("report.odt", &left);
            assert!(text.ends_with(late), "{text}");
        }
    }

    #[test]
    fn a_folder_part_of_which_was_removed_is_not_said_to_stay_where_it_was() {
        let mut left = LeftOut::whole(Why::Stuck("gone".into()));
        left.stayed = Stayed::Part((0, 0));
        let text = left.text("proj", true);
        assert!(text.starts_with("This item of proj stays where it was:"), "{text}");
        assert!(!text.contains("proj was copied but stays where it was"), "{text}");
    }

    #[test]
    fn entries_absorbed_from_a_folder_are_named_under_it_and_its_count_carries() {
        let mut inner = LeftOut::default();
        inner.add(PathBuf::from("a"), Why::Skipped);
        inner.more.insert(Why::Special, 2);
        let mut left = LeftOut::default();
        inner.add(PathBuf::new(), Why::Special);
        left.absorb(Path::new("sub"), inner);
        assert_eq!(left.named[0].path, Path::new("sub/a"));
        assert_eq!(left.named[1].path, Path::new("sub"), "the folder itself, no slash after");
        assert_eq!(left.more, BTreeMap::from([(Why::Special, 2)]));
    }
}
