//! Client surfaces in a scene, with a real client: hit testing through the
//! surface's input region, `wl_surface.enter`/`leave` as the node moves,
//! hides and goes, and frame callbacks only from the primary output.

use std::{
    cell::Cell,
    io::Write,
    os::{fd::AsFd, unix::net::UnixStream},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use reprisescene::{Scene, SceneElement, View, tree_walks};
use smithay::{
    backend::renderer::{
        element::{Element, Id, RenderElementStates},
        test::DummyRenderer,
        utils::on_commit_buffer_handler,
    },
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::wayland_server::{
        Client, Display,
        backend::{ClientData, ClientId, DisconnectReason},
        protocol::{wl_buffer, wl_surface::WlSurface},
    },
    utils::{Physical, Point, Rectangle, Transform},
    wayland::{
        buffer::BufferHandler,
        compositor::{CompositorClientState, CompositorHandler, CompositorState, with_states},
        fractional_scale::with_fractional_scale,
        output::OutputHandler,
        shm::{ShmHandler, ShmState},
    },
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop,
    protocol::{
        wl_buffer::WlBuffer, wl_callback, wl_compositor::WlCompositor, wl_output::WlOutput,
        wl_region::WlRegion, wl_registry, wl_shm, wl_shm::WlShm, wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor, wl_subsurface::WlSubsurface, wl_surface,
    },
};

struct Server {
    compositor: CompositorState,
    shm: ShmState,
    surfaces: Vec<WlSurface>,
}

#[derive(Default)]
struct ClientState {
    compositor: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}

impl CompositorHandler for Server {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor
    }
    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        &client.get_data::<ClientState>().unwrap().compositor
    }
    fn new_surface(&mut self, surface: &WlSurface) {
        self.surfaces.push(surface.clone());
    }
    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
    }
}

impl BufferHandler for Server {
    fn buffer_destroyed(&mut self, _: &wl_buffer::WlBuffer) {}
}

impl ShmHandler for Server {
    fn shm_state(&self) -> &ShmState {
        &self.shm
    }
}

impl OutputHandler for Server {}

smithay::delegate_dispatch2!(Server);

#[derive(Default)]
struct Peer {
    compositor: Option<WlCompositor>,
    subcompositor: Option<WlSubcompositor>,
    shm: Option<WlShm>,
    outputs: Vec<WlOutput>,
    events: Vec<String>,
    /// Each `preferred_buffer_scale` heard.
    scales: Vec<i32>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Peer {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    state.compositor = Some(registry.bind(name, version.min(6), qh, ()))
                }
                "wl_subcompositor" => state.subcompositor = Some(registry.bind(name, 1, qh, ())),
                "wl_shm" => state.shm = Some(registry.bind(name, 1, qh, ())),
                "wl_output" => state
                    .outputs
                    .push(registry.bind(name, version.min(4), qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for Peer {
    fn event(
        state: &mut Self,
        _: &wl_surface::WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let name =
            |o: &WlOutput, s: &Self| ["L", "R"][s.outputs.iter().position(|x| x == o).unwrap()];
        match event {
            wl_surface::Event::Enter { output } => {
                state.events.push(format!("enter {}", name(&output, state)))
            }
            wl_surface::Event::Leave { output } => {
                state.events.push(format!("leave {}", name(&output, state)))
            }
            wl_surface::Event::PreferredBufferScale { factor } => state.scales.push(factor),
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Peer {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.events.push("frame".into());
        }
    }
}

delegate_noop!(Peer: ignore WlCompositor);
delegate_noop!(Peer: ignore WlSubcompositor);
delegate_noop!(Peer: ignore WlSubsurface);
delegate_noop!(Peer: ignore WlShm);
delegate_noop!(Peer: ignore WlShmPool);
delegate_noop!(Peer: ignore WlBuffer);
delegate_noop!(Peer: WlRegion);
delegate_noop!(Peer: ignore WlOutput);

struct World {
    display: Display<Server>,
    server: Server,
    conn: Connection,
    queue: EventQueue<Peer>,
    peer: Peer,
    client_surface: Option<wl_surface::WlSurface>,
    left: Output,
    right: Output,
}

fn output(name: &str, x: i32) -> Output {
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
        size: (100, 100).into(),
        refresh: 60_000,
    };
    o.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        None,
        Some((x, 0).into()),
    );
    o.set_preferred(mode);
    o
}

impl World {
    fn new() -> World {
        let display = Display::<Server>::new().unwrap();
        let dh = display.handle();
        let server = Server {
            compositor: CompositorState::new_v6::<Server>(&dh),
            shm: ShmState::new::<Server>(&dh, vec![]),
            surfaces: Vec::new(),
        };
        let left = output("L", 0);
        let right = output("R", 100);
        left.create_global::<Server>(&dh);
        right.create_global::<Server>(&dh);
        let (a, b) = UnixStream::pair().unwrap();
        a.set_nonblocking(true).unwrap();
        b.set_nonblocking(true).unwrap();
        dh.clone()
            .insert_client(a, Arc::new(ClientState::default()))
            .unwrap();
        let conn = Connection::from_socket(b).unwrap();
        let queue = conn.new_event_queue();
        conn.display().get_registry(&queue.handle(), ());
        let mut w = World {
            display,
            server,
            conn,
            queue,
            peer: Peer::default(),
            client_surface: None,
            left,
            right,
        };
        w.pump();
        assert!(w.peer.compositor.is_some() && w.peer.shm.is_some() && w.peer.outputs.len() == 2);
        w
    }

    fn pump(&mut self) {
        for _ in 0..4 {
            self.conn.flush().unwrap();
            self.display.dispatch_clients(&mut self.server).unwrap();
            self.display.flush_clients().unwrap();
            if let Some(guard) = self.conn.prepare_read() {
                let _ = guard.read();
            }
            self.queue.dispatch_pending(&mut self.peer).unwrap();
        }
    }

    fn surface(&mut self) -> WlSurface {
        let qh = self.queue.handle();
        let compositor = self.peer.compositor.clone().unwrap();
        let surface = compositor.create_surface(&qh, ());
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&[0xff; 40 * 40 * 4]).unwrap();
        let pool = self
            .peer
            .shm
            .as_ref()
            .unwrap()
            .create_pool(file.as_fd(), 40 * 40 * 4, &qh, ());
        let buffer = pool.create_buffer(0, 40, 40, 160, wl_shm::Format::Argb8888, &qh, ());
        let region = compositor.create_region(&qh, ());
        region.add(0, 0, 20, 40);
        surface.attach(Some(&buffer), 0, 0);
        surface.set_input_region(Some(&region));
        surface.frame(&qh, ());
        surface.commit();
        self.client_surface = Some(surface);
        self.pump();
        self.server.surfaces.last().cloned().unwrap()
    }

    /// A 100x100 surface whose buffer is in `format`, with `opaque` as its opaque region; not
    /// the surface [`World::request_frame`] asks frames for.
    fn cover(&mut self, format: wl_shm::Format, opaque: Option<(i32, i32, i32, i32)>) -> WlSurface {
        self.cover_surface(format, opaque).1
    }

    /// [`World::cover`]'s surface, client side and server side.
    fn cover_surface(
        &mut self,
        format: wl_shm::Format,
        opaque: Option<(i32, i32, i32, i32)>,
    ) -> (wl_surface::WlSurface, WlSurface) {
        let qh = self.queue.handle();
        let compositor = self.peer.compositor.clone().unwrap();
        let surface = compositor.create_surface(&qh, ());
        let buffer = self.buffer(format);
        if let Some((x, y, w, h)) = opaque {
            let region = compositor.create_region(&qh, ());
            region.add(x, y, w, h);
            surface.set_opaque_region(Some(&region));
        }
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        self.pump();
        (surface, self.server.surfaces.last().cloned().unwrap())
    }

    /// A `w`x`h` surface with a buffer and no input region, client side and server side; a
    /// desynchronized subsurface of `parent` at `at` if given, placed below it if `below`.
    fn sized(
        &mut self,
        (w, h): (i32, i32),
        parent: Option<(&wl_surface::WlSurface, (i32, i32), bool)>,
    ) -> (wl_surface::WlSurface, WlSurface) {
        let qh = self.queue.handle();
        let surface = self
            .peer
            .compositor
            .clone()
            .unwrap()
            .create_surface(&qh, ());
        if let Some((parent, (x, y), below)) = parent {
            let sub = self.peer.subcompositor.clone().unwrap();
            let sub = sub.get_subsurface(&surface, parent, &qh, ());
            sub.set_position(x, y);
            sub.set_desync();
            if below {
                sub.place_below(parent);
            }
        }
        let len = (w * h * 4) as usize;
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&vec![0xff; len]).unwrap();
        let shm = self.peer.shm.as_ref().unwrap();
        let pool = shm.create_pool(file.as_fd(), len as i32, &qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, &qh, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        if let Some((parent, ..)) = parent {
            parent.commit();
        }
        self.pump();
        let server = self.server.surfaces.last().cloned().unwrap();
        (surface, server)
    }

    /// A 100x100 shm buffer in `format`.
    fn buffer(&mut self, format: wl_shm::Format) -> WlBuffer {
        let qh = self.queue.handle();
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&[0x80; 100 * 100 * 4]).unwrap();
        let shm = self.peer.shm.as_ref().unwrap();
        let pool = shm.create_pool(file.as_fd(), 100 * 100 * 4, &qh, ());
        pool.create_buffer(0, 100, 100, 400, format, &qh, ())
    }

