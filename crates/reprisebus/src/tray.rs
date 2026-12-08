//! The compositor's own tray calls on the session bus: Customize..., Identify, screen saver Preview, Forget Positions, tablet pads, the programs that sent notifications, the window icon a sound program borrows, which windows stopped answering, reprise-power's critical battery turn-off, Software Updates' Restart Now, the Screen Recorder, Magnifier and Screenshot entries, Task Manager's Log Off and Disconnect, and the programs Explorer opens.

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

pub const NAME: &str = "org.reprise.Tray";
pub const PATH: &str = "/org/reprise/Tray";
pub const INTERFACE: &str = "org.reprise.Tray";

/// The interface a Reprise program's tray item serves next to `org.kde.StatusNotifierItem`.
pub const ITEM_INTERFACE: &str = "org.reprise.TrayItem";

/// Ask the compositor to open the tray's Customize dialog. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn customize() -> zbus::Result<()> {
    let conn = crate::session()?;
    crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "Customize", &()))?;
    Ok(())
}

/// Ask the compositor to turn the computer off for a critical battery: it asks programs to close, ends what is left after a few seconds, and runs `[power] poweroff`. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn critical_turn_off() -> zbus::Result<()> {
    let conn = crate::session()?;
    crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "CriticalTurnOff", &()))?;
    Ok(())
}

/// Ask the compositor to restart the computer as Start's Restart does: programs are asked to close,
/// so their save prompts come up, and the session-end prompt can still cancel it. Blocks for at
/// most [`crate::METHOD_TIMEOUT`].
pub fn restart() -> zbus::Result<()> {
    let conn = crate::session()?;
    crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "Restart", &()))?;
    Ok(())
}

/// Ask the compositor running in logind session `session` to log off as Start's Log Off does:
/// programs are asked to close, so their save prompts come up. False when it does not: the
/// desktop is locked, or the name's owner runs in another session of the user. Blocks for at
/// most [`crate::METHOD_TIMEOUT`].
pub fn log_off(session: &str) -> zbus::Result<bool> {
    own_session_call("LogOff", session)
}

/// Ask the compositor running in logind session `session` to leave it running and show the
/// login screen: Disconnect for a remote viewer, Switch User at the computer. False when it does
/// not: the desktop is locked or has no login screen, or the name's owner runs in another
/// session. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn disconnect(session: &str) -> zbus::Result<bool> {
    own_session_call("Disconnect", session)
}

fn own_session_call(method: &str, session: &str) -> zbus::Result<bool> {
    let conn = crate::session()?;
    let body = (session,);
    let call = conn.call_method(Some(NAME), PATH, Some(INTERFACE), method, &body);
    crate::wait(call)?.body().deserialize()
}

/// Ask the compositor to open Task Manager's Create New Task box over the calling process's window.
/// Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn show_run() -> zbus::Result<()> {
    let conn = crate::session()?;
    crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "ShowRun", &()))?;
    Ok(())
}

/// Ask the compositor to empty the Recycle Bin, with its usual question first. Blocks for at most
/// [`crate::METHOD_TIMEOUT`].
pub fn empty_recycle_bin() -> zbus::Result<()> {
    let conn = crate::session()?;
    crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "EmptyRecycleBin", &()))?;
    Ok(())
}

/// Ask this display's compositor ([`this_session_call`]) to start a recording of the screen under
/// the pointer, or to stop the one running.
pub fn toggle_screen_recording() -> Result<(), String> {
    this_session_call("ToggleScreenRecording", "no recording started or stopped")
}

/// Ask this display's compositor to turn the magnifier on at 2x around the pointer, or off.
pub fn toggle_magnifier() -> Result<(), String> {
    this_session_call("ToggleMagnifier", "the desktop is locked")
}

/// Ask this display's compositor to open the screenshot picker.
pub fn show_screenshot_picker() -> Result<(), String> {
    this_session_call("ShowScreenshotPicker", "the desktop is locked")
}

