use super::super::context::{Cmd, Menu, Row};
use super::*;
use crate::controls::menu::MenuItem;
use crate::textedit::keysym;

fn labels(d: &FileDlg, level: usize) -> Vec<String> {
    (levels(d)[level].items.iter())
        .map(|it| match it {
            crate::controls::menu::MenuItem::Entry { label, enabled, .. } => {
                format!("{label}{}", ["", " (greyed)"][usize::from(!enabled)])
            }
            _ => "-".into(),
        })
        .collect()
}

fn menu_key(d: &mut FileDlg, key: form::Key) -> Event {
    d.key(R, key, None, Mods::default())
}

#[test]
fn a_right_press_on_an_entry_selects_it_and_opens_its_menu() {
    let mut d = multi(DlgMode::Open, true);
    d.click(R, entry_hit(1), Mods::default());
    d.click(R, entry_hit(2), CTRL);
    assert!(matches!(d.right_click(&text(), 11, R, entry_hit(2), (300, 120)), Event::Redraw));
    assert_eq!(d.selected().len(), 2, "a press on the selection keeps it");
    assert_eq!(labels(&d, 0), ["Select", "-", "Delete", "Rename (greyed)"]);
    assert!(matches!(d.right_click(&text(), 11, R, entry_hit(3), (300, 140)), Event::Redraw));
    assert_eq!(d.file_name(), "c.txt", "a press beside it selects the entry alone");
    assert_eq!(labels(&d, 0), ["Select", "-", "Delete", "Rename"]);
    match menu_key(&mut d, form::Key::Enter) {
        Event::Accept(names) => assert_eq!(names, ["c.txt"], "Enter takes the bold Select"),
        other => panic!("Select accepts the file, got {other:?}"),
    }
    assert!(d.context.is_none());
    d.right_click(&text(), 11, R, entry_hit(0), (300, 100));
    assert!(
        matches!(menu_key(&mut d, form::Key::Char('s')), Event::NeedListing(900)),
        "Select opens a folder"
    );
    d.right_click(&text(), 11, R, entry_hit(1), (300, 100));
    assert!(matches!(menu_key(&mut d, form::Key::Char('m')), Event::Redraw));
    assert!(d.shell.edit.is_some(), "Rename opens the box");
}

#[test]
fn a_lone_folder_offers_pin_or_unpin() {
    let mut d = multi(DlgMode::Open, true);
    d.right_click(&text(), 11, R, entry_hit(0), (300, 100));
    assert_eq!(labels(&d, 0), ["Select", "-", "Pin to Places", "-", "Delete", "Rename"]);
    match menu_key(&mut d, form::Key::Char('i')) {
        Event::PinEntry { name, pin } => assert_eq!((name.as_str(), pin), ("sub", true)),
        other => panic!("Pin to Places pins the folder, got {other:?}"),
    }
    d.set_pinned_entries(vec!["sub".into()]);
    d.right_click(&text(), 11, R, entry_hit(0), (300, 100));
    assert_eq!(labels(&d, 0)[2], "Unpin from Places");
    assert!(matches!(menu_key(&mut d, form::Key::Char('i')), Event::PinEntry { pin: false, .. }));
    d.right_click(&text(), 11, R, entry_hit(1), (300, 100));
    assert_eq!(labels(&d, 0), ["Select", "-", "Delete", "Rename"], "a file");
}

/// Three built-in tiles, then two pinned folders, the second missing.
fn pinned_dialog() -> FileDlg {
    let mut d = multi(DlgMode::Open, false);
    let tile = |label: &str, enabled, pinned| Place {
        label: label.into(),
        enabled,
        pinned,
        ..Place::default()
    };
    d.set_places(
        vec![
            tile("Home", true, false),
            tile("Desktop", true, false),
            tile("Computer", true, false),
            tile("Work", true, true),
            tile("Stick", false, true),
        ],
        vec![],
    );
    d
}

