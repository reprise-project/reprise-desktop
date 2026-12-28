use super::*;

#[test]
fn a_memo_edits_lines_and_keeps_its_scrollbar() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let mut f = Form::new(vec![
        Item::memo("m", Rect::new(0, 0, 263, 80), "", true),
        Item::button("ok", Rect::new(0, 90, 75, 23), "OK", true, true),
    ]);
    let memo = |f: &Form| match &f.items[0].control {
        Control::Memo(m) => m.edit.text(),
        _ => unreachable!(),
    };
    assert_eq!(f.key(Key::Edit(EditKey::Insert('a'.into()))), Event::Changed("m"));
    f.key(Key::Edit(EditKey::Insert(" ".into())));
    f.key(Key::Edit(EditKey::Paste));
    assert_eq!(f.paste("b\ncd"), Event::Changed("m"));
    assert_eq!(memo(&f), "a b\ncd");
    f.key(Key::Up);
    f.key(Key::Edit(EditKey::Insert('X'.into())));
    assert_eq!(memo(&f), "a Xb\ncd", "the caret kept its column");
    assert_eq!(f.key(Key::Enter), Event::Default);
    assert_eq!(f.key(Key::NewLine), Event::Changed("m"));
    assert_eq!(memo(&f), "a X\nb\ncd", "Ctrl+Enter breaks the line");
    let edge = |end| Key::DocEdge { end, select: false };
    assert_eq!(f.key(edge(false)), Event::Redraw);
    f.key(Key::Edit(EditKey::Insert('<'.into())));
    f.key(edge(true));
    f.key(Key::Edit(EditKey::Insert('>'.into())));
    assert_eq!(memo(&f), "<a X\nb\ncd>", "Ctrl+Home and Ctrl+End");
    let select_left = Key::Edit(EditKey::Left { select: true, word: false });
    assert_eq!(f.key(select_left), Event::Redraw, "a selection is no change");
    assert_eq!(f.key(Key::Tab { back: false }), Event::Redraw);
    assert_eq!(f.focus(), Some(1));
    assert_eq!(f.key(Key::NewLine), Event::Pressed("ok"), "off the memo it is Enter");

    let c = shot(&f, &classic_paint(cs, 1), (263, 80), false);
    assert_eq!(c.get(0, 0), cs.button_shadow.argb(), "the sunken frame");
    assert_eq!(c.get(10, 40), cs.window.argb(), "the white box");
    assert_ne!(c.get(260 - 8, 40), cs.window.argb(), "the scrollbar");
    assert_eq!(c.get(263 - 2 - 16 - 1, 40), cs.window.argb());

    let mut greyed = Form::new(vec![Item::memo("m", Rect::new(0, 0, 263, 80), "", false)]);
    assert_eq!(greyed.focus(), None);
    assert_eq!(greyed.key(Key::Edit(EditKey::Insert('a'.into()))), Event::None);
}

#[test]
fn an_enter_breaks_memo_takes_enter_as_a_line_break_and_ctrl_enter_as_the_default() {
    let mut f = Form::new(vec![
        Item::memo("m", Rect::new(0, 0, 263, 80), "a", true).enter_breaks(),
        Item::button("ok", Rect::new(0, 90, 75, 23), "OK", true, true),
    ]);
    f.key(Key::DocEdge { end: true, select: false });
    assert_eq!(f.key(Key::Enter), Event::Changed("m"));
    f.key(Key::Edit(EditKey::Insert('b'.into())));
    match &f.items[0].control {
        Control::Memo(m) => assert_eq!(m.edit.text(), "a\nb"),
        _ => unreachable!(),
    }
    assert_eq!(f.key(Key::NewLine), Event::Default);
    assert!(!f.enter_presses_default(), "OK draws no default ring");
    let theme = Theme::default();
    let paint = classic_paint(&theme.colors, 1);
    let ring = |f: &Form| shot(f, &paint, (263, 120), false).get(0, 90);
    let on_memo = ring(&f);
    let mut plain = Form::new(vec![
        Item::memo("m", Rect::new(0, 0, 263, 80), "a", true),
        Item::button("ok", Rect::new(0, 90, 75, 23), "OK", true, true),
    ]);
    plain.focus_id("m");
    assert!(plain.enter_presses_default());
    assert_ne!(on_memo, ring(&plain), "the ring's dark corner");
}

