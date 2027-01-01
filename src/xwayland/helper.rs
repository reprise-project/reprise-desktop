//! A second X11 connection beside Smithay's window manager, on its own thread so a round trip never
//! holds up the event loop. It keeps the X input focus with the program of the window Reprise
//! focuses, reads `_NET_WM_ICON`, keeps RandR's primary output on the primary
//! screen, hears bells (XKB `BellNotify`, on a second thread), and counts X11 programs (X-Resource)
//! as top-level windows go: with none connected for [`IDLE_GRACE`] the server stops. Xwayland's
//! `-terminate` never fires, since this connection and the window manager's keep it up.
//!
//! The sandbox census has a third connection and thread (`census`), so no queue of icon reads
//! stands before it.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use reprisekit::icon::{IconSource, MAX_CLIENT_ICON, closer_to_target, premultiply};
use reprisekit::raster::Canvas;
use smithay::input::dnd::DndAction;
use smithay::reexports::calloop::channel::Sender;

use super::census::{self, Census};
use super::{startup, tray};
use x11rb::{
    CURRENT_TIME, NONE,
    connection::{Connection, RequestConnection},
    errors::ConnectionError,
    protocol::{
        Event,
        randr::{self, ConnectionExt as _},
        res::{self, ConnectionExt as _},
        sync::ConnectionExt as _,
        xkb::{self, ConnectionExt as _},
        xproto::{
            AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt,
            CreateWindowAux, EventMask, GrabMode, GrabStatus, InputFocus, NotifyDetail, NotifyMode,
            PropMode, WindowClass,
        },
    },
    rust_connection::{DefaultStream, RustConnection},
    wrapper::ConnectionExt as _,
};

/// An X11 window Reprise focuses, by its ICCCM input model: it gets the X input focus (`input`),
/// is offered `WM_TAKE_FOCUS` (`take`), or both. `pid` is its program's process by X-Resource.
#[derive(Clone, Copy, Debug)]
pub struct Focus {
    pub window: u32,
    pub input: bool,
    pub take: bool,
    pub pid: Option<u32>,
}

pub enum Req {
    Focus(Focus),
    /// The user picked the focused window again: it gets the X input focus unless that is in it or
    /// in a pop-up of its program.
    Refocus(Focus),
    /// The window with the X input focus loses it and gets it back, which tells its program the
    /// keys that are down (`KeymapNotify`).
    Renew,
    /// Writes `_NET_ACTIVE_WINDOW` again as it is, the answer to a program refused for it.
    TellActive,
    /// The X input focus moved (the event thread's): it goes back to the focused window unless
    /// that window's program has it ([`FocusKeeper`]).
    FocusMoved,
    /// Read the properties of a new window that [`Req::Property`] follows.
    Opened(u32),
    Property(u32, u32),
    DragActions,
    /// Whether an X client holds the pointer grab while these override-redirect windows show, and
    /// whether that closes them.
    Grabbed(Vec<u32>, bool),
    /// Disconnect the X client owning `window` if X-Resource says it is `pid`.
    KillOwner {
        window: u32,
        pid: u32,
    },
    /// A child of the root went (the event thread's): count the programs again.
    Recount,
    /// Set `Xft.dpi` in the root's `RESOURCE_MANAGER`, or put back the value it had before the
    /// first one for None.
    Dpi(Option<u32>),
    /// Write `_NET_FRAME_EXTENTS` (left, right, top, bottom) on `window`.
    FrameExtents(u32, [u32; 4]),
    /// Write the root window's `_NET_WORKAREA`: x, y, width and height for each desktop.
    WorkArea(Vec<u32>),
    /// Make the RandR output of this name the primary, now and whenever the outputs change, so
    /// toolkits apply `_NET_WORKAREA` to the screen it was taken from.
    Primary(String),
    /// RandR told the event thread its outputs changed (the event thread's).
    OutputsChanged,
    /// What the tray for X11 icons hears (the event thread's).
    Tray(Event, Arc<()>),
    /// The X server went (the event thread's).
    Ended,
    /// The app of a window that asked to be an icon was found.
    TrayDock(Box<tray::Icon>),
    TrayClick(tray::Click),
    /// The press is sent to the icon under the click next.
    TrayPressed,
}

pub enum Back {
    Icon(u32, Option<IconSource>),
    /// The outputs whose mode this X window's program set through RandR, x, y, width and height
    /// each: Xwayland shows its window there at the output's size while it has exactly this one.
    EmulatedModes(u32, Vec<[u32; 4]>),
    Idle,
    DragActions(Vec<DndAction>),
    Grabbed(Vec<u32>, bool),
    /// An X11 program rang the bell from the window at the top of this X window's tree (a child
    /// of the root), or from none (a core `Bell`).
    Bell(Option<u32>),
    /// A census's verdict, whether the copy or drag it was asked for may go unmarked.
    Census(bool, super::Asked),
    /// A program asked to change this X window's maximized state by naming one axis.
    Maximize(u32, StateChange, Arc<()>),
    /// The program that started with this startup id told so from this X window ([`startup`]).
    Started(u32, String, Arc<()>),
    /// `Req::Dpi(None)` put back the resources' own `Xft.dpi`, this value.
    UserDpi(String),
    /// An X11 tray icon came, changed or went.
    TrayIcon(Box<tray::Icon>),
    /// The icon lies under the click, with this pixel of the tray's window.
    TrayPlaced(tray::Click, (i16, i16)),
    /// The X server took the press.
    TrayPressed,
    /// What programs send the root window and the tray is heard from here on.
    #[cfg(test)]
    Listening,
}

pub const IDLE_GRACE: Duration = Duration::from_secs(10);

/// How often the programs are counted while none is connected, through the grace.
const COUNT_EVERY: Duration = Duration::from_secs(2);
/// How often they are counted while one is: a program leaving takes its windows, which asks a
/// count at once, so only one that never had a window waits this long.
const COUNT_IDLE_EVERY: Duration = Duration::from_secs(60);
/// The least time between two counts that windows going asked for.
const RECOUNT_GAP: Duration = Duration::from_millis(250);

/// The most messages and property changes that wait at once, each with a clone of `waits`; a
/// program can send without a pause, and further ones are dropped.
const MAX_WAITING: usize = 64;

