use super::*;
use crate::bitmap::{BLACK, WHITE};

const RED: u32 = 0xFFFF_0000;

fn doc(w: i32, h: i32) -> Doc {
    Doc::new(Bitmap::new(w, h, WHITE))
}

fn rows(d: &Doc) -> Vec<String> {
    let b = &d.img;
    (0..b.h)
        .map(|y| {
            (0..b.w)
                .map(|x| match b.get(x, y) {
                    Some(BLACK) => '#',
                    Some(WHITE) => '.',
                    Some(RED) => 'r',
                    _ => '?',
                })
                .collect()
        })
        .collect()
}

const NO: Mods = Mods { shift: false, ctrl: false, cell: 1 };
const SHIFT: Mods = Mods { shift: true, ctrl: false, cell: 1 };

fn drag(d: &mut Doc, tool: Tool, path: &[P], ink: Ink, m: Mods) {
    d.press(tool, path[0], ink, m, false);
    for &p in &path[1..] {
        d.motion(tool, p, m);
    }
    d.release(tool, *path.last().unwrap(), m);
}

#[test]
fn pencil_draws_one_pixel_lines_in_the_button_colour() {
    let mut d = doc(5, 3);
    d.secondary = RED;
    drag(&mut d, Tool::Pencil, &[(0, 0), (4, 0)], Ink::Primary, NO);
    drag(&mut d, Tool::Pencil, &[(0, 2), (2, 2)], Ink::Secondary, NO);
    assert_eq!(rows(&d), ["#####", ".....", "rrr.."]);
    assert_eq!(d.hist.depth(), 2, "each stroke is one step");
    assert!(d.dirty);
}

#[test]
fn brush_stamps_its_tip_along_the_stroke() {
    let mut d = doc(6, 4);
    d.opts.brush = Brush::square(2);
    drag(&mut d, Tool::Brush, &[(1, 1), (3, 1)], Ink::Primary, NO);
    assert_eq!(rows(&d), ["......", ".####.", ".####.", "......"]);
}

#[test]
fn eraser_paints_secondary_and_right_button_only_replaces_primary() {
    let mut d = Doc::new(Bitmap::new(4, 2, BLACK));
    d.opts.eraser = 1;
    d.secondary = WHITE;
    drag(&mut d, Tool::Eraser, &[(0, 0), (3, 0)], Ink::Primary, NO);
    assert_eq!(rows(&d), ["....", "####"]);
    d.img.set(1, 1, RED);
    drag(&mut d, Tool::Eraser, &[(0, 1), (3, 1)], Ink::Secondary, NO);
    assert_eq!(rows(&d), ["....", ".r.."], "the colour eraser leaves other colours");
}

#[test]
fn fill_floods_with_the_button_colour() {
    let mut d = doc(5, 3);
    drag(&mut d, Tool::Pencil, &[(2, 0), (2, 2)], Ink::Primary, NO);
    d.secondary = RED;
    d.press(Tool::Fill, (0, 0), Ink::Secondary, NO, false);
    d.release(Tool::Fill, (0, 0), NO);
    assert_eq!(rows(&d), ["rr#..", "rr#..", "rr#.."]);
}

#[test]
fn picker_reports_the_colour_under_it() {
    let mut d = doc(2, 1);
    d.img.set(1, 0, RED);
    assert_eq!(
        d.press(Tool::Picker, (1, 0), Ink::Secondary, NO, false),
        Effect::Picked(Ink::Secondary, RED)
    );
    assert_eq!(d.press(Tool::Picker, (5, 0), Ink::Primary, NO, false), Effect::None);
    assert_eq!(d.press(Tool::Magnifier, (1, 0), Ink::Primary, NO, false), Effect::Magnify((1, 0)));
}

#[test]
fn line_follows_the_pointer_until_release() {
    let mut d = doc(5, 3);
    d.press(Tool::Line, (0, 0), Ink::Primary, NO, false);
    d.motion(Tool::Line, (4, 2), NO);
    d.release(Tool::Line, (4, 0), NO);
    assert_eq!(rows(&d), ["#####", ".....", "....."], "the earlier preview is gone");
    let mut d = doc(5, 3);
    drag(&mut d, Tool::Line, &[(0, 1), (4, 2)], Ink::Primary, SHIFT);
    assert_eq!(rows(&d), [".....", "#####", "....."], "Shift keeps it level");
}