/// Calls `method` with the logind session's id on the compositor whose display (`WAYLAND_DISPLAY`)
/// this process was started on, reached by its unique name: the shared [`NAME`] may be held by
/// another Reprise desktop of the user. An error too when the compositor did nothing, saying
/// `refused`, or when the session is not its own. Blocks for at most
/// [`crate::METHOD_TIMEOUT`] a call.
fn this_session_call(method: &str, refused: &str) -> Result<(), String> {
    let pid = display_compositor()?;
    let session = crate::netagent::session(Some(pid));
    let conn = crate::session().map_err(|e| e.to_string())?;
    let owner = crate::wait(compositor_name(&conn, &session, pid))?;
    let body = (session.as_str(),);
    let call = conn.call_method(Some(owner.as_str()), PATH, Some(INTERFACE), method, &body);
    let reply = crate::wait(call).map_err(|e| e.to_string())?;
    let done: bool = reply.body().deserialize().map_err(|e| e.to_string())?;
    match done {
        true => Ok(()),
        false => Err(format!(
            "{refused}, or session {session:?} is not the compositor's"
        )),
    }
}

/// The unique name of compositor `pid` on the bus: the owner of session `session`'s
/// [`crate::view::name`], else of [`NAME`], whichever is that process's ([`crate::view::owner`]).
/// A nested or TTY session has no view name.
async fn compositor_name(
    conn: &zbus::Connection,
    session: &str,
    pid: u32,
) -> Result<String, String> {
    let names = crate::view::name(session)
        .into_iter()
        .chain([NAME.to_string()]);
    for name in names {
        if let Ok(owner) = crate::view::owner(conn, &name, pid).await {
            return Ok(owner);
        }
    }
    Err(format!(
        "the compositor (pid {pid}) is not on the session bus"
    ))
}

/// The pid of the compositor serving `WAYLAND_DISPLAY`, read off a connection to its socket. A
/// relative name needs `XDG_RUNTIME_DIR`, as libwayland's clients do.
fn display_compositor() -> Result<u32, String> {
    let display = PathBuf::from(std::env::var_os("WAYLAND_DISPLAY").ok_or("no WAYLAND_DISPLAY")?);
    let path = match std::env::var_os("XDG_RUNTIME_DIR") {
        _ if display.is_absolute() => display,
        Some(dir) => PathBuf::from(dir).join(&display),
        None => return Err("no XDG_RUNTIME_DIR".into()),
    };
    let socket = std::os::unix::net::UnixStream::connect(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    crate::pidfd::peer_pid(&socket).map_err(|e| format!("the compositor's credentials: {e}"))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pad {
    /// The device name, as `[[tablet_pads]] name` globs match it.
    pub name: String,
    pub buttons: u32,
    pub rings: u32,
    pub strips: u32,
    pub dials: u32,
    /// The pad keys it has, by the names a `keys` table uses
    /// ("controlpanel").
    pub keys: Vec<String>,
}

/// A [`Pad`] as `TabletPads` sends it.
pub type PadWire = (String, u32, u32, u32, u32, Vec<String>);

impl Pad {
    pub fn wire(&self) -> PadWire {
        (
            self.name.clone(),
            self.buttons,
            self.rings,
            self.strips,
            self.dials,
            self.keys.clone(),
        )
    }

    pub fn from_wire((name, buttons, rings, strips, dials, keys): PadWire) -> Pad {
        Pad {
            name,
            buttons,
            rings,
            strips,
            dials,
            keys,
        }
    }
}

/// The tablet pads connected now, in the order they came. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn tablet_pads() -> zbus::Result<Vec<Pad>> {
    let conn = crate::session()?;
    let reply =
        crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "TabletPads", &()))?;
    let list: Vec<PadWire> = reply.body().deserialize()?;
    Ok(list.into_iter().map(Pad::from_wire).collect())
}

/// The programs that sent notifications this session, as (key, name): the key is what
/// `[notifications] no_balloons` and `no_sounds` list. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn notification_programs() -> zbus::Result<Vec<(String, String)>> {
    let conn = crate::session()?;
    let reply = crate::wait(conn.call_method(
        Some(NAME),
        PATH,
        Some(INTERFACE),
        "NotificationPrograms",
        &(),
    ))?;
    reply.body().deserialize()
}

