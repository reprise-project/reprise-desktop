use super::*;

/// A resize lays every page out afresh and keeps what the controls hold; the size is kept for the next run unless maximized.
#[test]
fn the_window_resizes_and_its_size_is_kept() {
    let mut app = app("resize");
    assert!(!app.fixed());
    let min = app.min_size(MAIN).unwrap();
    assert_eq!(min, (556, 528));
    assert_eq!(app.sheet.size, min, "built at its smallest");
    let (w, h) = winstate::DEFAULT;
    assert!(
        w * 10 >= min.0 * 13 && h * 10 >= min.1 * 12,
        "opens noticeably larger"
    );
    let state = tmp("resize-state").join("settings.toml");
    app.state_path = Some(state.clone());
    let startup = Page::Startup.index();
    let add = |app: &SettingsApp| app.sheet.pages[startup].item(pages::ADD).unwrap().rect;
    let before = add(&app);
    let windows = Page::WindowBehavior.index();
    let tabs = !app.sheet.pages[windows].checked("window_tabs").unwrap();
    app.sheet.pages[windows].set_check("window_tabs", tabs);

    let mut ctx = test_ctx();
    ctx.size = (900, 700);
    app.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(app.sheet.size, (900, 700));
    let after = add(&app);
    assert_eq!(
        (after.x, after.y),
        (before.x + 344, before.y + 172),
        "Add... keeps to the longer, wider list's corner"
    );
    assert_eq!(app.sheet.pages[windows].checked("window_tabs"), Some(tabs));
    app.event(MAIN, Event::Focus(false), &mut ctx);
    writes_landed(&mut app);
    assert_eq!(winstate::load(&state, min, 100), (900, 700), "kept");

    ctx.size = (1900, 1000);
    ctx.maximized = true;
    app.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(app.sheet.size, (1900, 1000));
    app.event(MAIN, Event::Focus(false), &mut ctx);
    writes_landed(&mut app);
    assert_eq!(
        winstate::load(&state, min, 100),
        (900, 700),
        "not the screen's"
    );

    ctx.size = (300, 200);
    ctx.maximized = false;
    app.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(app.sheet.size, min, "no smaller than its smallest");
    assert_eq!(add(&app), before);
}

#[test]
fn a_window_shorter_than_the_sheet_keeps_the_open_page_in_the_list() {
    let mut app = app("short-list");
    app.sheet.tabs.open = Page::Advanced.index();
    app.sheet.reveal_open();
    let mut ctx = test_ctx();
    let min = app.min_size(MAIN).unwrap();
    ctx.size = (min.0, 300);
    app.event(MAIN, Event::Resized, &mut ctx);
    let lay = app
        .sheet
        .layout(&ctx.text, ctx.theme.fonts.size_px)
        .list
        .expect("list mode");
    assert!(lay.scrollbar.is_some(), "the list overflows");
    let propsheet::Nav::List(list) = &app.sheet.nav else {
        panic!("list mode");
    };
    let i = list
        .rows
        .iter()
        .position(|r| *r == reprisekit::controls::pagelist::Row::Page(Page::Advanced.index()))
        .unwrap();
    let (row, inner) = (lay.rows[i], lay.inner);
    assert!(
        row.y >= inner.y && row.bottom() <= inner.bottom(),
        "Advanced's row {row:?} shows inside {inner:?}"
    );
}

#[test]
fn an_end_from_outside_keeps_the_size_and_page_like_a_close() {
    let mut app = app("emergency");
    let min = app.min_size(MAIN).unwrap();
    let state = tmp("emergency-state").join("settings.toml");
    app.state_path = Some(state.clone());
    let mut ctx = test_ctx();
    ctx.size = (900, 700);
    app.event(MAIN, Event::Resized, &mut ctx);
    app.sheet.tabs.open = Page::Startup.index();
    assert!(!state.exists());
    app.emergency();
    assert_eq!(winstate::load(&state, min, 100), (900, 700));
    assert_eq!(winstate::page(&state), Some(Page::Startup));
}

/// At 200% on a 1080-line screen the window opens at its pick held to the work area; that
/// size is not kept, so the size left at 100% stands. A size the user gives it is kept.
#[test]
fn a_held_opening_size_is_not_kept() {
    let mut app = app("held");
    let min = app.min_size(MAIN).unwrap();
    let state = tmp("held-state").join("settings.toml");
    app.state_path = Some(state.clone());
    winstate::save(&state, (900, 700), 100);
    let mut ctx = test_ctx();
    ctx.text_size = 200;
    ctx.size = (1112, 1026);
    ctx.at_pick = true;
    app.event(MAIN, Event::Resized, &mut ctx);
    app.event(MAIN, Event::Focus(false), &mut ctx);
    writes_landed(&mut app);
    assert_eq!(winstate::load(&state, min, 100), (900, 700));

    ctx.size = (1200, 1000);
    ctx.at_pick = false;
    app.event(MAIN, Event::Resized, &mut ctx);
    app.event(MAIN, Event::Focus(false), &mut ctx);
    writes_landed(&mut app);
    assert_eq!(
        winstate::kept(&state),
        winstate::Kept {
            size: (1200, 1000),
            text_size: Some(200)
        }
    );
}

#[test]
fn at_150_percent_the_window_holds_the_grown_sheet() {
    let mut app = app("resize-150");
    let mut ctx = test_ctx();
    ctx.text_size = 150;
    let u = TextUnits::new(17, 11);
    assert_eq!(ctx.forms().text, u);
    ctx.size = (1000, 900);
    app.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(app.min_size(MAIN), Some(u.size((556, 528))));
    let (w, h) = app.sheet.size;
    assert_eq!(app.sheet.client(), u.size((w, h)));
    assert!(
        u.len(w) <= 1000 && u.len(w + 1) > 1000,
        "{w} is the widest that fits"
    );
    assert!(
        u.len(h) <= 900 && u.len(h + 1) > 900,
        "{h} is the tallest that fits"
    );

    ctx.size = (300, 200);
    app.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(app.sheet.size, (556, 528), "no smaller than its smallest");

    app.rename = Some(renamedlg::NameBox::new("Name"));
    let rename = app.children().into_iter().find(|c| c.id == RENAME_WIN);
    assert_eq!(rename.map(|c| c.size), Some(u.size(renamedlg::CLIENT)));
}

