//! The systemd user manager on the session bus. [`watch`] starts two threads: one runs the window's
//! commands and reads the timers after each, the other asks for a read when the manager signals a
//! change. The window never waits on the bus.

use crate::model::{self, Task};
use crate::output::Source;
use crate::units::{self, NewTask};
use futures_util::StreamExt;
use repriseapp::Poster;
use reprisebus::mutex::lock;
pub use reprisebus::services::{DEST, PATH, call};
use reprisebus::services::{Listed, MANAGER, unit as path_of};
use reprisebus::units::ExecCommand;
use reprisebus::{Changed, On, PROPERTIES, Props, Signal, prop, props};
use reprisekit::{ioerr, tr};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use zbus::OwnedObjectPath;
use zbus::{Connection, Message};

pub const UNIT: &str = "org.freedesktop.systemd1.Unit";
const TIMER: &str = "org.freedesktop.systemd1.Timer";
const SERVICE: &str = "org.freedesktop.systemd1.Service";
const UNITS: &str = "/org/freedesktop/systemd1/unit";

/// How long a read waits after a change, so one read takes in the burst a start or stop sends.
const SETTLE: Duration = Duration::from_millis(150);

/// How long the manager has to stop and unload a timer.
const TURN: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    Refresh,
    /// The service, `backup.service`.
    Run(String),
    /// The service too.
    Stop(String),
    Output(Source),
    /// `taken` are the timers shown, whose names the new one keeps clear of.
    Create {
        task: NewTask,
        taken: Vec<String>,
    },
    /// The unit names stay. `was` is the task the files held when Edit opened them.
    Edit {
        timer: String,
        was: NewTask,
        task: NewTask,
    },
    /// The timer, `backup.timer`; its service goes with it.
    Delete(String),
    /// `file_state` is its `UnitFileState`: a static or transient timer is only started or stopped.
    Turn {
        timer: String,
        file_state: String,
        on: bool,
    },
    End,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Update {
    Tasks(Result<Vec<Task>, String>),
    Refused(Cmd, String),
    /// Edit wrote this timer's files, but the manager did not load them.
    Unloaded(String, String),
    Output(Source, Result<String, String>),
    /// The files hold this task of a Create or an Edit.
    Written(NewTask),
    /// New Task made this timer.
    Created(String),
    /// Disable stopped this timer, but a link outside the own folders starts it at the next log on.
    Returns(String),
}

pub struct Bus {
    pub cmds: Sender<Cmd>,
    pub updates: Receiver<Update>,
    pub worker: Option<JoinHandle<()>>,
}

impl Bus {
    /// Waits for the commands sent, so a window closed right after OK leaves no edit half done,
    /// and gives the updates that no window took.
    pub fn end(&mut self) -> Vec<Update> {
        let Some(worker) = self.worker.take() else {
            return Vec::new();
        };
        let _ = self.cmds.send(Cmd::End);
        let _ = worker.join();
        self.updates.try_iter().collect()
    }
}

pub fn watch(waker: repriseapp::Waker) -> Bus {
    let (cmds, rx) = channel();
    let (post, updates) = Poster::channel(waker);
    let shown = Arc::new(Mutex::new(HashSet::new()));
    let tx = cmds.clone();
    let paths = Arc::clone(&shown);
    let worker = spawn("reprise-schedtasks-bus", move || serve(rx, post, paths));
    spawn("reprise-schedtasks-changes", move || follow_changes(tx, shown));
    let _ = cmds.send(Cmd::Refresh);
    Bus { cmds, updates, worker }
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(f)
        .inspect_err(|e| log::warn!("could not start the {name} thread: {e}"))
        .ok()
}

