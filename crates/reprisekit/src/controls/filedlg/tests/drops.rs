use super::*;

fn name_field(d: &FileDlg, t: &TextRenderer, px: u32) -> Rect {
    d.layout(t, px, R, &d.drawn.0.get()).filename
}

#[test]
fn text_dropped_on_file_name_lands_at_the_drop_caret_and_takes_the_focus() {
    let (t, px) = (text(), Theme::default().fonts.size_px);
    let mut d = sample();
    d.set_file_name("ab.txt");
    d.focus = Focus::Shell;
    let f = name_field(&d, &t, px);
    let x = f.x + widgets::FIELD_PAD + t.measure("ab", false, px);
    assert!(
        !d.drag_over(&t, px, R, f.x, f.y - 20),
        "the view takes no text"
    );
    assert!(d.drag_over(&t, px, R, x, f.y + 5));
    assert!(drop_line(&mut d, &t, px, "c"));
    assert_eq!(d.file_name(), "abc.txt");
    assert_eq!(d.filename.selected_text(), "c");
    assert_eq!(d.focus, Focus::FileName);
    assert_eq!(d.land_drop(&t, px, R), None, "the drop ended the drag");
    assert_eq!(d.typed, "abc.txt", "the dropped text counts as typed");
}

#[test]
fn dropped_files_replace_file_name_quoted_only_where_several_are_picked() {
    let (t, px) = (text(), Theme::default().fonts.size_px);
    let names = ["a.txt".to_string(), "/tmp/my b.txt".to_string()];
    let mut one = sample();
    one.set_file_name("old");
    let f = name_field(&one, &t, px);
    assert_eq!(one.land_drop(&t, px, R), None, "no drag rests on the field");
    assert!(one.drag_over(&t, px, R, f.x + 10, f.y + 5));
    assert!(matches!(
        one.land_drop(&t, px, R),
        Some(NameLanding::Name(_))
    ));
    assert!(one.set_dropped_names(&names));
    assert_eq!(one.file_name(), "a.txt");
    assert_eq!(one.filename.selected_text(), "a.txt");
    let mut many = multi(DlgMode::Open, true);
    assert!(many.drag_over(&t, px, R, f.x + 10, f.y + 5));
    assert!(matches!(
        many.land_drop(&t, px, R),
        Some(NameLanding::Name(_))
    ));
    assert!(many.set_dropped_names(&names));
    assert_eq!(many.file_name(), r#""a.txt" "/tmp/my b.txt""#);
    assert_eq!(
        split_names(many.file_name()),
        names,
        "Accept takes them back apart"
    );
}

#[test]
fn the_file_list_takes_a_drag_of_files_and_no_text() {
    let (t, px) = (text(), Theme::default().fonts.size_px);
    for mode in [DlgMode::Open, DlgMode::Save, DlgMode::Folder] {
        let mut d = multi(mode, false);
        d.set_file_name("old");
        let points = || {
            (0..R.height)
                .step_by(4)
                .flat_map(|y| (0..R.width).step_by(4).map(move |x| (x, y)))
        };
        let on = |d: &FileDlg, (x, y): (i32, i32)| d.hit(&t, px, R, x, y);
        let list = points().find(|&p| matches!(on(&d, p), Some(Hit::Shell(_))));
        let (x, y) = list.expect("the list shows");
        assert!(!d.drag_over(&t, px, R, x, y), "text");
        assert_eq!(d.land_drop(&t, px, R), None);
        assert!(d.drag_files_over(&t, px, R, x, y));
        assert_eq!(d.land_drop(&t, px, R), Some(NameLanding::List));
        assert_eq!(d.land_drop(&t, px, R), None, "the drop ended the drag");
        let button = points().find(|&p| on(&d, p) == Some(Hit::Accept));
        let (bx, by) = button.expect("the button shows");
        assert!(d.drag_files_over(&t, px, R, x, y));
        assert!(!d.drag_files_over(&t, px, R, bx, by), "off the list again");
        assert_eq!(d.land_drop(&t, px, R), None);
        assert_eq!(
            d.file_name(),
            "old",
            "nothing changes before the data comes"
        );
    }
}

#[test]
fn a_drag_resting_at_file_names_edge_scrolls_it_and_draws_a_drop_caret() {
    let (t, theme) = (text(), Theme::default());
    let px = theme.fonts.size_px;
    let mut d = sample();
    d.set_file_name(&"long name ".repeat(12));
    let shot = |d: &FileDlg| {
        let mut c = Canvas::new(R.width as u32, R.height as u32);
        d.draw(&mut c, &t, &classic_paint(&theme.colors, 1), R, px);
        c
    };
    shot(&d);
    let f = name_field(&d, &t, px);
    let (y, left) = (f.y + 5, f.x + 2);
    assert!(d.drag_over(&t, px, R, f.x + 40, y));
    assert_eq!(d.drag_scroll(&t, px, R), None, "the middle rests still");
    let end = d.name_drop.unwrap().1;
    assert!(end > 0, "the caret at the end scrolled the name");
    assert!(d.drag_over(&t, px, R, left, y));
    assert!(d.drag_tick(&t, px, R));
    assert_eq!(d.name_drop, Some((left, end - 1)));
    let dropping = shot(&d);
    assert!(d.drag_leave());
    assert!(!d.drag_tick(&t, px, R), "no drag, no step");
    assert_ne!(dropping.pixels, shot(&d).pixels);
}

#[test]
fn file_name_without_the_focus_shows_its_start_and_drops_count_from_it() {
    let (t, theme) = (text(), Theme::default());
    let px = theme.fonts.size_px;
    let mut d = sample();
    let long = "long name ".repeat(12);
    d.set_file_name(&long);
    let draw = |d: &FileDlg| {
        let mut c = Canvas::new(R.width as u32, R.height as u32);
        d.draw(&mut c, &t, &classic_paint(&theme.colors, 1), R, px);
    };
    draw(&d);
    assert!(
        d.name_first() > 0,
        "the focused field keeps the caret at the end in view"
    );
    d.focus = Focus::Shell;
    draw(&d);
    assert_eq!(
        d.name_first(),
        0,
        "without the focus the field shows its start"
    );
    let f = name_field(&d, &t, px);
    let x = f.x + widgets::FIELD_PAD + t.measure("lo", false, px);
    assert!(d.drag_over(&t, px, R, x, f.y + 5));
    assert!(drop_line(&mut d, &t, px, "X"));
    assert_eq!(
        d.file_name(),
        format!("loX{}", &long[2..]),
        "the drop lands where it was drawn"
    );
}

#[test]
fn a_name_that_changes_under_a_resting_drag_still_draws_scrolls_and_lands() {
    let (t, theme) = (text(), Theme::default());
    let px = theme.fonts.size_px;
    let names = |n: std::ops::Range<char>| -> Vec<_> {
        (n.map(|c| file(&c.to_string().repeat(20)))).collect()
    };
    let mut d = multi(DlgMode::Open, true);
    let mut all = names('\u{e0}'..'\u{e6}');
    all.insert(0, file("a.txt"));
    d.set_listing(folder(2, None, all));
    d.shell.selection.set = (0..7).collect();
    d.sync_name_field();
    let f = name_field(&d, &t, px);
    let right = f.right() - 4;
    assert!(d.drag_over(&t, px, R, right, f.y + 5));
    assert!(d.drag_tick(&t, px, R));
    d.set_listing(folder(2, None, names('\u{e0}'..'\u{e6}')));
    let len = d.file_name().len();
    assert!(d.name_drop.is_some() && d.file_name().starts_with("\"\u{e0}"));
    for first in 0..len + 20 {
        d.name_drop = Some((right, first));
        let mut c = Canvas::new(R.width as u32, R.height as u32);
        d.draw(&mut c, &t, &classic_paint(&theme.colors, 1), R, px);
        d.drag_scroll(&t, px, R);
        let landed = d.land_drop(&t, px, R);
        assert!(matches!(landed, Some(NameLanding::Name(at)) if at <= len));
    }
}
