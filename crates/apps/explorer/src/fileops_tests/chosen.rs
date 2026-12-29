//! What the person picked while a job ran is what the next command takes.

use super::into_zip::{zip_beside, zip_holds, zip_view};
use super::*;
use repriseapp::{Actions, DragAction, DropId, Dropped};
use repriseapp::{Event, MAIN, PointerInput};
use reprisebus::testsession::TestDir as _;
use reprisefs::dropdata::Dropped as Uri;
use reprisekit::controls::form;
use reprisekit::textedit::{TextEdit, keysym};

/// Starts a job that ends once what it holds is let go and the window woke.
type Start = fn(&mut Explorer, &mut Ctx) -> Option<Held>;
type Pick = fn(&mut Explorer, &mut Ctx);

fn at(ex: &Explorer, name: &str) -> usize {
    ex.items.iter().position(|it| it.name == name).unwrap_or_else(|| panic!("{name} is listed"))
}

fn centre(ex: &Explorer, name: &str, ctx: &Ctx) -> (i32, i32) {
    let c = ex.view_layout(ex.layout(ctx).view, ctx).cells[at(ex, name)];
    (c.x + c.width / 2, c.y + c.height / 2)
}

fn press_on(ex: &mut Explorer, name: &str, button: u32, ctx: &mut Ctx) {
    press_at_point(ex, centre(ex, name, ctx), button, ctx);
}

fn press_at_point(ex: &mut Explorer, (x, y): (i32, i32), button: u32, ctx: &mut Ctx) {
    let mods = Default::default();
    ex.event(MAIN, Event::Pointer(PointerInput::Press { x, y, button, time: 0, mods }), ctx);
    ex.event(MAIN, Event::Pointer(PointerInput::Release { x, y, button, mods }), ctx);
}

fn pick_old(ex: &mut Explorer, ctx: &mut Ctx) {
    press_on(ex, "old.txt", crate::BTN_LEFT, ctx);
}

fn type_key(ex: &mut Explorer, c: char, ctx: &mut Ctx) {
    let key = repriseapp::KeyInput::pressed(c as u32, Some(&c.to_string()), Default::default());
    ex.event(MAIN, Event::Key(key), ctx);
}

fn paste(ex: &mut Explorer, ctx: &mut Ctx) -> Option<Held> {
    let src = ex.place.path().expect("a folder").with_file_name("src/made.txt");
    let held = Some(Held::reads(ex));
    ex.run(Command::Paste, ctx);
    ex.pasted(FileClip { cut: false, paths: vec![src] }, ctx);
    held
}

fn paste_picture(ex: &mut Explorer, ctx: &mut Ctx) -> Option<Held> {
    use reprisefs::stillfile::{Pixels, PngLevel, Still, encode};
    ex.begin_paste(false, ctx);
    let png = encode(Pixels::Rgb(&[255, 0, 0]), 1, 1, &Still::Png(PngLevel::Fast));
    ex.pasted_image(png.expect("a PNG"), ctx);
    Some(Held::reads(ex))
}

fn drop_link(ex: &mut Explorer, ctx: &mut Ctx) -> Option<Held> {
    let body = ex.view_layout(ex.layout(ctx).view, ctx).body;
    let (x, y) = (body.right() - 2, body.bottom() - 2);
    ex.event(MAIN, Event::DragLanded { x, y, drop: DropId(0) }, ctx);
    let held = Some(Held::reads(ex));
    let link = Uri::Url { url: "https://example.org/".into(), title: Some("made".into()) };
    let (data, action) = (Dropped::Uris(vec![link]), DragAction::Copy);
    let drop = Event::DragDrop { x, y, data, action, source: Actions::ALL, drop: DropId(0) };
    ex.event(MAIN, drop, ctx);
    held
}

fn extract(ex: &mut Explorer, ctx: &mut Ctx) -> Option<Held> {
    press_on(ex, "a.zip", crate::BTN_LEFT, ctx);
    ex.run(Command::Extract { here: false }, ctx);
    None
}

fn name_old(ex: &mut Explorer, name: &str, ctx: &mut Ctx) -> Option<Held> {
    pick_old(ex, ctx);
    ex.run(Command::Rename, ctx);
    ex.sv.edit.as_mut().expect("the rename box").1 = TextEdit::new(name, false);
    None
}

