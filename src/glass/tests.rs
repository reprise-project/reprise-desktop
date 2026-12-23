use reprisekit::classic::frame::{Chrome, Edges};
use reprisekit::glass::CORNER;

use super::*;

#[test]
fn a_square_topped_shape_cuts_only_its_bottom_corners() {
    let pane = Pane {
        shapes: vec![PaneShape {
            rect: Rect::new(0, 0, 40, 11),
            corner: &[5, 3, 2, 1, 1, 1],
            square_bottom: false,
            square_top: true,
            square_left: false,
            square_right: false,
        }],
        holes: vec![],
    };
    let rows = drawn_shapes(&pane, Material::Frosted, 1.0);
    assert_eq!(rows.first().map(|r| r.0.x), Some(0), "the top row is whole");
    assert_eq!(rows.last().map(|r| r.0.x), Some(5), "the bottom row is cut");
    let round = drawn_shapes(&pane, Material::Molten, 1.0);
    assert_eq!(round[0].1, [0.0, 0.0, 7.0, 7.0]);
}

fn fast(on: bool) -> Settings {
    Settings {
        fast_drag: on,
        ..Settings::default()
    }
}

fn drag() -> Interaction {
    Interaction::Move {
        window: crate::window::WindowId::next(),
        dx: 0.0,
        dy: 0.0,
        origin: None,
        was_snapped: None,
        start: crate::input::MoveStart::default(),
        press: (0.0, 0.0),
        snap: None,
        armed: false,
        grabbed: None,
        bar: false,
        caption: false,
    }
}

#[test]
fn a_drag_blurs_coarse_with_fast_drag_and_full_without() {
    assert_eq!(quality(&drag(), &fast(true)), Quality::Coarse);
    assert_eq!(quality(&drag(), &fast(false)), Quality::Full);
}

#[test]
fn a_resize_blurs_coarse_too() {
    let resize = Interaction::Resize {
        window: crate::window::WindowId::next(),
        edges: Edges::RIGHT,
        start: Rect::new(0, 0, 100, 100),
        cx: 0.0,
        cy: 0.0,
        keyboard: None,
        owed: None,
    };
    assert_eq!(quality(&resize, &fast(true)), Quality::Coarse);
}

#[test]
fn once_the_drag_ends_the_blur_is_full() {
    assert_eq!(quality(&Interaction::Idle, &fast(true)), Quality::Full);
}

#[test]
fn a_flyout_pane_lies_under_the_border_and_leaves_the_panel_clear() {
    let pane = flyout_pane((112, 40), 8, &[3, 1, 1]);
    assert_eq!(pane.shapes.len(), 1);
    assert_eq!(pane.shapes[0].rect, Rect::new(0, 0, 112, 40));
    assert_eq!(pane.shapes[0].corner, &[3, 1, 1]);
    assert_eq!(pane.holes, vec![Rect::new(8, 8, 96, 24)]);
}

#[test]
fn a_frame_pane_is_the_whole_frame_round_cornered_around_its_client() {
    let m = reprisekit::theme::Theme::default().metrics;
    let g = FrameGeometry::layout(&m, 200, 100, false, Chrome::WINDOW);
    let p = frame_pane(&g, CORNER, false);
    assert_eq!(
        p.shapes,
        vec![PaneShape {
            rect: Rect::new(0, 0, g.total.0, g.total.1),
            corner: CORNER,
            square_bottom: false,
            square_top: false,
            square_left: false,
            square_right: false,
        }]
    );
    assert_eq!(p.holes, vec![g.client]);
    assert_eq!(p.extent(), Size::from(g.total));
}

#[test]
fn frosted_glass_steps_its_corners_as_the_art_and_molten_rounds_them() {
    let pane = Pane {
        shapes: vec![PaneShape {
            rect: Rect::new(10, 20, 40, 30),
            corner: &[3, 1],
            square_bottom: false,
            square_top: false,
            square_left: false,
            square_right: false,
        }],
        holes: Vec::new(),
    };
    assert_eq!(
        drawn_shapes(&pane, Material::Frosted, 1.0),
        vec![
            (Rect::new(13, 20, 34, 1), [0.0; 4]),
            (Rect::new(11, 21, 38, 1), [0.0; 4]),
            (Rect::new(10, 22, 40, 26), [0.0; 4]),
            (Rect::new(11, 48, 38, 1), [0.0; 4]),
            (Rect::new(13, 49, 34, 1), [0.0; 4]),
        ]
    );
    assert_eq!(
        drawn_shapes(&pane, Material::Molten, 1.0),
        vec![(Rect::new(10, 20, 40, 30), [3.0; 4])]
    );
}

#[test]
fn a_frames_glass_rounds_its_corners_above_scale_1_as_its_chrome_does() {
    let m = reprisekit::theme::Theme::default().metrics;
    let g = FrameGeometry::layout(&m, 200, 100, false, Chrome::WINDOW);
    let frame = frame_pane(&g, CORNER, false);
    let whole = vec![(Rect::new(0, 0, g.total.0, g.total.1), [7.0; 4])];
    for scale in [1.25, 1.5, 2.0, 3.0] {
        assert_eq!(
            drawn_shapes(&frame, Material::Frosted, scale),
            whole,
            "Frosted at {scale}: whole, round"
        );
        assert_eq!(drawn_shapes(&frame, Material::Smoked, scale), whole);
    }
    assert_eq!(
        drawn_shapes(&frame, Material::Frosted, 1.0).len(),
        9,
        "stepped at scale 1: 5, 3, 2 and 1 px in at each end, the middle whole"
    );
}

#[test]
fn a_square_bottomed_shape_cuts_its_top_corners_only() {
    let pane = Pane {
        shapes: vec![PaneShape {
            rect: Rect::new(10, 20, 40, 30),
            corner: &[3, 1],
            square_bottom: true,
            square_top: false,
            square_left: false,
            square_right: false,
        }],
        holes: Vec::new(),
    };
    assert_eq!(
        drawn_shapes(&pane, Material::Frosted, 1.0),
        vec![
            (Rect::new(13, 20, 34, 1), [0.0; 4]),
            (Rect::new(11, 21, 38, 1), [0.0; 4]),
            (Rect::new(10, 22, 40, 28), [0.0; 4]),
        ]
    );
    assert_eq!(
        drawn_shapes(&pane, Material::Molten, 1.0),
        vec![(Rect::new(10, 20, 40, 30), [3.0, 3.0, 0.0, 0.0])]
    );
}

#[test]
fn a_shape_square_on_its_right_cuts_only_its_left_corners() {
    let pane = Pane {
        shapes: vec![PaneShape {
            rect: Rect::new(10, 20, 40, 30),
            corner: &[3, 1],
            square_bottom: false,
            square_top: false,
            square_left: false,
            square_right: true,
        }],
        holes: Vec::new(),
    };
    assert_eq!(
        drawn_shapes(&pane, Material::Frosted, 1.0),
        vec![
            (Rect::new(13, 20, 37, 1), [0.0; 4]),
            (Rect::new(11, 21, 39, 1), [0.0; 4]),
            (Rect::new(10, 22, 40, 26), [0.0; 4]),
            (Rect::new(11, 48, 39, 1), [0.0; 4]),
            (Rect::new(13, 49, 37, 1), [0.0; 4]),
        ]
    );
    assert_eq!(
        drawn_shapes(&pane, Material::Molten, 1.0),
        vec![(Rect::new(10, 20, 40, 30), [3.0, 0.0, 0.0, 3.0])]
    );
}

#[test]
fn a_shape_square_at_both_ends_is_one_rect() {
    let pane = Pane {
        shapes: vec![PaneShape {
            rect: Rect::new(10, 20, 40, 30),
            corner: &[3, 1],
            square_bottom: true,
            square_top: true,
            square_left: false,
            square_right: false,
        }],
        holes: Vec::new(),
    };
    let whole = vec![(Rect::new(10, 20, 40, 30), [0.0; 4])];
    assert_eq!(drawn_shapes(&pane, Material::Frosted, 1.0), whole);
    assert_eq!(drawn_shapes(&pane, Material::Molten, 1.0), whole);
}

#[test]
fn a_maximized_frame_pane_is_square() {
    let m = reprisekit::theme::Theme::default().metrics;
    let g = FrameGeometry::layout(&m, 200, 100, true, Chrome::WINDOW);
    assert!(frame_pane(&g, CORNER, true).shapes[0].corner.is_empty());
}

#[test]
fn physical_rects_are_scaled_from_the_node_and_meet_without_gaps() {
    let at = Point::from((10.0, 20.0));
    assert_eq!(
        physical(Rect::new(3, 4, 5, 6), at, Scale::from(1.0)),
        Rectangle::new((13, 24).into(), (5, 6).into())
    );
    assert_eq!(
        physical(Rect::new(3, 4, 5, 6), at, Scale::from(2.0)),
        Rectangle::new((16, 28).into(), (10, 12).into())
    );
    let s = Scale::from(1.25);
    let a = physical(Rect::new(0, 0, 3, 3), at, s);
    let b = physical(Rect::new(3, 0, 3, 3), at, s);
    assert_eq!(a.loc.x + a.size.w, b.loc.x, "neighbours meet at 1.25");
}

fn solid(x: i32, y: i32, w: i32, h: i32, alpha: f32) -> SolidElem {
    SolidElem::new(
        Id::new(),
        Rectangle::new((x, y).into(), (w, h).into()),
        0usize,
        [0.5, 0.5, 0.5, alpha],
        smithay::backend::renderer::element::Kind::Unspecified,
    )
}

type SolidElem = smithay::backend::renderer::element::solid::SolidColorRenderElement;

#[test]
fn glass_under_an_opaque_cover_does_not_show() {
    let s = Scale::from(1.0);
    let glass = solid(10, 10, 100, 40, 0.5);
    let made = [glass.id().clone()];
    let cover = solid(0, 0, 200, 200, 1.0);
    assert!(!shows_glass(&made, &[cover, glass], s));
}

#[test]
fn glass_shows_past_a_cover_that_misses_part_of_it() {
    let s = Scale::from(1.0);
    let glass = solid(10, 10, 100, 40, 0.5);
    let made = [glass.id().clone()];
    let part = solid(0, 0, 100, 200, 1.0);
    let see_through = solid(0, 0, 200, 200, 0.9);
    assert!(shows_glass(&made, &[part, glass.clone()], s));
    assert!(
        shows_glass(&made, &[see_through, glass.clone()], s),
        "a translucent cover hides nothing"
    );
    let below = solid(0, 0, 200, 200, 1.0);
    assert!(shows_glass(&made, &[glass, below], s), "a cover beneath");
}

#[test]
fn a_frames_glass_reads_its_ring_and_not_its_client() {
    let m = reprisekit::theme::Theme::default().metrics;
    let g = FrameGeometry::layout(&m, 400, 300, false, Chrome::WINDOW);
    let pass = Pass {
        settings: Settings::default(),
        ..Pass::default()
    };
    let at = Point::from((100.0, 50.0));
    let reads = Reads::of(
        &frame_pane(&g, CORNER, false),
        at,
        (1000, 800).into(),
        1.0,
        &pass,
    );
    let has = |rects: &[Rectangle<i32, Physical>], x: i32, y: i32| {
        rects.iter().any(|r| r.contains((x, y)))
    };
    let c = g.client;
    let (cx, cy) = (100 + c.x + c.width / 2, 50 + c.y + c.height / 2);
    assert!(!has(&reads.needed, cx, cy), "the client's middle");
    assert!(
        !has(&reads.reach, cx, cy),
        "a change there shows in no glass"
    );
    assert!(
        !has(&reads.feeds, cx, cy),
        "the output's backdrop is not drawn there"
    );
    assert!(has(&reads.needed, 100 + g.total.0 / 2, 52), "the caption");
}

#[test]
fn a_frames_glass_says_it_reads_beneath_its_ring_as_far_as_its_feed_and_not_its_clients_middle() {
    let m = reprisekit::theme::Theme::default().metrics;
    let g = FrameGeometry::layout(&m, 400, 300, false, Chrome::WINDOW);
    let pane = frame_pane(&g, CORNER, false);
    let c = g.client;
    let middle = Rectangle::new(
        (c.x + c.width / 2, c.y + c.height / 2).into(),
        (1, 1).into(),
    );
    for material in [Material::Frosted, Material::Smoked, Material::Molten] {
        for (quality, scale) in [
            (Quality::Full, 1.0),
            (Quality::Coarse, 1.0),
            (Quality::Full, 1.5),
            (Quality::Full, 2.0),
        ] {
            let pass = Pass {
                settings: Settings {
                    material,
                    ..Settings::default()
                },
                quality,
                output: (1600, 1200).into(),
                lead: lead(quality, scale),
                ..Pass::default()
            };
            let said = reads_beneath(&pane, &pass, scale);
            let at = Point::from((60.0 * scale, 30.0 * scale));
            let reads = Reads::of(&pane, at, pass.output, scale, &pass);
            let s = &pass.settings;
            let r = reprisefx::blur::reach(s.blur, material, quality, scale);
            for n in &reads.needed {
                let read = Rectangle::new(
                    (n.loc.x - r, n.loc.y - r).into(),
                    (n.size.w + 2 * r, n.size.h + 2 * r).into(),
                );
                let read = layout(read, (-60, -30).into(), scale);
                let far = read.loc + read.size.to_point() - Point::from((1, 1));
                for corner in [read.loc, far] {
                    let corner = Rectangle::new(corner, (1, 1).into());
                    assert!(
                        said.iter().any(|x| x.contains_rect(corner)),
                        "{material:?} {quality:?} x{scale}: {corner:?} of {read:?}"
                    );
                }
            }
            assert!(
                !said.iter().any(|r| r.overlaps(middle)),
                "{material:?} {quality:?} x{scale}: nothing under the client's middle"
            );
        }
    }
}

#[test]
fn a_frames_glass_is_fed_from_past_what_its_blur_reads() {
    let m = reprisekit::theme::Theme::default().metrics;
    let g = FrameGeometry::layout(&m, 400, 300, false, Chrome::WINDOW);
    let pane = frame_pane(&g, CORNER, false);
    for material in [Material::Frosted, Material::Smoked, Material::Molten] {
        for quality in [Quality::Full, Quality::Coarse] {
            let pass = Pass {
                settings: Settings {
                    material,
                    ..Settings::default()
                },
                quality,
                ..Pass::default()
            };
            let reads = Reads::of(&pane, (100.0, 50.0).into(), (1000, 800).into(), 1.0, &pass);
            let feed = reads.feed.unwrap();
            let s = &pass.settings;
            let r = reprisefx::blur::reach(s.blur, material, quality, 1.0);
            for n in &reads.needed {
                let read = Rectangle::new(
                    (n.loc.x - r, n.loc.y - r).into(),
                    (n.size.w + 2 * r, n.size.h + 2 * r).into(),
                )
                .intersection(Rectangle::from_size((1000, 800).into()))
                .unwrap();
                assert!(
                    feed.contains_rect(read),
                    "{material:?} {quality:?}: {read:?}"
                );
            }
        }
    }
}

fn test_output() -> Output {
    let o = Output::new(
        "test".into(),
        smithay::output::PhysicalProperties {
            size: (0, 0).into(),
            subpixel: smithay::output::Subpixel::Unknown,
            make: "Reprise".into(),
            model: "test".into(),
            serial_number: String::new(),
        },
    );
    let mode = smithay::output::Mode {
        size: (200, 120).into(),
        refresh: 60_000,
    };
    o.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        Some(smithay::output::Scale::Integer(1)),
        Some((0, 0).into()),
    );
    o
}