#[test]
fn a_line_preview_restores_only_its_bounds() {
    let mut d = doc(2000, 2000);
    d.press(Tool::Line, (10, 10), Ink::Primary, NO, false);
    assert_eq!(d.preview, Some(Rect::new(10, 10, 1, 1)));
    d.motion(Tool::Line, (40, 10), NO);
    assert_eq!(d.preview, Some(Rect::new(10, 10, 31, 1)));
    d.img.set(1500, 1500, RED);
    d.motion(Tool::Line, (10, 40), NO);
    assert_eq!(d.img.get(40, 10), Some(WHITE), "the earlier preview is gone");
    assert_eq!(d.img.get(10, 40), Some(BLACK));
    assert_eq!(d.preview, Some(Rect::new(10, 10, 1, 31)));
    assert_eq!(
        d.img.get(1500, 1500),
        Some(RED),
        "a pixel outside the last preview is not copied back"
    );
    d.release(Tool::Line, (10, 40), NO);
    assert_eq!(d.preview, None);
}

#[test]
fn wide_previews_leave_no_trail() {
    let path = [(5, 5), (30, 28), (2, 33), (20, 12), (12, 18)];
    let end = [path[0], path[4]];
    let paint = |tool: Tool, fill: FillStyle, p: &[P]| {
        let mut d = doc(36, 36);
        d.secondary = RED;
        d.opts.width = 5;
        d.opts.fill = fill;
        drag(&mut d, tool, p, Ink::Primary, NO);
        if tool == Tool::Curve {
            drag(&mut d, Tool::Curve, &p[1..], Ink::Primary, NO);
        }
        if tool == Tool::Polygon {
            d.finish();
        }
        rows(&d)
    };
    for tool in [Tool::Line, Tool::Rect, Tool::Ellipse, Tool::RoundRect, Tool::Curve, Tool::Polygon]
    {
        for fill in [FillStyle::Outline, FillStyle::Both, FillStyle::Fill] {
            assert_eq!(
                paint(tool, fill, &path),
                paint(tool, fill, &end),
                "{tool:?} {fill:?} dragged the long way draws only its last shape"
            );
        }
    }
}

#[test]
fn rectangle_outline_both_and_fill() {
    let mut d = doc(5, 4);
    drag(&mut d, Tool::Rect, &[(0, 0), (4, 3)], Ink::Primary, NO);
    assert_eq!(rows(&d), ["#####", "#...#", "#...#", "#####"]);
    let mut d = doc(5, 4);
    d.secondary = RED;
    d.opts.fill = FillStyle::Both;
    drag(&mut d, Tool::Rect, &[(4, 3), (0, 0)], Ink::Primary, NO);
    assert_eq!(rows(&d), ["#####", "#rrr#", "#rrr#", "#####"]);
    let mut d = doc(4, 3);
    d.opts.fill = FillStyle::Fill;
    drag(&mut d, Tool::Rect, &[(1, 0), (3, 1)], Ink::Primary, NO);
    assert_eq!(rows(&d), [".###", ".###", "...."]);
}

#[test]
fn ellipse_and_rounded_rectangle_with_shift_are_square() {
    let mut d = doc(7, 7);
    drag(&mut d, Tool::Ellipse, &[(0, 0), (6, 2)], Ink::Primary, SHIFT);
    let r = rows(&d);
    assert_eq!(r[0], "..###..");
    assert_eq!(r[6], "..###..", "Shift made it a circle seven high");
    assert_eq!(r[3], "#.....#");
    let mut d = doc(20, 20);
    drag(&mut d, Tool::RoundRect, &[(0, 0), (19, 19)], Ink::Primary, NO);
    assert_eq!(d.img.get(0, 0), Some(WHITE), "the corner is cut");
    assert_eq!(d.img.get(10, 0), Some(BLACK));
}

