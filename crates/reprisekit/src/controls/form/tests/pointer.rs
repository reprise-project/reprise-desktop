use super::*;
use crate::classic::widgets::BarHit;
use crate::controls::scrollbar::{REPEAT_AFTER, REPEAT_EVERY};

fn lit_form() -> Form {
    let mut f = form();
    f.items.push(Item::new(
        "track",
        Rect::new(10, 150, 100, trackbar::HEIGHT),
        Control::TrackBar(TrackBar::new(3, 10)),
    ));
    f
}

/// Scans item `i`'s rect for a point on `part`.
fn point_on(f: &Form, i: usize, part: Part) -> (i32, i32) {
    let r = f.items[i].rect;
    (r.y..r.bottom())
        .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
        .find(|&(x, y)| at(f, x, y).is_some_and(|h| h.item == i && h.part == part))
        .expect("the part is on the item")
}

#[test]
fn under_blue_a_motion_lights_the_control_under_it_and_a_leave_clears_it() {
    let mut f = lit_form();
    drawn(&f, &blue());
    let (ok, check) = (f.index_of("ok").unwrap(), f.index_of("check").unwrap());
    assert_eq!(f.motion(20, 120, at(&f, 20, 120)), Event::Redraw);
    assert_eq!(f.lit(ok, Light::Body), Interaction::Hot);
    assert_eq!(
        f.motion(30, 121, at(&f, 30, 121)),
        Event::None,
        "a move within the button changes nothing"
    );
    assert_eq!(f.motion(60, 65, at(&f, 60, 65)), Event::Redraw);
    assert_eq!(f.lit(check, Light::Body), Interaction::Hot);
    assert_eq!(f.lit(ok, Light::Body), Interaction::Idle);
    assert_eq!(f.leave(), Event::Redraw);
    assert_eq!(f.lit(check, Light::Body), Interaction::Idle);
    assert_eq!(f.leave(), Event::None, "nothing left to clear");
}

#[test]
fn an_editable_blue_combo_lights_its_drop_only_from_the_drop() {
    let mut cb = Combo::new(&["a", "b"], 0, 4);
    cb.edit = Some(TextEdit::new("text", false));
    let mut f =
        Form::new(vec![Item::new("c", Rect::new(10, 10, 140, combo::COMBO_H), Control::Combo(cb))]);
    let theme = blue();
    drawn(&f, &theme);
    let lay = combo::layout(
        match &f.items[0].control {
            Control::Combo(c) => c,
            _ => unreachable!(),
        },
        f.items[0].rect,
        &theme.look.controls_at_100(),
    );
    let drop_at = |ptr| {
        let mut c = Canvas::new(200, 200);
        c.fill_rect(c.bounds(), theme.colors.window);
        crate::look::widgets::draw_combo_drop(&mut c, &theme.paint(), lay.drop, true, ptr, true);
        c
    };
    let same = |a: &Canvas, b: &Canvas| {
        let r = lay.drop;
        (r.y..r.bottom()).all(|y| (r.x..r.right()).all(|x| a.get(x, y) == b.get(x, y)))
    };
    let (fx, fy) = (f.items[0].rect.x + 20, f.items[0].rect.y + 10);
    assert!(matches!(at(&f, fx, fy).map(|h| h.part), Some(Part::Edit(_))));
    f.motion(fx, fy, at(&f, fx, fy));
    assert_eq!(f.lit(0, Light::Field), Interaction::Hot, "the field lights");
    assert!(
        same(&drawn(&f, &theme), &drop_at(Interaction::Idle)),
        "with the pointer on the field the drop draws Normal"
    );
    let (dx, dy) = point_on(&f, 0, Part::Combo(combo::Hit::Drop));
    f.motion(dx, dy, at(&f, dx, dy));
    assert!(
        same(&drawn(&f, &theme), &drop_at(Interaction::Hot)),
        "with the pointer on the drop it draws Hot"
    );
}

