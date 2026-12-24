use super::*;
use std::path::Path;
use std::sync::{Arc, RwLock};

#[test]
fn a_refresh_keeps_the_selection_when_its_index_moves() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let c = ex
        .items
        .iter()
        .position(|it| it.name == "c.txt")
        .expect("c.txt");
    ex.sv.selection.set_only(Some(c));

    std::fs::write(dir.path().join("a.txt"), "x").expect("write");
    ex.refresh(&mut ctx);

    let c = ex
        .items
        .iter()
        .position(|it| it.name == "c.txt")
        .expect("c.txt");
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
    std::fs::remove_dir(dir.join("Box")).expect("rmdir");
    ex.refresh(&mut ctx);
    assert_eq!(picked(&ex), [""; 0]);
    let near = ex.sv.selection.focus.map(|i| ex.items[i].name.as_str());
    assert_eq!(near, Some("Crate"), "the keyboard stays near");

    let place = ex.place.clone();
    let held = |ctrl, shift| repriseapp::Mods {
        ctrl,
        shift,
        ..Default::default()
    };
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
    assert_eq!(picked(&ex), ["Crate"], "an arrow picks it");
    let enter = repriseapp::Event::Key(key_in(keysym::RETURN));
    ex.event(crate::MAIN, enter, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.place == Place::Folder(dir.join("Crate"))
    });
}

#[test]
fn the_rest_of_a_selection_stays_when_another_program_removes_one_of_it() {
    let mut ctx = test_ctx();
    let names = ["Apple", "Box", "Crate"];
    let (_top, dir, mut ex) = folders(&names, &["Apple", "Box"], &mut ctx);
    std::fs::remove_dir(dir.join("Box")).expect("rmdir");
    ex.refresh(&mut ctx);
    assert_eq!(picked(&ex), ["Apple"]);
}

/// The listing without the entries shows before the operation's report, after it, or after it from
/// a folder that answers late.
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
                let gate = Arc::new(RwLock::new(()));
                let closed = gate.write().expect("lock");
                if order == "late listing" {
                    ex.held_listings = Some(gate.clone());
                }
                match moved {
                    true => {
                        let to = top.path().join("elsewhere");
                        std::fs::create_dir(&to).expect("mkdir");
                        ex.put_all(&paths, &to, &|_| Some(DropOp::Move), true, &mut ctx);
                        wake_until(&mut ex, &mut ctx, |ex| {
                            ex.put.is_some() || !dir.join(gone[1]).exists()
                        });
                    }
                    false => {
                        let erase = |p: &PathBuf| (p.clone(), reprisefs::bincap::Plan::Erase);
                        let plan = paths.iter().map(erase).collect();
                        let job =
                            crate::removing::PendingRemoval::delete(plan, None, String::new());
                        ex.remove(job, &ctx);
                    }
                }
                if order == "listing" {
                    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
                    while paths.iter().any(|p| p.exists()) {
                        assert!(std::time::Instant::now() < end, "the entries go");
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                    ex.refresh(&mut ctx);
                    if ex.put.is_some() || ex.removing.is_some() {
                        assert_eq!(picked(&ex), [""; 0], "no report yet");
                    }
                }
                ex.finish_puts(&mut ctx);
                drop(closed);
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

/// Waits until the folder watch told of `path`, and takes in what it told.
fn told_of(ex: &mut Explorer, ctx: &mut Ctx, path: &Path) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while ex.departures.new_name(path).is_none() {
        assert!(std::time::Instant::now() < end, "the watch tells of it");
        std::thread::sleep(std::time::Duration::from_millis(2));
        ex.note_renames();
    }
    ex.refresh(ctx);
}

/// A download that finishes loses its `.part`, whether its folder is listed again on the watch's
/// wake or before it.
#[test]
fn an_entry_another_program_renames_stays_selected_under_its_new_name() {
    for before_the_wake in [false, true] {
        let mut ctx = test_ctx();
        let names = ["film.part", "gown", "zebra"];
        let (_top, dir, mut ex) = folders(&names, &["film.part"], &mut ctx);
        wake_until(&mut ex, &mut ctx, watched);
        std::fs::rename(dir.join("film.part"), dir.join("film")).expect("mv");
        if before_the_wake {
            told_of(&mut ex, &mut ctx, &dir.join("film.part"));
        }
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.index_of(&dir.join("film")).is_some()
        });
        assert_eq!(picked(&ex), ["film"], "before the wake: {before_the_wake}");
    }
    let mut ctx = test_ctx();
    let (_top, dir, mut ex) = folders(&["film.part", "gown"], &["film.part"], &mut ctx);
    ex.watch = None;
    std::fs::rename(dir.join("film.part"), dir.join("film")).expect("mv");
    ex.refresh(&mut ctx);
    assert_eq!(picked(&ex), [""; 0], "no watch paired the names");
}

/// A download deleted and started again, with the folder listed between the steps or once after
/// all of them.
#[test]
fn a_removed_entrys_name_used_again_does_not_lead_the_selection_to_another_file() {
    for listed_between in [false, true] {
        let mut ctx = test_ctx();
        let (_top, dir, mut ex) = folders(&["film.part", "gown"], &["film.part"], &mut ctx);
        wake_until(&mut ex, &mut ctx, watched);
        let part = dir.join("film.part");
        std::fs::remove_dir(&part).expect("rmdir");
        if listed_between {
            wake_until(&mut ex, &mut ctx, |ex| ex.items.len() == 1 && watched(ex));
        }
        std::fs::create_dir(&part).expect("mkdir");
        if listed_between {
            wake_until(&mut ex, &mut ctx, |ex| ex.items.len() == 2 && watched(ex));
        }
        std::fs::rename(&part, dir.join("film")).expect("mv");
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.index_of(&dir.join("film")).is_some()
        });
        assert_eq!(picked(&ex), [""; 0], "listed between: {listed_between}");
    }
}

