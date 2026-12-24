//! The box for a program that ended with an error right after its start and showed no window. Only
//! starts the user made say so ([`Launch::tells`]).

use crate::compositor::State;
use crate::dialog::Dialog;
use crate::spawn::{Ended, Launch};
use reprisebus::mutex::lock;
use reprisekit::tr;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// An end this soon after the start counts as not having started.
const SOON: Duration = Duration::from_secs(10);

/// Characters of the program's output in the box.
const LINE_MAX: usize = 200;

/// What a program left running may end this long after the start: Wine's loader exits with an error
/// once it started its program, and Wine's services outlive one that failed.
const LEFT: Duration = Duration::from_secs(20);

/// Between two looks at what is left running.
const LOOK: Duration = Duration::from_millis(500);

/// For the journal's answer.
const READ_LIMIT: Duration = Duration::from_secs(2);

/// Bytes of the journal's answer.
const READ_MOST: u64 = 64 * 1024;

/// pkexec's exit code once its password prompt is cancelled.
const CANCELLED: i32 = 126;

#[derive(Clone, Debug)]
struct Watched {
    pid: u32,
    /// For the box.
    name: String,
    /// Its output's journal identifier, which is its app id.
    logs: Option<String>,
    /// Its app scope's cgroup, which holds every process it started.
    scope: Option<PathBuf>,
    at: Instant,
    since: SystemTime,
    /// The user's turn count at the start.
    turns: u64,
}

static WATCHED: Mutex<Vec<Watched>> = Mutex::new(Vec::new());

/// `logs` is the output's journal identifier. Call it before the child can be reaped.
pub fn watch(pid: u32, launch: Option<&Launch>, logs: Option<&str>) {
    let Some((name, turns)) = launch.and_then(|l| Some((l.tells.clone()?, l.turns))) else {
        return;
    };
    let mut watched = lock(&WATCHED);
    let at = Instant::now();
    watched.retain(|w| at.duration_since(w.at) < SOON);
    watched.push(Watched {
        pid,
        name,
        logs: logs.map(str::to_string),
        scope: None,
        at,
        since: SystemTime::now(),
        turns,
    });
}

/// Process `pid` mapped a window or a layer surface: the start it comes from showed itself, however
/// it ends.
pub fn showed(pid: i32) {
    if lock(&WATCHED).is_empty() {
        return;
    }
    let (lineage, session) = crate::mapfocus::lineage(pid);
    lock(&WATCHED).retain(|w| {
        let start = i32::try_from(w.pid).ok();
        start.is_none_or(|p| !lineage.contains(&p) && session != Some(p))
    });
}

/// A child keeps its cgroup until it is reaped, so its scope is noted here.
pub fn before_reap(pid: i32) {
    if let Some(w) = (lock(&WATCHED).iter_mut()).find(|w| i32::try_from(w.pid) == Ok(pid)) {
        let cgroup = std::fs::read_to_string(format!("/proc/{pid}/cgroup"));
        w.scope = cgroup.ok().and_then(|c| scope_of(&c));
    }
}

/// None for a cgroup that is gone or no app scope.
fn scope_of(cgroup: &str) -> Option<PathBuf> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::/"))?;
    let name = path.rsplit('/').next()?;
    (name.starts_with("app-") && name.ends_with(".scope"))
        .then(|| Path::new("/sys/fs/cgroup").join(path))
}

/// Takes the watched starts among `ended`; returns those that failed.
fn failed(watched: &mut Vec<Watched>, ended: &[Ended], now: Instant) -> Vec<Watched> {
    let end = |w: &Watched| ended.iter().find(|e| e.pid == w.pid);
    let failed = (watched.iter())
        .filter(|w| {
            end(w).is_some_and(|e| e.crashed() || e.code.is_some_and(|c| c != 0 && c != CANCELLED))
        })
        .filter(|w| now.duration_since(w.at) < SOON)
        .cloned()
        .collect();
    watched.retain(|w| end(w).is_none());
    failed
}

/// As the dynamic loader or an AppImage words it.
fn missing_library(line: &str) -> Option<&str> {
    let name = match line.split_once("error while loading shared libraries: ") {
        Some((_, rest)) => rest
            .split_once(": cannot open shared object file")
            .map(|(name, _)| name),
        None => line
            .strip_prefix("dlopen(): error loading ")
            .and_then(|rest| rest.split_whitespace().next()),
    }?;
    let name = name.trim_end_matches([':', ',']);
    (name.starts_with("lib") && name.contains(".so")).then_some(name)
}

