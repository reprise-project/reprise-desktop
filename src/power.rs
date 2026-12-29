//! The laptop side: power source, lid, power and sleep buttons, whose logind handling a `block`
//! inhibitor holds off for the config's actions, and the logind session's lock signals and hints.

use std::os::fd::OwnedFd;
use std::time::Duration;

use reprisebus::login::LOGIN_MANAGER_WHO;
use reprisebus::{Changed, On, charge, prop, property};
use reprisekit::controls::osd::Level;
use smithay::{
    backend::input::{Keycode, Switch, SwitchState},
    output::Output,
    reexports::calloop::{RegistrationToken, channel::Sender},
};
use zbus::{Connection, Proxy};
use zbus::{OwnedFd as ZOwnedFd, OwnedObjectPath};

use crate::compositor::State;
use crate::config::PowerAction;
use crate::fsjobs::on_loop;
use crate::lockview::Origin;
use crate::sessionend::{Act, SleepBy, sleep_by};
use crate::sessionlock::CoverWait;

const UPOWER_NAME: &str = "org.freedesktop.UPower";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
/// All of the computer's batteries as one, under a path that UPower promises.
const BATTERY_PATH: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
pub(crate) const LOGIN1_NAME: &str = "org.freedesktop.login1";
pub(crate) const LOGIN1_PATH: &str = "/org/freedesktop/login1";
pub(crate) const LOGIN1_MANAGER: &str = "org.freedesktop.login1.Manager";
pub(crate) const LOGIN1_SESSION: &str = "org.freedesktop.login1.Session";
const SYSTEMD_NAME: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";
/// The display manager's seat at the session's `XDG_SEAT_PATH`.
const DM_NAME: &str = "org.freedesktop.DisplayManager";
const DM_SEAT: &str = "org.freedesktop.DisplayManager.Seat";
/// Well under logind's `InhibitDelayMaxSec` (5 s by default).
const COVER_WAIT: Duration = Duration::from_millis(2000);
/// How long after a question that logind or UPower did not answer it is asked again.
pub(crate) const DELAY_RETRY: Duration = Duration::from_secs(30);
/// How long after logind refused a hint it is sent again.
const HINT_RETRY: Duration = Duration::from_secs(5);
/// How long a closed lid with no external output waits before its action when closing didn't cause
/// that state (the lid at startup, reported before any output exists, the last external output
/// leaving, or a wake from sleep with the lid still shut). Gives late outputs (a dock's, a display
/// that drops out briefly) time to show up. logind's `HoldoffTimeoutSec` default.
const LID_GRACE: Duration = Duration::from_secs(30);

pub(crate) enum Report {
    OnBattery(bool),
    /// UPower's `Percentage` of the battery.
    Charge(f64),
    /// Kept until shutdown so logind leaves the lid and buttons to us.
    Inhibitor(OwnedFd),
    /// Taken at startup and after every resume; dropped once the lock cover is on every screen.
    SleepDelay(OwnedFd),
    /// `PrepareForSleep(true)`: the machine sleeps once every delay inhibitor is released.
    Sleeping,
    /// `ListInhibitors` read again.
    Inhibitors(Vec<Inhibitor>),
    /// The login screen's hold on logind's lid switch, for a remote client elsewhere.
    LidHold(OwnedFd),
    Resumed,
    Lock,
    Unlock,
    /// The session's `State` read `closing`: its leader is gone.
    Closing,
    /// The display manager's seat answers `CanSwitch` true.
    GreeterSwitch,
    /// `org.freedesktop.login1` changed hands: a restarted logind keeps no hints.
    LogindRestarted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    Locked(bool),
    Idle(bool),
}

/// What the loop asks of its logind session object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    Hint(Hint),
    /// Read `State`; a `closing` session is reported.
    State,
    /// Take logind's lid switch for the login screen, answered by `Report::LidHold`.
    HoldLid,
    /// Ask the display manager's seat for its login screen (`SwitchToGreeter`).
    SwitchToGreeter,
}

/// The hints logind heard, or hears once the loop starts, so each goes out only on change.
/// Both start false, as for a new session.
#[derive(Default)]
struct SessionHints {
    locked: bool,
    idle: bool,
}

impl SessionHints {
    fn changed(&mut self, h: Hint) -> bool {
        let (slot, v) = match h {
            Hint::Locked(v) => (&mut self.locked, v),
            Hint::Idle(v) => (&mut self.idle, v),
        };
        std::mem::replace(slot, v) != v
    }
}

#[derive(Default)]
pub struct PowerState {
    pub on_battery: bool,
    /// Whole percent, as reprise-power rounds it for its alarms; `None` until UPower says it.
    charge: Option<u32>,
    /// UPower has reported `on_battery` once: a change after that is a charger plugged in or out.
    battery_heard: bool,
    _inhibitor: Option<OwnedFd>,
    sleep_delay: Option<OwnedFd>,
    cover_wait: Option<CoverWait<Output>>,
    cover_timer: Option<RegistrationToken>,
    hints: SessionHints,
    calls: Option<async_channel::Sender<Call>>,
    pub lid_closed: bool,
    /// The built-in panels `follow_lid` took out of the layout and that are not back yet: the ones
    /// an opening lid puts back.
    lid_took: Vec<String>,
    /// Runs the lid action `LID_GRACE` after arming if the lid is still closed with no external output.
    lid_timer: Option<RegistrationToken>,
    /// A hold refused the lid's sleep, which runs again without it.
    lid_waits: bool,
    /// The panels in the layout that a shut lid darkened, with the brightness each had.
    darkened: Vec<(String, u8)>,
    /// What `remote_control_changed` last saw of `State::remote_controlled`.
    remote: bool,
    /// A remote client works in another session on this machine (`remote_elsewhere`).
    pub remote_elsewhere: bool,
    /// The login screen's hold on logind's lid switch while `remote_elsewhere`.
    lid_hold: Option<OwnedFd>,
    /// The display manager's seat can bring its login screen for Switch User.
    pub greeter_switch: bool,
}

/// One of logind's `ListInhibitors`: what, who, why, mode, uid, pid.
pub type Inhibitor = (String, String, String, String, u32, u32);

/// Whether the login manager holds sleep off for a remote client: a `block` inhibitor on `sleep`
/// that root holds in its name.
pub fn remote_elsewhere(inhibitors: &[Inhibitor]) -> bool {
    inhibitors.iter().any(|(what, who, _, mode, uid, _)| {
        who == LOGIN_MANAGER_WHO
            && mode == "block"
            && *uid == 0
            && what.split(':').any(|w| w == "sleep")
    })
}

/// The login manager's sleep inhibitor came or went: idle re-arms, and a shut lid's panels go
/// dark or come back as under remote control.
pub(crate) fn remote_elsewhere_changed(state: &mut State, elsewhere: bool) {
    if std::mem::replace(&mut state.power.remote_elsewhere, elsewhere) == elsewhere {
        return;
    }
    log::info!(
        "power: a remote client in another session {}",
        if elsewhere { "connected" } else { "left" }
    );
    if state.host == crate::compositor::Host::Greeter {
        hold_lid(state, elsewhere);
    }
    crate::idle::arm(state);
    remote_lid(state);
}

/// The login screen takes logind's lid switch while a remote client works elsewhere and lets
/// it go when the client leaves.
fn hold_lid(state: &mut State, hold: bool) {
    if !hold {
        state.power.lid_hold = None;
    } else if let Some(tx) = &state.power.calls
        && state.power.lid_hold.is_none()
    {
        let _ = tx.try_send(Call::HoldLid);
    }
}

/// Whether a remote client holds the lid's action off: this session's or another's.
fn remote_held(state: &State) -> bool {
    state.remote_controlled() || state.power.remote_elsewhere
}

pub(crate) async fn login1(conn: &Connection) -> Proxy<'static> {
    let login1 = Proxy::new(conn, LOGIN1_NAME, LOGIN1_PATH, LOGIN1_MANAGER).await;
    login1.expect("constant names")
}

/// Runs on the D-Bus thread until the bus goes away.
async fn run(
    reports: Sender<Report>,
    calls: async_channel::Receiver<Call>,
    seat_path: Option<String>,
) {
    let conn = match system_bus().await {
        Ok(c) => c,
        Err(e) => {
            log::info!("power: no system bus ({e}); always plugged in");
            return;
        }
    };
    let login1 = login1(&conn).await;
    let (session_login1, session_reports) = (login1.clone(), reports.clone());
    reprisebus::thread::start("power-session", move || {
        zbus::block_on(async move {
            let path =
                answered("session", DELAY_RETRY, async || session_path(&session_login1).await);
            let path = path.await;
            let conn = session_login1.connection();
            let seat = match seat_path {
                Some(path) => greeter_seat(conn, &path).await,
                None => None,
            };
            // Uncached: logind sends no change signal for `State`.
            let session =
                reprisebus::uncached(conn, LOGIN1_NAME, path.as_str(), LOGIN1_SESSION).await;
            let session = session.expect("a path of the bus's own type");
            watch_session(conn.clone(), session, seat, calls, session_reports, HINT_RETRY).await;
        });
    });
    spawn_inhibitor_watch(reports.clone());
    let sleep = watch_sleep(login1.clone(), reports.clone(), DELAY_RETRY);
    std::thread::Builder::new()
        .name("power-sleep".into())
        .spawn(move || zbus::block_on(sleep))
        .ok();
    let keys = async {
        let what = "handle-lid-switch:handle-power-key:handle-suspend-key";
        let why = "the compositor handles the lid and the buttons";
        let _ = reports.send(Report::Inhibitor(hold(&login1, what, why, DELAY_RETRY).await));
    };
    futures_lite::future::zip(keys, watch_battery(&conn, &reports, DELAY_RETRY)).await;
}

/// What `ask` gives once logind answers it, asked again every `retry`.
async fn answered<T>(what: &str, retry: Duration, ask: impl AsyncFn() -> zbus::Result<T>) -> T {
    let mut level = log::Level::Info;
    loop {
        match ask().await {
            Ok(answer) => return answer,
            Err(e) => log::log!(level, "{what}: {e}; logind is asked again in {retry:?}"),
        }
        level = log::Level::Debug;
        async_io::Timer::after(retry).await;
    }
}

/// logind's block inhibitor of `what`, asked for every `retry` until it gives one. Until then
/// logind acts on those keys itself.
pub(crate) async fn hold(login1: &Proxy<'_>, what: &str, why: &str, retry: Duration) -> OwnedFd {
    answered(what, retry, async || inhibit(login1, what, why, "block").await).await
}

async fn inhibit(login1: &Proxy<'_>, what: &str, why: &str, mode: &str) -> zbus::Result<OwnedFd> {
    let reply = login1.call_method("Inhibit", &(what, "reprise", why, mode)).await?;
    Ok(reply.body().deserialize::<ZOwnedFd>()?.into())
}

