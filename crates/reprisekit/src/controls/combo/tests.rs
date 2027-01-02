use super::*;
use crate::controls::droplist;
use crate::controls::form::Key;
use crate::interface::Interface;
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
    assert_eq!((lay.list.x, lay.list.width), (300, need), "its longest row, from the field");
    let mut lay = layout(&c, field, &cm);
    widen_within(&c, &mut lay, Rect::new(0, 0, 400, 600), &text, 11);
    assert_eq!(lay.list.right(), 400, "moved left to end at the edge");
    let mut lay = layout(&c, field, &cm);
    widen_within(&c, &mut lay, Rect::new(0, 0, 150, 600), &text, 11);
    assert_eq!((lay.list.x, lay.list.width), (0, 150), "no wider than the bounds");
    let mut lay = layout(&c, field, &cm);
    widen_within(&c, &mut lay, Rect::new(0, 0, 100, 600), &text, 11);
    assert_eq!(
        (lay.list.x, lay.list.width),
        (300, 120),
        "never narrower than its field, and under it"
    );
}

#[test]
fn an_edits_letter_tails_show_where_the_fonts_line_is_taller_than_its_text_rect() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let mut c = combo();
    c.edit = Some(TextEdit::new("gjpqy", false));
    let lay = layout(&c, Rect::new(0, 0, 120, COMBO_H), &ControlMetrics::CLASSIC);
    let (r, tails) = (lay.text, |px| text.ink_below("gjpqy", px));
    let cut = |px: &u32| text.baseline(r, false, *px).unwrap() + tails(*px) > r.bottom();
    let px = (8..30).find(cut).unwrap();
    let mut cv = Canvas::new(120, COMBO_H as u32);
    let (caret, p) = (Caret::new(false, false), theme.paint());
    draw(&mut cv, &text, &p, &c, &lay, false, false, caret, ComboLit::IDLE, px);
    let below = text.baseline(r, false, px).unwrap() + tails(px) - 1;
    let inked = (r.x..r.right()).any(|x| cv.get(x, below) != theme.colors.window.argb());
    assert!(inked, "row {below} of {r:?} at {px} px");
}

#[test]
fn a_value_the_list_lacks_shows_as_one_added_row() {
    let mut c = combo();
    c.select_value("Gone");
    c.select_value("Also gone");
    let rows: Vec<&str> = c.items.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(rows, ["Reprise Classic", "Slate", "Harbor", "Also gone"]);
    assert_eq!(c.selected, 3);
    c.select_value("Slate");
    assert_eq!(c.items.len(), 3, "a listed value drops the added row");
    assert_eq!(c.selected, 1);
}

#[test]
fn a_list_sized_to_its_rows_drops_whole_with_an_added_row() {
    let field = Rect::new(0, 0, 120, COMBO_H);
    let cm = ControlMetrics::CLASSIC;
    let mut c = Combo::new(&["Installed"], 0, 1);
    c.select_value("Gone");
    assert!(c.toggle());
    let l = layout(&c, field, &cm);
    assert_eq!((l.list.height, l.scrollbar), (2 * l.row_h + 2, None));
    c.select_value("Installed");
    c.select_value("Gone");
    assert_eq!((c.items.len(), c.rows), (2, 2), "the row is added once");

    let mut set = Combo::new(&[], 0, 1);
    set.set_rows(&["a".into(), "b".into(), "c".into()], 0, 12);
    set.select_value("d");
    assert!(layout(&set, field, &cm).scrollbar.is_none(), "set_rows keeps its 12 rows");

    let mut full = Combo::new(&["a"; 8], 0, 8);
    full.select_or_add(None, "b");
    assert_eq!((full.items.len(), full.rows), (9, 8), "a list of eight scrolls to the added row");
    assert!(layout(&full, field, &cm).scrollbar.is_some());
}

