//! Find in a tab's scrollback: the search, the modeless dialog and the cells to highlight.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Boundary, Column, Direction, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};
use repriseapp::keys::dialog_input;
use repriseapp::oneshot::MsgBox;
use repriseapp::{Ctx, Event, Reply};
use reprisekit::controls::finddlg::{self, FindFields};
use reprisekit::controls::form;
use reprisekit::textedit::keysym;

use reprisekit::tr;
use unicode_width::UnicodeWidthChar;

use crate::{Asking, FIND, Terminal};

#[derive(Default)]
pub struct Marks {
    /// In grid order.
    pub all: Vec<Match>,
    pub current: Option<Match>,
}

impl Marks {
    pub fn is_match(&self, p: Point) -> bool {
        let i = self.all.partition_point(|m| *m.end() < p);
        self.all.get(i).is_some_and(|m| m.contains(&p))
    }

    pub fn is_current(&self, p: Point) -> bool {
        self.current.as_ref().is_some_and(|m| m.contains(&p))
    }
}

pub struct Search {
    query: (String, bool),
    regex: RegexSearch,
    current: Option<Match>,
    /// History length and grid size when `current` was found; a change moved the grid under it.
    stamp: (usize, usize, usize),
}

fn stamp<T>(term: &Term<T>) -> (usize, usize, usize) {
    (term.history_size(), term.columns(), term.screen_lines())
}

