use super::*;
use crate::interface::Interface;
use crate::interfaces::theme_for;
use crate::theme::Theme;

use crate::pins::fnv;

/// `w` x `h` with each pixel's red its x and green its y, so a read names where it came from.
fn coded(w: u32, h: u32) -> Canvas {
    let px = (0..w * h)
        .map(|i| 0xFF00_0000 | (i % w) << 16 | (i / w) << 8)
        .collect();
    Canvas::from_pixels(w, h, px)
}

fn at(c: &Canvas, x: u32, y: u32) -> (u32, u32) {
    let p = c.pixels[(y * c.device_size().0 + x) as usize];
    ((p >> 16) & 0xFF, (p >> 8) & 0xFF)
}

fn cm() -> ControlMetrics {
    Theme::default().controls()
}

#[test]
fn fit_shrinks_a_large_picture_to_the_box_and_leaves_a_small_one_at_its_size() {
    assert_eq!(fit_scale((4000, 3000), (400, 400)), 0.1);
    assert_eq!(fit_scale((3000, 4000), (400, 400)), 0.1);
    assert_eq!(fit_scale((100, 50), (400, 400)), 1.0);
    assert_eq!(fit_scale((0, 50), (400, 400)), 1.0);
    let v = ImageView::new((4000, 3000));
    let lay = layout(&v, Rect::new(0, 20, 400, 300), 1, &cm());
    assert_eq!(lay.content, (400, 300));
    assert_eq!((lay.vscroll, lay.hscroll), (None, None));
    assert_eq!(v.origin(&lay), (0, 20));
}

#[test]
fn a_fitted_picture_is_centred_and_at_scale_2_fits_the_device_box() {
    let v = ImageView::new((800, 200));
    let lay = layout(&v, Rect::new(0, 0, 200, 200), 2, &cm());
    assert_eq!(lay.scale, 0.5);
    assert_eq!(lay.content, (400, 100));
    assert_eq!(v.origin(&lay), (0, 150));
    assert_eq!(v.picture_rect(&lay), Rect::new(0, 75, 200, 50));
}

#[test]
fn zoom_steps_walk_the_ladder_and_stop_at_its_ends() {
    assert_eq!(step(1.0, true), 1.5);
    assert_eq!(step(1.0, false), 0.67);
    assert_eq!(step(0.4, true), 0.5);
    assert_eq!(step(0.4, false), 0.33);
    assert_eq!(step(32.0, true), 32.0);
    assert_eq!(step(0.01, false), 0.01);
}

#[test]
fn each_turn_reads_the_pixel_that_lands_there() {
    // A 3x2 picture; the top-left pixel shown after each clockwise turn.
    let size = (3, 2);
    assert_eq!(source_of(0, 0, size, 0), (0, 0));
    assert_eq!(
        source_of(0, 0, size, 1),
        (0, 1),
        "the bottom-left comes to the top"
    );
    assert_eq!(source_of(0, 0, size, 2), (2, 1));
    assert_eq!(source_of(0, 0, size, 3), (2, 0));
    assert_eq!(
        source_of(1, 2, size, 1),
        (2, 0),
        "the shown 2x3's bottom-right"
    );
    assert_eq!(turned(size, 1), (2, 3));
    assert_eq!(turned(size, 2), (3, 2));
}

#[test]
fn render_turns_and_scales_the_picture() {
    let src = coded(4, 2);
    let r = render(&src, 1, (2, 4));
    assert_eq!((r.width, r.height), (2, 4));
    assert_eq!(at(&r, 0, 0), (0, 1));
    assert_eq!(at(&r, 1, 0), (0, 0));
    assert_eq!(at(&r, 1, 3), (3, 0));
    let half = render(&coded(4, 4), 0, (2, 2));
    assert_eq!(
        at(&half, 1, 1),
        (3, 3),
        "the 2x2 box (2..4) averages to 2.5, rounded up"
    );
}

#[test]
fn a_picture_past_the_box_gets_both_bars_and_pans_within_its_size() {
    let mut v = ImageView::new((1000, 600));
    v.zoom = Zoom::Scale(1.0);
    let m = cm();
    let lay = layout(&v, Rect::new(0, 0, 300, 200), 1, &m);
    assert_eq!(lay.view, Rect::new(0, 0, 300 - m.scroll, 200 - m.scroll));
    assert!(lay.vscroll.is_some() && lay.hscroll.is_some());
    assert_eq!(lay.range(), (1000 - 300 + m.scroll, 600 - 200 + m.scroll));
    assert!(v.pan(5000, -50, &lay));
    assert_eq!((v.left, v.top), (lay.range().0, 0));
    assert!(!v.pan(10, 0, &lay), "held at the right edge");
}

