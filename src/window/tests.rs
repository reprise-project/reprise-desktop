#[test]
fn a_batch_draws_each_frame_once_at_the_outer_end() {
    use super::{FrameBatch, WindowId};
    let (a, b) = (WindowId::next(), WindowId::next());
    let mut batch = FrameBatch::default();
    assert!(!batch.put_off(a), "outside a batch a frame draws at once");
    assert!(batch.begin());
    assert!(batch.put_off(a) && batch.put_off(b) && batch.put_off(a));
    assert!(
        !batch.begin(),
        "a nested batch leaves the drawing to the outer one"
    );
    assert!(batch.put_off(b));
    assert_eq!(batch.end(), vec![a, b]);
    assert!(!batch.put_off(a), "the batch is closed after its end");
}

#[test]
fn a_covered_windows_own_resize_asks_for_its_frame_sticking_out() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let w = h.map_toplevel(&mut c, "behind", 300, 200);
    let cov = h.map_toplevel(&mut c, "cover", 300, 200);
    h.state.set_csd(cov.id, true);
    h.roundtrip(&mut c);
    h.state.move_to(w.id, 100, 100);
    let (wx, wy) = h.state.win(w.id).unwrap().client_origin();
    let g = h.state.win(cov.id).unwrap().geom.client;
    h.state.move_to(cov.id, wx - g.x, wy - g.y);
    h.draw_opaque(&mut c, cov, 0xff00_0000);
    h.run_for(600);
    let surf = h.state.win(w.id).unwrap().wl_surface().clone();
    assert_eq!(h.state.scene.outputs_showing(&surf), Some(vec![]));
    crate::backend::take_asks();
    h.draw_self(&mut c, w, 0xff40_4040);
    assert_eq!(
        crate::backend::take_asks(),
        vec![],
        "the covered client draws in place"
    );
    let before = h.state.win(w.id).unwrap().frame_rect();
    h.resize_self(&mut c, w, 200, 150);
    assert_ne!(before, h.state.win(w.id).unwrap().frame_rect());
    let mut asked: Vec<String> = (crate::backend::take_asks().into_iter())
        .map(|(o, _)| o)
        .collect();
    asked.dedup();
    assert_eq!(
        asked,
        ["TEST-1"],
        "the frame sticks out from under the cover"
    );
}

#[test]
fn a_frame_never_starts_above_a_top_bars_foot() {
    use super::below_top_bar;
    use reprisekit::taskbar::Edge;
    let out = crate::raster::Rect::new(0, 0, 800, 600);
    let top = crate::barplace::place(out, Edge::Top, 30);
    assert_eq!(below_top_bar(5, &top), 30);
    assert_eq!(below_top_bar(120, &top), 120);
    let bottom = crate::barplace::place(out, Edge::Bottom, 30);
    assert_eq!(below_top_bar(-4, &bottom), -4);
}

#[test]
fn a_rect_keeps_its_size_when_a_top_bar_pushes_it_down() {
    use super::rect_below_top_bar;
    use crate::raster::Rect;
    use reprisekit::taskbar::Edge;
    let out = Rect::new(0, 0, 800, 600);
    let r = Rect::new(40, 5, 300, 200);
    let top = crate::barplace::place(out, Edge::Top, 30);
    assert_eq!(rect_below_top_bar(r, &top), Rect::new(40, 30, 300, 200));
    let low = Rect::new(40, 90, 300, 200);
    assert_eq!(rect_below_top_bar(low, &top), low);
    for edge in [Edge::Bottom, Edge::Left, Edge::Right] {
        let p = crate::barplace::place(out, edge, 30);
        assert_eq!(rect_below_top_bar(r, &p), r, "{edge:?}");
    }
}

#[test]
fn a_frame_may_start_under_an_auto_hidden_top_bars_reveal_line() {
    use super::below_top_bar;
    use reprisekit::taskbar::Edge;
    let out = crate::raster::Rect::new(0, 0, 800, 600);
    for hide in [0.0, 1.0] {
        let top = crate::barplace::place_hiding(out, Edge::Top, 30, Some(hide));
        assert_eq!(
            below_top_bar(0, &top),
            2,
            "only the reveal line, shown or hidden ({hide})"
        );
    }
}

#[test]
fn molten_stacks_the_shadow_over_the_glass() {
    use super::draw::stack_shadow;
    use crate::compositor::DeskScene;
    use reprisescene::NodeId;
    let mut scene = DeskScene::new();
    let chrome = scene.tree_create(scene.root());
    let shadow = std::array::from_fn(|_| scene.buffer_create(chrome));
    let backdrop = scene.tree_create(chrome);
    let frame: [_; 4] = std::array::from_fn(|_| scene.buffer_create(chrome));
    let ids = |shadow_first: bool| -> Vec<NodeId> {
        let s = shadow.iter().map(|&b| NodeId::from(b));
        let f = frame.iter().map(|&b| NodeId::from(b));
        let b = std::iter::once(NodeId::from(backdrop));
        if shadow_first {
            s.chain(b).chain(f).collect()
        } else {
            b.chain(s).chain(f).collect()
        }
    };
    assert_eq!(
        scene.children(chrome),
        ids(true),
        "made with the shadow lowest"
    );
    stack_shadow(&mut scene, &shadow, backdrop, true);
    assert_eq!(
        scene.children(chrome),
        ids(false),
        "Molten: over the backdrop"
    );
    stack_shadow(&mut scene, &shadow, backdrop, true);
    assert_eq!(scene.children(chrome), ids(false), "again: unchanged");
    stack_shadow(&mut scene, &shadow, backdrop, false);
    assert_eq!(scene.children(chrome), ids(true), "Frosted: under it again");
}

#[test]
fn the_shadow_cache_draws_each_key_once() {
    use super::ShadowCache;
    use reprisekit::glass::shadow;
    use std::rc::Rc;
    let mut cache = ShadowCache::default();
    let a = cache.pieces(1, true, false);
    assert!(
        Rc::ptr_eq(&a, &cache.pieces(1, true, false)),
        "same key: one drawing"
    );
    let keys = [(1, false, false), (2, true, false), (1, true, true)];
    for (scale, active, square) in keys {
        assert!(
            !Rc::ptr_eq(&a, &cache.pieces(scale, active, square)),
            "{scale} {active} {square}: a drawing of its own"
        );
    }
    assert_eq!(cache.0.len(), 4, "four keys, four drawings");
    let sq = cache.pieces(1, true, true);
    for i in 0..8 {
        assert_eq!(
            a[i].pixels,
            shadow::piece(true, i, 1).pixels,
            "rounded piece {i}"
        );
        assert_eq!(
            sq[i].pixels,
            reprisekit::glass::square::shadow_piece(true, i, 1).pixels,
            "square piece {i}"
        );
    }
    let hi = cache.pieces(2, true, false);
    assert_eq!(
        (hi[0].width, hi[0].height),
        (a[0].width * 2, a[0].height * 2),
        "scale 2 draws at twice the size"
    );
}

#[test]
fn x11_geometry_saturates() {
    assert_eq!(super::x11_geometry(10, -20, 300, 200), (10, -20, 300, 200));
    assert_eq!(
        super::x11_geometry(40_000, -40_000, 0, 70_000),
        (i16::MAX, i16::MIN, 1, u16::MAX)
    );
}

#[test]
fn client_extent_stays_within_1_to_32767() {
    assert_eq!(super::client_extent(640, 480), (640, 480));
    assert_eq!(super::client_extent(0, -5), (1, 1));
    assert_eq!(super::client_extent(i32::MAX, 40_000), (32767, 32767));
}

#[test]
fn client_limits_keep_zero_max_unbounded_and_cap_at_32767() {
    let limits = |min, max| super::SizeLimits { min, max };
    assert_eq!(
        super::client_limits((320, 240, 640, 480)),
        limits((320, 240), (Some(640), Some(480)))
    );
    assert_eq!(
        super::client_limits((0, -1, 0, -5)),
        limits((1, 1), (None, None))
    );
    assert_eq!(
        super::client_limits((i32::MAX, i32::MAX, i32::MAX, 40_000)),
        limits((32767, 32767), (Some(32767), Some(32767)))
    );
}

use super::draw::{client_glass_rects, client_holes};
use super::owners::{owner_chain_has, walk_owned};
use super::*;
use crate::raster::Rect;
use crate::theme::Metrics;
use reprisekit::classic::frame::Edges;

#[test]
fn the_frames_glass_leaves_clear_only_the_client_outside_its_blur_region() {
    let client = Rect::new(8, 30, 400, 300);
    assert_eq!(
        client_holes(client, &[]),
        vec![client],
        "no region: the whole client"
    );
    let holes = client_holes(client, &[Rect::new(0, 0, 400, 78)]);
    assert_eq!(holes, vec![Rect::new(8, 108, 400, 222)], "below the band");
    let holes = client_holes(client, &[Rect::new(0, 0, 400, 300)]);
    assert!(holes.is_empty(), "a region over all of it: {holes:?}");
}

/// `w`'s caption strip: its buffer size, and whether its rightmost caption button shows a glyph.
fn caption_strip(h: &crate::harness::Harness, w: WindowId) -> ((i32, i32), bool) {
    let win = h.state.win(w).unwrap();
    let strip = win.geom.strips()[0];
    let size = h.state.scene.buffer_size(win.frame[0]).unwrap();
    let canvas = h.state.scene.buffer_canvas(win.frame[0]).unwrap();
    let b = (win.geom.buttons.iter())
        .filter(|b| !b.is_empty())
        .max_by_key(|b| b.right())
        .unwrap();
    let close = Rect::new(b.x - strip.x, b.y - strip.y, b.width, b.height);
    let mut colours: Vec<u32> = (close.y..close.bottom())
        .flat_map(|y| (close.x..close.right()).map(move |x| (x, y)))
        .filter(|&(x, y)| x < size.w && y < size.h)
        .map(|(x, y)| canvas[(y * size.w + x) as usize])
        .collect();
    colours.sort_unstable();
    colours.dedup();
    ((size.w, size.h), colours.len() > 1)
}

#[test]
fn a_window_wider_than_the_layout_draws_its_whole_caption_across_two_outputs() {
    for look in ["classic", "blue", "glass"] {
        let config =
            crate::config::Config::parse(&format!("[appearance]\ninterface = \"{look}\"\n"))
                .unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        h.add_output("TEST-2", 800, 600, Some((1024, 0)));
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 400, 300);
        h.resize_self(&mut c, t, 2600, 300);
        h.state.move_to(t.id, -1200, 100);
        let strip = h.state.win(t.id).unwrap().geom.strips()[0];
        assert!(
            strip.width > 2600,
            "{look}: the frame is wider than the client"
        );
        let (size, close_drawn) = caption_strip(&h, t.id);
        assert_eq!(
            size,
            (strip.width, strip.height),
            "{look}: the whole caption strip"
        );
        assert!(
            close_drawn,
            "{look}: the button at the window's right end has its glyph"
        );
    }
}

#[test]
fn a_blur_rect_keeps_its_size_past_the_outputs_up_to_16384_device_px_a_side() {
    let wide = [Rect::new(0, 0, 2600, 1400)];
    assert_eq!(client_glass_rects((2600, 1400), &wide, 1), wide);
    assert_eq!(client_glass_rects((2600, 1400), &wide, 2), wide);
    let long = [Rect::new(0, 0, 32767, 78)];
    assert_eq!(
        client_glass_rects((32767, 300), &long, 1),
        [Rect::new(0, 0, 16384, 78)]
    );
    assert_eq!(
        client_glass_rects((32767, 300), &long, 2),
        [Rect::new(0, 0, 8192, 78)]
    );
}

#[test]
fn a_huge_clients_blur_region_is_cut_at_the_bottom_to_16384_by_2048_device_px_in_all() {
    let whole = [Rect::new(0, 0, 32767, 32767)];
    assert_eq!(
        client_glass_rects((32767, 32767), &whole, 1),
        [Rect::new(0, 0, 16384, 2048)]
    );
    assert_eq!(
        client_glass_rects((32767, 32767), &whole, 2),
        [Rect::new(0, 0, 8192, 1024)]
    );
    let rects = client_glass_rects(
        (16384, 4000),
        &[
            Rect::new(0, 3000, 16384, 1000),
            Rect::new(0, 1500, 16384, 1500),
            Rect::new(0, 0, 16384, 1500),
        ],
        1,
    );
    assert_eq!(
        rects,
        [Rect::new(0, 0, 16384, 1500), Rect::new(0, 1500, 16384, 548)],
        "from the top down: the second takes what the first left, the bottom one gets none"
    );
}

#[test]
fn a_blur_rect_is_clipped_to_the_client() {
    let rects = client_glass_rects(
        (400, 300),
        &[
            Rect::new(0, 0, 400, 78),
            Rect::new(390, 290, 50, 50),
            Rect::new(500, 0, 10, 10),
        ],
        1,
    );
    assert_eq!(
        rects,
        vec![Rect::new(0, 0, 400, 78), Rect::new(390, 290, 10, 10)],
        "clipped to the client, the rect outside it dropped"
    );
}

#[test]
fn owner_chain_has_every_owner_up_the_chain_and_no_other() {
    let parent = |w: u32| match w {
        2 => Some(1),
        1 => Some(0),
        _ => None,
    };
    assert!(owner_chain_has(2, 1, parent), "expected 1 to own 2");
    assert!(owner_chain_has(2, 0, parent), "expected 0 to own 2");
    assert!(!owner_chain_has(1, 2, parent), "expected 2 not to own 1");
    assert!(!owner_chain_has(2, 3, parent), "expected 3 not to own 2");
    assert!(
        !owner_chain_has(2, 2, parent),
        "expected 2 not to own itself"
    );
}

#[test]
fn owner_chain_has_ends_on_a_parent_cycle() {
    let parent = |w: u32| Some(if w == 2 { 1 } else { w + 1 });
    assert!(!owner_chain_has(0, 7, parent), "expected 7 not to own 0");
}

#[test]
fn walk_owned_visits_owners_first_and_passes_their_state_down() {
    let kids = |w: usize| match w {
        0 => vec![1, 4],
        1 => vec![2, 3],
        _ => vec![],
    };
    let mut seen = Vec::new();
    walk_owned(0, 0, kids, |w, depth| {
        seen.push((w, depth));
        depth + 1
    });
    assert_eq!(seen, [(1, 0), (2, 1), (3, 1), (4, 0)]);
}

#[test]
fn walk_owned_visits_each_window_of_a_parent_cycle_once() {
    let kids = |w: usize| match w {
        0 => vec![1],
        1 => vec![2],
        _ => vec![0, 1],
    };
    let mut seen = Vec::new();
    walk_owned(0, (), kids, |w, ()| seen.push(w));
    assert_eq!(seen, [1, 2]);
}

#[test]
fn walk_owned_follows_a_100000_deep_chain() {
    let depth = 100_000;
    let mut last = 0;
    walk_owned(
        0,
        (),
        |w: usize| if w < depth { vec![w + 1] } else { vec![] },
        |w, ()| last = w,
    );
    assert_eq!(last, depth);
}

#[test]
fn chrome_follows_ownership_and_size_hints() {
    use reprisekit::classic::frame::{ButtonSet, Chrome};
    let none = DialogTag::None;
    assert_eq!(chrome_for(false, true, true, none), Chrome::WINDOW);
    assert_eq!(chrome_for(true, false, true, none), Chrome::DIALOG);
    let c = chrome_for(true, true, true, none);
    assert_eq!(c.buttons, ButtonSet::Close);
    assert!(c.resizable);
    let c = chrome_for(false, false, true, none);
    assert_eq!(
        c.buttons,
        ButtonSet::MinClose,
        "a fixed-size window has no maximize box"
    );
    assert!(!c.resizable);
    assert!(!chrome_for(false, true, false, none).decorated);
}

#[test]
fn a_tagged_dialog_gets_its_caption_owned_or_not() {
    use reprisekit::classic::frame::Chrome;
    let (help, prompt) = (DialogTag::Help, DialogTag::Prompt);
    assert_eq!(chrome_for(false, false, true, help), Chrome::HELP_DIALOG);
    assert_eq!(chrome_for(true, false, true, help), Chrome::HELP_DIALOG);
    assert!(!chrome_for(false, false, false, help).decorated);
    assert_eq!(chrome_for(false, false, true, prompt), Chrome::PROMPT);
    assert_eq!(chrome_for(true, false, true, prompt), Chrome::PROMPT);
    assert_eq!(DialogTag::from_tag("prompt"), prompt);
    assert_eq!(DialogTag::from_tag("help-dialog"), help);
    assert_eq!(DialogTag::from_tag("dialog"), DialogTag::None);
}

#[test]
fn a_fixed_dialog_has_the_close_box_alone() {
    use reprisekit::classic::frame::{ButtonSet, Chrome};
    let fixed = DialogTag::from_tag("fixed-dialog");
    assert_eq!(fixed, DialogTag::Fixed);
    let c = chrome_for(false, false, true, fixed);
    assert_eq!(c, Chrome::DIALOG);
    assert_eq!(c.buttons, ButtonSet::Close);
}

#[test]
fn cascade_steps_and_wraps() {
    let m = Metrics::default();
    let area = Rect::new(100, 50, 800, 600);
    assert_eq!(cascade_position(0, area, &m), (132, 82));
    assert_eq!(cascade_position(1, area, &m), (156, 106));
    assert_eq!(cascade_position(10, area, &m), (132, 82));
    let small = Rect::new(0, 0, 300, 200);
    let (x, y) = cascade_position(9, small, &m);
    assert!(x < 300 && y + m.caption_height + 2 * m.frame_width <= 200);
}

#[test]
fn cascade_uses_configured_metrics() {
    let m = Metrics {
        cascade_origin: 10,
        cascade_step: 5,
        ..Default::default()
    };
    let area = Rect::new(0, 0, 800, 600);
    assert_eq!(cascade_position(0, area, &m), (10, 10));
    assert_eq!(cascade_position(3, area, &m), (25, 25));
    assert_eq!(cascade_position(10, area, &m), (10, 10));
}

#[test]
fn a_note_without_a_place_opens_top_right_and_steps_down_left() {
    let m = Metrics::default();
    let area = Rect::new(0, 0, 1920, 1050);
    let first = top_right_cascade(None, (200, 200), area, &m);
    assert_eq!(first, (1920 - m.cascade_origin - 200, m.cascade_origin));
    assert_eq!(
        top_right_cascade(Some(first), (200, 200), area, &m),
        (first.0 - m.cascade_step, first.1 + m.cascade_step)
    );
    assert_eq!(
        top_right_cascade(Some((1500, 900)), (200, 200), area, &m),
        first,
        "back at the top right past the bottom"
    );
}

#[test]
fn an_apps_next_window_cascades_from_its_newest_and_wraps_at_the_edge() {
    let m = Metrics::default();
    let area = Rect::new(0, 0, 1920, 1050);
    assert_eq!(cascade_from((300, 200), (640, 480), area, &m), (324, 224));
    assert_eq!(
        cascade_from((1270, 200), (640, 480), area, &m),
        (32, 32),
        "past the right edge"
    );
    assert_eq!(
        cascade_from((300, 560), (640, 480), area, &m),
        (32, 32),
        "past the bottom"
    );
}

#[test]
fn a_remembered_frame_is_kept_inside_the_work_area() {
    let area = Rect::new(1920, 0, 1280, 994);
    assert_eq!(keep_inside((2000, 100), (640, 480), area), (2000, 100));
    assert_eq!(keep_inside((3000, 900), (640, 480), area), (2560, 514));
    assert_eq!(keep_inside((-50, -20), (640, 480), area), (1920, 0));
    assert_eq!(keep_inside((2000, 100), (2000, 480), area), (1920, 100));
    assert_eq!(fit_size((2000, 600), area), (1280, 600));
    assert_eq!(fit_size((800, 1200), area), (800, 994));
}

#[test]
fn a_remembered_frame_reopens_at_the_same_size() {
    let m = Metrics::default();
    let screen = Rect::new(0, 0, 1920, 1080);
    let area = Rect::new(0, 0, 1920, 1050);
    let want = crate::windowrules::Remembered {
        output: "Virtual-1".into(),
        x: 32,
        y: 32,
        width: 831,
        height: 678,
        maximized: false,
        text_size: 100,
        client: false,
        picked: false,
        asked: None,
    }
    .want(true, 100);
    for decorated in [false, true] {
        let chrome = chrome_for(false, true, decorated, DialogTag::None);
        let (w, h) = first_configure_size(&m, &want, OPEN, screen, area, chrome)
            .expect("a remembered frame asks for a size");
        assert_eq!(
            FrameGeometry::layout(&m, w, h, false, chrome).total,
            (831, 678),
            "decorated: {decorated}"
        );
    }
    let csd = chrome_for(false, true, false, DialogTag::None);
    assert_eq!(
        first_configure_size(&m, &want, OPEN, screen, area, csd),
        Some((831, 678))
    );
}

const OPEN: SizeLimits = SizeLimits {
    min: (1, 1),
    max: (None, None),
};

#[test]
fn a_remembered_frame_under_the_minimum_reopens_at_the_minimum() {
    let m = Metrics::default();
    let screen = Rect::new(0, 0, 1920, 1080);
    let area = Rect::new(0, 0, 1920, 1050);
    let remembered = |width, height| {
        crate::windowrules::Remembered {
            output: "Virtual-1".into(),
            x: 32,
            y: 32,
            width,
            height,
            maximized: false,
            text_size: 100,
            client: false,
            picked: false,
            asked: None,
        }
        .want(true, 100)
    };
    let limits = SizeLimits {
        min: (544, 528),
        max: (None, None),
    };
    let csd = chrome_for(false, true, false, DialogTag::None);
    let size = |want| first_configure_size(&m, &want, limits, screen, area, csd);
    assert_eq!(size(remembered(760, 500)), Some((760, 528)));
    assert_eq!(size(remembered(400, 300)), Some((544, 528)));
    assert_eq!(size(remembered(2400, 1400)), Some((1920, 1050)));
    let tall = SizeLimits {
        min: (1100, 1300),
        max: (None, None),
    };
    assert_eq!(
        first_configure_size(&m, &remembered(760, 500), tall, screen, area, csd),
        Some((1100, 1050)),
        "a minimum past the work area opens as tall as the area"
    );
    let decorated = chrome_for(false, true, true, DialogTag::None);
    assert_eq!(
        first_configure_size(&m, &remembered(760, 500), limits, screen, area, decorated)
            .map(|s| s.1),
        Some(528),
        "the minimum is the client's, inside the frame"
    );
}

/// A window growing with the text size past the taskbar moves up as far as it overran; one
/// the user left partly off screen, or one that shrank, stays put.
#[test]
fn a_dialog_centres_on_its_owner() {
    let parent = Rect::new(100, 100, 400, 300);
    let area = Rect::new(0, 0, 1920, 1030);
    assert_eq!(centre_on(parent, (200, 100), area), (200, 200));
}

#[test]
fn a_tool_window_opens_beside_its_owner_where_it_fits() {
    let area = Rect::new(0, 0, 1536, 830);
    let size = (300, 80);
    let middle = Rect::new(448, 200, 640, 480);
    let none = Rect::new(0, 0, 0, 0);
    assert_eq!(
        beside(middle, none, size, area),
        (1088, 200),
        "on the right"
    );
    let right = Rect::new(1000, 200, 536, 480);
    assert_eq!(beside(right, none, size, area), (700, 200), "on the left");
    let wide = Rect::new(0, 300, 1536, 400);
    assert_eq!(beside(wide, none, size, area), (0, 220), "above");
    let full = Rect::new(0, 0, 1536, 830);
    let inner = Rect::new(4, 50, 1528, 776);
    assert_eq!(
        beside(full, inner, size, area),
        (1232, 50),
        "in the top right corner of the client area of a window filling the area"
    );
}

/// A tool window `size` owned by `owner`, and the top right corner of the owner's client area
/// below its menu bar.
fn map_tool_window(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    owner: crate::harness::Toplevel,
    size: (i32, i32),
) -> (Rect, (i32, i32)) {
    let cm = h.state.config.theme.controls();
    let bar = cm.menubar.plain.bar_h.max(cm.menubar.banded.bar_h);
    let o = h.state.win(owner.id).unwrap();
    let corner = (o.x + o.geom.client.right(), o.y + o.geom.client.y + bar);
    let t = h.map_dialog(c, "test.app", Some(owner), super::TOOL_WINDOW_TAG, size);
    (frame(h, t.id), corner)
}

#[test]
fn a_tool_window_of_a_maximized_owner_opens_in_its_client_area_below_the_caption() {
    for look in ["classic", "blue", "glass"] {
        let mut config =
            crate::config::Config::parse(&format!("[appearance]\ninterface = \"{look}\"\n"))
                .unwrap();
        config.remember_windows = false;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let paint = h.map_toplevel(&mut c, "test.app", 400, 300);
        h.state.set_maximized(paint.id, true);
        h.roundtrip(&mut c);
        let (tool, (right, top)) = map_tool_window(&mut h, &mut c, paint, (300, 80));
        assert_eq!((tool.right(), tool.y), (right, top), "{look}");
        let caption = h.state.win(paint.id).unwrap().geom.caption;
        assert!(
            tool.y >= frame(&h, paint.id).y + caption.bottom(),
            "{look}: clear of the caption"
        );
    }
}

#[test]
fn a_tool_window_of_a_maximized_owner_drawing_its_own_frame_opens_below_its_header_bar() {
    let mut h = forgetful();
    let mut c = h.connect();
    let owner = h.map_toplevel(&mut c, "test.app", 400, 300);
    h.state.set_csd(owner.id, true);
    h.state.set_maximized(owner.id, true);
    h.roundtrip(&mut c);
    let o = h.state.win(owner.id).unwrap();
    let (right, top) = (o.x + o.geom.client.right(), o.y + o.geom.client.y);
    let t = h.map_dialog(
        &mut c,
        "test.app",
        Some(owner),
        super::TOOL_WINDOW_TAG,
        (300, 80),
    );
    let tool = frame(&h, t.id);
    assert_eq!(
        (tool.right(), tool.y),
        (right, top + 64),
        "below a header bar at 1.5x text scaling"
    );
}

#[test]
fn a_tool_window_of_a_minimized_owner_opens_beside_its_last_frame() {
    let mut h = forgetful();
    let mut c = h.connect();
    let paint = h.map_toplevel(&mut c, "test.app", 400, 300);
    h.state.move_to(paint.id, 100, 100);
    let last = frame(&h, paint.id);
    h.state.set_minimized(paint.id, true);
    h.roundtrip(&mut c);
    let (tool, _) = map_tool_window(&mut h, &mut c, paint, (300, 80));
    assert_eq!((tool.x, tool.y), (last.right(), last.y));
}

#[test]
fn an_ownerless_dialog_centres_on_the_usable_area() {
    let area = Rect::new(0, 50, 1920, 1000);
    assert_eq!(centre_on(area, (378, 201), area), (771, 449));
}

