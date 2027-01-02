//! Launch child processes with the compositor's display sockets exported.

use crate::compositor::State;
use crate::takeback::GivesWay;
use reprisebus::mutex::lock;
use reprisebus::units::{GRAPHICAL_SESSION, LOG_ON_TARGET, SESSION_TARGET};
use reprisefs::apps::{AppId, DesktopId};
use reprisexdg::worker::Worker;
use std::collections::{BTreeSet, HashSet};
use std::convert::Infallible;
use std::os::unix::process::CommandExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{LazyLock, Mutex};

/// Still to be reaped, by pid and log name. No `SIGCHLD`/`SIG_IGN` disposition instead: it survives
/// exec, and Xwayland waits on `xkbcomp`, which fails with `ECHILD` when children are auto-reaped.
static CHILDREN: Mutex<Vec<(libc::pid_t, String)>> = Mutex::new(Vec::new());

#[cfg(test)]
thread_local! {
    /// Set by [`record`]: this thread's starts, run in no process, and which are restored ones.
    static RECORDED: std::cell::RefCell<Option<Vec<(String, bool)>>> =
        const { std::cell::RefCell::new(None) };
    static RECORDED_PID: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    /// The children listed at each `SIGCHLD` raised on this thread.
    static LISTED_AT_RAISE: std::cell::RefCell<Vec<Vec<libc::pid_t>>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// Held by [`held_in_test`] instead of run.
    static USER_MANAGER: std::cell::RefCell<Vec<Vec<String>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// What this thread would have run since the last call. A worker thread's (`begin_session`'s,
/// takeback's) land in its own list.
#[cfg(test)]
pub fn user_manager_calls() -> Vec<Vec<String>> {
    USER_MANAGER.take()
}

/// On any thread of this process.
#[cfg(test)]
static REFUSED_USER_MANAGER: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[cfg(test)]
pub fn refused_user_manager() -> Vec<String> {
    lock(&REFUSED_USER_MANAGER).clone()
}

/// So no test reaches the machine's systemd user manager or bus activation environment.
#[cfg(test)]
fn held_in_test(argv: &[String]) -> bool {
    USER_MANAGER.with_borrow_mut(|c| c.push(argv.to_vec()));
    true
}

#[cfg(not(test))]
fn held_in_test(_: &[String]) -> bool {
    false
}

#[cfg(test)]
const USER_MANAGER_PROGRAMS: [&str; 4] =
    ["systemctl", "systemd-run", "loginctl", "dbus-update-activation-environment"];

/// Looks at every word, so no wrapper (`env`, `setsid`, `sh -c`, `xterm -e`) gets one past.
#[cfg(test)]
fn reaches_user_manager(c: &std::process::Command) -> bool {
    let named =
        |w: &str| (w.rsplit('/').next()).is_some_and(|n| USER_MANAGER_PROGRAMS.contains(&n));
    (std::iter::once(c.get_program()).chain(c.get_args())).any(|a| {
        (a.to_string_lossy())
            .split(|ch: char| ch.is_whitespace() || ";&|()<>{}'\"`$=".contains(ch))
            .any(named)
    })
}

/// The guard under every spawn: panics on a user manager command that [`held_in_test`] did not
/// hold. The list fails the next dropped harness when the panic was a worker thread's.
#[cfg(test)]
pub(crate) fn refuse_user_manager(c: &std::process::Command) {
    if reaches_user_manager(c) {
        let what = format!("{c:?}");
        lock(&REFUSED_USER_MANAGER).push(what.clone());
        panic!("a test would run {what} against the machine's user manager");
    }
}

/// From here on this thread's starts are only recorded.
#[cfg(test)]
pub fn record() {
    record_as(0);
}

/// Each start stands for process `pid`, whose launch `mapfocus` records (none for 0).
#[cfg(test)]
pub fn record_as(pid: i32) {
    RECORDED.set(Some(Vec::new()));
    RECORDED_PID.set(pid);
}

/// By [`SessionEnv::refuses_programs`].
#[cfg(test)]
pub fn refused(name: &str) -> bool {
    lock(&REFUSED).contains(name)
}

#[cfg(test)]
pub fn recorded() -> Vec<String> {
    RECORDED.with_borrow(|r| r.iter().flatten().map(|(what, _)| what.clone()).collect())
}

/// Those of [`recorded`] that the session restore made.
#[cfg(test)]
pub fn recorded_restored() -> usize {
    RECORDED.with_borrow(|r| r.iter().flatten().filter(|(_, restored)| *restored).count())
}

/// These end the session. logind sends `SIGHUP` right after `SIGTERM` when it stops a session's
/// scope.
pub const TERM_SIGNALS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

/// Call before any thread exists, so only the loop's signalfds see `SIGCHLD` and the
/// `TERM_SIGNALS`; `start` clears the mask in children.
pub fn block_signals() {
    // SAFETY: `set` is a local sigset_t, for which all-zero is valid; the other pointers are null.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for s in std::iter::once(libc::SIGCHLD).chain(TERM_SIGNALS) {
            libc::sigaddset(&mut set, s);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
}

/// For a child another crate forks (Xwayland), which must not inherit them blocked. A `SIGCHLD`
/// meanwhile is reaped on the next one; a `TERM_SIGNALS` signal meanwhile ends the compositor.
pub fn with_signals_unblocked<T>(f: impl FnOnce() -> T) -> T {
    // SAFETY: as in `block_signals`.
    let mask = |how| unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for s in std::iter::once(libc::SIGCHLD).chain(TERM_SIGNALS) {
            libc::sigaddset(&mut set, s);
        }
        libc::pthread_sigmask(how, &set, std::ptr::null_mut());
    };
    mask(libc::SIG_UNBLOCK);
    let r = f();
    mask(libc::SIG_BLOCK);
    r
}

/// Needs `block_signals`.
pub fn sigchld_fd() -> std::io::Result<std::os::fd::OwnedFd> {
    signal_fd(&[libc::SIGCHLD])
}

/// `read_signal` names the signal.
pub fn term_fd() -> std::io::Result<std::os::fd::OwnedFd> {
    signal_fd(&TERM_SIGNALS)
}

pub fn read_signal(fd: &std::os::fd::OwnedFd) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut info = std::mem::MaybeUninit::<libc::signalfd_siginfo>::uninit();
    let size = std::mem::size_of::<libc::signalfd_siginfo>();
    // SAFETY: `info` is a writable buffer of `size` bytes; a full read initialises it.
    let n = unsafe { libc::read(fd.as_raw_fd(), info.as_mut_ptr().cast(), size) };
    // SAFETY: the kernel wrote a whole `signalfd_siginfo`.
    (n == size as isize).then(|| unsafe { info.assume_init() }.ssi_signo)
}

