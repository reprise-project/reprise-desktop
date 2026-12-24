use super::*;
use crate::document::{recovered_in, write_recovery};
use crate::menu::{row, title};
use crate::window::EDIT_PX;
use reprisekit::controls::aboutbox;
use reprisekit::controls::filedlg::Event as FileEvent;
use reprisekit::controls::pagesetup::{self, PageSetup};
use reprisekit::icontheme::IconCache;
use reprisekit::theme::FontConfig;

#[test]
fn go_to_fits_its_text_under_every_interface() {
    let over = reprisekit::interfaces::form_overflows(|_, _, _| {
        vec![("Go To Line".into(), goto_form("12345"))]
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}
use repriseapp::filedlg::places;

#[test]
fn go_to_puts_ok_and_cancel_at_the_bottom_right() {
    let f = goto_form("1");
    let at = |id| f.item(id).expect("a Go To button").rect;
    let (ok, cancel) = (at("ok"), at("cancel"));
    assert_eq!(
        cancel.x + cancel.width,
        GOTO_CLIENT.0 - 8,
        "Cancel ends 8 from the right"
    );
    assert_eq!(
        ok.x + ok.width + widgets::BUTTON_GAP,
        cancel.x,
        "OK sits left of Cancel"
    );
    assert_eq!(ok.y, cancel.y);
}

#[test]
fn a_fallback_edit_font_is_antialiased() {
    let font = edit_font(&Settings::default());
    let mono = font.get();
    if mono.has_face("Lucida Console") {
        return;
    }
    let mut c = Canvas::new(120, 20);
    c.fill_rect(
        Rect::new(0, 0, 120, 20),
        reprisekit::theme::Color::rgb(255, 255, 255),
    );
    let r = Rect::new(0, 0, 120, 20);
    mono.draw(
        &mut c,
        r,
        "Things to do",
        false,
        reprisekit::theme::Color::rgb(0, 0, 0),
        reprisekit::text::Align::Left,
        EDIT_PX,
    );
    let grey = (0..20)
        .flat_map(|y| (0..120).map(move |x| (x, y)))
        .map(|(x, y)| c.get(x, y) & 0xff)
        .filter(|&v| v != 0 && v != 0xff)
        .count();
    assert!(
        grey > 0,
        "a fallback mono font draws grey edge pixels, not monochrome"
    );
}

fn label_of(item: &MenuItem) -> String {
    match item {
        MenuItem::Entry { label, .. } => label.clone(),
        MenuItem::Separator | MenuItem::Heading(_) => panic!("that row is a separator"),
    }
}

fn label_at(t: usize, r: usize) -> String {
    label_of(&menus()[t].1[r])
}

#[test]
fn menu_constants_point_at_their_rows() {
    assert_eq!(label_at(title::FILE, row::NEW), "New");
    assert_eq!(label_at(title::FILE, row::SAVE), "Save");
    assert_eq!(label_at(title::FILE, row::RECENT), "Exit");
    assert_eq!(label_at(title::FILE, row::PAGE_SETUP), "Page Setup...");
    assert_eq!(label_at(title::FILE, row::PREVIEW), "Print Preview...");
    assert_eq!(label_at(title::FILE, row::PRINT), "Print...");
    assert_eq!(label_at(title::EDIT, row::UNDO), "Undo");
    assert_eq!(label_at(title::EDIT, row::FIND), "Find...");
    assert_eq!(label_at(title::EDIT, row::FIND_NEXT), "Find Next");
    assert_eq!(label_at(title::EDIT, row::REPLACE), "Replace...");
    assert_eq!(label_at(title::EDIT, row::GOTO), "Go To...");
    assert_eq!(label_at(title::EDIT, row::SELECT_ALL), "Select All");
    assert_eq!(label_at(title::EDIT, row::TIME_DATE), "Time/Date");
    assert_eq!(label_at(title::FORMAT, row::WORD_WRAP), "Word Wrap");
    assert_eq!(label_at(title::VIEW, row::ZOOM), "Zoom");
    assert_eq!(label_at(title::VIEW, row::STATUS_BAR), "Status Bar");
    let zoom = menus()[title::VIEW]
        .1
        .child(row::ZOOM)
        .cloned()
        .expect("Zoom's submenu");
    assert_eq!(label_of(&zoom[crate::menu::zoom::IN]), "Zoom In");
    assert_eq!(label_of(&zoom[crate::menu::zoom::OUT]), "Zoom Out");
    assert_eq!(
        label_of(&zoom[crate::menu::zoom::RESET]),
        "Restore Default Zoom"
    );
    assert_eq!(label_at(title::HELP, row::ABOUT), "About Notepad");
}

#[test]
fn the_bar_reads_the_caret_as_line_and_column() {
    let mut np = Notepad::new(None);
    assert_eq!(np.bar_text(), "Ln 1, Col 1");
    np.edit = MultiEdit::new("ab\tc");
    np.edit.place(multiedit::Pos { line: 0, col: 4 }, false);
    assert_eq!(np.bar_text(), "Ln 1, Col 5");
    np.edit = MultiEdit::new("one\ntwo");
    np.edit.place(multiedit::Pos { line: 1, col: 3 }, false);
    assert_eq!(np.bar_text(), "Ln 2, Col 4");
}

/// Showing the bar takes its height off the edit, so the two never overlap.
#[test]
fn showing_the_bar_shortens_the_edit() {
    let mut np = Notepad::new(None);
    assert!(!np.status_bar, "starts with the bar hidden");
    let tall = np.edit_height(400, menubar::BAR_H, 23);
    np.status_bar = true;
    let short = np.edit_height(400, menubar::BAR_H, 23);
    assert_eq!(tall - short, 23);
}

fn key_with(sym: u32, ctrl: bool, alt: bool, utf8: Option<&str>) -> Event {
    Event::Key(KeyInput {
        sym,
        utf8: utf8.map(Into::into),
        mods: repriseapp::Mods {
            ctrl,
            alt,
            ..Default::default()
        },
        edit: None,
    })
}

fn caret_row_shown(np: &Notepad, ctx: &Ctx) -> bool {
    let rows = np.edit_layout(ctx).rows;
    (np.view.top..np.view.top + rows).contains(&np.edit.caret().line)
}

/// Notepad on 200 lines with the caret on the last, empty line at the bottom of the view.
fn at_the_end(ctx: &mut Ctx) -> Notepad {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new(&"line\n".repeat(200));
    np.event(MAIN, key_with(keysym::END, true, false, None), ctx);
    assert_eq!(np.edit.caret().line, 200);
    assert!(caret_row_shown(&np, ctx), "Ctrl+End shows the caret's row");
    np
}

#[test]
fn a_shorter_text_area_keeps_the_caret_row_in_view() {
    let mut ctx = test_ctx();
    let mut np = at_the_end(&mut ctx);
    np.event(MAIN, key_with(0x76, false, true, Some("v")), &mut ctx);
    np.event(MAIN, key_with(0x73, false, false, Some("s")), &mut ctx);
    assert!(np.status_bar, "View > Status Bar shows the bar");
    assert!(caret_row_shown(&np, &ctx), "after the status bar shows");

    let mut np = at_the_end(&mut ctx);
    ctx.size.1 -= 60;
    np.event(MAIN, Event::Resized, &mut ctx);
    assert!(caret_row_shown(&np, &ctx), "after the window shrinks");

    let mut ctx = test_ctx();
    let mut np = at_the_end(&mut ctx);
    ctx.text_size = 150;
    let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    np.draw(MAIN, &mut c, &ctx);
    assert!(caret_row_shown(&np, &ctx), "after the text grows");
}

#[test]
fn a_frame_fills_the_page_once() {
    use reprisekit::interface::Interface;
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(look);
        let mut np = Notepad::new(None);
        np.event(MAIN, Event::Focus(true), &mut ctx);
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        let ((), filled) = reprisekit::pins::filled_px(|| np.draw_main(&mut c, &ctx));
        let window = (ctx.size.0 * ctx.size.1) as u64;
        assert!(
            filled < window * 5 / 4,
            "{look:?}: {filled} px filled for a window of {window}"
        );
    }
}

#[test]
fn a_blink_draws_the_caret_alone() {
    use reprisekit::interface::Interface;
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(look);
        let mut np = at_the_end(&mut ctx);
        np.event(MAIN, Event::Focus(true), &mut ctx);
        let (whole, blink) = repriseapp::check_blink_for_tests(&mut np, MAIN, &mut ctx);
        assert!(blink * 50 < whole, "{look:?}: {blink} of {whole} px");
        for _ in 0..30 {
            let (x, y) = (100, 100);
            let wheel = PointerInput::Scroll { x, y, rows: -3 };
            np.event(MAIN, Event::Pointer(wheel), &mut ctx);
        }
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        np.draw(MAIN, &mut c, &ctx);
        let blinks = c.take_caret().expect("a focused edit reports its caret");
        assert_eq!((blinks.width, blinks.height), (1, 1), "out of view");
    }
}

/// Every frame here equals the window drawn whole ([`repriseapp::FrameCheck`]).
#[test]
fn typing_and_selecting_draw_the_lines_they_change() {
    use repriseapp::{Frame, FrameCheck};
    use reprisekit::interface::Interface;
    use reprisekit::raster::Target;
    let area = |f: &Frame, window: i32| match f {
        Frame::Parts(areas, _) => {
            let px: i32 = areas.iter().map(|r| r.width * r.height).sum();
            assert!(4 * px < window, "{areas:?} of {window} px");
        }
        other => panic!("{other:?}: only some lines changed"),
    };
    let key = |sym: u32, ctrl: bool, shift: bool, utf8: Option<&str>| {
        Event::Key(KeyInput {
            sym,
            utf8: utf8.map(str::to_string),
            mods: repriseapp::Mods {
                ctrl,
                shift,
                ..Default::default()
            },
            edit: reprisekit::textedit::key_for(sym, ctrl, shift, utf8),
        })
    };
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for scale in [1, 2] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(look);
            let mut np = Notepad::new(None);
            np.event(MAIN, Event::Focus(true), &mut ctx);
            np.edit = MultiEdit::new("one line\nanother line\n\nthe fourth line\nlast");
            let window = ctx.size.0 * ctx.size.1;
            let mut w = FrameCheck::new(&mut np, MAIN, Target::plain(scale), &mut ctx);
            let shift_down = key(keysym::DOWN, false, true, None);
            for ev in [
                key('g' as u32, false, false, Some("g")),
                key('j' as u32, false, false, Some("j")),
                key(keysym::DOWN, false, false, None),
                key('z' as u32, true, false, None),
                shift_down.clone(),
                shift_down,
                key(keysym::LEFT, false, false, None),
            ] {
                let what = format!("{look:?}, {ev:?}");
                let Event::Key(k) = &ev else { unreachable!() };
                let up = Event::KeyUp(k.clone());
                let f = w.event(&mut np, ev, &mut ctx);
                assert_eq!(w.event(&mut np, up, &mut ctx), Frame::None, "{what}");
                // The timer that keeps a copy of unsaved text.
                let woken = w.event(&mut np, Event::Wake, &mut ctx);
                assert_eq!(woken, Frame::None, "{what}");
                assert!(!matches!(f, Frame::None), "{what}");
                area(&f, window);
            }
            // It moves the lines below it and lengthens the scroll bar's range.
            let paste = Event::Pasted("two\nrows".into());
            let f = w.event(&mut np, paste, &mut ctx);
            assert!(matches!(f, Frame::Parts(..)), "{look:?}: {f:?}");
            let (x, y) = at_col(&np, &ctx, 2);
            let at = |x, y| PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                mods: Default::default(),
                time: 0,
            };
            area(
                &w.event(&mut np, Event::Pointer(at(x, y)), &mut ctx),
                window,
            );
            let drag = PointerInput::Motion {
                x: x + 30,
                y: y + 40,
            };
            area(&w.event(&mut np, Event::Pointer(drag), &mut ctx), window);
            let up = PointerInput::Release {
                x,
                y,
                button: BTN_LEFT,
                mods: Default::default(),
            };
            w.event(&mut np, Event::Pointer(up), &mut ctx);
            // A menu over the text, and its going, are whole frames.
            let menu = key(keysym::F10, false, true, None);
            assert_eq!(w.event(&mut np, menu, &mut ctx), Frame::Whole);
            let esc = key(keysym::ESCAPE, false, false, None);
            assert_eq!(w.event(&mut np, esc, &mut ctx), Frame::Whole);
            for on in [false, true] {
                let f = w.event(&mut np, Event::Focus(on), &mut ctx);
                assert_eq!(f, Frame::Whole, "{look:?}");
            }
            let left = key(keysym::LEFT, false, false, None);
            area(&w.event(&mut np, left, &mut ctx), window);
            let g = key('g' as u32, false, false, Some("g"));
            area(&w.event(&mut np, g, &mut ctx), window);
        }
    }
}

/// Every frame here equals the window drawn whole ([`repriseapp::FrameCheck`]).
#[test]
fn typing_on_the_last_row_in_view_draws_it_alone() {
    use repriseapp::{Frame, FrameCheck};
    use reprisekit::interface::Interface;
    use reprisekit::raster::Target;
    for (look, pct, wrap, over) in [Interface::Classic, Interface::Blue]
        .into_iter()
        .flat_map(|look| [100, 200].map(|pct| (look, pct)))
        .flat_map(|(look, pct)| [false, true].map(|wrap| (look, pct, wrap)))
        .flat_map(|(look, pct, wrap)| [0, 1, 7].map(|over| (look, pct, wrap, over)))
    {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(look).with_text_size(pct);
        ctx.text_size = pct;
        let mut np = at_the_end(&mut ctx);
        np.metrics.wrap = wrap;
        np.event(MAIN, Event::Focus(true), &mut ctx);
        // The box holds whole rows and `over` px more.
        ctx.size.1 -= np.edit_layout(&ctx).inner.height % np.metrics.line_h - over;
        np.event(MAIN, Event::Resized, &mut ctx);
        let lay = np.edit_layout(&ctx);
        assert_eq!(lay.inner.height % np.metrics.line_h, over);
        assert_eq!(np.view.top + lay.rows, lay.total, "the caret's row is last");
        for scale in [1, 2] {
            let mut w = FrameCheck::new(&mut np, MAIN, Target::plain(scale), &mut ctx);
            for c in ['g', 'j'] {
                let frame = w.event(&mut np, insert(c), &mut ctx);
                assert!(
                    matches!(frame, Frame::Parts(..)),
                    "{look:?}, {pct}%, wrap {wrap}, {over} px over, x{scale}: {frame:?}"
                );
            }
        }
    }
}

/// Every frame here equals the window drawn whole ([`repriseapp::FrameCheck`]).
#[test]
fn typing_in_find_draws_its_field() {
    use repriseapp::{Frame, FrameCheck};
    use reprisekit::interface::Interface;
    use reprisekit::raster::Target;
    let letter = |s: &str| KeyInput {
        sym: s.chars().next().unwrap() as u32,
        utf8: Some(s.into()),
        mods: Default::default(),
        edit: Some(EditKey::Insert(s.into())),
    };
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for scale in [1, 2] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(look);
            let mut np = Notepad::new(None);
            np.edit = MultiEdit::new("some text");
            np.sync_menus();
            np.open_find();
            let find = np.children().into_iter().find(|c| c.id == FIND);
            ctx.size = find.expect("Find").size;
            let mut w = FrameCheck::new(&mut np, FIND, Target::plain(scale), &mut ctx);
            for (n, s) in ["a", "g", "j"].into_iter().enumerate() {
                match w.event(&mut np, Event::Key(letter(s)), &mut ctx) {
                    Frame::Parts(areas, _) => assert_eq!(areas.len(), 1, "{look:?}: {areas:?}"),
                    // Find Next lights with the first letter.
                    other => assert_eq!((n, other), (0, Frame::Whole), "{look:?}"),
                }
                let up = w.event(&mut np, Event::KeyUp(letter(s)), &mut ctx);
                assert_eq!(up, Frame::None, "{look:?}");
            }
        }
    }
}

#[test]
fn a_shorter_text_area_leaves_a_caret_scrolled_out_of_view_there() {
    let mut ctx = test_ctx();
    let mut np = at_the_end(&mut ctx);
    for _ in 0..30 {
        let wheel = PointerInput::Scroll {
            x: 100,
            y: 100,
            rows: -3,
        };
        np.event(MAIN, Event::Pointer(wheel), &mut ctx);
    }
    assert!(
        !caret_row_shown(&np, &ctx),
        "the wheel scrolled the caret away"
    );
    let top = np.view.top;
    ctx.size.1 -= 60;
    np.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(np.view.top, top, "the view keeps its top row");
}

#[test]
fn a_larger_text_area_fills_with_the_text_that_was_scrolled_out() {
    for caret_at_the_end in [true, false] {
        let mut ctx = test_ctx();
        ctx.size = (400, 200);
        let mut np = Notepad::new(None);
        np.edit = MultiEdit::new(&["a line of some length"; 40].join("\n"));
        np.event(MAIN, Event::Resized, &mut ctx);
        if caret_at_the_end {
            np.event(MAIN, key_with(keysym::END, true, false, None), &mut ctx);
        } else {
            let wheel = PointerInput::Scroll {
                x: 100,
                y: 100,
                rows: 100,
            };
            np.event(MAIN, Event::Pointer(wheel), &mut ctx);
        }
        let small = np.edit_layout(&ctx).rows;
        assert_eq!(np.view.top, 40 - small);

        ctx.size.1 = 400;
        np.event(MAIN, Event::Resized, &mut ctx);
        let rows = np.edit_layout(&ctx).rows;
        assert!(small < rows && rows < 40, "{rows} rows");
        assert_eq!(np.view.top, 40 - rows, "the last row stays at the bottom");

        ctx.size.1 = 2000;
        np.event(MAIN, Event::Resized, &mut ctx);
        assert_eq!(np.view.top, 0, "the whole text shows");
    }
}

#[test]
fn a_wider_text_area_shows_the_start_of_lines_that_now_fit() {
    let mut ctx = test_ctx();
    ctx.size = (200, 200);
    let mut np = Notepad::new(None);
    np.metrics.wrap = false;
    np.edit = MultiEdit::new(&"word ".repeat(20));
    np.event(MAIN, Event::Resized, &mut ctx);
    np.event(MAIN, key_with(keysym::END, true, false, None), &mut ctx);
    let left = np.view.left;
    assert!(left > 0);
    ctx.size.0 += 40;
    np.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(
        np.view.left,
        left - 40,
        "the end of the line stays at the edge"
    );
    ctx.size.0 = 2000;
    np.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(np.view.left, 0);
}

#[test]
fn the_status_bars_grip_resizes_the_window() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.status_bar = true;
    let (w, h) = ctx.size;
    let press = |x, y| PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    };
    assert!(np.pointer(press(w - 4, h - 4), &ctx).resize, "on the grip");
    assert!(
        !np.pointer(press(w - 40, h - 4), &ctx).resize,
        "on the panel beside it"
    );
    ctx.maximized = true;
    assert!(
        !np.pointer(press(w - 4, h - 4), &ctx).resize,
        "no grip while maximized"
    );
}

#[test]
fn the_scrollbars_corner_grip_resizes_the_window_without_a_status_bar() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.metrics.wrap = false;
    let g = np.edit_layout(&ctx).corner().expect("both scrollbars show");
    let (x, y) = (g.x + g.width / 2, g.y + g.height / 2);
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    };
    assert!(np.pointer(press, &ctx).resize, "on the corner's grip");
    ctx.maximized = true;
    assert!(!np.pointer(press, &ctx).resize, "no grip while maximized");
}

#[test]
fn a_double_click_in_the_text_selects_a_word_within_the_configured_time() {
    let mut ctx = test_ctx();
    ctx.theme.metrics.double_click_ms = 900;
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("alpha beta");
    let el = np.edit_layout(&ctx);
    let (x, y) = (el.inner.x + 4, el.inner.y + 4);
    let press = |x, y, time| PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time,
        mods: repriseapp::Mods::default(),
    };
    let release = PointerInput::Release {
        x,
        y,
        button: BTN_LEFT,
        mods: repriseapp::Mods::default(),
    };
    np.pointer(press(x, y, 1000), &ctx);
    np.pointer(release, &ctx);
    np.pointer(press(x + 4, y, 1800), &ctx);
    assert_eq!(np.edit.selected_text(), "alpha ", "800 ms and 4 px apart");
    np.pointer(release, &ctx);
    np.pointer(press(x, y, 3000), &ctx);
    np.pointer(release, &ctx);
    np.pointer(press(x + 5, y, 3100), &ctx);
    assert!(!np.edit.has_selection(), "5 px apart is two clicks");
}

#[test]
fn a_shift_press_in_the_text_selects_from_the_caret() {
    let ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("alpha beta\ngamma");
    let el = np.edit_layout(&ctx);
    let (x, y) = (el.inner.x + 1, el.inner.y + 4);
    let row = np.metrics.line_h;
    let mut press = |x, y, time, shift| {
        let mods = repriseapp::Mods {
            shift,
            ..Default::default()
        };
        let button = BTN_LEFT;
        np.pointer(
            PointerInput::Press {
                x,
                y,
                button,
                time,
                mods,
            },
            &ctx,
        );
        np.pointer(PointerInput::Release { x, y, button, mods }, &ctx);
        np.edit.selected_text()
    };
    assert_eq!(press(x, y, 1000, false), "");
    let end = el.inner.right() - 4;
    assert_eq!(press(end, y + row, 3000, true), "alpha beta\ngamma");
    assert_eq!(press(end, y, 5000, true), "alpha beta", "the start stays");
    assert_eq!(press(x, y, 7000, false), "");
}

/// A left press and release on `id` of the form up in `win`.
fn press_on(np: &mut Notepad, win: WinId, id: &str, time: u32, ctx: &mut Ctx) {
    let form = np.drop_form(win).expect("the dialog is up").form;
    let r = form.item(id).expect("the control exists").rect;
    let (x, y, button) = (r.x + 6, r.y + r.height / 2, BTN_LEFT);
    let mods = repriseapp::Mods::default();
    let press = PointerInput::Press {
        x,
        y,
        button,
        time,
        mods,
    };
    np.event(win, Event::Pointer(press), ctx);
    let release = PointerInput::Release { x, y, button, mods };
    np.event(win, Event::Pointer(release), ctx);
}

#[test]
fn a_double_click_in_find_selects_the_word() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.open_find();
    let form = np.find.as_mut().unwrap();
    form.show_edit_text(finddlg::QUERY, "alpha beta");
    let picked = |np: &Notepad| match np.find.as_ref().unwrap().focused_edit() {
        Some(form::FocusedEdit::Line(e)) => e.selected_text().to_string(),
        _ => panic!("the field has no keyboard"),
    };
    press_on(&mut np, FIND, finddlg::QUERY, 1000, &mut ctx);
    assert_eq!(picked(&np), "");
    press_on(&mut np, FIND, finddlg::QUERY, 1100, &mut ctx);
    assert_eq!(picked(&np), "alpha ");
}

#[test]
fn the_wheel_scrolls_the_font_dialogs_size_list() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.command(title::FORMAT, row::FONT, &ctx);
    let top = |np: &Notepad| match &np.font.as_ref().unwrap().item(fontdlg::SIZE_LIST) {
        Some(Item {
            control: Control::ListBox { list, .. },
            rect,
            ..
        }) => (list.top, *rect),
        _ => panic!("no size list"),
    };
    let (was, r) = top(&np);
    let (x, y) = (r.x + 6, r.y + 6);
    let wheel = PointerInput::Scroll { x, y, rows: 3 };
    np.event(FONT, Event::Pointer(wheel), &mut ctx);
    assert_eq!(top(&np).0, was + 3);
}

/// Opening Go To declares the child window; closing it withdraws it.
#[test]
fn go_to_opens_and_closes_as_a_child() {
    let mut np = Notepad::new(None);
    assert!(np.children().is_empty(), "nothing is open to start with");
    np.goto = Some(goto_form("1"));
    let kids = np.children();
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0].id, GOTO);
    assert!(kids[0].modal, "Go To is modal");
    assert!(kids[0].fixed, "and cannot be resized");
    np.goto = None;
    assert!(np.children().is_empty());
}

/// A line number past the last line leaves the caret and says so in a box.
#[test]
fn go_to_past_the_last_line_says_it_is_out_of_range() {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("one\ntwo\nthree");
    assert!(np.go_to_line("2"), "line 2 exists");
    assert_eq!(np.edit.caret(), multiedit::Pos { line: 1, col: 0 });
    assert!(np.asks.up().is_none());
    assert!(!np.go_to_line("9"), "line 9 does not");
    assert_eq!(
        np.edit.caret(),
        multiedit::Pos { line: 1, col: 0 },
        "and the caret stayed"
    );
    assert_eq!(
        np.asks.up().map(|(b, _)| b.fields.text.as_str()),
        Some("The line number is beyond the total number of lines.")
    );
    for bad in ["x", "", "0", "-3"] {
        np.asks = Asks::new(ASK);
        assert!(!np.go_to_line(bad), "{bad:?} is not a line");
        assert_eq!(
            np.asks.up().map(|(b, _)| b.fields.text.as_str()),
            Some("Type a line number of 1 or more."),
            "{bad:?}"
        );
    }
    np.asks = Asks::new(ASK);
    assert!(!np.go_to_line("99999999999999999999999"));
    assert_eq!(
        np.asks.up().map(|(b, _)| b.fields.text.as_str()),
        Some("The line number is beyond the total number of lines.")
    );
}

fn tr() -> TextRenderer {
    TextRenderer::load(&FontConfig::default())
}

#[test]
fn find_next_selects_a_match_and_reports_a_miss() {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("hello world hello");
    np.last_query = Some((
        "hello".into(),
        multiedit::FindOpts {
            match_case: true,
            down: true,
        },
    ));
    np.edit.place(multiedit::Pos { line: 0, col: 1 }, false);
    assert!(np.find_next());
    assert_eq!(
        np.edit.selection(),
        (
            multiedit::Pos { line: 0, col: 12 },
            multiedit::Pos { line: 0, col: 17 },
        )
    );
    assert!(np.asks.is_empty(), "a hit raises no box");

    np.last_query = Some((
        "zzz".into(),
        multiedit::FindOpts {
            match_case: true,
            down: true,
        },
    ));
    assert!(!np.find_next());
    assert_eq!(
        np.asks.up().map(|(b, _)| b.fields.text.as_str()),
        Some("Cannot find \"zzz\""),
        "a miss names the query"
    );
    assert_eq!(
        np.edit.selection(),
        (
            multiedit::Pos { line: 0, col: 12 },
            multiedit::Pos { line: 0, col: 17 },
        ),
        "a miss does not move the caret"
    );
}

#[test]
fn find_rows_grey_on_an_empty_buffer() {
    let mut np = Notepad::new(None);
    let on = |np: &Notepad, r: usize| match &np.bar.menus[title::EDIT][r] {
        MenuItem::Entry { enabled, .. } => *enabled,
        MenuItem::Separator | MenuItem::Heading(_) => panic!("that row is a separator"),
    };
    np.sync_menus();
    assert!(!on(&np, row::FIND), "Find is greyed with no text");
    assert!(!on(&np, row::FIND_NEXT));
    assert!(on(&np, row::REPLACE), "Replace stays live");
    assert!(on(&np, row::GOTO), "so does Go To");
    np.edit = MultiEdit::new("text");
    np.sync_menus();
    assert!(on(&np, row::FIND), "text enables Find");
    assert!(on(&np, row::FIND_NEXT));
}

