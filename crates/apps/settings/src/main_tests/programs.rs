use super::*;
use reprisebus::testsession::TestDir as _;
use reprisekit::controls::filedlg;

#[test]
fn a_double_click_on_a_file_type_opens_the_chooser_like_enter() {
    let mut a = app("types-double-click");
    let mut ctx = test_ctx();
    a.open_page(Page::DefaultPrograms, None);
    a.defaults = Some(defaultspage::tests::defaults());
    a.refill_defaults();
    let mime = |a: &SettingsApp| match a.chooser.as_ref().map(|c| &c.purpose) {
        Some(Choosing::Default(mime)) => Some(mime.clone()),
        _ => None,
    };

    press_side_row(&mut a, &mut ctx, 1, 1000);
    assert_eq!(mime(&a), None, "one click only picks the row");
    press_side_row(&mut a, &mut ctx, 1, 1000 + 1100);
    assert_eq!(mime(&a), None, "1100 ms apart is two clicks");
    press_side_row(&mut a, &mut ctx, 1, 1000 + 1400);
    let double = mime(&a).expect("the chooser opens on a double click");

    a.chooser = None;
    plain_key(&mut a, &ctx, keysym::RETURN);
    assert_eq!(mime(&a), Some(double));
}

#[test]
fn picking_a_terminal_keeps_its_arguments_and_typed_arguments_follow_the_program() {
    let mut a = app("terminal-args");
    a.open_page(Page::DefaultPrograms, None);
    a.defaults = Some(defaultspage::tests::defaults());
    a.want.terminal = "foot -e tmux".into();
    a.refill_defaults();
    let page = Page::DefaultPrograms.index();
    a.sheet.pages[page].set_combo(defaultspage::TERMINAL, 1);
    a.defaults_changed(defaultspage::TERMINAL);
    assert_eq!(a.want.terminal, "/usr/bin/kitty -e tmux");
    if let Some(edit) = a.sheet.pages[page].edit_mut(defaultspage::TERMINAL_ARGS) {
        *edit = reprisekit::textedit::TextEdit::new("--hold", false);
    }
    a.defaults_changed(defaultspage::TERMINAL_ARGS);
    assert_eq!(a.want.terminal, "/usr/bin/kitty --hold");
    assert_eq!(a.sheet.pages[page].combo_selected(defaultspage::TERMINAL), Some(1));
}

#[test]
fn ok_on_the_twin_of_a_hidden_default_keeps_or_restores_the_default() {
    use defaultspage::tests::app as entry;
    let mut a = app("types-stand-in");
    let mut ctx = test_ctx();
    a.open_page(Page::DefaultPrograms, None);
    let mut hidden = entry("notepad.desktop", "Notepad", "np %f", &["text/plain"], &[]);
    hidden.shown = false;
    let apps = vec![
        hidden,
        entry("notepad_notepad.desktop", "Notepad", "snap %f", &["text/plain"], &[]),
        entry("zed.desktop", "Zed", "zed %F", &["text/plain"], &[]),
    ];
    let desktop = "[Default Applications]\ntext/plain=notepad.desktop\n";
    a.defaults = Some(defaultspage::Defaults::new(
        apps,
        reprisefs::mimetree::MimeTree::default(),
        vec![String::new(), String::new(), desktop.into()],
        1,
        &reprisefs::apps::MimeDb::parse(["50:text/plain:*.txt\n"]),
        &|_| None,
    ));
    a.refill_defaults();
    let d = a.defaults.as_ref().expect("the defaults");
    let row =
        (d.shown.iter()).position(|&i| d.types[i].mime == "text/plain").expect("the text row");
    press_side_row(&mut a, &mut ctx, row, 1000);
    plain_key(&mut a, &ctx, keysym::RETURN);
    let chosen = (a.chooser.as_ref()).and_then(|c| c.ow.chosen().map(|p| p.id.clone()));
    assert_eq!(chosen.as_deref(), Some("notepad_notepad.desktop"));
    let enter = Event::Key(KeyInput::for_tests(keysym::RETURN, Mods::default()));
    a.event(CHOOSER_WIN, enter.clone(), &mut ctx);
    assert!(a.chooser.is_none());
    let d = a.defaults.as_mut().expect("the defaults");
    assert!(d.edits.is_empty() && !d.dirty(), "{:?}", d.edits);

    d.set_row("text/plain", Some("zed.desktop"));
    a.refill_defaults();
    plain_key(&mut a, &ctx, keysym::RETURN);
    let c = a.chooser.as_mut().expect("the chooser");
    assert!(c.ow.select_id("notepad_notepad.desktop"));
    a.event(CHOOSER_WIN, enter, &mut ctx);
    let d = a.defaults.as_ref().expect("the defaults");
    let now = d.current("text/plain").map(|i| d.apps[i].id.to_string());
    assert_eq!(
        now.as_deref(),
        Some("notepad.desktop"),
        "Zed then the twin stages the hidden default back"
    );
}