fn signal_fd(signals: &[libc::c_int]) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    // SAFETY: `set` is a local sigset_t, for which all-zero is valid; signalfd only reads it.
    let fd = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for &s in signals {
            libc::sigaddset(&mut set, s);
        }
        libc::signalfd(-1, &set, libc::SFD_NONBLOCK | libc::SFD_CLOEXEC)
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` is a fresh descriptor nothing else owns.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

/// Until the fd stops being readable.
pub fn drain_signalfd(fd: &std::os::fd::OwnedFd) {
    use std::os::fd::AsRawFd;
    let mut info = std::mem::MaybeUninit::<libc::signalfd_siginfo>::uninit();
    let size = std::mem::size_of::<libc::signalfd_siginfo>();
    // SAFETY: `info` is a writable buffer of `size` bytes. The loop ends on EAGAIN or a short read.
    while unsafe { libc::read(fd.as_raw_fd(), info.as_mut_ptr().cast(), size) } == size as isize {}
}

/// What every child and the activation environment get. Not in the process environment, as worker
/// threads read `getenv` and `setenv` is not synchronised against them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionEnv {
    pub wayland_display: String,
    pub x11: Option<X11Env>,
    /// `XDG_CURRENT_DESKTOP`, which picks `<desktop>-portals.conf` and filters autostart. Has our
    /// name from [`take_desktop_name`].
    pub desktop: String,
    /// As [`repriseconf::look::text`] gives it.
    pub look: String,
    /// The `[cursor]` theme and size, so clients draw the same pointer.
    pub cursor: (String, u32),
    /// `[toolkits] qt_platform_theme`.
    pub qt_platform_theme: String,
    /// The Qt tool that took the generated palette, which "reprise" resolves to.
    pub qt_generated: Option<&'static str>,
    /// Started with `QT_QPA_PLATFORMTHEME` set, which "auto" leaves alone.
    pub qt_inherited: bool,
    /// `[accessibility] text_size`.
    pub text_size: u32,
    /// Started with `QT_FONT_DPI` set, which the text size leaves alone.
    pub qt_font_dpi_inherited: bool,
    /// X11 programs are told a whole scale above 1 through `Xft.dpi`, which `QT_FONT_DPI` would
    /// override.
    pub x11_scaled: bool,
    pub renderer: &'static str,
    /// `GL_RENDERER`, empty until the backend has one.
    pub gl_renderer: String,
    /// The config file the compositor reads.
    pub config: String,
    pub login: Vec<(&'static str, String)>,
    /// The locale variables, so services the bus starts follow the session's language. Empty
    /// without `LANG`.
    pub locale: Vec<(&'static str, String)>,
    /// The session a display manager started Reprise as, terminated or swept at the end. None for a
    /// TTY start.
    pub logind_session: Option<String>,
    /// Started by reprise-login, so the end may terminate the logind session. Another display
    /// manager's helper is in that session's scope and must outlive the compositor, so there only
    /// the leftovers end.
    pub reprise_login: bool,
    /// On the login screen every launch below is refused. Its screen reader starts outside them.
    pub refuses_programs: bool,
    /// The logind session our launches name in their app scopes.
    pub session_id: Option<String>,
    /// Started from a text login while another Reprise session of the user runs, which keeps the
    /// user manager's variables and units.
    pub defers_user_units: bool,
    /// The session proxy file's variables, set in every child.
    pub proxy: Vec<(String, String)>,
    /// Proxy variables the file no longer sets, taken out of every child.
    pub proxy_gone: Vec<String>,
    /// The start's read of the proxy file went past its wait, and none has landed since.
    pub proxy_owed: bool,
}

/// `DISPLAY` and the `XAUTHORITY` file with its cookie.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct X11Env {
    pub display: String,
    pub authority: String,
}

/// Set by the login manager and pam_systemd. Units outside our process tree need them:
/// localsearch's start only under `XDG_SESSION_CLASS=user`.
const FORWARDED: [&str; 4] =
    ["XDG_SESSION_DESKTOP", "XDG_SESSION_CLASS", "XDG_SEAT", "XDG_SEAT_PATH"];

impl SessionEnv {
    /// The proxy file is read only within its wait ([`crate::proxywatch::at_start`]).
    pub fn new(wayland_display: String, cursor: (String, u32)) -> SessionEnv {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let proxy = crate::proxywatch::at_start();
        SessionEnv {
            locale: session_locale(get),
            wayland_display,
            desktop: get("XDG_CURRENT_DESKTOP").unwrap_or_default(),
            cursor,
            qt_platform_theme: crate::config::TOOLKIT_AUTO.into(),
            qt_inherited: get("QT_QPA_PLATFORMTHEME").is_some(),
            text_size: 100,
            qt_font_dpi_inherited: get(QT_FONT_DPI).is_some(),
            config: reprisefs::configfile::path()
                .into_os_string()
                .into_string()
                .unwrap_or_default(),
            login: FORWARDED
                .into_iter()
                .filter_map(|k| Some((k, std::env::var(k).ok().filter(|v| !v.is_empty())?)))
                .collect(),
            logind_session: own_session(
                &reprisebus::logind::own_cgroup(),
                rustix::process::getuid().as_raw(),
                reprisebus::logind::session_record,
            ),
            reprise_login: get(repriselogin::SOCKET_ENV).is_some(),
            session_id: reprisefs::scope::launch_session(),
            proxy_owed: proxy.is_none(),
            proxy: proxy.unwrap_or_default(),
            ..SessionEnv::default()
        }
    }

    /// True when they changed.
    pub fn set_proxy(&mut self, vars: Vec<(String, String)>) -> bool {
        self.proxy_owed = false;
        if vars == self.proxy {
            return false;
        }
        let set = |k: &str| vars.iter().any(|(n, _)| n == k);
        let mut gone: Vec<String> = (self.proxy.iter().map(|(k, _)| k))
            .chain(&self.proxy_gone)
            .filter(|k| !set(k))
            .cloned()
            .collect();
        gone.sort();
        gone.dedup();
        self.proxy = vars;
        self.proxy_gone = gone;
        true
    }

    /// Or started outside a session scope: a login manager's session started later takes the user
    /// manager over.
    pub fn is_text_login(&self) -> bool {
        self.logind_session.is_none()
    }

    /// True when any changed, so the session bus needs them.
    pub fn set_look(&mut self, look: String, cursor: (String, u32)) -> bool {
        if (&look, &cursor) == (&self.look, &self.cursor) {
            return false;
        }
        (self.look, self.cursor) = (look, cursor);
        true
    }

    fn pairs(&self) -> Vec<(&'static str, String)> {
        let mut v = vec![
            ("WAYLAND_DISPLAY", self.wayland_display.clone()),
            ("XDG_CURRENT_DESKTOP", self.desktop.clone()),
            // pam_systemd sets "tty" for a TTY start.
            ("XDG_SESSION_TYPE", "wayland".into()),
            (reprisebus::appearance::ENV, self.look.clone()),
            ("XCURSOR_THEME", self.cursor.0.clone()),
            ("XCURSOR_SIZE", self.cursor.1.to_string()),
            (reprisefs::sysinfo::RENDERER_ENV, self.renderer.into()),
            (reprisefs::sysinfo::GL_RENDERER_ENV, self.gl_renderer.clone()),
            (reprisefs::sysinfo::VERSION_ENV, crate::version().into()),
            (reprisefs::sysinfo::EXE_ENV, crate::exe().into()),
            (reprisefs::configfile::ENV, self.config.clone()),
            // GTK3 opens its file dialogs through the portal.
            ("GTK_USE_PORTAL", "1".into()),
        ];
        if let Some(qt) = self.qt_published() {
            v.push((QT_ENV, qt.into()));
        }
        if let Some(dpi) = self.qt_font_dpi() {
            v.push((QT_FONT_DPI, dpi.to_string()));
        }
        if let Some(x) = &self.x11 {
            v.push(("DISPLAY", x.display.clone()));
            v.push(("XAUTHORITY", x.authority.clone()));
        }
        v.extend(self.login.iter().cloned());
        v.extend(self.locale.iter().cloned());
        v
    }

    /// `QT_QPA_PLATFORMTHEME`; None leaves the session's own value alone.
    pub(crate) fn qt_published(&self) -> Option<&str> {
        crate::config::resolve_qt(&self.qt_platform_theme, self.qt_generated, self.qt_inherited)
            .filter(|t| !t.is_empty())
    }

    /// Qt 6 under Wayland draws at `dpi / 96` on top of the output scale. Under X11 this replaces
    /// `Xft.dpi`, so None while that says a scale. None too under the generated qt6ct conf, whose
    /// font has the size; Qt 6 cannot load qt5ct.
    pub(crate) fn qt_font_dpi(&self) -> Option<u32> {
        let qt6ct = self.qt_generated == Some("qt6ct") && self.qt_published() == Some("qt6ct");
        (self.text_size > 100 && !qt6ct && !self.qt_font_dpi_inherited && !self.x11_scaled)
            .then(|| 96 * self.text_size / 100)
    }

    /// True when [`SessionEnv::qt_font_dpi`] changed, so the session bus needs it.
    pub fn set_x11_scaled(&mut self, scaled: bool) -> bool {
        let before = self.qt_font_dpi();
        self.x11_scaled = scaled;
        self.qt_font_dpi() != before
    }

    /// True when [`SessionEnv::qt_published`] or [`SessionEnv::qt_font_dpi`] changed, so the
    /// session bus needs them.
    pub fn set_qt(
        &mut self,
        configured: &str,
        generated: Option<&'static str>,
        text_size: u32,
    ) -> bool {
        let before = (self.qt_published().map(String::from), self.qt_font_dpi());
        self.qt_platform_theme = configured.into();
        self.qt_generated = generated;
        self.text_size = text_size;
        (self.qt_published(), self.qt_font_dpi()) != (before.0.as_deref(), before.1)
    }
}

const QT_ENV: &str = "QT_QPA_PLATFORMTHEME";
const QT_FONT_DPI: &str = "QT_FONT_DPI";

/// Publishes to the systemd user manager and the bus activation environment, so bus-activated
/// services find the compositor. Best effort; [`begin_session`] publishes first.
pub fn export_session_env(env: &SessionEnv) {
    *lock(&LIVE) = Some(env.clone());
    if !env.defers_user_units && !held_in_test(&export_argv(env)) {
        PUBLISH.request();
    }
}

/// One at a time, so of two changes close together the newer values land last.
static PUBLISH: LazyLock<Rerun> = LazyLock::new(|| {
    Rerun::new("session variables", || {
        publish_live();
    })
});

/// May set the user manager's variables and start its units. A text login gives way to a login
/// manager's Reprise session, and that to one whose compositor started since.
fn owns_user_manager(env: &SessionEnv, given_way: impl FnOnce(GivesWay) -> bool) -> bool {
    if env.defers_user_units {
        return false;
    }
    let to = match env.is_text_login() {
        true => GivesWay::LoginManager,
        false => GivesWay::NewerLoginManager,
    };
    !given_way(to)
}

fn export_argv(env: &SessionEnv) -> Vec<String> {
    let mut argv = vec!["dbus-update-activation-environment".to_string(), "--systemd".into()];
    argv.extend(env.pairs().into_iter().map(|(k, v)| format!("{k}={v}")));
    // The user manager keeps what it read from /etc/locale.conf through any `unset-environment`;
    // setlocale takes an empty value as unset, so that masks it.
    if !env.locale.is_empty() {
        let absent =
            reprisefs::region::VARS.iter().filter(|k| !env.locale.iter().any(|(set, _)| set == *k));
        argv.extend(absent.map(|k| format!("{k}=")));
    }
    // Qt reads an empty value as unset: takes back one published at a larger text size.
    if env.qt_font_dpi().is_none() && !env.qt_font_dpi_inherited {
        argv.push(format!("{QT_FONT_DPI}="));
    }
    argv
}

/// dbus-broker activates the registry as a transient unit, so it outlives the accessibility bus
/// that stops with `graphical-session.target`: stop both together.
const A11Y_REGISTRY: &str = "dbus-*-org.a11y.atspi.Registry@*.service";

/// Stops the target a crashed session left active, whose units hold the old display, before
/// starting it. With `desktop_beside`, `graphical-session.target` is that desktop's and stays.
pub fn begin_commands(
    env: &SessionEnv,
    log_on: bool,
    desktop_beside: impl FnOnce() -> bool,
) -> Vec<Vec<String>> {
    if env.defers_user_units {
        return Vec::new();
    }
    let log_on: &[&str] = if log_on { &[LOG_ON_TARGET] } else { &[] };
    // `graphical-session.target` by name: it stops when unneeded only after the stop job, so the
    // start that follows would keep it and its units running.
    let graphical: &[&str] =
        if desktop_beside() { &[] } else { &[GRAPHICAL_SESSION, A11Y_REGISTRY] };
    let user = ["systemctl", "--user"];
    let stop = [&user, &["stop", SESSION_TARGET], log_on, graphical].concat();
    let start = [&user, &["--no-block", "start", SESSION_TARGET][..], log_on].concat();
    [stop, start].map(|c| c.into_iter().map(String::from).collect()).to_vec()
}

/// Publishes, then runs [`begin_commands`], so the target's units start with the variables. `then`
/// runs once the start is queued, and what is returned hangs up after it.
pub fn begin_session(
    state: &mut State,
    after_crash: bool,
    then: impl FnOnce() + Send + 'static,
) -> Receiver<Infallible> {
    let env = state.env.clone();
    *lock(&LIVE) = Some(env.clone());
    let (runs, begun) = channel();
    state.spawn_job(move || {
        let _runs = runs;
        let beside = || {
            let beside = other_desktop_runs(env.session_id.as_deref(), None);
            if beside {
                *lock(&REPLACED) = manager_environment().and_then(|m| replaced(&m));
            }
            beside
        };
        // Asks what runs beside before the publish overwrites its variables.
        let cmds = begin_commands(&env, !after_crash, beside);
        if !env.defers_user_units {
            publish_live();
        }
        for argv in cmds {
            run_to_end(&argv);
        }
        if !env.defers_user_units {
            reprisebus::units::keep_graphical_session(publish_live);
        }
        then();
        Box::new(|_| {})
    });
    begun
}

/// For [`publish_live`]; None once the session ends.
static LIVE: Mutex<Option<SessionEnv>> = Mutex::new(None);

/// Held through a publish, so the session's end unsets the variables after it.
static PUBLISHING: Mutex<()> = Mutex::new(());

/// For a session that took its target over later: brings `graphical-session.target` back when
/// another desktop of the user stops it.
pub(crate) fn keep_graphical_session(env: &SessionEnv) {
    *lock(&LIVE) = Some(env.clone());
    reprisebus::units::keep_graphical_session(publish_live);
}

/// Publishes the variables as they are now, and waits. False when this session does not own the
/// user manager.
fn publish_live() -> bool {
    const WAIT: std::time::Duration = std::time::Duration::from_secs(10);
    let _held = lock(&PUBLISHING);
    let Some(env) = lock(&LIVE).clone() else {
        return false;
    };
    if !owns_user_manager(&env, session_runs_reprise_given_way_to) {
        log::info!("another Reprise session owns the user manager; its variables stay");
        return false;
    }
    run_waited(publish_commands(&env), WAIT);
    true
}

pub(crate) fn publish_commands(env: &SessionEnv) -> Vec<Vec<String>> {
    let mut out = unset_unpublished(env);
    out.push(export_argv(env));
    out
}

/// Unsets what another session published and `env` doesn't, such as `DISPLAY` when this one has no
/// X11.
fn unset_unpublished(env: &SessionEnv) -> Vec<Vec<String>> {
    let published = env.pairs();
    let stale = owned_names(env)
        .into_iter()
        .filter(|k| !published.iter().any(|(p, _)| p == k))
        .map(String::from)
        .collect();
    environment_commands(Vec::new(), stale)
}

/// Waits for it; a failure is logged.
fn run_to_end(argv: &[String]) {
    if held_in_test(argv) {
        return;
    }
    let mut c = std::process::Command::new(&argv[0]);
    c.args(&argv[1..]);
    detach(&mut c);
    match c.status() {
        Ok(st) if !st.success() => log::warn!("{argv:?} exited with {st}"),
        Ok(_) => {}
        Err(e) => log::warn!("{argv:?}: {e}"),
    }
}

/// Draws GTK3's print dialog (`Print=gtk` in reprise-portals.conf).
const PORTAL_GTK_UNIT: &str = "xdg-desktop-portal-gtk.service";
/// Under `$XDG_RUNTIME_DIR`.
const PORTAL_GTK_DROP_IN: &str = "systemd/user/xdg-desktop-portal-gtk.service.d/reprise.conf";

/// For the portal's print dialog. The backend reads GSettings, which Reprise leaves alone;
/// `GTK_THEME` in a drop-in under `$XDG_RUNTIME_DIR` outranks that.
pub fn theme_portal_gtk(env: &SessionEnv, theme: &str) {
    if portal_gtk_drop_in(env, theme) && !held_in_test(&portal_gtk_restart()) {
        PORTAL_GTK_RESTART.request();
    }
}

/// One at a time, so a burst of look changes ends with one restart that reads the last drop-in.
static PORTAL_GTK_RESTART: LazyLock<Rerun> =
    LazyLock::new(|| Rerun::new("GTK portal", || run_to_end(&portal_gtk_restart())));

/// `reset-failed` clears the unit's start limit (5 starts in 10 s by default), which back-to-back
/// restarts would trip.
fn portal_gtk_restart() -> Vec<String> {
    vec![
        "sh".to_string(),
        "-c".into(),
        format!(
            "systemctl --user daemon-reload && {{ systemctl --user reset-failed {PORTAL_GTK_UNIT} 2>/dev/null; systemctl --user try-restart {PORTAL_GTK_UNIT}; }}"
        ),
    ]
}

/// Runs off the loop, one at a time; requests during a run make one more run after it.
struct Rerun {
    worker: Worker,
    /// Asked for and not begun.
    queued: AtomicBool,
    job: fn(),
}

impl Rerun {
    fn new(name: &'static str, job: fn()) -> Rerun {
        Rerun { worker: Worker::new(name), queued: AtomicBool::new(false), job }
    }

    fn request(&'static self) {
        if self.queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let run = self.worker.send(|| {
            self.queued.store(false, Ordering::Release);
            (self.job)();
        });
        // A run that found no thread is dropped and takes no flag down.
        if run.finished() {
            self.queued.store(false, Ordering::Release);
        }
    }
}

/// Without the restart. True when it changed, so the user manager needs a `daemon-reload`.
pub(crate) fn portal_gtk_drop_in(env: &SessionEnv, theme: &str) -> bool {
    if env.defers_user_units {
        return false;
    }
    let Some(runtime) = reprisexdg::runtime_dir() else {
        return false;
    };
    write_portal_gtk_drop_in(&runtime, theme)
        .inspect_err(|e| {
            log::warn!("{PORTAL_GTK_UNIT} drop-in: {e}; the print dialog keeps its theme")
        })
        .unwrap_or(false)
}

/// True when the file changed.
fn write_portal_gtk_drop_in(runtime: &std::path::Path, theme: &str) -> std::io::Result<bool> {
    let path = runtime.join(PORTAL_GTK_DROP_IN);
    // systemd unquotes quoted assignments and expands % specifiers.
    let value = theme.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%");
    let text = format!("[Service]\nEnvironment=\"GTK_THEME={value}\"\n");
    if std::fs::read_to_string(&path).is_ok_and(|t| t == text) {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, text)?;
    Ok(true)
}

/// The next desktop's file dialogs come from the same backend, and the drop-in stays as long as the
/// user manager does. `restart` for a desktop that runs already.
fn untheme_portal_gtk(restart: bool) -> Vec<String> {
    let mut script =
        format!("rm -f \"$XDG_RUNTIME_DIR/{PORTAL_GTK_DROP_IN}\"; systemctl --user daemon-reload");
    if restart {
        script += &format!(" && systemctl --user --no-block try-restart {PORTAL_GTK_UNIT}");
    }
    vec!["sh".to_string(), "-c".into(), script]
}

/// All that `export_session_env` can publish.
fn exported_names() -> Vec<&'static str> {
    let every = SessionEnv {
        x11: Some(X11Env::default()),
        login: FORWARDED.map(|k| (k, String::new())).to_vec(),
        qt_platform_theme: crate::config::TOOLKIT_AUTO.into(),
        text_size: 200,
        ..SessionEnv::default()
    };
    every.pairs().into_iter().map(|(k, _)| k).collect()
}

/// Without the Qt variables while `env` keeps the session's own value, which the user manager may
/// hold from elsewhere.
fn owned_names(env: &SessionEnv) -> Vec<&'static str> {
    let qt = env.qt_published().is_some();
    exported_names()
        .into_iter()
        .filter(|k| qt || *k != QT_ENV)
        .filter(|k| !env.qt_font_dpi_inherited || *k != QT_FONT_DPI)
        .collect()
}

/// Empty without `LANG`.
fn session_locale(get: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
    let set: Vec<(&'static str, String)> =
        reprisefs::region::VARS.iter().filter_map(|&k| Some((k, get(k)?))).collect();
    match set.iter().any(|(k, _)| *k == "LANG") {
        true => set,
        false => Vec::new(),
    }
}

/// Puts the user's locale.conf into this process's environment, for every program it starts. Call
/// it in `main` before any other thread exists. Returns the assignments, for the log.
pub fn take_user_locale() -> Vec<(&'static str, Option<String>)> {
    let conf = reprisefs::region::user_conf();
    let text = crate::startread::before_loop(move || std::fs::read_to_string(conf));
    let Some(Ok(text)) = text else {
        return Vec::new();
    };
    let env = reprisefs::region::session_env(&text);
    for (k, v) in &env {
        // SAFETY: the only other thread is that read's, which looks at no environment.
        unsafe {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
    env
}

/// Puts `~/.local/bin` (pipx, per-user installs) first on `PATH`; None when nothing changed. Call
/// it in `main` before any other thread exists.
pub fn take_user_bin() -> Option<std::ffi::OsString> {
    let bin = std::path::Path::new(&std::env::var_os("HOME")?).join(".local/bin");
    let looked = bin.clone();
    let exists = crate::startread::before_loop(move || looked.is_dir()) == Some(true);
    let path = with_user_bin(std::env::var_os("PATH"), &bin, exists)?;
    // SAFETY: the only other thread is that look's, which looks at no environment.
    unsafe { std::env::set_var("PATH", &path) };
    Some(path)
}

/// As Flatpak's own profile script does from the log on after its install; None when nothing
/// changed. Call it in `main` before any other thread exists.
pub fn take_flatpak_exports() -> Option<std::ffi::OsString> {
    let user = reprisexdg::data_home().map(|d| d.join("flatpak"));
    let dirs = with_flatpak_exports(reprisexdg::data_dirs(), user)?;
    // SAFETY: the only other thread is `startread`'s, which looks at no environment.
    unsafe { std::env::set_var("XDG_DATA_DIRS", &dirs) };
    Some(dirs)
}

/// `user` is the user's own Flatpak installation. None when `dirs` has both folders.
fn with_flatpak_exports(
    dirs: Vec<std::path::PathBuf>,
    user: Option<std::path::PathBuf>,
) -> Option<std::ffi::OsString> {
    let mut exports: Vec<std::path::PathBuf> = (user.into_iter())
        .chain([std::path::PathBuf::from("/var/lib/flatpak")])
        .map(|installation| installation.join("exports/share"))
        .collect();
    exports.retain(|e| !dirs.contains(e));
    if exports.is_empty() {
        return None;
    }
    std::env::join_paths(exports.into_iter().chain(dirs)).ok()
}

/// Puts `reprise` first on `XDG_CURRENT_DESKTOP`, which a text login leaves unset and a profile
/// script may set for another desktop; None when it was there. Call it in `main` as the others.
pub fn take_desktop_name() -> Option<String> {
    let names = with_reprise(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())?;
    // SAFETY: the only other thread is `startread`'s, which looks at no environment.
    unsafe { std::env::set_var("XDG_CURRENT_DESKTOP", &names) };
    Some(names)
}

/// None when `names` has it.
fn with_reprise(names: &str) -> Option<String> {
    match names {
        "" => Some("reprise".into()),
        _ if names.split(':').any(|n| n == "reprise") => None,
        _ => Some(format!("reprise:{names}")),
    }
}

/// systemd's default, for an unset or empty `PATH`.
const DEFAULT_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/bin";

/// None when `bin` is missing or on `path` already.
fn with_user_bin(
    path: Option<std::ffi::OsString>,
    bin: &std::path::Path,
    exists: bool,
) -> Option<std::ffi::OsString> {
    let path = path.filter(|p| !p.is_empty()).unwrap_or_else(|| DEFAULT_PATH.into());
    let dirs: Vec<std::path::PathBuf> = std::env::split_paths(&path).collect();
    if !exists || !bin.is_absolute() || dirs.iter().any(|d| d == bin) {
        return None;
    }
    std::env::join_paths(std::iter::once(bin.to_path_buf()).chain(dirs)).ok()
}

/// "wayland" under a PAM service but "login", local unless reprise-login's. [`own_session`] and
/// [`gives_way_to`] both go by it.
fn login_manager_opened(record: &str) -> bool {
    use reprisebus::logind;
    let Some(service) = logind::service_of_session(record) else {
        return false;
    };
    logind::opened_type_of_session(record) == Some("wayland")
        && service != "login"
        && (!logind::is_remote_session(record) || repriselogin::USER_SERVICES.contains(&service))
}

/// The session of `cgroup` (a `/proc/<pid>/cgroup` listing) when its logind record belongs to `uid`
/// and is [`login_manager_opened`].
fn own_session(cgroup: &str, uid: u32, record_of: impl Fn(&str) -> String) -> Option<String> {
    use reprisebus::logind;
    let id = logind::session_of_cgroup(cgroup)?;
    let record = record_of(id);
    let own = logind::uid_of_session(&record) == Some(uid) && login_manager_opened(&record);
    own.then(|| id.to_string())
}

/// The backend, then the frontend that routes to it.
pub(crate) const PORTAL_UNITS: [&str; 2] = ["reprise-portal.service", "xdg-desktop-portal.service"];

/// The user manager's other users as a session ends.
pub enum Beside {
    Nothing,
    /// Holds the variables and units, or takes them back.
    Reprise,
    /// Another desktop, and no other Reprise session.
    Desktop(DesktopBeside),
}

pub struct DesktopBeside {
    /// The user manager's variables now; None when it did not answer.
    manager: Option<Vec<(String, String)>>,
    /// What the session's start published over ([`REPLACED`]).
    replaced: Option<Vec<(String, String)>>,
    /// The portal frontend runs with this session's `WAYLAND_DISPLAY`.
    frontend_ours: bool,
}

/// As opposed to one another desktop on the seat shares (`XDG_SESSION_TYPE`, `XCURSOR_*`, `QT_*`).
fn names_session(k: &str) -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY", "XAUTHORITY", "XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP"]
        .contains(&k)
        || k.starts_with("REPRISE_")
}

impl DesktopBeside {
    /// The assignments to set back and the names to unset. Without [`REPLACED`] only what
    /// [`names_session`] is unset, and only `REPRISE_*` when the manager did not answer either.
    fn hand_back(&self, env: &SessionEnv, names: Vec<String>) -> (Vec<String>, Vec<String>) {
        let published = export_argv(env);
        let ours =
            |k: &str| (published.iter().skip(2)).find_map(|a| a.strip_prefix(k)?.strip_prefix('='));
        fn value<'a>(list: &'a [(String, String)], k: &str) -> Option<&'a str> {
            list.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
        }
        let answered = self.manager.is_some();
        let (mut set, mut unset) = (Vec::new(), Vec::new());
        for k in names {
            let (taken, held) = match self.manager.as_deref().map(|m| value(m, &k)) {
                None => (true, true),
                Some(Some(now)) => (Some(now) == ours(&k), true),
                // Its start or its X11's end unset what this session has no value for.
                Some(None) => (ours(&k).is_none(), false),
            };
            if !taken {
                continue;
            }
            match self.replaced.as_deref().map(|r| value(r, &k)) {
                Some(Some(v)) => set.push(format!("{k}={v}")),
                Some(None) if held => unset.push(k),
                None if held && answered && names_session(&k) => unset.push(k),
                None if held && k.starts_with("REPRISE_") => unset.push(k),
                _ => {}
            }
        }
        (set, unset)
    }
}

/// The user manager's values a session starting beside another desktop published over. None when it
/// started alone, the read failed, or they were a Reprise session's.
static REPLACED: Mutex<Option<Vec<(String, String)>>> = Mutex::new(None);

/// None while the variables are a Reprise session's, crashed or running: they are not the other
/// desktop's to get back.
fn replaced(manager: &[(String, String)]) -> Option<Vec<(String, String)>> {
    if manager.iter().any(|(k, _)| k == reprisefs::sysinfo::VERSION_ENV) {
        return None;
    }
    let exported = exported_names();
    Some((manager.iter()).filter(|(k, _)| exported.contains(&k.as_str())).cloned().collect())
}

/// None when it does not answer.
fn manager_environment() -> Option<Vec<(String, String)>> {
    match reprisebus::units::user_environment() {
        Ok(env) => Some(reprisebus::locale::assignments(&env)),
        Err(e) => {
            log::info!("user manager environment: {e}");
            None
        }
    }
}

/// dbus-daemon has a copy of its own that can unset nothing, so an `unset` name goes empty there,
/// and first: dbus-broker hands the empty value on to the user manager.
fn environment_commands(set: Vec<String>, unset: Vec<String>) -> Vec<Vec<String>> {
    if set.is_empty() && unset.is_empty() {
        return Vec::new();
    }
    let mut bus = vec!["dbus-update-activation-environment".to_string()];
    bus.extend(set.iter().cloned());
    bus.extend(unset.iter().map(|k| format!("{k}=")));
    let mut out = vec![bus];
    for (verb, args) in [("set-environment", set), ("unset-environment", unset)] {
        if !args.is_empty() {
            let mut c = vec!["systemctl".to_string(), "--user".into(), verb.into()];
            c.extend(args);
            out.push(c);
        }
    }
    out
}

/// In the order they run. With `end_processes` the session's programs end too; those in another
/// display manager's session are left to [`end_leftovers`].
pub fn end_commands(env: &SessionEnv, end_processes: bool, beside: &Beside) -> Vec<Vec<String>> {
    let user = |verb: &str| vec!["systemctl".to_string(), "--user".into(), verb.into()];
    let owned = || owned_names(env).into_iter().map(String::from).collect();
    let (set, unset) = match beside {
        Beside::Reprise => (Vec::new(), Vec::new()),
        Beside::Desktop(d) => d.hand_back(env, owned()),
        Beside::Nothing => (Vec::new(), owned()),
    };
    let mut out = environment_commands(set, unset);
    if !matches!(beside, Beside::Reprise) && !env.defers_user_units {
        out.push(untheme_portal_gtk(matches!(beside, Beside::Desktop(_))));
    }
    let mut stop = user("stop");
    stop.insert(2, "--no-block".into());
    let stop_verb = stop.len();
    match beside {
        Beside::Reprise => {}
        Beside::Desktop(d) => {
            stop.extend([SESSION_TARGET, LOG_ON_TARGET, PORTAL_UNITS[0]].map(String::from));
            if d.frontend_ours {
                stop.push(PORTAL_UNITS[1].into());
            }
        }
        Beside::Nothing => {
            // The frontend reads `XDG_CURRENT_DESKTOP` once: a survivor would route the next
            // desktop's dialogs here. Alone: systemctl stops no unit when one is not installed.
            let mut frontend = stop.clone();
            frontend.push(PORTAL_UNITS[1].into());
            out.push(frontend);
            let ours = [SESSION_TARGET, LOG_ON_TARGET, A11Y_REGISTRY, PORTAL_UNITS[0]];
            stop.extend(ours.map(String::from));
        }
    }
    if end_processes {
        if !matches!(beside, Beside::Reprise) {
            stop.push(reprisefs::scope::PATTERN.into());
        } else if let Some(id) = &env.session_id {
            stop.push(reprisefs::scope::session_pattern(id));
        }
    }
    if stop.len() > stop_verb {
        out.push(stop);
    }
    if end_processes
        && env.reprise_login
        && let Some(id) = &env.logind_session
    {
        // Last, as it ends Reprise too. Without `KillUserProcesses` logind leaves them running.
        out.push(vec!["loginctl".into(), "terminate-session".into(), id.clone()]);
    }
    out
}

/// As /proc shows it.
#[derive(Clone, Debug)]
pub(crate) struct Proc {
    pub pid: u32,
    pub comm: String,
    /// The owner of `/proc/<pid>`.
    pub uid: u32,
    pub cgroup: String,
    pub stat: String,
    pub open: Vec<Open>,
}

/// The path a descriptor names, and for a display lock in the runtime directory the file's
/// identity.
#[derive(Clone, Debug)]
pub(crate) struct Open {
    pub path: std::path::PathBuf,
    pub id: Option<FileId>,
}

/// Device and inode.
pub(crate) type FileId = (u64, u64);

impl Proc {
    /// `proc` is `/proc` outside tests. None unless `pid` runs `own`'s program on the host, or when
    /// it exited during the reads.
    pub(crate) fn read(
        proc: &std::path::Path,
        pid: u32,
        pidfd: std::os::fd::BorrowedFd<'_>,
        own: &Own,
    ) -> Option<Proc> {
        use std::os::unix::fs::MetadataExt;
        let dir = proc.join(pid.to_string());
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok();
        let comm = read("comm")?;
        (comm == own.comm).then_some(())?;
        let uid = std::fs::metadata(&dir).ok()?.uid();
        let cgroup = read("cgroup")?;
        let stat = read("stat")?;
        let placement = reprisebus::peer::placement(pidfd, i32::try_from(pid).ok()?, proc);
        matches!(placement, reprisebus::peer::Placement::Host { .. }).then_some(())?;
        // Only a display lock: a stat reaches the file system, which may hang.
        let lock = |path: &std::path::Path| {
            own.runtime.as_deref() == path.parent()
                && (path.file_name().and_then(|n| n.to_str()))
                    .and_then(|n| n.strip_suffix(".lock"))
                    .is_some_and(is_wayland_socket)
        };
        let open = std::fs::read_dir(dir.join("fd"))
            .map(|d| {
                d.flatten().filter_map(|e| {
                    let path = std::fs::read_link(e.path()).ok()?;
                    let id = (lock(&path))
                        .then(|| std::fs::metadata(e.path()).ok())
                        .flatten()
                        .map(|m| (m.dev(), m.ino()));
                    Some(Open { path, id })
                })
            })
            .into_iter()
            .flatten()
            .collect();
        (!crate::hang::exited(pidfd)).then_some(())?;
        Some(Proc { pid, comm, uid, cgroup, stat, open })
    }
}

/// Clock ticks since boot, then the pid, so two that started in the same tick still order one way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Started {
    ticks: u64,
    pid: u32,
}

/// None when the `/proc/<pid>/stat` listing does not parse.
fn start_of(pid: u32, stat: &str) -> Option<Started> {
    let (_, rest) = stat.rsplit_once(')')?;
    // Field 22; field 3, the state, follows the `)`.
    let ticks = rest.split_whitespace().nth(19)?.parse().ok()?;
    Some(Started { ticks, pid })
}

/// Field 4 of a `/proc/<pid>/stat` listing.
fn parent_in_stat(stat: &str) -> Option<u32> {
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// State Z or X: exited and waiting to be reaped.
fn stat_exited(stat: &str) -> bool {
    let state = stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().next());
    matches!(state, Some("Z" | "X"))
}

/// The compositor that asks.
#[derive(Clone, Debug)]
pub(crate) struct Own {
    pub pid: u32,
    pub comm: String,
    pub uid: u32,
    /// By its cgroup.
    pub session: Option<String>,
    /// The session its launches name in their app scopes.
    pub launches: Option<String>,
    /// `XDG_RUNTIME_DIR`.
    pub runtime: Option<std::path::PathBuf>,
    /// `runtime`'s `wayland-N.lock` files.
    pub locks: Vec<FileId>,
    pub started: Option<Started>,
}

impl Own {
    pub(crate) fn read() -> Own {
        let pid = std::process::id();
        let cgroup = reprisebus::logind::own_cgroup();
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
        let runtime = reprisexdg::runtime_dir();
        Own {
            pid,
            comm: std::fs::read_to_string("/proc/self/comm").unwrap_or_default(),
            uid: rustix::process::getuid().as_raw(),
            session: reprisebus::logind::session_of_cgroup(&cgroup).map(String::from),
            launches: reprisefs::scope::launch_session(),
            locks: runtime.as_deref().map_or_else(Vec::new, display_locks),
            runtime,
            started: start_of(pid, &stat),
        }
    }
}

/// Another compositor of the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Run<'a> {
    /// `started` is None when its listing does not parse.
    Session { id: &'a str, started: Option<Started> },
    /// Outside every session scope.
    Unscoped(Started),
}

fn display_locks(runtime: &std::path::Path) -> Vec<FileId> {
    use std::os::unix::fs::MetadataExt;
    let Ok(dir) = std::fs::read_dir(runtime) else {
        return Vec::new();
    };
    (dir.flatten())
        .filter(|e| {
            (e.file_name().to_str())
                .and_then(|n| n.strip_suffix(".lock"))
                .is_some_and(is_wayland_socket)
        })
        .filter_map(|e| e.metadata().ok())
        .map(|m| (m.dev(), m.ino()))
        .collect()
}

/// Outside every logind session scope, of `own`'s program and user, and serving one of `own.locks`.
pub(crate) fn unscoped_reprise(p: &Proc, own: &Own) -> bool {
    use reprisefs::scope::launch_session_of_cgroup;
    let own_launch =
        own.launches.is_some() && launch_session_of_cgroup(&p.cgroup) == own.launches.as_deref();
    p.pid != own.pid
        // A fork of `own` before its exec, still holding the lock.
        && parent_in_stat(&p.stat) != Some(own.pid)
        && p.comm == own.comm
        && p.uid == own.uid
        && reprisebus::logind::session_of_cgroup(&p.cgroup).is_none()
        && !stat_exited(&p.stat)
        && start_of(p.pid, &p.stat).is_some()
        && !own_launch
        && (p.open.iter()).any(|o| o.id.is_some_and(|id| own.locks.contains(&id)))
}

fn is_wayland_socket(name: &str) -> bool {
    name.strip_prefix("wayland-")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Counts runs in the user's `online` logind sessions but `own`'s, and [`unscoped_reprise`] ones.
fn run_of<'a>(p: &'a Proc, own: &Own, online: &[&str]) -> Option<Run<'a>> {
    let Some(id) = reprisebus::logind::session_of_cgroup(&p.cgroup) else {
        return unscoped_reprise(p, own)
            .then(|| start_of(p.pid, &p.stat).map(Run::Unscoped))
            .flatten();
    };
    // One that exited but isn't reaped yet runs no session.
    let counts = p.pid != own.pid
        && p.comm == own.comm
        && !stat_exited(&p.stat)
        && Some(id) != own.session.as_deref()
        && online.contains(&id);
    counts.then(|| Run::Session { id, started: start_of(p.pid, &p.stat) })
}

fn runs_elsewhere(
    own: &Own,
    online: &[&str],
    procs: &[Proc],
    counts: impl Fn(&Run) -> bool,
) -> bool {
    (procs.iter()).any(|p| run_of(p, own, online).is_some_and(|r| counts(&r)))
}

/// Also one outside every session. The user manager, portals and app scopes are then shared with
/// it.
pub fn another_session_runs_reprise() -> bool {
    reprise_runs_in_another(&Own::read(), |_| true)
}

/// Another desktop shares the user manager, and its units bind `graphical-session.target`, which a
/// stop by name would take down. `session_id` names this session where its cgroup names none.
pub(crate) fn other_desktop_runs(session_id: Option<&str>, given_way: Option<&str>) -> bool {
    use reprisebus::logind;
    let record = logind::own_user_record();
    let cgroup = logind::own_cgroup();
    other_desktop(
        own_session_id(&cgroup, session_id, logind::session_record),
        given_way,
        &logind::online_sessions(&record),
        logind::session_record,
        running_reprise,
    )
}

/// `session_id` counts only when its record is Reprise's: one inherited from another desktop would
/// hide that one.
fn own_session_id<'a>(
    cgroup: &'a str,
    session_id: Option<&'a str>,
    record_of: impl Fn(&str) -> String,
) -> Option<&'a str> {
    let reprise =
        |id: &&str| reprisebus::logind::desktop_of_session(&record_of(id)) == Some("reprise");
    reprisebus::logind::session_of_cgroup(cgroup).or(session_id.filter(reprise))
}

/// Whether another of the `online` sessions is graphical and not Reprise's. `running_reprise` is
/// asked once.
fn other_desktop(
    own: Option<&str>,
    given_way: Option<&str>,
    online: &[&str],
    record_of: impl Fn(&str) -> String,
    running_reprise: impl FnOnce(&[&str]) -> HashSet<String>,
) -> bool {
    use reprisebus::logind;
    let graphical: Vec<&str> = (online.iter().copied())
        .filter(|&id| Some(id) != own && Some(id) != given_way)
        .filter(|id| {
            let record = record_of(id);
            // A crashed one stays online a while after its compositor is gone.
            logind::desktop_of_session(&record) != Some("reprise")
                && matches!(logind::type_of_session(&record), Some("wayland" | "x11"))
        })
        .collect();
    if graphical.is_empty() {
        return false;
    }
    let reprise = running_reprise(&graphical);
    graphical.into_iter().any(|id| !reprise.contains(id))
}

/// One walk of /proc.
fn running_reprise(sessions: &[&str]) -> HashSet<String> {
    procs_like(std::path::Path::new("/proc"), &Own::read())
        .iter()
        .filter_map(|p| reprisebus::logind::session_of_cgroup(&p.cgroup))
        .filter(|id| sessions.contains(id))
        .map(String::from)
        .collect()
}

pub(crate) fn session_runs_reprise_given_way_to(to: GivesWay) -> bool {
    let own = Own::read();
    let record = reprisebus::logind::own_user_record();
    runs_given_way_to(
        to,
        &own,
        &reprisebus::logind::online_sessions(&record),
        reprisebus::logind::session_record,
        |own| procs_like(std::path::Path::new("/proc"), own),
    )
}

/// Only a session's run can count for a login manager's, so with no `online` session but `own`'s
/// /proc is not walked.
fn runs_given_way_to(
    to: GivesWay,
    own: &Own,
    online: &[&str],
    record_of: impl Fn(&str) -> String,
    procs: impl FnOnce(&Own) -> Vec<Proc>,
) -> bool {
    let only_own = (online.iter()).all(|&id| Some(id) == own.session.as_deref());
    if only_own && to != GivesWay::LoginManagerOrOlder {
        return false;
    }
    runs_elsewhere(own, online, &procs(own), |run| gives_way_to(to, run, &record_of, own.started))
}

/// Only a session's record can say a login manager opened it.
fn gives_way_to(
    to: GivesWay,
    run: &Run,
    record_of: impl Fn(&str) -> String,
    own: Option<Started>,
) -> bool {
    let (login_manager, started) = match *run {
        Run::Session { id, started } => (login_manager_opened(&record_of(id)), started),
        Run::Unscoped(started) => (false, Some(started)),
    };
    let older = || started_before(started, own);
    match to {
        GivesWay::LoginManager => login_manager,
        GivesWay::LoginManagerOrOlder => login_manager || older(),
        GivesWay::NewerLoginManager => login_manager && !older(),
    }
}

/// An unknown start, of either, counts as before.
fn started_before(other: Option<Started>, own: Option<Started>) -> bool {
    match (other, own) {
        (Some(other), Some(own)) => other < own,
        _ => true,
    }
}

/// Also outside every session; `own` is the compositor asking.
fn reprise_runs_in_another(own: &Own, counts: impl Fn(&Run) -> bool) -> bool {
    let record = reprisebus::logind::own_user_record();
    let procs = procs_like(std::path::Path::new("/proc"), own);
    runs_elsewhere(own, &reprisebus::logind::online_sessions(&record), &procs, counts)
}

/// By their `comm`, without `own`.
fn procs_like(proc: &std::path::Path, own: &Own) -> Vec<Proc> {
    let Ok(dir) = std::fs::read_dir(proc) else {
        return Vec::new();
    };
    (dir.flatten())
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .filter(|&pid| pid != own.pid)
        .filter(|pid| {
            std::fs::read_to_string(proc.join(format!("{pid}/comm"))).is_ok_and(|c| c == own.comm)
        })
        .filter_map(|pid| {
            let pidfd = reprisebus::pidfd::open(pid).ok()?;
            Proc::read(proc, pid, std::os::fd::AsFd::as_fd(&pidfd), own)
        })
        .collect()
}

/// As the compositor exits. The caller finishes the returned [`Leftovers`].
pub fn end_session_env(env: &SessionEnv, end_processes: bool) -> Option<Leftovers> {
    {
        let _held = lock(&PUBLISHING);
        *lock(&LIVE) = None;
    }
    run_waited(end_commands(env, end_processes, &beside_at_end(env)), END_WAIT);
    end_leftovers(leftovers_session(env, end_processes)?)
}

/// Another desktop matters only when the variables and units are this session's to end.
fn beside_at_end(env: &SessionEnv) -> Beside {
    if another_session_runs_reprise() {
        return Beside::Reprise;
    }
    if !other_desktop_runs(env.session_id.as_deref(), None) {
        return Beside::Nothing;
    }
    // A wedged user manager must not hold the exit: past the wait the variables count as unread and
    // the frontend as another's.
    const WAIT: std::time::Duration = std::time::Duration::from_secs(2);
    let display = env.wayland_display.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    reprisebus::thread::start("other-desktop", move || {
        let frontend = crate::takeback::frontend_display();
        let _ = tx.send((manager_environment(), frontend.as_deref() == Some(display.as_str())));
    });
    let (manager, frontend_ours) = rx.recv_timeout(WAIT).unwrap_or_else(|_| {
        log::warn!("the user manager did not answer within {WAIT:?}");
        (None, false)
    });
    Beside::Desktop(DesktopBeside { manager, replaced: lock(&REPLACED).clone(), frontend_ours })
}

/// Only a display manager's session other than reprise-login's, with `end_processes`.
fn leftovers_session(env: &SessionEnv, end_processes: bool) -> Option<&str> {
    (end_processes && !env.reprise_login).then_some(())?;
    env.logind_session.as_deref()
}

/// From SIGTERM to SIGKILL.
const LEFTOVER_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// Without this process's ancestors: the display manager's helper is one, sees the compositor exit
/// and ends the session itself, where terminating the session would kill it first.
fn end_leftovers(id: &str) -> Option<Leftovers> {
    let cgroup = reprisebus::logind::own_cgroup();
    if reprisebus::logind::session_of_cgroup(&cgroup) != Some(id) {
        return None;
    }
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    let scope = session_scope(path)?;
    let tree = std::path::PathBuf::from(format!("/sys/fs/cgroup{scope}"));
    let pids = leftovers(cgroup_tree_procs(&tree), std::process::id(), parent_of);
    log::info!("session {id}: ending the processes left in it: {pids:?}");
    if cfg!(test) {
        return None;
    }
    Some(Leftovers::term(pids, scope, LEFTOVER_GRACE))
}

/// The `session-<id>.scope` cgroup that `path` is or lies below.
fn session_scope(path: &str) -> Option<&str> {
    let mut end = 0;
    for c in path.split('/') {
        end += c.len();
        if !c.is_empty() && !c.ends_with(".slice") {
            return (c.starts_with("session-") && c.ends_with(".scope")).then(|| &path[..end]);
        }
        end += 1;
    }
    None
}

/// Of `dir` and every cgroup below it.
pub(crate) fn cgroup_tree_procs(dir: &std::path::Path) -> Vec<u32> {
    let procs = std::fs::read_to_string(dir.join("cgroup.procs")).unwrap_or_default();
    let mut pids: Vec<u32> = procs.lines().filter_map(|l| l.parse().ok()).collect();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            pids.extend(cgroup_tree_procs(&e.path()));
        }
    }
    pids
}

fn within_cgroup(path: &str, scope: &str) -> bool {
    path.strip_prefix(scope).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Sent SIGTERM; held by pidfd so a later SIGKILL cannot reach a reused pid.
pub struct Leftovers {
    fds: Vec<std::os::fd::OwnedFd>,
    deadline: std::time::Instant,
}

impl Leftovers {
    /// Only pids in `scope`. The pidfd is opened before `/proc` is read and the signal goes through
    /// it, so a pid reused in between fails the signal.
    fn term(pids: Vec<u32>, scope: &str, grace: std::time::Duration) -> Self {
        let fds = (pids.into_iter())
            .filter_map(|pid| {
                let fd = crate::hang::process_pidfd(i32::try_from(pid).ok()?).ok()?;
                let cgroup = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
                let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
                within_cgroup(path, scope).then_some(())?;
                reprisebus::pidfd::signal(&fd, libc::SIGTERM).ok()?;
                Some(fd)
            })
            .collect();
        Self { fds, deadline: std::time::Instant::now() + grace }
    }

    /// Waits for the grace at most, then sends SIGKILL to the rest.
    pub fn finish(mut self) {
        loop {
            self.fds.retain(|fd| !crate::hang::exited(fd));
            if self.fds.is_empty() || std::time::Instant::now() >= self.deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !self.fds.is_empty() {
            log::warn!("killing {} leftover processes that outlived SIGTERM", self.fds.len());
        }
        for fd in &self.fds {
            let _ = reprisebus::pidfd::signal(fd, libc::SIGKILL);
        }
    }
}

/// Without `me` and its ancestors. A process outside the pid namespace reads as 0.
fn leftovers(
    scope: impl IntoIterator<Item = u32>,
    me: u32,
    parent_of: impl Fn(u32) -> Option<u32>,
) -> Vec<u32> {
    let mut kept = vec![me];
    let mut at = me;
    while let Some(up) = parent_of(at).filter(|&up| up > 1 && !kept.contains(&up)) {
        kept.push(up);
        at = up;
    }
    scope.into_iter().filter(|&p| p > 1 && !kept.contains(&p)).collect()
}

fn parent_of(pid: u32) -> Option<u32> {
    parent_in_stat(&reprisebus::procfile::text(format!("/proc/{pid}/stat")).ok()?)
}

/// Run it before this session starts any scope. None when the scopes are another session's, were
/// left on purpose (`end_processes` off), or `after_crash`, whose programs keep running.
pub fn stale_scopes_command(
    env: &SessionEnv,
    end_processes: bool,
    others: Others,
    after_crash: bool,
) -> Option<Vec<String>> {
    let others = others.may_run() || env.defers_user_units;
    (end_processes && !others && !after_crash).then(|| {
        ["systemctl", "--user", "--no-block", "stop", reprisefs::scope::PATTERN]
            .map(String::from)
            .to_vec()
    })
}

/// Waited on, so the pattern matches only scopes that existed before.
pub fn stop_stale_scopes(env: &SessionEnv, end_processes: bool, others: Others, after_crash: bool) {
    let stop = stale_scopes_command(env, end_processes, others, after_crash);
    run_waited(Vec::from_iter(stop), END_WAIT);
}

/// By the owner of `org.reprise.Tray`, so ask before this compositor's tray requests it. None
/// without a bus or an answer.
pub fn another_session_on_bus() -> Option<bool> {
    const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);
    zbus::block_on(async {
        let conn = zbus::connection::Builder::session().method_timeout(TIMEOUT).build().await;
        let conn = conn.inspect_err(|e| log::debug!("{}: {e}", reprisebus::tray::NAME)).ok()?;
        reprisebus::on_bus(&conn, reprisebus::tray::NAME).await
    })
}

/// The user's other Reprise sessions, as a start found them.
#[derive(Clone, Copy, Debug)]
pub struct Others {
    pub on_bus: Option<bool>,
    pub elsewhere: bool,
}

impl Others {
    /// Unless both the bus and logind's sessions say none runs.
    pub fn may_run(self) -> bool {
        self.on_bus != Some(false) || self.elsewhere
    }
}

/// Of the runtime directory, which another session may share.
pub fn drops_undo_history(after_crash: bool, defers: bool, others: Others) -> bool {
    !after_crash && !defers && !others.may_run()
}

/// A wedged user manager holds neither the start nor the exit for longer.
pub(crate) const END_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

pub(crate) fn run_waited(mut cmds: Vec<Vec<String>>, wait: std::time::Duration) {
    cmds.retain(|argv| !held_in_test(argv));
    run_within(&cmds, wait);
}

/// In order, all of them within `wait` together. A failure is only logged, and past `wait` the rest
/// is started and not waited for: the last ends the login session without the user manager.
fn run_within(cmds: &[Vec<String>], wait: std::time::Duration) {
    let deadline = std::time::Instant::now() + wait;
    for argv in cmds {
        let mut c = std::process::Command::new(&argv[0]);
        c.args(&argv[1..]);
        detach(&mut c);
        let mut child = match c.spawn() {
            Ok(child) => child,
            Err(e) => {
                log::warn!("{argv:?}: {e}");
                continue;
            }
        };
        loop {
            match child.try_wait() {
                Ok(Some(st)) if !st.success() => {
                    log::warn!("{argv:?} exited with {st}");
                    break;
                }
                Ok(Some(_)) => break,
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Ok(None) | Err(_) => {
                    log::warn!("{argv:?} still running; not waiting for it");
                    adopt(child.id() as libc::pid_t, &argv[0]);
                    break;
                }
            }
        }
    }
}

/// The user's act behind a start. `turns` is their turn count then (`activation::Turns`), which the
/// program's first window keeps; `output` is the connector of the screen it was made on.
#[derive(Clone, Debug, Default)]
pub struct Launch {
    pub token: Option<String>,
    pub by_key: bool,
    pub turns: u64,
    pub output: Option<String>,
    /// For a start that tells the user when it crashes, and one of theirs when it fails
    /// (`startfail`).
    pub tells: Option<crate::startfail::Told>,
    /// Set when the session restore brings the program back.
    pub restored: Option<DesktopId>,
    /// A person's start of the very entry that its scope is named after, not of a command.
    pub entry: bool,
}

impl Launch {
    /// No token: the first window takes the keyboard only until the user turns.
    pub fn bare(turns: u64) -> Launch {
        Launch { turns, ..Launch::default() }
    }

    /// For a start no user act made, whenever it runs.
    pub fn at_login() -> Launch {
        Launch::bare(crate::activation::LOGIN_TURNS)
    }

    pub fn restored(id: &DesktopId) -> Launch {
        Launch { restored: Some(id.clone()), ..Launch::at_login() }
    }
}

/// `cmd` as a `sh -c` process. None when `env` refuses programs.
pub fn command(
    cmd: &str,
    env: &SessionEnv,
    launch: Option<&Launch>,
) -> Option<std::process::Command> {
    let name = line_program(cmd).unwrap_or_else(|| "sh".into());
    command_argv(&log_name(None, &name), &"sh", &["-c", cmd], env, launch)
}

/// Names whose refusal is already in the journal.
static REFUSED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Every launch builds its command here, so this is where [`SessionEnv::refuses_programs`] stops
/// one: None, logged once per `name`.
fn command_argv<S: AsRef<std::ffi::OsStr>>(
    name: &str,
    program: &S,
    args: &[S],
    env: &SessionEnv,
    launch: Option<&Launch>,
) -> Option<std::process::Command> {
    if env.refuses_programs {
        if lock(&REFUSED).insert(name.to_string()) {
            log::info!("the login screen starts no programs: refused {name}");
        }
        return None;
    }
    let mut c = std::process::Command::new(program);
    c.args(args);
    with_session_env(&mut c, env, launch);
    Some(c)
}

fn with_session_env(c: &mut std::process::Command, env: &SessionEnv, launch: Option<&Launch>) {
    for (k, v) in env.pairs() {
        c.env(k, v);
    }
    for k in &env.proxy_gone {
        c.env_remove(k);
    }
    for (k, v) in &env.proxy {
        c.env(k, v);
    }
    if env.x11.is_none() {
        c.env_remove("DISPLAY");
        c.env_remove("XAUTHORITY");
    }
    reprisebus::instance::Handoff {
        token: launch.and_then(|l| l.token.clone()),
        by_key: launch.is_some_and(|l| l.by_key),
    }
    .apply(c);
    if let Some(id) = launch.and_then(|l| l.restored.as_ref()) {
        c.env(reprisebus::instance::RESTORED_ENV, id.as_str());
    }
}

/// Returns whether the shell started; what it runs may still fail.
pub fn spawn(cmd: &str, env: &SessionEnv, launch: Option<&Launch>) -> bool {
    spawn_in(cmd, None, env, launch)
}

/// In an app scope, as [`spawn_argv_in`].
pub fn spawn_in(cmd: &str, app: Option<&AppId>, env: &SessionEnv, launch: Option<&Launch>) -> bool {
    let name = log_name(app, &line_program(cmd).unwrap_or_else(|| "sh".into()));
    match start_in_scope(
        &["/bin/sh", "-c", cmd],
        &name,
        AppId::new(&name).as_ref(),
        None,
        env,
        launch,
    ) {
        Ok(pid) => pid.is_some(),
        Err(e) => {
            log::error!("spawn {name:?}: {e}");
            false
        }
    }
}

/// Runs in `app-reprise-<app, else program>-*.scope`, which gives the portal its app id. A `dir`
/// that is no folder fails the start. A failed start is logged.
pub fn spawn_argv_in<S: AsRef<std::ffi::OsStr> + std::fmt::Debug>(
    argv: &[S],
    app: Option<&AppId>,
    dir: Option<&std::path::Path>,
    env: &SessionEnv,
    launch: Option<&Launch>,
) -> std::io::Result<()> {
    try_spawn_argv_in(argv, scope_app(argv, app).as_ref(), dir, env, launch).map(drop).inspect_err(
        |e| {
            let program = argv.first().map(|p| p.as_ref().to_string_lossy());
            // Not the arguments: they may hold text the user typed.
            log::error!("spawn {}: {e}", program.unwrap_or_default());
        },
    )
}

/// The app whose scope [`spawn_argv_in`] starts `argv` in.
fn scope_app<S: AsRef<std::ffi::OsStr>>(argv: &[S], app: Option<&AppId>) -> Option<AppId> {
    let program = argv.first()?.as_ref().to_string_lossy();
    AppId::new(&log_name(app, &program))
}

/// Whether [`spawn_argv_in`] itself waits for the look for `argv`'s program: without a scope no
/// shell ([`reprisefs::scope::gated`]) does it in the child.
pub fn waits_on_program<S: AsRef<std::ffi::OsStr>>(argv: &[S], app: Option<&AppId>) -> bool {
    // A recorded start runs nothing, and only this thread's recorder sees it.
    #[cfg(test)]
    if RECORDED.with_borrow(Option::is_some) {
        return false;
    }
    !reprisefs::scope::scopes(scope_app(argv, app).as_ref())
}

/// Returns once the folders the exec of `argv`'s program looks in have answered.
pub fn await_program<S: AsRef<std::ffi::OsStr>>(argv: &[S]) {
    if let Some(program) = argv.first() {
        reprisefs::autostart::find_program(&program.as_ref().to_string_lossy());
    }
}

/// Returns the pid, None for a refused launch, or the exec's own error. Waits for the exec, so a
/// program on a hung mount blocks the caller. Without an `app` it starts unscoped.
pub fn try_spawn_argv_in<S: AsRef<std::ffi::OsStr> + std::fmt::Debug>(
    argv: &[S],
    app: Option<&AppId>,
    dir: Option<&std::path::Path>,
    env: &SessionEnv,
    launch: Option<&Launch>,
) -> std::io::Result<Option<u32>> {
    start_in_scope(argv, &first(argv)?.as_ref().to_string_lossy(), app, dir, env, launch)
}

/// `what` names the program in the log.
fn start_in_scope<S: AsRef<std::ffi::OsStr>>(
    argv: &[S],
    what: &str,
    app: Option<&AppId>,
    dir: Option<&std::path::Path>,
    env: &SessionEnv,
    launch: Option<&Launch>,
) -> std::io::Result<Option<u32>> {
    let name = log_name(app, what);
    let (argv, gate) = reprisefs::scope::gated(argv, app)?;
    let Some(mut c) = command_argv(&name, &argv[0], &argv[1..], env, launch) else {
        return Ok(None);
    };
    if let Some(dir) = dir {
        c.current_dir(dir);
    }
    start(c, what, Some(&name), launch, gate).map(Some)
}

/// [`try_spawn_argv_in`] that also returns the exec's error for a start in a scope: the child waits
/// for it itself ([`reprisefs::scope::hold`]). Waits on the session bus, so for off the loop.
pub fn try_spawn_held<S: AsRef<std::ffi::OsStr> + std::fmt::Debug>(
    argv: &[S],
    app: Option<&AppId>,
    dir: Option<&std::path::Path>,
    env: &SessionEnv,
    launch: Option<&Launch>,
) -> std::io::Result<Option<u32>> {
    let what = first(argv)?.as_ref().to_string_lossy();
    let name = log_name(app, &what);
    let Some(mut c) = command_argv(&name, &argv[0], &argv[1..], env, launch) else {
        return Ok(None);
    };
    if let Some(dir) = dir {
        c.current_dir(dir);
    }
    let scope = app.map(|app| reprisefs::scope::hold(&mut c, app)).transpose()?.flatten();
    start_forked(c, &what, Some(&name), launch, scope).map(Some)
}

/// For a dialog child the caller feeds, reads and waits on itself, not [`reap_children`]. Forks, so
/// for off the loop. Its first window takes the keyboard until the user turns from turn count
/// `turns`. None when this session starts no programs.
pub fn spawn_piped<S: AsRef<std::ffi::OsStr>>(
    argv: &[S],
    env: &SessionEnv,
    turns: u64,
) -> std::io::Result<Option<std::process::Child>> {
    let program = first(argv)?;
    let name = log_name(None, &program.as_ref().to_string_lossy());
    let Some(mut c) = command_argv(&name, program, &argv[1..], env, None) else {
        return Ok(None);
    };
    detach(&mut c);
    c.stdin(std::process::Stdio::piped());
    c.stdout(std::process::Stdio::piped());
    if let Some((fd, stream)) = crate::journal::stream_for(&name) {
        c.env("JOURNAL_STREAM", stream);
        c.stderr(fd);
    }
    let child = c.spawn()?;
    crate::mapfocus::grant(child.id() as i32, turns);
    Ok(Some(child))
}

/// For a helper the caller waits on itself, not [`reap_children`]; its stderr is piped back and
/// `inherit` stays open in it under the same number. None when this session starts no programs.
pub fn spawn_waited<S: AsRef<std::ffi::OsStr>>(
    argv: &[S],
    env: &SessionEnv,
    inherit: std::os::fd::BorrowedFd,
) -> std::io::Result<Option<std::process::Child>> {
    let program = first(argv)?;
    let name = log_name(None, &program.as_ref().to_string_lossy());
    let Some(mut c) = command_argv(&name, program, &argv[1..], env, None) else {
        return Ok(None);
    };
    detach(&mut c);
    reprisefs::subprocess::keep_open(&mut c, std::os::fd::AsRawFd::as_raw_fd(&inherit));
    c.stdout(std::process::Stdio::null());
    c.stderr(std::process::Stdio::piped());
    c.spawn().map(Some)
}

fn first<S>(argv: &[S]) -> std::io::Result<&S> {
    argv.first()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "empty command line"))
}

/// For a program started with no desktop entry: its own name, as [`spawn_argv_in`] uses.
pub fn program_app(program: &std::ffi::OsStr) -> Option<AppId> {
    AppId::new(&log_name(None, &program.to_string_lossy()))
}

/// The journal identifier: the app id, else the program's file name.
fn log_name(app: Option<&AppId>, program: &str) -> String {
    match app {
        Some(app) => app.to_string(),
        None => program.rsplit('/').next().unwrap_or(program).to_string(),
    }
}

/// The entry named like the program `cmd` runs, or whose `Exec` runs it, else the program's own
/// name, as systemd falls back to. None through another launcher (`sh`, `env`).
pub fn command_app(cmd: &str, apps: &[reprisefs::apps::AppEntry]) -> Option<AppId> {
    if let Some(id) = gtk_launch_id(cmd) {
        return apps.iter().find(|e| e.id == id).map(|e| e.id.app_id());
    }
    let program = line_program(cmd)?;
    let named = AppId::new(&program)?;
    let entry = reprisefs::apps::entry_for_app_id(apps, &named, |_| true).or_else(|| {
        apps.iter().find(|e| crate::session::program(&e.exec_line).as_ref() == Some(&program))
    });
    Some(entry.map_or(named, |e| e.id.app_id()))
}

/// The file name of the program the line `cmd` runs; None through another launcher or after a
/// variable.
pub fn line_program(cmd: &str) -> Option<String> {
    let whole = reprisefs::apps::unquoted(cmd.trim());
    let whole = whole.map(|word| reprisefs::apps::exec_quote(&word));
    let program = crate::session::program(whole.as_deref().unwrap_or(cmd))?;
    Some(program.trim_matches('\'').to_string())
}

/// The path when the whole Run line is one: absolute or under `~`, in quotes as Browse... writes
/// it, or one backslash-escaped word as completion does.
pub fn command_folder(cmd: &str, home: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let cmd = cmd.trim();
    if reprisefs::apps::unquoted(cmd).is_some() {
        return reprisefs::apps::typed_path(cmd, home);
    }
    let word = reprisekit::controls::pathcomplete::shell_word(cmd)?;
    let path = if cmd == "~" {
        home?.to_path_buf()
    } else if cmd.starts_with("~/") {
        home?.join(&word[2..])
    } else {
        PathBuf::from(word)
    };
    path.is_absolute().then_some(path)
}

/// The path that is there under the whole of `cmd`, though `sh` would read its spaces and signs as
/// more. None when its first word is a program's path. Stats: call it off the loop.
pub fn spaced_path(cmd: &str, home: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    use reprisefs::apps::typed_path;
    let path = typed_path(cmd, home)?;
    let word = typed_path(cmd.split_whitespace().next()?, home)?;
    let runs = reprisefs::autostart::find_program(&word.to_string_lossy()).is_some();
    (!runs && path.exists()).then_some(path)
}

/// What a Run line's first word starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunProgram {
    Path(std::path::PathBuf),
    Name(String),
}

impl RunProgram {
    /// Nothing there to start. `path` is the `PATH` the shell gets; None says nothing is missing.
    /// Stats: call it off the loop.
    pub fn missing(&self, path: Option<&std::ffi::OsStr>) -> bool {
        match self {
            RunProgram::Path(p) => {
                matches!(std::fs::metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            }
            RunProgram::Name(name) => {
                path.is_some_and(|path| reprisexdg::program::find_on(path, name).is_none())
            }
        }
    }
}

/// Builtins and grammar, which `sh` does not look up on `PATH`.
const SHELL_WORDS: [&str; 51] = [
    "!", ".", ":", "[", "alias", "bg", "break", "builtin", "case", "cd", "command", "continue",
    "declare", "do", "done", "echo", "elif", "else", "esac", "eval", "exec", "exit", "export",
    "false", "fg", "fi", "for", "function", "getopts", "hash", "if", "jobs", "kill", "local",
    "printf", "pwd", "read", "readonly", "return", "set", "shift", "source", "test", "then",
    "trap", "true", "type", "ulimit", "umask", "unset", "while",
];

/// With the first word as typed: an absolute path, one under `~/`, or a bare name. None for a line
/// `sh` reads as more than a program and its arguments, which runs as it is.
pub fn command_program(cmd: &str, home: Option<&std::path::Path>) -> Option<(String, RunProgram)> {
    if cmd.contains(|c: char| c == '\n' || "'\"\\$`;&|<>(){}*?[]#".contains(c)) {
        return None;
    }
    let word = cmd.split_whitespace().next()?;
    if word.contains('=') || SHELL_WORDS.contains(&word) {
        return None;
    }
    let program = if let Some(rest) = word.strip_prefix("~/") {
        RunProgram::Path(home?.join(rest))
    } else if word.starts_with('/') {
        RunProgram::Path(word.into())
    } else if word.contains(['/', '~']) {
        return None;
    } else {
        RunProgram::Name(word.to_string())
    };
    Some((word.to_string(), program))
}

