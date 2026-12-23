use super::*;
use crate::look::classic_paint;
use crate::theme::{Color, FontConfig, Theme};

fn combo() -> Combo {
    Combo::new(&["Reprise Classic", "Slate", "Harbor"], 0, 8)
}

#[test]
fn a_list_widened_within_bounds_takes_its_longest_row_and_moves_left_to_stay_inside() {
    let text = TextRenderer::load(&FontConfig::default());
    let cm = ControlMetrics::CLASSIC;
    let long = "Integrated Audio Controller Speaker and Headphones";
    let c = Combo::new(&["Speakers", long], 0, 8);
    let need = 1 + 2 + text.measure(long, false, 11) + 3;
    let field = Rect::new(300, 10, 120, COMBO_H);
    let mut lay = layout(&c, field, &cm);
    widen_within(&c, &mut lay, Rect::new(0, 0, 1000, 600), &text, 11);
    assert_eq!(
        (lay.list.x, lay.list.width),
        (300, need),
        "its longest row, from the field"
    );
    let mut lay = layout(&c, field, &cm);
    widen_within(&c, &mut lay, Rect::new(0, 0, 400, 600), &text, 11);
    assert_eq!(lay.list.right(), 400, "moved left to end at the edge");
    let mut lay = layout(&c, field, &cm);
    widen_within(&c, &mut lay, Rect::new(0, 0, 150, 600), &text, 11);
    assert_eq!(
        (lay.list.x, lay.list.width),
        (0, 150),
        "no wider than the bounds"
    );
    let mut lay = layout(&c, field, &cm);
    widen_within(&c, &mut lay, Rect::new(0, 0, 100, 600), &text, 11);
    assert_eq!(
        (lay.list.x, lay.list.width),
        (300, 120),
        "never narrower than its field, and under it"
    );
}

#[test]
fn a_value_the_list_lacks_shows_as_one_added_row() {
    let mut c = combo();
    c.select_text("Gone");
    c.select_text("Also gone");
    let rows: Vec<&str> = c.items.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(rows, ["Reprise Classic", "Slate", "Harbor", "Also gone"]);
    assert_eq!(c.selected, 3);
    c.select_text("Slate");
    assert_eq!(c.items.len(), 3, "a listed value drops the added row");
    assert_eq!(c.selected, 1);
}

#[test]
fn a_list_sized_to_its_rows_drops_whole_with_an_added_row() {
    let field = Rect::new(0, 0, 120, COMBO_H);
    let cm = ControlMetrics::CLASSIC;
    let mut c = Combo::new(&["Installed"], 0, 1);
    c.select_text("Gone");
    assert!(c.toggle());
    let l = layout(&c, field, &cm);
    assert_eq!(
        (l.list.height, l.scrollbar),
        (2 * l.row_h + 2, None),
        "both rows and no scrollbar"
    );
    c.select_text("Installed");
    c.select_text("Gone");
    assert_eq!((c.items.len(), c.rows), (2, 2), "the row is added once");

    let mut set = Combo::new(&[], 0, 1);
    set.set_rows(&["a".into(), "b".into(), "c".into()], 0, 12);
    set.select_text("d");
    assert!(
        layout(&set, field, &cm).scrollbar.is_none(),
        "set_rows keeps its 12 rows"
    );

    let mut full = Combo::new(&["a"; 8], 0, 8);
    full.select_or_add(None, "b");
    assert_eq!(
        (full.items.len(), full.rows),
        (9, 8),
        "a list of eight scrolls to the added row"
    );
    assert!(layout(&full, field, &cm).scrollbar.is_some());
}

#[test]
fn a_row_standing_for_a_value_is_picked_by_it_and_shows_its_text() {
    let mut c = combo();
    c.items[1].value = Some("slate-id".into());
    c.select_value("slate-id");
    assert_eq!(c.selected, 1);
    assert_eq!(c.items[1].stands_for(), "slate-id");
    assert_eq!(
        c.items[2].stands_for(),
        "Harbor",
        "a row without one stands for its text"
    );
    c.select_value("Harbor");
    assert_eq!(c.selected, 2);
    c.select_value("gone-id");
    assert_eq!(c.items.len(), 4, "a value no row stands for is added");
    assert_eq!((c.selected, c.items[3].text.as_str()), (3, "gone-id"));
}

#[test]
fn a_popped_list_draws_alone_as_draw_list_does_and_moves_where_it_was_put() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let field = Rect::new(10, 10, 120, COMBO_H);
    let cm = ControlMetrics::CLASSIC;
    let mut c = combo();
    let mut p = Popped {
        combo: &mut c,
        field,
        cm,
        px: 11,
    };
    assert!(p.spots().is_empty());
    p.combo.toggle();
    let lay = layout(p.combo, field, &cm);
    assert_eq!(
        p.spots(),
        [Spot {
            rect: lay.list,
            anchor: Anchor::Below(field)
        }]
    );
    let mut whole = Canvas::new(200, 120);
    let paint = classic_paint(&theme.colors, 1);
    let items = p.combo.items.clone();
    draw_list(
        &mut whole,
        &text,
        &paint,
        &items,
        p.combo.open,
        0,
        8,
        lay.list,
        None,
        None,
        11,
    );
    let r = lay.list;
    let mut own = Canvas::new(r.width as u32, r.height as u32);
    p.draw_level(0, &mut own, (-r.x, -r.y), &theme, &text);
    for y in 0..r.height {
        for x in 0..r.width {
            assert_eq!(own.get(x, y), whole.get(r.x + x, r.y + y), "({x}, {y})");
        }
    }
    p.host();
    p.place(0, (300, 5));
    assert!(c.hosted);
    let lay = layout(&c, field, &cm);
    assert_eq!((lay.list.x, lay.list.y), (300, 5));
    assert_eq!(hit(&c, &lay, 305, 5 + 1 + c.row_h(&cm)), Some(Hit::Row(1)));
    c.toggle();
    c.toggle();
    assert_eq!(c.list_at, None, "a list opened again hangs under its field");
}

