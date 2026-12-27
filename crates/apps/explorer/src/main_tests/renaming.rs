use super::*;
use reprisebus::testsession::TestDir as _;
use reprisefs::itemmenu::Verb;
use reprisekit::textedit::TextEdit;

#[test]
fn a_rename_writes_the_file_and_keeps_it_selected() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("one.txt", "1");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.sv.selection.set_only(Some(0));

    ex.run(Command::Rename, &mut ctx);
    let (i, ed) = ex.sv.edit.clone().expect("the box is up");
    assert_eq!(i, 0);
    assert_eq!(ed.text(), "one.txt");
    assert_eq!(ed.selection(), 0.."one".len(), "the stem, not the suffix");

    ex.sv.edit = Some((0, reprisekit::textedit::TextEdit::new("two.txt", false)));
    ex.commit_rename(&mut ctx);

    assert!(ex.sv.edit.is_none());
    assert!(dir.path().join("two.txt").is_file());
    assert!(!dir.path().join("one.txt").exists());
    assert_eq!(ex.items[0].name, "two.txt");
    assert_eq!(ex.sv.selection.set.iter().copied().collect::<Vec<_>>(), [0]);
}

#[test]
fn an_item_out_of_view_is_scrolled_in_under_its_rename_box_and_once_renamed() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for i in 0..300 {
        dir.file(format!("a{i}.txt"), "");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    let in_view = |ex: &Explorer, ctx: &Ctx| {
        let sl = ex.view_layout(ex.layout(ctx).view, ctx);
        let cell = sl.cells[ex.sv.selection.single().expect("one item")];
        cell.y >= sl.body.y && cell.bottom() <= sl.body.bottom()
    };
    for late in [false, true] {
        if late {
            ex.search_run = |q, _| {
                let found = std::fs::read_dir(&q.root).expect("the folder");
                Some(found.map(|e| e.expect("an entry").path()).collect::<Vec<_>>().into())
            };
            narrow_to(&mut ex, "txt", &mut ctx);
            press(&mut ex, keysym::RETURN, &mut ctx);
            wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
            // Nothing answers at once.
            ex.held = Some(Arc::default());
        }
        ex.select_shown(&[ex.items[0].path.clone()], &mut ctx);
        ex.sv.top = usize::MAX;
        assert!(!in_view(&ex, &ctx), "{late}: scrolled away");
        ex.run(Command::Rename, &mut ctx);
        assert!(in_view(&ex, &ctx), "{late}: under its rename box");
        ex.sv.edit.as_mut().expect("the box is up").1 = TextEdit::new("z.txt", false);
        press(&mut ex, keysym::RETURN, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty() && ex.search_job.is_none());
        assert_eq!(ex.selected_paths(), [dir.path().join("z.txt")], "{late}");
        assert!(in_view(&ex, &ctx), "{late}");
        std::fs::rename(dir.path().join("z.txt"), dir.path().join("a0.txt")).expect("rename");
        ex.refresh(&mut ctx);
    }

    let shortcut = dir.path().join("s.desktop");
    let text = "[Desktop Entry]\nType=Application\nName=0\nExec=true\n";
    reprisefs::apps::write_launcher(&shortcut, text).expect("write");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.select_shown(&[ex.items[0].path.clone()], &mut ctx);
    ex.run(Command::Rename, &mut ctx);
    ex.sv.edit.as_mut().expect("the box is up").1 = TextEdit::new("z", false);
    press(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
    assert_eq!(ex.selected_paths(), [shortcut]);
    assert!(in_view(&ex, &ctx), "a shortcut under its new label");
}

#[test]
fn a_rename_whose_relist_lands_late_keeps_the_renamed_item_selected() {
    // A read of the folder was already out, on a mount slow to answer.
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let place = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(place.clone(), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    let before = ex.reader(place.clone(), &ctx)();
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    ex.reading = Some(crate::Reading::new(
        (place, ex.folders.show_hidden, ctx.icons.scale()),
        0,
        repriseapp::listjob::Job::spawn(None, move || {
            gate.recv().ok();
            before
        }),
    ));

    ex.held = Some(Arc::default());
    ex.sv.edit = Some((0, reprisekit::textedit::TextEdit::new("d.txt", false)));
    ex.commit_rename(&mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
    assert!(dir.path().join("d.txt").is_file());
    answer.send(()).expect("send");
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
    let names: Vec<&str> = ex.items.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(names, ["c.txt", "d.txt"]);
    assert_eq!(ex.selected_paths(), [dir.path().join("d.txt")]);
}

#[test]
fn a_resort_under_the_rename_box_keeps_it_on_its_item() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("a.txt", "1234");
    dir.file("b.txt", "1");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let a = dir.path().join("a.txt");
    ex.sv.selection.set_only(ex.index_of(&a));
    ex.run(Command::Rename, &mut ctx);

    ex.sv.sort = Some((1, true));
    ex.resort();
    let (i, _) = ex.sv.edit.as_ref().expect("the box is up");
    assert_eq!(Some(*i), ex.index_of(&a));
    assert_eq!(*i, 1, "by Size, a.txt moved below b.txt");
}

#[test]
fn enter_on_a_rename_whose_write_is_out_takes_the_box_down_at_once() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("one.txt", "1");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Rename, &mut ctx);
    let gate: Arc<std::sync::RwLock<()>> = Arc::default();
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());

    ex.sv.edit = Some((0, reprisekit::textedit::TextEdit::new("two.txt", false)));
    let reply = press(&mut ex, reprisekit::textedit::keysym::RETURN, &mut ctx);
    assert!(!ex.acting.is_empty());
    assert!(ex.sv.edit.is_none());
    assert!(reply.redraw, "the window is drawn without the box");
    assert_eq!(ex.items[0].name, "one.txt");

    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
    assert_eq!(ex.items[0].name, "two.txt");
}