/// So a program ringing in a loop wakes the compositor five times a second at most.
const BELL_GAP: Duration = Duration::from_millis(200);

/// How long after the X input focus moved to look where it went: one look answers a burst of events.
const FOCUS_BATCH: Duration = Duration::from_millis(2);

/// So many looks within [`FOCUS_LOOKS_IN`] come that soon; further ones are [`FOCUS_GAP`] apart, so
/// a program that takes the focus again each time costs little.
const FOCUS_LOOKS: usize = 8;
const FOCUS_LOOKS_IN: Duration = Duration::from_secs(1);
const FOCUS_GAP: Duration = Duration::from_millis(50);

/// How long a window that takes the focus only by itself has to answer `WM_TAKE_FOCUS`, while
/// nobody has the focus.
const FOCUS_ANSWER: Duration = Duration::from_secs(1);

/// A one-axis maximize request this soon after one naming the other axis is the same request.
const AXIS_PAIR_GAP: Duration = Duration::from_millis(100);

/// The most `_NET_WM_ICON` CARDINALs read (8 MiB): a 1024x1024 image and every size up to
/// `MAX_CLIENT_ICON` after it.
const MAX_ICON_LEN: u32 = 1 << 21;
/// The most CARDINALs read of [`Back::EmulatedModes`], four for each output.
const MAX_MODES_LEN: u32 = 4 * 32;

pub struct Helper {
    tx: mpsc::Sender<Req>,
    census: Census<super::Asked>,
    /// The X window that has the X input focus or is asked to take it, 0 for none. Set before the
    /// focus moves and read after the server's time, so a late request for another one is refused.
    pub focused: Arc<AtomicU32>,
    /// The window of the X11 tray, 0 until it is made.
    pub tray: Arc<AtomicU32>,
}

impl Helper {
    pub fn spawn(display: u32, cookie: [u8; 16], back: Sender<Back>) -> std::io::Result<Helper> {
        let (tx, rx) = mpsc::channel();
        let recount = tx.clone();
        // The census connection's resource base, which the program count leaves out.
        let census_base = Arc::new(AtomicU32::new(0));
        let census = {
            let (base, back) = (census_base.clone(), back.clone());
            Census::spawn(
                census::Limits::DEFAULT,
                move || census::Xserver::connect(display, cookie, &base),
                |pid| {
                    let proc = std::path::Path::new("/proc");
                    crate::sandbox::x11_client(pid, std::process::id(), proc)
                },
                move |clears, asked| {
                    // A closed channel means the server went; dropping `asked` leaves the mark.
                    let _ = back.send(Back::Census(clears, asked));
                },
            )?
        };
        let focused = Arc::new(AtomicU32::new(NONE));
        let tray = Arc::new(AtomicU32::new(NONE));
        let ids = (focused.clone(), tray.clone());
        std::thread::Builder::new().name("x11-helper".into()).spawn(move || {
            if let Err(e) = run(display, cookie, (&rx, recount), &back, &census_base, &ids) {
                log::warn!("X11 focus connection: {e}");
            }
        })?;
        Ok(Helper { tx, census, focused, tray })
    }

    pub fn send(&self, req: Req) {
        // A closed channel means the thread is gone; it logged why.
        let _ = self.tx.send(req);
    }

    pub fn census(&self) -> &Census<super::Asked> {
        &self.census
    }
}

/// The pid X-Resource records for the client that created `window`.
pub(super) fn client_pid(conn: &RustConnection, window: u32) -> Option<u32> {
    let spec = res::ClientIdSpec { client: window, mask: res::ClientIdMask::LOCAL_CLIENT_PID };
    let reply = conn.res_query_client_ids(&[spec]).ok()?.reply().ok()?;
    local_pid(reply.ids.iter())
}

pub(super) fn local_pid<'a>(mut ids: impl Iterator<Item = &'a res::ClientIdValue>) -> Option<u32> {
    ids.find(|id| id.spec.mask.contains(res::ClientIdMask::LOCAL_CLIENT_PID))
        .and_then(|id| id.value.first().copied())
        .filter(|&pid| pid != 0)
}

/// The compositor's environment has no `XAUTHORITY`, so the cookie is handed over here.
pub(crate) fn connect(
    display: u32,
    cookie: [u8; 16],
) -> Result<RustConnection, Box<dyn std::error::Error>> {
    let socket = std::os::unix::net::UnixStream::connect(format!("/tmp/.X11-unix/X{display}"))?;
    let (stream, _) = DefaultStream::from_unix_stream(socket)?;
    Ok(RustConnection::connect_to_stream_with_auth_info(
        stream,
        0,
        super::auth::NAME.to_vec(),
        cookie.to_vec(),
    )?)
}

