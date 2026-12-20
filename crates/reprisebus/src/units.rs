//! The systemd user manager: the `ExecStart` binaries of every unit Reprise's session target
//! pulls in (the programs an autostart entry marked `X-systemd-skip` may be left to), and its
//! environment.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use zbus::Proxy;

/// Reprise's session target (data/systemd). It wants `graphical-session.target`, so units wanted
/// by that target run with the session; Reprise's own units are part of this one.
pub const SESSION_TARGET: &str = "reprise-session.target";

/// Where the walk starts. `graphical-session.target` is named as well for a nested run, which
/// does not start [`SESSION_TARGET`].
const ROOTS: [&str; 2] = [SESSION_TARGET, GRAPHICAL_SESSION];

/// The dependencies that start a unit along with the one naming them.
const PULLS: [&str; 4] = ["Wants", "Requires", "BindsTo", "Upholds"];

/// Every service requires it, and it is up before any session starts: its sockets and timers
/// are not the session's, and walking them would double the D-Bus round trips.
const BEFORE_SESSION: &str = "basic.target";

/// What the walk needs of one loaded unit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unit {
    pub pulls: Vec<String>,
    pub programs: Vec<PathBuf>,
    /// Its last start was skipped because a `Condition*` or `Assert*` failed: its programs did not run, the
    /// units it pulls were queued all the same.
    pub skipped: bool,
}

/// The programs of every unit `roots` pull in, transitively. `unit` describes a unit by name, or
/// gives `None` for one that is not loaded (missing or masked), which is skipped with what it pulls.
pub fn programs_from(
    roots: &[&str],
    mut unit: impl FnMut(&str) -> Option<Unit>,
) -> HashSet<PathBuf> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut todo: Vec<String> = roots.iter().map(|r| r.to_string()).collect();
    let mut programs = HashSet::new();
    while let Some(name) = todo.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let Some(u) = unit(&name) else { continue };
        if !u.skipped {
            programs.extend(u.programs);
        }
        todo.extend(u.pulls.into_iter().filter(|p| !seen.contains(p)));
    }
    programs
}

/// Unset the names `unset` and set the `KEY=VALUE` assignments `set` in the systemd user
/// manager's environment, in one call, so its values never show on a command line. Blocking.
pub fn set_user_environment(unset: &[String], set: &[String]) -> zbus::Result<()> {
    let conn = crate::session()?;
    crate::wait(conn.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "UnsetAndSetEnvironment",
        &(unset, set),
    ))?;
    Ok(())
}

/// The systemd user manager's environment as `KEY=VALUE` assignments, unescaped. Blocking.
pub fn user_environment() -> zbus::Result<Vec<String>> {
    let conn = crate::session()?;
    let env: zbus::OwnedVariant = crate::wait(conn.call_method(
        Some(DEST),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &("org.freedesktop.systemd1.Manager", "Environment"),
    ))?
    .body()
    .deserialize()?;
    Vec::<String>::try_from(env)
}

/// [`programs_from`] the session's roots over the user manager's bus API, each program
/// canonicalised. Empty when the manager does not answer, so every entry starts as it would
/// without systemd. A service with a start job still queued is waited for, up to [`SETTLE`] for
/// the whole walk, so its conditions have been checked.
pub fn session_programs() -> HashSet<PathBuf> {
    let conn = match crate::session() {
        Ok(c) => c,
        Err(e) => {
            log::warn!("systemd user units: {e}");
            return HashSet::new();
        }
    };
    let deadline = Instant::now() + SETTLE;
    programs_from(&ROOTS, |name| {
        if name == BEFORE_SESSION {
            return None;
        }
        load(&conn, name, deadline).unwrap_or_else(|e| {
            log::info!("systemd unit {name}: {e}");
            None
        })
    })
    .into_iter()
    .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
    .collect()
}

const DEST: &str = "org.freedesktop.systemd1";

/// Whether [`SESSION_TARGET`] is active with no stop job queued: false from the moment a session
/// starts ending. Blocking; false when the manager does not answer.
pub fn session_running() -> bool {
    let running = || -> zbus::Result<bool> {
        let conn = crate::session()?;
        let target = unit_interface(&conn, SESSION_TARGET, "Unit")?;
        if crate::wait(target.get_property::<String>("ActiveState"))? != "active" {
            return Ok(false);
        }
        let (job, path) = crate::wait(target.get_property::<(u32, zbus::OwnedObjectPath)>("Job"))?;
        if job == 0 {
            return Ok(true);
        }
        let job = crate::wait(Proxy::new(
            &conn,
            DEST,
            path,
            "org.freedesktop.systemd1.Job",
        ))?;
        Ok(crate::wait(job.get_property::<String>("JobType"))? != "stop")
    };
    running().unwrap_or_else(|e| {
        log::info!("{SESSION_TARGET}: {e}");
        false
    })
}

