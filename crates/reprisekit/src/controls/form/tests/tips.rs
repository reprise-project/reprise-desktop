use super::*;

const LONG: &str = "HP LaserJet 4250 PostScript Printer Driver";

fn long_label_form() -> Form {
    Form::new(vec![
        Item::label_at("short", 10, 10, 120, "Model:"),
        Item::label_at("long", 10, 30, 120, LONG),
    ])
}

#[test]
fn a_label_wider_than_its_rect_tips_its_whole_text_after_a_blink() {
    let text = tr();
    let mut form = long_label_form();
    draw(
        &mut Canvas::new(200, 60),
        &text,
        &classic_paint(&Theme::default().colors, 1),
        &form,
        false,
        PX,
    );
    assert_eq!(
        *form.rendered.ellipsized.borrow(),
        vec![(1, None)],
        "only the long label is cut"
    );

    assert_eq!(form.motion(20, 15, None), Event::None);
    assert!(!form.tip_tick(), "a label that fits has no tip");
    assert_eq!(form.label_tip(), None);

    form.motion(20, 35, None);
    assert_eq!(form.label_tip(), None, "no tip before a blink");
    assert!(form.tip_tick());
    assert_eq!(form.label_tip().as_deref(), Some(LONG));
    assert!(!form.tip_tick());
    assert_eq!(
        form.motion(25, 35, None),
        Event::None,
        "moving on the label keeps it up"
    );
    assert_eq!(form.label_tip().as_deref(), Some(LONG));

    assert_eq!(
        form.motion(20, 15, None),
        Event::Redraw,
        "moving off takes it down"
    );
    assert_eq!(form.label_tip(), None);
    form.motion(20, 35, None);
    form.tip_tick();
    assert_eq!(form.leave(), Event::Redraw);
    assert_eq!(form.label_tip(), None);

    form.motion(20, 35, None);
    let ups: Vec<bool> = (0..=TIP_TICKS).map(|_| form.tip_tick()).collect();
    assert_eq!(
        ups.iter().filter(|&&b| b).count(),
        2,
        "it comes up and pops after a while"
    );
    assert_eq!(form.label_tip(), None);
}

#[test]
fn an_ellipsized_label_keeps_an_access_key_the_cut_leaves() {
    let text = tr();
    let form = Form::new(vec![Item::label_at("cut", 0, 0, 80, "")]);
    let cut = |label: &str| ellipsized(&form, 0, &text, label, 80, PX).into_owned();
    let kept = cut("&Maximum size of the Recycle Bin");
    assert!(kept.starts_with("&Max") && kept.ends_with("..."), "{kept}");
    let gone = cut("Maximum size of the Recycle &Bin");
    assert!(!gone.contains('&') && gone.ends_with("..."), "{gone}");
    let amp = cut("R&&D: maximum size of the Recycle Bin");
    assert!(amp.starts_with("R&&D") && amp.ends_with("..."), "{amp}");
    assert_eq!(cut("&Size"), "&Size", "fits");
}

#[test]
fn a_cut_button_label_fits_its_button_and_keeps_its_access_key() {
    let (text, u) = (tr(), TextUnits::ONE);
    let cut = button_cut(&text, "&Maximum size of the Recycle Bin", 75, PX, u);
    assert!(cut.starts_with("&M") && cut.ends_with("..."), "{cut}");
    assert!(button_need(&text, &cut, PX, u) <= 75, "{cut} fits 75 px");
    assert_eq!(button_cut(&text, "&Start", 75, PX, u), "&Start", "fits");
}

#[test]
fn a_label_running_past_its_window_ends_in_an_ellipsis_at_the_edge() {
    let text = tr();
    let form = Form::new(vec![Item::label_at("wide", 10, 10, 400, LONG)]);
    let theme = Theme::default();
    let p = classic_paint(&theme.colors, 1);
    draw(&mut Canvas::new(500, 40), &text, &p, &form, false, PX);
    assert!(
        form.rendered.ellipsized.borrow().is_empty(),
        "fits in a wide window"
    );
    draw(&mut Canvas::new(120, 40), &text, &p, &form, false, PX);
    assert_eq!(
        *form.rendered.ellipsized.borrow(),
        vec![(0, None)],
        "cut at the window's edge"
    );
}

