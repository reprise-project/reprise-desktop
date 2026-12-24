use super::*;

/// A search through `find`, which every system has, in place of plocate or fd.
fn find_search(
    q: &reprisefs::search::Query,
    cancel: &std::sync::atomic::AtomicBool,
) -> Option<Vec<PathBuf>> {
    let mut find = std::process::Command::new("find");
    find.arg(&q.root).arg("-print0");
    Some(reprisefs::search::collect(find, q, cancel))
}

#[test]
fn a_search_with_no_tool_says_what_it_needs_in_the_status_bar() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("report.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.search_run = |_, _| None;
    ex.run(Command::SearchFocus, &mut ctx);
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("report".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    assert!(ex.items.is_empty());
    assert_eq!(ex.status.panels[0].text, "File search needs plocate or fd.");
    press(&mut ex, keysym::ESCAPE, &mut ctx);
    assert_eq!(ex.status.panels[0].text, "1 object");
}

#[test]
fn search_for_text_opens_its_folder_searched_for_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("a")).expect("mkdir");
    std::fs::write(dir.path().join("a").join("report.txt"), "x").expect("write");
    std::fs::write(dir.path().join("other.txt"), "x").expect("write");
    let start = parse_args(
        ["--search", "--for", "report"]
            .map(std::ffi::OsString::from)
            .into_iter()
            .chain([dir.path().as_os_str().to_os_string()]),
    );
    let mut ctx = test_ctx();
    let build = |p, ctx: &mut Ctx| {
        let mut ex = test_explorer(p, ctx);
        ex.search_run = find_search;
        ex
    };
    let ex = Explorer::open(start, |d| d.is_dir(), build, &mut ctx);
    assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
    assert_eq!(ex.navrow.search.text(), "report");
    let names: Vec<&str> = ex.items.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(names, ["report.txt"]);
    assert_eq!(ex.focus, Focus::Search, "the caret stays in the field");
}

