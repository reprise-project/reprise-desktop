use super::*;

fn remote_on(a: &mut SettingsApp) {
    let remote = remotehost::Remote { enabled: true, ..remotehost::Remote::default() };
    a.remote_job = answered(remotehost::Reading { remote, failed: None });
    assert!(a.wake().redraw);
}

/// Whole inside the open page, which scrolls in `ctx`'s window.
fn shows_at_200(a: &mut SettingsApp, ctx: &Ctx, id: &str) -> bool {
    let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    a.draw(MAIN, &mut c, ctx);
    let l = a.sheet.layout(&ctx.text, ctx.forms().fonts.size_px);
    let r = a.sheet.open().rect(id).unwrap();
    l.bar.is_some() && r.y >= l.page.y && r.bottom() <= l.page.bottom()
}

/// The read may land before or after the window has its size.
#[test]
fn a_named_control_greyed_until_its_page_is_read_takes_the_keyboard_once_lit() {
    let border = "remote_border";
    let mut ctx = test_ctx();
    ctx.text_size = 200;
    ctx.size = (1914, 700);

    let mut a = app("focus-remote");
    a.open_page(Page::RemoteDesktop, Some(border));
    assert_ne!(focused_id(&a), Some(border), "greyed, it waits");
    a.event(MAIN, Event::Resized, &mut ctx);
    assert_ne!(focused_id(&a), Some(border), "still greyed");
    remote_on(&mut a);
    assert!(shows_at_200(&mut a, &ctx, border));
    assert_eq!(focused_id(&a), Some(border));

    let mut b = app("focus-remote-early");
    b.open_page(Page::RemoteDesktop, Some(border));
    remote_on(&mut b);
    b.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(focused_id(&b), Some(border), "read before the window had its size");
    assert!(shows_at_200(&mut b, &ctx, border));
}

#[test]
fn a_key_before_the_read_drops_the_named_control() {
    let mut a = app("focus-remote-key");
    let mut ctx = test_ctx();
    a.open_page(Page::RemoteDesktop, Some("remote_border"));
    a.event(MAIN, Event::Resized, &mut ctx);
    let tab = key_input(keysym::TAB, Mods::default(), None);
    a.event(MAIN, Event::Key(tab), &mut ctx);
    let after_key = focused_id(&a);
    assert_ne!(after_key, Some("remote_border"));
    remote_on(&mut a);
    let mut c = Canvas::new(10, 10);
    a.draw(MAIN, &mut c, &ctx);
    assert_eq!(focused_id(&a), after_key);
}

fn asked(args: &[&str]) -> Result<Command, String> {
    command(args.iter().map(OsString::from))
}

fn page_asked(args: &[&str]) -> Option<(Page, Option<String>)> {
    match asked(args) {
        Ok(Command::Sheet(page)) => page,
        other => panic!("{args:?}: {other:?}"),
    }
}

#[test]
fn the_page_argument_names_a_page() {
    let args = |v: &[&str]| page_asked(v).map(|a| a.0);
    assert_eq!(args(&["--page", "night-light"]), Some(Page::NightLight));
    assert_eq!(args(&["--page=fonts-and-icons"]), Some(Page::FontsAndIcons));
    assert_eq!(args(&["--page", "nowhere"]), None);
    assert_eq!(args(&["--page", "--help"]), None, "a value, even one that reads as a flag");
    assert_eq!(args(&["--page=display", "--focus", "dpi"]), Some(Page::Display));
    assert_eq!(args(&[]), None);
}

#[test]
fn the_sheet_reopens_on_the_page_it_shows() {
    use repriseapp::Extended;
    let mut a = app("reopen-page");
    for page in Page::all() {
        a.sheet.tabs.open = page.index();
        let arg = a.reopen(MAIN).unwrap();
        assert_eq!(page_asked(&[&arg]).map(|a| a.0), Some(page));
    }
    assert_eq!(a.reopen(WinId::named("add")), None, "only the sheet");
}

#[test]
fn help_and_arguments_that_ask_for_nothing_get_the_usage_instead_of_a_window() {
    assert_eq!(asked(&["--help"]), Ok(Command::Help));
    assert_eq!(asked(&["--page", "display", "-h"]), Ok(Command::Help));
    for (args, line) in [
        (&["--frobnicate=1"][..], "Unknown option --frobnicate=1."),
        (&["display"], "Unknown option display."),
        (&["--export"], "--export needs a value after it."),
        (&["--page=display", "--focus"], "--focus needs a value after it."),
    ] {
        assert_eq!(asked(args), Err(line.into()));
    }
}