#[test]
fn a_pinned_tile_opens_unpins_and_moves() {
    let mut d = pinned_dialog();
    let tile = |i| Some(Hit::Places(i));
    d.right_click(&text(), 11, R, tile(1), (20, 100));
    assert!(d.context.is_none(), "a built-in tile has no menu");
    d.right_click(&text(), 11, R, tile(3), (20, 300));
    assert_eq!(
        labels(&d, 0),
        ["Open", "-", "Unpin from Places", "-", "Move Up (greyed)", "Move Down"]
    );
    assert!(matches!(
        menu_key(&mut d, form::Key::Char('d')),
        Event::ShiftPlace { tile: 3, up: false }
    ));
    d.right_click(&text(), 11, R, tile(4), (20, 300));
    assert_eq!(
        labels(&d, 0),
        ["Open (greyed)", "-", "Unpin from Places", "-", "Move Up", "Move Down (greyed)"],
        "a missing folder can still be unpinned"
    );
    assert!(matches!(menu_key(&mut d, form::Key::Char('i')), Event::UnpinPlace(4)));
    d.right_click(&text(), 11, R, tile(3), (20, 300));
    assert!(matches!(menu_key(&mut d, form::Key::Enter), Event::NeedPlace(3)));
    assert_eq!(d.places.selected, Some(3));
}

#[test]
fn pinned_tiles_never_grow_the_dialog() {
    let mut d = multi(DlgMode::Open, false);
    let built_in = Place { label: "Home".into(), enabled: true, ..Place::default() };
    d.set_places(vec![built_in.clone(); 6], vec![]);
    let min = d.min_client();
    let pinned = Place { pinned: true, ..built_in };
    let mut many = vec![d.places()[0].clone(); 6];
    many.extend(vec![pinned; 10]);
    d.set_places(many, vec![]);
    assert_eq!(d.min_client(), min);
    let cm = ControlMetrics::CLASSIC;
    let bar = d.places_rect(R, &cm);
    let wheel = Some(Hit::Places(0));
    assert!(matches!(d.wheel(&text(), 11, R, wheel, WHEEL_ROWS), Event::Redraw));
    assert_eq!(d.places.top, 1, "a notch scrolls a tile");
    d.places.selected = Some(1);
    d.focus = Focus::Places;
    for _ in 0..14 {
        d.key(R, form::Key::Down, None, Mods::default());
    }
    assert_eq!(d.places.keyed(), Some(15));
    let shown = (bar.height / cm.places.tile) as usize;
    assert_eq!(d.places.top, 16 - shown, "the keyboard brings the last tile into view");
}

#[test]
fn the_background_menu_switches_the_view_refreshes_and_makes_a_folder() {
    let text = text();
    let mut d = multi(DlgMode::Open, false);
    d.right_click(&text, 11, R, Some(Hit::Shell(shellview::Hit::Background)), (200, 100));
    assert!(d.selected().is_empty());
    assert_eq!(labels(&d, 0), ["View", "-", "Refresh", "-", "New"]);
    let (x, y) = row_at(&d, 0, 0);
    assert_eq!(d.hit(&text, 11, R, x, y), Some(Hit::Menu { level: 0, row: Some(0) }));
    assert!(matches!(d.motion(&text, 11, R, x, y), Event::Redraw));
    let mut p = Popped { dlg: &mut d };
    let due = p.due().expect("View waits for the pointer to rest");
    assert!(p.settle(due), "resting on View opens it");
    assert_eq!(
        labels(&d, 1),
        [
            "Large Thumbnails",
            "Thumbnails",
            "Tiles",
            "Icons",
            "List",
            "Details",
            "-",
            "Hidden Items"
        ]
    );
    let [root, sub] = levels(&d) else { panic!("two levels") };
    assert!(sub.rect().x >= root.rect().right() - 6, "the submenu opens beside its row");
    let (x, y) = row_at(&d, 1, 5);
    let details = d.hit(&text, 11, R, x, y);
    assert!(matches!(d.click(R, details, Mods::default()), Event::Redraw));
    assert_eq!(d.shell.mode, Mode::Details);
    assert!(d.context.is_none());

    d.right_click(&text, 11, R, Some(Hit::Shell(shellview::Hit::Background)), (400, 300));
    assert!(matches!(menu_key(&mut d, form::Key::Char('e')), Event::Refresh));
    d.right_click(&text, 11, R, Some(Hit::Shell(shellview::Hit::Background)), (400, 300));
    assert!(matches!(menu_key(&mut d, form::Key::Char('w')), Event::Redraw), "New opens");
    assert!(
        matches!(menu_key(&mut d, form::Key::Enter), Event::CreateFolder(_)),
        "its Folder is lit"
    );

    d.right_click(&text, 11, R, Some(Hit::Shell(shellview::Hit::Background)), (400, 300));
    assert!(matches!(d.click(R, Some(Hit::Places(0)), Mods::default()), Event::Redraw));
    assert!(d.context.is_none(), "a press elsewhere closes it and does nothing else");
    assert!(d.places.selected.is_none());
}