#[test]
fn a_search_lists_matches_below_the_folder_until_escape_or_a_navigation() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let deep = dir.path().join("a").join("b");
    std::fs::create_dir_all(&deep).expect("mkdir");
    std::fs::write(deep.join("report.txt"), "x").expect("write");
    std::fs::write(dir.path().join("Report-old.md"), "x").expect("write");
    std::fs::write(dir.path().join("other.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let place = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(place.clone(), &mut ctx);
    ex.search_run = find_search;
    let names = |ex: &Explorer| {
        let mut n: Vec<String> = ex.items.iter().map(|it| it.name.clone()).collect();
        n.sort();
        n
    };
    assert_eq!(names(&ex), ["Report-old.md", "a", "other.txt"]);

    ex.run(Command::SearchFocus, &mut ctx);
    assert_eq!(ex.focus, Focus::Search);
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("report".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    assert_eq!(names(&ex), ["Report-old.md", "report.txt"]);
    assert_eq!(ex.focus, Focus::Search, "the caret stays in the field");
    assert_eq!(ex.place, place, "the window stays in the folder");
    let title = format!("Search results in {}", place.title());
    assert_eq!(ex.search.caption(&[]), Some(title));
    let deep_entry = ex.sv.entries.iter().find(|e| e.name == "report.txt");
    assert_eq!(
        deep_entry.map(|e| e.folder.clone()),
        Some(deep.display().to_string()),
        "In Folder names where it was found"
    );
    assert_eq!(ex.sv.fields, shellview::search_fields());

    press(&mut ex, keysym::ESCAPE, &mut ctx);
    assert_eq!(ex.search.caption(&[]), None);
    assert_eq!(names(&ex), ["Report-old.md", "a", "other.txt"]);
    assert_eq!(ex.sv.fields, shellview::details_fields());
    assert_eq!(ex.navrow.search.text(), "", "leaving the search clears it");

    ex.run(Command::SearchFocus, &mut ctx);
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("report".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    assert_eq!(names(&ex).len(), 2);
    ex.run(Command::GoTo(Place::Folder(dir.path().join("a"))), &mut ctx);
    assert_eq!(ex.search.caption(&[]), None, "a navigation ends the search");
    assert_eq!(names(&ex), ["b"]);
}

#[test]
fn a_selected_search_hit_names_its_folder_in_the_status_bar() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let deep = dir.path().join("a");
    std::fs::create_dir_all(&deep).expect("mkdir");
    std::fs::write(deep.join("notes.txt"), "x").expect("write");
    std::fs::write(dir.path().join("notes.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.search_run = find_search;
    ex.sv.set_mode(shellview::Mode::Thumbnails);
    search_for(&mut ex, "notes", &mut ctx);
    let i = (ex.items.iter())
        .position(|it| it.path.parent() == Some(deep.as_path()))
        .expect("the hit in a");
    ex.sv.selection.set_only(Some(i));
    ex.refresh_chrome(&mut ctx);
    let want = format!("In Folder: {}", deep.display());
    assert_eq!(ex.status.panels[0].text, want);
    assert_eq!(
        ex.hit_folder(&ex.items[i]),
        Some(want),
        "the infotip's first line"
    );

    press(&mut ex, keysym::ESCAPE, &mut ctx);
    let i = (ex.items.iter()).position(|it| it.name == "notes.txt");
    ex.sv.selection.set_only(i);
    ex.refresh_chrome(&mut ctx);
    assert_eq!(
        ex.status.panels[0].text, "1 object selected",
        "a folder's own listing"
    );
}

fn back_on(ex: &Explorer) -> bool {
    match &ex.toolbar.items[0] {
        reprisekit::controls::toolbar::Item::DropButton { enabled, .. }
        | reprisekit::controls::toolbar::Item::Button { enabled, .. } => *enabled,
        reprisekit::controls::toolbar::Item::Separator => panic!("Back is the first item"),
    }
}

#[test]
fn one_escape_in_the_search_field_clears_the_query_and_the_search_and_leaves_the_field() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("report.txt"), "x").expect("write");
    std::fs::write(dir.path().join("other.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.search_run = find_search;
    ex.run(Command::SearchFocus, &mut ctx);
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("report".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    ex.follow_search_text(std::time::Instant::now(), &mut ctx);
    assert_eq!(ex.items.len(), 1);
    ex.run(Command::SearchFocus, &mut ctx);

    press(&mut ex, keysym::ESCAPE, &mut ctx);
    ex.follow_search_text(std::time::Instant::now(), &mut ctx);
    assert_eq!(ex.navrow.search.text(), "");
    assert_eq!(
        ex.focus,
        Focus::View,
        "the keyboard is back on the file list"
    );
    assert_eq!(
        ex.search.caption(&[]),
        None,
        "the emptied field ends the search"
    );
    assert_eq!(ex.items.len(), 2, "the folder's listing is back");
}

#[test]
fn emptying_the_search_field_over_results_returns_to_the_folder_searched() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("a")).expect("mkdir");
    std::fs::write(dir.path().join("a").join("report.txt"), "x").expect("write");
    std::fs::write(dir.path().join("other.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let place = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(place.clone(), &mut ctx);
    ex.search_run = find_search;
    ex.run(Command::SearchFocus, &mut ctx);
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("report".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    ex.follow_search_text(std::time::Instant::now(), &mut ctx);
    assert_eq!(ex.items.len(), 1, "the deep hit alone");

    ex.run(Command::SearchFocus, &mut ctx);
    press(&mut ex, keysym::BACKSPACE, &mut ctx);
    assert_eq!(ex.navrow.search.text(), "");
    ex.follow_search_text(std::time::Instant::now(), &mut ctx);
    assert_eq!(ex.search.caption(&[]), None, "the search is over");
    assert_eq!(ex.place, place);
    let mut names: Vec<_> = ex.items.iter().map(|it| it.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["a", "other.txt"], "the folder searched is back");
}

#[test]
fn back_over_search_results_returns_to_the_folder_searched() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    std::fs::write(sub.join("report.txt"), "x").expect("write");
    std::fs::write(sub.join("other.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.search_run = find_search;
    assert!(!back_on(&ex));
    ex.run(Command::SearchFocus, &mut ctx);
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("report".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    assert_eq!(ex.items.len(), 1);
    assert!(back_on(&ex), "Back leaves the results");

    ex.run(Command::Back, &mut ctx);
    assert_eq!(ex.search.caption(&[]), None);
    assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
    assert_eq!(ex.items.len(), 1, "the folder's own listing: sub");
    assert_eq!(ex.navrow.search.text(), "");
    assert!(!back_on(&ex), "no history before the folder");

    ex.run(Command::GoTo(Place::Folder(sub.clone())), &mut ctx);
    ex.run(Command::SearchFocus, &mut ctx);
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("report".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    ex.run(Command::Back, &mut ctx);
    assert_eq!(
        ex.place,
        Place::Folder(sub),
        "the folder searched, not the one before"
    );
    assert_eq!(ex.items.len(), 2);
    assert!(back_on(&ex));
}

#[test]
fn backs_drop_over_search_results_with_no_history_offers_the_folder_searched() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("report.txt"), "x").expect("write");
    std::fs::write(dir.path().join("other.txt"), "x").expect("write");
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ctx = test_ctx();
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.search_run = find_search;
    assert_eq!(ex.back_rows(), [], "no results and no history");
    ex.run(Command::SearchFocus, &mut ctx);
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("report".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    assert_eq!(ex.items.len(), 1);

    let rows = ex.back_rows();
    assert_eq!(rows, [(ex.title_of(&here), Command::Back)]);
    ex.run(rows[0].1.clone(), &mut ctx);
    assert_eq!(ex.search.caption(&[]), None, "the row leaves the results");
    assert_eq!(ex.place, here);
    assert_eq!(ex.items.len(), 2, "the folder's own listing");
    assert_eq!(ex.back_rows(), []);
}

#[test]
fn backs_drop_over_search_results_puts_the_folder_searched_above_the_history() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a"), dir.path().join("a/b"));
    std::fs::create_dir_all(&b).expect("mkdir");
    std::fs::write(b.join("report.txt"), "x").expect("write");
    let places = [dir.path(), &a, &b].map(|p| Place::Folder(p.to_path_buf()));
    let mut ctx = test_ctx();
    let mut ex = test_explorer(places[0].clone(), &mut ctx);
    ex.search_run = find_search;
    ex.run(Command::GoTo(places[1].clone()), &mut ctx);
    ex.run(Command::GoTo(places[2].clone()), &mut ctx);
    ex.run(Command::SearchFocus, &mut ctx);
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert("report".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    assert!(ex.search.caption(&[]).is_some());

    let rows = ex.back_rows();
    assert_eq!(
        rows,
        [
            (ex.title_of(&places[2]), Command::Back),
            (ex.title_of(&places[1]), Command::Go(1)),
            (ex.title_of(&places[0]), Command::Go(2)),
        ]
    );
    ex.run(rows[1].1.clone(), &mut ctx);
    assert_eq!(ex.search.caption(&[]), None);
    assert_eq!(ex.place, places[1], "the row's folder, one step back");
}

fn search_for(ex: &mut Explorer, text: &str, ctx: &mut Ctx) {
    ex.run(Command::SearchFocus, ctx);
    ex.navrow.search.clear();
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert(text.into()));
    press(ex, keysym::RETURN, ctx);
    assert!(ex.search.caption(&[]).is_some(), "results for {text} shown");
}

/// A folder in Thumbnails holding `a/f1.txt` and `b/f1.txt`, its view saved.
fn thumbnails_with_twins(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    for sub in ["a", "b"] {
        std::fs::create_dir(dir.path().join(sub)).expect("mkdir");
        std::fs::write(dir.path().join(sub).join("f1.txt"), "x").expect("write");
    }
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    ex.search_run = find_search;
    ex.run(Command::Mode(shellview::Mode::Thumbnails), ctx);
    (dir, ex)
}

#[test]
fn search_results_open_in_details_and_a_view_picked_over_them_is_not_saved() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = thumbnails_with_twins(&mut ctx);
    search_for(&mut ex, "f1", &mut ctx);
    assert_eq!(ex.sv.mode, shellview::Mode::Details);
    assert_eq!(ex.sv.fields, shellview::search_fields(), "with In Folder");

    ex.run(Command::Mode(shellview::Mode::List), &mut ctx);
    assert_eq!(ex.sv.mode, shellview::Mode::List);
    search_for(&mut ex, "f", &mut ctx);
    assert_eq!(ex.sv.mode, shellview::Mode::List, "a new search keeps it");
    assert_eq!(ex.settings.view.as_deref(), Some("thumbnails"));

    press(&mut ex, keysym::ESCAPE, &mut ctx);
    assert_eq!(ex.search.caption(&[]), None);
    assert_eq!(ex.sv.mode, shellview::Mode::Thumbnails);
    assert_eq!(ex.settings.view.as_deref(), Some("thumbnails"));
}

#[test]
fn show_in_groups_over_search_results_leaves_the_folder_searched_as_it_was_kept() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = thumbnails_with_twins(&mut ctx);
    let key = dir.path().to_string_lossy().into_owned();
    let kept = ex.settings.sorts.get(&key).cloned();
    assert!(
        kept.as_ref().is_some_and(|f| !f.groups),
        "its view, no groups"
    );
    search_for(&mut ex, "f1", &mut ctx);
    ex.run(Command::ShowInGroups, &mut ctx);
    assert_eq!(ex.settings.sorts.get(&key), kept.as_ref());
}

#[test]
fn a_navigation_or_a_tab_out_of_search_results_keeps_the_folders_view() {
    use shellview::Mode;
    let mut ctx = test_ctx();
    let (dir, mut ex) = thumbnails_with_twins(&mut ctx);
    let a = Place::Folder(dir.path().join("a"));
    ex.run(Command::GoTo(a.clone()), &mut ctx);
    ex.run(Command::Mode(Mode::Icons), &mut ctx);
    ex.run(
        Command::GoTo(Place::Folder(dir.path().to_path_buf())),
        &mut ctx,
    );
    assert_eq!(ex.sv.mode, Mode::Thumbnails);
    search_for(&mut ex, "f1", &mut ctx);
    assert_eq!(ex.sv.mode, Mode::Details);
    ex.run(Command::GoTo(a), &mut ctx);
    assert_eq!(ex.sv.mode, Mode::Icons, "the view picked in a");

    search_for(&mut ex, "f1", &mut ctx);
    assert_eq!(ex.restored().list[0].1, Mode::Icons);
    ex.run(Command::NewTab, &mut ctx);
    assert_eq!(ex.sv.mode, Mode::Icons, "the new tab's");
    ex.switch_tab(0, &mut ctx);
    assert_eq!(ex.sv.mode, Mode::Icons, "the first tab's");
}

#[test]
fn a_view_picked_in_one_tab_shows_in_another_on_the_same_folder() {
    use shellview::Mode;
    let mut ctx = test_ctx();
    let (_dir, mut ex) = thumbnails_with_twins(&mut ctx);
    ex.run(Command::NewTab, &mut ctx);
    ex.run(Command::Mode(Mode::List), &mut ctx);
    ex.switch_tab(0, &mut ctx);
    assert_eq!(ex.sv.mode, Mode::List);
}

#[test]
fn new_folder_over_search_results_ends_the_search_and_renames_it_in_its_folder() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("notes.txt"), "x").expect("write");
    std::fs::create_dir(dir.path().join("New Folder")).expect("mkdir");
    let mut ctx = test_ctx();
    let place = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(place.clone(), &mut ctx);
    ex.search_run = find_search;
    search_for(&mut ex, "notes", &mut ctx);
    assert_eq!(ex.items.len(), 1, "notes.txt alone");

    ex.run(Command::NewFolder, &mut ctx);
    assert_eq!(ex.search.caption(&[]), None, "the search is over");
    assert_eq!(ex.navrow.search.text(), "");
    assert_eq!(ex.place, place);
    let made = dir.path().join("New Folder (2)");
    assert!(made.is_dir(), "named past the folder's New Folder");
    let i = ex.index_of(&made).expect("the new folder is listed");
    assert_eq!(
        ex.sv.edit.as_ref().map(|(j, _)| *j),
        Some(i),
        "its rename field"
    );
    assert_eq!(ex.items.len(), 3, "the whole folder");
    ex.finish_puts(&mut ctx);
}

/// Results for "notes" in a fresh folder holding notes.txt and a New Folder, the window's
/// listings then held on the gate returned while the test write-locks it.
fn notes_results_then_held_reads(
    ctx: &mut Ctx,
) -> (
    tempfile::TempDir,
    Explorer,
    std::sync::Arc<std::sync::RwLock<()>>,
) {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("notes.txt"), "x").expect("write");
    std::fs::create_dir(dir.path().join("New Folder")).expect("mkdir");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    ex.search_run = find_search;
    search_for(&mut ex, "notes", ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    ex.held_listings = Some(gate.clone());
    (dir, ex, gate)
}

#[test]
fn new_folder_over_search_results_waits_for_a_late_listing_of_its_folder() {
    let mut ctx = test_ctx();
    let (dir, mut ex, gate) = notes_results_then_held_reads(&mut ctx);
    let closed = gate.write().expect("lock");
    ex.run(Command::NewFolder, &mut ctx);
    assert!(
        ex.reading.as_ref().is_some_and(|r| !r.after.is_empty()),
        "the New waits on the folder's read"
    );
    drop(closed);
    ex.held_listings = None;
    let made = dir.path().join("New Folder (2)");
    wake_until(&mut ex, &mut ctx, |ex| ex.sv.edit.is_some());
    assert!(made.is_dir());
    let i = ex.index_of(&made).expect("the new folder is listed");
    assert_eq!(
        ex.sv.edit.as_ref().map(|(j, _)| *j),
        Some(i),
        "its rename field"
    );
    ex.finish_puts(&mut ctx);
}

#[test]
fn a_new_over_search_results_is_dropped_when_the_window_moves_on_before_its_listing() {
    let mut ctx = test_ctx();
    let (dir, mut ex, gate) = notes_results_then_held_reads(&mut ctx);
    let closed = gate.write().expect("lock");
    let folder = ex.place.clone();
    let elsewhere = dir.path().join("sub");
    std::fs::create_dir(&elsewhere).expect("mkdir");
    ex.run(Command::NewFolder, &mut ctx);
    assert!(
        ex.reading.as_ref().is_some_and(|r| !r.after.is_empty()),
        "the New waits on the folder's read"
    );
    drop(closed);
    ex.held_listings = None;
    ex.run(Command::GoTo(Place::Folder(elsewhere)), &mut ctx);
    ex.run(Command::GoTo(folder.clone()), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
    assert_eq!(ex.place, folder);

    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    ex.held = Some(gate);
    ex.refresh(&mut ctx);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.reading.is_none());
    ex.finish_puts(&mut ctx);
    assert!(
        !dir.path().join("New Folder (2)").exists(),
        "nothing was made"
    );
    assert!(ex.sv.edit.is_none(), "no rename field");
}

#[test]
fn a_new_waiting_on_a_listing_is_deferred_by_relists_at_most_once() {
    let mut ctx = test_ctx();
    let (dir, mut ex, gate) = notes_results_then_held_reads(&mut ctx);
    let closed = gate.write().expect("lock");
    ex.run(Command::NewFolder, &mut ctx);
    ex.run(Command::NewFolder, &mut ctx);
    assert_eq!(
        ex.reading.as_ref().map(|r| r.after.len()),
        Some(1),
        "a second press while the first waits makes nothing over the results shown"
    );
    drop(closed);
    ex.held_listings = None;
    let made = dir.path().join("New Folder (2)");
    // Each relist joins the read under way before it lands.
    for _ in 0..2 {
        ex.refresh(&mut ctx);
        assert!(!made.exists(), "the New waits for a listing");
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.reading.as_ref().is_none_or(|r| !r.again)
        });
    }
    ex.finish_puts(&mut ctx);
    assert!(made.is_dir(), "the second listing ran the New");
    assert!(!dir.path().join("New Folder (3)").exists(), "once");
}

#[test]
fn every_navigation_from_search_results_empties_the_search_field() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a"), dir.path().join("a/b"));
    std::fs::create_dir_all(b.join("reports")).expect("mkdir");
    std::fs::write(b.join("report.txt"), "x").expect("write");
    let places = [dir.path(), &a, &b].map(|p| Place::Folder(p.to_path_buf()));
    let mut ctx = test_ctx();
    let mut ex = test_explorer(places[0].clone(), &mut ctx);
    ex.search_run = find_search;
    ex.run(Command::GoTo(places[1].clone()), &mut ctx);
    ex.run(Command::GoTo(places[2].clone()), &mut ctx);
    let ended = |ex: &Explorer, place: &Place, how: &str| {
        assert_eq!(ex.search.caption(&[]), None, "{how} ends the search");
        assert_eq!(&ex.place, place, "{how} lands in its folder");
        assert_eq!(ex.navrow.search.text(), "", "{how} empties the field");
    };

    search_for(&mut ex, "report", &mut ctx);
    let go = ex.back_rows()[1].1.clone();
    assert_eq!(go, Command::Go(1));
    ex.run(go, &mut ctx);
    ended(&ex, &places[1], "Back's drop");

    search_for(&mut ex, "report", &mut ctx);
    ex.run(Command::Forward, &mut ctx);
    ended(&ex, &places[2], "Forward");

    search_for(&mut ex, "report", &mut ctx);
    ex.run(Command::Up, &mut ctx);
    ended(&ex, &places[1], "Up");

    ex.run(Command::GoTo(places[2].clone()), &mut ctx);
    search_for(&mut ex, "report", &mut ctx);
    let folder = ex.items.iter().position(|it| it.name == "reports");
    ex.sv.selection.set_only(folder);
    ex.open_selected(&mut ctx);
    ended(
        &ex,
        &Place::Folder(b.join("reports")),
        "opening a folder hit",
    );
}

