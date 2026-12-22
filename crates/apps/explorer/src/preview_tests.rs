use super::*;
use crate::place::Place;
use crate::tests::test_ctx;
use reprisekit::controls::shellview::Mode;
use reprisekit::textedit::keysym;

fn key(sym: u32) -> Event {
    Event::Key(repriseapp::KeyInput {
        sym,
        utf8: (sym == keysym::SPACE).then(|| " ".to_string()),
        mods: repriseapp::Mods::default(),
        edit: reprisekit::textedit::key_for(sym, false, false, None),
    })
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut c = Canvas::new(w, h);
    c.fill_rect(c.bounds(), reprisekit::theme::Color::rgb(0x20, 0x80, 0x40));
    reprisekit::raster::to_png(&c)
}

fn read_at(path: &Path, route: Route) -> Loaded {
    let jailed = Jailed {
        runner: None,
        exe: "/nonexistent".into(),
    };
    read(path, route, None, &jailed, (400, 300), 1)
}

/// A helper script copying `sample` to its output, run unconfined in `dir`.
fn fake_helper(dir: &Path, sample: &Path) -> Jailed {
    use std::os::unix::fs::PermissionsExt;
    let exe = dir.join("helper");
    let body = format!(
        "#!/bin/sh\ncase \"$1\" in\n--font-sample) [ \"$4\" = 1 ] && cp '{0}' \"$6\" ;;\n\
         --decode-thumbnail) cp '{0}' \"$5\" ;;\nesac\n",
        sample.display()
    );
    std::fs::write(&exe, body).expect("write");
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    Jailed {
        runner: Some(reprisefs::thumbnailers::Runner::new(
            dir,
            std::time::Duration::from_secs(5),
            reprisefs::thumbnailers::Jail::Bare,
        )),
        exe,
    }
}

#[test]
fn a_font_sample_is_drawn_by_the_helper_and_none_without_a_jail() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sample = dir.path().join("sample.png");
    std::fs::write(&sample, png(120, 80)).expect("write");
    let font = dir.path().join("face.ttf");
    std::fs::write(&font, "not a font Explorer ever parses").expect("write");
    let mut jailed = fake_helper(dir.path(), &sample);
    let at = |jailed: &Jailed| read(&font, Route::Font, None, jailed, (400, 300), 1);
    match at(&jailed) {
        Loaded::Picture(c) => assert_eq!((c.width, c.height), (120, 80)),
        _ => panic!("the helper's sample lands"),
    }
    jailed.runner = None;
    assert!(matches!(at(&jailed), Loaded::Nothing), "no jail, no sample");
}

#[test]
fn a_jpeg_xl_or_avif_is_drawn_by_the_helper_and_none_without_a_jail() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sample = dir.path().join("sample.png");
    std::fs::write(&sample, png(120, 80)).expect("write");
    let red_2x2_jxl = [
        0xff, 0x0a, 0x08, 0x10, 0xb0, 0x12, 0x08, 0x00, 0x10, 0x00, 0x30, 0x00, 0x4b, 0x18, 0x8b,
        0x15, 0xc2, 0x49, 0x41, 0x4e, 0x7f, 0x00, 0xf4, 0x07,
    ];
    let avif_head = b"\0\0\0\x14ftypavif\0\0\0\0avif\0\0\0\x08mdat";
    for (name, bytes) in [
        ("red.png", &red_2x2_jxl[..]),
        ("photo.avif", &avif_head[..]),
    ] {
        let photo = dir.path().join(name);
        std::fs::write(&photo, bytes).expect("write");
        let mut jailed = fake_helper(dir.path(), &sample);
        let at = |jailed: &Jailed| read(&photo, Route::Picture, None, jailed, (400, 300), 1);
        match at(&jailed) {
            Loaded::Picture(c) => assert_eq!((c.width, c.height), (120, 80), "{name}"),
            _ => panic!("{name}: the helper's picture lands"),
        }
        jailed.runner = None;
        assert!(
            matches!(at(&jailed), Loaded::Nothing),
            "{name}: no jail, no picture"
        );
    }
}

