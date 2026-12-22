//! Which leaves an output draws none of: those lying wholly under opaque leaves above them.

use std::{
    cell::{Cell, OnceCell, Ref},
    collections::HashSet,
};

use smithay::{
    backend::renderer::{Renderer, utils::RendererSurfaceStateUserData},
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle, Size},
    wayland::{
        alpha_modifier::AlphaModifierSurfaceCachedState,
        compositor::{TraversalAction, with_surface_tree_downward},
    },
};

use crate::{
    Scene,
    grid::count_walk,
    node::{Content, Node, NodeId, Pixels},
    render::{Mode, Pass, View},
};

/// What an output shows ([`Scene::shows_of`]).
pub(crate) struct Shows {
    pub(crate) output: Output,
    /// The leaves it draws part of and every tree above one.
    pub(crate) shown: HashSet<NodeId>,
    /// Every leaf on it, covered or not.
    pub(crate) walked: HashSet<NodeId>,
}

/// Per output, the surface nodes it draws only where glass reads them ([`Scene::covered_on`]),
/// each output walked when first asked about.
pub(crate) struct Covered<'s, R: Renderer, D> {
    scene: &'s Scene<R, D>,
    /// The surface whose commit asks ([`Scene::covered_on`]).
    committed: Option<&'s WlSurface>,
    /// By the index of the output in `scene.outputs`.
    nodes: Vec<OnceCell<Vec<ReadAt>>>,
}

/// A surface node under opaque leaves, and the layout rects where glass reads it from there;
/// none when nothing draws it.
pub(crate) type ReadAt = (NodeId, Vec<Rectangle<i32, Logical>>);

impl<R: Renderer, D> Covered<'_, R, D> {
    pub(crate) fn on(&self, node: NodeId, output: &Output) -> bool {
        self.read_at(node, output).is_some_and(<[_]>::is_empty)
    }

    /// Where `output` draws surface node `node` when it lies under opaque leaves: only where glass
    /// reads it. None when the output draws it on the screen or nowhere near.
    pub(crate) fn read_at(
        &self,
        node: NodeId,
        output: &Output,
    ) -> Option<&[Rectangle<i32, Logical>]> {
        let i = self.scene.outputs.iter().position(|o| o == output)?;
        let under = self.nodes[i].get_or_init(|| self.scene.covered_on(output, self.committed));
        under.iter().find(|(n, _)| *n == node).map(|(_, r)| &r[..])
    }
}