#[test]
fn a_row_standing_for_a_value_is_picked_by_it_and_shows_its_text() {
    let mut c = combo();
    c.items[1].value = Some("slate-id".into());
    c.select_value("slate-id");
    assert_eq!(c.selected, 1);
    assert_eq!(c.items[1].stands_for(), "slate-id");
    assert_eq!(c.items[2].stands_for(), "Harbor", "a row without one stands for its text");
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
    let mut p = Popped { combo: &mut c, field, cm, px: 11 };
    assert!(p.spots().is_empty());
    p.combo.toggle();
    let lay = layout(p.combo, field, &cm);
    assert_eq!(p.spots(), [Spot { rect: lay.list, anchor: Anchor::Below(field) }]);
    let mut whole = Canvas::new(200, 120);
    let paint = classic_paint(&theme.colors, 1);
    draw_list(&mut whole, &text, &paint, p.combo, &lay, None, 11);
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
    let lay = layout(&c, Rect::new(10, 10, 120, COMBO_H), &ControlMetrics::CLASSIC);
    let tree_of = |c: &Combo| {
        let mut tree = Tree::window("", (200, 300));
        access(c, &lay, &text, 11, &mut tree, ROOT, "combo", Some("Name"));
        tree
    };
    let tree = tree_of(&c);
    let row = tree.find(Role::ListBoxOption, "Row 20").unwrap();
    assert_eq!(tree.get(row).unwrap().bounds(), None, "a closed list has no rows to show");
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
    assert_eq!(c.open, Some(0));
}