fn red_over_a_caption(blur_frames: bool) -> Option<u32> {
    let mut renderer = match reprisefx::headless::renderer() {
        Ok(r) => r,
        Err(e) => {
            reprisekit::pins::skipped(&e);
            return None;
        }
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (200, 120), [1.0; 4]);
    let windows = scene.tree_create(root);
    let lower = scene.tree_create(windows);
    let chrome = scene.tree_create(lower);
    leave_out(&mut scene, chrome);
    scene.rect_create(chrome, (200, 40), [0.0, 0.0, 0.0, 1.0]);
    let upper = scene.tree_create(windows);
    scene.set_position(upper, 40, 16);
    let chrome = scene.tree_create(upper);
    leave_out(&mut scene, chrome);
    let mut glass = Backdrop::new(&ctx);
    glass.set(&mut scene, &ctx, chrome, Some(sheet_pane((120, 80), &[])));
    let output = test_output();
    let settings = Settings {
        blur_frames,
        streaks: false,
        transmission: [100; 3],
        inactive_lift: 0,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    ctx.begin(&output, settings, Quality::Full, Hold::No);
    ctx.update_backdrop(&mut renderer, &scene, &output, clear, true);
    let elements = scene.render_elements_for(&mut renderer, &output);
    let mut target = crate::offscreen::Target::new(&mut renderer, (200, 120).into(), 1.0).unwrap();
    target.render(&mut renderer, &elements).unwrap();
    let canvas = target.read(&mut renderer).unwrap();
    Some((canvas.pixels[24 * 200 + 100] >> 16) & 0xFF)
}

#[test]
fn glass_over_another_windows_caption_shows_it_blurred_unless_blur_frames_is_off() {
    let Some(on) = red_over_a_caption(true) else {
        return;
    };
    assert!(on < 80, "the black caption shows through the glass: {on}");
    let off = red_over_a_caption(false).unwrap();
    assert!(
        off > 230,
        "off, glass shows the white under the caption: {off}"
    );
}

#[test]
fn closed_glass_leaves_the_placed_list_with_blur_frames_off() {
    let mut renderer = match reprisefx::headless::renderer() {
        Ok(r) => r,
        Err(e) => {
            reprisekit::pins::skipped(&e);
            return;
        }
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    for _ in 0..100 {
        let chrome = scene.tree_create(root);
        leave_out(&mut scene, chrome);
        let mut glass = Backdrop::new(&ctx);
        glass.set(&mut scene, &ctx, chrome, Some(sheet_pane((40, 20), &[])));
        scene.destroy(chrome);
    }
    let output = test_output();
    let settings = Settings {
        blur_frames: false,
        ..Settings::default()
    };
    ctx.begin(&output, settings, Quality::Full, Hold::No);
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    ctx.update_backdrop(&mut renderer, &scene, &output, clear, true);
    assert_eq!(ctx.nodes.borrow().len(), 0);
}

/// A wallpaper-like node that counts the walks asking for its elements.
struct Counted(Rc<Cell<u32>>);

impl CustomNode<GlesRenderer> for Counted {
    fn size(&self) -> Size<i32, Logical> {
        (320, 200).into()
    }
    fn in_backdrop(&self) -> bool {
        true
    }
    fn elements(
        &self,
        _renderer: &mut GlesRenderer,
        _location: Point<f64, Physical>,
        _scale: Scale<f64>,
        _alpha: f32,
    ) -> Vec<CustomElement<GlesRenderer>> {
        self.0.set(self.0.get() + 1);
        Vec::new()
    }
}

#[test]
fn the_outputs_backdrop_walks_the_scene_once_for_pieces_apart() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let walks = Rc::new(Cell::new(0));
    scene.custom_create(root, Box::new(Counted(walks.clone())));
    let windows = scene.tree_create(root);
    let _left = glass_window(&mut scene, &ctx, windows, (0, 0), (40, 30), None);
    let _right = glass_window(&mut scene, &ctx, windows, (260, 160), (40, 30), None);
    let output = test_output_of(320, 200);
    ctx.begin(&output, Settings::default(), Quality::Full, Hold::No);
    let (area, seen) = (Rectangle::from_size((320, 200).into()), (320, 200).into());
    let reads = ctx.reads_on(&scene, area, seen, 1.0, &[]);
    let cuts = pieces(reads.iter().filter_map(|r| r.feed).map(|f| shrunk(f, 2)));
    assert_eq!(cuts.len(), 2, "the two glasses read apart: {cuts:?}");
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    ctx.update_backdrop(&mut renderer, &scene, &output, clear, true);
    assert_eq!(walks.get(), 1);
}

/// A solid element that captures the frame beneath it, as glass without a source does.
struct Capturing(smithay::backend::renderer::element::solid::SolidColorRenderElement);

impl Element for Capturing {
    fn id(&self) -> &Id {
        self.0.id()
    }
    fn current_commit(&self) -> CommitCounter {
        self.0.current_commit()
    }
    fn src(&self) -> Rectangle<f64, BufferCoords> {
        self.0.src()
    }
    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.0.geometry(scale)
    }
    fn is_framebuffer_effect(&self) -> bool {
        true
    }
}

impl RenderElement<GlesRenderer> for Capturing {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, BufferCoords>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        RenderElement::<GlesRenderer>::draw(&self.0, frame, src, dst, damage, opaque_regions, cache)
    }
    fn capture_framebuffer(
        &self,
        _frame: &mut GlesFrame<'_, '_>,
        _src: Rectangle<f64, BufferCoords>,
        _dst: Rectangle<i32, Physical>,
        _cache: &UserDataMap,
    ) -> Result<(), GlesError> {
        Ok(())
    }
}

/// A 20x20 node in the backdrop drawing one [`Capturing`] element.
struct CaptureNode(Id);

impl CustomNode<GlesRenderer> for CaptureNode {
    fn size(&self) -> Size<i32, Logical> {
        (20, 20).into()
    }
    fn in_backdrop(&self) -> bool {
        true
    }
    fn elements(
        &self,
        _renderer: &mut GlesRenderer,
        location: Point<f64, Physical>,
        scale: Scale<f64>,
        _alpha: f32,
    ) -> Vec<CustomElement<GlesRenderer>> {
        let size = Size::<i32, Logical>::from((20, 20))
            .to_f64()
            .to_physical(scale);
        let geometry = Rectangle::new(location, size).to_i32_round();
        let solid = smithay::backend::renderer::element::solid::SolidColorRenderElement::new(
            self.0.clone(),
            geometry,
            CommitCounter::default(),
            [1.0, 0.0, 0.0, 1.0],
            Kind::Unspecified,
        );
        vec![CustomElement::new(Capturing(solid))]
    }
}

#[test]
fn a_capturing_element_crops_the_outputs_backdrop_only_under_glass() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let capture = scene.custom_create(desktop, Box::new(CaptureNode(Id::new())));
    scene.set_position(capture, 260, 160);
    let windows = scene.tree_create(root);
    let _glass = glass_window(&mut scene, &ctx, windows, (10, 10), (80, 50), None);
    let output = test_output_of(320, 200);
    let settings = Settings {
        blur_frames: false,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    let whole = |renderer: &mut GlesRenderer, scene: &DeskScene| {
        ctx.begin(&output, settings, Quality::Full, Hold::No);
        ctx.update_backdrop(renderer, scene, &output, clear, true);
        let b = ctx.backdrops.borrow();
        b.get(&output.name()).map(|b| b.within.is_some())
    };
    assert_eq!(
        whole(&mut renderer, &scene),
        Some(true),
        "one away from the glass leaves the backdrop drawn whole"
    );
    scene.set_position(capture, 30, 20);
    assert_eq!(
        whole(&mut renderer, &scene),
        Some(false),
        "one under the glass crops it"
    );
}

fn test_output_of(w: i32, h: i32) -> Output {
    let o = test_output();
    let mode = smithay::output::Mode {
        size: (w, h).into(),
        refresh: 60_000,
    };
    o.change_current_state(Some(mode), None, None, None);
    o
}

/// A window at `at` whose left-out chrome holds a `size` sheet of glass, over a black rect of
/// `under` when given (glass on screen covers it).
fn glass_window(
    scene: &mut DeskScene,
    ctx: &Rc<GlassCtx>,
    windows: TreeId,
    at: (i32, i32),
    size: (i32, i32),
    under: Option<(i32, i32)>,
) -> (TreeId, Backdrop) {
    let window = scene.tree_create(windows);
    scene.set_position(window, at.0, at.1);
    let chrome = scene.tree_create(window);
    leave_out(scene, chrome);
    if let Some(under) = under {
        scene.rect_create(chrome, under, [0.0, 0.0, 0.0, 1.0]);
    }
    let mut glass = Backdrop::new(ctx);
    glass.set(scene, ctx, chrome, Some(sheet_pane(size, &[])));
    (window, glass)
}

/// The red channel of `points` on a 320x200 output after one frame of `scene`.
fn red_at(
    renderer: &mut GlesRenderer,
    ctx: &GlassCtx,
    scene: &DeskScene,
    material: Material,
    points: &[(i32, i32)],
) -> Vec<u32> {
    red_at_quality(renderer, ctx, scene, material, Quality::Full, points)
}

fn red_at_quality(
    renderer: &mut GlesRenderer,
    ctx: &GlassCtx,
    scene: &DeskScene,
    material: Material,
    quality: Quality,
    points: &[(i32, i32)],
) -> Vec<u32> {
    let output = test_output_of(320, 200);
    let settings = Settings {
        material,
        streaks: false,
        transmission: [100; 3],
        inactive_lift: 0,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    ctx.begin(&output, settings, quality, Hold::No);
    ctx.update_backdrop(renderer, scene, &output, clear, true);
    let elements = scene.render_elements_for(renderer, &output);
    let mut target = crate::offscreen::Target::new(renderer, (320, 200).into(), 1.0).unwrap();
    target.render(renderer, &elements).unwrap();
    let canvas = target.read(renderer).unwrap();
    points
        .iter()
        .map(|&(x, y)| (canvas.pixels[(y * 320 + x) as usize] >> 16) & 0xFF)
        .collect()
}

#[test]
fn glass_over_other_glass_shows_that_glass_and_not_what_it_covers() {
    for material in [Material::Frosted, Material::Smoked, Material::Molten] {
        let Ok(mut renderer) = reprisefx::headless::renderer() else {
            reprisekit::pins::skipped("no renderer");
            return;
        };
        let ctx = GlassCtx::new();
        let mut scene = DeskScene::new();
        let root = scene.root();
        let desktop = scene.tree_create(root);
        scene.rect_create(desktop, (320, 200), [1.0; 4]);
        let windows = scene.tree_create(root);
        let lower = Some((200, 120));
        let _lower = glass_window(&mut scene, &ctx, windows, (20, 20), (200, 120), lower);
        let _upper = glass_window(&mut scene, &ctx, windows, (120, 80), (180, 100), None);
        let [lower_alone, both] = red_at(
            &mut renderer,
            &ctx,
            &scene,
            material,
            &[(60, 50), (170, 110)],
        )[..] else {
            unreachable!()
        };
        // The lift under a frame's glass takes up to 20 levels of red off white.
        assert!(
            lower_alone > 200,
            "{material:?}: the lower glass shows the white desktop: {lower_alone}"
        );
        assert!(
            both > 200,
            "{material:?}: through the upper glass the lower glass shows, not the black under it: {both}"
        );
    }
}

/// How many pieces of glass draw from a backdrop of their own with a 320x30 bar at the bottom
/// of a 320x200 output and, above the bar, a window whose frame ends at the bar's top edge.
fn own_beside_a_bar(maximized: bool) -> usize {
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let m = reprisekit::theme::Theme::default().metrics;
    let border = if maximized { 0 } else { m.frame_width };
    let g = FrameGeometry::layout(&m, 320 - 2 * border, 120, maximized, Chrome::WINDOW);
    let window = scene.tree_create(windows);
    scene.set_position(window, 0, 170 - g.total.1);
    let chrome = scene.tree_create(window);
    leave_out(&mut scene, chrome);
    let mut frame = Backdrop::new(&ctx);
    frame.set(
        &mut scene,
        &ctx,
        chrome,
        Some(frame_pane(&g, CORNER, maximized)),
    );
    let (_bar, _glass) = glass_window(&mut scene, &ctx, windows, (0, 170), (320, 30), None);
    let (area, seen) = (Rectangle::from_size((320, 200).into()), (320, 200).into());
    ctx.pass.set(Pass {
        settings: Settings {
            blur_frames: true,
            ..Settings::default()
        },
        ..Pass::default()
    });
    ctx.drawn_beneath(&scene, area, seen, 1.0).len()
}

#[test]
fn a_bar_beside_a_maximized_window_draws_from_the_outputs_backdrop() {
    assert_eq!(
        own_beside_a_bar(true),
        0,
        "the bar's blur reaches only the client, where the window's glass draws nothing"
    );
    assert_eq!(
        own_beside_a_bar(false),
        2,
        "the bar's blur reaches the window's bottom border, whose glass lies under the bar"
    );
}

#[test]
fn the_outputs_blur_reads_only_for_glass_drawn_from_it() {
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let _lower = glass_window(&mut scene, &ctx, windows, (20, 20), (120, 80), None);
    let (area, seen) = (Rectangle::from_size((320, 200).into()), (320, 200).into());
    ctx.pass.set(Pass {
        settings: Settings {
            blur_frames: true,
            ..Settings::default()
        },
        ..Pass::default()
    });
    let own = ctx.drawn_beneath(&scene, area, seen, 1.0);
    assert!(own.is_empty(), "glass alone draws from the output's blur");
    let alone = ctx.reads_on(&scene, area, seen, 1.0, &own);
    assert!(!alone.is_empty());
    let (upper, _upper) = glass_window(&mut scene, &ctx, windows, (100, 60), (120, 80), None);
    let own = ctx.drawn_beneath(&scene, area, seen, 1.0);
    assert_eq!(
        own.len(),
        2,
        "overlapping glass draws from backdrops of its own"
    );
    assert_eq!(ctx.reads_on(&scene, area, seen, 1.0, &own), Vec::new());
    scene.destroy(upper);
    let own = ctx.drawn_beneath(&scene, area, seen, 1.0);
    assert!(own.is_empty(), "alone again");
    assert_eq!(ctx.reads_on(&scene, area, seen, 1.0, &own), alone);
}

#[test]
fn a_private_backdrop_of_moving_glass_draws_only_the_texels_it_newly_reads() {
    let r = |x, y, w, h| Rectangle::<i32, Physical>::new((x, y).into(), (w, h).into());
    let mut kept = Vec::new();
    assert_eq!(
        keep_within(&mut kept, &[r(10, 10, 40, 30)], &[r(0, 0, 160, 100)], false),
        vec![r(10, 10, 40, 30)],
        "a fresh backdrop draws its cut"
    );
    assert_eq!(
        keep_within(&mut kept, &[r(14, 10, 40, 30)], &[], true),
        vec![r(50, 10, 4, 30)],
        "moved 4 texels right over a still scene: the strip it uncovers"
    );
    assert_eq!(
        keep_within(&mut kept, &[r(10, 10, 40, 30)], &[], true),
        Vec::<Rectangle<i32, Physical>>::new(),
        "moved back: every texel it reads is kept"
    );
    let changes = [r(52, 10, 20, 5), r(10, 20, 2, 4)];
    assert_eq!(
        keep_within(&mut kept, &[r(14, 10, 40, 30)], &changes, true),
        vec![r(52, 10, 2, 5)],
        "a change inside the cut is drawn, one outside it is not"
    );
    let draw = keep_within(&mut kept, &[r(10, 10, 40, 30)], &[], true);
    let bounds = draw.iter().copied().reduce(|a, b| a.merge(b));
    let area: i32 = draw.iter().map(|d| d.size.w * d.size.h).sum();
    assert_eq!(
        (bounds, area),
        (Some(r(10, 20, 2, 4)), 8),
        "moved back: what changed outside its cut meanwhile is drawn"
    );
    let draw = keep_within(&mut kept, &[r(10, 10, 40, 30)], &[], false);
    assert_eq!(
        draw,
        vec![r(10, 10, 40, 30)],
        "a backdrop not current draws its cut whole"
    );
}

#[test]
fn only_moving_glass_draws_from_an_output_sized_backdrop_and_two_at_most() {
    let now = Instant::now();
    let ago = |s| now.checked_sub(Duration::from_secs(s));
    assert!(!output_sized(None, now, 0), "glass that never moved");
    assert!(output_sized(ago(1), now, 1), "moved a second ago");
    assert!(
        !output_sized(ago(3), now, 0),
        "stopped over two seconds ago"
    );
    assert!(!output_sized(ago(1), now, 2), "two others hold one");

    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    ctx.clock.set(Some(now));
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let mut stack = Vec::new();
    for i in 0..4 {
        let at = (10 + 30 * i, 10 + 20 * i);
        let (window, glass) = glass_window(&mut scene, &ctx, windows, at, (120, 80), None);
        stack.push((window, at, glass));
    }
    let sized = |ctx: &GlassCtx| -> Vec<Option<bool>> {
        let b = ctx.beneath.borrow();
        (stack.iter())
            .map(|(_, _, g)| {
                let b = b.get(&("test".into(), Rc::as_ptr(&g.glass)))?;
                Some(b.backdrop.within.is_some())
            })
            .collect()
    };
    let shift = |scene: &mut DeskScene, which: &[usize], by: i32| {
        for &i in which {
            let (window, at, _) = &stack[i];
            scene.set_position(*window, at.0 + by, at.1);
        }
    };
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    let still = sized(&ctx);
    assert!(
        still.iter().filter(|s| s.is_some()).count() >= 3,
        "glass beneath other glass draws from a private backdrop: {still:?}"
    );
    assert!(
        still.iter().all(|s| *s != Some(true)),
        "still glass: feed-sized"
    );
    for quality in [Quality::Coarse, Quality::Full] {
        red_at_quality(&mut renderer, &ctx, &scene, Material::Frosted, quality, &[]);
        assert_eq!(sized(&ctx), still, "a drag's quality alone moves no glass");
    }
    shift(&mut scene, &[0, 1, 2, 3], 4);
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    let moving = sized(&ctx);
    assert_eq!(
        moving.iter().filter(|s| **s == Some(true)).count(),
        2,
        "all moved: the lowest two output-sized: {moving:?}"
    );
    assert_eq!(moving[..2], [Some(true), Some(true)]);
    shift(&mut scene, &[2], 8);
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    assert_eq!(sized(&ctx), moving, "two still hold one within two seconds");
    ctx.clock.set(Some(now + Duration::from_secs(3)));
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    assert_eq!(
        sized(&ctx),
        still,
        "stopped for three seconds: feed-sized again"
    );
    shift(&mut scene, &[2], 12);
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    let mut one = still.clone();
    one[2] = Some(true);
    assert_eq!(sized(&ctx), one, "the glass moved again");
}

#[test]
fn glass_beneath_other_glass_blurs_a_backdrop_without_the_windows_above_it() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let (_, lower) = glass_window(&mut scene, &ctx, windows, (20, 20), (120, 80), None);
    let (upper, _upper) = glass_window(&mut scene, &ctx, windows, (100, 60), (120, 80), None);
    let lower = Rc::as_ptr(&lower.glass);
    let own = |ctx: &GlassCtx| {
        ctx.beneath
            .borrow()
            .get(&("test".into(), lower))
            .is_some_and(|b| b.reuse.in_use())
    };
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    assert!(own(&ctx), "under the upper glass");
    let (area, seen) = (Rectangle::from_size((320, 200).into()), (320, 200).into());
    let own_now = ctx.drawn_beneath(&scene, area, seen, 1.0);
    let n = (own_now.iter())
        .find(|n| Rc::as_ptr(&n.glass) == lower)
        .expect("the lower glass draws from its own backdrop");
    let (feed, held) = (n.reads.feed.unwrap(), n.held.unwrap());
    assert!(
        held.contains_rect(feed) && held != feed,
        "it holds the full blur's feed and the coarse one's"
    );
    let size = |ctx: &GlassCtx| {
        use smithay::backend::renderer::Texture;
        let b = ctx.beneath.borrow();
        b[&("test".into(), lower)].backdrop.texture.size()
    };
    let f = held_texel(&Settings::default(), 1.0);
    let r = shrunk(held, f);
    let snapped = Rectangle::new(r.loc.upscale(f), r.size.upscale(f));
    let texels = shrunk(snapped.intersection(Rectangle::from_size(seen)).unwrap(), 2).size;
    assert_eq!(
        size(&ctx),
        (texels.w, texels.h).into(),
        "the private backdrop of still glass holds what feeds it at either quality"
    );
    scene.set_position(upper, 200, 120);
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    assert!(
        !own(&ctx),
        "past the upper glass's reach the output's backdrop does"
    );
}

