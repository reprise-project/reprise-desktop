use super::*;
use crate::look::classic_paint;
use crate::paint::{draw_edit, draw_edit_dropping};
use crate::textedit::Caret;
use crate::theme::{FontConfig, Theme, packed};

fn setup() -> (Theme, TextRenderer) {
    (Theme::default(), TextRenderer::load(&FontConfig::default()))
}

use crate::pins::fnv;

fn grown_button(pct: u32, d: i32, g: Glyph, pressed: bool) -> Canvas {
    let t = Theme::default().with_text_size(pct).scaled(d);
    let (w, h) = (t.metrics.caption_button_width, t.metrics.caption_button_height);
    let mut c = Canvas::new(w as u32, h as u32);
    draw_caption_button(&mut c, &t.colors, Rect::new(0, 0, w, h), g, pressed, d);
    c
}

const GLYPHS: [Glyph; 5] =
    [Glyph::Minimize, Glyph::Maximize, Glyph::Restore, Glyph::Close, Glyph::Help];

#[test]
fn a_grown_maximize_box_has_even_sides() {
    let ink = Theme::default().colors.button_text.argb();
    for pct in [150, 200] {
        let c = grown_button(pct, 1, Glyph::Maximize, false);
        let mid = c.height as i32 / 2;
        let cols: Vec<i32> = (0..c.width as i32).filter(|&x| c.get(x, mid) == ink).collect();
        let (l, r) = (cols[0], cols[cols.len() - 1]);
        let run =
            |from: i32, step: i32| (0..).take_while(|i| c.get(from + i * step, mid) == ink).count();
        assert_eq!(run(l, 1), run(r, -1), "{pct}%: left and right sides alike");
        let left = l;
        let right = c.width as i32 - 1 - r;
        assert!((left - right).abs() <= 1, "{pct}%: centred, {left} and {right}");
    }
}

#[test]
fn grown_caption_buttons_pin_at_150_and_200_percent() {
    let mut got = Vec::new();
    for pct in [150, 200] {
        for d in [1, 2] {
            for g in GLYPHS {
                for pressed in [false, true] {
                    let c = grown_button(pct, d, g, pressed);
                    let key = format!("{pct} {d} {g:?} {pressed}");
                    got.push((key, fnv(&c)));
                }
            }
        }
    }
    crate::pins::check("classic/caption_buttons_grown", &got);
}

#[test]
fn a_grown_tab_label_keeps_its_descenders() {
    let (theme, text) = setup();
    let theme = theme.with_text_size(200);
    let p = theme.paint();
    let px = theme.fonts.size_px;
    let ink_rows = |c: &Canvas| {
        let ink = theme.colors.button_text.argb();
        (0..c.height as i32).filter(|&y| (0..c.width as i32).any(|x| c.get(x, y) == ink)).count()
    };
    let mut free = Canvas::new(120, 80);
    free.fill_rect(free.bounds(), theme.colors.button_face);
    let r = Rect::new(0, 0, 120, 80);
    text.draw(&mut free, r, "gyp", false, theme.colors.button_text, Align::Center, px);
    let want = ink_rows(&free);
    let tab_h = theme.text.len(18);
    let page = Rect::new(0, tab_h + 4, 120, 30);
    for (open, r) in [(false, Rect::new(4, 4, 80, tab_h)), (true, Rect::new(2, 2, 84, tab_h + 2))] {
        let mut c = Canvas::new(120, 80);
        draw_tab(&mut c, &text, &p, r, "gyp", open, page, px);
        assert_eq!(ink_rows(&c), want, "open {open}: every row of the label shows");
    }
}

#[test]
fn screen_ring_dots_follow_the_screen_parity() {
    let ink = Color::rgb(197, 145, 90);
    let mut top = Canvas::new(300, 1);
    draw_focus_ring_screen(&mut top, Rect::new(0, 0, 300, 1), 1, ink, (599, 299));
    let dots: Vec<i32> = (0..300).filter(|&x| top.get(x, 0) == ink.argb()).collect();
    assert_eq!(dots.first(), Some(&1));
    assert_eq!(dots.last(), Some(&299));
    assert_eq!(dots.len(), 150);
    let mut right = Canvas::new(1, 300);
    draw_focus_ring_screen(&mut right, Rect::new(0, 0, 1, 300), 1, ink, (898, 299));
    assert_eq!(right.get(0, 0), ink.argb());
    assert_eq!(right.get(0, 1), 0);
    assert_eq!(right.get(0, 2), ink.argb());
    let mut big = Canvas::new(20, 2);
    draw_focus_ring_screen(&mut big, Rect::new(0, 0, 20, 2), 2, ink, (0, 1));
    assert_eq!(big.get(0, 0), ink.argb());
    assert_eq!(big.get(1, 1), ink.argb());
    assert_eq!(big.get(2, 0), 0);
}

#[test]
fn an_xor_ring_flips_each_dot_once() {
    let (bg, ink) = (Color::rgb(0x10, 0x20, 0x30), Color::rgb(0xEC, 0xE9, 0xD8));
    let mut c = Canvas::new(6, 1);
    c.fill_rect(Rect::new(0, 0, 6, 1), bg);
    draw_focus_ring_screen(&mut c, Rect::new(0, 0, 6, 1), 1, RingInk::Xor(ink), (0, 0));
    let flipped = bg.argb() ^ (ink.argb() & 0x00FF_FFFF);
    let row: Vec<u32> = (0..6).map(|x| c.get(x, 0)).collect();
    let (b, f) = (bg.argb(), flipped);
    assert_eq!(row, [b, f, b, f, b, f], "odd columns flip once, even ones keep the background");
}

