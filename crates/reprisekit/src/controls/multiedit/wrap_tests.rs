use super::*;
use crate::look::classic_paint;
use crate::pins::text as font;
use crate::theme::Theme;
use unicode_segmentation::UnicodeSegmentation;

fn wrapping() -> Metrics {
    Metrics { wrap: true, bars_always: false, flat: true, ..Default::default() }
}

fn p(line: usize, col: usize) -> Pos {
    Pos { line, col }
}

/// A box whose rows wrap at exactly the width of `fits`.
fn box_for(text: &TextRenderer, m: &Metrics, fits: &str, height: i32) -> Rect {
    Rect::new(0, 0, text.measure(fits, false, m.font_px) + 3, height)
}

fn breaks(text: &TextRenderer, m: &Metrics, line: &str, width: i32) -> Vec<usize> {
    super::breaks(text, m, &mut [None; 128], line, width)
}

fn press(t: &mut MultiEdit, text: &TextRenderer, m: &Metrics, key: MultiKey) {
    t.key(key, text, m);
}

const DOWN: MultiKey = MultiKey::Down { select: false };
const UP: MultiKey = MultiKey::Up { select: false };
const HOME: MultiKey = MultiKey::Edit(EditKey::Home { select: false });
const END: MultiKey = MultiKey::Edit(EditKey::End { select: false });
const RIGHT: MultiKey = MultiKey::Edit(EditKey::Right { select: false, word: false });

#[test]
fn a_row_breaks_before_the_word_that_crosses_the_edge() {
    let (text, m) = (font(), wrapping());
    let w = text.measure("xx xx", false, m.font_px);
    assert_eq!(breaks(&text, &m, "xx xx xx", w), [6]);
    assert_eq!(breaks(&text, &m, "xx xx xx", w - 1), [3, 6]);
    assert_eq!(breaks(&text, &m, "xx xx", w), Vec::<usize>::new());
    assert_eq!(breaks(&text, &m, "", w), Vec::<usize>::new());
}

#[test]
fn bold_text_breaks_where_its_bold_words_cross_the_edge() {
    let text = font();
    let m = Metrics { font_px: 20, bold: true, ..wrapping() };
    let regular = text.measure("xx xx", false, m.font_px);
    let bold = text.measure("xx xx", true, m.font_px);
    assert!(regular < bold, "bold is wider: {regular} < {bold}");
    assert_eq!(breaks(&text, &m, "xx xx xx", bold), [6]);
    assert_eq!(breaks(&text, &m, "xx xx xx", regular), [3, 6]);
}

#[test]
fn a_word_wider_than_a_row_breaks_inside_it() {
    let (text, m) = (font(), wrapping());
    let w = text.measure("xxxxx", false, m.font_px);
    assert_eq!(breaks(&text, &m, "xxxxxxxxxxxx", w), [5, 10]);
    assert_eq!(
        breaks(&text, &m, "xx xxxxxxxxxxxx", w),
        [3, 8, 13],
        "the long word starts its own row first"
    );
}

#[test]
fn spaces_ending_a_row_hang_past_the_edge() {
    let (text, m) = (font(), wrapping());
    let w = text.measure("xx", false, m.font_px);
    assert_eq!(breaks(&text, &m, "xx        xx", w), [10]);
    assert_eq!(breaks(&text, &m, "xx   ", w), Vec::<usize>::new());
}

#[test]
fn chinese_fills_the_row_and_keeps_its_marks_with_their_character() {
    // 漢 and 字 are 9 px wide, a Latin character 5.
    let (text, m) = (TextRenderer::cjk_stub(9, 12), Metrics { font_px: 11, ..wrapping() });
    assert_eq!(breaks(&text, &m, "xx 漢字漢字漢字", 33), [9, 18]);
    assert_eq!(breaks(&text, &m, "xx 漢字,", 33), [6], "no row starts with a comma");
    assert_eq!(breaks(&text, &m, "xx 漢(字", 29), [6], "no row ends with a bracket");
}

#[test]
fn a_cluster_never_splits() {
    let (text, m) = (font(), wrapping());
    assert_eq!(breaks(&text, &m, "e\u{301}e\u{301}e\u{301}", 1), [3, 6]);
}

