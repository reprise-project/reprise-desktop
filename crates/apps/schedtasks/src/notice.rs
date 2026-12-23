//! The end of a run and the notice of a failed one. A task New Task writes runs
//! `reprise-schedtasks --failed NAME` after each run (its `ExecStopPost=`), and systemd hands it how
//! the run ended in `$SERVICE_RESULT`, `$EXIT_CODE` and `$EXIT_STATUS`. That stays in a file for the
//! window ([`runs::keep`]); a run that did not succeed raises a notification, unless someone
//! stopped it ([`ended`]).
//!
//! The manager waits for that process and kills what it leaves in the unit, so the balloon
//! belongs to the follower: one process for every failure, in an app scope of its own, which
//! owns [`NAME`], opens a run's output on a click and ends once its last balloon's row in the
//! notification history is gone ([`follow`]). It answers `Show` once the server has the balloon.
//! With no such answer the first process shows the notice itself, with nothing to open
//! ([`hand`], [`tell`]).

use crate::model::Run;
use crate::output::Source;
use crate::runs;
use crate::systemd::{self, UNIT};
use futures_util::StreamExt;
use futures_util::stream::select;
use reprisebus::instance::Handoff;
use reprisebus::notify::{self, Balloon, DEFAULT_ACTION, Event};
use reprisebus::peer::{self, HostOnly};
use reprisebus::{prop, within};
use reprisefs::apps::AppId;
use reprisekit::tr;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zbus::fdo::{self, RequestNameFlags, RequestNameReply};
use zbus::message::Header;
use zbus::names::BusName;
use zbus::{Connection, OwnedObjectPath};

/// The argument that has `reprise-schedtasks` show the balloons of failed runs ([`follow`]).
pub const FOLLOW: &str = "--follow-failures";
/// The argument that opens the window on a run's output, before its service and invocation ID.
pub const OUTPUT: &str = "--output";

const PROGRAM: &str = "reprise-schedtasks";
const VIEW: &str = "output";

/// The follower's bus name, and its interface.
const NAME: &str = "org.reprise.FailedTasks";
const PATH: &str = "/org/reprise/FailedTasks";
/// How long the follower stays with no balloon up.
const LINGER: Duration = Duration::from_secs(5);
/// How long after a call for a balloon the follower may still show it: short of
/// [`reprisebus::METHOD_TIMEOUT`], when the caller gives up and shows the notice itself.
const FRESH: Duration = Duration::from_secs(4);
/// How long a follower just started has to answer.
const STARTING: Duration = Duration::from_secs(5);

/// The notification's body for task `name`'s run that ended as `result` (`$SERVICE_RESULT`),
/// `code` and `status`; None for a run that succeeded. A run its conditions skip never starts,
/// so it is never told.
pub fn text(name: &str, result: &str, code: &str, status: &str) -> Option<String> {
    Some(match (result, code) {
        ("success" | "", _) => return None,
        ("exit-code", "exited") => tr!("failed-exit", name = name, status = status),
        ("exit-code", "") => tr!("failed-not-started", name = name),
        ("signal" | "core-dump", _) => tr!("failed-signal", name = name, signal = status),
        ("timeout", _) => tr!("failed-timeout", name = name),
        (result, _) => tr!("failed-other", name = name, result = result),
    })
}

/// The run this process follows, as the manager has it.
#[derive(Debug, PartialEq, Eq)]
struct Ended {
    service: String,
    /// The service's file: gone, and the path with it as a rule, once the task was deleted.
    file: PathBuf,
    /// When it started, in wall-clock µs.
    at: u64,
    /// A stop or restart of the unit was asked for and is still under way: the Stop button,
    /// `systemctl`, or the session's end. A signal from anywhere else leaves no such job.
    asked: bool,
}

/// The manager's word on the unit whose process asks.
async fn ended(conn: &Connection) -> zbus::Result<Ended> {
    // PID 0 is the caller's own.
    let path: OwnedObjectPath = systemd::call(conn, "GetUnitByPID", &(0u32,))
        .await?
        .body()
        .deserialize()?;
    let unit = systemd::get_all(conn, &path, UNIT).await?;
    let job = prop::<(u32, OwnedObjectPath)>(&unit, "Job").filter(|(id, _)| *id != 0);
    let kind = match job {
        Some((_, job)) => {
            let job = systemd::get_all(conn, &job, "org.freedesktop.systemd1.Job").await?;
            prop::<String>(&job, "JobType").unwrap_or_default()
        }
        None => String::new(),
    };
    Ok(Ended {
        service: prop(&unit, "Id").unwrap_or_default(),
        file: prop::<String>(&unit, "FragmentPath")
            .unwrap_or_default()
            .into(),
        at: prop(&unit, "InactiveExitTimestamp").unwrap_or(0),
        asked: matches!(kind.as_str(), "stop" | "restart"),
    })
}