#[test]
fn a_read_only_memo_moves_and_selects_but_keeps_its_text() {
    let mut f =
        Form::new(vec![Item::memo("m", Rect::new(0, 0, 263, 80), "one\ntwo", true).read_only()]);
    let memo = |f: &Form| match &f.items[0].control {
        Control::Memo(m) => (m.edit.text(), m.edit.caret()),
        _ => unreachable!(),
    };
    for key in [
        Key::Edit(EditKey::Insert("a".into())),
        Key::Edit(EditKey::Insert(" ".into())),
        Key::NewLine,
        Key::Edit(EditKey::Backspace { word: false }),
        Key::Edit(EditKey::Cut),
    ] {
        assert_ne!(f.key(key), Event::Changed("m"));
    }
    assert_ne!(f.paste("x"), Event::Changed("m"));
    f.key(Key::Down);
    f.key(Key::Edit(EditKey::SelectAll));
    let (text, caret) = memo(&f);
    assert_eq!(text, "one\ntwo");
    assert_eq!(caret.line, 1);
    assert!(f.focused_edit().is_some_and(|e| e.copy_text().as_deref() == Some("one\ntwo")));
}

#[test]
fn a_memo_at_scale_two_lines_its_selection_and_clicks_up_with_its_text() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let t = tr();
    let mut f = Form::new(vec![Item::memo("m", Rect::new(0, 0, 120, 40), "abc", true)]);
    f.key(Key::Edit(EditKey::SelectAll));
    let shot = |f: &Form| shot(f, &classic_paint(cs, 2), (120, 40), false);
    let c = shot(&f);
    let x0 = 4 + 2;
    let row = 4 + 2 + 6;
    let lit: Vec<i32> = (0..240).filter(|&x| c.get(x, row) == cs.hilight.argb()).collect();
    let w = t.measure("abc", false, 2 * PX);
    assert_eq!(lit.first(), Some(&(x0 - 2)), "from the inset left of the text");
    assert_eq!(lit.last(), Some(&(x0 + w + 1)), "the run is {w} px wide");

    // The view scrolls the long line left to its caret, so a click at the box's left lands far from
    // its start.
    let long = "m".repeat(80);
    let Control::Memo(m) = &mut f.items[0].control else { unreachable!() };
    m.edit = multiedit::MultiEdit::new(&long);
    m.edit.place(multiedit::Pos { line: 0, col: long.len() }, false);
    shot(&f);
    let left = match &f.items[0].control {
        Control::Memo(m) => m.view.get().left,
        _ => unreachable!(),
    };
    let cell = t.measure("m", false, PX);
    let hit = f.hit(3 + cell / 2, 10, &t, PX).expect("the memo");
    let Part::Memo(at) = hit.part else { panic!("a text position, not {:?}", hit.part) };
    let want = (left / 2 / cell) as usize;
    assert!(
        at.col.abs_diff(want) <= 1,
        "the click lands at column {} for a view {left} device px in, near {want}",
        at.col
    );

    let mut c = Canvas::new(240, 80);
    c.set_preedit(crate::textedit::Preedit::new("mm".into(), 2, 2));
    draw(&mut c, &t, &classic_paint(cs, 2), &f, false, 2 * PX);
    let hit = f.hit(3 + cell / 2, 10, &t, PX).expect("the memo");
    assert!(
        matches!(hit.part, Part::Memo(p) if p.col.abs_diff(at.col + 2) <= 1),
        "two composed cells scroll the text on from {at:?}: {:?}",
        hit.part
    );
}

