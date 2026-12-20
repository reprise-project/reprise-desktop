//! A Reprise session takes the user manager back once the Reprise session it gave way to ends: a
//! text login after a login manager's, a login manager's after a newer login manager's.

use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread::JoinHandle;

use reprisebus::units::SESSION_TARGET;
use smithay::reexports::calloop::channel::{self, Sender};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, Mode, PostAction};

use crate::compositor::State;
use crate::spawn::SessionEnv;

/// What [`take_back`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Another session holds the user manager.
    Stays,
    /// Nothing else holds it: asked for the bus names again, and left the variables and units.
    Names,
    /// The names, and published again; a session started meanwhile that this one gives way to
    /// keeps the target.
    Yields,
    /// The names, published again and restarted the session target.
    Takes,
    /// A nested run's names, published again, and the ended session's target and units stopped
    /// while its parent still runs.
    Publishes,
}

/// The Reprise sessions of the user a session leaves the user manager to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GivesWay {
    /// A login manager's: what a text login gives way to.
    LoginManager,
    /// A login manager's, or one logind opened before this one's: what a session that deferred
    /// at its start goes on deferring to.
    LoginManagerOrOlder,
    /// A login manager's opened after this one: what a login manager's session gives way to.
    NewerLoginManager,
}

/// What [`take_back`] reads and does.
pub trait World {
    /// Whether a Reprise session `to` names runs.
    fn gives_way(&self, to: GivesWay) -> bool;
    /// Whether the Wayland display `WAYLAND_DISPLAY` names accepts a connection.
    fn accepts(&self, display: &str) -> bool;
    /// Whether the nested session `env` describes still has a live parent display.
    fn parent_live(&self, env: &SessionEnv) -> bool;
    /// The `WAYLAND_DISPLAY` the running portal frontend started with.
    fn frontend_display(&self) -> Option<String>;
    fn retake_names(&mut self);
    /// Write `owner`'s GTK portal theme drop-in, reloading the user manager when it changed.
    fn retheme(&mut self, owner: &SessionEnv);
    /// Whether another desktop of the user runs ([`crate::spawn::other_desktop_runs`]).
    fn desktop_beside(&self) -> bool;
    fn run(&mut self, argv: &[String]);
}

/// Takes the bus names back unless the session `env` gives way to runs or `manager` (the user
/// manager's display) still accepts; the variables and target too when `manager` is among
/// `holder` (the displays of other Reprise sessions seen), or is this nested run's own and its
/// parent is gone.
pub fn take_back(
    env: &SessionEnv,
    manager: Option<&str>,
    holder: &[String],
    w: &mut impl World,
) -> Outcome {
    // What a session started during the take-back must be to keep the target from this one.
    let meanwhile = if env.is_text_login() {
        GivesWay::LoginManager
    } else {
        GivesWay::NewerLoginManager
    };
    let to = if env.defers_user_units {
        GivesWay::LoginManagerOrOlder
    } else {
        meanwhile
    };
    if w.gives_way(to) {
        return Outcome::Stays;
    }
    // Another session keeps the user manager only through its display: with no WAYLAND_DISPLAY
    // yet this one stops deferring, as staying could leave two deferring sessions with no owner.
    let foreign = manager.filter(|d| *d != env.wayland_display);
    if foreign.is_some_and(|d| w.accepts(d)) {
        return Outcome::Stays;
    }
    let held = foreign.is_some_and(|d| holder.iter().any(|h| h == d));
    let takes = held
        || (manager == Some(env.wayland_display.as_str())
            && env.parent_owns()
            && !w.parent_live(env));
    // A login manager's session has nothing to take back until another one's display is named.
    if !env.is_text_login() && foreign.is_none() && !takes {
        return Outcome::Stays;
    }
    w.retake_names();
    if !takes {
        return Outcome::Names;
    }
    let took_target = env.parent.is_empty() || !w.parent_live(env);
    let owner = SessionEnv {
        defers_user_units: false,
        took_target,
        ..env.clone()
    };
    if let Some(unset) = crate::spawn::unset_unpublished(&owner) {
        w.run(&unset);
    }
    let mut cmds = crate::spawn::begin_commands(&owner, || w.desktop_beside()).into_iter();
    // The publish comes first; a session that started since then publishes after it.
    cmds.by_ref().take(1).for_each(|argv| w.run(&argv));
    if w.gives_way(meanwhile) {
        return Outcome::Yields;
    }
    if !took_target {
        // The parent keeps graphical-session.target; start nothing.
        let frontend = w
            .frontend_display()
            .is_some_and(|d| Some(d.as_str()) == foreign);
        w.run(&crate::spawn::stop_left_units(frontend));
        if w.gives_way(meanwhile) {
            // Its start may have been queued before the stop, which replaced it.
            w.run(
                &["systemctl", "--user", "--no-block", "start", SESSION_TARGET].map(String::from),
            );
            return Outcome::Yields;
        }
        return Outcome::Publishes;
    }
    // Before the stop, so the target's restart of the GTK portal reads the drop-in.
    w.retheme(&owner);
    cmds.for_each(|argv| w.run(&argv));
    Outcome::Takes
}

enum Msg {
    /// logind removed a session or changed hands.
    Ended,
    /// The holder [`Holders::add`] numbered exited.
    Exited(u64),
    /// Another Reprise compositor of the user took a view name, or took or holds the tray's name.
    Holder {
        pidfd: OwnedFd,
        holder: Holder,
    },
    Done(Outcome),
}

