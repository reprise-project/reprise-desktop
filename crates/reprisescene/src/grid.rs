//! Client surfaces on an output's pixel grid. Every surface starts on a whole device pixel: a
//! surface tree's root at its layout position in the view, rounded, and a subsurface at its
//! parent's device origin plus its offset times the scale, rounded. Rendering, the hit test and
//! the surface-local point a client is sent all take these origins, so at any scale
//! `floor(local * scale)` is the device pixel the surface drew under the pointer. A root also
//! takes the pixels of its layout box past what it draws (see `taken`); there that value is the
//! column or row just past its buffer.

use std::cell::Cell;

use smithay::{
    backend::allocator::{Buffer, Fourcc, format::get_bpp},
    backend::renderer::{
        ImportAll, Renderer,
        element::{Kind, surface::WaylandSurfaceRenderElement},
        utils::{RendererSurfaceStateUserData, SurfaceView},
    },
    desktop::utils::bbox_from_surface_tree,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Physical, Point, Rectangle, Scale, Size},
    wayland::{
        alpha_modifier::AlphaModifierSurfaceCachedState,
        compositor::{SurfaceAttributes, SurfaceData, TraversalAction, with_surface_tree_downward},
        dmabuf::get_dmabuf,
    },
};

use crate::View;

thread_local! {
    static WALKS: Cell<u64> = const { Cell::new(0) };
}

/// How many times this thread walked a client surface tree.
#[doc(hidden)]
pub fn tree_walks() -> u64 {
    WALKS.get()
}

pub(crate) fn count_walk() {
    WALKS.set(WALKS.get() + 1);
}

/// The logical box of `surface`'s tree, its root at `pos`.
pub(crate) fn tree_box(surface: &WlSurface, pos: Point<i32, Logical>) -> Rectangle<i32, Logical> {
    count_walk();
    bbox_from_surface_tree(surface, pos)
}

/// Visit the mapped surfaces of `surface`'s tree front to back, each with its view and device
/// origin, the root's being `origin`; the walk ends when `visit` returns false.
pub(crate) fn walk_tree(
    surface: &WlSurface,
    origin: Point<i32, Physical>,
    scale: Scale<f64>,
    mut visit: impl FnMut(&WlSurface, &SurfaceData, SurfaceView, Point<i32, Physical>) -> bool,
) {
    count_walk();
    let view_of = |states: &SurfaceData| {
        let data = states.data_map.get::<RendererSurfaceStateUserData>()?;
        data.lock().unwrap().view()
    };
    let place = |view: SurfaceView, parent: Point<i32, Physical>| {
        parent + view.offset.to_f64().to_physical(scale).to_i32_round()
    };
    let done = Cell::new(false);
    with_surface_tree_downward(
        surface,
        origin,
        |_, states, parent| {
            if done.get() {
                return TraversalAction::Break;
            }
            match view_of(states) {
                Some(view) => TraversalAction::DoChildren(place(view, *parent)),
                None => TraversalAction::SkipChildren,
            }
        },
        |surface, states, parent| {
            if !done.get()
                && let Some(view) = view_of(states)
                && !visit(surface, states, view, place(view, *parent))
            {
                done.set(true);
            }
        },
        |_, _, _| !done.get(),
    );
}

/// The elements of `surface`'s tree, front to back, its root's top-left on device pixel `origin`.
/// A `Kind::ScanoutCandidate` stays one only on the surfaces [`scannable`] keeps.
pub fn surface_elements<R>(
    renderer: &mut R,
    surface: &WlSurface,
    origin: Point<i32, Physical>,
    scale: Scale<f64>,
    alpha: f32,
    kind: Kind,
) -> Vec<WaylandSurfaceRenderElement<R>>
where
    R: Renderer + ImportAll,
    R::TextureId: Clone + 'static,
{
    let mut out = Vec::new();
    walk_tree(surface, origin, scale, |surface, states, _, at| {
        let kind = match kind {
            Kind::ScanoutCandidate if !scannable(states) => Kind::Unspecified,
            kind => kind,
        };
        match WaylandSurfaceRenderElement::from_surface(
            renderer,
            surface,
            states,
            at.to_f64(),
            alpha,
            kind,
        ) {
            Ok(Some(e)) => out.push(e),
            Ok(None) => {}
            Err(e) => log::warn!("scene: surface import failed: {e}"),
        }
        true
    });
    out
}

/// Whether a surface may go to an overlay plane: an RGB dma-buf ([`plane_format`]) at full
/// opacity whose opaque region covers it whole, so nothing under it shows through and the plane
/// takes the client's buffer as is.
fn scannable(states: &SurfaceData) -> bool {
    let faded = states
        .cached_state
        .get::<AlphaModifierSurfaceCachedState>()
        .current()
        .multiplier_f32()
        .is_some_and(|m| m < 1.0);
    let Some(data) = states.data_map.get::<RendererSurfaceStateUserData>() else {
        return false;
    };
    let data = data.lock().unwrap();
    let rgb = data
        .buffer()
        .and_then(|b| get_dmabuf(b).ok())
        .is_some_and(|d| plane_format(d.format().code));
    !faded
        && rgb
        && data
            .surface_size()
            .is_some_and(|size| covers(data.opaque_regions(), size))
}