#[test]
fn a_colliding_rename_is_refused_with_a_box() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["one.txt", "two.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());

    ex.sv.edit = Some((0, reprisekit::textedit::TextEdit::new("two.txt", false)));
    ex.commit_rename(&mut ctx);

    assert!(dir.path().join("one.txt").is_file());
    match ex.dialog().expect("the box is up") {
        crate::dialogs::Dialog::Message { title, text, .. } => {
            assert_eq!(title, "Rename");
            assert!(text.starts_with("Cannot rename one.txt: "), "{text}");
        }
        _ => panic!("the refused rename raises a message box"),
    }
    let (i, edit) = ex.sv.edit.as_mut().expect("the rename box is open again");
    assert_eq!((*i, edit.text()), (0, "two.txt"), "the box holds the typed name");
    edit.key(reprisekit::textedit::EditKey::Insert("three.txt".into()));
    assert_eq!(edit.text(), "three.txt", "the typed name opens selected");
}

fn known_types() -> Arc<reprisefs::apps::MimeDb> {
    Arc::new(reprisefs::apps::MimeDb::parse([
        "50:image/jpeg:*.jpg\n50:image/png:*.png\n50:text/plain:*.txt\n",
    ]))
}

fn asked(ex: &Explorer) -> Option<&str> {
    match ex.dialog() {
        Some(crate::dialogs::Dialog::Question { text, .. }) => Some(text),
        _ => None,
    }
}

#[test]
fn a_new_name_with_a_dot_in_its_text_keeps_the_files_ending() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("Beach 1.jpg", "x");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.globs = known_types();

    ex.sv.edit = Some((0, TextEdit::new("Beach at St. Ives", false)));
    ex.commit_rename(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(dir.path().join("Beach at St. Ives.jpg").is_file());
}