#[test]
fn edit_rows_grey_until_there_is_a_selection_or_an_edit_to_undo() {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("text");
    let mut ctx = test_ctx();
    let on = |np: &Notepad, r: usize| match &np.bar.menus[title::EDIT][r] {
        MenuItem::Entry { enabled, .. } => *enabled,
        MenuItem::Separator | MenuItem::Heading(_) => panic!("that row is a separator"),
    };
    let key = |edit| {
        Event::Key(KeyInput {
            sym: 0,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: Some(edit),
        })
    };
    np.event(MAIN, Event::Focus(true), &mut ctx);
    for r in [row::UNDO, row::REDO, row::CUT, row::COPY, row::DELETE] {
        assert!(
            !on(&np, r),
            "row {r} is greyed with no selection and no edit"
        );
    }
    assert!(
        !on(&np, row::PASTE),
        "Paste is greyed with no text to paste"
    );
    assert!(
        !np.command(title::EDIT, row::PASTE, &ctx).paste,
        "a greyed Paste asks for nothing"
    );
    repriseapp::fake_clipboard_text(true);
    np.event(MAIN, Event::Focus(true), &mut ctx);
    assert!(
        on(&np, row::PASTE),
        "text on the clipboard makes Paste live"
    );
    assert!(np.command(title::EDIT, row::PASTE, &ctx).paste);
    repriseapp::fake_clipboard_text(false);
    assert_eq!(
        np.command(title::EDIT, row::COPY, &ctx).copy,
        None,
        "a greyed Copy copies nothing"
    );

    np.event(MAIN, key(EditKey::SelectAll), &mut ctx);
    for r in [row::CUT, row::COPY, row::DELETE] {
        assert!(on(&np, r), "row {r} is live over a selection");
    }
    assert!(!on(&np, row::UNDO), "selecting is not an edit");

    np.event(MAIN, key(EditKey::Insert("x".into())), &mut ctx);
    assert!(on(&np, row::UNDO), "typing makes Undo live");
    assert!(!on(&np, row::CUT), "the typed text replaced the selection");
    assert!(!on(&np, row::REDO), "nothing undone yet");

    np.event(MAIN, key(EditKey::Undo), &mut ctx);
    assert_eq!(np.edit.text(), "text");
    assert!(on(&np, row::REDO), "an undo makes Redo live");
    np.command(title::EDIT, row::REDO, &ctx);
    np.sync_menus();
    assert_eq!(np.edit.text(), "x", "Redo makes the typing again");
    assert!(!on(&np, row::REDO));
}

fn right_press(x: i32, y: i32) -> PointerInput {
    PointerInput::Press {
        x,
        y,
        button: BTN_RIGHT,
        time: 0,
        mods: repriseapp::Mods::default(),
    }
}

fn typed(sym: u32, utf8: Option<&str>, shift: bool) -> Event {
    Event::Key(KeyInput {
        sym,
        utf8: utf8.map(str::to_string),
        mods: repriseapp::Mods {
            shift,
            ..Default::default()
        },
        edit: None,
    })
}

/// Where a press lands on the gap before `col` on the first line.
fn at_col(np: &Notepad, ctx: &Ctx, col: usize) -> (i32, i32) {
    let el = np.edit_layout(ctx);
    let x = multiedit::x_of(
        np.mono.get(),
        &np.metrics,
        &np.edit,
        &el,
        multiedit::Pos { line: 0, col },
    );
    (el.inner.x + 1 + x - np.view.left, el.inner.y + 2)
}

fn context_rows(np: &Notepad) -> Vec<bool> {
    let tree = np
        .context
        .as_ref()
        .map(|m| m.tree())
        .expect("the context menu is open");
    tree.iter()
        .filter_map(|item| match item {
            MenuItem::Entry { enabled, .. } => Some(*enabled),
            MenuItem::Separator | MenuItem::Heading(_) => None,
        })
        .collect()
}

#[test]
fn a_right_click_keeps_the_selection_under_it_and_moves_the_caret_outside_it() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("alpha beta gamma");
    np.edit.place(multiedit::Pos { line: 0, col: 6 }, false);
    np.edit.place(multiedit::Pos { line: 0, col: 10 }, true);

    let (x, y) = at_col(&np, &ctx, 8);
    np.event(MAIN, Event::Pointer(right_press(x, y)), &mut ctx);
    assert_eq!(np.edit.selected_text(), "beta", "the selection stays");
    assert_eq!(
        context_rows(&np),
        [false, false, true, true, false, true, true],
        "Undo, Redo and Paste greyed, Cut, Copy, Delete and Select All live"
    );
    np.event(MAIN, typed(keysym::ESCAPE, None, false), &mut ctx);
    assert!(np.context.is_none(), "Escape closes the menu");

    let (x, y) = at_col(&np, &ctx, 2);
    np.event(MAIN, Event::Pointer(right_press(x, y)), &mut ctx);
    assert!(
        !np.edit.has_selection(),
        "a click off the selection drops it"
    );
    assert_eq!(np.edit.caret(), multiedit::Pos { line: 0, col: 2 });
    assert_eq!(
        context_rows(&np),
        [false, false, false, false, false, false, true]
    );

    let (x, y) = at_col(&np, &ctx, 0);
    np.event(MAIN, Event::Pointer(right_press(x, y)), &mut ctx);
    assert!(np.context.is_none(), "a press off the menu only closes it");
    assert_eq!(np.edit.caret(), multiedit::Pos { line: 0, col: 2 });
}

#[test]
fn a_right_click_during_a_text_drag_ends_the_drag() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("alpha beta gamma");
    let (x0, y) = at_col(&np, &ctx, 0);
    let (x3, _) = at_col(&np, &ctx, 3);
    let (x8, _) = at_col(&np, &ctx, 8);
    np.event(
        MAIN,
        Event::Pointer(PointerInput::Press {
            x: x0,
            y,
            button: BTN_LEFT,
            time: 0,
            mods: repriseapp::Mods::default(),
        }),
        &mut ctx,
    );
    np.event(
        MAIN,
        Event::Pointer(PointerInput::Motion { x: x3, y }),
        &mut ctx,
    );
    np.event(MAIN, Event::Pointer(right_press(x3, y)), &mut ctx);
    assert!(np.context.is_some());
    np.event(
        MAIN,
        Event::Pointer(PointerInput::Release {
            x: x3,
            y,
            button: BTN_LEFT,
            mods: repriseapp::Mods::default(),
        }),
        &mut ctx,
    );
    np.event(MAIN, typed(keysym::ESCAPE, None, false), &mut ctx);
    np.event(
        MAIN,
        Event::Pointer(PointerInput::Motion { x: x8, y }),
        &mut ctx,
    );
    assert_eq!(
        np.edit.selected_text(),
        "alp",
        "motion with no button held after the menu leaves the selection"
    );
}

#[test]
fn the_context_menu_runs_the_edit_commands() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("alpha");
    repriseapp::fake_clipboard_text(true);
    let (x, y) = at_col(&np, &ctx, 1);
    let open = |np: &mut Notepad, ctx: &mut Ctx| {
        np.event(MAIN, Event::Pointer(right_press(x, y)), ctx);
    };

    open(&mut np, &mut ctx);
    assert!(
        context_rows(&np)[4],
        "text on the clipboard makes Paste live"
    );
    np.event(MAIN, typed(0x61, Some("a"), false), &mut ctx);
    assert!(np.context.is_none());
    assert_eq!(np.edit.selected_text(), "alpha", "Select All");

    open(&mut np, &mut ctx);
    let copy = np.event(MAIN, typed(0x63, Some("c"), false), &mut ctx);
    assert_eq!(copy.copy.as_deref(), Some("alpha"));

    open(&mut np, &mut ctx);
    let paste = np.event(MAIN, typed(0x70, Some("p"), false), &mut ctx);
    assert!(paste.paste);

    open(&mut np, &mut ctx);
    np.event(MAIN, typed(0x64, Some("d"), false), &mut ctx);
    assert_eq!(np.edit.text(), "", "Delete");
    assert!(np.dirty());

    open(&mut np, &mut ctx);
    np.event(MAIN, typed(0x75, Some("u"), false), &mut ctx);
    assert_eq!(np.edit.text(), "alpha", "Undo");
    repriseapp::fake_clipboard_text(false);
}

#[test]
fn the_open_menu_goes_to_the_host_and_the_window_draws_without_it() {
    use reprisekit::controls::hosted::Anchor;
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    let mut before = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    np.draw_main(&mut before, &ctx);
    assert!(np.popup(MAIN, &ctx).unwrap().spots().is_empty());

    np.event(MAIN, typed(keysym::F10, None, true), &mut ctx);
    let caret = np.context.as_ref().unwrap().rect();
    let spots = np.popup(MAIN, &ctx).unwrap().spots();
    assert_eq!(spots.len(), 1);
    assert_eq!(spots[0].anchor, Anchor::Point(caret.x, caret.y));
    np.popup(MAIN, &ctx).unwrap().host();
    let mut after = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    np.draw_main(&mut after, &ctx);
    assert!(
        before.pixels == after.pixels,
        "the context menu is left out"
    );
    np.event(MAIN, typed(keysym::ESCAPE, None, false), &mut ctx);

    np.event(MAIN, typed(keysym::F10, None, false), &mut ctx);
    np.event(MAIN, typed(keysym::DOWN, None, false), &mut ctx);
    let lay = np.bar_layout(&ctx);
    let spots = np.popup(MAIN, &ctx).unwrap().spots();
    assert_eq!(spots[0].anchor, Anchor::Below(lay.frames[0]), "File's menu");
    np.popup(MAIN, &ctx).unwrap().host();
    let mut open = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    np.draw_main(&mut open, &ctx);
    let r = spots[0].rect;
    assert_eq!(
        open.get(r.x + 10, r.bottom() - 4),
        before.get(r.x + 10, r.bottom() - 4),
        "the bar's menu is left out"
    );
    np.popup(MAIN, &ctx).unwrap().dismiss();
    assert!(np.bar.open.is_none(), "a dismissed menu closes the bar");
}

#[test]
fn a_narrow_window_s_menus_keep_their_rows_whole() {
    let widths = |size: (i32, i32)| {
        let mut ctx = test_ctx();
        ctx.size = size;
        ctx.output_size = Some((1920, 1080));
        let mut np = Notepad::new(None);
        np.event(MAIN, typed(keysym::F10, None, false), &mut ctx);
        np.event(MAIN, typed(keysym::DOWN, None, false), &mut ctx);
        let file = np.popup(MAIN, &ctx).unwrap().spots()[0].rect.width;
        np.event(MAIN, typed(keysym::ESCAPE, None, false), &mut ctx);
        np.event(MAIN, typed(keysym::ESCAPE, None, false), &mut ctx);
        np.event(MAIN, typed(keysym::F10, None, true), &mut ctx);
        let context = np.popup(MAIN, &ctx).unwrap().spots()[0].rect.width;
        (file, context)
    };
    let wide = widths((800, 600));
    assert!(wide.0 > 60 && wide.1 > 60, "rows need {wide:?} px");
    assert_eq!(widths((60, 600)), wide, "a 60 px window's menus as wide");
}

#[test]
fn shift_f10_opens_the_context_menu_under_the_caret_and_it_draws_over_the_text() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("alpha\nbeta");
    np.edit.place(multiedit::Pos { line: 1, col: 2 }, false);
    let mut before = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    np.draw_main(&mut before, &ctx);

    np.event(MAIN, typed(keysym::F10, None, true), &mut ctx);
    assert!(np.bar.open.is_none(), "Shift+F10 is not the menu bar's F10");
    let chain = np.context.as_ref().expect("Shift+F10 opens the menu");
    let el = np.edit_layout(&ctx);
    let caret_x = multiedit::x_of(np.mono.get(), &np.metrics, &np.edit, &el, np.edit.caret());
    assert_eq!(
        (chain.rect().x, chain.rect().y),
        (
            el.inner.x + 1 + caret_x,
            el.inner.y + 1 + 2 * np.metrics.line_h
        ),
        "the menu's corner sits under the caret"
    );
    let r = chain.rect();
    let mut after = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    np.draw_main(&mut after, &ctx);
    let changed = (r.y..r.bottom())
        .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
        .filter(|&(x, y)| before.get(x, y) != after.get(x, y))
        .count();
    assert!(changed > 0, "the menu draws over the text");
    assert_eq!(
        before.get(r.right() + 40, r.y - 4),
        after.get(r.right() + 40, r.y - 4),
        "and nowhere else"
    );

    np.event(MAIN, Event::Focus(false), &mut ctx);
    assert!(np.context.is_none(), "losing the keyboard closes it");
    np.event(MAIN, typed(keysym::MENU, None, false), &mut ctx);
    assert!(np.context.is_some(), "the Menu key opens it too");
}

/// Find's Cancel lights under the pointer and goes cold when the pointer leaves; held and
/// dragged off, it draws at rest and does not act on the release.
#[test]
fn a_find_button_lights_and_a_held_one_dragged_off_does_not_act() {
    use reprisekit::controls::form::Light;
    use reprisekit::pointer::Interaction;
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.open_find();
    let blue = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    let f = np.find.as_ref().unwrap();
    let mut c = Canvas::new(400, 200);
    form::draw(&mut c, &ctx.text, &blue.paint(), f, false, 11);
    let cancel = f.index_of(finddlg::CANCEL).unwrap();
    let r = f.items[cancel].rect;
    let (x, y) = (r.x + 5, r.y + 5);
    let mut step = |p| {
        let reply = np.find_event(Event::Pointer(p), &mut ctx);
        assert!(reply.redraw);
        let f = np.find.as_ref().expect("Find stays open");
        f.lit(cancel, Light::Body)
    };
    let (button, mods) = (BTN_LEFT, repriseapp::Mods::default());
    assert_eq!(step(PointerInput::Motion { x, y }), Interaction::Hot);
    assert_eq!(step(PointerInput::Leave), Interaction::Idle);
    let press = PointerInput::Press {
        x,
        y,
        button,
        time: 0,
        mods,
    };
    assert_eq!(step(press), Interaction::Pressed);
    let (x, y) = (1, 1);
    let off = step(PointerInput::Motion { x, y });
    assert_eq!(off, Interaction::Idle, "dragged off, it is at rest");
    step(PointerInput::Release { x, y, button, mods });
}

#[test]
fn a_selection_drag_held_below_the_edit_scrolls_on_ticks_until_released() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new(&"line\n".repeat(200));
    np.follow(&ctx);
    let lay = np.edit_layout(&ctx);
    let x = lay.inner.x + 20;
    np.pointer(
        PointerInput::Press {
            x,
            y: lay.inner.y + 4,
            button: BTN_LEFT,
            time: 0,
            mods: repriseapp::Mods::default(),
        },
        &ctx,
    );
    let below = lay.inner.bottom() + 30;
    let r = np.pointer(PointerInput::Motion { x, y: below }, &ctx);
    assert!(r.tick && r.redraw);
    assert_eq!(np.view.top, 0);
    for top in 1..=3 {
        let r = np.event(MAIN, Event::Tick, &mut ctx);
        assert!(r.tick && r.draws());
        assert_eq!(np.view.top, top);
    }
    assert_eq!(np.edit.caret().line, 3 + lay.rows - 1);
    np.pointer(
        PointerInput::Release {
            x,
            y: below,
            button: BTN_LEFT,
            mods: repriseapp::Mods::default(),
        },
        &ctx,
    );
    let r = np.event(MAIN, Event::Tick, &mut ctx);
    assert!(!r.tick, "released, the ticks stop");
    assert_eq!(np.view.top, 3);
}

#[test]
fn the_menu_bar_is_an_opaque_band_in_every_look_and_reports_no_glass() {
    use reprisekit::interface::Interface;
    let mut ctx = test_ctx();
    ctx.size = (400, 300);
    let np = Notepad::new(None);
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        ctx.theme = reprisekit::interfaces::theme_for(look);
        let mut c = Canvas::new(400, 300);
        np.draw_main(&mut c, &ctx);
        let bar = np.bar_layout(&ctx).bar;
        assert_eq!(c.take_glass_top(), 0, "{look:?} glass rows");
        assert_eq!(
            c.get(390, bar.y + bar.height / 2) >> 24,
            0xFF,
            "{look:?} bar past its titles"
        );
    }
}

#[test]
fn the_text_boxs_scrollbar_lights_under_the_pointer_and_a_leave_clears_it() {
    use reprisekit::pointer::Interaction;
    let mut ctx = test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    let mut np = Notepad::new(None);
    np.metrics.follow_look(&ctx.theme.look.controls_at_100());
    np.edit = MultiEdit::new(&"line\n".repeat(200));
    let sb = np
        .edit_layout(&ctx)
        .vscroll
        .expect("200 lines overflow the box");
    let (x, y) = (sb.x + 8, sb.y + 2);
    let up = (Axis::Vertical, ScrollHit::Back);
    assert!(np.pointer(PointerInput::Motion { x, y }, &ctx).redraw);
    assert_eq!(np.view.bars.of(up), Interaction::Hot);
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    };
    np.pointer(press, &ctx);
    assert_eq!(np.view.bars.of(up), Interaction::Pressed);
    let release = PointerInput::Release {
        x,
        y,
        button: BTN_LEFT,
        mods: repriseapp::Mods::default(),
    };
    assert!(np.pointer(release, &ctx).redraw);
    assert_eq!(np.view.bars.of(up), Interaction::Hot);
    assert!(np.pointer(PointerInput::Leave, &ctx).redraw);
    assert_eq!(np.view.bars.lit(), None);
}

#[test]
fn the_text_boxs_thumb_drags_and_its_track_pages() {
    let ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new(&"line\n".repeat(200));
    let el = np.edit_layout(&ctx);
    let sb = el.vscroll.expect("200 lines overflow the box");
    let last = np.edit.lines().len() - el.rows;
    let press = |x, y| PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    };
    let release = PointerInput::Release {
        x: 0,
        y: 0,
        button: BTN_LEFT,
        mods: repriseapp::Mods::default(),
    };
    np.pointer(press(sb.x + 8, sb.bottom() - 20), &ctx);
    assert_eq!(np.view.top, el.rows, "the track below the thumb: a page");
    np.pointer(release, &ctx);
    let thumb_y = |np: &Notepad| {
        let el = np.edit_layout(&ctx);
        (sb.y..sb.bottom())
            .find(|&y| {
                matches!(
                    multiedit::bar_hit(
                        np.mono.get(),
                        &np.metrics,
                        &np.edit,
                        &el,
                        np.view,
                        sb.x + 8,
                        y
                    ),
                    Some((_, widgets::BarHit::Thumb(_)))
                )
            })
            .expect("a thumb")
    };
    let y = thumb_y(&np);
    np.pointer(press(sb.x + 8, y), &ctx);
    assert_eq!(np.view.top, el.rows, "the press on the thumb moves nothing");
    np.pointer(PointerInput::Motion { x: 0, y: 5000 }, &ctx);
    assert_eq!(np.view.top, last, "dragged past the end, off the bar");
    np.pointer(release, &ctx);
    np.pointer(PointerInput::Motion { x: sb.x + 8, y }, &ctx);
    assert_eq!(np.view.top, last, "let go: the motion moves nothing");
}

#[test]
fn the_not_found_box_is_its_own_child() {
    let mut np = Notepad::new(None);
    np.find = Some(finddlg::find_form(&finddlg::FindFields {
        query: "zzz".into(),
        match_case: false,
        down: true,
    }));
    let b = np.notfound_box("zzz");
    np.asks.ask(b, Ask::NotFound);
    let ids: Vec<_> = np.children().iter().map(|c| c.id).collect();
    assert!(ids.contains(&FIND));
    assert!(ids.contains(&np.asks.win().unwrap()));
    let box_child = np
        .children()
        .into_iter()
        .find(|c| Some(c.id) == np.asks.win())
        .expect("the box");
    assert!(box_child.modal, "the box is modal");
    let find_child = np
        .children()
        .into_iter()
        .find(|c| c.id == FIND)
        .expect("find");
    assert!(!find_child.modal, "Find is modeless");
}

#[test]
fn a_miss_covers_the_window_that_searched() {
    let mut np = Notepad::new(None);
    let mut ctx = test_ctx();
    np.edit = MultiEdit::new("text");
    np.sync_menus();
    let opts = multiedit::FindOpts {
        match_case: false,
        down: true,
    };
    np.last_query = Some(("zzz".into(), opts));
    np.open_find();
    np.event(FIND, key(keysym::RETURN), &mut ctx);
    assert_eq!(np.parent(box_win(&np)), Some(FIND), "a miss from Find");
    np.answer_box(None);

    np.event(MAIN, key(keysym::F3), &mut ctx);
    assert_eq!(np.parent(box_win(&np)), Some(MAIN), "F3 in the document");
    np.answer_box(None);

    np.open_replace();
    np.event(REPLACE_WIN, key(keysym::RETURN), &mut ctx);
    assert_eq!(
        np.parent(box_win(&np)),
        Some(REPLACE_WIN),
        "a miss from Replace"
    );
    np.answer_box(None);
    assert_eq!(np.edit.text(), "text");
}

#[test]
fn find_next_goes_on_from_the_other_end_past_the_last_match() {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("hello world\nhello");
    let at = |line, col| multiedit::Pos { line, col };
    for (down, from, found) in [
        (true, at(1, 5), (at(0, 0), at(0, 5))),
        (false, at(0, 0), (at(1, 0), at(1, 5))),
    ] {
        np.last_query = Some((
            "hello".into(),
            multiedit::FindOpts {
                match_case: true,
                down,
            },
        ));
        np.edit.place(from, false);
        assert!(np.find_next(), "down {down}: found past the end");
        assert_eq!(np.edit.selection(), found, "down {down}");
        assert!(np.asks.is_empty(), "down {down}: no box");
    }
}

#[test]
fn replace_swaps_the_match_then_advances() {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("a a a");
    np.last_query = Some((
        "a".into(),
        multiedit::FindOpts {
            match_case: true,
            down: true,
        },
    ));
    assert!(np.find_next(), "select the first match");
    np.replace_once("a", "b", true);
    assert_eq!(np.edit.text(), "b a a");

    // Select "a" directly and ask to replace "z": the selection does
    // not match the query, so the guard must refuse to swap it.
    np.edit.place(multiedit::Pos { line: 0, col: 2 }, false);
    np.edit.place(multiedit::Pos { line: 0, col: 3 }, true);
    assert_eq!(np.edit.selected_text(), "a");
    np.replace_once("z", "x", true);
    assert_eq!(
        np.edit.text(),
        "b a a",
        "a query that misses the selection replaces nothing"
    );
}

/// With Match Case off, the search can select text differing in case from the query; Replace
/// must still recognise it as the match rather than silently skipping past it.
#[test]
fn replace_once_ignores_case_when_match_case_is_off() {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("Cat cat");
    np.last_query = Some((
        "cat".into(),
        multiedit::FindOpts {
            match_case: false,
            down: true,
        },
    ));
    assert!(np.find_next(), "case-insensitively selects \"Cat\"");
    assert_eq!(np.edit.selected_text(), "Cat");
    np.replace_once("cat", "dog", false);
    assert_eq!(np.edit.text(), "dog cat");
}

/// Replace All rewrites the document and counts, and never opens the not-found box for a query
/// it did replace.
#[test]
fn replace_all_rewrites_the_document() {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("a a\na");
    let n = np.replace_every(
        "a",
        "bb",
        &multiedit::FindOpts {
            match_case: true,
            down: true,
        },
    );
    assert_eq!(n, 3);
    assert_eq!(np.edit.text(), "bb bb\nbb");
    assert!(np.asks.is_empty());
}

#[test]
fn replace_and_find_do_not_share_the_screen() {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("text");
    np.open_find();
    assert!(np.find.is_some());
    np.open_replace();
    assert!(np.replace.is_some());
    assert!(np.find.is_none(), "Find gave up the slot");
    np.open_find();
    assert!(np.replace.is_none(), "and takes it back");
}

#[test]
fn about_shows_notepads_product_row_and_icon() {
    let mut np = Notepad::new(None);
    np.app_icon = Some(Canvas::new(32, 32));
    np.command(title::HELP, row::ABOUT, &test_ctx());
    let f = np.about.fields().expect("Help > About opens the box");
    assert_eq!(f.product, "Notepad");
    assert!(f.icon.is_some(), "Notepad fills the icon slot");
    assert!(
        !f.memory_label.is_empty(),
        "the system rows are filled, not blank"
    );
    let form = aboutbox::form(f, &tr(), 11);
    assert!(form.item("icon").is_some());
}

#[test]
fn about_opens_as_a_fixed_modal_child() {
    let mut np = Notepad::new(None);
    np.command(title::HELP, row::ABOUT, &test_ctx());
    let kid = np
        .children()
        .into_iter()
        .find(|c| c.id == repriseapp::about::ABOUT)
        .expect("the about child");
    assert_eq!(kid.size, aboutbox::CLIENT);
    assert!(kid.fixed && kid.modal);
}

#[test]
fn dialogs_grow_with_the_text_size() {
    let mut np = Notepad::new(None);
    let mut ctx = test_ctx();
    ctx.text_size = 150;
    np.follow(&ctx);
    assert_eq!(np.forms.fonts.size_px, 17);
    assert_eq!(np.forms.text, reprisekit::theme::TextUnits::new(17, 11));
    np.open_find();
    np.goto = Some(goto_form("1"));
    let size = |id| np.children().into_iter().find(|c| c.id == id).unwrap().size;
    assert_eq!(size(FIND), (547, 158));
    assert_eq!(size(GOTO), (414, 147));
}

/// Rows are as tall as the edit font's line, so an accent over a capital clears the row above:
/// DejaVu Sans Mono's line at 13 px is 15 px.
#[test]
fn rows_are_as_tall_as_the_edit_fonts_line() {
    reprisekit::pins::fonts();
    let mut np = Notepad::new(None);
    np.follow(&test_ctx());
    assert_eq!(np.metrics.font_px, EDIT_PX);
    assert_eq!(np.metrics.line_h, 15);
}

#[test]
fn the_window_opens_at_the_text_size() {
    let mut np = Notepad::new(None);
    assert_eq!(np.initial_size(), (568, 328));
    let mut ctx = test_ctx();
    ctx.text_size = 200;
    np.follow(&ctx);
    assert_eq!(np.initial_size(), (1136, 656));
}