/// A window that opens at the sheet's own size lays nothing out again, and still scrolls the
/// list to a page low in it, opened before the text size was known.
#[test]
fn a_page_opened_at_start_is_in_view_at_150_percent() {
    let mut app = app("reveal-150");
    app.open_page(Page::Privacy, None);
    let mut ctx = test_ctx();
    ctx.text_size = 150;
    let u = ctx.forms().text;
    let (w, h) = u.size(app.sheet.size);
    ctx.size = (w, h + app.sheet.row_height());
    app.event(MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(app.sheet.client(), ctx.size, "no new layout");
    assert!(!app.sheet.reveal_open(), "Privacy's row is in view");
}

/// The size Settings opens at follows the text size live: its smallest sheet at 200%, the
/// opening size again back at 100%, whatever size the window took in between.
#[test]
fn the_opening_size_follows_the_text_size() {
    let mut app = app("opening-size");
    app.kept = winstate::Kept {
        size: winstate::DEFAULT,
        text_size: None,
    };
    let mut ctx = test_ctx();
    ctx.text_size = 200;
    ctx.size = (1112, 1026);
    app.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(app.initial_size(), (1112, 1056));
    ctx.text_size = 100;
    app.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(app.initial_size(), winstate::DEFAULT);
}

/// The client a resizable window gets at 200% on a 1920x1080 output under `i`, its taskbar
/// along the bottom at the interface's height: the work area less the frame and caption.
fn client_at_200(i: Interface) -> (i32, i32) {
    let m = reprisekit::interfaces::theme_for(i)
        .with_text_size(200)
        .metrics;
    FrameGeometry::client_size_for_total(&m, 1920, 1080 - m.taskbar_height, false, Chrome::WINDOW)
}

/// At 200% on a 1080-line screen the work area is shorter than the smallest sheet under every
/// interface, and every page, the Remote Desktop page under the login manager too, keeps its
/// buttons inside the window: under Classic and Blue the page ends above the window's bottom,
/// under Glass a tall page scrolls under the nav row, and the Effects, Advanced, Text and Keys
/// and Default Programs pages may scroll down.
#[test]
fn at_200_percent_a_window_shorter_than_the_sheet_keeps_its_buttons_in_it() {
    let all = [Interface::Classic, Interface::Blue, Interface::Glass];
    assert_eq!(
        all.map(|i| client_at_200(i).1),
        [1000, 990, 974],
        "Classic, Blue, Glass"
    );
    for i in all {
        let dir = tmp(&format!("resize-200-{}", i.as_str()));
        let path = dir.join("config.toml");
        let config = format!("[appearance]\ninterface = \"{}\"\n", i.as_str());
        std::fs::write(&path, config).unwrap();
        let mut app = SettingsApp::open(path, "us".into());
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(i);
        ctx.text_size = 200;
        let u = ctx.forms().text;
        let (w, h) = client_at_200(i);
        assert!(
            u.len(528) > h,
            "the smallest sheet is taller than the work area"
        );
        ctx.size = (w, h);
        app.event(MAIN, Event::Resized, &mut ctx);
        // Glass's 12 px text widens the page list by 3 px for its longest page name.
        let smallest = match i {
            Interface::Glass => (559, 528),
            _ => (556, 528),
        };
        let (sw, sh) = u.size(smallest);
        assert_eq!(app.min_size(MAIN), Some((sw, sh + app.sheet.row_height())));
        assert_eq!(
            app.sheet.size.1, 528,
            "the pages keep their smallest height"
        );
        let client = app.sheet.client();
        assert!(client.1 <= h, "{i:?}: {client:?} fits the window");
        let mut c = Canvas::new(w as u32, h as u32);
        let mut fits = |app: &mut SettingsApp, pg: Page, managed: bool| {
            app.sheet.tabs.open = pg.index();
            app.draw(MAIN, &mut c, &ctx);
            let l = app.sheet.layout(&ctx.text, ctx.forms().fonts.size_px);
            // Glass's nav row takes the last of the height: a tall page scrolls down instead,
            // by no more than the row (below). The Effects page's list of motion checks, the
            // Advanced page's rows under its three groups, Text and Keys' High Contrast
            // shortcut under its four groups, Login Manager's Remote Logins group, the File
            // types list's rows, the Taskbar page's Start button rows and Remote Desktop's
            // sign-in line may scroll down under every interface.
            let scrolls = [
                Page::Taskbar,
                Page::Effects,
                Page::Advanced,
                Page::TextKeys,
                Page::LoginManager,
                Page::DefaultPrograms,
                Page::RemoteDesktop,
            ];
            match l.bar {
                Some(bar) if scrolls.contains(&pg) => {
                    assert!(
                        bar.height > bar.width && bar.right() <= w,
                        "{i:?}: {pg:?} scrolls down only: {bar:?}"
                    )
                }
                bar => assert!(
                    bar.is_none() || i == Interface::Glass,
                    "{i:?}: {pg:?} (managed {managed}) ends above the window's bottom"
                ),
            }
            for id in [propsheet::OK, propsheet::CANCEL, propsheet::APPLY] {
                let b = app.sheet.open().rect(id).unwrap();
                assert!(b.bottom() <= h, "{i:?}: {id} at {b:?} shows");
            }
        };
        for pg in Page::all() {
            fits(&mut app, pg, false);
        }
        let managed = remotehost::Remote {
            manager: true,
            ..remotehost::Remote::default()
        };
        remote_read(&mut app, managed, None);
        assert!(pages::managed(
            &app.sheet.pages[Page::RemoteDesktop.index()]
        ));
        fits(&mut app, Page::RemoteDesktop, true);
        if i == Interface::Glass {
            // Given back the row's height, every page ends above the window's bottom again,
            // except Glass's Appearance page, whose fourth check box under the backdrop rows
            // keeps a scrollbar down its right edge here and nothing along its bottom, the
            // Taskbar, Effects, Advanced, Text and Keys, Login Manager and Default Programs
            // pages, Fonts and Icons, whose full-width Family row runs it 6 px past the room
            // under Glass's taller page title, Screen Capture, whose Audio group also runs past
            // that room, and Privacy, whose list keeps its rows once the page scrolls.
            ctx.size = (w, h + app.sheet.row_height());
            app.event(MAIN, Event::Resized, &mut ctx);
            let mut c = Canvas::new(w as u32, ctx.size.1 as u32);
            for pg in Page::all() {
                app.sheet.tabs.open = pg.index();
                app.draw(MAIN, &mut c, &ctx);
                let l = app.sheet.layout(&ctx.text, ctx.forms().fonts.size_px);
                let scrolls = [
                    Page::Taskbar,
                    Page::Effects,
                    Page::Advanced,
                    Page::TextKeys,
                    Page::LoginManager,
                    Page::DefaultPrograms,
                    Page::FontsAndIcons,
                    Page::ScreenCapture,
                    Page::Privacy,
                ];
                if scrolls.contains(&pg) && l.bar.is_some() || pg == Page::Appearance {
                    let bar = l.bar.expect("the Appearance page scrolls down here");
                    assert!(
                        bar.height > bar.width && bar.right() <= c.width as i32,
                        "{pg:?} scrolls down only: {bar:?}"
                    );
                    continue;
                }
                assert_eq!(
                    l.bar, None,
                    "{pg:?} runs past the window by the row at most"
                );
            }
        }
    }
}

/// At 200% on a 1080-line screen, under every interface, the File types list keeps a header and
/// three rows, its scrollbar's arrows apart, and the page scrolls down to Change... and Restore
/// Default under it.
#[test]
fn at_200_percent_a_short_window_keeps_three_file_type_rows() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let dir = tmp(&format!("types-200-{}", i.as_str()));
        let path = dir.join("config.toml");
        std::fs::write(
            &path,
            format!("[appearance]\ninterface = \"{}\"\n", i.as_str()),
        )
        .unwrap();
        let mut app = SettingsApp::open(path, "us".into());
        app.defaults = Some(defaultspage::tests::defaults());
        app.refill_defaults();
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(i);
        ctx.text_size = 200;
        let (w, h) = client_at_200(i);
        ctx.size = (w, h);
        app.open_page(Page::DefaultPrograms, None);
        app.event(MAIN, Event::Resized, &mut ctx);
        let mut c = Canvas::new(w as u32, h as u32);
        app.draw(MAIN, &mut c, &ctx);
        let lay = listview::layout(&app.types, app.types_rect(), &ctx.forms().controls());
        assert!(lay.rows >= 3, "{i:?}: {} rows show", lay.rows);
        let bar = lay.scrollbar.expect("more types than rows scroll");
        assert!(
            bar.height >= 2 * bar.width,
            "{i:?}: {bar:?} keeps its arrows apart"
        );
        let page = app.sheet.layout(&ctx.text, ctx.forms().fonts.size_px).page;
        app.sheet
            .wheel(Some(propsheet::Hit::PageBar(BarHit::Track)), 100);
        app.draw(MAIN, &mut c, &ctx);
        let change = app.sheet.open().rect(defaultspage::CHANGE).unwrap();
        let types = app.types_rect();
        assert!(
            change.y > types.bottom() && change.bottom() <= page.bottom(),
            "{i:?}: Change... at {change:?} shows under the list at {types:?}"
        );
    }
}