#[test]
fn glass_beneath_other_glass_draws_its_own_backdrop_into_it() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let bottom = scene.tree_create(windows);
    let caption = scene.tree_create(bottom);
    leave_out(&mut scene, caption);
    scene.rect_create(caption, (320, 70), [0.0, 0.0, 0.0, 1.0]);
    let middle = scene.tree_create(windows);
    let top = scene.tree_create(windows);
    // The top glass is made first: its backdrop still waits for the middle glass's.
    let _top = glass_window(&mut scene, &ctx, top, (120, 20), (180, 100), None);
    let _middle = glass_window(&mut scene, &ctx, middle, (20, 10), (200, 120), None);
    let red = red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[(170, 35)]);
    assert!(
        red[0] < 80,
        "the middle glass shows the black caption beneath it, through the top glass too: {}",
        red[0]
    );
}

#[test]
fn a_change_away_from_glass_is_blurred_once_glass_reads_it() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let scene_with = |ctx: &Rc<GlassCtx>| {
        let mut scene = DeskScene::new();
        let root = scene.root();
        let desktop = scene.tree_create(root);
        scene.rect_create(desktop, (320, 200), [1.0; 4]);
        let spot = scene.tree_create(desktop);
        scene.set_position(spot, 240, 20);
        scene.rect_create(spot, (60, 40), [0.0, 0.0, 0.0, 1.0]);
        scene.set_enabled(spot, false);
        let windows = scene.tree_create(root);
        let (window, glass) = glass_window(&mut scene, ctx, windows, (10, 120), (100, 60), None);
        (scene, spot, window, glass)
    };
    let points: Vec<(i32, i32)> = (0..10).map(|i| (226 + i * 9, 30)).collect();
    let ctx = GlassCtx::new();
    let (mut scene, spot, window, _glass) = scene_with(&ctx);
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    scene.set_enabled(spot, true);
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    scene.set_position(window, 210, 0);
    let moved = red_at(&mut renderer, &ctx, &scene, Material::Frosted, &points);
    let fresh_ctx = GlassCtx::new();
    let (mut fresh, spot, window, _glass) = scene_with(&fresh_ctx);
    fresh.set_enabled(spot, true);
    fresh.set_position(window, 210, 0);
    let fresh = red_at(
        &mut renderer,
        &fresh_ctx,
        &fresh,
        Material::Frosted,
        &points,
    );
    assert!(
        moved.iter().any(|&r| r < 200),
        "the spot shows blurred: {moved:?}"
    );
    assert_eq!(
        moved, fresh,
        "as blurred as a first frame of the same scene"
    );
}

/// The red channel of the output backdrop's texel at output pixel `at`.
fn backdrop_red(renderer: &mut GlesRenderer, ctx: &GlassCtx, at: (i32, i32)) -> u32 {
    use smithay::backend::renderer::{ExportMem, Texture};
    let mut t = ctx.backdrops.borrow()["test"].texture.clone();
    let size = t.size();
    let fb = renderer.bind(&mut t).unwrap();
    let mapping = renderer
        .copy_framebuffer(&fb, Rectangle::from_size(size), Fourcc::Abgr8888)
        .unwrap();
    drop(fb);
    let bytes = renderer.map_texture(&mapping).unwrap();
    let (x, y) = (at.0 / 2, at.1 / 2);
    u32::from(bytes[((y * size.w + x) * 4) as usize])
}

#[test]
fn overlapping_feeds_join_into_one_piece_and_apart_ones_stay_apart() {
    let r = |x, y, w, h| Rectangle::<i32, Physical>::new((x, y).into(), (w, h).into());
    assert_eq!(
        pieces([r(0, 90, 160, 10), r(10, 10, 30, 20), r(30, 25, 30, 20)].into_iter()),
        vec![r(10, 10, 50, 35), r(0, 90, 160, 10)],
        "the two upper feeds overlap; the bar's stays apart, last as the lowest"
    );
    assert_eq!(
        pieces([r(0, 0, 10, 10), r(20, 0, 10, 10), r(5, 5, 20, 2)].into_iter()),
        vec![r(0, 0, 30, 10)],
        "a feed meeting two pieces joins all three"
    );
    assert_eq!(pieces(std::iter::empty()), Vec::new());
}

#[test]
fn glass_far_apart_leaves_the_backdrop_between_undrawn() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let (window, _glass) = glass_window(&mut scene, &ctx, windows, (0, 0), (320, 20), None);
    let _bar = glass_window(&mut scene, &ctx, windows, (0, 180), (320, 20), None);
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    assert!(
        backdrop_red(&mut renderer, &ctx, (160, 10)) > 230,
        "under the top glass"
    );
    assert!(
        backdrop_red(&mut renderer, &ctx, (160, 190)) > 230,
        "under the bottom glass"
    );
    assert!(
        backdrop_red(&mut renderer, &ctx, (160, 100)) < 20,
        "between them the backdrop is left clear"
    );
    scene.set_position(window, 0, 90);
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    assert!(
        backdrop_red(&mut renderer, &ctx, (160, 100)) > 230,
        "glass moved there draws it"
    );
}

#[test]
fn the_outputs_backdrop_draws_only_what_its_glass_reads() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let (window, _glass) = glass_window(&mut scene, &ctx, windows, (10, 10), (80, 50), None);
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    assert!(
        backdrop_red(&mut renderer, &ctx, (50, 30)) > 230,
        "under the glass"
    );
    assert!(
        backdrop_red(&mut renderer, &ctx, (300, 180)) < 20,
        "far from the glass the backdrop is left clear"
    );
    scene.set_position(window, 220, 130);
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    assert!(
        backdrop_red(&mut renderer, &ctx, (300, 180)) > 230,
        "glass moved there draws it"
    );
}

/// Paints the output backdrop's texel at output pixel `at` black, as no draw of a white scene
/// would: it stays black until an update draws that texel again.
fn mark_backdrop(renderer: &mut GlesRenderer, ctx: &GlassCtx, at: (i32, i32)) {
    use smithay::backend::renderer::{Renderer, Texture};
    let mut t = ctx.backdrops.borrow()["test"].texture.clone();
    let size = t.size();
    let mut fb = renderer.bind(&mut t).unwrap();
    let mut frame = renderer
        .render(&mut fb, (size.w, size.h).into(), Transform::Normal)
        .unwrap();
    let texel = Rectangle::new((at.0 / 2, at.1 / 2).into(), (1, 1).into());
    frame
        .clear(Color32F::from([0.0, 0.0, 0.0, 1.0]), &[texel])
        .unwrap();
    let _ = frame.finish().unwrap();
}

#[test]
fn glass_moved_over_a_still_scene_draws_only_the_backdrop_it_newly_reads() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let spot = scene.tree_create(desktop);
    scene.set_position(spot, 56, 26);
    let spot = scene.rect_create(spot, (10, 10), [0.9, 0.9, 0.9, 1.0]);
    let windows = scene.tree_create(root);
    let (window, _glass) = glass_window(&mut scene, &ctx, windows, (10, 10), (80, 50), None);
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    let (still, changed) = ((40, 30), (60, 30));
    for at in [still, changed] {
        mark_backdrop(&mut renderer, &ctx, at);
        assert!(
            backdrop_red(&mut renderer, &ctx, at) < 20,
            "marked at {at:?}"
        );
    }
    scene.set_position(window, 14, 10);
    scene.rect_set_color(spot, [1.0; 4]);
    red_at(&mut renderer, &ctx, &scene, Material::Frosted, &[]);
    assert!(
        backdrop_red(&mut renderer, &ctx, still) < 20,
        "a texel the glass read before and nothing changed under is not drawn again"
    );
    assert!(
        backdrop_red(&mut renderer, &ctx, changed) > 230,
        "a texel where the scene changed is drawn"
    );
}

#[test]
fn a_backdrop_drawn_within_pieces_keeps_each_and_draws_what_they_newly_read() {
    let r = |x, y, w, h| Rectangle::<i32, Physical>::new((x, y).into(), (w, h).into());
    let sorted = |mut v: Vec<Rectangle<i32, Physical>>| {
        v.sort_by_key(|r| (r.loc.y, r.loc.x));
        v
    };
    let (glass, bar) = (r(10, 10, 40, 30), r(0, 90, 160, 10));
    let mut kept = Vec::new();
    assert_eq!(
        sorted(keep_within(&mut kept, &[glass, bar], &[], false)),
        vec![glass, bar],
        "a fresh backdrop draws every piece"
    );
    let changes = [r(0, 95, 10, 10), r(100, 20, 10, 10)];
    assert_eq!(
        sorted(keep_within(
            &mut kept,
            &[r(14, 10, 40, 30), bar],
            &changes,
            true
        )),
        vec![r(50, 10, 4, 30), r(0, 95, 10, 5)],
        "the strip the moved glass uncovers and the change inside the still bar"
    );
    assert_eq!(
        keep_within(&mut kept, &[r(14, 10, 40, 30), bar], &[], true),
        Vec::<Rectangle<i32, Physical>>::new(),
        "nothing moved or changed"
    );
}

#[test]
fn a_held_frame_leaves_the_backdrop_undrawn_until_the_next_blur() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let spot = scene.tree_create(desktop);
    scene.set_position(spot, 40, 40);
    scene.rect_create(spot, (60, 40), [0.0, 0.0, 0.0, 1.0]);
    scene.set_enabled(spot, false);
    let windows = scene.tree_create(root);
    let _glass = glass_window(&mut scene, &ctx, windows, (20, 20), (120, 80), None);
    let output = test_output_of(320, 200);
    let settings = Settings {
        streaks: false,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    let frame = |renderer: &mut GlesRenderer, scene: &DeskScene, hold: Hold| {
        ctx.begin(&output, settings, Quality::Full, hold);
        ctx.update_screen_backdrop(renderer, scene, &output, clear, true, Under::Anywhere);
    };
    frame(&mut renderer, &scene, Hold::No);
    scene.set_enabled(spot, true);
    frame(&mut renderer, &scene, Hold::Keep(Under::Anywhere));
    assert!(
        backdrop_red(&mut renderer, &ctx, (70, 60)) > 230,
        "the held frame drew nothing into the backdrop"
    );
    assert!(ctx.any_stale(), "the skipped change waits for a blur");
    assert!(ctx.refresh_stale());
    frame(&mut renderer, &scene, Hold::No);
    assert!(
        backdrop_red(&mut renderer, &ctx, (70, 60)) < 20,
        "the next free frame draws the spot"
    );
    assert!(!ctx.any_stale());
}