fn run(
    display: u32,
    cookie: [u8; 16],
    (rx, recount): (&mpsc::Receiver<Req>, mpsc::Sender<Req>),
    back: &Sender<Back>,
    census_base: &AtomicU32,
    (now_focused, tray_window): &(Arc<AtomicU32>, Arc<AtomicU32>),
) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Arc::new(connect(display, cookie)?);
    let root = conn.setup().roots[0].root;
    listen_for_bells(&conn);
    // Destroyed toplevels for the count, and the `_NET_WM_STATE` requests programs send the root;
    // `PROPERTY_CHANGE` is the mask startup messages are sent under.
    let mask =
        EventMask::SUBSTRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE | EventMask::FOCUS_CHANGE;
    let events = ChangeWindowAttributesAux::new().event_mask(mask);
    conn.change_window_attributes(root, &events)?.check()?;
    let randr = listen_for_outputs(&conn, root);
    let atom = |name: &[u8]| -> Result<u32, Box<dyn std::error::Error>> {
        Ok(conn.intern_atom(false, name)?.reply()?.atom)
    };
    let axes = MaxAtoms {
        state: atom(b"_NET_WM_STATE")?,
        vert: atom(b"_NET_WM_STATE_MAXIMIZED_VERT")?,
        horz: atom(b"_NET_WM_STATE_MAXIMIZED_HORZ")?,
    };
    let started = [atom(b"_NET_STARTUP_INFO_BEGIN")?, atom(b"_NET_STARTUP_INFO")?];
    // Before the window is made, so the compositor knows its surface.
    let tray_id = conn.generate_id()?;
    tray_window.store(tray_id, Ordering::SeqCst);
    let mut tray = tray::Tray::start(&conn, root, tray_id, back.clone(), recount.clone())?;
    #[cfg(test)]
    let _ = back.send(Back::Listening);
    {
        let (conn, back) = (conn.clone(), back.clone());
        std::thread::Builder::new()
            .name("x11-events".into())
            .spawn(move || read_events(&conn, root, axes, started, &back, &recount))?;
    }
    conn.sync_initialize(3, 1)?.reply()?;
    let clock = (conn.sync_list_system_counters()?.reply()?.counters.iter())
        .find(|c| c.name == b"SERVERTIME")
        .map(|c| c.counter)
        .ok_or("no clock in the X server")?;
    let keeper = FocusKeeper {
        conn: &conn,
        root,
        wm_protocols: atom(b"WM_PROTOCOLS")?,
        wm_take_focus: atom(b"WM_TAKE_FOCUS")?,
        net_active_window: atom(b"_NET_ACTIVE_WINDOW")?,
        clock,
        now_focused,
    };
    let net_wm_icon = atom(b"_NET_WM_ICON")?;
    let emulated_modes = atom(b"_XWAYLAND_RANDR_EMU_MONITOR_RECTS")?;
    let xdnd_selection = atom(b"XdndSelection")?;
    let xdnd_action_list = atom(b"XdndActionList")?;
    let xdnd_actions = [
        (atom(b"XdndActionCopy")?, DndAction::Copy),
        (atom(b"XdndActionMove")?, DndAction::Move),
        (atom(b"XdndActionAsk")?, DndAction::Ask),
    ];
    // Whether the compositor still listens to what the window's property says.
    let read = |window: u32, property: u32| -> Result<bool, ConnectionError> {
        let icon = property == net_wm_icon;
        let most = if icon { MAX_ICON_LEN } else { MAX_MODES_LEN };
        let reply =
            conn.get_property(false, window, property, AtomEnum::CARDINAL, 0, most)?.reply();
        // A window gone by now answers with an error: nothing there.
        let data: Vec<u32> =
            reply.ok().and_then(|r| r.value32().map(Iterator::collect)).unwrap_or_default();
        let answer = if icon {
            Back::Icon(window, best_icon(&data))
        } else {
            Back::EmulatedModes(window, data.as_chunks().0.to_vec())
        };
        Ok(back.send(answer).is_ok())
    };
    let mut focused: Option<Focus> = None;
    // When `focused` was last given the focus, and when to look where it went since: after it moved,
    // and once more where no event may tell.
    let (mut given, mut look_at, mut later_at) = (Instant::now(), None, None);
    // When to name `focused`, whether or not its program asked to be active.
    let mut name_at = None;
    let mut looks = Looks::default();
    // When to tell the active window again, as paced as the looks: a program may ask each time.
    let (mut tell_at, mut tells) = (None, Looks::default());
    // The `Xft.dpi` value the resources had before the first `Req::Dpi(Some)` wrote one.
    let mut user_dpi: Option<Option<String>> = None;
    let wm_window = conn
        .get_property(false, root, atom(b"_NET_SUPPORTING_WM_CHECK")?, AtomEnum::WINDOW, 0, 1)?
        .reply()?
        .value32()
        .and_then(|mut v| v.next());
    let net_frame_extents = atom(b"_NET_FRAME_EXTENTS")?;
    let net_workarea = atom(b"_NET_WORKAREA")?;
    // Smithay's window manager lists what it writes; these two are written from here.
    conn.change_property32(
        PropMode::APPEND,
        root,
        atom(b"_NET_SUPPORTED")?,
        AtomEnum::ATOM,
        &[net_frame_extents, net_workarea],
    )?;
    conn.flush()?;
    // Never mapped, so a grab on it never activates: the status says only whether another
    // client holds one, which the server checks first.
    let probe = conn.generate_id()?;
    conn.create_window(
        0,
        probe,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &CreateWindowAux::new(),
    )?;
    let mut idle = IdleClock::default();
    let mut primary: Option<String> = None;
    let (mut counted, mut every) = (Instant::now(), COUNT_EVERY);
    loop {
        let now = Instant::now();
        let due = |at: &mut Option<Instant>| at.take_if(|at| *at <= now).is_some();
        if due(&mut look_at) | due(&mut later_at)
            && let Some(f) = focused
        {
            looks.note(now);
            match keeper.keep(f, Pick::Kept(given))? {
                Held::Yes => {}
                Held::No => given = Instant::now(),
                Held::Awaited => later_at = Some(given + FOCUS_ANSWER),
            }
        }
        if due(&mut name_at)
            && let Some(f) = focused
        {
            keeper.name(f)?;
        }
        if due(&mut tell_at) {
            tells.note(now);
            keeper.tell_active()?;
        }
        tray.do_due()?;
        let mut wait = every.saturating_sub(counted.elapsed());
        let times = [look_at, later_at, name_at, tell_at, tray.due()];
        if let Some(at) = times.into_iter().flatten().min() {
            wait = wait.min(at.saturating_duration_since(Instant::now()));
        }
        let req = match rx.recv_timeout(wait) {
            Ok(req) => Some(req),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        };
        if matches!(req, Some(Req::Recount)) {
            every = every.min(RECOUNT_GAP);
        }
        if counted.elapsed() >= every {
            counted = Instant::now();
            let clients = conn.res_query_clients()?.reply()?.clients;
            let clients = clients.iter().map(|c| (c.resource_base, c.resource_mask));
            let own = [conn.setup().resource_id_base, census_base.load(Ordering::Relaxed)];
            let n = programs(clients, &own, wm_window);
            every = if n == 0 { COUNT_EVERY } else { COUNT_IDLE_EVERY };
            if idle.note(n, counted) && back.send(Back::Idle).is_err() {
                return Ok(());
            }
        }
        let Some(req) = req else {
            continue;
        };
        match req {
            Req::Focus(f) => {
                keeper.watch(f.window)?;
                conn.flush()?;
                (focused, given) = (Some(f), Instant::now());
                // No event tells of a window that could not take it yet.
                later_at = Some(given + FOCUS_GAP);
                name_at = (!f.input).then_some(given + FOCUS_ANSWER);
            }
            Req::Refocus(f) => {
                if keeper.keep(f, Pick::Again)? == Held::No {
                    given = Instant::now();
                }
                keeper.name(f)?;
                focused = Some(f);
            }
            Req::Renew => keeper.renew()?,
            Req::TellActive => tell_at = tell_at.or_else(|| Some(tells.next(Instant::now()))),
            Req::FocusMoved => {
                if focused.is_some() {
                    let next = looks.next(Instant::now());
                    look_at = Some(look_at.map_or(next, |at| at.min(next)));
                }
            }
            // The drag's source owns `XdndSelection`. A source that lists no actions, or is gone, answers with none.
            Req::DragActions => {
                let owner = conn.get_selection_owner(xdnd_selection)?.reply()?.owner;
                let listed = conn
                    .get_property(false, owner, xdnd_action_list, AtomEnum::ATOM, 0, 16)?
                    .reply()
                    .ok()
                    .and_then(|r| r.value32().map(|v| v.collect::<Vec<u32>>()))
                    .unwrap_or_default();
                let actions = xdnd_actions
                    .iter()
                    .filter(|(a, _)| listed.contains(a))
                    .map(|(_, action)| *action)
                    .collect();
                if back.send(Back::DragActions(actions)).is_err() {
                    return Ok(());
                }
            }
            Req::Grabbed(windows, close) => {
                let status = conn
                    .grab_pointer(
                        false,
                        probe,
                        EventMask::NO_EVENT,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                        NONE,
                        NONE,
                        CURRENT_TIME,
                    )?
                    .reply()?
                    .status;
                if status == GrabStatus::SUCCESS {
                    conn.ungrab_pointer(CURRENT_TIME)?;
                    conn.flush()?;
                }
                if status == GrabStatus::ALREADY_GRABBED
                    && back.send(Back::Grabbed(windows, close)).is_err()
                {
                    return Ok(());
                }
            }
            Req::Recount => {}
            Req::Dpi(dpi) => {
                let value = match dpi {
                    Some(dpi) => Some(dpi.to_string()),
                    None => user_dpi.clone().flatten(),
                };
                match set_xft_dpi(&conn, root, value.as_deref()) {
                    Ok(_) if dpi.is_none() => {
                        user_dpi = None;
                        if let Some(value) = value
                            && back.send(Back::UserDpi(value)).is_err()
                        {
                            return Ok(());
                        }
                    }
                    Ok(had) => {
                        user_dpi.get_or_insert(had);
                    }
                    Err(e) => log::warn!("X11 Xft.dpi: {e}"),
                }
            }
            Req::KillOwner { window, pid } => {
                let owner = client_pid(&conn, window);
                if owner == Some(pid) {
                    log::info!("x11 window {window:#x}: disconnecting its client, pid {pid}");
                    conn.kill_client(window)?;
                    conn.flush()?;
                } else {
                    log::info!("x11 window {window:#x}: client is pid {owner:?}, not {pid}; kept");
                }
            }
            Req::FrameExtents(window, extents) => {
                // A window gone by now answers with an error event, which nothing waits for.
                conn.change_property32(
                    PropMode::REPLACE,
                    window,
                    net_frame_extents,
                    AtomEnum::CARDINAL,
                    &extents,
                )?;
                conn.flush()?;
            }
            Req::WorkArea(area) => {
                conn.change_property32(
                    PropMode::REPLACE,
                    root,
                    net_workarea,
                    AtomEnum::CARDINAL,
                    &area,
                )?;
                conn.flush()?;
            }
            Req::Primary(name) => {
                set_primary(&conn, root, &name, randr);
                primary = Some(name);
            }
            Req::OutputsChanged => {
                if let Some(name) = &primary {
                    set_primary(&conn, root, name, randr);
                }
                tray.back_at.get_or_insert_with(Instant::now);
            }
            Req::Tray(event, waits) => tray.heard(event, waits)?,
            Req::Ended => return Ok(()),
            Req::TrayDock(icon) => tray.dock(*icon)?,
            Req::TrayClick(click) => tray.place(click)?,
            Req::TrayPressed => tray.pressed(),
            Req::Opened(window) => {
                if !read(window, net_wm_icon)? || !read(window, emulated_modes)? {
                    return Ok(());
                }
            }
            Req::Property(window, a) => {
                if (a == net_wm_icon || a == emulated_modes) && !read(window, a)? {
                    return Ok(());
                }
            }
        }
    }
}