    /// Commit a new ARGB buffer on `surface` with `opaque` as its opaque region: the region
    /// applies with a buffer.
    fn set_opaque(
        &mut self,
        surface: &wl_surface::WlSurface,
        opaque: Option<(i32, i32, i32, i32)>,
    ) {
        let qh = self.queue.handle();
        let compositor = self.peer.compositor.clone().unwrap();
        let region = opaque.map(|(x, y, w, h)| {
            let r = compositor.create_region(&qh, ());
            r.add(x, y, w, h);
            r
        });
        surface.set_opaque_region(region.as_ref());
        let buffer = self.buffer(wl_shm::Format::Argb8888);
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        self.pump();
    }

    fn request_frame(&mut self) {
        let surface = self.client_surface.clone().unwrap();
        surface.frame(&self.queue.handle(), ());
        surface.commit();
        self.pump();
    }

    fn rendered(&mut self, scene: &mut Scene<DummyRenderer>) -> Vec<String> {
        let none = RenderElementStates::default();
        let pass = scene.surface_pass(&self.left);
        scene.update_surfaces(&pass, &none);
        let pass = scene.surface_pass(&self.right);
        scene.update_surfaces(&pass, &none);
        self.events()
    }

    fn events(&mut self) -> Vec<String> {
        self.pump();
        std::mem::take(&mut self.peer.events)
    }
}

fn pt(x: f64, y: f64) -> Point<f64, smithay::utils::Logical> {
    Point::from((x, y))
}

#[test]
fn a_surface_takes_the_pointer_only_in_its_input_region() {
    let mut w = World::new();
    let surface = w.surface();
    let mut scene = Scene::<DummyRenderer>::new();
    let root = scene.root();
    let desktop = scene.rect_create(root, (200, 100), [0.0, 0.0, 0.0, 1.0]);
    let t = scene.tree_create(root);
    scene.set_position(t, 60, 0);
    let s = scene.surface_create(t, surface.clone());
    scene.set_position(s, 10, 10);
    assert_eq!(
        scene.extents(s),
        Some(smithay::utils::Rectangle::new(
            (70, 10).into(),
            (40, 40).into()
        ))
    );
    let hit = scene.node_at(root, pt(75.5, 20.0)).unwrap();
    assert_eq!(hit.node, s.node());
    assert_eq!(hit.surface.as_ref(), Some(&surface));
    assert_eq!(hit.local, pt(5.5, 10.0));
    assert_eq!(
        scene.node_at(root, pt(95.0, 20.0)).unwrap().node,
        desktop.node(),
        "right of the input region"
    );
    scene.set_input(s, reprisescene::Input::Passthrough);
    assert_eq!(
        scene.node_at(root, pt(75.0, 20.0)).unwrap().node,
        desktop.node()
    );
    assert_eq!(scene.surface(s), Some(&surface));
    let view = View::new(
        smithay::utils::Rectangle::new((50, 0).into(), (100, 100).into()),
        2.0,
    );
    let els = scene.render_elements(&mut DummyRenderer, &view);
    assert!(
        matches!(els[0], SceneElement::Surface(_)),
        "the surface is in front"
    );
    assert!(matches!(els[1], SceneElement::Solid(_)));
    assert_eq!(els[0].id(), &Id::from(&surface));
    assert_eq!(
        els[0].geometry(view.scale),
        Rectangle::new((40, 20).into(), (80, 80).into())
    );
}

#[test]
fn a_surface_enters_and_leaves_outputs_as_it_moves_hides_and_goes() {
    let mut w = World::new();
    let surface = w.surface();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&w.left);
    scene.add_output(&w.right);
    let s = scene.surface_create(scene.root(), surface);
    scene.set_position(s, 70, 10);
    assert_eq!(w.rendered(&mut scene), ["enter L", "enter R"]);
    assert_eq!(w.rendered(&mut scene), [] as [String; 0], "no repeats");
    scene.set_position(s, 150, 10);
    assert_eq!(w.rendered(&mut scene), ["leave L"]);
    scene.set_enabled(s, false);
    assert_eq!(w.rendered(&mut scene), ["leave R"]);
    scene.set_enabled(s, true);
    assert_eq!(w.rendered(&mut scene), ["enter R"]);
    scene.destroy(s);
    assert_eq!(w.events(), ["leave R"], "destroying the node leaves");
}

/// How many surfaces `o` holds as entered. Its `Debug` form is the only way to read them.
fn entered(o: &Output) -> usize {
    format!("{o:?}").matches("wl_surface@").count()
}

#[test]
fn a_surface_destroyed_before_its_node_leaves_its_outputs_with_the_node() {
    let mut w = World::new();
    let surface = w.surface();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&w.left);
    scene.add_output(&w.right);
    let s = scene.surface_create(scene.root(), surface);
    scene.set_position(s, 70, 10);
    assert_eq!(w.rendered(&mut scene), ["enter L", "enter R"]);
    assert_eq!((entered(&w.left), entered(&w.right)), (1, 1));
    w.client_surface.take().unwrap().destroy();
    w.pump();
    scene.remove_output(&w.right);
    assert_eq!((entered(&w.left), entered(&w.right)), (1, 0));
    scene.destroy(s);
    assert_eq!((entered(&w.left), entered(&w.right)), (0, 0));
}

