use super::*;
use repriseapp::{KeyInput, Mods, PointerInput};
use reprisekit::controls::imageview::Zoom;
use reprisekit::interface::Interface;
use reprisekit::textedit::keysym;
use reprisekit::theme::FontConfig;
use std::sync::Arc;

fn test_ctx() -> Ctx {
    Ctx::new(
        Theme::default(),
        TextRenderer::load(&FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::Waker::noop(),
    )
    .with_size((320, 240))
}

/// A `w` x `h` 24-bit BMP, each pixel's red its x and green its y.
fn bmp(w: u32, h: u32) -> Vec<u8> {
    let row = (w * 3).div_ceil(4) * 4;
    let size = 54 + row * h;
    let mut b = Vec::new();
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&size.to_le_bytes());
    b.extend_from_slice(&[0, 0, 0, 0]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&w.to_le_bytes());
    b.extend_from_slice(&h.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&[0; 24]);
    for y in (0..h).rev() {
        let mut line: Vec<u8> = (0..w).flat_map(|x| [0x40, y as u8, x as u8]).collect();
        line.resize(row as usize, 0);
        b.extend_from_slice(&line);
    }
    b
}

/// A folder of pictures named `names` (each `w` x `h` from its `bmp`) and a note.
fn folder(names: &[(&str, u32, u32)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (n, w, h) in names {
        std::fs::write(dir.path().join(n), bmp(*w, *h)).unwrap();
    }
    std::fs::write(dir.path().join("notes.txt"), "not a picture").unwrap();
    dir
}

fn unopened(why: &str) -> load::Unopened {
    load::Unopened {
        why: why.into(),
        stamp: None,
    }
}

/// The viewer on `path`, its picture decoded and its folder listed on the spot.
fn opened(path: PathBuf) -> Viewer {
    let mut v = Viewer::new(Some(path));
    v.load_current();
    v.list_folder();
    v.sync_menus();
    v
}

fn key(sym: u32, mods: Mods) -> Event {
    Event::Key(KeyInput {
        sym,
        utf8: None,
        mods,
        edit: None,
    })
}

fn press(v: &mut Viewer, sym: u32, ctx: &mut Ctx) -> Reply {
    v.event(MAIN, key(sym, Mods::default()), ctx)
}

fn ctrl(v: &mut Viewer, sym: u32, ctx: &mut Ctx) -> Reply {
    let mods = Mods {
        ctrl: true,
        ..Mods::default()
    };
    v.event(MAIN, key(sym, mods), ctx)
}

fn name(v: &Viewer) -> String {
    v.folder
        .current()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[test]
fn the_arrows_home_end_and_the_wheel_walk_the_folder_in_name_order() {
    let dir = folder(&[("b10.bmp", 4, 4), ("b9.bmp", 4, 4), ("A.bmp", 4, 4)]);
    let mut v = opened(dir.path().join("b9.bmp"));
    let mut ctx = test_ctx();
    assert_eq!(
        (name(&v), v.folder.position()),
        ("b9.bmp".into(), "2 of 3".into())
    );
    press(&mut v, keysym::RIGHT, &mut ctx);
    assert_eq!(name(&v), "b10.bmp");
    press(&mut v, keysym::RIGHT, &mut ctx);
    assert_eq!(name(&v), "A.bmp", "past the last comes the first");
    press(&mut v, keysym::END, &mut ctx);
    assert_eq!(name(&v), "b10.bmp");
    press(&mut v, keysym::HOME, &mut ctx);
    assert_eq!(name(&v), "A.bmp");
    ctrl(&mut v, keysym::END, &mut ctx);
    assert_eq!(name(&v), "b10.bmp", "Ctrl+End");
    ctrl(&mut v, keysym::HOME, &mut ctx);
    assert_eq!(name(&v), "A.bmp", "Ctrl+Home");
    let wheel = |rows| {
        Event::Pointer(PointerInput::Scroll {
            x: 100,
            y: 100,
            rows,
        })
    };
    v.event(MAIN, wheel(3), &mut ctx);
    assert_eq!(name(&v), "b9.bmp");
    v.event(MAIN, wheel(-1), &mut ctx);
    assert_eq!(name(&v), "b9.bmp", "a third of a notch waits");
    v.event(MAIN, wheel(-2), &mut ctx);
    assert_eq!(name(&v), "A.bmp");
    v.event(MAIN, wheel(6), &mut ctx);
    assert_eq!(name(&v), "b10.bmp", "two notches at once, two pictures");
    v.event(MAIN, wheel(-6), &mut ctx);
    assert_eq!(v.title(), "A.bmp - Image Viewer");
    assert!(v.picture.is_some());
}

#[test]
fn a_new_picture_opens_fitted_and_unturned() {
    let dir = folder(&[("a.bmp", 600, 400), ("b.bmp", 30, 20)]);
    let mut v = opened(dir.path().join("a.bmp"));
    let mut ctx = test_ctx();
    ctrl(&mut v, u32::from(b'r'), &mut ctx);
    press(&mut v, u32::from(b'+'), &mut ctx);
    assert_eq!(v.view.turns, 1);
    press(&mut v, keysym::RIGHT, &mut ctx);
    let ask = v.questions.win().expect("the turn is asked about");
    v.event(ask, key(keysym::TAB, Mods::default()), &mut ctx);
    v.event(ask, key(keysym::RETURN, Mods::default()), &mut ctx);
    assert_eq!((v.view.zoom, v.view.turns), (Zoom::Fit, 0));
    assert_eq!(v.view.size, (30, 20));
}

#[test]
fn zoom_keys_step_fit_and_show_actual_size() {
    let dir = folder(&[("big.bmp", 1200, 900)]);
    let mut v = opened(dir.path().join("big.bmp"));
    let mut ctx = test_ctx();
    let lay = v.view_layout(&ctx);
    let fitted = lay.scale;
    assert!(fitted < 0.2 && fitted > 0.15, "{fitted}");
    assert_eq!(
        v.status_texts(&ctx)[4],
        format!("{}%", (fitted * 100.0).round())
    );
    press(&mut v, u32::from(b'+'), &mut ctx);
    assert_eq!(v.view.zoom, Zoom::Scale(0.2));
    press(&mut v, keysym::KP_SUBTRACT, &mut ctx);
    assert_eq!(v.view.zoom, Zoom::Scale(0.15));
    ctrl(&mut v, u32::from(b'0'), &mut ctx);
    assert_eq!(v.view.zoom, Zoom::Scale(1.0));
    assert_eq!(v.status_texts(&ctx)[4], "100%");
    let lay = v.view_layout(&ctx);
    assert!(lay.hscroll.is_some() && lay.vscroll.is_some());
    ctrl(&mut v, u32::from(b'1'), &mut ctx);
    assert_eq!(v.view.zoom, Zoom::Fit);
}

#[test]
fn at_scale_1_5_actual_size_shows_each_picture_pixel_on_one_device_pixel() {
    let dir = folder(&[("photo.bmp", 800, 600)]);
    let mut v = opened(dir.path().join("photo.bmp"));
    let mut ctx = test_ctx();
    ctx.size = (640, 520);
    v.follow_scale(MAIN, 2, &mut ctx);
    v.follow_fraction(MAIN, Some(1.5));
    ctrl(&mut v, u32::from(b'0'), &mut ctx);
    assert_eq!(v.status_texts(&ctx)[4], "100%");
    let mut c = Canvas::with_scale(640, 520, 2);
    ctx.at_scale(2, |ctx| v.draw(MAIN, &mut c, ctx));
    let lay = v.view_layout(&ctx);
    assert_eq!(lay.content, (800, 600), "100% is 800 x 600 device px");
    let at = v.layer(MAIN).expect("the box shows in the layer");
    assert_eq!(at, lay.view.inset(-1).intersect(&Rect::new(0, 0, 640, 520)));
    let middle = lay.view.scaled(2);
    let (mx, my) = (middle.x + middle.width / 2, middle.y + middle.height / 2);
    let hole = c.pixels[(my * c.device_size().0 as i32 + mx) as usize];
    assert_eq!(
        hole >> 24,
        0,
        "the window leaves the box clear over the layer"
    );
    let device = at.scaled_by(1.5);
    let mut layer = Canvas::new(device.width as u32, device.height as u32);
    v.draw_layer(MAIN, &mut layer, &ctx);
    let (ox, oy) = v.view.origin(&lay);
    let (x0, y0) = (ox - device.x, oy - device.y);
    let px = |x: i32, y: i32| layer.pixels[(y * device.width + x) as usize];
    let picture = lay.device_view().intersect(&Rect::new(ox, oy, 800, 600));
    for x in picture.x..picture.right() {
        let red = (px(x - device.x, y0 + 300) >> 16) & 0xFF;
        assert_eq!(
            red as i32,
            (x - ox) % 256,
            "device column {x} is one picture column"
        );
    }
    for y in picture.y..picture.bottom() {
        let green = (px(x0 + 400, y - device.y) >> 8) & 0xFF;
        assert_eq!(
            green as i32,
            (y - oy) % 256,
            "device row {y} is one picture row"
        );
    }
}

#[test]
fn the_layer_key_holds_over_a_hover_and_moves_with_the_zoom_and_the_frame() {
    let dir = folder(&[("photo.bmp", 800, 600)]);
    let mut ctx = test_ctx();
    ctx.size = (640, 520);
    let mut v = tooled(dir.path().join("photo.bmp"), &mut ctx);
    v.follow_scale(MAIN, 2, &mut ctx);
    v.follow_fraction(MAIN, Some(1.5));
    let drawn = |v: &mut Viewer, ctx: &mut Ctx| {
        let mut c = Canvas::with_scale(640, 520, 2);
        ctx.at_scale(2, |ctx| v.draw(MAIN, &mut c, ctx));
        v.layer_key(MAIN, ctx)
            .expect("the main window keys its layer")
    };
    let before = drawn(&mut v, &mut ctx);
    let over = button_at(&v, 0, &ctx);
    motion(&mut v, over, &mut ctx);
    assert_eq!(drawn(&mut v, &mut ctx), before, "a hover leaves the layer");
    press(&mut v, u32::from(b'+'), &mut ctx);
    let zoomed = drawn(&mut v, &mut ctx);
    assert_ne!(zoomed, before, "a zoom draws the layer again");
    v.frame += 1;
    assert_ne!(
        drawn(&mut v, &mut ctx),
        zoomed,
        "a frame draws the layer again"
    );
}

#[test]
fn ctrl_and_the_wheel_zoom_at_the_pointer() {
    let dir = folder(&[("big.bmp", 1200, 900), ("next.bmp", 4, 4)]);
    let mut v = opened(dir.path().join("big.bmp"));
    let mut ctx = test_ctx();
    v.event(MAIN, key(keysym::CONTROL_L, Mods::default()), &mut ctx);
    let wheel = |rows| Event::Pointer(PointerInput::Scroll { x: 50, y: 60, rows });
    v.event(MAIN, wheel(-3), &mut ctx);
    assert_eq!(v.view.zoom, Zoom::Scale(0.2));
    assert_eq!(name(&v), "big.bmp", "the wheel zooms instead of stepping");
    v.event(
        MAIN,
        Event::KeyUp(KeyInput {
            sym: keysym::CONTROL_L,
            utf8: None,
            mods: Mods::default(),
            edit: None,
        }),
        &mut ctx,
    );
    v.event(MAIN, wheel(3), &mut ctx);
    assert_eq!(name(&v), "next.bmp");
}

#[test]
fn rotating_turns_the_view_and_swaps_the_dimensions_shown() {
    let dir = folder(&[("wide.bmp", 60, 20)]);
    let mut v = opened(dir.path().join("wide.bmp"));
    let mut ctx = test_ctx();
    assert_eq!(v.status_texts(&ctx)[2], "60 x 20");
    ctrl(&mut v, u32::from(b'r'), &mut ctx);
    assert_eq!(v.status_texts(&ctx)[2], "20 x 60");
    ctrl(&mut v, u32::from(b'l'), &mut ctx);
    ctrl(&mut v, u32::from(b'l'), &mut ctx);
    assert_eq!(v.view.turns, 3);
    let on_disk = std::fs::read(dir.path().join("wide.bmp")).unwrap();
    assert_eq!(on_disk, bmp(60, 20), "the file is left as it was");
}

#[test]
fn a_zoom_under_100_percent_shows_the_scaled_copy() {
    let dir = folder(&[("big.bmp", 1200, 900)]);
    let mut v = opened(dir.path().join("big.bmp"));
    let ctx = test_ctx();
    let mut c = Canvas::new(320, 240);
    v.draw(MAIN, &mut c, &ctx);
    let lay = v.view_layout(&ctx);
    let (key, copy) = v.rendered.as_ref().expect("a copy for the fitted size");
    assert_eq!(key.size, lay.content);
    assert_eq!((copy.width as i32, copy.height as i32), lay.content);
}

#[test]
fn f11_and_a_double_click_go_full_screen_and_escape_comes_back() {
    let dir = folder(&[("a.bmp", 40, 30)]);
    let mut v = opened(dir.path().join("a.bmp"));
    let mut ctx = test_ctx();
    let r = press(&mut v, keysym::F11, &mut ctx);
    assert_eq!(r.fullscreen, Some(true));
    assert_eq!(v.box_rect(&ctx), Rect::new(0, 0, 320, 240));
    assert_eq!(
        press(&mut v, keysym::ESCAPE, &mut ctx).fullscreen,
        Some(false)
    );
    let click = |time| {
        Event::Pointer(PointerInput::Press {
            x: 160,
            y: 120,
            button: repriseapp::BTN_LEFT,
            time,
            mods: Mods::default(),
        })
    };
    v.event(MAIN, click(1000), &mut ctx);
    assert_eq!(v.event(MAIN, click(1100), &mut ctx).fullscreen, Some(true));
}

#[test]
fn a_window_dragged_out_of_full_screen_has_its_bars_and_no_slideshow() {
    let dir = folder(&[("a.bmp", 40, 30), ("b.bmp", 40, 30)]);
    let mut v = opened(dir.path().join("a.bmp"));
    let mut ctx = test_ctx();
    let windowed = v.box_rect(&ctx);
    press(&mut v, keysym::F5, &mut ctx);
    assert!(v.full && v.slide_due.is_some());
    let r = v.event(MAIN, Event::Fullscreen(false), &mut ctx);
    assert_eq!((r.redraw, r.fullscreen), (true, None));
    assert_eq!(v.box_rect(&ctx), windowed);
    assert!(v.slide_due.is_none() && !v.slides.on);
    let r = v.event(MAIN, Event::Fullscreen(false), &mut ctx);
    assert_eq!(r, Reply::none(), "after Esc nothing is left to do");
    press(&mut v, keysym::RIGHT, &mut ctx);
    v.event(MAIN, Event::Fullscreen(true), &mut ctx);
    assert!(
        v.full && !v.slides.on,
        "the show is over once a key went on"
    );
}

#[test]
fn a_window_whose_tab_was_hidden_is_full_screen_again_with_its_slideshow() {
    let dir = folder(&[("a.bmp", 40, 30), ("b.bmp", 40, 30)]);
    let mut v = opened(dir.path().join("a.bmp"));
    let mut ctx = test_ctx();
    let windowed = v.box_rect(&ctx);
    // F11 alone, a show that plays, and one that Space paused.
    for (keys, show) in [
        (&[keysym::F11][..], None),
        (&[keysym::F5], Some(true)),
        (&[keysym::F5, keysym::SPACE], Some(false)),
    ] {
        for &sym in keys {
            press(&mut v, sym, &mut ctx);
        }
        let own = v.event(MAIN, Event::Fullscreen(true), &mut ctx);
        assert_eq!(own, Reply::none(), "the viewer asked for it");
        let full = v.box_rect(&ctx);
        for _ in 0..2 {
            v.event(MAIN, Event::Fullscreen(false), &mut ctx);
            assert_eq!(v.box_rect(&ctx), windowed);
            assert!(v.slide_due.is_none() && !v.slides.on);
            assert!(!v.keeps_awake());
            let r = v.event(MAIN, Event::Fullscreen(true), &mut ctx);
            assert_eq!((r.redraw, r.fullscreen), (true, None));
            assert_eq!(v.box_rect(&ctx), full);
            let shows = v.slides.on.then_some(v.slide_due.is_some());
            assert_eq!(shows, show);
            assert_eq!(v.keeps_awake(), show.is_some());
        }
        let r = press(&mut v, keysym::ESCAPE, &mut ctx);
        assert_eq!(r.fullscreen, Some(false));
        v.event(MAIN, Event::Fullscreen(false), &mut ctx);
        v.event(MAIN, Event::Fullscreen(true), &mut ctx);
        assert!(v.full && !v.slides.on, "Esc ended the show for good");
        press(&mut v, keysym::ESCAPE, &mut ctx);
    }
}

#[test]
fn a_slideshow_goes_full_screen_and_steps_every_three_seconds() {
    let dir = folder(&[("1.bmp", 4, 4), ("2.bmp", 4, 4)]);
    let mut v = opened(dir.path().join("1.bmp"));
    let mut ctx = test_ctx();
    assert_eq!(press(&mut v, keysym::F5, &mut ctx).fullscreen, Some(true));
    let due = v.slide_due.expect("a slide is due");
    due_at(&mut v, due - Duration::from_millis(1));
    assert_eq!(name(&v), "1.bmp");
    due_at(&mut v, due);
    assert_eq!(name(&v), "2.bmp");
    assert_eq!(v.slide_due, Some(due + SLIDE));
    due_at(&mut v, due + SLIDE);
    assert_eq!(name(&v), "1.bmp", "and round again");
    ctrl(&mut v, u32::from(b'r'), &mut ctx);
    due_at(&mut v, due + SLIDE * 2);
    assert_eq!(
        name(&v),
        "1.bmp",
        "it holds on a picture turned on screen only"
    );
    assert_eq!(
        press(&mut v, keysym::ESCAPE, &mut ctx).fullscreen,
        Some(false)
    );
    assert_eq!(v.slide_due, None);
}

#[test]
fn a_slideshow_holds_while_the_picture_is_still_opening() {
    let dir = folder(&[("1.bmp", 4, 4), ("2.bmp", 4, 4)]);
    let mut v = opened(dir.path().join("1.bmp"));
    let mut ctx = test_ctx();
    press(&mut v, keysym::F5, &mut ctx);
    let due = v.slide_due.expect("a slide is due");
    v.picture = None;
    v.blank = Blank::Loading { refused: false };
    due_at(&mut v, due);
    assert_eq!(name(&v), "1.bmp");
    assert_eq!(v.slide_due, Some(due + SLIDE));
}

/// A slideshow started with F5 on the first of `n` pictures, at a stopped clock.
fn slideshow_of(n: usize, ctx: &mut Ctx) -> (tempfile::TempDir, Viewer) {
    let names: Vec<String> = (1..=n).map(|i| format!("{i}.bmp")).collect();
    let files: Vec<_> = names.iter().map(|n| (n.as_str(), 4, 4)).collect();
    let dir = folder(&files);
    let mut v = opened(dir.path().join("1.bmp"));
    v.clock = Some(Instant::now());
    press(&mut v, keysym::F5, ctx);
    (dir, v)
}

#[test]
fn space_pauses_a_slideshow_and_plays_it_again() {
    let mut ctx = test_ctx();
    let (_dir, mut v) = slideshow_of(2, &mut ctx);
    let start = v.clock.unwrap();
    press(&mut v, keysym::SPACE, &mut ctx);
    assert_eq!(v.slide_due, None, "paused");
    due_at(&mut v, start + SLIDE * 3);
    assert_eq!(name(&v), "1.bmp", "a paused show stays");
    assert!(v.full, "and stays full screen");
    press(&mut v, keysym::SPACE, &mut ctx);
    assert_eq!(v.slide_due, Some(start + SLIDE * 4), "plays on");
    press(&mut v, keysym::RIGHT, &mut ctx);
    assert_eq!(name(&v), "2.bmp", "Right steps");
    press(&mut v, keysym::LEFT, &mut ctx);
    assert_eq!(name(&v), "1.bmp", "Left steps back");
}

#[test]
fn the_slideshow_has_five_paces() {
    let mut ctx = test_ctx();
    let (dir, mut v) = slideshow_of(2, &mut ctx);
    let state = dir.path().join("state/imageviewer.toml");
    v.slides.restore(state.clone());
    let now = v.clock.unwrap();
    assert_eq!(v.slide_due, Some(now + Duration::from_secs(3)), "Medium");
    for (r, secs) in [
        (slides::row::FAST, 1.5),
        (slides::row::SLOWEST, 30.0),
        (slides::row::SLOWER, 10.0),
        (slides::row::SLOW, 6.0),
        (slides::row::MEDIUM, 3.0),
        (slides::row::FAST, 1.5),
    ] {
        v.command(menu::title::SLIDESHOW, r, &ctx);
        assert_eq!(v.slide_due, Some(now + Duration::from_secs_f64(secs)));
    }
    due_at(&mut v, now + Duration::from_millis(1500));
    assert_eq!(name(&v), "2.bmp");
    press(&mut v, keysym::ESCAPE, &mut ctx);
    press(&mut v, keysym::F5, &mut ctx);
    assert_eq!(
        v.slide_due,
        Some(v.clock.unwrap() + Duration::from_millis(1500)),
        "the next show keeps the pace"
    );
    v.command(menu::title::SLIDESHOW, slides::row::SHUFFLE, &ctx);
    v.command(menu::title::SLIDESHOW, slides::row::LOOP, &ctx);
    let mut next = slides::Slides::default();
    next.restore(state);
    assert_eq!(next.kept, v.slides.kept, "and so does the next run");
    assert!(next.kept.shuffle && !next.kept.looping);
}

#[test]
fn without_loop_the_slideshow_pauses_on_the_last_picture_and_play_starts_over() {
    let mut ctx = test_ctx();
    let (_dir, mut v) = slideshow_of(2, &mut ctx);
    let start = v.clock.unwrap();
    v.command(menu::title::SLIDESHOW, slides::row::LOOP, &ctx);
    due_at(&mut v, start + SLIDE);
    assert_eq!(name(&v), "2.bmp");
    due_at(&mut v, start + SLIDE * 2);
    assert_eq!(name(&v), "2.bmp", "no wrap");
    assert_eq!(v.slide_due, None, "paused at the end");
    press(&mut v, keysym::RIGHT, &mut ctx);
    assert_eq!(name(&v), "2.bmp", "Right stops at the end too");
    assert!(!slide_row_live(&v, slides::row::NEXT), "Next greys");
    assert!(slide_row_live(&v, slides::row::BACK));
    press(&mut v, keysym::SPACE, &mut ctx);
    assert_eq!(name(&v), "1.bmp", "Play starts over");
    assert!(v.slide_due.is_some());
}

#[test]
fn a_greyed_step_asks_nothing_about_a_picture_turned_on_screen_only() {
    let mut ctx = test_ctx();
    let asks =
        |v: &Viewer| (v.questions.iter()).any(|(_, q)| matches!(q, save::Question::Leave(..)));
    let (_dir, mut v) = slideshow_of(2, &mut ctx);
    v.command(menu::title::SLIDESHOW, slides::row::LOOP, &ctx);
    press(&mut v, keysym::SPACE, &mut ctx);
    ctrl(&mut v, u32::from(b'r'), &mut ctx);
    assert!(v.turn_unsaved());
    press(&mut v, keysym::LEFT, &mut ctx);
    v.command(menu::title::SLIDESHOW, slides::row::BACK, &ctx);
    assert!(!asks(&v), "Left and Back at the first picture ask nothing");
    assert_eq!((name(&v).as_str(), v.view.turns), ("1.bmp", 1));

    let (_dir, mut v) = slideshow_of(2, &mut ctx);
    let start = v.clock.unwrap();
    v.command(menu::title::SLIDESHOW, slides::row::LOOP, &ctx);
    due_at(&mut v, start + SLIDE);
    due_at(&mut v, start + SLIDE * 2);
    ctrl(&mut v, u32::from(b'r'), &mut ctx);
    press(&mut v, keysym::RIGHT, &mut ctx);
    v.command(menu::title::SLIDESHOW, slides::row::NEXT, &ctx);
    assert!(!asks(&v), "Right and Next at the last picture ask nothing");
    assert_eq!((name(&v).as_str(), v.view.turns), ("2.bmp", 1));
}

/// Whether the slideshow menu's row `r` can be picked.
fn slide_row_live(v: &Viewer, r: usize) -> bool {
    (v.slide_rows().iter()).any(|(_, at)| *at == Some((menu::title::SLIDESHOW, r)))
}

#[test]
fn play_at_the_end_of_a_round_asks_first_about_a_picture_turned_on_screen_only() {
    let mut ctx = test_ctx();
    let (_dir, mut v) = slideshow_of(2, &mut ctx);
    let start = v.clock.unwrap();
    v.command(menu::title::SLIDESHOW, slides::row::LOOP, &ctx);
    due_at(&mut v, start + SLIDE);
    due_at(&mut v, start + SLIDE * 2);
    assert_eq!((name(&v).as_str(), v.slide_due), ("2.bmp", None));
    ctrl(&mut v, u32::from(b'r'), &mut ctx);
    assert!(v.turn_unsaved());
    press(&mut v, keysym::SPACE, &mut ctx);
    assert!(
        (v.questions.iter()).any(|(_, q)| matches!(q, save::Question::Leave(..))),
        "the save question is up"
    );
    assert_eq!(name(&v), "2.bmp", "the picture stays until it is answered");
    assert_eq!(v.view.turns, 1);
}

#[test]
fn shuffle_shows_each_picture_once_a_round_and_back_retraces_them() {
    let mut ctx = test_ctx();
    let (_dir, mut v) = slideshow_of(5, &mut ctx);
    v.command(menu::title::SLIDESHOW, slides::row::SHUFFLE, &ctx);
    v.command(menu::title::SLIDESHOW, slides::row::LOOP, &ctx);
    let mut seen = vec![name(&v)];
    for _ in 0..4 {
        press(&mut v, keysym::RIGHT, &mut ctx);
        seen.push(name(&v));
    }
    let mut sorted = seen.clone();
    sorted.sort();
    assert_eq!(sorted, ["1.bmp", "2.bmp", "3.bmp", "4.bmp", "5.bmp"]);
    press(&mut v, keysym::RIGHT, &mut ctx);
    assert_eq!(name(&v), seen[4], "the round ends without Loop");
    for back in seen[..4].iter().rev() {
        press(&mut v, keysym::LEFT, &mut ctx);
        assert_eq!(&name(&v), back);
    }
}

#[test]
fn a_slideshow_shows_the_title_over_the_picture_until_t_and_keeps_that() {
    let mut ctx = test_ctx();
    let (dir, mut v) = slideshow_of(2, &mut ctx);
    let state = dir.path().join("state/imageviewer.toml");
    v.slides.restore(state.clone());
    let drawn = |v: &mut Viewer, ctx: &Ctx| {
        let mut c = Canvas::new(320, 240);
        v.draw(MAIN, &mut c, ctx);
        fnv(&c)
    };
    let bare = drawn(&mut v, &ctx);
    v.picture.as_mut().unwrap().title = Some("Lake".into());
    let titled = drawn(&mut v, &ctx);
    assert_ne!(titled, bare);
    press(&mut v, u32::from(b't'), &mut ctx);
    assert_eq!(drawn(&mut v, &ctx), bare);
    assert!(v.slides.on, "the show goes on");
    let mut next = slides::Slides::default();
    next.restore(state.clone());
    assert!(!next.kept.slide_titles, "off in the next run too");
    v.command(menu::title::SLIDESHOW, slides::row::TITLES, &ctx);
    assert_eq!(drawn(&mut v, &ctx), titled);
    next.restore(state);
    assert!(next.kept.slide_titles);

    v.follow_fraction(MAIN, Some(1.5));
    drawn(&mut v, &ctx);
    let layer = |v: &mut Viewer, ctx: &Ctx| {
        let mut c = Canvas::new(480, 360);
        v.draw_layer(MAIN, &mut c, ctx);
        (fnv(&c), v.layer_key(MAIN, ctx))
    };
    let with = layer(&mut v, &ctx);
    press(&mut v, u32::from(b'T'), &mut ctx);
    let without = layer(&mut v, &ctx);
    assert!(
        with.0 != without.0 && with.1 != without.1,
        "in the layer too"
    );
    press(&mut v, u32::from(b't'), &mut ctx);
    let (jobs, _queued) = std::sync::mpsc::channel();
    v.jobs = Some(jobs);
    press(&mut v, keysym::RIGHT, &mut ctx);
    assert_eq!(layer(&mut v, &ctx).0, with.0, "it stays with its picture");
    press(&mut v, keysym::ESCAPE, &mut ctx);
    assert_eq!(v.caption(), None, "outside a show there is none");
}

#[test]
fn a_right_click_during_a_slideshow_opens_its_menu() {
    let mut ctx = test_ctx();
    let (_dir, mut v) = slideshow_of(2, &mut ctx);
    let labels = |v: &Viewer| -> Vec<(String, bool)> {
        (v.slide_rows().into_iter())
            .filter_map(|(item, _)| match item {
                MenuItem::Entry { label, checked, .. } => Some((label, checked)),
                _ => None,
            })
            .collect()
    };
    let rows = |on: [bool; 12]| -> Vec<(String, bool)> {
        let names = [
            "Pause",
            "Next",
            "Back",
            "Shuffle",
            "Loop",
            "Titles",
            "Slowest (30 seconds)",
            "Slower (10 seconds)",
            "Slow (6 seconds)",
            "Medium (3 seconds)",
            "Fast (1.5 seconds)",
            "Exit Slide Show",
        ];
        names
            .iter()
            .zip(on)
            .map(|(n, c)| (n.to_string(), c))
            .collect()
    };
    let on = [4, 5, 9];
    assert_eq!(
        labels(&v),
        rows(std::array::from_fn(|i| on.contains(&i))),
        "Loop, Titles and Medium"
    );
    let right = Event::Pointer(PointerInput::Press {
        x: 160,
        y: 120,
        button: repriseapp::BTN_RIGHT,
        time: 0,
        mods: Mods::default(),
    });
    v.event(MAIN, right, &mut ctx);
    assert!(v.popup(MAIN, &ctx).is_some());
    let letter = |ch: char| {
        Event::Key(KeyInput {
            sym: u32::from(ch),
            utf8: Some(ch.to_string()),
            mods: Mods::default(),
            edit: None,
        })
    };
    v.event(MAIN, letter('p'), &mut ctx);
    assert!(v.popup(MAIN, &ctx).is_none());
    assert_eq!(v.slide_due, None, "Pause pauses");
    assert!(v.keeps_awake(), "a paused show is still shown");
    assert_eq!(labels(&v)[0].0, "Play");
    press(&mut v, keysym::MENU, &mut ctx);
    v.event(MAIN, letter('x'), &mut ctx);
    assert!(!v.full, "Exit Slide Show leaves full screen");
    assert!(!v.slides.on);
    assert!(!v.keeps_awake());
    press(&mut v, keysym::MENU, &mut ctx);
    let edit = v.event(MAIN, letter('e'), &mut ctx);
    assert_eq!(
        edit.spawn.len(),
        1,
        "outside a show the menu is the picture's"
    );
}

#[test]
fn the_picture_before_stays_in_the_box_until_the_next_opens_or_half_a_second_passes() {
    let dir = folder(&[("1.bmp", 1200, 900), ("2.bmp", 40, 30), ("3.bmp", 60, 20)]);
    let mut same_size = bmp(40, 30);
    same_size[54..].fill(0x80);
    std::fs::write(dir.path().join("4.bmp"), same_size).unwrap();
    let ctx = test_ctx();
    let drawn = |v: &mut Viewer| {
        let mut c = Canvas::new(320, 240);
        v.draw(MAIN, &mut c, &ctx);
        let b = v.box_rect(&ctx);
        let mut layer = Canvas::new(480, 360);
        v.draw_layer(MAIN, &mut layer, &ctx);
        let rows = c.pixels.chunks(320).skip(b.y as usize);
        let on_box = rows.take(b.height as usize).flatten().copied();
        (on_box.collect::<Vec<u32>>(), layer.pixels, v.layer(MAIN))
    };
    for (first, fraction) in [
        ("1.bmp", None),
        ("2.bmp", None),
        ("1.bmp", Some(1.5)),
        ("2.bmp", Some(1.5)),
    ] {
        for ends in ["opens", "fails", "takes long"] {
            let mut v = opened(dir.path().join(first));
            v.follow_fraction(MAIN, fraction);
            let start = Instant::now();
            v.clock = Some(start);
            let before = drawn(&mut v);
            let (jobs, queued) = std::sync::mpsc::channel();
            v.jobs = Some(jobs);
            v.go(Step::Next);
            v.go(Step::Next);
            v.sync_menus();
            assert!(drawn(&mut v) == before, "{first} stays");
            assert!(!v.row_live(menu::title::FILE, menu::row::SAVE_AS));
            let of_file = [
                (menu::title::FILE, menu::row::SHOW_IN_FOLDER),
                (menu::title::EDIT, menu::row::COPY),
                (menu::title::EDIT, menu::row::DELETE),
            ];
            assert!(of_file.iter().all(|&(t, r)| !v.row_live(t, r)));
            assert!(!v.status_texts(&ctx)[0].contains("opening"));
            let copied = v.command(menu::title::EDIT, menu::row::COPY, &ctx);
            assert_eq!(copied.copy_files, None, "not the one shown");
            let refused = "The picture is still opening. Try again when it shows.";
            assert_eq!(v.status_texts(&ctx)[0], refused);
            let key = v.layer_key(MAIN, &ctx);
            match ends {
                "opens" => {
                    let last = queued.try_iter().last().expect("an open");
                    v.handle(load::run(last));
                    assert!(v.picture.is_some());
                }
                "fails" => {
                    v.handle(Msg::Opened {
                        generation: v.generation,
                        picture: Err(unopened("broken")),
                        copied: None,
                    });
                }
                _ => due_at(&mut v, start + LINGER),
            }
            let after = drawn(&mut v);
            assert!(after != before, "{first} goes when the next {ends}");
            assert_ne!(v.layer_key(MAIN, &ctx), key, "{ends}");
            assert_eq!(after.2.is_some(), fraction.is_some() && ends == "opens");
            v.sync_menus();
            let there = ends != "takes long";
            assert!(of_file.iter().all(|&(t, r)| v.row_live(t, r) == there));
            assert_eq!(v.status_texts(&ctx)[0] == refused, !there, "{ends}");
        }
    }
}

/// The clock stopped at `at`, and the timer's deadline passing then.
fn due_at(v: &mut Viewer, at: Instant) {
    v.clock = Some(at);
    v.due();
}

/// A slideshow on the first of three pictures whose opens wait for [`Msg::Opened`] by hand,
/// stepped onto the second at its first deadline.
fn slow_slideshow(ctx: &mut Ctx) -> (tempfile::TempDir, Viewer, Instant, Receiver<Job>) {
    let dir = folder(&[("1.bmp", 4, 4), ("2.bmp", 4, 4), ("3.bmp", 4, 4)]);
    let mut v = opened(dir.path().join("1.bmp"));
    press(&mut v, keysym::F5, ctx);
    let start = v.slide_due.expect("a slide is due");
    let (tx, rx) = std::sync::mpsc::channel();
    v.jobs = Some(tx);
    due_at(&mut v, start);
    assert_eq!(name(&v), "2.bmp");
    assert!(v.blank_loading());
    (dir, v, start, rx)
}

#[test]
fn a_slideshow_shows_a_slow_picture_for_three_seconds_once_it_opens() {
    let mut ctx = test_ctx();
    let (dir, mut v, start, _jobs) = slow_slideshow(&mut ctx);
    due_at(&mut v, start + SLIDE);
    assert_eq!(name(&v), "2.bmp", "it holds while the picture opens");
    let opened_at = start + Duration::from_secs(5);
    v.clock = Some(opened_at);
    v.handle(load::run(Job::Open {
        generation: v.generation,
        path: dir.path().join("2.bmp"),
    }));
    assert!(v.picture.is_some());
    assert_eq!(v.slide_due, Some(opened_at + SLIDE));
    due_at(&mut v, start + SLIDE * 2);
    assert_eq!(name(&v), "2.bmp", "one second after it opened");
    due_at(&mut v, opened_at + SLIDE);
    assert_eq!(name(&v), "3.bmp", "three seconds after it opened");
}

#[test]
fn a_slideshow_steps_on_one_second_after_a_picture_fails_to_open() {
    let mut ctx = test_ctx();
    let (_dir, mut v, start, _jobs) = slow_slideshow(&mut ctx);
    let failed_at = start + Duration::from_secs(5);
    v.clock = Some(failed_at);
    v.handle(Msg::Opened {
        generation: v.generation,
        picture: Err(unopened("broken")),
        copied: None,
    });
    let second = Duration::from_secs(1);
    assert_eq!(v.slide_due, Some(failed_at + second));
    due_at(&mut v, failed_at + second);
    assert_eq!(name(&v), "3.bmp");
}

#[test]
fn a_moving_picture_steps_its_frames_as_they_come_due() {
    let mut v = Viewer::new(None);
    let frame = |ms| (Arc::new(Canvas::new(2, 2)), ms);
    v.generation = 1;
    v.handle(Msg::Opened {
        copied: None,
        generation: 1,
        picture: Ok(Picture {
            path: PathBuf::new(),
            frames: vec![frame(100), frame(250)],
            bytes: 10,
            dpi: None,
            rewrite: save::Rewrite::ScreenOnly(save::Why::Type),
            over: save::Over::Never,
            exif: save::ExifFate::None,
            text: Default::default(),
            profile: Default::default(),
            profile_lost: false,
            fingerprint: 0,
            stamp: None,
            title: None,
            animated_file: false,
        }),
    });
    let first = v.frame_due.expect("the first frame ends");
    due_at(&mut v, first);
    assert_eq!(v.frame, 1);
    assert_eq!(v.frame_due, Some(first + Duration::from_millis(250)));
    due_at(&mut v, first + Duration::from_millis(250));
    assert_eq!(v.frame, 0);
    v.handle(Msg::Opened {
        copied: None,
        generation: 0,
        picture: Ok(Picture {
            path: PathBuf::new(),
            frames: vec![frame(0)],
            bytes: 1,
            dpi: None,
            rewrite: save::Rewrite::ScreenOnly(save::Why::Type),
            over: save::Over::Never,
            exif: save::ExifFate::None,
            text: Default::default(),
            profile: Default::default(),
            profile_lost: false,
            fingerprint: 0,
            stamp: None,
            title: None,
            animated_file: false,
        }),
    });
    assert_eq!(
        v.picture.as_ref().map(|p| p.frames.len()),
        Some(2),
        "a stale decode is dropped"
    );
}

#[test]
fn delete_asks_then_sends_the_picture_to_the_recycle_bin_and_shows_the_next() {
    let root = tempfile::tempdir().unwrap();
    let pics = root.path().join("Pictures");
    std::fs::create_dir(&pics).unwrap();
    for n in ["a.bmp", "b.bmp"] {
        std::fs::write(pics.join(n), bmp(4, 4)).unwrap();
    }
    let _bin = reprisefs::trash::TempBin::at(root.path());
    let mut v = opened(pics.join("a.bmp"));
    let mut ctx = test_ctx();
    press(&mut v, keysym::DELETE, &mut ctx);
    let (b, (path, erase, _)) = v.delete.up().expect("the prompt is up");
    assert_eq!(
        (path.as_path(), *erase),
        (pics.join("a.bmp").as_path(), false)
    );
    assert_eq!(b.title, "Confirm File Delete");
    assert_eq!(
        b.fields.text,
        "Are you sure you want to send 'a.bmp' to the Recycle Bin?"
    );
    assert_eq!(b.fields.default, 0, "Enter is Yes");
    let win = v.delete.win().expect("its window");
    v.event(win, key(keysym::RETURN, Mods::default()), &mut ctx);
    assert!(v.delete.is_empty());
    assert!(!pics.join("a.bmp").exists());
    assert!(root.path().join("Trash/files/a.bmp").exists());
    assert_eq!((name(&v), v.folder.pictures.len()), ("b.bmp".into(), 1));
    assert!(v.picture.is_some());
}

#[test]
fn shift_delete_erases_the_file_it_asked_about_and_no_other_under_its_name() {
    let root = tempfile::tempdir().unwrap();
    let _bin = reprisefs::trash::TempBin::at(root.path());
    let at = |name: &str| root.path().join(name);
    let mut ctx = test_ctx();
    for (swapped, said) in [
        (false, None),
        (
            true,
            Some(
                "a.bmp changed on the disk after it was opened, so it was not deleted. \
                 It now shows as it is.",
            ),
        ),
    ] {
        std::fs::write(at("a.bmp"), bmp(4, 4)).unwrap();
        let mut v = opened(at("a.bmp"));
        let erase = key(keysym::DELETE, held(false, true, false));
        v.event(MAIN, erase, &mut ctx);
        let win = v.delete.win().expect("it asks");
        if swapped {
            std::fs::write(at("new.bmp"), bmp(5, 4)).unwrap();
            std::fs::rename(at("new.bmp"), at("a.bmp")).unwrap();
        }
        v.event(win, key(keysym::TAB, Mods::default()), &mut ctx);
        v.event(win, key(keysym::RETURN, Mods::default()), &mut ctx);
        assert!(v.delete.is_empty(), "answered");
        assert_eq!(at("a.bmp").exists(), swapped);
        assert_eq!(v.error.shown().map(|b| b.fields.text.as_str()), said);
    }
}

#[test]
fn delete_that_asks_nothing_takes_the_picture_on_screen_and_no_other() {
    let dir = folder(&[
        ("a.bmp", 4, 4),
        ("b.bmp", 4, 4),
        ("c.bmp", 4, 4),
        ("d.bmp", 4, 4),
    ]);
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "[recycle_bin]\nconfirm = false\n").unwrap();
    let _bin = reprisefs::trash::TempBin::at(dir.path());
    let left = || -> String {
        let there = |n: &char| dir.path().join(format!("{n}.bmp")).exists();
        "abcd".chars().filter(there).collect()
    };
    let mut ctx = test_ctx();
    let mut v = opened(dir.path().join("a.bmp"));
    let ctx = &mut ctx;
    v.draw(MAIN, &mut Canvas::new(320, 240), ctx);
    let (jobs, queued) = std::sync::mpsc::channel();
    v.jobs = Some(jobs);
    let land = |v: &mut Viewer| {
        while let Ok(job) = queued.try_recv() {
            v.handle(load::run(job));
            v.sync_menus();
        }
    };

    press(&mut v, keysym::DELETE, ctx);
    press(&mut v, keysym::DELETE, ctx);
    v.handle(load::run(queued.try_recv().expect("whether it asks")));
    press(&mut v, keysym::DELETE, ctx);
    press(&mut v, keysym::RIGHT, ctx);
    for mods in [Mods::default(), held(false, true, false)] {
        v.event(MAIN, key(keysym::DELETE, mods), ctx);
    }
    land(&mut v);
    assert_eq!((left(), name(&v)), ("bcd".into(), "b.bmp".into()));
    assert!(
        !v.error.is_shown() && v.note.is_none(),
        "a press before the picture went asks for no second delete"
    );
    press(&mut v, keysym::DELETE, ctx);
    land(&mut v);
    assert_eq!((left(), name(&v)), ("cd".into(), "c.bmp".into()));

    v.draw(MAIN, &mut Canvas::new(320, 240), ctx);
    press(&mut v, keysym::RIGHT, ctx);
    press(&mut v, keysym::LEFT, ctx);
    assert!(v.lingering.is_some() && v.blank_loading());
    press(&mut v, keysym::DELETE, ctx);
    std::fs::write(dir.path().join("c.bmp"), bmp(5, 5)).unwrap();
    land(&mut v);
    assert_eq!(left(), "cd", "another c.bmp than the one in the box");

    v.draw(MAIN, &mut Canvas::new(320, 240), ctx);
    press(&mut v, keysym::RIGHT, ctx);
    press(&mut v, keysym::LEFT, ctx);
    press(&mut v, keysym::DELETE, ctx);
    land(&mut v);
    assert_eq!(left(), "d", "c.bmp is in the box all the time");
}

#[test]
fn delete_of_a_picture_left_before_the_drive_answered_says_that_nothing_went() {
    let dir = folder(&[("a.bmp", 4, 4), ("b.bmp", 4, 4)]);
    let _bin = reprisefs::trash::TempBin::at(dir.path());
    let mut ctx = test_ctx();
    let said = "a.bmp was not deleted, as another picture was opened right after.";
    for full in [false, true] {
        let mut v = opened(dir.path().join("a.bmp"));
        v.full = full;
        let (jobs, queued) = std::sync::mpsc::channel();
        v.jobs = Some(jobs);
        press(&mut v, keysym::DELETE, &mut ctx);
        v.slide_due = Some(v.now());
        v.due();
        v.slide_due = None;
        assert_eq!(name(&v), "a.bmp", "a slideshow waits for the answer");
        press(&mut v, keysym::RIGHT, &mut ctx);
        while let Ok(job) = queued.try_recv() {
            v.handle(load::run(job));
        }
        assert!(v.delete.is_empty() && dir.path().join("a.bmp").exists());
        let boxed = v.error.shown().map(|b| b.fields.text.as_str());
        match full {
            false => assert_eq!((v.status_texts(&ctx)[0].as_str(), boxed), (said, None)),
            true => assert_eq!(boxed, Some(said), "full screen has no status bar"),
        }
        press(&mut v, keysym::LEFT, &mut ctx);
        while let Ok(job) = queued.try_recv() {
            v.handle(load::run(job));
        }
        press(&mut v, keysym::DELETE, &mut ctx);
        assert!(queued.try_recv().is_ok(), "the next Delete is a new one");
    }
}

#[test]
fn delete_takes_no_file_that_came_after_what_the_box_shows() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Shows {
        Picture,
        Turned,
        Unreadable,
        Missing,
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.png");
    let config = dir.path().join("config.toml");
    let _bin = reprisefs::trash::TempBin::at(dir.path());
    let mut ctx = test_ctx();
    let size = |v: &Viewer| v.picture.as_ref().map(Picture::size);
    let changed = "a.png changed on the disk after it was opened, so it was not deleted. ";
    for (shows, erase, confirm) in [
        (Shows::Picture, true, true),
        (Shows::Picture, false, false),
        (Shows::Turned, true, false),
        (Shows::Turned, false, true),
        (Shows::Unreadable, true, false),
        (Shows::Missing, true, false),
    ] {
        let case = format!("{shows:?}, erase {erase}, confirm {confirm}");
        std::fs::write(&config, format!("[recycle_bin]\nconfirm = {confirm}\n")).unwrap();
        match shows {
            Shows::Picture | Shows::Turned => replace_png(&path, (40, 30)),
            Shows::Unreadable => std::fs::write(&path, b"no picture").unwrap(),
            Shows::Missing => {}
        }
        let mut v = opened(path.clone());
        if shows == Shows::Turned {
            ctrl(&mut v, u32::from(b'r'), &mut ctx);
        }
        let before = size(&v);
        replace_png(&path, (20, 10));
        let delete = key(keysym::DELETE, held(false, erase, false));
        v.event(MAIN, delete, &mut ctx);
        assert!(v.delete.is_empty() && path.exists(), "{case}");
        let (now, more) = match shows {
            Shows::Turned => (
                before,
                "The turned picture stays on screen. To keep it, save it under another name with \
                 Save As. To see the new picture, open the file again.",
            ),
            _ => (Some((20, 10)), "It now shows as it is."),
        };
        let said = v.error.shown().map(|b| b.fields.text.clone());
        assert_eq!(said, Some(format!("{changed}{more}")), "{case}");
        assert_eq!(
            (size(&v), v.view.turns),
            (now, u8::from(shows == Shows::Turned))
        );

        if shows == Shows::Unreadable {
            std::fs::write(&path, b"no picture").unwrap();
        }
        let mut v = opened(path.clone());
        press(&mut v, keysym::DELETE, &mut ctx);
        if let Some(win) = v.delete.win() {
            v.event(win, key(keysym::RETURN, Mods::default()), &mut ctx);
        }
        assert!(!path.exists(), "{case}: the file it shows goes");
    }
}

#[test]
fn delete_takes_a_file_with_the_same_bytes_under_another_stamp() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.jpg");
    std::fs::write(
        dir.path().join("config.toml"),
        "[recycle_bin]\nconfirm = false\n",
    )
    .unwrap();
    let _bin = reprisefs::trash::TempBin::at(dir.path());
    let mut ctx = test_ctx();
    let turn = |v: &mut Viewer, ctx: &mut Ctx| {
        v.turn(reprisefs::orient::Orient::CW);
        land(v, ctx);
    };
    let rights = |_: &mut Viewer, _: &mut Ctx| {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    };
    type Touch<'a> = &'a dyn Fn(&mut Viewer, &mut Ctx);
    for (touch, why) in [
        (&turn as Touch, "the viewer's own turn"),
        (&rights as Touch, "other rights"),
    ] {
        image::RgbImage::new(6, 4)
            .save_with_format(&path, image::ImageFormat::Jpeg)
            .unwrap();
        let mut v = opened(path.clone());
        let stamp = |v: &Viewer| v.picture.as_ref().unwrap().stamp;
        let read = stamp(&v);
        touch(&mut v, &mut ctx);
        assert_ne!(read, stamp(&opened(path.clone())), "{why} moves the stamp");
        press(&mut v, keysym::DELETE, &mut ctx);
        assert!(!path.exists() && !v.error.is_shown(), "{why}");
    }
}