#[test]
fn a_reader_scrolls_a_dropped_row_in_and_the_highlight_stays() {
    use crate::access::{Published, ROOT, Tree};
    let names: Vec<String> = (0..30).map(|i| format!("Row {i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut c = Combo::new(&names, 0, 8);
    let text = TextRenderer::load(&FontConfig::default());
    let lay = layout(
        &c,
        Rect::new(10, 10, 120, COMBO_H),
        &ControlMetrics::CLASSIC,
    );
    let tree_of = |c: &Combo| {
        let mut tree = Tree::window("", (200, 300));
        access(c, &lay, &text, 11, &mut tree, ROOT, "combo", "Name");
        tree
    };
    let tree = tree_of(&c);
    let row = tree.find(Role::ListBoxOption, "Row 20").unwrap();
    assert_eq!(
        tree.get(row).unwrap().bounds(),
        None,
        "a closed list has no rows to show"
    );
    assert!(c.toggle());
    let tree = tree_of(&c);
    let shown = tree.find(Role::ListBoxOption, "Row 7").unwrap();
    let row = tree.find(Role::ListBoxOption, "Row 20").unwrap();
    let mut p = Published::default();
    p.update(tree);
    assert_eq!(p.reveal(shown), None);
    assert_eq!(p.reveal(row).map(|r| r.row), Some(20));
    assert!(c.reveal(20));
    assert_eq!(c.top, 13, "row 20 is the last row shown");
    assert_eq!(c.open, Some(0), "the highlight stays");
}

#[test]
fn a_reader_hears_each_row_s_place_in_the_list() {
    use crate::access::{ROOT, Tree, heard_place};
    let names: Vec<String> = (0..8).map(|i| format!("Row {i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut c = Combo::new(&names, 0, 8);
    let text = TextRenderer::load(&FontConfig::default());
    let lay = layout(
        &c,
        Rect::new(10, 10, 120, COMBO_H),
        &ControlMetrics::CLASSIC,
    );
    assert!(c.toggle());
    let mut tree = Tree::window("", (200, 300));
    access(&c, &lay, &text, 11, &mut tree, ROOT, "combo", "Name");
    let third = tree.find(Role::ListBoxOption, "Row 2").unwrap();
    assert_eq!(heard_place(&tree, third), (Some(3), Some(8)));
}

#[test]
fn a_combo_carries_its_picked_rows_text_as_its_value() {
    use crate::access::{ROOT, Tree};
    let mut c = Combo::new(&["Slate", "Sky", "Rose"], 1, 8);
    let text = TextRenderer::load(&FontConfig::default());
    let lay = layout(
        &c,
        Rect::new(10, 10, 120, COMBO_H),
        &ControlMetrics::CLASSIC,
    );
    let value = |c: &Combo| {
        let mut tree = Tree::window("", (200, 300));
        let id = Tree::id_of(ROOT, "combo");
        access(c, &lay, &text, 11, &mut tree, ROOT, "combo", "Name");
        tree.get(id).unwrap().value().map(str::to_owned)
    };
    assert_eq!(value(&c).as_deref(), Some("Sky"));
    assert!(c.toggle());
    assert_eq!(
        value(&c).as_deref(),
        Some("Sky"),
        "open, it still holds the picked row"
    );
}

#[test]
fn layout_puts_the_button_inside_the_edge_and_the_list_under_the_field() {
    let c = combo();
    let l = layout(
        &c,
        Rect::new(24, 119, 192, COMBO_H),
        &ControlMetrics::CLASSIC,
    );
    assert_eq!(l.drop, Rect::new(198, 121, 16, 17));
    assert_eq!(l.highlight, Rect::new(27, 122, 171, 15));
    assert_eq!(l.text.x, 28);
    assert_eq!(l.list, Rect::new(24, 140, 192, 3 * 13 + 2));
    assert!(l.scrollbar.is_none());
    let mut many = Combo::new(&["a"; 30], 0, 8);
    let l = layout(
        &many,
        Rect::new(0, 0, 100, COMBO_H),
        &ControlMetrics::CLASSIC,
    );
    assert_eq!(l.list.height, 8 * 13 + 2);
    assert_eq!(l.scrollbar, Some(Rect::new(83, 22, 16, 104)));
    // Hits: the list only counts while open.
    assert_eq!(hit(&many, &l, 90, 30), None);
    assert_eq!(hit(&many, &l, 90, 10), Some(Hit::Drop));
    assert_eq!(hit(&many, &l, 10, 10), Some(Hit::Field));
    assert!(many.toggle());
    assert_eq!(hit(&many, &l, 10, 22 + 13 + 3), Some(Hit::Row(1)));
    assert_eq!(hit(&many, &l, 90, 25), Some(Hit::Bar(BarHit::Back)));
    assert_eq!(hit(&many, &l, 90, 122), Some(Hit::Bar(BarHit::Forward)));
    // 30 items, 8 in view: a 19 px thumb at the top of a 72 px
    // track, and the rest of the track pages.
    assert_eq!(hit(&many, &l, 90, 45), Some(Hit::Bar(BarHit::Thumb(7))));
    assert_eq!(hit(&many, &l, 90, 70), Some(Hit::Bar(BarHit::PageForward)));
    // Dragging the thumb by that grab point walks the whole range.
    assert_eq!(top_at(&many, &l, 45, 7), 0);
    assert_eq!(top_at(&many, &l, 98, 7), 22);
    many.top = 22;
    assert_eq!(hit(&many, &l, 90, 45), Some(Hit::Bar(BarHit::PageBack)));
}

/// Blue's combo at the Themes tab's 192x21: a 15 px drop button with
/// a white column on each side, and the picked item's highlight
/// ending 3 px short of the button.
#[test]
fn a_blue_combo_drop_is_15_px_and_3_px_clear_of_the_highlight() {
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
    let cm = theme.look.controls_at_100();
    let text = TextRenderer::load(&FontConfig::default());
    let cs = &theme.colors;
    let c = combo();
    let field = Rect::new(3, 3, 192, COMBO_H);
    let l = layout(&c, field, &cm);
    assert_eq!(l.drop, Rect::new(178, 5, 15, 17));
    assert_eq!(l.highlight, Rect::new(6, 6, 169, 15));
    assert_eq!(hit(&c, &l, 178, 12), Some(Hit::Drop));
    assert_eq!(hit(&c, &l, 177, 12), Some(Hit::Field));
    let mut canvas = Canvas::new(198, 27);
    canvas.fill_rect(canvas.bounds(), cs.button_face);
    let p = theme.paint();
    draw(
        &mut canvas,
        &text,
        &p,
        &c,
        &l,
        true,
        true,
        Caret::Unfocused,
        ComboLit::IDLE,
        11,
    );
    let line = crate::blue::Variant::Blue
        .scheme()
        .edit_border
        .normal
        .rim
        .argb();
    let white = cs.window.argb();
    let dots = [cs.hilight.inverted().argb(), cs.button_text.argb()];
    for y in 6..21 {
        assert!(
            dots.contains(&canvas.get(174, y)),
            "(174, {y}) is a focus dot on the highlight's last column"
        );
        if (7..20).contains(&y) {
            assert_eq!(canvas.get(173, y), cs.hilight.argb(), "(173, {y})");
        }
        for x in 175..178 {
            assert_eq!(canvas.get(x, y), white, "({x}, {y}) is white");
        }
        assert_eq!(canvas.get(193, y), white, "(193, {y}) is white");
        assert_eq!(canvas.get(194, y), line, "(194, {y}) is the field line");
    }
    let mut drop = Canvas::new(198, 27);
    // The button's round corners let the white well through.
    drop.fill_rect(drop.bounds(), cs.window);
    crate::look::widgets::draw_combo_drop(&mut drop, &p, l.drop, true, Interaction::Idle, false);
    for y in 5..22 {
        for x in 178..193 {
            assert_eq!(canvas.get(x, y), drop.get(x, y), "drop art at ({x}, {y})");
        }
    }
}

/// Blue's greyed combo at the Effects dialog's 120x21: a #C9C7BA line,
/// a #F5F4EA ring inside it around the text part, face inside that,
/// and the greyed drop button in a white well.
#[test]
fn a_greyed_blue_combo_has_a_c9c7ba_line_and_its_button_a_white_well() {
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
    let text = TextRenderer::load(&FontConfig::default());
    let cs = &theme.colors;
    let mut c = combo();
    c.enabled = false;
    let l = layout(
        &c,
        Rect::new(3, 3, 120, COMBO_H),
        &theme.look.controls_at_100(),
    );
    assert_eq!(l.drop, Rect::new(106, 5, 15, 17));
    let mut canvas = Canvas::new(126, 27);
    canvas.fill_rect(canvas.bounds(), cs.button_face);
    let p = theme.paint();
    draw(
        &mut canvas,
        &text,
        &p,
        &c,
        &l,
        false,
        false,
        Caret::Unfocused,
        ComboLit::IDLE,
        11,
    );
    let greyed = crate::blue::Variant::Blue.scheme().edit_border.disabled;
    let (line, ring) = (greyed.rim.argb(), greyed.inner.argb());
    let (face, white) = (cs.button_face.argb(), cs.window.argb());
    for x in 3..123 {
        assert_eq!(canvas.get(x, 3), line, "top line at x {x}");
        assert_eq!(canvas.get(x, 23), line, "bottom line at x {x}");
        let inside = if x == 3 || x == 122 {
            line
        } else if x < 105 {
            ring
        } else {
            white
        };
        assert_eq!(canvas.get(x, 4), inside, "row 4 at x {x}");
        assert_eq!(canvas.get(x, 22), inside, "row 22 at x {x}");
    }
    for y in 4..23 {
        assert_eq!(canvas.get(3, y), line, "left line at y {y}");
        assert_eq!(canvas.get(122, y), line, "right line at y {y}");
        assert_eq!(canvas.get(4, y), ring, "left ring at y {y}");
        assert_eq!(canvas.get(104, y), ring, "the ring's right side at y {y}");
        assert_eq!(canvas.get(105, y), white, "the well's left side at y {y}");
        assert_eq!(canvas.get(121, y), white, "the well's right side at y {y}");
    }
    assert_eq!(canvas.get(5, 5), face, "face inside the ring");
    assert_eq!(canvas.get(103, 21), face, "face inside the ring");
    let mut drop = Canvas::new(126, 27);
    crate::look::widgets::draw_combo_drop(&mut drop, &p, l.drop, false, Interaction::Idle, false);
    for y in 5..22 {
        for x in 106..121 {
            // The button's round corners let what lies under it through.
            if (x - 106).min(120 - x) < 2 && (y - 5).min(21 - y) < 2 {
                continue;
            }
            assert_eq!(
                canvas.get(x, y),
                drop.get(x, y),
                "greyed drop at ({x}, {y})"
            );
        }
    }
}

/// A greyed 75 px Position combo on a 386x495
/// page: the C9C7BA line, the F5F4EA ring, then one ring of the page
/// itself around a face interior, on the left and right of the text
/// part and above and below it. On the dialog that page ring is face.
#[test]
fn a_greyed_blue_combo_on_a_page_rings_its_face_with_the_page() {
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
    let text = TextRenderer::load(&FontConfig::default());
    let face = theme.colors.button_face;
    let p = theme.paint();
    let page = Rect::new(9, 49, 386, 495);
    let mut c = Combo::new(&["Center", "Tile", "Stretch"], 2, 8);
    c.enabled = false;
    let l = layout(
        &c,
        Rect::new(306, 308, 75, COMBO_H),
        &theme.look.controls_at_100(),
    );
    let mut bare = Canvas::new(400, 560);
    bare.fill_rect(bare.bounds(), face);
    crate::look::widgets::draw_page(&mut bare, &p, page);
    let mut on_page = bare.clone();
    let mut on_dialog = Canvas::new(400, 560);
    on_dialog.fill_rect(on_dialog.bounds(), face);
    for (canvas, paint) in [(&mut on_page, p.on_page(page)), (&mut on_dialog, p)] {
        draw(
            canvas,
            &text,
            &paint,
            &c,
            &l,
            false,
            false,
            Caret::Unfocused,
            ComboLit::IDLE,
            11,
        );
    }
    let greyed = crate::blue::Variant::Blue.scheme().edit_border.disabled;
    let (line, ring, white, facev) = (
        greyed.rim.argb(),
        greyed.inner.argb(),
        0xFFFF_FFFF,
        face.argb(),
    );
    let well = l.drop.x - 1;
    // Across the text part, row by row down its left edge: line,
    // ring, page, face.
    assert_eq!(l.field.bottom(), 329);
    for y in 311..326 {
        let row: Vec<u32> = (306..310).map(|x| on_page.get(x, y)).collect();
        assert_eq!(
            row,
            [line, ring, bare.get(308, y), facev],
            "left edge at y {y}"
        );
        let row: Vec<u32> = (well - 3..=well).map(|x| on_page.get(x, y)).collect();
        assert_eq!(
            row,
            [facev, bare.get(well - 2, y), ring, white],
            "right of the text at y {y}"
        );
        assert_eq!(
            on_dialog.get(308, y),
            facev,
            "on the dialog the ring is face at y {y}"
        );
    }
    for x in 308..well - 1 {
        let col: Vec<u32> = (308..311).map(|y| on_page.get(x, y)).collect();
        assert_eq!(col, [line, ring, bare.get(x, 310)], "top edge at x {x}");
        let col: Vec<u32> = (326..329).map(|y| on_page.get(x, y)).collect();
        assert_eq!(col, [bare.get(x, 326), ring, line], "bottom edge at x {x}");
    }
    // A value longer than the field leaves the ring's right column to
    // the page: "Reprise Classic" in combos 50 to 80 px wide, so some
    // glyph's ink reaches the text rect's last column.
    let mut long = Combo::new(&["Reprise Classic"], 0, 8);
    long.enabled = false;
    for w in 50..80 {
        let l = layout(
            &long,
            Rect::new(306, 308, w, COMBO_H),
            &theme.look.controls_at_100(),
        );
        let mut c = bare.clone();
        draw(
            &mut c,
            &text,
            &p.on_page(page),
            &long,
            &l,
            false,
            false,
            Caret::Unfocused,
            ComboLit::IDLE,
            11,
        );
        let ring_x = l.drop.x - 3;
        for y in 311..326 {
            assert_eq!(
                c.get(ring_x, y),
                bare.get(ring_x, y),
                "{w} px: the ring at y {y} is the page"
            );
        }
    }
    assert_eq!(
        on_page.get(308, 320),
        0xFFF6_F4EE,
        "the page's own pixel at row 320"
    );
}

#[test]
fn a_classic_combo_frame_is_the_field_frame_in_both_states() {
    let theme = Theme::default();
    let p = classic_paint(&theme.colors, 1);
    let r = Rect::new(2, 2, 60, 21);
    for (enabled, fill) in [(true, p.cs.window), (false, p.cs.button_face)] {
        let (mut a, mut b) = (Canvas::new(64, 25), Canvas::new(64, 25));
        let look = ComboLook {
            enabled,
            focused: false,
            ptr: Interaction::Idle,
            editable: false,
        };
        draw_combo_frame(&mut a, &p, r, Rect::new(44, 4, 16, 17), fill, look);
        crate::classic::widgets::draw_field_frame(&mut b, &p, r, fill);
        assert!(
            a == b,
            "Classic's combo frame (enabled {enabled}) is its sunken edge"
        );
    }
}

#[test]
fn an_editable_combo_starts_its_text_6_px_into_the_field() {
    let mut c = Combo::new(&["notepad"], 0, 3);
    c.edit = Some(TextEdit::new("notepad", false));
    let field = Rect::new(24, 119, 192, COMBO_H);
    let l = layout(&c, field, &ControlMetrics::CLASSIC);
    assert_eq!(l.text, Rect::new(30, 122, 166, 15));
}

/// An editable combo over a history: Down from typed text starts at
/// the newest item, a step or a pick puts the item's text in the
/// field selected, the list opens on the item the field holds, and
/// the frame's bottom pixel under the last row in view is no row.
#[test]
fn an_editable_combo_steps_its_field_through_the_items() {
    let mut c = Combo::new(&["notepad", "mspaint", "calc", "cmd"], 0, 3);
    c.edit = Some(TextEdit::new("typed", false));
    let text = |c: &Combo| c.edit.as_ref().unwrap().text().to_string();
    assert!(!c.step(false), "Up from typed text does nothing");
    assert!(c.step(true));
    assert_eq!(text(&c), "notepad");
    assert!(c.edit.as_ref().unwrap().all_selected());
    assert!(c.step(true));
    assert_eq!(text(&c), "mspaint");
    assert!(c.toggle());
    assert_eq!((c.open, c.top), (Some(1), 0));
    c.step(true);
    c.step(true);
    assert_eq!((c.open, c.top, text(&c)), (Some(3), 1, "cmd".to_string()));
    let lay = layout(&c, Rect::new(0, 0, 100, COMBO_H), &ControlMetrics::CLASSIC);
    assert_eq!(hit(&c, &lay, 5, lay.list.bottom() - 2), Some(Hit::Row(3)));
    assert_eq!(hit(&c, &lay, 5, lay.list.bottom() - 1), None);
    assert!(c.pick(0));
    assert_eq!((c.open, text(&c)), (None, "notepad".to_string()));
}

#[test]
fn keys_pick_directly_when_closed_and_move_the_highlight_when_open() {
    let mut c = combo();
    assert!(c.step(true));
    assert_eq!(c.selected, 1);
    assert!(!c.step(false) || c.selected == 0);
    assert!(c.jump(true));
    assert_eq!(c.selected, 2);
    assert!(c.toggle());
    assert_eq!(c.open, Some(2));
    assert!(!c.step(false));
    assert_eq!((c.open, c.selected), (Some(1), 2));
    assert!(c.take());
    assert_eq!((c.open, c.selected), (None, 1));
    c.enabled = false;
    assert!(!c.toggle());
    assert!(!c.step(true));
}

#[test]
fn a_greyed_row_is_skipped_refused_and_drawn_grey() {
    let mut c = combo();
    c.items[1].greyed = true;
    assert!(c.step(true));
    assert_eq!(c.selected, 2, "Down steps over the greyed row");
    assert!(c.step(false));
    assert_eq!(c.selected, 0, "and Up back over it");
    c.items[0].greyed = true;
    c.selected = 2;
    assert!(!c.jump(false), "Home stops at the first row not greyed");
    assert_eq!(c.selected, 2);
    assert!(c.toggle());
    assert!(!c.pick(1));
    assert_eq!((c.open, c.selected), (Some(2), 2), "the list stays open");

    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let cs = &theme.colors;
    let rows = c.items.len();
    let list = Rect::new(
        0,
        0,
        120,
        rows as i32 * ControlMetrics::CLASSIC.combo_row + 2,
    );
    let mut canvas = Canvas::new(120, list.height as u32);
    draw_list(
        &mut canvas,
        &text,
        &classic_paint(cs, 1),
        &c.items,
        None,
        0,
        rows,
        list,
        None,
        None,
        11,
    );
    let inks = |row: i32| {
        let r = Rect::new(
            1,
            1 + row * ControlMetrics::CLASSIC.combo_row,
            118,
            ControlMetrics::CLASSIC.combo_row,
        );
        (r.x..r.right())
            .flat_map(|x| (r.y..r.bottom()).map(move |y| (x, y)))
            .map(|(x, y)| canvas.get(x, y))
            .filter(|&p| p != cs.window.argb())
            .collect::<std::collections::HashSet<_>>()
    };
    assert!(inks(1).contains(&cs.gray_text.argb()));
    assert!(!inks(1).contains(&cs.button_text.argb()));
    assert!(inks(2).contains(&cs.button_text.argb()));
}

#[test]
fn draws_the_field_highlight_and_button_pixels() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let cs = &theme.colors;
    let c = combo();
    let field = Rect::new(24, 119, 192, COMBO_H);
    let l = layout(&c, field, &ControlMetrics::CLASSIC);
    let mut canvas = Canvas::new(240, 160);
    canvas.fill_rect(canvas.bounds(), cs.button_face);
    draw(
        &mut canvas,
        &text,
        &classic_paint(cs, 1),
        &c,
        &l,
        true,
        true,
        Caret::Unfocused,
        ComboLit::IDLE,
        11,
    );
    // The sunken edge, the highlight with its dots, the raised button.
    assert_eq!(canvas.get(24, 119), cs.button_shadow.argb());
    assert_eq!(canvas.get(25, 120), cs.button_dk_shadow.argb());
    assert_eq!(canvas.get(26, 121), cs.window.argb());
    assert_eq!(canvas.get(27, 122), Color::rgb(245, 219, 149).argb());
    assert_eq!(canvas.get(28, 122), cs.button_text.argb());
    assert_eq!(canvas.get(100, 130), cs.hilight.argb());
    assert_eq!(canvas.get(198, 121), cs.button_face.argb());
    assert_eq!(canvas.get(199, 122), cs.button_hilight.argb());
    assert_eq!(canvas.get(213, 121), cs.button_dk_shadow.argb());
    assert_eq!(canvas.get(212, 136), cs.button_shadow.argb());
    assert_eq!(canvas.get(205, 127), cs.button_text.argb(), "arrow tip row");
    assert_eq!(canvas.get(215, 130), cs.button_hilight.argb());
    // Without the focus the item is plain; disabled it is face and etched.
    let mut plain = Canvas::new(240, 160);
    draw(
        &mut plain,
        &text,
        &classic_paint(cs, 1),
        &c,
        &l,
        false,
        false,
        Caret::Unfocused,
        ComboLit::IDLE,
        11,
    );
    assert_eq!(plain.get(100, 130), cs.window.argb());
    let mut off = c.clone();
    off.enabled = false;
    let mut dis = Canvas::new(240, 160);
    draw(
        &mut dis,
        &text,
        &classic_paint(cs, 1),
        &off,
        &l,
        false,
        false,
        Caret::Unfocused,
        ComboLit::IDLE,
        11,
    );
    assert_eq!(dis.get(180, 130), cs.button_face.argb());
    assert_eq!(dis.get(205, 127), cs.button_shadow.argb());
    assert_eq!(
        dis.get(209, 128),
        cs.button_hilight.argb(),
        "greyed arrow copy"
    );
    // Focused by a click: the highlight stays, the dots do not. They
    // wait until the keyboard is used, so the highlight's top edge
    // runs solid.
    let mut nocue = Canvas::new(240, 160);
    nocue.fill_rect(nocue.bounds(), cs.button_face);
    draw(
        &mut nocue,
        &text,
        &classic_paint(cs, 1),
        &c,
        &l,
        true,
        false,
        Caret::Unfocused,
        ComboLit::IDLE,
        11,
    );
    assert_eq!(nocue.get(100, 130), cs.hilight.argb(), "still highlighted");
    let edge = l.highlight;
    for x in edge.x..edge.right() {
        assert_eq!(
            nocue.get(x, edge.y),
            cs.hilight.argb(),
            "no dot at {x} on the highlight's top edge"
        );
    }
    // With the cue the same edge is dotted.
    assert!((edge.x..edge.right()).any(|x| canvas.get(x, edge.y) == cs.button_text.argb()));
}

#[test]
fn a_click_at_scale_2_lands_on_the_character_drawn_there() {
    let text = TextRenderer::load(&FontConfig::default());
    let (s, px) = (2, 22);
    let mut c = combo();
    c.edit = Some(TextEdit::new(
        "C:\\Documents and Settings\\All Users",
        false,
    ));
    let lay = layout(&c, Rect::new(0, 0, 120, COMBO_H), &ControlMetrics::CLASSIC);
    let theme = Theme::default();
    let mut canvas = Canvas::new(240, 2 * COMBO_H as u32);
    let p = classic_paint(&theme.colors, s);
    let caret = Caret::new(true, true);
    draw(
        &mut canvas,
        &text,
        &p,
        &c,
        &lay,
        false,
        false,
        Caret::Unfocused,
        ComboLit::IDLE,
        px,
    );
    assert_eq!(
        c.first.get(),
        0,
        "without the focus the field shows its start"
    );
    assert_eq!(index_at(&c, &lay, &text, px, s, lay.text.x), 0);
    draw(
        &mut canvas,
        &text,
        &p,
        &c,
        &lay,
        true,
        false,
        caret,
        ComboLit::IDLE,
        px,
    );
    let edit = c.edit.as_ref().unwrap();
    let tr = lay.text.scaled(s);
    let first = c.first.get();
    assert_eq!(first, edit_first_visible(&text, edit, tr.width, px, 0));
    assert!(
        first > 0,
        "the caret at the end scrolls the start out of view"
    );
    let k = first + 3;
    let dx = tr.x + text.measure(&edit.text()[first..k], false, px);
    assert_eq!(index_at(&c, &lay, &text, px, s, dx / s), k);
}

#[test]
fn a_shell_row_highlight_ends_one_px_past_its_label_at_scale_2() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let cs = &theme.colors;
    let (s, px) = (2, 22);
    let items = [ListItem::shell("Harbor", Some(Canvas::new(32, 32)), 0)];
    let mut c = Canvas::new(400, 40);
    let list = Rect::new(0, 0, 200, SHELL_ROW_H + 2);
    draw_list(
        &mut c,
        &text,
        &classic_paint(cs, s),
        &items,
        Some(0),
        0,
        1,
        list,
        None,
        None,
        px,
    );
    // The label starts at the frame, the icon inset and the icon with
    // its gap: (1 + 3 + 16 + 4) px, scaled.
    let tx = (1 + LIST_ICON_X + 16 + ICON_GAP) * s;
    let right = tx + text.measure("Harbor", false, px) + s;
    let mid = SHELL_ROW_H * s / 2;
    assert_ne!(
        c.get(right - 1, mid),
        cs.window.argb(),
        "the ring on the highlight's last column"
    );
    assert_eq!(
        c.get(right, mid),
        cs.window.argb(),
        "white past the highlight"
    );
}

#[test]
fn a_greyed_shell_row_draws_its_icon_at_half() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let red = Color::rgb(0xFF, 0, 0);
    let mut icon = Canvas::new(16, 16);
    icon.fill_rect(Rect::new(0, 0, 16, 16), red);
    let items = [
        ListItem::shell("Desktop", Some(icon.clone()), 0),
        ListItem {
            greyed: true,
            ..ListItem::shell("Gone", Some(icon), 0)
        },
    ];
    let list = Rect::new(0, 0, 200, 2 * SHELL_ROW_H + 2);
    let mut c = Canvas::new(200, list.height as u32);
    let p = classic_paint(&theme.colors, 1);
    let px = theme.fonts.size_px;
    draw_list(&mut c, &text, &p, &items, None, 0, 2, list, None, None, px);
    let x = 1 + LIST_ICON_X + 8;
    let (live, greyed) = (c.get(x, 1 + 8), c.get(x, 1 + SHELL_ROW_H + 8));
    assert_eq!(live, red.argb(), "a live row's icon as it is");
    let mut dot = Canvas::new(1, 1);
    dot.fill_rect(dot.bounds(), red);
    let mut half = Canvas::new(1, 1);
    half.fill_rect(half.bounds(), theme.colors.window);
    half.blit_over_faded(0, 0, &dot, 1, 2);
    assert_eq!(
        greyed,
        half.get(0, 0),
        "a greyed row's icon at half over the window"
    );
}

#[test]
fn grown_shell_rows_grow_and_centre_their_icons() {
    let text = TextRenderer::load(&FontConfig::default());
    let red = Color::rgb(0xFF, 0, 0);
    let mut icon = Canvas::new(16, 16);
    icon.fill_rect(Rect::new(0, 0, 16, 16), red);
    let items = [
        ListItem::shell("Desktop", Some(icon.clone()), 0),
        ListItem::shell("Documents", Some(icon), 1),
    ];
    for (pct, row_h) in [(100, 16), (150, 25), (200, 32)] {
        let theme = Theme::default().with_text_size(pct);
        let combo = Combo::with_items(items.to_vec(), 0, 4);
        assert_eq!(combo.row_h(&theme.controls()), row_h, "{pct}%");
        let list = Rect::new(0, 0, 200, 2 * row_h + 2);
        let mut c = Canvas::new(200, list.height as u32);
        let p = Paint {
            text: theme.text,
            ..classic_paint(&theme.colors, 1)
        };
        let px = theme.fonts.size_px;
        draw_list(
            &mut c,
            &text,
            &p,
            &items,
            Some(1),
            0,
            2,
            list,
            None,
            None,
            px,
        );
        let x = 1 + LIST_ICON_X + INDENT_STEP;
        let dy = (row_h - 16) / 2;
        let top = 1 + row_h + dy;
        assert_eq!(c.get(x, top), red.argb(), "{pct}%: icon top");
        assert_eq!(c.get(x, top + 15), red.argb(), "{pct}%: icon bottom");
        if dy > 0 {
            assert_ne!(c.get(x, top - 1), red.argb(), "{pct}%: above the icon");
            assert_ne!(c.get(x, top + 16), red.argb(), "{pct}%: under the icon");
        }
        let tx = x + 16 + ICON_GAP;
        let tw = text.measure("Documents", false, px);
        let lit: Vec<i32> = (0..list.height)
            .filter(|&y| (tx..tx + tw).any(|x| c.get(x, y) == theme.colors.hilight.argb()))
            .collect();
        assert_eq!(lit.first(), Some(&(2 + row_h)), "{pct}%: highlight top");
        assert_eq!(lit.last(), Some(&(2 * row_h)), "{pct}%: highlight bottom");
    }
}

/// A shell list whose icons are 32 px (a grown Look in folder) draws them whole in 32 px
/// rows with the labels past them; 16 px icons keep their 16 px column.
#[test]
fn a_shell_list_widens_its_icon_column_for_larger_icons() {
    let text = TextRenderer::load(&FontConfig::default());
    let red = Color::rgb(0xFF, 0, 0);
    let theme = Theme::default().with_text_size(200);
    let p = Paint {
        text: theme.text,
        ..classic_paint(&theme.colors, 1)
    };
    let px = theme.fonts.size_px;
    for side in [16, 32] {
        let mut icon = Canvas::new(side as u32, side as u32);
        icon.fill_rect(Rect::new(0, 0, side, side), red);
        let items = [ListItem::shell("W", Some(icon), 0)];
        let list = Rect::new(0, 0, 200, 32 + 2);
        let mut c = Canvas::new(200, list.height as u32);
        draw_list(&mut c, &text, &p, &items, None, 0, 1, list, None, None, px);
        let reds: Vec<i32> = (0..200)
            .filter(|&x| (0..list.height).any(|y| c.get(x, y) == red.argb()))
            .collect();
        let x = 1 + LIST_ICON_X;
        let left = x;
        assert_eq!(reds.first(), Some(&left), "{side} px: icon left");
        assert_eq!(
            reds.last(),
            Some(&(left + side - 1)),
            "{side} px: icon right"
        );
        let ink = (left + side..199).find(|&x| {
            (1..list.height - 1).any(|y| c.get(x, y) == theme.colors.button_text.argb())
        });
        assert!(
            ink.is_some_and(|i| i >= x + side + ICON_GAP),
            "{side} px: the label starts past the icon, got {ink:?}"
        );
    }
}

fn run_box(value: &str) -> (Combo, Layout) {
    let mut c = combo();
    c.edit = Some(TextEdit::new(value, false));
    let lay = layout(&c, Rect::new(0, 0, 120, COMBO_H), &ControlMetrics::CLASSIC);
    (c, lay)
}

#[test]
fn text_dropped_on_an_editable_field_lands_at_the_drop_caret_selected() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let (mut c, lay) = run_box("foot");
    assert!(
        !c.drag_over(&lay, lay.drop.x + 2, 10),
        "the drop button takes nothing"
    );
    assert!(c.drop_x.is_none());
    let x = lay.text.x + text.measure("fo", false, px);
    assert!(c.drag_over(&lay, x, 10));
    assert!(c.drop_text(
        &lay,
        &crate::textedit::DropLine::Text("X".into()),
        &text,
        px
    ));
    let edit = c.edit.as_ref().unwrap();
    assert_eq!(edit.text(), "foXot");
    assert_eq!(edit.selected_text(), "X");
    assert!(c.drop_x.is_none(), "the drop ends the drag");
}

