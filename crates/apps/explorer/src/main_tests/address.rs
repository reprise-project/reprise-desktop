use super::*;
use reprisekit::controls::addressbar;

/// The address drop is built before the first listing lands and again when the mounts change; it
/// names the window's place, never the drop's first row.
#[test]
fn a_rebuilt_address_drop_names_the_place_shown() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let place = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(place.clone(), &mut ctx);
    ex.build_address(&mut ctx, false);
    assert_eq!(ex.address.text(), place.address_in(&[]));
}

/// F4 from the file list opens the address drop on the place shown, whose folders hang under the
/// deepest place the list already holds; another place takes them out again.
#[test]
fn f4_from_the_view_opens_the_address_drop_on_the_folder_shown() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    let sub = dir.path().join("sub");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(sub.clone()), &mut ctx);
    ex.build_address(&mut ctx, false);
    ex.focus = Focus::View;

    ex.key(key_in(reprisekit::textedit::keysym::F4), &mut ctx);
    assert_eq!(ex.focus, Focus::Address);
    let open = ex.address.combo.open.expect("F4 opens the list");
    assert_eq!(ex.address_places[open], Place::Folder(sub.clone()));
    let computer = (ex.address_places.iter())
        .position(|p| *p == Place::Computer)
        .expect("Computer in the list");
    let chain = Place::Folder(sub.clone()).crumb_chain_in(&ex.drive_mounts);
    let from = chain
        .iter()
        .position(|p| *p == Place::Computer)
        .expect("under Computer");
    assert_eq!(
        ex.address_places[computer + 1..=open],
        chain[from + 1..],
        "each folder down to the one shown follows Computer"
    );
    let items = &ex.address.combo.items;
    assert_eq!(items[open].text, "sub");
    assert_eq!(
        items[open].indent,
        items[computer].indent + (open - computer) as i32
    );

    ex.key(key_in(reprisekit::textedit::keysym::ESCAPE), &mut ctx);
    ex.run(Command::GoTo(Place::Computer), &mut ctx);
    assert!(!ex.address_places.contains(&Place::Folder(sub)));
    assert_eq!(ex.address.combo.selected, computer);
}

/// A place that lands while the address drop is open leaves its rows alone till the list closes,
/// then refills them for the place shown.
#[test]
fn a_place_landed_while_the_address_drop_is_open_refills_it_once_it_closes() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(sub.clone()), &mut ctx);
    ex.build_address(&mut ctx, false);
    ex.focus = Focus::View;
    ex.key(key_in(reprisekit::textedit::keysym::F4), &mut ctx);
    assert!(ex.address.combo.open.is_some(), "F4 opens the list");

    ex.run(Command::GoTo(Place::Computer), &mut ctx);
    assert!(
        ex.address_places.contains(&Place::Folder(sub.clone())),
        "the open list keeps its rows"
    );
    let escape = Event::Key(key_in(reprisekit::textedit::keysym::ESCAPE));
    ex.event(crate::MAIN, escape, &mut ctx);
    assert!(ex.address.combo.open.is_none(), "Escape closes the list");
    assert!(!ex.address_places.contains(&Place::Folder(sub)));
    let computer = (ex.address_places.iter()).position(|p| *p == Place::Computer);
    assert_eq!(Some(ex.address.combo.selected), computer, "Computer is lit");
}

#[test]
fn navigating_to_the_current_address_re_lists_the_folder() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("one.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    assert_eq!(ex.items.len(), 1);

    std::fs::write(dir.path().join("two.txt"), "2").expect("write");
    let reply = navigate(&mut ex, &here.address_in(&[]), &mut ctx);

    assert!(reply.redraw);
    assert_eq!(ex.items.len(), 2, "the new file shows without a refresh");
    assert!(!ex.history.can_back());
}

/// Enter on a typed folder that does not answer whether it exists (a dead mount) returns at
/// once with the window where it was, and goes there on the wake after the answer lands.
#[test]
fn a_typed_folder_answering_late_opens_on_a_later_wake() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    let (answer, gate) = std::sync::mpsc::channel::<()>();

    let entered = std::time::Instant::now();
    let reply = ex.navigate(
        &sub.display().to_string(),
        move |d| {
            gate.recv_timeout(std::time::Duration::from_secs(20)).ok();
            d.is_dir()
        },
        &mut ctx,
    );
    assert!(
        entered.elapsed() < std::time::Duration::from_secs(10),
        "Enter returns before the folder answers"
    );
    assert_eq!(reply, Reply::none());
    assert_eq!(ex.place, here);

    answer.send(()).expect("send");
    wake_until(&mut ex, &mut ctx, |ex| ex.place != here);
    assert_eq!(ex.place, Place::Folder(sub));
    assert!(ex.history.can_back());
}