#[test]
fn under_classic_hover_asks_no_redraw_but_a_held_button_dragged_off_does() {
    let mut f = lit_form();
    drawn(&f, &Theme::default());
    assert_eq!(f.motion(20, 120, at(&f, 20, 120)), Event::None);
    assert_eq!(f.leave(), Event::None);
    let ok = at(&f, 20, 120);
    assert_eq!(f.click(ok), Event::Redraw);
    assert_eq!(f.motion(300, 300, None), Event::Redraw, "dragged off");
    assert_eq!(f.motion(20, 120, ok), Event::Redraw, "back on");
    assert_eq!(f.release(), Event::Pressed("ok"));
}

#[test]
fn a_blue_form_draws_the_hot_button_and_a_held_one_dragged_off_at_rest() {
    let theme = blue();
    let mut f = lit_form();
    let rest = drawn(&f, &theme);
    let ok = at(&f, 20, 120);
    f.motion(20, 120, ok);
    let hot = drawn(&f, &theme);
    for (x, y) in [(7, 2), (3, 10)] {
        let (h, r) = (hot.get(10 + x, 110 + y), rest.get(10 + x, 110 + y));
        assert_ne!(h, r, "the hot ring lights ({x}, {y})");
    }
    f.click(ok);
    let held = drawn(&f, &theme);
    let (h, r) = (held.get(10 + 10, 110 + 3), rest.get(10 + 10, 110 + 3));
    assert!(h & 0xFF < r & 0xFF, "the pushed face is darker at its top");
    f.motion(300, 300, None);
    let off = drawn(&f, &theme);
    let r = f.items[f.index_of("ok").unwrap()].rect;
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            assert_eq!(off.get(x, y), rest.get(x, y), "({x}, {y}) is at rest");
        }
    }
    f.motion(20, 120, ok);
    assert!(drawn(&f, &theme) == held, "back on, it is pushed again");
}

#[test]
fn a_blue_check_box_draws_pressed_while_held_and_ticks_on_the_release() {
    let theme = blue();
    let mut f = lit_form();
    drawn(&f, &theme);
    use crate::style::{Check, Part, State};
    let box_px = |c: &Canvas, x: i32, y: i32| c.get(10 + x, 60 + y);
    let frame = |check: Check, state: State, x: i32, y: i32| {
        let mut c = Canvas::new(13, 13);
        let r = Rect::new(0, 0, 13, 13);
        crate::blue::style().draw_check(&mut c, r, Part::CheckBox, check, state, 1);
        c.get(x, y)
    };
    f.motion(60, 65, at(&f, 60, 65));
    let hot = drawn(&f, &theme);
    let lit = frame(Check::Unchecked, State::Hot, 1, 1);
    assert_eq!(box_px(&hot, 1, 1), lit, "the orange ring");
    assert_eq!(box_px(&hot, 6, 6), frame(Check::Unchecked, State::Hot, 6, 6), "no tick yet");
    assert_eq!(f.click(at(&f, 60, 65)), Event::Redraw);
    let held = drawn(&f, &theme);
    assert_eq!(
        box_px(&held, 1, 1),
        frame(Check::Unchecked, State::Pressed, 1, 1),
        "the pressed well"
    );
    assert_eq!(
        box_px(&held, 6, 6),
        frame(Check::Unchecked, State::Pressed, 6, 6),
        "the pressed fill, no tick"
    );
    assert_eq!(f.release(), Event::Changed("check"));
    let after = drawn(&f, &theme);
    assert_eq!(box_px(&after, 1, 1), lit, "hot again");
    let tick = crate::blue::Variant::Blue.scheme().check_box.normal_checked.mark;
    assert_eq!(box_px(&after, 6, 7), 0xFF00_0000 | tick.unwrap().argb(), "the tick");
}