#[test]
fn a_picture_decodes_fitted_text_reads_its_head_and_the_rest_keeps_the_card() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let d = dir.path();
    std::fs::write(d.join("a.png"), png(800, 200)).expect("write");
    std::fs::write(d.join("notes.txt"), "one\ntwo\n").expect("write");
    std::fs::write(d.join("README"), "plain words").expect("write");
    std::fs::write(d.join("blob.bin"), [0u8, 1, 2, 3]).expect("write");
    std::fs::write(d.join("empty"), "").expect("write");
    std::fs::write(d.join("big.txt"), "x".repeat(TEXT_BYTES + 1000)).expect("write");
    std::fs::write(d.join("broken.png"), "not a picture").expect("write");

    match read_at(&d.join("a.png"), Route::Picture) {
        Loaded::Picture(c) => assert_eq!((c.width, c.height), (400, 100), "fitted to the max"),
        _ => panic!("a.png is a picture"),
    }
    match read_at(&d.join("notes.txt"), Route::Text) {
        Loaded::Text(t) => assert_eq!(t, "one\ntwo\n"),
        _ => panic!("notes.txt is text"),
    }
    match read_at(&d.join("README"), Route::Other) {
        Loaded::Text(t) => assert_eq!(t, "plain words", "an untyped file sniffed as text"),
        _ => panic!("README is text"),
    }
    match read_at(&d.join("big.txt"), Route::Text) {
        Loaded::Text(t) => assert_eq!(t.len(), TEXT_BYTES, "the head alone"),
        _ => panic!("big.txt is text"),
    }
    for (name, route) in [
        ("blob.bin", Route::Other),
        ("empty", Route::Other),
        ("broken.png", Route::Picture),
        ("broken.png", Route::Font),
        ("missing", Route::Text),
    ] {
        assert!(
            matches!(read_at(&d.join(name), route), Loaded::Nothing),
            "{name} keeps the card"
        );
    }
    assert!(
        matches!(read_at(d, Route::Other), Loaded::Nothing),
        "a folder is not opened"
    );
}

#[test]
fn the_font_sample_helper_writes_the_sample_inside_the_max() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("out.png");
    let tahoma = reprisekit::pins::fonts().join("tahoma.ttf");
    let args = ["400", "300", "1"].map(std::ffi::OsString::from);
    let args = [&args[..], &[tahoma.into(), out.clone().into()]].concat();
    serve_font_sample(&args).expect("a sample");
    let c = reprisekit::icontheme::png_to_canvas(&std::fs::read(&out).expect("read"), 4096)
        .expect("a PNG");
    assert!(
        c.width <= 400 && c.height <= 300,
        "{}x{}",
        c.width,
        c.height
    );
    assert!(
        c.height > 200,
        "the sample's rows down to the 72 px pangram"
    );
    let broken = dir.path().join("broken.ttf");
    std::fs::write(&broken, "not a font").expect("write");
    let args = ["400", "300", "1"].map(std::ffi::OsString::from);
    let args = [&args[..], &[broken.into(), out.into()]].concat();
    assert!(
        serve_font_sample(&args).is_err(),
        "a broken font has no face"
    );
}

#[test]
fn a_named_pipe_is_never_opened() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let fifo = dir.path().join("pipe");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    if !made.is_ok_and(|s| s.success()) {
        return;
    }
    assert!(matches!(read_at(&fifo, Route::Text), Loaded::Nothing));
}

fn explorer_over(names: &[&str], ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    for n in names {
        std::fs::write(dir.path().join(n), "text of a file").expect("write");
    }
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    ex.sv.set_mode(Mode::Details);
    (dir, ex)
}

fn shown(ex: &Explorer) -> Option<String> {
    Some(ex.preview.as_ref()?.qv.facts.name.clone())
}

#[test]
fn space_previews_the_one_selected_file_and_closes_it_again() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer_over(&["a.txt", "b.txt"], &mut ctx);
    ex.key(press_space(), &mut ctx);
    assert!(ex.preview.is_none(), "nothing selected, nothing to show");

    ex.sv.selection.select_all(2);
    ex.key(press_space(), &mut ctx);
    assert!(ex.preview.is_none(), "two selected: no preview");

    ex.sv.selection.set_only(Some(0));
    ex.key(press_space(), &mut ctx);
    assert_eq!(shown(&ex).as_deref(), Some("a.txt"));
    let child = ex.children().into_iter().find(|c| c.id == PREVIEW);
    let child = child.expect("the preview window is asked for");
    assert_eq!(child.title, "a.txt");
    assert!(!child.modal, "Explorer stays usable behind it");
    assert!(
        matches!(ex.preview.as_ref().unwrap().qv.body(), Body::Text(_)),
        "the read landed within the wait"
    );

    ex.key(press_space(), &mut ctx);
    assert!(ex.preview.is_none(), "Space in the view closes it");
    assert!(ex.children().iter().all(|c| c.id != PREVIEW));
}

