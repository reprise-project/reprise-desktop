use super::*;
use crate::tests::{png, test_ctx};
use reprisebus::testsession::TestDir as _;
use reprisekit::controls::shellview::Mode;
use reprisekit::textedit::keysym;

fn key(sym: u32) -> Event {
    Event::Key(repriseapp::KeyInput::pressed(
        sym,
        (sym == keysym::SPACE).then_some(" "),
        repriseapp::Mods::default(),
    ))
}

/// A helper script copying `sample` to its output, run unconfined in `dir`.
fn fake_helper(dir: &Path, sample: &Path) -> Jailed {
    let body = format!(
        "case \"$1\" in\n--font-sample) [ \"$4\" = 1 ] && cp '{0}' \"$6\" ;;\n\
         --decode-thumbnail) cp '{0}' \"$5\" ;;\nesac",
        sample.display()
    );
    let exe = reprisebus::testbus::script(dir, "helper", &body);
    Jailed {
        runner: Some(reprisefs::thumbnailers::Runner::new(
            dir,
            std::time::Duration::from_secs(60),
            reprisefs::thumbnailers::Jail::Bare,
        )),
        exe,
    }
}

#[test]
fn a_font_sample_is_drawn_by_the_helper_and_none_without_a_jail() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sample = dir.file("sample.png", png(120, 80));
    let mut jailed = fake_helper(dir.path(), &sample);
    let at = |jailed: &Jailed| {
        jailed
            .sample_of(b"not a font Explorer ever parses", (400, 300), 1)
            .map(|c| (c.width, c.height))
    };
    assert_eq!(at(&jailed), Some((120, 80)));
    jailed.runner = None;
    assert_eq!(at(&jailed), None, "no jail, no sample");
}

#[test]
fn a_jpeg_xl_or_avif_is_drawn_by_the_helper_and_none_without_a_jail() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sample = dir.file("sample.png", png(120, 80));
    let red_2x2_jxl = [
        0xff, 0x0a, 0x08, 0x10, 0xb0, 0x12, 0x08, 0x00, 0x10, 0x00, 0x30, 0x00, 0x4b, 0x18, 0x8b,
        0x15, 0xc2, 0x49, 0x41, 0x4e, 0x7f, 0x00, 0xf4, 0x07,
    ];
    let avif_head = b"\0\0\0\x14ftypavif\0\0\0\0avif\0\0\0\x08mdat";
    for (name, bytes) in [("red.png", &red_2x2_jxl[..]), ("photo.avif", &avif_head[..])] {
        let photo = dir.path().join(name);
        std::fs::write(&photo, bytes).expect("write");
        let mut jailed = fake_helper(dir.path(), &sample);
        let at = |jailed: &Jailed| {
            read_picture(&photo, jailed, (400, 300), 1).map(|c| (c.width, c.height))
        };
        assert_eq!(at(&jailed), Some((120, 80)), "{name}");
        jailed.runner = None;
        assert_eq!(at(&jailed), None, "{name}: no jail, no picture");
    }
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
    assert!(c.width <= 400 && c.height <= 300, "{}x{}", c.width, c.height);
    assert!(c.height > 200, "the sample's rows down to the 72 px pangram");
    let broken = dir.file("broken.ttf", "not a font");
    let args = ["400", "300", "1"].map(std::ffi::OsString::from);
    let args = [&args[..], &[broken.into(), out.into()]].concat();
    assert!(serve_font_sample(&args).is_err(), "a broken font has no face");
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
    let (dir, mut ex) = explorer_over(&["a.txt", "b.txt"], &mut ctx);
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
    assert!(ex.preview.is_none());
    assert!(ex.children().iter().all(|c| c.id != PREVIEW));

    ctx.theme = ctx.theme.with_text_size(200);
    std::fs::write(dir.path().join("a.txt"), b"PK\x03\x04\0\0").expect("write");
    ex.key(press_space(), &mut ctx);
    let (w, h) = filepreview::CARD;
    let sizes: Vec<_> = ex.children().iter().map(|c| (c.id, c.size)).collect();
    assert_eq!(sizes, [(PREVIEW, (2 * w, 2 * h))], "a card at 200% text");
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
    let Event::Key(k) = key(keysym::SPACE) else { unreachable!() };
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
        assert_eq!(selected.as_deref(), Some(want), "the view's selection follows");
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
    assert!(ex.preview.is_none());
    assert_eq!(reply.spawn.len(), 1);
}

