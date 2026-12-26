//! XDG autostart at login: spawns the entries `reprisefs::autostart::scan` finds that apply here.
//!
//! A helper (`reprisefs::autostart::HELPERS`) that ends unasked (killed, crashed or failed) starts
//! again [`RESTART_DELAY`] later. It is the compositor's own child (`systemd-run --scope` execs it
//! in place), so its reap is its scope's end. One that exits with status 0 (its Exit item) stays
//! gone, as does one that ends while the session does, or more than [`RESTARTS`] times within
//! [`RESTART_WINDOW`]. A restart reads the entries again, so a removed or hidden one stays gone.
//!
//! Bluetooth, Power and Printers start only once there is something for them ([`needed`]).

pub(crate) mod needed;

use crate::compositor::State;
use crate::spawn::Ended;
use reprisefs::autostart::{Entry, opens_at_login};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Entries whose job Reprise does itself: they would take geoclue's agent place from the compositor
/// (`location`) and the network secret agent's from reprise-netagent.
const REPLACED: [&str; 2] = ["geoclue-demo-agent", "nm-applet"];

/// How long after a crash a program whose scope still runs gets to finish exiting.
const DYING_GRACE: Duration = Duration::from_secs(3);

/// The entries to launch on `desktops`; `by_unit` names those a unit of the session starts.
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

/// Runs once `WAYLAND_DISPLAY` is exported. The session's units are read after `session_begun`,
/// which queues their start jobs, or after [`crate::access::BUS_WAIT_AT_MOST`].
pub fn start(state: &mut State, session_begun: std::thread::JoinHandle<()>, after_crash: bool) {
    let at_most = crate::access::BUS_WAIT_AT_MOST;
    start_within(state, session_begun, at_most, after_crash);
}

fn start_within(
    state: &mut State,
    session_begun: std::thread::JoinHandle<()>,
    at_most: Duration,
    after_crash: bool,
) {
    let desktops = reprisefs::autostart::desktop_names(Some(&state.env.desktop));
    let terminal = state.config.terminal.clone();
    let mut env = state.env.clone();
    let token = state.helpers.begin_start();
    let root = state.helpers.root.clone();
    let power_icon = state.config.power.always_show_icon;
    let (read, launch) = (state.helpers.reread, state.helpers.start);
    let state_file = crate::state::path();
    state.spawn_job(move || {
        if crate::backend::join_until(vec![session_begun], at_most) > 0 {
            log::warn!(
                "autostart: the session's units have not begun after {at_most:?}; going on without them"
            );
        }
        let (run, idle) =
            needed::with_work(read(&desktops), &state_file, reprisefs::notes::dir());
        let (mut run, waiting) = needed::split(run, &root, power_icon);
        crate::proxywatch::read_owed(&mut env);
        let session = reprisefs::scope::launch_session();
        let session = session.as_deref();
        let mut started = Vec::new();
        launch_left(&run, after_crash, session, running_scopes, DYING_GRACE, |e| {
            started.extend(launch(e, &terminal, &env).map(|pid| (pid, e.clone())))
        });
        // The restore starts none of what the login left out either.
        run.extend(idle);
        Box::new(move |state: &mut State| {
            let early = state.helpers.started(token, started);
            helpers_ended(state, &early);
            needed::wait_for(state, waiting);
            crate::session::restore(state, &run)
        })
    });
}

const RESTARTS: usize = 3;
const RESTART_WINDOW: Duration = Duration::from_secs(60);
/// Long enough to see that an end came with the session's (a shutdown from outside reaps the
/// helpers before the compositor reads its SIGTERM) and for a killed applet's bus name to be free.
const RESTART_DELAY: Duration = Duration::from_secs(1);
const EARLY_ENDS: usize = 64;

#[derive(Debug)]
pub struct Helpers {
    running: Vec<(u32, Entry)>,
    /// By entry id, within the last [`RESTART_WINDOW`].
    restarts: HashMap<String, Vec<Instant>>,
    /// One clone per start job in flight.
    starts: Arc<()>,
    /// Ends that came while a start job was in flight, of what may be helpers it started.
    early: Vec<Ended>,
    /// With nothing to do yet ([`needed`]).
    waiting: Vec<Entry>,
    /// Where [`needed`] finds `/sys` and `/etc`.
    root: PathBuf,
    reread: fn(&[String]) -> Vec<Entry>,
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
    pub fn watch(&mut self, pid: u32, e: Entry) {
        if reprisefs::autostart::HELPERS.contains(&e.id.as_str()) {
            self.running.push((pid, e));
        }
    }

    /// Held by a start job until its answer reaches [`Helpers::started`].
    fn begin_start(&mut self) -> Arc<()> {
        if !self.starting() {
            self.early.clear();
        }
        Arc::clone(&self.starts)
    }