#[test]
fn a_dialog_is_pushed_back_inside_the_usable_area() {
    let area = Rect::new(0, 0, 1920, 1030);
    let parent = Rect::new(1800, 980, 120, 50);
    let (x, y) = centre_on(parent, (400, 200), area);
    assert!(x + 400 <= area.right(), "x {x} runs off the right");
    assert!(y + 200 <= area.bottom(), "y {y} runs off the bottom");
    let parent = Rect::new(-50, -40, 100, 80);
    let (x, y) = centre_on(parent, (400, 200), area);
    assert_eq!((x, y), (area.x, area.y));
}

#[test]
fn a_dialog_larger_than_the_screen_starts_at_the_corner() {
    let area = Rect::new(0, 0, 300, 200);
    let parent = Rect::new(0, 0, 300, 200);
    assert_eq!(centre_on(parent, (800, 600), area), (area.x, area.y));
}

#[test]
fn a_size_waits_for_the_last_configure_asked_for() {
    use super::place::size_unacked;
    let (s5, s7) = (Some(Serial::from(5)), Some(Serial::from(7)));
    assert!(
        size_unacked(s7, s5),
        "an older size landing leaves the newer one on its way"
    );
    assert!(!size_unacked(s7, s7), "the last size landed");
    assert!(!size_unacked(s7, Some(Serial::from(8))));
    assert!(size_unacked(s7, None), "nothing acked yet");
    assert!(!size_unacked(None, None), "no size asked for");
}

#[test]
fn anchored_position_pins_the_opposite_edge() {
    let right_bottom = (300, 200);
    let a = ResizeAnchor {
        edges: Edges::LEFT,
        right: right_bottom.0,
        bottom: right_bottom.1,
        from: (100, 100),
    };
    assert_eq!(anchored_position(&a, (120, 80), (50, 60)), (180, 60));
    let a = ResizeAnchor {
        edges: Edges::TOP,
        right: right_bottom.0,
        bottom: right_bottom.1,
        from: (100, 100),
    };
    assert_eq!(anchored_position(&a, (120, 80), (50, 60)), (50, 120));
    let a = ResizeAnchor {
        edges: Edges::LEFT | Edges::TOP,
        right: right_bottom.0,
        bottom: right_bottom.1,
        from: (100, 100),
    };
    assert_eq!(anchored_position(&a, (120, 80), (50, 60)), (180, 120));
    let a = ResizeAnchor {
        edges: Edges::RIGHT,
        right: right_bottom.0,
        bottom: right_bottom.1,
        from: (100, 100),
    };
    assert_eq!(anchored_position(&a, (120, 80), (50, 60)), (50, 60));
}

/// The layout rect of a 100x60 menu, and the usable area, once a toplevel asks for it to drop
/// from its client's bottom-left corner (or to open leftwards from its top-left one when
/// `leftwards`) with the taskbar on `edge` and the client 40 (80) px from the usable area's
/// edge: far enough that the menu would fit on the output over the bar.
fn menu_by_the_bar(
    edge: reprisekit::taskbar::Edge,
    leftwards: bool,
) -> (crate::raster::Rect, crate::raster::Rect) {
    use crate::raster::Rect;
    use smithay::desktop::{PopupKind, PopupManager};
    use wayland_protocols::xdg::shell::client::xdg_positioner::{
        Anchor, ConstraintAdjustment, Gravity,
    };
    let mut config = crate::config::Config::default();
    config.taskbar.position = edge;
    let mut h = crate::harness::Harness::with_config(config);
    let out = h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    let area = h.state.usable_area(Some(&out));
    let win = h.state.win(t.id).unwrap();
    let (cx, cy) = win.client_origin();
    let (fx, fy) = (win.x, win.y);
    let (x, y) = if leftwards {
        (area.x + 80 + fx - cx, fy)
    } else {
        (fx, area.y + area.height - 240 + fy - cy)
    };
    h.state.move_to(t.id, x, y);
    h.dispatch();
    h.map_popup_with(&mut c, t, 100, 60, |p| {
        let adjust = ConstraintAdjustment::FlipX
            | ConstraintAdjustment::FlipY
            | ConstraintAdjustment::SlideX
            | ConstraintAdjustment::SlideY;
        if leftwards {
            p.set_anchor_rect(0, 0, 1, 20);
            p.set_anchor(Anchor::TopLeft);
            p.set_gravity(Gravity::BottomLeft);
        } else {
            p.set_anchor_rect(0, 180, 40, 20);
            p.set_anchor(Anchor::BottomLeft);
            p.set_gravity(Gravity::BottomRight);
        }
        p.set_constraint_adjustment(adjust);
    });
    let win = h.state.win(t.id).unwrap();
    let (cx, cy) = win.client_origin();
    let open: Vec<_> = PopupManager::popups_for_surface(win.wl_surface()).collect();
    assert_eq!(open.len(), 1, "the menu is open");
    let PopupKind::Xdg(popup) = &open[0].0 else {
        panic!("an xdg popup");
    };
    let g = popup.with_pending_state(|s| s.geometry);
    let menu = Rect::new(cx + g.loc.x, cy + g.loc.y, g.size.w, g.size.h);
    (menu, area)
}

#[test]
fn a_menu_anchored_on_the_part_of_a_window_over_the_next_screen_opens_there() {
    use crate::raster::Rect;
    use smithay::desktop::{PopupKind, PopupManager};
    use wayland_protocols::xdg::shell::client::xdg_positioner::{
        Anchor, ConstraintAdjustment, Gravity,
    };
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let right = h.output("TEST-2", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    let win = h.state.win(t.id).unwrap();
    let (cx, cy) = win.client_origin();
    let (fx, fy) = (win.x, win.y);
    h.state.move_to(t.id, 1024 - 250 + fx - cx, 200 + fy - cy);
    h.dispatch();
    let (cx, _) = h.state.win(t.id).unwrap().client_origin();
    let pointer = 1024 + 20 - cx;
    h.map_popup_with(&mut c, t, 100, 60, |p| {
        p.set_anchor_rect(pointer, 50, 1, 1);
        p.set_anchor(Anchor::TopLeft);
        p.set_gravity(Gravity::BottomRight);
        p.set_constraint_adjustment(
            ConstraintAdjustment::FlipX
                | ConstraintAdjustment::FlipY
                | ConstraintAdjustment::SlideX
                | ConstraintAdjustment::SlideY,
        );
    });
    let win = h.state.win(t.id).unwrap();
    let (cx, cy) = win.client_origin();
    let open: Vec<_> = PopupManager::popups_for_surface(win.wl_surface()).collect();
    let PopupKind::Xdg(popup) = &open[0].0 else {
        panic!("an xdg popup");
    };
    let g = popup.with_pending_state(|s| s.geometry);
    let menu = Rect::new(cx + g.loc.x, cy + g.loc.y, g.size.w, g.size.h);
    assert_eq!(
        (menu.x, menu.y),
        (1024 + 20, 200 + 50),
        "the menu opens at its anchor on TEST-2: {menu:?} in {:?}",
        h.state.usable_area(Some(&right))
    );
}

#[test]
fn a_menu_dropping_onto_the_bottom_taskbar_opens_above_its_anchor() {
    let (menu, area) = menu_by_the_bar(reprisekit::taskbar::Edge::Bottom, false);
    assert!(area.height < 768, "the taskbar takes a strip: {area:?}");
    assert_eq!(
        menu.y + menu.height,
        area.y + area.height - 60,
        "the menu flips up to end at its anchor's top: {menu:?} in {area:?}"
    );
}

#[test]
fn a_menu_opening_onto_a_left_taskbar_stays_right_of_it() {
    let (menu, area) = menu_by_the_bar(reprisekit::taskbar::Edge::Left, true);
    assert!(area.x >= 20, "the taskbar takes a strip: {area:?}");
    assert!(
        menu.x >= area.x,
        "the menu starts right of the bar at x >= {}: {menu:?}",
        area.x
    );
}

#[test]
fn a_window_as_large_as_its_bounds_opens_wholly_inside_the_work_area() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1280, 720);
    let mut c = h.connect();
    let first = h.map_toplevel(&mut c, "test.a", 300, 200);
    let (bw, bh) = c.side.shells[first.shell].bounds;
    let area = h.state.usable_area(Some(&out));
    for app in ["test.b", "test.c"] {
        let t = h.map_toplevel(&mut c, app, bw, bh);
        let frame = h.state.win(t.id).unwrap().frame_rect();
        assert_eq!(
            (frame.y, frame.bottom()),
            (area.y, area.bottom()),
            "{app}'s frame fills the work area's height"
        );
    }
}

/// Two mapped toplevels on one output with the desktop holding the keyboard; the second's
/// window marked override-redirect when `menu`.
fn behind_the_desktop(
    menu: bool,
) -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    crate::harness::Toplevel,
    crate::harness::Toplevel,
) {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "test.a", 300, 200);
    let b = h.map_toplevel(&mut c, "test.b", 100, 80);
    h.state.focus_desktop();
    assert_eq!(h.state.focused, None);
    if let Some(w) = h.state.win_mut(b.id) {
        w.override_redirect = menu;
    }
    (h, c, a, b)
}

#[test]
fn a_window_closing_without_the_keyboard_leaves_it_where_it_is() {
    for menu in [true, false] {
        let (mut h, mut c, a, b) = behind_the_desktop(menu);
        c.destroy(b);
        h.roundtrip(&mut c);
        assert!(h.state.win(b.id).is_none(), "the window went");
        assert_eq!(h.state.focused, None, "menu {menu}: the desktop keeps it");
        assert!(h.state.win(a.id).is_some());
    }
}

#[test]
fn a_closing_window_with_the_keyboard_hands_it_to_the_top_one() {
    let (mut h, mut c, a, b) = behind_the_desktop(false);
    h.state.focus_window(b.id);
    c.destroy(b);
    h.roundtrip(&mut c);
    assert!(h.state.win(b.id).is_none());
    assert_eq!(h.state.focused, Some(a.id));
}

/// A child whose parent is set before its first commit, as Reprise's programs do, hears its
/// owner's output's bounds while the pointer is on a larger output, so a child sized for the
/// larger one is held inside the work area it opens on.
#[test]
fn a_child_hears_the_bounds_of_its_owners_output() {
    let mut h = crate::harness::Harness::new();
    let small = h.output("TEST-1", 1366, 768);
    let large = h.output("TEST-2", 2560, 1440);
    let mut c = h.connect();
    let owner = h.map_toplevel(&mut c, "test.app", 400, 300);
    let area = h.state.usable_area(Some(&small));
    assert!(area.contains(frame(&h, owner.id).x, frame(&h, owner.id).y));
    let b = h.state.layout_box(Some(&large));
    h.pointer_to(f64::from(b.x + 200), f64::from(b.y + 200));
    let parent = c.side.shells[owner.shell].toplevel.clone();
    let child = h.open_toplevel(&mut c, "test.app", |t| t.set_parent(Some(&parent)));
    let (bw, bh) = c.side.shells[child.shell].bounds;
    assert!(
        bw > 0 && bw <= area.width && bh > 0 && bh <= area.height,
        "bounds {bw}x{bh} inside the owner's work area {area:?}"
    );
}

#[test]
fn a_window_moved_to_an_output_with_another_work_area_hears_its_bounds() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    let first = c.side.shells[t.shell].bounds;
    assert!(
        first.0 > 0 && first.0 < 1024,
        "bounds on the first output: {first:?}"
    );
    let two = h.state.scene.outputs()[1].clone();
    let b = h.state.layout_box(Some(&two));
    h.state.move_to(t.id, b.x + 100, b.y + 100);
    h.roundtrip(&mut c);
    let moved = c.side.shells[t.shell].bounds;
    assert!(
        moved.0 > 1024 && moved.1 > first.1,
        "bounds on the larger output: {moved:?}"
    );
    h.state.move_to(t.id, 100, 100);
    h.roundtrip(&mut c);
    assert_eq!(
        c.side.shells[t.shell].bounds, first,
        "and back on the first"
    );
}

#[test]
fn a_window_hears_new_bounds_when_the_taskbar_moves_or_hides() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    let bottom = c.side.shells[t.shell].bounds;
    let mut cfg = h.state.config.clone();
    cfg.taskbar.position = reprisekit::taskbar::Edge::Left;
    crate::configwatch::reload(&mut h.state, cfg);
    h.roundtrip(&mut c);
    let left = c.side.shells[t.shell].bounds;
    assert!(
        left.0 < bottom.0 && left.1 > bottom.1,
        "a side bar takes width and gives height back: {bottom:?} -> {left:?}"
    );
    let mut cfg = h.state.config.clone();
    cfg.taskbar.auto_hide = true;
    crate::configwatch::reload(&mut h.state, cfg);
    h.roundtrip(&mut c);
    let hidden = c.side.shells[t.shell].bounds;
    assert!(
        hidden.0 > left.0 && hidden.1 == left.1,
        "a hiding bar gives its width back: {left:?} -> {hidden:?}"
    );
}

/// A 1920x1080 output and a toplevel that fills its bounds, as Settings does at 200%.
fn filling_the_bounds() -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    crate::harness::Toplevel,
) {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    let most = c.side.shells[t.shell].bounds.1;
    h.resize_self(&mut c, t, 1000, most);
    (h, c, t)
}

/// Reload `cfg` and return the bounds `t` heard and the client size it took.
fn after_reload(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    t: crate::harness::Toplevel,
    cfg: &str,
) -> (Vec<(i32, i32)>, (i32, i32)) {
    c.side.shells[t.shell].heard.clear();
    crate::configwatch::reload(&mut h.state, crate::config::Config::parse(cfg).unwrap());
    h.roundtrip(c);
    let heard = std::mem::take(&mut c.side.shells[t.shell].heard);
    (heard, h.state.win(t.id).unwrap().client_size())
}

#[test]
fn a_window_filling_its_bounds_is_asked_to_fit_the_smaller_ones_of_a_look_switch() {
    let (mut h, mut c, t) = filling_the_bounds();
    let classic = c.side.shells[t.shell].bounds;
    // A restore leaves the size it sent in the configures after it.
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    h.state.set_maximized(t.id, false);
    h.roundtrip(&mut c);
    assert_eq!(h.state.win(t.id).unwrap().client_size(), (1000, classic.1));
    let (heard, size) = after_reload(&mut h, &mut c, t, "[appearance]\ninterface = \"glass\"\n");
    let glass = c.side.shells[t.shell].bounds;
    assert!(
        glass.1 < classic.1,
        "Glass leaves less height: {classic:?} -> {glass:?}"
    );
    assert_eq!(
        heard,
        [glass],
        "one set of bounds, from the new taskbar and frame"
    );
    assert_eq!(size, (1000, glass.1), "the window shrinks into them");
    let (_, size) = after_reload(&mut h, &mut c, t, "");
    assert_eq!(
        size,
        (1000, classic.1),
        "back under Classic it regrows to its size"
    );
}

#[test]
fn a_window_filling_its_bounds_is_asked_to_fit_them_when_the_taskbar_or_text_grows() {
    for cfg in [
        "[metrics]\ntaskbar_height = 48\n",
        "[accessibility]\ntext_size = 200\n",
    ] {
        let (mut h, mut c, t) = filling_the_bounds();
        let first = c.side.shells[t.shell].bounds;
        let (heard, size) = after_reload(&mut h, &mut c, t, cfg);
        let now = c.side.shells[t.shell].bounds;
        assert!(
            now.1 < first.1,
            "{cfg:?} leaves less height: {first:?} -> {now:?}"
        );
        assert_eq!(heard, [now], "{cfg:?} sends one set of bounds");
        assert_eq!(size, (1000, now.1), "{cfg:?} shrinks the window into them");
    }
}

#[test]
fn a_window_hears_new_bounds_when_its_output_changes_mode_or_scale() {
    use smithay::output::{Mode, Scale};
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    let first = c.side.shells[t.shell].bounds;
    let mode = Mode {
        size: (1920, 1080).into(),
        refresh: 60_000,
    };
    o.change_current_state(Some(mode), None, None, None);
    h.state.update_layout();
    h.roundtrip(&mut c);
    let wide = c.side.shells[t.shell].bounds;
    assert!(
        wide.0 > first.0 && wide.1 > first.1,
        "a larger mode gives larger bounds: {first:?} -> {wide:?}"
    );
    o.change_current_state(None, None, Some(Scale::Fractional(2.0)), None);
    h.state.update_layout();
    h.roundtrip(&mut c);
    let scaled = c.side.shells[t.shell].bounds;
    assert!(
        scaled.0 < first.0 && scaled.1 < first.1,
        "scale 2 halves the work area: {wide:?} -> {scaled:?}"
    );
}

#[test]
fn a_window_reaching_onto_a_125_percent_output_draws_its_frame_and_asks_its_client_at_that_scale() {
    use smithay::output::Scale;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let b = h.output("TEST-2", 1280, 960);
    b.change_current_state(None, None, Some(Scale::Fractional(1.25)), None);
    h.state.update_layout();
    let b_at = reprisescene::output_rect(&b).expect("TEST-2's place").loc;
    assert_eq!((b_at.x, b_at.y), (1024, 0), "TEST-2 right of TEST-1");
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 400, 300);
    let mut moved = |h: &mut crate::harness::Harness, x: i32, y: i32| {
        h.state.move_to(t.id, x, y);
        h.show_frames();
        h.roundtrip(&mut c);
        let frame = h.state.win(t.id).unwrap().frame_target.scale();
        (frame, std::mem::take(&mut c.side.preferred_scales))
    };
    assert_eq!(moved(&mut h, 100, 100).0, 1, "wholly on TEST-1");
    assert_eq!(
        moved(&mut h, b_at.x - 300, 100),
        (2, vec![2]),
        "mostly on TEST-1, a strip on TEST-2"
    );
    assert_eq!(
        moved(&mut h, b_at.x - 310, 120),
        (2, vec![]),
        "a move that keeps both outputs asks for nothing new"
    );
    assert_eq!(moved(&mut h, 100, 100), (1, vec![1]), "back on TEST-1");
}

#[test]
fn a_window_shrunk_by_a_scale_change_stays_inside_the_work_area() {
    use smithay::output::Scale;
    for (w, h_px) in [(1920, 1080), (1366, 768)] {
        for scale in [1.25, 1.5, 2.0] {
            let mut h = crate::harness::Harness::new();
            let o = h.output("TEST-1", w, h_px);
            let mut c = h.connect();
            let t = h.map_toplevel(&mut c, "test.app", 300, 200);
            h.roundtrip(&mut c);
            h.resize_self(&mut c, t, 760, 680);
            h.state.move_to(t.id, 32, 32);
            o.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
            h.state.update_layout();
            h.roundtrip(&mut c);
            let area = h.state.usable_area(Some(&o));
            let r = h.state.win(t.id).unwrap().frame_rect();
            assert!(
                r.x >= area.x
                    && r.y >= area.y
                    && r.right() <= area.right()
                    && r.bottom() <= area.bottom(),
                "{w}x{h_px} at {scale}: frame {r:?} inside work area {area:?}"
            );
        }
    }
}

#[test]
fn a_window_shrunk_by_a_scale_change_grows_back_to_its_size_when_the_scale_returns() {
    use smithay::output::Scale;
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    let (bw, bh) = c.side.shells[t.shell].bounds;
    for size in [(bw, bh), (bw - 40, 300)] {
        h.state.request_size(t.id, size.0, size.1);
        h.roundtrip(&mut c);
        for scale in [2.0, 1.0] {
            o.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
            h.state.update_layout();
            h.roundtrip(&mut c);
        }
        assert_eq!(c.side.shells[t.shell].size, size, "back at scale 1");
    }
}

#[test]
fn a_window_that_sized_itself_keeps_that_size_when_restored() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.state.request_size(t.id, 400, 300);
    h.roundtrip(&mut c);
    assert_eq!(c.side.shells[t.shell].size, (400, 300), "the asked size");
    h.resize_self(&mut c, t, 350, 250);
    h.state.set_minimized(t.id, true);
    h.roundtrip(&mut c);
    h.state.set_minimized(t.id, false);
    h.roundtrip(&mut c);
    assert_eq!(
        c.side.shells[t.shell].size,
        (350, 250),
        "minimize and restore keep the size the program took"
    );
}

#[test]
fn a_client_name_is_read_up_to_1024_chars() {
    use super::{NAME_CAP, capped};
    assert_eq!(NAME_CAP, 1024);
    let long: String = "中".repeat(3000);
    assert_eq!(capped(long).chars().count(), 1024);
    assert_eq!(capped("Notepad".into()), "Notepad");
    assert_eq!(capped("a".repeat(1024)).len(), 1024);
}

#[expect(clippy::field_reassign_with_default)]
fn forgetful() -> crate::harness::Harness {
    let mut config = crate::config::Config::default();
    config.remember_windows = false;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h
}

/// A toplevel from a new client of `h` that runs `ask` before its initial commit, then maps at
/// the size its first configure asked for; that size and the frame it maps with.
fn opened_asking(
    h: &mut crate::harness::Harness,
    ask: impl FnOnce(&wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel),
) -> ((i32, i32), crate::raster::Rect) {
    let mut c = h.connect();
    let t = h.open_toplevel(&mut c, "asker", ask);
    let asked = c.side.shells[t.shell].asked();
    assert!(asked.0 > 0 && asked.1 > 0, "the first configure sizes it");
    h.resize_self(&mut c, t, asked.0, asked.1);
    let frame = h.state.win(t.id).expect("the window").frame_rect();
    (asked, frame)
}

#[test]
fn a_toplevel_asking_to_open_maximized_is_sized_to_the_work_area_with_nothing_remembered() {
    let mut h = forgetful();
    let (_, frame) = opened_asking(&mut h, |t| t.set_maximized());
    let out = h.state.first_output().expect("an output");
    assert_eq!(frame, h.state.usable_area(Some(&out)));
}

#[test]
fn a_toplevel_without_a_decoration_asking_to_open_maximized_is_first_asked_for_the_whole_work_area()
{
    let mut h = forgetful();
    let mut c = h.connect();
    let t = h.open_toplevel(&mut c, "adw", |t| t.set_maximized());
    let first = c.side.shells[t.shell].asked();
    let out = h.state.first_output().expect("an output");
    let area = h.state.usable_area(Some(&out));
    assert_eq!(
        first,
        (area.width, area.height),
        "it maps with no frame, so no caption is held back"
    );
    h.resize_self(&mut c, t, first.0, first.1);
    assert!(h.state.win(t.id).is_some_and(|w| w.csd));
    assert_eq!(c.side.shells[t.shell].asked(), first, "no second size");
}

#[test]
fn a_toplevel_asking_to_open_fullscreen_is_sized_to_the_screen_with_nothing_remembered() {
    let mut h = forgetful();
    let (asked, frame) = opened_asking(&mut h, |t| t.set_fullscreen(None));
    assert_eq!(asked, (1024, 768));
    assert_eq!(frame, crate::raster::Rect::new(0, 0, 1024, 768));
}

#[test]
fn a_toplevel_asking_to_maximize_after_its_initial_commit_is_sized_to_the_work_area() {
    let mut h = forgetful();
    let mut c = h.connect();
    let t = h.open_toplevel(&mut c, "asker", |_| {});
    c.side.shells[t.shell].toplevel.set_maximized();
    h.roundtrip(&mut c);
    let asked = c.side.shells[t.shell].asked();
    h.resize_self(&mut c, t, asked.0, asked.1);
    let out = h.state.first_output().expect("an output");
    assert_eq!(
        h.state.win(t.id).expect("the window").frame_rect(),
        h.state.usable_area(Some(&out))
    );
}

#[test]
fn a_toplevel_that_takes_back_its_maximize_before_mapping_is_left_its_own_size() {
    let mut h = forgetful();
    let mut c = h.connect();
    let t = h.open_toplevel(&mut c, "asker", |t| t.set_maximized());
    c.side.shells[t.shell].toplevel.unset_maximized();
    h.roundtrip(&mut c);
    assert_eq!(c.side.shells[t.shell].asked(), (0, 0));
}

#[test]
fn a_fixed_size_toplevel_asking_to_open_maximized_is_refused_and_sized_to_its_fixed_size() {
    use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as Xdg;
    let mut h = forgetful();
    let mut c = h.connect();
    let t = h.open_toplevel(&mut c, "fixed", |t| {
        t.set_min_size(300, 200);
        t.set_max_size(300, 200);
        t.set_maximized();
    });
    assert_eq!(c.side.shells[t.shell].asked(), (300, 200));
    let xdg = h
        .state
        .win(t.id)
        .and_then(|w| w.xdg())
        .expect("an xdg toplevel");
    assert!(
        !xdg.with_pending_state(|s| s.states.contains(Xdg::Maximized)),
        "the configure does not say maximized"
    );
}

/// A toplevel that asked for a state before its initial commit, mapped at the size its first
/// configure asked for, then taking the state back with `undo`; the size it is asked for after.
fn restored_after_asking(
    ask: impl FnOnce(&wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel),
    undo: impl FnOnce(&wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel),
) -> (i32, i32) {
    let mut h = forgetful();
    let mut c = h.connect();
    let t = h.open_toplevel(&mut c, "asker", ask);
    let asked = c.side.shells[t.shell].asked();
    h.resize_self(&mut c, t, asked.0, asked.1);
    undo(&c.side.shells[t.shell].toplevel);
    h.roundtrip(&mut c);
    let win = h.state.win(t.id).expect("the window");
    assert!(!win.maximized && !win.fullscreen);
    c.side.shells[t.shell].asked()
}

#[test]
fn a_window_that_opened_maximized_at_its_own_request_picks_its_size_when_restored() {
    let size = restored_after_asking(|t| t.set_maximized(), |t| t.unset_maximized());
    assert_eq!(size, (0, 0));
}

#[test]
fn a_window_that_opened_fullscreen_at_its_own_request_picks_its_size_when_restored() {
    let size = restored_after_asking(|t| t.set_fullscreen(None), |t| t.unset_fullscreen());
    assert_eq!(size, (0, 0));
}

/// [`forgetful`] with an 800x600 TEST-2 right of TEST-1, and a client that bound both.
fn screens_bound() -> (crate::harness::Harness, crate::harness::TestClient) {
    let mut h = forgetful();
    h.output("TEST-2", 800, 600);
    let c = h.connect();
    assert_eq!(c.outputs().len(), 2);
    (h, c)
}

const TEST_2: crate::raster::Rect = crate::raster::Rect::new(1024, 0, 800, 600);

fn shown(h: &crate::harness::Harness, t: crate::harness::Toplevel) -> crate::raster::Rect {
    h.state.win(t.id).expect("the window").frame_rect()
}

#[test]
fn a_window_asking_for_fullscreen_on_an_output_fills_that_output() {
    let (mut h, mut c) = screens_bound();
    let t = h.map_toplevel(&mut c, "asker", 300, 200);
    let second = c.outputs()[1].clone();
    c.side.shells[t.shell]
        .toplevel
        .set_fullscreen(Some(&second));
    h.roundtrip(&mut c);
    assert_eq!(shown(&h, t), TEST_2);
}