/// Ask the compositor to show each output's number, big in its middle for 2 s. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn identify(outputs: &[String]) -> zbus::Result<()> {
    let conn = crate::session()?;
    crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "Identify", &(outputs,)))?;
    Ok(())
}

/// Make output `output` the primary one, saved in the connected monitors' layout. False when
/// no shown output has that name. Answers once the layout is on disk; blocks for at most
/// [`crate::METHOD_TIMEOUT`].
pub fn set_primary(output: &str) -> zbus::Result<bool> {
    let conn = crate::session()?;
    let reply =
        crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "SetPrimary", &(output,)))?;
    reply.body().deserialize()
}

/// Ask the compositor to forget where every program's windows were closed, on every set of screens. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn forget_window_frames() -> zbus::Result<()> {
    let conn = crate::session()?;
    crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "ForgetWindowFrames", &()))?;
    Ok(())
}

/// Ask the compositor to reread where windows and file dialogs open (`windows.toml`,
/// `filedialog.toml`), after Settings imported them. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn reload_remembered() -> zbus::Result<()> {
    let conn = crate::session()?;
    crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "ReloadRemembered", &()))?;
    Ok(())
}

/// A trusted activation token for a window opened for bus peer `caller` while its process holds
/// the keyboard. Ask before replying to the caller: the compositor reads it through the bus.
pub async fn activation_for(conn: &zbus::Connection, caller: &str) -> Option<String> {
    let reply = conn
        .call_method(
            Some(NAME),
            PATH,
            Some(INTERFACE),
            "ActivationFor",
            &(caller,),
        )
        .await
        .inspect_err(|e| log::info!("no activation for {caller}: {e}"))
        .ok()?;
    let token: String = reply.body().deserialize().ok()?;
    Some(token).filter(|t| !t.is_empty())
}

/// Ask the windows of the processes `pids` (host pids) to close, as their X button does but with
/// no End Program for one not answering, and return how many were asked: Task Manager's End Task,
/// which offers End Now itself. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn close_windows(pids: &[i32]) -> zbus::Result<u32> {
    windows_call("CloseWindows", pids)
}

/// What Task Manager does to one window it lists, by [`AppWindow::id`]: two windows may share an
/// app id and a title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAct {
    /// Switch To: focus and raise it, restoring it when minimized.
    Activate,
    Minimize,
    Maximize,
    /// Ask it to close, as its X button does: one not answering gets the compositor's End
    /// Program.
    Close,
    /// End Task on one window whose process Task Manager offers End Now for: [`WindowAct::Close`]
    /// with no End Program.
    EndTask,
}

impl WindowAct {
    /// Its `org.reprise.Tray` method, which takes the window's id.
    pub fn method(self) -> &'static str {
        match self {
            WindowAct::Activate => "ActivateWindow",
            WindowAct::Minimize => "MinimizeWindow",
            WindowAct::Maximize => "MaximizeWindow",
            WindowAct::Close => "CloseWindow",
            WindowAct::EndTask => "EndTaskWindow",
        }
    }
}

/// Do `act` to the window the compositor lists as `id` ([`AppWindow::id`]). False when no such
/// window is mapped. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn window_act(id: u64, act: WindowAct) -> zbus::Result<bool> {
    let conn = crate::session()?;
    let reply =
        crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), act.method(), &(id,)))?;
    reply.body().deserialize()
}

/// Every mapped window: Task Manager lists a program while it shows one, and a row for each
/// window with a task button. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn windows_by_app() -> zbus::Result<Vec<AppWindow>> {
    let conn = crate::session()?;
    let reply =
        crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), "TaskWindows", &()))?;
    task_windows(&reply)
}

