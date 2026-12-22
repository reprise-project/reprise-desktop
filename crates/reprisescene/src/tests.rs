//! Unit tests: tree order and every reorder verb, positions, enable, hit
//! testing, outputs and the primary output, element order and Ids, and the
//! damage Smithay's `OutputDamageTracker` reads off the elements.

use std::{cell::Cell, rc::Rc, sync::LazyLock};

use smithay::{
    backend::{
        allocator::{Fourcc, dmabuf::Dmabuf},
        renderer::{
            Color32F, ContextId, DebugFlags, Frame, ImportDma, ImportDmaWl, ImportMem, ImportMemWl,
            Renderer, RendererSuper, Texture, TextureFilter,
            damage::OutputDamageTracker,
            element::{Element, Id, Kind, solid::SolidColorRenderElement},
            sync::SyncPoint,
            test::{DummyError, DummyFramebuffer},
            utils::CommitCounter,
        },
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::wayland_server::protocol::wl_buffer::WlBuffer,
    utils::{Buffer as BufferCoords, Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::compositor::SurfaceData,
};

use crate::{CustomElement, CustomNode, Input, NodeId, NodeType, Scene, SceneElement, View};

// Smithay's DummyRenderer cannot import memory. This one can. It gets
// `ImportAll` from Smithay's blanket impl; were smithay's `use_system_lib`
// feature on, that impl would also want `ImportEgl` here.

static CONTEXT: LazyLock<ContextId<TestTexture>> = LazyLock::new(ContextId::new);

#[derive(Debug, Default)]
struct TestRenderer;

#[derive(Debug, Clone, PartialEq)]
struct TestTexture(Size<i32, BufferCoords>);

impl Texture for TestTexture {
    fn width(&self) -> u32 {
        self.0.w as u32
    }
    fn height(&self) -> u32 {
        self.0.h as u32
    }
    fn format(&self) -> Option<Fourcc> {
        Some(Fourcc::Argb8888)
    }
}

#[derive(Debug)]
struct TestFrame;

impl Frame for TestFrame {
    type Error = DummyError;
    type TextureId = TestTexture;
    fn context_id(&self) -> ContextId<TestTexture> {
        CONTEXT.clone()
    }
    fn clear(&mut self, _: Color32F, _: &[Rectangle<i32, Physical>]) -> Result<(), DummyError> {
        Ok(())
    }
    fn draw_solid(
        &mut self,
        _: Rectangle<i32, Physical>,
        _: &[Rectangle<i32, Physical>],
        _: Color32F,
    ) -> Result<(), DummyError> {
        Ok(())
    }
    fn render_texture_from_to(
        &mut self,
        _: &TestTexture,
        _: Rectangle<f64, BufferCoords>,
        _: Rectangle<i32, Physical>,
        _: &[Rectangle<i32, Physical>],
        _: &[Rectangle<i32, Physical>],
        _: Transform,
        _: f32,
    ) -> Result<(), DummyError> {
        Ok(())
    }
    fn transformation(&self) -> Transform {
        Transform::Normal
    }
    fn output_size(&self) -> Size<i32, Physical> {
        Size::default()
    }
    fn wait(&mut self, _: &SyncPoint) -> Result<(), DummyError> {
        Ok(())
    }
    fn finish(self) -> Result<SyncPoint, DummyError> {
        Ok(SyncPoint::default())
    }
}

impl RendererSuper for TestRenderer {
    type Error = DummyError;
    type TextureId = TestTexture;
    type Framebuffer<'buffer> = DummyFramebuffer;
    type Frame<'frame, 'buffer>
        = TestFrame
    where
        'buffer: 'frame,
        Self: 'frame;
}

impl Renderer for TestRenderer {
    fn context_id(&self) -> ContextId<TestTexture> {
        CONTEXT.clone()
    }
    fn downscale_filter(&mut self, _: TextureFilter) -> Result<(), DummyError> {
        Ok(())
    }
    fn upscale_filter(&mut self, _: TextureFilter) -> Result<(), DummyError> {
        Ok(())
    }
    fn set_debug_flags(&mut self, _: DebugFlags) {}
    fn debug_flags(&self) -> DebugFlags {
        DebugFlags::empty()
    }
    fn render<'frame, 'buffer>(
        &'frame mut self,
        _: &'frame mut DummyFramebuffer,
        _: Size<i32, Physical>,
        _: Transform,
    ) -> Result<TestFrame, DummyError>
    where
        'buffer: 'frame,
    {
        Ok(TestFrame)
    }
    fn wait(&mut self, _: &SyncPoint) -> Result<(), DummyError> {
        Ok(())
    }
}

impl ImportMem for TestRenderer {
    fn import_memory(
        &mut self,
        _: &[u8],
        _: Fourcc,
        size: Size<i32, BufferCoords>,
        _: bool,
    ) -> Result<TestTexture, DummyError> {
        Ok(TestTexture(size))
    }
    fn update_memory(
        &mut self,
        _: &TestTexture,
        _: &[u8],
        _: Rectangle<i32, BufferCoords>,
    ) -> Result<(), DummyError> {
        Ok(())
    }
    fn mem_formats(&self) -> Box<dyn Iterator<Item = Fourcc>> {
        Box::new([Fourcc::Argb8888].into_iter())
    }
}

impl ImportMemWl for TestRenderer {
    fn import_shm_buffer(
        &mut self,
        _: &WlBuffer,
        _: Option<&SurfaceData>,
        _: &[Rectangle<i32, BufferCoords>],
    ) -> Result<TestTexture, DummyError> {
        unimplemented!("no client buffers in these tests")
    }
}

impl ImportDma for TestRenderer {
    fn import_dmabuf(
        &mut self,
        _: &Dmabuf,
        _: Option<&[Rectangle<i32, BufferCoords>]>,
    ) -> Result<TestTexture, DummyError> {
        unimplemented!("no client buffers in these tests")
    }
}

impl ImportDmaWl for TestRenderer {}

type TestScene = Scene<TestRenderer, &'static str>;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const HALF: [f32; 4] = [0.5, 0.0, 0.0, 0.5];

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
    Rectangle::new((x, y).into(), (w, h).into())
}

fn prect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
    Rectangle::new((x, y).into(), (w, h).into())
}

fn pt(x: f64, y: f64) -> Point<f64, Logical> {
    Point::from((x, y))
}

