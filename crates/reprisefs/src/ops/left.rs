//! What a folder copy left out, and what a move left at its source (one to another drive, or one
//! whose stop kept its old name), for the host to name once the item lands
//! ([`super::DropOp::left_out`]).

use crate::undo::FileId;
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;
use std::path::{Path, PathBuf};

/// Why an entry stayed out of a copy, or at the source of a move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// The host answered Skip about it.
    Skipped,
    /// A FIFO, socket or device, which a copy leaves where it is.
    Special,
    /// It changed after the copy read it, so the move kept the original.
    Changed,
    /// The move copied it but could not remove it, for this reason.
    Stuck(String),
    /// The put stopped before it, in a folder merge that keeps what it merged.
    Stopped,
    /// It failed for this reason, in a folder merge that keeps what it merged: the host answered
    /// Cancel, or a file a restore sent to the bin could not go back.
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
            Why::Stopped => tr!("left-out-stopped", path = path),
            Why::Failed(why) => tr!("left-out-failed", path = path, why = why.as_str()),
            Why::Unfinished(why) => {
                tr!("left-out-unfinished", path = path, why = why.as_str())
            }
            Why::LinkedBack => tr!("left-out-linked", path = path),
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

/// The entries a put left out, the first [`LeftOut::NAMED`] by name, and what a move left at
/// its source.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub named: Vec<Left>,
    /// How many more were left out past the named ones.
    pub more: usize,
    pub stayed: Stayed,
}

impl LeftOut {
    /// The most entries one keeps by name: a tree of thousands of sockets names a few.
    pub const NAMED: usize = 64;

    /// A move that left its whole source, for `why`.
    pub(crate) fn whole(why: Why) -> LeftOut {
        let mut left = LeftOut {
            stayed: Stayed::Whole,
            ..LeftOut::default()
        };
        left.add(PathBuf::new(), why);
        left
    }

    pub(crate) fn add(&mut self, path: PathBuf, why: Why) {
        match self.named.len() < Self::NAMED {
            true => self.named.push(Left { path, why }),
            false => self.more += 1,
        }
    }

    /// Takes in `other`'s entries, which lie in folder `under`, keeping this one's `stayed`.
    pub(crate) fn absorb(&mut self, under: &Path, other: LeftOut) {
        for l in other.named {
            self.add(joined(under, &l.path), l.why);
        }
        self.more += other.more;
    }

    pub fn is_empty(&self) -> bool {
        self.named.is_empty() && self.more == 0
    }

    /// The box naming what was left out of putting `name` ([`Why`] for each line).
    pub(crate) fn text(&self, name: &str, moving: bool) -> Message {
        if let [Left { path, why }] = &self.named[..]
            && path.as_os_str().is_empty()
            && self.stayed == Stayed::Whole
        {
            match why {
                Why::Changed => return tr!("left-out-kept-changed", name = name).into(),
                Why::Stuck(why) => {
                    return tr!("left-out-kept-stuck", name = name, why = why.as_str()).into();
                }
                Why::LinkedBack => return tr!("left-out-kept-linked", name = name).into(),
                Why::Skipped
                | Why::Special
                | Why::Stopped
                | Why::Failed(_)
                | Why::Unfinished(_) => {}
            }
        }
        let lines: Vec<String> = (self.named.iter())
            .map(|l| {
                let path = joined(Path::new(name), &l.path);
                l.why.line(&path.to_string_lossy())
            })
            .collect();
        Message::list(&lines, self.more).within(|items| match moving {
            true => tr!("left-out-move", name = name, items = items),
            false => tr!("left-out-copy", name = name, items = items),
        })
    }
}

/// The box at a job's end: the items it failed at and what the ones that landed left out, a line
/// each. It names the first [`LeftOut::NAMED`] of them and counts the rest.
#[derive(Debug, Default)]
pub struct Told {
    title: Option<String>,
    lines: Vec<String>,
    more: usize,
    /// The box of the one item told of so far, when that one landed ([`super::DropOp::left_out`]).
    alone: Option<Message>,
    last_failed: Option<String>,
}

impl Told {
    /// Takes in an item the job failed at, by its error box's `title` and `line`.
    pub fn failed(&mut self, title: String, line: String) {
        self.title.get_or_insert(title);
        self.alone = None;
        self.last_failed = Some(line.clone());
        self.push(line);
    }

    /// Takes in the unfinished copies a put could not remove ([`crate::jobs::PutEvent::Unfinished`]).
    pub fn unfinished(&mut self, paths: &[PathBuf]) {
        for path in paths {
            let path = path.to_string_lossy();
            let line = tr!("unfinished-copy", path = path.into_owned());
            self.failed(tr!("unfinished-copy-title"), line);
        }
    }

    /// Takes in what `op` left out of the item `name` that landed.
    pub fn left_out(&mut self, op: super::DropOp, name: &str, left: &LeftOut) {
        let (title, text) = op.left_out(name, left);
        self.alone = self.title.is_none().then_some(text);
        self.title.get_or_insert(title);
        for l in &left.named {
            let path = joined(Path::new(name), &l.path);
            self.push(l.why.line(&path.to_string_lossy()));
        }
        self.more += left.more;
    }