#[test]
fn a_check_or_radio_label_cut_by_the_next_control_tips_its_whole_text() {
    let text = tr();
    let mut form = Form::new(vec![
        Item::check("fits", 10, 10, "Model"),
        Item::check("long", 10, 30, LONG),
        Item::radio("pick", 10, 50, LONG, "g"),
        Item::button_at("b1", 150, 26, 60, "Go", true),
        Item::button_at("b2", 150, 46, 60, "Go", true),
    ]);
    let theme = Theme::default();
    let p = classic_paint(&theme.colors, 1);
    draw(&mut Canvas::new(300, 100), &text, &p, &form, false, PX);
    assert_eq!(
        *form.rendered.ellipsized.borrow(),
        vec![(1, None), (2, None)],
        "the labels running into a button are cut"
    );
    form.motion(40, 15, None);
    assert!(!form.tip_tick(), "a check box label that fits has no tip");
    for y in [35, 55] {
        form.motion(40, y, None);
        assert!(form.tip_tick(), "at {y}");
        assert_eq!(form.label_tip().as_deref(), Some(LONG), "at {y}");
    }
}

#[test]
fn a_greyed_check_box_tips_why_and_a_reader_hears_it() {
    let why = "Tasks that run once are not run later.";
    let mut form = Form::new(vec![Item::check("late", 10, 10, "Run later").tip(why)]);
    form.set_enabled("late", false);
    let theme = Theme::default();
    let p = classic_paint(&theme.colors, 1);
    draw(&mut Canvas::new(200, 40), &tr(), &p, &form, false, PX);
    form.motion(40, 15, None);
    assert!(form.tip_tick());
    assert_eq!(form.label_tip().as_deref(), Some(why));
    let mut tree = crate::access::Tree::window("New Task", (200, 40));
    form.access(&mut tree, crate::access::ROOT, &tr(), PX);
    assert!(tree.nodes().any(|(_, n)| n.description() == Some(why)));
}

/// A check box built narrower than its label, with the form reaching further right on
/// another row, draws its label cut, and the audit reports it.
#[test]
fn the_audit_reports_a_check_box_label_cut_at_its_own_edge() {
    let text = TextRenderer::load(&FontConfig::default());
    let mut narrow = Item::check("narrow", 10, 10, LONG);
    narrow.rect.width = 60;
    let wide = Item::label_at("wide", 10, 40, 400, "x");
    let form = Form::new(vec![narrow, wide]);
    let theme = Theme::default();
    let p = classic_paint(&theme.colors, 1);
    draw(&mut Canvas::new(500, 100), &text, &p, &form, false, 11);
    assert_eq!(
        *form.rendered.ellipsized.borrow(),
        vec![(0, None)],
        "the label draws cut"
    );
    assert!(
        matches!(form.overflows(&text, 11)[..], [("narrow", by)] if by > 0),
        "the audit reports the cut label, got {:?}",
        form.overflows(&text, 11)
    );
}

/// At 200% a box-sized check box's or radio's rect grows past where its label starts; the
/// label still runs to the form's edge. A check box built wider is still cut at its edge.
#[test]
fn a_grown_box_sized_check_or_radio_keeps_its_whole_label() {
    let text = TextRenderer::load(&FontConfig::default());
    let mut wide = Item::check("wide", 10, 50, LONG);
    wide.rect.width = 60;
    let form = Form::new(vec![
        Item::check("check", 10, 10, "Turn on Bluetooth"),
        Item::radio("radio", 10, 30, "Turn on Bluetooth", "g"),
        wide,
    ]);
    let theme = Theme::default();
    let p = Paint {
        text: TextUnits::new(22, 11),
        ..classic_paint(&theme.colors, 1)
    };
    draw(&mut Canvas::new(800, 200), &text, &p, &form, false, 22);
    assert_eq!(
        *form.rendered.ellipsized.borrow(),
        vec![(2, None)],
        "only the check box built 60 px wide is cut"
    );
}