#[test]
fn polygon_closes_on_double_click_and_fills() {
    let mut d = doc(5, 5);
    d.opts.fill = FillStyle::Fill;
    drag(&mut d, Tool::Polygon, &[(0, 0), (4, 0)], Ink::Primary, NO);
    assert!(d.pending());
    d.press(Tool::Polygon, (0, 4), Ink::Primary, NO, false);
    d.release(Tool::Polygon, (0, 4), NO);
    d.press(Tool::Polygon, (0, 4), Ink::Primary, NO, true);
    assert!(!d.pending());
    assert_eq!(rows(&d), ["#####", "####.", "###..", "##...", "....."]);
    assert_eq!(d.hist.depth(), 1);
}

#[test]
fn polygon_closes_near_its_first_corner() {
    let mut d = doc(6, 5);
    drag(&mut d, Tool::Polygon, &[(0, 0), (5, 0)], Ink::Primary, NO);
    drag(&mut d, Tool::Polygon, &[(5, 4)], Ink::Primary, NO);
    drag(&mut d, Tool::Polygon, &[(0, 4)], Ink::Primary, NO);
    d.press(Tool::Polygon, (1, 1), Ink::Primary, NO, false);
    assert!(!d.pending());
    assert_eq!(rows(&d), ["######", "#....#", "#....#", "#....#", "######"]);
}

#[test]
fn curve_bends_by_its_control_points() {
    let mut d = doc(9, 5);
    drag(&mut d, Tool::Curve, &[(0, 4), (8, 4)], Ink::Primary, NO);
    assert_eq!(rows(&d)[4], "#########");
    drag(&mut d, Tool::Curve, &[(4, 0)], Ink::Primary, NO);
    assert!(d.pending(), "a second control point may follow");
    assert!(rows(&d)[4] != "#########");
    drag(&mut d, Tool::Curve, &[(4, 0)], Ink::Primary, NO);
    assert!(!d.pending());
    assert_eq!(d.hist.depth(), 1, "a curve is one step");
    d.undo();
    assert_eq!(rows(&d), vec![".........".to_string(); 5]);
}

#[test]
fn airbrush_sprays_on_each_tick() {
    let mut d = doc(21, 21);
    d.opts.spray = 4;
    d.press(Tool::Airbrush, (10, 10), Ink::Primary, NO, false);
    let first = d.img.px.iter().filter(|&&p| p == BLACK).count();
    for _ in 0..20 {
        d.tick();
    }
    let later = d.img.px.iter().filter(|&&p| p == BLACK).count();
    d.release(Tool::Airbrush, (10, 10), NO);
    assert!(first > 0 && later > first);
    let released = d.img.clone();
    d.tick();
    assert_eq!(d.img, released);
    for y in 0..21 {
        for x in 0..21 {
            if d.img.get(x, y) == Some(BLACK) {
                assert!((x - 10) * (x - 10) + (y - 10) * (y - 10) <= 16);
            }
        }
    }
}

#[test]
fn moving_a_selection_leaves_secondary_and_is_one_step() {
    let mut d = doc(5, 2);
    d.img.set(0, 0, BLACK);
    d.img.set(1, 0, BLACK);
    let before = d.img.clone();
    drag(&mut d, Tool::Select, &[(0, 0), (1, 0)], Ink::Primary, NO);
    assert_eq!(d.sel.as_ref().map(|s| s.rect), Some(Rect::new(0, 0, 2, 1)));
    drag(&mut d, Tool::Select, &[(0, 0), (3, 1)], Ink::Primary, NO);
    assert_eq!(d.composite(d.img.bounds()).get(3, 1), Some(BLACK), "shown at its new place");
    d.finish();
    assert_eq!(rows(&d), [".....", "...##"]);
    assert_eq!(d.hist.depth(), 1);
    d.undo();
    assert_eq!(d.img, before);
}