#[test]
fn a_plain_open_or_greyed_combo_takes_no_drop() {
    let lay = layout(
        &combo(),
        Rect::new(0, 0, 120, COMBO_H),
        &ControlMetrics::CLASSIC,
    );
    assert!(!combo().drag_over(&lay, 20, 10), "a pick list has no caret");
    let (mut c, lay) = run_box("x");
    c.open = Some(0);
    assert!(!c.drag_over(&lay, 20, 10));
    let (mut c, lay) = run_box("x");
    c.enabled = false;
    assert!(!c.drag_over(&lay, 20, 10));
}

#[test]
fn a_drag_resting_at_the_fields_edge_scrolls_it_and_the_drop_caret_shows() {
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    let (mut c, lay) = run_box("/usr/share/applications/org.example.Long.desktop");
    let shot = |c: &Combo| {
        let mut canvas = Canvas::new(120, COMBO_H as u32);
        let caret = Caret::new(false, true);
        draw(
            &mut canvas,
            &text,
            &classic_paint(cs, 1),
            c,
            &lay,
            true,
            false,
            caret,
            ComboLit::IDLE,
            px,
        );
        canvas
    };
    shot(&c);
    let end = c.first.get();
    assert!(end > 0, "the caret at the end scrolled the start away");
    assert!(c.drag_over(&lay, lay.text.x + 1, 10));
    assert_eq!(c.drag_scroll(&lay, &text, px), Some(end - 1));
    assert!(c.drag_tick(&lay, &text, px));
    let before = shot(&c);
    assert_eq!(c.first.get(), end - 1, "the draw keeps the scrolled view");
    let x = lay.text.x + 30;
    c.drag_over(&lay, x, 10);
    let after = shot(&c);
    c.drag_leave();
    let plain = shot(&c);
    assert_eq!(
        c.first.get(),
        end,
        "without a drag the caret pins the view again"
    );
    let changed: Vec<(i32, i32)> = (0..COMBO_H)
        .flat_map(|y| (0..120).map(move |x| (x, y)))
        .filter(|&(x, y)| before.get(x, y) != after.get(x, y))
        .collect();
    let mut cols: Vec<i32> = changed.iter().map(|&(x, _)| x).collect();
    cols.dedup();
    cols.sort();
    cols.dedup();
    assert_eq!(
        cols.len(),
        2,
        "the drop caret moved from one column to another: {cols:?}"
    );
    assert!(
        [lay.text.x - 1, lay.text.x].contains(&cols[0]),
        "the field's left edge, where it rested, or beside a stem there: {cols:?}"
    );
    assert!(
        (x - 4..=x + 4).contains(&cols[1]),
        "near the pointer: {cols:?}"
    );
    let bar = changed.iter().filter(|&&(cx, _)| cx == cols[1]);
    assert!(
        bar.clone()
            .all(|&(cx, cy)| after.get(cx, cy) == cs.button_text.argb())
    );
    assert!(bar.count() >= 8, "a line tall");
    assert_ne!(plain.pixels, after.pixels);
}