#[test]
fn a_toplevel_asking_to_open_fullscreen_on_an_output_is_sized_to_and_opens_on_it() {
    let (mut h, mut c) = screens_bound();
    let second = c.outputs()[1].clone();
    let t = h.open_toplevel(&mut c, "asker", |t| t.set_fullscreen(Some(&second)));
    assert_eq!(c.side.shells[t.shell].asked(), (800, 600));
    h.resize_self(&mut c, t, 800, 600);
    assert_eq!(shown(&h, t), TEST_2);
}

#[test]
fn leaving_fullscreen_on_another_output_puts_the_window_back() {
    let (mut h, mut c) = screens_bound();
    let t = h.map_toplevel(&mut c, "asker", 300, 200);
    h.state.move_to(t.id, 100, 120);
    let before = shown(&h, t);
    let second = c.outputs()[1].clone();
    c.side.shells[t.shell]
        .toplevel
        .set_fullscreen(Some(&second));
    h.roundtrip(&mut c);
    c.side.shells[t.shell].toplevel.unset_fullscreen();
    h.roundtrip(&mut c);
    assert_eq!(shown(&h, t), before);
}

/// A 300x200 window near the right and bottom edges of a 1024x768 output, so a frame at its
/// origin at the full output's size sticks out of it.
fn near_the_far_corner(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
) -> (crate::harness::Toplevel, Rect) {
    h.output("TEST-1", 1024, 768);
    let t = h.map_toplevel(c, "test.app", 300, 200);
    h.state.move_to(t.id, 700, 500);
    h.roundtrip(c);
    (t, h.state.win(t.id).expect("window").frame_rect())
}

#[test]
fn a_window_near_the_far_corner_leaves_fullscreen_where_it_was() {
    let mut h = crate::harness::Harness::new();
    let mut c = h.connect();
    let (t, before) = near_the_far_corner(&mut h, &mut c);
    c.side.shells[t.shell].toplevel.set_fullscreen(None);
    h.roundtrip(&mut c);
    c.side.shells[t.shell].toplevel.unset_fullscreen();
    h.roundtrip(&mut c);
    assert_eq!(h.state.win(t.id).expect("window").frame_rect(), before);
}

#[test]
fn a_window_near_the_far_corner_is_restored_from_maximized_where_it_was() {
    let mut h = crate::harness::Harness::new();
    let mut c = h.connect();
    let (t, before) = near_the_far_corner(&mut h, &mut c);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    h.state.set_maximized(t.id, false);
    h.roundtrip(&mut c);
    assert_eq!(h.state.win(t.id).expect("window").frame_rect(), before);
}

#[test]
fn an_x11_window_near_the_far_corner_leaves_fullscreen_where_it_was() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1024, 768);
    let Some(x) = h.connect_x11() else {
        return;
    };
    let t = h.map_x11(&x, "test.app", 300, 200);
    h.state.move_to(t, 700, 500);
    h.x11_settle(t);
    let before = h.state.win(t).expect("window").frame_rect();
    for on in [true, false] {
        h.state.set_fullscreen(t, on);
        // Xwayland draws the new size once its last frame is answered.
        h.show_frames();
        crate::backend::send_frame_callbacks(&mut h.state, &out);
        h.x11_settle(t);
    }
    assert_eq!(h.state.win(t).expect("window").frame_rect(), before);
}

#[test]
fn a_maximized_window_leaving_fullscreen_on_another_output_is_maximized_where_it_was() {
    let (mut h, mut c) = screens_bound();
    let t = h.map_toplevel(&mut c, "asker", 300, 200);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    let before = shown(&h, t);
    let second = c.outputs()[1].clone();
    c.side.shells[t.shell]
        .toplevel
        .set_fullscreen(Some(&second));
    h.roundtrip(&mut c);
    assert_eq!(shown(&h, t), TEST_2);
    c.side.shells[t.shell].toplevel.unset_fullscreen();
    h.roundtrip(&mut c);
    assert_eq!(shown(&h, t), before);
}

#[test]
fn fullscreen_on_an_output_that_went_fills_the_windows_own_output() {
    let (mut h, mut c) = screens_bound();
    let t = h.map_toplevel(&mut c, "asker", 300, 200);
    let two = h.state.scene.outputs()[1].clone();
    h.state.scene.remove_output(&two);
    h.state.output_removed(&two);
    let second = c.outputs()[1].clone();
    c.side.shells[t.shell]
        .toplevel
        .set_fullscreen(Some(&second));
    h.roundtrip(&mut c);
    assert_eq!(shown(&h, t), crate::raster::Rect::new(0, 0, 1024, 768));
}

fn unmap_self(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    t: crate::harness::Toplevel,
) {
    let surface = c.side.shells[t.shell].surface.clone();
    surface.attach(None, 0, 0);
    surface.commit();
    h.roundtrip(c);
    c.side.shells[t.shell].size = (0, 0);
    surface.commit();
    h.roundtrip(c);
}

#[test]
fn a_window_that_hides_and_shows_again_comes_back_where_it_was() {
    let mut h = forgetful();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.state.move_to(t.id, 317, 211);
    unmap_self(&mut h, &mut c, t);
    assert!(!h.state.win(t.id).unwrap().mapped, "a null buffer unmaps");
    h.resize_self(&mut c, t, 300, 200);
    let win = h.state.win(t.id).unwrap();
    assert!(win.mapped);
    assert_eq!((win.x, win.y), (317, 211), "the frame keeps its place");
}

#[test]
fn a_window_shown_again_on_another_desktop_takes_its_open_dialog_there() {
    let mut h = forgetful();
    h.state.set_desktop_count(3);
    let mut c = h.connect();
    let owner = h.map_toplevel(&mut c, "test.app", 300, 200);
    let d = h.map_dialog(&mut c, "test.app", Some(owner), "", (200, 100));
    h.state.move_to_desktop(&[owner.id], 2);
    unmap_self(&mut h, &mut c, owner);
    h.resize_self(&mut c, owner, 300, 200);
    assert_eq!(h.state.desktop_of(owner.id), Some(0), "shown on desktop 1");
    c.destroy(owner);
    h.roundtrip(&mut c);
    assert_eq!(h.state.desktop_of(d.id), Some(0), "the dialog stays there");
}

#[test]
fn a_window_hidden_on_an_output_that_goes_comes_back_on_one_that_stays() {
    let mut h = forgetful();
    let two = h.output("TEST-2", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    let b = h.state.layout_box(Some(&two));
    h.state.move_to(t.id, b.x + 400, b.y + 300);
    unmap_self(&mut h, &mut c, t);
    h.state.scene.remove_output(&two);
    h.state.output_removed(&two);
    h.resize_self(&mut c, t, 300, 200);
    let one = h.state.scene.outputs()[0].clone();
    let area = h.state.usable_area(Some(&one));
    let r = h.state.win(t.id).unwrap().frame_rect();
    assert!(
        area.contains(r.x + r.width / 2, r.y + r.height / 2),
        "the frame {r:?} lands inside TEST-1's {area:?}"
    );
}

#[test]
fn a_maximized_window_hidden_on_a_larger_output_that_goes_restores_to_a_frame_that_fits() {
    let mut h = forgetful();
    let two = h.output("TEST-2", 2560, 1440);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.resize_self(&mut c, t, 1800, 1100);
    let b = h.state.layout_box(Some(&two));
    h.state.move_to(t.id, b.x + 100, b.y + 100);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    unmap_self(&mut h, &mut c, t);
    h.state.scene.remove_output(&two);
    h.state.output_removed(&two);
    h.resize_self(&mut c, t, 300, 200);
    h.roundtrip(&mut c);
    let one = h.state.scene.outputs()[0].clone();
    let area = h.state.usable_area(Some(&one));
    let win = h.state.win(t.id).unwrap();
    assert!(win.maximized, "the window maps maximized again");
    let saved = win.saved.expect("a frame to restore to");
    assert!(
        saved.width <= area.width && saved.height <= area.height,
        "the restore frame {saved:?} fits TEST-1's {area:?}"
    );
}

#[test]
fn a_maximized_window_hidden_while_its_output_shrinks_restores_to_a_frame_that_fits() {
    use smithay::output::Mode;
    let mut h = forgetful();
    let o = h.state.scene.outputs()[0].clone();
    let mode = |w: i32, h: i32| Mode {
        size: (w, h).into(),
        refresh: 60_000,
    };
    o.change_current_state(Some(mode(3840, 2160)), None, None, None);
    h.state.update_layout();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.resize_self(&mut c, t, 2500, 1500);
    h.state.move_to(t.id, 100, 100);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    unmap_self(&mut h, &mut c, t);
    o.change_current_state(Some(mode(1920, 1080)), None, None, None);
    h.state.update_layout();
    h.resize_self(&mut c, t, 300, 200);
    h.roundtrip(&mut c);
    let area = h.state.usable_area(Some(&o));
    let saved = h
        .state
        .win(t.id)
        .unwrap()
        .saved
        .expect("a frame to restore to");
    assert!(
        area.contains(saved.x, saved.y)
            && saved.right() <= area.right()
            && saved.bottom() <= area.bottom(),
        "the restore frame {saved:?} fits TEST-1's {area:?}"
    );
}

#[test]
fn undocking_rescues_a_window_whose_centre_was_on_the_gone_screen() {
    let mut h = crate::harness::Harness::new();
    let a = h.output("A-1", 1920, 1080);
    let b = h.output("B-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 1000, 400);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    h.state.set_maximized(t.id, false);
    h.roundtrip(&mut c);
    assert!(h.state.win(t.id).unwrap().size_serial.is_some());
    h.state.move_to(t.id, 1910, 300);
    h.roundtrip(&mut c);
    h.state.scene.remove_output(&b);
    h.state.output_removed(&b);
    h.roundtrip(&mut c);
    let r = h.state.win(t.id).unwrap().frame_rect();
    let area = h.state.layout_box(Some(&a));
    assert!(
        area.contains(r.x + r.width / 2, r.y + r.height / 2),
        "the frame {r:?} is centred on A-1's {area:?}"
    );
}

#[test]
fn a_press_and_release_on_a_border_clears_the_anchor() {
    released_border_clears_the_anchor(false);
}

#[test]
fn an_x11_size_landing_before_the_release_clears_the_anchor() {
    released_border_clears_the_anchor(true);
}

#[test]
fn escape_on_an_x11_keyboard_size_with_no_arrow_clears_the_anchor() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1920, 1080);
    let Some(x) = h.connect_x11() else {
        return;
    };
    let t = h.map_x11(&x, "test.app", 400, 300);
    h.x11_settle(t);
    h.state.begin_key_size(t);
    assert!(h.state.interaction.is_resize_of(t), "Size sizes");
    h.state.cancel_interaction();
    h.x11_settle(t);
    assert_eq!(h.state.win(t).unwrap().resize_anchor, None);
}

/// A window on B-1 pressed and released on its right border: an xdg toplevel with no motion, or
/// for `x11` an X11 window dragged wider whose size lands before the release. Then B-1 goes.
fn released_border_clears_the_anchor(x11: bool) {
    use crate::harness::LEFT;
    let mut h = crate::harness::Harness::new();
    let a = h.output("A-1", 1920, 1080);
    let b = h.output("B-1", 1920, 1080);
    let mut c = h.connect();
    let (t, _x) = if x11 {
        let Some(x) = h.connect_x11() else {
            return;
        };
        let t = h.map_x11(&x, "test.app", 400, 300);
        h.state.move_to(t, 2400, 300);
        h.x11_settle(t);
        (t, Some(x))
    } else {
        let t = h.map_toplevel(&mut c, "test.app", 400, 300).id;
        h.state.move_to(t, 2400, 300);
        h.roundtrip(&mut c);
        (t, None)
    };
    let r = h.state.win(t).unwrap().frame_rect();
    let (px, py) = (f64::from(r.right() - 1), f64::from(r.y + r.height / 2));
    h.pointer_to(px, py);
    h.button(LEFT, true);
    assert!(
        h.state.interaction.is_resize_of(t),
        "the border press sizes"
    );
    if x11 {
        h.pointer_to(px + 40.0, py);
        // Xwayland draws the new size once its last frame is answered.
        h.show_frames();
        crate::backend::send_frame_callbacks(&mut h.state, &b);
        h.x11_settle(t);
        assert_eq!(h.state.win(t).unwrap().frame_rect().width, r.width + 40);
    }
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    assert_eq!(h.state.win(t).unwrap().resize_anchor, None);
    h.state.scene.remove_output(&b);
    h.state.output_removed(&b);
    h.roundtrip(&mut c);
    let r = h.state.win(t).unwrap().frame_rect();
    let area = h.state.layout_box(Some(&a));
    assert!(
        area.contains(r.x + r.width / 2, r.y + r.height / 2),
        "the frame {r:?} is centred on A-1's {area:?}"
    );
}

#[test]
fn a_window_rescued_by_an_unplug_goes_back_when_the_screen_comes_back() {
    let mut h = crate::harness::Harness::new();
    h.output("A-1", 1920, 1080);
    let b = h.output("B-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 400, 300);
    h.roundtrip(&mut c);
    h.state.move_to(t.id, 2400, 300);
    let before = h.state.win(t.id).unwrap().frame_rect();
    h.state.scene.remove_output(&b);
    h.state.output_removed(&b);
    h.roundtrip(&mut c);
    assert_ne!(
        h.state.win(t.id).unwrap().frame_rect(),
        before,
        "rescued onto A-1"
    );
    h.output("B-1", 1920, 1080);
    h.roundtrip(&mut c);
    assert_eq!(
        h.state.win(t.id).unwrap().frame_rect(),
        before,
        "back on B-1 where it was"
    );
}

/// A 300x200 window framed at (1500, 600) on a 1920x1080 TEST-1, rescued by scale 2, with the
/// frame it had before.
fn rescued_by_scale_2() -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    WindowId,
    smithay::output::Output,
    Rect,
) {
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    h.state.move_to(t.id, 1500, 600);
    let before = h.state.win(t.id).unwrap().frame_rect();
    set_scale(&mut h, &mut c, &o, 2.0);
    let r = h.state.win(t.id).unwrap().frame_rect();
    assert!(
        h.state.centre_on_an_output(r),
        "at scale 2 the frame {r:?} is rescued onto TEST-1"
    );
    (h, c, t.id, o, before)
}

fn set_scale(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    o: &smithay::output::Output,
    scale: f64,
) {
    let scale = smithay::output::Scale::Fractional(scale);
    o.change_current_state(None, None, Some(scale), None);
    h.state.update_layout();
    h.roundtrip(c);
}

#[test]
fn a_rescued_window_goes_back_to_its_place_when_the_scale_returns() {
    let (mut h, mut c, t, o, before) = rescued_by_scale_2();
    set_scale(&mut h, &mut c, &o, 3.0);
    set_scale(&mut h, &mut c, &o, 1.0);
    assert_eq!(
        h.state.win(t).unwrap().frame_rect(),
        before,
        "back at scale 1 the frame is where it was before the rescues"
    );
}

#[test]
fn a_rescued_window_moved_since_stays_where_it_was_moved() {
    let (mut h, mut c, t, o, _) = rescued_by_scale_2();
    h.state.move_to(t, 100, 100);
    set_scale(&mut h, &mut c, &o, 1.0);
    let r = h.state.win(t).unwrap().frame_rect();
    assert_eq!((r.x, r.y), (100, 100), "the frame stays at the moved place");
}

#[test]
fn a_rescued_window_sized_since_stays_where_it_was_put() {
    let (mut h, mut c, t, o, _) = rescued_by_scale_2();
    let put = h.state.win(t).unwrap().frame_rect();
    let (x, y) = (f64::from(put.x + 50), f64::from(put.bottom() - 1));
    h.pointer_to(x, y);
    h.state.begin_resize(t, Edges::BOTTOM);
    h.pointer_to(x, y - 20.0);
    h.roundtrip(&mut c);
    h.state.end_interaction();
    h.roundtrip(&mut c);
    assert_eq!(h.state.win(t).unwrap().frame_rect().height, put.height - 20);
    set_scale(&mut h, &mut c, &o, 1.0);
    let r = h.state.win(t).unwrap().frame_rect();
    assert_eq!(
        (r.x, r.y),
        (put.x, put.y),
        "the frame stays at the rescued place"
    );
}

/// A 1200x500 window framed at (300, 100) on a 1920x1080 TEST-1, shrunk and nudged inside by
/// scale 2, with the frame it had before.
fn nudged_by_scale_2() -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    WindowId,
    smithay::output::Output,
    Rect,
) {
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    h.resize_self(&mut c, t, 1200, 500);
    h.state.move_to(t.id, 300, 100);
    let before = h.state.win(t.id).unwrap().frame_rect();
    set_scale(&mut h, &mut c, &o, 2.0);
    let r = h.state.win(t.id).unwrap().frame_rect();
    assert!(
        r.x < before.x && r.width < before.width,
        "at scale 2 the frame {r:?} is shrunk and nudged left of {before:?}"
    );
    (h, c, t.id, o, before)
}

/// Output TEST-1 (1920x1080, beside TEST-2 when `two`) going to 1920x900, with a 800x400 client
/// framed at `at`: its frame before and after.
fn height_narrowed(two: bool, at: (i32, i32)) -> (Rect, Rect) {
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1920, 1080);
    if two {
        h.output("TEST-2", 1920, 1080);
    }
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    h.resize_self(&mut c, t, 800, 400);
    h.state.move_to(t.id, at.0, at.1);
    h.state.refresh_bounds(t.id);
    h.roundtrip(&mut c);
    let before = h.state.win(t.id).unwrap().frame_rect();
    let mode = smithay::output::Mode {
        size: (1920, 900).into(),
        refresh: 60_000,
    };
    o.change_current_state(Some(mode), None, None, None);
    h.state.update_layout();
    h.roundtrip(&mut c);
    (before, h.state.win(t.id).unwrap().frame_rect())
}

#[test]
fn a_window_half_off_the_left_edge_keeps_its_x_when_only_the_height_narrows() {
    let (before, after) = height_narrowed(false, (-300, 600));
    assert_eq!(after.x, before.x, "x stays at -300");
    assert!(after.y < before.y, "{after:?} moved up from {before:?}");
}

#[test]
fn a_window_across_two_outputs_keeps_its_x_when_one_narrows_in_height() {
    let (before, after) = height_narrowed(true, (1500, 600));
    assert_eq!(after.x, before.x, "x stays at 1500, across both outputs");
    assert!(after.y < before.y, "{after:?} moved up from {before:?}");
}

#[test]
fn a_window_that_grew_out_of_the_work_area_goes_back_once_it_shrinks() {
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    h.resize_self(&mut c, t, 900, 450);
    h.state.move_to(t.id, 940, 544);
    let before = h.state.win(t.id).unwrap().frame_rect();
    h.resize_self(&mut c, t, 1800, 900);
    let area = h.state.usable_area(Some(&o));
    let r = h.state.win(t.id).unwrap().frame_rect();
    assert!(
        r.right() <= area.right() && r.bottom() <= area.bottom(),
        "the grown frame {r:?} is inside the work area {area:?}"
    );
    h.resize_self(&mut c, t, 900, 450);
    assert_eq!(
        h.state.win(t.id).unwrap().frame_rect(),
        before,
        "shrunk back, the frame is at (940, 544) again"
    );
}

#[test]
fn a_window_over_the_taskbar_keeps_its_overhang_above_a_taller_one_and_goes_back() {
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    h.resize_self(&mut c, t, 800, 400);
    let area = h.state.usable_area(Some(&o));
    let r = h.state.win(t.id).unwrap().frame_rect();
    h.state.move_to(t.id, 500, area.bottom() - r.height + 10);
    let before = h.state.win(t.id).unwrap().frame_rect();
    after_reload(&mut h, &mut c, t, "[metrics]\ntaskbar_height = 48\n");
    let tall = h.state.usable_area(Some(&o));
    let r = h.state.win(t.id).unwrap().frame_rect();
    assert!(tall.bottom() < area.bottom(), "the taskbar grew: {tall:?}");
    assert_eq!(
        r.bottom(),
        tall.bottom() + 10,
        "moved up to stay 10 px over the taller taskbar"
    );
    after_reload(&mut h, &mut c, t, "");
    assert_eq!(
        h.state.win(t.id).unwrap().frame_rect(),
        before,
        "back 10 px over the taskbar, where it was"
    );
}

#[test]
fn a_pushed_window_nudged_by_a_narrower_area_still_goes_back_to_where_it_was() {
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    h.resize_self(&mut c, t, 900, 450);
    h.state.move_to(t.id, 940, 544);
    let before = h.state.win(t.id).unwrap().frame_rect();
    h.resize_self(&mut c, t, 1200, 450);
    let pushed = h.state.win(t.id).unwrap().frame_rect();
    assert!(
        pushed.x < before.x,
        "the wider frame {pushed:?} is pushed left"
    );
    let set_height = |h: &mut crate::harness::Harness, c: &mut _, height| {
        let mode = smithay::output::Mode {
            size: (1920, height).into(),
            refresh: 60_000,
        };
        o.change_current_state(Some(mode), None, None, None);
        h.state.update_layout();
        h.roundtrip(c);
    };
    set_height(&mut h, &mut c, 900);
    let nudged = h.state.win(t.id).unwrap().frame_rect();
    assert!(nudged.y < pushed.y, "{nudged:?} nudged up from {pushed:?}");
    set_height(&mut h, &mut c, 1080);
    assert_eq!(
        h.state.win(t.id).unwrap().frame_rect(),
        pushed,
        "with the room back, the frame returns to where the push put it"
    );
    h.resize_self(&mut c, t, 900, 450);
    assert_eq!(
        h.state.win(t.id).unwrap().frame_rect(),
        before,
        "shrunk back, the frame is at (940, 544) again"
    );
}

#[test]
fn a_window_pushed_nudged_and_pushed_again_goes_back_to_its_first_place() {
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    h.resize_self(&mut c, t, 900, 450);
    h.state.move_to(t.id, 940, 544);
    let before = h.state.win(t.id).unwrap().frame_rect();
    h.resize_self(&mut c, t, 1200, 450);
    let set_height = |h: &mut crate::harness::Harness, c: &mut _, height| {
        let mode = smithay::output::Mode {
            size: (1920, height).into(),
            refresh: 60_000,
        };
        o.change_current_state(Some(mode), None, None, None);
        h.state.update_layout();
        h.roundtrip(c);
    };
    set_height(&mut h, &mut c, 900);
    let nudged = h.state.win(t.id).unwrap().frame_rect();
    h.resize_self(&mut c, t, 1200, 700);
    let again = h.state.win(t.id).unwrap().frame_rect();
    assert!(again.y < nudged.y, "{again:?} pushed up from {nudged:?}");
    set_height(&mut h, &mut c, 1080);
    h.resize_self(&mut c, t, 900, 450);
    assert_eq!(
        h.state.win(t.id).unwrap().frame_rect(),
        before,
        "shrunk back, the frame is at (940, 544) again"
    );
}

#[test]
fn a_window_that_fits_the_scale_2_work_area_moves_inside_it_and_back_at_scale_1() {
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    h.resize_self(&mut c, t, 900, 400);
    h.state.move_to(t.id, 56, 72);
    let before = h.state.win(t.id).unwrap().frame_rect();
    set_scale(&mut h, &mut c, &o, 2.0);
    let area = h.state.usable_area(Some(&o));
    let r = h.state.win(t.id).unwrap().frame_rect();
    assert_eq!(
        (r.width, r.height),
        (before.width, before.height),
        "the frame keeps its size"
    );
    assert!(
        r.x >= area.x && r.y >= area.y && r.right() <= area.right() && r.bottom() <= area.bottom(),
        "at scale 2 the frame {r:?} is inside the work area {area:?}"
    );
    set_scale(&mut h, &mut c, &o, 1.0);
    assert_eq!(
        h.state.win(t.id).unwrap().frame_rect(),
        before,
        "back at scale 1 the frame is at (56, 72)"
    );
}

#[test]
fn a_window_nudged_inside_by_a_scale_change_goes_back_when_the_scale_returns() {
    let (mut h, mut c, t, o, before) = nudged_by_scale_2();
    set_scale(&mut h, &mut c, &o, 1.0);
    assert_eq!(
        h.state.win(t).unwrap().frame_rect(),
        before,
        "back at scale 1 the frame has its old size and place"
    );
}

#[test]
fn a_nudged_window_stays_nudged_while_the_room_is_short() {
    let (mut h, mut c, t, o, _) = nudged_by_scale_2();
    let put = h.state.win(t).unwrap().frame_rect();
    set_scale(&mut h, &mut c, &o, 1.5);
    let r = h.state.win(t).unwrap().frame_rect();
    assert!(
        r.x < 300,
        "at scale 1.5 the 1200 px frame {r:?} cannot be at x 300; it was put at {put:?}"
    );
    set_scale(&mut h, &mut c, &o, 1.0);
    let r = h.state.win(t).unwrap().frame_rect();
    assert_eq!(
        (r.x, r.y),
        (300, 100),
        "back at scale 1 the frame is at (300, 100)"
    );
}

#[test]
fn a_nudged_window_moved_since_stays_where_it_was_moved() {
    let (mut h, mut c, t, o, _) = nudged_by_scale_2();
    h.state.move_to(t, 0, 60);
    set_scale(&mut h, &mut c, &o, 1.0);
    let r = h.state.win(t).unwrap().frame_rect();
    assert_eq!((r.x, r.y), (0, 60), "the frame stays at the moved place");
}

#[test]
fn a_rescued_window_nudged_by_a_later_change_still_goes_back() {
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    h.resize_self(&mut c, t, 800, 400);
    h.state.move_to(t.id, 1500, 600);
    let before = h.state.win(t.id).unwrap().frame_rect();
    set_scale(&mut h, &mut c, &o, 2.0);
    let rescued = h.state.win(t.id).unwrap().frame_rect();
    set_scale(&mut h, &mut c, &o, 3.0);
    let r = h.state.win(t.id).unwrap().frame_rect();
    assert_ne!(
        (r.x, r.y),
        (rescued.x, rescued.y),
        "at scale 3 the frame moves on again, keeping the overhang it was parked with"
    );
    set_scale(&mut h, &mut c, &o, 1.0);
    assert_eq!(
        h.state.win(t.id).unwrap().frame_rect(),
        before,
        "back at scale 1 the frame has its old size and place"
    );
}

