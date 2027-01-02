//! A headless [`State`] for tests: no backend, listening socket or session bus. Outputs go in as
//! a driven connector's do ([`Harness::output`]); clients connect over a socket pair.

use reprisebus::mutex::lock;
use std::{
    collections::VecDeque, os::fd::AsFd, os::unix::net::UnixStream, sync::Arc, time::Duration,
};

use smithay::{
    backend::{
        egl::EGLDevice,
        input::{ButtonState, InputTime},
        renderer::gles::GlesRenderer,
    },
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::calloop::EventLoop,
    utils::{Point, Transform},
};
use wayland_client::{
    self as wc, Connection, EventQueue, QueueHandle,
    protocol::{
        wl_buffer::WlBuffer, wl_callback, wl_compositor::WlCompositor, wl_data_device,
        wl_data_device_manager, wl_data_offer, wl_data_source, wl_keyboard, wl_output::WlOutput,
        wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface::WlSurface, wl_touch,
    },
};
use wayland_protocols::{
    ext::background_effect::v1::client::{
        ext_background_effect_manager_v1::{self, ExtBackgroundEffectManagerV1},
        ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
    },
    ext::data_control::v1::client::{
        ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
        ext_data_control_manager_v1::ExtDataControlManagerV1,
        ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
        ext_data_control_source_v1::{self, ExtDataControlSourceV1},
    },
    ext::idle_notify::v1::client::{
        ext_idle_notification_v1::{self, ExtIdleNotificationV1},
        ext_idle_notifier_v1::ExtIdleNotifierV1,
    },
    ext::session_lock::v1::client::{
        ext_session_lock_manager_v1::ExtSessionLockManagerV1,
        ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
        ext_session_lock_v1::ExtSessionLockV1,
    },
    wp::alpha_modifier::v1::client::{wp_alpha_modifier_surface_v1, wp_alpha_modifier_v1},
    wp::commit_timing::v1::client::{wp_commit_timer_v1, wp_commit_timing_manager_v1},
    wp::fifo::v1::client::{wp_fifo_manager_v1, wp_fifo_v1},
    wp::keyboard_shortcuts_inhibit::zv1::client::{
        zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
        zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
    },
    wp::presentation_time::client::{wp_presentation, wp_presentation_feedback},
    wp::primary_selection::zv1::client::{
        zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
        zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
        zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
    },
    wp::text_input::zv3::client::{
        zwp_text_input_manager_v3::ZwpTextInputManagerV3,
        zwp_text_input_v3::{self, ZwpTextInputV3},
    },
    xdg::{
        activation::v1::client::{
            xdg_activation_token_v1::{self, XdgActivationTokenV1},
            xdg_activation_v1::XdgActivationV1,
        },
        decoration::zv1::client::{
            zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
            zxdg_toplevel_decoration_v1::{self, ZxdgToplevelDecorationV1},
        },
        foreign::{
            zv1::client::{zxdg_exported_v1, zxdg_exporter_v1, zxdg_imported_v1, zxdg_importer_v1},
            zv2::client::{zxdg_exported_v2, zxdg_exporter_v2, zxdg_imported_v2, zxdg_importer_v2},
        },
        shell::client::{xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base},
    },
};
use wayland_protocols_misc::{
    zwp_input_method_v2::client::{
        zwp_input_method_keyboard_grab_v2::{self as im_grab, ZwpInputMethodKeyboardGrabV2},
        zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
        zwp_input_method_v2::{self as im, ZwpInputMethodV2},
        zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
    },
    zwp_virtual_keyboard_v1::client::{
        zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
        zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
    },
};

use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

use crate::{
    compositor::{ClientState, Host, State},
    config::Config,
    inputproto::InputSource,
    window::WindowId,
};
use std::io::Write;
use wayland_protocols::wp::pointer_constraints::zv1::client::zwp_pointer_constraints_v1::{
    Lifetime, ZwpPointerConstraintsV1,
};
use zwlr_layer_surface_v1::Anchor;

/// What `$side` does with each event of `$proxy`, told its own state, the object, the event and the
/// object's data. A handler that needs the connection or makes objects writes its `Dispatch` out.
macro_rules! heard {
    ($side:ty, $proxy:ty, |$st:pat_param, $obj:pat_param, $ev:pat_param| $body:expr) => {
        heard!($side, $proxy, (), |$st, $obj, $ev, _| $body);
    };
    ($side:ty, $proxy:ty, $data:ty,
     |$st:pat_param, $obj:pat_param, $ev:pat_param, $d:pat_param| $body:expr) => {
        impl wayland_client::Dispatch<$proxy, $data> for $side {
            fn event(
                $st: &mut Self,
                $obj: &$proxy,
                $ev: <$proxy as wayland_client::Proxy>::Event,
                $d: &$data,
                _: &wayland_client::Connection,
                _: &wayland_client::QueueHandle<Self>,
            ) {
                $body
            }
        }
    };
}

/// `pub mod $name`, the client side of the protocol in `$xml`, which names objects of the modules
/// after it.
macro_rules! client_protocol {
    ($name:ident, $xml:tt $(, $($seg:ident)::+)*) => {
        #[allow(
            dead_code,
            non_camel_case_types,
            non_upper_case_globals,
            unused_imports,
            clippy::all
        )]
        pub mod $name {
            use wayland_client;
            use wayland_client::protocol::*;
            $(use $($seg)::+::*;)*

            pub mod __interfaces {
                use wayland_client::backend as wayland_backend;
                use wayland_client::protocol::__interfaces::*;
                $(use $($seg)::+::__interfaces::*;)*
                wayland_scanner::generate_interfaces!($xml);
            }
            use self::__interfaces::*;

            wayland_scanner::generate_client_code!($xml);
        }
    };
}

mod capture;
mod chaos;
pub mod clock;
mod gamma;
pub mod keys;
mod lockscreen;
pub mod outputs;
pub mod program;
pub mod screenshot;
mod touchpad;
pub mod touchscreen;
pub mod x11;

pub use capture::{CaptureClient, ExtSession};
pub use lockscreen::{Heard, LockScreen};

/// `BTN_LEFT`.
pub const LEFT: u32 = 0x110;

/// The `.desktop` file at `path` written again as a launcher of what it holds, as Allow Launching
/// leaves one.
pub fn trust_launcher(path: &std::path::Path) {
    let text = std::fs::read_to_string(path).unwrap();
    std::fs::remove_file(path).unwrap();
    reprisefs::apps::write_launcher(path, &text).unwrap();
}

/// The Quick Launch item of the `.desktop` file `file` that holds `text`.
pub fn pinned(file: &str, text: &str) -> crate::quicklaunch::QuickItem {
    let id = file.parse().expect("a desktop file's name");
    crate::quicklaunch::QuickItem {
        file: file.into(),
        entry: crate::quicklaunch::parse(text, &id, "foot", false).expect("an entry"),
        app: reprisefs::apps::parse_desktop(text, &id),
    }
}

pub fn head_at(at: (i32, i32), scale: f64) -> crate::output::HeadRequest {
    crate::output::HeadRequest {
        enabled: true,
        mode: None,
        position: Some(at),
        transform: smithay::utils::Transform::Normal,
        scale,
        adaptive_sync: None,
    }
}

/// A shown program that says nothing beside its name and what it runs.
pub fn app(id: &str, name: &str, exec: &str) -> reprisefs::apps::AppEntry {
    reprisefs::apps::AppEntry::new(id.parse().unwrap(), name, exec)
}

/// What a login daemon without settings says: it lists its users and animates.
pub fn greeting(
    interface: repriselogin::Interface,
    users: Vec<repriselogin::greeter::UserEntry>,
) -> repriselogin::greeter::Greeting {
    repriselogin::greeter::Greeting {
        interface,
        show_users: true,
        users,
        last_user: None,
        recent_user: None,
        keyboard: Default::default(),
        num_lock: false,
        notice: None,
        outputs: Vec::new(),
        background: None,
        animation: true,
        color_scheme: None,
        high_contrast: None,
    }
}

/// Drags text from a window of `a`, which keeps the keyboard, and drops it on one of `b`, a
/// sandboxed program of another process.
pub fn drop_from_a_onto_b() -> (Harness, TestClient, TestClient, Toplevel) {
    drop_from_a_onto_b_taking(true)
}

/// [`drop_from_a_onto_b`] with a target that `takes` the drag, or binds no data device and so
/// never answers it.
pub fn drop_from_a_onto_b_taking(takes: bool) -> (Harness, TestClient, TestClient, Toplevel) {
    drop_onto_b(takes, takes)
}

/// [`drop_from_a_onto_b`] with a target whose data device declines the drag (accepts no type).
pub fn drop_from_a_onto_b_declined() -> (Harness, TestClient, TestClient, Toplevel) {
    drop_onto_b(true, false)
}

fn drop_onto_b(bound: bool, takes: bool) -> (Harness, TestClient, TestClient, Toplevel) {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut b = h.connect_sandboxed_as(i32::MAX - 720);
    let target = h.map_toplevel(&mut b, "target.app", 300, 200);
    b.side.takes_drags = takes;
    b.side.declines_drags = bound && !takes;
    if bound {
        b.data_device();
    }
    h.roundtrip(&mut b);
    let mut a = h.connect();
    let source = h.map_toplevel(&mut a, "source.app", 300, 200);
    h.state.move_to(source.id, 40, 40);
    h.state.move_to(target.id, 600, 400);
    let (sx, sy) = h.centre(source.id);
    h.pointer_to(sx, sy);
    h.button(crate::input::BTN_LEFT, true);
    h.roundtrip(&mut a);
    a.start_text_drag(source.shell);
    h.roundtrip(&mut a);
    assert!(h.state.drag_running(), "the drag started");
    let (tx, ty) = h.centre(target.id);
    h.pointer_to(tx, ty);
    h.roundtrip(&mut b);
    h.button(crate::input::BTN_LEFT, false);
    h.roundtrip(&mut b);
    if takes {
        assert_eq!(b.side.drops, 1, "the drop landed");
    }
    assert_eq!(h.state.focused, Some(source.id), "the drop takes no focus");
    assert_eq!(b.side.keyboard_focus, None);
    (h, a, b, target)
}

/// For the files a [`State`] saves: the test session's own folder, removed as the process exits.
pub fn scratch() -> std::path::PathBuf {
    std::env::temp_dir()
}

/// A new empty folder in [`scratch`], its name beginning with `name`.
pub fn scratch_dir(name: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = scratch().join(format!("{name}-{n}"));
    std::fs::create_dir_all(&dir).expect("a test's folder");
    dir
}

/// Two new folders, and what puts a link to the second in the place of the first.
pub fn folder_to_swap() -> (std::path::PathBuf, std::path::PathBuf, impl Fn() + use<>) {
    let (dir, away) = (scratch_dir("swapped"), scratch_dir("away"));
    let (at, to) = (dir.clone(), away.clone());
    let swap = move || {
        std::fs::rename(&at, at.with_extension("aside")).unwrap();
        std::os::unix::fs::symlink(&to, &at).unwrap();
    };
    (dir, away, swap)
}

/// Makes client `d` stand for process `pid`, held by a pidfd when a process has that pid.
fn stand_for(d: &mut ClientState, pid: i32) {
    d.pid = Some(pid);
    d.sandbox.pidfd = crate::hang::process_pidfd(pid).ok();
}

/// Reports that the calling test could not run here.
pub fn skipped(why: &str) {
    // Written past libtest's capture, so a passing run's log shows it.
    let thread = std::thread::current();
    let _ = writeln!(std::io::stderr(), "{} skipped: {why}", thread.name().unwrap_or_default());
}

/// The render node `renderer` draws on; None, reported as [`skipped`], without one.
pub fn render_node(renderer: &GlesRenderer) -> Option<std::path::PathBuf> {
    let node = EGLDevice::device_for_display(renderer.egl_context().display())
        .ok()
        .and_then(|d| d.try_get_render_node().ok().flatten())
        .and_then(|n| n.dev_path());
    if node.is_none() {
        skipped("no render node");
    }
    node
}

/// Puts an `xdg-open` that does nothing first on the process's `PATH`, once, so a document
/// shortcut plans on a machine without xdg-utils.
pub fn stand_in_xdg_open() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let bin = scratch_dir("bin");
        reprisebus::testbus::script(&bin, "xdg-open", "");
        let path = std::env::var_os("PATH").unwrap_or_default();
        let dirs = std::iter::once(bin).chain(std::env::split_paths(&path));
        let path = std::env::join_paths(dirs).unwrap();
        // SAFETY: std serialises its own env access. A thread reading the environment through libc
        // meanwhile (fontconfig, xkbcommon) races this write; glibc keeps a replaced `environ`
        // array alive, so such a read sees the old or the new PATH.
        unsafe { std::env::set_var("PATH", path) };
    });
}

/// For a child forked without an exec: closes every fd above stderr but `keep`, so the sockets
/// and pipes other tests hold do not stay open in it. Async-signal-safe.
pub fn close_inherited_fds(keep: &[i32]) {
    let last = keep.iter().copied().max().unwrap_or(2);
    for fd in 3..last {
        if !keep.contains(&fd) {
            // SAFETY: closing an fd number in this process; a free one gives EBADF.
            unsafe { libc::close(fd) };
        }
    }
    // SAFETY: a plain syscall over the fd range above every kept fd.
    unsafe {
        libc::syscall(
            libc::SYS_close_range,
            (last + 1) as libc::c_uint,
            libc::c_uint::MAX,
            0 as libc::c_uint,
        )
    };
}

/// The state letter of a `/proc/<pid>/stat` line ('S' asleep, 'R' running, ...).
pub fn proc_state(stat: &str) -> Option<char> {
    // The state follows the command name, which may hold spaces and parentheses.
    let (_, rest) = stat.rsplit_once(") ")?;
    rest.chars().next()
}

/// How long [`Harness::until`] waits: a built-in wallpaper drawn on a thread or a few child
/// processes can take tens of seconds on a loaded machine.
pub const CEILING: Duration = Duration::from_secs(30);

/// How much of a [`Harness::run_for`] wait passes on the machine's clock: time for a thread or a
/// child the test just set going, and all of a polling loop's short step.
const REAL_MS: u64 = 20;

/// How long a turn of a waiting loop blocks at most.
const SHORT: Duration = Duration::from_millis(5);

pub struct Harness {
    pub event_loop: EventLoop<'static, State>,
    pub state: State,
    /// Dropped last: the loop and the state hold times read off the moved clock.
    _clock: clock::Held,
}

/// Fails the test when a user manager command was refused on any thread, a worker's panic
/// included ([`crate::spawn::refused_user_manager`]).
impl Drop for Harness {
    fn drop(&mut self) {
        let refused = crate::spawn::refused_user_manager();
        if !std::thread::panicking() {
            assert!(refused.is_empty(), "a test ran user manager commands: {refused:?}");
        }
    }
}

impl Harness {
    pub fn new() -> Harness {
        Harness::with_config(Config::default())
    }

    pub fn with_config(config: Config) -> Harness {
        Harness::with_host(config, Host::Bare)
    }

    /// Under the config file `text`.
    pub fn with_toml(text: &str) -> Harness {
        Harness::with_config(Config::parse(text).unwrap_or_else(|e| panic!("{text}: {e}")))
    }

    /// With one 1024x768 output, TEST-1, and a client.
    pub fn screen_and_client(mut self) -> (Harness, TestClient) {
        self.output("TEST-1", 1024, 768);
        let c = self.connect();
        (self, c)
    }

    /// [`Harness::screen_and_client`] and the client's one window ([`Harness::map_toplevel`]).
    pub fn screen_and_window(
        mut self,
        app_id: &str,
        w: i32,
        h: i32,
    ) -> (Harness, TestClient, Toplevel) {
        self.output("TEST-1", 1024, 768);
        let (c, t) = self.client(app_id, w, h);
        (self, c, t)
    }

    /// Text in DejaVu Sans per subpixel on one 1024x768 RGB output, the pointer on it. The test
    /// set's Tahoma draws grey at the shell's sizes.
    pub fn subpixel_rgb() -> (Harness, Output) {
        let mut h = Harness::with_toml(
            "[fonts]\nfamily = [\"DejaVu Sans\"]\nantialias = true\nsubpixel = \"auto\"\n",
        );
        let out = h.output("TEST-1", 1024, 768);
        crate::output::set_panel_order(&out, crate::raster::Order::Rgb);
        h.pointer_to(500.0, 400.0);
        (h, out)
    }