#[test]
fn a_letter_two_rows_share_lights_the_next_and_enter_picks_it() {
    let mut d = multi(DlgMode::Open, false);
    let was = d.shell.mode;
    d.right_click(&text(), 11, R, Some(Hit::Shell(shellview::Hit::Background)), (400, 300));
    assert!(matches!(menu_key(&mut d, form::Key::Char('v')), Event::Redraw));
    assert_eq!(lit(&d)[1], Some(0), "Large Thumbnails lit");
    menu_key(&mut d, form::Key::Char('t'));
    assert_eq!(lit(&d)[1], Some(1), "Thumbnails lit");
    assert!(matches!(menu_key(&mut d, form::Key::Char('t')), Event::Redraw));
    assert_eq!(d.shell.mode, was, "T alone picks nothing");
    assert_eq!(lit(&d)[1], Some(2), "Tiles lit");
    menu_key(&mut d, form::Key::Enter);
    assert_eq!(d.shell.mode, Mode::Tiles);
    assert!(d.context.is_none());
}

#[test]
fn hidden_items_and_ctrl_h_toggle_hidden_entries_and_ask_for_a_relist() {
    let mut d = multi(DlgMode::Open, false);
    assert!(!d.show_hidden());
    let checked = |d: &FileDlg| {
        matches!(
            levels(d)[1].items.last(),
            Some(crate::controls::menu::MenuItem::Entry { checked: true, .. })
        )
    };
    d.right_click(&text(), 11, R, Some(Hit::Shell(shellview::Hit::Background)), (400, 300));
    menu_key(&mut d, form::Key::Char('v'));
    assert!(!checked(&d), "Hidden Items starts unticked");
    assert!(matches!(menu_key(&mut d, form::Key::Char('m')), Event::Refresh));
    assert!(d.show_hidden());
    assert!(d.remembered().hidden, "the next dialog opens with it");
    d.right_click(&text(), 11, R, Some(Hit::Shell(shellview::Hit::Background)), (400, 300));
    menu_key(&mut d, form::Key::Char('v'));
    assert!(checked(&d), "and is ticked once on");
    menu_key(&mut d, form::Key::Escape);
    menu_key(&mut d, form::Key::Escape);

    d.focus = Focus::FileName;
    assert!(matches!(d.shortcut(R, u32::from(b'h'), true, false, false), Some(Event::Refresh)));
    assert!(!d.show_hidden(), "Ctrl+H turns it off from any part");
}