/// At 200% text the window's theme is at the text size: the menu bar and the status bar
/// grow, the text box takes what is left, and Open opens at its grown size.
#[test]
fn the_bars_and_the_file_dialog_grow_with_the_text_size() {
    let mut np = Notepad::new(None);
    let mut ctx = test_ctx();
    ctx.text_size = 200;
    ctx.theme = Theme::default().with_text_size(200);
    np.follow(&ctx);
    np.status_bar = true;
    let r = np.edit_rect(&ctx);
    assert_eq!((r.y, r.bottom()), (40, 328 - 44));
    let (bar, sr) = np.status(&ctx).expect("the status bar is on");
    assert_eq!(sr, Rect::new(0, 328 - 44, 568, 44));
    let panels = statusbar::layout(&bar, sr, ctx.theme.text);
    assert!(
        panels[1].width >= 280,
        "the caret's field grows with the text"
    );
    np.open_dialog();
    let kid = np.children().into_iter().find(|c| c.id == OPEN).unwrap();
    np.open = None;
    np.saveas_dialog();
    let saveas = np.children().into_iter().find(|c| c.id == SAVEAS).unwrap();
    assert_eq!(kid.size.0, 2 * CLIENT.0);
    assert_eq!(kid.size, saveas.size, "both have the Encoding row");
}

#[test]
fn typing_marks_the_document_dirty() {
    let mut np = Notepad::new(None);
    assert!(!np.dirty(), "a fresh document is clean");
    np.edit = MultiEdit::new("x");
    np.edit.mark_unsaved();
    let tmp = tempfile::tempdir().expect("tempdir");
    np.path = Some(tmp.path().join("dirty.txt"));
    np.save();
    assert!(!np.dirty(), "a successful save cleans it");
}

#[test]
fn the_title_marks_unsaved_text() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("notes.txt");
    std::fs::write(&path, "one").expect("write");
    let mut ctx = test_ctx();
    let mut np = Notepad::new(Some(path));
    assert_eq!(np.title(), "notes.txt - Notepad");
    np.event(MAIN, insert('a'), &mut ctx);
    assert_eq!(np.title(), "*notes.txt - Notepad");
    assert!(np.save());
    assert_eq!(np.title(), "notes.txt - Notepad");
    np.event(MAIN, insert('b'), &mut ctx);
    np.edit
        .key(MultiKey::Edit(EditKey::Undo), np.mono.get(), &np.metrics);
    assert_eq!(
        np.title(),
        "notes.txt - Notepad",
        "undone to the saved text"
    );

    let mut np = Notepad::new(None);
    assert_eq!(np.title(), "Untitled - Notepad");
    np.event(MAIN, insert('a'), &mut ctx);
    assert_eq!(np.title(), "*Untitled - Notepad");
}

#[test]
fn moving_the_caret_or_selection_leaves_a_saved_document_clean() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.clone());
    np.edit = MultiEdit::new("alpha beta\ngamma");
    np.event(MAIN, Event::Focus(true), &mut ctx);
    let key = |sym, ctrl, shift, edit| {
        Event::Key(KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl,
                shift,
                ..Default::default()
            },
            edit,
        })
    };
    let right = EditKey::Right {
        select: false,
        word: false,
    };
    np.event(
        MAIN,
        key(keysym::RIGHT, false, false, Some(right)),
        &mut ctx,
    );
    np.event(MAIN, key(keysym::DOWN, false, false, None), &mut ctx);
    np.event(MAIN, key(keysym::HOME, true, false, None), &mut ctx);
    let shift_end = EditKey::End { select: true };
    np.event(
        MAIN,
        key(keysym::END, false, true, Some(shift_end)),
        &mut ctx,
    );
    assert_eq!(np.edit.selected_text(), "alpha beta");
    np.event(MAIN, key(0, false, false, Some(EditKey::Undo)), &mut ctx);
    let (x, y) = at_col(&np, &ctx, 2);
    let (to, _) = at_col(&np, &ctx, 6);
    let mods = repriseapp::Mods::default();
    for p in [
        PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            time: 0,
            mods,
        },
        PointerInput::Motion { x: to, y },
        PointerInput::Release {
            x: to,
            y,
            button: BTN_LEFT,
            mods,
        },
        PointerInput::Scroll { x, y, rows: 1 },
    ] {
        np.event(MAIN, Event::Pointer(p), &mut ctx);
    }
    assert_eq!(np.edit.selected_text(), "pha ", "the drag selected");
    assert!(!np.dirty(), "no key or click changed the text");
    assert!(np.event(MAIN, Event::CloseRequest, &mut ctx).quit);
    np.rescue();
    assert!(recovered_in(&dir).is_empty(), "nothing to recover");

    let ch = key(0x78, false, false, Some(EditKey::Insert("x".into())));
    np.event(MAIN, ch, &mut ctx);
    assert!(np.dirty(), "typing is a change");
    np.rescue();
    assert_eq!(recovered_in(&dir).len(), 1);
}

#[test]
fn undoing_back_to_the_saved_text_leaves_the_document_clean() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.clone());
    np.edit = MultiEdit::new("note 1\n");
    np.event(MAIN, Event::Focus(true), &mut ctx);
    np.event(MAIN, Event::Pasted("\u{1f600}".into()), &mut ctx);
    assert!(np.dirty(), "the paste is a change");
    let undo = Event::Key(KeyInput {
        sym: 0x7a,
        utf8: None,
        mods: repriseapp::Mods {
            ctrl: true,
            ..Default::default()
        },
        edit: Some(EditKey::Undo),
    });
    np.event(MAIN, undo, &mut ctx);
    assert_eq!(np.edit.text(), "note 1\n");
    assert!(!np.dirty(), "the text is the saved one again");
    np.rescue();
    assert!(recovered_in(&dir).is_empty(), "nothing to recover");
    assert!(
        np.event(MAIN, Event::CloseRequest, &mut ctx).quit,
        "closing asks nothing"
    );
}

#[test]
fn new_on_a_dirty_document_prompts() {
    let mut np = Notepad::new(None);
    np.edit.mark_unsaved();
    let kids_before = np.children().len();
    np.confirm_then(PendingAction::New);
    assert_eq!(np.children().len(), kids_before + 1);
    box_win(&np);
    assert!(matches!(np.asks.up(), Some((_, Ask::SaveChanges(_)))));
}

#[test]
fn the_save_prompt_stays_while_no_is_held_and_closes_on_its_release() {
    let mut np = Notepad::new(None);
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::New);
    let win = box_win(&np);
    let mut ctx = test_ctx();
    // The box's picture arrives with the first event and moves its buttons.
    np.prime(&mut ctx);
    let (b, _) = np.asks.up().unwrap();
    let f = reprisekit::controls::msgbox::form(
        &b.fields,
        &np.dialog_text,
        np.forms.fonts.size_px,
        np.forms.text,
    );
    let no = f
        .item(reprisekit::controls::msgbox::button_id(1))
        .unwrap()
        .rect;
    let (x, y) = (no.x + 2, no.y + 2);
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        mods: Default::default(),
        time: 0,
    };
    np.event(win, Event::Pointer(press), &mut ctx);
    assert!(
        matches!(np.asks.up(), Some((_, Ask::SaveChanges(_)))),
        "the prompt stays while No is held"
    );
    assert!(np.dirty());
    let release = PointerInput::Release {
        x,
        y,
        button: BTN_LEFT,
        mods: Default::default(),
    };
    np.event(win, Event::Pointer(release), &mut ctx);
    assert!(np.asks.is_empty(), "the release on No closed the prompt");
    assert!(!np.dirty(), "No discarded the text for the new document");
}

#[test]
fn no_discards_and_runs_the_pending_action() {
    let mut np = Notepad::new(None);
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    let reply = np.answer_box(Some(1));
    assert!(reply.quit);
    assert!(!np.pending.is_waiting());
}

#[test]
fn arrows_move_the_save_prompt_s_focus_and_enter_presses_it() {
    let mut np = Notepad::new(None);
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    let win = box_win(&np);
    let key = |sym, edit| KeyInput {
        sym,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit,
    };
    let right = || {
        Some(EditKey::Right {
            select: false,
            word: false,
        })
    };
    let mut ctx = test_ctx();
    np.event(win, Event::Key(key(keysym::RIGHT, right())), &mut ctx);
    assert_eq!(focus(&np), 1, "Right moves from Yes to No");
    np.event(win, Event::Key(key(keysym::RIGHT, right())), &mut ctx);
    np.event(win, Event::Key(key(keysym::RIGHT, right())), &mut ctx);
    assert_eq!(focus(&np), 2, "Right stops at Cancel");
    np.event(win, Event::Key(key(keysym::RETURN, None)), &mut ctx);
    assert!(np.asks.is_empty(), "Enter on Cancel closed the prompt");
    assert!(np.dirty(), "Cancel kept the changes");
    assert!(!np.pending.is_waiting(), "Cancel abandoned the quit");
}

#[test]
fn cancel_on_the_prompt_abandons_the_action() {
    let mut np = Notepad::new(None);
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    let reply = np.answer_box(Some(2));
    assert!(!reply.quit);
    assert!(np.dirty(), "still dirty");
    assert!(!np.pending.is_waiting());
}

#[test]
fn a_clean_document_exits_without_a_prompt() {
    let mut np = Notepad::new(None);
    assert!(!np.dirty());
    let reply = np.confirm_then(PendingAction::Quit);
    assert!(reply.quit, "a clean document quits immediately");
    assert!(np.children().is_empty(), "no prompt opens");
}

pub(crate) fn test_ctx() -> Ctx {
    Ctx::new(
        Theme::default(),
        tr().into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::Waker::noop(),
    )
    .with_size((568, 328))
}

#[test]
fn a_typed_path_into_a_missing_folder_shows_a_box_and_keeps_the_dialog() {
    let dir = std::env::temp_dir();
    for save in [false, true] {
        let mut np = Notepad::new(None);
        np.host.folder = Some(np.host.folders.id(&dir));
        let title = if save {
            np.saveas = Some(sample_savedlg());
            np.saveas_accept("reprise-no-such-dir/x.txt", &mut test_icons());
            assert!(np.saveas.is_some(), "Save As stays open");
            sample_savedlg().title().to_owned()
        } else {
            np.open = Some(sample_filedlg());
            np.open_accept("reprise-no-such-dir/x.txt", &mut test_icons());
            assert!(np.open.is_some(), "Open stays open");
            sample_filedlg().title().to_owned()
        };
        let msg = np
            .host
            .asking()
            .expect("a box over the dialog says the folder is missing");
        assert_eq!(msg.title, title);
        assert!(np.asks.is_empty(), "not one over the main window");
    }
}

fn test_icons() -> IconCache {
    IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]))
}

/// The dialogs' hosts past `FileDlg`'s own step, driven with what the dialog gave out.
impl Notepad {
    fn open_outcome(&mut self, out: FileEvent, icons: &mut IconCache) -> Reply {
        let Some(dlg) = self.open.as_mut() else {
            return Reply::none();
        };
        let driven = self.host.handle(dlg, out, icons);
        self.open_driven(driven)
    }

    fn saveas_outcome(&mut self, out: FileEvent, icons: &mut IconCache) -> Reply {
        let Some(dlg) = self.saveas.as_mut() else {
            return Reply::none();
        };
        let driven = self.host.handle(dlg, out, icons);
        self.saveas_driven(driven)
    }

    fn open_accept(&mut self, name: &str, icons: &mut IconCache) -> Reply {
        self.open_outcome(FileEvent::Accept(vec![name.into()]), icons)
    }

    fn saveas_accept(&mut self, name: &str, icons: &mut IconCache) -> Reply {
        self.saveas_outcome(FileEvent::Accept(vec![name.into()]), icons)
    }
}

/// A `FileDlg` in the state `open_outcome` expects to find one in mid-flow: unlisted (no test
/// here needs a listing) but otherwise exactly what `open_dialog` builds.
fn sample_filedlg() -> FileDlg {
    sample_dlg("Open", "Open", DlgMode::Open)
}

/// [`sample_filedlg`] for `saveas_outcome`, in Save mode as `saveas_dialog` builds it.
fn sample_savedlg() -> FileDlg {
    sample_dlg("Save As", "Save", DlgMode::Save)
}

fn sample_dlg(title: &str, accept_label: &str, mode: DlgMode) -> FileDlg {
    FileDlg::new(
        Fields {
            title: title.into(),
            accept_label: accept_label.into(),
            mode,
            multiple: false,
            filters: vec!["Text Documents (*.txt)".into(), "All Files (*.*)".into()],
        },
        places(),
    )
}

#[test]
fn a_large_caret_position_shows_whole_and_every_field_fits_at_100_percent() {
    use reprisekit::interface::Interface;
    let mut np = Notepad::new(None);
    np.status_bar = true;
    let mut ctx = test_ctx();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        ctx.theme = reprisekit::interfaces::theme_for(look);
        ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
        let (bar, r) = np.status(&ctx).expect("the status bar");
        let panels = statusbar::layout(&bar, r, ctx.theme.text);
        let at = tr!("status-position", line = "1234567", column = "12345");
        let room = panels[1].width - 2 * statusbar::TEXT_PAD;
        let px = ctx.theme.fonts.size_px;
        assert_eq!(ctx.text.ellipsize(&at, room, false, px), at, "{look:?}");
        let last = panels.last().expect("the zoom field");
        assert!(
            last.right() <= 568,
            "{look:?}: the zoom field ends at {}",
            last.right()
        );
        assert!(panels[0].width > 0, "{look:?}: the page field keeps room");
    }
}

#[test]
fn the_status_bar_shows_the_files_line_ends_and_encoding() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let shown = |name: &str, bytes: &[u8]| {
        let path = tmp.path().join(name);
        std::fs::write(&path, bytes).expect("write");
        let mut np = Notepad::new(Some(path));
        np.status_bar = true;
        let (bar, _) = np.status(&test_ctx()).expect("the status bar");
        let texts: Vec<String> = bar.panels.iter().map(|p| p.text.clone()).collect();
        (texts[2].clone(), texts[3].clone(), texts[4].clone())
    };
    let utf16: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain("a\r\nb".encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    assert_eq!(
        shown("crlf.txt", b"one\r\ntwo"),
        ("CRLF".into(), "UTF-8".into(), "100%".into())
    );
    assert_eq!(shown("utf16.txt", &utf16).0, "CRLF");
    assert_eq!(shown("utf16.txt", &utf16).1, "UTF-16 LE");
    assert_eq!(shown("cr.txt", b"one\rtwo").0, "CR");
    let latin1 = shown("latin1.txt", b"caf\xe9\n");
    assert_eq!(
        (latin1.0.as_str(), latin1.1.as_str()),
        ("LF", "Western (CP1252)")
    );
}

#[test]
fn a_crlf_file_is_saved_with_its_breaks() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("crlf.txt");
    std::fs::write(&path, "one\r\ntwo\r\n").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    assert_eq!(np.edit.text(), "one\ntwo\n", "the edit itself holds LF");
    assert!(np.save());
    assert_eq!(std::fs::read(&path).expect("read"), b"one\r\ntwo\r\n");

    let lf = tmp.path().join("lf.txt");
    std::fs::write(&lf, "one\ntwo\n").expect("write");
    let mut np = Notepad::new(Some(lf.clone()));
    assert!(np.save());
    assert_eq!(std::fs::read(&lf).expect("read"), b"one\ntwo\n");

    let mixed = tmp.path().join("mixed.txt");
    std::fs::write(&mixed, "one\r\ntwo\nthree").expect("write");
    let mut np = Notepad::new(Some(mixed.clone()));
    assert!(np.save());
    assert_eq!(
        std::fs::read(&mixed).expect("read"),
        b"one\r\ntwo\r\nthree",
        "a mixed file saves CRLF throughout"
    );
}

#[test]
fn bom_utf16_cp1252_and_cr_files_save_back_byte_for_byte() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let utf16le: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain(
            "h\u{e9}\r\n\u{1F600}"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        )
        .collect();
    let utf16be: Vec<u8> = [0xFE, 0xFF]
        .into_iter()
        .chain(
            "h\u{e9}\n\u{1F600}\n"
                .encode_utf16()
                .flat_map(u16::to_be_bytes),
        )
        .collect();
    let cases: [(&str, Vec<u8>, &str); 5] = [
        ("bom.txt", b"\xEF\xBB\xBFone\r\ntwo".to_vec(), "one\ntwo"),
        (
            "cp1252.txt",
            b"caf\xe9\r\n\x93\x80\x94".to_vec(),
            "caf\u{e9}\n\u{201C}\u{20AC}\u{201D}",
        ),
        ("le.txt", utf16le, "h\u{e9}\n\u{1F600}"),
        ("be.txt", utf16be, "h\u{e9}\n\u{1F600}\n"),
        ("cr.txt", b"one\rtwo\r".to_vec(), "one\ntwo\n"),
    ];
    for (name, bytes, edited) in cases {
        let path = tmp.path().join(name);
        std::fs::write(&path, &bytes).expect("write");
        let mut np = Notepad::new(Some(path.clone()));
        assert_eq!(np.edit.text(), edited, "{name} opens without its BOM");
        std::fs::write(&path, b"").expect("truncate");
        np.stamp = Stamp::of(&path);
        assert!(np.save(), "{name} saves");
        assert_eq!(std::fs::read(&path).expect("read"), bytes, "{name}");
    }
}

#[test]
fn save_as_writes_the_encoding_picked_and_the_document_keeps_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("plain.txt");
    std::fs::write(&path, "a\r\nb").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    np.saveas_dialog();
    let encoding = |np: &Notepad| {
        np.saveas
            .as_ref()
            .and_then(FileDlg::extra)
            .and_then(|f| f.combo_selected("encoding"))
    };
    assert_eq!(encoding(&np), Some(0), "Save As starts on UTF-8");
    let form = np
        .saveas
        .as_mut()
        .and_then(FileDlg::extra_mut)
        .expect("row");
    if let Some(Control::Combo(c)) = form.item_mut("encoding").map(|i| &mut i.control) {
        c.selected = 3;
    }
    let out = tmp.path().join("be.txt");
    np.saveas_write(out.clone());
    assert!(np.saveas.is_none(), "the save closed Save As");
    let want: Vec<u8> = [0xFE, 0xFF, 0, b'a', 0, b'\r', 0, b'\n', 0, b'b'].to_vec();
    assert_eq!(std::fs::read(&out).expect("read"), want);
    assert_eq!(
        std::fs::read(&path).expect("read"),
        b"a\r\nb",
        "the old file stays"
    );

    np.edit = MultiEdit::new("c");
    assert!(np.save());
    assert_eq!(
        std::fs::read(&out).expect("read"),
        [0xFE, 0xFF, 0, b'c'],
        "Save keeps UTF-16 BE"
    );
    np.saveas_dialog();
    assert_eq!(
        encoding(&np),
        Some(3),
        "Save As starts on the document's encoding"
    );
}

fn pick_encoding(dlg: Option<&mut FileDlg>, row: usize) {
    let form = dlg.and_then(FileDlg::extra_mut).expect("the Encoding row");
    if let Some(Control::Combo(c)) = form.item_mut("encoding").map(|i| &mut i.control) {
        c.selected = row;
    }
}

#[test]
fn open_reads_the_encoding_picked_and_starts_on_auto_detect() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    std::fs::write(dir.join("u.txt"), "caf\u{e9}").expect("write");
    let mut np = Notepad::new(None);
    np.open_dialog();
    let picked = |np: &Notepad| {
        (np.open.as_ref())
            .and_then(FileDlg::extra)
            .and_then(|f| f.combo_selected("encoding"))
    };
    assert_eq!(picked(&np), Some(0), "Open starts on Auto-Detect");
    np.host.folder = Some(np.host.folders.id(dir));
    np.open_accept("u.txt", &mut test_icons());
    assert_eq!(np.edit.text(), "caf\u{e9}");
    assert_eq!(np.format.encoding, Encoding::Utf8);

    np.open_dialog();
    np.host.folder = Some(np.host.folders.id(dir));
    let cp1252 = READ_AS.iter().position(|&(_, e)| e == Encoding::Cp1252);
    pick_encoding(np.open.as_mut(), 1 + cp1252.expect("a CP1252 row"));
    np.open_accept("u.txt", &mut test_icons());
    assert_eq!(np.edit.text(), "caf\u{c3}\u{a9}");
    assert_eq!(np.format.encoding, Encoding::Cp1252);
    assert!(np.save());
    assert_eq!(
        std::fs::read(dir.join("u.txt")).expect("read"),
        "caf\u{e9}".as_bytes(),
        "a save writes the bytes it read"
    );
}

#[test]
fn saving_a_cp1252_document_it_cannot_hold_asks_before_utf8_and_no_says_it_was_not_saved() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("l.txt");
    std::fs::write(&path, b"caf\xe9").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    assert_eq!(np.format.encoding, Encoding::Cp1252);
    np.edit = MultiEdit::new("\u{151}");
    np.edit.mark_unsaved();

    assert!(!np.save());
    assert!(matches!(np.asks.up(), Some((_, Ask::Unheld(None)))));
    np.answer_box(Some(1));
    assert_eq!(std::fs::read(&path).expect("read"), b"caf\xe9", "No");
    assert!(np.dirty());
    assert_eq!(np.format.encoding, Encoding::Cp1252);
    let (b, ask) = np.asks.up().expect("a box says the file was not saved");
    assert!(matches!(ask, Ask::Error));
    assert_eq!(b.fields.text, "l.txt was not saved.");
    np.answer_box(Some(0));

    np.confirm_then(PendingAction::Quit);
    np.answer_box(Some(0));
    assert!(matches!(np.asks.up(), Some((_, Ask::Unheld(None)))));
    assert!(
        np.pending.is_waiting(),
        "Exit waits on the encoding question"
    );
    let reply = np.answer_box(Some(0));
    assert!(reply.quit, "Yes saved and ran Exit");
    assert_eq!(std::fs::read(&path).expect("read"), "\u{151}".as_bytes());
    assert_eq!(np.format.encoding, Encoding::Utf8);
    assert!(!np.dirty());
}

#[test]
fn no_to_utf8_during_exit_says_the_file_was_not_saved_and_stays_open() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("l.txt");
    std::fs::write(&path, b"caf\xe9").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    np.edit = MultiEdit::new("\u{151}");
    np.edit.mark_unsaved();

    np.confirm_then(PendingAction::Quit);
    np.answer_box(Some(0));
    assert!(matches!(np.asks.up(), Some((_, Ask::Unheld(None)))));
    let reply = np.answer_box(Some(1));
    assert!(!reply.quit);
    assert!(!np.pending.is_waiting(), "Exit is dropped");
    assert_eq!(
        np.asks.up().map(|(b, _)| b.fields.text.as_str()),
        Some("l.txt was not saved.")
    );
    assert!(np.dirty());
}

#[test]
fn save_as_cp1252_that_cannot_hold_the_text_asks_over_save_as() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("\u{151}");
    np.saveas_dialog();
    let cp1252 = ENCODINGS
        .iter()
        .position(|&(_, e, _)| e == Encoding::Cp1252);
    pick_encoding(np.saveas.as_mut(), cp1252.expect("a CP1252 row"));
    let out = tmp.path().join("out.txt");
    np.saveas_write(out.clone());
    assert!(matches!(np.asks.up(), Some((_, Ask::Unheld(Some(_))))));
    assert_eq!(np.parent(box_win(&np)), Some(SAVEAS));
    np.answer_box(Some(1));
    assert!(np.saveas.is_some(), "No goes back to Save As");
    assert!(!out.exists());

    np.saveas_write(out.clone());
    np.answer_box(Some(0));
    assert!(np.saveas.is_none());
    assert_eq!(std::fs::read(&out).expect("read"), "\u{151}".as_bytes());
    assert_eq!(np.format.encoding, Encoding::Utf8);
}

/// Yes on the save prompt with a path that cannot be written raises the error box and forgets
/// the action, so Exit does not sit armed.
#[test]
fn failed_save_on_the_prompt_raises_the_box_and_drops_the_action() {
    let mut np = Notepad::new(None);
    np.path = Some(std::env::temp_dir().join("reprise-no-such-dir/x.txt"));
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    let reply = np.answer_box(Some(0));
    assert!(!reply.quit);
    assert!(!np.pending.is_waiting());
    assert!(np.dirty());
    assert!(
        np.asks
            .up()
            .is_some_and(|(b, _)| b.fields.text.starts_with("Cannot create the "))
    );
    assert_eq!(
        np.children().last().expect("the box").id,
        np.asks.win().expect("the box")
    );
}

#[test]
fn a_file_that_does_not_decode_opens_as_an_untitled_copy() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let bad = dir.join("bad.txt");
    std::fs::write(&bad, b"\xEF\xBB\xBFcaf\xe9").expect("write");
    let mut np = Notepad::new(Some(bad.clone()));
    assert_eq!(np.path, None);
    assert_eq!(np.edit.text(), "");
    let win = box_win(&np);
    assert!(matches!(np.asks.up(), Some((_, Ask::Lossy(..)))));
    let enter = KeyInput {
        sym: keysym::RETURN,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: None,
    };
    let mut ctx = test_ctx();
    np.event(win, Event::Key(enter), &mut ctx);
    assert!(np.asks.is_empty(), "Yes closed the prompt");
    assert_eq!(np.edit.text(), "caf\u{fffd}");
    assert_eq!(np.path, None);
    assert_eq!(std::fs::read(&bad).expect("read"), b"\xEF\xBB\xBFcaf\xe9");

    let missing = dir.join("missing.txt");
    let np = Notepad::new(Some(missing.clone()));
    assert_eq!(np.path, Some(missing));
}

/// A paste is answered whenever the clipboard's owner writes it, so it can land while the box
/// over the main window is up.
#[test]
fn a_paste_landing_under_the_open_dialog_asks_to_save_before_the_pick_replaces_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let picked = dir.join("picked.txt");
    std::fs::write(&picked, "picked").expect("write");
    let mut np = Notepad::new(None);
    np.open_dialog();
    np.host.folder = Some(np.host.folders.id(dir));
    let mut ctx = test_ctx();
    np.event(MAIN, Event::Pasted("pasted".into()), &mut ctx);

    np.open_accept("picked.txt", &mut test_icons());
    assert_eq!(np.edit.text(), "pasted", "the pick leaves the pasted text");
    assert!(matches!(np.asks.up(), Some((_, Ask::SaveChanges(_)))));

    np.answer_box(Some(1));
    assert_eq!(np.edit.text(), "picked", "Don't Save opens the pick");
    assert_eq!(np.path.as_deref(), Some(picked.as_path()));
}

/// Unsaved "mine" with Save changes up: a paste lands under the box and No is answered. The No
/// covers only the text the box was asked over, so the pasted text stays unsaved and the box asks
/// again. Returns the No's reply.
pub(crate) fn paste_under_savechanges_then_no(np: &mut Notepad) -> Reply {
    assert!(matches!(np.asks.up(), Some((_, Ask::SaveChanges(_)))));
    np.event(MAIN, Event::Pasted("pasted".into()), &mut test_ctx());
    let reply = np.answer_box(Some(1));
    assert!(np.edit.text().contains("pasted"), "the paste stays");
    assert!(np.edit.text().contains("mine"));
    assert!(np.dirty(), "the text stays unsaved");
    assert!(
        matches!(np.asks.up(), Some((_, Ask::SaveChanges(_)))),
        "Save changes asks again"
    );
    reply
}

/// A Notepad holding "mine", not saved.
pub(crate) fn unsaved_mine() -> Notepad {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("mine");
    np.edit.mark_unsaved();
    np
}

