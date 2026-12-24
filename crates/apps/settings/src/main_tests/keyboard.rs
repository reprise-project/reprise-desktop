use super::*;
use reprisekit::classic::widgets::scrollbar_parts;
use reprisekit::trackbar;

#[test]
fn a_field_copies_its_selection_and_takes_a_paste() {
    let mut a = app("field-clipboard");
    let mut ctx = test_ctx();
    a.open_page(Page::WindowBehavior, Some("snap_layouts"));
    assert!(a.event(MAIN, Event::Key(ctrl(b'v')), &mut ctx).paste);
    a.event(MAIN, Event::Pasted("1|1 2\nmore".into()), &mut ctx);
    let behavior = Page::WindowBehavior.index();
    let text = |a: &SettingsApp| match &a.sheet.pages[behavior]
        .item("snap_layouts")
        .unwrap()
        .control
    {
        form::Control::Edit { edit, .. } => edit.text().to_string(),
        _ => unreachable!(),
    };
    assert_eq!(text(&a), "1|1 2", "the paste's first line goes in");
    a.event(MAIN, Event::Key(ctrl(b'a')), &mut ctx);
    let r = a.event(MAIN, Event::Key(ctrl(b'c')), &mut ctx);
    assert_eq!(r.copy.as_deref(), Some("1|1 2"));
}

#[test]
fn a_field_pick_is_the_primary_selection_and_a_middle_click_pastes_at_the_press() {
    let mut a = app("field-primary");
    let mut ctx = test_ctx();
    ctx.size = (1920, 1080);
    a.open_page(Page::WindowBehavior, Some("snap_layouts"));
    a.event(MAIN, Event::Key(ctrl(b'v')), &mut ctx);
    a.event(MAIN, Event::Pasted("1|1 2".into()), &mut ctx);
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    press_key(&mut a, &ctx, keysym::HOME, shift);
    let up = key_input(keysym::SHIFT_L, Mods::default(), None);
    a.event(MAIN, Event::KeyUp(up), &mut ctx);
    let offered = repriseapp::keys::take_clipboard_for_tests().copy_primary;
    assert_eq!(
        offered.as_deref(),
        Some("1|1 2"),
        "letting Shift go offers the pick"
    );
    a.sheet.open_mut().set_focus(None);
    press_control(&mut a, &mut ctx, "snap_layouts", repriseapp::BTN_MIDDLE);
    assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
    a.event(MAIN, Event::PastedPrimary("2|2 ".into()), &mut ctx);
    let behavior = Page::WindowBehavior.index();
    let text = match &a.sheet.pages[behavior]
        .item("snap_layouts")
        .unwrap()
        .control
    {
        form::Control::Edit { edit, .. } => edit.text().to_string(),
        _ => unreachable!(),
    };
    assert_eq!(
        text, "2|2 1|1 2",
        "the text lands where the middle button went down"
    );
}

#[test]
fn the_permission_list_takes_its_tab_stop_after_its_check_on_the_privacy_page() {
    let mut a = app("privacy-tab");
    let ctx = test_ctx();
    a.open_page(Page::Privacy, None);
    assert!(
        !a.permissions_focus,
        "opening the page leaves the list unfocused"
    );

    let page = a.sheet.open_mut();
    let check = page.index_of(pages::PRIVACY_LOCATION).unwrap();
    page.set_focus(Some(check));
    tab(&mut a, &ctx, false);
    assert!(
        a.permissions_focus && a.permissions.focus_ring,
        "Tab from the check enters the list"
    );
    assert_eq!(a.sheet.open().focus(), None, "one dotted rectangle");

    tab(&mut a, &ctx, false);
    assert!(!a.permissions_focus);
    let next = a
        .sheet
        .open()
        .focus()
        .expect("a form control after the list");
    assert!(next > check, "Tab leaves the list onward, got item {next}");

    tab(&mut a, &ctx, true);
    assert!(a.permissions_focus, "Shift+Tab comes back into the list");
    tab(&mut a, &ctx, true);
    assert!(!a.permissions_focus);
    assert_eq!(
        a.sheet.open().focus(),
        Some(check),
        "Shift+Tab leaves it for its check"
    );
}

