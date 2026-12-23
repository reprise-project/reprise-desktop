//! The systemd user manager on the session bus. [`watch`] starts two threads: one runs the
//! window's commands and reads the timers after each, the other follows the manager's signals and
//! asks for a read when a shown timer or its unit changes, a unit file is enabled or disabled, or
//! the manager reloads. The window never waits on the bus.

use crate::model::{self, Run, Task};
use crate::output::Source;
use crate::units::{self, NewTask};
use futures_util::StreamExt;
use repriseapp::Poster;
use reprisebus::mutex::lock;
use reprisebus::{Props, Signal, prop};
use reprisekit::tr;
use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use zbus::OwnedObjectPath;
use zbus::zvariant::DynamicType;
use zbus::{Connection, MatchRule, Message};

pub const DEST: &str = "org.freedesktop.systemd1";
pub const PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
pub const UNIT: &str = "org.freedesktop.systemd1.Unit";
const TIMER: &str = "org.freedesktop.systemd1.Timer";
const SERVICE: &str = "org.freedesktop.systemd1.Service";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Every unit's object lies under this path.
const UNITS: &str = "/org/freedesktop/systemd1/unit";

/// How long a read waits after a change, so one read takes in the burst a start or stop sends.
const SETTLE: Duration = Duration::from_millis(150);

/// How long the manager has to stop, unload or start a timer.
const TURN: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    Refresh,
    /// Start the unit a timer runs, `backup.service`.
    Run(String),
    /// Stop that unit.
    Stop(String),
    /// Read these lines from the journal ([`crate::output::journal`]).
    Output(Source),
    /// Write `task`'s unit files ([`units::write`]), reload, and enable and start its timer.
    /// `taken` are the timers shown, whose names the new one keeps clear of.
    Create {
        task: NewTask,
        taken: Vec<String>,
    },
    /// Rewrite the pair of a timer New Task wrote with `task` ([`edit`]); the unit names stay. `was` is the task the files held when Edit opened them.
    Edit {
        timer: String,
        was: NewTask,
        task: NewTask,
    },
    /// Disable and stop a timer New Task wrote and its service, remove both files and reload.
    Delete(String),
    /// Enable and start a timer (`on`), or disable and stop it. `file_state` is its
    /// `UnitFileState`: only an enabled or disabled file is changed, a static or transient timer
    /// is only started or stopped.
    Turn {
        timer: String,
        file_state: String,
        on: bool,
    },
    /// The window is gone: end once the commands before this one are done.
    End,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Update {
    /// The timers by name, or why the manager could not list them.
    Tasks(Result<Vec<Task>, String>),
    /// The last run of this timer's service, which the manager forgot, None when there is no trace
    /// of one ([`crate::runs::recall`]).
    LastRun(String, Option<Run>),
    /// The manager refused a command; its message.
    Refused(Cmd, String),
    /// Edit wrote this timer's files, but the manager did not load them; its message.
    Unloaded(String, String),
    /// Those journal lines, or why they could not be read.
    Output(Source, Result<String, String>),
    /// New Task made this timer.
    Created(String),
}

/// The window's end of the threads. Dropped, it waits for the commands sent, so a window closed
/// right after OK leaves no edit half done.
pub struct Bus {
    pub cmds: Sender<Cmd>,
    pub updates: Receiver<Update>,
    pub worker: Option<JoinHandle<()>>,
}

impl Drop for Bus {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = self.cmds.send(Cmd::End);
            let _ = worker.join();
        }
    }
}

/// Starts the threads and the first read.
pub fn watch(waker: repriseapp::Waker) -> Bus {
    let (cmds, rx) = channel();
    let (post, updates) = Poster::channel(waker);
    let shown = Arc::new(Mutex::new(HashSet::new()));
    let tx = cmds.clone();
    let paths = Arc::clone(&shown);
    let worker = spawn("reprise-schedtasks-bus", move || serve(rx, post, paths));
    spawn("reprise-schedtasks-changes", move || {
        follow_changes(tx, shown)
    });
    let _ = cmds.send(Cmd::Refresh);
    Bus {
        cmds,
        updates,
        worker,
    }
}

pub fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(f)
        .inspect_err(|e| log::warn!("could not start the {name} thread: {e}"))
        .ok()
}

