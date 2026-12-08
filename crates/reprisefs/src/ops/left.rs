//! What a folder copy left out, and what a move left at its source (one to another drive, or one
//! whose stop kept its old name), for the host to name once the item lands
//! ([`super::DropOp::left_out`]).

use crate::undo::FileId;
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
    /// The most items one box names what they left out of ([`LeftOut::join_texts`]).
    pub const ITEMS: usize = 5;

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
    pub(crate) fn text(&self, name: &str, moving: bool) -> String {
        if let [Left { path, why }] = &self.named[..]
            && path.as_os_str().is_empty()
            && self.stayed == Stayed::Whole
        {
            match why {
                Why::Changed => return tr!("left-out-kept-changed", name = name),
                Why::Stuck(why) => {
                    return tr!("left-out-kept-stuck", name = name, why = why.as_str());
                }
                Why::LinkedBack => return tr!("left-out-kept-linked", name = name),
                Why::Skipped | Why::Special | Why::Stopped | Why::Failed(_) => {}
            }
        }
        let mut lines: Vec<String> = (self.named.iter())
            .map(|l| {
                let path = joined(Path::new(name), &l.path);
                l.why.line(&path.to_string_lossy())
            })
            .collect();
        if self.more > 0 {
            lines.push(tr!("left-out-more", count = self.more));
        }
        let items = lines.join("\n");
        match moving {
            true => tr!("left-out-move", name = name, items = items.as_str()),
            false => tr!("left-out-copy", name = name, items = items.as_str()),
        }
    }

    /// One box's text from the [`LeftOut::text`] of each item put: the first [`LeftOut::ITEMS`],
    /// then how many more items left something out.
    pub fn join_texts(texts: &[String]) -> String {
        let mut shown = texts[..texts.len().min(Self::ITEMS)].to_vec();
        let more = texts.len().saturating_sub(Self::ITEMS);
        if more > 0 {
            shown.push(tr!("left-out-more", count = more));
        }
        shown.join("\n\n")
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
    fn a_box_names_the_first_items_and_counts_the_rest() {
        let texts: Vec<String> = (0..LeftOut::ITEMS + 2)
            .map(|n| format!("item {n}"))
            .collect();
        let text = LeftOut::join_texts(&texts);
        assert!(text.starts_with("item 0\n\nitem 1"), "{text}");
        assert!(text.contains("item 4"), "{text}");
        assert!(!text.contains("item 5"), "{text}");
        assert!(text.ends_with("\n\nand 2 more items"), "{text}");
        assert_eq!(LeftOut::join_texts(&texts[..2]), "item 0\n\nitem 1");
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
