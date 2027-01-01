//! X11 programs through Xwayland, spawned on the first connection to the sockets held from login: the server under `-auth` (`auth`), Smithay's `X11Wm` in-process as its window manager, and the clipboard between X11 and Wayland.
//! An X11 window becomes a `window::Window` of `Kind::X11` once Xwayland ties a `wl_surface` to it; Smithay maps X11 coordinates to layout coordinates through Xwayland's client scale (`scale`), 1 unless `[display] xwayland_native_scale` is on.

mod auth;
mod bridge;
pub mod census;
mod claims;
mod desktops;
mod frames;
mod guard;
mod helper;
pub mod menus;
mod scale;
mod sockets;
mod stack;
mod startup;
mod states;
pub mod tray;
mod wine;
mod xsettings;

pub use claims::Offered;

use std::os::fd::{AsFd, OwnedFd};
use std::process::Stdio;
use std::rc::Rc;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use reprisebus::mutex::lock;
use reprisefs::pipe::write_detached;
use reprisefs::stillfile::{Still, pasted_file};
use reprisekit::frame::{Chrome, Edges};
use reprisekit::tr;
use smithay::{
    reexports::{
        calloop::{Interest, Mode, PostAction, RegistrationToken, generic::Generic},
        wayland_server::{Client, DisplayHandle, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, Rectangle},
    wayland::{
        selection::{
            SelectionTarget,
            data_device::{
                clear_data_device_selection, request_data_device_client_selection,
                set_data_device_selection,
            },
            primary_selection::{
                clear_primary_selection, request_primary_client_selection, set_primary_selection,
            },
        },
        xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    },
    xwayland::{
        X11Surface, X11Wm, XWayland, XWaylandClientData, XWaylandEvent, XwmHandler,
        xwm::{
            MwmDecorationsHint, MwmHints, Reorder, ResizeEdge, SelectionGone, SpaceAssignment,
            WmInputModel, WmWindowProperty, WmWindowType, X11Window, XwmId,
        },
    },
};

use reprisefs::dropdata::marked_secret;
use x11rb::properties::{WmSizeHints, WmSizeHintsSpecification};

use crate::clipboard::Owner;
use crate::compositor::State;
use crate::placement::Subject;
use crate::raster::Rect;
use crate::theme::Metrics;
use crate::window::{
    DialogTag, Kind, SizeLimits, Window, WindowId, chrome_for, client_limits, first_configure_size,
    keep_inside,
};
use crate::windowrules::Want;

const BMP: &str = "image/bmp";

/// Whether X11 programs are offered a copied PNG as a BMP too: Wine hands most of its programs a
/// picture only from one.
fn lacks_bmp(selection: SelectionTarget, mimes: &[String]) -> bool {
    let has = |mime: &str| mimes.iter().any(|m| m == mime);
    selection == SelectionTarget::Clipboard && has("image/png") && !has(BMP)
}

/// Xwayland and its window manager, kept on `State::xwayland`.
pub struct Xwayland {
    /// xwayland-shell-v1, through which Xwayland ties its surfaces to X
    /// windows; offered to Xwayland alone.
    shell: XWaylandShellState,
    /// The window manager, from Xwayland's ready signal until its connection drops.
    pub wm: Option<X11Wm>,
    /// The focus and icon connection, while the window manager runs.
    helper: Option<helper::Helper>,
    /// The running server's Wayland client, whose client scale `scale` sets.
    client: Option<Client>,
    /// The whole scale the running server's programs were told through `Xft.dpi` and XSETTINGS;
    /// None when none was.
    told: Option<u32>,
    /// The look the running server's programs were told through XSETTINGS.
    look: Option<Vec<(&'static str, xsettings::Setting)>>,
    /// The Xwayland server's pid, which End Program never kills; 0 while none is known.
    pid: i32,
    /// The Xwayland server's pidfd, through which `stop` signals it.
    pidfd: Option<OwnedFd>,
    /// Ends the running server once the main loop has waited for it too long.
    guard: Option<Rc<guard::Guard>>,
    /// The display, held from `start` to the end of the session.
    sockets: Option<sockets::Sockets>,
    /// The display's cookie, None once X11 programs cannot run.
    cookie: Option<auth::Cookie>,
    /// The watches on the sockets while no server runs.
    watches: Vec<RegistrationToken>,
    /// The server's event source on the loop while one runs: removing it stops the server.
    source: Option<RegistrationToken>,
    /// When the last server was spawned (`RESTART_AFTER`).
    started: Option<Instant>,
    /// When servers died within `RESTART_AFTER` of their start, the last `EARLY_WINDOW`'s.
    early_exits: Vec<Instant>,
    /// The mime types of the Wayland clipboard and primary selection, for
    /// a server that starts after they were set.
    selections: [Option<Vec<String>>; 2],
    /// An X11 client was refused a read of the selection since it last changed owner.
    refused: [bool; 2],
    /// The X11 programs that wait for a copied picture as a BMP, while it is made, and the copy's
    /// count of [`crate::clipboard::Clip::changes`].
    bmp: (u64, Weak<Mutex<Vec<OwnedFd>>>),
    /// The sandbox marks of the X11 selections on the seat.
    claims: claims::Claims,
    /// The X11 menus `menus::dismiss` has pressed for.
    pressed: Vec<X11Window>,
    /// The surface of the X11 tray's window (`tray`).
    tray_surface: Option<WlSurface>,
    /// The override-redirect windows of no type or a dialog's that showed while an X client held
    /// the pointer grab: menus to `menus::is_open_menu`.
    grabbing: Vec<X11Window>,
    /// Those of `grabbing` that `menus::close_asked` closes once nothing grabs the pointer.
    closing: Vec<X11Window>,
    /// The USSize each X window gave at its first map ([`State::x11_user_size`]), until it is
    /// destroyed.
    asked: std::collections::HashMap<X11Window, Option<(i32, i32)>>,
    /// The X windows shown with user time 0 whose program asked for them to be active since
    /// they last asked to map ([`State::x11_shown_unfocused`]).
    called: std::collections::HashSet<X11Window>,
    /// The startup ids X windows told of before they had a surface ([`State::x11_started`]), the
    /// newest [`STARTUPS_MAX`].
    startups: Vec<(X11Window, String)>,
    /// The window whose program last asked to move it before it mapped, and the pointer then, until
    /// the next press.
    pub(crate) early_move: Option<(X11Window, Point<f64, Logical>)>,
    /// The helper hears what programs send the root window.
    #[cfg(test)]
    pub listening: bool,
    /// The wait after a scale change for programs to answer the X sizes it kept (`scale`).
    kept_wait: Option<RegistrationToken>,
    /// What the running window manager last wrote to the root window's desktops.
    told_desktops: Option<desktops::Told>,
    /// What the running window manager last wrote of the frames and the work area.
    told_frames: frames::Told,
    /// The stacking order the running window manager was last given.
    told_stack: stack::Told,
    /// No X11 window has the focus, and X was not told ([`Self::settle_focus`]).
    let_go: bool,
    /// Where the X clients' processes are read: `/proc` outside tests.
    pub(crate) proc: std::path::PathBuf,
}

/// How long an X server must have run for its death not to count as a failed start.
const RESTART_AFTER: Duration = Duration::from_secs(5);
/// Failed starts within [`EARLY_WINDOW`] after which X11 stays off for the session.
const EARLY_EXITS_MAX: usize = 3;
const EARLY_WINDOW: Duration = Duration::from_secs(600);
/// The most X windows whose startup id waits for the window's surface.
const STARTUPS_MAX: usize = 16;
/// How long after it maps an X11 window may still be placed by its program: one that centres it,
/// or a game that goes to another screen before it goes full screen.
const OWN_PLACE: Duration = Duration::from_secs(1);
/// How long a program's asks to be active do not undo a minimize: it may answer the loss of the
/// keyboard with one.
pub(crate) const MINIMIZE_STANDS: Duration = Duration::from_millis(500);

/// Whether the display waits for the next X11 program after a server that ran `ran` (None:
/// unknown) died at `now`; `early` holds the failed starts before, and gains this one.
fn restarts(ran: Option<Duration>, early: &mut Vec<Instant>, now: Instant) -> bool {
    early.retain(|&t| now.duration_since(t) < EARLY_WINDOW);
    if ran.is_some_and(|r| r > RESTART_AFTER) {
        return true;
    }
    early.push(now);
    early.len() < EARLY_EXITS_MAX
}

fn slot(target: SelectionTarget) -> usize {
    match target {
        SelectionTarget::Clipboard => 0,
        SelectionTarget::Primary => 1,
    }
}

impl Xwayland {
    pub fn new(dh: &DisplayHandle) -> Xwayland {
        Xwayland {
            shell: XWaylandShellState::new::<State>(dh),
            wm: None,
            helper: None,
            client: None,
            told: None,
            look: None,
            pid: 0,
            pidfd: None,
            guard: None,
            sockets: None,
            cookie: None,
            watches: Vec::new(),
            source: None,
            started: None,
            early_exits: Vec::new(),
            selections: [None, None],
            refused: [false; 2],
            bmp: Default::default(),
            claims: claims::Claims::default(),
            pressed: Vec::new(),
            tray_surface: None,
            grabbing: Vec::new(),
            closing: Vec::new(),
            asked: Default::default(),
            called: Default::default(),
            startups: Vec::new(),
            early_move: None,
            #[cfg(test)]
            listening: false,
            kept_wait: None,
            told_desktops: None,
            told_frames: frames::Told::default(),
            told_stack: stack::Told::default(),
            let_go: false,
            proc: "/proc".into(),
        }
    }

    /// The running window manager's id.
    pub fn wm_id(&self) -> Option<XwmId> {
        self.wm.as_ref().map(|wm| wm.id())
    }

    /// Read the running X11 drag's listed actions; they come back to `State::x11_drag_actions`.
    pub fn read_drag_actions(&self) {
        self.send(helper::Req::DragActions);
    }

    /// Disconnect the X client owning `window`, as long as it is process `pid`.
    pub fn kill_owner(&self, window: u32, pid: u32) {
        self.send(helper::Req::KillOwner { window, pid });
    }

    /// The Xwayland server's pid, 0 while none runs.
    pub fn pid(&self) -> i32 {
        self.pid
    }

    fn send(&self, req: helper::Req) {
        if let Some(h) = &self.helper {
            h.send(req);
        }
    }

    /// While the window manager holds the server, the helper's connection waits and the keys do not.
    fn focus(&mut self, x: &X11Surface, focus: helper::Focus) {
        let (Some(wm), Some(h)) = (&self.wm, &self.helper) else {
            return;
        };
        self.let_go = false;
        h.focused.store(focus.window, SeqCst);
        tell("focus", wm.set_input_focus(Some(x)));
        h.send(helper::Req::Focus(focus));
    }

    fn unfocus(&mut self, window: X11Window) {
        if let Some(h) = &self.helper {
            let gone = h.focused.compare_exchange(window, x11rb::NONE, SeqCst, SeqCst);
            self.let_go |= gone.is_ok();
        }
    }

    /// Before the turn's keys go out. Within the turn another window of X11 may take over, and Wine
    /// would tell its program of the moment between.
    pub fn settle_focus(&mut self) {
        if std::mem::take(&mut self.let_go)
            && let Some(wm) = &self.wm
        {
            tell("unfocus", wm.set_input_focus(None));
        }
    }

    pub(crate) fn renew_focus(&self) {
        self.send(helper::Req::Renew);
    }

    pub fn census(&self) -> Option<&census::Census<Asked>> {
        self.helper.as_ref().map(|h| h.census())
    }

    /// The guard counts the waits for the server by turns of the main loop.
    pub fn turn_end(&self) {
        if let Some(guard) = &self.guard {
            guard.turn_end();
        }
    }
}

#[cfg(test)]
impl Xwayland {
    /// Whether X window `window`, not shown yet, told of its startup id.
    pub fn startup_heard(&self, window: X11Window) -> bool {
        self.startups.iter().any(|(x, _)| *x == window)
    }

    /// The display `start` holds and its cookie.
    pub fn display(&self) -> Option<(u32, [u8; 16])> {
        Some((self.sockets.as_ref()?.display(), self.cookie.as_ref()?.data()))
    }

    /// A copy of the running server's pidfd.
    pub fn server(&self) -> Option<OwnedFd> {
        self.pidfd.as_ref()?.try_clone().ok()
    }
}

pub(crate) use scale::{cursor_scale, hold_cursor_scale};

#[cfg(test)]
pub(crate) use helper::connect;

/// What a census was asked for, carried through it to [`State::x11_census_answered`].
pub enum Asked {
    /// Whether X11 claim `id` of `selection` may go on the seat unmarked.
    Claim { selection: SelectionTarget, id: u64 },
    /// A Wayland client's read of a file type from claim `id`.
    Read { selection: SelectionTarget, id: u64, mime: String, fd: OwnedFd },
    /// Whether an X11 drag may go on unmarked.
    Drag(crate::dnd::DragSource),
    /// A target's read of a file type from an unmarked X11 drag.
    DragRead { drag: crate::dnd::DragSource, mime: String, fd: OwnedFd },
}

fn owner(selection: SelectionTarget) -> census::Owner {
    match selection {
        SelectionTarget::Clipboard => census::Owner::Clipboard,
        SelectionTarget::Primary => census::Owner::Primary,
    }
}

/// Hold the first free display, write its cookie and wait for its first X11 program.
/// `DISPLAY` and `XAUTHORITY` are known at once and go into the session environment.
pub fn start(state: &mut State) {
    let s = match sockets::Sockets::reserve(None) {
        Ok(s) => s,
        Err(e) => return log::warn!("no X11 display; X11 programs will not run: {e}"),
    };
    let cookie = match auth::Cookie::write(&cookie_dir(), s.display()) {
        Ok(c) => c,
        Err(e) => return log::warn!("no X11 cookie; X11 programs will not run: {e}"),
    };
    log::info!("X11 display :{} waits for its first program", s.display());
    state.env.x11 = Some(crate::spawn::X11Env {
        display: format!(":{}", s.display()),
        authority: cookie.path().to_string_lossy().into_owned(),
    });
    state.xwayland.sockets = Some(s);
    state.xwayland.cookie = Some(cookie);
    watch(state);
}

fn cookie_dir() -> std::path::PathBuf {
    reprisexdg::runtime_dir()
        .unwrap_or_else(|| format!("/run/user/{}", rustix::process::getuid().as_raw()).into())
}

/// Watch the display's sockets: the first connection spawns Xwayland.
fn watch(state: &mut State) {
    let fds = match state.xwayland.sockets.as_ref().map(|s| s.watch_fds()) {
        Some(Ok(fds)) => fds,
        Some(Err(e)) => return give_up(state, &e.to_string()),
        None => return,
    };
    for fd in fds {
        let source = Generic::new(fd, Interest::READ, Mode::Level);
        let inserted = state.handle.insert_source(source, |_, _, state| {
            // `spawn` takes the watches off before the loop polls again;
            // both sockets may fire in one turn, and it runs once.
            state.handle.insert_idle(spawn);
            Ok(PostAction::Continue)
        });
        match inserted {
            Ok(token) => state.xwayland.watches.push(token),
            Err(e) => return give_up(state, &e.to_string()),
        }
    }
}

/// An X11 program connected: spawn Xwayland with the display's sockets, so it answers the program.
fn spawn(state: &mut State) {
    if state.xwayland.watches.is_empty() {
        return;
    }
    for token in state.xwayland.watches.drain(..) {
        state.handle.remove(token);
    }
    let (Some(sockets), Some(cookie)) = (&state.xwayland.sockets, &state.xwayland.cookie) else {
        return;
    };
    let display = sockets.display();
    let spawned = crate::spawn::with_signals_unblocked(|| {
        XWayland::spawn_on_display(
            &state.dh,
            display,
            &sockets.listeners(),
            std::iter::empty::<(&str, &str)>(),
            [std::ffi::OsStr::new("-auth"), cookie.path().as_os_str()],
            Stdio::null(),
            Stdio::inherit(),
            |_| {},
        )
    });
    let (xwayland, client) = match spawned {
        Ok(x) => x,
        Err(e) => return give_up(state, &e.to_string()),
    };
    log::info!("an X11 program connected; starting Xwayland on :{display}");
    state.start_x11_scale(&client);
    state.xwayland.started = Some(Instant::now());
    let inserted = state.handle.insert_source(xwayland, move |event, _, state| match event {
        XWaylandEvent::Ready { x11_socket, display_number } => {
            state.xwayland.pidfd = server_pidfd(&client);
            state.xwayland.guard = start_guard(state.xwayland.pidfd.as_ref());
            match X11Wm::start_wm(state.handle.clone(), &state.dh, x11_socket, client.clone()) {
                Ok(wm) => {
                    log::info!("xwayland ready on DISPLAY=:{display_number}");
                    state.xwayland.wm = Some(wm);
                    state.xwayland.let_go = true;
                    state.xwayland.pid = (state.xwayland.pidfd.as_ref())
                        .and_then(|fd| reprisebus::pidfd::pid_of(fd).ok().flatten())
                        .and_then(|p| i32::try_from(p).ok())
                        .unwrap_or(0);
                    state.xwayland.helper = start_helper(state, display_number);
                    state.xwayland.look = None;
                    state.xwayland.told_desktops = None;
                    state.xwayland.told_frames = frames::Told::default();
                    state.toplevels.dirty = true;
                    let look = crate::tray::settings::Appearance::live(state);
                    state.sync_x11_look(&look);
                    state.sync_x11_cursor();
                    state.xwayland.told = None;
                    state.sync_x11_dpi();
                    state.selections_to_new_x11();
                }
                Err(e) => {
                    log::warn!("X11 window manager: {e}");
                    state.xwayland.pidfd = None;
                    state.handle.insert_idle(restart);
                }
            }
        }
        XWaylandEvent::Error => {
            log::warn!("Xwayland exited while starting");
            state.handle.insert_idle(restart);
        }
    });
    match inserted {
        Ok(token) => state.xwayland.source = Some(token),
        Err(e) => give_up(state, &e.to_string()),
    }
}

/// No X11 program has been connected for a while: stop the server. Its window manager hears it go
/// (`disconnected`), and the display waits for the next program (`restart`).
///
/// A signal, not dropping Smithay's handle: that only marks Xwayland's
/// Wayland connection dead, and the connection closes on the next client
/// request Reprise reads, which an idle desktop may not send for long.
fn stop(state: &mut State) {
    let (Some(pidfd), Some(_)) = (&state.xwayland.pidfd, &state.xwayland.source) else {
        return;
    };
    log::info!("no X11 program for {:?}; stopping Xwayland", helper::IDLE_GRACE);
    state.xwayland.helper = None;
    if let Err(e) = crate::screenrecord::signal(pidfd, libc::SIGTERM) {
        log::warn!("stopping Xwayland: {e}");
    }
}

/// After the X server went: wait for the next program on the display, unless
/// it was the [`EARLY_EXITS_MAX`]th to die at its start within [`EARLY_WINDOW`].
fn restart(state: &mut State) {
    if let Some(token) = state.xwayland.source.take() {
        state.handle.remove(token);
    }
    state.xwayland.client = None;
    if state.xwayland.guard.take().is_some_and(|g| g.stop()) {
        crate::notifyview::notice(
            state,
            crate::notifyview::Own::Session,
            &tr!("misc-xwayland-ended-title"),
            &tr!("misc-xwayland-ended-body"),
        );
    }
    if !state.xwayland.watches.is_empty() || state.xwayland.cookie.is_none() {
        return;
    }
    let ran = state.xwayland.started.map(|t| t.elapsed());
    if !restarts(ran, &mut state.xwayland.early_exits, Instant::now()) {
        return give_up(
            state,
            &format!("Xwayland died within {RESTART_AFTER:?} of its start {EARLY_EXITS_MAX} times"),
        );
    }
    if ran.is_none_or(|r| r <= RESTART_AFTER) {
        log::warn!("Xwayland died at its start; the next X11 program starts it again");
    }
    watch(state);
}

/// X11 programs cannot run: refuse connections on the display, which stays held so no other server
/// takes it, take `DISPLAY` out of the session and say so once.
fn give_up(state: &mut State, why: &str) {
    log::warn!("{why}; X11 programs will not run");
    crate::notifyview::notice(
        state,
        crate::notifyview::Own::Session,
        &tr!("misc-xwayland-down-title"),
        &tr!("misc-xwayland-down-body"),
    );
    for token in state.xwayland.watches.drain(..) {
        state.handle.remove(token);
    }
    if let Some(Err(e)) = state.xwayland.sockets.as_ref().map(|s| s.refuse()) {
        log::warn!("X11 display: {e}");
    }
    state.xwayland.cookie = None;
    state.env.x11 = None;
    crate::spawn::export_session_env(&state.env);
}

/// A copy of the pidfd Smithay opened on the Xwayland server it spawned.
fn server_pidfd(client: &Client) -> Option<OwnedFd> {
    let fd = client.get_data::<XWaylandClientData>()?.pidfd()?;
    fd.try_clone_to_owned().map_err(|e| log::warn!("Xwayland pidfd: {e}")).ok()
}

fn start_guard(server: Option<&OwnedFd>) -> Option<Rc<guard::Guard>> {
    (server?.try_clone())
        .and_then(guard::Guard::start)
        .map_err(|e| log::warn!("X11 guard: {e}"))
        .ok()
}

/// The helper thread and the loop source its answers come back on.
fn start_helper(state: &mut State, display: u32) -> Option<helper::Helper> {
    let cookie = state.xwayland.cookie.as_ref()?.data();
    let tx = crate::fsjobs::on_loop(&state.handle, "X11 helper", |state, back| match back {
        helper::Back::Icon(window, icon) => {
            state.x11_icon_arrived(window, icon);
        }
        helper::Back::EmulatedModes(window, modes) => state.x11_modes_arrived(window, &modes),
        helper::Back::Idle => stop(state),
        helper::Back::DragActions(actions) => {
            state.x11_drag_actions(actions);
        }
        helper::Back::Grabbed(windows, close) => menus::grabbed(state, windows, close),
        helper::Back::Bell(window) => state.x11_bell(window),
        helper::Back::Maximize(window, change, _waits) => {
            state.x11_maximize_axis(window, change);
        }
        helper::Back::Started(window, id, _waits) => state.x11_started(window, id),
        helper::Back::TrayIcon(icon) => crate::tray::show_x11(state, *icon),
        helper::Back::TrayPlaced(click, spot) => state.x11_icon_placed(click, spot),
        helper::Back::TrayPressed => state.x11_icon_pressed(),
        helper::Back::UserDpi(dpi) => state.x11_user_dpi(&dpi),
        #[cfg(test)]
        helper::Back::Listening => state.xwayland.listening = true,
        helper::Back::Census(clears, asked) => {
            state.x11_census_answered(clears, asked);
        }
    });
    match helper::Helper::spawn(display, cookie, tx) {
        Ok(h) => Some(h),
        Err(e) => {
            log::warn!("X11 focus connection: {e}");
            None
        }
    }
}

/// Whether `x`'s client marks it urgent: WM_HINTS' UrgencyHint or `_NET_WM_STATE_DEMANDS_ATTENTION`.
fn urgent(x: &X11Surface) -> bool {
    x.hints().is_some_and(|h| h.urgent) || x.demands_attention()
}

/// What a managed X11 window is by its `_NET_WM_WINDOW_TYPE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Managed {
    Normal,
    Splash,
    /// A notification, a tooltip or a menu.
    Passive,
    Dock,
    Desktop,
}

pub fn managed_kind(x: &X11Surface) -> Managed {
    use WmWindowType::*;
    match x.window_type() {
        Some(Splash) => Managed::Splash,
        Some(Combo | Dnd | DropdownMenu | Notification | PopupMenu | Tooltip) => Managed::Passive,
        Some(Dock) => Managed::Dock,
        Some(Desktop) => Managed::Desktop,
        // `Menu` is one torn off its window: its frame moves and closes it.
        Some(Dialog | Menu | Normal | Toolbar | Utility) | None => Managed::Normal,
    }
}

/// Whether an X11 window's Motif hints leave the frame to us: a window
/// that drops the border or the title draws its own chrome.
pub fn decorated(hints: &MwmHints, kind: Managed) -> bool {
    hints.decorations.map_or(kind == Managed::Normal, |d| {
        d.contains(MwmDecorationsHint::ALL)
            || d.contains(MwmDecorationsHint::BORDER | MwmDecorationsHint::TITLE)
    })
}

fn framed(x: &X11Surface) -> bool {
    decorated(&x.motif_hints(), managed_kind(x))
}

/// Whether X11 window `x` drops our frame and gives a position of its own (WM_NORMAL_HINTS'
/// USPosition), as a splash screen does; window memory leaves it where it asks.
pub fn own_place(x: &X11Surface) -> bool {
    frameless_at_own_place(&x.motif_hints(), x.size_hints().as_ref())
}

/// For a request to an X11 window, which fails once the window or the X server is gone.
pub(crate) fn tell<E: std::fmt::Display>(what: &str, done: Result<(), E>) {
    if let Err(e) = done {
        log::debug!("x11 {what}: {e}");
    }
}

/// The size X11 window `x`'s program gives as the user's now (WM_NORMAL_HINTS' USSize, as
/// `-geometry` sets), in X pixels.
fn user_size(x: &X11Surface) -> Option<(i32, i32)> {
    match x.size_hints()?.size? {
        (WmSizeHintsSpecification::UserSpecified, w, h) => Some((w, h)),
        _ => None,
    }
}

fn frameless_at_own_place(motif: &MwmHints, size: Option<&WmSizeHints>) -> bool {
    let user = |h: &WmSizeHints| {
        matches!(h.position, Some((WmSizeHintsSpecification::UserSpecified, _, _)))
    };
    !decorated(motif, Managed::Normal) && size.is_some_and(user)
}

/// Whether an override-redirect window has a use for the keyboard: its `WM_HINTS` don't refuse
/// input, and it is not a menu, tooltip, notification or the like.
pub fn override_redirect_wants_focus(kind: Option<WmWindowType>, input: WmInputModel) -> bool {
    input != WmInputModel::None
        && !matches!(
            kind,
            Some(
                WmWindowType::Combo
                    | WmWindowType::Desktop
                    | WmWindowType::Dnd
                    | WmWindowType::DropdownMenu
                    | WmWindowType::Menu
                    | WmWindowType::Notification
                    | WmWindowType::PopupMenu
                    | WmWindowType::Splash
                    | WmWindowType::Tooltip
                    | WmWindowType::Utility
            )
        )
}

/// The frame edges a `_NET_WM_MOVERESIZE` edge pulls.
fn edges(e: ResizeEdge) -> Edges {
    match e {
        ResizeEdge::Top => Edges::TOP,
        ResizeEdge::Bottom => Edges::BOTTOM,
        ResizeEdge::Left => Edges::LEFT,
        ResizeEdge::Right => Edges::RIGHT,
        ResizeEdge::TopLeft => Edges::TOP | Edges::LEFT,
        ResizeEdge::TopRight => Edges::TOP | Edges::RIGHT,
        ResizeEdge::BottomLeft => Edges::BOTTOM | Edges::LEFT,
        ResizeEdge::BottomRight => Edges::BOTTOM | Edges::RIGHT,
    }
}

impl State {
    /// The window of X11 window `x`, mapped or not.
    pub fn window_for_x11(&self, x: &X11Surface) -> Option<WindowId> {
        self.window_for_x11_id(x.window_id())
    }

    pub(crate) fn window_for_x11_id(&self, id: X11Window) -> Option<WindowId> {
        self.windows.iter().find(|w| w.x11().is_some_and(|x| x.window_id() == id)).map(|w| w.id)
    }

    /// The USSize X11 window `x`'s program gave when its X window first mapped, in X pixels: Qt
    /// resends its current size on each show, so a later one is not the user's.
    pub(crate) fn x11_user_size(&self, x: &X11Surface) -> Option<(i32, i32)> {
        match self.xwayland.asked.get(&x.window_id()) {
            Some(&asked) => asked,
            None => user_size(x),
        }
    }

    /// Whether `w`'s program asks that it not be given the keyboard as it maps: an X11 window
    /// with user time 0, not asked to be active since.
    pub(crate) fn x11_shown_unfocused(&self, w: WindowId) -> bool {
        (self.win(w).and_then(Window::x11)).is_some_and(|x| {
            x.user_time() == Some(0) && !self.xwayland.called.contains(&x.window_id())
        })
    }

    /// Minimized X11 window `w`'s program asks for it to be active, as on a second start: it comes
    /// up where the person asked the program to act, else as one that restores itself.
    fn x11_comes_back(&mut self, w: WindowId) {
        let at = self.win(w).and_then(|x| x.minimized_at);
        if at.is_some_and(|at| at.elapsed() < MINIMIZE_STANDS) {
            return;
        }
        let sandboxed = !self.x11_from_host(w);
        let ask = self.take_raise(w, sandboxed);
        if !self.raise_by(w, ask) {
            self.restore_on_request(w);
        }
    }

    /// X11 does not say who asks. Wine shows a window without the keyboard and asks for it to be
    /// active then, which is weighed once per map, as a map without that wish.
    fn x11_asks_to_be_active(&mut self, window: &X11Surface) {
        if let Some(w) = self.mapped_x11(window) {
            crate::tray::restore::asked(self, w);
            if self.win(w).is_some_and(|x| x.minimized) {
                return self.x11_comes_back(w);
            }
        }
        let first =
            window.user_time() == Some(0) && self.xwayland.called.insert(window.window_id());
        let asks = (self.mapped_x11(window))
            .filter(|&w| self.win(w).is_some_and(|x| x.wants_focus() && !x.opens_keyless()));
        let Some(w) = asks else {
            return;
        };
        let sandboxed = !self.x11_from_host(w);
        let ask = self.take_raise(w, sandboxed);
        if ask.is_some() {
            return self.raise_or_flag(w, ask);
        }
        if !self.shown_here(w) || self.desktop_locked() {
            return;
        }
        let waits = first && self.win(w).is_some_and(|x| x.keyboard_seq.is_none());
        if waits && self.takes_focus_on_map(w, false) || self.x11_program_in_front(w) {
            match self.held_under_prompt(w) {
                true => self.place_under_prompt(w),
                false => self.focus_window(w),
            }
        }
    }

    /// X11 window `w` mapped or its program asked for it to be active. Wine takes it as that, and
    /// gives it the keys, until the property is written: one that does not get the front is told.
    pub(crate) fn x11_stays_behind(&mut self, w: WindowId) {
        let asked = self.win(w).is_some_and(|x| x.x11().is_some()) && !self.x11_shown_unfocused(w);
        // A box of the window in front keeps the keys: told, Wine types into the window beneath it.
        let front = self.focused.is_some_and(|f| f == w || self.is_owner_of(f, w));
        if asked && !front {
            self.xwayland.send(helper::Req::TellActive);
        }
    }

    /// Whether the keyboard is in a window of `w`'s process, not in a panel over it.
    fn x11_program_in_front(&self, w: WindowId) -> bool {
        let pid = self.client_pid(w);
        let front = self.focused.filter(|_| self.layers_shell.focused.is_none());
        pid.is_some() && front.and_then(|f| self.client_pid(f)) == pid
    }

    /// An X11 program rang the bell from X11 window `top` (a toplevel or its frame), else from
    /// no window: rung for that window's surface, or the focused window's when it is an X11 one.
    fn x11_bell(&mut self, top: Option<X11Window>) {
        let window = match top {
            Some(id) => self.windows.iter().find(|w| {
                w.x11().is_some_and(|x| x.window_id() == id || x.mapped_window_id() == Some(id))
            }),
            None => self.focused.and_then(|f| self.win(f)).filter(|w| w.x11().is_some()),
        };
        let surface = window.map(|w| w.wl_surface().clone());
        self.ring_bell(surface);
    }

    /// The program of X11 window `window` said it was started with startup id `id`.
    fn x11_started(&mut self, window: X11Window, id: String) {
        match self.window_for_x11_id(window) {
            Some(w) => self.x11_startup(w, id),
            None => {
                let kept = &mut self.xwayland.startups;
                kept.retain(|(x, _)| *x != window);
                if kept.len() == STARTUPS_MAX {
                    kept.remove(0);
                }
                kept.push((window, id));
            }
        }
    }

    /// Whether startup id `id` still names something of the last 30 s: an activation token not used
    /// up, or a start that waits for its window or is held by one, which hands it on as it closes.
    fn startup_id_live(&self, id: &str) -> bool {
        let held = |w: &Window| w.launch.as_ref().is_some_and(|l| l.token_live(id));
        self.token_live(id) || crate::mapfocus::recorded_token(id) || self.windows.iter().any(held)
    }

    /// X11 window `w` was started with startup id `id`, the activation token its start was handed
    /// as `DESKTOP_STARTUP_ID`: it presents the token as a Wayland window does through
    /// xdg-activation, and takes the start's launch by it though its process descends from none
    /// (Wine starts a program in a session of its own). Any X11 program can read another's id, so
    /// only a window whose process is known to run outside any sandbox presents one.
    fn x11_startup(&mut self, w: WindowId, id: String) {
        let Some(win) = self.win(w) else { return };
        if win.override_redirect || win.x11_startup.as_ref() == Some(&id) {
            return;
        }
        // Asked first: any program may send ids.
        if !self.startup_id_live(&id) || !self.x11_from_host(w) {
            return;
        }
        let Some(win) = self.win_mut(w) else { return };
        win.x11_startup = Some(id.clone());
        let mapped = win.mapped;
        self.present_startup_id(w, &id);
        // Mapped before the id was heard: weighed again with the launch it names.
        if mapped {
            self.take_launch_late(w, &id);
        }
    }

    /// Whether X11 window `w`'s process is known to run outside any sandbox. Asked once for one
    /// that is not: it reads the program's own root, which may stall.
    pub(crate) fn x11_from_host(&mut self, w: WindowId) -> bool {
        let Some(win) = self.win(w).filter(|x| !x.x11_unplaced) else { return false };
        // Alive after the read too, so the pid named no other process.
        let host = (win.x11_pid).is_some_and(|p| crate::sandbox::x11_host(p, &self.xwayland.proc))
            && win.x11_live_pid().is_some();
        if let Some(win) = self.win_mut(w) {
            win.x11_unplaced = !host;
        }
        host
    }

    /// `x` sets or clears `_NET_WM_STATE_DEMANDS_ATTENTION`.
    fn x11_demands_attention(&mut self, x: &X11Surface, demands: bool) {
        let what = format!("demands attention of {:?}", x.window_id());
        tell(&what, x.set_demands_attention(demands));
        if let Some(w) = self.window_for_x11(x) {
            self.x11_urgency(w, urgent(x));
        }
    }

    fn mapped_x11(&self, x: &X11Surface) -> Option<WindowId> {
        self.window_for_x11(x).filter(|&w| self.win(w).is_some_and(|w| w.mapped))
    }

    /// The mark the X11 drag starting now has (docs/security.md, "X11"), and the census that may
    /// take it off asked for.
    pub(crate) fn x11_drag_mark(&self, offered: &[String]) -> (crate::dnd::X11Mark, bool) {
        use crate::dnd::X11Mark;
        if crate::dnd::x11_drag_sandboxed(self.focused_x11_app()) {
            (X11Mark::Held, false)
        } else if reprisefs::dropdata::names_files(offered) {
            (X11Mark::Marked, true)
        } else {
            (X11Mark::Cleared, false)
        }
    }

    /// A census came back with `clears` for `asked`.
    fn x11_census_answered(&mut self, clears: bool, asked: Asked) {
        match asked {
            Asked::Claim { selection, id } => {
                if let Some(mimes) = self.xwayland.claims.answered(slot(selection), id, clears) {
                    let from = Offered { claim: id, marked: false };
                    self.x11_offer(selection, from, mimes);
                }
            }
            Asked::Read { selection, id, mime, fd } => {
                match self.xwayland.claims.read_answered(slot(selection), id, clears) {
                    claims::Read::Send => self.x11_send_selection(selection, mime, fd),
                    claims::Read::Refuse(again) => {
                        log::info!(
                            "X11 clipboard: a read of {mime} is refused, as no census clears it"
                        );
                        drop(fd);
                        if let Some(mimes) = again {
                            let from = Offered { claim: id, marked: true };
                            self.x11_offer(selection, from, mimes);
                        }
                    }
                }
            }
            Asked::Drag(drag) if clears => drag.x11_clear(),
            Asked::Drag(_) => {}
            Asked::DragRead { drag, mime, fd } if clears && !drag.sandboxed() => {
                drag.x11_send(&mime, fd);
            }
            Asked::DragRead { drag, mime, .. } => {
                log::info!("X11 drag: a read of {mime} is refused, as no census clears it");
                drag.x11_refuse();
            }
        }
    }

    /// Put X11 claim `from` of `selection` on the seat offering `mimes`.
    fn x11_offer(&mut self, selection: SelectionTarget, from: Offered, mimes: Vec<String>) {
        let Some(wm) = self.xwayland.wm.as_ref() else {
            return;
        };
        let owner = Owner::X11(wm.id(), from, wm.selection_owner_client(selection));
        match selection {
            SelectionTarget::Clipboard => {
                self.clip.offered.clone_from(&mimes);
                self.clip.mark = reprisefs::dropdata::Mark::of(&mimes);
                set_data_device_selection(&self.dh, &self.seat, mimes, owner);
                self.clipboard_changed();
            }
            SelectionTarget::Primary => {
                self.clip.primary_offered.clone_from(&mimes);
                set_primary_selection(&self.dh, &self.seat, mimes, owner);
            }
        }
    }

    /// The focused window, as the clipboard bridge sees it. The lock leaves the window it covers
    /// focused.
    fn bridge_focus(&self) -> bridge::Focus {
        if self.desktop_locked() {
            return bridge::Focus::Locked;
        }
        match self.focused.and_then(|w| self.win(w)) {
            None => bridge::Focus::None,
            Some(w) if w.x11().is_some() => bridge::Focus::X11,
            Some(w) => bridge::Focus::Wayland(crate::sandbox::window_context_app(w)),
        }
    }

    /// The X11 copy that is the seat's `selection`, as offered, and the client that made it.
    fn x11_copy(&self, xwm: XwmId, selection: SelectionTarget) -> Option<(Offered, Option<u32>)> {
        match self.holder(selection)? {
            Owner::X11(id, from, client) if id == xwm => Some((from, client)),
            _ => None,
        }
    }

    /// The bridge refused a copy that took X11's `selection` from the X11 copy on the seat. A read
    /// of that one would bring the refused copy, so the seat's selection empties. What the history
    /// recorded of it is not offered: the new copy may be a password manager's wipe of it.
    fn x11_copy_replaced(&mut self, selection: SelectionTarget) {
        self.xwayland.claims.gone(slot(selection));
        self.empty_seat_selection(selection);
    }

    fn empty_seat_selection(&mut self, selection: SelectionTarget) {
        match selection {
            SelectionTarget::Clipboard => {
                self.clip.offered.clear();
                self.clip.mark = reprisefs::dropdata::Mark::Host;
                clear_data_device_selection(&self.dh, &self.seat);
                self.clipboard_changed();
            }
            SelectionTarget::Primary => {
                self.clip.primary_offered.clear();
                clear_primary_selection(&self.dh, &self.seat);
            }
        }
    }

    /// [`bridge::verdict`] on `event` for `selection`, from the focus and the X11 owner now.
    fn bridge_verdict(
        &self,
        xwm: XwmId,
        event: bridge::Event,
        selection: SelectionTarget,
    ) -> bridge::Verdict {
        let copy = self.x11_copy(xwm, selection);
        let holder = copy.and_then(|(_, client)| client);
        let wm = self.xwayland.wm.as_ref();
        let renews =
            holder.is_some() && holder == wm.and_then(|wm| wm.selection_owner_client(selection));
        let owner_app = || {
            let pid = wm?.selection_owner_pid(selection)?;
            crate::sandbox::x11_owner_app(pid, &self.xwayland.proc)
        };
        bridge::verdict(event, selection, &self.bridge_focus(), copy.is_some(), renews, owner_app)
    }

    /// Give X11 window `x` the X input focus and the top of the X stacking order until
    /// [`State::refresh_x11_stack`] puts it under the windows kept on top, or take the focus back.
    pub fn activate_x11(&mut self, x: &X11Surface, on: bool) {
        tell("activate", x.set_activated(on));
        if !on {
            self.xwayland.unfocus(x.window_id());
            return;
        }
        self.renew_refused_selections();
        if !x.is_override_redirect()
            && let Some(wm) = self.xwayland.wm.as_mut()
        {
            // Over the menus and tooltips it was raised above too, which the order leaves alone.
            tell("raise", wm.raise_window(x));
            self.xwayland.told_stack.raised(x.window_id());
        }
        if let Some(focus) = self.x11_focus(x) {
            self.xwayland.focus(x, focus);
        }
    }

    /// Focused `w` was picked again: an X11 window whose X input focus went elsewhere gets it back.
    pub fn refocus_x11(&mut self, w: WindowId) {
        self.renew_refused_selections();
        let x = self.win(w).and_then(crate::window::Window::x11);
        if let Some(focus) = x.and_then(|x| self.x11_focus(x)) {
            self.xwayland.send(helper::Req::Refocus(focus));
        }
    }

    /// Focused `w` goes: were it an X11 window, its X window is not to be given the X input focus
    /// again.
    pub(crate) fn x11_focus_gone(&mut self, w: WindowId) {
        if let Some(x) = self.win(w).and_then(crate::window::Window::x11) {
            let x = x.window_id();
            self.xwayland.unfocus(x);
        }
    }

    fn x11_focus(&self, x: &X11Surface) -> Option<helper::Focus> {
        let (input, take) = match x.input_model() {
            WmInputModel::None => return None,
            WmInputModel::Passive => (true, false),
            WmInputModel::LocallyActive => (true, true),
            WmInputModel::GloballyActive => (false, true),
        };
        let win = self.window_for_x11(x).and_then(|w| self.win(w));
        Some(helper::Focus {
            window: x.window_id(),
            input,
            take,
            pid: win.and_then(|w| w.x11_pid).and_then(|p| u32::try_from(p).ok()),
        })
    }

    /// The helper read X11 window `window`'s `_NET_WM_ICON`.
    fn x11_icon_arrived(&mut self, window: X11Window, icon: Option<reprisekit::icon::IconSource>) {
        let Some(w) = self.window_for_x11_id(window) else {
            return;
        };
        let changed = self.win_mut(w).is_some_and(|win| win.set_icon(icon));
        if changed && self.win(w).is_some_and(|w| w.mapped) {
            self.retitled(w, crate::retitle::Changes::ICON);
        }
    }

    fn x11_modes_arrived(&mut self, window: X11Window, modes: &[[u32; 4]]) {
        let scale = self.x11_scale();
        let at = |v: u32| (f64::from(v) / scale).round() as i32;
        let Some(w) = self.window_for_x11_id(window) else {
            return;
        };
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.x11_modes = modes.iter().map(|m| m.map(at)).collect();
        if win.mapped && win.fullscreen {
            self.redraw_changed(|s| s.fit_maximized(w));
        }
    }

    /// A Wayland client (or Reprise) set the selection offering
    /// `mime_types`, None when it cleared it: X11 clients see it too.
    pub fn wayland_selection_to_x11(
        &mut self,
        target: SelectionTarget,
        mime_types: Option<Vec<String>>,
    ) {
        self.xwayland.selections[slot(target)].clone_from(&mime_types);
        self.xwayland.claims.gone(slot(target));
        self.own_x11_selection(target, mime_types);
    }

    fn own_x11_selection(&mut self, target: SelectionTarget, mut mime_types: Option<Vec<String>>) {
        self.xwayland.refused[slot(target)] = false;
        if let Some(mimes) = mime_types.as_mut().filter(|m| lacks_bmp(target, m)) {
            mimes.push(BMP.into());
        }
        if let Some(wm) = self.xwayland.wm.as_mut()
            && let Err(e) = wm.new_selection(target, mime_types)
        {
            log::warn!("X11 clipboard: {e}");
        }
    }

    /// Makes the BMP once for all who ask meanwhile. They read nothing when the PNG does not come,
    /// is past [`pasted_file`]'s limits, or the clipboard changes first.
    fn x11_send_bmp(&mut self, fd: OwnedFd) {
        let copy = self.clip.changes;
        let (of, askers) = &self.xwayland.bmp;
        if let Some(askers) = askers.upgrade().filter(|_| *of == copy) {
            return lock(&askers).push(fd);
        }
        let askers = Arc::new(Mutex::new(vec![fd]));
        self.xwayland.bmp = (copy, Arc::downgrade(&askers));
        self.clip_image(move |state, mime, png| {
            state.spawn_job(move || {
                let bmp = pasted_file(&png, Some(mime), &Still::Bmp).map(|(b, _)| Arc::from(b));
                Box::new(move |state| match bmp {
                    Ok(bmp) if state.clip.changes == copy => {
                        for fd in lock(&askers).drain(..) {
                            write_detached(fd, Arc::clone(&bmp));
                        }
                    }
                    Ok(_) => {}
                    Err(e) => log::info!("X11 clipboard: a copied picture as a BMP: {e}"),
                })
            })
        });
    }

    /// A clipboard manager reads a copy only when its owner changes. One with a password manager's
    /// hint is not for it and is not announced again.
    fn renew_refused_selections(&mut self) {
        if self.bridge_focus() != bridge::Focus::X11 {
            return;
        }
        for target in [SelectionTarget::Clipboard, SelectionTarget::Primary] {
            if std::mem::take(&mut self.xwayland.refused[slot(target)])
                && let Some(mimes) = self.xwayland.selections[slot(target)].clone()
                && !marked_secret(&mimes)
            {
                self.own_x11_selection(target, Some(mimes));
            }
        }
    }

    /// Whether X11 programs see a copy with a password manager's hint as `selection`.
    fn x11_sees_secret(&self, selection: SelectionTarget) -> bool {
        self.xwayland.selections[slot(selection)].as_deref().is_some_and(marked_secret)
    }

    /// Whether the person's last press or key went into an X11 window and the focused one is of the
    /// process that made X window `requestor`.
    fn x11_pasted_into(&self, requestor: X11Window) -> bool {
        let x11 = self.xwayland.client.as_ref().map(Client::id);
        if x11.is_none() || self.turns.last_to() != Some(x11.as_ref()) {
            return false;
        }
        let focused = self.focused.and_then(|w| self.win(w)).and_then(|w| w.x11_pid);
        let asks = self.xwayland.wm.as_ref().and_then(|wm| wm.client_pid(requestor));
        focused.is_some() && focused == asks.and_then(|p| p.try_into().ok())
    }

    /// A server that just started learns the Wayland selections set before it.
    fn selections_to_new_x11(&mut self) {
        for target in [SelectionTarget::Clipboard, SelectionTarget::Primary] {
            if let Some(mimes) = self.xwayland.selections[slot(target)].clone() {
                self.wayland_selection_to_x11(target, Some(mimes));
            }
        }
    }

    /// A Wayland client reads, through offer `from`, the selection an X11 client set. A file
    /// type waits for a census or is refused as `claims` rules.
    pub fn x11_selection_to_wayland(
        &mut self,
        target: SelectionTarget,
        from: Offered,
        mime: String,
        fd: OwnedFd,
    ) {
        match (self.xwayland.claims.read(slot(target), from, &mime), self.xwayland.census()) {
            (claims::Plan::Census(id), Some(census)) => {
                let then = Asked::Read { selection: target, id, mime, fd };
                census.ask(owner(target), then);
            }
            (claims::Plan::Census(_), None) => {
                log::info!("X11 clipboard: a read of {mime} is refused, as no census runs");
            }
            (claims::Plan::Refuse, _) => {
                log::info!(
                    "X11 clipboard: a read of {mime} is refused, as its copy is no longer the clipboard's"
                );
            }
            (claims::Plan::Send, _) => self.x11_send_selection(target, mime, fd),
        }
    }

    fn x11_send_selection(&mut self, target: SelectionTarget, mime: String, fd: OwnedFd) {
        if let Some(wm) = self.xwayland.wm.as_mut()
            && let Err(e) = wm.send_selection(target, mime, fd)
        {
            log::warn!("X11 clipboard: {e}");
        }
    }

    /// A maximize request naming one axis (`helper::one_axis`): Reprise maximizes both.
    fn x11_maximize_axis(&mut self, id: X11Window, change: helper::StateChange) {
        let Some(x) =
            self.window_for_x11_id(id).and_then(|w| self.win(w)).and_then(|w| w.x11().cloned())
        else {
            return;
        };
        let on = match change {
            helper::StateChange::Add => true,
            helper::StateChange::Remove => false,
            helper::StateChange::Toggle => !x.is_maximized(),
        };
        if on != x.is_maximized() {
            self.x11_maximize(&x, on);
        }
    }

    /// Whether an X11 `_NET_WM_MOVERESIZE` for `w` may start a move or resize. The message carries
    /// no serial, so it needs a button down on the seat and `w` holding the focus.
    fn x11_grab_allowed(&self, w: WindowId) -> bool {
        self.buttons_down > 0 && self.focused == Some(w)
    }

    /// Starts the move that `w`'s program asked for before `w` mapped, as with a tab pulled out of
    /// a window. `w` takes the held press over from a window of the same process only.
    pub(crate) fn x11_early_move(&mut self, w: WindowId) {
        let Some(win) = self.win(w) else {
            return;
        };
        let (id, origin) = (win.x11().map(X11Surface::window_id), (win.x, win.y));
        let Some((_, at)) = self.xwayland.early_move.take_if(|(x, _)| Some(*x) == id) else {
            return;
        };
        let pressed = self.press_on.and_then(|(from, _)| self.client_pid(from));
        if self.x11_grab_allowed(w) && pressed.is_some() && pressed == self.client_pid(w) {
            self.press_at = at.into();
            self.press_on = Some((w, origin));
            self.begin_client_move(w);
        }
    }

    /// Done while the person holds a button on `w`, as on a title bar that its program draws, as it
    /// opens ([`Window::places_itself`]) and with a change of its frame ([`Window::reframed`]).
    fn x11_places(&mut self, w: WindowId, x: Option<i32>, y: Option<i32>) {
        let dragged = self.x11_grab_allowed(w);
        let reframed = self.win_mut(w).is_some_and(|w| std::mem::take(&mut w.reframed));
        let Some(win) = self.win(w) else {
            return;
        };
        let opening = win.places_itself
            && win.mapped_at.is_some_and(|t| t.elapsed() < OWN_PLACE)
            && self.tabs.groups.group_of(w).is_none();
        let (old, client) = (win.client_origin(), win.geom.client);
        let to = (x.unwrap_or(old.0), y.unwrap_or(old.1));
        if to == old || !(dragged || opening || reframed) || self.interaction.acts_on(w) {
            return;
        }
        let frame = win.frame_rect();
        let to = Rect::new(to.0 - client.x, to.1 - client.y, frame.width, frame.height);
        let to = if opening && !dragged { self.opens_inside(w, to) } else { to };
        let (x, y) = self.caption_held(win, to);
        self.drag_to(w, x, y);
        if dragged {
            self.user_placed(w);
        } else if let Some(win) = self.win_mut(w) {
            win.way = None;
        }
    }

    /// Frame `r`, where `w`'s program opens it, moved into the work area under it. A side longer
    /// than the area stays, as on a window across two screens; so do a dock and an [`own_place`].
    pub(crate) fn opens_inside(&self, w: WindowId, r: Rect) -> Rect {
        let held = (self.win(w))
            .is_some_and(|x| x.x11_kind() == Managed::Normal && !x.x11().is_some_and(own_place));
        let Some(area) = self.work_area_under(w, r).filter(|_| held) else {
            return r;
        };
        let (x, y) = keep_inside((r.x, r.y), (r.width, r.height), area);
        Rect {
            x: if r.width <= area.width { x } else { r.x },
            y: if r.height <= area.height { y } else { r.y },
            ..r
        }
    }

    /// Frame `r` of `win` moved until a grip of its title bar is in the nearest work area.
    fn caption_held(&self, win: &Window, r: Rect) -> (i32, i32) {
        let near = self.clamp_to_layout((f64::from(r.x + r.width / 2), f64::from(r.y)).into());
        let area = win.with_shadow(self.usable_area(self.output_at(near.x, near.y).as_ref()));
        let grip = self.config.theme.metrics.caption_height.min(r.width);
        (
            r.x.min(area.right() - grip).max(area.x + grip - r.width),
            r.y.min(area.bottom() - grip).max(area.y),
        )
    }
}

impl XWaylandShellHandler for State {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland.shell
    }

    /// Xwayland draws X11 window `x` into `wl`, which maps on its first buffer. The helper reads
    /// its icon and, for what may be a menu, whether an X client holds the pointer grab.
    fn surface_associated(&mut self, _xwm: XwmId, wl: WlSurface, x: X11Surface) {
        if (self.xwayland.helper.as_ref()).is_some_and(|h| h.tray.load(SeqCst) == x.window_id()) {
            self.xwayland.tray_surface = Some(wl);
            return;
        }
        if let Some(old) = self.window_for_x11(&x) {
            self.destroy_window(old);
        }
        let or = x.is_override_redirect();
        let csd = !or && !framed(&x);
        let id = x.window_id();
        let maybe_menu = menus::maybe_menu(&x);
        let property = x.startup_id();
        let pid = client_pid(&x);
        let pidfd = pid.and_then(|p| crate::hang::process_pidfd(p).ok());
        // Menus and tooltips show no program's name or icon.
        let sandbox = (pid.zip(pidfd.as_ref()).filter(|_| !or)).and_then(|(p, fd)| {
            crate::sandbox::x11_sandbox_app(fd.as_fd(), p, &self.xwayland.proc)
        });
        let w = self.add_window(Kind::X11(Box::new(x)), wl);
        if let Some(win) = self.win_mut(w) {
            win.override_redirect = or;
            win.csd = csd;
            win.x11_pid = pid;
            win.x11_pidfd = pidfd;
            win.sandbox_app = sandbox;
        }
        let kept = self.xwayland.startups.iter().position(|(x, _)| *x == id);
        let startup = kept.map(|i| self.xwayland.startups.swap_remove(i).1);
        if let Some(startup) = startup.or(property) {
            self.x11_startup(w, startup);
        }
        self.note_shadow(w);
        self.xwayland.send(helper::Req::Opened(id));
        if maybe_menu {
            self.xwayland.send(helper::Req::Grabbed(vec![id], false));
        }
        // The class and title are known now and the surface has no buffer yet: the first one has
        // the size the rules or the app's memory give it.
        if !or {
            self.configure_initial(w);
        }
        // Spelunky maps its form first, which has the button only with this owner.
        if self.win(w).is_some_and(crate::window::Window::no_size) {
            self.redraw_taskbars();
        }
        // The tie can come after the surface already has its buffer.
        self.handle_commit(w);
    }
}