/// The path as typed and in full, and the arguments, when `cmd` starts with a path in quotes and
/// goes on past it. None when `sh` would expand something inside the quotes.
pub fn quoted_program<'a>(
    cmd: &'a str,
    home: Option<&std::path::Path>,
) -> Option<(std::path::PathBuf, &'a str, &'a str)> {
    let cmd = cmd.trim();
    let quote = cmd.chars().next().filter(|c| "\"'".contains(*c))?;
    let end = cmd[1..].find(quote)? + 2;
    let (word, args) = cmd.split_at(end);
    let expands = quote == '"' && word.contains(['$', '`', '\\']);
    if expands || !args.starts_with(char::is_whitespace) {
        return None;
    }
    Some((reprisefs::apps::typed_path(word, home)?, word, args))
}

/// Names typed from habit, matched without case and a trailing `.exe`; None is the configured
/// terminal.
const HABITS: [(&str, Option<&str>); 9] = [
    ("calc", Some("reprise-calc")),
    ("charmap", Some("reprise-charmap")),
    ("cmd", None),
    ("control", Some("reprise-settings")),
    ("explorer", Some("reprise-explorer")),
    ("mspaint", Some("reprise-paint")),
    ("notepad", Some("reprise-notepad")),
    ("pbrush", Some("reprise-paint")),
    ("taskmgr", Some("reprise-taskmgr")),
];