#[test]
fn a_capture_after_a_held_frame_keeps_the_blur_the_screen_shows() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let spot = scene.tree_create(desktop);
    scene.set_position(spot, 40, 40);
    scene.rect_create(spot, (60, 40), [0.0, 0.0, 0.0, 1.0]);
    scene.set_enabled(spot, false);
    let windows = scene.tree_create(root);
    let _glass = glass_window(&mut scene, &ctx, windows, (20, 20), (120, 80), None);
    let output = test_output_of(320, 200);
    let settings = Settings {
        streaks: false,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    let frame = |renderer: &mut GlesRenderer, scene: &DeskScene, hold: Hold| {
        ctx.begin(&output, settings, Quality::Full, hold);
        ctx.update_screen_backdrop(renderer, scene, &output, clear, true, Under::Anywhere);
    };
    frame(&mut renderer, &scene, Hold::No);
    assert_eq!(ctx.capture_hold(&output), Hold::No, "nothing held");
    scene.set_enabled(spot, true);
    frame(&mut renderer, &scene, Hold::Keep(Under::Anywhere));
    let capture = ctx.capture_hold(&output);
    assert!(capture.keeps(), "the screen held a change");
    frame(&mut renderer, &scene, capture);
    assert!(
        backdrop_red(&mut renderer, &ctx, (70, 60)) > 230,
        "the capture blurred nothing the screen held"
    );
    assert!(ctx.refresh_stale());
    assert_eq!(ctx.capture_hold(&output), Hold::No, "the blur is due");
    frame(&mut renderer, &scene, Hold::No);
    assert!(
        backdrop_red(&mut renderer, &ctx, (70, 60)) < 20,
        "the capture draws the spot"
    );
}

#[test]
fn a_frame_held_for_the_cursor_alone_leaves_nothing_to_blur_later() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let _glass = glass_window(&mut scene, &ctx, windows, (20, 20), (120, 80), None);
    let output = test_output_of(320, 200);
    let settings = Settings {
        streaks: false,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    for hold in [
        Hold::No,
        Hold::Keep(Under::Nothing),
        Hold::Keep(Under::Nothing),
    ] {
        ctx.begin(&output, settings, Quality::Full, hold);
        ctx.update_screen_backdrop(&mut renderer, &scene, &output, clear, true, Under::Anywhere);
    }
    assert!(
        !ctx.any_stale(),
        "no reblur frame is owed for a change drawn over the glass"
    );
}

#[test]
fn a_frame_held_for_a_commit_away_from_glass_leaves_nothing_to_blur_later() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let _glass = glass_window(&mut scene, &ctx, windows, (20, 20), (120, 80), None);
    let output = test_output_of(320, 200);
    let settings = Settings {
        streaks: false,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    let frame = |renderer: &mut GlesRenderer, hold: Hold| {
        ctx.begin(&output, settings, Quality::Full, hold);
        ctx.update_screen_backdrop(renderer, &scene, &output, clear, true, Under::Anywhere);
    };
    frame(&mut renderer, Hold::No);
    let away = Drawn {
        r: Rectangle::new((250, 150).into(), (60, 40).into()),
        window: None,
    };
    frame(&mut renderer, Hold::Keep(Under::Within(away)));
    assert!(
        !ctx.any_stale(),
        "no reblur frame is owed for a commit outside every glass's reach"
    );
    let over = Drawn {
        r: Rectangle::new((60, 60).into(), (20, 20).into()),
        window: None,
    };
    frame(&mut renderer, Hold::Keep(Under::Within(over)));
    assert!(ctx.any_stale(), "a commit under the glass waits for a blur");
}

#[test]
fn a_frame_held_for_a_commit_in_a_glass_window_owes_a_blur_only_to_other_glass() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let (video, _glass) = glass_window(&mut scene, &ctx, windows, (20, 20), (120, 80), None);
    let output = test_output_of(320, 200);
    let settings = Settings {
        streaks: false,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    let frame = |renderer: &mut GlesRenderer, scene: &DeskScene, hold: Hold| {
        ctx.begin(&output, settings, Quality::Full, hold);
        ctx.update_screen_backdrop(renderer, scene, &output, clear, true, Under::Anywhere);
    };
    let inside = Drawn {
        r: Rectangle::new((40, 40).into(), (80, 40).into()),
        window: Some(video.into()),
    };
    frame(&mut renderer, &scene, Hold::No);
    frame(&mut renderer, &scene, Hold::Keep(Under::Within(inside)));
    assert!(
        !ctx.any_stale(),
        "the window's own glass shows its program at the next blur"
    );
    let (_above, _glass_above) =
        glass_window(&mut scene, &ctx, windows, (100, 30), (120, 80), None);
    frame(&mut renderer, &scene, Hold::No);
    frame(&mut renderer, &scene, Hold::Keep(Under::Within(inside)));
    assert!(
        ctx.any_stale(),
        "glass of another window over the commit waits for a blur"
    );
}

#[test]
fn a_frame_held_for_a_commit_in_its_own_glass_owes_that_glass_a_catch_up() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let (video, _glass) = glass_window(&mut scene, &ctx, windows, (20, 20), (120, 80), None);
    let output = test_output_of(320, 200);
    let settings = Settings {
        streaks: false,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    let frame = |renderer: &mut GlesRenderer, hold: Hold| {
        ctx.begin(&output, settings, Quality::Full, hold);
        ctx.update_screen_backdrop(renderer, &scene, &output, clear, true, Under::Anywhere);
    };
    let drawn = |x, y| Drawn {
        r: Rectangle::new((x, y).into(), (80, 40).into()),
        window: Some(video.into()),
    };
    frame(&mut renderer, Hold::No);
    frame(&mut renderer, Hold::Keep(Under::Nothing));
    assert!(!ctx.owes(&output), "the pointer alone owes nothing");
    frame(&mut renderer, Hold::Keep(Under::Within(drawn(200, 150))));
    assert!(!ctx.owes(&output), "pixels no glass reads owe nothing");
    frame(&mut renderer, Hold::Keep(Under::Within(drawn(40, 40))));
    assert!(ctx.owes(&output), "the window's own glass catches up");
    assert!(!ctx.any_stale(), "with no reblur frame at once");
    frame(&mut renderer, Hold::No);
    assert!(!ctx.owes(&output), "a frame that blurs settles it");
    frame(&mut renderer, Hold::Keep(Under::Within(drawn(40, 40))));
    assert!(ctx.take_owed(&output), "a held frame owes again");
    assert!(!ctx.owes(&output), "the catch-up asked settles it");
}

#[test]
fn a_capture_of_a_screen_that_owes_a_catch_up_leaves_it_owed() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let (video, _glass) = glass_window(&mut scene, &ctx, windows, (20, 20), (120, 80), None);
    let output = test_output_of(320, 200);
    let settings = Settings {
        streaks: false,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    let inside = Drawn {
        r: Rectangle::new((40, 40).into(), (80, 40).into()),
        window: Some(video.into()),
    };
    for hold in [Hold::No, Hold::Keep(Under::Within(inside))] {
        ctx.begin(&output, settings, Quality::Full, hold);
        ctx.update_screen_backdrop(&mut renderer, &scene, &output, clear, true, Under::Anywhere);
    }
    assert!(
        ctx.owes(&output),
        "the held frame owes its window's glass a catch-up"
    );
    let hold = ctx.capture_hold(&output);
    assert_eq!(hold, Hold::No, "the capture draws the program as it is");
    ctx.begin(&output, settings, Quality::Full, hold);
    ctx.update_copy_backdrop(&mut renderer, &scene, &output, clear, true);
    assert!(
        ctx.take_owed(&output),
        "the screen still owes it after the capture"
    );
}

#[test]
fn glass_missing_from_the_elements_counts_as_shown() {
    let s = Scale::from(1.0);
    let glass = solid(10, 10, 100, 40, 0.5);
    let made = [glass.id().clone()];
    assert!(shows_glass(&made, &[solid(0, 0, 200, 200, 1.0)], s));
    assert!(
        !shows_glass(&[], &[solid(0, 0, 200, 200, 1.0)], s),
        "no glass at all"
    );
}

#[test]
fn a_private_backdrop_outlives_its_use_for_a_while_without_being_drawn_from() {
    let start = Instant::now();
    let mut reuse = Reuse::default();
    assert!(!reuse.in_use(), "never drawn");
    reuse.drawn(start);
    assert!(reuse.in_use());
    assert!(reuse.kept(start + Duration::from_millis(16)));
    assert!(!reuse.in_use(), "unused this update");
    assert!(reuse.kept(start + KEEP_IDLE));
    assert!(
        !reuse.kept(start + KEEP_IDLE + Duration::from_millis(1)),
        "dropped {KEEP_IDLE:?} after its last use"
    );
    let later = start + 2 * KEEP_IDLE;
    reuse.drawn(later);
    assert!(
        reuse.in_use() && reuse.kept(later + KEEP_IDLE),
        "a use starts the time again"
    );
}

/// What `glass_over_glass_draws_each_frame_as_a_fresh_start_would` lays out: a lower window with a
/// caption and a sheet of glass, an upper window with glass, over a desktop with a stripe.
#[derive(Clone, Copy)]
struct Layout {
    stripe: [f32; 4],
    /// Over the bare clear colour right of the desktop.
    patch: (i32, i32),
    lower: (i32, i32),
    upper: (i32, i32),
    upper_size: (i32, i32),
    lower_on_top: bool,
    material: Material,
    /// Seconds the live run's clock has gone on past its start.
    idle: u64,
}

type Step = (&'static str, fn(&mut Layout));

struct Laid {
    scene: DeskScene,
    ctx: Rc<GlassCtx>,
    stripe: reprisescene::RectId,
    patch: reprisescene::RectId,
    lower: (TreeId, Backdrop, TreeId),
    upper: (TreeId, Backdrop, TreeId),
}

fn lay(l: &Layout) -> Laid {
    let ctx = GlassCtx::new();
    ctx.clock.set(Some(Instant::now()));
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (430, 200), [1.0; 4]);
    let stripe = scene.rect_create(desktop, (640, 30), l.stripe);
    scene.set_position(stripe, 0, 60);
    let patch = scene.rect_create(desktop, (90, 30), [0.9, 0.8, 0.1, 1.0]);
    scene.set_position(patch, l.patch.0, l.patch.1);
    let windows = scene.tree_create(root);
    let mut window = |at: (i32, i32), size: (i32, i32), caption: bool| {
        let window = scene.tree_create(windows);
        scene.set_position(window, at.0, at.1);
        let chrome = scene.tree_create(window);
        leave_out(&mut scene, chrome);
        if caption {
            scene.rect_create(chrome, (size.0, 20), [0.0, 0.0, 0.3, 1.0]);
        }
        let mut glass = Backdrop::new(&ctx);
        glass.set(&mut scene, &ctx, chrome, Some(sheet_pane(size, &[])));
        (window, glass, chrome)
    };
    let lower = window(l.lower, (150, 110), true);
    let upper = window(l.upper, l.upper_size, false);
    if l.lower_on_top {
        scene.raise_to_top(lower.0);
    }
    Laid {
        scene,
        ctx,
        stripe,
        patch,
        lower,
        upper,
    }
}

fn frame(renderer: &mut GlesRenderer, laid: &Laid, material: Material) -> Vec<u32> {
    let output = test_output_of(640, 200);
    let settings = Settings {
        material,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    laid.ctx.begin(&output, settings, Quality::Full, Hold::No);
    laid.ctx
        .update_backdrop(renderer, &laid.scene, &output, clear, true);
    let elements = laid.scene.render_elements_for(renderer, &output);
    let mut target = crate::offscreen::Target::new(renderer, (640, 200).into(), 1.0).unwrap();
    target.render(renderer, &elements).unwrap();
    target.read(renderer).unwrap().pixels
}

#[test]
fn glass_over_glass_draws_each_frame_as_a_fresh_start_would() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let mut l = Layout {
        stripe: [0.8, 0.1, 0.1, 1.0],
        patch: (520, 120),
        lower: (20, 20),
        upper: (100, 50),
        upper_size: (150, 110),
        lower_on_top: false,
        material: Material::Frosted,
        idle: 0,
    };
    let mut live = lay(&l);
    let steps: [Step; 14] = [
        ("as laid", |_| {}),
        ("the upper dragged", |l| l.upper = (110, 56)),
        ("dragged on", |l| l.upper = (124, 64)),
        ("off the lower glass", |l| l.upper = (460, 60)),
        ("the stripe beneath changed while apart", |l| {
            l.stripe = [0.1, 0.7, 0.1, 1.0]
        }),
        ("back over it", |l| l.upper = (110, 56)),
        ("the lower raised", |l| l.lower_on_top = true),
        ("the upper resized", |l| l.upper_size = (120, 90)),
        ("Molten", |l| l.material = Material::Molten),
        ("the lower moved", |l| l.lower = (60, 30)),
        ("Frosted again", |l| l.material = Material::Frosted),
        (
            "both still for 3 s, the patch moved just below the lower",
            |l| {
                l.idle = 3;
                l.patch = (20, 145);
            },
        ),
        ("a patch far from both moved", |l| l.patch = (540, 10)),
        ("both moved where the patch was", |l| {
            l.lower = (470, 100);
            l.upper = (490, 110);
        }),
    ];
    let t0 = live.ctx.clock.get().expect("lay sets the clock");
    for (what, step) in steps {
        step(&mut l);
        (live.ctx.clock).set(Some(t0 + Duration::from_secs(l.idle)));
        let s = &mut live.scene;
        s.rect_set_color(live.stripe, l.stripe);
        s.set_position(live.patch, l.patch.0, l.patch.1);
        s.set_position(live.lower.0, l.lower.0, l.lower.1);
        s.set_position(live.upper.0, l.upper.0, l.upper.1);
        let top = if l.lower_on_top {
            live.lower.0
        } else {
            live.upper.0
        };
        s.raise_to_top(top);
        let pane = Some(sheet_pane(l.upper_size, &[]));
        live.upper.1.set(s, &live.ctx, live.upper.2, pane);
        let drawn = frame(&mut renderer, &live, l.material);
        let start = lay(&l);
        let fresh = frame(&mut renderer, &start, l.material);
        if what.ends_with("apart") {
            let kept = live.ctx.beneath.borrow();
            assert!(
                kept.len() == 2 && kept.values().all(|b| !b.reuse.in_use()),
                "both private backdrops kept, unused"
            );
        }
        let differ: Vec<_> = (drawn.iter().zip(&fresh).enumerate())
            .filter(|(_, (a, b))| a != b)
            .map(|(i, (a, b))| (i % 640, i / 640, format!("{a:08x} {b:08x}")))
            .collect();
        assert!(
            differ.is_empty(),
            "{what}: pixels unlike a fresh start's: {differ:?}"
        );
    }
}

#[test]
fn an_output_that_stops_rendering_drops_the_private_backdrops_not_drawn_from() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let mut l = Layout {
        stripe: [0.8, 0.1, 0.1, 1.0],
        patch: (520, 120),
        lower: (20, 20),
        upper: (100, 50),
        upper_size: (150, 110),
        lower_on_top: false,
        material: Material::Frosted,
        idle: 0,
    };
    let mut live = lay(&l);
    frame(&mut renderer, &live, l.material);
    let covered = live.ctx.beneath.borrow().len();
    assert!(
        covered > 0,
        "glass over glass draws from a private backdrop"
    );
    let output = test_output_of(640, 200);
    live.ctx.output_stopped(&output);
    assert_eq!(
        live.ctx.beneath.borrow().len(),
        covered,
        "backdrops drawn from in the last update stay"
    );
    l.upper = (460, 60);
    live.scene.set_position(live.upper.0, l.upper.0, l.upper.1);
    frame(&mut renderer, &live, l.material);
    assert_eq!(
        live.ctx.beneath.borrow().len(),
        covered,
        "kept unused while rendering"
    );
    live.ctx.output_stopped(&output);
    assert!(
        live.ctx.beneath.borrow().is_empty(),
        "dropped once its output stops"
    );
}

#[test]
fn a_removed_output_drops_its_backdrops() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let l = Layout {
        stripe: [0.8, 0.1, 0.1, 1.0],
        patch: (520, 120),
        lower: (20, 20),
        upper: (100, 50),
        upper_size: (150, 110),
        lower_on_top: false,
        material: Material::Frosted,
        idle: 0,
    };
    let live = lay(&l);
    frame(&mut renderer, &live, l.material);
    assert!(live.ctx.backdrops.borrow().get("test").is_some());
    assert!(!live.ctx.beneath.borrow().is_empty());
    live.ctx.output_removed(&test_output_of(640, 200));
    assert!(live.ctx.backdrops.borrow().get("test").is_none());
    assert!(live.ctx.beneath.borrow().is_empty());
}

