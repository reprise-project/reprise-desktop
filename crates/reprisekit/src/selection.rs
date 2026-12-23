//! A shared multi-selection model: selected indices, focus and the Shift anchor, with no drawing.
//! [`listview`] and [`shellview`] translate clicks, keys and marquee drags into calls here.
//!
//! [`listview`]: crate::controls::listview
//! [`shellview`]: crate::controls::shellview

use crate::names::{fold_char, own_letter_of, whole_letters};
use crate::raster::Rect;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub set: BTreeSet<usize>,
    pub focus: Option<usize>,
    pub anchor: Option<usize>,
    /// The list put the focus where it is ([`Selection::enter`]) and no user action has moved
    /// it or acted on its row since.
    pub placed: bool,
}

impl Selection {
    /// A click on index `i`: plain replaces the set with `{i}`; Ctrl
    /// toggles `i` in place and anchors there; Shift selects the anchor..=i range,
    /// from the focus when there is no anchor, added to the existing set
    /// instead of replacing it when Ctrl is also held. Focus always ends
    /// on `i`.
    pub fn click(&mut self, i: usize, mods: Mods) {
        self.placed = false;
        if mods.shift {
            let Some(anchor) = self.anchor.or(self.focus) else {
                self.set = BTreeSet::from([i]);
                self.focus = Some(i);
                self.anchor = Some(i);
                return;
            };
            self.anchor = Some(anchor);
            let range = range_between(anchor, i);
            if mods.ctrl {
                self.set.extend(range);
            } else {
                self.set = range.collect();
            }
            self.focus = Some(i);
        } else if mods.ctrl {
            if !self.set.remove(&i) {
                self.set.insert(i);
            }
            self.focus = Some(i);
            self.anchor = Some(i);
        } else {
            self.set = BTreeSet::from([i]);
            self.focus = Some(i);
            self.anchor = Some(i);
        }
    }

    pub fn set_only(&mut self, i: Option<usize>) {
        match i {
            Some(i) => self.click(i, Mods::default()),
            None => self.clear(),
        }
    }

    pub fn select_all(&mut self, n: usize) {
        self.placed = false;
        self.set = (0..n).collect();
    }

    pub fn invert(&mut self, n: usize) {
        self.placed = false;
        self.set = (0..n).filter(|i| !self.set.contains(i)).collect();
    }

    pub fn clear(&mut self) {
        self.set.clear();
        self.focus = None;
        self.anchor = None;
        self.placed = false;
    }

    /// A list of `len` entries took the keyboard: with nothing focused, the keyboard lands on
    /// the first entry without selecting it.
    pub fn enter(&mut self, len: usize) {
        if self.focus.is_none() && len > 0 {
            self.focus = Some(0);
            self.placed = true;
        }
    }

    /// The focused entry when it is also selected: what a single-pick list acts on.
    pub fn picked(&self) -> Option<usize> {
        self.focus.filter(|&i| self.is(i))
    }

    pub fn is(&self, i: usize) -> bool {
        self.set.contains(&i)
    }

