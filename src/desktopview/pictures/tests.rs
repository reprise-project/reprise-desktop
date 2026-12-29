use super::*;

const GREEN: u32 = 0xff20_a040;

fn thumb(width: u32, height: u32, dims: Option<(u32, u32)>) -> thumbpipe::Thumb {
    thumbpipe::Thumb { width, height, pixels: vec![GREEN; (width * height) as usize], dims }
}

/// The rows and columns of `c` showing the picture, as (x, y, w, h).
fn shown(c: &Canvas) -> (i32, i32, i32, i32) {
    let (w, h) = (c.width as i32, c.height as i32);
    let ink = |x: i32, y: i32| c.get(x, y) == GREEN;
    let cols: Vec<i32> = (0..w).filter(|&x| (0..h).any(|y| ink(x, y))).collect();
    let rows: Vec<i32> = (0..h).filter(|&y| (0..w).any(|x| ink(x, y))).collect();
    let (x0, y0) = (cols[0], rows[0]);
    (x0, y0, cols[cols.len() - 1] - x0 + 1, rows[rows.len() - 1] - y0 + 1)
}

#[test]
fn a_whole_picture_fills_its_square_without_a_drawn_folder_and_keeps_its_shape() {
    let square = icon_of(thumb(128, 128, None), true, 2);
    assert_eq!((square.device_size(), square.scale()), ((64, 64), 1), "device pixels");
    assert_eq!(shown(&square), (2, 2, 60, 60), "all but its edge");
    let wide = icon_of(thumb(128, 64, Some((4000, 2000))), true, 1);
    assert_eq!(shown(&wide), (1, 9, 30, 14));
    assert_eq!((wide.get(16, 7), wide.get(16, 24)), (0, 0), "clear above and below");
}

#[test]
fn a_picture_stands_in_the_folder_centred_and_never_grows() {
    let wide = icon_of(thumb(128, 64, Some((800, 400))), false, 1);
    assert_eq!((wide.width, wide.height), (32, 32));
    assert_eq!(shown(&wide), (5, 11, 22, 10), "the opening's width, its foot under the lip");
    assert_eq!(wide.get(16, 4) >> 24, 0, "clear above the folder's back");
    assert_eq!(wide.get(4, 6) >> 24, 255, "the folder's tab");

    let small = icon_of(thumb(10, 5, Some((10, 5))), false, 1);
    assert_eq!(shown(&small), (11, 14, 10, 5), "at its own size");

    let tall = icon_of(thumb(64, 128, None), false, 2);
    assert_eq!((tall.width, tall.height), (64, 64), "device pixels");
    assert_eq!(shown(&tall), (24, 16, 16, 26), "the opening's height, its foot under the lip");
}

#[test]
fn a_desktop_cell_wears_its_folders_picture() {
    let mut got = Vec::new();
    for scale in [1, 2] {
        let theme = reprisekit::theme::Theme::default().scaled(scale);
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        let icon = icon_of(thumb(128, 96, Some((640, 480))), false, scale);
        let cell = |icon: Option<&Canvas>| {
            let text = text.for_output(theme.scale);
            crate::desktop::draw_cell(
                &theme,
                text,
                "Trip",
                icon,
                false,
                crate::desktop::CellMark::default(),
                None,
                None,
            )
        };
        let (worn, plain) = (cell(Some(&icon)), cell(None));
        assert_ne!(worn.pixels, plain.pixels, "the picture shows");
        let hash = reprisekit::pins::fnv(&worn);
        got.push((format!("scale {scale}"), hash));
    }
    reprisekit::check_pins!("desktop_picture", &got);
}

fn picture(path: &str, stamp: Option<u64>) -> IconPicture {
    let at = |n| (std::time::UNIX_EPOCH + Duration::from_secs(n), (0, 0), n);
    IconPicture { path: PathBuf::from(path), stamp: stamp.map(at), whole: false }
}

#[test]
fn a_picture_is_asked_for_again_at_a_new_size_or_after_it_gave_none() {
    let (a, b) = (picture("/p/a.png", None), picture("/p/b.png", None));
    let mut p = Pictures::default();
    let t0 = Instant::now();
    assert_eq!(p.wanted([&a, &b, &a], 32, t0), [a.clone(), b.clone()]);
    p.land(a.clone(), 32, Some(Canvas::new(32, 32)), t0);
    p.land(b.clone(), 32, None, t0);
    assert!(p.wanted([&a, &b], 32, t0).is_empty());
    assert!(p.shown(&a, 32).is_some() && p.shown(&b, 32).is_none());
    assert!(p.shown(&a, 64).is_none(), "another size");
    assert_eq!(p.wanted([&a, &b], 32, t0 + RETRY_AFTER), vec![b.clone()]);
    assert_eq!(p.wanted([&a, &b], 64, t0), [a.clone(), b.clone()]);

    let own = IconPicture { whole: true, ..a.clone() };
    assert_eq!(p.wanted([&a, &b, &own], 32, t0), std::slice::from_ref(&own), "the file's own icon");
    p.land(own.clone(), 32, Some(Canvas::new(32, 32)), t0);
    assert!(p.wanted([&a, &b, &own], 32, t0).is_empty());

    assert!(p.wanted([&b], 32, t0).is_empty());
    assert!(p.shown(&a, 32).is_none(), "forgotten once no icon names it");
}

