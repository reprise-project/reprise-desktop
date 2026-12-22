//! The tree: making nodes, ordering siblings, positions, enable,
//! reparenting, destroying, and each kind's own setters.

use std::{
    cell::{Cell, RefCell},
    sync::atomic::{AtomicU32, Ordering},
};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Color32F, Renderer, Texture,
            element::{
                Id,
                memory::{MemoryBuffer, MemoryRenderBuffer},
                solid::SolidColorBuffer,
                texture::TextureRenderBuffer,
            },
        },
    },
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Buffer as BufferCoords, Logical, Point, Rectangle, Size, Transform},
};

use crate::node::{
    BufferId, BufferNode, Content, CustomId, CustomNode, Input, Node, NodeId, NodeType, Pixels,
    RectId, RectNode, SurfaceId, SurfaceNode, TreeId,
};
use crate::{
    cover::{Memo, Seek, Shows},
    output_rect,
};

/// A canvas copied into a buffer node's pixel memory, on any thread, so that
/// [`Scene::buffer_set_prepared`] shows it without the copy. Clones share the memory.
#[derive(Clone)]
pub struct Prepared(MemoryRenderBuffer, Size<i32, BufferCoords>);

impl Prepared {
    /// `width * height` ARGB8888 premultiplied pixels, as for [`Scene::buffer_set_canvas`].
    pub fn new(pixels: &[u32], width: i32, height: i32) -> Prepared {
        let size = Size::<i32, BufferCoords>::from((width.max(0), height.max(0)));
        let mut mem = MemoryBuffer::new(Fourcc::Argb8888, size);
        for (d, s) in mem.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
            *d = s.to_le_bytes();
        }
        Prepared(
            MemoryRenderBuffer::from_memory(mem, 1, Transform::Normal, None),
            size,
        )
    }

    pub fn size(&self) -> (i32, i32) {
        (self.1.w, self.1.h)
    }
}

static NEXT_SCENE: AtomicU32 = AtomicU32::new(1);

struct Slot<R: Renderer, D> {
    generation: u32,
    node: Option<Node<R, D>>,
}

/// One retained scene: a root tree and everything under it, plus the
/// outputs it is shown on. A compositor holds several (the desktop, a
/// capture scene per window, offscreen pictures); a node belongs to one.
///
/// `R` is the renderer whose textures buffer nodes show and whose elements
/// custom nodes make. `D` is the host's tag type for [`Scene::set_data`].
pub struct Scene<R: Renderer, D = ()> {
    tag: u32,
    slots: Vec<Slot<R, D>>,
    free: Vec<u32>,
    root: TreeId,
    pub(crate) outputs: Vec<Output>,
    changes: u64,
    /// The tree the hoisted nodes draw above and those nodes, bottom
    /// first (`set_hoist`).
    pub(crate) hoist: Option<(NodeId, Vec<NodeId>)>,
    watch: Option<Watch>,
    /// Per output, its last cover walk ([`Scene::covered_on`]).
    pub(crate) cover: RefCell<Vec<Memo>>,
    pub(crate) cover_walks: Cell<u64>,
}

/// The nodes edited or made since [`Scene::watch`] and the outputs that showed them before.
#[derive(Default)]
struct Watch {
    nodes: std::collections::HashSet<NodeId>,
    was: Vec<Output>,
    /// What an output showed while no edited node showed on it: for every node not edited by
    /// then, what it showed before the watch's first edit.
    calm: Vec<Shows>,
}

impl<R: Renderer, D> Default for Scene<R, D> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: Renderer, D> Scene<R, D> {
    pub fn new() -> Self {
        let tag = NEXT_SCENE.fetch_add(1, Ordering::Relaxed);
        let root = NodeId {
            scene: tag,
            index: 0,
            generation: 0,
        };
        Scene {
            tag,
            slots: vec![Slot {
                generation: 0,
                node: Some(Node {
                    parent: None,
                    position: Point::default(),
                    enabled: true,
                    in_backdrop: true,
                    in_pictures: true,
                    opacity: 1.0,
                    clip: None,
                    kept_on: None,
                    hidden_in: None,
                    input: Input::All,
                    data: None,
                    content: Content::Tree(Vec::new()),
                }),
            }],
            free: Vec::new(),
            root: TreeId(root),
            outputs: Vec::new(),
            changes: 0,
            hoist: None,
            watch: None,
            cover: Default::default(),
            cover_walks: Default::default(),
        }
    }

    pub fn root(&self) -> TreeId {
        self.root
    }

    pub(crate) fn node(&self, id: NodeId) -> Option<&Node<R, D>> {
        debug_assert_eq!(id.scene, self.tag, "a node of another scene");
        if id.scene != self.tag {
            return None;
        }
        let slot = self.slots.get(id.index as usize)?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_ref()
    }