#[test]
fn delete_compares_the_bytes_where_a_drive_tells_no_two_writes_apart_by_their_time() {
    static LOOKS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    fn whole_seconds() -> (i64, i64) {
        (1_700_000_000, 0)
    }
    fn never_the_same() -> (i64, i64) {
        (LOOKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed), 1)
    }
    let dir = folder(&[]);
    let path = dir.path().join("a.bmp");
    std::fs::write(
        dir.path().join("config.toml"),
        "[recycle_bin]\nconfirm = false\n",
    )
    .unwrap();
    let _bin = reprisefs::trash::TempBin::at(dir.path());
    let mut ctx = test_ctx();
    for (time, rewritten) in [
        (whole_seconds as load::Told, true),
        (whole_seconds, false),
        (never_the_same, true),
        (never_the_same, false),
    ] {
        load::CTIME.set(Some(time));
        let mut picture = bmp(4, 4);
        std::fs::write(&path, &picture).unwrap();
        let mut v = opened(path.clone());
        if rewritten {
            *picture.last_mut().unwrap() ^= 1;
            std::fs::write(&path, &picture).unwrap();
        }
        press(&mut v, keysym::DELETE, &mut ctx);
        load::CTIME.set(None);
        let left = (path.exists(), v.error.is_shown());
        assert_eq!(left, (rewritten, rewritten), "{:?}", time());
    }
}

#[test]
fn delete_of_someone_elses_picture_says_whose_it_is() {
    let dir = folder(&[("dunes.bmp", 4, 4)]);
    let path = dir.path().join("dunes.bmp");
    let mut v = opened(path.clone());
    let others = reprisefs::owners::Others {
        people: vec!["Anna".into()],
        files: 1,
        ..Default::default()
    };
    let fate = reprisefs::bincap::Fate::Recycle;
    let mode = reprisefs::bincap::delete_mode(others.ask(), &[fate], false);
    let (_, seen) = v.on_screen().expect("the picture shows");
    v.fated(path, mode, &others, seen);
    let (b, _) = v.delete.up().expect("it asks with the confirmation off");
    assert_eq!(
        b.fields.text,
        "This file belongs to Anna. Are you sure you want to send 'dunes.bmp' to the Recycle Bin?"
    );
}

#[test]
fn set_as_desktop_background_points_the_wallpaper_at_the_picture() {
    let dir = folder(&[("dunes.bmp", 4, 4)]);
    let mut v = opened(dir.path().join("dunes.bmp"));
    v.config = dir.path().join("config.toml");
    std::fs::write(
        &v.config,
        "# mine\n[wallpaper]\nslideshow = \"~/Pictures\"\nposition = \"center\"\n",
    )
    .unwrap();
    let ctx = test_ctx();
    v.command(menu::title::FILE, menu::row::BACKGROUND, &ctx);
    let text = std::fs::read_to_string(&v.config).unwrap();
    let cfg = repriseconf::config::Config::parse(&text).unwrap();
    assert_eq!(
        cfg.wallpaper.image.as_deref(),
        Some(dir.path().join("dunes.bmp").as_path())
    );
    assert_eq!(cfg.wallpaper.slideshow, None);
    assert!(text.starts_with("# mine\n") && text.contains("position = \"center\""));
}

#[test]
fn a_row_picked_from_the_menu_bar_redraws_the_bar_with_its_menu_closed() {
    let dir = folder(&[("dunes.bmp", 4, 4)]);
    let mut v = opened(dir.path().join("dunes.bmp"));
    v.config = dir.path().join("config.toml");
    std::fs::write(&v.config, "").unwrap();
    let mut ctx = test_ctx();
    let letter = |ch: char, alt: bool| {
        Event::Key(KeyInput {
            sym: ch as u32,
            utf8: Some(ch.to_string()),
            mods: Mods {
                alt,
                ..Mods::default()
            },
            edit: None,
        })
    };
    v.event(MAIN, letter('f', true), &mut ctx);
    assert_eq!(v.bar.open, Some(menu::title::FILE));
    let reply = v.event(MAIN, letter('b', false), &mut ctx);
    assert!(
        std::fs::read_to_string(&v.config)
            .unwrap()
            .contains("dunes.bmp")
    );
    assert_eq!(v.bar.open, None);
    assert!(
        reply.redraw,
        "Set as Desktop Background redraws the File title flat"
    );
}

#[test]
fn on_two_screens_set_as_background_asks_for_every_screen_or_only_the_windows_screen() {
    let dir = folder(&[("dunes.bmp", 4, 4)]);
    let picture = dir.path().join("dunes.bmp");
    let mut v = opened(picture.clone());
    v.config = dir.path().join("config.toml");
    let before = "[wallpaper]\nimage = \"/old.png\"\n\n[[outputs]]\nname = \"DP-1\"\nwallpaper = \"/a.png\"\n";
    let mut ctx = test_ctx();
    ctx.screens = vec!["DP-1".into(), "Virtual-2".into()];
    ctx.screen = Some("Virtual-2".into());
    let own = |v: &Viewer| {
        let text = std::fs::read_to_string(&v.config).unwrap();
        let cfg = repriseconf::config::Config::parse(&text).unwrap();
        let outputs = (cfg.wallpaper.outputs.iter())
            .map(|o| (o.name.clone(), o.image.clone().unwrap()))
            .collect::<Vec<_>>();
        (cfg.wallpaper.image.unwrap(), outputs)
    };
    for (tabs, image, outputs) in [
        (0, picture.clone(), vec![]),
        (
            1,
            PathBuf::from("/old.png"),
            vec![
                ("DP-1".to_string(), PathBuf::from("/a.png")),
                ("Virtual-2".to_string(), picture.clone()),
            ],
        ),
    ] {
        std::fs::write(&v.config, before).unwrap();
        v.command(menu::title::FILE, menu::row::BACKGROUND, &ctx);
        let (b, _) = v.questions.up().expect("the box asks first");
        assert_eq!(
            b.fields.text,
            "Do you want this picture as the background of every screen, or only of this screen?"
        );
        assert_eq!(b.fields.default, 0, "Enter is All Screens");
        assert_eq!(std::fs::read_to_string(&v.config).unwrap(), before);
        let win = v.questions.win().expect("its window");
        for _ in 0..tabs {
            v.event(win, key(keysym::TAB, Mods::default()), &mut ctx);
        }
        v.event(win, key(keysym::RETURN, Mods::default()), &mut ctx);
        assert!(v.questions.is_empty());
        assert_eq!(own(&v), (image, outputs), "after {tabs} tabs");
    }
}

