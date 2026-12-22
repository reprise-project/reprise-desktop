use super::*;

#[test]
fn a_query_filters_the_list_and_enter_focuses_the_control_it_found() {
    let (mut a, mut ctx) = (app("search-enter"), test_ctx());
    find(&mut a, &mut ctx, "debug overlay");
    let adv = Page::Advanced.index();
    assert_eq!(a.search_hits[adv], Some(Hit::Control(pages::DEBUG_OVERLAY)));
    assert!(
        a.search_hits
            .iter()
            .enumerate()
            .all(|(i, h)| i == adv || h.is_none())
    );
    let list = a.sheet.list_mut().unwrap();
    assert!(list.shows(pagelist::Pick::Page(adv)));
    assert!(!list.shows(pagelist::Pick::Page(Page::Appearance.index())));
    plain_key(&mut a, &ctx, keysym::RETURN);
    assert_eq!(registry::open(&a.sheet), Page::Advanced);
    assert_eq!(focused_id(&a), Some(pages::DEBUG_OVERLAY));
    assert!(!a.sheet.tabs.focused);
}

#[test]
fn enter_on_a_found_control_takes_the_keyboard_from_the_permission_list() {
    let (mut a, mut ctx) = (app("search-from-list"), test_ctx());
    a.open_page(Page::Privacy, None);
    a.permissions_due = false;
    pages::fill_permissions(
        &mut a.permissions,
        &[("Maps".into(), "Location".into(), true)],
    );
    press_side_row(&mut a, &mut ctx, 0, 1000);
    assert!(a.permissions_focus);
    find(&mut a, &mut ctx, "history");
    assert_eq!(
        a.search_hits[Page::Privacy.index()],
        Some(Hit::Keyword(Some("clipboard_history"))),
        "a keyword naming one control"
    );
    plain_key(&mut a, &ctx, keysym::RETURN);
    assert_eq!(registry::open(&a.sheet), Page::Privacy);
    assert_eq!(focused_id(&a), Some("clipboard_history"));
    assert_eq!(holders(&a), PAGE);
}

#[test]
fn escape_in_the_search_field_clears_it_and_elsewhere_closes_settings_with_nothing_unapplied() {
    let escape = keysym::ESCAPE;
    let cancelled = |a: &SettingsApp| matches!(a.display.pending, Some(displayhost::Press::Cancel));

    let (mut a, mut ctx) = (app("search-escape-field"), test_ctx());
    find(&mut a, &mut ctx, "debug overlay");
    plain_key(&mut a, &ctx, escape);
    assert!(!cancelled(&a));
    assert!(a.search_hits.is_empty());
    assert_eq!(a.sheet.list_mut().unwrap().filter(), None);

    let (mut a, mut ctx) = (app("search-escape-page"), test_ctx());
    find(&mut a, &mut ctx, "debug overlay");
    plain_key(&mut a, &ctx, keysym::RETURN);
    assert_eq!(focused_id(&a), Some(pages::DEBUG_OVERLAY));
    let space = || key_input(keysym::SPACE, Mods::default(), Some(" "));
    a.key(space(), &ctx.forms().controls());
    assert!(a.dirty());
    plain_key(&mut a, &ctx, escape);
    assert!(!cancelled(&a), "with an edit pending Escape does nothing");
    assert!(!a.search_hits.is_empty(), "the query stays");
    a.key(space(), &ctx.forms().controls());
    assert!(!a.dirty());
    plain_key(&mut a, &ctx, escape);
    assert!(cancelled(&a), "with nothing unapplied Escape is Cancel");
}

#[test]
fn enter_on_a_found_page_row_goes_into_the_page_and_presses_no_ok() {
    let (mut a, mut ctx) = (app("search-enter-row"), test_ctx());
    find(&mut a, &mut ctx, "sticky keys");
    plain_key(&mut a, &ctx, keysym::DOWN);
    assert_eq!(registry::open(&a.sheet), Page::TextKeys);
    assert!(a.sheet.tabs.focused);
    plain_key(&mut a, &ctx, keysym::RETURN);
    assert!(a.display.pending.is_none(), "neither OK nor Cancel");
    assert_eq!(registry::open(&a.sheet), Page::TextKeys);
    assert_eq!(holders(&a), PAGE);

    let (mut a, mut ctx) = (app("search-enter-side"), test_ctx());
    find(&mut a, &mut ctx, "startup programs");
    plain_key(&mut a, &ctx, keysym::DOWN);
    assert_eq!(registry::open(&a.sheet), Page::Startup);
    plain_key(&mut a, &ctx, keysym::RETURN);
    assert!(a.display.pending.is_none());
    assert_eq!(holders(&a), SIDE_LIST, "the page's first stop is its list");
}

/// Pages earlier in the list hold the word too (Shortcuts holds "mouse", Appearance "taskbar").
#[test]
fn enter_opens_the_page_the_query_names_over_earlier_rows() {
    for (query, page) in [("mouse", Page::Mouse), ("taskbar", Page::Taskbar)] {
        let (mut a, mut ctx) = (app("search-enter-named"), test_ctx());
        find(&mut a, &mut ctx, query);
        assert_eq!(a.search_hits[page.index()], Some(Hit::Label), "{query}");
        plain_key(&mut a, &ctx, keysym::RETURN);
        assert_eq!(registry::open(&a.sheet), page, "{query}");
    }
}

