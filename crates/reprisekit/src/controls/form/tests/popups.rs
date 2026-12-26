use super::*;

/// A reader takes the combo's value from its selected row.
#[test]
fn a_closed_combo_lists_its_rows_with_the_pick_selected() {
    use crate::access::{ROOT, Tree};
    let item = Item::combo("renderer", 10, 10, 120, &["auto", "gles2", "vulkan"], 3).picked(1);
    let form = Form::new(vec![item]);
    let mut tree = Tree::window("T", (200, 100));
    let focus = form.access(&mut tree, ROOT, &tr(), 11).expect("focus");
    assert_eq!(tree.get(focus).unwrap().role(), Role::ComboBox);
    let picked: Vec<_> = tree
        .nodes()
        .filter(|(_, n)| n.role() == Role::ListBoxOption && n.is_selected() == Some(true))
        .map(|(_, n)| n.label().unwrap_or_default().to_string())
        .collect();
    assert_eq!(picked, ["gles2"]);
}

#[test]
fn the_wheel_over_a_focused_closed_combo_steps_its_pick() {
    let items = ["a", "b", "c", "d"];
    let mut f = Form::new(vec![
        Item::combo("c", 10, 10, 120, &items, 3),
        Item::check("check", 10, 50, "Check"),
    ]);
    f.focus_id("check");
    let on = at(&f, 20, 15);
    assert_eq!(f.wheel(on, WHEEL_ROWS), Event::None, "not focused");
    assert_eq!(f.combo_selected("c"), Some(0));
    f.focus_id("c");
    assert_eq!(f.wheel(on, WHEEL_ROWS), Event::Changed("c"));
    assert_eq!(f.combo_selected("c"), Some(1));
    assert_eq!(f.wheel(on, 2 * WHEEL_ROWS), Event::Changed("c"));
    assert_eq!(f.combo_selected("c"), Some(3), "two notches, two items");
    assert_eq!(f.wheel(on, WHEEL_ROWS), Event::None, "already last");
    assert_eq!(f.wheel(on, -WHEEL_ROWS), Event::Changed("c"));
    assert_eq!(f.combo_selected("c"), Some(2));
    assert_eq!(f.wheel(None, WHEEL_ROWS), Event::None, "off the combo");
}

/// A part of a notch is the combo's until it has nowhere to go, or the page it is on would scroll.
#[test]
fn the_rows_of_a_notch_one_by_one_step_a_focused_combo_once() {
    let mut f = Form::new(vec![Item::combo("c", 10, 10, 120, &["a", "b"], 2)]);
    f.focus_id("c");
    let on = at(&f, 20, 15);
    assert_eq!(f.wheel(on, 1), Event::Redraw);
    assert_eq!(f.wheel(on, 1), Event::Redraw);
    assert_eq!(f.combo_selected("c"), Some(0));
    assert_eq!(f.wheel(on, 1), Event::Changed("c"));
    assert_eq!(f.combo_selected("c"), Some(1));
    for _ in 0..3 {
        assert_eq!(f.wheel(on, 1), Event::None, "at the last item");
    }
}

#[test]
fn the_rows_of_a_notch_over_one_combo_do_not_count_over_another() {
    let items = ["a", "b"];
    let mut f = Form::new(vec![
        Item::combo("one", 10, 10, 120, &items, 2),
        Item::combo("two", 10, 50, 120, &items, 2),
    ]);
    f.focus_id("one");
    assert_eq!(f.wheel(at(&f, 20, 15), 2), Event::Redraw);
    f.focus_id("two");
    let on = at(&f, 20, 55);
    assert_eq!(f.wheel(on, 1), Event::Redraw);
    assert_eq!(f.combo_selected("two"), Some(0));
    assert_eq!(f.wheel(on, 2), Event::Changed("two"));
}