#[test]
fn a_long_label_ends_in_an_ellipsis_at_scale_1_and_2() {
    crate::pins::fonts();
    let text = tr();
    let theme = Theme::default();
    let cs = &theme.colors;
    let mut got = Vec::new();
    for s in [1, 2] {
        let mut form = Form::new(vec![
            Item::label_at("left", 10, 10, 120, LONG),
            Item::value_at("right", 10, 30, 120, LONG),
            Item::label_at("grey", 10, 50, 120, LONG).enabled(false),
        ]);
        let mut c = Canvas::with_scale(160, 120, s);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(&mut c, &text, &classic_paint(cs, 1), &form, false, PX);

        let cut = text.ellipsize(LONG, 120, false, PX);
        assert!(cut.text.ends_with("...") && cut.text.len() < LONG.len());
        let mut want = Canvas::with_scale(160, 120, s);
        want.fill_rect(want.bounds(), cs.button_face);
        let plain = Form::new(vec![
            Item::label_at("left", 10, 10, 120, &cut.text),
            Item::value_at("right", 10, 30, 120, &cut.text),
            Item::label_at("grey", 10, 50, 120, &cut.text).enabled(false),
        ]);
        draw(&mut want, &text, &classic_paint(cs, 1), &plain, false, PX);
        assert_eq!(c.pixels, want.pixels, "@{s}: drawn as the cut text");
        got.push((format!("labels @{s}"), fnv(&c)));

        form.motion(20, 15, None);
        form.tip_tick();
        report_tip(&mut c, &text, &form);
        assert!(draw_tip(&mut c, &text, &theme).is_some());
        assert_ne!(c.pixels, want.pixels, "@{s}: the tip shows");
        got.push((format!("tip @{s}"), fnv(&c)));
    }
    crate::pins::check("form/label_ellipsis", &got);
}

#[test]
fn a_tip_wider_than_the_window_wraps_inside_it() {
    let text = tr();
    let theme = Theme::default();
    let mut form = long_label_form();
    let mut c = Canvas::new(150, 120);
    draw(
        &mut c,
        &text,
        &classic_paint(&theme.colors, 1),
        &form,
        false,
        PX,
    );
    form.motion(125, 35, None);
    form.tip_tick();
    let mut blank = Canvas::new(150, 120);
    blank.pixels.copy_from_slice(&c.pixels);
    report_tip(&mut c, &text, &form);
    draw_tip(&mut c, &text, &theme);
    let inked = |y: i32| (0..150).any(|x| c.get(x, y) != blank.get(x, y));
    let rows: Vec<i32> = (0..120).filter(|&y| inked(y)).collect();
    assert!(!rows.is_empty());
    assert!(
        rows.last().unwrap() - rows[0] > 2 * PX as i32,
        "the text runs onto more lines"
    );
    assert!(
        (0..120).all(|y| c.get(149, y) == blank.get(149, y)),
        "clear of the right edge"
    );
}

/// Draws `form` aside and hands the tip it reports to `c`, leaving `c`'s pixels as they are.
fn report_tip(c: &mut Canvas, text: &TextRenderer, form: &Form) {
    let mut aside = Canvas::with_scale(c.width, c.height, c.scale());
    let theme = Theme::default();
    draw(
        &mut aside,
        text,
        &classic_paint(&theme.colors, 1),
        form,
        false,
        PX,
    );
    if let Some(tip) = aside.take_tip() {
        c.report_tip(tip);
    }
}

