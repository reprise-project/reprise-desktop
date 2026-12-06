use super::*;
use crate::look::classic_paint;
use crate::paint::draw_edit;
use crate::pins::fnv;
use crate::textedit::{Caret, TextEdit, index_at};
use crate::theme::{FontConfig, Theme};

const PX: u32 = 11;
// Of the test fonts only Tahoma draws a right-to-left script, Arabic.
const ARABIC: &str = "سلام عليكم";
/// Bytes: "Reprise " 0..8, "سلام" 8..16, a space 16, "2026" 17..21. Drawn "Reprise 2026 مالس".
const MIXED: &str = "Reprise سلام 2026";
const LATIN: &str = "Reprise 2026";

fn tahoma() -> TextRenderer {
    crate::pins::fonts();
    TextRenderer::load(&FontConfig::default())
}

#[test]
fn arabic_mixed_and_latin_lines_draw_at_scale_1_and_2() {
    let r = tahoma();
    let black = Color::rgb(0, 0, 0);
    let mut got = Vec::new();
    for (name, text) in [("arabic", ARABIC), ("mixed", MIXED), ("latin", LATIN)] {
        for s in [1, 2] {
            let mut c = Canvas::with_scale(120, 18, s);
            r.draw(
                &mut c,
                Rect::new(2, 1, 116, 16),
                text,
                false,
                black,
                Align::Left,
                PX,
            );
            got.push((format!("{name} scale {s}"), fnv(&c)));
        }
    }
    crate::pins::check("text/bidi", &got);
}

#[test]
fn an_arabic_word_draws_its_letters_from_right_to_left() {
    let r = tahoma();
    let (black, word) = (Color::rgb(0, 0, 0), "سلام");
    let line = Rect::new(0, 0, 60, 16);
    let base = r.baseline(line, false, PX).unwrap();
    let mut whole = Canvas::new(60, 16);
    r.draw_run(&mut whole, 4, base, line, word, false, black, PX);
    let mut by_letter = Canvas::new(60, 16);
    let mut pen = 4;
    for ch in word.chars().rev() {
        let letter = ch.to_string();
        r.draw_run(&mut by_letter, pen, base, line, &letter, false, black, PX);
        pen += r.measure(&letter, false, PX);
    }
    assert!(whole.pixels == by_letter.pixels, "م ا ل س from the left");
}

#[test]
fn a_bracket_in_a_right_to_left_run_faces_the_other_way() {
    let r = tahoma();
    let drawn: Vec<Piece> = r.drawn("(سلام)").into_iter().map(|d| d.piece).collect();
    assert_eq!(
        drawn.first(),
        Some(&Piece::Char('(')),
        "the closing bracket, mirrored"
    );
    assert_eq!(
        drawn.last(),
        Some(&Piece::Char(')')),
        "the opening bracket, mirrored"
    );
}

#[test]
fn a_caret_in_a_mixed_line_stands_past_the_character_before_it() {
    let r = tahoma();
    let m = |t: &str| r.measure(t, false, PX);
    let total = m(MIXED);
    let caret = |at: usize| r.caret_x(MIXED, at, 0, false, PX, 1);
    let want = [
        (0, 0),
        (8, m("Reprise ")),
        (10, total - m("س")),
        (12, total - m("سل")),
        (16, m("Reprise 2026 ")),
        (21, m("Reprise 2026")),
    ];
    for (at, x) in want {
        assert_eq!(caret(at), x, "byte {at}");
        assert_eq!(r.pen_at(MIXED, at, false, PX), x, "byte {at}");
        let dev = r.caret_x(MIXED, at, 0, false, PX, 2);
        assert!(
            (dev - 2 * x).abs() <= 2,
            "byte {at} at scale 2: {dev}, about {}",
            2 * x
        );
    }
    for at in [0, 10, 12] {
        assert_eq!(
            index_at(&r, MIXED, caret(at), PX),
            at,
            "a click at byte {at}'s caret"
        );
    }
}

#[test]
fn a_selection_across_a_change_of_direction_covers_a_box_per_direction() {
    let r = tahoma();
    let m = |t: &str| r.measure(t, false, PX);
    let total = m(MIXED);
    assert_eq!(
        r.selection_boxes(MIXED, 4..12, false, PX),
        [
            (4..8, m("Repr"), m("Reprise ")),
            (8..12, total - m("سل"), total)
        ]
    );
    assert_eq!(
        r.selection_boxes(LATIN, 2..9, false, PX),
        [(2..9, m("Re"), m("Reprise 2"))]
    );
}