#[test]
fn a_check_box_and_a_radio_toggle_on_the_release_over_them_in_every_look() {
    use crate::interface::Interface;
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(look);
        let mut f = Form::new(vec![
            Item::check("check", 10, 10, "&Check"),
            Item::radio("up", 10, 40, "&Up", "dir"),
            Item::radio("down", 10, 70, "&Down", "dir").checked(true),
        ]);
        drawn(&f, &theme);
        for id in ["check", "up"] {
            let i = f.index_of(id).unwrap();
            let (x, y) = point_on(&f, i, Part::Body);
            let on = at(&f, x, y);
            let was = f.checked(id).unwrap();
            assert_eq!(f.click(on), Event::Redraw, "{look:?} {id}: held");
            assert_eq!(f.lit(i, Light::Body), Interaction::Pressed);
            assert_eq!(f.checked(id), Some(was), "{look:?} {id}: the press waits");
            f.motion(300, 300, None);
            assert_eq!(f.lit(i, Light::Body), Interaction::Idle, "dragged off");
            assert_eq!(f.release(), Event::Redraw, "{look:?} {id}: released off");
            assert_eq!(f.checked(id), Some(was), "{look:?} {id}: unchanged");
            f.click(on);
            f.motion(300, 300, None);
            f.motion(x, y, on);
            assert_eq!(f.lit(i, Light::Body), Interaction::Pressed, "back on");
            assert_eq!(f.release(), Event::Changed(id), "{look:?} {id}");
            assert_eq!(f.checked(id), Some(!was), "{look:?} {id}: toggled");
            assert_eq!(f.lit(i, Light::Body), Interaction::Hot, "{look:?} {id}");
        }
        assert_eq!(f.checked("down"), Some(false), "{look:?}: up cleared down");
        let up = at(&f, 12, 42);
        f.click(up);
        assert_eq!(f.release(), Event::Redraw, "{look:?}: up is already picked");
        assert_eq!(f.checked("up"), Some(true), "{look:?}: up stays picked");
        f.set_enabled("check", false);
        let check = at(&f, 12, 12);
        assert_eq!(f.click(check), Event::None, "{look:?}: greyed");
        assert!(!f.holding(), "{look:?}: a greyed box is not held");
        assert_eq!(f.release(), Event::None, "{look:?}: greyed");
        assert_eq!(f.checked("check"), Some(true), "{look:?}: greyed, unchanged");
    }
}

#[test]
fn the_gap_between_a_choice_mark_and_its_label_takes_the_click_in_every_look() {
    use crate::interface::Interface;
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(look);
        let f = Form::new(vec![
            Item::check("check", 10, 10, "&Check"),
            Item::radio("radio", 10, 40, "&Radio", "g"),
        ]);
        drawn(&f, &theme);
        let cm = f.controls();
        for (id, mark_right, label_x) in
            [("check", cm.check, cm.check_label), ("radio", cm.radio_x + cm.radio, cm.radio_label)]
        {
            let r = f.rect(id).unwrap();
            if look == Interface::Classic {
                assert!(label_x > mark_right, "{id}: Classic leaves a gap");
            }
            let y = r.y + r.height / 2;
            for x in r.x + mark_right - 1..=r.x + label_x {
                assert_eq!(
                    at(&f, x, y).map(|h| h.item),
                    f.index_of(id),
                    "{look:?} {id}: x {x} takes the click"
                );
            }
        }
    }
}

