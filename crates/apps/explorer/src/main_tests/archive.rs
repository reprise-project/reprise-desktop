use super::*;
use crate::zipkey::Unlocks;
use reprisebus::testsession::TestDir as _;
use reprisekit::controls::copyprogress::Rekey;
use std::os::unix::fs::PermissionsExt;

/// `pack.zip` in a fresh folder, holding `top.txt` and `docs/a.txt`.
fn pack() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let d = dir.path();
    d.file("src/docs/a.txt", "inside");
    d.file("src/top.txt", "top");
    let made = std::process::Command::new("bsdtar")
        .current_dir(d.join("src"))
        .args(["-a", "-cf", "../pack.zip", "top.txt", "docs"])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    std::fs::remove_dir_all(d.join("src")).expect("rm");
    let zip = d.join("pack.zip");
    (dir, zip)
}

fn names(ex: &Explorer) -> Vec<&str> {
    ex.sv.entries.iter().map(|e| e.name.as_str()).collect()
}

#[test]
fn a_zip_opens_as_a_read_only_folder_that_up_leaves() {
    let (dir, zip) = pack();
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.select_paths(std::slice::from_ref(&zip));
    ex.open_selected(&mut ctx);
    assert_eq!(ex.place, Place::Archive(zip.clone(), PathBuf::new()));
    assert!(ex.place.read_only());
    assert_eq!(names(&ex), ["docs", "top.txt"]);

    ex.select_paths(&[zip.join("top.txt")]);
    assert!(ex.selected_paths().is_empty(), "no entry is a file to copy, cut or delete");
    ex.select_paths(&[zip.join("docs")]);
    ex.open_selected(&mut ctx);
    assert_eq!(ex.place, Place::Archive(zip.clone(), "docs".into()));
    assert_eq!(names(&ex), ["a.txt"]);

    ex.run(Command::Up, &mut ctx);
    assert_eq!(ex.place, Place::Archive(zip.clone(), PathBuf::new()));
    ex.run(Command::Up, &mut ctx);
    assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
    assert_eq!(ex.selected_paths(), [zip]);
}

/// `outer.zip` in a fresh folder, holding `docs/pack.zip` ([`pack`]).
fn nested() -> (tempfile::TempDir, PathBuf) {
    let (dir, zip) = pack();
    std::fs::create_dir(dir.path().join("docs")).expect("mkdir");
    std::fs::rename(&zip, dir.path().join("docs/pack.zip")).expect("rename");
    let made = std::process::Command::new("bsdtar")
        .current_dir(dir.path())
        .args(["-a", "-cf", "outer.zip", "docs"])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    let outer = dir.path().join("outer.zip");
    (dir, outer)
}

#[test]
fn a_zip_opened_from_inside_a_zip_shows_its_place_in_it_and_up_goes_back_there() {
    let (_dir, outer) = nested();
    let mut ctx = test_ctx();
    let docs = Place::Archive(outer.clone(), "docs".into());
    let mut ex = test_explorer(docs.clone(), &mut ctx);
    ex.select_paths(&[outer.join("docs/pack.zip")]);
    ex.open_selected(&mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.place != docs);
    assert_eq!(names(&ex), ["docs", "top.txt"]);
    let Place::Archive(copy, _) = ex.place.clone() else {
        panic!("the inner zip is shown: {:?}", ex.place);
    };
    let shown = outer.join("docs/pack.zip").display().to_string();
    assert_eq!(ex.place.address_in(&[]), shown);
    ex.select_paths(&[copy.join("docs")]);
    ex.open_selected(&mut ctx);
    assert_eq!(ex.place.address_in(&[]), format!("{shown}/docs"));

    ex.navigate(&shown, |d| d.is_dir(), &mut ctx);
    let top = Place::Archive(copy, PathBuf::new());
    wake_until(&mut ex, &mut ctx, |ex| ex.place == top);

    ex.run(Command::Up, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.place != top);
    assert_eq!(ex.place, docs);
    let inner = ex.index_of(&outer.join("docs/pack.zip"));
    assert!(inner.is_some());
    assert_eq!(ex.sv.selection.single(), inner);
}

#[test]
fn a_zips_copy_that_names_no_holder_has_no_parent() {
    test_env();
    let copy = (reprisefs::archive::scratch(&reprisefs::archive::Store::Cache)
        .expect("a scratch folder"))
    .join("a.zip");
    assert_eq!(Place::Archive(copy, PathBuf::new()).parent_in(&[]), None);
}

#[test]
fn a_view_picked_inside_a_zip_leaves_the_general_view_alone() {
    use shellview::Mode;
    let (dir, zip) = pack();
    let (mut ctx, mut ex) = folder_window(dir.path());
    let general = ex.settings.mode.clone();
    ex.select_paths(std::slice::from_ref(&zip));
    ex.open_selected(&mut ctx);
    ex.run(Command::Mode(Mode::List), &mut ctx);
    assert_eq!(ex.sv.mode, Mode::List);
    assert_eq!(ex.settings.mode, general);
    assert!(!ex.settings_dirty, "nothing to save");
}

#[test]
fn thumbnails_are_asked_for_a_zips_pictures_but_not_a_tars_nor_a_huge_ones() {
    use crate::commands::Command;
    use reprisekit::controls::shellview::Mode;
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("a.png", "a");
    dir.file("notes.txt", "a");
    let huge = std::fs::File::create(dir.path().join("huge.png")).expect("create");
    huge.set_len(repriseapp::thumbs::HELD_MAX + 1).expect("a sparse file");
    for (name, asked) in [("album.zip", true), ("album.tar", false)] {
        let archive = dir.path().join(name);
        let made = std::process::Command::new("bsdtar")
            .arg("-acf")
            .arg(&archive)
            .args(["a.png", "huge.png", "notes.txt"])
            .current_dir(dir.path())
            .status()
            .expect("bsdtar");
        assert!(made.success());
        let (mut ctx, mut ex) =
            window_at(test_ctx(), Place::Archive(archive.clone(), PathBuf::new()));
        wake_until(&mut ex, &mut ctx, |ex| ex.items.len() == 3);
        ex.globs =
            std::sync::Arc::new(reprisefs::apps::MimeDb::parse(["50:application/zip:*.zip\n"]));
        for it in ex.items.iter_mut().filter(|it| it.name.ends_with(".png")) {
            it.mime = Some("image/png".into());
        }
        ex.run(Command::Mode(Mode::Thumbnails), &mut ctx);
        ex.request_thumbs(&ctx);
        let is_asked = |n: &str| ex.thumbs.asked(&archive.join(n), 1);
        assert_eq!(is_asked("a.png"), asked, "{name}");
        assert!(!is_asked("huge.png") && !is_asked("notes.txt"), "{name}");
    }
}

#[test]
fn enter_opens_the_focused_unselected_first_entry_of_a_zip() {
    let (dir, zip) = pack();
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.keyboard = true;
    ex.select_paths(std::slice::from_ref(&zip));
    ex.event(crate::MAIN, Event::Key(key_in(keysym::RETURN)), &mut ctx);
    assert_eq!(names(&ex), ["docs", "top.txt"]);
    assert_eq!(ex.sv.selection.focus, Some(0));
    assert!(ex.sv.selection.is_empty());
    ex.event(crate::MAIN, Event::KeyUp(key_in(keysym::RETURN)), &mut ctx);
    ex.event(crate::MAIN, Event::Key(key_in(keysym::RETURN)), &mut ctx);
    assert_eq!(ex.place, Place::Archive(zip, "docs".into()));
}

#[test]
fn inside_a_compressed_folder_the_tree_picks_its_node() {
    let (dir, zip) = pack();
    let (mut ctx, mut ex) = folder_window(dir.path());
    // `tempdir` names start with a dot, which the tree hides by default.
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let picked = |ex: &Explorer| (ex.tree.selected.as_ref()).and_then(|p| ex.place_of(p));
    let kids = |ex: &Explorer| -> Vec<String> {
        let node = (ex.tree.selected.as_ref()).and_then(|p| ex.tree.node(p));
        node.map_or_else(Vec::new, |n| n.children.iter().map(|c| c.label.clone()).collect())
    };
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    assert_eq!(kids(&ex), ["pack.zip"]);

    ex.select_paths(std::slice::from_ref(&zip));
    ex.open_selected(&mut ctx);
    let inside = Place::Archive(zip.clone(), PathBuf::new());
    wake_until(&mut ex, &mut ctx, |ex| ex.place == inside && ex.filling.is_empty());
    assert_eq!(picked(&ex), Some(inside.clone()));
    assert_eq!(kids(&ex), ["docs"], "the folders the archive lists");
    ex.run(Command::OpenNode, &mut ctx);
    assert_eq!(ex.place, inside, "Open on the view's own node stays there");

    ex.select_paths(&[zip.join("docs")]);
    ex.open_selected(&mut ctx);
    let docs = Place::Archive(zip, "docs".into());
    wake_until(&mut ex, &mut ctx, |ex| ex.place == docs && ex.filling.is_empty());
    assert_eq!(picked(&ex), Some(docs));
}