/// A `TaskWindows` reply, also from a compositor older than [`AppWindow::owner`], which reads as
/// no window owning another.
fn task_windows(reply: &zbus::Message) -> zbus::Result<Vec<AppWindow>> {
    let body = reply.body();
    body.deserialize().or_else(|e| {
        let old: Vec<(u64, String, u32, String, bool)> = body.deserialize().map_err(|_| e)?;
        Ok((old.into_iter())
            .map(|(id, app_id, pid, title, button)| AppWindow {
                id,
                app_id,
                pid,
                title,
                button,
                owner: 0,
            })
            .collect())
    })
}

fn windows_call(method: &str, pids: &[i32]) -> zbus::Result<u32> {
    let conn = crate::session()?;
    let reply = crate::wait(conn.call_method(Some(NAME), PATH, Some(INTERFACE), method, &(pids,)))?;
    reply.body().deserialize()
}

/// The icon of the window a program plays sound from, as `WindowIcon` finds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowIcon {
    /// A theme icon name, or an icon file's absolute path.
    Named(String),
    /// The window's own icon at its native size, rows of premultiplied ARGB.
    Pixels {
        width: u32,
        height: u32,
        pixels: Vec<u32>,
    },
}

/// What `WindowIcon` answers: (name, width, height, pixels), a name for [`WindowIcon::Named`],
/// else the pixels; all empty when no window matches.
pub type WindowIconWire = (String, u32, u32, Vec<u32>);

impl WindowIcon {
    pub fn wire(found: Option<WindowIcon>) -> WindowIconWire {
        match found {
            None => (String::new(), 0, 0, Vec::new()),
            Some(WindowIcon::Named(n)) => (n, 0, 0, Vec::new()),
            Some(WindowIcon::Pixels {
                width,
                height,
                pixels,
            }) => (String::new(), width, height, pixels),
        }
    }

    pub fn from_wire((name, width, height, pixels): WindowIconWire) -> Option<WindowIcon> {
        if !name.is_empty() {
            return Some(WindowIcon::Named(name));
        }
        let fits =
            width > 0 && height > 0 && pixels.len() as u64 == u64::from(width) * u64::from(height);
        fits.then_some(WindowIcon::Pixels {
            width,
            height,
            pixels,
        })
    }
}

/// The icon of the window whose process is one of `pids` (host pids, best first) or an ancestor
/// of one, else of the window titled `title`. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn window_icon(pids: &[u32], title: &str) -> zbus::Result<Option<WindowIcon>> {
    let conn = crate::session()?;
    let reply = crate::wait(conn.call_method(
        Some(NAME),
        PATH,
        Some(INTERFACE),
        "WindowIcon",
        &(pids, title),
    ))?;
    Ok(WindowIcon::from_wire(reply.body().deserialize()?))
}

/// Ask the compositor to show the screen saver `name` full screen until the next input. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn preview_screen_saver(name: &str) -> zbus::Result<()> {
    let conn = crate::session()?;
    crate::wait(conn.call_method(
        Some(NAME),
        PATH,
        Some(INTERFACE),
        "PreviewScreenSaver",
        &(name,),
    ))?;
    Ok(())
}

/// A window not answering pings, as `WatchResponding` and `NotRespondingChanged` name it: its
/// app id and its client's pid, 0 when unknown.
pub type Hung = (String, u32);

/// A mapped window, as `TaskWindows` names it.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, zbus::zvariant::Type,
)]
pub struct AppWindow {
    /// The compositor's id for it, unique for the session.
    pub id: u64,
    pub app_id: String,
    /// Its client's pid, 0 when unknown.
    pub pid: u32,
    pub title: String,
    /// It has a task button: Applications lists it as a row.
    pub button: bool,
    /// The window that owns it, whatever that one's client (a box's or a portal file chooser's
    /// parent); 0 for none.
    pub owner: u64,
}