/// A typed file opens with its program as Run opens it; the window stays and the Address names
/// the folder shown again.
#[test]
fn a_typed_file_opens_with_its_program() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let notes = dir.path().join("sub").join("notes.txt");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    std::fs::write(&notes, "hello").expect("write");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.app_index = opener_index();

    let reply = navigate(&mut ex, &notes.display().to_string(), &mut ctx);

    assert!(opens(&reply, &notes), "the opener gets the file: {reply:?}");
    assert!(ex.dialog().is_none(), "no Cannot find box");
    assert_eq!(ex.place, here);
    assert_eq!(ex.address.text(), here.address_in(&[]));
}

#[test]
fn a_typed_launcher_runs_and_a_typed_disk_image_asks_to_mount() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let launcher = dir.path().join("a.foot.desktop");
    let bin = tempfile::tempdir().expect("a temp dir");
    let foot = crate::tests::program_in(bin.path(), "foot");
    reprisefs::apps::write_launcher(
        &launcher,
        &format!(
            "[Desktop Entry]\nType=Application\nName=Terminal\nExec={}\n",
            foot.display()
        ),
    )
    .expect("write");
    let image = dir.path().join("disk.iso");
    std::fs::write(&image, "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);

    let reply = navigate(&mut ex, &launcher.display().to_string(), &mut ctx);
    assert_eq!(reply.spawn, [vec![foot.into_os_string()]]);

    navigate(&mut ex, &image.display().to_string(), &mut ctx);
    match ex.dialog() {
        Some(crate::dialogs::Dialog::Confirm(c)) => {
            assert!(c.mount, "the mount question");
            assert_eq!(c.paths, [image]);
        }
        _ => panic!("the mount question is up"),
    }
}

#[test]
fn up_and_back_select_the_folder_the_window_came_from() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a", "b", "c"] {
        std::fs::create_dir(dir.path().join(name)).expect("mkdir");
    }
    let mut ctx = test_ctx();
    let top = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(top.clone(), &mut ctx);

    ex.run(Command::GoTo(Place::Folder(dir.path().join("b"))), &mut ctx);
    ex.run(Command::Up, &mut ctx);
    assert_eq!(ex.place, top);
    assert_eq!(ex.selected_paths(), [dir.path().join("b")], "Up selects b");

    ex.run(Command::GoTo(Place::Folder(dir.path().join("c"))), &mut ctx);
    ex.run(Command::Back, &mut ctx);
    assert_eq!(ex.place, top);
    assert_eq!(
        ex.selected_paths(),
        [dir.path().join("c")],
        "Back selects c"
    );
}

#[test]
fn a_blink_redraws_only_while_the_address_field_has_the_caret() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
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
    let _ = app.event(MAIN, Event::Resized, &mut ctx);
    let _ = app.event(MAIN, Event::Focus(true), &mut ctx);
    app.inner.as_mut().expect("the window").focus = Focus::View;
    assert!(!app.event(MAIN, Event::Blink, &mut ctx).redraw);
    app.inner.as_mut().expect("the window").focus = Focus::Address;
    assert!(app.event(MAIN, Event::Blink, &mut ctx).redraw);
    let (whole, blink) = repriseapp::check_blink_for_tests(&mut app, MAIN, &mut ctx);
    assert!(blink * 50 < whole, "{blink} of {whole} px");
    let _ = app.event(MAIN, Event::Focus(false), &mut ctx);
    assert!(
        !app.event(MAIN, Event::Blink, &mut ctx).redraw,
        "nor while the window is without the keyboard"
    );
}

#[test]
fn the_wheel_under_the_open_address_list_leaves_the_view() {
    use repriseapp::PointerInput;
    let dir = tempfile::tempdir().expect("a temp dir");
    for i in 0..200 {
        std::fs::write(dir.path().join(format!("f{i:03}.txt")), "1").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Icons);
    let view = ex.layout(&ctx).view;
    let wheel = PointerInput::Scroll {
        x: view.x + 20,
        y: view.y + 20,
        rows: reprisekit::pointer::WHEEL_ROWS,
    };
    assert!(ex.address.combo.toggle(), "the list opens");
    ex.pointer(wheel, &mut ctx);
    assert_eq!(ex.sv.top, 0, "the view stays under the open list");
    assert!(ex.address.combo.open.is_some(), "the list stays open");
    ex.address.combo.toggle();
    ex.pointer(wheel, &mut ctx);
    assert!(ex.sv.top > 0, "closed, the notch scrolls the view");
}

