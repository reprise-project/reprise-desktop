use super::*;
use crate::commands::LayoutPart;
use repriseapp::KeyInput;
use reprisekit::classic::widgets::FIELD_PAD;
use reprisekit::interface::Interface;
use reprisekit::raster::Rect;

#[path = "bare_caption.rs"]
mod bare_caption;
#[path = "search_crumb.rs"]
mod search_crumb;

pub(super) fn glass(dark: bool) -> Ctx {
    glass_in(reprisekit::glass::Style::Glass, dark)
}

fn glass_in(style: reprisekit::glass::Style, dark: bool) -> Ctx {
    let mut ctx = test_ctx();
    let g = reprisekit::glass::Settings {
        mode: match dark {
            true => reprisekit::glass::Mode::Dark,
            false => reprisekit::glass::Mode::Light,
        },
        style,
        ..Default::default()
    };
    ctx.theme = reprisekit::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
    ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
    ctx
}

fn in_folder(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let ex = test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    (dir, ex)
}

fn key(sym: u32, utf8: Option<&str>, alt: bool) -> KeyInput {
    KeyInput {
        sym,
        utf8: utf8.map(str::to_string),
        mods: repriseapp::Mods {
            ctrl: false,
            shift: false,
            alt,
        },
        edit: reprisekit::textedit::key_for(sym, false, false, utf8),
    }
}

#[test]
fn a_disconnected_share_in_the_navigation_pane_connects_on_enter_and_not_on_an_arrow() {
    let mut ctx = glass(false);
    let (dir, mut ex) = in_folder(&mut ctx);
    let file = dir.path().join("bookmarks");
    std::fs::write(&file, "smb://nas/public\nsftp://bob@box/srv\nsmb://den\n").expect("write");
    let pins = reprisefs::pins::Pins::start_at(file, || {});
    pins.wait_first(std::time::Duration::from_secs(10));
    ex.pins = Some(pins);
    ex.build_tree(&mut ctx);
    let here = ex.place.clone();
    let node = |ex: &Explorer, uri: &str| {
        let place = Place::Network(uri.into());
        ex.tree_path_of(&place).expect("the server's node")
    };
    let [nas, bob, den] =
        ["smb://nas/public", "sftp://bob@box/srv", "smb://den/"].map(|uri| node(&ex, uri));
    ex.focus = Focus::Tree;
    ex.tree.selected = Some(nas.clone());
    for (sym, at) in [
        (keysym::DOWN, &bob),
        (keysym::DOWN, &den),
        (keysym::UP, &bob),
        (keysym::UP, &nas),
    ] {
        ex.key(key(sym, None, false), &mut ctx);
        assert_eq!(ex.tree.selected.as_ref(), Some(at));
        assert!(ex.connection.is_none() && ex.dialog().is_none());
        assert_eq!(ex.place, here);
    }
    ex.key(key(keysym::RETURN, None, false), &mut ctx);
    assert!(ex.connection.is_some());
}

fn alt_tap(ex: &mut Explorer, ctx: &mut Ctx) {
    ex.key(key(keysym::ALT_L, None, false), ctx);
    route(ex, MAIN, Event::KeyUp(key(keysym::ALT_L, None, false)), ctx);
}

fn shell(ex: &Explorer, ctx: &Ctx) -> window::ShellLayout {
    ex.shell_layout(ctx).expect("Glass takes the shell layout")
}

#[test]
fn the_glass_layout_puts_back_forward_address_and_search_in_one_row() {
    let mut ctx = glass(false);
    let (_dir, ex) = in_folder(&mut ctx);
    let sl = shell(&ex, &ctx);
    assert_eq!(sl.nav, Rect::new(0, 0, 792, 34));
    assert_eq!(sl.back_fwd, Rect::new(2, 3, 72, 29));
    assert_eq!(sl.address, Rect::new(76, 6, 599, 22), "the spare width");
    assert_eq!(sl.search, Rect::new(681, 6, 109, 22), "109 wide, 2 px in");
    assert_eq!(
        ex.glass_top(&ctx),
        34,
        "the nav row is clear over the glass"
    );
    assert_eq!(sl.menu, None, "the menu bar waits for Alt");
    assert_eq!(
        sl.command,
        Rect::new(0, 36, 792, 31),
        "under the 2 px closing line"
    );
    assert_eq!(sl.view.y + FIELD_PAD, 67, "the view under the command bar");
    let pane = sl.nav_pane.expect("the navigation pane shows");
    let details = sl.details.expect("the details pane shows");
    assert_eq!((pane.x, pane.y), (0, 67));
    assert_eq!(
        pane.bottom(),
        details.y,
        "the pane runs down to the details pane"
    );
    assert_eq!(details.bottom(), 573, "the details pane along the foot");
    assert_eq!(
        sl.view.x + FIELD_PAD,
        pane.right(),
        "the view right of the pane"
    );
    let lay = ex.layout(&ctx);
    assert_eq!(
        lay.tree,
        lay.bar.map(|b| b.body),
        "the pane's tree fills it"
    );
    let lay = ex.layout(&ctx);
    assert_eq!((lay.toolbar, lay.address, lay.status), (None, None, None));
    assert!(!ex.bar.banded, "the bar draws its own strip");

    ctx.size = (1200, 600);
    let wide = shell(&ex, &ctx);
    assert_eq!(wide.search.width, 109, "the search field keeps its width");
    assert_eq!(wide.address.width, sl.address.width + 408);
}

#[test]
fn blue_and_classic_keep_the_rebar_layout() {
    for i in [Interface::Classic, Interface::Blue] {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(i);
        let (_dir, ex) = in_folder(&mut ctx);
        assert!(ex.shell_layout(&ctx).is_none(), "{i:?}");
        let cm = ctx.theme.controls();
        let rebar = window::layout(
            ctx.size,
            &ex.settings,
            ex.explorer_bar.width,
            statusbar::height(&cm),
            0,
            &cm,
        );
        assert_eq!(ex.layout(&ctx), rebar, "{i:?}");
        assert!(ex.bar.banded, "{i:?}: the bar sits in its band");
        assert!(ex.bar_shown(&ctx));
    }
}

#[test]
fn alt_shows_the_menu_bar_and_a_second_alt_hides_it() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    let view = shell(&ex, &ctx).view;
    alt_tap(&mut ex, &mut ctx);
    let sl = shell(&ex, &ctx);
    assert_eq!(sl.menu, Some(Rect::new(0, 36, 792, 21)), "a 21 px row");
    assert_eq!(sl.view.y, view.y + 21, "the view moves down under it");
    assert_eq!(ex.bar.active, Some(0), "File is lit");
    assert_eq!(
        ex.bar_layout(&ctx).bar.height,
        21,
        "the strip fills the row"
    );
    alt_tap(&mut ex, &mut ctx);
    assert_eq!(shell(&ex, &ctx).menu, None);
    assert_eq!(shell(&ex, &ctx).view, view);
}

#[test]
fn shift_then_alt_switches_the_layout_and_leaves_the_menu_bar_hidden() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    let shifted = |sym| {
        let mut k = key(sym, None, false);
        k.mods.shift = true;
        k
    };
    ex.key(key(keysym::SHIFT_L, None, false), &mut ctx);
    ex.key(shifted(keysym::ALT_L), &mut ctx);
    route(
        &mut ex,
        MAIN,
        Event::KeyUp(shifted(keysym::ALT_L)),
        &mut ctx,
    );
    route(
        &mut ex,
        MAIN,
        Event::KeyUp(shifted(keysym::SHIFT_L)),
        &mut ctx,
    );
    assert_eq!(shell(&ex, &ctx).menu, None);
    assert_eq!(ex.bar.active, None, "no menu is lit");
}

#[test]
fn alt_f_opens_file_with_the_bar_hidden() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    assert_eq!(shell(&ex, &ctx).menu, None);
    ex.key(key('f' as u32, Some("f"), true), &mut ctx);
    assert_eq!(ex.bar.open, Some(0), "File opens");
    let row = shell(&ex, &ctx).menu.expect("the bar shows with it");
    let file = ex.bar_layout(&ctx).frames[0];
    assert!(row.contains(file.x, file.y), "File sits in the shown row");
}

#[test]
fn f10_shows_the_bar_focused_on_file() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    ex.key(key(keysym::F10, None, false), &mut ctx);
    assert_eq!((ex.bar.active, ex.bar.open), (Some(0), None));
    assert!(shell(&ex, &ctx).menu.is_some());
    ex.key(key(keysym::F10, None, false), &mut ctx);
    assert_eq!(shell(&ex, &ctx).menu, None, "F10 again hides it");
}