/// At 200% on a 1440x900 or 1280x720 screen a window maximized, or as wide as it opens and as
/// tall as the work area, is shorter than the sheet under every interface: a page that scrolls
/// down, Glass's Appearance page among them, leaves its scrollbar room, so none scrolls sideways.
#[test]
fn at_200_percent_a_page_cut_short_leaves_its_scrollbar_room() {
    let screens = [(1440, 900), (1280, 720)];
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    for (((sw, sh), i), maximized) in (screens.into_iter())
        .flat_map(|s| looks.map(|i| (s, i)))
        .flat_map(|si| [(si, true), (si, false)])
    {
        let m = reprisekit::interfaces::theme_for(i)
            .with_text_size(200)
            .metrics;
        let (w, h) = FrameGeometry::client_size_for_total(
            &m,
            sw,
            sh - m.taskbar_height,
            maximized,
            Chrome::WINDOW,
        );
        let dir = tmp(&format!("cut-short-200-{}-{sh}-{maximized}", i.as_str()));
        let path = dir.join("config.toml");
        let config = format!("[appearance]\ninterface = \"{}\"\n", i.as_str());
        std::fs::write(&path, config).unwrap();
        let mut app = SettingsApp::open(path, "us".into());
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(i);
        ctx.text_size = 200;
        ctx.size = (w, h);
        ctx.maximized = maximized;
        app.event(MAIN, Event::Resized, &mut ctx);
        if !maximized {
            ctx.size = (app.initial_size().0.min(w), h);
            app.event(MAIN, Event::Resized, &mut ctx);
        }
        let (w, h) = ctx.size;
        let mut c = Canvas::new(w as u32, h as u32);
        for pg in Page::all() {
            app.sheet.tabs.open = pg.index();
            app.draw(MAIN, &mut c, &ctx);
            let l = app.sheet.layout(&ctx.text, ctx.forms().fonts.size_px);
            let at = format!("{i:?} {sw}x{sh} {w}x{h}");
            if (i, pg, maximized) == (Interface::Glass, Page::Appearance, true) {
                assert!(l.bar.is_some(), "{at}: {pg:?} scrolls down");
            }
            assert_eq!(l.hbar, None, "{at}: {pg:?} keeps to the page's width");
        }
    }
}

