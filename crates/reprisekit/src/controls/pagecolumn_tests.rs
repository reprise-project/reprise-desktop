use super::*;
use crate::interface::Interface;
use crate::interfaces::theme_for;
use crate::pins::fnv;
use crate::theme::Theme;

const LETTER: (f32, f32) = (612.0, 792.0);
const LANDSCAPE: (f32, f32) = (792.0, 612.0);

#[test]
fn pages_stack_centred_with_margin_and_gap_and_round_their_corners() {
    let col = pages(
        &[(100.0, 200.0), (50.0, 100.0)],
        Spread::One,
        1.5,
        10.0,
        5.0,
    );
    assert_eq!(col.size, (165, 480), "(5+100+5) x (5+200+10+100+5) at 1.5");
    assert_eq!(col.rects[0], Rect::new(8, 8, 150, 300), "7.5 rounds to 8");
    assert_eq!(
        col.rects[1],
        Rect::new(45, 323, 75, 150),
        "centred across the widest: left 30 pt, top 215 pt"
    );
}

#[test]
fn abutting_pages_share_a_row_edge_and_the_column_ends_on_the_last() {
    let col = pages(&[(10.0, 10.3), (10.0, 10.3)], Spread::One, 1.0, 0.0, 0.0);
    assert_eq!(col.rects[0].bottom(), 10);
    assert_eq!(col.rects[1].y, 10, "no row drawn twice or skipped");
    assert_eq!(col.rects[1].bottom(), 21, "20.6 rounds to 21");
    assert_eq!(col.size, (10, 21));
}

#[test]
fn an_empty_column_is_its_margins() {
    let col = pages(&[], Spread::One, 2.0, 10.0, 4.0);
    assert!(col.rects.is_empty());
    assert_eq!(col.size, (16, 16));
}

#[test]
fn thumbs_fit_each_page_into_the_box_and_sit_on_its_foot() {
    let col = thumbs(&[LETTER, LANDSCAPE, (1000.0, 1.0)], 120, 100, 20, 8);
    assert_eq!(
        col.rects[0],
        Rect::new(21, 8, 77, 100),
        "612/792 of 100 is 77"
    );
    assert_eq!(
        col.rects[1],
        Rect::new(10, 136 + 100 - 77, 100, 77),
        "a landscape page is 100 wide and ends on its box's foot"
    );
    assert_eq!(col.rects[2].height, 1, "never under 1 px");
    assert_eq!(col.size, (120, 8 + 3 * (100 + 20 + 8)));
}

#[test]
fn visible_takes_every_page_touching_the_rows_and_none_past_them() {
    let col = pages(&[LETTER; 4], Spread::One, 1.0, 10.0, 10.0);
    let r = &col.rects;
    assert_eq!(visible(&col, 0, 5), 0..0, "the top margin only");
    assert_eq!(visible(&col, 0, 11), 0..1);
    assert_eq!(visible(&col, r[0].bottom() - 1, 1), 0..1);
    assert_eq!(visible(&col, r[0].bottom(), 10), 1..1, "the gap only");
    assert_eq!(visible(&col, r[0].bottom(), 11), 1..2);
    assert_eq!(visible(&col, r[1].y, r[3].y - r[1].y), 1..3);
    assert_eq!(visible(&col, 0, col.size.1), 0..4);
    assert_eq!(visible(&col, col.size.1, 100), 4..4);
    assert_eq!(visible(&col, 500, 0), 0..0, "no rows");
}

#[test]
fn at_finds_a_page_by_its_rect_and_slop_and_the_upper_one_where_slop_overlaps() {
    let col = pages(&[LETTER; 3], Spread::One, 1.0, 10.0, 10.0);
    let r = &col.rects;
    assert_eq!(at(&col, r[1].x, r[1].y, 0), Some(1));
    assert_eq!(at(&col, r[1].right() - 1, r[1].bottom() - 1, 0), Some(1));
    assert_eq!(at(&col, r[1].x, r[1].bottom(), 0), None, "in the gap");
    assert_eq!(at(&col, r[1].x - 1, r[1].y, 0), None);
    assert_eq!(at(&col, r[1].x - 3, r[1].bottom() + 2, 3), Some(1));
    assert_eq!(
        at(&col, r[1].x, r[1].bottom() + 5, 6),
        Some(1),
        "both grown rects hold it"
    );
    assert_eq!(at(&col, r[1].x, r[1].bottom() + 6, 6), Some(2));
    assert_eq!(at(&col, r[1].x, r[2].y - 1, 1), Some(2));
    assert_eq!(at(&col, r[1].x, r[2].y - 2, 1), None);
    assert_eq!(at(&col, 0, 0, 0), None);
}