#[test]
fn shift_f10_opens_the_menu_from_the_keyboard_and_the_arrows_walk_it() {
    let mut d = multi(DlgMode::Open, false);
    d.focus = Focus::Shell;
    d.click(R, entry_hit(2), Mods::default());
    assert!(matches!(d.shortcut(R, keysym::F10, false, true, false), Some(Event::Redraw)));
    let c = d.context.clone().unwrap();
    let cm = d.drawn.controls.get();
    let cell = d.shell_layout(R, &cm).cells[2];
    assert_eq!(c.at, (cell.x + 8, cell.bottom()), "under the focused entry");
    assert!(c.chain.keys);
    assert_eq!(lit(&d), [Some(0)], "Select is lit");
    menu_key(&mut d, form::Key::Down);
    menu_key(&mut d, form::Key::Down);
    assert_eq!(lit(&d), [Some(3)], "past the separator to Rename");
    assert!(matches!(menu_key(&mut d, form::Key::Escape), Event::Redraw));
    assert!(d.context.is_none());

    d.shell.selection.clear();
    d.shortcut(R, keysym::MENU, false, false, false);
    let lay = d.shell_layout(R, &cm);
    assert_eq!(d.context.as_ref().unwrap().at, (lay.body.x + 8, lay.body.y + 8));
    menu_key(&mut d, form::Key::Right);
    assert_eq!(lit(&d), [Some(0), Some(0)], "Right opens View");
    menu_key(&mut d, form::Key::Escape);
    assert_eq!(lit(&d), [Some(0)], "Escape closes the submenu first");
    menu_key(&mut d, form::Key::Escape);
    assert!(d.context.is_none());

    d.focus = Focus::FileName;
    assert!(
        d.shortcut(R, keysym::MENU, false, false, false).is_none(),
        "File name's is the edit menu"
    );
}

#[test]
fn a_hosted_menu_and_its_submenu_open_where_the_dialog_shows_them() {
    let text = Rc::new(text());
    let mut d = multi(DlgMode::Open, false);
    d.right_click(&text, 11, R, Some(Hit::Shell(shellview::Hit::Background)), (400, 300));
    d.key(R, form::Key::Down, None, Mods::default());
    d.key(R, form::Key::Right, None, Mods::default());
    let mut p = Popped { dlg: &mut d };
    let spots = p.spots();
    assert_eq!(spots.len(), 2);
    assert_eq!(spots[0].anchor, Anchor::Point(400, 300));
    assert!(matches!(spots[1].anchor, Anchor::Beside { .. }));
    p.host();
    p.place(0, (10, 20));
    p.place(1, (200, 20));
    assert_eq!([0, 1].map(|i| p.spots()[i].rect.x), [10, 200]);
    p.dismiss();
    assert!(d.context.is_none());
}

#[test]
fn the_menus_and_the_rename_box_are_drawn_as_pinned() {
    crate::pins::fonts();
    let text = Rc::new(text());
    let theme = Theme { access_keys: true, ..Theme::default() };
    let mut got = Vec::new();
    for s in [1, 2] {
        let shot = |d: &mut FileDlg| {
            let mut c = Canvas::with_scale(CLIENT.0 as u32, CLIENT.1 as u32, s);
            d.draw(&mut c, &text, &classic_paint(&theme.colors, 1), R, 11);
            draw_popup(d, &mut c, &text, &theme);
            c
        };
        let mut d = multi(DlgMode::Open, false);
        d.focus = Focus::Shell;
        d.click(R, entry_hit(1), Mods::default());
        d.hold_list_keys();
        d.shortcut(R, keysym::MENU, false, false, false);
        got.push((format!("item menu {s}"), fnv(&shot(&mut d))));
        d.right_click(&text, 11, R, Some(Hit::Shell(shellview::Hit::Background)), (300, 200));
        d.key(R, form::Key::Down, None, Mods::default());
        d.key(R, form::Key::Right, None, Mods::default());
        got.push((format!("view submenu {s}"), fnv(&shot(&mut d))));
        d.context = None;
        d.click(R, entry_hit(1), Mods::default());
        d.shortcut(R, keysym::F2, false, false, false);
        got.push((format!("rename box {s}"), fnv(&shot(&mut d))));
    }
    crate::pins::check("filedlg_menu", &got);
}