#[test]
fn a_surface_node_is_found_by_its_surface() {
    let mut w = World::new();
    let a = w.surface();
    let b = w.surface();
    let mut scene = Scene::<DummyRenderer>::new();
    let t = scene.tree_create(scene.root());
    let s = scene.surface_create(t, a.clone());
    assert_eq!(scene.surface_node(&a), Some(s));
    assert_eq!(scene.surface_node(&b), None, "b has no node");
    scene.destroy(s);
    assert_eq!(scene.surface_node(&a), None, "its node is gone");
}

#[test]
fn a_surface_is_shown_by_the_outputs_it_overlaps_and_those_it_was_last_drawn_on() {
    let mut w = World::new();
    let surface = w.surface();
    let other = w.surface();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&w.left);
    scene.add_output(&w.right);
    assert_eq!(scene.outputs_showing(&surface), None, "no node shows it");
    let s = scene.surface_create(scene.root(), surface.clone());
    scene.set_position(s, 10, 10);
    w.rendered(&mut scene);
    assert_eq!(scene.outputs_showing(&surface), Some(vec![w.left.clone()]));
    scene.set_position(s, 150, 10);
    assert_eq!(
        scene.outputs_showing(&surface),
        Some(vec![w.right.clone(), w.left.clone()]),
        "the left output still shows its old place"
    );
    w.rendered(&mut scene);
    assert_eq!(scene.outputs_showing(&surface), Some(vec![w.right.clone()]));
    scene.set_enabled(s, false);
    w.rendered(&mut scene);
    assert_eq!(scene.outputs_showing(&surface), Some(vec![]), "hidden");
    assert_eq!(scene.outputs_showing(&other), None);
}

/// A watch over hiding a tree whose surface `gone` emptied after the right output drew it: the
/// outputs it reports.
fn watched_outputs_after(gone: impl FnOnce(&mut World, wl_surface::WlSurface)) -> Vec<String> {
    let mut w = World::new();
    let surface = w.surface();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&w.left);
    scene.add_output(&w.right);
    let t = scene.tree_create(scene.root());
    let s = scene.surface_create(t, surface);
    scene.set_position(s, 150, 10);
    assert_eq!(w.rendered(&mut scene), ["enter R"]);
    let client = w.client_surface.clone().unwrap();
    gone(&mut w, client);
    assert_eq!(scene.extents(s), None, "its client state is gone");
    assert!(scene.watch());
    scene.set_enabled(t, false);
    scene.watched().iter().map(|o| o.name()).collect()
}

#[test]
fn a_watch_sees_a_surface_that_dropped_its_buffer_where_it_was_drawn() {
    let seen = watched_outputs_after(|w, s| {
        s.attach(None, 0, 0);
        s.commit();
        w.pump();
    });
    assert_eq!(seen, ["R"]);
}

#[test]
fn a_watch_sees_a_destroyed_surface_where_it_was_drawn() {
    let seen = watched_outputs_after(|w, s| {
        s.destroy();
        w.pump();
    });
    assert_eq!(seen, ["R"]);
}

#[test]
fn a_surface_hidden_on_an_output_is_not_shown_by_it_and_takes_no_frames_from_it() {
    let mut w = World::new();
    let surface = w.surface();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&w.left);
    scene.add_output(&w.right);
    let t = scene.tree_create(scene.root());
    let s = scene.surface_create(t, surface.clone());
    scene.set_position(s, 70, 10);
    assert_eq!(w.rendered(&mut scene), ["enter L", "enter R"]);
    scene.set_hidden_in(t, Some(Rectangle::new((0, 0).into(), (100, 100).into())));
    assert_eq!(
        scene.outputs_showing(&surface),
        Some(vec![w.right.clone()]),
        "the left output drew it last frame but draws it no more"
    );
    assert_eq!(scene.outputs_of(s), vec![w.right.clone()]);
    assert_eq!(scene.primary_output(s), Some(w.right.clone()));
    assert_eq!(
        w.rendered(&mut scene),
        [] as [String; 0],
        "it stays on both outputs"
    );
    let at = Duration::from_millis(16);
    scene.send_frames(&scene.surface_pass(&w.left), at, None);
    assert_eq!(w.events(), [] as [String; 0], "no frame from the left");
    scene.send_frames(&scene.surface_pass(&w.right), at, None);
    assert_eq!(w.events(), ["frame"]);
    scene.set_hidden_in(t, None);
    assert_eq!(
        scene.outputs_showing(&surface),
        Some(vec![w.left.clone(), w.right.clone()])
    );
    assert_eq!(scene.primary_output(s), Some(w.left.clone()));
}

/// A custom node drawing nothing, standing in for glass.
struct Pane;

impl reprisescene::CustomNode<DummyRenderer> for Pane {
    fn size(&self) -> smithay::utils::Size<i32, smithay::utils::Logical> {
        (100, 100).into()
    }

    fn elements(
        &self,
        _: &mut DummyRenderer,
        _: Point<f64, Physical>,
        _: smithay::utils::Scale<f64>,
        _: f32,
    ) -> Vec<reprisescene::CustomElement<DummyRenderer>> {
        Vec::new()
    }
}

#[test]
fn a_surface_under_opaque_leaves_is_not_shown_by_that_output_and_takes_no_frames_from_it() {
    let mut w = World::new();
    let surface = w.surface();
    let (left, right) = (w.left.clone(), w.right.clone());
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    scene.add_output(&right);
    let root = scene.root();
    let s = scene.surface_create(root, surface.clone());
    scene.set_position(s, 10, 10);
    assert_eq!(w.rendered(&mut scene), ["enter L"]);
    let cover = scene.rect_create(root, (100, 100), [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(
        scene.outputs_showing(&surface),
        Some(vec![]),
        "under an opaque rect"
    );
    assert_eq!(
        scene.outputs_of(s),
        vec![left.clone()],
        "it still lies on the left output"
    );
    assert_eq!(scene.primary_output(s), None);
    assert_eq!(
        w.rendered(&mut scene),
        [] as [String; 0],
        "it stays entered"
    );
    scene.send_frames(&scene.surface_pass(&left), Duration::from_millis(16), None);
    assert_eq!(w.events(), [] as [String; 0], "no frame under the cover");

    let shown = Some(vec![left.clone()]);
    scene.set_opacity(cover, 0.9);
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "a cover drawn translucent"
    );
    scene.set_opacity(cover, 1.0);
    scene.rect_set_color(cover, [0.0, 0.0, 0.0, 0.5]);
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "a translucent colour"
    );
    scene.rect_set_color(cover, [0.0, 0.0, 0.0, 1.0]);
    scene.rect_set_size(cover, (49, 100));
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "a cover a pixel short"
    );
    scene.rect_set_size(cover, (100, 100));
    scene.raise_to_top(s);
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "raised above the cover"
    );
    scene.raise_to_top(cover);
    let glass = scene.custom_create(root, Box::new(Pane));
    scene.set_position(glass, 150, 0);
    assert_eq!(
        scene.outputs_showing(&surface),
        Some(vec![]),
        "glass on the other output"
    );
    scene.set_position(glass, 90, 90);
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "glass above on its output"
    );
    scene.destroy(glass);
    assert_eq!(scene.outputs_showing(&surface), Some(vec![]));

    scene.set_position(s, 70, 10);
    assert_eq!(scene.outputs_showing(&surface), Some(vec![right.clone()]));
    assert_eq!(
        scene.primary_output(s),
        Some(right.clone()),
        "the output that draws it"
    );
    scene.set_position(s, 10, 10);
    scene.set_enabled(cover, false);
    assert_eq!(scene.outputs_showing(&surface), shown);
    assert_eq!(scene.primary_output(s), Some(left.clone()));
    scene.send_frames(&scene.surface_pass(&left), Duration::from_millis(32), None);
    assert_eq!(
        w.events(),
        ["frame"],
        "the frame it asked for under the cover"
    );
}

