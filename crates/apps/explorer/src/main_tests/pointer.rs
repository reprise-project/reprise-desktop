use super::*;

#[test]
fn escape_abandons_a_marquee_and_a_divider_drag() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let escape = || repriseapp::KeyInput {
        sym: reprisekit::textedit::keysym::ESCAPE,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: None,
    };

    let base: std::collections::BTreeSet<usize> = [0].into_iter().collect();
    ex.sv.selection.set = base.clone();
    let frame = ex.layout(&ctx).view;
    let sl = ex.view_layout(frame, &ctx);
    ex.marquee_from = Some(reprisekit::controls::shellview::MarqueeDrag::press(
        &ex.sv,
        &sl,
        (10, 10),
        true,
    ));
    ex.sv.marquee = Some(reprisekit::raster::Rect::new(10, 10, 50, 50));
    ex.sv.selection.set = [0, 1].into_iter().collect();
    ex.key(escape(), &mut ctx);
    assert!(ex.marquee_from.is_none() && ex.sv.marquee.is_none());
    assert_eq!(ex.sv.selection.set, base, "the selection is back");

    ex.resizing = Some((0, 100, 178));
    ex.sv.columns[0].width = 218;
    ex.key(escape(), &mut ctx);
    assert!(ex.resizing.is_none());
    assert_eq!(ex.sv.columns[0].width, 178, "the width is back");
}

#[test]
fn a_marquee_counts_its_entries_in_the_status_bar() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(reprisekit::controls::shellview::Mode::List);
    let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
    let centre = |i: usize| {
        let c = sl.cells[i];
        (c.x + c.width / 2, c.y + c.height / 2)
    };
    ex.pointer(
        repriseapp::PointerInput::Press {
            x: sl.body.right() - 2,
            y: sl.body.bottom() - 2,
            button: BTN_LEFT,
            time: 5000,
            mods: repriseapp::Mods::default(),
        },
        &mut ctx,
    );
    let (x, y) = centre(1);
    ex.pointer(repriseapp::PointerInput::Motion { x, y }, &mut ctx);
    assert_eq!(ex.status.panels[0].text, "2 objects selected");
    let (x, y) = centre(0);
    ex.pointer(repriseapp::PointerInput::Motion { x, y }, &mut ctx);
    assert_eq!(ex.status.panels[0].text, "3 objects selected");
}

/// With its rectangle drawn and nothing selected, the first Down moves on from a focus the user
/// left on b with a click and a background click, and selects a focus the list placed on a; a
/// refresh changes neither.
#[test]
fn the_first_down_leaves_a_focus_the_user_left_and_selects_one_the_list_placed() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    for (refreshed, by_user) in [(false, true), (true, true), (true, false)] {
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.set_mode(reprisekit::controls::shellview::Mode::List);
        ex.sv.focus_ring = true;
        if by_user {
            let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
            let c = sl.cells[1];
            let b = (c.x + c.width / 2, c.y + c.height / 2);
            let bare = (sl.body.right() - 2, sl.body.bottom() - 2);
            click_from(&mut ex, &mut ctx, b, b);
            click_from(&mut ex, &mut ctx, bare, bare);
        } else {
            ex.sv.selection = Default::default();
            ex.sv.selection.enter(ex.sv.entries.len());
        }
        if refreshed {
            ex.refresh(&mut ctx);
        }
        let (focus, want) = if by_user { (1, 2) } else { (0, 0) };
        assert_eq!(ex.sv.selection.focus, Some(focus), "{refreshed} {by_user}");
        press(&mut ex, reprisekit::textedit::keysym::DOWN, &mut ctx);
        assert_eq!(
            ex.sv.selection.picked(),
            Some(want),
            "refreshed {refreshed}, left by the user {by_user}"
        );
    }
}

#[test]
fn a_background_press_keeps_the_keyboard_and_a_shift_click_ranges_from_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(reprisekit::controls::shellview::Mode::List);
    let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
    let centre = |i: usize| {
        let c = sl.cells[i];
        (c.x + c.width / 2, c.y + c.height / 2)
    };
    let bare = (sl.body.right() - 2, sl.body.bottom() - 2);
    let near = (bare.0 - 8, bare.1 - 8);
    click_from(&mut ex, &mut ctx, centre(1), centre(1));
    click_from(&mut ex, &mut ctx, bare, near);
    let sel = &ex.sv.selection;
    assert!(
        sel.set.is_empty(),
        "a band touching nothing selects nothing"
    );
    assert_eq!(
        (sel.focus, sel.anchor),
        (Some(1), None),
        "the keyboard stays on b"
    );

    let escape = repriseapp::KeyInput {
        sym: reprisekit::textedit::keysym::ESCAPE,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: None,
    };
    ex.pointer(
        repriseapp::PointerInput::Press {
            x: bare.0,
            y: bare.1,
            button: BTN_LEFT,
            time: 9000,
            mods: repriseapp::Mods::default(),
        },
        &mut ctx,
    );
    let (x, y) = centre(0);
    ex.pointer(repriseapp::PointerInput::Motion { x, y }, &mut ctx);
    ex.key(escape, &mut ctx);
    let sel = &ex.sv.selection;
    assert!(sel.set.is_empty(), "Escape puts back the empty selection");
    assert_eq!(sel.focus, Some(1), "and the keyboard on b");

    let (x, y) = centre(2);
    let shift = repriseapp::Mods {
        shift: true,
        ..repriseapp::Mods::default()
    };
    ex.pointer(
        repriseapp::PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            time: 20000,
            mods: shift,
        },
        &mut ctx,
    );
    let set: Vec<_> = ex.sv.selection.set.iter().copied().collect();
    assert_eq!(set, [1, 2], "Shift+click after a bare press ranges from b");
}

/// In a folder just opened the keyboard sits on its first file with no Shift anchor: a Ctrl+click
/// anchors the range a Shift+click then takes, and a Shift+click alone ranges from the focus.
#[test]
fn a_folder_just_opened_ranges_a_shift_click_from_a_ctrl_click_or_its_focus() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let press = |ex: &mut Explorer, ctx: &mut Ctx, i: usize, mods: repriseapp::Mods, time| {
        let sl = ex.view_layout(ex.layout(ctx).view, ctx);
        let c = sl.cells[i];
        let (x, y) = (c.x + c.width / 2, c.y + c.height / 2);
        let button = BTN_LEFT;
        let ev = repriseapp::PointerInput::Press {
            x,
            y,
            button,
            time,
            mods,
        };
        ex.event(MAIN, Event::Pointer(ev), ctx);
        let ev = repriseapp::PointerInput::Release { x, y, button, mods };
        ex.event(MAIN, Event::Pointer(ev), ctx);
    };
    let (ctrl, shift) = (
        repriseapp::Mods {
            ctrl: true,
            ..repriseapp::Mods::default()
        },
        repriseapp::Mods {
            shift: true,
            ..repriseapp::Mods::default()
        },
    );
    let opened = |ctx: &mut Ctx| {
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
        ex.sv.set_mode(reprisekit::controls::shellview::Mode::List);
        ex.event(MAIN, Event::Focus(true), ctx);
        let sel = &ex.sv.selection;
        assert_eq!((sel.focus, sel.anchor, sel.len()), (Some(0), None, 0));
        ex
    };
    let picked = |ex: &Explorer| ex.sv.selection.set.iter().copied().collect::<Vec<_>>();
    let mut ctx = test_ctx();
    let mut ex = opened(&mut ctx);
    press(&mut ex, &mut ctx, 2, ctrl, 1000);
    press(&mut ex, &mut ctx, 4, shift, 5000);
    assert_eq!(picked(&ex), [2, 3, 4], "c to e");
    let mut ex = opened(&mut ctx);
    press(&mut ex, &mut ctx, 4, shift, 1000);
    assert_eq!(picked(&ex), [0, 1, 2, 3, 4], "a to e, from the focus");
}