    /// A state built for `host`, as `reprise --greeter` builds `Host::Greeter`'s.
    pub fn with_host(config: Config, host: Host) -> Harness {
        let event_loop: EventLoop<'static, State> = EventLoop::try_new().expect("event loop");
        let config_path = scratch().join("config.toml");
        let mut state = State::on_display(
            config,
            config_path,
            event_loop.handle(),
            event_loop.get_signal(),
            "wayland-test".into(),
            host,
        )
        .expect("headless state");
        // A lock would start the fingerprint conversation in /proc/self/exe, the test binary,
        // whenever the machine has the PAM service.
        state.lock.helpers.finger = |_| None;
        // The harness draws no session fade's black, so none may hide a screen.
        state.session_fade = crate::sessionfade::SessionFade::new(0);
        // The files a state rereads (`reload_remembered`, displays.toml): a write another test
        // queued would land in them.
        static HARNESSES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = HARNESSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let own = scratch().join(format!("harness-{n}"));
        let _ = std::fs::create_dir_all(&own);
        state.wm.kept.path = own.join("windows.toml");
        state.wm.file_dialog.path = own.join("filedialog.toml");
        state.saved_layouts.path = own.join("displays.toml");
        state.saved_layouts.first = own.join("login-displays.toml");
        state.recent = crate::recentdocs::RecentDocs::reading(own.join("recently-used.xbel"));
        Harness { event_loop, state, _clock: clock::Held::new() }
    }

    /// `[keyboard] layout = "us,de"` with one focused window, switched to de; the window's
    /// client has heard group 1.
    pub fn on_second_layout() -> (Harness, TestClient) {
        let mut h = Harness::with_toml("[keyboard]\nlayout = \"us,de\"\n");
        h.state.apply_keyboard();
        let (mut h, mut c, _) = h.screen_and_window("test.app", 300, 200);
        h.state.set_layout(1);
        h.roundtrip(&mut c);
        assert_eq!(c.side.group, 1, "the client hears de");
        (h, c)
    }

    /// The seat's layout group, the tray's, and the one `c` last heard.
    pub fn layout_heard(&mut self, c: &mut TestClient) -> (u32, u32, u32) {
        self.roundtrip(c);
        (self.state.active_layout(), self.state.key_input.layouts.current, c.side.group)
    }

    /// One turn of the loop: what is ready runs, then the turn's end (`State::turn_end`).
    pub fn dispatch(&mut self) {
        self.turn(Duration::ZERO);
    }

    /// [`Harness::dispatch`], waiting at most `wait` for something to be ready.
    fn turn(&mut self, wait: Duration) {
        self.event_loop.dispatch(Some(wait), &mut self.state).expect("dispatch");
        self.state.turn_end();
    }

    /// Runs `queue` from an idle callback, then one more turn, whose poll is to return at once. An
    /// idle that `queue` adds runs only after a poll returns.
    #[track_caller]
    pub fn after_idle(&mut self, queue: impl FnOnce(&mut State) + 'static) {
        let long = reprisebus::testbus::CEILING;
        self.state.handle.insert_idle(queue);
        self.dispatch();
        let started = std::time::Instant::now();
        self.event_loop.dispatch(Some(long), &mut self.state).expect("dispatch");
        assert!(started.elapsed() < long / 2, "the poll returned at once");
    }

    /// Turns of the loop while `ms` pass, so timers that long fire in their order. The first
    /// [`REAL_MS`] pass on the machine's clock, the rest on this thread's alone ([`clock`]), a
    /// millisecond a turn with no sleep. Wait for what another thread or a child brings with
    /// [`Harness::until`], and show that one brings nothing with [`Harness::wait_out`].
    pub fn run_for(&mut self, ms: u64) {
        let wait = Duration::from_millis(ms);
        let start = std::time::Instant::now();
        self.wait_out(ms.min(REAL_MS));
        while start.elapsed() < wait {
            clock::advance(Duration::from_millis(1));
            self.dispatch();
        }
    }

    /// Steps every running shell animation past its end, as a mapped window's task button fading
    /// in: the frames it asks on the machine's clock no longer mix with the asks a test counts.
    pub fn settle_animations(&mut self) {
        crate::animclock::step(&mut self.state, std::time::Instant::now() + Duration::from_secs(1));
    }

    /// Turns of the loop for `ms` on the machine's clock: the time another thread or a child
    /// gets to bring what the test then shows never came.
    pub fn wait_out(&mut self, ms: u64) {
        let end = std::time::Instant::now() + Duration::from_millis(ms);
        while std::time::Instant::now() < end {
            self.turn(SHORT);
        }
    }

    /// Turns of the loop until `done` holds, at most [`CEILING`].
    pub fn until(&mut self, what: &str, done: impl Fn(&State) -> bool) {
        let end = std::time::Instant::now() + CEILING;
        while !done(&self.state) {
            assert!(std::time::Instant::now() < end, "{what} within {CEILING:?}");
            self.turn(SHORT);
        }
    }

    /// [`Harness::until`] for what client `c` hears, a round trip of it on each turn.
    pub fn until_heard(
        &mut self,
        c: &mut TestClient,
        what: &str,
        done: impl Fn(&State, &TestClient) -> bool,
    ) {
        let end = std::time::Instant::now() + CEILING;
        while !done(&self.state, c) {
            assert!(std::time::Instant::now() < end, "{what} within {CEILING:?}");
            self.roundtrip(c);
            self.turn(SHORT);
        }
    }

    /// Every output shows a frame as the backend's render does afterwards: client surfaces enter
    /// the outputs they lie on. The harness has no backend, so nothing else does.
    pub fn show_frames(&mut self) {
        let scene = &mut self.state.scene;
        for output in scene.outputs().to_vec() {
            let pass = scene.surface_pass(&output);
            scene.update_surfaces(&pass, &Default::default());
        }
    }

    /// A `w`x`h` output at scale 1 put in the layout, as `backend::enable` does once it drives
    /// a connector, showing its wallpaper.
    pub fn output(&mut self, name: &str, w: i32, h: i32) -> Output {
        let output = self.add_output(name, w, h, None);
        self.dispatch();
        self.until_wallpaper_shown(&output);
        output
    }

    /// Turns the loop until `output` shows its wallpaper. A built-in draws on a thread and asks
    /// every output for a frame when it lands, which a test counting asks would see at any step.
    fn until_wallpaper_shown(&mut self, output: &Output) {
        let what = format!("{}'s wallpaper shows", output.name());
        self.until(&what, |s| s.wallpaper_ready(output));
    }

    /// [`Harness::output`] asking for its place at `at`, the turn left running, as each monitor
    /// of one connector scan comes.
    pub fn add_output(&mut self, name: &str, w: i32, h: i32, at: Option<(i32, i32)>) -> Output {
        self.add_monitor(name, "0", w, h, at)
    }

    /// [`Harness::output`] for a monitor whose EDID carries `serial`, so its monitor id is
    /// `Reprise|Test|<serial>` on any connector.
    pub fn monitor(&mut self, name: &str, serial: &str, w: i32, h: i32) -> Output {
        let output = self.add_monitor(name, serial, w, h, None);
        self.dispatch();
        self.until_wallpaper_shown(&output);
        output
    }