#[test]
fn the_bar_hides_when_its_menu_closes_and_focus_returns_to_the_view() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    ex.key(key('f' as u32, Some("f"), true), &mut ctx);
    ex.key(key(keysym::ESCAPE, None, false), &mut ctx);
    assert_eq!(ex.bar.open, None);
    assert!(
        shell(&ex, &ctx).menu.is_some(),
        "the first Escape closes File only"
    );
    ex.key(key(keysym::ESCAPE, None, false), &mut ctx);
    assert_eq!(shell(&ex, &ctx).menu, None);
    assert_eq!(ex.focus, Focus::View);

    ex.key(key('v' as u32, Some("v"), true), &mut ctx);
    assert!(ex.bar.open.is_some());
    let view = shell(&ex, &ctx).view;
    let (x, y) = (view.x + 300, view.bottom() - 20);
    press_at(&mut ex, x, y, &mut ctx);
    assert_eq!(shell(&ex, &ctx).menu, None, "a click in the view closes it");
    assert_eq!(ex.focus, Focus::View);
}

fn press_at(ex: &mut Explorer, x: i32, y: i32, ctx: &mut Ctx) {
    ex.pointer(
        PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            time: 0,
            mods: Default::default(),
        },
        ctx,
    );
    ex.pointer(
        PointerInput::Release {
            x,
            y,
            button: BTN_LEFT,
            mods: Default::default(),
        },
        ctx,
    );
}

#[test]
fn every_control_in_the_window_has_a_name() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(i);
        ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
        let (dir, ex) = in_folder(&mut ctx);
        std::fs::write(dir.path().join("a.txt"), "x").expect("write");
        let mut tree = reprisekit::access::Tree::window("", ctx.size);
        window::access(&ex, &mut tree, &ctx);
        // Crumbs and chevrons of a path that repeats a folder name ("/tmp/.../tmp") rightly
        // share their names.
        let parts: Vec<_> = dir.path().iter().map(|p| p.to_string_lossy()).collect();
        let shared: Vec<_> = (parts.iter())
            .filter(|p| parts.iter().filter(|q| q == p).count() > 1)
            .flat_map(|p| {
                [
                    format!(" share \"{p}\""),
                    format!(" share \"Folders in {p}\""),
                ]
            })
            .collect();
        let found: Vec<_> = (tree.unnamed().into_iter())
            .filter(|f| !shared.iter().any(|s| f.ends_with(s.as_str())))
            .collect();
        assert_eq!(found, Vec::<String>::new(), "{i:?}");
    }
}

#[test]
fn the_item_list_and_the_tool_bars_carry_names() {
    use reprisekit::access::accesskit::Role;
    let looks = [
        (Interface::Classic, ["Standard Buttons", "Address"]),
        (Interface::Blue, ["Standard Buttons", "Address"]),
        (Interface::Glass, ["Commands", "Address"]),
    ];
    for (i, bars) in looks {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(i);
        ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
        let (dir, ex) = in_folder(&mut ctx);
        let folder = dir.path().file_name().unwrap().to_str().unwrap();
        let mut tree = reprisekit::access::Tree::window("", ctx.size);
        window::access(&ex, &mut tree, &ctx);
        assert!(
            tree.find(Role::ListBox, folder).is_some(),
            "{i:?}: {folder}"
        );
        for bar in bars {
            assert!(tree.find(Role::Toolbar, bar).is_some(), "{i:?}: {bar}");
        }
    }
}

#[test]
fn tab_walks_the_address_search_command_bar_and_navigation_pane_and_enter_opens_organize() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    ex.run(Command::AddressFocus, &mut ctx);
    ex.key(key(keysym::TAB, None, false), &mut ctx);
    assert_eq!(ex.focus, Focus::Search);
    ex.key(key(keysym::TAB, None, false), &mut ctx);
    assert_eq!(ex.focus, Focus::Commands);
    assert!(ex.cmdbar.focus.is_some(), "the bar holds its first stop");
    ex.key(key(keysym::RETURN, None, false), &mut ctx);
    assert!(ex.popup.is_some(), "Organize opens");
    ex.key(key(keysym::ESCAPE, None, false), &mut ctx);
    ex.key(key(keysym::TAB, None, false), &mut ctx);
    assert_eq!(ex.focus, Focus::Tree, "then the navigation pane");
    assert_eq!(ex.cmdbar.focus, None);
    ex.key(key(keysym::TAB, None, false), &mut ctx);
    assert_eq!(ex.focus, Focus::View);
    ex.run(Command::ToggleLayout(LayoutPart::NavPane), &mut ctx);
    ex.run(Command::SearchFocus, &mut ctx);
    ex.key(key(keysym::TAB, None, false), &mut ctx);
    ex.key(key(keysym::TAB, None, false), &mut ctx);
    assert_eq!(ex.focus, Focus::View, "a hidden pane takes no stop");

    let sl = shell(&ex, &ctx);
    let l = ex.cmdbar_layout(sl.command, &ctx);
    let organize = l.items[0].main;
    ex.pointer(
        PointerInput::Motion {
            x: organize.x + 4,
            y: organize.y + 4,
        },
        &mut ctx,
    );
    assert!(ex.cmdbar.hot.is_some(), "Organize lights under the pointer");
    ex.pointer(PointerInput::Leave, &mut ctx);
    assert_eq!(ex.cmdbar.hot, None);
    press_at(&mut ex, organize.x + 4, organize.y + 4, &mut ctx);
    assert!(ex.popup.is_some(), "a click opens Organize");
}

#[test]
fn the_lit_command_bar_button_is_the_focused_node() {
    use reprisekit::access::accesskit::Role;
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    ex.run(Command::SearchFocus, &mut ctx);
    ex.key(key(keysym::TAB, None, false), &mut ctx);
    assert_eq!(ex.focus, Focus::Commands);
    let focused = |ex: &Explorer, ctx: &Ctx| {
        let mut tree = reprisekit::access::Tree::window("", ctx.size);
        window::access(ex, &mut tree, ctx);
        let names: Vec<_> = (ex.cmdbar.left.iter())
            .filter(|it| tree.find(Role::Button, &it.label) == Some(tree.focus()))
            .map(|it| it.label.clone())
            .collect();
        names
    };
    assert_eq!(focused(&ex, &ctx), [ex.cmdbar.left[0].label.clone()]);
    ex.key(key(keysym::RIGHT, None, false), &mut ctx);
    assert_eq!(
        ex.cmdbar.focus,
        Some(reprisekit::controls::commandbar::Hit::Item(1))
    );
    assert_eq!(focused(&ex, &ctx), [ex.cmdbar.left[1].label.clone()]);
}

#[test]
fn layout_menu_bar_keeps_it_shown_and_persists() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    let view = 2;
    let cmd = menus::command_for(view, &[0, 0], &ex.menu_state());
    assert_eq!(
        cmd,
        Command::ToggleLayout(LayoutPart::MenuBar),
        "View > Layout"
    );
    ex.run(cmd, &mut ctx);
    assert!(ex.settings.menu_bar);
    assert!(!ex.bar.is_active());
    assert!(shell(&ex, &ctx).menu.is_some(), "shown without Alt");
    alt_tap(&mut ex, &mut ctx);
    alt_tap(&mut ex, &mut ctx);
    assert!(
        shell(&ex, &ctx).menu.is_some(),
        "Alt does not hide a kept bar"
    );
    let saved = toml::to_string(&ex.settings).expect("serialize");
    let back: Settings = toml::from_str(&saved).expect("parse");
    assert!(back.menu_bar, "{saved}");
}

#[test]
fn glass_layout_keys_do_not_follow_blue_folders_or_status_bar() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    let before = shell(&ex, &ctx);
    let panes = |s: &Settings| (s.menu_bar, s.nav_pane, s.details_pane);
    for cmd in [
        Command::ToggleFolders,
        Command::ToggleStatusBar,
        Command::ToggleToolbar(0),
        Command::ToggleToolbar(1),
    ] {
        ex.run(cmd, &mut ctx);
    }
    assert_eq!(panes(&ex.settings), (false, true, true));
    assert_eq!(
        shell(&ex, &ctx),
        before,
        "the shell layout reads none of them"
    );
    ex.run(Command::ToggleLayout(LayoutPart::NavPane), &mut ctx);
    ex.run(Command::ToggleLayout(LayoutPart::DetailsPane), &mut ctx);
    assert_eq!(panes(&ex.settings), (false, false, false));
    assert!(
        !ex.settings.folders && !ex.settings.status_bar,
        "left as Blue set them"
    );
    let back: Settings =
        toml::from_str(&toml::to_string(&ex.settings).expect("serialize")).expect("parse");
    assert_eq!(panes(&back), (false, false, false));
    assert!(!back.folders);

    let state = ex.menu_state();
    let labels: Vec<String> = (menus::bar_menus(&state)[2].1.items().iter())
        .filter_map(|it| match it {
            reprisekit::controls::menu::MenuItem::Entry { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect();
    assert!(labels.contains(&"Layout".to_string()), "{labels:?}");
    for gone in ["Toolbars", "Status Bar", "Explorer Bar"] {
        assert!(!labels.contains(&gone.to_string()), "{gone} under Glass");
    }
}

#[test]
fn the_search_cue_names_the_folder() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let reports = dir.path().join("Reports");
    std::fs::create_dir(&reports).expect("mkdir");
    let mut ctx = glass(false);
    let mut ex = test_explorer(Place::Folder(reports.clone()), &mut ctx);
    assert_eq!(ex.navrow.search.cue_label(), "Search Reports");
    ex.run(
        Command::GoTo(Place::Folder(dir.path().to_path_buf())),
        &mut ctx,
    );
    let name = Place::Folder(dir.path().to_path_buf()).title();
    assert_eq!(ex.navrow.search.cue_label(), format!("Search {name}"));
}

#[test]
fn the_clear_button_empties_search_and_restores_the_folder() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("report.txt"), "x").expect("write");
    std::fs::write(dir.path().join("other.txt"), "x").expect("write");
    let mut ctx = glass(false);
    let place = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(place.clone(), &mut ctx);
    ex.search_run = |q, cancel| {
        let mut find = std::process::Command::new("find");
        find.arg(&q.root).arg("-print0");
        Some(reprisefs::search::collect(find, q, cancel))
    };
    let sl = shell(&ex, &ctx);
    let clear = reprisekit::controls::searchfield::clear_rect(sl.search, ctx.theme.text);
    let (cx, cy) = (clear.x + clear.width / 2, clear.y + clear.height / 2);
    press_at(&mut ex, sl.search.x + 20, cy, &mut ctx);
    assert_eq!(
        ex.focus,
        Focus::Search,
        "a click in the field takes the keyboard"
    );
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("report".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    assert_eq!(ex.items.len(), 1, "the hit alone");
    press_at(&mut ex, cx, cy, &mut ctx);
    assert_eq!(ex.navrow.search.text(), "");
    assert_eq!(ex.search.caption(&[]), None, "the search is over");
    assert_eq!(ex.items.len(), 2, "the folder is back");
    assert_eq!(ex.place, place);
}