/// At 200% on a 960x540 work area (a 1920x1080 screen at scale 2) the window is narrower than
/// the sheet under every interface: Restore Defaults moves left to stay clear of OK, and the
/// whole button row shows.
#[test]
fn at_200_percent_a_window_narrower_than_the_sheet_keeps_restore_defaults_clear_of_ok() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let m = reprisekit::interfaces::theme_for(i)
            .with_text_size(200)
            .metrics;
        let (w, h) = FrameGeometry::client_size_for_total(
            &m,
            960,
            540 - m.taskbar_height,
            false,
            Chrome::WINDOW,
        );
        let dir = tmp(&format!("narrow-200-{}", i.as_str()));
        let path = dir.join("config.toml");
        std::fs::write(
            &path,
            format!("[appearance]\ninterface = \"{}\"\n", i.as_str()),
        )
        .unwrap();
        let mut app = SettingsApp::open(path, "us".into());
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(i);
        ctx.text_size = 200;
        assert!(
            ctx.forms().text.len(556) > w,
            "{i:?}: the sheet is wider than {w}"
        );
        ctx.size = (w, h);
        app.event(MAIN, Event::Resized, &mut ctx);
        let mut c = Canvas::new(w as u32, h as u32);
        let mut seen = 0;
        for pg in Page::all() {
            app.sheet.tabs.open = pg.index();
            app.draw(MAIN, &mut c, &ctx);
            let page = app.sheet.open();
            let Some(restore) = page.rect(propsheet::RESTORE) else {
                continue;
            };
            seen += 1;
            let [ok, cancel, apply] = [propsheet::OK, propsheet::CANCEL, propsheet::APPLY]
                .map(|id| page.rect(id).unwrap());
            assert!(
                restore.right() < ok.x,
                "{i:?} {pg:?}: {restore:?} clear of OK at {ok:?}"
            );
            assert!(
                restore.x >= 0 && apply.right() <= w && cancel.x > ok.right(),
                "{i:?} {pg:?}: the row {restore:?} .. {apply:?} shows in {w}"
            );
        }
        assert!(seen > 0, "{i:?}: pages with Restore Defaults");
    }
}

/// `--focus` names a control before the window has a size: once the window comes up shorter
/// than the sheet at 200%, the page scrolls to show the control.
#[test]
fn a_named_control_shows_once_a_short_window_cuts_its_page() {
    let mut app = app("focus-short");
    app.open_page(Page::Advanced, Some(pages::EDIT_FILE));
    let mut ctx = test_ctx();
    ctx.text_size = 200;
    ctx.size = (1914, 700);
    app.event(MAIN, Event::Resized, &mut ctx);
    let mut c = Canvas::new(1914, 700);
    app.draw(MAIN, &mut c, &ctx);
    let l = app.sheet.layout(&ctx.text, ctx.forms().fonts.size_px);
    assert!(l.bar.is_some(), "the page scrolls");
    assert_eq!(focused_id(&app), Some(pages::EDIT_FILE));
    let r = app.sheet.open().rect(pages::EDIT_FILE).unwrap();
    assert!(
        r.y >= l.page.y && r.bottom() <= l.page.bottom(),
        "{r:?} shows inside {:?}",
        l.page
    );
}

/// The High Contrast box's Settings... opens Text and Keys on its shortcut's check box at 200%
/// in a window that first holds the whole sheet and is then maximized shorter: the page scrolls
/// down to the box. A turn of the wheel after that is the user's.
#[test]
fn a_named_control_shows_when_the_window_turns_shorter_than_its_page() {
    const ID: &str = "high_contrast_shortcut";
    let mut app = app("focus-maximized");
    app.open_page(Page::TextKeys, Some(ID));
    let mut ctx = test_ctx();
    ctx.text_size = 200;
    ctx.size = (1440, 2000);
    app.event(MAIN, Event::Resized, &mut ctx);
    app.draw(MAIN, &mut Canvas::new(1440, 2000), &ctx);
    ctx.size = (1440, 870);
    ctx.maximized = true;
    app.event(MAIN, Event::Resized, &mut ctx);
    let mut c = Canvas::new(1440, 870);
    app.draw(MAIN, &mut c, &ctx);
    let l = app.sheet.layout(&ctx.text, ctx.forms().fonts.size_px);
    assert!(l.bar.is_some(), "the page scrolls");
    assert_eq!(focused_id(&app), Some(ID));
    let r = app.sheet.open().rect(ID).unwrap();
    assert!(
        r.y >= l.page.y && r.bottom() <= l.page.bottom(),
        "{r:?} shows inside {:?}",
        l.page
    );
    let wheel = PointerInput::Scroll {
        x: l.page.x + 10,
        y: l.page.y + 10,
        rows: -100,
    };
    app.event(MAIN, Event::Pointer(wheel), &mut ctx);
    let top = app.sheet.page_offset();
    ctx.size = (1440, 860);
    app.event(MAIN, Event::Resized, &mut ctx);
    app.draw(MAIN, &mut Canvas::new(1440, 860), &ctx);
    assert_eq!(
        app.sheet.page_offset(),
        top,
        "the page stays where the wheel left it"
    );
}

/// At 200% on a screen 1000 px wide the smallest sheet is wider than the window: the
/// buttons keep to the window's corner, and the page scrolls sideways to its right column.
#[test]
fn at_200_percent_a_window_narrower_than_the_sheet_scrolls_its_page_sideways() {
    let mut app = app("narrow-200");
    let mut ctx = test_ctx();
    ctx.text_size = 200;
    ctx.size = (1000, 1026);
    app.sheet.tabs.open = Page::Background.index();
    app.event(MAIN, Event::Resized, &mut ctx);
    let mut c = Canvas::new(1000, 1026);
    app.draw(MAIN, &mut c, &ctx);
    let client = app.sheet.client();
    assert!(client.0 <= 1000, "{client:?} fits the window");
    let l = app.sheet.layout(&ctx.text, ctx.forms().fonts.size_px);
    assert!(l.apply.right() <= 1000, "Apply at {:?} shows", l.apply);
    let hbar = l.hbar.expect("the page scrolls sideways");
    let browse = app.sheet.open().rect(backgroundpage::BROWSE).unwrap();
    assert!(
        browse.right() > hbar.right(),
        "Browse... starts past the page's edge"
    );
    app.sheet
        .wheel(Some(propsheet::Hit::PageHBar(BarHit::Track)), 100);
    let browse = app.sheet.open().rect(backgroundpage::BROWSE).unwrap();
    let bar = l.bar.map_or(hbar.right(), |b| b.x);
    assert!(browse.right() <= bar, "{browse:?} shows");
}