#[test]
fn a_click_inside_a_selection_opens_no_edit_until_it_moves() {
    let mut d = doc(5, 2);
    d.img.set(0, 0, BLACK);
    drag(&mut d, Tool::Select, &[(0, 0), (1, 0)], Ink::Primary, NO);
    drag(&mut d, Tool::Select, &[(0, 0)], Ink::Primary, NO);
    assert!(!d.in_step());
    drag(&mut d, Tool::Select, &[(0, 0), (2, 1)], Ink::Primary, NO);
    assert!(d.in_step(), "moved away");
    drag(&mut d, Tool::Select, &[(2, 1), (0, 0)], Ink::Primary, NO);
    assert!(!d.in_step(), "back where it was picked up");
    d.opts.opaque = false;
    d.secondary = BLACK;
    assert!(d.in_step(), "laid down transparent, it now lets its black through");
    d.secondary = WHITE;
    let ctrl = Mods { shift: false, ctrl: true, cell: 1 };
    drag(&mut d, Tool::Select, &[(0, 0), (2, 1)], Ink::Primary, NO);
    drag(&mut d, Tool::Select, &[(2, 1), (0, 0)], Ink::Primary, ctrl);
    assert!(d.in_step(), "a copy was left behind");
}

#[test]
fn ctrl_drag_copies_and_transparent_leaves_out_the_secondary() {
    let mut d = doc(4, 1);
    d.img.set(0, 0, BLACK);
    d.opts.opaque = false;
    drag(&mut d, Tool::Select, &[(0, 0), (1, 0)], Ink::Primary, NO);
    d.img.set(3, 0, RED);
    let ctrl = Mods { shift: false, ctrl: true, cell: 1 };
    drag(&mut d, Tool::Select, &[(0, 0), (2, 0)], Ink::Primary, ctrl);
    d.finish();
    assert_eq!(rows(&d), ["#.#r"], "the white of the selection let red through");
}

#[test]
fn free_form_selection_moves_only_its_shape() {
    let mut d = Doc::new(Bitmap::new(5, 5, BLACK));
    drag(&mut d, Tool::FreeSelect, &[(0, 0), (4, 0), (0, 4)], Ink::Primary, NO);
    let s = d.sel.clone().expect("a selection");
    assert_eq!(s.rect, Rect::new(0, 0, 5, 4));
    assert!(s.mask.is_some());
    d.delete_selection();
    assert_eq!(rows(&d), [".....", "....#", "...##", "..###", "#####"]);
}

#[test]
fn delete_cut_copy_and_crop() {
    let mut d = doc(4, 2);
    d.img.set(1, 0, BLACK);
    drag(&mut d, Tool::Select, &[(1, 0), (2, 1)], Ink::Primary, NO);
    let copied = d.selected().unwrap();
    assert_eq!((copied.w, copied.h, copied.px[0]), (2, 2, BLACK));
    d.crop();
    assert_eq!(rows(&d), ["#.", ".."]);
    d.undo();
    assert_eq!((d.img.w, d.img.h), (4, 2));
    d.select_all();
    d.delete_selection();
    assert_eq!(rows(&d), ["....", "...."]);
}

#[test]
fn paste_floats_and_grows_the_picture() {
    let mut d = doc(2, 2);
    d.paste(Bitmap::new(3, 1, BLACK), (0, 0));
    assert_eq!((d.img.w, d.img.h), (3, 2));
    drag(&mut d, Tool::Select, &[(0, 0), (0, 1)], Ink::Primary, NO);
    d.finish();
    assert_eq!(rows(&d), ["...", "###"]);
    assert_eq!(d.hist.depth(), 1, "pasting and moving is one step");
    d.undo();
    assert_eq!((d.img.w, d.img.h), (2, 2));
}

#[test]
fn undo_during_a_paste_takes_it_back_and_redo_lays_it_again() {
    let mut d = doc(2, 2);
    d.paste(Bitmap::new(3, 1, BLACK), (0, 1));
    assert!(d.undo());
    assert!(d.sel.is_none());
    assert_eq!(rows(&d), ["..", ".."]);
    assert_eq!(d.hist.depth(), 0);
    assert!(d.redo());
    assert_eq!(rows(&d), ["...", "###"]);
}