/// `cmd` with its first word, `word`, swapped for its [`HABITS`] program.
pub fn habit_line(cmd: &str, word: &str, terminal: &str) -> Option<String> {
    let lower = word.to_ascii_lowercase();
    let name = lower.strip_suffix(".exe").unwrap_or(&lower);
    let (_, program) = HABITS.iter().find(|(habit, _)| *habit == name)?;
    let rest = cmd.trim_start().strip_prefix(word)?;
    Some(format!("{}{rest}", program.unwrap_or(terminal)))
}

/// `gtk-launch [options] <id> [uris]`, by its own rule.
fn gtk_launch_id(cmd: &str) -> Option<reprisefs::apps::DesktopId> {
    let argv = reprisefs::apps::exec_argv(cmd);
    let (program, args) = argv.split_first()?;
    if program.rsplit('/').next() != Some("gtk-launch") {
        return None;
    }
    let id = args.iter().find(|a| !a.starts_with('-'))?;
    reprisefs::apps::DesktopId::named(id)
}

/// Starts `c` detached without a fork. A `name` gives its output a journal stream of its own, else
/// it goes to the compositor's.
fn start(
    mut c: std::process::Command,
    what: &str,
    name: Option<&str>,
    launch: Option<&Launch>,
    gate: Option<reprisefs::scope::Gate>,
) -> std::io::Result<u32> {
    use std::os::fd::AsFd;
    let journal = name.and_then(crate::journal::stream_for);
    if let Some((_, stream)) = &journal {
        c.env("JOURNAL_STREAM", stream);
    }
    let out = journal.as_ref().map(|(fd, _)| fd.as_fd());
    let scope = gate.as_ref().map(|g| g.unit.clone());
    started(what, name, launch, scope, || {
        let spawn = || spawn_detached(&c, gate.as_ref().map(|g| g.stdin.as_fd()), out);
        let pid = if nice_below_zero() {
            std::thread::scope(|s| {
                match std::thread::Builder::new().spawn_scoped(s, || at_nice_zero(spawn)) {
                    Ok(t) => t.join().unwrap_or_else(|p| std::panic::resume_unwind(p)),
                    Err(e) => {
                        log::debug!("no thread at nice 0 ({e}); starting at the compositor's");
                        spawn()
                    }
                }
            })
        } else {
            spawn()
        }?;
        crate::fdlimit::restore(pid);
        if let Some(gate) = gate {
            gate.open(pid);
        }
        Ok(pid)
    })
}

/// Nice is per thread, and a child inherits its creator's.
fn at_nice_zero<T>(f: impl FnOnce() -> T) -> T {
    // SAFETY: takes no pointers.
    if unsafe { libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, 0) } != 0 {
        log::debug!("thread nice: {}", std::io::Error::last_os_error());
    }
    f()
}

/// A session wrapper can leave the compositor there (CachyOS's ananicy-cpp gives `bash` -4); the
/// programs it starts then run at 0.
fn nice_below_zero() -> bool {
    // SAFETY: takes no pointers. errno is cleared first, as -1 is a valid nice.
    unsafe {
        *libc::__errno_location() = 0;
        let nice = libc::getpriority(libc::PRIO_PROCESS, 0);
        nice < 0 && *libc::__errno_location() == 0
    }
}

/// A `pre_exec` of `c`'s own needs a fork.
fn start_forked(
    mut c: std::process::Command,
    what: &str,
    name: Option<&str>,
    launch: Option<&Launch>,
    scope: Option<String>,
) -> std::io::Result<u32> {
    detach(&mut c);
    if let Some((fd, stream)) = name.and_then(crate::journal::stream_for) {
        c.env("JOURNAL_STREAM", stream);
        c.stdout(fd.try_clone()?);
        c.stderr(fd);
    }
    started(what, name, launch, scope, || c.spawn().map(|child| child.id()))
}

/// Calls `spawn` without holding [`CHILDREN`], as it may wait on a dead mount. Then raises
/// `SIGCHLD`, so the loop reaps a child that exited before it was listed.
fn started(
    what: &str,
    name: Option<&str>,
    launch: Option<&Launch>,
    scope: Option<String>,
    spawn: impl FnOnce() -> std::io::Result<u32>,
) -> std::io::Result<u32> {
    let made = |pid: u32| {
        crate::startfail::watch(pid, launch, name);
        if let Some(l) = launch {
            if let Some(unit) = scope.as_ref().filter(|_| l.entry) {
                crate::startname::record(unit.clone());
            }
            let (output, token) = (l.output.clone(), l.token.clone());
            crate::mapfocus::grant_on(pid as i32, l.turns, output, token, scope);
        }
    };
    #[cfg(test)]
    let start = (what.to_string(), launch.is_some_and(|l| l.restored.is_some()));
    #[cfg(test)]
    if RECORDED.with_borrow_mut(|r| r.as_mut().map(|r| r.push(start))).is_some() {
        let pid = RECORDED_PID.get() as u32;
        made(pid);
        return Ok(pid);
    }
    let pid = spawn()?;
    made(pid);
    lock(&CHILDREN).push((pid as libc::pid_t, what.to_string()));
    raise_sigchld();
    log::info!("spawned {what:?}");
    Ok(pid)
}

/// The loop then reaps every listed child that exited.
fn raise_sigchld() {
    #[cfg(test)]
    LISTED_AT_RAISE.with_borrow_mut(|r| r.push(lock(&CHILDREN).iter().map(|c| c.0).collect()));
    // SAFETY: takes no pointers and signals this process.
    unsafe {
        libc::kill(libc::getpid(), libc::SIGCHLD);
    }
}

/// As [`detach`], but by posix_spawn: `Command::spawn` forks once a `pre_exec` is set, and forking
/// the compositor's address space holds the loop for milliseconds.
fn spawn_detached(
    c: &std::process::Command,
    stdin: Option<std::os::fd::BorrowedFd>,
    out: Option<std::os::fd::BorrowedFd>,
) -> std::io::Result<u32> {
    use std::ffi::{CString, OsStr, OsString};
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    #[cfg(test)]
    refuse_user_manager(c);
    let cstr = |s: &OsStr| {
        CString::new(s.as_bytes())
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "nul in argument"))
    };
    let check = |r: libc::c_int| match r {
        0 => Ok(()),
        e => Err(std::io::Error::from_raw_os_error(e)),
    };
    let program = cstr(c.get_program())?;
    let args = std::iter::once(c.get_program())
        .chain(c.get_args())
        .map(cstr)
        .collect::<std::io::Result<Vec<_>>>()?;
    let mut env: std::collections::BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    for (k, v) in c.get_envs() {
        match v {
            Some(v) => env.insert(k.to_owned(), v.to_owned()),
            None => env.remove(k),
        };
    }
    let env = env
        .into_iter()
        .map(|(mut kv, v)| {
            kv.push("=");
            kv.push(v);
            cstr(&kv)
        })
        .collect::<std::io::Result<Vec<_>>>()?;
    let dir = c.get_current_dir().map(|d| cstr(d.as_os_str())).transpose()?;
    let ptrs = |v: &[CString]| -> Vec<*mut libc::c_char> {
        (v.iter().map(|s| s.as_ptr().cast_mut()))
            .chain(std::iter::once(std::ptr::null_mut()))
            .collect()
    };
    let (argv, envp) = (ptrs(&args), ptrs(&env));
    // SAFETY: the actions and attributes are initialised before use and destroyed once; the
    // pointers go into CStrings and arrays above that outlive the call.
    unsafe {
        let mut actions: libc::posix_spawn_file_actions_t = std::mem::zeroed();
        let mut attr: libc::posix_spawnattr_t = std::mem::zeroed();
        check(libc::posix_spawn_file_actions_init(&mut actions))?;
        check(libc::posix_spawnattr_init(&mut attr))?;
        let mut pid: libc::pid_t = 0;
        let r = (|| {
            check(match stdin {
                Some(fd) => libc::posix_spawn_file_actions_adddup2(&mut actions, fd.as_raw_fd(), 0),
                None => libc::posix_spawn_file_actions_addopen(
                    &mut actions,
                    0,
                    c"/dev/null".as_ptr(),
                    libc::O_RDONLY,
                    0,
                ),
            })?;
            if let Some(out) = out {
                for to in [1, 2] {
                    let fd = out.as_raw_fd();
                    check(libc::posix_spawn_file_actions_adddup2(&mut actions, fd, to))?;
                }
            }
            if let Some(dir) = &dir {
                check(libc::posix_spawn_file_actions_addchdir_np(&mut actions, dir.as_ptr()))?;
            }
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            check(libc::posix_spawnattr_setsigmask(&mut attr, &set))?;
            libc::sigaddset(&mut set, libc::SIGINT);
            libc::sigaddset(&mut set, libc::SIGPIPE);
            check(libc::posix_spawnattr_setsigdefault(&mut attr, &set))?;
            let flags = libc::POSIX_SPAWN_SETSIGMASK | libc::POSIX_SPAWN_SETSIGDEF;
            check(libc::posix_spawnattr_setflags(
                &mut attr,
                libc::POSIX_SPAWN_SETSID | flags as libc::c_short,
            ))?;
            let spawn = match program.as_bytes().contains(&b'/') {
                true => libc::posix_spawn,
                false => libc::posix_spawnp,
            };
            check(spawn(&mut pid, program.as_ptr(), &actions, &attr, argv.as_ptr(), envp.as_ptr()))
        })();
        libc::posix_spawn_file_actions_destroy(&mut actions);
        libc::posix_spawnattr_destroy(&mut attr);
        r.map(|()| pid as u32)
    }
}

/// Undoes what survives exec: the `block_signals` mask, an ignored SIGINT (a start with `&`), the
/// raised open-file limit and a nice below 0. A session of its own, stdin on `/dev/null`.
pub(crate) fn detach(c: &mut std::process::Command) {
    #[cfg(test)]
    refuse_user_manager(c);
    c.stdin(std::process::Stdio::null());
    let nofile = crate::fdlimit::original();
    let renice = nice_below_zero();
    // SAFETY: between fork and exec; every call here is async-signal-safe and nothing allocates.
    unsafe {
        c.pre_exec(move || {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::pthread_sigmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            if let Some(limit) = &nofile {
                libc::setrlimit(libc::RLIMIT_NOFILE, limit);
            }
            if renice {
                libc::setpriority(libc::PRIO_PROCESS, 0, 0);
            }
            // Fails only for a group leader.
            libc::setsid();
            Ok(())
        });
    }
}

/// Spawned here and not reaped yet.
pub fn running(pid: u32) -> bool {
    lock(&CHILDREN).iter().any(|&(p, _)| p == pid as libc::pid_t)
}

/// Leaves a child spawned elsewhere, and not waited for, to [`reap_children`].
pub fn adopt(pid: libc::pid_t, what: &str) {
    lock(&CHILDREN).push((pid, what.to_string()));
}

/// The children of the crashed image are still ours after the restart's exec. Reaps the ones
/// already gone, whose `SIGCHLD` came before it.
/// A fingerprint conversation is interrupted, since it holds the reader against the new lock's.
pub fn adopt_orphans() {
    let path = format!("/proc/self/task/{}/children", std::process::id());
    let children = std::fs::read_to_string(&path).unwrap_or_default();
    for pid in children.split_whitespace().filter_map(|p| p.parse().ok()) {
        interrupt_finger(pid);
        adopt(pid, "started before the crash");
    }
    reap_children();
}

/// SIGINT to the child `pid` if it is a fingerprint conversation, which then lets go of the reader.
fn interrupt_finger(pid: libc::pid_t) {
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let flag = crate::lockfinger::FLAG.as_bytes();
    if cmdline.split(|&b| b == 0).any(|arg| arg.starts_with(flag)) {
        // SAFETY: `pid` is our unreaped child, so it cannot be reused.
        unsafe { libc::kill(pid, libc::SIGINT) };
    }
}

