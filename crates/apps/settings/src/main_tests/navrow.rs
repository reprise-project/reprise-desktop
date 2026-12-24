use super::*;
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::propsheet::RowMenu;

fn under(i: Interface) -> Ctx {
    let mut ctx = test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(i);
    ctx.size = (1920, 1080);
    ctx
}

fn crumbs(a: &SettingsApp) -> Vec<&str> {
    (a.sheet.row.crumbs.crumbs.iter())
        .map(|c| c.label.as_str())
        .collect()
}

fn alt(sym: u32) -> KeyInput {
    let mods = Mods {
        alt: true,
        ..Mods::default()
    };
    key_input(sym, mods, None)
}

fn labels(rows: Vec<(MenuItem, Option<navhost::Pick>)>) -> Vec<String> {
    (rows.into_iter())
        .filter_map(|(m, _)| match m {
            MenuItem::Entry { label, .. } => Some(label),
            _ => None,
        })
        .collect()
}

#[test]
fn under_glass_the_row_tops_the_window_and_names_the_open_page() {
    let mut a = app("nav-row");
    let mut ctx = under(Interface::Glass);
    a.event(MAIN, Event::Resized, &mut ctx);
    let h = a.sheet.row_height();
    assert!(h > 0, "the row is on");
    assert!(a.bare_caption(MAIN, &ctx.theme));
    assert_eq!(crumbs(&a), ["Control Panel", "Personalize", "Appearance"]);
    let row = a.sheet.layout(&ctx.text, ctx.forms().fonts.size_px).row;
    assert_eq!(row.map(|r| r.row.y), Some(0));
    assert_eq!(
        a.sheet.row.search.cue_label(),
        "Search Control Panel",
        "the field names its scope"
    );
    a.open_page(Page::Mouse, None);
    a.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(crumbs(&a), ["Control Panel", "Devices", "Mouse"]);
    let mut ctx = under(Interface::Blue);
    a.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(a.sheet.row_height(), 0, "Blue keeps its sheet");
    assert!(!a.bare_caption(MAIN, &ctx.theme));
}

#[test]
fn back_forward_and_the_side_buttons_walk_the_pages_and_survive_a_look_switch() {
    let mut a = app("nav-history");
    let mut ctx = under(Interface::Glass);
    a.event(MAIN, Event::Resized, &mut ctx);
    for p in [Page::Mouse, Page::Sound, Page::NightLight] {
        a.open_page(p, None);
    }
    a.event(MAIN, Event::Key(alt(keysym::LEFT)), &mut ctx);
    assert_eq!(registry::open(&a.sheet), Page::Sound);
    let side = |button| PointerInput::Press {
        x: 400,
        y: 300,
        button,
        time: 0,
        mods: Mods::default(),
    };
    a.event(MAIN, Event::Pointer(side(0x113)), &mut ctx);
    assert_eq!(
        registry::open(&a.sheet),
        Page::Mouse,
        "the side button goes back"
    );
    a.sheet.set_search("wall");
    let mut blue = under(Interface::Blue);
    a.event(MAIN, Event::Resized, &mut blue);
    a.event(MAIN, Event::Pointer(side(0x113)), &mut blue);
    a.event(MAIN, Event::Key(alt(keysym::LEFT)), &mut blue);
    assert_eq!(
        registry::open(&a.sheet),
        Page::Mouse,
        "Blue has no history to walk"
    );
    a.event(MAIN, Event::Resized, &mut ctx);
    assert!(a.sheet.row_height() > 0, "the row comes back");
    assert_eq!(a.sheet.row.search.text(), "wall", "the search survives");
    a.event(MAIN, Event::Key(alt(keysym::RIGHT)), &mut ctx);
    assert_eq!(registry::open(&a.sheet), Page::Sound);
    let recent = labels(a.nav_rows(RowMenu::Recent, &ctx));
    assert_eq!(recent, ["Night Light", "Sound", "Mouse", "Appearance"]);
}

#[test]
fn a_crumb_or_a_typed_name_opens_a_page_and_other_text_is_searched_for() {
    let mut a = app("nav-go");
    let mut ctx = under(Interface::Glass);
    a.event(MAIN, Event::Resized, &mut ctx);
    a.nav_go("heading:devices");
    assert_eq!(
        registry::open(&a.sheet),
        Page::Keyboard,
        "a heading opens its first page"
    );
    a.nav_go("settings");
    assert_eq!(
        registry::open(&a.sheet),
        Page::Appearance,
        "Control Panel the first"
    );
    a.nav_go("mouse");
    assert_eq!(registry::open(&a.sheet), Page::Mouse);
    a.nav_go("Control Panel\\Display and Sound\\Night Light");
    assert_eq!(registry::open(&a.sheet), Page::NightLight);
    let bluetooth = a.nav_go("Bluetooth");
    assert!(bluetooth.spawn.is_empty(), "typed text starts no program");
    let program = a.nav_go("program:reprise-network.desktop");
    assert!(program.spawn.is_empty(), "a typed target starts no program");
    assert_eq!(registry::open(&a.sheet), Page::NightLight);
    a.nav_go("zzz");
    assert_eq!(a.sheet.row.search.text(), "zzz");
    assert!(a.sheet.search_focused);
    assert_eq!(
        registry::open(&a.sheet),
        Page::NightLight,
        "nothing found, nothing opened"
    );
}