#[test]
fn a_picture_saved_over_is_asked_for_again_and_shows_the_old_one_meanwhile() {
    let (old, new) = (picture("/p/a.png", Some(1)), picture("/p/a.png", Some(2)));
    let mut p = Pictures::default();
    let t0 = Instant::now();
    p.land(old.clone(), 32, Some(Canvas::new(32, 32)), t0);
    assert!(p.wanted([&old], 32, t0).is_empty());
    assert_eq!(p.wanted([&new], 32, t0), std::slice::from_ref(&new), "a new stamp");
    let (serial, _) = p.shown(&new, 32).expect("the old picture meanwhile");
    p.land(new.clone(), 32, Some(Canvas::new(32, 32)), t0);
    assert!(p.wanted([&new], 32, t0).is_empty());
    assert_ne!(p.shown(&new, 32).map(|(s, _)| s), Some(serial));

    p.land(new.clone(), 32, None, t0);
    assert!(p.wanted([&new], 32, t0 + RETRY_AFTER).is_empty(), "it gave none: once a stamp");
    assert_eq!(p.wanted([&old], 32, t0), [old]);
}

/// A helper that answers the first four requests with a 2x1 thumbnail of a 4x2 picture, from a
/// shell, and ends once its stdin closes.
fn answering() -> Command {
    let one = r"\002\0\0\0\001\0\0\0\004\0\0\0\002\0\0\0\100\240\040\377\100\240\040\377";
    let mut c = Command::new("sh");
    c.args(["-c", &format!("for i in 1 2 3 4; do printf '{one}'; done; exec cat >/dev/null")]);
    c
}

fn fetched(
    command: impl Fn() -> Command,
    paths: &[PathBuf],
    within: Duration,
) -> Vec<(PathBuf, Option<(u32, u32)>)> {
    let mut got = Vec::new();
    let stop = AtomicBool::new(false);
    fetch(command, paths, 128, &stop, within, |p, t| {
        got.push((p, t.map(|t| (t.width, t.height))));
    });
    got
}

#[test]
fn every_picture_gets_one_answer_in_order() {
    use std::os::unix::ffi::OsStrExt;
    let nul = PathBuf::from(std::ffi::OsStr::from_bytes(b"/p/a\0.png"));
    let paths = [PathBuf::from("/p/a.png"), nul, PathBuf::from("/p/b.png")];
    let got = fetched(answering, &paths, Duration::from_secs(5));
    assert_eq!(
        got,
        [
            (paths[0].clone(), Some((2, 1))),
            (paths[1].clone(), None),
            (paths[2].clone(), Some((2, 1))),
        ],
        "a path the pipe cannot carry gets none and the rest still answer"
    );
}

#[test]
fn a_helper_that_ends_without_an_answer_is_given_up_on_and_the_rest_go_on() {
    let starts = std::cell::Cell::new(0);
    let ends_first = || {
        starts.set(starts.get() + 1);
        match starts.get() {
            1 => {
                let mut c = Command::new("sh");
                c.args(["-c", "exec >&-; cat >/dev/null"]);
                c
            }
            _ => answering(),
        }
    };
    let paths = [PathBuf::from("/dead/a.png"), PathBuf::from("/p/b.png")];
    let got = fetched(ends_first, &paths, Duration::from_secs(60));
    assert_eq!(got, [(paths[0].clone(), None), (paths[1].clone(), Some((2, 1)))]);
    assert_eq!(starts.get(), 2, "a fresh helper for the rest");
}

#[test]
fn past_three_failures_the_rest_are_left_for_the_next_round() {
    let starts = std::cell::Cell::new(0);
    let never = || {
        starts.set(starts.get() + 1);
        let mut c = Command::new("sleep");
        c.arg("60");
        c
    };
    let paths: Vec<PathBuf> = (0..5).map(|i| PathBuf::from(format!("/dead/{i}.png"))).collect();
    let asked = Instant::now();
    let got = fetched(never, &paths, Duration::from_millis(50));
    assert!(asked.elapsed() < Duration::from_secs(60), "{:?}", asked.elapsed());
    assert!(got.iter().all(|(_, t)| t.is_none()));
    let asked: Vec<&PathBuf> = got.iter().map(|(p, _)| p).collect();
    assert_eq!(asked, paths.iter().take(GIVE_UP as usize).collect::<Vec<_>>());
    assert_eq!(starts.get(), GIVE_UP);
}

#[test]
fn a_helper_that_cannot_start_gives_none_for_the_whole_round() {
    let starts = std::cell::Cell::new(0);
    let missing = || {
        starts.set(starts.get() + 1);
        Command::new("/nonexistent/reprise-explorer")
    };
    let paths: Vec<PathBuf> = (0..5).map(|i| PathBuf::from(format!("/p/{i}.png"))).collect();
    let got = fetched(missing, &paths, Duration::from_secs(5));
    let gave_none: Vec<PathBuf> =
        got.into_iter().map(|(p, t)| (p, t.is_none())).filter(|x| x.1).map(|x| x.0).collect();
    assert_eq!(gave_none, paths);
    assert_eq!(starts.get(), 1, "one try");
}