/// The Folders tree on the folder sub, with other beside it.
fn sub_in_tree(ex: &mut Explorer, ctx: &mut Ctx) {
    let dir = ex.place.path().expect("a folder");
    let sub = dir.folder("sub");
    dir.folder("other");
    // The temp dir's name starts with a dot.
    ex.folders.show_hidden = true;
    ex.build_tree(ctx);
    ex.tree_follow(&Place::Folder(sub), ctx);
}

fn name_node(ex: &mut Explorer, name: &str, ctx: &mut Ctx) -> Option<Held> {
    sub_in_tree(ex, ctx);
    name_followed(ex, name, ctx)
}

fn name_shown(ex: &mut Explorer, ctx: &mut Ctx) -> Option<Held> {
    ex.folders.show_hidden = true;
    ex.build_tree(ctx);
    ex.tree_follow(&ex.place.clone(), ctx);
    name_followed(ex, "made", ctx)
}

fn name_followed(ex: &mut Explorer, name: &str, ctx: &mut Ctx) -> Option<Held> {
    ex.focus = Focus::Tree;
    ex.event(MAIN, key_event(keysym::F2), ctx);
    ex.tree.edit.as_mut().expect("the tree's rename box").1 = TextEdit::new(name, false);
    None
}

fn press_node(ex: &mut Explorer, name: &str, button: u32, ctx: &mut Ctx) {
    let place = Place::Folder(ex.place.path().expect("a folder").join(name));
    let ((x, y), _) = crate::drag::tests::tree_point(ex, ctx, &place);
    press_at_point(ex, (x, y), button, ctx);
}

fn rename(ex: &mut Explorer, ctx: &mut Ctx) -> Option<Held> {
    name_old(ex, "made.txt", ctx);
    let held = Some(Held::reads(ex));
    ex.event(MAIN, enter(), ctx);
    held
}

fn rename_several(ex: &mut Explorer, ctx: &mut Ctx) -> Option<Held> {
    ex.sv.selection.set = [at(ex, "a.zip"), at(ex, "old.txt")].into();
    ex.run(Command::Rename, ctx);
    crate::rename::tests::folders_read(ex, ctx);
    for (id, text) in [("find", "old"), ("with", "made")] {
        crate::rename::tests::type_into(ex, id, text, ctx);
    }
    ex.dialog_outcome(form::Event::Default, ctx);
    None
}

fn undo_delete(ex: &mut Explorer, ctx: &mut Ctx) -> Option<Held> {
    pick_old(ex, ctx);
    ex.run(Command::Delete { erase: false }, ctx);
    ex.finish_puts(ctx);
    ex.run(Command::Undo, ctx);
    super::delete::until_undo_runs(ex, ctx);
    None
}