#[test]
fn a_hosted_combo_list_draws_alone_as_in_the_form_and_is_hit_where_it_was_put() {
    use crate::controls::hosted::{Anchor, Hosted};
    let theme = Theme::default();
    let t = tr();
    let items = ["a", "b", "c", "d", "e", "f"];
    let mut f = Form::new(vec![Item::combo("c", 10, 10, 120, &items, 3)]);
    assert!(f.spots().is_empty(), "nothing to show while closed");
    f.click(at(&f, 20, 15));
    let p = classic_paint(&theme.colors, 1);
    let mut whole = Canvas::new(200, 120);
    draw(&mut whole, &t, &p, &f, false, PX);
    let spots = f.spots();
    assert_eq!(spots.len(), 1);
    assert_eq!(spots[0].anchor, Anchor::Below(f.rect("c").unwrap()));
    let r = spots[0].rect;
    let mut own = Canvas::new(r.width as u32, r.height as u32);
    f.draw_level(0, &mut own, (-r.x, -r.y), &theme, &t);
    for y in 0..r.height {
        for x in 0..r.width {
            assert_eq!(own.get(x, y), whole.get(r.x + x, r.y + y), "({x}, {y})");
        }
    }
    f.host();
    let mut bare = Canvas::new(200, 120);
    draw(&mut bare, &t, &p, &f, false, PX);
    assert_eq!(bare.get(r.x + 5, r.y + 5), 0, "the form leaves the list out");
    f.place(0, (300, 400));
    let row = (r.height - 2) / 3;
    f.click(at(&f, 310, 401 + row + row / 2));
    let Control::Combo(c) = &f.items[0].control else { unreachable!() };
    assert_eq!((c.selected, c.open), (1, None), "the second row, where it was put");
}

#[test]
fn a_hosted_colour_popup_draws_alone_as_in_the_form_and_is_hit_where_it_was_put() {
    use crate::controls::hosted::{Anchor, Hosted};
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    let t = tr();
    let at_100 = (Rect::new(10, 10, 75, 21), Rect::new(10, 31, 98, 151));
    let at_200 = (Rect::new(20, 20, 150, 42), Rect::new(20, 62, 196, 302));
    for (look, size, (grown, popup)) in [
        (Interface::Classic, 100, at_100),
        (Interface::Blue, 100, at_100),
        (Interface::Blue, 200, at_200),
    ] {
        let theme = theme_for(look).with_text_size(size);
        let red = Color::rgb(255, 0, 0);
        let blue = Color::rgb(0, 0, 255);
        let palette = vec![red, blue, Color::rgb(0, 255, 0)];
        let button = Rect::new(10, 10, 75, 21);
        let mut f =
            Form::new(vec![Item::new("c", button, Control::Color(ColorButton::new(red, palette)))]);
        assert!(f.spots().is_empty(), "nothing to show while closed");
        let p = theme.paint();
        let mut whole = Canvas::new(400, 400);
        draw(&mut whole, &t, &p, &f, false, PX);
        f.click(at(&f, 25, 25));
        draw(&mut whole, &t, &p, &f, false, PX);
        let spots = f.spots();
        assert_eq!(spots.len(), 1);
        assert_eq!(spots[0].anchor, Anchor::Below(grown), "{look:?} {size}");
        let r = spots[0].rect;
        assert_eq!(r, popup, "{look:?} {size}");
        let mut own = Canvas::new(r.width as u32, r.height as u32);
        f.draw_level(0, &mut own, (-r.x, -r.y), &theme, &t);
        for y in 0..r.height {
            for x in 0..r.width {
                assert_eq!(own.get(x, y), whole.get(r.x + x, r.y + y), "{look:?} ({x}, {y})");
            }
        }
        f.host();
        let mut bare = Canvas::new(400, 400);
        draw(&mut bare, &t, &p, &f, false, PX);
        assert_eq!(bare.get(r.x + 30, r.y + 30), 0, "{look:?}: the form leaves the popup out");
        f.place(0, (300, 400));
        let (x, y) = f.units().size((5 + 23 + 9, 5 + 9));
        f.click(at(&f, 300 + x, 400 + y));
        let Control::Color(b) = &f.items[0].control else { unreachable!() };
        assert_eq!(
            (b.color, b.open),
            (blue, false),
            "{look:?}: the second swatch, where it was put"
        );
    }
}