impl<R: Renderer, D> Scene<R, D> {
    pub(crate) fn covered(&self) -> Covered<'_, R, D> {
        self.covered_after(None)
    }

    /// [`Scene::covered`] asked by the commit of `committed`.
    pub(crate) fn covered_after<'s>(
        &'s self,
        committed: Option<&'s WlSurface>,
    ) -> Covered<'s, R, D> {
        Covered {
            scene: self,
            committed,
            nodes: self.outputs.iter().map(|_| OnceCell::new()).collect(),
        }
    }

    /// The surface nodes `output` draws only where glass reads them ([`Scene::leaves_on`]),
    /// asked by the commit of `committed`.
    fn covered_on(&self, output: &Output, committed: Option<&WlSurface>) -> Vec<ReadAt> {
        self.cover_of(output, committed)
            .map_or_else(Vec::new, |m| m.nodes.clone())
    }

    /// The custom nodes `output` draws none of: opaque leaves hide them on the screen, and no
    /// custom node it draws reads them ([`CustomNode::reads_beneath`](crate::CustomNode::reads_beneath)).
    pub fn unseen_on(&self, output: &Output) -> Vec<NodeId> {
        self.cover_of(output, None)
            .map_or_else(Vec::new, |m| m.unseen.clone())
    }

    /// `output`'s cover walk: its last one while the nodes, its view and every [`Input`] are as
    /// that walk found them. Every commit asks, so the commit of `committed` compares no other
    /// surface's tree; what changes a tree without a commit waits for the next frame, which
    /// compares all, or calls [`Scene::surface_gone`].
    fn cover_of(&self, output: &Output, committed: Option<&WlSurface>) -> Option<Ref<'_, Memo>> {
        let view = View::of(output)?;
        let scale = view.scale.x;
        let current = (self.cover.borrow().iter())
            .find(|m| m.output == *output)
            .is_some_and(|m| {
                m.view == view
                    && m.changes == self.changes()
                    && self.inputs_hold(&m.inputs, scale, committed)
            });
        if !current {
            self.cover_walks.set(self.cover_walks.get() + 1);
            let (mut nodes, mut unseen) = (Vec::new(), Vec::new());
            if let Leaves::All(leaves) = self.leaves_on(output, None) {
                for l in leaves {
                    match l.read_at {
                        Some(at) if l.surface => nodes.push((l.id, at)),
                        Some(at) if l.custom && at.is_empty() => unseen.push(l.id),
                        _ => {}
                    }
                }
            }
            let m = Memo {
                output: output.clone(),
                view,
                changes: self.changes(),
                inputs: self.inputs(scale),
                nodes,
                unseen,
            };
            let mut memo = self.cover.borrow_mut();
            memo.retain(|m| m.output != *output);
            memo.push(m);
        }
        Ref::filter_map(self.cover.borrow(), |c| {
            c.iter().find(|m| m.output == *output)
        })
        .ok()
    }

    /// How many cover walks the scene has made.
    #[doc(hidden)]
    pub fn cover_walks(&self) -> u64 {
        self.cover_walks.get()
    }

    /// What [`Scene::leaves_on`] reads beyond the nodes for a view at `scale`, of each node it can
    /// reach.
    fn inputs(&self, scale: f64) -> Vec<(NodeId, Input)> {
        (self.live())
            .filter(|(id, _)| self.coords(*id).is_some_and(|(_, visible)| visible))
            .filter_map(|(id, n)| Some((id, Input::of(n, scale)?)))
            .collect()
    }

    /// Whether `inputs`, read at these [`Scene::changes`], are as they were; after a commit of
    /// `committed`, of the surfaces only that one is read.
    fn inputs_hold(
        &self,
        inputs: &[(NodeId, Input)],
        scale: f64,
        committed: Option<&WlSurface>,
    ) -> bool {
        inputs.iter().all(|(id, was)| {
            let Some(n) = self.node(*id) else {
                return false;
            };
            if let (Content::Surface(s), Some(c)) = (&n.content, committed)
                && s.surface != *c
            {
                return true;
            }
            Input::of(n, scale).as_ref() == Some(was)
        })
    }

    /// A surface was destroyed, which no commit tells: the next question about what is covered
    /// walks again.
    pub fn surface_gone(&mut self) {
        self.cover.get_mut().clear();
    }

    /// The outputs where part of `nodes` shows: those [`Scene::outputs_of`] lists, less those on
    /// which every leaf under `nodes` is covered by the rule [`Scene::outputs_showing`] applies
    /// to surfaces.
    pub fn outputs_drawing(&self, nodes: &[NodeId]) -> Vec<Output> {
        let mut out: Vec<Output> = Vec::new();
        for &n in nodes {
            for o in self.outputs_of(n) {
                if !out.contains(&o) {
                    out.push(o);
                }
            }
        }
        out.retain(|o| match self.seek_on(o, &|n| nodes.contains(&n)) {
            Seek::NoView | Seek::Shown => true,
            Seek::Not(s) => nodes.iter().any(|n| s.shown.contains(n)),
        });
        out
    }

    /// Whether `output` shows part of a node `sought` takes, by [`Scene::shows_of`]'s rule. The
    /// walk ends at the first leaf of one that lies outside the opaque leaves above it; when none
    /// does, [`Seek::Not`] holds what the output shows, which may still hold one (glass reads it).
    pub(crate) fn seek_on(&self, output: &Output, sought: &dyn Fn(NodeId) -> bool) -> Seek {
        match self.leaves_on(output, Some(&|id| self.draws_for(id, sought))) {
            Leaves::NoView => Seek::NoView,
            Leaves::Stopped => Seek::Shown,
            Leaves::All(leaves) => Seek::Not(self.shows_of(output, leaves)),
        }
    }

    /// The nodes `output` shows part of: each leaf not covered ([`Scene::leaves_on`]), the trees
    /// above it and, for a hoisted node, the tree it draws in and those above.
    fn shows_of(&self, output: &Output, leaves: Vec<Leaf>) -> Shows {
        let mut s = Shows {
            output: output.clone(),
            shown: HashSet::new(),
            walked: HashSet::new(),
        };
        let parent = |id: NodeId| self.node(id).and_then(|n| n.parent).map(|p| p.0);
        for l in leaves {
            s.walked.insert(l.id);
            if l.read_at.as_ref().is_some_and(Vec::is_empty) {
                continue;
            }
            let mut at = Some(l.id);
            while let Some(id) = at.filter(|&id| s.shown.insert(id)) {
                at = parent(id);
            }
        }
        if let Some((into, hoisted)) = &self.hoist
            && hoisted.iter().any(|h| s.shown.contains(h))
        {
            s.shown
                .extend(std::iter::successors(Some(*into), |&id| parent(id)));
        }
        s
    }

    /// Whether leaf `id` draws as part of a node `of` takes: itself, a tree above it or, for a
    /// hoisted node, the tree it draws in or one above that.
    fn draws_for(&self, id: NodeId, of: &dyn Fn(NodeId) -> bool) -> bool {
        let up = |from| std::iter::successors(Some(from), |&n| self.node(n)?.parent.map(|p| p.0));
        let mut hoisted = false;
        for n in up(id) {
            if of(n) {
                return true;
            }
            hoisted |= self.hoist.as_ref().is_some_and(|(_, h)| h.contains(&n));
        }
        hoisted
            && self
                .hoist
                .as_ref()
                .is_some_and(|(into, _)| up(*into).any(of))
    }

    /// The leaves `output` shows part of, each covered when it lies under opaque leaves drawn
    /// above it at full opacity and outside what every custom node the output draws reads
    /// ([`CustomNode::reads_beneath`](crate::CustomNode::reads_beneath)), or where it reads only
    /// through opaque leaves its backdrop holds over the leaf ([`Veil`]). A custom node that
    /// cannot say reads all of the output beneath it. Ends at the first leaf outside the opaque
    /// leaves above it that `stop` takes.
    fn leaves_on(&self, output: &Output, stop: Option<&dyn Fn(NodeId) -> bool>) -> Leaves {
        let Some(view) = View::of(output) else {
            return Leaves::NoView;
        };
        let stopped = Cell::new(false);
        let inset = rounding_inset(view.scale.x);
        let mut opaque: Vec<Rectangle<i32, Logical>> = Vec::new();
        let mut shown: Vec<Shown> = Vec::new();
        let mut customs: Vec<Custom> = Vec::new();
        let mut veils: Vec<Veil> = Vec::new();
        // The opaque rects meeting the leaf: the others subtract nothing.
        let mut near: Vec<Rectangle<i32, Logical>> = Vec::new();
        let mut order = 0;
        let pass = Pass {
            view: &view,
            mode: Mode::Screen,
            hoist: true,
            stop: Some(&stopped),
        };
        self.walk(
            self.root().node(),
            Point::default(),
            1.0,
            false,
            pass,
            None,
            &mut |id, n, pos, alpha, left_out, clip| {
                let cut = |r: Rectangle<i32, Logical>| clip.map_or(Some(r), |c| r.intersection(c));
                let Some(rect) = (Self::leaf_rect(n, pos))
                    .and_then(|r| r.intersection(view.area))
                    .and_then(cut)
                else {
                    return;
                };
                order += 1;
                near.clear();
                near.extend(opaque.iter().filter(|o| o.overlaps(rect)));
                let under =
                    !near.is_empty() && rect.subtract_rects(near.iter().copied()).is_empty();
                if !under && stop.is_some_and(|f| f(id)) {
                    stopped.set(true);
                    return;
                }
                shown.push(Shown {
                    id,
                    surface: matches!(n.content, Content::Surface(_)),
                    custom: matches!(n.content, Content::Custom(_)),
                    rect,
                    under,
                    order,
                });
                if let Content::Custom(c) = &n.content {
                    customs.push(Custom {
                        shown: rect,
                        hidden: under,
                        order,
                        anchor: self.anchor(id),
                        reads: (c.reads_beneath(view.scale.x)).map(|rs| {
                            (rs.into_iter())
                                .map(|r| Rectangle::new(r.loc + pos, r.size))
                                .collect()
                        }),
                    });
                }
                if under || alpha < 1.0 {
                    return;
                }
                let from = opaque.len();
                for r in opaque_parts(n, pos) {
                    let r = cut(r).and_then(|r| shrink(r, inset, view.area));
                    opaque.extend(r.and_then(|r| r.intersection(view.area)));
                }
                if !left_out && opaque.len() > from {
                    veils.push(Veil {
                        order,
                        anchor: self.anchor(id),
                        rects: opaque[from..].to_vec(),
                    });
                }
            },
        );
        if stopped.get() {
            return Leaves::Stopped;
        }
        let (reads, from) = reads(customs, &veils);
        Leaves::All(
            (shown.into_iter())
                .map(|s| Leaf {
                    id: s.id,
                    surface: s.surface,
                    custom: s.custom,
                    read_at: (s.under && s.order < from).then(|| {
                        (reads.iter())
                            .flat_map(|r| r.seen(s.rect, s.order, &veils))
                            .collect()
                    }),
                })
                .collect(),
        )
    }

    /// The child of a child of the root that `id` lies in, as glass finds the window it backs;
    /// None for the root's own children.
    fn anchor(&self, id: NodeId) -> Option<NodeId> {
        let root = self.root().node();
        let mut id = id;
        loop {
            let parent = self.node(id)?.parent?.0;
            if self.node(parent)?.parent.map(|p| p.0) == Some(root) {
                return Some(id);
            }
            id = parent;
        }
    }
}