#[test]
fn the_boxes_over_the_dialog_are_drawn_as_pinned() {
    use crate::controls::dlgtemplate::{self, Template};
    use crate::controls::msgbox;
    use crate::theme::TextUnits;
    crate::pins::fonts();
    let text = text();
    let yes_no = [dlgtemplate::yes().to_string(), dlgtemplate::no()];
    let mut icon = Canvas::new(32, 32);
    icon.fill_rect(icon.bounds(), crate::theme::Color::rgb(0xc0, 0x40, 0x20));
    let prompt = |template, question: &str, text_h| {
        let lay = dlgtemplate::layout(
            template,
            &text,
            11,
            &dlgtemplate::Fields {
                text: question,
                icon: true,
                field: false,
                buttons: &yes_no,
                text_h,
                ..Default::default()
            },
            TextUnits::ONE,
            1,
        );
        (
            lay.size,
            dlgtemplate::form(
                &lay,
                Some(icon.clone()),
                None,
                &yes_no,
                dlgtemplate::delete_default_index(&yes_no, true),
            ),
        )
    };
    let error = msgbox::Fields {
        text: "A file name cannot contain any of the following characters:\n/".into(),
        icon: Some(icon.clone()),
        buttons: vec!["OK".into()],
        default: 0,
        ..Default::default()
    };
    let boxes = [
        (
            "erase file",
            prompt(Template::MessageBox, "Are you sure you want to delete 'a.txt'?", None),
        ),
        (
            "erase folder",
            prompt(
                Template::MessageBox,
                "Are you sure you want to remove the folder 'Reports' and all its contents?",
                Some(dlgtemplate::FOLDER_TEXT_H),
            ),
        ),
        (
            "erase several",
            prompt(Template::MultiDelete, "Are you sure you want to delete these 3 items?", None),
        ),
        (
            "error",
            (
                msgbox::client(&error, &text, 11, TextUnits::ONE),
                msgbox::form(&error, &text, 11, TextUnits::ONE),
            ),
        ),
    ];
    let cs = ColorScheme::default();
    let mut got = Vec::new();
    for s in [1, 2] {
        let p = classic_paint(&cs, s);
        for (name, ((w, h), f)) in &boxes {
            let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
            c.fill_rect(c.bounds(), cs.button_face);
            crate::controls::form::draw(&mut c, &text, &p, f, true, 11);
            got.push((format!("{name} {s}"), fnv(&c)));
        }
    }
    crate::pins::check("filedlg_box", &got);
}

pub(super) use crate::pins::fnv;

const BACKGROUND: Option<Hit> = Some(Hit::Shell(shellview::Hit::Background));

fn relist(d: &mut FileDlg, entries: Vec<shellview::Entry>) {
    d.set_listing(folder(1, None, entries));
}

/// Home, then the pinned `folders` in this order.
fn pin(d: &mut FileDlg, folders: &[Option<FolderId>]) {
    let tile = |pinned| Place { enabled: true, pinned, ..Place::default() };
    let tiles = [false].into_iter().chain(folders.iter().map(|_| true));
    let ids = [Some(10)].into_iter().chain(folders.iter().copied());
    d.set_places(tiles.map(tile).collect(), ids.collect());
}

#[test]
fn a_relist_keeps_the_menu_open_while_its_rows_do_the_same() {
    let mut d = multi(DlgMode::Open, true);
    d.right_click(&text(), 11, R, entry_hit(1), (300, 100));
    let at = d.context.as_ref().map(|c| c.at);
    let more = || vec![dir("sub"), file("0.txt"), file("a.txt"), file("b.txt")];
    relist(&mut d, more());
    assert_eq!(d.context.as_ref().map(|c| c.at), at, "a file joined");
    match menu_key(&mut d, form::Key::Char('d')) {
        Event::Delete { names, .. } => assert_eq!(names, ["a.txt"], "the file it opened on"),
        other => panic!("Delete deletes, got {other:?}"),
    }

    d.right_click(&text(), 11, R, BACKGROUND, (300, 200));
    menu_key(&mut d, form::Key::Down);
    menu_key(&mut d, form::Key::Right);
    assert_eq!(levels(&d).len(), 2);
    let open = d.context.clone();
    relist(&mut d, vec![file("a.txt")]);
    assert_eq!(d.context, open, "the background's menu and its submenu");

    pin(&mut d, &[Some(20), Some(21)]);
    d.right_click(&text(), 11, R, Some(Hit::Places(1)), (20, 100));
    let open = d.context.clone();
    assert!(open.is_some());
    pin(&mut d, &[Some(20), Some(21), Some(22)]);
    assert_eq!(d.context, open, "a folder pinned below");
}