#[test]
fn a_narrower_box_rewraps_and_an_edit_rewraps_its_line() {
    let (text, m) = (font(), wrapping());
    let mut t = MultiEdit::new("xx xx xx xx\nyy");
    let wide = layout(&text, &m, &t, box_for(&text, &m, "xx xx", 200), 1);
    assert_eq!((wide.total, wide.hscroll), (3, None));
    let narrow = layout(&text, &m, &t, box_for(&text, &m, "xx", 200), 1);
    assert_eq!(narrow.total, 5);
    let wide = layout(&text, &m, &t, box_for(&text, &m, "xx xx", 200), 1);
    assert_eq!(wide.total, 3, "widening joins the rows again");
    t.place(p(1, 2), false);
    t.paste(" yy yy");
    let lay = layout(&text, &m, &t, box_for(&text, &m, "xx xx", 200), 1);
    assert_eq!(lay.total, 4);
    assert_eq!(t.row(&text, &m, lay.wrap, 3), Row { line: 1, start: 6, end: 8, last: true });
}

#[test]
fn rows_that_outgrow_the_box_bring_the_bar_and_rewrap_beside_it() {
    let (text, m) = (font(), wrapping());
    let t = MultiEdit::new("xx xx xx xx xx xx xx");
    let r = box_for(&text, &m, "xx xx xx", m.line_h * 2);
    let lay = layout(&text, &m, &t, r, 1);
    let bar = lay.vscroll.expect("three rows outgrow two");
    assert_eq!(lay.inner.width, r.width - bar.width);
    assert_eq!(lay.wrap, Some(lay.inner.width - 3));
    assert!(lay.total > 2);
    assert_eq!(lay.hscroll, None);
}

#[test]
fn up_down_home_and_end_go_by_rows() {
    let (text, m) = (font(), wrapping());
    let mut t = MultiEdit::new("xx xx xx xx\nxx");
    layout(&text, &m, &t, box_for(&text, &m, "xx xx", 200), 1);
    t.place(p(0, 1), false);
    press(&mut t, &text, &m, DOWN);
    assert_eq!(t.caret(), p(0, 7), "the next row of the same line");
    press(&mut t, &text, &m, DOWN);
    assert_eq!(t.caret(), p(1, 1));
    press(&mut t, &text, &m, UP);
    press(&mut t, &text, &m, UP);
    assert_eq!(t.caret(), p(0, 1), "the goal x comes back");
    press(&mut t, &text, &m, END);
    assert_eq!(t.caret(), p(0, 5), "a soft row ends before its hanging space");
    t.place(p(0, 8), false);
    press(&mut t, &text, &m, HOME);
    assert_eq!(t.caret(), p(0, 6));
    press(&mut t, &text, &m, END);
    assert_eq!(t.caret(), p(0, 11), "the line's last row ends at the line's end");
    press(&mut t, &text, &m, MultiKey::Down { select: true });
    assert_eq!(t.selected_text(), "\nxx");
}

#[test]
fn right_at_a_rows_end_moves_onto_the_next_row() {
    let (text, m) = (font(), wrapping());
    let mut t = MultiEdit::new("xx xx xx");
    let lay = layout(&text, &m, &t, box_for(&text, &m, "xx xx", 200), 1);
    t.place(p(0, 5), false);
    press(&mut t, &text, &m, RIGHT);
    assert_eq!(t.caret(), p(0, 6));
    assert_eq!(t.row_of(&text, &m, lay.wrap, t.caret()), 1);
    assert_eq!(x_of(&text, &m, &t, &lay, t.caret()), 0);
}

#[test]
fn page_down_steps_rows() {
    let (text, m) = (font(), wrapping());
    let mut t = MultiEdit::new("xx xx xx xx xx xx xx xx");
    layout(&text, &m, &t, box_for(&text, &m, "xx", 200), 1);
    press(&mut t, &text, &m, MultiKey::PageDown { select: false, rows: 3 });
    assert_eq!(t.caret(), p(0, 9));
}