#[test]
fn the_wheel_scrolls_an_open_combo_list() {
    let items = ["a", "b", "c", "d", "e", "f"];
    let mut f = Form::new(vec![Item::combo("c", 10, 10, 120, &items, 3)]);
    let on = at(&f, 20, 15);
    f.click(on);
    assert!(f.popup_open());
    assert_eq!(f.wheel(None, 2), Event::Redraw);
    let Control::Combo(c) = &f.items[0].control else { unreachable!() };
    assert_eq!((c.top, c.selected), (2, 0));
    assert_eq!(f.wheel(None, WHEEL_ROWS), Event::Redraw);
    assert_eq!(f.wheel(None, WHEEL_ROWS), Event::None, "at the bottom");
    assert!(f.popup_open(), "the list stays open");
}

#[test]
fn an_open_combo_highlight_follows_the_pointer() {
    let mut item = Item::combo("c", 10, 10, 120, &["a", "b", "c", "d"], 4);
    if let Control::Combo(c) = &mut item.control {
        c.items[2].greyed = true;
    }
    let mut f = Form::new(vec![item]);
    f.click(at(&f, 20, 15));
    let open = |f: &Form| match &f.items[0].control {
        Control::Combo(c) => (c.open, c.selected),
        _ => unreachable!(),
    };
    assert_eq!(open(&f), (Some(0), 0));
    // Classic's 13 px rows start under the list's top line at 32.
    let row = |r: i32| (20, 32 + 13 * r + 6);
    let (x, y) = row(1);
    assert_eq!(f.motion(x, y, at(&f, x, y)), Event::Redraw);
    assert_eq!(open(&f), (Some(1), 0));
    assert_eq!(f.motion(x, y + 1, at(&f, x, y + 1)), Event::None, "same row");
    let (x, y) = row(2);
    f.motion(x, y, at(&f, x, y));
    assert_eq!(open(&f), (Some(1), 0), "the greyed row is passed over");
    let (x, y) = row(3);
    f.motion(x, y, at(&f, x, y));
    assert_eq!(open(&f), (Some(3), 0));
    assert_eq!(f.click(at(&f, x, y)), Event::Changed("c"));
    assert_eq!(open(&f), (None, 3));
}

#[test]
fn only_a_row_picked_from_the_open_list_is_chosen() {
    let mut f = Form::new(vec![Item::combo("c", 10, 10, 120, &["a", "b", "c"], 3)]);
    f.focus_id("c");
    let row = |r| Some(Hit { item: 0, part: Part::Combo(combo::Hit::Row(r)) });
    assert_eq!(f.key(Key::Down), Event::Changed("c"));
    assert_eq!(f.key(Key::End), Event::Changed("c"));
    assert_eq!(f.key(Key::Char('a')), Event::Changed("c"));
    assert_eq!(f.take_chosen(), None, "steps on the closed combo");
    f.key(Key::Drop);
    f.key(Key::Down);
    assert_eq!(f.key(Key::Escape), Event::Redraw);
    assert_eq!(f.take_chosen(), None, "Escape");
    f.key(Key::Drop);
    f.key(Key::Down);
    assert_eq!(f.key(Key::Enter), Event::Changed("c"));
    assert_eq!(f.take_chosen(), Some("c"));
    assert_eq!(f.take_chosen(), None, "read once");
    f.key(Key::Drop);
    assert_eq!(f.key(Key::Enter), Event::Redraw, "the row already picked");
    assert_eq!(f.take_chosen(), Some("c"));
    f.key(Key::Drop);
    assert_eq!(f.click(row(2)), Event::Changed("c"));
    assert_eq!(f.take_chosen(), Some("c"));
    f.key(Key::Drop);
    assert_eq!(f.click(row(2)), Event::Redraw, "the row already picked");
    assert_eq!(f.take_chosen(), Some("c"));
}