const GRAPHICAL_SESSION: &str = "graphical-session.target";

/// Binds `graphical-session.target` (data/systemd), which refuses a manual start, so starting it
/// brings that target back.
pub const GRAPHICAL_TARGET: &str = "reprise-graphical.target";

/// A target that falls again this soon after [`GRAPHICAL_TARGET`] brought it back is left down
/// until a job ends later, so a desktop that keeps stopping it is not fought in a loop.
const AGAIN_AFTER: Duration = Duration::from_secs(30);

/// `graphical-session.target`'s state when a job of the user manager ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Graphical {
    Up,
    /// A job is queued on it, or it is between states.
    Moving,
    Down,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Leave,
    Start,
    TooSoon,
}

/// What `StartUnit` answered.
#[derive(Debug, PartialEq, Eq)]
enum Started {
    Queued,
    /// A job the other desktop still has queued conflicts with the start (job mode `fail`): tried
    /// again after the next job ends.
    Busy,
    /// Refused for good (the target masked, the unit missing): counts as a start for
    /// [`AGAIN_AFTER`], so it is not retried after every job.
    Refused,
}

/// systemd's answer to a start in job mode `fail` that would reverse a queued job.
const TRANSACTION_IS_DESTRUCTIVE: &str = "org.freedesktop.systemd1.TransactionIsDestructive";

/// Brings `graphical-session.target` back after another desktop of the same user stopped it while
/// this session runs. Each look comes after a job ended, so a stop the other desktop still has
/// queued is waited out.
#[derive(Default)]
struct Restore {
    last_start: Option<Instant>,
    /// [`Step::TooSoon`] was logged since the last start.
    told: bool,
}

impl Restore {
    fn step(&self, graphical: Graphical, session_running: bool, now: Instant) -> Step {
        if graphical != Graphical::Down || !session_running {
            return Step::Leave;
        }
        match self.last_start {
            Some(at) if now.duration_since(at) < AGAIN_AFTER => Step::TooSoon,
            _ => Step::Start,
        }
    }

    /// Take [`Restore::step`]: for a start, `publish` the session's variables again (the other
    /// desktop may have overwritten them in the user manager), then `start` [`GRAPHICAL_TARGET`].
    /// `publish` answers false when this session does not own the user manager's setup now, and
    /// then nothing starts.
    fn look(
        &mut self,
        graphical: Graphical,
        session_running: bool,
        now: Instant,
        publish: &mut dyn FnMut() -> bool,
        start: impl FnOnce() -> Started,
    ) {
        match self.step(graphical, session_running, now) {
            Step::Leave => {}
            Step::TooSoon if !self.told => {
                log::info!("{GRAPHICAL_SESSION} stopped again; left down");
                self.told = true;
            }
            Step::TooSoon => {}
            Step::Start => {
                if !publish() {
                    return;
                }
                if start() != Started::Busy {
                    self.last_start = Some(now);
                    self.told = false;
                }
            }
        }
    }
}

/// Follow the user manager's jobs on a thread of its own for the rest of the process, starting
/// [`GRAPHICAL_TARGET`] when [`Restore`] says so, after `publish` put the session's variables
/// back in the user manager and answered that this session owns its setup. For a session that
/// started [`SESSION_TARGET`]; a second call does nothing.
pub fn keep_graphical_session(mut publish: impl FnMut() -> bool + Send + 'static) {
    static FOLLOWING: AtomicBool = AtomicBool::new(false);
    if FOLLOWING.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("graphical-session".into())
        .spawn(move || {
            let mut back = Restore::default();
            let mut pause = Duration::ZERO;
            loop {
                let began = Instant::now();
                if let Err(e) = follow_jobs(&mut back, &mut publish) {
                    log::info!("{GRAPHICAL_SESSION} watch: {e}");
                }
                pause = crate::reconnect_pause(pause, began.elapsed());
                std::thread::sleep(pause);
            }
        });
    if let Err(e) = spawned {
        log::warn!("{GRAPHICAL_SESSION} watch: {e}");
    }
}