/// Reports the charger and the charge at the start, on each change and when UPower comes late or
/// again. As plugged in until UPower answers; while it is there and does not, asked every `retry`.
async fn watch_battery(conn: &Connection, reports: &Sender<Report>, retry: Duration) {
    use futures_util::stream::StreamExt;
    let upower = reprisebus::uncached(conn, UPOWER_NAME, UPOWER_PATH, UPOWER_NAME).await;
    let upower = upower.expect("constant names");
    // Subscribe before the first read so a flip in between is not lost. Only
    // UPower's own broadcasts get through (see `reprisebus::signals`).
    let on = [On::changed(UPOWER_PATH, UPOWER_NAME), On::changed(BATTERY_PATH, charge::DEVICE)];
    let mut changes = reprisebus::signals(conn, UPOWER_NAME, &on).await;
    let mut ask_again = !read_battery(&upower, reports).await;
    loop {
        let wait = async {
            async_io::Timer::after(retry).await;
            None
        };
        // The first read starts UPower. Later ones never do, as someone may have stopped it.
        let there = ask_again && reprisebus::on_bus(conn, UPOWER_NAME).await == Some(true);
        let next = match there {
            true => futures_lite::future::or(async { Some(changes.next().await) }, wait).await,
            false => Some(changes.next().await),
        };
        let msg = match next {
            Some(None) => return,
            Some(Some(reprisebus::Signal::Message(msg))) => msg,
            None => {
                ask_again = !read_battery(&upower, reports).await;
                continue;
            }
            Some(Some(reprisebus::Signal::OwnerChanged)) => {
                let there = reprisebus::on_bus(conn, UPOWER_NAME).await == Some(true);
                ask_again = there && !read_battery(&upower, reports).await;
                continue;
            }
        };
        let changed = Changed::of(&msg).unwrap_or_default().props;
        if let Some(v) = prop(&changed, "OnBattery") {
            let _ = reports.send(Report::OnBattery(v));
        }
        if let Some(v) = prop(&changed, "Percentage") {
            let _ = reports.send(Report::Charge(v));
        }
    }
}

/// Whether UPower answered.
async fn read_battery(upower: &Proxy<'_>, reports: &Sender<Report>) -> bool {
    let conn = upower.connection();
    let read = async {
        let _ = reports.send(Report::OnBattery(upower.get_property("OnBattery").await?));
        let charge =
            property(conn, UPOWER_NAME, BATTERY_PATH, charge::DEVICE, "Percentage").await?;
        let _ = reports.send(Report::Charge(charge));
        zbus::Result::Ok(())
    };
    let read = read.await.inspect_err(|e| log::info!("UPower does not answer: {e}"));
    read.is_ok()
}

/// By `XDG_SESSION_ID`, else by our pid. Not `session/auto`, which is the
/// D-Bus caller's session as logind sees it and may be another one.
pub(crate) async fn session_path(login1: &Proxy<'_>) -> zbus::Result<OwnedObjectPath> {
    let reply = match std::env::var("XDG_SESSION_ID") {
        Ok(id) if !id.is_empty() => login1.call_method("GetSession", &(id,)).await?,
        _ => login1.call_method("GetSessionByPID", &(std::process::id(),)).await?,
    };
    reply.body().deserialize()
}

/// Whether a power off or reboot is under way, blocking: logind prepares one, or systemd queued
/// `shutdown.target` (a `[power]` command going around logind). Both are read at once.
pub fn shutting_down() -> bool {
    match reprisebus::system() {
        Ok(conn) => {
            let both = futures_lite::future::zip(preparing(&conn), shutdown_queued(&conn));
            let (preparing, queued) = reprisebus::wait(both);
            preparing || queued
        }
        Err(e) => {
            log::warn!("power: shutting down: {e}");
            false
        }
    }
}

/// logind's `PreparingForShutdown` on `conn`; false when logind does not answer.
async fn preparing(conn: &Connection) -> bool {
    let read = async {
        let login1 = reprisebus::uncached(conn, LOGIN1_NAME, LOGIN1_PATH, LOGIN1_MANAGER).await?;
        login1.get_property::<bool>("PreparingForShutdown").await
    };
    read.await.unwrap_or_else(|e| {
        log::warn!("power: PreparingForShutdown: {e}");
        false
    })
}

/// Whether systemd on `conn` has a start job queued for `shutdown.target`, which every power off,
/// reboot, halt and kexec pulls in; false when systemd does not answer.
async fn shutdown_queued(conn: &Connection) -> bool {
    type Job = (u32, String, String, String, OwnedObjectPath, OwnedObjectPath);
    let read = async {
        let systemd = Proxy::new(conn, SYSTEMD_NAME, SYSTEMD_PATH, SYSTEMD_MANAGER).await?;
        systemd.call::<_, _, Vec<Job>>("ListJobs", &()).await
    };
    match read.await {
        Ok(jobs) => {
            (jobs.iter()).any(|(_, unit, kind, ..)| unit == "shutdown.target" && kind == "start")
        }
        Err(e) => {
            log::warn!("power: systemd's jobs: {e}");
            false
        }
    }
}

/// The display manager's seat at `path` when it answers `CanSwitch` true.
async fn greeter_seat(conn: &Connection, path: &str) -> Option<Proxy<'static>> {
    let read = async {
        let seat = reprisebus::uncached(conn, DM_NAME, path, DM_SEAT).await?;
        let can = seat.get_property::<bool>("CanSwitch").await?;
        zbus::Result::Ok(can.then_some(seat))
    };
    match read.await {
        Ok(Some(seat)) => {
            log::info!("power: the display manager's seat {path} can switch users");
            Some(seat)
        }
        Ok(None) => {
            log::info!("power: the display manager's seat {path} cannot switch users");
            None
        }
        Err(e) => {
            log::info!("power: the display manager's seat {path}: {e}; no Switch User");
            None
        }
    }
}

/// Only logind's own broadcasts get through (see `reprisebus::signals`), so a
/// spoofed `Unlock` cannot end the lock. `seat` takes `Call::SwitchToGreeter`, and is reported
/// as `Report::GreeterSwitch` once this loop is there to take it.
async fn watch_session(
    conn: Connection,
    session: Proxy<'static>,
    seat: Option<Proxy<'static>>,
    calls: async_channel::Receiver<Call>,
    reports: Sender<Report>,
    retry: Duration,
) {
    use futures_util::stream::StreamExt;
    if seat.is_some() {
        let _ = reports.send(Report::GreeterSwitch);
    }
    let signals = async {
        let path = session.path();
        let rules = ["Lock", "Unlock"].map(|m| On::signal(path.as_str(), LOGIN1_SESSION, m));
        let mut stream = reprisebus::signals(&conn, LOGIN1_NAME, &rules).await;
        while let Some(sig) = stream.next().await {
            let m = match sig {
                reprisebus::Signal::Message(m) => m,
                reprisebus::Signal::OwnerChanged => {
                    let _ = reports.send(Report::LogindRestarted);
                    continue;
                }
            };
            let r = match m.header().member().map(|m| m.as_str()) {
                Some("Lock") => Report::Lock,
                Some("Unlock") => Report::Unlock,
                _ => continue,
            };
            let _ = reports.send(r);
        }
    };
    let setter = async {
        // Each hint logind refused, by kind, until it lands or a newer one of its kind comes.
        let mut unsent: [Option<Hint>; 2] = [None, None];
        let kind = |h: Hint| match h {
            Hint::Locked(_) => 0,
            Hint::Idle(_) => 1,
        };
        loop {
            let next = if unsent.iter().any(Option::is_some) {
                let wait = async {
                    async_io::Timer::after(retry).await;
                    None
                };
                futures_lite::future::or(async { Some(calls.recv().await) }, wait).await
            } else {
                Some(calls.recv().await)
            };
            let hints: Vec<Hint> = match next {
                None => unsent.iter_mut().filter_map(Option::take).collect(),
                Some(Err(_)) => return,
                Some(Ok(Call::Hint(h))) => {
                    unsent[kind(h)] = None;
                    vec![h]
                }
                Some(Ok(Call::State)) => {
                    match session.get_property::<String>("State").await {
                        Ok(s) if s == "closing" => {
                            let _ = reports.send(Report::Closing);
                        }
                        Ok(_) => {}
                        Err(e) => log::debug!("power: reading the session's State: {e}"),
                    }
                    continue;
                }
                Some(Ok(Call::HoldLid)) => continue,
                Some(Ok(Call::SwitchToGreeter)) => {
                    match &seat {
                        Some(seat) => {
                            if let Err(e) = seat.call_method("SwitchToGreeter", &()).await {
                                log::warn!("power: SwitchToGreeter failed: {e}");
                            }
                        }
                        None => log::warn!("power: Switch User with no display manager seat"),
                    }
                    continue;
                }
            };
            for h in hints {
                let (method, v) = match h {
                    Hint::Locked(v) => ("SetLockedHint", v),
                    Hint::Idle(v) => ("SetIdleHint", v),
                };
                if let Err(e) = session.call_method(method, &(v,)).await {
                    if next.is_some() {
                        log::warn!("power: {method}({v}) failed: {e}; sent again every {retry:?}");
                    }
                    unsent[kind(h)] = Some(h);
                }
            }
        }
    };
    futures_lite::future::zip(signals, setter).await;
}

/// Whether the delay inhibitor was taken; a refusal logs at info when `loud`, else at debug.
async fn take_sleep_delay(login1: &Proxy<'_>, reports: &Sender<Report>, loud: bool) -> bool {
    match inhibit(login1, "sleep", "locking the screen before sleep", "delay").await {
        Ok(fd) => {
            let _ = reports.send(Report::SleepDelay(fd));
            true
        }
        Err(e) => {
            let level = if loud { log::Level::Info } else { log::Level::Debug };
            log::log!(
                level,
                "power: no sleep delay inhibitor ({e}); asked again in {retry:?}",
                retry = DELAY_RETRY
            );
            false
        }
    }
}

/// `true` hands the loop the moment to lock (it drops the fd once the cover is on screen, letting
/// the sleep go on); `false` is the resume, when the inhibitor is taken again. A refused inhibitor
/// is asked for again every `retry` until one is taken or a sleep starts without it.
async fn watch_sleep(login1: Proxy<'static>, reports: Sender<Report>, retry: Duration) {
    use futures_util::stream::StreamExt;
    // Only logind's own broadcast is acted on (see `reprisebus::signals`), so a
    // spoofed `PrepareForSleep` cannot lock the screen or move the inhibitor.
    let on = On::signal(LOGIN1_PATH, LOGIN1_MANAGER, "PrepareForSleep");
    let mut signals = reprisebus::signals(login1.connection(), LOGIN1_NAME, &[on]).await;
    let mut ask_again = !take_sleep_delay(&login1, &reports, true).await;
    loop {
        let next = if ask_again {
            let wait = async {
                async_io::Timer::after(retry).await;
                None
            };
            futures_lite::future::or(async { Some(signals.next().await) }, wait).await
        } else {
            Some(signals.next().await)
        };
        let Some(sig) = next else {
            ask_again = !take_sleep_delay(&login1, &reports, false).await;
            continue;
        };
        let Some(sig) = sig else {
            return;
        };
        let reprisebus::Signal::Message(msg) = sig else {
            continue;
        };
        let Ok(starting) = msg.body().deserialize::<bool>() else {
            continue;
        };
        if starting {
            // One taken now would hold this sleep back past the cover.
            ask_again = false;
            let _ = reports.send(Report::Sleeping);
        } else {
            let _ = reports.send(Report::Resumed);
            ask_again = !take_sleep_delay(&login1, &reports, true).await;
        }
    }
}

/// A system bus connection whose calls give up after [`reprisebus::METHOD_TIMEOUT`].
async fn system_bus() -> zbus::Result<Connection> {
    zbus::connection::Builder::system().method_timeout(reprisebus::METHOD_TIMEOUT).build().await
}