#[test]
fn delete_takes_what_was_picked_while_a_job_ran_and_not_what_the_job_made() {
    let click: Pick = |ex, ctx| press_on(ex, "keep.txt", crate::BTN_LEFT, ctx);
    let menu: Pick = |ex, ctx| {
        press_on(ex, "keep.txt", crate::BTN_RIGHT, ctx);
        assert!(ex.popup.is_some());
    };
    let right: Pick = |ex, ctx| press_on(ex, "keep.txt", crate::BTN_RIGHT, ctx);
    let typed: Pick = |ex, ctx| type_key(ex, 'k', ctx);
    let rested: Pick = |ex, ctx| {
        ex.folders.single_click = true;
        for name in ["old.txt", "keep.txt"] {
            let (x, y) = centre(ex, name, ctx);
            ex.event(MAIN, Event::Pointer(PointerInput::Motion { x, y }), ctx);
        }
        let since = ex.hover.expect("the pointer rests on it").since;
        ex.tip_tick(since + std::time::Duration::from_secs(1), ctx);
    };
    let kept_and_paste: Start = |ex, ctx| {
        press_on(ex, "keep.txt", crate::BTN_LEFT, ctx);
        paste(ex, ctx)
    };
    let new: Start = |ex, ctx| {
        let held = Some(Held::reads(ex));
        ex.run(Command::NewFolder, ctx);
        held
    };
    let same: Start = |ex, ctx| name_old(ex, "old.txt", ctx);
    let made: Start = |ex, ctx| name_old(ex, "made.txt", ctx);
    // It sorts first, so keep.txt moves down.
    let first: Start = |ex, ctx| name_old(ex, "0.txt", ctx);
    let first_late: Start = |ex, ctx| {
        name_old(ex, "0.txt", ctx);
        Some(Held::reads(ex))
    };
    let named_new: Start = |ex, ctx| {
        ex.run(Command::NewFolder, ctx);
        wake_until(ex, ctx, |ex| ex.renaming());
        None
    };
    let first_node: Start = |ex, ctx| name_node(ex, "made", ctx);
    let last_node: Start = |ex, ctx| name_node(ex, "with", ctx);
    let shown_late: Start = |ex, ctx| {
        name_shown(ex, ctx);
        Some(Held::reads(ex))
    };
    let rows: [(&str, bool, Start, Pick); 24] = [
        ("a paste, clicked", false, paste, click),
        ("a paste, its menu open", false, paste, menu),
        ("a paste, its name typed", false, paste, typed),
        ("a paste, rested on", false, paste, rested),
        ("a paste, selected before and clicked again", false, kept_and_paste, click),
        ("a paste, selected before and rested on again", false, kept_and_paste, rested),
        ("a pasted picture", false, paste_picture, click),
        ("New", false, new, click),
        ("a dropped link", false, drop_link, click),
        ("an extraction", false, extract, click),
        ("a rename", false, rename, click),
        ("a rename of several", false, rename_several, click),
        ("Undo of a Delete", false, undo_delete, click),
        ("New in a compressed folder", true, new, click),
        ("a name typed, its box ended by the click", false, first, click),
        ("a name typed, ended by the click and there later", false, first_late, click),
        ("a name left as it was, ended by the click", false, same, click),
        ("a name typed, its box ended by the menu", false, made, menu),
        ("a name typed, ended by a right click and there first", false, first, right),
        ("a name typed, ended by the menu and there later", false, first_late, menu),
        ("a new folder's name, ended by the click", false, named_new, click),
        ("a name typed in the tree, ended by the click", false, first_node, click),
        ("the shown folder's name, ended by the click", false, name_shown, click),
        ("the shown folder's name, there after the click", false, shown_late, click),
    ];
    let taken: Start = |ex, ctx| name_old(ex, "keep.txt", ctx);
    let ending: Start = |ex, ctx| name_old(ex, "old.md", ctx);
    let nowhere: Pick = |ex, ctx| {
        let body = ex.view_layout(ex.layout(ctx).view, ctx).body;
        let at = (body.right() - 2, body.bottom() - 2);
        press_at_point(ex, at, crate::BTN_LEFT, ctx);
    };
    let asked: Pick = |ex, ctx| {
        let old = ex.selection_paths();
        press_on(ex, "keep.txt", crate::BTN_LEFT, ctx);
        assert!(ex.dialog().is_some());
        assert_eq!(ex.selection_paths(), old);
        ex.dismiss_up(ctx);
        ex.event(MAIN, key_event_escape(), ctx);
    };
    let beside_tree: Start = |ex, ctx| {
        sub_in_tree(ex, ctx);
        name_old(ex, "0.txt", ctx)
    };
    let node: Pick = |ex, ctx| press_node(ex, "other", crate::BTN_LEFT, ctx);
    let node_menu: Pick = |ex, ctx| {
        press_node(ex, "other", crate::BTN_RIGHT, ctx);
        assert!(ex.popup.is_some());
    };
    let others: [(&str, bool, Start, Pick, &str); 6] = [
        ("a name typed, ended by a click on nothing", false, first, nowhere, ""),
        ("a taken name, ended by the click", false, taken, asked, "old.txt"),
        ("another ending, ended by the click", false, ending, asked, "old.txt"),
        ("a name typed, ended by a click in the tree", false, beside_tree, node, "other"),
        ("a name typed in the tree, ended by a click there", false, first_node, node, "other"),
        ("a name typed in the tree, ended by a menu there", false, last_node, node_menu, "other"),
    ];
    let rows = rows.map(|(row, in_zip, start, pick)| (row, in_zip, start, pick, "keep.txt"));
    let mut wrong = Vec::new();
    for (row, in_zip, start, pick, gone) in rows.into_iter().chain(others) {
        let home = OwnBin::new();
        home.recycle_bin("confirm = false\n");
        repriseapp::fake_clipboard(|c| (c.files, c.image) = (true, false));
        let mut ctx = test_ctx();
        let files = [("keep.txt", "keep"), ("old.txt", "old")];
        let zipped = [files[0], files[1], ("made.txt", "made")];
        let (_t, zip, mut ex) = zip_beside(&zipped, &files, &mut ctx);
        if in_zip {
            ex = zip_view(&zip, "", &mut ctx);
            wake_until(&mut ex, &mut ctx, |ex| !ex.items.is_empty());
        }
        ex.undos = reprisefs::undo::SharedUndo::at(home.path().join("reprise-undo"));
        ex.focus = Focus::View;
        ex.keyboard = true;
        // Some rows rename the folder itself.
        let dir = zip.parent().expect("its folder");
        let dirs = [dir.to_path_buf(), dir.with_file_name("made")];
        let names = || match in_zip {
            true => zip_holds(&zip).into_iter().map(|(name, _)| name).collect(),
            false => {
                let dir = dirs.iter().find(|dir| dir.is_dir()).expect("the folder");
                crate::rename::tests::names(dir)
            }
        };

        let held = start(&mut ex, &mut ctx);
        assert!(ex.busy() || ex.renaming(), "{row}: the job runs or the name is typed");
        pick(&mut ex, &mut ctx);
        if let Some(held) = held {
            held.let_go(&mut ex);
        }
        wake_until(&mut ex, &mut ctx, |ex| !ex.busy() && ex.reading.is_none());
        let mut left: Vec<String> = names();
        match ex.popup.is_some() {
            true => type_key(&mut ex, 'd', &mut ctx),
            false => _ = ex.event(MAIN, key_event(keysym::DELETE), &mut ctx),
        }
        if ex.dialog().is_some() {
            ex.event(ex.dialog_win(), alt('y'), &mut ctx);
        }
        wake_until(&mut ex, &mut ctx, |ex| !ex.busy());
        left.retain(|name| name != gone);
        let now = names();
        if now != left {
            wrong.push(format!("{row}: {now:?} is there and not {left:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_listing_that_lands_after_a_pick_selects_nothing_for_delete_to_take() {
    let up: Pick = |ex, ctx| _ = ex.run(Command::Up, ctx);
    let tab: Pick = |ex, ctx| _ = ex.run(Command::NextTab { back: true }, ctx);
    for (row, go) in [("Up", up), ("the tab before", tab)] {
        let home = OwnBin::new();
        home.recycle_bin("confirm = false\n");
        let dir = home.folder();
        let (sub, other) = (dir.join("sub"), dir.join("other"));
        for d in [&sub, &other] {
            d.file("keep.txt", "keep");
        }
        let (mut ctx, mut ex) = folder_window(&other);
        ex.select_paths(&[other.join("keep.txt")]);
        ex.run(Command::NewTab, &mut ctx);
        ex.go(Place::Folder(sub.clone()), &mut ctx);
        (ex.focus, ex.keyboard) = (Focus::View, true);

        let held = Held::listings(&mut ex);
        go(&mut ex, &mut ctx);
        press_on(&mut ex, "keep.txt", crate::BTN_LEFT, &mut ctx);
        held.let_go(&mut ex);
        wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
        assert_ne!(ex.place, Place::Folder(sub.clone()), "{row}");
        ex.event(MAIN, key_event(keysym::DELETE), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| !ex.busy());
        assert!(sub.join("keep.txt").exists() && other.join("keep.txt").exists(), "{row}");
    }
}

#[test]
fn a_taken_name_refused_behind_a_paste_that_still_reads_ends_the_press() {
    let (_t, src, dest) =
        two_folders(&[("keep.txt", "new")], &[("keep.txt", "keep"), ("old.txt", "old")]);
    let (mut ctx, mut ex) = folder_window(&dest);
    let checking = Held::reads(&mut ex);
    ex.put_all(&[src.join("keep.txt")], &dest, DropOp::Copy, None, &mut ctx);
    let _statting = Held::reads(&mut ex);
    drop(checking);
    wake_until(&mut ex, &mut ctx, |ex| ex.clashing.is_empty());
    assert!(ex.reading());

    name_old(&mut ex, "keep.txt", &mut ctx);
    press_on(&mut ex, "keep.txt", crate::BTN_LEFT, &mut ctx);
    assert!(ex.renaming() && ex.boxes_waiting() == 1);
    assert_eq!(ex.selection_paths(), [dest.join("old.txt")]);
}