/// Glass of `size` reading its rect grown by `grow` beneath it.
struct Reading {
    size: (i32, i32),
    grow: Rc<Cell<i32>>,
}

impl reprisescene::CustomNode<DummyRenderer> for Reading {
    fn size(&self) -> smithay::utils::Size<i32, smithay::utils::Logical> {
        self.size.into()
    }

    fn reads_beneath(&self, _: f64) -> Option<Vec<Rectangle<i32, smithay::utils::Logical>>> {
        let g = self.grow.get();
        let (w, h) = self.size;
        Some(vec![Rectangle::new(
            (-g, -g).into(),
            (w + 2 * g, h + 2 * g).into(),
        )])
    }

    fn elements(
        &self,
        _: &mut DummyRenderer,
        _: Point<f64, Physical>,
        _: smithay::utils::Scale<f64>,
        _: f32,
    ) -> Vec<reprisescene::CustomElement<DummyRenderer>> {
        Vec::new()
    }
}

#[test]
fn a_surface_under_opaque_leaves_is_covered_unless_glass_shown_or_read_reads_it() {
    let mut w = World::new();
    let surface = w.surface();
    let left = w.left.clone();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    let root = scene.root();
    let s = scene.surface_create(root, surface.clone());
    scene.set_position(s, 10, 10);
    let cover = scene.rect_create(root, (100, 100), [0.0, 0.0, 0.0, 1.0]);
    // Chrome: glass reads through it.
    scene.set_in_backdrop(cover, false);
    let (covered, shown) = (Some(vec![]), Some(vec![left.clone()]));
    let reading = |scene: &mut Scene<DummyRenderer>, size, at: (i32, i32), grow: &Rc<Cell<i32>>| {
        let n = scene.custom_create(
            root,
            Box::new(Reading {
                size,
                grow: grow.clone(),
            }),
        );
        scene.set_position(n, at.0, at.1);
        n
    };

    let bar_grow = Rc::new(Cell::new(10));
    let bar = reading(&mut scene, (100, 20), (0, 80), &bar_grow);
    assert_eq!(
        scene.outputs_showing(&surface),
        covered,
        "glass above whose reads end 20 px short"
    );
    bar_grow.set(35);
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "glass above reading 5 px of it"
    );
    bar_grow.set(10);

    let low_grow = Rc::new(Cell::new(25));
    let low = reading(&mut scene, (40, 5), (10, 60), &low_grow);
    scene.place_below(low, cover);
    assert_eq!(scene.unseen_on(&left), [low.into()], "nor glass reads it");
    assert_eq!(
        scene.outputs_showing(&surface),
        covered,
        "glass under the cover that no glass reads"
    );
    scene.set_position(low, 10, 72);
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "glass under the cover read by the glass above, reading it"
    );
    assert!(scene.unseen_on(&left).is_empty(), "the bar reads it");
    scene.destroy(low);
    scene.destroy(bar);

    scene.rect_set_size(cover, (100, 60));
    let beneath = reading(&mut scene, (100, 20), (0, 80), &bar_grow);
    scene.lower_to_bottom(beneath);
    assert_eq!(scene.outputs_showing(&surface), covered, "glass beneath");
    bar_grow.set(35);
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "glass beneath it reading it: its backdrop holds what lies above"
    );
    scene.set_in_backdrop(cover, true);
    assert_eq!(
        scene.outputs_showing(&surface),
        covered,
        "glass beneath it reading it through a cover its backdrop holds"
    );
    scene.destroy(beneath);
    let pane = scene.custom_create(root, Box::new(Pane));
    scene.lower_to_bottom(pane);
    assert_eq!(
        scene.outputs_showing(&surface),
        covered,
        "a custom node that reads all beneath it, beneath it"
    );
}

#[test]
fn a_surface_glass_reads_only_through_an_opaque_window_below_the_glass_is_covered() {
    let mut w = World::new();
    let surface = w.surface();
    let left = w.left.clone();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    let (covered, shown) = (Some(vec![]), Some(vec![left.clone()]));
    let windows = scene.tree_create(scene.root());
    let low = scene.tree_create(windows);
    let s = scene.surface_create(low, surface.clone());
    scene.set_position(s, 10, 10);
    let mid = scene.tree_create(windows);
    let body = scene.rect_create(mid, (100, 100), [0.0, 0.0, 0.0, 1.0]);
    let top = scene.tree_create(windows);
    let bar = scene.custom_create(
        top,
        Box::new(Reading {
            size: (100, 20),
            grow: Rc::new(Cell::new(10)),
        }),
    );
    assert_eq!(
        scene.outputs_showing(&surface),
        covered,
        "a title bar reading it through the window body between them"
    );
    let ring = scene.custom_create(
        low,
        Box::new(Reading {
            size: (40, 40),
            grow: Rc::new(Cell::new(0)),
        }),
    );
    scene.set_position(ring, 10, 10);
    assert_eq!(
        scene.outputs_showing(&surface),
        covered,
        "glass of its own window that the title bar reads only through the body"
    );
    scene.destroy(ring);

    scene.set_in_backdrop(body, false);
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "the body left out of the backdrop"
    );
    scene.set_in_backdrop(body, true);

    scene.destroy(body);
    let own = scene.rect_create(top, (100, 100), [0.0, 0.0, 0.0, 1.0]);
    scene.place_below(own, bar);
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "the body in the title bar's own window, which a backdrop of its own leaves out"
    );

    scene.destroy(own);
    let above = scene.tree_create(windows);
    let over = scene.rect_create(above, (40, 40), [0.0, 0.0, 0.0, 1.0]);
    scene.set_position(over, 10, 10);
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "an opaque window above the title bar, which a backdrop of its own leaves out"
    );
    scene.rect_set_size(over, (100, 100));
    scene.set_position(over, 0, 0);
    assert_eq!(
        scene.outputs_showing(&surface),
        covered,
        "the window above also hides the title bar"
    );
}

/// A custom node of `size` drawing only its own textures (water, cards, saver marks).
struct Blending((i32, i32));

impl reprisescene::CustomNode<DummyRenderer> for Blending {
    fn size(&self) -> smithay::utils::Size<i32, smithay::utils::Logical> {
        self.0.into()
    }

    fn reads_beneath(&self, _: f64) -> Option<Vec<Rectangle<i32, smithay::utils::Logical>>> {
        Some(Vec::new())
    }

    fn elements(
        &self,
        _: &mut DummyRenderer,
        _: Point<f64, Physical>,
        _: smithay::utils::Scale<f64>,
        _: f32,
    ) -> Vec<reprisescene::CustomElement<DummyRenderer>> {
        Vec::new()
    }
}

