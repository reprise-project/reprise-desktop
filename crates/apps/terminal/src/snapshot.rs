//! A `Term`'s visible cells as a `termgrid::Snapshot`, each row marked dirty when it changed.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Row};
use alacritty_terminal::index::Line;
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::{Cell as TermCell, Flags as TermFlags, Hyperlink};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color as TermColor, CursorShape as TermCursor, NamedColor};
use reprisekit::controls::termgrid::{
    self, Cell, CursorShape, Flags, Rgb, Rows, Scrollback, Snapshot, TextRow,
};
use reprisekit::theme::Color;
use unicode_width::UnicodeWidthChar;

use crate::find::Marks;
use crate::schemes::Scheme;

/// [`fill_marked`] without marks or a hovered link.
#[cfg(test)]
pub fn fill<T: EventListener>(term: &Term<T>, scheme: &Scheme, out: &mut Snapshot) {
    fill_marked(term, scheme, &Marks::default(), None, out);
}

/// The cells of a window without a tab.
pub fn blank((cols, rows): (usize, usize), scheme: &Scheme) -> Snapshot {
    Snapshot {
        cursor: (0, 0, CursorShape::Hidden),
        accents: scheme.accents,
        ..Snapshot::new(cols, rows, scheme.fg, scheme.bg)
    }
}

/// Dirties each changed row (every row on a new size or default colours) and the row after one that
/// soft wraps or did; [`move_cursor`] dirties the cursor's. Link `hover` is underlined over its
/// dots.
pub fn fill_marked<T: EventListener>(
    term: &Term<T>,
    scheme: &Scheme,
    marks: &Marks,
    hover: Option<&Hyperlink>,
    out: &mut Snapshot,
) {
    let content = term.renderable_content();
    let colors = content.colors;
    let fg = colors[NamedColor::Foreground].map_or(scheme.fg, rgb);
    let bg = colors[NamedColor::Background].map_or(scheme.bg, rgb);
    let (cols, rows) = (term.columns(), term.screen_lines());
    if (out.cols, out.rows) != (cols, rows) {
        *out = Snapshot::new(cols, rows, fg, bg);
    }
    if out.bg != bg || out.accents != scheme.accents {
        out.bg = bg;
        out.accents = scheme.accents;
        out.dirty.fill(true);
    }
    let wrapped: Vec<bool> = (0..rows).map(|r| wraps(out, r)).collect();
    let offset = content.display_offset as i32;
    let selection = content.selection;
    for indexed in content.display_iter {
        let (Ok(row), col) =
            (usize::try_from(indexed.point.line.0 + offset), indexed.point.column.0)
        else {
            continue;
        };
        if row >= rows || col >= cols {
            continue;
        }
        let mut cell = convert(indexed.cell, colors, scheme, fg, bg);
        if let Some(link) = indexed.cell.hyperlink() {
            cell.flags |= Flags::LINK;
            if hover == Some(&link) {
                cell.flags |= Flags::UNDERLINE;
            }
        }
        if selection.is_some_and(|s| s.contains(indexed.point)) {
            cell.flags |= Flags::SELECTED;
        }
        if marks.is_match(indexed.point) {
            cell.flags |= Flags::MATCH;
            if marks.is_current(indexed.point) {
                cell.flags |= Flags::MATCH_CURRENT;
            }
        }
        let slot = &mut out.cells[row * cols + col];
        if *slot != cell {
            *slot = cell;
            out.dirty[row] = true;
        }
    }
    for r in (0..rows.saturating_sub(1)).rev() {
        if out.dirty[r] && (wrapped[r] || wraps(out, r)) {
            out.dirty[r + 1] = true;
        }
    }
    out.scrollback = scrollback(term);
    let cursor = content.cursor;
    let row = usize::try_from(cursor.point.line.0 + offset).ok().filter(|&r| r < rows);
    out.cursor = match row {
        Some(row) => (row, cursor.point.column.0, shape(cursor.shape)),
        None => (0, 0, CursorShape::Hidden),
    };
}

