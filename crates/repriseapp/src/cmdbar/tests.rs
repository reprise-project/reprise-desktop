use super::*;
use crate::Mods;
use reprisekit::access::accesskit;
use reprisekit::interface::Interface;
use reprisekit::interfaces::theme_for;
use reprisekit::textedit::EditKey;

fn bar() -> Bar {
    let mut b = Bar::default();
    b.set(vec![
        ("&Back".into(), 10, false),
        ("&Refresh".into(), 11, true),
        ("Open in &Explorer".into(), 12, true),
        ("&Clean Up...".into(), 13, true),
    ]);
    b
}

fn laid(b: &Bar, w: i32) -> Layout {
    let forms = theme_for(Interface::Glass);
    let text = TextRenderer::load(&forms.fonts);
    b.layout(Rect::new(0, 0, w, height(&forms)), &forms, &text)
}

fn centre(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

fn press(x: i32, y: i32) -> PointerInput {
    PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    }
}

fn release(x: i32, y: i32) -> PointerInput {
    PointerInput::Release {
        x,
        y,
        button: BTN_LEFT,
        mods: Mods::default(),
    }
}

fn key(sym: u32) -> KeyInput {
    KeyInput {
        sym,
        utf8: None,
        mods: Mods::default(),
        edit: None,
    }
}

fn alt(ch: char) -> KeyInput {
    KeyInput {
        sym: ch as u32,
        utf8: Some(ch.to_string()),
        mods: Mods {
            alt: true,
            ..Mods::default()
        },
        edit: Some(EditKey::Insert(ch.to_string())),
    }
}

#[test]
fn only_glass_draws_a_command_bar() {
    assert!(shown(&theme_for(Interface::Glass)));
    assert!(!shown(&theme_for(Interface::Blue)));
    assert!(!shown(&theme_for(Interface::Classic)));
}

#[test]
fn under_glass_the_menu_bar_shows_while_active_or_kept() {
    let mut menus = menubar::Bar::new(vec![("&File", vec![MenuItem::item("&Open")])]);
    let (glass, blue) = (theme_for(Interface::Glass), theme_for(Interface::Blue));
    assert!(!menu_shown(&glass, &menus, false), "hidden at rest");
    assert!(menu_shown(&glass, &menus, true), "kept shown");
    assert!(menu_shown(&blue, &menus, false), "Blue always shows it");
    assert!(menu_shown(&theme_for(Interface::Classic), &menus, false));
    menus.active = Some(0);
    assert!(menu_shown(&glass, &menus, false), "Alt shows it");
}

#[test]
fn labels_draw_without_their_access_marks() {
    let b = bar();
    let labels: Vec<&str> = b.bar.left.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        labels,
        ["Back", "Refresh", "Open in Explorer", "Clean Up..."]
    );
}

#[test]
fn a_command_runs_on_its_release_over_it_and_not_off_it() {
    let mut b = bar();
    let l = laid(&b, 600);
    let (x, y) = centre(l.items[1].main);
    assert_eq!(b.pointer(&press(x, y), &l), Out::Redraw);
    assert_eq!(b.bar.pressed, Some(Hit::Item(1)), "held");
    assert_eq!(b.pointer(&release(x, y), &l), Out::Run(11));
    assert_eq!(b.bar.pressed, None);
    b.pointer(&press(x, y), &l);
    let (ox, oy) = centre(l.items[2].main);
    assert_eq!(
        b.pointer(&release(ox, oy), &l),
        Out::Redraw,
        "let go off it"
    );
    let (gx, gy) = centre(l.items[0].main);
    assert_eq!(b.pointer(&press(gx, gy), &l), Out::None, "a greyed command");
}