#[test]
fn fit_width_and_fit_page_take_the_widest_and_tallest_page_with_margins() {
    let sizes = [(100.0, 200.0), (50.0, 250.0)];
    assert_eq!(fit_width(&sizes, Spread::One, 220, 0.0, 5.0), 2.0);
    let col = pages(
        &sizes,
        Spread::One,
        fit_width(&sizes, Spread::One, 220, 0.0, 5.0),
        10.0,
        5.0,
    );
    assert_eq!(col.size.0, 220);
    assert_eq!(
        fit_page(&sizes, Spread::One, (440, 260), 0.0, 5.0),
        1.0,
        "260 over 250 + 10"
    );
    assert_eq!(
        fit_page(&sizes, Spread::One, (110, 1000), 0.0, 5.0),
        1.0,
        "110 over 100 + 10"
    );
    assert_eq!(fit_page(&sizes, Spread::One, (55, 1000), 0.0, 5.0), 0.5);
    assert_eq!(fit_width(&[], Spread::One, 220, 0.0, 5.0), 1.0);
    assert_eq!(fit_page(&sizes, Spread::One, (0, 100), 0.0, 5.0), 1.0);
}

#[test]
fn two_pages_meet_at_the_spine_a_row_as_tall_as_its_taller_page() {
    let sizes = [(100.0, 200.0), (50.0, 100.0), (80.0, 150.0)];
    let col = pages(&sizes, Spread::Two, 1.0, 10.0, 5.0);
    assert_eq!(col.size, (220, 370), "(5+100+10+100+5) x (5+200+10+150+5)");
    assert_eq!(
        col.rects[0],
        Rect::new(5, 5, 100, 200),
        "against the spine at 105"
    );
    assert_eq!(
        col.rects[1],
        Rect::new(115, 5, 50, 100),
        "the gap past the spine, at the top"
    );
    assert_eq!(
        col.rects[2],
        Rect::new(25, 215, 80, 150),
        "the odd last page on the left"
    );
    assert_eq!(
        fit_width(&sizes, Spread::Two, 440, 10.0, 5.0),
        2.0,
        "440 over 220"
    );
    assert_eq!(
        fit_page(&sizes, Spread::Two, (440, 210), 10.0, 5.0),
        1.0,
        "210 over 200 + 10"
    );
}

#[test]
fn a_row_of_two_shows_whole_while_either_page_is_in_view_and_near_picks_by_side() {
    let col = pages(
        &[(100.0, 200.0), (50.0, 100.0), (80.0, 150.0)],
        Spread::Two,
        1.0,
        10.0,
        5.0,
    );
    let r = &col.rects;
    assert_eq!(
        visible(&col, 150, 10),
        0..2,
        "below the short right page, beside the tall left"
    );
    assert_eq!(visible(&col, 205, 10), 2..2, "the gap only");
    assert_eq!(visible(&col, 0, col.size.1), 0..3);
    assert_eq!(at(&col, r[1].x + 1, 150, 0), None, "under the short page");
    assert_eq!(near(&col, r[1].x + 1, 150), Some(1));
    assert_eq!(near(&col, 0, 150), Some(0));
    assert_eq!(near(&col, r[1].x, 207), Some(2), "a row with no right page");
    assert_eq!(near(&col, 0, 9999), Some(2), "past the end, the last row");
    assert_eq!(near(&Column::default(), 0, 0), None);
}

fn looks() -> Vec<(&'static str, Theme)> {
    vec![
        ("Classic", Theme::default()),
        ("Blue", theme_for(Interface::Blue)),
        ("Glass", theme_for(Interface::Glass)),
    ]
}

/// `w` x `h` device px of grey lines on clear, as a page's text would be.
fn lines(w: i32, h: i32) -> Canvas {
    let mut c = Canvas::new(w as u32, h as u32);
    for y in (4..h).step_by(6) {
        c.fill_rect(Rect::new(3, y, w - 6, 2), Color::rgb(0x30, 0x30, 0x40));
    }
    c
}

const PAGE: Rect = Rect::new(10, 10, 40, 52);