/// The address list's drop arrow, its rows' centres and the view, in window coordinates.
fn address_spots(ex: &Explorer, ctx: &Ctx) -> ((i32, i32), Vec<(i32, i32)>, Rect) {
    let lay = ex.layout(ctx);
    let px = ctx.theme.fonts.size_px;
    let r = lay.address.expect("the address bar");
    let al = addressbar::layout(&ex.address, &ctx.text, px, r, &ctx.theme.controls());
    let d = al.combo.drop;
    let list = al.combo.list;
    let rows = (list.y..list.bottom())
        .filter_map(
            |y| match addressbar::hit(&ex.address, &al, list.x + 20, y) {
                addressbar::Hit::Combo(combo::Hit::Row(i)) => Some((i, y)),
                _ => None,
            },
        )
        .fold(Vec::<(usize, i32)>::new(), |mut v, (i, y)| {
            if v.last().is_none_or(|l| l.0 != i) {
                v.push((i, y));
            }
            v
        })
        .into_iter()
        .map(|(_, y)| (list.x + 20, y + 2))
        .collect();
    ((d.x + d.width / 2, d.y + d.height / 2), rows, lay.view)
}

#[test]
fn the_open_address_list_closes_on_escape_and_on_a_press_elsewhere() {
    use repriseapp::PointerInput;
    let mut ctx = test_ctx();
    let (_dir, mut ex) = browse_fixture(&mut ctx);
    let press = |x, y, button| PointerInput::Press {
        x,
        y,
        button,
        time: 0,
        mods: repriseapp::Mods::default(),
    };
    let (drop, _, view) = address_spots(&ex, &ctx);
    let here = ex.address.text().to_string();

    ex.pointer(press(drop.0, drop.1, crate::BTN_LEFT), &mut ctx);
    assert!(
        ex.address.combo.open.is_some(),
        "the drop arrow opens the list"
    );
    ex.key(key_in(reprisekit::textedit::keysym::DOWN), &mut ctx);
    ex.key(key_in(reprisekit::textedit::keysym::ESCAPE), &mut ctx);
    assert_eq!(ex.address.combo.open, None, "Escape closes the list");
    assert_eq!(
        ex.address.text(),
        here,
        "the field shows where we are again"
    );
    assert_eq!(ex.focus, Focus::Address, "the field keeps the focus");

    ex.key(key_in(reprisekit::textedit::keysym::F4), &mut ctx);
    assert!(ex.address.combo.open.is_some(), "F4 opens the list");
    let (_, rows, _) = address_spots(&ex, &ctx);
    let below = (view.x + 5, view.bottom() - 5);
    assert!(
        rows.iter().all(|r| r.1 + 20 < below.1),
        "the press lands clear of the list"
    );
    ex.pointer(press(below.0, below.1, crate::BTN_LEFT), &mut ctx);
    assert_eq!(
        ex.address.combo.open, None,
        "a press in the view closes the list"
    );

    ex.pointer(press(drop.0, drop.1, crate::BTN_LEFT), &mut ctx);
    ex.pointer(press(below.0, below.1, crate::BTN_RIGHT), &mut ctx);
    assert_eq!(ex.address.combo.open, None, "a right press closes the list");
    assert!(ex.popup.is_none(), "and opens no menu");
}

#[test]
fn the_open_address_list_lights_the_row_under_the_pointer_and_enter_takes_it() {
    use repriseapp::PointerInput;
    let mut ctx = test_ctx();
    let (_dir, mut ex) = browse_fixture(&mut ctx);
    assert!(ex.address.combo.toggle(), "the list opens");
    let (_, rows, _) = address_spots(&ex, &ctx);
    let documents = ex
        .address_places
        .iter()
        .position(|p| *p == Place::Documents)
        .expect("Documents in the list");
    let (x, y) = rows[documents];
    ex.pointer(PointerInput::Motion { x, y }, &mut ctx);
    assert_eq!(
        ex.address.combo.open,
        Some(documents),
        "the row under the pointer lights"
    );

    ex.key(key_in(reprisekit::textedit::keysym::DOWN), &mut ctx);
    assert_eq!(
        ex.address.combo.open,
        Some(documents + 1),
        "Down moves the highlight"
    );
    ex.key(key_in(reprisekit::textedit::keysym::UP), &mut ctx);
    ex.key(key_in(reprisekit::textedit::keysym::RETURN), &mut ctx);
    assert_eq!(ex.address.combo.open, None, "Enter closes the list");
    assert_eq!(ex.place, Place::Documents, "and goes to the lit row");
}

fn completion_rows(ex: &Explorer) -> &[String] {
    let pc = ex.address.combo.complete.as_ref();
    pc.expect("a completed field").rows()
}

/// browse_fixture's window with nothing selected and the Address field holding the folder's path
/// and a `/`, typed, its completion list showing sub/ and a.txt.
fn completing(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
    use reprisekit::textedit::keysym;
    let (dir, mut ex) = browse_fixture(ctx);
    ex.sv.selection.set_only(None);
    ex.focus = Focus::Address;
    let typed = format!("{}/", dir.path().display());
    ex.address.set_place(&typed[..typed.len() - 1], None);
    ex.key(key_in(keysym::END), ctx);
    ex.key(
        repriseapp::KeyInput {
            sym: '/' as u32,
            utf8: Some("/".into()),
            mods: repriseapp::Mods::default(),
            edit: reprisekit::textedit::key_for('/' as u32, false, false, Some("/")),
        },
        ctx,
    );
    wake_until(&mut ex, ctx, |ex| ex.address.combo.completing());
    assert_eq!(completion_rows(&ex), ["sub/", "a.txt"]);
    assert_eq!(ex.address.text(), typed);
    (dir, ex)
}