#[test]
fn a_form_reports_its_label_tip_only_once_a_blink_shows_it() {
    let text = tr();
    let theme = Theme::default();
    let mut form = long_label_form();
    let drawn = |form: &Form| {
        let mut c = Canvas::new(150, 120);
        draw(&mut c, &text, &theme.paint(), form, false, PX);
        c
    };
    assert_eq!(drawn(&form).take_tip(), None, "nothing at rest");
    form.motion(125, 35, None);
    let mut c = drawn(&form);
    assert_eq!(c.take_tip(), None, "nothing before a blink");
    assert_eq!(draw_tip(&mut c, &text, &theme), None);
    form.tip_tick();
    let mut c = drawn(&form);
    let before = c.pixels.clone();
    let tip = c.take_tip().expect("the tip after a blink");
    assert_eq!(tip.at, (125, 35), "at the pointer");
    assert_eq!(tip.text, LONG, "the whole text");
    c.report_tip(tip);
    let r = draw_tip(&mut c, &text, &theme).expect("the host draws it");
    assert_ne!(c.pixels, before);
    assert!(r.width > 0 && r.height > 0);
    assert_eq!(c.take_tip(), None, "taken once");
}

use crate::pins::fnv;

#[test]
fn a_glass_tip_returns_the_rect_its_shadow_reaches() {
    let text = tr();
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
    let mut c = Canvas::new(300, 120);
    c.report_tip(crate::raster::ReportedTip {
        text: "Model".into(),
        at: (40, 40),
    });
    let r = draw_tip(&mut c, &text, &theme).expect("the host draws it");
    let w = c.width as usize;
    let (mut right, mut bottom) = (0, 0);
    for (i, px) in c.pixels.iter().enumerate() {
        if *px != 0 {
            right = right.max(i % w + 1);
            bottom = bottom.max(i / w + 1);
        }
    }
    assert_eq!(
        (r.right(), r.bottom()),
        (right as i32, bottom as i32),
        "the rect ends where the shadow ends"
    );
}

/// A list box with a short row over one too long for it, rows 17 px from y 12.
fn list_form() -> Form {
    let rows = vec!["Firefox".to_string(), format!("Firefox: {LONG}")];
    Form::new(vec![Item::new(
        "apps",
        Rect::new(10, 10, 140, 60),
        Control::ListBox {
            list: ListBox::new(rows, Some(0)),
            icons: Vec::new(),
        },
    )])
}

#[test]
fn a_list_rows_own_tip_shows_whether_or_not_the_row_is_cut() {
    let text = tr();
    let theme = Theme::default();
    let mut form = list_form();
    if let Some(Control::ListBox { list, .. }) = form.item_mut("apps").map(|i| &mut i.control) {
        list.tips = vec!["/usr/bin/firefox".into(), "/opt/firefox/firefox".into()];
    }
    let tip = |form: &Form| {
        let mut c = Canvas::new(200, 100);
        draw(&mut c, &text, &theme.paint(), form, false, PX);
        c.take_tip().map(|t| t.text)
    };
    tip(&form);
    form.motion(40, 18, None);
    assert_eq!(tip(&form), None, "nothing before a blink");
    form.tip_tick();
    assert_eq!(
        tip(&form).as_deref(),
        Some("/usr/bin/firefox"),
        "a row drawn whole"
    );
    form.motion(40, 36, None);
    form.tip_tick();
    assert_eq!(
        tip(&form).as_deref(),
        Some("/opt/firefox/firefox"),
        "a cut row"
    );
}

#[test]
fn a_list_scrolled_under_the_pointer_tips_the_row_there_now() {
    let text = tr();
    let theme = Theme::default();
    let rows: Vec<String> = (0..12).map(|n| format!("{n}")).collect();
    let mut form = list_form();
    if let Some(Control::ListBox { list, .. }) = form.item_mut("apps").map(|i| &mut i.control) {
        list.tips = rows.iter().map(|n| format!("row {n}")).collect();
        list.items = rows;
    }
    draw(
        &mut Canvas::new(200, 100),
        &text,
        &theme.paint(),
        &form,
        false,
        PX,
    );
    form.motion(40, 36, None);
    form.tip_tick();
    assert_eq!(form.label_tip().as_deref(), Some("row 1"));
    let hit = form.hit(40, 36, &text, PX);
    assert_eq!(form.wheel(hit, 3), Event::Redraw);
    assert_eq!(form.label_tip(), None, "a new rest waits for a blink");
    form.tip_tick();
    assert_eq!(form.label_tip().as_deref(), Some("row 4"));
    form.set_focus(Some(0));
    form.key(Key::End);
    form.tip_tick();
    assert_eq!(form.label_tip().as_deref(), Some("row 10"));
}