#[test]
fn the_chevrons_list_the_headings_and_the_open_pages_heading_and_the_page_has_none() {
    let mut a = app("nav-chevron");
    let ctx = under(Interface::Glass);
    a.open_page(Page::Mouse, None);
    let heads = labels(a.nav_rows(RowMenu::Chevron(0), &ctx));
    assert_eq!(heads.len(), registry::GROUPS.len());
    assert_eq!(heads[3], "Devices");
    let rows = labels(a.nav_rows(RowMenu::Chevron(1), &ctx));
    assert!(rows.contains(&"Mouse".to_string()) && rows.contains(&"Printers".to_string()));
    a.sync_trail();
    assert!(a.sheet.row.crumbs.leaf, "no chevron follows Mouse");
}

#[test]
fn the_control_panel_crumb_opens_nothing_on_a_page_or_a_program_link() {
    let mut a = app("nav-root-inert");
    a.open_page(Page::Mouse, None);
    a.sync_trail();
    let root = |a: &SettingsApp| a.sheet.row.crumbs.crumbs[0].clone();
    assert_eq!(root(&a).label, "Control Panel");
    assert_eq!(root(&a).target, "");
    let printers = (repriseconf::pages::links())
        .position(|p| p.id == "reprise-printers.desktop")
        .expect("a Printers link");
    a.sheet.list_mut().expect("the page list").cursor = Some(printers);
    a.sync_trail();
    assert_eq!(crumbs(&a).last(), Some(&"Printers"));
    assert_eq!(root(&a).target, "");
}

#[test]
fn the_crumbs_name_the_program_whose_link_the_list_rests_on() {
    let mut a = app("nav-link");
    a.open_page(Page::Mouse, None);
    a.sync_trail();
    assert_eq!(crumbs(&a).last(), Some(&"Mouse"));
    let printers = (repriseconf::pages::links())
        .position(|p| p.id == "reprise-printers.desktop")
        .expect("a Printers link");
    a.sheet.list_mut().expect("the page list").cursor = Some(printers);
    a.sync_trail();
    assert_eq!(crumbs(&a).last(), Some(&"Printers"));
    a.sheet.list_mut().expect("the page list").cursor = None;
    a.sync_trail();
    assert_eq!(crumbs(&a).last(), Some(&"Mouse"));
}

#[test]
fn the_permission_list_neither_draws_nor_takes_a_press_while_the_page_list_rests_on_a_link() {
    let mut a = app("nav-link-side-list");
    let mut ctx = test_ctx();
    ctx.size = (1920, 1080);
    a.open_page(Page::Privacy, None);
    a.permissions_due = false;
    pages::fill_permissions(
        &mut a.permissions,
        &[("Maps".into(), "Location".into(), true)],
    );
    a.event(MAIN, Event::Resized, &mut ctx);
    let (list, rect, _) = a.side_list().expect("Privacy's permission list");
    let lay = listview::layout(list, rect, &ctx.forms().controls());
    let x = lay.body.x + 8;
    let y = (lay.body.y..lay.body.bottom())
        .find(|&y| list.hit(&lay, x, y) == listview::Hit::Row(0))
        .expect("the row is on screen");
    let datetime = (repriseconf::pages::links())
        .position(|p| p.id == "reprise-datetime.desktop")
        .expect("a Date and Time link");
    a.sheet.list_mut().expect("the page list").cursor = Some(datetime);

    let (w, h) = ctx.size;
    let mut c = Canvas::new(w as u32, h as u32);
    a.paint(MAIN, &mut c, &ctx);
    let blank = c.get(rect.x, rect.y);
    for py in rect.y..rect.bottom() {
        for px in rect.x..rect.right() {
            assert_eq!(c.get(px, py), blank, "the list is gone at {px},{py}");
        }
    }

    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 1000,
        mods: Mods::default(),
    };
    a.event(MAIN, Event::Pointer(press), &mut ctx);
    assert!(!a.permissions_focus, "the hidden list takes no keyboard");
    assert_eq!(a.permissions.selection.picked(), None, "and picks no row");
}