#[test]
fn a_refresh_over_search_results_searches_again_and_keeps_the_field() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("report.txt"), "x").expect("write");
    std::fs::write(dir.path().join("other.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.search_run = find_search;
    search_for(&mut ex, "report", &mut ctx);
    std::fs::write(dir.path().join("report-2.txt"), "x").expect("write");

    ex.run(Command::Refresh, &mut ctx);
    assert!(ex.search.caption(&[]).is_some(), "the results stay");
    assert_eq!(ex.items.len(), 2, "the new match is found");
    assert_eq!(ex.navrow.search.text(), "report");
}

fn batch_rename_form(ex: &mut Explorer) -> &mut reprisekit::controls::form::Form {
    match ex.dialogs.up_mut() {
        Some(crate::dialogs::Dialog::BatchRename(b)) => &mut b.form,
        _ => panic!("the Rename dialog is up"),
    }
}

#[test]
fn renaming_several_items_numbers_from_the_first_name_without_its_extension() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["s1.tar.gz", "s2.tar.gz"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.run(Command::SelectAll, &mut ctx);
    ex.run(Command::Rename, &mut ctx);
    crate::rename::tests::folders_read(&mut ex, &mut ctx);
    let form = batch_rename_form(&mut ex);
    assert_eq!(
        form.edit_text(reprisekit::controls::batchrename::BASE),
        "s1"
    );
}

/// Search results list several folders: renaming a hit to a name another folder's hit wears is
/// no clash, inline or in the Rename dialog.
#[test]
fn a_row_picked_in_the_rename_preview_stays_picked() {
    use reprisekit::controls::batchrename::{FIND, PREVIEW, WITH};
    use reprisekit::controls::form::{Control, Event};
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.run(Command::SelectAll, &mut ctx);
    ex.run(Command::Rename, &mut ctx);
    crate::rename::tests::folders_read(&mut ex, &mut ctx);
    for (id, text) in [(FIND, "a"), (WITH, "/")] {
        match batch_rename_form(&mut ex)
            .item_mut(id)
            .map(|i| &mut i.control)
        {
            Some(Control::Edit { edit, .. }) => {
                *edit = reprisekit::textedit::TextEdit::new(text, false);
            }
            _ => unreachable!(),
        }
        ex.dialog_outcome(Event::Changed(id), &mut ctx);
    }
    let picked = |ex: &mut Explorer| match &batch_rename_form(ex).item(PREVIEW).unwrap().control {
        Control::ListBox { list, .. } => list.selected,
        _ => unreachable!(),
    };
    assert_eq!(
        picked(&mut ex),
        Some(0),
        "the first name that cannot be used"
    );
    batch_rename_form(&mut ex).select_list_row(PREVIEW, 2);
    ex.dialog_outcome(Event::Changed(PREVIEW), &mut ctx);
    assert_eq!(picked(&mut ex), Some(2));
}

#[test]
fn a_hit_renamed_to_another_folders_hits_name_is_not_refused() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for d in ["a", "b"] {
        std::fs::create_dir(dir.path().join(d)).expect("mkdir");
    }
    std::fs::write(dir.path().join("a/x.txt"), "x").expect("write");
    std::fs::write(dir.path().join("b/y.txt"), "y").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.search_run = find_search;
    ex.run(Command::SearchFocus, &mut ctx);
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert(".txt".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    let x = ex
        .items
        .iter()
        .position(|it| it.name == "x.txt")
        .expect("x.txt");

    ex.sv.selection.set_only(Some(x));
    ex.run(Command::SelectAll, &mut ctx);
    ex.run(Command::Rename, &mut ctx);
    crate::rename::tests::folders_read(&mut ex, &mut ctx);
    use reprisekit::controls::batchrename::{FIND, OK, WITH};
    use reprisekit::controls::form::Control;
    for (id, text) in [(FIND, "x"), (WITH, "y")] {
        let Some(crate::dialogs::Dialog::BatchRename(b)) = ex.dialogs.up_mut() else {
            panic!("the Rename dialog is up");
        };
        if let Some(Control::Edit { edit, .. }) = b.form.item_mut(id).map(|i| &mut i.control) {
            *edit = reprisekit::textedit::TextEdit::new(text, false);
        }
        ex.dialog_outcome(reprisekit::controls::form::Event::Changed(id), &mut ctx);
    }
    let Some(crate::dialogs::Dialog::BatchRename(b)) = ex.dialog() else {
        panic!("the Rename dialog is up");
    };
    let ok = b.form.item(OK);
    assert!(
        matches!(
            ok.map(|i| &i.control),
            Some(reprisekit::controls::form::Control::Button { enabled: true, .. })
        ),
        "y.txt is free in a"
    );
    ex.take_up();

    ex.sv.selection.set_only(Some(x));
    ex.run(Command::Rename, &mut ctx);
    if let Some((_, ed)) = ex.sv.edit.as_mut() {
        *ed = reprisekit::textedit::TextEdit::new("y.txt", false);
    }
    ex.commit_rename(&mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "no clash box");
    assert!(
        dir.path().join("a/y.txt").exists(),
        "the rename was written"
    );
}

#[test]
fn extract_to_lands_a_zip_in_a_folder_named_after_it_and_selects_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let d = dir.path();
    std::fs::create_dir_all(d.join("src/docs")).expect("mkdir");
    std::fs::write(d.join("src/docs/a.txt"), "a").expect("write");
    let made = std::process::Command::new("bsdtar")
        .current_dir(d.join("src"))
        .args(["-a", "-cf", "../pack.zip", "docs"])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    std::fs::remove_dir_all(d.join("src")).expect("rm");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(d.to_path_buf()), &mut ctx);
    let zip = ex.index_of(&d.join("pack.zip")).expect("the zip is listed");
    ex.sv.selection.set_only(Some(zip));
    assert_eq!(ex.extract_label().as_deref(), Some("pack/"));

    ex.run(Command::Extract { here: false }, &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert_eq!(
        std::fs::read_to_string(d.join("pack/docs/a.txt")).expect("extracted"),
        "a"
    );
    assert_eq!(
        ex.selected_paths(),
        [d.join("pack")],
        "the new folder is selected"
    );

    ex.select_paths(&[d.join("pack.zip")]);
    ex.run(Command::Extract { here: true }, &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert!(
        d.join("docs/a.txt").exists(),
        "Extract Here lands beside the zip"
    );
}

#[test]
fn compress_to_names_the_zip_on_the_menu_and_selects_it() {
    let tmp = tempfile::tempdir().expect("a temp dir");
    let d = tmp.path().join("Work");
    std::fs::create_dir_all(d.join("v1.2/sub")).expect("mkdir");
    std::fs::write(d.join("v1.2/sub/a.txt"), "a").expect("write");
    std::fs::write(d.join("report.txt"), "r").expect("write");
    std::fs::write(d.join("report.zip"), "").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(d.clone()), &mut ctx);
    ex.select_paths(&[d.join("report.txt")]);
    assert_eq!(ex.compress_label().as_deref(), Some("report (2).zip"));
    ex.select_paths(&[d.join("v1.2")]);
    assert_eq!(ex.compress_label().as_deref(), Some("v1.2.zip"));
    ex.select_paths(&[d.join("v1.2"), d.join("report.txt")]);
    assert_eq!(ex.compress_label().as_deref(), Some("Work.zip"));
    ex.select_paths(&[d.join("report.zip")]);
    assert_eq!(ex.compress_label(), None, "a zip's menu has no Compress to");
    ex.select_paths(&[d.join("report.zip"), d.join("report.txt")]);
    assert_eq!(ex.compress_label().as_deref(), Some("Work.zip"));

    ex.select_paths(&[d.join("v1.2")]);
    ex.run(Command::Compress, &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    let zip = d.join("v1.2.zip");
    let listed = std::process::Command::new("bsdtar")
        .arg("-tf")
        .arg(&zip)
        .output()
        .expect("bsdtar runs");
    assert_eq!(
        String::from_utf8_lossy(&listed.stdout),
        "v1.2/\nv1.2/sub/\nv1.2/sub/a.txt\n"
    );
    assert_eq!(ex.selected_paths(), [zip], "the new zip is selected");
    assert_eq!(
        Explorer::compress_label(&test_explorer(Place::Computer, &mut ctx)),
        None,
        "a read-only place compresses nothing"
    );
}

#[test]
fn a_zip_that_cannot_be_written_shows_an_error_box_and_leaves_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().expect("a temp dir");
    let d = tmp.path().join("ro");
    std::fs::create_dir(&d).expect("mkdir");
    std::fs::write(d.join("a.txt"), "a").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(d.clone()), &mut ctx);
    ex.select_paths(&[d.join("a.txt")]);
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    ex.run(Command::Compress, &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    match ex.dialog() {
        Some(crate::dialogs::Dialog::Message { title, text, .. }) => {
            assert_eq!(title, "Error Compressing File");
            assert!(text.starts_with("Cannot create 'a.zip': "), "{text}");
        }
        _ => panic!("an error box is up"),
    }
    let left: Vec<_> = std::fs::read_dir(&d)
        .expect("ls")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(left, ["a.txt"]);
}