#[test]
fn a_press_on_a_file_closes_the_address_completion_and_selects_the_file() {
    use repriseapp::PointerInput;
    let mut ctx = test_ctx();
    let (_dir, mut ex) = completing(&mut ctx);
    let a = ex
        .items
        .iter()
        .position(|it| it.name == "a.txt")
        .expect("a.txt");
    let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
    let c = sl.cells[a];
    let (x, y) = (c.x + c.width / 2, c.y + c.height / 2);
    let px = ctx.theme.fonts.size_px;
    let r = ex.layout(&ctx).address.expect("the address bar");
    let al = addressbar::layout(&ex.address, &ctx.text, px, r, &ctx.theme.controls());
    assert!(
        !al.complete.is_some_and(|l| l.list.contains(x, y)),
        "the press lands clear of the list"
    );
    let press = PointerInput::Press {
        x,
        y,
        button: crate::BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    };
    assert!(ex.pointer(press, &mut ctx).redraw);
    assert!(!ex.address.combo.completing(), "the list closed");
    assert_eq!(
        ex.sv.selection.single(),
        Some(a),
        "the press selected a.txt"
    );
    ex.key(key_in(reprisekit::textedit::keysym::F2), &mut ctx);
    assert_eq!(
        ex.sv.edit.as_ref().map(|e| e.0),
        Some(a),
        "F2 renames a.txt"
    );
}

/// The centre of completion row `i` in the window.
fn completion_row_at(ex: &Explorer, ctx: &Ctx, i: usize) -> (i32, i32) {
    let al = ex.address_layout(ctx).expect("the address field");
    let l = al.complete.expect("the completion list shows");
    let at = (
        l.list.x + l.list.width / 2,
        l.list.y + 1 + i as i32 * l.row_h + l.row_h / 2,
    );
    assert_eq!(
        addressbar::hit(&ex.address, &al, at.0, at.1),
        addressbar::Hit::Completion(i),
        "the point is on completion row {i}"
    );
    at
}

fn pointer_at(
    ex: &mut Explorer,
    ctx: &mut Ctx,
    (x, y): (i32, i32),
    button: u32,
    press: bool,
) -> repriseapp::Reply {
    use repriseapp::PointerInput;
    let mods = repriseapp::Mods::default();
    let p = match press {
        true => PointerInput::Press {
            x,
            y,
            button,
            time: 0,
            mods,
        },
        false => PointerInput::Release { x, y, button, mods },
    };
    ex.pointer(p, ctx)
}

#[test]
fn a_left_or_middle_click_on_a_completion_row_takes_it_and_nothing_under_the_list_acts() {
    for button in [crate::BTN_LEFT, crate::tabs::BTN_MIDDLE] {
        for (name, mut ctx) in [
            ("Classic", test_ctx()),
            ("Glass", super::shell::glass(false)),
        ] {
            let name = format!("{name}, button {button:#x}");
            let (dir, mut ex) = completing(&mut ctx);
            let at = completion_row_at(&ex, &ctx, 0);
            if let Some(sl) = ex.shell_layout(&ctx) {
                assert!(
                    sl.command.contains(at.0, at.1),
                    "{name}: the row lies over the command bar"
                );
            }
            let entries = || std::fs::read_dir(dir.path()).expect("list").count();
            let before = entries();
            let tabs = ex.tabs.list.len();

            assert!(
                pointer_at(&mut ex, &mut ctx, at, button, true).redraw,
                "{name}"
            );
            pointer_at(&mut ex, &mut ctx, at, button, false);

            assert_eq!(
                ex.address.text(),
                format!("{}/sub/", dir.path().display()),
                "{name}: the field holds the row's path"
            );
            assert_eq!(ex.focus, Focus::Address, "{name}");
            assert!(ex.popup.is_none(), "{name}: no menu opened under the list");
            assert_eq!(entries(), before, "{name}: no command ran under the list");
            assert_eq!(ex.tabs.list.len(), tabs, "{name}: no tab opened");
        }
    }
}