#[test]
fn a_blue_spin_button_lights_hot_and_pressed() {
    let theme = blue();
    let mut f = lit_form();
    drawn(&f, &theme);
    let i = f.index_of("spin").unwrap();
    let (x, y) = point_on(&f, i, Part::UpDown(updown::Hit::Up));
    assert_eq!(f.motion(x, y, at(&f, x, y)), Event::Redraw);
    assert_eq!(f.spin_lit(i), Some((Arrow::Up, Interaction::Hot)));
    let up = match &f.items[i].control {
        Control::UpDown(u) => {
            updown::layout_for(u, f.items[i].rect, &theme.look.controls_at_100(), TextUnits::ONE).up
        }
        _ => unreachable!("spin is an up-down"),
    };
    let edge = |state| {
        let st = crate::blue::style();
        let img = st.part(crate::style::Part::SpinUp).unwrap();
        let f = img.frame(state);
        img.atlas.get(f.x, f.y + 3)
    };
    let hot = drawn(&f, &theme);
    assert_eq!(hot.get(up.x, up.y + 3), edge(crate::style::State::Hot), "the hot button's edge");
    f.click(at(&f, x, y));
    assert_eq!(f.spin_lit(i), Some((Arrow::Up, Interaction::Pressed)));
    let held = drawn(&f, &theme);
    assert_eq!(
        held.get(up.x, up.y + 3),
        edge(crate::style::State::Pressed),
        "the held button's edge"
    );
    assert_eq!(f.release(), Event::Redraw, "back to hot");
    assert_eq!(f.spin_lit(i), Some((Arrow::Up, Interaction::Hot)));
}

#[test]
fn a_trackbar_thumb_moved_by_keys_or_the_host_follows_the_pointer() {
    let mut f = lit_form();
    drawn(&f, &blue());
    let i = f.index_of("track").unwrap();
    f.set_focus(Some(i));
    let (x, y) = point_on(&f, i, Part::TrackBar(trackbar::Hit::Thumb));
    f.motion(x, y, at(&f, x, y));
    assert_eq!(f.lit(i, Light::Thumb), Interaction::Hot);
    // A position is 9 or 10 px; the pointer is on the thumb's left column.
    assert_eq!(f.key(Key::Right), Event::Changed("track"));
    assert_eq!(f.lit(i, Light::Thumb), Interaction::Idle, "moved off it");
    assert_eq!(f.key(Key::Left), Event::Changed("track"));
    assert_eq!(f.lit(i, Light::Thumb), Interaction::Hot, "back under it");
    f.set_track("track", 5);
    assert_eq!(f.lit(i, Light::Thumb), Interaction::Idle);
    f.set_track("track", 3);
    assert_eq!(f.lit(i, Light::Thumb), Interaction::Hot);
    f.leave();
    f.set_track("track", 4);
    f.set_track("track", 3);
    assert_eq!(f.lit(i, Light::Thumb), Interaction::Idle);
}

#[test]
fn carry_keeps_the_controls_and_focus_and_takes_the_new_text() {
    let built = |line: &str| {
        Form::new(vec![
            Item::label_at("line", 10, 10, 200, line),
            Item::check("check", 10, 30, "&Remember"),
            Item::button("ok", Rect::new(10, 60, 75, 23), "OK", true, true),
        ])
    };
    let mut old = built("One long line");
    old.set_check("check", true);
    old.focus_id("ok");
    let mut new = built("One long");
    new.carry(&old);
    assert_eq!(new.checked("check"), Some(true));
    assert_eq!(new.focus(), new.index_of("ok"));
    assert_eq!(
        new.item("line").map(|i| &i.control),
        built("One long").item("line").map(|i| &i.control)
    );
}

