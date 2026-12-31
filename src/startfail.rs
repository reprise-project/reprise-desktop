//! The box for a program that the user started and that ended with an error right after, without a
//! window, and the notice for one that crashed with a window open, reopened at log-on too
//! ([`Launch::tells`]).

use crate::activation::LOGIN_TURNS;
use crate::compositor::State;
use crate::dialog::Dialog;
use crate::notifyview::{Own, OwnAction};
use crate::spawn::{Ended, Launch};
use crate::window::WindowId;
use reprisebus::mutex::lock;
use reprisefs::apps::{AppId, DesktopId};
use reprisefs::props::Opening;
use reprisekit::tr;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// An end this soon after the start counts as not having started, and a crash this soon after a
/// close as the quit it asked for.
const SOON: Duration = Duration::from_secs(10);

/// Lines of the program's output in the box, and characters of each.
const LINES: usize = 8;
const LINE_MAX: usize = 200;

/// What a program left running may end this long after the start: Wine's loader exits with an error
/// once it started its program, and Wine's services outlive one that failed.
const LEFT: Duration = Duration::from_secs(20);

/// Between two looks at what is left running.
const LOOK: Duration = Duration::from_millis(500);

/// For the journal's answer.
const READ_LIMIT: Duration = Duration::from_secs(2);

/// More than 40 lines of 48 KiB, which journald cuts a line at, as JSON.
const READ_MOST: u64 = 16 << 20;
/// Bytes of the journal's answer that count.
const KEPT: usize = 64 * 1024;

/// pkexec's exit code once its password prompt is cancelled.
const CANCELLED: i32 = 126;

/// `xdg-open`'s exit code when it knows no program for its address.
const NO_OPENER: i32 = 3;

/// The exit code of a Rust program that panicked.
const PANICKED: i32 = 101;

/// What the user is told of a start.
#[derive(Clone, Debug)]
pub struct Told {
    pub name: String,
    /// What Start Again does.
    pub again: OwnAction,
}

impl Told {
    /// Of a start of the program file `path`.
    pub(crate) fn file(path: &Path) -> Told {
        Told { name: file_name(path.as_os_str()), again: OwnAction::Open(path.to_path_buf()) }
    }

    /// The file name of the program Start Again runs.
    fn program(&self) -> Option<OsString> {
        match &self.again {
            OwnAction::Start(o) => Some(Path::new(o.argv.first()?).file_name()?.to_owned()),
            _ => None,
        }
    }

    /// The address that no program opens, when it ended with `code`.
    fn unopened(&self, code: Option<i32>) -> Option<String> {
        let OwnAction::Start(o) = &self.again else {
            return None;
        };
        let none = code == Some(NO_OPENER) && self.program()? == "xdg-open";
        o.argv.get(1).filter(|_| none).map(|a| a.to_string_lossy().into_owned())
    }
}

fn file_name(program: &OsStr) -> String {
    let file = Path::new(program).file_name().unwrap_or_default();
    crate::dialog::shown_program(&reprisefs::apps::shown_value(&file.to_string_lossy()))
}

/// A window that is open, or went as its process died.
#[derive(Clone, Debug)]
struct Open {
    window: WindowId,
    close_asked: Option<Instant>,
}

#[derive(Clone, Debug)]
struct Watched {
    pid: u32,
    told: Told,
    /// Its output's journal identifier, which is its app id.
    logs: Option<String>,
    /// Its app scope's cgroup, which holds every process it started.
    scope: Option<PathBuf>,
    at: Instant,
    since: SystemTime,
    /// The user's turn count at the start.
    turns: u64,
    shown: bool,
    windows: Vec<Open>,
    /// Its exit code, once it failed.
    code: Option<i32>,
}

