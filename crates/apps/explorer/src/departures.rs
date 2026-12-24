//! What left the listing shown, and what takes its selection.
//!
//! An entry this window's own operation removed hands its selection to its neighbour. One another
//! program removed leaves nothing selected, so that no key acts on a file nobody picked; one it
//! renamed keeps its selection under the new name. The listing without the entry and the
//! operation's report come in either order: a report is kept until a listing begun after it lands,
//! and a selection that left ([`Lost`]) waits for one until the user picks again. It waits for no
//! rename: one reported after the listing that missed the entry is of another file.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(crate) struct Departures {
    /// Counts the listings begun.
    begun: u64,
    /// The one shown last, whose spent reports [`Departures::spend`] drops.
    shown: u64,
    /// What this window's own operations removed, each with the listing last begun when it was
    /// reported.
    removed: HashMap<PathBuf, u64>,
    /// What each [`Watch::take_renames`] told, oldest first, with the listing last begun then.
    ///
    /// [`Watch::take_renames`]: reprisefs::folderwatch::Watch::take_renames
    renamed: Vec<(u64, Option<Moves>)>,
    lost: Option<Lost>,
}

/// Where the entries of the folder shown went: `None` for one that is gone.
pub(crate) type Moves = HashMap<PathBuf, Option<PathBuf>>;

/// A selection whose every entry left the listing.
struct Lost {
    /// Those whose removal, once reported, hands the selection on.
    gone: Vec<PathBuf>,
    /// The listing they were last in, and the first one's index there.
    listed: Vec<PathBuf>,
    first: usize,
}

/// What takes a selection that left, by index in the listing now shown.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Heir {
    /// The neighbour of an entry this window removed.
    Next(usize),
    /// Nothing is selected; the keyboard waits on this neighbour.
    Focus(usize),
}

impl Departures {
    /// A listing begins: its number, for [`Departures::landed`].
    pub(crate) fn begin(&mut self) -> u64 {
        self.begun += 1;
        self.begun
    }

    /// The listing `begin` numbered is shown.
    pub(crate) fn landed(&mut self, listing: u64) {
        self.shown = listing;
    }

    /// Drops the reports from before the listing shown began, once its selection is settled.
    pub(crate) fn spend(&mut self) {
        self.removed.retain(|_, at| *at >= self.shown);
        self.renamed.retain(|(at, _)| *at >= self.shown);
    }

    /// This window's own operation removed the item at `path`.
    pub(crate) fn removed(&mut self, path: PathBuf) {
        self.removed.insert(path, self.begun);
    }

    /// What the folder watch told of the entries' names; `None` when it missed events.
    pub(crate) fn renamed(&mut self, moves: Option<Moves>) {
        if moves.as_ref().is_none_or(|m| !m.is_empty()) {
            self.renamed.push((self.begun, moves));
        }
    }

    /// Where the entry once at `path` was renamed to, when every event since is known.
    pub(crate) fn new_name(&self, path: &Path) -> Option<&Path> {
        let mut now = None;
        for (_, moves) in &self.renamed {
            if let Some(to) = moves.as_ref()?.get(now.unwrap_or(path)) {
                now = Some(to.as_deref()?);
            }
        }
        now
    }

    /// The whole selection `left` the listing `listed`. The entries `dragged` away hand nothing on.
    pub(crate) fn lose(
        &mut self,
        left: &[&PathBuf],
        dragged: &HashSet<&PathBuf>,
        listed: Vec<PathBuf>,
    ) {
        let first = listed.iter().position(|p| left.first() == Some(&p));
        self.lost = first.map(|first| Lost {
            gone: (left.iter().filter(|p| !dragged.contains(*p)))
                .map(|p| p.to_path_buf())
                .collect(),
            listed,
            first,
        });
    }

    /// An entry lost whose name `at` finds listed again: that is another file, so nothing more
    /// reported of the name hands the selection on.
    pub(crate) fn relisted(&mut self, at: impl Fn(&Path) -> bool) {
        if let Some(lost) = &mut self.lost {
            lost.gone.retain(|p| !at(p));
        }
    }

    /// Whether a selection that left still waits for a report.
    pub(crate) fn waits(&self) -> bool {
        self.lost.is_some()
    }

    /// The user picked again, or something else was selected.
    pub(crate) fn settle(&mut self) {
        self.lost = None;
    }