/// On a page cut narrow and short the Shortcuts page's list runs on under the page's
/// scrollbar: a press on its arrow there scrolls the page, and the list keeps its selection.
#[test]
fn the_page_scrollbar_over_the_side_list_scrolls_the_page() {
    let mut app = app("bar-over-list");
    let mut ctx = test_ctx();
    ctx.text_size = 200;
    ctx.size = (1000, 716);
    app.sheet.tabs.open = Page::Shortcuts.index();
    app.event(MAIN, Event::Resized, &mut ctx);
    let mut c = Canvas::new(1000, 716);
    app.draw(MAIN, &mut c, &ctx);
    let bar = app.sheet.layout(&ctx.text, ctx.forms().fonts.size_px).bar;
    let bar = bar.expect("the page scrolls");
    let list = app.on_page(pages::shortcuts(app.area()));
    let y = bar.bottom() - 4;
    assert!(
        list.contains(bar.x + 2, y),
        "{list:?} runs under the down arrow of {bar:?}"
    );
    let selected = app.shortcuts.selection.focus;
    let press = PointerInput::Press {
        x: bar.x + 2,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    app.event(MAIN, Event::Pointer(press), &mut ctx);
    assert!(app.sheet.page_offset().1 < 0, "the page scrolled down");
    assert_eq!(app.shortcuts.selection.focus, selected);
}

#[test]
fn the_quick_launch_rows_icons_load_at_the_text_size_and_again_when_it_changes() {
    let mut a = app("quick-icons");
    let root = tmp("quick-icons-theme");
    let apps = root.join("hicolor/scalable/apps");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(
        root.join("hicolor/index.theme"),
        "[Icon Theme]\nName=Hicolor\nDirectories=scalable/apps\n\n[scalable/apps]\nSize=32\nMinSize=8\nMaxSize=256\nType=Scalable\n",
    )
    .unwrap();
    std::fs::write(
        apps.join("application-x-executable.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="red"/></svg>"#,
    )
    .unwrap();
    let mut ctx = test_ctx();
    ctx.icons = reprisekit::icontheme::IconCache::new(IconTheme::load("hicolor", &[root]));
    a.quick = vec![quickpage::Launcher {
        file: "notes.desktop".into(),
        name: "Notes".into(),
        icon: None,
    }];
    let page = Page::StartMenu.index();
    quickpage::fill(&mut a.sheet.pages[page], &a.quick, None);
    a.quick_icons_due = true;
    let side = |a: &SettingsApp| match &a.sheet.pages[page].item(quickpage::LIST).unwrap().control {
        form::Control::ListBox { icons, .. } => icons[0].as_ref().map(|c| (c.width, c.height)),
        _ => None,
    };
    ctx.text_size = 200;
    a.prime_icons(&mut ctx);
    assert_eq!(side(&a), Some((32, 32)), "32 px at 200% text");
    ctx.text_size = 100;
    a.prime_icons(&mut ctx);
    assert_eq!(
        side(&a),
        Some((16, 16)),
        "16 px once the text is back at 100%"
    );
}

#[test]
fn the_mouse_test_folder_is_the_theme_folder_at_the_text_size_open_or_closed() {
    let mut a = app("click-test-icon");
    let root = tmp("click-test-theme");
    let places = root.join("hicolor/scalable/places");
    std::fs::create_dir_all(&places).unwrap();
    std::fs::write(
        root.join("hicolor/index.theme"),
        "[Icon Theme]\nName=Hicolor\nDirectories=scalable/places\n\n[scalable/places]\nSize=32\nMinSize=8\nMaxSize=256\nType=Scalable\n",
    )
    .unwrap();
    let svg = |name: &str, fill: &str| {
        std::fs::write(
            places.join(format!("{name}.svg")),
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="{fill}"/></svg>"#),
        )
        .unwrap()
    };
    svg("folder", "red");
    let mut ctx = test_ctx();
    ctx.icons = reprisekit::icontheme::IconCache::new(IconTheme::load(
        "hicolor",
        std::slice::from_ref(&root),
    ));
    let folder = |a: &SettingsApp| match &a.sheet.pages[Page::Mouse.index()]
        .item(pages::CLICK_TEST)
        .unwrap()
        .control
    {
        form::Control::Picture { canvas, .. } => canvas.clone().unwrap(),
        c => panic!("the folder is a picture, not {c:?}"),
    };
    ctx.text_size = 200;
    a.prime_icons(&mut ctx);
    let closed = folder(&a);
    assert_eq!(closed.get(32, 60), 0xFFFF_0000, "the theme's folder");
    let click = |time| reprisekit::pointer::Click {
        x: 0,
        y: 0,
        time,
        double_ms: 500,
    };
    a.click_test.press(true, click(1000));
    assert!(
        a.click_test.press(true, click(1100)),
        "a double click opens it"
    );
    a.prime_icons(&mut ctx);
    let open = folder(&a);
    assert_eq!(
        (open.get(4, 60), open.get(32, 60)),
        (0xFFFF_0000, 0xFFFF_0000),
        "open without an open folder in the theme, the theme's folder below its page"
    );
    assert_ne!(
        open.get(32, 8),
        0xFFFF_0000,
        "a page stands in the open folder"
    );
    svg("folder-open", "red");
    svg("folder-drag-accept", "blue");
    ctx.icons = reprisekit::icontheme::IconCache::new(IconTheme::load(
        "hicolor",
        std::slice::from_ref(&root),
    ));
    a.click_test = pages::ClickTest::default();
    a.prime_icons(&mut ctx);
    let c = folder(&a);
    assert_eq!((c.width, c.height), (64, 64), "64 px at 200% text");
    assert_eq!(c.get(32, 32), 0xFFFF_0000, "the theme's folder");
    ctx.text_size = 100;
    a.prime_icons(&mut ctx);
    assert_eq!(folder(&a).width, 32, "32 px once the text is back at 100%");
    let (first, second) = (click(1000), click(1100));
    a.click_test.press(true, first);
    assert!(a.click_test.press(true, second), "a double click opens it");
    a.prime_icons(&mut ctx);
    assert_eq!(
        folder(&a).get(16, 16),
        0xFF00_00FF,
        "the theme's open folder, past an open folder the same as the closed one"
    );
}

#[test]
fn the_start_menu_tree_permission_rows_and_chooser_rows_load_their_icons_at_the_text_size() {
    let mut a = app("tree-icons");
    let root = tmp("tree-icons-theme");
    let apps = root.join("hicolor/scalable/apps");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(
        root.join("hicolor/index.theme"),
        "[Icon Theme]\nName=Hicolor\nDirectories=scalable/apps\n\n[scalable/apps]\nSize=32\nMinSize=8\nMaxSize=256\nType=Scalable\n",
    )
    .unwrap();
    for name in ["application-x-executable", "folder"] {
        std::fs::write(
            apps.join(format!("{name}.svg")),
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="red"/></svg>"#,
        )
        .unwrap();
    }
    let mut ctx = test_ctx();
    ctx.icons = reprisekit::icontheme::IconCache::new(IconTheme::load("hicolor", &[root]));
    pages::fill_permissions(
        &mut a.permissions,
        &[("Notes".into(), "Screenshot".into(), true)],
    );
    a.permission_icons = vec![None];
    a.permission_icons_due = true;
    let program = reprisekit::controls::openwith::Program {
        id: "notes.desktop".into(),
        name: "Notes".into(),
        icon: Some("application-x-executable".into()),
        tell: "notes".into(),
    };
    a.chooser = Some(Chooser {
        purpose: Choosing::Default("text/plain".into()),
        stand_in: None,
        ow: reprisekit::controls::openwith::OpenWith::new("notes.txt", vec![program], vec![]),
        input: ChooserInput::opened(false),
        icon: None,
        row_icons: Vec::new(),
        icons_due: true,
    });
    a.menu_icons_due = true;
    let sides = |a: &SettingsApp| {
        let side = |c: Option<&Canvas>| c.map(|c| c.width);
        let tree = match &a.sheet.pages[Page::StartMenu.index()]
            .item(menupage::TREE)
            .unwrap()
            .control
        {
            form::Control::Tree(tv) => side(tv.roots[0].icon.as_ref()),
            _ => None,
        };
        let permission = side(a.permissions.rows[0].icon.as_deref());
        let chooser = a
            .chooser
            .as_ref()
            .unwrap()
            .row_icons
            .iter()
            .map(|c| side(c.as_ref()));
        (tree, permission, chooser.collect::<Vec<_>>())
    };
    ctx.text_size = 200;
    a.prime_icons(&mut ctx);
    assert_eq!(
        sides(&a),
        (Some(32), Some(32), vec![Some(32), Some(32)]),
        "32 px at 200% text"
    );
    ctx.text_size = 100;
    a.prime_icons(&mut ctx);
    assert_eq!(
        sides(&a),
        (Some(16), Some(16), vec![Some(16), Some(16)]),
        "16 px once the text is back at 100%"
    );
}

#[test]
fn the_page_left_open_is_kept_for_the_next_run() {
    let mut app = app("page-kept");
    let state = tmp("page-kept-state").join("settings.toml");
    app.state_path = Some(state.clone());
    let mut ctx = test_ctx();
    app.open_page(Page::TextKeys, None);
    app.event(MAIN, Event::Focus(false), &mut ctx);
    writes_landed(&mut app);
    assert_eq!(winstate::page(&state), Some(Page::TextKeys));
    app.open_page(Page::Mouse, None);
    app.event(MAIN, Event::Focus(false), &mut ctx);
    writes_landed(&mut app);
    assert_eq!(winstate::page(&state), Some(Page::Mouse));
}

#[test]
fn the_display_pages_text_size_link_opens_text_and_keys_on_the_text_size() {
    let mut a = app("text-size-link");
    a.open_page(Page::Display, None);
    a.sheet_event(propsheet::Event::Page(
        Page::Display.index(),
        form::Event::Pressed(displaypage::TEXT_SIZE_NOTE),
    ));
    assert_eq!(a.sheet.tabs.open, Page::TextKeys.index());
    assert_eq!(focused_id(&a), Some("text_size"));
}

#[test]
fn the_pointer_and_alerts_size_link_opens_cursor_on_the_size() {
    let mut a = app("pointer-size-link");
    a.open_page(Page::PointerAlerts, None);
    a.sheet_event(propsheet::Event::Page(
        Page::PointerAlerts.index(),
        form::Event::Pressed(pages::POINTER_SIZE_NOTE),
    ));
    assert_eq!(a.sheet.tabs.open, Page::Cursor.index());
    assert_eq!(focused_id(&a), Some("cursor_size"));
}

/// The smallest width leaves no room past the column for the page's scrollbar.
#[test]
fn a_sheet_cut_short_at_the_smallest_width_scrolls_its_pages_down_only() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let dir = tmp(&format!("cut-short-smallest-{}", i.as_str()));
        let path = dir.join("config.toml");
        let config = format!("[appearance]\ninterface = \"{}\"\n", i.as_str());
        std::fs::write(&path, config).unwrap();
        let mut app = SettingsApp::open(path, "us".into());
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(i);
        ctx.size = (900, 700);
        app.event(MAIN, Event::Resized, &mut ctx);
        let (w, min_h) = app.min_size(MAIN).unwrap();
        let shown = |app: &mut SettingsApp, ctx: &mut Ctx, pg: Page| {
            app.sheet.tabs.open = pg.index();
            let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
            app.draw(MAIN, &mut c, ctx);
            app.sheet.layout(&ctx.text, ctx.forms().fonts.size_px)
        };
        // Glass's 552x530 and 552x480.
        for h in [min_h - 32, min_h - 82] {
            ctx.size = (w, h);
            app.event(MAIN, Event::Resized, &mut ctx);
            for pg in Page::all() {
                let l = shown(&mut app, &mut ctx, pg);
                assert_eq!(
                    l.hbar, None,
                    "{i:?}: {pg:?} at {w}x{h} keeps to the page's width"
                );
            }
        }
        let heads = vec![
            displaypage::test_head("DP-1"),
            displaypage::test_head("HDMI-A-1"),
        ];
        app.event(MAIN, Event::Heads(heads), &mut ctx);
        let l = shown(&mut app, &mut ctx, Page::Display);
        assert!(l.bar.is_some(), "{i:?}: the Display page scrolls down");
        assert_eq!(
            l.hbar, None,
            "{i:?}: the rebuilt Display page keeps to the page's width"
        );
    }
}