#[test]
fn a_click_lands_on_the_row_under_it() {
    let (text, m) = (font(), wrapping());
    let t = MultiEdit::new("xx xx xx xx\nab");
    let lay = layout(&text, &m, &t, box_for(&text, &m, "xx xx", 200), 1);
    let x2 = 1 + text.measure("xx", false, m.font_px);
    let row_y = |r: i32| 1 + r * m.line_h + m.line_h / 2;
    let at = |x, y| pos_at(&text, &m, &t, &lay, View::default(), x, y);
    assert_eq!(at(x2, row_y(1)), p(0, 8));
    assert_eq!(at(lay.inner.right() - 1, row_y(0)), p(0, 5), "past a soft row's text");
    assert_eq!(at(1, row_y(2)), p(1, 0));
    assert_eq!(at(1, row_y(9)), p(1, 0), "below the text is its last row");
}

#[test]
fn the_view_follows_the_caret_by_rows_and_never_scrolls_sideways() {
    let (text, m) = (font(), wrapping());
    let mut t = MultiEdit::new("xx xx xx xx xx xx xx xx");
    let mut r = box_for(&text, &m, "xx", m.line_h * 3);
    r.width += m.bar;
    let lay = layout(&text, &m, &t, r, 1);
    assert_eq!((lay.rows, lay.wrap), (3, Some(text.measure("xx", false, m.font_px))));
    let mut v = View::default();
    t.place(t.end(), false);
    v.follow(&text, &m, &t, &lay, 1);
    assert_eq!((v.top, v.left), (lay.total - 3, 0));
    assert!(!v.scroll_lines(1, &lay), "held at the last row");
    assert!(v.scroll_lines(-100, &lay));
    assert_eq!(v.top, 0);
}

#[test]
fn soft_rows_draw_as_hard_lines_broken_at_the_same_bytes() {
    let (text, m) = (font(), wrapping());
    let theme = Theme::default();
    let paint = classic_paint(&theme.colors, 1);
    let soft = MultiEdit::new("one two three");
    let r = box_for(&text, &m, "one two", 80);
    let lay = layout(&text, &m, &soft, r, 1);
    let hard = MultiEdit::new("one two \nthree");
    let unwrapped = Metrics { wrap: false, ..m };
    let hard_lay = layout(&text, &unwrapped, &hard, r, 1);
    let mut a = Canvas::new(r.width as u32, r.height as u32);
    let mut b = Canvas::new(r.width as u32, r.height as u32);
    let v = View::default();
    draw(&mut a, &text, &paint, &m, &soft, v, &lay, Caret::Unfocused, None);
    draw(&mut b, &text, &paint, &unwrapped, &hard, v, &hard_lay, Caret::Unfocused, None);
    assert_eq!(lay.total, 2);
    for y in 0..1 + 2 * m.line_h {
        for x in 0..r.width {
            assert_eq!(a.get(x, y), b.get(x, y), "at {x},{y}");
        }
    }
}

#[test]
fn a_selection_across_a_soft_break_lights_both_rows() {
    let (text, m) = (font(), wrapping());
    let theme = Theme::default();
    let paint = classic_paint(&theme.colors, 1);
    let mut t = MultiEdit::new("xx xx xx");
    let r = box_for(&text, &m, "xx xx", 40);
    let lay = layout(&text, &m, &t, r, 1);
    t.place(p(0, 4), false);
    t.place(p(0, 7), true);
    let mut c = Canvas::new(r.width as u32, r.height as u32);
    let v = View::default();
    draw(&mut c, &text, &paint, &m, &t, v, &lay, Caret::Hidden, None);
    let lit = theme.colors.hilight.argb();
    let x = |s: &str| 1 + text.measure(s, false, m.font_px);
    let mid = |row: i32| 1 + row * m.line_h + m.line_h / 2;
    let lit_in =
        |row: i32| -> Vec<i32> { (0..r.width).filter(|&px| c.get(px, mid(row)) == lit).collect() };
    let row0 = lit_in(0);
    assert_eq!(
        row0.first(),
        Some(&(x("xx x") - 1)),
        "from a pixel before the anchor's x, which inks its pen's column"
    );
    assert_eq!(row0.last(), Some(&(x("xx xx ").min(r.width - 1) - 1)), "through the hanging space");
    let row1 = lit_in(1);
    assert_eq!(row1.first(), Some(&0), "from the inset left of the row");
    assert_eq!(row1.last(), Some(&(x("x") - 1)), "no line break is lit");
}