/// What a Rust program panicked with: the line under the panic's place, or before Rust 1.73 in
/// quotes ahead of it.
fn panic_message(output: &str) -> Option<&str> {
    let mut lines = output.lines().map(str::trim);
    let (_, at) = lines.find_map(|l| l.split_once("panicked at "))?;
    match at.strip_prefix('\'') {
        Some(said) => Some(said.rsplit_once("', ").map_or(said, |(said, _)| said)),
        None => lines.find(|l| !l.is_empty()),
    }
}

fn text(name: &str, output: &str) -> String {
    let shown = |line: &str| reprisefs::names::shown_line(line, LINE_MAX);
    if let Some(library) = output.lines().find_map(missing_library) {
        return tr!(
            "start-failed-library",
            name = name,
            library = shown(library)
        );
    }
    let last = || output.lines().map(str::trim).rfind(|l| !l.is_empty());
    match panic_message(output).or_else(last) {
        Some(line) => tr!("start-failed-said", name = name, line = shown(line)),
        None => tr!("start-failed", name = name),
    }
}

/// The last lines `w` wrote. Blocks.
fn output_of(w: &Watched) -> String {
    let (Some(logs), true) = (&w.logs, crate::journal::on()) else {
        return String::new();
    };
    // A line reaches the journal shortly after it was written.
    std::thread::sleep(Duration::from_millis(200));
    let since = w.since.duration_since(UNIX_EPOCH).unwrap_or_default();
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    let mut journal = std::process::Command::new("journalctl");
    // Newest first, so a cut at `READ_MOST` drops the oldest.
    journal
        .args(["--quiet", "--reverse", "--lines=40"])
        .args(reprisefs::journal::OUTPUT_ARGS)
        .arg(format!("--since=@{}", since.as_secs()))
        .arg(format!("SYSLOG_IDENTIFIER={logs}"))
        .arg(format!("_UID={uid}"));
    let scope = w.scope.as_deref().and_then(|s| s.file_name()?.to_str());
    match crate::autostart::output_within(&mut journal, READ_LIMIT, READ_MOST) {
        Ok(out) => reprisefs::journal::output(&String::from_utf8_lossy(&out), scope),
        Err(e) => {
            log::warn!("the last lines of {logs}: {e}");
            String::new()
        }
    }
}

impl State {
    pub fn starts_ended(&mut self, ended: &[Ended]) {
        let failed = failed(&mut lock(&WATCHED), ended, Instant::now());
        for w in failed {
            self.start_failed(w);
        }
    }

    /// Tells once nothing `w` started runs, unless its program shows something, as one it handed
    /// over to does, or such a box is up.
    fn start_failed(&mut self, w: Watched) {
        let left = (w.scope.as_deref()).map_or_else(Vec::new, crate::spawn::cgroup_tree_procs);
        if self.shows(&w, &left) {
            return;
        }
        if !left.is_empty() {
            if w.at.elapsed() < LEFT {
                let look = Timer::from_duration(LOOK);
                let again = self.handle.insert_source(look, move |_, _, state| {
                    state.start_failed(w.clone());
                    TimeoutAction::Drop
                });
                if let Err(e) = again {
                    log::warn!("no timer for a failed start: {}", e.error);
                }
            }
            return;
        }
        self.spawn_job(move || {
            let text = text(&w.name, &output_of(&w));
            Box::new(move |state: &mut State| state.tell_start_failed(&w.name, text, w.turns))
        });
    }

    /// Nothing while such a box is up. Behind the windows once the user turned from `turns`.
    pub(crate) fn tell_start_failed(&mut self, name: &str, text: String, turns: u64) {
        let up = self.dialogs.start_failed;
        if up.is_some_and(|id| self.dialog_index(id).is_some()) {
            return;
        }
        let d = Dialog::error(name, text);
        self.dialogs.start_failed = match self.turns.count() == turns {
            true => self.open_dialog_id(d),
            false => self.open_dialog_behind(d),
        };
    }

    /// `left` are the processes it left running.
    fn shows(&self, w: &Watched, left: &[u32]) -> bool {
        let mut layers = (self.layers_shell.surfaces.iter()).filter(|l| l.mapped);
        if layers.any(|l| {
            self.surface_pid(l.wl())
                .is_some_and(|p| left.contains(&(p as u32)))
        }) {
            return true;
        }
        let app = w.logs.as_deref().and_then(|l| self.desktop_id_of(l));
        self.task_windows().into_iter().any(|id| {
            let pid = self.client_pid(id).and_then(|p| u32::try_from(p).ok());
            pid.is_some_and(|p| left.contains(&p))
                || app.is_some()
                    && (self.win(id)).and_then(|w| self.desktop_id_of(&w.app_id())) == app
        })
    }