/// The last looks at where the X input focus went, or the last [`Req::TellActive`] answered,
/// oldest first, [`FOCUS_LOOKS`] at most.
#[derive(Default)]
struct Looks(std::collections::VecDeque<Instant>);

impl Looks {
    fn note(&mut self, at: Instant) {
        if self.0.len() == FOCUS_LOOKS {
            self.0.pop_front();
        }
        self.0.push_back(at);
    }

    /// When to look after the focus moved at `now`.
    fn next(&self, now: Instant) -> Instant {
        let soon = now + FOCUS_BATCH;
        let oldest = self.0.front().filter(|_| self.0.len() == FOCUS_LOOKS);
        match (oldest, self.0.back()) {
            (Some(&oldest), Some(&last)) if now.duration_since(oldest) < FOCUS_LOOKS_IN => {
                soon.max(last + FOCUS_GAP)
            }
            _ => soon,
        }
    }
}

/// Why [`FocusKeeper::keep`] looks at the X input focus.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    /// It moved with the focused window's active caption where it was; it was given at this time.
    Kept(Instant),
    /// The user picked the focused window again.
    Again,
}

/// Whether the X input focus is where the focused window's program may have it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    Yes,
    No,
    /// Nobody has it, and the window was asked to take it less than [`FOCUS_ANSWER`] ago.
    Awaited,
}

/// Keeps the X input focus with the program of the window Reprise focuses. X11 lets any program
/// move it; a program may move it among its own windows and into one embedded in the focused one.
struct FocusKeeper<'a> {
    conn: &'a RustConnection,
    root: u32,
    wm_protocols: u32,
    wm_take_focus: u32,
    net_active_window: u32,
    /// The counter that is the server's time.
    clock: u32,
    /// [`Helper::focused`].
    now_focused: &'a AtomicU32,
}

