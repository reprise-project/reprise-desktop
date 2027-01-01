//! A scene as Smithay render elements for one view: an output, or any
//! layout rectangle at a scale for an offscreen picture.

use std::cell::Cell;

use smithay::{
    backend::renderer::{
        ImportAll, ImportMem, Renderer, Texture,
        element::{
            Element, Id, Kind, RenderElement, UnderlyingStorage,
            memory::MemoryRenderBufferRenderElement, solid::SolidColorRenderElement,
            surface::WaylandSurfaceRenderElement, texture::TextureRenderElement,
            utils::CropRenderElement,
        },
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    output::Output,
    utils::{
        Buffer as BufferCoords, Logical, Physical, Point, Rectangle, Scale, Size, Transform,
        user_data::UserDataMap,
    },
};

use crate::{
    Scene,
    grid::surface_elements,
    node::{BufferNode, Content, CustomElement, NodeId, Pixels},
    query::output_rect,
    scene::meet,
};

/// An output's view is its layout box at its scale; an offscreen picture picks its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub area: Rectangle<i32, Logical>,
    pub scale: Scale<f64>,
    /// A screen render offers its opaque dma-buf surfaces to the display's overlay planes.
    pub scanout: bool,
}

impl View {
    pub fn new(area: Rectangle<i32, Logical>, scale: impl Into<Scale<f64>>) -> Self {
        View { area, scale: scale.into(), scanout: false }
    }

    pub fn of(output: &Output) -> View {
        View::new(output_rect(output), output.current_scale().fractional_scale())
    }

    /// `pos`, layout, as physical pixels from the view's top-left.
    pub fn to_physical(&self, pos: Point<i32, Logical>) -> Point<f64, Physical> {
        (pos - self.area.loc).to_f64().to_physical(self.scale)
    }

    /// The whole device pixel a leaf at `pos`, layout, starts on.
    pub fn snap(&self, pos: Point<i32, Logical>) -> Point<i32, Physical> {
        self.to_physical(pos).to_i32_round()
    }

    pub fn pixels(&self, r: Rectangle<i32, Logical>) -> Rectangle<i32, Physical> {
        Rectangle::from_extremities(self.snap(r.loc), self.snap(r.loc + r.size.to_point()))
    }

    pub fn pixel(&self, point: Point<f64, Logical>) -> Point<i32, Physical> {
        (point - self.area.loc.to_f64()).to_physical(self.scale).to_i32_floor()
    }
}

/// What the screen alone shows right over the first of `over`'s leaves that draws; no capture has it.
pub struct Mark {
    pub over: Vec<NodeId>,
    pub strips: Vec<SolidColorRenderElement>,
}

#[derive(Clone, Copy)]
pub(crate) struct Pass<'a> {
    pub(crate) view: &'a View,
    /// Skips leaves outside it (layout).
    pub(crate) within: Option<Rectangle<i32, Logical>>,
    pub(crate) mode: Mode<'a>,
    pub(crate) hoist: bool,
    /// Set by the visitor to end the walk early.
    pub(crate) stop: Option<&'a Cell<bool>>,
}

#[derive(Clone, Copy)]
pub(crate) enum Mode<'a> {
    Screen,
    /// A picture of one subtree, without the subtrees [`Scene::set_in_pictures`] left out.
    Picture,
    /// What glass shows through: no subtree left out of the backdrop
    /// and no custom node but those [`CustomNode::in_backdrop`] keeps.
    Backdrop,
    /// What the screen draws under `anchor`'s subtree, including the subtrees left out of the
    /// backdrop and the custom nodes [`crate::CustomNode::in_backdrop_below`] keeps. `passed` turns
    /// true once the walk is past the anchor.
    Below {
        anchor: NodeId,
        passed: &'a Cell<bool>,
    },
}

impl Mode<'_> {
    pub(crate) fn offers_planes(&self, view: &View) -> bool {
        view.scanout && matches!(self, Mode::Screen)
    }
}

pub(crate) fn surface_kind(offered: bool, alpha: f32) -> Kind {
    match offered && alpha == 1.0 {
        true => Kind::ScanoutCandidate,
        false => Kind::Unspecified,
    }
}