#[test]
fn a_memo_takes_the_mouse_as_a_line_of_text_does() {
    let t = tr();
    let mut text: Vec<String> = (0..12).map(|k| format!("line {k}")).collect();
    text[1] = "a long line ".repeat(20);
    let r = Rect::new(0, 0, 200, 80);
    let mut memo = Memo::new(&text.join("\n"), true);
    memo.edit.set_read_only(true);
    let mut f = Form::new(vec![Item::new("m", r, Control::Memo(Box::new(memo)))]);
    let state = |f: &Form| {
        shot(f, &classic_paint(&Theme::default().colors, 1), (200, 80), false);
        match &f.items[0].control {
            Control::Memo(m) => (m.edit.selected_text(), m.view.get().top),
            _ => unreachable!(),
        }
    };
    let left = |f: &Form| match &f.items[0].control {
        Control::Memo(m) => m.view.get().left,
        _ => unreachable!(),
    };
    let now = std::time::Instant::now();
    let at = |time| crate::pointer::Click { x: 20, y: 8, time, double_ms: 500 };
    let from = f.hit(3, 8, &t, PX);
    f.press(from, at(0), false);
    f.motion(500, 8, f.hit(500, 8, &t, PX));
    assert_eq!(state(&f), ("line 0".into(), 0), "past the right edge");
    f.motion(3, 8 + LINE_H, f.hit(3, 8 + LINE_H, &t, PX));
    assert_eq!(state(&f), ("line 0\n".into(), 0));
    assert!(!f.ticking());
    f.motion(3, 300, f.hit(3, 300, &t, PX));
    let (to_bottom, top) = state(&f);
    assert!(top == 0 && f.ticking(), "at rest past the bottom");
    for lines in 1..=2 {
        assert_eq!(f.tick(now, &t, PX), Event::Redraw);
        let (selected, top) = state(&f);
        assert_eq!((selected.lines().count(), top), (to_bottom.lines().count() + lines, lines));
    }
    f.motion(3, -300, f.hit(3, -300, &t, PX));
    for _ in 0..2 {
        assert_eq!(f.tick(now, &t, PX), Event::Redraw);
    }
    assert_eq!(state(&f), (String::new(), 0));
    f.motion(500, 8 + LINE_H, f.hit(500, 8 + LINE_H, &t, PX));
    let (short, _) = state(&f);
    let was = left(&f);
    assert_eq!(f.tick(now, &t, PX), Event::Redraw);
    assert!(state(&f).0.len() > short.len() && left(&f) > was, "past the right edge");
    f.release();
    assert!(!f.ticking());
    f.wheel(from, -9);
    f.click(from);
    state(&f);
    f.release();
    assert_eq!(f.motion(3, 40, f.hit(3, 40, &t, PX)), Event::None, "let go");

    let word = f.hit(20, 8, &t, PX);
    f.press(word, at(2000), false);
    f.release();
    f.press(word, at(2100), false);
    f.release();
    assert_eq!(state(&f).0, "line ");
    f.right_press(word);
    assert_eq!(state(&f).0, "line ", "the menu acts on the selection under it");
    f.right_press(f.hit(3, 40, &t, PX));
    assert_eq!(state(&f).0, "");
    assert!(!f.middle_press(word), "read-only");
}

#[test]
fn a_press_on_a_memos_scrollbar_scrolls_without_moving_the_caret() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let t = tr();
    let text: Vec<String> = (0..12).map(|k| format!("line {k}")).collect();
    let r = Rect::new(0, 0, 200, 80);
    let mut f = Form::new(vec![Item::memo("m", r, &text.join("\n"), true)]);
    let shot = |f: &Form| shot(f, &classic_paint(cs, 1), (200, 80), false);
    shot(&f);
    let memo = |f: &Form| match &f.items[0].control {
        Control::Memo(m) => (m.edit.caret(), m.view.get().top),
        _ => unreachable!(),
    };
    let start = multiedit::Pos::default();
    let lay = multiedit::layout(
        &t,
        &Memo::new("", true).metrics(PX, &ControlMetrics::CLASSIC, TextUnits::ONE),
        &{
            let Control::Memo(m) = &f.items[0].control else { unreachable!() };
            m.edit.clone()
        },
        r,
        1,
    );
    let vs = lay.vscroll.expect("the memo keeps its vertical bar");
    for (y, top) in [(vs.bottom() - 4, 1), (vs.bottom() - 20, 1 + lay.rows)] {
        let hit = f.hit(vs.x + 4, y, &t, PX);
        assert_eq!(f.click(hit), Event::Redraw);
        f.release();
        shot(&f);
        assert_eq!(memo(&f), (start, top), "a press at y {y}");
    }
}

