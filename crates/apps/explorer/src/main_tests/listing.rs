use super::*;
use reprisebus::testsession::TestDir as _;
use reprisefs::search::Unsearchable;
use std::sync::RwLock;

#[test]
fn a_refresh_keeps_the_selection_when_its_index_moves() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    let c = ex.items.iter().position(|it| it.name == "c.txt").expect("c.txt");
    ex.sv.selection.set_only(Some(c));

    dir.file("a.txt", "x");
    ex.refresh(&mut ctx);

    let c = ex.items.iter().position(|it| it.name == "c.txt").expect("c.txt");
    assert_eq!(ex.sv.selection.set.iter().copied().collect::<Vec<_>>(), [c]);
}

/// The names selected, in listing order.
fn picked(ex: &Explorer) -> Vec<&str> {
    let name = |&i: &usize| ex.items[i].name.as_str();
    ex.sv.selection.set.iter().map(name).collect()
}

/// A folder of the folders `names`, `chosen` selected and the list holding the keyboard.
fn folders(
    names: &[&str],
    chosen: &[&str],
    ctx: &mut Ctx,
) -> (tempfile::TempDir, std::path::PathBuf, Explorer) {
    let top = tempfile::tempdir().expect("a temp dir");
    let dir = top.path().join("shown");
    for name in names {
        std::fs::create_dir_all(dir.join(name)).expect("mkdir");
    }
    let mut ex = test_explorer(Place::Folder(dir.clone()), ctx);
    ex.focus = Focus::View;
    ex.keyboard = true;
    let chosen: Vec<_> = chosen.iter().map(|n| dir.join(n)).collect();
    ex.select_paths(&chosen);
    (top, dir, ex)
}