    fn add_monitor(
        &mut self,
        name: &str,
        serial: &str,
        w: i32,
        h: i32,
        at: Option<(i32, i32)>,
    ) -> Output {
        let output = Output::new(
            name.into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Reprise".into(),
                model: "Test".into(),
                serial_number: serial.into(),
            },
        );
        let mode = Mode { size: (w, h).into(), refresh: 60_000 };
        output.set_preferred(mode);
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(Scale::Fractional(1.0)),
            None,
        );
        let _global = output.create_global::<State>(&self.state.dh);
        crate::output::set_placement(&output, at.map(Into::into));
        self.state.scene.add_output(&output);
        self.state.output_added(&output);
        output
    }

    /// `output`'s monitor is pulled, and the loop turns.
    pub fn unplug(&mut self, output: &Output) {
        self.state.scene.remove_output(output);
        self.state.output_removed(output);
        self.dispatch();
    }

    /// `output` at `scale`, the layout and its windows after it.
    pub fn rescale(&mut self, output: &Output, scale: f64) {
        output.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
        self.state.update_layout();
    }

    /// [`Harness::output`] on a connector `backend::heads` lists, which `backend::disable` parks
    /// and `backend::enable` drives again.
    pub fn head(&mut self, name: &str, w: i32, h: i32) -> Output {
        let output = self.output(name, w, h);
        self.state.test_heads.push(output.clone());
        output
    }

    /// Move the computer's pointer to (`x`, `y`) and run the hover work its settle timer would.
    pub fn pointer_to(&mut self, x: f64, y: f64) {
        self.from(InputSource::Physical, |s| s.pointer_to(Point::from((x, y)), InputTime::now()));
        self.state.settle_pointer();
        self.dispatch();
    }

    pub fn button(&mut self, button: u32, pressed: bool) {
        let s = if pressed { ButtonState::Pressed } else { ButtonState::Released };
        self.from(InputSource::Physical, |st| st.handle_button(button, s, InputTime::now()));
        self.dispatch();
    }

    /// Handle what `f` does as input from `source`, then turn the loop.
    pub fn from<R>(&mut self, source: InputSource, f: impl FnOnce(&mut State) -> R) -> R {
        let r = self.state.with_source(source, f);
        self.dispatch();
        r
    }

    /// Key `code` (an evdev code) down or up from the remote side.
    pub fn remote_key(&mut self, code: u32, pressed: bool) {
        self.from(InputSource::Remote, |s| {
            s.handle_key((code + 8).into(), pressed, InputTime::now())
        });
    }

    /// The remote side's pointer to (`x`, `y`), its hover work run.
    pub fn remote_pointer_to(&mut self, x: f64, y: f64) {
        self.from(InputSource::Remote, |s| {
            s.pointer_to(Point::from((x, y)), InputTime::now());
            s.settle_pointer();
        });
    }

    pub fn remote_click(&mut self, x: f64, y: f64) {
        self.remote_pointer_to(x, y);
        for s in [ButtonState::Pressed, ButtonState::Released] {
            self.from(InputSource::Remote, |st| st.handle_button(LEFT, s, InputTime::now()));
        }
    }

    pub fn click(&mut self, x: f64, y: f64) {
        self.pointer_to(x, y);
        self.button(LEFT, true);
        self.button(LEFT, false);
    }

    /// The middle of part `r` of `bars[bar]`'s layout.
    pub fn bar_centre(&self, bar: usize, r: crate::raster::Rect) -> (f64, f64) {
        let shown = self.state.bar_drawn(&self.state.bars[bar].output).shown;
        (f64::from(shown.x + r.x + r.width / 2), f64::from(shown.y + r.y + r.height / 2))
    }

    /// The middle of window `w`'s content on the desktop.
    pub fn centre(&self, w: WindowId) -> (f64, f64) {
        let w = self.state.win(w).expect("the window");
        let r = w.geom.client;
        (f64::from(w.x + r.x + r.width / 2), f64::from(w.y + r.y + r.height / 2))
    }

    /// The middle of the close button in window `w`'s title bar.
    pub fn close_button(&self, w: WindowId) -> (f64, f64) {
        let w = self.state.win(w).expect("the window");
        let r = w.geom.button_rect(reprisekit::frame::CaptionButton::Close);
        (f64::from(w.x + r.x + r.width / 2), f64::from(w.y + r.y + r.height / 2))
    }

    /// A click in the middle of `t`'s content, where nothing lies over it.
    pub fn click_into(&mut self, c: &mut TestClient, t: Toplevel) {
        let (x, y) = self.centre(t.id);
        self.click(x, y);
        self.roundtrip(c);
        assert_eq!(self.state.focused, Some(t.id), "the click lands on {t:?}");
    }

    /// The first taskbar's drawn layout and state as a full draw gives them for `target`.
    pub fn bar_whole(&self, target: reprisekit::raster::Target) -> crate::raster::Canvas {
        let s = &self.state;
        let d = s.bars[0].drawn.as_ref().expect("the bar is drawn");
        let mut whole = crate::raster::Canvas::new(d.layout.width as u32, d.layout.height as u32);
        reprisekit::look::draw_taskbar(
            &mut whole,
            &s.config.theme.scaled(target.scale()),
            s.text.for_target(target),
            s.start_text.as_ref().unwrap_or(&s.text).for_target(target),
            &d.layout,
            &d.state,
        );
        whole
    }

    /// The command line after the program's name of each file job started.
    pub fn job_args(&self) -> Vec<Vec<String>> {
        (self.state.filejobs.jobs.iter())
            .map(|j| (j.args.iter()).map(|a| a.to_string_lossy().into_owned()).collect())
            .collect()
    }

    /// Lock mode as the portal starts it with remote `monitors`, each (x, y, width, height, scale
    /// percent). It lasts while the client and the object live.
    pub fn begin_lock_mode(
        &mut self,
        monitors: &[(i32, i32, i32, i32, u32)],
    ) -> (TestClient, LockScreen) {
        let mut portal = self.connect_portal();
        let lock = portal.lock_screen();
        lock.set_layout(monitors);
        self.roundtrip(&mut portal);
        assert!(crate::console::remote_side(&self.state), "lock mode starts");
        (portal, lock)
    }

    /// A click on dialog `i`'s close box.
    pub fn click_dialog_close(&mut self, i: usize) {
        let v = &self.state.dialogs.views[i];
        let r = v.layout.close.expect("a close box");
        let (x, y) = (v.x + r.x + r.width / 2, v.y + r.y + r.height / 2);
        self.click(f64::from(x), f64::from(y));
    }

    /// Key `code` (an evdev code) down or up on the seat's keyboard.
    pub fn key(&mut self, code: u32, pressed: bool) {
        self.from(InputSource::Physical, |s| {
            s.handle_key((code + 8).into(), pressed, InputTime::now())
        });
    }

    /// Key `code` down and up ([`Harness::key`]), a turn of the loop after each.
    pub fn tap_key(&mut self, code: u32) {
        self.key(code, true);
        self.key(code, false);
    }

    /// The clipboard history with one text in it.
    pub fn open_history(&mut self) {
        self.state.config.clipboard.history = true;
        let text: std::sync::Arc<[u8]> = std::sync::Arc::from(&b"x"[..]);
        let offers = vec![("text/plain;charset=utf-8".to_string(), text.clone())];
        let kind = crate::cliphistory::Kind::Text("x".into());
        let mark = reprisefs::dropdata::Mark::Host;
        self.state.panels.history.history.push(kind, text, offers, mark);
        self.state.toggle_clipview();
    }

    /// A new client and its one window ([`Harness::map_toplevel`]).
    pub fn client(&mut self, app_id: &str, w: i32, h: i32) -> (TestClient, Toplevel) {
        let mut c = self.connect();
        let t = self.map_toplevel(&mut c, app_id, w, h);
        (c, t)
    }

    /// A client on one end of a socket pair, its registry read.
    pub fn connect(&mut self) -> TestClient {
        self.connect_with(None, |_| {})
    }

    /// A new client whose input method holds the keyboard grab, as fcitx5 does while running.
    pub fn grabbing_input_method(&mut self) -> TestClient {
        let mut m = self.connect();
        m.input_method();
        self.roundtrip(&mut m);
        m.grab_keyboard(0);
        self.roundtrip(&mut m);
        assert!(
            crate::textinput::ime_holds_keyboard(&self.state.keyboard()),
            "the input method's grab holds the keyboard"
        );
        m
    }

    /// One that sends all its grab hears back through a virtual keyboard, as fcitx5 does.
    pub fn answering_input_method(&mut self) -> TestClient {
        let mut m = self.grabbing_input_method();
        m.side.ims[0].echo = Some(m.virtual_keyboard());
        self.roundtrip(&mut m);
        m
    }

    /// A client in a Flatpak sandbox.
    pub fn connect_sandboxed(&mut self) -> TestClient {
        self.connect_with(None, |d| d.sandbox.process = crate::sandbox::Process::Flatpak)
    }

    /// A client the global filter takes for the installed reprise-portal.
    pub fn connect_portal(&mut self) -> TestClient {
        self.connect_with(None, |d| {
            d.sandbox.pid = Some(crate::sandbox::TEST_PORTAL_PID);
        })
    }

    /// A client on the socket Flatpak's security context opened for `app_id`.
    pub fn connect_in_flatpak(&mut self, app_id: &str) -> TestClient {
        self.connect_with(Some(flatpak_context(app_id)), |d| {
            d.sandbox.process = crate::sandbox::Process::Flatpak
        })
    }

    /// A client in a strict snap running `<snap>_<app>` `snap_app`.
    pub fn connect_in_snap(&mut self, snap_app: &str) -> TestClient {
        self.connect_with(None, |d| {
            d.sandbox.process = crate::sandbox::Process::Snap;
            d.sandbox.app_id = Some(snap_app.into());
        })
    }

    /// [`Harness::connect_in_flatpak`] for a client [`State::client_pid`] takes for process `pid`.
    pub fn connect_in_flatpak_as(&mut self, app_id: &str, pid: i32) -> TestClient {
        self.connect_with(Some(flatpak_context(app_id)), |d| {
            stand_for(d, pid);
            d.sandbox.process = crate::sandbox::Process::Flatpak;
        })
    }

    /// A client [`State::client_pid`] takes for process `pid` while that runs; pick one above the
    /// kernel's pid limit so no real process answers to it.
    pub fn connect_as(&mut self, pid: i32) -> TestClient {
        self.connect_with(None, |d| stand_for(d, pid))
    }

    /// [`Harness::connect_as`] for a client that connected from the app scope `unit`.
    pub fn connect_from(&mut self, pid: i32, unit: &str) -> TestClient {
        self.connect_with(None, |d| {
            stand_for(d, pid);
            d.sandbox.scope = Some(unit.into());
        })
    }

    /// A client that connected as `pid` from the process `pidfd` holds, which may be another
    /// process by now.
    pub fn connect_held(&mut self, pid: i32, pidfd: std::os::fd::OwnedFd) -> TestClient {
        self.connect_with(None, |d| {
            d.pid = Some(pid);
            d.sandbox.pidfd = Some(pidfd);
        })
    }

    /// [`Harness::connect_as`] for a client in a Flatpak sandbox.
    pub fn connect_sandboxed_as(&mut self, pid: i32) -> TestClient {
        self.connect_with(None, |d| {
            stand_for(d, pid);
            d.sandbox.process = crate::sandbox::Process::Flatpak;
        })
    }

    fn connect_with(
        &mut self,
        context: Option<crate::sandbox::Sandbox>,
        edit: impl FnOnce(&mut ClientState),
    ) -> TestClient {
        let (server, conn) = self.insert_client(context, edit);
        let queue = conn.new_event_queue();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        let mut c = TestClient { queue, side: ClientSide::default(), server };
        self.roundtrip(&mut c);
        c.bind_globals();
        self.roundtrip(&mut c);
        c
    }

    /// The interfaces of the globals a program that connects at `path` is offered.
    pub fn offered_at(&mut self, path: &std::path::Path) -> std::collections::BTreeSet<String> {
        let stream = UnixStream::connect(path).expect("connect");
        let conn = Connection::from_socket(stream).expect("connection");
        let mut queue = conn.new_event_queue();
        conn.display().get_registry(&queue.handle(), ());
        let mut side = ClientSide::default();
        self.exchange(&mut queue, &mut side);
        side.globals.into_iter().map(|(_, interface, _)| interface).collect()
    }

    /// The two ends of a new client's socket pair.
    fn insert_client(
        &mut self,
        context: Option<crate::sandbox::Sandbox>,
        edit: impl FnOnce(&mut ClientState),
    ) -> (smithay::reexports::wayland_server::Client, Connection) {
        let (server, client) = UnixStream::pair().expect("socket pair");
        let mut data = ClientState::of_stream(&server, context);
        edit(&mut data);
        let server = crate::accept::insert_client(&mut self.state, server, data).expect("client");
        (server, Connection::from_socket(client).expect("connection"))
    }

    /// What client `c` reads as `mime` from the clipboard selection it last heard, turning the
    /// loop while the owner writes.
    pub fn paste(&mut self, c: &mut TestClient, mime: &str) -> Vec<u8> {
        let offer = c.side.selection.clone().expect("a clipboard selection");
        self.read_offer(c, |fd| offer.receive(mime.into(), fd))
    }

    /// What client `c` reads as `mime` from the primary selection its data control device
    /// ([`TestClient::control_device`]) last heard.
    pub fn paste_primary(&mut self, c: &mut TestClient, mime: &str) -> Vec<u8> {
        let offer = c.side.primary.clone().expect("a primary selection");
        self.read_offer(c, |fd| offer.receive(mime.into(), fd))
    }

    fn read_offer(
        &mut self,
        c: &mut TestClient,
        receive: impl FnOnce(std::os::fd::BorrowedFd<'_>),
    ) -> Vec<u8> {
        let reader = c.ask_offer(receive);
        self.read_asked(reader)
    }

    /// What a read of [`TestClient::ask_drag`] gets, turning the loop while the owner writes.
    pub fn read_asked(&mut self, reader: std::thread::JoinHandle<Vec<u8>>) -> Vec<u8> {
        self.until("the read ends", |_| reader.is_finished());
        reader.join().expect("reader")
    }

    /// The middle of the text field of the first open dialog.
    pub fn dialog_field(&self) -> (f64, f64) {
        let v = &self.state.dialogs.views[0];
        let r = v.dialog.field_rect().expect("a field");
        ((v.x + r.x + r.width / 2).into(), (v.y + r.y + r.height / 2).into())
    }

    /// Requests and events back and forth, four times: at most 16 KB of requests.
    pub fn roundtrip(&mut self, c: &mut TestClient) {
        self.exchange(&mut c.queue, &mut c.side);
    }

    fn exchange<D>(&mut self, queue: &mut EventQueue<D>, side: &mut D) {
        for _ in 0..4 {
            queue.flush().expect("client flush");
            self.dispatch();
            hear(queue, side);
        }
    }

    /// An xdg toplevel of `w`x`h` from `c`, configured and mapped with its first buffer. Its
    /// client draws each size a configure asks for.
    pub fn map_toplevel(&mut self, c: &mut TestClient, app_id: &str, w: i32, h: i32) -> Toplevel {
        self.map_toplevel_after(c, app_id, w, h, |_, _, _| {})
    }

    /// An xdg toplevel from `c` that runs `ask` before its initial commit, configured and not
    /// yet mapped; [`Harness::resize_self`] maps it.
    pub fn open_toplevel(
        &mut self,
        c: &mut TestClient,
        app_id: &str,
        ask: impl FnOnce(&xdg_toplevel::XdgToplevel),
    ) -> Toplevel {
        let before: Vec<WindowId> = self.state.windows.iter().map(|w| w.id).collect();
        let shell = c.toplevel(app_id, ask);
        self.roundtrip(c);
        let id = (self.state.windows.iter())
            .map(|w| w.id)
            .find(|id| !before.contains(id))
            .expect("the toplevel's window");
        Toplevel { id, shell }
    }

    /// [`Harness::map_toplevel`] titled `title` before it maps.
    pub fn map_titled(
        &mut self,
        c: &mut TestClient,
        app_id: &str,
        title: &str,
        (w, h): (i32, i32),
    ) -> Toplevel {
        self.map_toplevel_after(c, app_id, w, h, |hs, c, t| {
            c.side.shells[t.shell].toplevel.set_title(title.into());
            hs.roundtrip(c);
        })
    }

    /// [`Harness::map_toplevel`] for a dialog owned by `parent` and tagged `tag` before it
    /// maps, as a program's file dialog is.
    pub fn map_dialog(
        &mut self,
        c: &mut TestClient,
        app_id: &str,
        parent: Option<Toplevel>,
        tag: &str,
        (w, h): (i32, i32),
    ) -> Toplevel {
        self.map_toplevel_after(c, app_id, w, h, |hs, c, t| {
            if let Some(p) = parent {
                let owner = c.side.shells[p.shell].toplevel.clone();
                c.side.shells[t.shell].toplevel.set_parent(Some(&owner));
                hs.roundtrip(c);
            }
            hs.state.set_tag(t.id, tag);
            hs.roundtrip(c);
        })
    }

    /// [`Harness::map_toplevel`] for a child of `parent` that xdg-dialog marks modal before it
    /// maps.
    pub fn map_modal(
        &mut self,
        c: &mut TestClient,
        app_id: &str,
        parent: Toplevel,
        size: (i32, i32),
    ) -> Toplevel {
        self.map_modal_of(c, app_id, Some(parent), size)
    }

    /// Gives `child` a parent of another client, as `set_parent_of` of xdg-foreign does.
    pub fn import_parent(&mut self, child: Toplevel, parent: Toplevel) {
        use smithay::wayland::shell::xdg::XdgToplevelSurfaceData;
        let surface = |t: Toplevel| self.state.win(t.id).expect("a window").wl_surface().clone();
        let owner = surface(parent);
        smithay::wayland::compositor::with_states(&surface(child), |s| {
            let data = s.data_map.get::<XdgToplevelSurfaceData>().expect("a toplevel");
            reprisebus::mutex::lock(data).parent = Some(owner);
        });
        self.state.on_parent_changed(child.id);
    }

    /// [`Harness::map_modal`] with no parent when `parent` is None, as a background service's
    /// password box is.
    pub fn map_modal_of(
        &mut self,
        c: &mut TestClient,
        app_id: &str,
        parent: Option<Toplevel>,
        (w, h): (i32, i32),
    ) -> Toplevel {
        use wayland_protocols::xdg::dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1;
        self.map_toplevel_after(c, app_id, w, h, |hs, c, t| {
            let owner = parent.map(|p| c.side.shells[p.shell].toplevel.clone());
            let toplevel = c.side.shells[t.shell].toplevel.clone();
            toplevel.set_parent(owner.as_ref());
            let wm: XdgWmDialogV1 = c.bind("xdg_wm_dialog_v1", 1);
            wm.get_xdg_dialog(&toplevel, &c.qh(), ()).set_modal();
            hs.roundtrip(c);
        })
    }

    /// [`Harness::map_toplevel`] running `setup` between the initial commit and the first buffer.
    pub fn map_toplevel_after(
        &mut self,
        c: &mut TestClient,
        app_id: &str,
        w: i32,
        h: i32,
        setup: impl FnOnce(&mut Harness, &mut TestClient, Toplevel),
    ) -> Toplevel {
        let t = self.open_toplevel(c, app_id, |_| {});
        setup(self, c, t);
        self.resize_self(c, t, w, h);
        assert!(
            self.state.win(t.id).is_some_and(|w| w.mapped),
            "the toplevel maps with its first buffer"
        );
        t
    }

    /// `t`'s client draws itself at `w`x`h` without being asked, as a program fitting new
    /// bounds or a new text size does.
    pub fn resize_self(&mut self, c: &mut TestClient, t: Toplevel, w: i32, h: i32) {
        c.side.shells[t.shell].size = (w, h);
        c.draw(&c.side.shells[t.shell].surface, w, h);
        self.roundtrip(c);
    }

    /// `t`'s client commits a new buffer of its size, every pixel `argb`, as a video does.
    pub fn draw_self(&mut self, c: &mut TestClient, t: Toplevel, argb: u32) {
        let shell = &c.side.shells[t.shell];
        c.attach(&shell.surface, shell.size, argb);
        self.roundtrip(c);
    }

    /// [`Harness::draw_self`] damaging only `damage` (x, y, w, h in buffer pixels), as a
    /// program redrawing part of itself does.
    pub fn draw_part(
        &mut self,
        c: &mut TestClient,
        t: Toplevel,
        argb: u32,
        damage: (i32, i32, i32, i32),
    ) {
        let shell = &c.side.shells[t.shell];
        let shm = c.side.shm.as_ref().expect("wl_shm");
        attach_damaged(shm, &c.qh(), &shell.surface, shell.size, argb, damage);
        self.roundtrip(c);
    }

    /// [`Harness::draw_self`] with the whole surface marked opaque, as a program drawing no
    /// transparency does.
    pub fn draw_opaque(&mut self, c: &mut TestClient, t: Toplevel, argb: u32) {
        let qh = c.qh();
        let region = (c.side.compositor.as_ref()).expect("wl_compositor").create_region(&qh, ());
        region.add(0, 0, 1 << 16, 1 << 16);
        c.side.shells[t.shell].surface.set_opaque_region(Some(&region));
        region.destroy();
        self.draw_self(c, t, argb);
    }

    /// A mapped `w`x`h` xdg popup on `t` that asks for the seat's grab as a menu does: under the
    /// serial of the press that is held, else of the last keyboard enter.
    pub fn map_popup(&mut self, c: &mut TestClient, t: Toplevel, w: i32, h: i32) -> Popup {
        self.map_popup_with(c, t, w, h, |p| p.set_anchor_rect(0, 0, 1, 1))
    }

    /// [`Harness::map_popup`] with `place` setting the positioner's anchor, gravity and
    /// constraint adjustments.
    pub fn map_popup_with(
        &mut self,
        c: &mut TestClient,
        t: Toplevel,
        w: i32,
        h: i32,
        place: impl FnOnce(&xdg_positioner::XdgPositioner),
    ) -> Popup {
        self.open_popup(c, t, (w, h), true, place)
    }

    /// [`Harness::map_popup`] without a grab, as a list under a field being typed into opens.
    pub fn map_popup_ungrabbed(
        &mut self,
        c: &mut TestClient,
        t: Toplevel,
        size: (i32, i32),
    ) -> Popup {
        self.open_popup(c, t, size, false, |p| p.set_anchor_rect(0, 0, 1, 1))
    }

    fn open_popup(
        &mut self,
        c: &mut TestClient,
        t: Toplevel,
        (w, h): (i32, i32),
        grabs: bool,
        place: impl FnOnce(&xdg_positioner::XdgPositioner),
    ) -> Popup {
        let p = c.popup(Some(&c.side.shells[t.shell].xdg), (w, h), place);
        if grabs {
            let side = &c.side;
            let pressed = side.buttons.last().is_some_and(|&(_, down)| down);
            p.popup.grab(c.seat(), if pressed { side.button_serial } else { side.enter_serial });
        }
        p.surface.commit();
        self.roundtrip(c);
        c.draw(&p.surface, w, h);
        self.roundtrip(c);
        p
    }

    /// A `wl_surface` from `c` with no role, as `c` sees it.
    pub fn bare_client_surface(&mut self, c: &mut TestClient) -> WlSurface {
        let surface = c.surface();
        self.roundtrip(c);
        surface
    }

    /// The interface and code of the protocol error `c` caused, once the compositor read it; `on`
    /// is any object of `c`.
    pub fn protocol_error(
        &mut self,
        c: &mut TestClient,
        on: &impl wc::Proxy,
    ) -> Option<(String, u32)> {
        c.queue.flush().expect("client flush");
        self.dispatch();
        if let Some(guard) = c.queue.prepare_read() {
            let _ = guard.read();
        }
        let _ = c.queue.dispatch_pending(&mut c.side);
        let error = wc::Connection::from_backend(on.backend().upgrade()?).protocol_error()?;
        Some((error.object_interface, error.code))
    }

    /// The compositor's side of `theirs`, an object of client `c`.
    pub fn server_object<R>(&self, c: &TestClient, theirs: &impl wc::Proxy) -> R
    where
        R: smithay::reexports::wayland_server::Resource + 'static,
    {
        (c.server.object_from_protocol_id(&self.state.dh, theirs.id().protocol_id()))
            .expect("the object on the compositor's side")
    }

    /// A `wl_surface` from `c` with no role yet, as the compositor sees it.
    pub fn bare_surface(
        &mut self,
        c: &mut TestClient,
    ) -> smithay::reexports::wayland_server::protocol::wl_surface::WlSurface {
        let surface = self.bare_client_surface(c);
        self.server_object(c, &surface)
    }

    /// A `wl_surface` from `c` with no role and a committed `w`x`h` buffer, as the compositor
    /// sees it.
    pub fn bare_surface_drawn(
        &mut self,
        c: &mut TestClient,
        w: i32,
        h: i32,
    ) -> smithay::reexports::wayland_server::protocol::wl_surface::WlSurface {
        let surface = self.bare_client_surface(c);
        c.draw(&surface, w, h);
        self.roundtrip(c);
        self.server_object(c, &surface)
    }

    /// A desynchronized `w`x`h` subsurface of `t` at `(x, y)` from its top-left, filled with
    /// `argb`, as the compositor sees it, and the client's hold on it.
    pub fn map_subsurface(
        &mut self,
        c: &mut TestClient,
        t: Toplevel,
        (x, y): (i32, i32),
        (w, h): (i32, i32),
        argb: u32,
    ) -> (
        smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        wc::protocol::wl_subsurface::WlSubsurface,
    ) {
        let parent = c.side.shells[t.shell].surface.clone();
        let surface = self.bare_client_surface(c);
        let sub: wc::protocol::wl_subcompositor::WlSubcompositor = c.bind("wl_subcompositor", 1);
        let subsurface = sub.get_subsurface(&surface, &parent, &c.qh(), ());
        subsurface.set_position(x, y);
        subsurface.set_desync();
        c.attach(&surface, (w, h), argb);
        parent.commit();
        self.roundtrip(c);
        (self.server_object(c, &surface), subsurface)
    }

    /// `c` confines the pointer to `t`'s whole surface, for as long as `t` lives.
    pub fn confine_pointer(&mut self, c: &mut TestClient, t: Toplevel) {
        self.confine_pointer_in(c, t, None);
    }

    /// `c` confines the pointer to `t`'s surface, within the rect `(x, y, w, h)` when given.
    pub fn confine_pointer_in(
        &mut self,
        c: &mut TestClient,
        t: Toplevel,
        rect: Option<(i32, i32, i32, i32)>,
    ) {
        let constraints: ZwpPointerConstraintsV1 = c.bind("zwp_pointer_constraints_v1", 1);
        let qh = c.qh();
        let region = rect.map(|(x, y, w, h)| {
            let region =
                (c.side.compositor.as_ref()).expect("wl_compositor").create_region(&qh, ());
            region.add(x, y, w, h);
            region
        });
        let surface = c.side.shells[t.shell].surface.clone();
        let pointer = c.side.pointer.clone().expect("wl_pointer");
        constraints.confine_pointer(
            &surface,
            &pointer,
            region.as_ref(),
            Lifetime::Persistent,
            &qh,
            (),
        );
        self.roundtrip(c);
    }

    /// `c` locks the pointer on `t`'s surface, `oneshot` or persistent, with cursor position hint
    /// `(x, y)` committed.
    pub fn lock_pointer(
        &mut self,
        c: &mut TestClient,
        t: Toplevel,
        oneshot: bool,
        (x, y): (f64, f64),
    ) -> wayland_protocols::wp::pointer_constraints::zv1::client::zwp_locked_pointer_v1::ZwpLockedPointerV1
{
        let constraints: ZwpPointerConstraintsV1 = c.bind("zwp_pointer_constraints_v1", 1);
        let surface = c.side.shells[t.shell].surface.clone();
        let pointer = c.side.pointer.clone().expect("wl_pointer");
        let lifetime = if oneshot { Lifetime::Oneshot } else { Lifetime::Persistent };
        let lock = constraints.lock_pointer(&surface, &pointer, None, lifetime, &c.qh(), ());
        lock.set_cursor_position_hint(x, y);
        surface.commit();
        self.roundtrip(c);
        lock
    }

    /// The `wl_output` `c` bound as it connected for the output named `name`.
    pub fn bound_output(&self, c: &TestClient, name: &str) -> WlOutput {
        use smithay::reexports::wayland_server::protocol::wl_output::WlOutput as ServerOutput;
        use wc::Proxy;
        (c.side.outputs.iter())
            .find(|o| {
                let id = o.id().protocol_id();
                c.server
                    .object_from_protocol_id::<ServerOutput>(&self.state.dh, id)
                    .ok()
                    .and_then(|r| Output::from_resource(&r))
                    .is_some_and(|out| out.name() == name)
            })
            .cloned()
            .unwrap_or_else(|| panic!("{name} bound"))
    }

    /// A flyout as `repriseapp` opens one: an overlay layer surface over the whole output that
    /// holds the keyboard outright, configured and mapped with its first buffer.
    pub fn map_flyout(&mut self, c: &mut TestClient) -> WlSurface {
        self.map_exclusive_layer(c, zwlr_layer_shell_v1::Layer::Overlay)
    }

    /// A full-output surface on `layer` asking for the keyboard outright, configured and
    /// mapped with its first buffer.
    pub fn map_exclusive_layer(
        &mut self,
        c: &mut TestClient,
        layer: zwlr_layer_shell_v1::Layer,
    ) -> WlSurface {
        self.map_exclusive_layer_on(c, None, layer).0
    }

    /// [`Harness::map_exclusive_layer`] on `output`, or where the compositor puts it for None.
    pub fn map_exclusive_layer_on(
        &mut self,
        c: &mut TestClient,
        output: Option<&WlOutput>,
        layer: zwlr_layer_shell_v1::Layer,
    ) -> (WlSurface, ZwlrLayerSurfaceV1) {
        let (surface, layer) = c.layer_surface(output, layer, "test.flyout");
        use zwlr_layer_surface_v1::KeyboardInteractivity;
        layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        surface.commit();
        self.roundtrip(c);
        self.roundtrip(c);
        (surface, layer)
    }

    /// `c` binds ext-background-effect-v1 and sets `surface`'s blur region to `rects` (x, y, w, h),
    /// then commits. The returned object keeps the region.
    pub fn set_blur_region(
        &mut self,
        c: &mut TestClient,
        surface: &WlSurface,
        rects: &[(i32, i32, i32, i32)],
    ) -> (ExtBackgroundEffectManagerV1, ExtBackgroundEffectSurfaceV1) {
        let qh = c.qh();
        let manager: ExtBackgroundEffectManagerV1 = c.bind("ext_background_effect_manager_v1", 1);
        let effect = manager.get_background_effect(surface, &qh, ());
        self.reset_blur_region(c, surface, &effect, Some(rects));
        (manager, effect)
    }

    /// `effect` sets its surface's blur region to `rects`, or to none, and `surface` commits.
    pub fn reset_blur_region(
        &mut self,
        c: &mut TestClient,
        surface: &WlSurface,
        effect: &ExtBackgroundEffectSurfaceV1,
        rects: Option<&[(i32, i32, i32, i32)]>,
    ) {
        let qh = c.qh();
        let compositor = c.side.compositor.as_ref().expect("wl_compositor");
        let region = rects.map(|rects| {
            let region = compositor.create_region(&qh, ());
            for &(x, y, w, h) in rects {
                region.add(x, y, w, h);
            }
            region
        });
        effect.set_blur_region(region.as_ref());
        if let Some(region) = region {
            region.destroy();
        }
        surface.commit();
        self.roundtrip(c);
    }

    /// A full-width panel on the bottom layer (under the windows) of the output under the
    /// pointer, anchored to its top and reserving `zone` px, configured and mapped.
    pub fn map_reserving_panel(&mut self, c: &mut TestClient, zone: i32) -> WlSurface {
        let bottom = zwlr_layer_shell_v1::Layer::Bottom;
        let (surface, layer) = c.layer_surface(None, bottom, "test.panel");
        layer.set_anchor(Anchor::Top | Anchor::Left | Anchor::Right);
        layer.set_size(0, zone as u32);
        layer.set_exclusive_zone(zone);
        surface.commit();
        self.roundtrip(c);
        self.roundtrip(c);
        surface
    }

    /// A `w`x`h` xdg popup on a fresh top-layer panel in the output's top-left corner, both
    /// mapped with their first buffers, as a panel's menu opens.
    pub fn map_layer_popup(&mut self, c: &mut TestClient, w: i32, h: i32) -> Popup {
        let panel = self.map_panel(c);
        self.panel_popup(c, &panel, w, h, false)
    }

    /// A 200x30 top-layer panel in the top-left corner of the output the compositor picks.
    pub fn map_panel(&mut self, c: &mut TestClient) -> ZwlrLayerSurfaceV1 {
        let top = zwlr_layer_shell_v1::Layer::Top;
        let (panel, layer) = c.layer_surface(None, top, "test.panel");
        layer.set_anchor(Anchor::Top | Anchor::Left);
        layer.set_size(200, 30);
        panel.commit();
        self.roundtrip(c);
        self.roundtrip(c);
        layer
    }

    /// A `w`x`h` xdg popup on `panel` below its top edge, mapped with its first buffer; with
    /// `grab`, it asks for the seat's grab under the client's last enter or press serial, as a
    /// menu does.
    pub fn panel_popup(
        &mut self,
        c: &mut TestClient,
        panel: &ZwlrLayerSurfaceV1,
        w: i32,
        h: i32,
        grab: bool,
    ) -> Popup {
        let p = c.popup(None, (w, h), |p| p.set_anchor_rect(0, 0, 1, 30));
        panel.get_popup(&p.popup);
        if grab {
            p.popup.grab(c.seat(), c.side.enter_serial.max(c.side.button_serial));
        }
        p.surface.commit();
        self.roundtrip(c);
        c.draw(&p.surface, w, h);
        self.roundtrip(c);
        p
    }

    /// `c` takes the session lock without a lock surface yet.
    pub fn take_lock(&mut self, c: &mut TestClient) -> ExtSessionLockV1 {
        let qh = c.qh();
        let lock =
            (c.side.lock_manager.as_ref()).expect("ext_session_lock_manager_v1").lock(&qh, ());
        self.roundtrip(c);
        lock
    }

    /// A locker's lock from `c` with one lock surface on the client's first `wl_output`,
    /// configured and mapped with its first buffer.
    pub fn map_lock_surface(&mut self, c: &mut TestClient) -> (ExtSessionLockV1, WlSurface) {
        let qh = c.qh();
        let lock =
            (c.side.lock_manager.as_ref()).expect("ext_session_lock_manager_v1").lock(&qh, ());
        let surface = c.surface();
        let output = c.side.outputs.first().expect("a wl_output");
        lock.get_lock_surface(&surface, output, &qh, surface.clone());
        self.roundtrip(c);
        self.roundtrip(c);
        (lock, surface)
    }

    /// A libei client of `kind` on a socket pair, as the portal hands one out, that binds the
    /// keyboard and text on the seat it is offered; returns once the compositor made its device.
    pub fn ei_keyboard(&mut self, kind: crate::eis::Kind) -> EiPeer {
        self.ei_keyboard_as(kind, false, crate::inputproto::DEVICE_KEYBOARD, "")
    }

    /// [`Harness::ei_keyboard`] for the remote desktop server's sender, which counts as present
    /// and binds the pointer too.
    pub fn ei_remote_session(&mut self) -> EiPeer {
        use crate::inputproto::{DEVICE_KEYBOARD, DEVICE_POINTER};
        self.ei_keyboard_as(crate::eis::Kind::Sender, true, DEVICE_KEYBOARD | DEVICE_POINTER, "")
    }

    /// [`Harness::ei_keyboard`] with `present`, the `devices` mask it binds and the `app` the
    /// portal named for it.
    pub fn ei_keyboard_as(
        &mut self,
        kind: crate::eis::Kind,
        present: bool,
        devices: u32,
        app: &str,
    ) -> EiPeer {
        self.ei_peer(kind, present, None, devices, app)
    }

    /// [`Harness::ei_keyboard_as`], for the receiver of `capture` when given.
    pub fn ei_peer(
        &mut self,
        kind: crate::eis::Kind,
        present: bool,
        capture: Option<crate::inputcapture::CaptureId>,
        devices: u32,
        app: &str,
    ) -> EiPeer {
        use reis::{
            PendingRequestResult, ei,
            event::{EiEvent, EiEventConverter},
            handshake::EiHandshaker,
        };
        let (ours, theirs) = UnixStream::pair().expect("socket pair");
        let id = (self.state)
            .eis_connect(ours.into(), kind, present, capture, devices, app.into())
            .expect("eis_connect");
        let context = ei::Context::new(theirs).expect("ei context");
        let context_type = match kind {
            crate::eis::Kind::Sender => ei::handshake::ContextType::Sender,
            crate::eis::Kind::Receiver => ei::handshake::ContextType::Receiver,
        };
        let mut handshaker = EiHandshaker::new("reprise-test", context_type);
        let mut events: Option<EiEventConverter> = None;
        let mut heard = Vec::new();
        for _ in 0..200 {
            self.run_for(5);
            let _ = context.read();
            while let Some(r) = context.pending_event() {
                let PendingRequestResult::Request(ev) = r else {
                    panic!("the compositor sent the ei client something it cannot parse");
                };
                match &mut events {
                    None => {
                        if let Some(resp) = handshaker.handle_event(ev).expect("handshake") {
                            events = Some(EiEventConverter::new(&context, resp));
                        }
                    }
                    Some(conv) => conv.handle_event(ev).expect("ei event"),
                }
            }
            while let Some(e) = events.as_mut().and_then(|c| c.next_event()) {
                match e {
                    EiEvent::SeatAdded(s) => {
                        s.seat.bind_capabilities(crate::eis::allowed_caps(devices))
                    }
                    other => heard.push(other),
                }
            }
            let _ = context.flush();
            let bound = self.state.inputproto.eis.get(id);
            if bound.is_some_and(|c| c.devices.is_some())
                && let Some(events) = events
            {
                return EiPeer { id, context, events, heard };
            }
        }
        panic!("the ei client never got its keyboard");
    }

    /// Turn the loop and add what the compositor sent `peer` to its `heard`.
    pub fn ei_hear(&mut self, peer: &mut EiPeer) {
        self.run_for(5);
        let _ = peer.context.read();
        while let Some(r) = peer.context.pending_event() {
            let reis::PendingRequestResult::Request(ev) = r else {
                panic!("the compositor sent the ei client something it cannot parse");
            };
            peer.events.handle_event(ev).expect("ei event");
        }
        peer.heard.extend(std::iter::from_fn(|| peer.events.next_event()));
    }

    /// Close `peer`'s socket and turn the loop until the compositor has let it go.
    pub fn ei_close(&mut self, peer: EiPeer) {
        let id = peer.id;
        hang_up(&peer.context);
        drop(peer);
        self.until("the compositor lets the closed ei client go", |s| {
            s.inputproto.eis.get(id).is_none()
        });
    }
}