/// Call `changed` from a thread of its own with the windows not answering pings: once when the
/// watch starts, then on each change. While the watch runs, the compositor pings every window
/// every few seconds. A session without Reprise gets no calls.
pub fn watch_responding(mut changed: impl FnMut(Vec<Hung>) + Send + 'static) {
    let run = move || {
        if let Err(e) = follow_responding(&mut changed) {
            log::info!("not responding: {e}; every program reads as running");
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("responding".into())
        .spawn(run)
    {
        log::warn!("not responding thread: {e}");
    }
}

fn follow_responding(changed: &mut impl FnMut(Vec<Hung>)) -> zbus::Result<()> {
    let conn = crate::session()?;
    let proxy: zbus::Proxy = crate::wait(
        zbus::proxy::Builder::new(&conn)
            .destination(NAME)
            .path(PATH)
            .interface(INTERFACE)
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build(),
    )?;
    // Subscribed before the first read, so a change in between is not lost.
    let signals = crate::wait(proxy.receive_signal("NotRespondingChanged"))?;
    changed(crate::wait(proxy.call("WatchResponding", &()))?);
    for msg in crate::blocking_iter(signals) {
        if let Ok(hung) = msg.body().deserialize::<Vec<Hung>>() {
            changed(hung);
        }
    }
    Ok(())
}

/// A start Explorer asks Reprise to make (`Launch`): `argv` in folder `dir` (Reprise's own when
/// None), in app `app`'s scope. With `entry`, `app` is a desktop entry whose running copy may take
/// the start over D-Bus ([`crate::application::activate`]). `by_key`: a key asked for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Start {
    pub argv: Vec<OsString>,
    pub dir: Option<PathBuf>,
    pub app: Option<String>,
    pub entry: bool,
    pub by_key: bool,
}

/// [`Start`] on the wire: the command line and folder as bytes, an empty folder or app for none.
pub type StartWire = (Vec<Vec<u8>>, Vec<u8>, String, bool, bool);

/// `Launch`'s answer: 0 once the program started or its running copy took the start, else the
/// exec's errno (-1 for an error with none) and the error's text.
pub type StartedWire = (i32, String);

impl Start {
    pub fn wire(&self) -> StartWire {
        let bytes = |s: &std::ffi::OsStr| s.as_bytes().to_vec();
        (
            self.argv.iter().map(|a| bytes(a)).collect(),
            self.dir
                .as_deref()
                .map_or_else(Vec::new, |d| bytes(d.as_os_str())),
            self.app.clone().unwrap_or_default(),
            self.entry,
            self.by_key,
        )
    }

    pub fn from_wire((argv, dir, app, entry, by_key): StartWire) -> Start {
        Start {
            argv: argv.into_iter().map(OsString::from_vec).collect(),
            dir: (!dir.is_empty()).then(|| PathBuf::from(OsString::from_vec(dir))),
            app: (!app.is_empty()).then_some(app),
            entry,
            by_key,
        }
    }
}

pub fn started_wire(started: &std::io::Result<()>) -> StartedWire {
    match started {
        Ok(()) => (0, String::new()),
        Err(e) => (e.raw_os_error().unwrap_or(-1), e.to_string()),
    }
}

pub fn started_from_wire((errno, text): StartedWire) -> std::io::Result<()> {
    match errno {
        0 => Ok(()),
        e if e > 0 => Err(std::io::Error::from_raw_os_error(e)),
        _ => Err(std::io::Error::other(text)),
    }
}

/// How long `Launch` is waited for: the start waits on the program's mount and its app scope.
pub const LAUNCH_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Asks Reprise to make `start` (docs/security.md "Focus"); blocks. None when Reprise did not take
/// it, so the caller starts it; no answer is `ETIMEDOUT`, another failure counts as started.
pub fn launch(start: &Start) -> Option<std::io::Result<()>> {
    let conn = (crate::session())
        .inspect_err(|e| log::info!("no session bus to ask Reprise for a start: {e}"))
        .ok()?;
    crate::wait(launch_on(&conn, start, LAUNCH_WAIT))
}

async fn launch_on(
    conn: &zbus::Connection,
    start: &Start,
    wait: std::time::Duration,
) -> Option<std::io::Result<()>> {
    let proxy = (tray_proxy(conn).await)
        .inspect_err(|e| log::info!("no proxy to ask Reprise for a start: {e}"))
        .ok()?;
    // call_with_flags skips the connection's method timeout, which LAUNCH_WAIT replaces.
    let flags = zbus::proxy::MethodFlags::NO_AUTO_START;
    let body = start.wire();
    let call = proxy.call_with_flags::<_, _, StartedWire>("Launch", flags, &body);
    match crate::within(wait, call).await {
        Ok(started) => Some(started.map_or(Ok(()), started_from_wire)),
        Err(e) if not_taken(&e) => {
            static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            match TOLD.swap(true, std::sync::atomic::Ordering::Relaxed) {
                false => log::warn!("Reprise did not take a start, so starts go on their own: {e}"),
                true => log::info!("Reprise did not take the start: {e}"),
            }
            None
        }
        Err(zbus::Error::InputOutput(e)) if e.kind() == std::io::ErrorKind::TimedOut => {
            log::warn!("no answer from Reprise to a start within {wait:?}");
            Some(Err(std::io::Error::from_raw_os_error(libc::ETIMEDOUT)))
        }
        Err(e) => {
            log::warn!("no answer from Reprise to a start: {e}; taken as started");
            Some(Ok(()))
        }
    }
}

async fn tray_proxy(conn: &zbus::Connection) -> zbus::Result<zbus::Proxy<'static>> {
    zbus::proxy::Builder::<zbus::Proxy>::new(conn)
        .destination(NAME)
        .path(PATH)
        .interface(INTERFACE)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

/// Whether error reply `e` proves Reprise made no start: no Reprise on the bus, or a refusal.
fn not_taken(e: &zbus::Error) -> bool {
    const REFUSED: [&str; 2] = [
        "org.freedesktop.DBus.Error.AccessDenied",
        "org.freedesktop.DBus.Error.InvalidArgs",
    ];
    crate::error::name(e).is_some_and(|n| REFUSED.contains(&n.as_str()))
        || crate::application::nothing_took(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Type;

    #[test]
    fn the_compositor_is_reached_by_its_sessions_view_name_else_the_tray_name_when_it_owns_them() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (us, viewer, tray) = (connect(), connect(), connect());
        let unique = |c: &zbus::Connection| c.unique_name().unwrap().to_string();
        let me = std::process::id();
        zbus::block_on(async {
            viewer.request_name("reprise.view.session7").await.unwrap();
            tray.request_name(NAME).await.unwrap();
            assert_eq!(
                compositor_name(&us, "7", me).await,
                Ok(unique(&viewer)),
                "the session's view name first"
            );
            assert_eq!(
                compositor_name(&us, "8", me).await,
                Ok(unique(&tray)),
                "the tray name for a session with no view name"
            );
            assert!(
                compositor_name(&us, "7", 1).await.is_err(),
                "names another process holds reach nobody"
            );
        });
    }

    #[test]
    fn a_pad_crosses_the_bus_with_its_dials_and_keys() {
        assert_eq!(PadWire::SIGNATURE.to_string(), "(suuuuas)");
        let pad = Pad {
            name: "Wacom Intuos Pro M Pad".into(),
            buttons: 9,
            rings: 1,
            strips: 0,
            dials: 2,
            keys: vec!["controlpanel".into(), "onscreen_keyboard".into()],
        };
        assert_eq!(Pad::from_wire(pad.wire()), pad);
    }

    #[test]
    fn task_windows_reads_a_reply_without_owners_as_owning_none() {
        let window = AppWindow {
            id: 3,
            app_id: "org.kde.ark".into(),
            pid: 41,
            title: "notes.zip - Ark".into(),
            button: true,
            owner: 7,
        };
        let call = || zbus::Message::method_call("/", "TaskWindows");
        let new = call().build(&(vec![window.clone()],)).unwrap();
        assert_eq!(task_windows(&new).unwrap(), std::slice::from_ref(&window));
        let old = (call().build(&(vec![(3u64, "org.kde.ark", 41u32, "notes.zip - Ark", true)],)))
            .unwrap();
        assert_eq!(
            task_windows(&old).unwrap(),
            [AppWindow { owner: 0, ..window }]
        );
        let other = call().build(&(vec![1u32],)).unwrap();
        assert!(task_windows(&other).is_err());
    }

    #[test]
    fn a_start_crosses_the_bus_with_its_bytes_and_its_errno() {
        use std::os::unix::ffi::OsStringExt;
        let start = Start {
            argv: vec![
                "reprise-notepad".into(),
                OsString::from_vec(b"/tmp/a\xff.txt".to_vec()),
            ],
            dir: Some(PathBuf::from("/srv/share")),
            app: Some("reprise-notepad".into()),
            entry: true,
            by_key: true,
        };
        assert_eq!(Start::from_wire(start.wire()), start);
        let bare = Start {
            argv: vec!["true".into()],
            ..Start::default()
        };
        assert_eq!(Start::from_wire(bare.wire()), bare, "no folder, no app");
        let missing = std::io::Error::from_raw_os_error(libc::ENOENT);
        let back = started_from_wire(started_wire(&Err(missing)));
        assert_eq!(back.unwrap_err().raw_os_error(), Some(libc::ENOENT));
        let other = started_from_wire(started_wire(&Err(std::io::Error::other("no thread"))));
        assert_eq!(other.unwrap_err().to_string(), "no thread");
        assert!(started_from_wire(started_wire(&Ok(()))).is_ok());
    }

    /// A stand-in for Reprise's `Launch`, answering as `answer` says.
    struct FakeTray {
        answer: fn() -> zbus::fdo::Result<StartedWire>,
    }

    #[zbus::interface(name = "org.reprise.Tray")]
    impl FakeTray {
        fn launch(
            &self,
            _argv: Vec<Vec<u8>>,
            _dir: Vec<u8>,
            _app: String,
            _entry: bool,
            _by_key: bool,
        ) -> zbus::fdo::Result<StartedWire> {
            (self.answer)()
        }
    }

    /// A stand-in for a Reprise from before `Launch`.
    struct OlderTray;

    #[zbus::interface(name = "org.reprise.Tray")]
    impl OlderTray {
        fn activation_for(&self, _caller: String) -> String {
            String::new()
        }
    }

    /// A stand-in for a Reprise whose start hangs on a mount that stopped answering.
    struct HungTray;

    #[zbus::interface(name = "org.reprise.Tray")]
    impl HungTray {
        async fn launch(
            &self,
            _argv: Vec<Vec<u8>>,
            _dir: Vec<u8>,
            _app: String,
            _entry: bool,
            _by_key: bool,
        ) -> StartedWire {
            async_io::Timer::after(std::time::Duration::from_secs(5)).await;
            (0, String::new())
        }
    }

    #[test]
    fn a_start_reprise_does_not_answer_in_time_is_timed_out() {
        let Some(bus) = crate::testbus::bus_with_no_services() else {
            return;
        };
        let start = Start {
            argv: vec!["true".into()],
            ..Start::default()
        };
        let got = zbus::block_on(async {
            let caller = crate::testbus::connect(&bus.1).await;
            let tray = crate::testbus::connect(&bus.1).await;
            crate::testbus::serve(&tray, PATH, HungTray).await;
            tray.request_name(NAME).await.unwrap();
            let wait = std::time::Duration::from_millis(200);
            launch_on(&caller, &start, wait).await
        });
        let e = got.expect("answered").expect_err("not started");
        assert_eq!(e.raw_os_error(), Some(libc::ETIMEDOUT));
    }

    #[derive(Debug, PartialEq)]
    enum Got {
        NotTaken,
        Started,
        Failed(i32),
    }

    /// What [`launch_on`] makes of `answer`, or of no Reprise on the bus when None; None when
    /// no bus daemon runs here.
    fn launched(answer: Option<fn() -> zbus::fdo::Result<StartedWire>>) -> Option<Got> {
        let bus = crate::testbus::bus_with_no_services()?;
        let start = Start {
            argv: vec!["true".into()],
            ..Start::default()
        };
        let got = zbus::block_on(async {
            let caller = crate::testbus::connect(&bus.1).await;
            let _tray = match answer {
                Some(answer) => {
                    let tray = crate::testbus::connect(&bus.1).await;
                    crate::testbus::serve(&tray, PATH, FakeTray { answer }).await;
                    tray.request_name(NAME).await.unwrap();
                    Some(tray)
                }
                None => None,
            };
            launch_on(&caller, &start, LAUNCH_WAIT).await
        });
        Some(match got {
            None => Got::NotTaken,
            Some(Ok(())) => Got::Started,
            Some(Err(e)) => Got::Failed(e.raw_os_error().unwrap_or(-1)),
        })
    }

    #[test]
    fn a_start_reprise_did_not_take_falls_back_to_the_caller() {
        let Some(none) = launched(None) else {
            return;
        };
        assert_eq!(none, Got::NotTaken, "no Reprise on the bus");
        let refused = || Err(zbus::fdo::Error::AccessDenied("not Explorer".into()));
        assert_eq!(launched(Some(refused)), Some(Got::NotTaken), "a refusal");
    }

    #[test]
    fn a_start_asked_before_reprise_takes_its_name_falls_back_and_the_next_goes_to_reprise() {
        let Some(bus) = crate::testbus::bus_with_no_services() else {
            return;
        };
        let start = Start {
            argv: vec!["true".into()],
            ..Start::default()
        };
        zbus::block_on(async {
            let caller = crate::testbus::connect(&bus.1).await;
            assert!(
                launch_on(&caller, &start, LAUNCH_WAIT).await.is_none(),
                "no owner yet"
            );
            let tray = crate::testbus::connect(&bus.1).await;
            let answer = || Ok((0, String::new()));
            crate::testbus::serve(&tray, PATH, FakeTray { answer }).await;
            tray.request_name(NAME).await.unwrap();
            assert!(matches!(
                launch_on(&caller, &start, LAUNCH_WAIT).await,
                Some(Ok(()))
            ));
        });
    }

    #[test]
    fn a_reprise_without_launch_leaves_the_start_to_the_caller() {
        let Some(bus) = crate::testbus::bus_with_no_services() else {
            return;
        };
        let start = Start {
            argv: vec!["true".into()],
            ..Start::default()
        };
        zbus::block_on(async {
            let caller = crate::testbus::connect(&bus.1).await;
            let tray = crate::testbus::connect(&bus.1).await;
            crate::testbus::serve(&tray, PATH, OlderTray).await;
            tray.request_name(NAME).await.unwrap();
            assert!(launch_on(&caller, &start, LAUNCH_WAIT).await.is_none());
        });
    }

    #[test]
    fn a_start_reprise_answered_is_its_answer() {
        let Some(started) = launched(Some(|| Ok((0, String::new())))) else {
            return;
        };
        assert_eq!(started, Got::Started);
        let missing = || Ok((libc::ENOENT, "No such file or directory".into()));
        assert_eq!(launched(Some(missing)), Some(Got::Failed(libc::ENOENT)));
        let failed = || Err(zbus::fdo::Error::Failed("the compositor stopped".into()));
        assert_eq!(
            launched(Some(failed)),
            Some(Got::Started),
            "an answer that may still come is taken as a start, never made twice"
        );
    }

    #[test]
    fn a_window_icon_crosses_the_bus_as_a_name_or_pixels() {
        assert_eq!(WindowIconWire::SIGNATURE.to_string(), "(suuau)");
        for icon in [
            None,
            Some(WindowIcon::Named("brave-origin".into())),
            Some(WindowIcon::Pixels {
                width: 2,
                height: 1,
                pixels: vec![0xff00_0000, 0x8080_8080],
            }),
        ] {
            assert_eq!(WindowIcon::from_wire(WindowIcon::wire(icon.clone())), icon);
        }
        assert_eq!(
            WindowIcon::from_wire((String::new(), 2, 2, vec![0])),
            None,
            "pixels short of width by height"
        );
    }
}