/// Whether the ink on `back` in `r` ends in dots: the last 7 columns that ink anything (two
/// dots) ink at most two rows, where a letter cut at the edge would ink many.
fn ends_in_dots(c: &Canvas, r: Rect, back: u32) -> bool {
    let inked: Vec<(i32, i32)> = (r.x..r.right())
        .flat_map(|x| (r.y..r.bottom()).map(move |y| (x, y)))
        .filter(|&(x, y)| c.get(x, y) != back)
        .collect();
    let last = inked.iter().map(|p| p.0).max().unwrap_or(r.x);
    let rows: std::collections::HashSet<i32> = inked
        .iter()
        .filter(|p| p.0 > last - 7)
        .map(|p| p.1)
        .collect();
    !inked.is_empty() && rows.len() <= 2
}

#[test]
fn a_value_or_row_wider_than_its_room_ends_in_an_ellipsis() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let cs = &theme.colors;
    let long = "Images (*.png, *.jpg, *.jpeg, *.gif, *.bmp, *.webp, *.svg)";
    let c = Combo::new(&[long, "All Files"], 0, 2);
    let l = layout(&c, Rect::new(0, 0, 160, COMBO_H), &ControlMetrics::CLASSIC);
    let mut canvas = Canvas::new(160, COMBO_H as u32);
    let p = classic_paint(cs, 1);
    draw(
        &mut canvas,
        &text,
        &p,
        &c,
        &l,
        false,
        true,
        Caret::Unfocused,
        ComboLit::IDLE,
        11,
    );
    assert!(ends_in_dots(&canvas, l.text, cs.window.argb()), "the field");

    let list = Rect::new(0, 0, 160, 2 * ControlMetrics::CLASSIC.combo_row + 2);
    let mut canvas = Canvas::new(160, list.height as u32);
    draw_list(
        &mut canvas,
        &text,
        &p,
        &c.items,
        None,
        0,
        2,
        list,
        None,
        None,
        11,
    );
    let first = Rect::new(1, 1, 158, ControlMetrics::CLASSIC.combo_row);
    assert!(
        ends_in_dots(&canvas, first, cs.window.argb()),
        "the first row"
    );
}

