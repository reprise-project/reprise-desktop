use super::*;
use reprisebus::testbus::{bus_with_no_services, service};
use reprisebus::testsession::{TestDir as _, alone};

fn forget_enabled(app: &SettingsApp) -> bool {
    app.sheet.pages[Page::Privacy.index()].enabled(pages::FORGET).unwrap()
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn stored(kind: Kind, apps: &[(&str, &[&str])]) -> (Kind, Vec<Held>) {
    let apps = apps.iter().map(|(app, v)| (app.to_string(), strings(v)));
    (kind, by_id(kind, apps.collect()))
}

#[test]
fn permission_answers_list_the_prompts_then_each_tables_and_skip_the_ones_still_to_ask() {
    let agent = std::collections::BTreeMap::from([("org.example.Weather".to_string(), false)]);
    let portal = vec![
        stored(
            Kind::Location,
            &[
                ("org.example.City", &["CITY", "1"]),
                ("org.example.Empty", &[]),
                ("org.gnome.Maps", &["EXACT", "1234"]),
                ("org.gnome.Weather", &["NONE", "0"]),
            ],
        ),
        stored(
            Kind::Background,
            &[
                ("org.example.Asked", &["ask"]),
                ("org.example.Sync", &["yes"]),
                ("org.example.Idle", &["no"]),
            ],
        ),
        stored(Kind::Screenshot, &[("org.example.Shot", &["yes"])]),
        stored(Kind::Wallpaper, &[("org.example.Paint", &["no"]), ("org.example.Blank", &[])]),
        stored(
            Kind::InputCapture,
            &[
                ("org.example.Share", &["yes"]),
                ("org.example.Pad", &["yes", "keyboard", "pointer"]),
            ],
        ),
    ];
    let got: Vec<(String, Kind, bool, bool)> = permission_answers(agent, portal)
        .into_iter()
        .map(|a| (a.app, a.kind, a.allow, !a.ids.is_empty()))
        .collect();
    let want = [
        ("org.example.Weather", Kind::Location, false, false),
        ("org.example.City", Kind::Location, true, true),
        ("org.example.Empty", Kind::Location, false, true),
        ("org.gnome.Maps", Kind::Location, true, true),
        ("org.gnome.Weather", Kind::Location, false, true),
        ("org.example.Sync", Kind::Background, true, true),
        ("org.example.Idle", Kind::Background, false, true),
        ("org.example.Shot", Kind::Screenshot, true, true),
        ("org.example.Paint", Kind::Wallpaper, false, true),
        ("org.example.Share", Kind::InputCapture, true, true),
        ("org.example.Pad", Kind::InputCapture, true, true),
    ]
    .map(|(app, k, allow, portal)| (app.to_string(), k, allow, portal));
    assert_eq!(got, want);
}

#[test]
fn each_permission_is_kept_in_the_store_table_and_id_of_its_portal() {
    let own: Vec<_> =
        Kind::ALL.iter().filter(|k| k.table() == k.name()).map(|k| k.name()).collect();
    assert_eq!(
        own,
        [
            "location",
            "background",
            "screenshot",
            "wallpaper",
            "input-capture",
            "usb-devices",
            "screencast",
            "remote-desktop"
        ]
    );
    assert_eq!((Kind::Camera.table(), Kind::Camera.name()), ("devices", "camera"));
}

#[test]
fn a_remote_control_row_says_when_one_of_its_grants_answers_prompts() {
    let yes = |app: &str| [(app.to_string(), strings(&["yes"]))];
    let held = by_token([
        ("t1".to_string(), false, yes("org.example.Desk")),
        ("t2".to_string(), true, yes("org.example.Desk")),
        ("t3".to_string(), false, yes("org.example.Pad")),
    ]);
    let rows: Vec<String> =
        permission_answers(Default::default(), vec![(Kind::RemoteDesktop, held)])
            .iter()
            .map(|a| a.label())
            .collect();
    assert_eq!(rows, ["Remote control and prompts", "Remote control"]);
}

#[test]
fn a_token_table_lists_each_program_once_with_every_token_that_holds_it() {
    let token = |id: &str, apps: &[&str]| {
        let apps = apps.iter().map(|a| (a.to_string(), strings(&["yes"])));
        (id.to_string(), false, apps.collect::<Vec<_>>())
    };
    let held = by_token([
        token("t3", &["org.example.Cast"]),
        token("t1", &["org.example.Cast", "org.example.Meet"]),
        token("t2", &["org.example.Meet"]),
        token("t4", &["org.example.Cast"]),
    ]);
    let got: Vec<(&str, Vec<&str>)> = (held.iter())
        .map(|h| (h.app.as_str(), h.ids.iter().map(String::as_str).collect()))
        .collect();
    assert_eq!(
        got,
        [("org.example.Cast", vec!["t1", "t3", "t4"]), ("org.example.Meet", vec!["t1", "t2"]),]
    );
    let rows: Vec<(String, Kind, bool)> =
        permission_answers(Default::default(), vec![(Kind::ScreenCast, held)])
            .into_iter()
            .map(|a| (a.app, a.kind, a.allow))
            .collect();
    assert_eq!(
        rows,
        [
            ("org.example.Cast".to_string(), Kind::ScreenCast, true),
            ("org.example.Meet".to_string(), Kind::ScreenCast, true),
        ]
    );
}

#[test]
fn a_row_names_its_program_by_desktop_entry_then_app_id() {
    let text = "[Desktop Entry]\nType=Application\nName=Maps\nExec=maps\n";
    let file = "org.gnome.Maps.desktop".parse().unwrap();
    let entries = [reprisefs::apps::parse_desktop(text, &file).unwrap()];
    for (app, name) in [
        ("org.gnome.Maps", "Maps"),
        ("org.gnome.maps", "org.gnome.maps"),
        ("", "Unidentified programs"),
    ] {
        assert_eq!(crate::permissions::program(app, &entries).0, name);
    }
}

fn read_permissions_on_privacy(app: &mut SettingsApp) {
    app.sheet.tabs.open = Page::Privacy.index();
    app.ensure_permissions();
    let found = app.reading_permissions.take().expect("a read under way").recv().unwrap();
    app.show_permissions(found);
}

fn cells(app: &SettingsApp) -> Vec<Vec<String>> {
    app.permissions.rows.iter().map(|r| r.cells.clone()).collect()
}

#[test]
fn the_permission_list_is_read_off_the_loop_once_the_privacy_page_shows() {
    let dir = scratch("location-lazy");
    let file = dir.file("location.toml", "[apps]\n\"org.example.NoSuchMaps\" = true\n");
    let mut app = SettingsApp::open(dir.join("config.toml"), "us".into());
    app.location_file = file;
    assert!(app.permissions.rows.is_empty());
    app.ensure_permissions();
    assert!(app.reading_permissions.is_none());

    app.sheet.tabs.open = Page::Privacy.index();
    app.ensure_permissions();
    assert!(app.reading_permissions.is_some());
    assert_eq!(cells(&app), [["Loading...", "", ""].map(String::from)]);
    app.permissions.selection.set_only(Some(0));
    app.sync_apply();
    assert!(!forget_enabled(&app), "Forget stays greyed while loading");

    let found = app.reading_permissions.take().unwrap().recv().unwrap();
    app.show_permissions(found);
    assert_eq!(cells(&app), [["org.example.NoSuchMaps", "Location", "Allowed"].map(String::from)]);
    assert_eq!(app.permissions.selection.focus, None, "the loading row's pick is dropped");
    app.ensure_permissions();
    assert!(app.reading_permissions.is_none());
}

#[test]
fn forget_drops_a_location_answer_from_the_file() {
    let dir = scratch("location");
    let file = dir.file(
        "location.toml",
        "[apps]\n\"org.example.NoSuchMaps\" = true\n\"org.example.NoSuchWeather\" = false\n",
    );
    let mut app = SettingsApp::open(dir.join("config.toml"), "us".into());
    app.location_file = file.clone();
    read_permissions_on_privacy(&mut app);
    assert_eq!(
        cells(&app),
        [
            ["org.example.NoSuchMaps", "Location", "Allowed"],
            ["org.example.NoSuchWeather", "Location", "Denied"],
        ]
        .map(|r| r.map(String::from))
    );
    assert!(!forget_enabled(&app), "Forget greys with no row picked");

    app.permissions.selection.set_only(Some(0));
    app.sync_apply();
    assert!(forget_enabled(&app));
    app.forget_permission();
    assert_eq!(
        repriseconf::location::load_from(&file),
        std::collections::BTreeMap::from([("org.example.NoSuchWeather".to_string(), false)])
    );
    assert!(app.forget_done());
    assert_eq!(app.permissions.rows.len(), 1);
    assert_eq!(app.permissions.rows[0].cells[0], "org.example.NoSuchWeather");
    assert!(crate::permissions::FORGOTTEN.take().is_empty(), "the store is left alone");
    assert!(!app.dirty(), "Forget leaves nothing for Apply");
}

#[test]
fn f5_and_a_change_in_the_store_read_the_list_again_and_keep_the_picked_row() {
    let (mut app, mut ctx) = (app("reread-permissions"), test_ctx());
    app.location_file = scratch("reread-permissions-location").join("location.toml");
    let remember = |app: &SettingsApp, name: &str| {
        repriseconf::location::remember_in(&app.location_file, name, true).unwrap();
    };
    remember(&app, "org.example.C");
    read_permissions_on_privacy(&mut app);
    app.permissions.selection.set_only(Some(0));
    let f5 = Event::Key(KeyInput::for_tests(keysym::F5, Mods::default()));
    for (n, name, ev) in [(1, "org.example.A", f5), (2, "org.example.B", Event::Wake)] {
        remember(&app, name);
        let touched = matches!(ev, Event::Wake);
        app.permissions_touched.store(touched, std::sync::atomic::Ordering::Release);
        app.event(MAIN, ev, &mut ctx);
        assert!(forget_enabled(&app), "the rows stay usable meanwhile");
        assert_eq!(app.permissions.rows.len(), n);
        let found = app.reading_permissions.take().expect(name).recv().unwrap();
        app.show_permissions(found);
        assert_eq!(app.permissions.rows.len(), n + 1);
        assert_eq!(app.permissions.selection.picked(), Some(n), "still C");
    }
    app.event(MAIN, Event::Wake, &mut ctx);
    assert!(app.reading_permissions.is_none(), "nothing changed");
}

/// Answers as dbus-broker does for a store that it could not start.
struct NotStarted;

#[zbus::interface(name = "org.freedesktop.impl.portal.PermissionStore")]
impl NotStarted {
    fn lookup(&self, _table: String, _id: String) -> zbus::fdo::Result<()> {
        Err(zbus::fdo::Error::NameHasNoOwner("Could not activate remote peer".into()))
    }
}

#[test]
fn a_list_the_store_did_not_give_whole_says_so_but_not_where_there_is_no_store() {
    // Run alone: the session bus is the process's.
    if !alone(|_| ()) {
        return;
    }
    let mut app = app("unread-permissions");
    let note = |app: &SettingsApp| match app.sheet.open().control(pages::PERMISSIONS_NOTE) {
        Some(form::Control::Lines(lines)) => lines.concat(),
        c => panic!("a note, not {c:?}"),
    };
    read_permissions_on_privacy(&mut app);
    assert_eq!(note(&app), "This list is not complete. Press F5 to read it again.");
    let bus = bus_with_no_services();
    // SAFETY: this process runs no other test.
    unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.1) };
    app.permissions_due = true;
    read_permissions_on_privacy(&mut app);
    assert_eq!(note(&app), "");
    let store = "org.freedesktop.impl.portal.PermissionStore";
    let at = "/org/freedesktop/impl/portal/PermissionStore";
    let _store = reprisebus::wait(service(&bus.1, store, |b| b.serve_at(at, NotStarted)));
    app.permissions_due = true;
    read_permissions_on_privacy(&mut app);
    assert_eq!(note(&app), "This list is not complete. Press F5 to read it again.");
}

