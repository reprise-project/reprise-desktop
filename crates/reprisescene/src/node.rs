//! Node handles and what a node holds.

use smithay::{
    backend::renderer::{
        Renderer,
        element::{
            Id, RenderElement, memory::MemoryRenderBuffer, solid::SolidColorBuffer,
            texture::TextureRenderBuffer,
        },
    },
    output::WeakOutput,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Buffer as BufferCoords, Logical, Physical, Point, Rectangle, Scale, Size},
};

/// A handle outlives its node; verbs on a destroyed node do nothing and queries return `None`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct NodeId {
    pub(crate) index: u32,
    pub(crate) generation: u32,
}

macro_rules! handle {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub struct $name(pub(crate) NodeId);

        impl $name {
            pub fn node(self) -> NodeId {
                self.0
            }
        }

        impl From<$name> for NodeId {
            fn from(h: $name) -> NodeId {
                h.0
            }
        }
    };
}

handle!(
    /// A tree: a node that only holds children, bottom first.
    TreeId
);
handle!(RectId);
handle!(
    /// A buffer: a canvas or a texture, cropped and scaled.
    BufferId
);
handle!(SurfaceId);
handle!(CustomId);

/// Which points a leaf takes. A `Passthrough` tree lets the pointer through all below it.
#[derive(Default)]
pub enum Input {
    /// The whole node; for a surface tree, its surfaces' input regions.
    #[default]
    All,
    Passthrough,
    /// Node-local, logical.
    Rect(Rectangle<i32, Logical>),
    /// Given the node-local point.
    Test(Box<dyn Fn(Point<f64, Logical>) -> bool>),
}

impl Input {
    pub(crate) fn accepts(&self, local: Point<f64, Logical>) -> bool {
        match self {
            Input::All => true,
            Input::Passthrough => false,
            Input::Rect(r) => r.contains(local.to_i32_floor()),
            Input::Test(f) => f(local),
        }
    }

    /// Whether `self` and `other` take the same points; a test is never known to.
    pub(crate) fn same(&self, other: &Input) -> bool {
        match (self, other) {
            (Input::All, Input::All) | (Input::Passthrough, Input::Passthrough) => true,
            (Input::Rect(a), Input::Rect(b)) => a == b,
            _ => false,
        }
    }
}

impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Input::All => f.write_str("All"),
            Input::Passthrough => f.write_str("Passthrough"),
            Input::Rect(r) => write!(f, "Rect({r:?})"),
            Input::Test(_) => f.write_str("Test(..)"),
        }
    }
}

/// A host-made node for what the scene's own leaves cannot draw, such as the Glass backdrop.
pub trait CustomNode<R: Renderer> {
    fn size(&self) -> Size<i32, Logical>;

    /// Whether glass shows this node through it: true for one that stands for the wallpaper. Glass
    /// is never in its own backdrop.
    fn in_backdrop(&self) -> bool {
        false
    }

    /// Whether [`Scene::elements_below`](crate::Scene::elements_below)
    /// keeps this node: true for glass, which shows through glass above it.
    fn in_backdrop_below(&self) -> bool {
        self.in_backdrop()
    }

    /// Whether it draws anything in `area` (logical, from its top-left): its size may reach further
    /// than its drawing.
    fn draws_in(&self, _area: Rectangle<i32, Logical>) -> bool {
        true
    }

    /// Node-local, logical: the pixels beneath that its drawing at `scale` depends on, such as
    /// glass's shapes grown by its blur. `None` for anywhere beneath; `Some(vec![])` for a node
    /// that only blends its own textures.
    fn reads_beneath(&self, _scale: f64) -> Option<Vec<Rectangle<i32, Logical>>> {
        None
    }

    /// Front to back, the node's top-left at `location` from the view's. `alpha` counts in its
    /// ancestors' opacity.
    fn elements(
        &self,
        renderer: &mut R,
        location: Point<f64, Physical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Vec<CustomElement<R>>;
}

pub struct CustomElement<R: Renderer>(pub Box<dyn RenderElement<R>>);

impl<R: Renderer> CustomElement<R> {
    pub fn new(element: impl RenderElement<R> + 'static) -> Self {
        CustomElement(Box::new(element))
    }