#[test]
fn a_new_name_of_another_type_is_asked_about_before_the_file_takes_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("Sunset.png", "x");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.globs = known_types();
    let type_name = |ex: &mut Explorer, ctx: &mut Ctx| {
        ex.sv.edit = Some((0, TextEdit::new("Sunset.txt", false)));
        ex.commit_rename(ctx);
        let text = asked(ex).expect("the question is up");
        assert!(text.starts_with("'Sunset.txt' does not end in .png"), "{text}");
        assert!(dir.path().join("Sunset.png").is_file());
    };

    type_name(&mut ex, &mut ctx);
    ex.dialog_outcome(reprisekit::controls::form::Event::Default, &mut ctx);
    assert!(asked(&ex).is_none());
    assert!(dir.path().join("Sunset.png").is_file(), "Enter presses No, which renames nothing");
    let (i, edit) = ex.sv.edit.clone().expect("the rename box is open again");
    assert_eq!((i, edit.text()), (0, "Sunset.txt"));

    type_name(&mut ex, &mut ctx);
    ex.dismiss_up(&mut ctx);
    let (i, edit) = ex.sv.edit.clone().expect("Escape opens it again too");
    assert_eq!((i, edit.text()), (0, "Sunset.txt"));

    type_name(&mut ex, &mut ctx);
    ex.question_answered(Some(0), &mut ctx);
    assert!(ex.sv.edit.is_none());
    assert!(dir.path().join("Sunset.txt").is_file());
    assert!(!dir.path().join("Sunset.png").exists());
}

#[test]
fn a_rename_onto_a_name_taken_since_the_listing_is_refused() {
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("a.txt", "mine");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.sv.edit = Some((0, reprisekit::textedit::TextEdit::new("b.txt", false)));

    // Something else lands under the new name while the box is open;
    // the view has not re-listed, so the name still looks free.
    dir.file("b.txt", "someone else");
    ex.commit_rename(&mut ctx);

    match ex.dialog().expect("the box is up") {
        crate::dialogs::Dialog::Message { title, text, .. } => {
            assert_eq!(title, "Rename");
            assert_eq!(
                text,
                "Cannot rename a.txt: A file with the name you specified already \
                 exists. Specify a different file name."
            );
        }
        _ => panic!("the refused rename raises a message box"),
    }
    let (i, edit) = ex.sv.edit.as_ref().expect("the rename box is open again");
    assert_eq!((*i, edit.text()), (0, "b.txt"), "the box holds the typed name");
    assert_eq!(std::fs::read_to_string(dir.path().join("b.txt")).expect("read"), "someone else");
    assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).expect("read"), "mine");
}

#[test]
fn renaming_a_folder_relabels_its_row_in_the_tree() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    // `tempdir` names start with a dot, so the tree hides the whole
    // chain until hidden entries are shown.
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(here.clone(), &mut ctx);

    let path = ex.tree_path_of(&here).expect("this folder's node");
    let labels = |ex: &Explorer, path: &[usize]| -> Vec<String> {
        ex.tree
            .node(path)
            .map(|n| n.children.iter().map(|c| c.label.clone()).collect())
            .unwrap_or_default()
    };
    assert_eq!(labels(&ex, &path), ["sub"]);

    let i = ex.items.iter().position(|it| it.name == "sub").expect("sub");
    ex.sv.selection.set_only(Some(i));
    ex.sv.edit = Some((i, reprisekit::textedit::TextEdit::new("renamed", false)));
    ex.commit_rename(&mut ctx);

    assert!(dir.path().join("renamed").is_dir());
    let path = ex.tree_path_of(&here).expect("this folder's node");
    assert_eq!(labels(&ex, &path), ["renamed"]);
    let mut child = path.clone();
    child.push(0);
    assert_eq!(ex.place_of(&child), Some(Place::Folder(dir.path().join("renamed"))));
    assert_eq!(ex.tree_path_of(&Place::Folder(dir.path().join("sub"))), None);
}

/// Types `text` into whatever holds the keyboard, as one key carrying it.
fn type_text(ex: &mut Explorer, text: &str, ctx: &mut Ctx) {
    ex.key(
        repriseapp::KeyInput {
            sym: 0,
            utf8: Some(text.into()),
            mods: repriseapp::Mods::default(),
            edit: Some(reprisekit::textedit::EditKey::Insert(text.into())),
        },
        ctx,
    );
}

