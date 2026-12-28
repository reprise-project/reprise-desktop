//! Node extents, the node at a point, and which outputs a node is on.

use std::cell::Cell;

use smithay::{
    backend::renderer::Renderer,
    output::{Mode, Output, Scale},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Physical, Point, Rectangle, Size},
    wayland::compositor::get_parent,
};

use crate::{
    Scene, View,
    cover::Covered,
    grid::{near, surface_pixels, surface_under, tree_box},
    node::{Content, Input, Node, NodeId},
    scene::meet,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub node: NodeId,
    /// From `origin`, logical. Past the surface's size on the pixels its layout box adds.
    pub local: Point<f64, Logical>,
    /// The leaf's top-left, layout; for a surface tree, the device origin of the (sub)surface hit
    /// (see `grid`), where a client's surface-local points start.
    pub origin: Point<f64, Logical>,
    /// The (sub)surface whose input region took the point.
    pub surface: Option<WlSurface>,
    /// The point, layout; for a leaf other than a surface tree, moved into the leaf's box where
    /// the device pixel under it reaches past that box.
    pub at: Point<f64, Logical>,
}

/// 0x0 for a parked head that was never driven.
pub fn mode(output: &Output) -> Mode {
    output.current_mode().unwrap_or(Mode { size: (0, 0).into(), refresh: 0 })
}

/// In physical pixels, turned as the output is laid out.
pub fn shown_size(output: &Output) -> Size<i32, Physical> {
    output.current_transform().transform_size(mode(output).size)
}

/// In layout, at its own scale, also while it copies another output.
pub fn own_size(output: &Output) -> Size<i32, Logical> {
    let scale = output.current_scale().fractional_scale();
    shown_size(output).to_f64().to_logical(scale).to_i32_round()
}

/// In layout, or the box it copies ([`set_copied`]).
pub fn output_rect(output: &Output) -> Rectangle<i32, Logical> {
    copied(output).unwrap_or_else(|| Rectangle::new(output.current_location(), own_size(output)))
}

fn clamp_into(p: Point<f64, Logical>, r: Rectangle<i32, Logical>) -> Point<f64, Logical> {
    let end = |a: i32, len: i32| f64::from(a) + f64::from(len) - 1e-3;
    Point::from((
        p.x.clamp(f64::from(r.loc.x), end(r.loc.x, r.size.w)),
        p.y.clamp(f64::from(r.loc.y), end(r.loc.y, r.size.h)),
    ))
}

/// Whether `r` may take a device pixel of the layout cell `cell`: rounding carries it less than a
/// cell past its edges at any scale of 1 or more.
fn reaches(r: Rectangle<i32, Logical>, cell: Point<i32, Logical>) -> bool {
    let within = |cell: i32, from: i32, len: i32| (from - 1..=from + len).contains(&cell);
    within(cell.x, r.loc.x, r.size.w) && within(cell.y, r.loc.y, r.size.h)
}

struct Copied(Cell<Option<Rectangle<i32, Logical>>>);

fn copied_cell(output: &Output) -> &Copied {
    output.user_data().get_or_insert(|| Copied(Cell::new(None)))
}

/// Another output's box, which it shows in place of its own.
pub fn copied(output: &Output) -> Option<Rectangle<i32, Logical>> {
    copied_cell(output).0.get()
}

/// `None` stops the copy.
pub fn set_copied(output: &Output, area: Option<Rectangle<i32, Logical>>) {
    copied_cell(output).0.set(area);
}

impl<R: Renderer, D> Scene<R, D> {
    /// In layout, as `pos` is. Trees have none.
    pub(crate) fn leaf_rect(
        n: &Node<R, D>,
        pos: Point<i32, Logical>,
    ) -> Option<Rectangle<i32, Logical>> {
        let r = match &n.content {
            Content::Tree(_) => return None,
            Content::Rect(r) => Rectangle::new(pos, r.size),
            Content::Buffer(b) => Rectangle::new(pos, b.size()),
            Content::Surface(s) => tree_box(&s.surface, pos),
            Content::Custom(c) => Rectangle::new(pos, c.size()),
        };
        (!r.is_empty()).then_some(r)
    }

    /// The device pixels its element covers; not for surface trees.
    fn leaf_pixels(
        n: &Node<R, D>,
        pos: Point<i32, Logical>,
        view: &View,
    ) -> Option<Rectangle<i32, Physical>> {
        let r = match &n.content {
            Content::Rect(r) => {
                Rectangle::new(view.snap(pos), r.size.to_physical_precise_round(view.scale))
            }
            _ => view.pixels(Self::leaf_rect(n, pos)?),
        };
        (!r.is_empty()).then_some(r)
    }