#[test]
fn a_paste_under_save_changes_for_new_survives_no_and_the_next_no_clears_it() {
    let mut np = unsaved_mine();
    np.command(title::FILE, row::NEW, &test_ctx());
    paste_under_savechanges_then_no(&mut np);
    np.answer_box(Some(1));
    assert_eq!(np.edit.text(), "", "the second No starts the new text");
    assert!(!np.dirty());
}

#[test]
fn a_paste_under_save_changes_for_open_survives_no_and_open_waits() {
    let mut np = unsaved_mine();
    np.command(title::FILE, row::OPEN, &test_ctx());
    paste_under_savechanges_then_no(&mut np);
    assert!(np.open.is_none(), "Open waits for the answer");
    np.answer_box(Some(1));
    assert!(np.open.is_some(), "the second No opens it");
}

#[test]
fn a_recent_file_in_the_file_menu_opens_above_exit() {
    let dir = tempfile::tempdir().unwrap();
    let letter = dir.path().join("letter.txt");
    std::fs::write(&letter, "Dear Sir").unwrap();
    let mut np = Notepad::new(None);
    np.recent = Recent::at(DESKTOP, Some(dir.path().join("recently-used.xbel")));
    np.recent.record(&letter);
    np.recent.settle();
    np.sync_menus();
    assert_eq!(
        label_of(&np.bar.menus[title::FILE][row::RECENT]),
        "1 letter.txt"
    );
    let exit = np.menu_files.exit_row();
    assert_eq!(label_of(&np.bar.menus[title::FILE][exit]), "Exit");
    np.command(title::FILE, row::RECENT, &test_ctx());
    assert_eq!(np.edit.text(), "Dear Sir");
}

#[test]
fn a_paste_under_save_changes_for_exit_survives_no_and_exit_waits() {
    let mut np = unsaved_mine();
    np.command(title::FILE, np.menu_files.exit_row(), &test_ctx());
    assert!(!paste_under_savechanges_then_no(&mut np).quit, "Exit waits");
    assert!(np.answer_box(Some(1)).quit, "the second No exits");
}

#[test]
fn a_log_off_is_told_which_text_is_unsaved_and_whether_notepad_keeps_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = unsaved_mine();
    np.rescue_dir = Some(tmp.path().join("recovery"));
    assert_eq!(np.holds_log_off().unwrap(), "Not saved: \"mine\"");
    np.rescue();
    assert_eq!(np.holds_log_off().unwrap(), "Kept by Notepad: \"mine\"");
    np.edit.select_all();
    np.edit
        .paste("\n  \nA shopping list with a lot of things on it\n");
    assert_eq!(
        np.holds_log_off().unwrap(),
        "Not saved: \"A shopping list with a lot o...\"",
        "a text the recovery file does not have yet is not kept"
    );
    np.edit.select_all();
    np.edit.paste("\n");
    assert_eq!(np.holds_log_off().unwrap(), "The text has unsaved changes");
    np.path = Some("/home/u/Letters/todo.txt".into());
    assert_eq!(np.holds_log_off().unwrap(), "Not saved: changes in Letters");
    let saved = Notepad::new(None);
    assert_eq!(saved.holds_log_off(), None, "nothing unsaved holds nothing");
}

/// A session end closes the window, and the text a No leaves unsaved is what a kill rescues.
#[test]
fn a_paste_under_save_changes_at_a_session_end_survives_no_into_the_recovery_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let mut np = unsaved_mine();
    np.rescue_dir = Some(dir.clone());
    np.event(MAIN, Event::CloseRequest, &mut test_ctx());
    assert!(
        !paste_under_savechanges_then_no(&mut np).quit,
        "the close waits"
    );
    np.event(MAIN, Event::Resized, &mut test_ctx());
    assert!(
        np.unsaved.lock().unwrap().is_some(),
        "the log off asks to save"
    );
    np.rescue();
    let kept = recovered_in(&dir);
    assert_eq!(kept.len(), 1, "a kill leaves a recovery file");
    let text = std::fs::read_to_string(&kept[0]).expect("read");
    assert!(text.contains("pasted"), "it holds the paste: {text:?}");
}

/// A Notepad showing "old", recovered into `dir/recovery` and not saved.
fn recovered_old(dir: &Path) -> (Notepad, PathBuf) {
    let kept =
        write_recovery(&dir.join("recovery"), 1, "a", &["old"], Format::default()).expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.join("recovery"));
    np.edit = MultiEdit::new("old");
    np.edit.mark_unsaved();
    np.rescued = Some(Claim::unlocked(&kept));
    (np, kept)
}

/// [`recovered_old`] with Open asked for and No answered: the Open dialog is up on `dir`.
fn no_then_open(dir: &Path) -> (Notepad, PathBuf) {
    let (mut np, kept) = recovered_old(dir);
    np.confirm_then(PendingAction::Open);
    assert!(matches!(np.asks.up(), Some((_, Ask::SaveChanges(_)))));
    np.answer_box(Some(1));
    assert!(np.open.is_some(), "No opens the Open dialog");
    np.host.folder = Some(np.host.folders.id(dir));
    (np, kept)
}

/// The text No gave up for Open is still unsaved, with its recovery file.
fn kept_unsaved(np: &Notepad, kept: &Path) {
    assert_eq!(np.edit.text(), "old");
    assert!(np.dirty(), "the text stays unsaved");
    assert_eq!(np.rescued.as_ref().map(Claim::path), Some(kept));
    assert!(kept.exists(), "its recovery file stays");
}

#[test]
fn cancel_in_open_after_no_keeps_the_text_unsaved_and_a_close_asks_again() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (mut np, kept) = no_then_open(tmp.path());
    np.open_outcome(FileEvent::Cancel, &mut test_icons());
    assert!(np.open.is_none());
    kept_unsaved(&np, &kept);
    let reply = np.event(MAIN, Event::CloseRequest, &mut test_ctx());
    assert!(!reply.quit, "the close asks first");
    assert!(matches!(np.asks.up(), Some((_, Ask::SaveChanges(_)))));
}

#[test]
fn a_pick_in_open_after_no_opens_without_asking_unless_a_paste_came_after() {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("picked.txt"), "picked").expect("write");
    let (mut np, kept) = no_then_open(tmp.path());
    np.open_accept("picked.txt", &mut test_icons());
    assert!(np.asks.is_empty(), "nothing asks again");
    assert_eq!(np.edit.text(), "picked");
    assert!(!np.dirty());
    assert!(!kept.exists(), "the discarded text's recovery file goes");

    let (mut np, _) = no_then_open(tmp.path());
    np.event(MAIN, Event::Pasted("pasted".into()), &mut test_ctx());
    np.open_accept("picked.txt", &mut test_icons());
    assert!(matches!(np.asks.up(), Some((_, Ask::SaveChanges(_)))));
    assert!(np.edit.text().contains("pasted"));
}

/// A pick that fails leaves Open up with the No still standing for the next pick.
#[test]
fn a_pick_after_no_that_fails_keeps_the_text_and_the_next_pick_asks_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("bad.txt"), b"\xEF\xBB\xBFcaf\xe9").expect("write");
    std::fs::write(tmp.path().join("picked.txt"), "picked").expect("write");
    let (mut np, kept) = no_then_open(tmp.path());
    np.open_accept("bad.txt", &mut test_icons());
    assert!(matches!(np.asks.up(), Some((_, Ask::Lossy(..)))));
    kept_unsaved(&np, &kept);
    np.answer_box(Some(1));
    assert!(np.open.is_some(), "Open stays up for another pick");
    kept_unsaved(&np, &kept);

    np.open_accept("picked.txt", &mut test_icons());
    assert!(np.asks.is_empty(), "nothing asks again");
    assert_eq!(np.edit.text(), "picked");
    assert!(!kept.exists());

    let (mut np, kept) = no_then_open(tmp.path());
    np.open_accept("bad.txt", &mut test_icons());
    np.answer_box(Some(0));
    assert!(np.asks.is_empty(), "Yes to the copy asks nothing again");
    assert_eq!(np.edit.text(), "caf\u{fffd}");
    assert!(!kept.exists());
}

#[test]
fn a_dropped_file_that_fails_after_no_keeps_the_text_and_yes_to_its_copy_asks_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (mut np, kept) = recovered_old(tmp.path());
    np.confirm_then(PendingAction::OpenFile(tmp.path().to_path_buf()));
    np.answer_box(Some(1));
    assert!(
        matches!(np.asks.up(), Some((_, Ask::Error))),
        "the open failed"
    );
    kept_unsaved(&np, &kept);

    let bad = tmp.path().join("bad.txt");
    std::fs::write(&bad, b"\xEF\xBB\xBFcaf\xe9").expect("write");
    np.answer_box(Some(0));
    np.confirm_then(PendingAction::OpenFile(bad));
    np.answer_box(Some(1));
    assert!(matches!(np.asks.up(), Some((_, Ask::Lossy(..)))));
    kept_unsaved(&np, &kept);
    np.answer_box(Some(0));
    assert!(np.asks.is_empty(), "Yes to the copy asks nothing again");
    assert_eq!(np.edit.text(), "caf\u{fffd}");
    assert!(!kept.exists());
}

/// The recovery file stays out of the way of an open after No until a file shows, so it can be
/// the file picked.
#[test]
fn picking_the_recovery_file_after_no_keeps_it_on_disk() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (mut np, kept) = no_then_open(tmp.path());
    np.host.folder = Some(np.host.folders.id(kept.parent().expect("dir")));
    let name = kept
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    np.open_accept(&name, &mut test_icons());
    assert_eq!(np.path.as_deref(), Some(kept.as_path()));
    assert_eq!(np.edit.text(), "old");
    assert_eq!(np.rescued, None);
    assert!(kept.exists(), "the file shown stays");
}

#[test]
fn cancel_on_the_opening_box_after_no_keeps_the_text_and_the_next_pick_asks_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("picked.txt"), "picked").expect("write");
    let (mut np, kept) = no_then_open(tmp.path());
    let (go, gate) = std::sync::mpsc::channel::<()>();
    np.open_gate = Some(gate);
    np.open_accept("picked.txt", &mut test_icons());
    assert!(matches!(np.asks.up(), Some((_, Ask::Opening))));
    np.answer_box(Some(0));
    drop(go);
    assert!(np.open.is_some(), "Open stays up for another pick");
    kept_unsaved(&np, &kept);

    np.open_accept("picked.txt", &mut test_icons());
    assert!(np.asks.is_empty(), "nothing asks again");
    assert_eq!(np.edit.text(), "picked");
    assert!(!kept.exists());
}

#[test]
fn a_large_file_whose_first_page_fails_after_no_keeps_the_text() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let big = tmp.path().join("big.log");
    let f = std::fs::File::create(&big).expect("create");
    f.set_len(crate::document::MAX_OPEN_BYTES + 1)
        .expect("grow");
    let (mut np, kept) = no_then_open(tmp.path());
    let no = np.discarding.take();
    assert!(no.is_some(), "No stands while Open is up");
    let p = crate::paged::Paged::open(&big, None, crate::paged::PAGE_BYTES).expect("paged");
    let first = Err(std::io::Error::other("the disk went away"));
    let read = crate::opening::Read::Paged(Box::new(p), first);
    np.land(big, (Ok(read), None), no);
    assert!(np.paged.is_none());
    kept_unsaved(&np, &kept);
    assert!(
        np.discarding.is_some(),
        "Open keeps the No for its next pick"
    );
}

#[test]
fn a_paste_landing_under_the_untitled_copy_question_asks_to_save_before_yes_replaces_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    std::fs::write(dir.join("bad.txt"), b"\xEF\xBB\xBFcaf\xe9").expect("write");
    let mut np = Notepad::new(None);
    np.open_dialog();
    np.host.folder = Some(np.host.folders.id(dir));
    np.open_accept("bad.txt", &mut test_icons());
    let win = box_win(&np);
    assert!(matches!(np.asks.up(), Some((_, Ask::Lossy(..)))));
    let mut ctx = test_ctx();
    np.event(MAIN, Event::Pasted("pasted".into()), &mut ctx);

    let enter = KeyInput {
        sym: keysym::RETURN,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: None,
    };
    np.event(win, Event::Key(enter), &mut ctx);
    assert_eq!(np.edit.text(), "pasted", "Yes leaves the pasted text");
    assert!(matches!(np.asks.up(), Some((_, Ask::SaveChanges(_)))));
    assert!(np.open.is_none(), "Open is not left up beside the prompt");

    np.answer_box(Some(1));
    assert_eq!(np.edit.text(), "caf\u{fffd}", "Don't Save shows the copy");
    assert_eq!(np.path, None);
}

#[test]
fn a_device_or_folder_on_the_command_line_raises_the_box() {
    for p in ["/dev/zero", "/"] {
        let np = Notepad::new(Some(PathBuf::from(p)));
        assert_eq!(np.path, None);
        assert_eq!(np.edit.text(), "");
        let text = &np.asks.up().expect("the box").0.fields.text;
        assert_eq!(text, &format!("Cannot open {p}.\nIt is not a file."));
    }
}

#[test]
fn a_draw_failure_raises_the_box_with_the_systems_error() {
    let mut np = Notepad::new(None);
    np.draw_failed("Too many open files");
    assert_eq!(
        np.asks.up().expect("the box").0.fields.text,
        "Notepad cannot draw its window: Too many open files.\nClose some programs and try again."
    );
}

/// Types `name` into the dialog `win`'s File name field and presses Enter.
fn accept_typed(np: &mut Notepad, win: WinId, name: &str, ctx: &mut Ctx) {
    for ch in name.chars() {
        let utf8 = ch.to_string();
        let k = KeyInput {
            sym: ch as u32,
            utf8: Some(utf8.clone()),
            mods: repriseapp::Mods::default(),
            edit: reprisekit::textedit::key_for(ch as u32, false, false, Some(&utf8)),
        };
        np.event(win, Event::Key(k), ctx);
    }
    np.event(win, key(keysym::RETURN), ctx);
}

/// A name the Open dialog finds missing gets the dialog's own box; one Notepad then fails to
/// read raises Notepad's box over the dialog, which stays up with the document untouched and
/// has the keyboard back once the box closes.
#[test]
fn a_failed_open_from_the_dialog_raises_the_box_over_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let missing = tmp.path().join("missing.txt");
    let mut np = Notepad::new(None);
    let mut ctx = test_ctx();
    np.open_dialog();
    accept_typed(&mut np, OPEN, &missing.display().to_string(), &mut ctx);
    assert!(np.open.is_some(), "the dialog stays up");
    assert_eq!(
        np.host.asking().expect("the dialog's box").fields.text,
        reprisefs::dialogops::not_found_text(&missing)
    );
    assert!(np.asks.is_empty(), "Notepad never tried to read it");

    let mut np = Notepad::new(None);
    np.open_dialog();
    // Past NAME_MAX, so the dialog cannot tell whether it is there and Notepad says why.
    let long = tmp.path().join(format!("{}.txt", "n".repeat(300)));
    accept_typed(&mut np, OPEN, &long.display().to_string(), &mut ctx);
    assert!(np.open.is_some(), "the dialog stays up");
    assert_eq!(np.path, None);
    assert!(matches!(np.asks.up(), Some((_, Ask::Error))));
    let win = box_win(&np);
    assert_eq!(np.parent(win), Some(OPEN), "the box covers Open");
    np.event(win, key(keysym::RETURN), &mut ctx);
    assert!(np.asks.is_empty());
    assert!(np.open.is_some(), "OK goes back to Open");
}

/// A Save As write that fails raises its box over Save As, also when it follows Yes on the
/// overwrite question.
#[test]
fn a_failed_save_from_save_as_raises_the_box_over_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = Notepad::new(None);
    let mut ctx = test_ctx();
    np.edit = MultiEdit::new("new");
    np.saveas_dialog();
    // /proc takes no new files, so the write fails as root too.
    accept_typed(&mut np, SAVEAS, "/proc/notes.txt", &mut ctx);
    assert!(np.saveas.is_some(), "Save As stays up");
    assert!(matches!(np.asks.up(), Some((_, Ask::Error))));
    let win = box_win(&np);
    assert_eq!(np.parent(win), Some(SAVEAS), "a write that failed");
    np.event(win, key(keysym::RETURN), &mut ctx);
    assert!(np.asks.is_empty());

    let sub = tmp.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let taken = sub.join("taken.txt");
    std::fs::write(&taken, "old").expect("write");
    np.saveas_dialog();
    accept_typed(&mut np, SAVEAS, &taken.display().to_string(), &mut ctx);
    assert_eq!(overwriting(&np), Some(taken.as_path()));
    std::fs::remove_dir_all(&sub).expect("the folder goes, so Yes cannot write");
    let win = box_win(&np);
    np.event(win, key(keysym::TAB), &mut ctx);
    np.event(win, key(keysym::RETURN), &mut ctx);
    assert!(
        matches!(np.asks.up(), Some((_, Ask::Error))),
        "Tab, Enter: Yes failed"
    );
    assert_eq!(np.parent(box_win(&np)), Some(SAVEAS), "Yes that failed");
    assert!(np.saveas.is_some());
}

#[test]
fn a_listed_subdirectory_carries_a_resolvable_id() {
    let mut np = Notepad::new(None);
    let dir = std::env::temp_dir();
    let real = np.host.folders.id(&dir);
    assert_eq!(np.host.folders.path(real), Some(dir.as_path()));
    let child = np.host.folders.id(&dir.join("child"));
    assert_ne!(child, real, "a second path gets a handle of its own");
    assert_eq!(
        np.host.folders.path(child),
        Some(dir.join("child").as_path())
    );
}

/// File > Save on a never-saved document opens Save As.
#[test]
fn save_on_an_untitled_document_opens_save_as() {
    let ctx = test_ctx();
    let mut np = Notepad::new(None);
    assert!(np.path.is_none());
    np.command(title::FILE, row::SAVE, &ctx);
    assert!(np.saveas.is_some(), "Save As opened");
}

#[test]
fn ctrl_shift_s_opens_save_as_and_ctrl_s_saves_over_the_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("note.txt");
    std::fs::write(&path, "one\n").expect("write");
    let mut ctx = test_ctx();
    let mut np = Notepad::new(Some(path.clone()));
    np.event(MAIN, Event::Focus(true), &mut ctx);
    np.event(MAIN, Event::Pasted("two ".into()), &mut ctx);
    let ctrl = |sym, shift| {
        Event::Key(KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl: true,
                shift,
                alt: false,
            },
            edit: None,
        })
    };
    np.event(MAIN, ctrl(0x53, true), &mut ctx);
    assert!(np.saveas.is_some(), "Ctrl+Shift+S opens Save As");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "one\n");
    assert!(np.dirty());
    let MenuItem::Entry { shortcut, .. } = &np.bar.menus[title::FILE][row::SAVE_AS] else {
        panic!("Save As is a row");
    };
    assert_eq!(shortcut.as_deref(), Some("Ctrl+Shift+S"));

    np.saveas = None;
    np.event(MAIN, ctrl(0x73, false), &mut ctx);
    assert!(np.saveas.is_none(), "Ctrl+S opens no dialog");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        np.edit.text()
    );
    assert!(!np.dirty());
}

#[test]
fn save_as_starts_on_the_documents_name_or_untitled() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let named = |name: &str| {
        let mut np = Notepad::new(None);
        np.path = Some(tmp.path().join(name));
        np.saveas_dialog();
        let dlg = np.saveas.expect("Save As");
        (dlg.file_name().to_string(), dlg.filter())
    };
    assert_eq!(named("utf16le-bom.txt"), ("utf16le-bom.txt".into(), 0));
    assert_eq!(
        named("README"),
        ("README".into(), 1),
        "a name without an extension picks All Files"
    );
    let mut np = Notepad::new(None);
    np.saveas_dialog();
    assert_eq!(np.saveas.expect("Save As").file_name(), "Untitled.txt");
}

#[test]
fn the_handle_table_resolves_folder_ids() {
    let mut np = Notepad::new(None);
    let home = std::env::temp_dir();
    let id = np.host.folders.id(&home);
    assert_eq!(np.host.folders.path(id), Some(home.as_path()));
    assert_eq!(
        np.host.folders.id(&home),
        id,
        "the same path gets the same handle"
    );
}

/// Opening the dialog declares the child window.
#[test]
fn open_declares_its_child_window() {
    let mut np = Notepad::new(None);
    assert!(np.children().is_empty());
    np.open = Some(sample_filedlg());
    let kids = np.children();
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0].id, OPEN);
    assert_eq!(kids[0].size, reprisekit::controls::filedlg::CLIENT);
}

#[test]
fn save_as_writes_adopts_the_path_and_runs_the_pending_action() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("hello");
    np.edit.mark_unsaved();
    np.pending = Pending::waiting(PendingAction::Quit);
    np.saveas = Some(sample_savedlg());
    let id = np.host.folders.id(dir);
    np.host.folder = Some(id);
    let reply = np.saveas_outcome(
        reprisekit::controls::filedlg::Event::Accept(vec!["out.txt".into()]),
        &mut test_icons(),
    );
    let written = dir.join("out.txt");
    assert_eq!(std::fs::read_to_string(&written).expect("written"), "hello");
    assert_eq!(np.path.as_deref(), Some(written.as_path()));
    assert!(!np.dirty());
    assert!(reply.quit, "the pending quit runs once the save succeeds");
}

#[test]
fn save_as_adds_the_text_types_extension_unless_all_files_or_quoted() {
    let saved = |filter: usize, field: &str| {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path();
        let mut np = Notepad::new(None);
        np.edit = MultiEdit::new("hello");
        np.saveas_dialog();
        let dlg = np.saveas.as_mut().expect("Save As");
        dlg.set_filter(filter);
        dlg.type_file_name(field);
        let id = np.host.folders.id(dir);
        np.host.folder = Some(id);
        np.saveas_accept("hc-notes", &mut test_icons());
        let path = np.path.expect("saved");
        assert!(path.exists());
        path.strip_prefix(dir).expect("in the folder").to_path_buf()
    };
    assert_eq!(saved(0, "hc-notes"), Path::new("hc-notes.txt"));
    assert_eq!(
        saved(1, "hc-notes"),
        Path::new("hc-notes"),
        "All Files adds nothing"
    );
    assert_eq!(
        saved(0, "\"hc-notes\""),
        Path::new("hc-notes"),
        "a quoted name is kept as typed"
    );
}

#[test]
fn save_as_onto_an_existing_file_asks_before_replacing() {
    let dir = std::env::temp_dir();
    let taken = dir.join(format!("reprise-replace-{}.txt", std::process::id()));
    std::fs::write(&taken, "old").expect("write");
    let name = taken.file_name().unwrap().to_string_lossy().into_owned();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("new");
    np.edit.mark_unsaved();
    np.saveas = Some(sample_savedlg());
    let id = np.host.folders.id(&dir);
    np.host.folder = Some(id);
    np.saveas_outcome(
        reprisekit::controls::filedlg::Event::Accept(vec![name.clone()]),
        &mut test_icons(),
    );
    assert_eq!(overwriting(&np), Some(taken.as_path()));
    assert_eq!(
        std::fs::read_to_string(&taken).unwrap(),
        "old",
        "nothing written yet"
    );
    assert!(np.saveas.is_some(), "Save As stays open behind the prompt");
    box_win(&np);
    let f = &np.asks.up().unwrap().0.fields;
    assert_eq!(f.buttons, ["&Yes", "&No"]);
    assert_eq!(f.default, 1, "defaults to No");

    np.answer_box(Some(1));
    assert!(np.asks.is_empty());
    assert_eq!(std::fs::read_to_string(&taken).unwrap(), "old");
    assert!(np.saveas.is_some());

    np.saveas_outcome(
        reprisekit::controls::filedlg::Event::Accept(vec![name]),
        &mut test_icons(),
    );
    np.answer_box(Some(0));
    assert_eq!(std::fs::read_to_string(&taken).unwrap(), "new");
    assert_eq!(np.path.as_deref(), Some(taken.as_path()));
    assert!(np.asks.is_empty());
    assert!(np.saveas.is_none());
    let _ = std::fs::remove_file(&taken);
}

#[test]
fn an_arrow_moves_the_replace_prompt_s_focus_and_enter_presses_it() {
    let dir = std::env::temp_dir();
    let taken = dir.join(format!("reprise-replace-keys-{}.txt", std::process::id()));
    std::fs::write(&taken, "old").expect("write");
    let name = taken.file_name().unwrap().to_string_lossy().into_owned();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("new");
    np.saveas = Some(sample_savedlg());
    let id = np.host.folders.id(&dir);
    np.host.folder = Some(id);
    np.saveas_outcome(
        reprisekit::controls::filedlg::Event::Accept(vec![name]),
        &mut test_icons(),
    );
    let key = |sym, edit| {
        Event::Key(KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit,
        })
    };
    let left = || {
        Some(EditKey::Left {
            select: false,
            word: false,
        })
    };
    let mut ctx = test_ctx();
    let win = box_win(&np);
    np.event(win, key(keysym::LEFT, left()), &mut ctx);
    assert_eq!(focus(&np), 0, "Left moves from No to Yes");
    np.event(win, key(keysym::LEFT, left()), &mut ctx);
    assert_eq!(focus(&np), 0, "Left stops at Yes");
    np.event(win, key(keysym::RETURN, None), &mut ctx);
    assert!(np.asks.is_empty(), "Enter closed the prompt");
    assert_eq!(
        std::fs::read_to_string(&taken).unwrap(),
        "new",
        "Enter on Yes wrote over the file"
    );
    let _ = std::fs::remove_file(&taken);
}

#[test]
fn y_and_n_answer_the_replace_prompt_bare_or_with_alt() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let taken = tmp.path().join("taken.txt");
    let mut ctx = test_ctx();
    let letter = |ch: char, alt| {
        let utf8 = ch.to_string();
        Event::Key(KeyInput {
            sym: ch as u32,
            utf8: Some(utf8.clone()),
            mods: repriseapp::Mods {
                alt,
                ..Default::default()
            },
            edit: reprisekit::textedit::key_for(ch as u32, false, false, Some(&utf8)),
        })
    };
    for (ch, alt, replaced) in [
        ('n', false, false),
        ('y', false, true),
        ('y', true, true),
        ('n', true, false),
    ] {
        std::fs::write(&taken, "old").expect("write");
        let mut np = Notepad::new(None);
        np.edit = MultiEdit::new("new");
        np.saveas = Some(sample_savedlg());
        np.host.folder = Some(np.host.folders.id(tmp.path()));
        np.saveas_accept("taken.txt", &mut test_icons());
        assert_eq!(overwriting(&np), Some(taken.as_path()));
        assert_eq!(focus(&np), 1, "No has the focus");
        np.event(box_win(&np), letter(ch, alt), &mut ctx);
        assert!(np.asks.is_empty(), "{ch} (Alt {alt}) answers the prompt");
        assert_eq!(
            std::fs::read_to_string(&taken).unwrap(),
            if replaced { "new" } else { "old" },
            "{ch} (Alt {alt})"
        );
        assert_eq!(np.saveas.is_some(), !replaced, "{ch} (Alt {alt}): Save As");
    }
}