#[test]
fn a_right_press_moves_the_keyboard_to_the_pane_it_lands_in() {
    use repriseapp::{Mods, PointerInput};
    use reprisekit::textedit::keysym::{ESCAPE, UP};
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.sv.set_mode(reprisekit::controls::shellview::Mode::List);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&here, &mut ctx);
    ex.focus = Focus::Tree;
    let right = |ex: &mut Explorer, ctx: &mut Ctx, (x, y): (i32, i32)| {
        let button = crate::BTN_RIGHT;
        let mods = Mods::default();
        let press = PointerInput::Press {
            x,
            y,
            button,
            time: 0,
            mods,
        };
        ex.pointer(press, ctx);
        ex.pointer(PointerInput::Release { x, y, button, mods }, ctx);
    };

    let c = ex.view_layout(ex.layout(&ctx).view, &ctx).cells[1];
    right(&mut ex, &mut ctx, (c.x + c.width / 2, c.y + c.height / 2));
    assert!(ex.popup.is_some(), "b.txt's menu is up");
    assert_eq!(ex.focus, Focus::View);
    press(&mut ex, ESCAPE, &mut ctx);
    press(&mut ex, UP, &mut ctx);
    assert_eq!(ex.sv.selection.picked(), Some(0), "Up picks a.txt");
    assert_eq!(ex.place, here, "the window stays in the folder");

    let frame = ex.layout(&ctx).tree.expect("the Folders pane");
    let px = ctx.theme.fonts.size_px;
    let tl = treeview::layout(&ex.tree, &ctx.text, px, frame, &ctx.theme.controls());
    let path = ex.tree_path_of(&here).expect("the folder's node");
    let rows = ex.tree.visible();
    let i = rows.iter().position(|r| r.path == path).expect("its row");
    let y = tl.body.y + (i - ex.tree.top) as i32 * treeview::ROW_H + 8;
    let x = (tl.body.x..tl.body.right())
        .find(|&x| ex.tree.hit(&tl, x, y) == treeview::Hit::Row(i))
        .expect("the row's icon");
    right(&mut ex, &mut ctx, (x + 2, y));
    assert!(ex.popup.is_some(), "the node's menu is up");
    assert_eq!(ex.focus, Focus::Tree);
}