#[test]
fn a_folder_inside_a_compressed_folder_has_a_plus_box_only_when_it_holds_a_folder() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let d = dir.path();
    d.file("src/docs/a.txt", "inside");
    d.file("src/code/lib/x.rs", "x");
    let made = std::process::Command::new("bsdtar")
        .current_dir(d.join("src"))
        .args(["-a", "-cf", "../pack.zip", "docs", "code"])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    std::fs::remove_dir_all(d.join("src")).expect("rm");
    let zip = d.join("pack.zip");
    let (mut ctx, mut ex) = folder_window(d);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(Place::Folder(d.to_path_buf()), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.filling.is_empty());
    ex.select_paths(std::slice::from_ref(&zip));
    ex.open_selected(&mut ctx);
    let inside = Place::Archive(zip, PathBuf::new());
    wake_until(&mut ex, &mut ctx, |ex| ex.place == inside && ex.filling.is_empty());
    let node = (ex.tree.selected.as_ref()).and_then(|p| ex.tree.node(p));
    let kids: Vec<(&str, bool)> = (node.expect("the zip's node").children.iter())
        .map(|c| (c.label.as_str(), c.has_children))
        .collect();
    assert_eq!(kids, [("code", true), ("docs", false)]);
}

#[test]
fn a_compressed_folders_status_bar_totals_its_files() {
    let (_dir, zip) = pack();
    let (_, ex) = window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::new()));
    assert_eq!(names(&ex), ["docs", "top.txt"]);
    assert_eq!(ex.status.panels[1].text, "3 bytes", "top.txt alone, the folder not counted");
}

#[test]
fn zips_in_a_zip_open_in_tabs_beside_it_and_the_files_after_them_still_open() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let at = |name: &str| dir.path().join(name);
    let pack = |zip: &str, files: &[&str]| {
        let made = std::process::Command::new("bsdtar")
            .current_dir(dir.path())
            .args(["-a", "-cf", zip])
            .args(files)
            .status()
            .expect("bsdtar runs");
        assert!(made.success());
    };
    std::fs::write(at("notes.txt"), "notes").expect("write");
    pack("a.zip", &["notes.txt"]);
    pack("b.zip", &["notes.txt"]);
    pack("pack.zip", &["a.zip", "b.zip", "notes.txt"]);
    let zip = at("pack.zip");
    let top = Place::Archive(zip.clone(), PathBuf::new());
    let (mut ctx, mut ex) = window_at(test_ctx(), top.clone());
    ex.app_index = opener_index();
    ex.sv.selection.set = (0..3).collect();
    let mut spawned = ex.open_selected(&mut ctx).spawn;
    until("all three open", || {
        spawned.extend(ex.wake(&mut ctx).spawn);
        ex.opening.is_empty()
    });
    assert_eq!(ex.place, top);
    let mut tabs: Vec<_> = (ex.tabs.list.iter().skip(1))
        .map(|t| match &t.place {
            Place::Archive(file, inner) => {
                assert!(file.is_file() && inner.as_os_str().is_empty());
                file.file_name().expect("a name").to_owned()
            }
            p => panic!("a tab on {p:?}"),
        })
        .collect();
    tabs.sort();
    assert_eq!(tabs, ["a.zip", "b.zip"]);
    let copy = (spawned.iter().flatten())
        .map(PathBuf::from)
        .find(|p| p.file_name() == Some("notes.txt".as_ref()))
        .expect("the opener gets the copy");
    assert_eq!(std::fs::read_to_string(copy).expect("copied"), "notes");
}

#[test]
fn a_file_saved_back_into_a_compressed_folder_opens_again_as_it_was_saved() {
    use reprisefs::archivecopy::{Sum, ZipEntry};
    use reprisefs::extract::ArchiveJob;
    let (_dir, zip) = pack();
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), "docs".into()));
    ex.app_index = opener_index();
    wake_until(&mut ex, &mut ctx, |ex| ex.watch.as_ref().is_some_and(|w| w.added()));
    let text = "inside, and a good deal longer".to_string();
    let undo = reprisefs::undo::SharedUndo::default();
    let bytes = text.clone().into_bytes();
    let seen = Some(Sum::of(b"inside"));
    let entry = ZipEntry { zip: zip.clone(), inner: "docs/a.txt".into(), seen };
    let mut save = ArchiveJob::update_entry(entry, bytes, None, undo, || {});
    until("the save ends", || {
        save.poll();
        save.is_finished()
    });
    let longer = text.len() as u64;
    wake_until(&mut ex, &mut ctx, |ex| ex.items.iter().any(|it| it.size == longer));

    ex.select_paths(&[zip.join("docs/a.txt")]);
    let reply = ex.open_selected(&mut ctx);
    let copy = (reply.spawn.iter().flatten().map(PathBuf::from))
        .find(|p| p.file_name() == Some("a.txt".as_ref()))
        .expect("the opener gets the copy");
    assert_eq!(std::fs::read_to_string(&copy).expect("copied"), text);
}

#[test]
fn a_large_file_of_a_compressed_folder_comes_out_once_in_a_box_whose_cancel_opens_nothing() {
    use reprisekit::controls::copyprogress::SHOW_AFTER;
    let (_dir, zip) = pack();
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::new()));
    ex.app_index = opener_index();
    ex.select_paths(&[zip.join("top.txt")]);
    for cancel in [false, true] {
        let held = Held::reads(&mut ex);
        for _ in 0..2 {
            assert!(ex.open_selected(&mut ctx).spawn.is_empty());
        }
        assert_eq!(ex.opening.len(), 1);
        ex.opening[0].progress.as_mut().expect("a copy").started -= SHOW_AFTER;
        ex.wake(&mut ctx);
        assert!(ex.children().iter().any(|c| c.id == crate::copydlg::OPEN));
        if cancel {
            ex.event(crate::copydlg::OPEN, Event::CloseRequest, &mut ctx);
        }
        held.let_go(&mut ex);
        let mut started = 0;
        until("the copy ends", || {
            started += ex.wake(&mut ctx).spawn.len();
            ex.opening.is_empty()
        });
        assert_eq!((started, message(&ex)), (usize::from(!cancel), None));
        assert!(!ex.children().iter().any(|c| c.id == crate::copydlg::OPEN));
    }
}

#[test]
fn a_compressed_folder_read_while_a_program_writes_it_stays_as_it_was_until_it_is_whole() {
    let (dir, zip) = pack();
    let mut ctx = test_ctx();
    let here = Place::Archive(zip.clone(), PathBuf::new());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    // `tempdir` names start with a dot, which the tree hides by default.
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(here, &mut ctx);
    let docs = Place::Archive(zip.clone(), "docs".into());
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.tree_path_of(&docs).is_some() && ex.watch.as_ref().is_some_and(|w| w.added())
    });
    ex.select_paths(&[zip.join("top.txt")]);
    ex.run(Command::Rename, &mut ctx);
    let whole = std::fs::read(&zip).expect("read");

    std::fs::write(&zip, &whole[..whole.len() / 2]).expect("write");
    ex.unasked(|ex| ex.refresh(&mut ctx));
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none() && ex.filling.is_empty());
    assert_eq!(names(&ex), ["docs", "top.txt"]);
    assert!(ex.sv.selection.single().is_some() && ex.sv.edit.is_some());
    assert!(ex.tree_path_of(&docs).is_some() && ex.dialog().is_none(), "{:?}", message(&ex));

    let held = Held::listings(&mut ex);
    ex.unasked(|ex| ex.refresh(&mut ctx));
    ex.refresh_asked(&mut ctx);
    ex.unasked(|ex| ex.refresh(&mut ctx));
    held.let_go(&mut ex);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert!(names(&ex).is_empty(), "F5 among the watch's reads says that it does not open");

    std::fs::create_dir(dir.path().join("more")).expect("mkdir");
    let mut pack = std::process::Command::new("bsdtar");
    pack.current_dir(dir.path()).args(["-a", "-cf", "new.zip", "more"]);
    assert!(pack.status().expect("bsdtar runs").success());
    std::fs::rename(dir.path().join("new.zip"), &zip).expect("rename");
    let more = Place::Archive(zip.clone(), "more".into());
    wake_until(&mut ex, &mut ctx, |ex| names(ex) == ["more"] && ex.tree_path_of(&more).is_some());
}

#[test]
fn a_file_in_a_compressed_folder_opens_as_a_read_only_copy() {
    let (_dir, zip) = pack();
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), "docs".into()));
    ex.app_index = opener_index();
    ex.select_paths(&[zip.join("docs/a.txt")]);
    let reply = ex.open_selected(&mut ctx);
    let copy = (reply.spawn.iter().flatten())
        .map(PathBuf::from)
        .find(|p| p.file_name() == Some("a.txt".as_ref()))
        .expect("the opener gets the copy");
    assert!(opens(&reply, &copy));
    assert!(
        copy.starts_with(reprisexdg::cache_home().expect("the session's").join("reprise/archives"))
    );
    assert_eq!(std::fs::read_to_string(&copy).expect("copied"), "inside");
    let mode = std::fs::metadata(&copy).expect("stat").permissions().mode();
    assert_eq!(mode & 0o777, 0o400);
}

#[test]
fn a_damaged_archive_says_why_it_does_not_open() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let zip = dir.file("broken.zip", "not a zip");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.go(Place::Archive(zip, PathBuf::new()), &mut ctx);
    assert!(names(&ex).is_empty());
    assert!(matches!(ex.dialog(), Some(crate::dialogs::Dialog::Message { text, .. })
            if text.starts_with("Cannot open broken.zip: ")));
}

#[test]
fn extract_all_picks_a_folder_and_shows_the_archives_folder_made_in_it() {
    let (dir, zip) = pack();
    let to = dir.folder("to");
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), "docs".into()));
    ex.run(Command::ExtractAll, &mut ctx);
    assert!(matches!(ex.dialog(), Some(crate::dialogs::Dialog::Browse(b))
            if b.pick == crate::browse::Pick::Extract && b.items == [zip.clone()]));
    ex.extract_into(vec![zip], to.clone(), &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert_eq!(std::fs::read_to_string(to.join("pack/docs/a.txt")).expect("extracted"), "inside");
    assert_eq!(ex.place, Place::Folder(to.join("pack")));
}