#[test]
fn the_nav_row_at_the_minimum_width_keeps_search_and_one_crumb() {
    for pct in [100, 200] {
        let mut ctx = glass(false);
        ctx.theme = ctx.theme.with_text_size(pct);
        ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
        let (_dir, mut ex) = in_folder(&mut ctx);
        // The panes' own least width lies past the row's while the navigation pane shows.
        ex.settings.nav_pane = false;
        let (w, _) = ex.min_size(MAIN).expect("the shell keeps a minimum");
        let u = ctx.theme.controls().text;
        ctx.size = (w, 400);
        let sl = shell(&ex, &ctx);
        assert_eq!(
            sl.search.width,
            u.len(109),
            "{pct}%: search keeps its width"
        );
        assert_eq!(
            sl.address.width,
            u.len(reprisekit::controls::navrow::ADDRESS_MIN),
            "{pct}%"
        );
        assert!(sl.back_fwd.right() <= sl.address.x, "{pct}%");
        assert!(sl.address.right() < sl.search.x, "{pct}%");
        assert!(sl.search.right() < w, "{pct}%");
    }
}

#[test]
fn a_look_switch_with_a_crumb_menu_open_closes_it_and_swaps_layout() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    let menu = crate::commands::Menu::default();
    ex.popup = Some(window::Popup::new((100, 30), menu, &ctx, false));
    alt_tap(&mut ex, &mut ctx);
    ex.run(Command::AddressFocus, &mut ctx);
    assert_eq!(ex.focus, Focus::Address);

    ctx.theme = reprisekit::interfaces::theme_for(Interface::Blue);
    ex.pointer(PointerInput::Motion { x: 400, y: 300 }, &mut ctx);
    assert!(ex.popup.is_none(), "the menu closes");
    assert!(!ex.bar.is_active());
    assert_eq!(ex.focus, Focus::View, "the keyboard lands in the view");
    assert!(ex.shell_layout(&ctx).is_none());
    assert!(ex.layout(&ctx).toolbar.is_some(), "Blue's rebar whole");
    assert!(ex.bar.banded);
    let mut c = Canvas::new(792, 573);
    window::draw(&ex, &mut c, &ctx);
    assert_eq!(c.take_glass_top(), 0, "nothing left on glass");

    ctx = glass(false);
    ex.pointer(PointerInput::Motion { x: 400, y: 300 }, &mut ctx);
    assert!(!ex.bar.banded);
    assert_eq!(ex.layout(&ctx).toolbar, None, "and back whole");
}

use reprisekit::pins::fnv_in;

#[test]
fn the_nav_row_pins_light_and_dark_at_scale_1_and_2() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for dark in [false, true] {
        let mut ctx = glass(dark);
        let dir = tempfile::tempdir().expect("a temp dir");
        let docs = dir.path().join("Documents");
        std::fs::create_dir(&docs).expect("mkdir");
        let mut ex = test_explorer(Place::Folder(docs), &mut ctx);
        let look = if dark { "dark" } else { "light" };
        for state in ["rest", "hot", "typed"] {
            match state {
                "hot" => {
                    ex.navrow.buttons.hot = Some(reprisekit::controls::navbuttons::Hit::Recent);
                    ex.navrow.search.hot = Some(reprisekit::controls::searchfield::Hit::Field);
                }
                "typed" => {
                    ex.navrow.buttons.hot = None;
                    ex.navrow.search.hot = Some(reprisekit::controls::searchfield::Hit::Clear);
                    ex.navrow
                        .search
                        .key(reprisekit::textedit::EditKey::Insert("notes".into()));
                }
                _ => {}
            }
            let sl = shell(&ex, &ctx);
            for s in [1, 2] {
                let mut c = Canvas::with_scale(792, 573, s);
                ctx.at_scale(s, |ctx| window::draw(&ex, &mut c, ctx));
                for (part, r) in [("buttons", sl.back_fwd), ("search", sl.search)] {
                    got.push((format!("{look} {state} {part} @{s}"), fnv_in(&c, r)));
                }
            }
        }
    }
    let path = reprisekit::crate_dir!().join("tests/pins/navrow.txt");
    reprisekit::pins::check_file(&path, &got);
}

#[test]
fn a_search_miss_note_pins_in_classic_and_glass_at_scale_1_and_2() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for look in ["classic", "glass"] {
        let mut ctx = match look {
            "glass" => glass(false),
            _ => test_ctx(),
        };
        let (_dir, mut ex) = in_folder(&mut ctx);
        ex.search_run = |_, _| Some(Vec::new());
        ex.search_focus();
        ex.navrow
            .search
            .key(reprisekit::textedit::EditKey::Insert("milk".into()));
        ex.run_search(&mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
        // Glass's view frame reaches under the navigation pane's scroll bar, whose thumb
        // follows what the scratch folder's parent holds.
        let view = ex.layout(&ctx).view;
        let left = (ex.shell_layout(&ctx).and_then(|sl| sl.nav_pane))
            .map_or(view.x, |nav| view.x.max(nav.right()));
        let view = Rect::new(left, view.y, view.right() - left, view.height);
        for s in [1, 2] {
            let mut c = Canvas::with_scale(792, 573, s);
            ctx.at_scale(s, |ctx| window::draw(&ex, &mut c, ctx));
            got.push((format!("{look} @{s}"), fnv_in(&c, view)));
        }
    }
    let path = reprisekit::crate_dir!().join("tests/pins/search_miss.txt");
    reprisekit::pins::check_file(&path, &got);
}

#[test]
fn the_onyx_shell_pins_light_and_dark_at_scale_1_and_2() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for dark in [false, true] {
        let mut ctx = glass_in(reprisekit::glass::Style::Onyx, dark);
        let dir = tempfile::tempdir().expect("a temp dir");
        let docs = dir.path().join("Documents");
        std::fs::create_dir(&docs).expect("mkdir");
        let ex = test_explorer(Place::Folder(docs), &mut ctx);
        let look = if dark { "dark" } else { "light" };
        let sl = shell(&ex, &ctx);
        let details = sl.details.expect("the details pane shows");
        let flourish = Rect::new(details.right() - 200, details.y, 200, details.height);
        for s in [1, 2] {
            let mut c = Canvas::with_scale(792, 573, s);
            ctx.at_scale(s, |ctx| window::draw(&ex, &mut c, ctx));
            for (part, r) in [
                ("buttons", sl.back_fwd),
                ("search", sl.search),
                ("command bar", sl.command),
                ("details end", flourish),
            ] {
                got.push((format!("{look} {part} @{s}"), fnv_in(&c, r)));
            }
        }
    }
    let path = reprisekit::crate_dir!().join("tests/pins/onyx_shell.txt");
    reprisekit::pins::check_file(&path, &got);
}

#[test]
fn escape_in_the_address_edit_returns_to_the_crumbs_and_the_view() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    ex.key(key('d' as u32, Some("d"), true), &mut ctx);
    assert_eq!(ex.focus, Focus::Address);
    assert!(ex.navrow.crumbs.editing(), "Alt+D edits the address");
    ex.key(key(keysym::ESCAPE, None, false), &mut ctx);
    assert_eq!(ex.focus, Focus::View);
    assert!(!ex.navrow.crumbs.editing(), "the crumbs are back");
}

