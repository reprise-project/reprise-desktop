//! The sandbox filter: which globals a client may see and bind, by its security context and what
//! its process shows (docs/security.md, "Sandboxed programs").

use reprisebus::peer::{AppIdentity, Placement, placement};
use reprisebus::pidfd;
use reprisefs::apps::AppId;
use reprisefs::dropdata::Mark;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::RwLock;

use smithay::{
    reexports::wayland_server::{Client, Resource},
    wayland::security_context::{
        SecurityContext, SecurityContextHandler, SecurityContextListenerSource,
        SecurityContextState,
    },
};

use crate::compositor::{ClientState, State};

/// Hidden from sandboxed clients. These globals read the screen, the clipboard, other windows, typed
/// keys or when the user is at the computer, inject input, reshape or recolour the desktop, keep a
/// window over the others (and so over a permission prompt), or name what a program starts with at
/// the next login. The portal reaches the rest on the sandbox's behalf.
pub const PRIVILEGED_GLOBALS: &[&str] = &[
    "reprise_input_v1",
    "zwlr_screencopy_manager_v1",
    "ext_image_copy_capture_manager_v1",
    "ext_output_image_capture_source_manager_v1",
    "ext_foreign_toplevel_image_capture_source_manager_v1",
    "ext_foreign_toplevel_list_v1",
    "zwlr_foreign_toplevel_manager_v1",
    "ext_workspace_manager_v1",
    "zwlr_layer_shell_v1",
    "zwlr_output_manager_v1",
    "reprise_output_trial_manager_v1",
    "zwlr_output_power_manager_v1",
    "zwlr_data_control_manager_v1",
    "ext_data_control_manager_v1",
    "zwlr_gamma_control_manager_v1",
    "zwp_input_method_manager_v2",
    "zwp_virtual_keyboard_manager_v1",
    "zwlr_virtual_pointer_manager_v1",
    "ext_session_lock_manager_v1",
    "wp_security_context_manager_v1",
    "reprise_window_v1",
    "reprise_focus_v1",
    "ext_idle_notifier_v1",
];

pub fn is_privileged(name: &str) -> bool {
    PRIVILEGED_GLOBALS.contains(&name)
}

/// Only the installed reprise-portal sees it.
const PORTAL_GLOBAL: &str = "reprise_input_v1";

/// `[clipboard] trusted_apps` opens these to the sandboxed apps it names. A password manager in
/// Flatpak copies through them (arboard); its fallback, an X11 selection, is refused while a
/// Wayland window has the focus.
const DATA_CONTROL_GLOBALS: &[&str] =
    &["zwlr_data_control_manager_v1", "ext_data_control_manager_v1"];

/// As Flatpak names itself in its security contexts. Another engine's app id means what that engine
/// says it means, so only Flatpak's is matched against `trusted_apps`.
pub const FLATPAK_ENGINE: &str = "org.flatpak";

/// Only a data control global, and only for a Flatpak app in `trusted`.
pub fn sandbox_may_bind(
    name: &str,
    engine: Option<&str>,
    app_id: Option<&str>,
    trusted: &[String],
) -> bool {
    DATA_CONTROL_GLOBALS.contains(&name)
        && engine == Some(FLATPAK_ENGINE)
        && app_id.is_some_and(|id| !id.is_empty() && trusted.iter().any(|t| t == id))
}

pub fn is_portal_exe(exe: &[u8]) -> bool {
    crate::inputproto::is_installed_exe(exe, "reprise-portal")
}

/// Who opened a sandbox socket, in its own words.
#[derive(Debug, Default, Clone)]
pub struct Sandbox {
    pub engine: Option<String>,
    pub app_id: Option<String>,
}

impl From<&SecurityContext> for Sandbox {
    fn from(c: &SecurityContext) -> Sandbox {
        Sandbox { engine: c.sandbox_engine.clone(), app_id: c.app_id.clone() }
    }
}

/// As the client connected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Process {
    #[default]
    Host,
    /// Its root holds `/.flatpak-info`, which a Flatpak app has even without a security context.
    Flatpak,
    /// It runs in a strict or devmode snap ([`Placement::Snap`]); a classic one is `Host`.
    Snap,
    /// Gone by the time it was inspected, or hiding its root inside a pid namespace.
    Unknown,
}

/// Fixed when the client connects.
#[derive(Debug, Default)]
pub struct ClientSandbox {
    /// Set when it came in on a sandbox's socket (wp-security-context-v1).
    pub context: Option<Sandbox>,
    pub process: Process,
    /// As it connected, the Flatpak app id its scope and `/.flatpak-info` agreed on, or the snap
    /// `<snap>_<app>` its process showed.
    pub app_id: Option<String>,
    /// Names its process only while [`Self::pidfd`] runs.
    pub pid: Option<i32>,
    /// Held from the connect on.
    pub pidfd: Option<OwnedFd>,
    /// As it connected.
    pub comm: Option<String>,
    /// The unit of the app scope it connected from, read while a start waits for its window. A
    /// Chromium program moves to a scope of its own before it maps one.
    pub scope: Option<String>,
}