#[test]
fn a_menu_command_and_a_split_drop_ask_for_their_menu_on_the_press() {
    let mut b = Bar::default();
    b.set_items(vec![
        ("&File".into(), Item::new("", 20).drop(Drop::Menu)),
        ("&Print".into(), Item::new("", 21).drop(Drop::Split)),
    ]);
    let l = laid(&b, 600);
    let file = l.items[0].main;
    let (x, y) = centre(file);
    assert_eq!(b.pointer(&press(x, y), &l), Out::Menu(20, file));
    assert_eq!(
        b.pointer(&release(x, y), &l),
        Out::None,
        "the menu has the release"
    );
    assert_eq!(
        b.bar.pressed,
        Some(Hit::Item(0)),
        "held while its menu is open"
    );
    b.menu_closed();
    assert_eq!(b.bar.pressed, None);
    let drop = l.items[1].drop.expect("a split drop");
    let (x, y) = centre(drop);
    assert_eq!(b.pointer(&press(x, y), &l), Out::Menu(21, drop));
    assert_eq!(b.bar.pressed, Some(Hit::ItemDrop(1)));
    b.menu_closed();
    let (x, y) = centre(l.items[1].main);
    b.pointer(&press(x, y), &l);
    assert_eq!(
        b.pointer(&release(x, y), &l),
        Out::Run(21),
        "Print's label runs it"
    );
    b.take_focus(&l, false);
    assert_eq!(b.key(&key(keysym::DOWN), &l), Some(Out::Menu(20, file)));
}

#[test]
fn the_pointer_lights_the_command_under_it() {
    let mut b = bar();
    let l = laid(&b, 600);
    let (x, y) = centre(l.items[3].main);
    assert_eq!(b.pointer(&PointerInput::Motion { x, y }, &l), Out::Redraw);
    assert_eq!(b.bar.hot, Some(Hit::Item(3)));
    assert_eq!(b.pointer(&PointerInput::Motion { x, y }, &l), Out::None);
    b.pointer(&PointerInput::Leave, &l);
    assert_eq!(b.bar.hot, None);
}

#[test]
fn the_keyboard_walks_the_live_commands_and_runs_one() {
    let mut b = bar();
    let l = laid(&b, 600);
    assert_eq!(b.key(&key(keysym::RIGHT), &l), None, "not focused");
    assert!(b.take_focus(&l, false));
    assert_eq!(
        b.bar.focus,
        Some(Hit::Item(1)),
        "the greyed Back is no stop"
    );
    b.key(&key(keysym::RIGHT), &l);
    b.key(&key(keysym::RIGHT), &l);
    assert_eq!(b.bar.focus, Some(Hit::Item(3)));
    b.key(&key(keysym::HOME), &l);
    assert_eq!(b.key(&key(keysym::RETURN), &l), Some(Out::Run(11)));
    assert_eq!(b.key(&key(keysym::TAB), &l), None, "Tab is the program's");
    b.key(&key(keysym::ESCAPE), &l);
    assert!(!b.focused());
}

#[test]
fn alt_and_a_marked_letter_runs_a_live_command() {
    let b = bar();
    assert_eq!(b.access_key(&alt('e')), Some(12));
    assert_eq!(b.access_key(&alt('C')), Some(13));
    assert_eq!(b.access_key(&alt('b')), None, "Back is greyed");
    assert_eq!(b.access_key(&key('r' as u32)), None, "no Alt");
}

#[test]
fn commands_past_the_bar_fold_into_more_and_its_menu_runs_them() {
    let mut b = bar();
    let l = laid(&b, 200);
    let more = l.more.expect("»");
    let folded = b.folded(&l);
    assert!(!folded.is_empty());
    assert_eq!(
        folded.last().map(|(_, id)| *id),
        Some(Some(13)),
        "the last command folds first"
    );
    let (x, y) = centre(more);
    assert_eq!(b.pointer(&press(x, y), &l), Out::More(more));
    assert_eq!(
        b.bar.pressed,
        Some(Hit::More),
        "held while its menu is open"
    );
    b.menu_closed();
    assert_eq!(b.bar.pressed, None);
    let ids: Vec<u32> = (b.bar.left.iter()).map(|i| i.command).collect();
    assert_eq!(b.access_key(&alt('c')), Some(ids[3]), "folded, still Alt+C");
}