/// Runs commands as they come, the queued ones together, then reads the timers. Before the first
/// read and before any command it finishes the edits left on hold ([`free_held`]); not before
/// every read, as the reload in it asks for the next one.
fn serve(rx: Receiver<Cmd>, post: Poster<Update>, shown: Arc<Mutex<HashSet<String>>>) {
    let mut first_read = true;
    let mut asked_runs = HashSet::new();
    while let Ok(first) = rx.recv() {
        if first == Cmd::Refresh {
            std::thread::sleep(SETTLE);
        }
        let batch: Vec<Cmd> = std::iter::once(first).chain(rx.try_iter()).collect();
        let (outputs, batch): (Vec<Cmd>, Vec<Cmd>) =
            batch.into_iter().partition(|c| matches!(c, Cmd::Output(_)));
        for cmd in outputs {
            if let Cmd::Output(source) = cmd {
                let post = post.clone();
                spawn("reprise-schedtasks-journal", move || {
                    let read = crate::output::journal(&source);
                    post.post(Update::Output(source, read));
                });
            }
        }
        if batch.is_empty() {
            continue;
        }
        let end = batch.contains(&Cmd::End);
        let asked = |c: &&Cmd| !matches!(c, Cmd::Refresh | Cmd::End);
        if end && !batch.iter().any(|c| asked(&c)) {
            return;
        }
        let conn = match reprisebus::session() {
            Ok(c) => c,
            Err(e) => {
                log::info!("no session bus: {e}");
                post.post(Update::Tasks(Err(told(&e))));
                if end {
                    return;
                }
                continue;
            }
        };
        let folders = reprisebus::wait(unit_dir(&conn));
        let dir = folders.as_ref().map(|f| f.own.as_path());
        if let Some(folders) = &folders
            && (std::mem::take(&mut first_read) || batch.iter().any(|c| asked(&c)))
        {
            reprisebus::wait(free_held(&conn, folders));
        }
        for cmd in batch.iter().filter(asked) {
            let done = match cmd {
                Cmd::Create { task, taken } => {
                    reprisebus::wait(create(&conn, folders.as_ref(), task, taken))
                        .map(|timer| post.post(Update::Created(timer)))
                }
                Cmd::Edit { timer, was, task } => {
                    reprisebus::wait(edit(&conn, folders.as_ref(), timer, was, task)).map(|e| {
                        if let Edited::Unloaded(why) = e {
                            log::warn!("{timer} is written and not loaded: {why}");
                            post.post(Update::Unloaded(timer.clone(), why));
                        }
                    })
                }
                Cmd::Delete(timer) => reprisebus::wait(delete(&conn, folders.as_ref(), timer)),
                cmd => reprisebus::wait(act(&conn, cmd)),
            };
            if let Err(e) = done {
                log::warn!("{cmd:?}: {e}");
                post.post(Update::Refused(cmd.clone(), told(&e)));
            }
        }
        if end {
            return;
        }
        match reprisebus::wait(read(&conn, clocks(), dir)) {
            Ok((tasks, paths)) => {
                *lock(&shown) = paths;
                post.post(Update::Tasks(Ok(tasks.clone())));
                let post = post.clone();
                let found = move |timer, run| {
                    post.post(Update::LastRun(timer, run));
                };
                let (folders, read) = (folders.as_ref(), crate::runs::journal);
                crate::runs::recall(&tasks, &mut asked_runs, folders, read, found);
            }
            Err(e) => {
                log::info!("systemd user timers: {e}");
                post.post(Update::Tasks(Err(told(&e))));
            }
        }
    }
}

/// An error as the user reads it: the manager's message, or the error itself.
fn told(e: &zbus::Error) -> String {
    reprisebus::error::message(e).map_or_else(|| e.to_string(), String::from)
}

/// The wall clock and `CLOCK_MONOTONIC` in µs.
fn clocks() -> (u64, u64) {
    (clock(libc::CLOCK_REALTIME), clock(libc::CLOCK_MONOTONIC))
}

/// `id`'s time in µs.
pub fn clock(id: libc::clockid_t) -> u64 {
    // SAFETY: `timespec` is plain data, and `clock_gettime` writes only `ts`.
    let ts = unsafe {
        let mut ts: libc::timespec = std::mem::zeroed();
        libc::clock_gettime(id, &mut ts);
        ts
    };
    ts.tv_sec as u64 * 1_000_000 + ts.tv_nsec as u64 / 1_000
}