#[test]
fn a_memos_thumb_drags_its_view() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let t = tr();
    let lines: Vec<String> = (0..12).map(|k| format!("line {k}")).collect();
    let r = Rect::new(0, 0, 200, 80);
    let mut f = Form::new(vec![Item::memo("m", r, &lines.join("\n"), true)]);
    let shot = |f: &Form, s| shot(f, &classic_paint(cs, s), (200, 80), false);
    let memo = |f: &Form| match &f.items[0].control {
        Control::Memo(m) => (m.edit.caret(), m.view.get()),
        _ => unreachable!(),
    };
    let parts = |f: &Form, bar| {
        let Control::Memo(m) = &f.items[0].control else { unreachable!() };
        let mm = m.metrics(PX, &ControlMetrics::CLASSIC, TextUnits::ONE);
        let lay = multiedit::layout(&t, &mm, &m.edit, r, 1);
        let v = f.memo_view_1x(m);
        (lay.rows, multiedit::bar_parts(&t, &mm, &m.edit, &lay, v, bar).unwrap())
    };
    shot(&f, 1);
    let (rows, p) = parts(&f, crate::pointer::Axis::Vertical);
    let thumb = p.thumb.expect("12 lines overflow the box");
    let (gx, gy) = (thumb.x + 4, thumb.y + 3);
    assert_eq!(f.click(f.hit(gx, gy, &t, PX)), Event::None, "the press moves nothing");
    assert!(matches!(f.drag, Some(Drag::Memo { .. })), "the press grabs the thumb");
    let dy = p.track.height - thumb.height;
    assert_eq!(f.motion(gx, gy + dy, None), Event::Redraw);
    assert_eq!(memo(&f).1.top, 12 - rows, "the track's end shows the last page");
    assert_eq!(f.motion(gx - 300, gy, None), Event::Redraw);
    assert_eq!(memo(&f).1.top, 0, "off the bar its y still steers");
    f.release();
    assert_eq!(f.motion(gx, gy + dy, None), Event::None, "let go, it stays");
    assert_eq!(memo(&f), (multiedit::Pos::default(), multiedit::View::default()));

    let Control::Memo(m) = &mut f.items[0].control else { unreachable!() };
    m.edit = multiedit::MultiEdit::new(&"m".repeat(80));
    shot(&f, 2);
    let (_, p) = parts(&f, crate::pointer::Axis::Horizontal);
    let thumb = p.thumb.expect("the line overflows the box");
    f.click(f.hit(thumb.x + 2, thumb.y + 4, &t, PX));
    assert_eq!(f.motion(p.track.right() + 50, thumb.y + 4, None), Event::Redraw);
    let Control::Memo(m) = &f.items[0].control else { unreachable!() };
    let mm = m.metrics(PX, &ControlMetrics::CLASSIC, TextUnits::ONE);
    let lay = multiedit::layout(&t, &mm, &m.edit, r, 1);
    let total = multiedit::widest_px(&t, &mm, &m.edit) + 2;
    assert_eq!(memo(&f).1.left, 2 * (total - lay.inner.width));
}

#[test]
fn a_focused_memo_is_the_focused_edit() {
    let mut f = Form::new(vec![
        Item::memo("m", Rect::new(0, 0, 263, 80), "one\ntwo", true),
        Item::edit("pw", Rect::new(0, 90, 100, 20), "secret", true),
    ]);
    f.key(Key::Edit(EditKey::SelectAll));
    let copied = f.focused_edit().and_then(|e| e.copy_text());
    assert_eq!(copied.as_deref(), Some("one\ntwo"));
    if let Some(edit) = f.edit_mut("pw") {
        *edit = TextEdit::secret();
        edit.paste("abc", &[]);
        edit.key(EditKey::SelectAll);
    }
    f.focus_id("pw");
    assert!(f.focused_edit().is_some());
    assert_eq!(f.focused_edit().and_then(|e| e.copy_text()), None);
}