#[test]
fn renaming_the_shown_folders_parent_from_the_tree_menu_moves_the_view_and_its_tabs() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let work = dir.path().join("Work");
    std::fs::create_dir_all(work.join("Inner")).expect("mkdir");
    let mut ctx = test_ctx();
    let top = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(top.clone(), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.go(Place::Folder(work.join("Inner")), &mut ctx);
    ex.run(Command::NewTab, &mut ctx);
    ex.switch_tab(0, &mut ctx);
    ex.tree.selected = ex.tree_path_of(&Place::Folder(work.clone()));
    ex.node_menu(&mut ctx);
    ex.run(Command::Node(Verb::Rename), &mut ctx);
    let boxed = |ex: &Explorer| ex.tree.edit.as_ref().map(|(_, e)| e.text().to_string());
    assert_eq!(boxed(&ex).as_deref(), Some("Work"));
    assert_eq!(ex.focus, Focus::Tree);

    type_text(&mut ex, "Done", &mut ctx);
    press(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
    let done = dir.path().join("Done");
    assert!(done.join("Inner").is_dir() && !work.exists());
    let moved = Place::Folder(done.join("Inner"));
    assert_eq!(ex.place, moved);
    assert_eq!(ex.address.text(), moved.address_in(&ex.shares.shares));
    assert_eq!(ex.tabs.list[1].place, moved, "the other tab follows");
    assert!(ex.tree_path_of(&Place::Folder(done.clone())).is_some());
    ex.run(Command::Back, &mut ctx);
    assert_eq!(ex.place, top);
    ex.run(Command::Forward, &mut ctx);
    assert_eq!(ex.place, moved);

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(work.join("Inner").is_dir());
}

#[test]
fn f2_in_the_folders_tree_refuses_a_taken_or_invalid_name_and_escape_keeps_the_old_one() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["A", "B"] {
        std::fs::create_dir(dir.path().join(name)).expect("mkdir");
    }
    let a = dir.path().join("A");
    let (mut ctx, mut ex) = folder_window(&a);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(Place::Folder(a.clone()), &mut ctx);
    ex.focus = Focus::Tree;
    press(&mut ex, keysym::F2, &mut ctx);
    let boxed = |ex: &Explorer| ex.tree.edit.as_ref().map(|(_, e)| e.text().to_string());
    assert_eq!(boxed(&ex).as_deref(), Some("A"), "the node's box, not the view's");
    assert!(ex.sv.edit.is_none());
    let mut tree = reprisekit::access::Tree::window("", ctx.size);
    crate::window::access(&ex, &mut tree, &ctx);
    let focused = tree.get(tree.focus()).expect("the focused node");
    assert_eq!(focused.role(), reprisekit::access::accesskit::Role::TextInput);

    for typed in ["B", "x/y"] {
        type_text(&mut ex, typed, &mut ctx);
        press(&mut ex, keysym::RETURN, &mut ctx);
        assert!(
            matches!(ex.dialog(), Some(crate::dialogs::Dialog::Message { .. })),
            "{typed} is refused with a box"
        );
        assert_eq!(boxed(&ex).as_deref(), Some(typed), "the box opens again");
        ex.dismiss_up(&mut ctx);
    }
    press(&mut ex, keysym::ESCAPE, &mut ctx);
    assert_eq!(boxed(&ex), None);
    assert!(a.is_dir() && dir.path().join("B").is_dir());
}