    /// How many changes the scene's nodes have had: while it stays the
    /// same, the scene draws as it did. Changes inside a custom node or a
    /// client surface do not count; their owners ask for frames.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    pub(crate) fn node_mut(&mut self, id: NodeId) -> Option<&mut Node<R, D>> {
        self.saw(id);
        self.changes += 1;
        self.node_untracked(id)
    }

    /// Record where edits land until [`Scene::watched`]; false, and the running watch goes on,
    /// if one is already on.
    pub fn watch(&mut self) -> bool {
        if self.watch.is_some() {
            return false;
        }
        self.watch = Some(Watch::default());
        true
    }

    /// End the watch: the outputs whose pixels its edits changed, in [`Scene::outputs`] order.
    /// Those that showed an edited node before the first edit and those showing one now, by the
    /// cover rule of [`Scene::outputs_drawing`]: a node covered before and after changes no
    /// pixel. A sibling reorder counts as an edit of the nodes that moved, not of their parent.
    /// Drawing inside a custom node or a client surface is not an edit.
    pub fn watched(&mut self) -> Vec<Output> {
        let Some(w) = self.watch.take() else {
            return Vec::new();
        };
        if w.nodes.is_empty() {
            return Vec::new();
        }
        let mut nodes = w.nodes;
        // A buffer shown through `buffer_share` changes with its source.
        let buffers = |n: &Node<R, D>| matches!(&n.content, Content::Buffer(_));
        if nodes.iter().any(|&n| self.node(n).is_some_and(buffers)) {
            nodes.extend(
                (self.live())
                    .filter(|(_, n)| matches!(&n.content, Content::Buffer(b) if b.shared.is_some()))
                    .map(|(id, _)| id),
            );
        }
        let rects: Vec<_> = nodes.iter().filter_map(|&n| self.reach(n)).collect();
        let sought = |n: NodeId| nodes.contains(&n);
        (self.outputs.iter())
            .filter(|o| {
                w.was.contains(o)
                    || output_rect(o).is_some_and(|r| rects.iter().any(|e| e.overlaps(r)))
                        && match self.seek_on(o, &sought) {
                            Seek::NoView => false,
                            Seek::Shown => true,
                            Seek::Not(s) => nodes.iter().any(|n| s.shown.contains(n)),
                        }
            })
            .cloned()
            .collect()
    }

    /// `id` is about to be edited: under a watch, keep the outputs that showed it before the
    /// watch's first edit.
    fn saw(&mut self, id: NodeId) {
        let Some(mut w) = self.watch.take() else {
            return;
        };
        if !w.nodes.contains(&id) {
            self.showed(&mut w, id);
            w.nodes.insert(id);
        }
        self.watch = Some(w);
    }

    /// Add to `w.was` the outputs `id`, not yet edited in `w`, showed before `w`'s first edit.
    /// Only those its extents meet can, and those a surface under it entered and is not walked
    /// on (its client dropped its extents) count. Edits since change what shows on an output
    /// only where an edited node shows now or showed then, and such an output counts; else it
    /// shows as it did and is kept in `w.calm`.
    fn showed(&self, w: &mut Watch, id: NodeId) {
        let parent = |n: NodeId| self.node(n)?.parent.map(|p| p.0);
        // An edited tree above it showed wherever it did.
        if std::iter::successors(parent(id), |&a| parent(a)).any(|a| w.nodes.contains(&a)) {
            return;
        }
        let rect = self.reach(id);
        let entered = self.entered(id);
        for o in &self.outputs {
            let on = rect.is_some_and(|e| output_rect(o).is_some_and(|r| r.overlaps(e)));
            let entered_o = entered.iter().filter(|(_, e)| e == o).map(|(s, _)| *s);
            if w.was.contains(o) || !on && entered_o.clone().next().is_none() {
                continue;
            }
            let dropped = |s: &Shows| entered_o.clone().any(|n| !s.walked.contains(&n));
            let showed = match w.calm.iter().find(|s| s.output == *o) {
                Some(s) => s.shown.contains(&id) || dropped(s),
                None => match self.seek_on(o, &|n| n == id || w.nodes.contains(&n)) {
                    Seek::NoView | Seek::Shown => true,
                    Seek::Not(s) => {
                        let edited = (w.nodes.iter()).any(|n| s.shown.contains(n));
                        let showed = edited || s.shown.contains(&id) || dropped(&s);
                        if !edited {
                            w.calm.push(s);
                        }
                        showed
                    }
                },
            };
            if showed {
                w.was.push(o.clone());
            }
        }
    }

    /// `id`'s extents and, when it is or holds the tree hoisted nodes draw in, theirs.
    fn reach(&self, id: NodeId) -> Option<Rectangle<i32, Logical>> {
        let mut out = self.extents(id);
        let parent = |n: NodeId| self.node(n)?.parent.map(|p| p.0);
        if let Some((into, hoisted)) = &self.hoist
            && std::iter::successors(Some(*into), |&a| parent(a)).any(|a| a == id)
        {
            for e in hoisted.iter().filter_map(|&h| self.extents(h)) {
                out = Some(out.map_or(e, |o| o.merge(e)));
            }
        }
        out
    }

    /// `node_mut` for bookkeeping that changes nothing drawn (which
    /// outputs a surface is on): not counted in `changes`.
    pub(crate) fn node_untracked(&mut self, id: NodeId) -> Option<&mut Node<R, D>> {
        debug_assert_eq!(id.scene, self.tag, "a node of another scene");
        if id.scene != self.tag {
            return None;
        }
        let slot = self.slots.get_mut(id.index as usize)?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_mut()
    }

    pub(crate) fn live(&self) -> impl Iterator<Item = (NodeId, &Node<R, D>)> {
        self.slots.iter().enumerate().filter_map(|(i, s)| {
            s.node.as_ref().map(|n| {
                (
                    NodeId {
                        scene: self.tag,
                        index: i as u32,
                        generation: s.generation,
                    },
                    n,
                )
            })
        })
    }

    pub(crate) fn children_of(&self, tree: NodeId) -> &[NodeId] {
        match self.node(tree).map(|n| &n.content) {
            Some(Content::Tree(c)) => c,
            _ => &[],
        }
    }

    /// A tree's children to reorder: counted as a change, but a watch sees the children the
    /// caller moves (`saw`), not the tree.
    fn children_mut(&mut self, tree: NodeId) -> Option<&mut Vec<NodeId>> {
        self.changes += 1;
        match self.node_untracked(tree).map(|n| &mut n.content) {
            Some(Content::Tree(c)) => Some(c),
            _ => None,
        }
    }

    fn insert(&mut self, parent: TreeId, content: Content<R>) -> NodeId {
        let alive = self.node(parent.0).is_some();
        let node = Node {
            parent: alive.then_some(parent),
            position: Point::default(),
            enabled: true,
            in_backdrop: true,
            in_pictures: true,
            opacity: 1.0,
            clip: None,
            kept_on: None,
            hidden_in: None,
            input: Input::All,
            data: None,
            content,
        };
        let id = match self.free.pop() {
            Some(index) => {
                let slot = &mut self.slots[index as usize];
                slot.node = Some(node);
                NodeId {
                    scene: self.tag,
                    index,
                    generation: slot.generation,
                }
            }
            None => {
                self.slots.push(Slot {
                    generation: 0,
                    node: Some(node),
                });
                NodeId {
                    scene: self.tag,
                    index: self.slots.len() as u32 - 1,
                    generation: 0,
                }
            }
        };
        if let Some(c) = self.children_mut(parent.0) {
            c.push(id);
        }
        // A new node showed nowhere before.
        if let Some(w) = self.watch.as_mut() {
            w.nodes.insert(id);
        }
        id
    }

    pub fn tree_create(&mut self, parent: TreeId) -> TreeId {
        TreeId(self.insert(parent, Content::Tree(Vec::new())))
    }

    /// A rectangle of `size`, logical, filled with `color` (premultiplied
    /// RGBA), on top of `parent`'s children.
    pub fn rect_create(
        &mut self,
        parent: TreeId,
        size: impl Into<Size<i32, Logical>>,
        color: [f32; 4],
    ) -> RectId {
        let size = size.into();
        let buffer = SolidColorBuffer::new(size, Color32F::from(color));
        RectId(self.insert(parent, Content::Rect(RectNode { buffer, size })))
    }

    pub fn buffer_create(&mut self, parent: TreeId) -> BufferId {
        BufferId(self.insert(
            parent,
            Content::Buffer(BufferNode {
                pixels: Pixels::None,
                buffer_size: Size::default(),
                source: None,
                dest_size: None,
                opaque: Vec::new(),
                shared: None,
            }),
        ))
    }

    /// A client surface and its subsurfaces, the surface's origin at the
    /// node's position. Popups are separate nodes the host places; an
    /// xdg toplevel's window geometry offset is the host's to apply.
    pub fn surface_create(&mut self, parent: TreeId, surface: WlSurface) -> SurfaceId {
        SurfaceId(self.insert(
            parent,
            Content::Surface(SurfaceNode {
                surface,
                entered: Vec::new(),
            }),
        ))
    }

    pub fn custom_create(&mut self, parent: TreeId, custom: Box<dyn CustomNode<R>>) -> CustomId {
        CustomId(self.insert(parent, Content::Custom(custom)))
    }

    pub fn is_alive(&self, node: impl Into<NodeId>) -> bool {
        self.node(node.into()).is_some()
    }

    pub fn node_type(&self, node: impl Into<NodeId>) -> Option<NodeType> {
        self.node(node.into()).map(|n| n.content.node_type())
    }

    pub fn as_tree(&self, node: NodeId) -> Option<TreeId> {
        (self.node_type(node)? == NodeType::Tree).then_some(TreeId(node))
    }

    pub fn as_custom(&self, node: NodeId) -> Option<CustomId> {
        (self.node_type(node)? == NodeType::Custom).then_some(CustomId(node))
    }

    pub fn parent(&self, node: impl Into<NodeId>) -> Option<TreeId> {
        self.node(node.into())?.parent
    }

    pub fn children(&self, tree: TreeId) -> &[NodeId] {
        self.children_of(tree.0)
    }

    /// Edit `id` with `set` unless `has` says it already is so: setting what a node has is no
    /// edit, here and in every setter that comes through here.
    fn set_if(
        &mut self,
        id: NodeId,
        has: impl Fn(&Node<R, D>) -> bool,
        set: impl FnOnce(&mut Node<R, D>),
    ) {
        if self.node(id).is_some_and(|n| !has(n))
            && let Some(n) = self.node_mut(id)
        {
            set(n);
        }
    }

    pub fn set_position(&mut self, node: impl Into<NodeId>, x: i32, y: i32) {
        let at = Point::from((x, y));
        self.set_if(node.into(), |n| n.position == at, |n| n.position = at);
    }

    pub fn position(&self, node: impl Into<NodeId>) -> Option<Point<i32, Logical>> {
        self.node(node.into()).map(|n| n.position)
    }

    pub fn set_enabled(&mut self, node: impl Into<NodeId>, enabled: bool) {
        self.set_if(
            node.into(),
            |n| n.enabled == enabled,
            |n| n.enabled = enabled,
        );
    }

    pub fn enabled(&self, node: impl Into<NodeId>) -> bool {
        self.node(node.into()).is_some_and(|n| n.enabled)
    }

    /// Draw `node` and everything under it in the backdrop
    /// ([`Scene::backdrop_elements`]) or leave it out: chrome that lies
    /// over glass, and popups, stay out of what glass shows. On by
    /// default.
    pub fn set_in_backdrop(&mut self, node: impl Into<NodeId>, shown: bool) {
        self.set_if(
            node.into(),
            |n| n.in_backdrop == shown,
            |n| n.in_backdrop = shown,
        );
    }

    /// Draw `node` and everything under it in a picture of one subtree
    /// ([`Scene::render_elements_of`]) or leave it out: what only the screen
    /// shows, such as a dimmed window's shade. On by default.
    pub fn set_in_pictures(&mut self, node: impl Into<NodeId>, shown: bool) {
        self.set_if(
            node.into(),
            |n| n.in_pictures == shown,
            |n| n.in_pictures = shown,
        );
    }

    pub fn in_backdrop(&self, node: impl Into<NodeId>) -> bool {
        self.node(node.into()).is_some_and(|n| n.in_backdrop)
    }

    /// Opacity from 0 to 1. A tree's multiplies into every leaf under it,
    /// each drawn on its own (no group opacity).
    pub fn set_opacity(&mut self, node: impl Into<NodeId>, opacity: f32) {
        let opacity = opacity.clamp(0.0, 1.0);
        self.set_if(
            node.into(),
            |n| n.opacity == opacity,
            |n| n.opacity = opacity,
        );
    }

    pub fn opacity(&self, node: impl Into<NodeId>) -> Option<f32> {
        self.node(node.into()).map(|n| n.opacity)
    }

    /// Leave `node`'s subtree out of every view lying wholly inside `area`
    /// (layout), such as one output's, and out of hit tests there; other
    /// views draw it as usual. None shows it everywhere.
    pub fn set_hidden_in(
        &mut self,
        node: impl Into<NodeId>,
        area: Option<Rectangle<i32, Logical>>,
    ) {
        self.set_if(node.into(), |n| n.hidden_in == area, |n| n.hidden_in = area);
    }

    pub fn hidden_in(&self, node: impl Into<NodeId>) -> Option<Rectangle<i32, Logical>> {
        self.node(node.into())?.hidden_in
    }

    /// Draw and hit `tree`'s leaves only inside `clip` (node-local, so it moves with the
    /// tree); None draws them whole. Nested clips intersect.
    pub fn set_clip(&mut self, tree: TreeId, clip: Option<Rectangle<i32, Logical>>) {
        self.set_if(tree.0, |n| n.clip == clip, |n| n.clip = clip);
    }

    pub fn clip(&self, tree: TreeId) -> Option<Rectangle<i32, Logical>> {
        self.node(tree.0)?.clip
    }

    /// Draw and hit `tree`'s leaves only inside `output` as it lies when drawn, so the cut follows
    /// the output's moves and mode changes; None draws them whole. Clips intersect. Unlike
    /// [`Scene::set_clip`], it also cuts [`Scene::extents`] and so the outputs asked.
    pub fn set_kept_on(&mut self, tree: TreeId, output: Option<&Output>) {
        let output = output.map(Output::downgrade);
        let has = output.clone();
        self.set_if(tree.0, |n| n.kept_on == has, |n| n.kept_on = output);
    }

    /// The intersection of the clips of `node`'s ancestors, layout; None when none clips.
    pub(crate) fn clip_above(&self, node: NodeId) -> Option<Rectangle<i32, Logical>> {
        let mut out = None;
        let mut at = self.node(node).and_then(|n| n.parent);
        while let Some(p) = at {
            let Some(n) = self.node(p.0) else {
                break;
            };
            if let Some(c) = n.clip {
                let pos = self.coords(p).map(|(pos, _)| pos).unwrap_or_default();
                out = Some(meet(out, Rectangle::new(pos + c.loc, c.size)));
            }
            if let Some(k) = n.kept_rect() {
                out = Some(meet(out, k));
            }
            at = n.parent;
        }
        out
    }

    /// The intersection of `node`'s ancestors' [`Scene::set_kept_on`] outputs; None when none has one.
    pub(crate) fn kept_above(&self, node: NodeId) -> Option<Rectangle<i32, Logical>> {
        let mut out = None;
        let mut at = self.node(node).and_then(|n| n.parent);
        while let Some(n) = at.and_then(|p| self.node(p.0)) {
            if let Some(k) = n.kept_rect() {
                out = Some(meet(out, k));
            }
            at = n.parent;
        }
        out
    }

    /// Draws nothing, so a watch does not see it.
    /// Counts as a change only when it takes other points.
    pub fn set_input(&mut self, node: impl Into<NodeId>, input: Input) {
        let id = node.into();
        if self.node(id).is_some_and(|n| n.input.same(&input)) {
            return;
        }
        self.changes += 1;
        if let Some(n) = self.node_untracked(id) {
            n.input = input;
        }
    }

    /// Draws nothing, so a watch does not see it.
    pub fn set_data(&mut self, node: impl Into<NodeId>, data: Option<D>) {
        self.changes += 1;
        if let Some(n) = self.node_untracked(node.into()) {
            n.data = data;
        }
    }

    pub fn data(&self, node: impl Into<NodeId>) -> Option<&D> {
        self.node(node.into())?.data.as_ref()
    }

    /// The nearest tag at or above `node`, and the node holding it: how a
    /// hit leaf finds the view that owns it.
    pub fn find_data(&self, node: impl Into<NodeId>) -> Option<(NodeId, &D)> {
        let mut at = Some(node.into());
        while let Some(id) = at {
            let n = self.node(id)?;
            if let Some(d) = &n.data {
                return Some((id, d));
            }
            at = n.parent.map(|p| p.0);
        }
        None
    }

    /// `node`'s position in layout coordinates, and whether it and every
    /// ancestor are enabled. A node cut off from the root counts as hidden.
    pub fn coords(&self, node: impl Into<NodeId>) -> Option<(Point<i32, Logical>, bool)> {
        let mut id = node.into();
        let mut pos = Point::default();
        let mut enabled = true;
        loop {
            let n = self.node(id)?;
            pos += n.position;
            enabled &= n.enabled;
            match n.parent {
                Some(p) => id = p.0,
                None => return Some((pos, enabled && id == self.root.0)),
            }
        }
    }

    pub(crate) fn origin_of(&self, node: NodeId) -> Point<i32, Logical> {
        self.node(node)
            .and_then(|n| n.parent)
            .and_then(|p| self.coords(p))
            .map(|(p, _)| p)
            .unwrap_or_default()
    }

    fn siblings_mut(&mut self, node: NodeId) -> Option<&mut Vec<NodeId>> {
        let parent = self.node(node)?.parent?;
        self.children_mut(parent.0)
    }

    /// Draw `nodes` (bottom first) above every child of `into`, as if they
    /// were its top children; empty `nodes` ends it. Only what
    /// [`Scene::render_elements`] and [`Scene::backdrop_elements`] give
    /// moves: parents, siblings order, positions and flags stay, and
    /// [`Scene::node_at`] and [`Scene::render_elements_of`] see the tree as
    /// it is. A changed hoist counts as a change.
    pub fn set_hoist(&mut self, into: TreeId, nodes: Vec<NodeId>) {
        let hoist = (!nodes.is_empty()).then_some((into.0, nodes));
        if self.hoist != hoist {
            let old = self.hoist.as_ref().map_or(&[][..], |h| &h.1[..]).to_vec();
            let new = hoist.as_ref().map_or(&[][..], |h| &h.1[..]).to_vec();
            for n in old.into_iter().chain(new) {
                self.saw(n);
            }
            self.hoist = hoist;
            self.changes += 1;
        }
    }

    pub fn raise_to_top(&mut self, node: impl Into<NodeId>) {
        let node = node.into();
        let parent = self.node(node).and_then(|n| n.parent);
        if parent.is_some_and(|p| self.children_of(p.0).last() != Some(&node)) {
            self.saw(node);
        }
        if let Some(s) = self.siblings_mut(node) {
            s.retain(|c| *c != node);
            s.push(node);
        }
    }

    pub fn lower_to_bottom(&mut self, node: impl Into<NodeId>) {
        let node = node.into();
        let parent = self.node(node).and_then(|n| n.parent);
        if parent.is_some_and(|p| self.children_of(p.0).first() != Some(&node)) {
            self.saw(node);
        }
        if let Some(s) = self.siblings_mut(node) {
            s.retain(|c| *c != node);
            s.insert(0, node);
        }
    }

    /// Put `node` right above `sibling`. Both must share a parent; else
    /// nothing moves.
    pub fn place_above(&mut self, node: impl Into<NodeId>, sibling: impl Into<NodeId>) {
        self.place(node.into(), sibling.into(), 1);
    }

    /// Put `node` right below `sibling`. Both must share a parent; else
    /// nothing moves.
    pub fn place_below(&mut self, node: impl Into<NodeId>, sibling: impl Into<NodeId>) {
        self.place(node.into(), sibling.into(), 0);
    }

    /// Refill the sibling slots `nodes` hold with `nodes` in the given
    /// order, bottom first; every other sibling keeps its index. All must
    /// share a parent and be distinct; else nothing moves.
    pub fn reorder_in_place(&mut self, nodes: &[NodeId]) {
        let Some(parent) = nodes.first().and_then(|n| self.node(*n)?.parent) else {
            return;
        };
        if nodes
            .iter()
            .any(|n| self.node(*n).and_then(|n| n.parent) != Some(parent))
        {
            return;
        }
        let s = self.children_of(parent.0);
        let slots: Vec<usize> = (0..s.len()).filter(|&i| nodes.contains(&s[i])).collect();
        if slots.len() != nodes.len() {
            return;
        }
        for &n in nodes {
            self.saw(n);
        }
        let Some(s) = self.children_mut(parent.0) else {
            return;
        };
        for (&i, &n) in slots.iter().zip(nodes) {
            s[i] = n;
        }
    }

    fn place(&mut self, node: NodeId, sibling: NodeId, offset: usize) {
        if node == sibling {
            return;
        }
        let (Some(a), Some(b)) = (self.node(node), self.node(sibling)) else {
            return;
        };
        if a.parent.is_none() || a.parent != b.parent {
            return;
        }
        self.saw(node);
        if let Some(s) = self.siblings_mut(node) {
            s.retain(|c| *c != node);
            let at = s.iter().position(|c| *c == sibling).unwrap_or(s.len());
            s.insert(at + offset, node);
        }
    }

    /// Move `node` under `parent`, on top of its children, keeping its
    /// relative position. Moving a tree under itself does nothing.
    pub fn reparent(&mut self, node: impl Into<NodeId>, parent: TreeId) {
        let node = node.into();
        let Some(n) = self.node(node) else {
            return;
        };
        if n.parent == Some(parent) || self.as_tree(parent.0).is_none() {
            return;
        }
        let mut up = Some(parent);
        while let Some(t) = up {
            if t.0 == node {
                return;
            }
            up = self.node(t.0).and_then(|n| n.parent);
        }
        self.saw(node);
        if let Some(s) = self.siblings_mut(node) {
            s.retain(|c| *c != node);
        }
        if let Some(c) = self.children_mut(parent.0) {
            c.push(node);
        }
        if let Some(n) = self.node_mut(node) {
            n.parent = Some(parent);
        }
    }

    /// Remove `node` and everything under it. Surfaces under it leave the
    /// outputs they were on. The root only loses its children.
    pub fn destroy(&mut self, node: impl Into<NodeId>) {
        let node = node.into();
        if self.node(node).is_none() {
            return;
        }
        if node == self.root.0 {
            for c in self.children_of(node).to_vec() {
                self.destroy(c);
            }
            return;
        }
        self.saw(node);
        if let Some(s) = self.siblings_mut(node) {
            s.retain(|c| *c != node);
        }
        self.free_subtree(node);
    }

    fn free_subtree(&mut self, node: NodeId) {
        let slot = &mut self.slots[node.index as usize];
        let Some(n) = slot.node.take() else {
            return;
        };
        slot.generation = slot.generation.wrapping_add(1);
        self.free.push(node.index);
        match n.content {
            Content::Tree(children) => {
                for c in children {
                    self.free_subtree(c);
                }
            }
            Content::Surface(s) => crate::surface::leave_all(&s),
            _ => {}
        }
    }

    /// Setting the size a rect has already is no edit.
    pub fn rect_set_size(&mut self, rect: RectId, size: impl Into<Size<i32, Logical>>) {
        let size = size.into();
        if self.rect_size(rect).is_some_and(|s| s != size)
            && let Some(Content::Rect(r)) = self.node_mut(rect.0).map(|n| &mut n.content)
        {
            r.size = size;
            r.buffer.resize(size);
        }
    }

    /// Setting the colour a rect has already is no edit.
    pub fn rect_set_color(&mut self, rect: RectId, color: [f32; 4]) {
        let color = Color32F::from(color);
        let differs = matches!(self.node(rect.0).map(|n| &n.content),
            Some(Content::Rect(r)) if r.buffer.color() != color);
        if differs && let Some(Content::Rect(r)) = self.node_mut(rect.0).map(|n| &mut n.content) {
            r.buffer.set_color(color);
        }
    }

    pub fn rect_size(&self, rect: RectId) -> Option<Size<i32, Logical>> {
        match self.node(rect.0).map(|n| &n.content) {
            Some(Content::Rect(r)) => Some(r.size),
            _ => None,
        }
    }

    pub fn rect_color(&self, rect: RectId) -> Option<[f32; 4]> {
        match self.node(rect.0).map(|n| &n.content) {
            Some(Content::Rect(r)) => Some(r.buffer.color().components()),
            _ => None,
        }
    }

    fn buffer_mut(&mut self, buffer: BufferId) -> Option<&mut BufferNode<R>> {
        match self.node_mut(buffer.0).map(|n| &mut n.content) {
            Some(Content::Buffer(b)) => Some(b),
            _ => None,
        }
    }

    fn buffer_ref(&self, buffer: BufferId) -> Option<&BufferNode<R>> {
        match self.node(buffer.0).map(|n| &n.content) {
            Some(Content::Buffer(b)) => Some(b),
            _ => None,
        }
    }

    /// Show a canvas: `width * height` ARGB8888 premultiplied pixels, row
    /// by row. The same size as the last canvas keeps the node's element
    /// and damages the box around the pixels that changed; another size
    /// makes a new element. Returns the damaged box, buffer pixels.
    pub fn buffer_set_canvas(
        &mut self,
        buffer: BufferId,
        pixels: &[u32],
        width: i32,
        height: i32,
    ) -> Rectangle<i32, BufferCoords> {
        let whole = Rectangle::from_size((width, height).into());
        self.buffer_set_canvas_within(buffer, pixels, width, height, whole)
    }

    /// `buffer_set_canvas` for a canvas that differs from the one shown only inside `within`
    /// (buffer pixels): only the pixels there are compared and copied.
    pub fn buffer_set_canvas_within(
        &mut self,
        buffer: BufferId,
        pixels: &[u32],
        width: i32,
        height: i32,
        within: Rectangle<i32, BufferCoords>,
    ) -> Rectangle<i32, BufferCoords> {
        let changed = self.buffer_set_canvas_in(buffer, pixels, width, height, &[within]);
        changed.first().copied().unwrap_or_default()
    }

    /// `buffer_set_canvas_within` for a canvas that differs from the one shown only inside the
    /// rects of `within`: each is compared and damaged apart. Returns the boxes damaged.
    pub fn buffer_set_canvas_in(
        &mut self,
        buffer: BufferId,
        pixels: &[u32],
        width: i32,
        height: i32,
        within: &[Rectangle<i32, BufferCoords>],
    ) -> Vec<Rectangle<i32, BufferCoords>> {
        if self.buffer_ref(buffer).is_none() {
            return Vec::new();
        }
        if width <= 0 || height <= 0 || pixels.len() != (width * height) as usize {
            debug_assert!(
                false,
                "a {width}x{height} canvas with {} pixels",
                pixels.len()
            );
            return Vec::new();
        }
        let size = Size::<i32, BufferCoords>::from((width, height));
        let in_place = self.buffer_ref(buffer).is_some_and(|b| {
            matches!(b.pixels, Pixels::Canvas(_)) && b.buffer_size == size && b.shared.is_none()
        });
        if !in_place {
            let Some(b) = self.buffer_mut(buffer) else {
                return Vec::new();
            };
            let p = Prepared::new(pixels, width, height);
            b.pixels = Pixels::Canvas(p.0);
            b.buffer_size = size;
            b.shared = None;
            return vec![Rectangle::from_size(size)];
        }
        self.copy_in_place(buffer, pixels, width, Point::default(), within)
    }

    /// Replace the `width` wide box of pixels at `at` (buffer pixels) in the canvas `buffer` shows
    /// with `pixels`; what reaches past that canvas is left out. Returns the damaged box round the
    /// pixels that changed, empty when none did. `buffer` must have a canvas of its own, and
    /// `pixels` whole rows: else nothing is copied.
    pub fn buffer_patch_canvas(
        &mut self,
        buffer: BufferId,
        at: Point<i32, BufferCoords>,
        pixels: &[u32],
        width: i32,
    ) -> Rectangle<i32, BufferCoords> {
        let own = self
            .buffer_ref(buffer)
            .is_some_and(|b| matches!(b.pixels, Pixels::Canvas(_)) && b.shared.is_none());
        let rows = width > 0 && pixels.len().is_multiple_of(width as usize);
        debug_assert!(
            own && rows,
            "a patch of {} pixels {width} wide",
            pixels.len()
        );
        if !own || !rows {
            return Rectangle::default();
        }
        let height = pixels.len() as i32 / width;
        let within = Rectangle::new(at, (width, height).into());
        let changed = self.copy_in_place(buffer, pixels, width, at, &[within]);
        changed.first().copied().unwrap_or_default()
    }

    /// Copy the pixels that differ inside each of `within` from `pixels` (rows `width` long, the
    /// first at `origin`) into the canvas `buffer` shows, and damage the boxes round them.
    fn copy_in_place(
        &mut self,
        buffer: BufferId,
        pixels: &[u32],
        width: i32,
        origin: Point<i32, BufferCoords>,
        within: &[Rectangle<i32, BufferCoords>],
    ) -> Vec<Rectangle<i32, BufferCoords>> {
        let mut changed = Vec::new();
        if let Some(Content::Buffer(b)) = self.node_untracked(buffer.0).map(|n| &mut n.content)
            && let Pixels::Canvas(m) = &mut b.pixels
        {
            let size = b.buffer_size;
            let mut ctx = m.render();
            let _ = ctx.draw(|mem| {
                let boxes = (within.iter())
                    .filter_map(|r| r.intersection(Rectangle::from_size(size)))
                    .filter_map(|r| {
                        copy_changed(mem, size.w as usize, pixels, width as usize, origin, r)
                    });
                changed = boxes.collect();
                Ok::<_, ()>(changed.clone())
            });
        }
        // The same pixels again are no edit; a change in place keeps the node's rect and what
        // covers what, so a watch may see it after the copy. Outside the source box it shows only
        // through a sharer.
        if !changed.is_empty() {
            self.changes += 1;
            if changed.iter().any(|r| self.buffer_shows(buffer, *r)) || self.any_shared() {
                self.saw(buffer.0);
            }
        }
        changed
    }

    /// Whether any of `rect` (buffer pixels) lies inside `buffer`'s source box.
    fn buffer_shows(&self, buffer: BufferId, rect: Rectangle<i32, BufferCoords>) -> bool {
        (self.buffer_ref(buffer)).is_none_or(|b| b.source.is_none_or(|s| s.overlaps(rect.to_f64())))
    }

    fn any_shared(&self) -> bool {
        (self.live()).any(|(_, n)| matches!(&n.content, Content::Buffer(b) if b.shared.is_some()))
    }

    /// Show a canvas copied by [`Prepared::new`], damaged whole.
    pub fn buffer_set_prepared(&mut self, buffer: BufferId, prepared: Prepared) {
        if let Some(b) = self.buffer_mut(buffer) {
            b.buffer_size = prepared.1;
            b.pixels = Pixels::Canvas(prepared.0);
            b.shared = None;
        }
    }

    /// Show `from`'s pixels in `buffer` without a copy: both draw the one canvas or texture, and
    /// a change `from` makes in place shows in both. Anything set on `buffer` after replaces the
    /// share. Nothing happens when `from` is no buffer.
    pub fn buffer_share(&mut self, buffer: BufferId, from: BufferId)
    where
        R::TextureId: Clone,
    {
        let Some(src) = self.buffer_ref(from) else {
            return;
        };
        let pixels = match &src.pixels {
            Pixels::None => Pixels::None,
            Pixels::Canvas(m) => Pixels::Canvas(m.clone()),
            Pixels::Texture(t) => Pixels::Texture(t.clone()),
        };
        let size = src.buffer_size;
        if let Some(b) = self.buffer_mut(buffer) {
            b.pixels = pixels;
            b.buffer_size = size;
            b.shared = Some(Id::new());
        }
    }

    pub fn buffer_set_texture(&mut self, buffer: BufferId, renderer: &R, texture: R::TextureId) {
        let Some(b) = self.buffer_mut(buffer) else {
            return;
        };
        let size = texture.size();
        match &mut b.pixels {
            Pixels::Texture(t) if b.shared.is_none() => {
                t.update_from_texture(renderer, texture, 1, Transform::Normal, None)
            }
            _ => {
                b.pixels = Pixels::Texture(TextureRenderBuffer::from_texture(
                    renderer,
                    texture,
                    1,
                    Transform::Normal,
                    None,
                ))
            }
        }
        b.buffer_size = size;
        b.shared = None;
    }

    /// Show a texture of the same size as the one shown, damaged only in
    /// `damage`, buffer pixels. Another size, or no texture shown yet, damages it whole.
    pub fn buffer_set_texture_with_damage(
        &mut self,
        buffer: BufferId,
        renderer: &R,
        texture: R::TextureId,
        damage: &[Rectangle<i32, BufferCoords>],
    ) {
        let Some(b) = self.buffer_mut(buffer) else {
            return;
        };
        match &mut b.pixels {
            Pixels::Texture(t) if b.buffer_size == texture.size() && b.shared.is_none() => {
                let mut ctx = t.render();
                let _ = ctx.draw(|tex| {
                    *tex = texture;
                    Ok::<_, ()>(damage.to_vec())
                });
            }
            _ => self.buffer_set_texture(buffer, renderer, texture),
        }
    }

    pub fn buffer_clear(&mut self, buffer: BufferId) {
        if let Some(b) = self.buffer_mut(buffer) {
            b.pixels = Pixels::None;
            b.buffer_size = Size::default();
            b.shared = None;
        }
    }

    pub fn buffer_set_source_box(
        &mut self,
        buffer: BufferId,
        source: Option<Rectangle<f64, BufferCoords>>,
    ) {
        let source = source.filter(|s| s.size.w > 0.0 && s.size.h > 0.0);
        if self.buffer_ref(buffer).is_some_and(|b| b.source != source)
            && let Some(b) = self.buffer_mut(buffer)
        {
            b.source = source;
        }
    }

    /// Setting what a buffer has already is no edit, here and in the two setters around.
    pub fn buffer_set_dest_size(&mut self, buffer: BufferId, size: Option<Size<i32, Logical>>) {
        let size = size.filter(|s| s.w > 0 && s.h > 0);
        if self.buffer_ref(buffer).is_some_and(|b| b.dest_size != size)
            && let Some(b) = self.buffer_mut(buffer)
        {
            b.dest_size = size;
        }
    }

    /// Where the buffer is opaque, node-local, logical. Opaque parts let
    /// the renderer skip what lies beneath.
    pub fn buffer_set_opaque_region(
        &mut self,
        buffer: BufferId,
        region: Vec<Rectangle<i32, Logical>>,
    ) {
        if self.buffer_ref(buffer).is_some_and(|b| b.opaque != region)
            && let Some(b) = self.buffer_mut(buffer)
        {
            b.opaque = region;
        }
    }

    /// Every pixel the buffer ever shows is opaque, at whatever size.
    pub fn buffer_set_opaque(&mut self, buffer: BufferId) {
        let whole = Rectangle::from_size((i32::MAX, i32::MAX).into());
        self.buffer_set_opaque_region(buffer, vec![whole]);
    }

    pub fn buffer_size(&self, buffer: BufferId) -> Option<Size<i32, Logical>> {
        self.buffer_ref(buffer).map(|b| b.size())
    }

    pub fn buffer_has_pixels(&self, buffer: BufferId) -> bool {
        self.buffer_ref(buffer)
            .is_some_and(|b| !matches!(b.pixels, Pixels::None))
    }

    /// The canvas `buffer` shows, as [`Scene::buffer_set_canvas`] took it; None for a texture
    /// or no pixels.
    pub fn buffer_canvas(&self, buffer: BufferId) -> Option<Vec<u32>> {
        let Pixels::Canvas(m) = &self.buffer_ref(buffer)?.pixels else {
            return None;
        };
        let mut pixels = Vec::new();
        let _ = m.clone().render().draw(|mem| {
            let words = mem.as_chunks::<4>().0.iter();
            pixels = words.map(|&b| u32::from_le_bytes(b)).collect();
            Ok::<_, ()>(Vec::new())
        });
        Some(pixels)
    }

    pub fn surface(&self, node: SurfaceId) -> Option<&WlSurface> {
        match self.node(node.0).map(|n| &n.content) {
            Some(Content::Surface(s)) => Some(&s.surface),
            _ => None,
        }
    }

    /// A surface node showing `surface`, if one does; any one of them
    /// when several do.
    pub fn surface_node(&self, surface: &WlSurface) -> Option<SurfaceId> {
        self.live().find_map(|(id, n)| match &n.content {
            Content::Surface(s) if s.surface == *surface => Some(SurfaceId(id)),
            _ => None,
        })
    }

    pub fn custom(&self, node: CustomId) -> Option<&dyn CustomNode<R>> {
        match self.node(node.0).map(|n| &n.content) {
            Some(Content::Custom(c)) => Some(&**c),
            _ => None,
        }
    }
}