/// Shuts `socket` down for both directions. A child another test forks holds a copy of every fd
/// until it execs, so a drop alone can leave the socket open past the next loop turn.
pub fn hang_up(socket: &impl AsFd) {
    rustix::net::shutdown(socket, rustix::net::Shutdown::Both).expect("shutdown");
}

/// A connected libei client from [`Harness::ei_keyboard`]; dropping it closes its socket.
pub struct EiPeer {
    pub id: crate::eis::EisId,
    pub context: reis::ei::Context,
    events: reis::event::EiEventConverter,
    /// What the compositor sent past the seat, oldest first.
    pub heard: Vec<reis::event::EiEvent>,
}

/// A client's xdg popup.
pub struct Popup {
    pub surface: WlSurface,
    pub xdg: xdg_surface::XdgSurface,
    pub popup: xdg_popup::XdgPopup,
}

/// A client's toplevel: the window it made and its index in [`ClientSide::shells`].
#[derive(Clone, Copy, Debug)]
pub struct Toplevel {
    pub id: WindowId,
    pub shell: usize,
}

impl From<Toplevel> for WindowId {
    fn from(t: Toplevel) -> WindowId {
        t.id
    }
}

fn hear<D>(queue: &mut EventQueue<D>, side: &mut D) {
    if let Some(guard) = queue.prepare_read() {
        let _ = guard.read();
    }
    queue.dispatch_pending(side).expect("client dispatch");
}

pub struct TestClient {
    pub queue: EventQueue<ClientSide>,
    pub side: ClientSide,
    /// The compositor's side of the connection.
    pub server: smithay::reexports::wayland_server::Client,
}

impl TestClient {
    /// Whether `t`'s last toplevel configure carried the suspended state.
    pub fn heard_suspended(&self, t: Toplevel) -> bool {
        self.side.shells[t.shell].suspended.last() == Some(&true)
    }

    /// The keys its `wl_keyboard`s heard, without the modifiers.
    pub fn keys_heard(&self) -> Vec<(u32, bool)> {
        (self.side.key_log.iter())
            .filter_map(|k| match *k {
                KeyHeard::Key(code, down) => Some((code, down)),
                KeyHeard::Mods(_) => None,
            })
            .collect()
    }

    /// Each press its `wl_keyboard`s heard, with the modifiers it is read with.
    pub fn presses_read(&self) -> Vec<(u32, u32)> {
        let (mut mods, mut read) = (0, Vec::new());
        for heard in &self.side.key_log {
            match *heard {
                KeyHeard::Mods(m) => mods = m,
                KeyHeard::Key(code, true) => read.push((code, mods)),
                KeyHeard::Key(_, false) => {}
            }
        }
        read
    }

    pub fn qh(&self) -> QueueHandle<ClientSide> {
        self.queue.handle()
    }

    /// A new `wl_surface` with no role.
    pub fn surface(&self) -> WlSurface {
        (self.side.compositor.as_ref()).expect("wl_compositor").create_surface(&self.qh(), ())
    }

    /// A 1x1 xdg popup on `parent`, not yet committed.
    pub fn popup_on(&self, parent: &xdg_surface::XdgSurface) -> Popup {
        self.popup(Some(parent), (1, 1), |p| p.set_anchor_rect(0, 0, 1, 1))
    }

    /// A `w`x`h` xdg popup, not yet committed. One for a layer surface has no `parent`.
    fn popup(
        &self,
        parent: Option<&xdg_surface::XdgSurface>,
        (w, h): (i32, i32),
        place: impl FnOnce(&xdg_positioner::XdgPositioner),
    ) -> Popup {
        let qh = self.qh();
        let wm = self.side.wm_base.as_ref().expect("xdg_wm_base");
        let surface = self.surface();
        let xdg = wm.get_xdg_surface(&surface, &qh, ());
        let positioner = wm.create_positioner(&qh, ());
        positioner.set_size(w, h);
        place(&positioner);
        let popup = xdg.get_popup(parent, &positioner, &qh, ());
        positioner.destroy();
        Popup { surface, xdg, popup }
    }

    /// A surface in the layer-shell role, not yet committed.
    fn layer_surface(
        &self,
        output: Option<&WlOutput>,
        layer: zwlr_layer_shell_v1::Layer,
        namespace: &str,
    ) -> (WlSurface, ZwlrLayerSurfaceV1) {
        let surface = self.surface();
        let shell = self.side.layer_shell.as_ref().expect("zwlr_layer_shell_v1");
        let (qh, name) = (self.qh(), namespace.to_string());
        let role = shell.get_layer_surface(&surface, output, layer, name, &qh, surface.clone());
        (surface, role)
    }