/// The empty part's menu is the folder's: a right press there drops the selection, so its
/// Properties is the folder's sheet. The Menu key over a selection opens the items' menu.
#[test]
fn the_menu_of_the_empty_part_acts_on_the_folder_not_on_the_selection() {
    use crate::commands::Command;
    use repriseapp::{Mods, PointerInput};
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let here = dir.path().canonicalize().expect("the folder");
    let mut ex = test_explorer(Place::Folder(here.clone()), &mut ctx);
    ex.sv.set_mode(reprisekit::controls::shellview::Mode::List);
    ex.sv.selection.set_only(Some(1));
    let body = ex.view_layout(ex.layout(&ctx).view, &ctx).body;
    let (x, y) = (body.right() - 2, body.bottom() - 2);
    let (button, mods) = (crate::BTN_RIGHT, Mods::default());
    let time = 0;
    let press = PointerInput::Press {
        x,
        y,
        button,
        time,
        mods,
    };
    ex.pointer(press, &mut ctx);
    ex.pointer(PointerInput::Release { x, y, button, mods }, &mut ctx);
    assert!(ex.sv.selection.is_empty());
    assert_eq!(ex.sv.selection.focus, Some(1), "the keyboard stays on b");
    assert!(ex.popup.take().is_some(), "the folder's menu is up");

    ex.run(Command::Properties, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
    let sheet = |ex: &Explorer| {
        let p = ex.props.as_ref().expect("a sheet");
        (p.info.path.clone(), p.sheet.tabs.open)
    };
    assert_eq!(sheet(&ex), (here.clone(), 0));
    ex.props = None;
    ex.sv.selection.set_only(Some(1));
    ex.run(Command::Customize, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
    assert_eq!(sheet(&ex), (here, 2), "the folder's sheet, on Customize");
    ex.props = None;

    ex.sv.selection.clear();
    ex.sv.selection.select_all(2);
    ex.focus = Focus::View;
    ex.context_menu_key(&mut ctx);
    let popup = ex.popup.take().expect("a menu");
    let m = popup.menu();
    assert!(
        (0..m.items().len()).any(|i| m.command(&[i]) == Command::Copy),
        "Select All, then the Menu key: the items' menu"
    );
}

#[test]
fn a_right_press_on_the_scroll_bar_keeps_the_selection_and_opens_no_menu() {
    use repriseapp::{Mods, PointerInput};
    let dir = tempfile::tempdir().expect("a temp dir");
    for i in 0..200 {
        std::fs::write(dir.path().join(format!("f{i:03}.txt")), "1").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(reprisekit::controls::shellview::Mode::Icons);
    ex.sv.selection.set_only(Some(1));
    let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
    let bar = sl.vscroll.expect("200 files overflow the view");
    let (x, y) = (bar.x + bar.width / 2, bar.y + bar.height / 2);
    let (button, mods) = (crate::BTN_RIGHT, Mods::default());
    let time = 0;
    let press = PointerInput::Press {
        x,
        y,
        button,
        time,
        mods,
    };
    ex.pointer(press, &mut ctx);
    ex.pointer(PointerInput::Release { x, y, button, mods }, &mut ctx);
    assert_eq!(ex.sv.selection.single(), Some(1));
    assert!(ex.popup.is_none());
}

#[test]
fn a_click_in_the_folders_pane_opens_the_folder() {
    use repriseapp::PointerInput;
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    for d in ["a/inner", "b/inner"] {
        std::fs::create_dir_all(dir.path().join(d)).expect("mkdir");
    }
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(here.clone(), &mut ctx);
    let (a, b) = (
        Place::Folder(dir.path().join("a")),
        Place::Folder(dir.path().join("b")),
    );
    let aim = |ex: &mut Explorer, place: &Place, ctx: &Ctx| {
        let path = ex.tree_path_of(place).expect("the folder's node");
        let i = ex
            .tree
            .visible()
            .iter()
            .position(|r| r.path == path)
            .expect("a visible row");
        ex.tree.top = i.saturating_sub(1);
        let frame = ex.layout(ctx).tree.expect("the Folders pane");
        let px = ctx.theme.fonts.size_px;
        let tl = treeview::layout(&ex.tree, &ctx.text, px, frame, &ctx.theme.controls());
        let y = tl.body.y + (i - ex.tree.top) as i32 * treeview::ROW_H + 8;
        let x = (tl.body.x..tl.body.right())
            .find(|&x| ex.tree.hit(&tl, x, y) == treeview::Hit::Row(i))
            .expect("the row's icon");
        (x + 2, y, i, path)
    };
    let open = |ex: &Explorer, path: &[usize]| ex.tree.node(path).is_some_and(|n| n.expanded);
    let press = |x, y| PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    };

    let (x, y, i, a_path) = aim(&mut ex, &a, &ctx);
    assert!(ex.pointer(PointerInput::Motion { x, y }, &mut ctx).draws());
    assert_eq!(ex.tree.hot, Some(i), "a's label is hot");
    ex.pointer(press(x, y), &mut ctx);
    assert_eq!(ex.place, a, "the view went to a");
    assert!(open(&ex, &a_path), "a opened");
    let here_path = ex.tree_path_of(&here).expect("here's node");
    assert!(open(&ex, &here_path), "here holds a, so it stays open");

    let (x, y, _, b_path) = aim(&mut ex, &b, &ctx);
    ex.pointer(press(x, y), &mut ctx);
    assert_eq!(ex.place, b);
    assert!(open(&ex, &b_path), "b opened");
    assert!(!open(&ex, &a_path), "a closed");
    ex.pointer(PointerInput::Leave, &mut ctx);
    assert_eq!(ex.tree.hot, None, "nothing is hot once the pointer leaves");
}

#[test]
fn closing_the_folder_over_the_view_picks_it_and_up_steps_from_it() {
    use repriseapp::PointerInput;
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir_all(dir.path().join("a/inner")).expect("mkdir");
    let here = Place::Folder(dir.path().to_path_buf());
    let inner = Place::Folder(dir.path().join("a/inner"));
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(inner.clone(), &mut ctx);
    let here_path = ex.tree_path_of(&here).expect("here's node");
    let rows = ex.tree.visible();
    let i = (rows.iter())
        .position(|r| r.path == here_path)
        .expect("a visible row");
    let above = rows[i - 1].path.clone();
    ex.tree.top = i.saturating_sub(1);
    ex.tree.left = 0;
    let frame = ex.layout(&ctx).tree.expect("the Folders pane");
    let px = ctx.theme.fonts.size_px;
    let tl = treeview::layout(&ex.tree, &ctx.text, px, frame, &ctx.theme.controls());
    let y = tl.body.y + (i - ex.tree.top) as i32 * treeview::ROW_H + 8;
    let x = (tl.body.x..tl.body.right())
        .find(|&x| ex.tree.hit(&tl, x, y) == treeview::Hit::Expander(i))
        .expect("here's box");
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    };
    ex.pointer(press, &mut ctx);
    assert!(!ex.tree.node(&here_path).unwrap().expanded, "here closed");
    assert_eq!(ex.tree.selected, Some(here_path), "here is picked");
    assert_eq!(ex.place, inner, "the view stays");
    ex.key(key_in(reprisekit::textedit::keysym::UP), &mut ctx);
    assert_eq!(ex.tree.selected, Some(above), "the row above here");
}

#[test]
fn the_views_scrollbar_lights_under_the_pointer_and_a_leave_clears_it() {
    use repriseapp::PointerInput;
    use reprisekit::pointer::Interaction;
    let dir = tempfile::tempdir().expect("a temp dir");
    for i in 0..200 {
        std::fs::write(dir.path().join(format!("f{i:03}.txt")), "1").expect("write");
    }
    let mut ctx = test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let view = ex.layout(&ctx).view;
    let sl = ex.view_layout(view, &ctx);
    let (x, y, part) = (view.y..view.bottom())
        .flat_map(|y| (view.x..view.right()).map(move |x| (x, y)))
        .find_map(|(x, y)| {
            let bar = shellview::cell_hit(&ex.sv, &sl, x, y).bar()?;
            (bar.1 != reprisekit::classic::widgets::ScrollHit::Thumb).then_some((x, y, bar))
        })
        .expect("200 files overflow the view");
    assert!(ex.pointer(PointerInput::Motion { x, y }, &mut ctx).draws());
    assert_eq!(ex.sv.bars.of(part), Interaction::Hot);
    let press = PointerInput::Press {
        x,
        y,
        button: crate::BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    };
    ex.pointer(press, &mut ctx);
    assert_eq!(ex.sv.bars.of(part), Interaction::Pressed);
    ex.pointer(PointerInput::Leave, &mut ctx);
    assert_eq!(
        ex.sv.bars.of(part),
        Interaction::Pressed,
        "held through a leave"
    );
    let release = PointerInput::Release {
        x,
        y,
        button: crate::BTN_LEFT,
        mods: repriseapp::Mods::default(),
    };
    ex.pointer(release, &mut ctx);
    ex.pointer(PointerInput::Leave, &mut ctx);
    assert_eq!(ex.sv.bars.lit(), None);
}

#[test]
fn the_views_thumb_drags_and_its_track_pages() {
    use repriseapp::PointerInput;
    use reprisekit::classic::widgets::BarHit;
    let dir = tempfile::tempdir().expect("a temp dir");
    for i in 0..200 {
        std::fs::write(dir.path().join(format!("f{i:03}.txt")), "1").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Icons);
    let view = ex.layout(&ctx).view;
    let find = |ex: &Explorer, ctx: &Ctx, want: fn(shellview::Hit) -> bool| {
        let sl = ex.view_layout(view, ctx);
        (view.y..view.bottom())
            .flat_map(|y| (view.x..view.right()).map(move |x| (x, y)))
            .find(|&(x, y)| want(shellview::cell_hit(&ex.sv, &sl, x, y)))
            .expect("200 files overflow the view")
    };
    let press = |x, y| PointerInput::Press {
        x,
        y,
        button: crate::BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    };
    let release = || PointerInput::Release {
        x: 0,
        y: 0,
        button: crate::BTN_LEFT,
        mods: repriseapp::Mods::default(),
    };
    let (x, y) = find(&ex, &ctx, |h| {
        h == shellview::Hit::VBar(BarHit::PageForward)
    });
    ex.pointer(press(x, y), &mut ctx);
    let paged = ex.sv.top;
    assert!(paged > 0, "the track below the thumb pages on");
    ex.pointer(release(), &mut ctx);
    let (x, y) = find(&ex, &ctx, |h| {
        matches!(h, shellview::Hit::VBar(BarHit::Thumb(_)))
    });
    ex.pointer(press(x, y), &mut ctx);
    assert_eq!(ex.sv.top, paged, "the press on the thumb moves nothing");
    ex.pointer(PointerInput::Motion { x: 0, y: 9000 }, &mut ctx);
    let end = ex.sv.top;
    assert!(end > paged, "dragged past the end, off the view");
    ex.pointer(PointerInput::Motion { x, y: view.y }, &mut ctx);
    assert!(ex.sv.top < end, "and back up");
    ex.pointer(release(), &mut ctx);
    let after = ex.sv.top;
    ex.pointer(PointerInput::Motion { x, y: 9000 }, &mut ctx);
    assert_eq!(ex.sv.top, after, "let go: the motion moves nothing");
}

#[test]
fn a_details_column_lights_under_the_pointer() {
    use repriseapp::PointerInput;
    use reprisekit::pointer::Interaction;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Details);
    let view = ex.layout(&ctx).view;
    let sl = ex.view_layout(view, &ctx);
    let (x, y) = (view.y..view.bottom())
        .flat_map(|y| (view.x..view.right()).map(move |x| (x, y)))
        .find(|&(x, y)| shellview::cell_hit(&ex.sv, &sl, x, y) == shellview::Hit::Header(1))
        .expect("a second column");
    assert!(ex.pointer(PointerInput::Motion { x, y }, &mut ctx).draws());
    assert_eq!(ex.sv.header.of(1), Interaction::Hot);
    let press = PointerInput::Press {
        x,
        y,
        button: crate::BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    };
    ex.pointer(press, &mut ctx);
    assert_eq!(ex.sv.header.of(1), Interaction::Pressed);
    let release = PointerInput::Release {
        x,
        y,
        button: crate::BTN_LEFT,
        mods: repriseapp::Mods::default(),
    };
    ex.pointer(release, &mut ctx);
    assert_eq!(
        ex.sv.header.of(1),
        Interaction::Hot,
        "hot again after the release"
    );
    ex.pointer(PointerInput::Leave, &mut ctx);
    assert_eq!(ex.sv.header.lit(), None);
}