#[test]
fn about_opens_the_shared_box_with_the_explorer_name() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.run(commands::Command::About, &mut ctx);

    let children = ex.children();
    let about = children.iter().find(|c| c.id == DIALOG).expect("the box");
    assert_eq!(about.title, "About Explorer");
    assert_eq!(about.size, reprisekit::controls::aboutbox::CLIENT);
    assert!(about.fixed && about.modal);

    let Some(Dialog::About(form, _)) = ex.dialog() else {
        panic!("the About box is what is up");
    };
    let product = form.item("product").expect("the product row");
    match &product.control {
        reprisekit::controls::form::Control::Label { text, .. } => assert_eq!(text, "Explorer"),
        other => panic!("expected a label, got {other:?}"),
    }
    assert_eq!(
        form.default_button().map(|i| form.items[i].id),
        Some(reprisekit::controls::aboutbox::OK)
    );

    let esc = repriseapp::KeyInput {
        sym: reprisekit::textedit::keysym::ESCAPE,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: None,
    };
    ex.dialog_event(Event::Key(esc), &mut ctx);
    assert!(ex.dialog().is_none());
    assert!(ex.children().iter().all(|c| c.id != DIALOG));
}

#[test]
fn a_launcher_lists_runs_and_renames_by_its_name() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("a.foot.desktop");
    let bin = tempfile::tempdir().expect("a temp dir");
    let foot = crate::tests::program_in(bin.path(), "foot");
    reprisefs::apps::write_launcher(
        &path,
        &format!(
            "[Desktop Entry]\nType=Application\nName=Terminal\nExec={}\nIcon=utilities-terminal\n",
            foot.display()
        ),
    )
    .expect("write");
    std::fs::write(dir.path().join("notes.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let names: Vec<&str> = ex.sv.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["notes.txt", "Terminal"], "sorted by the shown name");
    assert!(ex.sv.entries[1].link, "the shortcut arrow");
    assert_eq!(
        reprisefs::icons::item_icon(&ex.items[1], &[], &|_| true),
        "utilities-terminal"
    );

    ex.sv.selection.set_only(Some(1));
    let reply = ex.open_selected(&mut ctx);
    assert_eq!(reply.spawn, [vec![foot.into_os_string()]]);

    ex.properties(&mut ctx);
    let p = ex.props.as_ref().expect("the sheet");
    assert_eq!(p.title(), "Terminal Properties");
    assert_eq!(
        reprisekit::controls::filesheet::typed_name(p.general()),
        "a.foot.desktop",
        "the field holds the file name"
    );
    ex.props = None;

    ex.run(Command::Rename, &mut ctx);
    let (_, ed) = ex.sv.edit.clone().expect("the box is up");
    assert_eq!(ed.text(), "Terminal");
    assert!(ed.all_selected());
    ex.sv.edit = Some((1, reprisekit::textedit::TextEdit::new("Shell", false)));
    ex.commit_rename(&mut ctx);
    assert!(path.is_file(), "the file keeps its name");
    let text = std::fs::read_to_string(&path).expect("read");
    assert!(text.contains("Name=Shell\n"), "{text}");
    assert_eq!(ex.sv.entries[1].name, "Shell");
}

/// The token the test terminal ([`test_env`]) was handed in `folder`, once it has started there.
fn terminal_token_in(folder: &Path) -> String {
    let marker = folder.join("opened-here");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !marker.exists() {
        assert!(
            std::time::Instant::now() < end,
            "the terminal opened in {folder:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::fs::read_to_string(&marker).expect("read")
}

/// Open in Terminal asks for a token and starts the config's terminal on its own in the folder
/// picked or shown once it is in, handed that token; one that came tokenless hands none.
#[test]
fn open_in_terminal_starts_the_terminal_in_the_folder_with_its_token() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    assert_eq!(ex.run(Command::OpenTerminal, &mut ctx).handoffs, 1);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(
        !dir.path().join("sub/opened-here").exists(),
        "nothing starts before the token"
    );
    hand(&mut ex, Some("first"), &mut ctx);
    assert_eq!(terminal_token_in(&dir.path().join("sub")), "first");
    assert_eq!(ex.run(Command::OpenTerminalHere, &mut ctx).handoffs, 1);
    hand(&mut ex, None, &mut ctx);
    assert_eq!(terminal_token_in(dir.path()), "none");
    assert_eq!(
        hand(&mut ex, Some("stray"), &mut ctx),
        Reply::none(),
        "a token with no start waiting starts nothing"
    );
}

#[test]
fn two_launches_asked_before_their_tokens_start_in_order_with_their_own() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::OpenTerminal, &mut ctx);
    ex.run(Command::OpenTerminalHere, &mut ctx);
    hand(&mut ex, Some("first"), &mut ctx);
    hand(&mut ex, Some("second"), &mut ctx);
    assert_eq!(terminal_token_in(&dir.path().join("sub")), "first");
    assert_eq!(terminal_token_in(dir.path()), "second");
}