#[test]
fn the_screens_set_as_background_gives_the_picture_are_read_when_the_box_is_answered() {
    let dir = folder(&[("dunes.bmp", 4, 4)]);
    let picture = dir.path().join("dunes.bmp");
    let mut v = opened(picture.clone());
    v.config = dir.path().join("config.toml");
    let before = "[wallpaper]\nimage = \"/old.png\"\n\n[[outputs]]\nname = \"DP-1\"\nwallpaper = \"/a.png\"\n\n[[outputs]]\nname = \"HDMI-A-1\"\nwallpaper = \"/tv.png\"\n";
    let ask = |v: &mut Viewer, ctx: &mut Ctx| {
        ctx.screens = vec!["DP-1".into(), "Virtual-2".into()];
        ctx.screen = Some("Virtual-2".into());
        v.command(menu::title::FILE, menu::row::BACKGROUND, ctx);
        v.questions.win().expect("the box asks first")
    };
    let answer = |v: &mut Viewer, ctx: &mut Ctx, win, tabs| {
        for _ in 0..tabs {
            v.event(win, key(keysym::TAB, Mods::default()), ctx);
        }
        v.event(win, key(keysym::RETURN, Mods::default()), ctx);
        assert!(v.questions.is_empty());
        let text = std::fs::read_to_string(&v.config).unwrap();
        let cfg = repriseconf::config::Config::parse(&text).unwrap();
        let own: Vec<_> = (cfg.wallpaper.outputs.iter())
            .map(|o| (o.name.clone(), o.image.clone().unwrap()))
            .collect();
        (cfg.wallpaper.image.unwrap(), own)
    };
    let own = |name: &str, p: &Path| (name.to_string(), p.to_path_buf());
    let tv = own("HDMI-A-1", Path::new("/tv.png"));
    let mut ctx = test_ctx();

    std::fs::write(&v.config, before).unwrap();
    let win = ask(&mut v, &mut ctx);
    ctx.screen = Some("DP-1".into());
    assert_eq!(
        answer(&mut v, &mut ctx, win, 1),
        (
            PathBuf::from("/old.png"),
            vec![own("DP-1", &picture), tv.clone()]
        ),
        "This Screen is the screen the window moved to"
    );

    std::fs::write(&v.config, before).unwrap();
    let win = ask(&mut v, &mut ctx);
    ctx.screens = vec!["DP-1".into(), "HDMI-A-1".into()];
    ctx.screen = None;
    assert_eq!(
        answer(&mut v, &mut ctx, win, 1),
        (picture.clone(), vec![]),
        "with the window on no screen, This Screen gives every connected screen the picture"
    );

    std::fs::write(&v.config, before).unwrap();
    let win = ask(&mut v, &mut ctx);
    ctx.screens = vec!["DP-1".into()];
    assert_eq!(
        answer(&mut v, &mut ctx, win, 0),
        (picture.clone(), vec![tv]),
        "All Screens is the screens connected at the answer"
    );
}

#[test]
fn a_format_the_desktop_cannot_show_greys_set_as_background() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.webp");
    std::fs::write(&p, b"").unwrap();
    let mut v = Viewer::new(Some(p.clone()));
    v.picture = Some(Picture {
        path: p,
        frames: vec![(Arc::new(Canvas::new(1, 1)), 0)],
        bytes: 0,
        dpi: None,
        rewrite: save::Rewrite::ScreenOnly(save::Why::Type),
        over: save::Over::Never,
        exif: save::ExifFate::None,
        text: Default::default(),
        profile: Default::default(),
        profile_lost: false,
        fingerprint: 0,
        stamp: None,
        title: None,
        animated_file: false,
    });
    v.sync_menus();
    let row = &v.bar.menus[menu::title::FILE][menu::row::BACKGROUND];
    assert!(matches!(row, MenuItem::Entry { enabled: false, .. }));
}

#[test]
fn edit_opens_the_picture_in_paint_and_show_in_folder_selects_it_in_explorer() {
    let dir = folder(&[("dunes.bmp", 4, 4)]);
    let path = dir.path().join("dunes.bmp");
    let mut v = opened(path.clone());
    let ctx = test_ctx();
    let edit = v.command(menu::title::FILE, menu::row::EDIT_PICTURE, &ctx);
    assert_eq!(
        edit.spawn,
        [vec![
            std::ffi::OsString::from("reprise-paint"),
            path.clone().into()
        ]]
    );
    let shown = v.command(menu::title::FILE, menu::row::SHOW_IN_FOLDER, &ctx);
    assert_eq!(
        shown.spawn,
        [reprisefs::apps::open_location_argv(&path)],
        "Explorer opens on the folder with the picture selected"
    );
}

#[test]
fn edit_and_show_in_folder_grey_without_a_picture() {
    let mut v = Viewer::new(None);
    v.sync_menus();
    for row in [menu::row::EDIT_PICTURE, menu::row::SHOW_IN_FOLDER] {
        let item = &v.bar.menus[menu::title::FILE][row];
        assert!(matches!(item, MenuItem::Entry { enabled: false, .. }));
    }
}

#[test]
fn the_context_menu_opens_on_a_right_click_and_the_menu_key_and_takes_access_keys() {
    let dir = folder(&[("dunes.bmp", 4, 4)]);
    let path = dir.path().join("dunes.bmp");
    let mut v = opened(path.clone());
    let mut ctx = test_ctx();
    let right = Event::Pointer(PointerInput::Press {
        x: 160,
        y: 120,
        button: repriseapp::BTN_RIGHT,
        time: 0,
        mods: Mods::default(),
    });
    v.event(MAIN, right, &mut ctx);
    assert!(
        v.popup(MAIN, &ctx).is_some(),
        "a right-click opens the menu"
    );
    let f = Event::Key(KeyInput {
        sym: u32::from(b'f'),
        utf8: Some("f".into()),
        mods: Mods::default(),
        edit: None,
    });
    let shown = v.event(MAIN, f, &mut ctx);
    assert_eq!(shown.spawn, [reprisefs::apps::open_location_argv(&path)]);
    assert!(v.popup(MAIN, &ctx).is_none(), "choosing a row closes it");
    press(&mut v, keysym::MENU, &mut ctx);
    assert!(v.popup(MAIN, &ctx).is_some(), "the Menu key opens it");
    let e = Event::Key(KeyInput {
        sym: u32::from(b'e'),
        utf8: Some("e".into()),
        mods: Mods::default(),
        edit: None,
    });
    let edit = v.event(MAIN, e, &mut ctx);
    assert_eq!(
        edit.spawn,
        [vec![std::ffi::OsString::from("reprise-paint"), path.into()]]
    );
}

#[test]
fn the_context_menu_has_the_image_menus_flips_resize_and_crop() {
    use menu::{row, title};
    let dir = folder(&[("dunes.bmp", 4, 4)]);
    let mut v = opened(dir.path().join("dunes.bmp"));
    v.sync_menus();
    let rows = v.context_rows();
    let shown: Vec<MenuItem> = rows.iter().map(|(item, _)| item.clone()).collect();
    let image = &v.bar.menus[title::IMAGE][row::FLIP_H..=row::CROP];
    assert!(shown.windows(image.len()).any(|w| w == image), "{shown:?}");
    let mut keys: Vec<char> = rows.iter().filter_map(|(i, _)| i.access_key()).collect();
    let all = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), all, "each row has its own access key");
}

#[test]
fn a_picture_of_a_type_the_desktop_does_not_show_greys_its_background_row_and_says_what_to_do() {
    use menu::{row, title};
    let dir = folder(&[("a.bmp", 4, 4)]);
    std::fs::copy(dir.path().join("a.bmp"), dir.path().join("b.webp")).unwrap();
    let background = |path: Option<PathBuf>| {
        let mut v = path.map_or_else(|| Viewer::new(None), opened);
        v.sync_menus();
        match v.bar.row(title::FILE, row::BACKGROUND).0 {
            MenuItem::Entry {
                enabled, detail, ..
            } => (enabled, detail),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(background(Some(dir.path().join("a.bmp"))), (true, None));
    let first = Some("Save as PNG or JPEG first".to_string());
    assert_eq!(background(Some(dir.path().join("b.webp"))), (false, first));
    assert_eq!(background(None), (false, None), "no picture");
}

#[test]
fn a_file_that_is_no_picture_says_so_in_the_box() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("broken.png");
    std::fs::write(&p, b"not a picture").unwrap();
    let v = opened(p);
    assert_eq!(v.blank, Blank::Failed(load::cannot_open()));
    assert_eq!(v.blank_text(), load::cannot_open());
}

#[test]
fn a_missing_file_says_it_cannot_be_found() {
    let dir = tempfile::tempdir().unwrap();
    let v = opened(dir.path().join("nothere.bmp"));
    assert_eq!(v.blank, Blank::Failed(load::not_found()));
}

#[test]
fn the_status_bar_keeps_the_name_whole_at_200_percent_text() {
    use reprisekit::controls::statusbar;
    let long = "small-picture-with-a-longer-name.bmp";
    let dir = folder(&[(long, 48, 48)]);
    let shown = opened(dir.path().join(long));
    let missing = opened(dir.path().join("nothere.bmp"));
    let mut ctx = test_ctx().with_size((720, 540));
    let blue = reprisekit::interfaces::theme_for(Interface::Blue);
    ctx.theme = blue.with_form_text(200);
    let u = ctx.theme.text;
    let px = ctx.theme.fonts.size_px;
    for v in [&shown, &missing] {
        let (bar, r) = v.status(&ctx).expect("the status bar");
        let name = &bar.panels[0].text;
        let need = u.len(statusbar::fit_width(
            &ctx.text,
            name,
            px,
            statusbar::TEXT_PAD,
            u,
        ));
        let lay = statusbar::layout(&bar, r, u);
        assert!(lay[0].width >= need, "{name}: {} < {need}", lay[0].width);
    }
    let (bar, _) = missing.status(&ctx).unwrap();
    let texts: Vec<&str> = bar.panels.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(
        texts[1..],
        ["1 of 2"],
        "no empty panels beside a missing file"
    );

    ctx.theme = blue;
    let (bar, _) = shown.status(&ctx).unwrap();
    let widths: Vec<i32> = bar.panels.iter().map(|p| p.width).collect();
    assert_eq!(
        widths,
        [0, 80, 110, 80, 60],
        "at 100% the name fits beside every panel"
    );
}

#[test]
fn status_panels_left_out_for_a_long_name_are_still_read() {
    let long = "small-picture-with-a-longer-name.bmp";
    let dir = folder(&[(long, 48, 48)]);
    let mut v = opened(dir.path().join(long));
    let mut ctx = test_ctx().with_size((720, 540));
    ctx.theme = reprisekit::interfaces::theme_for(Interface::Blue).with_form_text(200);
    let (bar, _) = v.status(&ctx).unwrap();
    assert!(bar.panels.len() < 5, "the zoom panel is left out");
    let mut tree = Tree::new(reprisekit::access::node(
        reprisekit::access::accesskit::Role::Window,
        Rect::new(0, 0, 720, 540),
    ));
    v.access(MAIN, &mut tree, &ctx);
    let read: Vec<String> = (tree.nodes())
        .filter_map(|(_, n)| n.value().map(str::to_owned))
        .collect();
    for text in &v.status_texts(&ctx)[1..] {
        assert!(read.contains(text), "{text:?} is read");
    }
}

#[test]
fn a_title_follows_the_name_in_the_status_bar_and_gives_way_to_the_other_panels() {
    let dir = folder(&[("a.bmp", 48, 48), ("b.bmp", 48, 48)]);
    let path = dir.path().join("a.bmp");
    let title = format!("Boats\non the {} lake", "very ".repeat(20));
    if reprisefs::meta::set(&path, reprisefs::meta::TITLE, Some(&title)).is_err() {
        return;
    }
    let mut v = opened(path.clone());
    let mut ctx = test_ctx();
    let said = v.status_texts(&ctx)[0].clone();
    assert!(said.starts_with("a.bmp - Boats on the very"), "{said}");
    let (bar, _) = v.status(&ctx).unwrap();
    assert_eq!(bar.panels.len(), 5, "the title is cut, not the panels");
    let shown = v.generation;
    reprisefs::meta::set(&path, reprisefs::meta::TITLE, Some("Lake")).unwrap();
    assert!(v.event(MAIN, Event::Focus(true), &mut ctx).redraw);
    assert_eq!(v.status_texts(&ctx)[0], "a.bmp - Lake", "typed since");
    assert_eq!(v.generation, shown, "the picture is not shown again");
    v.note = Some("A note".into());
    assert_eq!(v.status_texts(&ctx)[0], "A note");
    press(&mut v, keysym::PAGE_DOWN, &mut ctx);
    assert_eq!(v.status_texts(&ctx)[0], "b.bmp");
}

use reprisekit::pins::fnv;

#[test]
fn the_main_window_is_pinned_per_interface_and_scale() {
    reprisekit::pins::fonts();
    let dir = folder(&[("a.bmp", 200, 120), ("b.bmp", 4, 4)]);
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for s in [1, 2] {
            let mut v = opened(dir.path().join("a.bmp"));
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(i);
            ctrl(&mut v, u32::from(b'r'), &mut ctx);
            ctrl(&mut v, u32::from(b'0'), &mut ctx);
            let mut c = Canvas::with_scale(320, 240, s);
            v.follow_scale(MAIN, s, &mut ctx);
            ctx.at_scale(s, |ctx| v.draw(MAIN, &mut c, ctx));
            got.push((format!("{i:?}@{s}"), fnv(&c)));
        }
    }
    let file = reprisekit::crate_dir!().join("tests/pins/main_window.txt");
    reprisekit::pins::check_file(&file, &got);
}

/// Toolbar buttons by their place in the strip.
const PREVIOUS: usize = 0;
const NEXT: usize = 1;
const ZOOM_IN: usize = 3;
const ROTATE_CW: usize = 9;
const SLIDESHOW: usize = 11;
const DELETE_BUTTON: usize = 13;

fn button_at(v: &Viewer, i: usize, ctx: &Ctx) -> (i32, i32) {
    let r = v.chrome(ctx).expect("a toolbar").fit.rects[i];
    (r.x + r.width / 2, r.y + r.height / 2)
}

fn motion(v: &mut Viewer, (x, y): (i32, i32), ctx: &mut Ctx) -> Reply {
    v.event(MAIN, Event::Pointer(PointerInput::Motion { x, y }), ctx)
}

/// A left click on toolbar button `i`.
fn click(v: &mut Viewer, i: usize, ctx: &mut Ctx) -> Reply {
    let (x, y) = button_at(v, i, ctx);
    let (button, mods) = (repriseapp::BTN_LEFT, Mods::default());
    let down = PointerInput::Press {
        x,
        y,
        button,
        time: 0,
        mods,
    };
    v.event(MAIN, Event::Pointer(down), ctx);
    let up = PointerInput::Release { x, y, button, mods };
    v.event(MAIN, Event::Pointer(up), ctx)
}

/// The viewer on `path` in a window whose toolbar has its icons.
fn tooled(path: PathBuf, ctx: &mut Ctx) -> Viewer {
    let mut v = opened(path);
    v.follow_scale(MAIN, 1, ctx);
    v
}

#[test]
fn the_toolbar_buttons_run_their_menu_rows() {
    let dir = folder(&[("a.bmp", 60, 20), ("b.bmp", 4, 4)]);
    let mut ctx = test_ctx().with_size((480, 240));
    let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
    click(&mut v, NEXT, &mut ctx);
    assert_eq!(name(&v), "b.bmp");
    click(&mut v, PREVIOUS, &mut ctx);
    assert_eq!(name(&v), "a.bmp");
    click(&mut v, ROTATE_CW, &mut ctx);
    assert_eq!(v.view.turns, 1);
    let lay = v.view_layout(&ctx);
    let before = lay.scale;
    click(&mut v, ZOOM_IN, &mut ctx);
    assert!(v.view_layout(&ctx).scale > before, "Zoom In zooms in");
    click(&mut v, DELETE_BUTTON, &mut ctx);
    assert!(v.delete.up().is_some(), "Delete asks first");
}

#[test]
fn a_press_dragged_off_its_button_runs_nothing() {
    let dir = folder(&[("a.bmp", 4, 4), ("b.bmp", 4, 4)]);
    let mut ctx = test_ctx();
    let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
    let (x, y) = button_at(&v, NEXT, &ctx);
    let (button, mods) = (repriseapp::BTN_LEFT, Mods::default());
    let down = PointerInput::Press {
        x,
        y,
        button,
        time: 0,
        mods,
    };
    v.event(MAIN, Event::Pointer(down), &mut ctx);
    assert_eq!(v.tools.bar.pressed, Some(NEXT));
    let up = PointerInput::Release {
        x: 160,
        y: 150,
        button,
        mods,
    };
    v.event(MAIN, Event::Pointer(up), &mut ctx);
    assert_eq!((name(&v), v.tools.bar.pressed), ("a.bmp".into(), None));
}

#[test]
fn a_button_greys_with_its_row_and_takes_no_press() {
    let dir = folder(&[("only.bmp", 4, 4)]);
    let mut ctx = test_ctx();
    let mut v = tooled(dir.path().join("only.bmp"), &mut ctx);
    let enabled = |v: &Viewer, i: usize| match &v.tools.bar.items[i] {
        reprisekit::controls::toolbar::Item::Button { enabled, .. } => *enabled,
        _ => panic!("button {i} is a separator"),
    };
    assert!(!enabled(&v, PREVIOUS) && !enabled(&v, NEXT), "one picture");
    assert!(enabled(&v, ZOOM_IN) && enabled(&v, SLIDESHOW));
    let mut tree = Tree::new(reprisekit::access::node(
        reprisekit::access::accesskit::Role::Window,
        Rect::new(0, 0, 320, 240),
    ));
    v.access(MAIN, &mut tree, &ctx);
    let button = reprisekit::access::accesskit::Role::Button;
    assert!(tree.find(button, "Rotate Clockwise").is_some());
    assert!(tree.find(button, "Next Picture").is_some());
    let r = click(&mut v, NEXT, &mut ctx);
    assert_eq!((name(&v), v.tools.bar.pressed), ("only.bmp".into(), None));
    assert!(!r.quit);
    v.event(MAIN, key(keysym::F11, Mods::default()), &mut ctx);
    assert!(v.chrome(&ctx).is_none(), "full screen shows no toolbar");
}

#[test]
fn a_rest_on_a_button_brings_up_its_name_and_key_and_a_key_takes_it_down() {
    let dir = folder(&[("a.bmp", 4, 4), ("b.bmp", 4, 4)]);
    let mut ctx = test_ctx();
    let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
    let at = button_at(&v, ZOOM_IN, &ctx);
    let r = motion(&mut v, at, &mut ctx);
    assert!(r.tick, "the rest ticks until the tip is due");
    assert_eq!(v.tools.bar.hot, Some(ZOOM_IN));
    assert!(v.event(MAIN, Event::Tick, &mut ctx).tick, "not due yet");
    let rest = v.tools.rest.as_mut().unwrap();
    rest.since -= Duration::from_secs(1);
    assert!(v.event(MAIN, Event::Tick, &mut ctx).redraw);
    assert!(v.tools.tip_up);
    assert_eq!(v.tip_text(ZOOM_IN).as_deref(), Some("Zoom In (Ctrl++)"));
    assert_eq!(v.tip_text(SLIDESHOW).as_deref(), Some("Slide Show (F5)"));
    let r = motion(&mut v, (at.0 + 1, at.1), &mut ctx);
    assert!(
        v.tools.tip_up && !r.tick,
        "the tip stays while the pointer stays"
    );
    v.event(MAIN, key(keysym::CONTROL_L, Mods::default()), &mut ctx);
    assert!(!v.tools.tip_up && v.tools.rest.is_none());
}

#[test]
fn the_tip_comes_up_under_the_pointer_at_scale_2() {
    let dir = folder(&[("a.bmp", 4, 4), ("b.bmp", 4, 4)]);
    let mut ctx = test_ctx();
    let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
    let at = button_at(&v, ZOOM_IN, &ctx);
    motion(&mut v, at, &mut ctx);
    let draw = |v: &mut Viewer, ctx: &mut Ctx| {
        let mut c = Canvas::with_scale(320, 240, 2);
        ctx.at_scale(2, |ctx| v.draw(MAIN, &mut c, ctx));
        c
    };
    let bare = draw(&mut v, &mut ctx);
    v.tools.tip_up = true;
    let tipped = draw(&mut v, &mut ctx);
    let w = bare.device_size().0 as usize;
    let changed: Vec<(usize, usize)> = (bare.pixels.iter().zip(&tipped.pixels))
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(i, _)| (i % w, i / w))
        .collect();
    let left = changed.iter().map(|p| p.0).min().expect("the tip drew");
    let top = changed.iter().map(|p| p.1).min().unwrap();
    let below = reprisekit::controls::tooltip::INFO_BELOW_POINTER;
    assert_eq!(
        (left as i32, top as i32),
        ((at.0 - 1) * 2, (at.1 + below) * 2),
        "the tip's corner is under the pointer in device px"
    );
}

#[test]
fn the_toolbar_is_pinned_per_interface_and_scale() {
    reprisekit::pins::fonts();
    let dir = folder(&[("only.bmp", 200, 120)]);
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue] {
        for s in [1, 2] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(i);
            let mut v = tooled(dir.path().join("only.bmp"), &mut ctx);
            let icon = reprisekit::art::icons::VIEWS_24.canvas_at(s);
            for item in &mut v.tools.bar.items {
                if let reprisekit::controls::toolbar::Item::Button { icon: slot, .. } = item {
                    *slot = Some(icon.clone());
                }
            }
            v.tools.bar.hot = Some(ZOOM_IN);
            let mut c = Canvas::with_scale(320, 240, s);
            ctx.at_scale(s, |ctx| v.draw(MAIN, &mut c, ctx));
            let ch = ctx.at_scale(s, |ctx| v.chrome(ctx)).unwrap();
            let band = Rect::new(0, 0, 320, ch.bottom).scaled(s);
            got.push((format!("{i:?}@{s}"), fnv(&c.copy_rect(band))));
        }
    }
    let file = reprisekit::crate_dir!().join("tests/pins/toolbar.txt");
    reprisekit::pins::check_file(&file, &got);
}

#[test]
fn the_desktop_defaults_open_every_type_the_viewer_declares() {
    let entry = include_str!("../../../../data/apps/reprise-imageviewer.desktop");
    let defaults = include_str!("../../../../data/reprise-mimeapps.list");
    let declared = entry.lines().find_map(|l| l.strip_prefix("MimeType="));
    let declared: Vec<&str> = declared
        .unwrap()
        .split(';')
        .filter(|t| !t.is_empty())
        .collect();
    assert!(declared.contains(&"image/jxl") && declared.contains(&"image/avif"));
    for t in declared {
        let line = format!("{t}=reprise-imageviewer.desktop");
        assert!(defaults.lines().any(|l| l == line), "{line} in the list");
    }
}

#[test]
fn an_opened_picture_goes_to_the_recent_files_and_its_neighbours_and_an_unreadable_one_do_not() {
    let dir = folder(&[("a.bmp", 4, 4), ("b.bmp", 4, 4)]);
    let xbel = dir.path().join("recently-used.xbel");
    let a = dir.path().join("a.bmp");
    let mut v = Viewer::new(None);
    let bad = dir.path().join("bad.bmp");
    std::fs::write(&bad, "not a picture").unwrap();
    v.recent = Recent::at(DESKTOP, Some(xbel.clone()));
    v.show(bad);
    v.show(a.clone());
    v.go(Step::Next);
    assert_eq!(v.folder.current(), Some(dir.path().join("b.bmp").as_path()));
    v.recent.settle();
    let marks = reprisefs::recent::RecentFiles::at(Some(xbel))
        .bookmarks()
        .to_vec();
    assert_eq!(marks.len(), 1, "{marks:?}");
    assert_eq!(marks[0].path, a);
    assert!(
        (marks[0].apps.iter()).any(|(_, exec)| exec.starts_with("'reprise-imageviewer ")),
        "recorded as Image Viewer's: {marks:?}"
    );
}

#[test]
fn the_window_grows_once_to_show_the_picture_it_opened_on_at_full_size() {
    let dir = folder(&[("dunes.bmp", 600, 500), ("tiny.bmp", 4, 4)]);
    let mut v = opened(dir.path().join("dunes.bmp"));
    let mut ctx = test_ctx();
    ctx.at_pick = true;
    let b = v.box_rect(&ctx);
    let chrome = (ctx.size.0 - b.width, ctx.size.1 - b.height);
    let r = v.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(r.size, Some((600 + chrome.0, 500 + chrome.1)));
    assert_eq!(Some(v.initial_size()), r.size, "its pick from now on");
    assert_eq!(v.event(MAIN, Event::Wake, &mut ctx).size, None, "once");

    let mut small = opened(dir.path().join("tiny.bmp"));
    assert_eq!(
        small.event(MAIN, Event::Wake, &mut ctx).size,
        None,
        "a small picture leaves the window at its own size"
    );
    let mut sized = opened(dir.path().join("dunes.bmp"));
    ctx.at_pick = false;
    assert_eq!(
        sized.event(MAIN, Event::Wake, &mut ctx).size,
        None,
        "a size the user or the compositor gave stands"
    );
}

#[test]
fn page_setup_and_print_sit_above_exit_in_the_file_menu() {
    let file = &menu::menus()[menu::title::FILE].1;
    let label = |r: usize| match &file[r] {
        reprisekit::controls::menu::MenuItem::Entry { label, .. } => label.clone(),
        _ => String::new(),
    };
    assert_eq!(label(menu::row::PAGE_SETUP), "Page Setup...");
    assert_eq!(label(menu::row::PREVIEW), "Print Preview...");
    assert_eq!(label(menu::row::PRINT), "Print...");
    assert_eq!(label(menu::row::EXIT), "Exit");
}

#[test]
fn the_sheet_lies_or_stands_as_the_picture_until_page_setup_turns_it() {
    use menu::{row, title};
    use reprisekit::controls::pagesetup::Scaling;
    let dir = folder(&[("1.bmp", 60, 40), ("2.bmp", 40, 60), ("3.bmp", 40, 40)]);
    let mut ctx = test_ctx();
    let mut v = opened(dir.path().join("1.bmp"));
    let sheet = |v: &mut Viewer, ctx: &Ctx| {
        v.command(title::FILE, row::PAGE_SETUP, ctx);
        (v.printing.setup.landscape, v.printing.setup.scaling)
    };
    let step = |v: &mut Viewer| v.step(Step::Next);
    assert_eq!(sheet(&mut v, &ctx), (true, Scaling::Fit));
    ctrl(&mut v, u32::from(b'r'), &mut ctx);
    assert!(!sheet(&mut v, &ctx).0, "a turned picture stands");
    step(&mut v);
    assert!(!sheet(&mut v, &ctx).0);
    let paper = repriseapp::print::PAGE_SETUP;
    let landscape = Event::Key(KeyInput {
        sym: u32::from('a'),
        utf8: Some("a".into()),
        mods: Mods {
            alt: true,
            ..Mods::default()
        },
        edit: Some(reprisekit::textedit::EditKey::Insert("a".into())),
    });
    v.event(paper, landscape, &mut ctx);
    v.event(paper, key(keysym::RETURN, Mods::default()), &mut ctx);
    for _ in 0..5 {
        assert!(sheet(&mut v, &ctx).0, "Landscape stays for every picture");
        v.event(paper, key(keysym::RETURN, Mods::default()), &mut ctx);
        step(&mut v);
    }
}