/// `draw` on a 70 x 90 logical canvas at scale `s` (a scale-1 canvas of device px) on the
/// look's ground.
fn drawn(
    theme: &Theme,
    s: i32,
    draw: impl FnOnce(&mut Canvas, &Paint, &TextRenderer, u32),
) -> Canvas {
    let theme = theme.scaled(s);
    let p = theme.paint();
    let text = TextRenderer::load(&theme.fonts);
    let mut c = Canvas::new((70 * s) as u32, (90 * s) as u32);
    c.fill_rect(c.bounds(), ground(&p));
    draw(&mut c, &p, &text, theme.fonts.size_px);
    c
}

#[expect(clippy::type_complexity)]
fn page_scenes(
    s: i32,
) -> Vec<(
    &'static str,
    Box<dyn Fn(&mut Canvas, &Paint, &TextRenderer, u32)>,
)> {
    let r = PAGE.scaled(s);
    vec![
        (
            "blank",
            Box::new(move |c, p, _, _| draw_page(c, p, r, None, None)),
        ),
        (
            "picture",
            Box::new(move |c, p, _, _| {
                let pic = lines(r.width + 20, r.height);
                let at = Rect::new(r.x - 10, r.y, pic.width as i32, pic.height as i32);
                draw_page(c, p, r, Some((&pic, at)), None)
            }),
        ),
        (
            "message",
            Box::new(move |c, p, t, px| draw_page(c, p, r, None, Some((t, "Not shown", px)))),
        ),
        (
            "highlight",
            Box::new(move |c, p, _, _| {
                let pic = lines(r.width, r.height);
                draw_page(c, p, r, Some((&pic, r)), None);
                draw_highlight(c, r, &highlight_boxes(r, s));
            }),
        ),
        (
            "hits",
            Box::new(move |c, p, _, _| {
                let pic = lines(r.width, r.height);
                draw_page(c, p, r, Some((&pic, r)), None);
                let [a, b] = highlight_boxes(r, s);
                draw_hits(c, p, r, &[a, b.inset(s)]);
                draw_highlight(c, r, &[Rect::new(r.x + 3 * s, r.y + 30 * s, 12 * s, 7 * s)]);
            }),
        ),
        (
            "stand-in",
            Box::new(move |c, p, _, _| {
                let pic = lines(r.width / 2, r.height / 2);
                draw_page(c, p, r, Some((&pic, r)), None)
            }),
        ),
    ]
}

/// Two lines picked on page `r` at scale `s`, the second reaching past the page's right edge
/// and overlapping the first by a row.
fn highlight_boxes(r: Rect, s: i32) -> [Rect; 2] {
    [
        Rect::new(r.x + 12 * s, r.y + 3 * s, 20 * s, 7 * s),
        Rect::new(r.x + 3 * s, r.y + 9 * s, 50 * s, 7 * s),
    ]
}

#[test]
fn a_highlight_inverts_each_pixel_under_its_boxes_once_and_only_inside_the_page() {
    for s in [1, 2] {
        let r = PAGE.scaled(s);
        let theme = Theme::default();
        let plain = drawn(&theme, s, |c, p, _, _| draw_page(c, p, r, None, None));
        let lit = drawn(&theme, s, |c, p, _, _| {
            draw_page(c, p, r, None, None);
            draw_highlight(c, r, &highlight_boxes(r, s));
        });
        let [a, b] = highlight_boxes(r, s);
        for y in 0..lit.height as i32 {
            for x in 0..lit.width as i32 {
                let under = (a.contains(x, y) || b.contains(x, y)) && r.contains(x, y);
                let want = match under {
                    true => 0xFF00_0000 | (!plain.get(x, y) & 0x00FF_FFFF),
                    false => plain.get(x, y),
                };
                assert_eq!(lit.get(x, y), want, "@{s} ({x}, {y})");
            }
        }
    }
}

#[test]
fn hits_tint_each_pixel_under_their_boxes_once_and_only_inside_the_page() {
    for (name, theme) in looks() {
        for s in [1, 2] {
            let r = PAGE.scaled(s);
            let plain = drawn(&theme, s, |c, p, _, _| draw_page(c, p, r, None, None));
            let lit = drawn(&theme, s, |c, p, _, _| {
                draw_page(c, p, r, None, None);
                draw_hits(c, p, r, &highlight_boxes(r, s));
            });
            let [a, b] = highlight_boxes(r, s);
            let tinted = lit.get(a.x, a.y);
            assert_ne!(tinted, plain.get(a.x, a.y), "{name} @{s}: tinted");
            for y in 0..lit.height as i32 {
                for x in 0..lit.width as i32 {
                    let under = (a.contains(x, y) || b.contains(x, y)) && r.contains(x, y);
                    let want = if under { tinted } else { plain.get(x, y) };
                    assert_eq!(lit.get(x, y), want, "{name} @{s} ({x}, {y})");
                }
            }
        }
    }
}