#[test]
fn a_maximized_window_on_a_shrunk_rightmost_screen_stays_on_it() {
    use smithay::output::Mode;
    let mut h = crate::harness::Harness::new();
    h.output("A-1", 1920, 1080);
    let b = h.output("B-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 400, 300);
    let bb = h.state.layout_box(Some(&b));
    h.state.move_to(t.id, bb.x + 100, bb.y + 100);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    let mode = Mode {
        size: (960, 1080).into(),
        refresh: 60_000,
    };
    b.change_current_state(Some(mode), None, None, None);
    h.state.update_layout();
    h.roundtrip(&mut c);
    assert_eq!(
        h.state.win(t.id).unwrap().frame_rect(),
        h.state.usable_area(Some(&b)),
        "the window fills B-1's work area"
    );
}

#[test]
fn a_maximized_window_that_hides_and_shows_again_comes_back_maximized() {
    let mut h = forgetful();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.state.move_to(t.id, 317, 211);
    let normal = h.state.win(t.id).unwrap().frame_rect();
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    unmap_self(&mut h, &mut c, t);
    h.resize_self(&mut c, t, 300, 200);
    h.roundtrip(&mut c);
    let win = h.state.win(t.id).unwrap();
    assert!(win.maximized, "the window maps maximized again");
    assert_eq!(win.saved, Some(normal), "and restores to its old frame");
}

#[test]
fn a_window_flickering_between_null_and_real_buffers_keeps_its_frame_and_writes_once() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    let focused = h.state.focused;
    let queued = || crate::state::QUEUED.with(|n| n.get());
    let weighed = || crate::focus::WEIGHED.with(|n| n.get());
    let before = queued();
    let weighed_before = weighed();
    for i in 0..20 {
        h.state.move_to(t.id, 100 + i, 120 + i);
        unmap_self(&mut h, &mut c, t);
        h.resize_self(&mut c, t, 300, 200);
        let win = h.state.win(t.id).unwrap();
        assert_eq!(
            (win.x, win.y),
            (100 + i, 120 + i),
            "remap {i} keeps the frame"
        );
    }
    assert_eq!(h.state.focused, focused, "the focus stays where it was");
    assert_eq!(weighed(), weighed_before, "no remap weighs the focus again");
    assert_eq!(queued(), before, "no write while the frames gather");
    h.state.save_remembered();
    assert_eq!(queued(), before + 1, "one write for all twenty");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Normal,
    Maximized,
    Fullscreen,
    Snapped,
    Minimized,
}

const SHOWN: [Shown; 5] = [
    Shown::Normal,
    Shown::Maximized,
    Shown::Fullscreen,
    Shown::Snapped,
    Shown::Minimized,
];

/// Drive `w` into `to` the way the compositor does; Normal leaves `from`.
fn drive(h: &mut crate::harness::Harness, w: super::WindowId, from: Shown, to: Shown) {
    let s = &mut h.state;
    match (from, to) {
        (Shown::Normal, Shown::Normal) => {}
        (Shown::Maximized, Shown::Normal) => s.set_maximized(w, false),
        (Shown::Fullscreen, Shown::Normal) => s.set_fullscreen(w, false),
        (Shown::Minimized, Shown::Normal) => s.set_minimized(w, false),
        (Shown::Snapped, Shown::Normal) => s.key_snap(crate::snap::Dir::Down),
        (_, Shown::Maximized) => s.set_maximized(w, true),
        (_, Shown::Fullscreen) => s.set_fullscreen(w, true),
        (_, Shown::Minimized) => s.set_minimized(w, true),
        (_, Shown::Snapped) => {
            let a = s.usable_area_for_window(w);
            let half = crate::raster::Rect::new(a.x, a.y, a.width / 2, a.height);
            s.snap_to_zone(w, half);
        }
    }
}

fn shows(win: &super::Window, s: Shown) -> bool {
    match s {
        Shown::Normal => {
            !win.maximized && !win.fullscreen && !win.minimized && win.snapped.is_none()
        }
        Shown::Maximized => win.maximized,
        Shown::Fullscreen => win.fullscreen,
        Shown::Snapped => win.snapped.is_some(),
        Shown::Minimized => win.minimized,
    }
}

/// What disagrees among `w`'s state fields, its frame, the scene, the focus and the client's
/// pending xdg state.
fn state_faults(h: &crate::harness::Harness, w: super::WindowId) -> Vec<&'static str> {
    use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as Xdg;
    let s = &h.state;
    let win = s.win(w).unwrap();
    let (max, full, suspended) = win.xdg().unwrap().with_pending_state(|p| {
        (
            p.states.contains(Xdg::Maximized),
            p.states.contains(Xdg::Fullscreen),
            p.states.contains(Xdg::Suspended),
        )
    });
    let frame = win.frame_rect();
    [
        (
            win.fullscreen && win.snapped.is_some(),
            "a fullscreen window is not snapped",
        ),
        (
            win.maximized != win.saved.is_some(),
            "a maximized window, and only it, keeps a frame to restore",
        ),
        (
            (win.fullscreen && !win.maximized) != win.saved_fullscreen.is_some(),
            "a fullscreen window over a normal one, and only it, keeps that frame",
        ),
        (max != win.maximized, "the client hears maximized as it is"),
        (
            full != win.fullscreen,
            "the client hears fullscreen as it is",
        ),
        (
            suspended != (s.minimized_along_chain(w) && !s.live_previews.shows(w)),
            "the client hears a hidden window no live picture shows as suspended",
        ),
        (
            s.minimized_along_chain(w) == s.scene.enabled(win.tree),
            "only a window minimized itself or with an owner is hidden",
        ),
        (
            win.minimized && s.focused == Some(w),
            "a minimized window has no focus",
        ),
        (
            win.fullscreen && frame != s.output_box_for_window(w),
            "a fullscreen frame fills its output",
        ),
        (
            win.maximized && !win.fullscreen && frame != s.usable_area_for_window(w),
            "a maximized frame fills the usable area",
        ),
    ]
    .into_iter()
    .filter_map(|(broken, rule)| broken.then_some(rule))
    .collect()
}

#[test]
fn every_pair_of_window_states_keeps_the_state_invariants() {
    for from in SHOWN {
        for to in SHOWN {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let t = h.map_toplevel(&mut c, "test.app", 300, 200);
            h.state.move_to(t.id, 200, 150);
            h.roundtrip(&mut c);
            let normal = h.state.win(t.id).unwrap().frame_rect();
            for (a, b) in [(Shown::Normal, from), (from, to)] {
                drive(&mut h, t.id, a, b);
                h.roundtrip(&mut c);
                let faults = state_faults(&h, t.id);
                assert!(
                    faults.is_empty(),
                    "{from:?} -> {to:?}, at {b:?}: {faults:?}"
                );
            }
            let win = h.state.win(t.id).unwrap();
            // Fullscreen owns the geometry: it refuses a maximize and a snap until it ends.
            let refused =
                from == Shown::Fullscreen && matches!(to, Shown::Maximized | Shown::Snapped);
            let want = if refused { from } else { to };
            assert!(shows(win, want), "{from:?} -> {to:?} shows {want:?}");
            if to == Shown::Normal {
                assert_eq!(
                    win.frame_rect(),
                    normal,
                    "{from:?} -> Normal restores the frame"
                );
            }
        }
    }
}

fn shade_setup() -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    crate::harness::Toplevel,
) {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.roundtrip(&mut c);
    (h, c, t)
}

#[test]
fn rolling_up_keeps_the_width_and_client_size_and_asks_the_client_nothing() {
    let (mut h, mut c, t) = shade_setup();
    let m = h.state.config.theme.metrics.clone();
    let before = h.state.win(t.id).unwrap().frame_rect();
    let serial = h.state.win(t.id).unwrap().size_serial;
    h.state.set_shaded(t.id, true);
    h.roundtrip(&mut c);
    let win = h.state.win(t.id).unwrap();
    assert!(win.shaded);
    let r = win.frame_rect();
    assert_eq!((r.x, r.y, r.width), (before.x, before.y, before.width));
    assert_eq!(r.height, m.caption_height + 2 * m.frame_width);
    assert_eq!((win.client_w, win.client_h), (300, 200));
    assert_eq!(
        win.normal_frame(),
        before,
        "it restores and is remembered rolled down"
    );
    assert_eq!(win.size_serial, serial, "no size was asked for");
    assert_eq!(c.side.shells[t.shell].size, (300, 200));
    assert!(
        !h.state.scene.enabled(win.content),
        "the client is not drawn"
    );

    h.state.set_shaded(t.id, false);
    h.roundtrip(&mut c);
    let win = h.state.win(t.id).unwrap();
    assert!(!win.shaded);
    assert_eq!(win.frame_rect(), before);
    assert!(h.state.scene.enabled(win.content));
    assert_eq!(c.side.shells[t.shell].size, (300, 200));
}

#[test]
fn a_rolled_up_window_gives_its_client_no_input_and_keeps_its_caption() {
    use reprisekit::classic::frame::FrameHit;
    let (mut h, mut c, t) = shade_setup();
    let surface = c.side.shells[t.shell].surface.clone();
    assert_eq!(c.side.keyboard_focus.as_ref(), Some(&surface));
    let r = h.state.win(t.id).unwrap().frame_rect();
    h.state.set_shaded(t.id, true);
    h.roundtrip(&mut c);
    assert_eq!(c.side.keyboard_focus, None, "the keys leave the client");
    assert_eq!(h.state.focused, Some(t.id), "the frame stays active");
    let server_side = h.state.win(t.id).unwrap().wl_surface().clone();
    h.state.enter_keyboard(Some(server_side));
    h.roundtrip(&mut c);
    assert_eq!(
        c.side.keyboard_focus, None,
        "a menu handing the keys back does not give them to a rolled-up window"
    );

    h.state.set_shaded(t.id, false);
    h.roundtrip(&mut c);
    assert_eq!(
        c.side.keyboard_focus.as_ref(),
        Some(&surface),
        "the keys come back"
    );

    h.state.set_shaded(t.id, true);
    let (x, y) = (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
    h.click(x, y);
    h.roundtrip(&mut c);
    assert!(
        c.side.buttons.is_empty(),
        "a click where the client was misses it"
    );

    let win = h.state.win(t.id).unwrap();
    let m = h.state.config.theme.metrics.clone();
    let foot = f64::from(win.y + win.frame_rect().height - 1);
    assert_eq!(
        win.hit_at(x, foot, &m),
        FrameHit::Title,
        "the bottom edge moves rather than sizes"
    );
    h.state
        .begin_resize(t.id, reprisekit::classic::frame::Edges::BOTTOM);
    assert_eq!(h.state.interaction, crate::input::Interaction::Idle);
}

#[test]
fn maximizing_or_fullscreening_a_rolled_up_window_rolls_it_down_first() {
    let (mut h, mut c, t) = shade_setup();
    let before = h.state.win(t.id).unwrap().frame_rect();
    h.state.set_shaded(t.id, true);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    let win = h.state.win(t.id).unwrap();
    assert!(win.maximized && !win.shaded);
    assert_eq!(
        win.saved,
        Some(before),
        "it restores to its rolled-down frame"
    );
    h.state.set_shaded(t.id, true);
    assert!(
        !h.state.win(t.id).unwrap().shaded,
        "a maximized window does not roll up"
    );
    h.state.set_maximized(t.id, false);
    h.roundtrip(&mut c);

    h.state.set_shaded(t.id, true);
    h.state.set_fullscreen(t.id, true);
    h.roundtrip(&mut c);
    let win = h.state.win(t.id).unwrap();
    assert!(win.fullscreen && !win.shaded);
    assert!(h.state.scene.enabled(win.content));
}

#[test]
fn a_title_double_click_does_what_the_setting_says() {
    use crate::config::TitleDoubleClick;
    let (mut h, _c, t) = shade_setup();
    let w = t.id;
    h.state.config.title_double_click = TitleDoubleClick::Shade;
    h.state.title_double_click(w);
    assert!(h.state.win(w).unwrap().shaded);
    h.state.title_double_click(w);
    assert!(!h.state.win(w).unwrap().shaded);

    h.state.config.title_double_click = TitleDoubleClick::None;
    h.state.title_double_click(w);
    let win = h.state.win(w).unwrap();
    assert!(!win.shaded && !win.maximized && !win.minimized);

    h.state.config.title_double_click = TitleDoubleClick::Maximize;
    h.state.title_double_click(w);
    assert!(h.state.win(w).unwrap().maximized);
    h.state.title_double_click(w);
    assert!(!h.state.win(w).unwrap().maximized);

    h.state.config.title_double_click = TitleDoubleClick::Minimize;
    h.state.title_double_click(w);
    assert!(h.state.win(w).unwrap().minimized);
}

#[test]
fn bringing_a_rolled_up_window_up_from_its_task_button_rolls_it_down() {
    let (mut h, _c, t) = shade_setup();
    h.state.set_shaded(t.id, true);
    h.state.set_minimized(t.id, true);
    assert!(
        h.state.win(t.id).unwrap().shaded,
        "minimizing keeps it rolled up"
    );
    h.state.bring_up(t.id);
    let win = h.state.win(t.id).unwrap();
    assert!(!win.shaded && !win.minimized);
    assert_eq!(h.state.focused, Some(t.id));
}

#[test]
fn a_minimize_asks_only_the_outputs_it_changes() {
    use crate::backend::{take_asks, take_scene_outputs};
    let config =
        crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").expect("config");
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "app", 300, 200);
    let b = h.map_toplevel(&mut c, "app", 300, 200);
    h.state.move_to(a.id, 50, 50);
    h.state.move_to(b.id, 500, 50);
    h.state.focus_window(b.id);
    h.run_for(600);
    h.state.finish_window_anims();
    take_asks();
    h.state.set_minimized(b.id, true);
    assert_eq!(h.state.focused, Some(a.id), "a takes the focus");
    assert_eq!(take_scene_outputs(), ["TEST-1"], "a and b lie on TEST-1");
    h.state.move_to(a.id, 1200, 50);
    h.run_for(600);
    take_asks();
    h.state.set_minimized(b.id, false);
    assert_eq!(h.state.focused, Some(b.id));
    assert_eq!(
        take_scene_outputs(),
        ["TEST-1", "TEST-2"],
        "b comes back on TEST-1, a goes inactive on TEST-2"
    );
}

/// TEST-1 with TEST-2 on its right under Glass, and a client with nothing mapped yet.
fn side_by_side() -> (crate::harness::Harness, crate::harness::TestClient) {
    let config =
        crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").expect("config");
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let c = h.connect();
    (h, c)
}

/// [`side_by_side`] with `a` at 50,50 on TEST-1 and `b` at 1200,50 on TEST-2, `b` focused.
fn one_on_each() -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    crate::harness::Toplevel,
    crate::harness::Toplevel,
) {
    let (mut h, mut c) = side_by_side();
    let a = h.map_toplevel(&mut c, "app", 300, 200);
    let b = h.map_toplevel(&mut c, "app", 300, 200);
    h.state.move_to(a.id, 50, 50);
    h.state.move_to(b.id, 1200, 50);
    h.state.focus_window(b.id);
    h.run_for(600);
    h.state.finish_window_anims();
    crate::backend::take_asks();
    (h, c, a, b)
}

/// A window of `c` on another desktop: its task button keeps `c`'s sheets and boxes off the
/// taskbar, and nothing of it is drawn here once its button has faded out of both bars.
fn main_elsewhere(h: &mut crate::harness::Harness, c: &mut crate::harness::TestClient) {
    let main = h.map_toplevel(c, "app", 300, 200);
    h.state.move_to(main.id, 1200, 50);
    h.state.set_desktop_count(2);
    h.state.move_to_desktop(&[main.id], 1);
    h.run_for(600);
}

#[test]
fn a_window_without_a_task_button_maps_hides_and_closes_asking_only_its_output() {
    use crate::backend::{take_asks, take_scene_outputs};
    let (mut h, mut c) = side_by_side();
    main_elsewhere(&mut h, &mut c);
    let t = h.map_toplevel_after(&mut c, "app", 300, 200, |h, c, t| {
        h.state.set_tag(t.id, super::HELP_DIALOG_TAG);
        h.roundtrip(c);
        take_asks();
    });
    assert_eq!(take_scene_outputs(), ["TEST-1"], "it maps on TEST-1");
    h.state.move_to(t.id, 1200, 50);
    h.run_for(600);
    take_asks();
    unmap_self(&mut h, &mut c, t);
    assert!(!h.state.win(t.id).is_some_and(|w| w.mapped));
    assert_eq!(take_scene_outputs(), ["TEST-2"], "it hides from TEST-2");
    h.resize_self(&mut c, t, 300, 200);
    assert!(h.state.win(t.id).is_some_and(|w| w.mapped));
    assert_eq!(take_scene_outputs(), ["TEST-2"], "it comes back on TEST-2");
    h.run_for(600);
    h.state.finish_window_anims();
    take_asks();
    c.destroy(t);
    h.roundtrip(&mut c);
    assert!(h.state.win(t.id).is_none());
    assert_eq!(take_scene_outputs(), ["TEST-2"], "it closes on TEST-2");
}

/// A client-framed window with no task button, mapped and drawn on TEST-2 of two outputs.
fn framed_by_client_without_a_button() -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    crate::harness::Toplevel,
) {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel_after(&mut c, "app", 300, 200, |h, c, t| {
        h.state.set_tag(t.id, super::HELP_DIALOG_TAG);
        h.roundtrip(c);
    });
    // Made after the sheet, so it goes after it when the client exits.
    main_elsewhere(&mut h, &mut c);
    h.state.set_csd(t.id, true);
    h.roundtrip(&mut c);
    h.state.move_to(t.id, 1200, 50);
    h.run_for(600);
    h.show_frames();
    crate::backend::take_asks();
    (h, c, t)
}

#[test]
fn a_window_framed_by_its_client_without_a_button_unmapping_by_a_null_buffer_asks_its_output() {
    let (mut h, mut c, t) = framed_by_client_without_a_button();
    unmap_self(&mut h, &mut c, t);
    assert!(!h.state.win(t.id).is_some_and(|w| w.mapped));
    assert_eq!(crate::backend::take_scene_outputs(), ["TEST-2"]);
}

#[test]
fn a_window_framed_by_its_client_without_a_button_whose_client_exits_asks_its_output() {
    let (mut h, c, t) = framed_by_client_without_a_button();
    // Another program's window keeps desktop 2 held, so no pager changes as the client's go.
    let mut other = h.connect();
    let keep = h.map_toplevel(&mut other, "other", 300, 200);
    h.state.move_to(keep.id, 1200, 50);
    h.state.move_to_desktop(&[keep.id], 1);
    h.run_for(600);
    h.show_frames();
    crate::backend::take_asks();
    crate::backend::take_scene_outputs();
    c.hang_up();
    h.run_for(50);
    assert!(h.state.win(t.id).is_none());
    assert_eq!(crate::backend::take_scene_outputs(), ["TEST-2"]);
}

#[test]
fn a_window_whose_surface_goes_before_its_role_asks_its_output() {
    let (mut h, mut c, t) = framed_by_client_without_a_button();
    let s = &c.side.shells[t.shell];
    s.surface.destroy();
    h.roundtrip(&mut c);
    assert!(h.state.win(t.id).is_some(), "the role outlives the surface");
    crate::backend::take_asks();
    let s = &c.side.shells[t.shell];
    s.toplevel.destroy();
    s.xdg.destroy();
    h.roundtrip(&mut c);
    assert!(h.state.win(t.id).is_none());
    assert_eq!(crate::backend::take_scene_outputs(), ["TEST-2"]);
}

#[test]
fn putting_a_window_on_top_asks_only_its_output() {
    use crate::backend::take_scene_outputs;
    let (mut h, _c, a, b) = one_on_each();
    h.state.set_on_top(a.id, true);
    assert_eq!(take_scene_outputs(), ["TEST-1"]);
    h.state.set_on_top(b.id, true);
    assert_eq!(take_scene_outputs(), ["TEST-2"]);
}

#[test]
fn rolling_a_window_up_and_down_asks_only_its_output() {
    use crate::backend::take_scene_outputs;
    let (mut h, _c, a, _b) = one_on_each();
    h.state.set_shaded(a.id, true);
    assert!(h.state.win(a.id).is_some_and(|w| w.shaded));
    assert_eq!(take_scene_outputs(), ["TEST-1"]);
    h.state.set_shaded(a.id, false);
    assert_eq!(take_scene_outputs(), ["TEST-1"]);
}

#[test]
fn a_window_taking_its_own_frame_asks_only_its_output() {
    use crate::backend::take_scene_outputs;
    let (mut h, _c, _a, b) = one_on_each();
    h.state.set_csd(b.id, true);
    assert!(h.state.win(b.id).is_some_and(|w| w.csd));
    assert_eq!(take_scene_outputs(), ["TEST-2"], "b's frame goes");
    h.state.set_csd(b.id, false);
    assert_eq!(take_scene_outputs(), ["TEST-2"], "b's frame comes back");
}

#[test]
fn a_closed_menu_asks_for_frames_only_on_its_output() {
    use crate::backend::take_asked_outputs;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    let menu = h.map_popup(&mut c, t, 100, 80);
    assert_eq!(h.state.win(t.id).unwrap().popups.len(), 1, "the menu shows");
    h.settle_animations();
    take_asked_outputs();
    c.hide_popup(&menu);
    h.roundtrip(&mut c);
    assert!(
        h.state.win(t.id).unwrap().popups.is_empty(),
        "the menu is gone"
    );
    assert_eq!(take_asked_outputs(), ["TEST-1"], "it goes from TEST-1");
}

#[test]
fn a_client_destroying_its_decoration_takes_its_own_frame_at_the_next_commit() {
    use wayland_protocols::xdg::decoration::zv1::client::{
        zxdg_decoration_manager_v1::ZxdgDecorationManagerV1, zxdg_toplevel_decoration_v1::Mode,
    };
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let manager: ZxdgDecorationManagerV1 = c.bind("zxdg_decoration_manager_v1", 2);
    let mut decoration = None;
    let t = h.map_toplevel_after(&mut c, "app", 300, 200, |h, c, t| {
        let toplevel = &c.side.shells[t.shell].toplevel;
        let d = manager.get_toplevel_decoration(toplevel, &c.qh(), ());
        d.set_mode(Mode::ServerSide);
        h.roundtrip(c);
        decoration = Some(d);
    });
    let csd = |h: &crate::harness::Harness| h.state.win(t.id).is_some_and(|w| w.csd);
    assert!(!csd(&h), "a server-side window wears the frame");
    decoration.take().unwrap().destroy();
    h.roundtrip(&mut c);
    assert!(!csd(&h), "the frame stays until the destroy is committed");
    c.side.shells[t.shell].surface.commit();
    h.roundtrip(&mut c);
    assert!(
        csd(&h),
        "the committed destroy hands the frame to the client"
    );
}

#[test]
fn a_toplevel_that_negotiates_nothing_and_draws_its_own_shadow_maps_unframed() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let shadowed = h.map_toplevel_after(&mut c, "adw", 350, 250, |h, c, t| {
        c.side.shells[t.shell]
            .xdg
            .set_window_geometry(25, 25, 300, 200);
        h.roundtrip(c);
    });
    assert!(h.state.win(shadowed.id).is_some_and(|w| w.csd));
    let maximized = h.map_toplevel_after(&mut c, "adw", 300, 200, |h, c, t| {
        c.side.shells[t.shell].toplevel.set_maximized();
        h.roundtrip(c);
    });
    assert!(
        h.state.win(maximized.id).is_some_and(|w| w.csd),
        "one asking to map maximized draws no shadow but its own caption"
    );
    let plain = h.map_toplevel(&mut c, "plain", 300, 200);
    assert!(
        h.state.win(plain.id).is_some_and(|w| !w.csd),
        "a window drawn to its edges keeps the frame"
    );
}

#[test]
fn a_toplevel_asking_for_the_frame_keeps_it_though_its_geometry_is_inset() {
    use wayland_protocols::xdg::decoration::zv1::client::{
        zxdg_decoration_manager_v1::ZxdgDecorationManagerV1, zxdg_toplevel_decoration_v1::Mode,
    };
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let manager: ZxdgDecorationManagerV1 = c.bind("zxdg_decoration_manager_v1", 2);
    let t = h.map_toplevel_after(&mut c, "app", 350, 250, |h, c, t| {
        let shell = &c.side.shells[t.shell];
        let d = manager.get_toplevel_decoration(&shell.toplevel, &c.qh(), ());
        d.set_mode(Mode::ServerSide);
        shell.xdg.set_window_geometry(25, 25, 300, 200);
        h.roundtrip(c);
    });
    assert!(h.state.win(t.id).is_some_and(|w| !w.csd));
}

#[test]
fn a_decoration_made_again_without_a_mode_hands_the_frame_back_to_reprise() {
    use wayland_client::WEnum;
    use wayland_protocols::xdg::decoration::zv1::client::{
        zxdg_decoration_manager_v1::ZxdgDecorationManagerV1, zxdg_toplevel_decoration_v1::Mode,
    };
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let manager: ZxdgDecorationManagerV1 = c.bind("zxdg_decoration_manager_v1", 2);
    let mut decoration = None;
    let t = h.map_toplevel_after(&mut c, "app", 300, 200, |h, c, t| {
        let toplevel = &c.side.shells[t.shell].toplevel;
        decoration = Some(manager.get_toplevel_decoration(toplevel, &c.qh(), ()));
        h.roundtrip(c);
    });
    let csd = |h: &crate::harness::Harness| h.state.win(t.id).is_some_and(|w| w.csd);
    decoration.take().unwrap().destroy();
    c.side.shells[t.shell].surface.commit();
    h.roundtrip(&mut c);
    assert!(csd(&h), "the client draws its own frame after the destroy");
    c.side.decoration_modes.clear();
    let toplevel = &c.side.shells[t.shell].toplevel;
    let _again = manager.get_toplevel_decoration(toplevel, &c.qh(), ());
    h.roundtrip(&mut c);
    assert_eq!(
        c.side.decoration_modes,
        [WEnum::Value(Mode::ServerSide)],
        "the new decoration is configured server-side"
    );
    c.side.shells[t.shell].surface.commit();
    h.roundtrip(&mut c);
    assert!(!csd(&h), "the window wears Reprise's frame again");
}

#[test]
fn a_window_restoring_itself_comes_back_behind_another_programs_window() {
    const EDITOR: i32 = i32::MAX - 821;
    const OTHER: i32 = i32::MAX - 822;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut editor = h.connect_as(EDITOR);
    let mut other = h.connect_as(OTHER);
    let a = h.map_toplevel(&mut editor, "editor", 300, 200);
    let b = h.map_toplevel(&mut other, "other", 300, 200);
    h.state.focus_window(a.id);
    h.state.set_minimized(b.id, true);
    assert_eq!(h.state.focused, Some(a.id));

    h.state.restore_on_request(b.id);
    let win = h.state.win(b.id).unwrap();
    assert!(!win.minimized, "the window is restored");
    assert!(h.state.scene.enabled(win.tree), "and shown");
    assert!(win.attention.is_some(), "its task button is flagged");
    assert_eq!(h.state.focused, Some(a.id), "the editor keeps the keyboard");
    assert_eq!(
        h.state.focus_order.last(),
        Some(&a.id),
        "the restored window is next in line, behind the editor"
    );

    let mut second = h.connect_as(EDITOR);
    let c = h.map_toplevel(&mut second, "second", 300, 200);
    h.state.focus_window(a.id);
    h.state.set_minimized(c.id, true);
    h.state.restore_on_request(c.id);
    assert_eq!(
        h.state.focused,
        Some(c.id),
        "a window of the focused program's process takes the keyboard"
    );
}