#[test]
fn a_tristate_check_box_steps_from_mixed_to_off_to_on() {
    assert_eq!(CheckState::Mixed.cycled(true), CheckState::Off);
    assert_eq!(CheckState::Off.cycled(true), CheckState::On);
    assert_eq!(CheckState::On.cycled(true), CheckState::Mixed);
    assert_eq!(CheckState::On.cycled(false), CheckState::Off);
}

#[test]
fn a_bar_shorter_than_two_arrows_halves_them() {
    for thick in [16, 17] {
        for (len, arrow) in [(20, 10), (10, 5)] {
            let v = scrollbar_parts(Rect::new(3, 7, thick, len), 1, 0, 5, 20, false, 8);
            assert_eq!(v.back, Rect::new(3, 7, thick, arrow), "{thick}x{len} up");
            assert_eq!(v.forward, Rect::new(3, 7 + arrow, thick, arrow), "{thick}x{len} down");
            assert!(v.track.is_empty(), "{thick}x{len}: no track");
            assert_eq!(v.thumb, None, "{thick}x{len}: no thumb");
            let h = scrollbar_parts(Rect::new(7, 3, len, thick), 1, 0, 5, 20, true, 8);
            assert_eq!(h.back, Rect::new(7, 3, arrow, thick), "{len}x{thick} left");
            assert_eq!(h.forward, Rect::new(7 + arrow, 3, arrow, thick), "{len}x{thick} right");
            assert_eq!(h.thumb, None, "{len}x{thick}: no thumb");
        }
    }
}

#[test]
fn a_track_shorter_than_the_shortest_thumb_is_all_thumb() {
    let short = scrollbar_parts(Rect::new(0, 0, 16, 39), 1, 2, 3, 10, false, 8);
    assert_eq!(short.track, Rect::new(0, 16, 16, 7));
    assert_eq!(short.thumb, Some(short.track));
    let blue = scrollbar_parts(Rect::new(0, 0, 17, 39), 1, 2, 3, 10, false, 10);
    assert_eq!(blue.thumb, Some(Rect::new(0, 17, 17, 5)));
    let none = scrollbar_parts(Rect::new(0, 0, 17, 34), 1, 2, 3, 10, false, 10);
    assert!(none.track.is_empty());
    assert_eq!(none.thumb, None);
}

#[test]
fn scrollbar_splits_the_track_into_thumb_and_page_areas() {
    let sb = Rect::new(277, 259, 16, 109);
    let p = scrollbar_parts(sb, 1, 0, 6, 20, false, 8);
    assert_eq!(p.back, Rect::new(277, 259, 16, 16));
    assert_eq!(p.forward, Rect::new(277, 352, 16, 16));
    assert_eq!(p.track, Rect::new(277, 275, 16, 77));
    assert_eq!(p.thumb, Some(Rect::new(277, 275, 16, 23)));
    assert_eq!(scrollbar_hit(&p, 285, 262, false), Some(ScrollHit::Back));
    assert_eq!(scrollbar_hit(&p, 285, 360, false), Some(ScrollHit::Forward));
    assert_eq!(scrollbar_hit(&p, 285, 280, false), Some(ScrollHit::Thumb));
    assert_eq!(scrollbar_hit(&p, 285, 320, false), Some(ScrollHit::PageForward));
    assert_eq!(scrollbar_hit(&p, 200, 320, false), None);
    let end = scrollbar_parts(sb, 1, 14, 6, 20, false, 8);
    assert_eq!(end.thumb, Some(Rect::new(277, 329, 16, 23)));
    assert_eq!(scrollbar_hit(&end, 285, 280, false), Some(ScrollHit::PageBack));
    assert_eq!(scrollbar_pos_at(&p, 275, 6, 20, false), 0);
    assert_eq!(scrollbar_pos_at(&p, 329, 6, 20, false), 14);
    assert_eq!(scrollbar_pos_at(&p, 500, 6, 20, false), 14);
    assert_eq!(scrollbar_pos_at(&p, 302, 6, 20, false), 7);
    let all = scrollbar_parts(sb, 1, 0, 9, 9, false, 8);
    assert_eq!(all.thumb, None);
    assert_eq!(scrollbar_hit(&all, 285, 320, false), None);
}

#[test]
fn a_long_value_scrolls_to_keep_the_caret_in_the_field() {
    let (theme, text) = setup();
    crate::pins::fonts();
    let px = theme.fonts.size_px;
    let mut e = TextEdit::new("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", false);
    e.set_selection(e.text().len(), e.text().len());
    let first = edit_first_visible(&text, &e, 40, px, 0);
    assert!(first > 0, "the view scrolled off the left");
    assert!(text.measure(&e.text()[first..e.caret()], false, px) <= 40);
    e.set_selection(0, 0);
    assert_eq!(edit_first_visible(&text, &e, 40, px, first), 0);
}

#[test]
fn a_visible_caret_does_not_move_the_view() {
    let (theme, text) = setup();
    crate::pins::fonts();
    let px = theme.fonts.size_px;
    let mut e = TextEdit::new("abcdef", false);
    e.set_selection(3, 3);
    assert_eq!(edit_first_visible(&text, &e, 200, px, 0), 0);
}

#[test]
fn a_scrolled_field_paints_nothing_past_its_right_edge() {
    let (theme, text) = setup();
    crate::pins::fonts();
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    let mut c = Canvas::new(120, 40);
    c.fill_rect(c.bounds(), cs.button_face);
    let inner = Rect::new(10, 10, 40, 13);
    let mut e = TextEdit::new("wwwwwwwwwwwwwwwwwwwwwwwwwwww", false);
    e.set_selection(e.text().len(), e.text().len());
    let first = edit_first_visible(&text, &e, inner.width, px, 0);
    draw_edit(&mut c, &text, &e, inner, px, &classic_paint(cs, 1), Caret::Unfocused, first);
    for x in inner.right()..120 {
        for y in inner.y..inner.bottom() {
            assert_eq!(c.get(x, y), cs.button_face.argb(), "ink at {x},{y}");
        }
    }
}