#[test]
fn enter_on_a_found_page_already_open_focuses_the_control_it_found() {
    let (mut a, mut ctx) = (app("search-enter-open"), test_ctx());
    a.open_page(Page::Keyboard, None);
    find(&mut a, &mut ctx, "repeat delay");
    let kbd = Page::Keyboard.index();
    assert_eq!(a.search_hits[kbd], Some(Hit::Control("repeat_delay")));
    plain_key(&mut a, &ctx, keysym::RETURN);
    assert_eq!(registry::open(&a.sheet), Page::Keyboard);
    assert_eq!(focused_id(&a), Some("repeat_delay"));
    assert!(!a.shortcuts_focus, "the shortcut list lets go");
}

#[test]
fn a_found_page_clicked_in_the_list_focuses_the_control_it_found() {
    for open_first in [false, true] {
        let (mut a, mut ctx) = (app("search-click"), test_ctx());
        if open_first {
            a.open_page(Page::Advanced, None);
        }
        find(&mut a, &mut ctx, "debug overlay");
        press_page_row(&mut a, &mut ctx, Page::Advanced);
        assert_eq!(registry::open(&a.sheet), Page::Advanced);
        assert_eq!(
            focused_id(&a),
            Some(pages::DEBUG_OVERLAY),
            "the page open before: {open_first}"
        );
    }
}

/// The brightness and volume keys work unbound, so their rows show once a key is set for them.
#[test]
fn enter_on_a_found_shortcut_picks_its_row_in_the_shortcut_list() {
    let picked = |a: &SettingsApp| {
        let i = a.shortcuts.selection.picked()?;
        Some(listview::Rows::cell(&a.shortcuts.rows, i, 1).into_owned())
    };
    let bound = |name: &str| {
        let mut a = app(name);
        for (keys, action) in [
            ("Super+F6", "brightness-up"),
            ("Super+F5", "brightness-down"),
            ("Super+F8", "volume-up"),
            ("Super+F10", "mute"),
        ] {
            a.want
                .shortcuts
                .push(model::Shortcut::new(keys, action, ""));
        }
        a.fill_shortcuts();
        a
    };
    let (mut a, mut ctx) = (bound("search-shortcut-enter"), test_ctx());
    find(&mut a, &mut ctx, "brightness");
    plain_key(&mut a, &ctx, keysym::RETURN);
    assert_eq!(registry::open(&a.sheet), Page::Shortcuts);
    assert_eq!(holders(&a), SIDE_LIST);
    assert_eq!(picked(&a).as_deref(), Some("Brightness up"));

    let (mut a, mut ctx) = (bound("search-shortcut-click"), test_ctx());
    find(&mut a, &mut ctx, "volume");
    press_page_row(&mut a, &mut ctx, Page::Shortcuts);
    assert_eq!(holders(&a), SIDE_LIST);
    assert_eq!(picked(&a).as_deref(), Some("Volume up"));

    for (q, row) in [
        ("brightness down", "Brightness down"),
        ("volume up", "Volume up"),
        ("mute", "Mute"),
    ] {
        let (mut a, mut ctx) = (bound("search-shortcut-action"), test_ctx());
        find(&mut a, &mut ctx, q);
        plain_key(&mut a, &ctx, keysym::RETURN);
        assert_eq!(registry::open(&a.sheet), Page::Shortcuts, "{q}");
        assert_eq!(picked(&a).as_deref(), Some(row), "{q}");
    }

    let (mut a, mut ctx) = (app("search-shortcut-none"), test_ctx());
    find(&mut a, &mut ctx, "brightness");
    plain_key(&mut a, &ctx, keysym::RETURN);
    assert_eq!(registry::open(&a.sheet), Page::Shortcuts);
    assert_eq!(picked(&a), None, "no row holds the word");
}

#[test]
fn a_page_handed_over_clears_a_query_that_hides_it() {
    let mut a = app("handoff-hidden");
    let query = |a: &mut SettingsApp, q: &str| {
        a.sheet.row.search.clear();
        a.sheet
            .row
            .search
            .key(reprisekit::textedit::EditKey::Insert(q.into()));
        a.sheet_event(propsheet::Event::Search);
    };
    query(&mut a, "wifi");
    assert!(
        !a.sheet
            .list_mut()
            .unwrap()
            .shows(pagelist::Pick::Page(Page::Mouse.index()))
    );
    assert!(a.request(&page_request("mouse-and-touchpad")));
    assert_eq!(registry::open(&a.sheet), Page::Mouse);
    assert_eq!(a.sheet.row.search.text(), "");
    assert!(a.search_hits.is_empty());
    assert_eq!(a.sheet.list_mut().unwrap().filter(), None);

    query(&mut a, "mouse");
    assert!(a.request(&page_request("pointer-and-alerts")));
    assert_eq!(
        a.sheet.row.search.text(),
        "mouse",
        "a query showing the page stays"
    );
    assert!(a.sheet.list_mut().unwrap().filter().is_some());
}