#[test]
fn tab_from_a_link_the_list_rests_on_reaches_the_startup_list() {
    let (mut a, ctx) = (app("nav-link-tab"), test_ctx());
    a.open_page(Page::Startup, None);
    a.sheet.focus_list();
    a.blur_side_lists();
    let printers = (repriseconf::pages::links())
        .position(|p| p.id == "reprise-printers.desktop")
        .expect("a Printers link");
    a.sheet.list_mut().expect("the page list").cursor = Some(printers);
    tab(&mut a, &ctx, false);
    assert!(a.list_focus, "the Startup list holds the keyboard");
    assert_eq!(a.sheet.resting_link(), None, "the page shows again");
}

/// Under the row a query opens the first page it finds; Back from there returns to the page
/// before it, however many pages the typing went through. A match on the open page pushes
/// nothing, and an emptied query starts the next search afresh.
#[test]
fn a_query_opens_the_best_page_it_finds() {
    let mut a = app("nav-found");
    let mut ctx = under(Interface::Glass);
    a.event(MAIN, Event::Resized, &mut ctx);
    let first = |q: &str| {
        let ranked = Page::all().filter_map(|p| Some((p.find(q)?.rank(), p)));
        ranked.min_by_key(|&(rank, _)| rank).unwrap().1
    };
    let search = |a: &mut SettingsApp, q: &str| {
        a.sheet.set_search(q);
        a.sheet_event(propsheet::Event::Search);
    };
    a.open_page(Page::Sound, None);
    a.sheet.forget_history();
    a.sheet.focus_search();
    for q in ["n", "ni", "night"] {
        a.sheet.set_search(q);
        a.sheet_event(propsheet::Event::Search);
    }
    assert_eq!(registry::open(&a.sheet), first("night"));
    assert!(a.sheet.search_focused, "the keyboard stays in the field");
    let ev = a.sheet.history_step(-1);
    a.sheet_event(ev);
    assert_eq!(registry::open(&a.sheet), Page::Sound);
    assert!(!a.sheet.row.buttons.can_back);

    search(&mut a, "");
    a.open_page(first("mouse"), None);
    search(&mut a, "mouse");
    assert_eq!(registry::open(&a.sheet), first("mouse"), "already open");
    search(&mut a, "night");
    assert_eq!(registry::open(&a.sheet), first("night"));
    search(&mut a, "");
    search(&mut a, "sound");
    assert_eq!(registry::open(&a.sheet), first("sound"));
    for back in [first("night"), first("mouse")] {
        let ev = a.sheet.history_step(-1);
        a.sheet_event(ev);
        assert_eq!(registry::open(&a.sheet), back);
    }
}

/// A page the query names, or one holding the control a keyword names, opens before an earlier
/// page that only lists the word as a keyword.
#[test]
fn a_query_opens_the_page_it_names_before_an_earlier_keyword_match() {
    let mut a = app("nav-found-best");
    let mut ctx = under(Interface::Glass);
    a.event(MAIN, Event::Resized, &mut ctx);
    for (q, earlier, best) in [
        ("mouse", Page::Shortcuts, Page::Mouse),
        ("text size", Page::FontsAndIcons, Page::TextKeys),
    ] {
        a.open_page(Page::Sound, None);
        a.sheet.focus_search();
        a.sheet.set_search(q);
        a.sheet_event(propsheet::Event::Search);
        assert!(
            earlier.index() < best.index() && earlier.find(q).is_some(),
            "{q}"
        );
        assert_eq!(registry::open(&a.sheet), best, "{q}");
        a.sheet.set_search("");
        a.sheet_event(propsheet::Event::Search);
    }
}

/// Under the row a query that stops matching while typed opens the page the search began on
/// again, so no partial match is left showing.
#[test]
fn a_query_that_matches_nothing_returns_to_the_page_it_began_on() {
    let mut a = app("nav-found-none");
    let mut ctx = under(Interface::Glass);
    a.event(MAIN, Event::Resized, &mut ctx);
    a.open_page(Page::Sound, None);
    a.sheet.forget_history();
    a.sheet.focus_search();
    a.sheet.set_search("q");
    a.sheet_event(propsheet::Event::Search);
    assert_ne!(registry::open(&a.sheet), Page::Sound, "\"q\" finds a page");
    for q in ["qz", "qzx"] {
        a.sheet.set_search(q);
        a.sheet_event(propsheet::Event::Search);
    }
    assert_eq!(registry::open(&a.sheet), Page::Sound);
    assert!(a.sheet.list_mut().unwrap().shows_none());
    assert!(a.sheet.search_focused, "the keyboard stays in the field");
    assert!(
        !a.sheet.row.buttons.can_back,
        "the history holds only Sound"
    );
}

