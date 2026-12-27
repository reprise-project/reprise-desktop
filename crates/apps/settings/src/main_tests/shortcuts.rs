use super::*;

fn row_of(a: &SettingsApp, keys: &str) -> usize {
    (a.want.shortcuts.iter())
        .position(|b| b.keys == keys)
        .unwrap_or_else(|| panic!("{keys} has a row"))
}

fn restore_lit(a: &SettingsApp) -> bool {
    a.sheet.pages[Page::Shortcuts.index()].enabled(propsheet::RESTORE).unwrap()
}

#[test]
fn a_default_given_new_keys_keeps_its_row_after_apply_and_delete_turns_it_off_then_back() {
    let path = tmp("shortcut-moved").join("config.toml");
    std::fs::write(&path, "").unwrap();
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let e = row_of(&a, "Super+e");
    let n = a.want.shortcuts.len();
    a.open_shortcut(Some(e));
    assert_eq!(a.accept_shortcut(model::Shortcut::new("Super+f", "explorer", "")), e);
    assert!(a.apply());
    let text = || std::fs::read_to_string(&path).unwrap();
    assert!(text().contains("keys = \"Super+e\"\naction = \"none\""), "{}", text());
    a.config_changed();
    assert_eq!(a.shortcuts.rows[e].cells, ["Super+F", "Explorer"]);
    assert_eq!(a.want.shortcuts.len(), n, "no Nothing row is left");
    assert_eq!(a.loaded, a.want);

    a.shortcuts.selection.set_only(Some(e));
    a.remove_shortcut();
    assert_eq!(a.shortcuts.rows[e].cells, ["Super+E", "Nothing"]);
    a.remove_shortcut();
    assert_eq!(a.shortcuts.rows[e].cells, ["Super+E", "Explorer"]);
    assert!(a.apply());
    assert_eq!(text(), "");
}

#[test]
fn delete_on_a_default_turned_to_nothing_or_another_action_brings_the_default_back() {
    let mut a = app("shortcut-nothing");
    let q = row_of(&a, "Super+q");
    a.shortcuts.selection.set_only(Some(q));
    a.remove_shortcut();
    assert_eq!(a.shortcuts.rows[q].cells, ["Super+Q", "Nothing"]);
    a.remove_shortcut();
    assert_eq!(a.shortcuts.rows[q].cells, ["Super+Q", "Close the window"]);

    a.open_shortcut(Some(q));
    a.accept_shortcut(model::Shortcut::new("Super+q", "lock", ""));
    a.shortcuts.selection.set_only(Some(q));
    a.remove_shortcut();
    assert_eq!(a.want.shortcuts[q], model::Shortcut::new("Super+q", "close", ""));
    assert_eq!(a.loaded, a.want);
}

#[test]
fn delete_on_an_added_shortcut_removes_it() {
    let mut a = app("shortcut-added");
    let n = a.want.shortcuts.len();
    a.open_shortcut(None);
    let row = a.accept_shortcut(model::Shortcut::new("Super+F9", "explorer", ""));
    assert_eq!(row, n);
    a.shortcuts.selection.set_only(Some(row));
    a.remove_shortcut();
    assert_eq!(a.want.shortcuts.len(), n);
    assert_eq!(a.loaded, a.want);
}

fn file_of(binds: &[&str], more: &str) -> String {
    let bind = |keys: &&str| format!("[[keybinds]]\nkeys = \"{keys}\"\naction = \"explorer\"\n\n");
    binds.iter().map(bind).collect::<String>() + more
}