fn thumb_states() -> [(&'static str, bool, bool); 4] {
    [
        ("plain", false, false),
        ("selected", true, false),
        ("focused", false, true),
        ("selected focused", true, true),
    ]
}

fn thumb(c: &mut Canvas, p: &Paint, t: &TextRenderer, px: u32, s: i32, sel: bool, focus: bool) {
    let r = PAGE.scaled(s);
    let pic = lines(r.width, r.height);
    draw_thumb(c, p, t, px, r, "12", sel, focus, Some((&pic, r)));
}

#[test]
fn page_and_thumb_pins_at_scale_1_and_2() {
    let mut got = Vec::new();
    for (name, theme) in looks() {
        for s in [1, 2] {
            for (scene, draw) in page_scenes(s) {
                got.push((
                    format!("{name} page {scene} {s}"),
                    fnv(&drawn(&theme, s, draw)),
                ));
            }
            for (state, sel, focus) in thumb_states() {
                let c = drawn(&theme, s, |c, p, t, px| thumb(c, p, t, px, s, sel, focus));
                got.push((format!("{name} thumb {state} {s}"), fnv(&c)));
            }
        }
    }
    crate::pins::check("controls/page_column", &got);
}

#[test]
fn a_page_is_white_inside_its_frame_and_its_picture_stays_inside_it() {
    for (name, theme) in looks() {
        for s in [1, 2] {
            let r = PAGE.scaled(s);
            let blank = drawn(&theme, s, |c, p, _, _| draw_page(c, p, r, None, None));
            let solid = Canvas::from_pixels(1, 1, vec![0xFF00_0000]);
            let big = Rect::new(0, 0, 70 * s, 90 * s);
            let black = Canvas::from_pixels(
                big.width as u32,
                big.height as u32,
                vec![solid.pixels[0]; (big.width * big.height) as usize],
            );
            let pictured = drawn(&theme, s, |c, p, _, _| {
                draw_page(c, p, r, Some((&black, big)), None)
            });
            assert_eq!(blank.get(r.x, r.y), 0xFFFF_FFFF, "{name} {s}: paper");
            assert_eq!(pictured.get(r.x, r.y), 0xFF00_0000, "{name} {s}: picture");
            let outside = blank.differing_rect(&pictured);
            assert_eq!(outside, r, "{name} {s}: the picture is cut to the page");
            assert_ne!(
                blank.get(r.x - 1, r.y + r.height / 2),
                blank.get(0, 0),
                "{name} {s}: a frame left of the page"
            );
            assert_ne!(
                blank.get(r.right() + 2 * s, r.bottom() + 2 * s),
                blank.get(0, 0),
                "{name} {s}: a shadow down and right"
            );
            let g = reach(&theme.scaled(s).paint());
            let bound = Rect::new(
                r.x - g.left,
                r.y - g.top,
                r.width + g.left + g.right,
                r.height + g.top + g.bottom,
            );
            let edge = blank.differing_rect(&drawn(&theme, s, |_, _, _, _| ()));
            assert_eq!(
                edge.union(&bound),
                bound,
                "{name} {s}: reach bounds the edge"
            );
        }
    }
}

#[test]
fn a_smaller_picture_stretches_over_its_rect_nearest_pixel() {
    let theme = Theme::default();
    let r = PAGE;
    let pic = lines(r.width / 2, r.height / 2);
    let c = drawn(&theme, 1, |c, p, _, _| {
        draw_page(c, p, r, Some((&pic, r)), None)
    });
    for (x, y) in [(3, 4), (10, 5), (5, 10), (19, 25)] {
        let want = match pic.get(x, y) {
            0 => 0xFFFF_FFFF,
            ink => ink,
        };
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            assert_eq!(
                c.get(r.x + 2 * x + dx, r.y + 2 * y + dy),
                want,
                "picture px ({x}, {y}) covers a 2 x 2 block"
            );
        }
    }
}

#[test]
fn a_page_draws_the_same_device_px_on_a_scaled_canvas() {
    for (name, theme) in looks() {
        let one = drawn(&theme, 2, |c, p, t, px| thumb(c, p, t, px, 2, true, true));
        let theme = theme.scaled(2);
        let p = theme.paint();
        let text = TextRenderer::load(&theme.fonts);
        let mut two = Canvas::with_scale(70, 90, 2);
        two.fill_rect(two.bounds(), ground(&p));
        thumb(&mut two, &p, &text, theme.fonts.size_px, 2, true, true);
        assert_eq!(one.pixels, two.pixels, "{name}");
    }
}