/// A window on `top`, with a tab, a Forward entry, an open node and a sort of its own for the
/// folder `Inner` in each folder of `names`, which is pinned as `Mine`.
fn known_folders(top: &Path, names: &[&str], ctx: &mut Ctx) -> Explorer {
    let mut pins = String::new();
    for name in names {
        std::fs::create_dir_all(top.join(name).join("Inner")).expect("mkdir");
    }
    let mut ex = test_explorer(Place::Folder(top.to_path_buf()), ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(ctx);
    for name in names {
        let inner = top.join(name).join("Inner");
        ex.go(Place::Folder(inner.clone()), ctx);
        ex.settings.sort = (name.to_string(), true);
        ex.settings.keep_folder(&inner.to_string_lossy());
        ex.run(Command::NewTab, ctx);
        ex.switch_tab(0, ctx);
        ex.run(Command::Back, ctx);
        pins += &format!("file://{} Mine\n", top.join(name).display());
    }
    let file = top.file(".bookmarks", pins);
    let pins = reprisefs::pins::Pins::start_at(file, || {});
    pins.wait_first(std::time::Duration::from_secs(60));
    ex.pins = Some(pins);
    ex
}

/// Whether tab `tab` of [`known_folders`], the node, the sort and the pin made for `was` stand for
/// `now`.
fn follows(ex: &Explorer, tab: usize, was: &str, now: &Path) {
    let inner = now.join("Inner");
    assert_eq!(ex.tabs.list[tab].place, Place::Folder(inner.clone()), "the tab of {was}");
    let node = ex.tree_path_of(&Place::Folder(now.to_path_buf()));
    let node = node.and_then(|p| ex.tree.node(&p).cloned());
    assert!(node.is_some_and(|n| n.expanded), "{now:?}'s node is open");
    let own = ex.settings.sorts.get(&*inner.to_string_lossy());
    assert_eq!(own.map(|own| own.by.as_str()), Some(was));
    until("the pin follows", || {
        let pin = ex.pins.as_ref().expect("the pins").favorites().get(tab - 1).cloned();
        pin.is_some_and(|p| p.target == now.into() && p.label == "Mine")
    });
}

#[test]
fn two_folders_that_swap_names_in_one_rename_keep_their_own_tabs_nodes_sorts_and_pins() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = known_folders(dir.path(), &["A", "B"], &mut ctx);
    let [a, b, held] = ["A", "B", "held"].map(|name| dir.path().join(name));
    // As a rename that numbers them the other way round does.
    let steps = vec![(a.clone(), held.clone()), (b.clone(), a.clone()), (held, b.clone())];
    let landed = vec![b.clone(), a.clone()];
    let mut renames = crate::removing::PendingRemoval::rename(steps, landed, String::new());
    renames.since = Some(ex.touches);
    ex.remove(renames, &ctx);
    ex.finish_puts(&mut ctx);
    follows(&ex, 1, "A", &b);
    follows(&ex, 2, "B", &a);
    assert_eq!(ex.sv.selection.len(), 2);
    ex.run(Command::Forward, &mut ctx);
    assert_eq!(ex.place, Place::Folder(a.join("Inner")), "Forward lands in B under its new name");
    assert_eq!(ex.settings.sort.0, "B");
}

#[test]
fn undo_and_redo_of_a_folder_rename_take_what_knew_the_folder_with_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let work = dir.path().join("Work");
    let mut ctx = test_ctx();
    let mut ex = known_folders(dir.path(), &["Work"], &mut ctx);
    let i = ex.index_of(&work).expect("Work is listed");
    ex.sv.selection.set_only(Some(i));
    ex.run(Command::Rename, &mut ctx);
    type_text(&mut ex, "Done", &mut ctx);
    press(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
    let done = dir.path().join("Done");
    assert!(done.is_dir());
    follows(&ex, 1, "Work", &done);
    assert!(ex.settings_dirty, "the sort is saved under the new name");

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(work.is_dir());
    follows(&ex, 1, "Work", &work);
    ex.run(Command::Forward, &mut ctx);
    assert_eq!(ex.place, Place::Folder(work.join("Inner")));
    ex.run(Command::Back, &mut ctx);

    ex.run(Command::Redo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(done.is_dir());
    follows(&ex, 1, "Work", &done);
}

#[test]
fn only_an_undo_renaming_a_folders_node_holds_the_tree_refills() {
    use crate::removing::renames_a_node;
    let dir = tempfile::tempdir().expect("a temp dir");
    let work = dir.folder("Work");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(here, &mut ctx);
    assert!(ex.tree_path_of(&Place::Folder(work.clone())).is_some());
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    let done = dir.path().join("Done");

    let file = [(a.as_path(), b.as_path())];
    assert!(!renames_a_node(file.into_iter(), &ex.tree_places), "a file holds no node");
    let folder = [(a.as_path(), b.as_path()), (work.as_path(), done.as_path())];
    assert!(renames_a_node(folder.into_iter(), &ex.tree_places));
    let inner = [Place::Folder(work.join("Inner"))];
    assert!(renames_a_node(folder.into_iter(), &inner), "a folder holding a node");
}

#[test]
fn a_new_folder_landing_leaves_the_open_tree_rename_box_alone() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let a = dir.folder("A");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(a.clone()), &mut ctx);
    ex.focus = Focus::Tree;
    press(&mut ex, keysym::F2, &mut ctx);
    assert!(ex.tree.edit.is_some());
    type_text(&mut ex, "B", &mut ctx);
    let made = dir.folder("New folder");

    ex.item_made("New folder", Ok(made), (true, Some(ex.touches)), &mut ctx);
    assert!(ex.sv.edit.is_none());
    let boxed = ex.tree.edit.as_ref().map(|(_, e)| e.text().to_string());
    assert_eq!(boxed.as_deref(), Some("B"));
    assert_eq!(ex.focus, Focus::Tree);
    press(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
    assert!(dir.path().join("B").is_dir() && !a.exists());
}

