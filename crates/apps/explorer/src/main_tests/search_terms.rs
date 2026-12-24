use super::*;
use reprisekit::textedit::EditKey;

const GLOBS: &str = "50:image/png:*.png\n50:text/plain:*.txt\n";

/// A folder holding a small and a large picture, a text file and a subfolder, listed with types
/// read from [`GLOBS`].
fn fixture(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("small.png"), "x").expect("write");
    std::fs::write(dir.path().join("large.png"), vec![0u8; 4096]).expect("write");
    std::fs::write(dir.path().join("notes.txt"), "x").expect("write");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    std::fs::write(dir.path().join("sub").join("deep.png"), "x").expect("write");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([GLOBS]));
    ex.run(Command::Refresh, ctx);
    ex.search_run = |q, cancel| {
        let mut find = std::process::Command::new("find");
        find.arg(&q.root).arg("-print0");
        Some(reprisefs::search::collect(find, q, cancel))
    };
    (dir, ex)
}

fn names(ex: &Explorer) -> Vec<String> {
    let mut n: Vec<String> = ex.items.iter().map(|it| it.name.clone()).collect();
    n.sort();
    n
}

fn narrow_to(ex: &mut Explorer, text: &str, ctx: &mut Ctx) {
    ex.navrow.search.clear();
    ex.navrow.search.key(EditKey::Insert(text.into()));
    let t0 = std::time::Instant::now();
    ex.follow_search_text(t0, ctx);
    ex.follow_search_text(t0 + crate::search::NARROW_AFTER, ctx);
}

#[test]
fn typed_terms_narrow_the_folder_by_kind_size_and_name() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = fixture(&mut ctx);
    ex.search_focus();
    narrow_to(&mut ex, "kind:picture", &mut ctx);
    assert_eq!(names(&ex), ["large.png", "small.png"]);
    narrow_to(&mut ex, "kind:picture size:>1KB", &mut ctx);
    assert_eq!(names(&ex), ["large.png"]);
    narrow_to(&mut ex, "sm kind:picture", &mut ctx);
    assert_eq!(names(&ex), ["small.png"]);
    narrow_to(&mut ex, "kind:folder", &mut ctx);
    assert_eq!(names(&ex), ["sub"]);
    narrow_to(&mut ex, "modified:today kind:document", &mut ctx);
    assert_eq!(names(&ex), ["notes.txt"]);
}

#[test]
fn enter_searches_the_subfolders_for_what_the_terms_admit() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = fixture(&mut ctx);
    ex.search_focus();
    ex.navrow.search.key(EditKey::Insert("kind:picture".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert_eq!(names(&ex), ["deep.png", "large.png", "small.png"]);
    ex.navrow.search.clear();
    ex.navrow
        .search
        .key(EditKey::Insert("size:<1KB kind:picture".into()));
    press(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.search
            .shown()
            .is_some_and(|a| a.text.starts_with("size"))
    });
    assert_eq!(names(&ex), ["deep.png", "small.png"]);
}

#[test]
fn the_terms_list_shows_in_the_empty_field_and_types_a_term_by_keyboard_alone() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = fixture(&mut ctx);
    ex.event(crate::MAIN, Event::Focus(true), &mut ctx);
    ex.run(Command::SearchFocus, &mut ctx);
    ex.event(crate::MAIN, Event::Blink, &mut ctx);
    assert_eq!(ex.terms.list.rows(), ["Kind:", "Size:", "Date modified:"]);
    let key = |ex: &mut Explorer, sym, ctx: &mut Ctx| {
        ex.event(crate::MAIN, Event::Key(key_in(sym)), ctx);
    };
    for _ in 0..3 {
        key(&mut ex, keysym::DOWN, &mut ctx);
    }
    key(&mut ex, keysym::RETURN, &mut ctx);
    assert_eq!(ex.navrow.search.text(), "modified:");
    assert_eq!(ex.terms.list.rows()[0], "Today");
    key(&mut ex, keysym::DOWN, &mut ctx);
    key(&mut ex, keysym::RETURN, &mut ctx);
    assert_eq!(ex.navrow.search.text(), "modified:today ");
    assert_eq!(ex.focus, Focus::Search, "the keyboard stays in the field");
    assert!(ex.terms.list.is_open(), "the keys again, for the next term");

    key(&mut ex, keysym::ESCAPE, &mut ctx);
    assert!(!ex.terms.list.is_open());
    assert_eq!(
        (ex.focus, ex.navrow.search.text()),
        (Focus::Search, "modified:today "),
        "Escape closed only the list"
    );
    key(&mut ex, keysym::RETURN, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    assert_eq!(
        names(&ex),
        ["deep.png", "large.png", "notes.txt", "small.png", "sub"]
    );

    key(&mut ex, keysym::TAB, &mut ctx);
    assert!(!ex.terms.list.is_open(), "the field let go of the keyboard");
}

#[test]
fn one_escape_in_the_empty_field_leaves_it_with_the_list_showing() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = fixture(&mut ctx);
    ex.event(crate::MAIN, Event::Focus(true), &mut ctx);
    ex.run(Command::SearchFocus, &mut ctx);
    ex.event(crate::MAIN, Event::Blink, &mut ctx);
    assert!(ex.terms.list.is_open());
    ex.event(crate::MAIN, Event::Key(key_in(keysym::ESCAPE)), &mut ctx);
    assert_eq!(ex.focus, Focus::View, "the file list has the keyboard");
    assert!(!ex.terms.list.is_open());
}

#[test]
fn the_terms_list_widens_with_the_text_size() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = fixture(&mut ctx);
    ex.event(crate::MAIN, Event::Focus(true), &mut ctx);
    ex.run(Command::SearchFocus, &mut ctx);
    ex.event(crate::MAIN, Event::Blink, &mut ctx);
    let width = ex.terms.list.min_width;
    assert!(width > 0);
    ctx.theme.fonts.size_px *= 2;
    ex.event(crate::MAIN, Event::Blink, &mut ctx);
    assert!(
        ex.terms.list.min_width > width,
        "measured again at the new size"
    );
}