impl Watched {
    /// Whether `end` is a fault of its program: a signal, which Flatpak's launcher passes on as an
    /// exit code, or a panic of one of Reprise's.
    fn faulted(&self, end: &Ended) -> bool {
        end.crashed()
            || self.told.program().zip(end.code).is_some_and(|(program, code)| {
                program == "flatpak" && crate::spawn::is_fault(code - 128)
                    || code == PANICKED
                        && reprisefs::multicall::PROGRAMS.iter().any(|p| program == *p)
            })
    }
}

static WATCHED: Mutex<Vec<Watched>> = Mutex::new(Vec::new());

/// `logs` is the output's journal identifier. Call it before the child can be reaped.
pub fn watch(pid: u32, launch: Option<&Launch>, logs: Option<&str>) {
    let Some((told, turns)) = launch.and_then(|l| Some((l.tells.clone()?, l.turns))) else {
        return;
    };
    lock(&WATCHED).push(Watched {
        pid,
        told,
        logs: logs.map(str::to_string),
        scope: None,
        at: Instant::now(),
        since: SystemTime::now(),
        turns,
        shown: false,
        windows: Vec::new(),
        code: None,
    });
}

/// Process `pid` mapped `window`, None for a layer surface: the start it comes from showed itself.
pub fn showed(pid: i32, window: Option<WindowId>) {
    if lock(&WATCHED).is_empty() {
        return;
    }
    let (lineage, session) = crate::mapfocus::lineage(pid);
    for w in lock(&WATCHED).iter_mut() {
        if i32::try_from(w.pid).is_ok_and(|p| lineage.contains(&p) || session == Some(p)) {
            w.shown = true;
            w.windows.extend(window.map(|window| Open { window, close_asked: None }));
        }
    }
}

pub fn close_asked(window: WindowId) {
    for open in lock(&WATCHED).iter_mut().flat_map(|w| &mut w.windows) {
        if open.window == window {
            open.close_asked = Some(Instant::now());
        }
    }
}

/// Its process, which still runs, closed `window`.
pub fn closed(window: WindowId) {
    for w in lock(&WATCHED).iter_mut() {
        w.windows.retain(|open| open.window != window);
    }
}

/// A child keeps its cgroup until it is reaped, so its scope is noted here.
pub fn before_reap(pid: i32) {
    let mut watched = lock(&WATCHED);
    if let Some(w) = watched.iter_mut().find(|w| !w.shown && i32::try_from(w.pid) == Ok(pid)) {
        let cgroup = std::fs::read_to_string(format!("/proc/{pid}/cgroup"));
        w.scope = cgroup.ok().and_then(|c| scope_of(&c));
    }
}

/// None for a cgroup that is gone or no app scope.
pub fn scope_of(cgroup: &str) -> Option<PathBuf> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::/"))?;
    let name = path.rsplit('/').next()?;
    (name.starts_with("app-") && name.ends_with(".scope"))
        .then(|| Path::new("/sys/fs/cgroup").join(path))
}

/// The starts among `ended` that crashed with a window open. Many programs crash as they quit.
fn crashed(watched: &[Watched], ended: &[Ended], now: Instant) -> Vec<Told> {
    let quits = |open: &Open| open.close_asked.is_some_and(|at| now.duration_since(at) < SOON);
    (watched.iter())
        .filter(|w| ended.iter().any(|e| e.pid == w.pid && w.faulted(e)))
        .filter(|w| !w.windows.iter().all(quits))
        .map(|w| w.told.clone())
        .collect()
}

/// Takes the watched starts among `ended`; returns those that failed.
fn failed(watched: &mut Vec<Watched>, ended: &[Ended], now: Instant) -> Vec<Watched> {
    let end = |w: &Watched| ended.iter().find(|e| e.pid == w.pid);
    let failed = (watched.iter())
        .filter(|w| {
            end(w).is_some_and(|e| e.crashed() || e.code.is_some_and(|c| c != 0 && c != CANCELLED))
        })
        .filter(|w| !w.shown && w.turns != LOGIN_TURNS && now.duration_since(w.at) < SOON)
        .map(|w| Watched { code: end(w).and_then(|e| e.code), ..w.clone() })
        .collect();
    watched.retain(|w| end(w).is_none());
    failed
}