    /// Cut to [`Scene::set_kept_on`] outputs. `None` when `node` shows nothing or is hidden.
    pub fn extents(&self, node: impl Into<NodeId>) -> Option<Rectangle<i32, Logical>> {
        let node = node.into();
        let (pos, visible) = self.coords(node)?;
        if !visible {
            return None;
        }
        let mut out: Option<Rectangle<i32, Logical>> = None;
        let kept = self.kept_above(node);
        self.extents_under(node, pos - self.node(node)?.position, kept, &mut out);
        out
    }

    /// Each shown client surface under `node` with an output it entered. Its extents come from
    /// client state that can go (a null buffer) before the scene hears of it; these are the scene's
    /// own.
    pub(crate) fn entered(&self, node: NodeId) -> Vec<(NodeId, Output)> {
        let mut out = Vec::new();
        if self.coords(node).is_some_and(|(_, visible)| visible) {
            self.entered_under(node, &mut out);
        }
        out
    }

    fn entered_under(&self, id: NodeId, out: &mut Vec<(NodeId, Output)>) {
        let Some(n) = self.node(id).filter(|n| n.enabled) else {
            return;
        };
        match &n.content {
            Content::Tree(children) => {
                for c in children {
                    self.entered_under(*c, out);
                }
            }
            Content::Surface(s) => {
                out.extend(s.entered.iter().filter_map(|w| w.upgrade()).map(|o| (id, o)));
            }
            _ => {}
        }
    }

    fn extents_under(
        &self,
        id: NodeId,
        origin: Point<i32, Logical>,
        kept: Option<Rectangle<i32, Logical>>,
        out: &mut Option<Rectangle<i32, Logical>>,
    ) {
        let Some(n) = self.node(id).filter(|n| n.enabled) else {
            return;
        };
        let pos = origin + n.position;
        if let Content::Tree(children) = &n.content {
            let kept = n.kept_rect().map_or(kept, |k| Some(meet(kept, k)));
            for c in children {
                self.extents_under(*c, pos, kept, out);
            }
        } else if let Some(r) =
            Self::leaf_rect(n, pos).and_then(|r| kept.map_or(Some(r), |k| r.intersection(k)))
        {
            *out = Some(out.map_or(r, |o| o.merge(r)));
        }
    }

    /// The topmost leaf at or under `from` that takes the pointer at `point` (layout). A surface
    /// tree takes it where a surface draws the device pixel under it and its input region holds
    /// that pixel. `from`'s ancestors are not checked for enabled; their clips apply.
    pub fn node_at(&self, from: impl Into<NodeId>, point: Point<f64, Logical>) -> Option<Hit> {
        let from = from.into();
        let grid = self.grid_at(point);
        if (self.clip_above(from)).is_some_and(|c| !grid.pixels(c).contains(grid.pixel(point))) {
            return None;
        }
        self.at(from, self.origin_of(from), point, &grid)
    }

    fn at(
        &self,
        id: NodeId,
        origin: Point<i32, Logical>,
        point: Point<f64, Logical>,
        grid: &View,
    ) -> Option<Hit> {
        let cell = Rectangle::new(point.to_i32_floor(), (1, 1).into());
        let n = self.node(id).filter(|n| n.enabled && !n.hidden_over(cell))?;
        let pos = origin + n.position;
        let local = point - pos.to_f64();
        match &n.content {
            Content::Tree(_) if matches!(n.input, Input::Passthrough) => None,
            Content::Tree(_)
                if n.clip.is_some_and(|c| {
                    let c = Rectangle::new(pos + c.loc, c.size);
                    !reaches(c, cell.loc) || !grid.pixels(c).contains(grid.pixel(point))
                }) =>
            {
                None
            }
            Content::Tree(_)
                if n.kept_rect().is_some_and(|k| !k.contains(point.to_i32_floor())) =>
            {
                None
            }
            Content::Tree(children) => {
                (children.iter().rev()).find_map(|c| self.at(*c, pos, point, grid))
            }
            Content::Surface(s) => {
                // Render culls by the logical box, so a pixel rounding carries onto an output the
                // box misses is not drawn there. Off every output the grid has no area.
                let bounds = Self::leaf_rect(n, pos)?;
                let drawn_here = grid.area.is_empty() || bounds.overlaps(grid.area);
                if !drawn_here || !near(bounds, point, grid.scale) || !n.input.accepts(local) {
                    return None;
                }
                let (surface, origin) = surface_under(&s.surface, pos, point, grid)?;
                Some(Hit {
                    node: id,
                    local: point - origin,
                    origin,
                    surface: Some(surface),
                    at: point,
                })
            }
            _ => {
                let bounds = Self::leaf_rect(n, pos)?;
                if !reaches(bounds, cell.loc)
                    || !Self::leaf_pixels(n, pos, grid)?.contains(grid.pixel(point))
                {
                    return None;
                }
                let at = clamp_into(point, bounds);
                let local = at - pos.to_f64();
                n.input.accepts(local).then_some(Hit {
                    node: id,
                    local,
                    origin: pos.to_f64(),
                    surface: None,
                    at,
                })
            }
        }
    }