#[test]
fn an_entry_another_program_removed_leaves_nothing_for_a_key_to_act_on() {
    let mut ctx = test_ctx();
    let (_top, dir, mut ex) = folders(&["Apple", "Box", "Crate"], &["Box"], &mut ctx);
    ex.context_menu_key(&mut ctx);
    assert!(ex.popup.is_some());
    std::fs::remove_dir(dir.join("Box")).expect("rmdir");
    ex.refresh(&mut ctx);
    assert!(ex.popup.is_none(), "no row acts on nothing");
    assert_eq!(picked(&ex), [""; 0]);
    let near = ex.sv.selection.focus.map(|i| ex.items[i].name.as_str());
    assert_eq!(near, Some("Crate"), "the keyboard stays near");

    let place = ex.place.clone();
    let held = |ctrl, shift| repriseapp::Mods { ctrl, shift, ..Default::default() };
    for (sym, mods) in [
        (keysym::DELETE, held(false, false)),
        (keysym::DELETE, held(false, true)),
        (keysym::RETURN, held(false, false)),
        (keysym::F2, held(false, false)),
        (u32::from(b'x'), held(true, false)),
    ] {
        let mut key = key_in(sym);
        key.mods = mods;
        let r = ex.event(crate::MAIN, repriseapp::Event::Key(key), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert!(ex.dialog().is_none(), "{sym:#x} asks nothing");
        assert!(!ex.renaming() && ex.place == place, "{sym:#x}");
        assert!(r.copy_files.is_none() && r.spawn.is_empty(), "{sym:#x}");
        assert_eq!(picked(&ex), [""; 0], "{sym:#x}");
    }

    let down = repriseapp::Event::Key(key_in(keysym::DOWN));
    ex.event(crate::MAIN, down, &mut ctx);
    assert_eq!(picked(&ex), ["Crate"]);
    let enter = repriseapp::Event::Key(key_in(keysym::RETURN));
    ex.event(crate::MAIN, enter, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.place == Place::Folder(dir.join("Crate")));
}

#[test]
fn the_rest_of_a_selection_stays_when_another_program_removes_one_of_it() {
    let mut ctx = test_ctx();
    let names = ["Apple", "Box", "Crate"];
    let (_top, dir, mut ex) = folders(&names, &["Apple", "Box"], &mut ctx);
    ex.context_menu_key(&mut ctx);
    std::fs::remove_dir(dir.join("Box")).expect("rmdir");
    ex.refresh(&mut ctx);
    assert_eq!(picked(&ex), ["Apple"]);
    assert!(ex.popup.is_some(), "its menu stays");
}

#[test]
fn an_entry_this_window_removed_hands_its_selection_on_whichever_report_comes_first() {
    use reprisefs::ops::DropOp;
    let names = ["Apple", "Box", "Crate", "Drum"];
    for moved in [false, true] {
        for (gone, next) in [(["Apple", "Box"], "Crate"), (["Crate", "Drum"], "Box")] {
            for order in ["report", "listing", "late listing"] {
                let mut ctx = test_ctx();
                let (top, dir, mut ex) = folders(&names, &gone, &mut ctx);
                ex.watch = None;
                let paths = gone.map(|n| dir.join(n));
                let late = (order == "late listing").then(|| Held::listings(&mut ex));
                match moved {
                    true => {
                        let to = top.folder("elsewhere");
                        ex.put_all(&paths, &to, DropOp::Move, Some(ex.touches), &mut ctx);
                        wake_until(&mut ex, &mut ctx, |ex| {
                            ex.put.is_some() || !dir.join(gone[1]).exists()
                        });
                    }
                    false => {
                        let erasing = crate::fileops::tests::erasing;
                        let plan = paths.iter().cloned().map(erasing).collect();
                        let job =
                            crate::removing::PendingRemoval::delete(plan, None, String::new());
                        ex.remove(job, &ctx);
                    }
                }
                if order == "listing" {
                    until("the entries go", || !paths.iter().any(|p| p.exists()));
                    ex.refresh(&mut ctx);
                    if ex.put.is_some() || ex.removing.is_some() {
                        assert_eq!(picked(&ex), [""; 0], "no report yet");
                    }
                }
                ex.finish_puts(&mut ctx);
                drop(late);
                wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
                assert_eq!(picked(&ex), [next], "moved: {moved}, {order} first");
            }
        }
    }
}

#[test]
fn a_report_after_the_user_picked_again_leaves_the_pick() {
    let mut ctx = test_ctx();
    let names = ["Apple", "Box", "Crate", "Drum"];
    let (_top, dir, mut ex) = folders(&names, &["Box"], &mut ctx);
    std::fs::remove_dir(dir.join("Box")).expect("rmdir");
    ex.refresh(&mut ctx);
    ex.select_paths(&[dir.join("Drum")]);
    ex.departures.removed(dir.join("Box"));
    ex.refresh(&mut ctx);
    assert_eq!(picked(&ex), ["Drum"]);

    std::fs::remove_dir(dir.join("Drum")).expect("rmdir");
    ex.refresh(&mut ctx);
    let end = repriseapp::Event::Key(key_in(keysym::END));
    ex.event(crate::MAIN, end, &mut ctx);
    ex.sv.selection.clear();
    ex.event(crate::MAIN, repriseapp::Event::Tick, &mut ctx);
    ex.departures.removed(dir.join("Drum"));
    ex.refresh(&mut ctx);
    assert_eq!(picked(&ex), [""; 0], "the user cleared it");
}

#[test]
fn enter_after_a_drag_took_the_selection_away_opens_nothing() {
    let mut ctx = test_ctx();
    let names = ["Apple", "Box", "Crate"];
    let (top, dir, mut ex) = folders(&names, &["Box"], &mut ctx);
    ex.dragged = vec![dir.join("Box")];
    std::fs::rename(dir.join("Box"), top.path().join("Box")).expect("mv");
    ex.refresh(&mut ctx);
    let place = ex.place.clone();
    let enter = repriseapp::Event::Key(key_in(keysym::RETURN));
    ex.event(crate::MAIN, enter, &mut ctx);
    assert!(ex.reading.is_none() && ex.place == place);
    assert_eq!(picked(&ex), [""; 0]);
    let near = ex.sv.selection.focus.map(|i| ex.items[i].name.as_str());
    assert_eq!(near, Some("Crate"));
}

#[test]
fn a_search_result_another_program_removed_leaves_nothing_selected() {
    let mut ctx = test_ctx();
    let (dir, mut ex, _gate) = folder_with_searches_held(&mut ctx);
    ex.held = None;
    let sub = dir.path().join("sub");
    sub.file("inner b.txt", "x");
    ex.search_run = |q, _| {
        let found = ["inner b.txt", "inner.txt"].map(|n| q.root.join("sub").join(n));
        Ok(found.into_iter().filter(|p| p.exists()).collect::<Vec<_>>().into())
    };
    narrow_to(&mut ex, "inner", &mut ctx);
    press(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    let first = ex.items[0].path.clone();
    ex.select_paths(std::slice::from_ref(&first));
    std::fs::remove_file(&first).expect("rm");
    ex.refresh(&mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.items.len() == 1);
    assert_eq!(picked(&ex), [""; 0]);
}

#[test]
fn a_refresh_keeps_the_selection_apart_when_two_names_show_alike() {
    // Two non-UTF-8 names can show as the same text.
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in [b"a\xfe.txt".as_slice(), b"a\xff.txt".as_slice()] {
        std::fs::write(dir.path().join(std::ffi::OsStr::from_bytes(name)), "x").expect("write");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    assert_eq!(ex.items[0].name, ex.items[1].name);
    let picked = ex.items[1].path.clone();
    ex.sv.selection.set_only(Some(1));

    ex.refresh(&mut ctx);

    let chosen: Vec<&std::path::Path> =
        ex.sv.selection.set.iter().map(|&i| ex.items[i].path.as_path()).collect();
    assert_eq!(chosen, [picked.as_path()]);
}

#[test]
fn a_folders_node_read_late_fills_on_a_later_wake() {
    let dir = shown_dir();
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(sub.join("inner")).expect("mkdir");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let place = Place::Folder(sub);
    let path = ex.tree_path_of(&place).expect("sub's node");
    ex.tree.node_mut(&path).expect("node").expanded = true;
    let read = ex.kids_reader(&path, place.clone());
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    let job = repriseapp::listjob::Job::spawn(None, move || {
        gate.recv().ok();
        read()
    });
    let node = ex.node_at(&path).expect("sub's node");
    ex.filling.push(crate::foldertree::Fill { node, job, again: false });

    ex.fill_node(path.clone(), &mut ctx);
    assert_eq!(ex.filling.len(), 1, "the node is read once");
    assert!(ex.tree.node(&path).expect("node").children.is_empty());

    answer.send(()).expect("send");
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    let node = ex.tree.node(&path).expect("node");
    assert!(node.expanded);
    let labels: Vec<&str> = node.children.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, ["inner"]);
}

#[test]
fn a_walk_down_the_tree_waits_once_for_all_the_nodes_on_the_way() {
    let dir = shown_dir();
    let deep = dir.folder("a/b/c/d");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let waits = ex.waits.get();
    ex.tree_follow(&Place::Folder(deep), &mut ctx);
    assert_eq!(ex.waits.get(), waits + 1);
}

#[test]
fn building_the_tree_reads_the_desktop_off_the_loop() {
    // A symlink on the Desktop may point into a mount that never answers.
    let dir = tempfile::tempdir().expect("a temp dir");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let closed = Held::reads(&mut ex);
    ex.build_tree(&mut ctx);
    let root = &ex.tree.roots[0];
    assert!(root.expanded && root.children.is_empty(), "nothing read yet");

    closed.let_go(&mut ex);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    assert!(!ex.tree.roots[0].children.is_empty());
}

#[test]
fn a_listing_lands_while_a_folders_node_on_its_way_does_not_answer() {
    let dir = shown_dir();
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(sub.join("inner")).expect("mkdir");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let place = Place::Folder(sub);
    let path = ex.tree_path_of(&place).expect("sub's node");
    let closed = Held::reads(&mut ex);
    ex.run(Command::GoTo(place.clone()), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
    assert_eq!(shown(&ex), ["inner"]);
    assert!(ex.tree.node(&path).expect("node").children.is_empty());
    assert_eq!(ex.filling.len(), 1, "its node is read on its own");

    closed.let_go(&mut ex);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    let node = ex.tree.node(&path).expect("node");
    assert!(node.expanded);
    let labels: Vec<&str> = node.children.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, ["inner"]);
    assert_eq!(ex.tree.selected, Some(path));
}

#[test]
fn a_window_heads_for_a_folder_whose_listing_is_still_read() {
    // A start naming the folder it leaves opens a window of its own.
    let dir = tempfile::tempdir().expect("tempdir");
    let next = Place::Folder(dir.path().join("next"));
    std::fs::create_dir(dir.path().join("next")).expect("mkdir");
    let here = Place::Folder(dir.path().to_path_buf());
    let (mut ctx, mut ex) = window_at(test_ctx(), here.clone());
    assert_eq!(ex.heading(), &here);
    let closed = Held::listings(&mut ex);
    ex.run(Command::GoTo(next.clone()), &mut ctx);
    assert_eq!(ex.place, here, "the listing has not landed");
    assert_eq!(ex.heading(), &next);
    ex.run(Command::GoTo(here.clone()), &mut ctx);
    assert_eq!(ex.heading(), &here, "going back drops the read");
    closed.let_go(&mut ex);
}

#[test]
fn a_folders_refill_that_does_not_answer_fills_on_a_later_wake() {
    let dir = shown_dir();
    std::fs::create_dir(dir.path().join("old")).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    let path = ex.tree_path_of(&here).expect("the folder's node");
    let labels = |ex: &Explorer| -> Vec<String> {
        let node = ex.tree.node(&path).expect("node");
        node.children.iter().map(|n| n.label.clone()).collect()
    };
    assert_eq!(labels(&ex), ["old"]);

    std::fs::create_dir(dir.path().join("new")).expect("mkdir");
    let closed = Held::reads(&mut ex);
    ex.refill_tree_node(&here, &mut ctx);
    assert_eq!(labels(&ex), ["old"]);
    assert_eq!(ex.filling.len(), 1);

    drop(closed);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    assert_eq!(labels(&ex), ["new", "old"]);
}

#[test]
fn a_folders_refill_during_an_older_read_reads_the_node_again() {
    // The read that is out began before the change.
    let dir = shown_dir();
    std::fs::create_dir(dir.path().join("old")).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    let path = ex.tree_path_of(&here).expect("the folder's node");
    let labels = |ex: &Explorer| -> Vec<String> {
        let node = ex.tree.node(&path).expect("node");
        node.children.iter().map(|n| n.label.clone()).collect()
    };
    let read = ex.kids_reader(&path, here.clone());
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    let (began, read_done) = std::sync::mpsc::channel::<()>();
    let job = repriseapp::listjob::Job::spawn(None, move || {
        let kids = read();
        began.send(()).ok();
        gate.recv().ok();
        kids
    });
    read_done.recv().expect("the older read ran");
    let node = ex.node_at(&path).expect("the folder's node");
    ex.filling.push(crate::foldertree::Fill { node, job, again: false });

    std::fs::create_dir(dir.path().join("new")).expect("mkdir");
    ex.refill_tree_node(&here, &mut ctx);
    assert_eq!(ex.filling.len(), 1, "the refill waits for the read out");

    answer.send(()).expect("send");
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty() && labels(ex).len() == 2);
    assert_eq!(labels(&ex), ["new", "old"]);
}

/// A tree over a "tree*" folder holding `sub/inner`, with a second node for `sub` (as Home has one
/// under the Desktop and one under Computer) as the last root: `sub`, its first node and its twin.
pub(super) fn twin_nodes(
    dir: &Path,
    ctx: &mut repriseapp::Ctx,
) -> (Explorer, Place, Vec<usize>, Vec<usize>) {
    let sub = dir.join("sub");
    std::fs::create_dir_all(sub.join("inner")).expect("mkdir");
    let mut ex = test_explorer(Place::Folder(dir.to_path_buf()), ctx);
    let sub = Place::Folder(sub);
    let first = ex.tree_path_of(&sub).expect("sub's node");
    let id = ex.tree_places.len() as u64;
    ex.tree_places.push(sub.clone());
    let twin = ex.tree.node(&first).expect("node").clone();
    ex.tree.roots.push(Node { id, ..twin });
    let twin = vec![ex.tree.roots.len() - 1];
    assert_eq!(ex.place_of(&twin), Some(sub.clone()));
    (ex, sub, first, twin)
}

pub(super) fn kids(ex: &Explorer, path: &[usize]) -> Vec<String> {
    let node = ex.tree.node(path).expect("node");
    node.children.iter().map(|n| n.label.clone()).collect()
}

#[test]
fn a_late_read_of_one_of_two_nodes_for_a_folder_fills_the_node_opened() {
    let dir = shown_dir();
    let mut ctx = test_ctx();
    let (mut ex, _, first, twin) = twin_nodes(dir.path(), &mut ctx);
    let closed = Held::reads(&mut ex);
    ex.fill_node(twin.clone(), &mut ctx);
    assert!(kids(&ex, &twin).is_empty(), "the read is held");
    ex.fill_node(first.clone(), &mut ctx);
    assert_eq!(ex.filling.len(), 2, "each node is read");

    closed.let_go(&mut ex);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    assert_eq!(kids(&ex, &twin), ["inner"]);
    assert_eq!(kids(&ex, &first), ["inner"]);

    let closed = Held::reads(&mut ex);
    std::fs::create_dir(dir.path().join("sub/new")).expect("mkdir");
    ex.fill_node(twin.clone(), &mut ctx);
    closed.let_go(&mut ex);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    assert_eq!(kids(&ex, &twin), ["inner", "new"]);
    assert_eq!(kids(&ex, &first), ["inner"], "the other node waits for its own read");
}

#[test]
fn a_new_folder_refills_every_opened_node_of_its_parent() {
    let dir = shown_dir();
    let mut ctx = test_ctx();
    let (mut ex, sub, first, twin) = twin_nodes(dir.path(), &mut ctx);
    ex.fill_node(first.clone(), &mut ctx);
    ex.fill_node(twin.clone(), &mut ctx);
    assert_eq!(kids(&ex, &twin), ["inner"]);

    std::fs::create_dir(dir.path().join("sub/new")).expect("mkdir");
    ex.refill_tree_node(&sub, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    assert_eq!(kids(&ex, &first), ["inner", "new"]);
    assert_eq!(kids(&ex, &twin), ["inner", "new"]);
}

#[test]
fn a_window_on_a_share_that_went_shows_computer_and_one_on_a_deleted_folder_its_parent() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let share = dir.path().join("gvfs/sftp:host=nas");
    let shown = share.folder("Backup/2026");
    let (mut ctx, mut ex) = folder_window(&shown);
    ex.watch = None;
    ex.gvfs_dir = dir.path().join("gvfs");
    std::fs::remove_dir(&shown).expect("rmdir");
    ex.follow_gone(&shown, &mut ctx);
    let backup = Place::Folder(share.join("Backup"));
    wake_until(&mut ex, &mut ctx, |ex| ex.place == backup);

    std::fs::remove_dir_all(&share).expect("rmdir");
    ex.follow_gone(&share.join("Backup"), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.place != backup);
    assert_eq!(ex.place, Place::Computer);
}

#[test]
fn a_window_on_a_drive_no_longer_mounted_shows_computer_while_the_mount_folder_is_left() {
    type Look = fn(&mut Explorer, &Path, &mut Ctx) -> Reply;
    let looks: [Look; 4] = [
        |ex, _, ctx| ex.refresh(ctx),
        |ex, shown, ctx| ex.follow_gone(shown, ctx),
        |ex, _, ctx| {
            let mut snap = ex.volumes.clone();
            snap.volumes.push(Default::default());
            ex.volumes_changed(snap, ctx)
        },
        |ex, _, ctx| {
            _ = ex.new_tab(ctx);
            ex.switch_tab(0, ctx)
        },
    ];
    for look in looks {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut ctx = test_ctx();
        let here = Place::Folder(dir.path().to_path_buf());
        let mut ex = test_explorer(here.clone(), &mut ctx);
        ex.watch = None;
        assert_eq!(ex.on_drive, None, "a folder outside the media folders");
        // A folder that is a mount point stands for the drive.
        ex.on_drive = Some(PathBuf::from("/"));
        look(&mut ex, dir.path(), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none() && ex.going.is_none());
        assert_eq!(ex.place, here, "the drive is still mounted");

        // An unmount that still writes leaves the empty folder.
        ex.on_drive = Some(dir.path().to_path_buf());
        look(&mut ex, dir.path(), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.place == Place::Computer);
        assert!(!ex.history.can_forward());
    }
}

#[test]
fn a_tab_whose_drive_went_leaves_the_folders_pane_as_it_was() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let shown = dir.folder("media/usb/photos");
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Computer);
    ex.watch = None;
    let open = |ex: &Explorer| crate::foldertree::expanded_dirs(&ex.tree, &ex.tree_places);
    let before = open(&ex);
    std::fs::remove_dir_all(dir.path().join("media/usb")).expect("rmdir");
    ex.show(Place::Folder(shown.clone()), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none() && ex.filling.is_empty());
    assert_eq!(ex.place, Place::Folder(shown.clone()));
    assert_eq!(open(&ex), before);
    std::fs::create_dir_all(&shown).expect("mkdir");
    ex.show(Place::Folder(shown), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none() && ex.filling.is_empty());
    assert_ne!(open(&ex), before, "a folder that is there unfolds");
}