#[test]
fn glass_kept_while_hidden_resumes_its_private_backdrop_in_a_new_tree() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let l = Layout {
        stripe: [0.8, 0.1, 0.1, 1.0],
        patch: (520, 120),
        lower: (20, 20),
        upper: (100, 50),
        upper_size: (150, 110),
        lower_on_top: false,
        material: Material::Frosted,
        idle: 0,
    };
    let mut live = lay(&l);
    let glass = Rc::as_ptr(&live.upper.1.glass);
    let texture = |live: &Laid| {
        let kept = live.ctx.beneath.borrow();
        kept.iter()
            .find(|((_, g), _)| *g == glass)
            .map(|(_, b)| b.backdrop.texture.tex_id())
    };
    let listed = |live: &Laid| {
        live.ctx
            .glasses
            .borrow()
            .iter()
            .filter(|g| g.as_ptr() == glass)
            .count()
    };
    frame(&mut renderer, &live, l.material);
    let first = texture(&live).expect("the upper glass draws from a private backdrop");
    assert_eq!(listed(&live), 1);

    let pane = Some(sheet_pane(l.upper_size, &[]));
    live.upper
        .1
        .set(&mut live.scene, &live.ctx, live.upper.2, None);
    live.scene.destroy(live.upper.0);
    frame(&mut renderer, &live, l.material);
    assert_eq!(listed(&live), 0, "hidden glass is not listed");
    assert_eq!(texture(&live), Some(first), "kept while hidden");

    let s = &mut live.scene;
    let window = s.tree_create(s.root());
    s.set_position(window, l.upper.0, l.upper.1);
    let chrome = s.tree_create(window);
    leave_out(s, chrome);
    live.upper.1.set(s, &live.ctx, chrome, pane);
    let drawn = frame(&mut renderer, &live, l.material);
    assert_eq!(texture(&live), Some(first), "resumed, not made afresh");
    assert_eq!(listed(&live), 1, "listed once shown again");
    let start = lay(&l);
    let fresh = frame(&mut renderer, &start, l.material);
    let differ = drawn.iter().zip(&fresh).filter(|(a, b)| a != b).count();
    assert_eq!(differ, 0, "pixels unlike a fresh start's");
}

#[test]
fn what_lies_in_the_overlay_layer_does_not_blur_into_glass_beneath_it() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let layers = crate::compositor::Layers::new(&mut scene);
    scene.rect_create(layers.background, (320, 200), [1.0; 4]);
    let bar = scene.tree_create(layers.taskbar);
    scene.set_position(bar, 20, 20);
    leave_out(&mut scene, bar);
    let mut glass = Backdrop::new(&ctx);
    glass.set(&mut scene, &ctx, bar, Some(sheet_pane((280, 120), &[])));
    let ghost = scene.rect_create(layers.overlay, (40, 40), [0.0, 0.0, 0.0, 1.0]);
    scene.set_position(ghost, 140, 60);
    let red = red_at(
        &mut renderer,
        &ctx,
        &scene,
        Material::Frosted,
        &[(160, 80), (134, 80), (40, 80)],
    );
    assert_eq!(red[0], 0, "the drag image shows");
    assert_eq!(
        red[1], red[2],
        "no halo: the glass beside it reads as the glass far from it"
    );
}

/// The red channel just left of a black|white edge under a sheet of glass in a tree at
/// `opacity`, over another window's glass when `over_glass`, and how much glass the frame drew.
fn faded_edge(material: Material, opacity: f32, over_glass: bool) -> Option<(u32, usize)> {
    let mut renderer = reprisefx::headless::renderer().ok()?;
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    scene.rect_create(desktop, (160, 200), [0.0, 0.0, 0.0, 1.0]);
    let windows = scene.tree_create(root);
    let _under =
        over_glass.then(|| glass_window(&mut scene, &ctx, windows, (60, 20), (200, 160), None));
    let sheet = scene.tree_create(root);
    scene.set_position(sheet, 100, 50);
    scene.set_opacity(sheet, opacity);
    let chrome = scene.tree_create(sheet);
    leave_out(&mut scene, chrome);
    let mut glass = Backdrop::new(&ctx);
    glass.set(&mut scene, &ctx, chrome, Some(sheet_pane((120, 100), &[])));
    let red = red_at(&mut renderer, &ctx, &scene, material, &[(157, 100)])[0];
    Some((red, ctx.made.borrow().len()))
}

#[test]
fn glass_in_a_faded_tree_blurs_in_proportion_to_the_trees_opacity() {
    for material in [Material::Frosted, Material::Smoked, Material::Molten] {
        for over_glass in [false, true] {
            let Some((blurred, _)) = faded_edge(material, 1.0, over_glass) else {
                reprisekit::pins::skipped("no renderer");
                return;
            };
            let (half, _) = faded_edge(material, 0.5, over_glass).unwrap();
            let (bare, _) = faded_edge(material, 0.0, over_glass).unwrap();
            let what = format!("{material:?}, over glass {over_glass}");
            assert!(
                blurred > bare,
                "{what}: the glass blurs white into the black"
            );
            let mid = (blurred + bare) / 2;
            assert!(
                half.abs_diff(mid) <= 2,
                "{what}: at 0.5 the edge is halfway, {mid}: {half}"
            );
        }
    }
}

#[test]
fn glass_in_a_tree_at_opacity_0_makes_no_element() {
    let Some((red, made)) = faded_edge(Material::Molten, 0.0, false) else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    assert_eq!(made, 0, "no glass element");
    assert_eq!(red, 0, "the black shows unblurred");
}

#[test]
fn only_a_coarse_frame_that_holds_nothing_trails() {
    assert!(trails(Quality::Coarse, Hold::No));
    assert!(
        !trails(Quality::Full, Hold::No),
        "no drag, or fast_drag off"
    );
    assert!(
        !trails(Quality::Coarse, Hold::Keep(Under::Anywhere)),
        "a held frame keeps its blur as before"
    );
}

/// White under a 120x80 sheet of glass at (20, 20), with a black spot at (40, 40) left hidden.
fn spot_under_glass(ctx: &Rc<GlassCtx>) -> (DeskScene, TreeId, TreeId, Backdrop) {
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let spot = scene.tree_create(desktop);
    scene.set_position(spot, 40, 40);
    scene.rect_create(spot, (60, 40), [0.0, 0.0, 0.0, 1.0]);
    scene.set_enabled(spot, false);
    let windows = scene.tree_create(root);
    let (window, glass) = glass_window(&mut scene, ctx, windows, (20, 20), (120, 80), None);
    (scene, spot, window, glass)
}

/// What one screen frame did: the red channel of the points asked for, whether it showed the last
/// pictures (`trails`) and whether the update after it changed them.
struct Screen {
    red: Vec<u32>,
    late: bool,
    changed: bool,
}

fn trail_settings() -> Settings {
    Settings {
        streaks: false,
        ..Settings::default()
    }
}

/// One screen frame of `scene` on `output` as the backend draws it at `quality`, the dragged
/// window on it.
fn screen_frame(
    renderer: &mut GlesRenderer,
    ctx: &GlassCtx,
    scene: &DeskScene,
    output: &Output,
    quality: Quality,
    points: &[(i32, i32)],
) -> Screen {
    screen_frame_dragging(renderer, ctx, scene, output, quality, points, true)
}

/// As `screen_frame`, `dragged` saying whether the dragged window shows on `output`.
fn screen_frame_dragging(
    renderer: &mut GlesRenderer,
    ctx: &GlassCtx,
    scene: &DeskScene,
    output: &Output,
    quality: Quality,
    points: &[(i32, i32)],
    dragged: bool,
) -> Screen {
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    ctx.begin(output, trail_settings(), quality, Hold::No);
    let late = ctx.trails_on(output, dragged) && ctx.show_last(scene, output);
    if !late {
        ctx.update_screen_backdrop(renderer, scene, output, clear, true, Under::Anywhere);
    }
    let size = ctx.pass.get().output;
    let mut elements = scene.render_elements_for(renderer, output);
    let scale = Scale::from(output.current_scale().fractional_scale());
    if ctx.settle(output, &elements, scale) {
        drop(elements);
        ctx.update_backdrop(renderer, scene, output, clear, true);
        elements = scene.render_elements_for(renderer, output);
    }
    let mut target = crate::offscreen::Target::new(renderer, size, 1.0).unwrap();
    target.render(renderer, &elements).unwrap();
    let canvas = target.read(renderer).unwrap();
    drop(elements);
    let changed = late && ctx.update_late(renderer, scene, output, clear);
    let red = (points.iter())
        .map(|&(x, y)| (canvas.pixels[(y * size.w + x) as usize] >> 16) & 0xFF)
        .collect();
    Screen { red, late, changed }
}

fn shown_picture(ctx: &GlassCtx) -> Option<u64> {
    ctx.source.borrow().as_ref().map(|s| s.version().0)
}

#[test]
fn a_trailing_frame_shows_the_last_picture_and_blurs_the_change_after_it() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let (mut scene, spot, _window, _glass) = spot_under_glass(&ctx);
    let output = test_output_of(320, 200);
    let at = [(70, 60)];
    let first = screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &at);
    assert!(
        !first.late,
        "a drag's frame with no picture yet draws its glass first"
    );
    let texture = ctx.backdrops.borrow()["test"].texture.tex_id();
    let picture = shown_picture(&ctx);
    scene.set_enabled(spot, true);
    let late = screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &at);
    assert!(late.late, "a drag's frame trails");
    assert_eq!(late.red, first.red, "it shows the picture as it was");
    assert!(late.changed, "the update after it blurred the spot");
    assert!(
        backdrop_red(&mut renderer, &ctx, (70, 60)) < 20,
        "the spot is in the backdrop"
    );
    let next = screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &at);
    assert!(
        next.red[0] < first.red[0],
        "the next frame shows it: {:?}",
        next.red
    );
    assert!(!next.changed, "nothing changed since: no frame is asked");
    assert_eq!(
        ctx.backdrops.borrow()["test"].texture.tex_id(),
        texture,
        "the backdrop keeps its texture"
    );
    assert_eq!(shown_picture(&ctx), picture, "and glass its picture");
}

#[test]
fn a_late_update_that_fails_to_draw_asks_one_fresh_frame() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let (scene, _spot, _window, _glass) = spot_under_glass(&ctx);
    let output = test_output_of(320, 200);
    screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    let before = ctx.shown_versions();
    assert!(
        !ctx.reads_changed(&scene, &output, &before),
        "a drawn picture with nothing new asks no frame"
    );
    // What redraw leaves behind on a GL error.
    ctx.backdrops.borrow_mut().get_mut("test").unwrap().drawn = false;
    assert!(
        ctx.reads_changed(&scene, &output, &before),
        "an undrawn backdrop asks a retry frame"
    );
    let retry = screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    assert!(
        !retry.late && !retry.changed,
        "the retry draws its glass fresh, so no late update asks again"
    );
}

#[test]
fn the_frame_after_a_drag_draws_fresh_glass() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let points: Vec<(i32, i32)> = (0..10).map(|i| (60 + i * 9, 50)).collect();
    let ctx = GlassCtx::new();
    let (mut scene, spot, window, _glass) = spot_under_glass(&ctx);
    let output = test_output_of(320, 200);
    screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Full, &[]);
    scene.set_position(window, 30, 24);
    let started = screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    assert!(
        !started.late,
        "the drag's first frame draws its glass first: the full blur read less"
    );
    scene.set_position(window, 40, 28);
    scene.set_enabled(spot, true);
    let last = screen_frame(
        &mut renderer,
        &ctx,
        &scene,
        &output,
        Quality::Coarse,
        &points,
    );
    assert!(last.late, "the drag's next frame trails");
    let ended = screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Full, &points);
    assert!(
        !ended.late,
        "the frame after the drag draws its glass first"
    );
    let fresh_ctx = GlassCtx::new();
    let (mut fresh, spot, window, _glass) = spot_under_glass(&fresh_ctx);
    fresh.set_position(window, 40, 28);
    fresh.set_enabled(spot, true);
    let fresh = screen_frame(
        &mut renderer,
        &fresh_ctx,
        &fresh,
        &output,
        Quality::Full,
        &points,
    );
    assert_ne!(last.red, fresh.red, "the drag's last frame trailed");
    assert_eq!(ended.red, fresh.red, "as a first frame of the same scene");
}

/// The texture and size of each private backdrop on the test output.
fn private_textures(ctx: &GlassCtx) -> Vec<(u32, Size<i32, Physical>)> {
    let beneath = ctx.beneath.borrow();
    let mut out: Vec<_> = (beneath.values())
        .map(|b| (b.backdrop.texture.tex_id(), b.backdrop.key.0))
        .collect();
    out.sort_by_key(|t| t.0);
    out
}

#[test]
fn a_drag_starting_and_ending_keeps_the_private_backdrops_of_still_glass() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let (mut scene, _spot, _window, _lower) = spot_under_glass(&ctx);
    let windows = scene.tree_create(scene.root());
    let _upper = glass_window(&mut scene, &ctx, windows, (100, 60), (120, 80), None);
    let output = test_output_of(320, 200);
    for scale in [1.0, 2.0] {
        output.change_current_state(
            None,
            None,
            Some(smithay::output::Scale::Fractional(scale)),
            None,
        );
        screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Full, &[]);
        let still = private_textures(&ctx);
        assert_eq!(
            still.len(),
            2,
            "scale {scale}: each glass draws from its own backdrop"
        );
        screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
        screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
        assert_eq!(
            private_textures(&ctx),
            still,
            "scale {scale}: the drag's start makes none"
        );
        screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Full, &[]);
        assert_eq!(
            private_textures(&ctx),
            still,
            "scale {scale}: nor does its end"
        );
    }
}

#[test]
fn a_new_size_scale_or_look_updates_the_picture_before_the_frame() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let (scene, _spot, _window, _glass) = spot_under_glass(&ctx);
    let output = test_output_of(320, 200);
    let settings = trail_settings();
    let shows_last = |output: &Output, settings: Settings| {
        ctx.begin(output, settings, Quality::Coarse, Hold::No);
        ctx.show_last(&scene, output)
    };
    assert!(!shows_last(&output, settings), "no picture yet");
    screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    assert!(
        shows_last(&output, settings),
        "the same output and settings show the last picture"
    );
    let scheme = Settings {
        color: reprisekit::theme::Color::rgb(200, 40, 40),
        ..settings
    };
    assert!(!shows_last(&output, scheme), "another colour");
    let blur = Settings {
        blur: settings.blur % 5 + 1,
        ..settings
    };
    assert!(!shows_last(&output, blur), "another blur");
    let wider = test_output_of(400, 200);
    assert!(!shows_last(&wider, settings), "another size");
    let doubled = test_output_of(320, 200);
    doubled.change_current_state(None, None, Some(smithay::output::Scale::Integer(2)), None);
    assert!(!shows_last(&doubled, settings), "another scale");
}

#[test]
fn a_coarse_pass_draws_the_backdrop_a_lead_past_what_its_glass_reads() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let (scene, _spot, _window, _glass) = spot_under_glass(&ctx);
    let output = test_output_of(320, 200);
    let pass = Pass {
        settings: trail_settings(),
        output: (320, 200).into(),
        quality: Quality::Coarse,
        ..Pass::default()
    };
    let feed = Reads::of(
        &sheet_pane((120, 80), &[]),
        (20.0, 20.0).into(),
        pass.output,
        1.0,
        &pass,
    )
    .feed
    .unwrap();
    let past = (feed.loc.x + feed.size.w + LATE_LEAD / 2, 60);
    screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Full, &[]);
    assert!(
        backdrop_red(&mut renderer, &ctx, past) < 20,
        "a full pass leaves {past:?} clear"
    );
    screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    assert!(
        backdrop_red(&mut renderer, &ctx, past) > 230,
        "a coarse pass draws it"
    );
}