#[test]
fn the_rename_box_stays_on_an_entry_another_program_renames() {
    let mut ctx = test_ctx();
    let (_top, dir, mut ex) = folders(&["film.part", "gown"], &["film.part"], &mut ctx);
    wake_until(&mut ex, &mut ctx, watched);
    ex.run(Command::Rename, &mut ctx);
    assert!(ex.renaming());
    std::fs::rename(dir.join("film.part"), dir.join("zebra")).expect("mv");
    told_of(&mut ex, &mut ctx, &dir.join("film.part"));
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.index_of(&dir.join("zebra")).is_some()
    });
    let boxed = ex.sv.edit.as_ref().map(|(i, _)| ex.items[*i].name.as_str());
    assert_eq!(boxed, Some("zebra"));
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
    std::fs::write(sub.join("inner b.txt"), "x").expect("write");
    ex.search_run = |q, _| {
        let found = ["inner b.txt", "inner.txt"].map(|n| q.root.join("sub").join(n));
        Some(found.into_iter().filter(|p| p.exists()).collect())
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

/// Two non-UTF-8 names can show as the same text; a refresh still selects only the file that was selected.
#[test]
fn a_refresh_keeps_the_selection_apart_when_two_names_show_alike() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in [b"a\xfe.txt".as_slice(), b"a\xff.txt".as_slice()] {
        std::fs::write(dir.path().join(std::ffi::OsStr::from_bytes(name)), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    assert_eq!(ex.items[0].name, ex.items[1].name);
    let picked = ex.items[1].path.clone();
    ex.sv.selection.set_only(Some(1));

    ex.refresh(&mut ctx);

    let chosen: Vec<&std::path::Path> = ex
        .sv
        .selection
        .set
        .iter()
        .map(|&i| ex.items[i].path.as_path())
        .collect();
    assert_eq!(
        chosen,
        [picked.as_path()],
        "only the picked file is selected"
    );
}

/// Expanding and collapsing the same node over and over must not grow
/// `tree_places`: `fill_node` renumbers the live nodes, so the table
/// stays the size of the tree rather than the size of its history.
#[test]
fn refilling_a_node_does_not_grow_the_place_table() {
    fn live(nodes: &[Node]) -> usize {
        nodes.iter().map(|n| 1 + live(&n.children)).sum()
    }
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let root = vec![0];
    ex.fill_node(root.clone(), &mut ctx);
    let once = ex.tree_places.len();
    for _ in 0..5 {
        ex.fill_node(root.clone(), &mut ctx);
    }
    assert_eq!(ex.tree_places.len(), once);
    assert_eq!(ex.tree_places.len(), live(&ex.tree.roots));
}

/// A Folders node whose read does not answer (a dead mount) stays open and empty, is not read a
/// second time while it waits, and fills on the wake after the read lands.
#[test]
fn a_folders_node_read_late_fills_on_a_later_wake() {
    let dir = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir shown in the tree");
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(sub.join("inner")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let place = Place::Folder(sub);
    let path = ex.tree_path_of(&place).expect("sub's node");
    ex.tree.node_mut(&path).expect("node").expanded = true;
    let read = ex.kids_reader(&path, place.clone());
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    let job = repriseapp::listjob::Job::spawn(None, move || {
        gate.recv().ok();
        read()
    });
    ex.filling.push(crate::foldertree::Fill::new(
        place.clone(),
        path.clone(),
        job,
    ));

    ex.fill_node(path.clone(), &mut ctx);
    assert_eq!(ex.filling.len(), 1, "the node is read once");
    assert!(ex.tree.node(&path).expect("node").children.is_empty());

    answer.send(()).expect("send");
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    let node = ex.tree.node(&path).expect("node");
    assert!(node.expanded, "the node stays open");
    let labels: Vec<&str> = node.children.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, ["inner"]);
}

/// The Desktop node's children are read on a listing thread when the tree is built: a symlink
/// among them may point into a mount that never answers.
#[test]
fn building_the_tree_reads_the_desktop_off_the_loop() {
    use std::sync::{Arc, RwLock};
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let gate = Arc::new(RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.build_tree(&mut ctx);
    let root = &ex.tree.roots[0];
    assert!(
        root.expanded && root.children.is_empty(),
        "nothing read yet"
    );

    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    assert!(!ex.tree.roots[0].children.is_empty());
}

/// A Folders node on the way to the folder shown that does not answer (a Desktop on a home that
/// stopped answering) holds neither the listing nor the loop: the folder lists, and the node fills
/// once its own read lands.
#[test]
fn a_listing_lands_while_a_folders_node_on_its_way_does_not_answer() {
    let dir = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir shown in the tree");
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(sub.join("inner")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let place = Place::Folder(sub);
    let path = ex.tree_path_of(&place).expect("sub's node");
    let gate = Arc::new(RwLock::new(()));
    let closed = gate.write().expect("lock");
    (ex.held, ex.held_trees) = (Some(gate.clone()), Some(gate.clone()));
    ex.run(Command::GoTo(place.clone()), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
    assert_eq!(shown(&ex), ["inner"], "the folder lists");
    assert!(ex.tree.node(&path).expect("node").children.is_empty());
    assert_eq!(ex.filling.len(), 1, "its node is read on its own");

    drop(closed);
    (ex.held, ex.held_trees) = (None, None);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    let node = ex.tree.node(&path).expect("node");
    assert!(node.expanded, "the tree follows the folder");
    let labels: Vec<&str> = node.children.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, ["inner"]);
    assert_eq!(ex.tree.selected, Some(path));
}

/// Relists past the listing pool's thread cap while a Folders node on the way does not answer
/// hold one read of that node, so a listing of another folder still lands.
#[test]
fn relists_past_a_node_that_does_not_answer_hold_one_read_of_it() {
    let dir = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir shown in the tree");
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(sub.join("inner")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let place = Place::Folder(sub);
    let gate = Arc::new(RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held_trees = Some(gate.clone());
    ex.run(Command::GoTo(place.clone()), &mut ctx);
    for _ in 0..=repriseapp::listjob::MAX_ALL_THREADS {
        ex.run(Command::Refresh, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
    }
    assert_eq!(shown(&ex), ["inner"], "the folder lists");
    assert_eq!(ex.filling.len(), 1, "the node's read is the tree's fill");
    assert_eq!(Arc::strong_count(&gate), 3, "one read of the node is out");

    ex.run(
        Command::GoTo(Place::Folder(dir.path().to_path_buf())),
        &mut ctx,
    );
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
    assert_eq!(shown(&ex), ["sub"], "a listing of another folder lands");
    drop(closed);
    ex.held_trees = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
}

/// Navigating back and forth faster than the listings land, while the Folders nodes on the way do
/// not answer, holds one read of each node.
#[test]
fn quick_navigation_past_nodes_that_do_not_answer_holds_one_read_of_each() {
    let dir = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir shown in the tree");
    let places = ["a", "b"].map(|name| {
        let at = dir.path().join(name);
        std::fs::create_dir_all(at.join("inner")).expect("mkdir");
        Place::Folder(at)
    });
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let trees = Arc::new(RwLock::new(()));
    let closed = trees.write().expect("lock");
    ex.held_trees = Some(trees.clone());
    ex.held_listings = Some(Arc::new(RwLock::new(())));
    for i in 0..40 {
        ex.run(Command::GoTo(places[i % 2].clone()), &mut ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // A visit to a folder whose listing already landed is a refresh, which reads the unheld parent
    // of its unopened node again.
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.reading.is_none() && ex.filling.iter().all(|f| places.contains(&f.place))
    });
    // The listings left behind end on their own threads.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while Arc::strong_count(&trees) > 4 && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(Arc::strong_count(&trees), 4, "one read of each node is out");
    assert_eq!(ex.filling.len(), 2, "each node's read is its fill");
    drop(closed);
    (ex.held_trees, ex.held_listings) = (None, None);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
}

/// A window heads for the folder clicked while its listing is still read, so a start naming the
/// folder it leaves opens a window of its own; going back drops the read and heads home again.
#[test]
fn a_window_heads_for_a_folder_whose_listing_is_still_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let next = Place::Folder(dir.path().join("next"));
    std::fs::create_dir(dir.path().join("next")).expect("mkdir");
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ctx = test_ctx();
    let mut ex = test_explorer(here.clone(), &mut ctx);
    assert_eq!(ex.heading(), &here);
    let gate = Arc::new(RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held_listings = Some(gate.clone());
    ex.run(Command::GoTo(next.clone()), &mut ctx);
    assert_eq!(ex.place, here, "the listing has not landed");
    assert_eq!(ex.heading(), &next);
    ex.run(Command::GoTo(here.clone()), &mut ctx);
    assert_eq!(ex.heading(), &here, "going back drops the read");
    drop(closed);
    ex.held_listings = None;
}

/// A Folders node read again after a file operation (a folder made in it) reads on a listing
/// thread: one that does not answer (a dead mount) leaves the node as it was and fills on a wake.
#[test]
fn a_folders_refill_that_does_not_answer_fills_on_a_later_wake() {
    let dir = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir shown in the tree");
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
    let gate = Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.refill_tree_node(&here, &mut ctx);
    assert_eq!(
        labels(&ex),
        ["old"],
        "the node keeps its rows while the read waits"
    );
    assert_eq!(ex.filling.len(), 1);

    drop(closed);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    assert_eq!(labels(&ex), ["new", "old"]);
}

/// A refill asked for while a read of the node that began before the change is out reads the node
/// again once that read lands.
#[test]
fn a_folders_refill_during_an_older_read_reads_the_node_again() {
    let dir = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir shown in the tree");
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
    ex.filling.push(crate::foldertree::Fill::new(
        here.clone(),
        path.clone(),
        job,
    ));

    std::fs::create_dir(dir.path().join("new")).expect("mkdir");
    ex.refill_tree_node(&here, &mut ctx);
    assert_eq!(ex.filling.len(), 1, "the refill waits for the read out");

    answer.send(()).expect("send");
    for _ in 0..500 {
        if ex.filling.is_empty() && labels(&ex).len() == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        ex.wake(&mut ctx);
    }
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
    let twin = ex.tree.node(&first).expect("node").clone();
    ex.tree.roots.push(twin);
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
    let dir = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir");
    let mut ctx = test_ctx();
    let (mut ex, _, first, twin) = twin_nodes(dir.path(), &mut ctx);
    let gate = Arc::new(RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.fill_node(twin.clone(), &mut ctx);
    assert!(kids(&ex, &twin).is_empty(), "the read is held");
    ex.fill_node(first.clone(), &mut ctx);
    assert_eq!(ex.filling.len(), 2, "each node is read");

    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    assert_eq!(kids(&ex, &twin), ["inner"]);
    assert_eq!(kids(&ex, &first), ["inner"]);

    let gate = Arc::new(RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    std::fs::create_dir(dir.path().join("sub/new")).expect("mkdir");
    ex.fill_node(twin.clone(), &mut ctx);
    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    assert_eq!(kids(&ex, &twin), ["inner", "new"], "the node opened");
    assert_eq!(
        kids(&ex, &first),
        ["inner"],
        "the other node waits for its own read"
    );
}

#[test]
fn a_new_folder_refills_every_opened_node_of_its_parent() {
    let dir = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir");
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
    let shown = share.join("Backup/2026");
    std::fs::create_dir_all(&shown).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(shown.clone()), &mut ctx);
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
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.reading.is_none() && ex.going.is_none()
        });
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
    let shown = dir.path().join("media/usb/photos");
    std::fs::create_dir_all(&shown).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    ex.watch = None;
    let open = |ex: &Explorer| crate::foldertree::expanded_dirs(&ex.tree, &ex.tree_places);
    let before = open(&ex);
    std::fs::remove_dir_all(dir.path().join("media/usb")).expect("rmdir");
    ex.show(Place::Folder(shown.clone()), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.reading.is_none() && ex.filling.is_empty()
    });
    assert_eq!(ex.place, Place::Folder(shown.clone()));
    assert_eq!(open(&ex), before);
    std::fs::create_dir_all(&shown).expect("mkdir");
    ex.show(Place::Folder(shown), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.reading.is_none() && ex.filling.is_empty()
    });
    assert_ne!(open(&ex), before, "a folder that is there unfolds");
}

/// The shown folder's parent renamed away: which folders still exist is asked on a listing
/// thread, so on a dead mount the window stays where it is and goes to the nearest folder left on
/// the wake after the answer.
#[test]
fn a_gone_folder_whose_check_answers_late_is_followed_on_a_later_wake() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let shown = dir.path().join("a/b");
    std::fs::create_dir_all(&shown).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(shown.clone());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    // The folder watch would follow the rename in place to a2/b on a wake of its own.
    ex.watch = None;
    std::fs::rename(dir.path().join("a"), dir.path().join("a2")).expect("rename");

    let gate = Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    assert_eq!(ex.follow_gone(&shown, &mut ctx), Reply::none());
    assert_eq!(ex.place, here, "the window waits for the check");

    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.place != here);
    assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
}

/// The tree menu's Delete on the shown folder: the re-listing after the delete finds the folder
/// gone and the window goes to the folder above.
#[test]
fn deleting_the_shown_folder_goes_to_the_folder_above() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let shown = dir.path().join("shown");
    std::fs::create_dir_all(shown.join("inner")).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(shown.clone());
    let mut ex = test_explorer(here.clone(), &mut ctx);

    ex.delete_now(std::slice::from_ref(&shown), &[true], &mut ctx);
    ex.finish_puts(&mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.place != here);

    assert!(!shown.exists());
    assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
}

#[test]
fn a_refresh_keeps_the_scroll_position() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for i in 0..80 {
        std::fs::write(dir.path().join(format!("f{i:03}.txt")), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.mode = reprisekit::controls::shellview::Mode::Details;
    ex.sv.top = 20;

    std::fs::write(dir.path().join("f999.txt"), "x").expect("write");
    ex.refresh(&mut ctx);
    assert_eq!(ex.items.len(), 81, "the new file is listed");
    assert_eq!(ex.sv.top, 20, "the view stayed where it was");

    for i in 0..80 {
        std::fs::remove_file(dir.path().join(format!("f{i:03}.txt"))).expect("rm");
    }
    ex.refresh(&mut ctx);
    assert_eq!(ex.items.len(), 1);
    assert_eq!(ex.sv.top, 0);

    ex.sv.top = 0;
    let up = ex.place.parent().expect("a parent");
    ex.go(up, &mut ctx);
    assert_eq!(ex.sv.top, 0);
}

/// Whether the shown folder's watch, added on a listing thread, is in place.
fn watched(ex: &Explorer) -> bool {
    ex.watch.as_ref().is_some_and(|w| w.added())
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
    std::fs::create_dir(&old).expect("mkdir");
    std::fs::write(old.join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(old.clone()), &mut ctx);
    wake_until(&mut ex, &mut ctx, watched);

    std::fs::rename(&old, &new).expect("rename");
    left(&mut ex, &mut ctx, &old);
    assert_eq!(ex.place, Place::Folder(new.clone()));
    assert_eq!(ex.items.len(), 1);
    assert!(
        !ex.history.can_back(),
        "the new name takes the old one's place"
    );

    std::fs::remove_dir_all(&new).expect("rm");
    left(&mut ex, &mut ctx, &new);
    assert_eq!(ex.place, Place::Folder(top.path().to_path_buf()));
    assert!(!ex.history.can_back());
}

#[test]
fn a_folder_above_the_shown_one_renamed_is_followed_and_moved_away_is_left_for_the_nearest() {
    let top = tempfile::tempdir().expect("a temp dir");
    let shown = top.path().join("a").join("shown");
    std::fs::create_dir_all(&shown).expect("mkdir");
    std::fs::write(shown.join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(shown.clone()), &mut ctx);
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
    let node = ex
        .tree_path_of(&renamed)
        .expect("the new path in the Folders pane");
    assert_eq!(ex.tree.selected, Some(node), "and selected there");
    assert_eq!(
        ex.tree_path_of(&Place::Folder(top.path().join("a"))),
        None,
        "the old name is gone from the pane"
    );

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
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let names = |ex: &Explorer| {
        ex.items
            .iter()
            .map(|it| it.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&ex), ["a.txt"]);
    let sym = u32::from(b'h');
    let ctrl_h = || repriseapp::KeyInput {
        sym,
        utf8: None,
        mods: repriseapp::Mods {
            ctrl: true,
            ..Default::default()
        },
        edit: reprisekit::textedit::key_for(sym, true, false, None),
    };

    ex.key(ctrl_h(), &mut ctx);
    assert_eq!(names(&ex), [".x", "a.txt"]);
    let faded: Vec<bool> = ex.sv.entries.iter().map(|e| e.hidden).collect();
    assert_eq!(faded, [true, false], "the dot name draws faded");
    assert!(ex.folders.show_hidden, "shown");
    assert!(ex.menu_state().hidden, "View > Hidden Items is ticked");

    ex.key(ctrl_h(), &mut ctx);
    assert_eq!(names(&ex), ["a.txt"]);
    assert!(!ex.folders.show_hidden);
}

#[test]
fn hidden_items_keeps_the_open_folders_open_and_adds_or_drops_hidden_ones() {
    let top = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir");
    let (a, b) = (top.path().join("a"), top.path().join("a/b"));
    std::fs::create_dir_all(&b).expect("mkdir");
    std::fs::create_dir_all(a.join(".h/inner")).expect("mkdir");
    std::fs::create_dir_all(top.path().join("c/.only")).expect("mkdir");
    std::fs::create_dir_all(top.path().join("d/e")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(b.clone()), &mut ctx);
    ex.build_tree(&mut ctx);
    ex.show(Place::Folder(b.clone()), &mut ctx);
    let node = |ex: &Explorer, p: &std::path::Path| {
        let path = ex.tree_path_of(&Place::Folder(p.to_path_buf()))?;
        ex.tree.node(&path).cloned()
    };
    let kids = |ex: &Explorer, p: &std::path::Path| -> Vec<String> {
        node(ex, p).map_or_else(Vec::new, |n| {
            n.children.iter().map(|c| c.label.clone()).collect()
        })
    };
    wake_until(&mut ex, &mut ctx, |ex| !kids(ex, &a).is_empty());
    assert_eq!(kids(&ex, &a), ["b"]);
    let c = top.path().join("c");
    let d = top.path().join("d");
    let d_path = ex
        .tree_path_of(&Place::Folder(d.clone()))
        .expect("d in the tree");
    ex.tree.node_mut(&d_path).expect("d's node").expanded = true;
    ex.fill_node(d_path, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| !kids(ex, &d).is_empty());
    assert!(
        node(&ex, &c).is_some_and(|n| !n.has_children),
        "c holds only a hidden folder"
    );
    let picked = |ex: &Explorer| ex.tree.selected.as_ref().and_then(|p| ex.place_of(p));
    assert_eq!(picked(&ex), Some(Place::Folder(b.clone())));

    ex.run(Command::ToggleHidden, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| kids(ex, &a).len() == 2);
    assert_eq!(kids(&ex, &a), [".h", "b"]);
    assert!(node(&ex, &a).is_some_and(|n| n.expanded), "a stays open");
    assert!(
        node(&ex, &d).is_some_and(|n| n.expanded),
        "d, off the way to b, stays open"
    );
    assert_eq!(kids(&ex, &d), ["e"]);
    assert_eq!(
        picked(&ex),
        Some(Place::Folder(b.clone())),
        "the pick stays on b"
    );
    assert!(node(&ex, &c).is_some_and(|n| n.has_children), "c now opens");

    ex.run(Command::ToggleHidden, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| kids(ex, &a).len() == 1);
    assert_eq!(kids(&ex, &a), ["b"]);
    assert!(node(&ex, &a).is_some_and(|n| n.expanded), "a stays open");
    assert!(node(&ex, &c).is_some_and(|n| !n.has_children));
}

#[test]
fn hiding_hidden_folders_scrolls_the_folders_pane_back_to_rows_it_still_holds() {
    let top = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir");
    for i in 0..60 {
        std::fs::create_dir(top.path().join(format!(".h{i:02}"))).expect("mkdir");
    }
    let shown = top.path().join("shown");
    std::fs::create_dir(&shown).expect("mkdir");
    // Rows past the shown folder keep its pick out of the scrolled view, so a follow of the pick
    // would move the view off the end.
    for i in 0..30 {
        std::fs::create_dir(top.path().join(format!("z{i:02}"))).expect("mkdir");
    }
    let here = Place::Folder(shown);
    let mut ctx = test_ctx();
    let mut ex = test_explorer(here.clone(), &mut ctx);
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
    assert!(
        rows > tl.rows,
        "{rows} rows overflow the pane's {}",
        tl.rows
    );
    ex.tree.scroll(rows as i64, &tl);
    assert!(ex.tree.top > 0, "scrolled down");

    // The tree's reads answer after the window went on, as a slow disk's do, and after the
    // listing, which follows the tree to its place.
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.folders.show_hidden = false;
    ex.rescan_tree(&mut ctx);
    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    let shown = ex.tree.visible();
    assert!(shown.len() < rows, "the hidden folders went");
    let tl = lay(&ex, &ctx);
    let max_top = shown.len().saturating_sub(tl.rows);
    let pick = (shown.iter())
        .position(|r| ex.tree.selected.as_ref() == Some(&r.path))
        .expect("the pick's row");
    // The temp folder's siblings belong to tests running beside this one: a folder one of them
    // makes may add a row, or the sideways bar, under a view already pulled back.
    assert!(
        ex.tree.top <= max_top,
        "the view ends at or before the last row"
    );
    assert!(pick < ex.tree.top, "the view stays past the pick");
}

#[test]
fn turning_the_folders_pane_on_scrolls_the_tree_to_the_folder_shown() {
    let dir = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir");
    for i in 0..60 {
        std::fs::create_dir(dir.path().join(format!("d{i:02}"))).expect("mkdir");
    }
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().join("d59"));
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.settings.folders = false;
    ex.build_tree(&mut ctx);
    ex.show(here.clone(), &mut ctx);
    ex.tree.top = 0;
    let row = |ex: &Explorer| {
        let path = ex.tree_path_of(&here).expect("the folder's node");
        (ex.tree.visible().iter())
            .position(|r| r.path == path)
            .expect("a visible row")
    };

    ex.run(Command::ToggleFolders, &mut ctx);

    let frame = ex.layout(&ctx).tree.expect("the Folders pane");
    let px = ctx.theme.fonts.size_px;
    let tl = treeview::layout(&ex.tree, &ctx.text, px, frame, &ctx.theme.controls());
    assert!(row(&ex) >= tl.rows, "the folder's row starts out of view");
    let shown = ex.tree.top..ex.tree.top + tl.rows;
    assert!(shown.contains(&row(&ex)), "row {} in {shown:?}", row(&ex));
}

#[test]
fn a_folder_made_in_the_shown_folder_gives_its_tree_node_a_plus() {
    let top = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir");
    let sub = top.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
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
    wake_until(&mut ex, &mut ctx, |ex| {
        plus(ex) == Some(true) && watched(ex)
    });
    std::fs::remove_dir(sub.join("made")).expect("rmdir");
    wake_until(&mut ex, &mut ctx, |ex| plus(ex) == Some(false));
}

#[test]
fn refresh_gives_an_unopened_subfolder_its_plus_when_it_gains_a_folder_and_takes_it_back() {
    let top = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir");
    let many = top.path().join("many");
    std::fs::create_dir(&many).expect("mkdir");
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

/// A Folders node expanded beside the shown folder follows a subfolder or compressed folder made
/// or removed outside the window; collapsing it stops its watch.
#[test]
fn a_subfolder_or_compressed_folder_made_outside_shows_under_its_expanded_tree_node() {
    let top = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir");
    let a = top.path().join("a");
    std::fs::create_dir_all(a.join("old")).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(top.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.build_tree(&mut ctx);
    ex.show(here, &mut ctx);
    let at = ex
        .tree_path_of(&Place::Folder(a.clone()))
        .expect("a's node");
    ex.tree.node_mut(&at).expect("a's node").expanded = true;
    ex.fill_node(at, &mut ctx);
    let kids = |ex: &Explorer| -> Vec<String> {
        (ex.tree_path_of(&Place::Folder(a.clone())))
            .and_then(|p| ex.tree.node(&p))
            .map_or_else(Vec::new, |n| {
                n.children.iter().map(|c| c.label.clone()).collect()
            })
    };
    let wake = |ex: &mut Explorer, ctx: &mut Ctx| {
        ex.event(MAIN, Event::Wake, ctx);
    };
    let woken_until = |ex: &mut Explorer, ctx: &mut Ctx, done: &dyn Fn(&Explorer) -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done(ex) {
            assert!(std::time::Instant::now() < end, "the tree followed");
            std::thread::sleep(std::time::Duration::from_millis(10));
            wake(ex, ctx);
        }
    };
    let watching =
        |ex: &Explorer, dir: &Path| ex.tree_watch.as_ref().is_some_and(|w| w.watching(dir));
    woken_until(&mut ex, &mut ctx, &|ex| {
        kids(ex) == ["old"] && watching(ex, &a)
    });

    std::fs::create_dir(a.join("new")).expect("mkdir");
    woken_until(&mut ex, &mut ctx, &|ex| kids(ex) == ["new", "old"]);
    std::fs::remove_dir(a.join("old")).expect("rmdir");
    woken_until(&mut ex, &mut ctx, &|ex| kids(ex) == ["new"]);
    std::fs::write(a.join("pack.zip"), "zip").expect("write");
    woken_until(&mut ex, &mut ctx, &|ex| kids(ex) == ["new", "pack.zip"]);

    let at = ex
        .tree_path_of(&Place::Folder(a.clone()))
        .expect("a's node");
    ex.tree.node_mut(&at).expect("a's node").expanded = false;
    wake(&mut ex, &mut ctx);
    assert!(!watching(&ex, &a), "a collapsed node is not watched");
}

#[test]
fn an_expanded_folder_swapped_in_place_is_still_watched() {
    let top = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir");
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
            .map_or_else(Vec::new, |n| {
                n.children.iter().map(|c| c.label.clone()).collect()
            })
    };
    let woken_until = |ex: &mut Explorer, ctx: &mut Ctx, done: &dyn Fn(&Explorer) -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done(ex) {
            assert!(std::time::Instant::now() < end, "the tree followed");
            std::thread::sleep(std::time::Duration::from_millis(10));
            ex.event(MAIN, Event::Wake, ctx);
        }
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
        drives: Vec::new(),
        error: None,
        zip_writes: false,
        extract_to: None,
        hidden: 0,
    };
    let mut narrow = search::Narrow::default();
    narrow.applied = "REP".into();
    let whole = crate::Read {
        place: Place::Computer,
        listed,
        icons: Default::default(),
        sizes: reprisekit::icontheme::LISTING_PX,
        tree: Vec::new(),
        late: None,
        templates: None,
    };
    let (kept, _) = narrow.view(&whole, None);
    let names: Vec<_> = kept.items.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(names, ["report", "Reports"]);
    assert_eq!(kept.groups, [("Files".to_string(), 0)]);
}