fn listed(h: &crate::harness::Harness, w: super::WindowId) -> (bool, bool) {
    (
        h.state.task_windows().contains(&w),
        h.state.switchable_windows().contains(&w),
    )
}

fn can_minimize(h: &crate::harness::Harness, w: super::WindowId) -> bool {
    use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::WmCapabilities;
    let t = h.state.win(w).unwrap().xdg().unwrap().clone();
    t.with_pending_state(|s| s.capabilities.contains(WmCapabilities::Minimize))
}

#[test]
fn a_child_whose_parent_is_unmapped_gets_a_task_button_until_the_parent_shows() {
    let mut h = forgetful();
    let mut c = h.connect();
    let main = h.map_toplevel(&mut c, "test.app", 300, 200);
    let d = h.map_dialog(&mut c, "test.app", Some(main), "", (200, 100));
    assert_eq!(listed(&h, d.id), (false, false), "owned: no task button");
    assert!(!can_minimize(&h, d.id));
    unmap_self(&mut h, &mut c, main);
    assert!(!h.state.win(d.id).unwrap().is_owned());
    assert_eq!(
        listed(&h, d.id),
        (true, true),
        "a task button and an Alt+Tab entry"
    );
    assert!(can_minimize(&h, d.id), "Minimize");
    h.resize_self(&mut c, main, 300, 200);
    assert_eq!(h.state.owner(d.id), Some(main.id));
    assert_eq!(listed(&h, d.id), (false, false), "owned again");
}

#[test]
fn a_child_whose_parent_is_gone_gets_a_task_button() {
    let mut h = forgetful();
    let mut c = h.connect();
    let main = h.map_toplevel(&mut c, "test.app", 300, 200);
    let d = h.map_dialog(&mut c, "test.app", Some(main), "", (200, 100));
    c.destroy(main);
    h.roundtrip(&mut c);
    assert_eq!(h.state.owner(d.id), None);
    assert_eq!(listed(&h, d.id), (true, true));
    assert!(can_minimize(&h, d.id));
}

/// The capabilities the client last heard for `t`: (Minimize, Maximize).
fn told(c: &crate::harness::TestClient, t: crate::harness::Toplevel) -> (bool, bool) {
    use smithay::reexports::wayland_protocols::xdg::shell::client::xdg_toplevel::WmCapabilities;
    let caps = c.side.shells[t.shell]
        .wm_caps
        .clone()
        .expect("wm_capabilities");
    (
        caps.contains(&WmCapabilities::Minimize),
        caps.contains(&WmCapabilities::Maximize),
    )
}

#[test]
fn an_unowned_tagged_dialog_is_told_it_cannot_minimize_or_maximize() {
    let mut h = forgetful();
    let mut c = h.connect();
    for tag in [PROMPT_TAG, HELP_DIALOG_TAG, FIXED_DIALOG_TAG] {
        let d = h.map_dialog(&mut c, "test.app", None, tag, (200, 100));
        assert_eq!(h.state.owner(d.id), None);
        assert!(h.state.win(d.id).unwrap().is_resizable());
        assert_eq!(told(&c, d), (false, false), "{tag}");
    }
    let w = h.map_toplevel(&mut c, "test.app", 300, 200);
    assert_eq!(told(&c, w), (true, true));
    h.state.set_tag(w.id, PROMPT_TAG);
    h.roundtrip(&mut c);
    assert_eq!(
        told(&c, w),
        (false, false),
        "a tag set after the map sends the capabilities again"
    );
}

#[test]
fn a_resizable_prompt_asking_to_open_maximized_opens_at_its_own_size() {
    use wayland_protocols::xdg::toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1;
    let mut h = forgetful();
    let mut c = h.connect();
    let tags: XdgToplevelTagManagerV1 = c.bind("xdg_toplevel_tag_manager_v1", 1);
    let t = h.open_toplevel(&mut c, "asker", |t| {
        tags.set_toplevel_tag(t, PROMPT_TAG.into());
        t.set_maximized();
    });
    assert_eq!(h.state.win(t.id).unwrap().dialog_tag, DialogTag::Prompt);
    let out = h.state.first_output().expect("an output");
    let area = h.state.usable_area(Some(&out));
    let asked = c.side.shells[t.shell].asked();
    assert!(
        asked.0 < area.width && asked.1 < area.height,
        "not asked for the work area: {asked:?}"
    );
    h.resize_self(&mut c, t, 300, 200);
    let win = h.state.win(t.id).unwrap();
    assert!(!win.maximized);
    assert!(
        win.frame_rect().width < area.width,
        "{:?}",
        win.frame_rect()
    );
}

#[test]
fn an_unowned_prompt_refuses_minimize_and_maximize_requests_and_the_minimize_key() {
    let mut h = forgetful();
    let mut c = h.connect();
    let d = h.map_dialog(&mut c, "test.app", None, PROMPT_TAG, (200, 100));
    let toplevel = c.side.shells[d.shell].toplevel.clone();
    toplevel.set_minimized();
    toplevel.set_maximized();
    h.roundtrip(&mut c);
    let win = h.state.win(d.id).unwrap();
    assert!(!win.minimized && !win.maximized, "both requests refused");
    assert!(
        win.is_resizable() && !win.snappable(),
        "resizable, yet it does not snap"
    );
    assert_eq!(h.state.focused, Some(d.id));
    h.state.run_action(&crate::config::Action::Minimize, 0);
    assert!(!h.state.win(d.id).unwrap().minimized, "the Minimize key");
}

#[test]
fn an_x11_parent_reprise_does_not_manage_owns_nothing() {
    let mut h = forgetful();
    let mut c = h.connect();
    let main = h.map_toplevel(&mut c, "test.app", 300, 200);
    let leader = super::Handle::X11(0x40_0001);
    assert_eq!(h.state.owner_from(Some(leader)), None);
    let handle = h.state.win(main.id).unwrap().handle();
    assert_eq!(h.state.owner_from(Some(handle)), Some(main.id));
}

/// The windows bottom to top: the normal layer, the on-top one, X11 popups, then prompts.
fn stacking(h: &crate::harness::Harness) -> Vec<super::WindowId> {
    let layers = [
        h.state.layers.windows,
        h.state.layers.on_top,
        h.state.layers.popups,
        h.state.layers.prompts,
    ];
    let trees = layers.map(|l| h.state.scene.children(l)).concat();
    let window = |t| h.state.windows.iter().find(|w| w.tree.node() == t);
    trees
        .iter()
        .filter_map(|&t| window(t).map(|w| w.id))
        .collect()
}

pub(crate) fn above(h: &crate::harness::Harness, a: super::WindowId, b: super::WindowId) -> bool {
    let order = stacking(h);
    let at = |w| order.iter().position(|&x| x == w).expect("stacked");
    at(a) > at(b)
}

/// A press just inside `w`'s client area, clear of a dialog centred over it.
fn click_in(h: &mut crate::harness::Harness, w: super::WindowId) {
    let (x, y) = h.state.win(w).expect("the window").client_origin();
    h.click(f64::from(x) + 4.0, f64::from(y) + 4.0);
}

fn task_button(h: &mut crate::harness::Harness, w: super::WindowId) {
    let bar = &h.state.bars[0];
    let i = (bar.slots.iter())
        .position(|s| s.windows == [w])
        .expect("the window's task button");
    let tree = bar.tree;
    h.state.task_button_click(tree, i, false);
}

/// The taskbar's keys on the button holding `w`, then Enter, and Enter on `w`'s row when the
/// button lists a group.
fn enter_on_task_button(h: &mut crate::harness::Harness, w: super::WindowId) {
    use crate::menuview::MenuKind;
    use crate::taskbar::WindowListRow;
    const ENTER: u32 = 28;
    let bar = &h.state.bars[0];
    let i = (bar.slots.iter())
        .position(|s| s.windows.contains(&w))
        .expect("the window's task button");
    let tree = bar.tree;
    (h.state).focus_bar_item(tree, reprisekit::taskbar::TaskbarHit::Task(i));
    h.key(ENTER, true);
    h.key(ENTER, false);
    if crate::taskpreview::has_keys(&h.state) {
        h.key(ENTER, true);
        h.key(ENTER, false);
    }
    let row = h.state.menus.first().map(|m| match &m.kind {
        MenuKind::WindowList { windows, rows, .. } => (rows.iter())
            .position(|r| matches!(r, Some(WindowListRow::Window(k)) if windows[*k] == w))
            .expect("the window's row"),
        _ => panic!("no window list"),
    });
    if let Some(row) = row {
        h.state.menu_activate(0, row);
    }
}

fn alt_tab(h: &mut crate::harness::Harness) {
    const ALT: u32 = 56;
    const TAB: u32 = 15;
    h.key(ALT, true);
    h.key(TAB, true);
    h.key(TAB, false);
    h.key(ALT, false);
}

#[test]
fn a_click_on_a_window_a_modal_box_covers_leaves_the_box_on_top_with_the_keyboard() {
    let mut h = forgetful();
    let mut c = h.connect();
    let folder = h.map_toplevel(&mut c, "test.app", 400, 300);
    let sheet = h.map_dialog(&mut c, "test.app", Some(folder), "", (300, 200));
    let failed = h.map_modal(&mut c, "test.app", folder, (120, 60));
    assert_eq!(h.state.focused, Some(failed.id));
    for (under, what) in [(sheet, "its sibling"), (folder, "its parent")] {
        click_in(&mut h, under.id);
        assert_eq!(
            h.state.focused,
            Some(failed.id),
            "a click on {what} leaves the box the keyboard"
        );
        assert!(above(&h, failed.id, under.id), "the box stays over {what}");
    }
}

/// A job's progress box is a prompt that is not modal: it takes clicks, its X and the keyboard
/// beside a box over its parent, while the box stays over the parent.
#[test]
fn a_progress_box_beside_a_modal_box_takes_clicks_and_its_close_box() {
    let mut h = forgetful();
    let mut c = h.connect();
    let folder = h.map_toplevel(&mut c, "test.app", 400, 300);
    let progress = h.map_dialog(&mut c, "test.app", Some(folder), PROMPT_TAG, (300, 200));
    let failed = h.map_modal(&mut c, "test.app", folder, (120, 60));
    assert_eq!(h.state.focused, Some(failed.id));

    click_in(&mut h, progress.id);
    assert_eq!(
        h.state.focused,
        Some(progress.id),
        "the progress box takes the keyboard"
    );
    assert!(above(&h, progress.id, failed.id), "and comes up");
    assert!(
        above(&h, failed.id, folder.id),
        "the box stays over the folder"
    );
    let close = {
        let win = h.state.win(progress.id).expect("the progress box");
        let (frame, r) = (
            win.frame_rect(),
            win.geom
                .button_rect(reprisekit::frame::CaptionButton::Close),
        );
        (frame.x + r.x + r.width / 2, frame.y + r.y + r.height / 2)
    };
    h.click(f64::from(close.0), f64::from(close.1));
    h.roundtrip(&mut c);
    assert_eq!(
        c.side.closes,
        [progress.shell],
        "its close box asks it to close"
    );

    click_in(&mut h, folder.id);
    assert_eq!(
        h.state.focused,
        Some(failed.id),
        "the folder still gives the box the keyboard"
    );
    let own = h.map_modal(&mut c, "test.app", progress, (100, 50));
    assert_eq!(
        h.state.modal_target(progress.id),
        own.id,
        "a box over the progress box covers it"
    );
}

#[test]
fn a_task_button_or_alt_tab_brings_a_family_up_with_its_modal_box_on_top() {
    let mut h = forgetful();
    let mut c = h.connect();
    let folder = h.map_toplevel(&mut c, "test.app", 400, 300);
    let sheet = h.map_dialog(&mut c, "test.app", Some(folder), "", (300, 200));
    let advanced = h.map_modal(&mut c, "test.app", sheet, (120, 60));
    let other = h.map_toplevel(&mut c, "test.other", 500, 400);
    for (bring, how) in [
        (
            task_button as fn(&mut crate::harness::Harness, super::WindowId),
            "task button",
        ),
        (|h, _| alt_tab(h), "Alt+Tab"),
    ] {
        h.state.focus_window(other.id);
        bring(&mut h, folder.id);
        assert_eq!(
            h.state.focused,
            Some(advanced.id),
            "the folder's {how} gives the box the keyboard"
        );
        for w in [folder.id, sheet.id, other.id] {
            assert!(above(&h, advanced.id, w), "{how}: the box is on top");
        }
        assert!(above(&h, folder.id, other.id), "{how}: the family comes up");
    }
}

/// A way to pick a window from outside it while another window has the keyboard.
type Pick = fn(&mut crate::harness::Harness, super::WindowId);

fn in_the_overview(h: &mut crate::harness::Harness, w: super::WindowId) {
    h.state.open_overview();
    let v = h.state.overview.view.as_ref().expect("the overview");
    let i = (v.windows.iter()).position(|&x| x == w).expect("its tile");
    h.state.overview_activate(i);
}

const PICKS: [(&str, Pick); 8] = [
    ("task button", task_button),
    ("Alt+Tab", |h, _| alt_tab(h)),
    ("overview", in_the_overview),
    ("window list", |h, w| h.state.bring_up(w)),
    ("Task Manager", |h, w| h.state.activate_listed(w)),
    ("next-window key", |h, _| h.state.cycle_focus()),
    ("restore", |h, w| {
        h.state.set_minimized(w, true);
        h.state.set_minimized(w, false);
    }),
    ("snap assist", |h, w| {
        h.state.snap_to_zone(w, Rect::new(0, 0, 512, 700))
    }),
];

#[test]
fn a_window_picked_from_outside_hands_the_keyboard_to_its_dialog_that_had_it_last() {
    let mut h = forgetful();
    let mut c = h.connect();
    let editor = h.map_toplevel(&mut c, "test.app", 400, 300);
    let find = h.map_dialog(&mut c, "test.app", Some(editor), "", (200, 100));
    let question = h.map_dialog(&mut c, "test.app", Some(editor), "", (200, 100));
    let details = h.map_dialog(&mut c, "test.app", Some(question), "", (120, 60));
    let other = h.map_toplevel(&mut c, "test.other", 500, 400);
    for (how, pick) in PICKS {
        for (last, name) in [
            (find, "Find box"),
            (question, "question"),
            (details, "question's own box"),
            (editor, "editor"),
        ] {
            h.state.focus_window(last.id);
            h.state.focus_window(other.id);
            pick(&mut h, editor.id);
            assert_eq!(h.state.focused, Some(last.id), "{how}: the {name}");
            assert_eq!(keyboard(&h), Some(last.id), "{how}: the {name} is typed in");
            for w in [editor, other] {
                assert!(
                    w.id == last.id || above(&h, last.id, w.id),
                    "{how}: the {name} is on top"
                );
            }
        }
    }
}

#[test]
fn a_click_in_a_window_takes_the_keyboard_from_its_find_box_and_a_pick_leaves_it_there() {
    let mut h = forgetful();
    let mut c = h.connect();
    let editor = h.map_toplevel(&mut c, "test.app", 400, 300);
    let find = h.map_dialog(&mut c, "test.app", Some(editor), "", (200, 100));
    assert_eq!(h.state.focused, Some(find.id));
    click_in(&mut h, editor.id);
    assert_eq!(
        h.state.focused,
        Some(editor.id),
        "the click goes to the editor"
    );
    let other = h.map_toplevel(&mut c, "test.other", 300, 200);
    assert_eq!(h.state.focused, Some(other.id));
    task_button(&mut h, editor.id);
    assert_eq!(h.state.focused, Some(editor.id), "it had the keyboard last");
    h.state.focus_window(find.id);
    task_button(&mut h, editor.id);
    assert!(
        h.state.win(editor.id).unwrap().minimized,
        "the button of the family in front minimizes it"
    );
    task_button(&mut h, editor.id);
    assert_eq!(h.state.focused, Some(find.id), "and brings the box back");
}

#[test]
fn a_picked_window_keeps_the_keyboard_from_a_dialog_that_cannot_take_it_back() {
    let mut h = forgetful();
    let mut c = h.connect();
    let editor = h.map_toplevel(&mut c, "test.app", 400, 300);
    let rolled = h.map_dialog(&mut c, "test.app", Some(editor), "", (200, 100));
    let away = h.map_toplevel(&mut c, "test.app", 200, 100);
    h.state.set_shaded(rolled.id, true);
    h.state.set_minimized(away.id, true);
    set_parent(&mut h, &mut c, away, editor);
    let mut b = h.connect_as(i32::MAX - 816);
    let other = h.map_toplevel(&mut b, "test.other", 300, 200);
    h.state.focus_window(other.id);
    let unseen = h.map_dialog(&mut c, "test.app", Some(editor), "", (200, 100));
    assert_eq!(h.state.focused, Some(other.id), "the box maps behind");
    assert!(!h.state.win(unseen.id).unwrap().hidden());
    h.state.activate_listed(editor.id);
    assert_eq!(h.state.focused, Some(editor.id));
}

#[test]
fn a_modal_box_covers_the_dialog_that_had_the_keyboard_last_but_not_one_of_its_own() {
    let mut h = forgetful();
    let mut c = h.connect();
    let editor = h.map_toplevel(&mut c, "test.app", 400, 300);
    let save = h.map_modal(&mut c, "test.app", editor, (200, 100));
    let details = h.map_dialog(&mut c, "test.app", Some(save), "", (120, 60));
    h.map_toplevel(&mut c, "test.other", 500, 400);
    task_button(&mut h, editor.id);
    assert_eq!(h.state.focused, Some(details.id), "the box's own dialog");

    c.destroy(details);
    c.destroy(save);
    let find = h.map_dialog(&mut c, "test.app", Some(editor), "", (200, 100));
    h.state.focus_window(find.id);
    let mut b = h.connect_as(i32::MAX - 816);
    let front = h.map_toplevel(&mut b, "test.front", 500, 400);
    h.state.focus_window(front.id);
    let save = h.map_modal(&mut c, "test.app", editor, (200, 100));
    assert_eq!(h.state.focused, Some(front.id), "the box maps behind");
    task_button(&mut h, editor.id);
    assert_eq!(h.state.focused, Some(save.id), "the box covers the family");
}

#[test]
fn a_window_picked_on_another_desktop_hands_the_keyboard_to_its_dialog() {
    let mut h = forgetful();
    h.state.set_desktop_count(2);
    let mut c = h.connect();
    let editor = h.map_toplevel(&mut c, "test.app", 400, 300);
    let question = h.map_dialog(&mut c, "test.app", Some(editor), "", (200, 100));
    let other = h.map_toplevel(&mut c, "test.other", 500, 400);
    h.state.move_to_desktop(&[editor.id], 1);
    assert_eq!(h.state.focused, Some(other.id));
    h.state.ask_attention(question.id);
    h.state.activate_listed(editor.id);
    assert_eq!(h.state.desktops.current, 1);
    assert_eq!(keyboard(&h), Some(question.id));
    assert!(
        h.state.win(question.id).unwrap().attention.is_none(),
        "the question stops asking for attention"
    );
}

#[test]
fn an_x11_window_picked_from_outside_hands_the_keyboard_to_its_question() {
    let mut h = forgetful();
    let Some(x) = h.connect_x11() else {
        return;
    };
    let writer = h.map_x11(&x, "writer", 400, 300);
    let owner = h.x11_id(writer);
    let question = h.map_x11_owned_set(&x, "writer", (200, 100), owner, ("_NET_WM_DESKTOP", &[0]));
    h.state.focus_window(question);
    let mut c = h.connect();
    let other = h.map_toplevel(&mut c, "test.other", 500, 400);
    for (how, pick) in PICKS {
        h.state.focus_window(other.id);
        pick(&mut h, writer);
        assert_eq!(keyboard(&h), Some(question), "{how}");
    }

    let toolbar = h.map_x11_owned_set(&x, "writer", (200, 50), owner, ("_NET_WM_DESKTOP", &[0]));
    x.refuse_input(h.x11_id(toolbar));
    h.until("the toolbar refuses input", |s| {
        use smithay::xwayland::xwm::WmInputModel;
        let x11 = s.win(toolbar).and_then(super::Window::x11);
        x11.is_some_and(|x| x.input_model() == WmInputModel::None)
    });
    h.state.focus_window(writer);
    h.state.focus_window(toolbar);
    h.state.focus_window(other.id);
    h.state.activate_listed(writer);
    assert_eq!(
        keyboard(&h),
        Some(writer),
        "a toolbar that refuses input passes it on"
    );
    enter_on_task_button(&mut h, writer);
    assert_eq!(
        keyboard(&h),
        Some(question),
        "Enter on the button passes the toolbar over too"
    );
}

#[test]
fn a_pick_of_the_window_whose_own_box_has_the_keyboard_leads_back_to_the_window() {
    let mut h = forgetful();
    let mut c = h.connect();
    let editor = h.map_toplevel(&mut c, "test.app", 400, 300);
    let find = h.map_dialog(&mut c, "test.app", Some(editor), "", (200, 100));
    h.map_toplevel(&mut c, "test.other", 500, 400);
    let ways: [(&str, Pick); 2] = [
        ("Alt+Tab round to its own entry", |h, _| {
            const ALT: u32 = 56;
            const TAB: u32 = 15;
            h.key(ALT, true);
            for _ in 0..2 {
                h.key(TAB, true);
                h.key(TAB, false);
            }
            h.key(ALT, false);
        }),
        ("Enter on its task button", enter_on_task_button),
    ];
    for (how, pick) in ways {
        h.state.focus_window(find.id);
        pick(&mut h, editor.id);
        assert_eq!(keyboard(&h), Some(editor.id), "{how}");
    }
    h.state.focus_window(find.id);
    in_the_overview(&mut h, editor.id);
    assert_eq!(
        keyboard(&h),
        Some(find.id),
        "the overview starts on the current window, so a pick of it stays"
    );

    let save = h.map_modal(&mut c, "test.app", editor, (120, 60));
    for (how, pick) in ways {
        h.state.focus_window(save.id);
        pick(&mut h, editor.id);
        assert_eq!(keyboard(&h), Some(save.id), "{how}: the modal box keeps it");
    }
}

#[test]
fn enter_on_a_task_button_goes_back_and_forth_between_a_window_and_its_newest_box() {
    use crate::config::TaskbarButtons;
    for (how, group, pinned) in [
        ("a lone window", false, false),
        ("a group's list", true, false),
        ("a group's previews", true, true),
    ] {
        let mut config = crate::config::Config::default();
        config.taskbar.pinned = pinned;
        config.taskbar.buttons = TaskbarButtons::Combine;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        if group {
            h.map_toplevel(&mut c, "test.app", 300, 200);
        }
        let editor = h.map_toplevel(&mut c, "test.app", 400, 300);
        enter_on_task_button(&mut h, editor.id);
        assert_eq!(keyboard(&h), Some(editor.id), "{how}: with no box");
        h.map_dialog(&mut c, "test.app", Some(editor), "", (200, 100));
        let question = h.map_dialog(&mut c, "test.app", Some(editor), "", (200, 100));
        h.state.focus_window(editor.id);
        for to in [question, editor, question] {
            enter_on_task_button(&mut h, editor.id);
            assert_eq!(keyboard(&h), Some(to.id), "{how}");
        }
    }
}

#[test]
fn enter_on_a_task_button_reaches_a_box_that_never_had_the_keyboard_past_one_that_cannot() {
    let mut h = forgetful();
    let mut c = h.connect();
    let editor = h.map_toplevel(&mut c, "test.app", 400, 300);
    let mut b = h.connect_as(i32::MAX - 816);
    let other = h.map_toplevel(&mut b, "test.other", 300, 200);
    h.state.focus_window(other.id);
    let unseen = h.map_dialog(&mut c, "test.app", Some(editor), "", (200, 100));
    assert_eq!(h.state.focused, Some(other.id), "the box maps behind");
    h.state.focus_window(editor.id);
    let away = h.map_toplevel(&mut c, "test.app", 200, 100);
    let rolled = h.map_dialog(&mut c, "test.app", Some(editor), "", (200, 100));
    h.state.set_shaded(rolled.id, true);
    h.state.set_minimized(away.id, true);
    set_parent(&mut h, &mut c, away, editor);
    h.state.focus_window(editor.id);
    alt_tab(&mut h);
    alt_tab(&mut h);
    assert_eq!(
        keyboard(&h),
        Some(editor.id),
        "Alt+Tab stays with the window"
    );
    enter_on_task_button(&mut h, editor.id);
    assert_eq!(keyboard(&h), Some(unseen.id));
}

#[test]
fn a_tab_picked_from_outside_hands_the_keyboard_to_its_question() {
    let mut h = forgetful();
    let mut c = h.connect();
    let one = h.map_toplevel(&mut c, "test.one", 400, 300);
    let mut b = h.connect();
    let two = h.map_toplevel(&mut b, "test.two", 400, 300);
    h.state.join_tabs(two.id, one.id, usize::MAX, false);
    let ask_two = h.map_dialog(&mut b, "test.two", Some(two), "", (200, 100));
    h.state.select_tab(one.id);
    let ask_one = h.map_dialog(&mut c, "test.one", Some(one), "", (200, 100));
    assert_eq!(h.state.focused, Some(ask_one.id));

    let press_tab = |h: &mut crate::harness::Harness, w: WindowId| {
        let shown = h.state.tabs.groups.shown_of(w);
        let r = h.state.win(shown).unwrap().frame_rect();
        let y = f64::from(r.y + 12);
        let x = (r.x..r.right())
            .map(f64::from)
            .find(|&x| (h.state.tab_at(shown, x, y)).is_some_and(|(t, m)| m == w && !t.close))
            .expect("the tab");
        h.click(x, y);
    };
    let tabs: [(&str, Pick); 4] = [
        ("a press", press_tab),
        ("next tab", |h, _| h.state.step_tab(false)),
        ("Task Manager", |h, w| h.state.activate_listed(w)),
        ("task button", |h, w| h.state.bring_up(w)),
    ];
    for (how, pick) in tabs {
        for (tab, question) in [(two, ask_two), (one, ask_one)] {
            pick(&mut h, tab.id);
            assert_eq!(h.state.tabs.groups.shown_of(one.id), tab.id, "{how}");
            assert_eq!(keyboard(&h), Some(question.id), "{how}: the tab's question");
        }
    }
    press_tab(&mut h, one.id);
    assert_eq!(
        h.state.focused,
        Some(one.id),
        "a press on the tab showing is one on its window"
    );
    c.destroy(ask_one);
    c.destroy(one);
    h.roundtrip(&mut c);
    assert_eq!(
        keyboard(&h),
        Some(ask_two.id),
        "the tab left when the one showing closed"
    );
}