/// Whether a buffer in `code` shows on a plane as the frame draws it: the RGB formats. A YUV
/// buffer is converted with one colour encoding when drawn and another on a plane, so it stays
/// in the frame.
pub fn plane_format(code: Fourcc) -> bool {
    get_bpp(code).is_some() && !matches!(code, Fourcc::Nv12 | Fourcc::Yuv420)
}

/// Whether `regions` (surface-local) cover a surface of `size` whole.
pub(crate) fn covers(
    regions: Option<&[Rectangle<i32, Logical>]>,
    size: Size<i32, Logical>,
) -> bool {
    let full = Rectangle::from_size(size);
    regions.is_some_and(|r| {
        Rectangle::subtract_rects_many(std::iter::once(full), r.iter().copied()).is_empty()
    })
}

/// The device pixels `s`, at device `origin`, takes in a tree rooted at layout position `root`:
/// those its element draws, and for the root also those of its layout box, where a frame around
/// it starts. At a fractional scale that box can end one device pixel past the drawn extent.
fn taken(
    root: Option<Point<i32, Logical>>,
    v: SurfaceView,
    origin: Point<i32, Physical>,
    view: &View,
) -> Rectangle<i32, Physical> {
    let drawn = Rectangle::new(
        origin,
        v.dst.to_f64().to_physical(view.scale).to_i32_round(),
    );
    match root {
        Some(root) if !v.dst.is_empty() => drawn.merge(view.pixels(Rectangle::new(root, v.dst))),
        _ => drawn,
    }
}

/// Whether a tree whose logical box is `bounds` may take `point` at `scale`. Its surfaces round to
/// whole device pixels, by up to half a pixel more for each level of subsurfaces, so they can
/// reach past the box; the margin holds 12 levels.
pub(crate) fn near(
    bounds: Rectangle<i32, Logical>,
    point: Point<f64, Logical>,
    scale: Scale<f64>,
) -> bool {
    const MARGIN: f64 = 8.0;
    let (x, y) = (MARGIN / scale.x, MARGIN / scale.y);
    let (from, to) = (bounds.loc.to_f64(), (bounds.loc + bounds.size).to_f64());
    (from.x - x..to.x + x).contains(&point.x) && (from.y - y..to.y + y).contains(&point.y)
}

/// The surface of `surface`'s tree, rooted at layout position `root`, that takes the device
/// pixel under layout point `point` in `view` and whose input region takes it, with that
/// surface's device origin, layout.
pub(crate) fn surface_under(
    surface: &WlSurface,
    root: Point<i32, Logical>,
    point: Point<f64, Logical>,
    view: &View,
) -> Option<(WlSurface, Point<f64, Logical>)> {
    let at = (point - view.area.loc.to_f64()).to_physical(view.scale);
    let pixel = view.pixel(point);
    let mut found = None;
    walk_tree(
        surface,
        view.snap(root),
        view.scale,
        |s, states, v, origin| {
            let own = (s == surface).then_some(root);
            if !taken(own, v, origin, view).contains(pixel) {
                return true;
            }
            // The root's layout box can reach a pixel past what it draws; that pixel tests the
            // input region at the surface's last cell.
            let local = (at - origin.to_f64()).to_logical(view.scale);
            let inside = |p: f64, len: i32| (p.floor() as i32).clamp(0, (len - 1).max(0));
            let cell = Point::from((inside(local.x, v.dst.w), inside(local.y, v.dst.h)));
            let mut attrs = states.cached_state.get::<SurfaceAttributes>();
            let region = attrs.current().input_region.as_ref();
            let takes = region.is_none_or(|r| r.contains(cell));
            if takes {
                let origin = view.area.loc.to_f64() + origin.to_f64().to_logical(view.scale);
                found = Some((s.clone(), origin));
            }
            !takes
        },
    );
    found
}

/// The device pixels `surface`, a surface of the tree whose root `root_surface` stands at layout
/// position `root`, takes in `view`; its origin is the first.
pub(crate) fn surface_pixels(
    root_surface: &WlSurface,
    root: Point<i32, Logical>,
    surface: &WlSurface,
    view: &View,
) -> Option<Rectangle<i32, Physical>> {
    let mut found = None;
    walk_tree(
        root_surface,
        view.snap(root),
        view.scale,
        |s, _, v, origin| {
            if s == surface {
                found = Some(taken((s == root_surface).then_some(root), v, origin, view));
            }
            found.is_none()
        },
    );
    found
}