/// The host pid of the X client that created `x`, as Xwayland recorded it at the connection
/// (X-Resource `LOCAL_CLIENT_PID`).
fn client_pid(x: &X11Surface) -> Option<i32> {
    match x.get_client_pid() {
        Ok(pid) => i32::try_from(pid).ok().filter(|&p| p > 0),
        Err(e) => {
            log::info!("x11 window {:#x}: no X-Resource pid: {e}", x.window_id());
            None
        }
    }
}

/// The shadow `x`'s client draws inside its window (`_GTK_FRAME_EXTENTS`).
fn shadow(x: &X11Surface) -> crate::raster::Insets {
    let e = x.frame_extents();
    crate::raster::Insets::new(e.left, e.top, e.right, e.bottom)
}

/// What an X11 window shows placement before it maps.
struct Premap {
    places_itself: bool,
    owned: bool,
    modal: bool,
    app: String,
    title: String,
    limits: SizeLimits,
    decorated: bool,
    size: (i32, i32),
    own_place: bool,
    user_size: Option<(i32, i32)>,
    shadow: crate::raster::Insets,
}

impl Premap {
    /// `owned` is [`State::owner`]'s answer for `x`.
    fn of(x: &X11Surface, owned: bool, user_size: Option<(i32, i32)>) -> Premap {
        let min = x.min_size().unwrap_or_default();
        let max = x.max_size().unwrap_or_default();
        Premap {
            places_itself: x.is_override_redirect() || managed_kind(x) != Managed::Normal,
            owned,
            modal: x.is_modal(),
            app: crate::window::x11_app(x),
            title: x.title(),
            limits: client_limits((min.w, min.h, max.w, max.h)),
            decorated: framed(x),
            size: (x.geometry().size.w, x.geometry().size.h),
            own_place: own_place(x),
            user_size,
            shadow: if framed(x) { Default::default() } else { shadow(x) },
        }
    }