    /// The name of `app`'s entry, else the program's file name.
    pub(crate) fn start_name(
        &self,
        app: Option<&reprisefs::apps::AppId>,
        argv: &[std::ffi::OsString],
    ) -> String {
        let name = app
            .and_then(|a| reprisefs::apps::entry_for_app_id(&self.app_index, a, |_| true))
            .map(|e| e.name.clone())
            .unwrap_or_else(|| {
                let program = argv.first().map(std::path::Path::new);
                let file = program.and_then(|p| p.file_name()).unwrap_or_default();
                reprisefs::apps::shown_value(&file.to_string_lossy())
            });
        crate::dialog::shown_program(&name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watched(pid: u32, at: Instant) -> Watched {
        Watched {
            pid,
            name: "Tool".into(),
            logs: None,
            scope: None,
            at,
            since: SystemTime::now(),
            turns: 0,
        }
    }

    fn exited(pid: u32, code: i32) -> Ended {
        Ended {
            pid,
            clean: code == 0,
            code: Some(code),
            signal: None,
        }
    }

    fn start(pid: u32, name: &str, turns: u64) {
        let mut launch = Launch::bare(turns);
        launch.tells = Some(name.into());
        crate::mapfocus::grant_on(pid as i32, turns, None, None);
        watch(pid, Some(&launch), None);
    }

    #[test]
    fn only_a_start_that_ends_soon_with_an_error_failed() {
        let now = Instant::now();
        let late = now.checked_sub(SOON).unwrap();
        let mut all = vec![
            watched(1, now),
            watched(2, now),
            watched(3, late),
            watched(4, now),
            watched(5, now),
            watched(6, now),
            watched(7, now),
            watched(8, late),
        ];
        let killed = |pid, signal| Ended {
            pid,
            clean: false,
            code: None,
            signal: Some(signal),
        };
        let ended = [
            exited(1, 127),
            killed(2, libc::SIGTERM),
            killed(7, libc::SIGSEGV),
            killed(8, libc::SIGSEGV),
            exited(3, 1),
            exited(5, 0),
            exited(6, CANCELLED),
            exited(9, 1),
        ];
        let pids = |v: &[Watched]| v.iter().map(|w| w.pid).collect::<Vec<_>>();
        assert_eq!(pids(&failed(&mut all, &ended, now)), [1, 7]);
        assert_eq!(pids(&all), [4], "the ended ones are dropped");
    }

    #[test]
    fn only_a_scope_of_its_own_holds_what_a_program_left_running() {
        let slice = "/user.slice/user-1000.slice/user@1000.service/app.slice";
        assert_eq!(
            scope_of(&format!("0::{slice}/app-reprise-wine-1.scope\n")),
            Some(format!("/sys/fs/cgroup{slice}/app-reprise-wine-1.scope").into())
        );
        for none in [
            "/user.slice/user-1000.slice/session-4.scope".to_string(),
            format!("{slice}/app-reprise-wine-1.scope (deleted)"),
        ] {
            assert_eq!(scope_of(&format!("0::{none}\n")), None, "{none}");
        }
    }

    #[test]
    fn a_start_that_left_a_process_running_is_told_once_that_ends() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let scope = crate::harness::scratch().join("left-running");
        std::fs::create_dir_all(&scope).unwrap();
        let procs = scope.join("cgroup.procs");
        std::fs::write(&procs, "172000099\n").unwrap();
        let w = Watched {
            scope: Some(scope),
            ..watched(172_000_021, Instant::now())
        };
        h.state.start_failed(w.clone());
        assert!(h.state.dialogs.views.is_empty(), "Wine's loader hands over");
        std::fs::write(&procs, "").unwrap();
        h.state.start_failed(w);
        assert_eq!(h.state.dialogs.views.len(), 1);
    }

    #[test]
    fn a_program_that_showed_a_window_or_a_layer_surface_gets_no_box() {
        use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let (foot, menu) = (172_000_031, 172_000_032);
        for (pid, name) in [(foot, "Foot"), (menu, "Menu")] {
            let turns = h.state.turns.count();
            start(pid, name, turns);
            let mut c = h.connect_as(pid as i32);
            if pid == foot {
                let w = h.map_toplevel(&mut c, "foot", 300, 200);
                assert_eq!(h.state.focused, Some(w.id), "its window took the start");
            } else {
                h.map_exclusive_layer(&mut c, Layer::Top);
            }
            drop(c);
            h.dispatch();
            assert!(h.state.windows.is_empty() && h.state.layers_shell.surfaces.is_empty());
            h.state.starts_ended(&[exited(pid, 1)]);
            assert!(h.state.dialogs.views.is_empty(), "{name}");
        }
    }

    #[test]
    fn the_box_takes_the_keyboard_only_while_the_user_turned_to_nothing_else() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let editor = h.map_toplevel(&mut c, "editor", 400, 300);
        start(172_000_041, "Slow", h.state.turns.count());
        h.key(30, true);
        h.key(30, false);
        h.state.starts_ended(&[exited(172_000_041, 1)]);
        assert_eq!(h.state.dialogs.views.len(), 1);
        assert!(!h.state.dialog_has_keyboard());
        assert_eq!(h.state.focused, Some(editor.id));

        // Below a box the user types in.
        h.state.close_all_dialogs();
        h.state.open_dialog(Dialog::error("Mine", "x".into()));
        let mine = h.state.active_dialog_id();
        start(172_000_042, "Slow", h.state.turns.count() + 1);
        h.state.starts_ended(&[exited(172_000_042, 1)]);
        assert_eq!(h.state.dialogs.views.len(), 2);
        assert_eq!(h.state.active_dialog_id(), mine);

        h.state.close_all_dialogs();
        start(172_000_043, "Soon", h.state.turns.count());
        h.state.starts_ended(&[exited(172_000_043, 1)]);
        assert!(h.state.dialog_has_keyboard());
    }