#[test]
fn the_add_dialog_opens_at_the_text_size() {
    let mut a = app("add-grown");
    let mut ctx = test_ctx();
    ctx.text_size = 200;
    a.follow_text(&ctx);
    a.open_add(Pick::Autostart);
    let client = a.add.as_ref().map(|d| d.client()).expect("the dialog is open");
    assert_ne!(client, filedlg::CLIENT, "the dialog grows at 200%");
    let kid = a.children(&ctx).into_iter().find(|k| k.id == ADD_WIN);
    assert_eq!(kid.map(|k| k.size), Some(client));
}

#[test]
fn browse_in_the_chooser_picks_a_program_file_into_its_list() {
    let mut a = app("types-browse");
    let mut ctx = test_ctx();
    a.open_page(Page::DefaultPrograms, None);
    a.defaults = Some(defaultspage::tests::defaults());
    a.refill_defaults();
    press_side_row(&mut a, &mut ctx, 1, 1000);
    plain_key(&mut a, &ctx, keysym::RETURN);
    assert!(a.chooser.is_some());
    let alt = Mods::ALT;
    let alt_b = Event::Key(KeyInput::for_tests('b' as u32, alt));
    a.event(CHOOSER_WIN, alt_b, &mut ctx);
    assert!(a.add.is_some() && a.add_for == Pick::Program, "Browse... opens the file dialog");
    let kids = a.children(&ctx);
    assert!(kids.iter().any(|k| k.id == ADD_WIN && k.modal));
    assert!(kids.iter().any(|k| k.id == CHOOSER_WIN));
    a.browsed_program(std::path::Path::new("/opt/view"));
    let picked = a.chooser.as_ref().and_then(|c| c.ow.chosen()).map(|p| p.id.clone());
    assert_eq!(picked.as_deref(), Some("/opt/view"));
}

#[test]
fn a_chooser_held_short_by_the_work_area_keeps_ok_and_cancel_inside() {
    let mut a = app("types-short");
    let mut ctx = test_ctx();
    a.open_page(Page::DefaultPrograms, None);
    a.defaults = Some(defaultspage::tests::defaults());
    a.refill_defaults();
    press_side_row(&mut a, &mut ctx, 1, 1000);
    plain_key(&mut a, &ctx, keysym::RETURN);
    let dt = ctx.forms();
    let (_, h) = reprisekit::controls::openwith::client(&dt.controls());
    ctx.size.1 = h - 41;
    a.event(CHOOSER_WIN, Event::Resized, &mut ctx);
    let ow = &a.chooser.as_ref().expect("the chooser is up").ow;
    let lay = ow.layout(&ctx.text, dt.fonts.size_px, (0, 0), &dt.controls());
    for (r, what) in [(lay.ok, "OK"), (lay.cancel, "Cancel"), (lay.check, "the box")] {
        assert!(r.bottom() <= h - 41, "{what} ends inside the client: {r:?}");
    }
}

fn browsing_from_the_chooser(tag: &str, ctx: &mut Ctx) -> SettingsApp {
    let mut a = app(tag);
    a.open_page(Page::DefaultPrograms, None);
    a.defaults = Some(defaultspage::tests::defaults());
    a.refill_defaults();
    press_side_row(&mut a, ctx, 1, 1000);
    plain_key(&mut a, ctx, keysym::RETURN);
    let alt = Mods::ALT;
    a.event(CHOOSER_WIN, Event::Key(KeyInput::for_tests('b' as u32, alt)), ctx);
    assert!(a.chooser.is_some() && a.add.is_some());
    a
}