fn output(name: &str, x: i32, y: i32, w: i32, h: i32, scale: f64) -> Output {
    let o = Output::new(
        name.into(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "Reprise".into(),
            model: "test".into(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: (w, h).into(),
        refresh: 60_000,
    };
    o.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        Some(smithay::output::Scale::Fractional(scale)),
        Some((x, y).into()),
    );
    o.set_preferred(mode);
    o
}

fn view(w: i32, h: i32) -> View {
    View::new(rect(0, 0, w, h), 1.0)
}

fn ids(scene: &TestScene, v: &View) -> Vec<Id> {
    scene
        .render_elements(&mut TestRenderer, v)
        .iter()
        .map(|e| e.id().clone())
        .collect()
}

fn rect_id(scene: &TestScene, r: crate::RectId) -> Id {
    // A rect's element Id is its colour buffer's; read it off a render.
    let v = view(10_000, 10_000);
    let (pos, _) = scene.coords(r).unwrap();
    scene
        .render_elements(&mut TestRenderer, &v)
        .into_iter()
        .find(|e| {
            matches!(e, SceneElement::Solid(_))
                && e.geometry(Scale::from(1.0)).loc == pos.to_physical(1)
        })
        .map(|e| e.id().clone())
        .expect("the rect renders")
}

#[test]
fn children_stack_bottom_first_in_creation_order() {
    let mut s = TestScene::new();
    let root = s.root();
    let a = s.tree_create(root);
    let b = s.rect_create(root, (1, 1), RED);
    let c = s.buffer_create(root);
    assert_eq!(s.children(root), &[a.node(), b.node(), c.node()]);
    assert_eq!(s.parent(b), Some(root));
    assert_eq!(s.parent(root), None);
    assert_eq!(s.node_type(c), Some(NodeType::Buffer));
}

#[test]
fn changes_count_edits_and_not_reads() {
    let mut s = TestScene::new();
    let root = s.root();
    let r = s.rect_create(root, (4, 4), RED);
    let before = s.changes();
    let _ = (
        s.position(r),
        s.children(root).len(),
        s.extents(r),
        s.node_at(root, (1.0, 1.0).into()),
    );
    assert_eq!(s.changes(), before, "reading the scene changes nothing");
    s.set_position(r, 2, 0);
    assert!(s.changes() > before, "a move counts");
    let moved = s.changes();
    s.destroy(r);
    assert!(s.changes() > moved, "a destroy counts");
}

#[test]
fn setting_the_input_a_node_has_is_no_change() {
    let mut s = TestScene::new();
    let r = s.rect_create(s.root(), (4, 4), RED);
    let before = s.changes();
    s.set_input(r, Input::All);
    assert_eq!(s.changes(), before, "All was the default");
    s.set_input(r, Input::Passthrough);
    let passed = s.changes();
    assert!(passed > before, "a new input counts");
    s.set_input(r, Input::Passthrough);
    assert_eq!(s.changes(), passed);
    s.set_input(r, Input::Test(Box::new(|_| true)));
    s.set_input(r, Input::Test(Box::new(|_| true)));
    assert_eq!(s.changes(), passed + 2, "a test always counts");
}

/// A scene on L, R and X, side by side at x 0, 1000 and 2000, each 1000x800.
fn three_outputs() -> TestScene {
    let mut s = TestScene::new();
    for (i, name) in ["L", "R", "X"].into_iter().enumerate() {
        s.add_output(&output(name, 1000 * i as i32, 0, 1000, 800, 1.0));
    }
    s
}

fn watched_names(s: &mut TestScene) -> Vec<String> {
    s.watched().iter().map(|o| o.name()).collect()
}

#[test]
fn a_watch_sees_a_move_where_it_was_and_where_it_went() {
    let mut s = three_outputs();
    let root = s.root();
    let r = s.rect_create(root, (4, 4), RED);
    assert!(s.watch());
    s.set_position(r, 1010, 0);
    s.rect_set_color(r, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(watched_names(&mut s), ["L", "R"]);
    assert!(watched_names(&mut s).is_empty(), "the watch ended");
}

#[test]
fn a_watch_sees_a_raised_sibling_and_not_its_parent() {
    let mut s = three_outputs();
    let root = s.root();
    let layer = s.tree_create(root);
    let a = s.rect_create(layer, (4, 4), RED);
    let b = s.rect_create(layer, (4, 4), RED);
    s.set_position(b, 1100, 0);
    assert!(s.watch());
    s.raise_to_top(b);
    assert!(
        watched_names(&mut s).is_empty(),
        "raising the top sibling moves nothing"
    );
    assert!(s.watch());
    s.raise_to_top(a);
    assert_eq!(watched_names(&mut s), ["L"]);
}

#[test]
fn a_watch_sees_what_a_destroy_or_a_hidden_tree_covered() {
    let mut s = three_outputs();
    let root = s.root();
    let t = s.tree_create(root);
    let r = s.rect_create(t, (4, 4), RED);
    s.set_position(r, 3, 3);
    assert!(s.watch());
    s.set_enabled(t, false);
    assert_eq!(watched_names(&mut s), ["L"], "only before: hidden now");
    assert!(s.watch());
    s.set_enabled(t, true);
    assert_eq!(watched_names(&mut s), ["L"], "only after: hidden before");
    assert!(s.watch());
    s.destroy(t);
    assert_eq!(watched_names(&mut s), ["L"]);
}

#[test]
fn a_watch_skips_a_canvas_edit_outside_the_source_box() {
    let mut s = three_outputs();
    let root = s.root();
    let b = s.buffer_create(root);
    s.buffer_set_canvas(b, &[0; 8 * 4], 8, 4);
    s.buffer_set_source_box(
        b,
        Some(Rectangle::new((0.0, 0.0).into(), (8.0, 1.0).into())),
    );
    s.buffer_set_dest_size(b, Some((8, 1).into()));
    let mut below = [0; 8 * 4];
    below[8 * 2] = 0xff00_0000;
    assert!(s.watch());
    s.buffer_set_canvas(b, &below, 8, 4);
    assert!(s.watched().is_empty(), "row 2 lies outside the box");
    let mut inside = below;
    inside[3] = 0xff00_0000;
    assert!(s.watch());
    s.buffer_set_canvas(b, &inside, 8, 4);
    assert_eq!(watched_names(&mut s), ["L"], "before and after");
    let sharer = s.buffer_create(root);
    s.buffer_share(sharer, b);
    assert!(s.watch());
    s.buffer_set_canvas(b, &[0; 8 * 4], 8, 4);
    assert!(
        !s.watched().is_empty(),
        "a buffer sharing the pixels may show the row"
    );
}

#[test]
fn a_watch_skips_where_a_moved_trees_child_never_showed() {
    let mut s = three_outputs();
    let root = s.root();
    let t = s.tree_create(root);
    let shown = s.rect_create(t, (4, 4), RED);
    let hidden = s.rect_create(t, (4, 4), RED);
    s.set_position(hidden, 1000, 0);
    assert!(s.watch());
    s.set_position(t, 1000, 0);
    s.set_enabled(hidden, false);
    s.rect_set_color(shown, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(
        watched_names(&mut s),
        ["L", "R"],
        "the tree before, and the shown child where it went; never X"
    );
}

#[test]
fn a_watch_skips_an_output_where_an_opaque_cover_hides_the_edit_before_and_after() {
    let mut s = three_outputs();
    let root = s.root();
    let bar = s.rect_create(root, (1500, 30), HALF);
    s.set_position(bar, 0, 770);
    let cover = s.tree_create(root);
    s.rect_create(cover, (1000, 800), RED);
    assert!(s.watch());
    s.rect_set_color(bar, RED);
    assert_eq!(watched_names(&mut s), ["R"], "L shows the cover");
    assert!(s.watch());
    s.set_opacity(cover, 0.5);
    s.rect_set_color(bar, HALF);
    assert_eq!(
        watched_names(&mut s),
        ["L", "R"],
        "the cover fades: L shows the bar"
    );
    s.set_opacity(cover, 1.0);
    assert!(s.watch());
    s.set_enabled(cover, false);
    s.rect_set_color(bar, RED);
    assert_eq!(watched_names(&mut s), ["L", "R"], "the cover goes");
}

#[test]
fn a_watch_judges_what_showed_by_the_scene_before_its_first_edit() {
    let mut s = three_outputs();
    let root = s.root();
    let w = s.rect_create(root, (100, 100), RED);
    s.set_position(w, 10, 10);
    assert!(s.watch());
    let cover = s.rect_create(root, (1000, 800), RED);
    s.destroy(w);
    s.set_position(cover, 1000, 0);
    assert_eq!(
        watched_names(&mut s),
        ["L", "R"],
        "L showed the rect before the cover came and went"
    );
}

#[test]
fn a_watch_judges_later_edits_by_an_output_it_found_covered() {
    let mut s = three_outputs();
    let root = s.root();
    let [a, b] = [0, 1].map(|_| s.rect_create(root, (4, 4), RED));
    let c = s.rect_create(root, (4, 4), RED);
    s.set_position(c, 1100, 0);
    let cover = s.rect_create(root, (1000, 800), RED);
    assert!(s.watch());
    s.rect_set_color(a, HALF);
    s.rect_set_color(c, HALF);
    s.set_position(b, 1010, 0);
    assert_eq!(watched_names(&mut s), ["R"], "a and b were under the cover");
    assert!(s.watch());
    s.rect_set_color(a, RED);
    s.lower_to_bottom(cover);
    assert_eq!(watched_names(&mut s), ["L"], "the cover went under a");
    assert!(s.watch());
    s.rect_set_color(a, HALF);
    assert_eq!(watched_names(&mut s), ["L"], "a shows");
}

#[test]
fn a_watch_sees_a_hoisted_node_go_with_the_tree_it_draws_in() {
    let mut s = three_outputs();
    let root = s.root();
    let windows = s.tree_create(root);
    let on_top = s.tree_create(root);
    let low = s.tree_create(windows);
    let r = s.rect_create(low, (20, 20), RED);
    s.set_position(r, 10, 10);
    s.set_hoist(on_top, vec![low.into()]);
    assert!(s.watch());
    s.set_enabled(on_top, false);
    assert_eq!(watched_names(&mut s), ["L"]);
    assert!(s.watch());
    s.set_enabled(on_top, true);
    assert_eq!(watched_names(&mut s), ["L"]);
}

#[test]
fn setting_a_node_as_it_is_is_no_edit() {
    let mut s = three_outputs();
    let root = s.root();
    let r = s.rect_create(root, (4, 4), RED);
    s.set_position(r, 2, 2);
    let before = s.changes();
    assert!(s.watch());
    s.set_position(r, 2, 2);
    s.set_enabled(r, true);
    assert!(watched_names(&mut s).is_empty());
    assert_eq!(s.changes(), before);
}

#[test]
fn a_second_watch_leaves_the_running_one_on() {
    let mut s = three_outputs();
    let root = s.root();
    assert!(s.watch());
    assert!(!s.watch(), "already on");
    let r = s.rect_create(root, (4, 4), RED);
    assert_eq!(watched_names(&mut s), ["L"]);
    s.set_position(r, 9, 9);
    assert!(watched_names(&mut s).is_empty(), "no watch, nothing kept");
}

#[test]
fn raise_lower_and_place_reorder_siblings() {
    let mut s = TestScene::new();
    let root = s.root();
    let [a, b, c] = [0; 3].map(|_| s.tree_create(root).node());
    s.raise_to_top(a);
    assert_eq!(s.children(root), &[b, c, a], "raise_to_top puts a last");
    s.lower_to_bottom(a);
    assert_eq!(s.children(root), &[a, b, c], "lower_to_bottom puts a first");
    s.place_above(a, b);
    assert_eq!(s.children(root), &[b, a, c], "a right above b");
    s.place_below(c, b);
    assert_eq!(s.children(root), &[c, b, a], "c right below b");
    s.place_above(c, a);
    assert_eq!(s.children(root), &[b, a, c], "c right above the top node");
    s.place_below(a, a);
    assert_eq!(
        s.children(root),
        &[b, a, c],
        "placing a node by itself does nothing"
    );
}

#[test]
fn reorder_in_place_keeps_other_siblings_at_their_index() {
    let mut s = TestScene::new();
    let root = s.root();
    let [a, x, b, y, c] = [0; 5].map(|_| s.tree_create(root).node());
    s.reorder_in_place(&[c, a, b]);
    assert_eq!(
        s.children(root),
        &[c, x, a, y, b],
        "x and y stay at 1 and 3"
    );
    s.reorder_in_place(&[a, a, b]);
    assert_eq!(
        s.children(root),
        &[c, x, a, y, b],
        "a repeated node moves nothing"
    );
    let t = s.tree_create(root);
    let inner = s.tree_create(t).node();
    s.reorder_in_place(&[inner, a]);
    assert_eq!(s.children(t), &[inner], "nodes of two parents move nothing");
    assert_eq!(&s.children(root)[..5], &[c, x, a, y, b]);
}

#[test]
fn place_needs_a_shared_parent() {
    let mut s = TestScene::new();
    let root = s.root();
    let t = s.tree_create(root);
    let inner = s.tree_create(t);
    let outer = s.tree_create(root);
    s.place_above(inner, outer);
    s.place_below(outer, inner);
    assert_eq!(s.children(root), &[t.node(), outer.node()]);
    assert_eq!(s.children(t), &[inner.node()]);
}

#[test]
fn reparent_moves_to_the_top_and_keeps_the_relative_position() {
    let mut s = TestScene::new();
    let root = s.root();
    let a = s.tree_create(root);
    let b = s.tree_create(root);
    s.set_position(b, 100, 50);
    let a1 = s.tree_create(a);
    let leaf = s.rect_create(a, (5, 5), RED);
    s.set_position(leaf, 3, 4);
    s.reparent(leaf, b);
    assert_eq!(s.children(a), &[a1.node()]);
    assert_eq!(s.children(b), &[leaf.node()]);
    assert_eq!(s.parent(leaf), Some(b));
    assert_eq!(s.coords(leaf), Some(((103, 54).into(), true)));
    let b2 = s.tree_create(b);
    s.reparent(a1, b);
    assert_eq!(
        s.children(b),
        &[leaf.node(), b2.node(), a1.node()],
        "reparented on top"
    );
}

#[test]
fn reparent_under_itself_does_nothing() {
    let mut s = TestScene::new();
    let root = s.root();
    let a = s.tree_create(root);
    let b = s.tree_create(a);
    let c = s.tree_create(b);
    s.reparent(a, c);
    s.reparent(a, a);
    assert_eq!(s.parent(a), Some(root));
    assert_eq!(s.children(c), &[] as &[NodeId]);
}

#[test]
fn destroy_takes_the_subtree_and_stale_handles_do_nothing() {
    let mut s = TestScene::new();
    let root = s.root();
    let a = s.tree_create(root);
    let b = s.rect_create(a, (1, 1), RED);
    let keep = s.tree_create(root);
    s.destroy(a);
    assert!(!s.is_alive(a));
    assert!(!s.is_alive(b), "the child goes with its tree");
    assert_eq!(s.children(root), &[keep.node()]);
    // The slot is reused; the old handle still names nothing.
    let fresh = s.tree_create(root);
    assert!(s.is_alive(fresh));
    s.set_position(a, 9, 9);
    s.set_enabled(b, false);
    s.raise_to_top(a);
    assert_eq!(s.coords(a), None);
    assert_eq!(s.children(root), &[keep.node(), fresh.node()]);
    assert_eq!(s.coords(fresh), Some(((0, 0).into(), true)));
}

#[test]
fn destroying_the_root_empties_it() {
    let mut s = TestScene::new();
    let root = s.root();
    let a = s.tree_create(root);
    s.destroy(root);
    assert!(s.is_alive(root));
    assert!(!s.is_alive(a));
    assert!(s.children(root).is_empty());
}

#[test]
#[should_panic(expected = "another scene")]
fn a_node_of_another_scene_is_a_bug() {
    let mut s1 = TestScene::new();
    let s2 = TestScene::new();
    let a = s1.tree_create(s1.root());
    let _ = s2.is_alive(a);
}

#[test]
fn coords_add_up_through_nested_trees() {
    let mut s = TestScene::new();
    let root = s.root();
    let a = s.tree_create(root);
    s.set_position(a, 10, 20);
    let b = s.tree_create(a);
    s.set_position(b, -3, 5);
    let leaf = s.buffer_create(b);
    s.set_position(leaf, 1, 1);
    assert_eq!(s.position(leaf), Some((1, 1).into()));
    assert_eq!(s.coords(leaf), Some(((8, 26).into(), true)));
    s.set_position(a, 0, 0);
    assert_eq!(s.coords(leaf), Some(((-2, 6).into(), true)));
}

#[test]
fn a_tree_hidden_in_one_output_still_draws_on_the_other() {
    let mut s = TestScene::new();
    let root = s.root();
    let a = s.tree_create(root);
    let r = s.rect_create(a, (300, 10), RED);
    s.set_hidden_in(a, Some(rect(0, 0, 100, 100)));
    let left = View::new(rect(0, 0, 100, 100), 1.0);
    let right = View::new(rect(100, 0, 100, 100), 1.0);
    let part = View::new(rect(10, 0, 20, 20), 1.0);
    let both = View::new(rect(0, 0, 200, 100), 1.0);
    assert!(s.render_elements(&mut TestRenderer, &left).is_empty());
    assert!(s.render_elements(&mut TestRenderer, &part).is_empty());
    assert!(s.backdrop_elements(&mut TestRenderer, &left).is_empty());
    assert_eq!(s.render_elements(&mut TestRenderer, &right).len(), 1);
    assert_eq!(s.render_elements(&mut TestRenderer, &both).len(), 1);
    assert_eq!(s.node_at(root, pt(5.0, 5.0)), None);
    assert_eq!(
        s.node_at(root, pt(150.0, 5.0)).map(|h| h.node),
        Some(r.node())
    );
    assert_eq!(
        s.render_elements_of(&mut TestRenderer, r, &left).len(),
        1,
        "a picture of a node under the tree ignores its ancestors' hiding"
    );
    s.set_hidden_in(a, None);
    assert_eq!(s.render_elements(&mut TestRenderer, &left).len(), 1);
}

#[test]
fn a_disabled_ancestor_hides_a_node() {
    let mut s = TestScene::new();
    let root = s.root();
    let a = s.tree_create(root);
    let r = s.rect_create(a, (10, 10), RED);
    s.set_enabled(a, false);
    assert!(s.enabled(r), "the node's own flag stays");
    assert_eq!(s.coords(r), Some(((0, 0).into(), false)));
    assert_eq!(s.extents(r), None);
    assert!(
        s.render_elements(&mut TestRenderer, &view(100, 100))
            .is_empty()
    );
    assert_eq!(s.node_at(root, pt(5.0, 5.0)), None);
    s.set_enabled(a, true);
    assert_eq!(
        s.render_elements(&mut TestRenderer, &view(100, 100)).len(),
        1
    );
    assert_eq!(
        s.node_at(root, pt(5.0, 5.0)).map(|h| h.node),
        Some(r.node())
    );
}

#[test]
fn extents_cover_the_visible_leaves() {
    let mut s = TestScene::new();
    let root = s.root();
    let t = s.tree_create(root);
    s.set_position(t, 100, 100);
    let a = s.rect_create(t, (10, 10), RED);
    let b = s.rect_create(t, (10, 10), RED);
    s.set_position(b, 30, 40);
    let hidden = s.rect_create(t, (500, 500), RED);
    s.set_enabled(hidden, false);
    assert_eq!(s.extents(t), Some(rect(100, 100, 40, 50)));
    assert_eq!(s.extents(a), Some(rect(100, 100, 10, 10)));
    let empty = s.tree_create(root);
    assert_eq!(s.extents(empty), None, "an empty tree shows nothing");
}

#[test]
fn find_data_walks_up_to_the_nearest_tag() {
    let mut s = TestScene::new();
    let root = s.root();
    let view_tree = s.tree_create(root);
    s.set_data(view_tree, Some("taskbar"));
    let inner = s.tree_create(view_tree);
    let leaf = s.buffer_create(inner);
    assert_eq!(s.find_data(leaf), Some((view_tree.node(), &"taskbar")));
    s.set_data(inner, Some("button"));
    assert_eq!(s.find_data(leaf), Some((inner.node(), &"button")));
    assert_eq!(s.data(leaf), None);
    s.set_data(inner, None);
    s.set_data(view_tree, None);
    assert_eq!(s.find_data(leaf), None);
}

#[test]
fn node_at_finds_the_topmost_leaf_with_local_coordinates() {
    let mut s = TestScene::new();
    let root = s.root();
    let below = s.rect_create(root, (100, 100), RED);
    let t = s.tree_create(root);
    s.set_position(t, 50, 50);
    let above = s.rect_create(t, (20, 20), RED);
    s.set_position(above, 5, 5);
    let h = s.node_at(root, pt(60.5, 57.0)).unwrap();
    assert_eq!(h.node, above.node());
    assert_eq!(h.local, pt(5.5, 2.0));
    assert_eq!(h.surface, None);
    assert_eq!(s.node_at(root, pt(54.9, 54.9)).unwrap().node, below.node());
    // The right and bottom edges are outside.
    assert_eq!(s.node_at(root, pt(75.0, 60.0)).unwrap().node, below.node());
    assert_eq!(
        s.node_at(root, pt(74.99, 74.99)).unwrap().node,
        above.node()
    );
    assert_eq!(s.node_at(root, pt(100.0, 10.0)), None);
    assert_eq!(s.node_at(root, pt(-0.5, 10.0)), None);
    s.raise_to_top(below);
    assert_eq!(s.node_at(root, pt(60.0, 60.0)).unwrap().node, below.node());
}

#[test]
fn a_passthrough_tree_lets_the_pointer_through_all_below_it() {
    let mut s = TestScene::new();
    let root = s.root();
    let below = s.rect_create(root, (100, 100), RED);
    let window = s.tree_create(root);
    let frame = s.rect_create(window, (100, 100), RED);
    assert_eq!(s.node_at(root, pt(50.0, 50.0)).unwrap().node, frame.node());
    s.set_input(window, Input::Passthrough);
    assert_eq!(s.node_at(root, pt(50.0, 50.0)).unwrap().node, below.node());
    s.set_input(window, Input::All);
    assert_eq!(s.node_at(root, pt(50.0, 50.0)).unwrap().node, frame.node());
}

#[test]
fn node_at_skips_passthrough_and_honours_input_regions() {
    let mut s = TestScene::new();
    let root = s.root();
    let below = s.rect_create(root, (100, 100), RED);
    let panel = s.buffer_create(root);
    s.buffer_set_canvas(panel, &[0; 100 * 100], 100, 100);
    s.set_input(panel, Input::Passthrough);
    assert_eq!(
        s.node_at(root, pt(50.0, 50.0)).unwrap().node,
        below.node(),
        "passes through"
    );
    s.set_input(panel, Input::Rect(rect(10, 10, 80, 80)));
    assert_eq!(s.node_at(root, pt(50.0, 50.0)).unwrap().node, panel.node());
    assert_eq!(
        s.node_at(root, pt(5.0, 5.0)).unwrap().node,
        below.node(),
        "the shadow lets it through"
    );
    let seen = Rc::new(Cell::new(pt(-1.0, -1.0)));
    let seen2 = seen.clone();
    s.set_input(
        panel,
        Input::Test(Box::new(move |p| {
            seen2.set(p);
            p.x < 50.0
        })),
    );
    assert_eq!(s.node_at(root, pt(20.0, 30.0)).unwrap().node, panel.node());
    assert_eq!(
        seen.get(),
        pt(20.0, 30.0),
        "the test gets node-local coordinates"
    );
    assert_eq!(s.node_at(root, pt(70.0, 30.0)).unwrap().node, below.node());
}

#[test]
fn node_at_from_a_subtree_uses_layout_coordinates() {
    let mut s = TestScene::new();
    let root = s.root();
    let t = s.tree_create(root);
    s.set_position(t, 200, 100);
    let inner = s.tree_create(t);
    let r = s.rect_create(inner, (10, 10), RED);
    let other = s.rect_create(root, (1000, 1000), RED);
    assert_eq!(s.node_at(inner, pt(205.0, 105.0)).unwrap().node, r.node());
    assert_eq!(
        s.node_at(inner, pt(5.0, 5.0)),
        None,
        "nothing of the subtree there"
    );
    assert_eq!(s.node_at(root, pt(5.0, 5.0)).unwrap().node, other.node());
}

#[test]
fn a_buffer_hits_at_its_dest_size() {
    let mut s = TestScene::new();
    let root = s.root();
    let b = s.buffer_create(root);
    assert_eq!(
        s.node_at(root, pt(1.0, 1.0)),
        None,
        "an empty buffer has no size"
    );
    s.buffer_set_canvas(b, &[0; 40 * 20], 40, 20);
    assert_eq!(s.buffer_size(b), Some((40, 20).into()));
    s.buffer_set_dest_size(b, Some((20, 10).into()));
    assert!(s.node_at(root, pt(19.0, 9.0)).is_some());
    assert!(s.node_at(root, pt(21.0, 9.0)).is_none());
    s.buffer_set_dest_size(b, None);
    s.buffer_set_source_box(
        b,
        Some(Rectangle::new((10.0, 0.0).into(), (30.0, 5.0).into())),
    );
    assert_eq!(
        s.buffer_size(b),
        Some((30, 5).into()),
        "the source box sets the natural size"
    );
}

#[test]
fn outputs_of_lists_the_outputs_a_node_overlaps() {
    let mut s = TestScene::new();
    let root = s.root();
    let left = output("L", 0, 0, 1000, 800, 1.0);
    let right = output("R", 1000, 0, 2000, 1600, 2.0);
    s.add_output(&left);
    s.add_output(&right);
    s.add_output(&left);
    assert_eq!(
        s.outputs(),
        &[left.clone(), right.clone()],
        "an output is added once"
    );
    let r = s.rect_create(root, (100, 100), RED);
    s.set_position(r, 950, 10);
    assert_eq!(s.outputs_of(r), vec![left.clone(), right.clone()]);
    s.set_position(r, 900, 10);
    assert_eq!(
        s.outputs_of(r),
        vec![left.clone()],
        "touching the edge is not on it"
    );
    s.set_position(r, 1500, 700);
    assert_eq!(s.outputs_of(r), vec![right.clone()]);
    s.set_position(r, 2000, 900);
    assert!(
        s.outputs_of(r).is_empty(),
        "the 2x output is 1000x800 logical"
    );
    s.set_enabled(r, false);
    s.set_position(r, 10, 10);
    assert!(s.outputs_of(r).is_empty(), "a hidden node is on no output");
    s.remove_output(&left);
    s.set_enabled(r, true);
    assert!(s.outputs_of(r).is_empty());
}

#[test]
fn outputs_drawing_leave_out_an_output_whose_opaque_cover_hides_the_tree() {
    let mut s = TestScene::new();
    let root = s.root();
    let left = output("L", 0, 0, 1000, 800, 1.0);
    let right = output("R", 1000, 0, 1000, 800, 1.0);
    s.add_output(&left);
    s.add_output(&right);
    let bar = s.tree_create(root);
    s.set_position(bar, 0, 770);
    s.rect_create(bar, (1500, 30), HALF);
    let cover = s.tree_create(root);
    let backdrop = s.rect_create(cover, (1000, 800), RED);
    let nodes = [bar.into()];
    assert_eq!(
        s.outputs_drawing(&nodes),
        std::slice::from_ref(&right),
        "L shows the cover"
    );
    s.set_opacity(cover, 0.5);
    assert_eq!(
        s.outputs_drawing(&nodes),
        [left.clone(), right.clone()],
        "a fading cover shows what is under it"
    );
    s.set_opacity(cover, 1.0);
    s.rect_set_size(backdrop, (1000, 799));
    assert_eq!(
        s.outputs_drawing(&nodes),
        [left.clone(), right.clone()],
        "a row short"
    );
    s.rect_set_size(backdrop, (1000, 800));
    s.rect_set_color(backdrop, HALF);
    assert_eq!(s.outputs_drawing(&nodes), [left, right], "see-through");
}

#[test]
fn a_move_changes_the_outputs_a_node_left_and_those_it_reached() {
    let mut s = TestScene::new();
    let root = s.root();
    let left = output("L", 0, 0, 1000, 800, 1.0);
    let right = output("R", 1000, 0, 1000, 800, 1.0);
    s.add_output(&left);
    s.add_output(&right);
    let t = s.tree_create(root);
    s.rect_create(t, (100, 100), RED);
    assert_eq!(s.move_on_outputs(t, 10, 10), vec![left.clone()]);
    assert_eq!(
        s.move_on_outputs(t, 200, 10),
        vec![left.clone()],
        "the right output shows nothing of it"
    );
    assert_eq!(
        s.move_on_outputs(t, 950, 10),
        vec![left.clone(), right.clone()]
    );
    assert_eq!(
        s.move_on_outputs(t, 1200, 10),
        vec![left.clone(), right.clone()],
        "it left the left output"
    );
    assert_eq!(s.move_on_outputs(t, 1300, 10), vec![right.clone()]);
    assert_eq!(s.position(t), Some((1300, 10).into()));
    s.set_enabled(t, false);
    assert!(
        s.move_on_outputs(t, 10, 10).is_empty(),
        "a hidden node changes no output"
    );
}

#[test]
fn primary_output_is_the_largest_overlap_ties_to_the_first_added() {
    let mut s = TestScene::new();
    let root = s.root();
    let left = output("L", 0, 0, 1000, 800, 1.0);
    let right = output("R", 1000, 0, 1000, 800, 1.0);
    s.add_output(&left);
    s.add_output(&right);
    let r = s.rect_create(root, (100, 100), RED);
    s.set_position(r, 940, 0);
    assert_eq!(
        s.primary_output(r),
        Some(left.clone()),
        "60 of 100 on the left"
    );
    s.set_position(r, 960, 0);
    assert_eq!(
        s.primary_output(r),
        Some(right.clone()),
        "60 of 100 on the right"
    );
    s.set_position(r, 950, 0);
    assert_eq!(
        s.primary_output(r),
        Some(left.clone()),
        "a tie goes to the output added first"
    );
    let mut s2 = TestScene::new();
    let r2 = s2.rect_create(s2.root(), (100, 100), RED);
    s2.set_position(r2, 950, 0);
    s2.add_output(&right);
    s2.add_output(&left);
    assert_eq!(
        s2.primary_output(r2),
        Some(right.clone()),
        "added first, so it wins the tie"
    );
    s.set_position(r, 5000, 0);
    assert_eq!(s.primary_output(r), None);
}

#[test]
fn elements_come_front_to_back() {
    let mut s = TestScene::new();
    let root = s.root();
    let bottom = s.rect_create(root, (10, 10), RED);
    let t = s.tree_create(root);
    let mid = s.rect_create(t, (10, 10), RED);
    s.set_position(mid, 20, 0);
    let mid_top = s.rect_create(t, (10, 10), RED);
    s.set_position(mid_top, 40, 0);
    let top = s.rect_create(root, (10, 10), RED);
    s.set_position(top, 60, 0);
    let v = view(100, 100);
    let [b, m, mt, tp] = [bottom, mid, mid_top, top].map(|r| rect_id(&s, r));
    assert_eq!(
        ids(&s, &v),
        vec![tp.clone(), mt.clone(), m.clone(), b.clone()]
    );
    s.raise_to_top(t);
    assert_eq!(
        ids(&s, &v),
        vec![mt.clone(), m.clone(), tp.clone(), b.clone()]
    );
    s.place_below(mid_top, mid);
    assert_eq!(ids(&s, &v), vec![m, mt, tp, b], "Ids stay with their nodes");
}

#[test]
fn a_hoisted_node_draws_above_its_tree_and_nowhere_else() {
    let mut s = TestScene::new();
    let root = s.root();
    let windows = s.tree_create(root);
    let on_top = s.tree_create(root);
    let low = s.tree_create(windows);
    let low_rect = s.rect_create(low, (20, 20), RED);
    let high = s.rect_create(windows, (20, 20), RED);
    s.set_position(high, 10, 10);
    let pinned = s.rect_create(on_top, (10, 10), RED);
    s.set_position(pinned, 50, 0);
    let bar = s.rect_create(root, (10, 10), RED);
    s.set_position(bar, 80, 0);
    let v = view(100, 100);
    let [l, h, p, b] = [low_rect, high, pinned, bar].map(|r| rect_id(&s, r));
    let before = vec![b.clone(), p.clone(), h.clone(), l.clone()];
    assert_eq!(ids(&s, &v), before);

    let changes = s.changes();
    s.set_hoist(on_top, vec![low.into()]);
    assert!(s.changes() > changes, "a new hoist counts as a change");
    let changes = s.changes();
    s.set_hoist(on_top, vec![low.into()]);
    assert_eq!(s.changes(), changes, "the same hoist again changes nothing");
    assert_eq!(
        ids(&s, &v),
        vec![b.clone(), l.clone(), p.clone(), h.clone()],
        "over the pinned rect, under the bar, gone from its own place"
    );
    let leaves: Vec<NodeId> = [bar.node(), low_rect.node(), pinned.node(), high.node()].into();
    assert_eq!(
        s.leaves_in(rect(0, 0, 100, 100)),
        leaves,
        "in the same order"
    );
    assert_eq!(
        s.leaves_in(rect(40, 0, 60, 10)),
        vec![bar.node(), pinned.node()],
        "only those meeting the area"
    );
    assert_eq!(s.children(windows), &[low.into(), high.into()]);
    assert_eq!(
        s.node_at(root, (15.0, 15.0).into()).map(|x| x.node),
        Some(high.into()),
        "the pointer still finds the stacked order"
    );

    s.set_enabled(windows, false);
    assert_eq!(
        ids(&s, &v),
        vec![b.clone(), p.clone()],
        "a hidden ancestor hides it"
    );
    s.set_enabled(windows, true);
    s.set_hoist(on_top, vec![]);
    assert_eq!(ids(&s, &v), before, "back in place");
}

#[test]
fn elements_sit_where_the_view_puts_them() {
    let mut s = TestScene::new();
    let root = s.root();
    let t = s.tree_create(root);
    s.set_position(t, 1000, 100);
    let r = s.rect_create(t, (40, 20), RED);
    s.set_position(r, 10, 10);
    let v = View::new(rect(1000, 0, 1000, 800), 2.0);
    let els = s.render_elements(&mut TestRenderer, &v);
    assert_eq!(els.len(), 1);
    assert_eq!(els[0].geometry(v.scale), prect(20, 220, 80, 40));
    let off = View::new(rect(0, 0, 1000, 800), 1.0);
    assert!(
        s.render_elements(&mut TestRenderer, &off).is_empty(),
        "outside the view"
    );
    let o = output("O", 1000, 0, 2000, 1600, 2.0);
    assert_eq!(View::of(&o), Some(v));
    assert_eq!(s.render_elements_for(&mut TestRenderer, &o).len(), 1);
}

#[test]
fn a_subtree_renders_alone_where_it_stands_whatever_hides_it() {
    let mut s = TestScene::new();
    let root = s.root();
    let layer = s.tree_create(root);
    s.set_position(layer, 100, 0);
    let below = s.rect_create(layer, (10, 10), RED);
    let w = s.tree_create(layer);
    s.set_position(w, 10, 20);
    let shown = s.rect_create(w, (10, 10), RED);
    let off = s.rect_create(w, (10, 10), RED);
    s.set_position(off, 50, 50);
    s.set_enabled(off, false);
    let above = s.rect_create(root, (500, 500), RED);
    s.set_enabled(layer, false);
    s.set_enabled(w, false);
    s.set_opacity(w, 0.0);
    let v = View::new(rect(100, 0, 100, 100), 2.0);
    assert_eq!(
        s.render_elements(&mut TestRenderer, &v).len(),
        1,
        "the cover"
    );
    let els = s.render_elements_of(&mut TestRenderer, w, &v);
    assert_eq!(els.len(), 1, "the subtree's enabled leaf alone");
    assert_eq!(els[0].geometry(v.scale), prect(20, 40, 20, 20));
    assert_eq!(els[0].alpha(), 1.0);
    let _ = (below, shown, above);
}

#[test]
fn a_picture_without_a_leaf_draws_the_rest_of_its_subtree() {
    let mut s = TestScene::new();
    let root = s.root();
    let w = s.tree_create(root);
    let kept = s.rect_create(w, (10, 10), RED);
    let dropped = s.rect_create(w, (10, 10), RED);
    s.set_position(dropped, 20, 0);
    let v = view(100, 100);
    let els = s.render_elements_of_without(&mut TestRenderer, w, &v, &[dropped.into()]);
    assert_eq!(els.len(), 1, "the other leaf alone");
    assert_eq!(els[0].geometry(v.scale), prect(0, 0, 10, 10));
    assert_eq!(
        s.render_elements(&mut TestRenderer, &v).len(),
        2,
        "the screen keeps both"
    );
    let _ = kept;
}

#[test]
fn a_node_left_out_of_pictures_draws_on_screen_only() {
    let mut s = TestScene::new();
    let root = s.root();
    let w = s.tree_create(root);
    s.rect_create(w, (10, 10), RED);
    let shade = s.rect_create(w, (10, 10), [0.0, 0.0, 0.0, 0.2]);
    s.set_in_pictures(shade, false);
    let v = view(100, 100);
    assert_eq!(s.render_elements(&mut TestRenderer, &v).len(), 2);
    assert_eq!(s.render_elements_of(&mut TestRenderer, w, &v).len(), 1);
    s.set_in_pictures(shade, true);
    assert_eq!(s.render_elements_of(&mut TestRenderer, w, &v).len(), 2);
}

#[test]
fn opacity_multiplies_down_and_zero_draws_nothing() {
    let mut s = TestScene::new();
    let root = s.root();
    let t = s.tree_create(root);
    let r = s.rect_create(t, (10, 10), RED);
    let b = s.buffer_create(t);
    s.buffer_set_canvas(b, &[0xff00_0000; 4], 2, 2);
    s.set_position(b, 20, 0);
    s.set_opacity(t, 0.5);
    s.set_opacity(b, 0.5);
    let els = s.render_elements(&mut TestRenderer, &view(100, 100));
    let alphas: Vec<f32> = els.iter().map(|e| e.alpha()).collect();
    assert_eq!(alphas, vec![0.25, 0.5], "buffer 0.5 x 0.5, rect 0.5");
    s.set_opacity(r, 0.0);
    assert_eq!(
        s.render_elements(&mut TestRenderer, &view(100, 100)).len(),
        1
    );
}

#[test]
fn a_canvas_and_a_texture_render_cropped_and_scaled() {
    let mut s = TestScene::new();
    let root = s.root();
    let b = s.buffer_create(root);
    s.buffer_set_canvas(b, &[0; 8 * 4], 8, 4);
    s.buffer_set_dest_size(b, Some((4, 2).into()));
    let els = s.render_elements(&mut TestRenderer, &view(100, 100));
    assert!(matches!(els[0], SceneElement::Canvas(_)));
    assert_eq!(els[0].geometry(Scale::from(1.0)), prect(0, 0, 4, 2));
    assert_eq!(
        els[0].src(),
        Rectangle::new((0.0, 0.0).into(), (8.0, 4.0).into())
    );
    s.buffer_set_source_box(
        b,
        Some(Rectangle::new((2.0, 1.0).into(), (4.0, 2.0).into())),
    );
    let els = s.render_elements(&mut TestRenderer, &view(100, 100));
    assert_eq!(
        els[0].src(),
        Rectangle::new((2.0, 1.0).into(), (4.0, 2.0).into())
    );
    s.buffer_set_texture(b, &TestRenderer, TestTexture((16, 16).into()));
    s.buffer_set_source_box(b, None);
    s.buffer_set_dest_size(b, None);
    let els = s.render_elements(&mut TestRenderer, &view(100, 100));
    assert!(matches!(els[0], SceneElement::Texture(_)));
    assert_eq!(els[0].geometry(Scale::from(1.0)), prect(0, 0, 16, 16));
    s.buffer_clear(b);
    assert!(!s.buffer_has_pixels(b));
    assert!(
        s.render_elements(&mut TestRenderer, &view(100, 100))
            .is_empty()
    );
}

#[test]
fn a_clipped_tree_cuts_its_leaves_to_the_clip_as_it_moves() {
    let mut s = TestScene::new();
    let root = s.root();
    let t = s.tree_create(root);
    let b = s.buffer_create(t);
    s.buffer_set_canvas(b, &[0; 100 * 50], 100, 50);
    s.set_clip(t, Some(rect(0, 0, 100, 50)));
    let geometry = |s: &TestScene, v: &View| -> Vec<Rectangle<i32, Physical>> {
        (s.render_elements(&mut TestRenderer, v).iter())
            .map(|e| e.geometry(v.scale))
            .collect()
    };
    let v = view(300, 100);
    assert_eq!(geometry(&s, &v), vec![prect(0, 0, 100, 50)]);
    s.set_position(t, 60, 0);
    s.set_clip(t, Some(rect(-60, 0, 100, 50)));
    assert_eq!(
        geometry(&s, &v),
        vec![prect(60, 0, 40, 50)],
        "cut at x = 100"
    );
    let els = s.render_elements(&mut TestRenderer, &v);
    assert_eq!(
        els[0].src(),
        Rectangle::new((0.0, 0.0).into(), (40.0, 50.0).into()),
        "the buffer's left part shows"
    );
    assert_eq!(
        geometry(&s, &View::new(rect(0, 0, 300, 100), 2.0)),
        vec![prect(120, 0, 80, 100)],
        "physical at scale 2"
    );
    s.set_position(t, 100, 0);
    s.set_clip(t, Some(rect(-100, 0, 100, 50)));
    assert!(geometry(&s, &v).is_empty(), "wholly outside draws nothing");
    s.set_clip(t, None);
    assert_eq!(geometry(&s, &v), vec![prect(100, 0, 100, 50)]);
}

#[test]
fn nested_clips_intersect_and_cut_hits() {
    let mut s = TestScene::new();
    let root = s.root();
    let below = s.rect_create(root, (200, 200), RED);
    let outer = s.tree_create(root);
    s.set_clip(outer, Some(rect(0, 0, 50, 200)));
    let inner = s.tree_create(outer);
    s.set_position(inner, 20, 0);
    s.set_clip(inner, Some(rect(0, 0, 100, 10)));
    let r = s.rect_create(inner, (100, 100), RED);
    let els = s.render_elements(&mut TestRenderer, &view(200, 200));
    assert_eq!(els[0].geometry(Scale::from(1.0)), prect(20, 0, 30, 10));
    assert_eq!(s.node_at(root, pt(30.0, 5.0)).unwrap().node, r.node());
    assert_eq!(
        s.node_at(root, pt(60.0, 5.0)).unwrap().node,
        below.node(),
        "past the outer clip"
    );
    assert_eq!(
        s.node_at(root, pt(30.0, 20.0)).unwrap().node,
        below.node(),
        "past the inner clip"
    );
    assert_eq!(
        s.node_at(inner, pt(60.0, 5.0)),
        None,
        "an ancestor's clip applies from a subtree"
    );
}

#[test]
fn a_tree_kept_on_an_output_draws_hits_and_asks_only_inside_it_as_either_moves() {
    let mut s = TestScene::new();
    let root = s.root();
    let left = output("L", 0, 0, 1000, 800, 1.0);
    let right = output("R", 1000, 0, 1000, 800, 1.0);
    s.add_output(&left);
    s.add_output(&right);
    let below = s.rect_create(root, (2000, 800), RED);
    let t = s.tree_create(root);
    s.set_position(t, 950, 10);
    let r = s.rect_create(t, (100, 100), RED);
    s.set_kept_on(t, Some(&left));
    let drawn = |s: &TestScene| -> Vec<Rectangle<i32, Physical>> {
        let els = s.render_elements(&mut TestRenderer, &view(2000, 800));
        (els.iter())
            .map(|e| e.geometry(Scale::from(1.0)))
            .filter(|g| g.size != (2000, 800).into())
            .collect()
    };
    assert_eq!(drawn(&s), vec![prect(950, 10, 50, 100)], "cut at x = 1000");
    assert_eq!(s.extents(t), Some(rect(950, 10, 50, 100)));
    assert_eq!(s.extents(r), Some(rect(950, 10, 50, 100)));
    assert_eq!(s.outputs_of(t), vec![left.clone()]);
    assert!(
        !s.leaves_in(rect(1000, 0, 1000, 800)).contains(&r.node()),
        "the right output shows nothing of it"
    );
    assert_eq!(s.node_at(root, pt(990.0, 50.0)).unwrap().node, r.node());
    assert_eq!(
        s.node_at(root, pt(1010.0, 50.0)).unwrap().node,
        below.node(),
        "past the output the pointer reaches what lies below"
    );
    s.set_position(t, 900, 10);
    assert_eq!(
        drawn(&s),
        vec![prect(900, 10, 100, 100)],
        "the cut stays at the output's edge"
    );
    s.set_position(t, 1100, 10);
    assert!(drawn(&s).is_empty(), "wholly outside draws nothing");
    assert_eq!(s.extents(t), None);
    assert!(s.outputs_of(t).is_empty());
    s.set_position(t, 950, 10);
    let wide = Mode {
        size: (1200, 800).into(),
        refresh: 60_000,
    };
    left.change_current_state(Some(wide), None, None, None);
    right.change_current_state(None, None, None, Some((1200, 0).into()));
    assert_eq!(
        drawn(&s),
        vec![prect(950, 10, 100, 100)],
        "the cut follows the output's new size"
    );
    left.change_current_state(None, None, None, Some((-200, 0).into()));
    assert_eq!(drawn(&s), vec![prect(950, 10, 50, 100)], "and its move");
    right.change_current_state(None, None, None, Some((1000, 0).into()));
    s.watch();
    s.set_kept_on(t, None);
    assert_eq!(
        s.watched(),
        [left.clone(), right.clone()],
        "letting go of the output shows the part past it"
    );
    assert_eq!(s.outputs_of(t), vec![left, right]);
}

#[test]
fn opaque_region_is_reported_in_whole_physical_pixels() {
    let mut s = TestScene::new();
    let root = s.root();
    let b = s.buffer_create(root);
    s.buffer_set_canvas(b, &[0; 100], 10, 10);
    s.set_position(b, 1, 0);
    s.buffer_set_opaque_region(b, vec![rect(1, 1, 8, 8), rect(-5, -5, 6, 6)]);
    let v = View::new(rect(0, 0, 100, 100), 1.5);
    let els = s.render_elements(&mut TestRenderer, &v);
    // At x = 1.5 physical the element starts at 2; (1,1)-(9,9) is
    // (3.0,1.5)-(15.0,13.5), whole pixels (3,2)-(15,13), so (1,2) 12x11.
    // The second rect is clipped to (0,0) 1x1: (1.5,0)-(3,1.5) gives
    // (2,0)-(3,1), so (0,0) 1x1.
    let opaque: Vec<_> = els[0].opaque_regions(v.scale).into_iter().collect();
    assert_eq!(opaque, vec![prect(1, 2, 12, 11), prect(0, 0, 1, 1)]);
    s.set_opacity(b, 0.9);
    let els = s.render_elements(&mut TestRenderer, &v);
    assert!(
        els[0].opaque_regions(v.scale).into_iter().next().is_none(),
        "translucent hides nothing"
    );
}

#[test]
fn an_opaque_buffer_is_opaque_whole_at_any_size() {
    let mut s = TestScene::new();
    let root = s.root();
    let b = s.buffer_create(root);
    s.buffer_set_opaque(b);
    s.buffer_set_canvas(b, &[0; 100], 10, 10);
    let v = View::new(rect(0, 0, 100, 100), 2.0);
    for (dest, size) in [(None, 20), (Some((25, 25).into()), 50)] {
        s.buffer_set_dest_size(b, dest);
        let els = s.render_elements(&mut TestRenderer, &v);
        let opaque: Vec<_> = els[0].opaque_regions(v.scale).into_iter().collect();
        assert_eq!(opaque, vec![prect(0, 0, size, size)]);
    }
}

struct Square(Id);

impl CustomNode<TestRenderer> for Square {
    fn size(&self) -> Size<i32, Logical> {
        (30, 30).into()
    }
    fn elements(
        &self,
        _: &mut TestRenderer,
        location: Point<f64, Physical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Vec<CustomElement<TestRenderer>> {
        let geo = Rectangle::new(
            location.to_i32_round(),
            Size::from((30, 30)).to_physical_precise_round(scale),
        );
        let e = SolidColorRenderElement::new(
            self.0.clone(),
            geo,
            0usize,
            Color32F::from(RED) * alpha,
            Kind::Unspecified,
        );
        vec![CustomElement::new(e)]
    }
}

#[test]
fn a_custom_node_renders_and_hits_like_a_leaf() {
    let mut s = TestScene::new();
    let root = s.root();
    let below = s.rect_create(root, (100, 100), RED);
    let id = Id::new();
    let c = s.custom_create(root, Box::new(Square(id.clone())));
    s.set_position(c, 10, 10);
    s.set_opacity(c, 0.5);
    let els = s.render_elements(&mut TestRenderer, &view(100, 100));
    assert_eq!(els[0].id(), &id);
    assert_eq!(els[0].geometry(Scale::from(1.0)), prect(10, 10, 30, 30));
    assert_eq!(els[0].alpha(), 0.5);
    assert_eq!(s.node_at(root, pt(15.0, 15.0)).unwrap().node, c.node());
    s.set_input(c, Input::Passthrough);
    assert_eq!(s.node_at(root, pt(15.0, 15.0)).unwrap().node, below.node());
    assert_eq!(s.as_custom(c.node()), Some(c));
    assert_eq!(s.custom(c).map(|n| n.size()), Some((30, 30).into()));
}

#[test]
fn the_backdrop_leaves_out_the_marked_subtrees_and_custom_nodes() {
    let mut s = TestScene::new();
    let root = s.root();
    s.rect_create(root, (100, 100), RED);
    let chrome = s.tree_create(root);
    let frame = s.rect_create(chrome, (50, 50), RED);
    s.custom_create(root, Box::new(Square(Id::new())));
    s.set_in_backdrop(chrome, false);
    assert!(!s.in_backdrop(chrome));
    assert!(s.in_backdrop(frame), "the flag is the subtree's own");
    let ids = |els: Vec<SceneElement<TestRenderer>>| -> Vec<Id> {
        els.iter().map(|e| e.id().clone()).collect()
    };
    let full = ids(s.render_elements(&mut TestRenderer, &view(100, 100)));
    assert_eq!(full.len(), 3, "the screen draws all three");
    let back = ids(s.backdrop_elements(&mut TestRenderer, &view(100, 100)));
    assert_eq!(back.len(), 1, "only the wallpaper: {back:?}");
    assert_eq!(back[0], full[2], "with the screen's Id");
    s.set_in_backdrop(chrome, true);
    let back = s.backdrop_elements(&mut TestRenderer, &view(100, 100));
    assert_eq!(back.len(), 2, "the frame is back, the custom node never");
}

/// Two windows on a wallpaper under a popup layer, each window a tree
/// holding its chrome (left out of the backdrop: glass and a frame) and
/// a client. Ids: the wallpaper, the lower window's frame and client, the
/// upper's, the popup.
struct Stack {
    s: TestScene,
    lower: crate::TreeId,
    upper: crate::TreeId,
    ids: [Id; 6],
}

fn stack() -> Stack {
    let mut s = TestScene::new();
    let root = s.root();
    let layer = s.tree_create(root);
    let wall = s.rect_create(layer, (100, 100), RED);
    let windows = s.tree_create(root);
    let window = |s: &mut TestScene, x: i32| {
        let tree = s.tree_create(windows);
        s.set_position(tree, x, 10);
        let chrome = s.tree_create(tree);
        s.set_in_backdrop(chrome, false);
        s.custom_create(chrome, Box::new(Square(Id::new())));
        let frame = s.rect_create(chrome, (40, 40), RED);
        let client = s.rect_create(tree, (30, 30), RED);
        s.set_position(client, 4, 4);
        (tree, frame, client)
    };
    let (lower, lower_frame, lower_client) = window(&mut s, 10);
    let (upper, upper_frame, upper_client) = window(&mut s, 30);
    let menus = s.tree_create(root);
    s.set_in_backdrop(menus, false);
    let popup = s.rect_create(menus, (10, 10), RED);
    s.set_position(popup, 85, 85);
    let ids = [
        wall,
        lower_frame,
        lower_client,
        upper_frame,
        upper_client,
        popup,
    ]
    .map(|r| rect_id(&s, r));
    Stack {
        s,
        lower,
        upper,
        ids,
    }
}

#[test]
fn what_lies_below_a_subtree_keeps_the_chrome_and_leaves_out_the_glass() {
    let Stack {
        s,
        lower,
        upper,
        ids,
    } = stack();
    let [wall, lower_frame, lower_client, ..] = ids;
    let below = |node| -> Vec<Id> {
        s.elements_below(&mut TestRenderer, node, &view(100, 100))
            .iter()
            .map(|e| e.id().clone())
            .collect()
    };
    assert_eq!(
        below(upper),
        vec![lower_client, lower_frame, wall.clone()],
        "the lower window with its frame and without its glass; nothing of the upper or above"
    );
    assert_eq!(
        below(lower),
        vec![wall],
        "only the wallpaper under the lower"
    );
}

#[test]
fn chrome_below_a_subtree_is_found_where_it_meets_an_area() {
    let Stack {
        mut s,
        lower,
        upper,
        ..
    } = stack();
    assert!(
        s.left_out_below(upper, rect(45, 20, 10, 10)),
        "the lower frame runs to x 50"
    );
    assert!(
        !s.left_out_below(upper, rect(60, 20, 10, 10)),
        "past the lower frame only the wallpaper"
    );
    assert!(
        !s.left_out_below(lower, rect(0, 0, 100, 100)),
        "nothing is left out under the lowest window"
    );
    s.set_enabled(lower, false);
    assert!(
        !s.left_out_below(upper, rect(45, 20, 10, 10)),
        "a hidden window is not there"
    );
}

struct Pond(Id);

impl CustomNode<TestRenderer> for Pond {
    fn size(&self) -> Size<i32, Logical> {
        (100, 100).into()
    }
    fn in_backdrop(&self) -> bool {
        true
    }
    fn elements(
        &self,
        r: &mut TestRenderer,
        location: Point<f64, Physical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Vec<CustomElement<TestRenderer>> {
        Square(self.0.clone()).elements(r, location, scale, alpha)
    }
}

#[test]
fn a_custom_node_may_ask_to_be_in_the_backdrop() {
    let mut s = TestScene::new();
    let root = s.root();
    let id = Id::new();
    s.custom_create(root, Box::new(Pond(id.clone())));
    s.custom_create(root, Box::new(Square(Id::new())));
    let back = s.backdrop_elements(&mut TestRenderer, &view(100, 100));
    assert_eq!(back.len(), 1, "the pond, not the glass");
    assert_eq!(back[0].id(), &id);
}

struct LowerGlass(Id);

impl CustomNode<TestRenderer> for LowerGlass {
    fn size(&self) -> Size<i32, Logical> {
        (30, 30).into()
    }
    fn in_backdrop_below(&self) -> bool {
        true
    }
    fn elements(
        &self,
        r: &mut TestRenderer,
        location: Point<f64, Physical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Vec<CustomElement<TestRenderer>> {
        Square(self.0.clone()).elements(r, location, scale, alpha)
    }
}

#[test]
fn glass_may_ask_to_lie_below_other_glass_and_stays_out_of_the_backdrop() {
    let mut s = TestScene::new();
    let root = s.root();
    s.rect_create(root, (100, 100), RED);
    let lower = s.tree_create(root);
    s.set_in_backdrop(lower, false);
    let id = Id::new();
    s.custom_create(lower, Box::new(LowerGlass(id.clone())));
    let upper = s.tree_create(root);
    s.custom_create(upper, Box::new(LowerGlass(Id::new())));
    let below: Vec<Id> = s
        .elements_below(&mut TestRenderer, upper, &view(100, 100))
        .iter()
        .map(|e| e.id().clone())
        .collect();
    assert_eq!(below.len(), 2, "the lower glass over the wallpaper");
    assert_eq!(below[0], id);
    assert!(s.left_out_below(upper, rect(0, 0, 10, 10)));
    s.set_in_backdrop(lower, true);
    let back = s.backdrop_elements(&mut TestRenderer, &view(100, 100));
    assert_eq!(back.len(), 1, "never in the backdrop itself");
}

/// Glass drawn only in the top 10 rows of its 30x30 node.
struct Band(Id);

impl CustomNode<TestRenderer> for Band {
    fn size(&self) -> Size<i32, Logical> {
        (30, 30).into()
    }

    fn in_backdrop_below(&self) -> bool {
        true
    }

    fn draws_in(&self, area: Rectangle<i32, Logical>) -> bool {
        area.overlaps(rect(0, 0, 30, 10))
    }

    fn elements(
        &self,
        r: &mut TestRenderer,
        location: Point<f64, Physical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Vec<CustomElement<TestRenderer>> {
        Square(self.0.clone()).elements(r, location, scale, alpha)
    }
}

#[test]
fn left_out_glass_counts_below_only_where_it_draws() {
    let mut s = TestScene::new();
    let root = s.root();
    s.rect_create(root, (100, 100), RED);
    let lower = s.tree_create(root);
    s.set_position(lower, 10, 10);
    s.set_in_backdrop(lower, false);
    s.custom_create(lower, Box::new(Band(Id::new())));
    let upper = s.tree_create(root);
    s.rect_create(upper, (50, 50), RED);
    assert!(
        s.left_out_below(upper, rect(0, 15, 50, 2)),
        "rows 15-16 cross the band at 10-19"
    );
    assert!(
        !s.left_out_below(upper, rect(0, 25, 50, 10)),
        "rows 25-34 lie in the node's size but under the band"
    );
}

/// Drives Smithay's damage tracker over a scene, one frame per call.
struct Tracker(OutputDamageTracker, View);

impl Tracker {
    fn new(w: i32, h: i32, scale: f64) -> Self {
        let size = Size::<i32, Logical>::from((w, h))
            .to_f64()
            .to_physical(scale)
            .to_i32_round();
        Tracker(
            OutputDamageTracker::new(size, scale, Transform::Normal),
            View::new(rect(0, 0, w, h), scale),
        )
    }

    fn frame(&mut self, s: &TestScene) -> Vec<Rectangle<i32, Physical>> {
        let els = s.render_elements(&mut TestRenderer, &self.1);
        let (damage, _) = self.0.damage_output(1, &els).unwrap();
        damage.cloned().unwrap_or_default()
    }
}

fn area(damage: &[Rectangle<i32, Physical>]) -> i64 {
    let mut seen: Vec<Rectangle<i32, Physical>> = Vec::new();
    let mut total = 0;
    for d in damage {
        let parts = Rectangle::subtract_rects_many([*d], seen.iter().copied());
        total += parts
            .iter()
            .map(|r| r.size.w as i64 * r.size.h as i64)
            .sum::<i64>();
        seen.push(*d);
    }
    total
}

fn covers_exactly(damage: &[Rectangle<i32, Physical>], want: &[Rectangle<i32, Physical>]) -> bool {
    let uncovered = want
        .iter()
        .flat_map(|w| Rectangle::subtract_rects_many([*w], damage.iter().copied()))
        .count();
    uncovered == 0 && area(damage) == area(want)
}

#[test]
fn an_unchanged_scene_has_no_damage() {
    let mut s = TestScene::new();
    let root = s.root();
    let r = s.rect_create(root, (10, 10), RED);
    s.set_position(r, 5, 5);
    let mut t = Tracker::new(100, 100, 1.0);
    assert!(
        covers_exactly(&t.frame(&s), &[prect(0, 0, 100, 100)]),
        "the first frame is whole"
    );
    assert!(t.frame(&s).is_empty());
    assert!(t.frame(&s).is_empty());
}

#[test]
fn moving_a_node_damages_its_old_and_new_place() {
    let mut s = TestScene::new();
    let root = s.root();
    let tree = s.tree_create(root);
    let r = s.rect_create(tree, (10, 10), HALF);
    s.set_position(r, 5, 5);
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    s.set_position(tree, 40, 0);
    let d = t.frame(&s);
    assert!(
        covers_exactly(&d, &[prect(5, 5, 10, 10), prect(45, 5, 10, 10)]),
        "{d:?}"
    );
}

#[test]
fn moving_damages_in_physical_pixels() {
    let mut s = TestScene::new();
    let root = s.root();
    let r = s.rect_create(root, (10, 10), HALF);
    let mut t = Tracker::new(100, 100, 2.0);
    t.frame(&s);
    s.set_position(r, 50, 0);
    let d = t.frame(&s);
    assert!(
        covers_exactly(&d, &[prect(0, 0, 20, 20), prect(100, 0, 20, 20)]),
        "{d:?}"
    );
}

#[test]
fn disabling_or_destroying_damages_the_place_it_left() {
    let mut s = TestScene::new();
    let root = s.root();
    let r = s.rect_create(root, (10, 10), HALF);
    s.set_position(r, 20, 30);
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    s.set_enabled(r, false);
    assert!(covers_exactly(&t.frame(&s), &[prect(20, 30, 10, 10)]));
    assert!(t.frame(&s).is_empty());
    s.set_enabled(r, true);
    assert!(covers_exactly(&t.frame(&s), &[prect(20, 30, 10, 10)]));
    s.destroy(r);
    assert!(covers_exactly(&t.frame(&s), &[prect(20, 30, 10, 10)]));
}

#[test]
fn a_new_canvas_damages_the_buffer() {
    let mut s = TestScene::new();
    let root = s.root();
    let b = s.buffer_create(root);
    s.set_position(b, 10, 10);
    s.buffer_set_canvas(b, &[0; 20 * 10], 20, 10);
    let mut t = Tracker::new(100, 100, 1.0);
    let id = s.render_elements(&mut TestRenderer, &t.1)[0].id().clone();
    t.frame(&s);
    s.buffer_set_canvas(b, &[1; 20 * 10], 20, 10);
    assert_eq!(
        s.render_elements(&mut TestRenderer, &t.1)[0].id(),
        &id,
        "same size keeps the Id"
    );
    assert!(covers_exactly(&t.frame(&s), &[prect(10, 10, 20, 10)]));
    assert!(t.frame(&s).is_empty());
    s.buffer_set_canvas(b, &[1; 30 * 10], 30, 10);
    assert!(
        covers_exactly(&t.frame(&s), &[prect(10, 10, 30, 10)]),
        "a wider canvas damages its new size"
    );
}

#[test]
fn a_canvas_prepared_on_another_thread_shows_its_pixels_and_damages_whole() {
    let mut s = TestScene::new();
    let root = s.root();
    let b = s.buffer_create(root);
    s.set_position(b, 10, 10);
    s.buffer_set_canvas(b, &[0; 20 * 10], 20, 10);
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    let pixels: Vec<u32> = (0..30 * 10).map(|i| 0xff00_0000 | i).collect();
    let shown = pixels.clone();
    let prepared = std::thread::spawn(move || crate::Prepared::new(&shown, 30, 10))
        .join()
        .unwrap();
    assert_eq!(prepared.size(), (30, 10));
    s.buffer_set_prepared(b, prepared);
    assert!(covers_exactly(&t.frame(&s), &[prect(10, 10, 30, 10)]));
    assert_eq!(
        s.buffer_set_canvas(b, &pixels, 30, 10),
        Rectangle::default(),
        "the same pixels set again change nothing"
    );
    let mut moved = pixels.clone();
    moved[4 * 30 + 6] = 0;
    assert_eq!(
        s.buffer_set_canvas(b, &moved, 30, 10),
        Rectangle::new((6, 4).into(), (1, 1).into())
    );
}

#[test]
fn a_redrawn_canvas_damages_only_the_box_around_its_changed_pixels() {
    let mut s = TestScene::new();
    let root = s.root();
    let b = s.buffer_create(root);
    s.set_position(b, 10, 10);
    let mut pixels = vec![0; 20 * 10];
    s.buffer_set_canvas(b, &pixels, 20, 10);
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    s.buffer_set_canvas(b, &pixels, 20, 10);
    assert!(t.frame(&s).is_empty(), "the same pixels damage nothing");
    pixels[2 * 20 + 3] = 1;
    pixels[5 * 20 + 7] = 1;
    s.buffer_set_canvas(b, &pixels, 20, 10);
    let d = t.frame(&s);
    assert!(covers_exactly(&d, &[prect(13, 12, 5, 4)]), "{d:?}");
}

#[test]
fn a_canvas_set_within_a_box_compares_and_damages_only_there() {
    let mut s = TestScene::new();
    let root = s.root();
    let b = s.buffer_create(root);
    s.set_position(b, 10, 10);
    let blank = vec![0; 20 * 10];
    assert_eq!(
        s.buffer_set_canvas(b, &blank, 20, 10),
        Rectangle::new((0, 0).into(), (20, 10).into()),
        "a new canvas changes whole"
    );
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    let mut caret = blank.clone();
    for y in 2..7 {
        caret[y * 20 + 4] = 1;
    }
    let changed = s.buffer_set_canvas(b, &caret, 20, 10);
    assert_eq!(changed, Rectangle::new((4, 2).into(), (1, 5).into()));
    t.frame(&s);
    let mut stray = blank.clone();
    stray[9 * 20 + 19] = 1;
    assert_eq!(
        s.buffer_set_canvas_within(b, &stray, 20, 10, changed),
        changed,
        "a pixel outside the box is not compared"
    );
    assert!(covers_exactly(&t.frame(&s), &[prect(14, 12, 1, 5)]));
    assert_eq!(
        s.buffer_set_canvas_within(b, &caret, 20, 10, Rectangle::default()),
        Rectangle::default(),
        "an empty box compares nothing"
    );
    assert!(t.frame(&s).is_empty());
}

#[test]
fn a_patch_changes_only_its_box_of_the_shown_canvas() {
    let mut s = TestScene::new();
    let root = s.root();
    let b = s.buffer_create(root);
    s.set_position(b, 10, 10);
    assert!(
        s.buffer_patch_canvas(b, (0, 0).into(), &[1; 4], 2)
            .is_empty(),
        "no canvas to patch"
    );
    let mut whole: Vec<u32> = (0..20 * 10).collect();
    s.buffer_set_canvas(b, &whole, 20, 10);
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    // 4x3 at (17, 8): its last column and row are past the canvas.
    let mut patch = vec![0; 4 * 3];
    for y in 0..2 {
        for x in 0..3 {
            patch[y * 4 + x] = whole[(8 + y) * 20 + 17 + x];
        }
    }
    let patched = |s: &mut TestScene, p: &[u32]| s.buffer_patch_canvas(b, (17, 8).into(), p, 4);
    assert!(patched(&mut s, &patch).is_empty(), "the pixels shown");
    assert!(t.frame(&s).is_empty());
    patch[4 + 1] = 7777;
    let one = Rectangle::new((18, 9).into(), (1, 1).into());
    assert_eq!(patched(&mut s, &patch), one);
    assert!(covers_exactly(&t.frame(&s), &[prect(28, 19, 1, 1)]));
    whole[9 * 20 + 18] = 7777;
    assert!(
        s.buffer_set_canvas(b, &whole, 20, 10).is_empty(),
        "every other pixel stayed"
    );
}

#[test]
fn a_canvas_set_within_two_boxes_damages_each_apart() {
    let mut s = TestScene::new();
    let root = s.root();
    let b = s.buffer_create(root);
    s.set_position(b, 10, 10);
    let blank = vec![0; 20 * 10];
    s.buffer_set_canvas(b, &blank, 20, 10);
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    let mut two = blank.clone();
    two[20 + 1] = 1;
    two[8 * 20 + 18] = 1;
    two[5 * 20 + 10] = 1;
    let boxes = [
        Rectangle::new((0, 0).into(), (4, 4).into()),
        Rectangle::new((16, 6).into(), (4, 4).into()),
    ];
    assert_eq!(
        s.buffer_set_canvas_in(b, &two, 20, 10, &boxes),
        [
            Rectangle::new((1, 1).into(), (1, 1).into()),
            Rectangle::new((18, 8).into(), (1, 1).into()),
        ],
        "the pixel between the boxes is not compared"
    );
    assert!(covers_exactly(
        &t.frame(&s),
        &[prect(11, 11, 1, 1), prect(28, 18, 1, 1)]
    ));
}

#[test]
fn a_new_texture_damages_whole_or_where_told() {
    let mut s = TestScene::new();
    let root = s.root();
    let b = s.buffer_create(root);
    s.buffer_set_texture(b, &TestRenderer, TestTexture((50, 50).into()));
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    s.buffer_set_texture(b, &TestRenderer, TestTexture((50, 50).into()));
    assert!(covers_exactly(&t.frame(&s), &[prect(0, 0, 50, 50)]));
    s.buffer_set_texture_with_damage(
        b,
        &TestRenderer,
        TestTexture((50, 50).into()),
        &[Rectangle::new((10, 20).into(), (5, 5).into())],
    );
    assert!(covers_exactly(&t.frame(&s), &[prect(10, 20, 5, 5)]));
    s.buffer_set_texture_with_damage(b, &TestRenderer, TestTexture((50, 50).into()), &[]);
    assert!(
        t.frame(&s).is_empty(),
        "a swap with no damage draws nothing"
    );
}

#[test]
fn opacity_colour_and_size_changes_damage_the_node() {
    let mut s = TestScene::new();
    let root = s.root();
    let r = s.rect_create(root, (10, 10), HALF);
    s.set_position(r, 50, 50);
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    s.set_opacity(r, 0.5);
    assert!(
        covers_exactly(&t.frame(&s), &[prect(50, 50, 10, 10)]),
        "opacity"
    );
    s.rect_set_color(r, [0.0, 0.0, 0.5, 0.5]);
    assert!(
        covers_exactly(&t.frame(&s), &[prect(50, 50, 10, 10)]),
        "colour"
    );
    s.rect_set_color(r, [0.0, 0.0, 0.5, 0.5]);
    assert!(t.frame(&s).is_empty(), "the same colour again");
    s.rect_set_size(r, (20, 10));
    assert!(
        covers_exactly(&t.frame(&s), &[prect(50, 50, 20, 10)]),
        "size"
    );
    assert_eq!(s.rect_size(r), Some((20, 10).into()));
    assert_eq!(s.rect_color(r), Some([0.0, 0.0, 0.5, 0.5]));
}

#[test]
fn source_box_and_dest_size_changes_damage_the_buffer() {
    let mut s = TestScene::new();
    let root = s.root();
    let b = s.buffer_create(root);
    s.buffer_set_canvas(b, &[0; 40 * 40], 40, 40);
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    s.buffer_set_source_box(
        b,
        Some(Rectangle::new((0.0, 0.0).into(), (20.0, 20.0).into())),
    );
    s.buffer_set_dest_size(b, Some((40, 40).into()));
    assert!(
        covers_exactly(&t.frame(&s), &[prect(0, 0, 40, 40)]),
        "same place, new crop"
    );
    s.buffer_set_dest_size(b, Some((10, 10).into()));
    assert!(
        covers_exactly(&t.frame(&s), &[prect(0, 0, 40, 40)]),
        "shrunk from 40x40"
    );
}

#[test]
fn restacking_overlapping_nodes_damages_them() {
    let mut s = TestScene::new();
    let root = s.root();
    let a = s.rect_create(root, (20, 20), HALF);
    let b = s.rect_create(root, (20, 20), HALF);
    s.set_position(b, 10, 10);
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    s.raise_to_top(a);
    let d = t.frame(&s);
    assert!(!d.is_empty());
    let bbox = d.iter().copied().reduce(|x, y| x.merge(y)).unwrap();
    assert!(prect(0, 0, 30, 30).contains_rect(bbox), "{d:?}");
}

#[test]
fn a_node_appearing_raised_or_hidden_damages_its_own_place_alone() {
    let mut s = TestScene::new();
    let root = s.root();
    let menu = s.rect_create(root, (10, 20), HALF);
    s.set_position(menu, 70, 10);
    let _wallpaper = s.rect_create(root, (100, 100), RED);
    for x in [0, 25] {
        let window = s.rect_create(root, (30, 30), HALF);
        s.set_position(window, x, 0);
    }
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    for show in [true, false] {
        if show {
            s.raise_to_top(menu);
        }
        s.set_enabled(menu, show);
        let d = t.frame(&s);
        assert!(
            covers_exactly(&d, &[prect(70, 10, 10, 20)]),
            "{show}: {d:?}"
        );
    }
}

#[test]
fn hoisting_a_node_and_ending_it_damage_the_node() {
    let mut s = TestScene::new();
    let root = s.root();
    let windows = s.tree_create(root);
    let on_top = s.tree_create(root);
    let a = s.rect_create(windows, (20, 20), HALF);
    let b = s.rect_create(windows, (20, 20), HALF);
    s.set_position(b, 10, 10);
    let far = s.rect_create(on_top, (10, 10), HALF);
    s.set_position(far, 80, 80);
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    s.set_hoist(on_top, vec![a.into()]);
    let d = t.frame(&s);
    let covered = |d: &[Rectangle<i32, Physical>]| {
        Rectangle::subtract_rects_many([prect(0, 0, 20, 20)], d.iter().copied()).is_empty()
    };
    assert!(covered(&d), "the hoisted node redraws: {d:?}");
    assert!(t.frame(&s).is_empty(), "a held hoist draws as it did");
    s.set_hoist(on_top, vec![]);
    let d = t.frame(&s);
    assert!(covered(&d), "ending the hoist redraws it: {d:?}");
}

#[test]
fn an_opaque_node_hides_damage_beneath_it() {
    let mut s = TestScene::new();
    let root = s.root();
    let under = s.rect_create(root, (10, 10), HALF);
    let cover = s.rect_create(root, (50, 50), RED);
    let _ = cover;
    let mut t = Tracker::new(100, 100, 1.0);
    t.frame(&s);
    s.rect_set_color(under, [0.0, 0.5, 0.0, 0.5]);
    assert!(
        t.frame(&s).is_empty(),
        "an opaque rect above covers the change"
    );
}

#[test]
fn a_shared_buffer_draws_the_same_canvas_under_its_own_id_and_a_set_replaces_the_share() {
    let mut s = TestScene::new();
    let root = s.root();
    let from = s.buffer_create(root);
    s.buffer_set_canvas(from, &[0xff00_0000; 4 * 2], 4, 2);
    let b = s.buffer_create(root);
    s.buffer_share(b, from);
    assert_eq!(s.buffer_size(b), Some((4, 2).into()));
    let commits = |s: &TestScene| -> Vec<(Id, CommitCounter)> {
        (s.render_elements(&mut TestRenderer, &view(100, 100)).iter())
            .map(|e| (e.id().clone(), e.current_commit()))
            .collect()
    };
    let before = commits(&s);
    assert_eq!(before.len(), 2);
    assert_ne!(before[0].0, before[1].0, "two Ids on one output");

    s.buffer_set_canvas(from, &[0xffff_ffff; 4 * 2], 4, 2);
    let changed = commits(&s);
    assert_ne!(
        changed[0].1, before[0].1,
        "the share shows the change in place"
    );
    assert_ne!(changed[1].1, before[1].1);

    s.buffer_set_canvas(b, &[0xff00_ff00; 4 * 2], 4, 2);
    let after = commits(&s);
    assert_eq!(after[1], changed[1], "the source keeps its pixels");
    assert_ne!(
        after[0].0, changed[0].0,
        "the replaced share has the canvas's own Id"
    );
}

#[test]
fn at_a_fractional_scale_each_device_pixel_hits_the_leaf_drawn_there_at_a_point_inside_it() {
    let mut s = TestScene::new();
    let o = output("O", 0, 0, 150, 150, 1.5);
    s.add_output(&o);
    let root = s.root();
    s.rect_create(root, (100, 100), RED);
    let t = s.tree_create(root);
    s.set_position(t, 11, 3);
    s.set_clip(t, Some(rect(0, 0, 9, 20)));
    let left = s.rect_create(t, (3, 20), RED);
    let right = s.rect_create(t, (9, 20), RED);
    s.set_position(right, 3, 0);
    let view = View::of(&o).unwrap();
    let elements = s.render_elements(&mut TestRenderer, &view);
    let leaves = s.leaves_in(view.area);
    assert_eq!(leaves.len(), elements.len(), "one element a leaf");
    for k in 10..40 {
        let drawn = (elements.iter().zip(&leaves))
            .find(|(e, _)| e.geometry(view.scale).contains((k, 10)))
            .map(|(_, &n)| n);
        for f in [0.1, 0.5, 0.9] {
            let p = Point::<f64, Physical>::from((f64::from(k) + f, 10.5)).to_logical(view.scale);
            let h = s.node_at(root, p).unwrap();
            assert_eq!(Some(h.node), drawn, "device pixel {k} + {f}");
            let r = s.extents(h.node).unwrap();
            assert!(
                r.to_f64().contains(h.at),
                "{:?} is inside the leaf's {r:?}",
                h.at
            );
        }
    }
    assert!([left, right].iter().all(|r| leaves.contains(&r.node())));
}

#[test]
fn an_opaque_region_covers_a_surface_only_whole() {
    use crate::grid::covers;
    let r = |x, y, w, h| Rectangle::<i32, Logical>::new((x, y).into(), (w, h).into());
    let size = (100, 50).into();
    assert!(
        covers(Some(&[r(0, 0, 100, 50)]), size),
        "one rect over the surface covers it"
    );
    assert!(
        covers(Some(&[r(0, 0, 100, 20), r(0, 20, 100, 30)]), size),
        "two rects tiling the surface cover it"
    );
    assert!(
        !covers(Some(&[r(0, 0, 100, 49)]), size),
        "a row left out is not covered"
    );
    assert!(!covers(None, size), "no opaque region covers nothing");
}

#[test]
fn only_the_screen_render_offers_a_fully_opaque_surface_to_the_planes() {
    use crate::render::{Mode, surface_kind};
    let anchor = TestScene::new().root().node();
    let passed = Cell::new(false);
    let below = Mode::Below {
        anchor,
        passed: &passed,
    };
    let mut on = view(100, 100);
    on.scanout = true;
    let off = view(100, 100);
    assert!(Mode::Screen.offers_planes(&on));
    assert!(
        !Mode::Screen.offers_planes(&off),
        "a view that does not ask"
    );
    for mode in [Mode::Picture, Mode::Backdrop, below] {
        assert!(
            !mode.offers_planes(&on),
            "pictures and backdrops never offer"
        );
    }
    assert_eq!(surface_kind(true, 1.0), Kind::ScanoutCandidate);
    assert_eq!(
        surface_kind(true, 0.5),
        Kind::Unspecified,
        "a faded surface"
    );
    assert_eq!(surface_kind(false, 1.0), Kind::Unspecified);
}

#[test]
fn only_rgb_buffers_go_to_a_plane() {
    use crate::plane_format;
    for rgb in [
        Fourcc::Xrgb8888,
        Fourcc::Argb8888,
        Fourcc::Xrgb2101010,
        Fourcc::Abgr16161616f,
    ] {
        assert!(plane_format(rgb), "{rgb:?} scans as drawn");
    }
    for yuv in [Fourcc::Nv12, Fourcc::Yuv420, Fourcc::P010, Fourcc::Yuyv] {
        assert!(!plane_format(yuv), "{yuv:?} stays in the frame");
    }
}
