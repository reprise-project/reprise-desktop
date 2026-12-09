//! XDG autostart at login: `reprisefs::autostart::scan` finds the entries; this
//! spawns the ones that apply to this desktop.
//!
//! A helper (`reprisefs::autostart::HELPERS`) it started that ends unasked (killed, crashed or
//! failed) is started again from its entry [`RESTART_DELAY`] later, so End Now in Task Manager
//! costs no tray icon or password prompt for the rest of the session. The helper is the
//! compositor's own child (`systemd-run --scope` execs it in place), so its reap is its scope's
//! end. A helper that exits with status 0 quit on its own (its Exit item) and stays gone, as does
//! one whose restart falls in the session's end. One that ends more than [`RESTARTS`] times
//! within [`RESTART_WINDOW`] stays gone with one log line. A restart reads the entries again, so
//! an entry removed or hidden since login stays gone. The crash restart re-execs in place, so a
//! helper that outlived the crash is still a child: one still alive after the grace, in an app
//! scope of its entry and running its command, is watched unless its entry was started again.

use crate::compositor::State;
use crate::spawn::Ended;
use reprisefs::autostart::Entry;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::time::{Duration, Instant};

/// Autostart entries for what Reprise does itself: geoclue's demo agent
/// would take the agent's place from the compositor (`location`), and
/// nm-applet's secret agent would take reprise-netagent's.
const REPLACED: [&str; 2] = ["geoclue-demo-agent", "nm-applet"];

/// How long after a crash a program whose scope still runs gets to finish exiting before its scope
/// is listed again.
const DYING_GRACE: Duration = Duration::from_secs(3);

/// The entries that should actually be launched on `desktops`: not hidden,
/// not fenced off by `OnlyShowIn` / `NotShowIn`, not one Reprise replaces,
/// with a `TryExec` that `on_path` finds (an entry without one always
/// passes), and not one a unit of the session starts (`by_unit`).
pub fn runnable(
    entries: Vec<Entry>,
    desktops: &[String],
    on_path: impl Fn(&str) -> bool,
    by_unit: impl Fn(&Entry) -> bool,
) -> Vec<Entry> {
    entries
        .into_iter()
        .filter(|e| e.runs_on(desktops))
        .filter(|e| !REPLACED.contains(&e.id.as_str()))
        .filter(|e| e.try_exec.as_deref().map(&on_path).unwrap_or(true))
        .filter(|e| !by_unit(e))
        .collect()
}

fn on_path(program: &str) -> bool {
    reprisefs::autostart::find_program(program).is_some()
}

/// Spawn every applicable autostart entry, then restore the last session. Called once at startup,
/// after `WAYLAND_DISPLAY` is exported, so a child inherits the socket. After a crash, an entry
/// whose app scope still has a process a moment later is left running instead of started twice.
/// The scan, the walk of the user manager's session units and the spawns run on a job thread so
/// the first frames don't wait on them; the restore follows on the loop. The walk waits for
/// `session_begun`, so the session target's start jobs are queued and their conditions get
/// checked before it reads them.
pub fn start(state: &mut State, session_begun: std::thread::JoinHandle<()>, after_crash: bool) {
    let desktops = reprisefs::autostart::desktop_names(Some(&state.env.desktop));
    let terminal = state.config.terminal.clone();
    let mut env = state.env.clone();
    state.helpers.starting = Some(Vec::new());
    state.spawn_job(move || {
        let _ = session_begun.join();
        let run = find(&desktops);
        crate::proxywatch::read_owed(&mut env);
        let session = reprisefs::scope::launch_session();
        let session = session.as_deref();
        let mut started = Vec::new();
        let children = launch_left(
            &run,
            after_crash,
            session,
            running_scopes,
            children,
            DYING_GRACE,
            |e| started.extend(launch(e, &terminal, &env).map(|pid| (pid, e.clone()))),
        );
        let kept = surviving(&run, &children, &started, &terminal);
        started.extend(kept);
        Box::new(move |state: &mut State| {
            let early = state.helpers.started(started);
            helpers_ended(state, &early);
            crate::session::restore(state, &run)
        })
    });
}