#[test]
fn a_box_raised_from_the_chooser_names_the_chooser_as_its_parent() {
    let mut ctx = test_ctx();
    let mut a = browsing_from_the_chooser("browse-parent", &mut ctx);
    assert_eq!(a.parent(ADD_WIN), Some(CHOOSER_WIN));
    a.fail("The folder cannot be read.");
    let error = a.error.win().expect("the error is up");
    assert_eq!(a.parent(error), Some(ADD_WIN), "an error covers the file dialog that was up");
    a.add = None;
    assert_eq!(a.parent(error), Some(CHOOSER_WIN));
    a.chooser = None;
    assert_eq!(a.parent(error), Some(MAIN));
}

#[test]
fn a_refused_export_says_why_over_its_dialog_and_keeps_the_name() {
    use std::os::unix::fs::PermissionsExt;
    let mut ctx = test_ctx();
    let (dir, mut a) = (scratch("export-refused-files"), app("export-refused"));
    let old = dir.file("old.toml", "old");
    std::fs::set_permissions(&old, PermissionsExt::from_mode(0o444)).unwrap();
    std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o555)).unwrap();
    let enter = || Event::Key(KeyInput::for_tests(keysym::RETURN, Mods::default()));
    a.open_add(Pick::Export);
    let fields = filedlg::Fields {
        title: "Export".into(),
        accept_label: "Save".into(),
        filters: vec!["All Files".into()],
        mode: filedlg::DlgMode::Save,
    };
    a.add = Some(a.add_host.open(&dir, fields, reprisekit::theme::TextUnits::ONE));
    a.add.as_mut().unwrap().set_file_name("old.toml");
    for replaces in [false, true] {
        a.event(ADD_WIN, enter(), &mut ctx);
        wake_until(&mut a, "no question before it replaces the file", |a| a.asking.win().is_some());
        let question = a.asking.win().unwrap();
        assert_eq!(a.parent(question), Some(ADD_WIN));
        if replaces {
            a.event(
                question,
                Event::Key(KeyInput::for_tests(keysym::TAB, Mods::default())),
                &mut ctx,
            );
        }
        a.event(question, enter(), &mut ctx);
        assert!(a.asking.win().is_none());
        let wrote = a.backup_job.is_some() || a.error.is_shown();
        assert_eq!(wrote, replaces, "Enter on the open box is No");
    }
    wake_until(&mut a, "it never said why", |a| a.error.win().is_some());
    let error = a.error.win().unwrap();
    assert_eq!(a.parent(error), Some(ADD_WIN));
    a.event(error, enter(), &mut ctx);
    assert_eq!(a.add.as_ref().map(|d| d.file_name()), Some("old.toml"));
    std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o755)).unwrap();
    a.add.as_mut().unwrap().set_file_name("new.toml");
    a.event(ADD_WIN, enter(), &mut ctx);
    wake_until(&mut a, "a written file never closed it", |a| a.add.is_none());
    assert!(dir.join("new.toml").is_file());
}

#[test]
fn the_chooser_wears_the_help_caption_and_its_browse_dialog_the_plain_one() {
    let mut ctx = test_ctx();
    let a = browsing_from_the_chooser("chooser-caption", &mut ctx);
    assert_eq!(a.caption(CHOOSER_WIN), repriseapp::Caption::Help);
    assert_eq!(a.caption(ADD_WIN), repriseapp::Caption::Window);
    assert_eq!(a.caption(MAIN), repriseapp::Caption::Window);
}

#[test]
fn the_chooser_closing_takes_its_browse_dialog_with_it() {
    let mut ctx = test_ctx();
    let mut a = browsing_from_the_chooser("browse-chooser-closes", &mut ctx);
    a.event(CHOOSER_WIN, Event::CloseRequest, &mut ctx);
    assert!(a.chooser.is_none());
    assert!(a.add.is_none(), "no file dialog is left to pick a program for a chooser that is gone");
}