#[test]
fn a_folded_command_keeps_its_shield_in_the_more_menu() {
    let mut b = bar();
    b.bar.left[3].shield = true;
    let folded = b.folded(&laid(&b, 200));
    let shields: Vec<bool> = (folded.iter())
        .map(|(row, _)| matches!(row, MenuItem::Entry { shield: true, .. }))
        .collect();
    assert_eq!(shields.last(), Some(&true), "{shields:?}");
    assert!(!shields[..shields.len() - 1].contains(&true));
}

/// The menu takes the pointer while open, so the window's leave on the way into it never reaches
/// the bar.
#[test]
fn a_closed_menu_leaves_its_button_unlit_until_the_pointer_comes_back() {
    let mut b = bar();
    let l = laid(&b, 200);
    let (x, y) = centre(l.more.expect("»"));
    b.pointer(&PointerInput::Motion { x, y }, &l);
    b.pointer(&press(x, y), &l);
    assert_eq!(b.bar.hot, Some(Hit::More));
    b.menu_closed();
    assert_eq!(b.bar.hot, None, "» is unlit once its menu closes");
    assert_eq!(b.pointer(&PointerInput::Motion { x, y }, &l), Out::Redraw);
    assert_eq!(
        b.bar.hot,
        Some(Hit::More),
        "the pointer over » lights it again"
    );
}

#[test]
fn the_focused_command_is_the_screen_readers_focus() {
    let mut b = bar();
    let l = laid(&b, 600);
    let mut tree = Tree::window("Disk Usage", (600, 100));
    let root = reprisekit::access::ROOT;
    assert_eq!(b.access(&l, &mut tree, root), None);
    b.take_focus(&l, false);
    let mut tree = Tree::window("Disk Usage", (600, 100));
    let focus = b.access(&l, &mut tree, root).expect("a focus");
    let refresh = tree.find(accesskit::Role::Button, "Refresh");
    assert_eq!(Some(focus), refresh);
}

#[test]
fn alt_and_a_menu_command_s_letter_opens_its_menu() {
    let mut b = Bar::default();
    b.set_items(vec![
        ("&Organize".into(), Item::new("", 0).drop(Drop::Menu)),
        ("&Add".into(), Item::new("", 1)),
    ]);
    let l = laid(&b, 600);
    assert_eq!(
        b.access_out(&alt('o'), &l),
        Some(Out::Menu(0, l.items[0].main))
    );
    assert_eq!(b.access_out(&alt('a'), &l), Some(Out::Run(1)));
    assert_eq!(
        b.window_key(&alt('o'), &l),
        Some(Out::Menu(0, l.items[0].main))
    );
}

fn labels(rows: Vec<MenuRow<u32>>) -> Vec<String> {
    (rows.into_iter())
        .map(|(item, _)| match item {
            MenuItem::Entry { label, .. } => label,
            _ => "-".into(),
        })
        .collect()
}

fn entries(labels: &[&str]) -> Vec<MenuRow<u32>> {
    (labels.iter())
        .map(|&l| match l {
            "-" => (MenuItem::Separator, None),
            l => (MenuItem::item(l), Some(0)),
        })
        .collect()
}

#[test]
fn the_more_menu_runs_command_rows_on_and_sets_each_menu_apart() {
    let row = |l: &str| Fold::Row(entries(&[l]).remove(0));
    let rows = more_menu([row("Print"), row("Edit")], Vec::new());
    assert_eq!(labels(rows), ["Print", "Edit"]);
    let parts = [
        Fold::Menu(entries(&["Open", "-"])),
        Fold::Menu(Vec::new()),
        row("Print"),
        Fold::Menu(entries(&["-", "Zoom In", "Zoom Out"])),
    ];
    let rows = more_menu(parts, entries(&["Exit"]));
    assert_eq!(
        labels(rows),
        [
            "Open", "-", "Print", "-", "Zoom In", "Zoom Out", "-", "Exit"
        ]
    );
}