#[test]
fn a_custom_node_reading_nothing_leaves_a_surface_under_an_opaque_rect_below_it_covered() {
    let mut w = World::new();
    let surface = w.surface();
    let left = w.left.clone();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    let root = scene.root();
    let s = scene.surface_create(root, surface.clone());
    scene.set_position(s, 10, 10);
    let (covered, shown) = (Some(vec![]), Some(vec![left.clone()]));
    let node = scene.custom_create(root, Box::new(Blending((100, 100))));
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "drawn over it with nothing opaque between"
    );
    let black = scene.rect_create(root, (100, 100), [0.0, 0.0, 0.0, 1.0]);
    scene.place_below(black, node);
    assert_eq!(
        scene.outputs_showing(&surface),
        covered,
        "drawn over an opaque rect over it"
    );
    scene.rect_set_size(black, (49, 100));
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "the rect a pixel short"
    );
    scene.rect_set_size(black, (100, 100));
    scene.destroy(node);
    scene.custom_create(root, Box::new(Pane));
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "a node reading anywhere beneath, over the rect"
    );
}

/// The cover walks `scene` made since the last call.
fn walked(scene: &Scene<DummyRenderer>, since: &mut u64) -> u64 {
    let n = scene.cover_walks();
    n - std::mem::replace(since, n)
}

#[test]
fn a_surface_on_one_output_walks_the_cover_of_that_output_once() {
    let mut w = World::new();
    let surface = w.surface();
    let (left, right) = (w.left.clone(), w.right.clone());
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    scene.add_output(&right);
    let root = scene.root();
    let s = scene.surface_create(root, surface.clone());
    scene.set_position(s, 10, 10);
    let mut since = scene.cover_walks();

    scene.surface_pass(&left);
    assert_eq!(walked(&scene, &mut since), 1, "a pass on the left output");
    scene.surface_pass(&right);
    assert_eq!(
        walked(&scene, &mut since),
        0,
        "a pass on the right output it does not lie on"
    );
    scene.surface_pass(&left);
    assert_eq!(scene.outputs_showing(&surface), Some(vec![left.clone()]));
    assert_eq!(
        walked(&scene, &mut since),
        0,
        "a second pass and the outputs showing it, nothing changed"
    );
    scene.set_position(s, 10, 12);
    assert_eq!(scene.outputs_showing(&surface), Some(vec![left.clone()]));
    assert_eq!(
        walked(&scene, &mut since),
        1,
        "the outputs showing it, moved"
    );
    assert_eq!(scene.surface_primary_output(&surface), Some(left));
    assert_eq!(walked(&scene, &mut since), 0, "its primary output");
}

#[test]
fn an_output_walks_its_cover_again_when_its_view_a_node_a_surface_or_glass_changes() {
    let mut w = World::new();
    let surface = w.surface();
    let left = w.left.clone();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    let root = scene.root();
    let s = scene.surface_create(root, surface.clone());
    scene.set_position(s, 10, 10);
    let cover = scene.rect_create(root, (30, 100), [0.0, 0.0, 0.0, 1.0]);
    // Chrome: glass reads through it.
    scene.set_in_backdrop(cover, false);
    let (covered, shown) = (Some(vec![]), Some(vec![left.clone()]));
    let mut since = scene.cover_walks();
    let mut check = |scene: &Scene<DummyRenderer>, want: &Option<Vec<Output>>, why: &str| {
        assert_eq!(scene.outputs_showing(&surface), *want, "{why}");
        assert_eq!(walked(scene, &mut since), 1, "{why}: walked again");
        assert_eq!(scene.outputs_showing(&surface), *want, "{why}, asked again");
        assert_eq!(walked(scene, &mut since), 0, "{why}, asked again: no walk");
    };
    let mode = |w: i32, h: i32| Mode {
        size: (w, h).into(),
        refresh: 60_000,
    };
    check(&scene, &shown, "the rect covering its left 20 px");

    left.change_current_state(Some(mode(20, 100)), None, None, None);
    check(
        &scene,
        &covered,
        "an output 20 px wide, its shown part under the rect",
    );
    left.change_current_state(Some(mode(100, 100)), None, None, None);
    check(&scene, &shown, "the output 100 px wide again");

    left.change_current_state(None, None, None, Some((-80, 0).into()));
    check(
        &scene,
        &covered,
        "the output moved to show only its left 10 px",
    );
    left.change_current_state(None, None, None, Some((0, 0).into()));
    check(&scene, &shown, "the output moved back");

    scene.rect_set_size(cover, (50, 50));
    check(&scene, &covered, "the rect grown to its edges");
    let half = smithay::output::Scale::Fractional(1.5);
    left.change_current_state(None, None, Some(half), None);
    check(
        &scene,
        &shown,
        "at scale 1.5 the rect's edges round a pixel in",
    );
    let one = smithay::output::Scale::Integer(1);
    left.change_current_state(None, None, Some(one), None);
    check(&scene, &covered, "at scale 1");

    let grow = Rc::new(Cell::new(0));
    let glass = scene.custom_create(
        root,
        Box::new(Reading {
            size: (10, 10),
            grow: grow.clone(),
        }),
    );
    scene.set_position(glass, 60, 60);
    check(&scene, &covered, "glass away from it");
    grow.set(15);
    check(&scene, &shown, "the glass reading 5 px of it");
    scene.destroy(glass);
    check(&scene, &covered, "the glass gone");

    let (client, server) = w.cover_surface(wl_shm::Format::Argb8888, None);
    let over = scene.surface_create(root, server.clone());
    scene.set_position(over, 0, 0);
    scene.rect_set_size(cover, (1, 1));
    check(&scene, &shown, "a surface over it with no opaque region");
    for (opaque, want) in [((0, 0, 100, 100), &covered), ((0, 0, 100, 30), &shown)] {
        w.set_opaque(&client, Some(opaque));
        let mut since = scene.cover_walks();
        scene.outputs_showing(&server);
        assert_eq!(
            walked(&scene, &mut since),
            1,
            "its commit walks: {opaque:?}"
        );
        assert_eq!(scene.outputs_showing(&surface), *want, "under {opaque:?}");
        assert_eq!(walked(&scene, &mut since), 0, "{opaque:?}: no walk");
    }
}

#[test]
fn a_commit_reads_its_own_tree_and_a_frame_each_shown_tree_twice() {
    let mut w = World::new();
    let left = w.left.clone();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    let shown = scene.tree_create(scene.root());
    let hidden = scene.tree_create(scene.root());
    let mut surfaces = Vec::new();
    for i in 0..20 {
        let (_, surface) = w.sized((5, 5), None);
        let tree = if i < 12 { shown } else { hidden };
        let s = scene.surface_create(tree, surface.clone());
        scene.set_position(s, i, 0);
        surfaces.push(surface);
    }
    scene.set_enabled(hidden, false);
    scene.surface_pass(&left);
    let mut was = tree_walks();
    let mut read = || tree_walks() - std::mem::replace(&mut was, tree_walks());
    assert_eq!(
        scene.outputs_showing(&surfaces[0]),
        Some(vec![left.clone()])
    );
    assert_eq!(
        read(),
        2,
        "a commit: its box, and its box with its opaque parts"
    );
    assert_eq!(scene.outputs_showing(&surfaces[19]), Some(vec![]));
    assert_eq!(read(), 0, "a hidden one's commit");
    scene.surface_pass(&left);
    assert_eq!(read(), 24, "a frame, 12 shown of 20");
}

