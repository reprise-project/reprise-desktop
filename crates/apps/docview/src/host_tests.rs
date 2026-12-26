//! The viewer driven in process: documents opened and pages drawn by [`render::serve`] on the
//! spot in place of the worker and its renderer.

use super::*;
use crate::fixture;
use crate::fonts::Mapped;
use crate::render::Limits;
use crate::select::{Spot, Unit};
use menu::{row, title};
use repriseapp::{KeyInput, Mods, PointerInput, Poster};
use reprisekit::access::accesskit::{NodeId, Role, TextDirection};
use reprisekit::art::cmdglyph::CmdGlyph;
use reprisekit::controls::treeview;
use reprisekit::interface::Interface;
use reprisekit::pins::fnv;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::{EditKey, keysym};
use reprisekit::theme::FontConfig;
use reprisekit::theme::Theme;

fn test_ctx() -> Ctx {
    Ctx::new(
        Theme::default(),
        TextRenderer::load(&FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::waker(),
    )
    .with_size((560, 400))
}

fn limits(file: &[u8]) -> Limits {
    Limits { file: file.len() as u64, cpu_seconds: 60 }
}

/// The renderer's replies to opening `file` and to `jobs`, from one run of [`render::serve`].
fn serve(file: &[u8], jobs: &[Job]) -> Vec<u8> {
    let mut input = proto::hello(&Password::default()).to_vec();
    input.extend_from_slice(file);
    for j in jobs {
        let request = match *j {
            Job::Draw(a) => proto::Request::Draw(a),
            Job::Text(page) => proto::Request::Text(page),
        };
        input.extend(proto::frame(&request));
    }
    let mut out = Vec::new();
    render::serve(&mut input.as_slice(), &mut out, limits(file), Mapped::default()).unwrap();
    out
}

fn opened(file: Vec<u8>) -> Viewer {
    open_in(Viewer::new(Some("/docs/manual.pdf".into())), file)
}

fn open_in(mut v: Viewer, file: Vec<u8>) -> Viewer {
    v.load();
    let out = serve(&file, &[]);
    let doc = proto::read_opened(&mut out.as_slice())
        .unwrap()
        .map_err(|_| OpenError::Unreadable("fixture".into()));
    v.handle(Msg::Opened(doc.map(|d| (d, Arc::new(file)))));
    v
}

/// The viewer after a file that is not a PDF failed to open, nothing shown before.
fn unopened() -> Viewer {
    let mut v = Viewer::new(Some("/docs/zero.pdf".into()));
    v.load();
    v.handle(Msg::Opened(Err(OpenError::Unreadable("fixture".into()))));
    v
}

/// Draws at scale `s`, answering what each draw wanted in process, until it wants nothing more.
fn settle(v: &mut Viewer, ctx: &mut Ctx, s: i32) -> Canvas {
    v.follow_scale(MAIN, s, ctx);
    for _ in 0..8 {
        let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, s);
        ctx.at_scale(s, |ctx| v.draw(MAIN, &mut c, ctx));
        if v.wants.is_empty() {
            return c;
        }
        for m in answers(v) {
            v.handle(m);
        }
        v.go_on_seeking();
    }
    panic!("the window still wants {:?}", v.wants);
}

fn answers(v: &Viewer) -> Vec<Msg> {
    let file = v.doc.as_ref().unwrap().bytes.clone();
    let jobs = v.wants.clone();
    let out = serve(&file, &jobs);
    let mut r = out.as_slice();
    proto::read_opened(&mut r).unwrap().unwrap();
    let sizes = v.doc.as_ref().unwrap().pages.clone();
    (jobs.into_iter().zip(v.seen + 1..))
        .map(|(job, seq)| {
            let got = match job {
                Job::Draw(ask) => proto::read_picture(&mut r, &ask).unwrap().map(Got::Pixels),
                Job::Text(p) => {
                    (proto::read_glyphs(&mut r, sizes[p as usize]).unwrap()).map(Got::Glyphs)
                }
            };
            Msg::Drawn { seq, job, got: got.map_err(PageError::Failed) }
        })
        .collect()
}

/// Draws, then hands over the answers to what the draw wanted in one wake, as the worker does.
fn wake(v: &mut Viewer, ctx: &mut Ctx) -> Reply {
    let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, 1);
    v.draw(MAIN, &mut c, ctx);
    let (post, rx) = Poster::channel(repriseapp::waker());
    answers(v).into_iter().for_each(|m| post.post(m));
    v.worker = Some(Worker::answering(rx));
    v.event(MAIN, Event::Wake, ctx)
}

fn key(v: &mut Viewer, sym: u32, ctrl: bool, ctx: &mut Ctx) -> Reply {
    let mods = Mods { ctrl, ..Mods::default() };
    let ev = Event::Key(KeyInput {
        sym,
        utf8: None,
        mods,
        edit: reprisekit::textedit::key_for(sym, ctrl, false, None),
    });
    v.event(MAIN, ev, ctx)
}

fn typed(v: &mut Viewer, text: &str, ctx: &mut Ctx) {
    for ch in text.chars() {
        let ev = Event::Key(KeyInput {
            sym: u32::from(ch),
            utf8: Some(ch.to_string()),
            mods: Mods::default(),
            edit: Some(EditKey::Insert(ch.to_string())),
        });
        v.event(MAIN, ev, ctx);
    }
}

fn status(v: &mut Viewer, ctx: &Ctx) -> [String; 2] {
    v.status_texts(ctx)
}

#[test]
fn the_zoom_buttons_draw_reprise_s_glyphs_whatever_the_icon_theme() {
    use reprisekit::controls::toolbar::Item;
    let mut v = opened(fixture::pages(&[(200, 100)]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let px = reprisekit::controls::toolbar::big_icon(ctx.theme.text);
    let want = reprisekit::art::cmdglyph::canvas(CmdGlyph::ZoomIn, px, 1);
    let icon = |want_id: &str| {
        (v.tools.bar.items.iter()).find_map(|it| match it {
            Item::Button { id, icon, .. } if *id == want_id => Some(icon.clone()),
            _ => None,
        })
    };
    let zoom_in = icon("zoomin").flatten().expect("Zoom In has a picture");
    assert_eq!(zoom_in.pixels, want.pixels);
    for id in ["zoomout", "fitpage", "fitwidth", "actual"] {
        assert!(icon(id).flatten().is_some(), "{id} has a picture");
    }
}

#[test]
fn previous_and_next_draw_reprise_s_page_glyphs_and_grey_apart_from_live() {
    use reprisekit::controls::toolbar::Item;
    let mut v = opened(fixture::pages(&[(100, 600), (100, 600), (100, 600)]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let px = reprisekit::controls::toolbar::big_icon(ctx.theme.text);
    for (want_id, g) in [("previous", CmdGlyph::PageUp), ("next", CmdGlyph::PageDown)] {
        let icon = (v.tools.bar.items.iter()).find_map(|it| match it {
            Item::Button { id, icon, .. } if *id == want_id => icon.clone(),
            _ => None,
        });
        let want = reprisekit::art::cmdglyph::canvas(g, px, 1);
        assert_eq!(icon.map(|c| c.pixels), Some(want.pixels), "{want_id}");
    }
    let tinted = |c: &Canvas, r: Rect| {
        (r.y..r.bottom())
            .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let p = c.get(x, y);
                let [r, g, b] = [p >> 16 & 0xFF, p >> 8 & 0xFF, p & 0xFF];
                r.max(g).max(b) - r.min(g).min(b) > 40
            })
            .count()
    };
    let c = settle(&mut v, &mut ctx, 1);
    let b = v.chrome(&ctx).unwrap().fit.rects;
    let live_next = tinted(&c, b[3]);
    assert_eq!(tinted(&c, b[2]), 0, "a greyed Previous draws in greys");
    assert!(live_next > 20, "a live Next draws its blue arrow: {live_next}");
    v.go_to(2, &ctx);
    v.sync_menus();
    let c = settle(&mut v, &mut ctx, 1);
    assert_eq!(v.current, 2, "the last page is current");
    assert_eq!(tinted(&c, b[3]), 0, "a greyed Next draws in greys");
    assert!(tinted(&c, b[2]) > 20, "a live Previous draws its blue arrow");
}

#[test]
fn a_narrow_window_folds_the_toolbar_into_a_more_menu_and_halves_the_sidebar() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue] {
        for s in [1, 2] {
            let mut v = opened(fixture::pages(&[(612, 792); 3]));
            let mut ctx = test_ctx().with_size((300, 400));
            ctx.theme = reprisekit::interfaces::theme_for(i);
            v.toggle_side(Side::Thumbnails, &ctx);
            settle(&mut v, &mut ctx, s);
            let ch = v.chrome(&ctx).unwrap();
            let more = ch.fit.more.expect("the buttons past the room fold");
            assert!(ch.fit.rects.len() < v.tools.bar.items.len(), "{i:?}: some fold");
            assert!(ch.fit.rects.last().unwrap().right() <= more.x, "{i:?}: none under »");
            assert!(more.right() <= 300, "{i:?}: » in the window");
            let side = v.side_layout(&ctx).unwrap();
            assert!(side.header.width <= 150, "{i:?}: the sidebar takes half the window at most");
            let (x, y) = (more.x + more.width / 2, more.y + more.height / 2);
            pointer(&mut v, PointerInput::Motion { x, y }, &mut ctx);
            let c = settle(&mut v, &mut ctx, s);
            got.push((format!("{i:?}@{s}"), fnv(&c)));
            click(&mut v, (x, y), 0, &mut ctx);
            assert!(v.popup(MAIN, &ctx).is_some(), "{i:?}: » opens its menu");
            let c = settle(&mut v, &mut ctx, s);
            got.push((format!("{i:?}@{s} open"), fnv(&c)));
            v.event(
                MAIN,
                Event::Key(KeyInput {
                    sym: u32::from('a'),
                    utf8: Some("a".into()),
                    mods: Mods::default(),
                    edit: None,
                }),
                &mut ctx,
            );
            assert!(v.popup(MAIN, &ctx).is_none(), "{i:?}: a row closes the menu");
            assert_eq!(v.zoom, Zoom::Ratio(1.0), "{i:?}: Actual Size from the » menu");
        }
    }
    let file = reprisekit::crate_dir!().join("tests/pins/narrow_window.txt");
    reprisekit::pins::check_file(&file, &got);
}

#[test]
fn a_toolbar_too_narrow_for_the_page_field_hides_it_left_of_the_more_button() {
    let mut v = opened(fixture::pages(&[(612, 792); 3]));
    for i in [Interface::Classic, Interface::Blue] {
        for w in (120..=420).step_by(10) {
            let mut ctx = test_ctx().with_size((w, 400));
            ctx.theme = reprisekit::interfaces::theme_for(i);
            settle(&mut v, &mut ctx, 1);
            let ch = v.chrome(&ctx).unwrap();
            if let (Some(more), Some((_, count))) = (ch.fit.more, ch.field) {
                assert!(
                    count.right() <= more.x,
                    "{i:?} at {w} px: the page count ends left of the »"
                );
            }
            assert_eq!(v.page_field(&ctx), ch.field, "{i:?} at {w} px");
        }
        let mut ctx = test_ctx().with_size((180, 400));
        ctx.theme = reprisekit::interfaces::theme_for(i);
        settle(&mut v, &mut ctx, 1);
        assert!(
            v.chrome(&ctx).unwrap().field.is_none(),
            "{i:?}: at 180 px the » takes the page field's room"
        );
    }
}

#[test]
fn the_more_menu_greys_and_checks_its_rows_as_the_menu_bar_does() {
    let mut v = opened(fixture::pages(&[(612, 792); 3]));
    let mut ctx = test_ctx();
    v.toggle_side(Side::Thumbnails, &ctx);
    settle(&mut v, &mut ctx, 1);
    let rows: Vec<_> = (v.more_rows(&reprisekit::controls::toolbar::Fit::default()).into_iter())
        .map(|(item, act)| match item {
            MenuItem::Entry { enabled, checked, .. } => (enabled, checked, act.is_some()),
            _ => panic!("a separator in the » menu"),
        })
        .collect();
    assert_eq!(rows.len(), 10, "every button folds into the » menu");
    assert_eq!(rows[0], (true, true, true), "Thumbnails is checked while its pane is open");
    assert_eq!(
        rows[1],
        (false, false, false),
        "Previous Page is greyed on the first page and runs nothing"
    );
    assert_eq!(rows[2], (true, false, true), "Next Page runs");
}

#[test]
fn the_main_window_is_pinned_per_interface_and_scale() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for s in [1, 2] {
            let mut v = opened(fixture::pages(&[(200, 100), (100, 300), (200, 100)]));
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(i);
            v.toggle_side(Side::Thumbnails, &ctx);
            let c = settle(&mut v, &mut ctx, s);
            got.push((format!("{i:?}@{s}"), fnv(&c)));
            v.last_find.text = "ge 2".into();
            v.find_next(false);
            let c = settle(&mut v, &mut ctx, s);
            got.push((format!("{i:?}@{s} found"), fnv(&c)));
            v.toggle_side(Side::Bookmarks, &ctx);
            v.doc.as_mut().unwrap().outline = vec![
                Entry { depth: 0, title: "Cover".into(), page: Some(0) },
                Entry { depth: 1, title: "Back".into(), page: Some(2) },
            ];
            v.outline = sidebar::outline_tree(&v.doc.as_ref().unwrap().outline);
            v.cache.clear();
            let scale = v.frame(&ctx).unwrap().scale as f32;
            v.failed.insert(drawing(1, scale));
            let c = settle(&mut v, &mut ctx, s);
            got.push((format!("{i:?}@{s} bookmarks"), fnv(&c)));
            v.last_find.text = "page".into();
            v.find_next(false);
            let c = settle(&mut v, &mut ctx, s);
            got.push((format!("{i:?}@{s} hits"), fnv(&c)));
            let mut v = unopened();
            let c = settle(&mut v, &mut ctx, s);
            got.push((format!("{i:?}@{s} unreadable"), fnv(&c)));
        }
    }
    let file = reprisekit::crate_dir!().join("tests/pins/main_window.txt");
    reprisekit::pins::check_file(&file, &got);
}

#[test]
fn find_next_picks_each_match_down_the_pages_round_to_the_first_then_says_none_is_there() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    key(&mut v, keysym::F3, false, &mut ctx);
    assert!(v.find.is_some(), "F3 with nothing to find opens Find");
    v.find = None;
    v.last_find.text = "PAGE".into();
    let mut picked = Vec::new();
    for _ in 0..4 {
        key(&mut v, keysym::F3, false, &mut ctx);
        let waited = v.seek.is_some();
        settle(&mut v, &mut ctx, 1);
        picked.push((v.picked(), v.current, waited));
    }
    let at = |p: u32| Some(((p, 0), (p, 4)));
    assert_eq!(picked[0].0, at(0));
    assert_eq!(picked[1].0, at(1));
    assert_eq!((picked[2].0, picked[2].1), (at(2), 2), "the match on page 3 scrolled to");
    assert!(picked[0].2, "the first search waited for the page's text");
    assert!(!picked[3].2, "page 1's text is kept");
    assert_eq!(picked[3].0, at(0), "round to the first");
    v.last_find.up = true;
    key(&mut v, keysym::F3, false, &mut ctx);
    assert_eq!(v.picked(), at(2), "up from the first goes round to the last");
    v.last_find = Query { text: "page".into(), match_case: true, up: false };
    key(&mut v, keysym::F3, false, &mut ctx);
    assert!(v.error.is_shown(), "no lower-case match says so");
    assert_eq!(v.picked(), at(2), "and leaves the selection");
}

#[test]
fn shift_f3_goes_back_to_the_match_before_also_from_find() {
    let mut ctx = test_ctx();
    for win in [MAIN, FIND] {
        let mut v = opened(fixture::pages(&[(200, 100); 3]));
        settle(&mut v, &mut ctx, 1);
        v.last_find.text = "page".into();
        v.open_find();
        let mut pages = Vec::new();
        for shift in [false, false, true, true] {
            let mods = held(false, shift, false);
            v.event(win, Event::Key(KeyInput::pressed(keysym::F3, None, mods)), &mut ctx);
            settle(&mut v, &mut ctx, 1);
            pages.push(v.picked().map(|(from, _)| from.0));
        }
        assert_eq!(pages, [Some(0), Some(1), Some(0), Some(2)], "{win:?}");
    }
}