/// Points `$XDG_CACHE_HOME`, where copies out of compressed folders go, at a scratch folder once
/// per process.
fn scratch_cache() {
    static SCRATCH: std::sync::Once = std::sync::Once::new();
    SCRATCH.call_once(|| {
        let dir = std::env::temp_dir().join(format!("imageviewer-cache-{}", std::process::id()));
        // SAFETY: std serialises its own env access; no other test reads this variable.
        unsafe { std::env::set_var("XDG_CACHE_HOME", dir) };
    });
}

/// `Photos.zip` holding `a.bmp`, `b.bmp`, `notes.txt` and `sub/c.bmp`, and Explorer's copy of
/// its `a.bmp`.
fn zip_of_photos() -> (tempfile::TempDir, PathBuf, PathBuf) {
    scratch_cache();
    let dir = folder(&[("b.bmp", 4, 4), ("a.bmp", 2, 2)]);
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("sub/c.bmp"), bmp(3, 3)).unwrap();
    let zip = dir.path().join("Photos.zip");
    let made = std::process::Command::new("bsdtar")
        .args(["-c", "--format", "zip", "-f"])
        .arg(&zip)
        .arg("-C")
        .arg(dir.path())
        .args(["b.bmp", "notes.txt", "a.bmp", "sub/c.bmp"])
        .status()
        .unwrap();
    assert!(made.success());
    let copy = reprisefs::archive::scratch(&reprisefs::archive::Store::Cache)
        .unwrap()
        .join("a.bmp");
    std::fs::write(&copy, bmp(2, 2)).unwrap();
    reprisefs::archivecopy::set_origin(&copy, &zip, Path::new("a.bmp")).unwrap();
    (dir, zip, copy)
}

#[test]
fn next_and_previous_walk_the_pictures_of_the_compressed_folder_a_copy_came_out_of() {
    let (_dir, zip, copy) = zip_of_photos();
    let mut v = opened(copy.clone());
    assert_eq!(v.folder.position(), "1 of 2");
    assert_eq!(v.folder.current(), Some(copy.as_path()));
    v.go(Step::Next);
    let b = v.folder.current().unwrap().to_path_buf();
    assert_eq!(b.file_name().unwrap(), "b.bmp");
    assert!(
        reprisefs::archive::is_copy(&b),
        "b.bmp is copied out to show"
    );
    assert_eq!(v.picture.as_ref().map(|p| p.size()), Some((4, 4)));
    assert_eq!(v.folder.position(), "2 of 2");
    v.go(Step::Previous);
    let a = v.folder.current().unwrap().to_path_buf();
    assert_eq!(a.file_name().unwrap(), "a.bmp");
    assert_ne!(a, copy, "a.bmp is copied out again");
    assert_eq!(v.picture.as_ref().map(|p| p.size()), Some((2, 2)));
    assert_eq!(
        v.folder.pictures[1],
        zip.join("b.bmp"),
        "b.bmp stands as its address again"
    );
    goes(&b);
}

/// Waits until the copy at `path`, which another picture took the place of, is gone.
fn goes(path: &Path) {
    let until = Instant::now() + Duration::from_secs(60);
    while path.exists() {
        assert!(Instant::now() < until, "{} goes", path.display());
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_picture_copied_out_of_a_compressed_folder_can_be_pasted_once_another_shows() {
    let (_dir, _zip, copy) = zip_of_photos();
    let ctx = test_ctx();
    let mut v = opened(copy);
    let (jobs, queued) = std::sync::mpsc::channel();
    v.jobs = Some(jobs);
    v.go(Step::Next);
    v.sync_menus();
    for (title, row) in [
        (menu::title::EDIT, menu::row::COPY),
        (menu::title::FILE, menu::row::SHOW_IN_FOLDER),
    ] {
        assert!(!v.row_live(title, row), "b.bmp is no file yet");
    }
    v.jobs = None;
    for job in queued.try_iter() {
        v.handle(load::run(job));
    }
    v.sync_menus();
    let r = v.command(menu::title::EDIT, menu::row::COPY, &ctx);
    let paths = r.copy_files.expect("Copy copies").paths;
    v.go(Step::Next);
    let a = v.folder.current().unwrap().to_path_buf();
    v.go(Step::Next);
    goes(&a);
    assert_eq!(std::fs::read(&paths[0]).unwrap(), bmp(4, 4));
}

#[test]
fn a_shuffled_slideshow_in_a_compressed_folder_ends_its_round_and_back_retraces_it() {
    let (_dir, _zip, copy) = zip_of_photos();
    let mut ctx = test_ctx();
    let mut v = opened(copy);
    v.clock = Some(Instant::now());
    press(&mut v, keysym::F5, &mut ctx);
    v.command(menu::title::SLIDESHOW, slides::row::SHUFFLE, &ctx);
    v.command(menu::title::SLIDESHOW, slides::row::LOOP, &ctx);
    press(&mut v, keysym::RIGHT, &mut ctx);
    assert_eq!(name(&v), "b.bmp");
    press(&mut v, keysym::RIGHT, &mut ctx);
    assert_eq!(name(&v), "b.bmp", "a.bmp showed this round");
    assert!(!slide_row_live(&v, slides::row::NEXT));
    press(&mut v, keysym::LEFT, &mut ctx);
    assert_eq!(name(&v), "a.bmp", "Back retraces the round");
}

#[test]
fn a_picture_out_of_a_compressed_folder_offers_no_delete() {
    let (_dir, _zip, copy) = zip_of_photos();
    let mut v = opened(copy.clone());
    v.sync_menus();
    let enabled = match &v.bar.menus[menu::title::EDIT][menu::row::DELETE] {
        MenuItem::Entry { enabled, .. } => *enabled,
        _ => panic!("Delete is a row"),
    };
    assert!(!enabled, "Delete is greyed");
    v.ask_delete(false);
    assert!(v.delete.is_empty() && copy.exists(), "Delete does nothing");
}

#[test]
fn a_compressed_folders_pictures_are_those_beside_it_by_name_in_name_order() {
    let entry = |p: &str| reprisefs::archive::Entry {
        path: p.into(),
        kind: reprisefs::archive::Kind::File,
        size: 1,
        modified: None,
        mode: 0o644,
        crc: None,
    };
    let entries = [
        entry("img10.png"),
        entry("img9.png"),
        entry(".hidden.png"),
        entry("notes.txt"),
        entry("sub/deeper.png"),
    ];
    let picked = walk::pictures(&entries, Path::new(""));
    let names: Vec<_> = picked
        .iter()
        .map(|e| e.path.display().to_string())
        .collect();
    assert_eq!(
        names,
        ["img10.png", "img9.png"],
        "listing order, sorted when shown"
    );
    let (_dir, zip, copy) = zip_of_photos();
    let mut w = walk::Walk::of(&copy).expect("a copy that says where it came from");
    let listed = w.listed(picked);
    assert_eq!(listed, [zip.join("img9.png"), zip.join("img10.png")]);
}

mod glass {
    use super::*;
    use reprisekit::controls::commandbar::Hit;
    use reprisekit::controls::picturebar::{self, Button};

    fn glass_ctx() -> Ctx {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(Interface::Glass);
        ctx.size = (640, 480);
        ctx
    }

    fn left(v: &mut Viewer, (x, y): (i32, i32), ctx: &mut Ctx) -> Reply {
        let (button, mods) = (repriseapp::BTN_LEFT, Mods::default());
        let down = PointerInput::Press {
            x,
            y,
            button,
            time: 0,
            mods,
        };
        v.event(MAIN, Event::Pointer(down), ctx);
        let up = PointerInput::Release { x, y, button, mods };
        v.event(MAIN, Event::Pointer(up), ctx)
    }

    fn middle(r: Rect) -> (i32, i32) {
        (r.x + r.width / 2, r.y + r.height / 2)
    }

    fn strip_at(v: &Viewer, b: Button, ctx: &Ctx) -> (i32, i32) {
        middle(v.strip_layout(ctx).unwrap().rect(b).unwrap())
    }

    fn command_at(v: &Viewer, i: usize, ctx: &Ctx) -> (i32, i32) {
        middle(v.cmdbar_layout(ctx).unwrap().items[i].main)
    }

    #[test]
    fn the_command_bar_and_the_strip_stand_in_for_the_toolbar_only_under_glass() {
        let dir = folder(&[("a.bmp", 60, 20), ("b.bmp", 4, 4)]);
        let mut ctx = glass_ctx();
        let v = tooled(dir.path().join("a.bmp"), &mut ctx);
        assert!(v.chrome(&ctx).is_none(), "no toolbar");
        let bar = v.cmdbar_layout(&ctx).expect("a command bar").bar;
        let strip = v.strip_layout(&ctx).expect("a strip").strip;
        let status = v.status(&ctx).expect("the status bar").1;
        let b = v.box_rect(&ctx);
        assert_eq!(
            b.y,
            bar.bottom(),
            "the picture starts under the command bar"
        );
        assert_eq!(b.bottom(), status.y, "and ends over the status bar");
        assert_eq!(status.bottom(), strip.y, "which sits on the strip");
        assert_eq!(strip.bottom(), 480, "at the window's foot");
        let labels: Vec<&str> = v
            .commands
            .bar
            .left
            .iter()
            .map(|c| c.label.as_str())
            .collect();
        assert_eq!(labels, ["File", "Print", "Edit"]);
        for i in [Interface::Classic, Interface::Blue] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(i);
            assert!(v.chrome(&ctx).is_some(), "{i:?} keeps its toolbar");
            assert!(v.cmdbar_layout(&ctx).is_none() && v.strip_layout(&ctx).is_none());
        }
    }

    fn alt_tap(v: &mut Viewer, ctx: &mut Ctx) {
        let alt = KeyInput {
            sym: keysym::ALT_L,
            utf8: None,
            mods: Mods::default(),
            edit: None,
        };
        v.event(MAIN, Event::Key(alt.clone()), ctx);
        v.event(MAIN, Event::KeyUp(alt), ctx);
    }

    fn letter(ch: char, alt: bool) -> Event {
        let mods = Mods {
            alt,
            ..Mods::default()
        };
        Event::Key(KeyInput {
            sym: ch as u32,
            utf8: Some(ch.to_string()),
            mods,
            edit: None,
        })
    }

    #[test]
    fn the_menu_bar_hides_until_alt_and_a_second_alt_hides_it() {
        let dir = folder(&[("a.bmp", 60, 20)]);
        let mut ctx = glass_ctx();
        let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
        assert!(!v.menu_shown(&ctx));
        assert_eq!(
            v.cmdbar_layout(&ctx).unwrap().bar.y,
            0,
            "the command bar tops the window"
        );
        let at = command_at(&v, 0, &ctx);
        left(&mut v, at, &mut ctx);
        assert_eq!(v.bar.open, None, "a press there is the command bar's");
        press(&mut v, keysym::ESCAPE, &mut ctx);
        let picture = v.box_rect(&ctx);
        alt_tap(&mut v, &mut ctx);
        assert!(v.menu_shown(&ctx));
        assert_eq!(v.bar.active, Some(0), "File is lit");
        let row = reprisekit::controls::menubar::bar_h(&ctx.theme.controls());
        assert_eq!(v.cmdbar_layout(&ctx).unwrap().bar.y, row);
        assert_eq!(
            v.box_rect(&ctx).y,
            picture.y + row,
            "the picture moves down"
        );
        alt_tap(&mut v, &mut ctx);
        assert!(!v.menu_shown(&ctx));
        assert_eq!(v.box_rect(&ctx), picture);
        for i in [Interface::Classic, Interface::Blue] {
            ctx.theme = reprisekit::interfaces::theme_for(i);
            assert!(v.menu_shown(&ctx), "{i:?} always shows its menu bar");
        }
    }

    #[test]
    fn alt_f_opens_file_with_the_bar_hidden_and_escape_hides_it_again() {
        let dir = folder(&[("a.bmp", 60, 20)]);
        let mut ctx = glass_ctx();
        let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
        v.event(MAIN, letter('f', true), &mut ctx);
        assert_eq!(v.bar.open, Some(0), "File opens");
        assert!(v.menu_shown(&ctx), "the bar shows with it");
        press(&mut v, keysym::ESCAPE, &mut ctx);
        press(&mut v, keysym::ESCAPE, &mut ctx);
        assert!(!v.menu_shown(&ctx));
    }

    #[test]
    fn file_menu_bar_keeps_the_menu_bar_shown() {
        let dir = folder(&[("a.bmp", 60, 20)]);
        let mut ctx = glass_ctx();
        let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
        let at = command_at(&v, 0, &ctx);
        left(&mut v, at, &mut ctx);
        v.event(MAIN, letter('m', false), &mut ctx);
        assert!(v.popup(MAIN, &ctx).is_none(), "Menu Bar closes the menu");
        assert!(v.menu_shown(&ctx), "and keeps the bar shown");
        let at = middle(v.view_layout(&ctx).view);
        left(&mut v, at, &mut ctx);
        assert!(v.menu_shown(&ctx), "a click in the picture leaves it shown");
        let at = command_at(&v, 0, &ctx);
        left(&mut v, at, &mut ctx);
        v.event(MAIN, letter('m', false), &mut ctx);
        assert!(!v.menu_shown(&ctx), "Menu Bar again hides it");
    }

    #[test]
    fn full_screen_shows_neither_bar() {
        let dir = folder(&[("a.bmp", 60, 20)]);
        let mut ctx = glass_ctx();
        let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
        press(&mut v, keysym::F11, &mut ctx);
        assert!(v.cmdbar_layout(&ctx).is_none() && v.strip_layout(&ctx).is_none());
        assert_eq!(v.box_rect(&ctx), Rect::new(0, 0, 640, 480));
    }

    #[test]
    fn the_strip_buttons_run_their_rows_and_the_size_button_toggles_fit_and_actual_size() {
        let dir = folder(&[("a.bmp", 2000, 1000), ("b.bmp", 4, 4)]);
        let mut ctx = glass_ctx();
        let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
        let at = strip_at(&v, Button::Next, &ctx);
        left(&mut v, at, &mut ctx);
        assert_eq!(name(&v), "b.bmp");
        let at = strip_at(&v, Button::Previous, &ctx);
        left(&mut v, at, &mut ctx);
        assert_eq!(name(&v), "a.bmp");
        let at = strip_at(&v, Button::RotateRight, &ctx);
        left(&mut v, at, &mut ctx);
        assert_eq!(v.view.turns, 1);
        let at = strip_at(&v, Button::Size, &ctx);
        assert!(v.strip_model().fitted);
        left(&mut v, at, &mut ctx);
        assert_eq!(
            v.view_layout(&ctx).scale,
            1.0,
            "fitted, it shows actual size"
        );
        left(&mut v, at, &mut ctx);
        assert_eq!(v.view.zoom, Zoom::Fit, "zoomed, it fits again");
        let at = strip_at(&v, Button::Delete, &ctx);
        left(&mut v, at, &mut ctx);
        assert!(v.delete.up().is_some(), "Delete asks first");
    }

    #[test]
    fn the_round_button_starts_the_slide_show_and_a_rest_names_it() {
        let dir = folder(&[("a.bmp", 4, 4), ("b.bmp", 4, 4)]);
        let mut ctx = glass_ctx();
        let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
        let at = strip_at(&v, Button::SlideShow, &ctx);
        motion(&mut v, at, &mut ctx);
        assert_eq!(v.strip_model().hot, Some(Button::SlideShow));
        let i = v.tools.rest.expect("a rest").on;
        assert_eq!(v.tip_text(i).as_deref(), Some("Slide Show (F5)"));
        left(&mut v, at, &mut ctx);
        assert!(
            v.slide_due.is_some() && v.full,
            "the slide show runs full screen"
        );
    }

    #[test]
    fn a_greyed_strip_button_lights_nothing_and_takes_no_press() {
        let dir = folder(&[("only.bmp", 4, 4)]);
        let mut ctx = glass_ctx();
        let mut v = tooled(dir.path().join("only.bmp"), &mut ctx);
        let bar = v.strip_model();
        assert!(!bar.is_live(Button::Previous) && !bar.is_live(Button::Next));
        let at = strip_at(&v, Button::Next, &ctx);
        motion(&mut v, at, &mut ctx);
        assert_eq!(v.strip_model().hot, None);
        left(&mut v, at, &mut ctx);
        assert_eq!(name(&v), "only.bmp");
    }

    #[test]
    fn edit_and_print_run_their_rows_and_file_and_print_drop_open_menus() {
        let dir = folder(&[("dunes.bmp", 4, 4)]);
        let path = dir.path().join("dunes.bmp");
        let mut ctx = glass_ctx();
        let mut v = tooled(path.clone(), &mut ctx);
        let at = command_at(&v, 2, &ctx);
        let edit = left(&mut v, at, &mut ctx);
        assert_eq!(
            edit.spawn,
            [vec![std::ffi::OsString::from("reprise-paint"), path.into()]]
        );
        let at = command_at(&v, 0, &ctx);
        left(&mut v, at, &mut ctx);
        assert!(v.popup(MAIN, &ctx).is_some(), "File opens its menu");
        assert_eq!(v.commands.bar.pressed, Some(Hit::Item(0)), "shown held");
        press(&mut v, keysym::ESCAPE, &mut ctx);
        assert!(v.popup(MAIN, &ctx).is_none());
        assert_eq!(v.commands.bar.pressed, None, "let go once the menu closes");
        let drop = v.cmdbar_layout(&ctx).unwrap().items[1]
            .drop
            .expect("Print splits");
        left(&mut v, middle(drop), &mut ctx);
        assert!(v.popup(MAIN, &ctx).is_some(), "Print's drop opens its menu");
        assert_eq!(v.commands.bar.pressed, Some(Hit::ItemDrop(1)));
    }

    #[test]
    fn a_menu_the_command_bar_opens_is_in_the_tree_with_its_rows() {
        use reprisekit::access::accesskit::Role;
        let dir = folder(&[("dunes.bmp", 4, 4)]);
        let mut ctx = glass_ctx();
        let mut v = tooled(dir.path().join("dunes.bmp"), &mut ctx);
        let at = command_at(&v, 0, &ctx);
        left(&mut v, at, &mut ctx);
        let mut tree = Tree::window("Image Viewer", (640, 480));
        v.access(MAIN, &mut tree, &ctx);
        let rows: Vec<String> = (tree.nodes())
            .filter(|(_, n)| n.role() == Role::MenuItem)
            .filter_map(|(_, n)| n.label().map(str::to_owned))
            .collect();
        assert!(
            rows.iter().any(|l| l.contains("Open")) && rows.iter().any(|l| l.contains("xit")),
            "File's rows are read: {rows:?}"
        );
        assert!(tree.nodes().any(|(_, n)| n.role() == Role::Menu));
        let focus = tree.get(tree.focus()).map(|n| n.role());
        assert!(
            matches!(focus, Some(Role::Menu | Role::MenuItem)),
            "the open menu has the keyboard, not {focus:?}"
        );
    }

    #[test]
    fn the_more_menu_lists_file_then_print_and_edit_and_keeps_exit_last() {
        let dir = folder(&[("dunes.bmp", 4, 4)]);
        let mut ctx = glass_ctx();
        let v = tooled(dir.path().join("dunes.bmp"), &mut ctx);
        ctx.size = (90, 480);
        let l = v.cmdbar_layout(&ctx).unwrap();
        assert_eq!(v.commands.bar.folded(&l).count(), 3, "all three fold");
        let rows: Vec<String> = (v.folded_rows(&l).into_iter())
            .map(|(item, _)| match item {
                MenuItem::Entry { label, .. } => label,
                _ => "-".into(),
            })
            .collect();
        assert_eq!(rows.first().map(String::as_str), Some("Open..."));
        assert_eq!(
            rows[rows.len() - 5..],
            ["-", "Print...", "Edit", "-", "Exit"],
            "{rows:?}"
        );
    }

    #[test]
    fn print_and_edit_grey_without_a_picture() {
        let mut v = Viewer::new(None);
        v.sync_menus();
        let live: Vec<bool> = v.commands.bar.left.iter().map(|c| c.enabled).collect();
        assert_eq!(live, [true, false, false], "File always opens its menu");
    }

    #[test]
    fn tab_walks_the_picture_the_command_bar_and_the_strip_and_keys_run_them() {
        let dir = folder(&[("a.bmp", 4, 4), ("b.bmp", 4, 4)]);
        let mut ctx = glass_ctx();
        let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
        let focused = |v: &mut Viewer, ctx: &Ctx| {
            let mut tree = Tree::new(reprisekit::access::node(
                reprisekit::access::accesskit::Role::Window,
                Rect::new(0, 0, 640, 480),
            ));
            v.access(MAIN, &mut tree, ctx);
            let id = tree.focus();
            tree.get(id).and_then(|n| n.label().map(str::to_owned))
        };
        press(&mut v, keysym::TAB, &mut ctx);
        assert_eq!(v.commands.bar.focus, Some(Hit::Item(0)));
        assert_eq!(focused(&mut v, &ctx).as_deref(), Some("File"));
        press(&mut v, keysym::RIGHT, &mut ctx);
        assert_eq!(
            v.commands.bar.focus,
            Some(Hit::Item(1)),
            "Right walks the bar"
        );
        assert_eq!(name(&v), "a.bmp", "and leaves the picture be");
        press(&mut v, keysym::TAB, &mut ctx);
        assert_eq!((v.pane, v.commands.bar.focus), (strip::Pane::Strip, None));
        assert_eq!(focused(&mut v, &ctx).as_deref(), Some("Zoom In"));
        press(&mut v, keysym::END, &mut ctx);
        press(&mut v, keysym::LEFT, &mut ctx);
        press(&mut v, keysym::LEFT, &mut ctx);
        press(&mut v, keysym::LEFT, &mut ctx);
        assert_eq!(v.strip_model().focus, Some(Button::Next));
        press(&mut v, keysym::RETURN, &mut ctx);
        assert_eq!(name(&v), "b.bmp", "Enter runs Next");
        press(&mut v, keysym::ESCAPE, &mut ctx);
        assert_eq!(v.pane, strip::Pane::Picture);
        press(&mut v, keysym::LEFT, &mut ctx);
        assert_eq!(name(&v), "a.bmp", "the picture has the arrows again");
        v.event(
            MAIN,
            key(
                keysym::ISO_LEFT_TAB,
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            ),
            &mut ctx,
        );
        assert_eq!(
            v.strip_model().focus,
            Some(Button::Delete),
            "Shift+Tab comes in at the end"
        );
        assert_eq!(focused(&mut v, &ctx).as_deref(), Some("Delete"));
    }

    #[test]
    fn tab_leaves_the_picture_be_outside_glass() {
        let dir = folder(&[("a.bmp", 4, 4)]);
        let mut ctx = test_ctx();
        let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
        let r = press(&mut v, keysym::TAB, &mut ctx);
        assert!(!r.redraw && v.pane == strip::Pane::Picture);
    }

    #[test]
    fn the_box_takes_a_pale_ground_under_glass() {
        let dir = folder(&[("a.bmp", 20, 200)]);
        let mut ctx = glass_ctx();
        let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
        let mut c = Canvas::with_scale(640, 480, 1);
        v.draw(MAIN, &mut c, &ctx);
        let b = v.box_rect(&ctx);
        let want = picturebar::ground(&ctx.theme.paint()).unwrap();
        let px = c.get(b.x + 4, b.y + 4);
        let got = reprisekit::theme::Color::rgb((px >> 16) as u8, (px >> 8) as u8, px as u8);
        assert_eq!(got, want, "the letterbox");
        assert_eq!(want, reprisekit::theme::Color::rgb(0xEE, 0xF3, 0xFA));
    }

    #[test]
    fn the_glass_bars_are_pinned_per_mode_and_scale() {
        reprisekit::pins::fonts();
        let dir = folder(&[("a.bmp", 200, 120), ("b.bmp", 4, 4)]);
        let mut got = Vec::new();
        for mode in reprisekit::glass::Mode::ALL {
            for s in [1, 2] {
                let mut ctx = glass_ctx();
                let g = reprisekit::glass::Settings {
                    mode,
                    ..Default::default()
                };
                ctx.theme = reprisekit::interfaces::theme_with(
                    Interface::Glass,
                    Default::default(),
                    false,
                    &g,
                );
                let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
                let at = command_at(&v, 1, &ctx);
                motion(&mut v, at, &mut ctx);
                let mut c = Canvas::with_scale(640, 480, s);
                v.follow_scale(MAIN, s, &mut ctx);
                ctx.at_scale(s, |ctx| v.draw(MAIN, &mut c, ctx));
                got.push((format!("{mode:?}@{s}"), fnv(&c)));
                alt_tap(&mut v, &mut ctx);
                let mut c = Canvas::with_scale(640, 480, s);
                ctx.at_scale(s, |ctx| v.draw(MAIN, &mut c, ctx));
                got.push((format!("{mode:?}@{s} menu bar"), fnv(&c)));
            }
        }
        let file = reprisekit::crate_dir!().join("tests/pins/glass_bars.txt");
        reprisekit::pins::check_file(&file, &got);
    }
}

/// Lands the write running on its worker through wakes, as the program's loop does; the reply
/// of the wake it landed on.
fn land(v: &mut Viewer, ctx: &mut Ctx) -> Reply {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let reply = v.event(MAIN, Event::Wake, ctx);
        if v.saving.is_none() {
            return reply;
        }
        assert!(Instant::now() < until, "the write ends");
        std::thread::sleep(Duration::from_millis(2));
    }
}

mod saving {
    use super::*;
    use crate::resize::Resize;
    use image::ImageEncoder as _;
    use reprisefs::orient::Orient;
    use reprisefs::pngturn::Encoder;
    use reprisefs::stillfile::Pixels;
    use reprisefs::stillfile::Still;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    /// A 4x2 PNG, every pixel its own colour, its left column half see-through.
    fn see_through_png() -> Vec<u8> {
        let img = see_through_png_pixels();
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(img.as_raw(), 4, 2, image::ExtendedColorType::Rgba8)
            .unwrap();
        bytes
    }

    fn see_through_png_pixels() -> image::RgbaImage {
        image::RgbaImage::from_fn(4, 2, |x, y| {
            image::Rgba([
                x as u8 * 60,
                y as u8 * 100,
                30,
                if x == 0 { 128 } else { 255 },
            ])
        })
    }