    /// Takes in what the compositor sent, and answers it.
    pub fn hear(&mut self) {
        hear(&mut self.queue, &mut self.side);
    }

    /// Closes the connection as a client that exits does; the compositor reads the hang-up on
    /// its next turn ([`hang_up`]).
    pub fn hang_up(self) {
        let registry = self.side.registry.as_ref().expect("wl_registry");
        let backend = wc::Proxy::backend(registry).upgrade().expect("connected");
        hang_up(&backend.poll_fd());
    }

    /// Request `opcode` of object `id` with `args` as they are, past the checks of the client library.
    pub fn send_raw(&self, id: u32, opcode: u16, args: &[u32]) {
        let size = u32::try_from(8 + 4 * args.len()).expect("a short request");
        let words = [id, size << 16 | u32::from(opcode)].into_iter().chain(args.iter().copied());
        let bytes: Vec<u8> = words.flat_map(u32::to_ne_bytes).collect();
        let registry = self.side.registry.as_ref().expect("wl_registry");
        let backend = wc::Proxy::backend(registry).upgrade().expect("connected");
        rustix::io::write(backend.poll_fd(), &bytes).expect("the request");
    }

    /// Bind global `interface` at `version` for a protocol whose objects send no events.
    pub fn bind<I>(&self, interface: &str, version: u32) -> I
    where
        I: wc::Proxy + 'static,
        ClientSide: wc::Dispatch<I, ()>,
    {
        let name = (self.side.globals.iter())
            .find(|(_, i, _)| i == interface)
            .map(|(n, _, _)| *n)
            .unwrap_or_else(|| panic!("{interface} is offered"));
        (self.side.registry.as_ref()).expect("wl_registry").bind(name, version, &self.qh(), ())
    }

    /// Ask for the presentation feedback of `surface`'s next commit; the cell holds its outcome
    /// once heard.
    pub fn presentation_feedback(&self, surface: &WlSurface) -> Feedback {
        let presentation: wp_presentation::WpPresentation = self.bind("wp_presentation", 1);
        let heard = Feedback::default();
        presentation.feedback(surface, &self.qh(), heard.clone());
        heard
    }

    /// Ask for a frame callback on `surface`'s next commit; the flag is set once it is done.
    pub fn frame(&self, surface: &WlSurface) -> FrameDone {
        let done = FrameDone::default();
        surface.frame(&self.qh(), done.clone());
        done
    }

    /// Bind the wlr foreign-toplevel manager, as a bar or dock does.
    pub fn watch_toplevels(&self) -> ZwlrForeignToplevelManagerV1 {
        self.bind("zwlr_foreign_toplevel_manager_v1", 3)
    }

    /// The parent each manager of [`TestClient::watch_toplevels`] was last told for the window
    /// `app_id`: its manager's place among them and its app id.
    pub fn listed_parents(&self, app_id: &str) -> Vec<Option<(usize, String)>> {
        let listed = &self.side.listed;
        let mut managers = Vec::new();
        for l in listed {
            if !managers.contains(&&l.manager) {
                managers.push(&l.manager);
            }
        }
        (listed.iter().filter(|l| l.app_id == app_id))
            .map(|l| {
                let p = listed.iter().find(|p| Some(&p.toplevel) == l.parent.as_ref())?;
                Some((managers.iter().position(|m| **m == p.manager)?, p.app_id.clone()))
            })
            .collect()
    }

    /// The handle a manager of [`TestClient::watch_toplevels`] gave for the window `app_id`.
    pub fn listed(&self, app_id: &str) -> &ZwlrForeignToplevelHandleV1 {
        let listed = self.side.listed.iter().find(|l| l.app_id == app_id);
        &listed.expect("a listed window").toplevel
    }

    /// The `wl_output`s bound when the client connected, in the registry's order.
    pub fn outputs(&self) -> &[WlOutput] {
        &self.side.outputs
    }

    /// The interfaces of the globals its registry offered.
    pub fn offered(&self) -> std::collections::BTreeSet<&str> {
        self.side.globals.iter().map(|(_, i, _)| i.as_str()).collect()
    }

    /// Bind `reprise_window_v1`; its events land in [`ClientSide::on_top`],
    /// [`ClientSide::keyboard_kept`] and [`ClientSide::tool_frames`].
    pub fn bind_window(&self) -> window_client::reprise_window_v1::RepriseWindowV1 {
        self.bind("reprise_window_v1", 4)
    }

    pub fn bind_tabs(&self) -> tabs_client::reprise_tabs_v1::RepriseTabsV1 {
        self.bind("reprise_tabs_v1", 1)
    }

    /// Bind `reprise_input_v1` v5 and watch the sandboxed apps with a window, as the portal
    /// does; the events land in [`ClientSide::sandboxed`].
    pub fn watch_sandboxed(&self) -> input_client::reprise_sandboxed_v1::RepriseSandboxedV1 {
        let input: input_client::reprise_input_v1::RepriseInputV1 =
            self.bind("reprise_input_v1", 5);
        input.watch_sandboxed(&self.qh(), ())
    }

    fn bind_globals(&mut self) {
        let qh = self.qh();
        let Some(registry) = self.side.registry.clone() else {
            return;
        };
        for (name, interface, version) in self.side.globals.clone() {
            match interface.as_str() {
                "wl_compositor" => {
                    self.side.compositor = Some(registry.bind(name, version.min(6), &qh, ()));
                }
                "wl_shm" => self.side.shm = Some(registry.bind(name, 1, &qh, ())),
                "xdg_wm_base" => {
                    self.side.wm_base = Some(registry.bind(name, version.min(6), &qh, ()));
                }
                "xdg_activation_v1" => {
                    self.side.activation = Some(registry.bind(name, 1, &qh, ()));
                }
                "wl_seat" => {
                    let seat: wl_seat::WlSeat = registry.bind(name, version.min(7), &qh, ());
                    self.side.keyboard = Some(seat.get_keyboard(&qh, ()));
                    self.side.pointer = Some(seat.get_pointer(&qh, ()));
                    self.side.seat = Some(seat);
                }
                "wl_data_device_manager" => {
                    self.side.data_manager = Some(registry.bind(name, version.min(3), &qh, ()));
                }
                "ext_data_control_manager_v1" => {
                    self.side.data_control = Some(registry.bind(name, 1, &qh, ()));
                }
                "zwp_input_method_manager_v2" => {
                    self.side.im_manager = Some(registry.bind(name, 1, &qh, ()));
                }
                "zwp_text_input_manager_v3" => {
                    self.side.ti_manager = Some(registry.bind(name, 1, &qh, ()));
                }
                "zwp_virtual_keyboard_manager_v1" => {
                    self.side.vk_manager = Some(registry.bind(name, 1, &qh, ()));
                }
                "zwlr_virtual_pointer_manager_v1" => {
                    self.side.vp_manager = Some(registry.bind(name, 2, &qh, ()));
                }
                "zwlr_layer_shell_v1" => {
                    self.side.layer_shell = Some(registry.bind(name, version.min(4), &qh, ()));
                }
                "ext_session_lock_manager_v1" => {
                    self.side.lock_manager = Some(registry.bind(name, 1, &qh, ()));
                }
                "wl_output" => self.side.outputs.push(registry.bind(name, 1, &qh, ())),
                _ => {}
            }
        }
    }

    /// A toplevel's surfaces with the initial commit, no buffer yet; its index in `shells`.
    fn toplevel(&mut self, app_id: &str, ask: impl FnOnce(&xdg_toplevel::XdgToplevel)) -> usize {
        let qh = self.qh();
        let surface = self.surface();
        let xdg =
            (self.side.wm_base.as_ref()).expect("xdg_wm_base").get_xdg_surface(&surface, &qh, ());
        let i = self.side.shells.len();
        let toplevel = xdg.get_toplevel(&qh, i);
        toplevel.set_app_id(app_id.into());
        ask(&toplevel);
        surface.commit();
        self.side.shells.push(Shell {
            surface,
            xdg,
            toplevel,
            pending: (0, 0),
            size: (0, 0),
            bounds: (0, 0),
            heard: Vec::new(),
            configures: 0,
            floor: (0, 0),
            fits_bounds: false,
            paused: false,
            asks: Vec::new(),
            suspended: Vec::new(),
            activated: Vec::new(),
            wm_caps: None,
        });
        i
    }

    /// Ask to raise toplevel `t` with activation `token`, as a program handed one does.
    pub fn activate(&self, token: &str, t: Toplevel) {
        (self.side.activation.as_ref())
            .expect("xdg_activation_v1")
            .activate(token.into(), &self.side.shells[t.shell].surface);
    }

    /// Ask that toplevel `t` take the desktop's shortcuts while it has the keyboard, as a game or
    /// a remote desktop viewer does.
    pub fn inhibit_shortcuts(&self, t: Toplevel) -> ZwpKeyboardShortcutsInhibitorV1 {
        let manager: ZwpKeyboardShortcutsInhibitManagerV1 =
            self.bind("zwp_keyboard_shortcuts_inhibit_manager_v1", 1);
        let seat = self.side.seat.as_ref().expect("wl_seat");
        manager.inhibit_shortcuts(&self.side.shells[t.shell].surface, seat, &self.qh(), ())
    }

    /// Ask for an activation token with nothing set on it, as any client may.
    pub fn mint_token(&self) {
        (self.side.activation.as_ref())
            .expect("xdg_activation_v1")
            .get_activation_token(&self.qh(), ())
            .commit();
    }

    /// Ask for an activation token on input `serial` of the seat, from toplevel `t`'s surface, as
    /// a program raising a window does; the token comes back in `tokens`.
    pub fn token_on(&self, serial: u32, t: Toplevel) {
        self.token_from(serial, Some(&self.side.shells[t.shell].surface));
    }

    /// [`TestClient::token_on`] from any `surface` of the client, or from none, as GTK asks while
    /// the client has no keyboard focus.
    pub fn token_from(&self, serial: u32, surface: Option<&WlSurface>) {
        let token = (self.side.activation.as_ref())
            .expect("xdg_activation_v1")
            .get_activation_token(&self.qh(), ());
        token.set_serial(serial, self.side.seat.as_ref().expect("wl_seat"));
        if let Some(surface) = surface {
            token.set_surface(surface);
        }
        token.commit();
    }

    /// A clipboard selection offering `mimes`, set while the client has the keyboard. The source
    /// answers every read with `bytes`.
    pub fn copy(&mut self, mimes: &[&str], bytes: &[u8]) -> wl_data_source::WlDataSource {
        self.copy_answering(mimes, Answers::same(bytes))
    }

    /// A clipboard selection offering each type of `offers`, answering its reads with that
    /// type's bytes.
    pub fn copy_each(&mut self, offers: &[(&str, &[u8])]) -> wl_data_source::WlDataSource {
        let mimes: Vec<&str> = offers.iter().map(|(m, _)| *m).collect();
        self.copy_answering(&mimes, Answers::each(offers))
    }

    fn copy_answering(&mut self, mimes: &[&str], answers: Answers) -> wl_data_source::WlDataSource {
        let device = self.data_device();
        let source = self.source_answering(mimes, answers);
        device.set_selection(Some(&source), 0);
        source
    }

    /// A clipboard selection offering `mimes` through data control, as a clipboard manager sets
    /// one without the keyboard. The source answers every read with `bytes`.
    pub fn control_copy(&mut self, mimes: &[&str], bytes: &[u8]) -> ExtDataControlSourceV1 {
        self.control_copy_answering(mimes, Answers::same(bytes))
    }

    /// [`TestClient::copy_each`] through data control.
    pub fn control_copy_each(&mut self, offers: &[(&str, &[u8])]) -> ExtDataControlSourceV1 {
        let mimes: Vec<&str> = offers.iter().map(|(m, _)| *m).collect();
        self.control_copy_answering(&mimes, Answers::each(offers))
    }

    /// The client's data control device, made on first use. The primary selection it hears
    /// lands in [`ClientSide::primary`].
    pub fn control_device(&mut self) -> ExtDataControlDeviceV1 {
        if let Some(d) = &self.side.control_device {
            return d.clone();
        }
        let qh = self.qh();
        let manager = (self.side.data_control.as_ref()).expect("ext_data_control_manager_v1");
        let device = manager.get_data_device(self.seat(), &qh, ());
        self.side.control_device = Some(device.clone());
        device
    }

    /// A primary selection offering `mimes` through data control, answering every read with
    /// `bytes`.
    pub fn control_primary(&mut self, mimes: &[&str], bytes: &[u8]) -> ExtDataControlSourceV1 {
        let device = self.control_device();
        let qh = self.qh();
        let manager = (self.side.data_control.as_ref()).expect("ext_data_control_manager_v1");
        let source = manager.create_data_source(&qh, Answers::same(bytes));
        for m in mimes {
            source.offer(m.to_string());
        }
        device.set_primary_selection(Some(&source));
        source
    }

    fn control_copy_answering(
        &mut self,
        mimes: &[&str],
        answers: Answers,
    ) -> ExtDataControlSourceV1 {
        let qh = self.qh();
        let manager = (self.side.data_control.as_ref()).expect("ext_data_control_manager_v1");
        let device = manager.get_data_device(self.seat(), &qh, ());
        let source = manager.create_data_source(&qh, answers);
        for m in mimes {
            source.offer(m.to_string());
        }
        device.set_selection(Some(&source));
        source
    }

    /// Starts a drag of text, offered for a copy, from shell `shell`'s surface under the last
    /// button press.
    pub fn start_text_drag(&mut self, shell: usize) {
        self.drag_answering(shell, self.side.button_serial, &["text/plain"], b"x");
    }

    /// As [`TestClient::start_text_drag`], under the last finger down.
    pub fn start_touch_text_drag(&mut self, shell: usize) {
        self.drag_answering(shell, self.side.touch_down_serial, &["text/plain"], b"x");
    }

    /// As [`TestClient::start_drag_of`], under the last finger down.
    pub fn start_touch_drag_of(&mut self, shell: usize, mimes: &[&str], bytes: &[u8]) {
        self.drag_answering(shell, self.side.touch_down_serial, mimes, bytes);
    }

    /// Starts a drag from `shell` under the last button press, offering `mimes`, each read as
    /// `bytes`.
    pub fn start_drag_of(&mut self, shell: usize, mimes: &[&str], bytes: &[u8]) {
        self.drag_answering(shell, self.side.button_serial, mimes, bytes);
    }

    fn drag_answering(&mut self, shell: usize, serial: u32, mimes: &[&str], bytes: &[u8]) {
        let source = self.data_source(mimes, bytes);
        source.set_actions(wl_data_device_manager::DndAction::Copy);
        let origin = self.side.shells[shell].surface.clone();
        (self.data_device()).start_drag(Some(&source), &origin, None, serial);
    }

    /// The client's data device, made on first use. The selection it hears lands in
    /// [`ClientSide::selection`].
    pub fn data_device(&mut self) -> wl_data_device::WlDataDevice {
        if let Some(d) = &self.side.data_device {
            return d.clone();
        }
        let qh = self.qh();
        let manager = (self.side.data_manager.as_ref()).expect("wl_data_device_manager");
        let device = manager.get_data_device(self.seat(), &qh, ());
        self.side.data_device = Some(device.clone());
        device
    }

    /// [`ClientSide::primaries_heard`] follows the primary selections it hears.
    pub fn hear_primary(&self) {
        let manager: ZwpPrimarySelectionDeviceManagerV1 =
            self.bind("zwp_primary_selection_device_manager_v1", 1);
        manager.get_device(self.seat(), &self.qh(), ());
    }

    /// The types the clipboard selection this client last heard offers.
    pub fn selection_mimes(&self) -> Vec<String> {
        let Some(offer) = &self.side.selection else {
            return Vec::new();
        };
        (self.side.offers.iter())
            .find(|(o, _)| o == offer)
            .map(|(_, m)| m.clone())
            .unwrap_or_default()
    }

    /// Asks for `mime` of the drag over the client.
    pub fn ask_drag(&mut self, mime: &str) -> std::thread::JoinHandle<Vec<u8>> {
        let (offer, _) = self.side.offers.last().expect("a drag");
        let offer = offer.clone();
        self.ask_offer(|fd| offer.receive(mime.into(), fd))
    }