impl State {
    /// Every reap on the session's loop comes here, so no helper's end is missed; the greeter's
    /// loop starts none and reaps directly.
    pub fn children_ended(&mut self) {
        let ended = reap_children();
        crate::autostart::helpers_ended(self, &ended);
        self.starts_ended(&ended);
        self.file_jobs_ended();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ended {
    pub pid: u32,
    /// Exited with status 0.
    pub clean: bool,
    /// None when a signal ended it or the end is not known.
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

impl Ended {
    pub fn crashed(&self) -> bool {
        self.signal.is_some_and(is_fault)
    }
}

/// A signal of a fault in the program itself, none that another process asks it to end with.
pub fn is_fault(signal: i32) -> bool {
    [
        libc::SIGSEGV,
        libc::SIGABRT,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
        libc::SIGTRAP,
        libc::SIGSYS,
    ]
    .contains(&signal)
}

/// Waits only on our own pids: `waitpid(-1, ..)` would steal the status of Xwayland, which is
/// reaped through a pidfd.
pub fn reap_children() -> Vec<Ended> {
    let mut ended = Vec::new();
    let mut children = lock(&CHILDREN);
    children.retain(|(pid, what)| {
        let mut status = 0;
        crate::startfail::before_reap(*pid);
        // SAFETY: `status` is a valid out-param.
        match unsafe { libc::waitpid(*pid, &mut status, libc::WNOHANG) } {
            0 => true,
            r if r > 0 => {
                let end = ended_with(*pid, status);
                if libc::WIFEXITED(status) && !end.clean {
                    log::warn!("child {pid} ({what:?}) exited with {}", libc::WEXITSTATUS(status));
                } else if libc::WIFSIGNALED(status) {
                    log::warn!(
                        "child {pid} ({what:?}) killed by signal {}",
                        libc::WTERMSIG(status)
                    );
                } else {
                    log::info!("reaped child {pid}");
                }
                ended.push(end);
                false
            }
            // ECHILD or similar: nothing left to wait for.
            _ => {
                ended.push(Ended { pid: *pid as u32, clean: false, code: None, signal: None });
                false
            }
        }
    });
    ended
}

fn ended_with(pid: libc::pid_t, status: libc::c_int) -> Ended {
    let code = libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status));
    Ended {
        pid: pid as u32,
        clean: code == Some(0),
        code,
        signal: libc::WIFSIGNALED(status).then(|| libc::WTERMSIG(status)),
    }
}

/// Leaves the signal pending for the loop's signalfd.
pub fn end_signal_pending() -> bool {
    // SAFETY: sigpending fills the zeroed set; sigismember only reads it.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigpending(&mut set) == 0
            && TERM_SIGNALS.iter().any(|&sig| libc::sigismember(&set, sig) == 1)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_undo_history_drops_only_when_every_check_finds_no_other_session() {
        let drops = |after_crash, defers, on_bus, elsewhere| {
            super::drops_undo_history(after_crash, defers, super::Others { on_bus, elsewhere })
        };
        assert!(drops(false, false, Some(false), false));
        let kept = [
            (true, false, Some(false), false),
            (false, true, Some(false), false),
            (false, false, Some(true), false),
            (false, false, None, false),
            (false, false, Some(false), true),
        ];
        for (after_crash, defers, on_bus, elsewhere) in kept {
            assert!(
                !drops(after_crash, defers, on_bus, elsewhere),
                "kept for {after_crash} {defers} {on_bus:?} {elsewhere}"
            );
        }
    }

    use super::*;
    use reprisebus::testsession::TestDir as _;

    const ALONE: Others = Others { on_bus: Some(false), elsewhere: false };
    use std::ffi::OsStr;

    fn env_of(c: &std::process::Command, key: &str) -> Option<Option<String>> {
        c.get_envs()
            .find(|(k, _)| *k == OsStr::new(key))
            .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    fn env(x11: Option<&str>) -> SessionEnv {
        SessionEnv {
            wayland_display: "wayland-9".into(),
            x11: x11.map(|d| X11Env {
                display: d.into(),
                authority: format!("/run/user/1000/xauth_reprise-{}", &d[1..]),
            }),
            desktop: "reprise".into(),
            look: "{ glass = {} }".into(),
            cursor: ("default".into(), 24),
            qt_platform_theme: "auto".into(),
            text_size: 100,
            renderer: "vulkan",
            config: "/srv/test/config.toml".into(),
            login: vec![("XDG_SEAT", "seat0".into())],
            ..SessionEnv::default()
        }
    }

    fn argv(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_child_that_exits_0_ended_clean_and_one_that_failed_or_was_killed_did_not() {
        let clean = |mut c: std::process::Command, kill: bool| {
            let pid = c.spawn().unwrap().id() as libc::pid_t;
            if kill {
                // SAFETY: `pid` is a child of this test, not yet waited for.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
            let mut status = 0;
            // SAFETY: `status` is a valid out-param; `pid` is a child of this test.
            assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
            ended_with(pid, status).clean
        };
        let sh = |code: &str| {
            let mut c = std::process::Command::new("sh");
            c.args(["-c", code]);
            c
        };
        assert!(clean(sh("exit 0"), false));
        assert!(!clean(sh("exit 3"), false));
        let mut sleep = std::process::Command::new("sleep");
        sleep.arg("30");
        assert!(!clean(sleep, true));
    }

    #[test]
    fn a_crashed_locks_fingerprint_conversation_is_interrupted_and_no_other_child() {
        use crate::lockfinger::{Conversation, tests::ended};
        let child = |arg: &str| {
            let mut c = std::process::Command::new("sh");
            let script = "trap 'exit 0' INT; while :; do sleep 0.01; done";
            c.args(["-c", script, "sh", arg]);
            Conversation::start(c).unwrap()
        };
        let finger = child("--fingerprint-conversation=anna");
        let password = child("--password-conversation=anna");
        // The exec that `start` waits for ends before the kernel shows the new command line.
        for c in [&password, &finger] {
            let cmdline = format!("/proc/{}/cmdline", c.pid());
            reprisebus::testbus::until("the command line shows", || {
                std::fs::read(&cmdline).is_ok_and(|line| !line.is_empty())
            });
        }
        super::interrupt_finger(password.pid());
        super::interrupt_finger(finger.pid());
        reprisebus::testbus::until("the fingerprint's ends", || ended(finger.pid()));
        assert!(!ended(password.pid()));
    }

    #[test]
    fn a_start_lists_a_child_that_already_exited_before_it_raises_sigchld() {
        let mut pid = 0;
        let started = started("true", None, None, None, || {
            let child = std::process::Command::new("true").spawn()?;
            pid = child.id() as libc::pid_t;
            // SAFETY: siginfo_t is plain data, valid as all zeroes.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: `info` is a valid out-param; `pid` is this test's child, left unreaped.
            let r = unsafe {
                libc::waitid(libc::P_PID, pid as _, &mut info, libc::WEXITED | libc::WNOWAIT)
            };
            assert_eq!(r, 0, "the child exited before the spawn returned");
            Ok(pid as u32)
        });
        assert_eq!(started.ok(), Some(pid as u32));
        let raised = LISTED_AT_RAISE.take();
        assert!(raised.len() == 1 && raised[0].contains(&pid), "listed when SIGCHLD went");
        lock(&CHILDREN).retain(|c| c.0 != pid);
        let mut status = 0;
        // SAFETY: `status` is a valid out-param; a reap in another test may have taken `pid` first.
        unsafe { libc::waitpid(pid, &mut status, 0) };
    }

    #[test]
    fn a_pending_sigint_is_seen_and_left_pending() {
        // SAFETY: the sets are initialised before use, and SIGINT is blocked on this thread until
        // it is taken.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGINT);
            let mut old: libc::sigset_t = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut old);
            assert!(!end_signal_pending());
            libc::raise(libc::SIGINT);
            assert!(end_signal_pending());
            assert!(end_signal_pending());
            let zero = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            assert_eq!(libc::sigtimedwait(&set, std::ptr::null_mut(), &zero), libc::SIGINT);
            libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
        }
    }
    #[test]
    fn a_spawned_program_logs_under_its_entry_id_else_its_file_name() {
        let sound: reprisefs::apps::DesktopId = "reprise-sound.desktop".parse().unwrap();
        assert_eq!(log_name(Some(&sound.app_id()), "/usr/bin/reprise-sound"), "reprise-sound");
        assert_eq!(
            log_name(Some(&AppId::from_static("org.gnome.Calculator")), "gnome-calculator"),
            "org.gnome.Calculator"
        );
        assert_eq!(log_name(None, "/usr/bin/foot"), "foot");
    }

    #[test]
    fn a_typed_or_bound_command_scopes_as_its_entry_else_its_program() {
        let entry = |id: &str, exec: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName=N\nExec={exec}\n");
            reprisefs::apps::parse_desktop(&text, &id.parse().unwrap()).unwrap()
        };
        let apps = [
            entry("org.deskflow.deskflow.desktop", "deskflow"),
            entry("foot-server.desktop", "foot --server"),
            entry("foot.desktop", "foot"),
            entry("org.telegram.desktop.desktop", "telegram-desktop"),
        ];
        let app = |cmd: &str| command_app(cmd, &apps).map(|a| a.to_string());
        assert_eq!(app("deskflow").as_deref(), Some("org.deskflow.deskflow"));
        assert_eq!(app("/usr/bin/foot -e top").as_deref(), Some("foot"));
        assert_eq!(app("'/usr/bin/foot'").as_deref(), Some("foot"));
        let spaced = app("'/srv/my tools/foot'");
        assert_eq!(spaced.as_deref(), Some("foot"), "a folder with a space");
        assert_eq!(app("firefox https://example.org").as_deref(), Some("firefox"));
        assert_eq!(app("sh -c 'foot; foot'"), None);
        assert_eq!(
            app("wine game.exe").as_deref(),
            Some("wine"),
            "an interpreter scopes as itself"
        );
        assert_eq!(app("python3 tool.py").as_deref(), Some("python3"));
        assert_eq!(
            app("gtk-launch org.deskflow.deskflow").as_deref(),
            Some("org.deskflow.deskflow")
        );
        assert_eq!(app("/usr/bin/gtk-launch -v foot.desktop /tmp/a").as_deref(), Some("foot"));
        assert_eq!(app("gtk-launch missing"), None);
        assert_eq!(
            app("gtk-launch FOOT").as_deref(),
            None,
            "gtk-launch names files case-sensitively"
        );
        assert_eq!(
            app("gtk-launch org.telegram.desktop.desktop").as_deref(),
            Some("org.telegram.desktop")
        );
        assert_eq!(
            app("gtk-launch org.telegram.desktop").as_deref(),
            None,
            "a name ending in .desktop is the file gtk-launch opens"
        );
        assert_eq!(app("GDK_BACKEND=x11 foot"), None);
        assert_eq!(app(""), None);
    }

    #[test]
    fn a_session_restarts_its_target_at_each_start_and_the_log_on_target_only_at_a_log_on() {
        const GRAPHICAL: &str = "graphical-session.target dbus-*-org.a11y.atspi.Registry@*.service";
        for (log_on, desktop_beside, stopped, started) in [
            (true, false, format!("reprise-log-on.target {GRAPHICAL}"), "reprise-log-on.target"),
            (false, false, GRAPHICAL.into(), ""),
            (true, true, "reprise-log-on.target".into(), "reprise-log-on.target"),
            (false, true, String::new(), ""),
        ] {
            let session = |verb: &str, more: &str| {
                let line = format!("systemctl --user {verb} reprise-session.target {more}");
                line.split_whitespace().map(String::from).collect::<Vec<_>>()
            };
            assert_eq!(
                begin_commands(&env(None), log_on, || desktop_beside),
                [session("stop", &stopped), session("--no-block start", started)],
                "log on: {log_on}, beside another desktop: {desktop_beside}"
            );
        }
    }

    #[test]
    fn another_desktop_is_a_graphical_session_without_reprise() {
        let record = |id: &str| {
            match id {
                "1" => "TYPE=wayland\n",
                "2" => "TYPE=wayland\nDESKTOP=KDE\n",
                "3" => "TYPE=x11\nREMOTE=1\n",
                "4" => "TYPE=tty\nREMOTE=1\n",
                "5" => "TYPE=tty\n",
                "6" => "TYPE=wayland\nORIGINAL_TYPE=tty\n",
                "7" => "TYPE=wayland\nDESKTOP=reprise\n",
                "8" => "TYPE=wayland\nORIGINAL_TYPE=tty\nDESKTOP=sway\n",
                _ => "",
            }
            .to_string()
        };
        let asked = std::cell::RefCell::new(Vec::new());
        let beside = |given_way, online: &[&str]| {
            let running_reprise = |ids: &[&str]| {
                asked.borrow_mut().push(ids.join(" "));
                ["6".to_string()].into_iter().collect()
            };
            other_desktop(Some("1"), given_way, online, record, running_reprise)
        };
        assert!(beside(None, &["1", "2"]), "a local Plasma session");
        assert!(beside(None, &["1", "3"]), "a remote X11 session");
        assert!(beside(None, &["1", "8"]), "a compositor that set its text login's type");
        assert!(!beside(None, &["1"]), "its own session");
        assert!(!beside(None, &["1", "4", "5"]), "ssh and text logins");
        assert!(!beside(None, &["1", "6"]), "a session running Reprise");
        assert!(!beside(None, &["1", "7"]), "a Reprise session whose compositor is gone");
        assert!(!beside(Some("2"), &["1", "2"]), "the session given way to");
        assert!(!beside(None, &["1", "9"]), "a session logind has no record of");
        assert_eq!(
            asked.into_inner(),
            ["2", "3", "8", "6"],
            "/proc is walked once, for the graphical sessions left"
        );
    }

    #[test]
    fn outside_a_session_scope_the_own_session_is_xdg_session_id_of_a_reprise_session() {
        let record = |id: &str| {
            match id {
                "4" => "TYPE=wayland\nDESKTOP=reprise\n",
                "2" => "TYPE=wayland\nDESKTOP=KDE\n",
                _ => "",
            }
            .to_string()
        };
        let scope = "0::/user.slice/user-1000.slice/session-3.scope\n";
        let unit = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/reprise.service\n";
        assert_eq!(own_session_id(scope, Some("4"), record), Some("3"));
        assert_eq!(own_session_id(unit, Some("4"), record), Some("4"));
        assert_eq!(own_session_id(unit, None, record), None);
        let own = own_session_id(unit, Some("2"), record);
        assert_eq!(own, None, "a Plasma session's id inherited from the user manager");
        assert!(
            other_desktop(own, None, &["2"], record, |_| HashSet::new()),
            "so Plasma still counts as another desktop"
        );
    }

    #[test]
    fn a_session_with_a_locale_publishes_it_and_empties_the_rest() {
        // So the manager's own `LC_TIME` does not linger.
        let de = SessionEnv {
            locale: vec![("LANG", "de_DE.UTF-8".into()), ("LC_TIME", "C.UTF-8".into())],
            ..env(None)
        };
        let export = export_argv(&de);
        for set in ["LANG=de_DE.UTF-8", "LC_TIME=C.UTF-8", "LC_NUMERIC=", "LANGUAGE="] {
            assert!(export.contains(&set.to_string()), "{set}");
        }
        assert!(!export.contains(&"LANG=".to_string()));
        assert!(
            !export_argv(&env(None)).iter().any(|a| a == "LC_NUMERIC="),
            "a session without LANG leaves the manager's locale"
        );
        let mut c = std::process::Command::new("true");
        with_session_env(&mut c, &de, None);
        assert_eq!(env_of(&c, "LC_NUMERIC"), None, "nothing set empty for a child");
        assert!(
            !end_commands(&de, true, &Beside::Nothing)[1].contains(&"LANG".to_string()),
            "the user manager keeps a locale after the session"
        );

        let get = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
        };
        assert_eq!(
            session_locale(get(&[("LANG", "de_DE.UTF-8"), ("PATH", "/bin")])),
            vec![("LANG", "de_DE.UTF-8".to_string())]
        );
        assert!(
            session_locale(get(&[("LC_TIME", "C.UTF-8")])).is_empty(),
            "no LANG publishes nothing"
        );
    }

    #[test]
    fn user_bin_goes_first_on_path_once() {
        let bin = std::path::Path::new("/home/u/.local/bin");
        let path = |s: &str| Some(std::ffi::OsString::from(s));
        assert_eq!(
            with_user_bin(path("/usr/local/bin:/usr/bin"), bin, true),
            path("/home/u/.local/bin:/usr/local/bin:/usr/bin")
        );
        assert_eq!(
            with_user_bin(None, bin, true),
            path("/home/u/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/bin"),
            "an unset PATH gets the default after the folder"
        );
        assert_eq!(
            with_user_bin(path(""), bin, true),
            path("/home/u/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/bin"),
            "an empty one too, not the current directory"
        );
        assert_eq!(
            with_user_bin(path("/usr/bin:/home/u/.local/bin/"), bin, true),
            None,
            "already on PATH"
        );
        assert_eq!(with_user_bin(path("/usr/bin"), bin, false), None, "no folder");
        assert_eq!(
            with_user_bin(path("/usr/bin"), std::path::Path::new(".local/bin"), true),
            None,
            "a relative HOME adds nothing"
        );
    }

    #[test]
    fn flatpaks_two_export_folders_go_first_on_the_data_dirs_once() {
        let dirs = |s: &str| std::env::split_paths(s).collect::<Vec<_>>();
        let (user, system) =
            ("/home/u/.local/share/flatpak/exports/share", "/var/lib/flatpak/exports/share");
        for (had, gets) in [
            ("/usr/share".to_string(), Some(format!("{user}:{system}:/usr/share"))),
            (format!("{system}/:/usr/share"), Some(format!("{user}:{system}/:/usr/share"))),
            (format!("/opt/x:{user}:{system}"), None),
        ] {
            let got = with_flatpak_exports(dirs(&had), Some("/home/u/.local/share/flatpak".into()));
            assert_eq!(got, gets.map(Into::into), "{had}");
        }
    }

    #[test]
    fn reprise_goes_first_on_the_desktop_names_once() {
        for (had, gets) in [
            ("", Some("reprise")),
            ("sway", Some("reprise:sway")),
            ("GNOME:reprise", None),
            ("Reprise", Some("reprise:Reprise")),
        ] {
            assert_eq!(with_reprise(had).as_deref(), gets, "{had}");
        }
    }

    #[test]
    fn a_login_session_ends_by_unsetting_and_stopping_the_target_portals_and_app_scopes() {
        let every = [
            "WAYLAND_DISPLAY",
            "XDG_CURRENT_DESKTOP",
            "XDG_SESSION_TYPE",
            reprisebus::appearance::ENV,
            "XCURSOR_THEME",
            "XCURSOR_SIZE",
            reprisefs::sysinfo::RENDERER_ENV,
            reprisefs::sysinfo::GL_RENDERER_ENV,
            reprisefs::sysinfo::VERSION_ENV,
            reprisefs::sysinfo::EXE_ENV,
            reprisefs::configfile::ENV,
            "GTK_USE_PORTAL",
            "QT_QPA_PLATFORMTHEME",
            "QT_FONT_DPI",
            "DISPLAY",
            "XAUTHORITY",
            "XDG_SESSION_DESKTOP",
            "XDG_SESSION_CLASS",
            "XDG_SEAT",
            "XDG_SEAT_PATH",
        ];
        let mut empty = argv(&["dbus-update-activation-environment"]);
        empty.extend(every.iter().map(|k| format!("{k}=")));
        let mut unset = argv(&["systemctl", "--user", "unset-environment"]);
        unset.extend(every.iter().map(|s| s.to_string()));
        assert_eq!(
            end_commands(&env(None), true, &Beside::Nothing),
            vec![
                empty,
                unset,
                untheme_portal_gtk(false),
                argv(&["systemctl", "--user", "--no-block", "stop", "xdg-desktop-portal.service"]),
                argv(&[
                    "systemctl",
                    "--user",
                    "--no-block",
                    "stop",
                    "reprise-session.target",
                    "reprise-log-on.target",
                    "dbus-*-org.a11y.atspi.Registry@*.service",
                    "reprise-portal.service",
                    "app-reprise-*.scope",
                ]),
            ]
        );
        for (k, _) in env(Some(":1")).pairs() {
            assert!(every.contains(&k), "{k} is unset at the end");
        }
    }

    const SESSION_3: &str = "0::/user.slice/user-1000.slice/session-3.scope\n";

    /// Answers `record` for session 3.
    fn session_3_record(record: &'static str) -> impl Fn(&str) -> String {
        move |id| {
            assert_eq!(id, "3", "the session of the compositor's cgroup");
            record.to_string()
        }
    }

    #[test]
    fn only_a_reprise_login_session_is_terminated_at_the_end() {
        let login = session_3_record(
            "UID=1000\nTYPE=wayland\nCLASS=user\nSEAT=seat0\nTTY=tty2\nSERVICE=reprise-login\n",
        );
        let e = SessionEnv {
            logind_session: own_session(SESSION_3, 1000, &login),
            reprise_login: true,
            ..env(None)
        };
        assert_eq!(e.logind_session.as_deref(), Some("3"));
        assert_eq!(
            end_commands(&e, true, &Beside::Nothing).last(),
            Some(&argv(&["loginctl", "terminate-session", "3"]))
        );
        assert!(
            !end_commands(&env(None), true, &Beside::Nothing).iter().any(|c| c[0] == "loginctl"),
            "no session, nothing terminated"
        );
    }

    #[test]
    fn a_session_no_display_manager_opened_for_this_user_keeps_its_processes_at_log_off() {
        // logind keeps a text login "tty" even when a shell profile exports `XDG_SESSION_TYPE`.
        for record in [
            "UID=1000\nTYPE=tty\nCLASS=user\nSEAT=seat0\nTTY=tty2\nSERVICE=login\n",
            "UID=1000\nTYPE=wayland\nORIGINAL_TYPE=tty\nSEAT=seat0\nTTY=tty2\nSERVICE=login\n",
            "UID=1000\nTYPE=wayland\nCLASS=user\nSEAT=seat0\nTTY=tty2\nSERVICE=login\n",
            "UID=1000\nTYPE=wayland\nCLASS=user\nREMOTE=1\nSERVICE=sshd\n",
            "UID=1001\nTYPE=wayland\nCLASS=user\nSEAT=seat0\nTTY=tty1\nSERVICE=sddm\n",
            "TYPE=wayland\nCLASS=user\nSEAT=seat0\nTTY=tty1\nSERVICE=sddm\n",
            "UID=1000\nTYPE=wayland\nCLASS=user\nSEAT=seat0\nTTY=tty1\n",
            "",
        ] {
            let e = SessionEnv {
                logind_session: own_session(SESSION_3, 1000, session_3_record(record)),
                ..env(None)
            };
            assert_eq!(leftovers_session(&e, true), None, "{record:?}");
            assert!(e.is_text_login(), "{record:?}");
        }
    }

    #[test]
    fn another_display_managers_session_ends_its_leftovers_and_is_not_terminated() {
        // The display manager's helper sits in the session's scope and must see us exit.
        let record = "UID=1000\nTYPE=wayland\nCLASS=user\nSEAT=seat0\nTTY=tty1\nSERVICE=sddm\n";
        let session = own_session(SESSION_3, 1000, session_3_record(record));
        let sddm = SessionEnv { logind_session: session, ..env(None) };
        assert!(!end_commands(&sddm, true, &Beside::Nothing).iter().any(|c| c[0] == "loginctl"));
        assert_eq!(leftovers_session(&sddm, true), Some("3"));
        assert_eq!(leftovers_session(&sddm, false), None, "end_processes off");
        let login = SessionEnv { reprise_login: true, ..sddm };
        assert_eq!(leftovers_session(&login, true), None, "reprise-login");
        assert_eq!(leftovers_session(&env(None), true), None, "a TTY start");
        let remote = "UID=1000\nTYPE=wayland\nREMOTE=1\nSERVICE=reprise-login-remote\n";
        let own = own_session(SESSION_3, 1000, session_3_record(remote));
        assert_eq!(own.as_deref(), Some("3"), "reprise-login's remote session");
        let app = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/x.scope\n";
        assert_eq!(own_session(app, 1000, |_| unreachable!()), None, "no session");
    }

    #[test]
    fn leftovers_are_the_scopes_processes_but_the_compositor_and_its_ancestors() {
        // sddm 5 > sddm-helper 10 > reprise 20 > child 30; 40 was reparented to init, and 0 is
        // outside the pid namespace.
        let parent = |pid| match pid {
            10 => Some(5),
            20 => Some(10),
            30 => Some(20),
            5 | 40 => Some(1),
            _ => None,
        };
        assert_eq!(leftovers([0, 1, 10, 20, 30, 40], 20, parent), vec![30, 40]);
        assert_eq!(parent_of(std::process::id()), Some(std::os::unix::process::parent_id()));
    }

    fn sleeper(ignores_term: bool) -> std::process::Child {
        let mut c = std::process::Command::new("sleep");
        c.arg("600");
        if ignores_term {
            // SAFETY: signal is async-signal-safe; an ignored signal stays ignored across exec.
            unsafe {
                c.pre_exec(|| {
                    libc::signal(libc::SIGTERM, libc::SIG_IGN);
                    Ok(())
                })
            };
        }
        c.spawn().unwrap()
    }