    /// A 6x4 JPEG at quality 100, every pixel its own colour, with `exif` (a TIFF from its
    /// byte-order mark) when given.
    fn jpeg(exif: Option<Vec<u8>>) -> Vec<u8> {
        let img =
            image::RgbImage::from_fn(6, 4, |x, y| image::Rgb([x as u8 * 40, y as u8 * 60, 200]));
        let mut bytes = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 100);
        if let Some(exif) = exif {
            enc.set_exif_metadata(exif).unwrap();
        }
        enc.write_image(img.as_raw(), 6, 4, image::ExtendedColorType::Rgb8)
            .unwrap();
        bytes
    }

    fn rgba(path: &Path) -> image::RgbaImage {
        image::load_from_memory(&std::fs::read(path).unwrap())
            .unwrap()
            .to_rgba8()
    }

    fn near(a: [u8; 4], b: [u8; 4], by: u8) -> bool {
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= by)
    }

    /// Save As in `v` onto `path`, Files of type on row `filter`.
    fn save_as(v: &mut Viewer, ctx: &mut Ctx, path: PathBuf, filter: usize) {
        v.saveas_dialog();
        v.saveas
            .as_mut()
            .expect("Save As is up")
            .dlg
            .set_filter(filter);
        v.saveas_picked(path);
        land(v, ctx);
    }

    /// Answers the question up: Yes, or the default No.
    pub(super) fn answer(v: &mut Viewer, ctx: &mut Ctx, yes: bool) {
        let win = v.questions.win().expect("a question is up");
        if yes {
            v.event(win, key(keysym::TAB, Mods::default()), ctx);
        }
        v.event(win, key(keysym::RETURN, Mods::default()), ctx);
        assert!(v.questions.is_empty(), "the question is answered");
    }

    pub(super) fn question(v: &Viewer) -> Option<String> {
        v.questions.up().map(|(b, _)| b.fields.text.clone())
    }

    fn error(v: &Viewer) -> Option<String> {
        v.error.shown().map(|b| b.fields.text.clone())
    }

    /// A 6x2 animated PNG, red then blue.
    fn apng() -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, 6, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_animated(2, 0).unwrap();
        let mut w = enc.write_header().unwrap();
        for c in [[255, 0, 0, 255], [0, 0, 255, 255]] {
            w.write_image_data(&c.repeat(12)).unwrap();
        }
        w.finish().unwrap();
        out
    }

    /// [`apng`] with `tiff` in an eXIf chunk.
    fn apng_with_exif(tiff: &[u8]) -> Vec<u8> {
        let png = apng();
        let exif = reprisefs::pngturn::chunk(*b"eXIf", tiff).unwrap();
        [&png[..33], &exif, &png[33..]].concat()
    }

    #[test]
    fn save_as_writes_png_with_its_alpha_and_jpeg_and_bmp_on_white() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("pic.png");
        std::fs::write(&png, see_through_png()).unwrap();
        let mut ctx = test_ctx();
        let want = rgba(&png);
        for (filter, ext) in [(0, "png"), (1, "jpg"), (3, "bmp")] {
            let mut v = opened(png.clone());
            save_as(
                &mut v,
                &mut ctx,
                dir.path().join(format!("{ext}copy")),
                filter,
            );
            let out = dir.path().join(format!("{ext}copy.{ext}"));
            let got = rgba(&out);
            assert_eq!(got.dimensions(), (4, 2), "{ext}");
            assert_eq!(v.folder.current(), Some(out.as_path()), "the copy shows");
            let left = got.get_pixel(0, 1).0;
            match ext {
                "png" => {
                    for (g, w) in got.pixels().zip(want.pixels()) {
                        assert!(near(g.0, w.0, 1), "{g:?} for {w:?}");
                        assert_eq!(g.0[3], w.0[3], "the alpha as it was");
                    }
                }
                _ => {
                    // A JPEG's halved chroma blurs the column into its neighbour.
                    let by = if ext == "jpg" { 20 } else { 2 };
                    assert!(
                        near(left, [127, 177, 142, 255], by),
                        "{ext}: half see-through drawn on white, {left:?}"
                    );
                    assert!(near(got.get_pixel(3, 0).0, [180, 0, 30, 255], by), "{ext}");
                }
            }
        }
    }

    #[test]
    fn picking_jpeg_in_save_as_renames_the_png_and_writes_a_jpeg_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("b-dark.png");
        std::fs::write(&png, see_through_png()).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(png.clone());
        v.saveas_dialog();
        let quality_on = |v: &Viewer| {
            let form = v.saveas.as_ref().unwrap().dlg.extra().unwrap();
            form.items.iter().all(|i| match &i.control {
                reprisekit::controls::form::Control::Combo(c) => c.enabled,
                reprisekit::controls::form::Control::Label { enabled, .. } => *enabled,
                _ => true,
            })
        };
        assert!(!quality_on(&v), "Quality greys under PNG");
        v.event(save::SAVE_AS, key(keysym::TAB, Mods::default()), &mut ctx);
        v.event(save::SAVE_AS, key(keysym::DOWN, Mods::default()), &mut ctx);
        let dlg = &v.saveas.as_ref().unwrap().dlg;
        assert_eq!((dlg.filter(), dlg.file_name()), (1, "b-dark.jpg"));
        assert!(quality_on(&v), "Quality takes input under JPEG");
        let name = v.saveas.as_ref().unwrap().dlg.file_name().to_string();
        v.saveas_picked(dir.path().join(name));
        land(&mut v, &mut ctx);
        let jpg = std::fs::read(dir.path().join("b-dark.jpg")).unwrap();
        assert_eq!(&jpg[..3], &[0xFF, 0xD8, 0xFF], "a JPEG is written");
        assert_eq!(
            std::fs::read(&png).unwrap(),
            see_through_png(),
            "the PNG is left alone"
        );
    }

    #[test]
    fn save_as_a_jpeg_xl_hands_the_encoder_the_alpha() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("pic.png");
        std::fs::write(&png, see_through_png()).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(png);
        v.encoder = |px, w, h, how, _| {
            let said = match px {
                Pixels::Rgba(b) => format!("rgba {} alpha {}", b.len(), b[3]),
                Pixels::Rgb(b) => format!("rgb {}", b.len()),
            };
            Ok(format!("{said} {w}x{h} {}", how.extension())
                .into_bytes()
                .into())
        };
        save_as(&mut v, &mut ctx, dir.path().join("pic"), 2);
        let out = std::fs::read_to_string(dir.path().join("pic.jxl")).unwrap();
        assert_eq!(out, "rgba 32 alpha 128 4x2 jxl");
    }

    #[test]
    fn save_as_onto_the_jpeg_shown_asks_before_it_loses_quality_and_onto_another_file_asks_to_replace()
     {
        let dir = tempfile::tempdir().unwrap();
        let jpg = dir.path().join("a.jpg");
        let other = dir.path().join("b.png");
        std::fs::write(&jpg, jpeg(None)).unwrap();
        std::fs::write(&other, b"old").unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(jpg.clone());
        v.saveas_dialog();
        v.saveas_picked(jpg.clone());
        assert!(v.saving.is_none(), "nothing is written before the answer");
        assert_eq!(
            question(&v).as_deref(),
            Some(
                "a.jpg is the picture shown. Saving it again as a JPEG lowers its quality.\n\
                 Do you want to replace it?"
            )
        );
        answer(&mut v, &mut ctx, false);
        assert_eq!(std::fs::read(&jpg).unwrap(), jpeg(None), "No leaves it");
        assert!(v.saveas.is_some(), "Save As stays up");

        v.saveas.as_mut().unwrap().dlg.set_filter(0);
        v.saveas_picked(other.clone());
        assert_eq!(
            question(&v),
            Some(format!(
                "{} already exists.\nDo you want to replace it?",
                other.display()
            ))
        );
        answer(&mut v, &mut ctx, true);
        land(&mut v, &mut ctx);
        assert_eq!(rgba(&other).dimensions(), (6, 4));
        assert!(v.saveas.is_none());
    }

    #[test]
    fn a_saved_copy_goes_to_the_recent_files_and_the_folder_walk() {
        let dir = folder(&[("a.bmp", 4, 4), ("c.bmp", 4, 4)]);
        let xbel = dir.path().join("recently-used.xbel");
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.recent = Recent::at(DESKTOP, Some(xbel.clone()));
        save_as(&mut v, &mut ctx, dir.path().join("b"), 0);
        let b = dir.path().join("b.png");
        assert_eq!(v.folder.current(), Some(b.as_path()));
        assert_eq!(v.folder.position(), "2 of 3");
        v.recent.settle();
        let marks = reprisefs::recent::RecentFiles::at(Some(xbel))
            .bookmarks()
            .to_vec();
        assert!(marks.iter().any(|m| m.path == b), "{marks:?}");
    }

    #[test]
    fn rotating_a_jpeg_rewrites_its_orientation_and_leaves_the_coded_picture_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.jpg");
        let before = jpeg(None);
        std::fs::write(&path, &before).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        let shown = v.picture.as_ref().unwrap().frames[0].0.clone();
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        assert_eq!(v.status_texts(&ctx)[0], "Saving the picture...");
        land(&mut v, &mut ctx);
        let after = std::fs::read(&path).unwrap();
        assert!(
            after.len() > before.len() && after.ends_with(&before[20..]),
            "a segment in front"
        );
        assert_eq!(v.status_texts(&ctx)[2], "4 x 6");
        assert_eq!(v.view.turns, 0, "the picture turned, not the view");
        let now = &v.picture.as_ref().unwrap().frames[0].0;
        assert!(now.pixels == Orient::CW.apply(&shown.pixels, (6, 4)));
        let reopened = opened(path.clone());
        assert!(reopened.picture.as_ref().unwrap().frames[0].0.pixels == now.pixels);

        v.command(menu::title::IMAGE, menu::row::FLIP_H, &ctx);
        land(&mut v, &mut ctx);
        assert_eq!(
            std::fs::read(&path).unwrap().len(),
            after.len(),
            "the tag rewritten"
        );
        let flipped = opened(path).picture.unwrap().frames[0].0.clone();
        assert!(flipped.pixels == Orient::CW.then(Orient::FLIP_H).apply(&shown.pixels, (6, 4)));
    }

    #[test]
    fn a_jpeg_turn_keeps_the_files_mode_and_writes_through_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("shared")).unwrap();
        let real = dir.path().join("shared/photo.jpg");
        let link = dir.path().join("photo.jpg");
        std::fs::write(&real, jpeg(None)).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink("shared/photo.jpg", &link).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(link.clone());
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        land(&mut v, &mut ctx);
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(opened(real.clone()).status_texts(&ctx)[2], "4 x 6");
        let mode = std::fs::metadata(&real).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
        let names: Vec<_> = std::fs::read_dir(dir.path().join("shared"))
            .unwrap()
            .collect();
        assert_eq!(names.len(), 1, "no temporary file left");
    }

    #[test]
    fn a_png_or_an_animated_png_turns_on_screen_only_and_leaves_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        for (name, bytes, animated, turned, note) in [
            (
                "still.png",
                see_through_png(),
                false,
                "2 x 4",
                "Leaving the picture asks to save the turn.",
            ),
            (
                "spin.png",
                apng(),
                true,
                "2 x 6",
                "Only a JPEG turns in its file.",
            ),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, &bytes).unwrap();
            let mut v = opened(path.clone());
            assert_eq!(v.picture.as_ref().unwrap().animated(), animated, "{name}");
            ctrl(&mut v, u32::from(b'r'), &mut ctx);
            assert!(v.saving.is_none() && v.questions.is_empty(), "{name}");
            assert_eq!(v.view.turns, 1, "{name}");
            assert_eq!(v.status_texts(&ctx)[2], turned, "{name}");
            assert_eq!(v.status_texts(&ctx)[0], note, "{name}");
            let flip = &v.bar.menus[menu::title::IMAGE][menu::row::FLIP_H];
            assert!(matches!(flip, MenuItem::Entry { enabled: false, .. }));
            v.command(menu::title::IMAGE, menu::row::FLIP_H, &ctx);
            assert_eq!(v.view.turns, 1, "{name}: a flip does nothing");
            assert_eq!(
                std::fs::read(&path).unwrap(),
                bytes,
                "{name} is left as it was"
            );
        }
    }

    #[test]
    fn save_as_onto_an_animated_png_shown_as_a_still_says_the_other_frames_go() {
        let small = repriseapp::decode::Budget {
            pixels: 60,
            ..repriseapp::decode::Budget::viewer()
        };
        let p = crate::load::picture(&apng(), small).unwrap();
        assert_eq!(p.frames.len(), 1, "two 6x2 frames pass the budget");
        assert!(p.animated_file);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("spin.png");
        std::fs::write(&path, apng()).unwrap();
        let mut v = opened(path.clone());
        v.picture = Some(p);
        v.saveas_dialog();
        v.saveas_picked(path);
        assert_eq!(
            question(&v).as_deref(),
            Some(
                "spin.png is the picture shown. Saving over it keeps only the frame shown.\n\
                 Do you want to replace it?"
            )
        );
    }

    /// Presses the button `tabs` Tabs past the default of the question up.
    fn press_button(v: &mut Viewer, ctx: &mut Ctx, tabs: usize) -> Reply {
        let win = v.questions.win().expect("a question is up");
        for _ in 0..tabs {
            v.event(win, key(keysym::TAB, Mods::default()), ctx);
        }
        v.event(win, key(keysym::RETURN, Mods::default()), ctx)
    }

    #[test]
    fn leaving_a_turn_on_screen_asks_and_no_drops_it_with_the_note() {
        let dir = folder(&[("a.bmp", 4, 2), ("b.bmp", 4, 4)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        assert_eq!(v.status_texts(&ctx)[0], "Only a JPEG turns in its file.");
        v.go(Step::Next);
        assert_eq!(
            question(&v).as_deref(),
            Some("a.bmp is turned on screen only. Do you want to save the turned picture?")
        );
        press_button(&mut v, &mut ctx, 2);
        assert!(v.questions.is_empty(), "Cancel stays");
        assert_eq!(v.view.turns, 1);
        v.go(Step::Next);
        press_button(&mut v, &mut ctx, 1);
        assert_eq!(v.status_texts(&ctx)[0], "b.bmp", "No goes on");
    }

    #[test]
    fn closing_on_a_turn_on_screen_asks_and_yes_closes_once_it_saves() {
        let dir = folder(&[("a.bmp", 4, 2)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        let r = v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(r.quit, "an unturned picture closes at once");
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        let r = v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(!r.quit && question(&v).is_some());
        let r = v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(!r.quit && v.questions.len() == 1, "asked once");
        let turned = "The picture is turned on screen only and not saved";
        assert_eq!(v.unsaved.lock().unwrap().as_deref(), Some(turned));
        let r = press_button(&mut v, &mut ctx, 0);
        assert!(!r.quit && v.saveas.is_some(), "Yes opens Save As");
        v.saveas_picked(dir.path().join("turned.png"));
        assert!(
            land(&mut v, &mut ctx).quit,
            "the save done, the close goes on"
        );
        assert!(dir.path().join("turned.png").exists());
        let mut v = opened(dir.path().join("a.bmp"));
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(press_button(&mut v, &mut ctx, 1).quit, "No closes");
    }

    #[test]
    fn yes_on_a_step_saves_the_copy_elsewhere_then_steps_in_the_folder() {
        let dir = folder(&[("a.bmp", 4, 2), ("b.bmp", 4, 4), ("c.bmp", 2, 2)]);
        let other = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.go(Step::Next);
        press_button(&mut v, &mut ctx, 0);
        v.saveas_picked(other.path().join("turned.png"));
        assert!(!land(&mut v, &mut ctx).quit, "Yes on a step stays open");
        assert!(other.path().join("turned.png").exists());
        assert_eq!(v.folder.current(), Some(dir.path().join("b.bmp").as_path()));
        assert_eq!(v.status_texts(&ctx)[0], "b.bmp");
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(v.questions.is_empty(), "the next picture shows unturned");
    }

    #[test]
    fn yes_on_a_step_that_goes_nowhere_shows_the_saved_copy() {
        let dir = folder(&[("a.bmp", 4, 2)]);
        let other = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.go(Step::Next);
        press_button(&mut v, &mut ctx, 0);
        v.saveas_picked(other.path().join("turned.png"));
        assert!(!land(&mut v, &mut ctx).quit);
        let copy = other.path().join("turned.png");
        assert_eq!(v.folder.current(), Some(copy.as_path()));
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(v.questions.is_empty(), "the saved copy shows, unturned");
    }

    #[test]
    fn yes_on_opening_the_turned_file_again_shows_that_file() {
        let dir = folder(&[("a.bmp", 4, 2)]);
        let other = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        let a = dir.path().join("a.bmp");
        let mut v = opened(a.clone());
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.leave(save::Leave::Show(a.clone()));
        press_button(&mut v, &mut ctx, 0);
        v.saveas_picked(other.path().join("turned.png"));
        land(&mut v, &mut ctx);
        assert_eq!(v.folder.current(), Some(a.as_path()));
    }

    /// A 4x2 PNG, 16 bits a channel when `deep`, with an `extra` chunk: iCCP, eXIf or tEXt.
    fn png_with(deep: bool, extra: &str) -> Vec<u8> {
        let mut info = png::Info::with_size(4, 2);
        info.color_type = png::ColorType::Rgba;
        info.bit_depth = match deep {
            true => png::BitDepth::Sixteen,
            false => png::BitDepth::Eight,
        };
        match extra {
            "iCCP" => info.icc_profile = Some(vec![7; 64].into()),
            "eXIf" => info.exif_metadata = Some(b"MM\0*\0\0\0\x08\0\0".to_vec().into()),
            _ => {}
        }
        let mut out = Vec::new();
        let mut enc = png::Encoder::with_info(&mut out, info).unwrap();
        if extra == "tEXt" {
            enc.add_text_chunk("Comment".into(), "hello".into())
                .unwrap();
        }
        let mut w = enc.write_header().unwrap();
        let len = 4 * 2 * 4 * if deep { 2 } else { 1 };
        let px: Vec<u8> = (0..len).map(|i| (i * 37 % 256) as u8 | 0x81).collect();
        w.write_image_data(&px).unwrap();
        w.finish().unwrap();
        out
    }

    /// An Exif TIFF whose IFD0 holds Orientation `v` alone.
    fn orientation_tiff(v: u8) -> Vec<u8> {
        let ifd0 = [&b"\0\x01\x01\x12\0\x03\0\0\0\x01\0"[..], &[v], &[0; 6]].concat();
        [&b"MM\0*\0\0\0\x08"[..], &ifd0].concat()
    }

    /// [`see_through_png_pixels`] as a PNG whose eXIf is `tiff`.
    fn exif_png(tiff: &[u8]) -> Vec<u8> {
        let mut info = png::Info::with_size(4, 2);
        info.color_type = png::ColorType::Rgba;
        info.exif_metadata = Some(tiff.to_vec().into());
        let mut file = Vec::new();
        let enc = png::Encoder::with_info(&mut file, info).unwrap();
        let mut w = enc.write_header().unwrap();
        w.write_image_data(see_through_png_pixels().as_raw())
            .unwrap();
        w.finish().unwrap();
        file
    }

    #[test]
    fn a_turned_png_with_exif_is_written_over_whole_upright_with_its_exif() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tagged.png");
        std::fs::write(&path, exif_png(&orientation_tiff(5))).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert_eq!(
            question(&v).as_deref(),
            Some("Do you want to save the turned picture to tagged.png?")
        );
        press_button(&mut v, &mut ctx, 0);
        assert!(land(&mut v, &mut ctx).quit, "written over its file");
        let mut want = image::DynamicImage::ImageRgba8(see_through_png_pixels());
        want.apply_orientation(image::metadata::Orientation::from_exif(5).unwrap());
        let want = want.rotate90().to_rgba8();
        let got = rgba(&path);
        assert_eq!(got.dimensions(), (4, 2), "turned by its tag and the view");
        assert!(
            got == want,
            "its tag's mirror and turn first, then the view's turn"
        );
        let file = std::fs::read(&path).unwrap();
        let r = png::Decoder::new(std::io::Cursor::new(file))
            .read_info()
            .unwrap();
        assert_eq!(
            r.info().exif_metadata.as_deref(),
            Some(&orientation_tiff(1)[..]),
            "the Exif upright"
        );
    }

    #[test]
    fn a_png_whose_exif_follows_its_pixels_turns_and_saves_as_the_screen_shows_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("late.png");
        let png = see_through_png();
        let end = png.len() - 12;
        let exif = reprisefs::pngturn::chunk(*b"eXIf", &orientation_tiff(6)).unwrap();
        std::fs::write(&path, [&png[..end], &exif, &png[end..]].concat()).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        let shown = &v.picture.as_ref().unwrap().frames[0].0;
        assert_eq!(
            (shown.width, shown.height),
            (4, 2),
            "a facing after the pixels is not shown"
        );
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(
            question(&v).is_some_and(|q| q.contains("Its Exif would be dropped.")),
            "got {:?}",
            question(&v)
        );
        let r = press_button(&mut v, &mut ctx, 0);
        assert!(!r.quit && v.saveas.is_some(), "Yes opens Save As");
        let copy = dir.path().join("copy.png");
        v.saveas_picked(copy.clone());
        land(&mut v, &mut ctx);
        let want = image::DynamicImage::ImageRgba8(see_through_png_pixels())
            .rotate90()
            .to_rgba8();
        assert!(
            rgba(&copy) == want,
            "the copy is turned once, as the view is"
        );
    }

    /// A profile's header of color `space` and nothing read past it.
    fn icc(space: &[u8; 4]) -> Vec<u8> {
        let mut b: Vec<u8> = (0..70_000).map(|i| (i % 253) as u8).collect();
        b[..4].copy_from_slice(&70_000u32.to_be_bytes());
        b[16..20].copy_from_slice(space);
        b[36..40].copy_from_slice(b"acsp");
        b
    }

    fn tagged(how: &Still, icc: &[u8]) -> Vec<u8> {
        let px: Vec<u8> = (0..6 * 4 * 3).map(|i| i * 3).collect();
        reprisefs::stillfile::encode_in(Pixels::Rgb(&px), 6, 4, how, Some(icc))
            .unwrap()
            .bytes
    }

    #[test]
    fn a_copy_keeps_the_color_profile_also_turned_resized_and_cropped() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        let icc = icc(b"RGB ");
        let png = Still::Png(reprisefs::stillfile::PngLevel::Fast);
        for (name, how) in [("a.jpg", Still::Jpg(90)), ("a.png", png)] {
            let path = dir.path().join(name);
            std::fs::write(&path, tagged(&how, &icc)).unwrap();
            let resized = Resize {
                size: (12, 8),
                filter: repriseapp::picture::Filter::Nearest,
            };
            for (what, size, filter) in [
                ("as it is", (6, 4), 0),
                ("as it is", (6, 4), 1),
                ("turned", (4, 6), 0),
                ("resized", (12, 8), 1),
                ("cropped", (2, 3), 1),
            ] {
                let mut v = opened(path.clone());
                if what == "turned" {
                    v.view.turn(true);
                }
                let shown = v.shown().unwrap();
                v.saveas_of(match what {
                    "resized" => shown.resized(resized),
                    "cropped" => shown.cropped(Rect::new(1, 1, 2, 3)),
                    _ => shown,
                });
                v.saveas.as_mut().unwrap().dlg.set_filter(filter);
                let copy = dir.path().join(["copy.png", "copy.jpg"][filter]);
                v.saveas_picked(copy.clone());
                land(&mut v, &mut ctx);
                let bytes = std::fs::read(&copy).unwrap();
                std::fs::remove_file(&copy).unwrap();
                let kept = repriseapp::decode::profile(&bytes);
                assert!(kept.rgb() == Some(&icc), "{name} {what} as {filter}");
                let got = image::load_from_memory(&bytes).unwrap();
                assert_eq!((got.width(), got.height()), size, "{name} {what}");
            }
        }
    }

    #[test]
    fn save_as_over_the_picture_shown_names_a_color_profile_the_copy_drops() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        let jpeg = " Saving it again as a JPEG lowers its quality.";
        let bmp =
            " Saving over it keeps 8 bits a channel and drops details such as its print size.";
        let gone = " Its color profile is dropped.";
        for (space, filter, coded, drops) in [
            (b"RGB ", 1, jpeg, ""),
            (b"GRAY", 1, jpeg, gone),
            (b"CMYK", 1, jpeg, gone),
            (b"RGB ", 3, bmp, gone),
        ] {
            let path = dir.path().join(["", "a.jpg", "", "a.bmp"][filter]);
            std::fs::write(&path, tagged(&Still::Jpg(90), &icc(space))).unwrap();
            let mut v = opened(path.clone());
            v.saveas_dialog();
            v.saveas.as_mut().unwrap().dlg.set_filter(filter);
            v.saveas_picked(path.clone());
            let name = path.file_name().unwrap().to_string_lossy();
            let want =
                format!("{name} is the picture shown.{coded}{drops}\nDo you want to replace it?");
            assert_eq!(question(&v), Some(want));
            answer(&mut v, &mut ctx, false);
        }
    }

    #[test]
    fn a_copy_whose_encoder_refused_the_color_profile_says_so_and_a_close_waits_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        let path = dir.path().join("a.jpg");
        std::fs::write(&path, tagged(&Still::Jpg(90), &icc(b"RGB "))).unwrap();
        for refused in [false, true] {
            let mut v = opened(path.clone());
            v.encoder = match refused {
                false => |_, _, _, _, _| Ok(b"jxl".to_vec().into()),
                true => |_, _, _, _, profile| {
                    Ok(reprisefs::stillfile::Coded {
                        bytes: b"jxl".to_vec(),
                        profile_refused: profile.is_some(),
                    })
                },
            };
            let copy = dir.path().join(format!("{refused}.jxl"));
            v.saveas_dialog();
            v.saveas.as_mut().unwrap().dlg.set_filter(2);
            v.saveas_picked(copy.clone());
            v.event(MAIN, Event::CloseRequest, &mut ctx);
            assert_eq!(land(&mut v, &mut ctx).quit, !refused);
            assert_eq!(std::fs::read(&copy).unwrap(), b"jxl");
            let said = "true.jxl was saved without its color profile, which the JPEG XL encoder \
                        cannot read. Its colors may look different.";
            assert_eq!(error(&v).as_deref(), refused.then_some(said));
        }
    }

    #[test]
    fn a_turned_copy_saved_without_its_profile_on_closing_is_shown_and_the_next_close_quits() {
        let dir = folder(&[("a.bmp", 4, 2)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.encoder = |_, _, _, _, _| {
            Ok(reprisefs::stillfile::Coded {
                bytes: b"jxl".to_vec(),
                profile_refused: true,
            })
        };
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.saveas_dialog();
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        v.saveas.as_mut().unwrap().dlg.set_filter(2);
        let copy = dir.path().join("turned.jxl");
        v.saveas_picked(copy.clone());
        assert!(!land(&mut v, &mut ctx).quit, "the box is read first");
        assert!(error(&v).unwrap().contains("without its color profile"));
        assert_eq!(v.folder.current(), Some(copy.as_path()));
        assert!(v.event(MAIN, Event::CloseRequest, &mut ctx).quit);
    }

    #[test]
    fn a_copy_of_a_picture_whose_exif_is_broken_or_gone_says_so_and_a_close_waits_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        let (good, broken) = (exif_png(&orientation_tiff(1)), png_with(false, "eXIf"));
        for (name, bytes, gone, filter, lost) in [
            ("good.png", &good, false, 0, false),
            ("gone.png", &good, true, 0, true),
            ("broken.png", &broken, false, 0, true),
            ("broken.jpg", &broken, false, 1, true),
            ("broken.bmp", &broken, false, 3, false),
        ] {
            let path = dir.path().join("shown.png");
            std::fs::write(&path, bytes).unwrap();
            let mut v = opened(path.clone());
            if gone {
                std::fs::remove_file(&path).unwrap();
            }
            v.saveas_dialog();
            v.saveas.as_mut().unwrap().dlg.set_filter(filter);
            v.saveas_picked(dir.path().join(name));
            v.event(MAIN, Event::CloseRequest, &mut ctx);
            assert_eq!(land(&mut v, &mut ctx).quit, !lost, "{name}");
            let said = format!(
                "{name} was saved without its Exif, such as the date taken and the camera, which \
                 cannot be read."
            );
            assert_eq!(error(&v), lost.then_some(said));
        }
    }

    #[test]
    fn save_as_over_the_png_shown_names_its_exif_only_when_the_copy_loses_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        let kept = "";
        let lost = " Its Exif is dropped.";
        for (name, bytes, drops) in [
            ("kept", exif_png(&orientation_tiff(1)), kept),
            ("lost", png_with(false, "eXIf"), lost),
            ("none", see_through_png(), kept),
        ] {
            let path = dir.path().join(format!("{name}.png"));
            std::fs::write(&path, &bytes).unwrap();
            let mut v = opened(path.clone());
            v.saveas_dialog();
            v.saveas_picked(path.clone());
            let want = format!(
                "{name}.png is the picture shown. Saving over it keeps 8 bits a channel and drops \
                 details such as its print size.{drops}\nDo you want to replace it?"
            );
            assert_eq!(question(&v), Some(want), "{name}");
            answer(&mut v, &mut ctx, false);
        }
    }

    #[test]
    fn save_as_over_the_picture_shown_names_the_exif_loss_beside_quality_and_transparency() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        let unreadable = b"MM\0*\0\0\0\x08\0\0".to_vec();
        for (name, bytes, filter, said) in [
            (
                "photo.jpg",
                jpeg(Some(unreadable.clone())),
                1,
                "Saving it again as a JPEG lowers its quality. Its Exif is dropped.",
            ),
            (
                "sheet",
                png_with(false, "eXIf"),
                3,
                "Saving over it as a BMP draws its transparency on white. Its Exif is dropped.",
            ),
            (
                "spin.png",
                apng_with_exif(&unreadable),
                0,
                "Saving over it keeps only the frame shown. Its Exif is dropped.",
            ),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, &bytes).unwrap();
            let mut v = opened(path.clone());
            v.saveas_dialog();
            let dlg = &mut v.saveas.as_mut().unwrap().dlg;
            dlg.set_filter(filter);
            dlg.type_file_name(&format!("\"{name}\""));
            v.saveas_picked(path.clone());
            let want = format!("{name} is the picture shown. {said}\nDo you want to replace it?");
            assert_eq!(question(&v), Some(want), "{name}");
            answer(&mut v, &mut ctx, false);
        }
    }

    #[test]
    fn closing_on_a_turned_png_asks_once_and_yes_writes_it_over_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, see_through_png()).unwrap();
        let want = rgba(&path);
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert_eq!(
            question(&v).as_deref(),
            Some("Do you want to save the turned picture to a.png?")
        );
        let r = press_button(&mut v, &mut ctx, 0);
        assert!(!r.quit && v.saveas.is_none(), "Yes opens no Save As");
        assert!(land(&mut v, &mut ctx).quit, "written, the close goes on");
        let got = rgba(&path);
        assert_eq!(got.dimensions(), (2, 4));
        let turned = Orient::CW.apply(want.as_raw().as_chunks::<4>().0, (4, 2));
        assert!(
            got.as_raw().as_chunks::<4>().0 == turned.as_slice(),
            "every colour and alpha as it was"
        );
        let names = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(names, 1, "no temporary file left");
    }

    #[test]
    fn a_turned_png_keeps_its_srgb_gamma_chromaticities_and_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        let gama = 50_000u32.to_be_bytes();
        let chrm: Vec<u8> = (1..=8u32).flat_map(|v| (v * 9_000).to_be_bytes()).collect();
        let phys = [&3_780u32.to_be_bytes()[..], &2_835u32.to_be_bytes(), &[1]].concat();
        let mut file = Vec::new();
        let mut enc = png::Encoder::new(&mut file, 4, 2);
        enc.set_color(png::ColorType::Rgba);
        let mut w = enc.write_header().unwrap();
        for (kind, data) in [
            (b"sRGB", &[0][..]),
            (b"gAMA", &gama),
            (b"cHRM", &chrm),
            (b"pHYs", &phys),
        ] {
            w.write_chunk(png::chunk::ChunkType(*kind), data).unwrap();
        }
        w.write_image_data(see_through_png_pixels().as_raw())
            .unwrap();
        w.finish().unwrap();
        let info = |bytes: &[u8]| {
            let r = png::Decoder::new(std::io::Cursor::new(bytes.to_vec()))
                .read_info()
                .unwrap();
            let i = r.info();
            let dims = i.pixel_dims.map(|d| (d.xppu, d.yppu, d.unit));
            (i.srgb, i.gama_chunk, i.chrm_chunk, dims)
        };
        let (srgb, gama, chrm, dims) = info(&file);
        assert!(srgb.is_some() && gama.is_some() && chrm.is_some() && dims.is_some());
        for turns in [1, 2] {
            let path = dir.path().join(format!("{turns}.png"));
            std::fs::write(&path, &file).unwrap();
            let mut v = opened(path.clone());
            for _ in 0..turns {
                ctrl(&mut v, u32::from(b'r'), &mut ctx);
            }
            v.event(MAIN, Event::CloseRequest, &mut ctx);
            assert_eq!(
                question(&v),
                Some(format!(
                    "Do you want to save the turned picture to {turns}.png?"
                ))
            );
            press_button(&mut v, &mut ctx, 0);
            assert!(
                land(&mut v, &mut ctx).quit,
                "{turns}: written over its file"
            );
            let dims = dims.map(|(x, y, u)| if turns == 1 { (y, x, u) } else { (x, y, u) });
            assert_eq!(
                info(&std::fs::read(&path).unwrap()),
                (srgb, gama, chrm, dims)
            );
        }
    }

    #[test]
    fn yes_on_a_step_writes_the_turned_png_then_steps() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.png"), dir.path().join("b.png"));
        std::fs::write(&a, see_through_png()).unwrap();
        std::fs::write(&b, see_through_png()).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(a.clone());
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.go(Step::Next);
        press_button(&mut v, &mut ctx, 0);
        assert!(!land(&mut v, &mut ctx).quit);
        assert_eq!(rgba(&a).dimensions(), (2, 4));
        assert_eq!(v.folder.current(), Some(b.as_path()));
        assert_eq!(v.view.turns, 0);
    }

    #[test]
    fn a_turned_png_a_save_over_would_lose_from_names_the_loss_and_yes_opens_save_as() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        let details = "Details such as text would be dropped.";
        for (name, bytes, lost) in [
            (
                "deep",
                png_with(true, ""),
                "Its 16 bits a channel would drop to 8.",
            ),
            (
                "profile",
                png_with(false, "iCCP"),
                "Its color profile would be dropped.",
            ),
            (
                "exif",
                png_with(false, "eXIf"),
                "Its Exif would be dropped.",
            ),
            ("text", png_with(false, "tEXt"), details),
            ("spin", apng(), "Only the frame shown would be kept."),
        ] {
            let path = dir.path().join(format!("{name}.png"));
            std::fs::write(&path, &bytes).unwrap();
            let mut v = opened(path.clone());
            ctrl(&mut v, u32::from(b'r'), &mut ctx);
            v.event(MAIN, Event::CloseRequest, &mut ctx);
            let want = format!(
                "{name}.png is turned on screen only. Saving it turned over its file would lose \
                 part of it:\n\n{lost}\n\nDo you want to save the turned picture under a name you \
                 choose?"
            );
            assert_eq!(question(&v), Some(want), "{name}");
            let r = press_button(&mut v, &mut ctx, 0);
            assert!(!r.quit && v.saveas.is_some(), "{name}: Yes opens Save As");
            assert!(v.saving.is_none(), "{name}");
            assert_eq!(
                std::fs::read(&path).unwrap(),
                bytes,
                "{name} is left as it was"
            );
        }
    }

    #[test]
    fn a_png_changed_after_it_opened_keeps_its_turn_on_leaving_and_goes_on_to_save_as() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, see_through_png()).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        let now = png_with(false, "");
        std::fs::write(&path, &now).unwrap();
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        press_button(&mut v, &mut ctx, 0);
        assert!(!land(&mut v, &mut ctx).quit, "the viewer stays");
        assert_eq!(std::fs::read(&path).unwrap(), now);
        assert_eq!(
            error(&v).as_deref(),
            Some(
                "a.png changed after it was opened, so it was not replaced. \
                 Save under another name."
            )
        );
        let win = v.error.win().expect("the box is up");
        assert_eq!(v.parent(win), Some(save::SAVE_AS), "over Save As");
        assert_eq!(v.view.turns, 1);
        v.saveas_picked(dir.path().join("b.png"));
        assert!(land(&mut v, &mut ctx).quit, "saved, it goes on to close");
        assert_eq!(rgba(&dir.path().join("b.png")).dimensions(), (2, 4));
    }

    #[test]
    fn cancel_or_no_on_the_question_over_a_turned_png_leaves_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, see_through_png()).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        press_button(&mut v, &mut ctx, 2);
        assert!(v.questions.is_empty() && v.saving.is_none(), "Cancel stays");
        assert_eq!(v.view.turns, 1);
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(press_button(&mut v, &mut ctx, 1).quit, "No closes");
        assert_eq!(std::fs::read(&path).unwrap(), see_through_png());
    }

    #[test]
    fn a_read_only_turned_png_asks_and_yes_opens_save_as() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, see_through_png()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert_eq!(
            question(&v).as_deref(),
            Some("a.png is turned on screen only. Do you want to save the turned picture?")
        );
        press_button(&mut v, &mut ctx, 0);
        assert!(
            v.saveas.is_some() && v.saving.is_none(),
            "Yes opens Save As"
        );
    }

    #[test]
    fn a_turned_png_that_fails_to_save_over_keeps_its_turn_and_then_asks_for_save_as() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, see_through_png()).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        v.encoder = |_, _, _, _, _| Err("the disk is full".into());
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        press_button(&mut v, &mut ctx, 0);
        assert!(!land(&mut v, &mut ctx).quit, "the viewer stays");
        assert_eq!(
            error(&v).as_deref(),
            Some("Cannot save a.png: the disk is full")
        );
        assert_eq!(v.view.turns, 1, "the turn stays");
        assert_eq!(std::fs::read(&path).unwrap(), see_through_png());
        v.leave(save::Leave::Quit);
        assert_eq!(
            question(&v).as_deref(),
            Some("a.png is turned on screen only. Do you want to save the turned picture?"),
            "the next Yes opens Save As"
        );
    }

    #[test]
    fn a_copy_saved_into_the_folder_joins_its_pictures_before_the_step() {
        let dir = folder(&[("a.bmp", 4, 2), ("b.bmp", 4, 4)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.go(Step::Next);
        press_button(&mut v, &mut ctx, 0);
        v.saveas_picked(dir.path().join("z.png"));
        land(&mut v, &mut ctx);
        assert_eq!(v.folder.current(), Some(dir.path().join("b.bmp").as_path()));
        assert_eq!(v.folder.position(), "2 of 3");
    }

    #[test]
    fn a_close_while_save_as_is_up_on_a_turn_waits_for_its_save() {
        let dir = folder(&[("a.bmp", 4, 2)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.saveas_dialog();
        let r = v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(!r.quit && v.questions.is_empty(), "nothing asked");
        v.saveas_picked(dir.path().join("turned.png"));
        assert!(land(&mut v, &mut ctx).quit, "saved, the close goes on");
    }

    #[test]
    fn a_jpeg_or_png_copy_of_a_jpeg_keeps_its_exif_set_upright() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.jpg");
        let taken = b"2024:07:15 20:05:00\0";
        let exif = [
            &b"MM\0*\0\0\0\x08\0\x02"[..],
            b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0",
            b"\x01\x32\0\x02\0\0\0\x14\0\0\0\x26",
            b"\0\0\0\0",
            taken,
        ]
        .concat();
        std::fs::write(&path, jpeg(Some(exif))).unwrap();
        let shown = |path: &Path| {
            let bytes = std::fs::read(path).unwrap();
            let decoders = repriseapp::decode::Decoders::default_set();
            let budget = repriseapp::decode::Budget::viewer();
            let c = decoders
                .decode(&bytes, (u32::MAX, u32::MAX), budget)
                .unwrap()
                .canvas;
            (bytes, c)
        };
        let (_, want) = shown(&path);
        assert_eq!((want.width, want.height), (4, 6), "shown turned by its tag");
        let mut ctx = test_ctx();
        let mut v = opened(path);
        for (filter, name) in [(1, "copy.jpg"), (0, "copy.png")] {
            save_as(&mut v, &mut ctx, dir.path().join(name), filter);
            let (copy, got) = shown(&dir.path().join(name));
            assert!(
                copy.windows(taken.len()).any(|w| w == taken),
                "{name}: the date kept"
            );
            assert_eq!(
                (got.width, got.height),
                (4, 6),
                "{name}: upright, not turned again"
            );
            for (g, w) in got.pixels.iter().zip(&want.pixels) {
                assert!(
                    near(g.to_le_bytes(), w.to_le_bytes(), 24),
                    "{name}: {g:x} for {w:x}"
                );
            }
        }
    }

    #[test]
    fn save_as_writes_the_picture_turned_as_the_view_shows_it() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("pic.png");
        std::fs::write(&png, see_through_png()).unwrap();
        let want = rgba(&png);
        let mut ctx = test_ctx();
        let mut v = opened(png);
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        save_as(&mut v, &mut ctx, dir.path().join("turned"), 0);
        let got = rgba(&dir.path().join("turned.png"));
        assert_eq!(got.dimensions(), (2, 4));
        let px: Vec<[u8; 4]> = want.pixels().map(|p| p.0).collect();
        let turned = Orient::CW.apply(&px, (4, 2));
        for (g, w) in got.pixels().zip(turned) {
            assert!(near(g.0, w, 1), "{g:?} for {w:?}");
        }
    }

    #[test]
    fn a_read_only_jpeg_turns_on_screen_with_a_note() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.jpg");
        std::fs::write(&path, jpeg(None)).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
        // Root writes through any mode, so there is nothing to check.
        if std::fs::OpenOptions::new().write(true).open(&path).is_ok() {
            return;
        }
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        assert!(v.saving.is_none() && error(&v).is_none());
        assert_eq!(v.view.turns, 1);
        assert_eq!(v.status_texts(&ctx)[0], "The file is read-only.");
        assert_eq!(std::fs::read(&path).unwrap(), jpeg(None));
    }

    #[test]
    fn a_jpeg_changed_after_it_opened_is_not_turned_and_shows_as_it_is_now() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.jpg");
        std::fs::write(&path, jpeg(None)).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        assert_eq!(v.status_texts(&ctx)[2], "6 x 4");
        let edited = jpeg(Some(
            b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec(),
        ));
        std::fs::write(&path, &edited).unwrap();
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(!land(&mut v, &mut ctx).quit, "the box shows first");
        assert_eq!(std::fs::read(&path).unwrap(), edited, "nothing written");
        assert_eq!(
            error(&v).as_deref(),
            Some(
                "photo.jpg changed after it was opened, so it was not turned. It now shows as it is."
            )
        );
        assert_eq!(v.status_texts(&ctx)[2], "4 x 6", "read again");
    }

    #[test]
    fn save_as_writes_the_file_as_it_is_now_when_it_changed_after_it_opened() {
        let dir = folder(&[("a.bmp", 4, 4)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        std::fs::write(dir.path().join("a.bmp"), bmp(3, 5)).unwrap();
        save_as(&mut v, &mut ctx, dir.path().join("b"), 0);
        assert_eq!(rgba(&dir.path().join("b.png")).dimensions(), (3, 5));
    }

    #[test]
    fn save_as_never_replaces_the_own_file_once_it_changed_and_saves_a_turned_picture_beside_it() {
        let changed = "changed after it was opened";
        let unread = "can no longer be read";
        let too_large = repriseapp::decode::Budget::viewer().file + 1;
        let mut ctx = test_ctx();
        for (turned, len, onto, why, beside) in [
            (false, None, "a.bmp", changed, (3, 5)),
            (true, None, "a.bmp", changed, (2, 4)),
            (false, None, "link.bmp", changed, (3, 5)),
            (false, Some(too_large), "a.bmp", unread, (4, 2)),
            (true, Some(too_large), "link.bmp", unread, (2, 4)),
        ] {
            let case = format!("turned {turned}, {len:?}, {onto}");
            let dir = folder(&[("a.bmp", 4, 2)]);
            let at = |name: &str| dir.path().join(name);
            std::os::unix::fs::symlink("a.bmp", at("link.bmp")).unwrap();
            let mut v = opened(at("a.bmp"));
            if turned {
                ctrl(&mut v, u32::from(b'r'), &mut ctx);
            }
            std::fs::write(at("a.bmp"), bmp(3, 5)).unwrap();
            let file = std::fs::File::options()
                .write(true)
                .open(at("a.bmp"))
                .unwrap();
            if let Some(len) = len {
                file.set_len(len).unwrap();
            }
            let new = file.metadata().unwrap();
            v.saveas_dialog();
            v.saveas.as_mut().unwrap().dlg.set_filter(3);
            v.saveas_picked(at(onto));
            answer(&mut v, &mut ctx, true);
            land(&mut v, &mut ctx);
            let said = format!(
                "Cannot save {onto}: a.bmp {why}, so it was not replaced. Save under another name."
            );
            assert_eq!(error(&v), Some(said), "{case}");
            let now = std::fs::metadata(at("a.bmp")).unwrap();
            let id = |m: &std::fs::Metadata| (m.ino(), m.len(), m.mtime_nsec());
            assert_eq!(id(&now), id(&new), "{case}: nobody saw it");
            save_as(&mut v, &mut ctx, at("b"), 0);
            assert_eq!(rgba(&at("b.png")).dimensions(), beside, "{case}");
        }
    }

    #[test]
    fn a_save_over_a_read_only_file_blames_the_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder(&[("a.bmp", 4, 4)]);
        let target = dir.path().join("b.png");
        std::fs::write(&target, b"old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o444)).unwrap();
        // Root writes through any mode, so there is nothing to check.
        if std::fs::OpenOptions::new()
            .write(true)
            .open(&target)
            .is_ok()
        {
            return;
        }
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.saveas_dialog();
        v.saveas.as_mut().unwrap().dlg.set_filter(0);
        v.saveas_picked(target.clone());
        answer(&mut v, &mut ctx, true);
        land(&mut v, &mut ctx);
        assert_eq!(
            error(&v).as_deref(),
            Some("Cannot save b.png: b.png is read-only.")
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
    }

    #[test]
    fn a_failed_save_names_the_folder_as_picked_through_a_linked_folder() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("b.png"), b"old").unwrap();
        std::fs::write(real.join("shared.png"), b"old").unwrap();
        let linked = dir.path().join("pics");
        std::os::unix::fs::symlink(&real, &linked).unwrap();
        std::os::unix::fs::symlink("shared.png", real.join("link.png")).unwrap();
        let rofs = std::io::Error::from(std::io::ErrorKind::ReadOnlyFilesystem);
        assert_eq!(
            crate::save::write_failed(&linked.join("b.png"), &rofs),
            format!("{} is on a read-only drive.", linked.display()),
            "a linked folder is named as picked"
        );
        assert_eq!(
            crate::save::write_failed(&linked.join("link.png"), &rofs),
            format!("{} is on a read-only drive.", real.display()),
            "a linked file is named where it leads"
        );
        let other = dir.path().join("other");
        std::fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(real.join("b.png"), other.join("planted.png")).unwrap();
        let refused = |link: std::path::PathBuf| {
            std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                reprisefs::ops::LinkRefused { link },
            )
        };
        assert_eq!(
            crate::save::write_failed(
                &other.join("planted.png"),
                &refused(other.join("planted.png"))
            ),
            format!("you do not have permission to save in {}.", other.display()),
            "a refused link is named by its own folder"
        );
        assert_eq!(
            crate::save::write_failed(&linked.join("link.png"), &refused(real.join("hop.png"))),
            format!("you do not have permission to save in {}.", real.display()),
            "a link refused at a later hop is named by its own folder"
        );
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(
            crate::save::write_failed(&other.join("planted.png"), &denied),
            format!("you do not have permission to save in {}.", real.display()),
            "a link followed to a file the user may not write is named where it leads"
        );
    }

    #[test]
    fn a_save_into_a_missing_folder_says_so_and_names_it() {
        let dir = folder(&[("a.bmp", 4, 4)]);
        let gone = dir.path().join("gone");
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.saveas_dialog();
        v.saveas.as_mut().unwrap().dlg.set_filter(0);
        v.saveas_picked(gone.join("b.png"));
        land(&mut v, &mut ctx);
        assert_eq!(
            error(&v),
            Some(format!(
                "Cannot save b.png: {} no longer exists.",
                gone.display()
            ))
        );
    }

    #[test]
    fn a_failing_or_panicking_encoder_leaves_the_file_it_would_replace() {
        let dir = folder(&[("a.bmp", 4, 4)]);
        let target = dir.path().join("b.png");
        std::fs::write(&target, b"old").unwrap();
        let mut ctx = test_ctx();
        let encoders: [(Encoder, &str); 2] = [
            (|_, _, _, _, _| Err("no room".into()), "no room"),
            (
                |_, _, _, _, _| panic!("an encoder that stops"),
                "The picture stopped encoding before it was done.",
            ),
        ];
        for (encoder, said) in encoders {
            let mut v = opened(dir.path().join("a.bmp"));
            v.encoder = encoder;
            v.saveas_dialog();
            v.saveas.as_mut().unwrap().dlg.set_filter(0);
            v.saveas_picked(target.clone());
            answer(&mut v, &mut ctx, true);
            land(&mut v, &mut ctx);
            assert_eq!(std::fs::read(&target).unwrap(), b"old", "{said}");
            assert_eq!(
                error(&v),
                Some(format!("Cannot save b.png: {said}")),
                "{said}"
            );
        }
    }

    #[test]
    fn a_slideshow_holds_under_save_as_which_writes_the_picture_it_opened_on() {
        let dir = folder(&[("a.bmp", 4, 4), ("b.bmp", 6, 2)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.slideshow(true);
        v.saveas_dialog();
        due_at(&mut v, Instant::now() + SLIDE * 2);
        assert_eq!(name(&v), "a.bmp", "held while Save As is up");
        v.go(Step::Next);
        assert_eq!(name(&v), "b.bmp");
        v.saveas.as_mut().unwrap().dlg.set_filter(0);
        v.saveas_picked(dir.path().join("c"));
        land(&mut v, &mut ctx);
        assert_eq!(rgba(&dir.path().join("c.png")).dimensions(), (4, 4));
        assert_eq!(v.slide_due, None, "the copy shows and the slideshow ends");
    }

    #[test]
    fn a_write_refuses_input_until_it_lands_then_acts_on_a_close_box_pressed_meanwhile() {
        let dir = folder(&[("a.bmp", 6, 2), ("b.bmp", 4, 4)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.encoder = |_, _, _, _, _| {
            std::thread::sleep(Duration::from_millis(200));
            Ok(b"slow".to_vec().into())
        };
        v.saveas_dialog();
        v.saveas_picked(dir.path().join("c"));
        assert!(v.saving.is_some());
        press(&mut v, keysym::RIGHT, &mut ctx);
        assert_eq!(name(&v), "a.bmp", "no stepping while it writes");
        assert!(!v.event(MAIN, Event::CloseRequest, &mut ctx).quit);
        assert!(
            land(&mut v, &mut ctx).quit,
            "the close box quits once it landed"
        );
        assert_eq!(std::fs::read(dir.path().join("c.bmp")).unwrap(), b"slow");
    }

    #[test]
    fn a_close_box_pressed_while_a_turn_fails_to_save_keeps_the_turn_and_save_as() {
        let dir = folder(&[("a.bmp", 6, 2)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.encoder = |_, _, _, _, _| {
            std::thread::sleep(Duration::from_millis(200));
            Err("no room".into())
        };
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        press_button(&mut v, &mut ctx, 0);
        v.saveas_picked(dir.path().join("turned.png"));
        assert!(v.saving.is_some());
        v.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(!land(&mut v, &mut ctx).quit, "a failed write stays");
        assert_eq!(
            error(&v).as_deref(),
            Some("Cannot save turned.png: no room")
        );
        assert_eq!(v.view.turns, 1);
        assert!(v.saveas.is_some(), "Save As stays up");
        v.encoder = |_, _, _, _, _| Ok(b"saved".to_vec().into());
        v.saveas_picked(dir.path().join("turned.png"));
        assert!(land(&mut v, &mut ctx).quit, "saved, the close goes on");
    }

    #[test]
    fn a_close_box_pressed_while_a_save_as_from_the_menu_fails_quits_once_a_later_save_lands() {
        for turned in [true, false] {
            let dir = folder(&[("a.bmp", 6, 2)]);
            let mut ctx = test_ctx();
            let mut v = opened(dir.path().join("a.bmp"));
            v.encoder = |_, _, _, _, _| Err("no room".into());
            if turned {
                ctrl(&mut v, u32::from(b'r'), &mut ctx);
            }
            v.saveas_dialog();
            v.saveas_picked(dir.path().join("copy.png"));
            v.event(MAIN, Event::CloseRequest, &mut ctx);
            let holds = |v: &Viewer| v.unsaved.lock().unwrap().clone().unwrap_or_default();
            assert_eq!(
                v.holds_log_off().as_deref(),
                Some("The picture is still being saved")
            );
            assert!(!land(&mut v, &mut ctx).quit, "a failed write stays");
            assert_eq!(error(&v).as_deref(), Some("Cannot save copy.png: no room"));
            assert_eq!(
                holds(&v),
                "A message about saving the picture has not been read"
            );
            let win = v.error.win().expect("its window");
            v.event(win, key(keysym::RETURN, Mods::default()), &mut ctx);
            assert_eq!(holds(&v).contains("turned"), turned);
            assert_eq!(holds(&v).is_empty(), !turned);
            assert!(v.saveas.is_some(), "Save As stays up");
            v.encoder = |_, _, _, _, _| Ok(b"saved".to_vec().into());
            v.saveas_picked(dir.path().join("copy.png"));
            assert!(land(&mut v, &mut ctx).quit, "saved, the close goes on");
        }
    }

    #[test]
    fn the_replace_question_and_the_quality_row_are_pinned_per_interface() {
        reprisekit::pins::fonts();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.jpg");
        std::fs::write(&path, jpeg(None)).unwrap();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(i);
            let mut v = opened(path.clone());
            v.prime(&mut ctx);
            v.saveas_dialog();
            v.saveas_picked(path.clone());
            let win = v.questions.win().expect("the question");
            let child = (v.children().into_iter())
                .find(|c| c.id == win)
                .expect("its window");
            let mut c = Canvas::new(child.size.0 as u32, child.size.1 as u32);
            v.draw(win, &mut c, &ctx);
            got.push((format!("{i:?} replace-shown"), fnv(&c)));
            answer(&mut v, &mut ctx, false);
            v.saveas = None;

            v.saveas_dialog();
            let (w, h) = v.saveas.as_ref().unwrap().dlg.client();
            let mut c = Canvas::new(w as u32, h as u32);
            v.draw(save::SAVE_AS, &mut c, &ctx);
            let band = Rect::new(
                0,
                h - repriseapp::saveas::QUALITY_ROW_H - 12,
                w,
                repriseapp::saveas::QUALITY_ROW_H + 12,
            );
            got.push((
                format!("{i:?} quality row"),
                reprisekit::pins::fnv_in(&c, band),
            ));
        }
        let file = reprisekit::crate_dir!().join("tests/pins/saving.txt");
        reprisekit::pins::check_file(&file, &got);
    }
}

#[test]
fn next_walks_the_folder_in_the_order_it_was_launched_with_until_another_picture_opens() {
    let dir = folder(&[("a.bmp", 2, 2), ("b.bmp", 2, 2), ("c.bmp", 2, 2)]);
    let at = |name: &str| dir.path().join(name);
    let asked = launch(vec![at("b.bmp").into(), "--sort=name:desc".into()]);
    assert_eq!(asked.path, Some(at("b.bmp")));
    let mut v = Viewer::new(asked.path);
    v.order = asked.order;
    v.load_current();
    v.list_folder();
    assert_eq!(v.folder.pictures, [at("c.bmp"), at("b.bmp"), at("a.bmp")]);
    assert!(v.folder.step(Step::Next));
    assert_eq!(v.folder.current(), Some(at("a.bmp").as_path()));

    std::fs::copy(at("a.bmp"), at("d.bmp")).unwrap();
    v.show_saved(at("d.bmp"));
    let all = ["d.bmp", "c.bmp", "b.bmp", "a.bmp"].map(at);
    assert_eq!(v.folder.pictures, all, "a saved picture keeps the order");
    assert_eq!(v.folder.current(), Some(all[0].as_path()));

    v.show(at("b.bmp"));
    assert_eq!(
        v.folder.pictures,
        ["a.bmp", "b.bmp", "c.bmp", "d.bmp"].map(at)
    );
    assert_eq!(launch(vec![at("b.bmp").into()]).order, folder::BY_NAME);
}

#[test]
fn a_picture_opened_from_a_search_steps_through_what_was_found_until_another_opens() {
    let near = folder(&[("a.bmp", 2, 2), ("b.bmp", 40, 40)]);
    let far = folder(&[("c.bmp", 2, 2), ("d.bmp", 2, 2)]);
    let (b, c, d) = (
        near.path().join("b.bmp"),
        far.path().join("c.bmp"),
        far.path().join("d.bmp"),
    );
    let found = [&d, &b, &c].map(|p| p.clone().into_os_string());
    let args = [vec![b.clone().into(), "--found".into()], found.to_vec()].concat();
    let asked = launch(args);
    assert_eq!(asked.path, Some(b.clone()));
    let mut ctx = test_ctx();
    let mut v = Viewer::new(asked.path);
    v.step_through(asked.found);
    v.load_current();
    v.list_folder();
    v.sync_menus();
    assert_eq!(v.folder.position(), "2 of 3");
    v.command(menu::title::IMAGE, menu::row::CROP, &ctx);
    v.crop.as_mut().unwrap().frame.keep(Aspect::SixteenNine);
    press(&mut v, keysym::RETURN, &mut ctx);
    v.saveas_picked(near.path().join("cut.bmp"));
    let wait = Instant::now() + Duration::from_secs(60);
    while v.save_woke().is_none() {
        assert!(Instant::now() < wait, "the save ended");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(v.folder.position(), "2 of 3", "a crop is none of them");
    v.sync_menus();
    v.command(menu::title::IMAGE, menu::row::CROP, &ctx);
    v.crop.as_mut().unwrap().frame.keep(Aspect::SixteenNine);
    press(&mut v, keysym::RETURN, &mut ctx);
    v.saveas_picked(b.clone());
    saving::answer(&mut v, &mut ctx, true);
    land(&mut v, &mut ctx);
    assert!(v.picture.as_ref().is_some_and(|p| p.size() == (40, 23)));
    assert_eq!(v.folder.position(), "2 of 3", "nor one over the picture");
    press(&mut v, keysym::RIGHT, &mut ctx);
    assert_eq!(v.folder.current(), Some(c.as_path()));
    press(&mut v, keysym::RIGHT, &mut ctx);
    assert_eq!(v.folder.current(), Some(d.as_path()), "round to the first");
    v.show(d);
    assert_eq!(v.folder.position(), "2 of 2", "its folder's");
}

#[test]
fn next_follows_the_pictures_that_come_into_and_leave_the_folder() {
    let dir = folder(&[("a.bmp", 2, 2), ("b.bmp", 2, 2)]);
    let [a, b, c] = ["a.bmp", "b.bmp", "c.bmp"].map(|n| dir.path().join(n));
    let mut ctx = test_ctx();
    let mut v = opened(a.clone());
    let (wake, woken) = std::sync::mpsc::channel();
    let mut watch = reprisefs::folderwatch::Watch::new(move || {
        let _ = wake.send(());
    })
    .unwrap();
    watch.watch(dir.path()).run();
    v.watch = Some(watch);
    let mut until = |v: &mut Viewer, done: &dyn Fn(&Viewer) -> bool| {
        while !done(v) {
            (woken.recv_timeout(Duration::from_secs(60))).expect("a change wakes the viewer");
            v.event(MAIN, Event::Wake, &mut ctx);
        }
    };
    std::fs::write(&c, bmp(3, 3)).unwrap();
    std::fs::remove_file(&b).unwrap();
    until(&mut v, &|v| v.folder.pictures == [a.clone(), c.clone()]);
    assert_eq!(v.folder.position(), "1 of 2");
    v.go(Step::Next);
    assert_eq!(v.folder.current(), Some(c.as_path()));
    std::fs::remove_file(&c).unwrap();
    until(&mut v, &|v| v.folder.gone);
    assert_eq!(v.folder.position(), "2 of 2", "it shows still");
    v.go(Step::Next);
    assert_eq!(
        (name(&v), v.folder.position()),
        ("a.bmp".into(), "1 of 1".into())
    );

    std::fs::write(&b, bmp(2, 2)).unwrap();
    v.order = (Field::Taken, true);
    v.relist();
    assert_eq!(
        v.folder.pictures.len(),
        1,
        "no order that reads each picture"
    );
    v.order = folder::BY_NAME;
    v.relist();
    let both = [a.clone(), b.clone()];
    assert_eq!(v.folder.pictures, both);
    std::fs::remove_dir_all(dir.path()).unwrap();
    v.relist();
    assert_eq!(v.folder.pictures, both, "a folder that cannot be read");
    std::fs::create_dir(dir.path()).unwrap();
    until(&mut v, &|v| v.folder.pictures == [a.clone()]);
    let wait = Instant::now() + Duration::from_secs(60);
    while !v.watch.as_ref().is_some_and(|w| w.added()) {
        assert!(Instant::now() < wait, "the new folder is watched");
        std::thread::sleep(Duration::from_millis(1));
    }
    std::fs::write(&b, bmp(2, 2)).unwrap();
    until(&mut v, &|v| v.folder.pictures == both);

    v.watch = None;
    let away = dir.path().with_extension("away");
    std::fs::rename(dir.path(), &away).unwrap();
    std::fs::create_dir(dir.path()).unwrap();
    v.relist();
    assert_eq!(v.folder.pictures, [a], "the empty mount point");
    std::fs::remove_dir(dir.path()).unwrap();
    std::fs::rename(&away, dir.path()).unwrap();
    v.event(MAIN, Event::Focus(true), &mut test_ctx());
    assert_eq!(v.folder.pictures, both, "the share is back");
}

#[test]
fn a_folder_listed_again_keeps_its_order_until_every_picture_is_read() {
    let dir = folder(&[("a.bmp", 3, 3), ("b.bmp", 2, 2)]);
    let [a, b, c] = ["a.bmp", "b.bmp", "c.bmp"].map(|n| dir.path().join(n));
    let order = (reprisekit::controls::shellview::Field::Dimensions, true);
    let mut v = Viewer::new(Some(a.clone()));
    v.order = order;
    let mut listed = |early: bool, pictures: &[&PathBuf]| {
        v.handle(Msg::Listed {
            dir: dir.path().into(),
            order,
            early,
            pictures: pictures.iter().map(|p| p.to_path_buf()).collect(),
        });
        v.folder.pictures.clone()
    };
    assert_eq!(listed(true, &[&a, &b]), [a.clone(), b.clone()], "alone");
    assert_eq!(listed(false, &[&b, &a]), [b.clone(), a.clone()]);
    assert_eq!(listed(true, &[&a, &b, &c]), [b.clone(), a.clone()]);
    assert_eq!(listed(false, &[&c, &b, &a]), [c, b, a]);
}

#[test]
fn a_slideshow_launch_goes_full_screen_once_the_window_is_on_an_output() {
    let dir = folder(&[("a.bmp", 2, 2), ("b.bmp", 2, 2)]);
    let at = dir.path().join("a.bmp");
    let asked = launch(vec!["--slideshow".into(), at.clone().into()]);
    let slideshow = asked.slideshow;
    assert_eq!((asked.path.as_ref(), slideshow), (Some(&at), true));
    let mut v = opened(at);
    v.slideshow_at_start = slideshow;
    let mut ctx = test_ctx();
    assert_eq!(v.event(MAIN, Event::Wake, &mut ctx).fullscreen, None);
    let on_output = Event::Output((1920, 1080));
    assert_eq!(
        v.event(MAIN, on_output.clone(), &mut ctx).fullscreen,
        Some(true)
    );
    assert!(v.slide_due.is_some(), "the slides run");
    assert_eq!(v.event(MAIN, on_output, &mut ctx).fullscreen, None, "once");
}

#[test]
fn a_window_reopens_on_the_picture_it_shows() {
    assert_eq!(Viewer::new(None).reopen(MAIN), None);
    let dir = folder(&[("a.bmp", 2, 2), ("b.bmp", 2, 2)]);
    let at = |name: &str| dir.path().join(name).to_str().map(String::from);
    let mut v = opened(dir.path().join("a.bmp"));
    assert_eq!(v.reopen(MAIN), at("a.bmp"));
    v.go(Step::Next);
    assert_eq!(v.reopen(MAIN), at("b.bmp"), "Next moves it along");
}

mod resizing {
    use super::*;
    use crate::menu::{row, title};
    use crate::resize::RESIZE;
    use repriseapp::resizeform;

    fn alt(v: &mut Viewer, ch: char, ctx: &mut Ctx) {
        let ev = Event::Key(KeyInput {
            sym: ch as u32,
            utf8: Some(ch.to_string()),
            mods: Mods {
                alt: true,
                ..Mods::default()
            },
            edit: Some(reprisekit::textedit::EditKey::Insert(ch.to_string())),
        });
        v.event(RESIZE, ev, ctx);
    }

    /// Types `s` over the whole of the dialog's focused field.
    fn retype(v: &mut Viewer, s: &str, ctx: &mut Ctx) {
        for k in [
            reprisekit::textedit::EditKey::SelectAll,
            reprisekit::textedit::EditKey::Insert(s.into()),
        ] {
            let ev = Event::Key(KeyInput {
                sym: 0,
                utf8: None,
                mods: Mods::default(),
                edit: Some(k),
            });
            v.event(RESIZE, ev, ctx);
        }
    }

    fn field(v: &Viewer, id: &str) -> String {
        v.resize
            .as_ref()
            .expect("Resize is up")
            .form
            .edit_text(id)
            .into()
    }

    /// The picture's size and its pixel bytes' count, as Save As's encoder got them.
    fn sizing_encoder(
        px: reprisefs::stillfile::Pixels<'_>,
        w: u32,
        h: u32,
        _: &reprisefs::stillfile::Still,
        _: Option<&[u8]>,
    ) -> Result<reprisefs::stillfile::Coded, String> {
        let (reprisefs::stillfile::Pixels::Rgb(bytes) | reprisefs::stillfile::Pixels::Rgba(bytes)) =
            px;
        Ok(format!("{w}x{h} {}", bytes.len()).into_bytes().into())
    }

    #[test]
    fn resize_takes_the_turned_size_and_saves_the_picture_at_the_size_asked() {
        let dir = folder(&[("a.bmp", 6, 2)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.encoder = sizing_encoder;
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.command(title::IMAGE, row::RESIZE, &ctx);
        alt(&mut v, 'i', &mut ctx);
        assert_eq!(
            (field(&v, resizeform::H), field(&v, resizeform::V)),
            ("2".into(), "6".into()),
            "Pixels shows the picture as it is turned"
        );
        alt(&mut v, 'h', &mut ctx);
        retype(&mut v, "4", &mut ctx);
        assert_eq!(field(&v, resizeform::V), "12", "Vertical keeps the ratio");
        v.event(RESIZE, key(keysym::RETURN, Mods::default()), &mut ctx);
        assert!(v.resize.is_none(), "OK closes Resize");
        assert!(v.saveas.is_some(), "and opens Save As");
        let to = dir.path().join("small.bmp");
        v.saveas_picked(to.clone());
        land(&mut v, &mut ctx);
        assert_eq!(
            std::fs::read(&to).unwrap(),
            b"4x12 144",
            "4 x 12 RGB pixels"
        );
        assert_eq!(name(&v), "a.bmp", "the picture it was made from stays");
    }

    #[test]
    fn a_size_out_of_range_says_so_over_resize_and_keeps_it_up() {
        let dir = folder(&[("a.bmp", 6, 2)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.command(title::IMAGE, row::RESIZE, &ctx);
        alt(&mut v, 'h', &mut ctx);
        retype(&mut v, "501", &mut ctx);
        v.event(RESIZE, key(keysym::RETURN, Mods::default()), &mut ctx);
        assert!(v.resize.is_some(), "Resize stays up");
        assert!(v.saveas.is_none());
        assert_eq!(
            v.error.shown().map(|b| b.fields.text.as_str()),
            Some("Please enter a whole number from 1 to 500.")
        );
        let win = v.error.win().expect("the error box");
        assert_eq!(v.parent(win), Some(RESIZE), "over Resize");
    }

    #[test]
    fn closing_resize_withdraws_its_error_box() {
        let dir = folder(&[("a.bmp", 6, 2)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.command(title::IMAGE, row::RESIZE, &ctx);
        alt(&mut v, 'h', &mut ctx);
        retype(&mut v, "0", &mut ctx);
        v.event(RESIZE, key(keysym::RETURN, Mods::default()), &mut ctx);
        assert!(v.error.is_shown());
        v.event(RESIZE, Event::CloseRequest, &mut ctx);
        assert!(v.resize.is_none());
        assert!(!v.error.is_shown(), "the box over Resize goes with it");
    }

    #[test]
    fn resize_keeps_the_picture_it_opened_on_while_the_next_one_loads() {
        let dir = folder(&[("a.bmp", 6, 2)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.encoder = sizing_encoder;
        v.command(title::IMAGE, row::RESIZE, &ctx);
        v.picture = None;
        v.event(RESIZE, key(keysym::RETURN, Mods::default()), &mut ctx);
        assert!(v.saveas.is_some(), "OK goes on to Save As");
        let to = dir.path().join("same.bmp");
        v.saveas_picked(to.clone());
        land(&mut v, &mut ctx);
        assert_eq!(std::fs::read(&to).unwrap(), b"6x2 36");
    }

    #[test]
    fn resize_greys_without_a_picture() {
        let dir = folder(&[]);
        let mut v = opened(dir.path().join("notes.txt"));
        v.sync_menus();
        assert!(!matches!(
            v.bar.menus[title::IMAGE][row::RESIZE],
            MenuItem::Entry { enabled: true, .. }
        ));
    }

    #[test]
    fn resize_underlines_its_access_keys_while_its_window_shows_them() {
        let dir = folder(&[("a.bmp", 6, 2)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.prime(&mut ctx);
        v.command(title::IMAGE, row::RESIZE, &ctx);
        let (w, h) = (v.children().into_iter())
            .find(|c| c.id == RESIZE)
            .expect("its window")
            .size;
        let mut drawn = |ctx: &Ctx| {
            let mut c = Canvas::new(w as u32, h as u32);
            v.draw(RESIZE, &mut c, ctx);
            fnv(&c)
        };
        let plain = drawn(&ctx);
        ctx.theme.access_keys = true;
        assert_ne!(drawn(&ctx), plain, "the labels take their underlines");
    }

    #[test]
    fn the_resize_dialog_is_pinned_per_interface_and_scale() {
        reprisekit::pins::fonts();
        let dir = folder(&[("a.bmp", 6, 2)]);
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(i);
            let mut v = opened(dir.path().join("a.bmp"));
            v.prime(&mut ctx);
            v.command(title::IMAGE, row::RESIZE, &ctx);
            let size = (v.children().into_iter())
                .find(|c| c.id == RESIZE)
                .expect("its window")
                .size;
            ctx.size = size;
            for s in [1, 2] {
                let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, s);
                ctx.at_scale(s, |ctx| v.draw(RESIZE, &mut c, ctx));
                got.push((format!("{i:?} x{s}"), fnv(&c)));
            }
        }
        let file = reprisekit::crate_dir!().join("tests/pins/resize.txt");
        reprisekit::pins::check_file(&file, &got);
    }
}

/// A font landing redraws every window without an event, so a box drawn then takes the UI font
/// the host loaded.
#[test]
fn a_draw_takes_the_ui_font_the_host_holds() {
    let mut v = Viewer::new(None);
    let ctx = test_ctx();
    assert!(!Rc::ptr_eq(&v.dialog_text, &ctx.text));
    v.draw(MAIN, &mut Canvas::new(320, 240), &ctx);
    assert!(Rc::ptr_eq(&v.dialog_text, &ctx.text));
}

fn held(ctrl: bool, shift: bool, alt: bool) -> Mods {
    Mods { ctrl, shift, alt }
}

#[test]
fn a_delete_under_settings_that_cannot_be_read_says_so_in_its_question() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("a.bmp"), bmp(4, 4)).unwrap();
    std::fs::write(root.path().join("config.toml"), "[recycle_bin\n").unwrap();
    let _bin = reprisefs::trash::TempBin::at(root.path());
    let mut v = opened(root.path().join("a.bmp"));
    press(&mut v, keysym::DELETE, &mut test_ctx());
    let (b, _) = v.delete.up().expect("it asks");
    let text = &b.fields.text;
    assert!(
        text.starts_with("The Recycle Bin settings in config.toml cannot be read: line 1"),
        "{text}"
    );
}

#[test]
fn delete_with_ctrl_or_alt_held_asks_nothing() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("a.bmp"), bmp(4, 4)).unwrap();
    let config = root.path().join("config.toml");
    std::fs::write(&config, "[recycle_bin]\nconfirm = true\n").unwrap();
    let _bin = reprisefs::trash::TempBin::at(root.path());
    let mut v = opened(root.path().join("a.bmp"));
    let mut ctx = test_ctx();
    for sym in [keysym::DELETE, keysym::KP_DELETE] {
        assert_eq!(input::accel(sym, held(false, false, true)), None);
        for (mods, chord) in [
            (held(true, false, true), "Ctrl+Alt+Delete"),
            (held(true, false, false), "Ctrl+Delete"),
            (held(false, false, true), "Alt+Delete"),
            (held(true, true, false), "Ctrl+Shift+Delete"),
            (held(false, true, true), "Shift+Alt+Delete"),
            (held(true, true, true), "Ctrl+Shift+Alt+Delete"),
        ] {
            v.event(MAIN, key(sym, mods), &mut ctx);
            assert!(v.delete.is_empty(), "{chord}");
        }
    }
    v.event(
        MAIN,
        key(keysym::DELETE, held(false, true, false)),
        &mut ctx,
    );
    let erase = v.delete.up().map(|(_, (_, erase, _))| *erase);
    assert_eq!(erase, Some(true), "Shift+Delete asks to delete for good");
    assert!(root.path().join("a.bmp").exists());
}

#[test]
fn each_key_row_runs_its_row_on_its_exact_chord() {
    for &(a, at) in menu::KEYS {
        let sym = match a.mods.shift {
            true => u32::from(char::from_u32(a.sym).unwrap().to_ascii_uppercase()),
            false => a.sym,
        };
        let mods = held(a.mods.ctrl, a.mods.shift, a.mods.alt);
        assert_eq!(
            input::accel(sym, mods),
            Some(at),
            "{} runs {at:?}",
            a.spelling()
        );
    }
}

#[test]
fn a_ctrl_shift_or_ctrl_alt_letter_without_a_row_runs_nothing() {
    for c in b'a'..=b'z' {
        let (lower, upper) = (u32::from(c), u32::from(c.to_ascii_uppercase()));
        let shifted = menu::KEYS
            .iter()
            .any(|(a, _)| a.mods.shift && a.sym == lower);
        if !shifted {
            assert_eq!(
                input::accel(upper, held(true, true, false)),
                None,
                "Ctrl+Shift+{}",
                c as char
            );
        }
        assert_eq!(
            input::accel(lower, held(true, false, true)),
            None,
            "Ctrl+Alt+{}",
            c as char
        );
    }
}

#[test]
fn zoom_and_digit_keys_run_with_shift_held_or_not() {
    let ctrl = held(true, false, false);
    let shifted = held(true, true, false);
    let zoom_in = Some((menu::title::VIEW, menu::row::ZOOM_IN));
    let zoom_out = Some((menu::title::VIEW, menu::row::ZOOM_OUT));
    assert_eq!(input::accel(0x2b, shifted), zoom_in, "Ctrl+Shift+=");
    assert_eq!(input::accel(0x3d, ctrl), zoom_in, "Ctrl+=");
    assert_eq!(input::accel(keysym::KP_ADD, ctrl), zoom_in, "Ctrl+keypad +");
    assert_eq!(input::accel(0x2d, ctrl), zoom_out, "Ctrl+-");
    assert_eq!(
        input::accel(keysym::KP_SUBTRACT, ctrl),
        zoom_out,
        "Ctrl+keypad -"
    );
    assert_eq!(
        input::accel(0x31, shifted),
        Some((menu::title::VIEW, menu::row::FIT)),
        "a shifted Ctrl+1"
    );
}

#[test]
fn ctrl_0_shows_the_actual_size_and_ctrl_1_fits_the_window() {
    let ctrl = held(true, false, false);
    assert_eq!(
        input::accel(0x30, ctrl),
        Some((menu::title::VIEW, menu::row::ACTUAL))
    );
    assert_eq!(
        input::accel(0x31, ctrl),
        Some((menu::title::VIEW, menu::row::FIT))
    );
    let plain = held(false, false, false);
    assert_eq!(
        input::accel(0x2b, plain),
        Some((menu::title::VIEW, menu::row::ZOOM_IN)),
        "+ alone still zooms in"
    );
    assert_eq!(
        input::accel(0x2d, plain),
        Some((menu::title::VIEW, menu::row::ZOOM_OUT)),
        "- alone still zooms out"
    );
}

#[test]
fn the_menu_shows_each_rows_first_key_in_the_table() {
    let menus = menu::menus();
    for (t, (_, rows)) in menus.iter().enumerate() {
        for (r, item) in rows.iter().enumerate() {
            let reprisekit::controls::menu::MenuItem::Entry { shortcut, .. } = item else {
                continue;
            };
            let from_table = reprisekit::controls::accel::shortcut(menu::KEYS, (t, r));
            if from_table.is_some() {
                assert_eq!(*shortcut, from_table, "row {t}.{r}");
            } else {
                assert!(
                    !shortcut.as_deref().is_some_and(|s| s.starts_with("Ctrl+")),
                    "row {t}.{r} spells {shortcut:?} outside the table"
                );
            }
        }
    }
    for &((t, r), text) in SHOWN {
        let reprisekit::controls::menu::MenuItem::Entry { shortcut, .. } = &menus[t].1[r] else {
            panic!("row {t}.{r} is an entry");
        };
        assert_eq!(shortcut.as_deref(), Some(text), "row {t}.{r}");
    }
}

/// The English shortcut text of the rows with a Ctrl key.
const SHOWN: &[((usize, usize), &str)] = &[
    ((menu::title::FILE, menu::row::OPEN), "Ctrl+O"),
    ((menu::title::FILE, menu::row::SAVE_AS), "Ctrl+S"),
    ((menu::title::FILE, menu::row::PRINT), "Ctrl+P"),
    ((menu::title::EDIT, menu::row::COPY), "Ctrl+C"),
    ((menu::title::VIEW, menu::row::ZOOM_IN), "Ctrl++"),
    ((menu::title::VIEW, menu::row::ZOOM_OUT), "Ctrl+-"),
    ((menu::title::VIEW, menu::row::ACTUAL), "Ctrl+0"),
    ((menu::title::VIEW, menu::row::FIT), "Ctrl+1"),
    ((menu::title::IMAGE, menu::row::ROTATE_CW), "Ctrl+R"),
    ((menu::title::IMAGE, menu::row::ROTATE_CCW), "Ctrl+L"),
];

#[test]
fn help_about_opens_the_about_box_and_esc_closes_it() {
    let mut ctx = test_ctx();
    let mut v = Viewer::new(None);
    assert_eq!(v.bar.titles[menu::title::HELP].label, "Help");
    let alt_h = Event::Key(KeyInput {
        sym: u32::from(b'h'),
        utf8: Some("h".into()),
        mods: Mods {
            alt: true,
            ..Mods::default()
        },
        edit: None,
    });
    v.event(MAIN, alt_h, &mut ctx);
    let a = Event::Key(KeyInput {
        sym: u32::from(b'a'),
        utf8: Some("a".into()),
        mods: Mods::default(),
        edit: None,
    });
    v.event(MAIN, a, &mut ctx);
    let about = repriseapp::about::ABOUT;
    let kids = v.children();
    let child = kids.iter().find(|k| k.id == about);
    assert_eq!(
        child.map(|k| k.title.as_str()),
        Some("About Image Viewer"),
        "Help > About opens the About box"
    );
    v.event(about, key(keysym::ESCAPE, Mods::default()), &mut ctx);
    assert!(
        v.children().iter().all(|k| k.id != about),
        "Esc closes the About box"
    );
}

#[test]
fn a_picture_dropped_on_the_window_shows_with_its_folder() {
    let dir = folder(&[("a.bmp", 4, 4), ("b.bmp", 4, 4)]);
    let b = dir.path().join("b.bmp");
    let mut ctx = test_ctx();
    let mut v = Viewer::new(None);
    let enter = Event::DragEnter {
        x: 50,
        y: 50,
        offered: repriseapp::Offered {
            files: true,
            link: false,
            text: true,
        },
        source: repriseapp::Actions::ALL,
        action: None,
        own: false,
    };
    let reply = v.event(MAIN, enter, &mut ctx);
    assert!(
        matches!(reply.drag_accept, Some(Some(_))),
        "the drag is taken"
    );
    let drop = Event::DragDrop {
        x: 50,
        y: 50,
        data: repriseapp::Dropped::Files(vec![b.clone()]),
        action: repriseapp::DragAction::Copy,
        source: repriseapp::Actions::ALL,
        drop: repriseapp::DropId(1),
    };
    v.bar.open = Some(0);
    v.event(MAIN, drop, &mut ctx);
    assert_eq!(v.bar.open, None, "the drop closes the menu");
    assert_eq!(v.folder.current(), Some(b.as_path()));
    v.go(Step::Previous);
    assert_eq!(v.folder.current(), Some(dir.path().join("a.bmp").as_path()));
}

#[test]
fn a_narrow_window_folds_the_toolbar_into_a_more_menu_of_their_rows() {
    let dir = folder(&[("a.bmp", 60, 20), ("b.bmp", 4, 4)]);
    let mut ctx = test_ctx().with_size((200, 240));
    let mut v = tooled(dir.path().join("a.bmp"), &mut ctx);
    let ch = v.chrome(&ctx).expect("a toolbar");
    let more = ch.fit.more.expect("the buttons past the room fold");
    assert!(more.right() <= 200, "» {more:?} in the window");
    assert!(ch.fit.rects.last().is_some_and(|r| r.right() <= more.x));
    let (x, y) = (more.x + more.width / 2, more.y + more.height / 2);
    motion(&mut v, (x, y), &mut ctx);
    assert!(v.tools.bar.more_hot, "the » lights under the pointer");
    let (button, mods) = (repriseapp::BTN_LEFT, Mods::default());
    let down = PointerInput::Press {
        x,
        y,
        button,
        time: 0,
        mods,
    };
    v.event(MAIN, Event::Pointer(down), &mut ctx);
    assert!(v.context.is_some(), "the » menu is up");
    assert!(
        v.tools.bar.more_held,
        "the » shows held while its menu is open"
    );
    let rows: Vec<_> = (v.more_rows(&ch.fit).into_iter())
        .map(|(_, at)| at)
        .collect();
    let want: Vec<_> = (ch.fit.folded(&v.tools.bar))
        .map(|i| Viewer::button_row(i).filter(|&(t, r)| v.row_live(t, r)))
        .collect();
    assert_eq!(
        rows, want,
        "a row for each folded button, live as its menu row"
    );
    assert!(
        want.contains(&Some((menu::title::EDIT, menu::row::DELETE))),
        "Delete folds"
    );
    v.event(MAIN, Event::Focus(false), &mut ctx);
    assert!(!v.tools.bar.more_held, "closed, the » is up again");
}

/// A PNG of `size` in one colour, written over `path` as another program's save leaves it.
fn replace_png(path: &Path, size: (u32, u32)) {
    let new = path.with_extension("new");
    image::RgbaImage::from_pixel(size.0, size.1, image::Rgba([9, 9, 9, 255]))
        .save_with_format(&new, image::ImageFormat::Png)
        .unwrap();
    std::fs::rename(new, path).unwrap();
}

#[test]
fn a_picture_saved_by_another_program_shows_as_it_is_now_at_the_same_zoom() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.png");
    replace_png(&path, (40, 30));
    let mut ctx = test_ctx();
    let mut v = opened(path.clone());
    let size = |v: &Viewer| v.picture.as_ref().map(Picture::size);
    v.view.zoom = reprisekit::controls::imageview::Zoom::Scale(2.0);
    replace_png(&path, (20, 10));
    v.event(MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(size(&v), Some((20, 10)));
    assert_eq!(
        v.view.zoom,
        reprisekit::controls::imageview::Zoom::Scale(2.0)
    );
    let shown = v.generation;
    v.event(MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(v.generation, shown, "the same file is not shown again");

    std::fs::remove_file(&path).unwrap();
    v.event(MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(size(&v), Some((20, 10)), "a file that went stays on screen");

    std::fs::write(&path, b"half").unwrap();
    v.event(MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(size(&v), Some((20, 10)), "one that no longer reads too");
    let job = |was| load::Job::Reread {
        generation: v.generation,
        path: path.clone(),
        was,
    };
    assert!(matches!(load::run(job(None)), load::Msg::Unread { .. }));
    let again = load::run(job(v.read));
    assert!(matches!(again, load::Msg::Unchanged), "it is read once");

    let late = dir.path().join("late.png");
    let mut v2 = opened(late.clone());
    assert_eq!(v2.blank, Blank::Failed(load::not_found()));
    std::fs::write(&late, b"half").unwrap();
    v2.event(MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(
        v2.blank,
        Blank::Failed(load::cannot_open()),
        "it is there now"
    );

    replace_png(&path, (5, 6));
    v.view.turn(true);
    v.event(MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(size(&v), Some((20, 10)), "a turn not saved is kept");
    v.view.turn(false);
    v.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(size(&v), Some((5, 6)));
}

#[test]
fn a_picture_that_cannot_be_shown_keeps_its_place_in_the_folder_on_the_status_bar() {
    let dir = tempfile::tempdir().unwrap();
    replace_png(&dir.path().join("a.png"), (4, 4));
    std::fs::write(dir.path().join("b.jpg"), b"").unwrap();
    let ctx = test_ctx();
    let v = opened(dir.path().join("b.jpg"));
    assert_eq!(v.status_texts(&ctx)[..3], ["b.jpg", "2 of 2", ""]);
}

mod cropping {
    use super::saving::{answer, question};
    use super::*;
    use crate::menu::{row, title};
    use reprisekit::raster::Rect;

    const DATE: &[u8] = b"2024:07:15 20:05:00\0";

    fn lit(v: &Viewer, (t, r): (usize, usize)) -> bool {
        v.row_live(t, r)
    }

    /// Logical px of picture px `at` in `v`'s box, at 100%.
    fn on_window(v: &Viewer, (x, y): (i32, i32), ctx: &Ctx) -> (i32, i32) {
        let lay = v.view_layout(ctx);
        assert_eq!((lay.scale, lay.d), (1.0, 1.0));
        let (ox, oy) = v.view.origin(&lay);
        (ox + x, oy + y)
    }

    /// Drags from picture px `from` to `to`.
    fn drag(v: &mut Viewer, from: (i32, i32), to: (i32, i32), ctx: &mut Ctx) {
        let ((x, y), to) = (on_window(v, from, ctx), on_window(v, to, ctx));
        v.event(MAIN, left(x, y), ctx);
        motion(v, to, ctx);
        v.event(MAIN, up(to.0, to.1), ctx);
    }

    fn left(x: i32, y: i32) -> Event {
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: repriseapp::BTN_LEFT,
            time: 0,
            mods: Mods::default(),
        })
    }

    fn up(x: i32, y: i32) -> Event {
        Event::Pointer(PointerInput::Release {
            x,
            y,
            button: repriseapp::BTN_LEFT,
            mods: Mods::default(),
        })
    }

    fn alt(c: char) -> Event {
        let mods = Mods {
            alt: true,
            ..Mods::default()
        };
        Event::Key(KeyInput {
            sym: c as u32,
            utf8: None,
            mods,
            edit: Some(reprisekit::textedit::EditKey::Insert(c.into())),
        })
    }

    fn frame(v: &Viewer) -> Option<Rect> {
        v.crop.as_ref().map(|k| k.frame.rect())
    }

    /// A 60 x 40 JPEG whose Exif holds a date taken and, in its XMP, 40 bytes of 0xab.
    fn photo(at: &Path) {
        let tiff = [
            &b"MM\0*\0\0\0\x08\0\x03"[..],
            b"\x01\x12\0\x03\0\0\0\x01\0\x01\0\0",
            b"\x01\x32\0\x02\0\0\0\x14\0\0\0\x32",
            b"\x02\xbc\0\x01\0\0\0\x28\0\0\0\x46",
            b"\0\0\0\0",
            DATE,
            &[0xab; 40],
        ]
        .concat();
        let px = [90u8; 60 * 40 * 3];
        let how = reprisefs::stillfile::Still::Jpg(90);
        let jpeg =
            reprisefs::stillfile::encode(reprisefs::stillfile::Pixels::Rgb(&px), 60, 40, &how)
                .unwrap();
        let bytes = reprisefs::exif::with_exif(&jpeg, &how, &tiff).unwrap();
        std::fs::write(at, bytes).unwrap();
    }

    fn holds(path: &Path, what: &[u8]) -> bool {
        let bytes = std::fs::read(path).unwrap();
        bytes.windows(what.len()).any(|w| w == what)
    }

    #[test]
    fn a_frame_drawn_on_a_turned_picture_saves_what_it_holds() {
        let dir = folder(&[("a.bmp", 40, 20)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        ctrl(&mut v, u32::from(b'r'), &mut ctx);
        v.command(title::IMAGE, row::CROP, &ctx);
        assert_eq!(frame(&v), Some(Rect::new(0, 0, 20, 40)), "all of it");
        press(&mut v, keysym::RETURN, &mut ctx);
        assert!(v.saveas.is_none(), "nothing is cut off yet");
        drag(&mut v, (5, 10), (14, 29), &mut ctx);
        assert_eq!(frame(&v), Some(Rect::new(5, 10, 10, 20)));
        press(&mut v, keysym::RETURN, &mut ctx);
        let to = dir.path().join("cut.bmp");
        assert!(v.saveas.is_some(), "Enter opens Save As");
        v.saveas_picked(to.clone());
        land(&mut v, &mut ctx);
        let cut = image::load_from_memory(&std::fs::read(&to).unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(cut.dimensions(), (10, 20));
        for (x, y, px) in cut.enumerate_pixels() {
            assert_eq!(px.0[..2], [y as u8 + 10, 19 - (x as u8 + 5)], "{x}, {y}");
        }
        assert_eq!(name(&v), "a.bmp", "the picture it was cut from stays");
        assert_eq!(frame(&v), None);
        assert_eq!(v.status_texts(&ctx)[0], "Saved as cut.bmp.");
    }

    #[test]
    fn after_a_crop_next_goes_on_from_the_picture_and_the_frame_keeps_the_last_shape() {
        let dir = folder(&[("1.bmp", 60, 40), ("2.bmp", 40, 60), ("3.bmp", 60, 40)]);
        let elsewhere = tempfile::tempdir().unwrap();
        let xbel = dir.path().join("recently-used.xbel");
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("1.bmp"));
        v.recent = Recent::at(DESKTOP, Some(xbel.clone()));
        v.command(title::IMAGE, row::CROP, &ctx);
        v.event(MAIN, alt('4'), &mut ctx);
        assert_eq!(frame(&v), Some(Rect::new(3, 0, 53, 40)));
        press(&mut v, keysym::RETURN, &mut ctx);
        let to = dir.path().join("1b.bmp");
        v.saveas_picked(to.clone());
        land(&mut v, &mut ctx);
        assert!(to.exists());
        assert_eq!(
            (name(&v), v.folder.position()),
            ("1.bmp".into(), "1 of 4".into())
        );
        v.recent.settle();
        let mut marks = reprisefs::recent::RecentFiles::at(Some(xbel));
        assert!(marks.bookmarks().iter().any(|m| m.path == to));
        press(&mut v, keysym::RIGHT, &mut ctx);
        press(&mut v, keysym::RIGHT, &mut ctx);
        assert_eq!(name(&v), "2.bmp");
        v.command(title::IMAGE, row::CROP, &ctx);
        assert_eq!(frame(&v), Some(Rect::new(0, 3, 40, 53)), "4:3, standing");
        press(&mut v, keysym::RETURN, &mut ctx);
        v.saveas_picked(elsewhere.path().join("2.bmp"));
        land(&mut v, &mut ctx);
        press(&mut v, keysym::RIGHT, &mut ctx);
        assert_eq!(name(&v), "3.bmp", "also after a copy in another folder");
    }

    #[test]
    fn a_cropped_jpeg_keeps_its_date_and_nothing_that_can_hold_the_picture_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.jpg");
        photo(&path);
        let before = std::fs::read(&path).unwrap();
        assert!(holds(&path, &[0xab; 40]));
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        v.command(title::IMAGE, row::CROP, &ctx);
        drag(&mut v, (10, 10), (39, 29), &mut ctx);
        ctrl(&mut v, u32::from(b's'), &mut ctx);
        assert!(v.saveas.is_some(), "Save As takes the frame too");
        v.saveas_picked(path.clone());
        assert_eq!(std::fs::read(&path).unwrap(), before, "asked about first");
        let mut tree = Tree::new(reprisekit::access::node(
            reprisekit::access::accesskit::Role::Window,
            Rect::new(0, 0, 400, 300),
        ));
        let ask = v.questions.win().expect("a question");
        v.access(ask, &mut tree, &ctx);
        let said: String = (tree.nodes())
            .filter_map(|(_, n)| n.value().or(n.label()).map(str::to_owned))
            .collect();
        assert!(
            said.contains("The rest of the picture is lost") && said.contains("lowers its quality"),
            "{said}"
        );
        v.event(ask, key(keysym::TAB, Mods::default()), &mut ctx);
        v.event(ask, key(keysym::RETURN, Mods::default()), &mut ctx);
        land(&mut v, &mut ctx);
        assert!(holds(&path, DATE), "the date taken stays");
        assert!(!holds(&path, &[0xab; 4]), "the XMP goes");
        let cut = image::load_from_memory(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!((cut.width(), cut.height()), (30, 20));
    }

    /// `jpeg` with an XMP packet of a title, a preview and `more`.
    fn titled(jpeg: &[u8], more: &str) -> Vec<u8> {
        let packet = format!(
            "http://ns.adobe.com/xap/1.0/\0<rdf:RDF xmlns:rdf=\
             'http://www.w3.org/1999/02/22-rdf-syntax-ns#' xmlns:dc=\
             'http://purl.org/dc/elements/1.1/' xmlns:xmp='http://ns.adobe.com/xap/1.0/'>\
             <rdf:Description xmlns:my='http://example.org/' dc:title='Kapu' \
             xmp:Thumbnails='PREVIEW'{more}/></rdf:RDF>"
        );
        let len = (packet.len() as u16 + 2).to_be_bytes();
        let segment = [&[0xff, 0xe1], &len[..], packet.as_bytes()].concat();
        reprisefs::orient::with_segment(jpeg, &segment).unwrap()
    }

    #[test]
    fn a_crop_under_a_new_name_keeps_the_title_in_the_file_and_the_one_typed_in_properties() {
        use reprisefs::meta;
        let dir = tempfile::tempdir().unwrap();
        let (path, to) = (dir.path().join("photo.jpg"), dir.path().join("cut.jpg"));
        photo(&path);
        std::fs::write(&path, titled(&std::fs::read(&path).unwrap(), "")).unwrap();
        let typed = meta::set_summary(&path, meta::TITLE, "The gate").is_ok();
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        v.command(title::IMAGE, row::CROP, &ctx);
        drag(&mut v, (10, 10), (39, 29), &mut ctx);
        ctrl(&mut v, u32::from(b's'), &mut ctx);
        v.saveas_picked(to.clone());
        land(&mut v, &mut ctx);
        assert!(holds(&to, b"Kapu") && holds(&to, DATE));
        assert!(!holds(&to, b"PREVIEW") && !holds(&to, &[0xab; 4]));
        if typed {
            assert_eq!(meta::summary(&to).unwrap()[0], "The gate");
        }
    }

    #[test]
    fn a_copy_of_a_picture_deleted_while_it_is_shown_keeps_its_title() {
        let dir = tempfile::tempdir().unwrap();
        let (path, to) = (dir.path().join("photo.jpg"), dir.path().join("copy.jpg"));
        photo(&path);
        std::fs::write(&path, titled(&std::fs::read(&path).unwrap(), "")).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        std::fs::remove_file(&path).unwrap();
        v.saveas_dialog();
        v.saveas_picked(to.clone());
        land(&mut v, &mut ctx);
        assert!(holds(&to, b"Kapu"));
    }

    #[test]
    fn save_as_over_the_picture_shown_names_the_text_it_loses() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo");
        let mut ctx = test_ctx();
        for (more, filter, said) in [
            ("", 1, "lowers its quality.\n"),
            (
                " my:Place='a'",
                1,
                "lowers its quality. Some of its text is dropped.\n",
            ),
            (
                "",
                3,
                "print size. Its Exif is dropped. Its text, such as a title or keywords, is \
                 dropped.\n",
            ),
        ] {
            photo(&path);
            std::fs::write(&path, titled(&std::fs::read(&path).unwrap(), more)).unwrap();
            let mut v = opened(path.clone());
            v.saveas_dialog();
            let dlg = &mut v.saveas.as_mut().unwrap().dlg;
            dlg.set_filter(filter);
            dlg.type_file_name("\"photo\"");
            v.saveas_picked(path.clone());
            let asked = question(&v).unwrap();
            assert!(asked.contains(said), "{asked}");
            answer(&mut v, &mut ctx, false);
        }
    }

    #[test]
    fn a_crop_over_a_photo_with_only_a_comment_names_the_comment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.jpg");
        photo(&path);
        let comment = b"\xff\xfe\0\x0dby the gate";
        let file = reprisefs::orient::with_segment(&std::fs::read(&path).unwrap(), comment);
        std::fs::write(&path, file.unwrap()).unwrap();
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        v.command(title::IMAGE, row::CROP, &ctx);
        drag(&mut v, (10, 10), (39, 29), &mut ctx);
        press(&mut v, keysym::RETURN, &mut ctx);
        v.saveas_picked(path);
        let asked = question(&v).unwrap();
        assert!(
            asked.contains("quality. Its comment is dropped.\n"),
            "{asked}"
        );
    }

    #[test]
    fn a_picture_that_changed_under_the_frame_is_not_cropped() {
        let dir = folder(&[("a.bmp", 40, 20), ("b.bmp", 40, 20)]);
        let path = dir.path().join("a.bmp");
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        v.command(title::IMAGE, row::CROP, &ctx);
        drag(&mut v, (5, 5), (14, 14), &mut ctx);
        press(&mut v, keysym::RETURN, &mut ctx);
        std::fs::write(&path, bmp(30, 30)).unwrap();
        let to = dir.path().join("cut.bmp");
        v.saveas_picked(to.clone());
        land(&mut v, &mut ctx);
        assert!(!to.exists());
        let said = &v.error.shown().expect("an error").fields.text;
        assert!(said.contains("Cancel and crop it again"), "{said}");
    }

    #[test]
    fn a_crop_of_a_file_that_is_gone_writes_nothing() {
        let dir = folder(&[("a.bmp", 40, 20)]);
        let path = dir.path().join("a.bmp");
        let mut ctx = test_ctx();
        let mut v = opened(path.clone());
        v.command(title::IMAGE, row::CROP, &ctx);
        drag(&mut v, (5, 5), (14, 14), &mut ctx);
        press(&mut v, keysym::RETURN, &mut ctx);
        std::fs::remove_file(&path).unwrap();
        let to = dir.path().join("cut.bmp");
        v.saveas_picked(to.clone());
        land(&mut v, &mut ctx);
        assert!(!to.exists());
        let said = &v.error.shown().expect("an error").fields.text;
        assert!(said.contains("nothing was saved"), "{said}");
    }

    #[test]
    fn the_bars_access_key_crops_and_a_scrollbar_arrow_comes_up_under_the_frame() {
        let dir = folder(&[("a.bmp", 250, 900)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        ctrl(&mut v, u32::from(b'0'), &mut ctx);
        v.command(title::IMAGE, row::CROP, &ctx);
        let alt_p = || alt('p');
        v.event(MAIN, alt_p(), &mut ctx);
        assert!(v.saveas.is_none(), "Crop is grey over the whole picture");
        let view = v.view_layout(&ctx).view;
        let (x, y) = (view.right() + 4, view.bottom() - 4);
        assert!(v.view.bar_at(&v.view_layout(&ctx), x, y).is_some());
        v.event(MAIN, left(x, y), &mut ctx);
        v.event(MAIN, up(x, y), &mut ctx);
        assert!(!v.view.release(), "the arrow is up already");
        v.view.top = 0;
        drag(&mut v, (20, 20), (60, 60), &mut ctx);
        v.event(MAIN, alt_p(), &mut ctx);
        assert!(v.saveas.is_some());
    }

    #[test]
    fn the_frame_holds_the_rows_that_would_move_it_and_esc_cancel_or_a_step_takes_it_off() {
        let dir = folder(&[("a.bmp", 40, 20), ("b.bmp", 40, 20)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        let held = [
            (title::IMAGE, row::CROP),
            (title::IMAGE, row::RESIZE),
            (title::IMAGE, row::ROTATE_CW),
            (title::VIEW, row::FULL_SCREEN),
            (title::VIEW, row::SLIDESHOW),
        ];
        let start = |v: &mut Viewer, ctx: &Ctx| {
            v.command(title::IMAGE, row::CROP, ctx);
            v.sync_menus();
            assert!(held.iter().all(|&at| !lit(v, at)));
        };
        start(&mut v, &ctx);
        let at = on_window(&v, (20, 10), &ctx);
        for time in [0, 10] {
            v.event(MAIN, left(at.0, at.1), &mut ctx);
            v.event(MAIN, up(at.0, at.1), &mut ctx);
            assert!(
                !v.full,
                "press at {time} ms: no double click to full screen"
            );
        }
        press(&mut v, keysym::ESCAPE, &mut ctx);
        assert!(v.crop.is_none() && held.iter().all(|&at| lit(&v, at)));
        start(&mut v, &ctx);
        press(&mut v, keysym::PAGE_DOWN, &mut ctx);
        assert_eq!((name(&v), frame(&v)), ("b.bmp".into(), None));
        start(&mut v, &ctx);
        let mut c = Canvas::new(320, 240);
        v.draw(MAIN, &mut c, &ctx);
        let mut tree = Tree::new(reprisekit::access::node(
            reprisekit::access::accesskit::Role::Window,
            Rect::new(0, 0, 320, 240),
        ));
        v.access(MAIN, &mut tree, &ctx);
        let cancel = (tree.nodes())
            .find(|(_, n)| n.label() == Some("Cancel"))
            .and_then(|(_, n)| n.bounds())
            .expect("a Cancel button");
        let (x, y) = (cancel.x0 as i32 + 5, cancel.y0 as i32 + 5);
        v.event(MAIN, left(x, y), &mut ctx);
        v.event(MAIN, up(x, y), &mut ctx);
        assert_eq!(frame(&v), None);
    }

    #[test]
    fn the_bars_shapes_take_the_frame_by_key_and_mouse_and_say_which_is_picked() {
        use reprisekit::access::accesskit::{Role, Toggled};
        let dir = folder(&[("a.bmp", 60, 40)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        v.command(title::IMAGE, row::CROP, &ctx);
        let shapes = |v: &mut Viewer, ctx: &Ctx| {
            let mut c = Canvas::new(320, 240);
            v.draw(MAIN, &mut c, ctx);
            let window = Rect::new(0, 0, 320, 240);
            let node = reprisekit::access::node(Role::Window, window);
            let mut tree = Tree::new(node);
            v.access(MAIN, &mut tree, ctx);
            (tree.nodes())
                .filter(|(_, n)| n.role() == Role::RadioButton)
                .map(|(_, n)| {
                    let (name, r) = (n.label().unwrap_or_default(), n.bounds().unwrap());
                    let at = ((r.x0 + 5.0) as i32, (r.y0 + 5.0) as i32);
                    (name.to_string(), n.toggled() == Some(Toggled::True), at)
                })
                .collect::<Vec<_>>()
        };
        let picked = |v: &mut Viewer, ctx: &Ctx| -> Vec<String> {
            let on = shapes(v, ctx).into_iter().filter(|s| s.1);
            on.map(|s| s.0).collect()
        };
        assert_eq!(picked(&mut v, &ctx), ["Free"]);
        v.event(MAIN, alt('q'), &mut ctx);
        assert_eq!(frame(&v), Some(Rect::new(10, 0, 40, 40)));
        assert_eq!(picked(&mut v, &ctx), ["Square"]);
        v.event(MAIN, alt('5'), &mut ctx);
        assert_eq!(frame(&v), Some(Rect::new(5, 0, 50, 40)), "lying");
        let all = shapes(&mut v, &ctx);
        let names: Vec<_> = all.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(names, ["Free", "Square", "3:2", "4:3", "4:5", "16:9"]);
        for (name, _, (x, y)) in &all {
            v.event(MAIN, left(*x, *y), &mut ctx);
            v.event(MAIN, up(*x, *y), &mut ctx);
            assert_eq!(picked(&mut v, &ctx), [name.as_str()]);
        }
        v.event(MAIN, alt('5'), &mut ctx);
        drag(&mut v, (0, 5), (18, 35), &mut ctx);
        let r = frame(&v).unwrap();
        assert_eq!((r.width, r.height), (25, 31), "drawn standing");
        press(&mut v, keysym::RETURN, &mut ctx);
        assert!(v.saveas.is_some(), "Enter crops from any shape");
    }

    #[test]
    fn the_smallest_window_shows_the_whole_bar_and_some_of_the_picture() {
        use reprisekit::access::accesskit::Role;
        let dir = folder(&[("a.bmp", 60, 40)]);
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(look);
            let mut v = opened(dir.path().join("a.bmp"));
            assert_eq!(v.min_size(MAIN), None, "a window kept small stays small");
            v.command(title::IMAGE, row::CROP, &ctx);
            let least = v.min_size(MAIN).unwrap();
            for w in (least.0..700).step_by(5) {
                ctx.size = (w, least.1);
                let mut c = Canvas::new(w as u32, least.1 as u32);
                v.draw(MAIN, &mut c, &ctx);
                let window = Rect::new(0, 0, w, v.box_rect(&ctx).y);
                let node = reprisekit::access::node(Role::Window, window);
                let mut tree = Tree::new(node);
                v.crop.as_ref().unwrap().bar.access(
                    &mut tree,
                    reprisekit::access::ROOT,
                    &ctx.text,
                    ctx.theme.fonts.size_px,
                );
                let parts: Vec<_> = (tree.nodes())
                    .filter_map(|(_, n)| {
                        let r = n.bounds().filter(|_| n.role() != Role::Window)?;
                        let (x, y) = (r.x0 as i32, r.y0 as i32);
                        Some(Rect::new(x, y, r.x1 as i32 - x, r.y1 as i32 - y))
                    })
                    .collect();
                assert!(parts.len() >= 9, "{parts:?}");
                for (i, a) in parts.iter().enumerate() {
                    assert_eq!(a.intersect(&window), *a, "{look:?} at {w}");
                    assert!(!parts[..i].iter().any(|b| a.intersects(*b)), "{w}: {a:?}");
                }
                let left = v.box_rect(&ctx).height;
                assert!(left >= 40, "{look:?} at {w}: {left} px of the picture");
            }
            press(&mut v, keysym::ESCAPE, &mut ctx);
            assert_eq!(v.min_size(MAIN), None);
        }
    }

    #[test]
    fn a_drag_past_a_zoomed_pictures_box_scrolls_it_on_each_tick() {
        let dir = folder(&[("a.bmp", 250, 900)]);
        let mut ctx = test_ctx();
        let mut v = opened(dir.path().join("a.bmp"));
        ctrl(&mut v, u32::from(b'0'), &mut ctx);
        v.command(title::IMAGE, row::CROP, &ctx);
        v.view.top = 0;
        let (x, y) = on_window(&v, (20, 10), &ctx);
        v.event(MAIN, left(x, y), &mut ctx);
        let r = motion(&mut v, (x + 50, 400), &mut ctx);
        assert!(r.tick, "held past the box");
        let before = frame(&v).unwrap();
        let r = v.event(MAIN, Event::Tick, &mut ctx);
        assert!(r.tick && r.redraw);
        assert_eq!(v.view.top, 24);
        assert_eq!(frame(&v).unwrap().height, before.height + 24);
    }

    #[test]
    fn the_crop_is_pinned_per_interface_and_scale() {
        reprisekit::pins::fonts();
        let dir = folder(&[("a.bmp", 200, 120)]);
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(i);
            let mut v = opened(dir.path().join("a.bmp"));
            v.command(title::IMAGE, row::CROP, &ctx);
            for _ in 0..4 {
                let mods = Mods {
                    shift: true,
                    ..Mods::default()
                };
                v.event(MAIN, key(keysym::LEFT, mods), &mut ctx);
            }
            for s in [1, 2] {
                let mut c = Canvas::with_scale(320, 240, s);
                v.follow_scale(MAIN, s, &mut ctx);
                ctx.at_scale(s, |ctx| v.draw(MAIN, &mut c, ctx));
                got.push((format!("{i:?} x{s}"), fnv(&c)));
            }
            v.event(MAIN, alt('q'), &mut ctx);
            v.follow_scale(MAIN, 1, &mut ctx);
            ctx.size = (640, 240);
            let mut c = Canvas::new(640, 240);
            v.draw(MAIN, &mut c, &ctx);
            got.push((format!("{i:?} wide, square"), fnv(&c)));
        }
        let file = reprisekit::crate_dir!().join("tests/pins/crop.txt");
        reprisekit::pins::check_file(&file, &got);
    }
}