#[test]
fn a_key_picks_on_a_closed_combo_and_moves_the_highlight_on_an_open_one() {
    use crate::controls::form::Key;
    let mut c = combo();
    assert_eq!(c.key(Key::Down), Act::Picked(1));
    assert_eq!(c.key(Key::Right), Act::Picked(2));
    assert_eq!(c.key(Key::End), Act::None, "already the last row");
    assert_eq!(c.key(Key::PageUp), Act::Picked(0));
    assert_eq!(c.key(Key::Drop), Act::Redraw);
    assert_eq!(c.open, Some(0));
    assert_eq!(c.key(Key::End), Act::Redraw);
    assert_eq!(
        (c.open, c.selected),
        (Some(2), 0),
        "the pick waits for Enter"
    );
    assert_eq!(c.key(Key::Left), Act::None, "Left is not a list key");
    assert_eq!(c.key(Key::Enter), Act::Picked(2));
    assert_eq!(c.open, None);
    for close in [Key::Escape, Key::Drop, Key::Tab { back: false }] {
        c.toggle();
        c.key(Key::Up);
        assert_eq!(c.key(close.clone()), Act::Redraw);
        assert_eq!((c.open, c.selected), (None, 2), "{close:?} closes the list");
    }
}

#[test]
fn a_letter_finds_the_next_row_it_starts_skipping_greyed_rows() {
    use crate::controls::form::Key;
    let mut c = Combo::new(&["Slate", "Harbor", "Sand", "Spruce"], 0, 8);
    c.items[2].greyed = true;
    assert_eq!(c.key(Key::Char('s')), Act::Picked(3), "Sand is greyed");
    assert_eq!(c.key(Key::Char('S')), Act::Picked(0), "the search wraps");
    assert_eq!(c.key(Key::Char('s')), Act::Picked(3));
    let apart = |c: &mut Combo| c.typed = Default::default();
    apart(&mut c);
    assert_eq!(c.key(Key::Char('h')), Act::Picked(1));
    assert_eq!(
        c.key(Key::Char('h')),
        Act::Redraw,
        "the only H row stays picked"
    );
    assert_eq!(c.key(Key::Char('x')), Act::Redraw, "a typo in a name");
    apart(&mut c);
    assert_eq!(c.key(Key::Char('x')), Act::None, "no row: the host's key");
    c.toggle();
    apart(&mut c);
    assert_eq!(c.key(Key::Char('s')), Act::Redraw);
    assert_eq!(
        (c.open, c.selected),
        (Some(3), 1),
        "an open list moves its highlight"
    );
    assert_eq!(c.key(Key::Enter), Act::Picked(3));
}