impl<R: Renderer, D> Drop for Scene<R, D> {
    fn drop(&mut self) {
        let root = self.root;
        self.destroy(root);
    }
}

/// `clip` narrowed by `r`; an empty result keeps its place so nothing passes it.
pub(crate) fn meet(
    clip: Option<Rectangle<i32, Logical>>,
    r: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    match clip {
        None => r,
        Some(c) => c
            .intersection(r)
            .unwrap_or_else(|| Rectangle::new(c.loc, Size::default())),
    }
}

/// Copies `pixels` (rows `width` long, the first pixel at `origin` in `mem`) over `mem` (rows
/// `mem_width` long), little-endian, writing only the pixels inside `within` that differ; returns
/// the box around them, or nothing when none did. `within` lies inside both.
fn copy_changed(
    mem: &mut [u8],
    mem_width: usize,
    pixels: &[u32],
    width: usize,
    origin: Point<i32, BufferCoords>,
    within: Rectangle<i32, BufferCoords>,
) -> Option<Rectangle<i32, BufferCoords>> {
    let (left, right) = (
        within.loc.x as usize,
        (within.loc.x + within.size.w) as usize,
    );
    let top = within.loc.y as usize;
    let (mut x0, mut x1, mut y0, mut y1) = (mem_width, 0, usize::MAX, 0);
    let from_x = (within.loc.x - origin.x) as usize;
    let from_y = (within.loc.y - origin.y) as usize;
    let rows = mem
        .chunks_exact_mut(mem_width * 4)
        .enumerate()
        .skip(top)
        .zip(pixels.chunks_exact(width).skip(from_y))
        .take(within.size.h as usize);
    for ((y, dst), src) in rows {
        let dst = &mut dst.as_chunks_mut::<4>().0[left..right];
        let src = &src[from_x..from_x + (right - left)];
        let differs = |(d, s): (&[u8; 4], &u32)| u32::from_le_bytes(*d) != *s;
        let Some(first) = dst.iter().zip(src).position(differs) else {
            continue;
        };
        let last = src.len() - dst.iter().zip(src).rev().position(differs).unwrap_or(0);
        for (d, s) in dst[first..last].iter_mut().zip(&src[first..last]) {
            *d = s.to_le_bytes();
        }
        (x0, x1) = (x0.min(left + first), x1.max(left + last));
        (y0, y1) = (y0.min(y), y + 1);
    }
    (y0 != usize::MAX).then(|| {
        Rectangle::new(
            (x0 as i32, y0 as i32).into(),
            ((x1 - x0) as i32, (y1 - y0) as i32).into(),
        )
    })
}