#[test]
fn a_paste_undone_leaves_redo_only_the_paste() {
    let mut d = doc(3, 1);
    drag(&mut d, Tool::Pencil, &[(0, 0)], Ink::Primary, NO);
    assert!(d.undo());
    d.paste(Bitmap::new(1, 1, RED), (2, 0));
    assert!(d.undo());
    assert!(d.redo());
    assert_eq!(rows(&d), ["..r"]);
    assert!(!d.redo(), "the pencil step undone before the paste stays undone");
}

#[test]
fn undo_during_a_paste_that_changes_nothing_leaves_the_step_before_it() {
    let mut d = doc(2, 1);
    drag(&mut d, Tool::Pencil, &[(0, 0)], Ink::Primary, NO);
    d.paste(d.img.clone(), (0, 0));
    assert!(d.undo());
    assert!(d.sel.is_none());
    assert_eq!(rows(&d), ["#."], "the pencil step stays");
    assert_eq!(d.hist.depth(), 1);
}

#[test]
fn escape_takes_back_a_shape_in_progress() {
    let mut d = doc(4, 4);
    d.press(Tool::Rect, (0, 0), Ink::Primary, NO, false);
    d.motion(Tool::Rect, (3, 3), NO);
    d.cancel();
    assert_eq!(rows(&d), ["....", "....", "....", "...."]);
    assert_eq!(d.hist.depth(), 0);
}

#[test]
fn text_blends_into_the_picture_as_one_step() {
    let mut d = doc(3, 1);
    d.text_box = Some(Rect::new(0, 0, 3, 1));
    d.ink_text(Rect::new(0, 0, 3, 1), &mixed_float(), false);
    assert_eq!(d.img.px, [0xFF7F_7F7F, WHITE, WHITE]);
    assert!(d.text_box.is_none());
    assert_eq!(d.hist.depth(), 1);
}

#[test]
fn an_effect_on_a_free_form_selection_half_off_the_picture_keeps_its_masked_pixels() {
    let mut d = doc(4, 3);
    d.sel = Some(Selection {
        rect: Rect::new(-2, 1, 4, 2),
        mask: Some(vec![
            true, true, true, false, //
            true, true, false, true,
        ]),
        float: None,
    });
    let (r, src) = d.effect_source();
    assert_eq!(r, Rect::new(0, 1, 2, 2), "the part on the picture");
    d.lay(r, &src.with_effect(repriseapp::picture::Effect::Invert));
    assert_eq!(rows(&d), ["....", "#...", ".#.."]);
    d.commit();
    assert!(d.hist.can_undo());
}

/// A 3x1 float: black at half alpha, clear, then the secondary colour.
fn mixed_float() -> Bitmap {
    let mut f = Bitmap::new(3, 1, WHITE);
    f.px[..2].copy_from_slice(&[0x8000_0000, TRANSPARENT]);
    f
}

#[test]
fn an_opaque_selection_lays_over_the_picture_without_cutting_holes() {
    let mut d = Doc::new(Bitmap::new(3, 1, RED));
    d.paste(mixed_float(), (0, 0));
    d.drop_selection();
    assert_eq!(d.img.px, [0xFF7F_0000, RED, WHITE]);

    let mut d = Doc::new(Bitmap::new(3, 1, TRANSPARENT));
    d.paste(mixed_float(), (0, 0));
    d.drop_selection();
    assert_eq!(d.img.px, [0x8000_0000, TRANSPARENT, WHITE]);
}

#[test]
fn a_transparent_selection_also_leaves_out_the_secondary_colour() {
    let mut d = Doc::new(Bitmap::new(3, 1, RED));
    d.opts.opaque = false;
    d.paste(mixed_float(), (0, 0));
    assert_eq!(d.composite(d.img.bounds()).px, [0xFF7F_0000, RED, RED]);
    d.drop_selection();
    assert_eq!(d.img.px, [0xFF7F_0000, RED, RED]);
}

#[test]
fn text_over_clear_pixels_keeps_its_coverage_as_alpha() {
    let mut d = Doc::new(Bitmap::new(3, 1, TRANSPARENT));
    d.ink_text(Rect::new(0, 0, 3, 1), &mixed_float(), false);
    assert_eq!(d.img.px, [0x8000_0000, TRANSPARENT, WHITE]);

    let mut d = Doc::new(Bitmap::new(1, 1, RED));
    d.ink_text(Rect::new(0, 0, 1, 1), &Bitmap::new(1, 1, 0x8000_0000), false);
    assert_eq!(d.img.px, [0xFF7F_0000], "over an opaque pixel it mixes as before");
}