    /// In layout, the device pixels `surface` takes on the output under `near`. The top-left is the
    /// point [`Scene::node_at`] counts its local points from.
    pub fn surface_box(
        &self,
        surface: &WlSurface,
        near: Point<f64, Logical>,
    ) -> Option<Rectangle<f64, Logical>> {
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        let (pos, _) = self.coords(self.surface_node(&root)?)?;
        let grid = self.grid_at(near);
        let r = surface_pixels(&root, pos, surface, &grid)?.to_f64();
        Some(Rectangle::new(
            grid.area.loc.to_f64() + r.loc.to_logical(grid.scale),
            r.size.to_logical(grid.scale),
        ))
    }

    /// The view of the first output whose box holds `point`, else the layout at scale 1.
    pub(crate) fn grid_at(&self, point: Point<f64, Logical>) -> View {
        let cell = point.to_i32_floor();
        (self.outputs.iter())
            .map(View::of)
            .find(|v| v.area.contains(cell))
            .unwrap_or(View::new(Rectangle::default(), 1.0))
    }

    /// The order of adding breaks ties for [`Scene::primary_output`]. Position, mode, scale and
    /// transform are read when needed.
    pub fn add_output(&mut self, output: &Output) {
        if !self.outputs.contains(output) {
            self.outputs.push(output.clone());
        }
    }

    pub fn remove_output(&mut self, output: &Output) {
        self.outputs.retain(|o| o != output);
        self.cover.get_mut().retain(|m| m.output != *output);
        crate::surface::leave_output(self, output);
    }

    pub fn outputs(&self) -> &[Output] {
        &self.outputs
    }

    /// The outputs its extents overlap, less those it is hidden in ([`Scene::set_hidden_in`]).
    pub fn outputs_of(&self, node: impl Into<NodeId>) -> Vec<Output> {
        let node = node.into();
        let Some(e) = self.extents(node) else {
            return Vec::new();
        };
        self.outputs
            .iter()
            .filter(|o| output_rect(o).overlaps(e))
            .filter(|o| !self.hidden_on(node, o))
            .cloned()
            .collect()
    }

    pub(crate) fn hidden_on(&self, node: NodeId, output: &Output) -> bool {
        let area = output_rect(output);
        let mut at = Some(node);
        while let Some(n) = at.and_then(|id| self.node(id)) {
            if n.hidden_over(area) {
                return true;
            }
            at = n.parent.map(|p| p.0);
        }
        false
    }

    /// Returns the outputs `node` overlapped before or overlaps after.
    pub fn move_on_outputs(&mut self, node: impl Into<NodeId>, x: i32, y: i32) -> Vec<Output> {
        let node = node.into();
        let mut out = self.outputs_of(node);
        self.set_position(node, x, y);
        for o in self.outputs_of(node) {
            if !out.contains(&o) {
                out.push(o);
            }
        }
        out
    }

    /// The one showing the largest part of `node`, ties to the first added.
    pub fn primary_output(&self, node: impl Into<NodeId>) -> Option<Output> {
        let node = node.into();
        self.primary_in(node, self.extents(node)?, &self.covered())
    }

    /// By the largest part of `e` (layout), ties to the first added, less the outputs `node` is
    /// hidden or `covered` on.
    pub(crate) fn primary_in(
        &self,
        node: NodeId,
        e: Rectangle<i32, Logical>,
        covered: &Covered<R, D>,
    ) -> Option<Output> {
        let mut best: Option<(i64, &Output)> = None;
        for o in &self.outputs {
            let Some(i) = output_rect(o).intersection(e) else {
                continue;
            };
            if self.hidden_on(node, o) || covered.on(node, o) {
                continue;
            }
            let area = i.size.w as i64 * i.size.h as i64;
            if best.is_none_or(|(a, _)| area > a) {
                best = Some((area, o));
            }
        }
        best.map(|(_, o)| o.clone())
    }

    /// The highest among the outputs `e` (layout) meets, so a buffer drawn at it is sharp on each.
    /// Covered outputs count, so only moving or resizing `e` changes it.
    pub(crate) fn scale_in(&self, e: Rectangle<i32, Logical>) -> Option<Scale> {
        (self.outputs.iter())
            .filter(|o| output_rect(o).overlaps(e))
            .map(Output::current_scale)
            .max_by(|a, b| a.fractional_scale().total_cmp(&b.fractional_scale()))
    }
}