#[test]
fn a_bind_on_a_none_rows_keys_takes_that_row() {
    let mut a = app("shortcut-none-row");
    let q = (a.want.shortcuts.iter()).position(|b| b.keys == "Super+q").unwrap();
    model::forget(&mut a.want, q);
    let n = a.want.shortcuts.len();
    a.open_shortcut(None);
    assert_eq!(a.accept_shortcut(model::Shortcut::new("Super+q", "lock", "")), q);
    assert_eq!(a.want.shortcuts.len(), n);
    assert_eq!(a.want.shortcuts[q], model::Shortcut::new("Super+q", "lock", ""));

    model::forget(&mut a.want, q);
    model::forget(&mut a.want, q);
    a.want.shortcuts.push(model::Shortcut::new("Super+F9", "close", ""));
    a.open_shortcut(Some(n));
    assert_eq!(a.accept_shortcut(model::Shortcut::new("Super+q", "close", "")), n - 1);
    assert_eq!(a.want.shortcuts.len(), n);
    assert!(!a.want.shortcuts.iter().any(|b| b.action == "none"));
}

#[test]
fn a_double_click_on_a_shortcut_edits_it_like_enter() {
    let mut a = app("shortcuts-double-click");
    let mut ctx = test_ctx();
    a.open_page(Page::Shortcuts, None);
    press_side_row(&mut a, &mut ctx, 0, 1000);
    assert!(a.shortcut.is_none(), "one click only picks the row");
    press_side_row(&mut a, &mut ctx, 0, 1300);
    let (_, target) = a.shortcut.take().expect("a double click opens the editor");
    plain_key(&mut a, &ctx, keysym::RETURN);
    assert_eq!(a.shortcut.as_ref().unwrap().1, target, "Enter edits the same row");
}

#[test]
fn a_program_row_edits_its_keys_and_delete_forgets_it() {
    let dir = scratch("programs");
    dir.file(
        "config.toml",
        "[[global_shortcuts]]\napp = \"org.example.NoSuchApp\"\nid = \"talk\"\n\
         description = \"Hold to talk\"\nkeys = \"Pause\"\n\
         [portal]\nshortcuts_denied = [\"org.example.NoSuchNotes\"]\n",
    );
    let mut app = SettingsApp::open(dir.join("config.toml"), "us".into());
    let n = app.want.shortcuts.len();
    assert_eq!(app.shortcuts.rows[n].cells, ["Pause", "org.example.NoSuchApp: Hold to talk"]);
    app.shortcuts.selection.set_only(Some(n + 1));
    app.edit_shortcut();
    assert!(app.shortcut.is_none(), "a refusal has nothing to edit");

    app.shortcuts.selection.set_only(Some(n));
    app.edit_shortcut();
    let (d, _) = app.shortcut.as_mut().expect("the dialog is up");
    assert_eq!(d.title, "Change Shortcut");
    d.event(form::Event::Pressed(shortcutdlg::CLEAR));
    let shortcutdlg::Outcome::Accept(sc) = d.event(form::Event::Pressed(form::OK)) else {
        panic!("no keys is a valid answer");
    };
    assert_eq!(app.accept_shortcut(sc), n);
    assert_eq!(app.want.programs[0].keys, "");
    assert_eq!(app.want.shortcuts.len(), n);
    assert_eq!(app.shortcuts.rows[n].cells[0], "None");

    app.shortcuts.selection.set_only(Some(n + 1));
    app.remove_shortcut();
    assert!(app.want.denied.is_empty());
    app.shortcuts.selection.set_only(Some(n));
    app.remove_shortcut();
    assert!(app.want.programs.is_empty());
    assert_eq!(app.shortcuts.rows.len(), n);
}

#[test]
fn a_rebound_zoom_key_rewrites_the_magnifier_note() {
    let dir = scratch("zoom-note");
    dir.file("config.toml", "");
    let mut app = SettingsApp::open(dir.join("config.toml"), "us".into());
    let note = |app: &SettingsApp| {
        app.sheet.pages[Page::MagnifierFilters.index()].lines("mag_note").unwrap().join(" ")
    };
    assert!(note(&app).starts_with("Super+= zooms in"), "{}", note(&app));
    let i = (app.want.shortcuts.iter())
        .position(|sc| sc.action == "zoom-in")
        .expect("zoom-in is bound by default");
    app.open_shortcut(Some(i));
    app.accept_shortcut(model::Shortcut::new("Ctrl+Alt+plus", "zoom-in", ""));
    assert!(note(&app).starts_with("Ctrl+Alt++ zooms in"), "{}", note(&app));
}