#[test]
fn a_preedit_draws_underlined_at_the_caret_and_the_spot_leaves_it_out() {
    let (theme, text) = setup();
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    let inner = Rect::new(10, 10, 120, 15);
    let mut e = TextEdit::new("nima", false);
    e.place(2, false);
    let mut c = Canvas::new(150, 40);
    c.fill_rect(c.bounds(), cs.window);
    c.set_preedit(crate::textedit::Preedit::new("hao".into(), 2, 2));
    draw_edit(&mut c, &text, &e, inner, px, &classic_paint(cs, 1), Caret::Shown, 0);
    let x0 = inner.x + text.measure("ni", false, px);
    let x1 = x0 + text.measure("hao", false, px);
    let ul = text.baseline(inner, false, px).unwrap() + 1;
    let ink = cs.button_text.argb();
    let caret_x = inner.x + text.measure("niha", false, px);
    assert!((x0..x1).all(|x| c.get(x, ul) == ink), "underline under hao, the caret leaving it");
    assert_ne!(c.get(x0 - 1, ul), ink, "not under ni");
    assert_ne!(c.get(x1, ul), ink, "not under ma");
    let spot = c.take_spot().expect("a focused field reports");
    assert_eq!(spot.caret, Rect::new(caret_x, 10, 1, 13));
    assert_eq!(spot.field, inner);
    let sur = spot.surrounding.expect("plain text");
    assert_eq!((sur.text.as_str(), sur.cursor, sur.anchor), ("nima", 2, 2));
    let mut off = Canvas::new(150, 40);
    off.set_preedit(crate::textedit::Preedit::new("hao".into(), 2, 2));
    draw_edit(&mut off, &text, &e, inner, px, &classic_paint(cs, 1), Caret::Unfocused, 0);
    assert_eq!(off.take_spot(), None);
    let mut plain = Canvas::new(150, 40);
    draw_edit(&mut plain, &text, &e, inner, px, &classic_paint(cs, 1), Caret::Unfocused, 0);
    assert_eq!(off.pixels, plain.pixels);
}

#[test]
fn a_preedit_range_draws_only_underlined_with_the_caret_at_its_end() {
    let (theme, text) = setup();
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    let inner = Rect::new(10, 10, 120, 15);
    let mut e = TextEdit::new("nima", false);
    e.place(2, false);
    let mut c = Canvas::new(150, 40);
    c.fill_rect(c.bounds(), cs.window);
    c.set_preedit(crate::textedit::Preedit::new("hao".into(), 1, 3));
    draw_edit(&mut c, &text, &e, inner, px, &classic_paint(cs, 1), Caret::Shown, 0);
    let x0 = inner.x + text.measure("ni", false, px);
    let x1 = inner.x + text.measure("nihao", false, px);
    let hl = cs.hilight.argb();
    assert!(c.pixels.iter().all(|&p| p != hl), "nothing on hilight");
    let ul = text.baseline(inner, false, px).unwrap() + 1;
    let ink = cs.button_text.argb();
    assert!((x0..x1).all(|x| c.get(x, ul) == ink), "underline under hao");
    let row = text.line(inner, false, px).unwrap().0;
    assert!((x1 - 1..=x1).any(|x| c.get(x, row) == ink), "the caret bar after hao");
    let spot = c.take_spot().expect("a focused field reports");
    assert_eq!(spot.caret.x, x1);
}

#[test]
fn the_caret_covers_13_rows_from_the_text_area_s_top_and_a_selection_two_more_that_fit() {
    let (theme, text) = setup();
    crate::pins::fonts();
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    for h in [14, 15] {
        let inner = Rect::new(10, 10, 100, h);
        let mut e = TextEdit::new("   hello", false);
        e.set_selection(0, 2);
        let mut c = Canvas::new(130, 40);
        c.fill_rect(c.bounds(), cs.window);
        draw_edit(&mut c, &text, &e, inner, px, &classic_paint(cs, 1), Caret::Shown, 0);
        let lit = |x: i32, color: Color| -> Vec<i32> {
            (0..40).filter(|&y| c.get(x, y) == color.argb()).collect()
        };
        let under: Vec<i32> = (10..10 + h).collect();
        assert_eq!(lit(inner.x + 1, cs.hilight), under, "{h}-row area: selection");
        let caret_x = inner.x + text.measure("  ", false, px);
        let rows: Vec<i32> = (10..23).collect();
        assert_eq!(lit(caret_x, cs.button_text), rows, "{h}-row area: caret");
    }
}

#[test]
fn a_hidden_caret_still_reports_its_spot() {
    let (theme, text) = setup();
    let px = theme.fonts.size_px;
    let e = TextEdit::new("abc", false);
    let inner = Rect::new(0, 0, 60, 15);
    let mut shown = Canvas::new(60, 15);
    draw_edit(&mut shown, &text, &e, inner, px, &classic_paint(&theme.colors, 1), Caret::Shown, 0);
    let mut hidden = Canvas::new(60, 15);
    draw_edit(
        &mut hidden,
        &text,
        &e,
        inner,
        px,
        &classic_paint(&theme.colors, 1),
        Caret::Hidden,
        0,
    );
    assert_ne!(shown.pixels, hidden.pixels);
    assert_eq!(shown.take_spot(), hidden.take_spot());
}