/// The view's text for a screen reader; while that is the newest rows, with the caret and up to
/// [`termgrid::ABOVE`] rows above it.
pub fn text_rows<T: EventListener>(term: &Term<T>) -> Rows {
    let content = term.renderable_content();
    let (offset, cursor) = (content.display_offset as i32, content.cursor);
    let top = match offset {
        0 => term.history_size().min(termgrid::ABOVE),
        _ => 0,
    };
    let caret = (offset == 0 && shape(cursor.shape) != CursorShape::Hidden)
        .then(|| Some((top + usize::try_from(cursor.point.line.0).ok()?, cursor.point.column.0)))
        .flatten();
    let first = -offset - top as i32;
    let mut rows: Vec<TextRow> = (0..top + term.screen_lines())
        .map(|r| {
            let keep = caret.filter(|&(at, _)| at == r).map_or(0, |(_, col)| col);
            text_row(&term.grid()[Line(first + r as i32)], keep)
        })
        .collect();
    let used = (rows.iter()).rposition(|r| !r.text().is_empty());
    let end = used.max(caret.map(|(r, _)| r)).map_or(0, |r| r + 1);
    rows.truncate(end.max(top));
    Rows { rows, top, caret }
}

fn text_row(row: &Row<TermCell>, keep: usize) -> TextRow {
    let (mut out, mut wraps) = (TextRow::default(), false);
    for (col, cell) in row.into_iter().enumerate() {
        wraps = cell.flags.contains(TermFlags::WRAPLINE);
        let spacers = TermFlags::WIDE_CHAR_SPACER | TermFlags::LEADING_WIDE_CHAR_SPACER;
        if cell.flags.intersects(spacers) {
            continue;
        }
        let hidden = cell.flags.contains(TermFlags::HIDDEN);
        let ch = match cell.c {
            '\t' | '\0' => ' ',
            _ if hidden => ' ',
            c => c,
        };
        let marks = cell.zerowidth().filter(|_| !hidden).unwrap_or_default();
        let cols = 1 + usize::from(cell.flags.contains(TermFlags::WIDE_CHAR));
        out.push(col, cols, ch, marks.iter().copied().take(MARKS_SHOWN));
    }
    out.end(keep, wraps)
}

fn wraps(snap: &Snapshot, r: usize) -> bool {
    snap.row(r).last().is_some_and(|c| c.flags.contains(Flags::WRAP))
}

/// The alternate screen keeps none.
pub fn scrollback<T>(term: &Term<T>) -> Scrollback {
    Scrollback {
        history: term.history_size(),
        offset: term.grid().display_offset(),
        rows: term.screen_lines(),
    }
}

/// Dirties the rows of both when they differ.
pub fn move_cursor(
    out: &mut Snapshot,
    from: (usize, usize, CursorShape),
    to: (usize, usize, CursorShape),
) {
    if from != to {
        for r in [from.0, to.0] {
            if let Some(d) = out.dirty.get_mut(r) {
                *d = true;
            }
        }
    }
    out.cursor = to;
}

/// Underlined, from the cursor, or from as far left of it as the text needs to end in the row; of
/// a text longer than the row the end shows.
pub fn overlay_preedit(out: &mut Snapshot, text: &str) {
    let (row, col, _) = out.cursor;
    if row >= out.rows {
        return;
    }
    let cells = |ch: char| 1 + usize::from(ch.width() == Some(2));
    let (mut width, mut rest) = (text.chars().map(cells).sum::<usize>(), text.chars());
    while width > out.cols
        && let Some(ch) = rest.next()
    {
        width -= cells(ch);
    }
    let mut col = col.min(out.cols - width);
    // Half of a wide character would show beside the text.
    if let Some(before) = col.checked_sub(1).map(|c| &mut out.cells[row * out.cols + c])
        && before.flags.contains(Flags::WIDE)
    {
        *before = Cell::blank(before.fg, before.bg);
    }
    let (fg, bg) = (out.accents.cursor, out.bg);
    for ch in rest {
        let wide = cells(ch) == 2;
        let mut cell = Cell::blank(fg, bg);
        cell.ch = ch;
        cell.flags = Flags::UNDERLINE;
        if wide {
            cell.flags |= Flags::WIDE;
            let mut spacer = Cell::blank(fg, bg);
            spacer.flags = Flags::WIDE_SPACER | Flags::UNDERLINE;
            out.cells[row * out.cols + col + 1] = spacer;
        }
        out.cells[row * out.cols + col] = cell;
        col += 1 + usize::from(wide);
    }
    out.dirty[row] = true;
}