/// One output's last cover walk and what it read.
pub(crate) struct Memo {
    pub(crate) output: Output,
    view: View,
    changes: u64,
    inputs: Vec<(NodeId, Input)>,
    /// [`Scene::covered_on`].
    nodes: Vec<ReadAt>,
    /// [`Scene::unseen_on`].
    unseen: Vec<NodeId>,
}

/// What a cover walk reads that [`Scene::changes`] does not count: a client surface tree's box
/// and opaque parts from its origin, and a custom node's size and what it reads beneath.
#[derive(PartialEq)]
enum Input {
    Surface(Rectangle<i32, Logical>, Vec<Rectangle<i32, Logical>>),
    Custom(Size<i32, Logical>, Option<Vec<Rectangle<i32, Logical>>>),
}

impl Input {
    /// `n`'s, for a view at `scale`; None for a node [`Scene::changes`] counts whole.
    fn of<R: Renderer, D>(n: &Node<R, D>, scale: f64) -> Option<Input> {
        match &n.content {
            Content::Surface(s) => {
                let (bounds, opaque) = surface_shape(&s.surface, Point::default());
                Some(Input::Surface(bounds, opaque))
            }
            Content::Custom(c) => Some(Input::Custom(c.size(), c.reads_beneath(scale))),
            _ => None,
        }
    }
}