#[test]
fn a_terminal_that_cannot_start_shows_why() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let gone = dir.path().join("gone");
    std::fs::create_dir(&gone).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(gone.clone()), &mut ctx);
    ex.run(Command::OpenTerminalHere, &mut ctx);
    std::fs::remove_dir(&gone).expect("rmdir");
    hand(&mut ex, Some("t"), &mut ctx);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while ex.dialog().is_none() {
        assert!(std::time::Instant::now() < end, "the error box comes up");
        std::thread::sleep(std::time::Duration::from_millis(10));
        ex.wake(&mut ctx);
    }
    match ex.take_up().expect("the error box is up") {
        crate::dialogs::Dialog::Message { text, .. } => {
            assert!(text.starts_with("Cannot run "), "{text}");
        }
        _ => panic!("a failed terminal start raises a message box"),
    }
}

/// A window closed while Open in Terminal waits for its token, or while the terminal is still
/// starting, quits only once the terminal has started.
#[test]
fn closing_waits_for_a_pending_terminal_to_start() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.run(Command::OpenTerminalHere, &mut ctx);
    assert!(!ex.close(&mut ctx).quit, "the launch waits for its token");

    let gate = Arc::new(std::sync::RwLock::new(()));
    let held = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    hand(&mut ex, Some("t"), &mut ctx);
    assert!(ex.busy(), "the terminal is still starting");
    assert!(!ex.wake(&mut ctx).quit);
    drop(held);
    ex.held = None;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !ex.wake(&mut ctx).quit {
        assert!(std::time::Instant::now() < end, "the closed window quits");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(terminal_token_in(dir.path()), "t");
}