/// A capture's backdrop update of `output` during a drag, as `capture::render_scene_into` makes it.
fn capture_update(renderer: &mut GlesRenderer, ctx: &GlassCtx, scene: &DeskScene, output: &Output) {
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    let hold = ctx.capture_hold(output);
    ctx.begin(output, trail_settings(), Quality::Coarse, hold);
    ctx.update_copy_backdrop(renderer, scene, output, clear, true);
}

#[test]
fn a_capture_between_trailing_frames_of_a_still_drag_changes_no_picture() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let (mut scene, _spot, window, lower) = spot_under_glass(&ctx);
    let windows = scene.parent(window).unwrap();
    let _upper = glass_window(&mut scene, &ctx, windows, (100, 60), (120, 80), None);
    let output = test_output_of(320, 200);
    let lower = ("test".to_string(), Rc::as_ptr(&lower.glass));
    let private = |ctx: &GlassCtx| ctx.beneath.borrow()[&lower].backdrop.texture.tex_id();
    screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    let first = screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    assert!(
        first.late && !first.changed,
        "a still drag trails and changes nothing"
    );
    let texture = private(&ctx);
    capture_update(&mut renderer, &ctx, &scene, &output);
    let next = screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    assert!(next.late, "the frame after the capture trails");
    assert!(
        !next.changed,
        "the capture read what the screen reads: no frame is asked"
    );
    assert_eq!(
        private(&ctx),
        texture,
        "the lower glass keeps its private backdrop"
    );
}

/// A 320x200 output named `name` with its left edge at `x`.
fn test_output_at(name: &str, x: i32) -> Output {
    let o = Output::new(
        name.into(),
        smithay::output::PhysicalProperties {
            size: (0, 0).into(),
            subpixel: smithay::output::Subpixel::Unknown,
            make: "Reprise".into(),
            model: "test".into(),
            serial_number: String::new(),
        },
    );
    let mode = smithay::output::Mode {
        size: (320, 200).into(),
        refresh: 60_000,
    };
    o.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        Some(smithay::output::Scale::Integer(1)),
        Some((x, 0).into()),
    );
    o
}

/// Outputs A and B side by side over white, a 120x80 sheet of glass at (20, 20) of each, a black
/// 300x100 box at (0, 100) for a drag to move, and a hidden black spot under B's sheet.
fn two_outputs(ctx: &Rc<GlassCtx>) -> (DeskScene, [Output; 2], TreeId, TreeId, [Backdrop; 2]) {
    let mut scene = DeskScene::new();
    let outputs = [test_output_at("A", 0), test_output_at("B", 320)];
    for o in &outputs {
        scene.add_output(o);
    }
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (640, 200), [1.0; 4]);
    let spot = scene.tree_create(desktop);
    scene.set_position(spot, 360, 40);
    scene.rect_create(spot, (60, 40), [0.0, 0.0, 0.0, 1.0]);
    scene.set_enabled(spot, false);
    let dragged = scene.tree_create(desktop);
    scene.set_position(dragged, 0, 100);
    scene.rect_create(dragged, (300, 100), [0.0, 0.0, 0.0, 1.0]);
    let windows = scene.tree_create(root);
    let glass =
        [20, 340].map(|x| glass_window(&mut scene, ctx, windows, (x, 20), (120, 80), None).1);
    (scene, outputs, dragged, spot, glass)
}

/// One screen frame on `output` with `dragged` the tree a drag moves.
fn drag_frame(
    renderer: &mut GlesRenderer,
    ctx: &GlassCtx,
    scene: &DeskScene,
    output: &Output,
    dragged: TreeId,
    points: &[(i32, i32)],
) -> Screen {
    let on = drag_shows_on(scene, Some(dragged), output);
    screen_frame_dragging(renderer, ctx, scene, output, Quality::Coarse, points, on)
}

#[test]
fn only_the_output_a_drag_shows_on_trails() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let (mut scene, [a, b], dragged, spot, _glass) = two_outputs(&ctx);
    let at = [(60, 55)];
    drag_frame(&mut renderer, &ctx, &scene, &a, dragged, &[]);
    let first = drag_frame(&mut renderer, &ctx, &scene, &b, dragged, &at);
    scene.set_position(dragged, 10, 100);
    scene.set_enabled(spot, true);
    let on_a = drag_frame(&mut renderer, &ctx, &scene, &a, dragged, &[]);
    assert!(on_a.late, "the output the drag shows on trails");
    let on_b = drag_frame(&mut renderer, &ctx, &scene, &b, dragged, &at);
    assert!(!on_b.late, "the other output draws its glass first");
    assert!(
        on_b.red[0] < first.red[0],
        "and shows the spot in the same frame: {:?} against {:?}",
        on_b.red,
        first.red
    );
}

#[test]
fn trailing_follows_a_drag_across_outputs_and_the_output_it_left_trails_once_then_draws_fresh() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let (mut scene, [a, b], dragged, _spot, _glass) = two_outputs(&ctx);
    let under = [(110, 90)];
    let frames = |scene: &DeskScene, renderer: &mut GlesRenderer| {
        (
            drag_frame(renderer, &ctx, scene, &a, dragged, &under),
            drag_frame(renderer, &ctx, scene, &b, dragged, &[]),
        )
    };
    frames(&scene, &mut renderer);
    scene.set_position(dragged, 10, 100);
    let (on_a, on_b) = frames(&scene, &mut renderer);
    assert!(on_a.late && !on_b.late, "the drag on A trails there only");
    scene.set_position(dragged, 60, 60);
    let (on_a, on_b) = frames(&scene, &mut renderer);
    assert!(on_a.late && on_b.late, "across both, both trail");
    scene.set_position(dragged, 330, 60);
    let (left, on_b) = frames(&scene, &mut renderer);
    assert!(on_b.late, "on B alone, B trails");
    assert!(left.late, "A, which the box just left, trails once more");
    assert!(left.changed, "its late update asks a frame");
    let (fresh, _) = frames(&scene, &mut renderer);
    assert!(!fresh.late, "that frame draws A's glass first");
    assert!(
        fresh.red[0] > left.red[0],
        "and shows the box gone: {:?} after {:?}",
        fresh.red,
        left.red
    );
}

#[test]
fn hidden_glass_neither_trails_nor_draws_its_backdrop() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let (mut scene, spot, _window, _glass) = spot_under_glass(&ctx);
    let output = test_output_of(320, 200);
    screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    let cover = scene.tree_create(scene.root());
    scene.rect_create(cover, (320, 200), [0.0, 0.0, 1.0, 1.0]);
    let hiding = screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    assert!(hiding.late, "the frame that covers the glass trails");
    scene.set_enabled(spot, true);
    let hidden = screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    assert!(
        !hidden.late && !hidden.changed,
        "covered glass does not trail"
    );
    assert!(
        backdrop_red(&mut renderer, &ctx, (70, 60)) > 230,
        "the spot under covered glass is not drawn"
    );
    scene.set_enabled(cover, false);
    let shown = screen_frame(
        &mut renderer,
        &ctx,
        &scene,
        &output,
        Quality::Coarse,
        &[(70, 60)],
    );
    assert!(!shown.late, "glass shown again draws first");
    assert!(
        backdrop_red(&mut renderer, &ctx, (70, 60)) < 20,
        "the spot is drawn once glass shows"
    );
}

#[test]
fn glass_past_what_the_last_update_drew_draws_first() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let (mut scene, _spot, window, _glass) = spot_under_glass(&ctx);
    let windows = scene.parent(window).unwrap();
    let output = test_output_of(320, 200);
    let frame = |scene: &DeskScene, renderer: &mut GlesRenderer| {
        screen_frame(renderer, &ctx, scene, &output, Quality::Coarse, &[]).late
    };
    frame(&scene, &mut renderer);
    scene.set_position(window, 20 + LATE_LEAD / 2, 20);
    assert!(
        frame(&scene, &mut renderer),
        "a move inside the lead trails"
    );
    scene.set_position(window, 20 + LATE_LEAD / 2 + LATE_LEAD + 8, 20);
    assert!(
        !frame(&scene, &mut renderer),
        "a move past the lead draws first"
    );
    assert!(
        frame(&scene, &mut renderer),
        "and the next frame trails again"
    );
    let _new = glass_window(&mut scene, &ctx, windows, (10, 140), (60, 40), None);
    assert!(!frame(&scene, &mut renderer), "new glass draws first");
}

#[test]
fn a_late_change_past_the_glass_but_inside_the_lead_asks_no_frame() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let (mut scene, _spot, _window, _glass) = spot_under_glass(&ctx);
    let pass = Pass {
        settings: trail_settings(),
        output: (320, 200).into(),
        quality: Quality::Coarse,
        ..Pass::default()
    };
    let reads = Reads::of(
        &sheet_pane((120, 80), &[]),
        (20.0, 20.0).into(),
        pass.output,
        1.0,
        &pass,
    );
    let reach = reads
        .reach
        .iter()
        .map(|r| r.loc.x + r.size.w)
        .max()
        .unwrap();
    // Moved inside the cut: one shown, hidden or moved into it damages all those behind it.
    let beside = scene.tree_create(scene.root());
    scene.set_position(beside, reach + 4, 20);
    scene.rect_create(beside, (8, 20), [0.0, 0.0, 0.0, 1.0]);
    let output = test_output_of(320, 200);
    screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    let version = ctx.source.borrow().as_ref().map(Source::version);
    scene.set_position(beside, reach + 4, 50);
    let late = screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
    assert!(late.late, "the frame trails");
    assert!(
        backdrop_red(&mut renderer, &ctx, (reach + 8, 64)) < 20,
        "the late update draws the change past the glass's reach"
    );
    assert_ne!(
        ctx.source.borrow().as_ref().map(Source::version),
        version,
        "and blurs it"
    );
    assert!(!late.changed, "no glass reads it: no frame is asked");
}

#[test]
fn a_layer_surfaces_ring_of_glass_shows_the_backdrop_and_its_hole_shows_the_surface() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let layer = scene.tree_create(root);
    scene.set_position(layer, 60, 40);
    let glass_tree = scene.tree_create(layer);
    leave_out(&mut scene, glass_tree);
    let inside = scene.rect_create(layer, (184, 104), [0.0, 0.0, 0.0, 1.0]);
    scene.set_position(inside, 8, 8);
    leave_out(&mut scene, inside);
    let ring = [
        Rect::new(0, 0, 200, 8),
        Rect::new(0, 112, 200, 8),
        Rect::new(0, 8, 8, 104),
        Rect::new(192, 8, 8, 104),
    ];
    let full = Rect::new(0, 0, 320, 200);
    let pane = crate::clientglass::layer_pane(
        &ring,
        (60, 40),
        full,
        CORNER,
        smithay::wayland::shell::wlr_layer::Anchor::all(),
    );
    let mut glass = Backdrop::new(&ctx);
    glass.set(&mut scene, &ctx, glass_tree, pane);
    let [ring, hole] = red_at(
        &mut renderer,
        &ctx,
        &scene,
        Material::Frosted,
        &[(64, 100), (160, 100)],
    )[..] else {
        unreachable!()
    };
    assert!(
        ring > 200,
        "the ring shows the white desktop, not the surface: {ring}"
    );
    assert!(hole < 30, "the hole shows the black surface: {hole}");
}

/// A screen frame, blur unheld, that only `under` asked for.
fn asked_frame(renderer: &mut GlesRenderer, ctx: &GlassCtx, scene: &DeskScene, under: Under) {
    let output = test_output_of(320, 200);
    let settings = Settings {
        streaks: false,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    ctx.begin(&output, settings, Quality::Full, Hold::No);
    ctx.update_screen_backdrop(renderer, scene, &output, clear, true, under);
}

fn drew(x: i32, y: i32, w: i32, h: i32, window: Option<TreeId>) -> Under {
    Under::Within(Drawn {
        r: Rectangle::new((x, y).into(), (w, h).into()),
        window: window.map(Into::into),
    })
}

#[test]
fn a_commit_no_glass_reads_leaves_the_backdrop_and_one_in_a_glass_or_its_margin_draws_it() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let spot = scene.tree_create(desktop);
    scene.set_position(spot, 60, 40);
    scene.rect_create(spot, (20, 20), [0.0, 0.0, 0.0, 1.0]);
    scene.set_enabled(spot, false);
    let windows = scene.tree_create(root);
    let _glass = glass_window(&mut scene, &ctx, windows, (20, 20), (120, 80), None);
    asked_frame(&mut renderer, &ctx, &scene, Under::Anywhere);
    // The spot stands in for the pixels a program's commit changed.
    scene.set_enabled(spot, true);
    asked_frame(&mut renderer, &ctx, &scene, drew(250, 150, 60, 40, None));
    assert!(
        backdrop_red(&mut renderer, &ctx, (70, 50)) > 230,
        "a commit clear of every glass's reach leaves the backdrop as it was"
    );
    asked_frame(&mut renderer, &ctx, &scene, drew(144, 50, 4, 4, None));
    assert!(
        backdrop_red(&mut renderer, &ctx, (70, 50)) < 20,
        "a commit in the glass's blur margin draws it"
    );
    scene.set_enabled(spot, false);
    asked_frame(&mut renderer, &ctx, &scene, drew(60, 40, 20, 20, None));
    assert!(
        backdrop_red(&mut renderer, &ctx, (70, 50)) > 230,
        "a commit under the glass draws it"
    );
}

/// The client of [`holed_window`]'s glass, window-local.
const CLIENT: Rect = Rect::new(10, 30, 160, 100);

/// A window at `at` whose left-out chrome holds a 180x140 frame of glass around `client`.
fn holed_window(
    scene: &mut DeskScene,
    ctx: &Rc<GlassCtx>,
    windows: TreeId,
    at: (i32, i32),
    client: Rect,
) -> (TreeId, Backdrop) {
    let window = scene.tree_create(windows);
    scene.set_position(window, at.0, at.1);
    let chrome = scene.tree_create(window);
    leave_out(scene, chrome);
    let mut pane = sheet_pane((180, 140), &[]);
    pane.holes.push(client);
    let mut glass = Backdrop::new(ctx);
    glass.set(scene, ctx, chrome, Some(pane));
    (window, glass)
}

#[test]
fn a_windows_own_glass_reads_what_the_window_draws_only_outside_its_client() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let spot = scene.tree_create(desktop);
    scene.set_position(spot, 20, 20);
    scene.rect_create(spot, (20, 20), [0.0, 0.0, 0.0, 1.0]);
    scene.set_enabled(spot, false);
    let windows = scene.tree_create(root);
    let (window, _glass) = holed_window(&mut scene, &ctx, windows, (10, 10), CLIENT);
    asked_frame(&mut renderer, &ctx, &scene, Under::Anywhere);
    scene.set_enabled(spot, true);
    asked_frame(
        &mut renderer,
        &ctx,
        &scene,
        drew(20, 40, 160, 100, Some(window)),
    );
    assert!(
        backdrop_red(&mut renderer, &ctx, (30, 30)) > 230,
        "the window drawing in its client leaves its own glass's backdrop as it was"
    );
    asked_frame(&mut renderer, &ctx, &scene, drew(20, 40, 160, 100, None));
    assert!(
        backdrop_red(&mut renderer, &ctx, (30, 30)) < 20,
        "another window drawing there draws it"
    );
    scene.set_enabled(spot, false);
    asked_frame(
        &mut renderer,
        &ctx,
        &scene,
        drew(20, 30, 160, 110, Some(window)),
    );
    assert!(
        backdrop_red(&mut renderer, &ctx, (30, 30)) > 230,
        "the window drawing past its client onto its glass draws it"
    );
}