/// Runs [`watch_inhibitors`] on a thread and a connection of its own, so a stall there holds
/// back no other watcher's signals.
fn spawn_inhibitor_watch(reports: Sender<Report>) {
    let watch = async move {
        match system_bus().await {
            Ok(conn) => watch_inhibitors(login1(&conn).await, reports).await,
            Err(e) => log::info!("no system bus for the inhibitor list ({e})"),
        }
    };
    std::thread::Builder::new()
        .name("power-inhibitors".into())
        .spawn(move || zbus::block_on(watch))
        .ok();
}

/// logind's `BlockInhibited` changes as block inhibitors come and go; each change, and each new
/// logind, reads `ListInhibitors` again. Only logind's own broadcasts get through. Changes that
/// arrive during a read cost one more read.
async fn watch_inhibitors(login1: Proxy<'static>, reports: Sender<Report>) {
    use futures_util::stream::StreamExt;
    let on = On::changed(LOGIN1_PATH, LOGIN1_MANAGER);
    let mut changes = reprisebus::signals(login1.connection(), LOGIN1_NAME, &[on]).await;
    let mut read = true;
    loop {
        if read {
            let call = read_inhibitors(&login1, &reports);
            match reprisebus::while_reading(&mut changes, call, block_changed).await {
                Some(((), again)) => read = again,
                None => return,
            }
            continue;
        }
        match changes.next().await {
            Some(sig) => read = block_changed(&sig),
            None => return,
        }
    }
}

/// Whether `sig` is a new logind or a change of its `BlockInhibited`.
fn block_changed(sig: &reprisebus::Signal) -> bool {
    let reprisebus::Signal::Message(msg) = sig else {
        return true;
    };
    let Ok((iface, changed, invalidated)) = msg.body().deserialize::<(
        String,
        std::collections::HashMap<String, zbus::OwnedVariant>,
        Vec<String>,
    )>() else {
        return false;
    };
    let block = "BlockInhibited";
    iface == LOGIN1_MANAGER
        && (changed.contains_key(block) || invalidated.iter().any(|p| p == block))
}

async fn read_inhibitors(login1: &Proxy<'_>, reports: &Sender<Report>) {
    let list = match login1.call_method("ListInhibitors", &()).await {
        Ok(reply) => reply.body().deserialize::<Vec<Inhibitor>>(),
        Err(e) => Err(e),
    };
    match list {
        Ok(list) => {
            let _ = reports.send(Report::Inhibitors(list));
        }
        Err(e) => log::info!("power: no ListInhibitors ({e}); no remote client seen elsewhere"),
    }
}

pub(crate) fn report(state: &mut State, r: Report) {
    match r {
        Report::Inhibitor(fd) => state.power._inhibitor = Some(fd),
        Report::SleepDelay(fd) => {
            stop_cover_wait(state);
            state.power.sleep_delay = Some(fd);
        }
        Report::Sleeping => {
            crate::sessionend::going_to_sleep(state);
            sleeping(state);
        }
        Report::Inhibitors(list) => {
            remote_elsewhere_changed(state, remote_elsewhere(&list));
            crate::sessionend::holds_changed(state, &list);
        }
        Report::LidHold(fd) => {
            if state.power.remote_elsewhere {
                state.power.lid_hold = Some(fd);
            }
        }
        Report::Resumed => {
            crate::idle::resumed(state);
            state.clock_moved();
            crate::displays::reread(state);
            crate::autozone::resumed(state);
            if state.power.lid_closed {
                arm_lid_check(state);
            }
            crate::lockview::reader_back(state);
        }
        Report::Lock => {
            log::info!("power: logind asks for the lock");
            crate::lockview::lock_all(state);
        }
        Report::Unlock if crate::loginlink::refuses_unlock(state) => {
            log::warn!("power: logind ends the lock off the seat with no reprise-login link; kept");
        }
        Report::Unlock => {
            log::info!("power: logind ends the lock");
            crate::lockview::unlock(state);
        }
        Report::Closing => crate::loginlink::session_closing(state),
        Report::GreeterSwitch => {
            state.power.greeter_switch = true;
            crate::lockview::update(state);
        }
        Report::LogindRestarted => {
            log::info!("power: logind changed hands; the hints go out again");
            send_hints(state);
        }
        Report::Charge(v) => state.power.charge = Some(v.round() as u32),
        Report::OnBattery(v) => {
            let heard = std::mem::replace(&mut state.power.battery_heard, true);
            if state.power.on_battery != v {
                log::info!("power: {}", if v { "on battery" } else { "plugged in" });
                state.power.on_battery = v;
                if !v {
                    crate::sessionend::charger_came(state);
                }
                // The battery's shorter times count from here, not from the last input on mains.
                match v {
                    true => crate::idle::resumed(state),
                    false => crate::idle::arm(state),
                }
                if heard {
                    use repriseaudio::sounds::Event;
                    state.event_sound(if v { Event::PowerUnplug } else { Event::PowerPlug });
                }
            }
        }
    }
}

/// Whether the computer runs on a battery at or under the line of the critical alarm, which Power
/// Options can turn off.
pub fn battery_critical(state: &State) -> bool {
    let (now, set) = (&state.power, &state.config.power);
    now.on_battery
        && set.battery_critical > 0
        && set.critical_action != PowerAction::Nothing
        && now.charge.is_some_and(|charge| charge <= set.battery_critical)
}

/// Whether going to sleep locks, and whether it then waits for the cover: only a held delay
/// inhibitor can hold the sleep back.
fn sleep_plan(lock_on_sleep: bool, has_delay: bool) -> (bool, bool) {
    (lock_on_sleep, lock_on_sleep && has_delay)
}

/// `PrepareForSleep(true)`: lock, then hold logind's delay until every output
/// that is on has presented the cover, or `COVER_WAIT` has passed.
fn sleeping(state: &mut State) {
    if state.power.cover_wait.is_some() {
        return;
    }
    let has_delay = state.power.sleep_delay.is_some();
    let (lock, wait) = sleep_plan(state.config.power.lock_on_sleep, has_delay);
    if lock {
        log::info!("power: sleeping, locking first");
        crate::lockview::lock_all(state);
    }
    if !wait {
        if has_delay {
            release_sleep(state, "sleeping without a lock");
        } else if lock {
            log::info!("power: no delay inhibitor; locking without waiting for the cover");
        }
        return;
    }
    let outputs: Vec<Output> = state.scene.outputs().to_vec();
    let mut armed = Vec::new();
    for o in outputs {
        if crate::backend::output_power(state, &o) == Some(true)
            && !crate::backend::stalled(state, &o)
        {
            crate::backend::schedule(state, &o);
            armed.push(o);
        }
    }
    let wait = CoverWait::new(armed);
    if wait.done() {
        release_sleep(state, "no output to show the cover");
        return;
    }
    state.power.cover_wait = Some(wait);
    state.power.cover_timer = Some(crate::timers::once(&state.handle, COVER_WAIT, |state| {
        state.power.cover_timer = None;
        if state.power.cover_wait.is_some() {
            release_sleep(state, "the cover was not presented in time");
        }
    }));
}

fn stop_cover_wait(state: &mut State) {
    state.power.cover_wait = None;
    if let Some(t) = state.power.cover_timer.take() {
        state.handle.remove(t);
    }
}

pub fn hint(state: &mut State, h: Hint) {
    let p = &mut state.power;
    if p.hints.changed(h)
        && let Some(tx) = &p.calls
    {
        let _ = tx.try_send(Call::Hint(h));
    }
}

/// Asks the display manager's seat for its login screen.
pub fn switch_to_greeter(state: &mut State) {
    if let Some(tx) = &state.power.calls {
        let _ = tx.try_send(Call::SwitchToGreeter);
    }
}

/// Asks logind for the session's `State`; a `closing` one comes back as `Report::Closing`.
pub fn check_closing(state: &mut State) {
    if let Some(tx) = &state.power.calls {
        let _ = tx.try_send(Call::State);
    }
}

/// The calls the loop makes from now on, for a test to read.
#[cfg(test)]
pub fn capture_calls(state: &mut State) -> async_channel::Receiver<Call> {
    let (tx, rx) = async_channel::unbounded();
    attach(state, tx);
    rx
}

/// The calls `calls` holds, past every hint.
#[cfg(test)]
pub fn calls_but_hints(calls: &async_channel::Receiver<Call>) -> Vec<Call> {
    std::iter::from_fn(|| calls.try_recv().ok()).filter(|c| !matches!(c, Call::Hint(_))).collect()
}

/// Hands the loop its calls; both hints go out first, so logind drops what a crashed
/// compositor left and hears a lock set before the loop ran.
fn attach(state: &mut State, tx: async_channel::Sender<Call>) {
    state.power.calls = Some(tx);
    send_hints(state);
}

/// Both hints as they stand, whatever logind last heard.
fn send_hints(state: &State) {
    let h = &state.power.hints;
    if let Some(tx) = &state.power.calls {
        for hint in [Hint::Locked(h.locked), Hint::Idle(h.idle)] {
            let _ = tx.try_send(Call::Hint(hint));
        }
    }
}

/// A sleep still waiting for the cover goes on, since there is none left to wait for.
pub fn unlocked(state: &mut State) {
    hint(state, Hint::Locked(false));
    if state.power.cover_wait.is_some() {
        release_sleep(state, "unlocked before the cover showed");
    }
}

fn release_sleep(state: &mut State, why: &str) {
    log::info!("power: {why}; sleep goes on");
    stop_cover_wait(state);
    state.power.sleep_delay = None;
}

/// `why` is logged when `change` leaves the sleep nothing to wait for.
fn cover_wait(state: &mut State, why: &str, change: impl FnOnce(&mut CoverWait<Output>)) {
    let Some(wait) = state.power.cover_wait.as_mut() else {
        return;
    };
    change(wait);
    if wait.done() {
        release_sleep(state, why);
    }
}

/// A queued frame (`drawn`) counts toward a pending cover wait once
/// presented; a frame with nothing new (`empty`) shows the cover already.
pub fn rendered(state: &mut State, output: &Output, drawn: bool, empty: bool) {
    cover_wait(state, "the cover is on every output", |wait| {
        if drawn {
            wait.queued(output);
        } else if empty {
            wait.forget(output);
        }
    });
}

pub fn presented(state: &mut State, output: &Output) {
    cover_wait(state, "the cover is on every output", |wait| wait.presented(output));
}

/// `output`'s commit stalled (`backend::stalled`): a sleep stops waiting for its cover.
pub fn stalled(state: &mut State, output: &Output) {
    let why = "the cover is on every output that is not stalled";
    cover_wait(state, why, |wait| wait.forget(output));
}

/// A gone output stops holding up a sleep, and the lid's state is weighed again.
pub fn outputs_changed(state: &mut State) {
    let live = state.scene.outputs().to_vec();
    let why = "the last waiting output went away";
    cover_wait(state, why, |wait| wait.retain(|o| live.contains(o)));
    follow_lid(state);
}

pub fn setup(state: &mut State) {
    let seat = crate::loginlink::greeter_seat_path();
    start(state, "power-dbus", |reports, calls| run(reports, calls, seat));
}

/// `watch` runs on a thread `name`.
fn start<F: Future<Output = ()>>(
    state: &mut State,
    name: &str,
    watch: impl FnOnce(Sender<Report>, async_channel::Receiver<Call>) -> F + Send + 'static,
) {
    let reports = on_loop(&state.handle, "power", report);
    let (tx, calls) = async_channel::unbounded();
    if reprisebus::thread::start(name, move || zbus::block_on(watch(reports, calls))) {
        attach(state, tx);
    }
}