#[test]
fn skip_all_in_an_extract_asks_no_more_and_names_the_archives_it_passed_over() {
    let (dir, zip) = pack();
    let to = dir.folder("to");
    let bad = ["bad1.zip", "bad2.zip", "bad3.zip"].map(|n| dir.path().join(n));
    for p in &bad {
        std::fs::write(p, "not a zip").expect("write");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    let all = bad.into_iter().chain([zip]).collect();
    ex.extract_into(all, to.clone(), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.holds_a_job());
    let skip_all = reprisekit::controls::dlgtemplate::BUTTON_IDS[1];
    ex.dialog_outcome(reprisekit::controls::form::Event::Pressed(skip_all), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.extracting.is_none());
    assert!(to.join("pack/docs/a.txt").is_file());
    let Some(crate::dialogs::Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("one box names the archives passed over");
    };
    assert!(
        text.starts_with("Cannot extract 3 items: ")
            && text.ends_with("\nbad1.zip\nbad2.zip\nbad3.zip"),
        "{text}"
    );
}

#[test]
fn a_queued_extraction_puts_nothing_where_a_link_put_in_the_place_of_its_folder_leads() {
    for entries in [false, true] {
        let (dir, zip) = pack();
        let [first, to, away] = ["first", "to", "away"].map(|n| dir.folder(n));
        let bad = dir.file("bad.zip", "not a zip");
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.extract_into(vec![bad], first, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.holds_a_job());
        if entries {
            let picked = vec!["top.txt".into()];
            let picks = crate::extracting::Picks { archive: zip, picked, links: 0 };
            ex.copy_out_to(picks, to.clone(), &mut ctx);
        } else {
            ex.extract_into(vec![zip], to.clone(), &mut ctx);
        }
        wake_until(&mut ex, &mut ctx, |ex| !ex.extract_queue.is_empty());
        let aside = dir.path().join("aside");
        std::fs::rename(&to, &aside).expect("renamed");
        std::os::unix::fs::symlink(&away, &to).expect("link");
        // Copies beside the folder are found, as those in the cache folder are.
        for stage in std::fs::read_dir(&aside).expect("aside").flatten() {
            std::os::unix::fs::symlink(stage.path(), away.join(stage.file_name())).expect("link");
        }
        let skip_all = reprisekit::controls::dlgtemplate::BUTTON_IDS[1];
        ex.dialog_outcome(reprisekit::controls::form::Event::Pressed(skip_all), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            let asks = ex.holds_a_job() || ex.job_waits_behind();
            ex.extract_queue.is_empty() && (asks || ex.extracting.is_none() && ex.puts_idle())
        });
        for file in ["top.txt", "pack"] {
            assert!(!away.join(file).exists(), "{entries} {file}");
        }
    }
}

#[test]
fn an_extraction_that_left_a_half_folder_names_it_in_a_box_and_its_balloon() {
    use reprisefs::extract::{ArchiveEvent, ArchiveJob};
    let (dir, zip) = pack();
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.extract_into(vec![zip], dir.folder("to"), &mut ctx);
    let running = ex.extracting.as_mut().expect("the extraction");
    let paths = vec!["/run/media/u/STICK/pack".into()];
    running.job =
        ArchiveJob::replaying(vec![ArchiveEvent::Unfinished { paths }, ArchiveEvent::Finished]);
    running.progress.meter = running.job.meter().clone();
    running.progress.show_unwatched();
    ex.poll_extract(&mut ctx);
    let Some(crate::dialogs::Dialog::Message { title, text, .. }) = ex.dialog() else {
        panic!("a box names the folder");
    };
    assert_eq!(title, "Unfinished Copy Left Behind");
    assert!(text.starts_with("/run/media/u/STICK/pack is an unfinished folder"), "{text}");
    assert_eq!(crate::copydlg::TOLD.take(), Some((title.clone(), text.to_string())));
}

#[test]
fn a_zip_asks_about_what_cannot_be_read_and_names_what_it_left_out() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let docs = dir.folder("Docs");
    for name in ["a.txt", "shut1.txt", "shut2.txt"] {
        std::fs::write(docs.join(name), name).expect("write");
    }
    for name in ["shut1.txt", "shut2.txt"] {
        std::fs::set_permissions(docs.join(name), PermissionsExt::from_mode(0o000)).expect("chmod");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.zip_paths(vec![docs.clone()], &mut ctx);
    wake_until(&mut ex, &mut ctx, Explorer::holds_a_job);
    let Some(crate::dialogs::Dialog::Confirm(asked)) = ex.dialog() else {
        panic!("a question");
    };
    assert!(asked.text.starts_with("Cannot compress 'Docs/shut"), "{}", asked.text);
    let skip_all = reprisekit::controls::dlgtemplate::BUTTON_IDS[1];
    ex.dialog_outcome(reprisekit::controls::form::Event::Pressed(skip_all), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.extracting.is_none());
    assert!(dir.path().join("Docs.zip").is_file());
    let Some(crate::dialogs::Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("a box names what is not in the zip");
    };
    assert!(
        text.starts_with("These items were not compressed:")
            && ["shut1.txt", "shut2.txt"].iter().all(|n| text.contains(&format!("Docs/{n}"))),
        "{text}"
    );

    std::fs::set_permissions(dir.path(), PermissionsExt::from_mode(0o555)).expect("chmod");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.zip_paths(vec![docs], &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.extracting.is_none());
    std::fs::set_permissions(dir.path(), PermissionsExt::from_mode(0o755)).expect("chmod");
    let Some(crate::dialogs::Dialog::Message { title, text, .. }) = ex.dialog() else {
        panic!("a box says that no zip was made, with no question before it");
    };
    assert_eq!(*title, reprisefs::compress::failure_title());
    assert!(text.starts_with("Cannot create 'Docs (2).zip': "), "{text}");
}

#[test]
fn an_extract_tells_of_the_first_archive_that_came_out() {
    let (dir, zip) = pack();
    let to = dir.folder("to");
    let bad = ["bad1.zip", "bad2.zip"].map(|n| dir.path().join(n));
    for p in &bad {
        std::fs::write(p, "not a zip").expect("write");
    }
    let [before, after] = bad;
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.extract_into(vec![before, zip, after], to, &mut ctx);
    let first_out = |ex: &Explorer| ex.extracting.as_ref().map(|e| e.first_out());
    let skip = |ex: &mut Explorer, ctx: &mut Ctx| {
        let id = reprisekit::controls::dlgtemplate::BUTTON_IDS[0];
        ex.dialog_outcome(reprisekit::controls::form::Event::Pressed(id), ctx);
    };
    wake_until(&mut ex, &mut ctx, Explorer::holds_a_job);
    assert_eq!(first_out(&ex).as_deref(), Some(""));
    skip(&mut ex, &mut ctx);
    wake_until(&mut ex, &mut ctx, Explorer::holds_a_job);
    assert_eq!(first_out(&ex).as_deref(), Some("pack.zip"));
    skip(&mut ex, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.extracting.is_none());
}

#[test]
fn undo_after_extract_all_asks_then_takes_back_the_folder_it_made_and_nothing_else() {
    let _guard = reprisebus::mutex::lock(&TRASH_ENV);
    let (dir, zip) = pack();
    let to = dir.folder("to");
    to.file("kept.txt", "kept");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.extract_into(vec![zip.clone()], to.clone(), &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert!(to.join("pack/docs/a.txt").is_file());
    wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_some());
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Extract));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
        panic!("Undo Extract asks what Delete of the folder asks")
    };
    assert_eq!(
        c.text,
        "Are you sure you want to remove the folder 'pack' and move all its contents to the \
         Recycle Bin?"
    );
    assert!(to.join("pack").exists(), "nothing goes before the answer");
    ex.dialog_outcome(reprisekit::controls::form::Event::Default, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(!to.join("pack").exists());
    assert_eq!(std::fs::read_to_string(to.join("kept.txt")).expect("kept"), "kept");
    assert!(zip.is_file());
}

#[test]
fn a_merged_extract_here_leaves_undo_nothing_from_before_it_to_reach() {
    let (dir, zip) = pack();
    let made = dir.folder("made");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let entry = reprisefs::undo::Undoable::New(made.clone(), reprisefs::undo::item_id(&made));
    ex.record_undos(&ctx, move |u| u.push(entry));
    wake_until(&mut ex, &mut ctx, |ex| ex.undo == Some(reprisefs::undo::Label::New));

    ex.select_paths(std::slice::from_ref(&zip));
    ex.extract(true, &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert!(dir.path().join("top.txt").is_file(), "merged into the folder");
    wake_until(&mut ex, &mut ctx, |ex| ex.undo_edits_pending == 0);
    assert_eq!(ex.undo, None);
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(made.is_dir(), "the entry from before the extraction is gone");
}

#[test]
fn a_closed_windows_extract_here_names_the_files_it_left_as_they_were() {
    for asks in [false, true] {
        let (dir, zip) = pack();
        let d = dir.path();
        d.file("docs/a.txt", "mine");
        let (mut ctx, mut ex) = folder_window(d);
        ex.select_paths(std::slice::from_ref(&zip));
        ex.extract(true, &mut ctx);
        if asks {
            wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
        }
        ex.run(Command::Close, &mut ctx);
        ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
        let kept = std::fs::read_to_string(d.join("docs/a.txt")).expect("kept");
        assert_eq!(kept, "mine");
        assert!(d.join("top.txt").is_file(), "the rest comes out");
        let Some(crate::dialogs::Dialog::Message { title, text, .. }) = ex.dialog() else {
            panic!("a box names the file left, asks={asks}");
        };
        assert_eq!(title, "Some Items Were Not Extracted");
        assert_eq!(
            *text,
            "This item of pack.zip was not extracted:\n\n\
             pack.zip/docs/a.txt (an item of that name is there already)"
        );
    }
}

/// `name` holding `body`, opened by a double click in a compressed folder of it alone.
fn opened_from_a_zip(name: &str, body: &[u8]) -> (tempfile::TempDir, Explorer, Reply, Ctx) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let d = dir.path();
    std::fs::create_dir(d.join("src")).expect("mkdir");
    std::fs::write(d.join("src").join(name), body).expect("write");
    let runs = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(d.join("src").join(name), runs).expect("chmod");
    let made = std::process::Command::new("bsdtar")
        .current_dir(d.join("src"))
        .args(["-a", "-cf", "../tools.zip", name])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    let zip = d.join("tools.zip");
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::new()));
    ex.app_index = opener_index();
    ex.select_paths(&[zip.join(name)]);
    let reply = ex.open_selected(&mut ctx);
    (dir, ex, reply, ctx)
}