#[test]
fn the_menu_bars_rename_leaves_the_open_tree_rename_box_alone() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let a = dir.folder("A");
    dir.file("b.txt", "b");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(a.clone()), &mut ctx);
    ex.focus = Focus::Tree;
    press(&mut ex, keysym::F2, &mut ctx);
    type_text(&mut ex, "B", &mut ctx);
    let i = ex.index_of(&dir.path().join("b.txt")).expect("b.txt is listed");
    ex.sv.selection.set_only(Some(i));

    ex.run(Command::Rename, &mut ctx);
    assert!(ex.sv.edit.is_none());
    let boxed = ex.tree.edit.as_ref().map(|(_, e)| e.text().to_string());
    assert_eq!(boxed.as_deref(), Some("B"));
}

#[test]
fn the_arrows_move_nothing_under_the_tree_rename_box() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["A", "B", "C"] {
        std::fs::create_dir(dir.path().join(name)).expect("mkdir");
    }
    let b = Place::Folder(dir.path().join("B"));
    let (mut ctx, mut ex) = window_at(test_ctx(), b.clone());
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(b.clone(), &mut ctx);
    ex.focus = Focus::Tree;
    press(&mut ex, keysym::F2, &mut ctx);
    let selected = ex.tree.selected.clone();
    assert!(ex.tree.edit.is_some());

    for sym in [keysym::UP, keysym::DOWN, keysym::PAGE_UP, keysym::PAGE_DOWN] {
        press(&mut ex, sym, &mut ctx);
        assert_eq!(ex.place, b, "the view stays");
        assert_eq!(ex.tree.selected, selected, "the selection stays");
    }
    assert!(ex.tree.edit.is_some(), "the box stays open");
}

#[test]
fn a_key_that_arms_the_menu_bar_commits_the_rename_box_instead() {
    let events = |name: &str| match name {
        "F10" => vec![Event::Key(key_in(keysym::F10))],
        "Alt+F" => vec![alt('f')],
        _ => vec![Event::Key(key_in(keysym::ALT_L)), Event::KeyUp(key_in(keysym::ALT_L))],
    };
    let arm = |ex: &mut Explorer, name: &str, ctx: &mut Ctx| {
        for ev in events(name) {
            ex.event(crate::MAIN, ev, ctx);
        }
    };
    for name in ["F10", "Alt+F", "Alt"] {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir(dir.path().join("A")).expect("mkdir");
        dir.file("a.txt", "a");
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.folders.show_hidden = true;
        ex.build_tree(&mut ctx);

        let i = (ex.index_of(&dir.path().join("a.txt"))).expect("a.txt is listed");
        ex.sv.selection.set_only(Some(i));
        ex.run(Command::Rename, &mut ctx);
        type_text(&mut ex, "b", &mut ctx);
        arm(&mut ex, name, &mut ctx);
        assert!(ex.sv.edit.is_none(), "{name} ends the list's box");
        assert!(!ex.bar.is_active(), "{name} leaves the bar idle over the list");
        wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
        assert!(dir.path().join("b.txt").is_file(), "{name} commits b.txt");

        ex.tree_follow(&Place::Folder(dir.path().join("A")), &mut ctx);
        ex.focus = Focus::Tree;
        press(&mut ex, keysym::F2, &mut ctx);
        assert!(ex.tree.edit.is_some(), "the tree's box is open");
        type_text(&mut ex, "B", &mut ctx);
        arm(&mut ex, name, &mut ctx);
        assert!(ex.tree.edit.is_none(), "{name} ends the tree's box");
        assert!(!ex.bar.is_active(), "{name} leaves the bar idle over the tree");
        wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
        assert!(dir.path().join("B").is_dir(), "{name} commits B");
    }
}