/// Typing in the Search field narrows the folder once the text holds still, a re-listing keeps
/// the narrowing, Escape shows the whole folder at once and a navigation empties the field.
#[test]
fn the_search_field_narrows_the_folder_as_it_is_typed_in() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["report.txt", "other.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    std::fs::create_dir(dir.path().join("Reports")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let names = |ex: &Explorer| {
        let mut n: Vec<_> = ex.items.iter().map(|it| it.name.clone()).collect();
        n.sort();
        n
    };
    let t0 = std::time::Instant::now();
    ex.search_focus();
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("rep".into()));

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

    std::fs::write(dir.path().join("report2.txt"), "x").expect("write");
    ex.refresh(&mut ctx);
    assert_eq!(names(&ex), ["Reports", "report.txt", "report2.txt"]);

    press(&mut ex, keysym::ESCAPE, &mut ctx);
    assert_eq!(ex.navrow.search.text(), "");
    ex.follow_search_text(t0 + search::NARROW_AFTER, &mut ctx);
    assert_eq!(
        ex.items.len(),
        4,
        "an emptied field shows the folder at once"
    );

    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("oth".into()));
    let t1 = t0 + 2 * search::NARROW_AFTER;
    ex.follow_search_text(t1, &mut ctx);
    ex.follow_search_text(t1 + search::NARROW_AFTER, &mut ctx);
    assert_eq!(names(&ex), ["other.txt"]);
    ex.run(
        Command::GoTo(Place::Folder(dir.path().join("Reports"))),
        &mut ctx,
    );
    assert_eq!(
        ex.navrow.search.text(),
        "",
        "a navigation empties the field"
    );
    assert!(ex.narrow.applied.is_empty());
}