impl Mode<'_> {
    fn backdrop(self) -> bool {
        matches!(self, Mode::Backdrop)
    }

    fn picture(self) -> bool {
        matches!(self, Mode::Picture)
    }

    fn opacity<R: Renderer, D>(self, n: &crate::node::Node<R, D>) -> f32 {
        match self {
            Mode::Backdrop | Mode::Below { .. } if n.whole_under_glass => 1.0,
            _ => n.opacity,
        }
    }
}

/// A leaf a walk reached: its id and node, its layout position and opacity, whether it lies in
/// a subtree left out of the backdrop, and its ancestors' clip (layout).
type Visit<'v, R, D> =
    dyn FnMut(NodeId, &crate::node::Node<R, D>, Point<i32, Logical>, f32, bool, Clip) + 'v;

type Clip = Option<Rectangle<i32, Logical>>;

/// `opaque` is physical, from the element's top-left.
#[derive(Debug)]
pub struct BufferElement<E> {
    inner: E,
    opaque: Vec<Rectangle<i32, Physical>>,
    /// Stands for `inner`'s Id when the node shares its pixels.
    id: Option<Id>,
}

impl<E: Element> Element for BufferElement<E> {
    fn id(&self) -> &Id {
        self.id.as_ref().unwrap_or_else(|| self.inner.id())
    }
    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }
    fn location(&self, scale: Scale<f64>) -> Point<i32, Physical> {
        self.inner.location(scale)
    }
    fn src(&self) -> Rectangle<f64, BufferCoords> {
        self.inner.src()
    }
    fn transform(&self) -> Transform {
        self.inner.transform()
    }
    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }
    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }
    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        if self.opaque.is_empty() {
            self.inner.opaque_regions(scale)
        } else if self.inner.alpha() < 1.0 {
            OpaqueRegions::default()
        } else {
            OpaqueRegions::from_slice(&self.opaque)
        }
    }
    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }
    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl<R: Renderer, E: RenderElement<R>> RenderElement<R> for BufferElement<E> {
    fn draw(
        &self,
        frame: &mut R::Frame<'_, '_>,
        src: Rectangle<f64, BufferCoords>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), R::Error> {
        self.inner.draw(frame, src, dst, damage, opaque_regions, cache)
    }
    fn underlying_storage(&self, renderer: &mut R) -> Option<UnderlyingStorage<'_>> {
        self.inner.underlying_storage(renderer)
    }
}

pub enum SceneElement<R: Renderer> {
    Solid(SolidColorRenderElement),
    Canvas(BufferElement<MemoryRenderBufferRenderElement<R>>),
    Texture(BufferElement<TextureRenderElement<R::TextureId>>),
    Surface(WaylandSurfaceRenderElement<R>),
    Custom(CustomElement<R>),
    /// Cut to a clipped tree's bounds.
    Cropped(Box<CropRenderElement<SceneElement<R>>>),
}

impl<R: Renderer> std::fmt::Debug for SceneElement<R>
where
    R::TextureId: std::fmt::Debug,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SceneElement::Solid(e) => f.debug_tuple("Solid").field(e).finish(),
            SceneElement::Canvas(e) => f.debug_tuple("Canvas").field(e.inner.id()).finish(),
            SceneElement::Texture(e) => f.debug_tuple("Texture").field(e.inner.id()).finish(),
            SceneElement::Surface(e) => f.debug_tuple("Surface").field(e).finish(),
            SceneElement::Custom(e) => f.debug_tuple("Custom").field(e).finish(),
            SceneElement::Cropped(_) => f.write_str("Cropped"),
        }
    }
}

/// Calls `$f` on the element inside any variant.
macro_rules! each {
    ($self:expr, $e:ident => $f:expr) => {
        match $self {
            SceneElement::Solid($e) => $f,
            SceneElement::Canvas($e) => $f,
            SceneElement::Texture($e) => $f,
            SceneElement::Surface($e) => $f,
            SceneElement::Custom(c) => {
                let $e = c.inner();
                $f
            }
            SceneElement::Cropped(c) => {
                let $e = &**c;
                $f
            }
        }
    };
}