fn shape(s: TermCursor) -> CursorShape {
    match s {
        TermCursor::Block => CursorShape::Block,
        TermCursor::Underline => CursorShape::Underline,
        TermCursor::Beam => CursorShape::Bar,
        TermCursor::HollowBlock => CursorShape::HollowBlock,
        TermCursor::Hidden => CursorShape::Hidden,
    }
}

/// The most zero-width chars a cell draws; copying and Find read them all from the `Term`.
const MARKS_SHOWN: usize = 8;

fn convert(
    cell: &alacritty_terminal::term::cell::Cell,
    colors: &Colors,
    scheme: &Scheme,
    fg: Rgb,
    bg: Rgb,
) -> Cell {
    let f = cell.flags;
    let mut flags = Flags::default();
    for (theirs, ours) in [
        (TermFlags::BOLD, Flags::BOLD),
        (TermFlags::ITALIC, Flags::ITALIC),
        (TermFlags::STRIKEOUT, Flags::STRIKE),
        (TermFlags::INVERSE, Flags::INVERSE),
        (TermFlags::DIM, Flags::DIM),
        (TermFlags::WIDE_CHAR, Flags::WIDE),
        (TermFlags::WIDE_CHAR_SPACER, Flags::WIDE_SPACER),
        (TermFlags::WRAPLINE, Flags::WRAP),
    ] {
        if f.contains(theirs) {
            flags |= ours;
        }
    }
    if f.intersects(TermFlags::ALL_UNDERLINES) {
        flags |= Flags::UNDERLINE;
    }
    let blank = f.intersects(TermFlags::HIDDEN | TermFlags::LEADING_WIDE_CHAR_SPACER);
    // A tab stop keeps its '\t' in the cell it starts at, for copying.
    Cell {
        ch: if blank || cell.c == '\t' { ' ' } else { cell.c },
        extra: cell
            .zerowidth()
            .filter(|_| !blank)
            .map(|z| z.iter().take(MARKS_SHOWN).collect::<String>().into_boxed_str()),
        fg: resolve(cell.fg, colors, scheme, fg, bg),
        bg: resolve(cell.bg, colors, scheme, fg, bg),
        flags,
    }
}

fn rgb(c: alacritty_terminal::vte::ansi::Rgb) -> Rgb {
    Color::rgb(c.r, c.g, c.b)
}

/// `c` in `scheme`, after any colour the program set with an OSC.
fn resolve(c: TermColor, colors: &Colors, scheme: &Scheme, fg: Rgb, bg: Rgb) -> Rgb {
    let index = match c {
        TermColor::Spec(v) => return rgb(v),
        TermColor::Indexed(i) => usize::from(i),
        TermColor::Named(n) => n as usize,
    };
    if let Some(set) = colors[index] {
        return rgb(set);
    }
    match c {
        TermColor::Indexed(i) => indexed(i, scheme),
        TermColor::Named(n) => named(n, scheme, fg, bg),
        TermColor::Spec(_) => unreachable!(),
    }
}

fn named(n: NamedColor, scheme: &Scheme, fg: Rgb, bg: Rgb) -> Rgb {
    let dim = |c: Rgb| Color::rgb(c.r / 3 * 2, c.g / 3 * 2, c.b / 3 * 2);
    match n as usize {
        i @ 0..16 => scheme.ansi[i],
        _ => match n {
            NamedColor::Background => bg,
            NamedColor::Cursor => scheme.accents.cursor,
            NamedColor::DimForeground => dim(fg),
            NamedColor::DimBlack
            | NamedColor::DimRed
            | NamedColor::DimGreen
            | NamedColor::DimYellow
            | NamedColor::DimBlue
            | NamedColor::DimMagenta
            | NamedColor::DimCyan
            | NamedColor::DimWhite => dim(scheme.ansi[n as usize - NamedColor::DimBlack as usize]),
            _ => fg,
        },
    }
}