#[test]
fn a_modal_box_mapped_beside_a_modal_dialog_comes_up_over_it_with_the_keyboard() {
    let mut h = forgetful();
    let mut c = h.connect();
    let paint = h.map_toplevel(&mut c, "test.app", 400, 300);
    let save_as = h.map_modal(&mut c, "test.app", paint, (300, 200));
    let replace = h.map_modal(&mut c, "test.app", paint, (120, 60));
    assert_eq!(
        h.state.focused,
        Some(replace.id),
        "the box takes the keyboard"
    );
    assert!(
        above(&h, replace.id, save_as.id),
        "the box is over the dialog"
    );
    for w in [save_as.id, paint.id] {
        click_in(&mut h, w);
        assert_eq!(h.state.focused, Some(replace.id), "a click under the box");
        assert!(above(&h, replace.id, save_as.id), "the box stays on top");
    }
    c.destroy(replace);
    h.roundtrip(&mut c);
    assert_eq!(h.state.focused, Some(save_as.id), "the dialog has it back");
}

#[test]
fn a_modal_dialog_shown_again_comes_up_over_a_sibling_mapped_while_it_was_hidden() {
    let mut h = forgetful();
    let mut c = h.connect();
    let paint = h.map_toplevel(&mut c, "test.app", 400, 300);
    let save_as = h.map_modal(&mut c, "test.app", paint, (300, 200));
    unmap_self(&mut h, &mut c, save_as);
    let attributes = h.map_modal(&mut c, "test.app", paint, (200, 150));
    set_parent(&mut h, &mut c, save_as, paint);
    h.resize_self(&mut c, save_as, 300, 200);
    assert_eq!(
        h.state.focused,
        Some(save_as.id),
        "shown last, it has the keyboard"
    );
    assert!(above(&h, save_as.id, attributes.id));
    click_in(&mut h, paint.id);
    assert_eq!(
        h.state.focused,
        Some(save_as.id),
        "a click on the window under both"
    );
}

#[test]
fn a_modal_box_whose_role_was_made_before_its_sibling_comes_up_over_it_when_mapped_after() {
    let mut h = forgetful();
    let mut c = h.connect();
    let paint = h.map_toplevel(&mut c, "test.app", 400, 300);
    let mut save_as = None;
    let replace = h.map_toplevel_after(&mut c, "test.app", 120, 60, |hs, c, t| {
        use wayland_protocols::xdg::dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1;
        let owner = c.side.shells[paint.shell].toplevel.clone();
        let toplevel = c.side.shells[t.shell].toplevel.clone();
        toplevel.set_parent(Some(&owner));
        let wm: XdgWmDialogV1 = c.bind("xdg_wm_dialog_v1", 1);
        wm.get_xdg_dialog(&toplevel, &c.qh(), ()).set_modal();
        hs.roundtrip(c);
        save_as = Some(hs.map_modal(c, "test.app", paint, (300, 200)));
    });
    let save_as = save_as.expect("Save As");
    assert_eq!(
        h.state.focused,
        Some(replace.id),
        "mapped last, it has the keyboard"
    );
    assert!(above(&h, replace.id, save_as.id));
    click_in(&mut h, save_as.id);
    assert_eq!(h.state.focused, Some(replace.id), "a click on Save As");
}

#[test]
fn a_modal_dialog_remapped_over_its_own_modal_box_leaves_the_box_on_top() {
    let mut h = forgetful();
    let mut c = h.connect();
    let main = h.map_toplevel(&mut c, "test.app", 400, 300);
    let options = h.map_modal(&mut c, "test.app", main, (300, 200));
    let confirm = h.map_modal(&mut c, "test.app", options, (120, 60));
    unmap_self(&mut h, &mut c, options);
    set_parent(&mut h, &mut c, options, main);
    h.resize_self(&mut c, options, 300, 200);
    assert!(
        h.state.is_owner_of(options.id, confirm.id),
        "the box keeps its owner"
    );
    for w in [main.id, options.id] {
        click_in(&mut h, w);
        assert_eq!(h.state.focused, Some(confirm.id), "a click under the box");
        assert!(above(&h, confirm.id, options.id), "the box stays on top");
    }
}

#[test]
fn a_modal_dialog_remapped_over_a_sibling_brings_its_own_box_up_over_both() {
    let mut h = forgetful();
    let mut c = h.connect();
    let main = h.map_toplevel(&mut c, "test.app", 400, 300);
    let options = h.map_modal(&mut c, "test.app", main, (300, 200));
    let confirm = h.map_modal(&mut c, "test.app", options, (120, 60));
    unmap_self(&mut h, &mut c, options);
    let find = h.map_modal(&mut c, "test.app", main, (200, 150));
    set_parent(&mut h, &mut c, options, main);
    h.resize_self(&mut c, options, 300, 200);
    for w in [main.id, find.id, options.id, confirm.id] {
        assert_eq!(h.state.modal_target(w), confirm.id, "the box covers {w:?}");
    }
    for w in [main.id, find.id, options.id] {
        click_in(&mut h, w);
        assert_eq!(h.state.focused, Some(confirm.id), "a click under the box");
        assert!(above(&h, confirm.id, options.id), "the box over its owner");
        assert!(
            above(&h, options.id, find.id),
            "shown last, over its sibling"
        );
    }
}

/// A consent prompt from the prompter's client `p`, modal and parented to `parent` of another
/// client, as an xdg-foreign import parents it.
fn map_consent_over(
    h: &mut crate::harness::Harness,
    p: &mut crate::harness::TestClient,
    parent: crate::harness::Toplevel,
) -> crate::harness::Toplevel {
    use smithay::wayland::shell::xdg::XdgToplevelSurfaceData;
    use wayland_protocols::xdg::dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1;
    h.map_toplevel_after(p, crate::mapfocus::CONSENT_APP_ID, 300, 150, |hs, p, t| {
        let toplevel = p.side.shells[t.shell].toplevel.clone();
        let wm: XdgWmDialogV1 = p.bind("xdg_wm_dialog_v1", 1);
        wm.get_xdg_dialog(&toplevel, &p.qh(), ()).set_modal();
        hs.roundtrip(p);
        let owner = hs
            .state
            .win(parent.id)
            .expect("parent")
            .wl_surface()
            .clone();
        let child = hs.state.win(t.id).expect("prompt").wl_surface().clone();
        smithay::wayland::compositor::with_states(&child, |states| {
            let data = states.data_map.get::<XdgToplevelSurfaceData>();
            crate::mutex::lock(data.expect("toplevel role")).parent = Some(owner);
        });
        hs.state.on_parent_changed(t.id);
    })
}

/// The prompt has the keyboard, and a click on it reaches its client.
fn answerable(
    h: &mut crate::harness::Harness,
    p: &mut crate::harness::TestClient,
    prompt: crate::harness::Toplevel,
) {
    assert_eq!(
        h.state.focused,
        Some(prompt.id),
        "the prompt has the keyboard"
    );
    click_in(h, prompt.id);
    h.roundtrip(p);
    assert_eq!(h.state.focused, Some(prompt.id), "a click on the prompt");
    assert!(
        p.side.buttons.contains(&(0x110, true)),
        "the press reaches the prompt"
    );
}

#[test]
fn a_consent_prompt_keeps_the_keyboard_over_a_modal_box_its_app_maps_after_it() {
    let mut h = forgetful();
    let mut c = h.connect();
    let app = h.map_toplevel(&mut c, "test.app", 400, 300);
    let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
    let prompt = map_consent_over(&mut h, &mut p, app);
    assert!(h.state.win(prompt.id).is_some_and(|w| w.consent));
    assert_eq!(
        h.state.home(prompt.id),
        app.id,
        "the prompt joins the app's family"
    );
    h.map_modal(&mut c, "test.app", app, (120, 60));
    answerable(&mut h, &mut p, prompt);
}

#[test]
fn a_consent_prompt_takes_the_keyboard_from_its_apps_modal_box() {
    let mut h = forgetful();
    let mut c = h.connect();
    let app = h.map_toplevel(&mut c, "test.app", 400, 300);
    let properties = h.map_modal(&mut c, "test.app", app, (120, 60));
    assert_eq!(h.state.focused, Some(properties.id));
    let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
    let prompt = map_consent_over(&mut h, &mut p, app);
    answerable(&mut h, &mut p, prompt);
}

#[test]
fn two_consent_prompts_of_one_app_keep_their_boxes_and_the_app_leads_to_the_older() {
    let mut h = forgetful();
    let mut c = h.connect();
    let app = h.map_toplevel(&mut c, "test.app", 400, 300);
    let mut p1 = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
    let prompt1 = map_consent_over(&mut h, &mut p1, app);
    let box1 = h.map_modal(&mut p1, "test.prompter", prompt1, (120, 60));
    let mut p2 = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
    let prompt2 = map_consent_over(&mut h, &mut p2, app);
    let box2 = h.map_modal(&mut p2, "test.prompter", prompt2, (120, 60));
    for (w, to) in [
        (app, box1),
        (prompt1, box1),
        (box1, box1),
        (prompt2, box2),
        (box2, box2),
    ] {
        assert_eq!(h.state.modal_target(w.id), to.id, "from {:?}", w.id);
    }
    h.state.focus_window(app.id);
    assert_eq!(h.state.focused, Some(box1.id));
    assert!(above(&h, prompt1.id, box2.id), "the second prompt waits");
}

#[test]
fn a_file_dialog_keeps_the_keyboard_from_a_consent_prompt_of_the_same_app() {
    let mut h = forgetful();
    let mut c = h.connect();
    let app = h.map_toplevel(&mut c, "test.app", 400, 300);
    let mut p1 = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
    let chooser = h.map_modal_of(&mut p1, "test.app", None, (300, 200));
    let owner = h.state.win(app.id).unwrap().wl_surface().clone();
    let child = h.state.win(chooser.id).unwrap().wl_surface().clone();
    smithay::wayland::compositor::with_states(&child, |states| {
        let data = states
            .data_map
            .get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>();
        crate::mutex::lock(data.expect("toplevel role")).parent = Some(owner);
    });
    h.state.on_parent_changed(chooser.id);
    let mut p2 = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
    let prompt = map_consent_over(&mut h, &mut p2, app);
    for w in [chooser, app] {
        h.state.focus_window(w.id);
        assert_eq!(h.state.focused, Some(chooser.id), "from {:?}", w.id);
    }
    assert!(above(&h, chooser.id, prompt.id));
    p1.destroy(chooser);
    h.roundtrip(&mut p1);
    assert_eq!(h.state.focused, Some(prompt.id));
}

#[test]
fn a_focused_modal_box_stacks_over_an_on_top_window_until_the_focus_leaves() {
    let mut h = forgetful();
    let mut c = h.connect();
    let pinned = h.map_toplevel(&mut c, "test.pinned", 500, 400);
    h.state.set_on_top(pinned.id, true);
    let notes = h.map_toplevel(&mut c, "test.app", 400, 300);
    let font = h.map_modal(&mut c, "test.app", notes, (300, 200));
    assert_eq!(h.state.focused, Some(font.id));
    assert!(
        above(&h, font.id, pinned.id),
        "the focused box is over the on-top window"
    );
    assert!(above(&h, pinned.id, notes.id), "its owner stays under it");

    h.state.focus_window(pinned.id);
    assert!(
        above(&h, pinned.id, font.id),
        "the on-top window covers it again"
    );
    assert!(above(&h, font.id, notes.id), "the box stays over its owner");

    h.state.focus_window(notes.id);
    assert_eq!(h.state.focused, Some(font.id));
    assert!(
        above(&h, font.id, pinned.id),
        "focused again, it comes back over"
    );
}

#[test]
fn a_box_answering_end_task_stacks_over_an_on_top_task_manager_while_it_has_the_keyboard() {
    use crate::window::FIXED_DIALOG_TAG;
    const EDITOR: i32 = i32::MAX - 820;
    const TASKMGR: i32 = i32::MAX - 821;
    let mut h = forgetful();
    let mut editor = h.connect_as(EDITOR);
    let mut taskmgr = h.connect_as(TASKMGR);
    let main = h.map_toplevel(&mut editor, "editor", 400, 300);
    let tm = h.map_toplevel(&mut taskmgr, "taskmgr", 500, 400);
    h.state.set_on_top(tm.id, true);
    h.state.focus_window(tm.id);
    assert_eq!(h.state.end_task_windows(&[EDITOR], None), 1);
    h.roundtrip(&mut editor);
    let save = h.map_dialog(
        &mut editor,
        "editor",
        Some(main),
        FIXED_DIALOG_TAG,
        (300, 200),
    );
    assert_eq!(h.state.focused, Some(save.id));
    assert!(
        above(&h, save.id, tm.id),
        "the box with no modal hint is over the on-top Task Manager"
    );
    h.state.focus_window(tm.id);
    assert!(above(&h, tm.id, save.id), "Task Manager covers it again");
}

#[test]
fn an_x11_popup_stays_over_the_focused_modal_box_it_belongs_to() {
    let mut h = forgetful();
    let mut c = h.connect();
    let pinned = h.map_toplevel(&mut c, "test.pinned", 500, 400);
    h.state.set_on_top(pinned.id, true);
    let main = h.map_toplevel(&mut c, "test.app", 400, 300);
    let dialog = h.map_modal(&mut c, "test.app", main, (300, 200));
    let list = h.map_toplevel(&mut c, "test.app", 100, 80);
    h.state.move_to(list.id, 900, 650);
    if let Some(w) = h.state.win_mut(list.id) {
        w.override_redirect = true;
    }
    h.state.focus_window(dialog.id);
    click_in(&mut h, dialog.id);
    assert_eq!(h.state.focused, Some(dialog.id));
    assert!(above(&h, dialog.id, pinned.id), "the box is lifted");
    assert!(
        above(&h, list.id, dialog.id),
        "its drop-down list stays over it"
    );
}

#[test]
fn another_programs_popup_stays_under_a_focused_on_top_window() {
    let mut h = forgetful();
    let mut c = h.connect();
    let pinned = h.map_toplevel(&mut c, "test.pinned", 500, 400);
    h.state.set_on_top(pinned.id, true);
    let mut game = h.connect();
    let splash = h.map_toplevel(&mut game, "test.game", 1024, 768);
    if let Some(w) = h.state.win_mut(splash.id) {
        w.override_redirect = true;
    }
    h.state.focus_window(pinned.id);
    h.state.focus_window(splash.id);
    assert!(
        above(&h, splash.id, pinned.id),
        "its own client's focus lifts it"
    );
    h.state.focus_window(pinned.id);
    assert_eq!(h.state.focused, Some(pinned.id));
    assert!(
        above(&h, pinned.id, splash.id),
        "the focused on-top window covers another program's popup"
    );
}

#[test]
fn a_lifted_modal_box_drops_back_when_a_layer_surface_keeps_the_keyboard() {
    let mut h = forgetful();
    let mut c = h.connect();
    let pinned = h.map_toplevel(&mut c, "test.pinned", 500, 400);
    h.state.set_on_top(pinned.id, true);
    let main = h.map_toplevel(&mut c, "test.app", 400, 300);
    let dialog = h.map_modal(&mut c, "test.app", main, (300, 200));
    assert!(above(&h, dialog.id, pinned.id));
    let mut launcher = h.connect();
    h.map_flyout(&mut launcher);
    h.state.set_minimized(main.id, true);
    assert_eq!(h.state.focused, None, "the launcher keeps the keyboard");
    assert_eq!(
        h.state.scene.parent(h.state.win(dialog.id).unwrap().tree),
        Some(h.state.layers.windows),
        "the unfocused box is back in the normal layer"
    );
}

#[test]
fn closing_a_modal_box_gives_the_keyboard_to_its_parent() {
    let mut h = forgetful();
    let mut c = h.connect();
    let folder = h.map_toplevel(&mut c, "test.app", 400, 300);
    let sibling = h.map_dialog(&mut c, "test.app", Some(folder), "", (300, 200));
    let failed = h.map_modal(&mut c, "test.app", folder, (120, 60));
    let other = h.map_toplevel(&mut c, "test.other", 100, 80);
    h.state.move_to(other.id, 900, 650);
    h.state.focus_window(other.id);
    click_in(&mut h, sibling.id);
    assert_eq!(h.state.focused, Some(failed.id));
    c.destroy(failed);
    h.roundtrip(&mut c);
    assert_eq!(
        h.state.focused,
        Some(folder.id),
        "a click on the box's sibling brought the family up, not the window behind it"
    );
    let sheet = h.map_dialog(&mut c, "test.app", Some(folder), "", (300, 200));
    let advanced = h.map_modal(&mut c, "test.app", sheet, (120, 60));
    h.state.focus_window(other.id);
    task_button(&mut h, folder.id);
    assert_eq!(h.state.focused, Some(advanced.id));
    c.destroy(advanced);
    h.roundtrip(&mut c);
    assert_eq!(
        h.state.focused,
        Some(sheet.id),
        "the sheet the box stood over, not the folder its task button named"
    );
}

#[test]
fn focusing_an_owned_window_of_a_program_behind_another_brings_its_owner_up_next_in_line() {
    let mut h = forgetful();
    let mut c = h.connect();
    let paint = h.map_toplevel(&mut c, "test.app", 400, 300);
    let recovered = h.map_modal(&mut c, "test.app", paint, (120, 60));
    let notepad = h.map_toplevel(&mut c, "test.other", 100, 80);
    h.state.move_to(notepad.id, 900, 650);
    h.state.focus_window(notepad.id);
    assert!(above(&h, notepad.id, paint.id), "the program starts behind");
    click_in(&mut h, recovered.id);
    assert_eq!(h.state.focused, Some(recovered.id));
    assert!(
        above(&h, paint.id, notepad.id),
        "a click on the box brings its window up"
    );
    assert!(above(&h, recovered.id, paint.id), "the box over its window");
    c.destroy(recovered);
    h.roundtrip(&mut c);
    assert_eq!(
        h.state.focused,
        Some(paint.id),
        "the box's window takes the keyboard after it"
    );
    let find = h.map_dialog(&mut c, "test.app", Some(paint), "", (200, 100));
    h.state.focus_window(notepad.id);
    h.state.focus_window(find.id);
    assert!(
        above(&h, paint.id, notepad.id),
        "a window it owns brings it up"
    );
    assert!(above(&h, find.id, paint.id));
    c.destroy(find);
    h.roundtrip(&mut c);
    assert_eq!(h.state.focused, Some(paint.id));
}

#[test]
fn a_family_alt_tab_hides_for_the_desktop_takes_the_keyboard_off_its_box() {
    let mut h = forgetful();
    h.state.config.switcher.desktop = true;
    let mut c = h.connect();
    let folder = h.map_toplevel(&mut c, "test.app", 400, 300);
    let sheet = h.map_dialog(&mut c, "test.app", Some(folder), "", (300, 200));
    let advanced = h.map_modal(&mut c, "test.app", sheet, (120, 60));
    let keyboard = |h: &crate::harness::Harness| {
        let held = h.state.seat.get_keyboard().and_then(|k| k.current_focus());
        h.state
            .windows
            .iter()
            .find(|w| held.as_ref() == Some(w.wl_surface()))
            .map(|w| w.id)
    };
    assert_eq!(keyboard(&h), Some(advanced.id));
    alt_tab(&mut h);
    assert!(
        h.state.win(folder.id).unwrap().minimized,
        "Alt+Tab picks the desktop"
    );
    assert_eq!(h.state.focused, None, "no hidden window is focused");
    assert_eq!(keyboard(&h), None, "the hidden box takes no keys");
    task_button(&mut h, folder.id);
    assert_eq!(h.state.focused, Some(advanced.id));
    assert_eq!(
        keyboard(&h),
        Some(advanced.id),
        "the box comes back with the keyboard"
    );
}

#[test]
fn a_task_button_whose_box_has_the_keyboard_minimizes_the_family_and_brings_it_back_to_the_box() {
    let mut h = forgetful();
    let mut c = h.connect();
    let other = h.map_toplevel(&mut c, "test.other", 300, 200);
    let folder = h.map_toplevel(&mut c, "test.app", 400, 300);
    let sheet = h.map_dialog(&mut c, "test.app", Some(folder), "", (300, 200));
    let advanced = h.map_modal(&mut c, "test.app", sheet, (120, 60));
    let keyboard = |h: &crate::harness::Harness| {
        let held = h.state.seat.get_keyboard().and_then(|k| k.current_focus());
        (h.state.windows.iter())
            .find(|w| held.as_ref() == Some(w.wl_surface()))
            .map(|w| w.id)
    };
    assert_eq!(keyboard(&h), Some(advanced.id));
    task_button(&mut h, folder.id);
    assert!(
        h.state.win(folder.id).unwrap().minimized,
        "the family hides"
    );
    assert_eq!(
        h.state.focused,
        Some(other.id),
        "the window behind takes the keyboard"
    );
    assert_eq!(keyboard(&h), Some(other.id));
    task_button(&mut h, folder.id);
    assert!(!h.state.win(folder.id).unwrap().minimized);
    assert_eq!(h.state.focused, Some(advanced.id));
    assert_eq!(
        keyboard(&h),
        Some(advanced.id),
        "the box comes back with the keyboard"
    );
}

/// The window holding the seat's keyboard.
fn keyboard(h: &crate::harness::Harness) -> Option<WindowId> {
    let held = h.state.seat.get_keyboard().and_then(|k| k.current_focus());
    (h.state.windows.iter())
        .find(|w| held.as_ref() == Some(w.wl_surface()))
        .map(|w| w.id)
}

/// A modal box with no parent yet, as a program opens one while its main window is hidden.
fn map_loose_modal(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
) -> crate::harness::Toplevel {
    use wayland_protocols::xdg::dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1;
    h.map_toplevel_after(c, "test.app", 120, 60, |hs, c, t| {
        let toplevel = c.side.shells[t.shell].toplevel.clone();
        let wm: XdgWmDialogV1 = c.bind("xdg_wm_dialog_v1", 1);
        wm.get_xdg_dialog(&toplevel, &c.qh(), ()).set_modal();
        hs.roundtrip(c);
    })
}

fn set_parent(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    child: crate::harness::Toplevel,
    parent: crate::harness::Toplevel,
) {
    let owner = c.side.shells[parent.shell].toplevel.clone();
    c.side.shells[child.shell].toplevel.set_parent(Some(&owner));
    h.roundtrip(c);
}

#[test]
fn a_modal_box_given_a_parent_over_the_focused_window_comes_up_with_the_keyboard() {
    for box_first in [true, false] {
        let mut h = forgetful();
        let mut c = h.connect();
        let other = h.map_toplevel(&mut c, "test.other", 300, 200);
        let (main, b) = if box_first {
            let b = map_loose_modal(&mut h, &mut c);
            (h.map_toplevel(&mut c, "test.app", 400, 300), b)
        } else {
            let main = h.map_toplevel(&mut c, "test.app", 400, 300);
            let b = map_loose_modal(&mut h, &mut c);
            click_in(&mut h, main.id);
            (main, b)
        };
        assert_eq!(h.state.focused, Some(main.id));
        assert!(above(&h, main.id, b.id));

        set_parent(&mut h, &mut c, b, main);
        let how = if box_first {
            "box mapped first"
        } else {
            "main clicked"
        };
        assert!(above(&h, b.id, main.id), "{how}: the box is over main");
        assert_eq!(h.state.focused, Some(b.id), "{how}: the box is focused");
        assert_eq!(keyboard(&h), Some(b.id), "{how}: the box has the keyboard");
        assert!(above(&h, main.id, other.id), "{how}: the family stays up");
    }
}

#[test]
fn a_sheet_given_a_parent_brings_the_box_over_it_up_over_the_new_owner() {
    let mut h = forgetful();
    let mut c = h.connect();
    let queue = h.map_toplevel(&mut c, "test.app", 300, 200);
    let sheet = h.map_dialog(&mut c, "test.app", Some(queue), "", (250, 150));
    let test_page = h.map_modal(&mut c, "test.app", sheet, (120, 60));
    let main = h.map_toplevel(&mut c, "test.app", 400, 300);
    assert_eq!(h.state.focused, Some(main.id));

    set_parent(&mut h, &mut c, queue, main);
    assert_eq!(h.state.focused, Some(test_page.id), "the box is focused");
    assert_eq!(keyboard(&h), Some(test_page.id), "the box has the keyboard");
    assert_eq!(
        stacking(&h),
        [main.id, queue.id, sheet.id, test_page.id],
        "each window over its owner, the box on top"
    );
}

#[test]
fn two_windows_given_one_owner_in_turn_stand_over_it_in_the_order_they_opened() {
    for behind in [false, true] {
        let mut h = forgetful();
        let mut c = h.connect();
        let queue = h.map_toplevel(&mut c, "test.app", 300, 200);
        let sheet = h.map_dialog(&mut c, "test.app", None, "", (250, 150));
        let main = h.map_toplevel(&mut c, "test.app", 400, 300);
        let other = behind.then(|| h.map_toplevel(&mut c, "test.other", 300, 200));
        let focused = other.unwrap_or(main);

        set_parent(&mut h, &mut c, queue, main);
        set_parent(&mut h, &mut c, sheet, main);
        let family = [main.id, queue.id, sheet.id];
        let want: Vec<_> = family.into_iter().chain(other.map(|o| o.id)).collect();
        assert_eq!(stacking(&h), want, "behind another program: {behind}");
        assert_eq!(h.state.focused, Some(focused.id));
    }
}

#[test]
fn a_parent_set_behind_another_program_stacks_the_family_in_its_place() {
    let mut h = forgetful();
    let mut c = h.connect();
    let b = map_loose_modal(&mut h, &mut c);
    let main = h.map_toplevel(&mut c, "test.app", 400, 300);
    let other = h.map_toplevel(&mut c, "test.other", 300, 200);
    assert_eq!(stacking(&h), [b.id, main.id, other.id]);

    set_parent(&mut h, &mut c, b, main);
    assert_eq!(
        stacking(&h),
        [main.id, b.id, other.id],
        "the box over main, both under the focused program"
    );
    assert_eq!(h.state.focused, Some(other.id), "the focus stays");
}

#[test]
fn a_parent_set_leaves_a_progress_box_over_the_modal_box_beside_it() {
    let mut h = forgetful();
    let mut c = h.connect();
    let loose = h.map_toplevel(&mut c, "test.app", 300, 200);
    let folder = h.map_toplevel(&mut c, "test.app", 400, 300);
    let progress = h.map_dialog(&mut c, "test.app", Some(folder), PROMPT_TAG, (300, 200));
    let failed = h.map_modal(&mut c, "test.app", folder, (120, 60));
    h.state.focus_window(progress.id);
    let other = h.map_toplevel(&mut c, "test.other", 300, 200);
    assert_eq!(
        stacking(&h),
        [loose.id, folder.id, failed.id, progress.id, other.id]
    );

    set_parent(&mut h, &mut c, loose, folder);
    assert_eq!(
        stacking(&h),
        [folder.id, loose.id, failed.id, progress.id, other.id],
        "the box over the window it now covers, the progress box still over the box"
    );
    assert_eq!(h.state.focused, Some(other.id));
}