impl<R> Element for SceneElement<R>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    fn id(&self) -> &Id {
        each!(self, e => e.id())
    }
    fn current_commit(&self) -> CommitCounter {
        each!(self, e => e.current_commit())
    }
    fn location(&self, scale: Scale<f64>) -> Point<i32, Physical> {
        each!(self, e => e.location(scale))
    }
    fn src(&self) -> Rectangle<f64, BufferCoords> {
        each!(self, e => e.src())
    }
    fn transform(&self) -> Transform {
        each!(self, e => e.transform())
    }
    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        each!(self, e => e.geometry(scale))
    }
    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        each!(self, e => e.damage_since(scale, commit))
    }
    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        each!(self, e => e.opaque_regions(scale))
    }
    fn alpha(&self) -> f32 {
        each!(self, e => e.alpha())
    }
    fn kind(&self) -> Kind {
        each!(self, e => e.kind())
    }
    fn is_framebuffer_effect(&self) -> bool {
        each!(self, e => e.is_framebuffer_effect())
    }
}

impl<R> RenderElement<R> for SceneElement<R>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    fn draw(
        &self,
        frame: &mut R::Frame<'_, '_>,
        src: Rectangle<f64, BufferCoords>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), R::Error> {
        each!(self, e => RenderElement::<R>::draw(e, frame, src, dst, damage, opaque_regions, cache))
    }
    fn underlying_storage(&self, renderer: &mut R) -> Option<UnderlyingStorage<'_>> {
        each!(self, e => RenderElement::<R>::underlying_storage(e, renderer))
    }
    fn capture_framebuffer(
        &self,
        frame: &mut R::Frame<'_, '_>,
        src: Rectangle<f64, BufferCoords>,
        dst: Rectangle<i32, Physical>,
        cache: &UserDataMap,
    ) -> Result<(), R::Error> {
        each!(self, e => RenderElement::<R>::capture_framebuffer(e, frame, src, dst, cache))
    }
}

/// The whole physical pixels `region` (node-local, logical) covers of a node of `size` drawn at
/// `location`, from the element's rounded top-left.
fn opaque_physical(
    region: &[Rectangle<i32, Logical>],
    size: Size<i32, Logical>,
    location: Point<f64, Physical>,
    scale: Scale<f64>,
) -> Vec<Rectangle<i32, Physical>> {
    let base = location.to_i32_round::<i32>();
    region
        .iter()
        .filter_map(|r| r.intersection(Rectangle::from_size(size)))
        .filter_map(|r| {
            let x0 = (location.x + r.loc.x as f64 * scale.x).ceil() as i32 - base.x;
            let y0 = (location.y + r.loc.y as f64 * scale.y).ceil() as i32 - base.y;
            let x1 = (location.x + (r.loc.x + r.size.w) as f64 * scale.x).floor() as i32 - base.x;
            let y1 = (location.y + (r.loc.y + r.size.h) as f64 * scale.y).floor() as i32 - base.y;
            (x1 > x0 && y1 > y0).then(|| Rectangle::new((x0, y0).into(), (x1 - x0, y1 - y0).into()))
        })
        .collect()
}