#[test]
fn save_as_onto_a_dangling_symlink_asks_before_replacing() {
    let dir = std::env::temp_dir();
    let link = dir.join(format!("reprise-dangling-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(dir.join("reprise-no-such-target"), &link).expect("symlink");
    let name = link.file_name().unwrap().to_string_lossy().into_owned();
    let mut np = Notepad::new(None);
    np.saveas = Some(sample_savedlg());
    np.host.folder = Some(np.host.folders.id(&dir));
    np.saveas_outcome(
        reprisekit::controls::filedlg::Event::Accept(vec![name]),
        &mut test_icons(),
    );
    assert_eq!(overwriting(&np), Some(link.as_path()));
    let _ = std::fs::remove_file(&link);
}

#[test]
fn open_replaces_the_buffer() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let p = dir.join("reprise-open-test.txt");
    std::fs::write(&p, "loaded").expect("write");
    let mut np = Notepad::new(None);
    np.open = Some(sample_filedlg());
    let id = np.host.folders.id(dir);
    np.host.folder = Some(id);
    np.open_outcome(
        reprisekit::controls::filedlg::Event::Accept(vec!["reprise-open-test.txt".into()]),
        &mut test_icons(),
    );
    assert_eq!(np.edit.text(), "loaded");
    assert_eq!(np.path.as_deref(), Some(p.as_path()));
    assert!(!np.dirty());
}

#[test]
fn cancelling_save_as_abandons_the_pending_quit() {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("hello");
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    assert!(
        matches!(np.asks.up(), Some((_, Ask::SaveChanges(_)))),
        "the save prompt opened first"
    );
    let reply = np.answer_box(Some(0));
    assert!(np.saveas.is_some(), "an untitled document opens Save As");
    assert!(np.pending.is_waiting(), "still pending, waiting on Save As");
    assert!(!reply.quit);
    let reply = np.saveas_outcome(
        reprisekit::controls::filedlg::Event::Cancel,
        &mut test_icons(),
    );
    assert!(np.saveas.is_none());
    assert!(
        !np.pending.is_waiting(),
        "cancelling abandons the pending quit"
    );
    assert!(!reply.quit);
}

#[test]
fn entering_a_listed_subfolder_lists_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let sub = dir.join("Sub");
    std::fs::create_dir_all(&sub).expect("mkdir");
    std::fs::write(sub.join("inside.txt"), "from the subfolder").expect("write");

    let mut np = Notepad::new(None);
    np.path = Some(dir.join("placeholder.txt"));
    np.open_dialog();
    let mut ctx = test_ctx();
    np.open_event(Event::Blink, &mut ctx);
    let parent_id = np.host.folder.expect("start_dir was listed");
    let sub_id = np.host.folders.id(&sub);
    assert_ne!(sub_id, parent_id);

    let enter = KeyInput {
        sym: keysym::RETURN,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: None,
    };
    np.open_event(Event::Key(enter.clone()), &mut ctx);
    assert_eq!(
        np.open.as_ref().expect("still open").folder(),
        Some(sub_id),
        "the dialog now believes it is listing the subfolder"
    );

    np.open_event(Event::Key(enter), &mut ctx);
    assert_eq!(np.edit.text(), "from the subfolder");
    assert_eq!(np.path.as_deref(), Some(sub.join("inside.txt").as_path()));
}

fn key(sym: u32) -> Event {
    Event::Key(KeyInput {
        sym,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: None,
    })
}

#[test]
fn the_file_type_filters_open_and_save_as() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    std::fs::create_dir(dir.join("Sub")).expect("mkdir");
    for f in ["a.txt", "bash", "b.conf"] {
        std::fs::write(dir.join(f), "").expect("write");
    }
    for save in [false, true] {
        let mut np = Notepad::new(None);
        np.path = Some(dir.join("a.txt"));
        let mut ctx = test_ctx();
        let mut send = |np: &mut Notepad, ev: Event| {
            if save {
                np.saveas_event(ev, &mut ctx);
            } else {
                np.open_event(ev, &mut ctx);
            }
        };
        if save {
            np.saveas_dialog();
        } else {
            np.open_dialog();
        }
        let names = |np: &Notepad| {
            let dlg = if save { &np.saveas } else { &np.open };
            let mut n: Vec<String> = dlg
                .as_ref()
                .expect("open")
                .entries()
                .iter()
                .map(|e| e.name.clone())
                .collect();
            n.sort();
            n
        };
        send(&mut np, Event::Blink);
        assert_eq!(
            names(&np),
            ["Sub", "a.txt"],
            "Text Documents (save: {save})"
        );
        send(&mut np, key(keysym::TAB));
        send(&mut np, key(keysym::DOWN));
        assert_eq!(
            names(&np),
            ["Sub", "a.txt", "b.conf", "bash"],
            "All Files (save: {save})"
        );
    }
}

#[test]
fn a_typed_wildcard_filters_the_open_dialog() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    for f in ["a.txt", "bash"] {
        std::fs::write(dir.join(f), "").expect("write");
    }
    let mut np = Notepad::new(None);
    np.path = Some(dir.join("a.txt"));
    np.open_dialog();
    let mut ctx = test_ctx();
    np.open_event(Event::Blink, &mut ctx);
    np.open_event(
        Event::Key(KeyInput {
            sym: '*' as u32,
            utf8: Some("*".into()),
            mods: repriseapp::Mods::default(),
            edit: Some(EditKey::Insert("*".into())),
        }),
        &mut ctx,
    );
    np.open_event(key(keysym::RETURN), &mut ctx);
    assert!(np.asks.is_empty(), "no box");
    let dlg = np.open.as_ref().expect("the dialog stays open");
    assert_eq!(dlg.file_name(), "*");
    let mut names: Vec<&str> = dlg.entries().iter().map(|e| e.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["a.txt", "bash"]);
}

#[test]
fn the_query_field_keeps_its_caret_between_keystrokes() {
    let mut np = Notepad::new(None);
    let ctx = test_ctx();
    np.open_find();
    let insert = |ch: char| form::Key::Edit(EditKey::Insert(ch.to_string()));
    let left = form::Key::Edit(EditKey::Left {
        select: false,
        word: false,
    });

    for ch in "helo".chars() {
        let out = np.find.as_mut().expect("find is open").key(insert(ch));
        np.find_outcome(out, &ctx);
    }
    assert_eq!(
        Notepad::field(np.find.as_ref().unwrap(), finddlg::QUERY),
        "helo"
    );

    let out = np.find.as_mut().unwrap().key(left);
    np.find_outcome(out, &ctx);

    let out = np.find.as_mut().unwrap().key(insert('l'));
    np.find_outcome(out, &ctx);
    assert_eq!(
        Notepad::field(np.find.as_ref().unwrap(), finddlg::QUERY),
        "hello",
        "the \"l\" lands where the caret sits"
    );
}

#[test]
fn ctrl_plus_minus_and_zero_zoom_the_text_and_the_status_bar_shows_it() {
    let mut np = Notepad::new(None);
    let mut ctx = test_ctx();
    let ctrl = |sym| {
        Event::Key(KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl: true,
                ..Default::default()
            },
            edit: None,
        })
    };
    np.event(MAIN, ctrl(u32::from(b'=')), &mut ctx);
    np.event(MAIN, ctrl(keysym::KP_ADD), &mut ctx);
    assert_eq!(np.zoom, 120);
    assert_eq!(np.metrics.font_px, (EDIT_PX * 120 + 50) / 100);
    np.status_bar = true;
    let (bar, _) = np.status(&ctx).expect("the status bar");
    assert_eq!(bar.panels.last().map(|p| p.text.as_str()), Some("120%"));
    np.event(MAIN, ctrl(u32::from(b'-')), &mut ctx);
    assert_eq!(np.zoom, 110);
    np.event(MAIN, ctrl(u32::from(b'0')), &mut ctx);
    assert_eq!((np.zoom, np.metrics.font_px), (100, EDIT_PX));
    for _ in 0..20 {
        np.event(MAIN, ctrl(keysym::KP_SUBTRACT), &mut ctx);
    }
    assert_eq!(
        np.zoom,
        crate::menu::ZOOM_MIN,
        "the zoom stops at its smallest"
    );
    np.chosen(title::VIEW, &[row::ZOOM, crate::menu::zoom::RESET], &ctx);
    assert_eq!(np.zoom, 100, "View > Zoom > Restore Default Zoom");
}

/// Format > Font through its menu row, `edit` done to the dialog's form, then OK.
fn pick_font(np: &mut Notepad, ctx: &mut Ctx, edit: impl FnOnce(&mut Form)) {
    np.command(title::FORMAT, row::FONT, ctx);
    assert!(np.children().iter().any(|c| c.id == FONT && c.modal));
    edit(np.font.as_mut().expect("Font is open"));
    np.font_event_out(form::Event::Pressed(fontdlg::OK), ctx);
    assert!(np.font.is_none(), "OK closes Font");
}

impl Notepad {
    fn font_event_out(&mut self, out: form::Event, ctx: &mut Ctx) -> Reply {
        self.event(FONT, Event::FieldDropped(out), ctx)
    }
}

#[test]
fn format_font_sets_the_text_in_the_pick_and_keeps_it_for_the_next_start() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("reprise").join("notepad.toml");
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.settings_path = Some(path.clone());
    pick_font(&mut np, &mut ctx, |_| {});
    assert_eq!(
        np.settings,
        Settings::default(),
        "the default face stays unnamed"
    );

    pick_font(&mut np, &mut ctx, |f| {
        f.show_edit_text(fontdlg::FAMILY, "Tahoma");
        fontdlg::follow(f, &form::Event::Changed(fontdlg::FAMILY));
        f.select_list(fontdlg::STYLE_LIST, Some(2));
        f.show_edit_text(fontdlg::SIZE, "12");
    });
    assert_eq!(
        (
            np.settings.font.as_str(),
            np.settings.bold,
            np.settings.size
        ),
        ("Tahoma", true, 12)
    );
    assert!(np.mono.get().has_face("Tahoma"));
    assert_eq!((np.metrics.font_px, np.metrics.bold), (16, true));

    written(&np);
    let mut next = Notepad::new(None);
    next.take_settings(settings::load(&path));
    next.follow(&ctx);
    assert_eq!(next.settings, np.settings);
    assert!(next.mono.get().has_face("Tahoma"));
    assert_eq!(next.metrics.font_px, 16);
}

#[test]
fn a_size_that_names_no_font_keeps_font_open_and_says_why() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.command(title::FORMAT, row::FONT, &ctx);
    np.font
        .as_mut()
        .unwrap()
        .show_edit_text(fontdlg::SIZE, "1016");
    np.font_event_out(form::Event::Pressed(fontdlg::OK), &mut ctx);
    assert!(np.font.is_some());
    let said: Vec<&str> = np
        .asks
        .iter()
        .map(|(b, _)| b.fields.text.as_str())
        .collect();
    assert_eq!(said, ["Type a whole number of points from 1 to 400."]);
    let f = np.font.as_ref().unwrap();
    assert_eq!(
        f.focus(),
        f.index_of(fontdlg::SIZE),
        "the size field has the keyboard"
    );
    assert!(
        matches!(f.focused_edit(), Some(form::FocusedEdit::Line(e)) if e.all_selected()),
        "its text selected, so typing replaces it"
    );
    np.font_event_out(form::Event::Pressed(fontdlg::CANCEL), &mut ctx);
    assert!(np.font.is_none());
    assert_eq!(np.settings, Settings::default());
}

#[test]
fn word_wrap_starts_on_and_it_and_the_status_bar_are_kept_for_the_next_start() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("notepad.toml");
    let ctx = test_ctx();
    let wraps = |np: &Notepad| {
        let row = &np.bar.menus[title::FORMAT][row::WORD_WRAP];
        let checked = matches!(row, MenuItem::Entry { checked: true, .. });
        assert_eq!(checked, np.metrics.wrap);
        checked
    };
    let mut np = Notepad::new(None);
    assert!(wraps(&np), "before the settings are read");
    np.take_settings(settings::load(&path));
    assert!(wraps(&np), "no file yet");
    np.settings_path = Some(path.clone());
    np.command(title::FORMAT, row::WORD_WRAP, &ctx);
    np.command(title::VIEW, row::STATUS_BAR, &ctx);
    written(&np);
    let mut next = Notepad::new(None);
    next.take_settings(settings::load(&path));
    assert!(!wraps(&next) && next.status_bar);
}

#[test]
fn ctrl_f_is_refused_on_an_empty_buffer_but_opens_find_on_text() {
    let mut np = Notepad::new(None);
    let ctx = test_ctx();
    let ctrl_f = KeyInput {
        sym: 0x66,
        utf8: Some("f".into()),
        mods: repriseapp::Mods {
            ctrl: true,
            shift: false,
            alt: false,
        },
        edit: None,
    };
    np.accel(&ctrl_f, &ctx);
    assert!(
        np.find.is_none(),
        "Find is greyed on an empty buffer; Ctrl+F must not open it"
    );

    np.edit = MultiEdit::new("text");
    np.sync_menus();
    np.accel(&ctrl_f, &ctx);
    assert!(np.find.is_some(), "text enables Find; Ctrl+F opens it");
}

#[test]
fn ctrl_f_and_ctrl_h_bring_their_open_window_forward_with_its_text() {
    let mut np = Notepad::new(None);
    let mut ctx = test_ctx();
    np.edit = MultiEdit::new("text");
    np.sync_menus();
    let ctrl = |sym: u32| {
        Event::Key(KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl: true,
                ..Default::default()
            },
            edit: None,
        })
    };
    let typing = |s: &str| {
        Event::Key(KeyInput {
            sym: 0,
            utf8: Some(s.into()),
            mods: repriseapp::Mods::default(),
            edit: Some(EditKey::Insert(s.into())),
        })
    };
    assert_eq!(np.event(MAIN, ctrl(0x66), &mut ctx).raise, None);
    np.event(FIND, typing("typed"), &mut ctx);
    let r = np.event(MAIN, ctrl(0x66), &mut ctx);
    assert_eq!(r.raise, Some(FIND), "Ctrl+F raises the open Find");
    assert_eq!(
        Notepad::field(np.find.as_ref().unwrap(), finddlg::QUERY),
        "typed"
    );

    assert_eq!(np.event(MAIN, ctrl(0x68), &mut ctx).raise, None);
    assert!(np.find.is_none(), "Replace opens in Find's place");
    np.event(REPLACE_WIN, typing("typed"), &mut ctx);
    let r = np.event(MAIN, ctrl(0x68), &mut ctx);
    assert_eq!(r.raise, Some(REPLACE_WIN), "Ctrl+H raises the open Replace");
    assert_eq!(
        Notepad::field(np.replace.as_ref().unwrap(), finddlg::QUERY),
        "typed"
    );
}

#[test]
fn find_and_replace_reopen_with_the_last_query_selected_so_typing_replaces_it() {
    use reprisekit::textedit::keysym;
    let mut np = Notepad::new(None);
    let mut ctx = test_ctx();
    np.edit = MultiEdit::new("zebra fox");
    np.sync_menus();
    let key = |sym: u32, ctrl: bool, edit: Option<EditKey>| {
        Event::Key(KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl,
                ..Default::default()
            },
            edit,
        })
    };
    let typing = |s: &str| key(0, false, Some(EditKey::Insert(s.into())));
    let query = |np: &Notepad, win: WinId| {
        let open = if win == FIND { &np.find } else { &np.replace };
        Notepad::field(open.as_ref().expect("the dialog is open"), finddlg::QUERY)
    };

    for (ctrl_sym, win) in [(0x66, FIND), (0x68, REPLACE_WIN)] {
        np.event(MAIN, key(ctrl_sym, true, None), &mut ctx);
        np.event(win, typing("zebra"), &mut ctx);
        np.event(win, key(keysym::RETURN, false, None), &mut ctx);
        np.event(win, key(keysym::ESCAPE, false, None), &mut ctx);
        assert!(np.find.is_none() && np.replace.is_none(), "Esc closes it");

        np.event(MAIN, key(ctrl_sym, true, None), &mut ctx);
        assert_eq!(query(&np, win), "zebra", "it reopens with the last query");
        np.event(win, typing("fox"), &mut ctx);
        assert_eq!(query(&np, win), "fox", "typing replaces the selected query");

        let r = np.event(MAIN, key(ctrl_sym, true, None), &mut ctx);
        assert_eq!(r.raise, Some(win));
        np.event(win, typing("owl"), &mut ctx);
        assert_eq!(
            query(&np, win),
            "owl",
            "bringing the open dialog forward selects its query too"
        );
        np.event(win, key(keysym::ESCAPE, false, None), &mut ctx);
    }
}

#[test]
fn replace_reopens_with_the_last_replace_with() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("omega omega");
    np.sync_menus();
    np.replace = Some(finddlg::replace_form(&finddlg::ReplaceFields {
        query: "omega".into(),
        with: "W".into(),
        match_case: false,
    }));
    np.replace_outcome(form::Event::Pressed(finddlg::REPLACE_ALL), &ctx);
    assert_eq!(np.edit.lines(), ["W W"]);
    np.asks.withdraw(|_| true);
    np.event(
        REPLACE_WIN,
        key_with(keysym::ESCAPE, false, false, None),
        &mut ctx,
    );
    assert!(np.replace.is_none(), "Esc closes Replace");

    np.event(MAIN, key_with(0x68, true, false, None), &mut ctx);
    let f = np.replace.as_ref().expect("Ctrl+H opens Replace");
    assert_eq!(Notepad::field(f, finddlg::QUERY), "omega");
    assert_eq!(Notepad::field(f, finddlg::WITH), "W");
}

#[test]
fn replace_that_matches_nothing_does_not_scroll() {
    let ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new(&"line\n".repeat(200));
    np.view.top = 50;
    np.replace = Some(finddlg::replace_form(&finddlg::ReplaceFields {
        query: "zzz".into(),
        with: "x".into(),
        match_case: true,
    }));
    np.replace_outcome(form::Event::Pressed(finddlg::REPLACE), &ctx);
    assert_eq!(np.view.top, 50, "nothing matched, nothing scrolled");
}

#[test]
fn write_recovery_round_trips_into_a_private_dir() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("reprise").join("notepad");
    let crlf = Format {
        line_end: document::LineEnd::Crlf,
        ..Format::default()
    };
    let kept = write_recovery(&dir, 42, "notes", &["one", "two"], crlf).expect("write");
    assert_eq!(kept, dir.join("recovery-42-notes.txt"));
    assert_eq!(recovered_in(&dir), std::slice::from_ref(&kept));
    assert_eq!(
        document::read_text_as(&kept, None).expect("read").0,
        "one\r\ntwo"
    );
    let mode = std::fs::metadata(&dir).expect("dir").permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn a_rescued_document_is_offered_at_the_next_start_and_its_file_goes_once_saved() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.clone());
    np.edit = MultiEdit::new("unsaved");
    np.edit.mark_unsaved();
    np.rescue();
    let kept = recovered_in(&dir);
    assert_eq!(kept.len(), 1);

    let mut next = Notepad::new(None);
    next.rescue_dir = Some(dir.clone());
    next.offer_recovered();
    let win = box_win(&next);
    let mut ctx = test_ctx();
    next.event(win, typed(keysym::RETURN, None, false), &mut ctx);
    assert!(next.asks.is_empty(), "Yes closed the prompt");
    assert_eq!(next.edit.text(), "unsaved");
    assert_eq!(next.path, None);
    assert!(next.dirty());
    assert!(kept[0].exists(), "kept until the text is saved");

    next.saveas_write(tmp.path().join("saved.txt"));
    assert!(
        !kept[0].exists(),
        "saving elsewhere deletes the recovery file"
    );
    assert!(recovered_in(&dir).is_empty());
}

#[test]
fn an_emptied_document_leaves_no_recovery_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.clone());
    np.edit = MultiEdit::new("");
    np.edit.mark_unsaved();
    assert!(np.dirty());
    np.rescue();
    assert!(recovered_in(&dir).is_empty(), "nothing to recover");
}

#[test]
fn a_recovered_document_emptied_and_left_unsaved_removes_its_recovery_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let kept = write_recovery(&dir, 42, "Untitled", &["unsaved"], Format::default()).unwrap();
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.clone());
    np.offer_recovered();
    let win = box_win(&np);
    np.event(win, typed(keysym::RETURN, None, false), &mut test_ctx());
    assert_eq!(np.edit.text(), "unsaved");
    np.edit = MultiEdit::new("");
    np.edit.mark_unsaved();
    np.rescue();
    assert!(!kept.exists(), "the emptied text keeps no recovery file");
    assert!(recovered_in(&dir).is_empty());
}

#[test]
fn a_recovery_file_without_text_is_not_offered_and_goes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let utf16 = Format {
        encoding: Encoding::Utf16Le,
        bom: true,
        ..Format::default()
    };
    let empty = write_recovery(&dir, 42, "Untitled", &[""], Format::default()).unwrap();
    let bom = write_recovery(&dir, 43, "Untitled", &[""], utf16).unwrap();
    assert_eq!(std::fs::metadata(&empty).unwrap().len(), 0);
    assert_eq!(
        std::fs::metadata(&bom).unwrap().len(),
        2,
        "a byte-order mark"
    );
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.clone());
    np.offer_recovered();
    assert!(np.asks.is_empty(), "no text, no offer");
    assert!(
        recovered_in(&dir).is_empty(),
        "both empty files are removed"
    );
}

/// Yes over an open file starts a Notepad of its own on the recovered text and leaves the file
/// open; over typed Untitled text it does the same.
#[test]
fn a_recovered_document_opens_in_a_new_window_over_an_open_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let kept = write_recovery(&dir, 1, "a", &["lost"], Format::default()).expect("write");
    let path = tmp.path().join("asked.txt");
    std::fs::write(&path, "asked").expect("write");
    let spawned = vec![vec![
        "reprise-notepad".into(),
        "--recovered".into(),
        kept.clone().into_os_string(),
    ]];

    let mut np = Notepad::new(Some(path.clone()));
    np.rescue_dir = Some(dir.clone());
    np.offer_recovered();
    let reply = np.answer_box(Some(0));
    assert_eq!(reply.spawn, spawned);
    assert!(np.asks.is_empty());
    assert_eq!(np.path.as_deref(), Some(path.as_path()));
    assert_eq!(np.edit.text(), "asked");
    assert!(!np.dirty());
    assert_eq!(np.rescued, None, "the new window owns the recovery file");
    assert!(kept.exists());

    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.clone());
    np.edit = MultiEdit::new("typed");
    np.edit.mark_unsaved();
    np.offer_recovered();
    assert_eq!(np.answer_box(Some(0)).spawn, spawned);
    assert_eq!(np.edit.text(), "typed");

    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir);
    np.open_recovered(kept.clone(), None);
    assert_eq!(np.edit.text(), "lost");
    assert_eq!(np.path, None);
    assert!(np.dirty());
    assert_eq!(np.rescued, Some(Claim::unlocked(&kept)));
    assert!(
        reprisefs::recovery::claim(&kept).is_none(),
        "the Notepad Yes started claims the file"
    );
}

fn insert(c: char) -> Event {
    Event::Key(KeyInput {
        sym: c as u32,
        utf8: Some(c.to_string()),
        mods: Default::default(),
        edit: Some(EditKey::Insert(c.to_string())),
    })
}

fn with_alt(ev: Event) -> Event {
    let Event::Key(mut k) = ev else {
        panic!("{ev:?} is no key");
    };
    k.mods.alt = true;
    Event::Key(k)
}

/// A Notepad offering the recovered text "kept", its box given the keyboard, and the box's window.
fn offering(tmp: &Path) -> (Notepad, WinId, PathBuf) {
    offering_over(tmp, None)
}

/// [`offering`] by a Notepad showing the file `open`.
fn offering_over(tmp: &Path, open: Option<PathBuf>) -> (Notepad, WinId, PathBuf) {
    let mut np = Notepad::new(open);
    np.rescue_dir = Some(tmp.join("recovery"));
    let dir = np.rescue_dir.clone().expect("dir");
    let kept = write_recovery(&dir, 1, "a", &["kept"], Format::default()).expect("write");
    np.offer_recovered();
    let prompt = box_win(&np);
    np.event(prompt, Event::Focus(true), &mut test_ctx());
    (np, prompt, kept)
}

fn typing_under_the_box(np: &mut Notepad, prompt: WinId, text: &str) {
    let mut ctx = test_ctx();
    for c in text.chars() {
        np.event(prompt, insert(c), &mut ctx);
    }
}

#[test]
fn typing_as_the_recovery_box_comes_up_goes_to_the_text_and_answers_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (mut np, prompt, kept) = offering(tmp.path());
    let mut ctx = test_ctx();
    typing_under_the_box(&mut np, prompt, "new line");
    np.event(prompt, typed(keysym::RETURN, None, false), &mut ctx);
    typing_under_the_box(&mut np, prompt, "b");
    assert_eq!(np.edit.text(), "new line\nb");
    assert_eq!(np.asks.win(), Some(prompt), "the box still asks");

    let reply = np.event(prompt, with_alt(insert('y')), &mut ctx);
    assert_eq!(np.edit.text(), "new line\nb");
    assert_eq!(reply.spawn, [file::recovered_argv(&kept)], "Yes");
    assert!(kept.exists());
}

#[test]
fn a_letter_pressed_for_the_recovery_box_answers_it_and_never_reaches_the_text() {
    for (key, yes) in [(insert('n'), false), (insert('Y'), true)] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let _bin = reprisefs::trash::TempBin::at(tmp.path());
        let open = tmp.path().join("open.txt");
        std::fs::write(&open, "open").expect("write");
        let (mut np, prompt, kept) = offering_over(tmp.path(), Some(open));
        np.typing.keys = rested();
        let reply = np.event(prompt, key, &mut test_ctx());
        assert!(np.asks.is_empty(), "the letter answered");
        assert_eq!(np.edit.text(), "open");
        assert_eq!(!reply.spawn.is_empty(), yes);
        assert_eq!(kept.exists(), yes, "No sends it to the Recycle Bin");
    }
}

/// A box that got the keyboard long enough ago to take its keys.
fn rested() -> file::Keys {
    file::Keys::Rest(std::time::Instant::now() - file::TYPING_REST)
}

#[test]
fn a_line_typed_under_the_first_recovery_box_goes_to_the_text_whole() {
    for (text, after_a_pause) in [
        ("Notes for Monday", false),
        ("yesterday", false),
        ("Dear Anna", true),
        ("first line", true),
    ] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("recovery");
        write_recovery(&dir, 2, "b", &["b"], Format::default()).expect("write");
        let (mut np, prompt, _) = offering(tmp.path());
        if after_a_pause {
            np.typing.keys = rested();
        }
        typing_under_the_box(&mut np, prompt, text);
        np.event(prompt, typed(keysym::RETURN, None, false), &mut test_ctx());
        assert_eq!(np.edit.text(), format!("{text}\n"));
        assert_eq!(np.asks.win(), Some(prompt), "the box still asks");
        assert_eq!(np.asks.len(), 2);
    }
}