#[test]
fn a_file_dialog_shows_the_pins_explorer_reads() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("bookmarks");
    let work = dir.path().join("Work");
    std::fs::create_dir(&work).expect("mkdir");
    reprisefs::pins::edit_at(&file, |b| b.pin(&work)).expect("pin");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Computer, &mut ctx);
    let pins = reprisefs::pins::Pins::start_at(file, || {});
    pins.wait_first(std::time::Duration::from_secs(5));
    ex.pins = Some(pins);
    let mut host = ex.dialog_host();
    let fields = repriseapp::openwith::browse_fields();
    let dlg = host.open(dir.path(), fields, reprisekit::theme::TextUnits::ONE);
    assert_eq!(dlg.places().last().map(|p| p.label.as_str()), Some("Work"));
}

/// The tree folder menu's rows take the node's folder, not the file selected in the view.
#[test]
fn the_tree_folder_menus_rows_take_the_node() {
    use reprisefs::itemmenu::Verb;
    use reprisefs::progress::Decision;
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("Reports");
    std::fs::create_dir(&sub).expect("mkdir");
    std::fs::write(sub.join("q1.txt"), "1").expect("write");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here, &mut ctx);
    ex.folders.show_hidden = true;
    ex.sv
        .selection
        .set_only(ex.index_of(&dir.path().join("a.txt")));
    ex.build_tree(&mut ctx);
    // A job's landing lists the view's folder again and the tree follows it, so each row is
    // picked from a menu opened on Reports anew.
    let menu_on_reports = |ex: &mut Explorer, ctx: &mut Ctx| {
        ex.tree_follow(&Place::Folder(sub.clone()), ctx);
        ex.node_menu(ctx);
    };
    menu_on_reports(&mut ex, &mut ctx);

    let r = ex.run(Command::Node(Verb::CopyAsPath), &mut ctx);
    let path = reprisefs::ops::shell_paths([sub.as_path()]);
    assert_eq!(r.copy, Some(path));
    let r = ex.run(Command::Node(Verb::Paste), &mut ctx);
    assert!(r.paste_files || r.paste_image, "the clipboard is asked for");
    assert!(
        matches!(&ex.paste, Some(crate::fileops::PasteTo::Folder(d)) if *d == sub),
        "the paste goes into Reports"
    );
    let zip_row = (ex.send_to.iter())
        .position(|r| r.dest == reprisefs::sendto::SendTo::Zip)
        .expect("Send To's zip row");
    for cmd in [Command::Node(Verb::Compress), Command::NodeSendTo(zip_row)] {
        menu_on_reports(&mut ex, &mut ctx);
        ex.run(cmd.clone(), &mut ctx);
        // The zip is named on a read of the folder, and starts once it lands.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while ex.extracting.is_none() {
            assert!(std::time::Instant::now() < until, "{cmd:?} starts a zip");
            std::thread::sleep(std::time::Duration::from_millis(2));
            let _ = ex.take_reads(&mut ctx);
        }
        ex.finish_extracts(Decision::Abort, &mut ctx);
    }
    for zip in ["Reports.zip", "Reports (2).zip"] {
        let listed = std::process::Command::new("bsdtar")
            .arg("-tf")
            .arg(dir.path().join(zip))
            .output()
            .expect("bsdtar runs");
        let listed = String::from_utf8_lossy(&listed.stdout);
        assert_eq!(listed, "Reports/\nReports/q1.txt\n", "{zip} holds Reports");
    }
    assert!(
        !dir.path().join("a.zip").exists(),
        "the view's a.txt is not zipped"
    );
    menu_on_reports(&mut ex, &mut ctx);
    ex.run(Command::Node(Verb::CreateShortcut), &mut ctx);
    ex.finish_puts(&mut ctx);
    let made: Vec<String> = (std::fs::read_dir(dir.path()).expect("read").flatten())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with(".zip") && n != "a.txt" && n != "Reports")
        .collect();
    assert_eq!(made.len(), 1, "one shortcut to Reports beside it: {made:?}");
}