#[test]
fn a_scrolled_multibyte_value_stays_on_char_boundaries() {
    let (theme, text) = setup();
    crate::pins::fonts();
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    // Accents and punctuation of 2 and 3 bytes, so `first` lands inside a multi-byte run.
    let mut e = TextEdit::new("áéíóú€…‰€…‰€áéíóú".repeat(4), false);
    e.set_selection(e.text().len(), e.text().len());
    let first = edit_first_visible(&text, &e, 40, px, 0);
    assert!(e.text().is_char_boundary(first), "first ({first}) split a multi-byte character");
    assert!(first > 0, "the view scrolled off the left");
    let _visible = &e.text()[first..];
    let mut c = Canvas::new(60, 40);
    let inner = Rect::new(10, 10, 40, 13);
    draw_edit(&mut c, &text, &e, inner, px, &classic_paint(cs, 1), Caret::Unfocused, first);
    e.set_selection(0, 0);
    let home = edit_first_visible(&text, &e, 40, px, first);
    assert_eq!(home, 0);
    let _visible = &e.text()[home..];
}

#[test]
fn the_caret_stands_off_a_stem_on_its_pen() {
    // The A's foot inks the pen's column, so the caret stands in the free column left of it.
    let (theme, text) = setup();
    crate::pins::fonts();
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    let inner = Rect::new(10, 10, 60, 15);
    let mut e = TextEdit::new("AVA", false);
    e.set_selection(0, 0);
    let draw = |caret| {
        let mut c = Canvas::new(80, 35);
        c.fill_rect(c.bounds(), cs.window);
        draw_edit(&mut c, &text, &e, inner, px, &classic_paint(cs, 1), caret, 0);
        c
    };
    let (off, on) = (draw(Caret::Hidden), draw(Caret::Shown));
    let (top, h) = text.line(inner, false, px).unwrap();
    let (ink, paper) = (cs.button_text.argb(), cs.window.argb());
    let stem: Vec<i32> = (top..top + h).filter(|&y| off.get(inner.x, y) == ink).collect();
    assert!(!stem.is_empty(), "the A's foot sits in the pen's column");
    for y in top..top + h {
        assert_eq!(off.get(inner.x - 1, y), paper, "nothing inks left of the pen");
        assert_eq!(on.get(inner.x - 1, y), ink, "caret row {y}");
    }
    for y in 0..35 {
        for x in 0..80 {
            if x != inner.x - 1 || !(top..top + h).contains(&y) {
                assert_eq!(on.get(x, y), off.get(x, y), "({x}, {y}) off the caret");
            }
        }
    }
}

#[test]
fn the_drop_point_stands_off_a_stem_on_its_pen() {
    let (theme, text) = setup();
    crate::pins::fonts();
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    let p = classic_paint(cs, 1);
    let inner = Rect::new(10, 10, 60, 15);
    let e = TextEdit::new("AVA", false);
    let mut off = Canvas::new(80, 35);
    off.fill_rect(off.bounds(), cs.window);
    draw_edit(&mut off, &text, &e, inner, px, &p, Caret::Hidden, 0);
    let mut on = Canvas::new(80, 35);
    on.fill_rect(on.bounds(), cs.window);
    draw_edit_dropping(&mut on, &text, &e, inner, px, &p, Caret::Shown, 0, Some(0));
    let (top, h) = text.line(inner, false, px).unwrap();
    assert_eq!(
        crate::paint::inverted_bar(&off, &on, cs.window.argb()),
        (Rect::new(inner.x - 1, top, 1, h), false),
        "the bar is the column left of the pen, off the A's foot"
    );
}

#[test]
fn a_fields_first_glyph_at_scale_2_draws_where_it_draws_with_a_char_before_it() {
    // The 1 px inside the frame is room for ink, so a glyph moves by whole advances.
    crate::pins::fonts();
    let cs = &Theme::default().colors;
    let mut moved = Vec::new();
    for (family, antialias) in
        ["Tahoma", "DejaVu Sans"].into_iter().flat_map(|f| [(f, false), (f, true)])
    {
        let text = TextRenderer::load(&FontConfig {
            family: vec![family.into()],
            antialias,
            ..FontConfig::default()
        });
        for px in [11, 13] {
            let space = text.measure(" ", false, px);
            for ch in ('!'..='~').filter(char::is_ascii_graphic) {
                let draw = |lead: &str, x: i32| {
                    let mut c = Canvas::with_scale(150, 40, 2);
                    c.fill_rect(c.bounds(), cs.window);
                    let e = TextEdit::new(format!("{lead}{ch}"), false);
                    let inner = Rect::new(x, 10, 130 - x, 17);
                    let paint = classic_paint(cs, 1);
                    draw_edit(&mut c, &text, &e, inner, px, &paint, Caret::Hidden, 0);
                    c.pixels
                };
                if draw("", 20) != draw(" ", 20 - space) {
                    moved.push(format!("{family} aa {antialias} {px} px: {ch:?}"));
                }
            }
        }
    }
    assert!(moved.is_empty(), "{}", moved.join("\n"));
}