    pub fn len(&self) -> usize {
        self.set.len()
    }

    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
    }

    pub fn single(&self) -> Option<usize> {
        let mut it = self.set.iter();
        let only = *it.next()?;
        it.next().is_none().then_some(only)
    }

    pub fn move_focus(&mut self, to: usize, mods: Mods) {
        self.placed = false;
        if mods.shift {
            let anchor = self.anchor.or(self.focus).unwrap_or(to);
            self.anchor = Some(anchor);
            self.set = range_between(anchor, to).collect();
            self.focus = Some(to);
        } else if mods.ctrl {
            self.focus = Some(to);
        } else {
            self.click(to, Mods::default());
        }
    }

    /// [`Selection::click`] on a view that shows index `order[k]` k-th: a Shift range runs in
    /// that order, not by index. An empty `order` is index order.
    pub fn click_in(&mut self, order: &[usize], i: usize, mods: Mods) {
        self.in_order(order, i, |s, at| s.click(at, mods));
    }

    /// [`Selection::move_focus`] on a view shown in `order`, as [`Selection::click_in`].
    pub fn move_focus_in(&mut self, order: &[usize], to: usize, mods: Mods) {
        self.in_order(order, to, |s, at| s.move_focus(at, mods));
    }

    /// Runs `f` with the selection and `i` taken to their places in `order`, then back; in index
    /// order when `order` is no permutation holding `i`.
    fn in_order(&mut self, order: &[usize], i: usize, f: impl FnOnce(&mut Selection, usize)) {
        let mut place = vec![usize::MAX; order.len()];
        for (k, &j) in order.iter().enumerate() {
            if let Some(p) = place.get_mut(j) {
                *p = k;
            }
        }
        if i >= place.len() || place.contains(&usize::MAX) {
            return f(self, i);
        }
        self.reorder(order);
        f(self, place[i]);
        self.reorder(&place);
    }

    pub fn marquee(&mut self, cells: &[Rect], band: Rect, base: &BTreeSet<usize>, ctrl: bool) {
        let intersecting: BTreeSet<usize> = cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| !cell.intersect(&band).is_empty())
            .map(|(i, _)| i)
            .collect();
        self.band_select(intersecting, base, ctrl);
    }

    /// A marquee band touching the items `touched`: they become the set, or with `ctrl` toggle
    /// against `base`, the press-time set; the last one touched has the focus.
    pub fn band_select(&mut self, touched: BTreeSet<usize>, base: &BTreeSet<usize>, ctrl: bool) {
        self.placed = false;
        self.focus = touched.iter().next_back().copied();
        self.set = if ctrl {
            base.symmetric_difference(&touched).copied().collect()
        } else {
            touched
        };
    }

    pub fn remove_index(&mut self, i: usize) {
        self.set = self
            .set
            .iter()
            .filter(|&&j| j != i)
            .map(|&j| if j > i { j - 1 } else { j })
            .collect();
        self.focus = shift_index(self.focus, i);
        self.anchor = shift_index(self.anchor, i);
    }

    /// Moves each index `order[k]` to `k`; an index past `order`'s end keeps its number.
    pub fn reorder(&mut self, order: &[usize]) {
        let mut new_of = vec![0; order.len()];
        for (new, &old) in order.iter().enumerate() {
            new_of[old] = new;
        }
        let map = |i: usize| new_of.get(i).copied().unwrap_or(i);
        self.set = self.set.iter().map(|&i| map(i)).collect();
        self.focus = self.focus.map(map);
        self.anchor = self.anchor.map(map);
    }
}

fn shift_index(index: Option<usize>, removed: usize) -> Option<usize> {
    match index {
        Some(j) if j == removed => None,
        Some(j) if j > removed => Some(j - 1),
        other => other,
    }
}
/// Where a highlight on old row `at` goes among the `new` rows `takes` accepts: its own key, else
/// the next old row still listed, else the one before.
pub fn follow<K: PartialEq>(
    old: &[K],
    new: &[K],
    at: usize,
    takes: impl Fn(usize) -> bool,
) -> Option<usize> {
    let find = |i: usize| (0..new.len()).find(|&j| new[j] == old[i] && takes(j));
    let at = at.min(old.len().checked_sub(1)?);
    find(at)
        .or_else(|| (at + 1..old.len()).find_map(find))
        .or_else(|| (0..at).rev().find_map(find))
}

pub fn scroll_into_view(top: &mut usize, i: usize, visible: usize) {
    let visible = visible.max(1);
    if i < *top {
        *top = i;
    } else if i >= *top + visible {
        *top = i + 1 - visible;
    }
}

/// `n` is 0. A `cur` of `None` sits before the first row, so Down from
/// nothing lands on row 0.
pub fn step_index(cur: Option<usize>, delta: i64, n: usize) -> Option<usize> {
    let last = n.checked_sub(1)? as i64;
    let from = cur.map_or(-1, |i| i as i64);
    Some((from + delta).clamp(0, last) as usize)
}

/// How long after a letter typed on a list the next one still adds to the prefix: a word typed
/// at any pace a reader keeps up stays one search, and a pause to read the list starts a new one.
pub const TYPE_AHEAD_GAP: Duration = Duration::from_secs(1);

/// The letters typed on a list in a row, each within [`TYPE_AHEAD_GAP`] of the last.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypeAhead {
    typed: String,
    /// The bytes of `typed` the first key folded to: "ss" for ß.
    first: usize,
    /// The keys that added to `typed`.
    keys: usize,
    last: Option<Instant>,
}

impl TypeAhead {
    /// Whether a letter typed now adds to the ones before it.
    pub fn under_way(&self) -> bool {
        !self.typed.is_empty() && self.adds_at(Instant::now())
    }

    /// Whether a list takes `c`, typed now, for type-ahead: [`types_ahead`], and a space in the
    /// middle of a name.
    pub fn takes(&self, c: char) -> bool {
        types_ahead(c) || c == ' ' && self.under_way()
    }

    fn adds_at(&self, now: Instant) -> bool {
        self.last
            .is_some_and(|t| now.saturating_duration_since(t) <= TYPE_AHEAD_GAP)
    }