#[test]
fn a_sign_in_a_name_typed_on_a_combo_tells_its_rows_apart() {
    use crate::controls::form::Key;
    let layouts = ["English (Australia)", "English (US)"];
    let schemes = ["High Contrast #1", "High Contrast #2"];
    for (rows, text) in [(layouts, "english(us"), (schemes, "highcontrast#2")] {
        for open in [false, true] {
            let mut c = Combo::new(&rows, 1, 8);
            if open {
                c.toggle();
            }
            for ch in text.chars() {
                c.key(Key::Char(ch));
            }
            assert_eq!(c.open.unwrap_or(c.selected), 1, "{text}, open {open}");
        }
    }
    let mut c = Combo::new(&layouts, 0, 8);
    assert_eq!(c.key(Key::Char('(')), Act::None, "no row: the host's key");
}

#[test]
fn an_editable_combo_leaves_its_editing_keys_to_the_field() {
    use crate::controls::form::Key;
    let mut c = combo();
    c.edit = Some(TextEdit::new("typed", false));
    for k in [Key::Char('s'), Key::Home, Key::End, Key::Left, Key::Right] {
        assert_eq!(c.key(k.clone()), Act::None, "closed {k:?}");
    }
    assert_eq!(c.key(Key::Down), Act::Picked(0));
    c.toggle();
    for k in [Key::Char('s'), Key::Home, Key::End] {
        assert_eq!(c.key(k.clone()), Act::None, "open {k:?}");
    }
    c.key(Key::Down);
    assert_eq!(c.key(Key::Enter), Act::Redraw);
    assert_eq!(
        (c.open, c.text()),
        (None, "Slate"),
        "Enter closes the list on the text the highlight filled in"
    );
}