/// The narrowed folder, its names sorted.
fn shown(ex: &Explorer) -> Vec<String> {
    let mut n: Vec<_> = ex.items.iter().map(|it| it.name.clone()).collect();
    n.sort();
    n
}

/// Types `text` into the Search field and lets it hold still.
fn narrow_to(ex: &mut Explorer, text: &str, ctx: &mut Ctx) -> Reply {
    ex.search_focus();
    ex.navrow.search.clear();
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert(text.into()));
    let t0 = std::time::Instant::now();
    ex.follow_search_text(t0, ctx);
    ex.follow_search_text(t0 + search::NARROW_AFTER, ctx).0
}

#[test]
fn a_star_or_question_mark_narrows_to_the_names_it_matches_whole() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in [
        "note1.txt",
        "note10.txt",
        "Note2.TXT",
        "note.txt.bak",
        "a.zip",
    ] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    narrow_to(&mut ex, "*.txt", &mut ctx);
    assert_eq!(shown(&ex), ["Note2.TXT", "note1.txt", "note10.txt"]);
    narrow_to(&mut ex, "note?.txt", &mut ctx);
    assert_eq!(shown(&ex), ["Note2.TXT", "note1.txt"]);
    narrow_to(&mut ex, ".txt", &mut ctx);
    assert_eq!(shown(&ex).len(), 4, "plain text still matches anywhere");
}