#[test]
fn enter_after_the_pointer_crossed_the_completion_goes_to_the_typed_text() {
    use reprisekit::textedit::keysym;
    for (name, mut ctx) in [
        ("Classic", test_ctx()),
        ("Glass", super::shell::glass(false)),
    ] {
        let (dir, mut ex) = completing(&mut ctx);
        let (x, y) = completion_row_at(&ex, &ctx, 0);
        ex.pointer(repriseapp::PointerInput::Motion { x, y }, &mut ctx);
        let off = ex.pointer(repriseapp::PointerInput::Motion { x, y: y - 40 }, &mut ctx);
        assert!(off.redraw, "{name}: the lit row has to be painted out");
        let hot = ex.address.combo.complete.as_ref().and_then(|pc| pc.hot());
        assert_eq!(hot, None, "{name}: no row stays lit");

        ex.key(key_in(keysym::RETURN), &mut ctx);
        assert_ne!(
            ex.address.text(),
            format!("{}/sub/", dir.path().display()),
            "{name}: Enter took no row"
        );
        assert!(!ex.address.combo.completing(), "{name}: the list closed");
    }
}

#[test]
fn the_pointer_over_a_completion_row_lights_it() {
    for (name, mut ctx) in [
        ("Classic", test_ctx()),
        ("Glass", super::shell::glass(false)),
    ] {
        let (_dir, mut ex) = completing(&mut ctx);
        let (x, y) = completion_row_at(&ex, &ctx, 1);
        let reply = ex.pointer(repriseapp::PointerInput::Motion { x, y }, &mut ctx);
        assert!(reply.redraw, "{name}");
        let hot = ex.address.combo.complete.as_ref().and_then(|pc| pc.hot());
        assert_eq!(hot, Some(1), "{name}: a.txt lights");
    }
}

#[test]
fn the_window_losing_the_keyboard_closes_the_address_completion() {
    for (name, mut ctx) in [
        ("Classic", test_ctx()),
        ("Glass", super::shell::glass(false)),
    ] {
        let (_dir, mut ex) = completing(&mut ctx);
        let reply = ex.event(crate::MAIN, Event::Focus(false), &mut ctx);
        assert!(reply.redraw, "{name}: the list has to be painted out");
        assert!(!ex.address.combo.completing(), "{name}: the list closed");
    }
}

#[test]
fn a_key_moving_the_focus_off_the_address_field_closes_its_completion() {
    use reprisekit::textedit::keysym;
    for (sym, shift) in [
        (keysym::TAB, false),
        (keysym::ISO_LEFT_TAB, true),
        (keysym::F3, false),
    ] {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = completing(&mut ctx);
        let mut k = key_in(sym);
        k.mods.shift = shift;
        ex.key(k, &mut ctx);
        assert_ne!(ex.focus, Focus::Address, "{sym:#x} moves the focus");
        assert!(!ex.address.combo.completing(), "{sym:#x} closes the list");
    }
}

/// The folder typed into Address is still being read when a press on a file takes the focus off
/// the field: the listing that lands after leaves the list shut, and the next key opens it.
#[test]
fn a_press_off_the_address_field_while_its_folder_reads_keeps_the_late_list_shut() {
    use repriseapp::PointerInput;
    use reprisekit::controls::pathcomplete::Entry;
    use reprisekit::textedit::EditKey;
    let mut ctx = test_ctx();
    let (dir, mut ex) = browse_fixture(&mut ctx);
    ex.sv.selection.set_only(None);
    ex.focus = Focus::Address;
    let folder = dir.path().display().to_string();
    ex.address.set_place(&folder, None);
    let (pc, edit) = ex
        .address
        .combo
        .completion_mut()
        .expect("the address field");
    edit.set_selection(folder.len(), folder.len());
    pc.edit(edit, EditKey::Insert("/".into()));
    let want = pc.take_want().expect("the typed folder is read");
    assert!(
        !ex.address.combo.completing(),
        "nothing shows while it reads"
    );

    let a = ex
        .items
        .iter()
        .position(|it| it.name == "a.txt")
        .expect("a.txt");
    let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
    let c = sl.cells[a];
    let press = PointerInput::Press {
        x: c.x + c.width / 2,
        y: c.y + c.height / 2,
        button: crate::BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    };
    ex.pointer(press, &mut ctx);
    assert_ne!(ex.focus, Focus::Address, "the press takes the focus");

    let entries = vec![
        Entry {
            name: "sub".into(),
            dir: true,
        },
        Entry {
            name: "a.txt".into(),
            dir: false,
        },
    ];
    let (pc, edit) = ex
        .address
        .combo
        .completion_mut()
        .expect("the address field");
    pc.set_listing(edit, &want, entries);
    assert!(
        !ex.address.combo.completing(),
        "the listing that lands leaves the list shut"
    );

    ex.focus = Focus::Address;
    ex.key(
        repriseapp::KeyInput {
            sym: 's' as u32,
            utf8: Some("s".into()),
            mods: repriseapp::Mods::default(),
            edit: reprisekit::textedit::key_for('s' as u32, false, false, Some("s")),
        },
        &mut ctx,
    );
    assert_eq!(
        completion_rows(&ex),
        ["sub/"],
        "the next key opens the list"
    );
}