#[test]
fn a_list_dropped_within_room_goes_under_its_field_else_over_it_else_where_more_rows_fit() {
    let cm = ControlMetrics::CLASSIC;
    let names: Vec<String> = (0..20).map(|i| format!("item {i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut c = Combo::new(&refs, 12, 8);
    let row = c.row_h(&cm);
    let full = 8 * row + 2;
    let at = |c: &Combo, field: Rect| {
        let l = layout(c, field, &cm).list;
        (l.y, l.height)
    };
    let room = Rect::new(0, 0, 400, 600);
    let field = Rect::new(10, 100, 200, COMBO_H);
    assert!(c.toggle());
    c.drop_within(field, &cm, room, 8);
    assert_eq!(
        at(&c, field),
        (field.bottom(), full),
        "eight rows under the field"
    );
    assert_eq!(c.top, 12 - 7, "the picked row shows at the bottom");
    let low = Rect::new(10, 560, 200, COMBO_H);
    c.drop_within(low, &cm, room, 8);
    assert_eq!(
        at(&c, low),
        (low.y - full, full),
        "eight rows over a field near the bottom"
    );
    let mid = Rect::new(10, 4 * row + 2, 200, COMBO_H);
    let tight = Rect::new(0, 0, 400, mid.bottom() + 5 * row + 2);
    c.drop_within(mid, &cm, tight, 8);
    assert_eq!(
        at(&c, mid),
        (mid.bottom(), 5 * row + 2),
        "the five rows that fit under it, more than the four over it"
    );
    let mut few = Combo::new(&["a", "b"], 0, 8);
    assert!(few.toggle());
    few.drop_within(field, &cm, room, 8);
    assert_eq!(
        at(&few, field),
        (field.bottom(), 2 * row + 2),
        "as many rows as it has"
    );
}

/// At 150% text an open plain list's text starts where the closed field's does, in each
/// interface at scale 1 and 2.
#[test]
fn a_grown_open_lists_text_starts_under_the_fields() {
    use crate::interface::Interface;
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(look).with_text_size(150);
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        let mut combo = Combo::new(&["Blue", "Olive Green"], 0, 4);
        let field = Rect::new(0, 0, 160, theme.text.len(COMBO_H));
        let lay = layout(&combo, field, &cm);
        for s in [1, 2] {
            let p = Paint { s, ..theme.paint() };
            let px = theme.fonts.size_px * s as u32;
            let h = lay.list.bottom() + 2;
            let mut c = Canvas::new((field.width * s) as u32, (h * s) as u32);
            draw(
                &mut c,
                &text,
                &p,
                &combo,
                &lay,
                false,
                false,
                Caret::default(),
                ComboLit::default(),
                px,
            );
            combo.open = Some(0);
            draw_list(
                &mut c,
                &text,
                &p,
                &combo.items,
                None,
                0,
                2,
                lay.list,
                None,
                None,
                px,
            );
            combo.open = None;
            let ink = theme.colors.button_text.argb();
            let left = |r: Rect| {
                let r = r.scaled(s);
                (r.x..r.right()).find(|&x| (r.y..r.bottom()).any(|y| c.get(x, y) == ink))
            };
            let row = Rect::new(lay.list.x + 2, lay.list.y + 1, 60, lay.row_h);
            let shown = Rect::new(field.x + 3, field.y + 3, 60, field.height - 6);
            assert_eq!(left(row), left(shown), "{look:?} x{s}");
            got.push((format!("{look:?} {s}"), crate::pins::fnv(&c)));
        }
    }
    crate::pins::check("combo/grown_list_text", &got);
}

#[test]
fn a_refill_keeps_the_pick_the_open_lists_highlight_and_its_first_row_on_their_values() {
    let mut c = Combo::new(&["Default"], 0, 8);
    c.select_value("Theme 05");
    assert_eq!(c.added_at, Some(1), "the kept value shows as an added row");
    assert!(c.toggle());
    let rows: Vec<String> = std::iter::once("Default".to_string())
        .chain((0..20).map(|i| format!("Theme {i:02}")))
        .collect();
    let from = Combo::new(&rows.iter().map(String::as_str).collect::<Vec<_>>(), 0, 8);
    c.refill(&from);
    assert_eq!(c.items.len(), 21, "no row is added twice");
    assert_eq!(c.added_at, None);
    assert_eq!(c.value(), "Theme 05");
    assert_eq!(c.open, Some(6), "the highlight stays on the picked row");
    assert!(c.top <= 6 && 6 < c.top + 8, "the highlighted row shows");

    c.open = Some(15);
    c.top = 10;
    let mut fewer = from.clone();
    fewer.items.remove(3);
    c.refill(&fewer);
    assert_eq!((c.open, c.top), (Some(14), 9), "both follow their rows");
    c.open = None;
    let mut added = Combo::new(&["Default"], 0, 8);
    added.select_value("Theme 09");
    c.refill(&added);
    assert!(
        c.items.iter().all(|i| i.text != "Theme 09"),
        "not from's added row"
    );
    assert_eq!(c.value(), "Theme 05", "a pick the rows lack is added");
    assert_eq!((c.items.len(), c.open, c.top), (2, None, 0));
}

#[test]
fn swatch_rows_box_their_colours_and_the_field_shows_the_picked_one() {
    use crate::interface::Interface;
    let red = Color::rgb(0xC0, 0x20, 0x20);
    let green = Color::rgb(0x20, 0xA0, 0x40);
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(look);
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        let items = vec![
            ListItem::new("Ruby").with_swatch(Some(red)),
            ListItem::new("Leaf").with_swatch(Some(green)),
            ListItem::new("Custom..."),
        ];
        let combo = Combo::with_items(items, 1, 4);
        let field = Rect::new(0, 0, 140, COMBO_H);
        let lay = layout(&combo, field, &cm);
        let icon = lay
            .icon
            .expect("the picked row's swatch takes the icon's place");
        assert!(
            lay.text.x > icon.right(),
            "{look:?}: the text after the swatch"
        );
        for s in [1, 2] {
            let p = Paint { s, ..theme.paint() };
            let px = theme.fonts.size_px * s as u32;
            let h = lay.list.bottom() + 2;
            let mut c = Canvas::new((field.width * s) as u32, (h * s) as u32);
            draw(
                &mut c,
                &text,
                &p,
                &combo,
                &lay,
                false,
                false,
                Caret::default(),
                ComboLit::default(),
                px,
            );
            draw_list(
                &mut c,
                &text,
                &p,
                &combo.items,
                Some(0),
                0,
                4,
                lay.list,
                None,
                None,
                px,
            );
            let mid = |r: Rect| c.get(r.x * s + r.width * s / 2, r.y * s + r.height * s / 2);
            let ink = theme.colors.window_text.argb();
            assert_eq!(mid(icon), green.argb(), "{look:?} x{s}: the field's swatch");
            assert_eq!(
                c.get(icon.x * s, icon.y * s + icon.height * s / 2),
                ink,
                "{look:?} x{s}: the swatch's frame"
            );
            let row = |i: i32| {
                let y = lay.list.y + 1 + i * lay.row_h;
                Rect::new(lay.list.x + FIELD_PAD, y + 1, lay.row_h, lay.row_h - 2)
            };
            assert_eq!(
                mid(row(0)),
                red.argb(),
                "{look:?} x{s}: a highlighted row's swatch"
            );
            assert_eq!(
                c.get(row(0).x * s - 1, row(0).y * s),
                theme.colors.hilight.argb(),
                "{look:?} x{s}: the highlight takes the whole row"
            );
            assert_eq!(mid(row(1)), green.argb(), "{look:?} x{s}");
            assert_eq!(
                mid(row(2)),
                theme.colors.window.argb(),
                "{look:?} x{s}: a row without a swatch leaves its box empty"
            );
            assert_eq!(icon.x, row(1).x, "{look:?}: the swatches line up");
            let text = theme.colors.button_text.argb();
            let left = |r: Rect| {
                let r = r.scaled(s);
                (r.x..r.right()).find(|&x| (r.y..r.bottom()).any(|y| c.get(x, y) == text))
            };
            let leaf = Rect::new(row(1).right() + 1, row(1).y - 1, 40, lay.row_h);
            let shown = Rect::new(icon.right() + 1, field.y + 3, 40, field.height - 6);
            assert_eq!(left(leaf), left(shown), "{look:?} x{s}: the labels line up");
            got.push((format!("{look:?} {s}"), crate::pins::fnv(&c)));
        }
    }
    crate::pins::check("combo/swatch_rows", &got);
}

#[test]
fn a_swatch_row_and_its_combo_are_described_by_the_colour() {
    use crate::access::{ROOT, Tree};
    let text = TextRenderer::load(&FontConfig::default());
    let navy = Color::rgb(0x10, 0x20, 0x80);
    let items = vec![
        ListItem::new("Plain"),
        ListItem::new("Custom...").with_swatch(Some(navy)),
    ];
    let combo = Combo::with_items(items, 1, 4);
    let lay = layout(
        &combo,
        Rect::new(10, 10, 120, COMBO_H),
        &ControlMetrics::CLASSIC,
    );
    let mut tree = Tree::window("", (200, 300));
    access(&combo, &lay, &text, 11, &mut tree, ROOT, "combo", "Name");
    let described = |id| tree.get(id).and_then(|n| n.description());
    assert_eq!(described(Tree::id_of(ROOT, "combo")), Some("#102080"));
    let row = |label| tree.find(Role::ListBoxOption, label).unwrap();
    assert_eq!(described(row("Plain")), None);
    assert_eq!(described(row("Custom...")), Some("#102080"));
}