#[test]
fn the_answer_column_shows_every_answer_whole() {
    use reprisekit::controls::listview::cell_width;
    reprisekit::pins::fonts();
    let text = reprisekit::text::TextRenderer::load(&FontConfig::default());
    let mut app = app("answer-column");
    let row = |allow| ("Maps".into(), "Location".into(), allow);
    pages::fill_permissions(&mut app.permissions, &[row(true), row(false)]);
    for pct in [100, 200] {
        let t = Theme::default().with_form_text(pct);
        app.fit_columns(&t, &text);
        let room = app.permissions.columns[2].width;
        for answer in cells(&app).into_iter().map(|c| c[2].clone()) {
            let w = cell_width(&answer, &text, t.fonts.size_px, t.text);
            assert!(w <= room, "{answer} takes {w} of {room} px at {pct}%");
        }
    }
}

#[test]
fn forget_deletes_the_picked_answer_from_its_table_in_the_store() {
    let mut app = app("forget-permission");
    app.open_page(Page::Privacy, None);
    app.permissions_due = false;
    let answer = |app: &str, kind: Kind| crate::permissions::PermissionAnswer {
        app: app.into(),
        kind,
        allow: true,
        prompts: false,
        ids: vec![kind.name().into()],
    };
    app.show_permissions(crate::permissions::PermissionList {
        answers: vec![
            answer("org.example.Shot", Kind::Screenshot),
            answer("org.example.Call", Kind::Camera),
        ],
        rows: vec![
            ("Shot".into(), Kind::Screenshot.label(), true),
            ("Call".into(), Kind::Camera.label(), true),
        ],
        icons: vec![None, None],
        unread: false,
    });
    app.permissions.selection.set_only(Some(1));
    app.sync_apply();
    app.forget_permission();
    assert_eq!(
        crate::permissions::FORGOTTEN.take(),
        [["devices", "camera", "org.example.Call"].map(String::from)]
    );
    assert_eq!(app.permissions.rows.len(), 2, "the row stays until the job answers");
    assert!(!forget_enabled(&app), "Forget greys while the job runs");
    app.forget_permission();
    assert!(crate::permissions::FORGOTTEN.take().is_empty(), "a second Forget waits for the first");
    assert!(app.forget_done());
    assert!(!app.forget_done(), "the reply is taken once");
    assert_eq!(cells(&app), [["Shot", "Screenshots", "Allowed"].map(String::from)]);
    assert!(!forget_enabled(&app), "nothing is picked after a Forget");
}