#[test]
fn a_programs_taken_keys_name_the_program() {
    let dir = scratch("program-taken");
    dir.file(
        "config.toml",
        "[[global_shortcuts]]\napp = \"org.example.NoSuchApp\"\nid = \"talk\"\n\
         description = \"Hold to talk\"\nkeys = \"Pause\"\n\
         [[global_shortcuts]]\napp = \"org.example.NoSuchApp\"\nid = \"mute\"\nkeys = \"F9\"\n",
    );
    let app = SettingsApp::open(dir.join("config.toml"), "us".into());
    let taken = app.taken_keys(None);
    let n = app.want.shortcuts.len();
    assert_eq!(taken[n].action, "org.example.NoSuchApp: Hold to talk");
    assert_eq!(taken[n + 1].action, "org.example.NoSuchApp: mute", "no description: the id");
}

#[test]
fn the_high_contrast_shortcut_is_taken_while_it_is_on() {
    let dir = scratch("high-contrast-taken");
    let open = |on: bool| {
        let text = format!("[accessibility]\nhigh_contrast_shortcut = {on}\n");
        dir.file("config.toml", text);
        SettingsApp::open(dir.join("config.toml"), "us".into())
    };
    let app = open(true);
    let typed = model::Shortcut::new("Super+Alt+h", "run", "");
    let d = crate::shortcutdlg::ShortcutDialog::new(Some(&typed), app.taken_keys(None));
    assert_eq!(
        d.conflict().map(|o| o.action.as_str()),
        Some("High Contrast on and off, set on Text and Keys")
    );
    assert!(!d.valid());
    let app = open(false);
    let taken = app.taken_keys(None);
    assert!(!taken.iter().any(|o| o.keys == "Super+Alt+h"), "{taken:?}");
}

#[test]
fn the_mouse_keys_chord_is_taken_while_the_keyboard_shortcuts_are_on() {
    let dir = scratch("mouse-keys-taken");
    let open = |on: bool| {
        let text = format!("[accessibility]\nshortcuts = {on}\n");
        dir.file("config.toml", text);
        SettingsApp::open(dir.join("config.toml"), "us".into())
    };
    let app = open(true);
    for keys in ["Alt+Shift+Num_Lock", "Shift+Alt+pointer_enablekeys"] {
        let typed = model::Shortcut::new(keys, "run", "");
        let d = crate::shortcutdlg::ShortcutDialog::new(Some(&typed), app.taken_keys(None));
        assert_eq!(
            d.conflict().map(|o| o.action.as_str()),
            Some("MouseKeys on and off, set on Text and Keys"),
            "{keys}"
        );
        assert!(!d.valid(), "{keys}");
    }
    let app = open(false);
    let typed = model::Shortcut::new("Alt+Shift+Num_Lock", "run", "");
    let d = crate::shortcutdlg::ShortcutDialog::new(Some(&typed), app.taken_keys(None));
    assert!(d.conflict().is_none(), "{:?}", d.conflict());
}

#[test]
fn a_link_row_starts_its_program_in_its_app_scope_and_settings_stays() {
    use repriseconf::pages::links;
    let mut a = app("links");
    let net = links().position(|p| p.id == "reprise-network.desktop").unwrap();
    let bt = links().position(|p| p.id == "reprise-bluetooth.desktop").unwrap();
    a.links.rows = links()
        .map(|p| {
            (p.id == "reprise-network.desktop").then(|| {
                reprisefs::apps::parse_desktop(
                    "[Desktop Entry]\nType=Application\nName=Network Connections\nExec=reprise-network\n",
                    &p.id.parse().unwrap(),
                )
                .unwrap()
            })
        })
        .collect();
    a.show_links();
    let r = a.sheet_event(propsheet::Event::Link(net));
    assert_eq!(r.spawn, [vec![OsString::from("reprise-network")]]);
    assert_eq!(r.spawn_app.as_ref().map(|a| a.as_str()), Some("reprise-network"));
    assert_eq!(registry::open(&a.sheet), Page::Appearance);
    let list = a.sheet.list_mut().unwrap();
    assert!(list.links[net].enabled);
    assert_eq!(
        (list.links[net].label.as_str(), list.links[net].name.as_str()),
        ("Connections", "Network Connections"),
        "a screen reader hears the program's whole name"
    );
    assert!(!list.links[bt].enabled, "not installed: greyed");
    assert!(a.sheet_event(propsheet::Event::Link(bt)).spawn.is_empty());
}