#[test]
fn a_combo_and_its_text_input_carry_the_name_they_were_given() {
    use crate::access::{ROOT, Tree};
    let text = TextRenderer::load(&FontConfig::default());
    let mut combo = Combo::new(&["a", "b"], 0, 4);
    combo.edit = Some(TextEdit::new("a", false));
    let lay = layout(
        &combo,
        Rect::new(10, 10, 120, COMBO_H),
        &ControlMetrics::CLASSIC,
    );
    let mut tree = Tree::window("", (200, 300));
    access(&combo, &lay, &text, 11, &mut tree, ROOT, "combo", "Address");
    let id = Tree::id_of(ROOT, "combo");
    assert_eq!(tree.get(id).unwrap().label(), Some("Address"));
    let edit = tree.get(Tree::id_of(id, "edit")).unwrap();
    assert_eq!(edit.label(), Some("Address"));
}

/// An editable combo completing paths, `~/D` typed and its folder listed: Desktop/ and
/// Documents/.
fn completing() -> Combo {
    use crate::controls::pathcomplete::{Entry, Scope};
    use crate::textedit::EditKey;
    let mut c = combo();
    c.edit = Some(TextEdit::new(String::new(), false));
    c.complete = Some(Box::new(PathComplete::new(Scope::Rooted)));
    for ch in "~/D".chars() {
        assert_eq!(c.edit_key(EditKey::Insert(ch.to_string())), Some(true));
    }
    let (pc, e) = c.completion_mut().expect("a completed field");
    let want = pc.take_want().expect("the typed folder is asked for");
    let entries = ["Desktop", "Documents"].map(|name| Entry {
        name: name.into(),
        dir: true,
    });
    pc.set_listing(e, &want, entries.into());
    c
}

#[test]
fn an_editable_combos_completion_lies_under_its_field_and_takes_keys_and_presses() {
    use crate::controls::form::Key;
    let cm = ControlMetrics::CLASSIC;
    let field = Rect::new(10, 10, 120, COMBO_H);
    let mut c = completing();
    assert!(c.completing());
    let lay = completion_layout(&c, field, None, &cm).expect("the list shows");
    assert_eq!(
        lay.list.y,
        field.bottom(),
        "the list starts under the field"
    );
    let (x, y) = (field.x + 10, field.bottom() + 1 + cm.combo_row / 2);
    assert_eq!(completion_hit(&c, &lay, x, y), Some(Some(0)));
    assert_eq!(completion_hit(&c, &lay, x, field.y + 2), None, "the field");
    assert!(c.completion_key(&Key::Down), "Down lights the first row");
    assert!(c.completion_key(&Key::Enter), "Enter takes it");
    assert_eq!(c.text(), "~/Desktop/");

    let mut c = completing();
    c.toggle();
    assert!(
        !c.completion_key(&Key::Down),
        "the open drop list keeps Down"
    );
    c.toggle();
    c.take_completion(Some(1));
    assert_eq!(c.text(), "~/Documents/", "a press takes its row");

    let mut c = completing();
    assert!(c.paste("x"));
    assert!(!c.completing(), "nothing matches ~/Dx");
    let mut c = completing();
    assert!(c.close_completion(), "the list showed");
    assert!(!c.close_completion());
    assert_eq!(completion_layout(&c, field, None, &cm), None);
}

#[test]
fn an_editable_combos_completion_reads_out_its_rows_and_draws_unless_hosted() {
    use crate::access::{ROOT, Tree};
    let cm = ControlMetrics::CLASSIC;
    let field = Rect::new(10, 10, 120, COMBO_H);
    let mut c = completing();
    let lay = completion_layout(&c, field, None, &cm).expect("the list shows");
    let mut t = Tree::window("t", (200, 200));
    access_completion(&c, &lay, &mut t, ROOT);
    let rows: Vec<&str> = (t.nodes())
        .filter(|(_, n)| n.role() == Role::ListBoxOption)
        .filter_map(|(_, n)| n.label())
        .collect();
    assert_eq!(rows, ["Desktop/", "Documents/"]);

    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let face = theme.colors.button_face;
    let (x, y) = (field.x + 2, field.bottom() + 3);
    let mut canvas = Canvas::new(200, 200);
    canvas.fill_rect(canvas.bounds(), face);
    draw_completion(&c, &mut canvas, &text, &theme.paint(), &lay, 11);
    assert_eq!(canvas.get(x, y), theme.colors.window.argb(), "the list");
    c.complete.as_mut().expect("a completion").list.hosted = true;
    canvas.fill_rect(canvas.bounds(), face);
    draw_completion(&c, &mut canvas, &text, &theme.paint(), &lay, 11);
    assert_eq!(canvas.get(x, y), face.argb(), "a host draws it on a popup");
}

/// Opening a combo whose pick is greyed keeps that row grey on white with a focus ring, in a
/// plain and a shell list, in each interface at scale 1 and 2; the row reads focused and
/// disabled, not selected.
#[test]
fn an_open_list_on_a_greyed_pick_rings_the_row_and_leaves_it_grey() {
    use crate::access::{ROOT, Tree};
    use crate::interface::Interface;
    let plain = vec![
        ListItem::new("Fill"),
        ListItem {
            greyed: true,
            ..ListItem::new("Span")
        },
    ];
    let mut shell_items = plain.clone();
    for it in &mut shell_items {
        it.icon = Some(Canvas::new(16, 16));
    }
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(look);
        let cs = &theme.colors;
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        for items in [&plain, &shell_items] {
            let mut combo = Combo::with_items(items.clone(), 1, 4);
            assert!(combo.toggle());
            assert_eq!(combo.open, Some(1), "{look:?}: the keys rest on the pick");
            let field = Rect::new(0, 0, 140, COMBO_H);
            let lay = layout(&combo, field, &cm);
            let mut tree = Tree::window("", (200, 300));
            let focus = access(
                &combo, &lay, &text, 11, &mut tree, ROOT, "combo", "Position",
            );
            let span = tree.find(Role::ListBoxOption, "Span").unwrap();
            assert_eq!(focus, span, "{look:?}: the greyed pick has the focus");
            let node = tree.get(span).unwrap();
            assert!(node.is_disabled(), "{look:?}");
            assert_eq!(node.is_selected(), Some(false), "{look:?}");

            for s in [1, 2] {
                let p = Paint { s, ..theme.paint() };
                let px = theme.fonts.size_px * s as u32;
                let l = lay.list;
                let mut c = Canvas::new((l.right() * s) as u32, (l.bottom() * s) as u32);
                draw_list(
                    &mut c,
                    &text,
                    &p,
                    &combo.items,
                    combo.open,
                    0,
                    2,
                    l,
                    None,
                    None,
                    px,
                );
                let row = Rect::new(l.x + 1, l.y + 1 + lay.row_h, l.width - 2, lay.row_h).scaled(s);
                let inks: std::collections::HashSet<u32> = (row.x..row.right())
                    .flat_map(|x| (row.y..row.bottom()).map(move |y| (x, y)))
                    .map(|(x, y)| c.get(x, y))
                    .collect();
                let kind = if items[0].icon.is_some() {
                    "shell"
                } else {
                    "plain"
                };
                let at = format!("{look:?} x{s} {kind}");
                assert!(!inks.contains(&cs.hilight.argb()), "{at}: no highlight");
                assert!(inks.contains(&cs.gray_text.argb()), "{at}: grey text");
                assert!(
                    inks.contains(&cs.window_text.argb()),
                    "{at}: the focus ring"
                );
                got.push((at, crate::pins::fnv(&c)));
            }
        }
    }
    crate::pins::check("combo/greyed_pick_open", &got);
}

#[test]
fn a_closed_editable_combo_selects_no_row_for_a_reader() {
    use crate::access::{ROOT, Tree};
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let selected = |c: &Combo| {
        let lay = layout(c, Rect::new(0, 0, 140, COMBO_H), &theme.controls());
        let mut tree = Tree::window("", (200, 300));
        access(c, &lay, &text, 11, &mut tree, ROOT, "combo", "Address");
        let slate = tree.find(Role::ListBoxOption, "Slate").unwrap();
        tree.get(slate).unwrap().is_selected()
    };
    let mut c = Combo::new(&["Reprise Classic", "Slate", "Harbor"], 1, 8);
    assert_eq!(
        selected(&c),
        Some(true),
        "a closed drop-down list shows its pick"
    );
    c.edit = Some(TextEdit::new("Slate", false));
    assert_eq!(
        selected(&c),
        Some(false),
        "closed, the field holds the value"
    );
    assert!(c.toggle());
    assert_eq!(selected(&c), Some(true), "open, the pick is selected");
}