    #[test]
    fn a_start_no_user_made_is_not_watched() {
        watch(172_000_001, Some(&Launch::at_login()), None);
        watch(172_000_002, None, None);
        let mut launch = Launch::bare(1);
        launch.tells = Some("Tool".into());
        watch(172_000_003, Some(&launch), Some("tool"));
        let mine = |w: &&Watched| (172_000_001..=172_000_003).contains(&w.pid);
        let pids: Vec<u32> = lock(&WATCHED).iter().filter(mine).map(|w| w.pid).collect();
        assert_eq!(pids, [172_000_003]);
    }

    #[test]
    fn the_box_names_a_missing_library_else_the_last_line() {
        let appimage = "dlopen(): error loading libfuse.so.2\n\nAppImages require FUSE to run. \n\
                        See https://example.org/FUSE \nfor more information\n";
        assert_eq!(
            text("LocalSend", appimage),
            "LocalSend did not start: it needs libfuse.so.2, which is not installed."
        );
        let loader = "/opt/t/tool: error while loading shared libraries: libfoo.so.1: \
                      cannot open shared object file: No such file or directory\n";
        assert!(text("Tool", loader).contains("needs libfoo.so.1,"));
        assert_eq!(
            text("Tool", "starting\nno C:\\display\u{1b}[0m\u{202e}\n\n"),
            "Tool ended with an error right after it started:\n\nno C:\\display[0m"
        );
        assert_eq!(
            text("Tool", "error loading libtheme.so\n"),
            "Tool ended with an error right after it started:\n\nerror loading libtheme.so"
        );
        let place = "starting\n\nthread 'main' (71) panicked at src/main.rs:4:5:\nno display\n";
        let quoted = "starting\nthread 'main' panicked at 'no display', src/main.rs:4:5\n";
        let note =
            "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n";
        let frames = "stack backtrace:\n   0: std::panicking::begin_panic\n   1: tool::main\n";
        // Quoted by Rust 1.72.
        for (panic, after) in [(place, note), (place, frames), (quoted, note)] {
            assert_eq!(
                text("Tool", &format!("{panic}{after}")),
                "Tool ended with an error right after it started:\n\nno display"
            );
        }
        assert_eq!(
            text("Tool", ""),
            "Tool ended with an error right after it started."
        );
    }

    #[test]
    fn a_second_failed_start_waits_for_no_second_box() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let fail = |h: &mut crate::harness::Harness, pid: u32, name: &str| {
            start(pid, name, 0);
            h.state.starts_ended(&[exited(pid, 1)]);
        };
        fail(&mut h, 172_000_011, "One");
        fail(&mut h, 172_000_012, "Two");
        let titles = |h: &crate::harness::Harness| -> Vec<String> {
            let views = h.state.dialogs.views.iter();
            views.map(|v| v.dialog.title.clone()).collect()
        };
        assert_eq!(titles(&h), ["One"]);
        h.state.dismiss_dialog();
        fail(&mut h, 172_000_013, "Three");
        assert_eq!(titles(&h), ["Three"]);
    }
}