#[test]
fn an_edit_highlights_a_selection_across_a_change_of_direction() {
    let r = tahoma();
    let theme = Theme::default();
    let cs = &theme.colors;
    let mut got = Vec::new();
    for s in [1, 2] {
        let mut c = Canvas::with_scale(130, 20, s);
        c.fill_rect(c.bounds(), cs.window);
        let mut e = TextEdit::new(MIXED, false);
        e.set_selection(4, 12);
        let inner = Rect::new(3, 3, 124, 14);
        draw_edit(
            &mut c,
            &r,
            &e,
            inner,
            PX,
            &classic_paint(cs, 1),
            Caret::Shown,
            0,
        );
        got.push((format!("scale {s}"), fnv(&c)));
    }
    crate::pins::check("text/bidi_edit", &got);
}

#[test]
fn a_caret_steps_over_a_letter_with_its_marks_whole() {
    let r = tahoma();
    // "سَ" is bytes 0..4 (a fatha on the first letter), then ل, ا, م.
    let word = "سَلام";
    let m = |t: &str| r.measure(t, false, PX);
    let caret = |at: usize| r.caret_x(word, at, 0, false, PX, 1);
    assert_eq!(caret(0), m(word), "before the word, on its right edge");
    assert_eq!(
        caret(4),
        m(word) - m("سَ"),
        "past the pointed letter, on its left edge"
    );
    assert_eq!(caret(10), 0, "the word's end, its left edge");
}

#[test]
fn a_caret_steps_over_an_emoji_drawn_in_pieces_whole() {
    let r = tahoma();
    let text = "سلام 👩\u{200d}🦖 سلام";
    let (b0, b1) = (9, 9 + "👩\u{200d}🦖".len());
    let caret = |at: usize| r.caret_x(text, at, 0, false, PX, 1);
    let wide = r.measure("👩\u{200d}🦖", false, PX);
    assert_eq!(
        caret(b0) - caret(b1),
        wide,
        "the cluster's right and left edges"
    );
    for at in (b0 + 1..b1).filter(|&i| text.is_char_boundary(i)) {
        assert_eq!(
            caret(at),
            caret(b1),
            "byte {at} inside the cluster stands past it"
        );
    }
}

#[test]
fn a_click_at_any_caret_puts_the_caret_there() {
    use unicode_segmentation::UnicodeSegmentation;
    let r = tahoma();
    for text in [MIXED, ARABIC, "سَلام (abc) 12"] {
        let caret = |at: usize| r.caret_x(text, at, 0, false, PX, 1);
        let ends = text.grapheme_indices(true).map(|(i, g)| i + g.len());
        for at in std::iter::once(0).chain(ends) {
            let hit = index_at(&r, text, caret(at), PX);
            assert_eq!(caret(hit), caret(at), "{text}: byte {at}, hit {hit}");
        }
    }
}

#[test]
fn an_override_draws_a_file_name_in_its_own_order() {
    let r = tahoma();
    for text in ["invoice\u{202e}fdp.exe", "سلام invoice\u{202e}fdp.exe"] {
        let latin: Vec<usize> = (r.drawn(text).iter())
            .filter(|d| matches!(d.piece, Piece::Char(c) if c.is_ascii_alphabetic()))
            .map(|d| d.at)
            .collect();
        assert!(latin.is_sorted(), "{text:?}: {latin:?}");
    }
    assert!(
        !r.bidi("invoice\u{202e}fdp.exe"),
        "drawn as before, without analysis"
    );
}

#[test]
fn a_row_of_a_right_to_left_paragraph_draws_its_latin_start_on_the_right() {
    let r = tahoma();
    let row = "world سلام";
    let m = |t: &str| r.measure(t, false, PX);
    assert_eq!(
        r.pen_at(row, 1, false, PX),
        m("w"),
        "a paragraph of its own runs left to right"
    );
    let rtl = r.paragraph(true);
    assert_eq!(
        rtl.pen_at(row, 1, false, PX),
        m("سلام w"),
        "the line's direction"
    );
}

#[test]
fn a_long_arabic_field_keeps_every_caret_in_view() {
    use crate::textedit::{field_index_at, field_pen, first_visible_at};
    use unicode_segmentation::UnicodeSegmentation;
    let r = tahoma();
    // The emoji is one glyph whose advance differs from its characters' advances.
    for s in [
        "سلام عليكم سلام عليكم سلام عليكم Reprise",
        "👩\u{200d}💻 سلام عليكم سلام عليكم سلام عليكم",
    ] {
        let w = r.measure(s, false, PX) / 3;
        let ends: Vec<usize> = std::iter::once(0)
            .chain(s.grapheme_indices(true).map(|(i, g)| i + g.len()))
            .collect();
        let mut first = 0;
        for &at in ends.iter().chain(ends.iter().rev()) {
            first = first_visible_at(&r, s, at, w, PX, first);
            let x = field_pen(&r, s, first, PX) + r.pen_at(s, at, false, PX);
            assert!(
                (0..=w).contains(&x),
                "byte {at} from {first}: caret at {x} of {w}"
            );
            let hit = field_index_at(&r, s, first, x, PX);
            assert_eq!(
                r.pen_at(s, hit, false, PX),
                r.pen_at(s, at, false, PX),
                "byte {at}"
            );
        }
    }
}