#[test]
fn a_frame_or_a_surface_gone_notices_what_changed_without_a_commit_asking() {
    let mut w = World::new();
    let surface = w.surface();
    let left = w.left.clone();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    let root = scene.root();
    let s = scene.surface_create(root, surface.clone());
    scene.set_position(s, 10, 10);
    let (client, server) = w.cover_surface(wl_shm::Format::Argb8888, None);
    scene.surface_create(root, server);
    let (covered, shown) = (Some(vec![]), Some(vec![left.clone()]));
    assert_eq!(scene.outputs_showing(&surface), shown);
    w.set_opaque(&client, Some((0, 0, 100, 100)));
    assert_eq!(scene.outputs_showing(&surface), shown, "not asked yet");
    scene.surface_pass(&left);
    assert_eq!(scene.outputs_showing(&surface), covered, "after a frame");
    w.set_opaque(&client, None);
    scene.surface_gone();
    assert_eq!(
        scene.outputs_showing(&surface),
        shown,
        "after a surface went"
    );
}

#[test]
fn a_surface_covers_what_lies_under_its_opaque_region_or_its_buffer_without_alpha() {
    use wl_shm::Format::{Argb8888, Xrgb8888};
    let mut w = World::new();
    let surface = w.surface();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&w.left);
    let root = scene.root();
    let s = scene.surface_create(root, surface.clone());
    scene.set_position(s, 10, 10);
    for (format, opaque, covered) in [
        (Argb8888, None, false),
        (Argb8888, Some((0, 0, 100, 30)), false),
        (Argb8888, Some((0, 0, 100, 100)), true),
        (Xrgb8888, None, true),
    ] {
        let c = w.cover(format, opaque);
        let node = scene.surface_create(root, c);
        let showing = scene.outputs_showing(&surface).unwrap();
        assert_eq!(
            showing.is_empty(),
            covered,
            "{format:?} with opaque region {opaque:?}"
        );
        scene.destroy(node);
    }
}

#[test]
fn at_a_fractional_scale_a_cover_reaches_a_pixel_past_the_surface_it_covers() {
    let mut w = World::new();
    let surface = w.surface();
    let left = w.left.clone();
    left.change_current_state(
        None,
        None,
        Some(smithay::output::Scale::Fractional(1.5)),
        None,
    );
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    let root = scene.root();
    let s = scene.surface_create(root, surface.clone());
    scene.set_position(s, 10, 10);
    let cover = scene.rect_create(root, (50, 50), [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(
        scene.outputs_showing(&surface),
        Some(vec![left.clone()]),
        "edge on edge"
    );
    scene.rect_set_size(cover, (51, 51));
    assert_eq!(scene.outputs_showing(&surface), Some(vec![]));
}

#[test]
fn removing_an_output_makes_its_surfaces_leave() {
    let mut w = World::new();
    let surface = w.surface();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&w.left);
    let s = scene.surface_create(scene.root(), surface);
    scene.set_position(s, 10, 10);
    assert_eq!(w.rendered(&mut scene), ["enter L"]);
    scene.remove_output(&w.left);
    assert_eq!(w.events(), ["leave L"]);
}

#[test]
fn a_surface_is_asked_for_the_highest_scale_among_the_outputs_it_lies_on() {
    let mut w = World::new();
    let surface = w.surface();
    w.right
        .change_current_state(None, None, Some(Scale::Fractional(1.25)), None);
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&w.left);
    scene.add_output(&w.right);
    let s = scene.surface_create(scene.root(), surface.clone());
    let fractional = || {
        with_states(&surface, |d| {
            with_fractional_scale(d, |f| f.preferred_scale())
        })
    };
    let asked = |w: &mut World, scene: &mut Scene<DummyRenderer>| {
        w.rendered(scene);
        std::mem::take(&mut w.peer.scales)
    };

    scene.set_position(s, 10, 10);
    assert_eq!(
        asked(&mut w, &mut scene),
        [] as [i32; 0],
        "wholly on the 1x output, buffer scale 1 stands"
    );
    assert_eq!(fractional(), Some(1.0));

    scene.set_position(s, 70, 10);
    assert_eq!(
        asked(&mut w, &mut scene),
        [2],
        "a strip on the 1.25x output"
    );
    assert_eq!(fractional(), Some(1.25));

    scene.set_position(s, 65, 20);
    assert_eq!(
        asked(&mut w, &mut scene),
        [] as [i32; 0],
        "still on both outputs"
    );

    let cover = scene.rect_create(scene.root(), (100, 100), [0.0, 0.0, 0.0, 1.0]);
    scene.set_position(cover, 100, 0);
    assert_eq!(
        asked(&mut w, &mut scene),
        [] as [i32; 0],
        "the strip covered on the 1.25x output"
    );
    assert_eq!(fractional(), Some(1.25));
    scene.raise_to_top(s);
    assert_eq!(
        asked(&mut w, &mut scene),
        [] as [i32; 0],
        "raised above the cover"
    );
    scene.raise_to_top(cover);
    assert_eq!(asked(&mut w, &mut scene), [] as [i32; 0], "covered again");
    assert_eq!(fractional(), Some(1.25));

    scene.set_position(s, 10, 10);
    assert_eq!(
        asked(&mut w, &mut scene),
        [1],
        "back wholly on the 1x output"
    );
    assert_eq!(fractional(), Some(1.0));
}

#[test]
fn frames_come_from_the_primary_output_only() {
    let mut w = World::new();
    let surface = w.surface();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&w.left);
    scene.add_output(&w.right);
    let s = scene.surface_create(scene.root(), surface);
    scene.set_position(s, 70, 10);
    assert_eq!(scene.primary_output(s), Some(w.left.clone()));
    w.rendered(&mut scene);
    scene.send_frames(
        &scene.surface_pass(&w.right),
        Duration::from_millis(16),
        None,
    );
    assert_eq!(
        w.events(),
        [] as [String; 0],
        "the right output is not primary"
    );
    scene.send_frames(
        &scene.surface_pass(&w.left),
        Duration::from_millis(16),
        None,
    );
    assert_eq!(w.events(), ["frame"]);
    w.request_frame();
    scene.set_enabled(s, false);
    scene.send_frames(
        &scene.surface_pass(&w.left),
        Duration::from_millis(32),
        None,
    );
    assert_eq!(w.events(), [] as [String; 0]);
    scene.set_enabled(s, true);
    scene.send_frames(
        &scene.surface_pass(&w.left),
        Duration::from_millis(48),
        None,
    );
    assert_eq!(w.events(), ["frame"]);
    let view = View::of(&w.left).unwrap();
    assert_eq!(view.area.size, (100, 100).into());
}