/// Look at `graphical-session.target` after each job the user manager ends, until the
/// connection closes.
fn follow_jobs(back: &mut Restore, publish: &mut dyn FnMut() -> bool) -> zbus::Result<()> {
    let manager_of = |conn| {
        crate::wait(Proxy::new(
            conn,
            DEST,
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
        ))
    };
    // The signals on a connection of their own: a full signal queue stalls its reader, and with
    // it every reply on that connection.
    let signals =
        crate::connect(zbus::connection::Builder::session().method_timeout(crate::METHOD_TIMEOUT))?;
    let signals = manager_of(&signals)?;
    let jobs = crate::wait(signals.receive_signal("JobRemoved"))?;
    let conn = crate::session()?;
    let manager = manager_of(&conn)?;
    match crate::wait(signals.call_method("Subscribe", &())) {
        Err(e) if crate::error::name(&e).is_some_and(|n| n == ALREADY_SUBSCRIBED) => {}
        r => drop(r?),
    }
    let start = || match crate::wait(manager.call_method("StartUnit", &(GRAPHICAL_TARGET, "fail")))
    {
        Ok(_) => {
            log::info!(
                "{GRAPHICAL_SESSION} stopped while the session runs; starting {GRAPHICAL_TARGET}"
            );
            Started::Queued
        }
        Err(e) if crate::error::name(&e).is_some_and(|n| n == TRANSACTION_IS_DESTRUCTIVE) => {
            log::debug!("{GRAPHICAL_TARGET}: {e}");
            Started::Busy
        }
        Err(e) => {
            log::info!("{GRAPHICAL_TARGET}: {e}");
            Started::Refused
        }
    };
    for _ in crate::blocking_iter(jobs) {
        let graphical = match graphical(&conn) {
            Ok(g) => g,
            Err(e) => {
                log::info!("{GRAPHICAL_SESSION}: {e}");
                continue;
            }
        };
        if graphical != Graphical::Down {
            continue;
        }
        back.look(graphical, session_running(), Instant::now(), publish, start);
    }
    Ok(())
}

/// systemd's error for a second `Subscribe()` from one connection.
const ALREADY_SUBSCRIBED: &str = "org.freedesktop.systemd1.AlreadySubscribed";

/// An inactive unit nothing loaded names is unloaded, and `GetUnit` answers this.
const NO_SUCH_UNIT: &str = "org.freedesktop.systemd1.NoSuchUnit";

fn graphical(conn: &zbus::Connection) -> zbus::Result<Graphical> {
    let unit = match unit_interface(conn, GRAPHICAL_SESSION, "Unit") {
        Err(e) if crate::error::name(&e).is_some_and(|n| n == NO_SUCH_UNIT) => {
            return Ok(Graphical::Down);
        }
        r => r?,
    };
    let state = crate::wait(unit.get_property::<String>("ActiveState"))?;
    let (job, _) = crate::wait(unit.get_property::<(u32, zbus::OwnedObjectPath)>("Job"))?;
    Ok(match state.as_str() {
        _ if job != 0 => Graphical::Moving,
        "active" | "reloading" => Graphical::Up,
        "inactive" | "failed" => Graphical::Down,
        _ => Graphical::Moving,
    })
}

/// The `org.freedesktop.systemd1.<iface>` interface of `name`, uncached; an error when the
/// manager has not loaded it. Blocking.
pub(crate) fn unit_interface(
    conn: &zbus::Connection,
    name: &str,
    iface: &str,
) -> zbus::Result<Proxy<'static>> {
    let path: zbus::OwnedObjectPath = crate::wait(conn.call_method(
        Some(DEST),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "GetUnit",
        &(name,),
    ))?
    .body()
    .deserialize()?;
    crate::wait(
        zbus::proxy::Builder::new(conn)
            .destination(DEST)
            .path(path)
            .interface(format!("org.freedesktop.systemd1.{iface}"))
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build(),
    )
}

/// How long one walk waits in all for start jobs queued at login.
const SETTLE: Duration = Duration::from_secs(3);

/// `ExecStart`'s D-Bus signature `a(sasbttttuii)`: the binary's path comes first.
type ExecCommand = (String, Vec<String>, bool, u64, u64, u64, u64, u32, i32, i32);