/// Blue at 200% in its narrowest window, as tall as [`client_at_200`] gives for Blue: shorter than
/// the sheet, so every page leaves the page scrollbar room. The window is drawn on page `pg`.
fn narrowest_at_200(name: &str, pg: Page) -> (SettingsApp, Ctx) {
    let dir = tmp(name);
    let path = dir.join("config.toml");
    std::fs::write(&path, "[appearance]\ninterface = \"blue\"\n").unwrap();
    let mut app = SettingsApp::open(path, "us".into());
    let mut ctx = test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(Interface::Blue);
    ctx.text_size = 200;
    app.follow_text(&ctx);
    ctx.size = (app.min_window().0, client_at_200(Interface::Blue).1);
    app.event(MAIN, Event::Resized, &mut ctx);
    app.open_page(pg, None);
    let (w, h) = ctx.size;
    app.draw(MAIN, &mut Canvas::new(w as u32, h as u32), &ctx);
    (app, ctx)
}

#[test]
fn at_200_percent_tab_reaches_the_file_types_list_last_and_scrolls_it_into_view() {
    let (mut app, mut ctx) = narrowest_at_200("types-tab-200", Page::DefaultPrograms);
    ctx.size.1 = 560;
    app.defaults = Some(defaultspage::tests::defaults());
    app.refill_defaults();
    app.event(MAIN, Event::Resized, &mut ctx);
    let (w, h) = ctx.size;
    app.draw(MAIN, &mut Canvas::new(w as u32, h as u32), &ctx);
    app.sheet.focus_list();
    app.sheet_took_keyboard();
    let mut stops = 0;
    while !app.types_focus {
        tab(&mut app, &ctx, false);
        stops += 1;
        assert!(stops < 40, "Tab never reaches the File types list");
    }
    assert!(stops > 1, "the page's controls come before the list");
    let px = ctx.forms().fonts.size_px;
    let clip = app
        .sheet
        .page_clip(&ctx.text, px)
        .expect("the page scrolls");
    let list = app.types_rect();
    assert!(
        list.y >= clip.y && list.y < clip.bottom(),
        "the list's top {list:?} shows in {clip:?}"
    );
    let shows = |app: &SettingsApp| {
        let page = app.sheet.open();
        let r = page.focus().map(|i| page.rect(page.items[i].id).unwrap());
        r.filter(|r| clip.intersect(r) == *r)
    };
    tab(&mut app, &ctx, true);
    assert_eq!(
        focused_id(&app),
        Some(defaultspage::FILTER),
        "the filter is the stop before"
    );
    assert!(shows(&app).is_some(), "the filter shows in {clip:?}");
    tab(&mut app, &ctx, false);
    assert!(app.types_focus, "Tab comes back into the list");
    plain_key(&mut app, &ctx, keysym::DOWN);
    tab(&mut app, &ctx, false);
    let after = focused_id(&app);
    assert!(
        after == Some(defaultspage::CHANGE),
        "Change... is the stop after the list with a type picked, got {after:?}"
    );
    assert!(shows(&app).is_some(), "Change... shows in {clip:?}");
}