#[test]
fn an_activation_of_a_window_its_box_covers_lands_on_the_box() {
    let mut h = forgetful();
    let mut c = h.connect();
    let b = map_loose_modal(&mut h, &mut c);
    let main = h.map_toplevel(&mut c, "test.app", 400, 300);
    set_parent(&mut h, &mut c, b, main);
    let other = h.map_toplevel(&mut c, "test.other", 300, 200);
    assert_eq!(h.state.focused, Some(other.id));

    let token = h.state.new_activation_token();
    c.activate(&token, main);
    h.roundtrip(&mut c);
    assert_eq!(h.state.focused, Some(b.id), "the box is focused");
    assert_eq!(keyboard(&h), Some(b.id), "the box has the keyboard");
    assert_eq!(stacking(&h), [other.id, main.id, b.id]);
}

/// The windows of `ws` whose frame shows other pixels than a fresh draw of it, which draws
/// active only the focused window.
fn stale_frames(h: &mut crate::harness::Harness, ws: &[WindowId]) -> Vec<WindowId> {
    let pixels = |h: &crate::harness::Harness, w: WindowId| {
        let frame = h.state.win(w).expect("the window").frame;
        frame.map(|b| h.state.scene.buffer_canvas(b))
    };
    (ws.iter().copied())
        .filter(|&w| {
            let shown = pixels(h, w);
            h.state.redraw_frame(w);
            pixels(h, w) != shown
        })
        .collect()
}

#[test]
fn a_progress_box_that_had_the_keyboard_draws_inactive_once_its_family_comes_back_to_the_box() {
    let mut h = forgetful();
    let mut c = h.connect();
    let folder = h.map_toplevel(&mut c, "test.app", 400, 300);
    let progress = h.map_dialog(&mut c, "test.app", Some(folder), PROMPT_TAG, (300, 200));
    let failed = h.map_modal(&mut c, "test.app", folder, (120, 60));
    click_in(&mut h, progress.id);
    assert_eq!(h.state.focused, Some(progress.id));
    let family = [folder.id, progress.id, failed.id];
    assert_eq!(stale_frames(&mut h, &family), []);

    task_button(&mut h, folder.id);
    assert!(h.state.win(folder.id).unwrap().minimized);
    task_button(&mut h, folder.id);
    assert_eq!(h.state.focused, Some(failed.id), "the box has the keyboard");
    assert_eq!(
        stale_frames(&mut h, &family),
        [],
        "only the box's frame draws active"
    );
}

/// A forgetful harness with TEST-1 (1024x768) and TEST-2 (1280x1024) to its right.
fn two_screens() -> (
    crate::harness::Harness,
    smithay::output::Output,
    smithay::output::Output,
) {
    let mut h = forgetful();
    let one = h.state.scene.outputs()[0].clone();
    let two = h.output("TEST-2", 1280, 1024);
    (h, one, two)
}

fn frame(h: &crate::harness::Harness, w: WindowId) -> Rect {
    h.state.win(w).unwrap().frame_rect()
}

fn mid(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

fn inside(r: Rect, area: Rect) -> bool {
    r.x >= area.x && r.y >= area.y && r.right() <= area.right() && r.bottom() <= area.bottom()
}

#[test]
fn a_dialog_maps_over_its_owner_on_the_owners_output_with_the_pointer_on_the_other() {
    let (mut h, one, two) = two_screens();
    let mut c = h.connect();
    let main = h.map_toplevel(&mut c, "test.app", 400, 300);
    let b = h.state.layout_box(Some(&two));
    h.state.move_to(main.id, b.x + 600, b.y + 500);
    let a = h.state.layout_box(Some(&one));
    h.pointer_to(f64::from(a.x + 10), f64::from(a.y + 10));
    let d = h.map_dialog(&mut c, "test.app", Some(main), "", (200, 100));
    assert_eq!(mid(frame(&h, d.id)), mid(frame(&h, main.id)));
}

#[test]
fn a_box_over_a_dialog_maps_over_the_dialog_inside_the_owners_output() {
    let (mut h, one, two) = two_screens();
    let mut c = h.connect();
    let main = h.map_toplevel(&mut c, "test.app", 400, 300);
    let b = h.state.layout_box(Some(&two));
    h.state.move_to(main.id, b.x - 100, b.y + 200);
    let a = h.state.layout_box(Some(&one));
    h.pointer_to(f64::from(a.x + 10), f64::from(a.y + 10));
    let d = h.map_dialog(&mut c, "test.app", Some(main), "", (600, 200));
    let area = h.state.usable_area(Some(&two));
    let df = frame(&h, d.id);
    assert_eq!(
        df.x, area.x,
        "pushed right, inside TEST-2 where its owner's centre is"
    );
    assert_eq!(mid(df).1, mid(frame(&h, main.id)).1);
    let g = h.map_dialog(&mut c, "test.app", Some(d), "", (200, 80));
    let gf = frame(&h, g.id);
    assert_eq!(mid(gf), mid(df), "centred over the dialog");
    assert!(inside(gf, area), "{gf:?} inside {area:?}");
}

#[test]
fn a_window_without_an_owner_opens_on_the_pointers_output() {
    let (mut h, _, two) = two_screens();
    let mut c = h.connect();
    h.map_toplevel(&mut c, "test.app", 400, 300);
    let area = h.state.usable_area(Some(&two));
    h.pointer_to(f64::from(area.x + 10), f64::from(area.y + 10));
    let w = h.map_toplevel(&mut c, "test.other", 300, 200);
    let f = frame(&h, w.id);
    assert!(inside(f, area), "{f:?} inside {area:?}");
}

#[test]
fn a_closing_box_gives_the_keyboard_to_its_owner_not_a_program_that_mapped_behind_it() {
    const APP: i32 = i32::MAX - 831;
    const OTHER: i32 = i32::MAX - 832;
    let mut h = forgetful();
    let mut c = h.connect_as(APP);
    let mut o = h.connect_as(OTHER);
    let main = h.map_toplevel(&mut c, "test.app", 400, 300);
    let sheet = h.map_dialog(&mut c, "test.app", Some(main), "", (300, 200));
    let test_page = h.map_modal(&mut c, "test.app", sheet, (120, 60));
    let late = h.map_toplevel(&mut o, "test.other", 300, 200);
    assert_eq!(
        h.state.focused,
        Some(test_page.id),
        "the late window maps behind"
    );

    c.destroy(test_page);
    h.roundtrip(&mut c);
    assert_eq!(
        h.state.focused,
        Some(sheet.id),
        "the sheet the box stood over"
    );
    assert_eq!(keyboard(&h), Some(sheet.id), "the sheet has the keyboard");
    assert_eq!(
        stale_frames(&mut h, &[main.id, sheet.id, late.id]),
        [],
        "only the sheet draws active"
    );
    assert_eq!(
        stacking(&h),
        [late.id, main.id, sheet.id],
        "the family stays over the late window"
    );
}

#[test]
fn create_new_task_finds_only_a_task_manager_window_of_the_caller() {
    use crate::mapfocus::TASKMGR_APP_ID;
    const TASKMGR: i32 = i32::MAX - 840;
    const OTHER: i32 = i32::MAX - 841;
    let mut h = forgetful();
    let mut tm = h.connect_as(TASKMGR);
    let mut other = h.connect_as(OTHER);
    let w = h.map_toplevel(&mut tm, TASKMGR_APP_ID, 500, 400);
    h.map_toplevel(&mut other, "test.launcher", 300, 200);
    assert_eq!(
        h.state.task_manager_frame_of(TASKMGR),
        Some(frame(&h, w.id))
    );
    assert_eq!(h.state.task_manager_frame_of(OTHER), None);
}

#[test]
fn an_ask_with_bounds_caps_an_xdg_clients_limits_and_keeps_an_x11_windows() {
    let min_900 = super::SizeLimits {
        min: (900, 900),
        max: (None, None),
    };
    let fixed = super::SizeLimits {
        min: (900, 900),
        max: (Some(900), Some(900)),
    };
    let (zone, most) = ((500, 700), (1000, 700));
    let ask = |l: super::SizeLimits, bounds| crate::snap::commit_size(zone, l.within(most, bounds));
    assert_eq!(ask(min_900, false), (900, 900), "X11: its minimum");
    assert_eq!(
        ask(min_900, true),
        (900, 700),
        "xdg: its minimum inside the bounds"
    );
    assert_eq!(
        ask(fixed, true),
        (900, 700),
        "xdg: a fixed size inside the bounds"
    );
    assert_eq!(ask(fixed, false), (900, 900), "X11: its fixed size");
}

#[test]
fn the_lock_suspends_every_window_until_unlock_and_asks_no_new_size() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    let b = h.map_toplevel(&mut c, "b", 400, 300);
    h.roundtrip(&mut c);
    let asked = |c: &crate::harness::TestClient| [a, b].map(|t| c.side.shells[t.shell].asked());
    let before = asked(&c);
    crate::lockview::lock(&mut h.state);
    h.roundtrip(&mut c);
    assert!(c.heard_suspended(a) && c.heard_suspended(b));
    assert_eq!(asked(&c), before, "the configure keeps each size");
    crate::lockview::unlock(&mut h.state);
    h.roundtrip(&mut c);
    assert!(!c.heard_suspended(a) && !c.heard_suspended(b));
    assert_eq!(asked(&c), before, "the configure keeps each size");
}

#[test]
fn a_window_minimized_under_the_lock_stays_suspended_after_unlock() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    let b = h.map_toplevel(&mut c, "b", 300, 200);
    h.state.set_minimized(a.id, true);
    crate::lockview::lock(&mut h.state);
    h.roundtrip(&mut c);
    assert!(c.heard_suspended(a) && c.heard_suspended(b));
    crate::lockview::unlock(&mut h.state);
    h.roundtrip(&mut c);
    assert!(c.heard_suspended(a), "a is still minimized");
    assert!(!c.heard_suspended(b), "b shows");
}

#[test]
fn a_window_on_another_desktop_is_suspended_until_it_shows() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    let b = h.map_toplevel(&mut c, "b", 300, 200);
    h.state.set_desktop_count(2);
    h.state.move_to_desktop(&[a.id], 1);
    h.roundtrip(&mut c);
    assert!(c.heard_suspended(a), "a is on desktop 2");
    assert!(!c.heard_suspended(b), "b shows");
    h.state.switch_desktop(1);
    h.roundtrip(&mut c);
    assert!(!c.heard_suspended(a), "desktop 2 shows a");
    assert!(c.heard_suspended(b), "b is on desktop 1");
    h.state.move_to_desktop(&[b.id], 1);
    h.roundtrip(&mut c);
    assert!(!c.heard_suspended(b), "b moved to the desktop shown");
    h.state.switch_desktop(0);
    h.state.set_all_desktops(a.id, true);
    h.roundtrip(&mut c);
    assert!(!c.heard_suspended(a), "a on every desktop shows");
    assert!(c.heard_suspended(b), "b stays on desktop 2");
}

#[test]
fn a_recheck_with_nothing_changed_sends_no_configure() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    let b = h.map_toplevel(&mut c, "b", 300, 200);
    h.state.set_minimized(a.id, true);
    h.roundtrip(&mut c);
    let heard = |c: &crate::harness::TestClient| [a, b].map(|t| c.side.shells[t.shell].configures);
    let before = heard(&c);
    crate::idle::inhibition_changed(&mut h.state);
    h.roundtrip(&mut c);
    assert_eq!(heard(&c), before);
}

#[test]
fn a_dialog_given_an_owner_on_another_desktop_goes_there_suspended() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let other = h.map_toplevel(&mut c, "other", 300, 200);
    let owner = h.map_toplevel(&mut c, "owner", 300, 200);
    let dialog = h.map_toplevel(&mut c, "dialog", 200, 100);
    h.state.set_desktop_count(2);
    h.state.move_to_desktop(&[owner.id], 1);
    assert_eq!(h.state.focused, Some(dialog.id));
    set_parent(&mut h, &mut c, dialog, owner);
    h.roundtrip(&mut c);
    let tree = h.state.win(dialog.id).unwrap().tree;
    assert!(!h.state.scene.enabled(tree), "it left with its owner");
    assert!(c.heard_suspended(dialog));
    assert_eq!(h.state.focused, Some(other.id), "the keyboard stays here");
    c.side.shells[dialog.shell].toplevel.set_parent(None);
    h.roundtrip(&mut c);
    assert!(
        !h.state.scene.enabled(tree),
        "it stays on its owner's desktop"
    );
    assert!(c.heard_suspended(dialog));
}

#[test]
fn a_dialog_of_a_minimized_owner_hides_and_suspends_with_it() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let owner = h.map_toplevel(&mut c, "owner", 300, 200);
    let dialog = h.map_dialog(&mut c, "owner", Some(owner), "", (200, 100));
    h.state.set_minimized(owner.id, true);
    h.roundtrip(&mut c);
    let tree = h.state.win(dialog.id).unwrap().tree;
    assert!(!h.state.scene.enabled(tree));
    assert!(c.heard_suspended(dialog));
    h.state.set_minimized(owner.id, false);
    h.roundtrip(&mut c);
    assert!(h.state.scene.enabled(tree));
    assert!(!c.heard_suspended(dialog));
}

#[test]
fn a_dialog_mapping_over_a_minimized_owner_waits_hidden_while_the_owner_asks_for_attention() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let other = h.map_toplevel(&mut c, "other", 300, 200);
    let owner = h.map_toplevel(&mut c, "owner", 300, 200);
    h.state.set_minimized(owner.id, true);
    h.roundtrip(&mut c);
    let dialog = h.map_dialog(&mut c, "owner", Some(owner), "", (200, 100));
    let tree = h.state.win(dialog.id).unwrap().tree;
    assert!(!h.state.scene.enabled(tree), "it waits with its owner");
    assert!(c.heard_suspended(dialog));
    assert_eq!(h.state.focused, Some(other.id), "the keyboard stays");
    assert!(h.state.win(owner.id).unwrap().attention.is_some());
    h.state.set_minimized(owner.id, false);
    h.roundtrip(&mut c);
    assert!(h.state.scene.enabled(tree), "it comes up with its owner");
    assert!(!c.heard_suspended(dialog));
    assert!(h.state.win(owner.id).unwrap().attention.is_none());
}

#[test]
fn focusing_a_dialog_of_a_minimized_owner_restores_the_owner() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let owner = h.map_toplevel(&mut c, "owner", 300, 200);
    let dialog = h.map_dialog(&mut c, "owner", Some(owner), "", (200, 100));
    h.state.set_minimized(owner.id, true);
    h.state.focus_window(dialog.id);
    h.roundtrip(&mut c);
    assert!(!h.state.win(owner.id).unwrap().minimized);
    assert!(h.state.scene.enabled(h.state.win(dialog.id).unwrap().tree));
    assert_eq!(h.state.focused, Some(dialog.id));
    assert!(!c.heard_suspended(dialog));
}

#[test]
fn a_dialog_mapping_with_a_trusted_activation_brings_its_minimized_owner_up() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let owner = h.map_toplevel(&mut c, "owner", 300, 200);
    h.state.set_minimized(owner.id, true);
    h.roundtrip(&mut c);
    let dialog = h.map_toplevel_after(&mut c, "owner", 200, 100, |hs, c, t| {
        let o = c.side.shells[owner.shell].toplevel.clone();
        c.side.shells[t.shell].toplevel.set_parent(Some(&o));
        hs.roundtrip(c);
        hs.state.win_mut(t.id).unwrap().activate_on_map = Some(crate::activation::Ask {
            made: std::time::Instant::now(),
            hold: crate::activation::Hold::Lifetime,
            drop: None,
        });
    });
    assert!(!h.state.win(owner.id).unwrap().minimized);
    assert!(h.state.scene.enabled(h.state.win(dialog.id).unwrap().tree));
    assert_eq!(h.state.focused, Some(dialog.id));
}

#[test]
fn a_dialog_of_a_minimized_owner_shows_once_the_owner_is_destroyed() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let owner = h.map_toplevel(&mut c, "owner", 300, 200);
    let dialog = h.map_dialog(&mut c, "owner", Some(owner), "", (200, 100));
    h.state.set_minimized(owner.id, true);
    h.roundtrip(&mut c);
    c.destroy(owner);
    h.roundtrip(&mut c);
    assert!(h.state.scene.enabled(h.state.win(dialog.id).unwrap().tree));
    assert!(!c.heard_suspended(dialog));
}

#[test]
fn a_dialog_of_a_minimized_owner_shows_once_the_owner_unmaps() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let owner = h.map_toplevel(&mut c, "owner", 300, 200);
    let dialog = h.map_dialog(&mut c, "owner", Some(owner), "", (200, 100));
    h.state.set_minimized(owner.id, true);
    h.roundtrip(&mut c);
    unmap_self(&mut h, &mut c, owner);
    assert!(h.state.scene.enabled(h.state.win(dialog.id).unwrap().tree));
    assert!(!c.heard_suspended(dialog));
}

#[test]
fn focusing_a_dialog_restores_its_owner_without_its_attention() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let owner = h.map_toplevel(&mut c, "owner", 300, 200);
    let dialog = h.map_dialog(&mut c, "owner", Some(owner), "", (200, 100));
    h.state.set_minimized(owner.id, true);
    h.state.ask_attention(owner.id);
    h.state.focus_window(dialog.id);
    assert!(!h.state.win(owner.id).unwrap().minimized);
    assert!(h.state.win(owner.id).unwrap().attention.is_none());
}

#[test]
fn a_focused_window_given_a_minimized_owner_hides_with_it() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let other = h.map_toplevel(&mut c, "other", 300, 200);
    let owner = h.map_toplevel(&mut c, "owner", 300, 200);
    let dialog = h.map_toplevel(&mut c, "dialog", 200, 100);
    h.state.set_minimized(owner.id, true);
    assert_eq!(h.state.focused, Some(dialog.id));
    set_parent(&mut h, &mut c, dialog, owner);
    h.roundtrip(&mut c);
    let tree = h.state.win(dialog.id).unwrap().tree;
    assert!(!h.state.scene.enabled(tree));
    assert!(c.heard_suspended(dialog));
    assert_eq!(h.state.focused, Some(other.id));
}

/// Switches `t` to the client's frame and back, letting it draw the size each switch asks for;
/// the frame after each switch.
fn frame_after_switching_frames(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    t: crate::harness::Toplevel,
) -> [crate::raster::Rect; 2] {
    [true, false].map(|csd| {
        h.state.set_csd(t.id, csd);
        h.roundtrip(c);
        let asked = c.side.shells[t.shell].asked();
        h.resize_self(c, t, asked.0, asked.1);
        h.roundtrip(c);
        h.state.win(t.id).unwrap().frame_rect()
    })
}

#[test]
fn a_maximized_frame_switch_keeps_the_usable_area() {
    let mut h = forgetful();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    let asked = c.side.shells[t.shell].asked();
    h.resize_self(&mut c, t, asked.0, asked.1);
    let area = h.state.usable_area_for_window(t.id);
    assert_eq!(h.state.win(t.id).unwrap().frame_rect(), area);
    assert_eq!(
        frame_after_switching_frames(&mut h, &mut c, t),
        [area, area]
    );
    assert!(h.state.win(t.id).unwrap().maximized);
}

#[test]
fn a_half_snapped_frame_switch_keeps_its_zone() {
    let mut h = forgetful();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    let area = h.state.usable_area_for_window(t.id);
    let half = crate::raster::Rect::new(area.x, area.y, area.width / 2, area.height);
    h.state.snap_to_zone(t.id, half);
    h.roundtrip(&mut c);
    let asked = c.side.shells[t.shell].asked();
    h.resize_self(&mut c, t, asked.0, asked.1);
    assert_eq!(h.state.win(t.id).unwrap().frame_rect(), half);
    assert_eq!(
        frame_after_switching_frames(&mut h, &mut c, t),
        [half, half]
    );
    let win = h.state.win(t.id).unwrap();
    assert_eq!(
        win.zone.as_ref().map(|z| z.at),
        Some((half.x, half.y)),
        "the zone still holds the window"
    );
}

#[test]
fn a_minimized_window_closed_from_outside_comes_up_when_its_save_box_maps() {
    use crate::menuview::MenuKind;
    use crate::winmenu::WindowMenuRow;
    use reprisebus::tray::WindowAct;
    const EDITOR: i32 = i32::MAX - 917;
    const TASKMGR: i32 = i32::MAX - 918;
    #[derive(Debug, Clone, Copy)]
    enum Ask {
        EndTask,
        EndTaskByProcess,
        Close,
        WindowMenuClose,
    }
    let mut h = crate::harness::Harness::new();
    h.output("o", 800, 600);
    let mut editor = h.connect_as(EDITOR);
    let mut taskmgr = h.connect_as(TASKMGR);
    let main = h.map_toplevel(&mut editor, "notepad", 300, 200);
    let tm = h.map_toplevel(&mut taskmgr, "taskmgr", 300, 200);
    for ask in [
        Ask::EndTask,
        Ask::EndTaskByProcess,
        Ask::Close,
        Ask::WindowMenuClose,
    ] {
        h.state.set_minimized(main.id, true);
        h.state.focus_window(tm.id);
        h.roundtrip(&mut editor);
        match ask {
            Ask::EndTask => {
                assert!(h.state.task_window(main.id.raw(), WindowAct::EndTask, None));
            }
            Ask::EndTaskByProcess => assert_eq!(h.state.end_task_windows(&[EDITOR], None), 1),
            Ask::Close => assert!(h.state.task_window(main.id.raw(), WindowAct::Close, None)),
            Ask::WindowMenuClose => {
                h.state.open_window_menu(main.id, (10, 590), true);
                let close = match &h.state.menus[0].kind {
                    MenuKind::Window { rows, .. } => {
                        rows.iter().position(|r| *r == Some(WindowMenuRow::Close))
                    }
                    _ => None,
                };
                h.state
                    .menu_activate(0, close.expect("the window menu's Close"));
            }
        }
        h.roundtrip(&mut editor);
        assert!(
            h.state.win(main.id).expect("the editor").minimized,
            "{ask:?}: the window stays down until its program answers"
        );
        let save = h.map_modal(&mut editor, "notepad", main, (200, 100));
        assert!(
            !h.state.win(main.id).expect("the editor").minimized,
            "{ask:?}: it comes up"
        );
        assert_eq!(
            h.state.focused,
            Some(save.id),
            "{ask:?}: the save box has the keys"
        );
        assert_eq!(
            stacking(&h).last(),
            Some(&save.id),
            "{ask:?}: the save box is on top"
        );
        assert!(
            above(&h, main.id, tm.id),
            "{ask:?}: the window is over Task Manager"
        );
        editor.destroy(save);
        h.roundtrip(&mut editor);
    }
}

#[test]
fn close_group_on_minimized_windows_that_close_without_asking_brings_none_up() {
    use crate::menuview::MenuKind;
    use crate::taskbar::WindowListRow;
    let mut config = crate::config::Config::default();
    config.taskbar.pinned = false;
    config.taskbar.buttons = crate::config::TaskbarButtons::Combine;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let ws = [0; 3].map(|_| h.map_toplevel(&mut c, "test.app", 300, 200));
    let other = h.map_toplevel(&mut c, "test.other", 300, 200);
    for w in ws {
        h.state.set_minimized(w.id, true);
    }
    h.state.focus_window(other.id);
    let tree = h.state.bars[0].tree;
    let i = (h.state.bars[0].slots.iter())
        .position(|s| s.windows.len() == 3)
        .expect("one button holds the three windows");
    h.state.open_window_list(tree, i);
    let close = match &h.state.menus[0].kind {
        MenuKind::WindowList { rows, .. } => {
            rows.iter().position(|r| *r == Some(WindowListRow::Close))
        }
        _ => None,
    };
    h.state
        .menu_activate(0, close.expect("the window list's Close Group"));
    h.roundtrip(&mut c);
    assert_eq!(c.side.closes.len(), 3, "each is asked to close");
    for w in ws {
        assert!(
            h.state.win(w.id).expect("the window").minimized,
            "{w:?} stays down"
        );
    }
    assert_eq!(h.state.focused, Some(other.id), "the keyboard stays put");
}

#[test]
fn the_save_box_of_a_hidden_tab_closed_from_outside_brings_the_tab_up() {
    use reprisebus::tray::WindowAct;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "test.a", 500, 300);
    let b = h.map_toplevel(&mut c, "test.b", 500, 300);
    h.state.join_tabs(b.id, a.id, usize::MAX, false);
    h.state.select_tab(a.id);
    h.roundtrip(&mut c);
    assert!(h.state.win(b.id).expect("the tab").tab_hidden);
    assert!(h.state.task_window(b.id.raw(), WindowAct::Close, None));
    h.roundtrip(&mut c);
    let save = h.map_modal(&mut c, "test.b", b, (200, 100));
    assert!(
        !h.state.win(b.id).expect("the tab").tab_hidden,
        "its tab is picked"
    );
    assert!(
        h.state
            .scene
            .enabled(h.state.win(save.id).expect("the box").tree)
    );
    assert_eq!(h.state.focused, Some(save.id), "the save box has the keys");
}

#[test]
fn a_hidden_tab_closed_on_the_strip_comes_up_when_its_save_box_maps() {
    use crate::harness::LEFT;
    use crate::input::BTN_MIDDLE;
    for (button, on_close_box) in [(LEFT, true), (BTN_MIDDLE, false)] {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.a", 500, 300);
        let b = h.map_toplevel(&mut c, "test.b", 500, 300);
        h.state.join_tabs(b.id, a.id, usize::MAX, false);
        h.state.select_tab(a.id);
        h.state.focus_window(a.id);
        h.roundtrip(&mut c);
        let shown = h.state.win(a.id).expect("the shown tab");
        let (r, caption) = (shown.frame_rect(), shown.geom.caption);
        let (x, y) = (r.x..r.right())
            .flat_map(|x| (r.y..r.y + caption.y + caption.height).map(move |y| (x, y)))
            .map(|(x, y)| (f64::from(x), f64::from(y)))
            .find(|&(x, y)| {
                (h.state.tab_at(a.id, x, y))
                    .is_some_and(|(hit, w)| w == b.id && hit.close == on_close_box)
            })
            .expect("the hidden tab");
        h.pointer_to(x, y);
        h.button(button, true);
        h.button(button, false);
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes, [b.shell], "{button}: asked to close");
        assert!(
            h.state.win(b.id).expect("the tab").tab_hidden,
            "{button}: it stays hidden until its program answers"
        );
        let save = h.map_modal(&mut c, "test.b", b, (200, 100));
        assert!(
            !h.state.win(b.id).expect("the tab").tab_hidden,
            "{button}: its tab is picked"
        );
        let tree = h.state.win(save.id).expect("the box").tree;
        assert!(h.state.scene.enabled(tree), "{button}: the save box shows");
        assert_eq!(
            h.state.focused,
            Some(save.id),
            "{button}: the save box has the keys"
        );
    }
}