/// A left press at `at`, a motion to `to` and the release there.
fn click_from(ex: &mut Explorer, ctx: &mut Ctx, at: (i32, i32), to: (i32, i32)) {
    use repriseapp::PointerInput;
    let mods = repriseapp::Mods::default();
    let (x, y) = at;
    ex.pointer(
        PointerInput::Press {
            x,
            y,
            button: crate::BTN_LEFT,
            time: 0,
            mods,
        },
        ctx,
    );
    let (x, y) = to;
    ex.pointer(PointerInput::Motion { x, y }, ctx);
    ex.pointer(
        PointerInput::Release {
            x,
            y,
            button: crate::BTN_LEFT,
            mods,
        },
        ctx,
    );
}

/// The first point of Details' view where `want` hits.
fn details_point(ex: &Explorer, ctx: &Ctx, want: shellview::Hit) -> (i32, i32) {
    let view = ex.layout(ctx).view;
    let sl = ex.view_layout(view, ctx);
    (view.y..view.bottom())
        .flat_map(|y| (view.x..view.right()).map(move |x| (x, y)))
        .find(|&(x, y)| shellview::cell_hit(&ex.sv, &sl, x, y) == want)
        .expect("the point in Details")
}

#[test]
fn a_column_title_sorts_on_the_click_not_the_press_in_every_look() {
    use reprisekit::interface::Interface;
    use reprisekit::pointer::Interaction;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(i);
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.set_mode(shellview::Mode::Details);
        let before = ex.sv.sort;
        let (x, y) = details_point(&ex, &ctx, shellview::Hit::Header(1));
        let press = repriseapp::PointerInput::Press {
            x,
            y,
            button: crate::BTN_LEFT,
            time: 0,
            mods: repriseapp::Mods::default(),
        };
        assert!(
            ex.pointer(press, &mut ctx).redraw,
            "{i:?}: the held title draws"
        );
        assert_eq!(ex.sv.header.of(1), Interaction::Pressed, "{i:?}");
        assert_eq!(ex.sv.sort, before, "{i:?}: the press alone sorts nothing");
        let release = repriseapp::PointerInput::Release {
            x,
            y,
            button: crate::BTN_LEFT,
            mods: repriseapp::Mods::default(),
        };
        ex.pointer(release, &mut ctx);
        assert_eq!(
            ex.sv.sort.map(|s| s.0),
            Some(1),
            "{i:?}: the click sorts by Size"
        );
        assert_ne!(
            ex.sv.header.of(1),
            Interaction::Pressed,
            "{i:?}: the title lets go"
        );
    }
}

#[test]
fn a_title_released_off_it_or_a_divider_drag_sorts_nothing() {
    use reprisekit::pointer::Interaction;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Details);
    let before = ex.sv.sort;
    let title = details_point(&ex, &ctx, shellview::Hit::Header(1));
    let view = ex.layout(&ctx).view;
    let below = (title.0, view.bottom() - 30);
    let mods = repriseapp::Mods::default();
    let (x, y) = title;
    ex.pointer(
        repriseapp::PointerInput::Press {
            x,
            y,
            button: crate::BTN_LEFT,
            time: 0,
            mods,
        },
        &mut ctx,
    );
    let (x, y) = below;
    assert!(
        ex.pointer(repriseapp::PointerInput::Motion { x, y }, &mut ctx)
            .draws(),
        "the title lifts as the pointer leaves it"
    );
    assert_eq!(ex.sv.header.of(1), Interaction::Idle);
    ex.pointer(
        repriseapp::PointerInput::Release {
            x,
            y,
            button: crate::BTN_LEFT,
            mods,
        },
        &mut ctx,
    );
    assert_eq!(ex.sv.sort, before, "released off the title");

    let edge = details_point(&ex, &ctx, shellview::Hit::Divider(0));
    let width = ex.sv.columns[0].width;
    click_from(&mut ex, &mut ctx, edge, (edge.0 + 30, edge.1));
    assert!(ex.sv.columns[0].width > width, "the drag widens Name");
    assert_eq!(ex.sv.sort, before, "a divider drag");
}

