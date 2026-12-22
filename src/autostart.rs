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
//!
//! Bluetooth, Power and Printers start only once there is something for them ([`needed`]).

pub(crate) mod needed;

use crate::compositor::State;
use crate::spawn::Ended;
use reprisefs::autostart::{Entry, opens_at_login};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::Arc;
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
    let token = state.helpers.begin_start();
    let root = state.helpers.root.clone();
    let power_icon = state.config.power.always_show_icon;
    state.spawn_job(move || {
        let _ = session_begun.join();
        let (run, waiting) = needed::split(find(&desktops), &root, power_icon);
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
            let early = state.helpers.started(token, started, Instant::now());
            helpers_ended(state, &early);
            needed::wait_for(state, waiting);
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
/// The most ends kept while a start job runs.
const EARLY_ENDS: usize = 64;
/// How long a kept end waits for a start job's answer: a helper's end follows its exec, which
/// comes just before the answer, so an older one is a stray child's whose pid may be reused.
const EARLY_AGE: Duration = crate::fsjobs::START_WAIT;

/// The helpers autostart started, to start again when one ends unasked.
#[derive(Debug)]
pub struct Helpers {
    /// The running ones by pid.
    running: Vec<(u32, Entry)>,
    /// When each was started again, within the last [`RESTART_WINDOW`].
    restarts: HashMap<String, Vec<Instant>>,
    /// One clone per start job in flight (the login's, a restart's), dropped by its answer or
    /// with the job.
    starts: Arc<()>,
    /// While a start job is in flight: the ends of children not watched yet, which may be
    /// helpers it started, with when each came, for [`EARLY_AGE`].
    early: Vec<(Ended, Instant)>,
    /// The ones with nothing to do yet ([`needed`]).
    waiting: Vec<Entry>,
    /// Where [`needed`] finds `/sys` and `/etc`.
    root: PathBuf,
    /// Reads the entries again for a restart, on a job thread ([`find`]).
    reread: fn(&[String]) -> Vec<Entry>,
    /// Starts a helper again, on a folder-start thread ([`launch`]).
    start: fn(&Entry, &str, &crate::spawn::SessionEnv) -> Option<u32>,
}

impl Default for Helpers {
    fn default() -> Helpers {
        Helpers {
            running: Vec::new(),
            restarts: HashMap::new(),
            starts: Arc::new(()),
            early: Vec::new(),
            waiting: Vec::new(),
            root: PathBuf::from("/"),
            reread: find,
            start: launch,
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

    /// The token a start job holds until its answer passes it to [`Helpers::started`].
    fn begin_start(&mut self) -> Arc<()> {
        if !self.starting() {
            self.early.clear();
        }
        Arc::clone(&self.starts)
    }

    fn starting(&self) -> bool {
        Arc::strong_count(&self.starts) > 1
    }

    /// Watch what the start job holding `token` started; the ends that came before, within
    /// [`EARLY_AGE`] of `now`, to go through again.
    fn started(&mut self, token: Arc<()>, started: Vec<(u32, Entry)>, now: Instant) -> Vec<Ended> {
        drop(token);
        for (pid, e) in started {
            self.watch(pid, e);
        }
        self.drop_old_ends(now);
        std::mem::take(&mut self.early)
            .into_iter()
            .map(|(end, _)| end)
            .collect()
    }

    fn drop_old_ends(&mut self, now: Instant) {
        self.early
            .retain(|(_, at)| now.saturating_duration_since(*at) < EARLY_AGE);
    }

    /// The entry to start again for `ended`, when it is a watched helper that ended unasked
    /// within the restart limit at `now`.
    fn ended(&mut self, ended: Ended, now: Instant) -> Option<Entry> {
        let Some(at) = self.running.iter().position(|(pid, _)| *pid == ended.pid) else {
            if self.starting() {
                self.drop_old_ends(now);
                if self.early.len() < EARLY_ENDS {
                    self.early.push((ended, now));
                }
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
/// manager), then start the one with `e`'s id ([`start_again`]); none left there leaves it gone.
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
            start_again(state, e);
        })
    });
}

/// Start `e` on a folder-start thread ([`State::spawn_folder_start_job`]; its `Path=` may be on a
/// mount that does not answer) and watch it on the loop, unless the session ended meanwhile. One
/// that waits past [`crate::fsjobs::START_WAIT`] for a thread, or until the session ends, is
/// dropped and stays gone.
fn start_again(state: &mut State, e: Entry) {
    let start = state.helpers.start;
    let token = state.helpers.begin_start();
    let (terminal, env) = (state.config.terminal.clone(), state.env.clone());
    let (asked, wait) = (Instant::now(), state.fsjobs.start_wait());
    let (id, late) = (e.id.clone(), e.id.clone());
    state.fsjobs.drop_unwanted();
    let queued = state.spawn_folder_start_job(
        move || {
            let pid = start(&e, &terminal, &env);
            Box::new(move |state: &mut State| {
                let started = match pid {
                    Some(_) if session_ending() => {
                        log::info!(
                            "autostart: {} started as the session ends; not watched",
                            e.id
                        );
                        Vec::new()
                    }
                    Some(pid) => vec![(pid, e)],
                    None => Vec::new(),
                };
                let early = state.helpers.started(token, started, Instant::now());
                helpers_ended(state, &early);
            })
        },
        Box::new(move || {
            if session_ending() {
                log::info!(
                    "autostart: {late} waits for a start thread as the session ends; it stays gone"
                );
                return false;
            }
            let wanted = asked.elapsed() < wait;
            if !wanted {
                log::warn!("autostart: {late} waited {wait:?} for a start thread; it stays gone");
            }
            wanted
        }),
    );
    if !queued {
        log::error!("autostart: {id}: no thread to start it on");
    }
}

/// Log Off, Turn Off or Restart went past the point of no return, or a signal ending the session
/// waits.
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
    match output_within(&mut cmd, LIST_LIMIT, u64::MAX) {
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

/// The first `most` bytes of `cmd`'s stdout, or Err once it has run `limit` without ending; it is
/// killed then, and once it has written more.
pub(crate) fn output_within(
    cmd: &mut std::process::Command,
    limit: Duration,
    most: u64,
) -> Result<Vec<u8>, String> {
    use std::io::Read;
    #[cfg(test)]
    crate::spawn::refuse_user_manager(cmd);
    let mut child = (cmd.stdin(std::process::Stdio::null()))
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = tx.send(stdout.take(most).read_to_end(&mut out).map(|_| out));
    });
    let got = rx.recv_timeout(limit);
    let full = |out: &Vec<u8>| out.len() as u64 >= most;
    if !matches!(&got, Ok(Ok(out)) if !full(out)) {
        let _ = child.kill();
    }
    let _ = child.wait();
    match got {
        Ok(read) => read.map_err(|e| e.to_string()),
        Err(_) => Err(format!("no answer in {limit:?}")),
    }
}

/// The command line and folder that start `e` at login; None, logged, when it does not start. What
/// a document shortcut names opens as [`opens_at_login`] says and never runs.
fn start_line(e: &Entry, terminal: &str) -> Option<(Vec<OsString>, Option<PathBuf>)> {
    if let Ok(Some(doc)) = e.document() {
        let globs = reprisefs::apps::mime_globs();
        let apps = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
        let open = opens_at_login(&doc, &globs, &apps, terminal);
        if open.is_none() {
            log::warn!(
                "autostart: {}: {} is not a document a program here opens without a question; \
                 not opened",
                e.id,
                doc.file.display()
            );
        }
        return open.map(|o| (o.argv, o.dir));
    }
    match e.argv(terminal) {
        Ok(argv) => Some((argv, e.path.clone())),
        Err(why) => {
            log::warn!(
                "autostart: {}: {why:?} (terminal {terminal:?}); not run",
                e.id
            );
            None
        }
    }
}

/// Start `e` as at login ([`crate::spawn::Launch::at_login`]); its pid, None when it did not
/// start (logged).
fn launch(e: &Entry, terminal: &str, env: &crate::spawn::SessionEnv) -> Option<u32> {
    log::info!("autostart: {}", e.id);
    let (argv, dir) = start_line(e, terminal)?;
    let app = reprisefs::apps::AppId::new(&e.id);
    let bare = crate::spawn::Launch::at_login();
    match crate::spawn::try_spawn_argv_in(&argv, app.as_ref(), dir.as_deref(), env, Some(&bare)) {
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
    fn a_document_shortcut_to_a_program_does_not_start_at_login_and_a_folder_or_program_does() {
        let dir = crate::harness::scratch().join("login-document");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("setup.exe");
        std::fs::write(&exe, "MZ").unwrap();
        let line = |exec: &str| {
            let text = format!("[Desktop Entry]\nPath=/\nExec={exec}\n");
            let e = reprisefs::autostart::parse("a", &text, true).unwrap();
            start_line(&e, "foot")
        };
        assert_eq!(line(&format!("xdg-open {}", exe.display())), None);
        assert_eq!(line(&format!("xdg-open file://{}", exe.display())), None);
        assert_eq!(line(&format!(r"xdg\\-open \\{}", exe.display())), None);
        assert_eq!(line("xdg-open file://x/usr"), None, "on another computer");
        assert_eq!(line("xdg-open file://usr"), None, "nor in its own folder");
        let link = dir.join("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        for folder in [&dir, &link] {
            // Explorer runs nothing, also when a link leads to a program by then.
            assert_eq!(
                line(&format!("xdg-open file://{}", folder.display())),
                Some((reprisefs::apps::open_folder_argv(folder), None))
            );
        }
        let root = Some(PathBuf::from("/"));
        let tool = [OsString::from("wine"), exe.clone().into()];
        assert_eq!(
            line(&format!("wine {}", exe.display())),
            Some((tool.to_vec(), root))
        );
    }

    #[test]
    fn a_listing_that_never_ends_is_killed_at_its_limit() {
        let mut echo = std::process::Command::new("sh");
        echo.args(["-c", "echo app-reprise-a-1.scope running"]);
        assert_eq!(
            output_within(&mut echo, Duration::from_secs(5), 100).unwrap(),
            b"app-reprise-a-1.scope running\n"
        );
        let mut endless = std::process::Command::new("yes");
        let cut = output_within(&mut endless, Duration::from_secs(5), 4);
        assert_eq!(cut.unwrap(), b"y\ny\n");
        let started = std::time::Instant::now();
        let mut hang = std::process::Command::new("sleep");
        hang.arg("30");
        assert!(output_within(&mut hang, Duration::from_millis(200), 100).is_err());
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
        Ended {
            pid,
            clean: false,
            code: None,
        }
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
        let launch = crate::mapfocus::take_recorded_launch(&[PID], None, None, login);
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
                code: Some(0),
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

    /// A start that blocks until `go` (at most a few seconds), then answers [`HELD_PID`].
    struct Held {
        go: std::sync::atomic::AtomicBool,
        on: std::sync::Mutex<Option<std::thread::ThreadId>>,
        count: std::sync::atomic::AtomicUsize,
    }

    const HELD_PID: u32 = 4242;

    impl Held {
        const fn new() -> Held {
            Held {
                go: std::sync::atomic::AtomicBool::new(false),
                on: std::sync::Mutex::new(None),
                count: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn start(&self) -> Option<u32> {
            self.count.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            *self.on.lock().unwrap() = Some(std::thread::current().id());
            let until = Instant::now() + Duration::from_secs(5);
            while !self.go.load(std::sync::atomic::Ordering::Acquire) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            Some(HELD_PID)
        }

        fn began(&self) -> bool {
            self.on.lock().unwrap().is_some()
        }

        fn starts(&self) -> usize {
            self.count.load(std::sync::atomic::Ordering::Acquire)
        }

        fn let_go(&self) {
            self.go.store(true, std::sync::atomic::Ordering::Release);
        }
    }

    /// A harness with job threads whose watched sound tray, pid 41, was killed; its restart
    /// starts it through `start`.
    fn restarting(
        start: fn(&Entry, &str, &crate::spawn::SessionEnv) -> Option<u32>,
    ) -> crate::harness::Harness {
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.helpers.reread = |_| vec![helper("reprise-sound")];
        h.state.helpers.start = start;
        h.state.helpers.watch(41, helper("reprise-sound"));
        helpers_ended(&mut h.state, &[killed(41)]);
        h
    }

    fn watched(h: &crate::harness::Harness) -> Vec<u32> {
        h.state
            .helpers
            .running
            .iter()
            .map(|(pid, _)| *pid)
            .collect()
    }

    #[test]
    fn a_restart_starts_its_helper_on_a_start_thread_and_watches_it_in_the_answer() {
        static HELD: Held = Held::new();
        let mut h = restarting(|_, _, _| HELD.start());
        h.until("the start begins", |_| HELD.began());
        assert_ne!(
            *HELD.on.lock().unwrap(),
            Some(std::thread::current().id()),
            "the start runs off the loop"
        );
        h.wait_out(50);
        assert!(
            watched(&h).is_empty(),
            "nothing watched while the start runs"
        );
        HELD.let_go();
        h.until("the watch", |s| !s.helpers.running.is_empty());
        assert_eq!(watched(&h), [HELD_PID]);
    }

    #[test]
    fn a_restart_whose_start_answers_after_the_session_ends_watches_nothing() {
        static HELD: Held = Held::new();
        let mut h = restarting(|_, _, _| HELD.start());
        h.until("the start begins", |_| HELD.began());
        crate::crash::ending();
        HELD.let_go();
        h.until("the answer", |s| !s.helpers.starting());
        crate::crash::not_ending();
        assert!(watched(&h).is_empty(), "nothing watched");
    }

    #[test]
    fn a_restarted_helper_that_ends_before_its_start_answers_starts_again() {
        static HELD: Held = Held::new();
        let mut h = restarting(|_, _, _| HELD.start());
        h.until("the start begins", |_| HELD.began());
        helpers_ended(&mut h.state, &[killed(HELD_PID)]);
        HELD.let_go();
        h.until("the second start", |_| HELD.starts() == 2);
        h.until("the watch", |s| !s.helpers.running.is_empty());
        assert_eq!(watched(&h), [HELD_PID]);
        assert!(
            h.state.helpers.early.is_empty(),
            "no ends kept once the starts answered"
        );
    }

    #[test]
    fn a_restart_waiting_for_a_thread_as_the_session_ends_is_dropped() {
        static HELD: Held = Held::new();
        HELD.let_go();
        let mut h = restarting(|_, _, _| HELD.start());
        h.state.fsjobs.hold_folder_start_threads(true);
        h.until("the start waits", |s| s.fsjobs.folder_starts_waiting() == 1);
        crate::crash::ending();
        h.state.fsjobs.hold_folder_start_threads(false);
        crate::crash::not_ending();
        assert!(h.state.fsjobs.folder_starts_idle(), "the start is dropped");
        h.wait_out(100);
        assert!(!HELD.began(), "nothing started");
        assert!(!h.state.helpers.starting(), "no start in flight");
    }

    #[test]
    fn a_restart_that_waited_past_the_start_wait_is_dropped() {
        static HELD: Held = Held::new();
        HELD.let_go();
        let mut h = restarting(|_, _, _| HELD.start());
        h.state.fsjobs.start_wait = Some(Duration::ZERO);
        h.state.fsjobs.hold_folder_start_threads(true);
        h.until("the start waits", |s| s.fsjobs.folder_starts_waiting() == 1);
        h.state.fsjobs.hold_folder_start_threads(false);
        assert!(
            h.state.fsjobs.folder_starts_idle(),
            "the late start is dropped"
        );
        h.wait_out(100);
        assert!(!HELD.began(), "nothing started");
        assert!(watched(&h).is_empty(), "nothing watched");
    }

    #[test]
    fn a_helper_that_ends_before_the_login_job_watches_it_is_still_seen() {
        let mut helpers = Helpers::default();
        let token = helpers.begin_start();
        assert_eq!(helpers.ended(killed(7), Instant::now()), None);
        let early = helpers.started(token, vec![(7, helper("reprise-sound"))], Instant::now());
        assert_eq!(early, [killed(7)]);
        assert!(helpers.ended(killed(7), Instant::now()).is_some());
        assert_eq!(helpers.ended(killed(8), Instant::now()), None);
        assert!(helpers.early.is_empty(), "kept only while the job runs");
    }

    #[test]
    fn an_end_kept_past_the_early_age_is_not_passed_on() {
        let mut helpers = Helpers::default();
        let _stuck = helpers.begin_start();
        let t = Instant::now();
        for pid in 0..EARLY_ENDS as u32 {
            helpers.ended(killed(100 + pid), t);
        }
        let token = helpers.begin_start();
        assert_eq!(helpers.ended(killed(7), t + EARLY_AGE), None);
        let early = helpers.started(token, Vec::new(), t + EARLY_AGE);
        assert_eq!(
            early,
            [killed(7)],
            "only the fresh end once the old ones aged out"
        );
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