#[test]
fn a_gone_folder_whose_check_answers_late_is_followed_on_a_later_wake() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let shown = dir.folder("a/b");
    let mut ctx = test_ctx();
    let here = Place::Folder(shown.clone());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    // The folder watch would follow the rename in place to a2/b on a wake of its own.
    ex.watch = None;
    std::fs::rename(dir.path().join("a"), dir.path().join("a2")).expect("rename");

    let closed = Held::reads(&mut ex);
    assert_eq!(ex.follow_gone(&shown, &mut ctx), Reply::none());
    assert_eq!(ex.place, here, "the window waits for the check");

    closed.let_go(&mut ex);
    wake_until(&mut ex, &mut ctx, |ex| ex.place != here);
    assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
}

#[test]
fn a_share_that_does_not_answer_is_told_once_and_shows_once_its_listing_ends() {
    if !reprisebus::testsession::alone_with_mounts() {
        return;
    }
    let dir = tempfile::tempdir().expect("a temp dir");
    let office = dir.folder("office");
    dir.folder("office/sub");
    std::os::unix::fs::symlink("office/sub", dir.path().join("to office")).expect("a link");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let stopped = reprisebus::testsession::StoppedMount::over(&office);
    // An open gate: no wait of a test's minute, and the reads go on to the share.
    ex.held = Some(Default::default());
    ex.action_deadline = std::time::Duration::from_millis(20);
    let link = ex.index_of(&dir.path().join("to office"));
    let place = Place::Folder(office.clone());
    for (way, named) in [("a link", "to office"), ("typed", "office"), ("a folder", "office")] {
        match way {
            "a link" => {
                ex.sv.selection.set_only(link);
                ex.open_selected(&mut ctx);
            }
            "typed" => {
                ex.run(Command::Navigate(office.to_string_lossy().into_owned()), &mut ctx);
            }
            _ => _ = ex.go(place.clone(), &mut ctx),
        }
        wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
        let Some(Dialog::Message { title, text, .. }) = ex.dialog() else { panic!("{way}") };
        assert_eq!((title.as_str(), &**text), (named, "The location is not responding."), "{way}");
        ex.dismiss_up(&mut ctx);
        ex.wake(&mut ctx);
        assert!(ex.dialog().is_none() && ex.place != place, "{way}");
    }
    drop(stopped);
    wake_until(&mut ex, &mut ctx, |ex| ex.place == place);
}

#[test]
fn deleting_the_shown_folder_goes_to_the_folder_above() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let shown = dir.path().join("shown");
    std::fs::create_dir_all(shown.join("inner")).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(shown.clone());
    let mut ex = test_explorer(here.clone(), &mut ctx);

    ex.erase_now(std::slice::from_ref(&shown), &mut ctx);
    ex.finish_puts(&mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.place != here);

    assert!(!shown.exists());
    assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
}

#[test]
fn a_refresh_keeps_the_scroll_position() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for i in 0..80 {
        dir.file(format!("f{i:03}.txt"), "x");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.sv.mode = reprisekit::controls::shellview::Mode::Details;
    ex.sv.top = 20;

    dir.file("f999.txt", "x");
    ex.refresh(&mut ctx);
    assert_eq!(ex.items.len(), 81, "the new file is listed");
    assert_eq!(ex.sv.top, 20);

    for i in 0..80 {
        std::fs::remove_file(dir.path().join(format!("f{i:03}.txt"))).expect("rm");
    }
    ex.refresh(&mut ctx);
    assert_eq!(ex.items.len(), 1);
    assert_eq!(ex.sv.top, 0);
}

/// Whether the shown folder's watch, added on a listing thread, is in place.
fn watched(ex: &Explorer) -> bool {
    ex.watch.as_ref().is_some_and(|w| w.added())
}