#[test]
fn a_double_click_on_a_divider_fits_the_column_and_keeps_the_width() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let long = "a name long enough to run well past the Name column.txt";
    std::fs::write(dir.path().join(long), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Details);
    ex.sv.columns[0].width = 60;
    let (x, y) = details_point(&ex, &ctx, shellview::Hit::Divider(0));
    let mods = repriseapp::Mods::default();
    let press = |time| repriseapp::PointerInput::Press {
        x,
        y,
        button: crate::BTN_LEFT,
        time,
        mods,
    };
    let release = repriseapp::PointerInput::Release {
        x,
        y,
        button: crate::BTN_LEFT,
        mods,
    };
    ex.pointer(press(5000), &mut ctx);
    ex.pointer(release, &mut ctx);
    assert_eq!(ex.sv.columns[0].width, 60, "one click leaves the width");
    ex.pointer(press(5100), &mut ctx);
    ex.pointer(release, &mut ctx);
    let rows = shellview::DetailsRows(&ex.sv.entries, &ex.sv.fields);
    let u = ctx.theme.controls().text;
    let px = ctx.theme.fonts.size_px;
    let widest = reprisekit::controls::listview::cells_width(&rows, 0, &ctx.text, px, u);
    assert_eq!(ex.sv.columns[0].width, widest, "the long name shows whole");
    assert_eq!(
        ex.settings.width(Field::Name),
        Some(widest),
        "the fitted width is kept"
    );
}

#[test]
fn a_folder_opens_with_name_wide_enough_for_its_longest_name() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let long = "Screenshot 2026-09-25 01-02-03 of the whole desktop.png";
    std::fs::write(dir.path().join(long), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Details);
    let rows = shellview::DetailsRows(&ex.sv.entries, &ex.sv.fields);
    let u = ctx.theme.controls().text;
    let px = ctx.theme.fonts.size_px;
    let widest = reprisekit::controls::listview::cells_width(&rows, 0, &ctx.text, px, u);
    assert!(widest > 178, "the name needs more than the saved 178 px");
    let name = ex.sv.columns[0].width;
    assert!(
        (179..=widest).contains(&name),
        "Name grows toward {widest}: {name}"
    );
    let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
    assert_eq!(sl.hscroll, None, "the columns fit the window");
    assert!(ex.settings.columns.is_empty(), "opening saves no width");
}

#[test]
fn thumb_buttons_step_back_and_forward() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let mut ctx = test_ctx();
    let top = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(top.clone(), &mut ctx);
    let _ = ex.run(Command::GoTo(Place::Folder(sub.clone())), &mut ctx);
    let thumb = |button| repriseapp::PointerInput::Press {
        x: 0,
        y: 0,
        button,
        time: 0,
        mods: repriseapp::Mods::default(),
    };
    ex.pointer(thumb(0x113), &mut ctx);
    assert_eq!(ex.place, top, "Back returns to the folder above");
    ex.pointer(thumb(0x114), &mut ctx);
    assert_eq!(ex.place, Place::Folder(sub), "Forward returns to sub");
}

#[test]
fn a_covered_window_lets_go_of_its_marquee_and_column_divider() {
    use repriseapp::PointerInput;
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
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
    let press = |x, y| PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 5000,
        mods: repriseapp::Mods::default(),
    };
    let ex = app.inner.as_mut().expect("the window");
    ex.sv.set_mode(shellview::Mode::List);
    let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
    let centre = |i: usize| {
        let c = sl.cells[i];
        (c.x + c.width / 2, c.y + c.height / 2)
    };
    ex.pointer(press(sl.body.right() - 2, sl.body.bottom() - 2), &mut ctx);
    let (x, y) = centre(1);
    ex.pointer(PointerInput::Motion { x, y }, &mut ctx);
    repriseapp::cover(&mut app, MAIN, &ctx);
    let ex = app.inner.as_mut().expect("the window");
    let (x, y) = centre(0);
    ex.pointer(PointerInput::Motion { x, y }, &mut ctx);
    assert_eq!(
        ex.sv.selection.set.len(),
        2,
        "b.txt and c.txt stay selected"
    );
    assert!(ex.sv.marquee.is_none(), "no band is drawn");

    ex.sv.set_mode(shellview::Mode::Details);
    let view = ex.layout(&ctx).view;
    let sl = ex.view_layout(view, &ctx);
    let (x, y) = (view.y..view.bottom())
        .flat_map(|y| (view.x..view.right()).map(move |x| (x, y)))
        .find(|&(x, y)| shellview::cell_hit(&ex.sv, &sl, x, y) == shellview::Hit::Divider(0))
        .expect("the first column's divider");
    let width = ex.sv.columns[0].width;
    ex.pointer(press(x, y), &mut ctx);
    ex.pointer(PointerInput::Motion { x: x + 30, y }, &mut ctx);
    repriseapp::cover(&mut app, MAIN, &ctx);
    let ex = app.inner.as_mut().expect("the window");
    ex.pointer(PointerInput::Motion { x: x + 60, y }, &mut ctx);
    assert_eq!(ex.sv.columns[0].width, width + 30, "Name stays 30 px wider");
    assert_eq!(
        ex.settings.width(Field::Name),
        Some(width + 30),
        "the width is kept"
    );
}

/// A press off an open context menu closes it and lands where it was aimed: the entry under it
/// is selected, so Alt+Enter then shows that entry's sheet rather than the folder's own.
#[test]
fn a_press_off_a_menu_closes_it_and_selects_the_entry_under_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.clear();
    let lay = ex.layout(&ctx);
    let at = (lay.view.x + 300, lay.view.y + 100);
    let menu = crate::menus::background_menu(&ex.menu_state());
    ex.popup = Some(crate::window::Popup::new(at, menu, &ctx, false));
    let sl = ex.view_layout(lay.view, &ctx);
    let cell = sl.cells[0];
    let (x, y) = (cell.x + cell.width / 2, cell.y + cell.height / 2);
    let reply = ex.event(crate::MAIN, press_at(x, y, 5000), &mut ctx);
    ex.event(crate::MAIN, release_at(x, y), &mut ctx);
    assert!(reply.redraw, "the menu's room is repainted");
    assert!(ex.popup.is_none(), "the press closed the menu");
    assert_eq!(ex.sv.selection.single(), Some(0), "and selected the entry");
    ex.properties(&mut ctx);
    assert_eq!(
        ex.props.as_ref().map(|p| p.title()),
        Some("a.txt Properties".to_string())
    );
}

#[test]
fn a_click_after_esc_leaves_the_menu_bar_and_selects_the_entry_under_it() {
    use reprisekit::textedit::keysym;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.clear();
    press(&mut ex, keysym::F10, &mut ctx);
    press(&mut ex, keysym::DOWN, &mut ctx);
    press(&mut ex, keysym::ESCAPE, &mut ctx);
    assert_eq!(ex.bar.active, Some(0), "Esc leaves File lit");
    let lay = ex.layout(&ctx);
    let cell = ex.view_layout(lay.view, &ctx).cells[0];
    let (x, y) = (cell.x + cell.width / 2, cell.y + cell.height / 2);
    let reply = ex.event(crate::MAIN, press_at(x, y, 5000), &mut ctx);
    ex.event(crate::MAIN, release_at(x, y), &mut ctx);
    assert!(reply.redraw, "the bar's title is repainted");
    assert!(!ex.bar.is_active(), "the click left keyboard mode");
    assert_eq!(ex.sv.selection.single(), Some(0), "and selected the entry");
}