    fn ask_offer(
        &mut self,
        receive: impl FnOnce(std::os::fd::BorrowedFd<'_>),
    ) -> std::thread::JoinHandle<Vec<u8>> {
        let (mut read, write) = std::io::pipe().expect("pipe");
        receive(write.as_fd());
        self.queue.flush().expect("client flush");
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut read, &mut bytes).expect("read");
            bytes
        })
    }

    /// The types the last offer this client's data device heard names, a drag's while it is
    /// over the client.
    pub fn last_offer_mimes(&self) -> Vec<String> {
        (self.side.offers.last()).map_or_else(Vec::new, |(_, m)| m.clone())
    }

    /// The types the primary selection this client's data control device last heard offers.
    pub fn primary_mimes(&self) -> Vec<String> {
        let Some(offer) = &self.side.primary else {
            return Vec::new();
        };
        (self.side.control_offers.iter())
            .find(|(o, _)| o == offer)
            .map(|(_, m)| m.clone())
            .unwrap_or_default()
    }

    /// A data source offering `mimes`, answering every read with `bytes`. The `target` events it
    /// hears land in [`ClientSide::source_targets`].
    pub fn data_source(&mut self, mimes: &[&str], bytes: &[u8]) -> wl_data_source::WlDataSource {
        self.source_answering(mimes, Answers::same(bytes))
    }

    fn source_answering(
        &mut self,
        mimes: &[&str],
        answers: Answers,
    ) -> wl_data_source::WlDataSource {
        let qh = self.qh();
        let manager = (self.side.data_manager.as_ref()).expect("wl_data_device_manager");
        let source = manager.create_data_source(&qh, answers);
        for m in mimes {
            source.offer(m.to_string());
        }
        source
    }

    pub fn seat(&self) -> &wl_seat::WlSeat {
        self.side.seat.as_ref().expect("wl_seat")
    }

    /// An input method on the seat, as fcitx5 asks for one; its index in `ims`. The manager is
    /// bound at connect, while no input method hides its global.
    pub fn input_method(&mut self) -> usize {
        let qh = self.qh();
        let i = self.side.ims.len();
        let obj = (self.side.im_manager.as_ref())
            .expect("zwp_input_method_manager_v2")
            .get_input_method(self.seat(), &qh, i);
        self.side.ims.push(InputMethod {
            obj,
            events: Vec::new(),
            grab: None,
            grab_keys: Vec::new(),
            grab_mods: Vec::new(),
            grab_group: 0,
            echo: None,
            behind: 0,
            unanswered: VecDeque::new(),
        });
        i
    }

    /// Input method `i` sends its answers once `behind` more events have come to its grab.
    pub fn im_falls_behind(&mut self, i: usize, behind: usize) {
        self.side.ims[i].behind = behind;
        self.side.echo_grab(i);
    }

    /// Input method `i` commits `text` to the focused text input, at the serial of the `done`s
    /// it heard.
    pub fn im_commit_string(&mut self, i: usize, text: &str) {
        let im = &self.side.ims[i];
        im.obj.commit_string(text.into());
        im.obj.commit(im.dones());
    }

    /// Input method `i` composes `text` in the focused text input, its caret at the end.
    pub fn im_preedit_string(&mut self, i: usize, text: &str) {
        let im = &self.side.ims[i];
        let end = text.len() as i32;
        im.obj.set_preedit_string(text.into(), end, end);
        im.obj.commit(im.dones());
    }

    pub fn destroy_input_method(&mut self, i: usize) {
        self.side.ims[i].obj.destroy();
    }

    /// Input method `i` takes the keyboard grab.
    pub fn grab_keyboard(&mut self, i: usize) {
        let qh = self.qh();
        let im = &mut self.side.ims[i];
        im.grab = Some(im.obj.grab_keyboard(&qh, i));
    }

    /// Input method `i`'s candidate popup, a `w`x`h` surface with its first buffer.
    pub fn input_popup(&mut self, i: usize, w: i32, h: i32) -> WlSurface {
        let surface = self.surface();
        let _: ZwpInputPopupSurfaceV2 =
            self.side.ims[i].obj.get_input_popup_surface(&surface, &self.qh(), ());
        self.draw(&surface, w, h);
        surface
    }

    /// Input method `i` releases its keyboard grab.
    pub fn release_grab(&mut self, i: usize) {
        if let Some(g) = self.side.ims[i].grab.take() {
            g.release();
        }
    }

    /// A text input on the seat; its index in `text_inputs`.
    pub fn text_input(&mut self) -> usize {
        let qh = self.qh();
        let ti = (self.side.ti_manager.as_ref())
            .expect("zwp_text_input_manager_v3")
            .get_text_input(self.seat(), &qh, self.side.text_inputs.len());
        self.side.text_inputs.push(ti);
        self.side.text_input_entered.push(false);
        self.side.text_inputs.len() - 1
    }

    pub fn destroy_text_input(&self, i: usize) {
        self.side.text_inputs[i].destroy();
    }

    /// A virtual keyboard under the seat's keymap; its index in `vks`.
    pub fn virtual_keyboard(&mut self) -> usize {
        let qh = self.qh();
        let vk = (self.side.vk_manager.as_ref())
            .expect("zwp_virtual_keyboard_manager_v1")
            .create_virtual_keyboard(self.seat(), &qh, ());
        let (fd, size) = self.side.keymap.as_ref().expect("the seat's keymap");
        vk.keymap(wl_keyboard::KeymapFormat::XkbV1.into(), fd.as_fd(), *size);
        self.side.vks.push(vk);
        self.side.vks.len() - 1
    }

    /// A wlr virtual pointer on the seat, bound to that of `outputs` or to none.
    pub fn virtual_pointer(&mut self, output: Option<usize>) -> ZwlrVirtualPointerV1 {
        let qh = self.qh();
        (self.side.vp_manager.as_ref())
            .expect("zwlr_virtual_pointer_manager_v1")
            .create_virtual_pointer_with_output(
                Some(self.seat()),
                output.map(|i| &self.side.outputs[i]),
                &qh,
                (),
            )
    }

    /// A virtual keyboard under a keymap of `layout` alone; its index in `vks`.
    pub fn virtual_keyboard_on(&mut self, layout: &str) -> usize {
        use smithay::input::keyboard::xkb;
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let text = xkb::Keymap::new_from_names(&ctx, "evdev", "pc105", layout, "", None, 0)
            .expect("the layout")
            .get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        self.virtual_keyboard_with(&text)
    }

    /// A virtual keyboard under the keymap `text`; its index in `vks`.
    pub fn virtual_keyboard_with(&mut self, text: &str) -> usize {
        let qh = self.qh();
        let vk = (self.side.vk_manager.as_ref())
            .expect("zwp_virtual_keyboard_manager_v1")
            .create_virtual_keyboard(self.seat(), &qh, ());
        let bytes = [text.as_bytes(), b"\0"].concat();
        let fd = crate::eis::sealed_memfd(&bytes).expect("keymap memfd");
        let size = u32::try_from(bytes.len()).expect("keymap size");
        vk.keymap(wl_keyboard::KeymapFormat::XkbV1.into(), fd.as_fd(), size);
        self.side.vks.push(vk);
        self.side.vks.len() - 1
    }

    /// Key `code` (an evdev code) down or up on virtual keyboard `i`.
    pub fn vk_key(&self, i: usize, code: u32, pressed: bool) {
        self.side.vks[i].key(0, code, u32::from(pressed));
    }

    /// Virtual keyboard `i` sets the seat's modifier masks.
    pub fn vk_modifiers(&self, i: usize, depressed: u32, latched: u32, locked: u32) {
        self.side.vks[i].modifiers(depressed, latched, locked, 0);
    }

    /// Destroy popup `p`'s role objects and keep its surface, as a toolkit hiding a menu does.
    pub fn hide_popup(&mut self, p: &Popup) {
        p.popup.destroy();
        p.xdg.destroy();
    }

    /// Lets every press through `p`, as a tooltip does.
    pub fn take_no_input(&self, p: &Popup) {
        self.take_no_input_on(&p.surface);
    }

    pub fn take_no_input_on(&self, surface: &WlSurface) {
        let compositor = self.side.compositor.as_ref().expect("wl_compositor");
        let nowhere = compositor.create_region(&self.qh(), ());
        surface.set_input_region(Some(&nowhere));
        surface.commit();
    }

    /// Attaches a new `w`x`h` buffer to `surface` and commits it.
    pub fn draw(&self, surface: &WlSurface, w: i32, h: i32) {
        self.attach(surface, (w, h), 0);
    }

    /// [`TestClient::draw`] with every pixel `argb`.
    fn attach(&self, surface: &WlSurface, size: (i32, i32), argb: u32) {
        attach(self.side.shm.as_ref().expect("wl_shm"), &self.qh(), surface, size, argb);
    }

    /// Asks for the pointer at `(x, y)` on `t`'s surface, with the serial of the last enter.
    pub fn warp_pointer(&self, t: Toplevel, (x, y): (f64, f64)) {
        use wayland_protocols::wp::pointer_warp::v1::client::wp_pointer_warp_v1::WpPointerWarpV1;
        let warp: WpPointerWarpV1 = self.bind("wp_pointer_warp_v1", 1);
        let surface = &self.side.shells[t.shell].surface;
        let pointer = self.side.pointer.as_ref().expect("wl_pointer");
        warp.warp_pointer(surface, pointer, x, y, self.side.pointer_enter_serial);
    }

    /// Asks for no cursor, with the serial of the last enter.
    pub fn hide_cursor(&self) {
        let pointer = self.side.pointer.as_ref().expect("wl_pointer");
        pointer.set_cursor(self.side.pointer_enter_serial, None, 0, 0);
    }

    /// Destroy toplevel `t`'s role objects, as a client closing it does.
    pub fn destroy(&mut self, t: Toplevel) {
        self.destroy_role(t);
        self.side.shells[t.shell].surface.destroy();
    }

    /// As a client that hides its window and keeps the surface.
    pub fn destroy_role(&mut self, t: Toplevel) {
        let s = &self.side.shells[t.shell];
        s.toplevel.destroy();
        s.xdg.destroy();
    }
}

/// Attach a `w`x`h` buffer, every pixel `argb`, to `surface` and commit it.
fn attach(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<ClientSide>,
    surface: &WlSurface,
    (w, h): (i32, i32),
    argb: u32,
) {
    attach_damaged(shm, qh, surface, (w, h), argb, (0, 0, w, h));
}

/// `size` zero bytes to share with the compositor.
fn memfd(size: u64) -> std::fs::File {
    // SAFETY: plain syscall; the name is a valid C string.
    let raw = unsafe { libc::memfd_create(c"reprise-test".as_ptr(), libc::MFD_CLOEXEC) };
    assert!(raw >= 0, "memfd");
    // SAFETY: `raw` is a fresh fd nothing else owns.
    let fd = unsafe { <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(raw) };
    let file = std::fs::File::from(fd);
    file.set_len(size).expect("memfd size");
    file
}

/// The descriptors this process has of the file of `ours`.
pub fn descriptors_of(ours: &std::fs::Metadata) -> usize {
    use std::os::unix::fs::MetadataExt;
    (std::fs::read_dir("/proc/self/fd").unwrap())
        .filter_map(|fd| std::fs::metadata(fd.ok()?.path()).ok())
        .filter(|m| (m.dev(), m.ino()) == (ours.dev(), ours.ino()))
        .count()
}

/// A `w`x`h` buffer, every pixel `argb`, committed with only `(x, y, dw, dh)` damaged.
fn attach_damaged(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<ClientSide>,
    surface: &WlSurface,
    (w, h): (i32, i32),
    argb: u32,
    (x, y, dw, dh): (i32, i32, i32, i32),
) {
    let (buffer, _) = shm_buffer(shm, qh, (w, h), wl_shm::Format::Argb8888, argb);
    surface.attach(Some(&buffer), 0, 0);
    surface.damage_buffer(x, y, dw, dh);
    surface.commit();
}

/// A buffer of `format`, every pixel `fill`, and its memory.
fn shm_buffer<D>(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<D>,
    (w, h): (i32, i32),
    format: wl_shm::Format,
    fill: u32,
) -> (WlBuffer, std::fs::File)
where
    D: wc::Dispatch<wl_shm_pool::WlShmPool, ()> + wc::Dispatch<WlBuffer, ()> + 'static,
{
    let size = w * h * 4;
    let memory = memfd(size as u64);
    if fill != 0 {
        let px: Vec<u8> = (0..w * h).flat_map(|_| fill.to_le_bytes()).collect();
        std::os::unix::fs::FileExt::write_all_at(&memory, &px, 0).expect("memfd pixels");
    }
    let pool = shm.create_pool(memory.as_fd(), size, qh, ());
    let buffer = pool.create_buffer(0, w, h, w * 4, format, qh, ());
    pool.destroy();
    (buffer, memory)
}

pub struct Shell {
    pub surface: WlSurface,
    pub xdg: xdg_surface::XdgSurface,
    pub toplevel: xdg_toplevel::XdgToplevel,
    /// The size the last toplevel configure asked for; (0, 0) leaves it to the client.
    pending: (i32, i32),
    /// The buffer's size; (0, 0) until the toplevel maps.
    pub size: (i32, i32),
    /// The bounds the last toplevel configure carried; (0, 0) before any.
    pub bounds: (i32, i32),
    /// Every bounds the toplevel's configures carried, oldest first.
    pub heard: Vec<(i32, i32)>,
    /// How many `xdg_surface.configure`s it heard.
    pub configures: usize,
    /// The smallest it draws at whatever it is asked, as a program with a minimum it doesn't
    /// declare; (0, 0) for none.
    pub floor: (i32, i32),
    /// It draws the size asked held inside the bounds, as a program fitting its bounds does.
    pub fits_bounds: bool,
    /// It acks each configure and draws nothing, as a program does while it gets no frame
    /// callbacks.
    pub paused: bool,
    /// Every size the toplevel's configures asked for, oldest first.
    pub asks: Vec<(i32, i32)>,
    /// Whether each toplevel configure carried the suspended state, oldest first.
    pub suspended: Vec<bool>,
    /// Whether each toplevel configure carried the activated state, oldest first.
    pub activated: Vec<bool>,
    /// The capabilities the last `wm_capabilities` event offered; None before any.
    pub wm_caps: Option<Vec<xdg_toplevel::WmCapabilities>>,
}

impl Shell {
    /// The size the last toplevel configure asked for.
    pub fn asked(&self) -> (i32, i32) {
        self.pending
    }
}

/// A `wl_keyboard` event: a key's evdev code and whether it went down, or the depressed and latched
/// modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyHeard {
    Key(u32, bool),
    Mods(u32),
}

/// A `wl_keyboard.enter` or `leave` on a surface, or an `xdg_popup.popup_done`.
#[derive(Clone, Debug, PartialEq)]
pub enum FocusHeard {
    Enter(WlSurface),
    Leave(WlSurface),
    PopupDone(xdg_popup::XdgPopup),
}

/// A `wl_touch` event: the touch id, and a motion's surface-local point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TouchHeard {
    Down(i32, (f64, f64)),
    Motion(i32, (f64, f64)),
    Up(i32),
    Frame,
    Cancel,
}

/// What an input method heard, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImHeard {
    Activate,
    Deactivate,
    Done,
    Unavailable,
}

pub struct InputMethod {
    obj: ZwpInputMethodV2,
    pub events: Vec<ImHeard>,
    grab: Option<ZwpInputMethodKeyboardGrabV2>,
    /// Each key its keyboard grab heard: its evdev code and whether it went down.
    pub grab_keys: Vec<(u32, bool)>,
    /// The depressed and latched modifiers of each modifiers event its keyboard grab heard.
    pub grab_mods: Vec<u32>,
    pub grab_group: u32,
    /// The virtual keyboard it sends all its grab hears back through at once, as fcitx5 does.
    pub echo: Option<usize>,
    behind: usize,
    unanswered: VecDeque<im_grab::Event>,
}

impl InputMethod {
    fn dones(&self) -> u32 {
        self.events.iter().filter(|e| matches!(e, ImHeard::Done)).count() as u32
    }

    /// Whether the input method stands activated after its last `done`.
    pub fn active(&self) -> bool {
        let (mut pending, mut active) = (None, false);
        for e in &self.events {
            match e {
                ImHeard::Activate => pending = Some(true),
                ImHeard::Deactivate => pending = Some(false),
                ImHeard::Done => active = pending.take().unwrap_or(active),
                ImHeard::Unavailable => {}
            }
        }
        active
    }
}

/// A window as a foreign-toplevel manager was told of it.
struct Listed {
    toplevel: ZwlrForeignToplevelHandleV1,
    manager: ZwlrForeignToplevelManagerV1,
    app_id: String,
    parent: Option<ZwlrForeignToplevelHandleV1>,
}