#[test]
fn a_wide_picture_gets_only_the_bar_along_the_bottom() {
    let mut v = ImageView::new((1000, 50));
    v.zoom = Zoom::Scale(1.0);
    let lay = layout(&v, Rect::new(0, 0, 300, 200), 1, &cm());
    assert!(lay.hscroll.is_some());
    assert_eq!(lay.vscroll, None);
    let (_, y) = v.origin(&lay);
    assert_eq!(y, (lay.view.height - 50) / 2, "centred down the box");
}

#[test]
fn zooming_at_a_point_keeps_the_picture_under_it() {
    let mut v = ImageView::new((1000, 1000));
    let r = Rect::new(0, 0, 400, 400);
    let lay = layout(&v, r, 1, &cm());
    assert_eq!(lay.scale, 0.4);
    // (100, 100) shows picture px (250, 250).
    v.zoom_to(1.0, Some((100, 100)), &lay);
    let lay = layout(&v, r, 1, &cm());
    let (ox, oy) = v.origin(&lay);
    assert_eq!((100 - ox, 100 - oy), (250, 250));
    v.zoom_step(true, Some((100, 100)), &lay);
    assert_eq!(v.zoom, Zoom::Scale(1.5));
    let lay = layout(&v, r, 1, &cm());
    let (ox, oy) = v.origin(&lay);
    assert_eq!((100 - ox, 100 - oy), (375, 375));
}

#[test]
fn a_zoom_out_past_the_box_centres_the_picture_again() {
    let mut v = ImageView::new((1000, 1000));
    v.zoom = Zoom::Scale(1.0);
    let r = Rect::new(0, 0, 400, 400);
    let lay = layout(&v, r, 1, &cm());
    v.pan(300, 300, &lay);
    v.zoom_to(0.25, Some((10, 10)), &lay);
    let lay = layout(&v, r, 1, &cm());
    assert_eq!((v.left, v.top), (0, 0));
    assert_eq!(v.origin(&lay), (75, 75));
}

#[test]
fn a_turn_swaps_the_shown_size_and_restarts_the_pan() {
    let mut v = ImageView::new((300, 100));
    v.left = 20;
    v.turn(true);
    assert_eq!((v.turns, v.shown_size(), v.left), (1, (100, 300), 0));
    v.turn(false);
    v.turn(false);
    assert_eq!(v.turns, 3);
}

#[test]
fn dragging_the_picture_pans_it_against_the_pointer() {
    let mut v = ImageView::new((1000, 1000));
    v.zoom = Zoom::Scale(1.0);
    let lay = layout(&v, Rect::new(0, 0, 300, 300), 2, &cm());
    assert!(!v.press(100, 100, &lay));
    assert!(v.dragging());
    assert!(v.motion(80, 90, &lay));
    assert_eq!((v.left, v.top), (40, 20), "logical px times the scale");
    v.release();
    assert!(!v.dragging());
    assert!(!v.motion(0, 0, &lay));
}

#[test]
fn the_bars_arrows_step_and_the_thumb_drags() {
    let mut v = ImageView::new((2000, 400));
    v.zoom = Zoom::Scale(1.0);
    let lay = layout(&v, Rect::new(0, 0, 300, 200), 1, &cm());
    let hb = lay.hscroll.expect("a bar along the bottom");
    assert!(v.press(hb.right() - 4, hb.y + 4, &lay));
    assert_eq!(v.left, LINE);
    v.release();
    let (parts, _, _) = span(&v, &lay, Axis::Horizontal).unwrap();
    let t = parts.thumb.unwrap();
    v.press(t.x + 2, t.y + 2, &lay);
    assert!(v.motion(hb.right() + 50, t.y + 2, &lay));
    assert_eq!(v.left, lay.range().0, "dragged past the end holds there");
}

