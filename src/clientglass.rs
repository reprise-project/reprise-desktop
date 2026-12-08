//! A client's blur region (ext-background-effect-v1) under Glass: the window's frame glass runs
//! down under it, blurred and tinted as the frame is, and the client draws over it. A region
//! across the client's whole top opens the frame's client edges along it (`glass_top`).
//!
//! On a layer surface the region becomes a plain pane of its own (`layer_pane`): one shape on the
//! region's bounding box, holed where the region is not, with the look's corners rounded except
//! where it lies along an output edge as a bar does, or as a full-screen region does.

use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Rectangle};
use smithay::wayland::background_effect::{
    BackgroundEffectSurfaceCachedState, Capability, ExtBackgroundEffectHandler,
};
use smithay::wayland::compositor::{RectangleKind, with_states};
use smithay::wayland::shell::wlr_layer::Anchor;

use crate::compositor::State;
use crate::glass::{Pane, PaneShape};
use crate::raster::Rect;

impl ExtBackgroundEffectHandler for State {
    fn capabilities(&self) -> Capability {
        if crate::glass::wanted(&self.config) {
            Capability::Blur
        } else {
            Capability::empty()
        }
    }
}

/// Past this many ops a region is taken as the bounding box of its adds.
const MAX_OPS: usize = 64;

type Op = (RectangleKind, Rectangle<i32, Logical>);

/// A window's last committed blur region ops and their `disjoint` rects, redone only when the
/// ops change.
#[derive(Default)]
pub struct BlurOps {
    ops: Vec<Op>,
    rects: Vec<Rectangle<i32, Logical>>,
}

impl BlurOps {
    fn update(&mut self, ops: &[Op]) {
        if !same_ops(&self.ops, ops) {
            self.ops = ops.to_vec();
            self.rects = disjoint(ops);
        }
    }
}

fn same_ops(a: &[Op], b: &[Op]) -> bool {
    let kind = |k: &RectangleKind| matches!(k, RectangleKind::Add);
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|((ka, ra), (kb, rb))| ra == rb && kind(ka) == kind(kb))
}

/// `surface`'s committed blur region as disjoint rects in client coordinates (the surface's
/// minus its window geometry's `origin`), cut to the `client` size.
pub fn region(
    surface: &WlSurface,
    cache: &mut BlurOps,
    origin: (i32, i32),
    client: (i32, i32),
) -> Vec<Rect> {
    with_states(surface, |s| {
        let mut state = s.cached_state.get::<BackgroundEffectSurfaceCachedState>();
        let ops = state.current().blur_region.as_ref().map(|r| &r.rects[..]);
        cache.update(ops.unwrap_or_default());
    });
    let area = Rectangle::<i32, Logical>::new(origin.into(), client.into());
    cache
        .rects
        .iter()
        .filter_map(|r| r.intersection(area))
        .map(|r| Rect::new(r.loc.x - origin.0, r.loc.y - origin.1, r.size.w, r.size.h))
        .collect()
}

/// The part of a layer surface of `size`, placed at `at`, that may hold glass, in surface
/// coordinates: the surface cut to `full`, its output's box.
pub fn layer_area(size: (i32, i32), at: (i32, i32), full: Rect) -> Rect {
    let local = Rect::new(full.x - at.0, full.y - at.1, full.width, full.height);
    Rect::new(0, 0, size.0, size.1).intersect(&local)
}

/// The glass under the blur region `rects` (disjoint, surface coordinates) of a layer surface at
/// `at` on the output box `full`: one shape on their bounding box, holed where they are not.
pub fn layer_pane(
    rects: &[Rect],
    at: (i32, i32),
    full: Rect,
    corner: &'static [i32],
    anchor: Anchor,
) -> Option<Pane> {
    let rects: Vec<Rect> = rects.iter().copied().filter(|r| !r.is_empty()).collect();
    let bounds = rects.iter().fold(Rect::default(), |b, r| b.join(r));
    if bounds.is_empty() {
        return None;
    }
    let logical =
        |r: Rect| Rectangle::<i32, Logical>::new((r.x, r.y).into(), (r.width, r.height).into());
    let holes = logical(bounds)
        .subtract_rects(rects.iter().map(|&r| logical(r)))
        .into_iter()
        .map(|h| Rect::new(h.loc.x, h.loc.y, h.size.w, h.size.h))
        .collect();
    let on = Rect::new(
        at.0 + bounds.x,
        at.1 + bounds.y,
        bounds.width,
        bounds.height,
    );
    let (top, bottom) = (on.y <= full.y, on.bottom() >= full.bottom());
    let (left, right) = (on.x <= full.x, on.right() >= full.right());
    // A surface anchored on all four sides is a canvas over the output, not a bar on its edge:
    // its glass is square on a side only where it spans the whole output along that side.
    let canvas = anchor == Anchor::all();
    let square = |side: Anchor, flush: bool, spans: bool| {
        flush && anchor.contains(side) && (!canvas || spans)
    };
    Some(Pane {
        shapes: vec![PaneShape {
            rect: bounds,
            corner,
            square_top: square(Anchor::TOP, top, left && right),
            square_bottom: square(Anchor::BOTTOM, bottom, left && right),
            square_left: square(Anchor::LEFT, left, top && bottom),
            square_right: square(Anchor::RIGHT, right, top && bottom),
        }],
        holes,
    })
}