/// The surface each device pixel of `pixels` shows in `view` (none for the backdrop) and the
/// buffer pixel there, against what [`Scene::node_at`] gives for points across that pixel. A
/// pixel of the root's layout box `root` that no surface draws goes to the root.
fn pointer_lands_on_drawn_pixels(
    scene: &Scene<DummyRenderer>,
    view: &View,
    surfaces: &[&WlSurface],
    root: Rectangle<i32, smithay::utils::Logical>,
    pixels: impl Iterator<Item = (i32, i32)>,
) {
    let root_pixels = view.pixels(root);
    let root_geo = geometry_of(scene, view, surfaces[0]);
    let elements = scene.render_elements(&mut DummyRenderer, view);
    let s = view.scale.x;
    for (k, j) in pixels {
        let drawn = elements
            .iter()
            .find(|e| e.geometry(view.scale).contains((k, j)))
            .map(|e| (e.id().clone(), e.geometry(view.scale).loc));
        let drawn = drawn.and_then(|(id, loc)| {
            let s = surfaces.iter().find(|s| Id::from(**s) == id)?;
            Some(((*s).clone(), (k - loc.x, j - loc.y)))
        });
        // A pixel the root's layout box adds past its buffer reports the column or row past it.
        let drawn = drawn.or_else(|| {
            let past = (k - root_geo.loc.x, j - root_geo.loc.y);
            root_pixels
                .contains((k, j))
                .then(|| (surfaces[0].clone(), past))
        });
        for (fx, fy) in [(0.1, 0.5), (0.5, 0.5), (0.9, 0.5), (0.5, 0.1), (0.5, 0.9)] {
            let point = view.area.loc.to_f64()
                + Point::<f64, Physical>::from((k as f64 + fx, j as f64 + fy))
                    .to_logical(view.scale);
            let hit = scene
                .node_at(scene.root(), point)
                .expect("the backdrop at least");
            let landed = hit.surface.map(|surface| {
                let local = hit.local;
                (
                    surface,
                    ((local.x * s).floor() as i32, (local.y * s).floor() as i32),
                )
            });
            assert_eq!(
                landed, drawn,
                "at scale {s}, device pixel ({k}, {j}) + ({fx}, {fy}): the surface and its buffer pixel drawn there"
            );
        }
    }
}

/// Device pixels from two before to two after `r` along a row and a column through `at`.
fn across(
    r: Rectangle<i32, Physical>,
    at: Point<i32, Physical>,
) -> impl Iterator<Item = (i32, i32)> {
    let row = (r.loc.x - 2..r.loc.x + r.size.w + 2).map(move |k| (k, at.y));
    let column = (r.loc.y - 2..r.loc.y + r.size.h + 2).map(move |j| (at.x, j));
    row.chain(column)
}

fn geometry_of(
    scene: &Scene<DummyRenderer>,
    view: &View,
    surface: &WlSurface,
) -> Rectangle<i32, Physical> {
    let elements = scene.render_elements(&mut DummyRenderer, view);
    let e = elements.iter().find(|e| e.id() == &Id::from(surface));
    e.expect("the surface is drawn").geometry(view.scale)
}

#[test]
fn at_a_fractional_scale_a_point_lands_on_the_surface_and_pixel_drawn_under_it() {
    let mut w = World::new();
    let (parent_c, parent) = w.sized((41, 31), None);
    let (_, child) = w.sized((11, 9), Some((&parent_c, (7, 5), false)));
    let left = w.left.clone();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    let root = scene.root();
    scene.rect_create(root, (200, 200), [0.0, 0.0, 0.0, 1.0]);
    let s = scene.surface_create(root, parent.clone());
    scene.set_position(s, 11, 3);
    for scale in [1.5, 1.25, 1.75] {
        let scale = smithay::output::Scale::Fractional(scale);
        left.change_current_state(None, None, Some(scale), None);
        let view = View::of(&left).unwrap();
        let sub = geometry_of(&scene, &view, &child);
        let pixels = across(
            geometry_of(&scene, &view, &parent),
            sub.loc + Point::from((5, 4)),
        )
        .chain(across(sub, sub.loc + Point::from((5, 4))));
        let root = Rectangle::new((11, 3).into(), (41, 31).into());
        pointer_lands_on_drawn_pixels(&scene, &view, &[&parent, &child], root, pixels);
    }
}

#[test]
fn a_surface_across_two_outputs_takes_points_by_each_output_s_own_pixels() {
    let mut w = World::new();
    let (parent_c, parent) = w.sized((41, 31), None);
    let (_, child) = w.sized((11, 9), Some((&parent_c, (29, 5), false)));
    let (left, right) = (w.left.clone(), w.right.clone());
    let fractional = smithay::output::Scale::Fractional;
    left.change_current_state(None, None, Some(fractional(1.5)), None);
    right.change_current_state(None, None, Some(fractional(1.25)), Some((67, 0).into()));
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    scene.add_output(&right);
    let root = scene.root();
    scene.rect_create(root, (200, 200), [0.0, 0.0, 0.0, 1.0]);
    let s = scene.surface_create(root, parent.clone());
    scene.set_position(s, 41, 3);
    let (l, r) = (View::of(&left).unwrap(), View::of(&right).unwrap());
    assert_eq!(r.area.loc.x, l.area.size.w, "side by side");
    let on_left = geometry_of(&scene, &l, &parent);
    let on_right = geometry_of(&scene, &r, &parent);
    let sub = geometry_of(&scene, &r, &child);
    let mid = |g: Rectangle<i32, Physical>| g.loc + Point::from((g.size.w / 2, 7));
    let left_edge = (on_left.loc.x - 2..on_left.loc.x + 3).map(|k| (k, mid(on_left).y));
    let (root, both) = (
        Rectangle::new((41, 3).into(), (41, 31).into()),
        [&parent, &child],
    );
    pointer_lands_on_drawn_pixels(&scene, &l, &both, root, left_edge);
    let right_edge = (0..on_right.loc.x + on_right.size.w + 2).map(|k| (k, mid(sub).y));
    pointer_lands_on_drawn_pixels(&scene, &r, &both, root, right_edge);
    pointer_lands_on_drawn_pixels(&scene, &r, &both, root, across(sub, mid(sub)));
}

#[test]
fn a_surface_takes_the_pixels_of_its_layout_box_past_what_it_draws_from_its_device_origin() {
    let mut w = World::new();
    let (_, surface) = w.sized((41, 31), None);
    let left = w.left.clone();
    let quarter = smithay::output::Scale::Fractional(1.25);
    left.change_current_state(None, None, Some(quarter), None);
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    let root = scene.root();
    let s = scene.surface_create(root, surface.clone());
    scene.set_position(s, 5, 3);
    let view = View::of(&left).unwrap();
    let drawn = geometry_of(&scene, &view, &surface);
    let boxed = view.pixels(Rectangle::new((5, 3).into(), (41, 31).into()));
    assert_eq!(
        (drawn.loc.x, drawn.size.w),
        (6, 51),
        "41 at 1.25 draws 51 wide"
    );
    assert_eq!(
        boxed.loc.x + boxed.size.w,
        58,
        "its layout box ends a pixel later"
    );
    let at = |k: i32| pt((f64::from(k) + 0.9) / 1.25, 10.0);
    let hit = scene.node_at(root, at(57)).unwrap();
    assert_eq!(hit.surface, Some(surface));
    assert_eq!(hit.origin.x, 6.0 / 1.25, "counted from device column 6");
    assert_eq!(
        (hit.local.x * 1.25).floor(),
        51.0,
        "the column just past the 51 the buffer draws"
    );
    assert_eq!(scene.node_at(root, at(58)), None, "past the layout box");
}