#[test]
fn a_change_from_outside_waits_for_no_read_and_keeps_the_view_until_it_lands() {
    let dir = shown_dir();
    for i in 0..200 {
        dir.file(format!("f{i:03}.txt"), "x");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.show_mode(shellview::Mode::Details, &mut ctx);
    wake_until(&mut ex, &mut ctx, watched);
    let picked = dir.path().join("f150.txt");
    ex.select_paths(std::slice::from_ref(&picked));
    ex.sv.top = 40;
    let held = Held::listings(&mut ex);
    let waits_of_a_wake = |ex: &mut Explorer, ctx: &mut Ctx| {
        let before = ex.waits.get();
        ex.wake(ctx);
        ex.waits.get() - before
    };
    let quiet = waits_of_a_wake(&mut ex, &mut ctx);

    std::fs::create_dir(dir.path().join("a")).expect("mkdir");
    until("the change is read", || {
        assert_eq!(waits_of_a_wake(&mut ex, &mut ctx), quiet);
        ex.reading.is_some()
    });
    assert_eq!(ex.items.len(), 200, "the listing before stays up");

    held.let_go(&mut ex);
    wake_until(&mut ex, &mut ctx, |ex| ex.items.len() == 201);
    assert_eq!(ex.selected_paths(), [picked]);
    assert_eq!(ex.sv.top, 40);
}

#[test]
fn a_file_that_comes_between_the_read_and_the_watch_is_listed() {
    let dir = shown_dir();
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.watch.as_mut().expect("the watch").clear();
    // Or both changes could carry the time of one clock tick.
    std::fs::File::open(dir.path()).and_then(|d| d.set_modified(std::time::UNIX_EPOCH)).unwrap();
    let read = ex.reader(ex.place.clone(), &ctx)();
    dir.file("late.txt", "x");
    let _ = ex.show_read(read, &mut ctx);
    assert!(!shown(&ex).contains(&"late.txt".into()));
    wake_until(&mut ex, &mut ctx, |ex| shown(ex).contains(&"late.txt".into()));
}

#[test]
fn what_another_computer_copies_to_a_share_is_listed_until_it_is_whole_in_a_window_seen() {
    use reprisebus::testsession::{StoppedMount, alone_with_mounts};
    use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
    if !alone_with_mounts() {
        return;
    }
    let dir = tempfile::tempdir().expect("a temp dir");
    let server = std::sync::Arc::new(AtomicU64::new(1));
    let _share = StoppedMount::remembered(dir.path(), server.clone());
    let lists = |ex: &Explorer, name: &str, size: u64| matches!(&ex.items[..], [it] if it.name == name && it.size == size);
    let (mut ctx, mut ex) = folder_window(dir.path());
    let (mut hidden_ctx, mut hidden) = folder_window(dir.path());
    hidden.event(MAIN, Event::Suspended(true), &mut hidden_ctx);
    wake_until(&mut ex, &mut ctx, watched);
    wake_until(&mut hidden, &mut hidden_ctx, watched);
    for size in [12, 22] {
        server.store(size, SeqCst);
        wake_until(&mut ex, &mut ctx, |ex| lists(ex, "2", size));
    }
    hidden.wake(&mut hidden_ctx);
    assert!(lists(&hidden, "1", 1) && hidden.reading.is_none());
    hidden.event(MAIN, Event::Suspended(false), &mut hidden_ctx);
    wake_until(&mut hidden, &mut hidden_ctx, |ex| lists(ex, "2", 22));
}

/// Wakes `ex` until it leaves `from`: the watch thread wakes on its own clock.
fn left(ex: &mut Explorer, ctx: &mut Ctx, from: &Path) {
    let from = Place::Folder(from.to_path_buf());
    wake_until(ex, ctx, |ex| ex.place != from);
}

#[test]
fn the_shown_folder_is_followed_when_renamed_and_left_for_its_parent_when_deleted() {
    let top = tempfile::tempdir().expect("a temp dir");
    let (old, new) = (top.path().join("old"), top.path().join("new"));
    old.file("a.txt", "1");
    let (mut ctx, mut ex) = folder_window(&old);
    wake_until(&mut ex, &mut ctx, watched);

    std::fs::rename(&old, &new).expect("rename");
    left(&mut ex, &mut ctx, &old);
    assert_eq!(ex.place, Place::Folder(new.clone()));
    assert_eq!(ex.items.len(), 1);
    assert!(!ex.history.can_back(), "the new name takes the old one's place");

    std::fs::remove_dir_all(&new).expect("rm");
    left(&mut ex, &mut ctx, &new);
    assert_eq!(ex.place, Place::Folder(top.path().to_path_buf()));
    assert!(!ex.history.can_back());
}

#[test]
fn a_menu_closes_with_the_folder_it_opened_in() {
    let top = tempfile::tempdir().expect("a temp dir");
    for picked in [&["a.txt"][..], &[]] {
        let dir = top.folder("shown");
        dir.file("a.txt", "1");
        let (mut ctx, mut ex) = folder_window(&dir);
        wake_until(&mut ex, &mut ctx, watched);
        ex.select_paths(&picked.iter().map(|n| dir.join(n)).collect::<Vec<_>>());
        ex.context_menu_key(&mut ctx);
        assert!(ex.popup.is_some());
        std::fs::remove_dir_all(&dir).expect("rm");
        left(&mut ex, &mut ctx, &dir);
        assert!(ex.popup.is_none(), "with {picked:?} selected");
    }
}

#[test]
fn a_folder_above_the_shown_one_renamed_is_followed_and_moved_away_is_left_for_the_nearest() {
    let top = tempfile::tempdir().expect("a temp dir");
    let shown = top.path().join("a").join("shown");
    shown.file("a.txt", "1");
    let (mut ctx, mut ex) = folder_window(&shown);
    // `tempdir` names start with a dot, which the tree hides by default.
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(Place::Folder(shown.clone()), &mut ctx);
    wake_until(&mut ex, &mut ctx, watched);

    std::fs::rename(top.path().join("a"), top.path().join("z")).expect("rename");
    left(&mut ex, &mut ctx, &shown);
    let renamed = Place::Folder(top.path().join("z").join("shown"));
    assert_eq!(ex.place, renamed);
    assert_eq!(ex.items.len(), 1);
    assert!(!ex.history.can_back());
    let node = ex.tree_path_of(&renamed).expect("the new path in the Folders pane");
    assert_eq!(ex.tree.selected, Some(node));
    assert_eq!(ex.tree_path_of(&Place::Folder(top.path().join("a"))), None);

    let away = tempfile::tempdir().expect("a temp dir");
    let moved = top.path().join("z").join("shown");
    std::fs::rename(top.path().join("z"), away.path().join("z")).expect("mv");
    left(&mut ex, &mut ctx, &moved);
    assert_eq!(ex.place, Place::Folder(top.path().to_path_buf()));
    assert!(!ex.history.can_back());
}

#[test]
fn ctrl_h_lists_hidden_entries_faded_and_a_second_press_drops_them() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", ".x"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    let names = |ex: &Explorer| ex.items.iter().map(|it| it.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&ex), ["a.txt"]);
    let sym = u32::from(b'h');
    let ctrl_h = || repriseapp::KeyInput::pressed(sym, None, repriseapp::Mods::CTRL);

    ex.key(ctrl_h(), &mut ctx);
    assert_eq!(names(&ex), [".x", "a.txt"]);
    let faded: Vec<bool> = ex.sv.entries.iter().map(|e| e.hidden).collect();
    assert_eq!(faded, [true, false], "the dot name draws faded");
    assert!(ex.folders.show_hidden);
    assert!(ex.menu_state().hidden, "View > Hidden Items is ticked");

    ex.key(ctrl_h(), &mut ctx);
    assert_eq!(names(&ex), ["a.txt"]);
    assert!(!ex.folders.show_hidden);
}

#[test]
fn hidden_items_keeps_the_open_folders_open_and_adds_or_drops_hidden_ones() {
    let top = shown_dir();
    let (a, b) = (top.path().join("a"), top.path().join("a/b"));
    std::fs::create_dir_all(&b).expect("mkdir");
    std::fs::create_dir_all(a.join(".h/inner")).expect("mkdir");
    std::fs::create_dir_all(top.path().join("c/.only")).expect("mkdir");
    std::fs::create_dir_all(top.path().join("d/e")).expect("mkdir");
    let (mut ctx, mut ex) = folder_window(&b);
    ex.build_tree(&mut ctx);
    ex.show(Place::Folder(b.clone()), &mut ctx);
    let node = |ex: &Explorer, p: &std::path::Path| {
        let path = ex.tree_path_of(&Place::Folder(p.to_path_buf()))?;
        ex.tree.node(&path).cloned()
    };
    let kids = |ex: &Explorer, p: &std::path::Path| -> Vec<String> {
        node(ex, p).map_or_else(Vec::new, |n| n.children.iter().map(|c| c.label.clone()).collect())
    };
    wake_until(&mut ex, &mut ctx, |ex| !kids(ex, &a).is_empty());
    assert_eq!(kids(&ex, &a), ["b"]);
    let c = top.path().join("c");
    let d = top.path().join("d");
    let d_path = ex.tree_path_of(&Place::Folder(d.clone())).expect("d in the tree");
    ex.tree.node_mut(&d_path).expect("d's node").expanded = true;
    ex.fill_node(d_path, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| !kids(ex, &d).is_empty());
    assert!(node(&ex, &c).is_some_and(|n| !n.has_children), "c holds only a hidden folder");
    let picked = |ex: &Explorer| ex.tree.selected.as_ref().and_then(|p| ex.place_of(p));
    assert_eq!(picked(&ex), Some(Place::Folder(b.clone())));

    ex.run(Command::ToggleHidden, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| kids(ex, &a).len() == 2);
    assert_eq!(kids(&ex, &a), [".h", "b"]);
    assert!(node(&ex, &a).is_some_and(|n| n.expanded));
    assert!(node(&ex, &d).is_some_and(|n| n.expanded), "d, off the way to b, stays open");
    assert_eq!(kids(&ex, &d), ["e"]);
    assert_eq!(picked(&ex), Some(Place::Folder(b.clone())));
    assert!(node(&ex, &c).is_some_and(|n| n.has_children));

    ex.run(Command::ToggleHidden, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| kids(ex, &a).len() == 1);
    assert_eq!(kids(&ex, &a), ["b"]);
    assert!(node(&ex, &a).is_some_and(|n| n.expanded));
    assert!(node(&ex, &c).is_some_and(|n| !n.has_children));
}

#[test]
fn hiding_hidden_folders_scrolls_the_folders_pane_back_to_rows_it_still_holds() {
    let top = shown_dir();
    for i in 0..60 {
        std::fs::create_dir(top.path().join(format!(".h{i:02}"))).expect("mkdir");
    }
    let shown = top.folder("shown");
    // Rows past the shown folder keep its pick out of the scrolled view, so a follow of the pick
    // would move the view off the end.
    for i in 0..30 {
        std::fs::create_dir(top.path().join(format!("z{i:02}"))).expect("mkdir");
    }
    let here = Place::Folder(shown);
    let (mut ctx, mut ex) = window_at(test_ctx(), here.clone());
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(here.clone(), &mut ctx);
    let lay = |ex: &Explorer, ctx: &Ctx| {
        let frame = ex.layout(ctx).tree.expect("the Folders pane");
        let px = ctx.theme.fonts.size_px;
        treeview::layout(&ex.tree, &ctx.text, px, frame, &ctx.theme.controls())
    };
    let rows = ex.tree.visible().len();
    let tl = lay(&ex, &ctx);
    assert!(rows > tl.rows, "{rows} rows overflow the pane's {}", tl.rows);
    let (x, y) = (tl.body.x + 5, tl.body.y + 5);
    let wheel = repriseapp::PointerInput::Scroll { x, y, rows: rows as i32 };
    assert!(ex.pointer(wheel, &mut ctx).draws());
    assert!(ex.tree.top > 0);
    assert!(!ex.pointer(wheel, &mut ctx).draws(), "at its end");

    // The tree's reads answer after the window went on, as a slow disk's do, and after the
    // listing, which follows the tree to its place.
    let closed = Held::reads(&mut ex);
    ex.folders.show_hidden = false;
    ex.rescan_tree(&mut ctx);
    closed.let_go(&mut ex);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    let shown = ex.tree.visible();
    assert!(shown.len() < rows);
    let tl = lay(&ex, &ctx);
    let max_top = shown.len().saturating_sub(tl.rows);
    let pick = (shown.iter())
        .position(|r| ex.tree.selected.as_ref() == Some(&r.path))
        .expect("the pick's row");
    // The temp folder's siblings belong to tests running beside this one: a folder one of them
    // makes may add a row, or the sideways bar, under a view already pulled back.
    assert!(ex.tree.top <= max_top);
    assert!(pick < ex.tree.top, "the view stays past the pick");
}