    /// `placeable` is `Window::placeable` for a window that is not mapped yet, but for its
    /// `no_size`.
    fn subject(&self) -> Subject {
        Subject {
            app: self.app.clone(),
            key: self.app.clone(),
            title: self.title.clone(),
            placeable: !self.places_itself && !self.owned && !self.modal && !self.app.is_empty(),
            fixed: !self.limits.resizable(),
            chrome: self.chrome(),
            size: Some(self.size),
            own_place: self.own_place,
            user_size: self.user_size,
            beside: false,
            shadow: self.shadow,
        }
    }

    fn chrome(&self) -> Chrome {
        chrome_for(false, self.limits.resizable(), self.decorated, DialogTag::None)
    }

    /// The client size `want` gives this window in work area `area`, as `configure_initial` sends
    /// it once mapped. A normal frame shows inside `area` with its shadow outside; maximized, the
    /// client draws no shadow.
    fn size(&self, m: &Metrics, want: &Want, screen: Rect, area: Rect) -> Option<(i32, i32)> {
        let maximizable = self.chrome().buttons.has(reprisekit::frame::CaptionButton::Maximize);
        let area = match want.state {
            Some(crate::windowrules::WindowState::Maximized) if maximizable => area,
            _ => area.outset(self.shadow),
        };
        first_configure_size(m, want, self.limits, screen, area, self.chrome())
    }
}

impl State {
    /// Keeps the shadow X11 `w`'s client draws in a frame of its own. The frames kept for a later
    /// restore grow by what it grew, and a snapped window fills its zone again.
    pub(crate) fn note_shadow(&mut self, w: WindowId) {
        let held = self.interaction.acts_on(w);
        let Some(win) = self.win_mut(w).filter(|x| x.csd) else {
            return;
        };
        let Some(new) = win.x11().map(shadow) else {
            return;
        };
        let old = win.client_shadow;
        if new == crate::raster::Insets::ZERO || new == old {
            return;
        }
        win.client_shadow = new;
        let grown = crate::raster::Insets::new(
            new.left - old.left,
            new.top - old.top,
            new.right - old.right,
            new.bottom - old.bottom,
        );
        let grow = |r: Rect| r.outset(grown);
        win.snapped = win.snapped.map(grow);
        if win.maximized || win.fullscreen {
            win.saved = win.saved.map(grow);
            win.saved_fullscreen = win.saved_fullscreen.map(grow);
            return;
        }
        if win.snapped.is_some() {
            self.refill_zone(w);
            return;
        }
        if !std::mem::take(&mut win.bare_restore) {
            return;
        }
        // The rect the restore asked for, which the client may not have drawn yet; drawing its own
        // frame, its X window is its frame.
        let Some(asked) = win.x11().map(|x| x.last_configure()) else {
            return;
        };
        let r = grow(Rect::new(asked.loc.x, asked.loc.y, asked.size.w, asked.size.h));
        (win.x, win.y) = (r.x, r.y);
        self.redraw_changed(|s| {
            s.relayout(w);
            let sent = s.request_size_kept(w, r.width, r.height);
            // Replaces the way the restore left at the frame without its shadow; a drag holds it.
            if !held {
                s.way_at(w, Rect::new(r.x, r.y, sent.0, sent.1), sent);
            }
        });
    }

    /// The client size the window rules or the app's memory give X11 window `x`
    /// before it maps; `None` leaves the client's own size.
    fn x11_planned_size(&self, x: &X11Surface) -> Option<(i32, i32)> {
        let owned = self.owner_from(crate::window::x11_parent(x)).is_some();
        let p = Premap::of(x, owned, self.x11_user_size(x));
        let now = Instant::now();
        let restored = crate::session::restored_app_of(self, || client_pid(x), &p.app, now);
        let beside = self.opens_beside(&p.app, client_pid(x), None);
        let subject = Subject { beside, ..p.subject() };
        let want = self.plan_for(&subject, None, Some(restored))?;
        let out = self.placement_output(Some(&want));
        p.size(
            &self.config.theme.metrics,
            &want,
            self.layout_box(out.as_ref()),
            self.usable_area(out.as_ref()),
        )
    }
}

/// The size an X11 window asking for `want` gets, in layout units at X11 client scale `scale`: each
/// side from 1 px to twice the layout's side (`layout`), but never under 4096 or over 16384 X
/// pixels. Xwayland allocates the whole window, so a client asking for 32767x32767 would otherwise
/// take gigabytes.
fn cap_x11_size(want: (i32, i32), layout: (i32, i32), scale: f64) -> (i32, i32) {
    let limit = |l: i32| {
        let px = (f64::from(l) * scale * 2.0).clamp(4096.0, 16384.0);
        ((px / scale) as i32).max(1)
    };
    (want.0.clamp(1, limit(layout.0)), want.1.clamp(1, limit(layout.1)))
}