#[test]
fn a_program_in_a_compressed_folder_is_not_opened_and_says_to_extract_first() {
    for (name, body) in [
        ("tool", &b"\x7fELF\x02\x01\x01\0"[..]),
        ("setup.sh", b"\x7fELF\x02\x01\x01\0"),
        ("setup.bat", b"MZ\x90\0"),
        ("app.jar", b"PK\x03\x04\x14\0"),
    ] {
        let (_dir, ex, reply, _ctx) = opened_from_a_zip(name, body);
        assert!(reply.spawn.is_empty() && reply.handoffs == 0, "{name}");
        assert!(
            matches!(ex.dialog(), Some(crate::dialogs::Dialog::Message { text, .. })
                if text.starts_with(&format!("{name} is a program"))),
            "a box says to extract {name} first"
        );
    }
}

#[test]
fn a_script_in_a_compressed_folder_opens_only_to_be_read_in_notepad() {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form::Event};
    let launcher = "[Desktop Entry]\nType=Application\nName=E\nExec=touch ran\n";
    for (name, body) in [
        ("setup.sh", &b"#!/bin/sh\ntouch ran\n"[..]),
        ("notes.txt", b"#!/bin/sh\ntouch ran\n"),
        ("tool.py", b"print('ran')\n"),
        ("go.desktop", launcher.as_bytes()),
        ("keys.reg", b"\xFF\xFEW\0i\0n\0"),
        ("cafe.bat", b"echo caf\xE9\r\n"),
    ] {
        let (_dir, mut ex, reply, mut ctx) = opened_from_a_zip(name, body);
        assert!(reply.spawn.is_empty() && reply.handoffs == 0, "{name}");
        let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
            panic!("a box offers to read {name}")
        };
        assert_eq!(c.buttons(), ["Open in &Notepad", "Cancel"], "{name}");
        assert!(c.text.starts_with(&format!("\"{name}\" is a program")));
        let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
        assert!(ex.dialog().is_none() && reply.handoffs == 0, "{name}");
        let [argv] = &reply.spawn[..] else {
            panic!("one program opens {name}: {:?}", reply.spawn)
        };
        assert_eq!(argv[0], "reprise-notepad", "{name}");
        let copy = Path::new(&argv[1]);
        assert!(reprisefs::archive::is_copy(copy) && copy.ends_with(name));
        let mode = std::fs::metadata(copy).expect("copied").permissions().mode();
        assert_eq!(mode & 0o777, 0o400, "{name} runs for nobody");

        ex.open_selected(&mut ctx);
        assert!(ex.dialog().is_some(), "Notepad is not remembered");
        let reply = ex.dialog_outcome(Event::Default, &mut ctx);
        assert!(ex.dialog().is_none() && reply.spawn.is_empty());
        assert_eq!(reply.handoffs, 0, "Enter cancels");
    }
}

#[test]
fn a_compressed_folder_says_how_many_links_it_leaves_out() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let d = dir.path();
    d.file("a.txt", "a");
    for link in ["one", ".two"] {
        std::os::unix::fs::symlink("a.txt", d.join(link)).expect("symlink");
    }
    let made = std::process::Command::new("bsdtar")
        .current_dir(d)
        .args(["-a", "-cf", "links.zip", "a.txt", "one", ".two"])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    let zip = d.join("links.zip");
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::new()));
    assert_eq!(names(&ex), ["a.txt"]);
    ex.refresh_chrome(&mut ctx);
    let said = |ex: &Explorer| ex.status.panels[0].text.clone();
    assert_eq!(said(&ex), "1 object (1 link not shown; Extract All brings it out)");
    ex.folders.show_hidden = true;
    ex.refresh_chrome(&mut ctx);
    assert_eq!(said(&ex), "1 object (2 links not shown; Extract All brings them out)");
    ex.select_paths(&[zip.join("a.txt")]);
    ex.refresh_chrome(&mut ctx);
    assert_eq!(said(&ex), "1 object selected");
}

#[test]
fn a_typed_address_inside_an_archive_opens_that_folder() {
    let (dir, zip) = pack();
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.navigate(&format!("{}/docs/", zip.display()), |d| d.is_dir(), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.place != here);
    assert_eq!(ex.place, Place::Archive(zip.clone(), "docs".into()));
    assert_eq!(names(&ex), ["a.txt"]);
    ex.navigate(&zip.display().to_string(), |d| d.is_dir(), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.place.title() == "pack.zip");
    assert_eq!(ex.place, Place::Archive(zip, PathBuf::new()));
}

#[test]
fn a_typed_address_of_no_folder_in_an_archive_cannot_be_found() {
    let (dir, zip) = pack();
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    for missing in ["nope", "top.txt", "docs/a.txt/deeper"] {
        let mut ex = test_explorer(here.clone(), &mut ctx);
        let typed = format!("{}/{missing}", zip.display());
        ex.navigate(&typed, |d| d.is_dir(), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
        assert!(
            matches!(ex.dialog(), Some(crate::dialogs::Dialog::Message { text, .. })
                if *text == format!("Cannot find '{typed}'. Check the spelling and try again.")),
            "{missing}"
        );
        assert_eq!(ex.place, here, "{missing}");
    }
}

#[test]
fn a_start_address_inside_an_archive_opens_that_folder() {
    let (_dir, zip) = pack();
    let mut ctx = test_ctx();
    let start = parse_args([zip.join("docs").into_os_string()]);
    let mut ex = Explorer::open(start, |d| d.is_dir(), test_explorer, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| matches!(ex.place, Place::Archive(..)));
    assert_eq!(ex.place, Place::Archive(zip, "docs".into()));
    assert_eq!(names(&ex), ["a.txt"]);
    assert!(!ex.history.can_back());
}

#[test]
fn a_start_address_of_no_folder_in_an_archive_opens_home_and_says_it_cannot_be_found() {
    let (_dir, zip) = pack();
    let mut ctx = test_ctx();
    let missing = zip.join("nope");
    let start = parse_args([missing.clone().into_os_string()]);
    let mut ex = Explorer::open(start, |d| d.is_dir(), test_explorer, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    let text = format!("Cannot find '{}'. Check the spelling and try again.", missing.display());
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text: t, .. }) if *t == text),
        "a box says {text}"
    );
    assert_eq!(ex.place, Place::Home);
}

/// Polls the archive jobs to the end of the queue, keeping every reply.
fn finish_copies(ex: &mut Explorer, ctx: &mut Ctx) -> Reply {
    let mut got = Vec::new();
    until("the copy ends", || {
        got.extend(ex.poll_extract(ctx));
        ex.extracting.is_none()
    });
    got.into_iter().fold(Reply::none(), Reply::and)
}

#[test]
fn copy_in_a_compressed_folder_puts_copies_of_the_picked_entries_on_the_clipboard() {
    let (_dir, zip) = pack();
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::new()));
    ex.select_paths(&[zip.join("docs"), zip.join("top.txt")]);
    let cut = ex.run(Command::Cut, &mut ctx);
    assert!(cut.copy_files.is_none(), "nothing is cut from a read-only place");
    assert!(ex.extracting.is_none());
    let taken = ex.run(Command::Copy, &mut ctx).copy_later.expect("the clipboard is taken at once");
    let clip = finish_copies(&mut ex, &mut ctx).copy_files.expect("the copies go on the clipboard");
    assert!(!taken.lost());
    assert!(!clip.cut);
    let [docs, top] = &clip.paths[..] else {
        panic!("one copy per picked entry: {:?}", clip.paths);
    };
    assert!(
        docs.starts_with(reprisexdg::cache_home().expect("the session's").join("reprise/archives"))
    );
    assert_eq!(
        (docs.file_name(), top.file_name()),
        (Some("docs".as_ref()), Some("top.txt".as_ref()))
    );
    assert_eq!(std::fs::read_to_string(docs.join("a.txt")).expect("copied"), "inside");
    assert_eq!(std::fs::read_to_string(top).expect("copied"), "top");
}