#[test]
fn carry_pointer_keeps_a_held_check_spin_and_thumb_pressed_and_dragging_across_a_rebuild() {
    let theme = blue();

    let mut f = lit_form();
    drawn(&f, &theme);
    let check = f.index_of("check").unwrap();
    assert_eq!(f.click(at(&f, 60, 65)), Event::Redraw);
    let mut rebuilt = lit_form();
    rebuilt.carry_pointer(&f);
    drawn(&rebuilt, &theme);
    assert_eq!(rebuilt.held_item(), Some(check));
    assert_eq!(rebuilt.lit(check, Light::Body), Interaction::Pressed);
    assert_eq!(rebuilt.release(), Event::Changed("check"));
    assert_eq!(rebuilt.checked("check"), Some(true));
    assert_eq!(rebuilt.lit(check, Light::Body), Interaction::Hot);

    let mut f = lit_form();
    drawn(&f, &theme);
    let spin_i = f.index_of("spin").unwrap();
    let (x, y) = point_on(&f, spin_i, Part::UpDown(updown::Hit::Up));
    f.motion(x, y, at(&f, x, y));
    assert_eq!(f.click(at(&f, x, y)), Event::Changed("spin"));
    assert_eq!(spin(&f).value(), 11);
    // A real host rebuilds the page from the model the press just changed.
    let mut rebuilt = lit_form();
    rebuilt.items[spin_i].control = f.items[spin_i].control.clone();
    rebuilt.carry_pointer(&f);
    drawn(&rebuilt, &theme);
    assert_eq!(rebuilt.spin_lit(spin_i), Some((Arrow::Up, Interaction::Pressed)));
    assert_eq!(rebuilt.release(), Event::Redraw, "back to hot");
    assert_eq!(rebuilt.spin_lit(spin_i), Some((Arrow::Up, Interaction::Hot)));
    assert_eq!(spin(&rebuilt).value(), 11, "release did not step it again");

    let mut f = lit_form();
    drawn(&f, &theme);
    let track = f.index_of("track").unwrap();
    let (x, y) = point_on(&f, track, Part::TrackBar(trackbar::Hit::Thumb));
    f.motion(x, y, at(&f, x, y));
    f.click(at(&f, x, y));
    f.motion(x, 300, None);
    assert_eq!(f.lit(track, Light::Thumb), Interaction::Pressed, "off it, still sticky");
    let mut rebuilt = lit_form();
    rebuilt.carry_pointer(&f);
    drawn(&rebuilt, &theme);
    assert_eq!(
        rebuilt.lit(track, Light::Thumb),
        Interaction::Pressed,
        "sticky pressed survives the rebuild"
    );
    assert_eq!(
        rebuilt.motion(200, 300, None),
        Event::Changed("track"),
        "the held thumb follows the pointer after the rebuild"
    );
    assert_eq!(rebuilt.track_pos("track"), Some(9));
    rebuilt.release();
    assert_eq!(rebuilt.lit(track, Light::Thumb), Interaction::Idle, "released off it");
}

#[test]
fn carry_pointer_drops_a_thumb_drag_whose_item_is_gone_or_no_longer_a_trackbar() {
    let theme = blue();
    let mut f = lit_form();
    drawn(&f, &theme);
    let track = f.index_of("track").unwrap();
    let (x, y) = point_on(&f, track, Part::TrackBar(trackbar::Hit::Thumb));
    f.click(at(&f, x, y));
    assert_eq!(f.drag, Some(Drag::TrackBar(track)));

    let mut gone = form();
    gone.carry_pointer(&f);
    assert_eq!(gone.drag, None);

    let mut changed = lit_form();
    let check = changed.index_of("check").unwrap();
    changed.items[track].control = changed.items[check].control.clone();
    changed.carry_pointer(&f);
    assert_eq!(changed.drag, None);
}

#[test]
fn carry_pointer_keeps_a_scrollbar_thumb_drag_only_while_its_item_stays_put() {
    let mut f = form();
    let combo = f.index_of("combo").unwrap();
    let held = Drag::Bar { item: combo, thumb: crate::controls::scrollbar::ThumbDrag::default() };
    f.drag = Some(held);

    let mut same = form();
    same.carry_pointer(&f);
    assert_eq!(same.drag, Some(held));

    let mut moved = form();
    moved.items[combo].rect.y += 10;
    moved.carry_pointer(&f);
    assert_eq!(moved.drag, None);
}

#[test]
fn an_edit_sweep_survives_carry_but_not_carry_pointer() {
    let built = || Form::new(vec![Item::edit("edit", Rect::new(10, 10, 100, 21), "x", true)]);
    let mut f = built();
    f.drag = Some(Drag::Edit(0));

    let mut pointer_only = built();
    pointer_only.carry_pointer(&f);
    assert_eq!(pointer_only.drag, None);

    let mut kept = built();
    kept.carry(&f);
    assert_eq!(kept.drag, Some(Drag::Edit(0)));
}