/// The login screen's part: the login manager's sleep inhibitor is watched, and logind's lid
/// switch held while it says a remote client works elsewhere.
pub fn setup_greeter(state: &mut State) {
    start(state, "greeter-power", run_greeter);
}

async fn run_greeter(reports: Sender<Report>, calls: async_channel::Receiver<Call>) {
    let login1 = match system_bus().await {
        Ok(conn) => login1(&conn).await,
        Err(e) => return log::info!("no system bus ({e}); logind keeps the lid"),
    };
    spawn_inhibitor_watch(reports.clone());
    while let Ok(c) = calls.recv().await {
        if c != Call::HoldLid {
            continue;
        }
        let why = "a remote client is connected; a shut lid darkens the panel";
        let fd = hold(&login1, "handle-lid-switch", why, DELAY_RETRY).await;
        let _ = reports.send(Report::LidHold(fd));
    }
}

/// Run `a` for the press of the power or sleep key `code`. Nothing for one that just lit the
/// screen: under the lock `wake` swallows no press.
pub fn run_key_action(state: &mut State, a: PowerAction, origin: Origin, code: Keycode) {
    if state.idle.lit_by == Some(code) {
        return;
    }
    match a {
        // Not in `act`: a shut lid set to ask must open no menu under it.
        PowerAction::Ask if origin == Origin::Console && state.console_locked() => {
            crate::lockpower::button(state);
        }
        _ => run_action(state, a, origin),
    }
}

/// Run `a` for a power key.
pub fn run_action(state: &mut State, a: PowerAction, origin: Origin) {
    act(state, a, origin, SleepBy::Person);
}

/// Run `a`, a sleep as `by`'s.
pub(crate) fn act(state: &mut State, a: PowerAction, origin: Origin, by: SleepBy) {
    log::info!("power: {}", a.name());
    match a {
        PowerAction::Nothing => {}
        PowerAction::ScreenOff => crate::idle::screen_off_by(state, origin),
        PowerAction::Lock => crate::lockview::lock_for(state, origin),
        PowerAction::Standby => {
            let cmd = state.config.power.standby.clone();
            sleep_by(state, Act::StandBy, cmd, by);
        }
        PowerAction::Hibernate => {
            let cmd = state.config.power.hibernate.clone();
            sleep_by(state, Act::Hibernate, cmd, by);
        }
        PowerAction::TurnOff => {
            let cmd = state.config.power.poweroff.clone();
            crate::sessionend::begin(
                state,
                reprisekit::controls::endsession::Goal::TurnOff,
                Some(cmd),
                origin,
            );
        }
        PowerAction::Ask => {
            // Dialogs live under the lock cover, where no key reaches them: a locked
            // session has nothing to ask.
            if state.locked_for(origin) {
                log::info!("power: ask ignored while locked");
                return;
            }
            let d = state.turn_off_dialog();
            state.open_dialog(d);
        }
    }
}

/// Whether a built-in panel belongs in the layout, given whether it is `shown` there and whether
/// the lid took it out: always when no external monitor shows the desktop, never under a closed
/// lid otherwise. An open lid puts back only a panel it took.
fn panel_wanted(lid_closed: bool, external_in_layout: bool, shown: bool, lid_took: bool) -> bool {
    !external_in_layout || (!lid_closed && (shown || lid_took))
}

/// Whether the closed lid took panel `name` out of the layout and it is not back yet.
pub fn lid_took(state: &State, name: &str) -> bool {
    state.power.lid_took.iter().any(|n| n == name)
}

/// The panels that the closed lid holds out of the layout now.
pub(crate) fn held_out(state: &State) -> Vec<smithay::output::Output> {
    if state.power.lid_took.is_empty() {
        return Vec::new();
    }
    (crate::backend::heads(state).into_iter())
        .filter(|h| !h.enabled && lid_took(state, &h.output.name()))
        .map(|h| h.output)
        .collect()
}

/// Panel `name` was turned off on purpose while the lid held it out: opening the lid leaves it off.
pub fn lid_forgets(state: &mut State, name: &str) {
    state.power.lid_took.retain(|n| n != name);
}

/// Whether a monitor besides the built-in panels shows the desktop; the standby screen is none.
fn external_in_layout(state: &State) -> bool {
    state
        .scene
        .outputs()
        .iter()
        .any(|o| !repriseconf::displays::is_built_in(&o.name()) && !crate::backend::is_virtual(o))
}

/// Clamshell mode: take the built-in panels out of the layout while the lid
/// is closed and an external output shows the desktop, and put those back when
/// the lid opens. With no external output any panel comes back. One turned off
/// another way stays off beside an external output. A panel returning under a
/// closed lid arms the lid check. Runs on every lid toggle and layout change of a session.
pub fn follow_lid(state: &mut State) {
    if state.host == crate::compositor::Host::Greeter {
        return;
    }
    let external = external_in_layout(state);
    let panels: Vec<(smithay::output::Output, bool)> = crate::backend::heads(state)
        .into_iter()
        .filter(|h| repriseconf::displays::is_built_in(&h.output.name()))
        .map(|h| (h.output, h.enabled))
        .collect();
    let mut undocked = false;
    for (panel, shown) in panels {
        let name = panel.name();
        let want = panel_wanted(state.power.lid_closed, external, shown, lid_took(state, &name));
        if shown {
            lid_forgets(state, &name);
        }
        if shown != want {
            if !want {
                // Before it goes: `displays::set` reaches only a panel in the layout.
                restore_panels(state);
                state.power.lid_took.push(name);
            }
            state.set_in_layout(&panel, want);
            undocked |= want && state.power.lid_closed;
        }
    }
    if undocked {
        log::info!("power: undocked with the lid closed");
        arm_lid_check(state);
    }
}

/// Arming again restarts the wait.
fn arm_lid_check(state: &mut State) {
    if let Some(t) = state.power.lid_timer.take() {
        state.handle.remove(t);
    }
    state.power.lid_timer = Some(crate::timers::once(&state.handle, LID_GRACE, |state| {
        state.power.lid_timer = None;
        lid_grace_over(state);
    }));
}

#[cfg(test)]
pub fn lid_check_armed(state: &State) -> bool {
    state.power.lid_timer.is_some()
}

/// The lid is shut and no monitor shows the desktop.
fn shut_away(state: &State) -> bool {
    state.power.lid_closed && !external_in_layout(state)
}

fn lid_grace_over(state: &mut State) {
    if shut_away(state) {
        log::info!("power: lid still closed, nothing external");
        lid_shut(state);
    }
}

/// The lid is closed with nothing external: `[power] lid_close` runs, or with a remote client
/// (`remote_held`) `held_lid`. Off the seat, nothing.
fn lid_shut(state: &mut State) {
    if !crate::backend::session_active(state) {
        log::info!("power: lid shut off the seat; nothing to do");
        return;
    }
    if remote_held(state) {
        log::info!("power: with a remote client, the panels go dark instead");
        held_lid(state);
        return;
    }
    let action = state.config.power.lid_close;
    act(state, action, Origin::Console, SleepBy::Lid);
}

/// The lid's sleep did not happen, for a hold when `held`.
pub fn lid_sleep_refused(state: &mut State, held: bool) {
    if shut_away(state) {
        state.power.lid_waits = held;
        held_lid(state);
    }
}

/// Nothing that the lid heeds holds off sleep any more.
pub fn lid_sleep_free(state: &mut State) {
    if std::mem::take(&mut state.power.lid_waits) {
        lid_grace_over(state);
    }
}

/// A shut lid whose action a remote client or a hold keeps from running: the panels go dark, and
/// unless this session's own client shows its desktop, a `lid_close` that would hide it locks it.
fn held_lid(state: &mut State) {
    let hides =
        !matches!(state.config.power.lid_close, PowerAction::Nothing | PowerAction::ScreenOff);
    if hides && !state.remote_controlled() {
        crate::lockview::lock(state);
    }
    darken_panels(state);
}

fn darken_panels(state: &mut State) {
    let panels: Vec<(String, u8)> = (state.displays.list.iter())
        .filter(|d| d.internal && !state.power.darkened.iter().any(|(c, _)| *c == d.connector))
        .filter_map(|d| match d.level {
            Level::At(level) if level > 0 => Some((d.connector.clone(), level)),
            _ => None,
        })
        .collect();
    for (connector, level) in panels {
        crate::displays::darken(state, &connector);
        state.power.darkened.push((connector, level));
    }
}

fn restore_panels(state: &mut State) {
    for (connector, level) in std::mem::take(&mut state.power.darkened) {
        crate::displays::set(state, &connector, level);
    }
}

/// As the lid opens: a panel still at 0 was left dark by a compositor that crashed, its level lost.
fn light_panels(state: &mut State) {
    restore_panels(state);
    let dark: Vec<String> = (state.displays.list.iter())
        .filter(|d| d.internal && d.level == Level::At(0))
        .map(|d| d.connector.clone())
        .collect();
    for connector in dark {
        crate::displays::set(state, &connector, 50);
    }
}

/// The lid's closing runs `[power] lid_close` (docked, the external output carries on); its
/// opening wakes the outputs and panels a remote-control session darkened. Tablet mode is ignored.
pub fn switch_toggled(state: &mut State, switch: Option<Switch>, st: SwitchState) {
    if switch != Some(Switch::Lid) {
        return;
    }
    if state.host == crate::compositor::Host::Greeter {
        return greeter_lid(state, st == SwitchState::On);
    }
    match st {
        SwitchState::On => {
            state.power.lid_closed = true;
            if external_in_layout(state) {
                log::info!("power: lid closed, docked");
                follow_lid(state);
                return;
            }
            // A lid closed at startup reports when its device is added, before any output.
            if !(state.scene.outputs().iter()).any(|o| !crate::backend::is_virtual(o)) {
                log::info!("power: lid closed before any monitor");
                arm_lid_check(state);
                return;
            }
            log::info!("power: lid closed");
            lid_shut(state);
        }
        SwitchState::Off => {
            log::info!("power: lid opened");
            lid_opened(state);
            crate::idle::notify_activity(state);
        }
    }
}

fn lid_opened(state: &mut State) {
    state.power.lid_closed = false;
    state.power.lid_waits = false;
    light_panels(state);
    if let Some(t) = state.power.lid_timer.take() {
        state.handle.remove(t);
    }
    follow_lid(state);
}

/// The seat's input devices come back through `resume`. libinput reports a lid then only while it
/// is shut, so one that was shut and is not reported again was opened away from the seat.
pub(crate) fn input_back(state: &mut State, resume: impl FnOnce(&mut State)) {
    let was_closed = std::mem::take(&mut state.power.lid_closed);
    resume(state);
    if was_closed && !state.power.lid_closed {
        log::info!("power: lid opened away from the seat");
        lid_opened(state);
    }
}

/// `State::remote_controlled` may have changed: idle re-arms and a start counts as activity;
/// under a shut lid the panels go dark as it starts and come back, with a lid check, as it ends.
pub fn remote_control_changed(state: &mut State) {
    let remote = state.remote_controlled();
    if std::mem::replace(&mut state.power.remote, remote) == remote {
        return;
    }
    log::info!("power: remote control {}", if remote { "started" } else { "ended" });
    if remote {
        crate::idle::notify_activity(state);
    }
    // notify_activity re-arms only when a step changed; the idle config changed regardless.
    crate::idle::arm(state);
    remote_lid(state);
}