#[test]
fn the_shortcut_box_writes_the_entry_it_opened_on_and_says_when_the_file_lost_it() {
    let program = |app: &str| {
        format!("[[global_shortcuts]]\napp = \"{app}\"\nid = \"talk\"\nkeys = \"Pause\"\n")
    };
    let path = tmp("shortcut-moved-under-box").join("config.toml");
    std::fs::write(&path, file_of(&["Super+F7", "Super+F8"], &program("b"))).unwrap();
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let ctx = test_ctx();
    a.open_page(Page::Shortcuts, None);
    let added = |a: &SettingsApp| -> Vec<String> {
        let own = a.want.shortcuts.iter().filter(|b| b.keys.starts_with("Super+F"));
        own.map(|b| b.keys.clone()).collect()
    };
    // Opens the box on `row`, enters `keys` and has the file changed to `file`. No `row` is Add.
    let change = |a: &mut SettingsApp, row: Option<usize>, file: String, keys: &str| {
        a.shortcuts.selection.set_only(row);
        match row {
            Some(_) => a.edit_shortcut(),
            None => a.sheet_event(propsheet::Event::Page(
                Page::Shortcuts.index(),
                form::Event::Pressed(pages::SC_ADD),
            )),
        };
        let form = &mut a.shortcut.as_mut().expect("the box is up").0.form;
        form.item_mut(shortcutdlg::KEYS).unwrap().control =
            form::Control::HotKey(reprisekit::controls::hotkey::HotKey::from_keys(keys));
        std::fs::write(&path, file).unwrap();
        a.config_touched.store(true, std::sync::atomic::Ordering::Release);
        assert!(a.wake().redraw_all, "the box too");
        a.shortcut_event(Event::Key(key_input(keysym::RETURN, Mods::default(), None)), &ctx);
        let said = a.error.shown().map(|b| b.fields.text.clone());
        a.error.close();
        said
    };

    let row = row_of(&a, "Super+F8");
    let said = change(&mut a, Some(row), file_of(&["Super+F8"], &program("b")), "Super+F9");
    assert_eq!((said, added(&a)), (None, vec!["Super+F9".to_string()]), "a row up now");
    assert!(a.apply());

    let row = row_of(&a, "Super+F9");
    let said = change(&mut a, Some(row), file_of(&["Super+F7"], &program("b")), "Super+F10");
    assert!(said.is_some_and(|s| s.contains("changed or removed")));
    assert_eq!(added(&a), ["Super+F7"], "another entry stands in its row");
    a.shortcut_event(Event::Key(key_input(keysym::RETURN, Mods::default(), None)), &ctx);
    assert_eq!(added(&a), ["Super+F7", "Super+F10"], "what was typed is added");
    assert!(a.apply());

    let row = a.want.shortcuts.len();
    let binds = ["Super+F7", "Super+F10"];
    let said = change(&mut a, Some(row), file_of(&binds, &program("c")), "Scroll_Lock");
    assert!(said.is_some_and(|s| s.contains("program no longer has")));
    assert_eq!(a.want.programs[0].keys, "Pause", "another program's");
    assert!(a.shortcut.is_some());

    a.shortcut = None;
    let binds = ["Super+F7", "Super+F10", "Super+F6"];
    let said = change(&mut a, None, file_of(&binds, &program("c")), "Super+F6");
    assert_eq!((said, added(&a)), (None, binds.map(String::from).to_vec()), "Add on taken keys");
    let form = &a.shortcut.as_ref().expect("Add stays up").0.form;
    assert_eq!(form.enabled(form::OK), Some(false));
    assert_eq!(form.lines("note").unwrap()[0], "Super+F6 is already used for");
}

#[test]
fn a_row_picked_in_a_list_stays_picked_where_the_file_moves_it() {
    let path = tmp("picks-moved").join("config.toml");
    let text = |binds: &[&str], layouts: &str, rules: &[&str]| {
        let rule = |app: &&str| format!("[[window_rules]]\napp_id = \"{app}\"\n\n");
        let rules: String = rules.iter().map(rule).collect();
        file_of(binds, &format!("{rules}[keyboard]\nlayout = \"{layouts}\"\n"))
    };
    std::fs::write(&path, text(&["Super+F7", "Super+F8"], "us,de,hu", &["foot", "calc", "vlc"]))
        .unwrap();
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let (kb, rules) = (Page::Keyboard.index(), Page::WindowRules.index());
    let row = row_of(&a, "Super+F8");
    a.shortcuts.selection.set_only(Some(row));
    pages::fill_layouts(&mut a.sheet, &a.want, &a.xkb, &a.system_layout, Some(1));
    rulespage::fill(&mut a.sheet.pages[rules], &a.want.window_rules, Some(1));

    std::fs::write(&path, text(&["Super+F8", "Super+F9"], "de,hu", &["calc", "vlc"])).unwrap();
    assert!(a.config_changed());
    a.remove_shortcut();
    a.sheet_event(propsheet::Event::Page(kb, form::Event::Pressed(pages::KB_REMOVE)));
    a.sheet_event(propsheet::Event::Page(rules, form::Event::Pressed(rulespage::REMOVE)));
    assert!(!a.want.shortcuts.iter().any(|b| b.keys == "Super+F8"));
    assert!(a.want.shortcuts.iter().any(|b| b.keys == "Super+F9"));
    assert_eq!(a.want.kb_layout, "hu");
    let left: Vec<_> = a.want.window_rules.iter().map(|r| r.app_id.as_str()).collect();
    assert_eq!(left, ["vlc"]);

    a.revert();
    let row = row_of(&a, "Super+F9");
    a.shortcuts.selection.set_only(Some(row));
    std::fs::write(&path, text(&["Super+F8", "Super+F7"], "de", &[])).unwrap();
    assert!(a.config_changed());
    assert_eq!(a.shortcuts.selection.picked(), None, "a row that went");
}