#[test]
fn carry_pointer_keeps_a_hot_edit_and_an_editable_combo_field_lit() {
    let form = || {
        let mut cb = Combo::new(&["a"], 0, 4);
        cb.edit = Some(TextEdit::new("text", false));
        Form::new(vec![
            Item::edit("edit", Rect::new(10, 10, 100, 21), "x", true),
            Item::new("combo", Rect::new(10, 40, 140, combo::COMBO_H), Control::Combo(cb)),
        ])
    };
    let theme = blue();
    for (id, part, light) in
        [("edit", Part::Edit(0), Light::Body), ("combo", Part::Edit(0), Light::Field)]
    {
        let mut f = form();
        drawn(&f, &theme);
        let i = f.index_of(id).unwrap();
        let (x, y) = (f.items[i].rect.x + 20, f.items[i].rect.y + 10);
        let hit = at(&f, x, y);
        assert_eq!(
            hit.map(|h| (h.item, std::mem::discriminant(&h.part))),
            Some((i, std::mem::discriminant(&part))),
            "{id}: the point is on its field"
        );
        f.motion(x, y, hit);
        assert_eq!(f.lit(i, light), Interaction::Hot, "{id} lights");
        let mut rebuilt = form();
        rebuilt.carry_pointer(&f);
        assert_eq!(rebuilt.lit(i, light), Interaction::Hot, "{id} stays hot across the rebuild");
    }
}

#[test]
fn carry_pointer_drops_a_held_item_the_rebuild_no_longer_has() {
    let mut f = lit_form();
    drawn(&f, &blue());
    assert_eq!(f.click(at(&f, 20, 120)), Event::Redraw, "ok held");
    assert_eq!(f.held_item(), f.index_of("ok"));

    let mut rebuilt = Form::new(lit_form().items.into_iter().filter(|it| it.id != "ok").collect());
    rebuilt.carry_pointer(&f);
    assert!(!rebuilt.holding(), "the held button no longer exists");
    assert_eq!(rebuilt.pointer.hot(), None);
}

#[test]
fn the_pointer_is_an_i_beam_on_live_text_fields_and_a_hand_on_a_live_link() {
    let mut editable = Combo::new(&["a"], 0, 4);
    editable.edit = Some(TextEdit::new("text", false));
    let link = |enabled| Control::Link { label: "More".into(), enabled, task: false };
    let mut f = Form::new(vec![
        Item::edit("edit", Rect::new(10, 10, 100, 21), "x", true),
        Item::edit("greyed", Rect::new(10, 40, 100, 21), "x", false),
        Item::new("combo", Rect::new(10, 70, 140, combo::COMBO_H), Control::Combo(editable)),
        Item::new(
            "list",
            Rect::new(10, 100, 140, combo::COMBO_H),
            Control::Combo(Combo::new(&["a"], 0, 4)),
        ),
        Item::new("link", Rect::new(10, 130, 60, 13), link(true)),
        Item::new("dead", Rect::new(80, 130, 60, 13), link(false)),
    ]);
    drawn(&f, &Theme::default());
    let shape_on = |f: &Form, id: &str| {
        let r = f.items[f.index_of(id).unwrap()].rect;
        f.shape(at(f, r.x + 20, r.y + 6))
    };
    for (id, want) in [
        ("edit", Shape::Text),
        ("greyed", Shape::Default),
        ("combo", Shape::Text),
        ("list", Shape::Default),
        ("link", Shape::Hand),
        ("dead", Shape::Default),
    ] {
        assert_eq!(shape_on(&f, id), want, "{id}");
    }
    assert_eq!(f.shape(None), Shape::Default);
    let (x, y) = (30, 16);
    f.click(at(&f, x, y));
    f.motion(150, 190, at(&f, 150, 190));
    assert_eq!(
        f.shape(at(&f, 150, 190)),
        Shape::Text,
        "a sweep through the edit keeps the I-beam off it"
    );
}