/// At 200% in a short window a press on a row of the File types list, partly shown, picks the
/// row under the pointer and leaves the page where it is.
#[test]
fn at_200_percent_a_press_on_a_partly_shown_file_types_list_picks_the_row_under_it() {
    let (mut app, mut ctx) = narrowest_at_200("types-press-200", Page::DefaultPrograms);
    ctx.size.1 = 560;
    app.defaults = Some(defaultspage::tests::defaults());
    app.refill_defaults();
    app.event(MAIN, Event::Resized, &mut ctx);
    let (w, h) = ctx.size;
    app.draw(MAIN, &mut Canvas::new(w as u32, h as u32), &ctx);
    let px = ctx.forms().fonts.size_px;
    let clip = (app.sheet.page_clip(&ctx.text, px)).expect("the page scrolls");
    while app.types_rect().y > clip.bottom() - clip.height / 4 {
        assert!(
            app.sheet.wheel_page(1) != propsheet::Event::None,
            "the page scrolls on"
        );
    }
    app.draw(MAIN, &mut Canvas::new(w as u32, h as u32), &ctx);
    let list = app.types_rect();
    assert!(
        list.y > clip.y && list.y < clip.bottom() && list.bottom() > clip.bottom(),
        "the list {list:?} shows only its top in {clip:?}"
    );
    let cm = ctx.forms().controls();
    let (x, y, row) = {
        let (list, rect, _) = app.side_list().expect("the File types list");
        let lay = listview::layout(list, rect, &cm);
        let x = lay.body.x + 8;
        (lay.body.y..lay.body.bottom().min(clip.bottom()))
            .rev()
            .find_map(|y| match list.hit(&lay, x, y) {
                listview::Hit::Row(row) => Some((x, y, row)),
                _ => None,
            })
            .expect("a row shows")
    };
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    app.event(MAIN, Event::Pointer(press), &mut ctx);
    assert_eq!(app.types.selection.picked(), Some(row), "the row pressed");
    assert_eq!(app.types_rect(), list, "the page keeps its scroll");
}