#[test]
fn glass_that_appears_draws_its_backdrop_in_a_frame_only_a_commit_asked_for() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let _glass = glass_window(&mut scene, &ctx, windows, (10, 10), (80, 50), None);
    asked_frame(&mut renderer, &ctx, &scene, Under::Anywhere);
    assert!(
        backdrop_red(&mut renderer, &ctx, (270, 160)) < 20,
        "far from the glass the backdrop is left clear"
    );
    let _new = glass_window(&mut scene, &ctx, windows, (230, 130), (80, 60), None);
    asked_frame(&mut renderer, &ctx, &scene, drew(150, 100, 4, 4, None));
    assert!(
        backdrop_red(&mut renderer, &ctx, (270, 160)) > 230,
        "the new glass's backdrop is drawn"
    );
}

#[test]
fn a_windows_client_counts_as_unread_by_its_own_glass_at_fractional_scales() {
    let mut scene = DeskScene::new();
    let ctx = GlassCtx::new();
    let root = scene.root();
    let windows = scene.tree_create(root);
    let client = Rect::new(9, 31, 161, 97);
    let at = (21, 13);
    let (window, _glass) = holed_window(&mut scene, &ctx, windows, at, client);
    let (x, y) = (at.0 + client.x, at.1 + client.y);
    let inside = |window: Option<TreeId>| Drawn {
        r: Rectangle::new((x, y).into(), (client.width, client.height).into()),
        window: window.map(Into::into),
    };
    for scale in [1.25, 1.5] {
        let output = test_output_of(400, 250);
        let scale_of = smithay::output::Scale::Fractional(scale);
        output.change_current_state(None, None, Some(scale_of), None);
        ctx.begin(&output, Settings::default(), Quality::Full, Hold::No);
        assert_eq!(
            ctx.readers(&scene, &output, inside(Some(window))),
            Readers::Nobody,
            "the window filling its client at scale {scale}"
        );
        assert_eq!(
            ctx.readers(&scene, &output, inside(None)),
            Readers::Other,
            "another window there at scale {scale}"
        );
        let past = Drawn {
            r: Rectangle::new((x, y - 4).into(), (client.width, client.height).into()),
            window: Some(window.into()),
        };
        assert_eq!(
            ctx.readers(&scene, &output, past),
            Readers::Own,
            "the window drawing past its client at scale {scale}"
        );
    }
}

#[test]
fn a_held_frame_owes_a_windows_own_glass_only_what_it_draws_outside_its_client() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let windows = scene.tree_create(root);
    let (window, _glass) = holed_window(&mut scene, &ctx, windows, (10, 10), CLIENT);
    let output = test_output_of(320, 200);
    asked_frame(&mut renderer, &ctx, &scene, Under::Anywhere);
    held_frame(
        &mut renderer,
        &ctx,
        &scene,
        drew(20, 40, 160, 100, Some(window)),
    );
    assert!(!ctx.owes(&output), "drawing in its client owes nothing");
    held_frame(
        &mut renderer,
        &ctx,
        &scene,
        drew(20, 30, 160, 110, Some(window)),
    );
    assert!(ctx.owes(&output), "drawing past its client owes its glass");
}

/// A screen frame that holds the blur, asked for by `under` alone.
fn held_frame(renderer: &mut GlesRenderer, ctx: &GlassCtx, scene: &DeskScene, under: Under) {
    let output = test_output_of(320, 200);
    let settings = Settings {
        streaks: false,
        ..Settings::default()
    };
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    ctx.begin(&output, settings, Quality::Full, Hold::Keep(under));
    ctx.update_screen_backdrop(renderer, scene, &output, clear, true, under);
}

/// How a held frame left the glass window of [`commit_frame_after`].
#[derive(Clone, Copy)]
enum Left {
    /// Another window drew under it: the blur waits (`skipped`).
    Skipped,
    /// The window drew under its own glass: it owes that glass a catch-up (`owed`).
    Owed,
    /// As `Owed`, and the catch-up was asked for (`take_owed`).
    CatchingUp,
}

/// Whether a commit-only frame far from every glass, after a held frame `left` a change under a
/// glass window unblurred, draws the backdrop under that glass again.
fn commit_frame_after(left: Left) -> Option<bool> {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return None;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (320, 200), [1.0; 4]);
    let spot = scene.tree_create(desktop);
    scene.set_position(spot, 60, 40);
    scene.rect_create(spot, (20, 20), [0.0, 0.0, 0.0, 1.0]);
    scene.set_enabled(spot, false);
    let windows = scene.tree_create(root);
    let (window, _glass) = glass_window(&mut scene, &ctx, windows, (20, 20), (120, 80), None);
    let output = test_output_of(320, 200);
    asked_frame(&mut renderer, &ctx, &scene, Under::Anywhere);
    scene.set_enabled(spot, true);
    let by = match left {
        Left::Skipped => None,
        Left::Owed | Left::CatchingUp => Some(window),
    };
    held_frame(&mut renderer, &ctx, &scene, drew(60, 40, 20, 20, by));
    if let Left::CatchingUp = left {
        assert!(ctx.take_owed(&output), "the catch-up is asked for");
    }
    assert!(
        backdrop_red(&mut renderer, &ctx, (70, 50)) > 230,
        "the held frame leaves the change undrawn"
    );
    asked_frame(
        &mut renderer,
        &ctx,
        &scene,
        drew(250, 150, 60, 40, Some(window)),
    );
    Some(backdrop_red(&mut renderer, &ctx, (70, 50)) < 20)
}

#[test]
fn a_commit_only_frame_after_a_held_change_under_other_glass_draws_it() {
    assert_ne!(commit_frame_after(Left::Skipped), Some(false));
}

#[test]
fn a_commit_only_frame_after_a_held_change_under_the_windows_own_glass_draws_it() {
    assert_ne!(commit_frame_after(Left::Owed), Some(false));
}

#[test]
fn a_commit_only_frame_after_the_catch_up_was_asked_for_draws_it() {
    assert_ne!(commit_frame_after(Left::CatchingUp), Some(false));
}

#[test]
fn no_glass_blurs_under_a_high_contrast_scheme_with_transparency_on() {
    let text = "[appearance]\ninterface = \"glass\"\ncolor_scheme = \"High Contrast Black\"\n";
    let cfg = Config::parse(text).unwrap();
    assert!(cfg.glass.transparency, "the setting is kept");
    assert!(!wanted(&cfg));
    let plain = Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    assert!(wanted(&plain), "without a scheme the glass blurs");
}

#[test]
fn a_drag_that_stops_leaves_no_glass_waiting_for_a_blur() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (1280, 800), [1.0; 4]);
    for i in 0..12 {
        let icon = scene.tree_create(desktop);
        scene.set_position(icon, 20 + 90 * (i / 6), 20 + 110 * (i % 6));
        scene.rect_create(icon, (48, 48), [0.0, 0.0, 0.0, 1.0]);
    }
    let windows = scene.tree_create(root);
    let window = scene.tree_create(windows);
    let chrome = scene.tree_create(window);
    leave_out(&mut scene, chrome);
    let mut glass = Backdrop::new(&ctx);
    let mut pane = sheet_pane((600, 400), &[]);
    pane.holes = vec![Rect::new(8, 30, 584, 362)];
    glass.set(&mut scene, &ctx, chrome, Some(pane));
    let output = test_output_of(1280, 800);
    let (mut x, mut y, mut stale) = (100, 60, Vec::new());
    for i in 0..400 {
        let s = if (i / 40) % 2 == 0 { 1 } else { -1 };
        x += s * 11;
        y += s * 8;
        scene.set_position(window, x, y);
        screen_frame(&mut renderer, &ctx, &scene, &output, Quality::Coarse, &[]);
        if ctx.any_stale() {
            stale.push(i);
        }
    }
    assert!(
        stale.is_empty(),
        "the blur after frames {stale:?} left glass behind"
    );
}

/// The bytes of the private backdrops: each is three textures of its size at the full blur.
fn private_bytes(ctx: &GlassCtx) -> i64 {
    (private_textures(ctx).iter())
        .map(|(_, s)| 3 * 4 * i64::from(s.w) * i64::from(s.h))
        .sum()
}

/// The pixels of one screen frame of `scene` drawn with `hold`, `under` having asked for it.
fn screen_pixels(
    renderer: &mut GlesRenderer,
    ctx: &GlassCtx,
    scene: &DeskScene,
    output: &Output,
    asked: (Hold, Under),
) -> Vec<u32> {
    screen_pixels_in(renderer, ctx, scene, output, trail_settings(), asked)
}

fn screen_pixels_in(
    renderer: &mut GlesRenderer,
    ctx: &GlassCtx,
    scene: &DeskScene,
    output: &Output,
    settings: Settings,
    asked: (Hold, Under),
) -> Vec<u32> {
    let elements = screen_elements(renderer, ctx, scene, output, settings, asked);
    let size = ctx.pass.get().output;
    let mut target = crate::offscreen::Target::new(renderer, size, 1.0).unwrap();
    target.render(renderer, &elements).unwrap();
    target.read(renderer).unwrap().pixels
}

fn screen_elements(
    renderer: &mut GlesRenderer,
    ctx: &GlassCtx,
    scene: &DeskScene,
    output: &Output,
    settings: Settings,
    (hold, under): (Hold, Under),
) -> Vec<SceneElement<GlesRenderer>> {
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    ctx.begin(output, settings, Quality::Full, hold);
    ctx.update_screen_backdrop(renderer, scene, output, clear, true, under);
    let scale = Scale::from(output.current_scale().fractional_scale());
    let mut elements = scene.render_elements_for(renderer, output);
    if ctx.settle(output, &elements, scale) {
        ctx.update_backdrop(renderer, scene, output, clear, true);
        elements = scene.render_elements_for(renderer, output);
    }
    elements
}

const NOW: (Hold, Under) = (Hold::No, Under::Anywhere);

/// Ten windows of glass that overlap over a striped desktop, a bar of glass over them at the
/// output's foot, and an opaque window over their middle that hides them all, off at first.
struct Heap {
    ctx: Rc<GlassCtx>,
    scene: DeskScene,
    output: Output,
    cover: TreeId,
    _glass: Vec<(TreeId, Backdrop)>,
}

fn heap(cover_shown: bool, cover_at: (i32, i32)) -> Heap {
    let ctx = GlassCtx::new();
    let mut scene = DeskScene::new();
    let output = test_output_of(960, 540);
    let root = scene.root();
    let desktop = scene.tree_create(root);
    for i in 0..24 {
        let stripe = scene.rect_create(desktop, (40, 540), [(i % 2) as f32, 0.4, 0.2, 1.0]);
        scene.set_position(stripe, i * 40, 0);
    }
    let windows = scene.tree_create(root);
    let mut glass: Vec<_> = (0..10)
        .map(|i| {
            let at = (100 + 10 * i, 80 + 5 * i);
            glass_window(&mut scene, &ctx, windows, at, (400, 200), None)
        })
        .collect();
    let cover = scene.tree_create(windows);
    scene.rect_create(cover, (960, 360), [0.1, 0.2, 0.3, 1.0]);
    scene.set_position(cover, cover_at.0, cover_at.1);
    scene.set_enabled(cover, cover_shown);
    let bars = scene.tree_create(root);
    glass.push(glass_window(
        &mut scene,
        &ctx,
        bars,
        (0, 510),
        (960, 30),
        None,
    ));
    Heap {
        ctx,
        scene,
        output,
        cover,
        _glass: glass,
    }
}

#[test]
fn glass_an_opaque_window_hides_keeps_no_backdrop_and_shows_its_blur_at_once_when_uncovered() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let mut h = heap(false, (0, 0));
    let r = &mut renderer;
    let open = screen_pixels(r, &h.ctx, &h.scene, &h.output, NOW);
    let shown = private_bytes(&h.ctx);
    assert!(private_textures(&h.ctx).len() >= 10, "one a window");
    h.scene.set_enabled(h.cover, true);
    screen_pixels(r, &h.ctx, &h.scene, &h.output, NOW);
    h.ctx.output_stopped(&h.output);
    let hidden = private_bytes(&h.ctx);
    assert_eq!(hidden, 0, "of {shown}");
    let drawn = h.ctx.backdrops.borrow()[&h.output.name()].needed.clone();
    let windows = Rectangle::new((100, 80).into(), (490, 245).into());
    assert!(
        !drawn.iter().any(|n| n.overlaps(windows)),
        "the output's backdrop is not blurred for them either"
    );
    h.scene.set_enabled(h.cover, false);
    let back = screen_pixels(r, &h.ctx, &h.scene, &h.output, NOW);
    assert!(back == open, "uncovered glass shows what it showed before");
}

#[test]
fn a_window_moved_off_glass_shows_that_glass_as_a_first_frame_does() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let r = &mut renderer;
    let mut h = heap(true, (0, 0));
    screen_pixels(r, &h.ctx, &h.scene, &h.output, NOW);
    // A step may uncover a strip of every window, of some and of none, in a frame that blurs or
    // one that holds the last blur.
    let commit = Under::Within(Drawn {
        r: Rectangle::new((900, 0).into(), (4, 4).into()),
        window: None,
    });
    for (x, how) in [
        (130, NOW),
        (0, NOW),
        (160, (Hold::Keep(commit), commit)),
        (20, NOW),
        (320, (Hold::No, commit)),
    ] {
        h.scene.set_position(h.cover, x, 0);
        let live = screen_pixels(r, &h.ctx, &h.scene, &h.output, how);
        let fresh = heap(true, (x, 0));
        let fresh = screen_pixels(r, &fresh.ctx, &fresh.scene, &fresh.output, NOW);
        assert!(live == fresh, "cover at {x}, {how:?}");
    }
}

#[test]
fn glass_hidden_and_uncovered_between_two_blurs_shows_its_own_backdrop() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let r = &mut renderer;
    let mut h = heap(false, (0, 0));
    let open = screen_pixels(r, &h.ctx, &h.scene, &h.output, NOW);
    let commit = Under::Within(Drawn {
        r: Rectangle::new((200, 150).into(), (100, 60).into()),
        window: None,
    });
    let held = (Hold::Keep(commit), commit);
    h.scene.set_enabled(h.cover, true);
    screen_pixels(r, &h.ctx, &h.scene, &h.output, held);
    h.scene.set_enabled(h.cover, false);
    let back = screen_pixels(r, &h.ctx, &h.scene, &h.output, held);
    assert!(back == open);
}

/// The pixels of a frame that copies the output of `h`.
fn copied_pixels(renderer: &mut GlesRenderer, h: &Heap) -> Vec<u32> {
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    let (ctx, scene, output) = (&h.ctx, &h.scene, &h.output);
    ctx.begin(output, trail_settings(), Quality::Full, Hold::No);
    ctx.update_copy_backdrop(renderer, scene, output, clear, true);
    let elements = scene.render_elements_for(renderer, output);
    let mut target = crate::offscreen::Target::new(renderer, (960, 540).into(), 1.0).unwrap();
    target.render(renderer, &elements).unwrap();
    target.read(renderer).unwrap().pixels
}

#[test]
fn a_capture_taken_before_the_screen_shows_glass_again_after_all_was_hidden_blurs_it() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let r = &mut renderer;
    let mut h = heap(false, (0, 0));
    let open = screen_pixels(r, &h.ctx, &h.scene, &h.output, NOW);
    let root = h.scene.root();
    let lid = h.scene.tree_create(root);
    h.scene.rect_create(lid, (960, 540), [0.1, 0.2, 0.3, 1.0]);
    for _ in 0..2 {
        screen_pixels(r, &h.ctx, &h.scene, &h.output, NOW);
    }
    assert!(h.ctx.backdrops.borrow()[&h.output.name()].hidden);
    h.scene.set_enabled(lid, false);
    let captured = copied_pixels(r, &h);
    assert!(captured == open, "the capture");
    let screen = screen_pixels(r, &h.ctx, &h.scene, &h.output, NOW);
    assert!(screen == open, "the screen after it");
}