impl<R, D> Scene<R, D>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    /// Front to back, as Smithay's damage tracker takes them. Disabled subtrees, fully transparent
    /// leaves and leaves outside the view make none. Each leaf's element keeps its Id from frame to
    /// frame, so a moved, hidden, restacked or changed node is damaged in its old and new places.
    pub fn render_elements(&self, renderer: &mut R, view: &View) -> Vec<SceneElement<R>> {
        self.marked_elements(renderer, view, &[])
    }

    pub fn marked_elements(
        &self,
        renderer: &mut R,
        view: &View,
        marks: &[Mark],
    ) -> Vec<SceneElement<R>> {
        self.elements(renderer, view, None, Mode::Screen, marks)
    }

    /// What glass shows through: [`Scene::render_elements`] without the subtrees
    /// [`Scene::set_in_backdrop`] left out and without custom nodes but those
    /// [`CustomNode::in_backdrop`] keeps. The Ids are the full render's, so a damage tracker of its
    /// own sees only what changed in the backdrop.
    pub fn backdrop_elements(&self, renderer: &mut R, view: &View) -> Vec<SceneElement<R>> {
        self.elements(renderer, view, None, Mode::Backdrop, &[])
    }

    /// What [`Mode::Below`] keeps under `node`'s subtree, less the leaves outside `within`
    /// (layout). The Ids are the full render's.
    pub fn elements_below(
        &self,
        renderer: &mut R,
        node: impl Into<NodeId>,
        view: &View,
        within: Option<Rectangle<i32, Logical>>,
    ) -> Vec<SceneElement<R>> {
        let passed = Cell::new(false);
        let mode = Mode::Below { anchor: node.into(), passed: &passed };
        self.elements(renderer, view, within, mode, &[])
    }

    /// Whether a leaf that the backdrop leaves out meets one of `areas` (layout) below `node`; a
    /// custom node only where it [`draws_in`](crate::CustomNode::draws_in) it.
    pub fn left_out_below(
        &self,
        node: impl Into<NodeId>,
        areas: &[Rectangle<i32, Logical>],
    ) -> bool {
        let Some(bounds) = areas.iter().copied().reduce(|a, b| a.merge(b)) else {
            return false;
        };
        let (passed, hit) = (Cell::new(false), Cell::new(false));
        let pass = Pass {
            view: &View::new(bounds, 1.0),
            within: None,
            mode: Mode::Below { anchor: node.into(), passed: &passed },
            hoist: true,
            stop: Some(&hit),
        };
        self.walk(
            self.root().node(),
            Point::default(),
            1.0,
            false,
            pass,
            None,
            &mut |_, n, pos, _, left_out, clip| {
                let shown = (left_out.then(|| Self::leaf_rect(n, pos)).flatten())
                    .and_then(|r| clip.map_or(Some(r), |c| r.intersection(c)));
                let draws = |a: &Rectangle<i32, Logical>| match &n.content {
                    Content::Custom(c) => c.draws_in(Rectangle::new(a.loc - pos, a.size)),
                    _ => true,
                };
                if shown.is_some_and(|r| areas.iter().any(|a| r.overlaps(*a) && draws(a))) {
                    hit.set(true);
                }
            },
        );
        hit.get()
    }

    /// The leaves the screen shows in `area` (layout), front to back.
    pub fn leaves_in(&self, area: Rectangle<i32, Logical>) -> Vec<NodeId> {
        let pass = Pass {
            view: &View::new(area, 1.0),
            within: None,
            mode: Mode::Screen,
            hoist: true,
            stop: None,
        };
        let mut out = Vec::new();
        self.walk(
            self.root().node(),
            Point::default(),
            1.0,
            false,
            pass,
            None,
            &mut |id, _, _, _, _, _| out.push(id),
        );
        out
    }

    pub fn render_elements_for(&self, renderer: &mut R, output: &Output) -> Vec<SceneElement<R>> {
        self.render_elements(renderer, &View::of(output))
    }

    /// `node`'s subtree alone, where it stands in the layout, for a picture of one window. `node`
    /// is drawn whatever its own and its ancestors' enabled flags and opacity say.
    pub fn render_elements_of(
        &self,
        renderer: &mut R,
        node: impl Into<NodeId>,
        view: &View,
    ) -> Vec<SceneElement<R>> {
        self.render_elements_of_without(renderer, node, view, &[])
    }

    pub fn render_elements_of_without(
        &self,
        renderer: &mut R,
        node: impl Into<NodeId>,
        view: &View,
        left_out: &[NodeId],
    ) -> Vec<SceneElement<R>> {
        let id = node.into();
        let mut out = Vec::new();
        if let Some(n) = self.node(id) {
            let origin = self.origin_of(id);
            let pass = Pass { view, within: None, mode: Mode::Picture, hoist: false, stop: None };
            self.walk_node(
                id,
                n,
                origin + n.position,
                1.0,
                false,
                pass,
                None,
                &mut |leaf, n, pos, alpha, _, clip| {
                    if !left_out.contains(&leaf) {
                        out.extend(Self::leaf_element(renderer, n, pos, alpha, view, clip, false))
                    }
                },
            );
        }
        out
    }

    fn elements(
        &self,
        renderer: &mut R,
        view: &View,
        within: Option<Rectangle<i32, Logical>>,
        mode: Mode,
        marks: &[Mark],
    ) -> Vec<SceneElement<R>> {
        let mut out = Vec::new();
        let mut marks: Vec<&Mark> = marks.iter().collect();
        let scanout = mode.offers_planes(view);
        let pass = Pass { view, within, mode, hoist: true, stop: None };
        self.walk(
            self.root().node(),
            Point::default(),
            1.0,
            false,
            pass,
            None,
            &mut |id, n, pos, alpha, _, clip| {
                if let Some(i) = marks.iter().position(|m| m.over.contains(&id)) {
                    let strips = marks.swap_remove(i).strips.iter();
                    out.extend(strips.cloned().map(SceneElement::Solid));
                }
                out.extend(Self::leaf_element(renderer, n, pos, alpha, view, clip, scanout))
            },
        );
        out
    }
}