#[test]
fn a_free_form_selection_copies_with_clear_corners_and_crops_on_the_secondary_colour() {
    let mut d = Doc::new(Bitmap::new(5, 5, BLACK));
    drag(&mut d, Tool::FreeSelect, &[(0, 0), (4, 0), (0, 4)], Ink::Primary, NO);
    let copied = d.selected().unwrap();
    assert_eq!((copied.px[0], copied.px[copied.px.len() - 1]), (BLACK, TRANSPARENT));
    d.crop();
    assert_eq!(d.img.px.last(), Some(&WHITE));
}

/// 6x4, clear, with an opaque, a half-clear and a white pixel, selected from (1, 1) to (4, 2).
fn sprite() -> Doc {
    let mut d = Doc::new(Bitmap::new(6, 4, TRANSPARENT));
    d.img.px[6 + 2..6 + 5].copy_from_slice(&[BLACK, 0x8000_0000, WHITE]);
    drag(&mut d, Tool::Select, &[(1, 1), (4, 2)], Ink::Primary, NO);
    d
}

#[test]
fn a_click_inside_a_selection_on_a_clear_picture_leaves_it_bit_for_bit() {
    for opaque in [true, false] {
        let mut d = sprite();
        d.opts.opaque = opaque;
        let before = d.img.clone();
        drag(&mut d, Tool::Select, &[(2, 1)], Ink::Primary, NO);
        assert!(d.sel.as_ref().is_some_and(|s| s.float.is_some()));
        assert!(!d.in_step(), "opaque {opaque}: an unmoved pick-up is no change");
        d.finish();
        assert_eq!(d.img, before, "opaque {opaque}");
        assert!(!d.dirty && !d.hist.can_undo(), "opaque {opaque}");
    }
}

#[test]
fn a_sprite_moved_one_pixel_keeps_its_clear_pixels() {
    let mut d = sprite();
    let before = d.img.clone();
    drag(&mut d, Tool::Select, &[(2, 1), (3, 1)], Ink::Primary, NO);
    assert!(d.in_step());
    d.finish();
    assert_eq!(d.img.px[6..12], [TRANSPARENT, TRANSPARENT, TRANSPARENT, BLACK, 0x8000_0000, WHITE]);
    assert!(d.img.px[..6].iter().chain(&d.img.px[12..]).all(|&p| p == TRANSPARENT));
    assert!(d.dirty);
    let moved = d.img.clone();
    assert!(d.undo());
    assert_eq!(d.img, before);
    assert!(d.redo());
    assert_eq!(d.img, moved);
}

#[test]
fn a_shown_px_is_the_composites_with_a_masked_transparent_float() {
    let mut d = doc(8, 6);
    d.img.set(3, 3, RED);
    let mut float = Bitmap::new(4, 3, BLACK);
    float.set(1, 1, d.secondary);
    float.set(2, 1, 0x8000_FF00);
    d.opts.opaque = false;
    d.sel = Some(Selection {
        rect: Rect::new(2, 2, 4, 3),
        mask: Some((0..12).map(|i| i != 0).collect()),
        float: Some(float),
    });
    let whole = d.composite(d.img.bounds());
    for y in 0..6 {
        for x in 0..8 {
            assert_eq!(Some(d.shown_px(x, y)), whole.get(x, y), "{x},{y}");
        }
    }
}