#[test]
fn alt_o_in_an_open_colour_popup_presses_other() {
    let red = Color::rgb(255, 0, 0);
    let mut f = Form::new(vec![
        Item::new("c", Rect::new(10, 10, 75, 21), Control::Color(ColorButton::new(red, vec![red]))),
        Item::button("open", Rect::new(120, 10, 75, 23), "&Open", true, false),
    ]);
    assert_eq!(f.key(Key::Access('o')), Event::Pressed("open"), "closed, Alt+O is the form's");
    for key in [Key::Access('O'), Key::Char('o')] {
        f.click(at(&f, 20, 15));
        assert!(f.popup_open());
        assert_eq!(f.key(key.clone()), Event::Pressed("c"), "{key:?}");
        assert!(!f.popup_open(), "{key:?} closes the popup");
    }
    f.click(at(&f, 20, 15));
    assert_eq!(f.key(Key::Access('x')), Event::None);
    assert!(f.popup_open(), "another letter leaves it open");
}

#[test]
fn an_open_colour_popup_works_from_the_keyboard_and_reads_out_its_colours() {
    use crate::access::{self, accesskit::Role};
    let palette = crate::schemes::PALETTE;
    let button = Rect::new(10, 10, 75, 21);
    let opened = |from: usize, key: Option<Key>| {
        let colour = ColorButton::new(palette[from], palette.to_vec());
        let mut f = Form::new(vec![Item::new("c", button, Control::Color(colour))]);
        f.focus_id("c");
        match key {
            Some(key) => f.key(key),
            None => f.click(at(&f, 20, 15)),
        };
        assert!(f.popup_open());
        f
    };
    let space = Some(Key::Space);
    for (from, open, keys, to) in [
        (0, &space, vec![Key::Right, Key::Enter], 1),
        (0, &space, vec![Key::Down, Key::Down, Key::Left, Key::Space], 7),
        (5, &Some(Key::Drop), vec![Key::Up, Key::Enter], 1),
        (5, &space, vec![Key::End, Key::Enter], 19),
        (5, &space, vec![Key::Home, Key::Escape], 5),
        (5, &space, vec![Key::Enter], 5),
        (5, &None, vec![Key::Right, Key::Enter], 6),
        (5, &None, vec![Key::Enter], 5),
    ] {
        let mut f = opened(from, open.clone());
        let mut last = Event::None;
        for key in &keys {
            last = f.key(key.clone());
        }
        let Control::Color(b) = &f.items[0].control else { unreachable!() };
        assert_eq!((b.color, b.open), (palette[to], false), "{from} {open:?} {keys:?}");
        assert_eq!(last, Event::changed("c", from != to), "{from} {open:?} {keys:?}");
    }

    let mut f = opened(5, space);
    f.key(Key::Right);
    let mut tree = access::Tree::window("Form", (300, 300));
    let focus = f.access(&mut tree, access::ROOT, &tr(), PX).unwrap();
    let names: Vec<_> = tree
        .nodes()
        .filter(|(_, n)| n.role() == Role::Button)
        .map(|(_, n)| n.label().unwrap_or_default().to_string())
        .collect();
    assert_eq!(names.len(), 21, "{names:?}");
    let name = format!("Color 7: {}", palette[6].hex());
    assert_eq!(tree.get_mut(focus).and_then(|n| n.label()), Some(name.as_str()));
}

#[test]
fn a_press_off_an_open_list_only_closes_it() {
    let mut f = Form::new(vec![
        Item::combo("c", 60, 10, 80, &["a", "b", "c", "d"], 4),
        Item::check("check", 10, 40, "Check"),
    ]);
    let checked = |f: &Form| f.checked("check");
    for (x, y) in [(15, 45), (190, 190)] {
        f.click(at(&f, 70, 15));
        assert!(f.popup_open());
        assert_eq!(f.click(at(&f, x, y)), Event::Redraw, "({x}, {y}) closes the list");
        assert!(!f.popup_open());
        assert_eq!(f.release(), Event::None, "({x}, {y}) presses nothing");
        assert_eq!(checked(&f), Some(false));
        assert_eq!(f.combo_selected("c"), Some(0));
    }
    f.click(at(&f, 15, 45));
    assert_eq!(f.release(), Event::Changed("check"), "with the list closed");
    assert_eq!(checked(&f), Some(true));
}