    fn starting(&self) -> bool {
        Arc::strong_count(&self.starts) > 1
    }

    /// Watches what the start job holding `token` started; returns the ends that came before it, to
    /// go through again.
    fn started(&mut self, token: Arc<()>, started: Vec<(u32, Entry)>) -> Vec<Ended> {
        drop(token);
        for (pid, e) in started {
            self.watch(pid, e);
        }
        std::mem::take(&mut self.early)
    }

    /// The entry to start again for `ended`.
    fn ended(&mut self, ended: Ended, now: Instant) -> Option<Entry> {
        let Some(at) = self.running.iter().position(|(pid, _)| *pid == ended.pid) else {
            if self.starting() && self.early.len() < EARLY_ENDS {
                self.early.push(ended);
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

pub fn helpers_ended(state: &mut State, ended: &[Ended]) {
    for &end in ended {
        let Some(e) = state.helpers.ended(end, Instant::now()) else {
            continue;
        };
        if session_ending() {
            continue;
        }
        log::info!("autostart: {} ended unasked; starting it again", e.id);
        crate::timers::once(&state.handle, RESTART_DELAY, move |state| restart(state, e));
    }
}

/// The scan and the start may wait on a folder and the user manager, so both run on a job thread.
fn restart(state: &mut State, e: Entry) {
    if session_ending() {
        log::info!("{} stays gone, the session ends", e.id);
        return;
    }
    let desktops = reprisefs::autostart::desktop_names(Some(&state.env.desktop));
    let (reread, start) = (state.helpers.reread, state.helpers.start);
    let (terminal, env) = (state.config.terminal.clone(), state.env.clone());
    let token = state.helpers.begin_start();
    state.spawn_job(move || {
        let fresh = reread(&desktops).into_iter().find(|f| f.id == e.id);
        if fresh.is_none() {
            log::info!("{} no longer starts here; it stays gone", e.id);
        }
        let started = fresh.and_then(|e| Some((start(&e, &terminal, &env)?, e)));
        Box::new(move |state: &mut State| {
            let early = state.helpers.started(token, started.into_iter().collect());
            helpers_ended(state, &early);
        })
    });
}

/// The session's end cannot be called off, or a signal ending it waits.
fn session_ending() -> bool {
    crate::crash::is_ending() || crate::spawn::end_signal_pending()
}

/// Blocks on the user manager.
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

/// The entries of `run` with no app scope among `running`. Another session's copy does not count.
fn to_launch<'a>(run: &'a [Entry], running: &[String], session: Option<&str>) -> Vec<&'a Entry> {
    let own =
        |u: &str| session.is_none_or(|s| reprisefs::scope::launch_session_of_scope(u) == Some(s));
    run.iter()
        .filter(|e| {
            let app = reprisefs::apps::AppId::new(&e.id);
            let left = running.iter().any(|u| {
                own(u) && app.as_ref().is_some_and(|a| reprisefs::scope::is_app_scope(u, a))
            });
            if left {
                log::info!("autostart: {} still runs from before the crash", e.id);
            }
            !left
        })
        .collect()
}

/// After a crash, an entry whose app scope of `session` is in `list()` starts only if that scope is
/// gone after `grace`, which a program still exiting gets.
fn launch_left(
    run: &[Entry],
    after_crash: bool,
    session: Option<&str>,
    list: impl Fn() -> Vec<String>,
    grace: Duration,
    mut launch: impl FnMut(&Entry),
) {
    if !after_crash {
        return run.iter().for_each(launch);
    }
    let first = to_launch(run, &list(), session);
    let waiting: Vec<Entry> =
        run.iter().filter(|e| !first.iter().any(|f| f.id == e.id)).cloned().collect();
    first.into_iter().for_each(&mut launch);
    if waiting.is_empty() {
        return;
    }
    std::thread::sleep(grace);
    to_launch(&waiting, &list(), session).into_iter().for_each(launch);
}

/// None when the user manager does not answer within [`LIST_LIMIT`], so every entry starts.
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

/// The first `most` bytes of `cmd`'s stdout. `cmd` is killed after `limit` (an Err) or once it has
/// written more.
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
    reprisebus::thread::start("autostart-read", move || {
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

/// None, logged, when `e` does not start. A document shortcut only opens as [`opens_at_login`]
/// says.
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
            log::warn!("autostart: {}: {why:?} (terminal {terminal:?}); not run", e.id);
            None
        }
    }
}

/// The pid, None (logged) when it did not start.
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
        assert_eq!(line(&format!("wine {}", exe.display())), Some((tool.to_vec(), root)));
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
        assert!(started.elapsed() < Duration::from_secs(5), "killed, not waited for");
    }

    #[test]
    fn runnable_keeps_a_plain_entry() {
        let e = entry("[Desktop Entry]\nExec=a\n");
        assert_eq!(runnable(vec![e], &["reprise".to_string()], |_| true, |_| false).len(), 1);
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
        assert_eq!(runnable(vec![only_us], &["reprise".to_string()], |_| true, |_| false).len(), 1);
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
            runnable(vec![e.clone()], &["reprise".to_string()], |_| false, |_| false).is_empty()
        );
        assert_eq!(
            runnable(vec![e], &["reprise".to_string()], |p| p == "missing", |_| false).len(),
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
        assert_eq!(to_launch(&run, &display, Some("7")).len(), 1, "session 3's agent");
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
                listings.borrow_mut().next().expect("one listing more than expected")
            };
            launch_left(&run, after_crash, None, list, Duration::ZERO, |e| {
                got.borrow_mut().push(e.id.clone())
            });
            got.into_inner()
        };
        assert_eq!(launched(false, vec![]), ["syncthing", "a"], "a login lists nothing");
        assert_eq!(
            launched(true, vec![vec![scope.clone()], vec![]]),
            ["(list)", "a", "(list)", "syncthing"],
            "the scope went during the grace"
        );
        assert_eq!(
            launched(true, vec![vec![scope.clone()], vec![scope]]),
            ["(list)", "a", "(list)"],
            "the scope still runs"
        );
        assert_eq!(
            launched(true, vec![vec![]]),
            ["(list)", "syncthing", "a"],
            "no scope, no second listing"
        );
    }

    fn helper(id: &str) -> Entry {
        reprisefs::autostart::parse(id, "[Desktop Entry]\nExec=reprise-sound --tray\n", false)
            .unwrap()
    }

    fn killed(pid: u32) -> Ended {
        Ended { pid, clean: false, code: None, signal: None }
    }

    #[test]
    fn a_last_session_that_does_not_end_holds_the_entries_back_only_so_long() {
        static STARTED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.helpers.reread = |_| vec![helper("reprise-sound")];
        h.state.helpers.start = |_, _, _| {
            STARTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            None
        };
        let stuck = std::thread::spawn(|| {
            loop {
                std::thread::park();
            }
        });
        start_within(&mut h.state, stuck, Duration::from_millis(20), false);
        h.until("the restore", |s| s.session.started || s.session.held.is_some());
        assert_eq!(STARTED.load(std::sync::atomic::Ordering::SeqCst), 1);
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
        h.state.helpers.watch(42, entry("[Desktop Entry]\nExec=a\n"));
        helpers_ended(&mut h.state, &[killed(41), killed(42)]);
        assert!(crate::spawn::recorded().is_empty(), "not at once");
        h.until("the restart", |_| !crate::spawn::recorded().is_empty());
        assert_eq!(crate::spawn::recorded(), ["reprise-sound"], "only the helper");
        // The recorded start's pid is 0.
        helpers_ended(&mut h.state, &[Ended { pid: 0, clean: true, code: Some(0), signal: None }]);
        helpers_ended(&mut h.state, &[killed(0)]);
        h.run_for(RESTART_DELAY.as_millis() as u64 + 200);
        assert_eq!(crate::spawn::recorded().len(), 1, "it quit, nothing to start");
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

    /// A start that blocks until `go`, then answers [`HELD_PID`].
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

    /// The watched sound tray, pid 41, was killed; `start` starts it again.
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
        h.state.helpers.running.iter().map(|(pid, _)| *pid).collect()
    }

    #[test]
    fn a_restart_starts_its_helper_off_the_loop_and_watches_it_in_the_answer() {
        static HELD: Held = Held::new();
        let mut h = restarting(|_, _, _| HELD.start());
        h.until("the start begins", |_| HELD.began());
        assert_ne!(
            *HELD.on.lock().unwrap(),
            Some(std::thread::current().id()),
            "the start runs off the loop"
        );
        h.wait_out(50);
        assert!(watched(&h).is_empty(), "nothing watched while the start runs");
        HELD.let_go();
        h.until("the watch", |s| !s.helpers.running.is_empty());
        assert_eq!(watched(&h), [HELD_PID]);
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
        assert!(h.state.helpers.early.is_empty(), "no ends kept once the starts answered");
    }

    #[test]
    fn a_helper_that_ends_before_the_login_job_watches_it_is_still_seen() {
        let mut helpers = Helpers::default();
        let token = helpers.begin_start();
        assert_eq!(helpers.ended(killed(7), Instant::now()), None);
        let early = helpers.started(token, vec![(7, helper("reprise-sound"))]);
        assert_eq!(early, [killed(7)]);
        assert!(helpers.ended(killed(7), Instant::now()).is_some());
        assert_eq!(helpers.ended(killed(8), Instant::now()), None);
        assert!(helpers.early.is_empty(), "kept only while the job runs");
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
        assert!(end(2, Duration::from_secs(1)), "a second end inside the limit");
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