#[test]
fn undo_and_redo_back_to_the_saved_picture_leave_nothing_to_save() {
    type Do = fn(&mut Doc);
    let draw: Do = |d| d.turn(Orient::CW);
    let undo: Do = |d| assert!(d.undo());
    let redo: Do = |d| assert!(d.redo());
    let save: Do = |d| d.dirty = false;
    let mut d = doc(3, 2);
    let steps = [
        ("opened, drawn", draw, true),
        ("undone", undo, false),
        ("redone", redo, true),
        ("saved", save, false),
        ("drawn", draw, true),
        ("undone to the saved one", undo, false),
        ("undone past it", undo, true),
        ("redone to it", redo, false),
        ("undone again", undo, true),
        ("drawn over the saved one", draw, true),
        ("undone, the saved one is gone", undo, true),
    ];
    for (what, step, dirty) in steps {
        step(&mut d);
        assert_eq!(d.dirty, dirty, "{what}");
    }
}

#[test]
fn finish_records_a_stroke_a_spray_and_a_shape_cut_short_as_one_step() {
    for tool in [Tool::Pencil, Tool::Airbrush, Tool::Rect] {
        let mut d = doc(30, 30);
        let before = d.img.clone();
        d.press(tool, (4, 4), Ink::Primary, NO, false);
        d.motion(tool, (12, 9), NO);
        assert!(!d.dirty && d.in_step());
        d.finish();
        assert!(d.dirty && !d.in_step(), "{tool:?}");
        assert_ne!(d.img, before, "{tool:?}");
        assert!(d.undo());
        assert_eq!(d.img, before, "{tool:?}");
        assert!(!d.undo(), "{tool:?} is one step");
    }
}

/// One undo step or none, on a picture that stays small.
fn any_step(d: &mut Doc, below: &mut impl FnMut(i32) -> i32) {
    let (w, h) = (d.img.w, d.img.h);
    let mut spot = || (below(w), below(h));
    let (a, b) = (spot(), spot());
    match below(9) {
        0..3 => match below(4) {
            0 => {}
            1 => d.select_all(),
            2 => drag(d, Tool::Select, &[a, b], Ink::Primary, NO),
            _ => {
                let corners = [(0, 0), (w, 0), (0, h)];
                drag(d, Tool::FreeSelect, &corners, Ink::Primary, NO);
            }
        },
        3 => {
            let tools = [Tool::Pencil, Tool::Fill, Tool::Airbrush, Tool::Ellipse, Tool::Eraser];
            d.primary = 0xFF00_0000 | below(1 << 24) as u32;
            return drag(d, tools[below(5) as usize], &[a, b], Ink::Primary, NO);
        }
        4 => {
            drag(d, Tool::Select, &[a, b], Ink::Primary, NO);
            return drag(d, Tool::Select, &[a, b], Ink::Primary, NO);
        }
        5 => return d.paste(mixed_float(), b),
        6 => return d.replace(d.img.with_size(1 + below(24), 1 + below(24), d.secondary)),
        _ => {
            let by = Orient::from_exif(2 + below(7) as u16).unwrap();
            return d.turn(by);
        }
    }
    let effects = [picture::Effect::Invert, picture::Effect::Invert, picture::Effect::Grayscale];
    let e = effects[below(3) as usize];
    let (r, src) = d.effect_source();
    d.lay(r, &src.with_effect(e));
    d.commit_effect(r, e);
}

#[test]
fn any_mix_of_steps_undo_and_redo_brings_each_picture_back_bit_by_bit() {
    for run in 1..=40 {
        let mut seed = 0x2545_F491 ^ run;
        let mut below = |n: i32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % n as u32) as i32
        };
        let mut d = sprite();
        d.finish();
        if run % 2 == 0 {
            d.hist = History::with_budget(below(20_000) as usize);
        }
        let mut kept = vec![d.img.clone()];
        let mut at = 0;
        for step in 0..400 {
            match below(9) {
                0..3 => {
                    let steps = d.hist.depth();
                    assert_eq!(d.undo(), steps > 0);
                    at -= usize::from(steps > 0);
                }
                3 | 4 => {
                    let more = at + 1 < kept.len();
                    assert_eq!(d.redo(), more);
                    at += usize::from(more);
                }
                _ => {
                    any_step(&mut d, &mut below);
                    d.finish();
                    if d.img != kept[at] {
                        at += 1;
                        kept.truncate(at);
                        kept.push(d.img.clone());
                    }
                }
            }
            assert!(d.img == kept[at], "run {run}, step {step}");
        }
    }
}