#[test]
fn each_thumb_state_draws_differently() {
    crate::pins::fonts();
    for (name, theme) in looks() {
        let drawn: Vec<Canvas> = thumb_states()
            .iter()
            .map(|&(_, sel, focus)| {
                drawn(&theme, 1, |c, p, t, px| thumb(c, p, t, px, 1, sel, focus))
            })
            .collect();
        for i in 0..drawn.len() {
            for j in i + 1..drawn.len() {
                assert_ne!(
                    drawn[i].pixels, drawn[j].pixels,
                    "{name}: states {i} and {j}"
                );
            }
        }
    }
}

#[test]
fn a_soft_shadow_fades_out_and_classic_keeps_its_scheme_colours() {
    let theme = Theme::default();
    let c = drawn(&theme, 1, |c, p, _, _| draw_page(c, p, PAGE, None, None));
    let cs = &theme.colors;
    assert_eq!(c.get(PAGE.x - 1, PAGE.y + 5), cs.window_frame.argb());
    assert_eq!(
        c.get(PAGE.right() + 2, PAGE.bottom() + 2),
        cs.button_dk_shadow.argb()
    );
    let glass = theme_for(Interface::Glass);
    let c = drawn(&glass, 2, |c, p, _, _| {
        draw_page(c, p, PAGE.scaled(2), None, None)
    });
    let r = PAGE.scaled(2);
    let dark = |x, y| {
        let v = c.get(x, y);
        (v & 0xFF) + (v >> 8 & 0xFF) + (v >> 16 & 0xFF)
    };
    let mid = r.y + r.height / 2;
    let fall: Vec<u32> = (1..14).map(|d| dark(r.right() + 2 + d, mid)).collect();
    assert!(
        fall.windows(2).all(|w| w[0] <= w[1]),
        "lightens outward: {fall:?}"
    );
    assert!(fall[0] < fall[12], "{fall:?}");
    assert_eq!(
        c.get(r.right() + 20, mid),
        c.get(0, 0),
        "gone past its reach"
    );
}

#[test]
fn the_ground_is_the_looks_work_area_or_the_button_shadow() {
    let classic = Theme::default();
    assert_eq!(ground(&classic.paint()), classic.colors.button_shadow);
    let glass = theme_for(Interface::Glass);
    let p = glass.paint();
    let [top, foot] = p.look.style().and_then(|st| st.workspace).unwrap();
    assert_eq!(ground(&p), top.toward(foot, 0x80));
}

#[test]
fn access_names_the_document_and_each_shown_page() {
    let mut tree = Tree::new(access::node(Role::Window, Rect::new(0, 0, 200, 200)));
    let shown = [(2, Rect::new(5, 0, 50, 60)), (3, Rect::new(5, 70, 50, 60))];
    let doc = access(
        &mut tree,
        access::ROOT,
        Rect::new(0, 0, 100, 150),
        "Report",
        &shown,
        |i| format!("Page {}", i + 1),
    );
    let node = tree.get(doc).unwrap();
    assert_eq!(node.role(), Role::Document);
    assert_eq!(node.label(), Some("Report"));
    let kids: Vec<_> = node
        .children()
        .iter()
        .map(|&k| tree.get(k).unwrap())
        .collect();
    assert_eq!(kids.len(), 2);
    assert_eq!(kids[0].role(), Role::Image);
    assert_eq!(kids[0].label(), Some("Page 3"));
    assert_eq!(kids[1].label(), Some("Page 4"));
}

#[test]
fn a_message_stays_dark_on_the_paper_under_a_light_window_text() {
    let g = crate::glass::Settings {
        mode: crate::glass::Mode::Dark,
        ..Default::default()
    };
    let dark = crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
    assert!(dark.colors.window_text.luminance() > 0.5);
    let c = drawn(&dark, 1, |c, p, t, px| {
        draw_page(c, p, PAGE, None, Some((t, "Not shown", px)))
    });
    let darkest = (PAGE.y..PAGE.bottom())
        .flat_map(|y| (PAGE.x..PAGE.right()).map(move |x| (x, y)))
        .map(|(x, y)| c.get(x, y) & 0xFF)
        .min()
        .unwrap();
    assert!(
        darkest < 0x40,
        "dark glyphs on the white page, darkest {darkest:#x}"
    );
}