#[test]
fn a_readers_caret_lands_in_a_line_a_combo_and_a_memo_and_brings_the_keyboard() {
    let text = TextRenderer::load(&Theme::default().fonts);
    let mut combo = Item::combo("c", 0, 30, 120, &["one"], 3);
    if let Control::Combo(c) = &mut combo.control {
        c.edit = Some(TextEdit::new("n\u{e9} xy", false));
    }
    let mut f = Form::new(vec![
        Item::edit("e", Rect::new(0, 0, 120, 21), "n\u{e9} xy", true),
        combo,
        Item::memo("m", Rect::new(0, 60, 120, 80), "n\u{e9}\nxy", true),
        Item::edit("off", Rect::new(0, 150, 120, 21), "n\u{e9} xy", false),
        Item::secret("pw", Rect::new(0, 180, 120, 21)),
    ]);
    for (id, y) in [("m", 90), ("c", 40), ("e", 10)] {
        assert_eq!(f.select_at((20, y), (4, 5), &text, 11), Event::Redraw, "{id}");
        assert_eq!(f.focus().map(|i| f.items[i].id), Some(id));
        assert_eq!(f.focused_edit().and_then(|e| e.copy_text()).as_deref(), Some("x"), "{id}");
    }
    assert_eq!(f.select_at((20, 160), (4, 5), &text, 11), Event::None, "a greyed field");
    assert_eq!(f.focus().map(|i| f.items[i].id), Some("e"));
    f.edit_mut("pw").unwrap().key(EditKey::Insert("secret".into()));
    f.select_at((20, 190), (1, 2), &text, 11);
    assert_eq!(f.edit("pw").unwrap().selection(), 6..6, "a password takes no reader's caret");
}

#[test]
fn the_wheel_scrolls_a_memos_view_and_not_its_caret() {
    let theme = Theme::default();
    let text: Vec<String> = (0..12).map(|k| format!("line {k}")).collect();
    let r = Rect::new(0, 0, 200, 80);
    let mut f = Form::new(vec![Item::memo("m", r, &text.join("\n"), true)]);
    let shot = |f: &Form| shot(f, &classic_paint(&theme.colors, 1), (200, 80), false);
    let memo = |f: &Form| match &f.items[0].control {
        Control::Memo(m) => (m.edit.caret(), m.view.get().top, m.rows()),
        _ => unreachable!(),
    };
    shot(&f);
    let rows = memo(&f).2;
    assert!(rows > 1 && rows < 12, "the box shows part of the text: {rows}");
    let on = at(&f, 20, 20);
    assert!(matches!(on.map(|h| h.part), Some(Part::Memo(_))));
    let start = multiedit::Pos::default();
    assert_eq!(f.wheel(on, WHEEL_ROWS), Event::Redraw);
    assert_eq!(memo(&f), (start, 3, rows), "three lines a notch");
    shot(&f);
    assert_eq!(memo(&f).1, 3, "the draw leaves the view where the wheel put it");
    f.wheel(on, 20 * WHEEL_ROWS);
    assert_eq!(memo(&f).1, 12 - rows, "the last line stops at the bottom");
    assert_eq!(f.wheel(on, WHEEL_ROWS), Event::None, "at the bottom");
    f.wheel(on, -20 * WHEEL_ROWS);
    assert_eq!(memo(&f).1, 0);
    f.set_enabled("m", false);
    assert_eq!(f.wheel(on, WHEEL_ROWS), Event::None, "a greyed memo");
    assert_eq!(memo(&f).1, 0);
}