#[test]
fn a_crumb_click_goes_to_its_folder() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let deep = dir.path().join("a").join("b");
    std::fs::create_dir_all(&deep).expect("mkdir");
    let mut ctx = glass(false);
    ctx.size = (1200, 573);
    let mut ex = test_explorer(Place::Folder(deep), &mut ctx);
    let sl = shell(&ex, &ctx);
    let px = ctx.theme.fonts.size_px;
    let cm = ctx.theme.controls();
    let bl =
        reprisekit::controls::breadcrumb::layout(&ex.navrow.crumbs, sl.address, &ctx.text, px, &cm);
    let a = dir.path().join("a");
    let i = (ex.navrow.crumbs.crumbs.iter())
        .position(|c| c.label == "a")
        .expect("a crumb for a");
    let seg = bl.segments.iter().find(|s| s.crumb == i).expect("shown");
    let (x, y) = (seg.button.x + 2, seg.button.y + seg.button.height / 2);
    press_at(&mut ex, x, y, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.checking.is_none());
    assert_eq!(ex.place, Place::Folder(a));
}

#[test]
fn a_drop_on_a_crumb_moves_into_its_folder() {
    use repriseapp::{Actions, DragAction, Dropped, Offered};
    use reprisekit::controls::breadcrumb;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, deep) = (dir.path().join("a"), dir.path().join("a").join("b"));
    std::fs::create_dir_all(&deep).expect("mkdir");
    let file = deep.join("f.txt");
    std::fs::write(&file, "x").expect("write");
    let mut ctx = glass(false);
    ctx.size = (1200, 573);
    let mut ex = test_explorer(Place::Folder(deep.clone()), &mut ctx);
    let sl = shell(&ex, &ctx);
    let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
    let bl = breadcrumb::layout(&ex.navrow.crumbs, sl.address, &ctx.text, px, &cm);
    let i = (ex.navrow.crumbs.crumbs.iter())
        .position(|c| c.label == "a")
        .expect("a crumb for a");
    let seg = bl.segments.iter().find(|s| s.crumb == i).expect("shown");
    let at = (seg.button.x + 2, seg.button.y + seg.button.height / 2);
    let files = Offered {
        files: true,
        link: false,
        text: true,
    };

    // In from the field's blank, past the last crumb, as a pointer coming up from the view does.
    let blank = (bl.empty.x + bl.empty.width / 2, at.1);
    ex.drag_enter(blank.0, blank.1, files, false, &ctx);
    ex.drag_files(vec![file.clone()], &ctx);
    let r = ex.drag_over(at.0, at.1, &ctx);
    let accept = r.drag_accept.flatten().expect("the crumb takes it");
    assert_eq!(
        accept.preferred,
        Some(DragAction::Move),
        "a move inside a drive"
    );
    assert_eq!(ex.navrow.crumbs.hot, Some(breadcrumb::Part::Segment(i)));
    assert_eq!(
        ex.address.combo.drop_x, None,
        "the Address shows no drop caret"
    );

    ex.drag_landed(at.0, at.1, repriseapp::DropId(0), &ctx);
    ex.drag_drop(
        at,
        Dropped::Files(vec![file.clone()]),
        DragAction::Move,
        Actions::ALL,
        repriseapp::DropId(0),
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert!(a.join("f.txt").exists() && !file.exists(), "moved into a");
    assert_eq!(ex.navrow.crumbs.hot, None, "the segment goes dark");
}

#[test]
fn a_crumb_inside_a_read_only_compressed_folder_refuses_a_drop() {
    use repriseapp::Offered;
    use reprisekit::controls::breadcrumb;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir_all(dir.path().join("src/docs")).expect("mkdir");
    std::fs::write(dir.path().join("src/docs/a.txt"), "a").expect("write");
    let tar = dir.path().join("pack.tar");
    let made = std::process::Command::new("bsdtar")
        .arg("-cf")
        .arg(&tar)
        .arg("-C")
        .arg(dir.path().join("src"))
        .arg("docs")
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    let file = dir.path().join("f.txt");
    std::fs::write(&file, "x").expect("write");
    let mut ctx = glass(false);
    ctx.size = (1200, 573);
    let here = Place::Archive(tar.clone(), PathBuf::from("docs"));
    let mut ex = test_explorer(here.clone(), &mut ctx);
    assert_eq!(ex.place, here);
    let sl = shell(&ex, &ctx);
    let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
    let bl = breadcrumb::layout(&ex.navrow.crumbs, sl.address, &ctx.text, px, &cm);
    let at = |i: usize| {
        let seg = bl.segments.iter().find(|s| s.crumb == i).expect("shown");
        (seg.button.x + 2, seg.button.y + seg.button.height / 2)
    };
    let files = Offered {
        files: true,
        link: false,
        text: true,
    };
    let start = at(0);
    ex.drag_enter(start.0, start.1, files, false, &ctx);
    ex.drag_files(vec![file.clone()], &ctx);
    for (i, place) in ex.crumb_places.clone().iter().enumerate() {
        let (x, y) = at(i);
        let accept = ex.drag_over(x, y, &ctx).drag_accept.flatten();
        match place {
            Place::Archive(..) => {
                assert_eq!(accept, None, "{place:?} refuses the drop");
                assert_eq!(ex.crumb_drop, None, "{place:?} stays dark");
            }
            Place::Folder(at) if *at == dir.path() => {
                assert!(accept.is_some(), "the folder holding the tar takes it");
            }
            _ => {}
        }
    }
    assert!(
        (ex.crumb_places.iter())
            .any(|p| matches!(p, Place::Archive(_, inner) if inner.as_os_str().is_empty())),
        "the tar has its crumb: {:?}",
        ex.crumb_places
    );
}

fn drag(ex: &mut Explorer, from: i32, to: i32, y: i32, ctx: &mut Ctx) {
    let press = PointerInput::Press {
        x: from,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Default::default(),
    };
    ex.pointer(press, ctx);
    ex.pointer(PointerInput::Motion { x: to, y }, ctx);
    let release = PointerInput::Release {
        x: to,
        y,
        button: BTN_LEFT,
        mods: Default::default(),
    };
    ex.pointer(release, ctx);
}

#[test]
fn the_navigation_pane_opens_158_wide_with_a_1_px_divider_grown_with_the_text() {
    let mut ctx = glass(false);
    let (_dir, ex) = in_folder(&mut ctx);
    let pane = shell(&ex, &ctx).nav_pane.expect("the pane shows");
    assert_eq!(pane.width, 159, "158 and the divider");
    let bar = ex.layout(&ctx).bar.expect("the pane's frame");
    assert_eq!(bar.splitter, Rect::new(158, pane.y, 1, pane.height));
    let cm = ctx.theme.clone().with_text_size(200).controls();
    let big = window::shell_layout((1600, 900), &ex.settings, false, 0, &cm);
    assert_eq!(
        big.nav_pane.map(|r| r.width),
        Some(317),
        "316 at 200% and the divider"
    );
}

#[test]
fn the_divider_drags_from_either_side_clamps_and_keeps_glasss_own_width() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    let y = shell(&ex, &ctx).nav_pane.expect("the pane").y + 40;
    let folders = ex.settings.bar_width;
    drag(&mut ex, 160, 262, y, &mut ctx);
    assert_eq!(ex.settings.nav_width, 260, "taken 2 px right of the line");
    let before = ex.settings.nav_width;
    drag(&mut ex, 259, 300, y, &mut ctx);
    assert_eq!(
        ex.settings.nav_width, before,
        "the pane's own scrollbar left of the line keeps it"
    );
    assert_eq!(shell(&ex, &ctx).nav_pane.map(|r| r.width), Some(261));
    assert_eq!(ex.settings.bar_width, folders, "Blue's Folders width stays");
    drag(&mut ex, 262, 20, y, &mut ctx);
    assert_eq!(
        ex.settings.nav_width,
        reprisekit::controls::explorerbar::MIN_W
    );
    drag(&mut ex, 100, 5000, y, &mut ctx);
    assert_eq!(
        ex.settings.nav_width,
        792 - 1 - 200,
        "the view keeps 200 px"
    );
    let shape = |ex: &Explorer, x| ex.shape_at(x, y, &ctx);
    let line = 792 - 1 - 200;
    assert_eq!(shape(&ex, line + 4), reprisekit::pointer::Shape::ColResize);
    assert_ne!(shape(&ex, line + 5), reprisekit::pointer::Shape::ColResize);
}

#[test]
fn the_navigation_pane_width_round_trips_the_state_file() {
    let s = Settings {
        nav_width: 240,
        ..Settings::default()
    };
    let text = toml::to_string(&s).expect("serialise");
    let back: Settings = toml::from_str(&text).expect("parse");
    assert_eq!((back.nav_width, back.bar_width), (240, 200));
    let old: Settings = toml::from_str("bar_width = 260\n").expect("parse");
    assert_eq!(
        old.nav_width,
        crate::settings::NAV_W,
        "an older file opens at 158"
    );
    let huge = Settings {
        nav_width: i32::MAX,
        preview_width: i32::MAX,
        ..Settings::default()
    }
    .clamped();
    assert_eq!(
        (huge.nav_width, huge.preview_width),
        (crate::settings::MAX_PANE_W, crate::settings::MAX_PANE_W)
    );
}