    /// The signal; None while `child` still runs after `within`.
    fn ended_by(child: &mut std::process::Child, within: std::time::Duration) -> Option<i32> {
        use std::os::unix::process::ExitStatusExt;
        let until = std::time::Instant::now() + within;
        while std::time::Instant::now() < until {
            if let Some(st) = child.try_wait().unwrap() {
                return st.signal();
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        None
    }

    fn own_scope() -> String {
        let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap();
        let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"));
        path.expect("a cgroup v2 path").to_string()
    }

    #[test]
    fn a_leftover_ends_on_sigterm_and_one_ignoring_it_is_killed_after_the_grace() {
        let mut polite = sleeper(false);
        let mut stubborn = sleeper(true);
        let grace = std::time::Duration::from_millis(300);
        Leftovers::term(vec![polite.id(), stubborn.id()], &own_scope(), grace).finish();
        let within = std::time::Duration::from_secs(5);
        assert_eq!(ended_by(&mut polite, within), Some(libc::SIGTERM));
        let stubborn_end = ended_by(&mut stubborn, within);
        if stubborn_end.is_none() {
            let _ = stubborn.kill();
        }
        assert_eq!(stubborn_end, Some(libc::SIGKILL));
    }

    #[test]
    fn a_pid_outside_the_scope_is_not_signalled() {
        let mut other = sleeper(false);
        let grace = std::time::Duration::ZERO;
        Leftovers::term(vec![other.id()], "/not/the/session.scope", grace).finish();
        let ended = ended_by(&mut other, std::time::Duration::from_millis(300));
        let _ = other.kill();
        let _ = other.wait();
        assert_eq!(ended, None, "a process in another cgroup keeps running");
    }

    #[test]
    fn a_leftover_in_a_sub_cgroup_of_the_scope_is_signalled() {
        let mut below = sleeper(false);
        let own = own_scope();
        let (scope, _) = own.rsplit_once('/').expect("a cgroup below the root");
        Leftovers::term(vec![below.id()], scope, std::time::Duration::ZERO).finish();
        let ended = ended_by(&mut below, std::time::Duration::from_secs(5));
        let _ = below.kill();
        let _ = below.wait();
        assert_eq!(ended, Some(libc::SIGTERM));
        assert!(!within_cgroup("/u.slice/session-3.scope2", "/u.slice/session-3.scope"));
    }

    #[test]
    fn the_sweep_reads_every_cgroup_below_the_session_scope() {
        let path = "/user.slice/user-1000.slice/session-3.scope/payload";
        assert_eq!(session_scope(path), Some("/user.slice/user-1000.slice/session-3.scope"));
        let app = "/user.slice/user-1000.slice/user@1000.service/app.slice/x.scope";
        assert_eq!(session_scope(app), None);
        let root = crate::harness::scratch_dir("cgroup-tree");
        for (dir, procs) in
            [("", "10\n"), ("payload", "20\n"), ("sibling", "30\n31\n"), ("sibling/deeper", "40\n")]
        {
            root.join(dir).file("cgroup.procs", procs);
        }
        let mut pids = cgroup_tree_procs(&root);
        pids.sort_unstable();
        assert_eq!(pids, [10, 20, 30, 31, 40]);
    }

    #[test]
    fn without_end_processes_the_app_scopes_and_session_outlive_the_end() {
        let e = SessionEnv { logind_session: Some("3".into()), reprise_login: true, ..env(None) };
        let cmds = end_commands(&e, false, &Beside::Nothing);
        assert!(!cmds.iter().any(|c| c[0] == "loginctl"));
        assert_eq!(
            cmds.last(),
            Some(&argv(&[
                "systemctl",
                "--user",
                "--no-block",
                "stop",
                "reprise-session.target",
                "reprise-log-on.target",
                "dbus-*-org.a11y.atspi.Registry@*.service",
                "reprise-portal.service",
            ]))
        );
        assert_eq!(stale_scopes_command(&e, false, ALONE, false), None);
    }

    #[test]
    fn a_session_starts_by_stopping_app_scopes_left_by_the_last() {
        assert_eq!(
            stale_scopes_command(&env(None), true, ALONE, false),
            Some(argv(&["systemctl", "--user", "--no-block", "stop", "app-reprise-*.scope",]))
        );
    }

    #[test]
    fn a_text_login_beside_another_reprise_session_publishes_and_restarts_nothing() {
        let e = SessionEnv { defers_user_units: true, ..env(None) };
        assert_eq!(
            begin_commands(&e, true, || panic!("a deferring session reads no logind")),
            Vec::<Vec<String>>::new()
        );
    }

    #[test]
    fn a_text_login_stops_publishing_once_a_login_managers_reprise_session_runs() {
        let publishes = |e: &SessionEnv, taken_over: bool| {
            owns_user_manager(e, |to| taken_over && to == GivesWay::LoginManager)
        };
        let tty = env(None);
        assert!(publishes(&tty, false), "alone, a text login publishes");
        assert!(!publishes(&tty, true), "taken over, it leaves the variables");
        let dm = SessionEnv { logind_session: Some("7".into()), ..env(None) };
        assert!(publishes(&dm, true), "a login manager's session publishes beside an older one");
        assert!(
            !owns_user_manager(&dm, |to| to == GivesWay::NewerLoginManager),
            "a newer login manager's session owns the variables"
        );
    }

    #[test]
    fn user_manager_commands_are_told_apart_behind_any_wrapper() {
        let reaches = |program: &str, args: &[&str]| {
            let mut c = std::process::Command::new(program);
            c.args(args);
            reaches_user_manager(&c)
        };
        let guarded: [(&str, &[&str]); 9] = [
            ("systemctl", &["--user", "unset-environment", "DISPLAY"]),
            ("/usr/bin/dbus-update-activation-environment", &["--systemd"]),
            ("loginctl", &["terminate-session", "7"]),
            ("sh", &["-c", "true && systemctl --user daemon-reload"]),
            ("env", &["FOO=1", "systemctl", "--user", "start", "x"]),
            ("setsid", &["/usr/bin/systemd-run", "--user", "true"]),
            ("dash", &["-ec", "'systemctl' --user daemon-reload"]),
            ("sh", &["-lc", "echo `loginctl list-sessions`"]),
            ("xterm", &["-e", "systemctl"]),
        ];
        for (program, args) in guarded {
            assert!(reaches(program, args), "{program} {args:?} is refused");
        }
        assert!(!reaches("sh", &["-c", "read p; echo '= 7'"]));
        assert!(!reaches("mysystemctl", &["--systemctl-like"]));
    }

    #[test]
    fn a_test_build_refuses_to_start_a_user_manager_command_and_lists_it() {
        // Runs in a child: the listed refusal would fail every harness dropped after it.
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        let mut c = std::process::Command::new("systemctl");
        c.args(["--user", "show-environment"]);
        let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            start(c, "systemctl", None, None, None)
        }));
        assert!(started.is_err(), "the guard panics");
        assert_eq!(refused_user_manager().len(), 1);
    }

    #[test]
    fn a_command_that_hangs_or_does_not_start_holds_no_later_one_up() {
        let done = crate::harness::scratch().join("run-within-done");
        let _ = std::fs::remove_file(&done);
        let cmds = [
            argv(&["/nonexistent/reprise-end"]),
            argv(&["sleep", "30"]),
            argv(&["touch", done.to_str().unwrap()]),
        ];
        let start = std::time::Instant::now();
        run_within(&cmds, std::time::Duration::from_millis(50));
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "the sleep was waited for");
        reprisebus::testbus::until("the last command", || done.exists());
    }

    #[test]
    fn a_test_build_holds_the_session_end_commands() {
        user_manager_calls();
        let e = env(Some(":1"));
        export_session_env(&e);
        run_to_end(&argv(&["systemctl", "--user", "daemon-reload"]));
        end_session_env(&e, false);
        let mut expected = vec![export_argv(&e), argv(&["systemctl", "--user", "daemon-reload"])];
        expected.extend(end_commands(&e, false, &beside_at_end(&e)));
        assert_eq!(user_manager_calls(), expected);
    }

    #[test]
    fn a_session_ending_beside_another_reprise_session_stops_only_its_own_scopes() {
        let dm = SessionEnv {
            logind_session: Some("7".into()),
            reprise_login: true,
            session_id: Some("7".into()),
            ..env(None)
        };
        assert_eq!(
            end_commands(&dm, true, &Beside::Reprise),
            vec![
                argv(&["systemctl", "--user", "--no-block", "stop", "app-reprise-*-s7x*.scope"]),
                argv(&["loginctl", "terminate-session", "7"]),
            ]
        );
        let tty = SessionEnv { session_id: Some("9".into()), defers_user_units: true, ..env(None) };
        assert_eq!(
            end_commands(&tty, true, &Beside::Reprise),
            vec![argv(&["systemctl", "--user", "--no-block", "stop", "app-reprise-*-s9x*.scope"])]
        );
        assert_eq!(end_commands(&tty, false, &Beside::Reprise), Vec::<Vec<String>>::new());
    }

    fn owned_vars(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn a_session_ending_beside_another_desktop_hands_back_its_variables_and_leaves_its_units() {
        // The frontend stays unless it runs with this session's display.
        let version = reprisefs::sysinfo::VERSION_ENV;
        let desktop = |frontend_ours| {
            Beside::Desktop(DesktopBeside {
                manager: Some(owned_vars(&[
                    ("WAYLAND_DISPLAY", "wayland-9"),
                    ("XDG_CURRENT_DESKTOP", "reprise"),
                    ("DISPLAY", ":0"),
                    (version, crate::version()),
                    ("PATH", "/usr/bin"),
                ])),
                replaced: Some(owned_vars(&[
                    ("WAYLAND_DISPLAY", "wayland-0"),
                    ("XDG_CURRENT_DESKTOP", "KDE"),
                    ("DISPLAY", ":0"),
                ])),
                frontend_ours,
            })
        };
        let e = env(Some(":1"));
        let theirs = ["WAYLAND_DISPLAY=wayland-0", "XDG_CURRENT_DESKTOP=KDE"];
        let emptied = format!("{version}=");
        let start = [
            argv(&["dbus-update-activation-environment", theirs[0], theirs[1], &emptied]),
            argv(&["systemctl", "--user", "set-environment", theirs[0], theirs[1]]),
            argv(&["systemctl", "--user", "unset-environment", version]),
            untheme_portal_gtk(true),
        ];
        let stop = ["systemctl", "--user", "--no-block", "stop"];
        let session_units =
            ["reprise-session.target", "reprise-log-on.target", "reprise-portal.service"];
        let scopes = "app-reprise-*.scope";
        assert_eq!(
            end_commands(&e, true, &desktop(false)),
            [&start[..], &[argv(&[&stop[..], &session_units, &[scopes]].concat())]].concat()
        );
        assert_eq!(
            end_commands(&e, true, &desktop(true)),
            [
                &start[..],
                &[argv(
                    &[&stop[..], &session_units, &["xdg-desktop-portal.service", scopes]].concat()
                )]
            ]
            .concat()
        );
    }

    #[test]
    fn a_start_beside_another_desktop_keeps_the_values_it_publishes_over_but_a_reprise_sessions() {
        let desktop = owned_vars(&[
            ("WAYLAND_DISPLAY", "wayland-0"),
            ("PATH", "/usr/bin"),
            ("XDG_CURRENT_DESKTOP", "KDE"),
            ("QT_QPA_PLATFORMTHEME", "kde"),
        ]);
        assert_eq!(
            replaced(&desktop),
            Some(owned_vars(&[
                ("WAYLAND_DISPLAY", "wayland-0"),
                ("XDG_CURRENT_DESKTOP", "KDE"),
                ("QT_QPA_PLATFORMTHEME", "kde"),
            ]))
        );
        let reprise = [desktop, owned_vars(&[(reprisefs::sysinfo::VERSION_ENV, "1")])].concat();
        assert_eq!(replaced(&reprise), None);
    }

    /// The frontend is the other desktop's, and no app scopes stop.
    fn end_beside(set: &[&str], unset: Vec<String>) -> Vec<Vec<String>> {
        let mut out = environment_commands(argv(set), unset);
        out.push(untheme_portal_gtk(true));
        out.push(argv(&[
            "systemctl",
            "--user",
            "--no-block",
            "stop",
            "reprise-session.target",
            "reprise-log-on.target",
            "reprise-portal.service",
        ]));
        out
    }

    fn as_published(env: &SessionEnv) -> Vec<(String, String)> {
        (export_argv(env).iter().skip(2))
            .filter_map(|a| a.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_session_ending_beside_a_desktop_that_started_later_unsets_only_what_names_it() {
        // With no values read at the start, the end can't tell whose the shared variables are.
        let e = env(Some(":1"));
        let mut manager = as_published(&e);
        manager.push(("XDG_SESSION_DESKTOP".into(), "KDE".into()));
        let beside = Beside::Desktop(DesktopBeside {
            manager: Some(manager),
            replaced: None,
            frontend_ours: false,
        });
        let unset = [
            "WAYLAND_DISPLAY",
            "XDG_CURRENT_DESKTOP",
            reprisebus::appearance::ENV,
            reprisefs::sysinfo::RENDERER_ENV,
            reprisefs::sysinfo::GL_RENDERER_ENV,
            reprisefs::sysinfo::VERSION_ENV,
            reprisefs::sysinfo::EXE_ENV,
            reprisefs::configfile::ENV,
            "DISPLAY",
            "XAUTHORITY",
        ];
        assert_eq!(end_commands(&e, false, &beside), end_beside(&[], argv(&unset)));
    }

    #[test]
    fn a_session_ending_beside_a_silent_manager_with_nothing_saved_unsets_only_its_own() {
        // The others may be the other desktop's by now.
        let e = env(None);
        let beside =
            Beside::Desktop(DesktopBeside { manager: None, replaced: None, frontend_ours: false });
        let unset =
            (owned_names(&e).into_iter()).filter(|k| k.starts_with("REPRISE_")).map(String::from);
        assert_eq!(end_commands(&e, false, &beside), end_beside(&[], unset.collect()));
    }

    #[test]
    fn a_session_ending_beside_another_desktop_without_the_managers_answer_hands_back_all() {
        let e = env(None);
        let beside = Beside::Desktop(DesktopBeside {
            manager: None,
            replaced: Some(owned_vars(&[
                ("WAYLAND_DISPLAY", "wayland-0"),
                ("XDG_CURRENT_DESKTOP", "KDE"),
                ("XCURSOR_SIZE", "32"),
            ])),
            frontend_ours: false,
        });
        let set = ["WAYLAND_DISPLAY=wayland-0", "XDG_CURRENT_DESKTOP=KDE", "XCURSOR_SIZE=32"];
        let unset = owned_names(&e)
            .into_iter()
            .filter(|k| !["WAYLAND_DISPLAY", "XDG_CURRENT_DESKTOP", "XCURSOR_SIZE"].contains(k))
            .map(String::from);
        assert_eq!(end_commands(&e, false, &beside), end_beside(&set, unset.collect()));
    }

    #[test]
    fn a_session_hands_back_the_other_desktops_variables_that_it_has_none_of() {
        // Its Xwayland gave up, and a login on a text console has no seat path.
        let e = env(None);
        let beside = Beside::Desktop(DesktopBeside {
            manager: Some(as_published(&e)),
            replaced: Some(owned_vars(&[
                ("DISPLAY", ":2"),
                ("XAUTHORITY", "/run/user/1000/xauth_k"),
                ("XDG_SEAT_PATH", "/org/freedesktop/DisplayManager/Seat0"),
            ])),
            frontend_ours: false,
        });
        assert_eq!(
            end_commands(&e, false, &beside)[1],
            argv(&[
                "systemctl",
                "--user",
                "set-environment",
                "DISPLAY=:2",
                "XAUTHORITY=/run/user/1000/xauth_k",
                "XDG_SEAT_PATH=/org/freedesktop/DisplayManager/Seat0",
            ])
        );
    }

    const RUNTIME: &str = "/run/user/1000";
    const ONLINE: [&str; 3] = ["2", "3", "5"];
    /// Started from another desktop's menu, in session 2.
    const KONSOLE: &str = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-org.kde.konsole-1234.scope\n";

    fn in_session(id: &str) -> String {
        format!("0::/user.slice/user-1000.slice/session-{id}.scope\n")
    }

    fn launched_from(id: &str) -> String {
        format!(
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-reprise-reprise\\x2dterminal-s{id}x4d2x1f4x0.scope\n"
        )
    }

    fn stat(pid: u32, state: &str, ticks: u64) -> String {
        format!(
            "{pid} (reprise) {state} 9999 {pid} {pid} 0 -1 4194560 100 0 0 0 10 5 0 0 20 0 12 0 {ticks} 1234 99"
        )
    }

    /// Of uid 1000, serving `wayland-<pid>`.
    fn compositor(pid: u32, cgroup: &str, ticks: u64) -> Proc {
        Proc {
            pid,
            comm: "reprise\n".into(),
            uid: 1000,
            cgroup: cgroup.into(),
            stat: stat(pid, "S", ticks),
            open: vec![
                Open { path: "/dev/dri/card0".into(), id: None },
                display_lock(pid, lock_id(pid)),
            ],
        }
    }

    fn lock_id(n: u32) -> FileId {
        (40, n.into())
    }

    fn display_lock(n: u32, id: FileId) -> Open {
        Open { path: format!("{RUNTIME}/wayland-{n}.lock").into(), id: Some(id) }
    }

    /// Outside a session it launches into session 2's scopes, whose `XDG_SESSION_ID` it inherited.
    fn own_of(p: &Proc) -> Own {
        let session = reprisebus::logind::session_of_cgroup(&p.cgroup).map(String::from);
        Own {
            pid: p.pid,
            comm: p.comm.clone(),
            uid: p.uid,
            launches: session.clone().or(Some("2".into())),
            session,
            runtime: Some(RUNTIME.into()),
            locks: [1, 2, 100, 200].map(lock_id).to_vec(),
            started: start_of(p.pid, &p.stat),
        }
    }

    fn record_of(id: &str) -> String {
        match id {
            "3" => LOGIN_MANAGERS[0].into(),
            "5" => OTHER_SESSIONS[0].into(),
            _ => String::new(),
        }
    }

    /// As another Reprise run.
    fn sees(a: &Proc, others: &[Proc]) -> bool {
        runs_elsewhere(&own_of(a), &ONLINE, others, |_| true)
    }

    /// While both run; a login manager's session never does.
    fn gives_way(a: &Proc, b: &Proc) -> bool {
        let own = own_of(a);
        let to = GivesWay::LoginManagerOrOlder;
        own.session.as_deref() != Some("3")
            && runs_elsewhere(&own, &ONLINE, std::slice::from_ref(b), |r| {
                gives_way_to(to, r, record_of, own.started)
            })
    }

    #[test]
    fn another_reprise_run_is_the_compositor_in_another_online_session_of_the_user() {
        let own = own_of(&compositor(1, &in_session("8"), 10));
        let runs = |p: Proc| runs_elsewhere(&own, &["3", "8"], &[p], |_| true);
        assert!(runs(compositor(2, &in_session("3"), 10)));
        assert!(!runs(compositor(2, &in_session("8"), 10)), "its own session");
        assert!(!runs(compositor(2, &in_session("5"), 10)), "a session that is closing");
        let portal =
            Proc { comm: "reprise-portal\n".into(), ..compositor(2, &in_session("3"), 10) };
        assert!(!runs(portal), "another program");
        let zombie = Proc { stat: stat(2, "Z", 10), ..compositor(2, &in_session("3"), 10) };
        assert!(!runs(zombie), "a compositor that exited");
    }

    #[test]
    fn a_compositor_outside_every_session_counts_only_when_it_serves_a_display_of_the_user() {
        let own = own_of(&compositor(1, &in_session("3"), 10));
        let runs = |p: Proc| runs_elsewhere(&own, &ONLINE, &[p], |_| true);
        let unscoped = || compositor(2, KONSOLE, 10);
        assert!(runs(unscoped()));
        assert!(runs(compositor(2, &launched_from("5"), 10)), "launched from another session");
        assert!(
            !runs(compositor(2, &launched_from("3"), 10)),
            "launched from this session, whose end stops it"
        );
        let greeter = Proc {
            uid: 967,
            open: vec![Open { path: "/run/user/967/wayland-2.lock".into(), id: Some((40, 9672)) }],
            ..unscoped()
        };
        assert!(!runs(greeter), "the login screen's compositor");
        let fork = Proc {
            stat: stat(2, "S", 10).replacen(" 9999 ", " 1 ", 1),
            ..compositor(2, KONSOLE, 10)
        };
        let own_unscoped = Own { session: None, ..own.clone() };
        assert_eq!(parent_in_stat(&fork.stat), Some(1));
        assert!(
            !runs_elsewhere(&own_unscoped, &ONLINE, &[fork], |_| true),
            "a fork of this compositor before its exec"
        );
        for open in [
            Vec::new(),
            vec![display_lock(2, (41, 2))],
            vec![Open { path: format!("{RUNTIME}/wayland-2.lock").into(), id: None }],
        ] {
            let test = Proc { open: open.clone(), ..unscoped() };
            assert!(!runs(test), "no display lock of the user: {open:?}");
        }
        let other_name = Proc { open: vec![display_lock(9, lock_id(2))], ..unscoped() };
        assert!(runs(other_name), "the lock is told by its identity");
        let zombie = Proc { stat: stat(2, "Z", 10), ..unscoped() };
        assert!(!runs(zombie), "a compositor that exited");
        let renamed = Proc { comm: "reprise-test\n".into(), ..unscoped() };
        assert!(!runs(renamed), "another program");
        let unparsed = Proc { stat: "2 (reprise) S".into(), ..unscoped() };
        assert!(!runs(unparsed), "a start time that does not parse");
        assert!(!runs_elsewhere(&own_of(&unscoped()), &ONLINE, &[unscoped()], |_| true), "itself");
        let no_locks = Own { locks: Vec::new(), ..own.clone() };
        assert!(!runs_elsewhere(&no_locks, &ONLINE, &[unscoped()], |_| { true }));
    }

    #[test]
    fn the_display_locks_are_the_wayland_n_lock_files_of_the_runtime_directory() {
        use std::os::unix::fs::MetadataExt;
        let dir = crate::harness::scratch_dir("display-locks");
        for f in ["wayland-1.lock", "wayland-1", "wayland-x.lock", "settings.lock"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let m = std::fs::metadata(dir.join("wayland-1.lock")).unwrap();
        assert_eq!(display_locks(&dir), [(m.dev(), m.ino())]);
    }

    /// Shows this process as `reprise` in user-manager unit `unit`, with `lock` open as fd 3.
    fn fake_proc(name: &str, unit: &str, lock: &std::path::Path) -> std::path::PathBuf {
        let proc = crate::harness::scratch().join(name);
        let dir = proc.join(std::process::id().to_string());
        std::fs::create_dir_all(dir.join("fd")).unwrap();
        std::fs::create_dir_all(dir.join("root")).unwrap();
        let pid = std::process::id();
        std::fs::write(dir.join("comm"), "reprise\n").unwrap();
        std::fs::write(dir.join("stat"), stat(pid, "S", 10)).unwrap();
        let slice = "/user.slice/user-1000.slice/user@1000.service/app.slice";
        std::fs::write(dir.join("cgroup"), format!("0::{slice}/{unit}\n")).unwrap();
        std::fs::write(dir.join("status"), format!("NSpid:\t{pid}\n")).unwrap();
        std::os::unix::fs::symlink(lock, dir.join("fd/3")).unwrap();
        proc
    }

    #[test]
    fn the_walk_finds_a_host_run_that_holds_the_real_lock_and_no_sandboxed_one() {
        let runtime = crate::harness::scratch().join("walk-runtime");
        let private = crate::harness::scratch().join("walk-private");
        for d in [&runtime, &private] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("wayland-1.lock"), "").unwrap();
        }
        let real = runtime.join("wayland-1.lock");
        let own = Own {
            pid: 1,
            comm: "reprise\n".into(),
            uid: rustix::process::getuid().as_raw(),
            session: Some("3".into()),
            launches: Some("3".into()),
            locks: display_locks(&runtime),
            runtime: Some(runtime.clone()),
            started: Some(Started { ticks: 5, pid: 1 }),
        };
        let found = |proc: &std::path::Path| {
            let procs = procs_like(proc, &own);
            runs_elsewhere(&own, &ONLINE, &procs, |_| true)
        };
        let unit = "reprise-headless.service";
        assert!(found(&fake_proc("walk-host", unit, &real)));
        let copy = private.join("wayland-1.lock");
        assert!(!found(&fake_proc("walk-copy", unit, &copy)), "a private copy of the lock's path");
        let flatpak = "app-flatpak-org.example.App-4242.scope";
        let sandboxed = fake_proc("walk-flatpak", flatpak, &real);
        let pid = std::process::id();
        let pidfd = reprisebus::pidfd::open(pid).unwrap();
        assert!(
            Proc::read(&sandboxed, pid, std::os::fd::AsFd::as_fd(&pidfd), &own).is_none(),
            "a Flatpak app is dropped before its descriptors are read"
        );
    }

    #[test]
    fn a_start_time_is_field_22_of_the_stat_listing() {
        let listing = stat(7, "S", 4242).replace("(reprise)", "(a) S (b)");
        assert_eq!(start_of(7, &listing), Some(Started { ticks: 4242, pid: 7 }));
        assert!(!stat_exited(&listing));
        assert!(stat_exited(&stat(7, "X", 1)));
        assert_eq!(start_of(7, "7 (reprise) S 1"), None);
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Kind {
        Unscoped,
        TextLogin,
        LoginManager,
    }

    /// Unscoped runs outside every session's scope; session 3 is one sddm opened, 5 a text login.
    fn run_of_kind(kind: Kind, pid: u32, ticks: u64) -> (Proc, SessionEnv) {
        let (cgroup, env) = match kind {
            Kind::Unscoped => {
                (KONSOLE.to_string(), SessionEnv { session_id: Some("2".into()), ..env(None) })
            }
            Kind::TextLogin => {
                (in_session("5"), SessionEnv { session_id: Some("5".into()), ..env(None) })
            }
            Kind::LoginManager => (
                in_session("3"),
                SessionEnv {
                    logind_session: Some("3".into()),
                    session_id: Some("3".into()),
                    ..env(None)
                },
            ),
        };
        (compositor(pid, &cgroup, ticks), env)
    }

    /// With another Reprise run beside it or none.
    fn end_of(env: &SessionEnv, beside_reprise: bool) -> Vec<String> {
        let beside = if beside_reprise { Beside::Reprise } else { Beside::Nothing };
        end_commands(env, true, &beside).concat()
    }

    #[test]
    fn a_run_outside_every_session_shares_the_user_manager_with_each_kind_of_run() {
        // The other kind, whether the unscoped run starts first, then who publishes at its start
        // and who owns the user manager while both run.
        let rows = [
            (Kind::Unscoped, true, ["unscoped"; 2]),
            (Kind::Unscoped, false, ["other"; 2]),
            (Kind::TextLogin, true, ["unscoped"; 2]),
            (Kind::TextLogin, false, ["other"; 2]),
            (Kind::LoginManager, true, ["both", "other"]),
            (Kind::LoginManager, false, ["other"; 2]),
        ];
        for (kind, unscoped_first, [publishes, owner]) in rows {
            let (u_ticks, o_ticks) = if unscoped_first { (10, 20) } else { (20, 10) };
            let (u, u_env) = run_of_kind(Kind::Unscoped, 100, u_ticks);
            let (o, o_env) = run_of_kind(kind, 200, o_ticks);
            let defers = |p: &Proc, env: &SessionEnv, first: bool| {
                env.is_text_login()
                    && !first
                    && sees(p, std::slice::from_ref(if p.pid == 100 { &o } else { &u }))
            };
            let published =
                match (defers(&u, &u_env, unscoped_first), defers(&o, &o_env, !unscoped_first)) {
                    (false, false) => "both",
                    (false, true) => "unscoped",
                    (true, false) => "other",
                    (true, true) => "neither",
                };
            assert_eq!(published, publishes, "{kind:?} unscoped first: {unscoped_first}");
            let owns = match (gives_way(&u, &o), gives_way(&o, &u)) {
                (false, true) => "unscoped",
                (true, false) => "other",
                (false, false) => "both",
                (true, true) => "neither",
            };
            assert_eq!(owns, owner, "{kind:?} unscoped first: {unscoped_first}");
            for unscoped_ends_first in [true, false] {
                let [(first, first_env), (last, last_env)] = if unscoped_ends_first {
                    [(&u, &u_env), (&o, &o_env)]
                } else {
                    [(&o, &o_env), (&u, &u_env)]
                };
                let case = format!("{kind:?} unscoped ends first: {unscoped_ends_first}");
                assert!(sees(first, std::slice::from_ref(last)), "{case}");
                let end = end_of(first_env, true);
                for left in [SESSION_TARGET, "unset-environment", "set-environment"] {
                    assert!(!end.iter().any(|a| a == left), "{case}: {end:?}");
                }
                assert!(!sees(last, &[]), "{case}");
                let end = end_of(last_env, false);
                assert!(end.iter().any(|a| a == SESSION_TARGET), "{case}: {end:?}");
            }
        }
    }

    #[test]
    fn of_two_text_logins_that_see_each_other_exactly_one_gives_way() {
        let kinds = [Kind::Unscoped, Kind::TextLogin];
        for a_kind in kinds {
            for b_kind in kinds {
                for (a_ticks, b_ticks) in [(10, 20), (20, 10), (15, 15)] {
                    for (a_pid, b_pid) in [(100, 200), (200, 100)] {
                        let (a, _) = run_of_kind(a_kind, a_pid, a_ticks);
                        let b = if b_kind == a_kind && b_kind == Kind::TextLogin {
                            compositor(b_pid, &in_session("2"), b_ticks)
                        } else {
                            run_of_kind(b_kind, b_pid, b_ticks).0
                        };
                        let case = format!(
                            "{a_kind:?} at {a_ticks} pid {a_pid}, {b_kind:?} at {b_ticks} pid {b_pid}"
                        );
                        assert!(
                            sees(&a, std::slice::from_ref(&b))
                                && sees(&b, std::slice::from_ref(&a)),
                            "{case}"
                        );
                        assert!(gives_way(&a, &b) != gives_way(&b, &a), "{case}");
                        let older = (a_ticks, a_pid) < (b_ticks, b_pid);
                        assert_eq!(gives_way(&b, &a), older, "the later one gives way: {case}");
                    }
                }
            }
        }
    }

    #[test]
    fn an_unknown_start_counts_as_before() {
        let at = Some(Started { ticks: 10, pid: 1 });
        assert!(started_before(None, at), "an unknown start gives way");
        assert!(started_before(at, None));
    }

    const LOGIN_MANAGERS: [&str; 4] = [
        "UID=1000\nTYPE=wayland\nCLASS=user\nSEAT=seat0\nTTY=tty1\nSERVICE=sddm\n",
        "UID=1000\nTYPE=wayland\nCLASS=user\nSEAT=seat0\nTTY=tty2\nSERVICE=reprise-login\n",
        "UID=1000\nTYPE=wayland\nCLASS=user\nREMOTE=1\nSERVICE=reprise-login-remote\n",
        "UID=1000\nTYPE=wayland\nCLASS=user\nSEAT=seat0\nTTY=tty1\nSERVICE=gdm-password\n",
    ];

    const OTHER_SESSIONS: [&str; 9] = [
        "UID=1000\nTYPE=wayland\nORIGINAL_TYPE=tty\nSEAT=seat0\nTTY=tty2\nSERVICE=login\n",
        "UID=1000\nTYPE=wayland\nORIGINAL_TYPE=tty\nSEAT=seat0\nTTY=tty2\nSERVICE=sddm\n",
        "UID=1000\nTYPE=wayland\nCLASS=user\nSEAT=seat0\nTTY=tty2\nSERVICE=login\n",
        "UID=1000\nTYPE=tty\nCLASS=user\nSEAT=seat0\nTTY=tty2\nSERVICE=login\n",
        "UID=1000\nTYPE=wayland\nCLASS=user\nREMOTE=1\nSERVICE=sshd\n",
        "UID=1000\nTYPE=wayland\nORIGINAL_TYPE=tty\nCLASS=user\nREMOTE=1\nSERVICE=sshd\n",
        "UID=1000\nTYPE=wayland\nCLASS=user\nREMOTE=1\nSERVICE=sddm\n",
        "UID=1000\nTYPE=wayland\nCLASS=user\nSEAT=seat0\nTTY=tty1\n",
        "",
    ];

    #[test]
    fn a_text_login_running_reprise_is_not_a_login_managers_session() {
        for record in LOGIN_MANAGERS {
            assert!(login_manager_opened(record), "{record:?}");
        }
        for record in OTHER_SESSIONS {
            assert!(!login_manager_opened(record), "{record:?}");
        }
    }

    #[test]
    fn a_text_login_gives_way_to_the_sessions_that_take_the_user_manager_over() {
        let own = Some(Started { ticks: 200, pid: 6 });
        for record in LOGIN_MANAGERS.into_iter().chain(OTHER_SESSIONS) {
            let theirs = SessionEnv {
                logind_session: own_session(SESSION_3, 1000, |_| record.into()),
                ..env(None)
            };
            let takes_over = !theirs.is_text_login();
            for ticks in [100, 300] {
                let run = Run::Session { id: "3", started: Some(Started { ticks, pid: 3 }) };
                let older = ticks < 200;
                let record_of = |_: &str| record.to_string();
                assert_eq!(
                    gives_way_to(GivesWay::LoginManager, &run, record_of, own),
                    takes_over,
                    "{record:?}"
                );
                assert_eq!(
                    gives_way_to(GivesWay::LoginManagerOrOlder, &run, record_of, own),
                    takes_over || older,
                    "{record:?}"
                );
                assert_eq!(
                    gives_way_to(GivesWay::NewerLoginManager, &run, record_of, own),
                    takes_over && !older,
                    "{record:?}"
                );
            }
        }
        let unscoped = Run::Unscoped(Started { ticks: 100, pid: 3 });
        let no_record = |_: &str| unreachable!("an unscoped run has no session record");
        assert!(!gives_way_to(GivesWay::LoginManager, &unscoped, no_record, own));
        assert!(gives_way_to(GivesWay::LoginManagerOrOlder, &unscoped, no_record, own));
        assert!(!gives_way_to(GivesWay::NewerLoginManager, &unscoped, no_record, own));
    }

    #[test]
    fn with_only_its_own_session_online_a_session_walks_proc_only_for_an_older_run() {
        let own = own_of(&compositor(3, &in_session("3"), 200));
        let newer = compositor(4, &in_session("4"), 300);
        let walks = std::cell::Cell::new(0);
        let runs = |to, online: &[&str]| {
            runs_given_way_to(
                to,
                &own,
                online,
                |_| LOGIN_MANAGERS[0].into(),
                |_| {
                    walks.set(walks.get() + 1);
                    vec![newer.clone()]
                },
            )
        };
        for to in [GivesWay::LoginManager, GivesWay::NewerLoginManager] {
            assert!(!runs(to, &["3"]), "{to:?}");
            assert_eq!(walks.get(), 0, "{to:?} walked /proc");
            assert!(runs(to, &["3", "4"]), "{to:?}");
            assert_eq!(walks.replace(0), 1, "{to:?}");
        }
        runs(GivesWay::LoginManagerOrOlder, &["3"]);
        assert_eq!(walks.get(), 1);
    }

    #[test]
    fn taking_back_unsets_what_another_session_published_and_this_one_does_not() {
        let tty = SessionEnv { login: vec![("XDG_SEAT", "seat0".into())], ..SessionEnv::default() };
        assert_eq!(
            unset_unpublished(&tty),
            environment_commands(
                Vec::new(),
                argv(&[
                    "QT_FONT_DPI",
                    "DISPLAY",
                    "XAUTHORITY",
                    "XDG_SESSION_DESKTOP",
                    "XDG_SESSION_CLASS",
                    "XDG_SEAT_PATH"
                ])
            )
        );
        let every = SessionEnv {
            x11: Some(X11Env::default()),
            login: FORWARDED.map(|k| (k, String::new())).to_vec(),
            text_size: 200,
            ..SessionEnv::default()
        };
        assert!(unset_unpublished(&every).is_empty());
    }

    #[test]
    fn republishing_unsets_another_desktops_display_and_sets_this_sessions_variables() {
        let env = SessionEnv {
            wayland_display: "wayland-1".into(),
            desktop: "Reprise".into(),
            ..SessionEnv::default()
        };
        let cmds = publish_commands(&env);
        assert_eq!(cmds.len(), 3, "{cmds:?}");
        assert!(cmds[1].iter().any(|a| a == "DISPLAY"), "{:?}", cmds[1]);
        assert_eq!(cmds[2], export_argv(&env));
        assert_eq!(cmds[2][..2], argv(&["dbus-update-activation-environment", "--systemd"])[..]);
        for set in ["WAYLAND_DISPLAY=wayland-1", "XDG_CURRENT_DESKTOP=Reprise"] {
            assert!(cmds[2].iter().any(|a| a == set), "{set}: {:?}", cmds[2]);
        }
    }

    #[test]
    fn a_session_that_gets_no_thread_begins_once_there_is_one() {
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.env.defers_user_units = true;
        h.state.fsjobs.refuse_threads = true;
        let (then, ran) = channel();
        let begun = begin_session(&mut h.state, false, move || _ = then.send(()));
        assert_eq!(h.state.fsjobs.waiting(crate::fsjobs::Queue::Actions), 1);
        h.state.fsjobs.refuse_threads = false;
        h.until("the session begins", |_| ran.try_recv().is_ok());
        h.until("its end is told", |_| {
            begun.try_recv() == Err(std::sync::mpsc::TryRecvError::Disconnected)
        });
    }

    #[test]
    fn a_publish_tells_the_variables_of_the_last_change() {
        // The session whose variables these are is the process's.
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        let x11 = env(Some(":1"));
        let gone = env(None);
        export_session_env(&x11);
        export_session_env(&gone);
        user_manager_calls();
        assert!(publish_live());
        assert_eq!(user_manager_calls(), publish_commands(&gone));
        end_session_env(&gone, false);
        assert!(!publish_live());
    }

    #[test]
    fn a_second_session_leaves_the_running_ones_scopes_unless_bus_and_logind_find_none() {
        for (on_bus, elsewhere) in [(None, false), (Some(true), false), (Some(false), true)] {
            let others = Others { on_bus, elsewhere };
            assert_eq!(
                stale_scopes_command(&env(None), true, others, false),
                None,
                "scopes kept for {on_bus:?} {elsewhere}"
            );
        }
        let deferring = SessionEnv { defers_user_units: true, ..env(None) };
        assert_eq!(stale_scopes_command(&deferring, true, ALONE, false), None);
        assert_eq!(stale_scopes_command(&env(None), true, ALONE, true), None, "after a crash");
        assert!(stale_scopes_command(&env(None), true, ALONE, false).is_some());
    }

    #[test]
    fn only_a_new_look_is_exported() {
        let mut e = env(None);
        let (look, cursor) = (e.look.clone(), e.cursor.clone());
        assert!(!e.set_look(look.clone(), cursor.clone()));
        assert!(e.set_look("{}".into(), cursor), "a new look");
        assert!(e.set_look("{}".into(), ("Adwaita".into(), 32)), "a new pointer");
        for pair in [
            (reprisebus::appearance::ENV, "{}"),
            ("XCURSOR_THEME", "Adwaita"),
            ("XCURSOR_SIZE", "32"),
        ] {
            assert!(e.pairs().contains(&(pair.0, pair.1.into())), "{pair:?}");
        }
    }

    #[test]
    fn command_exports_token_when_given() {
        // A token inherited from what launched Reprise must not leak: only the compositor makes
        // valid ones for its clients. Without X11 its two are removed, not inherited.
        let launch = Launch { token: Some("tok-1".into()), ..Launch::bare(0) };
        let xauth = "/run/user/1000/xauth_reprise-1";
        for (display, launch, token, xauth) in
            [(None, Some(&launch), Some("tok-1"), None), (Some(":1"), None, None, Some(xauth))]
        {
            let c = command("true", &env(display), launch).unwrap();
            for (name, value) in [
                ("XDG_ACTIVATION_TOKEN", token),
                ("DESKTOP_STARTUP_ID", token),
                ("WAYLAND_DISPLAY", Some("wayland-9")),
                ("DISPLAY", display),
                ("XAUTHORITY", xauth),
            ] {
                assert_eq!(env_of(&c, name), Some(value.map(String::from)), "{name} {token:?}");
            }
        }
    }

    #[test]
    fn a_child_gets_the_proxy_file_and_loses_what_it_stopped_setting() {
        let vars = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
        };
        let mut e = env(None);
        let http = ("http_proxy", "http://a:1");
        assert!(e.set_proxy(vars(&[http, ("no_proxy", "localhost")])));
        assert!(!e.set_proxy(vars(&[http, ("no_proxy", "localhost")])));
        let c = command("true", &e, None).unwrap();
        assert_eq!(env_of(&c, "http_proxy"), Some(Some("http://a:1".into())));
        assert_eq!(env_of(&c, "no_proxy"), Some(Some("localhost".into())));
        assert_eq!(env_of(&c, "HTTPS_PROXY"), None, "one never set is inherited");

        assert!(e.set_proxy(vars(&[http])));
        assert!(e.set_proxy(Vec::new()));
        let c = command("true", &e, None).unwrap();
        assert_eq!(e.proxy_gone, ["http_proxy", "no_proxy"]);
        assert_eq!(env_of(&c, "http_proxy"), Some(None));
        assert_eq!(env_of(&c, "no_proxy"), Some(None));

        assert!(e.set_proxy(vars(&[("no_proxy", "x")])));
        assert_eq!(e.proxy_gone, ["http_proxy"]);
        let c = command("true", &e, None).unwrap();
        assert_eq!(env_of(&c, "no_proxy"), Some(Some("x".into())));
    }

    #[test]
    fn command_marks_only_a_start_by_key() {
        let key = |by_key| {
            let launch = Launch { token: Some("t".into()), by_key, ..Launch::bare(0) };
            env_of(
                &command("true", &env(None), Some(&launch)).unwrap(),
                reprisebus::instance::KEYBOARD_LAUNCH_ENV,
            )
        };
        assert_eq!(key(true), Some(Some("1".into())));
        assert_eq!(key(false), Some(None), "a click start removes an inherited mark");
        assert_eq!(
            env_of(
                &command("true", &env(None), None).unwrap(),
                reprisebus::instance::KEYBOARD_LAUNCH_ENV
            ),
            Some(None)
        );
    }

    #[test]
    fn command_marks_only_a_start_of_the_session_restore() {
        let notepad = "reprise-notepad.desktop";
        for (launch, mark) in [
            (Launch::restored(&notepad.parse().unwrap()), Some(notepad.into())),
            (Launch::at_login(), None),
        ] {
            let c = command("true", &env(None), Some(&launch)).unwrap();
            assert_eq!(env_of(&c, reprisebus::instance::RESTORED_ENV), Some(mark));
        }
    }

    #[test]
    fn command_carries_the_desktop_and_its_look() {
        // Through the command, not the process environment.
        let c = command("true", &env(None), None).unwrap();
        assert_eq!(env_of(&c, "XDG_CURRENT_DESKTOP"), Some(Some("reprise".into())));
        assert_eq!(env_of(&c, "XDG_SESSION_TYPE"), Some(Some("wayland".into())));
        assert_eq!(env_of(&c, "XDG_SEAT"), Some(Some("seat0".into())));
        assert_eq!(env_of(&c, reprisebus::appearance::ENV), Some(Some("{ glass = {} }".into())));
        assert_eq!(
            env_of(&c, reprisefs::configfile::ENV),
            Some(Some("/srv/test/config.toml".into())),
            "the compositor's config file"
        );
    }

    #[test]
    fn qt_takes_the_portal_under_any_look_unless_the_session_names_a_theme() {
        let named = |theme: &str| SessionEnv { qt_platform_theme: theme.into(), ..env(None) };
        let reprise = SessionEnv { qt_generated: Some("qt5ct"), ..named("reprise") };
        let inherited = SessionEnv { qt_inherited: true, ..env(None) };
        for (e, want) in [
            (env(None), Some("xdgdesktopportal")),
            (named("qt6ct"), Some("qt6ct")),
            // "reprise" takes the tool holding the generated palette.
            (reprise, Some("qt5ct")),
            // The child and the user manager keep the session's own value.
            (inherited, None),
        ] {
            let child = env_of(&command("true", &e, None).unwrap(), "QT_QPA_PLATFORMTHEME");
            assert_eq!(child, want.map(|w| Some(w.to_string())), "a child with {want:?}");
            let exported = export_argv(&e);
            let exported = exported.iter().find_map(|a| a.strip_prefix("QT_QPA_PLATFORMTHEME="));
            assert_eq!(exported, want, "the activation environment");
            let unset = &end_commands(&e, false, &Beside::Nothing)[1];
            let unset = unset.iter().any(|a| a == "QT_QPA_PLATFORMTHEME");
            assert_eq!(unset, want.is_some(), "a published {want:?} goes at the end");
        }
    }

    #[test]
    fn set_qt_reports_a_change_only_when_the_published_value_moves() {
        let mut e = env(None);
        assert!(!e.set_qt("auto", None, 100));
        assert!(!e.set_qt("reprise", None, 100), "\"reprise\" with no tool stays on the portal");
        assert!(e.set_qt("reprise", Some("qt6ct"), 100));
        assert_eq!(e.qt_published(), Some("qt6ct"));
        assert!(!e.set_qt("reprise", Some("qt6ct"), 100));
        assert!(e.set_qt("auto", None, 100));
        assert_eq!(e.qt_published(), Some("xdgdesktopportal"));
        assert!(e.set_qt("auto", None, 150), "the text size moves");
        assert!(!e.set_qt("auto", None, 150));
        assert!(e.set_qt("reprise", Some("qt6ct"), 150), "the generated conf takes the size over");
        assert!(
            !e.set_qt("auto", Some("qt6ct"), 150),
            "a palette written under auto is the same tool"
        );
        assert_eq!(e.qt_published(), Some("qt6ct"));
    }

    #[test]
    fn qt_programs_take_the_text_size_as_font_dpi_outside_the_generated_conf() {
        let dpi = |e: &SessionEnv| {
            (export_argv(e).into_iter())
                .filter(|a| a.starts_with("QT_FONT_DPI="))
                .collect::<Vec<_>>()
        };
        let mut e = env(None);
        assert_eq!(dpi(&e), ["QT_FONT_DPI="], "100% takes back a published value");
        e.set_qt("auto", None, 200);
        assert_eq!(dpi(&e), ["QT_FONT_DPI=192"]);
        assert!(e.pairs().contains(&("QT_FONT_DPI", "192".into())));
        e.set_qt("auto", None, 125);
        assert_eq!(dpi(&e), ["QT_FONT_DPI=120"]);
        e.set_qt("reprise", None, 150);
        assert_eq!(
            dpi(&e),
            ["QT_FONT_DPI=144"],
            "\"reprise\" without qt6ct or qt5ct stays on the portal"
        );
        e.set_qt("reprise", Some("qt6ct"), 150);
        assert_eq!(dpi(&e), ["QT_FONT_DPI="]);
        assert_eq!(e.qt_font_dpi(), None);
        e.set_qt("reprise", Some("qt5ct"), 150);
        assert_eq!(dpi(&e), ["QT_FONT_DPI=144"], "Qt 6 programs cannot load qt5ct");
        assert!(e.set_x11_scaled(true));
        assert_eq!(
            dpi(&e),
            ["QT_FONT_DPI="],
            "Qt under X11 would take it in place of the scale's Xft.dpi"
        );
        assert!(!e.set_x11_scaled(true));
        assert!(e.set_x11_scaled(false));

        let inherited = SessionEnv { text_size: 200, qt_font_dpi_inherited: true, ..env(None) };
        assert_eq!(dpi(&inherited), Vec::<String>::new());
        let unsets = |e: &SessionEnv| {
            end_commands(e, false, &Beside::Nothing)[1].contains(&"QT_FONT_DPI".to_string())
        };
        assert!(unsets(&env(None)), "the published value goes at the end");
        assert!(!unsets(&inherited), "the user manager keeps a value Reprise never published");
    }

    #[test]
    fn the_gtk_portal_backend_takes_the_theme_through_a_drop_in() {
        let runtime = crate::harness::scratch_dir("portal-gtk");
        let file = runtime.join("systemd/user/xdg-desktop-portal-gtk.service.d/reprise.conf");
        let read = || std::fs::read_to_string(&file).unwrap();
        assert!(write_portal_gtk_drop_in(&runtime, "Adwaita-dark").unwrap());
        assert_eq!(read(), "[Service]\nEnvironment=\"GTK_THEME=Adwaita-dark\"\n");
        assert!(
            !write_portal_gtk_drop_in(&runtime, "Adwaita-dark").unwrap(),
            "the same theme leaves the backend running"
        );
        assert!(write_portal_gtk_drop_in(&runtime, "Adwaita").unwrap());
        assert_eq!(read(), "[Service]\nEnvironment=\"GTK_THEME=Adwaita\"\n");
        assert!(write_portal_gtk_drop_in(&runtime, r#"My "50%" \theme"#).unwrap());
        assert_eq!(
            read(),
            "[Service]\nEnvironment=\"GTK_THEME=My \\\"50%%\\\" \\\\theme\"\n",
            "quotes and backslashes escaped, % doubled"
        );
        let script = format!("systemctl() {{ echo \"$@\"; }}; {}", untheme_portal_gtk(true)[2]);
        let out = std::process::Command::new("sh")
            .args(["-c", &script])
            .env("XDG_RUNTIME_DIR", &runtime)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "--user daemon-reload\n--user --no-block try-restart xdg-desktop-portal-gtk.service\n"
        );
        assert!(!file.exists(), "the session's end takes the theme back");
    }

    #[test]
    fn requests_during_a_run_make_one_more_run() {
        use std::sync::atomic::AtomicUsize;
        static RUNS: AtomicUsize = AtomicUsize::new(0);
        static HOLD: std::sync::Mutex<()> = std::sync::Mutex::new(());
        static RERUN: super::LazyLock<super::Rerun> = super::LazyLock::new(|| {
            super::Rerun::new("test", || {
                RUNS.fetch_add(1, Ordering::SeqCst);
                drop(super::lock(&HOLD));
            })
        });
        let runs_after = || {
            RERUN.worker.send(|| ()).wait(reprisebus::testbus::CEILING).expect("the runs end");
            RUNS.load(Ordering::SeqCst)
        };
        let held = super::lock(&HOLD);
        RERUN.request();
        reprisebus::testbus::until("the first run", || RUNS.load(Ordering::SeqCst) == 1);
        for _ in 0..5 {
            RERUN.request();
        }
        drop(held);
        assert_eq!(runs_after(), 2);
        RERUN.request();
        assert_eq!(runs_after(), 3, "idle again");
    }

    #[test]
    fn detached_child_has_its_own_session_and_no_stdin() {
        let script = "cut -d' ' -f6 /proc/self/stat; readlink /proc/self/fd/0; \
                      sed -n 's/^SigIgn:\\s*//p' /proc/self/status";
        let mut c = command_argv("sh", &"sh", &["-c", script], &env(None), None).unwrap();
        c.stdout(std::process::Stdio::piped());
        // SAFETY: between fork and exec; signal is async-signal-safe. It ignores SIGINT in the
        // child only, as a compositor started with `&` would.
        unsafe {
            c.pre_exec(|| {
                libc::signal(libc::SIGINT, libc::SIG_IGN);
                Ok(())
            });
        }
        detach(&mut c);
        let out = c.spawn().unwrap().wait_with_output().unwrap();
        let out = String::from_utf8(out.stdout).unwrap();
        let mut lines = out.lines();
        let sid: libc::pid_t = lines.next().unwrap().parse().unwrap();
        // SAFETY: getsid(0) only reads the calling process's session id.
        let ours = unsafe { libc::getsid(0) };
        assert_ne!(sid, ours);
        assert_eq!(lines.next(), Some("/dev/null"));
        let ignored = u64::from_str_radix(lines.next().unwrap(), 16).unwrap();
        assert_eq!(ignored & (1 << (libc::SIGINT - 1)), 0);
    }

    /// Returns what `c` printed through [`spawn_detached`].
    fn detached_output(c: &std::process::Command) -> String {
        use std::io::Read;
        use std::os::fd::{AsFd, FromRawFd, OwnedFd};
        let mut fds = [0; 2];
        // SAFETY: `fds` is the two-fd out-param pipe2 fills.
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        // SAFETY: pipe2 succeeded, so both fds are open and owned by nothing else.
        let (r, w) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        let pid = spawn_detached(c, None, Some(w.as_fd())).unwrap();
        drop(w);
        let mut out = String::new();
        std::fs::File::from(r).read_to_string(&mut out).unwrap();
        // SAFETY: `pid` is this test's own child; a null status is allowed.
        unsafe { libc::waitpid(pid as libc::pid_t, std::ptr::null_mut(), 0) };
        out
    }

    #[test]
    fn a_detached_spawn_runs_in_its_own_session_with_its_env_and_dir() {
        let mut c = std::process::Command::new("sh");
        c.args([
            "-c",
            "cut -d' ' -f6 /proc/self/stat; readlink /proc/self/fd/0; echo $LAUNCHED ${HOME-unset}; pwd",
        ]);
        c.env("LAUNCHED", "yes").env_remove("HOME").current_dir("/");
        let out = detached_output(&c);
        let mut lines = out.lines();
        let sid: libc::pid_t = lines.next().unwrap().parse().unwrap();
        // SAFETY: getsid(0) only reads the calling process's session id.
        let ours = unsafe { libc::getsid(0) };
        assert_ne!(sid, ours);
        assert_eq!(lines.next(), Some("/dev/null"));
        assert_eq!(lines.next(), Some("yes unset"), "LAUNCHED set, HOME removed");
        assert_eq!(lines.next(), Some("/"));
    }

    #[test]
    fn a_detached_spawn_starts_with_no_blocked_or_ignored_interrupt() {
        // Run alone: every child another test spawns meanwhile would inherit the ignored SIGINT.
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        // SAFETY: the mask is this thread's own; this process runs no other test.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGTERM);
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            libc::signal(libc::SIGINT, libc::SIG_IGN);
        }
        let mut c = std::process::Command::new("sh");
        c.args(["-c", "grep -E '^Sig(Blk|Ign)' /proc/self/status"]);
        let out = detached_output(&c);
        let mask = |key: &str| {
            let line = out.lines().find(|l| l.starts_with(key)).unwrap();
            u64::from_str_radix(line[key.len()..].trim(), 16).unwrap()
        };
        assert_eq!(mask("SigBlk:"), 0);
        assert_eq!(mask("SigIgn:") & (1 << (libc::SIGINT - 1)), 0);
    }

    #[test]
    fn block_signals_holds_sighup_for_the_loop() {
        std::thread::spawn(|| {
            super::block_signals();
            // SAFETY: the sets are initialised before use and the mask is only read.
            let held = |sig| unsafe {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut set);
                libc::sigismember(&set, sig) == 1
            };
            for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                assert!(held(sig), "signal {sig} waits for the loop");
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_started_program_gets_the_open_file_limit_the_compositor_started_with() {
        // Run alone: the original limit is set once per process.
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        let mut ours = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        // SAFETY: `ours` is a valid rlimit for getrlimit to fill.
        let r = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut ours) };
        assert_eq!(r, 0);
        let original = libc::rlimit { rlim_cur: 200.min(ours.rlim_cur), rlim_max: ours.rlim_max };
        crate::fdlimit::set_original(original);

        let mut c = std::process::Command::new("sleep");
        c.arg("30");
        let pid = start(c, "sleep", None, None, None).unwrap() as libc::pid_t;
        let mut child = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        // SAFETY: `child` is a valid out-param; a null new limit only reads.
        let r = unsafe { libc::prlimit(pid, libc::RLIMIT_NOFILE, std::ptr::null(), &mut child) };
        // SAFETY: `pid` is this test's own child.
        unsafe {
            libc::kill(pid, libc::SIGKILL);
            libc::waitpid(pid, std::ptr::null_mut(), 0);
        }
        assert_eq!(r, 0);
        assert_eq!(
            (child.rlim_cur, child.rlim_max),
            (original.rlim_cur, original.rlim_max),
            "a spawned program starts with the original limit"
        );

        let mut c = std::process::Command::new("sh");
        c.args(["-c", "ulimit -Sn"]).stdout(std::process::Stdio::piped());
        detach(&mut c);
        let out = c.spawn().unwrap().wait_with_output().unwrap();
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim(),
            original.rlim_cur.to_string(),
            "a forked helper starts with the original limit"
        );
    }

    #[test]
    fn a_start_waiting_on_its_folder_leaves_the_children_free_to_reap() {
        use std::sync::mpsc::channel;
        let (entered, waiting) = channel();
        let (release, released) = channel::<()>();
        let start = std::thread::spawn(move || {
            started("hung", None, None, None, || {
                entered.send(()).expect("the test waits");
                let _ = released.recv();
                Err(std::io::Error::from_raw_os_error(libc::EIO))
            })
        });
        waiting.recv().expect("the spawn began");
        let (looked, answer) = channel();
        std::thread::spawn(move || {
            let _ = looked.send(running(u32::MAX));
        });
        let free = answer.recv_timeout(reprisebus::testbus::CEILING);
        release.send(()).expect("the start waits");
        assert!(start.join().expect("no panic").is_err());
        assert_eq!(free, Ok(false), "the loop's reaping reads the children meanwhile");
    }

    /// Puts nothing in a scope, but writes the scope's name into its file.
    struct FakeManager(std::path::PathBuf);

    type Properties = Vec<(String, zbus::OwnedVariant)>;

    #[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
    impl FakeManager {
        async fn start_transient_unit(
            &self,
            unit: String,
            _mode: String,
            _properties: Properties,
            _aux: Vec<(String, Properties)>,
            #[zbus(connection)] conn: &zbus::Connection,
        ) -> zbus::OwnedObjectPath {
            std::fs::write(&self.0, &unit).unwrap();
            let job = zbus::OwnedObjectPath::try_from("/org/freedesktop/systemd1/job/1").unwrap();
            let (path, manager) = ("/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager");
            let done = (1u32, &job, &unit, "done");
            conn.emit_signal(None::<&str>, path, manager, "JobRemoved", &done).await.unwrap();
            job
        }
    }

    /// Counts who asks it for the look.
    struct FakeSettings(std::sync::Arc<std::sync::atomic::AtomicUsize>);

    #[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
    impl FakeSettings {
        async fn read_one(&self, _namespace: String, _key: String) -> zbus::OwnedVariant {
            self.0.fetch_add(1, Ordering::Relaxed);
            zbus::Variant::from("{}").try_into().unwrap()
        }
    }

    #[test]
    fn a_program_the_session_starts_runs_only_once_it_is_in_its_scope() {
        // Run alone: the session bus and the user manager are the process's.
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        let bus = reprisebus::testbus::bus();
        // SAFETY: this process runs no other test.
        unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.1) };
        let manager = std::path::Path::new(&std::env::var_os("XDG_RUNTIME_DIR").unwrap())
            .join("systemd/private");
        std::fs::create_dir_all(manager.parent().unwrap()).unwrap();
        std::fs::write(manager, "").unwrap();
        let app = AppId::from_static("notes");
        if !reprisefs::scope::scopes(Some(&app)) {
            return crate::harness::skipped("polkit takes another session of this user");
        }
        let dir = crate::harness::scratch();
        let (scope, seen) = (dir.join("scope"), dir.join("seen"));
        let asked = std::sync::Arc::<std::sync::atomic::AtomicUsize>::default();
        let _manager = zbus::block_on(async {
            let conn = reprisebus::testbus::connect(&bus.1).await;
            let settings = FakeSettings(asked.clone());
            let path = reprisebus::appearance::SETTINGS_PATH;
            reprisebus::testbus::serve(&conn, path, settings).await;
            conn.request_name(reprisebus::appearance::SETTINGS_NAME).await.unwrap();
            let manager = FakeManager(scope.clone());
            reprisebus::testbus::serve(&conn, "/org/freedesktop/systemd1", manager).await;
            conn.request_name("org.freedesktop.systemd1").await.unwrap();
            conn
        });
        let argv = ["mv".as_ref(), scope.as_os_str(), seen.as_os_str()];
        let launch = Launch::bare(0);
        for held in [false, true] {
            if held {
                try_spawn_held(&argv, Some(&app), None, &env(None), Some(&launch)).unwrap();
            } else {
                spawn_argv_in(&argv, Some(&app), None, &env(None), Some(&launch)).unwrap();
            }
            reprisebus::testbus::until("the program ran", || seen.exists());
            let unit = std::fs::read_to_string(&seen).unwrap();
            assert!(reprisefs::scope::is_app_scope(&unit, &app), "{unit}");
            let start = crate::mapfocus::take_recorded_launch(&[], None, Some(&unit), launch.turns);
            assert!(start.is_some(), "the start is known by its scope; held: {held}");
            std::fs::remove_file(&seen).unwrap();
        }
        assert_eq!(asked.load(Ordering::Relaxed), 0, "it hands on its own look, with no call");
    }

    #[test]
    fn a_launch_refused_by_the_env_reaches_no_start() {
        let refusing = SessionEnv { refuses_programs: true, ..env(None) };
        record();
        assert!(!spawn("true", &refusing, None));
        let argv = ["true"];
        assert_eq!(try_spawn_argv_in(&argv, None, None, &refusing, None).unwrap(), None);
        assert_eq!(
            try_spawn_held(&argv, Some(&AppId::from_static("true")), None, &refusing, None)
                .unwrap(),
            None
        );
        assert!(command("true", &refusing, None).is_none());
        assert_eq!(recorded(), Vec::<String>::new());
        assert!(spawn("true", &env(None), None));
        assert_eq!(recorded(), ["true"], "a session's launch starts");
    }

    #[test]
    fn a_start_by_a_line_is_named_by_its_program_and_never_by_a_variable() {
        let refusing = SessionEnv { refuses_programs: true, ..env(None) };
        record();
        for line in ["PGPASSWORD=hunter/2 psql", "'/srv/my tools/foot'"] {
            assert!(spawn(line, &env(None), None));
            assert!(command(line, &refusing, None).is_none());
        }
        assert_eq!(recorded(), ["sh", "foot"]);
        assert!(!refused("2") && !refused("PGPASSWORD=hunter/2") && refused("foot"));
    }

    #[test]
    fn a_piped_spawn_reads_its_input_and_answers_on_stdout() {
        use std::io::{Read, Write};
        let mut c = spawn_piped(&["sh", "-c", "read x; echo got $x"], &env(None), 0)
            .unwrap()
            .expect("programs start");
        c.stdin.take().unwrap().write_all(b"hi\n").unwrap();
        let mut out = String::new();
        c.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        assert!(c.wait().unwrap().success());
        assert_eq!(out, "got hi\n");
        let refusing = SessionEnv { refuses_programs: true, ..env(None) };
        assert!(spawn_piped(&["true"], &refusing, 0).unwrap().is_none());
    }

    #[test]
    fn a_detached_spawn_of_a_missing_program_returns_the_exec_error() {
        let c = std::process::Command::new("/srv/no-such-program");
        let e = spawn_detached(&c, None, None).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn a_habit_name_on_a_run_line_becomes_its_reprise_program() {
        let habit = |cmd: &str, word: &str| habit_line(cmd, word, "foot");
        assert_eq!(habit("calc", "calc").as_deref(), Some("reprise-calc"));
        assert_eq!(
            habit(" Notepad.EXE notes.txt", "Notepad.EXE").as_deref(),
            Some("reprise-notepad notes.txt"),
            "any case, .exe dropped, arguments kept"
        );
        assert_eq!(habit("cmd", "cmd").as_deref(), Some("foot"), "the terminal");
        assert_eq!(habit("calcx", "calcx"), None);
    }

    #[test]
    fn a_plain_run_line_names_the_program_to_look_for() {
        use std::path::{Path, PathBuf};
        let home = Path::new("/home/u");
        let program = |cmd| command_program(cmd, Some(home)).map(|(_, p)| p);
        let name = |n: &str| Some(RunProgram::Name(n.into()));
        let path = |p: &str| Some(RunProgram::Path(PathBuf::from(p)));
        assert_eq!(program("fooberx"), name("fooberx"));
        assert_eq!(program("  firefox --new-window x "), name("firefox"));
        assert_eq!(program("~/bin/tool -v"), path("/home/u/bin/tool"));
        assert_eq!(program("/opt/app/run"), path("/opt/app/run"));
        assert_eq!(
            command_program("fooberx -x", None),
            Some(("fooberx".into(), RunProgram::Name("fooberx".into()))),
            "the word as typed"
        );
        assert_eq!(command_program("~/bin/tool", None), None, "no home");
        for line in [
            "",
            "FOO=1 foot",
            "cd /tmp",
            "exec foot",
            "foot; fooberx",
            "foot && fooberx",
            "fooberx || foot",
            "foot > /tmp/log",
            "'foot'",
            "\"foot\"",
            "$TERMINAL",
            "foot *.txt",
            "bin/tool",
            "./tool",
            "~u/bin/tool",
            "foot\nfooberx",
            "foot # x",
        ] {
            assert_eq!(program(line), None, "{line:?} is the shell's");
        }
    }

    #[test]
    fn a_run_program_is_missing_only_where_nothing_is_there() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::harness::scratch_dir("run-program");
        let (tool, doc) = (dir.join("tool"), dir.join("notes"));
        std::fs::write(&tool, "").unwrap();
        std::fs::write(&doc, "").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::ffi::OsString::from(format!("relative:{}", dir.display()));
        let missing = |p: RunProgram| p.missing(Some(&path));
        assert!(!missing(RunProgram::Name("tool".into())));
        assert!(missing(RunProgram::Name("fooberx".into())));
        assert!(
            missing(RunProgram::Name("notes".into())),
            "a file the shell cannot run is not the program"
        );
        assert!(!RunProgram::Name("fooberx".into()).missing(None), "no PATH");
        assert!(!missing(RunProgram::Path(doc)));
        assert!(missing(RunProgram::Path(dir.join("gone"))));
    }

    #[test]
    fn a_run_line_naming_one_path_is_a_folder_to_check() {
        let home = std::path::Path::new("/home/u");
        let folder = |cmd| command_folder(cmd, Some(home));
        let at = |p: &str| Some(std::path::PathBuf::from(p));
        assert_eq!(folder(" /home/u/Documents "), at("/home/u/Documents"));
        assert_eq!(folder("~"), at("/home/u"));
        assert_eq!(folder("~/Documents"), at("/home/u/Documents"));
        assert_eq!(folder("'/srv/my files'"), at("/srv/my files"));
        assert_eq!(folder("'/srv/it'\\''s'"), at("/srv/it's"));
        assert_eq!(folder("\"/srv/my files\""), at("/srv/my files"));
        assert_eq!(folder("'~/My Album'"), at("/home/u/My Album"));
        assert_eq!(folder("\"~/My Album\""), at("/home/u/My Album"));
        assert_eq!(folder("~/Music/My\\ Album/"), at("/home/u/Music/My Album/"));
        assert_eq!(folder("/srv/a\\;b"), at("/srv/a;b"));
        assert_eq!(command_folder("~/Documents", None), None);
        for line in [
            "foot",
            "Documents",
            "/usr/bin/foot -e top",
            "/srv/a;b",
            "'/srv/a' '/srv/b'",
            "\"/srv/a\" \"/srv/b\"",
            "\"$HOME/a\"",
            "$HOME",
            "~/My Album",
            "~/a\\",
        ] {
            assert_eq!(folder(line), None, "{line}");
        }
    }
}