    /// [`TypeAhead::find_at`] for a letter typed now.
    pub fn find<S: AsRef<str>>(
        &mut self,
        names: impl IntoIterator<Item = S>,
        from: Option<usize>,
        ch: char,
    ) -> Option<usize> {
        self.find_at(names, from, ch, Instant::now())
    }

    /// The row of `names` for `ch` typed at `now` with row `from` focused, matched without case
    /// or accents ([`fold`](crate::names::fold)).
    /// One letter, or one letter typed again and again, steps to the next row after `from` that
    /// starts with it, wrapping; a longer prefix takes the first row from `from` on that starts
    /// with it, so `from` stays while it still matches.
    pub fn find_at<S: AsRef<str>>(
        &mut self,
        names: impl IntoIterator<Item = S>,
        from: Option<usize>,
        ch: char,
        now: Instant,
    ) -> Option<usize> {
        let starts = (from.map_or(0, |f| f + 1), from.unwrap_or(0));
        self.find_from(names, starts, ch, now)
    }

    /// [`TypeAhead::find`] on a multi-selection list: a focus that is not selected (a list that
    /// just took the keyboard) is where one letter's search starts, not the row before it.
    pub fn find_in<S: AsRef<str>>(
        &mut self,
        names: impl IntoIterator<Item = S>,
        sel: &Selection,
        ch: char,
    ) -> Option<usize> {
        self.find_from(names, starts_in(sel), ch, Instant::now())
    }

    /// [`TypeAhead::find_in`] on names that start with a dot, which the letters typed may leave
    /// out: "odt" finds ".odt".
    pub fn find_dotted_in<S: AsRef<str>>(
        &mut self,
        names: impl IntoIterator<Item = S>,
        sel: &Selection,
        ch: char,
    ) -> Option<usize> {
        let names: Vec<S> = names.into_iter().collect();
        self.find_by(
            names.len(),
            starts_in(sel),
            ch,
            Instant::now(),
            |k, prefix| {
                let name = names[k].as_ref();
                let bare = name.strip_prefix('.').unwrap_or(name);
                starts_with_folded(name, prefix) || starts_with_folded(bare, prefix)
            },
        )
    }

    /// [`TypeAhead::find_any_at`] for a letter typed now.
    pub fn find_any<'a, R: IntoIterator<Item = &'a str>>(
        &mut self,
        rows: impl IntoIterator<Item = R>,
        from: Option<usize>,
        ch: char,
    ) -> Option<usize> {
        self.find_any_at(rows, from, ch, Instant::now())
    }

    /// [`TypeAhead::find_at`] on rows that answer to several names: a row matches when any of
    /// its names starts with the letters typed. Spaces, `/` and `_` count on neither side, as a
    /// combo takes no Space ("europelon" finds "Europe/London").
    fn find_any_at<'a, R: IntoIterator<Item = &'a str>>(
        &mut self,
        rows: impl IntoIterator<Item = R>,
        from: Option<usize>,
        ch: char,
        now: Instant,
    ) -> Option<usize> {
        let rows: Vec<Vec<&str>> = rows.into_iter().map(|r| r.into_iter().collect()).collect();
        let starts = (from.map_or(0, |f| f + 1), from.unwrap_or(0));
        self.find_by(rows.len(), starts, ch, now, |k, prefix| {
            rows[k].iter().any(|name| starts_with_bare(name, prefix))
        })
    }

    /// The search behind [`TypeAhead::find_at`] over `names`.
    fn find_from<S: AsRef<str>>(
        &mut self,
        names: impl IntoIterator<Item = S>,
        starts: (usize, usize),
        ch: char,
        now: Instant,
    ) -> Option<usize> {
        let names: Vec<S> = names.into_iter().collect();
        self.find_by(names.len(), starts, ch, now, |k, prefix| {
            starts_with_folded(names[k].as_ref(), prefix)
        })
    }

    /// The row of `n` for `ch` typed at `now`, `matches` telling whether row `k` answers to a
    /// prefix: one letter from row `starts.0`, a longer prefix from row `starts.1`.
    fn find_by(
        &mut self,
        n: usize,
        starts: (usize, usize),
        ch: char,
        now: Instant,
        matches: impl Fn(usize, &str) -> bool,
    ) -> Option<usize> {
        if !self.adds_at(now) {
            self.typed.clear();
        }
        self.last = Some(now);
        let before = self.typed.len();
        match self.typed.chars().last().and_then(|l| own_letter_of(l, ch)) {
            Some(whole) => {
                self.typed.pop();
                self.typed.push(whole);
            }
            None => self.typed.extend(fold_char(ch)),
        }
        if before == 0 {
            (self.first, self.keys) = (self.typed.len(), 0);
        }
        if self.typed.len() > before {
            self.keys += 1;
        }
        if self.typed.is_empty() {
            return None;
        }
        let key = &self.typed.as_bytes()[..self.first];
        let again = self.typed.len() == key.len() * self.keys
            && self.typed.as_bytes().chunks(key.len()).all(|k| k == key);
        let (prefix, start) = match again {
            true => (&self.typed[..self.first], starts.0),
            false => (self.typed.as_str(), starts.1),
        };
        (0..n)
            .map(|k| (start + k) % n)
            .find(|&k| matches(k, prefix))
    }
}