#[test]
fn the_gap_before_search_drags_its_width_and_a_double_click_puts_it_back() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = in_folder(&mut ctx);
    let gap = shell(&ex, &ctx).splitter;
    assert_eq!(gap, Rect::new(675, 0, 6, 34));
    let (x, y) = (gap.x + 2, gap.y + 10);
    assert_eq!(
        ex.shape_at(x, y, &ctx),
        reprisekit::pointer::Shape::ColResize
    );
    ex.settings_dirty = false;
    press_at(&mut ex, x, y, &mut ctx);
    assert!(!ex.settings_dirty, "a click without a drag saves nothing");
    // A press elsewhere, so the drag's press starts a new double click.
    press_at(&mut ex, 791, 2, &mut ctx);
    drag(&mut ex, x, x - 50, y, &mut ctx);
    assert_eq!(ex.settings.search_width, 159);
    assert!(ex.settings_dirty, "the width is saved");
    let sl = shell(&ex, &ctx);
    assert_eq!((sl.search.x, sl.search.width), (631, 159));
    assert_eq!(sl.address.right(), sl.splitter.x);
    press_at(&mut ex, sl.splitter.x + 2, y, &mut ctx);
    press_at(&mut ex, sl.splitter.x + 2, y, &mut ctx);
    assert_eq!(
        ex.settings.search_width,
        reprisekit::controls::searchfield::NAV_WIDTH
    );
    assert_eq!(shell(&ex, &ctx).splitter, gap);
}

#[test]
fn the_search_width_round_trips_the_state_file_and_keeps_its_least() {
    let s = Settings {
        search_width: 240,
        ..Settings::default()
    };
    let back: Settings = toml::from_str(&toml::to_string(&s).expect("serialise")).expect("parse");
    assert_eq!(back.search_width, 240);
    let old: Settings = toml::from_str("nav_width = 200\n").expect("parse");
    assert_eq!(
        old.search_width,
        reprisekit::controls::searchfield::NAV_WIDTH
    );
    let tiny = Settings {
        search_width: 0,
        ..Settings::default()
    }
    .clamped();
    assert_eq!(tiny.search_width, reprisekit::controls::navrow::SEARCH_MIN);
}

#[test]
fn the_navigation_divider_pins_light_and_dark_at_scale_1_and_2() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for dark in [false, true] {
        let mut ctx = glass(dark);
        let (_dir, ex) = in_folder(&mut ctx);
        let pane = shell(&ex, &ctx).nav_pane.expect("the pane");
        let r = Rect::new(pane.right() - 4, pane.y + 8, 8, 24);
        for s in [1, 2] {
            let mut c = Canvas::with_scale(792, 573, s);
            ctx.at_scale(s, |ctx| window::draw(&ex, &mut c, ctx));
            let look = if dark { "dark" } else { "light" };
            got.push((format!("{look} divider @{s}"), fnv_in(&c, r)));
        }
    }
    let path = reprisekit::crate_dir!().join("tests/pins/navpane_divider.txt");
    reprisekit::pins::check_file(&path, &got);
}

#[test]
fn the_command_bar_draws_the_keyboards_command_only_while_it_holds_the_keyboard() {
    reprisekit::pins::fonts();
    let tab = || Event::Key(key(keysym::TAB, None, false));
    for style in reprisekit::glass::Style::ALL {
        let mut ctx = glass_in(style, false);
        let (_dir, mut ex) = in_folder(&mut ctx);
        ex.event(MAIN, Event::Focus(true), &mut ctx);
        let bar = |ex: &Explorer, ctx: &Ctx| {
            let mut c = Canvas::with_scale(792, 573, 1);
            window::draw(ex, &mut c, ctx);
            fnv_in(&c, shell(ex, ctx).command)
        };
        let plain = bar(&ex, &ctx);
        let into_bar = |ex: &mut Explorer, ctx: &mut Ctx| {
            ex.run(Command::AddressFocus, ctx);
            ex.event(MAIN, tab(), ctx);
            ex.event(MAIN, tab(), ctx);
            assert_eq!(ex.focus, Focus::Commands, "{style:?}");
        };
        into_bar(&mut ex, &mut ctx);
        assert_ne!(
            bar(&ex, &ctx),
            plain,
            "{style:?}: the keyboard's command shows"
        );

        ex.event(MAIN, tab(), &mut ctx);
        assert_eq!(bar(&ex, &ctx), plain, "{style:?}: plain after Tab away");

        into_bar(&mut ex, &mut ctx);
        let view = shell(&ex, &ctx).view;
        let (x, y) = (view.x + view.width / 2, view.bottom() - 10);
        for input in [
            PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                time: 0,
                mods: Default::default(),
            },
            PointerInput::Release {
                x,
                y,
                button: BTN_LEFT,
                mods: Default::default(),
            },
        ] {
            ex.event(MAIN, Event::Pointer(input), &mut ctx);
        }
        assert_eq!(ex.focus, Focus::View, "{style:?}");
        assert_eq!(ex.cmdbar.focus, None, "{style:?}");
        assert_eq!(
            bar(&ex, &ctx),
            plain,
            "{style:?}: plain after a click in the list"
        );

        into_bar(&mut ex, &mut ctx);
        let reply = ex.event(MAIN, Event::Focus(false), &mut ctx);
        assert!(
            reply.redraw,
            "{style:?}: the bar redraws as the window lets go"
        );
        assert_eq!(
            bar(&ex, &ctx),
            plain,
            "{style:?}: plain in an inactive window"
        );
    }
}

#[test]
fn the_file_list_keys_from_its_first_item_and_rings_it_once_a_key_comes() {
    let blue = || {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(Interface::Blue);
        ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
        ctx
    };
    for (look, mut ctx) in [
        ("classic", test_ctx()),
        ("blue", blue()),
        ("glass", glass(false)),
        ("glass dark", glass(true)),
    ] {
        let dir = tempfile::tempdir().expect("a temp dir");
        for name in ["a.txt", "b.txt"] {
            std::fs::write(dir.path().join(name), "x").expect("write");
        }
        let ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let mut app = Lazy {
            start: Start {
                place: ex.place.clone(),
                dir: None,
                select: Vec::new(),
                alone: None,
                connect: None,
                search: None,
                tabs: None,
            },
            inner: Some(ex),
            units: TextUnits::ONE,
        };
        let drawn = |app: &mut Lazy, ctx: &Ctx| {
            let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, 1);
            app.draw(MAIN, &mut c, ctx);
            c
        };
        app.event(MAIN, Event::Focus(true), &mut ctx);
        let ex = app.inner.as_ref().expect("the window");
        assert_eq!(ex.focus, Focus::View, "{look}");
        let sel = &ex.sv.selection;
        assert_eq!((sel.focus, sel.picked()), (Some(0), None), "{look}");
        assert!(!ex.sv.focus_ring, "{look}: no ring before a key");
        let first = ex.view_layout(ex.layout(&ctx).view, &ctx).cells[0];
        // Shift alone moves nothing; any key brings the ring out.
        app.event(MAIN, Event::Key(key(0xffe1, None, false)), &mut ctx);
        let ex = app.inner.as_ref().expect("the window");
        let sel = &ex.sv.selection;
        assert_eq!((sel.focus, sel.picked()), (Some(0), None), "{look}");
        assert!(ex.sv.focus_ring, "{look}: a key brings the ring out");
        let ringed = drawn(&mut app, &ctx);
        app.inner.as_mut().unwrap().sv.focus_ring = false;
        let mark = ringed.differing_rect(&drawn(&mut app, &ctx));
        app.inner.as_mut().unwrap().sv.focus_ring = true;
        assert!(
            !mark.is_empty() && first.contains(mark.x, mark.y) && mark.right() <= first.right() + 1,
            "{look}: {mark:?} on the first item {first:?}"
        );
        app.event(MAIN, Event::Key(key(keysym::UP, None, false)), &mut ctx);
        let picked = app.inner.as_ref().unwrap().sv.selection.picked();
        assert_eq!(picked, Some(0), "{look}: Up selects it");
        let mut ctrl_space = key(keysym::SPACE, Some(" "), false);
        ctrl_space.mods.ctrl = true;
        app.event(MAIN, Event::Key(ctrl_space), &mut ctx);
        let sel = &app.inner.as_ref().unwrap().sv.selection;
        assert_eq!(
            (sel.focus, sel.picked()),
            (Some(0), None),
            "{look}: Ctrl+Space drops it"
        );
        assert!(
            app.event(MAIN, Event::Focus(false), &mut ctx).redraw,
            "{look}"
        );
        assert!(!app.inner.as_ref().unwrap().sv.focus_ring, "{look}");
    }
}