#[test]
fn what_comes_out_of_a_zip_off_an_encrypted_drive_stays_out_of_the_cache_folder() {
    // A zip out of a zip on an encrypted drive lies in memory too, and counts as on that drive.
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").expect("a test session");
    let memory = Path::new(&runtime).join("reprise-archives");
    std::fs::create_dir_all(memory.join("outer")).expect("mkdir");
    let (_dir, packed) = pack();
    let zip = memory.join("outer/pack.zip");
    std::fs::copy(&packed, &zip).expect("copy");
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::new()));
    ex.app_index = opener_index();
    ex.select_paths(&[zip.join("top.txt")]);
    let reply = ex.open_selected(&mut ctx);
    let opened = (reply.spawn.iter().flatten())
        .map(PathBuf::from)
        .find(|p| p.file_name() == Some("top.txt".as_ref()))
        .expect("the opener gets the copy");
    ex.select_paths(&[zip.join("docs"), zip.join("top.txt")]);
    ex.run(Command::Copy, &mut ctx);
    let clip = finish_copies(&mut ex, &mut ctx).copy_files;
    let copied = clip.expect("the copy goes on the clipboard").paths;
    let top = (copied.iter()).find(|p| p.ends_with("top.txt")).expect("copied");
    for copy in [&opened, top] {
        assert!(copy.starts_with(&memory), "{}", copy.display());
        assert!(reprisefs::archive::is_copy(copy));
        assert_eq!(std::fs::read_to_string(copy).expect("copied"), "top");
        let meta = std::fs::metadata(copy).expect("stat");
        let cache = reprisexdg::cache_home().expect("the session's").join("thumbnails");
        assert!(!reprisefs::thumbnails::may_keep(copy, &meta, &cache));
        for path in [copy.as_path(), copy.parent().expect("a folder")] {
            let mode = std::fs::metadata(path).expect("stat").permissions().mode();
            assert_eq!(mode & 0o222, 0, "no program saves there");
        }
    }
    let to = tempfile::tempdir().expect("a temp dir");
    ex.put_all(&copied, to.path(), DropOp::Copy, None, &mut ctx);
    ex.finish_puts(&mut ctx);
    let docs = std::fs::metadata(to.path().join("docs")).expect("pasted");
    assert_eq!(docs.permissions().mode() & 0o700, 0o700);
    for pasted in ["top.txt", "docs/a.txt"] {
        std::fs::write(to.path().join(pasted), "mine").expect("what was pasted takes writes");
    }

    let picks = ex.archive_picks(&[zip.join("top.txt")]).expect("picked");
    let dest = to.folder("dest");
    ex.copy_out_to(picks, dest.clone(), &mut ctx);
    let staged = copying_into(&ex);
    assert_eq!(staged.parent(), Some(&*dest), "memory may be too small");
    finish_copies(&mut ex, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.undo.is_some() && dest.join("top.txt").exists() && !staged.exists()
    });
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy), "Undo takes it away, not back");
    assert_eq!(std::fs::read_dir(&dest).expect("list").count(), 1);
}

#[test]
fn a_compressed_folder_is_left_when_the_share_that_holds_it_goes() {
    use reprisefs::netshare::{Share, Snapshot};
    let (dir, zip) = pack();
    let scratch = reprisefs::archive::scratch(&reprisefs::archive::Store::Cache).expect("scratch");
    let nested = scratch.join("inner.zip");
    std::fs::copy(&zip, &nested).expect("copy");
    reprisefs::archivecopy::set_origin(&nested, &zip, Path::new("inner.zip")).expect("noted");
    let share = |path: &Path| Share {
        name: "public on nas".into(),
        icon: "folder-remote".into(),
        path: path.to_path_buf(),
        backend: "smb-share".into(),
        host: "nas".into(),
    };
    let shares = vec![share(dir.path()), share(Path::new("/nowhere"))];
    for file in [zip, nested] {
        let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(file, "docs".into()));
        ex.shares_changed(Snapshot { gio: true, shares: shares.clone() }, &mut ctx);
        ex.shares_changed(Snapshot { gio: true, shares: shares[..1].to_vec() }, &mut ctx);
        assert_eq!(names(&ex), ["a.txt"], "another share went");
        ex.shares_changed(Snapshot::default(), &mut ctx);
        assert_eq!(ex.place, Place::Computer);
    }
}

#[test]
fn a_window_lets_go_of_the_copies_on_the_clipboard_once_their_drive_went() {
    use reprisefs::archive::{Scratch, Store};
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Computer);
    for (store, held) in [
        (Store::Memory(None), true),
        (Store::Memory(Some(b"1 0 /run/media/u/VAULT".to_vec())), false),
    ] {
        // A sweep on a thread can take a gone drive's folder before it is held.
        let scratch = (0..100).find_map(|_| Scratch::new(&store).ok());
        ex.clip_scratch.0 = Some(scratch.expect("a scratch folder"));
        ex.wake(&mut ctx);
        assert!(ex.clip_scratch.0.is_some(), "the mount table did not change");
        ex.mounts_moved.store(true, std::sync::atomic::Ordering::Release);
        ex.wake(&mut ctx);
        assert_eq!(ex.clip_scratch.0.is_some(), held, "{store:?}");
    }
}

#[test]
fn copy_to_folder_out_of_a_compressed_folder_asks_before_replacing_as_a_copy_does() {
    let (dir, zip) = pack();
    let to = dir.folder("to");
    to.file("top.txt", "old");
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::new()));
    // The temp folders' names start with a dot.
    ex.folders.show_hidden = true;
    ex.select_paths(&[zip.join("docs"), zip.join("top.txt")]);
    ex.open_browse(crate::browse::Pick::Copy, &mut ctx);
    let mounts = ex.drive_mounts.clone();
    let Some(Dialog::Browse(b)) = ex.dialogs.up_mut() else {
        panic!("the picker is up");
    };
    assert_eq!(b.items, [zip.join("docs"), zip.join("top.txt")]);
    let path = foldertree::path_of(&b.bf.tree, &b.places, &Place::Folder(to.clone()), &mounts);
    assert!(path.is_some(), "the picker walked to the archive's folder");
    b.bf.tree.selected = path;
    let (accept, new_folder) = b.judge().expect("a new pick")();
    b.bf.set_enabled(accept, new_folder);
    ex.dialog_event(Event::Key(key_in(keysym::RETURN)), &mut ctx);
    assert!(ex.extracting.is_some(), "the entries copy out first");

    finish_copies(&mut ex, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert!(
        matches!(ex.dialog(), Some(Dialog::Replace(_))),
        "top.txt asks before it replaces what is there"
    );
    assert_eq!(std::fs::read_to_string(to.join("top.txt")).expect("kept"), "old");
}

/// The scratch folder the copy out running fills.
fn copying_into(ex: &Explorer) -> PathBuf {
    let ex = ex.extracting.as_ref().expect("the copy runs");
    let scratch = ex.scratch.as_ref().expect("a scratch folder");
    scratch.path().to_path_buf()
}

#[test]
fn a_copy_out_of_a_compressed_folder_cancelled_closed_or_followed_by_another_copy_is_dropped() {
    let (_dir, zip) = pack();
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::new()));
    ex.select_paths(&[zip.join("docs"), zip.join("top.txt")]);
    for end in ["cancelled", "another copy", "closed"] {
        let taken = ex.run(Command::Copy, &mut ctx).copy_later.expect("the clipboard is taken");
        let scratch = copying_into(&ex);
        let progress = &mut ex.extracting.as_mut().expect("the copy runs").progress;
        progress.show_unwatched();
        progress.shown.as_mut().expect("its window").focused = true;
        match end {
            "cancelled" => ex.extracting.as_ref().unwrap().job.meter().cancel(),
            "closed" => ex.closing = true,
            _ => taken.lose(),
        }
        let got = finish_copies(&mut ex, &mut ctx);
        assert!(got.copy_files.is_none(), "{end}");
        let told = crate::copydlg::TOLD.take().map(|(title, _)| title);
        assert_eq!(told.as_deref(), (end == "closed").then_some("Nothing was copied"), "{end}");
        wake_until(&mut ex, &mut ctx, |_| !scratch.exists());
    }
}

#[test]
fn a_second_copy_out_onto_the_clipboard_lets_go_of_the_first_ones_copies() {
    let (_dir, zip) = pack();
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::new()));
    ex.select_paths(&[zip.join("top.txt")]);
    ex.run(Command::Copy, &mut ctx);
    let first = copying_into(&ex);
    finish_copies(&mut ex, &mut ctx);
    assert!(first.join("top.txt").exists());
    ex.run(Command::Copy, &mut ctx);
    finish_copies(&mut ex, &mut ctx);
    wake_until(&mut ex, &mut ctx, |_| !first.exists());
    let second = ex.clip_scratch.0.as_ref().expect("the clipboard's copies");
    assert!(second.path().join("top.txt").exists());
}

#[test]
fn a_copy_onto_the_clipboard_during_a_paste_of_the_last_ones_leaves_the_paste_its_copies() {
    let (dir, zip) = pack();
    let to = dir.folder("to");
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::new()));
    ex.select_paths(&[zip.join("docs")]);
    ex.run(Command::Copy, &mut ctx);
    let first = copying_into(&ex);
    let clip = finish_copies(&mut ex, &mut ctx).copy_files.expect("the copies go on the clipboard");
    ex.put_all(&clip.paths, &to, DropOp::Copy, Some(ex.touches), &mut ctx);
    ex.select_paths(&[zip.join("top.txt")]);
    ex.run(Command::Copy, &mut ctx);
    finish_copies(&mut ex, &mut ctx);
    assert!(first.join("docs/a.txt").exists(), "the paste still holds what it reads");
    wake_until(&mut ex, &mut ctx, |ex| ex.puts_idle() && !first.exists());
    assert_eq!(std::fs::read_to_string(to.join("docs/a.txt")).expect("pasted"), "inside");
}

#[test]
fn copy_to_folder_out_of_a_compressed_folder_lets_go_of_its_copies_once_put() {
    let (dir, zip) = pack();
    let to = dir.folder("to");
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::new()));
    let picks = ex.archive_picks(&[zip.join("docs")]).expect("picked");
    ex.copy_out_to(picks, to.clone(), &mut ctx);
    let scratch = copying_into(&ex);
    finish_copies(&mut ex, &mut ctx);
    assert!(scratch.exists(), "the put holds the copies");
    wake_until(&mut ex, &mut ctx, |_| to.join("docs/a.txt").exists() && !scratch.exists());
    assert_eq!(std::fs::read_to_string(to.join("docs/a.txt")).expect("put"), "inside");
}