/// As the dynamic loader or an AppImage words it.
fn missing_library(line: &str) -> Option<&str> {
    let name = match line.split_once("error while loading shared libraries: ") {
        Some((_, rest)) => {
            rest.split_once(": cannot open shared object file").map(|(name, _)| name)
        }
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

/// The box's title and text for the start of `told`, which ended with `code`. Blocks on `output`.
fn told_box(told: &Told, code: Option<i32>, output: impl FnOnce() -> String) -> (String, String) {
    let Some(address) = told.unopened(code) else {
        return (told.name.clone(), text(&told.name, &output()));
    };
    if address.starts_with("http://") || address.starts_with("https://") {
        return (tr!("start-no-browser-title"), tr!("start-no-browser"));
    }
    let shown = reprisefs::names::shown_line(&address, LINE_MAX);
    let text = tr!("dlg-run-no-opener", address = shown.as_str());
    (shown, text)
}

fn text(name: &str, output: &str) -> String {
    let shown = |line: &str| reprisefs::names::shown_line(line, LINE_MAX);
    if let Some(library) = output.lines().find_map(missing_library) {
        return tr!("start-failed-library", name = name, library = shown(library));
    }
    let last = || {
        let lines = output.lines().map(str::trim).filter(|l| !l.is_empty()).map(shown);
        let mut last: Vec<_> = lines.rev().take(LINES).collect();
        last.reverse();
        (!last.is_empty()).then(|| last.join("\n"))
    };
    match panic_message(output).map(shown).or_else(last) {
        Some(lines) => tr!("start-failed-said", name = name, lines = lines),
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
    let uid = rustix::process::getuid().as_raw();
    let mut journal = std::process::Command::new("journalctl");
    // Newest first, so a cut at `KEPT` drops the oldest.
    journal
        .args(["--quiet", "--reverse", "--lines=40"])
        .args(reprisefs::journal::OUTPUT_ARGS)
        .arg(format!("--since=@{}", since.as_secs()))
        .arg(format!("SYSLOG_IDENTIFIER={logs}"))
        .arg(format!("_UID={uid}"));
    let scope = w.scope.as_deref().and_then(|s| s.file_name()?.to_str());
    let journal = journal.stdin(Stdio::null()).stdout(Stdio::piped());
    match reprisefs::subprocess::run_capped(journal, READ_LIMIT, READ_MOST) {
        Ok(ran) => {
            let kept = ran.stdout.floor_char_boundary(KEPT);
            reprisefs::journal::output(&ran.stdout[..kept], scope)
        }
        Err(e) => {
            log::warn!("the last lines of {logs}: {e}");
            String::new()
        }
    }
}

impl State {
    pub fn starts_ended(&mut self, ended: &[Ended]) {
        let now = Instant::now();
        let (crashed, failed) = {
            let mut watched = lock(&WATCHED);
            (crashed(&watched, ended, now), failed(&mut watched, ended, now))
        };
        for w in failed {
            self.start_failed(w);
        }
        if self.ending.is_none() {
            for told in crashed {
                self.tell_crashed(told);
            }
        }
    }

    fn tell_crashed(&mut self, told: Told) {
        let summary = tr!("start-crashed", name = told.name);
        let default = crate::tray::notify::DEFAULT_ACTION.to_string();
        let actions = vec![
            (default, String::new(), told.again.clone()),
            ("again".to_string(), tr!("start-again"), told.again),
        ];
        crate::notifyview::notice_with_actions(self, Own::Crashed, &summary, "", actions);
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
                crate::timers::once(&self.handle, LOOK, move |state| state.start_failed(w));
            }
            return;
        }
        self.spawn_job(move || {
            let (title, text) = told_box(&w.told, w.code, || output_of(&w));
            Box::new(move |state: &mut State| state.tell_start_failed(&title, text, w.turns))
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
        if layers.any(|l| self.surface_pid(l.wl()).is_some_and(|p| left.contains(&(p as u32)))) {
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

    /// Start Again leaves out what may delete files: the rest of `cmd` after a program or address.
    /// None without a desktop entry, and for an interpreter, whose entry is another program's.
    pub(crate) fn told_of_line(&self, cmd: &str, app: &AppId) -> Option<Told> {
        use reprisefs::apps::{entry_for_app_id, exec_argv, typed_path, wraps};
        let program = crate::spawn::line_program(cmd)?;
        // It ends with an error where no program opens the address.
        if program != "xdg-open" {
            entry_for_app_id(&self.app_index, app, |_| true).filter(|_| !wraps(&program))?;
        }
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let words = exec_argv(cmd);
        let path = words.first().and_then(|word| typed_path(word, home.as_deref()));
        let address = words.get(1).filter(|_| program == "xdg-open").map(OsString::from);
        let program = path.map_or_else(|| program.into(), PathBuf::into_os_string);
        let argv: Vec<_> = [program].into_iter().chain(address).collect();
        Some(self.told(Some(app), &argv, None))
    }

    /// Of a start of `argv` in `dir`. The entry of `app` starts again without a file, any other
    /// program as it was started.
    pub(crate) fn told(&self, app: Option<&AppId>, argv: &[OsString], dir: Option<&Path>) -> Told {
        let entry =
            app.and_then(|a| reprisefs::apps::entry_for_app_id(&self.app_index, a, |_| true));
        let bare = entry.and_then(|e| {
            let own = reprisefs::apps::launch_argv(e, &self.config.terminal).ok()?;
            // A path other than the entry's may be another build of its program.
            let same = argv.first() == own.first() || !argv.first()?.as_bytes().contains(&b'/');
            same.then(|| Opening::of(e, own))
        });
        let again = bare.unwrap_or_else(|| Opening {
            argv: argv.to_vec(),
            app: app.and_then(|a| DesktopId::named(a.as_str())),
            dir: dir.map(Path::to_path_buf),
        });
        Told {
            name: match entry {
                Some(e) => crate::dialog::shown_program(&e.name),
                None => file_name(argv.first().map_or(OsStr::new(""), OsString::as_os_str)),
            },
            again: OwnAction::Start(again),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Child;

    fn watched(pid: u32, at: Instant) -> Watched {
        Watched {
            pid,
            told: Told::file(Path::new("Tool")),
            logs: None,
            scope: None,
            at,
            since: SystemTime::now(),
            turns: 1,
            shown: false,
            windows: Vec::new(),
            code: None,
        }
    }

    fn exited(pid: u32, code: i32) -> Ended {
        Ended { pid, clean: code == 0, code: Some(code), signal: None }
    }

    fn killed(pid: u32, signal: i32) -> Ended {
        Ended { pid, clean: false, code: None, signal: Some(signal) }
    }

    fn start(pid: u32, name: &str, turns: u64) {
        let mut launch = Launch::bare(turns);
        launch.tells = Some(Told::file(Path::new(name)));
        crate::mapfocus::grant_on(pid as i32, turns, None, None, None);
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
            Watched { turns: LOGIN_TURNS, ..watched(10, now) },
        ];
        let ended = [
            exited(1, 127),
            killed(2, libc::SIGTERM),
            killed(7, libc::SIGSEGV),
            killed(8, libc::SIGSEGV),
            exited(3, 1),
            exited(5, 0),
            exited(6, CANCELLED),
            exited(9, 1),
            exited(10, 1),
        ];
        let pids = |v: &[Watched]| v.iter().map(|w| w.pid).collect::<Vec<_>>();
        assert_eq!(pids(&failed(&mut all, &ended, now)), [1, 7]);
        assert_eq!(pids(&all), [4], "the ended ones are dropped");
    }

    #[test]
    fn a_fault_with_a_window_open_is_a_crash() {
        let now = Instant::now();
        let ran = |program: &str| {
            let argv = vec![OsString::from(program), "/t/a.txt".into()];
            let again = OwnAction::Start(Opening { argv, app: None, dir: None });
            Told { name: "Tool".into(), again }
        };
        let open = |close_asked| Open { window: WindowId::next(), close_asked };
        let (tool, paint, flatpak) = (ran("tool"), ran("/usr/bin/reprise-paint"), ran("flatpak"));
        let shown = vec![open(None)];
        let late = now.checked_sub(SOON).unwrap();
        for (told, windows, end, crash) in [
            (&tool, shown.clone(), killed(1, libc::SIGSEGV), true),
            (&tool, shown.clone(), killed(1, libc::SIGKILL), false),
            (&tool, shown.clone(), exited(1, 128 + libc::SIGSEGV), false),
            (&tool, shown.clone(), exited(1, PANICKED), false),
            (&paint, shown.clone(), exited(1, PANICKED), true),
            (&paint, shown.clone(), exited(1, 1), false),
            (&flatpak, shown.clone(), exited(1, 128 + libc::SIGSEGV), true),
            (&flatpak, shown.clone(), exited(1, 128 + libc::SIGTERM), false),
            (&tool, vec![], killed(1, libc::SIGSEGV), false),
            (&tool, vec![open(Some(now))], killed(1, libc::SIGSEGV), false),
            (&tool, vec![open(Some(now)), open(None)], killed(1, libc::SIGSEGV), true),
            (&tool, vec![open(Some(late))], killed(1, libc::SIGSEGV), true),
        ] {
            let w = Watched { told: told.clone(), windows: windows.clone(), ..watched(1, late) };
            let row = format!("{told:?} {windows:?} {end:?}");
            assert_eq!(crashed(&[w], &[end], now).len(), usize::from(crash), "{row}");
        }
    }

    fn sleeping() -> Child {
        std::process::Command::new("sleep").arg("60").spawn().unwrap()
    }

    fn end(program: &mut Child) {
        program.kill().unwrap();
        program.wait().unwrap();
    }

    #[test]
    fn an_x11_window_that_goes_while_its_program_ends_was_open_at_the_crash() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        for ends in [false, true] {
            let mut program = sleeping();
            let pid = program.id();
            start(pid, "Tool", 1);
            let w = h.map_x11(&x, "tool", 300, 200);
            showed(pid as i32, Some(w));
            if ends {
                program.kill().unwrap();
                reprisebus::testbus::until("it ends", || crate::hang::dying(pid as i32));
            }
            // A pidfd that is not ready yet, as that of a program still closing its files.
            let pidfd = crate::hang::process_pidfd(std::process::id() as i32).unwrap();
            let win = h.state.win_mut(w).unwrap();
            (win.x11_pid, win.x11_pidfd) = (Some(pid as i32), Some(pidfd));
            h.hide_x11(&x, w);
            h.state.starts_ended(&[killed(pid, libc::SIGABRT)]);
            assert_eq!(crate::notifyview::last_own_text(&h.state).is_some(), ends, "ends: {ends}");
            end(&mut program);
        }
    }

    #[test]
    fn a_program_that_crashes_with_a_window_open_is_offered_again() {
        use crate::harness::{Harness, TestClient, Toplevel};
        const PID: i32 = 172_000_051;
        let notice = (tr!("start-crashed", name = "Tool"), String::new());
        type Act = fn(&mut Harness, &mut TestClient, Toplevel, &mut Child);
        const REOPENED: &str = "nothing, after the log-on reopened it";
        let acts: [(&str, Act, bool); 6] = [
            ("nothing before", |_, _, _, _| {}, true),
            (REOPENED, |_, _, _, _| {}, true),
            ("the user closes its window", |h, _, t, _| h.state.close(t.id), false),
            ("it closes its window", |h, c, t, _| (c.destroy(t), h.roundtrip(c)).1, false),
            (
                "it closes its window and has ended before that is read",
                |h, c, t, p| {
                    c.destroy(t);
                    end(p);
                    h.roundtrip(c);
                },
                false,
            ),
            (
                "a log off",
                |h, _, _, _| {
                    use crate::{lockview::Origin, sessionend::begin};
                    use reprisekit::controls::endsession::Goal;
                    begin(&mut h.state, Goal::LogOff, None, Origin::Desktop);
                    assert!(h.state.ending.is_some());
                },
                false,
            ),
        ];
        for (case, act, tells) in acts {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            let entry = crate::harness::app("tool.desktop", "Tool", "tool %f");
            h.state.app_index = vec![entry.clone()];
            crate::spawn::record_as(PID);
            let (argv, app) = (["tool", "/t/a.txt"], entry.id.app_id());
            if case == REOPENED {
                let (argv, login) = (argv.map(OsString::from), Launch::at_login());
                h.state.spawn_in_folder(&argv, Some(&app), None, &login, |_, _| {});
            } else {
                h.state.spawn_app_activated(&argv, &app, None);
            }
            let mut program = sleeping();
            let pidfd = crate::hang::process_pidfd(program.id() as i32).unwrap();
            let mut c = h.connect_held(PID, pidfd);
            let t = h.map_toplevel(&mut c, "tool", 300, 200);
            act(&mut h, &mut c, t, &mut program);
            end(&mut program);
            drop(c);
            h.until("its window goes", |s| s.win(t.id).is_none());
            h.state.starts_ended(&[killed(PID as u32, libc::SIGSEGV)]);
            let said = crate::notifyview::last_own_text(&h.state);
            assert_eq!(said, tells.then(|| notice.clone()), "{case}");
            if tells {
                let id = crate::notifyview::last_own(&h.state);
                crate::spawn::record();
                crate::notifyview::invoke(&mut h.state, id, "again");
                assert_eq!(crate::spawn::recorded(), ["tool"]);
            }
        }
    }

    #[test]
    fn a_line_of_a_desktop_entrys_program_tells_and_starts_it_again_alone() {
        const PID: i32 = 172_000_052;
        let mut h = crate::harness::Harness::new();
        h.state.app_index = vec![
            crate::harness::app("tool.desktop", "Tool", "tool %f"),
            crate::harness::app("other.desktop", "Other", "python3 /opt/other.py"),
        ];
        let own = Path::new(&std::env::var_os("HOME").unwrap()).join("build/tool");
        for (line, again) in [
            ("tool -e 'rm -r /t/out; ./build'", Some("tool")),
            ("'/build/tool'", Some("/build/tool")),
            ("~/build/tool -x", own.to_str()),
            ("missing -x", None),
            ("python3 mine.py", None),
        ] {
            crate::spawn::record_as(PID);
            h.state.spawn_command_activated(line);
            let mut told = Vec::new();
            lock(&WATCHED).retain(|w| {
                let mine = w.pid == PID as u32;
                told.extend(mine.then(|| w.told.clone()));
                !mine
            });
            assert_eq!(told.len(), usize::from(again.is_some()), "{line}");
            for (told, again) in told.into_iter().zip(again) {
                assert_eq!(told.name, "Tool", "{line}");
                let app = DesktopId::named("tool");
                let opening = Opening { argv: vec![again.into()], app, dir: None };
                assert_eq!(told.again, OwnAction::Start(opening));
                h.state.tell_crashed(told);
                let id = crate::notifyview::last_own(&h.state);
                crate::spawn::record();
                crate::notifyview::invoke(&mut h.state, id, "again");
                assert_eq!(crate::spawn::recorded(), [again], "{line}");
            }
        }
    }

    #[test]
    fn start_again_leaves_out_the_file_of_a_desktop_entrys_program_only() {
        let mut h = crate::harness::Harness::new();
        h.state.app_index = vec![crate::harness::app("tool.desktop", "Tool", "tool -x %f")];
        let argv = |argv: &[&str]| argv.iter().map(OsString::from).collect::<Vec<_>>();
        let started = argv(&["tool", "-x", "/t/a.txt"]);
        let build = argv(&["/build/tool", "/t/a.txt"]);
        let dir = Some(Path::new("/t"));
        let kept = dir.map(Path::to_path_buf);
        for (app, started, name, again, kept) in [
            ("tool", &started, "Tool", argv(&["tool", "-x"]), None),
            ("other", &started, "tool", started.clone(), kept.clone()),
            ("tool", &build, "Tool", build.clone(), kept),
        ] {
            let told = h.state.told(AppId::new(app).as_ref(), started, dir);
            let app = DesktopId::named(app);
            assert_eq!(told.again, OwnAction::Start(Opening { argv: again, app, dir: kept }));
            assert_eq!(told.name, name);
        }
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
        let scope = crate::harness::scratch_dir("left-running");
        let procs = scope.join("cgroup.procs");
        std::fs::write(&procs, "172000099\n").unwrap();
        let w = Watched { scope: Some(scope), ..watched(172_000_021, Instant::now()) };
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
            h.until("it goes", |s| s.windows.is_empty() && s.layers_shell.surfaces.is_empty());
            h.state.starts_ended(&[exited(pid, 1)]);
            assert!(h.state.dialogs.views.is_empty(), "{name}");
        }
    }

    #[test]
    fn the_box_takes_the_keyboard_only_while_the_user_turned_to_nothing_else() {
        let (mut h, _c, editor) =
            crate::harness::Harness::new().screen_and_window("editor", 400, 300);
        // The click that starts it.
        h.state.turns.input_to(None);
        start(172_000_041, "Slow", h.state.turns.count());
        h.tap_key(30);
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
    fn an_address_that_no_program_opens_is_told_whatever_line_or_button_opened_it() {
        let steam = "steam://run/1";
        let (h, app) = (crate::harness::Harness::new(), AppId::new("xdg-open").unwrap());
        let said = || "no display".to_string();
        for (address, title, text) in [
            ("https://example.com/", "Web Browser", tr!("start-no-browser")),
            (steam, steam, tr!("dlg-run-no-opener", address = steam)),
        ] {
            let told = h.state.told_of_line(&format!("xdg-open {address}"), &app).unwrap();
            assert_eq!(told_box(&told, Some(NO_OPENER), said), (title.to_string(), text));
            let other = tr!("start-failed-said", name = "xdg-open", lines = "no display");
            assert_eq!(told_box(&told, Some(4), said), ("xdg-open".to_string(), other));
        }
        assert_eq!(told_box(&Told::file("/t/tool".as_ref()), Some(NO_OPENER), said).0, "tool");
        let ended =
            failed(&mut vec![watched(1, Instant::now())], &[exited(1, NO_OPENER)], Instant::now());
        assert_eq!(ended[0].code, Some(NO_OPENER));
    }

    #[test]
    fn a_start_no_user_made_is_not_watched() {
        watch(172_000_001, Some(&Launch::at_login()), None);
        watch(172_000_002, None, None);
        let mut launch = Launch::bare(1);
        launch.tells = Some(Told::file(Path::new("Tool")));
        watch(172_000_003, Some(&launch), Some("tool"));
        let mine = |w: &&Watched| (172_000_001..=172_000_003).contains(&w.pid);
        let pids: Vec<u32> = lock(&WATCHED).iter().filter(mine).map(|w| w.pid).collect();
        assert_eq!(pids, [172_000_003]);
    }

    #[test]
    fn the_box_names_a_missing_library_else_the_last_lines() {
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
            text("Tool", "1\n2\n3\n\n4\n5\n 6\n7\n8\nno C:\\display\u{1b}[0m\u{202e}\n\n"),
            "Tool ended with an error right after it started:\n\n\
             2\n3\n4\n5\n6\n7\n8\nno C:\\display[0m"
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
        assert_eq!(text("Tool", ""), "Tool ended with an error right after it started.");
    }

    #[test]
    fn a_second_failed_start_waits_for_no_second_box() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let fail = |h: &mut crate::harness::Harness, pid: u32, name: &str| {
            start(pid, name, 1);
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