#[test]
fn a_reader_hears_each_row_s_place_in_the_list() {
    use crate::access::{ROOT, Tree, heard_place};
    let names: Vec<String> = (0..8).map(|i| format!("Row {i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut c = Combo::new(&names, 0, 8);
    let text = TextRenderer::load(&FontConfig::default());
    let lay = layout(&c, Rect::new(10, 10, 120, COMBO_H), &ControlMetrics::CLASSIC);
    assert!(c.toggle());
    let mut tree = Tree::window("", (200, 300));
    access(&c, &lay, &text, 11, &mut tree, ROOT, "combo", Some("Name"));
    let third = tree.find(Role::ListBoxOption, "Row 2").unwrap();
    assert_eq!(heard_place(&tree, third), (Some(3), Some(8)));
}

#[test]
fn a_combo_carries_its_picked_rows_text_as_its_value() {
    use crate::access::{ROOT, Tree};
    let mut c = Combo::new(&["Slate", "Sky", "Rose"], 1, 8);
    let text = TextRenderer::load(&FontConfig::default());
    let lay = layout(&c, Rect::new(10, 10, 120, COMBO_H), &ControlMetrics::CLASSIC);
    let value = |c: &Combo| {
        let mut tree = Tree::window("", (200, 300));
        let id = Tree::id_of(ROOT, "combo");
        access(c, &lay, &text, 11, &mut tree, ROOT, "combo", Some("Name"));
        tree.get(id).unwrap().value().map(str::to_owned)
    };
    assert_eq!(value(&c).as_deref(), Some("Sky"));
    assert!(c.toggle());
    assert_eq!(value(&c).as_deref(), Some("Sky"), "open, it still holds the picked row");
}

#[test]
fn layout_puts_the_button_inside_the_edge_and_the_list_under_the_field() {
    let c = combo();
    let l = layout(&c, Rect::new(24, 119, 192, COMBO_H), &ControlMetrics::CLASSIC);
    assert_eq!(l.drop, Rect::new(198, 121, 16, 17));
    assert_eq!(l.highlight, Rect::new(27, 122, 171, 15));
    assert_eq!(l.text.x, 28);
    assert_eq!(l.list, Rect::new(24, 140, 192, 3 * 13 + 2));
    assert!(l.scrollbar.is_none());
    let mut many = Combo::new(&["a"; 30], 0, 8);
    let l = layout(&many, Rect::new(0, 0, 100, COMBO_H), &ControlMetrics::CLASSIC);
    assert_eq!(l.list.height, 8 * 13 + 2);
    assert_eq!(l.scrollbar, Some(Rect::new(83, 22, 16, 104)));
    // The list only counts while open.
    assert_eq!(hit(&many, &l, 90, 30), None);
    assert_eq!(hit(&many, &l, 90, 10), Some(Hit::Drop));
    assert_eq!(hit(&many, &l, 10, 10), Some(Hit::Field));
    assert!(many.toggle());
    assert_eq!(hit(&many, &l, 10, 22 + 13 + 3), Some(Hit::Row(1)));
    assert_eq!(hit(&many, &l, 90, 25), Some(Hit::Bar(BarHit::Back)));
    assert_eq!(hit(&many, &l, 90, 122), Some(Hit::Bar(BarHit::Forward)));
    // 30 items, 8 in view: a 19 px thumb at the top of a 72 px track.
    assert_eq!(hit(&many, &l, 90, 45), Some(Hit::Bar(BarHit::Thumb(7))));
    assert_eq!(hit(&many, &l, 90, 70), Some(Hit::Bar(BarHit::PageForward)));
    // That grab point walks the whole range.
    assert_eq!(top_at(&many, &l, 45, 7), 0);
    assert_eq!(top_at(&many, &l, 98, 7), 22);
    many.top = 22;
    assert_eq!(hit(&many, &l, 90, 45), Some(Hit::Bar(BarHit::PageBack)));
}

#[test]
fn a_greyed_blue_combos_ink_stays_off_the_page_ring() {
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
    let text = TextRenderer::load(&FontConfig::default());
    let page = Rect::new(9, 49, 386, 495);
    let mut bare = Canvas::new(400, 560);
    bare.fill_rect(bare.bounds(), theme.colors.button_face);
    crate::look::widgets::draw_page(&mut bare, &theme.paint(), page);
    let p = theme.paint().on_page(page);
    // At these widths the last glyph's ink reaches the text's last column.
    for (w, label) in [(66, "fffffffffff"), (75, "111111111")] {
        let mut combo = Combo::new(&[label], 0, 8);
        combo.enabled = false;
        let l = layout(&combo, Rect::new(306, 308, w, COMBO_H), &theme.controls());
        let mut c = bare.clone();
        draw(&mut c, &text, &p, &combo, &l, false, false, Caret::Unfocused, ComboLit::IDLE, 11);
        let x = l.drop.x - 3;
        for y in 311..326 {
            assert_eq!(
                c.get(x, y),
                bare.get(x, y),
                "{label} in {w} px: the ring at y {y} is the page"
            );
        }
    }
}

#[test]
fn a_greyed_value_keeps_its_ampersand() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let width = |enabled: bool| {
        let drawn = |label: &str| {
            let mut combo = Combo::new(&[label], 0, 8);
            combo.enabled = enabled;
            let l = layout(&combo, Rect::new(0, 0, 100, COMBO_H), &theme.controls());
            let mut c = Canvas::new(100, COMBO_H as u32);
            let p = theme.paint();
            draw(&mut c, &text, &p, &combo, &l, false, false, Caret::Unfocused, ComboLit::IDLE, 11);
            c
        };
        drawn("R&D").differing_rect(&drawn("")).width
    };
    assert_eq!(
        width(false),
        width(true) + 1,
        "the lit edge of greyed text is a pixel to the right"
    );
}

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
    assert_eq!((c.open, c.selected), (Some(2), 2));

    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let cs = &theme.colors;
    let rows = c.items.len();
    let list = Rect::new(0, 0, 120, rows as i32 * ControlMetrics::CLASSIC.combo_row + 2);
    let mut canvas = Canvas::new(120, list.height as u32);
    draw_list_rows(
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
        ControlMetrics::CLASSIC.combo_row,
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
fn closed_combos_are_pinned_in_each_look_at_scale_1_and_2() {
    let live = combo();
    let greyed = Combo { enabled: false, ..combo() };
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(look);
        let text = TextRenderer::load(&theme.fonts);
        let lay = layout(&live, Rect::new(3, 3, 120, COMBO_H), &theme.controls());
        for s in [1, 2] {
            let scaled = theme.scaled(s);
            let p = scaled.paint();
            let px = theme.fonts.size_px * s as u32;
            for (state, combo, cue, on_page) in [
                ("focused, cue", &live, true, false),
                ("focused, no cue", &live, false, false),
                ("greyed", &greyed, false, false),
                ("greyed on a page", &greyed, false, true),
            ] {
                let mut c = Canvas::new((126 * s) as u32, (27 * s) as u32);
                let all = c.bounds();
                c.fill_rect(all, p.cs.button_face);
                let p = if on_page { p.on_page(all) } else { p };
                if on_page {
                    crate::look::widgets::draw_page(&mut c, &p, all);
                }
                let (focus, lit) = (combo.enabled, ComboLit::IDLE);
                draw(&mut c, &text, &p, combo, &lay, focus, cue, Caret::Unfocused, lit, px);
                got.push((format!("{look:?} {s} {state}"), crate::pins::fnv(&c)));
            }
        }
    }
    crate::pins::check("combo/closed", &got);
}

#[test]
fn a_click_at_scale_2_lands_on_the_character_drawn_there() {
    let text = TextRenderer::load(&FontConfig::default());
    let (s, px) = (2, 22);
    let mut c = combo();
    c.edit = Some(TextEdit::new("C:\\Documents and Settings\\All Users", false));
    let lay = layout(&c, Rect::new(0, 0, 120, COMBO_H), &ControlMetrics::CLASSIC);
    let theme = Theme::default();
    let mut canvas = Canvas::new(240, 2 * COMBO_H as u32);
    let p = classic_paint(&theme.colors, s);
    let caret = Caret::new(true, true);
    draw(&mut canvas, &text, &p, &c, &lay, false, false, Caret::Unfocused, ComboLit::IDLE, px);
    assert_eq!(c.first.get(), 0, "without the focus the field shows its start");
    assert_eq!(c.edit_index(&text, px, 0), 0);
    draw(&mut canvas, &text, &p, &c, &lay, true, false, caret, ComboLit::IDLE, px);
    let edit = c.edit.as_ref().unwrap();
    let tr = lay.text.scaled(s);
    let first = c.first.get();
    assert_eq!(first, edit_first_visible(&text, edit, tr.width, px, 0));
    assert!(first > 0, "the caret at the end scrolls the start out of view");
    let k = first + 3;
    let dx = text.measure(&edit.text()[first..k], false, px);
    assert_eq!(c.edit_index(&text, px, dx), k);
}

#[test]
fn shell_rows_are_pinned_in_each_look_at_scale_1_and_2() {
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for (pct, side) in [(100, 16), (200, 16), (200, 32)] {
            let theme = crate::interfaces::theme_for(look).with_text_size(pct);
            let text = TextRenderer::load(&theme.fonts);
            for s in [1, 2] {
                let mut icon = Canvas::new((side * s) as u32, (side * s) as u32);
                icon.fill_rect(icon.bounds(), Color::rgb(0xFF, 0, 0));
                let row = |label: &str, indent| ListItem::shell(label, Some(icon.clone()), indent);
                let gone = ListItem { greyed: true, ..row("Gone", 0) };
                let items = vec![row("Desktop", 0), row("Harbor", 1), gone];
                let combo = Combo::with_items(items, 0, 3);
                let row_h = combo.row_h(&theme.controls());
                let list = Rect::new(0, 0, 200, 3 * row_h + 2);
                let mut c = Canvas::new((list.width * s) as u32, (list.height * s) as u32);
                let p = Paint { s, ..theme.paint() };
                let px = theme.fonts.size_px * s as u32;
                let lit = Some(1);
                draw_list_rows(
                    &mut c,
                    &text,
                    &p,
                    &combo.items,
                    lit,
                    0,
                    3,
                    list,
                    None,
                    None,
                    px,
                    row_h,
                );
                let key = format!("{look:?} {s} text {pct} icon {side}");
                got.push((key, crate::pins::fnv(&c)));
            }
        }
    }
    crate::pins::check("combo/shell_rows", &got);
}