/// The text of the box about links that a copy out left out, once one is up.
fn links_box(ex: &mut Explorer, ctx: &mut Ctx) -> String {
    wake_until(ex, ctx, |ex| ex.dialog().is_some());
    match ex.dialog() {
        Some(crate::dialogs::Dialog::Message { text, .. }) => text.to_string(),
        _ => panic!("a message box"),
    }
}

#[test]
fn a_copy_out_of_a_compressed_folder_says_how_many_links_it_left_out() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let d = dir.path();
    std::fs::create_dir_all(d.join("docs/deep")).expect("mkdir");
    d.file("docs/a.txt", "a");
    for link in ["docs/one", "docs/deep/two"] {
        std::os::unix::fs::symlink("a.txt", d.join(link)).expect("symlink");
    }
    let made = std::process::Command::new("bsdtar")
        .current_dir(d)
        .args(["-a", "-cf", "links.zip", "docs"])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    let (zip, to) = (d.join("links.zip"), d.join("to"));
    std::fs::create_dir(&to).expect("mkdir");
    let mut ctx = test_ctx();
    let all = "2 links among the items were not copied. Extract All brings out everything that \
               links.zip holds.";

    let mut ex = test_explorer(Place::Archive(zip.clone(), PathBuf::new()), &mut ctx);
    let picks = ex.archive_picks(&[zip.join("docs")]).expect("picked");
    ex.copy_out_to(picks, to.clone(), &mut ctx);
    assert_eq!(links_box(&mut ex, &mut ctx), all);
    wake_until(&mut ex, &mut ctx, |_| to.join("docs/a.txt").exists());

    let mut ex = test_explorer(Place::Archive(zip.clone(), PathBuf::from("docs")), &mut ctx);
    ex.select_paths(&[zip.join("docs/a.txt")]);
    ex.run(Command::Copy, &mut ctx);
    finish_copies(&mut ex, &mut ctx);
    assert!(ex.dialog().is_none(), "no link is below the file");
    ex.select_paths(&[zip.join("docs/deep")]);
    ex.run(Command::Copy, &mut ctx);
    assert_eq!(
        links_box(&mut ex, &mut ctx),
        "1 link among the items was not copied. Extract All brings out everything that links.zip \
         holds."
    );
}

#[test]
fn extract_in_a_compressed_folder_puts_the_selection_beside_the_zip_with_its_dates() {
    use std::os::unix::fs::MetadataExt;
    let (dir, zip) = pack();
    let (mut ctx, mut ex) =
        window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::from("docs")));
    assert_eq!(ex.extract_folder().as_deref(), Some(dir.path()));
    let name = dir.path().file_name().and_then(|n| n.to_str());
    assert_eq!(ex.menu_state().extract_entries.as_deref(), name, "the item menu says where to");
    ex.select_paths(&[zip.join("docs/a.txt")]);
    ex.run(Command::ExtractEntries, &mut ctx);
    ex.extracting.as_mut().expect("the copy runs").progress.show_unwatched();
    finish_copies(&mut ex, &mut ctx);
    until("the put starts", || {
        if ex.put.is_none() {
            ex.poll_jobs(&mut ctx);
        }
        ex.put.is_some()
    });
    let put = &ex.put.as_ref().expect("the put runs").progress;
    assert!(put.shown.is_none() && put.unwatched(), "its end tells for the extraction too");
    let out = dir.path().join("a.txt");
    wake_until(&mut ex, &mut ctx, |ex| out.exists() && ex.puts_idle());
    assert_eq!(std::fs::read_to_string(&out).expect("put"), "inside");
    let shut = std::fs::Permissions::from_mode(0o555);
    std::fs::set_permissions(dir.path(), shut).expect("chmod");
    let shut = test_explorer(Place::Archive(zip.clone(), PathBuf::from("docs")), &mut ctx);
    assert_eq!(shut.extract_folder(), None, "a folder that takes no writes");
    assert_eq!(shut.menu_state().extract_entries, None);
    let open = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(dir.path(), open).expect("chmod");
    let listed = ex.archives.kept(&zip).expect("listed");
    let entry = listed.iter().find(|e| e.path == Path::new("docs/a.txt"));
    assert_eq!(
        std::fs::metadata(&out).expect("put").mtime(),
        entry.and_then(|e| e.modified).expect("a date")
    );
}

#[test]
fn closing_explorer_hands_the_copies_on_its_clipboard_to_the_day_old_sweep() {
    let (_dir, zip) = pack();
    let (mut ctx, mut ex) = window_at(test_ctx(), Place::Archive(zip.clone(), PathBuf::new()));
    ex.select_paths(&[zip.join("top.txt")]);
    ex.run(Command::Copy, &mut ctx);
    let copies = copying_into(&ex);
    finish_copies(&mut ex, &mut ctx);
    drop(ex);
    assert!(copies.join("top.txt").exists(), "the clipboard history may still paste them");
    let mode = std::fs::metadata(&copies).expect("kept").permissions().mode();
    assert_eq!(mode & 0o7777, 0o1700, "marked handed over");
}

/// `locked.zip` in a fresh folder, holding `a.txt` encrypted with the password `pw`.
fn locked() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let d = dir.path();
    d.file("a.txt", "secret");
    let made = std::process::Command::new("bsdtar")
        .current_dir(d)
        .args(["--options", "zip:encryption=zipcrypt", "--passphrase", "pw"])
        .args(["-a", "-cf", "locked.zip", "a.txt"])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    std::fs::remove_file(d.join("a.txt")).expect("rm");
    let zip = d.join("locked.zip");
    (dir, zip)
}

/// Types `typed` into the password box up and presses Enter.
fn give_password(ex: &mut Explorer, typed: &str, ctx: &mut Ctx) {
    type_in(ex, typed, ctx);
    ex.dialog_event(Event::Key(key_in(keysym::RETURN)), ctx);
}

/// Types `typed` into the field of the box up that has the focus.
fn type_in(ex: &mut Explorer, typed: &str, ctx: &mut Ctx) {
    for ch in typed.chars() {
        let key = repriseapp::KeyInput::pressed(
            ch as u32,
            Some(&ch.to_string()),
            repriseapp::Mods::default(),
        );
        ex.dialog_event(Event::Key(key), ctx);
    }
}

/// The status line of the password box up, and what it opens.
fn password_box(ex: &Explorer) -> Option<(String, &Unlocks)> {
    let Some(Dialog::Unlock(u, unlocks)) = ex.dialog() else {
        return None;
    };
    let status = u.form.label("status").unwrap_or_default().to_string();
    Some((status, unlocks))
}

#[test]
fn a_wrong_passphrase_of_a_disk_image_keeps_its_box_and_cancel_tells_the_job() {
    use reprisefs::udisks::{Error, ErrorKind, Mounting};
    use std::sync::atomic::{AtomicBool, Ordering};
    let (mut ctx, mut ex) = window_at(glass(false), Place::Home);
    let cancelled = std::sync::Arc::new(AtomicBool::new(false));
    let u = repriseapp::unlock::Unlock::open("/d/a.img".into(), "a.img", &mut ctx);
    let unlocks = Unlocks::Image("/d/a.img".into(), Some(cancelled.clone()));
    ex.raise(Dialog::Unlock(Box::new(u), unlocks));
    let refused = Error {
        kind: ErrorKind::Locked,
        message: "Failed to activate device: Incorrect passphrase".into(),
        came_off: Vec::new(),
        stuck: None,
        programs: Vec::new(),
    };
    ex.unlocked("/d/a.img", ("a.img", Mounting::Image), Err(refused), &mut ctx);
    assert!(
        matches!(password_box(&ex), Some((s, Unlocks::Image(_, None))) if s == "The passphrase is not correct.")
    );
    if let Some(Dialog::Unlock(_, Unlocks::Image(_, running))) = ex.dialogs.up_mut() {
        *running = Some(cancelled.clone());
    }
    ex.dismiss_up(&mut ctx);
    assert!(ex.dialog().is_none() && cancelled.load(Ordering::Relaxed));
}

/// The box up and the extract job's state, for a wait that ran out.
fn up(ex: &Explorer) -> String {
    let dialog = match ex.dialog() {
        None => "no box".to_owned(),
        Some(Dialog::Message { title, text, .. }) => format!("box {title:?}: {text:?}"),
        Some(Dialog::Unlock(..)) => format!("password box {:?}", password_box(ex).map(|b| b.0)),
        Some(_) => "another box".to_owned(),
    };
    let job = (ex.extracting.as_ref()).map(|e| e.job.meter().snapshot());
    format!("{dialog}, {} boxes behind, job {job:?}", ex.boxes_waiting())
}