/// A wl_region's adds and subtracts, applied in order, as rects that do not overlap.
fn disjoint(ops: &[Op]) -> Vec<Rectangle<i32, Logical>> {
    if ops.len() > MAX_OPS {
        return ops
            .iter()
            .filter(|(k, _)| matches!(k, RectangleKind::Add))
            .map(|&(_, r)| r)
            .reduce(|a, b| a.merge(b))
            .into_iter()
            .filter(|r| !r.is_empty())
            .collect();
    }
    let mut out: Vec<Rectangle<i32, Logical>> = Vec::new();
    for &(kind, r) in ops {
        match kind {
            RectangleKind::Add => {
                let fresh = r.subtract_rects(out.iter().copied());
                out.extend(fresh);
            }
            RectangleKind::Subtract => {
                out = out.into_iter().flat_map(|o| o.subtract_rect(r)).collect();
            }
        }
    }
    out.retain(|r| !r.is_empty());
    out
}

/// How many of a `width` wide client's top rows `rects` cover from edge to edge, unbroken.
pub fn glass_top(rects: &[Rect], width: i32) -> i32 {
    let mut y = 0;
    loop {
        let mut row: Vec<&Rect> = rects
            .iter()
            .filter(|r| r.y <= y && y < r.bottom())
            .collect();
        row.sort_by_key(|r| r.x);
        let mut x = 0;
        for r in &row {
            if r.x > x {
                break;
            }
            x = x.max(r.right());
        }
        if row.is_empty() || x < width {
            return y;
        }
        match row.iter().map(|r| r.bottom()).min() {
            Some(next) => y = next,
            None => return y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    #[test]
    fn a_band_across_the_top_is_glass_that_many_rows_down() {
        assert_eq!(glass_top(&[Rect::new(0, 0, 400, 78)], 400), 78);
    }

    #[test]
    fn a_band_short_of_either_side_or_below_the_top_opens_nothing() {
        assert_eq!(glass_top(&[Rect::new(1, 0, 399, 78)], 400), 0);
        assert_eq!(glass_top(&[Rect::new(0, 0, 399, 78)], 400), 0);
        assert_eq!(glass_top(&[Rect::new(0, 5, 400, 78)], 400), 0);
        assert_eq!(glass_top(&[], 400), 0);
    }

    #[test]
    fn side_by_side_and_stacked_rects_add_up() {
        let rects = [
            Rect::new(0, 0, 150, 40),
            Rect::new(150, 0, 250, 20),
            Rect::new(150, 20, 250, 30),
        ];
        assert_eq!(glass_top(&rects, 400), 40, "the left one ends first");
    }

    #[test]
    fn a_subtract_cuts_a_hole_out_of_what_was_added() {
        let ops = [
            (RectangleKind::Add, r(0, 0, 100, 50)),
            (RectangleKind::Subtract, r(0, 30, 100, 20)),
            (RectangleKind::Add, r(50, 0, 100, 10)),
        ];
        let got = disjoint(&ops);
        let area: i32 = got.iter().map(|r| r.size.w * r.size.h).sum();
        assert_eq!(area, 100 * 30 + 50 * 10, "{got:?}");
        for (i, a) in got.iter().enumerate() {
            for b in &got[i + 1..] {
                assert!(!a.overlaps(*b), "{a:?} and {b:?} overlap");
            }
        }
    }

    #[test]
    fn a_region_past_the_op_cap_is_the_bounding_box_of_its_adds() {
        let mut ops: Vec<Op> = (0..10_000)
            .map(|i| (RectangleKind::Add, r(i % 100 * 3, i / 100 * 3, 2, 2)))
            .collect();
        ops.push((RectangleKind::Subtract, r(0, 0, 50, 50)));
        let started = std::time::Instant::now();
        assert_eq!(disjoint(&ops), vec![r(0, 0, 299, 299)]);
        assert!(started.elapsed() < std::time::Duration::from_millis(100));
    }

    const CORNER: &[i32] = &[3, 1];
    const FULL: Rect = Rect::new(0, 0, 1920, 1080);

    #[test]
    fn a_ring_is_one_rounded_shape_holed_inside_its_border() {
        let panel = Rect::new(100, 200, 300, 400);
        let ring = [
            Rect::new(100, 200, 300, 8),
            Rect::new(100, 592, 300, 8),
            Rect::new(100, 208, 8, 384),
            Rect::new(392, 208, 8, 384),
        ];
        let pane = layer_pane(&ring, (0, 0), FULL, CORNER, Anchor::all()).unwrap();
        assert_eq!(pane.shapes.len(), 1);
        let s = pane.shapes[0];
        assert_eq!(s.rect, panel);
        assert_eq!(s.corner, CORNER);
        assert!(!s.square_top && !s.square_bottom && !s.square_left && !s.square_right);
        assert_eq!(pane.holes, vec![panel.inset(8)]);
    }

    /// The corner radii (tl, tr, br, bl) the pane draws with, under Molten.
    fn radii(pane: &Pane) -> [f32; 4] {
        let shapes = crate::glass::drawn_shapes(pane, reprisekit::glass::Material::Molten, 1.0);
        assert_eq!(shapes.len(), 1);
        shapes[0].1
    }

    #[test]
    fn a_full_width_bar_on_the_outputs_edge_stays_square() {
        let bar = Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT;
        let pane = layer_pane(&[Rect::new(0, 0, 1920, 40)], (0, 1040), FULL, CORNER, bar).unwrap();
        assert_eq!(radii(&pane), [0.0; 4]);
        assert!(pane.holes.is_empty());
    }

    #[test]
    fn a_dock_on_the_bottom_edge_rounds_only_its_top_corners() {
        let dock = [Rect::new(0, 0, 600, 60)];
        let pane = layer_pane(&dock, (660, 1020), FULL, CORNER, Anchor::BOTTOM).unwrap();
        let [tl, tr, br, bl] = radii(&pane);
        assert!(tl > 0.0 && tr > 0.0 && br == 0.0 && bl == 0.0);
    }

    #[test]
    fn a_panel_anchored_to_the_right_edge_rounds_only_its_left_corners() {
        let panel = [Rect::new(0, 0, 428, 465)];
        let pane = layer_pane(&panel, (1492, 569), FULL, CORNER, Anchor::RIGHT).unwrap();
        let [tl, tr, br, bl] = radii(&pane);
        assert!(tl > 0.0 && tr == 0.0 && br == 0.0 && bl > 0.0);
    }

    #[test]
    fn a_full_output_surfaces_panel_flush_with_the_right_edge_rounds_every_corner() {
        let panel = [Rect::new(1492, 569, 428, 465)];
        let pane = layer_pane(&panel, (0, 0), FULL, CORNER, Anchor::all()).unwrap();
        assert!(radii(&pane).iter().all(|&r| r > 0.0), "{:?}", radii(&pane));
    }

    #[test]
    fn a_full_output_surfaces_region_over_the_whole_output_stays_square() {
        let pane = layer_pane(&[FULL], (0, 0), FULL, CORNER, Anchor::all()).unwrap();
        assert_eq!(radii(&pane), [0.0; 4]);
    }

    #[test]
    fn a_full_output_surfaces_band_across_the_top_rounds_only_its_bottom_corners() {
        let band = [Rect::new(0, 0, 1920, 200)];
        let pane = layer_pane(&band, (0, 0), FULL, CORNER, Anchor::all()).unwrap();
        let [tl, tr, br, bl] = radii(&pane);
        assert!(tl == 0.0 && tr == 0.0 && br > 0.0 && bl > 0.0);
    }

    #[test]
    fn a_surface_off_the_edge_it_is_anchored_to_rounds_every_corner() {
        let panel = [Rect::new(0, 0, 428, 465)];
        let pane = layer_pane(&panel, (1480, 569), FULL, CORNER, Anchor::RIGHT).unwrap();
        assert!(radii(&pane).iter().all(|&r| r > 0.0), "{:?}", radii(&pane));
    }

    #[test]
    fn an_empty_region_has_no_pane() {
        let none = Anchor::empty();
        assert_eq!(layer_pane(&[], (0, 0), FULL, CORNER, none), None);
        assert_eq!(
            layer_pane(&[Rect::new(5, 5, 0, 10)], (0, 0), FULL, CORNER, none),
            None
        );
    }

    #[test]
    fn a_layer_surface_holds_glass_only_on_its_output() {
        assert_eq!(
            layer_area((32767, 32767), (-100, 0), FULL),
            Rect::new(100, 0, 1920, 1080)
        );
        let second = Rect::new(1920, 0, 1280, 1024);
        assert_eq!(
            layer_area((1280, 1024), (1920, 0), second),
            Rect::new(0, 0, 1280, 1024)
        );
    }

    #[test]
    fn an_unchanged_region_keeps_its_ops_and_rects() {
        let ops = [(RectangleKind::Add, r(0, 0, 100, 50))];
        let mut cache = BlurOps::default();
        cache.update(&ops);
        let kept = (cache.ops.as_ptr(), cache.rects.as_ptr());
        cache.update(&ops);
        assert_eq!((cache.ops.as_ptr(), cache.rects.as_ptr()), kept);
        cache.update(&[(RectangleKind::Subtract, r(0, 0, 100, 50))]);
        assert!(cache.rects.is_empty(), "a changed op list is redone");
    }
}