#[test]
fn find_lights_every_hit_in_view_but_the_current_one_until_the_pick_changes() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    ctx.size = (560, 1000);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.shown, 0..3);
    v.last_find.text = "PAGE".into();
    key(&mut v, keysym::F3, false, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    let lit = |v: &Viewer| -> Vec<usize> { (0..3).map(|p| v.hit_boxes(p).len()).collect() };
    assert_eq!(v.picked(), Some(((0, 0), (0, 4))));
    assert_eq!(lit(&v), [0, 1, 1], "the hits in view but the current one");
    key(&mut v, keysym::F3, false, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(lit(&v), [1, 0, 1], "the last hit is lit once the next is current");
    key(&mut v, 0x61, true, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(lit(&v), [0, 0, 0], "another pick puts them out");
}

#[test]
fn a_match_under_the_find_dialogs_corner_scrolls_clear_of_it() {
    let mut v = opened(fixture::pages(&[(200, 100); 6]));
    let mut ctx = test_ctx();
    ctx.size = (420, 400);
    settle(&mut v, &mut ctx, 1);
    v.go_to(2, &ctx);
    v.open_find();
    v.last_find.text = "Page 3".into();
    ctx.output_size = Some((1920, 1080));
    assert_eq!(v.find_cover(&ctx), None, "room beside the viewer wherever it sits");
    ctx.maximized = true;
    let cover = v.find_cover(&ctx).unwrap();
    let under = |v: &mut Viewer, ctx: &Ctx| {
        let (x, y) = on_page(v, ctx, 2, (40.0, 42.0));
        cover.contains(x, y)
    };
    settle(&mut v, &mut ctx, 1);
    assert!(under(&mut v, &ctx), "the match's top starts under the corner");
    v.find_next(false);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.picked().map(|(a, _)| a.0), Some(2));
    assert!(!under(&mut v, &ctx), "and is scrolled clear of it");
    let (_, y) = on_page(&mut v, &ctx, 2, (40.0, 42.0));
    assert!(y >= cover.bottom(), "{y} under {cover:?}");
}

#[test]
fn a_match_scrolls_clear_of_the_find_dialog_where_the_compositor_reports_it() {
    let mut v = opened(fixture::pages(&[(200, 100); 6]));
    let mut ctx = test_ctx();
    ctx.size = (420, 400);
    ctx.output_size = Some((1920, 1080));
    settle(&mut v, &mut ctx, 1);
    v.go_to(2, &ctx);
    v.open_find();
    v.last_find.text = "Page 3".into();
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.find_cover(&ctx), None, "the guess: beside the viewer");
    let (_, y) = on_page(&mut v, &ctx, 2, (40.0, 42.0));
    let dialog = Rect::new(0, y - 10, 380, 100);
    ctx.tool_frames = vec![(FIND, dialog)];
    assert_eq!(v.find_cover(&ctx), Some(dialog), "dragged over the pages");
    v.find_next(false);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.picked().map(|(a, _)| a.0), Some(2));
    let (_, y) = on_page(&mut v, &ctx, 2, (40.0, 42.0));
    assert!(y >= dialog.bottom(), "{y} under {dialog:?}");
    ctx.tool_frames = vec![(FIND, Rect::new(420, 0, 300, 100))];
    assert_eq!(v.find_cover(&ctx), None, "dragged beside the viewer");
}

#[test]
fn a_viewer_too_wide_for_room_beside_it_wherever_it_sits_takes_the_find_dialog_to_its_corner() {
    let mut v = opened(fixture::pages(&[(200, 100); 6]));
    let mut ctx = test_ctx();
    ctx.size = (1300, 900);
    settle(&mut v, &mut ctx, 1);
    v.open_find();
    ctx.maximized = true;
    let corner = v.find_cover(&ctx).unwrap();
    assert_eq!(corner.right(), 1300, "{corner:?}");
    ctx.maximized = false;
    ctx.output_size = Some((1920, 1080));
    assert_eq!(
        v.find_cover(&ctx),
        Some(corner),
        "centred on 1920 px, a viewer 1300 px wide leaves too little room on either side"
    );
    ctx.output_size = None;
    assert_eq!(v.find_cover(&ctx), Some(corner), "no output known");
}

#[test]
fn a_find_that_misses_keeps_the_text_it_read_within_the_budget() {
    let mut v = opened(fixture::pages(&[(200, 100); 12]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    v.texts = Texts::new(2000);
    v.last_find.text = "missing".into();
    key(&mut v, keysym::F3, false, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert!(v.error.is_shown(), "every page searched");
    assert!(v.texts.bytes() <= 2000, "{}", v.texts.bytes());
    let held = (0..12).filter(|&p| v.texts.contains(p)).count();
    assert!(held < 12, "pages searched before are dropped");
}

#[test]
fn closing_find_stops_its_search() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    v.open_find();
    v.last_find.text = "missing".into();
    v.find_next(false);
    assert_eq!(status(&mut v, &ctx)[0], tr!("searching", page = 1, count = 3));
    v.event(FIND, Event::CloseRequest, &mut ctx);
    assert!(v.find.is_none() && v.seek.is_none());
    settle(&mut v, &mut ctx, 1);
    assert!(!v.error.is_shown(), "no late answer");
    v.find_next(false);
    key(&mut v, keysym::ESCAPE, false, &mut ctx);
    assert_eq!(status(&mut v, &ctx)[0], "Page 1 of 3", "Escape stops it too");
}

/// Upright point `(x, y)` of page `i`, where the page shows in the window.
fn on_page(v: &mut Viewer, ctx: &Ctx, i: usize, (x, y): (f64, f64)) -> (i32, i32) {
    let size = v.upright(i as u32);
    let f = v.frame(ctx).unwrap();
    let r = f.page(i);
    let (x, y) = f.turn.point(size, (x as f32, y as f32));
    let at = |v: f32| (f64::from(v) * f.scale) as i32;
    (r.x + at(x), r.y + at(y))
}

fn pointer(v: &mut Viewer, p: PointerInput, ctx: &mut Ctx) -> Reply {
    v.event(MAIN, Event::Pointer(p), ctx)
}

#[test]
fn a_drag_over_a_page_picks_its_text_and_ctrl_c_copies_it() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    let before = settle(&mut v, &mut ctx, 1);
    // "Page 1" is set from 30 pt in, its baseline 60 pt down.
    let (x0, y) = on_page(&mut v, &ctx, 0, (20.0, 50.0));
    let (x1, _) = on_page(&mut v, &ctx, 0, (56.0, 50.0));
    let mods = Mods::default();
    let press = PointerInput::Press { x: x0, y, button: repriseapp::BTN_LEFT, time: 0, mods };
    pointer(&mut v, press, &mut ctx);
    pointer(&mut v, PointerInput::Motion { x: x1, y }, &mut ctx);
    let release = PointerInput::Release { x: x1, y, button: repriseapp::BTN_LEFT, mods };
    pointer(&mut v, release, &mut ctx);
    assert_eq!(v.pages.top, 0, "a drag on a page does not pan it");
    let lit = settle(&mut v, &mut ctx, 1);
    assert_ne!(fnv(&lit), fnv(&before), "the picked text draws");
    assert!(v.row_live(title::EDIT, row::COPY));
    assert_eq!(key(&mut v, 0x63, true, &mut ctx).copy.as_deref(), Some("Pa"));
    let shift = Mods { shift: true, ..mods };
    let (x2, _) = on_page(&mut v, &ctx, 0, (190.0, 50.0));
    let extend =
        PointerInput::Press { x: x2, y, button: repriseapp::BTN_LEFT, time: 1, mods: shift };
    pointer(&mut v, extend, &mut ctx);
    assert_eq!(
        key(&mut v, 0x63, true, &mut ctx).copy.as_deref(),
        Some("Page 1"),
        "Shift+click moves the end"
    );
    let ground = on_page(&mut v, &ctx, 0, (-2.0, 50.0));
    let press = PointerInput::Press { x: ground.0, y, button: repriseapp::BTN_LEFT, time: 2, mods };
    pointer(&mut v, press, &mut ctx);
    assert!(v.selection.is_none(), "a press beside the pages drops the selection");
    assert!(!v.row_live(title::EDIT, row::COPY));
}

#[test]
fn a_right_press_opens_a_menu_over_the_picked_text_and_full_screen_has_its_own() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let mods = Mods::default();
    let (x, y) = on_page(&mut v, &ctx, 0, (20.0, 50.0));
    let (x1, _) = on_page(&mut v, &ctx, 0, (56.0, 50.0));
    let press = |x, button| PointerInput::Press { x, y, button, time: 0, mods };
    pointer(&mut v, press(x, repriseapp::BTN_LEFT), &mut ctx);
    pointer(&mut v, PointerInput::Motion { x: x1, y }, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    pointer(&mut v, press(x1 + 40, repriseapp::BTN_RIGHT), &mut ctx);
    assert!(v.popup(MAIN, &ctx).is_some());
    let mut tree = Tree::window("T", ctx.size);
    v.access(MAIN, &mut tree, &ctx);
    assert_eq!(tree.get(tree.focus()).map(|n| n.role()), Some(Role::Menu));
    pointer(&mut v, PointerInput::Motion { x: x1 + 40, y }, &mut ctx);
    let letter =
        |c: char| Event::Key(KeyInput { sym: c.into(), utf8: Some(c.into()), mods, edit: None });
    let copied = v.event(MAIN, letter('c'), &mut ctx);
    assert_eq!(copied.copy.as_deref(), Some("Pa"), "a press beside the pick keeps it");
    assert!(v.popup(MAIN, &ctx).is_none());

    v.full_screen(true);
    key(&mut v, keysym::MENU, false, &mut ctx);
    assert!(v.popup(MAIN, &ctx).is_some(), "the Menu key");
    key(&mut v, keysym::ESCAPE, false, &mut ctx);
    assert!(v.full, "Escape closes the menu alone");
    pointer(&mut v, press(x, repriseapp::BTN_RIGHT), &mut ctx);
    v.event(MAIN, letter('u'), &mut ctx);
    assert_eq!((v.full, v.current), (false, 0));
}

/// Waits for the copy's write and hands its wake over.
fn copy_lands(v: &mut Viewer, ctx: &mut Ctx) {
    reprisebus::testbus::until("the copy lands", || {
        v.event(MAIN, Event::Wake, ctx);
        v.saving.is_none()
    });
}

#[test]
fn save_a_copy_writes_the_files_bytes_and_asks_before_it_replaces_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = fixture::pages(&[(200, 100)]);
    let mut v = opened(file.clone());
    let mut ctx = test_ctx();
    let copy = dir.path().join("kept.pdf");
    v.command(title::FILE, row::SAVE_COPY, &ctx);
    v.copy_picked(dir.path().join("kept"));
    v.event(MAIN, Event::Focus(true), &mut ctx);
    assert!(v.holds_log_off.lock().unwrap().is_some());
    copy_lands(&mut v, &mut ctx);
    assert!(v.holds_log_off.lock().unwrap().is_none());
    assert!(v.open.is_none());
    assert!(std::fs::read(&copy).unwrap() == file);
    assert_eq!(v.path.as_deref(), Some(Path::new("/docs/manual.pdf")));

    std::fs::write(&copy, "mine").unwrap();
    for (button, held) in [(1, &b"mine"[..]), (0, &file)] {
        v.command(title::FILE, row::SAVE_COPY, &ctx);
        v.copy_picked(copy.clone());
        assert!(v.saving.is_none(), "asked first");
        let (asked, _) = v.replace.up().unwrap();
        assert!(asked.fields.text.contains("already exists"));
        let win = v.replace.win().unwrap();
        if button == 0 {
            press_in(&mut v, win, keysym::TAB, &mut ctx);
        }
        press_in(&mut v, win, keysym::RETURN, &mut ctx);
        copy_lands(&mut v, &mut ctx);
        assert!(std::fs::read(&copy).unwrap() == held, "button {button}");
    }

    v.command(title::FILE, row::SAVE_COPY, &ctx);
    v.copy_picked(dir.path().join("gone/kept.pdf"));
    copy_lands(&mut v, &mut ctx);
    assert!(v.open.is_some() && v.error.win().is_some());
}

#[test]
fn save_a_copy_waits_for_a_document_that_is_opening() {
    let mut v = opened(fixture::pages(&[(200, 100)]));
    let mut ctx = test_ctx();
    v.show(PathBuf::from("/docs/other.pdf"));
    v.event(MAIN, Event::Focus(true), &mut ctx);
    v.command(title::FILE, row::SAVE_COPY, &ctx);
    assert!(v.open.is_none());
}

#[test]
fn select_all_copies_every_page_once_their_text_is_read() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    key(&mut v, 0x61, true, &mut ctx);
    let waiting = key(&mut v, 0x63, true, &mut ctx);
    assert_eq!(waiting.copy, None, "the last page is not read yet");
    assert!(waiting.redraw, "the draw asks for the pages");
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.copied().copy.as_deref(), Some("Page 1\nPage 2\nPage 3"));
    assert_eq!(v.copied().copy, None, "copied once");
}

#[test]
fn a_waiting_copy_is_dropped_when_the_selection_changes_or_find_runs() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    key(&mut v, 0x61, true, &mut ctx);
    key(&mut v, 0x63, true, &mut ctx);
    let (x, y) = on_page(&mut v, &ctx, 0, (20.0, 50.0));
    let press =
        PointerInput::Press { x, y, button: repriseapp::BTN_LEFT, time: 0, mods: Mods::default() };
    pointer(&mut v, press, &mut ctx);
    assert_eq!(wake(&mut v, &mut ctx).copy, None, "a drag drops the copy");
    key(&mut v, 0x61, true, &mut ctx);
    key(&mut v, 0x63, true, &mut ctx);
    v.last_find.text = "Page".into();
    key(&mut v, keysym::F3, false, &mut ctx);
    assert_eq!(wake(&mut v, &mut ctx).copy, None, "so does Find");
}

#[test]
fn a_copy_and_a_find_that_end_in_one_wake_both_answer() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    v.last_find.text = "missing".into();
    key(&mut v, 0x61, true, &mut ctx);
    key(&mut v, keysym::F3, false, &mut ctx);
    key(&mut v, 0x63, true, &mut ctx);
    let r = wake(&mut v, &mut ctx);
    assert_eq!(r.copy.as_deref(), Some("Page 1\nPage 2\nPage 3"));
    assert!(v.error.is_shown() && r.redraw_all, "the miss is said");
}

#[test]
fn a_copy_leaves_out_a_page_that_could_not_be_read_and_says_so() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    key(&mut v, 0x61, true, &mut ctx);
    v.handle(Msg::Drawn {
        seq: v.seen + 1,
        job: Job::Text(2),
        got: Err(PageError::Lost("crashed".into())),
    });
    key(&mut v, 0x63, true, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.copied().copy.as_deref(), Some("Page 1\nPage 2"));
    assert!(v.error.is_shown());
}