impl ClientSandbox {
    /// `context` is set when `stream` came in on a sandbox's socket.
    pub fn of_stream(stream: &UnixStream, context: Option<Sandbox>) -> ClientSandbox {
        let pid = smithay::reexports::rustix::net::sockopt::socket_peercred(stream)
            .ok()
            .map(|c| c.pid.as_raw_nonzero().get())
            .filter(|&p| p > 0);
        let pidfd = pidfd::peer(stream).ok();
        let (process, app_id) = match (pid, &pidfd) {
            (Some(p), Some(fd)) => inspect(fd.as_fd(), p),
            _ => (Process::Unknown, None),
        };
        let mut sandbox =
            ClientSandbox { context, process, app_id, pid, pidfd, comm: None, scope: None };
        sandbox.comm = sandbox.read_live(|pid| reprisebus::procfile::comm(format!("/proc/{pid}")));
        if crate::mapfocus::scoped_start_waits() {
            sandbox.scope = sandbox.read_live(|pid| app_scope(pid, "/proc".as_ref()));
        }
        sandbox
    }

    /// None once the process that connected exited: the number may name another process.
    pub fn live_pid(&self) -> Option<i32> {
        self.pid.filter(|_| (self.pidfd.as_ref()).is_some_and(|fd| !crate::hang::exited(fd)))
    }

    /// What `read` finds under `/proc`, kept only when the process still runs after the read.
    pub(crate) fn read_live<T>(&self, read: impl FnOnce(i32) -> Option<T>) -> Option<T> {
        let found = read(self.live_pid()?);
        self.live_pid().and(found)
    }

    pub fn sandboxed(&self) -> bool {
        self.context.is_some() || self.process != Process::Host
    }

    /// The Flatpak app id of its sandbox: its context's when Flatpak opened that, else the one
    /// its scope and `/.flatpak-info` agreed on as it connected.
    pub fn flatpak_app(&self) -> Option<String> {
        (self.context_flatpak_app())
            .or_else(|| self.app_id.clone().filter(|_| self.process == Process::Flatpak))
    }

    /// Its Flatpak app id or snap `<snap>_<app>`.
    fn own_app(&self) -> Option<String> {
        self.context_flatpak_app().or_else(|| self.app_id.clone())
    }

    /// The app id the document portal lends it documents under: a snap's is `snap.<instance name>`.
    pub fn portal_app(&self) -> Option<String> {
        if let Some(app) = self.flatpak_app() {
            return Some(app);
        }
        let snap_app = (self.app_id.as_deref()).filter(|_| self.process == Process::Snap)?;
        // Snap app names hold no `_`, so the last one ends the instance name.
        let (snap, _) = snap_app.rsplit_once('_')?;
        Some(format!("snap.{snap}"))
    }

    /// The app id Flatpak gave the security context it came in on, which the app can't change.
    pub fn context_flatpak_app(&self) -> Option<String> {
        self.context
            .as_ref()
            .filter(|c| c.engine.as_deref() == Some(FLATPAK_ENGINE))
            .and_then(|c| c.app_id.clone())
            .filter(|id| !id.is_empty())
    }

    /// Read afresh from the client's live pid. Same-user code that runs the portal binary itself (a
    /// preload, ptrace) still passes: the check keeps other clients from binding directly, it is no
    /// boundary against the user.
    fn is_portal(&self) -> bool {
        #[cfg(test)]
        if self.pid == Some(TEST_PORTAL_PID) {
            return true;
        }
        self.read_live(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok()).is_some_and(
            |exe| is_portal_exe(std::os::unix::ffi::OsStrExt::as_bytes(exe.as_os_str())),
        )
    }
}

/// The unit of the app scope process `pid` runs in, read under `proc`.
pub fn app_scope(pid: i32, proc: &std::path::Path) -> Option<String> {
    let cgroup = reprisebus::procfile::text(proc.join(format!("{pid}/cgroup"))).ok()?;
    Some(crate::startfail::scope_of(&cgroup)?.file_name()?.to_str()?.to_string())
}

/// What the process shows of a sandbox ([`reprisebus::peer::placement`]), with its Flatpak app id
/// ([`reprisebus::peer::scoped_flatpak_app`]) or snap `<snap>_<app>`.
fn inspect(pidfd: std::os::fd::BorrowedFd<'_>, pid: i32) -> (Process, Option<String>) {
    let proc = std::path::Path::new("/proc");
    match placement(pidfd, pid, proc) {
        Placement::Host { .. } => (Process::Host, None),
        Placement::Flatpak { .. } => {
            (Process::Flatpak, reprisebus::peer::scoped_flatpak_app(pidfd, pid, proc))
        }
        Placement::Snap { app_id } => (Process::Snap, app_id),
        Placement::Unknown => (Process::Unknown, None),
    }
}

/// Where the pid X-Resource recorded at connect places an X client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum X11Client {
    /// Outside any sandbox.
    Host,
    /// A Flatpak or snap process.
    Sandboxed,
    /// No pid (a client over TCP), or one [`placement`] cannot place: exited or a zombie (a
    /// sandbox can fork away from its connection), or in a pid namespace of its own.
    Unplaced,
    /// The compositor's own connections, whose windows any client may name as an owner.
    Ours,
}