pub async fn call<B>(conn: &Connection, method: &str, body: &B) -> zbus::Result<Message>
where
    B: serde::Serialize + DynamicType,
{
    conn.call_method(Some(DEST), PATH, Some(MANAGER), method, body)
        .await
}

pub async fn get_all(
    conn: &Connection,
    path: &OwnedObjectPath,
    iface: &str,
) -> zbus::Result<Props> {
    conn.call_method(Some(DEST), path, Some(PROPERTIES), "GetAll", &(iface,))
        .await?
        .body()
        .deserialize()
}

async fn load(conn: &Connection, name: &str) -> zbus::Result<OwnedObjectPath> {
    call(conn, "LoadUnit", &(name,)).await?.body().deserialize()
}

/// The folders of the manager's own search path, which can differ from this program's
/// `$XDG_CONFIG_HOME`.
async fn unit_dir(conn: &Connection) -> Option<units::Folders> {
    let reply = conn
        .call_method(
            Some(DEST),
            PATH,
            Some(PROPERTIES),
            "Get",
            &(MANAGER, "UnitPath"),
        )
        .await
        .inspect_err(|e| log::info!("systemd UnitPath: {e}"))
        .ok()?;
    let search: zbus::OwnedVariant = reply.body().deserialize().ok()?;
    units::Folders::of(&Vec::<String>::try_from(search).ok()?)
}

/// A `ListUnitsByPatterns` row: name, description, load, active and sub state, followed unit,
/// object path, job id, type and path.
type Listed = (
    String,
    String,
    String,
    String,
    String,
    String,
    OwnedObjectPath,
    u32,
    String,
    OwnedObjectPath,
);

/// The timers the manager has loaded and those with a unit file, templates left out.
async fn timer_names(conn: &Connection) -> zbus::Result<BTreeSet<String>> {
    let (states, patterns): (&[&str], &[&str]) = (&[], &["*.timer"]);
    let loaded: Vec<Listed> = call(conn, "ListUnitsByPatterns", &(states, patterns))
        .await?
        .body()
        .deserialize()?;
    let files: Vec<(String, String)> = call(conn, "ListUnitFilesByPatterns", &(states, patterns))
        .await?
        .body()
        .deserialize()?;
    let mut names: BTreeSet<String> = loaded.into_iter().map(|u| u.0).collect();
    names.extend(
        files
            .into_iter()
            .filter_map(|(path, _)| Some(Path::new(&path).file_name()?.to_str()?.to_string())),
    );
    names.retain(|n| !n.contains("@."));
    Ok(names)
}

/// Every loaded timer, sorted by name, and the object paths of the timers and their units.
/// `now` is [`clocks`], `dir` the own folder of [`unit_dir`]. A timer that does not read is
/// left out.
pub async fn read(
    conn: &Connection,
    now: (u64, u64),
    dir: Option<&Path>,
) -> zbus::Result<(Vec<Task>, HashSet<String>)> {
    let mut tasks = Vec::new();
    let mut paths = HashSet::new();
    for name in timer_names(conn).await? {
        match task(conn, &name, now, dir).await {
            Ok(Some((t, timer, service))) => {
                tasks.push(t);
                paths.insert(timer.to_string());
                paths.insert(service.to_string());
            }
            Ok(None) => {}
            Err(e) => log::info!("{name}: {e}"),
        }
    }
    tasks.sort_by_cached_key(|t| (t.name().to_lowercase(), t.timer.clone()));
    Ok((tasks, paths))
}