#[test]
fn draw_samples_the_turned_picture_and_prefers_the_rendered_copy() {
    let theme = Theme::default();
    let p = theme.paint();
    let mut v = ImageView::new((4, 2));
    v.zoom = Zoom::Scale(2.0);
    v.turn(true);
    let lay = layout(&v, Rect::new(0, 0, 4, 8), 1, &cm());
    assert_eq!(lay.content, (4, 8));
    let pic = coded(4, 2);
    let mut c = Canvas::new(4, 8);
    let src = Source {
        picture: &pic,
        rendered: None,
    };
    draw(&mut c, &p, &v, src, &lay, Color::rgb(0, 0, 0));
    assert_eq!(at(&c, 0, 0), (0, 1));
    assert_eq!(at(&c, 1, 1), (0, 1), "nearest picture pixel, twice as big");
    assert_eq!(at(&c, 3, 7), (3, 0));
    let mut red = Canvas::new(4, 8);
    red.fill_rect(red.bounds(), Color::rgb(0xFF, 0, 0));
    let src = Source {
        picture: &pic,
        rendered: Some(&red),
    };
    draw(&mut c, &p, &v, src, &lay, Color::rgb(0, 0, 0));
    assert_eq!(c.get(2, 2), 0xFFFF_0000);
}

#[test]
fn a_see_through_picture_shows_a_checker_of_8_px_squares_through_it() {
    let theme = Theme::default();
    let p = theme.paint();
    let (light, dark) = (0xFFFF_FFFF, 0xFFCC_CCCC);
    for s in [1, 2] {
        let v = ImageView::new((20, 20));
        let lay = layout(&v, Rect::new(0, 0, 24, 24), s, &cm());
        let (ox, oy) = v.origin(&lay);
        let mut pic = Canvas::from_pixels(20, 20, vec![0; 400]);
        pic.pixels[0] = 0x8080_0000;
        let mut c = Canvas::with_scale(24, 24, s);
        let src = Source {
            picture: &pic,
            rendered: None,
        };
        draw(&mut c, &p, &v, src, &lay, Color::rgb(0, 0, 0xFF));
        let at = |x: i32, y: i32| c.pixels[((oy + y) * 24 * s + ox + x) as usize];
        assert_eq!(
            at(0, 0),
            0xFFFF_7F7F,
            "half see-through red over the light square"
        );
        assert_eq!(at(s, 0), light, "@{s}");
        assert_eq!(at(8 * s - 1, 8 * s - 1), light, "@{s}");
        assert_eq!(at(8 * s, 0), dark, "@{s}");
        assert_eq!(at(0, 8 * s), dark, "@{s}");
        assert_eq!(at(8 * s, 8 * s), light, "@{s}");
        assert_eq!(
            c.pixels[0], 0xFF00_00FF,
            "the ground stays outside the picture @{s}"
        );
    }
}

#[test]
fn a_caption_is_white_on_a_dark_band_over_any_picture_and_is_pinned() {
    crate::pins::fonts();
    let text = TextRenderer::load(&crate::theme::FontConfig::default());
    let mut got = Vec::new();
    for (name, ground) in [("white", 0xFF), ("black", 0)] {
        for (caption, px) in [("Lake", 14), ("A title far too long for this box", 14)] {
            let mut c = Canvas::new(160, 90);
            let r = c.bounds();
            c.fill_rect(r, Color::rgb(ground, ground, ground));
            draw_caption(&mut c, &text, r, caption, px);
            let row = |y: i32| (0..160).map(move |x| (x, y));
            let light = |(x, y): (i32, i32), c: &Canvas| c.get(x, y) & 0xFF;
            let band = (row(50).chain(row(74))).filter(|&(x, _)| (72..88).contains(&x));
            assert!(band.clone().all(|at| light(at, &c) <= 0x50), "{name}");
            assert!(
                (row(60).chain(row(62))).any(|at| light(at, &c) > 0xE0),
                "{name}: white text"
            );
            assert!(row(20).all(|at| light(at, &c) == u32::from(ground)));
            got.push((format!("{name} {}", caption.len()), fnv(&c)));
        }
    }
    crate::pins::check("controls/image_caption", &got);
    assert_eq!(caption_px((1920, 1080), 12), 30);
    assert_eq!(caption_px((320, 240), 12), 12);
}