/// Another Reprise compositor of the user seen on the bus ([`owners`]).
#[derive(Clone, Debug, Default)]
struct Holder {
    displays: Vec<String>,
    /// Its logind session; None for a run outside every session.
    session: Option<String>,
}

/// Every [`Holder`] seen, oldest first, each kept until a take-back that started after it exited
/// did more than stay: the session that last held the user manager may be any of them, and one
/// that just exited may still count as running.
#[derive(Default)]
struct Holders {
    next: u64,
    seen: Vec<(u64, Holder, Life)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Life {
    Runs,
    Exited,
    /// Exited before the take-back in flight started.
    Handled,
}

impl Holders {
    fn add(&mut self, holder: Holder) -> u64 {
        self.next += 1;
        self.seen.push((self.next, holder, Life::Runs));
        self.next
    }

    /// Adds `holder` and has `watch` follow its exit under the id it got. A holder `watch` cannot
    /// follow (false) counts as exited at once: only logind's report hands back from it.
    fn follow(&mut self, holder: Holder, watch: impl FnOnce(u64) -> bool) {
        let id = self.add(holder);
        if !watch(id) {
            self.exited(id);
        }
    }

    fn exited(&mut self, id: u64) {
        if let Some((_, _, life)) = self.seen.iter_mut().find(|(i, ..)| *i == id) {
            *life = Life::Exited;
        }
    }

    /// The holders a take-back starting now reads.
    fn start(&mut self) -> Vec<Holder> {
        for (_, _, life) in &mut self.seen {
            if *life == Life::Exited {
                *life = Life::Handled;
            }
        }
        self.seen.iter().map(|(_, h, _)| h.clone()).collect()
    }

    /// The take-back in flight ended with `outcome`.
    fn done(&mut self, outcome: Outcome) {
        if outcome != Outcome::Stays {
            self.seen.retain(|(_, _, life)| *life != Life::Handled);
        }
    }
}

/// Every display `holders` hold.
fn displays(holders: &[Holder]) -> Vec<String> {
    holders.iter().flat_map(|h| h.displays.clone()).collect()
}

/// The session of the newest of `holders` on `manager`, else of the newest one.
fn given_way(holders: &[Holder], manager: Option<&str>) -> Option<String> {
    let on = |h: &&Holder| h.displays.iter().any(|d| Some(d.as_str()) == manager);
    let newest = holders.iter().rev();
    (newest.clone().find(on).or(newest.clone().next())).and_then(|h| h.session.clone())
}

/// The worker in flight, which [`finish`] waits for.
static WORKER: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// Handed to the session's begin, which calls [`Begun::done`] once its commands ran: until then
/// no [`take_back`] runs.
pub struct Begun(Option<Sender<Msg>>);

impl Begun {
    pub fn done(self) {
        if let Some(tx) = self.0 {
            let _ = tx.send(Msg::Done(Outcome::Stays));
        }
    }
}

/// Run [`take_back`] on a thread of its own, one at a time, whenever
/// logind removes a session or the session this one gave way to exits.
pub fn setup(state: &mut State) -> Begun {
    let (tx, rx) = channel::channel::<Msg>();
    let ours = tx.clone();
    // The begin counts as the first worker.
    let (mut running, mut again) = (true, false);
    let mut holders = Holders::default();
    let inserted = state.handle.insert_source(rx, move |event, _, state| {
        let channel::Event::Msg(msg) = event else {
            return;
        };
        match msg {
            Msg::Exited(id) => {
                holders.exited(id);
                let _ = ours.send(Msg::Ended);
            }
            Msg::Ended if running => again = true,
            Msg::Ended => running = start(state, &ours, &mut holders),
            Msg::Holder { pidfd, holder } => {
                let displays = &holder.displays;
                log::info!("takeback: another Reprise session runs on {displays:?}");
                holders.follow(holder, |id| {
                    let ended = ours.clone();
                    let exit = Generic::new(pidfd, Interest::READ, Mode::Level);
                    let watched = state.handle.insert_source(exit, move |_, _, _| {
                        let _ = ended.send(Msg::Exited(id));
                        Ok(PostAction::Remove)
                    });
                    if let Err(e) = &watched {
                        log::warn!("takeback: {}; only logind's report hands back", e.error);
                    }
                    watched.is_ok()
                });
            }
            Msg::Done(outcome) => {
                took(state, outcome);
                holders.done(outcome);
                running = std::mem::take(&mut again) && start(state, &ours, &mut holders);
            }
        }
    });
    if let Err(e) = inserted {
        log::warn!(
            "takeback: no channel ({}); an ended session hands nothing back",
            e.error
        );
        return Begun(None);
    }
    let defers = state.env.defers_user_units;
    let watcher = std::thread::Builder::new()
        .name("takeback-watch".into())
        .spawn({
            let tx = tx.clone();
            move || zbus::block_on(watch(tx, defers))
        });
    if let Err(e) = watcher {
        log::warn!("takeback: {e}; an ended session hands nothing back");
    }
    Begun(Some(tx))
}

/// Wait for a worker in flight, so its target start lands before the session's end stops it.
pub fn finish() {
    let worker = WORKER.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(worker) = worker {
        let _ = worker.join();
    }
}

/// The world [`take_back`] acts on in a running session.
struct Live {
    theme: String,
    tray: Option<async_channel::Sender<crate::tray::TrayCommand>>,
    session_id: Option<String>,
    /// The session of the holder given way to, which may not have closed yet.
    given_way: Option<String>,
}

impl World for Live {
    fn gives_way(&self, to: GivesWay) -> bool {
        crate::spawn::session_runs_reprise_given_way_to(to)
    }