/// Read under `proc`; `own` is the compositor's pid.
pub fn x11_client(pid: Option<u32>, own: u32, proc: &std::path::Path) -> X11Client {
    let Some(pid) = pid else {
        return X11Client::Unplaced;
    };
    if pid == own {
        return X11Client::Ours;
    }
    match place_pid(pid, proc) {
        Placement::Host { .. } => X11Client::Host,
        Placement::Flatpak { .. } | Placement::Snap { .. } => X11Client::Sandboxed,
        Placement::Unknown => X11Client::Unplaced,
    }
}

/// Whether X client `pid` is a process outside any sandbox, read under `proc`: what a grant to its
/// window asks, as [`x11_sandbox_app`] is only a name to show.
pub fn x11_host(pid: i32, proc: &std::path::Path) -> bool {
    u32::try_from(pid).is_ok_and(|p| matches!(place_pid(p, proc), Placement::Host { .. }))
}

/// The app X client `pid` runs as, read under `proc`.
pub fn x11_identity(pid: u32, proc: &std::path::Path) -> AppIdentity {
    place_pid(pid, proc).into()
}

/// Read under `proc` through a pidfd opened now.
fn place_pid(pid: u32, proc: &std::path::Path) -> Placement {
    let (Ok(signed), Ok(pidfd)) = (i32::try_from(pid), pidfd::open(pid)) else {
        return Placement::Unknown;
    };
    placement(pidfd.as_fd(), signed, proc)
}

/// Whether a census lets an X11 file copy or drag go unmarked: every X client is a host process
/// or the compositor's, and the claimed `owner` is a host process.
pub fn x11_census_clears(clients: &[X11Client], owner: X11Client) -> bool {
    owner == X11Client::Host
        && (clients.iter()).all(|&c| matches!(c, X11Client::Host | X11Client::Ours))
}

/// The Flatpak app whose scope process `pid` runs in, by [`reprisebus::peer::scoped_flatpak_app`]
/// under `proc`. `pid` is the one the X server recorded at connect and the pidfd is taken now,
/// so a pid reused since names the process holding it now.
pub fn x11_owner_app(pid: u32, proc: &std::path::Path) -> Option<String> {
    let signed = i32::try_from(pid).ok().filter(|&p| p > 0)?;
    let pidfd = pidfd::open(pid).ok()?;
    reprisebus::peer::scoped_flatpak_app(pidfd.as_fd(), signed, proc)
}

/// For a client in a Flatpak or a snap, read under `proc` ([`reprisebus::peer::unit_app`]).
pub fn x11_sandbox_app(
    pidfd: std::os::fd::BorrowedFd<'_>,
    pid: i32,
    proc: &std::path::Path,
) -> Option<AppId> {
    AppId::new(&reprisebus::peer::unit_app(pidfd, pid, proc)?)
}

/// [`x11_sandbox_app`] for the Wayland client that made `resource`.
pub fn client_sandbox_app(resource: &impl Resource) -> Option<AppId> {
    AppId::new(&resource.client()?.get_data::<ClientState>()?.sandbox.own_app()?)
}

/// Whether sandbox app `app` installed `entry`: Flatpak takes only files that start with the app
/// id, snapd names them `<snap>_*`. It grants nothing; [`may_claim`] is stricter.
pub fn brought(app: &AppId, entry: &reprisefs::apps::DesktopId) -> bool {
    // A Flatpak id holds dots and may hold a `_`; a snap's holds no dot.
    let snap = app.as_str().rsplit_once('_').filter(|_| !app.as_str().contains('.'));
    let (own, sep) = snap.map_or((app.as_str(), '.'), |(snap, _)| (snap, '_'));
    let rest = entry.stem().strip_prefix(own);
    rest.is_some_and(|r| r.starts_with(sep) || (r.is_empty() && sep == '.'))
}

/// A fresh `proc` under the harness scratch where this process runs in the user manager's unit
/// `unit`, in a pid namespace, with `/.flatpak-info` text `info` at its root.
#[cfg(test)]
pub fn test_proc(unit: &str, info: Option<&str>) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let proc = crate::harness::scratch().join(format!("proc-{n}"));
    let dir = proc.join(std::process::id().to_string());
    std::fs::create_dir_all(dir.join("root")).unwrap();
    std::fs::write(dir.join("stat"), "42 (app) S 1 42\n").unwrap();
    let slice = "/user.slice/user-1000.slice/user@1000.service/app.slice";
    std::fs::write(dir.join("cgroup"), format!("0::{slice}/{unit}\n")).unwrap();
    std::fs::write(dir.join("status"), "NSpid:\t42\t2\n").unwrap();
    if let Some(info) = info {
        std::fs::write(dir.join("root/.flatpak-info"), info).unwrap();
    }
    proc
}

/// The pid a harness client takes to pass as the installed portal.
#[cfg(test)]
pub const TEST_PORTAL_PID: i32 = i32::MAX;