/// Where a search on a multi-selection list starts, as [`TypeAhead::find_by`] takes it.
fn starts_in(sel: &Selection) -> (usize, usize) {
    let single = sel.focus.map_or(0, |f| f + usize::from(sel.is(f)));
    (single, sel.focus.unwrap_or(0))
}

/// Whether `c` starts a type-ahead: any printing character but a space, which works the focused
/// row.
pub fn types_ahead(c: char) -> bool {
    !c.is_control() && !c.is_whitespace()
}

/// Whether `name`, folded a letter at a time ([`fold_char`] over [`whole_letters`]), starts
/// with `prefix`, which is folded the same way.
fn starts_with_folded(name: &str, prefix: &str) -> bool {
    let mut name = whole_letters(name).flat_map(fold_char);
    prefix.chars().all(|c| name.next() == Some(c))
}

/// [`starts_with_folded`] skipping word breaks on both sides; a prefix of breaks alone matches
/// nothing.
fn starts_with_bare(name: &str, prefix: &str) -> bool {
    let word = |c: &char| !matches!(c, ' ' | '/' | '_');
    let mut name = whole_letters(name).flat_map(fold_char).filter(word);
    let mut prefix = prefix.chars().filter(word).peekable();
    prefix.peek().is_some() && prefix.all(|c| name.next() == Some(c))
}

fn range_between(a: usize, b: usize) -> std::ops::RangeInclusive<usize> {
    a.min(b)..=a.max(b)
}