/// How many times a helper is started again within [`RESTART_WINDOW`] before it is left gone.
const RESTARTS: usize = 3;
const RESTART_WINDOW: Duration = Duration::from_secs(60);
/// How long after its end a helper starts again: an end that comes with the session's (a
/// shutdown from outside reaps the helpers before the compositor reads its SIGTERM) is seen by
/// then, and a killed applet's bus name is free again.
const RESTART_DELAY: Duration = Duration::from_secs(1);
/// The most ends kept while the login's start job runs.
const EARLY_ENDS: usize = 64;

/// The helpers autostart started, to start again when one ends unasked.
#[derive(Debug)]
pub struct Helpers {
    /// The running ones by pid.
    running: Vec<(u32, Entry)>,
    /// When each was started again, within the last [`RESTART_WINDOW`].
    restarts: HashMap<String, Vec<Instant>>,
    /// While the login's start job runs: the ends of children not watched yet, which may be
    /// helpers it started.
    starting: Option<Vec<Ended>>,
    /// Reads the entries again for a restart, on a job thread ([`find`]).
    reread: fn(&[String]) -> Vec<Entry>,
}

impl Default for Helpers {
    fn default() -> Helpers {
        Helpers {
            running: Vec::new(),
            restarts: HashMap::new(),
            starting: None,
            reread: find,
        }
    }
}

impl Helpers {
    /// Watch `pid`, started from `e`, when `e` is one of Reprise's helpers.
    pub fn watch(&mut self, pid: u32, e: Entry) {
        if reprisefs::autostart::HELPERS.contains(&e.id.as_str()) {
            self.running.push((pid, e));
        }
    }

    /// Watch what the start job `started`; the ends that came before, to go through again.
    fn started(&mut self, started: Vec<(u32, Entry)>) -> Vec<Ended> {
        for (pid, e) in started {
            self.watch(pid, e);
        }
        self.starting.take().unwrap_or_default()
    }

    /// The entry to start again for `ended`, when it is a watched helper that ended unasked
    /// within the restart limit at `now`.
    fn ended(&mut self, ended: Ended, now: Instant) -> Option<Entry> {
        let Some(at) = self.running.iter().position(|(pid, _)| *pid == ended.pid) else {
            if let Some(early) = &mut self.starting
                && early.len() < EARLY_ENDS
            {
                early.push(ended);
            }
            return None;
        };
        let (_, e) = self.running.swap_remove(at);
        if ended.clean {
            log::info!("autostart: {} quit", e.id);
            return None;
        }
        let times = self.restarts.entry(e.id.clone()).or_default();
        times.retain(|t| now.duration_since(*t) < RESTART_WINDOW);
        if times.len() >= RESTARTS {
            log::warn!(
                "autostart: {} ended {} times within {RESTART_WINDOW:?}; not starting it again",
                e.id,
                RESTARTS + 1
            );
            return None;
        }
        times.push(now);
        Some(e)
    }
}

/// Start again, [`RESTART_DELAY`] later, each watched helper among `ended` that ended unasked
/// ([`Helpers`]).
pub fn helpers_ended(state: &mut State, ended: &[Ended]) {
    for &end in ended {
        let Some(e) = state.helpers.ended(end, Instant::now()) else {
            continue;
        };
        if session_ending() {
            continue;
        }
        log::info!("autostart: {} ended unasked; starting it again", e.id);
        let mut e = Some(e);
        let timer = Timer::from_duration(RESTART_DELAY);
        let armed = state.handle.insert_source(timer, move |_, _, state| {
            if let Some(e) = e.take() {
                restart(state, e);
            }
            TimeoutAction::Drop
        });
        if let Err(err) = armed {
            log::warn!("autostart: no restart timer: {}", err.error);
        }
    }
}