#[test]
fn a_capture_taken_before_the_screen_shows_uncovered_glass_blurs_it() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let r = &mut renderer;
    let mut h = heap(true, (0, 0));
    screen_pixels(r, &h.ctx, &h.scene, &h.output, NOW);
    h.scene.set_enabled(h.cover, false);
    let captured = copied_pixels(r, &h);
    let fresh = heap(false, (0, 0));
    let fresh = screen_pixels(r, &fresh.ctx, &fresh.scene, &fresh.output, NOW);
    assert!(captured == fresh);
}

#[test]
fn hidden_glass_that_a_shown_windows_ring_reads_keeps_its_backdrop() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let client = Rect::new(20, 20, 400, 300);
    let lay = |at: (i32, i32), on: bool| {
        let ctx = GlassCtx::new();
        let mut scene = DeskScene::new();
        let root = scene.root();
        let desktop = scene.tree_create(root);
        scene.rect_create(desktop, (960, 540), [1.0; 4]);
        let windows = scene.tree_create(root);
        let low = glass_window(&mut scene, &ctx, windows, at, (60, 60), None);
        let (window, mut glass) = holed_window(&mut scene, &ctx, windows, (100, 100), client);
        let mut pane = sheet_pane((440, 340), &[]);
        pane.holes.push(client);
        let chrome = scene.tree_create(window);
        leave_out(&mut scene, chrome);
        glass.set(&mut scene, &ctx, chrome, Some(pane));
        let body = scene.rect_create(window, (400, 300), [0.2, 0.2, 0.2, 1.0]);
        scene.set_position(body, 20, 20);
        scene.set_enabled(window, on);
        (ctx, scene, low, (window, glass))
    };
    let output = test_output_of(960, 540);
    let own = |(ctx, _, low, _): &(Rc<GlassCtx>, DeskScene, (TreeId, Backdrop), _)| {
        let low: *const Glass = Rc::as_ptr(&low.1.glass);
        ctx.beneath.borrow().keys().any(|(_, g)| *g == low)
    };
    let edge = lay((122, 122), true);
    screen_pixels(&mut renderer, &edge.0, &edge.1, &output, NOW);
    assert!(own(&edge), "within the blur's reach of the ring");
    let middle = lay((290, 220), true);
    screen_pixels(&mut renderer, &middle.0, &middle.1, &output, NOW);
    assert!(!own(&middle), "clear of all the ring reads");
    assert_eq!(middle.0.unseen.borrow().len(), 1);
}

#[test]
fn a_commit_over_glass_it_hides_blurs_nothing() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let mut h = heap(true, (0, 0));
    screen_pixels(&mut renderer, &h.ctx, &h.scene, &h.output, NOW);
    let over = Drawn {
        r: Rectangle::new((200, 150).into(), (100, 60).into()),
        window: None,
    };
    let readers = |h: &Heap| h.ctx.readers(&h.scene, &h.output, over);
    assert_eq!(readers(&h), Readers::Nobody);
    h.scene.set_enabled(h.cover, false);
    screen_pixels(&mut renderer, &h.ctx, &h.scene, &h.output, NOW);
    assert_eq!(readers(&h), Readers::Other, "the windows show again");
}

#[test]
fn hidden_glass_drops_its_backdrop_while_only_commits_ask_for_frames() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let mut h = heap(false, (0, 0));
    let start = Instant::now();
    h.ctx.clock.set(Some(start));
    screen_pixels(&mut renderer, &h.ctx, &h.scene, &h.output, NOW);
    h.scene.set_enabled(h.cover, true);
    screen_pixels(&mut renderer, &h.ctx, &h.scene, &h.output, NOW);
    assert!(private_bytes(&h.ctx) > 0, "a drag may uncover it soon");
    let video = Under::Within(Drawn {
        r: Rectangle::new((200, 150).into(), (100, 60).into()),
        window: None,
    });
    h.ctx
        .clock
        .set(Some(start + KEEP_IDLE + Duration::from_millis(1)));
    screen_pixels(
        &mut renderer,
        &h.ctx,
        &h.scene,
        &h.output,
        (Hold::No, video),
    );
    assert_eq!(private_bytes(&h.ctx), 0);
}

#[test]
fn a_strip_is_the_feeds_bounds_on_a_grid_and_only_where_it_halves_a_large_output() {
    let r = |x: i32, y: i32, w: i32, h: i32| {
        Rectangle::<i32, Physical>::new((x, y).into(), (w, h).into())
    };
    let of = |feeds: &[_], (w, h): (i32, i32), d| strip(feeds, (w, h).into(), d);
    let bar = r(0, 984, 1920, 96);
    assert_eq!(of(&[bar], (1920, 1080), 2), Some(r(0, 936, 1920, 144)));
    let menu = r(0, 700, 430, 380);
    assert_eq!(
        of(&[bar, menu], (1920, 1080), 2),
        Some(r(0, 648, 1920, 432))
    );
    let side = r(1800, 0, 120, 1080);
    assert_eq!(of(&[side], (1920, 1080), 2), Some(r(1800, 0, 120, 1080)));
    assert_eq!(
        of(&[r(500, 300, 100, 100)], (1920, 1080), 2),
        Some(r(480, 288, 120, 144))
    );
    assert_eq!(
        of(&[bar, r(0, 539, 9, 9)], (1920, 1080), 2),
        None,
        "over half"
    );
    assert_eq!(
        of(&[r(0, 1000, 1920, 80)], (1920, 1080), 4),
        None,
        "a small backdrop"
    );
    assert_eq!(of(&[], (1920, 1080), 2), None, "no glass");
}

/// A striped desktop with a bar of glass at the output's foot and a glass window, hidden at first.
struct Desk {
    ctx: Rc<GlassCtx>,
    scene: DeskScene,
    output: Output,
    stripe: reprisescene::RectId,
    window: TreeId,
    bar: TreeId,
    _glass: [(TreeId, Backdrop); 2],
}

fn desk((w, h): (i32, i32), scale: i32) -> Desk {
    let ctx = GlassCtx::new();
    ctx.clock.set(Some(Instant::now()));
    let output = test_output_of(w * scale, h * scale);
    let scaled = smithay::output::Scale::Integer(scale);
    output.change_current_state(None, None, Some(scaled), None);
    let mut scene = DeskScene::new();
    let root = scene.root();
    let desktop = scene.tree_create(root);
    scene.rect_create(desktop, (w, h), [0.2, 0.4, 0.7, 1.0]);
    let mut stripe = |i: i32| {
        let c = [(i % 3) as f32 / 2.0, (i % 5) as f32 / 4.0, 0.3, 1.0];
        let r = scene.rect_create(desktop, (5 + i % 7, h), c);
        scene.set_position(r, i * 23, i % 2 * (h - 33));
        r
    };
    let first = stripe(1);
    (2..w / 23).for_each(|i| _ = stripe(i));
    let windows = scene.tree_create(root);
    let bar = glass_window(&mut scene, &ctx, windows, (0, h - 40), (w, 40), None);
    let window = glass_window(&mut scene, &ctx, windows, (200, 60), (411, 303), None);
    scene.set_enabled(window.0, false);
    Desk {
        stripe: first,
        window: window.0,
        bar: bar.0,
        _glass: [bar, window],
        ctx,
        scene,
        output,
    }
}

impl Desk {
    fn area(&self) -> Rectangle<i32, Physical> {
        self.ctx.backdrops.borrow()["test"].area
    }

    fn whole(&self) -> Rectangle<i32, Physical> {
        Rectangle::from_size(self.output.current_mode().unwrap().size)
    }

    /// The area held after a frame `secs` later than the last.
    fn area_after(&self, renderer: &mut GlesRenderer, secs: u64) -> Rectangle<i32, Physical> {
        let now = self.ctx.clock.get().unwrap() + Duration::from_secs(secs);
        self.ctx.clock.set(Some(now));
        let settings = trail_settings();
        screen_elements(
            renderer,
            &self.ctx,
            &self.scene,
            &self.output,
            settings,
            NOW,
        );
        self.area()
    }
}

type DeskStep = (&'static str, u64, bool, fn(&mut Desk));

#[test]
fn the_backdrop_holds_the_bars_strip_grows_for_a_window_and_shrinks_later_with_no_pixel_changed() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let onyx = Settings {
        style: reprisekit::glass::Style::Onyx,
        material: Material::Smoked,
        ..Settings::default()
    };
    let steps: [DeskStep; 7] = [
        ("the bar alone", 0, true, |_| {}),
        ("a change under the bar", 1, true, |d| {
            d.scene.rect_set_color(d.stripe, [1.0, 0.0, 0.0, 1.0])
        }),
        ("a window opens", 2, false, |d| {
            d.scene.set_enabled(d.window, true)
        }),
        ("it moves", 3, false, |d| {
            d.scene.set_position(d.window, 321, 97)
        }),
        ("it closes", 4, false, |d| {
            d.scene.set_enabled(d.window, false)
        }),
        ("five minutes on", 305, true, |_| {}),
        ("another change under the bar", 306, true, |d| {
            d.scene.set_position(d.stripe, 77, 1)
        }),
    ];
    for (size, scale) in [((1920, 1080), 1), ((1440, 810), 2)] {
        for settings in [Settings::default(), onyx] {
            let [mut fitted, mut whole] = [desk(size, scale), desk(size, scale)];
            // The other desk's backdrop is made whole and never settles.
            whole.scene.set_enabled(whole.window, true);
            screen_pixels_in(
                &mut renderer,
                &whole.ctx,
                &whole.scene,
                &whole.output,
                settings,
                NOW,
            );
            whole.scene.set_enabled(whole.window, false);
            let t0 = fitted.ctx.clock.get().expect("desk sets the clock");
            for (what, at, small, step) in steps {
                let now = Some(t0 + Duration::from_secs(at));
                let [a, b] = [&mut fitted, &mut whole].map(|d| {
                    step(d);
                    d.ctx.clock.set(now);
                    screen_pixels_in(&mut renderer, &d.ctx, &d.scene, &d.output, settings, NOW)
                });
                for b in whole.ctx.backdrops.borrow_mut().values_mut() {
                    b.spread = Some(t0 + Duration::from_secs(600));
                }
                let case = format!("{:?} at scale {scale}, {what}", settings.style);
                assert_eq!(whole.area(), whole.whole(), "{case}: the whole desk's");
                match small {
                    true => assert!(2 * fitted.area().size.h < whole.area().size.h, "{case}"),
                    false => assert_eq!(fitted.area(), whole.area(), "{case}"),
                }
                let differ = a.iter().zip(&b).filter(|(a, b)| a != b).count();
                assert_eq!(differ, 0, "{case}: pixels unlike the whole backdrop's");
            }
        }
    }
}

#[test]
fn a_held_frame_draws_a_backdrop_that_lacks_what_new_glass_reads() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let mut d = desk((1920, 1080), 1);
    screen_pixels(&mut renderer, &d.ctx, &d.scene, &d.output, NOW);
    let strip = d.area();
    let held = (Hold::Keep(Under::Nothing), Under::Nothing);
    screen_pixels(&mut renderer, &d.ctx, &d.scene, &d.output, held);
    assert_eq!(d.area(), strip, "the bar's own held frame");
    d.scene.set_enabled(d.window, true);
    screen_pixels(&mut renderer, &d.ctx, &d.scene, &d.output, held);
    assert_eq!(d.area(), d.whole(), "a window's glass in a held frame");
}

#[test]
fn a_popup_that_closed_leaves_the_bars_strip_again() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let r = &mut renderer;
    let mut d = desk((1920, 1080), 1);
    let bar = d.area_after(r, 0);
    d.scene.set_position(d.window, 200, 737);
    d.scene.set_enabled(d.window, true);
    assert_eq!(
        d.area_after(r, 1),
        bar,
        "on the bar's edge both draw from their own"
    );
    d.scene.set_position(d.window, 200, 704);
    assert_eq!(
        d.area_after(r, 1),
        d.whole(),
        "clear of it the popup reads this one"
    );
    let popup = d.area_after(r, 301);
    assert!(popup.contains_rect(bar) && popup != bar && popup != d.whole());
    d.scene.set_enabled(d.window, false);
    assert_eq!(d.area_after(r, 1), popup, "just closed");
    assert_eq!(d.area_after(r, 301), bar, "closed for a while");
}

#[test]
fn a_drag_on_another_output_leaves_the_strip_as_it_is() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let r = &mut renderer;
    let d = desk((1920, 1080), 1);
    let shown = d.area_after(r, 0);
    let clear = Color32F::from([0.0, 0.0, 0.0, 1.0]);
    (d.ctx).begin(&d.output, Settings::default(), Quality::Coarse, Hold::No);
    (d.ctx).update_backdrop(r, &d.scene, &d.output, clear, true);
    assert_eq!(d.area(), shown);
}

#[test]
fn a_hidden_bar_that_slides_in_leaves_the_strip_as_it_is() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let r = &mut renderer;
    let shown = desk((1920, 1080), 1).area_after(r, 0);
    let mut d = desk((1920, 1080), 1);
    for y in [1078, 1076, 1060, 1040] {
        d.scene.set_position(d.bar, 0, y);
        assert_eq!(d.area_after(r, 0), shown, "the bar at {y}");
    }
}

#[test]
fn an_output_without_glass_holds_a_cell_until_some_shows() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let r = &mut renderer;
    let bar = desk((1920, 1080), 1).area_after(r, 0);
    let mut d = desk((1920, 1080), 1);
    d.scene.set_enabled(d.bar, false);
    let cell = d.area_after(r, 0);
    assert_eq!(cell.size, (120, 72).into());
    d.scene.set_enabled(d.bar, true);
    assert_eq!(d.area_after(r, 1), bar, "the bar's, in one step");
    d.scene.set_enabled(d.window, true);
    assert_eq!(d.area_after(r, 1), d.whole());
    d.scene.set_enabled(d.window, false);
    d.scene.set_enabled(d.bar, false);
    assert_eq!(d.area_after(r, 1), d.whole(), "all glass just gone");
    assert_eq!(d.area_after(r, 301), cell, "gone for a while");
    d.scene.set_position(d.window, 200, 704);
    d.scene.set_enabled(d.window, true);
    let low = d.area_after(r, 1);
    assert!(low != cell && low != d.whole());
    assert_eq!(d.area_after(r, 301), low, "a low window open for a while");
    d.scene.set_enabled(d.window, false);
    assert_eq!(d.area_after(r, 1), low, "just closed");
    assert_eq!(d.area_after(r, 301), cell, "closed for a while");
}

#[test]
fn another_scale_of_the_same_mode_draws_as_a_fresh_start_would() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let r = &mut renderer;
    for (from, to) in [(2.0, 1.0), (1.0, 2.0), (1.25, 2.5)] {
        let shown = |d: &Desk, r: &mut GlesRenderer, scale: f64| {
            let scale = smithay::output::Scale::Fractional(scale);
            (d.output).change_current_state(None, None, Some(scale), None);
            screen_pixels(r, &d.ctx, &d.scene, &d.output, NOW)
        };
        let [live, fresh] = [desk((320, 200), 2), desk((320, 200), 2)];
        shown(&live, r, from);
        let (a, b) = (shown(&live, r, to), shown(&fresh, r, to));
        assert_eq!(live.area(), fresh.area(), "{from} to {to}");
        let differ = a.iter().zip(&b).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "{from} to {to}: pixels unlike a fresh start's");
    }
}

#[test]
fn another_mode_with_as_many_texels_makes_the_backdrop_anew() {
    let Ok(mut renderer) = reprisefx::headless::renderer() else {
        reprisekit::pins::skipped("no renderer");
        return;
    };
    let r = &mut renderer;
    let want = desk((1920, 1080), 1).area_after(r, 0);
    let d = desk((1920, 1080), 2);
    assert_ne!(d.area_after(r, 0), want);
    let mode = smithay::output::Mode {
        size: (1920, 1080).into(),
        refresh: 60_000,
    };
    let scale = smithay::output::Scale::Integer(1);
    (d.output).change_current_state(Some(mode), None, Some(scale), None);
    assert_eq!(d.area_after(r, 1), want);
}