#[test]
fn a_press_on_an_open_combo_lists_thumb_keeps_the_list_open_through_the_release() {
    let names: Vec<String> = (0..20).map(|i| format!("item {i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut f = Form::new(vec![Item::new(
        "c",
        Rect::new(10, 10, 140, combo::COMBO_H),
        Control::Combo(Combo::new(&names, 0, 4)),
    )]);
    drawn(&f, &Theme::default());
    f.key(Key::Drop);
    let lay = match &f.items[0].control {
        Control::Combo(c) => f.combo_layout(0, c, f.items[0].rect),
        _ => unreachable!(),
    };
    let sb = lay.scrollbar.expect("20 rows in 4 scroll");
    let thumb = (sb.y..sb.bottom())
        .find_map(|y| {
            at(&f, sb.x + sb.width / 2, y).filter(|h| {
                matches!(
                    h.part,
                    Part::Combo(combo::Hit::Bar(crate::classic::widgets::BarHit::Thumb(_)))
                )
            })
        })
        .expect("the thumb");
    f.click(Some(thumb));
    assert!(matches!(f.drag, Some(Drag::Bar { item: 0, .. })), "the thumb is held");
    let open = |f: &Form| matches!(&f.items[0].control, Control::Combo(c) if c.open.is_some());
    assert!(open(&f), "the press keeps the list open");
    f.release();
    assert!(open(&f), "and so does the release");
}

#[test]
fn a_shift_press_and_a_drag_keep_the_selections_other_end() {
    let number = Control::UpDown(UpDown::new(1234, 1, 9999));
    for (item, part) in [
        (
            Item::edit("name", Rect::new(10, 10, 150, 21), "word", true),
            Part::Edit as fn(usize) -> Part,
        ),
        (Item::new("copies", Rect::new(10, 10, 50, 20), number), |at| {
            Part::UpDown(updown::Hit::Edit(at))
        }),
    ] {
        let mut f = Form::new(vec![item]);
        let mut press = |at, time, extend| {
            let hit = Hit { item: 0, part: part(at) };
            let click = crate::pointer::Click { x: 20, y: 20, time, double_ms: 500 };
            f.press(Some(hit), click, extend);
            match f.focused_edit() {
                Some(FocusedEdit::Line(e)) => e.selection(),
                _ => unreachable!(),
            }
        };
        assert_eq!(press(3, 1000, false), 3..3);
        assert_eq!(press(1, 3000, true), 1..3);
        assert_eq!(press(4, 5000, true), 3..4, "the first press stays the end");
        assert_eq!(press(4, 7000, false), 4..4);
        for (x, picked) in [(11, 0..4), (300, 4..4)] {
            // Above the field, where a held sweep still follows the pointer's x.
            f.motion(x, 2, f.hit(x, 2, &tr(), PX));
            match f.focused_edit() {
                Some(FocusedEdit::Line(e)) => assert_eq!(e.selection(), picked, "{x}"),
                _ => unreachable!(),
            }
        }
    }
}

#[test]
fn a_motion_on_a_form_with_a_check_box_measures_no_list_rows() {
    let t = tr();
    let zones: Vec<String> = (0..600).map(|i| format!("(GMT) Zone number {i}")).collect();
    let zones: Vec<&str> = zones.iter().map(String::as_str).collect();
    let f = Form::new(vec![
        Item::combo("zone", 10, 10, 200, &zones, 8),
        Item::check("dst", 10, 50, "Follow daylight saving"),
    ]);
    crate::text::take_scanned();
    assert!(f.hit(15, 55, &t, PX).is_some_and(|h| h.item == 1));
    let read = crate::text::take_scanned();
    assert!((1..600).contains(&read), "{read} bytes");
}