    fn accepts(&self, display: &str) -> bool {
        let path = match std::env::var_os("XDG_RUNTIME_DIR") {
            _ if Path::new(display).is_absolute() => PathBuf::from(display),
            Some(runtime) => Path::new(&runtime).join(display),
            None => return true,
        };
        socket_accepts(&path)
    }

    fn parent_live(&self, env: &SessionEnv) -> bool {
        crate::spawn::parent_live(env)
    }

    fn frontend_display(&self) -> Option<String> {
        frontend_display()
    }

    fn retake_names(&mut self) {
        if let Some(tray) = &self.tray {
            let _ = tray.try_send(crate::tray::TrayCommand::RetakeNames);
        }
    }

    fn retheme(&mut self, owner: &SessionEnv) {
        if crate::spawn::portal_gtk_drop_in(owner, &self.theme) {
            crate::spawn::run_to_end(&[
                "systemctl".into(),
                "--user".into(),
                "daemon-reload".into(),
            ]);
        }
    }

    fn desktop_beside(&self) -> bool {
        crate::spawn::other_desktop_runs(self.session_id.as_deref(), self.given_way.as_deref())
    }

    fn run(&mut self, argv: &[String]) {
        crate::spawn::run_to_end(argv);
    }
}

/// Whether the worker thread started.
fn start(state: &State, done: &Sender<Msg>, holders: &mut Holders) -> bool {
    let env = state.env.clone();
    let mut world = Live {
        theme: crate::tray::settings::Appearance::live(state)
            .gtk_theme()
            .to_string(),
        tray: state.tray.as_ref().map(|t| t.commands.clone()),
        session_id: env.session_id.clone(),
        given_way: None,
    };
    let holders = holders.start();
    let done = done.clone();
    let worker = std::thread::Builder::new()
        .name("takeback".into())
        .spawn(move || {
            let outcome = match manager_display() {
                Ok(manager) => {
                    world.given_way = given_way(&holders, manager.as_deref());
                    take_back(&env, manager.as_deref(), &displays(&holders), &mut world)
                }
                Err(e) => {
                    log::warn!("takeback: the user manager's environment: {e}");
                    Outcome::Stays
                }
            };
            let _ = done.send(Msg::Done(outcome));
        });
    match worker {
        Ok(worker) => {
            *WORKER.lock().unwrap_or_else(|e| e.into_inner()) = Some(worker);
            true
        }
        Err(_) => false,
    }
}

/// The user manager's `WAYLAND_DISPLAY`, None when unset.
fn manager_display() -> std::io::Result<Option<String>> {
    let mut c = std::process::Command::new("systemctl");
    c.args(["--user", "show-environment"]);
    crate::spawn::detach(&mut c);
    let out = c.stderr(std::process::Stdio::null()).output()?;
    if !out.status.success() {
        return Err(std::io::Error::other(format!("systemctl {}", out.status)));
    }
    let listing = String::from_utf8_lossy(&out.stdout);
    let display = listing
        .lines()
        .find_map(|l| l.strip_prefix("WAYLAND_DISPLAY="));
    Ok(display.map(String::from))
}

/// The running portal frontend's `WAYLAND_DISPLAY`; None in a test build.
pub(crate) fn frontend_display() -> Option<String> {
    if cfg!(test) {
        return None;
    }
    let mut c = std::process::Command::new("systemctl");
    c.args(["--user", "show", "-p", "MainPID", "--value"]);
    c.arg(crate::spawn::PORTAL_UNITS[1]);
    crate::spawn::detach(&mut c);
    let out = c.stderr(std::process::Stdio::null()).output().ok()?;
    let pid: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    (pid != 0).then_some(())?;
    let environ = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    wayland_display_of(&environ)
}

/// `WAYLAND_DISPLAY` of a process's `environ` file.
fn wayland_display_of(environ: &[u8]) -> Option<String> {
    let value = (environ.split(|&b| b == 0)).find_map(|v| v.strip_prefix(b"WAYLAND_DISPLAY="))?;
    Some(String::from_utf8_lossy(value).into_owned())
}

/// Whether the Unix socket at `path` accepts a connection; true when that can't be told.
/// Non-blocking, so a server with a full backlog counts as live and nothing waits.
pub(crate) fn socket_accepts(path: &Path) -> bool {
    use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType};
    let Ok(addr) = SocketAddrUnix::new(path) else {
        return true;
    };
    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
    let Ok(fd) = rustix::net::socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None)
    else {
        return true;
    };
    match rustix::net::connect(&fd, &addr) {
        Ok(()) => true,
        Err(e) => e == rustix::io::Errno::AGAIN || e == rustix::io::Errno::INPROGRESS,
    }
}

/// The rest of a start once the worker is done: from then on the session defers to none.
fn took(state: &mut State, outcome: Outcome) {
    match outcome {
        Outcome::Stays => return,
        Outcome::Names if state.env.defers_user_units => log::info!(
            "the session this one gave way to ended; the bus names nobody holds are ours again"
        ),
        Outcome::Names => {}
        Outcome::Yields => log::info!(
            "the user manager has this session's variables again; a login manager's session \
             started meanwhile keeps the target"
        ),
        Outcome::Takes => {
            log::info!(
                "the session this one gave way to ended; its user manager setup is ours again"
            );
            state.env.took_target = true;
        }
        Outcome::Publishes => log::info!(
            "the session this one gave way to ended; published again and stopped its target, the \
             parent session still runs"
        ),
    }
    state.env.defers_user_units = false;
    if matches!(outcome, Outcome::Takes) {
        crate::spawn::keep_graphical_session(&state.env);
    }
}