    pub(crate) fn inner(&self) -> &dyn RenderElement<R> {
        &*self.0
    }
}

impl<R: Renderer> std::fmt::Debug for CustomElement<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("CustomElement").field(self.0.id()).finish()
    }
}

pub(crate) enum Pixels<R: Renderer> {
    None,
    /// ARGB8888 premultiplied, uploaded again after each change. Kept for the node's life so its
    /// element Id stays the same.
    Canvas(MemoryRenderBuffer),
    Texture(TextureRenderBuffer<R::TextureId>),
}

pub(crate) struct BufferNode<R: Renderer> {
    pub(crate) pixels: Pixels<R>,
    pub(crate) buffer_size: Size<i32, BufferCoords>,
    pub(crate) source: Option<Rectangle<f64, BufferCoords>>,
    pub(crate) dest_size: Option<Size<i32, Logical>>,
    /// Node-local, logical.
    pub(crate) opaque: Vec<Rectangle<i32, Logical>>,
    /// The element Id while `pixels` are shared with another node's (`Scene::buffer_share`): one
    /// output may show both, and its damage tracker tells elements apart by Id.
    pub(crate) shared: Option<Id>,
}

impl<R: Renderer> BufferNode<R> {
    pub(crate) fn size(&self) -> Size<i32, Logical> {
        if let Some(s) = self.dest_size {
            return s;
        }
        if matches!(self.pixels, Pixels::None) {
            return Size::default();
        }
        match self.source {
            Some(src) => Size::from((src.size.w.round() as i32, src.size.h.round() as i32)),
            None => Size::from((self.buffer_size.w, self.buffer_size.h)),
        }
    }
}

pub(crate) struct SurfaceNode {
    pub(crate) surface: WlSurface,
    /// Outputs these surfaces were sent `enter` for, so a removed node can send `leave`.
    pub(crate) entered: Vec<WeakOutput>,
}

pub(crate) struct RectNode {
    pub(crate) buffer: SolidColorBuffer,
    pub(crate) size: Size<i32, Logical>,
}

pub(crate) enum Content<R: Renderer> {
    Tree(Vec<NodeId>),
    Rect(RectNode),
    Buffer(BufferNode<R>),
    Surface(SurfaceNode),
    Custom(Box<dyn CustomNode<R>>),
}

pub(crate) struct Node<R: Renderer, D> {
    /// `None` for the root, and for a node made under a dead parent.
    pub(crate) parent: Option<TreeId>,
    pub(crate) position: Point<i32, Logical>,
    pub(crate) enabled: bool,
    /// False leaves the subtree out of [`crate::Scene::backdrop_elements`].
    pub(crate) in_backdrop: bool,
    /// False leaves the subtree out of [`crate::Scene::render_elements_of`].
    pub(crate) in_pictures: bool,
    pub(crate) opacity: f32,
    /// [`crate::Scene::set_whole_under_glass`].
    pub(crate) whole_under_glass: bool,
    /// Node-local.
    pub(crate) clip: Option<Rectangle<i32, Logical>>,
    pub(crate) kept_on: Option<WeakOutput>,
    /// Layout.
    pub(crate) hidden_in: Option<Rectangle<i32, Logical>>,
    pub(crate) input: Input,
    pub(crate) data: Option<D>,
    pub(crate) content: Content<R>,
}

impl<R: Renderer, D> Node<R, D> {
    pub(crate) fn new(parent: Option<TreeId>, content: Content<R>) -> Self {
        Node {
            parent,
            position: Point::default(),
            enabled: true,
            in_backdrop: true,
            in_pictures: true,
            opacity: 1.0,
            whole_under_glass: false,
            clip: None,
            kept_on: None,
            hidden_in: None,
            input: Input::All,
            data: None,
            content,
        }
    }

    pub(crate) fn kept_rect(&self) -> Option<Rectangle<i32, Logical>> {
        Some(crate::output_rect(&self.kept_on.as_ref()?.upgrade()?))
    }

    pub(crate) fn hidden_over(&self, area: Rectangle<i32, Logical>) -> bool {
        self.hidden_in.is_some_and(|h| h.contains_rect(area))
    }
}