/// A sandboxed client sees no privileged global but data control for the apps in `trusted`; the
/// [`PORTAL_GLOBAL`] only the portal does (`is_portal`, asked only then).
pub fn visible(
    name: &str,
    sandbox: &ClientSandbox,
    trusted: &[String],
    is_portal: impl FnOnce() -> bool,
) -> bool {
    if !is_privileged(name) {
        return true;
    }
    if sandbox.sandboxed() {
        // The engine and app id are the sandbox's word, not the app's: a client with a security
        // context gets no manager to open another under someone else's id.
        let ctx = sandbox.context.as_ref();
        let app_id = ctx.and_then(|c| c.app_id.as_deref());
        let engine = ctx.and_then(|c| c.engine.as_deref());
        let allowed = sandbox_may_bind(name, engine, app_id, trusted);
        if !allowed && DATA_CONTROL_GLOBALS.contains(&name) {
            log::debug!(
                "hiding {name} from sandboxed {}; [clipboard] trusted_apps opens it",
                app_id.unwrap_or("client")
            );
        }
        return allowed;
    }
    name != PORTAL_GLOBAL || is_portal()
}

/// `[clipboard] trusted_apps`, which the filters read on every bind.
#[cfg(not(test))]
static TRUSTED: RwLock<Vec<String>> = RwLock::new(Vec::new());

// Tests run side by side, each loading configs of its own.
#[cfg(test)]
thread_local! {
    static TRUSTED: RwLock<Vec<String>> = const { RwLock::new(Vec::new()) };
}

#[cfg(test)]
fn with_trusted<R>(f: impl FnOnce(&RwLock<Vec<String>>) -> R) -> R {
    TRUSTED.with(f)
}

#[cfg(not(test))]
fn with_trusted<R>(f: impl FnOnce(&RwLock<Vec<String>>) -> R) -> R {
    f(&TRUSTED)
}

/// From a (re)loaded config.
pub fn set_trusted(apps: &[String]) {
    with_trusted(|t| {
        if let Ok(mut t) = t.write() {
            apps.clone_into(&mut t);
        }
    });
}

/// Whether `client` is the installed reprise-portal ([`ClientSandbox::is_portal`]), outside any
/// sandbox; read once per client.
pub fn is_portal_client(client: &Client) -> bool {
    (client.get_data::<ClientState>()).is_some_and(|d| {
        *(d.portal).get_or_init(|| !d.sandbox.sandboxed() && d.sandbox.is_portal())
    })
}

pub fn client_may_see(client: &Client, name: &str) -> bool {
    let Some(data) = client.get_data::<ClientState>() else {
        return true;
    };
    let trusted = with_trusted(|t| t.read().map(|t| t.clone()).unwrap_or_default());
    visible(name, &data.sandbox, &trusted, || data.sandbox.is_portal())
}