#[test]
fn forget_has_the_portal_forget_the_programs_tokens_and_says_when_it_shares_on() {
    let mut app = app("forget-tokens");
    app.open_page(Page::Privacy, None);
    app.permissions_due = false;
    let answer = |app: &str, kind, ids: &[&str]| crate::permissions::PermissionAnswer {
        app: app.into(),
        kind,
        allow: true,
        prompts: false,
        ids: strings(ids),
    };
    app.show_permissions(crate::permissions::PermissionList {
        answers: vec![
            answer("org.example.Cast", Kind::ScreenCast, &["c1"]),
            answer("org.example.Drive", Kind::RemoteDesktop, &["r1", "r3"]),
            answer("org.example.Meet", Kind::RemoteDesktop, &["r2", "r3"]),
        ],
        rows: vec![
            ("Cast".into(), Kind::ScreenCast.label(), true),
            ("Drive".into(), Kind::RemoteDesktop.label(), true),
            ("Meet".into(), Kind::RemoteDesktop.label(), true),
        ],
        icons: vec![None, None, None],
        unread: false,
    });
    app.permissions.selection.set_only(Some(1));
    app.sync_apply();
    app.forget_permission();
    assert!(app.forget_done());
    assert_eq!(
        crate::permissions::FORGOTTEN.take(),
        ["", "r1", "r3"].map(|id| ["remote-desktop", id, "org.example.Drive"].map(String::from)),
        "the portal's list, then what is left in the store"
    );
    let shown = |app: &SettingsApp| app.error.shown().map(|b| b.fields.text.clone());
    assert_eq!(shown(&app), None, "it does not control the computer now");
    assert_eq!(
        cells(&app),
        [["Cast", "Share the screen", "Allowed"], ["Meet", "Remote control", "Allowed"],]
            .map(|r| r.map(String::from))
    );
    crate::permissions::GOES_ON.set(true);
    for (left, name, what) in [(1, "Cast", "sharing"), (0, "Meet", "controlling")] {
        app.permissions.selection.set_only(Some(0));
        app.forget_permission();
        if left == 0 {
            // The store's change can read the list again before the portal answers.
            app.show_permissions(Default::default());
        }
        assert!(app.forget_done());
        assert_eq!(app.permissions.rows.len(), left);
        let text = shown(&app).expect("the box that says it goes on");
        assert!(text.contains(name) && text.contains(what), "{text}");
        app.error.close();
    }
    crate::permissions::GOES_ON.set(false);
}