/// At 200% in a short window Enter on a search for a word on a File types row far down the list
/// picks that row and scrolls the page until it shows, the keyboard on the list.
#[test]
fn at_200_percent_a_search_hit_on_a_file_types_row_scrolls_the_page_to_it() {
    let (mut app, mut ctx) = narrowest_at_200("types-search-200", Page::Appearance);
    ctx.size.1 = 560;
    let mimes: Vec<String> = (0..16).map(|i| format!("text/x-kind{i:02}")).collect();
    let mut mimes: Vec<&str> = mimes.iter().map(String::as_str).collect();
    mimes.push("text/x-pdf");
    let viewer = defaultspage::tests::app("viewer.desktop", "Viewer", "viewer %f", &mimes, &[]);
    app.defaults = Some(defaultspage::Defaults::new(
        vec![viewer],
        Default::default(),
        vec![String::new()],
        0,
        &Default::default(),
        &|_| None,
    ));
    app.refill_defaults();
    app.event(MAIN, Event::Resized, &mut ctx);
    let (w, h) = ctx.size;
    app.draw(MAIN, &mut Canvas::new(w as u32, h as u32), &ctx);
    find(&mut app, &mut ctx, "pdf");
    plain_key(&mut app, &ctx, keysym::RETURN);
    app.draw(MAIN, &mut Canvas::new(w as u32, h as u32), &ctx);
    assert_eq!(registry::open(&app.sheet), Page::DefaultPrograms);
    assert!(app.types_focus, "the File types list holds the keyboard");
    let last = app.types.rows.len() - 1;
    assert_eq!(
        app.types.selection.picked(),
        Some(last),
        "the row holding pdf"
    );
    let px = ctx.forms().fonts.size_px;
    let clip = (app.sheet.page_clip(&ctx.text, px)).expect("the page scrolls");
    let cm = ctx.forms().controls();
    let (list, rect, _) = app.side_list().expect("the File types list");
    let lay = listview::layout(list, rect, &cm);
    assert_eq!(
        list.top,
        last + 1 - lay.rows,
        "the picked row is the list's last shown"
    );
    let row = list.row_rect(&lay, last);
    assert_eq!(
        clip.intersect(&row),
        row,
        "the picked row shows whole in {clip:?}"
    );
}

/// At 200% a program whose name is wider than the column keeps its combo as wide as the others,
/// ending where the File types list does, left of the page scrollbar.
#[test]
fn at_200_percent_a_long_program_name_keeps_its_combo_in_the_column() {
    let (mut app, ctx) = narrowest_at_200("long-program-200", Page::DefaultPrograms);
    app.defaults = Some(defaultspage::tests::defaults());
    app.refill_defaults();
    let pg = Page::DefaultPrograms.index();
    let rows = ["Notepad (reprise-notepad-from-a-long-desktop-entry)".to_string()];
    app.sheet.pages[pg].set_combo_rows("dp_editor", &rows, 0, 12);
    let (w, h) = ctx.size;
    app.draw(MAIN, &mut Canvas::new(w as u32, h as u32), &ctx);
    let bar = app.sheet.layout(&ctx.text, ctx.forms().fonts.size_px).bar;
    let bar = bar.expect("the page scrolls down");
    let page = &app.sheet.pages[pg];
    let list = page.rect(defaultspage::TYPES).unwrap();
    for id in defaultspage::KINDS
        .iter()
        .map(|k| k.id)
        .chain([defaultspage::TERMINAL])
    {
        let r = page.rect(id).unwrap();
        assert_eq!(
            r.right(),
            list.right(),
            "{id} ends where the File types list does"
        );
        assert!(r.right() < bar.x, "{id} ends left of the page scrollbar");
    }
}

/// At 200% in a window that narrows the page for its scrollbar, the Keyboard page's Compose
/// key combo keeps 8 px before "Caps Lock:", and each column's combos and field end together.
#[test]
fn at_200_percent_the_keyboard_columns_keep_their_gap() {
    let (app, _) = narrowest_at_200("keyboard-200", Page::Keyboard);
    let page = &app.sheet.pages[Page::Keyboard.index()];
    let r = |id: &str| page.rect(id).unwrap();
    assert!(
        r(pages::KB_COMPOSE).right() + 8 <= r("caps_label").x,
        "{:?} ends 8 px before {:?}",
        r(pages::KB_COMPOSE),
        r("caps_label")
    );
    assert_eq!(r(pages::KB_COMPOSE).right(), r(pages::KB_MODEL).right());
    assert_eq!(r(pages::KB_CAPS).right(), r("kb_options").right());
}

#[test]
fn at_200_percent_the_on_screen_keyboard_note_fits_its_line() {
    let (mut app, ctx) = narrowest_at_200("osk-200", Page::Keyboard);
    sample_startup(&mut app);
    for (installed, exec) in [(false, "sh"), (true, "sh"), (true, "squeekboard")] {
        app.osk_installed = installed;
        app.entries[0].exec_line = exec.into();
        app.show_osk_note();
        let page = &app.sheet.pages[Page::Keyboard.index()];
        let width = page.rect("osk_note").unwrap().width;
        let px = ctx.forms().fonts.size_px;
        let rows = page.note_rows("osk_note", &ctx.text, width, px);
        assert_eq!(rows, Some(1), "installed {installed}, starts {exec}");
    }
}

/// At 200% the Region and Language page's add-a-language note holds every row it wraps to and
/// keeps 20 px above the group under it.
#[test]
fn at_200_percent_the_region_note_holds_its_rows_above_the_system_group() {
    let (app, ctx) = narrowest_at_200("region-200", Page::RegionLanguage);
    let page = &app.sheet.pages[Page::RegionLanguage.index()];
    let note = page.rect("region_add_locale_note").unwrap();
    let forms = ctx.forms();
    let rows = page.note_rows(
        "region_add_locale_note",
        &ctx.text,
        note.width,
        forms.fonts.size_px,
    );
    let rows = rows.unwrap() as i32;
    let tall = forms.text.len(rows * reprisekit::classic::widgets::LINE_H);
    assert!(note.height >= tall, "{note:?} holds {rows} rows, {tall} px");
    let group = page.rect("region_system_group").unwrap();
    assert_eq!(group.y - note.bottom(), 20);
}