#[test]
fn space_selects_the_focused_item_before_it_previews_it() {
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.event(MAIN, Event::Focus(true), &mut ctx);
    let sel = &ex.sv.selection;
    assert_eq!((sel.focus, sel.picked()), (Some(0), None));
    let space = || Event::Key(key(keysym::SPACE, Some(" "), false));
    ex.event(MAIN, space(), &mut ctx);
    assert_eq!(ex.sv.selection.picked(), Some(0), "Space selects it");
    assert!(ex.preview.is_none(), "and opens no preview");
    ex.event(MAIN, space(), &mut ctx);
    assert_eq!(ex.sv.selection.picked(), Some(0));
    assert!(ex.preview.is_some(), "a second Space previews it");
    ex.sv.selection.focus = Some(1);
    let mut shift_space = key(keysym::SPACE, Some(" "), false);
    shift_space.mods.shift = true;
    ex.event(MAIN, Event::Key(shift_space), &mut ctx);
    let sel = &ex.sv.selection;
    assert!(
        sel.is(0) && sel.is(1),
        "Shift+Space extends the selection from the anchor"
    );
}

#[test]
fn the_folders_tree_marks_its_selection_by_whether_it_holds_the_keyboard() {
    let blue = || {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(Interface::Blue);
        ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
        ctx
    };
    for (look, mut ctx) in [
        ("classic", test_ctx()),
        ("blue", blue()),
        ("glass", glass(false)),
    ] {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        if ex.tree.selected.is_none() {
            ex.tree.selected = Some(vec![0]);
        }
        let frame = (ex.layout(&ctx).tree)
            .or_else(|| ex.shell_layout(&ctx).and_then(|s| s.nav_pane))
            .expect("the tree shows");
        let mut app = Lazy {
            start: Start {
                place: ex.place.clone(),
                dir: None,
                select: Vec::new(),
                alone: None,
                connect: None,
                search: None,
                tabs: None,
            },
            inner: Some(ex),
            units: TextUnits::ONE,
        };
        let tree_pixels = |app: &mut Lazy, ctx: &Ctx| {
            let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, 1);
            app.draw(MAIN, &mut c, ctx);
            c.copy_rect(frame)
        };
        app.event(MAIN, Event::Focus(true), &mut ctx);
        for _ in 0..6 {
            if app.inner.as_ref().unwrap().focus == Focus::Tree {
                break;
            }
            app.event(MAIN, Event::Key(key(keysym::TAB, None, false)), &mut ctx);
        }
        let ex = app.inner.as_ref().unwrap();
        assert_eq!(ex.focus, Focus::Tree, "{look}: Tab reaches the tree");
        assert!(ex.tree.focus_ring, "{look}: Tab brings the tree's ring out");
        let held = tree_pixels(&mut app, &ctx);
        if !reprisekit::look::widgets::item::boxed(&ctx.theme.paint()) {
            app.inner.as_mut().unwrap().tree.focus_ring = false;
            let unringed = tree_pixels(&mut app, &ctx);
            assert!(held != unringed, "{look}: the ring shows on the selection");
            app.inner.as_mut().unwrap().tree.focus_ring = true;
        }
        app.event(MAIN, Event::Key(key(keysym::TAB, None, false)), &mut ctx);
        let ex = app.inner.as_ref().unwrap();
        assert_eq!(ex.focus, Focus::View, "{look}");
        assert!(!ex.tree.focus_ring, "{look}");
        let left = tree_pixels(&mut app, &ctx);
        app.inner.as_mut().unwrap().focus = Focus::Tree;
        assert!(
            held != left,
            "{look}: the selection greys once the file list takes the keyboard"
        );
        let unringed = tree_pixels(&mut app, &ctx);
        assert!(
            unringed != left,
            "{look}: the selection greys without the ring alone"
        );
        app.event(MAIN, Event::Focus(false), &mut ctx);
        assert_eq!(app.inner.as_ref().unwrap().focus, Focus::Tree, "{look}");
        let unfocused = tree_pixels(&mut app, &ctx);
        assert!(
            app.inner.as_ref().unwrap().tree.inactive && unfocused != unringed,
            "{look}: the selection greys once the window loses the keyboard"
        );
    }
}

#[test]
fn a_classic_file_list_greys_its_selection_while_the_folders_tree_holds_the_keyboard() {
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "a").expect("write");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Details);
    ex.sv.selection.set_only(Some(0));
    let view = ex.layout(&ctx).view;
    let mut app = Lazy {
        start: Start {
            place: ex.place.clone(),
            dir: None,
            select: Vec::new(),
            alone: None,
            connect: None,
            search: None,
            tabs: None,
        },
        inner: Some(ex),
        units: TextUnits::ONE,
    };
    app.event(MAIN, Event::Focus(true), &mut ctx);
    let cs = ctx.theme.colors.clone();
    let mut count = |focus: Focus, color: reprisekit::theme::Color| {
        app.inner.as_mut().unwrap().focus = focus;
        let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, 1);
        app.draw(MAIN, &mut c, &ctx);
        let view = c.copy_rect(view);
        view.pixels.iter().filter(|&&px| px == color.argb()).count()
    };
    assert!(
        count(Focus::View, cs.hilight) > 0,
        "the list's selection is filled with the highlight while it holds the keyboard"
    );
    assert_eq!(
        count(Focus::Tree, cs.hilight),
        0,
        "the list's selection drops the highlight while the tree holds the keyboard"
    );
    assert!(
        count(Focus::Tree, cs.button_face) > count(Focus::View, cs.button_face),
        "the list's selection is filled with the face colour while the tree holds the keyboard"
    );
}

#[test]
fn a_classic_file_list_greys_its_selection_while_its_window_is_inactive() {
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "a").expect("write");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Details);
    ex.sv.selection.set_only(Some(0));
    let view = ex.layout(&ctx).view;
    let mut app = Lazy {
        start: Start {
            place: ex.place.clone(),
            dir: None,
            select: Vec::new(),
            alone: None,
            connect: None,
            search: None,
            tabs: None,
        },
        inner: Some(ex),
        units: TextUnits::ONE,
    };
    let cs = ctx.theme.colors.clone();
    let lit = |app: &mut Lazy, ctx: &Ctx| {
        let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, 1);
        app.draw(MAIN, &mut c, ctx);
        let view = c.copy_rect(view);
        view.pixels
            .iter()
            .filter(|&&px| px == cs.hilight.argb())
            .count()
    };
    app.event(MAIN, Event::Focus(true), &mut ctx);
    app.inner.as_mut().unwrap().focus = Focus::View;
    assert!(
        lit(&mut app, &ctx) > 0,
        "the selection is filled with the highlight in the active window"
    );
    app.event(MAIN, Event::Focus(false), &mut ctx);
    assert_eq!(
        lit(&mut app, &ctx),
        0,
        "the selection drops the highlight once the window is inactive"
    );
}

#[test]
fn a_file_list_opened_from_the_keyboard_rings_its_first_item_at_once() {
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    for by_key in [true, false] {
        let ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let mut app = Lazy {
            start: Start {
                place: ex.place.clone(),
                dir: None,
                select: Vec::new(),
                alone: None,
                connect: None,
                search: None,
                tabs: None,
            },
            inner: Some(ex),
            units: TextUnits::ONE,
        };
        repriseapp::fake_focus_cues(by_key);
        app.event(MAIN, Event::Focus(true), &mut ctx);
        let ex = app.inner.as_ref().expect("the window");
        assert_eq!(ex.sv.focus_ring, by_key, "by key: {by_key}");
        let next = match ex.sv.mode {
            reprisekit::controls::shellview::Mode::List
            | reprisekit::controls::shellview::Mode::Details => keysym::DOWN,
            _ => keysym::RIGHT,
        };
        app.event(MAIN, Event::Key(key(next, None, false)), &mut ctx);
        let picked = app.inner.as_ref().unwrap().sv.selection.picked();
        assert_eq!(picked, Some(0), "by key: {by_key}");
        assert!(app.inner.as_ref().unwrap().sv.focus_ring);
    }
    repriseapp::fake_focus_cues(false);
}

#[test]
fn a_letter_in_a_folder_just_opened_finds_its_first_match() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = in_folder(&mut ctx);
    for name in ["apple.txt", "avocado.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    ex.refresh(&mut ctx);
    ex.event(MAIN, Event::Focus(true), &mut ctx);
    let names: Vec<_> = ex.sv.entries.iter().map(|e| e.name.clone()).collect();
    assert_eq!(ex.sv.selection.focus, Some(0), "{names:?}");
    assert!(names[0].starts_with("apple"), "{names:?}");
    ex.event(
        MAIN,
        Event::Key(key(u32::from('a'), Some("a"), false)),
        &mut ctx,
    );
    assert_eq!(
        ex.sv.selection.picked(),
        Some(0),
        "A finds apple, not avocado"
    );
}