#[derive(Default)]
pub struct ClientSide {
    pub registry: Option<wl_registry::WlRegistry>,
    /// What wlr-output-management told ([`TestClient::manage_outputs`]).
    pub output_mgmt: outputs::Seen,
    globals: Vec<(u32, String, u32)>,
    compositor: Option<WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    activation: Option<XdgActivationV1>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    touch: Option<wl_touch::WlTouch>,
    pub seat: Option<wl_seat::WlSeat>,
    data_manager: Option<wl_data_device_manager::WlDataDeviceManager>,
    data_control: Option<ExtDataControlManagerV1>,
    /// The surface the keyboard last entered and has not left.
    pub keyboard_focus: Option<WlSurface>,
    enter_serial: u32,
    /// The keys array of the last `wl_keyboard.enter`.
    pub enter_keys: Vec<u8>,
    /// How many `wl_buffer.release`s any buffer heard.
    pub buffers_released: usize,
    /// How many `wl_keyboard.enter`s the keyboard heard.
    pub enters: usize,
    /// How many `wl_keyboard.leave`s the keyboard heard.
    pub leaves: usize,
    /// The seat's keymap as the keyboard got it: the file and its size.
    pub keymap: Option<(std::os::fd::OwnedFd, u32)>,
    im_manager: Option<ZwpInputMethodManagerV2>,
    ti_manager: Option<ZwpTextInputManagerV3>,
    vk_manager: Option<ZwpVirtualKeyboardManagerV1>,
    vp_manager: Option<ZwlrVirtualPointerManagerV1>,
    pub ims: Vec<InputMethod>,
    pub text_inputs: Vec<ZwpTextInputV3>,
    /// Whether each of `text_inputs` heard an `enter` it has not heard a `leave` after.
    pub text_input_entered: Vec<bool>,
    /// The text each `commit_string` to a text input carried, once its `done` came.
    pub text_commits: Vec<String>,
    text_pending: Option<String>,
    pub vks: Vec<ZwpVirtualKeyboardV1>,
    pub shells: Vec<Shell>,
    /// Each key event the keyboard heard: its evdev code and whether it went down.
    pub keys: Vec<(u32, bool)>,
    /// Each `wl_surface.preferred_buffer_scale` and `preferred_buffer_transform` any surface heard.
    pub preferred_scales: Vec<i32>,
    pub preferred_transforms: Vec<u32>,
    /// The layout group the last `wl_keyboard.modifiers` named.
    pub group: u32,
    /// Each key and modifiers event the keyboard heard, in order.
    pub key_log: Vec<KeyHeard>,
    /// Each button event the pointer heard: its evdev code and whether it went down.
    pub buttons: Vec<(u32, bool)>,
    /// How many `wl_pointer.motion`s the pointer heard.
    pub motions: usize,
    pub pointer_enters: usize,
    pointer_enter_serial: u32,
    /// The surface-local point the last `wl_pointer.enter` or `motion` carried.
    pub pointer_at: (f64, f64),
    /// The serial of the last button event the pointer heard, for a drag it starts.
    pub button_serial: u32,
    /// Each `wl_pointer.axis` the pointer heard: vertical or not, and the value.
    pub axes: Vec<(bool, f64)>,
    /// The serial of the last `wl_touch.down` heard.
    pub touch_down_serial: u32,
    /// Every `wl_touch` event heard, in order.
    pub touch_heard: Vec<TouchHeard>,
    /// Each activation token the compositor handed back, in order.
    pub tokens: Vec<String>,
    /// Each `reprise_sandboxed_v1` event heard: an app id for `app`, `None` for `done`.
    pub sandboxed: Vec<Option<String>>,
    listed: Vec<Listed>,
    /// Each `reprise_focus_v1.follow`, oldest first.
    pub focus_follow: Vec<u32>,
    /// How often `reprise_window_v1.keyboard_kept` came.
    pub keyboard_kept: u32,
    /// How many buttons were heard as each `reprise_window_v1.finger_presses` came.
    pub finger_presses: Vec<usize>,
    /// Each `reprise_window_v1.on_top_changed` heard: whether its toplevel is on top.
    pub on_top: Vec<bool>,
    /// Each `reprise_window_v1.tool_frame` heard.
    pub tool_frames: Vec<reprisekit::raster::Rect>,
    /// Each `zxdg_toplevel_decoration_v1.configure` heard: the mode it named.
    pub decoration_modes: Vec<wc::WEnum<zxdg_toplevel_decoration_v1::Mode>>,
    /// The `shells` the compositor asked to close, in order.
    pub closes: Vec<usize>,
    layer_shell: Option<ZwlrLayerShellV1>,
    /// The layer surfaces the compositor closed, by their `wl_surface`.
    pub layers_closed: Vec<WlSurface>,
    /// Each `ext_idle_notification_v1` event heard: true for `idled`, false for `resumed`.
    pub idle: Vec<bool>,
    /// The popups that heard `xdg_popup.popup_done`, in order.
    pub popups_done: Vec<xdg_popup::XdgPopup>,
    /// Each keyboard enter and leave and popup done heard, in order.
    pub focus_log: Vec<FocusHeard>,
    lock_manager: Option<ExtSessionLockManagerV1>,
    outputs: Vec<WlOutput>,
    /// Each `wl_data_source.target` a source heard: the type a drop target accepts, or none.
    pub source_targets: Vec<Option<String>>,
    /// How each drag a source started ended: true for `dnd_finished`, false for `cancelled`.
    pub source_ends: Vec<bool>,
    pub source_drops: usize,
    /// Run once, as a source hears of its drop or is asked for its data.
    pub before_answer: Option<Box<dyn FnOnce()>>,
    /// The type of each `send` a data device or data control source heard.
    pub source_sends: Vec<String>,
    data_device: Option<wl_data_device::WlDataDevice>,
    /// Every offer the data device made, with the types it named.
    offers: Vec<(wl_data_offer::WlDataOffer, Vec<String>)>,
    /// The clipboard selection's offer, while there is one.
    pub selection: Option<wl_data_offer::WlDataOffer>,
    control_device: Option<ExtDataControlDeviceV1>,
    /// Every offer the data control device made, with the types it named.
    control_offers: Vec<(ExtDataControlOfferV1, Vec<String>)>,
    /// The primary selection's offer a data control device heard last, while there is one.
    pub primary: Option<ExtDataControlOfferV1>,
    /// How many buttons were heard as each primary selection came, without data control.
    pub primaries_heard: Vec<usize>,
    /// Whether the data device takes each drag that enters, as `text/plain` copied.
    pub takes_drags: bool,
    /// Whether the data device declines each drag that enters (accepts no type).
    pub declines_drags: bool,
    /// The drops the data device heard.
    pub drops: u32,
    /// All that the data device heard of drags.
    pub drag_events: u32,
    /// Each `ext_background_effect_manager_v1.capabilities` heard: whether it offered blur.
    pub blur_offers: Vec<bool>,
}

impl ClientSide {
    /// The text of the keymap the keyboard last got.
    pub fn keymap_text(&self) -> String {
        use std::os::unix::fs::FileExt;
        let (fd, size) = self.keymap.as_ref().expect("a keymap");
        let mut text = vec![0; *size as usize];
        std::fs::File::from(fd.try_clone().expect("keymap fd"))
            .read_exact_at(&mut text, 0)
            .expect("keymap read");
        String::from_utf8_lossy(&text).trim_end_matches('\0').to_string()
    }
}

heard!(ClientSide, wl_registry::WlRegistry, |st, registry, ev| {
    st.registry = Some(registry.clone());
    if let wl_registry::Event::Global { name, interface, version } = ev {
        st.globals.push((name, interface, version));
    }
});

heard!(ClientSide, xdg_wm_base::XdgWmBase, |_, base, ev| {
    if let xdg_wm_base::Event::Ping { serial } = ev {
        base.pong(serial);
    }
});

impl wc::Dispatch<xdg_surface::XdgSurface, ()> for ClientSide {
    fn event(
        st: &mut Self,
        xdg: &xdg_surface::XdgSurface,
        ev: xdg_surface::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let xdg_surface::Event::Configure { serial } = ev else {
            return;
        };
        xdg.ack_configure(serial);
        let Some(s) = st.shells.iter_mut().find(|s| &s.xdg == xdg) else {
            return;
        };
        s.configures += 1;
        if s.size == (0, 0) {
            return;
        }
        if s.paused {
            return;
        }
        let mut asked = s.pending;
        if s.fits_bounds {
            let side = |asked: i32, now: i32, most: i32| {
                let v = if asked > 0 { asked } else { now };
                if most > 0 { v.min(most) } else { v }
            };
            asked = (side(asked.0, s.size.0, s.bounds.0), side(asked.1, s.size.1, s.bounds.1));
        }
        let (w, h) = (asked.0.max(s.floor.0), asked.1.max(s.floor.1));
        if w > 0 && h > 0 && (w, h) != s.size {
            s.size = (w, h);
            let shm = st.shm.as_ref().expect("wl_shm");
            attach(shm, qh, &s.surface, (w, h), 0);
        } else {
            s.surface.commit();
        }
    }
}

heard!(ClientSide, xdg_toplevel::XdgToplevel, usize, |st, _, ev, &i| {
    match ev {
        xdg_toplevel::Event::Configure { width, height, states } => {
            st.shells[i].pending = (width, height);
            st.shells[i].asks.push((width, height));
            let has = |s: xdg_toplevel::State| {
                (states.as_chunks::<4>().0.iter()).any(|&b| u32::from_ne_bytes(b) == s as u32)
            };
            st.shells[i].suspended.push(has(xdg_toplevel::State::Suspended));
            st.shells[i].activated.push(has(xdg_toplevel::State::Activated));
        }
        xdg_toplevel::Event::ConfigureBounds { width, height } => {
            st.shells[i].bounds = (width, height);
            st.shells[i].heard.push((width, height));
        }
        xdg_toplevel::Event::WmCapabilities { capabilities } => {
            st.shells[i].wm_caps = Some(
                (capabilities.as_chunks::<4>().0.iter())
                    .filter_map(|&b| {
                        xdg_toplevel::WmCapabilities::try_from(u32::from_ne_bytes(b)).ok()
                    })
                    .collect(),
            );
        }
        xdg_toplevel::Event::Close => st.closes.push(i),
        _ => {}
    }
});

impl wc::Dispatch<ZwlrLayerSurfaceV1, WlSurface> for ClientSide {
    fn event(
        st: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        ev: zwlr_layer_surface_v1::Event,
        surface: &WlSurface,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match ev {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                let shm = st.shm.as_ref().expect("wl_shm");
                attach(shm, qh, surface, (width as i32, height as i32), 0);
            }
            zwlr_layer_surface_v1::Event::Closed => st.layers_closed.push(surface.clone()),
            _ => {}
        }
    }
}

impl wc::Dispatch<ExtSessionLockSurfaceV1, WlSurface> for ClientSide {
    fn event(
        st: &mut Self,
        lock_surface: &ExtSessionLockSurfaceV1,
        ev: ext_session_lock_surface_v1::Event,
        surface: &WlSurface,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure { serial, width, height } = ev {
            lock_surface.ack_configure(serial);
            let shm = st.shm.as_ref().expect("wl_shm");
            attach(shm, qh, surface, (width as i32, height as i32), 0);
        }
    }
}

heard!(ClientSide, wl_keyboard::WlKeyboard, |st, _, ev| {
    match ev {
        wl_keyboard::Event::Key { key, state, .. } => {
            let down = state == wc::WEnum::Value(wl_keyboard::KeyState::Pressed);
            st.keys.push((key, down));
            st.key_log.push(KeyHeard::Key(key, down));
        }
        wl_keyboard::Event::Enter { serial, surface, keys } => {
            st.enter_keys = keys;
            st.enter_serial = serial;
            st.enters += 1;
            st.focus_log.push(FocusHeard::Enter(surface.clone()));
            st.keyboard_focus = Some(surface);
        }
        wl_keyboard::Event::Leave { surface, .. } => {
            st.leaves += 1;
            st.focus_log.push(FocusHeard::Leave(surface.clone()));
            st.keyboard_focus.take_if(|f| *f == surface);
        }
        wl_keyboard::Event::Keymap { fd, size, .. } => st.keymap = Some((fd, size)),
        wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, group, .. } => {
            st.group = group;
            st.key_log.push(KeyHeard::Mods(mods_depressed | mods_latched));
        }
        _ => {}
    }
});

heard!(ClientSide, wl_touch::WlTouch, |st, _, ev| {
    let heard = match ev {
        wl_touch::Event::Down { serial, id, x, y, .. } => {
            st.touch_down_serial = serial;
            TouchHeard::Down(id, (x, y))
        }
        wl_touch::Event::Motion { id, x, y, .. } => TouchHeard::Motion(id, (x, y)),
        wl_touch::Event::Up { id, .. } => TouchHeard::Up(id),
        wl_touch::Event::Frame => TouchHeard::Frame,
        wl_touch::Event::Cancel => TouchHeard::Cancel,
        _ => return,
    };
    st.touch_heard.push(heard);
});

heard!(ClientSide, wl_pointer::WlPointer, |st, _, ev| {
    match ev {
        wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
            st.motions += 1;
            st.pointer_at = (surface_x, surface_y);
        }
        wl_pointer::Event::Enter { serial, surface_x, surface_y, .. } => {
            st.pointer_enters += 1;
            st.pointer_enter_serial = serial;
            st.pointer_at = (surface_x, surface_y);
        }
        _ => {}
    }
    if let wl_pointer::Event::Button { button, state, serial, .. } = ev {
        let down = state == wc::WEnum::Value(wl_pointer::ButtonState::Pressed);
        st.buttons.push((button, down));
        st.button_serial = serial;
    }
    if let wl_pointer::Event::Axis { axis, value, .. } = ev {
        let vertical = axis == wc::WEnum::Value(wl_pointer::Axis::VerticalScroll);
        st.axes.push((vertical, value));
    }
});

heard!(ClientSide, ZwpInputMethodV2, usize, |st, _, ev, &i| {
    let heard = match ev {
        im::Event::Activate => ImHeard::Activate,
        im::Event::Deactivate => ImHeard::Deactivate,
        im::Event::Done => ImHeard::Done,
        im::Event::Unavailable => ImHeard::Unavailable,
        _ => return,
    };
    st.ims[i].events.push(heard);
});

heard!(ClientSide, ZwpInputMethodKeyboardGrabV2, usize, |st, _, ev, &i| {
    let im = &mut st.ims[i];
    match ev {
        im_grab::Event::Key { key, state, .. } => {
            let down = state == wc::WEnum::Value(wl_keyboard::KeyState::Pressed);
            im.grab_keys.push((key, down));
        }
        im_grab::Event::Modifiers { mods_depressed, mods_latched, group, .. } => {
            im.grab_mods.push(mods_depressed | mods_latched);
            im.grab_group = group;
        }
        _ => return,
    }
    im.unanswered.push_back(ev);
    st.echo_grab(i);
});

impl ClientSide {
    fn echo_grab(&mut self, i: usize) {
        let im = &mut self.ims[i];
        let ready = im.unanswered.len().saturating_sub(im.behind);
        for ev in im.unanswered.drain(..ready) {
            let Some(vk) = im.echo.map(|vk| &self.vks[vk]) else {
                continue;
            };
            match ev {
                im_grab::Event::Key { time, key, state, .. } => vk.key(time, key, state.into()),
                im_grab::Event::Modifiers {
                    mods_depressed,
                    mods_latched,
                    mods_locked,
                    group,
                    ..
                } => vk.modifiers(mods_depressed, mods_latched, mods_locked, group),
                _ => {}
            }
        }
    }
}

impl wc::Dispatch<wl_data_device::WlDataDevice, ()> for ClientSide {
    fn event(
        st: &mut Self,
        _: &wl_data_device::WlDataDevice,
        ev: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        st.drag_events += u32::from(!matches!(ev, wl_data_device::Event::Selection { .. }));
        match ev {
            wl_data_device::Event::DataOffer { id } => st.offers.push((id, Vec::new())),
            wl_data_device::Event::Selection { id } => st.selection = id,
            wl_data_device::Event::Enter { serial, id: Some(offer), .. } if st.takes_drags => {
                offer.accept(serial, Some("text/plain".into()));
                let copy = wl_data_device_manager::DndAction::Copy;
                offer.set_actions(copy, copy);
            }
            wl_data_device::Event::Enter { serial, id: Some(offer), .. } if st.declines_drags => {
                offer.accept(serial, None)
            }
            wl_data_device::Event::Drop => st.drops += 1,
            _ => {}
        }
    }