/// The 256-colour palette: the scheme's 16, a 6x6x6 cube, then 24 greys.
pub fn indexed(i: u8, scheme: &Scheme) -> Rgb {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match i {
        0..16 => scheme.ansi[usize::from(i)],
        16..232 => {
            let v = i - 16;
            Color::rgb(
                LEVELS[usize::from(v / 36)],
                LEVELS[usize::from(v / 6 % 6)],
                LEVELS[usize::from(v % 6)],
            )
        }
        _ => {
            let g = 8 + 10 * (i - 232);
            Color::rgb(g, g, g)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::index::{Column, Point};
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::Processor;
    use reprisekit::interface::Interface;

    const BLACK: Rgb = Color::rgb(0, 0, 0);

    fn term(cols: usize, rows: usize) -> Term<VoidListener> {
        Term::new(Config::default(), &TermSize::new(cols, rows), VoidListener)
    }

    fn feed(t: &mut Term<VoidListener>, bytes: &[u8]) {
        Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new().advance(t, bytes);
    }

    fn scheme() -> Scheme {
        crate::schemes::scheme("reprise", Interface::Classic)
    }

    fn filled(t: &Term<VoidListener>) -> Snapshot {
        let mut snap = Snapshot::new(0, 0, BLACK, BLACK);
        fill(t, &scheme(), &mut snap);
        snap
    }

    #[test]
    fn text_lands_in_its_cells() {
        let mut t = term(10, 3);
        feed(&mut t, b"hi\r\n  there");
        let snap = filled(&t);
        assert_eq!((snap.cols, snap.rows), (10, 3));
        assert_eq!(snap.row_text(0), "hi");
        assert_eq!(snap.row_text(1), "  there");
        assert_eq!(snap.cursor, (1, 7, CursorShape::Block));
    }

    #[test]
    fn a_reader_gets_the_rows_above_the_view_and_the_caret_until_it_scrolls_back() {
        let mut t = term(6, 3);
        feed(&mut t, "one\r\ntwo\r\nab\u{6F22}cdef\r\n\x1b[8mpw\x1b[0m\r\n$ ".as_bytes());
        let texts = |r: &Rows| -> Vec<String> { r.rows.iter().map(|r| r.text().into()).collect() };
        let now = text_rows(&t);
        assert_eq!(texts(&now), ["one", "two", "ab\u{6F22}cd", "ef", "", "$ "]);
        assert_eq!((now.top, now.caret), (3, Some((5, 2))));
        feed(&mut t, b"\x1b[?25l");
        assert_eq!(text_rows(&t).caret, None, "a hidden cursor");
        feed(&mut t, b"\x1b[?25h");
        t.scroll_display(alacritty_terminal::grid::Scroll::Delta(1));
        let back = text_rows(&t);
        assert_eq!(texts(&back), ["ab\u{6F22}cd", "ef"]);
        assert_eq!((back.top, back.caret), (0, None));
    }

    #[test]
    fn a_linked_cell_is_dotted_and_the_hovered_link_underlined_across_lines() {
        let mut t = term(4, 3);
        feed(&mut t, b"\x1b]8;id=a;https://x\x1b\\abcdef\x1b]8;;https://y\x1b\\g\x1b]8;;\x1b\\h");
        let flags = |snap: &Snapshot, row: usize, col: usize| {
            let f = snap.row(row)[col].flags;
            (f.contains(Flags::LINK), f.contains(Flags::UNDERLINE))
        };
        let snap = filled(&t);
        assert_eq!(flags(&snap, 0, 0), (true, false), "dotted while not hovered");
        assert_eq!(flags(&snap, 1, 3), (false, false), "past the link");
        let hover = t.grid()[Point::new(Line(1), Column(1))].hyperlink();
        let mut snap = filled(&t);
        fill_marked(&t, &scheme(), &Marks::default(), hover.as_ref(), &mut snap);
        let row = |r| (0..4).map(|c| flags(&snap, r, c)).collect::<Vec<_>>();
        assert_eq!(row(0), [(true, true); 4], "the link's first line");
        assert_eq!(
            row(1),
            [(true, true), (true, true), (true, false), (false, false)],
            "its wrapped part, then another link and plain text"
        );
        assert!(snap.dirty[0] && snap.dirty[1]);
    }

    #[test]
    fn only_changed_rows_are_dirty() {
        let mut t = term(10, 4);
        feed(&mut t, b"one\r\ntwo\r\nthree");
        let mut snap = filled(&t);
        assert!(snap.dirty.iter().all(|&d| d));
        snap.dirty.fill(false);
        fill(&t, &scheme(), &mut snap);
        assert_eq!(snap.dirty, vec![false; 4], "nothing changed");
        feed(&mut t, b"\x1b[2;1HTWO");
        fill(&t, &scheme(), &mut snap);
        assert_eq!(snap.dirty, vec![false, true, false, false]);
        assert_eq!(snap.row_text(1), "TWO");
    }

    #[test]
    fn a_row_that_stops_or_starts_soft_wrapping_dirties_the_next_row() {
        let mut t = term(6, 3);
        feed(&mut t, "xxxxx\u{1F1EF}\u{1F1F5}ab".as_bytes());
        let mut snap = filled(&t);
        assert!(snap.row(0)[5].flags.contains(Flags::WRAP));
        snap.dirty.fill(false);
        feed(&mut t, "\x1b[A\rxxxxx\u{1F1EF}".as_bytes());
        fill(&t, &scheme(), &mut snap);
        assert!(!snap.row(0)[5].flags.contains(Flags::WRAP));
        assert_eq!(
            snap.dirty,
            vec![true, true, false],
            "the row the wrap left draws its first cell again"
        );
        snap.dirty.fill(false);
        feed(&mut t, b"\x1b[1;1Hq");
        fill(&t, &scheme(), &mut snap);
        assert_eq!(snap.dirty, vec![true, false, false], "a hard line end keeps to its row");
    }

    #[test]
    fn scrolling_dirties_every_moved_row() {
        let mut t = term(5, 3);
        feed(&mut t, b"a\r\nb\r\nc");
        let mut snap = filled(&t);
        snap.dirty.fill(false);
        feed(&mut t, b"\r\nd");
        fill(&t, &scheme(), &mut snap);
        assert_eq!(snap.dirty, vec![true; 3]);
        assert_eq!((0..3).map(|r| snap.row_text(r)).collect::<Vec<_>>(), ["b", "c", "d"]);
    }

    #[test]
    fn colours_resolve_through_the_scheme() {
        let mut t = term(4, 1);
        feed(&mut t, b"\x1b[31ma\x1b[38;2;1;2;3mb\x1b[48;5;196mc\x1b[0;7md");
        let snap = filled(&t);
        let s = scheme();
        let row = snap.row(0);
        assert_eq!(row[0].fg, s.ansi[1]);
        assert_eq!(row[1].fg, Color::rgb(1, 2, 3));
        assert_eq!(row[2].bg, Color::rgb(255, 0, 0));
        assert_eq!((row[3].fg, row[3].bg), (s.fg, s.bg));
        assert!(row[3].flags.contains(Flags::INVERSE));
        assert_eq!(snap.bg, s.bg);
    }

    #[test]
    fn a_cell_shows_at_most_eight_combining_marks() {
        let mut t = term(4, 1);
        feed(&mut t, format!("e{}", "\u{301}".repeat(100)).as_bytes());
        let snap = filled(&t);
        assert_eq!(snap.row_text(0), format!("e{}", "\u{301}".repeat(8)));
    }

    #[test]
    fn an_emoji_sequence_keeps_the_columns_wcwidth_counts_with_its_chars_in_order() {
        for (seq, cols) in [
            ("\u{1F1EF}\u{1F1F5}", 2),
            ("\u{1F44B}\u{1F3FD}", 4),
            ("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", 6),
            ("1\u{FE0F}\u{20E3}", 1),
            ("\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}", 3),
        ] {
            let mut t = term(12, 1);
            feed(&mut t, format!("{seq}ab").as_bytes());
            let snap = filled(&t);
            assert_eq!(snap.row_text(0), format!("{seq}ab"), "{seq}");
            assert_eq!(snap.row(0)[cols].ch, 'a', "{seq} takes {cols} columns");
            assert_eq!(snap.cursor.1, cols + 2, "{seq}");
        }
    }

    #[test]
    fn a_sequence_at_the_row_end_splits_where_wcwidth_wraps_and_copies_whole() {
        // (name, sequence, first column, its cells on the upper row, the cursor after it)
        let cases = [
            ("flag", "\u{1F1EF}\u{1F1F5}", 5, 1, (1, 1)),
            ("skin tone", "\u{1F44B}\u{1F3FD}", 4, 2, (1, 2)),
            ("skin tone whole", "\u{1F44B}\u{1F3FD}", 5, 0, (1, 4)),
            ("family", "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", 4, 2, (1, 4)),
            ("keycap", "1\u{FE0F}\u{20E3}", 5, 1, (0, 5)),
            ("heart", "\u{2764}\u{FE0F}", 5, 1, (0, 5)),
        ];
        for (name, seq, col, upper, cursor) in cases {
            let mut t = term(6, 2);
            feed(&mut t, format!("{}{seq}", "x".repeat(col)).as_bytes());
            let snap = filled(&t);
            assert_eq!(snap.cursor.0, cursor.0, "{name}: cursor row");
            assert_eq!(snap.cursor.1, cursor.1, "{name}: cursor column");
            let wrapped = cursor.0 == 1;
            assert_eq!(
                snap.row(0)[5].flags.contains(Flags::WRAP),
                wrapped,
                "{name}: the upper row's last cell marks the soft wrap"
            );
            let upper: String = snap.row(0)[col..col + upper]
                .iter()
                .filter(|c| !c.flags.contains(Flags::WIDE_SPACER))
                .map(|c| format!("{}{}", c.ch, c.extra.as_deref().unwrap_or_default()))
                .collect();
            assert!(seq.starts_with(&upper), "{name}: {upper:?} starts the row end");
            assert_eq!(
                format!("{upper}{}", snap.row_text(1)),
                seq,
                "{name}: the lower row holds the rest"
            );
            let text = t
                .bounds_to_string(Point::new(Line(0), Column(col)), Point::new(Line(1), Column(5)));
            assert_eq!(text.trim_end(), seq, "{name}: a copy holds the whole sequence");
        }
    }

    #[test]
    fn a_tab_stop_shows_blank() {
        let mut t = term(12, 1);
        feed(&mut t, b"a\tb");
        let snap = filled(&t);
        assert_eq!(snap.row_text(0), "a       b");
    }

    #[test]
    fn a_resize_dirties_everything() {
        let mut t = term(5, 2);
        let mut snap = filled(&t);
        snap.dirty.fill(false);
        t.resize(TermSize::new(6, 3));
        fill(&t, &scheme(), &mut snap);
        assert_eq!((snap.cols, snap.rows), (6, 3));
        assert_eq!(snap.dirty, vec![true; 3]);
    }

    #[test]
    fn a_moved_cursor_dirties_both_rows() {
        let mut snap = Snapshot::new(4, 4, BLACK, BLACK);
        snap.dirty.fill(false);
        move_cursor(&mut snap, (1, 0, CursorShape::Block), (1, 0, CursorShape::Block));
        assert_eq!(snap.dirty, vec![false; 4]);
        move_cursor(&mut snap, (1, 0, CursorShape::Block), (3, 2, CursorShape::Block));
        assert_eq!(snap.dirty, vec![false, true, false, true]);
        assert_eq!(snap.cursor, (3, 2, CursorShape::Block));
    }

    #[test]
    fn preedit_lies_over_the_cursor_cells() {
        let mut snap = Snapshot::new(6, 2, BLACK, BLACK);
        snap.dirty.fill(false);
        snap.cursor = (1, 1, CursorShape::Block);
        overlay_preedit(&mut snap, "a日b");
        let row = snap.row(1);
        assert_eq!(snap.row_text(1), " a日b");
        assert!(row[1].flags.contains(Flags::UNDERLINE));
        assert!(row[2].flags.contains(Flags::WIDE));
        assert!(row[3].flags.contains(Flags::WIDE_SPACER));
        assert_eq!(snap.dirty, vec![false, true]);
        for (col, text, shown) in [
            (5, "a日b", "日a日b"),
            (5, "日b", "日 日b"),
            (4, "日", "日日日"),
            (3, "123456789", "456789"),
            (0, "日日日日", "日日日"),
        ] {
            let mut snap = Snapshot::new(6, 1, BLACK, BLACK);
            snap.cursor = (0, 0, CursorShape::Block);
            overlay_preedit(&mut snap, "日日日");
            snap.cursor = (0, col, CursorShape::Block);
            overlay_preedit(&mut snap, text);
            assert_eq!(snap.row_text(0), shown, "{text} at {col}");
        }
    }
}