fn load(conn: &zbus::Connection, name: &str, deadline: Instant) -> zbus::Result<Option<Unit>> {
    let path: zbus::OwnedObjectPath = crate::wait(conn.call_method(
        Some(DEST),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "LoadUnit",
        &(name,),
    ))?
    .body()
    .deserialize()?;
    // Uncached: `Job` and the condition result are polled while the start job runs.
    let unit: Proxy = crate::wait(
        zbus::proxy::Builder::new(conn)
            .destination(DEST)
            .path(&path)
            .interface("org.freedesktop.systemd1.Unit")
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build(),
    )?;
    if crate::wait(unit.get_property::<String>("LoadState"))? != "loaded" {
        return Ok(None);
    }
    let mut pulls = Vec::new();
    for p in PULLS {
        pulls.extend(crate::wait(unit.get_property::<Vec<String>>(p))?);
    }
    if !name.ends_with(".service") {
        return Ok(Some(Unit {
            pulls,
            ..Unit::default()
        }));
    }
    let service = crate::wait(Proxy::new(
        conn,
        DEST,
        &path,
        "org.freedesktop.systemd1.Service",
    ))?;
    let programs = crate::wait(service.get_property::<Vec<ExecCommand>>("ExecStart"))?
        .into_iter()
        .map(|c| PathBuf::from(c.0))
        .collect();
    while Instant::now() < deadline
        && crate::wait(unit.get_property::<(u32, zbus::OwnedObjectPath)>("Job"))?.0 != 0
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    let checked = |kind: &str| -> zbus::Result<(u64, bool)> {
        Ok((
            crate::wait(unit.get_property::<u64>(&format!("{kind}TimestampMonotonic")))?,
            crate::wait(unit.get_property::<bool>(&format!("{kind}Result")))?,
        ))
    };
    Ok(Some(Unit {
        pulls,
        programs,
        skipped: skipped(checked("Condition")?, checked("Assert")?),
    }))
}