#[test]
fn a_surface_that_takes_the_point_keeps_it_from_a_subsurface_below() {
    let mut w = World::new();
    let (parent_c, parent) = w.sized((41, 31), None);
    let (_, child) = w.sized((11, 9), Some((&parent_c, (7, 5), true)));
    let mut scene = Scene::<DummyRenderer>::new();
    let root = scene.root();
    let s = scene.surface_create(root, parent.clone());
    scene.set_position(s, 10, 10);
    let els = scene.render_elements(
        &mut DummyRenderer,
        &View::new(Rectangle::new((0, 0).into(), (100, 100).into()), 1.0),
    );
    assert_eq!(
        els.last().map(|e| e.id().clone()),
        Some(Id::from(&child)),
        "drawn below"
    );
    let hit = scene.node_at(root, pt(20.0, 18.0)).unwrap();
    assert_eq!(hit.surface, Some(parent), "the parent is drawn over it");
}

#[test]
fn the_pixels_nested_subsurfaces_round_past_their_box_take_the_point() {
    let mut w = World::new();
    let (mut parent, root_surface) = w.sized((10, 10), None);
    let mut last = root_surface.clone();
    for _ in 0..6 {
        (parent, last) = w.sized((10, 10), Some((&parent, (1, 1), false)));
    }
    let left = w.left.clone();
    let scale = smithay::output::Scale::Fractional(1.5);
    left.change_current_state(None, None, Some(scale), None);
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    let root = scene.root();
    let s = scene.surface_create(root, root_surface);
    scene.set_position(s, 10, 10);
    let view = View::of(&left).unwrap();
    let drawn = geometry_of(&scene, &view, &last);
    assert_eq!(
        (drawn.loc.x, drawn.size.w),
        (27, 15),
        "each level's 1.5 px rounds to 2"
    );
    let pixel = |i: i32| pt((f64::from(i) + 0.5) / 1.5, (f64::from(i) + 0.5) / 1.5);
    let hit = |i: i32| scene.node_at(root, pixel(i)).and_then(|h| h.surface);
    assert_eq!(hit(41), Some(last), "3 px past the box, which ends at 39");
    assert_eq!(hit(42), None);
}

#[test]
fn a_point_away_from_every_surface_reads_each_tree_once() {
    let mut w = World::new();
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&w.left);
    let root = scene.root();
    for i in 0..20 {
        let (_, surface) = w.sized((5, 5), None);
        let s = scene.surface_create(root, surface);
        scene.set_position(s, i, 0);
    }
    let was = tree_walks();
    assert_eq!(scene.node_at(root, pt(50.0, 80.0)), None);
    assert_eq!(tree_walks() - was, 20);
}

#[test]
fn at_a_fractional_scale_a_subsurface_at_a_negative_device_origin_draws_its_buffer_whole() {
    let mut w = World::new();
    let (parent_c, parent) = w.sized((41, 31), None);
    let (_, child) = w.sized((11, 9), Some((&parent_c, (7, 5), false)));
    let (left, right) = (w.left.clone(), w.right.clone());
    let half = smithay::output::Scale::Fractional(1.5);
    left.change_current_state(None, None, Some(half), None);
    right.change_current_state(None, None, Some(half), Some((67, 0).into()));
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    scene.add_output(&right);
    let root = scene.root();
    scene.rect_create(root, (400, 400), [0.0, 0.0, 0.0, 1.0]);
    let s = scene.surface_create(root, parent.clone());
    let (l, r) = (View::of(&left).unwrap(), View::of(&right).unwrap());
    assert_eq!(r.area.loc.x, 67, "side by side");
    let check = |scene: &Scene<DummyRenderer>, view: &View, at: (i32, i32)| {
        let p = geometry_of(scene, view, &parent);
        let c = geometry_of(scene, view, &child);
        assert!(c.loc.x < 0, "at {at:?} the child starts left of the output");
        assert_eq!(
            (c.loc - p.loc, c.size, p.size),
            ((11, 8).into(), (17, 14).into(), (62, 47).into()),
            "at {at:?}: the child sits round(10.5, 7.5) from its parent, 11 x 9 draws 17 x 14 \
             and 41 x 31 draws 62 x 47, the buffer sizes a client rounds to at 150%"
        );
    };
    for x in -13..=-8 {
        scene.set_position(s, x, x);
        assert!(
            geometry_of(&scene, &l, &child).loc.y < 0,
            "above the output"
        );
        check(&scene, &l, (x, x));
    }
    for x in 50..=59 {
        scene.set_position(s, x, 3);
        check(&scene, &r, (x, 3));
    }
}

#[test]
fn a_subsurface_rounding_onto_an_output_its_box_misses_is_neither_drawn_nor_hit_there() {
    let mut w = World::new();
    let (parent_c, parent) = w.sized((20, 10), None);
    let (_, child) = w.sized((9, 9), Some((&parent_c, (11, 0), false)));
    let right = w.right.clone();
    let fractional = smithay::output::Scale::Fractional(1.5);
    right.change_current_state(None, None, Some(fractional), None);
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&w.left);
    scene.add_output(&right);
    let root = scene.root();
    let backdrop = scene.rect_create(root, (4000, 4000), [0.0, 0.0, 0.0, 1.0]);
    let r = View::of(&right).unwrap();
    let s = scene.surface_create(root, parent.clone());
    scene.set_position(s, r.area.loc.x - 20, 3);
    assert_eq!(
        (-30 + (11.0f64 * 1.5).round() as i32) + (9.0f64 * 1.5).round() as i32,
        1,
        "on the right output's grid the child ends at device column 1"
    );
    let elements = scene.render_elements(&mut DummyRenderer, &r);
    assert!(
        !(elements.iter()).any(|e| e.id() == &Id::from(&child)),
        "the right output culls the child by its logical box"
    );
    let hit = scene.node_at(root, pt(f64::from(r.area.loc.x) + 0.3, 5.0));
    assert_eq!(
        hit.map(|h| h.node),
        Some(backdrop.node()),
        "device column 0, which draws no child, hits what is drawn there"
    );
}

#[test]
fn a_clip_flush_with_a_surface_crops_the_pixel_it_draws_past_the_clip() {
    let mut w = World::new();
    let (_, surface) = w.sized((41, 31), None);
    let left = w.left.clone();
    let fractional = smithay::output::Scale::Fractional(1.5);
    left.change_current_state(None, None, Some(fractional), None);
    let mut scene = Scene::<DummyRenderer>::new();
    scene.add_output(&left);
    let root = scene.root();
    let backdrop = scene.rect_create(root, (400, 400), [0.0, 0.0, 0.0, 1.0]);
    let t = scene.tree_create(root);
    scene.set_position(t, 11, 3);
    scene.set_clip(t, Some(Rectangle::new((0, 0).into(), (41, 31).into())));
    scene.surface_create(t, surface.clone());
    let view = View::of(&left).unwrap();
    let clip = view.pixels(Rectangle::new((11, 3).into(), (41, 31).into()));
    assert_eq!(
        (clip.loc.x, clip.size.w),
        (17, 61),
        "the clip covers device columns 17 to 77"
    );
    assert_eq!(
        geometry_of(&scene, &view, &surface),
        clip,
        "the 62 columns the surface draws are cropped to the clip"
    );
    let hit = scene.node_at(root, pt(78.5 / 1.5, 10.0));
    assert_eq!(
        hit.map(|h| h.node),
        Some(backdrop.node()),
        "column 78 is past the clip"
    );
}
