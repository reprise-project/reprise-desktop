use super::*;

fn row_of(a: &SettingsApp, keys: &str) -> usize {
    (a.want.shortcuts.iter())
        .position(|b| b.keys == keys)
        .unwrap_or_else(|| panic!("{keys} has a row"))
}

fn restore_lit(a: &SettingsApp) -> bool {
    match a.sheet.pages[Page::Shortcuts.index()].item(propsheet::RESTORE) {
        Some(it) => matches!(it.control, form::Control::Button { enabled: true, .. }),
        None => panic!("Shortcuts has Restore Defaults"),
    }
}

#[test]
fn a_default_given_new_keys_keeps_its_row_after_apply_and_delete_turns_it_off_then_back() {
    let path = tmp("shortcut-moved").join("config.toml");
    std::fs::write(&path, "").unwrap();
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let e = row_of(&a, "Super+e");
    let n = a.want.shortcuts.len();
    a.open_shortcut(Some(e));
    assert_eq!(
        a.accept_shortcut(model::Shortcut::new("Super+f", "explorer", "")),
        e
    );
    assert!(a.apply());
    let text = || std::fs::read_to_string(&path).unwrap();
    assert!(
        text().contains("keys = \"Super+e\"\naction = \"none\""),
        "{}",
        text()
    );
    a.config_changed();
    assert_eq!(a.shortcuts.rows[e].cells, ["Super+F", "Explorer"]);
    assert_eq!(a.want.shortcuts.len(), n, "no Nothing row is left");
    assert_eq!(a.loaded, a.want, "nothing is left pending");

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
    assert_eq!(
        a.want.shortcuts[q],
        model::Shortcut::new("Super+q", "close", "")
    );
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
    assert_eq!(a.loaded, a.want, "nothing is left pending");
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
    let mods = Mods {
        shift: true,
        ..Mods::default()
    };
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
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let d = key_input(0x44, shift, Some("D"));
    a.event(MAIN, Event::SuperKey(d.clone()), &mut ctx);
    assert!(
        a.shortcut.is_none(),
        "Super+Shift+D opens no Add Shortcut box"
    );
    a.event(MAIN, Event::Key(d), &mut ctx);
    assert!(a.shortcut.is_some(), "Shift+D presses A&dd...");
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
    assert_eq!(
        what(&a),
        "Explorer (taken by High Contrast on and off, set on Text and Keys)"
    );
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
fn a_hover_over_the_shortcut_list_draws_its_rows_as_a_whole_frame_does() {
    use repriseapp::{App, Event, Frame, FrameCheck, PointerInput};
    use reprisekit::interface::Interface;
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
        ctx.size = a.initial_size();
        let _ = a.event(MAIN, Event::Resized, &mut ctx);
        a.open_page(Page::Shortcuts, None);
        let target = reprisekit::raster::Target::plain(1);
        let mut frames = FrameCheck::new(&mut a, MAIN, target, &mut ctx);
        let (_, list, _) = a.side_list_shown().expect("the page's list");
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
        assert!(
            parts > 4 || !rows_light,
            "{name}: {parts} frames for a part of the window"
        );
    }
}