#[test]
fn an_open_list_alone_lights_under_the_pointer() {
    const LONG: &str = "HP LaserJet 4250 PostScript Printer Driver";
    let mut f = Form::new(vec![
        Item::combo("c", 60, 10, 80, &["a", "b", "c", "d"], 4),
        Item::check("check", 10, 40, "Check"),
        Item::label_at("long", 10, 150, 60, LONG),
    ]);
    drawn(&f, &blue());
    let check = f.index_of("check").unwrap();
    f.click(at(&f, 70, 15));
    f.release();
    assert!(f.popup_open());
    f.motion(15, 45, at(&f, 15, 45));
    assert_eq!(f.lit(check, Light::Body), Interaction::Idle, "the check box stays cold");
    f.motion(20, 155, at(&f, 20, 155));
    f.tip_tick();
    assert_eq!(f.label_tip(), None, "the cut label tips nothing");
    let row = match at(&f, 70, 50).map(|h| h.part) {
        Some(Part::Combo(combo::Hit::Row(r))) => r,
        other => panic!("(70, 50) is on the list, not {other:?}"),
    };
    f.motion(70, 50, at(&f, 70, 50));
    let open = match &f.items[0].control {
        Control::Combo(c) => c.open,
        _ => None,
    };
    assert_eq!(open, Some(row), "the list's row under the pointer lights");

    f.click(at(&f, 190, 190));
    f.motion(15, 45, at(&f, 15, 45));
    assert_eq!(f.lit(check, Light::Body), Interaction::Hot, "with the list closed");
    f.motion(20, 155, at(&f, 20, 155));
    f.tip_tick();
    assert_eq!(f.label_tip().as_deref(), Some(LONG), "with the list closed");
}

#[test]
fn an_open_form_combo_list_takes_its_longest_row_inside_the_canvas() {
    use crate::controls::hosted::Hosted;
    const LONG: &str = "Integrated Audio Controller Speaker and Headphones";
    let theme = Theme::default();
    let t = tr();
    for s in [1, 2] {
        for (x, want_right) in [(20, None), (300, Some(400))] {
            let mut item = Item::combo("c", x, 10, 80, &["Speakers", LONG], 2);
            if let Control::Combo(c) = &mut item.control {
                c.elide = true;
            }
            let mut f = Form::new(vec![item]);
            let p = classic_paint(&theme.colors, s);
            let mut c = Canvas::new(400 * s as u32, 200 * s as u32);
            draw(&mut c, &t, &p, &f, false, PX * s as u32);
            f.click(at(&f, x + 10, 15));
            draw(&mut c, &t, &p, &f, false, PX * s as u32);
            let field = f.rect("c").unwrap();
            let need = 1 + 2 + (t.measure(LONG, false, PX * s as u32) + s - 1) / s + 3;
            let list = f.spots()[0].rect;
            match want_right {
                None => assert_eq!(
                    (list.x, list.width),
                    (field.x, need),
                    "scale {s}: from the field, as wide as the longest row"
                ),
                Some(r) => assert_eq!(
                    (list.right(), list.width),
                    (r, need),
                    "scale {s}: ends at the canvas's right edge"
                ),
            }
            let edge = list.right() - 1;
            assert_ne!(
                c.get(edge * s, (list.y + 3) * s),
                0,
                "scale {s}: the list's right edge is drawn"
            );
            let row = (list.height - 2) / 2;
            assert_eq!(
                f.popup_hit(edge - 2, list.y + 1 + row + row / 2).map(|h| h.part),
                Some(Part::Combo(combo::Hit::Row(1))),
                "scale {s}: the long row is hit at its far end"
            );
        }
    }
    let mut f = Form::new(vec![Item::combo("c", 20, 10, 80, &["a", LONG], 2)]);
    let p = classic_paint(&theme.colors, 1);
    let mut c = Canvas::new(400, 200);
    draw(&mut c, &t, &p, &f, false, PX);
    if let Some(Control::Combo(cb)) = f.item_mut("c").map(|i| &mut i.control) {
        cb.items[1].text = "Speakers".into();
        cb.toggle();
    }
    draw(&mut c, &t, &p, &f, false, PX);
    assert_eq!(
        f.spots()[0].rect.width,
        f.rect("c").unwrap().width,
        "a row that changed is measured again"
    );
}
