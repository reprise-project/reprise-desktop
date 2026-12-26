//! Clients whose requests carry numbers and objects picked at random, the extremes among them.
//! Every request of an interface comes up, read off its wire description. Whatever a client asks
//! may end that client, never the desktop.

use std::{
    collections::{HashMap, VecDeque},
    ffi::CString,
    os::fd::{AsRawFd, OwnedFd, RawFd},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use reprisebus::mutex::lock;
use reprisekit::wallpapers::noise::Rng;
use smithay::{
    backend::{input::InputTime, renderer::gles::GlesRenderer},
    utils::{Physical, Point, Size},
};
use wayland_client::{
    Proxy,
    backend::{
        Backend, ObjectData, ObjectId,
        protocol::{AllowNull, Argument, ArgumentType, Interface, Message, same_interface},
    },
    protocol::{self as core, wl_surface::WlSurface},
};
use wayland_protocols::{ext, wp, xdg};
use wayland_protocols_misc as misc;
use wayland_protocols_wlr as wlr;

use super::{
    Harness, Shell, TestClient, capture::framed_client, clock, focus_client, input_client,
    outputs::trial_client::reprise_output_trial_manager_v1::RepriseOutputTrialManagerV1,
    tabs_client, window_client,
};
use crate::{offscreen::Target, window::WindowId};

const STEPS: usize = 300;
/// How many requests a client sends between two frames.
const FRAME: usize = 20;
const TRAIL: usize = 30;

/// The objects random requests go to, and what is heard from them.
#[derive(Default)]
struct Pool {
    objects: Mutex<Vec<ObjectId>>,
    /// Serials and sizes, for a request that needs one the compositor gave.
    numbers: Mutex<Vec<u32>>,
}

impl ObjectData for Pool {
    fn event(
        self: Arc<Self>,
        backend: &Backend,
        msg: Message<ObjectId, OwnedFd>,
    ) -> Option<Arc<dyn ObjectData>> {
        let interface = msg.sender_id.interface();
        let numbers: Vec<u32> = (msg.args.iter())
            .filter_map(|a| if let Argument::Uint(n) = a { Some(*n) } else { None })
            .collect();
        // A surface maps only once its configure is acknowledged.
        let ack = interface.requests.iter().position(|r| r.name == "ack_configure");
        if let (Some(ack), "configure", Some(&serial)) =
            (ack, interface.events[msg.opcode as usize].name, numbers.first())
        {
            let _ = send(backend, &msg.sender_id, ack as u16, vec![Argument::Uint(serial)], None);
        }
        lock(&self.numbers).extend(numbers);
        let born = msg
            .args
            .iter()
            .find_map(|a| if let Argument::NewId(id) = a { Some(id.clone()) } else { None })?;
        lock(&self.objects).push(born);
        Some(self)
    }

    fn destroyed(&self, _: ObjectId) {}
}

type Child = (Arc<Pool>, Option<(&'static Interface, u32)>);

fn send(
    backend: &Backend,
    to: &ObjectId,
    opcode: u16,
    args: Vec<Argument<ObjectId, RawFd>>,
    child: Option<Child>,
) -> bool {
    let msg = Message { sender_id: to.clone(), opcode, args: args.into_iter().collect() };
    let (data, spec) = child.map_or((None, None), |(pool, spec)| (Some(pool), spec));
    let made = backend.send_request(msg, data.clone().map(|d| d as Arc<dyn ObjectData>), spec);
    if let (Ok(made), Some(pool)) = (&made, data) {
        lock(&pool.objects).push(made.clone());
    }
    made.is_ok()
}

/// A client with a window, its popup and subsurface, a panel and two bare surfaces.
struct Client {
    c: TestClient,
    window: WindowId,
    backend: Backend,
    /// What the group is about.
    own: Arc<Pool>,
    rest: Arc<Pool>,
    surfaces: Vec<WlSurface>,
}

impl Client {
    fn connect(h: &mut Harness, group: &[&'static Interface]) -> Client {
        let mut c = h.connect_portal();
        let t = h.map_toplevel(&mut c, "test.chaos", 300, 200);
        // It would draw every size it is asked for, up to the largest.
        c.side.shells[t.shell].paused = true;
        let popup = h.map_popup_ungrabbed(&mut c, t, (100, 80));
        let (_, subsurface) = h.map_subsurface(&mut c, t, (10, 10), (50, 40), 0xff00_ff00);
        let layer = h.map_panel(&mut c);
        let panel = layer.data::<WlSurface>().expect("its surface").clone();
        let (a, b) = (h.bare_client_surface(&mut c), h.bare_client_surface(&mut c));
        let s = &c.side;
        let shell = &s.shells[t.shell];
        let surfaces = vec![shell.surface.clone(), popup.surface.clone(), panel, a, b];
        let mut known: Vec<ObjectId> = surfaces.iter().map(Proxy::id).collect();
        known.extend([shell.xdg.id(), shell.toplevel.id(), popup.xdg.id(), popup.popup.id()]);
        known.extend([subsurface.id(), layer.id()]);
        let globals = [
            s.compositor.as_ref().map(Proxy::id),
            s.shm.as_ref().map(Proxy::id),
            s.wm_base.as_ref().map(Proxy::id),
            s.layer_shell.as_ref().map(Proxy::id),
            s.seat.as_ref().map(Proxy::id),
            s.pointer.as_ref().map(Proxy::id),
            s.keyboard.as_ref().map(Proxy::id),
        ];
        known.extend(globals.into_iter().flatten());
        known.extend(s.outputs.iter().map(Proxy::id));
        let registry = s.registry.as_ref().expect("wl_registry");
        let backend = registry.backend().upgrade().expect("connected");
        let (own, rest) = (Arc::<Pool>::default(), Arc::<Pool>::default());
        for id in known {
            let ours = group.iter().any(|i| same_interface(i, id.interface()));
            lock(if ours { &own.objects } else { &rest.objects }).push(id);
        }
        for interface in group {
            let Some((name, _, version)) = s.globals.iter().find(|(_, i, _)| i == interface.name)
            else {
                continue;
            };
            let version = interface.version.min(*version);
            let args = vec![
                Argument::Uint(*name),
                Argument::Str(Some(Box::new(CString::new(interface.name).expect("no NUL")))),
                Argument::Uint(version),
                Argument::NewId(ObjectId::null()),
            ];
            let child = (own.clone(), Some((*interface, version)));
            assert!(send(&backend, &registry.id(), 0, args, Some(child)), "{interface} binds");
        }
        Client { c, window: t.id, backend, own, rest, surfaces }
    }

    /// False once the compositor ended the client.
    fn turn(&mut self, h: &mut Harness) -> bool {
        let sent = self.c.queue.flush().is_ok();
        h.dispatch();
        if let Some(guard) = self.c.queue.prepare_read() {
            let _ = guard.read();
        }
        let heard = self.c.queue.dispatch_pending(&mut self.c.side).is_ok();
        sent && heard && self.backend.last_error().is_none()
    }
}

/// Prints what led to a panic.
struct Trail {
    group: &'static str,
    seed: u64,
    sent: VecDeque<String>,
}

impl Drop for Trail {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let sent = Vec::from(std::mem::take(&mut self.sent)).join("\n  ");
            eprintln!("{} with seed {}, the last requests:\n  {sent}", self.group, self.seed);
        }
    }
}

struct Chaos {
    rng: Rng,
    renderer: GlesRenderer,
    trail: Trail,
    /// The interface and the name of the request at hand.
    asked: String,
    /// How many clients each request ended: it comes up less often then, or no client would live
    /// long enough to have much for the others.
    ended: HashMap<String, usize>,
}

impl Chaos {
    fn run(group: &'static str, globals: &[&'static Interface], seed: u64) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 800, 600);
        h.pointer_to(500.0, 400.0);
        let mut chaos = Chaos {
            rng: Rng(seed),
            renderer: reprisefx::headless::renderer(),
            trail: Trail { group, seed, sent: VecDeque::new() },
            asked: String::new(),
            ended: HashMap::new(),
        };
        let mut targets: Vec<Target> = (h.state.scene.outputs().iter())
            .map(|o| {
                let size: Size<i32, Physical> = reprisescene::shown_size(o);
                Target::new(&mut chaos.renderer, size, 1.0).expect("a target")
            })
            .collect();
        let mut client = Client::connect(&mut h, globals);
        for step in 1..=STEPS {
            while !chaos.request(&client) {}
            if !client.turn(&mut h) {
                *chaos.ended.entry(chaos.asked.clone()).or_default() += 1;
                chaos.note("-- a new client".into());
                client = Client::connect(&mut h, globals);
            }
            if step % FRAME == 0 {
                chaos.pointer(&mut h, client.window);
                chaos.frame(&mut h, &mut targets);
            }
        }
    }

    /// Onto the client's window, and on from there as far as a constraint lets it.
    fn pointer(&mut self, h: &mut Harness, w: WindowId) {
        let Some((x, y)) = h.state.win(w).map(|w| w.surface_origin()) else {
            return;
        };
        h.pointer_to(f64::from(x) + 50.0, f64::from(y) + 50.0);
        h.state.refresh_constraint();
        let push = Point::from((self.below(400) as f64 - 200.0, self.below(400) as f64 - 200.0));
        h.state.pointer_moved(push, (push, push), InputTime::now());
    }

    fn frame(&mut self, h: &mut Harness, targets: &mut [Target]) {
        clock::advance(Duration::from_millis(100));
        h.dispatch();
        h.show_frames();
        for (output, target) in h.state.scene.outputs().to_vec().iter().zip(targets) {
            let view = reprisescene::View::of(output);
            let elements = h.state.scene.render_elements(&mut self.renderer, &view);
            target.render(&mut self.renderer, &elements).expect("a frame");
            crate::backend::send_frame_callbacks(&mut h.state, output);
        }
    }

    fn note(&mut self, line: String) {
        if self.trail.sent.len() == TRAIL {
            self.trail.sent.pop_front();
        }
        self.trail.sent.push_back(line);
    }

    fn below(&mut self, n: usize) -> usize {
        (self.rng.next_u64() % n.max(1) as u64) as usize
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> Option<T> {
        from.get(self.below(from.len())).cloned()
    }

    /// False when the one picked is not to be sent.
    fn request(&mut self, client: &Client) -> bool {
        for pool in [&client.own, &client.rest] {
            lock(&pool.objects).retain(|id| client.backend.info(id.clone()).is_ok());
        }
        let pool = if self.below(2) == 0 { &client.own } else { &client.rest };
        let objects = lock(&pool.objects).clone();
        let mut interfaces: Vec<&'static Interface> = Vec::new();
        for id in &objects {
            if !interfaces.iter().any(|i| same_interface(i, id.interface())) {
                interfaces.push(id.interface());
            }
        }
        let Some(interface) = self.pick(&interfaces) else {
            return false;
        };
        let of_it: Vec<ObjectId> =
            objects.into_iter().filter(|id| same_interface(id.interface(), interface)).collect();
        let to = self.pick(&of_it).expect("an object of it");
        let version = client.backend.info(to.clone()).expect("alive").version;
        let opcode = self.below(interface.requests.len());
        let Some(desc) = interface.requests.get(opcode).filter(|r| r.since <= version) else {
            return false;
        };
        self.asked = format!("{}.{}", interface.name, desc.name);
        let ended = self.ended.get(&self.asked).copied().unwrap_or(0);
        if desc.is_destructor && self.below(8) != 0
            || self.below(1 + ended) != 0
            || self.asked == LEFT_OUT
            || desc.child_interface.is_some_and(|i| MADE_UP_INPUT.contains(&i.name))
        {
            return false;
        }
        let mut fds = Vec::new();
        let args = self.arguments(client, desc.signature, desc.arg_interfaces, &mut fds);
        let Some(args) = args else {
            return false;
        };
        self.note(format!("{to}.{} {args:?}", desc.name));
        let child = desc.signature.contains(&ArgumentType::NewId).then(|| (pool.clone(), None));
        send(&client.backend, &to, opcode as u16, args, child);
        let surface = self.pick(&client.surfaces).expect("its surfaces");
        match self.below(6) {
            0 => {
                self.note(format!("{}.commit", surface.id()));
                surface.commit();
            }
            1 => {
                let side = self.pick(&[1, 50, 300]).expect("a side");
                let damage = (self.int(), self.int(), self.int(), self.int());
                self.note(format!("{} draws {side}x{side}, damage {damage:?}", surface.id()));
                let shm = client.c.side.shm.as_ref().expect("wl_shm");
                let argb = self.rng.next_u64() as u32;
                super::attach_damaged(shm, &client.c.qh(), &surface, (side, side), argb, damage);
            }
            _ => {}
        }
        true
    }

    /// None when the client has no object to name in a place that needs one.
    fn arguments(
        &mut self,
        client: &Client,
        signature: &[ArgumentType],
        interfaces: &[&'static Interface],
        fds: &mut Vec<OwnedFd>,
    ) -> Option<Vec<Argument<ObjectId, RawFd>>> {
        let mut interfaces = interfaces.iter();
        let mut args = Vec::new();
        for kind in signature {
            args.push(match kind {
                ArgumentType::Int => Argument::Int(self.int()),
                ArgumentType::Uint => Argument::Uint(self.uint(client)),
                ArgumentType::Fixed if self.below(2) == 0 => Argument::Fixed(self.int()),
                ArgumentType::Fixed => Argument::Fixed(self.int().wrapping_mul(256)),
                ArgumentType::Str(null) => {
                    let long = "x".repeat(4000);
                    let texts = ["", "test.chaos", "text/plain", "\u{202e}\u{200f}abc", &long];
                    let null = *null == AllowNull::Yes && self.below(4) == 0;
                    let text = self.pick(&texts).filter(|_| !null);
                    Argument::Str(text.map(|t| Box::new(CString::new(t).expect("no NUL"))))
                }
                ArgumentType::Object(null) => {
                    let interface = interfaces.next().expect("an interface per object");
                    let fits: Vec<ObjectId> = [&client.own, &client.rest]
                        .iter()
                        .flat_map(|p| lock(&p.objects).clone())
                        .filter(|id| same_interface(id.interface(), interface))
                        .collect();
                    let nulled = *null == AllowNull::Yes && self.below(4) == 0;
                    match self.pick(&fits).filter(|_| !nulled) {
                        Some(id) => Argument::Object(id),
                        None if *null == AllowNull::Yes => Argument::Object(ObjectId::null()),
                        None => return None,
                    }
                }
                ArgumentType::NewId => Argument::NewId(ObjectId::null()),
                ArgumentType::Array => {
                    let len = self.pick(&[0, 1, 4, 32, 1000])?;
                    let byte = |_| self.rng.next_u64() as u8;
                    Argument::Array(Box::new((0..len).map(byte).collect()))
                }
                ArgumentType::Fd => {
                    let size = self.pick(&[0, 1, 4096, 1 << 22])?;
                    let file = super::memfd(size);
                    let raw = file.as_raw_fd();
                    fds.push(file.into());
                    Argument::Fd(raw)
                }
            });
        }
        Some(args)
    }

    fn summed(&self) -> bool {
        SUMMED.contains(&self.asked.as_str())
    }

    fn int(&mut self) -> i32 {
        const EDGES: [i32; 9] = [0, 1, -1, 2, 1920, 65535, i32::MAX - 1, i32::MAX, i32::MIN];
        let any = match self.below(8) {
            0..4 => EDGES[self.below(EDGES.len())],
            4..7 => self.below(400) as i32,
            _ => self.rng.next_u64() as i32,
        };
        if self.summed() { any / 8 } else { any }
    }

    /// Enum values and serials are among them.
    fn uint(&mut self, client: &Client) -> u32 {
        let heard = |p: &Arc<Pool>| lock(&p.numbers).last().copied();
        match self.below(8) {
            _ if self.summed() => self.int().unsigned_abs(),
            0..4 => self.below(10) as u32,
            4 => heard(&client.own).unwrap_or(client.c.side.enter_serial),
            5 => client.c.side.enter_serial.max(client.c.side.button_serial),
            _ => self.int() as u32,
        }
    }
}

/// Smithay adds these numbers up unchecked, or asserts their sign, where a release build wraps or
/// goes on. They stay an eighth of the extremes, so that a debug build goes on too.
const SUMMED: [&str; 4] = [
    "zwlr_layer_surface_v1.set_size",
    "xdg_positioner.set_size",
    "xdg_positioner.set_anchor_rect",
    "xdg_positioner.set_offset",
];

/// The second one on a session panics: Smithay gives its object no data.
const LEFT_OUT: &str = "ext_image_copy_capture_cursor_session_v1.get_capture_session";

/// Keys and clicks a client makes up reach the desktop's own shortcuts and menus, which run
/// programs and end the session.
const MADE_UP_INPUT: [&str; 3] =
    ["zwp_virtual_keyboard_v1", "zwlr_virtual_pointer_v1", "reprise_keys_v1"];

/// A test per group of protocols, each with the interfaces its random requests start from, and the
/// long run over all of them.
macro_rules! groups {
    ($($group:ident: [$($interface:ty),* $(,)?],)*) => {
        const GROUPS: &[(&str, fn() -> Vec<&'static Interface>)] =
            &[$((stringify!($group), || vec![$(<$interface>::interface()),*])),*];

        $(#[test]
        fn $group() {
            for seed in 1..=2 {
                Chaos::run(stringify!($group), &[$(<$interface>::interface()),*], seed);
            }
        })*
    };
}

groups! {
    gl_windows_and_popups: [
        core::wl_surface::WlSurface,
        xdg::shell::client::xdg_wm_base::XdgWmBase,
        xdg::shell::client::xdg_surface::XdgSurface,
        xdg::shell::client::xdg_toplevel::XdgToplevel,
        xdg::shell::client::xdg_popup::XdgPopup,
    ],
    gl_window_extras: [
        xdg::shell::client::xdg_toplevel::XdgToplevel,
        xdg::dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1,
        xdg::decoration::zv1::client::zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
        misc::server_decoration::client::org_kde_kwin_server_decoration_manager::OrgKdeKwinServerDecorationManager,
        xdg::foreign::zv1::client::zxdg_exporter_v1::ZxdgExporterV1,
        xdg::foreign::zv1::client::zxdg_importer_v1::ZxdgImporterV1,
        xdg::foreign::zv2::client::zxdg_exporter_v2::ZxdgExporterV2,
        xdg::foreign::zv2::client::zxdg_importer_v2::ZxdgImporterV2,
        xdg::toplevel_icon::v1::client::xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1,
        xdg::toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1,
        xdg::system_bell::v1::client::xdg_system_bell_v1::XdgSystemBellV1,
        xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1,
    ],
    gl_panels: [
        wlr::layer_shell::v1::client::zwlr_layer_shell_v1::ZwlrLayerShellV1,
        wlr::layer_shell::v1::client::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        xdg::shell::client::xdg_popup::XdgPopup,
    ],
    gl_subsurfaces_and_viewports: [
        core::wl_subcompositor::WlSubcompositor,
        core::wl_subsurface::WlSubsurface,
        core::wl_surface::WlSurface,
        wp::viewporter::client::wp_viewporter::WpViewporter,
        wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp::alpha_modifier::v1::client::wp_alpha_modifier_v1::WpAlphaModifierV1,
        wp::content_type::v1::client::wp_content_type_manager_v1::WpContentTypeManagerV1,
    ],
    gl_damage_regions_and_buffers: [
        core::wl_compositor::WlCompositor,
        core::wl_surface::WlSurface,
        core::wl_shm::WlShm,
        wp::single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
        ext::background_effect::v1::client::ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1,
    ],
    gl_commit_times: [
        core::wl_surface::WlSurface,
        wp::commit_timing::v1::client::wp_commit_timing_manager_v1::WpCommitTimingManagerV1,
        wp::fifo::v1::client::wp_fifo_manager_v1::WpFifoManagerV1,
        wp::presentation_time::client::wp_presentation::WpPresentation,
    ],
    gl_clipboard_and_drags: [
        core::wl_data_device_manager::WlDataDeviceManager,
        wp::primary_selection::zv1::client::zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
        ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1,
        wlr::data_control::v1::client::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
        xdg::toplevel_drag::v1::client::xdg_toplevel_drag_manager_v1::XdgToplevelDragManagerV1,
    ],
    gl_text: [
        wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3,
        misc::zwp_input_method_v2::client::zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    ],
    gl_pointers: [
        core::wl_seat::WlSeat,
        core::wl_pointer::WlPointer,
        wp::pointer_constraints::zv1::client::zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
        wp::relative_pointer::zv1::client::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        wp::pointer_gestures::zv1::client::zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
        wp::cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
        wp::pointer_warp::v1::client::wp_pointer_warp_v1::WpPointerWarpV1,
        wp::tablet::zv2::client::zwp_tablet_manager_v2::ZwpTabletManagerV2,
    ],
    gl_taskbars_and_idle: [
        wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1,
        ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1,
        ext::workspace::v1::client::ext_workspace_manager_v1::ExtWorkspaceManagerV1,
        ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1,
        wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
        wp::keyboard_shortcuts_inhibit::zv1::client::zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    ],
    gl_outputs: [
        core::wl_output::WlOutput,
        wlr::output_management::v1::client::zwlr_output_manager_v1::ZwlrOutputManagerV1,
        wlr::output_power_management::v1::client::zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1,
        wlr::gamma_control::v1::client::zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1,
        xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1,
        RepriseOutputTrialManagerV1,
    ],
    gl_captures: [
        wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
        ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
        ext::image_capture_source::v1::client::ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
        ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
        ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1,
        framed_client::reprise_framed_source_manager_v1::RepriseFramedSourceManagerV1,
        core::wl_shm::WlShm,
    ],
    gl_reprises_own: [
        window_client::reprise_window_v1::RepriseWindowV1,
        tabs_client::reprise_tabs_v1::RepriseTabsV1,
        focus_client::reprise_focus_v1::RepriseFocusV1,
        input_client::reprise_input_v1::RepriseInputV1,
    ],
    gl_locks_and_sandboxes: [
        ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1,
        wp::security_context::v1::client::wp_security_context_manager_v1::WpSecurityContextManagerV1,
    ],
}

#[test]
#[ignore = "keeps the CPU busy for REPRISE_CHAOS_SECONDS; run it in a small scope"]
fn gl_random_requests_for_a_while() {
    let seconds = std::env::var("REPRISE_CHAOS_SECONDS").expect("REPRISE_CHAOS_SECONDS");
    let end = Instant::now() + Duration::from_secs(seconds.parse().expect("a number of seconds"));
    for seed in 100.. {
        for (group, globals) in GROUPS {
            if Instant::now() > end {
                return;
            }
            Chaos::run(group, &globals(), seed);
        }
    }
}

#[test]
fn a_request_that_ended_the_desktop_once_ends_its_client_at_most() {
    type Ask = fn(&TestClient, &Shell);
    let asks: [(&str, Ask); 2] = [
        ("a popup that is its own parent", |c, _| {
            let (qh, wm) = (c.qh(), c.side.wm_base.as_ref().expect("xdg_wm_base"));
            let compositor = c.side.compositor.as_ref().expect("wl_compositor");
            let xdg = wm.get_xdg_surface(&compositor.create_surface(&qh, ()), &qh, ());
            let positioner = wm.create_positioner(&qh, ());
            positioner.set_size(1, 1);
            positioner.set_anchor_rect(0, 0, 1, 1);
            xdg.get_popup(Some(&xdg), &positioner, &qh, ());
        }),
        ("a window geometry at the edge of i32", |_, shell| {
            shell.xdg.set_window_geometry(i32::MIN, i32::MIN, 100, 100);
            shell.surface.commit();
        }),
    ];
    for (what, ask) in asks {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.chaos", 300, 200);
        ask(&c, &c.side.shells[t.shell]);
        c.queue.flush().expect(what);
        h.dispatch();
        let mut other = h.connect();
        h.map_toplevel(&mut other, "test.other", 300, 200);
    }
}

#[test]
fn every_global_but_made_up_input_is_in_a_group() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let c = h.connect_portal();
    let mut missing: Vec<&str> = (c.side.globals.iter().map(|(_, i, _)| i.as_str()))
        .filter(|i| !GROUPS.iter().any(|(_, g)| g().iter().any(|x| x.name == *i)))
        .collect();
    missing.sort();
    assert_eq!(missing, ["zwlr_virtual_pointer_manager_v1", "zwp_virtual_keyboard_manager_v1"]);
}