#[test]
fn the_view_is_pinned_per_interface_and_scale() {
    let mut got = Vec::new();
    for (name, i) in [
        ("classic", Interface::Classic),
        ("blue", Interface::Blue),
        ("glass", Interface::Glass),
    ] {
        for s in [1, 2] {
            let mut theme = theme_for(i);
            theme.look = theme.look.at_scale(s);
            let p = theme.paint();
            let mut v = ImageView::new((240, 160));
            v.zoom = Zoom::Scale(2.0);
            v.turn(true);
            let lay = layout(&v, Rect::new(0, 0, 160, 120), s, &theme.controls());
            v.pan(30, 40, &lay);
            v.bars.motion(v.bar_at(&lay, 155, 5));
            let pic = coded(240, 160);
            let mut c = Canvas::with_scale(160, 120, s);
            let src = Source {
                picture: &pic,
                rendered: None,
            };
            draw(&mut c, &p, &v, src, &lay, theme.colors.window);
            got.push((format!("{name}@{s}"), fnv(&c)));
        }
    }
    crate::pins::check("controls/image_view", &got);
}

#[test]
fn at_scale_1_5_100_percent_draws_each_picture_pixel_on_one_device_pixel() {
    let mut v = ImageView::new((800, 600));
    v.zoom = Zoom::Scale(1.0);
    let lay = layout_at(&v, Rect::new(0, 30, 600, 420), 2, 1.5, &cm());
    assert_eq!(lay.device_view(), Rect::new(0, 45, 900, 630));
    assert_eq!(lay.content, (800, 600));
    assert_eq!((lay.vscroll, lay.hscroll), (None, None));
    let (ox, oy) = v.origin(&lay);
    assert_eq!((ox, oy), (50, 60));
    assert_eq!(v.picture_rect(&lay), Rect::new(33, 40, 534, 400));
    let pic = coded(800, 600);
    let mut c = Canvas::new(900, 630);
    let src = Source {
        picture: &pic,
        rendered: None,
    };
    draw_pixels(&mut c, &v, src, &lay, Color::rgb(1, 2, 3), (0, 45));
    let (x0, y0) = (ox as u32, (oy - 45) as u32);
    for k in 0..800 {
        assert_eq!(
            at(&c, x0 + k, y0 + 255).0,
            k % 256,
            "column {k} is picture column {k}"
        );
    }
    for k in 0..600 {
        assert_eq!(
            at(&c, x0 + 7, y0 + k).1,
            k % 256,
            "row {k} is picture row {k}"
        );
    }
    assert_eq!(
        c.pixels[0],
        Color::rgb(1, 2, 3).argb(),
        "the ground fills the rest"
    );
}

/// A layer on a half device px is its logical size times the scale, rounded; a scrolled picture
/// fills its last row and column.
#[test]
fn at_scale_1_5_a_scrolled_picture_fills_a_layer_on_a_half_device_px() {
    let mut v = ImageView::new((1000, 800));
    v.zoom = Zoom::Scale(1.0);
    (v.left, v.top) = (300, 200);
    let bar = cm().scroll;
    let lay = layout_at(&v, Rect::new(1, 1, 201 + bar, 151 + bar), 2, 1.5, &cm());
    assert_eq!(lay.view, Rect::new(1, 1, 201, 151));
    let b = lay.device_view();
    assert_eq!(b, Rect::new(2, 2, 302, 227));
    let ground = Color::rgb(1, 2, 3).argb();
    let pic = coded(1000, 800);
    let src = Source {
        picture: &pic,
        rendered: None,
    };
    let mut c = Canvas::new(b.width as u32, b.height as u32);
    draw_pixels(&mut c, &v, src, &lay, Color::rgb(1, 2, 3), (b.x, b.y));
    let px = |x: i32, y: i32| c.pixels[(y * b.width + x) as usize];
    for x in 0..b.width {
        assert_ne!(px(x, b.height - 1), ground, "column {x} of the last row");
    }
    for y in 0..b.height {
        assert_ne!(px(b.width - 1, y), ground, "row {y} of the last column");
    }
}

#[test]
fn at_scale_1_5_a_fitted_picture_reads_its_device_zoom() {
    let v = ImageView::new((1600, 1200));
    let lay = layout_at(&v, Rect::new(0, 0, 600, 420), 2, 1.5, &cm());
    assert_eq!(lay.scale, 0.525);
    assert_eq!(lay.content, (840, 630));
}