    fn push(&mut self, line: String) {
        match self.lines.len() < LeftOut::NAMED {
            true => self.lines.push(line),
            false => self.more += 1,
        }
    }

    /// The line of the last item the job failed at, for a balloon, which has no room for the box's.
    pub fn last_failed(&self) -> Option<&str> {
        self.last_failed.as_deref()
    }

    /// The box's title, the first it was given, and text; None with nothing to tell.
    pub fn into_box(self) -> Option<(String, Message)> {
        let text = (self.alone).unwrap_or_else(|| Message::list(&self.lines, self.more));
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
    use super::super::DropOp;
    use super::*;

    #[test]
    fn a_long_list_names_the_first_ones_and_counts_the_rest() {
        let mut left = LeftOut::default();
        for n in 0..LeftOut::NAMED + 3 {
            left.add(PathBuf::from(format!("pipe{n}")), Why::Special);
        }
        assert_eq!((left.named.len(), left.more), (LeftOut::NAMED, 3));
        let text = left.text("proj", false);
        assert!(
            text.starts_with("These items of proj were not copied:"),
            "{text}"
        );
        assert!(
            text.contains("proj/pipe0 (only files and folders can be copied)"),
            "{text}"
        );
        assert!(text.ends_with("and 3 more items"), "{text}");
    }

    #[test]
    fn the_last_failure_is_told_alone_also_past_the_lines_the_box_names() {
        let mut told = Told::default();
        assert_eq!(told.last_failed(), None);
        for n in 0..LeftOut::NAMED + 3 {
            told.failed("Error".into(), format!("Cannot copy #{n}"));
        }
        let last = format!("Cannot copy #{}", LeftOut::NAMED + 2);
        assert_eq!(told.last_failed(), Some(&*last));
    }

    #[test]
    fn a_box_gives_each_failed_item_a_line_and_counts_the_rest() {
        let mut told = Told::default();
        for n in 0..LeftOut::NAMED + 2 {
            told.failed("Error".into(), format!("item {n}"));
        }
        let mut left = LeftOut::default();
        left.add("a".into(), Why::Skipped);
        told.left_out(DropOp::Copy, "proj", &left);
        let (title, text) = told.into_box().unwrap();
        assert_eq!(title, "Error");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), LeftOut::NAMED + 1);
        assert_eq!((lines[0], lines[63]), ("item 0", "item 63"));
        assert_eq!(lines[64], "and 3 more items");
        assert!(Told::default().into_box().is_none());
    }

    #[test]
    fn a_folder_that_landed_has_its_own_box_alone_and_lines_among_others() {
        let mut left = LeftOut::default();
        for n in 0..LeftOut::NAMED + 1 {
            left.add(format!("f{n}").into(), Why::Failed("no".into()));
        }
        let mut told = Told::default();
        told.left_out(DropOp::Copy, "proj", &left);
        assert_eq!(told.into_box(), Some(DropOp::Copy.left_out("proj", &left)));

        let mut told = Told::default();
        told.failed("Error".into(), "first".into());
        told.left_out(DropOp::Copy, "proj", &left);
        told.failed("Error".into(), "last".into());
        let (_, text) = told.into_box().unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), LeftOut::NAMED + 1);
        assert_eq!(lines[..2], ["first", "proj/f0: no"]);
        assert_eq!(lines[63..], ["proj/f62: no", "and 3 more items"]);
    }

    #[test]
    fn a_whole_item_kept_is_told_in_one_sentence() {
        let text = LeftOut::whole(Why::Changed).text("report.odt", true);
        assert!(
            text.starts_with("report.odt changed while it was moved"),
            "{text}"
        );
    }

    #[test]
    fn a_folder_part_of_which_was_removed_is_not_said_to_stay_where_it_was() {
        let mut left = LeftOut::whole(Why::Stuck("gone".into()));
        left.stayed = Stayed::Part((0, 0));
        let text = left.text("proj", true);
        assert!(
            text.starts_with("These items of proj stay where they were:"),
            "{text}"
        );
        assert!(
            !text.contains("proj was copied but stays where it was"),
            "{text}"
        );
    }

    #[test]
    fn entries_absorbed_from_a_folder_are_named_under_it_and_its_count_carries() {
        let mut inner = LeftOut::default();
        inner.add(PathBuf::from("a"), Why::Skipped);
        inner.more = 2;
        let mut left = LeftOut::default();
        inner.add(PathBuf::new(), Why::Special);
        left.absorb(Path::new("sub"), inner);
        assert_eq!(left.named[0].path, Path::new("sub/a"));
        assert_eq!(
            left.named[1].path,
            Path::new("sub"),
            "the folder itself, no slash after"
        );
        assert_eq!(left.more, 2);
    }
}