#[test]
fn a_focus_loss_leaves_the_menu_bar_s_keyboard_mode() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    press(&mut ex, reprisekit::textedit::keysym::F10, &mut ctx);
    assert!(ex.bar.is_active());
    let reply = ex.event(crate::MAIN, Event::Focus(false), &mut ctx);
    assert!(!ex.bar.is_active(), "the bar's title unlights");
    assert!(reply.redraw);
}

/// A press on Details' `from` title, a motion to `to` (two steps, past the move distance) and
/// the release there.
fn drag_title(ex: &mut Explorer, ctx: &mut Ctx, from: shellview::Hit, to: (i32, i32)) {
    let at = details_point(ex, ctx, from);
    let mods = repriseapp::Mods::default();
    ex.pointer(
        repriseapp::PointerInput::Press {
            x: at.0,
            y: at.1,
            button: crate::BTN_LEFT,
            time: 0,
            mods,
        },
        ctx,
    );
    let half = ((at.0 + to.0) / 2, to.1);
    for (x, y) in [half, to] {
        ex.pointer(repriseapp::PointerInput::Motion { x, y }, ctx);
    }
    ex.pointer(
        repriseapp::PointerInput::Release {
            x: to.0,
            y: to.1,
            button: crate::BTN_LEFT,
            mods,
        },
        ctx,
    );
}

fn titles(ex: &Explorer) -> Vec<String> {
    ex.sv.columns.iter().map(|c| c.title.clone()).collect()
}

#[test]
fn a_dragged_details_title_moves_its_column_and_the_folder_keeps_the_order() {
    use shellview::Field;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Details);
    ex.run(Command::Sort(1), &mut ctx);
    ex.sv.columns[2].width = 130;
    (ex.settings).keep_widths(&ex.sv.fields, &ex.sv.columns);
    let sorted = ex.sv.sort;
    assert_eq!(sorted.map(|s| s.0), Some(1), "sorted by Size");
    // Type's title dropped on the edge between Name and Size.
    let edge = details_point(&ex, &ctx, shellview::Hit::Divider(0));
    drag_title(&mut ex, &mut ctx, shellview::Hit::Header(2), edge);
    assert_eq!(titles(&ex), ["Name", "Type", "Size", "Date Modified"]);
    assert_eq!(
        ex.sv.fields,
        [Field::Name, Field::Kind, Field::Size, Field::Modified]
    );
    assert_eq!(
        ex.sv.sort,
        sorted.map(|(_, asc)| (2, asc)),
        "Size stays sorted"
    );
    assert_eq!(ex.sv.moving, None);
    assert_eq!(
        ex.settings.order,
        [
            "name",
            "track",
            "title",
            "artist",
            "album",
            "length",
            "taken",
            "dimensions",
            "type",
            "size",
            "modified"
        ],
        "the song and picture columns keep their place"
    );
    assert_eq!(
        ex.settings.width(Field::Kind),
        Some(130),
        "Type keeps its width"
    );
    assert_eq!(ex.settings.folder_sort(), ex.sv.sort.unwrap());
    assert!(ex.settings_dirty);

    let saved = ex.settings.clone();
    let place = Place::Folder(dir.path().to_path_buf());
    let again = Explorer::with_settings(place, saved, Vec::new().into(), None, &mut ctx);
    assert_eq!(
        titles(&again),
        titles(&ex),
        "a new window opens in the order"
    );
    assert_eq!(again.sv.fields, ex.sv.fields);
    assert_eq!(again.sv.columns[1].width, 130);
    assert_eq!(again.sv.sort, ex.sv.sort);
}

#[test]
fn a_title_dragged_back_to_its_place_or_cancelled_moves_nothing_and_sorts_nothing() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Details);
    let (before, cols) = (ex.sv.sort, titles(&ex));
    let size = details_point(&ex, &ctx, shellview::Hit::Header(1));
    let home = (size.0 + 2 * reprisekit::controls::listview::MOVE_PX, size.1);
    drag_title(&mut ex, &mut ctx, shellview::Hit::Header(1), home);
    assert_eq!((ex.sv.sort, titles(&ex)), (before, cols.clone()));
    assert!(!ex.settings_dirty, "nothing to save");

    let edge = details_point(&ex, &ctx, shellview::Hit::Divider(3));
    let at = details_point(&ex, &ctx, shellview::Hit::Header(1));
    let mods = repriseapp::Mods::default();
    ex.pointer(
        repriseapp::PointerInput::Press {
            x: at.0,
            y: at.1,
            button: crate::BTN_LEFT,
            time: 0,
            mods,
        },
        &mut ctx,
    );
    let to = repriseapp::PointerInput::Motion {
        x: edge.0,
        y: edge.1,
    };
    assert!(ex.pointer(to, &mut ctx).redraw, "the title follows");
    assert!(ex.sv.moving.is_some_and(|m| m.live));
    let escape = repriseapp::KeyInput {
        sym: reprisekit::textedit::keysym::ESCAPE,
        utf8: None,
        mods,
        edit: None,
    };
    ex.key(escape, &mut ctx);
    assert_eq!(ex.sv.moving, None, "Esc drops it");
    let release = repriseapp::PointerInput::Release {
        x: edge.0,
        y: edge.1,
        button: crate::BTN_LEFT,
        mods,
    };
    ex.pointer(release, &mut ctx);
    assert_eq!(
        (ex.sv.sort, titles(&ex)),
        (before, cols),
        "Esc moved nothing"
    );
}

#[test]
fn a_held_title_drops_where_it_was_when_the_listing_or_the_mode_changes() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let hold = |ex: &mut Explorer, ctx: &mut Ctx| {
        ex.sv.set_mode(shellview::Mode::Details);
        let edge = details_point(ex, ctx, shellview::Hit::Divider(0));
        let at = details_point(ex, ctx, shellview::Hit::Header(2));
        let press = repriseapp::PointerInput::Press {
            x: at.0,
            y: at.1,
            button: crate::BTN_LEFT,
            time: 0,
            mods: repriseapp::Mods::default(),
        };
        ex.pointer(press, ctx);
        let to = repriseapp::PointerInput::Motion {
            x: edge.0,
            y: edge.1,
        };
        ex.pointer(to, ctx);
        assert!(ex.sv.moving.is_some_and(|m| m.live), "Type held");
    };
    hold(&mut ex, &mut ctx);
    assert!(ex.set_columns(&Place::Computer));
    assert_eq!(ex.sv.moving, None, "Computer's columns drop it");
    assert!(ex.set_columns(&Place::Folder(dir.path().to_path_buf())));
    hold(&mut ex, &mut ctx);
    ex.run(Command::Mode(shellview::Mode::List), &mut ctx);
    assert_eq!(ex.sv.moving, None, "List view drops it");
}