/// The login screen runs no lid action: a shut lid darkens the panels while a remote client
/// works elsewhere, and logind acts on it otherwise.
fn greeter_lid(state: &mut State, closed: bool) {
    state.power.lid_closed = closed;
    match closed {
        true => remote_lid(state),
        false => light_panels(state),
    }
}

/// A remote client came or went (`remote_held`): a shut lid's panels go dark as the first comes
/// and come back, with a lid check in a session, as the last goes. Off the seat, nothing.
fn remote_lid(state: &mut State) {
    let shut = shut_away(state) && crate::backend::session_active(state);
    if remote_held(state) {
        if shut {
            held_lid(state);
        }
    } else {
        restore_panels(state);
        if shut && state.host != crate::compositor::Host::Greeter {
            arm_lid_check(state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_charger_change_after_the_first_report_sounds() {
        use repriseaudio::sounds::Event;
        let mut h = crate::harness::Harness::new();
        report(&mut h.state, Report::OnBattery(true));
        assert!(h.state.event_sounds.is_empty(), "starting on battery");
        report(&mut h.state, Report::OnBattery(true));
        report(&mut h.state, Report::OnBattery(false));
        report(&mut h.state, Report::OnBattery(true));
        assert_eq!(h.state.event_sounds, [Event::PowerPlug, Event::PowerUnplug]);
    }

    #[test]
    fn going_to_sleep_locks_without_a_delay_inhibitor_and_waits_only_with_one() {
        assert_eq!(sleep_plan(true, true), (true, true));
        assert_eq!(sleep_plan(true, false), (true, false), "no inhibitor: lock, nothing to hold");
        assert_eq!(sleep_plan(false, true), (false, false));
        assert_eq!(sleep_plan(false, false), (false, false));
    }

    #[test]
    fn a_sleep_is_held_until_every_output_has_presented_the_cover() {
        let mut h = crate::harness::Harness::new();
        let outputs = ["TEST-1", "TEST-2"].map(|name| h.output(name, 800, 600));
        h.state.power.sleep_delay = Some(std::fs::File::open("/dev/null").unwrap().into());
        h.state.power.cover_wait = Some(CoverWait::new(outputs.to_vec()));
        for o in &outputs {
            rendered(&mut h.state, o, false, false);
            assert!(h.state.power.sleep_delay.is_some(), "{}'s frame was lost", o.name());
            rendered(&mut h.state, o, true, false);
            assert!(h.state.power.sleep_delay.is_some(), "{} is only queued", o.name());
            presented(&mut h.state, o);
        }
        assert!(h.state.power.sleep_delay.is_none());
    }

    #[test]
    fn a_logind_lock_locks_both_sides() {
        for away in [false, true] {
            let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
            crate::lockview::seat_away(&mut h.state, away);
            report(&mut h.state, Report::Lock);
            assert!(h.state.console_locked(), "away from the seat: {away}");
            assert!(h.state.desktop_locked(), "the remote side, away from the seat: {away}");
        }
    }

    #[test]
    fn a_logind_unlock_unlocks_both_sides_and_ends_lock_mode() {
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        crate::lockview::lock_remote(&mut h.state);
        assert!(h.state.desktop_locked());
        report(&mut h.state, Report::Unlock);
        assert!(!h.state.console_locked());
        assert!(!h.state.desktop_locked(), "the remote side unlocks");
        assert!(!crate::console::remote_side(&h.state));
        assert!(!crate::crash::locked());
    }

    #[test]
    fn a_logind_unlock_off_the_seat_without_reprise_login_still_unlocks() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.lock.helpers.finger = |_| None;
        crate::lockview::lock(&mut h.state);
        crate::lockview::seat_away(&mut h.state, true);
        assert!(h.state.login_link.is_none());
        report(&mut h.state, Report::Unlock);
        assert!(!h.state.console_locked());
    }

    #[test]
    fn a_hint_goes_out_only_when_it_changes() {
        let mut h = SessionHints::default();
        assert!(!h.changed(Hint::Locked(false)), "a new session is unlocked");
        assert!(!h.changed(Hint::Idle(false)), "a new session is active");
        assert!(h.changed(Hint::Idle(true)));
        assert!(!h.changed(Hint::Idle(true)), "still idle");
        assert!(h.changed(Hint::Locked(true)));
        assert!(!h.changed(Hint::Locked(true)), "still locked");
        assert!(h.changed(Hint::Idle(false)));
        assert!(!h.changed(Hint::Idle(false)), "activity while active");
        assert!(h.changed(Hint::Locked(false)));
    }

    #[test]
    fn a_docked_panel_hides_under_a_closed_lid_and_stays_off_when_turned_off() {
        for shown in [false, true] {
            for took in [false, true] {
                assert!(panel_wanted(false, false, shown, took));
                assert!(panel_wanted(true, false, shown, took), "it is all there is");
                assert!(!panel_wanted(true, true, shown, took));
                assert_eq!(panel_wanted(false, true, shown, took), shown || took);
            }
        }
    }

    #[test]
    fn remote_elsewhere_reads_the_login_managers_sleep_inhibitor() {
        let held = |what: &str, who: &str, mode: &str, uid| {
            let why = "A Remote Desktop client is connected";
            remote_elsewhere(&[(what.into(), who.into(), why.into(), mode.into(), uid, 1)])
        };
        let who = LOGIN_MANAGER_WHO;
        assert!(held("sleep:idle", who, "block", 0));
        assert!(!held("idle", who, "block", 0));
        assert!(!held("sleep", "reprise", "block", 0));
        assert!(!held("sleep:idle", who, "delay", 0));
        assert!(!held("sleep:idle", who, "block", 1000), "only root speaks for the login manager");
        assert!(!remote_elsewhere(&[]));
    }

    mod logind {
        use reprisebus::testbus::{bus, connect, service, until};
        use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        use super::super::{
            BATTERY_PATH, Call, DM_NAME, Hint, LOGIN1_MANAGER, LOGIN1_NAME, LOGIN1_PATH,
            LOGIN1_SESSION, Report, SYSTEMD_NAME, SYSTEMD_PATH, UPOWER_NAME, UPOWER_PATH,
            greeter_seat, hold, login1, preparing, shutdown_queued, watch_battery, watch_session,
            watch_sleep,
        };

        /// Says `PreparingForShutdown` is what `preparing` holds.
        struct FakeShutdown {
            preparing: Arc<AtomicBool>,
        }

        #[zbus::interface(name = "org.freedesktop.login1.Manager")]
        impl FakeShutdown {
            #[zbus(property)]
            fn preparing_for_shutdown(&self) -> bool {
                self.preparing.load(Ordering::SeqCst)
            }
        }

        #[test]
        fn preparing_for_shutdown_is_read_live_and_an_absent_logind_reads_as_no_shutdown() {
            let (bus, empty) = (bus(), bus());
            let flag = Arc::new(AtomicBool::new(false));
            zbus::block_on(async {
                let fake = FakeShutdown { preparing: flag.clone() };
                let _logind = service(&bus.1, LOGIN1_NAME, |b| b.serve_at(LOGIN1_PATH, fake)).await;
                let ours = connect(&bus.1).await;
                assert!(!preparing(&ours).await);
                flag.store(true, Ordering::SeqCst);
                assert!(preparing(&ours).await, "read again, not cached");
                let alone = connect(&empty.1).await;
                assert!(!preparing(&alone).await, "no logind on the bus");
            });
        }

        /// systemd's job queue, as `ListJobs` lists it: unit and job type.
        struct FakeSystemd {
            jobs: Vec<(&'static str, &'static str)>,
        }

        #[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
        impl FakeSystemd {
            fn list_jobs(
                &self,
            ) -> Vec<(u32, String, String, String, zbus::OwnedObjectPath, zbus::OwnedObjectPath)>
            {
                let path = |p: &str| zbus::OwnedObjectPath::try_from(p).expect("path");
                (self.jobs.iter().enumerate())
                    .map(|(i, (unit, kind))| {
                        let job = path(&format!("/org/freedesktop/systemd1/job/{i}"));
                        let at = path("/org/freedesktop/systemd1/unit/x");
                        (i as u32, unit.to_string(), kind.to_string(), "waiting".into(), job, at)
                    })
                    .collect()
            }
        }

        #[test]
        fn a_queued_shutdown_target_counts_as_a_shutdown_whoever_started_it() {
            let queued = |jobs: Vec<(&'static str, &'static str)>| {
                let bus = bus();
                zbus::block_on(async {
                    let _systemd = service(&bus.1, SYSTEMD_NAME, |b| {
                        b.serve_at(SYSTEMD_PATH, FakeSystemd { jobs })
                    })
                    .await;
                    shutdown_queued(&connect(&bus.1).await).await
                })
            };
            let reboot = vec![
                ("user@1000.service", "stop"),
                ("reboot.target", "start"),
                ("shutdown.target", "start"),
            ];
            assert!(queued(reboot));
            assert!(!queued(vec![("foo.service", "start")]));
            assert!(!queued(vec![("shutdown.target", "stop")]), "a stop job is no shutdown");
            let empty = bus();
            let alone = zbus::block_on(async { shutdown_queued(&connect(&empty.1).await).await });
            assert!(!alone, "no systemd on the bus");
        }

        /// Refuses `Inhibit` while `refusals` lasts, then hands out /dev/null.
        struct FakeManager {
            refusals: Arc<AtomicU32>,
            asked: Arc<AtomicU32>,
        }

        #[zbus::interface(name = "org.freedesktop.login1.Manager")]
        impl FakeManager {
            fn inhibit(
                &self,
                _what: &str,
                _who: &str,
                _why: &str,
                _mode: &str,
            ) -> zbus::fdo::Result<zbus::OwnedFd> {
                self.asked.fetch_add(1, Ordering::SeqCst);
                if self.refusals.load(Ordering::SeqCst) > 0 {
                    self.refusals.fetch_sub(1, Ordering::SeqCst);
                    return Err(zbus::fdo::Error::Failed("not now".into()));
                }
                let null = std::fs::File::open("/dev/null").expect("/dev/null");
                Ok(std::os::fd::OwnedFd::from(null).into())
            }
        }

        #[test]
        fn a_refused_sleep_delay_is_asked_for_again() {
            let bus = bus();
            let asked = Arc::new(AtomicU32::new(0));
            let fake = FakeManager { refusals: Arc::new(AtomicU32::new(2)), asked: asked.clone() };
            let (tx, rx) = smithay::reexports::calloop::channel::channel::<Report>();
            let address = bus.1.clone();
            std::thread::spawn(move || {
                zbus::block_on(async move {
                    let logind =
                        service(&address, LOGIN1_NAME, |b| b.serve_at(LOGIN1_PATH, fake)).await;
                    let ours = connect(&address).await;
                    let login1 = zbus::Proxy::new(&ours, LOGIN1_NAME, LOGIN1_PATH, LOGIN1_MANAGER)
                        .await
                        .expect("proxy");
                    watch_sleep(login1, tx, Duration::from_millis(20)).await;
                    drop(logind);
                });
            });
            until("the delay inhibitor is taken", || {
                matches!(rx.try_recv(), Ok(Report::SleepDelay(_)))
            });
            assert_eq!(asked.load(Ordering::SeqCst), 3, "two refusals, then the delay");
        }

        #[test]
        fn a_refused_hold_of_the_power_key_is_asked_for_again() {
            let bus = bus();
            let asked = Arc::new(AtomicU32::new(0));
            let fake = FakeManager { refusals: Arc::new(AtomicU32::new(2)), asked: asked.clone() };
            zbus::block_on(async {
                let logind = service(&bus.1, LOGIN1_NAME, |b| b.serve_at(LOGIN1_PATH, fake)).await;
                let ours = connect(&bus.1).await;
                let retry = Duration::from_millis(20);
                hold(&login1(&ours).await, "handle-power-key", "a test", retry).await;
                drop(logind);
            });
            assert_eq!(asked.load(Ordering::SeqCst), 3, "two refusals, then the hold");
        }

        /// Refuses `OnBattery` while `refusals` lasts, then says true.
        struct FakeUpower(Arc<AtomicU32>);

        #[zbus::interface(name = "org.freedesktop.UPower")]
        impl FakeUpower {
            #[zbus(property)]
            fn on_battery(&self) -> zbus::fdo::Result<bool> {
                if self.0.load(Ordering::SeqCst) > 0 {
                    self.0.fetch_sub(1, Ordering::SeqCst);
                    return Err(zbus::fdo::Error::Failed("not now".into()));
                }
                Ok(true)
            }
        }

        struct FakeBattery(f64);

        #[zbus::interface(name = "org.freedesktop.UPower.Device")]
        impl FakeBattery {
            #[zbus(property)]
            fn percentage(&self) -> f64 {
                self.0
            }
        }

        #[test]
        fn a_upower_that_refuses_at_first_or_comes_back_is_read_again() {
            let bus = bus();
            let (tx, rx) = smithay::reexports::calloop::channel::channel::<Report>();
            let refusals = Arc::new(AtomicU32::new(2));
            let upower = || {
                let fake = FakeUpower(refusals.clone());
                zbus::block_on(service(&bus.1, UPOWER_NAME, |b| {
                    b.serve_at(UPOWER_PATH, fake).serve_at(BATTERY_PATH, FakeBattery(50.0))
                }))
            };
            let charge = |v: f64| matches!(rx.try_recv(), Ok(Report::Charge(c)) if c == v);
            let told = || matches!(rx.try_recv(), Ok(Report::OnBattery(true)));
            let first = upower();
            let address = bus.1.clone();
            std::thread::spawn(move || {
                zbus::block_on(async move {
                    watch_battery(&connect(&address).await, &tx, Duration::from_millis(20)).await;
                });
            });
            until("the battery is told after two refusals", told);
            assert_eq!(refusals.load(Ordering::SeqCst), 0);
            until("its charge is told", || charge(50.0));
            zbus::block_on(async {
                let battery = first.object_server().interface::<_, FakeBattery>(BATTERY_PATH).await;
                let battery = battery.expect("the battery");
                battery.get_mut().await.0 = 4.0;
                let told = battery.get().await.percentage_changed(battery.signal_emitter()).await;
                told.expect("the signal");
            });
            until("the new charge is told", || charge(4.0));
            drop(first);
            let _again = upower();
            until("the UPower that came back is read", told);
        }

        /// Refuses `SetLockedHint` while `refusals` lasts and keeps each value it took.
        struct FakeSession {
            refusals: Arc<AtomicU32>,
            asked: Arc<AtomicU32>,
            heard: Arc<Mutex<Vec<bool>>>,
        }

        #[zbus::interface(name = "org.freedesktop.login1.Session")]
        impl FakeSession {
            fn set_locked_hint(&self, locked: bool) -> zbus::fdo::Result<()> {
                self.asked.fetch_add(1, Ordering::SeqCst);
                if self.refusals.load(Ordering::SeqCst) > 0 {
                    self.refusals.fetch_sub(1, Ordering::SeqCst);
                    return Err(zbus::fdo::Error::Failed("not now".into()));
                }
                self.heard.lock().expect("heard").push(locked);
                Ok(())
            }
        }

        #[test]
        fn a_refused_locked_hint_is_sent_again() {
            let bus = bus();
            const SESSION: &str = "/org/freedesktop/login1/session/_31";
            let asked = Arc::new(AtomicU32::new(0));
            let heard = Arc::new(Mutex::new(Vec::new()));
            let fake = FakeSession {
                refusals: Arc::new(AtomicU32::new(2)),
                asked: asked.clone(),
                heard: heard.clone(),
            };
            let (calls_tx, calls) = async_channel::unbounded();
            let (tx, _rx) = smithay::reexports::calloop::channel::channel::<Report>();
            let address = bus.1.clone();
            std::thread::spawn(move || {
                zbus::block_on(async move {
                    let logind =
                        service(&address, LOGIN1_NAME, |b| b.serve_at(SESSION, fake)).await;
                    let ours = connect(&address).await;
                    let path = zbus::OwnedObjectPath::try_from(SESSION).expect("path");
                    let session =
                        reprisebus::uncached(&ours, LOGIN1_NAME, path.as_str(), LOGIN1_SESSION)
                            .await
                            .expect("proxy");
                    watch_session(ours, session, None, calls, tx, Duration::from_millis(20)).await;
                    drop(logind);
                });
            });
            calls_tx.try_send(Call::Hint(Hint::Locked(true))).expect("the loop's calls");
            until("the LockedHint is taken", || !heard.lock().expect("heard").is_empty());
            assert_eq!(asked.load(Ordering::SeqCst), 3, "two refusals, then the hint");
            assert_eq!(*heard.lock().expect("heard"), [true]);
        }

        /// A display manager's seat answering `CanSwitch` with `can`, counting `SwitchToGreeter`.
        struct FakeSeat {
            can: bool,
            switched: Arc<AtomicU32>,
        }

        #[zbus::interface(name = "org.freedesktop.DisplayManager.Seat")]
        impl FakeSeat {
            #[zbus(property)]
            fn can_switch(&self) -> bool {
                self.can
            }

            fn switch_to_greeter(&self) {
                self.switched.fetch_add(1, Ordering::SeqCst);
            }
        }

        #[test]
        fn a_seat_that_can_switch_takes_switch_to_greeter_and_one_that_cannot_is_left_alone() {
            let bus = bus();
            const CAN: &str = "/org/freedesktop/DisplayManager/Seat0";
            const CANNOT: &str = "/org/freedesktop/DisplayManager/Seat1";
            let switched = Arc::new(AtomicU32::new(0));
            let can = FakeSeat { can: true, switched: switched.clone() };
            let cannot = FakeSeat { can: false, switched: switched.clone() };
            let (calls_tx, calls) = async_channel::unbounded();
            let (tx, rx) = smithay::reexports::calloop::channel::channel::<Report>();
            let address = bus.1.clone();
            std::thread::spawn(move || {
                zbus::block_on(async move {
                    let dm = service(&address, DM_NAME, |b| {
                        b.serve_at(CAN, can).serve_at(CANNOT, cannot)
                    })
                    .await;
                    let ours = connect(&address).await;
                    assert!(greeter_seat(&ours, CANNOT).await.is_none());
                    let seat = greeter_seat(&ours, CAN).await;
                    assert!(seat.is_some(), "CanSwitch is true");
                    let path =
                        zbus::OwnedObjectPath::try_from("/org/freedesktop/login1/session/_31")
                            .expect("path");
                    let session =
                        reprisebus::uncached(&ours, LOGIN1_NAME, path.as_str(), LOGIN1_SESSION)
                            .await
                            .expect("proxy");
                    watch_session(ours, session, seat, calls, tx, Duration::from_millis(20)).await;
                    drop(dm);
                });
            });
            until("the way to the login screen is reported", || {
                matches!(rx.try_recv(), Ok(Report::GreeterSwitch))
            });
            calls_tx.try_send(Call::SwitchToGreeter).expect("the loop's calls");
            until("the login screen is asked for", || switched.load(Ordering::SeqCst) != 0);
            assert!(rx.try_recv().is_err(), "one report, for the seat that can switch");
        }
    }

    mod inhibitor_burst {
        use reprisebus::testbus::{bus, service, until};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
        use std::time::Duration;

        use super::super::{
            Inhibitor, LOGIN1_MANAGER, LOGIN1_NAME, LOGIN1_PATH, Report, watch_inhibitors,
            watch_sleep,
        };

        async fn block_inhibited_changed(conn: &zbus::Connection) {
            let changed =
                std::collections::HashMap::from([("BlockInhibited", zbus::Variant::from("sleep"))]);
            conn.emit_signal(
                None::<zbus::names::BusName<'_>>,
                LOGIN1_PATH,
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &(LOGIN1_MANAGER, changed, Vec::<&str>::new()),
            )
            .await
            .expect("PropertiesChanged");
        }

        /// Its second `ListInhibitors` reply follows `burst` changes of `BlockInhibited`.
        struct FakeManager {
            burst: usize,
            listed: Arc<AtomicU32>,
            burst_sent: Arc<AtomicBool>,
        }

        #[zbus::interface(name = "org.freedesktop.login1.Manager")]
        impl FakeManager {
            fn inhibit(
                &self,
                _what: &str,
                _who: &str,
                _why: &str,
                _mode: &str,
            ) -> zbus::fdo::Result<zbus::OwnedFd> {
                let null = std::fs::File::open("/dev/null").expect("/dev/null");
                Ok(std::os::fd::OwnedFd::from(null).into())
            }

            async fn list_inhibitors(
                &self,
                #[zbus(connection)] conn: &zbus::Connection,
            ) -> Vec<Inhibitor> {
                if self.listed.fetch_add(1, Ordering::SeqCst) == 1 {
                    for _ in 0..self.burst {
                        block_inhibited_changed(conn).await;
                    }
                    self.burst_sent.store(true, Ordering::SeqCst);
                }
                Vec::new()
            }
        }

        #[test]
        fn a_sleep_signal_after_an_inhibitor_burst_arrives() {
            // Both watchers share one connection without a method timeout.
            let bus = bus();
            let listed = Arc::new(AtomicU32::new(0));
            let burst_sent = Arc::new(AtomicBool::new(false));
            let fake =
                FakeManager { burst: 200, listed: listed.clone(), burst_sent: burst_sent.clone() };
            let (tx, rx) = smithay::reexports::calloop::channel::channel::<Report>();
            let (logind, login1) = zbus::block_on(async {
                let logind = service(&bus.1, LOGIN1_NAME, |b| b.serve_at(LOGIN1_PATH, fake)).await;
                let ours = zbus::connection::Builder::address(bus.1.as_str())
                    .build()
                    .await
                    .expect("connect");
                let login1 = zbus::Proxy::new(&ours, LOGIN1_NAME, LOGIN1_PATH, LOGIN1_MANAGER)
                    .await
                    .expect("proxy");
                (logind, login1)
            });
            let inhibitors = watch_inhibitors(login1.clone(), tx.clone());
            std::thread::spawn(move || zbus::block_on(inhibitors));
            let sleep = watch_sleep(login1, tx, Duration::from_secs(60));
            std::thread::spawn(move || zbus::block_on(sleep));

            let (mut delay, mut read) = (false, false);
            until("both watchers started", || {
                match rx.try_recv() {
                    Ok(Report::SleepDelay(_)) => delay = true,
                    Ok(Report::Inhibitors(_)) => read = true,
                    _ => {}
                }
                delay && read
            });

            zbus::block_on(block_inhibited_changed(&logind));
            until("the second listing", || burst_sent.load(Ordering::SeqCst));

            zbus::block_on(logind.emit_signal(
                None::<zbus::names::BusName<'_>>,
                LOGIN1_PATH,
                LOGIN1_MANAGER,
                "PrepareForSleep",
                &(true,),
            ))
            .expect("PrepareForSleep");
            until("the sleep is reported", || matches!(rx.try_recv(), Ok(Report::Sleeping)));
        }
    }

    fn hints_heard(calls: &async_channel::Receiver<Call>) -> Vec<Hint> {
        std::iter::from_fn(|| calls.try_recv().ok())
            .filter_map(|c| match c {
                Call::Hint(h) => Some(h),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_restarted_logind_hears_both_hints_again() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let calls = capture_calls(&mut h.state);
        assert_eq!(
            hints_heard(&calls),
            [Hint::Locked(false), Hint::Idle(false)],
            "the loop's start sets both"
        );
        crate::lockview::lock(&mut h.state);
        assert_eq!(hints_heard(&calls), [Hint::Locked(true)]);
        report(&mut h.state, Report::LogindRestarted);
        assert_eq!(
            hints_heard(&calls),
            [Hint::Locked(true), Hint::Idle(false)],
            "the new logind hears the lock"
        );
    }

    mod remote {
        use std::os::fd::OwnedFd;
        use std::sync::mpsc::Receiver;

        use super::super::{
            Call, Report, calls_but_hints, capture_calls, lid_grace_over, remote_elsewhere_changed,
            report, switch_toggled,
        };
        use smithay::backend::input::{Switch, SwitchState};

        use crate::config::{Config, PowerAction};
        use crate::harness::Harness;
        use crate::media::{DisplayJob, DisplayReport, Job, Outcome, Reading};
        use repriseconf::projection::Projection;

        /// One laptop panel at 60% brightness, a lid that locks, and the media worker's jobs.
        fn laptop() -> (Harness, Receiver<Job>) {
            laptop_with(60, |_| {})
        }

        /// [`laptop`] with the panel reading `level`, `setup` run before the output comes.
        fn laptop_with(level: u8, setup: impl FnOnce(&mut Harness)) -> (Harness, Receiver<Job>) {
            let mut config = Config::default();
            config.power.lid_close = PowerAction::Lock;
            config.power.standby = String::new();
            let mut h = Harness::with_config(config);
            setup(&mut h);
            let jobs = h.state.key_input.media.capture();
            h.head("eDP-1", 800, 600);
            let asked: Vec<Job> = jobs.try_iter().collect();
            for job in asked {
                if let Job::Display(DisplayJob::Read { display, seq }) = job {
                    let outcome = Outcome::Read(Some(Reading { level, floor: 1 }));
                    let r = DisplayReport { display, seq, outcome };
                    crate::displays::report(&mut h.state, r);
                }
            }
            (h, jobs)
        }

        /// The levels set on eDP-1's brightness since the last call.
        fn panel_sets(jobs: &Receiver<Job>) -> Vec<u8> {
            jobs.try_iter()
                .filter_map(|j| match j {
                    Job::Display(DisplayJob::Set { display, level, .. }) if display == "eDP-1" => {
                        Some(level)
                    }
                    _ => None,
                })
                .collect()
        }

        #[test]
        fn opening_the_lid_lights_a_panel_that_went_dark_before_it_shut() {
            let (mut h, _jobs) =
                laptop_with(60, |h| h.state.config.power.lid_close = PowerAction::ScreenOff);
            let panel = h.state.scene.outputs()[0].clone();
            h.state.test_power.push((panel.clone(), true));
            crate::idle::screen_off(&mut h.state);
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            assert_eq!(crate::backend::output_power(&h.state, &panel), Some(false));
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::Off);
            assert_eq!(crate::backend::output_power(&h.state, &panel), Some(true));
        }

        #[test]
        fn the_lid_dims_instead_of_sleeping_under_remote_control() {
            let (mut h, jobs) = laptop();
            let _peer = h.ei_remote_session();
            assert!(h.state.remote_controlled());
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            assert!(!h.state.console_locked(), "lid_close does not run");
            assert_eq!(panel_sets(&jobs), [0], "the panel goes dark");
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::Off);
            assert_eq!(panel_sets(&jobs), [60], "opening the lid brings back 60%");
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            assert_eq!(panel_sets(&jobs), [0]);
            let dp = h.head("DP-1", 1920, 1080);
            assert_eq!(h.state.scene.outputs(), [dp], "docked, the panel leaves the layout");
            assert_eq!(panel_sets(&jobs), [60], "for the lid to open on");
        }

        #[test]
        fn ending_remote_control_with_the_lid_shut_runs_the_lid_action() {
            let (mut h, jobs) = laptop();
            let peer = h.ei_remote_session();
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            assert_eq!(panel_sets(&jobs), [0]);
            h.ei_close(peer);
            assert!(!h.state.remote_controlled());
            assert_eq!(panel_sets(&jobs), [60], "the panel comes back at 60%");
            assert!(!h.state.console_locked(), "the lid action waits out the grace");
            assert!(h.state.power.lid_timer.is_some());
            lid_grace_over(&mut h.state);
            assert!(h.state.console_locked(), "lid_close ran");
        }

        #[test]
        fn waking_with_the_lid_shut_runs_the_lid_action_again() {
            let (mut h, _jobs) = laptop();
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            assert!(h.state.console_locked(), "lid_close ran");
            crate::lockview::unlock(&mut h.state);
            assert!(!h.state.console_locked());
            report(&mut h.state, Report::Resumed);
            assert!(!h.state.console_locked(), "the wake waits out the grace");
            assert!(h.state.power.lid_timer.is_some());
            lid_grace_over(&mut h.state);
            assert!(h.state.console_locked(), "lid_close ran again");
        }

        #[test]
        fn waking_with_the_lid_open_or_docked_runs_no_lid_action() {
            let (mut h, _jobs) = laptop();
            report(&mut h.state, Report::Resumed);
            assert!(h.state.power.lid_timer.is_none());
            h.head("DP-1", 1920, 1080);
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            report(&mut h.state, Report::Resumed);
            lid_grace_over(&mut h.state);
            assert!(!h.state.console_locked());
        }

        /// The lid shuts, the session leaves its seat and comes back to it, `reported` being what
        /// libinput says of the lid then, and the machine wakes from sleep.
        fn wakes_after_time_away(reported: Option<SwitchState>) -> Harness {
            let (mut h, _jobs) = laptop();
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            crate::backend::pause_session(&mut h.state);
            crate::backend::activate_session(&mut h.state);
            crate::power::input_back(&mut h.state, |state| {
                if let Some(lid) = reported {
                    switch_toggled(state, Some(Switch::Lid), lid);
                }
            });
            crate::lockview::unlock(&mut h.state);
            report(&mut h.state, Report::Resumed);
            h
        }

        #[test]
        fn a_lid_opened_away_from_the_seat_runs_no_lid_action_after_a_wake() {
            let mut h = wakes_after_time_away(None);
            assert!(!h.state.power.lid_closed);
            assert!(h.state.power.lid_timer.is_none());
            lid_grace_over(&mut h.state);
            assert!(!h.state.console_locked());
        }

        #[test]
        fn a_lid_still_shut_after_time_away_runs_the_lid_action_after_a_wake() {
            let mut h = wakes_after_time_away(Some(SwitchState::On));
            assert!(h.state.power.lid_timer.is_some());
            lid_grace_over(&mut h.state);
            assert!(h.state.console_locked(), "lid_close ran");
        }

        #[test]
        fn a_docked_lid_opened_away_from_the_seat_brings_the_panel_back_and_drops_its_check() {
            let mut h = Harness::with_config(Config::default());
            h.head("eDP-1", 800, 600);
            h.head("DP-1", 1920, 1080);
            let shown = |h: &Harness| h.state.scene.outputs().len();
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            h.dispatch();
            assert_eq!(shown(&h), 1, "docked, the shut panel leaves the layout");
            report(&mut h.state, Report::Resumed);
            assert!(h.state.power.lid_timer.is_some());
            crate::power::input_back(&mut h.state, |_| {});
            assert_eq!(shown(&h), 2);
            assert!(h.state.power.lid_timer.is_none());
        }

        #[test]
        fn unplugging_the_monitor_under_a_shut_lid_with_remote_desktop_on_brings_the_panel_back() {
            let mut config = Config::default();
            config.power.lid_close = PowerAction::Lock;
            let mut h = Harness::with_config(config);
            h.head("eDP-1", 800, 600);
            let dp = h.head("DP-1", 1920, 1080);
            let names = |h: &Harness| -> Vec<String> {
                h.state.scene.outputs().iter().map(|o| o.name()).collect()
            };
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            h.dispatch();
            assert_eq!(names(&h), ["DP-1"], "docked, the shut panel leaves the layout");
            crate::standby::rdp_changed(&mut h.state, true);
            h.dispatch();
            h.state.test_heads.retain(|o| *o != dp);
            h.unplug(&dp);
            assert_eq!(names(&h), ["eDP-1"], "the panel comes back and no standby stays");
            assert!(h.state.power.lid_timer.is_some());
            lid_grace_over(&mut h.state);
            assert!(h.state.console_locked(), "lid_close ran");
        }

        /// eDP-1 and DP-1, with eDP-1 turned off through output management when `panel_off`.
        fn docked(panel_off: bool) -> (Harness, smithay::output::Output) {
            let mut h = Harness::with_config(Config::default());
            let panel = h.head("eDP-1", 800, 600);
            h.head("DP-1", 1920, 1080);
            if panel_off {
                apply(&mut h, "eDP-1", None);
                assert!(!h.state.scene.outputs().contains(&panel));
            }
            (h, panel)
        }

        /// Output management putting `name` at (`x`, 0), or turning it off.
        fn apply(h: &mut Harness, name: &str, x: Option<i32>) {
            apply_all(h, &[(name, x)]);
        }

        /// [`apply`] for several heads in one configuration.
        fn apply_all(h: &mut Harness, heads: &[(&str, Option<i32>)]) {
            let reqs = (heads.iter())
                .map(|&(name, x)| {
                    let req = crate::output::HeadRequest {
                        enabled: x.is_some(),
                        position: x.map(|x| (x, 0)),
                        ..crate::harness::head_at((0, 0), 1.0)
                    };
                    (name.to_string(), req)
                })
                .collect();
            assert!(crate::outputmgmt::apply(&mut h.state, reqs));
            h.dispatch();
            crate::state::flush();
        }

        fn lid(h: &mut Harness, st: SwitchState) {
            switch_toggled(&mut h.state, Some(Switch::Lid), st);
            h.dispatch();
        }

        /// The panel's `enabled` in the layout saved last.
        fn saved_on(h: &Harness, panel: &smithay::output::Output) -> Option<bool> {
            h.state.saved_layout_of(panel).map(|m| m.enabled)
        }

        #[test]
        fn a_place_edit_under_outputs_leaves_the_panel_that_was_turned_off_dark() {
            let (mut h, panel) = docked(true);
            let old = h.state.config.clone();
            h.state.config.outputs = vec![crate::config::OutputConfig {
                name: "DP-1".into(),
                scale: Some(1.0),
                position: Some((0, 1080)),
                ..Default::default()
            }];
            assert!(h.state.apply_output_config(&old));
            h.state.update_layout();
            h.dispatch();
            crate::state::flush();
            assert!(!h.state.scene.outputs().contains(&panel));
            assert_eq!(saved_on(&h, &panel), Some(false));
        }

        #[test]
        fn an_opened_lid_brings_back_only_the_panel_it_took_out() {
            for turned_off in [true, false] {
                let (mut h, panel) = docked(turned_off);
                lid(&mut h, SwitchState::On);
                assert!(!h.state.scene.outputs().contains(&panel));
                // Moving the monitor sends every head, the panel as it is.
                apply(&mut h, "eDP-1", None);
                apply(&mut h, "DP-1", Some(100));
                assert_eq!(saved_on(&h, &panel), Some(!turned_off));
                lid(&mut h, SwitchState::Off);
                assert_eq!(h.state.scene.outputs().contains(&panel), !turned_off);
            }
        }

        #[test]
        fn a_panel_the_switcher_turns_off_under_a_shut_lid_stays_off_when_it_opens() {
            let (mut h, panel) = docked(false);
            let dp2 = h.head("DP-2", 1920, 1080);
            h.dispatch();
            lid(&mut h, SwitchState::On);
            assert!(!h.state.scene.outputs().contains(&panel));
            // DP-1, DP-2 and eDP-1 in order.
            h.state.project(Projection::Only(1));
            h.dispatch();
            assert_eq!(h.state.scene.outputs(), std::slice::from_ref(&dp2));
            assert_eq!(saved_on(&h, &panel), Some(false));
            lid(&mut h, SwitchState::Off);
            assert_eq!(h.state.scene.outputs(), [dp2]);
        }

        #[test]
        fn a_configuration_that_swaps_the_panel_for_the_monitor_under_a_shut_lid_keeps_it_off() {
            let (mut h, panel) = docked(false);
            h.state.config.power.lid_close = PowerAction::Nothing;
            apply(&mut h, "DP-1", None);
            assert_eq!(h.state.scene.outputs(), std::slice::from_ref(&panel));
            lid(&mut h, SwitchState::On);
            apply_all(&mut h, &[("DP-1", Some(0)), ("eDP-1", None)]);
            assert!(!h.state.scene.outputs().contains(&panel));
            assert_eq!(saved_on(&h, &panel), Some(false));
            lid(&mut h, SwitchState::Off);
            assert!(!h.state.scene.outputs().contains(&panel));
        }

        #[test]
        fn picking_only_the_panel_under_a_shut_lid_lights_it_though_it_was_saved_off() {
            let (mut h, panel) = docked(false);
            h.state.config.power.lid_close = PowerAction::Nothing;
            // DP-1 and eDP-1 in order.
            h.state.project(Projection::Only(0));
            h.dispatch();
            assert_eq!(saved_on(&h, &panel), Some(false));
            lid(&mut h, SwitchState::On);
            h.state.project(Projection::Only(1));
            h.dispatch();
            assert_eq!(h.state.scene.outputs(), std::slice::from_ref(&panel));
            lid(&mut h, SwitchState::Off);
            assert_eq!(h.state.scene.outputs(), [panel]);
        }

        #[test]
        fn a_layout_asked_for_while_the_panel_waits_for_its_display_is_saved_once_it_is_on() {
            let (mut h, panel) = docked(false);
            h.state.config.power.lid_close = PowerAction::Nothing;
            lid(&mut h, SwitchState::On);
            let dp = h.state.scene.outputs()[0].clone();
            // Its last commit is still out.
            h.state.test_retiring.push(panel.clone());
            h.state.leave_layout(&dp);
            h.state.update_layout();
            assert!(h.state.scene.outputs().is_empty(), "the panel is on its way");
            h.state.save_layout();
            assert_eq!(saved_on(&h, &dp), None);
            crate::backend::fake::retired(&mut h.state, &panel);
            assert_eq!(h.state.scene.outputs(), std::slice::from_ref(&panel));
            assert_eq!(saved_on(&h, &panel), Some(true));
            assert_eq!(saved_on(&h, &dp), Some(false));
        }

        #[test]
        fn picking_what_a_shut_lid_already_shows_keeps_the_panel_off_only_for_only() {
            let (mut h, panel) = docked(false);
            lid(&mut h, SwitchState::On);
            assert_eq!(h.state.projection().0, Projection::Only(0));
            h.state.project(Projection::Only(0));
            h.dispatch();
            assert_eq!(saved_on(&h, &panel), Some(false));
            lid(&mut h, SwitchState::Off);
            assert!(!h.state.scene.outputs().contains(&panel));

            let (mut h, panel) = docked(false);
            h.head("DP-2", 1920, 1080);
            lid(&mut h, SwitchState::On);
            assert_eq!(h.state.projection().0, Projection::Extend);
            h.state.project(Projection::Extend);
            h.dispatch();
            lid(&mut h, SwitchState::Off);
            assert!(h.state.scene.outputs().contains(&panel));
        }

        #[test]
        fn a_shut_lid_with_a_remote_client_elsewhere_locks_and_darkens_the_panel() {
            let (mut h, jobs) = laptop();
            crate::power::remote_elsewhere_changed(&mut h.state, true);
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            assert!(h.state.console_locked());
            assert_eq!(panel_sets(&jobs), [0], "the panel goes dark");
            crate::power::remote_elsewhere_changed(&mut h.state, false);
            assert_eq!(panel_sets(&jobs), [60], "the panel comes back at 60%");
            assert!(h.state.power.lid_timer.is_some());
            lid_grace_over(&mut h.state);
            assert!(h.state.console_locked(), "lid_close ran");
        }

        #[test]
        fn a_remote_client_elsewhere_locks_the_session_for_every_lid_action_that_hides_it() {
            for (action, locks) in [
                (PowerAction::Lock, true),
                (PowerAction::Standby, true),
                (PowerAction::Hibernate, true),
                (PowerAction::TurnOff, true),
                (PowerAction::Ask, true),
                (PowerAction::Nothing, false),
                (PowerAction::ScreenOff, false),
            ] {
                let (mut h, jobs) = laptop_with(60, |h| h.state.config.power.lid_close = action);
                remote_elsewhere_changed(&mut h.state, true);
                switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
                assert_eq!(h.state.console_locked(), locks, "{action:?}");
                assert_eq!(panel_sets(&jobs), [0], "{action:?}: the panel goes dark");
                assert!(
                    h.state.ending.is_none(),
                    "{action:?}: the computer stays on for the client"
                );
            }
        }

        #[test]
        fn a_shut_lid_locks_when_this_sessions_client_leaves_while_one_works_elsewhere() {
            let (mut h, jobs) = laptop();
            remote_elsewhere_changed(&mut h.state, true);
            let peer = h.ei_remote_session();
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            assert!(!h.state.console_locked(), "its own client shows the desktop");
            assert_eq!(panel_sets(&jobs), [0]);
            h.ei_close(peer);
            assert!(h.state.console_locked());
            assert_eq!(panel_sets(&jobs), Vec::<u8>::new(), "the panel stays dark");
        }

        fn null_fd() -> OwnedFd {
            std::fs::File::open("/dev/null").expect("/dev/null").into()
        }

        #[test]
        fn the_login_screen_holds_the_lid_only_while_a_remote_client_works_elsewhere() {
            let (mut h, _jobs) = laptop();
            h.state.host = crate::compositor::Host::Greeter;
            let calls = capture_calls(&mut h.state);
            remote_elsewhere_changed(&mut h.state, true);
            assert_eq!(calls_but_hints(&calls), [Call::HoldLid]);
            report(&mut h.state, Report::LidHold(null_fd()));
            assert!(h.state.power.lid_hold.is_some());
            remote_elsewhere_changed(&mut h.state, false);
            assert!(h.state.power.lid_hold.is_none(), "logind's own lid action applies again");
            report(&mut h.state, Report::LidHold(null_fd()));
            assert!(
                h.state.power.lid_hold.is_none(),
                "a hold taken after the client left is dropped"
            );
            assert!(calls_but_hints(&calls).is_empty());
        }

        #[test]
        fn a_session_takes_no_lid_hold_of_its_own_for_a_remote_client_elsewhere() {
            let (mut h, _jobs) = laptop();
            let calls = capture_calls(&mut h.state);
            remote_elsewhere_changed(&mut h.state, true);
            assert!(calls_but_hints(&calls).is_empty(), "its startup inhibitor holds the lid");
        }

        #[test]
        fn a_shut_lid_at_the_login_screen_darkens_the_panel_only_with_a_remote_client_elsewhere() {
            let (mut h, jobs) = laptop();
            h.state.host = crate::compositor::Host::Greeter;
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            assert_eq!(panel_sets(&jobs), Vec::<u8>::new(), "logind acts on the lid");
            assert!(h.state.power.lid_timer.is_none());
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::Off);

            remote_elsewhere_changed(&mut h.state, true);
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            assert_eq!(panel_sets(&jobs), [0], "the panel goes dark");
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::Off);
            assert_eq!(panel_sets(&jobs), [60], "opening the lid brings back 60%");

            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            assert_eq!(panel_sets(&jobs), [0]);
            crate::power::input_back(&mut h.state, |_| {});
            assert_eq!(panel_sets(&jobs), [60], "opened away from the login screen's seat");

            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            assert_eq!(panel_sets(&jobs), [0]);
            remote_elsewhere_changed(&mut h.state, false);
            assert_eq!(panel_sets(&jobs), [60], "the panel comes back for logind's action");
            assert!(h.state.power.lid_timer.is_none(), "the login screen runs no lid action");
            assert!(!h.state.console_locked());
        }

        #[test]
        fn a_shut_lid_at_the_login_screen_leaves_the_layout_and_arms_no_lid_check() {
            let mut h = Harness::with_config(Config::default());
            h.state.host = crate::compositor::Host::Greeter;
            h.head("eDP-1", 800, 600);
            let dp = h.head("DP-1", 1920, 1080);
            let names = |h: &Harness| -> Vec<String> {
                h.state.scene.outputs().iter().map(|o| o.name()).collect()
            };
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            crate::power::outputs_changed(&mut h.state);
            h.dispatch();
            assert_eq!(names(&h), ["eDP-1", "DP-1"], "docked, the panel stays");
            h.state.test_heads.retain(|o| *o != dp);
            h.unplug(&dp);
            assert_eq!(names(&h), ["eDP-1"]);
            assert!(h.state.power.lid_timer.is_none(), "no lid check after undocking");
        }

        #[test]
        fn an_inactive_session_runs_no_lid_action() {
            let (mut h, jobs) = laptop();
            crate::backend::pause_session(&mut h.state);
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            lid_grace_over(&mut h.state);
            assert!(!h.state.console_locked());
            let _peer = h.ei_remote_session();
            crate::power::remote_elsewhere_changed(&mut h.state, true);
            assert_eq!(panel_sets(&jobs), Vec::<u8>::new());
        }

        #[test]
        fn a_panel_a_crash_left_dark_comes_back_at_half_as_the_lid_opens() {
            let (mut h, jobs) = laptop_with(0, |_| {});
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            let peer = h.ei_remote_session();
            h.ei_close(peer);
            assert_eq!(
                panel_sets(&jobs),
                Vec::<u8>::new(),
                "a client that comes and goes lights nothing"
            );
            switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::Off);
            assert_eq!(panel_sets(&jobs), [50]);
        }
    }
}