/// The keys that step the list keep the keyboard on it, so the next row is a key away.
#[test]
fn down_and_tab_from_the_field_open_a_found_page_without_focusing_its_control() {
    let (mut a, mut ctx) = (app("search-down"), test_ctx());
    find(&mut a, &mut ctx, "debug overlay");
    plain_key(&mut a, &ctx, keysym::DOWN);
    assert_eq!(registry::open(&a.sheet), Page::Advanced);
    assert!(a.sheet.tabs.focused);
    assert_eq!(focused_id(&a), None);

    let (mut a, mut ctx) = (app("search-tab"), test_ctx());
    find(&mut a, &mut ctx, "debug overlay");
    tab(&mut a, &ctx, false);
    assert_eq!(registry::open(&a.sheet), Page::Advanced);
    assert!(a.sheet.tabs.focused);
    assert_eq!(focused_id(&a), None);
}

#[test]
fn an_emptied_query_drops_the_hits() {
    let mut a = app("search-clear");
    a.open_page(Page::Backup, None);
    a.sheet
        .row
        .search
        .key(reprisekit::textedit::EditKey::Insert("backup".into()));
    a.sheet_event(propsheet::Event::Search);
    assert_eq!(registry::open(&a.sheet), Page::Backup);
    assert!(!a.search_hits.is_empty());
    a.sheet.row.search.clear();
    a.sheet_event(propsheet::Event::Search);
    assert!(a.search_hits.is_empty());
    let list = a.sheet.list_mut().unwrap();
    assert_eq!(list.filter(), None, "every row shows again");
    assert!(list.top > 0, "the open page's row scrolls back into view");
}

#[test]
fn a_query_that_shows_the_same_rows_keeps_the_list_scrolled() {
    let mut a = app("search-scroll");
    a.search("s");
    a.sheet.list_mut().unwrap().top = 40;
    a.search("s ");
    assert_eq!(a.sheet.list_mut().unwrap().top, 40);
    a.search("sw");
    assert_eq!(
        a.sheet.list_mut().unwrap().top,
        0,
        "fewer rows start at the top"
    );
}

#[test]
fn enter_on_a_greyed_found_control_leaves_the_keyboard_on_the_list() {
    let (mut a, mut ctx) = (app("search-greyed"), test_ctx());
    find(&mut a, &mut ctx, "faster glass");
    let page = a
        .search_hits
        .iter()
        .position(|h| *h == Some(Hit::Control("glass_fast_drag")))
        .expect("a page holds the control");
    assert!(
        !a.sheet.pages[page].can_focus("glass_fast_drag"),
        "greyed under Classic"
    );
    plain_key(&mut a, &ctx, keysym::RETURN);
    assert_eq!(a.sheet.tabs.open, page);
    assert_eq!(holders(&a), [false, false, true, false]);
}

/// A query that matches nothing leaves the page list no row: Tab runs between the field and the
/// open page, its side list first where the list is the page's first stop.
#[test]
fn tab_passes_over_a_page_list_that_matches_nothing() {
    let pages = [
        (Page::Mouse, PAGE),
        (Page::DefaultPrograms, PAGE),
        (Page::Startup, SIDE_LIST),
    ];
    for (page, first) in pages {
        let (mut a, mut ctx) = (app("search-tab-none"), test_ctx());
        a.open_page(page, None);
        find(&mut a, &mut ctx, "qzx");
        tab(&mut a, &ctx, false);
        assert_eq!(holders(&a), first, "{page:?}: Tab from the field");
        tab(&mut a, &ctx, true);
        assert!(
            a.sheet.search_focused,
            "{page:?}: Shift+Tab back to the field"
        );
    }
}

#[test]
fn enter_on_the_remote_logins_box_lands_on_login_manager_where_it_sets_them() {
    for answered_first in [true, false] {
        let (mut a, mut ctx) = (app("search-managed"), test_ctx());
        let answer = |a: &mut SettingsApp| {
            let (tx, rx) = std::sync::mpsc::channel();
            let remote = remotehost::Remote {
                manager: true,
                ..remotehost::Remote::default()
            };
            tx.send(remotehost::Reading {
                remote,
                failed: None,
            })
            .unwrap();
            a.remote_job = Some(rx);
            assert!(a.remote_done());
        };
        if answered_first {
            answer(&mut a);
        }
        find(&mut a, &mut ctx, "allow remote connections");
        plain_key(&mut a, &ctx, keysym::RETURN);
        if !answered_first {
            assert_eq!(registry::open(&a.sheet), Page::RemoteDesktop);
            assert_eq!(focused_id(&a), Some(pages::REMOTE_ALLOW));
            answer(&mut a);
        }
        assert_eq!(registry::open(&a.sheet), Page::LoginManager);
        assert_eq!(focused_id(&a), Some(pages::LOGIN_REMOTE));
        assert!(!a.sheet.search_focused && !a.sheet.tabs.focused);
    }
}