#[test]
fn a_field_selection_holds_its_descenders_in_the_highlight() {
    crate::pins::fonts();
    let cs = &Theme::default().colors;
    let mut faults = Vec::new();
    for family in ["Tahoma", "DejaVu Sans"] {
        let text = TextRenderer::load(&FontConfig {
            family: vec![family.into()],
            antialias: false,
            ..FontConfig::default()
        });
        let cut_in = |height, px| {
            let r = Rect::new(0, 0, 1, height);
            let odd = (text.line_box(r, false, px).height - height) % 2;
            odd == 0 && text.ink_past(r, "gjpqy", false, px, 1).1 > 0
        };
        for (px, low) in [(11, false), (13, false), (11, true), (13, true)] {
            // The highest field that cuts the tails and centres the line, else one that holds it.
            let height = if low { (1..17).rfind(|&h| cut_in(h, px)).unwrap() } else { 17 };
            let inner = Rect::new(10, 10, 120, height);
            let lent = i32::from(low);
            let room = Rect::new(inner.x - 1, inner.y - lent, 121, height + 2 * lent);
            for s in [1, 2] {
                let draw = |t: &str, sel: std::ops::Range<usize>| {
                    let mut e = TextEdit::new(t, false);
                    e.set_selection(sel.start, sel.end);
                    let mut c = Canvas::with_scale(150, 40, s);
                    c.fill_rect(c.bounds(), cs.window);
                    let paint = classic_paint(cs, 1);
                    draw_edit(&mut c, &text, &e, inner, px, &paint, Caret::Hidden, 0);
                    c.pixels
                };
                for (t, sel) in crate::paint::descender_cases() {
                    let (plain, selected) = (draw(t, 0..0), draw(t, sel.clone()));
                    let (off, unlit, merged) = crate::paint::off_highlight(
                        &text,
                        px,
                        (150, 40),
                        (t, sel.clone()),
                        (inner.x, room),
                        s,
                        (&plain, &selected),
                        (cs.hilight, cs.hilight_text),
                    );
                    if off + unlit + merged > 0 {
                        faults.push(format!(
                            "{family} {px} px in {height} @{s} \"{t}\" {sel:?}: {off} px changed \
                             off the highlight, {unlit} selected px not lit, {merged} lit px \
                             beside lit background"
                        ));
                    }
                }
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[test]
fn a_selected_descender_field_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let cs = &Theme::default().colors;
    let inner = Rect::new(4, 4, 80, 17);
    let mut got = Vec::new();
    for family in ["Tahoma", "DejaVu Sans"] {
        let text = TextRenderer::load(&FontConfig {
            family: vec![family.into()],
            antialias: false,
            ..FontConfig::default()
        });
        for s in [1, 2] {
            let mut e = TextEdit::new("jog gypsy|", false);
            e.set_selection(1, 9);
            let mut c = Canvas::with_scale(88, 25, s);
            c.fill_rect(c.bounds(), cs.window);
            let paint = classic_paint(cs, 1);
            draw_edit(&mut c, &text, &e, inner, 11, &paint, Caret::Shown, 0);
            got.push((format!("{family} @{s}"), crate::pins::fnv(&c)));
        }
    }
    crate::pins::check("controls/edit_selected_descenders", &got);
}

#[test]
fn a_caret_beside_glyphs_leaves_their_ink_as_it_was() {
    crate::pins::fonts();
    let cs = &Theme::default().colors;
    let inner = Rect::new(10, 10, 120, 17);
    let room = Rect::new(inner.x - 1, inner.y, inner.width + 1, inner.height);
    let mut faults = Vec::new();
    for family in ["Tahoma", "DejaVu Sans"] {
        let text = TextRenderer::load(&FontConfig {
            family: vec![family.into()],
            antialias: false,
            ..FontConfig::default()
        });
        for px in [11, 13] {
            for s in [1, 2] {
                let draw = |t: &str, (anchor, at): (usize, usize), caret| {
                    let mut e = TextEdit::new(t, false);
                    e.set_selection(anchor, at);
                    let mut c = Canvas::with_scale(150, 40, s);
                    c.fill_rect(c.bounds(), cs.window);
                    let paint = classic_paint(cs, 1);
                    draw_edit(&mut c, &text, &e, inner, px, &paint, caret, 0);
                    c.pixels
                };
                for t in crate::paint::CARET_CASES {
                    let ends: Vec<usize> =
                        (0..=t.len()).filter(|&i| t.is_char_boundary(i)).collect();
                    let carets = ends
                        .iter()
                        .map(|&i| (i, i))
                        .chain(ends.windows(2).flat_map(|w| [(w[0], w[1]), (w[1], w[0])]));
                    for (anchor, at) in carets {
                        let off = draw(t, (anchor, at), Caret::Hidden);
                        let on = draw(t, (anchor, at), Caret::Shown);
                        let (flipped, faint) = crate::paint::caret_marks(
                            &text,
                            px,
                            (150, 40),
                            t,
                            (inner.x, room),
                            s,
                            (&off, &on),
                            cs.hilight_text,
                        );
                        if flipped + faint > 0 {
                            faults.push(format!(
                                "{family} {px} px @{s} \"{t}\" {anchor}..{at}: {flipped} ink px \
                                 flipped, {faint} caret px faint beside lit ink"
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(faults.is_empty(), "{} faults\n{}", faults.len(), faults.join("\n"));
}

/// A drop button 16 x `h` grown for text size `pct` at scale `d`, and its arrow's ink size in
/// device px.
fn drop_button(pct: u32, d: i32, h: i32) -> (Canvas, (i32, i32)) {
    let t = Theme::default().with_text_size(pct).scaled(d);
    let p = t.paint();
    let k = p.small_k();
    let r = Rect::new(0, 0, 16 * k * d, h * d);
    let mut c = Canvas::new(r.width as u32, r.height as u32);
    let idle = crate::pointer::Interaction::Idle;
    crate::look::widgets::draw_combo_drop(&mut c, &p, r, true, idle, true);
    let ink = t.colors.button_text.argb();
    let (mut lo, mut hi) = ((i32::MAX, i32::MAX), (i32::MIN, i32::MIN));
    for y in 1..r.height - 2 * d {
        for x in 2 * d..r.width - 2 * d {
            if c.pixels[(y * r.width + x) as usize] == ink {
                (lo, hi) = ((lo.0.min(x), lo.1.min(y)), (hi.0.max(x), hi.1.max(y)));
            }
        }
    }
    (c, (hi.0 - lo.0 + 1, hi.1 - lo.1 + 1))
}

#[test]
fn the_drop_arrow_grows_with_the_text_as_far_as_the_button_holds_it() {
    assert_eq!(drop_button(100, 1, 17).1, (7, 4), "100%");
    assert_eq!(drop_button(125, 1, 20).1, (9, 5), "125%");
    assert_eq!(drop_button(150, 1, 23).1, (9, 5), "150%: a unit clear inside the face");
    assert_eq!(drop_button(200, 1, 34).1, (14, 8), "200%: twice the 100% arrow");
    assert_eq!(drop_button(150, 2, 23).1, (18, 10), "150% at scale 2");
}

#[test]
fn grown_drop_buttons_pin() {
    let mut got = Vec::new();
    for (pct, h) in [(125, 20), (150, 23), (175, 27)] {
        for d in [1, 2] {
            got.push((format!("{pct} {d}"), fnv(&drop_button(pct, d, h).0)));
        }
    }
    crate::pins::check("classic/drop_buttons_grown", &got);
}

#[test]
fn a_scrolled_field_s_text_starts_where_its_line_lays_out_the_hidden_part() {
    let text = TextRenderer::cjk_stub(9, 12);
    let e = TextEdit::new("漢字の", false);
    let mut t = access::Tree::window("Run", (200, 40));
    let r = Rect::new(10, 10, 100, 21);
    access_edit(&e, 3, r, true, &text, 11, &mut t, access::ROOT, "field");
    let x0 = (t.nodes())
        .filter(|(_, n)| n.role() == accesskit::Role::TextRun)
        .filter_map(|(_, n)| n.bounds().map(|b| b.x0))
        .fold(f64::MAX, f64::min);
    assert_eq!(x0, f64::from(r.inset(FIELD_PAD).x - 12), "漢 drawn 12 px wide");
}

#[test]
fn a_secret_field_reads_out_its_bullets() {
    let mut e = TextEdit::secret();
    e.paste("abc", &[]);
    for shown in [false, true] {
        e.set_shown(shown);
        let mut t = access::Tree::window("Run", (200, 40));
        let r = Rect::new(10, 10, 100, 21);
        let text = TextRenderer::cjk_stub(9, 12);
        let id = access_edit(&e, 0, r, true, &text, 11, &mut t, access::ROOT, "field");
        assert_eq!(t.get(id).unwrap().role(), Role::PasswordInput);
        let read: String = (t.nodes())
            .filter(|(_, n)| n.role() == Role::TextRun)
            .filter_map(|(_, n)| n.value())
            .collect();
        assert_eq!(read, crate::textedit::mask::BULLET.repeat(3), "shown: {shown}");
    }
}

#[test]
fn dark_high_contrast_menus_popups_buttons_and_fields_show_all_four_edges() {
    use crate::controls::menu::{MenuItem, MenuLayout, draw_menu};
    use crate::flyout::{Backdrop, draw_panel};
    let text = TextRenderer::load(&FontConfig::default());
    let sides = |c: &Canvas, r: Rect, ground: Color| -> [bool; 4] {
        let (mx, my) = (r.x + r.width / 2, r.y + r.height / 2);
        let off = |x: i32, y: i32| c.get(x, y) != ground.argb();
        [
            off(r.x, my) || off(r.x + 1, my),
            off(mx, r.y) || off(mx, r.y + 1),
            off(r.right() - 1, my) || off(r.right() - 2, my),
            off(mx, r.bottom() - 1) || off(mx, r.bottom() - 2),
        ]
    };
    for name in ["High Contrast #1", "High Contrast #2", "High Contrast Black"] {
        let theme = Theme { colors: crate::schemes::scheme(name).unwrap(), ..Theme::default() };
        let cs = &theme.colors;
        let ground = cs.background;
        assert_eq!(ground, cs.button_face, "{name}: the face is the ground");
        let p = classic_paint(cs, 1);
        let px = theme.fonts.size_px;
        let r = Rect::new(4, 4, BUTTON_W, BUTTON_H);
        let fresh = || {
            let mut c = Canvas::new(100, 40);
            c.fill_rect(c.bounds(), ground);
            c
        };
        let mut button = fresh();
        draw_button(&mut button, &text, &p, r, "OK", false, false, true, false, px);
        let mut field = fresh();
        draw_sunken_field(&mut field, &p, r, cs.window);
        let mut drop = fresh();
        let d = Rect::new(4, 4, 16, 16);
        draw_drop_button(&mut drop, &p, d, true, 4);
        let items = vec![MenuItem::entry("Accessories")];
        let l = MenuLayout::compute(&theme.metrics, &items);
        let mut menu = Canvas::new(l.width as u32, l.height as u32);
        draw_menu(&mut menu, &theme, &text, &l, &items, None, "", false);
        let mut popup = fresh();
        let all = Rect::new(4, 4, 80, 30);
        draw_panel(&theme, &mut popup, all, cs.menu, Backdrop::None);
        for (part, c, r) in [
            ("button", &button, r),
            ("field", &field, r),
            ("drop button", &drop, d),
            ("menu", &menu, menu.bounds()),
            ("popup", &popup, all),
        ] {
            assert_eq!(
                sides(c, r, ground),
                [true; 4],
                "{name} {part}: left, top, right and bottom edges show"
            );
        }
    }
}

/// The sides of `r` on `c` whose two outer pixels at the middle both show `face`.
fn faceless_sides(c: &Canvas, r: Rect, face: Color) -> Vec<&'static str> {
    let (mx, my) = (r.x + r.width / 2, r.y + r.height / 2);
    [
        ("top", (mx, r.y), (0, 1)),
        ("bottom", (mx, r.bottom() - 1), (0, -1)),
        ("left", (r.x, my), (1, 0)),
        ("right", (r.right() - 1, my), (-1, 0)),
    ]
    .into_iter()
    .filter(|&(_, (x, y), (dx, dy))| (0..2).all(|i| c.get(x + i * dx, y + i * dy) == face.argb()))
    .map(|(side, ..)| side)
    .collect()
}

#[test]
fn thin_edges_show_all_four_sides_on_the_face_in_every_scheme() {
    let mut flat = Vec::new();
    for (name, cs) in crate::schemes::SCHEMES {
        for style in [EdgeStyle::ThinRaised, EdgeStyle::ThinSunken] {
            let mut c = Canvas::new(12, 12);
            c.fill_rect(c.bounds(), cs.button_face);
            c.edge_t(c.bounds(), style, cs, 1);
            let missing = faceless_sides(&c, c.bounds(), cs.button_face);
            if !missing.is_empty() {
                flat.push(format!("{name} {style:?}: {missing:?}"));
            }
        }
    }
    assert!(flat.is_empty(), "every side differs from the face: {flat:#?}");
}

#[test]
fn a_held_button_shows_all_four_sides_on_the_face_in_every_scheme() {
    let text = TextRenderer::load(&FontConfig::default());
    let r = Rect::new(0, 0, BUTTON_W, BUTTON_H);
    let mut flat = Vec::new();
    for (name, cs) in crate::schemes::SCHEMES {
        for default in [false, true] {
            let mut c = Canvas::new(BUTTON_W as u32, BUTTON_H as u32);
            draw_button(
                &mut c,
                &text,
                &classic_paint(cs, 1),
                r,
                "",
                default,
                true,
                true,
                false,
                11,
            );
            let missing = faceless_sides(&c, r, cs.button_face);
            if !missing.is_empty() {
                flat.push(format!("{name} default {default}: {missing:?}"));
            }
        }
    }
    assert!(flat.is_empty(), "every side differs from the face: {flat:#?}");
}

#[test]
fn greyed_text_and_arrows_are_solid_grey_text_on_a_dark_or_white_face_and_else_etched() {
    let text = TextRenderer::load(&FontConfig::default());
    let glass_dark = crate::interfaces::theme_with(
        crate::interface::Interface::Glass,
        Default::default(),
        true,
        &Default::default(),
    )
    .colors;
    let schemes = (crate::schemes::SCHEMES.iter().map(|(n, cs)| (*n, cs.clone())))
        .chain([("Glass dark", glass_dark)]);
    for (name, cs) in schemes {
        let p = classic_paint(&cs, 1);
        let on_face = |draw: &dyn Fn(&mut Canvas)| {
            let mut c = Canvas::new(80, 20);
            c.fill_rect(c.bounds(), cs.button_face);
            draw(&mut c);
            c
        };
        let label = on_face(&|c| {
            let r = Rect::new(2, 2, 76, 16);
            draw_disabled_label(c, &text, &p, r, "Dark hours:", Align::Left, 11);
        });
        let glyphs = [
            on_face(&|c| draw_arrow_button(c, &p, Rect::new(2, 2, 16, 16), Arrow::Down, false)),
            on_face(&|c| {
                draw_spin_buttons(c, &p, Rect::new(2, 2, 15, 9), Rect::new(2, 11, 15, 9), false)
            }),
            on_face(&|c| draw_checkbox_disabled(c, &p, Rect::new(2, 2, 13, 13), true)),
        ];
        let has = |c: &Canvas, ink: Color| c.pixels.contains(&ink.argb());
        let dark_face = cs.button_face.luminance() <= DARK_FACE;
        assert_eq!(dark_face, cs.is_dark(), "{name}: a dark scheme has a dark face");
        let (ink, etch) = match dark_face || crate::schemes::is_high_contrast(&cs) {
            true => (cs.gray_text, None),
            false => (cs.button_shadow, Some(cs.button_hilight)),
        };
        assert!(has(&label, ink), "{name}: the label is inked in {ink:?}");
        for (i, c) in glyphs.iter().enumerate() {
            assert!(has(c, ink), "{name}: glyph {i} is inked in {ink:?}");
        }
        match etch {
            Some(hi) if hi != cs.button_face => {
                assert!(has(&label, hi), "{name}: the label is etched")
            }
            None if ![cs.gray_text, cs.button_face].contains(&cs.button_hilight) => {
                assert!(!has(&label, cs.button_hilight), "{name}: the label carries no etch")
            }
            Some(_) | None => {}
        }
    }
}

/// The sides of `r` whose first `depth` pixels in at the middle all show `face`.
fn sides_lost_in(
    c: &Canvas,
    r: Rect,
    face: Color,
    depth: i32,
    sides: &[&'static str],
) -> Vec<&'static str> {
    let (mx, my) = (r.x + r.width / 2, r.y + r.height / 2);
    [
        ("top", (mx, r.y), (0, 1)),
        ("bottom", (mx, r.bottom() - 1), (0, -1)),
        ("left", (r.x, my), (1, 0)),
        ("right", (r.right() - 1, my), (-1, 0)),
    ]
    .into_iter()
    .filter(|(side, ..)| sides.contains(side))
    .filter(|&(_, (x, y), (dx, dy))| {
        (0..depth).all(|i| c.get(x + i * dx, y + i * dy) == face.argb())
    })
    .map(|(side, ..)| side)
    .collect()
}

/// Name, rect, and the sides of it that must show.
type Sides = (&'static str, Rect, &'static [&'static str]);

/// Every Classic control with an edge, drawn on the face, with the sides that must show.
fn high_contrast_sheet(cs: &ColorScheme, text: &TextRenderer, s: i32) -> (Canvas, Vec<Sides>) {
    const ALL: &[&str] = &["top", "bottom", "left", "right"];
    let p = classic_paint(cs, s);
    let mut c = Canvas::new(300 * s as u32, 140 * s as u32);
    c.fill_rect(c.bounds(), cs.button_face);
    let at = |x: i32, y: i32, w: i32, h: i32| Rect::new(x * s, y * s, w * s, h * s);
    let check = at(4, 4, 13, 13);
    draw_checkbox_state(&mut c, &p, check, CheckState::Off);
    let greyed = at(24, 4, 13, 13);
    draw_checkbox_disabled(&mut c, &p, greyed, true);
    let radio = at(180 + BUTTON_W, 4, RADIO, RADIO);
    draw_radio(&mut c, &p, radio, false);
    let greyed_radio = at(198 + BUTTON_W, 4, RADIO, RADIO);
    draw_radio_disabled(&mut c, &p, greyed_radio, true);
    let field = at(44, 4, 80, 21);
    draw_sunken_field(&mut c, &p, field, cs.window);
    let drop = at(130, 4, 16, 17);
    draw_drop_button(&mut c, &p, drop, true, 4);
    let button = at(152, 4, BUTTON_W, BUTTON_H);
    draw_button(&mut c, text, &p, button, "", false, false, true, false, 11);
    let group = at(4, 34, 100, 40);
    draw_group_box(&mut c, text, &p, group, group, "", true, 11);
    let page = at(110, 34, 80, 40);
    draw_page(&mut c, &p, page);
    let bar = at(200, 34, 16, 100);
    draw_scrollbar(&mut c, &p, bar, 0, 10, 30);
    let thumb_min = p.small_k() * p.look.controls_at_100().thumb_min;
    let thumb = scrollbar_parts(bar, s, 0, 10, 30, false, thumb_min).thumb.expect("a thumb");
    let track = crate::trackbar::layout(&crate::trackbar::TrackBar::new(9, 10), 4, 90, 120, 1);
    super::super::trackbar::draw(&mut c, &p, &track, true, false);
    let slider = track.thumb.scaled(s);
    let body = Rect::new(slider.x, slider.y, slider.width, 16 * s);
    let parts: Vec<Sides> = vec![
        ("check box", check, ALL),
        ("greyed check box", greyed, ALL),
        ("radio", radio, ALL),
        ("greyed radio", greyed_radio, ALL),
        ("field", field, ALL),
        ("drop button", drop, ALL),
        ("push button", button, ALL),
        ("group box", group, ALL),
        ("page", page, ALL),
        ("scrollbar thumb", thumb, ALL),
        ("slider channel", track.channel.scaled(s), &["top", "bottom"]),
        ("slider thumb", body, &["top", "left", "right"]),
    ];
    (c, parts)
}

#[test]
fn every_high_contrast_control_shows_all_four_sides_and_a_scrollbar_track() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let mut flat = Vec::new();
    let mut got = Vec::new();
    for (name, cs) in crate::schemes::SCHEMES {
        if !name.starts_with("High Contrast") {
            continue;
        }
        for s in [1, 2] {
            let (c, parts) = high_contrast_sheet(cs, &text, s);
            for (part, r, sides) in parts {
                let lost = sides_lost_in(&c, r, cs.button_face, 2 * s, sides);
                if !lost.is_empty() {
                    flat.push(format!("{name} @{s} {part}: {lost:?}"));
                }
            }
            let track = Rect::new(200 * s, 100 * s, 16 * s, 2 * s);
            let shown = (track.y..track.bottom())
                .any(|y| (track.x..track.right()).any(|x| c.get(x, y) != cs.button_face.argb()));
            if !shown {
                flat.push(format!("{name} @{s} scrollbar track: lost in the face"));
            }
            got.push((format!("{name} @{s}"), crate::pins::fnv(&c)));
        }
    }
    assert!(flat.is_empty(), "every side differs from the face: {flat:#?}");
    crate::pins::check("classic/high_contrast_controls", &got);
}

#[test]
fn a_tree_box_ring_stands_off_the_window_in_every_scheme() {
    let mut lost = Vec::new();
    let mut got = Vec::new();
    for (name, cs) in crate::schemes::SCHEMES {
        for s in [1, 2] {
            let mut c = Canvas::new(24 * s as u32, 12 * s as u32);
            c.fill_rect(c.bounds(), cs.window);
            draw_tree_box(&mut c, cs, (5 * s, 5 * s), s, false);
            draw_tree_box(&mut c, cs, (17 * s, 5 * s), s, true);
            let ring = (0..9 * s).all(|i| c.get(s + i, s) != cs.window.argb());
            if !ring {
                lost.push(format!("{name} @{s}"));
            }
            got.push((format!("{name} @{s}"), fnv(&c)));
        }
    }
    assert!(lost.is_empty(), "the box's top edge differs from the window: {lost:?}");
    crate::pins::check("classic/tree_box", &got);
}

#[test]
fn calendar_weekday_letters_read_at_4_5_to_1_on_the_band_in_every_scheme() {
    let mut faint = Vec::new();
    for (name, cs) in crate::schemes::SCHEMES {
        let mut c = Canvas::new(20, 10);
        let ink = crate::look::widgets::draw_calendar_band(
            &mut c,
            &classic_paint(cs, 1),
            Rect::new(0, 0, 20, 10),
            true,
        );
        let band = c.get(5, 5);
        let ratio = ink.contrast(packed(band));
        if ratio < 4.5 {
            faint.push(format!("{name}: {ratio:.2}"));
        }
    }
    assert!(faint.is_empty(), "letters reach 4.5:1 on the band: {faint:#?}");
}