/// Sends [`Msg::Ended`] for each session logind removes (once more up front if `defers`), and
/// [`Msg::Holder`] for each other Reprise session's compositor that [`owners`] names.
async fn watch(ended: Sender<Msg>, defers: bool) {
    use crate::power::{LOGIN1_MANAGER, LOGIN1_NAME, LOGIN1_PATH, signal_rule};
    use futures_util::stream::{BoxStream, SelectAll, StreamExt};
    let mut wakes: SelectAll<BoxStream<'static, Msg>> = SelectAll::new();
    let system = zbus::Connection::system().await;
    match &system {
        Ok(conn) => {
            if let Some(rule) =
                signal_rule(LOGIN1_NAME, LOGIN1_PATH, LOGIN1_MANAGER, "SessionRemoved")
            {
                let removed = reprisebus::signals(conn, LOGIN1_NAME, vec![rule]).await;
                wakes.push(removed.map(|_| Msg::Ended).boxed());
            }
        }
        Err(e) => log::info!("takeback: no system bus ({e}); only the holder's exit hands back"),
    }
    let session = zbus::Connection::session().await;
    match &session {
        Ok(conn) => match holders(conn).await {
            Ok(h) => wakes.push(h),
            Err(e) => log::info!("takeback: the other sessions' names: {e}"),
        },
        Err(e) => log::info!("takeback: no session bus ({e}); no holder is watched"),
    }
    if defers && ended.send(Msg::Ended).is_err() {
        return;
    }
    while let Some(msg) = wakes.next().await {
        if ended.send(msg).is_err() {
            return;
        }
    }
}

/// [`Msg::Holder`] for each of [`owners`] that is another Reprise session's compositor.
async fn holders(
    conn: &zbus::Connection,
) -> zbus::Result<futures_util::stream::BoxStream<'static, Msg>> {
    use futures_util::stream::StreamExt;
    let dbus = zbus::fdo::DBusProxy::new(conn).await?;
    Ok(owners(conn, &dbus)
        .await?
        .filter_map(move |owner| {
            let dbus = dbus.clone();
            async move {
                let name = zbus::names::BusName::try_from(owner.as_str()).ok()?;
                let (pid, pidfd) = owner_process(&dbus, name).await?;
                let own = crate::spawn::Own::read();
                let proc = Path::new("/proc");
                let p = crate::spawn::Proc::read(proc, pid, pidfd.as_fd(), &own)?;
                let holder = holder_from(&p, &own)?;
                Some(Msg::Holder { pidfd, holder })
            }
        })
        .boxed())
}

/// The owners of the tray's name and of each session's view name now, then each new owner of one:
/// a text login keeps the tray's name, so a login manager's session started after it holds only
/// its view name.
async fn owners(
    conn: &zbus::Connection,
    dbus: &zbus::fdo::DBusProxy<'_>,
) -> zbus::Result<futures_util::stream::BoxStream<'static, String>> {
    use futures_util::stream::StreamExt;
    let name = reprisebus::tray::NAME;
    let tray = dbus
        .receive_name_owner_changed_with_args(&[(0, name)])
        .await?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg0ns(reprisebus::view::NAMESPACE)
        .build()?;
    let views = (zbus::MessageStream::for_match_rule(rule, conn, None).await?).filter_map(|m| {
        std::future::ready(m.ok().and_then(zbus::fdo::NameOwnerChanged::from_message))
    });
    let changes = futures_util::stream::select(tray, views)
        .filter_map(|s| async move { Some(s.args().ok()?.new_owner().as_ref()?.to_string()) });
    // After both subscriptions, so an owner that comes meanwhile is still seen.
    let mut now = Vec::new();
    for n in first_names(dbus.list_names().await) {
        let Ok(n) = zbus::names::BusName::try_from(n.as_str()) else {
            continue;
        };
        if let Ok(owner) = dbus.get_name_owner(n).await {
            now.push(owner.to_string());
        }
    }
    Ok(futures_util::stream::iter(now).chain(changes).boxed())
}

/// The names whose owners [`owners`] reads first: the tray's, then each view name in `listed`
/// (ListNames' reply). A failed ListNames leaves the tray's.
fn first_names(listed: zbus::fdo::Result<Vec<zbus::names::OwnedBusName>>) -> Vec<String> {
    let listed = listed.unwrap_or_else(|e| {
        log::warn!("takeback: {e}; of the view names only new owners are followed");
        Vec::new()
    });
    let prefix = format!("{}.", reprisebus::view::NAMESPACE);
    let views = (listed.into_iter())
        .map(|n| n.to_string())
        .filter(|n| n.starts_with(&prefix));
    std::iter::once(reprisebus::tray::NAME.to_string())
        .chain(views)
        .collect()
}

/// The pid and a pidfd of the process behind connection `name`: the bus's `ProcessFD`, else (an
/// older dbus-daemon) a pidfd opened for its pid, which a pid reused meanwhile fools.
async fn owner_process(
    dbus: &zbus::fdo::DBusProxy<'_>,
    name: zbus::names::BusName<'_>,
) -> Option<(u32, OwnedFd)> {
    let creds = dbus.get_connection_credentials(name.clone()).await.ok();
    if let Some(fd) = creds.as_ref().and_then(|c| c.process_fd()) {
        let pid = reprisebus::pidfd::pid_of(fd).ok()??;
        return Some((pid, fd.as_fd().try_clone_to_owned().ok()?));
    }
    let pid = match creds.and_then(|c| c.process_id()) {
        Some(pid) => pid,
        None => dbus.get_connection_unix_process_id(name).await.ok()?,
    };
    Some((
        pid,
        crate::hang::process_pidfd(i32::try_from(pid).ok()?).ok()?,
    ))
}