/// Timer `name` and the paths of it and its unit; None when its file is missing or masked.
async fn task(
    conn: &Connection,
    name: &str,
    now: (u64, u64),
    dir: Option<&Path>,
) -> zbus::Result<Option<(Task, OwnedObjectPath, OwnedObjectPath)>> {
    let text = |p: &Props, k: &str| prop::<String>(p, k).unwrap_or_default();
    let path = load(conn, name).await?;
    let unit = get_all(conn, &path, UNIT).await?;
    if text(&unit, "LoadState") != "loaded" {
        return Ok(None);
    }
    let timer = get_all(conn, &path, TIMER).await?;
    let service = text(&timer, "Unit");
    let service_path = load(conn, &service).await?;
    let started = get_all(conn, &service_path, UNIT).await?;
    let loaded = text(&started, "LoadState") == "loaded";
    let exec = match loaded {
        true => get_all(conn, &service_path, SERVICE)
            .await
            .unwrap_or_default(),
        false => Props::default(),
    };
    let time = |k: &str| prop::<u64>(&timer, k).unwrap_or(0);
    let calendar = prop::<Vec<(String, String, u64)>>(&timer, "TimersCalendar").unwrap_or_default();
    let monotonic = prop::<Vec<(String, u64, u64)>>(&timer, "TimersMonotonic").unwrap_or_default();
    let file = text(&unit, "FragmentPath");
    let ours = dir.is_some_and(|d| units::ours(d, name, &file));
    // Without a monotonic time it is the date of a Persistent= timer's stamp file, which the
    // timer's first start makes as well as a run.
    let last_trigger = match ours && time("LastTriggerUSecMonotonic") == 0 {
        true => 0,
        false => time("LastTriggerUSec"),
    };
    let t = Task {
        ours,
        timer: name.to_string(),
        description: if loaded {
            text(&started, "Description")
        } else {
            String::new()
        },
        service_state: if loaded {
            text(&started, "ActiveState")
        } else {
            String::new()
        },
        service,
        timer_state: timer_state(&unit),
        file_state: text(&unit, "UnitFileState"),
        calendar: calendar.into_iter().map(|(b, spec, _)| (b, spec)).collect(),
        monotonic: monotonic.into_iter().map(|(b, us, _)| (b, us)).collect(),
        next: model::next_elapse(
            time("NextElapseUSecRealtime"),
            time("NextElapseUSecMonotonic"),
            now,
        ),
        run_missed: prop(&timer, "Persistent").unwrap_or(false),
        last: model::last_run([
            last_trigger,
            prop(&exec, "ExecMainStartTimestamp").unwrap_or(0),
            prop(&started, "InactiveExitTimestamp").unwrap_or(0),
        ]),
        result: text(&exec, "Result"),
        exit_code: prop(&exec, "ExecMainCode").unwrap_or(0),
        exit_status: prop(&exec, "ExecMainStatus").unwrap_or(0),
        run_unread: false,
        command: command(&exec),
        once_per_boot: prop::<Vec<Exec>>(&exec, "ExecStartPre")
            .unwrap_or_default()
            .iter()
            .any(|e| e.1.get(1).is_some_and(|a| a == units::ONCE_PER_BOOT)),
        // The manager reports false as well before it first checks them.
        condition_met: prop::<u64>(&started, "ConditionTimestamp").unwrap_or(0) == 0
            || prop(&started, "ConditionResult").unwrap_or(true),
        file,
    };
    Ok(Some((t, path, service_path)))
}

/// A timer's `ActiveState`, "activating" while its start is queued: a task that makes up missed
/// runs waits so for the desktop, and only the queued job tells it from a disabled one.
fn timer_state(unit: &Props) -> String {
    let state = prop::<String>(unit, "ActiveState").unwrap_or_default();
    let queued = prop::<(u32, OwnedObjectPath)>(unit, "Job").is_some_and(|(id, _)| id != 0);
    match state.as_str() {
        "inactive" | "failed" if queued => "activating".into(),
        _ => state,
    }
}

/// One `ExecStart` entry: path, argv, ignore failure, start and exit times, pid, code, status.
type Exec = (String, Vec<String>, bool, u64, u64, u64, u64, u32, i32, i32);