impl XwmHandler for State {
    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.xwayland.wm.as_mut().expect("the window manager runs while it sends events")
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn new_override_redirect_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    /// Every managed window may map; `map_window` places it on its first buffer. A window created
    /// larger than `cap_x11_size` allows is shrunk first, before Xwayland allocates its picture,
    /// and one a rule or the app's memory sizes gets that size, so its first frame has it.
    fn map_window_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.xwayland.called.remove(&window.window_id());
        (self.xwayland.asked).entry(window.window_id()).or_insert_with(|| user_size(&window));
        let last = window.last_configure();
        let (area, scale) = (self.output_area().size, self.x11_scale());
        let cap = |size| cap_x11_size(size, (area.w, area.h), scale);
        let asked = (last.size.w, last.size.h);
        let (w, h) = cap(asked);
        if (w, h) != asked {
            let (id, (aw, ah)) = (window.window_id(), asked);
            log::info!("x11 window {id}: {aw}x{ah} capped to {w}x{h}");
        }
        let size = self.x11_planned_size(&window).map_or((w, h), cap);
        if size != asked {
            tell("configure", window.configure(Rectangle::new(last.loc, size.into())));
        }
        if let Err(e) = window.set_mapped(true) {
            log::warn!("x11 map: {e}");
        }
    }

    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    /// Xwayland drops the surface of an unmapped window and draws a new
    /// one when it maps again, so the window goes with it.
    fn unmapped_window(&mut self, _xwm: XwmId, window: X11Surface) {
        // A menu shown again under the same X window is owed a press again.
        self.xwayland.pressed.retain(|&p| p != window.window_id());
        self.xwayland.grabbing.retain(|&p| p != window.window_id());
        if let Some(w) = self.window_for_x11(&window) {
            self.destroy_window(w);
        }
    }

    fn destroyed_window(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(w) = self.window_for_x11(&window) {
            self.destroy_window(w);
        }
        self.unexport_x11(window.window_id());
        self.xwayland.asked.remove(&window.window_id());
        self.xwayland.called.remove(&window.window_id());
        (self.xwayland.startups).retain(|(x, _)| *x != window.window_id());
    }

    /// While a state or arrangement holds the window ([`State::layout_holds`]) it gets neither
    /// size nor place, else the place only by `x11_places`. Before the map the client gets what it
    /// asks for, within `cap_x11_size`. Smithay answers with a configure of the result either way.
    fn configure_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        let last = window.last_configure();
        let size = |v: Option<u32>, cur: i32| v.map_or(cur, |v| i32::try_from(v).unwrap_or(cur));
        let area = self.output_area();
        let (cw, ch) = cap_x11_size(
            (size(w, last.size.w), size(h, last.size.h)),
            (area.size.w, area.size.h),
            self.x11_scale(),
        );
        match self.mapped_x11(&window) {
            Some(id) if self.layout_holds(id) => {}
            Some(id) => {
                self.x11_places(id, x, y);
                // At once, as Xwayland works out the pointer from it, and in one configure with the
                // size, as a program takes the first for its answer.
                if (cw, ch) == (last.size.w, last.size.h) {
                    self.place_x11(id);
                } else {
                    self.x11_asks(id, (cw, ch));
                }
            }
            None => {
                let rect: Rectangle<i32, Logical> = Rectangle::new(
                    (x.unwrap_or(last.loc.x), y.unwrap_or(last.loc.y)).into(),
                    (cw, ch).into(),
                );
                tell("configure", window.configure(rect));
            }
        }
    }

    /// A menu or tooltip moves itself; follow it.
    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        geometry: Rectangle<i32, Logical>,
        _above: Option<X11Window>,
    ) {
        if !window.is_override_redirect() {
            return;
        }
        let Some(w) = self.mapped_x11(&window) else {
            return;
        };
        if let Some(win) = self.win_mut(w) {
            (win.x, win.y) = (geometry.loc.x, geometry.loc.y);
        }
        self.redraw_changed(|s| s.relayout(w));
    }

    fn property_notify(&mut self, _xwm: XwmId, window: X11Surface, property: WmWindowProperty) {
        let Some(w) = self.window_for_x11(&window) else {
            return;
        };
        match property {
            WmWindowProperty::Title | WmWindowProperty::Class => self.note_title(w),
            WmWindowProperty::MotifHints if !window.is_override_redirect() => {
                self.set_csd(w, !framed(&window));
            }
            WmWindowProperty::TransientFor => self.redraw_changed(|s| {
                s.on_parent_changed(w);
                s.redraw_taskbars();
            }),
            // New size hints can make a window fixed-size: its chrome follows.
            WmWindowProperty::NormalHints => {
                if self.win(w).is_some_and(|w| w.mapped) {
                    self.redraw_changed(|s| {
                        s.relayout(w);
                        s.fit_hinted(w);
                    });
                }
            }
            WmWindowProperty::Hints => self.x11_urgency(w, urgent(&window)),
            WmWindowProperty::StartupId => {
                if let Some(id) = window.startup_id() {
                    self.x11_startup(w, id);
                }
            }
            WmWindowProperty::FrameExtents => self.note_shadow(w),
            WmWindowProperty::Other(atom) => {
                self.xwayland.send(helper::Req::Property(window.window_id(), atom))
            }
            _ => {}
        }
    }

    fn shape_changed(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(w) = self.mapped_x11(&window)
            && let Some(surface) = window.wl_surface()
        {
            self.pointers.looked_at = None;
            crate::capture::window_committed(self, w, true, false);
            self.thumbs_commit(w);
            self.redraw_surface(&surface, None);
        }
    }

    fn demands_attention_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_demands_attention(&window, true);
    }

    fn undemands_attention_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_demands_attention(&window, false);
    }

    fn active_window_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        _timestamp: u32,
        _active: Option<X11Surface>,
    ) {
        self.x11_asks_to_be_active(&window);
        if let Some(w) = self.mapped_x11(&window) {
            self.x11_stays_behind(w);
        }
    }

    fn maximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_maximize(&window, true);
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_maximize(&window, false);
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_fullscreen(&window, true);
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_fullscreen(&window, false);
    }

    fn above_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_above(&window, true);
    }

    fn unabove_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_above(&window, false);
    }

    fn modal_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_modal(&window, true);
    }

    fn unmodal_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_modal(&window, false);
    }

    fn stick_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_stick(&window, true);
    }

    fn unstick_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_stick(&window, false);
    }

    fn skip_taskbar_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_skip_taskbar(&window, true);
    }

    fn unskip_taskbar_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_skip_taskbar(&window, false);
    }

    fn minimize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(w) = self.mapped_x11(&window) {
            self.set_minimized(w, true);
        } else if let Some(w) = self.window_for_x11(&window) {
            self.map_minimized(w);
        }
    }

    fn unminimize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(w) = self.mapped_x11(&window) {
            self.restore_on_request(w);
        }
    }

    fn space_assignment_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        asked: SpaceAssignment,
    ) {
        self.x11_desktop_request(&window, asked);
    }

    fn current_space_request(&mut self, _xwm: XwmId, index: u32, _timestamp: u32) {
        self.x11_current_desktop_request(index);
    }

    fn resize_request(&mut self, _xwm: XwmId, window: X11Surface, _button: u32, edge: ResizeEdge) {
        if let Some(w) = self.mapped_x11(&window)
            && self.x11_grab_allowed(w)
        {
            self.begin_resize(w, edges(edge));
        }
    }

    fn move_request(&mut self, _xwm: XwmId, window: X11Surface, _button: u32) {
        match self.mapped_x11(&window) {
            Some(w) if self.x11_grab_allowed(w) => self.begin_client_move(w),
            None if self.buttons_down > 0 => {
                self.xwayland.early_move = Some((window.window_id(), self.pointer_location()));
            }
            _ => {}
        }
    }

    fn allow_selection_access(
        &mut self,
        xwm: XwmId,
        selection: SelectionTarget,
        requestor: X11Window,
    ) -> bool {
        let allowed = self.bridge_verdict(xwm, bridge::Event::Read, selection)
            == bridge::Verdict::Allow
            && (!self.x11_sees_secret(selection) || self.x11_pasted_into(requestor));
        self.xwayland.refused[slot(selection)] |= !allowed;
        allowed
    }

    /// An X11 client reads a Wayland selection: a client's is asked of
    /// it, Reprise's own is written from its offers.
    fn send_selection(
        &mut self,
        _xwm: XwmId,
        selection: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        let copied = self.xwayland.selections[slot(selection)].as_deref().unwrap_or_default();
        if mime_type == BMP && lacks_bmp(selection, copied) {
            return self.x11_send_bmp(fd);
        }
        if let Some(bytes) = self.own_answer(selection, &mime_type) {
            write_detached(fd, bytes);
            return;
        }
        let read = match selection {
            SelectionTarget::Clipboard => {
                request_data_device_client_selection(&self.seat, mime_type, fd)
                    .map_err(|e| e.to_string())
            }
            SelectionTarget::Primary => request_primary_client_selection(&self.seat, mime_type, fd)
                .map_err(|e| e.to_string()),
        };
        if let Err(e) = read {
            log::debug!("X11 reads the {selection:?} selection: {e}");
        }
    }

    /// An X11 client took a selection, and may quit before it lists its targets: the copy before it
    /// is read no more, and the history neither keeps half of it nor gives it back.
    fn selection_owner_changed(&mut self, xwm: XwmId, selection: SelectionTarget) {
        self.xwayland.refused[slot(selection)] = false;
        self.xwayland.claims.gone(slot(selection));
        if selection == SelectionTarget::Clipboard && self.x11_copy(xwm, selection).is_some() {
            self.abandon_history_read();
            self.panels.history.live = None;
        }
    }

    /// An X11 client took a selection and listed its targets: Wayland clients get it as the
    /// bridge rules.
    fn new_selection(&mut self, xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        let copy = self.x11_copy(xwm, selection);
        let sandboxed = match self.bridge_verdict(xwm, bridge::Event::Targets, selection) {
            bridge::Verdict::Allow => self.clip_owner_sandboxed(),
            bridge::Verdict::Renew => copy.is_some_and(|(from, _)| from.marked),
            bridge::Verdict::Refuse | bridge::Verdict::Clear => {
                if copy.is_some() {
                    self.x11_copy_replaced(selection);
                }
                return;
            }
        };
        self.xwayland.selections[slot(selection)] = None;
        let (from, offered, census) =
            self.xwayland.claims.take(slot(selection), mime_types, sandboxed);
        self.x11_offer(selection, from, offered);
        if let (true, Some(c)) = (census, self.xwayland.census()) {
            let id = from.claim;
            c.ask(owner(selection), Asked::Claim { selection, id });
        }
    }

    fn cleared_selection(&mut self, xwm: XwmId, selection: SelectionTarget) {
        self.selection_gone(xwm, selection, SelectionGone::Cleared);
    }

    /// An X11 selection went away. A clipboard whose owner quit keeps the copy the history
    /// recorded of it, as a Wayland one does (`clip_keep_orphaned`); one the owner cleared empties.
    fn selection_gone(&mut self, xwm: XwmId, selection: SelectionTarget, reason: SelectionGone) {
        if self.bridge_verdict(xwm, bridge::Event::Cleared, selection) != bridge::Verdict::Clear {
            // Any X11 program may clear it, also one whose copy a Wayland one has replaced.
            if let Some(mimes) = self.xwayland.selections[slot(selection)].clone() {
                self.own_x11_selection(selection, Some(mimes));
            }
            return;
        }
        self.xwayland.claims.gone(slot(selection));
        let kept = selection == SelectionTarget::Clipboard
            && reason == SelectionGone::OwnerGone
            && (self.clip_live_entry()).is_some_and(|id| self.clip_offer_entry(id));
        if !kept {
            self.empty_seat_selection(selection);
        }
    }

    /// An X11 window answered its `_NET_WM_PING` (`hang`).
    fn ping_acked(&mut self, _xwm: XwmId, window: X11Surface, _timestamp: u32) {
        self.x11_pong(window.window_id());
    }

    /// The X server went away: its windows and the selections its programs held with it. The
    /// display waits for the next program from the loop's next turn (`restart`).
    fn disconnected(&mut self, xwm: XwmId) {
        log::info!("the X11 window manager lost Xwayland");
        self.xwayland.wm = None;
        self.selection_gone(xwm, SelectionTarget::Clipboard, SelectionGone::OwnerGone);
        self.cleared_selection(xwm, SelectionTarget::Primary);
        self.xwayland.claims.reset();
        self.xwayland.pressed.clear();
        self.xwayland.grabbing.clear();
        self.xwayland.closing.clear();
        crate::tray::drop_all_x11(self);
        self.xwayland.asked.clear();
        self.xwayland.called.clear();
        self.xwayland.startups.clear();
        // Dropping the source closes Xwayland's Wayland connection now, so no later request of
        // it runs a commit hook that asks for the window manager.
        if let Some(token) = self.xwayland.source.take() {
            self.handle.remove(token);
        }
        self.xwayland.helper = None;
        #[cfg(test)]
        {
            self.xwayland.listening = false;
        }
        self.xwayland.client = None;
        self.xwayland.pid = 0;
        self.xwayland.pidfd = None;
        let gone: Vec<WindowId> =
            self.windows.iter().filter(|w| w.x11().is_some()).map(|w| w.id).collect();
        for w in gone {
            self.destroy_window(w);
        }
        self.unexport_all_x11();
        self.handle.insert_idle(restart);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::harness::{LEFT, x11};
    use reprisekit::classic::frame::FrameGeometry;
    use std::io::Read as _;
    use std::os::fd::AsRawFd as _;
    use std::os::linux::net::SocketAddrExt;
    use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
    use x11rb::connection::Connection as _;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt as _};

    #[test]
    fn reprises_primary_selection_is_announced_to_x11_with_its_text() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.clip_offer_primary("picked");
        let told = &h.state.xwayland.selections[slot(SelectionTarget::Primary)];
        assert_eq!(told.as_deref(), Some(&crate::clipboard::TEXT_MIMES.map(String::from)[..]));
        let read = h.state.own_answer(SelectionTarget::Primary, "UTF8_STRING");
        assert_eq!(read.as_deref(), Some(&b"picked"[..]));
        assert_eq!(h.state.own_answer(SelectionTarget::Clipboard, "UTF8_STRING"), None);
    }

    #[test]
    fn the_bridge_sees_a_wayland_windows_flatpak_app_as_the_focus() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let pass = "org.example.Pass";
        let mut app = h.connect_in_flatpak(pass);
        h.map_toplevel(&mut app, pass, 300, 200);
        assert_eq!(h.state.bridge_focus(), bridge::Focus::Wayland(Some(pass.into())));
        assert!(h.state.clip_owner_sandboxed(), "its X11 side's copy counts as sandboxed");
        let mut host = h.connect();
        h.map_toplevel(&mut host, "foot", 300, 200);
        assert_eq!(h.state.bridge_focus(), bridge::Focus::Wayland(None));
        h.state.focus_desktop();
        assert_eq!(h.state.bridge_focus(), bridge::Focus::None);
    }

    #[test]
    fn an_x11_window_takes_its_sandboxs_app_and_a_menu_takes_none() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let snap = "snap.giraffe.giraffe-0b7a2c1e-5d3f-4a8b-9c6d-1e2f3a4b5c6d.scope";
        h.state.xwayland.proc = crate::sandbox::test_proc(snap, None);
        let app = |h: &crate::harness::Harness, w| h.state.win(w).unwrap().sandbox_app.clone();
        let w = h.map_x11(&x, "love", 300, 200);
        let shown = app(&h, w).map(|a| a.to_string());
        assert_eq!(shown.as_deref(), Some("giraffe_giraffe"));
        let menu = h.map_x11_override(&x, 80, 40, None);
        assert_eq!(app(&h, menu), None);
    }

    #[test]
    fn text_from_an_x11_window_of_any_sandbox_is_marked() {
        use crate::dnd::X11Mark;

        let snap = "snap.giraffe.giraffe-0b7a2c1e-5d3f-4a8b-9c6d-1e2f3a4b5c6d.scope";
        let own = std::process::id().to_string();
        let test_proc = crate::sandbox::test_proc;
        let unplaced = test_proc("app-foot.scope", None);
        std::fs::remove_dir(unplaced.join(&own).join("root")).unwrap();
        let fifo = test_proc("app-foot.scope", None);
        reprisebus::testbus::mkfifo(&fifo.join(&own).join("root/.flatpak-info"));
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let w = h.map_x11(&x, "love", 300, 200);
        h.state.focus_window(w);
        let info = "[Application]\nname=org.example.Racer\n";
        for (what, proc, sandboxed) in [
            ("a host program", test_proc("app-reprise-love-1.scope", None), false),
            ("a Flatpak", test_proc("app-foot.scope", Some(info)), true),
            ("a snap", test_proc(snap, None), true),
            ("in a pid namespace, its root unread", unplaced, true),
            ("a .flatpak-info that never answers", fifo, true),
        ] {
            h.state.xwayland.proc = proc;
            assert_eq!(h.state.clip_owner_sandboxed(), sandboxed, "{what}: a copy");
            let (mark, _) = h.state.x11_drag_mark(&["UTF8_STRING".into()]);
            let want = if sandboxed { X11Mark::Held } else { X11Mark::Cleared };
            assert_eq!(mark, want, "{what}: a drag");
        }
    }

    #[test]
    fn an_x11_drag_picture_lets_the_pointer_through_wherever_its_program_moves_it() {
        use crate::input::Hit;

        for kind in [Some("_NET_WM_WINDOW_TYPE_DND"), None] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let x = h.connect_x11();
            let source = h.map_x11(&x, "source", 300, 200);
            h.state.move_to(source, 600, 400);
            let picture = h.map_x11_override(&x, 80, 40, kind);
            let on_desktop = |h: &crate::harness::Harness| {
                let w = h.state.win(picture).unwrap();
                let middle = (f64::from(w.x + 40), f64::from(w.y + 20));
                matches!(h.state.scene_hit(middle.into()), Hit::Desktop { .. })
            };
            assert_eq!(on_desktop(&h), kind.is_some(), "{kind:?} before a drag");
            let (sx, sy) = h.centre(source);
            h.pointer_to(sx, sy);
            h.button(crate::harness::LEFT, true);
            x.drag_text(h.x11_id(source));
            h.x11_handled(&x, source, "dragging");
            h.pointer_to(sx + 20.0, sy);
            assert!(h.state.x11_drag_running());
            let to = ConfigureWindowAux::new().x(300).y(200);
            (x.conn().configure_window(h.x11_id(picture), &to)).expect("configure_window");
            x.conn().flush().expect("X flush");
            h.until("the picture moves", |s| {
                s.win(picture).is_some_and(|w| (w.x, w.y) == (300, 200))
            });
            assert!(on_desktop(&h), "{kind:?} moved by its drag");
        }
    }

    /// `x`'s program asks for the client of its window `xid` at `to`.
    fn asks_for_place(x: &crate::harness::x11::X11Client, xid: u32, to: (i32, i32)) {
        let to = ConfigureWindowAux::new().x(to.0).y(to.1);
        x.conn().configure_window(xid, &to).expect("configure_window");
        x.conn().flush().expect("X flush");
    }

    #[test]
    fn an_x11_window_follows_the_program_that_moves_it_by_its_own_title_bar() {
        use x11rb::protocol::xproto::*;

        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let w = h.map_x11_csd(&x, "test.player", (300, 200), [0; 4]);
        h.state.win_mut(w).unwrap().places_itself = false;
        let xid = h.x11_id(w);
        let heard = EventMask::BUTTON_PRESS | EventMask::BUTTON_MOTION;
        let heard = ChangeWindowAttributesAux::new().event_mask(heard);
        x.conn().change_window_attributes(xid, &heard).unwrap();
        x11::x_once(&mut h, &x, |c| x11::x_rect(c, x.root(), xid));
        let (px, py) = h.state.win(w).map(|w| (w.x + 40, w.y + 10)).unwrap();
        h.pointer_to(f64::from(px), f64::from(py));
        h.button(LEFT, true);
        let grab = x11::x_once(&mut h, &x, |c| {
            x11::await_x(c, |e| match e {
                Event::ButtonPress(e) => Some((i32::from(e.event_x), i32::from(e.event_y))),
                _ => None,
            })
        });
        // The second jump leaves the window behind, at a place it has only come to.
        for (px, py) in [(px + 20, py + 15), (px + 500, py + 400), (px + 480, py + 390)] {
            h.pointer_to(f64::from(px), f64::from(py));
            let root = x11::x_once(&mut h, &x, |c| {
                x11::await_x(c, |e| match e {
                    Event::MotionNotify(e) => Some((i32::from(e.root_x), i32::from(e.root_y))),
                    _ => None,
                })
            });
            assert_eq!(root, (px, py), "the pointer the program hears");
            asks_for_place(&x, xid, (root.0 - grab.0, root.1 - grab.1));
            let want = (px - 40, py - 10, 300, 200);
            let got = x11::x_answer(&mut h, &x, &want, |c| x11::x_rect(c, x.root(), xid));
            assert_eq!(got, want, "X's place for it");
            assert_eq!(h.state.win(w).map(|w| (w.x, w.y)), Some((want.0, want.1)));
        }
        let let_go = h.state.win(w).map(|w| (w.x, w.y));
        h.button(LEFT, false);
        asks_for_place(&x, xid, (100, 100));
        h.x11_handled(&x, w, "let go");
        assert_eq!(h.state.win(w).map(|w| (w.x, w.y)), let_go, "no button is down");
    }

    #[test]
    fn a_tab_pulled_out_of_an_x11_window_follows_the_pointer_in_a_window_of_its_own() {
        type Meanwhile = fn(&mut crate::harness::Harness, WindowId);
        let held: Meanwhile = |_, _| {};
        let let_go: Meanwhile = |h, _| h.button(LEFT, false);
        let pressed_again: Meanwhile = |h, from| {
            h.button(LEFT, false);
            let (x, y) = h.centre(from);
            h.pointer_to(x, y);
            h.button(LEFT, true);
        };
        let another_programs: Meanwhile = |h, from| {
            h.state.win_mut(from).unwrap().x11_pid = Some(i32::MAX - 862);
            h.state.unfocus();
        };
        for (what, meanwhile, follows) in [
            ("held", held, true),
            ("let go", let_go, false),
            ("pressed again", pressed_again, false),
            ("pressed in another program", another_programs, false),
        ] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let x = h.connect_x11();
            let from = h.map_x11_csd(&x, "test.editor", (300, 200), [0; 4]);
            let (px, py) = h.centre(from);
            h.pointer_to(px, py);
            h.button(LEFT, true);
            h.pointer_to(500.0, 400.0);
            let hints = x11rb::properties::WmSizeHints::new();
            let at = Some(((480, 390), &hints));
            let frameless: (&str, &[u32]) = ("_MOTIF_WM_HINTS", &[2, 0, 0, 0, 0]);
            let size = (300, 200);
            let xid = crate::harness::Harness::create_x11(
                &x,
                "test.editor",
                size,
                None,
                &[frameless],
                at,
            );
            x.ask(xid, "_NET_WM_MOVERESIZE", [500, 400, 8, 1, 1]);
            h.until("the request is heard", |s| s.xwayland.early_move.is_some());
            meanwhile(&mut h, from);
            h.pointer_to(510.0, 405.0);
            let w = h.show_x11(&x, xid);
            assert_eq!(h.state.focused, Some(w), "{what}: it has the keyboard");
            h.pointer_to(600.0, 450.0);
            let place = h.state.win(w).map(|w| (w.x, w.y));
            assert_eq!(place, Some(if follows { (580, 440) } else { (480, 390) }), "{what}");
        }
    }

    #[test]
    fn an_x11_window_stays_in_place_as_its_program_takes_off_its_frame_and_puts_it_back() {
        use x11rb::protocol::xproto::*;

        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let editor = h.map_x11(&x, "test.editor", 300, 200);
        let find = h.map_x11(&x, "test.find", 300, 200);
        h.state.move_to(editor, 20, 20);
        h.state.move_to(find, 500, 300);
        h.state.win_mut(find).unwrap().places_itself = false;
        h.x11_handled(&x, find, "placed");
        let xid = h.x11_id(find);
        let heard = ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY);
        x.conn().change_window_attributes(xid, &heard).unwrap();
        let mut rect = x11::x_once(&mut h, &x, |c| x11::x_rect(c, x.root(), xid));
        let frame = h.state.win(find).unwrap().frame_rect();
        // As Wine does with a box that is see-through while another window is active. Its own idea
        // of a frame's size is not Reprise's.
        for (round, active) in [editor, find, editor, find].into_iter().enumerate() {
            let (px, py) = h.centre(active);
            h.pointer_to(px, py);
            h.button(LEFT, true);
            let framed = active == find;
            h.set_x11_property(&x, find, "_MOTIF_WM_HINTS", &[2, 0, framed.into(), 0, 0]);
            let by = if framed { 1 } else { -1 };
            rect = (rect.0 + 4 * by, rect.1 + 30 * by, rect.2 - 8 * by, rect.3 - 34 * by);
            let to = ConfigureWindowAux::new().x(rect.0).y(rect.1);
            let to = to.width(rect.2 as u32).height(rect.3 as u32);
            x.conn().configure_window(xid, &to).unwrap();
            h.x11_handled(&x, find, &format!("round {round}"));
            let told = x11::x_once(&mut h, &x, |c| {
                // Its answer comes behind the events.
                x11::x_rect(c, x.root(), xid);
                let events = std::iter::from_fn(|| c.poll_for_event().unwrap());
                let told = events.filter_map(|e| match e {
                    Event::ConfigureNotify(e) if e.response_type & 0x80 != 0 => {
                        Some((e.x.into(), e.y.into(), e.width.into(), e.height.into()))
                    }
                    _ => None,
                });
                told.collect::<Vec<(i32, i32, i32, i32)>>()
            });
            assert!(!told.is_empty() && told.iter().all(|r| *r == rect), "{rect:?}: {told:?}");
            h.button(LEFT, false);
            h.x11_settle(find);
        }
        assert_eq!(h.state.win(find).unwrap().frame_rect(), frame);
    }

    #[test]
    fn a_program_places_the_x11_window_it_opens_unless_something_else_has() {
        use crate::harness::{Harness, x11::X11Client};

        const RULE: &str = "[[window_rules]]\napp_id = \"test.centred\"\nposition = [200, 100]\n";
        const SCREEN: &str = "[[window_rules]]\napp_id = \"test.centred\"\noutput = \"TEST-1\"\n";
        type Before = fn(&mut Harness, &X11Client, WindowId) -> WindowId;
        let nothing: Before = |_, _, w| w;
        let late: Before = |h, _, w| {
            h.state.win_mut(w).unwrap().mapped_at = Instant::now().checked_sub(OWN_PLACE);
            w
        };
        let again: Before = |h, x, w| {
            let xid = h.hide_x11(x, w);
            h.show_x11(x, xid)
        };
        fn held(h: &mut Harness, _: &X11Client, w: WindowId) -> WindowId {
            let (x, y) = h.state.win(w).map(|w| (w.x + 60, w.y + 10)).unwrap();
            h.pointer_to(x.into(), y.into());
            h.button(LEFT, true);
            h.pointer_to(f64::from(x) + 30.0, f64::from(y) + 30.0);
            w
        }
        let dropped: Before = |h, x, w| {
            held(h, x, w);
            h.button(LEFT, false);
            w
        };
        let tabbed: Before = |h, x, w| {
            let other = h.map_x11(x, "test.other", 300, 200);
            h.state.join_tabs(w, other, 1, false);
            w
        };
        let maximized: Before = |h, _, w| {
            h.state.set_maximized(w, true);
            w
        };
        // How much of the frame stays in the work area.
        #[derive(PartialEq)]
        enum Moves {
            No,
            Whole,
            Grip,
        }
        use Moves::{Grip, No, Whole};
        let middle = (400, 300);
        for (what, config, before, asked, moves) in [
            ("as it opens", "", nothing, middle, Whole),
            ("over the screen's corner", "", nothing, (860, 650), Whole),
            ("off every screen", "", nothing, (5000, 5000), Grip),
            ("a second later", "", late, middle, No),
            ("where a rule put it", RULE, nothing, middle, No),
            ("on the screen a rule names", SCREEN, nothing, middle, No),
            ("where window memory put it", "", again, middle, No),
            ("under the person's hand", "", held, middle, No),
            ("where the person let it go", "", dropped, middle, No),
            ("in another window's tabs", "", tabbed, middle, No),
            ("maximized", "", maximized, middle, No),
        ] {
            let mut h = Harness::with_toml(config);
            h.output("TEST-1", 1024, 768);
            let x = h.connect_x11();
            let w = h.map_x11(&x, "test.centred", 300, 200);
            // However long a busy machine takes.
            h.state.win_mut(w).unwrap().mapped_at = Some(Instant::now() + OWN_PLACE * 60);
            let w = before(&mut h, &x, w);
            let was = h.state.win(w).unwrap().client_origin();
            for to in [(20, 60), asked] {
                asks_for_place(&x, h.x11_id(w), to);
            }
            h.x11_handled(&x, w, "asked");
            let (win, area) = (h.state.win(w).unwrap(), h.state.usable_area(None));
            let (frame, grip) = (win.frame_rect(), h.state.config.theme.metrics.caption_height);
            let (dx, dy) = (win.client_origin().0 - win.x, win.client_origin().1 - win.y);
            let kept = if moves == Whole { (frame.width, frame.height) } else { (grip, grip) };
            let held = (area.right() - kept.0 + dx, area.bottom() - kept.1 + dy);
            let want = (asked.0.min(held.0), asked.1.min(held.1));
            assert_eq!(
                win.client_origin(),
                if moves == No { was } else { want },
                "{what}: {frame:?}"
            );
        }
    }

    #[test]
    fn the_session_outlives_a_window_manager_cut_off_as_the_primary_output_changes() {
        use x11rb::protocol::randr::ConnectionExt as _;

        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        for toggles in 1..=20 {
            let x = h.connect_x11();
            let root = x.root();
            crate::harness::x11::x_once(&mut h, &x, |c| {
                let wm = x.wm_window();
                let screen = c.randr_get_screen_resources_current(root).unwrap();
                let output = screen.reply().unwrap().outputs[0];
                for i in 0..toggles * 2 + 1 {
                    let primary = if i % 2 == 0 { x11rb::NONE } else { output };
                    let set = c.randr_set_output_primary(root, primary).unwrap();
                    set.check().unwrap();
                }
                // The kill closes this connection's server too, so nothing is asked of it after.
                c.kill_client(wm).unwrap();
                c.flush().unwrap();
            });
            h.until("the window manager is cut off", |s| s.xwayland.wm_id().is_none());
        }
    }

    #[test]
    fn an_x_client_that_keeps_the_server_busy_costs_the_server_and_not_the_desktop() {
        use x11rb::protocol::sync::ConnectionExt as _;
        use x11rb::protocol::xproto::{CreateGCAux, Rectangle, WindowClass};

        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        h.map_x11(&x, "app", 300, 200);
        let guard = h.state.xwayland.guard.as_ref().expect("the guard");
        guard.limit.set(Duration::from_secs(1));
        let (display, cookie) = h.state.xwayland.display().expect("the display");
        let flood = std::thread::spawn(move || {
            let c = helper::connect(display, cookie).expect("a second client");
            let root = c.setup().roots[0].root;
            let (pixmap, gc) = (c.generate_id().unwrap(), c.generate_id().unwrap());
            c.create_pixmap(24, pixmap, root, 1000, 1000).unwrap();
            c.create_gc(gc, pixmap, &CreateGCAux::new()).unwrap();
            c.sync_initialize(3, 1).unwrap().reply().unwrap();
            // Its own priority: the server serves it before all others from here on.
            c.sync_set_priority(x11rb::NONE, 1000).unwrap();
            c.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                c.generate_id().unwrap(),
                root,
                0,
                0,
                10,
                10,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &Default::default(),
            )
            .unwrap();
            let whole = Rectangle { x: 0, y: 0, width: 1000, height: 1000 };
            while c.poly_fill_rectangle(pixmap, gc, &[whole; 100]).is_ok() {}
        });
        h.until("the server is ended", |s| s.xwayland.wm_id().is_none());
        let told = (tr!("misc-xwayland-ended-title"), tr!("misc-xwayland-ended-body"));
        h.until("a notice says so", |s| {
            crate::notifyview::last_own_text(s).as_ref() == Some(&told)
        });
        assert!(h.state.windows.iter().all(|w| w.x11().is_none()));
        flood.join().expect("the flood ends with its server");
        drop(x);

        let x = h.connect_x11();
        h.map_x11(&x, "next", 300, 200);
    }

    /// The rounds that the client of [`flood`] sends.
    const ROUNDS: i32 = 500;

    /// A second X client sends without a pause, at the end of each round a move of `window` to the
    /// round's number; how many rounds the server took.
    fn flood(h: &crate::harness::Harness, window: WindowId) -> std::sync::Arc<AtomicI32> {
        use x11rb::protocol::xproto::{AtomEnum, PropMode};
        use x11rb::wrapper::ConnectionExt as _;

        let (xid, sent) = (h.x11_id(window), std::sync::Arc::new(AtomicI32::new(0)));
        let (display, cookie) = h.state.xwayland.display().expect("the display");
        let told = sent.clone();
        std::thread::spawn(move || {
            let c = helper::connect(display, cookie).expect("a second client");
            for round in 1..=ROUNDS {
                for _ in 0..64 {
                    let (name, text) = (AtomEnum::WM_NAME, AtomEnum::STRING);
                    c.change_property8(PropMode::REPLACE, xid, name, text, b"a").unwrap();
                }
                c.configure_window(xid, &ConfigureWindowAux::new().x(round)).unwrap();
                c.get_input_focus().unwrap().reply().unwrap();
                told.store(round, Relaxed);
            }
        });
        sent
    }

    #[test]
    fn an_x_client_that_sends_without_a_pause_waits_for_the_desktop() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let menu = h.map_x11_override(&x, 120, 80, None);
        let sent = flood(&h, menu);
        h.until("it sends", |_| sent.load(Relaxed) > 0);
        // No turn from here on: how far the client gets is then up to the grab, not to the load.
        let mut stands = 0;
        while stands != sent.load(Relaxed) {
            stands = sent.load(Relaxed);
            std::thread::sleep(Duration::from_millis(300));
        }
        assert!(stands < ROUNDS, "it sent all while the desktop took nothing");
        h.until("all is taken", |s| s.win(menu).unwrap().x == ROUNDS);
    }

    #[test]
    fn the_x_focus_moves_at_once_while_another_client_sends_without_a_pause() {
        use crate::harness::x11::{await_x, x_once};
        use x11rb::protocol::xproto::{ChangeWindowAttributesAux, EventMask};

        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let menu = h.map_x11_override(&x, 120, 80, None);
        let names = ["first", "next", "asker", "last"];
        let windows @ [first, next, asker, last] = names.map(|n| h.map_x11(&x, n, 200, 100));
        let xids = windows.map(|w| h.x11_id(w));
        h.x11_only_asks_for_focus(&x, xids[2]);
        h.until("it only asks", |s| {
            let asker = s.win(asker).and_then(crate::window::Window::x11);
            asker.is_some_and(|x| x.input_model() == WmInputModel::GloballyActive)
        });
        h.state.focus_window(first);
        h.run_for(300);
        x_once(&mut h, &x, |c| {
            for xid in xids {
                let events = ChangeWindowAttributesAux::new().event_mask(EventMask::FOCUS_CHANGE);
                c.change_window_attributes(xid, &events).unwrap().check().unwrap();
            }
        });
        // Another program's, as the X focus may stay with any window of one program.
        h.state.win_mut(first).unwrap().x11_pid = Some(i32::MAX - 1710);
        let sent = flood(&h, menu);
        // Without a turn of the loop the window manager holds the server from the first full queue.
        let mut focus = |to, heard: &dyn Fn(&Event) -> bool| {
            h.state.focus_window(to);
            await_x(x.conn(), |e| heard(e).then_some(()));
        };
        let gets = |xid| move |e: &Event| matches!(e, Event::FocusIn(e) if e.event == xid);
        for _ in 0..20 {
            focus(next, &gets(xids[1]));
            focus(asker, &|e| matches!(e, Event::ClientMessage(e) if e.window == xids[2]));
            focus(first, &gets(xids[0]));
        }
        // The helper goes to look after `first`, and the server answers it once the loop turns.
        std::thread::sleep(Duration::from_millis(100));
        while x.conn().poll_for_event().unwrap().is_some() {}
        focus(last, &gets(xids[3]));
        h.until("all is taken", |_| sent.load(Relaxed) == ROUNDS);
        h.run_for(300);
        let later = x_once(&mut h, &x, |c| {
            let events = std::iter::from_fn(|| c.poll_for_event().expect("an event"));
            events.filter(|e| matches!(e, Event::FocusIn(_) | Event::FocusOut(_))).count()
        });
        assert_eq!(later, 0, "the look after `first` moves nothing");
    }

    /// An X client that asks for the clipboard's types only when its owner changes, as GTK 4 does.
    struct AsksOnOwner {
        window: u32,
        clipboard: u32,
    }

    impl AsksOnOwner {
        fn new(
            h: &mut crate::harness::Harness,
            x: &crate::harness::x11::X11Client,
            window: u32,
        ) -> AsksOnOwner {
            use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
            let clipboard = crate::harness::x11::x_once(h, x, |c| {
                c.xfixes_query_version(5, 0).unwrap().reply().unwrap();
                let clipboard = atom(c, b"CLIPBOARD");
                let changes = SelectionEventMask::SET_SELECTION_OWNER;
                (c.xfixes_select_selection_input(window, clipboard, changes).unwrap())
                    .check()
                    .unwrap();
                clipboard
            });
            AsksOnOwner { window, clipboard }
        }

        /// The names of the types it hears at the next owner change.
        fn next_types(
            &self,
            h: &mut crate::harness::Harness,
            x: &crate::harness::x11::X11Client,
        ) -> Vec<String> {
            crate::harness::x11::x_once(h, x, |c| {
                crate::harness::x11::await_x(c, |e| match e {
                    x11rb::protocol::Event::XfixesSelectionNotify(n) => Some(n.owner),
                    _ => None,
                });
                let atoms = self.read_hearing(c, "TARGETS").1.expect("the types");
                let named = |a: &[u8; 4]| {
                    let asked = c.get_atom_name(u32::from_ne_bytes(*a)).unwrap();
                    String::from_utf8(asked.reply().unwrap().name).unwrap()
                };
                atoms.as_chunks().0.iter().map(named).collect()
            })
        }

        /// [`AsksOnOwner::read_hearing`] while the loop turns.
        fn asks(
            &self,
            h: &mut crate::harness::Harness,
            x: &crate::harness::x11::X11Client,
            kind: &str,
        ) -> (bool, Option<Vec<u8>>) {
            crate::harness::x11::x_once(h, x, |c| self.read_hearing(c, kind))
        }

        /// What `kind` reads, and whether an owner change was heard before the answer.
        fn read_hearing(
            &self,
            c: &x11rb::rust_connection::RustConnection,
            kind: &str,
        ) -> (bool, Option<Vec<u8>>) {
            use x11rb::protocol::xproto::AtomEnum;
            let (target, into) = (atom(c, kind.as_bytes()), atom(c, b"READ"));
            c.convert_selection(self.window, self.clipboard, target, into, x11rb::CURRENT_TIME)
                .unwrap();
            c.flush().unwrap();
            let announced = std::cell::Cell::new(false);
            let property = crate::harness::x11::await_x(c, |e| match e {
                x11rb::protocol::Event::SelectionNotify(n) => Some(n.property),
                x11rb::protocol::Event::XfixesSelectionNotify(_) => {
                    announced.set(true);
                    None
                }
                _ => None,
            });
            let read = (property != x11rb::NONE).then(|| {
                let got = c.get_property(true, self.window, into, AtomEnum::ANY, 0, 1000);
                got.unwrap().reply().unwrap().value
            });
            (announced.get(), read)
        }
    }

    /// Files and a picture on the clipboard as Reprise offers them, one byte string for both.
    fn offer_files_and_picture(h: &mut crate::harness::Harness) {
        let list: std::sync::Arc<[u8]> = b"file:///tmp/a.png\r\n".as_slice().into();
        let offers = ["text/uri-list", "image/png"].map(|m| (m.to_string(), list.clone()));
        h.state.clip_offer_each(offers.to_vec(), reprisefs::dropdata::Mark::Host);
    }

    #[test]
    fn an_x11_program_hears_a_copys_types_at_once_and_of_the_copy_again_once_it_may_read_it() {
        let (mut h, x, (_files, wayland)) = typing_beside_x11();
        let app = h.map_x11(&x, "app", 300, 200);
        h.state.focus_window(wayland);
        let xid = h.x11_id(app);
        let gtk = AsksOnOwner::new(&mut h, &x, xid);
        for back in ["the focus", "the unlock"] {
            if back == "the unlock" {
                crate::lockview::lock(&mut h.state);
            }
            offer_files_and_picture(&mut h);
            let types = gtk.next_types(&mut h, &x);
            for kind in ["text/uri-list", "image/png"] {
                assert!(types.iter().any(|t| t == kind), "{back}: {types:?}");
            }
            assert_eq!(gtk.asks(&mut h, &x, "text/uri-list"), (false, None), "before {back}");
            match back {
                "the focus" => h.state.focus_window(app),
                _ => crate::lockview::unlock(&mut h.state),
            }
            let read = gtk.asks(&mut h, &x, "text/uri-list");
            assert_eq!(read, (true, Some(b"file:///tmp/a.png\r\n".to_vec())), "after {back}");
        }
    }

    /// Red beside a clear pixel, and what Wine reads of it.
    fn png_and_its_bmp() -> (Vec<u8>, Vec<u8>) {
        use reprisefs::stillfile::{Pixels, PngLevel, encode};
        let red_and_clear = Pixels::Rgba(&[255, 0, 0, 255, 0, 0, 0, 0]);
        let red_and_white = Pixels::Rgb(&[255, 0, 0, 255, 255, 255]);
        (
            encode(red_and_clear, 2, 1, &Still::Png(PngLevel::Fast)).unwrap(),
            encode(red_and_white, 2, 1, &Still::Bmp).unwrap(),
        )
    }

    #[test]
    fn an_x11_program_reads_a_copied_png_as_a_bmp_too() {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        use image::{ExtendedColorType, ImageEncoder as _};
        let (mut h, x, (mut files, wayland)) = typing_beside_x11();
        crate::fsjobs::setup(&mut h.state);
        let app = h.map_x11(&x, "app", 300, 200);
        let xid = h.x11_id(app);
        let gtk = AsksOnOwner::new(&mut h, &x, xid);
        let (png, made) = png_and_its_bmp();
        let side = 8200;
        let mut large = Vec::new();
        PngEncoder::new_with_quality(&mut large, CompressionType::Fast, FilterType::NoFilter)
            .write_image(&vec![0; (side * side) as usize], side, side, ExtendedColorType::L8)
            .unwrap();
        let (png, own) = (("image/png", &*png), (BMP, b"its own".as_slice()));
        let mut reads = |offers: &[(&str, &[u8])], by_client| {
            h.state.focus_window(wayland);
            if by_client {
                files.copy_each(offers);
                h.roundtrip(&mut files);
            } else {
                let offers = offers.iter().map(|(m, bytes)| (m.to_string(), (*bytes).into()));
                h.state.clip_offer_each(offers.collect(), reprisefs::dropdata::Mark::Host);
            }
            let types = gtk.next_types(&mut h, &x);
            assert_eq!(types.iter().filter(|t| *t == BMP).count(), 1, "{types:?}");
            assert_eq!(gtk.asks(&mut h, &x, BMP).1, None, "without the focus");
            h.state.focus_window(app);
            let read = std::thread::scope(|s| {
                let asking = s.spawn(|| gtk.read_hearing(x.conn(), BMP).1);
                h.until_heard(&mut files, "the answer", |_, _| asking.is_finished());
                asking.join().unwrap()
            });
            assert_eq!(h.state.xwayland.bmp.1.strong_count(), 0, "nothing is kept");
            read
        };
        for by_client in [true, false] {
            assert_eq!(reads(&[png], by_client).as_ref(), Some(&made), "client: {by_client}");
            assert_eq!(reads(&[png, own], by_client).unwrap(), own.1, "client: {by_client}");
            let large = [("image/png", &*large)];
            assert_eq!(reads(&large, by_client).unwrap(), b"", "client: {by_client}");
        }
    }

    #[test]
    fn x11_programs_that_ask_at_once_share_one_bmp_and_read_none_of_a_copy_since_replaced() {
        let (mut h, x, (mut files, wayland)) = typing_beside_x11();
        crate::fsjobs::setup(&mut h.state);
        let y = h.connect_x11();
        let mut app = wayland;
        let askers = [&x, &y].map(|c| {
            app = h.map_x11(c, "app", 300, 200);
            let xid = h.x11_id(app);
            (c, AsksOnOwner::new(&mut h, c, xid))
        });
        let (png, made) = png_and_its_bmp();
        for (replaced, want) in [(false, made), (true, Vec::new())] {
            h.state.focus_window(wayland);
            files.copy(&["image/png"], &png);
            h.roundtrip(&mut files);
            for (c, gtk) in &askers {
                gtk.next_types(&mut h, c);
            }
            h.state.focus_window(app);
            let read = std::thread::scope(|s| {
                let asking = (askers.each_ref())
                    .map(|(c, gtk)| s.spawn(|| gtk.read_hearing(c.conn(), BMP).1));
                h.until("both wait for one BMP", |s| {
                    s.xwayland.bmp.1.upgrade().is_some_and(|askers| lock(&askers).len() == 2)
                });
                if replaced {
                    h.state.clip_copy("newer");
                }
                let all = asking.each_ref();
                h.until_heard(&mut files, "the answers", |_, _| {
                    all.iter().all(|a| a.is_finished())
                });
                asking.map(|a| a.join().unwrap().unwrap_or_default())
            });
            assert_eq!(read, [want.clone(), want], "replaced: {replaced}");
        }
    }

    #[test]
    fn x11_programs_have_a_wayland_copy_again_once_one_of_them_lets_go_of_the_clipboard() {
        let (mut h, x, (_files, wayland)) = typing_beside_x11();
        let app = h.map_x11(&x, "app", 300, 200);
        let xid = h.x11_id(app);
        let gtk = AsksOnOwner::new(&mut h, &x, xid);
        let owns = |h: &mut crate::harness::Harness, window: u32| {
            crate::harness::x11::x_once(h, &x, |c| {
                let set = c.set_selection_owner(window, gtk.clipboard, x11rb::CURRENT_TIME);
                set.unwrap().check().unwrap();
            });
        };
        for took in [false, true] {
            h.state.focus_window(wayland);
            offer_files_and_picture(&mut h);
            h.x11_handled(&x, app, "copied");
            if took {
                owns(&mut h, xid);
            }
            owns(&mut h, x11rb::NONE);
            h.until("the copy is back", |_| owner_now(x.conn(), gtk.clipboard) != x11rb::NONE);
            h.state.focus_window(app);
            let read = gtk.asks(&mut h, &x, "text/uri-list").1;
            assert_eq!(read, Some(b"file:///tmp/a.png\r\n".to_vec()), "took it before: {took}");
        }
        for window in [x11rb::NONE, xid] {
            x.conn().set_selection_owner(window, gtk.clipboard, x11rb::CURRENT_TIME).unwrap();
        }
        h.x11_handled(&x, app, "taken");
        assert_eq!(owner_now(x.conn(), gtk.clipboard), xid, "let go of and taken at once");
    }

    #[test]
    fn a_recorded_x11_copy_outlives_its_window_unless_the_program_copies_with_a_new_one() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let app = h.map_x11(&x, "test.owner", 300, 200);
        h.state.focus_window(app);
        let (xid, clipboard) = (h.x11_id(app), atom(x.conn(), b"CLIPBOARD"));
        for next in [None, Some(xid)] {
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let owner = x11_owner(&mut h, b"first".to_vec(), done.clone());
            h.until("the copy is recorded", |s| {
                s.own_offers().is_none() && s.clip_live_entry().is_some()
            });
            x.conn().destroy_window(owner_now(x.conn(), clipboard)).unwrap();
            if let Some(next) = next {
                x.conn().set_selection_owner(next, clipboard, x11rb::CURRENT_TIME).unwrap();
            }
            h.x11_handled(&x, app, &format!("then {next:?}"));
            assert_eq!(h.state.own_offers().is_some(), next.is_none(), "{next:?} took it");
            let now = owner_now(x.conn(), clipboard);
            assert!(next.map_or(now != x11rb::NONE, |next| now == next), "{next:?}: {now}");
            done.store(true, std::sync::atomic::Ordering::Release);
            owner.join().expect("the X11 owner");
        }
    }

    #[test]
    fn a_recorded_x11_copy_wiped_as_its_program_quits_stays_gone() {
        for listed in [true, false] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let x = h.connect_x11();
            let app = h.map_x11(&x, "test.owner", 300, 200);
            h.state.focus_window(app);
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let owner = x11_owner(&mut h, b"first".to_vec(), done.clone());
            h.until("the copy is recorded", |s| s.clip_live_entry().is_some());
            // All in one turn of the loop, before the history looks at the empty copy.
            let xwm = h.state.xwayland.wm_id().expect("a window manager");
            let clipboard = SelectionTarget::Clipboard;
            if listed {
                XwmHandler::new_selection(&mut h.state, xwm, clipboard, Vec::new());
            } else {
                XwmHandler::selection_owner_changed(&mut h.state, xwm, clipboard);
            }
            h.state.selection_gone(xwm, clipboard, SelectionGone::OwnerGone);
            assert!(h.state.own_offers().is_none(), "listed {listed}");
            done.store(true, std::sync::atomic::Ordering::Release);
            owner.join().expect("the X11 owner");
        }
    }

    #[test]
    fn a_copy_gone_with_its_program_leaves_x11_programs_nothing_to_paste() {
        let config = crate::config::Config::parse("[clipboard]\nhistory = false\n").unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let clipboard = atom(x.conn(), b"CLIPBOARD");
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        c.copy(&[HELD_AS], b"copied");
        h.roundtrip(&mut c);
        h.until("X11 hears of the copy", |_| owner_now(x.conn(), clipboard) != x11rb::NONE);
        c.hang_up();
        h.until("X11 hears it is gone", |_| owner_now(x.conn(), clipboard) == x11rb::NONE);
        // Gone before the server's event about the copy is read.
        let types = Some(vec![HELD_AS.to_string()]);
        h.state.wayland_selection_to_x11(SelectionTarget::Clipboard, types);
        h.state.wayland_selection_to_x11(SelectionTarget::Clipboard, None);
        owner_of(x.conn(), clipboard);
        h.until("it is gone too", |_| owner_now(x.conn(), clipboard) == x11rb::NONE);
    }

    #[test]
    fn a_copied_password_reaches_only_the_x11_program_the_person_types_into() {
        let (mut h, x, (_files, wayland)) = typing_beside_x11();
        let app = h.map_x11(&x, "app", 300, 200);
        let xid = h.x11_id(app);
        let gtk = AsksOnOwner::new(&mut h, &x, xid);
        let hunter = || Some(b"hunter2".to_vec());
        for hint in [None, Some("x-kde-passwordManagerHint")] {
            h.state.focus_window(wayland);
            h.tap_key(crate::harness::keys::KEY_LEFTCTRL);
            let text = std::iter::once((HELD_AS, b"hunter2".as_slice()));
            let offers = (text.chain(hint.map(|m| (m, b"secret".as_slice()))))
                .map(|(m, bytes)| (m.to_string(), bytes.into()));
            (h.state).clip_offer_each(offers.collect(), reprisefs::dropdata::Mark::Host);
            gtk.next_types(&mut h, &x);
            assert_eq!(gtk.asks(&mut h, &x, "UTF8_STRING"), (false, None), "{hint:?}");
            h.state.focus_window(app);
            let before = match hint {
                None => (true, hunter()),
                Some(_) => (false, None),
            };
            assert_eq!(gtk.asks(&mut h, &x, "UTF8_STRING"), before, "{hint:?}");
            h.tap_key(crate::harness::keys::KEY_LEFTCTRL);
            assert_eq!(gtk.asks(&mut h, &x, "UTF8_STRING").1, hunter(), "{hint:?}: a key");
        }
        h.state.win_mut(app).unwrap().x11_pid = Some(i32::MAX - 861);
        assert_eq!(gtk.asks(&mut h, &x, "UTF8_STRING").1, None, "another program's window");
    }

    #[test]
    fn a_refused_read_takes_no_selection_from_the_x11_program_that_holds_it_since() {
        let (mut h, x, (_files, wayland)) = typing_beside_x11();
        let app = h.map_x11(&x, "app", 300, 200);
        h.state.focus_window(wayland);
        let xid = h.x11_id(app);
        let gtk = AsksOnOwner::new(&mut h, &x, xid);
        offer_files_and_picture(&mut h);
        gtk.next_types(&mut h, &x);
        assert_eq!(gtk.asks(&mut h, &x, "image/png").1, None);
        crate::harness::x11::x_once(&mut h, &x, |c| {
            c.set_selection_owner(xid, gtk.clipboard, x11rb::CURRENT_TIME)
                .unwrap()
                .check()
                .unwrap();
        });
        h.x11_handled(&x, app, "copied");
        h.state.focus_window(app);
        h.run_for(50);
        let owner = crate::harness::x11::x_once(&mut h, &x, |c| {
            let asked = c.get_selection_owner(gtk.clipboard).unwrap();
            asked.reply().unwrap().owner
        });
        assert_eq!(owner, xid, "its copy stays");
    }

    const TOKEN_PROPERTY: bool = false;
    const TOKEN_MESSAGE: bool = true;

    /// A desk with a Wayland program's window holding the keyboard, and an X11 program that no
    /// start of Reprise's leads to.
    pub(super) fn typing_beside_x11() -> (
        crate::harness::Harness,
        crate::harness::x11::X11Client,
        (crate::harness::TestClient, WindowId),
    ) {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        h.state.xwayland.proc = crate::sandbox::test_proc("app-reprise-tool-1.scope", None);
        let mut files = h.connect_as(i32::MAX - 100);
        let w = h.map_toplevel(&mut files, "test.files", 300, 200).id;
        assert_eq!(h.state.focused, Some(w));
        (h, x, (files, w))
    }

    #[test]
    fn an_x11_window_presents_its_startup_id_as_the_token_of_its_start() {
        for by_message in [TOKEN_PROPERTY, TOKEN_MESSAGE] {
            let (mut h, x, (_files, files)) = typing_beside_x11();
            let stranger = h.map_x11_started(&x, "tool", "no-token", by_message);
            assert_eq!(h.state.win(stranger).unwrap().x11_startup, None);
            assert_eq!(h.state.focused, Some(files), "an id Reprise never gave");
            assert!(h.state.win(stranger).unwrap().attention.is_some());

            let token = h.state.new_activation_token();
            let tool = h.map_x11_started(&x, "tool", &token, by_message);
            assert_eq!(h.state.focused, Some(tool), "by message: {by_message}");
            h.state.focus_window(files);
            h.map_x11_started(&x, "tool", &token, by_message);
            assert_eq!(h.state.focused, Some(files), "a token serves one window");

            let token = h.state.new_activation_token();
            h.state.turns.input_to(None);
            h.map_x11_started(&x, "tool", &token, by_message);
            assert_eq!(h.state.focused, Some(files), "the user turned since");
        }
    }

    #[test]
    fn a_startup_id_heard_after_its_window_mapped_brings_the_window_up() {
        let (mut h, x, (_files, files)) = typing_beside_x11();
        let tool = h.map_x11(&x, "tool", 300, 200);
        assert_eq!(h.state.focused, Some(files));
        let token = h.state.new_activation_token();
        h.x11_says_started(&x, tool, &token);
        h.until("the window comes up", |s| s.focused == Some(tool));
    }

    #[test]
    fn a_startup_id_heard_after_a_window_shown_unfocused_raises_it_and_leaves_the_launch() {
        // A process of its own: the recorded launches are shared.
        let mut program = std::process::Command::new("sleep").arg("60").spawn().expect("sleep");
        let pid = i32::try_from(program.id()).expect("a pid");
        for by_token in [true, false] {
            let (mut h, x, (files_client, files)) = typing_beside_x11();
            let proc = &h.state.xwayland.proc;
            let own = proc.join(std::process::id().to_string());
            std::os::unix::fs::symlink(own, proc.join(pid.to_string())).unwrap();
            let splash = h.map_x11_set(&x, "tool", (300, 200), ("_NET_WM_USER_TIME", &[0]));
            let win = h.state.win_mut(splash).unwrap();
            assert!(win.attention.is_some(), "it opened behind");
            win.x11_pid = Some(pid);
            win.x11_pidfd = Some(crate::hang::process_pidfd(pid).expect("a pidfd"));
            let turns = h.state.turns.count();
            let id = match by_token {
                true => h.state.new_activation_token(),
                false => {
                    let id = format!("start-of-{pid}");
                    crate::mapfocus::grant_on(i32::MAX - 706, turns, None, Some(id.clone()), None);
                    id
                }
            };
            h.x11_says_started(&x, splash, &id);
            h.until("the start is heard", |s| {
                s.win(splash).is_some_and(|w| w.x11_startup.is_some())
            });
            assert_eq!(h.state.focused, Some(files), "by token: {by_token}");
            let win = h.state.win(splash).unwrap();
            assert!(win.attention.is_none(), "by token: {by_token}");
            let rect = win.frame_rect();
            let middle = (rect.x + rect.width / 2, rect.y + rect.height / 2);
            let hit = (h.state).scene_hit((f64::from(middle.0), f64::from(middle.1)).into());
            assert!(
                matches!(hit, crate::input::Hit::Surface { window: Some(w), .. } if w == splash),
                "{hit:?}"
            );
            let left = crate::mapfocus::take_recorded_launch(&[pid], None, None, turns);
            assert!(left.is_some(), "for the next window; by token: {by_token}");
            drop(files_client);
            h.until("it has the keyboard", |s| s.focused == Some(splash));
        }
        program.kill().expect("kill");
        program.wait().expect("wait");
    }

    #[test]
    fn an_x11_window_of_a_sandboxed_or_unplaced_process_presents_no_startup_id() {
        let (mut h, x, (_files, files)) = typing_beside_x11();
        let snap = "snap.giraffe.giraffe-0b7a2c1e-5d3f-4a8b-9c6d-1e2f3a4b5c6d.scope";
        let info = "[Application]\nname=org.example.Racer\n";
        let unplaced = crate::sandbox::test_proc("app-foot.scope", None);
        std::fs::remove_dir(unplaced.join(std::process::id().to_string()).join("root")).unwrap();
        for (what, proc) in [
            ("a snap", crate::sandbox::test_proc(snap, None)),
            ("a Flatpak in another scope", crate::sandbox::test_proc("app-foot.scope", Some(info))),
            ("in a pid namespace, its root unread", unplaced),
        ] {
            h.state.xwayland.proc = proc;
            for by_message in [TOKEN_PROPERTY, TOKEN_MESSAGE] {
                let token = h.state.new_activation_token();
                let w = h.map_x11_started(&x, "love", &token, by_message);
                assert_eq!(h.state.focused, Some(files), "{what}");
                assert_eq!(h.state.win(w).unwrap().x11_startup, None, "{what}");

                let refused = std::mem::replace(
                    &mut h.state.xwayland.proc,
                    crate::sandbox::test_proc("app-foot.scope", None),
                );
                let another = h.state.new_activation_token();
                h.state.x11_startup(w, another);
                let win = h.state.win(w).unwrap();
                assert_eq!(win.x11_startup, None, "{what}: its process is placed once");
                h.state.xwayland.proc = refused;
            }
        }
    }

    #[test]
    fn a_start_a_closed_setup_window_took_goes_to_the_programs_own_window() {
        // Wine shows a setup window of its own before a program's first start in a session.
        let (mut h, x, (_files, files)) = typing_beside_x11();
        let turns = h.state.turns.count();
        let start = |h: &mut crate::harness::Harness, pid| {
            let token = h.state.new_activation_token();
            crate::mapfocus::grant_on(pid, turns, None, Some(token.clone()), None);
            token
        };
        // Pids no process has: the windows match by the token alone.
        let token = start(&mut h, 900_101);
        let setup = h.map_x11_started(&x, "wineboot.exe", &token, TOKEN_MESSAGE);
        assert_eq!(h.state.focused, Some(setup));
        h.hide_x11(&x, setup);
        h.state.focus_window(files);
        let program = h.map_x11_started(&x, "setup.exe", &token, TOKEN_MESSAGE);
        assert_eq!(h.state.focused, Some(program));

        h.state.focus_window(files);
        let token = start(&mut h, 900_102);
        let setup = h.map_x11_started(&x, "wineboot.exe", &token, TOKEN_MESSAGE);
        h.hide_x11(&x, setup);
        h.state.focus_window(files);
        h.state.turns.input_to(None);
        h.map_x11_started(&x, "setup.exe", &token, TOKEN_MESSAGE);
        assert_eq!(h.state.focused, Some(files), "the user turned since");
    }

    #[test]
    fn the_bridge_sees_the_lock_and_not_the_window_under_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let pass = "org.example.Pass";
        let mut app = h.connect_in_flatpak(pass);
        h.map_toplevel(&mut app, pass, 300, 200);
        crate::lockview::lock(&mut h.state);
        assert!(h.state.desktop_locked());
        assert_eq!(h.state.bridge_focus(), bridge::Focus::Locked);
    }

    #[test]
    fn giving_up_takes_display_out_of_the_user_manager() {
        let mut h = crate::harness::Harness::new();
        h.state.env.logind_session = Some("7".into());
        h.state.env.x11 = Some(crate::spawn::X11Env {
            display: ":1".into(),
            authority: "/run/user/1000/xauth_reprise-1".into(),
        });
        crate::spawn::user_manager_calls();
        give_up(&mut h.state, "test");
        assert_eq!(h.state.env.x11, None);
        let calls = crate::spawn::user_manager_calls();
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert!(!calls[0].iter().any(|a| a.starts_with("DISPLAY=")), "{calls:?}");
    }

    #[test]
    fn a_display_given_up_stays_held_and_refuses_programs() {
        use std::io::{ErrorKind, Read};
        use std::os::unix::net::{SocketAddr, UnixStream};
        let mut h = crate::harness::Harness::new();
        crate::harness::x11::make_socket_dir();
        start(&mut h.state);
        let (display, _) = h.state.xwayland.display().expect("a display");
        let path = format!("/tmp/.X11-unix/X{display}");
        let addr = SocketAddr::from_abstract_name(&path).unwrap();
        let mut waiting =
            [UnixStream::connect_addr(&addr).unwrap(), UnixStream::connect(&path).unwrap()];
        give_up(&mut h.state, "test");

        for stream in &mut waiting {
            stream.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
            let read = stream.read(&mut [0; 1]);
            assert!(
                matches!(read, Ok(0))
                    || read.as_ref().is_err_and(|e| {
                        !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
                    }),
                "a queued connection is closed, got {read:?}"
            );
        }
        assert_held(display);
        assert_eq!(
            UnixStream::connect_addr(&addr).unwrap_err().kind(),
            ErrorKind::ConnectionRefused
        );
        assert_eq!(UnixStream::connect(&path).unwrap_err().kind(), ErrorKind::ConnectionRefused);
    }

    #[test]
    fn a_display_stays_held_while_xwayland_runs_and_after_it_stops() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let _x = h.connect_x11();
        let (display, _) = h.state.xwayland.display().expect("a display");
        assert_held(display);

        stop(&mut h.state);
        h.until("the display waits for the next program", |s| {
            s.xwayland.source.is_none() && !s.xwayland.watches.is_empty()
        });
        assert_held(display);

        let _again = h.connect_x11();
        assert_eq!(h.state.xwayland.display().map(|d| d.0), Some(display));
        assert_held(display);
    }

    /// No other X server can take `display`: its lock file and abstract name are taken.
    fn assert_held(display: u32) {
        use std::io::ErrorKind;
        use std::os::unix::net::{SocketAddr, UnixListener};
        let addr = SocketAddr::from_abstract_name(format!("/tmp/.X11-unix/X{display}")).unwrap();
        assert_eq!(
            UnixListener::bind_addr(&addr).unwrap_err().kind(),
            ErrorKind::AddrInUse,
            "the abstract name stays bound"
        );
        let lock = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(format!("/tmp/.X{display}-lock"));
        assert_eq!(lock.unwrap_err().kind(), ErrorKind::AlreadyExists, "the lock file stays");
    }

    #[test]
    fn xwayland_refuses_a_program_without_the_cookie() {
        let mut h = crate::harness::Harness::new();
        h.connect_x11();
        let (display, cookie) = h.state.xwayland.display().expect("an X11 display");
        for (cookie, gets_in) in [([0; 16], false), (cookie, true)] {
            let asking = std::thread::spawn(move || connect(display, cookie).is_ok());
            assert_eq!(join_turning(&mut h, asking), gets_in, "the cookie {cookie:?}");
        }
    }

    fn xterm() -> Premap {
        Premap {
            places_itself: false,
            owned: false,
            modal: false,
            app: "XTerm".into(),
            title: "xterm".into(),
            limits: SizeLimits { min: (10, 17), max: (None, None) },
            decorated: true,
            size: (484, 316),
            own_place: false,
            user_size: None,
            shadow: Default::default(),
        }
    }

    #[test]
    fn an_x11_window_takes_its_rule_size_before_it_maps() {
        let m = Metrics::default();
        let screen = Rect::new(0, 0, 1920, 1080);
        let area = Rect::new(0, 0, 1920, 1050);
        let rules = [crate::windowrules::WindowRule {
            app_id: "XTerm".into(),
            size: Some((900, 560)),
            ..Default::default()
        }];
        let p = xterm();
        let want = crate::windowrules::want(&rules, &p.app, &p.title, Want::default());
        let chrome = chrome_for(false, true, true, DialogTag::None);
        let client =
            |w, h, maximized| FrameGeometry::client_size_for_total(&m, w, h, maximized, chrome);
        assert_eq!(
            p.size(&m, &want, screen, area),
            Some(client(900, 560, false)),
            "the client inside the rule's 900x560 frame"
        );

        let csd = Premap { decorated: false, ..xterm() };
        assert_eq!(
            csd.size(&m, &want, screen, area),
            Some((900, 560)),
            "a window drawing its own frame is the rule's size itself"
        );

        let maximized =
            Want { state: Some(crate::windowrules::WindowState::Maximized), ..Want::default() };
        assert_eq!(
            p.size(&m, &maximized, screen, area),
            Some(client(1920, 1050, true)),
            "a maximized rule fills the work area"
        );
    }

    #[test]
    fn an_x11_window_drawing_its_own_shadow_is_planned_with_it_outside_the_work_area_unless_maximized()
     {
        let m = Metrics::default();
        let screen = Rect::new(0, 0, 1920, 1080);
        let area = Rect::new(0, 0, 1920, 1050);
        let p = Premap {
            decorated: false,
            shadow: crate::raster::Insets::new(26, 23, 26, 29),
            ..xterm()
        };
        let client =
            |w, h, maximized| FrameGeometry::client_size_for_total(&m, w, h, maximized, p.chrome());
        let tall = Want { size: Some((1972, 1102)), ..Want::default() };
        assert_eq!(
            p.size(&m, &tall, screen, area),
            Some(client(1972, 1102, false)),
            "a frame filling the work area, its shadow outside it"
        );
        let maximized =
            Want { state: Some(crate::windowrules::WindowState::Maximized), ..Want::default() };
        assert_eq!(
            p.size(&m, &maximized, screen, area),
            Some(client(1920, 1050, true)),
            "the work area's 1920x1050, no shadow around it"
        );
        let fixed =
            Premap { limits: SizeLimits { min: (2000, 1200), max: (Some(2000), Some(1200)) }, ..p };
        assert_eq!(
            fixed.size(&m, &maximized, screen, area),
            Some((1972, 1102)),
            "with no Maximize, a frame as big as the work area, its shadow outside it"
        );
    }

    #[test]
    fn only_a_named_top_level_x11_window_is_planned_before_it_maps() {
        assert!(xterm().subject().placeable);
        for (p, why) in [
            (Premap { places_itself: true, ..xterm() }, "a menu keeps its place"),
            (Premap { owned: true, ..xterm() }, "a dialog opens over its owner"),
            (Premap { modal: true, ..xterm() }, "a modal dialog opens over its owner"),
            (Premap { app: String::new(), ..xterm() }, "an unnamed window matches no rule"),
        ] {
            assert!(!p.subject().placeable, "{why}");
        }
        let fixed = Premap {
            limits: SizeLimits { min: (300, 200), max: (Some(300), Some(200)) },
            ..xterm()
        };
        assert!(fixed.subject().fixed);
    }

    #[test]
    fn an_x11_window_is_capped_to_twice_the_layout() {
        let layout = (2560, 1600);
        assert_eq!(cap_x11_size((800, 600), layout, 1.0), (800, 600), "an ordinary size passes");
        assert_eq!(
            cap_x11_size((32767, 32767), layout, 1.0),
            (5120, 4096),
            "twice the layout, at least 4096"
        );
        assert_eq!(cap_x11_size((0, -5), layout, 1.0), (1, 1), "at least one pixel");
        assert_eq!(
            cap_x11_size((40000, 40000), (10000, 10000), 1.0),
            (16384, 16384),
            "never over 16384"
        );
        assert_eq!(cap_x11_size((5000, 5000), (1, 1), 1.0), (4096, 4096), "no outputs yet: 4096");
        assert_eq!(
            cap_x11_size((32767, 32767), layout, 2.0),
            (5120, 3200),
            "at scale 2 a layout pixel is two X pixels: the same cap in X pixels"
        );
        assert_eq!(
            cap_x11_size((40000, 40000), (10000, 10000), 2.0),
            (8192, 8192),
            "never over 16384 X pixels"
        );
    }

    #[test]
    fn a_server_that_dies_at_its_start_a_third_time_in_ten_minutes_is_left_down() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let crash = Some(Duration::from_secs(1));
        let mut early = Vec::new();
        assert!(restarts(crash, &mut early, at(0)), "a crash at startup");
        assert!(restarts(Some(RESTART_AFTER), &mut early, at(10)), "the limit");
        assert!(restarts(Some(Duration::from_secs(60)), &mut early, at(20)));
        assert_eq!(early.len(), 2, "a server that ran is no failed start");
        assert!(!restarts(None, &mut early, at(30)), "the third");
        let mut early = vec![at(0), at(1)];
        assert!(restarts(crash, &mut early, at(601)), "the first two ten minutes back");
        assert_eq!(early, [at(601)]);
    }

    #[test]
    fn a_window_without_border_or_title_draws_its_own_chrome() {
        // Motif hints: without a border or a title the client draws. ALL keeps ours, no hint only
        // on a normal window.
        const TITLE: MwmDecorationsHint = MwmDecorationsHint::TITLE;
        const BORDER: MwmDecorationsHint = MwmDecorationsHint::BORDER;
        for (kind, decorations, ours) in [
            (Managed::Normal, None, true),
            (Managed::Normal, Some(MwmDecorationsHint::ALL), true),
            (Managed::Normal, Some(BORDER | TITLE | MwmDecorationsHint::MENU), true),
            (Managed::Normal, Some(TITLE), false),
            (Managed::Normal, Some(BORDER), false),
            (Managed::Normal, Some(MwmDecorationsHint::empty()), false),
            (Managed::Splash, None, false),
            (Managed::Dock, None, false),
            (Managed::Dock, Some(BORDER | TITLE), true),
        ] {
            let hints = MwmHints { decorations, ..Default::default() };
            assert_eq!(decorated(&hints, kind), ours, "{kind:?} {decorations:?}");
        }
    }

    #[test]
    fn an_x11_windows_type_decides_its_frame_task_button_layer_and_keyboard() {
        type Layer = fn(&crate::compositor::Layers) -> reprisescene::TreeId;
        let windows: Layer = |l| l.windows;
        for (kind, state, framed, takes, layer) in [
            ("NORMAL", None, true, true, windows),
            ("UTILITY", None, true, true, windows),
            ("MENU", None, true, true, windows),
            ("SPLASH", None, false, true, windows),
            ("NOTIFICATION", None, false, false, windows),
            ("TOOLTIP", None, false, false, windows),
            ("DND", None, false, false, windows),
            ("COMBO", None, false, false, windows),
            ("DROPDOWN_MENU", None, false, false, windows),
            ("POPUP_MENU", None, false, false, windows),
            ("DOCK", None, false, false, |l| l.on_top),
            ("DOCK", Some("_NET_WM_STATE_BELOW"), false, false, windows),
            ("DESKTOP", None, false, false, |l| l.bottom),
        ] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let x = h.connect_x11();
            h.state.xwayland.proc = crate::sandbox::test_proc("app-reprise-tool-1.scope", None);
            let front = h.map_x11(&x, "editor", 400, 300);
            let typed = format!("_NET_WM_WINDOW_TYPE_{kind}");
            let state: Vec<&str> = state.into_iter().collect();
            let props = [("_NET_WM_WINDOW_TYPE", &[&*typed][..]), ("_NET_WM_STATE", &state)];
            let w = h.map_x11_atoms(&x, "editor", (200, 100), &props);
            let win = h.state.win(w).unwrap();
            assert_eq!(win.has_frame(), framed, "{kind}");
            assert_eq!(win.placeable(), framed, "{kind}: by a rule");
            assert_eq!(h.state.has_task_button(win), framed, "{kind}");
            assert_eq!(h.state.scene.parent(win.tree), Some(layer(&h.state.layers)), "{kind}");
            // Centred, or at the origin, where the program left it.
            let places = [("SPLASH", (1024 - 200) / 2), ("DOCK", 0), ("DESKTOP", 0)];
            let place = places.iter().find(|p| p.0 == kind).map_or(win.x, |p| p.1);
            assert_eq!(win.x, place, "{kind}");
            assert_eq!(h.state.focused, Some(if takes { w } else { front }), "{kind}");
            assert!(win.attention.is_none(), "{kind}");

            h.hide_x11(&x, front);
            assert_eq!(h.state.focused, takes.then_some(w), "{kind}: falls back to it");
            let xid = h.hide_x11(&x, w);
            x.set_property(xid, "_NET_WM_USER_TIME", &[0]);
            let alone = h.show_x11(&x, xid);
            crate::focus::tests::ask_active(&mut h, &x, xid);
            assert_eq!(h.state.focused, takes.then_some(alone), "{kind}: nothing in front");
            let (at_x, at_y) = h.state.win(alone).unwrap().client_origin();
            h.click(f64::from(at_x) + 5.0, f64::from(at_y) + 5.0);
            assert_eq!(h.state.focused, Some(alone), "{kind}: pressed");
        }
    }

    #[test]
    fn only_a_frameless_window_at_a_user_given_place_places_itself() {
        let motif = |d| MwmHints { decorations: Some(d), ..Default::default() };
        let at = |spec| WmSizeHints { position: Some((spec, 857, 368)), ..Default::default() };
        let none = MwmDecorationsHint::empty();
        let user = at(WmSizeHintsSpecification::UserSpecified);
        assert!(frameless_at_own_place(&motif(none), Some(&user)));
        assert!(!frameless_at_own_place(&motif(MwmDecorationsHint::ALL), Some(&user)), "framed");
        assert!(!frameless_at_own_place(&MwmHints::default(), Some(&user)), "no Motif hints");
        let program = at(WmSizeHintsSpecification::ProgramSpecified);
        assert!(!frameless_at_own_place(&motif(none), Some(&program)), "a toolkit's own default");
        assert!(!frameless_at_own_place(&motif(none), Some(&WmSizeHints::default())));
        assert!(!frameless_at_own_place(&motif(none), None));
    }

    #[test]
    fn menus_and_tooltips_never_take_the_focus() {
        for t in [
            WmWindowType::Menu,
            WmWindowType::PopupMenu,
            WmWindowType::DropdownMenu,
            WmWindowType::Tooltip,
            WmWindowType::Combo,
            WmWindowType::Notification,
        ] {
            let wants = override_redirect_wants_focus(Some(t), WmInputModel::Passive);
            assert!(!wants, "{t:?}");
        }
        for t in [None, Some(WmWindowType::Normal), Some(WmWindowType::Dialog)] {
            let wants = |input| override_redirect_wants_focus(t, input);
            assert!(wants(WmInputModel::Passive), "{t:?}");
            assert!(wants(WmInputModel::GloballyActive), "{t:?}");
            assert!(!wants(WmInputModel::None), "{t:?} refusing input");
        }
    }

    const HELD_AS: &str = "text/plain;charset=utf-8";

    /// An X11 client's read of a Wayland holder's clipboard, which the holder has not answered.
    struct WaitingRead {
        holder: crate::harness::TestClient,
        _x: crate::harness::x11::X11Client,
        asker: x11rb::rust_connection::RustConnection,
        /// The X window that owns CLIPBOARD for the window manager.
        owner: u32,
        /// How many reads the holder had heard before the X11 one.
        heard: usize,
    }

    /// An X11 client with the focus a second connection asks for the clipboard a Wayland client
    /// holds, as UTF8_STRING. None without Xwayland.
    fn x11_read_waits_on_a_wayland_holder(h: &mut crate::harness::Harness) -> WaitingRead {
        use x11rb::protocol::xproto::{CreateWindowAux, WindowClass};

        h.output("TEST-1", 1024, 768);
        let mut holder = h.connect();
        h.map_toplevel(&mut holder, "test.holder", 300, 200);
        holder.copy(&[HELD_AS], b"held");
        h.roundtrip(&mut holder);
        let x = h.connect_x11();
        let window = h.map_x11(&x, "test.asker", 300, 200);
        h.state.focus_window(window);
        assert_eq!(h.state.bridge_focus(), bridge::Focus::X11);
        for _ in 0..5 {
            h.roundtrip(&mut holder);
            h.wait_out(50);
        }
        let heard = holder.side.source_sends.len();

        let (display, cookie) = h.state.xwayland.display().expect("an X11 display");
        let asking = std::thread::spawn(move || {
            let conn =
                connect(display, cookie).map_err(|e| e.to_string()).expect("a second X connection");
            let (clipboard, utf8, property) = (
                atom(&conn, b"CLIPBOARD"),
                atom(&conn, b"UTF8_STRING"),
                atom(&conn, b"TEST_PASTE"),
            );
            let owner = owner_of(&conn, clipboard);
            let requestor = conn.generate_id().expect("an X id");
            conn.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                requestor,
                conn.setup().roots[0].root,
                0,
                0,
                10,
                10,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new(),
            )
            .expect("create_window");
            conn.convert_selection(requestor, clipboard, utf8, property, x11rb::CURRENT_TIME)
                .expect("convert_selection");
            sync(&conn);
            (conn, owner)
        });
        let (asker, owner) = join_turning(h, asking);
        // The window manager hears the request and asks the holder, which stays silent.
        h.wait_out(500);
        assert!(h.state.xwayland.wm.is_some(), "the window manager runs");
        WaitingRead { holder, _x: x, asker, owner, heard }
    }

    fn atom(conn: &x11rb::rust_connection::RustConnection, name: &[u8]) -> u32 {
        conn.intern_atom(false, name).expect("intern_atom").reply().expect("an atom").atom
    }

    fn owner_now(conn: &x11rb::rust_connection::RustConnection, selection: u32) -> u32 {
        conn.get_selection_owner(selection).unwrap().reply().expect("the owner").owner
    }

    /// The owner of `selection` once there is one.
    fn owner_of(conn: &x11rb::rust_connection::RustConnection, selection: u32) -> u32 {
        let owned = || owner_now(conn, selection) != x11rb::NONE;
        reprisebus::testbus::until("the selection gets an owner", owned);
        owner_now(conn, selection)
    }

    /// A round trip: every request sent before it reached the server.
    fn sync(conn: &x11rb::rust_connection::RustConnection) {
        conn.get_input_focus()
            .expect("a round trip")
            .reply()
            .expect("the server took the requests");
    }

    /// `thread`'s result, the loop turning while it runs.
    fn join_turning<T>(h: &mut crate::harness::Harness, thread: std::thread::JoinHandle<T>) -> T {
        h.until("the X11 client is done", |_| thread.is_finished());
        thread.join().expect("the X11 client")
    }

    /// The holder reads the request it was sent before the window manager went, answers it and
    /// closes the pipe, and the loop turns with the answer in it.
    fn holder_answers_late(h: &mut crate::harness::Harness, mut read: WaitingRead) {
        assert!(h.state.xwayland.wm.is_none(), "the window manager is gone");
        let c = &mut read.holder;
        if let Some(guard) = c.queue.prepare_read() {
            let _ = guard.read();
        }
        c.queue.dispatch_pending(&mut c.side).expect("client dispatch");
        assert_eq!(
            c.side.source_sends[read.heard..],
            [HELD_AS.to_string()],
            "the holder was asked for the X11 read"
        );
        h.wait_out(300);
    }

    #[test]
    fn a_clipboard_pipe_closed_after_the_x_server_left_does_not_panic() {
        let mut h = crate::harness::Harness::new();
        let read = x11_read_waits_on_a_wayland_holder(&mut h);
        stop(&mut h.state);
        h.until("the window manager hears the server go", |s| s.xwayland.wm.is_none());
        holder_answers_late(&mut h, read);
    }

    #[test]
    fn a_clipboard_pipe_closed_after_the_window_manager_was_killed_does_not_panic() {
        let mut h = crate::harness::Harness::new();
        let read = x11_read_waits_on_a_wayland_holder(&mut h);
        read.asker.kill_client(read.owner).expect("kill_client");
        read.asker.flush().expect("X flush");
        h.until("the window manager hears its connection close", |s| s.xwayland.wm.is_none());
        holder_answers_late(&mut h, read);
    }

    #[test]
    fn an_x11_client_reads_a_large_wayland_copy_in_chunks_on_an_input_only_window() {
        // GTK's selection window is InputOnly; each chunk comes as it deletes the property.
        use x11rb::protocol::xproto::{
            AtomEnum, CreateWindowAux, EventMask, Property, WindowClass,
        };

        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut holder = h.connect();
        h.map_toplevel(&mut holder, "test.holder", 300, 200);
        let copied: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        holder.copy(&["image/png"], &copied);
        h.roundtrip(&mut holder);
        let x = h.connect_x11();
        let window = h.map_x11(&x, "test.paint", 300, 200);
        h.state.focus_window(window);

        let (display, cookie) = h.state.xwayland.display().expect("an X11 display");
        let reading = std::thread::spawn(move || {
            let conn =
                connect(display, cookie).map_err(|e| e.to_string()).expect("a reader X connection");
            let (clipboard, png, property, incr) = (
                atom(&conn, b"CLIPBOARD"),
                atom(&conn, b"image/png"),
                atom(&conn, b"TEST_PASTE"),
                atom(&conn, b"INCR"),
            );
            owner_of(&conn, clipboard);
            let requestor = conn.generate_id().expect("an X id");
            let aux = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
            conn.create_window(
                0,
                requestor,
                conn.setup().roots[0].root,
                -100,
                -100,
                10,
                10,
                0,
                WindowClass::INPUT_ONLY,
                x11rb::COPY_FROM_PARENT,
                &aux,
            )
            .expect("create_window");
            conn.convert_selection(requestor, clipboard, png, property, x11rb::CURRENT_TIME)
                .expect("convert_selection");
            conn.flush().expect("X flush");
            let take = || {
                let reply = conn
                    .get_property(true, requestor, property, AtomEnum::ANY, 0, u32::MAX / 4)
                    .expect("get_property")
                    .reply()
                    .expect("the property");
                conn.flush().expect("X flush");
                reply
            };
            loop {
                match conn.wait_for_event().expect("an X event") {
                    Event::SelectionNotify(n) => {
                        assert_eq!(n.property, property, "the read is answered");
                        break;
                    }
                    _ => continue,
                }
            }
            let first = take();
            assert_eq!(first.type_, incr, "a copy this big comes in chunks");
            let (mut got, mut chunks) = (Vec::new(), 0);
            loop {
                match conn.wait_for_event().expect("an X event") {
                    Event::PropertyNotify(n)
                        if n.atom == property && n.state == Property::NEW_VALUE =>
                    {
                        let chunk = take();
                        if chunk.value.is_empty() {
                            assert!(chunks > 1, "the copy came in {chunks} chunks, not several");
                            return got;
                        }
                        got.extend_from_slice(&chunk.value);
                        chunks += 1;
                    }
                    _ => continue,
                }
            }
        });
        h.until_heard(&mut holder, "every chunk comes", |_, _| reading.is_finished());
        let got = reading.join().expect("the X11 reader");
        assert!(got == copied, "the {} bytes read are the copy", got.len());
    }

    /// A copy larger than this goes out in chunks, and `SENT_WHOLE` is set on the root window once
    /// the empty last one is deleted.
    const IN_CHUNKS: usize = 2 << 20;
    const SENT_WHOLE: &str = "SENT_WHOLE";

    /// An X11 client that owns the clipboard and answers every read of UTF8_STRING with `bytes`,
    /// until `done`.
    fn x11_owner(
        h: &mut crate::harness::Harness,
        bytes: Vec<u8>,
        done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> std::thread::JoinHandle<()> {
        x11_owner_silent_on(h, None, bytes, done)
    }

    /// [`x11_owner`] that also offers the type named `silent` and never answers a read of it.
    fn x11_owner_silent_on(
        h: &mut crate::harness::Harness,
        silent: Option<&'static [u8]>,
        bytes: Vec<u8>,
        done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> std::thread::JoinHandle<()> {
        use x11rb::connection::RequestConnection as _;
        use x11rb::protocol::xproto::{
            AtomEnum, ChangeWindowAttributesAux, CreateWindowAux, EventMask, PropMode, Property,
            SelectionNotifyEvent, WindowClass,
        };
        use x11rb::wrapper::ConnectionExt as _;

        let (display, cookie) = h.state.xwayland.display().expect("an X11 display");
        let (taken, owner_took) = std::sync::mpsc::channel();
        let owner = std::thread::spawn(move || {
            let conn =
                connect(display, cookie).map_err(|e| e.to_string()).expect("an owner X connection");
            conn.prefetch_maximum_request_bytes();
            assert!(
                conn.maximum_request_bytes() > bytes.len().min(IN_CHUNKS) + 64,
                "the server takes the selection in one request"
            );
            let (clipboard, utf8, targets) =
                (atom(&conn, b"CLIPBOARD"), atom(&conn, b"UTF8_STRING"), atom(&conn, b"TARGETS"));
            let (incr, whole) = (atom(&conn, b"INCR"), atom(&conn, SENT_WHOLE.as_bytes()));
            let mut unsent = std::collections::HashMap::new();
            let silent = silent.map(|name| atom(&conn, name));
            let root = conn.setup().roots[0].root;
            let window = conn.generate_id().expect("an X id");
            conn.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                10,
                10,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )
            .expect("create_window");
            conn.set_selection_owner(window, clipboard, x11rb::CURRENT_TIME)
                .expect("set_selection_owner");
            sync(&conn);
            taken.send(()).expect("the test waits");
            while !done.load(std::sync::atomic::Ordering::Acquire) {
                let Ok(event) = conn.poll_for_event() else {
                    return;
                };
                if let Some(Event::PropertyNotify(p)) = &event
                    && p.state == Property::DELETE
                    && let Some(chunks) = unsent.get_mut(&p.window)
                {
                    let _ = match Iterator::next(chunks) {
                        Some(c) => {
                            conn.change_property8(PropMode::REPLACE, p.window, p.atom, utf8, c)
                        }
                        None => conn.change_property32(
                            PropMode::REPLACE,
                            root,
                            whole,
                            AtomEnum::CARDINAL,
                            &[1],
                        ),
                    };
                    let _ = conn.flush();
                    continue;
                }
                let Some(Event::SelectionRequest(r)) = event else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                if silent == Some(r.target) {
                    continue;
                }
                let answered = if r.target == targets {
                    let mut offered = vec![targets, utf8];
                    offered.extend(silent.filter(|s| !offered.contains(s)));
                    conn.change_property32(
                        PropMode::REPLACE,
                        r.requestor,
                        r.property,
                        AtomEnum::ATOM,
                        &offered,
                    )
                    .is_ok()
                } else if r.target == utf8 && bytes.len() > IN_CHUNKS {
                    let deletes =
                        ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
                    let _ = conn.change_window_attributes(r.requestor, &deletes);
                    let end = std::iter::once(&[][..]);
                    unsent.insert(r.requestor, bytes.chunks(64 << 10).chain(end));
                    conn.change_property32(PropMode::REPLACE, r.requestor, r.property, incr, &[0])
                        .is_ok()
                } else if r.target == utf8 {
                    conn.change_property8(PropMode::REPLACE, r.requestor, r.property, utf8, &bytes)
                        .is_ok()
                } else {
                    false
                };
                let notify = SelectionNotifyEvent {
                    response_type: x11rb::protocol::xproto::SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: r.time,
                    requestor: r.requestor,
                    selection: r.selection,
                    target: r.target,
                    property: if answered { r.property } else { x11rb::NONE },
                };
                let _ = conn.send_event(false, r.requestor, EventMask::NO_EVENT, notify);
                let _ = conn.flush();
            }
        });
        h.until("the X11 owner takes the clipboard", |_| owner_took.try_recv().is_ok());
        owner
    }

    #[test]
    fn a_kept_offer_of_an_x11_copy_reads_nothing_of_a_later_one() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let window = h.map_x11(&x, "test.owner", 300, 200);
        h.state.focus_window(window);
        let claim = |s: &State| match s.holder(SelectionTarget::Clipboard) {
            Some(Owner::X11(_, from, _)) => Some(from.claim),
            _ => None,
        };
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let first = x11_owner(&mut h, b"first".to_vec(), done.clone());
        h.until("the first copy is on the seat", |s| claim(s).is_some());
        let offered = claim(&h.state);

        let mut app = h.connect_in_flatpak("org.example.App");
        app.data_device();
        h.map_toplevel(&mut app, "org.example.App", 300, 200);
        h.roundtrip(&mut app);
        let kept = app.side.selection.clone().expect("the focused app's offer");
        assert_eq!(h.paste(&mut app, HELD_AS), b"first");

        h.state.focus_window(window);
        h.roundtrip(&mut app);
        let second = x11_owner(&mut h, b"second".to_vec(), done.clone());
        h.until("the second copy is on the seat", |s| claim(s).is_some_and(|c| Some(c) != offered));
        h.roundtrip(&mut app);
        assert_eq!(app.side.selection, Some(kept));
        assert_eq!(h.paste(&mut app, HELD_AS), b"");

        done.store(true, std::sync::atomic::Ordering::Release);
        first.join().expect("the first X11 owner");
        second.join().expect("the second X11 owner");
    }

    #[test]
    fn an_offer_of_an_x11_copy_reads_nothing_once_another_owner_took_the_clipboard() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let window = h.map_x11(&x, "test.owner", 300, 200);
        h.state.focus_window(window);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let files = Some(reprisefs::dropdata::URI_LIST.as_bytes());
        let first = x11_owner_silent_on(&mut h, files, b"first".to_vec(), done.clone());
        let mut app = h.connect_in_flatpak("org.example.App");
        app.data_device();
        h.until("the first copy is on the seat", |s| {
            matches!(s.holder(SelectionTarget::Clipboard), Some(Owner::X11(..)))
        });
        h.map_toplevel(&mut app, "org.example.App", 300, 200);
        h.roundtrip(&mut app);
        // The compositor's own process, which this test is, is no host program to the census.
        let marked = app.selection_mimes().iter().any(|m| m == reprisefs::dropdata::SANDBOXED);
        assert!(marked, "{:?}", app.selection_mimes());
        assert_eq!(h.paste(&mut app, HELD_AS), b"first");

        h.state.focus_window(window);
        h.roundtrip(&mut app);
        let second =
            x11_owner_silent_on(&mut h, Some(b"TARGETS"), b"second".to_vec(), done.clone());
        h.x11_handled(&x, window, "taken");
        assert_eq!(h.paste(&mut app, HELD_AS), b"");

        done.store(true, std::sync::atomic::Ordering::Release);
        first.join().expect("the first X11 owner");
        second.join().expect("the second X11 owner");
    }

    #[test]
    fn a_read_the_owner_has_not_answered_ends_as_another_takes_the_clipboard() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let window = h.map_x11(&x, "test.owner", 300, 200);
        h.state.focus_window(window);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mute = Some(&b"UTF8_STRING"[..]);
        let first = x11_owner_silent_on(&mut h, mute, b"first".to_vec(), done.clone());
        h.until("the copy is on the seat", |s| s.clip.offered.iter().any(|m| m == HELD_AS));
        let (mut read, write) = std::io::pipe().expect("pipe");
        h.state.x11_send_selection(
            SelectionTarget::Clipboard,
            HELD_AS.into(),
            write.as_fd().try_clone_to_owned().expect("dup"),
        );
        drop(write);
        let flags = smithay::reexports::rustix::fs::OFlags::NONBLOCK;
        smithay::reexports::rustix::fs::fcntl_setfl(&read, flags).expect("fcntl");
        h.x11_handled(&x, window, "asked");
        let waits = read.read(&mut [0; 8]).map_err(|e| e.kind());
        assert_eq!(waits, Err(std::io::ErrorKind::WouldBlock));

        let second = x11_owner(&mut h, b"second".to_vec(), done.clone());
        h.x11_handled(&x, window, "taken");
        assert_eq!(read.read(&mut [0; 8]).map_err(|e| e.kind()), Ok(0));

        done.store(true, std::sync::atomic::Ordering::Release);
        first.join().expect("the first X11 owner");
        second.join().expect("the second X11 owner");
    }

    #[test]
    fn the_history_keeps_no_half_of_an_x11_copy_another_owner_replaced() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let window = h.map_x11(&x, "test.owner", 300, 200);
        h.state.focus_window(window);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let html = Some(&b"text/html"[..]);
        let first = x11_owner_silent_on(&mut h, html, b"first".to_vec(), done.clone());
        h.until("the text is read and the HTML asked for", |s| {
            s.panels.history.reading() == Some("text/html")
        });

        let targets = Some(&b"TARGETS"[..]);
        let second = x11_owner_silent_on(&mut h, targets, b"second".to_vec(), done.clone());
        h.x11_handled(&x, window, "taken");
        h.wait_out(50);
        assert_eq!(h.state.panels.history.reading(), None);
        assert_eq!(h.state.clip_live_entry(), None);

        done.store(true, std::sync::atomic::Ordering::Release);
        first.join().expect("the first X11 owner");
        second.join().expect("the second X11 owner");
    }

    #[test]
    fn an_x11_owner_leaves_the_history_read_of_a_wayland_copy_alone() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let window = h.map_x11(&x, "test.owner", 300, 200);
        let mut app = h.connect();
        h.map_toplevel(&mut app, "test.app", 300, 200);
        app.copy(&[HELD_AS], b"from Wayland");
        app.queue.flush().expect("client flush");
        h.until("the history asks for the copy", |s| s.panels.history.reading() == Some(HELD_AS));

        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let owner = x11_owner(&mut h, b"from X11".to_vec(), done.clone());
        h.x11_handled(&x, window, "taken");
        assert_eq!(h.state.panels.history.reading(), Some(HELD_AS));

        done.store(true, std::sync::atomic::Ordering::Release);
        owner.join().expect("the X11 owner");
    }

    /// An X11 program copies "second" while a Wayland window has the focus, or under the lock, with
    /// an earlier X11 copy, "first", on the seat and in the history: the seat's clipboard empties,
    /// the offer made of "first" reads nothing, and X11 keeps "second".
    fn a_refused_copy_empties_the_clipboard(locked: bool) {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let window = h.map_x11(&x, "test.owner", 300, 200);
        h.state.focus_window(window);
        let from_x11 =
            |s: &State| matches!(s.holder(SelectionTarget::Clipboard), Some(Owner::X11(..)));
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let first = x11_owner(&mut h, b"first".to_vec(), done.clone());
        h.until("the first copy is on the seat and recorded", |s| {
            from_x11(s) && s.clip_live_entry().is_some()
        });

        let mut app = h.connect_in_flatpak("org.example.App");
        app.data_device();
        h.map_toplevel(&mut app, "org.example.App", 300, 200);
        h.roundtrip(&mut app);
        assert_eq!(h.paste(&mut app, HELD_AS), b"first");
        let kept = app.side.selection.clone();
        if locked {
            crate::lockview::lock(&mut h.state);
        }
        let second = x11_owner(&mut h, b"second".to_vec(), done.clone());
        h.until("the refused copy ends the first", |s| !from_x11(s));
        h.roundtrip(&mut app);
        assert!(h.state.own_offers().is_none(), "Reprise offers no entry");
        assert_eq!(h.state.clip_offered(), [""; 0]);
        if !locked {
            assert_eq!(app.side.selection, None, "the focused app hears it");
        }
        app.side.selection = kept;
        assert_eq!(h.paste(&mut app, HELD_AS), b"");
        let wm = h.state.xwayland.wm.as_ref().expect("the window manager");
        assert_eq!(
            wm.selection_owner_pid(SelectionTarget::Clipboard),
            Some(std::process::id()),
            "X11 programs keep the second copy"
        );

        done.store(true, std::sync::atomic::Ordering::Release);
        first.join().expect("the first X11 owner");
        second.join().expect("the second X11 owner");
    }

    #[test]
    fn an_x11_copy_refused_beside_a_wayland_window_empties_the_clipboard() {
        a_refused_copy_empties_the_clipboard(false);
    }

    #[test]
    fn an_x11_copy_refused_under_the_lock_empties_the_clipboard() {
        a_refused_copy_empties_the_clipboard(true);
    }

    /// `x`'s program takes the clipboard with a new window and lists `types`.
    fn x11_copies(h: &mut crate::harness::Harness, x: &x11::X11Client, types: &[&str]) {
        use x11rb::protocol::xproto::{
            AtomEnum, EventMask, PropMode, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent,
        };
        use x11rb::wrapper::ConnectionExt as _;

        let window = crate::harness::Harness::create_x11_override(x, (0, 0), (10, 10), None);
        x11::x_once(h, x, |c| {
            let taken = c.set_selection_owner(window, atom(c, b"CLIPBOARD"), x11rb::CURRENT_TIME);
            taken.expect("set_selection_owner").check().expect("the clipboard");
            let r = x11::await_x(c, |e| match e {
                Event::SelectionRequest(r) if r.owner == window => Some(*r),
                _ => None,
            });
            let listed: Vec<u32> = types.iter().map(|t| atom(c, t.as_bytes())).collect();
            c.change_property32(
                PropMode::REPLACE,
                r.requestor,
                r.property,
                AtomEnum::ATOM,
                &listed,
            )
            .expect("the types");
            let notify = SelectionNotifyEvent {
                response_type: SELECTION_NOTIFY_EVENT,
                sequence: 0,
                time: r.time,
                requestor: r.requestor,
                selection: r.selection,
                target: r.target,
                property: r.property,
            };
            c.send_event(false, r.requestor, EventMask::NO_EVENT, notify).expect("the answer");
            sync(c);
        });
    }

    #[test]
    fn only_the_x11_program_whose_copy_is_on_the_clipboard_renews_it_without_the_focus() {
        const NEW: &str = "text/x-new";
        let host = || crate::sandbox::test_proc("app-reprise-tool-1.scope", None);
        let snap = || crate::sandbox::test_proc("snap.love.love-1.scope", None);
        for (what, proc, flatpak_focused, stranger, locked, want) in [
            ("a host's, beside a Flatpak", host(), true, false, false, Some(false)),
            ("a snap's, beside a host window", snap(), false, false, false, Some(true)),
            ("a stranger that takes it twice", host(), false, true, false, None),
            ("under the lock", host(), false, false, true, None),
        ] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let (x, y) = (h.connect_x11(), h.connect_x11());
            h.state.xwayland.proc = proc;
            let window = h.map_x11(&x, "test.owner", 300, 200);
            h.state.focus_window(window);
            x11_copies(&mut h, &x, &[HELD_AS]);
            h.until("the copy is on the seat", |s| s.clip.offered.iter().any(|m| m == HELD_AS));

            let mut app = match flatpak_focused {
                true => h.connect_in_flatpak("org.example.App"),
                false => h.connect(),
            };
            h.map_toplevel(&mut app, "org.example.App", 300, 200);
            if locked {
                crate::lockview::lock(&mut h.state);
            }
            if stranger {
                let first =
                    crate::harness::Harness::create_x11_override(&y, (0, 0), (10, 10), None);
                let clipboard = atom(y.conn(), b"CLIPBOARD");
                (y.conn().set_selection_owner(first, clipboard, x11rb::CURRENT_TIME)).unwrap();
            }
            x11_copies(&mut h, if stranger { &y } else { &x }, &[NEW]);
            h.x11_handled(&x, window, "taken");
            let new = h.state.clip_offered().iter().any(|m| m == NEW);
            assert_eq!(new.then(|| h.state.clip.mark.sandboxed()), want, "{what}");
            assert!(new || h.state.clip_offered().is_empty(), "{what}: the old copy is gone");
        }
    }

    #[test]
    fn a_long_x11_copy_comes_whole_and_goes_when_its_reader_left() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.config.clipboard.history = false;
        let x = h.connect_x11();
        let window = h.map_x11(&x, "test.owner", 300, 200);
        h.state.focus_window(window);
        let root = x.root();
        let windows = move |c: &x11rb::rust_connection::RustConnection| {
            c.query_tree(root).unwrap().reply().expect("the windows").children.len()
        };
        let idle = x11::x_once(&mut h, &x, windows) + 1;
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let copied: Vec<u8> = (0..2 * IN_CHUNKS).map(|i| (i % 251) as u8).collect();
        let owner = x11_owner(&mut h, copied.clone(), done.clone());
        h.until("the copy is on the seat", |s| s.clip.offered.iter().any(|m| m == HELD_AS));

        let (mut read, write) = std::io::pipe().expect("pipe");
        h.state.x11_send_selection(SelectionTarget::Clipboard, HELD_AS.into(), write.into());
        let sent = x11::x_answer(&mut h, &x, &vec![1], |c| x11::x_prop32(c, root, SENT_WHOLE));
        assert_eq!(sent, [1], "the owner waits for no reader");
        let reading = std::thread::spawn(move || {
            let mut got = Vec::new();
            read.read_to_end(&mut got).map(|_| got)
        });
        h.until("the copy ends", |_| reading.is_finished());
        let got = reading.join().expect("the reader").expect("the copy");
        assert!(got == copied, "{} bytes of {}", got.len(), copied.len());
        assert_eq!(x11::x_answer(&mut h, &x, &idle, windows), idle, "the owner's window alone");

        let (read, write) = std::io::pipe().expect("pipe");
        h.state.x11_send_selection(SelectionTarget::Clipboard, HELD_AS.into(), write.into());
        h.until("the copy begins", |_| {
            let mut queued: libc::c_int = 0;
            // SAFETY: FIONREAD writes one c_int.
            unsafe { libc::ioctl(read.as_raw_fd(), libc::FIONREAD, &mut queued) };
            queued > 0
        });
        assert_eq!(x11::x_once(&mut h, &x, windows), idle + 1);
        drop(read);
        assert_eq!(x11::x_answer(&mut h, &x, &idle, windows), idle, "the reader left");

        done.store(true, std::sync::atomic::Ordering::Release);
        owner.join().expect("the X11 owner");
    }

    #[test]
    fn a_large_x11_selection_read_cut_off_by_the_x_server_leaving_does_not_panic() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let window = h.map_x11(&x, "test.owner", 300, 200);
        h.state.focus_window(window);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let owner = x11_owner(&mut h, vec![b'x'; 1 << 20], done.clone());
        h.until("the copy is on the seat", |s| s.clip.offered.iter().any(|m| m == HELD_AS));

        let (read, write) = std::io::pipe().expect("pipe");
        h.state.x11_send_selection(
            SelectionTarget::Clipboard,
            HELD_AS.into(),
            write.as_fd().try_clone_to_owned().expect("dup"),
        );
        drop(write);
        h.until("the window manager fills the pipe", |_| {
            let mut queued: libc::c_int = 0;
            // SAFETY: FIONREAD writes one c_int.
            unsafe { libc::ioctl(read.as_fd().as_raw_fd(), libc::FIONREAD, &mut queued) };
            queued > 0
        });

        stop(&mut h.state);
        h.until("the window manager hears the server go", |s| s.xwayland.wm.is_none());
        done.store(true, std::sync::atomic::Ordering::Release);
        drop(read);
        h.wait_out(300);
        owner.join().expect("the X11 owner");
    }
}