/// Read the entries again on a job thread (the scan may wait on the home folder and the user
/// manager), then start the one with `e`'s id on the loop; none left there leaves it gone.
fn restart(state: &mut State, e: Entry) {
    let desktops = reprisefs::autostart::desktop_names(Some(&state.env.desktop));
    let reread = state.helpers.reread;
    state.spawn_job(move || {
        let fresh = reread(&desktops).into_iter().find(|f| f.id == e.id);
        Box::new(move |state: &mut State| {
            let Some(e) = fresh else {
                log::info!("autostart: {} no longer starts here; it stays gone", e.id);
                return;
            };
            if session_ending() {
                log::info!("autostart: {} stays gone, the session ends", e.id);
                return;
            }
            if let Some(pid) = launch(&e, &state.config.terminal, &state.env) {
                state.helpers.watch(pid, e);
            }
        })
    });
}

/// Log Off, Turn Off or Restart went past the point of no return, or a SIGTERM or SIGINT waits.
fn session_ending() -> bool {
    crate::crash::is_ending() || crate::spawn::end_signal_pending()
}

/// The entries to launch on `desktops`. Blocks on the user manager.
fn find(desktops: &[String]) -> Vec<Entry> {
    let found = reprisefs::autostart::scan(
        &reprisexdg::config_dirs(),
        &reprisexdg::config_home().unwrap_or_default(),
    );
    let units = reprisebus::units::session_programs();
    runnable(found, desktops, on_path, |e| {
        let left =
            reprisefs::autostart::left_to_systemd(e, &units, reprisefs::autostart::find_program);
        if left {
            log::info!("autostart: {} is left to its systemd unit", e.id);
        }
        left
    })
}

/// The entries of `run` with no app scope among `running` units that logind session `session`
/// launched: another session's copy does not stand in for this session's.
fn to_launch<'a>(run: &'a [Entry], running: &[String], session: Option<&str>) -> Vec<&'a Entry> {
    let own =
        |u: &str| session.is_none_or(|s| reprisefs::scope::launch_session_of_scope(u) == Some(s));
    run.iter()
        .filter(|e| {
            let app = reprisefs::apps::AppId::new(&e.id);
            let left = running.iter().any(|u| {
                own(u)
                    && app
                        .as_ref()
                        .is_some_and(|a| reprisefs::scope::is_app_scope(u, a))
            });
            if left {
                log::info!("autostart: {} still runs from before the crash", e.id);
            }
            !left
        })
        .collect()
}

/// A child of this process: its pid, the unit its cgroup ends in and its command line.
#[derive(Debug)]
struct Child {
    pid: u32,
    unit: String,
    argv: Vec<OsString>,
}

/// The entries of `run` that `launched` did not start again, each with the child in an app scope
/// of its id that runs its command: helpers started before a crash, which the re-exec kept as
/// children. A window of the same id (Sounds, Network Connections) runs another command. A zombie
/// has no command left; one in the scope stands in when no child runs the command, so its
/// pending end restarts the helper.
fn surviving(
    run: &[Entry],
    children: &[Child],
    launched: &[(u32, Entry)],
    terminal: &str,
) -> Vec<(u32, Entry)> {
    run.iter()
        .filter(|e| !launched.iter().any(|(_, l)| l.id == e.id))
        .filter_map(|e| {
            let app = reprisefs::apps::AppId::new(&e.id)?;
            let exec = e.argv(terminal).ok()?;
            let in_scope = |c: &&Child| reprisefs::scope::is_app_scope(&c.unit, &app);
            let child = (children.iter().filter(in_scope))
                .find(|c| same_command(&c.argv, &exec))
                .or_else(|| children.iter().filter(in_scope).find(|c| c.argv.is_empty()))?;
            Some((child.pid, e.clone()))
        })
        .collect()
}

/// Whether `running`, a process's command line, runs `exec`: the same program name and arguments.
fn same_command(running: &[OsString], exec: &[OsString]) -> bool {
    let name = |a: &OsString| std::path::Path::new(a).file_name().map(OsString::from);
    match (running.split_first(), exec.split_first()) {
        (Some((r, rargs)), Some((e, eargs))) => name(r) == name(e) && rargs == eargs,
        _ => false,
    }
}