fn serve(rx: Receiver<Cmd>, post: Poster<Update>, shown: Arc<Mutex<HashSet<String>>>) {
    let mut first_read = true;
    while let Ok(first) = rx.recv() {
        if first == Cmd::Refresh && !std::mem::take(&mut first_read) {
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
                for cmd in batch {
                    if matches!(cmd, Cmd::Create { .. } | Cmd::Edit { .. }) {
                        post.post(Update::Refused(cmd, told(&e)));
                    }
                }
                if end {
                    return;
                }
                continue;
            }
        };
        let folders = reprisebus::wait(unit_dir(&conn));
        let dir = folders.as_ref().map(|f| f.own.as_path());
        for cmd in batch.iter().filter(asked) {
            let done = match cmd {
                Cmd::Create { task, taken } => {
                    reprisebus::wait(create(&conn, folders.as_ref(), task, taken)).map(|timer| {
                        post.post(Update::Written(task.clone()));
                        post.post(Update::Created(timer));
                    })
                }
                Cmd::Edit { timer, was, task } => {
                    reprisebus::wait(edit(&conn, folders.as_ref(), timer, was, task)).map(|e| {
                        post.post(Update::Written(task.clone()));
                        if let Edited::Unloaded(why) = e {
                            log::warn!("{timer} is written and not loaded: {why}");
                            post.post(Update::Unloaded(timer.clone(), why));
                        }
                    })
                }
                Cmd::Delete(timer) => reprisebus::wait(delete(&conn, folders.as_ref(), timer)),
                Cmd::Turn { timer, file_state, on: false } => {
                    reprisebus::wait(disable(&conn, folders.as_ref(), timer, file_state)).map(
                        |returns| {
                            if returns {
                                post.post(Update::Returns(timer.clone()));
                            }
                        },
                    )
                }
                Cmd::Turn { timer, file_state, .. } => {
                    reprisebus::wait(turn_on(&conn, folders.as_ref(), timer, file_state))
                }
                Cmd::Run(service) => reprisebus::wait(run_now(&conn, service)),
                Cmd::Stop(service) => {
                    reprisebus::wait(call(&conn, "StopUnit", &(service, "replace"))).map(drop)
                }
                Cmd::Refresh | Cmd::Output(_) | Cmd::End => continue,
            };
            if let Err(e) = done {
                // Not the whole command: a task's arguments may hold a password.
                let what = match cmd {
                    Cmd::Run(unit) | Cmd::Stop(unit) | Cmd::Delete(unit) => unit,
                    Cmd::Edit { timer, .. } | Cmd::Turn { timer, .. } => timer,
                    _ => "a new task",
                };
                log::warn!("{what}: {e}");
                post.post(Update::Refused(cmd.clone(), told(&e)));
            }
        }
        if end {
            return;
        }
        match reprisebus::wait(read(&conn, clocks(), dir)) {
            Ok((mut tasks, paths)) => {
                *lock(&shown) = paths;
                if let Some(runs) = folders.as_ref().and_then(|f| f.runs.as_deref()) {
                    crate::runs::recall(runs, &mut tasks);
                }
                post.post(Update::Tasks(Ok(tasks)));
            }
            Err(e) => {
                log::info!("systemd user timers: {e}");
                post.post(Update::Tasks(Err(told(&e))));
            }
        }
    }
}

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

async fn load(conn: &Connection, name: &str) -> zbus::Result<OwnedObjectPath> {
    path_of(conn, "LoadUnit", name).await
}

/// From the manager's own search path, which can differ from this program's `$XDG_CONFIG_HOME`.
async fn unit_dir(conn: &Connection) -> Option<units::Folders> {
    let search: Vec<String> = reprisebus::property(conn, DEST, PATH, MANAGER, "UnitPath")
        .await
        .inspect_err(|e| log::info!("systemd UnitPath: {e}"))
        .ok()?;
    units::Folders::of(&search)
}

/// Loaded timers and those with a unit file, templates left out.
async fn timer_names(conn: &Connection) -> zbus::Result<BTreeSet<String>> {
    let (states, patterns): (&[&str], &[&str]) = (&[], &["*.timer"]);
    let loaded: Vec<Listed> =
        call(conn, "ListUnitsByPatterns", &(states, patterns)).await?.body().deserialize()?;
    let files: Vec<(String, String)> =
        call(conn, "ListUnitFilesByPatterns", &(states, patterns)).await?.body().deserialize()?;
    let mut names: BTreeSet<String> = loaded.into_iter().map(|u| u.0).collect();
    names.extend(
        files
            .into_iter()
            .filter_map(|(path, _)| Some(Path::new(&path).file_name()?.to_str()?.to_string())),
    );
    names.retain(|n| !n.contains("@."));
    Ok(names)
}