#[test]
fn the_shortcut_list_takes_its_tab_stop_after_the_delay() {
    let mut a = app("keyboard-tab");
    let ctx = test_ctx();
    a.open_page(Page::Shortcuts, None);
    assert!(a.shortcuts_focus, "the page opens on its shortcut list");

    tab(&mut a, &ctx, false);
    assert!(!a.shortcuts_focus);
    assert_eq!(focused_id(&a), Some(pages::SC_ADD), "Tab goes on to Add...");

    tab(&mut a, &ctx, true);
    assert!(a.shortcuts_focus, "Shift+Tab comes back into the list");
    tab(&mut a, &ctx, true);
    assert!(!a.shortcuts_focus);
    assert_eq!(
        focused_id(&a),
        Some(pages::SC_OVERLAY_MS),
        "Shift+Tab leaves it for the delay"
    );

    tab(&mut a, &ctx, false);
    assert!(
        a.shortcuts_focus && a.shortcuts.focus_ring,
        "Tab from the delay enters the list"
    );
    assert_eq!(a.sheet.open().focus(), None, "one dotted rectangle");
}

fn page_index(a: &SettingsApp, id: &str) -> usize {
    a.sheet.open().index_of(id).unwrap()
}

#[test]
fn default_programs_opened_without_the_page_list_leaves_the_file_types_list_unfocused() {
    let mut a = app("types-opened");
    a.open_page(Page::DefaultPrograms, None);
    a.sheet.tabs.focused = false;
    a.tab_opened();
    assert!(!a.types_focus, "the list sits under the program combos");
}

#[test]
fn a_name_typed_on_a_side_list_picks_its_row_and_presses_no_button() {
    let (mut a, mut ctx) = (app("side-list-typed"), test_ctx());
    sample_startup(&mut a);
    a.open_page(Page::Startup, None);
    assert!(a.list_focus);
    let mut letters = |a: &mut SettingsApp, text: &str| {
        for c in text.chars() {
            typed(a, &mut ctx, &c.to_string());
        }
    };
    for (text, at) in [("note", 0), ("file", 1), ("n", 0)] {
        a.list.typed = Default::default();
        letters(&mut a, text);
        assert_eq!(a.list.selection.picked(), Some(at), "{text}");
    }
    a.list.typed = Default::default();
    letters(&mut a, "r");
    assert_eq!(a.list.selection.picked(), Some(0));
    assert!(a.error.shown().is_none(), "R presses no Remove");

    let row = |ext: &str| reprisekit::controls::listview::Row {
        icon: None,
        cells: vec![ext.into(), String::new(), String::new()],
    };
    a.defaults = Some(defaultspage::tests::defaults());
    a.open_page(Page::DefaultPrograms, None);
    a.types.rows = [".doc", ".ods", ".odt", ".zip"]
        .map(row)
        .into_iter()
        .collect();
    a.focus_types(true);
    for (text, at) in [("odt", 2), (".zip", 3), (".do", 0)] {
        a.types.typed = Default::default();
        letters(&mut a, text);
        assert_eq!(a.types.selection.picked(), Some(at), "{text}");
    }
}

#[test]
fn the_on_screen_keyboard_note_names_the_next_step() {
    let mut a = app("osk-note");
    sample_startup(&mut a);
    a.osk_installed = false;
    a.show_osk_note();
    let note = |a: &SettingsApp| {
        let page = &a.sheet.pages[Page::Keyboard.index()];
        match &page.item("osk_note").expect("the note").control {
            reprisekit::controls::form::Control::Lines(l) => l.concat(),
            _ => unreachable!("a note"),
        }
    };
    assert!(
        note(&a).starts_with("For touch, install squeekboard"),
        "{}",
        note(&a)
    );
    let there = crate::homeread::Themes {
        squeekboard: true,
        ..Default::default()
    };
    a.themes_read(&there);
    assert!(note(&a).starts_with("Add squeekboard"), "{}", note(&a));
    a.entries[1].exec_line = "/usr/bin/squeekboard".into();
    a.show_startup(&[]);
    assert!(note(&a).starts_with("squeekboard starts"), "{}", note(&a));
    a.entries[1].hidden = true;
    a.show_startup(&[]);
    assert!(note(&a).starts_with("Add squeekboard"), "{}", note(&a));
}