    /// The window shows another place.
    pub(crate) fn leave(&mut self) {
        self.lost = None;
        self.removed.clear();
        self.renamed.clear();
    }

    /// What takes the selection lost, by the reports so far; `at` finds an entry of the listing
    /// shown. None with nothing lost or no neighbour left.
    pub(crate) fn heir(&self, at: impl Fn(&Path) -> Option<usize>) -> Option<Heir> {
        let lost = self.lost.as_ref()?;
        let own = lost.gone.iter().find(|p| self.removed.contains_key(*p));
        let i = own.map_or(Some(lost.first), |own| {
            lost.listed.iter().position(|p| p == own)
        })?;
        let (before, after) = lost.listed.split_at(i);
        let near = (after.iter().find_map(|p| at(p)))
            .or_else(|| before.iter().rev().find_map(|p| at(p)))?;
        Some(match own {
            Some(_) => Heir::Next(near),
            None => Heir::Focus(near),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn heir(d: &Departures, listed: &[&str]) -> Option<Heir> {
        d.heir(|p| listed.iter().position(|n| Path::new(n) == p))
    }

    /// Loses `left` of `listed`, `dragged` of them to a drag.
    fn lose(d: &mut Departures, left: &[&str], dragged: &[&str], listed: &[&str]) {
        let (left, dragged) = (paths(left), paths(dragged));
        let left: Vec<&PathBuf> = left.iter().collect();
        d.lose(&left, &dragged.iter().collect(), paths(listed));
    }

    fn moves(list: &[(&str, Option<&str>)]) -> Option<Moves> {
        let path = |(from, to): &(&str, Option<&str>)| (from.into(), to.map(PathBuf::from));
        Some(list.iter().map(path).collect())
    }

    #[test]
    fn only_an_entry_reported_removed_hands_its_selection_on() {
        let mut d = Departures::default();
        lose(&mut d, &["b", "c"], &[], &["a", "b", "c", "d", "e"]);
        assert_eq!(heir(&d, &["a", "d", "e"]), Some(Heir::Focus(1)));
        d.removed("c".into());
        assert_eq!(heir(&d, &["a", "d", "e"]), Some(Heir::Next(1)));
        assert_eq!(heir(&d, &["a"]), Some(Heir::Next(0)), "else the one before");
        assert_eq!(heir(&d, &[]), None);
    }

    #[test]
    fn an_entry_dragged_away_or_whose_name_is_listed_again_gives_only_the_focus() {
        let mut d = Departures::default();
        lose(&mut d, &["b"], &["b"], &["a", "b", "c"]);
        d.removed("b".into());
        assert_eq!(heir(&d, &["a", "c"]), Some(Heir::Focus(1)));

        lose(&mut d, &["b"], &[], &["a", "b", "c"]);
        d.relisted(|p| p == Path::new("b"));
        assert_eq!(heir(&d, &["a", "c"]), Some(Heir::Focus(1)));
        assert!(d.waits());
    }

    #[test]
    fn a_report_is_spent_once_a_listing_begun_after_it_lands() {
        let mut d = Departures::default();
        let before = d.begin();
        d.removed("a".into());
        d.renamed(moves(&[("b", Some("c"))]));
        d.landed(before);
        d.spend();
        lose(&mut d, &["a"], &[], &["a", "z"]);
        assert_eq!(heir(&d, &["z"]), Some(Heir::Next(0)));
        assert_eq!(d.new_name(Path::new("b")), Some(Path::new("c")));

        let after = d.begin();
        d.landed(after);
        d.spend();
        assert_eq!(heir(&d, &["z"]), Some(Heir::Focus(0)));
        assert_eq!(d.new_name(Path::new("b")), None);
    }

    #[test]
    fn a_name_is_followed_from_one_report_to_the_next_until_its_entry_is_gone() {
        let mut d = Departures::default();
        d.renamed(moves(&[("a", Some("b")), ("b", Some("c")), ("x", None)]));
        d.renamed(moves(&[("b", Some("d")), ("x", Some("y"))]));
        assert_eq!(d.new_name(Path::new("a")), Some(Path::new("d")));
        assert_eq!(d.new_name(Path::new("b")), Some(Path::new("c")));
        assert_eq!(d.new_name(Path::new("x")), None, "y was another x");
        d.renamed(None);
        assert_eq!(d.new_name(Path::new("a")), None, "events were missed");
    }
}