/// This process's children, zombies (no command line) included.
fn children() -> Vec<Child> {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    let mut pids: Vec<u32> = Vec::new();
    for task in tasks.flatten() {
        let path = task.path().join("children");
        match std::fs::read_to_string(&path) {
            Ok(c) => pids.extend(c.split_whitespace().filter_map(|p| p.parse::<u32>().ok())),
            Err(e) => log::debug!("autostart: {}: {e}", path.display()),
        }
    }
    pids.into_iter()
        .filter_map(|pid| {
            let cgroup = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
            let unit = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
            let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
            let argv = (cmdline.split(|b| *b == 0))
                .filter(|a| !a.is_empty())
                .map(|a| std::ffi::OsStr::from_bytes(a).to_os_string())
                .collect();
            Some(Child {
                pid,
                unit: unit.rsplit('/').next()?.to_string(),
                argv,
            })
        })
        .collect()
}

/// `launch` each of `run`. After a crash, an entry whose app scope of `session` is in `list()`
/// starts only if that scope is gone after `grace`, so a program still exiting doesn't block it.
/// Returns `scan()`, taken before the first `list()`: a child that ends after it either loses its
/// scope by the second `list()` and starts again, or is in the scan. A zombie is kept only when
/// that `list()` still has its scope, so one whose scope went is not taken for what keeps an entry
/// from starting.
fn launch_left(
    run: &[Entry],
    after_crash: bool,
    session: Option<&str>,
    list: impl Fn() -> Vec<String>,
    scan: impl FnOnce() -> Vec<Child>,
    grace: Duration,
    mut launch: impl FnMut(&Entry),
) -> Vec<Child> {
    if !after_crash {
        run.iter().for_each(launch);
        return Vec::new();
    }
    let mut children = scan();
    let first = to_launch(run, &list(), session);
    let waiting: Vec<Entry> = run
        .iter()
        .filter(|e| !first.iter().any(|f| f.id == e.id))
        .cloned()
        .collect();
    first.into_iter().for_each(&mut launch);
    if waiting.is_empty() {
        return Vec::new();
    }
    std::thread::sleep(grace);
    let listed = list();
    to_launch(&waiting, &listed, session)
        .into_iter()
        .for_each(launch);
    children.retain(|c| !c.argv.is_empty() || listed.contains(&c.unit));
    children
}

/// The user manager's app scopes that still have a process; none when it does not answer within
/// [`LIST_LIMIT`], so every entry starts.
fn running_scopes() -> Vec<String> {
    let mut cmd = std::process::Command::new("systemctl");
    cmd.args([
        "--user",
        "--no-ask-password",
        "list-units",
        "--state=running",
        "--plain",
        "--no-legend",
    ])
    .arg(reprisefs::scope::PATTERN);
    match output_within(&mut cmd, LIST_LIMIT) {
        Ok(out) => String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|l| l.split_whitespace().next())
            .map(String::from)
            .collect(),
        Err(e) => {
            log::warn!("autostart: systemctl list-units: {e}");
            Vec::new()
        }
    }
}

const LIST_LIMIT: Duration = Duration::from_secs(5);

/// `cmd`'s stdout, or Err once it has run `limit` without ending; then it is killed.
fn output_within(cmd: &mut std::process::Command, limit: Duration) -> Result<Vec<u8>, String> {
    use std::io::Read;
    #[cfg(test)]
    crate::spawn::refuse_user_manager(cmd);
    let mut child = (cmd.stdin(std::process::Stdio::null()))
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = tx.send(stdout.read_to_end(&mut out).map(|_| out));
    });
    let got = rx.recv_timeout(limit);
    if got.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    match got {
        Ok(read) => read.map_err(|e| e.to_string()),
        Err(_) => Err(format!("no answer in {limit:?}")),
    }
}