#[test]
fn a_line_that_begins_with_an_answer_answers_only_the_first_recovery_box() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let _bin = reprisefs::trash::TempBin::at(tmp.path());
    let dir = tmp.path().join("recovery");
    let second = write_recovery(&dir, 2, "b", &["b"], Format::default()).expect("write");
    let (mut np, prompt, first) = offering(tmp.path());
    np.typing.keys = rested();
    typing_under_the_box(&mut np, prompt, "N");
    assert!(!first.exists(), "No");
    let next = box_win(&np);
    np.event(next, Event::Focus(true), &mut test_ctx());
    typing_under_the_box(&mut np, next, "otes for Monday");
    assert_eq!(np.asks.win(), Some(next), "the second box still asks");
    assert!(second.exists());
    assert_eq!(np.edit.text(), "");
}

#[test]
fn a_paste_as_the_recovery_box_comes_up_goes_to_the_text() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (mut np, prompt, _) = offering(tmp.path());
    let mut ctx = test_ctx();
    let ctrl_v = || {
        Event::Key(KeyInput {
            sym: 'v' as u32,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl: true,
                ..Default::default()
            },
            edit: Some(EditKey::Paste),
        })
    };
    assert!(np.event(prompt, ctrl_v(), &mut ctx).paste);
    np.event(prompt, Event::Pasted("pasted".into()), &mut ctx);
    typing_under_the_box(&mut np, prompt, " on");
    assert_eq!(np.edit.text(), "pasted on", "a paste starts the typing");
    assert_eq!(np.asks.win(), Some(prompt), "the box still asks");

    np.typing = file::Typing {
        answered: true,
        keys: rested(),
    };
    assert!(!np.event(prompt, ctrl_v(), &mut ctx).paste);
}

#[test]
fn every_enter_pressed_in_a_row_answers_one_recovery_box_and_none_reaches_a_text() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    for (pid, stem) in [(2, "b"), (3, "c"), (4, "d")] {
        write_recovery(&dir, pid, stem, &[stem], Format::default()).expect("write");
    }
    let (mut np, _, _) = offering(tmp.path());
    let files = recovered_in(&dir);
    let mut ctx = test_ctx();
    for left in (0..files.len()).rev() {
        let win = box_win(&np);
        np.event(win, Event::Focus(true), &mut ctx);
        np.event(win, typed(keysym::RETURN, None, false), &mut ctx);
        assert_eq!(np.asks.len(), left + 1, "a double press answers one box");
        np.typing.keys = rested();
        let reply = np.event(win, typed(keysym::RETURN, None, false), &mut ctx);
        assert_eq!(np.asks.len(), left, "one box for each Enter");
        let opened: Vec<_> = files[1..].iter().map(|f| file::recovered_argv(f)).collect();
        match left {
            0 => assert_eq!(reply.spawn, opened, "the other texts, after the last box"),
            _ => assert!(
                reply.spawn.is_empty(),
                "no window comes up over the next box"
            ),
        }
    }
    assert_eq!(np.edit.text(), "kept");
    for file in &files[1..] {
        assert!(
            reprisefs::recovery::claim(file).is_some(),
            "free for the Notepad that opens it"
        );
    }
}

#[test]
fn a_text_answered_yes_opens_though_the_next_box_is_closed_and_waits_for_the_next_start_else() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let open = tmp.path().join("open.txt");
    std::fs::write(&open, "open").expect("write");
    write_recovery(&dir, 2, "b", &["b"], Format::default()).expect("write");
    let (mut np, _, first) = offering_over(tmp.path(), Some(open.clone()));
    assert!(np.answer_box(Some(0)).spawn.is_empty());
    assert!(
        reprisefs::recovery::claim(&first).is_none(),
        "no other Notepad offers it meanwhile"
    );
    assert_eq!(np.answer_box(None).spawn, [file::recovered_argv(&first)]);
    assert_eq!(recovered_in(&dir).len(), 2);

    drop(np);
    let (mut np, _, first) = offering_over(tmp.path(), Some(open));
    assert!(np.answer_box(Some(0)).spawn.is_empty());
    drop(np);
    assert!(
        reprisefs::recovery::claim(&first).is_some(),
        "a Notepad that ended first leaves it to be offered again"
    );
}

#[test]
fn a_pause_in_a_sentence_leaves_space_and_enter_to_the_text_while_the_recovery_box_is_up() {
    use file::MeantFor;
    let tmp = tempfile::tempdir().expect("tempdir");
    let (mut np, prompt, _) = offering(tmp.path());
    let at = std::time::Instant::now();
    assert_eq!(np.meant_for(prompt, &insert('N'), at), MeantFor::Text);
    let later = at + file::TYPING_REST * 10;
    for key in [insert(' '), typed(keysym::RETURN, None, false), insert('n')] {
        assert_eq!(np.meant_for(prompt, &key, later), MeantFor::Text, "{key:?}");
    }
    for answers in [
        with_alt(insert('y')),
        with_alt(insert('n')),
        typed(keysym::ESCAPE, None, false),
    ] {
        assert_eq!(np.meant_for(prompt, &answers, later), MeantFor::Box);
    }
}

#[test]
fn a_later_recovery_box_takes_keys_once_none_came_for_a_while() {
    use file::MeantFor;
    let tmp = tempfile::tempdir().expect("tempdir");
    let (mut np, prompt, _) = offering(tmp.path());
    np.typing = file::Typing {
        answered: true,
        keys: file::Keys::New,
    };
    let (at, rest) = (std::time::Instant::now(), file::TYPING_REST);
    np.meant_for(prompt, &Event::Focus(true), at);
    let last = at + rest / 2;
    assert_eq!(np.meant_for(prompt, &insert('n'), last), MeantFor::Nobody);
    let soon = last + rest * 3 / 4;
    assert_eq!(np.meant_for(prompt, &insert('d'), soon), MeantFor::Nobody);
    for key in [insert('d'), insert('n'), insert(' ')] {
        assert_eq!(np.meant_for(prompt, &key, soon + rest), MeantFor::Box);
    }
}

#[test]
fn a_key_as_the_recovery_box_comes_up_neither_answers_nor_types_until_a_letter_does() {
    use file::MeantFor;
    let tmp = tempfile::tempdir().expect("tempdir");
    let (mut np, prompt, _) = offering(tmp.path());
    let mut ctx = test_ctx();
    for key in [insert(' '), typed(keysym::RETURN, None, false)] {
        assert_eq!(
            np.meant_for(MAIN, &key, std::time::Instant::now()),
            MeantFor::Box,
            "only the box's own keys"
        );
        np.event(prompt, key, &mut ctx);
        assert_eq!(np.asks.win(), Some(prompt), "the box still asks");
        assert_eq!(np.edit.text(), "");
    }
    typing_under_the_box(&mut np, prompt, "a b");
    assert_eq!(np.edit.text(), "a b");
}

#[test]
fn the_recovery_box_takes_every_key_once_it_is_clicked_or_left() {
    use file::MeantFor;
    let press = Event::Pointer(PointerInput::Press {
        x: 0,
        y: 0,
        button: BTN_LEFT,
        time: 0,
        mods: Default::default(),
    });
    for ends in [press, Event::Focus(false)] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (mut np, prompt, _) = offering(tmp.path());
        let at = std::time::Instant::now();
        assert_eq!(np.meant_for(prompt, &insert('a'), at), MeantFor::Text);
        assert_eq!(np.meant_for(prompt, &ends, at), MeantFor::Box);
        np.meant_for(prompt, &Event::Focus(true), at);
        for key in [insert('n'), insert(' ')] {
            assert_eq!(np.meant_for(prompt, &key, at), MeantFor::Box, "{ends:?}");
        }
    }
}

#[test]
fn closing_the_recovered_prompt_then_the_window_quits_an_unchanged_file_and_keeps_the_text() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let kept = write_recovery(&dir, 1, "a", &["lost"], Format::default()).expect("write");
    let path = tmp.path().join("open.txt");
    std::fs::write(&path, "open").expect("write");
    let mut np = Notepad::new(Some(path));
    np.rescue_dir = Some(dir);
    np.offer_recovered();
    let mut ctx = test_ctx();
    let prompt = box_win(&np);
    assert!(!np.event(prompt, Event::CloseRequest, &mut ctx).quit);
    assert!(np.asks.is_empty(), "closing the prompt offers no more");
    let reply = np.event(MAIN, Event::CloseRequest, &mut ctx);
    assert!(
        reply.quit,
        "an unchanged file quits on the close that follows"
    );
    assert!(kept.exists(), "the recovered text waits for the next start");
}

#[test]
fn declining_a_recovered_document_sends_it_to_the_recycle_bin_and_offers_the_next() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bin = reprisefs::trash::TempBin::at(tmp.path());
    let dir = tmp.path().join("recovery");
    let trash = tmp.path().join("Trash");
    let first = write_recovery(&dir, 1, "a", &["a"], Format::default()).expect("write");
    let second = write_recovery(&dir, 2, "b", &["b"], Format::default()).expect("write");
    let untitled =
        write_recovery(&dir, 3, &tr!("untitled"), &["c"], Format::default()).expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.clone());
    np.offer_recovered();
    let mut ctx = test_ctx();
    np.asks.up_mut().expect("the prompt").fields.default = 1;
    np.event(
        np.asks.win().unwrap(),
        typed(keysym::RETURN, None, false),
        &mut ctx,
    );
    let after_first = recovered_file(&np);
    for _ in 0..2 {
        np.asks.up_mut().expect("the prompt").fields.default = 1;
        np.event(
            np.asks.win().unwrap(),
            typed(keysym::RETURN, None, false),
            &mut ctx,
        );
    }
    drop(bin);
    assert!(
        !first.exists(),
        "No takes the file out of the recovery folder"
    );
    assert_eq!(
        std::fs::read_to_string(trash.join("files/a (recovered).txt")).ok(),
        Some("a".into()),
        "the declined text waits in the Recycle Bin under its document's name"
    );
    assert_eq!(
        after_first.as_ref(),
        Some(&second),
        "the next file is offered"
    );
    assert_eq!(np.edit.text(), "");
    assert!(!untitled.exists());
    let mut names: Vec<String> = std::fs::read_dir(trash.join("files"))
        .expect("the bin")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names[1..], ["a (recovered).txt", "b (recovered).txt"]);
    let dated = names[0]
        .strip_prefix("Untitled ")
        .and_then(|n| n.strip_suffix(" (recovered).txt"))
        .unwrap_or_else(|| panic!("Untitled with its date: {:?}", names[0]));
    assert_eq!(dated.len(), "2026-11-26 14.05".len(), "{dated}");
}

/// No while the recovery dir sits on a mount that stopped answering waits for nothing; the Recycle
/// Bin's refusal is told once it comes, on a wake.
#[test]
fn declining_a_recovered_document_on_a_home_that_does_not_answer_waits_for_nothing() {
    use std::time::{Duration, Instant};
    let tmp = tempfile::tempdir().expect("tempdir");
    let _bin = reprisefs::trash::TempBin::at(tmp.path());
    let dir = tmp.path().join("recovery");
    write_recovery(&dir, 1, "a", &["a"], Format::default()).expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.clone());
    np.offer_recovered();
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let out = np.home().send(move || {
        let _ = gate.recv();
    });
    assert_eq!(
        out.wait(Duration::ZERO),
        None,
        "a change still out to the stopped mount"
    );
    std::fs::write(tmp.path().join("Trash"), "a file where the bin would be").expect("write");

    let start = Instant::now();
    np.answer_box(Some(1));
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "No waited on the recovery dir"
    );
    let refused = |np: &Notepad| {
        (np.asks.iter()).any(|(b, ask)| {
            matches!(ask, Ask::Error) && b.fields.text.contains("could not go to the Recycle Bin")
        })
    };
    assert!(!refused(&np));

    go.send(()).expect("release");
    let until = Instant::now() + Duration::from_secs(30);
    while !np.take_recycled() {
        assert!(Instant::now() < until, "the refusal never came");
        std::thread::yield_now();
    }
    assert!(refused(&np), "the refusal is told");
    assert!(np.recycling.is_empty());
}

/// A recycle that panicked on the recovery worker is told as a refusal, and no longer waited for.
#[test]
fn a_recycle_that_panicked_is_told_as_a_refusal() {
    use std::time::{Duration, Instant};
    let mut np = Notepad::new(None);
    let panicked = np
        .home()
        .send(|| -> std::io::Result<()> { panic!("a recycle that panics") });
    np.recycling.push(("a.txt".into(), panicked));
    let until = Instant::now() + Duration::from_secs(30);
    while !np.take_recycled() {
        assert!(
            Instant::now() < until,
            "the panicked recycle is still waited for"
        );
        std::thread::yield_now();
    }
    assert!(np.recycling.is_empty());
    assert!((np.asks.iter()).any(|(b, ask)| matches!(ask, Ask::Error)
        && b.fields.text.contains("could not go to the Recycle Bin")));
}

/// Waits for the writes `np` queued on its home worker.
fn written(np: &Notepad) {
    if let Some(w) = &np.writes {
        w.recv();
    }
}

/// A Notepad whose recovery dir is in `tmp`.
fn recovering(tmp: &Path) -> Notepad {
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(tmp.join("recovery"));
    np
}

fn box_text(np: &Notepad) -> Option<&str> {
    np.asks.up().map(|(b, _)| b.fields.text.as_str())
}

#[test]
fn a_recovery_file_past_the_open_limit_opens() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = recovering(tmp.path());
    let line = "x".repeat(1023);
    let lines = vec![line.as_str(); (document::MAX_OPEN_BYTES / 1024 + 1) as usize];
    let dir = np.rescue_dir.clone().expect("dir");
    let kept = write_recovery(&dir, 1, "big", &lines, Format::default()).expect("write");
    assert!(std::fs::metadata(&kept).expect("kept").len() > document::MAX_OPEN_BYTES);
    np.open_recovered(kept.clone(), None);
    assert_eq!(box_text(&np), None);
    assert_eq!(np.edit.lines().len(), lines.len());
    assert_eq!(np.rescued, Some(Claim::unlocked(&kept)));
}

#[test]
fn a_recovery_file_too_large_to_open_opens_a_page_at_a_time_and_closing_asks_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = recovering(tmp.path());
    let dir = np.rescue_dir.clone().expect("dir");
    let kept =
        write_recovery(&dir, 1, "huge", &["first", "second"], Format::default()).expect("write");
    let sparse = std::fs::OpenOptions::new()
        .write(true)
        .open(&kept)
        .expect("open");
    sparse.set_len(MAX_RECOVERED_BYTES + 1).expect("grow");
    np.open_recovered(kept.clone(), None);
    assert_eq!(box_text(&np), None);
    assert_eq!(np.title(), "*Untitled (Read-only) - Notepad");
    assert!(np.edit.is_read_only());
    assert_eq!(np.edit.lines()[0], "first");
    assert_eq!(np.rescued, Some(Claim::unlocked(&kept)));
    assert!(np.dirty(), "closing asks before the text is lost");
    let mut ctx = test_ctx();
    np.event(MAIN, Event::CloseRequest, &mut ctx);
    assert!(matches!(np.asks.up(), Some((_, Ask::SaveChanges(_)))));
    np.answer_box(Some(2));
    np.rescue();
    assert_eq!(
        recovered_in(&dir),
        std::slice::from_ref(&kept),
        "an emergency writes no page over it"
    );
    np.event(MAIN, Event::CloseRequest, &mut ctx);
    np.answer_box(Some(1));
    assert_eq!(np.rescued, None);
    assert!(
        recovered_in(&dir).is_empty(),
        "No discards the recovered text"
    );
    assert!(!np.dirty());
}

#[test]
fn a_recovery_file_is_paged_only_by_its_own_name_never_through_a_link() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = recovering(tmp.path());
    let dir = np.rescue_dir.clone().expect("dir");
    let kept = write_recovery(&dir, 1, "huge", &["a"], Format::default()).expect("write");
    let target = tmp.path().join("elsewhere.txt");
    std::fs::rename(&kept, &target).expect("move");
    std::os::unix::fs::symlink(&target, &kept).expect("link");
    np.open_paged_recovered(
        Claim::unlocked(&kept),
        "huge",
        crate::paged::page_recovered(&kept),
    );
    assert!(np.paged.is_none());
    assert_eq!(np.rescued, None);
    assert!(box_text(&np).is_some_and(|t| t.contains("Notepad offers it again")));
}

#[test]
fn a_damaged_recovery_file_opens_as_a_lossy_copy_it_owns() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = recovering(tmp.path());
    let dir = np.rescue_dir.clone().expect("dir");
    let kept = write_recovery(&dir, 1, "notes", &["a"], Format::default()).expect("write");
    std::fs::write(&kept, b"\xFF\xFEa\0\x00\xD8").expect("damage");
    np.open_recovered(kept.clone(), None);
    assert_eq!(
        box_text(&np),
        Some(
            "The unsaved text of notes is not UTF-16 text.\n\
             Do you want to open a copy with the unreadable characters replaced?"
        )
    );
    np.answer_box(Some(0));
    assert_eq!(np.edit.text(), "a\u{FFFD}");
    assert!(np.dirty());
    assert_eq!(np.rescued, Some(Claim::unlocked(&kept)));
    assert!(kept.exists(), "kept until the text is saved or discarded");
}

#[test]
fn a_recovery_file_unread_for_another_reason_stays_where_it_is() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid takes no arguments and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = recovering(tmp.path());
    let dir = np.rescue_dir.clone().expect("dir");
    let kept = write_recovery(&dir, 1, "notes", &["a"], Format::default()).expect("write");
    let mode = |m| std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(m));
    mode(0o000).expect("shut");
    np.open_recovered(kept.clone(), None);
    mode(0o600).expect("open");
    assert_eq!(
        box_text(&np),
        Some(
            "Notepad cannot read the unsaved text of notes: Permission denied (os error 13)\n\
             Notepad offers it again at its next start."
        )
    );
    assert_eq!(recovered_in(&dir), [kept]);
    assert!(!tmp.path().join("Documents").exists(), "nothing moved");
}

#[test]
fn only_a_recovery_file_in_the_recovery_dir_is_recovered_and_never_through_a_link() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let elsewhere = tmp.path().join("recovery-1-log.txt");
    std::fs::write(&elsewhere, "mine").expect("write");
    let dir = tmp.path().join("recovery");
    let plain = write_recovery(&dir, 1, "a", &["a"], Format::default()).expect("write");
    let named = dir.join("notes.txt");
    std::fs::rename(&plain, &named).expect("rename");
    let link = dir.join("recovery-2-b.txt");
    std::os::unix::fs::symlink(&elsewhere, &link).expect("link");
    for file in [elsewhere.clone(), named.clone(), link.clone()] {
        let mut np = recovering(tmp.path());
        np.open_recovered(file.clone(), None);
        let expected = format!(
            "Notepad recovers only the text it kept itself, and {} is not such a file.",
            file.display()
        );
        assert_eq!(box_text(&np), Some(expected.as_str()));
        assert_eq!(np.edit.text(), "");
        assert_eq!(np.rescued, None);
    }
    assert_eq!(
        std::fs::read_to_string(&elsewhere).ok(),
        Some("mine".into())
    );
    assert!(named.exists() && link.symlink_metadata().is_ok());
}

#[test]
fn a_recovery_file_another_window_took_first_is_named_as_gone() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = recovering(tmp.path());
    let gone = tmp.path().join("recovery/recovery-1-notes.txt");
    np.open_recovered(gone, None);
    assert_eq!(
        box_text(&np),
        Some(
            "The unsaved text of notes is no longer kept: another Notepad window recovered or \
             removed it."
        )
    );
}

#[test]
fn the_too_large_box_states_the_open_limit() {
    let e = std::io::Error::from(std::io::ErrorKind::FileTooLarge);
    assert_eq!(
        open_failed_text(Path::new("/logs/big.log"), &e),
        "The file /logs/big.log is too large for Notepad, which opens files up to 32.0 MB.\n\
         Use another editor to edit the file."
    );
}

#[test]
fn each_recovery_prompt_names_its_document_and_counts_them() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().to_path_buf();
    let untitled = tr!("untitled");
    write_recovery(&dir, 1, "notes", &["milk"], Format::default()).expect("write");
    write_recovery(
        &dir,
        2,
        &untitled,
        &[
            "",
            "  Dear Sam, thanks for the books you lent me last week  ",
            "x",
        ],
        Format::default(),
    )
    .expect("write");
    write_recovery(&dir, 3, &untitled, &["", " "], Format::default()).expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.clone());
    np.offer_recovered();
    let texts: Vec<String> = (np.asks.iter())
        .filter(|(_, ask)| matches!(ask, Ask::Recovered(..)))
        .map(|(b, _)| b.fields.text.clone())
        .collect();
    assert_eq!(
        texts,
        [
            "The unsaved text of notes was recovered (1\u{a0}of\u{a0}3).\nDo you want to open it?",
            "The unsaved text of Untitled (\"Dear Sam, thanks for the books you lent...\") \
             was recovered (2\u{a0}of\u{a0}3).\nDo you want to open it?",
            "The unsaved text of Untitled was recovered (3\u{a0}of\u{a0}3).\nDo you want to open it?",
        ]
    );

    let lone = tempfile::tempdir().expect("tempdir");
    write_recovery(lone.path(), 4, "notes", &["milk"], Format::default()).expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(lone.path().to_path_buf());
    np.offer_recovered();
    assert_eq!(
        np.asks.up().map(|(b, _)| b.fields.text.as_str()),
        Some("The unsaved text of notes was recovered.\nDo you want to open it?")
    );
}

#[test]
fn a_save_over_a_file_changed_on_disk_asks_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("notes.txt");
    std::fs::write(&path, "mine").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    std::fs::write(&path, "theirs").expect("write");
    let f = std::fs::File::options()
        .write(true)
        .open(&path)
        .expect("open");
    f.set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1))
        .expect("set mtime");
    np.edit = MultiEdit::new("edited");
    np.edit.mark_unsaved();

    assert!(!np.save());
    box_win(&np);
    assert!(matches!(np.asks.up(), Some((_, Ask::Changed(_)))));
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "theirs");
    assert!(np.dirty());

    let mut ctx = test_ctx();
    np.asks.up_mut().expect("the prompt").fields.default = 0;
    np.event(
        np.asks.win().unwrap(),
        typed(keysym::RETURN, None, false),
        &mut ctx,
    );
    assert!(np.asks.is_empty(), "Yes closed the prompt");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "edited");
    assert!(!np.dirty());
    assert!(np.save(), "the save took the file's new stamp");
}

#[test]
fn yes_over_a_changed_file_asks_again_when_it_changed_under_the_box() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("list.txt");
    std::fs::write(&path, "milk").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    np.event(MAIN, Event::Pasted("bread, ".into()), &mut test_ctx());
    std::fs::write(&path, "milk, eggs").expect("write");
    np.confirm_then(PendingAction::Quit);
    np.answer_box(Some(0));
    for under_the_box in [Some("milk, eggs, tea"), None, Some("tea")] {
        match under_the_box {
            Some(text) => std::fs::write(&path, text).expect("write"),
            None => std::fs::remove_file(&path).expect("remove"),
        }
        assert!(!np.answer_box(Some(0)).quit);
        assert!(matches!(np.asks.up(), Some((_, Ask::Changed(_)))));
        let now = std::fs::read_to_string(&path).ok();
        assert_eq!(now.as_deref(), under_the_box);
        assert!(np.dirty());
    }
    assert!(np.answer_box(Some(0)).quit, "saved, and the window closes");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "bread, milk");
}

#[test]
fn show_other_text_opens_the_changed_file_in_a_second_window_and_saves_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("list.txt");
    std::fs::write(&path, "milk").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    np.event(MAIN, Event::Pasted("bread, ".into()), &mut test_ctx());
    std::fs::write(&path, "milk, eggs").expect("write");
    np.confirm_then(PendingAction::Quit);
    np.answer_box(Some(0));
    assert!(matches!(np.asks.up(), Some((_, Ask::Changed(_)))));

    let win = box_win(&np);
    let reply = np.event(win, insert('s'), &mut test_ctx());
    assert_eq!(
        reply.spawn,
        [vec![
            "reprise-notepad".into(),
            path.clone().into_os_string()
        ]]
    );
    assert!(
        !reply.quit && !np.pending.is_waiting(),
        "Notepad stays open"
    );
    assert!(np.asks.is_empty());
    assert_eq!(np.edit.text(), "bread, milk");
    assert!(np.dirty());
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "milk, eggs");

    assert!(!np.save());
    assert!(
        matches!(np.asks.up(), Some((_, Ask::Changed(_)))),
        "the next save asks again"
    );
}

#[test]
fn a_save_over_a_file_with_the_bytes_it_was_read_from_asks_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("notes.txt");
    let renumber = |text: &str| {
        let other = tmp.path().join("other");
        std::fs::write(&other, text).expect("write");
        let f = std::fs::File::options()
            .write(true)
            .open(&other)
            .expect("open");
        f.set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1))
            .expect("set mtime");
        std::fs::rename(&other, &path).expect("rename");
    };
    std::fs::write(&path, "mine").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    renumber("mine");
    np.edit = MultiEdit::new("edit");
    np.edit.mark_unsaved();
    assert!(np.save(), "another inode and time, the bytes it read");
    renumber("edit");
    np.edit.mark_unsaved();
    assert!(np.save(), "the bytes it wrote");
    renumber("tide");
    np.edit.mark_unsaved();
    assert!(!np.save(), "other bytes of the same size");
    assert!(matches!(np.asks.up(), Some((_, Ask::Changed(_)))));
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "tide");
}

#[test]
fn a_save_over_an_older_save_put_back_since_the_file_was_opened_again_asks_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("notes.txt");
    std::fs::write(&path, "mine").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    np.edit = MultiEdit::new("anna");
    np.edit.mark_unsaved();
    assert!(np.save());
    std::fs::write(&path, "ben's").expect("write");
    np.open_file(path.clone(), None, crate::opening::Missing::Fails);
    assert_eq!(np.edit.lines(), ["ben's"]);
    std::fs::write(&path, "anna").expect("write");
    np.edit.mark_unsaved();
    assert!(!np.save());
    assert!(matches!(np.asks.up(), Some((_, Ask::Changed(_)))));
}

#[test]
fn a_save_that_failed_with_its_drive_gone_says_why_without_the_errno() {
    let mut np = Notepad::new(None);
    let e = std::io::Error::from_raw_os_error(libc::ENOTCONN);
    np.save_failed(Path::new("/mnt/nas/notes.txt"), &e);
    let (b, _) = np.asks.up().expect("a box");
    let said = format!("notes.txt was not saved.\n{}.", reprisekit::ioerr::why(&e));
    assert_eq!(b.fields.text, said);
    assert!(!said.contains("os error"), "{said}");
}

#[test]
fn a_save_to_a_read_only_or_full_drive_says_so() {
    for (errno, why) in [
        (libc::EROFS, "The drive is read-only."),
        (libc::ENOSPC, "The drive is full."),
    ] {
        let mut np = Notepad::new(None);
        let e = std::io::Error::from_raw_os_error(errno);
        np.save_failed(Path::new("/run/media/ann/DISC/notes.txt"), &e);
        let (b, _) = np.asks.up().expect("a box");
        assert_eq!(b.fields.text, format!("notes.txt was not saved.\n{why}"));
    }
}