#[test]
fn a_column_dragged_in_the_bins_columns_saves_nothing() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Details);
    ex.sv.columns = shellview::bin_columns();
    ex.sv.fields = shellview::bin_fields();
    let saved = ex.settings.clone();
    let edge = details_point(&ex, &ctx, shellview::Hit::Divider(0));
    drag_title(&mut ex, &mut ctx, shellview::Hit::Header(4), edge);
    assert_eq!(ex.sv.fields[1], shellview::Field::Kind, "Type moved");
    assert_eq!(ex.settings, saved);
    assert!(!ex.settings_dirty);
}

#[test]
fn a_right_click_on_a_column_title_lists_the_columns_and_fits_them() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let long = "a name long enough to run well past the Name column.txt";
    std::fs::write(dir.path().join(long), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Details);
    ex.sv.columns[0].width = 60;
    let (x, y) = details_point(&ex, &ctx, shellview::Hit::Header(2));
    ex.pointer(
        repriseapp::PointerInput::Press {
            x,
            y,
            button: crate::BTN_RIGHT,
            time: 0,
            mods: repriseapp::Mods::default(),
        },
        &mut ctx,
    );
    let popup = ex.popup.as_ref().expect("the column menu opens");
    let rows: Vec<(String, bool, bool)> = (popup.tree().items().iter())
        .filter_map(|it| match it {
            reprisekit::controls::menu::MenuItem::Entry {
                label,
                checked,
                enabled,
                ..
            } => Some((label.clone(), *checked, *enabled)),
            _ => None,
        })
        .collect();
    let row = |l: &str, checked, enabled| (l.to_string(), checked, enabled);
    assert_eq!(
        rows,
        [
            row("Name", true, false),
            row("Size", true, true),
            row("Type", true, true),
            row("Date Modified", true, true),
            row("Size Column to Fit", false, true),
            row("Size All Columns to Fit", false, true),
            row("More...", false, true),
        ]
    );
    assert_eq!(
        popup.menu().command(&[1]),
        Command::ToggleColumn(Field::Size)
    );
    assert_eq!(popup.menu().command(&[8]), Command::ChooseDetails);
    let (fit, fit_all) = (popup.menu().command(&[5]), popup.menu().command(&[6]));
    assert_eq!(fit, Command::FitColumn(2), "the column clicked");
    assert_eq!(fit_all, Command::FitAllColumns);
    ex.popup = None;
    ex.run(fit_all, &mut ctx);
    assert!(ex.sv.columns[0].width > 60, "Name fits the long name");
}

#[test]
fn a_header_menu_tick_hides_a_folder_column_and_a_new_window_keeps_it_hidden() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Details);
    ex.run(Command::Sort(1), &mut ctx);
    assert_eq!(ex.settings.sort_field(), Some(Field::Size));
    ex.sv.columns[2].width = 123;
    ex.run(Command::ToggleColumn(Field::Size), &mut ctx);
    assert_eq!(ex.sv.fields, [Field::Name, Field::Kind, Field::Modified]);
    assert_eq!(ex.sv.columns.len(), 3);
    assert_eq!(ex.sv.columns[1].width, 123, "Type keeps its width");
    assert_eq!(
        ex.sv.sort,
        Some((0, true)),
        "the hidden sort column sorts by Name"
    );
    assert_eq!(ex.settings.sort_field(), Some(Field::Name));
    assert!(ex.settings_dirty);
    let rows = ex.header_rows();
    assert_eq!(rows.len(), 4, "a hidden column stays on the menu");
    assert!(!rows[1].shown && rows[1].toggles == Some(Field::Size));
    assert!(rows[0].toggles.is_none(), "Name never hides");
    assert!(!ex.toggle_column(Field::Name));
    assert_eq!(
        ex.menu_state().sort_cols,
        [Some(0), None, Some(1), Some(2)],
        "Arrange Icons By greys the hidden Size"
    );

    let again = Explorer::with_settings(
        Place::Folder(dir.path().to_path_buf()),
        ex.settings.clone(),
        Vec::new().into(),
        None,
        &mut ctx,
    );
    assert_eq!(again.sv.fields, [Field::Name, Field::Kind, Field::Modified]);

    ex.run(Command::ToggleColumn(Field::Size), &mut ctx);
    assert_eq!(
        ex.sv.fields,
        shellview::details_fields(),
        "Size shows where it stood"
    );
}

#[test]
fn a_title_dragged_past_a_hidden_column_keeps_its_place_in_the_order() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.set_mode(shellview::Mode::Details);
    ex.run(Command::ToggleColumn(Field::Size), &mut ctx);
    ex.move_column(2, 1);
    assert_eq!(ex.sv.fields, [Field::Name, Field::Modified, Field::Kind]);
    assert_eq!(
        ex.settings.folder_order(),
        [Field::Name, Field::Size, Field::Modified, Field::Kind]
    );
}

#[test]
fn the_bins_header_menu_keeps_its_columns_fixed() {
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::RecycleBin, &mut ctx);
    ex.sv.columns = shellview::bin_columns();
    ex.sv.fields = shellview::bin_fields();
    assert!(
        ex.header_rows()
            .iter()
            .all(|r| r.shown && r.toggles.is_none())
    );
    assert!(!ex.toggle_column(Field::Size));
    assert_eq!(ex.sv.fields, shellview::bin_fields());
    ex.run(Command::ChooseDetails, &mut ctx);
    assert!(ex.dialogs.up().is_none(), "Choose Details is a folder's");
}