/// Whether a failed check kept the unit's programs from running, from each check's
/// (`*TimestampMonotonic`, `*Result`): a timestamp of 0 was never checked, so the unit is about to run.
fn skipped(condition: (u64, bool), assert: (u64, bool)) -> bool {
    [condition, assert].iter().any(|&(at, ok)| at != 0 && !ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn programs_from_follows_pulls_and_skips_unloaded_units() {
        let units: HashMap<&str, Unit> = HashMap::from([
            (
                "s.target",
                Unit {
                    pulls: vec![
                        "g.target".into(),
                        "pre.target".into(),
                        "masked.service".into(),
                    ],
                    programs: vec![],
                    skipped: false,
                },
            ),
            (
                "g.target",
                Unit {
                    pulls: vec!["agent.service".into(), "s.target".into()],
                    programs: vec![],
                    skipped: false,
                },
            ),
            (
                "pre.target",
                Unit {
                    pulls: vec!["dirs.service".into()],
                    programs: vec![],
                    skipped: false,
                },
            ),
            (
                "agent.service",
                Unit {
                    pulls: vec![],
                    programs: vec!["/usr/bin/agent".into()],
                    skipped: false,
                },
            ),
            (
                "dirs.service",
                Unit {
                    pulls: vec![],
                    programs: vec!["/usr/bin/dirs-update".into()],
                    skipped: false,
                },
            ),
            (
                "other.service",
                Unit {
                    pulls: vec![],
                    programs: vec!["/usr/bin/other".into()],
                    skipped: false,
                },
            ),
        ]);
        let mut asked = Vec::new();
        let got = programs_from(&["s.target"], |n| {
            asked.push(n.to_string());
            units.get(n).cloned()
        });
        let want: HashSet<PathBuf> = ["/usr/bin/agent", "/usr/bin/dirs-update"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(got, want, "a unit nothing pulls in is not the session's");
        assert_eq!(
            asked.len(),
            6,
            "each unit is asked once despite the cycle: {asked:?}"
        );
    }

    #[test]
    fn a_failed_condition_or_assert_skips_the_unit_once_checked() {
        assert!(!skipped((0, false), (0, false)), "not checked yet");
        assert!(!skipped((5, true), (5, true)));
        assert!(skipped((5, false), (0, false)));
        assert!(skipped((5, true), (6, false)), "a failed assert");
        assert!(
            !skipped((5, true), (0, false)),
            "the assert not checked yet"
        );
    }

    #[test]
    fn a_unit_skipped_by_a_failed_condition_runs_no_program_but_still_pulls() {
        let units: HashMap<&str, Unit> = HashMap::from([
            (
                "s.target",
                Unit {
                    pulls: vec!["gated.service".into()],
                    ..Unit::default()
                },
            ),
            (
                "gated.service",
                Unit {
                    pulls: vec!["helper.service".into()],
                    programs: vec!["/usr/bin/gated".into()],
                    skipped: true,
                },
            ),
            (
                "helper.service",
                Unit {
                    programs: vec!["/usr/bin/helper".into()],
                    ..Unit::default()
                },
            ),
        ]);
        let got = programs_from(&["s.target"], |n| units.get(n).cloned());
        assert_eq!(got, HashSet::from([PathBuf::from("/usr/bin/helper")]));
    }

    fn unit_lines(path: &str) -> Vec<String> {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/");
        let text = std::fs::read_to_string(format!("{dir}{path}")).unwrap();
        text.lines().map(|l| l.trim().to_string()).collect()
    }

    #[test]
    fn another_desktop_stopping_graphical_session_target_leaves_reprises_units_running() {
        let target = unit_lines("systemd/reprise-session.target");
        assert!(target.contains(&"Wants=graphical-session.target".into()));
        let binds = |l: &String| {
            ["BindsTo=", "Requires=", "PartOf=", "Requisite="]
                .iter()
                .any(|k| l.starts_with(k) && l.contains("graphical-session.target"))
        };
        assert!(!target.iter().any(binds), "{target:?}");
        for unit in [
            "portal/reprise-portal.service",
            "systemd/reprise-file-manager.service",
            "systemd/app-org.reprise.RemoteDesktop.service",
        ] {
            let lines = unit_lines(unit);
            assert!(
                lines.contains(&format!("PartOf={SESSION_TARGET}")),
                "{unit} stops with {SESSION_TARGET}"
            );
            assert!(!lines.iter().any(binds), "{unit}: {lines:?}");
        }
    }

    #[test]
    fn graphical_target_brings_graphical_session_back_and_ends_with_the_session() {
        let lines = unit_lines(&format!("systemd/{GRAPHICAL_TARGET}"));
        for want in [
            format!("BindsTo={GRAPHICAL_SESSION}"),
            format!("PartOf={SESSION_TARGET}"),
            format!("Requisite={SESSION_TARGET}"),
            format!("After={SESSION_TARGET}"),
        ] {
            assert!(lines.contains(&want), "{want}: {lines:?}");
        }
        assert!(!lines.iter().any(|l| l.starts_with("RefuseManualStart")));
    }

    /// Runs [`Restore::look`] on a down target while the session runs at `at`, with `answer` as
    /// `StartUnit`'s; returns the calls in order.
    fn look_at(back: &mut Restore, at: Instant, answer: Started) -> Vec<&'static str> {
        let calls = std::cell::RefCell::new(Vec::new());
        back.look(
            Graphical::Down,
            true,
            at,
            &mut || {
                calls.borrow_mut().push("publish");
                true
            },
            || {
                calls.borrow_mut().push("start");
                answer
            },
        );
        calls.into_inner()
    }

    #[test]
    fn graphical_session_stopped_while_the_session_runs_is_started_once() {
        let t0 = Instant::now();
        let mut back = Restore::default();
        assert_eq!(
            look_at(&mut back, t0, Started::Queued),
            ["publish", "start"],
            "the variables are back before the units start"
        );
        assert!(
            look_at(&mut back, t0 + Duration::from_secs(1), Started::Queued).is_empty(),
            "stopped again right after the start"
        );
        assert_eq!(
            look_at(&mut back, t0 + AGAIN_AFTER, Started::Queued),
            ["publish", "start"],
            "a later logout of the other desktop"
        );
    }

    #[test]
    fn a_session_that_does_not_own_the_user_manager_neither_publishes_nor_starts() {
        let t0 = Instant::now();
        let mut back = Restore::default();
        let mut started = false;
        back.look(Graphical::Down, true, t0, &mut || false, || {
            started = true;
            Started::Queued
        });
        assert!(!started);
        assert_eq!(back.last_start, None, "the owner's start is not held up");
        assert_eq!(
            look_at(&mut back, t0, Started::Queued),
            ["publish", "start"]
        );
    }

    #[test]
    fn a_refused_start_waits_like_a_start_and_a_busy_one_is_retried() {
        let t0 = Instant::now();
        let mut back = Restore::default();
        assert_eq!(look_at(&mut back, t0, Started::Busy).len(), 2);
        assert_eq!(
            look_at(&mut back, t0, Started::Refused).len(),
            2,
            "a stop still queued: tried again after the next job"
        );
        assert!(
            look_at(&mut back, t0 + Duration::from_secs(1), Started::Refused).is_empty(),
            "a masked target is not retried after every job"
        );
    }

    #[test]
    fn graphical_session_is_left_while_up_moving_or_the_session_ends() {
        let back = Restore::default();
        let now = Instant::now();
        assert_eq!(back.step(Graphical::Up, true, now), Step::Leave);
        assert_eq!(
            back.step(Graphical::Moving, true, now),
            Step::Leave,
            "a job still queued on it"
        );
        assert_eq!(
            back.step(Graphical::Down, false, now),
            Step::Leave,
            "this session is ending"
        );
    }
}