fn run_box(value: &str) -> (Combo, Layout) {
    let mut c = combo();
    c.edit = Some(TextEdit::new(value, false));
    let lay = layout(&c, Rect::new(0, 0, 120, COMBO_H), &ControlMetrics::CLASSIC);
    (c, lay)
}

#[test]
fn an_editable_field_takes_a_drag_and_its_drop_button_does_not() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let (mut c, lay) = run_box("foot");
    assert!(!c.drag_over(&lay, lay.drop.x + 2, 10));
    assert!(c.drop_x.is_none());
    let x = lay.text.x + text.measure("fo", false, px);
    assert!(c.drag_over(&lay, x, 10));
}

#[test]
fn a_plain_open_or_greyed_combo_takes_no_drop() {
    let lay = layout(&combo(), Rect::new(0, 0, 120, COMBO_H), &ControlMetrics::CLASSIC);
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
    assert_eq!(c.first.get(), end, "without a drag the caret pins the view again");
    let changed: Vec<(i32, i32)> = (0..COMBO_H)
        .flat_map(|y| (0..120).map(move |x| (x, y)))
        .filter(|&(x, y)| before.get(x, y) != after.get(x, y))
        .collect();
    let mut cols: Vec<i32> = changed.iter().map(|&(x, _)| x).collect();
    cols.dedup();
    cols.sort();
    cols.dedup();
    assert_eq!(cols.len(), 2, "the drop caret moved from one column to another: {cols:?}");
    assert!(
        [lay.text.x - 1, lay.text.x].contains(&cols[0]),
        "the field's left edge, where it rested, or beside a stem there: {cols:?}"
    );
    assert!((x - 4..=x + 4).contains(&cols[1]), "near the pointer: {cols:?}");
    let bar = changed.iter().filter(|&&(cx, _)| cx == cols[1]);
    assert!(bar.clone().all(|&(cx, cy)| after.get(cx, cy) == cs.button_text.argb()));
    assert!(bar.count() >= 8, "a line tall");
    assert_ne!(plain.pixels, after.pixels);
}