#[test]
fn a_find_miss_names_the_pages_it_could_not_read_after_reading_each_once_more() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let lose = |v: &mut Viewer| {
        v.handle(Msg::Drawn {
            seq: v.seen + 1,
            job: Job::Text(1),
            got: Err(PageError::Lost("crashed".into())),
        })
    };
    lose(&mut v);
    v.last_find.text = "nowhere".into();
    key(&mut v, keysym::F3, false, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert!(v.texts.get(1).is_some_and(|t| !t.lost), "the page read again");
    let said = |v: &Viewer| v.error.shown().map(|b| b.fields.text.clone());
    assert_eq!(said(&v), Some(reprisekit::kit_tr!("find-not-found", text = "nowhere")));
    v.error.close();
    lose(&mut v);
    key(&mut v, keysym::F3, false, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert!(v.texts.get(1).is_some_and(|t| t.lost), "read again only once");
    assert_eq!(said(&v), Some(tr!("find-not-found-lost", text = "nowhere", count = 1)));
}

#[test]
fn the_pages_node_holds_their_read_text_and_the_selection() {
    let mut v = opened(fixture::pages(&[(200, 100); 2]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    key(&mut v, u32::from(b'0'), true, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    v.select(Some(Selection {
        anchor: Spot::Caret { page: 0, at: 1 },
        head: Spot::Caret { page: 1, at: 3 },
        unit: Unit::Caret,
    }));
    settle(&mut v, &mut ctx, 1);
    let mut tree = Tree::window("T", ctx.size);
    v.access(MAIN, &mut tree, &ctx);
    let doc = tree.find(Role::Document, "manual.pdf").unwrap();
    let runs: Vec<(NodeId, String)> = (0..2usize)
        .flat_map(|i| tree.get(Tree::id_of(doc, i)).unwrap().children().to_vec())
        .map(|id| (id, tree.get(id).unwrap().value().unwrap().to_string()))
        .collect();
    let texts: Vec<&str> = runs.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(texts, ["Page 1\n", "Page 2\n"], "a run per line under its page");
    let sel = tree.get(doc).unwrap().text_selection().unwrap();
    assert_eq!((sel.anchor.node, sel.anchor.character_index), (runs[0].0, 1));
    assert_eq!((sel.focus.node, sel.focus.character_index), (runs[1].0, 3));
    let page = tree.get(Tree::id_of(doc, 0usize)).unwrap();
    assert_eq!(page.role(), Role::Group, "a page holding text");
    let run = tree.get(runs[0].0).unwrap();
    let (at, wide) = (run.character_positions().unwrap(), run.character_widths().unwrap());
    let right = run.bounds().unwrap().width() as f32;
    for k in 0..6 {
        assert!(wide[k] > 0.0, "character {k} has a width");
        assert!(
            (at[k] + wide[k] - at.get(k + 1).copied().unwrap_or(right)).abs() < 1.0,
            "character {k} ends where the next starts: {at:?} {wide:?}"
        );
    }
    assert!(at[0] >= 0.0 && at[5] + wide[5] <= right + 1.0);
}

/// For each of the first line's six characters, its place down the run as the reader gets it
/// (top in the window, length), and the rect the page draws it in.
fn turned_places(rotate: usize) -> Vec<((f32, f32), Rect)> {
    let mut v = opened(fixture::pages(&[(200, 100)]));
    let mut ctx = test_ctx();
    ctx.reader = true;
    settle(&mut v, &mut ctx, 1);
    v.command(title::VIEW, rotate, &ctx);
    v.command(title::VIEW, row::FIT_PAGE, &ctx);
    settle(&mut v, &mut ctx, 1);
    let mut tree = Tree::window("T", ctx.size);
    v.access(MAIN, &mut tree, &ctx);
    let doc = tree.find(Role::Document, "manual.pdf").unwrap();
    let id = tree.get(Tree::id_of(doc, 0usize)).unwrap().children()[0];
    let run = tree.get(id).unwrap();
    assert_eq!(run.value(), Some("Page 1\n"));
    assert_eq!(run.text_direction(), Some(TextDirection::TopToBottom));
    let b = run.bounds().unwrap();
    assert!(b.height() > b.width(), "the line stands on the page: {b:?}");
    let (at, wide) = (run.character_positions().unwrap(), run.character_widths().unwrap());
    let f = v.frame(&ctx).unwrap();
    let t = v.texts.get(0).unwrap();
    (0..6)
        .map(|k| {
            assert!(
                at[k] >= 0.0 && at[k] + wide[k] <= b.height() as f32 + 1.0,
                "character {k} lies inside its run: {at:?} {wide:?} {b:?}"
            );
            let drawn = f.on_page(0, v.upright(0), t.byte_box(k, false));
            ((at[k] + b.y0 as f32, wide[k]), drawn)
        })
        .collect()
}

fn assert_places_drawn(places: &[((f32, f32), Rect)]) {
    for (k, &((y, h), drawn)) in places.iter().enumerate() {
        assert!(
            (y - drawn.y as f32).abs() <= 1.0 && (h - drawn.height as f32).abs() <= 1.0,
            "character {k} at {y} {h}, drawn at {drawn:?}"
        );
    }
}

#[test]
fn a_reader_gets_each_character_where_a_page_turned_right_draws_it() {
    let places = turned_places(row::ROTATE_RIGHT);
    assert_places_drawn(&places);
    assert!(places[1].0.0 > places[0].0.0, "the line reads down");
}

#[test]
fn a_reader_gets_each_character_where_a_page_turned_left_draws_it() {
    let places = turned_places(row::ROTATE_LEFT);
    assert_places_drawn(&places);
    assert!(places[1].0.0 < places[0].0.0, "the line reads up");
}

#[test]
fn the_text_in_view_reaches_the_access_tree_up_to_its_cap() {
    let mut v = opened(fixture::pages(&[(200, 100)]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let glyphs = (0..3000)
        .map(|k| proto::Glyph {
            text: "x".into(),
            rect: [10.0, k as f32 * 0.03, 12.0, k as f32 * 0.03 + 0.02],
            vertical: false,
        })
        .collect();
    v.texts.insert(0, text::PageText::new(glyphs), &[]);
    let mut tree = Tree::window("T", ctx.size);
    v.access(MAIN, &mut tree, &ctx);
    let doc = tree.find(Role::Document, "manual.pdf").unwrap();
    let runs = tree.get(Tree::id_of(doc, 0usize)).unwrap().children().len();
    assert_eq!(runs, select::ACCESS_RUNS, "a run per line in view, up to the cap");
}

#[test]
fn a_reader_gets_the_text_of_the_pages_scrolled_into_view_without_a_selection() {
    let mut v = opened(fixture::pages(&[(200, 100); 12]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let first = v.shown.clone();
    assert!(first.clone().all(|p| !v.texts.contains(p)), "no text read without a reader");
    ctx.reader = true;
    settle(&mut v, &mut ctx, 1);
    assert!(first.clone().all(|p| v.texts.contains(p)));
    key(&mut v, keysym::END, false, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert!(v.shown.contains(&11), "{:?}", v.shown);
    assert!(
        (first.end..v.shown.start).all(|p| !v.texts.contains(p)),
        "pages scrolled past stay unread"
    );
    let mut tree = Tree::window("T", ctx.size);
    v.access(MAIN, &mut tree, &ctx);
    let doc = tree.find(Role::Document, "manual.pdf").unwrap();
    let page = tree.get(Tree::id_of(doc, 11usize)).unwrap();
    let run = tree.get(page.children()[0]).unwrap();
    assert_eq!(run.value(), Some("Page 12\n"));
    ctx.reader = false;
    key(&mut v, keysym::PAGE_UP, false, &mut ctx);
    key(&mut v, keysym::PAGE_UP, false, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert!(
        v.shown.clone().any(|p| !v.texts.contains(p)),
        "once the reader leaves, pages scrolled into view stay unread: {:?}",
        v.shown
    );
}

#[test]
fn a_reader_reads_no_more_pages_in_view_than_the_access_tree_holds() {
    let mut v = opened(fixture::pages(&[(600, 10); 60]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let shown = v.shown.clone();
    assert!(shown.len() > 2, "{shown:?}");
    let glyphs = (0..select::ACCESS_CHARS)
        .map(|k| proto::Glyph {
            text: "x".into(),
            rect: [k as f32 * 0.03, 1.0, k as f32 * 0.03 + 0.02, 2.0],
            vertical: false,
        })
        .collect();
    v.texts.insert(shown.start, text::PageText::new(glyphs), &[]);
    v.reader = true;
    assert_eq!(v.text_pages(), [shown.start]);
}

#[test]
fn a_reader_reads_the_page_below_a_full_page_scrolled_mostly_away() {
    let mut v = opened(fixture::pages(&[(200, 400); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let f = v.frame(&ctx).unwrap();
    v.pages.top = f.col.rects[1].y - 20;
    v.pages.pan(0, 0, &f.lay);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.shown.start, 0, "{:?}", v.shown);
    // 160 lines of 103 glyphs fill the first page, past the access tree's characters.
    let glyphs = (0..160 * 103)
        .map(|k| {
            let (x, y) = ((k % 103) as f32 * 1.6, (k / 103) as f32 * 2.5);
            proto::Glyph { text: "x".into(), rect: [x, y, x + 1.5, y + 2.0], vertical: false }
        })
        .collect();
    v.texts.insert(0, text::PageText::new(glyphs), &[]);
    v.reader = true;
    assert_eq!(v.text_pages()[..2], [0, 1], "the lines in view leave room for page 2");
}

#[test]
fn the_access_trees_run_cap_counts_a_run_per_way_a_line_reads() {
    let mut v = opened(fixture::pages(&[(200, 100)]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    // Each line two Hebrew letters drawn leftwards, then "12" left of them: two runs.
    let g = |c: char, x: f32, y: f32| proto::Glyph {
        text: c.to_string(),
        rect: [x, y, x + 0.02, y + 0.02],
        vertical: false,
    };
    let glyphs = (0..2000)
        .flat_map(|k| {
            let y = k as f32 * 0.03;
            [g('\u{5e9}', 0.10, y), g('\u{5dc}', 0.08, y), g('1', 0.02, y), g('2', 0.04, y)]
        })
        .collect();
    v.texts.insert(0, text::PageText::new(glyphs), &[]);
    let mut tree = Tree::window("T", ctx.size);
    v.access(MAIN, &mut tree, &ctx);
    let doc = tree.find(Role::Document, "manual.pdf").unwrap();
    let page = tree.get(Tree::id_of(doc, 0usize)).unwrap();
    let runs = page.children();
    let value = |k: usize| tree.get(runs[k]).unwrap().value().unwrap().to_string();
    assert_eq!(value(0) + &value(1), "\u{5e9}\u{5dc} 12\n", "the first line in two runs");
    assert_eq!(runs.len(), select::ACCESS_RUNS);
}

#[test]
fn an_empty_pick_leaves_the_clipboard_alone() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let (x, y) = on_page(&mut v, &ctx, 0, (20.0, 50.0));
    let press =
        PointerInput::Press { x, y, button: repriseapp::BTN_LEFT, time: 0, mods: Mods::default() };
    pointer(&mut v, press, &mut ctx);
    pointer(&mut v, PointerInput::Motion { x: x + 2, y }, &mut ctx);
    assert!(v.row_live(title::EDIT, row::COPY), "live while the page's text is not read");
    settle(&mut v, &mut ctx, 1);
    assert_eq!(key(&mut v, 0x63, true, &mut ctx).copy, None);
    assert!(!v.row_live(title::EDIT, row::COPY), "greyed once the pick is known to hold nothing");
}

#[test]
fn f3_that_only_opens_find_keeps_a_waiting_copy() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    key(&mut v, 0x61, true, &mut ctx);
    key(&mut v, 0x63, true, &mut ctx);
    key(&mut v, keysym::F3, false, &mut ctx);
    assert!(v.find.is_some());
    assert_eq!(status(&mut v, &ctx)[0], tr!("copying", page = 1, count = 3));
    assert_eq!(wake(&mut v, &mut ctx).copy.as_deref(), Some("Page 1\nPage 2\nPage 3"));
}

#[test]
fn a_cut_copy_also_names_the_pages_it_left_out() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    v.copy_bytes = 4;
    key(&mut v, 0x61, true, &mut ctx);
    v.handle(Msg::Drawn {
        seq: v.seen + 1,
        job: Job::Text(0),
        got: Err(PageError::Lost("crashed".into())),
    });
    key(&mut v, 0x63, true, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert!(v.copied().copy.is_some_and(|t| t.len() <= 4), "cut");
    let said = &v.error.shown().unwrap().fields.text;
    assert!(said.starts_with(&tr!("copy-cut", size = 0)), "{said}");
    assert!(said.ends_with(&tr!("copy-lost", count = 1)), "{said}");
}

#[test]
fn a_selection_over_many_pages_in_view_reads_their_text_within_the_budget() {
    let mut v = opened(fixture::pages(&[(600, 10); 60]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let shown = v.shown.clone();
    assert!(shown.len() > 10, "{shown:?}");
    key(&mut v, 0x61, true, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    let one = v.texts.bytes_of(shown.start + 1);
    v.texts = Texts::new(3 * one);
    settle(&mut v, &mut ctx, 1);
    let held = shown.clone().filter(|&p| v.texts.contains(p)).count();
    assert!(held < shown.len(), "{held} of {shown:?}");
    assert!(v.texts.bytes() <= 7 * one, "{}", v.texts.bytes());
}

#[test]
fn a_drag_held_past_the_view_keeps_scrolling_on_ticks() {
    let mut v = opened(fixture::pages(&[(200, 100); 12]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let (x, y) = on_page(&mut v, &ctx, 0, (20.0, 50.0));
    let press =
        PointerInput::Press { x, y, button: repriseapp::BTN_LEFT, time: 0, mods: Mods::default() };
    pointer(&mut v, press, &mut ctx);
    let below = v.frame(&ctx).unwrap().lay.view.bottom() + 10;
    let r = pointer(&mut v, PointerInput::Motion { x, y: below }, &mut ctx);
    assert!(r.tick, "past the edge asks for ticks");
    let mut tops = vec![v.pages.top];
    for _ in 0..2 {
        assert!(v.event(MAIN, Event::Tick, &mut ctx).tick);
        tops.push(v.pages.top);
    }
    assert_eq!(tops, [0, 10, 20], "the pointer held still");
    let r = pointer(&mut v, PointerInput::Motion { x, y: below + 20 }, &mut ctx);
    assert!(r.tick);
    v.event(MAIN, Event::Tick, &mut ctx);
    assert_eq!(v.pages.top, 50, "farther out, faster");
    let release =
        PointerInput::Release { x, y: below, button: repriseapp::BTN_LEFT, mods: Mods::default() };
    pointer(&mut v, release, &mut ctx);
    v.event(MAIN, Event::Tick, &mut ctx);
    assert_eq!(v.pages.top, 50, "the release stops it");
}

/// A left press and release at `(x, y)`, the press at event time `time` ms.
fn click(v: &mut Viewer, (x, y): (i32, i32), time: u32, ctx: &mut Ctx) -> Reply {
    let (button, mods) = (repriseapp::BTN_LEFT, Mods::default());
    let press = PointerInput::Press { x, y, button, time, mods };
    pointer(v, press, ctx);
    pointer(v, PointerInput::Release { x, y, button, mods }, ctx)
}

fn shift_key(v: &mut Viewer, sym: u32, ctrl: bool, ctx: &mut Ctx) -> Reply {
    let mods = Mods { ctrl, shift: true, ..Mods::default() };
    let ev = Event::Key(KeyInput {
        sym,
        utf8: None,
        mods,
        edit: reprisekit::textedit::key_for(sym, ctrl, true, None),
    });
    v.event(MAIN, ev, ctx)
}

#[test]
fn a_double_click_picks_the_word_under_it_and_a_triple_click_its_line() {
    let content = "BT /F1 24 Tf 30 700 Td (one two three) Tj 0 -40 Td (four five) Tj ET";
    let mut v = opened(fixture::drawing(content));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let two = on_page(&mut v, &ctx, 0, (90.0, 85.0));
    click(&mut v, two, 1000, &mut ctx);
    click(&mut v, two, 1200, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(key(&mut v, 0x63, true, &mut ctx).copy.as_deref(), Some("two"));
    click(&mut v, two, 1400, &mut ctx);
    assert_eq!(key(&mut v, 0x63, true, &mut ctx).copy.as_deref(), Some("one two three"));
    click(&mut v, two, 1600, &mut ctx);
    assert!(v.picks_nothing(), "a fourth click starts over");
}

#[test]
fn shift_and_the_arrows_move_the_selections_end_from_page_to_page() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let page = on_page(&mut v, &ctx, 0, (40.0, 50.0));
    click(&mut v, page, 1000, &mut ctx);
    click(&mut v, page, 1200, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    let steps = [
        (keysym::RIGHT, false, "Page 1"),
        (keysym::RIGHT, false, "Page 1"),
        (keysym::RIGHT, true, "Page 1\nPage"),
        (keysym::DOWN, false, "Page 1\nPage 2\nPage"),
        (keysym::UP, false, "Page 1\nPage"),
    ];
    for (sym, ctrl, picked) in steps {
        let top = v.pages.top;
        shift_key(&mut v, sym, ctrl, &mut ctx);
        if sym == keysym::DOWN {
            assert_eq!(v.pages.top, top, "the third page's text is not read yet");
            wake(&mut v, &mut ctx);
            assert!(v.pages.top > top, "the wake that reads it scrolls to the end");
        }
        settle(&mut v, &mut ctx, 1);
        let copied = key(&mut v, 0x63, true, &mut ctx).copy;
        assert_eq!(copied.as_deref(), Some(picked), "{sym:#x} ctrl {ctrl}");
    }
}

/// Page 1's first word is picked; Shift+Right, Right and Ctrl+Right move its end to page 2's.
fn picked_onto_page_2(file: Vec<u8>, ctx: &mut Ctx) -> Viewer {
    let mut v = opened(file);
    settle(&mut v, ctx, 1);
    let page = on_page(&mut v, ctx, 0, (40.0, 50.0));
    click(&mut v, page, 1000, ctx);
    click(&mut v, page, 1200, ctx);
    settle(&mut v, ctx, 1);
    for ctrl in [false, false, true] {
        shift_key(&mut v, keysym::RIGHT, ctrl, ctx);
        settle(&mut v, ctx, 1);
    }
    v
}

#[test]
fn shift_down_onto_a_page_with_no_text_scrolls_to_that_page() {
    let mut ctx = test_ctx();
    let mut v = picked_onto_page_2(fixture::with_blank(&[(200, 100); 4], 2), &mut ctx);
    let top = v.pages.top;
    shift_key(&mut v, keysym::DOWN, false, &mut ctx);
    wake(&mut v, &mut ctx);
    let f = v.frame(&ctx).unwrap();
    let (r, view) = (f.col.rects[2], f.lay.device_view());
    assert!(v.pages.top > top, "scrolled down from {top}");
    assert!(
        (v.pages.top..v.pages.top + view.height).contains(&r.y),
        "the blank page's top at {} in view from {}",
        r.y,
        v.pages.top
    );
}

#[test]
fn a_scroll_before_the_ends_page_is_read_keeps_the_view_where_it_went() {
    let mut ctx = test_ctx();
    let mut v = picked_onto_page_2(fixture::pages(&[(200, 100); 6]), &mut ctx);
    shift_key(&mut v, keysym::DOWN, false, &mut ctx);
    for _ in 0..4 {
        key(&mut v, keysym::PAGE_DOWN, false, &mut ctx);
    }
    let top = v.pages.top;
    wake(&mut v, &mut ctx);
    assert_eq!(v.pages.top, top, "the late text does not pull the view back");
    settle(&mut v, &mut ctx, 1);
    let copied = key(&mut v, 0x63, true, &mut ctx).copy;
    assert_eq!(copied.as_deref(), Some("Page 1\nPage 2\nPage"));
}

#[test]
fn a_pick_by_the_pointer_or_the_keys_is_offered_as_the_primary_selection() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let (x0, y) = on_page(&mut v, &ctx, 0, (20.0, 50.0));
    let (x1, _) = on_page(&mut v, &ctx, 0, (56.0, 50.0));
    let (button, mods) = (repriseapp::BTN_LEFT, Mods::default());
    let press = PointerInput::Press { x: x0, y, button, time: 0, mods };
    pointer(&mut v, press, &mut ctx);
    pointer(&mut v, PointerInput::Motion { x: x1, y }, &mut ctx);
    let release = PointerInput::Release { x: x1, y, button, mods };
    let waiting = pointer(&mut v, release, &mut ctx);
    assert_eq!(waiting.copy_primary, None, "the page's text is not read yet");
    settle(&mut v, &mut ctx, 1);
    let r = v.copied();
    assert_eq!(
        (r.copy_primary.as_deref(), r.copy),
        (Some("Pa"), None),
        "the clipboard is left alone"
    );
    let r = shift_key(&mut v, keysym::RIGHT, false, &mut ctx);
    assert_eq!(r.copy_primary, None, "a held arrow reads nothing yet");
    let shift_up = Event::KeyUp(KeyInput {
        sym: keysym::SHIFT_L,
        utf8: None,
        mods: Mods::default(),
        edit: None,
    });
    let r = v.event(MAIN, shift_up, &mut ctx);
    assert_eq!(r.copy_primary.as_deref(), Some("Pag"), "letting Shift go offers it");
}

#[test]
fn a_drag_ends_when_the_pointer_leaves_or_the_window_loses_focus() {
    let mut v = opened(fixture::pages(&[(200, 100); 12]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let (x, y) = on_page(&mut v, &ctx, 0, (20.0, 50.0));
    let below = v.frame(&ctx).unwrap().lay.view.bottom() + 10;
    for end in [Event::Pointer(PointerInput::Leave), Event::Focus(false)] {
        let press = PointerInput::Press {
            x,
            y,
            button: repriseapp::BTN_LEFT,
            time: 0,
            mods: Mods::default(),
        };
        pointer(&mut v, press, &mut ctx);
        pointer(&mut v, PointerInput::Motion { x, y: below }, &mut ctx);
        v.event(MAIN, end, &mut ctx);
        let (top, picked) = (v.pages.top, v.selection);
        assert!(!v.event(MAIN, Event::Tick, &mut ctx).tick);
        pointer(&mut v, PointerInput::Motion { x: x + 40, y }, &mut ctx);
        assert_eq!((v.pages.top, v.selection), (top, picked), "nothing follows");
    }
}

#[test]
fn a_new_selection_stops_a_running_find() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    v.last_find.text = "missing".into();
    key(&mut v, keysym::F3, false, &mut ctx);
    assert!(v.seek.is_some());
    let (x, y) = on_page(&mut v, &ctx, 0, (20.0, 50.0));
    let press =
        PointerInput::Press { x, y, button: repriseapp::BTN_LEFT, time: 0, mods: Mods::default() };
    pointer(&mut v, press, &mut ctx);
    assert!(v.seek.is_none());
}

#[test]
fn ctrl_a_and_ctrl_c_in_the_page_field_act_on_the_field() {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    key(&mut v, 0x67, true, &mut ctx);
    key(&mut v, 0x61, true, &mut ctx);
    assert!(v.selection.is_none(), "the pages keep no selection");
    assert_eq!(key(&mut v, 0x63, true, &mut ctx).copy.as_deref(), Some("1"));
}

#[test]
fn a_drawn_window_settles_with_every_page_in_view_drawn() {
    let mut v = opened(fixture::pages(&[(200, 100), (100, 300)]));
    let mut ctx = test_ctx();
    v.toggle_side(Side::Thumbnails, &ctx);
    v.follow_scale(MAIN, 1, &mut ctx);
    let mut c = Canvas::with_scale(560, 400, 1);
    v.draw(MAIN, &mut c, &ctx);
    let asked: Vec<(u32, bool)> = (v.wants.iter())
        .map(|w| match w {
            Job::Draw(a) => (a.page, a.rect[2] <= 96),
            Job::Text(_) => panic!("no text wanted"),
        })
        .collect();
    assert_eq!(
        asked,
        [(0, false), (1, false), (0, true), (1, true)],
        "the pages in view first, then their thumbnails"
    );
    settle(&mut v, &mut ctx, 1);
    let mut again = Canvas::with_scale(560, 400, 1);
    v.draw(MAIN, &mut again, &ctx);
    assert!(v.wants.is_empty(), "nothing asked twice: {:?}", v.wants);
}

#[test]
fn full_screen_shows_the_page_alone_on_black_and_goes_from_page_to_page() {
    use reprisekit::interfaces::theme_for;
    for look in [Interface::Classic, Interface::Glass] {
        let mut v = opened(fixture::pages(&[(612, 792), (612, 792), (800, 300)]));
        let mut ctx = test_ctx();
        ctx.theme = theme_for(look);
        settle(&mut v, &mut ctx, 1);
        key(&mut v, u32::from(b'2'), true, &mut ctx);
        key(&mut v, keysym::RIGHT, false, &mut ctx);
        settle(&mut v, &mut ctx, 1);
        let (zoom, top) = (v.zoom, v.pages.top);
        let windowed = ctx.size;
        assert!(!v.keeps_awake());
        let r = key(&mut v, keysym::F11, false, &mut ctx);
        assert_eq!(r.fullscreen, Some(true));
        assert!(v.keeps_awake());
        ctx.size = (800, 600);
        // The page's rect on the screen: white in it, black round it.
        let page = |v: &mut Viewer, ctx: &mut Ctx, s: i32| {
            let c = settle(v, ctx, s);
            let (w, h) = (800 * s as usize, 600 * s as usize);
            let white = |x: usize, y: usize| c.pixels[y * w + x] == 0xffff_ffff;
            assert_eq!(c.pixels[0], 0xff00_0000, "{look:?}");
            let across = (0..w).filter(|&x| white(x, h / 2)).count();
            let down = (0..h).filter(|&y| white(w / 2, y)).count();
            (across, down)
        };
        assert_eq!(v.current, 1);
        assert_eq!(page(&mut v, &mut ctx, 1), (464, 600));
        assert_eq!(page(&mut v, &mut ctx, 2), (927, 1200));
        key(&mut v, keysym::PAGE_DOWN, false, &mut ctx);
        assert_eq!(v.current, 2);
        assert_eq!(page(&mut v, &mut ctx, 1), (800, 300));
        let r = key(&mut v, keysym::SPACE, false, &mut ctx);
        assert!(!r.redraw, "it stays on the last page");
        for sym in [keysym::LEFT, keysym::PAGE_UP] {
            key(&mut v, sym, false, &mut ctx);
        }
        assert_eq!(v.current, 0);
        key(&mut v, u32::from(b'f'), true, &mut ctx);
        assert!(v.find.is_none(), "the rows with no place on the screen rest");
        pointer(
            &mut v,
            PointerInput::Press {
                x: 5,
                y: 5,
                button: repriseapp::BTN_LEFT,
                time: 0,
                mods: Mods::default(),
            },
            &mut ctx,
        );
        assert_eq!(v.current, 1, "a click goes on");
        let r = key(&mut v, keysym::ESCAPE, false, &mut ctx);
        assert_eq!(r.fullscreen, Some(false));
        assert!(!v.keeps_awake());
        ctx.size = windowed;
        settle(&mut v, &mut ctx, 1);
        assert_eq!((v.current, v.zoom, v.pages.top), (1, zoom, top));
    }
    let mut v = unopened();
    let r = key(&mut v, keysym::F11, false, &mut test_ctx());
    assert_eq!(r.fullscreen, None, "with no document");
    v.event(MAIN, Event::Fullscreen(true), &mut test_ctx());
    assert!(v.full && !v.keeps_awake(), "no page to look at");
}

#[test]
fn full_screen_ends_where_the_page_stood_or_at_the_top_of_another() {
    for (pages, zoom) in [(1, '0'), (3, '0'), (3, '2')] {
        let mut v = opened(fixture::pages(&vec![(612, 792); pages]));
        let mut ctx = test_ctx();
        let windowed = ctx.size;
        settle(&mut v, &mut ctx, 1);
        key(&mut v, u32::from(zoom), true, &mut ctx);
        settle(&mut v, &mut ctx, 1);
        let f = v.frame(&ctx).unwrap();
        v.pages.pan(0, 1 << 20, &f.lay);
        v.pages.pan(0, -40, &f.lay);
        v.scrolled(&ctx);
        settle(&mut v, &mut ctx, 1);
        let place = |v: &Viewer| (v.current, v.pages.left, v.pages.top);
        let stood = place(&v);
        assert!(stood.2 > 100, "{stood:?}");
        // The window has its size back only a draw after full screen ends.
        let mut leave = |v: &mut Viewer, ev: Option<Event>, goes_to: Option<u32>| {
            key(v, keysym::F11, false, &mut ctx);
            ctx.size = (1600, 1200);
            settle(v, &mut ctx, 1);
            if let Some(sym) = goes_to {
                key(v, sym, false, &mut ctx);
                settle(v, &mut ctx, 1);
            }
            let r = match ev {
                Some(ev) => v.event(MAIN, ev, &mut ctx),
                None => key(v, keysym::ESCAPE, false, &mut ctx),
            };
            settle(v, &mut ctx, 1);
            ctx.size = windowed;
            settle(v, &mut ctx, 1);
            assert!(!v.full && v.back.is_none());
            r.fullscreen
        };
        assert_eq!(leave(&mut v, None, None), Some(false));
        assert_eq!(place(&v), stood, "{pages} pages, Ctrl+{zoom}");
        let dragged = leave(&mut v, Some(Event::Fullscreen(false)), None);
        assert_eq!(dragged, None, "it is out already");
        assert_eq!(place(&v), stood);
        if pages > 1 {
            leave(&mut v, None, Some(keysym::HOME));
            leave(&mut v, None, Some(keysym::RIGHT));
            assert_eq!(v.current, 1);
            let f = v.frame(&ctx).unwrap();
            assert_eq!(v.pages.top, f.col.rects[1].y - f.gap / 2);
        }
    }
}

#[test]
fn a_window_whose_tab_was_hidden_is_full_screen_again_on_its_page() {
    let mut v = opened(fixture::pages(&[(612, 792); 3]));
    let mut ctx = test_ctx();
    let windowed = ctx.size;
    settle(&mut v, &mut ctx, 1);
    key(&mut v, u32::from(b'0'), true, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    let f = v.frame(&ctx).unwrap();
    v.pages.pan(0, 200, &f.lay);
    v.scrolled(&ctx);
    settle(&mut v, &mut ctx, 1);
    let stood = (v.current, v.pages.top);
    key(&mut v, keysym::F11, false, &mut ctx);
    let own = v.event(MAIN, Event::Fullscreen(true), &mut ctx);
    assert_eq!(own, Reply::none(), "the viewer asked for it");
    // A hidden window may be drawn at its own size or not at all before it shows again.
    for drawn in [true, false] {
        ctx.size = (1600, 1200);
        settle(&mut v, &mut ctx, 1);
        let r = v.event(MAIN, Event::Fullscreen(false), &mut ctx);
        assert_eq!((r.fullscreen, v.full), (None, false));
        assert!(!v.keeps_awake(), "hidden or dragged out");
        if drawn {
            ctx.size = windowed;
            settle(&mut v, &mut ctx, 1);
        }
        let r = v.event(MAIN, Event::Fullscreen(true), &mut ctx);
        assert_eq!((r.redraw_all, r.fullscreen, v.full), (true, None, true));
        assert!(v.keeps_awake());
    }
    ctx.size = (1600, 1200);
    settle(&mut v, &mut ctx, 1);
    let r = key(&mut v, keysym::ESCAPE, false, &mut ctx);
    assert_eq!(r.fullscreen, Some(false));
    ctx.size = windowed;
    settle(&mut v, &mut ctx, 1);
    assert_eq!((v.current, v.pages.top), stood);

    key(&mut v, keysym::F11, false, &mut ctx);
    ctx.size = (1600, 1200);
    settle(&mut v, &mut ctx, 1);
    key(&mut v, keysym::RIGHT, false, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    v.event(MAIN, Event::Fullscreen(false), &mut ctx);
    v.event(MAIN, Event::Fullscreen(true), &mut ctx);
    settle(&mut v, &mut ctx, 1);
    key(&mut v, keysym::ESCAPE, false, &mut ctx);
    ctx.size = windowed;
    settle(&mut v, &mut ctx, 1);
    let f = v.frame(&ctx).unwrap();
    let top = f.col.rects[1].y - f.gap / 2;
    assert_eq!((v.current, v.pages.top), (1, top), "the next page's top");
}

#[test]
fn the_keys_and_the_page_field_go_from_page_to_page() {
    let mut v = opened(fixture::pages(&[(612, 792); 5]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    assert_eq!(status(&mut v, &ctx)[0], "Page 1 of 5");
    key(&mut v, keysym::RIGHT, false, &mut ctx);
    assert_eq!((v.current, v.field.value()), (1, 2));
    key(&mut v, keysym::END, false, &mut ctx);
    assert_eq!(v.current, 4);
    assert!(!v.row_live(title::VIEW, row::NEXT), "no page past the last");
    key(&mut v, keysym::HOME, false, &mut ctx);
    assert_eq!(v.current, 0);
    key(&mut v, keysym::END, true, &mut ctx);
    assert_eq!(v.current, 4, "Ctrl+End");
    key(&mut v, keysym::HOME, true, &mut ctx);
    assert_eq!(v.current, 0, "Ctrl+Home");
    key(&mut v, u32::from(b'g'), true, &mut ctx);
    assert_eq!(v.focus, Focus::Field);
    typed(&mut v, "3", &mut ctx);
    assert_eq!(v.current, 0, "typing alone goes nowhere");
    key(&mut v, keysym::HOME, true, &mut ctx);
    assert_eq!(v.current, 0, "Ctrl+Home in the field stays on the page");
    assert_eq!(v.field.edit().map(|e| e.caret()), Some(0), "and moves the caret");
    key(&mut v, keysym::END, true, &mut ctx);
    assert_eq!(v.current, 0, "Ctrl+End in the field stays on the page");
    assert_eq!(v.field.edit().map(|e| e.caret()), Some(1), "and moves the caret");
    let r = v.page_field(&ctx).unwrap().0.field;
    let press = PointerInput::Press {
        x: r.x + 2,
        y: r.y + r.height / 2,
        button: repriseapp::BTN_LEFT,
        time: 0,
        mods: Mods { shift: true, ..Mods::default() },
    };
    pointer(&mut v, press, &mut ctx);
    assert_eq!(
        v.field.edit().map(|e| e.selected_text()),
        Some("3"),
        "a Shift press selects from the caret"
    );
    let picked = |v: &Viewer| v.field.edit().map(|e| e.selected_text().to_string());
    v.field.place(0, false);
    let at = |x, time| match press {
        PointerInput::Press { y, button, .. } => {
            PointerInput::Press { x, y, button, time, mods: Mods::default() }
        }
        _ => unreachable!(),
    };
    let (left, right) = (r.x + 2, r.right() - 4);
    let up = |x| PointerInput::Release {
        x,
        y: r.y,
        button: repriseapp::BTN_LEFT,
        mods: Mods::default(),
    };
    pointer(&mut v, at(left, 5000), &mut ctx);
    pointer(&mut v, PointerInput::Motion { x: right, y: r.y + 60 }, &mut ctx);
    assert_eq!(picked(&v).as_deref(), Some("3"), "a drag selects");
    pointer(&mut v, up(right), &mut ctx);
    pointer(&mut v, at(left, 9000), &mut ctx);
    pointer(&mut v, up(left), &mut ctx);
    assert_eq!(picked(&v).as_deref(), Some(""));
    pointer(&mut v, at(left, 9100), &mut ctx);
    assert_eq!(picked(&v).as_deref(), Some("3"), "a double click selects");
    pointer(&mut v, up(left), &mut ctx);
    let page = on_page(&mut v, &ctx, 0, (20.0, 50.0));
    click(&mut v, page, 1, &mut ctx);
    assert_eq!((v.focus, v.field.value()), (Focus::Pages, 1), "a click on the page");
    for (leave, at) in [(keysym::TAB, 1), (keysym::RETURN, 3)] {
        key(&mut v, u32::from(b'g'), true, &mut ctx);
        typed(&mut v, "3", &mut ctx);
        key(&mut v, leave, false, &mut ctx);
        assert_eq!((v.current + 1, v.field.value()), (at as usize, at));
    }
    assert_eq!(v.focus, Focus::Pages);
    assert_eq!(status(&mut v, &ctx)[0], "Page 3 of 5");
    let top = v.pages.top;
    key(&mut v, keysym::PAGE_DOWN, false, &mut ctx);
    assert!(v.pages.top > top, "Page Down scrolls");
}

#[test]
fn a_document_opens_again_at_the_page_and_zoom_it_was_closed_at() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("manual.pdf");
    let start = |file: &[u8]| {
        std::fs::write(&pdf, file).unwrap();
        let mut v = Viewer::new(Some(pdf.clone()));
        v.places = Some(place::tests::store(dir.path()));
        open_in(v, file.to_vec())
    };
    let file = fixture::pages(&[(612, 792); 6]);
    let mut ctx = test_ctx();
    let mut v = start(&file);
    settle(&mut v, &mut ctx, 1);
    key(&mut v, u32::from(b'0'), true, &mut ctx);
    key(&mut v, u32::from(b'='), true, &mut ctx);
    for _ in 0..3 {
        key(&mut v, keysym::RIGHT, false, &mut ctx);
    }
    assert!(v.event(MAIN, Event::CloseRequest, &mut ctx).quit);
    let mut v = start(&file);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(status(&mut v, &ctx), ["Page 4 of 6", "150%"]);
    let mut v = start(&file);
    v.event(MAIN, Event::CloseRequest, &mut ctx);
    let mut v = start(&file);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(
        status(&mut v, &ctx),
        ["Page 4 of 6", "150%"],
        "closed before its first draw, it kept the place it opened at"
    );
    let mut v = start(&fixture::pages(&[(612, 792); 7]));
    settle(&mut v, &mut ctx, 1);
    assert_eq!(
        (v.current, v.zoom),
        (0, Zoom::Width),
        "a file whose size changed opens at its first page"
    );
}

#[test]
fn a_recent_document_in_the_file_menu_opens_and_exit_moves_below_it() {
    let dir = tempfile::tempdir().unwrap();
    let read = dir.path().join("read.pdf");
    std::fs::write(&read, "%PDF").unwrap();
    let mut v = Viewer::new(Some(read.clone()));
    v.recent = Recent::at(DESKTOP, Some(dir.path().join("recently-used.xbel")));
    let mut v = open_in(v, fixture::pages(&[(200, 100)]));
    v.recent.settle();
    v.sync_menus();
    let ctx = test_ctx();
    let exit = v.menu_files.exit_row();
    assert_eq!(exit, row::RECENT + 2);
    assert!(v.command(title::FILE, exit, &ctx).quit);
    assert!(!v.command(title::FILE, row::RECENT, &ctx).quit);
    assert_eq!(v.opening, Some(read));
}

#[test]
fn the_status_bar_and_the_menu_bar_stay_as_left_beside_the_places() {
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("a.pdf");
    std::fs::write(&doc, "%PDF").unwrap();
    let started = || {
        let mut v = Viewer::new(None);
        v.restore(place::tests::store(dir.path()));
        v
    };
    let ctx = test_ctx();
    let mut v = started();
    let key = v.places.as_ref().unwrap().key(&doc, 4).unwrap();
    v.command(title::VIEW, row::STATUS_BAR, &ctx);
    v.places.as_ref().unwrap().keep(&key, 3, Zoom::Page);
    v.command(title::COMMAND_BAR, row::MENU_BAR, &ctx);
    let next = started();
    assert_eq!(next.bars, place::Bars { status_bar: false, menu_bar: true });
    assert_eq!(next.places.unwrap().find(&key), Some((3, Zoom::Page)));
}

#[test]
fn a_scroll_names_the_page_filling_most_of_the_view() {
    let mut v = opened(fixture::pages(&[(612, 792); 4]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let f = v.frame(&ctx).unwrap();
    v.pages.top = f.col.rects[2].y + 10;
    v.pages.pan(0, 0, &f.lay);
    v.scrolled(&ctx);
    assert_eq!(v.current, 2);
}

#[test]
fn fit_page_shows_the_current_page_whole_from_its_top() {
    let mut v = opened(fixture::pages(&[(612, 792); 6]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let f = v.frame(&ctx).unwrap();
    v.pages.top = f.col.rects[3].y + f.col.rects[3].height / 3;
    v.pages.pan(0, 0, &f.lay);
    v.scrolled(&ctx);
    assert_eq!(v.current, 3);
    key(&mut v, u32::from(b'1'), true, &mut ctx);
    let f = v.frame(&ctx).unwrap();
    let (b, page) = (f.lay.device_view(), f.page(3));
    assert_eq!(v.current, 3, "the same page");
    assert!(
        page.y >= b.y && page.bottom() <= b.bottom(),
        "page 4 whole in the view: {page:?} in {b:?}"
    );
    assert!(f.page(2).bottom() <= b.y, "nothing of page 3 shows");
}

#[test]
fn the_zoom_steps_fits_and_keeps_the_page_in_view() {
    let mut v = opened(fixture::pages(&[(612, 792); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    key(&mut v, u32::from(b'0'), true, &mut ctx);
    assert_eq!(status(&mut v, &ctx)[1], "100%");
    key(&mut v, u32::from(b'='), true, &mut ctx);
    assert_eq!(status(&mut v, &ctx)[1], "150%");
    key(&mut v, u32::from(b'1'), true, &mut ctx);
    assert_eq!(v.zoom, Zoom::Page);
    let f = v.frame(&ctx).unwrap();
    let (b, page) = (f.lay.device_view(), f.page(0));
    assert!(page.height <= b.height && page.y >= b.y, "a page fits whole");
    key(&mut v, keysym::END, false, &mut ctx);
    key(&mut v, u32::from(b'2'), true, &mut ctx);
    let f = v.frame(&ctx).unwrap();
    assert!(f.shown().contains(&2), "fitting the width kept the last page in view");
}

/// Whether View row `r` is live, checking toolbar button `id` agrees with it.
fn zoom_live(v: &Viewer, r: usize, id: &str) -> bool {
    use reprisekit::controls::toolbar::Item;
    let button = (v.tools.bar.items.iter()).find_map(|it| match it {
        Item::Button { id: b, enabled, .. } if *b == id => Some(*enabled),
        _ => None,
    });
    let row = v.row_live(title::VIEW, r);
    assert_eq!(button, Some(row), "the {id} button follows its row");
    row
}

#[test]
fn zoom_in_and_zoom_out_grey_at_the_top_and_bottom_steps() {
    use reprisekit::controls::imageview::ZOOMS;
    let mut v = opened(fixture::pages(&[(612, 792); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let zoom = |v: &mut Viewer, ctx: &mut Ctx, sym: u8| {
        key(v, u32::from(sym), true, ctx);
        settle(v, ctx, 1);
    };
    v.set_zoom(Zoom::Ratio(ZOOMS[ZOOMS.len() - 2]), None);
    zoom(&mut v, &mut ctx, b'=');
    assert_eq!(status(&mut v, &ctx)[1], "3200%");
    assert!(!zoom_live(&v, row::ZOOM_IN, "zoomin"), "Zoom In greys at 3200%");
    assert!(zoom_live(&v, row::ZOOM_OUT, "zoomout"), "Zoom Out is live at 3200%");
    zoom(&mut v, &mut ctx, b'-');
    assert!(zoom_live(&v, row::ZOOM_IN, "zoomin"), "Zoom In is live a step under 3200%");
    v.set_zoom(Zoom::Ratio(ZOOMS[1]), None);
    zoom(&mut v, &mut ctx, b'-');
    assert_eq!(status(&mut v, &ctx)[1], "1%");
    assert!(!zoom_live(&v, row::ZOOM_OUT, "zoomout"), "Zoom Out greys at 1%");
    assert!(zoom_live(&v, row::ZOOM_IN, "zoomin"), "Zoom In is live at 1%");
    zoom(&mut v, &mut ctx, b'=');
    assert!(zoom_live(&v, row::ZOOM_OUT, "zoomout"), "Zoom Out is live a step over 1%");
}

#[test]
fn zoom_in_greys_at_the_top_ratio_a_large_page_allows() {
    let mut v = opened(fixture::pages(&[(14_400, 14_400)]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    v.set_zoom(Zoom::Ratio(3.0), None);
    key(&mut v, u32::from(b'='), true, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(status(&mut v, &ctx)[1], "341%", "a 14400 pt page stops at 341%");
    assert!(!zoom_live(&v, row::ZOOM_IN, "zoomin"), "Zoom In greys at 341%");
    assert!(zoom_live(&v, row::ZOOM_OUT, "zoomout"), "Zoom Out is live at 341%");
    key(&mut v, u32::from(b'-'), true, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(status(&mut v, &ctx)[1], "300%", "a step out from 341% is 300%");
    assert!(zoom_live(&v, row::ZOOM_IN, "zoomin"), "Zoom In is live at 300%");
}

#[test]
fn fit_page_greys_zoom_out_in_the_draw_after_a_resize_holds_it_at_1_percent() {
    let mut v = opened(fixture::pages(&[(14_400, 14_400)]));
    let mut ctx = test_ctx();
    ctx.size = (560, 1000);
    settle(&mut v, &mut ctx, 1);
    key(&mut v, u32::from(b'1'), true, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.zoom, Zoom::Page);
    assert!(zoom_live(&v, row::ZOOM_OUT, "zoomout"), "Zoom Out is live over 1%");
    let resize = |v: &mut Viewer, ctx: &mut Ctx, size| {
        ctx.size = size;
        v.event(MAIN, Event::Resized, ctx);
        settle(v, ctx, 1);
    };
    resize(&mut v, &mut ctx, (560, 200));
    assert_eq!(status(&mut v, &ctx)[1], "1%", "the fitted page is held at 1%");
    assert!(!zoom_live(&v, row::ZOOM_OUT, "zoomout"), "Zoom Out greys in the first draw at 1%");
    resize(&mut v, &mut ctx, (560, 1000));
    assert!(
        zoom_live(&v, row::ZOOM_OUT, "zoomout"),
        "Zoom Out is live again in the first draw over 1%"
    );
    key(&mut v, u32::from(b'-'), true, &mut ctx);
    assert_ne!(v.zoom, Zoom::Page, "Zoom Out acts right after the resize");
}

#[test]
fn fit_page_zoom_out_follows_a_resize_before_the_next_draw() {
    let mut v = opened(fixture::pages(&[(14_400, 14_400)]));
    let mut ctx = test_ctx();
    ctx.size = (560, 1000);
    settle(&mut v, &mut ctx, 1);
    key(&mut v, u32::from(b'1'), true, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.zoom, Zoom::Page);
    ctx.size = (560, 200);
    v.event(MAIN, Event::Resized, &mut ctx);
    key(&mut v, u32::from(b'-'), true, &mut ctx);
    assert_eq!(v.zoom, Zoom::Page, "Zoom Out at the 1% hold is refused");
    settle(&mut v, &mut ctx, 1);
    ctx.size = (560, 1000);
    v.event(MAIN, Event::Resized, &mut ctx);
    key(&mut v, u32::from(b'-'), true, &mut ctx);
    assert_ne!(v.zoom, Zoom::Page, "Zoom Out acts as soon as the page has room");
}

#[test]
fn a_zoom_draws_the_last_zooms_picture_until_the_new_one_arrives() {
    for s in [1, 2] {
        let mut v = opened(fixture::pages(&[(200, 100); 2]));
        let mut ctx = test_ctx();
        key(&mut v, u32::from(b'0'), true, &mut ctx);
        settle(&mut v, &mut ctx, s);
        key(&mut v, u32::from(b'='), true, &mut ctx);
        let once = |v: &mut Viewer, ctx: &mut Ctx| {
            let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, s);
            ctx.at_scale(s, |ctx| v.draw(MAIN, &mut c, ctx));
            c
        };
        let stand_in = once(&mut v, &mut ctx);
        assert!(!v.wants.is_empty(), "@{s}: the new zoom is asked for");
        let f = ctx.at_scale(s, |ctx| v.frame(ctx)).unwrap();
        let r = f.page(0);
        // The fixture's blue box spans points 20 to 120 across and 30 to 80 down.
        let at = |pt: (f64, f64)| {
            let d = (r.x + (pt.0 * f.scale) as i32, r.y + (pt.1 * f.scale) as i32);
            (d.0 / s, d.1 / s)
        };
        let (bx, by) = at((70.0, 55.0));
        let (px, py) = at((150.0, 55.0));
        let drawn = settle(&mut v, &mut ctx, s);
        let blue = drawn.get(bx, by);
        assert_ne!(blue, drawn.get(px, py), "@{s}: the box against the paper");
        assert_eq!(stand_in.get(bx, by), blue, "@{s}: the stand-in shows the box");
        assert_eq!(stand_in.get(px, py), drawn.get(px, py), "@{s}: and paper round it");
        v.cache.clear();
        let blank = once(&mut v, &mut ctx);
        assert_eq!(blank.get(bx, by), drawn.get(px, py), "@{s}: no stand-in, paper");
    }
}

#[test]
fn a_hidden_window_keeps_the_pictures_it_shows_alone() {
    let mut v = opened(fixture::pages(&[(612, 792); 12]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let one_view = v.cache.bytes();
    for _ in 0..12 {
        key(&mut v, keysym::RIGHT, false, &mut ctx);
        settle(&mut v, &mut ctx, 1);
    }
    assert!(v.cache.bytes() > 4 * one_view);
    v.event(MAIN, Event::Suspended(true), &mut ctx);
    assert!(v.cache.bytes() <= one_view, "{} of {one_view}", v.cache.bytes());
    v.event(MAIN, Event::Suspended(false), &mut ctx);
    v.draw(MAIN, &mut Canvas::with_scale(560, 400, 1), &ctx);
    assert!(v.wants.is_empty(), "{:?}", v.wants);
}

#[test]
fn a_document_that_cannot_open_says_why_and_a_failed_page_waits_for_a_zoom_or_a_click() {
    let mut v = Viewer::new(Some("/docs/locked.pdf".into()));
    v.load();
    assert_eq!(v.blank_text(), tr!("opening", name = "locked.pdf"));
    v.handle(Msg::Opened(Err(OpenError::Unsupported)));
    assert_eq!(v.blank_text(), tr!("unsupported"));
    assert!(!v.row_live(title::FILE, row::PRINT));
    let mut v = opened(fixture::pages(&[(612, 792)]));
    let mut ctx = test_ctx();
    v.follow_scale(MAIN, 1, &mut ctx);
    v.set_zoom(Zoom::Ratio(1.0), None);
    let mut c = Canvas::with_scale(560, 400, 1);
    v.draw(MAIN, &mut c, &ctx);
    let lost = || Err(PageError::Lost("crashed".into()));
    v.handle(Msg::Drawn { seq: 1, job: v.wants[0], got: lost() });
    v.draw(MAIN, &mut c, &ctx);
    assert!(v.wants.is_empty(), "{:?}", v.wants);
    let failed = c.pixels.clone();
    v.set_zoom(Zoom::Ratio(2.0), None);
    settle(&mut v, &mut ctx, 1);
    v.set_zoom(Zoom::Ratio(1.0), None);
    v.draw(MAIN, &mut c, &ctx);
    assert!(v.wants.is_empty(), "back at the scale it failed at");
    assert!(c.pixels != failed, "the picture of the other zoom stands in");
    let at = on_page(&mut v, &ctx, 0, (20.0, 50.0));
    click(&mut v, at, 0, &mut ctx);
    v.draw(MAIN, &mut c, &ctx);
    assert!(matches!(v.wants[0], Job::Draw(_)), "a click asks once more");
}

#[test]
fn the_page_field_is_empty_with_no_document() {
    let mut v = unopened();
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    assert_eq!((v.field.shown(), v.count_text()), (String::new(), String::new()));
    assert!(!v.field.enabled);
    let mut v = opened(fixture::pages(&[(612, 792); 3]));
    settle(&mut v, &mut ctx, 1);
    assert_eq!((v.field.shown(), v.count_text()), ("1".into(), tr!("page-count", count = "3")));
}

#[test]
fn a_reader_hears_the_page_field_by_name() {
    let mut ctx = test_ctx();
    let mut v = opened(fixture::pages(&[(612, 792); 3]));
    settle(&mut v, &mut ctx, 1);
    let mut tree = Tree::window("T", ctx.size);
    v.access(MAIN, &mut tree, &ctx);
    assert!(tree.find(Role::SpinButton, "Page").is_some(), "the page field is named Page");
}

#[test]
fn the_toolbar_buttons_stay_put_when_a_document_opens() {
    let mut ctx = test_ctx();
    let mut v = unopened();
    settle(&mut v, &mut ctx, 1);
    let before = v.chrome(&ctx).unwrap().fit.rects;
    let mut v = opened(fixture::pages(&[(612, 792); 3]));
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.chrome(&ctx).unwrap().fit.rects, before);
}

#[test]
fn the_document_shown_draws_on_while_another_file_opens_and_after_it_fails() {
    let mut v = opened(fixture::pages(&[(612, 792); 6]));
    v.worker = Some(Worker::answering(std::sync::mpsc::channel().1));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    key(&mut v, keysym::END, false, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    let mut back = |v: &mut Viewer| {
        key(v, keysym::LEFT, false, &mut ctx);
        v.draw(MAIN, &mut Canvas::with_scale(560, 400, 1), &ctx);
        assert!(!v.wants.is_empty() && v.worker.is_some());
        settle(v, &mut ctx, 1);
        status(v, &ctx)[0].clone()
    };
    v.show("/docs/truncated.pdf".into());
    assert_eq!(back(&mut v), tr!("opening", name = "truncated.pdf"));
    v.handle(Msg::Opened(Err(OpenError::Unreadable("cut short".into()))));
    assert_eq!(v.error.shown().map(|b| b.fields.text.clone()), Some(tr!("unreadable")));
    assert_eq!(v.title(), tr!("window-title", name = "manual.pdf"));
    assert_eq!(back(&mut v), "Page 4 of 6");
}

#[test]
fn an_outline_entry_goes_to_its_page() {
    let mut v = opened(fixture::with_outline());
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    assert!(v.row_live(title::VIEW, row::BOOKMARKS));
    v.command(title::VIEW, row::BOOKMARKS, &ctx);
    v.focus = Focus::Side;
    key(&mut v, keysym::DOWN, false, &mut ctx);
    key(&mut v, keysym::DOWN, false, &mut ctx);
    key(&mut v, keysym::RETURN, false, &mut ctx);
    let picked = |v: &Viewer| {
        let at = v.outline.selected.as_ref().unwrap();
        v.outline.node(at).unwrap().id as usize
    };
    let id = picked(&v);
    let page = v.doc.as_ref().unwrap().outline[id].page.unwrap() as usize;
    assert_eq!(v.current, page);
    let end = [keysym::END, keysym::PAGE_DOWN].map(|k| {
        key(&mut v, k, false, &mut ctx);
        picked(&v)
    });
    let home = [keysym::HOME, keysym::PAGE_UP].map(|k| {
        key(&mut v, k, false, &mut ctx);
        picked(&v)
    });
    assert_eq!((end[0], end[0] > id, home), (end[1], true, [0, 0]), "one screen of entries");
    assert_eq!(v.current, page, "no page turned");
}

#[test]
fn a_chapters_expander_box_opens_it_without_going_to_its_page() {
    let mut v = opened(fixture::with_outline());
    let mut ctx = test_ctx();
    v.toggle_side(Side::Bookmarks, &ctx);
    settle(&mut v, &mut ctx, 1);
    let tl = v.outline_layout(&ctx).unwrap();
    let mid = tl.body.y + tl.row_h + tl.row_h / 2;
    let chapter = treeview::Hit::Expander(1);
    let x = (tl.body.x..tl.body.right())
        .find(|&x| v.outline.hit(&tl, x, mid) == chapter)
        .expect("the second root, a chapter, has a box");
    let press = PointerInput::Press {
        x,
        y: mid,
        button: repriseapp::BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    v.event(MAIN, Event::Pointer(press), &mut ctx);
    assert!(v.outline.roots[1].expanded, "the chapter opens");
    assert_eq!(v.current, 0, "still on the first page");
}

#[test]
fn a_wide_page_and_long_bookmarks_scroll_sideways() {
    let mut v = opened(fixture::with_outline());
    let mut ctx = test_ctx();
    v.outline.roots[0].label = "A chapter whose title is wider than the sidebar".into();
    v.toggle_side(Side::Bookmarks, &ctx);
    v.command(title::VIEW, row::ACTUAL, &ctx);
    settle(&mut v, &mut ctx, 1);
    v.pages.left = 0;
    let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, 1);
    v.draw(MAIN, &mut c, &ctx);
    let bars = [v.frame(&ctx).unwrap().lay.hscroll, v.outline_layout(&ctx).unwrap().hscroll];
    assert_eq!(c.take_across(), bars.map(|b| b.expect("a bar")));
    let across = |x, cols| PointerInput::ScrollAcross { x, y: 200, cols };
    assert!(pointer(&mut v, across(400, 3), &mut ctx).redraw);
    assert_eq!((v.pages.left, v.outline.left), (48, 0), "the page under the pointer");
    assert!(!pointer(&mut v, across(400, 0), &mut ctx).redraw);
    v.focus = Focus::Pages;
    key(&mut v, keysym::RIGHT, true, &mut ctx);
    assert_eq!((v.pages.left, v.current), (80, 0), "Ctrl+Right");
    pointer(&mut v, across(400, -30), &mut ctx);
    assert!(!key(&mut v, keysym::LEFT, true, &mut ctx).redraw, "Ctrl+Left at the edge");

    pointer(&mut v, across(60, 1), &mut ctx);
    assert_eq!((v.pages.left, v.outline.left), (0, 16), "the bookmarks under the pointer");
    let tl = v.outline_layout(&ctx).unwrap();
    let bar = tl.hscroll.expect("a title wider than the sidebar");
    let y = bar.y + bar.height / 2;
    let press = PointerInput::Press {
        x: bar.x + bar.width / 2,
        y,
        button: repriseapp::BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    pointer(&mut v, press, &mut ctx);
    let from = v.outline.left;
    assert!(pointer(&mut v, PointerInput::Motion { x: bar.right(), y }, &mut ctx).redraw);
    assert!(v.outline.left > from, "a drag of the thumb");
}

#[test]
fn the_pointer_shows_the_splitter_and_where_text_is_picked() {
    use reprisekit::pointer::Shape;
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    v.toggle_side(Side::Thumbnails, &ctx);
    settle(&mut v, &mut ctx, 1);
    let bl = v.side_layout(&ctx).unwrap();
    let splitter = (bl.body.right() + 1, bl.body.y + 40);
    let field = v.page_field(&ctx).unwrap().0.edit;
    let on_text = on_page(&mut v, &ctx, 0, (20.0, 50.0));
    let ground = on_page(&mut v, &ctx, 0, (-2.0, 50.0));
    let shape = |v: &mut Viewer, (x, y), ctx: &mut Ctx| {
        pointer(v, PointerInput::Motion { x, y }, ctx).pointer
    };
    for (at, want) in [
        (splitter, Shape::ColResize),
        ((bl.body.x + 5, bl.body.y + 5), Shape::Default),
        ((field.x + 4, field.y + 4), Shape::Text),
        (on_text, Shape::Text),
        (ground, Shape::Default),
    ] {
        assert_eq!(shape(&mut v, at, &mut ctx), want, "{at:?}");
    }
    v.pages.top = 60;
    let under_toolbar = (on_text.0, v.frame(&ctx).unwrap().lay.view.y - 1);
    assert_eq!(
        shape(&mut v, under_toolbar, &mut ctx),
        Shape::Default,
        "a page scrolled under the toolbar"
    );
    v.side_drag = Some((splitter.0, bl.header.width));
    assert_eq!(shape(&mut v, on_text, &mut ctx), Shape::ColResize, "during the splitter's drag");
}

#[test]
fn the_thumbnails_open_scrolled_to_the_current_page() {
    let mut v = opened(fixture::pages(&[(612, 792); 30]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    key(&mut v, keysym::END, false, &mut ctx);
    assert_eq!(v.current, 29);
    v.toggle_side(Side::Thumbnails, &ctx);
    let t = v.thumbs_frame(&ctx).unwrap();
    let r = t.col.rects[29];
    let view = t.lay.device_view().height;
    assert!(
        r.y >= v.thumbs.top && r.bottom() <= v.thumbs.top + view,
        "page 30's thumbnail at {r:?} is in the view from {} down {view}",
        v.thumbs.top
    );
}

#[test]
fn a_click_on_a_thumbnail_goes_to_its_page() {
    let mut v = opened(fixture::pages(&[(612, 792); 3]));
    let mut ctx = test_ctx();
    v.toggle_side(Side::Thumbnails, &ctx);
    settle(&mut v, &mut ctx, 1);
    let t = v.thumbs_frame(&ctx).unwrap();
    let r = pages::moved(t.col.rects[1], t.origin);
    let press = PointerInput::Press {
        x: r.x + r.width / 2,
        y: r.y + r.height / 2,
        button: repriseapp::BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    v.event(MAIN, Event::Pointer(press), &mut ctx);
    assert_eq!((v.current, v.focus), (1, Focus::Side));
}

#[test]
fn a_scale_change_keeps_the_point_at_the_views_top() {
    let mut v = opened(fixture::pages(&[(200, 100); 8]));
    let mut ctx = test_ctx();
    key(&mut v, u32::from(b'0'), true, &mut ctx);
    v.follow_fraction(MAIN, Some(1.25));
    v.frame(&ctx).unwrap();
    v.pages.top = 300;
    // The page at the view's top, and how far down it the top is.
    let at_top = |f: &pages::Frame| {
        let y = f.lay.device_view().y;
        let i = (0..8).find(|&i| f.page(i).bottom() > y).unwrap();
        let r = f.page(i);
        (i, f64::from(y - r.y) / f64::from(r.height))
    };
    let (i, before) = at_top(&v.frame(&ctx).unwrap());
    assert!(before > 0.1, "the top is inside page {i}: {before}");
    v.follow_fraction(MAIN, Some(1.75));
    let (j, after) = at_top(&v.frame(&ctx).unwrap());
    assert_eq!(j, i);
    assert!((after - before).abs() < 0.01, "{before} then {after}");
}

#[test]
fn at_scale_1_5_the_pages_draw_in_the_layer_at_device_px_and_keep_their_100_percent_size() {
    let mut v = opened(fixture::pages(&[(200, 100); 2]));
    let mut ctx = test_ctx();
    key(&mut v, u32::from(b'0'), true, &mut ctx);
    v.follow_fraction(MAIN, Some(1.5));
    let c = settle(&mut v, &mut ctx, 2);
    assert_eq!(status(&mut v, &ctx)[1], "100%");
    let f = v.frame(&ctx).unwrap();
    assert!(
        (f.scale - 2.0).abs() < 1e-9,
        "100% at 1.5 is 2 device px a point, the logical size of 100% at scale 1"
    );
    let at = v.layer(MAIN).expect("the pages show in the layer");
    assert_eq!(at, f.lay.view);
    let r = f.page(0);
    let mid = (at.x + at.width / 2, at.y + at.height / 2);
    assert_eq!(c.get(mid.0, mid.1) >> 24, 0, "the canvas leaves the pages clear");
    let device = at.scaled_by(1.5);
    let mut layer = Canvas::new(device.width as u32, device.height as u32);
    v.draw_layer(MAIN, &mut layer, &ctx);
    let px = |x: i32, y: i32| layer.get(x - device.x, y - device.y) & 0xFF_FFFF;
    // The fixture's blue box spans points 20 to 120 across and 30 to 80 down.
    let (left, row) = (r.x + 40, r.y + 110);
    assert_eq!(px(left, row), 0x00_00FF, "the box's first device column is blue");
    assert_eq!(px(left - 1, row), 0xFF_FFFF, "the column before it is paper");
    assert_eq!(px(r.x + 239, row), 0x00_00FF, "the box's last device column");
    assert_eq!(px(r.x + 240, row), 0xFF_FFFF, "and paper after it");
}

#[test]
fn the_layer_key_holds_over_a_redraw_and_moves_with_a_landed_picture_a_pick_and_a_scroll() {
    let mut v = opened(fixture::pages(&[(200, 100); 8]));
    let mut ctx = test_ctx();
    v.follow_fraction(MAIN, Some(1.5));
    v.follow_scale(MAIN, 2, &mut ctx);
    let drawn = |v: &mut Viewer, ctx: &mut Ctx| {
        let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, 2);
        ctx.at_scale(2, |ctx| v.draw(MAIN, &mut c, ctx));
        v.layer_key(MAIN, ctx).expect("the main window keys its layer")
    };
    let bare = drawn(&mut v, &mut ctx);
    settle(&mut v, &mut ctx, 2);
    let landed = drawn(&mut v, &mut ctx);
    assert_ne!(landed, bare, "the pages' pictures landed");
    assert_eq!(drawn(&mut v, &mut ctx), landed, "nothing in the layer changed");
    key(&mut v, 0x61, true, &mut ctx);
    settle(&mut v, &mut ctx, 2);
    let picked = drawn(&mut v, &mut ctx);
    assert_ne!(picked, landed, "Select All lights the pages");
    v.pages.top += 40;
    assert_ne!(drawn(&mut v, &mut ctx), picked, "a scroll");
}

fn held(ctrl: bool, shift: bool, alt: bool) -> Mods {
    Mods { ctrl, shift, alt }
}

#[test]
fn each_key_row_runs_its_row_on_its_exact_chord() {
    for &(a, at) in menu::KEYS {
        let sym = match a.mods.shift {
            true => u32::from(char::from_u32(a.sym).unwrap().to_ascii_uppercase()),
            false => a.sym,
        };
        let mods = held(a.mods.ctrl, a.mods.shift, a.mods.alt);
        assert_eq!(input::accel(sym, mods), Some(at), "{} runs {at:?}", a.spelling());
    }
}

#[test]
fn a_ctrl_shift_or_ctrl_alt_letter_without_a_row_runs_nothing() {
    for c in b'a'..=b'z' {
        let (lower, upper) = (u32::from(c), u32::from(c.to_ascii_uppercase()));
        let shifted = menu::KEYS.iter().any(|(a, _)| a.mods.shift && a.sym == lower);
        if !shifted {
            assert_eq!(
                input::accel(upper, held(true, true, false)),
                None,
                "Ctrl+Shift+{}",
                c as char
            );
        }
        assert_eq!(input::accel(lower, held(true, false, true)), None, "Ctrl+Alt+{}", c as char);
    }
}

#[test]
fn zoom_and_digit_keys_run_with_shift_held_or_not() {
    let ctrl = held(true, false, false);
    let shifted = held(true, true, false);
    let zoom_in = Some((title::VIEW, row::ZOOM_IN));
    let zoom_out = Some((title::VIEW, row::ZOOM_OUT));
    assert_eq!(input::accel(0x2b, shifted), zoom_in, "Ctrl+Shift+=");
    assert_eq!(input::accel(0x3d, ctrl), zoom_in, "Ctrl+=");
    assert_eq!(input::accel(keysym::KP_ADD, ctrl), zoom_in, "Ctrl+keypad +");
    assert_eq!(input::accel(0x2d, ctrl), zoom_out, "Ctrl+-");
    assert_eq!(input::accel(keysym::KP_SUBTRACT, ctrl), zoom_out, "Ctrl+keypad -");
    assert_eq!(input::accel(0x31, shifted), Some((title::VIEW, row::FIT_PAGE)), "a shifted Ctrl+1");
    for (sym, row) in
        [(keysym::KP_0, row::ACTUAL), (keysym::KP_1, row::FIT_PAGE), (keysym::KP_2, row::FIT_WIDTH)]
    {
        assert_eq!(input::accel(sym, ctrl), Some((title::VIEW, row)), "Ctrl+keypad {sym:#x}");
    }
}

#[test]
fn the_menu_shows_each_rows_first_key_in_the_table() {
    let menus = menu::menus();
    for (t, (_, rows)) in menus.iter().enumerate() {
        for (r, item) in rows.iter().enumerate() {
            let MenuItem::Entry { shortcut, .. } = item else {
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
        let MenuItem::Entry { shortcut, .. } = &menus[t].1[r] else {
            panic!("row {t}.{r} is an entry");
        };
        assert_eq!(shortcut.as_deref(), Some(text), "row {t}.{r}");
    }
}

/// The English shortcut text of the rows with a Ctrl key.
const SHOWN: &[((usize, usize), &str)] = &[
    ((title::FILE, row::OPEN), "Ctrl+O"),
    ((title::FILE, row::PRINT), "Ctrl+P"),
    ((title::EDIT, row::COPY), "Ctrl+C"),
    ((title::EDIT, row::SELECT_ALL), "Ctrl+A"),
    ((title::EDIT, row::FIND), "Ctrl+F"),
    ((title::VIEW, row::GO_TO), "Ctrl+G"),
    ((title::VIEW, row::ZOOM_IN), "Ctrl++"),
    ((title::VIEW, row::ZOOM_OUT), "Ctrl+-"),
    ((title::VIEW, row::ACTUAL), "Ctrl+0"),
    ((title::VIEW, row::FIT_PAGE), "Ctrl+1"),
    ((title::VIEW, row::FIT_WIDTH), "Ctrl+2"),
];

#[test]
fn a_deep_zoom_settles_once_the_view_is_drawn() {
    let mut v = opened(fixture::pages(&[(612, 792); 3]));
    let mut ctx = test_ctx().with_size((3840, 2000));
    v.follow_scale(MAIN, 1, &mut ctx);
    key(&mut v, u32::from(b'0'), true, &mut ctx);
    for _ in 0..10 {
        key(&mut v, u32::from(b'='), true, &mut ctx);
    }
    assert_eq!(v.frame(&ctx).unwrap().scale, 32.0 * view::POINT);
    let mut asked = Vec::new();
    for _ in 0..6 {
        let mut c = Canvas::with_scale(3840, 2000, 1);
        v.draw(MAIN, &mut c, &ctx);
        asked.push(v.wants.len());
        let jobs = v.wants.clone();
        for (job, seq) in jobs.into_iter().zip(v.seen + 1..) {
            let Job::Draw(a) = job else { continue };
            let px = vec![0; a.rect[2] as usize * a.rect[3] as usize];
            v.handle(Msg::Drawn { seq, job, got: Ok(Got::Pixels(px)) });
        }
    }
    assert!(
        asked[2..].iter().all(|n| *n == 0),
        "after the first replies nothing is asked again: {asked:?}"
    );
    assert!(v.cache.bytes() <= view::CACHE_BYTES);
}

#[test]
fn the_bands_at_a_page_boundary_fit_the_cache_together_on_a_large_output() {
    let mut v = opened(fixture::pages(&[(612, 792); 3]));
    let mut ctx = test_ctx().with_size((3840, 2160));
    v.follow_scale(MAIN, 2, &mut ctx);
    key(&mut v, u32::from(b'0'), true, &mut ctx);
    for _ in 0..6 {
        key(&mut v, u32::from(b'='), true, &mut ctx);
    }
    let f = ctx.at_scale(2, |ctx| v.frame(ctx)).unwrap();
    assert_eq!(f.scale, 8.0 * 2.0 * view::POINT);
    v.pages.top = f.col.rects[1].y - f.lay.device_view().height / 2;
    v.pages.pan(0, 0, &f.lay);
    let mut asked = Vec::new();
    for _ in 0..6 {
        let mut c = Canvas::with_scale(3840, 2160, 2);
        ctx.at_scale(2, |ctx| v.draw(MAIN, &mut c, ctx));
        asked.push(v.wants.len());
        let jobs = v.wants.clone();
        for (job, seq) in jobs.into_iter().zip(v.seen + 1..) {
            let Job::Draw(a) = job else { continue };
            let px = vec![0; a.rect[2] as usize * a.rect[3] as usize];
            v.handle(Msg::Drawn { seq, job, got: Ok(Got::Pixels(px)) });
        }
    }
    assert!(
        asked[2..].iter().all(|n| *n == 0),
        "after the first replies nothing is asked again: {asked:?}"
    );
    assert!(v.cache.bytes() <= view::CACHE_BYTES);
    let f = ctx.at_scale(2, |ctx| v.frame(ctx)).unwrap();
    assert_eq!(f.shown(), 0..2, "the first two pages share the view");
    let sizes = v.doc.as_ref().unwrap().pages.clone();
    for i in f.shown() {
        let need = pages::need(&f, i, sizes[i]).unwrap();
        assert!(
            v.cache.find(i as u32, f.scale as f32, need).is_some(),
            "page {i}'s part in view is drawn"
        );
    }
}

#[test]
fn help_about_opens_the_about_box_and_esc_closes_it() {
    let mut ctx = test_ctx();
    let mut v = unopened();
    assert_eq!(v.bar.titles[title::HELP].label, "Help");
    let alt_h = Event::Key(KeyInput {
        sym: u32::from(b'h'),
        utf8: Some("h".into()),
        mods: Mods { alt: true, ..Mods::default() },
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
    let kids = v.children(&ctx);
    let child = kids.iter().find(|k| k.id == about);
    assert_eq!(
        child.map(|k| k.title.as_str()),
        Some("About Document Viewer"),
        "Help > About opens the About box"
    );
    let esc =
        Event::Key(KeyInput { sym: keysym::ESCAPE, utf8: None, mods: Mods::default(), edit: None });
    v.event(about, esc, &mut ctx);
    assert!(v.children(&ctx).iter().all(|k| k.id != about));
}

fn drop_file(v: &mut Viewer, path: &str, ctx: &mut Ctx) -> Reply {
    let enter = Event::DragEnter {
        x: 50,
        y: 50,
        offered: repriseapp::Offered { files: true, link: false, text: true },
        source: repriseapp::Actions::ALL,
        action: None,
        own: false,
    };
    let reply = v.event(MAIN, enter, ctx);
    assert!(matches!(reply.drag_accept, Some(Some(_))), "the drag is taken");
    let drop = Event::DragDrop {
        x: 50,
        y: 50,
        data: repriseapp::Dropped::Files(vec![path.into()]),
        action: repriseapp::DragAction::Copy,
        source: repriseapp::Actions::ALL,
        drop: repriseapp::DropId(1),
    };
    v.event(MAIN, drop, ctx)
}

#[test]
fn a_document_dropped_on_the_window_opens_in_place_of_the_one_shown() {
    let mut ctx = test_ctx();
    let mut v = opened(fixture::pages(&[(612, 792); 3]));
    settle(&mut v, &mut ctx, 1);
    v.bar.open = Some(0);
    drop_file(&mut v, "/docs/other.pdf", &mut ctx);
    assert_eq!(v.bar.open, None, "the drop closes the menu");
    assert_eq!(v.opening.as_deref(), Some(Path::new("/docs/other.pdf")));
    let file = fixture::pages(&[(612, 792)]);
    let out = serve(&file, &[]);
    let doc = proto::read_opened(&mut out.as_slice()).unwrap().unwrap();
    v.handle(Msg::Opened(Ok((doc, Arc::new(file)))));
    assert_eq!(v.title(), tr!("window-title", name = "other.pdf"));
    assert_eq!(v.page_count(), 1);
}

#[test]
fn a_dropped_file_that_is_not_a_document_says_why_in_a_box() {
    let mut ctx = test_ctx();
    let mut v = Viewer::new(None);
    drop_file(&mut v, "/docs/notes.txt", &mut ctx);
    v.handle(Msg::Opened(Err(OpenError::Unreadable("not a PDF".into()))));
    assert_eq!(v.error.shown().map(|b| b.fields.text.clone()), Some(tr!("unreadable")));
    assert_eq!(v.blank_text(), tr!("unreadable"));
}

mod glass {
    use super::*;
    use reprisekit::controls::commandbar::Hit;
    use reprisekit::glass::Style;

    fn glass_ctx(style: Style) -> Ctx {
        let mut ctx = test_ctx();
        let g = reprisekit::glass::Settings { style, ..Default::default() };
        ctx.theme =
            reprisekit::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        ctx.size = (640, 480);
        ctx
    }

    fn middle(r: Rect) -> (i32, i32) {
        (r.x + r.width / 2, r.y + r.height / 2)
    }

    fn command_at(v: &Viewer, i: usize, ctx: &Ctx) -> (i32, i32) {
        middle(v.cmdbar_layout(ctx).unwrap().items[i].main)
    }

    fn letter(ch: char, alt: bool) -> Event {
        let mods = Mods { alt, ..Mods::default() };
        Event::Key(KeyInput { sym: u32::from(ch), utf8: Some(ch.to_string()), mods, edit: None })
    }

    fn alt_tap(v: &mut Viewer, ctx: &mut Ctx) {
        let alt = KeyInput { sym: keysym::ALT_L, utf8: None, mods: Mods::default(), edit: None };
        v.event(MAIN, Event::Key(alt.clone()), ctx);
        v.event(MAIN, Event::KeyUp(alt), ctx);
    }

    fn focused(v: &mut Viewer, ctx: &Ctx) -> Option<String> {
        let mut tree = Tree::window("", ctx.size);
        v.access(MAIN, &mut tree, ctx);
        let id = tree.focus();
        tree.get(id).and_then(|n| n.label().map(str::to_owned))
    }

    #[test]
    fn the_more_menu_sets_each_menu_apart_and_keeps_exit_last() {
        let mut v = opened(fixture::pages(&[(612, 792); 3]));
        let mut ctx = glass_ctx(Style::ALL[0]);
        settle(&mut v, &mut ctx, 1);
        ctx.size = (60, 480);
        let l = v.cmdbar_layout(&ctx).unwrap();
        assert_eq!(v.commands.bar.folded(&l).count(), 6, "all six fold");
        let rows: Vec<String> = (v.folded_rows(&l).into_iter())
            .map(|(item, _)| match item {
                MenuItem::Entry { label, .. } => label,
                _ => "-".into(),
            })
            .collect();
        assert_eq!(
            rows,
            [
                "Open...",
                "Save a Copy...",
                "Show in Folder",
                "-",
                "Copy",
                "Select All",
                "-",
                "Find...",
                "Find Next",
                "Find Previous",
                "-",
                "Menu Bar",
                "-",
                "Print...",
                "Previous Page",
                "Next Page",
                "-",
                "Zoom In",
                "Zoom Out",
                "-",
                "Actual Size",
                "Fit Page",
                "Fit Width",
                "-",
                "Thumbnails",
                "Bookmarks",
                "-",
                "First Page",
                "Last Page",
                "Go to Page",
                "-",
                "Two-Page View",
                "Rotate Left",
                "Rotate Right",
                "-",
                "Full Screen",
                "Status Bar",
                "-",
                "Exit",
            ]
        );
    }

    #[test]
    fn the_command_bar_and_its_page_field_stand_in_for_the_toolbar_under_glass_and_onyx() {
        for style in Style::ALL {
            let mut v = opened(fixture::pages(&[(612, 792); 3]));
            let mut ctx = glass_ctx(style);
            settle(&mut v, &mut ctx, 1);
            assert!(v.chrome(&ctx).is_none(), "{style:?}: no toolbar");
            assert!(!v.menu_shown(&ctx), "{style:?}: the menu bar waits for Alt");
            let l = v.cmdbar_layout(&ctx).expect("a command bar");
            assert_eq!(l.bar.y, 0, "the command bar tops the window");
            assert_eq!(v.middle(&ctx).y, l.bar.bottom(), "the pages start under it");
            let labels: Vec<&str> =
                (v.commands.bar.left.iter()).map(|c| c.label.as_str()).collect();
            assert_eq!(labels, ["File", "Print", "Previous", "Next", "Zoom", "View"]);
            assert_eq!(l.items.len(), 6, "every command shows at 640 px");
            let (field, count) = v.page_field(&ctx).expect("the page field");
            let room = l.room.expect("room for the page field");
            assert!(
                room.x < field.field.x && count.right() <= room.right(),
                "{style:?}: the page field sits in the bar's right end, {room:?} {field:?} {count:?}"
            );
            assert!(l.bar.y < field.field.y && field.field.bottom() < l.bar.bottom());
        }
        let mut v = opened(fixture::pages(&[(612, 792); 3]));
        for i in [Interface::Classic, Interface::Blue] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(i);
            settle(&mut v, &mut ctx, 1);
            assert!(v.chrome(&ctx).is_some(), "{i:?} keeps its toolbar");
            assert!(v.cmdbar_layout(&ctx).is_none() && v.menu_shown(&ctx));
            let ch = v.chrome(&ctx).unwrap();
            assert!(ch.field.is_some() && v.page_field(&ctx) == ch.field);
        }
    }

    #[test]
    fn previous_and_next_run_their_rows_and_zoom_and_view_open_their_menus() {
        let mut v = opened(fixture::pages(&[(612, 792); 5]));
        let mut ctx = glass_ctx(Style::Glass);
        settle(&mut v, &mut ctx, 1);
        let at = command_at(&v, 3, &ctx);
        click(&mut v, at, 0, &mut ctx);
        assert_eq!(v.current, 1, "Next");
        let at = command_at(&v, 2, &ctx);
        click(&mut v, at, 500, &mut ctx);
        assert_eq!(v.current, 0, "Previous");
        let at = command_at(&v, 4, &ctx);
        click(&mut v, at, 1000, &mut ctx);
        assert!(v.popup(MAIN, &ctx).is_some(), "Zoom opens its menu");
        assert_eq!(v.commands.bar.pressed, Some(Hit::Item(4)), "shown held");
        v.event(MAIN, letter('e', false), &mut ctx);
        assert_eq!(v.zoom, Zoom::Page, "Fit Page");
        assert!(v.popup(MAIN, &ctx).is_none());
        assert_eq!(v.commands.bar.pressed, None, "let go once the menu closes");
        let at = command_at(&v, 5, &ctx);
        click(&mut v, at, 1500, &mut ctx);
        v.event(MAIN, letter('g', false), &mut ctx);
        assert_eq!(v.focus, Focus::Field, "View > Go to Page");
        let drop = v.cmdbar_layout(&ctx).unwrap().items[1].drop.expect("Print splits");
        click(&mut v, middle(drop), 2000, &mut ctx);
        assert!(v.popup(MAIN, &ctx).is_some(), "Print's drop opens its menu");
        assert_eq!(v.commands.bar.pressed, Some(Hit::ItemDrop(1)));
    }

    #[test]
    fn alt_shows_the_menu_bar_and_file_menu_bar_keeps_it_shown() {
        let mut v = opened(fixture::pages(&[(612, 792); 2]));
        let mut ctx = glass_ctx(Style::Onyx);
        settle(&mut v, &mut ctx, 1);
        let pages = v.middle(&ctx);
        alt_tap(&mut v, &mut ctx);
        assert!(v.menu_shown(&ctx));
        assert_eq!(v.bar.active, Some(0), "File is lit");
        let row = reprisekit::controls::menubar::bar_h(&ctx.theme.controls());
        assert_eq!(v.cmdbar_layout(&ctx).unwrap().bar.y, row);
        assert_eq!(v.middle(&ctx).y, pages.y + row, "the pages move down");
        alt_tap(&mut v, &mut ctx);
        assert!(!v.menu_shown(&ctx));
        assert_eq!(v.middle(&ctx), pages);
        let at = command_at(&v, 0, &ctx);
        click(&mut v, at, 0, &mut ctx);
        v.event(MAIN, letter('m', false), &mut ctx);
        assert!(v.popup(MAIN, &ctx).is_none(), "Menu Bar closes the menu");
        assert!(v.menu_shown(&ctx), "and keeps the bar shown");
        let at = command_at(&v, 0, &ctx);
        click(&mut v, at, 500, &mut ctx);
        v.event(MAIN, letter('m', false), &mut ctx);
        assert!(!v.menu_shown(&ctx), "Menu Bar again hides it");
    }

    #[test]
    fn tab_walks_the_pages_the_command_bar_and_the_page_field() {
        let mut v = opened(fixture::pages(&[(612, 792); 5]));
        let mut ctx = glass_ctx(Style::Glass);
        settle(&mut v, &mut ctx, 1);
        key(&mut v, keysym::TAB, false, &mut ctx);
        assert_eq!(v.focus, Focus::Commands);
        assert_eq!(v.commands.bar.focus, Some(Hit::Item(0)));
        assert_eq!(focused(&mut v, &ctx).as_deref(), Some("File"));
        key(&mut v, keysym::RIGHT, false, &mut ctx);
        assert_eq!(v.commands.bar.focus, Some(Hit::Item(1)), "Right walks the bar");
        assert_eq!(v.current, 0, "and leaves the pages be");
        key(&mut v, keysym::TAB, false, &mut ctx);
        assert_eq!((v.focus, v.commands.bar.focus), (Focus::Field, None));
        typed(&mut v, "4", &mut ctx);
        key(&mut v, keysym::RETURN, false, &mut ctx);
        assert_eq!((v.current, v.focus), (3, Focus::Pages));
        key(&mut v, keysym::TAB, false, &mut ctx);
        key(&mut v, keysym::ESCAPE, false, &mut ctx);
        assert_eq!(v.focus, Focus::Pages, "Escape hands the keyboard back");
        key(&mut v, keysym::RIGHT, false, &mut ctx);
        assert_eq!(v.current, 4, "the pages have the arrows again");
        let (field, _) = v.page_field(&ctx).unwrap();
        click(&mut v, middle(field.field), 0, &mut ctx);
        assert_eq!(v.focus, Focus::Field, "a click in the field");
    }

    #[test]
    fn a_narrow_window_leaves_the_page_field_out_of_its_command_bar() {
        let mut v = opened(fixture::pages(&[(612, 792); 5]));
        let mut ctx = glass_ctx(Style::Glass);
        ctx.size = (120, 480);
        settle(&mut v, &mut ctx, 1);
        let l = v.cmdbar_layout(&ctx).expect("a command bar");
        let more = l.more.expect("the commands fold into »");
        assert!(more.x >= 0 && more.right() <= l.help.unwrap().x, "» {more:?} shows");
        assert_eq!((l.room, v.page_field(&ctx)), (None, None), "no page field");
        key(&mut v, keysym::TAB, false, &mut ctx);
        key(&mut v, keysym::TAB, false, &mut ctx);
        assert_eq!(v.focus, Focus::Pages, "Tab skips the hidden field");
    }

    #[test]
    fn go_to_page_greys_while_a_narrow_window_hides_the_page_field() {
        let mut v = opened(fixture::pages(&[(612, 792); 5]));
        let mut ctx = glass_ctx(Style::Glass);
        ctx.size = (120, 480);
        settle(&mut v, &mut ctx, 1);
        assert!(!v.row_live(title::VIEW, row::GO_TO), "greyed while hidden");
        key(&mut v, 0x67, true, &mut ctx);
        assert_eq!(v.focus, Focus::Pages, "Ctrl+G leaves the keyboard be");
        ctx.size = (800, 480);
        settle(&mut v, &mut ctx, 1);
        assert!(v.row_live(title::VIEW, row::GO_TO), "live once the field shows");
        key(&mut v, 0x67, true, &mut ctx);
        assert_eq!(v.focus, Focus::Field, "Ctrl+G reaches the field");
    }

    #[test]
    fn a_narrow_window_drops_the_page_fields_keyboard_and_its_edit() {
        let mut v = opened(fixture::pages(&[(612, 792); 5]));
        let mut ctx = glass_ctx(Style::Glass);
        settle(&mut v, &mut ctx, 1);
        key(&mut v, 0x67, true, &mut ctx);
        typed(&mut v, "4", &mut ctx);
        assert!(v.field.editing());
        ctx.size = (120, 480);
        settle(&mut v, &mut ctx, 1);
        assert_eq!(v.focus, Focus::Pages, "the pages take the keyboard");
        assert!(!v.field.editing(), "the half-typed number is dropped");
        ctx.size = (800, 480);
        settle(&mut v, &mut ctx, 1);
        key(&mut v, keysym::RETURN, false, &mut ctx);
        assert_eq!((v.focus, v.current), (Focus::Pages, 0), "Enter goes nowhere");
        assert_eq!(v.field.value(), 1, "the field shows the current page");
    }

    #[test]
    fn a_click_on_the_page_arrow_takes_the_keyboard_from_the_command_bar() {
        let mut v = opened(fixture::pages(&[(612, 792); 5]));
        let mut ctx = glass_ctx(Style::Glass);
        settle(&mut v, &mut ctx, 1);
        key(&mut v, keysym::TAB, false, &mut ctx);
        assert_eq!(v.focus, Focus::Commands);
        let (field, _) = v.page_field(&ctx).unwrap();
        click(&mut v, middle(field.up), 0, &mut ctx);
        assert_eq!(v.current, 1, "the arrow steps a page");
        assert_eq!((v.focus, v.commands.bar.focus), (Focus::Pages, None));
        key(&mut v, keysym::TAB, false, &mut ctx);
        assert_eq!(v.focus, Focus::Commands, "Tab goes back to the command bar");
    }

    #[test]
    fn print_and_the_page_commands_grey_without_a_document() {
        let mut v = unopened();
        v.sync_menus();
        let live: Vec<bool> = v.commands.bar.left.iter().map(|c| c.enabled).collect();
        assert_eq!(live, [true, false, false, false, true, true], "menus always open");
    }

    #[test]
    fn the_command_bar_is_pinned_per_style_and_scale() {
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for style in Style::ALL {
            for s in [1, 2] {
                let mut v = opened(fixture::pages(&[(200, 100), (100, 300)]));
                let mut ctx = glass_ctx(style);
                settle(&mut v, &mut ctx, s);
                let at = command_at(&v, 3, &ctx);
                pointer(&mut v, PointerInput::Motion { x: at.0, y: at.1 }, &mut ctx);
                let c = settle(&mut v, &mut ctx, s);
                got.push((format!("{style:?}@{s}"), fnv(&c)));
                alt_tap(&mut v, &mut ctx);
                let c = settle(&mut v, &mut ctx, s);
                got.push((format!("{style:?}@{s} menu bar"), fnv(&c)));
            }
        }
        let file = reprisekit::crate_dir!().join("tests/pins/command_bar.txt");
        reprisekit::pins::check_file(&file, &got);
    }
}

#[test]
fn rotate_turns_every_page_and_its_pictures_and_four_turns_come_back() {
    let mut v = opened(fixture::pages(&[(200, 100), (100, 300)]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    let upright = v.frame(&ctx).unwrap().col.rects[0];
    key(&mut v, u32::from(b'r'), true, &mut ctx);
    assert_eq!(v.doc.as_ref().unwrap().shown, [(100.0, 200.0), (300.0, 100.0)]);
    assert!(v.cache.find(0, 1.0, [0, 0, 1, 1]).is_none(), "the upright pictures went");
    settle(&mut v, &mut ctx, 1);
    let turned = v.frame(&ctx).unwrap().col.rects[0];
    assert_eq!(upright.width, 2 * upright.height);
    assert!((turned.height - 2 * turned.width).abs() <= 1, "page 1 stands on its side: {turned:?}");
    let old = Ask { page: 0, scale: 1.0, rect: [0, 0, 1, 1], turn: Turn::UP };
    v.drawn(old, Ok(vec![0]));
    assert!(v.cache.find(0, 1.0, [0, 0, 1, 1]).is_none(), "a picture of the old turn is dropped");
    key(&mut v, u32::from(b'r'), true, &mut ctx);
    key(&mut v, u32::from(b'l'), true, &mut ctx);
    key(&mut v, u32::from(b'r'), true, &mut ctx);
    key(&mut v, u32::from(b'r'), true, &mut ctx);
    key(&mut v, u32::from(b'r'), true, &mut ctx);
    assert_eq!(v.doc.as_ref().unwrap().turn, Turn::UP);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.frame(&ctx).unwrap().col.rects[0], upright);
    let mut v = open_in(v, fixture::pages(&[(200, 100)]));
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.doc.as_ref().unwrap().turn, Turn::UP, "each document opens upright");
}

/// Copies a drag along page 0's first line: the press, the release and the rect the pick lights.
fn drag_turned(rotate: usize) -> ((i32, i32), (i32, i32), Rect) {
    let mut v = opened(fixture::pages(&[(200, 100); 3]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    v.command(title::VIEW, rotate, &ctx);
    v.command(title::VIEW, row::FIT_PAGE, &ctx);
    settle(&mut v, &mut ctx, 1);
    let (x0, y0) = on_page(&mut v, &ctx, 0, (20.0, 50.0));
    let (x1, y1) = on_page(&mut v, &ctx, 0, (56.0, 50.0));
    assert_eq!(x0, x1, "the line stands on the turned page");
    let mods = Mods::default();
    let press = PointerInput::Press { x: x0, y: y0, button: repriseapp::BTN_LEFT, time: 0, mods };
    pointer(&mut v, press, &mut ctx);
    pointer(&mut v, PointerInput::Motion { x: x1, y: y1 }, &mut ctx);
    let release = PointerInput::Release { x: x1, y: y1, button: repriseapp::BTN_LEFT, mods };
    pointer(&mut v, release, &mut ctx);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(key(&mut v, 0x63, true, &mut ctx).copy.as_deref(), Some("Pa"));
    let f = v.frame(&ctx).unwrap();
    let b = v.picked_boxes(0)[0];
    ((x0, y0), (x1, y1), f.on_page(0, v.upright(0), b))
}

#[test]
fn a_drag_down_a_page_turned_right_picks_the_text_under_it() {
    let ((x0, y0), (_, y1), lit) = drag_turned(row::ROTATE_RIGHT);
    assert!(
        (lit.x..lit.right()).contains(&x0) && lit.y > y0 && lit.y < y1,
        "the pick lights across the press's column, down from it: {lit:?}"
    );
}

#[test]
fn a_drag_up_a_page_turned_left_picks_the_text_under_it() {
    let ((x0, y0), (_, y1), lit) = drag_turned(row::ROTATE_LEFT);
    assert!(
        (lit.x..lit.right()).contains(&x0) && lit.bottom() < y0 && lit.bottom() > y1,
        "the pick lights across the press's column, up from it: {lit:?}"
    );
}

#[test]
fn two_pages_sit_side_by_side_and_next_and_previous_go_a_row_at_a_time() {
    let mut v = opened(fixture::pages(&[(200, 100); 5]));
    let mut ctx = test_ctx();
    settle(&mut v, &mut ctx, 1);
    v.command(title::VIEW, row::TWO_PAGES, &ctx);
    settle(&mut v, &mut ctx, 1);
    assert!(matches!(
        v.bar.menus[title::VIEW][row::TWO_PAGES],
        MenuItem::Entry { checked: true, .. }
    ));
    let f = v.frame(&ctx).unwrap();
    let r = &f.col.rects;
    assert_eq!((r[0].y, r[2].y), (r[1].y, r[3].y), "a row of two");
    assert!(r[1].x > r[0].right() && r[2].y > r[0].bottom());
    assert_eq!(r[4].x, r[2].x, "the odd last page on the left");
    assert!(!v.row_live(title::VIEW, row::PREVIOUS));
    key(&mut v, keysym::RIGHT, false, &mut ctx);
    assert_eq!(v.current, 2, "the next row");
    key(&mut v, keysym::RIGHT, false, &mut ctx);
    assert_eq!(v.current, 4);
    settle(&mut v, &mut ctx, 1);
    assert!(!v.row_live(title::VIEW, row::NEXT), "on the last row");
    key(&mut v, keysym::LEFT, false, &mut ctx);
    assert_eq!(v.current, 2);
    v.command(title::VIEW, row::TWO_PAGES, &ctx);
    settle(&mut v, &mut ctx, 1);
    let f = v.frame(&ctx).unwrap();
    assert!(f.col.rects[1].y > f.col.rects[0].bottom(), "one to a row again");
    assert_eq!(v.current, 2, "the page stays");
}

#[test]
fn turned_and_two_page_views_are_pinned_per_interface_and_scale() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue] {
        for s in [1, 2] {
            let mut v = opened(fixture::pages(&[(200, 100), (100, 300), (200, 100)]));
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(i);
            v.toggle_side(Side::Thumbnails, &ctx);
            v.command(title::VIEW, row::ROTATE_RIGHT, &ctx);
            v.last_find.text = "page".into();
            v.find_next(false);
            let c = settle(&mut v, &mut ctx, s);
            got.push((format!("{i:?}@{s} right"), fnv(&c)));
            v.command(title::VIEW, row::TWO_PAGES, &ctx);
            v.command(title::VIEW, row::ROTATE_LEFT, &ctx);
            let c = settle(&mut v, &mut ctx, s);
            got.push((format!("{i:?}@{s} two pages"), fnv(&c)));
            v.command(title::VIEW, row::ROTATE_LEFT, &ctx);
            let c = settle(&mut v, &mut ctx, s);
            got.push((format!("{i:?}@{s} two pages left"), fnv(&c)));
        }
    }
    let file = reprisekit::crate_dir!().join("tests/pins/turned.txt");
    reprisekit::pins::check_file(&file, &got);
}

/// The answer to the open under way: `file` read with the password the viewer gave it.
fn answer(v: &mut Viewer, file: &[u8]) {
    let mut input = proto::hello(v.lock.tried()).to_vec();
    input.extend_from_slice(file);
    let mut out = Vec::new();
    render::serve(&mut input.as_slice(), &mut out, limits(file), Mapped::default()).unwrap();
    let doc = proto::read_opened(&mut out.as_slice()).unwrap();
    let doc = doc.map(|d| (d, Arc::new(file.to_vec())));
    v.handle(Msg::Opened(doc.map_err(|_| OpenError::Encrypted)));
}

fn press_in(v: &mut Viewer, win: WinId, sym: u32, ctx: &mut Ctx) {
    let utf8 = (char::from_u32(sym).filter(char::is_ascii_graphic)).map(String::from);
    let ev = Event::Key(KeyInput {
        sym,
        mods: Mods::default(),
        edit: reprisekit::textedit::key_for(sym, false, false, utf8.as_deref()),
        utf8,
    });
    v.event(win, ev, ctx);
}

fn type_password(v: &mut Viewer, typed: &str, ctx: &mut Ctx) {
    for ch in typed.chars() {
        press_in(v, PASSWORD, ch as u32, ctx);
    }
    press_in(v, PASSWORD, keysym::RETURN, ctx);
}

fn asks_password(v: &Viewer) -> bool {
    let ctx = test_ctx();
    v.children(&ctx).iter().any(|c| c.id == PASSWORD && c.modal)
}

#[test]
fn a_protected_document_asks_for_its_password_until_one_opens_it() {
    let file = fixture::protected();
    let mut v = Viewer::new(Some("/docs/payslip.pdf".into()));
    let mut ctx = test_ctx();
    v.load();
    answer(&mut v, &file);
    v.event(MAIN, Event::Resized, &mut ctx);
    assert!(!asks_password(&v), "not before the window has the keyboard");
    v.event(MAIN, Event::Focus(true), &mut ctx);
    assert!(asks_password(&v));

    type_password(&mut v, "olive", &mut ctx);
    assert_eq!(v.lock.tried().as_str(), "olive");
    answer(&mut v, &file);
    assert!(asks_password(&v), "a wrong password asks again");
    assert!(v.doc.is_none());

    type_password(&mut v, fixture::PASSWORD, &mut ctx);
    answer(&mut v, &file);
    v.event(MAIN, Event::Resized, &mut ctx);
    assert!(!asks_password(&v));
    let doc = v.doc.as_ref().expect("the document");
    assert_eq!(doc.password.as_str(), fixture::PASSWORD, "kept to print");
    let (printed, _) = v.print_doc().unwrap();
    let protected = |d| matches!(d, repriseapp::print::Doc::Pages { protected, .. } if protected);
    assert!(protected(printed), "the Print dialog can say so");
    v.load();
    assert!(v.lock.tried().as_str().is_empty());
}

#[test]
fn cancel_leaves_the_blank_page_which_asks_again_on_enter() {
    let file = fixture::protected();
    let mut v = Viewer::new(Some("/docs/payslip.pdf".into()));
    let mut ctx = test_ctx();
    v.event(MAIN, Event::Focus(true), &mut ctx);
    v.load();
    answer(&mut v, &file);
    v.event(MAIN, Event::Resized, &mut ctx);
    press_in(&mut v, PASSWORD, keysym::ESCAPE, &mut ctx);
    assert!(!asks_password(&v));
    assert_eq!(v.blank_text(), tr!("protected"));
    let mut tree = Tree::window("T", ctx.size);
    v.access(MAIN, &mut tree, &ctx);
    assert!(tree.find(Role::Label, &tr!("protected")).is_some(), "read");
    press_in(&mut v, MAIN, keysym::RETURN, &mut ctx);
    assert!(asks_password(&v));
}

#[test]
fn cancel_leaves_the_document_that_was_showing() {
    let mut v = opened(fixture::pages(&[(200, 100), (100, 300)]));
    let mut ctx = test_ctx();
    v.event(MAIN, Event::Focus(true), &mut ctx);
    v.open_picked("/docs/payslip.pdf".into());
    answer(&mut v, &fixture::protected());
    v.event(MAIN, Event::Resized, &mut ctx);
    assert!(asks_password(&v));
    type_password(&mut v, fixture::PASSWORD, &mut ctx);
    assert_eq!(v.lock.tried().as_str(), fixture::PASSWORD);
    let (post, rx) = Poster::channel(repriseapp::waker());
    let late = proto::Opened { pages: vec![(50.0, 50.0)], ..Default::default() };
    post.post(Msg::Opened(Ok((late, Arc::default()))));
    v.opener = Some(Worker::answering(rx));
    v.event(PASSWORD, Event::CloseRequest, &mut ctx);
    assert!(!asks_password(&v));
    assert!(v.error.shown().is_none(), "no box says what Cancel already did");
    v.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(v.page_count(), 2);
    assert_eq!(v.path.as_deref(), Some(Path::new("/docs/manual.pdf")));
}

#[test]
fn a_restored_viewer_opens_its_file_at_the_page_it_showed() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("1:manual.pdf");
    let path = pdf.to_str().unwrap();
    let file = fixture::pages(&[(612, 792); 6]);
    std::fs::write(&pdf, &file).unwrap();
    let start = |arg: &str| {
        let (path, page) = started_with(arg.into());
        let mut v = Viewer::new(Some(path.clone()));
        v.start_at = page.map(|page| (path, page));
        v
    };
    let mut ctx = test_ctx();
    assert_eq!(Viewer::new(None).reopen(MAIN), None, "no file to open");
    let mut v = open_in(start(path), file.clone());
    settle(&mut v, &mut ctx, 1);
    assert_eq!(v.reopen(MAIN).as_deref(), Some(path), "the first page");
    assert_eq!(v.reopen(FIND), None, "only the main window comes back");
    for _ in 0..3 {
        key(&mut v, keysym::RIGHT, false, &mut ctx);
    }
    let arg = v.reopen(MAIN).unwrap();
    assert_eq!(arg, format!("--page=4:{path}"));
    let v = start(&arg);
    assert_eq!(v.reopen(MAIN).as_ref(), Some(&arg), "logged off again before the file opened");
    let mut v = open_in(v, file.clone());
    settle(&mut v, &mut ctx, 1);
    assert_eq!(status(&mut v, &ctx)[0], "Page 4 of 6");
    let mut v = open_in(start(&format!("--page=9:{path}")), file);
    settle(&mut v, &mut ctx, 1);
    assert_eq!(status(&mut v, &ctx)[0], "Page 6 of 6", "past the last page");
    for arg in ["--page=x:/a.pdf", "--page=0:/a.pdf", "/tmp/--page=2:a.pdf"] {
        assert_eq!(started_with(arg.into()), (arg.into(), None), "{arg}");
    }
}