    wc::event_created_child!(ClientSide, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

impl wc::Dispatch<ZwlrForeignToplevelManagerV1, ()> for ClientSide {
    fn event(
        state: &mut Self,
        manager: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            let manager = manager.clone();
            state.listed.push(Listed { toplevel, manager, app_id: String::new(), parent: None });
        }
    }

    wc::event_created_child!(ClientSide, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

client_protocol!(
    input_client,
    "protocols/reprise-input-v1.xml",
    wayland_protocols::ext::foreign_toplevel_list::v1::client,
    wayland_protocols::ext::image_capture_source::v1::client
);

wc::delegate_noop!(ClientSide: ignore input_client::reprise_input_v1::RepriseInputV1);
wc::delegate_noop!(ClientSide: ignore input_client::reprise_prompt_v1::ReprisePromptV1);
wc::delegate_noop!(ClientSide: ignore input_client::reprise_color_pick_v1::RepriseColorPickV1);
wc::delegate_noop!(ClientSide: ignore input_client::reprise_input_capture_v1::RepriseInputCaptureV1);
wc::delegate_noop!(ClientSide: ignore wayland_protocols::wp::pointer_warp::v1::client::wp_pointer_warp_v1::WpPointerWarpV1);

client_protocol!(
    window_client,
    "protocols/reprise-window-v1.xml",
    wayland_protocols::xdg::shell::client
);

heard!(ClientSide, window_client::reprise_window_v1::RepriseWindowV1, |st, _, ev| {
    use window_client::reprise_window_v1::Event;
    match ev {
        Event::OnTopChanged { on_top, .. } => st.on_top.push(on_top != 0),
        Event::ToolFrame { x, y, width, height, .. } => {
            st.tool_frames.push(reprisekit::raster::Rect::new(x, y, width, height));
        }
        Event::KeyboardKept { .. } => st.keyboard_kept += 1,
        Event::FingerPresses { .. } => st.finger_presses.push(st.buttons.len()),
    }
});

client_protocol!(
    tabs_client,
    "protocols/reprise-tabs-v1.xml",
    wayland_protocols::xdg::shell::client
);

wc::delegate_noop!(ClientSide: ignore tabs_client::reprise_tabs_v1::RepriseTabsV1);

client_protocol!(focus_client, "protocols/reprise-focus-v1.xml");

heard!(ClientSide, focus_client::reprise_focus_v1::RepriseFocusV1, |st, _, ev| {
    let focus_client::reprise_focus_v1::Event::Follow { on } = ev;
    st.focus_follow.push(on);
});

heard!(ClientSide, input_client::reprise_sandboxed_v1::RepriseSandboxedV1, |st, _, ev| {
    use input_client::reprise_sandboxed_v1::Event;
    st.sandboxed.push(match ev {
        Event::App { app_id } => Some(app_id),
        Event::Done => None,
    });
});

impl wc::Dispatch<ZwlrForeignToplevelHandleV1, ()> for ClientSide {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        let Some(l) = state.listed.iter_mut().find(|l| l.toplevel == *handle) else {
            return;
        };
        match event {
            Event::AppId { app_id } => l.app_id = app_id,
            Event::Parent { parent } => l.parent = parent,
            _ => {}
        }
    }
}
wc::delegate_noop!(ClientSide: ignore wayland_protocols::xdg::dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1);
wc::delegate_noop!(ClientSide: ignore wayland_protocols::xdg::dialog::v1::client::xdg_dialog_v1::XdgDialogV1);
wc::delegate_noop!(ClientSide: ignore WlCompositor);
wc::delegate_noop!(ClientSide: ignore wayland_protocols::wp::pointer_constraints::zv1::client::zwp_pointer_constraints_v1::ZwpPointerConstraintsV1);
wc::delegate_noop!(ClientSide: ignore wayland_protocols::wp::pointer_constraints::zv1::client::zwp_confined_pointer_v1::ZwpConfinedPointerV1);
wc::delegate_noop!(ClientSide: ignore wayland_protocols::wp::pointer_constraints::zv1::client::zwp_locked_pointer_v1::ZwpLockedPointerV1);
wc::delegate_noop!(ClientSide: ignore wc::protocol::wl_subcompositor::WlSubcompositor);
wc::delegate_noop!(ClientSide: ignore wc::protocol::wl_subsurface::WlSubsurface);
wc::delegate_noop!(ClientSide: ignore wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1);
wc::delegate_noop!(ClientSide: ignore wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1);
wc::delegate_noop!(ClientSide: ignore wayland_protocols::xdg::toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1);
wc::delegate_noop!(ClientSide: ignore wp_alpha_modifier_v1::WpAlphaModifierV1);
wc::delegate_noop!(ClientSide: ignore ExtBackgroundEffectSurfaceV1);

heard!(ClientSide, ExtBackgroundEffectManagerV1, |st, _, ev| {
    if let ext_background_effect_manager_v1::Event::Capabilities { flags } = ev {
        let blur = ext_background_effect_manager_v1::Capability::Blur;
        st.blur_offers.push(flags.into_result().is_ok_and(|f| f.contains(blur)));
    }
});
wc::delegate_noop!(ClientSide: ignore wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1);
wc::delegate_noop!(ClientSide: ignore wp_fifo_manager_v1::WpFifoManagerV1);
wc::delegate_noop!(ClientSide: ignore wp_fifo_v1::WpFifoV1);
wc::delegate_noop!(ClientSide: ignore wayland_protocols::wp::security_context::v1::client::wp_security_context_manager_v1::WpSecurityContextManagerV1);
wc::delegate_noop!(ClientSide: ignore wayland_protocols::wp::security_context::v1::client::wp_security_context_v1::WpSecurityContextV1);
wc::delegate_noop!(ClientSide: ignore wp_commit_timing_manager_v1::WpCommitTimingManagerV1);
wc::delegate_noop!(ClientSide: ignore wp_commit_timer_v1::WpCommitTimerV1);
wc::delegate_noop!(ClientSide: ignore wl_data_device_manager::WlDataDeviceManager);
wc::delegate_noop!(ClientSide: ignore wp_presentation::WpPresentation);
wc::delegate_noop!(ClientSide: ignore ZxdgDecorationManagerV1);
wc::delegate_noop!(ClientSide: ignore wayland_protocols::xdg::toplevel_drag::v1::client::xdg_toplevel_drag_manager_v1::XdgToplevelDragManagerV1);
wc::delegate_noop!(ClientSide: ignore wayland_protocols::xdg::toplevel_drag::v1::client::xdg_toplevel_drag_v1::XdgToplevelDragV1);

heard!(ClientSide, ZxdgToplevelDecorationV1, |st, _, ev| {
    if let zxdg_toplevel_decoration_v1::Event::Configure { mode } = ev {
        st.decoration_modes.push(mode);
    }
});

/// How a `wp_presentation_feedback` ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presented {
    /// Shown, with the refresh it gave in nanoseconds.
    Shown {
        refresh_ns: u32,
    },
    Discarded,
}

pub type Feedback = Arc<std::sync::Mutex<Option<Presented>>>;

pub type FrameDone = Arc<std::sync::atomic::AtomicBool>;

/// The handle an xdg-foreign export was given, once heard.
pub type ForeignHandle = Arc<std::sync::Mutex<Option<String>>>;

heard!(ClientSide, zxdg_exported_v1::ZxdgExportedV1, ForeignHandle, |_, _, ev, heard| {
    let zxdg_exported_v1::Event::Handle { handle } = ev else {
        return;
    };
    *reprisebus::mutex::lock(heard) = Some(handle);
});

heard!(ClientSide, zxdg_exported_v2::ZxdgExportedV2, ForeignHandle, |_, _, ev, heard| {
    let zxdg_exported_v2::Event::Handle { handle } = ev else {
        return;
    };
    *reprisebus::mutex::lock(heard) = Some(handle);
});

heard!(
    ClientSide,
    input_client::reprise_x11_export_v1::RepriseX11ExportV1,
    ForeignHandle,
    |_, _, ev, heard| {
        let input_client::reprise_x11_export_v1::Event::Handle { handle } = ev;
        *reprisebus::mutex::lock(heard) = Some(handle);
    }
);

/// Set once an xdg-foreign import is told `destroyed`.
pub type ImportGone = Arc<std::sync::atomic::AtomicBool>;

heard!(ClientSide, zxdg_imported_v1::ZxdgImportedV1, ImportGone, |_, _, _, gone| {
    gone.store(true, std::sync::atomic::Ordering::Relaxed);
});

heard!(ClientSide, zxdg_imported_v2::ZxdgImportedV2, ImportGone, |_, _, _, gone| {
    gone.store(true, std::sync::atomic::Ordering::Relaxed);
});

wc::delegate_noop!(ClientSide: ignore zxdg_exporter_v1::ZxdgExporterV1);
wc::delegate_noop!(ClientSide: ignore zxdg_exporter_v2::ZxdgExporterV2);
wc::delegate_noop!(ClientSide: ignore zxdg_importer_v1::ZxdgImporterV1);
wc::delegate_noop!(ClientSide: ignore zxdg_importer_v2::ZxdgImporterV2);

heard!(ClientSide, wl_callback::WlCallback, FrameDone, |_, _, ev, done| {
    if let wl_callback::Event::Done { .. } = ev {
        done.store(true, std::sync::atomic::Ordering::Relaxed);
    }
});

heard!(
    ClientSide,
    wp_presentation_feedback::WpPresentationFeedback,
    Feedback,
    |_, _, ev, heard| {
        let outcome = match ev {
            wp_presentation_feedback::Event::Presented { refresh, .. } => {
                Presented::Shown { refresh_ns: refresh }
            }
            wp_presentation_feedback::Event::Discarded => Presented::Discarded,
            _ => return,
        };
        *lock(heard) = Some(outcome);
    }
);
heard!(ClientSide, wl_data_offer::WlDataOffer, |st, offer, ev| {
    if let wl_data_offer::Event::Offer { mime_type } = ev
        && let Some((_, mimes)) = st.offers.iter_mut().find(|(o, _)| o == offer)
    {
        mimes.push(mime_type);
    }
});
/// What a test source answers a read with: the bytes listed for its type, else `rest`.
#[derive(Clone)]
pub struct Answers {
    rest: Arc<[u8]>,
    by_type: Arc<[(String, Arc<[u8]>)]>,
}

impl Answers {
    fn same(bytes: &[u8]) -> Answers {
        Answers { rest: Arc::from(bytes), by_type: Arc::new([]) }
    }

    fn each(offers: &[(&str, &[u8])]) -> Answers {
        Answers {
            rest: Arc::new([]),
            by_type: (offers.iter()).map(|(m, b)| (m.to_string(), Arc::from(*b))).collect(),
        }
    }

    fn send(&self, mime: &str, fd: std::os::fd::OwnedFd) {
        use std::os::fd::AsRawFd;
        let bytes = (self.by_type.iter()).find(|(m, _)| m == mime).map_or(&self.rest, |(_, b)| b);
        // The reader is this thread's compositor: an answer the pipe cannot hold would block.
        if bytes.len() > 1 << 16 {
            // SAFETY: fcntl only reads the descriptor and the size.
            let set = unsafe {
                libc::fcntl(fd.as_raw_fd(), libc::F_SETPIPE_SZ, bytes.len() as libc::c_int)
            };
            assert!(
                set >= 0,
                "the pipe holds the {} byte answer: {}",
                bytes.len(),
                std::io::Error::last_os_error()
            );
        }
        let _ = std::fs::File::from(fd).write_all(bytes);
    }
}

heard!(ClientSide, wl_data_source::WlDataSource, Answers, |st, _, ev, answers| {
    if let wl_data_source::Event::DndDropPerformed | wl_data_source::Event::Send { .. } = ev {
        st.before_answer.take().into_iter().for_each(|act| act());
    }
    match ev {
        wl_data_source::Event::Target { mime_type } => st.source_targets.push(mime_type),
        wl_data_source::Event::DndDropPerformed => st.source_drops += 1,
        wl_data_source::Event::DndFinished => st.source_ends.push(true),
        wl_data_source::Event::Cancelled => st.source_ends.push(false),
        wl_data_source::Event::Send { mime_type, fd } => {
            answers.send(&mime_type, fd);
            st.source_sends.push(mime_type);
        }
        _ => {}
    }
});

impl wc::Dispatch<ExtDataControlDeviceV1, ()> for ClientSide {
    fn event(
        st: &mut Self,
        _: &ExtDataControlDeviceV1,
        ev: ext_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            ext_data_control_device_v1::Event::DataOffer { id } => {
                st.control_offers.push((id, Vec::new()))
            }
            ext_data_control_device_v1::Event::PrimarySelection { id } => st.primary = id,
            _ => {}
        }
    }

    wc::event_created_child!(ClientSide, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

heard!(ClientSide, ExtDataControlSourceV1, Answers, |st, _, ev, answers| {
    if let ext_data_control_source_v1::Event::Send { mime_type, fd } = ev {
        st.before_answer.take().into_iter().for_each(|act| act());
        answers.send(&mime_type, fd);
        st.source_sends.push(mime_type);
    }
});

impl wc::Dispatch<ZwpPrimarySelectionDeviceV1, ()> for ClientSide {
    fn event(
        st: &mut Self,
        _: &ZwpPrimarySelectionDeviceV1,
        ev: zwp_primary_selection_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_primary_selection_device_v1::Event::Selection { id: Some(_) } = ev {
            st.primaries_heard.push(st.buttons.len());
        }
    }

    wc::event_created_child!(ClientSide, ZwpPrimarySelectionDeviceV1, [
        zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE => (ZwpPrimarySelectionOfferV1, ()),
    ]);
}

wc::delegate_noop!(ClientSide: ignore ZwpPrimarySelectionDeviceManagerV1);
wc::delegate_noop!(ClientSide: ignore ZwpPrimarySelectionOfferV1);
wc::delegate_noop!(ClientSide: ignore ExtDataControlManagerV1);
heard!(ClientSide, ExtDataControlOfferV1, |st, offer, ev| {
    if let ext_data_control_offer_v1::Event::Offer { mime_type } = ev
        && let Some((_, mimes)) = st.control_offers.iter_mut().find(|(o, _)| o == offer)
    {
        mimes.push(mime_type);
    }
});
heard!(ClientSide, WlSurface, |st, _, ev| {
    use wc::protocol::wl_surface::Event;
    match ev {
        Event::PreferredBufferScale { factor } => st.preferred_scales.push(factor),
        Event::PreferredBufferTransform { transform } => {
            st.preferred_transforms.push(transform.into())
        }
        _ => {}
    }
});
heard!(ClientSide, WlBuffer, |st, _, ev| {
    if let wc::protocol::wl_buffer::Event::Release = ev {
        st.buffers_released += 1;
    }
});
wc::delegate_noop!(ClientSide: wc::protocol::wl_region::WlRegion);
wc::delegate_noop!(ClientSide: ignore ZwpInputPopupSurfaceV2);
wc::delegate_noop!(ClientSide: ignore wl_shm::WlShm);
wc::delegate_noop!(ClientSide: ignore wl_shm_pool::WlShmPool);
wc::delegate_noop!(ClientSide: ignore wl_seat::WlSeat);
wc::delegate_noop!(ClientSide: ignore XdgActivationV1);
wc::delegate_noop!(ClientSide: ignore ZwpKeyboardShortcutsInhibitManagerV1);
wc::delegate_noop!(ClientSide: ignore ZwpKeyboardShortcutsInhibitorV1);
wc::delegate_noop!(ClientSide: ExtIdleNotifierV1);

heard!(ClientSide, ExtIdleNotificationV1, |st, _, ev| {
    match ev {
        ext_idle_notification_v1::Event::Idled => st.idle.push(true),
        ext_idle_notification_v1::Event::Resumed => st.idle.push(false),
        _ => {}
    }
});

heard!(ClientSide, XdgActivationTokenV1, |st, _, ev| {
    if let xdg_activation_token_v1::Event::Done { token } = ev {
        st.tokens.push(token);
    }
});
wc::delegate_noop!(ClientSide: ignore xdg_positioner::XdgPositioner);
heard!(ClientSide, xdg_popup::XdgPopup, |st, popup, ev| {
    if let xdg_popup::Event::PopupDone = ev {
        st.focus_log.push(FocusHeard::PopupDone(popup.clone()));
        st.popups_done.push(popup.clone());
    }
});
wc::delegate_noop!(ClientSide: ignore ZwpInputMethodManagerV2);
wc::delegate_noop!(ClientSide: ignore ZwpTextInputManagerV3);
heard!(ClientSide, ZwpTextInputV3, usize, |st, _, ev, &i| {
    match ev {
        zwp_text_input_v3::Event::Enter { .. } => st.text_input_entered[i] = true,
        zwp_text_input_v3::Event::Leave { .. } => st.text_input_entered[i] = false,
        zwp_text_input_v3::Event::CommitString { text } => st.text_pending = text,
        zwp_text_input_v3::Event::Done { .. } => st.text_commits.extend(st.text_pending.take()),
        _ => {}
    }
});
wc::delegate_noop!(ClientSide: ignore ZwpVirtualKeyboardManagerV1);
wc::delegate_noop!(ClientSide: ignore ZwpVirtualKeyboardV1);
wc::delegate_noop!(ClientSide: ignore ZwlrVirtualPointerManagerV1);
wc::delegate_noop!(ClientSide: ignore ZwlrVirtualPointerV1);
wc::delegate_noop!(ClientSide: ignore ZwlrLayerShellV1);
wc::delegate_noop!(ClientSide: ignore ExtSessionLockManagerV1);
wc::delegate_noop!(ClientSide: ignore ExtSessionLockV1);
wc::delegate_noop!(ClientSide: ignore WlOutput);

fn flatpak_context(app_id: &str) -> crate::sandbox::Sandbox {
    crate::sandbox::Sandbox { engine: Some("org.flatpak".into()), app_id: Some(app_id.into()) }
}