/// The rectangle a marquee drag from `from` to `to` (in either direction)
/// spans: it runs from the lower point up to but not including the
/// higher one, so a drag that has not moved on an axis has no width there.
pub fn band(from: (i32, i32), to: (i32, i32)) -> Rect {
    let x = from.0.min(to.0);
    let y = from.1.min(to.1);
    Rect::new(x, y, (from.0 - to.0).abs(), (from.1 - to.1).abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_into_view_moves_top_the_least_it_can() {
        let mut top = 5;
        scroll_into_view(&mut top, 7, 3);
        assert_eq!(top, 5, "already in view");
        scroll_into_view(&mut top, 2, 3);
        assert_eq!(top, 2, "above: lands on the row");
        scroll_into_view(&mut top, 9, 3);
        assert_eq!(top, 7, "below: the row is the last visible");
        scroll_into_view(&mut top, 8, 0);
        assert_eq!(top, 8, "a zero-row box counts as one");
    }

    #[test]
    fn step_index_clamps_and_starts_before_the_first_row() {
        assert_eq!(step_index(None, 1, 4), Some(0));
        assert_eq!(step_index(Some(3), 1, 4), Some(3));
        assert_eq!(step_index(Some(1), -5, 4), Some(0));
        assert_eq!(step_index(Some(1), i64::MAX / 2, 4), Some(3));
    }

    #[test]
    fn step_index_on_no_rows_is_none() {
        assert_eq!(step_index(None, 1, 0), None);
        assert_eq!(step_index(Some(0), -1, 0), None);
    }

    const ROWS: [&str; 7] = [
        "Write",
        "Other Programs:",
        "Image Viewer",
        "Notepad",
        "Draw",
        "Web Browser",
        "Notes",
    ];

    #[test]
    fn one_letter_steps_to_the_next_row_starting_with_it_and_wraps() {
        let t0 = Instant::now();
        let mut at = 0;
        let mut find = |from, ch| {
            at += 2;
            let now = t0 + Duration::from_secs(at);
            TypeAhead::default().find_at(ROWS, from, ch, now)
        };
        assert_eq!(find(Some(1), 'w'), Some(5));
        assert_eq!(find(Some(5), 'W'), Some(0));
        assert_eq!(find(Some(3), 'n'), Some(6));
        assert_eq!(find(Some(6), 'n'), Some(3));
        assert_eq!(find(None, 'o'), Some(1));
        assert_eq!(find(Some(0), 'z'), None);
        let none: [&str; 0] = [];
        assert_eq!(TypeAhead::default().find(none, None, 'a'), None);
    }

    #[test]
    fn letters_typed_together_build_a_prefix() {
        let t0 = Instant::now();
        let ms = |m| t0 + Duration::from_millis(m);
        let mut t = TypeAhead::default();
        assert_eq!(t.find_at(ROWS, Some(0), 'n', ms(0)), Some(3));
        assert_eq!(
            t.find_at(ROWS, Some(3), 'o', ms(400)),
            Some(3),
            "\"no\" stays on Notepad"
        );
        assert_eq!(t.find_at(ROWS, Some(3), 't', ms(800)), Some(3));
        assert_eq!(t.find_at(ROWS, Some(3), 'E', ms(1700)), Some(3));
        assert_eq!(
            t.find_at(ROWS, Some(3), 's', ms(2500)),
            Some(6),
            "\"notes\""
        );
        assert_eq!(
            t.find_at(ROWS, Some(6), 'x', ms(3000)),
            None,
            "\"notesx\" matches nothing"
        );
        assert_eq!(
            t.find_at(ROWS, Some(6), 'd', ms(4100)),
            Some(4),
            "after a pause over a second, \"d\" starts afresh"
        );
    }

    #[test]
    fn typed_letters_find_names_without_their_accents() {
        let t0 = Instant::now();
        let ms = |m| t0 + Duration::from_millis(m);
        let rows = ["Big", "Ünïcödé Ordner", "Ünïcödé archive.zip", "unread"];
        let mut t = TypeAhead::default();
        assert_eq!(t.find_at(rows, Some(0), 'u', ms(0)), Some(1));
        assert_eq!(t.find_at(rows, Some(1), 'u', ms(200)), Some(2));
        assert_eq!(t.find_at(rows, Some(2), 'u', ms(400)), Some(3));
        assert_eq!(
            t.find_at(rows, Some(3), 'Ü', ms(2000)),
            Some(1),
            "a typed accent finds the bare letter's rows too"
        );
        assert_eq!(t.find_at(rows, Some(1), 'n', ms(2200)), Some(1), "\"un\"");
        assert_eq!(t.find_at(rows, Some(1), 'r', ms(2400)), Some(3), "\"unr\"");
    }

    #[test]
    fn a_typed_cyrillic_letter_finds_its_name_written_either_way_and_not_its_base() {
        let t0 = Instant::now();
        let ms = |m| t0 + Duration::from_millis(m);
        let rows = ["иван", "и\u{306}од", "Е\u{308}лка", "ель"];
        let mut t = TypeAhead::default();
        assert_eq!(t.find_at(rows, Some(0), 'й', ms(0)), Some(1));
        assert_eq!(t.find_at(rows, Some(1), 'Ё', ms(2000)), Some(2));
        assert_eq!(t.find_at(rows, Some(2), 'и', ms(4000)), Some(0));
        assert_eq!(
            t.find_at(rows, Some(0), 'и', ms(4200)),
            Some(0),
            "и skips йод"
        );

        let rows = ["иван", "йод", "ёлка"];
        let mut t = TypeAhead::default();
        assert_eq!(t.find_at(rows, None, 'и', ms(0)), Some(0));
        assert_eq!(t.find_at(rows, Some(0), '\u{306}', ms(200)), Some(1));
        assert_eq!(t.find_at(rows, Some(1), 'о', ms(400)), Some(1), "\"йо\"");
        assert_eq!(
            t.find_any_at([["Е\u{308}"]], None, 'ё', ms(2000)),
            Some(0),
            "a row of several names composes too"
        );
    }

    #[test]
    fn typed_kana_with_a_voicing_mark_finds_its_name_written_half_width_or_whole() {
        let t0 = Instant::now();
        let ms = |m| t0 + Duration::from_millis(m);
        let rows = ["ｶｲﾛ", "ｶﾞｲﾄﾞ", "パン", "ﾊﾟﾝ"];
        let mut t = TypeAhead::default();
        assert_eq!(t.find_at(rows, Some(0), 'ガ', ms(0)), Some(1));
        assert_eq!(
            t.find_at(rows, Some(1), 'ﾊ', ms(2000)),
            None,
            "ﾊ skips パン"
        );
        assert_eq!(
            t.find_at(rows, Some(1), 'ﾟ', ms(2200)),
            Some(2),
            "ﾊ then ﾟ is パ"
        );
        assert_eq!(t.find_at(rows, Some(2), 'ﾝ', ms(2400)), Some(2), "\"パン\"");
        assert_eq!(t.find_at(rows, Some(2), 'パ', ms(4000)), Some(3));
        assert_eq!(
            t.find_at(rows, Some(0), 'カ', ms(6000)),
            Some(0),
            "カ skips ｶﾞｲﾄﾞ"
        );
        assert_eq!(t.find_at(rows, Some(0), '\u{3099}', ms(6200)), Some(1));
    }

    #[test]
    fn a_letter_folded_to_two_finds_names_spelled_either_way() {
        let t0 = Instant::now();
        let ms = |m| t0 + Duration::from_millis(m);
        let rows = ["Sand", "Straße", "Strasse 2", "Æble", "aerial", "Ｆｕｌｌ"];
        let mut t = TypeAhead::default();
        assert_eq!(
            t.find_at(rows, Some(0), 'ß', ms(0)),
            None,
            "ß alone is \"ss\""
        );
        for (k, ch) in "straß".chars().enumerate() {
            t.find_at(rows, Some(0), ch, ms(2000 + 100 * k as u64));
        }
        assert_eq!(t.find_at(rows, Some(0), 'e', ms(2500)), Some(1));
        for (k, ch) in "strass".chars().enumerate() {
            t.find_at(rows, Some(2), ch, ms(4000 + 100 * k as u64));
        }
        assert_eq!(
            t.find_at(rows, Some(2), 'e', ms(4600)),
            Some(2),
            "\"strasse\" keeps its row"
        );
        assert_eq!(t.find_at(rows, Some(0), 'Æ', ms(6000)), Some(3));
        assert_eq!(
            t.find_at(rows, Some(3), 'Æ', ms(6200)),
            Some(4),
            "Æ typed again steps through the rows starting with \"ae\""
        );
        assert_eq!(t.find_at(rows, Some(4), 'f', ms(8000)), Some(5));
        assert_eq!(t.find_at(rows, Some(5), 'ｕ', ms(8200)), Some(5), "\"fu\"");
    }

    #[test]
    fn a_letter_folded_to_two_then_its_letters_looks_for_all_of_them() {
        let t0 = Instant::now();
        let ms = |m| t0 + Duration::from_millis(m);
        let rows = ["sa", "ssa", "ssss"];
        let mut t = TypeAhead::default();
        assert_eq!(t.find_at(rows, Some(0), 'ß', ms(0)), Some(1));
        assert_eq!(t.find_at(rows, Some(1), 's', ms(100)), Some(2));
        assert_eq!(t.find_at(rows, Some(2), 's', ms(200)), Some(2), "\"ssss\"");
    }

    #[test]
    fn a_word_break_written_fullwidth_is_skipped_too() {
        let t0 = Instant::now();
        let ms = |m| t0 + Duration::from_millis(m);
        let mut t = TypeAhead::default();
        let rows = [["Ａ＿Ｂ"], ["ab"]];
        assert_eq!(t.find_any_at(rows, None, 'a', ms(0)), Some(0));
        assert_eq!(t.find_any_at(rows, Some(0), 'b', ms(100)), Some(0));
    }

    #[test]
    fn a_name_with_a_dot_in_front_is_found_with_and_without_the_dot() {
        let names = ["audio", ".doc", ".odt", ".ods"];
        let sel = Selection::default();
        for (text, row) in [("odt", 2), (".odt", 2), (".ods", 3), ("d", 1), ("au", 0)] {
            let mut t = TypeAhead::default();
            let found = text.chars().map(|c| t.find_dotted_in(names, &sel, c));
            assert_eq!(found.last(), Some(Some(row)), "{text}");
        }
        let mut t = TypeAhead::default();
        assert_eq!(t.find_in(names, &sel, 'o'), None, "in any other list");
    }

    #[test]
    fn one_letter_typed_again_and_again_cycles() {
        let t0 = Instant::now();
        let ms = |m| t0 + Duration::from_millis(m);
        let mut t = TypeAhead::default();
        assert_eq!(t.find_at(ROWS, None, 'n', ms(0)), Some(3));
        assert_eq!(t.find_at(ROWS, Some(3), 'n', ms(200)), Some(6));
        assert_eq!(t.find_at(ROWS, Some(6), 'n', ms(400)), Some(3));
    }

    #[test]
    fn plain_click_replaces_the_set() {
        let mut s = Selection::default();
        s.click(3, Mods::default());
        s.click(5, Mods::default());
        assert_eq!(s.set, BTreeSet::from([5]));
        assert_eq!(s.focus, Some(5));
        assert_eq!(s.anchor, Some(5));
    }

    #[test]
    fn ctrl_click_toggles_and_anchors_on_the_clicked_item() {
        let mut s = Selection::default();
        s.click(2, Mods::default());
        s.click(
            7,
            Mods {
                ctrl: true,
                shift: false,
            },
        );
        assert_eq!(s.set, BTreeSet::from([2, 7]));
        assert_eq!(s.anchor, Some(7));
        assert_eq!(s.focus, Some(7));

        s.click(
            7,
            Mods {
                ctrl: true,
                shift: false,
            },
        );
        assert_eq!(s.set, BTreeSet::from([2]));
        assert_eq!(s.anchor, Some(7));
    }

    #[test]
    fn a_shift_click_after_a_ctrl_click_ranges_from_the_ctrl_clicked_item() {
        let ctrl = Mods {
            ctrl: true,
            shift: false,
        };
        let shift = Mods {
            ctrl: false,
            shift: true,
        };
        let mut s = Selection::default();
        s.click(10, Mods::default());
        s.click(300, ctrl);
        s.click(305, shift);
        assert_eq!(s.set, (300..=305).collect());

        let mut s = Selection::default();
        s.click(10, Mods::default());
        s.click(300, ctrl);
        s.click(
            305,
            Mods {
                ctrl: true,
                shift: true,
            },
        );
        assert_eq!(
            s.set,
            std::iter::once(10).chain(300..=305).collect(),
            "Ctrl+Shift adds the range to the set"
        );
    }

    #[test]
    fn shift_click_selects_the_range_from_anchor() {
        let mut s = Selection::default();
        s.click(2, Mods::default());
        s.click(
            5,
            Mods {
                ctrl: false,
                shift: true,
            },
        );
        assert_eq!(s.set, BTreeSet::from([2, 3, 4, 5]));
        assert_eq!(s.anchor, Some(2));
        assert_eq!(s.focus, Some(5));

        let mut r = Selection::default();
        r.click(5, Mods::default());
        r.click(
            2,
            Mods {
                ctrl: false,
                shift: true,
            },
        );
        assert_eq!(r.set, BTreeSet::from([2, 3, 4, 5]));
    }

    #[test]
    fn ctrl_shift_click_adds_the_range_to_the_existing_set() {
        let mut s = Selection::default();
        s.click(0, Mods::default());
        s.click(
            2,
            Mods {
                ctrl: true,
                shift: false,
            },
        );
        s.anchor = Some(5);
        s.click(
            7,
            Mods {
                ctrl: true,
                shift: true,
            },
        );
        assert_eq!(s.set, BTreeSet::from([0, 2, 5, 6, 7]));
    }

    #[test]
    fn shift_click_without_an_anchor_is_a_plain_click() {
        let mut s = Selection::default();
        s.click(
            4,
            Mods {
                ctrl: false,
                shift: true,
            },
        );
        assert_eq!(s.set, BTreeSet::from([4]));
        assert_eq!(s.anchor, Some(4));
        assert_eq!(s.focus, Some(4));
    }

    #[test]
    fn set_only_and_clear() {
        let mut s = Selection::default();
        s.set_only(Some(3));
        assert_eq!(s.set, BTreeSet::from([3]));
        s.set_only(None);
        assert!(s.is_empty());
        assert_eq!(s.focus, None);
        assert_eq!(s.anchor, None);
    }

    #[test]
    fn select_all_and_invert() {
        let mut s = Selection::default();
        s.select_all(4);
        assert_eq!(s.set, BTreeSet::from([0, 1, 2, 3]));
        s.click(1, Mods::default());
        s.invert(4);
        assert_eq!(s.set, BTreeSet::from([0, 2, 3]));
    }

    #[test]
    fn single_is_some_only_for_exactly_one() {
        let mut s = Selection::default();
        assert_eq!(s.single(), None);
        s.click(3, Mods::default());
        assert_eq!(s.single(), Some(3));
        s.click(
            4,
            Mods {
                ctrl: true,
                shift: false,
            },
        );
        assert_eq!(s.single(), None);
    }

    #[test]
    fn a_shift_range_in_a_shown_order_runs_in_that_order() {
        let shift = Mods {
            ctrl: false,
            shift: true,
        };
        let order = [0, 3, 1, 2];
        let mut s = Selection::default();
        s.click_in(&order, 0, Mods::default());
        s.move_focus_in(&order, 3, shift);
        s.move_focus_in(&order, 1, shift);
        assert_eq!(s.set, BTreeSet::from([0, 1, 3]), "2 is shown after 1");
        assert_eq!((s.focus, s.anchor), (Some(1), Some(0)));
        s.click_in(&order, 2, shift);
        assert_eq!(s.set, BTreeSet::from([0, 1, 2, 3]));
        s.click_in(&[], 1, shift);
        assert_eq!(s.set, BTreeSet::from([0, 1]), "no order is index order");

        let ctrl = Mods {
            ctrl: true,
            shift: false,
        };
        let mut s = Selection::default();
        s.click(7, Mods::default());
        s.click_in(&order, 3, ctrl);
        s.move_focus_in(&order, 1, ctrl);
        assert_eq!(
            s.set,
            BTreeSet::from([3, 7]),
            "an index the order lacks stays"
        );
        assert_eq!(s.anchor, Some(3));
    }

    #[test]
    fn move_focus_plain_shift_and_ctrl() {
        let mut s = Selection::default();
        s.click(2, Mods::default());

        s.move_focus(
            5,
            Mods {
                ctrl: false,
                shift: true,
            },
        );
        assert_eq!(s.set, BTreeSet::from([2, 3, 4, 5]));
        assert_eq!(s.anchor, Some(2));
        assert_eq!(s.focus, Some(5));

        s.move_focus(
            8,
            Mods {
                ctrl: true,
                shift: false,
            },
        );
        assert_eq!(s.set, BTreeSet::from([2, 3, 4, 5]), "ctrl only moves focus");
        assert_eq!(s.focus, Some(8));

        s.move_focus(1, Mods::default());
        assert_eq!(s.set, BTreeSet::from([1]));
        assert_eq!(s.anchor, Some(1));
        assert_eq!(s.focus, Some(1));
    }

    #[test]
    fn an_entered_list_ranges_shift_from_its_focus_and_a_ctrl_click_anchors_it() {
        let (ctrl, shift) = (
            Mods {
                ctrl: true,
                shift: false,
            },
            Mods {
                ctrl: false,
                shift: true,
            },
        );
        let fresh = || {
            let mut s = Selection::default();
            s.enter(400);
            s
        };
        let s = fresh();
        assert_eq!((s.focus, s.anchor, s.len()), (Some(0), None, 0));

        let mut s = fresh();
        s.click(300, ctrl);
        s.click(305, shift);
        assert_eq!(
            s.set,
            (300..=305).collect(),
            "Ctrl+click 300, Shift+click 305"
        );

        let mut s = fresh();
        s.click(5, shift);
        assert_eq!(
            s.set,
            (0..=5).collect(),
            "a Shift+click ranges from the focus"
        );

        let mut s = fresh();
        s.move_focus(3, ctrl);
        s.click(3, ctrl);
        s.move_focus(4, shift);
        assert_eq!(
            s.set,
            BTreeSet::from([3, 4]),
            "Ctrl+Space at 3, then Shift+Down"
        );

        let mut s = fresh();
        s.move_focus(1, shift);
        assert_eq!(
            s.set,
            BTreeSet::from([0, 1]),
            "Shift+Down from the entered row"
        );
    }

    #[test]
    fn marquee_over_two_cells_with_and_without_ctrl() {
        let cells = vec![
            Rect::new(0, 0, 10, 10),
            Rect::new(0, 10, 10, 10),
            Rect::new(0, 20, 10, 10),
        ];
        let band = Rect::new(0, 10, 10, 20); // covers cells 1 and 2
        let base = BTreeSet::from([0]);

        let mut s = Selection::default();
        s.marquee(&cells, band, &base, true);
        assert_eq!(s.set, BTreeSet::from([0, 1, 2]));
        assert_eq!(s.focus, Some(2));

        let mut s = Selection::default();
        s.marquee(&cells, band, &base, false);
        assert_eq!(s.set, BTreeSet::from([1, 2]));

        s.marquee(&cells, Rect::new(20, 0, 5, 5), &base, false);
        assert_eq!(
            (s.set.len(), s.focus),
            (0, None),
            "a band touching nothing leaves no focus"
        );
    }

    #[test]
    fn remove_index_shifts_greater_indices_down() {
        let mut s = Selection {
            set: BTreeSet::from([0, 1, 3]),
            focus: Some(3),
            anchor: Some(1),
            placed: false,
        };
        s.remove_index(1);
        assert_eq!(s.set, BTreeSet::from([0, 2]));
        assert_eq!(s.focus, Some(2));
        assert_eq!(s.anchor, None);
    }

    #[test]
    fn band_spans_the_points_exclusive_of_the_higher() {
        assert_eq!(band((10, 10), (3, 4)), Rect::new(3, 4, 7, 6));
        assert_eq!(band((3, 4), (10, 10)), Rect::new(3, 4, 7, 6));
    }

    #[test]
    fn follow_keeps_the_entry_else_takes_the_next_then_the_one_before() {
        let old = ["a", "b", "c"];
        assert_eq!(follow(&old, &["x", "a", "b", "c"], 1, |_| true), Some(2));
        assert_eq!(follow(&old, &["a", "c"], 1, |_| true), Some(1));
        assert_eq!(follow(&old, &["a", "b"], 2, |_| true), Some(1));
        assert_eq!(follow(&old, &["a", "c"], 1, |j| j == 0), Some(0));
        assert_eq!(follow(&old, &["x"], 0, |_| true), None);
    }
}