/// Ctrl+L, like Alt+D, takes the focus from the view to the Address field with its text selected,
/// so typing replaces the path.
#[test]
fn ctrl_l_focuses_the_address_with_its_text_selected() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = browse_fixture(&mut ctx);
    ex.focus = Focus::View;
    ex.key(
        repriseapp::KeyInput {
            sym: 'l' as u32,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl: true,
                ..Default::default()
            },
            edit: reprisekit::textedit::key_for('l' as u32, true, false, None),
        },
        &mut ctx,
    );
    assert_eq!(ex.focus, Focus::Address);
    let edit = ex.address.combo.edit.as_ref().expect("the field's edit");
    assert_eq!(
        edit.selection(),
        0..ex.address.text().len(),
        "the whole path"
    );
}

/// A relist of the folder shown (the folder watch fires them unasked) lands between the keys of
/// an address typed right after a click into the field.
#[test]
fn every_key_typed_after_a_click_into_the_address_lands_across_a_relist() {
    use repriseapp::PointerInput;
    let mut ctx = test_ctx();
    let (dir, mut ex) = browse_fixture(&mut ctx);
    let here = ex.address.text().to_string();
    let r = ex.layout(&ctx).address.expect("the address bar");
    let px = ctx.theme.fonts.size_px;
    let al = addressbar::layout(&ex.address, &ctx.text, px, r, &ctx.theme.controls());
    let (x, y) = (al.combo.text.right() - 2, al.combo.text.y + 2);
    let (button, mods) = (crate::BTN_LEFT, repriseapp::Mods::default());
    let type_in = |ex: &mut Explorer, ctx: &mut Ctx, text: &str| {
        for c in text.chars() {
            let key = repriseapp::KeyInput {
                sym: c as u32,
                utf8: Some(c.into()),
                mods,
                edit: Some(reprisekit::textedit::EditKey::Insert(c.into())),
            };
            ex.key(key, ctx);
        }
    };

    let (head, tail) = "sftp://rptest@localhost".split_at(9);
    ex.pointer(
        PointerInput::Press {
            x,
            y,
            button,
            time: 0,
            mods,
        },
        &mut ctx,
    );
    ex.pointer(PointerInput::Release { x, y, button, mods }, &mut ctx);
    type_in(&mut ex, &mut ctx, head);
    std::fs::write(dir.path().join("new.txt"), "x").expect("write");
    ex.refresh(&mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
    assert!(
        ex.items.iter().any(|it| it.name == "new.txt"),
        "the relist landed"
    );
    type_in(&mut ex, &mut ctx, tail);

    assert_eq!(ex.focus, Focus::Address);
    assert_eq!(ex.address.text(), format!("{here}{head}{tail}"));
}

/// Enter on another spelling of the folder shown relists it, and the field names it as it does.
#[test]
fn enter_on_the_folder_shown_spelt_with_a_slash_puts_its_own_text_back() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = browse_fixture(&mut ctx);
    let here = ex.address.text().to_string();
    ex.run(Command::AddressFocus, &mut ctx);
    ex.address
        .key(reprisekit::textedit::EditKey::Insert(format!("{here}/")));

    ex.key(key_in(reprisekit::textedit::keysym::RETURN), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.checking.is_none() && ex.reading.is_none()
    });

    assert_eq!(ex.focus, Focus::View);
    assert_eq!(ex.address.text(), here);
}

/// Ctrl+L or Alt+D selects the whole path; a relist landing before the first key keeps the
/// selection, so the key replaces the path.
#[test]
fn a_relist_before_the_first_key_keeps_the_address_selected() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = browse_fixture(&mut ctx);
    ex.run(Command::AddressFocus, &mut ctx);
    ex.refresh(&mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());

    ex.key(
        repriseapp::KeyInput {
            sym: 'x' as u32,
            utf8: Some("x".into()),
            mods: repriseapp::Mods::default(),
            edit: Some(reprisekit::textedit::EditKey::Insert("x".into())),
        },
        &mut ctx,
    );
    assert_eq!(ex.address.text(), "x");
}

/// An Explorer whose Address field has the keyboard and holds `typed` after the place's text,
/// and the place's text.
fn typing_in_the_address(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer, String) {
    let (dir, mut ex) = browse_fixture(ctx);
    let here = ex.address.text().to_string();
    ex.run(Command::AddressFocus, ctx);
    ex.address
        .key(reprisekit::textedit::EditKey::Insert(format!(
            "{here}typed"
        )));
    (dir, ex, here)
}

/// F5 in the field relists the folder shown and puts its text back over the typing.
#[test]
fn f5_in_the_address_puts_the_place_back_over_the_typing() {
    let mut ctx = test_ctx();
    let (_dir, mut ex, here) = typing_in_the_address(&mut ctx);

    ex.key(key_in(reprisekit::textedit::keysym::F5), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());

    assert_eq!(ex.address.text(), here);
}