#[test]
fn a_list_row_cut_short_tips_its_whole_text_after_a_blink() {
    let text = tr();
    let theme = Theme::default();
    let mut form = list_form();
    let tip = |form: &Form| {
        let mut c = Canvas::new(200, 100);
        draw(&mut c, &text, &theme.paint(), form, false, PX);
        c.take_tip().map(|t| t.text)
    };
    tip(&form);
    form.motion(40, 18, None);
    form.tip_tick();
    assert_eq!(tip(&form), None, "a row drawn whole has no tip");
    form.motion(40, 36, None);
    assert_eq!(tip(&form), None, "nothing before a blink");
    form.tip_tick();
    assert_eq!(tip(&form), Some(format!("Firefox: {LONG}")));
}

#[test]
fn a_greyed_list_shows_no_tip_for_its_cut_row() {
    let text = tr();
    let theme = Theme::default();
    let mut form = list_form();
    if let Some(Control::ListBox { list, .. }) = form.item_mut("apps").map(|i| &mut i.control) {
        list.enabled = false;
    }
    let mut c = Canvas::new(200, 100);
    draw(&mut c, &text, &theme.paint(), &form, false, PX);
    form.motion(40, 36, None);
    form.tip_tick();
    let mut c = Canvas::new(200, 100);
    draw(&mut c, &text, &theme.paint(), &form, false, PX);
    assert_eq!(c.take_tip().map(|t| t.text), None);
}

/// The list's cut row with its tip up, in each look at scale 1 and 2.
#[test]
fn a_list_rows_tip_is_pinned_in_each_look_at_scale_1_and_2() {
    use crate::interface::Interface;
    crate::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for s in [1, 2] {
            let theme = crate::interfaces::theme_for(i).scaled(s);
            let text = TextRenderer::load(&theme.fonts);
            let mut form = list_form();
            let mut c = Canvas::new(260 * s as u32, 110 * s as u32);
            let px = theme.fonts.size_px;
            let paint = theme.paint();
            c.fill_rect(c.bounds(), theme.colors.button_face);
            draw(&mut c, &text, &paint, &form, false, px);
            form.motion(40, 36, None);
            form.tip_tick();
            c.fill_rect(c.bounds(), theme.colors.button_face);
            draw(&mut c, &text, &paint, &form, false, px);
            draw_tip(&mut c, &text, &theme).unwrap_or_else(|| panic!("{i:?}@{s}: no tip"));
            got.push((format!("{i:?}@{s}"), fnv(&c)));
        }
    }
    crate::pins::check("form/list_row_tip", &got);
}

#[test]
fn a_tip_that_is_up_stays_on_its_label_when_the_label_moves_in_tab_order() {
    let mut form = long_label_form();
    let theme = Theme::default();
    let paint = classic_paint(&theme.colors, 1);
    draw(&mut Canvas::new(200, 60), &tr(), &paint, &form, false, PX);
    form.motion(20, 35, None);
    form.tip_tick();
    assert_eq!(form.label_tip().as_deref(), Some(LONG));
    form.move_item("long", 0);
    assert_eq!(
        form.label_tip().as_deref(),
        Some(LONG),
        "still the long label's"
    );
}

#[test]
fn an_empty_label_over_a_cut_one_leaves_it_its_tip() {
    let text = tr();
    let mut form = Form::new(vec![
        Item::label_at("empty", 10, 20, 120, ""),
        Item::label_at("long", 10, 26, 120, LONG),
    ]);
    let theme = Theme::default();
    let mut c = Canvas::new(200, 60);
    draw(&mut c, &text, &theme.paint(), &form, false, PX);
    let empty = form.rect("empty").unwrap();
    assert!(empty.contains(20, 28), "both labels lie under the pointer");
    form.motion(20, 28, None);
    form.tip_tick();
    assert_eq!(form.label_tip().as_deref(), Some(LONG));
}