#[test]
fn the_folders_pane_scrolls_to_a_new_pick_and_a_relist_leaves_the_pick_in_or_out_of_view() {
    let dir = shown_dir();
    let make = |name: &str| std::fs::create_dir_all(dir.path().join(name)).expect("mkdir");
    for i in 0..60 {
        make(&format!("d{i:02}"));
    }
    let wide = "w".repeat(200);
    make(&format!("d58/{wide}"));
    for i in 0..40 {
        make(&format!("d30/{i}"));
    }
    let folder = |name: &str| Place::Folder(dir.path().join(name));
    let (top, here) = (Place::Folder(dir.path().to_path_buf()), folder("d59"));
    // Too wide for the names beside the test's folder to need the sideways bar.
    let mut ctx = test_ctx().with_size((1800, 573));
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.explorer_bar.width = 1000;
    ex.settings.folders = false;
    ex.build_tree(&mut ctx);
    ex.show(here.clone(), &mut ctx);
    let row = |ex: &Explorer, place: &Place| {
        let path = ex.tree_path_of(place).expect("the folder's node");
        (ex.tree.visible().iter()).position(|r| r.path == path).expect("a visible row")
    };
    let first = |ex: &Explorer| ex.place_of(&ex.tree.visible()[ex.tree.top].path);
    let seen = |ex: &Explorer, ctx: &Ctx, place: &Place| {
        let tl = ex.tree_layout(ctx).expect("the Folders pane");
        (ex.tree.top..ex.tree.top + tl.rows).contains(&row(ex, place))
    };
    ex.tree.top = 0;

    ex.run(Command::ToggleLayout(LayoutPart::Folders), &mut ctx);
    assert!(ex.tree.top > 0 && seen(&ex, &ctx, &here), "the pane turned on");

    for i in 0..9 {
        make(&format!("d58-{i}"));
    }
    ex.refill_tree_node(&top, &mut ctx);
    assert!(seen(&ex, &ctx, &here), "late rows above a pick in view");

    let opened = ex.tree_path_of(&folder("d30")).expect("a node");
    ex.tree.top = row(&ex, &folder("d30"));
    let tl = ex.tree_layout(&ctx).expect("the Folders pane");
    let fill = ex.tree.toggle(ex.tree.top, &tl).fill;
    assert_eq!(fill, Some(opened.clone()));
    ex.fill_node(opened.clone(), &mut ctx);
    assert!(!seen(&ex, &ctx, &here));
    assert_eq!(first(&ex), Some(folder("d30")), "the person opened it");
    ex.tree.node_mut(&opened).expect("a node").expanded = false;

    ex.tree.top = row(&ex, &folder("d10"));
    make("a-new-one");
    ex.refill_tree_node(&top, &mut ctx);
    ex.show(here.clone(), &mut ctx);
    assert_eq!(first(&ex), Some(folder("d10")), "a relist of a pane scrolled away");

    let wide_in = folder("d58");
    ex.show(wide_in.clone(), &mut ctx);
    let tl = ex.tree_layout(&ctx).expect("the Folders pane");
    assert!(tl.hscroll.is_some(), "the walk opened a folder wider than the pane");
    assert!(seen(&ex, &ctx, &wide_in), "the sideways bar took a row");

    ex.tree.top = row(&ex, &folder("d10"));
    std::fs::remove_dir_all(dir.path().join("d58")).expect("rmdir");
    ex.refill_tree_node(&top, &mut ctx);
    assert!(seen(&ex, &ctx, &top), "the pick went and its parent took its place");
}

#[test]
fn a_folder_made_in_the_shown_folder_gives_its_tree_node_a_plus() {
    let top = shown_dir();
    let sub = top.folder("sub");
    let mut ctx = test_ctx();
    let here = Place::Folder(sub.clone());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.build_tree(&mut ctx);
    ex.show(here.clone(), &mut ctx);
    let plus = |ex: &Explorer| {
        let path = ex.tree_path_of(&here)?;
        ex.tree.node(&path).map(|n| n.has_children)
    };
    wake_until(&mut ex, &mut ctx, |ex| plus(ex).is_some() && watched(ex));
    assert_eq!(plus(&ex), Some(false), "sub holds no folder yet");

    std::fs::create_dir(sub.join("made")).expect("mkdir");
    // The change's refresh watches the folder again on a listing thread.
    wake_until(&mut ex, &mut ctx, |ex| plus(ex) == Some(true) && watched(ex));
    std::fs::remove_dir(sub.join("made")).expect("rmdir");
    wake_until(&mut ex, &mut ctx, |ex| plus(ex) == Some(false));
}