/// Start `e` as at login ([`crate::spawn::Launch::at_login`]); its pid, None when it did not
/// start (logged).
fn launch(e: &Entry, terminal: &str, env: &crate::spawn::SessionEnv) -> Option<u32> {
    log::info!("autostart: {}", e.id);
    let argv = match e.argv(terminal) {
        Ok(argv) => argv,
        Err(why) => {
            log::warn!(
                "autostart: {}: {why:?} in terminal {terminal:?}; not run",
                e.id
            );
            return None;
        }
    };
    let app = reprisefs::apps::AppId::new(&e.id);
    let bare = crate::spawn::Launch::at_login();
    match crate::spawn::try_spawn_argv_in(&argv, app.as_ref(), e.path.as_deref(), env, Some(&bare))
    {
        Ok(pid) => pid,
        Err(err) => {
            log::error!("autostart: {}: {err}", e.id);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(text: &str) -> Entry {
        reprisefs::autostart::parse("a", text, false).unwrap()
    }

    #[test]
    fn a_listing_that_never_ends_is_killed_at_its_limit() {
        let mut echo = std::process::Command::new("sh");
        echo.args(["-c", "echo app-reprise-a-1.scope running"]);
        assert_eq!(
            output_within(&mut echo, Duration::from_secs(5)).unwrap(),
            b"app-reprise-a-1.scope running\n"
        );
        let started = std::time::Instant::now();
        let mut hang = std::process::Command::new("sleep");
        hang.arg("30");
        assert!(output_within(&mut hang, Duration::from_millis(200)).is_err());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "killed, not waited for"
        );
    }

    #[test]
    fn runnable_keeps_a_plain_entry() {
        let e = entry("[Desktop Entry]\nExec=a\n");
        assert_eq!(
            runnable(vec![e], &["reprise".to_string()], |_| true, |_| false).len(),
            1
        );
    }

    #[test]
    fn runnable_drops_hidden() {
        let e = entry("[Desktop Entry]\nExec=a\nHidden=true\n");
        assert!(runnable(vec![e], &["reprise".to_string()], |_| true, |_| false).is_empty());
    }

    #[test]
    fn runnable_drops_another_desktops_entry() {
        let only = entry("[Desktop Entry]\nExec=a\nOnlyShowIn=GNOME;\n");
        assert!(runnable(vec![only], &["reprise".to_string()], |_| true, |_| false).is_empty());
        let only_us = entry("[Desktop Entry]\nExec=a\nOnlyShowIn=reprise;\n");
        assert_eq!(
            runnable(vec![only_us], &["reprise".to_string()], |_| true, |_| false).len(),
            1
        );
        let not_us = entry("[Desktop Entry]\nExec=a\nNotShowIn=reprise;\n");
        assert!(runnable(vec![not_us], &["reprise".to_string()], |_| true, |_| false).is_empty());
    }

    #[test]
    fn runnable_drops_the_agents_reprise_replaces() {
        let demo = reprisefs::autostart::parse(
            "geoclue-demo-agent",
            "[Desktop Entry]\nExec=/usr/lib/geoclue-2.0/demos/agent\nNotShowIn=GNOME;\n",
            false,
        )
        .unwrap();
        let applet = reprisefs::autostart::parse(
            "nm-applet",
            "[Desktop Entry]\nExec=nm-applet\nNotShowIn=KDE;GNOME;\n",
            false,
        )
        .unwrap();
        let entries = vec![demo, applet];
        assert!(runnable(entries, &["reprise".to_string()], |_| true, |_| false).is_empty());
    }

    #[test]
    fn runnable_drops_a_missing_try_exec() {
        let e = entry("[Desktop Entry]\nExec=a\nTryExec=missing\n");
        assert!(
            runnable(
                vec![e.clone()],
                &["reprise".to_string()],
                |_| false,
                |_| false
            )
            .is_empty()
        );
        assert_eq!(
            runnable(
                vec![e],
                &["reprise".to_string()],
                |p| p == "missing",
                |_| false
            )
            .len(),
            1
        );
    }

    #[test]
    fn an_entry_whose_scope_still_runs_is_not_started_again() {
        let sync =
            reprisefs::autostart::parse("syncthing", "[Desktop Entry]\nExec=s\n", false).unwrap();
        let run = [sync, entry("[Desktop Entry]\nExec=a\n")];
        let ids = |l: Vec<&Entry>| l.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(to_launch(&run, &[], None)), ["syncthing", "a"]);
        let running = ["app-reprise-syncthing-1ax2.scope".to_string()];
        assert_eq!(ids(to_launch(&run, &running, None)), ["a"]);
    }

    #[test]
    fn after_a_crash_only_this_sessions_scope_of_an_entry_keeps_it_from_starting() {
        let polkit =
            reprisefs::autostart::parse("reprise-polkit", "[Desktop Entry]\nExec=p\n", false)
                .unwrap();
        let run = [polkit];
        let display = ["app-reprise-reprise\\x2dpolkit-s3x1ax2x0.scope".to_string()];
        assert_eq!(
            to_launch(&run, &display, Some("7")).len(),
            1,
            "session 3's agent"
        );
        assert!(to_launch(&run, &display, Some("3")).is_empty());
    }

    #[test]
    fn after_a_crash_an_entry_starts_once_its_dying_scope_is_gone() {
        let sync =
            reprisefs::autostart::parse("syncthing", "[Desktop Entry]\nExec=s\n", false).unwrap();
        let run = [sync, entry("[Desktop Entry]\nExec=a\n")];
        let scope = "app-reprise-syncthing-1ax2.scope".to_string();
        let launched = |after_crash: bool, listings: Vec<Vec<String>>| {
            let listings = std::cell::RefCell::new(listings.into_iter());
            let got = std::cell::RefCell::new(Vec::new());
            let list = || {
                got.borrow_mut().push("(list)".to_string());
                listings
                    .borrow_mut()
                    .next()
                    .expect("one listing more than expected")
            };
            let scan = || {
                got.borrow_mut().push("(scan)".to_string());
                Vec::new()
            };
            launch_left(&run, after_crash, None, list, scan, Duration::ZERO, |e| {
                got.borrow_mut().push(e.id.clone())
            });
            got.into_inner()
        };
        assert_eq!(
            launched(false, vec![]),
            ["syncthing", "a"],
            "a login lists nothing"
        );
        assert_eq!(
            launched(true, vec![vec![scope.clone()], vec![]]),
            ["(scan)", "(list)", "a", "(list)", "syncthing"],
            "the scope went during the grace; the children are read before it is first looked at"
        );
        assert_eq!(
            launched(true, vec![vec![scope.clone()], vec![scope]]),
            ["(scan)", "(list)", "a", "(list)"],
            "the scope still runs"
        );
        assert_eq!(
            launched(true, vec![vec![]]),
            ["(scan)", "(list)", "syncthing", "a"],
            "no scope, no second listing"
        );
    }

    #[test]
    fn after_a_crash_a_zombie_stands_in_for_the_helper_only_while_its_scope_is_listed() {
        let run = [helper("reprise-sound")];
        let window = "app-reprise-reprise\\x2dsound-s3x7x2x0.scope";
        let watched = |children: Vec<Child>, second: &[&str]| -> Vec<u32> {
            let listings = std::cell::RefCell::new(
                [
                    vec![SOUND_SCOPE.to_string()],
                    (second.iter()).map(|u| u.to_string()).collect(),
                ]
                .into_iter(),
            );
            let list = || listings.borrow_mut().next().unwrap();
            let kept = launch_left(
                &run,
                true,
                None,
                list,
                || children,
                Duration::ZERO,
                |e| panic!("{} started again", e.id),
            );
            (surviving(&run, &kept, &[], "foot").into_iter())
                .map(|(pid, _)| pid)
                .collect()
        };
        let zombie = child(44, SOUND_SCOPE, &[]);
        assert_eq!(watched(vec![zombie], &[SOUND_SCOPE]), [44]);
        let old_tray = child(43, SOUND_SCOPE, &["reprise-sound", "--old-tray"]);
        let window_zombie = child(45, window, &[]);
        assert_eq!(
            watched(vec![old_tray, window_zombie], &[SOUND_SCOPE]),
            [0u32; 0],
            "a window's zombie whose scope went is no helper"
        );
    }

    fn child(pid: u32, unit: &str, argv: &[&str]) -> Child {
        Child {
            pid,
            unit: unit.into(),
            argv: argv.iter().map(OsString::from).collect(),
        }
    }

    const SOUND_SCOPE: &str = "app-reprise-reprise\\x2dsound-s3x1ax2x0.scope";

    #[test]
    fn after_a_crash_the_helper_is_the_child_running_its_command_not_a_window_of_its_id() {
        let run = [helper("reprise-sound")];
        let children = [
            child(40, "app-reprise-foot-s3x1x2x0.scope", &["foot"]),
            child(41, SOUND_SCOPE, &["/usr/local/bin/reprise-sound"]),
            child(43, SOUND_SCOPE, &["/usr/local/bin/reprise-sound", "--tray"]),
        ];
        let got: Vec<(u32, String)> = surviving(&run, &children, &[], "foot")
            .into_iter()
            .map(|(pid, e)| (pid, e.id))
            .collect();
        assert_eq!(
            got,
            [(43, "reprise-sound".to_string())],
            "the tray, not Sounds"
        );
        assert!(
            surviving(&run, &children[..2], &[], "foot").is_empty(),
            "the Sounds window alone is no helper"
        );
    }

    #[test]
    fn after_a_crash_a_zombie_in_the_helpers_scope_is_watched_when_no_child_runs_its_command() {
        let run = [helper("reprise-sound")];
        let zombie = child(44, SOUND_SCOPE, &[]);
        let tray = child(43, SOUND_SCOPE, &["reprise-sound", "--tray"]);
        let pids = |children: &[Child]| -> Vec<u32> {
            (surviving(&run, children, &[], "foot").into_iter())
                .map(|(pid, _)| pid)
                .collect()
        };
        assert_eq!(pids(&[zombie, tray]), [43], "the tray before a zombie");
        let zombie = child(44, SOUND_SCOPE, &[]);
        let foot = child(45, "app-reprise-foot-s3x1x2x0.scope", &[]);
        assert_eq!(pids(&[foot, zombie]), [44], "the zombie in its scope");
    }

    #[test]
    fn after_a_crash_a_helper_started_again_is_watched_only_as_its_new_pid() {
        let run = [helper("reprise-sound"), helper("reprise-polkit")];
        let tray = ["reprise-sound", "--tray"];
        let children = [
            child(41, SOUND_SCOPE, &tray),
            child(50, "app-reprise-reprise\\x2dsound-s3x9x2x0.scope", &tray),
            child(42, "app-reprise-reprise\\x2dpolkit-s3x1ax2x0.scope", &tray),
        ];
        let launched = [(50, run[0].clone())];
        let got: Vec<(u32, String)> = surviving(&run, &children, &launched, "foot")
            .into_iter()
            .map(|(pid, e)| (pid, e.id))
            .collect();
        assert_eq!(
            got,
            [(42, "reprise-polkit".to_string())],
            "the relaunched sound tray is watched through its launch alone"
        );
    }

    fn helper(id: &str) -> Entry {
        reprisefs::autostart::parse(id, "[Desktop Entry]\nExec=reprise-sound --tray\n", false)
            .unwrap()
    }

    fn killed(pid: u32) -> Ended {
        Ended { pid, clean: false }
    }

    #[test]
    fn a_helper_restarted_after_the_user_turned_is_stamped_as_at_login() {
        const PID: i32 = i32::MAX - 917;
        crate::spawn::record_as(PID);
        let mut h = crate::harness::Harness::new();
        h.state.helpers.reread = |_| vec![helper("reprise-sound")];
        h.state.helpers.watch(41, helper("reprise-sound"));
        h.state.turns.input_to(None);
        helpers_ended(&mut h.state, &[killed(41)]);
        h.until("the restart", |_| !crate::spawn::recorded().is_empty());
        let login = crate::activation::LOGIN_TURNS;
        let launch = crate::mapfocus::take_recorded_launch(&[PID], None, login);
        assert_eq!(launch.map(|l| l.turns), Some(login));
    }

    #[test]
    fn a_helper_that_ends_unasked_starts_again_and_one_that_quits_does_not() {
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.state.helpers.reread = |_| vec![helper("reprise-sound")];
        h.state.helpers.watch(41, helper("reprise-sound"));
        h.state
            .helpers
            .watch(42, entry("[Desktop Entry]\nExec=a\n"));
        helpers_ended(&mut h.state, &[killed(41), killed(42)]);
        assert!(crate::spawn::recorded().is_empty(), "not at once");
        h.until("the restart", |_| !crate::spawn::recorded().is_empty());
        assert_eq!(
            crate::spawn::recorded(),
            ["reprise-sound"],
            "only the helper"
        );
        // The recorded start's pid is 0.
        helpers_ended(
            &mut h.state,
            &[Ended {
                pid: 0,
                clean: true,
            }],
        );
        helpers_ended(&mut h.state, &[killed(0)]);
        h.run_for(RESTART_DELAY.as_millis() as u64 + 200);
        assert_eq!(
            crate::spawn::recorded().len(),
            1,
            "it quit, nothing to start"
        );
    }

    #[test]
    fn a_helper_whose_restart_falls_in_the_sessions_end_stays_gone() {
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.state.helpers.reread = |_| vec![helper("reprise-polkit")];
        h.state.helpers.watch(41, helper("reprise-polkit"));
        helpers_ended(&mut h.state, &[killed(41)]);
        crate::crash::ending();
        h.run_for(RESTART_DELAY.as_millis() as u64 + 200);
        crate::crash::not_ending();
        assert!(crate::spawn::recorded().is_empty());
    }

    fn polkit() -> Entry {
        reprisefs::autostart::parse(
            "reprise-polkit",
            "[Desktop Entry]\nExec=reprise-polkit\n",
            false,
        )
        .unwrap()
    }

    #[test]
    fn a_helper_whose_entry_is_gone_by_its_restart_stays_gone() {
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.state.helpers.reread = |_| vec![polkit()];
        h.state.helpers.watch(41, helper("reprise-sound"));
        h.state.helpers.watch(42, polkit());
        helpers_ended(&mut h.state, &[killed(41), killed(42)]);
        h.until("the restart", |_| !crate::spawn::recorded().is_empty());
        h.run_for(200);
        assert_eq!(
            crate::spawn::recorded(),
            ["reprise-polkit"],
            "only the helper whose entry is still there"
        );
    }

    #[test]
    fn a_helper_that_ends_before_the_login_job_watches_it_is_still_seen() {
        let mut helpers = Helpers {
            starting: Some(Vec::new()),
            ..Helpers::default()
        };
        assert_eq!(helpers.ended(killed(7), Instant::now()), None);
        let early = helpers.started(vec![(7, helper("reprise-sound"))]);
        assert_eq!(early, [killed(7)]);
        assert!(helpers.ended(killed(7), Instant::now()).is_some());
        assert_eq!(helpers.ended(killed(8), Instant::now()), None);
        assert_eq!(helpers.starting, None, "kept only while the job runs");
    }

    #[test]
    fn a_helper_starts_again_up_to_its_limit_then_stays_gone() {
        let mut helpers = Helpers::default();
        let t = Instant::now();
        let mut end = |pid: u32, at: Duration| {
            helpers.watch(pid, helper("reprise-sound"));
            helpers.ended(killed(pid), t + at).is_some()
        };
        assert!(end(1, Duration::ZERO));
        assert!(
            end(2, Duration::from_secs(1)),
            "a second end inside the limit"
        );
        assert!(end(3, Duration::from_secs(2)));
        assert!(!end(4, Duration::from_secs(3)), "the end past the limit");
        let mut helpers = Helpers::default();
        let mut starts = 0;
        for n in 0..6 {
            helpers.watch(n, helper("reprise-sound"));
            if helpers.ended(killed(n), t + RESTART_WINDOW * n).is_some() {
                starts += 1;
            }
        }
        assert_eq!(starts, 6, "ends a window apart never reach the limit");
    }

    #[test]
    fn runnable_drops_an_entry_a_unit_starts() {
        let e = entry("[Desktop Entry]\nExec=a\nX-systemd-skip=true\n");
        let by_unit = |e: &Entry| e.under_systemd;
        assert!(runnable(vec![e], &["reprise".to_string()], |_| true, by_unit).is_empty());
    }
}