/// A failed run and the notice of it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Failure {
    run: Source,
    body: String,
}

impl Failure {
    /// Shows its balloon on `conn`; the server's id for it.
    async fn send(&self, conn: &Connection, opens: bool) -> zbus::Result<u32> {
        let (app, summary, view) = (tr!("name"), tr!("failed-title"), tr!("failed-view"));
        // The default action's label stays empty, so a list of the actions shows it once.
        let actions = [(DEFAULT_ACTION, ""), (VIEW, view.as_str())];
        let b = Balloon {
            app: &app,
            icon: crate::ICON,
            summary: &summary,
            body: &self.body,
            actions: if opens { &actions } else { &[] },
        };
        notify::send(conn, &b).await
    }
}

/// Keeps the run of task `name` that the environment says has ended, and raises the notice of it
/// when it failed and nobody stopped it.
pub fn tell(name: &str) {
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let (result, code, status) = (var("SERVICE_RESULT"), var("EXIT_CODE"), var("EXIT_STATUS"));
    let conn = match reprisebus::session() {
        Ok(conn) => conn,
        Err(e) => return log::warn!("the end of {name}'s run is told nowhere: {e}"),
    };
    let ended = reprisebus::wait(ended(&conn));
    if let (Ok(e), Some(dir)) = (&ended, runs::folder()) {
        let run = runs::ended(e.at, &result, &code, &status);
        if let Err(e) = keep(&dir, e, &run) {
            log::warn!("{name}'s last run was not kept: {e}");
        }
    }
    let Some(body) = text(name, &result, &code, &status) else {
        return;
    };
    let id = var("INVOCATION_ID");
    if let Err(e) = tell_on(&conn, ended, &id, body, || start(&[FOLLOW.into()])) {
        log::warn!("the notice of {name}'s failed run was not shown: {e}");
    }
}

/// [`runs::keep`]s `run`, but not for a task deleted while it ran. Delete drops the task's files
/// first and its last run after, so looking for the file once the run is written leaves neither
/// order a last run without a task.
fn keep(dir: &Path, ended: &Ended, run: &Run) -> io::Result<()> {
    runs::keep(dir, &ended.service, run)?;
    if !ended.file.exists() {
        runs::forget(dir, &ended.service);
    }
    Ok(())
}

/// Raises the notice `body` of run `id`, the one `ended`, through the follower (`start` starts one)
/// or, whatever goes wrong there, from this process.
fn tell_on(
    conn: &Connection,
    ended: zbus::Result<Ended>,
    id: &str,
    body: String,
    start: impl FnOnce() -> io::Result<()>,
) -> zbus::Result<()> {
    let mut failure = Failure {
        run: Source::new("", id),
        body,
    };
    let handed = match ended {
        Ok(run) if run.asked => return Ok(()),
        Ok(run) => {
            failure.run.service = run.service;
            hand(conn, &failure, start)
        }
        Err(e) => Err(e),
    };
    let Err(e) = handed else {
        return Ok(());
    };
    log::info!("this notice opens nothing: {e}");
    reprisebus::wait(failure.send(conn, false)).map(drop)
}