#[test]
fn refresh_gives_an_unopened_subfolder_its_plus_when_it_gains_a_folder_and_takes_it_back() {
    let top = shown_dir();
    let many = top.folder("many");
    let mut ctx = test_ctx();
    let here = Place::Folder(top.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.build_tree(&mut ctx);
    ex.show(here, &mut ctx);
    let plus = |ex: &Explorer| {
        let path = ex.tree_path_of(&Place::Folder(many.clone()))?;
        ex.tree.node(&path).map(|n| n.has_children)
    };
    wake_until(&mut ex, &mut ctx, |ex| plus(ex).is_some());
    assert_eq!(plus(&ex), Some(false), "many holds no folder yet");

    std::fs::create_dir(many.join("sub")).expect("mkdir");
    ex.run(Command::Refresh, &mut ctx);
    wake_until_seen(
        &mut ex,
        &mut ctx,
        |ex| plus(ex) == Some(true),
        |ex| format!("many's plus {:?}", plus(ex)),
    );
    std::fs::remove_dir(many.join("sub")).expect("rmdir");
    ex.run(Command::Refresh, &mut ctx);
    wake_until_seen(
        &mut ex,
        &mut ctx,
        |ex| plus(ex) == Some(false),
        |ex| format!("many's plus {:?}", plus(ex)),
    );
}

#[test]
fn a_subfolder_or_compressed_folder_made_outside_shows_under_its_expanded_tree_node() {
    let top = shown_dir();
    let a = top.path().join("a");
    std::fs::create_dir_all(a.join("old")).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(top.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.build_tree(&mut ctx);
    ex.show(here, &mut ctx);
    let at = ex.tree_path_of(&Place::Folder(a.clone())).expect("a's node");
    ex.tree.node_mut(&at).expect("a's node").expanded = true;
    ex.fill_node(at, &mut ctx);
    let kids = |ex: &Explorer| -> Vec<String> {
        (ex.tree_path_of(&Place::Folder(a.clone())))
            .and_then(|p| ex.tree.node(&p))
            .map_or_else(Vec::new, |n| n.children.iter().map(|c| c.label.clone()).collect())
    };
    let wake = |ex: &mut Explorer, ctx: &mut Ctx| {
        ex.event(MAIN, Event::Wake, ctx);
    };
    let woken_until = |ex: &mut Explorer, ctx: &mut Ctx, done: &dyn Fn(&Explorer) -> bool| {
        until("the tree followed", || {
            wake(ex, ctx);
            done(ex)
        });
    };
    let watching =
        |ex: &Explorer, dir: &Path| ex.tree_watch.as_ref().is_some_and(|w| w.watching(dir));
    woken_until(&mut ex, &mut ctx, &|ex| kids(ex) == ["old"] && watching(ex, &a));

    std::fs::create_dir(a.join("new")).expect("mkdir");
    woken_until(&mut ex, &mut ctx, &|ex| kids(ex) == ["new", "old"]);
    ex.tree.selected = ex.tree_path_of(&Place::Folder(a.join("old")));
    ex.focus = Focus::Tree;
    ex.open_node_menu((10, 10), false, &mut ctx);
    std::fs::remove_dir(a.join("old")).expect("rmdir");
    woken_until(&mut ex, &mut ctx, &|ex| kids(ex) == ["new"]);
    assert!(ex.popup.is_none(), "the menu of its node went with it");
    a.file("pack.zip", "zip");
    woken_until(&mut ex, &mut ctx, &|ex| kids(ex) == ["new", "pack.zip"]);

    let at = ex.tree_path_of(&Place::Folder(a.clone())).expect("a's node");
    ex.tree.node_mut(&at).expect("a's node").expanded = false;
    wake(&mut ex, &mut ctx);
    assert!(!watching(&ex, &a), "a collapsed node is not watched");
}

#[test]
fn an_expanded_folder_swapped_in_place_is_still_watched() {
    let top = shown_dir();
    let (a, b) = (top.path().join("a"), top.path().join("a/b"));
    std::fs::create_dir_all(b.join("x")).expect("mkdir");
    std::fs::create_dir_all(top.path().join("a/b.new/y")).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(top.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.build_tree(&mut ctx);
    ex.show(here, &mut ctx);
    let kids = |ex: &Explorer, dir: &Path| -> Vec<String> {
        (ex.tree_path_of(&Place::Folder(dir.to_path_buf())))
            .and_then(|p| ex.tree.node(&p))
            .map_or_else(Vec::new, |n| n.children.iter().map(|c| c.label.clone()).collect())
    };
    let woken_until = |ex: &mut Explorer, ctx: &mut Ctx, done: &dyn Fn(&Explorer) -> bool| {
        until("the tree followed", || {
            ex.event(MAIN, Event::Wake, ctx);
            done(ex)
        });
    };
    let expand = |ex: &mut Explorer, ctx: &mut Ctx, dir: &Path| {
        let at = (ex.tree_path_of(&Place::Folder(dir.to_path_buf()))).expect("a node");
        ex.tree.node_mut(&at).expect("a node").expanded = true;
        ex.fill_node(at, ctx);
    };
    let watching =
        |ex: &Explorer, dir: &Path| ex.tree_watch.as_ref().is_some_and(|w| w.watching(dir));
    expand(&mut ex, &mut ctx, &a);
    woken_until(&mut ex, &mut ctx, &|ex| kids(ex, &a) == ["b", "b.new"]);
    expand(&mut ex, &mut ctx, &b);
    woken_until(&mut ex, &mut ctx, &|ex| {
        kids(ex, &b) == ["x"] && watching(ex, &a) && watching(ex, &b)
    });

    std::fs::rename(&b, a.join("b.old")).expect("mv");
    std::fs::rename(a.join("b.new"), &b).expect("mv");
    woken_until(&mut ex, &mut ctx, &|ex| {
        kids(ex, &a) == ["b", "b.old"] && kids(ex, &b) == ["y"] && watching(ex, &b)
    });
    std::fs::create_dir(b.join("z")).expect("mkdir");
    woken_until(&mut ex, &mut ctx, &|ex| kids(ex, &b) == ["y", "z"]);
}

#[test]
fn narrowing_keeps_matching_names_in_any_case_and_the_groups_still_holding_one() {
    let listed = Listed {
        items: ["Disk", "Floppy", "report", "Reports"]
            .map(|n| item(n, false, 0, "File", None))
            .into(),
        groups: vec![("Drives".into(), 0), ("Files".into(), 2)],
        ..Listed::default()
    };
    let mut narrow = search::Narrow::default();
    narrow.applied = "REP".into();
    let whole = crate::Read {
        place: Place::Computer,
        listed,
        icons: Default::default(),
        sizes: reprisekit::icontheme::LISTING_PX,
        templates: None,
    };
    let (kept, _) = narrow.view(&whole, None);
    let names: Vec<_> = kept.items.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(names, ["report", "Reports"]);
    assert_eq!(kept.groups, [("Files".to_string(), 0)]);
}

#[test]
fn the_search_field_narrows_the_folder_as_it_is_typed_in() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["report.txt", "other.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    std::fs::create_dir(dir.path().join("Reports")).expect("mkdir");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let names = |ex: &Explorer| {
        let mut n: Vec<_> = ex.items.iter().map(|it| it.name.clone()).collect();
        n.sort();
        n
    };
    let t0 = std::time::Instant::now();
    ex.search_focus();
    ex.navrow.search.key(reprisekit::textedit::EditKey::Insert("rep".into()));

    let (_, ticks) = ex.follow_search_text(t0, &mut ctx);
    assert!(ticks, "a tick is asked for while the text waits");
    let (_, ticks) = ex.follow_search_text(t0 + search::NARROW_AFTER / 2, &mut ctx);
    assert!(ticks && ex.items.len() == 3, "the folder waits");
    let (reply, ticks) = ex.follow_search_text(t0 + search::NARROW_AFTER, &mut ctx);
    assert!(reply.redraw && !ticks);
    assert_eq!(names(&ex), ["Reports", "report.txt"]);
    assert_eq!(
        ex.status.panels[0].text,
        "2 objects in this folder; press Enter to search its subfolders too"
    );

    dir.file("report2.txt", "x");
    ex.refresh(&mut ctx);
    assert_eq!(names(&ex), ["Reports", "report.txt", "report2.txt"]);

    press(&mut ex, keysym::ESCAPE, &mut ctx);
    assert_eq!(ex.navrow.search.text(), "");
    ex.follow_search_text(t0 + search::NARROW_AFTER, &mut ctx);
    assert_eq!(ex.items.len(), 4, "an emptied field shows the folder at once");

    ex.navrow.search.key(reprisekit::textedit::EditKey::Insert("oth".into()));
    let t1 = t0 + 2 * search::NARROW_AFTER;
    ex.follow_search_text(t1, &mut ctx);
    ex.follow_search_text(t1 + search::NARROW_AFTER, &mut ctx);
    assert_eq!(names(&ex), ["other.txt"]);
    ex.run(Command::GoTo(Place::Folder(dir.path().join("Reports"))), &mut ctx);
    assert_eq!(ex.navrow.search.text(), "", "a navigation empties the field");
    assert!(ex.narrow.applied.is_empty());
}

#[test]
fn a_star_or_question_mark_narrows_to_the_names_it_matches_whole() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["note1.txt", "note10.txt", "Note2.TXT", "note.txt.bak", "a.zip"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    narrow_to(&mut ex, "*.txt", &mut ctx);
    assert_eq!(shown(&ex), ["Note2.TXT", "note1.txt", "note10.txt"]);
    narrow_to(&mut ex, "note?.txt", &mut ctx);
    assert_eq!(shown(&ex), ["Note2.TXT", "note1.txt"]);
    narrow_to(&mut ex, ".txt", &mut ctx);
    assert_eq!(shown(&ex).len(), 4, "plain text still matches anywhere");
}

#[test]
fn a_pause_in_typing_reads_nothing() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["report.txt", "other.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    std::fs::remove_file(dir.path().join("report.txt")).expect("rm");
    assert!(ex.whole.is_none(), "no copy of the listing is held before typing");

    narrow_to(&mut ex, "rep", &mut ctx);
    assert_eq!(shown(&ex), ["report.txt"]);
    assert!(ex.reading.is_none() && ex.left.is_empty(), "no read is out");
}

#[test]
fn typing_while_the_folder_read_hangs_starts_no_other_read() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["report.txt", "other.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let place = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(place.clone(), &mut ctx);
    let read = ex.reader(place.clone(), &ctx);
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    ex.reading = Some(crate::Reading::new(
        (place, ex.folders.show_hidden, ctx.icons.scale()),
        0,
        repriseapp::listjob::Job::spawn(None, move || {
            gate.recv().ok();
            read()
        }),
    ));

    for text in ["r", "re", "rep", "oth"] {
        narrow_to(&mut ex, text, &mut ctx);
    }
    assert_eq!(shown(&ex), ["other.txt"]);
    let r = ex.reading.as_ref().expect("the hung read");
    assert!(!r.again && ex.left.is_empty(), "no read joined or left");
    drop(answer);
}

#[test]
fn new_folder_in_a_narrowed_folder_takes_a_free_name_and_opens_its_edit() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("New Folder")).expect("mkdir");
    dir.file("report.txt", "x");
    let (mut ctx, mut ex) = folder_window(dir.path());
    narrow_to(&mut ex, "rep", &mut ctx);
    assert_eq!(shown(&ex), ["report.txt"]);

    ex.focus = crate::Focus::View;
    ex.run(Command::NewFolder, &mut ctx);
    let made = dir.path().join("New Folder (2)");
    assert!(made.is_dir(), "the next free name");
    let i = ex.index_of(&made).expect("the new folder shows");
    assert_eq!(ex.sv.edit.as_ref().map(|(j, _)| *j), Some(i));
    ex.follow_search_text(std::time::Instant::now(), &mut ctx);
    assert!(ex.index_of(&made).is_some());

    press(&mut ex, keysym::ESCAPE, &mut ctx);
    ex.follow_search_text(std::time::Instant::now(), &mut ctx);
    assert_eq!(shown(&ex), ["report.txt"]);
    ex.finish_puts(&mut ctx);
}

#[test]
fn a_narrowing_that_matches_nothing_says_so() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("report.txt", "x");
    let (mut ctx, mut ex) = folder_window(dir.path());
    assert_eq!(ex.sv.note, None);

    narrow_to(&mut ex, "zzz", &mut ctx);
    assert!(ex.items.is_empty());
    let note = ex.sv.note.as_ref().expect("the view's note");
    assert_eq!(
        note.text,
        "Nothing in this folder matches; press Enter to search its subfolders too."
    );
    assert_eq!(note.labels, ["Search &Computer", "Search H&ome"]);

    narrow_to(&mut ex, "", &mut ctx);
    assert_eq!(shown(&ex), ["report.txt"]);
    assert_eq!(ex.sv.note, None);
}

/// A folder holding `report.txt` and `sub/inner.txt`, searching finds `inner.txt`, and reads on
/// a listing thread (Enter's search) wait on the returned gate's write lock.
fn folder_with_searches_held(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer, Arc<RwLock<()>>) {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    dir.file("report.txt", "x");
    dir.file("sub/inner.txt", "x");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    ex.search_run = |q, _| Ok(vec![q.root.join("sub/inner.txt")].into());
    let gate = Arc::new(RwLock::new(()));
    ex.held = Some(gate.clone());
    (dir, ex, gate)
}