/// The pattern for a literal `text`; the inline flag overrides the engine's smart case.
fn pattern(text: &str, match_case: bool) -> String {
    let mut out = String::from(if match_case { "(?-i)" } else { "(?i)" });
    for c in text.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `text` without its combining marks, which the engine leaves out of what it searches.
fn bare(text: &str) -> String {
    text.chars().filter(|c| c.width() != Some(0)).collect()
}

impl Search {
    pub fn new(text: &str, match_case: bool) -> Option<Search> {
        let bare = bare(text);
        if bare.is_empty() {
            return None;
        }
        Some(Search {
            query: (text.to_owned(), match_case),
            regex: RegexSearch::new(&pattern(&bare, match_case)).ok()?,
            current: None,
            stamp: (0, 0, 0),
        })
    }

    pub fn is_for(&self, text: &str, match_case: bool) -> bool {
        self.query.0 == text && self.query.1 == match_case
    }

    /// From the view's edge when there is no current match, wrapping at the ends. False when
    /// nothing matches.
    pub fn step<T: EventListener>(&mut self, term: &mut Term<T>, down: bool) -> bool {
        self.drop_stale(term);
        let (origin, direction, side) = match (&self.current, down) {
            (Some(m), true) => (m.end().add(term, Boundary::None, 1), Direction::Right, Side::Left),
            (Some(m), false) => {
                (m.start().sub(term, Boundary::None, 1), Direction::Left, Side::Right)
            }
            (None, true) => (view_start(term), Direction::Right, Side::Left),
            (None, false) => (view_end(term), Direction::Left, Side::Right),
        };
        self.current = term.search_next(&mut self.regex, origin, direction, side, None);
        self.stamp = stamp(term);
        if let Some(m) = &self.current {
            term.scroll_to_point(*m.start());
        }
        self.current.is_some()
    }

    /// False when the current match's text is no longer the query.
    pub fn select_current<T>(&mut self, term: &mut Term<T>) -> bool {
        self.drop_stale(term);
        let Some(m) = &self.current else {
            return false;
        };
        let mut sel = Selection::new(SelectionType::Simple, *m.start(), Side::Left);
        sel.update(*m.end(), Side::Right);
        term.selection = Some(sel);
        true
    }

    /// Output, evicted history, a clear or a resize may have moved the text under the match.
    fn drop_stale<T>(&mut self, term: &Term<T>) {
        let Some(m) = &self.current else {
            return;
        };
        let (a, b) = (*m.start(), *m.end());
        let in_grid = |p: Point| {
            p.line >= term.topmost_line()
                && p.line <= term.bottommost_line()
                && p.column <= term.last_column()
        };
        let same = stamp(term) == self.stamp && in_grid(a) && in_grid(b) && {
            let (text, query) = (bare(&term.bounds_to_string(a, b)), bare(&self.query.0));
            match self.query.1 {
                true => text == query,
                false => text.to_lowercase() == query.to_lowercase(),
            }
        };
        if !same {
            self.current = None;
        }
    }

    pub fn marks<T>(&mut self, term: &Term<T>) -> Marks {
        self.drop_stale(term);
        Marks {
            all: RegexIter::new(
                view_start(term),
                view_end(term),
                Direction::Right,
                term,
                &mut self.regex,
            )
            .collect(),
            current: self.current.clone(),
        }
    }
}

fn view_start<T>(term: &Term<T>) -> Point {
    Point::new(Line(-(term.grid().display_offset() as i32)), Column(0))
}

fn view_end<T>(term: &Term<T>) -> Point {
    let top = -(term.grid().display_offset() as i32);
    Point::new(Line(top + term.screen_lines() as i32 - 1), term.last_column())
}

impl Terminal {
    pub(crate) fn open_find(&mut self) -> Reply {
        // An open Find moves to the window that asks, leaving its search behind.
        let asker = self.cur;
        let on = self.find.as_ref().map(|(on, _)| *on);
        if on.is_some_and(|on| on != asker && self.enter(on)) {
            for t in &self.w.tabs.list {
                t.end_find();
            }
            self.w.snap.dirty.fill(true);
            self.enter(asker);
        }
        if let Some((on, f)) = &mut self.find {
            *on = asker;
            finddlg::focus_query(f);
            return Reply { raise: Some(FIND), ..Reply::redraw_all() };
        }
        let q = self.last_find.clone();
        let fields = FindFields { query: q.text, match_case: q.match_case, down: !q.up };
        self.find = Some((asker, finddlg::find_form(&fields)));
        Reply::redraw_all()
    }

    /// Leaves the current match selected.
    fn close_find(&mut self) -> Reply {
        self.find = None;
        let tab = self.w.tabs.current();
        let selected = tab.and_then(|t| t.select_match());
        for t in &self.w.tabs.list {
            t.end_find();
        }
        self.w.snap.dirty.fill(true);
        Reply { copy_primary: selected, ..Reply::redraw_all() }
    }

    /// `back` searches against the direction picked in the box.
    fn find_next(&mut self, back: bool) -> Reply {
        let Some((_, form)) = &self.find else {
            return Reply::none();
        };
        self.last_find = finddlg::query(form);
        let q = self.last_find.clone();
        let down = q.up == back;
        let found = self.w.tabs.current().is_some_and(|t| t.find(&q.text, q.match_case, down));
        if !found && !self.w.asks.iter().any(|(_, k)| *k == Asking::NotFound) {
            let text = reprisekit::kit_tr!("find-not-found", text = q.text.as_str());
            let icon = Some(repriseapp::box_icon(repriseapp::INFO_ICON));
            self.w.asks.ask_over(FIND, MsgBox::ask(tr!("title"), text, icon), Asking::NotFound);
        }
        self.w.snap.dirty.fill(true);
        Reply::redraw_all()
    }

    pub(crate) fn find_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some((_, form)) = &mut self.find else {
            return Reply::none();
        };
        let (out, back) = match &ev {
            Event::Key(k) if k.sym == keysym::F3 => (form::Event::Default, k.mods.shift),
            _ => (dialog_input(form, &ev, ctx), false),
        };
        match out {
            form::Event::Cancel | form::Event::Pressed(form::CANCEL) => self.close_find(),
            form::Event::Default if form.default_button().is_none() => Reply::none(),
            form::Event::Default | form::Event::Pressed(finddlg::FIND_NEXT) => self.find_next(back),
            form::Event::Changed(finddlg::QUERY) => {
                form.set_enabled(finddlg::FIND_NEXT, !form.edit_text(finddlg::QUERY).is_empty());
                Reply::redraw()
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
    use reprisekit::controls::termgrid::{Flags, Snapshot};
    use reprisekit::theme::Color;

    fn term(rows: usize, text: &str) -> Term<VoidListener> {
        let mut t = Term::new(Config::default(), &TermSize::new(20, rows), VoidListener);
        Processor::<StdSyncHandler>::new().advance(&mut t, text.as_bytes());
        t
    }

    fn at(m: &Match) -> (i32, usize) {
        (m.start().line.0, m.start().column.0)
    }

    #[test]
    fn find_steps_match_by_match_and_wraps_both_ways() {
        for (down, matches) in
            [(true, [(0, 4), (2, 0), (3, 1), (0, 4)]), (false, [(3, 1), (2, 0), (0, 4), (3, 1)])]
        {
            let mut t = term(4, "one foo\r\ntwo\r\nfoo three\r\n foo");
            let mut s = Search::new("foo", false).unwrap();
            let seen = matches.map(|_| {
                assert!(s.step(&mut t, down));
                at(s.current.as_ref().unwrap())
            });
            assert_eq!(seen, matches, "down: {down}");
        }
    }

    #[test]
    fn match_case_respected() {
        let mut t = term(3, "Foo foo");
        let mut loose = Search::new("FOO", false).unwrap();
        assert!(loose.step(&mut t, true));
        assert!(loose.step(&mut t, true));
        assert_eq!(at(loose.current.as_ref().unwrap()), (0, 4), "any case finds both");
        let mut exact = Search::new("foo", true).unwrap();
        assert!(exact.step(&mut t, true));
        assert!(exact.step(&mut t, true));
        assert_eq!(at(exact.current.as_ref().unwrap()), (0, 4), "only the lower case one");
        assert_eq!(exact.marks(&t).all.len(), 1);
        assert!(!Search::new("FOo", true).unwrap().step(&mut t, true));
    }

    #[test]
    fn a_word_with_combining_marks_is_found_with_and_without_them() {
        for query in ["cafe\u{301}", "cafe"] {
            let mut t = term(4, "cafe\u{301} cafe\u{301}");
            let mut s = Search::new(query, true).unwrap();
            for col in [0, 5, 0] {
                assert!(s.step(&mut t, true), "{query}");
                assert_eq!(s.current.as_ref().map(at), Some((0, col)), "{query}");
                assert!(s.select_current(&mut t), "{query}");
            }
        }
        assert!(Search::new("\u{301}", true).is_none(), "a mark alone");
    }

    #[test]
    fn the_query_is_literal() {
        let mut t = term(2, "a.c abc");
        let mut s = Search::new("a.c", false).unwrap();
        assert_eq!(s.marks(&t).all.len(), 1);
        assert!(s.step(&mut t, true));
        assert_eq!(at(s.current.as_ref().unwrap()), (0, 0));
    }

    #[test]
    fn current_match_scrolled_into_view() {
        let mut text = String::from("needle\r\n");
        for i in 0..30 {
            text.push_str(&format!("line {i}\r\n"));
        }
        let mut t = term(5, &text);
        assert_eq!(t.grid().display_offset(), 0);
        let mut s = Search::new("needle", false).unwrap();
        assert!(s.step(&mut t, true));
        let line = s.current.as_ref().unwrap().start().line.0;
        let top = -(t.grid().display_offset() as i32);
        assert!(t.grid().display_offset() > 0);
        assert!((top..top + 5).contains(&line), "line {line} is in view from {top}");
    }

    #[test]
    fn matches_flagged_in_snapshot() {
        let mut t = term(3, "xx foo foo");
        let mut s = Search::new("foo", false).unwrap();
        assert!(s.step(&mut t, true));
        let marks = s.marks(&t);
        let scheme = crate::schemes::scheme("reprise", reprisekit::interface::Interface::Classic);
        let black = Color::rgb(0, 0, 0);
        let mut snap = Snapshot::new(0, 0, black, black);
        crate::snapshot::fill_marked(&t, &scheme, &marks, None, &mut snap);
        let row = snap.row(0);
        let flags = |c: usize| {
            (row[c].flags.contains(Flags::MATCH), row[c].flags.contains(Flags::MATCH_CURRENT))
        };
        assert_eq!(flags(0), (false, false));
        assert_eq!(flags(3), (true, true), "the current match");
        assert_eq!(flags(5), (true, true));
        assert_eq!(flags(7), (true, false), "another match");
        assert_eq!(flags(9), (true, false));
        assert_eq!(flags(6), (false, false), "the gap");
    }

    #[test]
    fn output_after_a_match_drops_the_current_match() {
        let mut t = term(3, "foo 1\r\nxx\r\nfoo 2");
        let mut s = Search::new("foo", false).unwrap();
        assert!(s.step(&mut t, true));
        assert_eq!(at(s.current.as_ref().unwrap()), (0, 0));
        let mut p = Processor::<StdSyncHandler>::new();
        p.advance(&mut t, b"\r\nyy\r\nzz");
        let marks = s.marks(&t);
        assert!(marks.current.is_none(), "the old Point no longer holds a match");
        let scheme = crate::schemes::scheme("reprise", reprisekit::interface::Interface::Classic);
        let black = Color::rgb(0, 0, 0);
        let mut snap = Snapshot::new(0, 0, black, black);
        crate::snapshot::fill_marked(&t, &scheme, &marks, None, &mut snap);
        assert!(snap.cells.iter().all(|c| !c.flags.contains(Flags::MATCH_CURRENT)));
        assert!(s.step(&mut t, true));
        let m = s.current.as_ref().unwrap();
        assert_eq!(t.bounds_to_string(*m.start(), *m.end()), "foo");
    }
}