/// A pause narrows the listing held in memory: a file gone from the disk since stays shown, and
/// no read is started.
#[test]
fn a_pause_in_typing_reads_nothing() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["report.txt", "other.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    std::fs::remove_file(dir.path().join("report.txt")).expect("rm");
    assert!(
        ex.whole.is_none(),
        "no copy of the listing is held before typing"
    );

    narrow_to(&mut ex, "rep", &mut ctx);
    assert_eq!(shown(&ex), ["report.txt"]);
    assert!(ex.reading.is_none() && ex.left.is_empty(), "no read is out");
}

/// While a read of the folder hangs, as on a dead mount, typing narrows the listing before it and
/// joins or starts no other read.
#[test]
fn typing_while_the_folder_read_hangs_starts_no_other_read() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["report.txt", "other.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let place = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(place.clone(), &mut ctx);
    let read = ex.reader(place.clone(), &ctx).0;
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    ex.reading = Some(crate::Reading {
        key: (place, ex.folders.show_hidden, ctx.icons.scale()),
        begun: 0,
        job: repriseapp::listjob::Job::spawn(None, move || {
            gate.recv().ok();
            read()
        }),
        again: false,
        after: Vec::new(),
        fresh: false,
    });

    for text in ["r", "re", "rep", "oth"] {
        narrow_to(&mut ex, text, &mut ctx);
    }
    assert_eq!(shown(&ex), ["other.txt"]);
    let r = ex.reading.as_ref().expect("the hung read");
    assert!(!r.again && ex.left.is_empty(), "no read joined or left");
    drop(answer);
}