pub fn filter(name: &'static str) -> impl Fn(&Client) -> bool + Clone + Send + Sync + 'static {
    move |client| client_may_see(client, name)
}

/// wp-security-context-v1, offered to clients outside a sandbox only: a
/// sandboxed client cannot open a sandbox of its own under another id.
pub fn advertise(dh: &smithay::reexports::wayland_server::DisplayHandle) {
    SecurityContextState::new::<State, _>(dh, filter("wp_security_context_manager_v1"));
}

/// Every client on the sandbox's socket carries its context.
impl SecurityContextHandler for State {
    fn context_created(&mut self, source: SecurityContextListenerSource, context: SecurityContext) {
        log::info!(
            "sandbox {} for {} opened a socket",
            context.sandbox_engine.as_deref().unwrap_or("(unnamed)"),
            context.app_id.as_deref().unwrap_or("(no app id)")
        );
        let sandbox = Sandbox::from(&context);
        let inserted = crate::accept::insert(
            &self.handle,
            "sandbox socket",
            source,
            move |stream, _, state| {
                let context = Some(sandbox.clone());
                crate::accept::admit(state, stream, context, crate::accept::PER_PEER);
            },
        );
        if let Err(e) = inserted {
            log::warn!("sandbox socket: {e}");
        }
    }
}

/// The app id Flatpak's security context gave the client of Wayland window `win`.
pub fn window_context_app(win: &crate::window::Window) -> Option<String> {
    let client = win.wl_client()?;
    client.get_data::<ClientState>()?.sandbox.context_flatpak_app()
}

/// The Flatpak app id of the sandbox `win`'s client runs in; an X11 window's is its X client's,
/// placed under `proc`. Err for an X client in any other sandbox, or one that cannot be placed.
pub fn window_app(
    win: &crate::window::Window,
    proc: &std::path::Path,
) -> Result<Option<String>, ()> {
    if win.x11().is_none() {
        return Ok(win
            .wl_client()
            .and_then(|c| c.get_data::<ClientState>()?.sandbox.flatpak_app()));
    }
    let (pid, pidfd) = win.x11_pid.zip(win.x11_pidfd.as_ref()).ok_or(())?;
    match placement(pidfd.as_fd(), pid, proc) {
        Placement::Host { .. } => Ok(None),
        Placement::Flatpak { app_id: Some(app) } => Ok(Some(app)),
        Placement::Flatpak { app_id: None } | Placement::Snap { .. } | Placement::Unknown => {
            Err(())
        }
    }
}

/// For a raise granted to `win` or a start at the next login. A sandboxed program picks its
/// window's app id or X11 class itself, so only its own Flatpak app id (the one its scope and
/// `/.flatpak-info` agree on) or snap `<snap>_<app>` counts. An X11 window is placed by its process
/// ([`crate::window::Window::x11_live_pid`]) and fails when that can't be placed.
pub fn may_claim(win: &crate::window::Window, app: &reprisefs::apps::DesktopId) -> bool {
    if win.x11().is_some() {
        return x11_claims(win.x11_live_pid(), app, std::path::Path::new("/proc"));
    }
    let Some(client) = win.wl_client() else {
        return true;
    };
    let Some(data) = client.get_data::<ClientState>() else {
        return true;
    };
    let sandbox = &data.sandbox;
    if !sandbox.sandboxed() {
        return true;
    }
    sandbox.own_app().is_some_and(|id| names(&id, app))
}

/// [`may_claim`] without the pass it gives a window from outside a sandbox.
pub fn sandboxed_as(win: &crate::window::Window, app: &reprisefs::apps::DesktopId) -> bool {
    let sandboxed = match win.x11() {
        Some(_) => (win.x11_live_pid().and_then(|p| u32::try_from(p).ok())).is_some_and(|p| {
            matches!(
                place_pid(p, std::path::Path::new("/proc")),
                Placement::Flatpak { .. } | Placement::Snap { .. }
            )
        }),
        None => (win
            .wl_client()
            .and_then(|c| c.get_data::<ClientState>().map(|d| d.sandbox.sandboxed())))
        .unwrap_or(false),
    };
    sandboxed && may_claim(win, app)
}

/// [`may_claim`] for an X11 window of X client `pid`, placed under `proc`.
fn x11_claims(pid: Option<i32>, app: &reprisefs::apps::DesktopId, proc: &std::path::Path) -> bool {
    let pid = pid.and_then(|p| u32::try_from(p).ok());
    match pid.map_or(Placement::Unknown, |p| place_pid(p, proc)) {
        Placement::Host { .. } => true,
        Placement::Flatpak { .. } => {
            (pid.and_then(|p| x11_owner_app(p, proc))).is_some_and(|id| names(&id, app))
        }
        Placement::Snap { app_id } => app_id.is_some_and(|id| names(&id, app)),
        Placement::Unknown => false,
    }
}

fn names(id: &str, app: &reprisefs::apps::DesktopId) -> bool {
    AppId::new(id).is_some_and(|id| app.matches_app_id(&id))
}

pub fn resource_sandboxed(resource: &impl Resource) -> bool {
    resource.client().is_some_and(|c| client_sandboxed(&c))
}

/// How a drag or selection of `resource`'s client is marked for its targets.
pub fn resource_mark(resource: &impl Resource) -> Mark {
    resource.client().map_or(Mark::Host, |c| client_mark(&c))
}

pub fn client_mark(client: &Client) -> Mark {
    match client.get_data::<ClientState>() {
        Some(d) if d.sandbox.sandboxed() => Mark::Sandboxed(d.sandbox.portal_app()),
        _ => Mark::Host,
    }
}

pub fn client_sandboxed(client: &Client) -> bool {
    client.get_data::<ClientState>().is_some_and(|d| d.sandbox.sandboxed())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_sandbox(engine: &str, app_id: &str) -> ClientSandbox {
        ClientSandbox {
            context: Some(Sandbox { engine: Some(engine.into()), app_id: Some(app_id.into()) }),
            process: Process::Host,
            app_id: None,
            pid: None,
            ..Default::default()
        }
    }

    #[test]
    fn a_sandbox_brought_the_entries_named_after_it() {
        for (app, entry, ours) in [
            ("org.example.Office", "org.example.Office.desktop", true),
            ("org.example.Office", "org.example.Office.writer.desktop", true),
            ("org.example.Office", "org.example.Officer.desktop", false),
            ("org.example.My_App", "org.example.My_App.desktop", true),
            ("org.example.My_App", "org.example.My_Other.desktop", false),
            ("giraffe_giraffe", "giraffe_tools.desktop", true),
            ("giraffe_giraffe", "giraffe.desktop", false),
        ] {
            let named = brought(&AppId::new(app).unwrap(), &entry.parse().unwrap());
            assert_eq!(named, ours, "{app}: {entry}");
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum Child {
        /// Exits, and is reaped before the accept.
        Reaped,
        /// Exits, and is left a zombie.
        Zombie,
        /// Turns non-dumpable before it connects, and waits to be killed.
        NonDumpable,
    }

    /// A stream accepted from a child process doing `how`, and the child's pid.
    fn from_child(how: Child) -> (UnixStream, i32) {
        use std::os::unix::ffi::OsStrExt;
        static CHILDREN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = CHILDREN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = crate::harness::scratch().join(format!("child-peer-{n}"));
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        // SAFETY: an all-zero sockaddr_un is valid; the path fits, being a short scratch path.
        let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        for (d, s) in addr.sun_path.iter_mut().zip(path.as_os_str().as_bytes()) {
            *d = *s as libc::c_char;
        }
        // SAFETY: the child makes only async-signal-safe calls before `_exit`.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork");
        if pid == 0 {
            crate::harness::close_inherited_fds(&[]);
            // SAFETY: as above; `addr` was built before the fork.
            unsafe {
                if matches!(how, Child::NonDumpable) {
                    libc::prctl(libc::PR_SET_DUMPABLE, 0);
                }
                let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
                let len = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
                libc::connect(fd, (&raw const addr).cast(), len);
                if matches!(how, Child::NonDumpable) {
                    loop {
                        libc::pause();
                    }
                }
                libc::_exit(0);
            }
        }
        let flags = match how {
            Child::Reaped => libc::WEXITED,
            Child::Zombie => libc::WEXITED | libc::WNOWAIT,
            Child::NonDumpable => 0,
        };
        if flags != 0 {
            // SAFETY: an all-zero siginfo_t is valid for waitid to fill.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: `info` is live and the child the test's own.
            let r = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, flags) };
            assert_eq!(r, 0, "waitid: {}", std::io::Error::last_os_error());
        }
        (listener.accept().unwrap().0, pid)
    }

    #[test]
    fn a_peer_gone_before_its_accept_is_sandboxed() {
        let (stream, _) = from_child(Child::Reaped);
        let s = ClientSandbox::of_stream(&stream, None);
        assert!(s.pid.is_some(), "the kernel still names the peer's pid");
        assert!(s.sandboxed(), "a reaped peer can't be inspected");
        assert!(!visible("zwp_virtual_keyboard_manager_v1", &s, &[], || { false }));
    }

    #[test]
    fn a_peer_that_exited_unreaped_is_sandboxed() {
        let (stream, pid) = from_child(Child::Zombie);
        let s = ClientSandbox::of_stream(&stream, None);
        assert!(s.sandboxed(), "a zombie's root can't be inspected");
        // SAFETY: reaps the test's own child.
        unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
    }

    #[test]
    fn a_client_keeps_the_command_name_it_connected_with_after_its_process_exits() {
        let (stream, pid) = from_child(Child::NonDumpable);
        let running = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap();
        let s = ClientSandbox::of_stream(&stream, None);
        // SAFETY: kills and reaps the test's own child.
        unsafe {
            libc::kill(pid, libc::SIGKILL);
            libc::waitpid(pid, std::ptr::null_mut(), 0);
        }
        assert_eq!(s.process, Process::Host, "a live peer that cannot be dumped");
        assert_eq!(s.comm.as_deref(), Some(running.trim_end()));
        let (stream, _) = from_child(Child::Reaped);
        assert_eq!(ClientSandbox::of_stream(&stream, None).comm, None);
    }

    #[test]
    fn a_live_peer_outside_a_sandbox_is_not_sandboxed() {
        let (ours, _theirs) = UnixStream::pair().unwrap();
        let s = ClientSandbox::of_stream(&ours, None);
        assert_eq!(s.process, Process::Host);
        assert!(!s.sandboxed());
    }

    #[test]
    fn a_sandboxed_client_sees_no_privileged_global() {
        let s = in_sandbox("org.flatpak", "org.example.App");
        for name in PRIVILEGED_GLOBALS {
            assert!(!visible(name, &s, &[], || true), "{name} is hidden");
        }
    }

    /// What a sandboxed program may be offered. `zwp_linux_dmabuf_v1` and
    /// `wp_linux_drm_syncobj_manager_v1` come only with a GPU, so nothing here looks at them.
    const SANDBOX_GLOBALS: &[&str] = &[
        "ext_background_effect_manager_v1",
        "org_kde_kwin_server_decoration_manager",
        "reprise_tabs_v1",
        "wl_compositor",
        "wl_data_device_manager",
        "wl_output",
        "wl_seat",
        "wl_fixes",
        "wl_shm",
        "wl_subcompositor",
        "wp_alpha_modifier_v1",
        "wp_commit_timing_manager_v1",
        "wp_content_type_manager_v1",
        "wp_cursor_shape_manager_v1",
        "wp_fifo_manager_v1",
        "wp_fractional_scale_manager_v1",
        "wp_pointer_warp_v1",
        "wp_presentation",
        "wp_single_pixel_buffer_manager_v1",
        "wp_viewporter",
        "xdg_activation_v1",
        "xdg_system_bell_v1",
        "xdg_toplevel_drag_manager_v1",
        "xdg_toplevel_icon_manager_v1",
        "xdg_toplevel_tag_manager_v1",
        "xdg_wm_base",
        "xdg_wm_dialog_v1",
        "zwp_idle_inhibit_manager_v1",
        "zwp_keyboard_shortcuts_inhibit_manager_v1",
        "zwp_pointer_constraints_v1",
        "zwp_pointer_gestures_v1",
        "zwp_primary_selection_device_manager_v1",
        "zwp_relative_pointer_manager_v1",
        "zwp_tablet_manager_v2",
        "zwp_text_input_manager_v3",
        "zxdg_decoration_manager_v1",
        "zxdg_exporter_v1",
        "zxdg_exporter_v2",
        "zxdg_importer_v1",
        "zxdg_importer_v2",
        "zxdg_output_manager_v1",
    ];

    #[test]
    fn a_sandboxed_client_is_offered_only_the_listed_globals() {
        use std::collections::BTreeSet;

        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut clients = [
            h.connect(),
            h.connect_sandboxed(),
            h.connect_in_flatpak("org.example.App"),
            h.connect_in_snap("example_app"),
        ];
        for c in &mut clients {
            h.roundtrip(c);
        }
        let [host, sandboxed @ ..] = &clients;
        let open: BTreeSet<&str> = SANDBOX_GLOBALS.iter().copied().collect();
        let sides = "may a sandboxed program have the new one? SANDBOX_GLOBALS, else a filter \
                     and PRIVILEGED_GLOBALS";
        for c in sandboxed {
            assert_eq!(c.offered(), open, "{sides}");
        }
        // This process is outside any sandbox: only the socket says that its client is in one.
        for (name, app) in [("globals", "org.example.App"), ("globals-unnamed", "")] {
            let (path, _open) = crate::accept::tests::sandbox_socket(&mut h, name, app);
            assert!(h.offered_at(&path).iter().eq(&open), "on the socket of app {app:?}");
        }
        let private = PRIVILEGED_GLOBALS.iter().copied().filter(|n| *n != PORTAL_GLOBAL);
        assert_eq!(host.offered(), open.into_iter().chain(private).collect(), "{sides}");
    }

    #[test]
    fn a_flatpak_without_a_context_is_sandboxed_too() {
        let s = ClientSandbox { process: Process::Flatpak, ..ClientSandbox::default() };
        assert!(!visible("ext_image_copy_capture_manager_v1", &s, &[], || false));
    }

    #[test]
    fn the_portal_app_is_the_flatpak_id_or_the_snaps_instance() {
        let app = |process, app_id: Option<&str>| ClientSandbox {
            process,
            app_id: app_id.map(str::to_string),
            ..ClientSandbox::default()
        };
        let flatpak = app(Process::Flatpak, Some("org.example.App"));
        assert_eq!(flatpak.portal_app().as_deref(), Some("org.example.App"));
        let context = in_sandbox(FLATPAK_ENGINE, "org.example.App");
        assert_eq!(context.portal_app().as_deref(), Some("org.example.App"));
        let snap = app(Process::Snap, Some("chat_beta_chat"));
        assert_eq!(snap.portal_app().as_deref(), Some("snap.chat_beta"));
        assert_eq!(app(Process::Flatpak, None).portal_app(), None);
        let host = app(Process::Host, Some("org.example.App"));
        assert_eq!(host.portal_app(), None, "an app id outside a sandbox");
    }

    #[test]
    fn trusted_apps_open_data_control_and_nothing_else() {
        let trusted = vec!["org.keepassxc.KeePassXC".to_string()];
        let s = in_sandbox("org.flatpak", "org.keepassxc.KeePassXC");
        assert!(visible("ext_data_control_manager_v1", &s, &trusted, || { false }));
        assert!(visible("zwlr_data_control_manager_v1", &s, &trusted, || false));
        assert!(!visible("zwlr_screencopy_manager_v1", &s, &trusted, || { false }));
        let other = in_sandbox("org.flatpak", "org.example.App");
        assert!(!visible("ext_data_control_manager_v1", &other, &trusted, || false));
    }

    #[test]
    fn only_flatpaks_app_id_is_trusted() {
        let trusted = vec!["org.keepassxc.KeePassXC".to_string()];
        let s = in_sandbox("org.example.engine", "org.keepassxc.KeePassXC");
        assert!(!visible("ext_data_control_manager_v1", &s, &trusted, || false));
        assert!(!sandbox_may_bind(
            "ext_data_control_manager_v1",
            Some("org.flatpak"),
            Some(""),
            &[String::new()]
        ));
    }

    #[test]
    fn the_input_global_is_the_portals_alone() {
        let host = ClientSandbox::default();
        assert!(visible("reprise_input_v1", &host, &[], || true), "for the portal");
        assert!(!visible("reprise_input_v1", &host, &[], || false), "for others");
        assert!(visible("zwlr_screencopy_manager_v1", &host, &[], || false));
    }

    #[test]
    fn the_portal_is_an_installed_binary() {
        assert!(is_portal_exe(b"/usr/bin/reprise-portal"));
        assert!(is_portal_exe(b"/usr/local/bin/reprise-portal (deleted)"));
        assert!(!is_portal_exe(b"/home/u/reprise-portal"));
    }

    #[test]
    fn an_x11_owner_is_named_by_its_flatpak_scope() {
        let me = std::process::id();
        let info = "[Application]\nname=org.example.Pass\n";
        let pass = test_proc("app-flatpak-org.example.Pass-7.scope", Some(info));
        assert_eq!(x11_owner_app(me, &pass).as_deref(), Some("org.example.Pass"));
        let claimed = test_proc("app-foot.scope", Some(info));
        assert_eq!(x11_owner_app(me, &claimed), None, "a .flatpak-info alone names no app");
        assert_eq!(
            x11_owner_app(u32::MAX, &pass),
            None,
            "no process answers to a pid above the kernel's limit"
        );
        assert_eq!(x11_owner_app(0, &pass), None);
    }

    #[test]
    fn an_x11_client_is_placed_by_its_pid() {
        let me = std::process::id();
        let (other, proc) = (1, std::path::Path::new("/proc"));
        let host = test_proc("app-reprise-foot-1.scope", None);
        assert_eq!(x11_client(Some(me), other, &host), X11Client::Host);
        let info = "[Application]\nname=org.example.Pass\n";
        let pass = test_proc("app-flatpak-org.example.Pass-7.scope", Some(info));
        assert_eq!(x11_client(Some(me), other, &pass), X11Client::Sandboxed);
        let claimed = test_proc("app-foot.scope", Some(info));
        assert_eq!(
            x11_client(Some(me), other, &claimed),
            X11Client::Sandboxed,
            "a .flatpak-info alone"
        );
        assert_eq!(x11_client(Some(me), me, proc), X11Client::Ours);
        assert_eq!(x11_client(None, me, proc), X11Client::Unplaced, "over TCP");
        assert_eq!(
            x11_client(Some(u32::MAX), me, proc),
            X11Client::Unplaced,
            "gone since it connected"
        );
    }

    #[test]
    fn an_x11_window_claims_only_its_own_sandboxs_entry() {
        let me = std::process::id() as i32;
        let id = |s: &str| s.parse::<reprisefs::apps::DesktopId>().unwrap();
        let info = "[Application]\nname=org.example.Pass\n";
        let pass = test_proc("app-flatpak-org.example.Pass-7.scope", Some(info));
        assert!(!x11_claims(Some(me), &id("foot.desktop"), &pass));
        assert!(x11_claims(Some(me), &id("org.example.Pass.desktop"), &pass));
        let info = "[Application]\nname=org.example.Other\n";
        let other = test_proc("app-flatpak-org.example.Pass-7.scope", Some(info));
        assert!(
            !x11_claims(Some(me), &id("org.example.Other.desktop"), &other),
            "an app id its scope doesn't name"
        );
        let host = test_proc("app-reprise-foot-1.scope", None);
        assert!(x11_claims(Some(me), &id("foot.desktop"), &host));
        let proc = std::path::Path::new("/proc");
        assert!(!x11_claims(None, &id("foot.desktop"), proc), "over TCP");
        assert!(!x11_claims(Some(i32::MAX), &id("foot.desktop"), proc), "gone since it connected");
    }

    #[test]
    fn an_x11_client_in_a_sandbox_is_named_after_its_app() {
        let me = std::process::id();
        let pidfd = pidfd::open(me).unwrap();
        let app = |unit, info| {
            let proc = test_proc(unit, info);
            x11_sandbox_app(pidfd.as_fd(), me as i32, &proc).map(|a| a.as_str().to_string())
        };
        let info = "[Application]\nname=org.example.Other\n";
        assert_eq!(
            app("app-flatpak-org.example.Racer-7.scope", Some(info)).as_deref(),
            Some("org.example.Racer"),
            "its scope's app: nothing is read under its root"
        );
        assert_eq!(app("app-foot.scope", Some(info)), None);
        let snap = "snap.giraffe.giraffe-0b7a2c1e-5d3f-4a8b-9c6d-1e2f3a4b5c6d.scope";
        assert_eq!(app(snap, None).as_deref(), Some("giraffe_giraffe"));
        assert_eq!(app("app-reprise-foot-1.scope", None), None);
    }

    #[test]
    fn an_unreaped_x11_client_is_unplaced() {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        let stat = format!("/proc/{pid}/stat");
        while !std::fs::read_to_string(&stat)
            .expect("the child is reaped only below")
            .contains(") Z ")
        {
            std::thread::yield_now();
        }
        let placed = x11_client(Some(pid), std::process::id(), std::path::Path::new("/proc"));
        child.wait().unwrap();
        assert_eq!(placed, X11Client::Unplaced);
    }

    #[test]
    fn only_a_census_of_host_clients_and_a_host_owner_clears_the_mark() {
        use X11Client::*;
        assert!(x11_census_clears(&[Ours, Host, Ours], Host));
        assert!(!x11_census_clears(&[Ours, Host, Sandboxed], Host), "a Flatpak runs");
        assert!(
            !x11_census_clears(&[Ours, Host, Unplaced], Host),
            "a Flatpak's zombie connector hides it"
        );
        assert!(!x11_census_clears(&[Ours, Host], Ours), "the window manager's window");
        assert!(!x11_census_clears(&[Ours, Host], Unplaced));
    }
}