#[test]
fn the_error_box_and_the_delete_prompt_are_alert_dialogs() {
    use reprisekit::access::accesskit::Role;
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    let a = dir.path().join("a.txt");
    std::fs::write(&a, "x").expect("write");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let role = |ex: &Explorer, ctx: &Ctx| {
        let mut tree = reprisekit::access::Tree::window("", ctx.size);
        ex.access_dialog(&mut tree, ctx);
        tree.get(reprisekit::access::ROOT).unwrap().role()
    };
    ex.message_box("Error", "Cannot read a.txt.", &mut ctx);
    assert_eq!(role(&ex, &ctx), Role::AlertDialog, "the error box");
    ex.dialog_event(Event::Key(key_in(keysym::ESCAPE)), &mut ctx);
    assert!(ex.dialog().is_none());
    ex.select_paths(&[a]);
    ex.run(Command::Delete { erase: true }, &mut ctx);
    assert!(matches!(ex.dialog(), Some(Dialog::Confirm(_))));
    assert_eq!(role(&ex, &ctx), Role::AlertDialog, "the delete prompt");
}

#[test]
fn page_down_and_page_up_move_the_views_selection() {
    use reprisekit::textedit::keysym;
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    press(&mut ex, keysym::PAGE_DOWN, &mut ctx);
    assert_eq!(
        ex.sv.selection.single(),
        Some(2),
        "a one-page folder's last file"
    );
    press(&mut ex, keysym::KP_PAGE_UP, &mut ctx);
    assert_eq!(ex.sv.selection.single(), Some(0));
}

/// Moves the pointer over the view and then the folders beside it, checking each frame against a
/// whole one ([`repriseapp::FrameCheck`]). How many frames drew less than half of the window.
fn sweep(mut ctx: Ctx, mode: reprisekit::controls::shellview::Mode, pct: u32) -> i32 {
    use repriseapp::{Frame, FrameCheck, PointerInput};
    let dir = tempfile::tempdir().expect("a temp dir");
    for i in 0..30 {
        std::fs::write(dir.path().join(format!("Report {i} gj.txt")), "x").expect("write");
    }
    ctx.theme = ctx.theme.with_text_size(pct);
    ctx.size = (620, 430);
    let (w, h) = ctx.size;
    let mut parts = 0;
    for scale in [1, 2] {
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.set_mode(mode);
        let mut app = window(ex);
        let _ = app.event(MAIN, Event::Resized, &mut ctx);
        let _ = app.event(MAIN, Event::Focus(true), &mut ctx);
        let view = app.inner.as_ref().expect("the window").layout(&ctx).view;
        let down = |x: i32| (0..h).step_by(5).map(move |y| (x, y));
        let along = |y: i32| (view.x..w).step_by(9).map(move |x| (x, y));
        // The folders come last: their expanders fade for a second once the pointer left them.
        let path = (down(view.x + 30).chain(down(view.x + 200)))
            .chain(down(view.right() - 8))
            .chain(along(view.y + 8))
            .chain(along(view.y + view.height / 2))
            .chain(down(20));
        let target = reprisekit::raster::Target::plain(scale);
        let mut frames = FrameCheck::new(&mut app, MAIN, target, &mut ctx);
        for (x, y) in path {
            let at = Event::Pointer(PointerInput::Motion { x, y });
            if let Frame::Parts(areas, _) = frames.event(&mut app, at, &mut ctx) {
                let px: i32 = areas.iter().map(|r| r.width * r.height).sum();
                assert!(px * 2 < w * h, "{areas:?}");
                parts += 1;
            }
        }
    }
    parts
}

fn plain(look: Interface) -> Ctx {
    let mut ctx = test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(look);
    ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
    ctx
}

#[test]
fn a_hover_in_details_draws_its_rows_as_a_whole_frame_does() {
    use reprisekit::controls::shellview::Mode::Details;
    use reprisekit::glass::Style;
    assert!(
        sweep(plain(Interface::Blue), Details, 100) > 4,
        "its titles"
    );
    assert!(sweep(glass_in(Style::Glass, false), Details, 200) > 20);
    assert!(sweep(glass_in(Style::Onyx, true), Details, 100) > 20);
}

#[test]
fn a_hover_over_icons_draws_its_cells_as_a_whole_frame_does() {
    use reprisekit::controls::shellview::Mode::{Icons, Thumbnails};
    use reprisekit::glass::Style;
    sweep(plain(Interface::Blue), Thumbnails, 200);
    assert!(sweep(glass_in(Style::Glass, true), Icons, 100) > 20);
    assert!(sweep(glass_in(Style::Onyx, false), Thumbnails, 100) > 20);
}

#[test]
fn a_classic_window_draws_nothing_for_a_hover_over_its_entries() {
    use reprisekit::controls::shellview::Mode::Details;
    assert_eq!(sweep(plain(Interface::Classic), Details, 100), 0);
}

/// Types in the Address and the Search field, each key let go before the next, comparing every
/// frame with a whole one; the most of the window, in percent, one draws. With `hosted` the lists
/// under the fields show on popups, and a letter draws its field alone.
fn typing(mut ctx: Ctx, pct: u32, hosted: bool) -> i32 {
    use repriseapp::{Frame, FrameCheck};
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("deep")).expect("a folder");
    for i in 0..30 {
        std::fs::write(dir.path().join(format!("Report {i} gj.txt")), "x").expect("write");
    }
    ctx.theme = ctx.theme.with_text_size(pct);
    ctx.size = (900, 600);
    let key = |sym: u32, shift: bool, utf8: Option<&str>| repriseapp::KeyInput {
        sym,
        utf8: utf8.map(str::to_string),
        mods: repriseapp::Mods {
            shift,
            ..Default::default()
        },
        edit: reprisekit::textedit::key_for(sym, false, shift, utf8),
    };
    let mut most = 0;
    for (field, scale) in [
        (Focus::Address, 1),
        (Focus::Search, 1),
        (Focus::Address, 2),
        (Focus::Search, 2),
    ] {
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.focus = field;
        let complete = ex.address.combo.complete.as_mut();
        complete.expect("a completion").list.hosted = hosted;
        ex.terms.list.hosted = hosted;
        let mut app = window(ex);
        let _ = app.event(MAIN, Event::Resized, &mut ctx);
        let _ = app.event(MAIN, Event::Focus(true), &mut ctx);
        let target = reprisekit::raster::Target::plain(scale);
        let mut frames = FrameCheck::new(&mut app, MAIN, target, &mut ctx);
        let letters = |s: &str| -> Vec<_> {
            (s.chars())
                .map(|c| key(c as u32, false, Some(&c.to_string())))
                .collect()
        };
        let (shift_left, back) = (
            key(keysym::LEFT, true, None),
            key(keysym::BACKSPACE, false, None),
        );
        let mut keys = letters("tmp gj");
        keys.extend([shift_left.clone(), shift_left, back.clone()]);
        keys.push(key(keysym::HOME, false, None));
        if field == Focus::Address {
            // The list of the folder's own folders opens over the files, shortens and closes.
            let all = [key(keysym::HOME, false, None), key(keysym::END, true, None)];
            let typed = letters(&format!("{}/", dir.path().display()));
            for k in all.into_iter().chain(typed) {
                frames.event(&mut app, Event::Key(k), &mut ctx);
            }
            let open = |app: &Lazy| {
                let ex = app.inner.as_ref().expect("the window");
                (ex.address.combo.complete.as_ref()).is_some_and(|pc| pc.is_open())
            };
            let late = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !open(&app) {
                assert!(std::time::Instant::now() < late, "no list");
                std::thread::sleep(std::time::Duration::from_millis(2));
                frames.event(&mut app, Event::Wake, &mut ctx);
            }
            frames.event(&mut app, Event::KeyUp(back.clone()), &mut ctx);
            keys = letters("dex");
            keys.extend([back.clone(), back.clone(), back.clone(), back]);
        }
        // A slow frame can outlast the pause after which the folder narrows to the text.
        let restart_pause = |app: &mut Lazy| {
            app.inner.as_mut().expect("the window").narrow = Default::default();
        };
        for (n, k) in keys.into_iter().enumerate() {
            let what = format!("{field:?}, {k:?}");
            restart_pause(&mut app);
            match frames.event(&mut app, Event::Key(k.clone()), &mut ctx) {
                Frame::Parts(areas, _) => {
                    if hosted {
                        let ex = app.inner.as_ref().expect("the window");
                        let rect = match field {
                            Focus::Address => ex.address_layout(&ctx).map(|l| l.field),
                            _ => ex.search_rect(&ctx),
                        };
                        assert_eq!(areas, [rect.expect("the field")], "{what}");
                    }
                    let px: i32 = areas.iter().map(|r| r.width * r.height).sum();
                    most = most.max(px * 100 / (ctx.size.0 * ctx.size.1));
                }
                other => assert!(n == 0, "{what}: {other:?}"),
            }
            restart_pause(&mut app);
            let up = frames.event(&mut app, Event::KeyUp(k), &mut ctx);
            assert_eq!(up, Frame::None, "{what}");
        }
    }
    most
}