/// What [`Scene::leaves_on`] walked.
enum Leaves {
    NoView,
    /// A leaf its `stop` took.
    Stopped,
    All(Vec<Leaf>),
}

/// What [`Scene::seek_on`] found.
pub(crate) enum Seek {
    NoView,
    Shown,
    Not(Shows),
}

/// A leaf in walk order (front first) and the part of it on the output.
struct Shown {
    id: NodeId,
    surface: bool,
    custom: bool,
    rect: Rectangle<i32, Logical>,
    /// Wholly under opaque leaves above it.
    under: bool,
    order: usize,
}

/// A leaf an output shows part of ([`Scene::leaves_on`]).
struct Leaf {
    id: NodeId,
    surface: bool,
    custom: bool,
    /// Under opaque leaves, where glass reads it: drawn by none of the output's pixels when empty.
    /// None when it shows on the screen or a custom node reads everything beneath it.
    read_at: Option<Vec<Rectangle<i32, Logical>>>,
}

/// A custom node the output shows part of, in walk order (front first).
struct Custom {
    shown: Rectangle<i32, Logical>,
    /// Wholly under opaque leaves on the screen.
    hidden: bool,
    order: usize,
    anchor: Option<NodeId>,
    /// Layout; None for anywhere beneath.
    reads: Option<Vec<Rectangle<i32, Logical>>>,
}

/// A part a custom node reads beneath it.
struct Read {
    rect: Rectangle<i32, Logical>,
    order: usize,
    anchor: Option<NodeId>,
}

/// The opaque parts of a leaf drawn at full opacity and in the output's backdrop (not left out of
/// it), in walk order: they hide what lies under them from glass reading through them.
struct Veil {
    order: usize,
    anchor: Option<NodeId>,
    rects: Vec<Rectangle<i32, Logical>>,
}

impl Read {
    /// Whether this read reaches part of the leaf at `rect` and `order` ([`Read::seen`]).
    fn sees(&self, rect: Rectangle<i32, Logical>, order: usize, veils: &[Veil]) -> bool {
        !self.seen(rect, order, veils).is_empty()
    }

    /// The parts of the leaf at `rect` and `order` this read reaches past the veils every backdrop
    /// the glass may draw from holds: those below the glass and outside its anchor, or above both.
    fn seen(
        &self,
        rect: Rectangle<i32, Logical>,
        order: usize,
        veils: &[Veil],
    ) -> Vec<Rectangle<i32, Logical>> {
        let Some(part) = self.rect.intersection(rect) else {
            return Vec::new();
        };
        let hiding = (veils.iter())
            .take_while(|v| v.order < order)
            .filter(|v| order < self.order || v.order > self.order)
            .filter(|v| self.anchor.is_none() || v.anchor != self.anchor)
            .flat_map(|v| v.rects.iter().copied())
            .filter(|r| r.overlaps(part));
        part.subtract_rects(hiding)
    }
}