/// A [`Holder`] when `p` is this compositor's program in another of the user's sessions, or
/// outside every session ([`crate::spawn::unscoped_reprise`]); `own` is this compositor.
fn holder_from(p: &crate::spawn::Proc, own: &crate::spawn::Own) -> Option<Holder> {
    let session = match reprisebus::logind::session_of_cgroup(&p.cgroup) {
        Some(s) => {
            let other = p.comm == own.comm && Some(s) != own.session.as_deref();
            Some(other.then(|| s.to_string())?)
        }
        None => {
            crate::spawn::unscoped_reprise(p, own).then_some(())?;
            None
        }
    };
    let runtime = own.runtime.as_deref()?;
    let displays = displays_held(p.open.iter().map(|o| o.path.clone()), runtime);
    Some(Holder { displays, session })
}

/// The Wayland displays whose lock files are among `open` (a process's open files), named as
/// `WAYLAND_DISPLAY` names them: by file name when directly in `runtime`.
fn displays_held(open: impl IntoIterator<Item = PathBuf>, runtime: &Path) -> Vec<String> {
    open.into_iter()
        .filter_map(|path| {
            let socket = PathBuf::from(path.to_str()?.strip_suffix(".lock")?);
            let name = match socket.strip_prefix(runtime) {
                Ok(name) if name.components().count() == 1 => name,
                _ => &socket,
            };
            name.to_str().map(String::from)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tty() -> SessionEnv {
        SessionEnv {
            wayland_display: "wayland-0".into(),
            ..SessionEnv::default()
        }
    }

    /// Answers `gives_way` in turn, the last repeating; `live` displays accept a connection.
    /// `did` lists what was done, commands by their first three words but whole when queued or a
    /// stop.
    struct Fake {
        gives_way: Vec<bool>,
        /// An older login manager's session runs: `gives_way` answers by what it is asked.
        older_login_manager: bool,
        desktop_beside: bool,
        asked: std::cell::RefCell<Vec<GivesWay>>,
        live: Vec<&'static str>,
        frontend: Option<&'static str>,
        did: Vec<String>,
    }

    fn fake(gives_way: &[bool], live: &[&'static str]) -> Fake {
        Fake {
            gives_way: gives_way.to_vec(),
            older_login_manager: false,
            desktop_beside: false,
            asked: Default::default(),
            live: live.to_vec(),
            frontend: None,
            did: Vec::new(),
        }
    }

    impl World for Fake {
        fn gives_way(&self, to: GivesWay) -> bool {
            let mut asked = self.asked.borrow_mut();
            asked.push(to);
            if self.older_login_manager {
                return to != GivesWay::NewerLoginManager;
            }
            self.gives_way[(asked.len() - 1).min(self.gives_way.len() - 1)]
        }
        fn accepts(&self, display: &str) -> bool {
            self.live.contains(&display)
        }
        fn retake_names(&mut self) {
            self.did.push("names".into());
        }
        fn parent_live(&self, env: &SessionEnv) -> bool {
            env.parent
                .iter()
                .any(|(_, v)| self.live.contains(&v.as_str()))
        }
        fn frontend_display(&self) -> Option<String> {
            self.frontend.map(String::from)
        }
        fn retheme(&mut self, owner: &SessionEnv) {
            assert!(!owner.defers_user_units);
            self.did.push("theme".into());
        }
        fn desktop_beside(&self) -> bool {
            self.desktop_beside
        }
        fn run(&mut self, argv: &[String]) {
            let words = if ["--no-block", "stop"].contains(&argv[2].as_str()) {
                argv.len()
            } else {
                3
            };
            self.did.push(argv[..words].join(" "));
        }
    }

    /// What `take_back` decided and did, with `holder` serving wayland-1.
    fn run(env: &SessionEnv, manager: Option<&str>, w: &mut Fake) -> (Outcome, Vec<String>) {
        let outcome = take_back(env, manager, &["wayland-1".into()], w);
        (outcome, std::mem::take(&mut w.did))
    }

    fn did(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    const TAKES: [&str; 6] = [
        "names",
        "systemctl --user unset-environment",
        "dbus-update-activation-environment --systemd WAYLAND_DISPLAY=wayland-0",
        "theme",
        "systemctl --user stop reprise-session.target graphical-session.target dbus-*-org.a11y.atspi.Registry@*.service",
        "systemctl --user --no-block start reprise-session.target",
    ];

    #[test]
    fn a_text_login_taking_back_beside_another_desktop_leaves_its_target_running() {
        let mut w = fake(&[false], &[]);
        w.desktop_beside = true;
        let mut takes = TAKES;
        takes[4] = "systemctl --user stop reprise-session.target";
        assert_eq!(
            run(&tty(), Some("wayland-1"), &mut w),
            (Outcome::Takes, did(&takes))
        );
    }

    #[test]
    fn a_text_login_takes_the_user_manager_back_once_the_display_it_gave_way_to_is_gone() {
        assert_eq!(
            run(&tty(), Some("wayland-1"), &mut fake(&[true], &[])),
            (Outcome::Stays, vec![]),
            "while that session runs, the user manager stays its own"
        );
        assert_eq!(
            run(&tty(), Some("wayland-1"), &mut fake(&[false], &[])),
            (Outcome::Takes, did(&TAKES)),
            "names first, stale variables unset, the theme written before the stop"
        );
    }

    #[test]
    fn beside_another_desktop_of_the_user_an_ended_session_restarts_nothing() {
        assert_eq!(
            run(
                &tty(),
                Some("wayland-2"),
                &mut fake(&[false], &["wayland-2"])
            ),
            (Outcome::Stays, vec![]),
            "a live display that is not Reprise's"
        );
        assert_eq!(
            run(
                &tty(),
                Some("wayland-1"),
                &mut fake(&[false], &["wayland-1"])
            ),
            (Outcome::Stays, vec![]),
            "the session given way to still serves its display"
        );
        assert_eq!(
            run(&tty(), Some("wayland-2"), &mut fake(&[false], &[])),
            (Outcome::Names, did(&["names"])),
            "a gone display that was not the session's given way to"
        );
        assert_eq!(
            run(&tty(), None, &mut fake(&[false], &[])),
            (Outcome::Names, did(&["names"])),
            "nothing published"
        );
    }

    #[test]
    fn a_text_login_that_published_first_still_takes_its_names_back() {
        assert_eq!(
            run(&tty(), Some("wayland-0"), &mut fake(&[false], &[])),
            (Outcome::Names, did(&["names"]))
        );
    }

    #[test]
    fn a_text_login_that_deferred_at_its_start_defers_on_to_an_older_session() {
        let deferring = SessionEnv {
            defers_user_units: true,
            ..tty()
        };
        let mut w = fake(&[true], &[]);
        assert_eq!(
            run(&deferring, Some("wayland-1"), &mut w),
            (Outcome::Stays, vec![])
        );
        assert_eq!(w.asked.into_inner(), [GivesWay::LoginManagerOrOlder]);
        let mut w = fake(&[false], &[]);
        assert_eq!(
            run(&deferring, Some("wayland-1"), &mut w),
            (Outcome::Takes, did(&TAKES))
        );
        assert_eq!(
            w.asked.into_inner(),
            [GivesWay::LoginManagerOrOlder, GivesWay::LoginManager],
            "then a login manager's started meanwhile"
        );
    }

    #[test]
    fn a_login_managers_session_started_while_it_publishes_keeps_the_target() {
        assert_eq!(
            run(&tty(), Some("wayland-1"), &mut fake(&[false, true], &[])),
            (Outcome::Yields, did(&TAKES[..3])),
            "the newer session restarts the target on its own display"
        );
    }

    fn dm() -> SessionEnv {
        SessionEnv {
            logind_session: Some("7".into()),
            ..tty()
        }
    }

    #[test]
    fn a_login_managers_session_takes_the_user_manager_back_once_the_newer_one_ends() {
        let mut w = fake(&[true], &[]);
        assert_eq!(
            run(&dm(), Some("wayland-1"), &mut w),
            (Outcome::Stays, vec![]),
            "while the newer session runs"
        );
        assert_eq!(w.asked.into_inner(), [GivesWay::NewerLoginManager]);
        let mut w = fake(&[false], &[]);
        assert_eq!(
            run(&dm(), Some("wayland-1"), &mut w),
            (Outcome::Takes, did(&TAKES))
        );
        assert_eq!(
            w.asked.into_inner(),
            [GivesWay::NewerLoginManager, GivesWay::NewerLoginManager]
        );
    }

    #[test]
    fn a_login_managers_session_asks_for_no_names_while_the_user_manager_names_no_other_display() {
        for manager in [None, Some("wayland-0")] {
            assert_eq!(
                run(&dm(), manager, &mut fake(&[false], &[])),
                (Outcome::Stays, vec![]),
                "{manager:?}"
            );
        }
    }

    #[test]
    fn a_login_managers_session_between_an_older_and_an_ended_newer_one_keeps_the_target() {
        let mut w = fake(&[], &[]);
        w.older_login_manager = true;
        assert_eq!(
            run(&dm(), Some("wayland-1"), &mut w),
            (Outcome::Takes, did(&TAKES))
        );
    }

    #[test]
    fn a_run_nested_in_a_login_managers_session_takes_back_once_the_newer_one_ends() {
        let nested_dm = SessionEnv {
            parent: vec![("WAYLAND_DISPLAY", "wayland-5".into())],
            ..dm()
        };
        assert_eq!(
            run(&nested_dm, Some("wayland-1"), &mut fake(&[true], &[])),
            (Outcome::Stays, vec![])
        );
        assert_eq!(
            run(
                &nested_dm,
                Some("wayland-1"),
                &mut fake(&[false], &["wayland-5"])
            ),
            (Outcome::Publishes, stops(false)),
            "the parent still runs"
        );
        assert_eq!(
            run(&nested_dm, Some("wayland-1"), &mut fake(&[false], &[])),
            (Outcome::Takes, did(&TAKES)),
            "the parent is gone"
        );
    }

    fn nested() -> SessionEnv {
        SessionEnv {
            parent: vec![("WAYLAND_DISPLAY", "wayland-5".into())],
            defers_user_units: true,
            ..tty()
        }
    }

    /// `TAKES` up to the publish, then the stop of the ended session's target and backend.
    fn stops(frontend: bool) -> Vec<String> {
        let mut v = did(&TAKES[..3]);
        let mut stop = "systemctl --user --no-block stop reprise-session.target \
                        reprise-portal.service"
            .to_string();
        if frontend {
            stop += " xdg-desktop-portal.service";
        }
        v.push(stop);
        v
    }

    /// The ended session's target held a dead display: a nested run restarts it with its parent
    /// gone, and stops it while the parent still runs.
    #[test]
    fn a_run_nested_in_a_text_login_takes_back_as_that_text_login_would() {
        assert_eq!(
            run(&nested(), Some("wayland-1"), &mut fake(&[true], &[])),
            (Outcome::Stays, vec![])
        );
        assert_eq!(
            run(&nested(), Some("wayland-1"), &mut fake(&[false], &[])),
            (Outcome::Takes, did(&TAKES))
        );
        assert_eq!(
            run(
                &nested(),
                Some("wayland-1"),
                &mut fake(&[false], &["wayland-5"])
            ),
            (Outcome::Publishes, stops(false))
        );
    }

    /// The parent may hold portal sessions of its own on the frontend.
    #[test]
    fn a_nested_run_stops_the_portal_frontend_only_when_it_served_the_ended_session() {
        let frontend = |display| {
            let mut w = fake(&[false], &["wayland-5"]);
            w.frontend = Some(display);
            run(&nested(), Some("wayland-1"), &mut w)
        };
        assert_eq!(frontend("wayland-1"), (Outcome::Publishes, stops(true)));
        assert_eq!(frontend("wayland-5"), (Outcome::Publishes, stops(false)));
    }

    #[test]
    fn a_login_managers_session_started_during_a_nested_take_back_keeps_the_target() {
        assert_eq!(
            run(
                &nested(),
                Some("wayland-1"),
                &mut fake(&[false, true], &["wayland-5"])
            ),
            (Outcome::Yields, did(&TAKES[..3])),
            "started before the stop: nothing is stopped"
        );
        let mut queued = stops(false);
        queued.push("systemctl --user --no-block start reprise-session.target".into());
        assert_eq!(
            run(
                &nested(),
                Some("wayland-1"),
                &mut fake(&[false, false, true], &["wayland-5"])
            ),
            (Outcome::Yields, queued),
            "started during the stop: its target start is queued again"
        );
    }

    /// After a take-back that left the target to the parent, the user manager has the run's own
    /// display; once the parent is gone too, the target is the run's.
    #[test]
    fn a_nested_run_takes_the_target_once_its_parent_ends() {
        let published = SessionEnv {
            defers_user_units: false,
            ..nested()
        };
        assert_eq!(
            run(&published, Some("wayland-0"), &mut fake(&[false], &[])),
            (Outcome::Takes, did(&TAKES))
        );
        assert_eq!(
            run(
                &published,
                Some("wayland-0"),
                &mut fake(&[false], &["wayland-5"])
            ),
            (Outcome::Names, did(&["names"])),
            "the parent still runs"
        );
        let took = SessionEnv {
            took_target: true,
            ..published
        };
        assert_eq!(
            run(&took, Some("wayland-0"), &mut fake(&[false], &[])),
            (Outcome::Names, did(&["names"])),
            "the target is already the run's"
        );
    }

    #[test]
    fn the_frontends_display_is_read_from_its_environment() {
        let environ = b"HOME=/home/u\0WAYLAND_DISPLAY=wayland-1\0DISPLAY=:1\0";
        assert_eq!(wayland_display_of(environ).as_deref(), Some("wayland-1"));
        assert_eq!(wayland_display_of(b"HOME=/home/u\0"), None);
    }

    #[test]
    fn a_holders_displays_are_the_wayland_locks_it_holds_open() {
        let open = [
            "/run/user/1000/wayland-1.lock",
            "/run/user/1000/wayland-1",
            "/tmp/elsewhere/wayland-9.lock",
            "/run/user/1000/sub/x.lock",
            "/dev/null",
        ]
        .map(PathBuf::from);
        assert_eq!(
            displays_held(open, Path::new("/run/user/1000")),
            [
                "wayland-1",
                "/tmp/elsewhere/wayland-9",
                "/run/user/1000/sub/x"
            ]
        );
    }

    #[test]
    fn the_tray_holder_is_another_sessions_compositor_or_a_run_outside_every_session() {
        use crate::spawn::{Open, Own, Proc};
        let own = Own {
            pid: 1,
            comm: "reprise\n".into(),
            uid: 1000,
            session: Some("3".into()),
            launches: Some("3".into()),
            runtime: Some("/run/user/1000".into()),
            locks: vec![(40, 2)],
            started: None,
        };
        let holder = |cgroup: &str| Proc {
            pid: 2,
            comm: "reprise\n".into(),
            uid: 1000,
            cgroup: format!("0::/user.slice/user-1000.slice/{cgroup}\n"),
            stat: "2 (reprise) S 9999 2 2 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 77 0".into(),
            open: vec![Open {
                path: "/run/user/1000/wayland-2.lock".into(),
                id: Some((40, 2)),
            }],
        };
        let of = |p: Proc| holder_from(&p, &own).map(|h| (h.displays, h.session));
        let displays = vec!["wayland-2".to_string()];
        assert_eq!(
            of(holder("session-5.scope")),
            Some((displays.clone(), Some("5".into())))
        );
        assert_eq!(of(holder("session-3.scope")), None, "this session");
        let unit = "user@1000.service/app.slice/reprise-headless.service";
        assert_eq!(of(holder(unit)), Some((displays, None)));
        let private = Proc {
            open: vec![Open {
                path: "/run/user/1000/wayland-2.lock".into(),
                id: Some((41, 2)),
            }],
            ..holder(unit)
        };
        assert_eq!(of(private), None, "a private copy of the lock's path");
        let renamed = Proc {
            comm: "reprise-portal\n".into(),
            ..holder("session-5.scope")
        };
        assert_eq!(of(renamed), None, "another program");
    }

    #[test]
    fn sessions_holding_only_a_view_name_are_followed_from_before_and_after_the_watch_starts() {
        use futures_util::stream::StreamExt;
        let Some(bus) = reprisebus::testbus::bus() else {
            return;
        };
        zbus::block_on(async {
            let connect = || reprisebus::testbus::connect(&bus.1);
            let tray = reprisebus::tray::NAME;
            let keeping = connect().await;
            let kept = zbus::fdo::RequestNameFlags::DO_NOT_QUEUE;
            keeping.request_name_with_flags(tray, kept).await.unwrap();
            let earlier = connect().await;
            let held = reprisebus::view::name("6").unwrap();
            earlier.request_name(held.as_str()).await.unwrap();
            let watching = connect().await;
            let dbus = zbus::fdo::DBusProxy::new(&watching).await.unwrap();
            let mut owners = owners(&watching, &dbus).await.unwrap();
            let next = async |owners: &mut futures_util::stream::BoxStream<'static, String>| {
                let late = async {
                    async_io::Timer::after(reprisebus::testbus::CEILING).await;
                    None
                };
                futures_lite::future::or(owners.next(), late).await
            };
            let unique = |c: &zbus::Connection| c.unique_name().map(|n| n.to_string());
            assert_eq!(next(&mut owners).await, unique(&keeping), "{tray}'s owner");
            assert_eq!(next(&mut owners).await, unique(&earlier), "{held}'s owner");
            let newer = connect().await;
            assert!(newer.request_name(tray).await.is_err(), "{tray} is kept");
            let view = reprisebus::view::name("7").unwrap();
            newer.request_name(view.as_str()).await.unwrap();
            assert_eq!(next(&mut owners).await, unique(&newer), "{view}'s owner");
        });
    }

    #[test]
    fn a_failed_list_of_names_still_reads_the_trays_owner() {
        let tray = reprisebus::tray::NAME;
        let view = reprisebus::view::name("6").unwrap();
        let listed = [tray, view.as_str(), "org.freedesktop.Notifications", ":1.4"]
            .map(|n| zbus::names::OwnedBusName::try_from(n).unwrap());
        assert_eq!(first_names(Ok(listed.to_vec())), [tray, view.as_str()]);
        let failed = zbus::fdo::Error::Failed("no reply".into());
        assert_eq!(first_names(Err(failed)), [tray]);
    }

    #[test]
    fn a_text_login_takes_back_from_the_older_of_two_sessions_once_both_ended() {
        let holder = |display: &str, session: &str| Holder {
            displays: vec![display.into()],
            session: Some(session.into()),
        };
        let mut holders = Holders::default();
        let first = holders.add(holder("wayland-2", "5"));
        let second = holders.add(holder("wayland-3", "6"));
        holders.exited(second);
        let seen = holders.start();
        let mut w = fake(&[true], &[]);
        let outcome = take_back(&tty(), Some("wayland-3"), &displays(&seen), &mut w);
        assert_eq!(outcome, Outcome::Stays, "the first session still runs");
        holders.done(outcome);
        // The first session took the user manager back before it ended.
        holders.exited(first);
        let seen = holders.start();
        let mut w = fake(&[false], &[]);
        let outcome = take_back(&tty(), Some("wayland-2"), &displays(&seen), &mut w);
        assert_eq!(outcome, Outcome::Takes);
        holders.done(outcome);
        assert!(holders.start().is_empty(), "both exits handled");
    }

    #[test]
    fn a_holder_is_forgotten_only_once_a_take_back_after_its_exit_did_more_than_stay() {
        let mut holders = Holders::default();
        let id = holders.add(Holder::default());
        assert_eq!(holders.start().len(), 1);
        holders.exited(id);
        holders.done(Outcome::Names);
        assert_eq!(holders.start().len(), 1, "it exited during that take-back");
        holders.done(Outcome::Stays);
        assert_eq!(
            holders.start().len(),
            1,
            "it may still have counted as running"
        );
        holders.done(Outcome::Names);
        assert!(holders.start().is_empty());
    }

    #[test]
    fn a_holder_whose_exit_cannot_be_followed_is_forgotten_once_a_take_back_did_more_than_stay() {
        let mut holders = Holders::default();
        holders.follow(Holder::default(), |_| true);
        holders.follow(Holder::default(), |_| false);
        assert_eq!(holders.start().len(), 2, "both read by the next take-back");
        holders.done(Outcome::Names);
        assert_eq!(holders.start().len(), 1, "the followed one still runs");
    }

    #[test]
    fn the_session_given_way_to_is_the_newest_on_the_managers_display() {
        let holder = |display: &str, session: &str| Holder {
            displays: vec![display.into()],
            session: Some(session.into()),
        };
        let seen = [holder("wayland-2", "5"), holder("wayland-3", "6")];
        assert_eq!(given_way(&seen, Some("wayland-2")).as_deref(), Some("5"));
        assert_eq!(
            given_way(&seen, None).as_deref(),
            Some("6"),
            "else the newest"
        );
        assert_eq!(given_way(&[], None), None);
    }

    #[test]
    fn a_display_with_a_listener_accepts_and_a_gone_one_does_not() {
        let dir = std::env::temp_dir().join(format!("takeback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("wayland-7");
        let _ = std::fs::remove_file(&socket);
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        assert!(socket_accepts(&socket));
        crate::harness::hang_up(&listener);
        drop(listener);
        assert!(!socket_accepts(&socket), "a socket file nobody listens on");
        std::fs::remove_file(&socket).unwrap();
        assert!(!socket_accepts(&socket), "no socket file");
        std::fs::remove_dir(&dir).unwrap();
    }
}