impl FocusKeeper<'_> {
    /// One gone by now answers with an error event nothing waits for, as in [`Self::give`].
    fn watch(&self, window: u32) -> Result<(), ConnectionError> {
        let events = ChangeWindowAttributesAux::new().event_mask(EventMask::FOCUS_CHANGE);
        self.conn.change_window_attributes(window, &events).map(drop)
    }

    /// EWMH's record of the active window, where Smithay names one that took the focus.
    fn set_active(&self, window: u32) -> Result<(), ConnectionError> {
        self.conn
            .change_property32(
                PropMode::REPLACE,
                self.root,
                self.net_active_window,
                AtomEnum::WINDOW,
                &[window],
            )
            .map(drop)
    }

    /// Appends nothing, so the event cannot bring back a window that was active before.
    fn tell_active(&self) -> Result<(), ConnectionError> {
        let (property, kind) = (self.net_active_window, AtomEnum::WINDOW);
        self.conn.change_property32(PropMode::APPEND, self.root, property, kind, &[])?;
        self.conn.flush()
    }

    /// The server's time. It refuses a focus change with that time once the focus moved later.
    fn now(&self) -> Result<u32, ConnectionError> {
        let now = self.conn.sync_query_counter(self.clock)?.reply();
        Ok(now.map_or(CURRENT_TIME, |r| r.counter_value.lo))
    }

    /// Gives `f` the focus, or offers it: another program's window that has it meanwhile loses it
    /// first, so the keys go nowhere until `f` answers.
    fn give(&self, f: Focus, now: u32) -> Result<(), ConnectionError> {
        self.watch(f.window)?;
        let to = if f.input {
            Some(f.window)
        } else {
            let at = self.focus_at().filter(|&at| !self.is_nobody(at));
            at.filter(|&at| self.is_another(f, at)).map(|_| NONE)
        };
        if let Some(to) = to {
            self.conn.set_input_focus(InputFocus::NONE, to, now)?;
        }
        if f.take {
            let event = ClientMessageEvent::new(
                32,
                f.window,
                self.wm_protocols,
                [self.wm_take_focus, now, 0, 0, 0],
            );
            self.conn.send_event(false, f.window, EventMask::NO_EVENT, event)?;
        }
        self.set_active(f.window)
    }

    /// Names `f` where it has the focus. Smithay leaves that open for one that comes back from
    /// minimized: Wine restores it after it took the focus, and then asks for it to be active.
    fn name(&self, f: Focus) -> Result<(), ConnectionError> {
        let (property, kind) = (self.net_active_window, AtomEnum::WINDOW);
        let named = self.conn.get_property(false, self.root, property, kind, 0, 1)?.reply();
        if named.is_ok_and(|n| n.value32().and_then(|mut v| v.next()) != Some(f.window))
            && self.focus_at().is_some_and(|at| self.is_within(f, at))
            && self.is_focused(f)
        {
            self.set_active(f.window)?;
        }
        self.conn.flush()
    }

    /// Whether Reprise still focuses `f`.
    fn is_focused(&self, f: Focus) -> bool {
        self.now_focused.load(Ordering::SeqCst) == f.window
    }

    /// Gives `f` the focus again when it is not held; how it was.
    fn keep(&self, f: Focus, pick: Pick) -> Result<Held, ConnectionError> {
        let now = self.now()?;
        let held = self.held(f, pick);
        if held == Held::No && self.is_focused(f) {
            self.give(f, now)?;
        }
        self.conn.flush()?;
        Ok(held)
    }

    fn renew(&self) -> Result<(), ConnectionError> {
        let now = self.now()?;
        if let Some(at) = self.focus_at().filter(|&at| !self.is_nobody(at)) {
            self.conn.set_input_focus(InputFocus::NONE, NONE, now)?;
            self.conn.set_input_focus(InputFocus::NONE, at, now)?;
        }
        self.conn.flush()
    }

    /// Looks where the focus is, and watches the window that has it.
    fn held(&self, f: Focus, pick: Pick) -> Held {
        let Some(at) = self.focus_at() else {
            return Held::Yes;
        };
        if self.is_nobody(at) {
            let asked = |given: Instant| !f.input && given.elapsed() < FOCUS_ANSWER;
            return match pick {
                Pick::Kept(given) if asked(given) => Held::Awaited,
                _ => Held::No,
            };
        }
        let _ = self.watch(at);
        let top = || top_of(self.conn, self.root, at);
        let own = !self.is_another(f, at)
            && (pick != Pick::Again || self.is_within(f, at) || self.is_popup(top()));
        if own { Held::Yes } else { Held::No }
    }

    fn focus_at(&self) -> Option<u32> {
        let reply = self.conn.get_input_focus().ok()?.reply().ok()?;
        Some(reply.focus)
    }

    fn is_nobody(&self, at: u32) -> bool {
        [NONE, InputFocus::POINTER_ROOT.into(), self.root].contains(&at)
    }

    fn is_another(&self, f: Focus, at: u32) -> bool {
        at != f.window && !self.is_program_of(f, at) && !self.is_within(f, at)
    }

    /// Whether `at` is `f` or a window in it, also another program's.
    fn is_within(&self, f: Focus, at: u32) -> bool {
        let top = |w| top_of(self.conn, self.root, w);
        at == f.window || top(at) == top(f.window)
    }

    /// Whether the program of `f` made `window`: by process, or by connection where X-Resource
    /// named none.
    fn is_program_of(&self, f: Focus, window: u32) -> bool {
        let base = |w: u32| w & !self.conn.setup().resource_id_mask;
        match f.pid {
            Some(pid) => client_pid(self.conn, window) == Some(pid),
            None => base(window) == base(f.window),
        }
    }

    fn is_popup(&self, window: u32) -> bool {
        let reply = (self.conn.get_window_attributes(window).ok()).and_then(|c| c.reply().ok());
        reply.is_some_and(|a| a.override_redirect)
    }
}

/// Whether the server speaks RandR 1.3, which has the primary output.
fn listen_for_outputs(conn: &RustConnection, root: u32) -> bool {
    let speaks = (conn.extension_information(randr::X11_EXTENSION_NAME)).is_ok_and(|e| e.is_some())
        && (conn.randr_query_version(1, 3).ok())
            .and_then(|c| c.reply().ok())
            .is_some_and(|v| (v.major_version, v.minor_version) >= (1, 3));
    let mask = randr::NotifyMask::SCREEN_CHANGE | randr::NotifyMask::OUTPUT_CHANGE;
    let listens = speaks && (conn.randr_select_input(root, mask)).is_ok_and(|c| c.check().is_ok());
    if !listens {
        log::warn!("Xwayland has no RandR 1.3; X11 programs may take another primary screen");
    }
    listens
}