/// What the custom nodes drawn read: the rectangles glass reads, and the walk order past which
/// everything is read. Glass reads a backdrop that can hold nodes stacked above it and leave
/// opaque chrome out, so its reads count at any depth unless `veils` hide the leaf; glass hidden
/// on the screen still draws into the backdrop of glass reading it.
fn reads(mut customs: Vec<Custom>, veils: &[Veil]) -> (Vec<Read>, usize) {
    let mut reads: Vec<Read> = Vec::new();
    let mut from = usize::MAX;
    while let Some(i) = (customs.iter())
        .position(|c| !c.hidden || reads.iter().any(|r| r.sees(c.shown, c.order, veils)))
    {
        let c = customs.swap_remove(i);
        match c.reads {
            Some(rs) => reads.extend(rs.into_iter().map(|rect| Read {
                rect,
                order: c.order,
                anchor: c.anchor,
            })),
            None => from = from.min(c.order),
        }
    }
    (reads, from)
}

/// The layout rectangles leaf `n` at `pos` draws opaque at full opacity, as its elements report
/// them; none for a custom node or a buffer with no opaque region set.
fn opaque_parts<R: Renderer, D>(
    n: &Node<R, D>,
    pos: Point<i32, Logical>,
) -> Vec<Rectangle<i32, Logical>> {
    match &n.content {
        Content::Rect(r) if r.buffer.color().is_opaque() => vec![Rectangle::new(pos, r.size)],
        Content::Buffer(b) if !matches!(b.pixels, Pixels::None) => (b.opaque.iter())
            .filter_map(|r| r.intersection(Rectangle::from_size(b.size())))
            .map(|r| Rectangle::new(r.loc + pos, r.size))
            .collect(),
        Content::Surface(s) => surface_shape(&s.surface, pos).1,
        _ => Vec::new(),
    }
}

/// The box ([`tree_box`](crate::grid::tree_box)) and the opaque regions of `surface` and its mapped
/// subsurfaces, the surface's origin at `pos`. As in Smithay's surface element, a surface its alpha
/// modifier fades below 1 has none of its own.
fn surface_shape(
    surface: &WlSurface,
    pos: Point<i32, Logical>,
) -> (Rectangle<i32, Logical>, Vec<Rectangle<i32, Logical>>) {
    count_walk();
    let mut bounds = Rectangle::new(pos, Size::default());
    let mut out = Vec::new();
    with_surface_tree_downward(
        surface,
        pos,
        |_, states, loc: &Point<i32, Logical>| {
            let Some(data) = states.data_map.get::<RendererSurfaceStateUserData>() else {
                return TraversalAction::SkipChildren;
            };
            let data = data.lock().unwrap();
            let Some(view) = data.view() else {
                return TraversalAction::SkipChildren;
            };
            let loc = *loc + view.offset;
            bounds = bounds.merge(Rectangle::new(loc, view.dst));
            let faded = (states.cached_state.get::<AlphaModifierSurfaceCachedState>())
                .current()
                .multiplier_f32()
                .is_some_and(|m| m < 1.0);
            if !faded {
                let regions = data.opaque_regions().unwrap_or_default();
                out.extend(regions.iter().map(|r| Rectangle::new(r.loc + loc, r.size)));
            }
            TraversalAction::DoChildren(loc)
        },
        |_, _, _| {},
        |_, _, _| true,
    );
    (bounds, out)
}

/// How far, logical, an opaque edge inside the view moves in at `scale`: elements round their
/// edges to whole physical pixels, which at a fractional scale can move them by one.
fn rounding_inset(scale: f64) -> i32 {
    if scale.fract() == 0.0 {
        0
    } else {
        (1.0 / scale).ceil() as i32
    }
}

/// `r` with each edge inside `area` moved `inset` in; None when nothing is left.
fn shrink(
    r: Rectangle<i32, Logical>,
    inset: i32,
    area: Rectangle<i32, Logical>,
) -> Option<Rectangle<i32, Logical>> {
    let (a0, a1) = (area.loc, area.loc + area.size.to_point());
    let (mut p0, mut p1) = (r.loc, r.loc + r.size.to_point());
    if p0.x > a0.x {
        p0.x += inset;
    }
    if p0.y > a0.y {
        p0.y += inset;
    }
    if p1.x < a1.x {
        p1.x -= inset;
    }
    if p1.y < a1.y {
        p1.y -= inset;
    }
    (p1.x > p0.x && p1.y > p0.y).then(|| Rectangle::from_extremities(p0, p1))
}