#[test]
fn recent_items_grey_new_folder_rename_and_delete() {
    fn greyed(rows: Vec<Row>, out: &mut Vec<Cmd>) {
        for row in rows {
            match row {
                Row::Cmd(MenuItem::Entry { enabled: false, .. }, cmd) => out.push(cmd),
                Row::Sub(_, rows) => greyed(rows, out),
                _ => {}
            }
        }
    }
    let mut d = multi(DlgMode::Open, false);
    for recent in [true, false] {
        match recent {
            true => d.set_listing_by_use(folder(2, None, vec![file("a.txt")])),
            false => d.set_listing(folder(3, None, vec![file("a.txt")])),
        }
        d.focus = Focus::Shell;
        for (sym, held) in [(keysym::F2, false), (keysym::DELETE, false), ('N' as u32, true)] {
            assert!(d.select_named("a.txt"));
            let ev = d.shortcut(R, sym, held, held, false);
            assert_eq!(matches!(ev, Some(Event::None)), recent, "{sym:#x}");
            assert_eq!(d.shell.edit.take().is_some(), !recent && sym == keysym::F2);
        }
        let mut got = Vec::new();
        for of in [Menu::Entries, Menu::Background, Menu::Organize] {
            greyed(d.menu_rows(of), &mut got);
        }
        got.retain(|c| *c != Cmd::SelectAll);
        let (del, ren, new) = (Cmd::Delete, Cmd::Rename, Cmd::NewFolder);
        assert_eq!(got, if recent { vec![del, ren, new, new, del, ren] } else { vec![] });
        assert_eq!(d.toolbar.live(TOOLBAR_NEW_FOLDER), !recent);
        assert_eq!(d.chrome.bar.left.iter().all(|i| i.enabled), !recent);
    }
}

type Pins<'a> = &'a [Option<FolderId>];

#[test]
fn a_relist_closes_the_menu_of_an_entry_that_left_or_changed() {
    let mut d = multi(DlgMode::Open, true);
    d.click(R, entry_hit(1), Mods::default());
    d.click(R, entry_hit(2), CTRL);
    d.right_click(&text(), 11, R, entry_hit(2), (300, 120));
    relist(&mut d, vec![dir("sub"), file("b.txt"), file("c.txt")]);
    assert!(d.context.is_none(), "one of the two files left");

    d.right_click(&text(), 11, R, entry_hit(0), (300, 100));
    assert_eq!(labels(&d, 0)[2], "Pin to Places");
    relist(&mut d, vec![file("sub"), file("b.txt")]);
    assert!(d.context.is_none(), "a file took the folder's name");

    d.right_click(&text(), 11, R, entry_hit(0), (300, 100));
    d.expect("new.txt", true);
    relist(&mut d, vec![file("b.txt"), file("new.txt"), file("sub")]);
    assert!(d.context.is_none(), "the rename box took its place");
    assert!(d.shell.edit.is_some());

    d.shell.edit = None;
    d.right_click(&text(), 11, R, BACKGROUND, (300, 200));
    assert!(d.context.is_some());
    d.set_listing(folder(2, None, vec![file("b.txt")]));
    assert!(d.context.is_none(), "another folder");

    let changes: [(&str, Pins, Pins); 4] = [
        ("moved down", &[Some(20), Some(21)], &[Some(21), Some(20)]),
        ("unpinned", &[Some(20), Some(21)], &[Some(21)]),
        ("the last pin", &[Some(20), None], &[]),
        ("not there, as its neighbour", &[None, None], &[None]),
    ];
    for (what, before, after) in changes {
        pin(&mut d, before);
        d.right_click(&text(), 11, R, Some(Hit::Places(1)), (20, 100));
        assert!(d.context.is_some(), "{what}: the menu opens");
        pin(&mut d, after);
        assert!(d.context.is_none(), "{what}");
    }
}