#[test]
fn a_search_result_that_is_renamed_stays_selected_once_a_slow_search_lands() {
    // Selecting the next result instead would have Delete send that one to the Recycle Bin.
    for (new, left) in [("inner zeta.txt", 1), ("other.txt", 0)] {
        let mut ctx = test_ctx();
        let (dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
        let sub = dir.path().join("sub");
        sub.file("inner b.txt", "x");
        ex.search_run = |q, _| {
            let found = std::fs::read_dir(q.root.join("sub")).expect("the folder");
            let found = found.map(|e| e.expect("an entry").path());
            let inner = found.filter(|p| p.to_string_lossy().contains("inner"));
            Ok(inner.collect::<Vec<_>>().into())
        };
        narrow_to(&mut ex, "inner", &mut ctx);
        press(&mut ex, keysym::RETURN, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
        ex.select_paths(&[sub.join("inner.txt")]);

        let (from, to) = (sub.join("inner.txt"), sub.join(new));
        std::fs::rename(&from, &to).expect("rename");
        let closed = gate.write().expect("lock");
        ex.refresh(&mut ctx);
        ex.select_renamed(vec![to.clone()], Some(ex.touches), &mut ctx);
        assert!(ex.search_job.is_some(), "the search still runs");
        drop(closed);
        wake_until(&mut ex, &mut ctx, |ex| ex.search_job.is_none());
        assert_eq!(ex.items.len(), left + 1, "{new}");
        assert_eq!(ex.selection_paths(), vec![to; left], "{new}");
    }
}

#[test]
fn a_search_under_way_names_itself_and_drops_the_press_enter_note() {
    let mut ctx = test_ctx();
    let (dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
    narrow_to(&mut ex, "inner", &mut ctx);
    assert!(ex.items.is_empty() && ex.search.asked().is_none(), "typing reads nothing below");
    let closed = gate.write().expect("lock");
    press(&mut ex, keysym::RETURN, &mut ctx);
    assert!(ex.search.running());
    let name = dir.path().file_name().expect("a name").to_string_lossy();
    assert_eq!(ex.view_name(), format!("Search results in {name}"));
    assert_eq!(ex.status.panels[0].text, "Searching...");
    let note = ex.sv.note.as_ref().expect("the view's note");
    assert_eq!(note.text, "Searching...");
    assert!(note.labels.is_empty(), "the note has no buttons");
    ex.context_menu_key(&mut ctx);
    assert!(ex.popup.is_some());

    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert_eq!(shown(&ex), ["inner.txt"]);
    assert!(ex.popup.is_none(), "the menu goes with the list it opened over");
    assert_eq!(ex.sv.note, None);
    assert_eq!(ex.status.panels[0].text, "1 object");
}

#[test]
fn a_search_started_over_the_whole_folder_says_it_searches() {
    let mut ctx = test_ctx();
    let (_dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
    let closed = gate.write().expect("lock");
    ex.search_focus();
    ex.navrow.search.key(reprisekit::textedit::EditKey::Insert("inner".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    assert!(ex.search.running());
    assert_eq!(shown(&ex), ["report.txt", "sub"]);
    assert_eq!(ex.status.panels[0].text, "Searching...");
    assert_eq!(ex.facts_for(&mut ctx.icons, ctx.theme.text).subtitle, "Searching...");
    drop(closed);
}

#[test]
fn a_deleted_result_leaves_before_the_search_that_looks_again_answers() {
    let mut ctx = test_ctx();
    let (dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
    dir.file("sub/inner-2.txt", "x");
    ex.search_run =
        |q, _| Ok(["inner.txt", "inner-2.txt"].map(|n| q.root.join("sub").join(n)).to_vec().into());
    narrow_to(&mut ex, "inner", &mut ctx);
    press(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert_eq!(shown(&ex), ["inner-2.txt", "inner.txt"]);

    let closed = gate.write().expect("lock");
    ex.erase_now(&[dir.path().join("sub/inner.txt")], &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.search.running());
    assert_eq!(shown(&ex), ["inner-2.txt"]);
    drop(closed);
}

#[test]
fn renamed_results_show_their_names_before_the_search_that_looks_again_answers() {
    let mut ctx = test_ctx();
    let (dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
    let sub = dir.path().join("sub");
    sub.file("inner-2.txt", "x");
    ex.search_run =
        |q, _| Ok(["inner.txt", "inner-2.txt"].map(|n| q.root.join("sub").join(n)).to_vec().into());
    narrow_to(&mut ex, "inner", &mut ctx);
    press(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    ex.select_paths(&[sub.join("inner.txt")]);

    let closed = gate.write().expect("lock");
    // An Undo of a swap reports both names as left, and gives both again.
    for name in ["inner.txt", "inner-2.txt"] {
        ex.departures.removed(sub.join(name));
    }
    let steps = [
        ("inner.txt", "between"),
        ("inner-2.txt", "inner.txt"),
        ("between", "inner-2.txt"),
        ("inner-2.txt", "zeta.txt"),
    ];
    ex.follow_renames(&steps.map(|(from, to)| (sub.join(from), sub.join(to))), &mut ctx);
    ex.refresh(&mut ctx);
    assert!(ex.search.running());
    assert_eq!(shown(&ex), ["inner.txt", "zeta.txt"]);
    ex.follow_rename(&sub, &dir.path().join("papers"), &mut ctx);
    assert_eq!(ex.selection_paths(), [dir.path().join("papers/zeta.txt")]);
    assert!(ex.sv.entries.iter().all(|e| e.folder.ends_with("papers")));
    drop(closed);
}

#[test]
fn escape_while_a_search_runs_brings_back_the_whole_folder() {
    let mut ctx = test_ctx();
    let (_dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
    narrow_to(&mut ex, "inner", &mut ctx);
    let closed = gate.write().expect("lock");
    press(&mut ex, keysym::RETURN, &mut ctx);
    press(&mut ex, keysym::ESCAPE, &mut ctx);
    ex.follow_search_text(std::time::Instant::now(), &mut ctx);
    assert!(ex.search.asked().is_none());
    assert_eq!(ex.navrow.search.text(), "");
    assert_eq!(shown(&ex), ["report.txt", "sub"]);
    assert_eq!(ex.sv.note, None);
    assert!(ex.reading.is_none(), "no relisting");
    assert!(ex.status.panels[0].text.starts_with("2 objects"));
    drop(closed);
}

#[test]
fn escape_after_a_change_and_a_refresh_during_a_search_relists() {
    let mut ctx = test_ctx();
    let (dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
    ex.watch = None;
    narrow_to(&mut ex, "inner", &mut ctx);
    let closed = gate.write().expect("lock");
    press(&mut ex, keysym::RETURN, &mut ctx);
    dir.file("new.txt", "x");
    assert!(ex.search.hold_change(), "the watch's change is held for the run");
    ex.run(Command::Refresh, &mut ctx);
    assert!(ex.search.running());
    press(&mut ex, keysym::ESCAPE, &mut ctx);
    drop(closed);
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
    assert_eq!(shown(&ex), ["new.txt", "report.txt", "sub"]);
}

#[test]
fn escape_after_a_search_dropped_a_relist_relists() {
    let mut ctx = test_ctx();
    let (dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
    ex.watch = None;
    narrow_to(&mut ex, "inner", &mut ctx);
    let held = Held::listings(&mut ex);
    dir.file("new.txt", "x");
    ex.refresh(&mut ctx);
    assert!(ex.reading.is_some());
    let closed = gate.write().expect("lock");
    press(&mut ex, keysym::RETURN, &mut ctx);
    press(&mut ex, keysym::ESCAPE, &mut ctx);
    assert!(ex.reading.is_some());
    assert_eq!(shown(&ex), ["report.txt", "sub"]);
    assert_eq!(ex.sv.note, None);
    assert!(ex.status.panels[0].text.starts_with("2 objects"));
    drop((closed, held));
    ex.held_listings = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
    assert_eq!(shown(&ex), ["new.txt", "report.txt", "sub"]);
}

/// A key typed into the focused field, as the seat delivers it.
pub(super) fn typed(c: char, ctrl: bool) -> repriseapp::KeyInput {
    let sym = c as u32;
    let utf8 = (!ctrl).then(|| c.to_string());
    repriseapp::KeyInput::pressed(
        sym,
        utf8.as_deref(),
        repriseapp::Mods { ctrl, ..Default::default() },
    )
}

#[test]
fn enter_right_after_typing_searches_the_subfolders() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("week 1/lecture-01.txt", "x");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.search_run = |q, _| Ok(vec![q.root.join("week 1/lecture-01.txt")].into());
    ex.search_focus();
    for c in "lecture-0".chars() {
        ex.event(MAIN, Event::Key(typed(c, false)), &mut ctx);
    }
    let enter = key_in(keysym::RETURN);
    ex.event(MAIN, Event::Key(enter), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    drop(ex.follow_search_text(std::time::Instant::now() + search::NARROW_AFTER * 2, &mut ctx));
    assert_eq!(shown(&ex), ["lecture-01.txt"]);
    assert!(ex.narrow.applied.is_empty());
    assert!(ex.sv.note.is_none());
}

#[test]
fn a_search_that_finds_nothing_says_it_looks_at_names_only_or_why_it_cannot_look() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("shopping.txt", "milk");
    let runs: [(crate::search::Runner, String); 2] = [
        (
            |_, _| Ok(Vec::new().into()),
            "No items match your search. Search looks at names, kinds, sizes and dates, never \
             inside files."
                .into(),
        ),
        (|_, _| Err(Unsearchable::NoIndex), Unsearchable::NoIndex.says()),
    ];
    for (run, says) in runs {
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.search_run = run;
        ex.search_focus();
        ex.navrow.search.key(reprisekit::textedit::EditKey::Insert("milk".into()));
        press(&mut ex, keysym::RETURN, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
        assert!(ex.items.is_empty());
        let note = ex.sv.note.as_ref().expect("the view's note");
        assert_eq!(note.text, says);
        assert!(note.labels.is_empty(), "the note has no buttons");
    }
}

#[test]
fn enter_keeps_the_caret_in_the_search_field_to_refine_the_query() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("shopping.txt", "x");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.search_run = |q, _| Ok(vec![q.root.join("shopping.txt")].into());
    ex.search_focus();
    for c in "shop".chars() {
        ex.key(typed(c, false), &mut ctx);
    }
    press(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert_eq!(shown(&ex), ["shopping.txt"]);
    assert_eq!(ex.focus, Focus::Search);

    ex.key(typed('a', true), &mut ctx);
    for c in "milk".chars() {
        ex.key(typed(c, false), &mut ctx);
    }
    assert_eq!(ex.navrow.search.text(), "milk");
    assert!(ex.sv.selection.set.is_empty());
}

/// A folder narrowed to a miss whose note's search-again buttons are stubbed to answer
/// `<text>.txt` under the folder searched.
fn missed(ctx: &mut Ctx) -> (tempfile::TempDir, Place, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("report.txt", "x");
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), ctx);
    ex.search_run = |q, _| Ok(vec![q.root.join(format!("{}.txt", q.text))].into());
    narrow_to(&mut ex, "zzz", ctx);
    (dir, here, ex)
}

#[test]
fn alt_c_on_a_narrowing_miss_searches_the_root_and_back_returns() {
    let mut ctx = test_ctx();
    let (_dir, here, mut ex) = missed(&mut ctx);
    ex.event(crate::MAIN, alt('c'), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert_eq!(ex.place, Place::Folder(PathBuf::from("/")));
    assert_eq!(ex.navrow.search.text(), "zzz");
    assert_eq!(ex.search.caption(&[]).as_deref(), Some("Search results in /"));
    assert_eq!(shown(&ex), ["zzz.txt"]);

    ex.run(Command::Back, &mut ctx);
    ex.run(Command::Back, &mut ctx);
    assert_eq!(ex.place, here);
}

#[test]
fn a_click_on_search_home_or_alt_o_searches_home() {
    use reprisekit::access::accesskit::Role;
    let mut ctx = test_ctx();
    let (_dir, here, mut ex) = missed(&mut ctx);
    let mut tree = reprisekit::access::Tree::window("", ctx.size);
    crate::window::access(&ex, &mut tree, &ctx);
    let id = tree.find(Role::Button, "Search Home").expect("a reader hears it");
    let b = tree.get(id).and_then(|n| n.bounds()).expect("bounds");
    let (x, y) = (((b.x0 + b.x1) / 2.0) as i32, ((b.y0 + b.y1) / 2.0) as i32);
    ex.event(crate::MAIN, press_at(x, y, 5000), &mut ctx);
    assert_eq!(ex.place, here, "the button acts on its release");
    ex.event(crate::MAIN, release_at(x, y), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert_eq!(ex.place, Place::Home);
    assert_eq!(shown(&ex), ["zzz.txt"]);

    ex.run(Command::Back, &mut ctx);
    ex.run(Command::Back, &mut ctx);
    narrow_to(&mut ex, "yyy", &mut ctx);
    ex.event(crate::MAIN, alt('o'), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert_eq!(ex.place, Place::Home);
    assert_eq!(shown(&ex), ["yyy.txt"]);
}

#[test]
fn a_narrowing_miss_leaves_alt_h_to_help_and_enter_inert() {
    let mut ctx = test_ctx();
    let (_dir, here, mut ex) = missed(&mut ctx);
    ex.event(crate::MAIN, alt('h'), &mut ctx);
    assert_eq!(ex.bar.open, Some(5), "Alt+H opens Help");
    assert_eq!(ex.place, here);
    ex.bar.close();
    ex.focus = Focus::View;
    assert!(ex.sv.note.is_some());
    ex.event(crate::MAIN, Event::Key(key_in(keysym::RETURN)), &mut ctx);
    assert_eq!(ex.place, here, "Enter searches nowhere");
    assert!(ex.search.asked().is_none());
}

#[test]
fn a_narrowing_keeps_the_item_whose_name_is_being_edited() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["report.txt", "other.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.navrow.search.key(reprisekit::textedit::EditKey::Insert("rep".into()));
    let t0 = std::time::Instant::now();
    ex.follow_search_text(t0, &mut ctx);

    let other = dir.path().join("other.txt");
    ex.select_paths(std::slice::from_ref(&other));
    ex.focus = crate::Focus::View;
    ex.run(Command::Rename, &mut ctx);
    ex.follow_search_text(t0 + search::NARROW_AFTER, &mut ctx);
    assert_eq!(shown(&ex), ["other.txt", "report.txt"]);
    let i = ex.index_of(&other).expect("the edited item stays");
    assert_eq!(ex.sv.edit.as_ref().map(|(j, _)| *j), Some(i));
}

#[test]
fn a_folder_with_only_hidden_items_says_how_many() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let place = Place::Folder(dir.path().to_path_buf());
    let note = |ex: &Explorer| ex.sv.note.as_ref().map(|n| n.text.clone());
    let stat = std::fs::read_to_string("/proc/self/stat").expect("our own stat");
    let start = stat.rsplit(") ").next().and_then(|s| s.split(' ').nth(19)).expect("a start time");
    let part = |start: &str| format!(".reprise-{}-{start}.part", std::process::id());
    dir.file(part(start), "half");
    let ex = test_explorer(place.clone(), &mut ctx);
    assert_eq!(note(&ex).as_deref(), Some("This folder is empty."), "a copy under way");
    std::fs::rename(dir.path().join(part(start)), dir.path().join(part("1"))).unwrap();
    let ex = test_explorer(place.clone(), &mut ctx);
    let left = "what a crash left";
    assert_eq!(note(&ex).as_deref(), Some("This folder holds only 1 hidden item."), "{left}");
    std::fs::remove_file(dir.path().join(part("1"))).unwrap();

    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let ex = test_explorer(place.clone(), &mut ctx);
    assert_eq!(note(&ex).as_deref(), Some("This folder holds only 1 hidden item."));
    dir.file(".env", "");
    let ex = test_explorer(place, &mut ctx);
    assert_eq!(note(&ex).as_deref(), Some("This folder holds only 2 hidden items."));

    let zip = dir.path().join("dots.zip");
    let made = std::process::Command::new("bsdtar")
        .current_dir(dir.path())
        .args(["-a", "-cf", "dots.zip", ".env", ".git"])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    let ex = test_explorer(Place::Archive(zip, PathBuf::new()), &mut ctx);
    assert_eq!(note(&ex).as_deref(), Some("This folder holds only 2 hidden items."));
}

#[test]
fn a_selected_folder_leaves_the_size_panel_blank() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("letters/a.txt", "abc");
    dir.file("b.txt", "abcd");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let mut size = |names: &[&str]| {
        let paths: Vec<_> = names.iter().map(|n| dir.path().join(n)).collect();
        ex.select_paths(&paths);
        ex.refresh_chrome(&mut ctx);
        ex.status.panels[1].text.clone()
    };
    assert_eq!(size(&["letters"]), "");
    assert_eq!(size(&["letters", "b.txt"]), "4 bytes");
    assert_eq!(size(&["b.txt"]), "4 bytes");
}

#[test]
fn an_empty_folder_says_so() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (mut ctx, mut ex) = folder_window(dir.path());
    assert_eq!(ex.sv.note.as_ref().map(|n| n.text.as_str()), Some("This folder is empty."));
    assert!(ex.sv.note.as_ref().is_some_and(|n| n.labels.is_empty()), "no button");

    dir.file("a.txt", "x");
    ex.refresh(&mut ctx);
    assert_eq!(ex.items.len(), 1);
    assert_eq!(ex.sv.note, None);
}

#[test]
fn a_folder_that_cannot_be_read_does_not_say_it_is_empty() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (mut ctx, gone) = folder_window(dir.path().join("gone"));
    assert_eq!(gone.sv.note.as_ref().map(|n| n.text.as_str()), Some("This folder can't be read."));
    let u = ctx.theme.text;
    assert_eq!(gone.facts_for(&mut ctx.icons, u).subtitle, "", "the details pane gives no count");
    let panels = |ex: &Explorer| -> Vec<String> {
        ex.status.panels.iter().take(2).map(|p| p.text.clone()).collect()
    };
    assert_eq!(panels(&gone), ["", ""]);
    let mut empty = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    // As while a new window's folder is still read.
    let listed = std::mem::take(&mut empty.generation);
    empty.refresh_chrome(&mut ctx);
    assert_eq!(empty.facts_for(&mut ctx.icons, u).subtitle, "");
    assert_eq!(panels(&empty), ["", ""]);
    empty.generation = listed;
    empty.refresh_chrome(&mut ctx);
    assert_eq!(empty.facts_for(&mut ctx.icons, u).subtitle, "0 items");

    let locked = dir.folder("locked");
    locked.file("a.txt", "x");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let ex = test_explorer(Place::Folder(locked.clone()), &mut ctx);
    assert_eq!(
        ex.sv.note.as_ref().map(|n| n.text.as_str()),
        Some("You can't open this folder. Access is denied.")
    );
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}