#[test]
fn saving_a_file_on_a_read_only_drive_gives_the_drive_as_the_reason() {
    let mut np = Notepad::new(None);
    let path = PathBuf::from("/run/media/ann/DISC/notes.txt");
    let found = crate::saving::Found::ReadOnly(std::io::ErrorKind::ReadOnlyFilesystem);
    assert!(!np.save_found(path, np.format, found));
    let (b, ask) = np.asks.up().expect("a box");
    assert!(matches!(ask, Ask::ReadOnly), "OK opens Save As");
    let first = b.fields.text.lines().next();
    assert_eq!(first, Some("The drive notes.txt is on is read-only."));
}

#[test]
fn a_save_over_a_removed_file_asks_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("notes.txt");
    std::fs::write(&path, "mine").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    std::fs::remove_file(&path).expect("remove");
    np.edit.mark_unsaved();
    assert!(!np.save());
    assert!(matches!(np.asks.up(), Some((_, Ask::Changed(_)))));
    let (b, _) = np.asks.up().expect("the box");
    assert_eq!(b.fields.buttons.len(), 2, "no other text to show");
}

#[test]
fn the_german_strings_translate_the_menus_and_fall_back_to_english() {
    use reprisekit::i18n::Catalog;
    let de = include_str!("../../../../data/locale/de/notepad.ftl");
    let en = include_str!("../locale/en.ftl");
    let c = Catalog::from_texts(&[("de".parse().unwrap(), de), ("en".parse().unwrap(), en)]);
    assert_eq!(c.tr_args("menu-file", &[]), "&Datei");
    assert_eq!(
        c.tr_args("window-title", &[("name", "brief.txt".into())]),
        "brief.txt - Editor"
    );
    assert_eq!(
        c.tr_args("menu-word-wrap", &[]),
        "&Word Wrap",
        "untranslated: English"
    );
}

#[test]
fn word_wrap_folds_long_lines_into_the_box_and_off_draws_as_before() {
    let ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.command(title::FORMAT, row::WORD_WRAP, &ctx);
    np.edit = MultiEdit::new(&"word ".repeat(200));
    let mut before = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    np.draw_main(&mut before, &ctx);
    assert!(np.edit_layout(&ctx).hscroll.is_some());
    let checked = |np: &Notepad| match &np.bar.menus[title::FORMAT][row::WORD_WRAP] {
        MenuItem::Entry { checked, .. } => *checked,
        MenuItem::Separator | MenuItem::Heading(_) => unreachable!(),
    };
    np.command(title::FORMAT, row::WORD_WRAP, &ctx);
    assert!(checked(&np));
    let lay = np.edit_layout(&ctx);
    assert_eq!(lay.hscroll, None);
    assert!(lay.vscroll.is_some(), "the vertical bar stays");
    assert!(lay.total > 1, "{} rows", lay.total);
    np.command(title::FORMAT, row::WORD_WRAP, &ctx);
    assert!(!checked(&np));
    let mut after = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    np.draw_main(&mut after, &ctx);
    assert!(before.pixels == after.pixels);
}

#[test]
fn only_the_window_with_the_keyboard_draws_and_blinks_its_caret() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    let draw = |np: &mut Notepad, ctx: &Ctx| {
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        np.draw_main(&mut c, ctx);
        c
    };
    assert!(
        !np.event(MAIN, Event::Blink, &mut ctx).redraw,
        "a blink without the keyboard redraws nothing"
    );
    let unfocused = draw(&mut np, &ctx);
    np.event(MAIN, Event::Focus(true), &mut ctx);
    assert!(np.event(MAIN, Event::Blink, &mut ctx).redraw);
    assert_ne!(
        draw(&mut np, &ctx).pixels,
        unfocused.pixels,
        "the caret shows with the keyboard"
    );
    np.event(MAIN, Event::Focus(false), &mut ctx);
    assert_eq!(draw(&mut np, &ctx).pixels, unfocused.pixels);
}

/// The selection shows while the window or its Find window holds the keyboard, so a found
/// match stays lit, and hides once the keyboard leaves both.
#[test]
fn the_selection_shows_while_notepad_or_its_find_window_has_the_keyboard() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("one two");
    np.edit.place(multiedit::Pos { line: 0, col: 4 }, false);
    np.edit.place(multiedit::Pos { line: 0, col: 7 }, true);
    np.find = Some(finddlg::find_form(&finddlg::FindFields {
        query: "two".into(),
        match_case: false,
        down: true,
    }));
    let hl = ctx.theme.colors.hilight.argb();
    let lit = |np: &mut Notepad, ctx: &Ctx| {
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        np.draw_main(&mut c, ctx);
        c.pixels.contains(&hl)
    };
    np.event(MAIN, Event::Focus(true), &mut ctx);
    assert!(lit(&mut np, &ctx), "with the keyboard");
    np.event(MAIN, Event::Focus(false), &mut ctx);
    assert!(!lit(&mut np, &ctx), "the keyboard elsewhere");
    let r = np.event(FIND, Event::Focus(true), &mut ctx);
    assert!(r.redraw_all, "Find taking the keyboard redraws the edit");
    assert!(lit(&mut np, &ctx), "Find has the keyboard");
    np.event(FIND, Event::Focus(false), &mut ctx);
    assert!(!lit(&mut np, &ctx), "Find lost it too");
    np.event(FIND, Event::Focus(true), &mut ctx);
    np.find = None;
    assert!(!lit(&mut np, &ctx), "Find closed");
}

#[test]
fn time_date_writes_the_time_then_the_locales_short_date() {
    let at = reprisefs::locale::mktime(2026, 11, 14, 21, 5, 0);
    let stamp = crate::window::local_stamp(at);
    let date = reprisefs::locale::short_date(&reprisefs::locale::localtime(at));
    let time = stamp.strip_suffix(&date).map(str::trim_end);
    let want = if reprisefs::locale::is_12h() {
        "9:05 PM"
    } else {
        "21:05"
    };
    assert_eq!(time, Some(want), "{stamp:?}");
}

/// The window of the box up, which is the last child.
fn box_win(np: &Notepad) -> WinId {
    let win = np.asks.win().expect("a box is up");
    assert_eq!(np.children().last().map(|c| c.id), Some(win));
    win
}

/// The button the box up has the focus on.
fn focus(np: &Notepad) -> usize {
    np.asks.up().expect("a box is up").0.fields.default
}

fn overwriting(np: &Notepad) -> Option<&Path> {
    match np.asks.up() {
        Some((_, Ask::Overwrite(p))) => Some(p),
        _ => None,
    }
}

fn recovered_file(np: &Notepad) -> Option<PathBuf> {
    match np.asks.up() {
        Some((_, Ask::Recovered(c, _))) => Some(c.path().to_path_buf()),
        _ => None,
    }
}

impl Notepad {
    /// Answers the box up with `button`, `None` for Escape and the close box.
    pub(crate) fn answer_box(&mut self, button: Option<usize>) -> Reply {
        let ask = self.asks.close().expect("a box is up");
        self.answered(ask, button).and(self.open_accepted())
    }
}

#[test]
fn save_changes_with_an_error_raised_behind_it_keeps_the_pending_action_and_yes_runs_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("notes.txt");
    std::fs::write(&path, "old").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    np.edit = MultiEdit::new("new");
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    np.confirm_then(PendingAction::Quit);
    assert_eq!(np.asks.len(), 1, "Save changes is asked once");
    np.draw_failed("Too many open files");
    assert!(
        matches!(np.asks.up(), Some((_, Ask::SaveChanges(_)))),
        "the error waits behind Save changes"
    );
    let mut ctx = test_ctx();
    let win = box_win(&np);
    let reply = np.event(win, typed(keysym::RETURN, None, false), &mut ctx);
    assert!(reply.quit, "Yes saved and ran the pending quit");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "new");
    assert!(matches!(np.asks.up(), Some((_, Ask::Error))));
}

#[test]
fn two_recovered_files_ask_in_turn() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let _bin = reprisefs::trash::TempBin::at(tmp.path());
    let dir = tmp.path().join("recovery");
    write_recovery(&dir, 1, "a", &["a"], Format::default()).expect("write");
    write_recovery(&dir, 2, "b", &["b"], Format::default()).expect("write");
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.clone());
    np.offer_recovered();
    assert_eq!(np.asks.len(), 2, "the second waits behind the first");
    let (first, win) = (recovered_file(&np).unwrap(), box_win(&np));
    np.asks.up_mut().unwrap().fields.default = 1;
    np.event(win, typed(keysym::RETURN, None, false), &mut ctx);
    assert!(!first.exists(), "No deleted the first");
    let second = recovered_file(&np).expect("the second is up");
    assert_ne!(box_win(&np), win, "in a fresh window");
    np.answer_box(None);
    assert!(np.asks.is_empty());
    assert!(second.exists(), "closing the box keeps the file");

    write_recovery(&dir, 3, "c", &["c"], Format::default()).expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.clone());
    np.offer_recovered();
    np.answer_box(Some(0));
    let shown = np.edit.text();
    let other = recovered_file(&np).expect("Yes on one offers the other");
    let spawned = np.answer_box(Some(0)).spawn;
    assert_eq!(
        spawned,
        [file::recovered_argv(&other)],
        "in a window of its own"
    );
    assert!(np.asks.is_empty());
    assert_eq!(np.edit.text(), shown);
    assert_eq!(recovered_in(&dir).len(), 2, "both files stay until a save");
}

#[test]
fn yes_on_a_damaged_recovered_file_asks_about_its_copy_before_the_next_offer() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    for (n, name) in [(1, "a"), (2, "b")] {
        let kept = write_recovery(&dir, n, name, &["a"], Format::default()).expect("write");
        std::fs::write(&kept, b"\xFF\xFEa\0\x00\xD8").expect("damage");
    }
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir);
    np.offer_recovered();
    let win = box_win(&np);
    np.answer_box(Some(0));
    assert!(matches!(np.asks.up(), Some((_, Ask::Lossy(..)))));
    assert_ne!(box_win(&np), win, "in a fresh window");
    np.answer_box(Some(0));
    assert_eq!(np.edit.text(), "a\u{FFFD}");
    let other = recovered_file(&np).expect("then the other is offered");
    assert_eq!(
        np.answer_box(Some(0)).spawn,
        [file::recovered_argv(&other)],
        "in a window of its own"
    );
}

#[test]
fn a_recovery_file_one_notepad_offers_or_holds_open_is_not_offered_by_another() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let kept = write_recovery(&dir, 1, "a", &["a"], Format::default()).expect("write");
    let started = || {
        let mut np = Notepad::new(None);
        np.rescue_dir = Some(dir.clone());
        np.offer_recovered();
        np
    };
    let mut first = started();
    assert_eq!(recovered_file(&first), Some(kept.clone()));
    assert!(
        started().asks.is_empty(),
        "the first holds it while it asks"
    );

    first.answer_box(Some(0));
    assert_eq!(first.rescued, Some(Claim::unlocked(&kept)));
    assert!(started().asks.is_empty(), "nor while its text is open");

    drop(first);
    assert_eq!(
        recovered_file(&started()),
        Some(kept),
        "free once it closes"
    );
}

#[test]
fn no_on_a_recovery_file_gone_meanwhile_says_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let _bin = reprisefs::trash::TempBin::at(tmp.path());
    let dir = tmp.path().join("recovery");
    let kept = write_recovery(&dir, 1, "a", &["a"], Format::default()).expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir);
    np.offer_recovered();
    std::fs::remove_file(&kept).expect("remove");
    np.answer_box(Some(1));
    assert!(np.asks.is_empty(), "no error box: {:?}", box_text(&np));
}

#[test]
fn the_overwrite_question_is_withdrawn_when_save_as_closes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let taken = tmp.path().join("taken.txt");
    std::fs::write(&taken, "old").expect("write");
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("new");
    np.saveas = Some(sample_savedlg());
    np.host.folder = Some(np.host.folders.id(tmp.path()));
    np.saveas_accept("taken.txt", &mut test_icons());
    let win = box_win(&np);
    assert_eq!(np.parent(win), Some(SAVEAS), "the question covers Save As");
    np.saveas_outcome(FileEvent::Cancel, &mut test_icons());
    assert!(np.saveas.is_none());
    assert!(np.asks.is_empty(), "the question went with Save As");
    assert_eq!(std::fs::read_to_string(&taken).unwrap(), "old");
}

#[test]
fn an_icon_that_decodes_late_reaches_a_waiting_box() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().to_path_buf();
    write_recovery(&dir, 1, "a", &["a"], Format::default()).expect("write");
    write_recovery(&dir, 2, "b", &["b"], Format::default()).expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir);
    np.offer_recovered();
    assert!(np.asks.iter().all(|(b, _)| b.fields.icon.is_none()));
    np.warn_icon = Some(Canvas::new(32, 32));
    np.prime(&mut test_ctx());
    assert!(
        np.asks.iter().all(|(b, _)| b.fields.icon.is_some()),
        "the box up and the one waiting both have the icon"
    );
}

/// Ctrl+V, Ctrl+S, a file name and Enter typed while the paste is out: once it lands, Save As
/// opens and saves under that name.
#[test]
fn a_name_typed_ahead_of_save_as_during_a_paste_saves_under_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("typed.txt");
    let mut np = Notepad::new(None);
    let mut ctx = test_ctx();
    let mut wait = repriseapp::PasteWait::default();
    let mut asked = Vec::new();
    let boxes = |np: &Notepad| -> Vec<WinId> {
        let kids = np.children().into_iter();
        kids.filter(|c| c.modal).map(|c| c.id).collect()
    };
    let gate = |np: &Notepad, win: WinId| boxes(np).last().copied().filter(|_| win == MAIN);
    let mut send = |np: &mut Notepad,
                    win: WinId,
                    ev: Event,
                    asked: &mut Vec<_>,
                    w: &mut repriseapp::PasteWait| {
        let key = matches!(ev, Event::Key(_) | Event::KeyUp(_));
        if key && gate(np, win).is_some() {
            return;
        }
        if np.event(win, ev, &mut ctx).paste {
            asked.push(w.begin(win));
        }
    };
    let typed = |ch: char| KeyInput {
        sym: ch as u32,
        utf8: Some(ch.to_string()),
        mods: repriseapp::Mods::default(),
        edit: Some(EditKey::Insert(ch.to_string())),
    };
    let ctrl = |ch: char| KeyInput {
        sym: ch as u32,
        utf8: None,
        mods: repriseapp::Mods {
            ctrl: true,
            ..Default::default()
        },
        edit: (ch == 'v').then_some(EditKey::Paste),
    };
    repriseapp::fake_clipboard_text(true);
    let mut keys = vec![ctrl('v'), ctrl('s')];
    keys.extend(path.to_str().expect("utf-8 path").chars().map(typed));
    keys.push(KeyInput {
        sym: keysym::RETURN,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: None,
    });
    for k in keys {
        if let Some(ev) = wait.hold(MAIN, Event::Key(k)) {
            send(&mut np, MAIN, ev, &mut asked, &mut wait);
        }
    }
    repriseapp::fake_clipboard_text(false);
    assert_eq!(asked.len(), 1, "Ctrl+V asked for the clipboard");
    wait.land(asked[0], Some(Event::Pasted("pasted".into())));
    while let Some((win, held)) = wait.pop() {
        let repriseapp::Held::Event(ev) = held else {
            continue;
        };
        let before = boxes(&np);
        let to = wait.aim(win, &ev, gate(&np, win));
        send(&mut np, to, ev, &mut asked, &mut wait);
        wait.opened(&before, &boxes(&np));
    }
    assert!(np.saveas.is_none(), "Enter saved and closed Save As");
    assert_eq!(std::fs::read_to_string(&path).expect("saved"), "pasted");
}

#[test]
fn opened_and_saved_files_go_to_the_recent_files_as_notepad_s() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let xbel = dir.join("recently-used.xbel");
    let (opened, saved_as) = (dir.join("opened.txt"), dir.join("saved.txt"));
    std::fs::write(&opened, "loaded").expect("write");
    let mut np = Notepad::new(None);
    np.recent = Recent::at(DESKTOP, Some(xbel.clone()));
    np.open = Some(sample_filedlg());
    let id = np.host.folders.id(dir);
    np.host.folder = Some(id);
    np.open_outcome(
        FileEvent::Accept(vec!["opened.txt".into()]),
        &mut test_icons(),
    );
    np.recent.settle();
    let mut recent = reprisefs::recent::RecentFiles::at(Some(xbel.clone()));
    assert_eq!(recent.current(10), std::slice::from_ref(&opened));

    std::fs::remove_file(&xbel).expect("remove");
    np.edit = MultiEdit::new("edited");
    np.edit.mark_unsaved();
    assert!(np.save());
    np.saveas = Some(sample_savedlg());
    np.host.folder = Some(id);
    np.saveas_outcome(
        FileEvent::Accept(vec!["saved.txt".into()]),
        &mut test_icons(),
    );
    np.recent.settle();
    let marks = recent.bookmarks().to_vec();
    let mut paths: Vec<_> = marks.iter().map(|b| b.path.clone()).collect();
    paths.sort();
    assert_eq!(paths, [opened, saved_as], "Save and Save As record");
    for b in &marks {
        assert!(
            (b.apps.iter()).any(|(_, exec)| exec.starts_with("'reprise-notepad ")),
            "recorded as Notepad's: {b:?}"
        );
    }
}

#[test]
fn an_alt_letter_no_menu_title_owns_types_nothing() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    let letter = |ch: char, alt| {
        let utf8 = ch.to_string();
        Event::Key(KeyInput {
            sym: ch as u32,
            utf8: Some(utf8.clone()),
            mods: repriseapp::Mods {
                alt,
                ..Default::default()
            },
            edit: reprisekit::textedit::key_for(ch as u32, false, false, Some(&utf8)),
        })
    };
    np.event(MAIN, letter('q', true), &mut ctx);
    assert_eq!(np.edit.text(), "", "Alt+Q types nothing");
    assert!(!np.dirty());
    np.event(MAIN, letter('q', false), &mut ctx);
    assert_eq!(np.edit.text(), "q");
}

#[test]
fn a_window_reopens_with_its_files_absolute_path_and_an_untitled_one_with_none() {
    assert_eq!(Notepad::new(None).reopen(MAIN), None);
    let mut np = Notepad::new(None);
    np.path = Some(PathBuf::from("/d/a b.txt"));
    assert_eq!(np.reopen(MAIN).as_deref(), Some("/d/a b.txt"));
    np.path = Some(PathBuf::from("notes.txt"));
    let cwd = std::env::current_dir().unwrap();
    assert_eq!(
        np.reopen(MAIN),
        cwd.join("notes.txt").to_str().map(String::from)
    );
    assert_eq!(
        np.reopen(repriseapp::about::ABOUT),
        None,
        "only the main window"
    );
}

fn enter() -> Event {
    typed(keysym::RETURN, None, false)
}

#[test]
fn page_setup_ok_keeps_the_page_in_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut np = Notepad::new(None);
    np.settings_path = Some(dir.path().join("notepad.toml"));
    let mut ctx = test_ctx();
    np.command(title::FILE, row::PAGE_SETUP, &ctx);
    let win = repriseapp::print::PAGE_SETUP;
    assert!(
        np.children().iter().any(|c| c.id == win),
        "Page Setup opens as a child"
    );
    np.event(win, typed(keysym::DOWN, None, false), &mut ctx);
    np.event(win, enter(), &mut ctx);
    assert!(np.children().is_empty(), "OK closes it");
    written(&np);
    let kept = settings::load(np.settings_path.as_ref().unwrap());
    assert_eq!(kept.page.as_ref(), Some(&np.printing.setup));
}

#[test]
fn page_setup_keeps_the_header_and_footer_and_a_footer_that_is_no_text_reads_as_none() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notepad.toml");
    let s = Settings {
        page: Some(PageSetup {
            header: "&f".into(),
            footer: "Page &p".into(),
            ..PageSetup::default()
        }),
        ..Settings::default()
    };
    settings::save(&path, &s);
    let page = settings::load(&path).page.unwrap();
    assert_eq!(
        (page.header.as_str(), page.footer.as_str()),
        ("&f", "Page &p")
    );
    std::fs::write(&path, "[page]\nheader = \"&d\"\nfooter = 5\n").unwrap();
    let page = settings::load(&path).page.unwrap();
    assert_eq!((page.header.as_str(), page.footer.as_str()), ("&d", ""));
}

#[test]
fn page_setup_offers_the_header_and_footer() {
    let mut np = Notepad::new(None);
    let ctx = test_ctx();
    np.command(title::FILE, row::PAGE_SETUP, &ctx);
    let win = repriseapp::print::PAGE_SETUP;
    let f = np.printing.drop_form(win).expect("Page Setup is open").form;
    assert!(f.item(pagesetup::HEADER).is_some() && f.item(pagesetup::FOOTER).is_some());
}

#[test]
fn a_bad_page_value_drops_only_that_value_and_keeps_the_other_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notepad.toml");
    let text = "font = \"Mono\"\nsize = 14\n[page]\npaper = \"na_legal_8.5x14in\"\n\
                landscape = \"yes\"\nmargins = [10, 10, 10]\n";
    std::fs::write(&path, text).unwrap();
    let s = settings::load(&path);
    assert_eq!((s.font.as_str(), s.size), ("Mono", 14));
    let page = s.page.expect("the page block is kept");
    assert_eq!(page.paper, "na_legal_8.5x14in");
    assert!(
        !page.landscape,
        "a landscape that is no bool reads as portrait"
    );
    assert!(
        page.fits(),
        "margins that are no four numbers read as the defaults"
    );
    std::fs::write(
        &path,
        "size = 9\n[page]\nmargins = [0, 0, 200000, 200000]\n",
    )
    .unwrap();
    let page = settings::load(&path).page.unwrap();
    assert!(
        page.fits(),
        "margins with no room between them read as the defaults"
    );
}

/// `notes.txt` holding "old", read-only, in a fresh folder; None under root, which writes
/// through any mode.
fn read_only_notes() -> Option<(tempfile::TempDir, PathBuf)> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("notes.txt");
    std::fs::write(&path, "old").expect("write");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).expect("chmod");
    let writable = std::fs::OpenOptions::new().write(true).open(&path).is_ok();
    (!writable).then_some((tmp, path))
}

#[test]
fn saving_a_read_only_file_says_so_and_ok_opens_save_as_on_its_name() {
    let Some((tmp, path)) = read_only_notes() else {
        return;
    };
    let mut np = Notepad::new(Some(path.clone()));
    np.edit = MultiEdit::new("new");
    np.edit.mark_unsaved();
    np.command(title::FILE, row::SAVE, &test_ctx());
    let (b, ask) = np.asks.up().expect("a box");
    assert!(matches!(ask, Ask::ReadOnly));
    assert!(b.fields.text.starts_with("notes.txt is read-only.\n"));
    np.answer_box(Some(0));
    let dlg = np.saveas.as_ref().expect("OK opens Save As");
    assert_eq!(dlg.file_name(), "notes.txt");
    let folder = np.host.folder.and_then(|id| np.host.folders.path(id));
    assert_eq!(folder, Some(tmp.path()));
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "old");
}

#[test]
fn close_yes_on_a_read_only_file_waits_on_save_as_and_quits_once_saved() {
    let Some((tmp, path)) = read_only_notes() else {
        return;
    };
    let mut np = Notepad::new(Some(path));
    np.edit = MultiEdit::new("new");
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    let reply = np.answer_box(Some(0));
    assert!(!reply.quit);
    assert!(matches!(np.asks.up(), Some((_, Ask::ReadOnly))));
    assert!(np.pending.is_waiting());
    np.answer_box(Some(0));
    assert!(np.saveas.is_some() && np.pending.is_waiting());
    let reply = np.saveas_accept("kept.txt", &mut test_icons());
    assert!(reply.quit, "the quit runs once Save As writes");
    let kept = tmp.path().join("kept.txt");
    assert_eq!(std::fs::read_to_string(&kept).expect("written"), "new");
}

#[test]
fn escape_on_the_read_only_box_drops_the_pending_quit() {
    let Some((_tmp, path)) = read_only_notes() else {
        return;
    };
    let mut np = Notepad::new(Some(path));
    np.edit = MultiEdit::new("new");
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    np.answer_box(Some(0));
    let reply = np.answer_box(None);
    assert!(!reply.quit && !np.pending.is_waiting() && np.saveas.is_none());
    assert!(np.dirty());
}

#[test]
fn save_as_onto_a_read_only_file_says_so_before_asking_to_replace_it() {
    let Some((tmp, path)) = read_only_notes() else {
        return;
    };
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("new");
    np.saveas_dialog();
    let id = np.host.folders.id(tmp.path());
    np.host.folder = Some(id);
    np.saveas_accept("notes.txt", &mut test_icons());
    let (b, ask) = np.asks.up().expect("a box");
    assert!(matches!(ask, Ask::Error));
    assert!(b.fields.text.starts_with("notes.txt is read-only.\n"));
    assert!(np.saveas.is_some());
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "old");
}

#[test]
fn saving_a_copy_out_of_a_zip_asks_to_update_it_and_no_opens_save_as() {
    let Some((tmp, path)) = read_only_notes() else {
        return;
    };
    let mut np = Notepad::new(Some(path.clone()));
    np.zip_entry = Some((tmp.path().join("Docs.zip"), "2026/notes.txt".into(), false));
    np.edit = MultiEdit::new("new");
    np.edit.mark_unsaved();
    assert!(!np.save());
    let (b, ask) = np.asks.up().expect("a box");
    assert!(matches!(ask, Ask::Update));
    assert_eq!(
        b.fields.text,
        "notes.txt came out of the compressed folder Docs.zip.\n\
         Do you want to update Docs.zip with your changes?"
    );
    assert_eq!(b.fields.buttons, ["&Yes", "&No", "Cancel"]);
    np.answer_box(Some(1));
    let dlg = np.saveas.as_ref().expect("No opens Save As");
    assert_eq!(dlg.file_name(), "notes.txt");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "old");
}

#[test]
fn a_save_while_the_zip_is_read_says_so_and_a_later_one_takes_it_in() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("notes.txt");
    std::fs::write(&path, "old").expect("write");
    let zip = tmp.path().join("Docs.zip");
    let mut np = Notepad::new(Some(path.clone()));
    let (read, rx) = std::sync::mpsc::channel();
    np.origin_read = Some((zip.clone(), rx));
    np.edit = MultiEdit::new("new");
    np.edit.mark_unsaved();
    assert!(!np.save());
    let (b, ask) = np.asks.up().expect("a box");
    assert!(matches!(ask, Ask::ReadOnly));
    assert_eq!(
        b.fields.text,
        "notes.txt came out of the compressed folder Docs.zip, which Reprise is still reading.\n\
         Try saving again in a moment, or click OK to save your changes under another name or \
         in another folder."
    );
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "old",
        "a writable copy too"
    );
    let entry = ZipOrigin::Updatable(zip.clone(), "notes.txt".into());
    read.send(Some(entry)).unwrap();
    np.origin_known();
    assert_eq!(np.zip_entry, Some((zip, "notes.txt".into(), false)));
}