/// Snap assist beside a snapped `test.kept`, offering `test.editor`, whose card's close button is clicked.
/// The editor's client runs as `pid`.
fn card_closed(
    pid: i32,
    minimized: bool,
) -> (
    crate::harness::Harness,
    [crate::harness::TestClient; 2],
    crate::harness::Toplevel,
) {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut editor = h.connect_as(pid);
    let mut other = h.connect_as(pid - 1);
    let main = h.map_toplevel(&mut editor, "test.editor", 300, 200);
    let kept = h.map_toplevel(&mut other, "test.kept", 300, 200);
    h.state.set_minimized(main.id, minimized);
    h.state.focus_window(kept.id);
    h.state.key_snap(crate::snap::Dir::Left);
    h.roundtrip(&mut other);
    let [card, close] = h.state.assist_card(main.id).expect("the editor's card");
    h.pointer_to(card.0, card.1);
    h.click(close.0, close.1);
    h.roundtrip(&mut editor);
    assert_eq!(editor.side.closes, [main.shell], "asked to close");
    assert!(h.state.snap_assist_open(), "the cards wait on the close");
    (h, [editor, other], main)
}

#[test]
fn a_minimized_window_closed_on_its_snap_assist_card_comes_up_when_its_save_box_maps() {
    let (mut h, [mut editor, _other], main) = card_closed(i32::MAX - 4_310, true);
    assert!(
        h.state.win(main.id).expect("the editor").minimized,
        "it stays down until its program answers"
    );
    let save = h.map_modal(&mut editor, "test.editor", main, (200, 100));
    assert!(
        !h.state.win(main.id).expect("the editor").minimized,
        "it comes up"
    );
    assert_eq!(h.state.focused, Some(save.id), "the save box has the keys");
    assert_eq!(stacking(&h).last(), Some(&save.id), "and is on top");
    assert!(!h.state.snap_assist_open(), "the cards go");
}

#[test]
fn snap_assist_goes_for_what_a_closed_cards_program_opens_and_for_nothing_else() {
    const PID: i32 = i32::MAX - 4_320;
    let (mut h, [mut editor, mut other], _main) = card_closed(PID, false);
    h.map_toplevel(&mut other, "test.kept", 200, 100);
    assert!(
        h.state.snap_assist_open(),
        "another program's window leaves the cards up"
    );
    h.map_modal_of(&mut editor, "test.editor", None, (200, 100));
    assert!(
        !h.state.snap_assist_open(),
        "a question with no owner takes them down"
    );

    let (mut h, [mut editor, _other], _main) = card_closed(PID, false);
    let ask = h.map_modal_of(&mut editor, "test.editor", None, (200, 100));
    assert!(!h.state.snap_assist_open());
    assert_eq!(h.state.focused, Some(ask.id), "it gets the keys");

    let (mut h, _clients, main) = card_closed(PID, false);
    h.button(crate::harness::LEFT, true);
    h.button(crate::harness::LEFT, false);
    h.state.ping_runs_out(main.id);
    assert!(
        (h.state.dialogs.views.iter()).any(|v| v.dialog.end_program_pid() == Some(PID)),
        "End Program for the window that did not close"
    );
    assert!(!h.state.snap_assist_open(), "End Program takes them down");
}

#[test]
fn snap_assist_on_the_next_zone_still_goes_for_a_window_closed_on_the_zone_before() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1920, 1080);
    let mut editor = h.connect_as(i32::MAX - 4_330);
    let mut other = h.connect_as(i32::MAX - 4_331);
    let main = h.map_toplevel(&mut editor, "test.editor", 300, 200);
    let picked = h.map_toplevel(&mut other, "test.picked", 300, 200);
    h.map_toplevel(&mut other, "test.left", 300, 200);
    let kept = h.map_toplevel(&mut other, "test.kept", 300, 200);
    (h.state).apply_layout(&out, crate::snap::quarters(), true, kept.id, 0);
    h.roundtrip(&mut other);
    assert_eq!(h.state.assist_zones(), Some(vec![1, 2, 3]));
    let [card, close] = h.state.assist_card(main.id).expect("the editor's card");
    h.pointer_to(card.0, card.1);
    h.click(close.0, close.1);
    h.roundtrip(&mut editor);
    assert_eq!(editor.side.closes, [main.shell], "asked to close");
    let [card, _] = h.state.assist_card(picked.id).expect("a card to pick");
    h.click(card.0, card.1);
    h.roundtrip(&mut other);
    assert_eq!(h.state.assist_zones(), Some(vec![2, 3]), "the next zone");

    h.map_toplevel(&mut other, "test.more", 300, 200);
    assert!(h.state.snap_assist_open(), "another program's window");
    h.map_modal(&mut editor, "test.editor", main, (200, 100));
    assert!(!h.state.snap_assist_open(), "the cards go");
}

#[test]
fn a_tab_typed_in_keeps_the_keyboard_when_a_script_closes_its_hidden_tab_over_the_bus() {
    use reprisebus::tray::WindowAct;
    const KEY_A: u32 = 30;
    for act in [WindowAct::Close, WindowAct::EndTask] {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.a", 500, 300);
        let b = h.map_toplevel(&mut c, "test.b", 500, 300);
        h.state.join_tabs(b.id, a.id, usize::MAX, false);
        h.state.select_tab(a.id);
        h.roundtrip(&mut c);
        let typed = |h: &mut crate::harness::Harness| {
            h.key(KEY_A, true);
            h.key(KEY_A, false);
        };
        typed(&mut h);
        assert!(h.state.task_window(b.id.raw(), act, None));
        h.roundtrip(&mut c);
        typed(&mut h);
        h.map_modal(&mut c, "test.b", b, (200, 100));
        assert_eq!(
            h.state.focused,
            Some(a.id),
            "{act:?}: the tab typed in keeps the keyboard"
        );
        let tab = h.state.win(b.id).expect("the closed tab");
        assert!(tab.tab_hidden, "{act:?}: the closed tab stays hidden");
    }
}

#[test]
fn a_key_into_the_shown_tab_after_a_close_keeps_the_closed_tabs_box_hidden() {
    use reprisebus::tray::WindowAct;
    const KEY_A: u32 = 30;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "test.a", 500, 300);
    let b = h.map_toplevel(&mut c, "test.b", 500, 300);
    h.state.join_tabs(b.id, a.id, usize::MAX, false);
    h.state.select_tab(a.id);
    h.roundtrip(&mut c);
    assert_eq!(h.state.focused, Some(a.id));
    assert!(h.state.task_window(b.id.raw(), WindowAct::Close, None));
    h.roundtrip(&mut c);
    h.key(KEY_A, true);
    h.key(KEY_A, false);
    let save = h.map_modal(&mut c, "test.b", b, (200, 100));
    assert_eq!(
        h.state.focused,
        Some(a.id),
        "the tab typed in keeps the keyboard"
    );
    assert!(
        !h.state.win(a.id).expect("the tab").tab_hidden,
        "and stays shown"
    );
    assert!(h.state.win(b.id).expect("the tab").tab_hidden);
    assert!(
        !h.state
            .scene
            .enabled(h.state.win(save.id).expect("the box").tree)
    );
    assert!(
        h.state.win(b.id).expect("the tab").attention.is_some(),
        "its button asks"
    );
}

#[test]
fn close_group_brings_up_each_minimized_window_of_one_program_that_answers() {
    let (mut h, mut c, ws) = close_group_of_minimized::<2>();
    for w in ws {
        let save = h.map_modal(&mut c, "test.app", w, (200, 100));
        assert!(
            !h.state.win(w.id).expect("the window").minimized,
            "{w:?} comes up"
        );
        let tree = h.state.win(save.id).expect("the box").tree;
        assert!(h.state.scene.enabled(tree), "{w:?}'s box shows");
    }
}

/// `N` minimized windows of one program, closed through their button's Close Group.
fn close_group_of_minimized<const N: usize>() -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    [crate::harness::Toplevel; N],
) {
    use crate::menuview::MenuKind;
    use crate::taskbar::WindowListRow;
    let mut config = crate::config::Config::default();
    config.taskbar.pinned = false;
    config.taskbar.buttons = crate::config::TaskbarButtons::Combine;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let ws = [0; N].map(|_| h.map_toplevel(&mut c, "test.app", 300, 200));
    let other = h.map_toplevel(&mut c, "test.other", 300, 200);
    for w in ws {
        h.state.set_minimized(w.id, true);
    }
    h.state.focus_window(other.id);
    let tree = h.state.bars[0].tree;
    let i = (h.state.bars[0].slots.iter())
        .position(|s| s.windows.len() == N)
        .expect("one button holds the program's windows");
    h.state.open_window_list(tree, i);
    let close = match &h.state.menus[0].kind {
        MenuKind::WindowList { rows, .. } => {
            rows.iter().position(|r| *r == Some(WindowListRow::Close))
        }
        _ => None,
    };
    h.state
        .menu_activate(0, close.expect("the window list's Close Group"));
    h.roundtrip(&mut c);
    (h, c, ws)
}

/// Longer than a close's mark lasts.
const SLOW_ANSWER: std::time::Duration =
    crate::mapfocus::CLOSE_ANSWER.saturating_add(std::time::Duration::from_secs(1));

#[test]
fn close_group_brings_up_each_window_of_a_program_that_asks_one_box_at_a_time() {
    let (mut h, mut c, ws) = close_group_of_minimized::<3>();
    for w in ws {
        let save = h.map_modal(&mut c, "test.app", w, (200, 100));
        assert!(
            !h.state.win(w.id).expect("the window").minimized,
            "{w:?} comes up"
        );
        crate::harness::clock::advance(SLOW_ANSWER);
        c.destroy(save);
        h.roundtrip(&mut c);
    }
}

#[test]
fn a_box_mapping_before_the_one_answered_goes_still_brings_its_window_up() {
    let (mut h, mut c, [a, b]) = close_group_of_minimized::<2>();
    let first = h.map_modal(&mut c, "test.app", a, (200, 100));
    crate::harness::clock::advance(SLOW_ANSWER);
    h.map_modal(&mut c, "test.app", b, (200, 100));
    c.destroy(first);
    h.roundtrip(&mut c);
    assert!(
        !h.state.win(b.id).expect("the window").minimized,
        "the second window comes up"
    );
}

#[test]
fn a_window_whose_box_was_cancelled_stays_down_when_its_program_asks_again() {
    let (mut h, mut c, [a, b]) = close_group_of_minimized::<2>();
    let save = h.map_modal(&mut c, "test.app", a, (200, 100));
    crate::harness::clock::advance(SLOW_ANSWER);
    c.destroy(save);
    h.roundtrip(&mut c);
    h.state.set_minimized(a.id, true);
    h.map_modal(&mut c, "test.app", a, (200, 100));
    assert!(
        h.state.win(a.id).expect("the window").minimized,
        "the window already answered stays down"
    );
    h.map_modal(&mut c, "test.app", b, (200, 100));
    assert!(
        !h.state.win(b.id).expect("the window").minimized,
        "the window still waiting comes up"
    );
}

#[test]
fn the_save_box_of_a_minimized_window_on_another_desktop_brings_it_up_there() {
    const EDITOR: i32 = i32::MAX - 927;
    const TASKMGR: i32 = i32::MAX - 928;
    let config = crate::config::Config {
        base: repriseconf::config::Config {
            workspaces: 2,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let mut editor = h.connect_as(EDITOR);
    let mut taskmgr = h.connect_as(TASKMGR);
    let main = h.map_toplevel(&mut editor, "notepad", 300, 200);
    let tm = h.map_toplevel(&mut taskmgr, "taskmgr", 300, 200);
    h.state.move_to_desktop(&[main.id], 1);
    h.state.set_minimized(main.id, true);
    h.state.focus_window(tm.id);
    assert_eq!(h.state.end_task_windows(&[EDITOR], None), 1);
    h.roundtrip(&mut editor);
    let save = h.map_modal(&mut editor, "notepad", main, (200, 100));
    assert_eq!(
        h.state.desktops.current, 0,
        "the view stays on Task Manager's desktop"
    );
    assert_eq!(h.state.focused, Some(tm.id), "Task Manager keeps the keys");
    assert!(
        !h.state.win(main.id).expect("the editor").minimized,
        "restored on its desktop"
    );
    assert!(
        h.state.win(save.id).expect("the box").attention.is_some(),
        "the box asks"
    );
}

#[test]
fn a_window_mapping_taller_than_the_work_area_is_asked_to_fit_it_and_keeps_its_width() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 868, 1300);
    h.roundtrip(&mut c);
    let area = h.state.usable_area(Some(&out));
    let win = h.state.win(t.id).expect("window");
    let r = win.frame_rect();
    assert_eq!(win.client_w, 868, "the width it asked for");
    assert_eq!(r.height, area.height, "as tall as the work area");
    assert!(
        r.y >= area.y && r.bottom() <= area.bottom(),
        "{r:?} inside the work area {area:?}"
    );
}

#[test]
fn a_second_window_of_an_app_mapping_taller_than_the_work_area_fits_inside_it() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let area = h.state.usable_area(Some(&out));
    for _ in 0..2 {
        let t = h.map_toplevel(&mut c, "test.app", 868, 1300);
        h.roundtrip(&mut c);
        let r = h.state.win(t.id).expect("window").frame_rect();
        assert!(
            r.y >= area.y && r.bottom() <= area.bottom(),
            "{r:?} inside the work area {area:?}"
        );
    }
}

#[test]
fn a_window_whose_minimum_passes_the_work_area_is_asked_down_to_its_minimum_and_placed_at_it() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.open_toplevel(&mut c, "test.app", |t| t.set_min_size(868, 1200));
    c.side.shells[t.shell].floor = (868, 1200);
    h.resize_self(&mut c, t, 868, 1300);
    h.roundtrip(&mut c);
    let area = h.state.usable_area(Some(&out));
    let win = h.state.win(t.id).expect("window");
    let most = crate::window::area_client(&h.state.config.theme.metrics, area, win.chrome());
    let asks = &c.side.shells[t.shell].asks;
    assert!(
        asks.contains(&(868, 1200)),
        "asked down to its minimum: {asks:?}"
    );
    let r = win.frame_rect();
    assert_eq!(win.client_h, 1200, "it keeps its minimum");
    assert_eq!(
        (r.y, r.height),
        (area.y, 1200 + area.height - most.1),
        "placed at its minimum, its top on the work area's"
    );
}

/// Answer Xwayland's last frame on `out`, so it draws the size X11 window `w` was given, and
/// wait for it.
fn x11_drawn(h: &mut crate::harness::Harness, w: super::WindowId, out: &smithay::output::Output) {
    h.show_frames();
    crate::backend::send_frame_callbacks(&mut h.state, out);
    h.x11_settle(w);
}

/// X11 window `w`'s frame lies inside `out`'s work area and is as tall as it.
fn assert_fits_x11(h: &crate::harness::Harness, w: super::WindowId, out: &smithay::output::Output) {
    let area = h.state.usable_area(Some(out));
    let r = h.state.win(w).expect("window").frame_rect();
    assert_eq!(r.height, area.height, "as tall as the work area");
    assert!(
        area.contains(r.x, r.y) && r.bottom() <= area.bottom(),
        "{r:?} inside the work area {area:?}"
    );
}

#[test]
fn an_x11_window_with_size_hints_mapping_taller_than_the_work_area_fits_it() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1920, 1080);
    let Some(x) = h.connect_x11() else {
        return;
    };
    let hints = x11rb::properties::WmSizeHints::new();
    let w = h.map_x11_hinted(&x, "test.tall", (868, 1300), (0, 0), &hints);
    x11_drawn(&mut h, w, &out);
    assert_eq!(h.state.win(w).expect("window").client_w, 868);
    assert_fits_x11(&h, w, &out);
}

#[test]
fn an_x11_window_placing_itself_taller_than_the_work_area_fits_it_where_it_placed_itself() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1920, 1080);
    let Some(x) = h.connect_x11() else {
        return;
    };
    let hints = x11rb::properties::WmSizeHints::new();
    let w = h.map_x11_hinted(&x, "test.tall", (868, 1300), (300, 400), &hints);
    x11_drawn(&mut h, w, &out);
    let win = h.state.win(w).expect("window");
    assert_eq!(win.x + win.geom.client.x, 300, "at the left it set");
    assert_fits_x11(&h, w, &out);
}

/// The program of X11 window `w` sets WM_NORMAL_HINTS with minimum `min`, which Reprise takes.
fn x11_sets_minimum(
    h: &mut crate::harness::Harness,
    x: &crate::harness::x11::X11Client,
    w: super::WindowId,
    min: (i32, i32),
) {
    let xid = (h.state.win(w).and_then(super::Window::x11))
        .expect("an X11 window")
        .window_id();
    let mut hints = x11rb::properties::WmSizeHints::new();
    hints.min_size = Some(min);
    (hints.set(
        x.conn(),
        xid,
        x11rb::protocol::xproto::AtomEnum::WM_NORMAL_HINTS,
    ))
    .unwrap();
    x11rb::connection::Connection::flush(x.conn()).unwrap();
    h.until("the window takes its hints", |s| {
        s.win(w).is_some_and(|x| x.size_limits().min == min)
    });
}

#[test]
fn an_x11_window_mapping_taller_than_the_work_area_before_its_size_hints_fits_it_once_they_come() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1920, 1080);
    let Some(x) = h.connect_x11() else {
        return;
    };
    let w = h.map_x11(&x, "test.tall", 868, 1300);
    h.x11_settle(w);
    let area = h.state.usable_area(Some(&out));
    let r = h.state.win(w).expect("window").frame_rect();
    assert!(
        r.height > area.height,
        "it keeps its size until it sets hints"
    );
    x11_sets_minimum(&mut h, &x, w, (400, 300));
    x11_drawn(&mut h, w, &out);
    assert_fits_x11(&h, w, &out);
}

#[test]
fn an_x11_window_placing_its_client_at_the_screen_top_gets_its_title_bar_on_screen() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1920, 1080);
    let Some(x) = h.connect_x11() else {
        return;
    };
    let mut hints = x11rb::properties::WmSizeHints::new();
    hints.position = Some((
        x11rb::properties::WmSizeHintsSpecification::UserSpecified,
        113,
        14,
    ));
    let w = h.map_x11_hinted(&x, "test.top", (400, 300), (113, 14), &hints);
    x11_drawn(&mut h, w, &out);
    let win = h.state.win(w).expect("window");
    assert!(win.geom.client.y > 14, "a title bar taller than the gap");
    let area = h.state.usable_area(Some(&out));
    assert_eq!(
        (win.x + win.geom.client.x, win.y),
        (113, area.y),
        "at the left it set, its frame's top on the work area's"
    );
}

#[test]
fn an_x11_window_placing_itself_far_above_every_output_stays_there() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1920, 1080);
    let Some(x) = h.connect_x11() else {
        return;
    };
    let hints = x11rb::properties::WmSizeHints::new();
    let w = h.map_x11_hinted(&x, "test.parked", (400, 300), (100, -5000), &hints);
    x11_drawn(&mut h, w, &out);
    let win = h.state.win(w).expect("window");
    assert_eq!(win.y + win.geom.client.y, -5000);
}

#[test]
fn an_x11_window_is_kept_with_the_user_size_its_program_asked() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1920, 1080);
    let Some(x) = h.connect_x11() else {
        return;
    };
    let mut hints = x11rb::properties::WmSizeHints::new();
    hints.size = Some((
        x11rb::properties::WmSizeHintsSpecification::UserSpecified,
        400,
        300,
    ));
    let w = h.map_x11_hinted(&x, "test.asked", (400, 300), (0, 0), &hints);
    x11_drawn(&mut h, w, &out);
    h.state.remember_window(w, false);
    let set = h.state.output_set();
    let kept = h.state.wm.kept.get(&set, "test.asked").expect("kept");
    assert_eq!(kept.asked, Some((400, 300)));
}

#[test]
fn an_x11_window_placing_itself_on_a_second_output_keeps_its_place_and_size_there() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1920, 1080);
    let large = h.output("TEST-2", 2560, 1440);
    let Some(x) = h.connect_x11() else {
        return;
    };
    let b = h.state.layout_box(Some(&large));
    let at = (b.x + 80, b.y + 60);
    let to = |v: i32| i16::try_from(v).expect("a place in range");
    let hints = x11rb::properties::WmSizeHints::new();
    let w = h.map_x11_hinted(&x, "test.tall", (868, 1300), (to(at.0), to(at.1)), &hints);
    x11_drawn(&mut h, w, &large);
    let win = h.state.win(w).expect("window");
    assert_eq!(
        (win.x + win.geom.client.x, win.client_h),
        (at.0, 1300),
        "at the left it set, as tall as it opened"
    );
    let r = win.frame_rect();
    let area = h.state.usable_area(Some(&large));
    assert!(
        area.contains(r.x, r.y) && r.bottom() <= area.bottom(),
        "{r:?} inside the second output's work area {area:?}"
    );
}

#[test]
fn an_x11_window_the_user_moved_before_its_size_hints_stays_where_it_was_put() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1920, 1080);
    let Some(x) = h.connect_x11() else {
        return;
    };
    let w = h.map_x11(&x, "test.tall", 868, 1300);
    h.x11_settle(w);
    let area = h.state.usable_area(Some(&out));
    h.state.move_to(w, area.x + 100, area.y + 50);
    h.state.user_placed(w);
    let before = h.state.win(w).expect("window").frame_rect();
    x11_sets_minimum(&mut h, &x, w, (400, 300));
    x11_drawn(&mut h, w, &out);
    assert_eq!(
        h.state.win(w).expect("window").frame_rect(),
        before,
        "where and as big as the user left it"
    );
}

#[test]
fn a_window_asking_to_open_maximized_and_drawing_taller_than_the_work_area_hears_only_maximized_sizes()
 {
    let mut h = forgetful();
    let mut c = h.connect();
    let t = h.open_toplevel(&mut c, "asker", |t| t.set_maximized());
    let first = c.side.shells[t.shell].asked();
    h.resize_self(&mut c, t, 1024, 1300);
    h.roundtrip(&mut c);
    let asks = &c.side.shells[t.shell].asks;
    assert!(
        asks.iter().all(|&a| a == first),
        "every ask is the maximized {first:?}: {asks:?}"
    );
    assert!(h.state.win(t.id).is_some_and(|w| w.maximized));
}

#[test]
fn a_modal_box_left_open_by_a_client_that_hangs_up_leaves_its_surface_held_by_nothing() {
    use smithay::wayland::compositor::with_states;
    use std::sync::Arc;
    struct Marker(#[allow(dead_code)] Arc<()>);
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let main = h.map_toplevel(&mut c, "test.app", 400, 300);
    let modal = h.map_modal(&mut c, "test.app", main, (300, 200));
    let marker = Arc::new(());
    let freed = Arc::downgrade(&marker);
    let surface = h.state.win(modal.id).unwrap().wl_surface().clone();
    with_states(&surface, |s| {
        s.data_map.insert_if_missing_threadsafe(|| Marker(marker))
    });
    drop(surface);
    c.hang_up();
    h.run_for(50);
    assert!(h.state.win(modal.id).is_none(), "the box's window is gone");
    assert!(
        freed.upgrade().is_none(),
        "nothing in the session holds the box's surface"
    );
}

/// A 300x200 window under Glass with a 30-row blur band.
fn band_window() -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    WindowId,
) {
    let mut h = crate::harness::Harness::with_config(glass_config("glass"));
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let w = h.map_toplevel(&mut c, "test.app", 300, 200).id;
    h.state.win_mut(w).unwrap().blur = vec![Rect::new(0, 0, 300, 30)];
    h.state.redraw_frame(w);
    (h, c, w)
}

fn glass_config(style: &str) -> crate::config::Config {
    crate::config::Config::parse(&format!(
        "[appearance]\ninterface = \"glass\"\n[glass]\nstyle = \"{style}\"\n"
    ))
    .unwrap()
}

#[test]
fn the_glass_under_a_client_is_drawn_again_only_when_it_looks_different() {
    let (mut h, _c, w) = band_window();
    let s = &mut h.state;
    let step = |s: &mut State, what: &str, drawn: u32| {
        let before = s.win(w).unwrap().client_glass[0].draws;
        s.redraw_frame(w);
        let g = &s.win(w).unwrap().client_glass[0];
        assert_eq!(g.draws - before, drawn, "{what}");
        let kept = s.scene.buffer_canvas(g.buffer).unwrap();
        s.win_mut(w).unwrap().client_glass[0].drawn = None;
        s.redraw_frame(w);
        let g = &s.win(w).unwrap().client_glass[0];
        let fresh = s.scene.buffer_canvas(g.buffer).unwrap();
        assert!(kept == fresh, "{what}: the canvas is a fresh one's");
    };
    step(s, "nothing changed", 0);
    s.win_mut(w).unwrap().blur = vec![Rect::new(0, 0, 300, 40)];
    step(s, "a deeper band", 1);
    let focused = s.focused.take();
    step(s, "no longer active", 1);
    s.focused = focused;
    step(s, "active again", 1);
    s.config.theme = glass_config("onyx").theme.clone();
    step(s, "another style", 1);
}

#[test]
fn the_glass_under_a_maximized_client_is_one_pixel_stretched() {
    let (mut h, _c, w) = band_window();
    let s = &mut h.state;
    let canvas = |s: &State| {
        let g = &s.win(w).unwrap().client_glass[0];
        let size = s.scene.buffer_size(g.buffer).unwrap();
        (size, s.scene.buffer_canvas(g.buffer).unwrap())
    };
    let restored = canvas(s);
    assert_eq!(restored.1.len(), 300 * 30);
    for style in ["glass", "onyx"] {
        s.config.theme = glass_config(style).theme.clone();
        s.set_maximized(w, true);
        let (size, pixel) = canvas(s);
        assert_eq!(pixel.len(), 1, "{style}");
        assert_eq!(size, (300, 30).into(), "{style}: the band's own size");
        for active in [true, false] {
            for scale in [1, 2] {
                let theme = crate::theme::Theme {
                    active,
                    ..s.config.theme.scaled(scale)
                };
                let draw = |w: i32, h: i32| {
                    let mut c = Canvas::new(w as u32, h as u32);
                    let band = Rect::new(-7, 0, 1000, 80);
                    reprisekit::look::draw_client_glass(&mut c, &theme, band, 700, true);
                    c.pixels
                };
                let one = draw(1, 1)[0];
                assert!(draw(990, 80).iter().all(|p| *p == one), "{style} {active}");
            }
        }
        s.set_maximized(w, false);
    }
    s.config.theme = glass_config("glass").theme.clone();
    s.redraw_frame(w);
    assert!(canvas(s) == restored, "restored, the whole band again");
}