#[test]
fn a_drop_down_whose_pick_is_cut_tips_its_whole_text_until_its_list_opens_and_a_blink_after_it_closes()
 {
    let text = tr();
    let theme = Theme::default();
    let mut form = Form::new(vec![
        Item::combo("short", 10, 10, 120, &["Generic PC", LONG], 4),
        Item::combo("long", 10, 40, 120, &["Generic PC", LONG], 4),
    ]);
    if let Some(Control::Combo(c)) = form.item_mut("long").map(|i| &mut i.control) {
        c.selected = 1;
    }
    let tip = |form: &Form| {
        let mut c = Canvas::new(200, 100);
        draw(&mut c, &text, &theme.paint(), form, false, PX);
        c.take_tip().map(|t| t.text)
    };
    tip(&form);
    form.motion(40, 15, None);
    form.tip_tick();
    assert_eq!(tip(&form), None, "a pick drawn whole has no tip");
    form.motion(40, 45, None);
    assert_eq!(tip(&form), None, "nothing before a blink");
    form.tip_tick();
    assert_eq!(tip(&form).as_deref(), Some(LONG));
    if let Some(Control::Combo(c)) = form.item_mut("long").map(|i| &mut i.control) {
        c.open = Some(1);
    }
    assert_eq!(tip(&form), None, "the open list hides the tip");
    for _ in 0..3 {
        form.tip_tick();
    }
    if let Some(Control::Combo(c)) = form.item_mut("long").map(|i| &mut i.control) {
        c.open = None;
    }
    assert_eq!(tip(&form), None, "a closed list waits a blink again");
    form.tip_tick();
    assert_eq!(tip(&form).as_deref(), Some(LONG));
}

#[test]
fn a_drop_down_list_opened_and_closed_between_two_blinks_still_waits_a_blink_to_tip() {
    let text = tr();
    let theme = Theme::default();
    let mut form = Form::new(vec![Item::combo(
        "long",
        10,
        40,
        120,
        &["Generic PC", LONG],
        4,
    )]);
    if let Some(Control::Combo(c)) = form.item_mut("long").map(|i| &mut i.control) {
        c.selected = 1;
    }
    form.focus_id("long");
    let tip = |form: &Form| {
        let mut c = Canvas::new(200, 100);
        draw(&mut c, &text, &theme.paint(), form, false, PX);
        c.take_tip().map(|t| t.text)
    };
    tip(&form);
    form.motion(40, 45, None);
    form.tip_tick();
    assert_eq!(tip(&form).as_deref(), Some(LONG));
    form.key(Key::Drop);
    assert!(form.popup_open());
    form.key(Key::Escape);
    assert!(!form.popup_open());
    assert_eq!(
        tip(&form),
        None,
        "the list closed without a blink waits one again"
    );
    form.tip_tick();
    assert_eq!(tip(&form).as_deref(), Some(LONG));
}

#[test]
fn an_offered_tip_shows_from_the_next_blink_and_another_offer_starts_again() {
    let at = |x| crate::raster::ReportedTip {
        text: LONG.into(),
        at: (x, 5),
    };
    let mut o = OfferedTip::follow(None, Some(at(10))).unwrap();
    assert_eq!(o.shown(), None, "no tip before a blink");
    let ups: Vec<bool> = (0..=TIP_TICKS).map(|_| o.tick()).collect();
    let mut want = vec![false; TIP_TICKS as usize + 1];
    (want[0], want[TIP_TICKS as usize]) = (true, true);
    assert_eq!(ups, want, "up on the first blink, down after TIP_TICKS");
    assert!(!o.waiting());
    let mut o = OfferedTip::follow(None, Some(at(10))).unwrap();
    o.tick();
    let same = OfferedTip::follow(Some(o.clone()), Some(at(10))).unwrap();
    assert_eq!(
        same.shown(),
        Some(&at(10)),
        "the same offer keeps its count"
    );
    let other = OfferedTip::follow(Some(o), Some(at(40))).unwrap();
    assert_eq!(other.shown(), None, "another offer waits a blink again");
    assert_eq!(OfferedTip::follow(Some(other), None), None);
}