/// Makes the RandR output named `name` the primary unless it is, when the server has one by that
/// name yet. An output gone between the requests answers with an error, which only logs.
fn set_primary(conn: &RustConnection, root: u32, name: &str, randr: bool) {
    let set = || -> Result<(), Box<dyn std::error::Error>> {
        let res = conn.randr_get_screen_resources_current(root)?.reply()?;
        let current = conn.randr_get_output_primary(root)?.reply()?.output;
        for &o in &res.outputs {
            let info = conn.randr_get_output_info(o, res.config_timestamp)?.reply()?;
            if info.name == name.as_bytes() {
                if o != current {
                    conn.randr_set_output_primary(root, o)?.check()?;
                }
                return Ok(());
            }
        }
        Ok(())
    };
    if randr && let Err(e) = set() {
        log::debug!("X11 primary output {name}: {e}");
    }
}

/// The longest `RESOURCE_MANAGER` rewritten, in 32-bit units; a longer one is left as it is.
const MAX_RESOURCES_LEN: u32 = 1 << 16;

/// Returns the value the line had. Xwayland ignores the grab, as of every client but the window
/// manager, so an `xrdb -merge` between the read and the write is lost.
fn set_xft_dpi(
    conn: &RustConnection,
    root: u32,
    value: Option<&str>,
) -> Result<Option<String>, Box<dyn std::error::Error>> {
    conn.grab_server()?;
    let rewrite = || -> Result<Option<String>, Box<dyn std::error::Error>> {
        let old = conn
            .get_property(
                false,
                root,
                AtomEnum::RESOURCE_MANAGER,
                AtomEnum::STRING,
                0,
                MAX_RESOURCES_LEN,
            )?
            .reply()?;
        // Also a property of another type, which answers with no value and its whole length after.
        if old.bytes_after > 0 {
            return Err("RESOURCE_MANAGER is too long or not a string; left as it is".into());
        }
        let (new, had) = super::scale::with_xft_dpi(std::str::from_utf8(&old.value)?, value);
        conn.change_property8(
            PropMode::REPLACE,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            new.as_bytes(),
        )?;
        Ok(had)
    };
    let had = rewrite();
    conn.ungrab_server()?;
    conn.flush()?;
    had
}

/// Ask XKB for a `BellNotify` on every bell; without XKB, X11 bells go unheard.
fn listen_for_bells(conn: &RustConnection) {
    let selected = (|| -> Result<bool, Box<dyn std::error::Error>> {
        if conn.extension_information(xkb::X11_EXTENSION_NAME)?.is_none()
            || !conn.xkb_use_extension(1, 0)?.reply()?.supported
        {
            return Ok(false);
        }
        conn.xkb_select_events(
            xkb::ID::USE_CORE_KBD.into(),
            xkb::EventType::from(0u16),
            xkb::EventType::BELL_NOTIFY,
            xkb::MapPart::from(0u16),
            xkb::MapPart::from(0u16),
            &xkb::SelectEventsAux::new(),
        )?
        .check()?;
        Ok(true)
    })();
    match selected {
        Ok(true) => {}
        Ok(false) => log::warn!("Xwayland has no XKB; X11 programs' bells go unheard"),
        Err(e) => log::warn!("X11 bells: {e}"),
    }
}

/// Reads events until the connection closes. A child of the root destroyed and the focus moving ask
/// the helper to look (`recount`); bells, one-axis maximize requests and startup messages
/// (`started`: the types of their first and other pieces) go back. Errors for requests nobody waits
/// on (a focus on a window that just unmapped) arrive here too and are dropped.
fn read_events(
    conn: &RustConnection,
    root: u32,
    axes: MaxAtoms,
    started: [u32; 2],
    back: &Sender<Back>,
    recount: &mpsc::Sender<Req>,
) {
    let mut startups = startup::Messages::default();
    let mut last = None;
    let mut last_axis = None;
    let waits = Arc::new(());
    loop {
        let event = match conn.wait_for_event() {
            Ok(event) => event,
            Err(e) => {
                log::debug!("X11 events: {e}");
                let _ = recount.send(Req::Ended);
                return;
            }
        };
        let full = Arc::strong_count(&waits) > MAX_WAITING;
        let bell = match event {
            Event::ClientMessage(_) | Event::PropertyNotify(_) if full => continue,
            // Of what a program makes up itself only messages are for us.
            e if e.sent_event() && !matches!(e, Event::ClientMessage(_)) => continue,
            Event::XkbBellNotify(bell) => bell,
            Event::DestroyNotify(d) if d.event == root => {
                if recount.send(Req::Recount).is_err() {
                    return;
                }
                continue;
            }
            Event::FocusIn(e) | Event::FocusOut(e)
                if e.detail != NotifyDetail::POINTER
                    && !matches!(e.mode, NotifyMode::GRAB | NotifyMode::UNGRAB) =>
            {
                if recount.send(Req::FocusMoved).is_err() {
                    return;
                }
                continue;
            }
            Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => {
                if recount.send(Req::OutputsChanged).is_err() {
                    return;
                }
                continue;
            }
            Event::ClientMessage(m) if m.type_ == axes.state && m.format == 32 => {
                let (data, now) = (m.data.as_data32(), Instant::now());
                let request = one_axis(axes, m.window, data, now, &mut last_axis);
                if let Some((window, change)) = request
                    && back.send(Back::Maximize(window, change, waits.clone())).is_err()
                {
                    return;
                }
                continue;
            }
            Event::ClientMessage(m) if started.contains(&m.type_) && m.format == 8 => {
                let begins = m.type_ == started[0];
                if let Some(id) = startups.take(begins, m.window, &m.data.as_data8())
                    && back.send(Back::Started(m.window, id, waits.clone())).is_err()
                {
                    return;
                }
                continue;
            }
            Event::ClientMessage(_)
            | Event::DestroyNotify(_)
            | Event::ReparentNotify(_)
            | Event::PropertyNotify(_)
            | Event::DamageNotify(_)
            | Event::XinputRawButtonPress(_) => {
                if recount.send(Req::Tray(event, waits.clone())).is_err() {
                    return;
                }
                continue;
            }
            _ => continue,
        };
        if !rings(&mut last, Instant::now()) {
            continue;
        }
        let window = (bell.window != NONE).then(|| top_of(conn, root, bell.window));
        if back.send(Back::Bell(window)).is_err() {
            return;
        }
    }
}