#[test]
fn space_in_a_typed_name_goes_on_with_it_and_previews_where_no_entry_has_it() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer_over(&["blue", "blue hills", "red"], &mut ctx);
    let mut typed = |ex: &mut Explorer, name: &str| {
        ex.sv.typed = Default::default();
        for c in name.chars() {
            let mut k = press_space();
            k.utf8 = Some(c.to_string());
            if c != ' ' {
                k.sym = u32::from(c);
            }
            ex.key(k, &mut ctx);
        }
        let at = ex.sv.selection.picked().expect("one picked");
        ex.sv.entries[at].name.clone()
    };
    assert_eq!(typed(&mut ex, "blue h"), "blue hills");
    assert!(ex.preview.is_none());
    assert_eq!(typed(&mut ex, "red "), "red");
    assert_eq!(shown(&ex).as_deref(), Some("red"));
}

fn press_space() -> repriseapp::KeyInput {
    let Event::Key(k) = key(keysym::SPACE) else {
        unreachable!()
    };
    k
}

#[test]
fn the_arrows_in_the_preview_walk_the_views_order_and_move_its_selection() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer_over(&["a.txt", "b.txt", "c.txt"], &mut ctx);
    ex.sv.selection.set_only(Some(0));
    ex.key(press_space(), &mut ctx);

    for (sym, want) in [
        (keysym::RIGHT, "b.txt"),
        (keysym::DOWN, "c.txt"),
        (keysym::DOWN, "c.txt"),
        (keysym::LEFT, "b.txt"),
        (keysym::UP, "a.txt"),
        (keysym::END, "c.txt"),
        (keysym::HOME, "a.txt"),
    ] {
        ex.preview_event(key(sym), &mut ctx);
        assert_eq!(shown(&ex).as_deref(), Some(want), "after {sym:#x}");
        let selected = ex.sv.selection.single().map(|i| ex.items[i].name.clone());
        assert_eq!(
            selected.as_deref(),
            Some(want),
            "the view's selection follows"
        );
    }
}

#[test]
fn escape_closes_and_enter_opens_the_file_and_closes() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer_over(&["a.txt"], &mut ctx);
    ex.app_index = crate::tests::opener_index();
    ex.sv.selection.set_only(Some(0));
    ex.key(press_space(), &mut ctx);
    ex.preview_event(key(keysym::ESCAPE), &mut ctx);
    assert!(ex.preview.is_none());

    ex.key(press_space(), &mut ctx);
    let reply = ex.preview_event(key(keysym::RETURN), &mut ctx);
    assert!(ex.preview.is_none(), "Enter closes the preview");
    assert_eq!(reply.spawn.len(), 1, "and opens the file in its program");
}

/// F5, then wakes `ex` through its event loop until the listing holds `n` items.
fn relist(ex: &mut Explorer, n: usize, ctx: &mut Ctx) {
    ex.event(MAIN, key(keysym::F5), ctx);
    crate::tests::wake_until(ex, ctx, |ex| ex.items.len() == n);
    ex.event(MAIN, Event::Wake, ctx);
}

/// The file a reply's one spawn opens.
fn opened(reply: &Reply) -> Option<&Path> {
    reply.spawn.first()?.last().map(Path::new)
}

#[test]
fn preview_follows_the_selection_and_enter_opens_what_it_shows() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer_over(&["a.txt", "b.txt"], &mut ctx);
    ex.app_index = crate::tests::opener_index();
    ex.sv.selection.set_only(Some(0));
    ex.key(press_space(), &mut ctx);
    assert_eq!(shown(&ex).as_deref(), Some("a.txt"));

    ex.event(MAIN, key(keysym::DOWN), &mut ctx);
    assert_eq!(shown(&ex).as_deref(), Some("b.txt"), "the preview follows");
    let reply = ex.event(PREVIEW, key(keysym::RETURN), &mut ctx);
    assert!(
        opened(&reply).is_some_and(|p| p.ends_with("b.txt")),
        "Enter opens b.txt, the file shown: {:?}",
        reply.spawn
    );

    ex.key(press_space(), &mut ctx);
    std::fs::remove_file(dir.path().join("a.txt")).expect("remove");
    relist(&mut ex, 1, &mut ctx);
    assert_eq!(
        ex.sv.selection.single(),
        Some(0),
        "b.txt stays selected, now first"
    );
    assert_eq!(
        shown(&ex).as_deref(),
        Some("b.txt"),
        "the preview keeps b.txt"
    );
    let reply = ex.event(PREVIEW, key(keysym::RETURN), &mut ctx);
    assert!(
        opened(&reply).is_some_and(|p| p.ends_with("b.txt")),
        "Enter opens b.txt at its new index: {:?}",
        reply.spawn
    );

    ex.key(press_space(), &mut ctx);
    std::fs::remove_file(dir.path().join("b.txt")).expect("remove");
    relist(&mut ex, 0, &mut ctx);
    assert!(ex.preview.is_none(), "a listing without b.txt closes it");
}