#[test]
fn restore_defaults_on_shortcuts_takes_every_bind_out_of_the_file() {
    let path = tmp("shortcut-restore").join("config.toml");
    std::fs::write(
        &path,
        "[[keybinds]]\nkeys = \"Super+e\"\naction = \"none\"\n\n\
         [[keybinds]]\nkeys = \"Super+f\"\naction = \"explorer\"\n\n\
         [[keybinds]]\nkeys = \"Super+F9\"\naction = \"lock\"\n",
    )
    .unwrap();
    let mut a = SettingsApp::open(path.clone(), "us".into());
    assert!(restore_lit(&a), "binds in the file count");
    assert_eq!(
        apply::restore_question(Page::Shortcuts, &a.restorable(Page::Shortcuts)),
        "Restore the defaults on the Shortcuts page?\n\
         These settings go back to their defaults:\n    Shortcuts"
    );
    a.restore_defaults(Page::Shortcuts);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
    assert_eq!(a.shortcuts.rows[row_of(&a, "Super+e")].cells[1], "Explorer");
    assert!(!a.want.shortcuts.iter().any(|b| b.keys == "Super+F9"));
    assert_eq!(a.loaded, a.want);
    assert!(!restore_lit(&a));

    let mut a = app("shortcut-restore-unapplied");
    assert!(!restore_lit(&a), "the defaults");
    let q = row_of(&a, "Super+q");
    a.shortcuts.selection.set_only(Some(q));
    a.remove_shortcut();
    assert!(restore_lit(&a), "an unapplied change counts");
}

#[test]
fn the_delete_key_on_the_shortcut_list_deletes_the_picked_row() {
    let mut a = app("shortcut-delete-key");
    let mut ctx = test_ctx();
    a.open_page(Page::Shortcuts, None);
    press_side_row(&mut a, &mut ctx, 1, 1000);
    plain_key(&mut a, &ctx, keysym::DELETE);
    assert_eq!(a.shortcuts.rows[1].cells, ["Super+Q", "Nothing"]);
    let mods = Mods::SHIFT;
    press_key(&mut a, &ctx, keysym::DELETE, mods);
    assert_eq!(a.shortcuts.rows[1].cells, ["Super+Q", "Close the window"]);
}

#[test]
fn super_shift_d_presses_no_access_key_on_the_shortcuts_page() {
    let mut a = app("shortcuts-super-access");
    let mut ctx = test_ctx();
    a.open_page(Page::Shortcuts, None);
    a.blur_side_lists();
    a.sheet.pages[Page::Shortcuts.index()].focus_id(pages::SC_EDIT);
    assert_eq!(holders(&a), PAGE);
    let shift = Mods::SHIFT;
    let d = key_input(0x44, shift, Some("D"));
    a.event(MAIN, Event::SuperKey(d.clone()), &mut ctx);
    assert!(a.shortcut.is_none(), "Super+Shift+D opens no Add Shortcut box");
    a.event(MAIN, Event::Key(d), &mut ctx);
    assert!(a.shortcut.is_some(), "Shift+D presses A&dd...");
}

#[test]
fn a_shortcut_on_a_french_number_key_says_which_one_the_key_loses() {
    let mut a = app("shortcuts-french-one");
    let mut ctx = test_ctx();
    ctx.logo_held = true;
    a.shortcut = Some((shortcutdlg::ShortcutDialog::new(None, a.taken_keys(None)), None));
    ctx.stands_for = Some(0x31);
    let one = key_input(0x26, Mods::default(), Some("&"));
    a.shortcut_event(Event::SuperKey(one), &ctx);
    let (d, _) = a.shortcut.as_ref().expect("the box");
    assert_eq!(d.value().keys, "Super+ampersand");
    let note = d.form.lines("note").expect("the note");
    assert_eq!(note[0], "On this key, Super+1 will no longer do");
}