/// The tree folder menu opens a terminal in the node's folder, and sorts the photos of one in
/// Pictures, which only such a one offers.
#[test]
fn the_tree_folder_menu_opens_a_terminal_and_sorts_photos() {
    use crate::dialogs::Dialog;
    use reprisefs::itemmenu::Verb;
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("Trip");
    std::fs::create_dir(&sub).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(sub.clone()), &mut ctx);
    for pictures in [false, true] {
        ex.roots.pictures = pictures
            .then(|| dir.path().to_path_buf())
            .into_iter()
            .collect();
        ex.open_node_menu((10, 10), false, &mut ctx);
        let m = ex.popup.as_ref().expect("the menu is up").menu();
        let offers = |v| (0..m.items().len()).any(|i| m.command(&[i]) == Command::Node(v));
        assert!(offers(Verb::OpenTerminal));
        assert_eq!(offers(Verb::SortPhotos), pictures);
    }

    let r = ex.run(Command::Node(Verb::OpenTerminal), &mut ctx);
    assert_eq!(r.handoffs, 1, "the terminal starts with a token");
    let Some(crate::Launch::Terminal(_, at, ..)) = ex.launches.back() else {
        panic!("a terminal starts");
    };
    assert_eq!(*at, sub);
    ex.run(Command::Node(Verb::SortPhotos), &mut ctx);
    assert!(matches!(ex.dialog(), Some(Dialog::SortPhotos(s)) if s.dir == sub));
}

/// F5 looks for the pinned folders again: a pinned folder made since shows as there.
#[test]
fn f5_finds_a_pinned_folder_made_since() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let later = dir.path().join("Later");
    let conf = dir.path().join("conf");
    std::fs::create_dir(&conf).expect("mkdir");
    let file = conf.join("bookmarks");
    reprisefs::pins::edit_at(&file, |b| b.pin(&later)).expect("pin");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let (changed, read) = std::sync::mpsc::channel();
    let pins = reprisefs::pins::Pins::start_at(file, move || {
        let _ = changed.send(());
    });
    let wait = std::time::Duration::from_secs(10);
    read.recv_timeout(wait).expect("the pins are read");
    ex.pins = Some(pins);
    let present = |ex: &Explorer| ex.pins.as_ref().expect("the pins").current()[0].present;
    assert!(!present(&ex), "Later is not there yet");
    std::fs::create_dir(&later).expect("mkdir");

    ex.run(Command::Refresh, &mut ctx);
    read.recv_timeout(wait).expect("the pins are read again");
    assert!(present(&ex));
}

/// The tree folder menu opens while its reads are held, and its Compress to row comes once the
/// zip's name is read.
#[test]
fn the_tree_folder_menu_opens_at_once_and_names_its_zip_once_read() {
    use reprisefs::itemmenu::Verb;
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("Reports");
    std::fs::create_dir(&sub).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(sub), &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    let waits = ex.waits.get();
    ex.open_node_menu((10, 10), false, &mut ctx);
    assert_eq!(ex.waits.get(), waits, "the menu waits on no read");
    let compress = |ex: &Explorer| {
        let m = ex.popup.as_ref().expect("the menu is up").menu();
        (0..m.items().len()).any(|i| m.command(&[i]) == Command::Node(Verb::Compress))
    };
    assert!(
        !compress(&ex),
        "no Compress to row while the zip's name is read"
    );

    drop(closed);
    ex.held = None;
    crate::tests::wake_until(&mut ex, &mut ctx, compress);
}

/// The Folders tree's Delete reads where the folder would go on a listing thread, as the list's
/// Delete does: on a mount that stopped answering it gives up with a box, and the window answers.
#[test]
fn a_folders_node_delete_on_a_mount_that_stopped_answering_gives_up() {
    use crate::dialogs::Dialog;
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("Reports");
    std::fs::create_dir(&sub).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(sub.clone()), &mut ctx);
    ex.tree.selected = ex.tree_path_of(&Place::Folder(sub.clone()));
    ex.focus = Focus::Tree;
    ex.note_node_subject();
    ex.action_deadline = std::time::Duration::from_millis(20);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());

    ex.run(Command::NodeDelete { erase: false }, &mut ctx);
    assert!(
        ex.dialog().is_none(),
        "nothing is asked while the read is out"
    );
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    let given_up = match ex.dialog() {
        Some(Dialog::Message { title, .. }) => title.clone(),
        _ => String::new(),
    };
    assert_eq!(given_up, crate::fileops::delete_title());
    assert!(sub.is_dir());

    drop(closed);
    ex.held = None;
    ex.dismiss_up(&mut ctx);
    ex.run(Command::NodeDelete { erase: false }, &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert!(
        matches!(ex.dialog(), Some(Dialog::Confirm(c)) if c.paths == [sub.clone()]),
        "an answering mount asks about the folder"
    );
}

/// The tree menu takes a node's mount point from its parent's read, never from the folder, which
/// may sit on a mount that never answers: a mount point has no folder rows and F2 opens no box.
#[test]
fn the_tree_menu_takes_a_mount_point_from_the_nodes_read() {
    use crate::foldertree::{self, Own};
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("Reports");
    std::fs::create_dir(&sub).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(sub.clone()), &mut ctx);
    let parent = ex.tree_path_of(&here).expect("the folder's node");
    let read_as = |ex: &mut Explorer, ctx: &mut Ctx, own: Own| {
        let kids = vec![(
            "Reports".into(),
            Place::Folder(sub.clone()),
            Some(false),
            own,
        )];
        let world = ex.tree_world();
        let (tree, places) = (&mut ex.tree, &mut ex.tree_places);
        foldertree::fill_with(
            tree,
            places,
            parent.clone(),
            kids,
            &world.inputs(),
            &mut ctx.icons,
        );
        ex.tree.selected = ex.tree_path_of(&Place::Folder(sub.clone()));
        ex.focus = Focus::Tree;
        ex.open_node_menu((10, 10), false, ctx);
        let popup = ex.popup.take().expect("the menu is up");
        let m = popup.menu();
        let folder_rows = (0..m.items().len()).any(|i| m.command(&[i]) == Command::NodeRename);
        press(ex, keysym::F2, ctx);
        let boxed = ex.tree.edit.take().is_some();
        (folder_rows, boxed)
    };

    assert_eq!(read_as(&mut ex, &mut ctx, Own::Mount), (false, false));
    assert_eq!(
        read_as(&mut ex, &mut ctx, Own::None),
        (true, true),
        "read again as a plain folder"
    );
}

#[test]
fn the_tree_menu_keeps_its_node_and_open_submenu_as_its_reads_land() {
    use reprisefs::itemmenu::Verb;
    use reprisekit::controls::hosted::Chain;
    use reprisekit::controls::menu::{MenuItem, MenuKey};
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("Reports");
    std::fs::create_dir(&sub).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(sub), &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.open_node_menu((10, 10), true, &mut ctx);
    let popup = ex.popup.as_mut().expect("the menu is up");
    let send_to = (popup.tree().items().iter())
        .position(|i| matches!(i, MenuItem::Entry { submenu: true, .. }))
        .expect("a Send To row");
    while popup.chain().hovered() != Some(send_to) {
        popup.key(MenuKey::Down, &ctx);
    }
    popup.key(MenuKey::Right, &ctx);
    popup.key(MenuKey::Down, &ctx);
    let lit = |ex: &Explorer| {
        let chain = ex.popup.as_ref().expect("the menu is up").chain();
        let level = chain.levels().last().expect("a level");
        let row = chain.hovered().map(|i| level.items[i].clone());
        (chain.depth(), row)
    };
    let open = lit(&ex);
    assert_eq!(open.0, 2, "Send To is open");
    ex.tree_follow(&here, &mut ctx);

    drop(closed);
    ex.held = None;
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        let m = ex.popup.as_ref().expect("the menu is up").menu();
        (0..m.items().len()).any(|i| m.command(&[i]) == Command::Node(Verb::Compress))
    });
    assert_eq!(lit(&ex), open, "Send To stays open on its lit row");
    let first = ex.popup.as_ref().expect("the menu is up").tree().items()[0].clone();
    assert!(
        matches!(first, MenuItem::Entry { enabled: false, .. }),
        "Expand is greyed for Reports, which holds no folder, not lit for its parent"
    );
}