/// New Folder in a narrowed folder takes the next name free in the whole folder, shows the new
/// folder though it doesn't match and opens its name's edit; once the edit ends it narrows away.
#[test]
fn new_folder_in_a_narrowed_folder_takes_a_free_name_and_opens_its_edit() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("New Folder")).expect("mkdir");
    std::fs::write(dir.path().join("report.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    narrow_to(&mut ex, "rep", &mut ctx);
    assert_eq!(shown(&ex), ["report.txt"]);

    ex.focus = crate::Focus::View;
    ex.run(Command::NewFolder, &mut ctx);
    let made = dir.path().join("New Folder (2)");
    assert!(made.is_dir(), "the next free name");
    let i = ex.index_of(&made).expect("the new folder shows");
    assert_eq!(ex.sv.edit.as_ref().map(|(j, _)| *j), Some(i));
    ex.follow_search_text(std::time::Instant::now(), &mut ctx);
    assert!(
        ex.index_of(&made).is_some(),
        "it stays while its edit is open"
    );

    press(&mut ex, keysym::ESCAPE, &mut ctx);
    ex.follow_search_text(std::time::Instant::now(), &mut ctx);
    assert_eq!(shown(&ex), ["report.txt"]);
    ex.finish_puts(&mut ctx);
}

/// A narrowing that matches nothing says so, and an emptied field takes the note away.
#[test]
fn a_narrowing_that_matches_nothing_says_so() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("report.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    assert_eq!(ex.sv.note, None);

    narrow_to(&mut ex, "zzz", &mut ctx);
    assert!(ex.items.is_empty());
    assert_eq!(
        ex.sv.note.as_ref().map(|n| n.text.as_str()),
        Some("Nothing in this folder matches; press Enter to search its subfolders too.")
    );

    narrow_to(&mut ex, "", &mut ctx);
    assert_eq!(shown(&ex), ["report.txt"]);
    assert_eq!(ex.sv.note, None);
}

/// Typing that leaves none of the folder's items reads nothing below it; Enter then finds the
/// file in a subfolder.
#[test]
fn enter_after_a_narrowing_miss_finds_the_file_in_a_subfolder() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    std::fs::write(dir.path().join("report.txt"), "x").expect("write");
    std::fs::write(dir.path().join("sub/inner.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.search_run = |q, cancel| {
        let mut find = std::process::Command::new("find");
        find.arg(&q.root).arg("-print0");
        Some(reprisefs::search::collect(find, q, cancel))
    };
    narrow_to(&mut ex, "inner", &mut ctx);
    assert!(ex.items.is_empty() && ex.search.asked().is_none());

    press(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert_eq!(shown(&ex), ["inner.txt"]);
    assert_eq!(ex.sv.note, None);
}

/// A folder holding `report.txt` and `sub/inner.txt`, searching finds `inner.txt`, and reads on
/// a listing thread (Enter's search) wait on the returned gate's write lock.
fn folder_with_searches_held(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer, Arc<RwLock<()>>) {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    std::fs::write(dir.path().join("report.txt"), "x").expect("write");
    std::fs::write(dir.path().join("sub/inner.txt"), "x").expect("write");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    ex.search_run = |q, _| Some(vec![q.root.join("sub/inner.txt")]);
    let gate = Arc::new(RwLock::new(()));
    ex.held = Some(gate.clone());
    (dir, ex, gate)
}

/// The next result must not take the selection of the one renamed: Delete would send it to the
/// Recycle Bin.
#[test]
fn a_search_result_that_is_renamed_stays_selected_once_a_slow_search_lands() {
    for (new, left) in [("inner zeta.txt", 1), ("other.txt", 0)] {
        let mut ctx = test_ctx();
        let (dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
        let sub = dir.path().join("sub");
        std::fs::write(sub.join("inner b.txt"), "x").expect("write");
        ex.search_run = |q, _| {
            let found = std::fs::read_dir(q.root.join("sub")).expect("the folder");
            let found = found.map(|e| e.expect("an entry").path());
            Some(
                found
                    .filter(|p| p.to_string_lossy().contains("inner"))
                    .collect(),
            )
        };
        narrow_to(&mut ex, "inner", &mut ctx);
        press(&mut ex, keysym::RETURN, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
        ex.select_paths(&[sub.join("inner.txt")]);

        let (from, to) = (sub.join("inner.txt"), sub.join(new));
        std::fs::rename(&from, &to).expect("rename");
        let closed = gate.write().expect("lock");
        ex.refresh(&mut ctx);
        ex.select_renamed(to.clone(), &mut ctx);
        assert!(ex.search_job.is_some(), "the search still runs");
        drop(closed);
        wake_until(&mut ex, &mut ctx, |ex| ex.search_job.is_none());
        assert_eq!(ex.items.len(), left + 1, "{new}");
        assert_eq!(ex.selection_paths(), vec![to; left], "{new}");
    }
}

/// While Enter's search runs, the window is named for it, the status bar says it searches, and
/// the narrowing's note no longer asks for the Enter already given.
#[test]
fn a_search_under_way_names_itself_and_drops_the_press_enter_note() {
    let mut ctx = test_ctx();
    let (dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
    narrow_to(&mut ex, "inner", &mut ctx);
    assert!(ex.items.is_empty());
    let closed = gate.write().expect("lock");
    press(&mut ex, keysym::RETURN, &mut ctx);
    assert!(ex.search.running(), "the search still runs");
    let name = dir.path().file_name().expect("a name").to_string_lossy();
    assert_eq!(ex.view_name(), format!("Search results in {name}"));
    assert_eq!(ex.status.panels[0].text, "Searching...");
    let note = ex.sv.note.as_ref().expect("the view's note");
    assert_eq!(note.text, "Searching...");
    assert!(note.labels.is_empty(), "the note has no buttons");

    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert_eq!(shown(&ex), ["inner.txt"]);
    assert_eq!(ex.sv.note, None);
    assert_eq!(ex.status.panels[0].text, "1 object");
}

/// An Enter before any narrowing leaves the folder's own listing up while the search runs, and
/// the status bar says it searches.
#[test]
fn a_search_started_over_the_whole_folder_says_it_searches() {
    let mut ctx = test_ctx();
    let (_dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
    let closed = gate.write().expect("lock");
    ex.search_focus();
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("inner".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    assert!(ex.search.running(), "the search still runs");
    assert_eq!(shown(&ex), ["report.txt", "sub"]);
    assert_eq!(ex.status.panels[0].text, "Searching...");
    drop(closed);
}

/// Escape while Enter's search runs empties the field and puts back the folder's whole listing
/// at once, not the narrowing the search started from.
#[test]
fn escape_while_a_search_runs_brings_back_the_whole_folder() {
    let mut ctx = test_ctx();
    let (_dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
    narrow_to(&mut ex, "inner", &mut ctx);
    let closed = gate.write().expect("lock");
    press(&mut ex, keysym::RETURN, &mut ctx);
    press(&mut ex, keysym::ESCAPE, &mut ctx);
    ex.follow_search_text(std::time::Instant::now(), &mut ctx);
    assert!(ex.search.asked().is_none(), "the search ended");
    assert_eq!(ex.navrow.search.text(), "");
    assert_eq!(shown(&ex), ["report.txt", "sub"]);
    assert_eq!(ex.sv.note, None);
    assert!(ex.reading.is_none(), "no relisting");
    assert!(ex.status.panels[0].text.starts_with("2 objects"));
    drop(closed);
}

/// A folder change during the search's first run still relists on Escape after a refresh
/// started the search again.
#[test]
fn escape_after_a_change_and_a_refresh_during_a_search_relists() {
    let mut ctx = test_ctx();
    let (dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
    ex.watch = None;
    narrow_to(&mut ex, "inner", &mut ctx);
    let closed = gate.write().expect("lock");
    press(&mut ex, keysym::RETURN, &mut ctx);
    std::fs::write(dir.path().join("new.txt"), "x").expect("write");
    assert!(
        ex.search.hold_change(),
        "the watch's change is held for the run"
    );
    ex.run(Command::Refresh, &mut ctx);
    assert!(ex.search.running(), "the refresh searches again");
    press(&mut ex, keysym::ESCAPE, &mut ctx);
    drop(closed);
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
    assert_eq!(shown(&ex), ["new.txt", "report.txt", "sub"]);
}

/// A relist still out when Enter's search starts is dropped for it, so Escape relists, showing
/// the folder's whole listing and no longer searching until that read lands.
#[test]
fn escape_after_a_search_dropped_a_relist_relists() {
    let mut ctx = test_ctx();
    let (dir, mut ex, gate) = folder_with_searches_held(&mut ctx);
    ex.watch = None;
    narrow_to(&mut ex, "inner", &mut ctx);
    let listings = Arc::new(RwLock::new(()));
    let held = listings.write().expect("lock");
    ex.held_listings = Some(listings.clone());
    std::fs::write(dir.path().join("new.txt"), "x").expect("write");
    ex.refresh(&mut ctx);
    assert!(ex.reading.is_some(), "the relist is out");
    let closed = gate.write().expect("lock");
    press(&mut ex, keysym::RETURN, &mut ctx);
    press(&mut ex, keysym::ESCAPE, &mut ctx);
    assert!(ex.reading.is_some(), "Escape relists");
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
    repriseapp::KeyInput {
        sym,
        utf8: utf8.clone(),
        mods: repriseapp::Mods {
            ctrl,
            ..Default::default()
        },
        edit: reprisekit::textedit::key_for(sym, ctrl, false, utf8.as_deref()),
    }
}

/// An Enter pressed right after the last letter, before the folder narrows to the text, still
/// searches the subfolders, and the narrowing due for the letters never lands over the results.
#[test]
fn enter_right_after_typing_searches_the_subfolders() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("week 1")).expect("mkdir");
    std::fs::write(dir.path().join("week 1/lecture-01.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.search_run = |q, _| Some(vec![q.root.join("week 1/lecture-01.txt")]);
    ex.search_focus();
    for c in "lecture-0".chars() {
        ex.event(MAIN, Event::Key(typed(c, false)), &mut ctx);
    }
    let enter = repriseapp::KeyInput {
        sym: keysym::RETURN,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: reprisekit::textedit::key_for(keysym::RETURN, false, false, None),
    };
    ex.event(MAIN, Event::Key(enter), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    drop(ex.follow_search_text(
        std::time::Instant::now() + search::NARROW_AFTER * 2,
        &mut ctx,
    ));
    assert_eq!(shown(&ex), ["lecture-01.txt"], "the results stay");
    assert!(
        ex.narrow.applied.is_empty(),
        "no narrowing over the results"
    );
    assert!(ex.sv.note.is_none(), "no note over the results");
}

/// A search below the folder that finds nothing says so, and what it looks at.
#[test]
fn a_search_that_finds_nothing_says_it_looks_at_names_only() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("shopping.txt"), "milk").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.search_run = |_, _| Some(Vec::new());
    ex.search_focus();
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("milk".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert!(ex.items.is_empty());
    let note = ex.sv.note.as_ref().expect("the view's note");
    assert_eq!(
        note.text,
        "No items match your search. Search looks at names, kinds, sizes and dates, never inside files."
    );
    assert!(note.labels.is_empty(), "the note has no buttons");
}

/// Enter leaves the caret in the Search field over the results: Ctrl+A takes the query and
/// typing replaces it.
#[test]
fn enter_keeps_the_caret_in_the_search_field_to_refine_the_query() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("shopping.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.search_run = |q, _| Some(vec![q.root.join("shopping.txt")]);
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
    assert!(ex.sv.selection.set.is_empty(), "no result is selected");
}

/// A folder narrowed to a miss whose note's search-again buttons are stubbed to answer
/// `<text>.txt` under the folder searched.
fn missed(ctx: &mut Ctx) -> (tempfile::TempDir, Place, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("report.txt"), "x").expect("write");
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), ctx);
    ex.search_run = |q, _| Some(vec![q.root.join(format!("{}.txt", q.text))]);
    narrow_to(&mut ex, "zzz", ctx);
    (dir, here, ex)
}

#[test]
fn a_narrowing_miss_offers_search_computer_and_search_home() {
    let mut ctx = test_ctx();
    let (_dir, _, ex) = missed(&mut ctx);
    let labels = ex.sv.note.as_ref().map(|n| n.labels.clone());
    assert_eq!(
        labels.as_deref(),
        Some(&["Search &Computer".to_string(), "Search H&ome".to_string()][..])
    );
}

/// Alt+C searches the root folder for the field's text; Back leaves the results, then the root.
#[test]
fn alt_c_on_a_narrowing_miss_searches_the_root_and_back_returns() {
    let mut ctx = test_ctx();
    let (_dir, here, mut ex) = missed(&mut ctx);
    ex.event(crate::MAIN, alt('c'), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert_eq!(ex.place, Place::Folder(PathBuf::from("/")));
    assert_eq!(ex.navrow.search.text(), "zzz");
    assert_eq!(
        ex.search.caption(&[]).as_deref(),
        Some("Search results in /")
    );
    assert_eq!(shown(&ex), ["zzz.txt"]);

    ex.run(Command::Back, &mut ctx);
    ex.run(Command::Back, &mut ctx);
    assert_eq!(ex.place, here);
}

/// A click on Search Home, or Alt+O, searches home for the field's text.
#[test]
fn a_click_on_search_home_or_alt_o_searches_home() {
    use reprisekit::access::accesskit::Role;
    let mut ctx = test_ctx();
    let (_dir, here, mut ex) = missed(&mut ctx);
    let mut tree = reprisekit::access::Tree::window("", ctx.size);
    crate::window::access(&ex, &mut tree, &ctx);
    let id = tree
        .find(Role::Button, "Search Home")
        .expect("a reader hears it");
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

/// Alt+H stays the Help menu's, and Enter on the view presses neither button.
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

/// A narrowing that applies while an item's name is being edited keeps that item and its edit.
#[test]
fn a_narrowing_keeps_the_item_whose_name_is_being_edited() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["report.txt", "other.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("rep".into()));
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
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let mut ctx = test_ctx();
    let place = Place::Folder(dir.path().to_path_buf());
    let ex = test_explorer(place.clone(), &mut ctx);
    let note = |ex: &Explorer| ex.sv.note.as_ref().map(|n| n.text.clone());
    assert_eq!(
        note(&ex).as_deref(),
        Some("This folder holds only 1 hidden item.")
    );
    std::fs::write(dir.path().join(".env"), "").unwrap();
    let ex = test_explorer(place, &mut ctx);
    assert_eq!(
        note(&ex).as_deref(),
        Some("This folder holds only 2 hidden items.")
    );

    let zip = dir.path().join("dots.zip");
    let made = std::process::Command::new("bsdtar")
        .current_dir(dir.path())
        .args(["-a", "-cf", "dots.zip", ".env", ".git"])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    let ex = test_explorer(Place::Archive(zip, PathBuf::new()), &mut ctx);
    assert_eq!(
        note(&ex).as_deref(),
        Some("This folder holds only 2 hidden items.")
    );
}

#[test]
fn a_selected_folder_leaves_the_size_panel_blank() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("letters")).unwrap();
    std::fs::write(dir.path().join("letters/a.txt"), "abc").unwrap();
    std::fs::write(dir.path().join("b.txt"), "abcd").unwrap();
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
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
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    assert_eq!(
        ex.sv.note.as_ref().map(|n| n.text.as_str()),
        Some("This folder is empty.")
    );
    assert!(
        ex.sv.note.as_ref().is_some_and(|n| n.labels.is_empty()),
        "no button"
    );

    std::fs::write(dir.path().join("a.txt"), "x").expect("write");
    ex.refresh(&mut ctx);
    assert_eq!(ex.items.len(), 1);
    assert_eq!(ex.sv.note, None);
}

#[test]
fn a_folder_that_cannot_be_read_does_not_say_it_is_empty() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let gone = test_explorer(Place::Folder(dir.path().join("gone")), &mut ctx);
    assert_eq!(
        gone.sv.note.as_ref().map(|n| n.text.as_str()),
        Some("This folder can't be read.")
    );
    let u = ctx.theme.text;
    assert_eq!(
        gone.facts_for(&mut ctx.icons, u).subtitle,
        "",
        "the details pane gives no count"
    );
    let panels = |ex: &Explorer| -> Vec<String> {
        ex.status
            .panels
            .iter()
            .take(2)
            .map(|p| p.text.clone())
            .collect()
    };
    assert_eq!(panels(&gone), ["", ""], "nor does the status bar");
    let empty = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    assert_eq!(empty.facts_for(&mut ctx.icons, u).subtitle, "0 items");

    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).expect("mkdir");
    std::fs::write(locked.join("a.txt"), "x").expect("write");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    // Root reads it anyway.
    if std::fs::read_dir(&locked).is_err() {
        let ex = test_explorer(Place::Folder(locked.clone()), &mut ctx);
        assert_eq!(
            ex.sv.note.as_ref().map(|n| n.text.as_str()),
            Some("You can't open this folder. Access is denied.")
        );
    }
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}