#[derive(Clone, Copy)]
struct MaxAtoms {
    state: u32,
    vert: u32,
    horz: u32,
}

/// What a `_NET_WM_STATE` request does to a property, by its first word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateChange {
    Remove,
    Add,
    Toggle,
}

/// Smithay's window manager drops a maximize request naming one axis: it acts only on a message
/// naming both. Tools such as xdotool send one message per axis, so one naming the other axis of
/// the same window with the same change within [`AXIS_PAIR_GAP`] (`last`) is the same request and
/// is dropped. A message also naming another state is left to Smithay.
fn one_axis(
    axes: MaxAtoms,
    window: u32,
    data: [u32; 5],
    now: Instant,
    last: &mut Option<(u32, u32, u32, Instant)>,
) -> Option<(u32, StateChange)> {
    let is_axis = |a: u32| a == axes.vert || a == axes.horz;
    let axis = match (data[1], data[2]) {
        (a, 0) | (0, a) if is_axis(a) => a,
        _ => return None,
    };
    let change = match data[0] {
        0 => StateChange::Remove,
        1 => StateChange::Add,
        2 => StateChange::Toggle,
        _ => return None,
    };
    let pairs = last.is_some_and(|(w, a, c, at)| {
        w == window
            && a != axis
            && c == data[0]
            && now.saturating_duration_since(at) < AXIS_PAIR_GAP
    });
    *last = (!pairs).then_some((window, axis, data[0], now));
    (!pairs).then_some((window, change))
}

/// Whether a bell at `now` is passed on, `last` holding the last one that was; records it if so.
fn rings(last: &mut Option<Instant>, now: Instant) -> bool {
    if last.is_some_and(|t| now.saturating_duration_since(t) < BELL_GAP) {
        return false;
    }
    *last = Some(now);
    true
}

/// The child of `root` that holds `window`: the window manager's frame around a toplevel, or
/// `window` itself when it is gone or already at the top.
pub(super) fn top_of(conn: &RustConnection, root: u32, window: u32) -> u32 {
    let mut w = window;
    // The bound stops at a tree deeper than any program builds.
    for _ in 0..16 {
        match conn.query_tree(w).ok().and_then(|c| c.reply().ok()) {
            Some(tree) if tree.parent != root && tree.parent != NONE => w = tree.parent,
            _ => break,
        }
    }
    w
}

/// Without the server (base 0), this connection (`own`) and the owner of `wm_window`.
fn programs(
    clients: impl Iterator<Item = (u32, u32)>,
    own: &[u32],
    wm_window: Option<u32>,
) -> usize {
    clients
        .filter(|&(base, mask)| {
            base != 0 && !own.contains(&base) && wm_window.is_none_or(|w| w & !mask != base)
        })
        .count()
}

#[derive(Default)]
struct IdleClock {
    since: Option<Instant>,
    told: bool,
}

impl IdleClock {
    /// `n` programs are connected at `now`: whether to say the server is idle. Says it once.
    fn note(&mut self, n: usize, now: Instant) -> bool {
        if n > 0 {
            *self = IdleClock::default();
            return false;
        }
        let since = *self.since.get_or_insert(now);
        if self.told || now.duration_since(since) < IDLE_GRACE {
            return false;
        }
        self.told = true;
        true
    }
}