#[test]
fn a_bind_on_the_high_contrast_chord_says_what_takes_it_while_that_shortcut_is_on() {
    let path = tmp("shortcut-high-contrast").join("config.toml");
    std::fs::write(
        &path,
        "[accessibility]\nhigh_contrast_shortcut = true\n\n\
         [[keybinds]]\nkeys = \"Super+Alt+h\"\naction = \"explorer\"\n",
    )
    .unwrap();
    let mut a = SettingsApp::open(path, "us".into());
    let what = |a: &SettingsApp| a.shortcuts.rows[row_of(a, "Super+Alt+h")].cells[1].clone();
    assert_eq!(what(&a), "Explorer (taken by High Contrast on and off, set on Text and Keys)");
    let p = Page::TextKeys.index();
    let id = "high_contrast_shortcut";
    a.sheet.pages[p].set_check(id, false);
    a.sheet_event(propsheet::Event::Page(p, form::Event::Changed(id)));
    assert_eq!(what(&a), "Explorer", "the shortcut is off");
    a.sheet.pages[p].set_check(id, true);
    a.sheet_event(propsheet::Event::Page(p, form::Event::Changed(id)));
    assert_eq!(
        what(&a),
        "Explorer (taken by High Contrast on and off, set on Text and Keys)",
        "turning it on marks the bind"
    );
}

#[test]
fn the_wheel_moves_the_shortcuts_and_draws_the_rest_as_a_whole_frame_does() {
    // At 200% the page scrolls too and its foot cuts the list.
    for (look, pct) in [
        (Interface::Classic, 100),
        (Interface::Blue, 100),
        (Interface::Glass, 100),
        (Interface::Classic, 200),
    ] {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(look).with_text_size(pct);
        ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
        ctx.text_size = pct;
        let mut a = app("wheel-rects");
        ctx.size = (760 * pct as i32 / 100, (680 * pct as i32 / 100).min(840));
        let _ = a.event(MAIN, Event::Resized, &mut ctx);
        a.open_page(Page::Shortcuts, None);
        let (_, r) = a.side_list_shown().expect("the page's list");
        let at = (r.x + 60, r.y + 100);
        let moved = repriseapp::check_wheel_for_tests(&mut a, MAIN, at, &mut ctx);
        assert_eq!(moved >= 12, pct == 100, "{look:?} at {pct}%: {moved} turns");
    }
}

#[test]
fn a_hover_over_the_shortcut_list_draws_its_rows_as_a_whole_frame_does() {
    use repriseapp::{Frame, FrameCheck};
    for (look, dark, pct) in [
        (Interface::Classic, false, 100),
        (Interface::Blue, true, 100),
        (Interface::Glass, false, 200),
        (Interface::Glass, true, 100),
    ] {
        let name = format!("{look:?}, dark {dark}, text {pct}%");
        let mut ctx = test_ctx();
        let glass = Default::default();
        ctx.theme = reprisekit::interfaces::theme_with(look, Default::default(), dark, &glass)
            .with_text_size(pct);
        ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
        let mut a = app("hover-rects");
        ctx.size = a.initial_size(&ctx);
        let _ = a.event(MAIN, Event::Resized, &mut ctx);
        a.open_page(Page::Shortcuts, None);
        let target = reprisekit::raster::Target::plain(1);
        let mut frames = FrameCheck::new(&mut a, MAIN, target, &mut ctx);
        let (_, list) = a.side_list_shown().expect("the page's list");
        let all = ctx.size.0 * ctx.size.1;
        let mut parts = 0;
        for x in [list.x + 40, list.right() - 60] {
            for y in (list.y - 12..list.bottom() + 12).step_by(5) {
                let at = Event::Pointer(PointerInput::Motion { x, y });
                if let Frame::Parts(areas, _) = frames.event(&mut a, at, &mut ctx) {
                    let px: i32 = areas.iter().map(|r| r.width * r.height).sum();
                    assert!(px * 2 < all, "{name}: {areas:?}");
                    parts += 1;
                }
            }
        }
        let rows_light = look == Interface::Glass;
        assert!(parts > 4 || !rows_light, "{name}: {parts} frames for a part of the window");
    }
}