#[test]
fn a_stopped_round_answers_nothing_it_did_not_ask() {
    let mut got = Vec::new();
    let stop = AtomicBool::new(true);
    let paths = [PathBuf::from("/p/a.png")];
    fetch(answering, &paths, 32, &stop, Duration::from_secs(5), |p, _| got.push(p));
    assert!(got.is_empty());
}

#[test]
fn the_answer_limit_covers_the_helpers_slowest_answer() {
    // The open and read, a thumbnailer slot wait, a fresh helper's jail probe and the jailed run.
    let reads = 2 * Duration::from_secs(3);
    let jail = 3 * reprisefs::thumbnailers::DEADLINE;
    assert!(ANSWER_WITHIN > reads + jail, "{ANSWER_WITHIN:?}");
}

#[test]
fn pictures_that_gave_none_are_asked_after_the_untried() {
    let (a, c) = (picture("/p/a.png", None), picture("/p/c.png", None));
    let mut p = Pictures::default();
    let t0 = Instant::now();
    p.land(a.clone(), 32, None, t0);
    assert_eq!(p.wanted([&a, &c], 32, t0), vec![c.clone()]);
    assert_eq!(p.wanted([&a, &c], 32, t0 + RETRY_AFTER), [c, a]);
}

#[test]
fn a_folder_icon_wears_its_picture_once_it_lands() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = std::env::temp_dir().join(format!("reprise-desk-picture-{}", std::process::id()));
    crate::desktopview::create(&mut h.state, dir.clone(), Default::default(), None);
    let picture = picture("/p/trip.png", None);
    let view = h.state.desktop.as_mut().unwrap();
    view.entries.push(crate::desktop::DesktopEntry {
        icon: "folder".into(),
        target: crate::desktop::Target::Open(dir.join("Trip")),
        path: dir.join("Trip"),
        is_dir: true,
        picture: Some(picture.clone()),
        ..crate::desktop::tests::file("Trip")
    });
    // A round already running holds off another, so nothing but the landing below lands.
    let stop = Arc::new(AtomicBool::new(false));
    view.pictures.round = Some((ICON_PX, stop.clone()));
    h.state.relayout_desktop();
    let key = |h: &crate::harness::Harness| {
        let view = h.state.desktop.as_ref().unwrap();
        view.drawn[0].as_ref().map(|k| k.picture)
    };
    assert_eq!(key(&h), Some(None), "the icon meanwhile");

    h.state.desktop_picture_landed(picture.clone(), ICON_PX, None);
    h.dispatch();
    assert_eq!(key(&h), Some(None), "none came");
    h.state.desktop_picture_landed(picture.clone(), ICON_PX, Some(Canvas::new(32, 32)));
    h.dispatch();
    let serial = key(&h).flatten().expect("the picture is worn");
    let green = Canvas::from_pixels(32, 32, vec![0xff00_ff00; 32 * 32]);
    h.state.desktop_picture_landed(picture.clone(), ICON_PX, Some(green.clone()));
    // Emptied after the first of two landings laid the icons out, so a second layout would show.
    h.state.handle.insert_idle(|state| state.desktop.as_mut().unwrap().drawn[0] = None);
    h.state.desktop_picture_landed(picture.clone(), ICON_PX, Some(green));
    h.dispatch();
    assert_eq!(key(&h), None, "one layout a turn");
    h.state.relayout_desktop();
    assert_ne!(key(&h).flatten(), Some(serial), "a new landing redraws");

    let view = h.state.desktop.as_ref().unwrap();
    let (cell, path) = (view.cells[0], view.entries[0].path.clone());
    let source = crate::dragview::DragSource::Icon {
        id: crate::desktop::IconId::File(path.clone()),
        path,
        name: "Trip".into(),
    };
    h.pointer_to(f64::from(cell.x + 40), f64::from(cell.y + 10));
    h.state.drag_arm(vec![source], crate::input::BTN_LEFT);
    h.state.drag_view_motion((f64::from(cell.x + 80), f64::from(cell.y + 10)).into());
    let image = h.state.drags.armed.as_ref().and_then(|d| d.image).expect("the drag image");
    let drawn = h.state.scene.buffer_canvas(image).unwrap();
    let greenest = |p: u32| p >> 8 & 0xff > (p & 0xff).max(p >> 16 & 0xff);
    assert!(drawn.iter().any(|&p| greenest(p)), "the picture is dragged");

    assert!(!stop.load(Ordering::Acquire));
    h.state.desktop.as_mut().unwrap().entries[0].picture = None;
    h.state.desktop_picture_landed(picture, ICON_PX, None);
    assert!(stop.load(Ordering::Acquire), "a round for a picture that no icon wears any more ends");
}