#[test]
fn page_keys_move_a_memos_caret_a_page() {
    let theme = Theme::default();
    let text: Vec<String> = (0..20).map(|k| format!("line {k}")).collect();
    let mut f = Form::new(vec![Item::memo("m", Rect::new(0, 0, 200, 80), "", true)]);
    let shot = |f: &Form| shot(f, &classic_paint(&theme.colors, 1), (200, 80), false);
    let memo = |f: &Form| match &f.items[0].control {
        Control::Memo(m) => (m.edit.caret(), m.view.get().top, m.rows()),
        _ => unreachable!(),
    };
    f.key(Key::Edit(EditKey::Paste));
    assert_eq!(f.paste(&text.join("\n")), Event::Changed("m"));
    shot(&f);
    let rows = memo(&f).2;
    assert!(rows > 1 && rows < 20, "the box shows part of the text: {rows}");
    f.key(Key::DocEdge { end: false, select: false });
    shot(&f);
    assert_eq!(memo(&f).1, 0, "Ctrl+Home shows the first line");
    assert_eq!(f.key(Key::PageDown), Event::Redraw);
    let (caret, ..) = memo(&f);
    assert_eq!((caret.line, caret.col), (rows, 0), "a page down");
    shot(&f);
    assert_eq!(memo(&f).1, 1, "the view follows the caret to the last row");
    for _ in 0..20 / rows {
        f.key(Key::PageDown);
    }
    assert_eq!(memo(&f).0.line, 19, "held to the last line");
    assert_eq!(f.key(Key::PageDown), Event::None, "at the last line");
    f.key(Key::DocEdge { end: false, select: false });
    f.key(Key::PageDown);
    assert_eq!(f.key(Key::PageUp), Event::Redraw);
    assert_eq!(memo(&f).0.line, 0, "Page Up takes it back");
    shot(&f);
    assert_eq!(memo(&f).1, 0);
}

#[test]
fn a_memo_undoes_and_redoes_its_typing() {
    let mut f = Form::new(vec![Item::memo("m", Rect::new(0, 0, 263, 80), "", true)]);
    let memo = |f: &Form| match &f.items[0].control {
        Control::Memo(m) => m.edit.text(),
        _ => unreachable!(),
    };
    f.key(Key::Edit(EditKey::Insert('a'.into())));
    f.key(Key::Edit(EditKey::Insert('b'.into())));
    assert_eq!(f.key(Key::Edit(EditKey::Undo)), Event::Changed("m"));
    assert_eq!(memo(&f), "");
    assert_eq!(f.key(Key::Edit(EditKey::Redo)), Event::Changed("m"));
    assert_eq!(memo(&f), "ab");
}

#[test]
fn a_block_memo_reserves_no_scrollbar_and_new_text_keeps_it_read_only() {
    let t = TextRenderer::load(&FontConfig::default());
    let mut memo = Memo::block("one\ntwo");
    let m = memo.metrics(PX, &ControlMetrics::CLASSIC, TextUnits::ONE);
    let lay = multiedit::layout(&t, &m, &memo.edit, Rect::new(0, 0, 200, 47), 1);
    assert_eq!((lay.vscroll, lay.hscroll), (None, None));
    assert_eq!(lay.inner.width, 196, "the text takes the whole box");
    memo.edit.select_all();
    memo.show_text("three");
    assert_eq!(memo.edit.text(), "three");
    assert!(!memo.edit.has_selection());
    assert!(memo.edit.is_read_only());
    assert!(!memo.edit.paste("x"));
}

#[test]
fn a_read_only_memo_reads_as_read_only_and_copies_soft_rows_as_one_line() {
    let t = tr();
    let mut block = Memo::block("");
    block.edit.set_soft_breaks(true);
    block.show_text("3F:9A:\n0C:51");
    let mut f = Form::new(vec![Item::new(
        "print",
        Rect::new(0, 0, 200, 47),
        Control::Memo(Box::new(block)),
    )]);
    f.focus_id("print");
    f.key(Key::Edit(EditKey::SelectAll));
    assert_eq!(f.focused_edit().and_then(|e| e.copy_text()).as_deref(), Some("3F:9A:0C:51"));
    let mut tree = crate::access::Tree::window("Print", (220, 70));
    f.access(&mut tree, crate::access::ROOT, &t, 11);
    let node = tree
        .nodes()
        .find(|(_, n)| n.role() == Role::MultilineTextInput)
        .map(|(_, n)| n.clone())
        .expect("the memo has a node");
    assert!(node.is_read_only());
    assert_eq!(node.value(), Some("3F:9A:\n0C:51"));
}