#[test]
fn ctrl_wheel_over_the_view_steps_the_view_mode_and_eats_its_scroll() {
    use repriseapp::{Event, Mods, PointerInput};
    use reprisekit::classic::widgets::{Axis, BarHit};
    use reprisekit::controls::shellview::Mode;
    let dir = tempfile::tempdir().expect("a temp dir");
    for i in 0..40 {
        std::fs::write(dir.path().join(format!("f{i}.txt")), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.run(Command::Mode(Mode::Details), &mut ctx);
    let view = ex.layout(&ctx).view;
    let (x, y) = (view.x + view.width / 2, view.y + view.height / 2);
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    // As the host sends a turn: the Wheel, then a Scroll only for whole rows.
    let turn = |ex: &mut Explorer, ctx: &mut Ctx, v: i32, mods: Mods| {
        let rows = v / 40;
        let wheel = PointerInput::Wheel {
            x,
            y,
            v120: (0, v),
            lines: (0, rows),
            mods,
        };
        ex.event(MAIN, Event::Pointer(wheel), ctx);
        let scroll = PointerInput::Scroll { x, y, rows };
        (rows != 0).then(|| ex.event(MAIN, Event::Pointer(scroll), ctx).redraw)
    };

    assert_eq!(
        turn(&mut ex, &mut ctx, -120, ctrl),
        Some(false),
        "the scroll is dropped"
    );
    assert_eq!(ex.sv.mode, Mode::List);
    turn(&mut ex, &mut ctx, -240, ctrl);
    assert_eq!(ex.sv.mode, Mode::Tiles);
    turn(&mut ex, &mut ctx, 60, ctrl);
    assert_eq!(ex.sv.mode, Mode::Tiles, "half a notch");
    turn(&mut ex, &mut ctx, 60, ctrl);
    assert_eq!(ex.sv.mode, Mode::Icons);
    turn(&mut ex, &mut ctx, 60, ctrl);
    turn(&mut ex, &mut ctx, -120, ctrl);
    assert_eq!(ex.sv.mode, Mode::Tiles, "a turn back drops the half notch");
    turn(&mut ex, &mut ctx, -600, ctrl);
    assert_eq!(ex.sv.mode, Mode::LargeThumbnails, "stops at the largest");
    assert_eq!(ex.settings.view.as_deref(), Some("large-thumbnails"));

    assert_eq!(
        turn(&mut ex, &mut ctx, 120, Mods::default()),
        Some(true),
        "a plain turn scrolls"
    );
    assert_eq!(ex.sv.mode, Mode::LargeThumbnails);

    assert_eq!(
        turn(&mut ex, &mut ctx, 30, ctrl),
        None,
        "under a row: no scroll"
    );
    let touchpad = PointerInput::Scroll { x, y, rows: 1 };
    assert!(
        ex.event(MAIN, Event::Pointer(touchpad), &mut ctx).redraw,
        "a touchpad scroll after it scrolls"
    );

    ex.resizing = Some((0, 0, 100));
    assert_eq!(
        turn(&mut ex, &mut ctx, 120, ctrl),
        Some(true),
        "a held column: the turn scrolls"
    );
    assert_eq!(ex.sv.mode, Mode::LargeThumbnails);

    ex.resizing = None;
    ex.thumb.press(Axis::Vertical, BarHit::Thumb(4));
    turn(&mut ex, &mut ctx, 120, ctrl);
    assert_eq!(
        ex.sv.mode,
        Mode::LargeThumbnails,
        "a held thumb: the mode stays"
    );
}

#[test]
fn a_narrow_window_folds_the_toolbar_under_a_more_button_whose_menu_runs_the_rest() {
    use reprisekit::controls::menu::MenuItem;
    use reprisekit::controls::toolbar;
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx().with_size((160, 300));
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let band = ex.layout(&ctx).toolbar.expect("the toolbar");
    let fit = crate::window::toolbar_fit(&ex, band, &ctx);
    let more = fit.more.expect("the buttons past the room fold");
    assert!(more.right() <= 160, "» {more:?} in the window");
    assert!(
        fit.rects.last().is_none_or(|r| r.right() <= more.x),
        "the shown buttons end before the »"
    );
    assert_eq!(
        crate::window::search_field(&ex, &ctx),
        None,
        "no Search field past the »"
    );

    let (x, y) = (more.x + more.width / 2, more.y + more.height / 2);
    ex.pointer(repriseapp::PointerInput::Motion { x, y }, &mut ctx);
    assert!(ex.toolbar.more_hot, "the » lights under the pointer");
    let Event::Pointer(press) = press_at(x, y, 5000) else {
        unreachable!()
    };
    ex.pointer(press, &mut ctx);
    assert!(ex.more_held(), "the » shows held");
    let folded: Vec<usize> = fit.folded(&ex.toolbar).collect();
    let m = ex.popup.as_ref().expect("the » menu is up").menu();
    let rows: Vec<(String, bool)> = (m.items().iter())
        .map(|item| match item {
            MenuItem::Entry { label, checked, .. } => (label.clone(), *checked),
            _ => panic!("a separator in the » menu"),
        })
        .collect();
    let names: Vec<(String, bool)> = (folded.iter())
        .map(|&i| {
            (
                toolbar::name(&ex.toolbar, i, &[]).unwrap(),
                ex.toolbar.latched == Some(i),
            )
        })
        .collect();
    assert_eq!(
        rows, names,
        "a row for each folded button, Folders checked while it is open"
    );
    let at = |id| {
        folded.iter().position(|&i| matches!(&ex.toolbar.items[i], toolbar::Item::Button { id: b, .. } | toolbar::Item::DropButton { id: b, .. } if *b == id))
    };
    let folders = at(toolbar::FOLDERS).expect("Folders folds");
    assert_eq!(m.command(&[folders]), Command::ToggleFolders);
    let views = at(toolbar::VIEWS).expect("Views folds");
    let modes: Vec<Command> = (0..5).map(|k| m.command(&[views, k])).collect();
    assert!(
        modes.iter().all(|c| matches!(c, Command::Mode(_))),
        "Views opens the modes: {modes:?}"
    );
    let Event::Pointer(release) = release_at(x, y) else {
        unreachable!()
    };
    ex.pointer(release, &mut ctx);
    assert!(
        ex.more_held(),
        "let go, the » stays held while its menu is open"
    );
    let Event::Pointer(again) = press_at(x, y, 5400) else {
        unreachable!()
    };
    ex.pointer(again, &mut ctx);
    ex.pointer(release, &mut ctx);
    assert!(ex.popup.is_none(), "a click on the » closes its menu");
    assert!(!ex.more_held(), "closed, the » is up again");
}

#[test]
fn a_click_on_the_views_drop_closes_the_menu_it_opened() {
    use reprisekit::controls::toolbar;
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let band = ex.layout(&ctx).toolbar.expect("the toolbar");
    let fit = crate::window::toolbar_fit(&ex, band, &ctx);
    let views = (ex.toolbar.items.iter())
        .position(|it| matches!(it, toolbar::Item::DropButton { id, .. } if *id == toolbar::VIEWS))
        .expect("the Views button");
    let r = fit.rects[views];
    let (x, y) = (r.right() - 3, r.y + r.height / 2);
    let click = |ex: &mut Explorer, ctx: &mut Ctx, time| {
        for ev in [press_at(x, y, time), release_at(x, y)] {
            let Event::Pointer(p) = ev else {
                unreachable!()
            };
            ex.pointer(p, ctx);
        }
    };
    click(&mut ex, &mut ctx, 5000);
    let popup = ex.popup.as_ref().expect("the Views drop opens its menu");
    assert_eq!(popup.from_tool, Some(toolbar::Hit::Item(views)));
    click(&mut ex, &mut ctx, 5400);
    assert!(ex.popup.is_none(), "a second click closes it");
}