#[test]
fn the_file_types_list_takes_its_tab_stop_after_the_filter() {
    let mut a = app("types-tab");
    let ctx = test_ctx();
    a.open_page(Page::DefaultPrograms, None);
    a.sheet.focus_list();
    a.sheet_took_keyboard();
    tab(&mut a, &ctx, false);
    assert!(!a.types_focus);
    assert_eq!(
        focused_id(&a),
        Some(defaultspage::KINDS[0].id),
        "Tab from the page list goes to the first program"
    );

    let filter = page_index(&a, defaultspage::FILTER);
    a.sheet.open_mut().set_focus(Some(filter));
    tab(&mut a, &ctx, false);
    assert!(
        a.types_focus && a.types.focus_ring,
        "Tab from the filter enters the list"
    );
    assert_eq!(a.sheet.open().focus(), None, "one dotted rectangle");
    tab(&mut a, &ctx, false);
    assert!(!a.types_focus);
    let (page, filter) = (a.sheet.open(), page_index(&a, defaultspage::FILTER));
    let next = page.focus().expect("a form control after the list");
    assert!(
        next > filter,
        "Tab leaves the list onward, got {}",
        page.items[next].id
    );

    tab(&mut a, &ctx, true);
    assert!(a.types_focus, "Shift+Tab comes back into the list");
    tab(&mut a, &ctx, true);
    assert!(!a.types_focus);
    assert_eq!(
        focused_id(&a),
        Some(defaultspage::FILTER),
        "Shift+Tab leaves it for the filter"
    );
}

const FIELD: [bool; 4] = [true, false, false, false];

fn ctrl_key(a: &mut SettingsApp, ctx: &Ctx, sym: u32, shift: bool) {
    let mods = Mods {
        ctrl: true,
        shift,
        alt: false,
    };
    press_key(a, ctx, sym, mods);
}