/// The last 7 columns with ink hold two dots, at most two rows tall; a letter cut at the edge would
/// ink many.
fn ends_in_dots(c: &Canvas, r: Rect, back: u32) -> bool {
    let inked: Vec<(i32, i32)> = (r.x..r.right())
        .flat_map(|x| (r.y..r.bottom()).map(move |y| (x, y)))
        .filter(|&(x, y)| c.get(x, y) != back)
        .collect();
    let last = inked.iter().map(|p| p.0).max().unwrap_or(r.x);
    let rows: std::collections::HashSet<i32> =
        inked.iter().filter(|p| p.0 > last - 7).map(|p| p.1).collect();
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
    draw(&mut canvas, &text, &p, &c, &l, false, true, Caret::Unfocused, ComboLit::IDLE, 11);
    assert!(ends_in_dots(&canvas, l.text, cs.window.argb()), "the field");

    let row_h = ControlMetrics::CLASSIC.combo_row;
    let list = Rect::new(0, 0, 160, 2 * row_h + 2);
    let mut canvas = Canvas::new(160, list.height as u32);
    draw_list_rows(&mut canvas, &text, &p, &c.items, None, 0, 2, list, None, None, 11, row_h);
    let first = Rect::new(1, 1, 158, ControlMetrics::CLASSIC.combo_row);
    assert!(ends_in_dots(&canvas, first, cs.window.argb()), "the first row");
}

#[test]
fn the_page_keys_take_the_highlight_of_an_open_list_along() {
    let items: Vec<String> = (0..30).map(|i| format!("row {i}")).collect();
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let mut c = Combo::new(&items, 0, 8);
    c.items[21].greyed = true;
    c.toggle();
    let mut page = |key, row| {
        assert_eq!(c.key(key), Act::Redraw);
        assert_eq!(c.open, Some(row));
        assert!((c.top..c.top + 8).contains(&row), "row {row} shows from {}", c.top);
    };
    for row in [7, 14, 20, 27, 29, 29] {
        page(Key::PageDown, row);
    }
    for row in [22, 15, 8, 1, 0] {
        page(Key::PageUp, row);
    }
    page(Key::PageDown, 7);
    assert_eq!(c.key(Key::Enter), Act::Picked(7));

    let mut c = Combo { edit: Some(TextEdit::new("row 3", false)), ..Combo::new(&items, 0, 8) };
    c.toggle();
    c.key(Key::PageDown);
    assert_eq!((c.open, c.text()), (Some(10), "row 10"), "the field takes the row's text");
}

#[test]
fn a_key_picks_on_a_closed_combo_and_moves_the_highlight_on_an_open_one() {
    let mut c = combo();
    assert_eq!(c.key(Key::Down), Act::Picked(1));
    assert_eq!(c.key(Key::Right), Act::Picked(2));
    assert_eq!(c.key(Key::End), Act::None, "already the last row");
    assert_eq!(c.key(Key::PageUp), Act::Picked(0));
    assert_eq!(c.key(Key::Drop), Act::Redraw);
    assert_eq!(c.open, Some(0));
    assert_eq!(c.key(Key::End), Act::Redraw);
    assert_eq!((c.open, c.selected), (Some(2), 0), "the pick waits for Enter");
    assert_eq!(c.key(Key::Left), Act::None, "Left is not a list key");
    assert_eq!(c.key(Key::Enter), Act::Picked(2));
    assert_eq!(c.open, None);
    for close in [Key::Escape, Key::Drop, Key::Tab { back: false }] {
        c.toggle();
        c.key(Key::Up);
        assert_eq!(c.key(close.clone()), Act::Redraw);
        assert_eq!((c.open, c.selected), (None, 2), "{close:?} closes the list");
    }
    c.enabled = false;
    for k in [Key::Up, Key::Drop] {
        assert_eq!(c.key(k.clone()), Act::None, "{k:?} on a greyed combo");
    }
}