/// Ctrl+T opens a tab on the folder shown, and its field names the folder, not the typing.
#[test]
fn a_new_tab_on_the_folder_shown_leaves_the_typing_behind() {
    let mut ctx = test_ctx();
    let (_dir, mut ex, here) = typing_in_the_address(&mut ctx);

    ex.run(Command::NewTab, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());

    assert_eq!(ex.tabs.list.len(), 2);
    assert_eq!(ex.address.text(), here);
}

/// After "Cannot find" the typed text stays selected, so typing again replaces it.
#[test]
fn a_typed_folder_that_is_not_there_leaves_its_text_selected() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = browse_fixture(&mut ctx);
    ex.run(Command::AddressFocus, &mut ctx);
    let typed = dir.path().join("nowhere").display().to_string();
    ex.address
        .key(reprisekit::textedit::EditKey::Insert(typed.clone()));
    let edit = ex.address.combo.edit.as_ref().expect("the field's edit");
    assert_eq!(
        edit.selection(),
        typed.len()..typed.len(),
        "typed, nothing selected"
    );
    navigate(&mut ex, &typed, &mut ctx);
    assert!(
        matches!(ex.dialog(), Some(crate::dialogs::Dialog::Message { text, .. }) if text.starts_with("Cannot find")),
        "the Cannot find box"
    );
    assert_eq!(ex.address.text(), typed);
    let edit = ex.address.combo.edit.as_ref().expect("the field's edit");
    assert_eq!(edit.selection(), 0..typed.len(), "the whole typed text");
}

#[test]
fn crumbs_for_a_place_without_a_path_show_one_root_crumb() {
    use crate::chrome::crumbs_for;
    for (place, target) in [
        (Place::Computer, "computer:///"),
        (Place::RecycleBin, "trash:///"),
        (Place::network(), "network:///"),
        (Place::Desktop, ""),
    ] {
        let crumbs = crumbs_for(&place, &[], &[]).0;
        assert_eq!(crumbs.len(), 1, "{place:?}");
        assert_eq!(crumbs[0].label, place.title(), "{place:?}");
        if !target.is_empty() {
            assert_eq!(crumbs[0].target, target, "{place:?}");
            let (back, _) = Place::read_address(target, None, &[]).expect("reads back");
            assert_eq!(back, place);
        }
    }
    let server = Place::Network("smb://box".to_string());
    let crumbs = crumbs_for(&server, &[], &[]).0;
    let labels: Vec<&str> = crumbs.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels, [Place::network().title().as_str(), "box"]);
}

#[test]
fn crumbs_for_a_home_subfolder_start_at_home() {
    use crate::chrome::crumbs_for;
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME is set"));
    let music = home.join("Music").join("Albums");
    let crumbs = crumbs_for(&Place::Folder(music.clone()), &[], &[]).0;
    let got: Vec<(&str, &str)> = (crumbs.iter())
        .map(|c| (c.label.as_str(), c.target.as_str()))
        .collect();
    let home_label = Place::Home.title();
    let (home_s, music_s) = (
        home.display().to_string(),
        home.join("Music").display().to_string(),
    );
    let albums_s = music.display().to_string();
    assert_eq!(
        got,
        [
            (home_label.as_str(), home_s.as_str()),
            ("Music", music_s.as_str()),
            ("Albums", albums_s.as_str()),
        ]
    );
}

#[test]
fn crumbs_for_a_documents_subfolder_run_through_the_folder_holding_documents() {
    use crate::place::Specials;
    use std::path::Path;
    let chain = |documents: &str, place: &str| {
        let at = Specials {
            home: Path::new("/h"),
            documents: Some(Path::new(documents)),
            desktop: Some(Path::new("/h/Desktop")),
            trash: None,
        };
        Place::Folder(PathBuf::from(place)).crumb_chain_with(&[PathBuf::from("/")], &at)
    };
    let folder = |p: &str| Place::Folder(PathBuf::from(p));
    assert_eq!(
        chain("/h/Documents", "/h/Documents/h7"),
        [
            Place::Desktop,
            Place::Home,
            Place::Documents,
            folder("/h/Documents/h7")
        ]
    );
    assert_eq!(
        chain("/data/Docs", "/data/Docs/h7"),
        [
            Place::Desktop,
            Place::Computer,
            folder("/"),
            folder("/data"),
            Place::Documents,
            folder("/data/Docs/h7"),
        ]
    );
    assert_eq!(
        chain("/h", "/h/Music"),
        [Place::Desktop, Place::Home, folder("/h/Music")],
        "Documents set to Home itself"
    );
}

#[test]
fn crumbs_for_a_path_outside_home_start_at_computer_and_name_the_drive() {
    use crate::chrome::crumb_places;
    let places = crumb_places(
        &Place::Folder(PathBuf::from("/usr/lib")),
        &[PathBuf::from("/")],
    );
    assert_eq!(
        places,
        [
            Place::Computer,
            Place::Folder(PathBuf::from("/")),
            Place::Folder(PathBuf::from("/usr")),
            Place::Folder(PathBuf::from("/usr/lib")),
        ]
    );
}