#[test]
fn a_zip_read_after_save_changes_went_up_asks_to_update_it_after_yes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("notes.txt");
    std::fs::write(&path, "old").expect("write");
    let zip = tmp.path().join("Docs.zip");
    let mut np = Notepad::new(Some(path.clone()));
    let (read, rx) = std::sync::mpsc::channel();
    np.origin_read = Some((zip.clone(), rx));
    np.edit = MultiEdit::new("new");
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    let (b, ask) = np.asks.up().expect("Save changes");
    assert!(matches!(ask, Ask::SaveChanges(_)));
    assert_eq!(
        b.fields.text,
        "The text in the notes.txt file has changed.\nDo you want to save the changes?"
    );
    read.send(Some(ZipOrigin::Updatable(zip, "notes.txt".into())))
        .unwrap();
    np.answer_box(Some(0));
    let (_, ask) = np.asks.up().expect("a box naming the zip");
    assert!(
        matches!(ask, Ask::Update),
        "a Yes to a box not naming the zip does not update it"
    );
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "old");
}

#[test]
fn closing_a_copy_out_of_a_locked_zip_says_once_it_cannot_update_it_and_opens_save_as() {
    let Some((tmp, path)) = read_only_notes() else {
        return;
    };
    let mut np = Notepad::new(Some(path.clone()));
    np.locked_zip = Some(tmp.path().join("Locked.zip"));
    np.edit = MultiEdit::new("new");
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    let (b, ask) = np.asks.up().expect("Save changes");
    assert!(matches!(ask, Ask::SaveChanges(_)));
    assert_eq!(
        b.fields.text,
        "The text in the notes.txt file has changed.\nDo you want to save the changes?"
    );
    np.answer_box(Some(0));
    let (b, ask) = np.asks.up().expect("a box saying why");
    assert!(matches!(ask, Ask::ReadOnly));
    assert_eq!(
        b.fields.text,
        "notes.txt came out of the password-protected compressed folder Locked.zip, which \
         cannot be updated.\nClick OK to save your changes under another name or in another \
         folder."
    );
    np.answer_box(Some(0));
    assert!(np.asks.up().is_none(), "nothing more is asked");
    let dlg = np.saveas.as_ref().expect("OK opens Save As");
    assert_eq!(dlg.file_name(), "notes.txt");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "old");
}

#[test]
fn yes_to_updating_a_zip_says_why_it_cannot_be_written_and_drops_the_quit() {
    let Some((tmp, path)) = read_only_notes() else {
        return;
    };
    let zip = tmp.path().join("Docs.zip");
    std::fs::write(&zip, "not a zip").expect("write");
    let mut np = Notepad::new(Some(path.clone()));
    np.zip_entry = Some((zip.clone(), "notes.txt".into(), false));
    np.edit = MultiEdit::new("new");
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    np.answer_box(Some(0));
    assert!(np.zip_save.running(), "the save runs on a job");
    let reply = finish_zip_save(&mut np);
    assert!(!reply.quit);
    let (b, ask) = np.asks.up().expect("an error box");
    assert!(matches!(ask, Ask::Error));
    assert_eq!(
        b.fields.text,
        "Cannot update Docs.zip: only a zip compressed folder can be written into."
    );
    assert!(!np.pending.is_waiting());
    assert!(np.edit.modified(), "the changes are kept");
    assert_eq!(std::fs::read(&zip).expect("read"), b"not a zip");
}

#[test]
fn cancel_on_saving_a_copy_out_of_a_zip_drops_the_quit_and_writes_nothing() {
    let Some((tmp, path)) = read_only_notes() else {
        return;
    };
    let mut np = Notepad::new(Some(path.clone()));
    np.zip_entry = Some((tmp.path().join("Docs.zip"), "notes.txt".into(), false));
    np.edit = MultiEdit::new("new");
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    let reply = np.answer_box(Some(2));
    assert!(!reply.quit && np.asks.up().is_none() && np.saveas.is_none());
    assert!(!np.pending.is_waiting());
    assert!(!np.zip_save.running());
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "old");
}

/// Waits for the save into a zip to end, as its wakes do.
fn finish_zip_save(np: &mut Notepad) -> Reply {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if let Woke::Ended(ended) = np.zip_save.wake() {
            return np.zip_saved(ended);
        }
        assert!(std::time::Instant::now() < until, "the save ends");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// A zip holding `notes.txt`, the file beside it.
fn zip_of(dir: &std::path::Path) -> PathBuf {
    let zip = dir.join("Docs.zip");
    let made = std::process::Command::new("bsdtar")
        .args(["-c", "--format", "zip", "-f"])
        .arg(&zip)
        .arg("-C")
        .arg(dir)
        .arg("notes.txt")
        .status()
        .expect("bsdtar");
    assert!(made.success());
    zip
}

/// What the file `notes.txt` of `zip` holds.
fn held(zip: &std::path::Path) -> Vec<u8> {
    let argv = reprisefs::archive::open_argv(zip, std::path::Path::new("notes.txt"));
    let out = std::process::Command::new(&argv[0])
        .args(&argv[1..])
        .output()
        .expect("bsdtar");
    out.stdout
}

#[test]
fn closing_a_changed_copy_out_of_a_zip_asks_once_and_yes_saves_into_the_zip_then_quits() {
    let Some((tmp, path)) = read_only_notes() else {
        return;
    };
    let zip = zip_of(tmp.path());
    let mut np = Notepad::new(Some(path.clone()));
    np.zip_entry = Some((zip.clone(), "notes.txt".into(), false));
    np.edit = MultiEdit::new("new");
    np.edit.mark_unsaved();
    np.confirm_then(PendingAction::Quit);
    let (b, ask) = np.asks.up().expect("a box");
    assert!(matches!(ask, Ask::SaveChanges(_)));
    assert_eq!(
        b.fields.text,
        "The text in the notes.txt file has changed.\n\
         Do you want to update the compressed folder Docs.zip with the changes?"
    );
    let reply = np.answer_box(Some(0));
    assert!(np.asks.up().is_none(), "no second box");
    assert!(!reply.quit, "the quit waits on the save");
    assert!(np.zip_save.running() && np.edit.modified());
    let mut ctx = test_ctx();
    np.open_find();
    np.event(FIND, key(keysym::F5), &mut ctx);
    np.event(MAIN, key(keysym::F5), &mut ctx);
    assert_eq!(
        np.edit.text(),
        "new",
        "no window edits the text while it saves"
    );
    assert!(!np.update_zip(), "a second save waits for the first");
    let reply = finish_zip_save(&mut np);
    assert!(reply.quit, "the quit runs once the zip holds the save");
    assert!(!np.edit.modified());
    assert_eq!(held(&zip), b"new");
}

#[test]
fn after_one_yes_to_updating_the_zip_later_saves_update_it_without_asking() {
    let Some((tmp, path)) = read_only_notes() else {
        return;
    };
    let zip = zip_of(tmp.path());
    let mut np = Notepad::new(Some(path.clone()));
    np.zip_entry = Some((zip.clone(), "notes.txt".into(), false));
    np.edit = MultiEdit::new("one");
    np.edit.mark_unsaved();
    assert!(!np.save());
    assert!(matches!(np.asks.up(), Some((_, Ask::Update))));
    np.answer_box(Some(0));
    finish_zip_save(&mut np);
    assert_eq!(held(&zip), b"one");
    np.edit = MultiEdit::new("two");
    np.edit.mark_unsaved();
    np.save();
    assert!(np.asks.up().is_none(), "the second save asks nothing");
    assert!(np.zip_save.running(), "it updates the zip");
    finish_zip_save(&mut np);
    assert_eq!(held(&zip), b"two");
    let stamp = Stamp::of(&path);
    np.show_document("other", Format::default(), Some(path), stamp);
    np.zip_entry = Some((zip, "notes.txt".into(), false));
    np.edit.mark_unsaved();
    np.save();
    assert!(
        matches!(np.asks.up(), Some((_, Ask::Update))),
        "another document asks again"
    );
}

#[test]
fn every_control_in_the_window_has_a_name() {
    let mut np = Notepad::new(None);
    let ctx = test_ctx();
    let mut tree = Tree::window("Notepad", ctx.size);
    np.access(MAIN, &mut tree, &ctx);
    assert_eq!(tree.unnamed(), Vec::<String>::new());
    let edit = tree.get(tree.focus()).unwrap();
    assert_eq!(edit.label(), Some(tr!("edit-name").as_str()));
}

/// Set in the child [`rerun`] runs a test in.
pub(crate) const CHILD: &str = "NOTEPAD_DEAD_HOME_CHILD";

/// A child process gets a test run here: in the child, true; in the parent, reruns test `name` in
/// a child, fails it if the child is still running after [`HANG`], and returns false.
fn in_child(name: &str) -> bool {
    rerun(&format!("tests::{name}"), &[])
}

/// [`in_child`] for the test at `test`, its path in the crate, with the child's command line
/// after `wrap`.
pub(crate) fn rerun(test: &str, wrap: &[&str]) -> bool {
    use std::io::Write;
    use std::time::{Duration, Instant};
    const HANG: Duration = Duration::from_secs(30);
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let out = tempfile::NamedTempFile::new().expect("a temp file");
    let exe = std::env::current_exe().expect("this test");
    let mut command = match wrap.split_first() {
        Some((program, args)) => {
            let mut c = std::process::Command::new(program);
            c.args(args).arg(exe);
            c
        }
        None => std::process::Command::new(exe),
    };
    let mut child = command
        .args(["--exact", test])
        .env(CHILD, "1")
        .stdout(out.reopen().expect("reopen"))
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("rerun the test");
    let until = Instant::now() + HANG;
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{test} hung on the stopped home");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let printed = std::fs::read_to_string(out.path()).unwrap_or_default();
    assert!(status.success(), "the child failed:\n{printed}");
    assert!(printed.contains("1 passed"), "the child ran the test");
    // Past libtest's capture, so a passing run's log shows a skip in the child.
    for skip in printed.lines().filter(|l| l.starts_with("skipped: ")) {
        let _ = writeln!(std::io::stderr(), "{skip}");
    }
    false
}

/// Holds `np`'s home worker on a job it gave up on, as a home whose mount stopped answering
/// does; the returned sender lets it go.
pub(crate) fn stop_home(np: &mut Notepad) -> std::sync::mpsc::Sender<()> {
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let held = np.home().send(move || {
        let _ = gate.recv();
    });
    assert_eq!(held.wait(std::time::Duration::ZERO), None);
    go
}

/// The settings file blocks its reader (a FIFO) and the home worker is stuck: the start reads
/// nothing on the loop, keeps the defaults and never writes the file it did not read.
#[test]
fn a_start_on_a_home_that_does_not_answer_waits_for_nothing() {
    if !in_child("a_start_on_a_home_that_does_not_answer_waits_for_nothing") {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("notepad.toml");
    let made = std::process::Command::new("mkfifo").arg(&path).status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo");
    let dir = tmp.path().join("recovery");
    write_recovery(&dir, 1, "a", &["a"], Format::default()).expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir);
    np.settings_path = Some(path);
    let _go = stop_home(&mut np);
    np.load_settings();
    np.offer_recovered();
    assert_eq!(np.settings_path, None, "the unread file is never written");
    assert!(np.asks.is_empty(), "the files wait for the next start");
}

/// Yes on recovered text while the home does not answer: the text opens on the wake its read
/// lands on, not before.
#[test]
fn yes_on_recovered_text_on_a_home_that_does_not_answer_opens_it_once_read() {
    use std::time::{Duration, Instant};
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let kept = write_recovery(&dir, 1, "a", &["kept"], Format::default()).expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir);
    let go = stop_home(&mut np);
    np.open_recovered(kept.clone(), None);
    assert_eq!(np.edit.text(), "", "nothing read on the loop");
    assert!(np.take_recovering().is_none());

    go.send(()).expect("release");
    let until = Instant::now() + Duration::from_secs(30);
    while np.take_recovering().is_none() {
        assert!(Instant::now() < until, "the read never landed");
        std::thread::yield_now();
    }
    assert_eq!(np.edit.text(), "kept");
    assert_eq!(np.rescued, Some(Claim::unlocked(&kept)));
}

/// A recovery file too large to read whole is opened and its first page read in the job that
/// read it, never on the loop: one gone once the job ended still opens.
#[test]
fn yes_on_a_recovery_file_too_large_to_read_whole_pages_it_off_the_loop() {
    use std::time::{Duration, Instant};
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let kept =
        write_recovery(&dir, 1, "huge", &["first", "second"], Format::default()).expect("write");
    let sparse = std::fs::OpenOptions::new()
        .write(true)
        .open(&kept)
        .expect("open");
    sparse.set_len(MAX_RECOVERED_BYTES + 1).expect("grow");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir);
    let go = stop_home(&mut np);
    np.open_recovered(kept.clone(), None);
    assert!(np.take_recovering().is_none());

    go.send(()).expect("release");
    let behind = np.home().send(|| ());
    assert_eq!(behind.recv(), Some(()), "the read job ended");
    std::fs::remove_file(&kept).expect("remove");
    let until = Instant::now() + Duration::from_secs(30);
    while np.take_recovering().is_none() {
        assert!(Instant::now() < until, "the read never landed");
        std::thread::yield_now();
    }
    assert_eq!(box_text(&np), None);
    assert!(np.edit.is_read_only());
    assert_eq!(np.edit.lines()[0], "first");
    assert_eq!(np.rescued, Some(Claim::unlocked(&kept)));
}

/// A dirty Notepad rescuing into `dir`, its write held until the sender sends.
fn rescuing(dir: &Path) -> (Notepad, std::sync::mpsc::Sender<()>) {
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.to_path_buf());
    np.edit = MultiEdit::new("unsaved");
    np.edit.mark_unsaved();
    let (go, gate) = std::sync::mpsc::channel::<()>();
    np.rescue_gate = Some(gate);
    (np, go)
}

/// The rescue waits for a recovery dir that answers late, past a job held on the home worker.
#[test]
fn a_rescue_waits_for_a_slow_recovery_dir_past_a_held_home_job() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let (mut np, go) = rescuing(&dir);
    let _held = stop_home(&mut np);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let _ = go.send(());
    });
    np.rescue_within(std::time::Duration::from_secs(20));
    let kept = recovered_in(&dir);
    assert_eq!(kept.len(), 1, "the text reached the recovery dir");
    assert_eq!(
        document::read_text_as(&kept[0], None).expect("read").0,
        "unsaved"
    );
}

/// A recovery dir that does not answer holds the dying process no longer than its wait; the
/// text lands once the dir answers, if the process still runs.
#[test]
fn a_rescue_on_a_recovery_dir_that_does_not_answer_ends_within_its_wait() {
    use std::time::{Duration, Instant};
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let (mut np, go) = rescuing(&dir);
    let start = Instant::now();
    np.rescue_within(Duration::from_millis(50));
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the rescue held the process"
    );
    assert!(recovered_in(&dir).is_empty());

    go.send(()).expect("release");
    let until = Instant::now() + Duration::from_secs(30);
    while recovered_in(&dir).is_empty() {
        assert!(Instant::now() < until, "the text never landed");
        std::thread::yield_now();
    }
}

/// Quit while a settings write is out hides the window, and the wake that lands it quits.
#[test]
fn quit_waits_hidden_for_a_settings_write_still_out() {
    use std::time::{Duration, Instant};
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("notepad.toml");
    let mut np = Notepad::new(None);
    np.settings_path = Some(path.clone());
    let go = stop_home(&mut np);
    np.settings.word_wrap = true;
    np.save_settings();
    let reply = np.confirm_then(PendingAction::Quit);
    assert!(!reply.quit, "a write is out");
    assert!(np.hidden());

    go.send(()).expect("release");
    let mut ctx = test_ctx();
    let until = Instant::now() + Duration::from_secs(30);
    while !np.event(MAIN, Event::Wake, &mut ctx).quit {
        assert!(Instant::now() < until, "the close never ended");
        std::thread::yield_now();
    }
    assert!(settings::load(&path).word_wrap, "the write landed");
}

/// No on an Untitled document's recovered text reads nothing on the loop: the refusal names it by
/// the first line the prompt quoted, though the file holds other text by then. A FIFO cannot
/// stand in for the stopped home here, as a recovery file is read only when it is a regular file.
#[test]
fn no_on_untitled_recovered_text_names_it_without_a_read_on_the_loop() {
    use std::time::{Duration, Instant};
    let tmp = tempfile::tempdir().expect("tempdir");
    let _bin = reprisefs::trash::TempBin::at(tmp.path());
    let dir = tmp.path().join("recovery");
    let untitled = tr!("untitled");
    let kept =
        write_recovery(&dir, 1, &untitled, &["dear diary"], Format::default()).expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir);
    np.offer_recovered();
    std::fs::write(&kept, "other text").expect("rewrite");
    std::fs::write(tmp.path().join("Trash"), "a file where the bin would be").expect("write");
    let go = stop_home(&mut np);
    let start = Instant::now();
    np.answer_box(Some(1));
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "No waited on the home"
    );

    go.send(()).expect("release");
    let until = Instant::now() + Duration::from_secs(30);
    while !np.take_recycled() {
        assert!(Instant::now() < until, "the refusal never came");
        std::thread::yield_now();
    }
    let told = (np.asks.iter())
        .any(|(b, ask)| matches!(ask, Ask::Error) && b.fields.text.contains("dear diary"));
    assert!(told, "the refusal quotes the first line");
}

#[test]
fn a_drag_or_a_shift_pick_is_offered_as_the_primary_selection_and_a_middle_click_pastes() {
    let mut ctx = test_ctx();
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("hello world\nsecond");
    let i = np.edit_layout(&ctx).inner;
    let mods = repriseapp::Mods::default();
    let (start, end) = ((i.x + 1, i.y + 1), (i.right() - 2, i.y + 1));
    let press = |(x, y), button| PointerInput::Press {
        x,
        y,
        button,
        time: 0,
        mods,
    };
    np.pointer(press(start, BTN_LEFT), &ctx);
    let moved = np.pointer(PointerInput::Motion { x: end.0, y: end.1 }, &ctx);
    assert_eq!(
        moved.copy_primary, None,
        "the drag offers nothing until it ends"
    );
    let release = PointerInput::Release {
        x: end.0,
        y: end.1,
        button: BTN_LEFT,
        mods,
    };
    let released = np.pointer(release, &ctx);
    assert_eq!(released.copy_primary.as_deref(), Some("hello world"));

    let shift = repriseapp::Mods {
        shift: true,
        ..mods
    };
    let held = |sym| KeyInput {
        sym,
        utf8: None,
        mods: shift,
        edit: None,
    };
    let down = np.main_event(Event::Key(held(keysym::DOWN)), &mut ctx);
    assert_eq!(down.copy_primary, None, "a held arrow offers nothing");
    let shift_up = np.main_event(Event::KeyUp(held(keysym::SHIFT_L)), &mut ctx);
    assert_eq!(
        shift_up.copy_primary.as_deref(),
        Some("hello world\nsecond"),
        "letting Shift go offers it"
    );

    assert!(np.pointer(press(start, BTN_MIDDLE), &ctx).paste_primary);
    np.main_event(Event::PastedPrimary("hi ".into()), &mut ctx);
    assert_eq!(np.edit.text(), "hi hello world\nsecond");

    let opts = multiedit::FindOpts {
        match_case: false,
        down: true,
    };
    np.last_query = Some(("second".into(), opts));
    assert!(np.find_next());
    let released = np.pointer(release, &ctx);
    assert_eq!(released.copy_primary, None, "a Find match is no pick");
}

#[test]
fn super_g_types_nothing() {
    let mut np = Notepad::new(None);
    let mut ctx = test_ctx();
    np.event(MAIN, Event::Focus(true), &mut ctx);
    let g = KeyInput {
        sym: 0x67,
        utf8: Some("g".into()),
        mods: repriseapp::Mods::default(),
        edit: Some(EditKey::Insert("g".into())),
    };
    np.event(MAIN, Event::SuperKey(g.clone()), &mut ctx);
    assert_eq!(np.edit.text(), "", "Super+G types nothing");
    np.event(MAIN, Event::Key(g), &mut ctx);
    assert_eq!(np.edit.text(), "g");
}

#[test]
fn find_next_from_the_find_window_scrolls_the_match_to_the_main_windows_bottom_row() {
    let mut ctx = test_ctx();
    let main = ctx.size;
    let mut np = Notepad::new(None);
    let text: String = (0..200).map(|n| format!("line {n}\n")).collect();
    np.edit = MultiEdit::new(&text);
    np.event(MAIN, Event::Resized, &mut ctx);
    np.last_query = Some((
        "line 150".into(),
        multiedit::FindOpts {
            match_case: false,
            down: true,
        },
    ));
    np.open_find();
    ctx.size = (547, 158);
    np.event(FIND, key(keysym::RETURN), &mut ctx);
    ctx.size = main;
    assert_eq!(np.edit.caret().line, 150);
    let rows = np.edit_layout(&ctx).rows;
    assert_eq!(
        np.view.top + rows - 1,
        150,
        "the match is on the bottom row"
    );
}

/// A Notepad with its status bar shown and the CP1250 file `path` read as CP1252.
fn misread(path: &Path) -> Notepad {
    std::fs::write(path, b"\xb3").expect("write");
    let mut np = Notepad::new(None);
    np.status_bar = true;
    np.open_file(path.into(), Some(Encoding::Cp1252), opening::Missing::New);
    assert_eq!(np.edit.text(), "\u{b3}");
    np
}

fn press_encoding(np: &mut Notepad, ctx: &mut Ctx) {
    let (bar, r) = np.status(ctx).expect("a status bar");
    let p = statusbar::layout(&bar, r, ctx.theme.text)[window::ENCODING_PANEL];
    let press = PointerInput::Press {
        x: p.x + p.width / 2,
        y: p.y + p.height / 2,
        button: BTN_LEFT,
        time: 0,
        mods: Default::default(),
    };
    np.event(MAIN, Event::Pointer(press), ctx);
}

fn pick_cp1250(np: &mut Notepad, ctx: &mut Ctx) {
    press_encoding(np, ctx);
    assert!(np.context.is_some(), "the encodings are listed");
    let row = READ_AS.iter().position(|r| r.1 == Encoding::Cp1250);
    for _ in 0..=row.expect("a row") {
        np.event(MAIN, key(keysym::DOWN), ctx);
    }
    np.event(MAIN, key(keysym::RETURN), ctx);
    assert!(np.context.is_none());
}

#[test]
fn the_status_bars_encoding_reads_the_file_again_in_the_one_picked() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let mut ctx = test_ctx();
    let mut np = misread(&path);
    pick_cp1250(&mut np, &mut ctx);
    assert_eq!(np.edit.text(), "\u{142}");
    assert_eq!(np.format.encoding, Encoding::Cp1250);
    assert_eq!(np.path.as_deref(), Some(path.as_path()));
    assert!(!np.dirty());
}

#[test]
fn format_read_again_as_marks_the_encoding_and_reads_the_file_in_the_one_picked() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ctx = test_ctx();
    let marked = |rows: &[MenuItem]| -> Vec<String> {
        let marks = rows.iter().filter_map(|r| match r {
            MenuItem::Entry {
                label,
                radio: true,
                checked: true,
                ..
            } => Some(label.clone()),
            _ => None,
        });
        marks.collect()
    };
    let mut np = Notepad::new(None);
    np.sync_menus();
    let greyed = |np: &Notepad| {
        let row = &np.bar.menus[title::FORMAT][row::READ_AGAIN];
        matches!(row, MenuItem::Entry { enabled: false, .. })
    };
    assert!(greyed(&np), "no file to read again");

    let mut np = misread(&tmp.path().join("a.txt"));
    np.sync_menus();
    assert!(!greyed(&np));
    let rows = |np: &Notepad| {
        let format = &np.bar.menus[title::FORMAT];
        format.child(row::READ_AGAIN).expect("encodings").to_vec()
    };
    assert_eq!(marked(&rows(&np)), [shown_encoding("cp1252")]);
    let cp1250 = READ_AS.iter().position(|r| r.1 == Encoding::Cp1250);
    np.chosen(
        title::FORMAT,
        &[row::READ_AGAIN, cp1250.expect("a row")],
        &ctx,
    );
    assert_eq!(np.edit.text(), "\u{142}");
    np.sync_menus();
    assert_eq!(marked(&rows(&np)), [shown_encoding("cp1250")]);
}

#[test]
fn a_file_saved_as_utf8_before_it_is_read_again_is_not_read_in_the_encoding_picked() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    let mut ctx = test_ctx();
    let mut np = misread(&path);
    np.event(MAIN, Event::Pasted("\u{142}".into()), &mut ctx);
    pick_cp1250(&mut np, &mut ctx);
    np.answer_box(Some(0));
    assert!(matches!(np.asks.up(), Some((_, Ask::Unheld(None)))));
    np.answer_box(Some(0));
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "\u{142}\u{b3}"
    );
    assert_eq!(np.edit.text(), "\u{142}\u{b3}");
    assert_eq!(np.format.encoding, Encoding::Utf8);
}

#[test]
fn reading_the_file_again_asks_about_unsaved_changes_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut ctx = test_ctx();
    for (button, text) in [(None, "x\u{b3}"), (Some(1), "\u{142}")] {
        let mut np = misread(&tmp.path().join("a.txt"));
        np.event(MAIN, Event::Pasted("x".into()), &mut ctx);
        pick_cp1250(&mut np, &mut ctx);
        assert_eq!(np.edit.text(), "x\u{b3}", "nothing goes before the answer");
        let Some((_, Ask::SaveChanges(asked))) = np.asks.up() else {
            panic!("Save changes is not up");
        };
        let asked = asked.clone();
        np.asks.withdraw(|_| true);
        np.savechanges_answered(asked, button);
        assert_eq!(np.edit.text(), text, "{button:?}");
    }
}

#[test]
fn the_encoding_opens_nothing_without_a_file_and_is_a_button_with_one() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut ctx = test_ctx();
    let button = |np: &Notepad, ctx: &Ctx| {
        let mut tree = Tree::window("", ctx.size);
        np.access_main(&mut tree, ctx);
        let name = shown_encoding("cp1252");
        tree.find(reprisekit::access::accesskit::Role::Button, &name)
            .is_some()
    };
    let np = misread(&tmp.path().join("a.txt"));
    assert!(button(&np, &ctx));
    let mut np = Notepad::new(None);
    np.status_bar = true;
    press_encoding(&mut np, &mut ctx);
    assert!(np.context.is_none());
    assert!(!button(&np, &ctx));
}

#[test]
fn replace_all_says_how_many_it_replaced_or_that_there_is_none() {
    let ctx = test_ctx();
    for (text, says) in [
        ("omega Omega omega", "3 occurrences were replaced."),
        ("omega", "1 occurrence was replaced."),
        ("alpha", "Cannot find \"omega\""),
    ] {
        let mut np = Notepad::new(None);
        np.edit = MultiEdit::new(text);
        np.replace = Some(finddlg::replace_form(&finddlg::ReplaceFields {
            query: "omega".into(),
            with: "W".into(),
            match_case: false,
        }));
        np.replace_outcome(form::Event::Pressed(finddlg::REPLACE_ALL), &ctx);
        let (b, _) = np.asks.up().expect("a box");
        assert_eq!(b.fields.text, says);
    }
}