/// By name, with the object paths of the timers and their units. `now` is [`clocks`], `dir` the own
/// folder of [`unit_dir`]. A timer that does not read is left out.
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
    tasks.sort_by_cached_key(|t| (reprisekit::names::natural_key(t.name()), t.timer.clone()));
    Ok((tasks, paths))
}

/// None when its file is missing or masked.
async fn task(
    conn: &Connection,
    name: &str,
    now: (u64, u64),
    dir: Option<&Path>,
) -> zbus::Result<Option<(Task, OwnedObjectPath, OwnedObjectPath)>> {
    let text = |p: &Props, k: &str| prop::<String>(p, k).unwrap_or_default();
    let path = load(conn, name).await?;
    let unit = props(conn, DEST, path.as_str(), UNIT).await?;
    if text(&unit, "LoadState") != "loaded" {
        return Ok(None);
    }
    let timer = props(conn, DEST, path.as_str(), TIMER).await?;
    let service = text(&timer, "Unit");
    let service_path = load(conn, &service).await?;
    let started = props(conn, DEST, service_path.as_str(), UNIT).await?;
    let loaded = text(&started, "LoadState") == "loaded";
    let exec = match loaded {
        true => props(conn, DEST, service_path.as_str(), SERVICE).await.unwrap_or_default(),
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
        description: if loaded { text(&started, "Description") } else { String::new() },
        service_state: if loaded { text(&started, "ActiveState") } else { String::new() },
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
        command: command(&exec),
        once_per_boot: prop::<Vec<ExecCommand>>(&exec, "ExecStartPre")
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

/// "activating" while its start is queued: a task that makes up missed runs waits for the desktop.
fn timer_state(unit: &Props) -> String {
    let state = prop::<String>(unit, "ActiveState").unwrap_or_default();
    let queued = prop::<(u32, OwnedObjectPath)>(unit, "Job").is_some_and(|(id, _)| id != 0);
    match state.as_str() {
        "inactive" | "failed" if queued => "activating".into(),
        _ => state,
    }
}

/// An argument holding a space is quoted.
fn command(exec: &Props) -> String {
    let lines = prop::<Vec<ExecCommand>>(exec, "ExecStart").unwrap_or_default();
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

/// A service that is not running forgets its runs this boot ([`forget_runs`]), so it runs.
async fn run_now(conn: &Connection, service: &str) -> zbus::Result<()> {
    forget_runs(conn, service, true).await;
    call(conn, "StartUnit", &(service, "replace")).await.map(drop)
}

/// An at-log-on task waits for the next log on. A once-per-startup one runs after its delay,
/// unless it ran since startup.
async fn turn_on(
    conn: &Connection,
    folders: Option<&units::Folders>,
    timer: &str,
    file_state: &str,
) -> zbus::Result<()> {
    let task = folders.and_then(|f| units::read(&f.own, timer));
    let at_log_on = task.is_some_and(|t| t.schedule == units::Schedule::AtLogOn);
    enable(conn, timer, file_state, !at_log_on).await
}

/// Without `start` it starts with the next log on.
async fn enable(conn: &Connection, timer: &str, file_state: &str, start: bool) -> zbus::Result<()> {
    if matches!(file_state, "disabled" | "linked") {
        call(conn, "EnableUnitFiles", &(&[timer][..], false, false)).await?;
        call(conn, "Reload", &()).await?;
    }
    if !start {
        return Ok(());
    }
    if units::is_our_stem(timer.strip_suffix(".timer").unwrap_or_default()) {
        forget_missed(conn, timer).await;
    }
    call(conn, "StartUnit", &(timer, "replace")).await.map(drop)
}

/// True when the timer is stopped only until the next log on, as a link that the manager leaves
/// wants it: `systemctl --global enable`, a package's `.wants` folder, or a person's own.
async fn disable(
    conn: &Connection,
    folders: Option<&units::Folders>,
    timer: &str,
    file_state: &str,
) -> zbus::Result<bool> {
    let mut link_kept = Ok(());
    let returns = if file_state.starts_with("enabled") {
        // The manager takes away a file that is a link itself, as well as the link that enables it.
        let linked = folders.and_then(|f| Some((f.own.join(timer), units::linked(f, timer)?)));
        let runtime = file_state == "enabled-runtime";
        let done = call(conn, "DisableUnitFiles", &(&[timer][..], runtime)).await;
        if let Some((file, target)) = linked {
            link_kept = match std::os::unix::fs::symlink(&target, &file) {
                Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(failed(&tr!(
                    "disable-link-lost",
                    file = file.display().to_string(),
                    target = target.display().to_string(),
                    why = ioerr::why(&e)
                ))),
                _ => Ok(()),
            };
        }
        done?;
        call(conn, "Reload", &()).await?;
        let state = call(conn, "GetUnitFileState", &(timer,)).await;
        state.and_then(|state| Ok(state.body().deserialize::<String>()?.starts_with("enabled")))
    } else if file_state == "static" {
        let unit = unit(conn, timer).await;
        unit.map(|unit| prop::<Vec<String>>(&unit, "WantedBy").is_some_and(|w| !w.is_empty()))
    } else {
        Ok(false)
    };
    call(conn, "StopUnit", &(timer, "replace")).await?;
    link_kept?;
    returns
}

/// Writes, enables and starts `task`, and returns its timer. A step that fails after the files are
/// written takes them away again.
async fn create(
    conn: &Connection,
    folders: Option<&units::Folders>,
    task: &NewTask,
    taken: &[String],
) -> zbus::Result<String> {
    let folders = folders.ok_or_else(no_folder)?;
    let dir = &folders.own;
    check_name(conn, &task.name, "").await?;
    let timer =
        units::write(folders, task, taken, units::notifier().as_deref()).map_err(unwritten)?;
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
        // Started, a log-on task would run now.
        match task.schedule.catches_up() {
            true => call(conn, "StartUnit", &(&timer, "replace")).await.map(drop),
            false => Ok(()),
        }
    };
    let Err(e) = started.await else {
        return Ok(timer);
    };
    let _ = call(conn, "DisableUnitFiles", &(&units[..], false)).await;
    let removed = units::remove(dir, &timer);
    let _ = call(conn, "Reload", &()).await;
    match removed {
        Ok(()) => Err(e),
        Err(left) => Err(failed(&tr!(
            "create-left",
            why = told(&e),
            unit = timer,
            folder = dir.display().to_string(),
            left = ioerr::why(&left)
        ))),
    }
}

/// Another window or a hand-made unit may have taken it since the list the box checks was read.
async fn check_name(conn: &Connection, name: &str, own: &str) -> zbus::Result<()> {
    let (tasks, _) = read(conn, clocks(), None).await?;
    let mut others = tasks.iter().filter(|t| t.timer != own);
    match others.any(|t| units::same_name(t.name(), name)) {
        true => Err(failed(&tr!("new-name-taken"))),
        false => Ok(()),
    }
}

/// Fails unless the pair is ours ([`units::ours`]) by the manager's current `FragmentPath`.
async fn check_ours(conn: &Connection, dir: &Path, timer: &str) -> zbus::Result<()> {
    let not_ours = || failed(&tr!("not-ours"));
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

#[derive(Debug, PartialEq, Eq)]
enum Edited {
    Done,
    /// The manager did not take them; its message.
    Unloaded(String),
}

/// The manager starts a timer from its last run or start and runs at once what fell since, so a
/// task that is on is off while its schedule changes. An error leaves the files as they were.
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
        return Err(failed(&tr!("edit-changed")));
    }
    if !units::same_name(&was.name, &task.name) {
        check_name(conn, &task.name, timer).await?;
    }
    let timed = |t: &NewTask| (t.schedule, t.run_missed);
    // A log-on timer of an earlier build has its link in another folder.
    let earlier = |t: &Task| t.monotonic.iter().any(|(base, _)| base == "OnStartupUSec");
    let shown = self::task(conn, timer, clocks(), Some(dir)).await?;
    let anew = shown.is_some_and(|(t, ..)| t.on() && (timed(task) != timed(was) || earlier(&t)));
    if anew && let Err(e) = unload(conn, timer).await {
        return Err(put_back(conn, timer, was, e).await);
    }
    let startup = units::Schedule::AtStartup;
    let service = format!("{}.service", timer.strip_suffix(".timer").unwrap_or(timer));
    // Found before the rewrite, while the service still names their folder.
    let stamps = match was.schedule == startup && task.schedule != startup {
        true => stamps(conn, &service, false).await,
        false => None,
    };
    if anew {
        // No power cut may bring the link back beside one new file and one old.
        for wants in units::wants(dir) {
            let _ = std::fs::File::open(wants).and_then(|d| d.sync_all());
        }
    }
    if let Err(e) = units::rewrite(dir, timer, task, units::notifier().as_deref()) {
        return Err(match anew {
            true => put_back(conn, timer, was, unwritten(e)).await,
            false => unwritten(e),
        });
    }
    if let Some(dir) = stamps {
        drop_stamps(&dir, &service);
    }
    let loaded = match anew {
        true => enable(conn, timer, "disabled", task.schedule.catches_up()).await,
        false => call(conn, "Reload", &()).await.map(drop),
    };
    Ok(loaded.map_or_else(|e| Edited::Unloaded(told(&e)), |()| Edited::Done))
}

/// Turns `timer` off until the manager forgot its runs. The stamp file goes while the old file is
/// there, as the manager drops none for a timer without `Persistent=`.
async fn unload(conn: &Connection, timer: &str) -> zbus::Result<()> {
    disable(conn, None, timer, "enabled").await?;
    let end = Instant::now() + TURN;
    loop {
        let unit = unit(conn, timer).await?;
        if timer_state(&unit) == "inactive" && unloaded(&unit) {
            break;
        }
        if Instant::now() > end {
            return Err(failed(&tr!("edit-held")));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    forget_missed(conn, timer).await;
    Ok(())
}

/// The manager keeps no start of this timer, from which its next one would run what fell since.
fn unloaded(unit: &Props) -> bool {
    prop::<u64>(unit, "InactiveExitTimestamp") == Some(0)
}

/// Turns `timer` on again with the files of `was`, after `why` ended an edit that had turned it
/// off, and returns what to tell. One that the manager stopped and still holds stays off.
async fn put_back(conn: &Connection, timer: &str, was: &NewTask, why: zbus::Error) -> zbus::Error {
    let back = async {
        let unit = unit(conn, timer).await?;
        let safe = model::is_on(&timer_state(&unit)) || unloaded(&unit);
        if safe {
            enable(conn, timer, "disabled", was.schedule.catches_up()).await?;
        }
        Ok::<_, zbus::Error>(safe)
    };
    match back.await {
        Ok(true) => why,
        _ => failed(&tr!("edit-left-off", why = told(&why))),
    }
}

async fn unit(conn: &Connection, name: &str) -> zbus::Result<Props> {
    props(conn, DEST, load(conn, name).await?.as_str(), UNIT).await
}

/// Refuses a pair that is not ours ([`units::ours`]) by the manager's current `FragmentPath`. The
/// service goes first, so a Delete that stops between the two can be done again.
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
    match call(conn, "StopUnit", &(&service, "replace")).await {
        // The manager never loaded one whose file is damaged or gone.
        Err(e) if !reprisebus::units::unloaded(&e) => return Err(e),
        _ => {}
    }
    forget_runs(conn, &service, false).await;
    forget_missed(conn, timer).await;
    units::remove(dir, timer).map_err(unwritten)?;
    if let Some(runs) = &folders.runs {
        crate::runs::forget(runs, &service);
    }
    call(conn, "Reload", &()).await?;
    // A failed service stays loaded, with no file, until its failure is reset.
    let _ = call(conn, "ResetFailedUnit", &(&service,)).await;
    Ok(())
}

/// With `idle`, a running service keeps its stamps: its run counts this boot.
async fn forget_runs(conn: &Connection, service: &str, idle: bool) {
    if let Some(dir) = stamps(conn, service, idle).await {
        drop_stamps(&dir, service);
    }
}

/// The folder of the service's stamps, from the loaded unit's `ConditionPathExists`, so this window
/// and the stamping run agree on it. None for a service without, and with `idle` for a running one.
async fn stamps(conn: &Connection, service: &str, idle: bool) -> Option<PathBuf> {
    let stem = service.strip_suffix(".service").filter(|s| units::is_our_stem(s))?;
    let path = load(conn, service).await.ok()?;
    let props = props(conn, DEST, path.as_str(), UNIT).await.unwrap_or_default();
    let state = prop::<String>(&props, "ActiveState").unwrap_or_default();
    if idle && matches!(state.as_str(), "active" | "activating" | "deactivating" | "reloading") {
        return None;
    }
    let conditions = prop::<Vec<(String, bool, bool, String, i32)>>(&props, "Conditions");
    conditions.unwrap_or_default().into_iter().find_map(|(kind, _, negate, path, _)| {
        let dir =
            units::stamps_dir(&path, stem).filter(|_| negate && kind == "ConditionPathExists");
        dir.map(Path::to_path_buf)
    })
}

fn drop_stamps(dir: &Path, service: &str) {
    let stem = service.strip_suffix(".service").unwrap_or(service);
    if let Err(e) = units::forget_runs(dir, stem, None) {
        log::warn!("{stem} may skip its next run, as its stamps stay: {e}");
    }
}

/// Drops stopped timer `timer`'s stamp file, so its next start runs nothing at once: a time passed
/// before the task was made or changed, or while it was disabled, is not missed. The manager
/// refuses a timer with no `Persistent=`, which has no stamp.
async fn forget_missed(conn: &Connection, timer: &str) {
    if let Err(e) = call(conn, "CleanUnit", &(timer, &["state"][..])).await {
        log::info!("{timer}: no stamp dropped: {}", told(&e));
    }
}

fn no_folder() -> zbus::Error {
    failed(&tr!("no-unit-folder"))
}

fn unwritten(e: std::io::Error) -> zbus::Error {
    failed(&ioerr::why(&e))
}

fn failed(why: &str) -> zbus::Error {
    zbus::Error::FDO(Box::new(zbus::fdo::Error::Failed(why.into())))
}

fn follow_changes(tx: Sender<Cmd>, shown: Arc<Mutex<HashSet<String>>>) {
    reprisebus::keep_following(reprisebus::session, async |conn, _| {
        let rules = [
            On::under(UNITS, PROPERTIES, "PropertiesChanged"),
            On::signal(PATH, MANAGER, "UnitFilesChanged"),
            On::signal(PATH, MANAGER, "Reloading"),
        ];
        let mut signals = reprisebus::signals(conn, DEST, &rules).await;
        // The manager sends unit signals only while some client is subscribed.
        if let Err(e) = call(conn, "Subscribe", &()).await {
            log::info!("systemd Subscribe: {e}");
        }
        let _ = tx.send(Cmd::Refresh);
        while let Some(Signal::Message(m)) = signals.next().await {
            if relevant(&m, &lock(&shown)) {
                let _ = tx.send(Cmd::Refresh);
            }
        }
    });
}

fn relevant(m: &Message, shown: &HashSet<String>) -> bool {
    let hdr = m.header();
    let path = hdr.path().map(|p| p.as_str()).unwrap_or_default();
    match hdr.member().map(|m| m.as_str()) {
        Some("PropertiesChanged") => {
            Changed::of(m).is_some_and(|c| c.iface == TIMER) || shown.contains(path)
        }
        Some("Reloading") => m.body().deserialize::<bool>().is_ok_and(|active| !active),
        Some("UnitFilesChanged") => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