#[test]
fn an_encrypted_zip_asks_its_password_until_one_opens_it_then_not_again_in_the_window() {
    let (dir, zip) = locked();
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.event(crate::MAIN, Event::Focus(true), &mut ctx);
    ex.focus = Focus::Address;
    let typed = zip.to_string_lossy().into_owned();
    ex.address_event(reprisekit::controls::addressbar::Event::Navigate(typed), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| password_box(ex).is_some());
    assert!(names(&ex).is_empty());
    assert!(
        matches!(password_box(&ex), Some((s, Unlocks::Open { zip: z, .. })) if s.is_empty() && *z == zip)
    );
    assert_eq!(ex.focus, Focus::View, "the address was read");
    give_password(&mut ex, "nope", &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        password_box(ex).is_some_and(|(s, _)| s == "The password is not correct.")
    });
    give_password(&mut ex, "pw", &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| names(ex) == ["a.txt"]);
    assert!(ex.dialog().is_none());
    assert!(!ex.menu_state().into_zip, "an opened password zip takes no pastes");

    ex.app_index = opener_index();
    ex.select_paths(&[zip.join("a.txt")]);
    let reply = ex.open_selected(&mut ctx);
    let copy = (reply.spawn.iter().flatten())
        .map(PathBuf::from)
        .find(|p| p.file_name() == Some("a.txt".as_ref()))
        .expect("the opener gets the copy");
    assert_eq!(std::fs::read_to_string(&copy).expect("copied"), "secret");

    ex.run(Command::Up, &mut ctx);
    ex.go(Place::Archive(zip.clone(), PathBuf::new()), &mut ctx);
    assert_eq!(names(&ex), ["a.txt"]);
    assert!(ex.dialog().is_none());
}

#[test]
fn delete_in_an_opened_password_zip_says_it_is_password_protected() {
    let (dir, zip) = locked();
    let before = std::fs::read(&zip).expect("read");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.event(crate::MAIN, Event::Focus(true), &mut ctx);
    ex.go(Place::Archive(zip.clone(), PathBuf::new()), &mut ctx);
    give_password(&mut ex, "pw", &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| names(ex) == ["a.txt"]);
    ex.select_paths(&[zip.join("a.txt")]);
    for erase in [false, true] {
        ex.run(Command::Delete { erase }, &mut ctx);
        match ex.dialog() {
            Some(Dialog::Message { title, text, .. }) => {
                assert_eq!(title, "Error Deleting File or Folder");
                assert_eq!(text, "Cannot update locked.zip: it is password-protected.");
            }
            _ => panic!("the password-protected box, erase {erase}"),
        }
        ex.dismiss_up(&mut ctx);
    }
    assert_eq!(std::fs::read(&zip).expect("read"), before);
}

#[test]
fn the_password_box_waits_for_the_window_to_first_hold_the_keyboard() {
    let (dir, zip) = locked();
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.go(Place::Archive(zip, PathBuf::new()), &mut ctx);
    assert!(ex.dialog().is_none(), "no box while another window has the keyboard");
    ex.event(crate::MAIN, Event::Focus(true), &mut ctx);
    assert!(password_box(&ex).is_some());
}

#[test]
fn a_cancel_during_the_check_lets_its_answer_go_also_with_the_box_up_again() {
    let (dir, zip) = locked();
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.event(crate::MAIN, Event::Focus(true), &mut ctx);
    ex.go(Place::Archive(zip.clone(), PathBuf::new()), &mut ctx);
    give_password(&mut ex, "pw", &mut ctx);
    ex.dialog_event(Event::Key(key_in(keysym::ESCAPE)), &mut ctx);
    assert!(ex.dialog().is_none());
    ex.ask_zip_key_again(&mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    assert!(matches!(password_box(&ex), Some((s, Unlocks::Open { .. })) if s.is_empty()));
    assert!(names(&ex).is_empty());
    assert!(ex.archives.wants_key(&zip), "the window keeps no password");
}

#[test]
fn a_narrowing_miss_over_a_locked_zip_searches_again_from_the_root() {
    // The no-match note replaces the password note, so its button never asks for the password.
    let (dir, zip) = locked();
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.search_run = |q, _| Ok(vec![q.root.join(format!("{}.txt", q.text))].into());
    ex.event(crate::MAIN, Event::Focus(true), &mut ctx);
    ex.go(Place::Archive(zip, PathBuf::new()), &mut ctx);
    ex.dialog_event(Event::Key(key_in(keysym::ESCAPE)), &mut ctx);
    ex.search_focus();
    ex.navrow.search.key(reprisekit::textedit::EditKey::Insert("abc".into()));
    let t0 = std::time::Instant::now();
    ex.follow_search_text(t0, &mut ctx);
    ex.follow_search_text(t0 + crate::search::NARROW_AFTER, &mut ctx);
    let note = ex.sv.note.as_ref().expect("the view's note");
    assert_eq!(note.text, "No items match your search.");

    ex.event(crate::MAIN, alt('c'), &mut ctx);
    assert!(password_box(&ex).is_none());
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert_eq!(ex.place, Place::Folder(PathBuf::from("/")));
    assert_eq!(names(&ex), ["abc.txt"]);
}

#[test]
fn a_cancelled_password_box_leaves_a_note_whose_button_asks_again() {
    let (dir, zip) = locked();
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.event(crate::MAIN, Event::Focus(true), &mut ctx);
    ex.go(Place::Archive(zip, PathBuf::new()), &mut ctx);
    assert!(password_box(&ex).is_some());
    ex.dialog_event(Event::Key(key_in(keysym::ESCAPE)), &mut ctx);
    assert!(ex.dialog().is_none());
    let note = ex.sv.note.as_ref().expect("the view's note");
    assert_eq!(note.text, "This folder is password-protected.");
    assert_eq!(note.labels, ["Enter &Password..."]);
    // A reader's Click is a press and a release at the node's middle.
    use reprisekit::access::accesskit::{Action, Role};
    let mut tree = reprisekit::access::Tree::window("", ctx.size);
    crate::window::access(&ex, &mut tree, &ctx);
    let id = (tree.find(Role::Button, "Enter Password...")).expect("a reader hears the button");
    let node = tree.get(id).unwrap();
    assert!(node.supports_action(Action::Click));
    let b = node.bounds().unwrap();
    let (x, y) = (((b.x0 + b.x1) / 2.0) as i32, ((b.y0 + b.y1) / 2.0) as i32);
    ex.event(crate::MAIN, press_at(x, y, 5000), &mut ctx);
    assert!(password_box(&ex).is_none(), "the button acts on its release");
    ex.event(crate::MAIN, release_at(x, y), &mut ctx);
    assert!(password_box(&ex).is_some());
    ex.dialog_event(Event::Key(key_in(keysym::ESCAPE)), &mut ctx);
    ex.focus = crate::Focus::View;
    ex.event(crate::MAIN, Event::Key(key_in(keysym::RETURN)), &mut ctx);
    assert!(password_box(&ex).is_some());
    ex.dialog_event(Event::Key(key_in(keysym::ESCAPE)), &mut ctx);
    ex.event(crate::MAIN, alt('e'), &mut ctx);
    assert!(password_box(&ex).is_none(), "Alt+E is the Edit menu's");
    ex.event(crate::MAIN, Event::Key(key_in(keysym::ESCAPE)), &mut ctx);
    ex.event(crate::MAIN, alt('p'), &mut ctx);
    assert!(password_box(&ex).is_some(), "Alt+P is the button's access key");
}

#[test]
fn extract_all_of_an_encrypted_zip_asks_its_password_until_one_opens_it() {
    let (dir, zip) = locked();
    let to = dir.folder("to");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.extract_into(vec![zip], to.clone(), &mut ctx);
    let asked = |ex: &Explorer, status: &str| matches!(password_box(ex), Some((s, Unlocks::Extract(_))) if s == status);
    wake_until_seen(&mut ex, &mut ctx, |ex| asked(ex, ""), up);
    assert_eq!(ex.parent_of(ex.dialog_win()), crate::MAIN);
    ex.extracting.as_mut().expect("the extraction").progress.show_unwatched();
    give_password(&mut ex, "nope", &mut ctx);
    let wrong = |ex: &Explorer| asked(ex, "The password is not correct.");
    wake_until_seen(&mut ex, &mut ctx, wrong, up);
    assert_eq!(ex.parent_of(ex.dialog_win()), crate::copydlg::EXTRACT, "over its job's window");
    give_password(&mut ex, "pw", &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert_eq!(std::fs::read_to_string(to.join("locked/a.txt")).expect("extracted"), "secret");
}

#[test]
fn the_close_box_of_a_password_box_leaves_out_that_zip_alone() {
    let (dir, zip) = locked();
    let (to, plain) = (dir.path().join("to"), dir.path().join("plain.zip"));
    std::fs::create_dir(&to).expect("mkdir");
    dir.file("b.txt", "open");
    let mut pack = std::process::Command::new("bsdtar");
    pack.current_dir(dir.path()).args(["-a", "-cf", "plain.zip", "b.txt"]);
    assert!(pack.status().expect("bsdtar runs").success());
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.extract_into(vec![zip, plain], to.clone(), &mut ctx);
    wake_until_seen(&mut ex, &mut ctx, |ex| password_box(ex).is_some(), up);
    ex.dialog_event(Event::CloseRequest, &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert!(message(&ex).is_none(), "{:?}", message(&ex));
    assert!(!to.join("locked").exists());
    assert_eq!(std::fs::read_to_string(to.join("plain/b.txt")).expect("extracted"), "open");
}

/// Types `first` and `again` into Add a Password's two fields and presses Enter.
fn give_twice(ex: &mut Explorer, first: &str, again: &str, ctx: &mut Ctx) {
    type_in(ex, first, ctx);
    ex.dialog_event(Event::Key(key_in(keysym::TAB)), ctx);
    type_in(ex, again, ctx);
    ex.dialog_event(Event::Key(key_in(keysym::RETURN)), ctx);
}

/// Add a Password... on `zip`, in a window on its folder, until its box is up.
fn adding_password(zip: &std::path::Path, ctx: &mut Ctx) -> Explorer {
    let mut ex = rekeying(zip, Rekey::Add, ctx);
    wake_until(
        &mut ex,
        ctx,
        |ex| matches!(password_box(ex), Some((_, Unlocks::NewKey { zip: z, old: None })) if z == zip),
    );
    ex
}

/// `rekey`'s row on `zip`, in a window on its folder.
fn rekeying(zip: &std::path::Path, rekey: Rekey, ctx: &mut Ctx) -> Explorer {
    let dir = zip.parent().expect("a folder").to_path_buf();
    let mut ex = test_explorer(Place::Folder(dir), ctx);
    ex.select_paths(&[zip.to_path_buf()]);
    // The menu that offers the command read the mime-apps lists.
    let _ = ex.defaults(ctx);
    ex.run(Command::Password(rekey), ctx);
    ex
}

/// Waits for the box asking the old password of `zip`, its status line saying `status`.
fn old_key_box(ex: &mut Explorer, zip: &std::path::Path, status: &str, ctx: &mut Ctx) {
    wake_until(
        ex,
        ctx,
        |ex| matches!(password_box(ex), Some((s, Unlocks::OldKey { zip: z, .. })) if z == zip && s == status),
    );
}

/// The message box up: its title and text.
fn message(ex: &Explorer) -> Option<(&str, &str)> {
    match ex.dialog() {
        Some(Dialog::Message { title, text, .. }) => Some((title, text)),
        _ => None,
    }
}

/// Whether `typed` opens `inner` of `zip` to `want`, by bsdtar.
fn opens_with(zip: &std::path::Path, typed: Option<&str>, inner: &str, want: &[u8]) -> bool {
    let mut cmd = std::process::Command::new("bsdtar");
    cmd.arg("-xOf").arg(zip).stdin(std::process::Stdio::null());
    if let Some(typed) = typed {
        cmd.args(["--passphrase", typed]);
    }
    let out = cmd.arg(inner).output().expect("bsdtar runs");
    out.status.success() && out.stdout == want
}

#[test]
fn add_a_password_refuses_two_that_differ_then_encrypts_the_zip_with_the_one_typed_twice() {
    let (_dir, zip) = pack();
    let before = std::fs::read(&zip).expect("read");
    let mut ctx = test_ctx();
    let mut ex = adding_password(&zip, &mut ctx);
    give_twice(&mut ex, "pw", "px", &mut ctx);
    assert!(
        password_box(&ex).is_some_and(|(s, _)| s == "The passwords do not match. Type them again.")
    );
    assert!(ex.extracting.is_none());
    assert_eq!(std::fs::read(&zip).expect("read"), before);

    give_twice(&mut ex, "pw", "pw", &mut ctx);
    assert!(ex.dialog().is_none());
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert!(reprisefs::archive::zip_encrypted(&zip));
    let out = std::process::Command::new("bsdtar")
        .arg("-xOf")
        .arg(&zip)
        .args(["--passphrase", "pw", "top.txt"])
        .output()
        .expect("bsdtar runs");
    assert!(out.status.success());
    assert_eq!(out.stdout, b"top");
}

#[test]
fn a_cancelled_add_a_password_writes_nothing_and_a_zip_with_one_says_so() {
    let (_dir, zip) = pack();
    let before = std::fs::read(&zip).expect("read");
    let mut ctx = test_ctx();
    let mut ex = adding_password(&zip, &mut ctx);
    type_in(&mut ex, "pw", &mut ctx);
    ex.dialog_event(Event::Key(key_in(keysym::ESCAPE)), &mut ctx);
    assert!(ex.dialog().is_none() && ex.extracting.is_none());
    assert_eq!(std::fs::read(&zip).expect("read"), before);

    let (_dir, locked) = locked();
    let mut ex = rekeying(&locked, Rekey::Add, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        message(ex).is_some_and(|m| {
            m == ("Add Password", "Cannot add a password to locked.zip: it already has a password.")
        })
    });
}

#[test]
fn add_a_password_refuses_a_zip_with_nothing_to_protect_before_asking_for_one() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let empty = dir.file("Empty.zip", reprisefs::zipwrite::EMPTY_ZIP);
    let mut ctx = test_ctx();
    let mut ex = rekeying(&empty, Rekey::Add, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| message(ex).is_some());
    assert_eq!(
        message(&ex),
        Some((
            "Add Password",
            "Cannot add a password to Empty.zip: it holds no files with anything in them for a password to protect."
        ))
    );
    assert!(ex.extracting.is_none());
}

#[test]
fn remove_password_asks_until_the_old_one_opens_the_zip_then_writes_it_plain() {
    let (_dir, zip) = locked();
    let before = std::fs::read(&zip).expect("read");
    let mut ctx = test_ctx();
    let mut ex = rekeying(&zip, Rekey::Remove, &mut ctx);
    old_key_box(&mut ex, &zip, "", &mut ctx);
    give_password(&mut ex, "nope", &mut ctx);
    old_key_box(&mut ex, &zip, "The password is not correct.", &mut ctx);
    assert!(ex.extracting.is_none());
    assert_eq!(std::fs::read(&zip).expect("read"), before);

    give_password(&mut ex, "pw", &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.extracting.is_some());
    assert!(ex.dialog().is_none());
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert!(!reprisefs::archive::zip_encrypted(&zip));
    assert!(opens_with(&zip, None, "a.txt", b"secret"));
}

#[test]
fn a_password_added_or_removed_leaves_undo_nothing_from_before_it_to_reach() {
    fn with_new(ex: &mut Explorer, ctx: &mut Ctx, made: &std::path::Path) {
        std::fs::create_dir(made).expect("mkdir");
        let entry = reprisefs::undo::Undoable::New(made.into(), reprisefs::undo::item_id(made));
        ex.record_undos(ctx, move |u| u.push(entry));
        wake_until(ex, ctx, |ex| ex.undo == Some(reprisefs::undo::Label::New));
    }
    let (dir, zip) = pack();
    let mut ctx = test_ctx();
    let mut ex = adding_password(&zip, &mut ctx);
    with_new(&mut ex, &mut ctx, &dir.path().join("before-add"));
    give_twice(&mut ex, "pw", "pw", &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.undo_edits_pending == 0);
    assert!(reprisefs::archive::zip_encrypted(&zip));
    assert_eq!(ex.undo, None, "Add a Password... clears the history");

    let mut ex = rekeying(&zip, Rekey::Remove, &mut ctx);
    let made = dir.path().join("before-remove");
    with_new(&mut ex, &mut ctx, &made);
    old_key_box(&mut ex, &zip, "", &mut ctx);
    give_password(&mut ex, "pw", &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.extracting.is_some());
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.undo_edits_pending == 0);
    assert!(!reprisefs::archive::zip_encrypted(&zip));
    assert_eq!(ex.undo, None, "Remove Password... clears the history");
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(made.is_dir(), "the entry from before the password job is gone");
}