#[test]
fn recent_items_that_could_not_be_cleared_are_told_with_the_reason() {
    let mut app = app("recent-not-cleared");
    app.recent_cleared(Err(std::io::ErrorKind::PermissionDenied.into()));
    let text = app.error.shown().expect("a box").fields.text.clone();
    assert!(text.contains("Access is denied"), "{text}");
}

#[test]
fn forget_saved_layouts_drops_the_file_and_greys_the_button() {
    let mut app = app("forget-layouts");
    let mut ctx = test_ctx();
    app.display.layouts = scratch("forget-layouts").join("displays.toml");
    std::fs::write(&app.display.layouts, "outputs_seen = \"0\"\n").unwrap();
    app.event(MAIN, Event::Heads(vec![displaypage::test_head("DP-1")]), &mut ctx);
    let forget = |app: &SettingsApp| {
        app.sheet.pages[Page::Display.index()].enabled(displaypage::FORGET).unwrap()
    };
    assert!(forget(&app), "lit while layouts are saved");
    app.forget_layouts();
    assert!(!app.display.layouts.exists());
    assert!(!forget(&app));
}

#[test]
fn the_clipboard_access_list_reads_the_installed_apps_and_ticks_into_trusted_apps() {
    let dir = scratch("clip-access");
    let install = dir.join("flatpak");
    let active = install.folder("app/org.example.Pass/current/active");
    active.file(
        "metadata",
        "[Application]\nname=org.example.Pass\n\n[Context]\nsockets=x11;wayland;\n",
    );
    let exports = install.folder("exports/share/applications");
    exports.file(
        "org.example.Pass.desktop",
        "[Desktop Entry]\nType=Application\nName=Pass\nExec=pass\n",
    );
    let config = dir.file("config.toml", "[clipboard]\ntrusted_apps = [\"org.example.Gone\"]\n");
    let mut app = SettingsApp::open(config, "us".into());
    app.flatpak_installs = vec![install];
    let list = |app: &SettingsApp| {
        let list = app.sheet.pages[Page::Privacy.index()].list(crate::clipaccess::LIST).unwrap();
        (list.items.clone(), list.checks.clone())
    };
    app.ensure_clip_apps();
    assert!(app.clip_reading.is_none(), "no read while another page shows");

    app.sheet.tabs.open = Page::Privacy.index();
    app.ensure_clip_apps();
    assert_eq!(list(&app).0, ["Loading..."]);
    let found = app.clip_reading.take().expect("a read under way").recv().unwrap();
    app.show_clip_apps(found);
    app.ensure_clip_apps();
    assert_eq!(
        list(&app),
        (vec!["Pass".to_string(), "org.example.Gone".to_string()], vec![false, true])
    );

    if let Some(list) = app.sheet.pages[Page::Privacy.index()].list_mut(crate::clipaccess::LIST) {
        list.toggle(0);
        list.toggle(1);
    }
    let changed = form::Event::Changed(crate::clipaccess::LIST);
    app.sheet_event(propsheet::Event::Page(Page::Privacy.index(), changed));
    assert_eq!(app.want.clipboard_trusted, ["org.example.Pass"]);
    assert!(app.dirty(), "Apply writes it");
    app.ensure_clip_apps();
    assert_eq!(
        list(&app),
        (vec!["Pass".to_string(), "org.example.Gone".to_string()], vec![true, false]),
        "an unticked id that isn't installed stays until Apply"
    );
}