/// Has the follower show `failure`, starting one with `start` when none takes it. One that ends
/// as it is asked leaves the call unanswered, so that starts another too.
fn hand(
    conn: &Connection,
    failure: &Failure,
    start: impl FnOnce() -> io::Result<()>,
) -> zbus::Result<()> {
    if reprisebus::wait(ask(conn, failure))? {
        return Ok(());
    }
    start()?;
    let end = Instant::now() + STARTING;
    while !reprisebus::wait(ask(conn, failure))? {
        if Instant::now() > end {
            return Err(zbus::Error::Failure(format!("no {NAME} came up")));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Asks the follower to show `failure`: whether it did, false when there is none or it left the
/// bus without an answer. A sandboxed program holding its name gets nothing.
async fn ask(conn: &Connection, failure: &Failure) -> zbus::Result<bool> {
    let name = BusName::try_from(NAME)?;
    let owner = match fdo::DBusProxy::new(conn).await?.get_name_owner(name).await {
        Ok(owner) => owner,
        Err(fdo::Error::NameHasNoOwner(_)) => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    if peer::sandboxed(conn, &owner).await {
        return Err(zbus::Error::Failure(format!(
            "{NAME} is a sandboxed program's"
        )));
    }
    let run = failure.run.run.as_deref().unwrap_or_default();
    let service = failure.run.service.as_str();
    let body = (service, run, failure.body.as_str(), monotonic());
    let shown = conn.call_method(Some(owner.as_str()), PATH, Some(NAME), "Show", &body);
    match shown.await {
        Ok(_) => Ok(true),
        Err(e) if left(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether `e` is the bus saying the peer called is gone.
fn left(e: &zbus::Error) -> bool {
    reprisebus::error::name(e).is_some_and(|n| {
        [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.NameHasNoOwner",
            "org.freedesktop.DBus.Error.NoReply",
        ]
        .contains(&n.as_str())
    })
}

/// `CLOCK_MONOTONIC` in µs, which every process of the machine reads alike.
fn monotonic() -> u64 {
    systemd::clock(libc::CLOCK_MONOTONIC)
}

/// A call for a balloon.
struct Asked {
    failure: Failure,
    /// When the caller made it ([`monotonic`]): a follower that hung reads it late.
    at: u64,
    /// Told whether the server took the balloon.
    shown: async_channel::Sender<zbus::Result<()>>,
}

impl Asked {
    /// The caller still waits for the answer.
    fn fresh(&self) -> bool {
        monotonic().saturating_sub(self.at) < FRESH.as_micros() as u64
    }
}

struct Follower {
    asked: async_channel::Sender<Asked>,
    host_only: HostOnly,
}

#[zbus::interface(name = "org.reprise.FailedTasks")]
impl Follower {
    /// Shows the balloon `body` of `service`'s failed run `run`, asked for at `at`
    /// ([`monotonic`]); answers once the server has it.
    async fn show(
        &self,
        service: String,
        run: String,
        body: String,
        at: u64,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        self.host_only.check(conn, &header).await?;
        let failure = Failure {
            run: Source::new(&service, &run),
            body,
        };
        let (tx, shown) = async_channel::bounded(1);
        let asked = Asked {
            failure,
            at,
            shown: tx,
        };
        let ending = |_| fdo::Error::NoReply("the follower is ending".into());
        (self.asked.send(asked).await).map_err(|_| ending(()))?;
        let shown = shown.recv().await.map_err(|_| ending(()))?;
        shown.map_err(|e| fdo::Error::Failed(e.to_string()))
    }
}

/// Runs the follower until its last balloon is gone; returns at once beside another.
pub fn follow() {
    let done = reprisebus::session().and_then(|c| reprisebus::wait(following(&c, LINGER, open)));
    if let Err(e) = done {
        log::warn!("the notices of failed runs: {e}");
    }
}

/// [`follow`] on `conn`: `open` gets each run whose balloon or history row is clicked, and it
/// returns once `linger` passes with no balloon up.
async fn following(
    conn: &Connection,
    linger: Duration,
    mut open: impl FnMut(&Source, &Handoff),
) -> zbus::Result<()> {
    enum Next {
        Asked(Asked),
        Event(Event),
    }
    let (asked, asks) = async_channel::unbounded();
    let follower = Follower {
        asked,
        host_only: HostOnly::default(),
    };
    // Subscribed before the first balloon, so no click on it is missed.
    let events = notify::events(conn).await;
    conn.object_server().at(PATH, follower).await?;
    match conn
        .request_name_with_flags(NAME, RequestNameFlags::DO_NOT_QUEUE)
        .await
    {
        Ok(RequestNameReply::PrimaryOwner) => {}
        Ok(_) | Err(zbus::Error::NameTaken) => return Ok(()),
        Err(e) => return Err(e),
    }
    let mut next = std::pin::pin!(select(asks.map(Next::Asked), events.map(Next::Event)));
    let mut up: HashMap<u32, Source> = HashMap::new();
    let mut token = None;
    loop {
        let came = match up.is_empty() {
            true => within(linger, async { Ok(next.next().await) })
                .await
                .ok()
                .flatten(),
            false => next.next().await,
        };
        match came {
            Some(Next::Asked(asked)) if !asked.fresh() => {
                log::info!(
                    "{}: its caller showed this notice",
                    asked.failure.run.service
                );
            }
            Some(Next::Asked(Asked { failure, shown, .. })) => {
                let sent = failure.send(conn, true).await;
                let _ = shown.try_send(sent.map(|id| drop(up.insert(id, failure.run))));
            }
            Some(Next::Event(Event::Token { id, token: t })) => token = Some((id, t)),
            Some(Next::Event(Event::Invoked { id, key })) => {
                let token = token.take().filter(|(of, _)| *of == id).map(|(_, t)| t);
                if let Some(run) = up.get(&id)
                    && [DEFAULT_ACTION, VIEW].contains(&key.as_str())
                {
                    let by_key = false;
                    open(run, &Handoff { token, by_key });
                }
            }
            Some(Next::Event(Event::Closed(id))) => drop(up.remove(&id)),
            Some(Next::Event(Event::ServerChanged)) => up.clear(),
            None => return Ok(()),
        }
    }
}

/// Opens the window on `run`'s output, raised with `handoff`.
fn open(run: &Source, handoff: &Handoff) {
    if let Err(e) = start_handed(&output_args(run), handoff) {
        log::warn!("{}: its output did not open: {e}", run.service);
    }
}

/// The arguments that open the window on `run`'s output, as [`wanted`] reads them.
fn output_args(run: &Source) -> [OsString; 3] {
    let id = run.run.clone().unwrap_or_default();
    [OUTPUT.into(), run.service.clone().into(), id.into()]
}

/// The output the arguments `args` ask for ([`OUTPUT`]): of a run, or a service's latest.
pub fn wanted(args: &[OsString]) -> Option<Source> {
    let (service, run) = match args {
        [flag, service] if flag == OUTPUT => (service, None),
        [flag, service, run] if flag == OUTPUT => (service, Some(run)),
        _ => return None,
    };
    let run = run.map(|r| r.to_string_lossy()).unwrap_or_default();
    Some(Source::new(&service.to_string_lossy(), &run))
}

fn start(args: &[OsString]) -> io::Result<()> {
    start_handed(args, &Handoff::default())
}

/// Starts this program with `args` in an app scope of its own, by the path it was started by:
/// the user manager's `PATH` may lack its folder, or find another copy first.
fn start_handed(args: &[OsString], handoff: &Handoff) -> io::Result<()> {
    let me = std::env::args_os().next().unwrap_or_else(|| PROGRAM.into());
    let argv: Vec<OsString> = std::iter::once(me).chain(args.iter().cloned()).collect();
    repriseapp::spawn_handed(&argv, None, AppId::new(PROGRAM).as_ref(), handoff)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::systemd::{DEST, PATH};
    use reprisebus::mutex::lock;
    use reprisebus::testbus::{Bus, bus_with_no_services, connect, serve};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use zbus::object_server::SignalEmitter;

    #[test]
    fn only_a_run_that_did_not_succeed_is_told() {
        for (result, code, status, said) in [
            (
                "exit-code",
                "exited",
                "2",
                "'Back up' exited with status 2.",
            ),
            (
                "signal",
                "killed",
                "KILL",
                "'Back up' was ended by signal KILL.",
            ),
            (
                "core-dump",
                "dumped",
                "SEGV",
                "'Back up' was ended by signal SEGV.",
            ),
            ("timeout", "killed", "TERM", "'Back up' ran out of time."),
            ("oom-kill", "killed", "KILL", "'Back up' failed: oom-kill."),
        ] {
            assert_eq!(
                text("Back up", result, code, status),
                Some(said.to_string()),
                "{result}"
            );
        }
        assert_eq!(text("Back up", "success", "exited", "0"), None);
        assert_eq!(
            text("Back up", "exit-code", "", ""),
            Some("'Back up' failed before the program started.".to_string()),
            "a step before the program failed, as an at-startup task's stamp"
        );
        assert_eq!(text("Back up", "", "", ""), None, "run by hand");
    }

    struct Manager;

    #[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
    impl Manager {
        #[zbus(name = "GetUnitByPID")]
        fn get_unit_by_pid(&self, pid: u32) -> OwnedObjectPath {
            assert_eq!(pid, 0, "the caller's own");
            OwnedObjectPath::try_from(SERVICE_PATH).unwrap()
        }
    }

    const SERVICE_PATH: &str = "/org/freedesktop/systemd1/unit/task";
    const JOB_PATH: &str = "/org/freedesktop/systemd1/job/7";

    struct Unit(u32);

    #[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
    impl Unit {
        #[zbus(property)]
        fn id(&self) -> String {
            "reprise-task-back-up.service".into()
        }
        #[zbus(property)]
        fn fragment_path(&self) -> String {
            "/home/u/reprise-task-back-up.service".into()
        }
        #[zbus(property)]
        fn inactive_exit_timestamp(&self) -> u64 {
            1_900_000_000_000_000
        }
        #[zbus(property)]
        fn job(&self) -> (u32, OwnedObjectPath) {
            let path = if self.0 == 0 { "/" } else { JOB_PATH };
            (self.0, OwnedObjectPath::try_from(path).unwrap())
        }
    }

    struct Job(&'static str);

    #[zbus::interface(name = "org.freedesktop.systemd1.Job")]
    impl Job {
        #[zbus(property)]
        fn job_type(&self) -> String {
            self.0.into()
        }
    }

    #[test]
    fn only_a_run_with_a_stop_under_way_was_asked_to_end() {
        for (job, asked) in [
            (None, false),
            (Some("start"), false),
            (Some("stop"), true),
            (Some("restart"), true),
        ] {
            let Some(bus) = bus_with_no_services() else {
                return;
            };
            zbus::block_on(async {
                let _fake = manager(&bus, job).await;
                let run = ended(&connect(&bus.1).await).await.unwrap();
                let service = "reprise-task-back-up.service".to_string();
                let want = Ended {
                    service,
                    file: "/home/u/reprise-task-back-up.service".into(),
                    at: 1_900_000_000_000_000,
                    asked,
                };
                assert_eq!(run, want, "{job:?}");
            });
        }
    }

    #[test]
    fn a_task_deleted_while_it_ran_leaves_no_last_run() {
        let tmp = tempfile::tempdir().unwrap();
        let (runs, file) = (tmp.path().join("runs"), tmp.path().join("there.service"));
        std::fs::write(&file, "").unwrap();
        for (file, left) in [(file, 1), (tmp.path().join("gone"), 0), (PathBuf::new(), 0)] {
            let ended = Ended {
                service: "reprise-task-back-up.service".into(),
                file,
                at: 1,
                asked: true,
            };
            keep(&runs, &ended, &Run::default()).unwrap();
            assert_eq!(std::fs::read_dir(&runs).unwrap().count(), left);
        }
    }

    /// A user manager on `bus` that says the caller's unit has a job of kind `job`.
    async fn manager(bus: &Bus, job: Option<&'static str>) -> Connection {
        let fake = connect(&bus.1).await;
        serve(&fake, PATH, Manager).await;
        serve(&fake, SERVICE_PATH, Unit(if job.is_some() { 7 } else { 0 })).await;
        if let Some(kind) = job {
            serve(&fake, JOB_PATH, Job(kind)).await;
        }
        fake.request_name(DEST).await.unwrap();
        fake
    }

    /// The balloons a server was sent: each body and its actions. The first gets id 1.
    type Sent = Arc<Mutex<Vec<(String, Vec<String>)>>>;

    struct Server(Sent);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Server {
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            _app: String,
            _replaces: u32,
            _icon: String,
            _summary: String,
            body: String,
            actions: Vec<String>,
            _hints: HashMap<String, zbus::OwnedVariant>,
            _timeout: i32,
        ) -> fdo::Result<u32> {
            if body == "refused" {
                return Err(fdo::Error::LimitsExceeded("too many".into()));
            }
            let mut sent = lock(&self.0);
            sent.push((body, actions));
            Ok(sent.len() as u32)
        }
    }

    const SERVER: &str = "org.freedesktop.Notifications";
    const SERVER_PATH: &str = "/org/freedesktop/Notifications";

    async fn server(bus: &Bus) -> (Connection, Sent) {
        let (conn, sent) = (connect(&bus.1).await, Sent::default());
        serve(&conn, SERVER_PATH, Server(sent.clone())).await;
        conn.request_name(SERVER).await.unwrap();
        (conn, sent)
    }

    fn bodies(sent: &Sent) -> Vec<String> {
        lock(sent).iter().map(|(body, _)| body.clone()).collect()
    }

    type Opened = Arc<Mutex<Vec<(Source, Handoff)>>>;

    /// A follower on a connection of its own, and its bus name; the thread ends with it.
    fn follower(bus: &Bus, linger: Duration, opened: &Opened) -> (JoinHandle<()>, String) {
        let conn = zbus::block_on(connect(&bus.1));
        let name = conn.unique_name().unwrap().to_string();
        let opened = opened.clone();
        let thread = std::thread::spawn(move || {
            let open = |run: &Source, h: &Handoff| lock(&opened).push((run.clone(), h.clone()));
            reprisebus::wait(following(&conn, linger, open)).unwrap();
        });
        (thread, name)
    }

    const RUN: &str = "8ad5d81b5f154701a47dc7732deb907d";
    const LONG: Duration = Duration::from_secs(60);

    /// The manager's word on this process's unit.
    fn word(conn: &Connection) -> zbus::Result<Ended> {
        reprisebus::wait(ended(conn))
    }

    fn never() -> io::Result<()> {
        panic!("a follower is there")
    }

    #[test]
    fn a_run_someone_stopped_raises_no_notice() {
        let Some(bus) = bus_with_no_services() else {
            return;
        };
        let (_manager, (_server, sent), conn) = zbus::block_on(async {
            (
                manager(&bus, Some("stop")).await,
                server(&bus).await,
                connect(&bus.1).await,
            )
        });
        tell_on(&conn, word(&conn), RUN, "ended by TERM".into(), never).unwrap();
        assert_eq!(bodies(&sent), [""; 0]);
    }

    #[test]
    fn one_follower_shows_every_failure_and_opens_the_run_clicked_until_its_rows_are_gone() {
        let Some(bus) = bus_with_no_services() else {
            return;
        };
        let (_manager, (server, sent), conn) = zbus::block_on(async {
            (
                manager(&bus, None).await,
                server(&bus).await,
                connect(&bus.1).await,
            )
        });
        let opened = Opened::default();
        let mut started = None;
        let start = || {
            started = Some(follower(&bus, Duration::from_millis(300), &opened));
            Ok(())
        };
        tell_on(&conn, word(&conn), RUN, "first".into(), start).unwrap();
        tell_on(&conn, word(&conn), "", "second".into(), never).unwrap();
        let (thread, name) = started.expect("the first failure starts it");
        assert_eq!(bodies(&sent), ["first", "second"]);
        for (_, actions) in lock(&sent).iter() {
            assert_eq!(actions, &["default", "", "output", "View Output"]);
        }
        let signal = |member: &str, body: &dyn Fn(&SignalEmitter<'_>) -> zbus::Result<()>| {
            let emitter = SignalEmitter::new(&server, SERVER_PATH).unwrap();
            let to = zbus::names::BusName::try_from(name.clone()).unwrap();
            body(&emitter.set_destination(to)).expect(member);
        };
        let emit = |member: &'static str, id: u32, arg: &'static str| {
            signal(member, &|e| {
                zbus::block_on(e.emit(SERVER, member, &(id, arg)))
            })
        };
        let closed = |id: u32| {
            signal("NotificationClosed", &|e| {
                zbus::block_on(e.emit(SERVER, "NotificationClosed", &(id, 2u32)))
            })
        };
        emit("ActivationToken", 1, "token-1");
        emit("ActionInvoked", 1, DEFAULT_ACTION);
        emit("ActionInvoked", 1, "other");
        emit("ActionInvoked", 9, VIEW);
        closed(1);
        std::thread::sleep(Duration::from_millis(400));
        assert!(!thread.is_finished(), "the second is still up");
        emit("ActionInvoked", 2, VIEW);
        closed(2);
        thread.join().unwrap();
        let service = "reprise-task-back-up.service";
        let token = Handoff {
            token: Some("token-1".into()),
            by_key: false,
        };
        assert_eq!(
            *lock(&opened),
            [
                (Source::new(service, RUN), token),
                (Source::new(service, ""), Handoff::default()),
            ]
        );
    }

    /// A follower that leaves the bus as it is asked.
    struct Ending;

    #[zbus::interface(name = "org.reprise.FailedTasks")]
    impl Ending {
        async fn show(
            &self,
            _service: String,
            _run: String,
            _body: String,
            _at: u64,
            #[zbus(connection)] conn: &Connection,
        ) {
            conn.clone().close().await.unwrap();
        }
    }

    #[test]
    fn a_failure_handed_to_a_follower_that_ends_goes_to_a_new_one() {
        let Some(bus) = bus_with_no_services() else {
            return;
        };
        let (_manager, (_server, sent), conn) = zbus::block_on(async {
            (
                manager(&bus, None).await,
                server(&bus).await,
                connect(&bus.1).await,
            )
        });
        let ending = zbus::block_on(async {
            let c = connect(&bus.1).await;
            serve(&c, super::PATH, Ending).await;
            c.request_name(NAME).await.unwrap();
            c
        });
        let opened = Opened::default();
        let start = || {
            follower(&bus, LONG, &opened);
            Ok(())
        };
        tell_on(&conn, word(&conn), RUN, "late".into(), start).unwrap();
        drop(ending);
        let sent = lock(&sent);
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].1.len(),
            4,
            "the new follower's, which opens the run"
        );
    }

    #[test]
    fn with_no_follower_or_no_word_from_the_manager_the_notice_shows_with_nothing_to_open() {
        let Some(bus) = bus_with_no_services() else {
            return;
        };
        let ((_server, sent), conn) =
            zbus::block_on(async { (server(&bus).await, connect(&bus.1).await) });
        tell_on(&conn, word(&conn), RUN, "no manager".into(), never).unwrap();
        let _manager = zbus::block_on(manager(&bus, None));
        let gone = || Err(io::ErrorKind::NotFound.into());
        tell_on(&conn, word(&conn), RUN, "no program".into(), gone).unwrap();
        assert_eq!(
            *lock(&sent),
            [("no manager".into(), vec![]), ("no program".into(), vec![])]
        );
    }

    #[test]
    fn a_follower_whose_balloon_the_server_refuses_says_so() {
        let Some(bus) = bus_with_no_services() else {
            return;
        };
        let (_manager, _server, conn) = zbus::block_on(async {
            (
                manager(&bus, None).await,
                server(&bus).await,
                connect(&bus.1).await,
            )
        });
        let start = || {
            follower(&bus, LONG, &Opened::default());
            Ok(())
        };
        let failure = Failure {
            run: Source::new("a.service", RUN),
            body: "refused".into(),
        };
        let e = hand(&conn, &failure, start).unwrap_err();
        assert!(e.to_string().contains("too many"), "{e}");
    }

    #[test]
    fn a_failure_its_caller_gave_up_on_is_not_shown_again() {
        let Some(bus) = bus_with_no_services() else {
            return;
        };
        let ((_server, sent), conn) =
            zbus::block_on(async { (server(&bus).await, connect(&bus.1).await) });
        let mut name = String::new();
        let start = || {
            name = follower(&bus, LONG, &Opened::default()).1;
            Ok(())
        };
        let failure = Failure {
            run: Source::new("a.service", RUN),
            body: "in time".into(),
        };
        hand(&conn, &failure, start).unwrap();
        let given_up = monotonic() - reprisebus::METHOD_TIMEOUT.as_micros() as u64;
        let body = ("a.service", RUN, "late", given_up);
        let to = Some(name.as_str());
        let late = conn.call_method(to, super::PATH, Some(NAME), "Show", &body);
        assert!(reprisebus::wait(late).is_err());
        assert_eq!(bodies(&sent), ["in time"]);
    }

    #[test]
    fn a_second_follower_leaves_at_once() {
        let Some(bus) = bus_with_no_services() else {
            return;
        };
        let _first = zbus::block_on(async {
            let c = connect(&bus.1).await;
            c.request_name(NAME).await.unwrap();
            c
        });
        follower(&bus, LONG, &Opened::default()).0.join().unwrap();
    }

    #[test]
    fn the_window_reads_back_the_run_a_click_opens() {
        for run in [RUN, ""] {
            let run = Source::new("reprise-task-back-up.service", run);
            assert_eq!(wanted(&output_args(&run)), Some(run));
        }
        let by_hand = ["--output".into(), "backup.service".into()];
        assert_eq!(wanted(&by_hand), Some(Source::new("backup.service", "")));
        assert_eq!(wanted(&[]), None);
        assert_eq!(wanted(&["--other".into(), "backup.service".into()]), None);
    }
}