#[test]
fn a_letter_finds_the_next_row_it_starts_skipping_greyed_rows() {
    let mut c = Combo::new(&["Slate", "Harbor", "Sand", "Spruce"], 0, 8);
    c.items[2].greyed = true;
    assert_eq!(c.key(Key::Char('s')), Act::Picked(3), "Sand is greyed");
    assert_eq!(c.key(Key::Char('S')), Act::Picked(0), "the search wraps");
    assert_eq!(c.key(Key::Char('s')), Act::Picked(3));
    let apart = |c: &mut Combo| c.typed = Default::default();
    apart(&mut c);
    assert_eq!(c.key(Key::Char('h')), Act::Picked(1));
    assert_eq!(c.key(Key::Char('h')), Act::Redraw, "the only H row stays picked");
    assert_eq!(c.key(Key::Char('x')), Act::Redraw, "a typo in a name");
    apart(&mut c);
    assert_eq!(c.key(Key::Char('x')), Act::None, "no row: the host's key");
    c.toggle();
    apart(&mut c);
    assert_eq!(c.key(Key::Char('s')), Act::Redraw);
    assert_eq!((c.open, c.selected), (Some(3), 1), "an open list moves its highlight");
    assert_eq!(c.key(Key::Enter), Act::Picked(3));
}

#[test]
fn a_sign_in_a_name_typed_on_a_combo_tells_its_rows_apart() {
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
    assert_eq!(at(&c, field), (field.bottom(), full), "eight rows under the field");
    assert_eq!(c.top, 12 - 7, "the picked row shows at the bottom");
    let low = Rect::new(10, 560, 200, COMBO_H);
    c.drop_within(low, &cm, room, 8);
    assert_eq!(at(&c, low), (low.y - full, full), "eight rows over a field near the bottom");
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
    assert_eq!(at(&few, field), (field.bottom(), 2 * row + 2), "as many rows as it has");
}