#[test]
fn the_input_method_caret_sits_on_the_carets_row() {
    let (text, m) = (font(), wrapping());
    let theme = Theme::default();
    let mut t = MultiEdit::new("xx xx xx");
    let r = box_for(&text, &m, "xx xx", 40);
    let lay = layout(&text, &m, &t, r, 1);
    t.place(p(0, 7), false);
    let mut c = Canvas::new(r.width as u32, r.height as u32);
    draw(
        &mut c,
        &text,
        &classic_paint(&theme.colors, 1),
        &m,
        &t,
        View::default(),
        &lay,
        Caret::new(true, true),
        None,
    );
    let spot = c.take_spot().expect("focused");
    assert_eq!(
        (spot.caret.x, spot.caret.y),
        (1 + text.measure("x", false, m.font_px), 1 + m.line_h)
    );
    assert_eq!(spot.surrounding.unwrap().text, "xx xx xx", "the whole line");
}

#[test]
fn access_runs_are_rows_and_the_value_is_the_text() {
    use crate::access::{ROOT, Tree};
    let (text, m) = (font(), wrapping());
    let mut t = MultiEdit::new("xx xx xx\nab");
    let lay = layout(&text, &m, &t, box_for(&text, &m, "xx xx", 100), 1);
    t.place(p(0, 7), false);
    let mut tree = Tree::window("T", (100, 100));
    let v = View::default();
    let id = access(&t, v, &lay, &m, &text, &mut tree, ROOT, "edit");
    let node = tree.get(id).unwrap();
    assert_eq!(node.value(), Some("xx xx xx\nab"));
    let runs = node.children().to_vec();
    let values: Vec<_> = runs.iter().map(|r| tree.get(*r).unwrap().value()).collect();
    assert_eq!(values, [Some("xx xx "), Some("xx\n"), Some("ab")]);
    assert_eq!(tree.get(runs[0]).unwrap().next_on_line(), Some(runs[1]));
    assert_eq!(tree.get(runs[1]).unwrap().next_on_line(), None);
    let second = tree.get(runs[1]).unwrap().bounds().unwrap();
    assert_eq!(second.y0, f64::from(1 + m.line_h));
    let sel = node.text_selection().unwrap();
    assert_eq!((sel.focus.node, sel.focus.character_index), (runs[1], 1));
}

#[test]
fn the_context_menu_opens_under_the_carets_row() {
    let (text, m) = (font(), wrapping());
    let mut t = MultiEdit::new("xx xx xx");
    let lay = layout(&text, &m, &t, box_for(&text, &m, "xx xx", 100), 1);
    t.place(p(0, 8), false);
    assert_eq!(
        caret_point(&text, &m, &t, &lay, View::default()),
        (1 + text.measure("xx", false, m.font_px), 1 + 2 * m.line_h)
    );
}

#[test]
fn a_joined_word_wider_than_a_row_breaks_where_each_row_fits_drawn_alone() {
    crate::pins::fonts();
    let (text, m) = (font(), wrapping());
    let (word, px) = ("سيبيسيلاعيبيسيلا", m.font_px);
    for w in text.measure("سي", false, px)..text.measure(word, false, px) {
        let ends = breaks(&text, &m, word, w);
        let starts = std::iter::once(0).chain(ends.iter().copied());
        for (start, end) in starts.zip(ends.iter().copied()) {
            let row = &word[start..end];
            assert!(
                text.measure(row, false, px) <= w || row.graphemes(true).count() == 1,
                "{row} drawn alone fits {w} px"
            );
        }
    }
}

#[test]
fn a_row_that_starts_inside_a_joined_word_fits_drawn_alone() {
    crate::pins::fonts();
    let (text, m) = (font(), wrapping());
    let px = m.font_px;
    // The last cut row draws its first letter in an initial form wider than the line's medial one.
    for line in [
        "قعنهس",
        "يمسمصقغهحنهعتفيي",
        "عحلغكصقحهي بب",
        "قفبجصمجصكجع سي بب",
        "سيبيسيلاعيبيسيلا بيت عليكم سيب بب",
    ] {
        for w in text.measure("سي", false, px)..text.measure(line, false, px) {
            let ends = breaks(&text, &m, line, w);
            let starts = std::iter::once(0).chain(ends.iter().copied());
            for (start, end) in starts.zip(ends.iter().copied().chain([line.len()])) {
                let row = line[start..end].trim_end();
                assert!(
                    text.measure(row, false, px) <= w || row.graphemes(true).count() == 1,
                    "{row} drawn alone fits {w} px"
                );
            }
        }
    }
}