/// A tree menu row acts on the node the menu opened on, after a refill moved the selection to its
/// parent too.
#[test]
fn a_tree_menu_row_acts_on_its_node_once_the_selection_moved_to_its_parent() {
    use reprisefs::itemmenu::Verb;
    let _guard = reprisebus::mutex::lock(&crate::tests::TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("Reports");
    std::fs::create_dir(&sub).expect("mkdir");
    let file = dir.path().join("bookmarks");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.folders.show_hidden = true;
    let pins = reprisefs::pins::Pins::start_at(file.clone(), || {});
    pins.wait_first(std::time::Duration::from_secs(5));
    ex.pins = Some(pins);
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(sub.clone()), &mut ctx);
    ex.node_menu(&mut ctx);
    ex.tree.selected = ex.tree_path_of(&here);
    assert!(ex.node_folder().is_some(), "the parent is a plain folder");

    let r = ex.run(Command::Node(Verb::CopyAsPath), &mut ctx);
    assert_eq!(r.copy, Some(reprisefs::ops::shell_paths([sub.as_path()])));
    let r = ex.run(Command::NodeCopy, &mut ctx);
    assert_eq!(r.copy_files.map(|c| c.paths), Some(vec![sub.clone()]));
    ex.run(Command::NodePin(true), &mut ctx);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while ex.favorites_busy() {
        assert!(std::time::Instant::now() < end, "the pin is written");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let marks: Vec<PathBuf> = (reprisefs::pins::load(&file).folders())
        .map(|(p, _)| p.to_path_buf())
        .collect();
    assert_eq!(marks, [sub], "Reports is pinned, not its parent");
}

/// The Recycle Bin node's Properties opens the bin's sheet after a refill moved the selection to
/// a folder, never that folder's.
#[test]
fn the_bin_nodes_properties_open_the_bins_sheet_once_the_selection_moved() {
    let _guard = reprisebus::mutex::lock(&crate::tests::TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.build_tree(&mut ctx);
    ex.tree.selected = Some(ex.tree_path_of(&Place::RecycleBin).expect("the bin's node"));
    ex.node_menu(&mut ctx);
    ex.tree_follow(&here, &mut ctx);
    assert!(ex.node_folder().is_some(), "a plain folder is selected");

    ex.run(Command::NodeProperties, &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.bin_props.is_some());
    assert!(ex.props.is_none(), "the folder's sheet stays shut");
}

/// Documents, Home and a plain folder's nodes pin from the tree menu; Computer and the Recycle
/// Bin are not folders and have no pin row.
#[test]
fn the_tree_menu_pins_and_unpins_a_nodes_folder() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("bookmarks");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.folders.show_hidden = true;
    let pins = reprisefs::pins::Pins::start_at(file.clone(), || {});
    pins.wait_first(std::time::Duration::from_secs(5));
    ex.pins = Some(pins);
    ex.build_tree(&mut ctx);
    ex.tree_follow(&here, &mut ctx);
    let pin_row = |ex: &mut Explorer, ctx: &mut Ctx| {
        let (m, _) = ex.node_menu(ctx);
        (0..m.items().len()).find_map(|i| match m.command(&[i]) {
            Command::NodePin(pin) => Some(pin),
            _ => None,
        })
    };
    let marks = || -> Vec<PathBuf> {
        let b = reprisefs::pins::load(&file);
        b.folders().map(|(p, _)| p.to_path_buf()).collect()
    };
    let select = |ex: &mut Explorer, place: &Place| {
        ex.tree.selected = Some(ex.tree_path_of(place).expect("the place's node"));
    };
    let written = |ex: &Explorer| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while ex.favorites_busy() {
            assert!(
                std::time::Instant::now() < end,
                "the pins thread writes the pin"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    for place in [Place::Computer, Place::RecycleBin] {
        select(&mut ex, &place);
        assert_eq!(pin_row(&mut ex, &mut ctx), None, "{place:?} has no pin row");
    }
    for place in [Place::Documents, Place::Home, here] {
        let Some(folder) = place.path() else {
            continue;
        };
        select(&mut ex, &place);
        assert_eq!(
            pin_row(&mut ex, &mut ctx),
            Some(true),
            "{place:?}: Pin to Places"
        );
        ex.run(Command::NodePin(true), &mut ctx);
        written(&ex);
        assert_eq!(marks(), std::slice::from_ref(&folder), "{place:?} pinned");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while pin_row(&mut ex, &mut ctx) != Some(false) {
            assert!(
                std::time::Instant::now() < end,
                "{place:?}: Unpin from Places"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        ex.run(Command::NodePin(false), &mut ctx);
        written(&ex);
        assert_eq!(marks(), Vec::<PathBuf>::new(), "{place:?} unpinned");
        while pin_row(&mut ex, &mut ctx) != Some(true) {
            assert!(std::time::Instant::now() < end, "{place:?}: unpinned");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

/// Waits until only `held` handles to `meter` are left: the job's threads have returned.
fn wait_threads_gone(meter: &Arc<reprisefs::progress::Meter>, held: usize) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while Arc::strong_count(meter) > held {
        assert!(std::time::Instant::now() < end, "the job's threads return");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Cancel pressed after an archive failed and before the failure was read: the failure and the
/// job's end arrive together, and the job ends instead of asking Skip, Retry or Cancel.
#[test]
fn an_archive_failure_read_with_the_end_of_its_cancelled_job_ends_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let d = dir.path();
    std::fs::write(d.join("broken.zip"), "not a zip").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(d.to_path_buf()), &mut ctx);
    ex.select_paths(&[d.join("broken.zip")]);
    ex.run(Command::Extract { here: false }, &mut ctx);
    let meter = ex.extracting.as_ref().expect("the job").job.meter().clone();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !meter.asking() {
        assert!(std::time::Instant::now() < end, "the archive fails");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    ex.cancel_extracts();
    wait_threads_gone(&meter, 3);

    let _ = ex.poll_extract(&mut ctx);
    assert!(ex.extracting.is_none(), "the job ended");
    assert!(!ex.holds_a_job(), "nothing asks about a job that ended");
    match ex.dialog() {
        Some(Dialog::Message { title, .. }) => assert_eq!(title, "Error Extracting File"),
        _ => panic!("the failure is shown"),
    }
}