#[test]
fn change_password_asks_the_old_one_then_the_new_one_twice() {
    let (_dir, zip) = locked();
    let mut ctx = test_ctx();
    let mut ex = rekeying(&zip, Rekey::Change, &mut ctx);
    old_key_box(&mut ex, &zip, "", &mut ctx);
    give_password(&mut ex, "pw", &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        matches!(password_box(ex), Some((_, Unlocks::NewKey { old: Some(_), .. })))
    });
    give_twice(&mut ex, "new", "new", &mut ctx);
    assert!(ex.dialog().is_none());
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert!(opens_with(&zip, Some("new"), "a.txt", b"secret"));
    assert!(!opens_with(&zip, Some("pw"), "a.txt", b"secret"));
}

#[test]
fn a_change_password_job_that_fails_says_so_in_a_box_titled_for_changing_it() {
    let (_dir, zip) = locked();
    let mut ctx = test_ctx();
    let mut ex = rekeying(&zip, Rekey::Change, &mut ctx);
    old_key_box(&mut ex, &zip, "", &mut ctx);
    give_password(&mut ex, "pw", &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        matches!(password_box(ex), Some((_, Unlocks::NewKey { .. })))
    });
    std::fs::write(&zip, reprisefs::zipwrite::EMPTY_ZIP).expect("write");
    give_twice(&mut ex, "new", "new", &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| message(ex).is_some());
    assert_eq!(
        message(&ex),
        Some(("Change Password", "Cannot change the password of locked.zip: it has no password."))
    );
}

#[test]
fn a_password_job_that_fails_says_so_in_a_box_titled_for_adding_one() {
    let (dir, zip) = pack();
    let mut ctx = test_ctx();
    let mut ex = adding_password(&zip, &mut ctx);
    std::fs::hard_link(&zip, dir.path().join("backup.zip")).expect("link");
    give_twice(&mut ex, "pw", "pw", &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| message(ex).is_some());
    assert_eq!(
        message(&ex),
        Some((
            "Add Password",
            "Cannot add a password to pack.zip: it has other links to it, which would keep it without a password."
        ))
    );
}

#[test]
fn a_cancelled_old_password_check_never_acts_on_the_box_opened_after_it() {
    let (_dir, zip) = locked();
    let before = std::fs::read(&zip).expect("read");
    let mut ctx = test_ctx();
    let mut ex = rekeying(&zip, Rekey::Remove, &mut ctx);
    old_key_box(&mut ex, &zip, "", &mut ctx);
    give_password(&mut ex, "pw", &mut ctx);
    ex.dialog_event(Event::Key(key_in(keysym::ESCAPE)), &mut ctx);
    assert!(ex.dialog().is_none());
    ex.run(Command::Password(Rekey::Remove), &mut ctx);
    old_key_box(&mut ex, &zip, "", &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    old_key_box(&mut ex, &zip, "", &mut ctx);
    assert!(ex.extracting.is_none());
    assert_eq!(std::fs::read(&zip).expect("read"), before);
}