impl<R: Renderer, D> Scene<R, D> {
    /// Visits the leaves `pass` keeps under `id` front to back. `origin` is its parent's layout
    /// position; `alpha`, `left_out` (of the backdrop) and `clip` (layout) are its ancestors'.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn walk(
        &self,
        id: NodeId,
        origin: Point<i32, Logical>,
        alpha: f32,
        left_out: bool,
        pass: Pass,
        clip: Clip,
        visit: &mut Visit<'_, R, D>,
    ) {
        if pass.stop.is_some_and(Cell::get) {
            return;
        }
        let hoist = self.hoist.as_ref().filter(|_| pass.hoist);
        if hoist.is_some_and(|(_, nodes)| nodes.contains(&id)) {
            return;
        }
        let Some(n) = self
            .node(id)
            .filter(|n| n.enabled && (n.in_backdrop || !pass.mode.backdrop()))
            .filter(|n| n.in_pictures || !pass.mode.picture())
            .filter(|n| !n.hidden_over(pass.view.area))
        else {
            return;
        };
        if let Mode::Below { anchor, passed } = pass.mode
            && anchor == id
        {
            passed.set(true);
            return;
        }
        let alpha = alpha * pass.mode.opacity(n);
        if alpha <= 0.0 {
            return;
        }
        let left_out = left_out || !n.in_backdrop;
        if let Some((_, nodes)) = hoist.filter(|(into, _)| *into == id) {
            for &h in nodes.iter().rev() {
                if let Mode::Below { anchor, passed } = pass.mode
                    && anchor == h
                {
                    passed.set(true);
                    continue;
                }
                if let (Some(hn), Some((a, out))) =
                    (self.node(h), self.shown(h, pass.mode, pass.view))
                {
                    let pos = self.origin_of(h) + hn.position;
                    let c = self.clip_above(h);
                    self.walk_node(h, hn, pos, a, out, pass, c, visit);
                }
            }
        }
        let pos = origin + n.position;
        self.walk_node(id, n, pos, alpha, left_out, pass, clip, visit);
    }

    /// The opacity `id` draws at, its ancestors' counted in, and whether it or one of them is left
    /// out of the backdrop. `None` when any of them hides it in `view`.
    pub(crate) fn shown(&self, id: NodeId, mode: Mode, view: &View) -> Option<(f32, bool)> {
        let mut id = id;
        let mut alpha = 1.0;
        let mut left_out = false;
        loop {
            let n = self.node(id)?;
            if !n.enabled || (mode.backdrop() && !n.in_backdrop) || n.hidden_over(view.area) {
                return None;
            }
            alpha *= mode.opacity(n);
            left_out |= !n.in_backdrop;
            match n.parent {
                Some(p) => id = p.0,
                None => {
                    return (id == self.root().node() && alpha > 0.0).then_some((alpha, left_out));
                }
            }
        }
    }

    /// `pos` (layout) and `alpha` are `n`'s own, its flags already applied.
    #[allow(clippy::too_many_arguments)]
    fn walk_node(
        &self,
        id: NodeId,
        n: &crate::node::Node<R, D>,
        pos: Point<i32, Logical>,
        alpha: f32,
        left_out: bool,
        pass: Pass,
        clip: Clip,
        visit: &mut Visit<'_, R, D>,
    ) {
        if let Content::Tree(children) = &n.content {
            let clip = match n.clip {
                Some(c) => Some(meet(clip, Rectangle::new(pos + c.loc, c.size))),
                None => clip,
            };
            let clip = n.kept_rect().map_or(clip, |k| Some(meet(clip, k)));
            for c in children.iter().rev() {
                self.walk(*c, pos, alpha, left_out, pass, clip, visit);
            }
            return;
        }
        match pass.mode {
            Mode::Screen | Mode::Picture => {}
            Mode::Below { passed, .. } if !passed.get() => return,
            Mode::Backdrop => {
                if matches!(&n.content, Content::Custom(c) if !c.in_backdrop()) {
                    return;
                }
            }
            Mode::Below { .. } => {
                if matches!(&n.content, Content::Custom(c) if !c.in_backdrop_below()) {
                    return;
                }
            }
        }
        if !Self::leaf_rect(n, pos)
            .and_then(|r| clip.map_or(Some(r), |c| r.intersection(c)))
            .is_some_and(|r| {
                r.overlaps(pass.view.area) && pass.within.is_none_or(|w| r.overlaps(w))
            })
        {
            return;
        }
        visit(id, n, pos, alpha, left_out, clip);
    }
}