#[test]
fn typing_in_a_field_draws_the_field_as_a_whole_frame_does() {
    use reprisekit::glass::Style;
    for (ctx, pct) in [
        (plain(Interface::Classic), 100),
        (plain(Interface::Blue), 200),
        (glass_in(Style::Glass, false), 100),
        (glass_in(Style::Onyx, true), 200),
    ] {
        let most = typing(ctx, pct, false);
        assert!(most < 50, "{most}% of the window");
    }
}

#[test]
fn typing_with_the_list_on_a_popup_draws_the_field_alone() {
    typing(plain(Interface::Classic), 100, true);
    typing(glass_in(reprisekit::glass::Style::Glass, false), 200, true);
}

/// The wheel, a hover between two of its turns and a drag of the bar's thumb, each frame compared
/// with a whole one ([`repriseapp::FrameCheck`]). The frames that moved what they keep.
fn scroll_through(
    ctx: &mut Ctx,
    mode: reprisekit::controls::shellview::Mode,
    tasks: bool,
    target: reprisekit::raster::Target,
) -> usize {
    use repriseapp::{Frame, FrameCheck, PointerInput};
    use reprisekit::controls::shellview::Mode;
    let dir = tempfile::tempdir().expect("a temp dir");
    for i in 0..150 {
        std::fs::write(dir.path().join(format!("Report {i} gj.txt")), "x").expect("write");
    }
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    ex.settings.folders = !tasks;
    assert_eq!(ex.layout(ctx).tasks.is_some(), tasks);
    ex.sv.set_mode(mode);
    let mut app = window(ex);
    let _ = app.event(MAIN, Event::Resized, ctx);
    let _ = app.event(MAIN, Event::Focus(true), ctx);
    let lay_of = |app: &Lazy, ctx: &Ctx| {
        let ex = app.inner.as_ref().expect("the window");
        ex.view_layout(ex.layout(ctx).view, ctx)
    };
    let sl = lay_of(&app, ctx);
    let (x, y) = (sl.body.x + 60, sl.body.y + 90);
    let point = |p| Event::Pointer(p);
    let turn = |notches: i32| {
        let (v120, rows) = ((0, 120 * notches), 3 * notches);
        let (lines, mods) = ((0, rows), Default::default());
        let wheel = PointerInput::Wheel {
            x,
            y,
            v120,
            lines,
            mods,
        };
        (point(wheel), point(PointerInput::Scroll { x, y, rows }))
    };
    let mut frames = FrameCheck::new(&mut app, MAIN, target, ctx);
    let mut moved = 0;
    let mut show = |app: &mut Lazy, before: &[Event], ev: Event, ctx: &mut Ctx| {
        for ev in before {
            frames.hear(app, ev.clone(), ctx);
        }
        moved += usize::from(matches!(frames.event(app, ev, ctx), Frame::Scrolled(..)));
    };
    show(&mut app, &[], point(PointerInput::Motion { x, y }), ctx);
    for notches in [1, 1, 2, -1] {
        let (wheel, scroll) = turn(notches);
        show(&mut app, &[wheel], scroll, ctx);
    }
    let ((wheel, scroll), (again, back)) = (turn(1), turn(-2));
    let hover = point(PointerInput::Motion {
        x: x + 9,
        y: y + 40,
    });
    show(&mut app, &[wheel, scroll, hover, again], back, ctx);
    let (wheel, home) = turn(-2);
    show(&mut app, &[wheel], home, ctx);

    let sl = lay_of(&app, ctx);
    let (bar, along) = match mode {
        Mode::List => (sl.hscroll.expect("the columns overflow"), (1, 0)),
        _ => (sl.vscroll.expect("the rows overflow"), (0, 1)),
    };
    let (bx, by) = (
        bar.x + bar.width.min(bar.height) / 2,
        bar.y + bar.width.min(bar.height) / 2,
    );
    // Past the arrow, on the thumb's first px.
    let at = |n: i32| (bx + along.0 * n, by + along.1 * n);
    let (gx, gy) = at(16);
    let press = PointerInput::Press {
        x: gx,
        y: gy,
        button: repriseapp::BTN_LEFT,
        time: 0,
        mods: Default::default(),
    };
    show(
        &mut app,
        &[],
        point(PointerInput::Motion { x: gx, y: gy }),
        ctx,
    );
    show(&mut app, &[], point(press), ctx);
    for n in [17, 19, 22, 60, 20] {
        let (x, y) = at(n);
        show(&mut app, &[], point(PointerInput::Motion { x, y }), ctx);
    }
    moved
}

#[test]
fn a_scrolled_view_moves_its_rows_and_draws_the_rest_as_a_whole_frame_does() {
    use reprisekit::controls::shellview::Mode;
    use reprisekit::glass::Style;
    use reprisekit::raster::{Order, Subpixel, Target, Turn};
    // The task pane, or the folders in its place, stands beside the view.
    for (look, mut ctx, tasks) in [
        ("Classic", plain(Interface::Classic), false),
        ("Blue", plain(Interface::Blue), true),
        ("Glass", glass_in(Style::Glass, false), false),
        ("Onyx", glass_in(Style::Onyx, true), false),
    ] {
        ctx.size = (620, 430);
        for mode in [Mode::Details, Mode::List, Mode::Icons] {
            // 1.25 and 2 draw as 1.5 does.
            for fraction in [1.0, 1.5] {
                let target = Target::client(Subpixel::Rgb, Order::Rgb, Turn::Normal, fraction);
                let moved = scroll_through(&mut ctx, mode, tasks, target);
                assert!(moved >= 6, "{look}, {mode:?} at {fraction}: {moved} frames");
            }
        }
    }
}

#[test]
fn a_scroll_asks_for_the_thumbnails_of_what_came_near() {
    use repriseapp::PointerInput;
    let dir = tempfile::tempdir().expect("a temp dir");
    for i in 0..90 {
        std::fs::write(dir.path().join(format!("{i}.png")), "x").expect("write");
    }
    let mut ctx = glass_in(reprisekit::glass::Style::Glass, false);
    ctx.size = (620, 430);
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv
        .set_mode(reprisekit::controls::shellview::Mode::Thumbnails);
    let mut app = window(ex);
    let _ = app.event(MAIN, Event::Focus(true), &mut ctx);
    let view = app.inner.as_ref().expect("the window").layout(&ctx).view;
    let (x, y) = (view.x + 60, view.y + 60);
    let mut c = reprisekit::raster::Canvas::new(620, 430);
    app.draw(MAIN, &mut c, &ctx);
    let far = dir.path().join("50.png");
    let asked = |app: &Lazy, path: &std::path::Path| {
        let ex = app.inner.as_ref().expect("the window");
        ex.thumbs.asked(path, 1)
    };
    assert!(!asked(&app, &far));
    for _ in 0..12 {
        let scroll = PointerInput::Scroll { x, y, rows: 3 };
        let _ = app.event(MAIN, Event::Pointer(scroll), &mut ctx);
    }
    c.with_clip(Rect::new(0, 0, 1, 1), |c| app.draw(MAIN, c, &ctx));
    assert!(asked(&app, &far), "a frame for part of the window asks");
}

#[test]
fn a_shift_press_selects_from_the_caret_in_the_search_and_the_address() {
    for i in [Interface::Classic, Interface::Glass] {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(i);
        ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
        let (_dir, mut ex) = in_folder(&mut ctx);
        let press = |ex: &mut Explorer, x, y, shift, ctx: &mut Ctx| {
            let mods = repriseapp::Mods {
                shift,
                ..Default::default()
            };
            let press = PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                time: 0,
                mods,
            };
            ex.pointer(press, ctx);
        };
        ex.run(Command::SearchFocus, &mut ctx);
        ex.navrow.search.edit.paste("mouse", &[]);
        let f = match ex.shell_layout(&ctx) {
            Some(sl) => sl.navrow().search,
            None => window::search_field(&ex, &ctx).expect("the toolbar's search field"),
        };
        let y = f.y + f.height / 2;
        press(&mut ex, f.x + 1, y, false, &mut ctx);
        assert_eq!(ex.navrow.search.edit.selected_text(), "", "{i:?}");
        press(&mut ex, f.x + f.width / 2, y, true, &mut ctx);
        assert_eq!(ex.navrow.search.edit.selected_text(), "mouse", "{i:?}");

        ex.run(Command::AddressFocus, &mut ctx);
        ex.address.set_place("/tmp", None);
        let al = match ex.shell_layout(&ctx) {
            Some(sl) => reprisekit::controls::addressbar::field_layout(
                &ex.address,
                sl.address,
                &ctx.theme.controls(),
            ),
            None => ex.address_layout(&ctx).expect("the Address bar"),
        };
        let t = al.combo.text;
        let y = t.y + t.height / 2;
        let picked = |ex: &Explorer| {
            let edit = ex.address.combo.edit.as_ref().expect("the address edits");
            edit.selected_text().to_string()
        };
        press(&mut ex, t.x + 1, y, false, &mut ctx);
        assert_eq!(picked(&ex), "", "{i:?}");
        press(&mut ex, t.right() - 2, y, true, &mut ctx);
        assert_eq!(picked(&ex), "/tmp", "{i:?}");
    }
}