#[test]
fn audio_devices_greys_without_a_shown_sounds_entry() {
    let enabled =
        |a: &SettingsApp| a.sheet.pages[Page::Sound.index()].enabled(pages::AUDIO_DEVICES).unwrap();
    let mut a = app("audio-devices");
    assert!(!enabled(&a), "greyed with no entry");
    let dir = scratch("audio-devices-apps");
    dir.file(
        "reprise-sound.desktop",
        "[Desktop Entry]\nType=Application\nName=Sounds\nExec=reprise-sound\n",
    );
    a.app_dirs = vec![dir];
    a.find_links();
    assert!(enabled(&a), "lit once the entry is shown");
}

#[test]
fn open_program_starts_a_shown_entry_and_nothing_for_a_missing_one() {
    let mut a = app("open-program");
    let dir = scratch("open-program-apps");
    dir.file(
        "reprise-sound.desktop",
        "[Desktop Entry]\nType=Application\nName=Sounds\nExec=reprise-sound\n",
    );
    dir.file(
        "reprise-accounts.desktop",
        "[Desktop Entry]\nType=Application\nName=User Accounts\nExec=reprise-accounts\n",
    );
    a.app_dirs = vec![dir];
    a.find_links();
    let r = a.open_program("reprise-sound.desktop", &[]);
    assert_eq!(r.spawn, [vec![OsString::from("reprise-sound")]]);
    assert_eq!(r.spawn_app.as_ref().map(|a| a.as_str()), Some("reprise-sound"));
    let r = a.open_program("reprise-accounts.desktop", &["--remote-password"]);
    assert_eq!(
        r.spawn,
        [vec![OsString::from("reprise-accounts"), OsString::from("--remote-password")]]
    );
    assert!(a.open_program("reprise-updates.desktop", &[]).spawn.is_empty());
}

#[test]
fn list_of_options_opens_the_installed_list_and_is_greyed_without_it() {
    let mut a = app("option-list");
    let list = scratch("option-list-doc").file("config.example.toml", "");
    let page = Page::Advanced.index();
    for (file, on) in [(list.with_file_name("gone"), false), (list.clone(), true)] {
        a.option_list = file;
        a.show_links();
        assert_eq!(a.sheet.pages[page].enabled(pages::OPTION_LIST), Some(on));
    }
    let r = a.sheet_event(propsheet::Event::Page(page, form::Event::Pressed(pages::OPTION_LIST)));
    assert_eq!(r.spawn[0].last(), Some(&list.into_os_string()));
}

#[test]
fn restore_defaults_names_every_role_combo_by_its_label() {
    for k in &defaultspage::KINDS {
        let shown = reprisekit::text::split_mnemonic(&(k.label)()).0;
        assert_eq!(
            Page::DefaultPrograms.control_label(k.id),
            Some(shown.trim_end_matches(':')),
            "{}",
            k.id
        );
    }
}

#[test]
fn restore_defaults_lights_for_a_role_combo_set_apart_and_names_it() {
    let mut a = app("restore-kinds");
    a.open_page(Page::DefaultPrograms, None);
    a.defaults = Some(defaultspage::tests::defaults());
    a.refill_defaults();
    let lit = |a: &SettingsApp| {
        let page = &a.sheet.pages[Page::DefaultPrograms.index()];
        page.enabled(propsheet::RESTORE) == Some(true)
    };
    a.sync_apply();
    assert!(!lit(&a), "nothing is off its default");
    if let Some(d) = a.defaults.as_mut() {
        d.set("text/plain", Some("zed.desktop"));
    }
    a.sync_apply();
    assert!(lit(&a), "the text editor is set apart");
    let r = a.restorable(Page::DefaultPrograms);
    assert_eq!(r.kinds, ["dp_editor"]);
    assert_eq!(
        apply::restore_question(Page::DefaultPrograms, &r),
        "Restore the defaults on the Default Programs page?\n\
         These settings go back to their defaults:\n    Text editor"
    );
}