impl<R, D> Scene<R, D>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    /// Cut to `clip` (layout). With `scanout`, a surface leaf at full opacity offers its scannable
    /// surfaces to the planes.
    fn leaf_element(
        renderer: &mut R,
        n: &crate::node::Node<R, D>,
        pos: Point<i32, Logical>,
        alpha: f32,
        view: &View,
        clip: Clip,
        scanout: bool,
    ) -> Vec<SceneElement<R>> {
        let elements = Self::leaf_elements(renderer, n, pos, alpha, view, scanout);
        // A surface can draw a device pixel past its logical box, so it is cropped by any clip.
        let crops = |c: &Rectangle<i32, Logical>| match &n.content {
            Content::Surface(_) => true,
            _ => Self::leaf_rect(n, pos).is_some_and(|r| !c.contains_rect(r)),
        };
        let Some(c) = clip.filter(crops) else {
            return elements;
        };
        let crop = view.pixels(c);
        elements
            .into_iter()
            .filter_map(|e| CropRenderElement::from_element(e, view.scale, crop))
            .map(|e| SceneElement::Cropped(Box::new(e)))
            .collect()
    }

    fn leaf_elements(
        renderer: &mut R,
        n: &crate::node::Node<R, D>,
        pos: Point<i32, Logical>,
        alpha: f32,
        view: &View,
        scanout: bool,
    ) -> Vec<SceneElement<R>> {
        let location = view.to_physical(pos);
        match &n.content {
            Content::Tree(_) => Vec::new(),
            Content::Rect(r) => vec![SceneElement::Solid(SolidColorRenderElement::from_buffer(
                &r.buffer,
                location.to_i32_round(),
                view.scale,
                alpha,
                Kind::Unspecified,
            ))],
            Content::Buffer(b) => {
                buffer_element(renderer, b, location, view.scale, alpha).into_iter().collect()
            }
            Content::Surface(s) => surface_elements(
                renderer,
                &s.surface,
                view.snap(pos),
                view.scale,
                alpha,
                surface_kind(scanout, alpha),
            )
            .into_iter()
            .map(SceneElement::Surface)
            .collect(),
            Content::Custom(c) => c
                .elements(renderer, location, view.scale, alpha)
                .into_iter()
                .map(SceneElement::Custom)
                .collect(),
        }
    }
}

fn buffer_element<R>(
    renderer: &mut R,
    b: &BufferNode<R>,
    location: Point<f64, Physical>,
    scale: Scale<f64>,
    alpha: f32,
) -> Option<SceneElement<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let size = b.size();
    // Always explicit: without one, Smithay crops to the dest size.
    let s = b.source.unwrap_or_else(|| Rectangle::from_size(b.buffer_size.to_f64()));
    let src = Some(Rectangle::<f64, Logical>::new(
        (s.loc.x, s.loc.y).into(),
        (s.size.w, s.size.h).into(),
    ));
    let opaque = opaque_physical(&b.opaque, size, location, scale);
    match &b.pixels {
        Pixels::None => None,
        Pixels::Canvas(m) => {
            match MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                location,
                m,
                Some(alpha),
                src,
                Some(size),
                Kind::Unspecified,
            ) {
                Ok(inner) => Some(SceneElement::Canvas(BufferElement {
                    inner,
                    opaque,
                    id: b.shared.clone(),
                })),
                Err(e) => {
                    log::warn!("scene: canvas upload failed: {e}");
                    None
                }
            }
        }
        Pixels::Texture(t) => Some(SceneElement::Texture(BufferElement {
            inner: TextureRenderElement::from_texture_render_buffer(
                location,
                t,
                Some(alpha),
                src,
                Some(size),
                Kind::Unspecified,
            ),
            opaque,
            id: b.shared.clone(),
        })),
    }
}