fn press_search_field(a: &mut SettingsApp, ctx: &mut Ctx) {
    ctx.size = (1920, 1080);
    let px = a.sheet.open().units().px(ctx.theme.fonts.size_px);
    let field = a
        .sheet
        .layout(&ctx.text, px)
        .search
        .expect("a search field");
    let press = PointerInput::Press {
        x: field.x + 4,
        y: field.y + 4,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    a.event(MAIN, Event::Pointer(press), ctx);
}

fn press_control(a: &mut SettingsApp, ctx: &mut Ctx, id: &str, button: u32) {
    ctx.size = (1920, 1080);
    let r = a.sheet.open().rect(id).expect("the control");
    let press = PointerInput::Press {
        x: r.x + 4,
        y: r.y + 4,
        button,
        time: 0,
        mods: Mods::default(),
    };
    a.event(MAIN, Event::Pointer(press), ctx);
}

#[test]
fn the_search_field_and_a_side_list_never_hold_the_keyboard_together() {
    let mut a = app("search-side-list");
    let mut ctx = test_ctx();
    a.open_page(Page::Shortcuts, None);
    assert_eq!(
        holders(&a),
        SIDE_LIST,
        "the page opens on its shortcut list"
    );

    press_search_field(&mut a, &mut ctx);
    assert_eq!(holders(&a), FIELD, "a press in the field");

    press_side_row(&mut a, &mut ctx, 0, 1000);
    assert_eq!(holders(&a), SIDE_LIST, "a press on the shortcut list");

    press_control(&mut a, &mut ctx, pages::SC_ADD, BTN_LEFT);
    assert_eq!(holders(&a), PAGE, "a press on Add...");
    press_side_row(&mut a, &mut ctx, 0, 2000);

    ctrl_key(&mut a, &ctx, u32::from(b'f'), false);
    assert_eq!(holders(&a), FIELD, "Ctrl+F");

    tab(&mut a, &ctx, true);
    assert_eq!(holders(&a), PAGE, "Shift+Tab off the field");
    let last = a.sheet.open().focus().unwrap();
    assert_eq!(
        a.sheet.open().items[last].id,
        propsheet::CANCEL,
        "the page's last stop (Apply is greyed)"
    );

    let tab_sym = keysym::TAB;
    ctrl_key(&mut a, &ctx, tab_sym, true);
    ctrl_key(&mut a, &ctx, u32::from(b'f'), false);
    assert_eq!(holders(&a), FIELD, "Ctrl+F on the page before Shortcuts");
    assert_ne!(
        a.sheet.tabs.open,
        Page::Shortcuts.index(),
        "Ctrl+Shift+Tab leaves Shortcuts"
    );
    ctrl_key(&mut a, &ctx, tab_sym, false);
    assert_eq!(a.sheet.tabs.open, Page::Shortcuts.index());
    assert_eq!(holders(&a), SIDE_LIST, "Ctrl+Tab from the field");

    a.open_page(Page::DefaultPrograms, None);
    assert_ne!(
        holders(&a),
        SIDE_LIST,
        "Default Programs opens with its list below the combos unfocused"
    );
    press_control(&mut a, &mut ctx, defaultspage::TERMINAL_ARGS, BTN_RIGHT);
    assert_eq!(holders(&a), PAGE, "a right press in the arguments field");
}

#[test]
fn a_side_list_never_fires_the_pages_access_keys() {
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    for (page, letter) in [(Page::Startup, "r"), (Page::Shortcuts, "d")] {
        let (mut a, mut ctx) = (app("side-list-letters"), test_ctx());
        a.open_page(page, None);
        assert_eq!(holders(&a), SIDE_LIST, "{page:?}");
        typed(&mut a, &mut ctx, letter);
        assert_eq!(
            holders(&a),
            SIDE_LIST,
            "{page:?}: {letter} stays on the list"
        );
        a.key(
            key_input(u32::from(b'd'), alt, Some("d")),
            &ctx.forms().controls(),
        );
        assert_eq!(
            holders(&a),
            PAGE,
            "{page:?}: Alt+D for Add takes it to the page"
        );
    }
}

/// Privacy's permission list sits mid-form, after its check: the field and the list hand the
/// keyboard over as on the other pages, but opening the page never gives it to the list.
#[test]
fn the_search_field_and_the_permission_list_never_hold_the_keyboard_together() {
    let mut a = app("search-location-list");
    let mut ctx = test_ctx();
    a.open_page(Page::Privacy, None);
    a.permissions_due = false;
    pages::fill_permissions(
        &mut a.permissions,
        &[("Maps".into(), "Location".into(), true)],
    );

    press_search_field(&mut a, &mut ctx);
    assert_eq!(holders(&a), FIELD, "a press in the field");
    press_side_row(&mut a, &mut ctx, 0, 1000);
    assert_eq!(holders(&a), SIDE_LIST, "a press on the permission list");

    press_search_field(&mut a, &mut ctx);
    assert_eq!(
        holders(&a),
        FIELD,
        "a press in the field takes it from the list"
    );

    let tab_sym = keysym::TAB;
    ctrl_key(&mut a, &ctx, tab_sym, true);
    assert_ne!(registry::open(&a.sheet), Page::Privacy);
    ctrl_key(&mut a, &ctx, u32::from(b'f'), false);
    assert_eq!(holders(&a), FIELD, "Ctrl+F on the page before Privacy");
    ctrl_key(&mut a, &ctx, tab_sym, false);
    assert_eq!(registry::open(&a.sheet), Page::Privacy);
    assert!(
        !holders(&a)[1],
        "Ctrl+Tab from the field: the list is not the page's first stop"
    );

    ctrl_key(&mut a, &ctx, u32::from(b'f'), false);
    assert_eq!(holders(&a), FIELD, "Ctrl+F on Privacy");
    tab(&mut a, &ctx, true);
    assert_eq!(holders(&a), PAGE, "Shift+Tab off the field");
    assert_eq!(
        focused_id(&a),
        Some(propsheet::CANCEL),
        "Privacy's last stop (Apply is greyed)"
    );
}

#[test]
fn a_control_a_reader_focuses_takes_the_keyboard_from_the_side_list() {
    let (mut a, mut ctx) = (app("reader-focus"), test_ctx());
    ctx.size = (1920, 1080);
    a.open_page(Page::Shortcuts, None);
    assert_eq!(holders(&a), SIDE_LIST);
    let r = a.sheet.open().rect(pages::SC_ADD).expect("Add...");
    let at = (r.x + r.width / 2, r.y + r.height / 2);
    assert!(a.reader(MAIN, repriseapp::Reader::Focus(at), &ctx));
    assert_eq!(holders(&a), PAGE);
    assert_eq!(focused_id(&a), Some(pages::SC_ADD));
}

fn send(a: &mut SettingsApp, ctx: &mut Ctx, ev: PointerInput) {
    a.event(MAIN, Event::Pointer(ev), ctx);
}

/// A left press at (`x`, `y`), then a motion and the release at `to`, or where it pressed.
fn left_drag(a: &mut SettingsApp, ctx: &mut Ctx, (x, y): (i32, i32), to: Option<(i32, i32)>) {
    let (button, mods) = (BTN_LEFT, Mods::default());
    let time = 0;
    send(
        a,
        ctx,
        PointerInput::Press {
            x,
            y,
            button,
            time,
            mods,
        },
    );
    let (x, y) = to.unwrap_or((x, y));
    send(a, ctx, PointerInput::Motion { x, y });
    send(a, ctx, PointerInput::Release { x, y, button, mods });
}

fn top(a: &mut SettingsApp) -> usize {
    a.side_list().expect("a side list").0.top
}

#[test]
fn an_error_box_mid_drag_lets_go_of_the_side_list_thumb() {
    let mut a = app("box-drops-list-thumb");
    let mut ctx = test_ctx();
    ctx.size = (1000, 640);
    a.open_page(Page::Shortcuts, None);
    send(&mut a, &mut ctx, PointerInput::Motion { x: 0, y: 0 });
    let cm = ctx.forms().controls();
    let (list, rect, _) = a.side_list().expect("the shortcut list");
    let lay = listview::layout(list, rect, &cm);
    let sb = lay.scrollbar.expect("the shortcuts overflow the list");
    let p = scrollbar_parts(sb, 1, 0, lay.rows, list.slots(), false, lay.thumb_min);
    let thumb = p.thumb.expect("a thumb");
    let (x, y) = (thumb.x + 2, thumb.y + 3);
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    send(&mut a, &mut ctx, press);
    fail_under_box(&mut a, &ctx, "refused");
    close_box(&mut a, &mut ctx);
    send(
        &mut a,
        &mut ctx,
        PointerInput::Motion {
            x: x + 40,
            y: sb.bottom(),
        },
    );
    assert_eq!(top(&mut a), 0, "the list stays at its top");
    assert!(!a.dirty());
}

#[test]
fn an_error_box_mid_drag_lets_go_of_a_page_trackbar() {
    let mut a = app("box-drops-trackbar");
    let mut ctx = test_ctx();
    ctx.size = (1920, 1080);
    a.open_page(Page::Mouse, None);
    send(&mut a, &mut ctx, PointerInput::Motion { x: 0, y: 0 });
    let r = a
        .sheet
        .open()
        .rect("mouse_speed")
        .expect("the speed trackbar");
    let Some(form::Control::TrackBar(t)) = a.sheet.open().item("mouse_speed").map(|i| &i.control)
    else {
        panic!("the speed is a trackbar");
    };
    let (pos, thumb) = (t.pos, trackbar::layout(t, r.x, r.y, r.width).thumb);
    let (x, y) = (thumb.x + thumb.width / 2, thumb.y + thumb.height / 2);
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    send(&mut a, &mut ctx, press);
    fail_under_box(&mut a, &ctx, "refused");
    close_box(&mut a, &mut ctx);
    send(&mut a, &mut ctx, PointerInput::Motion { x: r.right(), y });
    let now = match a.sheet.open().item("mouse_speed").map(|i| &i.control) {
        Some(form::Control::TrackBar(t)) => t.pos,
        _ => panic!("the speed is a trackbar"),
    };
    assert_eq!(now, pos, "the thumb stays where the press found it");
    assert!(!a.dirty(), "Apply stays grey");
}

#[test]
fn the_shortcut_list_thumb_drags_to_the_end_and_the_track_pages_back() {
    let mut a = app("side-list-thumb");
    let mut ctx = test_ctx();
    ctx.size = (1000, 640);
    a.open_page(Page::Shortcuts, None);
    send(&mut a, &mut ctx, PointerInput::Motion { x: 0, y: 0 });
    let cm = ctx.forms().controls();
    let (list, rect, _) = a.side_list().expect("the shortcut list");
    let lay = listview::layout(list, rect, &cm);
    let sb = lay.scrollbar.expect("the shortcuts overflow the list");
    let p = scrollbar_parts(sb, 1, 0, lay.rows, list.slots(), false, lay.thumb_min);
    let thumb = p.thumb.expect("a thumb");
    let (x, y) = (thumb.x + 2, thumb.y + 3);

    left_drag(&mut a, &mut ctx, (x, y), Some((x + 40, sb.bottom())));
    let end = top(&mut a);
    assert!(
        end > lay.rows,
        "the drag off the bar's side reaches the end"
    );
    send(&mut a, &mut ctx, PointerInput::Motion { x, y: sb.y });
    assert_eq!(top(&mut a), end, "the release lets go of the thumb");
    let (bx, by) = (lay.body.x + 8, lay.body.y + 8);
    send(
        &mut a,
        &mut ctx,
        PointerInput::Scroll {
            x: bx,
            y: by,
            rows: 3,
        },
    );
    assert_eq!(top(&mut a), end, "nothing lies past the end");

    left_drag(&mut a, &mut ctx, (x, sb.y + cm.scroll + 2), None);
    assert_eq!(top(&mut a), end - lay.rows, "the track pages back");
    send(
        &mut a,
        &mut ctx,
        PointerInput::Scroll {
            x: bx,
            y: by,
            rows: -1,
        },
    );
    assert_eq!(top(&mut a), end - lay.rows - 1, "the wheel scrolls a row");
}

#[test]
fn a_thumb_held_across_a_page_switch_lets_go_at_the_release() {
    let mut a = app("side-list-thumb-switch");
    let mut ctx = test_ctx();
    ctx.size = (1000, 640);
    a.open_page(Page::Shortcuts, None);
    send(&mut a, &mut ctx, PointerInput::Motion { x: 0, y: 0 });
    let cm = ctx.forms().controls();
    let (list, rect, _) = a.side_list().expect("the shortcut list");
    let lay = listview::layout(list, rect, &cm);
    let sb = lay.scrollbar.expect("the shortcuts overflow the list");
    let p = scrollbar_parts(sb, 1, 0, lay.rows, list.slots(), false, lay.thumb_min);
    let thumb = p.thumb.expect("a thumb");
    let (x, y) = (thumb.x + 2, thumb.y + 3);
    let (button, mods) = (BTN_LEFT, Mods::default());
    send(
        &mut a,
        &mut ctx,
        PointerInput::Press {
            x,
            y,
            button,
            time: 0,
            mods,
        },
    );
    ctrl_key(&mut a, &ctx, keysym::TAB, false);
    assert_ne!(registry::open(&a.sheet), Page::Shortcuts);
    send(
        &mut a,
        &mut ctx,
        PointerInput::Release { x, y, button, mods },
    );

    a.open_page(Page::Shortcuts, None);
    send(&mut a, &mut ctx, PointerInput::Motion { x, y: sb.bottom() });
    assert_eq!(top(&mut a), 0, "a motion with no button down drags nothing");
}

#[test]
fn a_header_lit_during_a_thumb_drag_redraws_at_once() {
    let mut a = app("side-list-thumb-header");
    let mut ctx = test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(Interface::Blue);
    ctx.size = (1000, 640);
    a.open_page(Page::Shortcuts, None);
    send(&mut a, &mut ctx, PointerInput::Motion { x: 0, y: 0 });
    let cm = ctx.forms().controls();
    let (list, rect, _) = a.side_list().expect("the shortcut list");
    let lay = listview::layout(list, rect, &cm);
    let sb = lay.scrollbar.expect("the shortcuts overflow the list");
    let p = scrollbar_parts(sb, 1, 0, lay.rows, list.slots(), false, lay.thumb_min);
    let thumb = p.thumb.expect("a thumb");
    let (button, mods) = (BTN_LEFT, Mods::default());
    let press = PointerInput::Press {
        x: thumb.x + 2,
        y: thumb.y + 3,
        button,
        time: 0,
        mods,
    };
    send(&mut a, &mut ctx, press);
    let (hx, hy) = (lay.header.x + 8, lay.header.y + lay.header.height / 2);
    let over = PointerInput::Motion { x: hx, y: hy };
    let r = a.event(MAIN, Event::Pointer(over), &mut ctx);
    assert_eq!(top(&mut a), 0, "the thumb stays at the top");
    assert!(
        r.changed.iter().any(|c| c.contains(hx, hy)),
        "the header column the drag passes lights"
    );
}

#[test]
fn an_access_key_after_a_page_list_click_gives_its_field_the_arrows() {
    let (mut a, mut ctx) = (app("access-after-list"), test_ctx());
    press_page_row(&mut a, &mut ctx, Page::ScreenCapture);
    assert!(a.sheet.tabs.focused, "the click focuses the list");
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    a.key(
        key_input(u32::from(b'y'), alt, Some("y")),
        &ctx.forms().controls(),
    );
    assert_eq!(focused_id(&a), Some(capturepage::DELAY));
    assert_eq!(holders(&a), PAGE);
    plain_key(&mut a, &ctx, keysym::UP);
    assert_eq!(registry::open(&a.sheet), Page::ScreenCapture);
    assert_eq!(a.want.screenshot_delay, 1, "Up steps the delay");
}

#[test]
fn alt_a_applies_a_change_on_the_glass_appearance_page() {
    let dir = tmp("alt-a-glass");
    let path = dir.join("config.toml");
    std::fs::write(&path, "[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let mut ctx = test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(Interface::Glass);
    a.open_page(Page::Appearance, None);
    a.event(MAIN, Event::Resized, &mut ctx);
    let alt = |a: &mut SettingsApp, ch: &str| {
        let mods = Mods {
            alt: true,
            ..Mods::default()
        };
        let k = key_input(u32::from(ch.as_bytes()[0]), mods, Some(ch));
        a.key(k, &ctx.forms().controls());
    };
    alt(&mut a, "r");
    assert!(a.dirty(), "Alt+R unticks Show reflections");
    alt(&mut a, "a");
    assert!(!a.dirty(), "Alt+A applies it");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("streaks = false"), "{text}");
}

#[test]
fn the_mouse_folder_turns_on_a_double_click_at_the_speed_the_slider_shows() {
    let mut a = app("click-test");
    let mut ctx = test_ctx();
    ctx.size = (1920, 1080);
    a.open_page(Page::Mouse, None);
    send(&mut a, &mut ctx, PointerInput::Motion { x: 0, y: 0 });
    let r = a.sheet.open().rect(pages::CLICK_TEST).expect("the folder");
    let folder = (r.x + r.width / 2, r.y + r.height / 2);
    let press_at = |a: &mut SettingsApp, ctx: &mut Ctx, (x, y), time| {
        let mods = Mods::default();
        let button = BTN_LEFT;
        let down = PointerInput::Press {
            x,
            y,
            button,
            time,
            mods,
        };
        let redraw = a.event(MAIN, Event::Pointer(down), ctx).redraw;
        send(a, ctx, PointerInput::Release { x, y, button, mods });
        redraw
    };
    let press = |a: &mut SettingsApp, ctx: &mut Ctx, time| press_at(a, ctx, folder, time);
    let open = |a: &SettingsApp| match &a.sheet.open().item(pages::CLICK_TEST).unwrap().control {
        form::Control::Picture { canvas, .. } => {
            canvas.as_ref() == Some(&pages::click_test_standin(true, 32, 1))
        }
        c => panic!("the folder is a picture, not {c:?}"),
    };
    let speed = |a: &mut SettingsApp, pos| {
        a.sheet.open_mut().set_track("double_click_ms", pos);
        a.sheet_event(propsheet::Event::Page(
            Page::Mouse.index(),
            form::Event::Changed("double_click_ms"),
        ));
    };
    speed(&mut a, 14);
    assert_eq!(a.want.double_click_ms, 200);
    press(&mut a, &mut ctx, 1000);
    press(&mut a, &mut ctx, 1300);
    assert!(!open(&a), "300 ms apart is two clicks at 200 ms");
    speed(&mut a, 8);
    assert_eq!(a.want.double_click_ms, 500);
    press(&mut a, &mut ctx, 2000);
    assert!(press(&mut a, &mut ctx, 2300), "the folder is drawn again");
    assert!(open(&a), "300 ms apart is a double click at 500 ms");
    let name = |a: &SettingsApp| a.sheet.open().item(pages::CLICK_TEST).unwrap().name.clone();
    assert_eq!(name(&a).as_deref(), Some("Test folder, open"));
    press(&mut a, &mut ctx, 3000);
    press(&mut a, &mut ctx, 3100);
    assert!(!open(&a), "the next double click closes it");
    assert_eq!(name(&a).as_deref(), Some("Test folder, closed"));
    press(&mut a, &mut ctx, 4000);
    press_at(&mut a, &mut ctx, (folder.0 + 60, folder.1), 4050);
    press(&mut a, &mut ctx, 4100);
    assert!(!open(&a), "a press beside the folder breaks the pair");
    press(&mut a, &mut ctx, 4200);
    assert!(open(&a), "the next press pairs with the folder's last");
}

#[test]
fn an_empty_layout_list_names_localeds_layouts_once_read_and_a_picked_one_stays() {
    let read = || {
        let (tx, rx) = std::sync::mpsc::channel();
        let keyboard = reprisebus::locale::Keyboard {
            layout: "xh,xd".into(),
            ..Default::default()
        };
        tx.send(Some(keyboard)).unwrap();
        Some(rx)
    };
    let rows = |a: &SettingsApp| match &a.sheet.pages[Page::Keyboard.index()]
        .item(pages::KB_LAYOUTS)
        .unwrap()
        .control
    {
        form::Control::ListBox { list, .. } => list.items.clone(),
        _ => unreachable!(),
    };
    let mut a = app("localed-layout");
    a.xkb.clear();
    a.localed_reading = read();
    a.wake();
    assert_eq!(rows(&a), ["xh (system default)", "xd (system default)"]);
    a.want.add_layout("xf", "", &a.system_layout);
    assert_eq!(a.want.kb_layout, "xh,xd,xf");
    a.layouts_changed(None);
    a.localed_reading = read();
    a.wake();
    assert_eq!(rows(&a), ["xh", "xd", "xf"]);
}