/// The image (width, height, ARGB pixels, repeated) whose width is closest to the preferred size,
/// premultiplied and at most `MAX_CLIENT_ICON` a side. Skips empty ones and a truncated last one.
pub fn best_icon(data: &[u32]) -> Option<IconSource> {
    let mut best: Option<(u32, u32, &[u32])> = None;
    let mut rest = data;
    while let [w, h, tail @ ..] = rest {
        let n = (*w as usize).checked_mul(*h as usize)?;
        if n > tail.len() {
            break;
        }
        let (pixels, next) = tail.split_at(n);
        if n > 0 && closer_to_target(*w as i32, best.map(|b| b.0 as i32)) {
            best = Some((*w, *h, pixels));
        }
        rest = next;
    }
    let (w, h, pixels) = best?;
    let max = MAX_CLIENT_ICON as u32;
    let long = w.max(h);
    if long > max {
        let fit = |side: u32| (side * max / long).max(1);
        return Some(
            Canvas::resample_box_from(w, h, fit(w), fit(h), |x, y| {
                premultiply(pixels[(y * w + x) as usize])
            })
            .into(),
        );
    }
    Some(IconSource {
        width: w,
        height: h,
        pixels: pixels.iter().map(|&p| premultiply(p)).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: u32, h: u32, argb: u32) -> Vec<u32> {
        let mut v = vec![w, h];
        v.extend(std::iter::repeat_n(argb, (w * h) as usize));
        v
    }

    #[test]
    fn the_focus_is_looked_at_soon_a_few_times_a_second_and_then_slowly() {
        let (mut looks, t) = (Looks::default(), Instant::now());
        for _ in 0..FOCUS_LOOKS {
            assert_eq!(looks.next(t), t + FOCUS_BATCH);
            looks.note(t);
        }
        assert_eq!(looks.next(t), t + FOCUS_GAP);
        looks.note(t + FOCUS_GAP);
        let later = t + FOCUS_GAP * 3;
        assert_eq!(looks.next(later), later + FOCUS_BATCH, "the gap has passed");
        assert_eq!(looks.next(t + FOCUS_GAP), t + FOCUS_GAP * 2);
        let calm = t + FOCUS_LOOKS_IN;
        assert_eq!(looks.next(calm), calm + FOCUS_BATCH);
    }

    #[test]
    fn a_bell_inside_the_gap_of_a_passed_on_one_is_dropped() {
        let (mut last, t) = (None, Instant::now());
        assert!(rings(&mut last, t), "the first bell is passed on");
        assert!(!rings(&mut last, t + BELL_GAP / 2), "inside the gap");
        assert!(rings(&mut last, t + BELL_GAP));
        assert!(
            !rings(&mut last, t + BELL_GAP + BELL_GAP / 2),
            "the gap runs from the last bell passed on"
        );
    }

    #[test]
    fn a_maximize_request_naming_one_axis_is_passed_on_once_per_pair() {
        let axes = MaxAtoms { state: 10, vert: 11, horz: 12 };
        let (w, other, fullscreen) = (0x40_0001, 0x40_0002, 13);
        let t = Instant::now();
        let mut last = None;
        let mut ask = |window, data| one_axis(axes, window, data, t, &mut last);
        assert_eq!(
            ask(w, [0, 11, 12, 1, 0]),
            None,
            "both axes in one message are the window manager's"
        );
        assert_eq!(ask(w, [2, 11, 0, 1, 0]), Some((w, StateChange::Toggle)));
        assert_eq!(
            ask(w, [2, 12, 0, 1, 0]),
            None,
            "the other axis right after is the same request"
        );
        assert_eq!(ask(w, [2, 12, 0, 1, 0]), Some((w, StateChange::Toggle)));
        assert_eq!(
            ask(other, [2, 11, 0, 1, 0]),
            Some((other, StateChange::Toggle)),
            "another window's axis is its own request"
        );
        assert_eq!(
            ask(w, [0, 11, 0, 1, 0]),
            Some((w, StateChange::Remove)),
            "a different change is a new request"
        );
        for (window, with_another_state) in [
            (w, [1, fullscreen, 0, 1, 0]),
            (w, [1, fullscreen, 12, 1, 0]),
            (w, [1, 11, fullscreen, 1, 0]),
            (other, [1, fullscreen, 0, 1, 0]),
        ] {
            assert_eq!(ask(window, with_another_state), None, "{with_another_state:?}");
        }
        assert_eq!(ask(w, [0, 12, 0, 1, 0]), None, "still the same request after them");
    }

    #[test]
    fn a_one_axis_request_long_after_the_other_axis_is_a_new_request() {
        let axes = MaxAtoms { state: 10, vert: 11, horz: 12 };
        let w = 0x40_0001;
        let t = Instant::now();
        let mut last = None;
        let mut ask = |data, at| one_axis(axes, w, data, at, &mut last);
        assert_eq!(ask([2, 11, 0, 1, 0], t), Some((w, StateChange::Toggle)));
        assert_eq!(
            ask([2, 12, 0, 1, 0], t + AXIS_PAIR_GAP / 2),
            None,
            "inside the gap: the same request"
        );
        assert_eq!(ask([2, 11, 0, 1, 0], t + AXIS_PAIR_GAP), Some((w, StateChange::Toggle)));
        assert_eq!(
            ask([2, 12, 0, 1, 0], t + 3 * AXIS_PAIR_GAP),
            Some((w, StateChange::Toggle)),
            "past the gap: a request of its own"
        );
    }

    #[test]
    fn the_server_its_own_and_the_window_managers_connections_are_not_programs() {
        let mask = 0x001f_ffff;
        let server = (0, mask);
        let own = (0x0040_0000, mask);
        let census = (0x0080_0000, mask);
        let wm = (0x0020_0000, mask);
        let xterm = (0x0060_0000, mask);
        let wm_window = Some(0x0020_0001);
        let ours = [own.0, census.0];
        let n = |c: &[(u32, u32)]| programs(c.iter().copied(), &ours, wm_window);
        assert_eq!(n(&[server, own, census, wm]), 0);
        assert_eq!(n(&[server, own, census, wm, xterm]), 1);
        assert_eq!(
            programs([server, own, wm].into_iter(), &ours, None),
            1,
            "with no check window, the window manager counts and the server stays up"
        );
    }

    #[test]
    fn the_server_is_idle_once_no_program_has_been_connected_for_the_grace() {
        let t = Instant::now();
        let s = |secs| t + Duration::from_secs(secs);
        let mut clock = IdleClock::default();
        assert!(!clock.note(1, t));
        assert!(!clock.note(0, s(2)), "the last program just went");
        assert!(!clock.note(0, s(11)), "9 s without one");
        assert!(clock.note(0, s(12)), "10 s without one");
        assert!(!clock.note(0, s(14)), "said once");
        assert!(!clock.note(1, s(15)), "a program came back");
        assert!(!clock.note(0, s(16)));
        assert!(!clock.note(0, s(25)), "the grace starts over");
        assert!(clock.note(0, s(26)));
    }

    #[test]
    fn the_icon_closest_to_32_px_wins() {
        let mut data = image(16, 16, 0xff00_00ff);
        data.extend(image(32, 32, 0xff00_ff00));
        data.extend(image(48, 48, 0xffff_0000));
        let icon = best_icon(&data).expect("an icon");
        assert_eq!((icon.width, icon.height), (32, 32));
        assert_eq!(icon.pixels[0], 0xff00_ff00);
    }

    #[test]
    fn icon_pixels_are_premultiplied() {
        let icon = best_icon(&image(1, 1, 0x80ff_ffff)).expect("an icon");
        assert_eq!(icon.pixels, [premultiply(0x80ff_ffff)]);
        assert_ne!(icon.pixels[0], 0x80ff_ffff);
    }

    #[test]
    fn a_window_whose_one_icon_is_large_wears_it_scaled_down() {
        let icon = best_icon(&image(688, 344, 0xff11_2233)).expect("an icon");
        assert_eq!((icon.width, icon.height), (512, 256));
        assert_eq!(icon.pixels.len(), 512 * 256);
        assert!(icon.pixels.iter().all(|p| *p == 0xff11_2233));
        let mut data = image(688, 688, 0xff00_00ff);
        data.extend(image(48, 48, 0xff00_ff00));
        assert_eq!(best_icon(&data).expect("the 48 px icon").width, 48);
    }

    #[test]
    fn a_truncated_or_empty_icon_is_skipped() {
        let mut data = image(16, 16, 0xff00_00ff);
        data.extend([64, 64, 0, 0]);
        let icon = best_icon(&data).expect("the 16 px icon");
        assert_eq!(icon.width, 16);
        assert!(best_icon(&[]).is_none());
        assert!(best_icon(&[0, 0]).is_none());
        assert!(best_icon(&[u32::MAX, u32::MAX, 1]).is_none());
    }
}