#[test]
fn a_chevron_menu_on_a_dead_mount_opens_empty_and_does_not_block() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    std::fs::create_dir(real.join("inner")).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(real.clone());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    let last = crate::chrome::crumb_places(&here, &ex.drive_mounts).len() - 1;
    let gate = Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    let started = std::time::Instant::now();
    ex.open_crumb_menu(last, (10, 30), &mut ctx);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "no wait on the read"
    );
    let rows = |ex: &Explorer| -> Vec<String> {
        let p = ex.popup.as_ref().expect("the menu is open");
        (p.menu().items().iter())
            .filter_map(|it| match it {
                reprisekit::controls::menu::MenuItem::Entry { label, enabled, .. } => {
                    Some(format!("{label} {enabled}"))
                }
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        rows(&ex),
        ["(Empty) false"],
        "open, empty, while the read is out"
    );

    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| rows(ex) == ["inner true"]);
}

#[test]
fn a_chevron_menu_row_wears_its_folders_own_icon() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    let (plain, own) = (real.join("plain"), real.join("own"));
    std::fs::create_dir(&plain).expect("mkdir");
    std::fs::create_dir(&own).expect("mkdir");
    let png = real.join("icon.png");
    let mut art = Canvas::new(16, 16);
    art.fill_rect(art.bounds(), reprisekit::theme::Color::rgb(0xFF, 0, 0));
    std::fs::write(&png, reprisekit::raster::to_png(&art)).expect("png");
    let entry = format!("[Desktop Entry]\nIcon={}\n", png.display());
    std::fs::write(own.join(".directory"), entry).expect(".directory");
    let mut ctx = test_ctx();
    let here = Place::Folder(real.clone());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    let last = crate::chrome::crumb_places(&here, &ex.drive_mounts).len() - 1;
    ex.open_crumb_menu(last, (10, 30), &mut ctx);
    let listed = |ex: &Explorer| {
        ex.popup
            .as_ref()
            .is_some_and(|p| p.menu().items().len() == 2)
    };
    wake_until(&mut ex, &mut ctx, listed);
    let p = ex.popup.as_ref().expect("the menu is open");
    let icon = |i: usize| match &p.menu().items()[i] {
        reprisekit::controls::menu::MenuItem::Entry { icon, .. } => icon.clone(),
        _ => None,
    };
    let row = |name: &str| {
        (p.menu().items().iter())
        .position(|it| matches!(it, reprisekit::controls::menu::MenuItem::Entry { label, .. } if label == name))
        .expect("a row per subfolder")
    };
    let worn = icon(row("own")).expect("the icon file is worn");
    assert_eq!(worn.get(8, 8), 0xFFFF_0000, "the folder's own picture");
    assert_eq!(
        p.named_icons(&Command::GoTo(Place::Folder(plain))),
        Some(&["folder".to_string()][..]),
        "a plain folder wears the theme's folder"
    );
}

#[test]
fn the_fold_menu_lists_the_folded_crumbs_then_the_navigation_panes_places() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    let mut ctx = test_ctx();
    let here = Place::Folder(real.clone());
    let ex = test_explorer(here.clone(), &mut ctx);
    let chain = crate::chrome::crumb_places(&here, &ex.drive_mounts);
    assert_eq!(
        chain[0],
        Place::Computer,
        "a temp folder lies under Computer"
    );
    let p = ex.folded_crumbs_menu(2, (0, 0), &mut ctx).expect("a menu");
    let items = p.menu().items();
    let groups = [
        Place::Home,
        Place::Computer,
        Place::network(),
        Place::RecycleBin,
    ];
    assert_eq!(items.len(), 2 + 1 + groups.len());
    assert_eq!(
        p.command(&[0]),
        Command::Navigate(ex.navrow.crumbs.crumbs[1].target.clone()),
        "nearest first"
    );
    assert!(matches!(
        items[2],
        reprisekit::controls::menu::MenuItem::Separator
    ));
    for (i, place) in groups.iter().enumerate() {
        assert_eq!(p.command(&[3 + i]), Command::GoTo(place.clone()));
        let bold = matches!(
            items[3 + i],
            reprisekit::controls::menu::MenuItem::Entry { bold: true, .. }
        );
        assert_eq!(
            bold,
            *place == Place::Computer,
            "{place:?}: bold where the location lies"
        );
    }
    assert_eq!(
        p.named_icons(&Command::GoTo(Place::Computer)),
        Some(&["computer".to_string()][..])
    );
    assert!(
        ex.folded_crumbs_menu(0, (0, 0), &mut ctx).is_none(),
        "nothing folded, no menu"
    );
}