/// The service's `ExecStart` command lines, an argument holding a space in quotes.
fn command(exec: &Props) -> String {
    let lines = prop::<Vec<Exec>>(exec, "ExecStart").unwrap_or_default();
    let quote = |a: &String| match a.contains(char::is_whitespace) || a.is_empty() {
        true => format!("\"{a}\""),
        false => a.clone(),
    };
    lines
        .iter()
        .map(|e| e.1.iter().map(quote).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Runs `cmd` as `systemctl --user start`, `stop`, `enable --now` or `disable --now` would. Run
/// Now on a service that is not running forgets its runs this boot ([`forget_runs`]), so it runs.
pub async fn act(conn: &Connection, cmd: &Cmd) -> zbus::Result<()> {
    match cmd {
        Cmd::Refresh
        | Cmd::Output(_)
        | Cmd::Create { .. }
        | Cmd::Edit { .. }
        | Cmd::Delete(_)
        | Cmd::End => {}
        Cmd::Run(service) => {
            forget_runs(conn, service, true).await;
            call(conn, "StartUnit", &(service, "replace")).await?;
        }
        Cmd::Stop(service) => {
            call(conn, "StopUnit", &(service, "replace")).await?;
        }
        Cmd::Turn {
            timer,
            file_state,
            on,
        } => {
            let units = [timer.as_str()];
            if *on && file_state == "disabled" {
                call(conn, "EnableUnitFiles", &(&units[..], false, false)).await?;
                call(conn, "Reload", &()).await?;
            } else if !on && file_state.starts_with("enabled") {
                let runtime = file_state == "enabled-runtime";
                call(conn, "DisableUnitFiles", &(&units[..], runtime)).await?;
                call(conn, "Reload", &()).await?;
            }
            if *on && units::is_our_stem(timer.strip_suffix(".timer").unwrap_or_default()) {
                forget_missed(conn, timer).await;
            }
            let job = if *on { "StartUnit" } else { "StopUnit" };
            call(conn, job, &(timer, "replace")).await?;
        }
    }
    Ok(())
}

/// Writes `task` in the own folder of `folders` ([`unit_dir`]), enables it, reloads and starts
/// its timer, as `systemctl --user enable` and `daemon-reload` and `start` would; returns the
/// timer. A step that fails after the files are written takes them away again.
async fn create(
    conn: &Connection,
    folders: Option<&units::Folders>,
    task: &NewTask,
    taken: &[String],
) -> zbus::Result<String> {
    let folders = folders.ok_or_else(no_folder)?;
    let dir = &folders.own;
    check_name(conn, &task.name, "").await?;
    let timer = units::write(folders, task, taken, units::notifier().as_deref())
        .map_err(|e| failed(&e.to_string()))?;
    let units = [timer.as_str()];
    let service = timer.replace(".timer", ".service");
    if let Some(runs) = &folders.runs {
        crate::runs::forget(runs, &service);
    }
    let started = async {
        call(conn, "EnableUnitFiles", &(&units[..], false, false)).await?;
        call(conn, "Reload", &()).await?;
        forget_runs(conn, &service, false).await;
        if task.run_missed {
            forget_missed(conn, &timer).await;
        }
        call(conn, "StartUnit", &(&timer, "replace")).await
    };
    let Err(e) = started.await else {
        return Ok(timer);
    };
    let _ = call(conn, "DisableUnitFiles", &(&units[..], false)).await;
    let removed = units::remove(dir, &timer);
    let _ = call(conn, "Reload", &()).await;
    match removed {
        Ok(()) => Err(e),
        Err(left) => Err(failed(&format!(
            "{}; {timer} and its service stay in {}: {left}",
            told(&e),
            dir.display()
        ))),
    }
}

/// Refuses `name` when a task other than timer `own`'s has it now: another window or a hand-made
/// unit may have taken it since the list the box checks was read.
async fn check_name(conn: &Connection, name: &str, own: &str) -> zbus::Result<()> {
    let (tasks, _) = read(conn, clocks(), None).await?;
    let mut others = tasks.iter().filter(|t| t.timer != own);
    match others.any(|t| units::same_name(t.name(), name)) {
        true => Err(failed(&tr!("new-name-taken"))),
        false => Ok(()),
    }
}

/// The pair of timer `timer` in `dir` is ours ([`units::ours`]) by the manager's current
/// `FragmentPath`.
async fn check_ours(conn: &Connection, dir: &Path, timer: &str) -> zbus::Result<()> {
    let not_ours = || failed("Scheduled Tasks did not make this task");
    if !timer.strip_suffix(".timer").is_some_and(units::is_our_stem) {
        return Err(not_ours());
    }
    let fragment = unit(conn, timer).await?;
    let fragment = prop::<String>(&fragment, "FragmentPath").unwrap_or_default();
    match units::ours(dir, timer, &fragment) {
        true => Ok(()),
        false => Err(not_ours()),
    }
}

/// What [`edit`] did once it wrote the files.
#[derive(Debug, PartialEq, Eq)]
enum Edited {
    Done,
    /// The manager did not take them; its message.
    Unloaded(String),
}

/// Rewrites the pair of timer `timer` in the own folder of `folders` with `task`, when the pair is
/// ours and still holds `was`, so a change made by hand while the box was open is never lost. An
/// error leaves the task as it was.
///
/// The manager counts a schedule from the timer's last run, or else from when it last started, and
/// runs at once what fell between that and now. So a started timer that gets another schedule
/// starts anew under a [`units::Hold`] ([`renew`]). So does one that is to make up missed runs, as
/// only its start makes the stamp file they are counted from. Any other needs a reload only.
async fn edit(
    conn: &Connection,
    folders: Option<&units::Folders>,
    timer: &str,
    was: &NewTask,
    task: &NewTask,
) -> zbus::Result<Edited> {
    let folders = folders.ok_or_else(no_folder)?;
    let dir = &folders.own;
    check_ours(conn, dir, timer).await?;
    if units::read(dir, timer).as_ref() != Some(was) {
        return Err(failed("its files changed since Edit opened them"));
    }
    if !units::same_name(&was.name, &task.name) {
        check_name(conn, &task.name, timer).await?;
    }
    let left = folders
        .runtime()
        .is_some_and(|r| units::held(r).iter().any(|t| t == timer));
    let timed = |t: &NewTask| (t.schedule, t.run_missed);
    let anew = left || (timed(task) != timed(was) && started(conn, timer).await?);
    let hold = match anew {
        true => Some(hold(folders, timer, task.schedule)?),
        false => None,
    };
    let startup = units::Schedule::AtStartup;
    if was.schedule == startup && task.schedule != startup {
        // Before the rewrite, while the loaded unit still names the stamps' folder.
        let service = format!("{}.service", timer.strip_suffix(".timer").unwrap_or(timer));
        forget_runs(conn, &service, false).await;
    }
    if let Err(e) = units::rewrite(dir, timer, task, units::notifier().as_deref()) {
        // The manager has not loaded this hold; one left before still has work to do.
        if let Some(hold) = hold.filter(|_| !left) {
            hold.done();
        }
        return Err(failed(&e.to_string()));
    }
    let loaded = match hold {
        Some(hold) => renew(conn, hold, timer).await,
        None => call(conn, "Reload", &()).await.map(drop),
    };
    Ok(loaded.map_or_else(|e| Edited::Unloaded(told(&e)), |()| Edited::Done))
}

/// Puts timer `timer` on hold for the files of `schedule`; a reload makes it so in the manager.
fn hold(
    folders: &units::Folders,
    timer: &str,
    schedule: units::Schedule,
) -> zbus::Result<units::Hold> {
    let runtime = folders.runtime().ok_or_else(no_folder)?;
    let hold = units::Hold::take(runtime, timer).map_err(|e| match e.kind() {
        std::io::ErrorKind::WouldBlock => failed(&tr!("edit-busy")),
        _ => failed(&e.to_string()),
    })?;
    hold.on(schedule).map_err(|e| failed(&e.to_string()))?;
    Ok(hold)
}

/// Has the manager take the files of timer `timer`, whose `hold` is on, and start the timer with
/// no memory of its earlier runs and starts. It forgets those only by unloading the unit, which
/// must be stopped and wanted by nothing, and by dropping its stamp file, which it does for the
/// files it has loaded: the old ones may have a stamp the new ones do not, and the other way
/// round. Whatever step this stops at, the hold's file stays for
/// [`free_held`] to do it again, or goes with the mask and the user's runtime folder.
async fn renew(conn: &Connection, hold: units::Hold, timer: &str) -> zbus::Result<()> {
    let io = |r: std::io::Result<()>| r.map_err(|e| failed(&e.to_string()));
    call(conn, "StopUnit", &(timer, "replace")).await?;
    settled(conn, timer, |unit| timer_state(unit) == "inactive").await?;
    forget_missed(conn, timer).await;
    io(hold.mask())?;
    call(conn, "Reload", &()).await?;
    settled(conn, timer, |unit| {
        prop::<u64>(unit, "InactiveExitTimestamp") == Some(0)
    })
    .await?;
    io(hold.unmask())?;
    call(conn, "Reload", &()).await?;
    forget_missed(conn, timer).await;
    call(conn, "StartUnit", &(timer, "replace")).await?;
    settled(conn, timer, |unit| model::is_on(&timer_state(unit))).await?;
    io(hold.off())?;
    call(conn, "Reload", &()).await?;
    hold.done();
    Ok(())
}

/// Waits until `done` holds for `timer`'s unit properties, for at most [`TURN`].
async fn settled(
    conn: &Connection,
    timer: &str,
    done: impl Fn(&Props) -> bool,
) -> zbus::Result<()> {
    let end = Instant::now() + TURN;
    while !done(&unit(conn, timer).await?) {
        if Instant::now() > end {
            return Err(failed(&tr!("edit-held")));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Finishes each edit that was cut short with its timer on hold, by the files as they are. An
/// edit under way in another window is left alone.
async fn free_held(conn: &Connection, folders: &units::Folders) {
    for timer in folders.runtime().map(units::held).unwrap_or_default() {
        let schedule = units::schedule(&folders.own, &timer);
        let freed = match hold(folders, &timer, schedule.unwrap_or(units::Schedule::Hourly)) {
            Ok(hold) => renew(conn, hold, &timer).await,
            Err(e) => Err(e),
        };
        if let Err(e) = freed {
            log::warn!("{timer} stays on hold: {}", told(&e));
        }
    }
}

async fn unit(conn: &Connection, name: &str) -> zbus::Result<Props> {
    get_all(conn, &load(conn, name).await?, UNIT).await
}

async fn started(conn: &Connection, timer: &str) -> zbus::Result<bool> {
    Ok(model::is_on(&timer_state(&unit(conn, timer).await?)))
}

/// Disables and stops timer `timer` and stops its service, removes their files and reloads,
/// when the pair is ours ([`units::ours`]) by the manager's current `FragmentPath`; anything else
/// is refused untouched. The service goes first, so a Delete that stops between the two can be done
/// again.
async fn delete(
    conn: &Connection,
    folders: Option<&units::Folders>,
    timer: &str,
) -> zbus::Result<()> {
    let folders = folders.ok_or_else(no_folder)?;
    let dir = &folders.own;
    check_ours(conn, dir, timer).await?;
    let service = format!("{}.service", timer.strip_suffix(".timer").unwrap_or(timer));
    call(conn, "DisableUnitFiles", &(&[timer][..], false)).await?;
    call(conn, "StopUnit", &(timer, "replace")).await?;
    call(conn, "StopUnit", &(&service, "replace")).await?;
    forget_runs(conn, &service, false).await;
    forget_missed(conn, timer).await;
    units::remove(dir, timer).map_err(|e| failed(&e.to_string()))?;
    if let Some(runs) = &folders.runs {
        crate::runs::forget(runs, &service);
    }
    call(conn, "Reload", &()).await?;
    // A failed service stays loaded, with no file, until its failure is reset.
    let _ = call(conn, "ResetFailedUnit", &(&service,)).await;
    Ok(())
}

/// Removes the stamps of at-startup task `service` ([`units::forget_runs`]) from the folder its
/// loaded unit's `ConditionPathExists` names, so this window and the stamping run agree on it.
/// With `idle`, a running service keeps them, as its run already stamped this boot.
async fn forget_runs(conn: &Connection, service: &str, idle: bool) {
    let Some(stem) = service
        .strip_suffix(".service")
        .filter(|s| units::is_our_stem(s))
    else {
        return;
    };
    let props = match load(conn, service).await {
        Ok(path) => get_all(conn, &path, UNIT).await.unwrap_or_default(),
        Err(_) => return,
    };
    let state = prop::<String>(&props, "ActiveState").unwrap_or_default();
    if idle
        && matches!(
            state.as_str(),
            "active" | "activating" | "deactivating" | "reloading"
        )
    {
        return;
    }
    let conditions = prop::<Vec<(String, bool, bool, String, i32)>>(&props, "Conditions");
    let dir = conditions
        .unwrap_or_default()
        .into_iter()
        .find_map(|(kind, _, negate, path, _)| {
            let dir =
                units::stamps_dir(&path, stem).filter(|_| negate && kind == "ConditionPathExists");
            dir.map(Path::to_path_buf)
        });
    if let Some(dir) = dir
        && let Err(e) = units::forget_runs(&dir, stem, None)
    {
        log::warn!("{stem} may skip its next run, as its stamps stay: {e}");
    }
}

/// Has the manager drop the stamp file of stopped timer `timer`, so its next start runs nothing at
/// once: a time that passed before the task was made or changed, or while it was disabled, is not
/// missed. The manager refuses a timer with no `Persistent=`, which has no stamp.
async fn forget_missed(conn: &Connection, timer: &str) {
    if let Err(e) = call(conn, "CleanUnit", &(timer, &["state"][..])).await {
        log::info!("{timer}: no stamp dropped: {}", told(&e));
    }
}

fn no_folder() -> zbus::Error {
    failed("the user manager lists no folder for your own unit files")
}

/// An error of this program's own, read as `why` by [`told`].
fn failed(why: &str) -> zbus::Error {
    zbus::Error::FDO(Box::new(zbus::fdo::Error::Failed(why.into())))
}

/// Asks `tx` for a read on every change the manager signals, connecting again after the bus or
/// the manager goes; ends once the window is gone.
fn follow_changes(tx: Sender<Cmd>, shown: Arc<Mutex<HashSet<String>>>) {
    let mut pause = Duration::ZERO;
    loop {
        let start = Instant::now();
        let gone = match reprisebus::session() {
            Ok(conn) => reprisebus::wait(changes(&conn, &tx, &shown)),
            Err(e) => {
                log::info!("no session bus: {e}");
                false
            }
        };
        if gone {
            return;
        }
        pause = reprisebus::reconnect_pause(pause, start.elapsed());
        std::thread::sleep(pause);
        if tx.send(Cmd::Refresh).is_err() {
            return;
        }
    }
}

fn rules() -> Vec<zbus::OwnedMatchRule> {
    let signal = || MatchRule::builder().msg_type(zbus::message::Type::Signal);
    let manager = |member| signal().path(PATH).interface(MANAGER).member(member);
    let built = [
        signal()
            .path_namespace(UNITS)
            .interface(PROPERTIES)
            .member("PropertiesChanged")
            .build(),
        manager("UnitFilesChanged").build(),
        manager("Reloading").build(),
    ];
    built
        .into_iter()
        .filter_map(|r| r.inspect_err(|e| log::warn!("no match rule: {e}")).ok())
        .map(Into::into)
        .collect()
}

/// Sends a [`Cmd::Refresh`] for each change [`relevant`] lets through until the manager leaves
/// or the stream ends; true once the receiver is gone.
async fn changes(conn: &Connection, tx: &Sender<Cmd>, shown: &Mutex<HashSet<String>>) -> bool {
    let mut signals = reprisebus::signals(conn, DEST, rules()).await;
    // The manager sends unit signals only while some client is subscribed.
    if let Err(e) = call(conn, "Subscribe", &()).await {
        log::info!("systemd Subscribe: {e}");
    }
    if tx.send(Cmd::Refresh).is_err() {
        return true;
    }
    while let Some(signal) = signals.next().await {
        let refresh = match &signal {
            Signal::OwnerChanged => return false,
            Signal::Message(m) => relevant(m, &lock(shown)),
        };
        if refresh && tx.send(Cmd::Refresh).is_err() {
            return true;
        }
    }
    false
}

/// Whether a signal changes what the window shows: any timer's properties, those of a unit a
/// shown timer runs, a unit file enabled or disabled, or the end of a reload.
fn relevant(m: &Message, shown: &HashSet<String>) -> bool {
    let hdr = m.header();
    let path = hdr.path().map(|p| p.as_str()).unwrap_or_default();
    match hdr.member().map(|m| m.as_str()) {
        Some("PropertiesChanged") => {
            let iface = m.body().deserialize::<(String, Props, Vec<String>)>();
            iface.is_ok_and(|(i, ..)| i == TIMER) || shown.contains(path)
        }
        Some("Reloading") => m.body().deserialize::<bool>().is_ok_and(|active| !active),
        Some("UnitFilesChanged") => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