#[test]
fn the_kept_rows_are_the_breaks_of_each_line_and_a_second_read_wraps_nothing() {
    let (text, m) = (font(), wrapping());
    let lines = ["xx xx xx xxxxxxxxxxxx xx", "", "yy yy yy"];
    let t = MultiEdit::new(&lines.join("\n"));
    let w = text.measure("xx xx", false, m.font_px);
    let mut want = Vec::new();
    for (line, l) in lines.iter().enumerate() {
        let b = breaks(&text, &m, l, w);
        let ends = b.iter().copied().chain([l.len()]);
        let starts = [0].into_iter().chain(b.iter().copied());
        for (k, (start, end)) in starts.zip(ends).enumerate() {
            let last = k == b.len();
            want.push(Row { line, start, end, last });
        }
    }
    take_wrapped();
    let got: Vec<Row> = (0..want.len()).map(|i| t.row(&text, &m, Some(w), i)).collect();
    assert_eq!(got, want);
    assert_eq!(take_wrapped(), lines.iter().map(|l| l.len()).sum::<usize>());
    for (i, r) in want.iter().enumerate() {
        let at = Pos { line: r.line, col: r.start };
        assert_eq!(t.row_of(&text, &m, Some(w), at), i, "row {i} starts at {at:?}");
    }
    assert_eq!(take_wrapped(), 0);
    let other = font();
    t.row(&other, &m, Some(w), 0);
    assert!(take_wrapped() > 0, "another face wraps the lines again");
}

/// xorshift32 below `n`.
fn draw_below(seed: &mut u32, n: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed as usize % n
}

fn words(seed: &mut u32, from: &[&str]) -> String {
    (0..draw_below(seed, 24)).map(|_| from[draw_below(seed, from.len())]).collect()
}

#[test]
fn a_plain_line_breaks_as_it_does_with_an_accent_behind_it() {
    let (text, m, mut seed) = (font(), wrapping(), 0x2545_f491);
    let mut broke = 0;
    for _ in 0..2000 {
        let line = words(&mut seed, &["i", "W", "xx", "x-ray,", " ", "  ", "\t"]);
        let width = draw_below(&mut seed, 60) as i32;
        let mut accented = breaks(&text, &m, &format!("{line} \u{e9}"), width);
        accented.retain(|&b| b < line.len());
        let plain = breaks(&text, &m, &line, width);
        broke += plain.len();
        assert_eq!(plain, accented, "{line:?} at {width} px");
    }
    assert!(broke > 2000);
}

#[test]
fn after_any_widths_and_edits_the_rows_are_those_of_a_fresh_wrap() {
    let (text, m, mut seed) = (font(), wrapping(), 0x9e37_79b9);
    let mut t = MultiEdit::new("xx xx xx\n\nyy yy");
    for step in 0..1500 {
        let line = draw_below(&mut seed, t.lines.len());
        let col = draw_below(&mut seed, t.lines[line].len() + 1);
        match draw_below(&mut seed, 6) {
            0 => {
                t.place(p(line, col), draw_below(&mut seed, 2) == 0);
                t.paste(&words(&mut seed, &["i", "W", "xx", " ", "\t", "\n", "\u{e9}"]));
            }
            1 => {
                t.place(p(line, col), true);
                t.edit_key(EditKey::Backspace { word: false });
            }
            2 => press(&mut t, &text, &m, MultiKey::Edit(EditKey::Undo)),
            3 => press(&mut t, &text, &m, MultiKey::Edit(EditKey::Redo)),
            _ => {}
        }
        let r = Rect::new(0, 0, 20 + draw_below(&mut seed, 8) as i32 * 9, 100);
        let fresh = MultiEdit::new(&t.text());
        let rows = |t: &MultiEdit| {
            let lay = layout(&text, &m, t, r, 1);
            (lay, (0..lay.total).map(|i| t.row(&text, &m, lay.wrap, i)).collect::<Vec<_>>())
        };
        assert_eq!(rows(&t), rows(&fresh), "step {step}");
    }
}