/// Under Blue the search filters the list and leaves the open page.
#[test]
fn without_the_row_a_query_opens_nothing() {
    let mut a = app("nav-found-blue");
    let mut ctx = under(Interface::Blue);
    a.event(MAIN, Event::Resized, &mut ctx);
    a.open_page(Page::Sound, None);
    a.sheet.set_search("night");
    a.sheet_event(propsheet::Event::Search);
    assert_eq!(registry::open(&a.sheet), Page::Sound);
}

#[test]
fn a_page_handed_over_by_a_second_start_goes_into_the_history() {
    let mut a = app("nav-handoff");
    let mut ctx = under(Interface::Glass);
    a.event(MAIN, Event::Resized, &mut ctx);
    a.open_page(Page::Sound, None);
    a.sheet.forget_history();
    assert!(a.request(&page_request("night-light")));
    assert_eq!(a.sheet.history_step(-1), propsheet::Event::Row);
    assert_eq!(registry::open(&a.sheet), Page::Sound);
}

/// Under Glass light and dark at scale 1 and 2, the first page of each heading at the smallest
/// window, the row across its top naming the page.
#[test]
fn under_glass_the_first_page_of_each_heading_pins_its_pixels() {
    use reprisekit::glass::{Mode, Settings};
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for mode in [Mode::Light, Mode::Dark] {
        let g = Settings {
            mode,
            ..Settings::default()
        };
        let mut a = app(&format!("nav-pins-{mode:?}"));
        sample_startup(&mut a);
        let mut ctx = test_ctx();
        ctx.theme =
            reprisekit::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        ctx.text = reprisekit::text::TextRenderer::load(&ctx.theme.fonts).into();
        a.follow_text(&ctx);
        ctx.size = a.min_window();
        a.event(MAIN, Event::Resized, &mut ctx);
        let firsts = registry::GROUPS.iter().filter_map(|(h, rows)| {
            let page = rows.iter().find_map(|e| match e {
                registry::Entry::Page(p) => Some(*p),
                registry::Entry::Program(_) => None,
            })?;
            Some((h.label(), page))
        });
        for (heading, page) in firsts {
            a.open_page(page, None);
            a.event(MAIN, Event::Resized, &mut ctx);
            assert_eq!(crumbs(&a)[1], heading);
            let (w, h) = ctx.size;
            for s in [1, 2] {
                let mut c = Canvas::with_scale(w as u32, h as u32, s);
                ctx.at_scale(s, |ctx| a.paint(MAIN, &mut c, ctx));
                let glass = (0..a.sheet.row_height()).all(|y| c.get(1, y) >> 24 == 0);
                assert!(
                    glass,
                    "{mode:?} {heading} x{s}: the row's edge is the glass"
                );
                got.push((
                    format!("{mode:?} {heading} @{s}"),
                    reprisekit::pins::hash(&c),
                ));
            }
        }
    }
    let path = reprisekit::crate_dir!().join("tests/pins/glass_nav_row.txt");
    reprisekit::pins::check_file(&path, &got);
}

#[test]
fn a_middle_click_on_the_row_search_pastes_the_primary_selection_at_the_press() {
    let mut a = app("nav-primary");
    let mut ctx = under(Interface::Glass);
    a.event(MAIN, Event::Resized, &mut ctx);
    a.sheet.set_search("mouse");
    let row = a.sheet.layout(&ctx.text, ctx.forms().fonts.size_px).row;
    let f = row.expect("the row is on").search;
    let press = PointerInput::Press {
        x: f.x + 1,
        y: f.y + f.height / 2,
        button: repriseapp::BTN_MIDDLE,
        time: 0,
        mods: Mods::default(),
    };
    a.event(MAIN, Event::Pointer(press), &mut ctx);
    assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
    assert!(a.sheet.search_focused, "the search took the keyboard");
    a.event(MAIN, Event::PastedPrimary("x".into()), &mut ctx);
    assert_eq!(a.sheet.row.search.text(), "xmouse");
}

#[test]
fn a_shift_press_selects_from_the_caret_in_the_rows_search() {
    let mut a = app("nav-shift-press");
    let mut ctx = under(Interface::Glass);
    a.event(MAIN, Event::Resized, &mut ctx);
    a.sheet.set_search("mouse");
    let row = a.sheet.layout(&ctx.text, ctx.forms().fonts.size_px).row;
    let f = row.expect("the row is on").search;
    for (x, shift, picked) in [(f.x + 1, false, ""), (f.x + f.width / 2, true, "mouse")] {
        let press = PointerInput::Press {
            x,
            y: f.y + f.height / 2,
            button: BTN_LEFT,
            time: 0,
            mods: Mods {
                shift,
                ..Mods::default()
            },
        };
        a.event(MAIN, Event::Pointer(press), &mut ctx);
        assert!(a.sheet.search_focused, "the search has the keyboard");
        assert_eq!(a.sheet.row.search.edit.selected_text(), picked);
    }
}
