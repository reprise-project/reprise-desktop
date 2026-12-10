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
/// Each joined form, lam-alef and a pointed letter: "ببب" initial, medial and final, "لا" one
/// glyph, "ب" isolated, "سَلام" a fatha on its initial letter.
const JOINED: &str = "ببب لا ب سَلام";

fn tahoma() -> TextRenderer {
    crate::pins::fonts();
    TextRenderer::load(&FontConfig::default())
}

#[test]
fn arabic_mixed_and_latin_lines_draw_at_scale_1_and_2() {
    let r = tahoma();
    let black = Color::rgb(0, 0, 0);
    let mut got = Vec::new();
    let lines = [
        ("arabic", ARABIC),
        ("mixed", MIXED),
        ("latin", LATIN),
        ("joined", JOINED),
    ];
    for (name, text) in lines {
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
    // Letters that join only to the letter before them, so each keeps its isolated form.
    let (black, word) = (Color::rgb(0, 0, 0), "ادرز");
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
    assert!(whole.pixels == by_letter.pixels, "ز ر د ا from the left");
}

#[test]
fn a_bracket_in_a_right_to_left_run_faces_the_other_way() {
    let r = tahoma();
    let drawn: Vec<Piece> = r
        .drawn("(سلام)", false)
        .into_iter()
        .map(|d| d.piece)
        .collect();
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
        (10, total - m("س\u{200d}")),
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
    assert!(
        total - m("سلا") < caret(12) && caret(12) < caret(10),
        "between lam and alef, inside their ligature"
    );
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
            (8..12, r.pen_at(MIXED, 12, false, PX), total)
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
        m(word) - m("سَ\u{200d}"),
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
        let latin: Vec<usize> = (r.drawn(text, false).iter())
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

/// The glyph each piece of `text` draws, shaped in Tahoma.
fn gids(r: &TextRenderer, text: &str) -> Vec<u32> {
    (r.pieces(text, false))
        .map(|(_, _, p)| match p {
            Piece::Shaped { gid, .. } => gid,
            p => panic!("{text:?} draws {p:?} unshaped"),
        })
        .collect()
}

#[test]
fn arabic_letters_take_their_joined_forms() {
    let r = tahoma();
    let [beh] = gids(&r, "ب")[..] else {
        panic!("one glyph")
    };
    let [init, medi, fina] = gids(&r, "ببب")[..] else {
        panic!("a glyph per letter")
    };
    let forms = [beh, init, medi, fina];
    for (i, a) in forms.iter().enumerate() {
        for b in &forms[i + 1..] {
            assert_ne!(a, b, "isolated, initial, medial and final beh: {forms:?}");
        }
    }
    assert_eq!(gids(&r, "بب"), [init, fina], "two letters join");
    let spaced: Vec<Piece> = r.pieces("ب ب", false).map(|(.., p)| p).collect();
    let face = |p: &Piece| match *p {
        Piece::Shaped { face, .. } => face,
        _ => panic!("{p:?} unshaped"),
    };
    let lone = Piece::Shaped {
        face: face(&spaced[0]),
        gid: beh,
    };
    assert_eq!(spaced, [lone, Piece::Char(' '), lone], "a space parts them");
    assert_eq!(
        gids(&r, "ب\u{200c}ب"),
        [beh, beh],
        "a non-joiner parts them"
    );
    let stretched = gids(&r, "بـب");
    assert_eq!(
        (stretched.first(), stretched.last()),
        (Some(&init), Some(&fina)),
        "a tatweel joins both sides: {stretched:?}"
    );
    assert_eq!(
        gids(&r, "ب\u{061c}ب"),
        [init, fina],
        "the letter mark leaves them joined"
    );
    assert_ne!(
        gids(&r, "هـ")[0],
        gids(&r, "ه")[0],
        "heh takes its initial form before a tatweel"
    );
}

#[test]
fn lam_alef_draws_as_one_glyph_whose_letters_share_its_width() {
    let r = tahoma();
    let word = "سلا";
    let pieces: Vec<_> = r.pieces(word, false).map(|(at, s, _)| (at, s)).collect();
    assert_eq!(pieces, [(0, "س"), (2, "لا")]);
    let caret = |at: usize| r.caret_x(word, at, 0, false, PX, 1);
    assert_eq!(caret(0), r.measure(word, false, PX));
    assert_eq!(caret(6), 0);
    let (lam, alef) = (caret(2) - caret(4), caret(4) - caret(6));
    assert!(
        lam > 0 && alef > 0,
        "a caret between lam and alef stands inside the ligature"
    );
    assert!(
        (lam - alef).abs() <= 1,
        "each letter half its width: {lam}, {alef}"
    );
    assert_eq!(
        index_at(&r, word, caret(4), PX),
        4,
        "a click there lands between them"
    );
    assert_eq!(
        r.selection_boxes(word, 2..4, false, PX),
        [(2..4, caret(4), caret(2))],
        "lam alone lights its half"
    );
    assert_eq!(
        r.selection_boxes(word, 4..6, false, PX),
        [(4..6, 0, caret(4))]
    );
    let places = crate::access::places(&r, word, false, PX);
    assert_eq!(
        places[1..],
        [(caret(4) as f32, lam as f32), (0.0, alef as f32)],
        "a reader gets each letter's own box"
    );
}

#[test]
fn a_highlight_of_lam_alone_keeps_alefs_half_unlit() {
    let r = tahoma();
    let word = "سلا";
    let caret = |at: usize| r.caret_x(word, at, 0, false, PX, 1);
    let line = Rect::new(0, 0, 60, 16);
    let hl = Rect::new(caret(4), 0, caret(2) - caret(4), 16);
    for s in [1, 2] {
        let h = r.highlight(hl, word, 2..4, 0, line, false, PX, s);
        assert_eq!(h.dev, hl.scaled(s), "no reach past the box at scale {s}");
    }
}

#[test]
fn carets_in_a_joined_word_step_right_to_left_by_its_glyphs() {
    use unicode_segmentation::UnicodeSegmentation;
    let r = tahoma();
    for word in ["بيت", "عليكم", "سَبب", "می\u{200c}خواهم"] {
        let ends = word.grapheme_indices(true).map(|(i, g)| i + g.len());
        let at: Vec<usize> = std::iter::once(0).chain(ends).collect();
        let xs: Vec<i32> = at.iter().map(|&i| r.pen_at(word, i, false, PX)).collect();
        assert!(xs.is_sorted_by(|a, b| a > b), "{word}: {xs:?}");
        assert_eq!(
            xs[0],
            r.measure(word, false, PX),
            "{word} starts on its right"
        );
        assert_eq!(*xs.last().unwrap(), 0, "{word} ends on its left");
    }
}

#[test]
fn a_field_scrolled_into_a_word_draws_it_joined() {
    use crate::textedit::field_pen;
    let r = tahoma();
    let s = "سلام عليكم";
    for (first, _) in s.char_indices() {
        let x = field_pen(&r, s, first, PX);
        let before = (r.pieces(s, false))
            .take_while(|(at, ..)| *at < first)
            .map(|(_, _, p)| r.piece_advance(p, false, PX));
        assert_eq!(x, -before.sum::<i32>(), "scrolled to byte {first}");
    }
}

#[test]
fn a_non_joiner_between_two_letters_keeps_them_in_order() {
    let r = tahoma();
    // Beh 0..2, the non-joiner 2..5, teh 5..7.
    let drawn: Vec<(usize, &str)> = (r.drawn("ب\u{200c}ت", false).iter())
        .map(|d| (d.at, d.text))
        .collect();
    assert_eq!(drawn, [(5, "ت"), (0, "ب\u{200c}")], "teh draws left of beh");
}

#[test]
fn a_letter_no_face_has_leaves_its_whole_run_unshaped() {
    let r = tahoma();
    let word = "ببب\u{08a0}ببب";
    assert!(
        (r.pieces(word, false)).all(|(.., p)| matches!(p, Piece::Char(_))),
        "no half of the word joins"
    );
}

#[test]
fn an_arabic_label_cut_with_dots_fits_its_width() {
    let r = tahoma();
    let (name, file) = ("سلام عليكم يا صديقي", "سلام عليكم يا صديقي.txt");
    for w in 0..=r.measure(file, false, PX) {
        let cut = r.ellipsize(name, w, false, PX);
        assert!(
            r.pinned(cut.lang).measure(&cut.text, false, PX) <= w,
            "{cut:?} fits {w} px"
        );
        let cut = r.ellipsize_keeping(file, 4, w, false, PX);
        assert!(
            r.pinned(cut.lang).measure(&cut.text, false, PX) <= w,
            "{cut:?} fits {w} px"
        );
    }
}

#[test]
fn a_letter_shaped_to_two_glyphs_draws_them_right_to_left_and_measures_in_order() {
    let r = tahoma();
    let word = "بب";
    let (slot, glyphs) = r.shaped(word, false).expect("beh shapes");
    let [(_, first), (_, second)] = glyphs[..] else {
        panic!("two glyphs")
    };
    let further = gids(&r, "ا")[0];
    let split = vec![(0, first), (0, further), (2, second)];
    r.shapers.borrow_mut().remember(slot, word, split.into());
    let widths = r.prefix_widths(word, false, PX);
    assert!(widths.is_sorted_by_key(|w| w.0), "{widths:?}");
    let drawn: Vec<Piece> = r.drawn(word, false).iter().map(|d| d.piece).collect();
    let shaped = |gid| Piece::Shaped { face: slot, gid };
    assert_eq!(drawn, [shaped(second), shaped(further), shaped(first)]);
}