fn relist(ex: &mut Explorer, n: usize, ctx: &mut Ctx) {
    ex.event(MAIN, key(keysym::F5), ctx);
    crate::tests::wake_until(ex, ctx, |ex| ex.items.len() == n);
    ex.event(MAIN, Event::Wake, ctx);
}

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
    assert_eq!(shown(&ex).as_deref(), Some("b.txt"));
    let reply = ex.event(PREVIEW, key(keysym::RETURN), &mut ctx);
    assert!(
        opened(&reply).is_some_and(|p| p.ends_with("b.txt")),
        "Enter opens b.txt, the file shown: {:?}",
        reply.spawn
    );

    ex.key(press_space(), &mut ctx);
    std::fs::remove_file(dir.path().join("a.txt")).expect("remove");
    relist(&mut ex, 1, &mut ctx);
    assert_eq!(ex.sv.selection.single(), Some(0), "b.txt stays selected, now first");
    assert_eq!(shown(&ex).as_deref(), Some("b.txt"));
    let reply = ex.event(PREVIEW, key(keysym::RETURN), &mut ctx);
    assert!(
        opened(&reply).is_some_and(|p| p.ends_with("b.txt")),
        "Enter opens b.txt at its new index: {:?}",
        reply.spawn
    );

    ex.key(press_space(), &mut ctx);
    std::fs::remove_file(dir.path().join("b.txt")).expect("remove");
    relist(&mut ex, 0, &mut ctx);
    assert!(ex.preview.is_none());
}

/// The text the preview window shows.
fn text(ex: &Explorer) -> Option<String> {
    match ex.preview.as_ref()?.qv.body() {
        Body::Text(t) => Some(t.text()),
        _ => None,
    }
}

#[test]
fn files_passed_while_a_read_is_out_are_not_read() {
    let mut ctx = test_ctx();
    let names = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"];
    let (dir, mut ex) = explorer_over(&names, &mut ctx);
    names.iter().for_each(|n| std::fs::write(dir.path().join(n), n).expect("write"));
    ex.sv.selection.set_only(Some(0));
    ex.key(press_space(), &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    let parts = crate::panereader::Parts::unhurried().held_by(&gate);
    ex.preview.as_mut().expect("up").reads = Reads::with_parts(parts, ctx.wake.clone());
    for _ in &names[1..] {
        ex.event(MAIN, key(keysym::DOWN), &mut ctx);
    }
    let started = |ex: &Explorer| ex.preview.as_ref().expect("up").reads.started;
    assert_eq!((shown(&ex).as_deref(), started(&ex)), (Some("e.txt"), 1));
    drop(closed);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
    assert_eq!((text(&ex).as_deref(), started(&ex)), (Some("e.txt"), 2), "b, then only e");
}

#[test]
fn a_held_arrow_scrolls_the_previews_text_on_until_the_release() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer_over(&["a.txt"], &mut ctx);
    std::fs::write(dir.path().join("a.txt"), "line\n".repeat(200)).expect("write");
    ex.sv.selection.set_only(Some(0));
    ex.key(press_space(), &mut ctx);
    let p = ex.preview.as_ref().expect("a preview");
    ctx.size = p.size;
    let r = Rect::new(0, 0, p.size.0, p.size.1);
    let lay = p.qv.text_layout(&p.mono, &p.metrics, r).expect("text");
    let sb = lay.vscroll.expect("200 lines overflow the window");
    let down = (sb.x + 5, sb.bottom() - 3);
    let top = |ex: &Explorer| ex.preview.as_ref().unwrap().qv.view.top;
    crate::tests::hold_arrow(ex, PREVIEW, down, &mut ctx, top);
}