#[test]
fn a_held_list_arrow_scrolls_on_ticks_until_the_release() {
    let t = tr();
    let names: Vec<String> = (0..20).map(|i| format!("item {i}")).collect();
    let icons = iconlist::IconList::new(names.clone(), vec![None; 20], None);
    let r = Rect::new(10, 10, 140, 80);
    let bar = BarHit::Forward;
    let cases = [
        (
            Control::ListBox { list: ListBox::new(names, None), icons: Vec::new() },
            Part::List(listbox::Hit::Bar(bar)),
        ),
        (Control::IconList(Box::new(icons)), Part::IconList(iconlist::Hit::Bar(bar))),
    ];
    for (control, part) in cases {
        let mut f = Form::new(vec![Item::new("list", r, control)]);
        drawn(&f, &Theme::default());
        let at = |f: &Form| match &f.items[0].control {
            Control::ListBox { list, .. } => list.top,
            Control::IconList(l) => l.left,
            _ => unreachable!(),
        };
        let t0 = std::time::Instant::now();
        f.click(Some(Hit { item: 0, part }));
        assert!(f.ticking());
        assert_eq!(f.tick(t0, &t, PX), Event::None, "the first tick sets the pause");
        assert_eq!(f.tick(t0 + REPEAT_AFTER, &t, PX), Event::Redraw);
        assert_eq!(at(&f), 2, "{part:?}");
        f.motion(0, 0, None);
        assert_eq!(f.tick(t0 + REPEAT_AFTER + REPEAT_EVERY, &t, PX), Event::None, "off the arrow");
        f.release();
        assert!(!f.ticking());
    }
}

#[test]
fn a_held_arrow_of_a_memos_bottom_bar_goes_on_by_the_presss_step() {
    let t = tr();
    let r = Rect::new(10, 10, 140, 80);
    let f = &mut Form::new(vec![Item::memo("log", r, &"a long line ".repeat(20), true)]);
    drawn(f, &Theme::default());
    let on_arrow = |x: &i32| {
        use crate::classic::widgets::BarHit::Forward;
        let hit = f.hit(*x, r.bottom() - 6, &t, PX);
        matches!(hit.map(|h| h.part), Some(Part::MemoBar { hit: Forward, .. }))
    };
    let x = (r.x..r.right()).find(on_arrow).expect("a bottom bar");
    let left = |f: &Form| match &f.items[0].control {
        Control::Memo(m) => m.view.get().left,
        _ => unreachable!(),
    };
    f.click(f.hit(x, r.bottom() - 6, &t, PX));
    let (t0, step) = (std::time::Instant::now(), left(f));
    assert!(step > 0 && f.ticking());
    assert_eq!(f.tick(t0, &t, PX), Event::None, "the first tick sets the pause");
    assert_eq!(f.tick(t0 + REPEAT_AFTER, &t, PX), Event::Redraw);
    assert_eq!(left(f), 2 * step);
    f.motion(0, 0, None);
    assert_eq!(f.tick(t0 + 2 * REPEAT_AFTER, &t, PX), Event::None, "off the arrow");
}

#[test]
fn a_held_arrow_of_a_drop_list_ends_as_escape_closes_the_list() {
    let t = tr();
    let mut c = Combo::new(&["row"; 20], 0, 5);
    c.open = Some(0);
    let mut f = Form::new(vec![Item::new("c", Rect::new(10, 10, 140, 22), Control::Combo(c))]);
    f.focus_id("c");
    drawn(&f, &Theme::default());
    let t0 = std::time::Instant::now();
    f.click(Some(Hit { item: 0, part: Part::Combo(combo::Hit::Bar(BarHit::Forward)) }));
    f.tick(t0, &t, PX);
    assert!(f.ticking());
    f.key(Key::Escape);
    assert_eq!(f.tick(t0 + REPEAT_AFTER, &t, PX), Event::None);
    assert!(!f.ticking());
}