#[test]
fn the_usage_lists_every_page_name() {
    let text = usage();
    for p in Page::all() {
        assert!(text.contains(p.name()), "the usage names {}", p.name());
    }
}

#[test]
fn export_and_import_take_a_file_and_run_without_a_window() {
    let file = || PathBuf::from(OsStr::from_bytes(b"/home/u/caf\xe9=1.toml"));
    let joined = OsStr::from_bytes(b"--import=/home/u/caf\xe9=1.toml").to_owned();
    let export = command(["--export".into(), file().into()]);
    assert_eq!(export, Ok(Command::Backup(BackupVerb::Export(file()))));
    assert_eq!(command([joined]), Ok(Command::Backup(BackupVerb::Import(file()))));
}

#[test]
fn the_focus_argument_names_a_control_on_the_page() {
    let mouse_keys = Some((Page::PointerAlerts, Some("mouse_keys".to_string())));
    assert_eq!(page_asked(&["--page", "accessibility", "--focus", "mouse_keys"]), mouse_keys);
    assert_eq!(page_asked(&["--focus=mouse_keys", "--page=accessibility"]), mouse_keys);
    assert_eq!(page_asked(&["--focus", "mouse_keys"]), None, "no page, no focus");
    assert_eq!(page_asked(&["--page", "pointer-and-alerts", "--focus", "mouse_keys"]), mouse_keys);
}

#[test]
fn focus_on_a_moved_control_opens_its_new_page() {
    assert_eq!(
        page_asked(&["--page", "text-and-keys", "--focus", "mouse_keys"]),
        Some((Page::PointerAlerts, Some("mouse_keys".into())))
    );
    assert_eq!(
        page_asked(&["--page", "advanced", "--focus", "clipboard_history"]),
        Some((Page::Privacy, Some("clipboard_history".into())))
    );
    assert_eq!(
        page_asked(&["--page", "keyboard", "--focus", "sc_add"]),
        Some((Page::Shortcuts, Some("sc_add".into()))),
        "the shortcut list's controls left the Keyboard page"
    );
    let mut a = app("moved-focus");
    a.open_page(Page::Privacy, Some("clipboard_history"));
    let page = a.sheet.open();
    assert_eq!(page.focus().map(|i| page.items[i].id), Some("clipboard_history"));
    assert_eq!(
        page_asked(&["--page", "sound", "--focus", "nowhere"]),
        Some((Page::Sound, Some("nowhere".into()))),
        "an id no page holds leaves the page as named"
    );
}

#[test]
fn a_handed_old_name_opens_its_renamed_page() {
    let mut a = app("old-name");
    assert!(a.request(&page_request("vision")));
    assert_eq!(registry::open(&a.sheet), Page::MagnifierFilters);
}

#[test]
fn a_request_with_a_control_opens_its_page_with_the_keyboard_on_it() {
    let mut a = app("focus-request");
    let req = |page: &str, id: &str| instance::Request {
        action: Some((PAGE_ACTION.into(), vec![page.into(), id.into()])),
        handoff: Default::default(),
    };
    let focused = |a: &SettingsApp| {
        let page = a.sheet.open();
        page.focus().map(|i| page.items[i].id)
    };
    assert!(a.request(&req("accessibility", "slow_keys")));
    assert_eq!(a.sheet.tabs.open, Page::TextKeys.index());
    assert!(!a.sheet.tabs.focused, "the page strip lets go of the keyboard");
    assert_eq!(focused(&a), Some("slow_keys"));
    assert!(a.request(&req("accessibility", "sticky_keys")), "the open page still moves the focus");
    assert_eq!(focused(&a), Some("sticky_keys"));
}

#[test]
fn a_page_handed_a_missing_control_opens_as_it_would_without_one() {
    let mut a = app("open-missing");
    a.open_page(Page::Shortcuts, Some("missing"));
    assert_eq!(holders(&a), SIDE_LIST);
}

#[test]
fn display_opened_by_name_has_the_keyboard_on_the_screens_once_they_are_listed() {
    let mut a = app("display-by-name");
    a.open_page(Page::Display, None);
    for heads in [["DP-1"].as_slice(), &["DP-1", "HDMI-A-1"]] {
        let heads = heads.iter().map(|n| displaypage::test_head(n)).collect();
        a.heads_changed(heads, &mut Default::default());
        assert_eq!(focused_id(&a), Some(displaypage::ARRANGE));
    }
    a.sheet.focus_control(reprisekit::controls::form::CANCEL);
    a.heads_changed(vec![displaypage::test_head("DP-1")], &mut Default::default());
    assert_eq!(focused_id(&a), Some(reprisekit::controls::form::CANCEL));
}