#[test]
fn a_grown_open_lists_text_starts_under_the_fields() {
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(look).with_text_size(150);
        let text = TextRenderer::load(&theme.fonts);
        let cm = theme.controls();
        let combo = Combo::new(&["Blue", "Olive Green"], 0, 4);
        let field = Rect::new(0, 0, 160, theme.text.len(COMBO_H));
        let lay = layout(&combo, field, &cm);
        for s in [1, 2] {
            let scaled = theme.scaled(s);
            let p = scaled.paint();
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
            draw_list(&mut c, &text, &p, &combo, &lay, None, px);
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
    assert_eq!(c.added_at, Some(1));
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
    assert!(c.items.iter().all(|i| i.text != "Theme 09"), "not from's added row");
    assert_eq!(c.value(), "Theme 05", "a pick the rows lack is added");
    assert_eq!((c.items.len(), c.open, c.top), (2, None, 0));
}

#[test]
fn swatch_rows_box_their_colours_and_the_field_shows_the_picked_one() {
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
        let icon = lay.icon.expect("the picked row's swatch takes the icon's place");
        assert!(lay.text.x > icon.right(), "{look:?}: the text after the swatch");
        for s in [1, 2] {
            let scaled = theme.scaled(s);
            let p = scaled.paint();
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
            let open = Combo { open: Some(0), ..combo.clone() };
            draw_list(&mut c, &text, &p, &open, &lay, None, px);
            let row = |i: i32| {
                let y = lay.list.y + 1 + i * lay.row_h;
                Rect::new(lay.list.x + FIELD_PAD, y + 1, lay.row_h, lay.row_h - 2)
            };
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
    let items = vec![ListItem::new("Plain"), ListItem::new("Custom...").with_swatch(Some(navy))];
    let combo = Combo::with_items(items, 1, 4);
    let lay = layout(&combo, Rect::new(10, 10, 120, COMBO_H), &ControlMetrics::CLASSIC);
    let mut tree = Tree::window("", (200, 300));
    access(&combo, &lay, &text, 11, &mut tree, ROOT, "combo", Some("Name"));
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
    let lay = layout(&combo, Rect::new(10, 10, 120, COMBO_H), &ControlMetrics::CLASSIC);
    let mut tree = Tree::window("", (200, 300));
    access(&combo, &lay, &text, 11, &mut tree, ROOT, "combo", Some("Address"));
    let id = Tree::id_of(ROOT, "combo");
    assert_eq!(tree.get(id).unwrap().label(), Some("Address"));
    let edit = tree.get(Tree::id_of(id, "edit")).unwrap();
    assert_eq!(edit.label(), Some("Address"));
}

/// `~/D` typed and its folder listed: Desktop/ and Documents/.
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
    let entries = ["Desktop", "Documents"].map(|name| Entry { name: name.into(), dir: true });
    pc.set_listing(e, &want, entries.into());
    c
}

#[test]
fn an_editable_combos_completion_lies_under_its_field_and_takes_keys_and_presses() {
    let cm = ControlMetrics::CLASSIC;
    let field = Rect::new(10, 10, 120, COMBO_H);
    let mut c = completing();
    assert!(c.completing());
    let lay = completion_layout(&c, field, None, &cm).expect("the list shows");
    assert_eq!(lay.list.y, field.bottom());
    let (x, y) = (field.x + 10, field.bottom() + 1 + cm.combo_row / 2);
    assert_eq!(completion_hit(&c, &lay, x, y), Some(droplist::Hit::Row(0)));
    assert_eq!(completion_hit(&c, &lay, x, field.y + 2), None, "the field");
    assert!(c.completion_key(&Key::Down), "Down lights the first row");
    assert!(c.completion_key(&Key::Enter));
    assert_eq!(c.text(), "~/Desktop/");

    let mut c = completing();
    c.toggle();
    assert!(!c.completion_key(&Key::Down), "the open drop list keeps Down");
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

#[test]
fn an_open_list_on_a_greyed_pick_rings_the_row_and_leaves_it_grey() {
    use crate::access::{ROOT, Tree};
    let plain = vec![ListItem::new("Fill"), ListItem { greyed: true, ..ListItem::new("Span") }];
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
            let focus = access(&combo, &lay, &text, 11, &mut tree, ROOT, "combo", Some("Position"));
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
                draw_list(&mut c, &text, &p, &combo, &lay, None, px);
                let row = Rect::new(l.x + 1, l.y + 1 + lay.row_h, l.width - 2, lay.row_h).scaled(s);
                let inks: std::collections::HashSet<u32> = (row.x..row.right())
                    .flat_map(|x| (row.y..row.bottom()).map(move |y| (x, y)))
                    .map(|(x, y)| c.get(x, y))
                    .collect();
                let kind = if items[0].icon.is_some() { "shell" } else { "plain" };
                let at = format!("{look:?} x{s} {kind}");
                assert!(!inks.contains(&cs.hilight.argb()), "{at}: no highlight");
                assert!(inks.contains(&cs.gray_text.argb()), "{at}: grey text");
                assert!(inks.contains(&cs.window_text.argb()), "{at}: the focus ring");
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
        access(c, &lay, &text, 11, &mut tree, ROOT, "combo", Some("Address"));
        let slate = tree.find(Role::ListBoxOption, "Slate").unwrap();
        tree.get(slate).unwrap().is_selected()
    };
    let mut c = Combo::new(&["Reprise Classic", "Slate", "Harbor"], 1, 8);
    assert_eq!(selected(&c), Some(true), "a closed drop-down list shows its pick");
    c.edit = Some(TextEdit::new("Slate", false));
    assert_eq!(selected(&c), Some(false), "closed, the field holds the value");
    assert!(c.toggle());
    assert_eq!(selected(&c), Some(true), "open, the pick is selected");
}

#[test]
fn a_row_taken_out_of_the_open_list_lights_the_next_and_leaves_typed_text() {
    let mut c = Combo::new(&["a", "b", "c", "d"], 0, 2);
    c.edit = Some(TextEdit::new("d", false));
    assert_eq!(c.remove_lit(), None, "closed");
    c.toggle();
    assert_eq!((c.open, c.top), (Some(3), 2));
    assert_eq!(c.remove_lit().as_deref(), Some("d"));
    assert_eq!((c.open, c.top, c.text()), (Some(2), 1, "c"), "no empty row under the last");
    c.hover(1);
    assert_eq!(c.remove_lit().as_deref(), Some("b"), "the row under the pointer");
    assert_eq!((c.open, c.text()), (Some(1), "c"));
    c.set_text("typed");
    assert_eq!(c.remove_lit().as_deref(), Some("c"));
    assert_eq!((c.open, c.text()), (Some(0), "typed"));
    c.set_text("a");
    assert_eq!(c.remove_lit().as_deref(), Some("a"));
    assert_eq!((c.open, c.text()), (None, ""));
}
