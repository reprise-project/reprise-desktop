//! Launch child processes with the compositor's display sockets exported.

use crate::mutex::lock;
use crate::takeback::GivesWay;
use reprisebus::units::SESSION_TARGET;
use reprisefs::apps::AppId;
use std::collections::{BTreeSet, HashSet};
use std::os::unix::process::CommandExt;
use std::sync::Mutex;

/// Children started here and still to be reaped, by pid and log name.
///
/// Not a `SIGCHLD`/`SIG_IGN` disposition: it is inherited across exec, and Xwayland waits on
/// `xkbcomp`, which fails with `ECHILD` when children are auto-reaped. `reap_children` reaps
/// our own pids instead.
static CHILDREN: Mutex<Vec<(libc::pid_t, String)>> = Mutex::new(Vec::new());

#[cfg(test)]
thread_local! {
    /// Set by [`record`]: this thread's starts by log name, run in no process.
    static RECORDED: std::cell::RefCell<Option<Vec<String>>> =
        const { std::cell::RefCell::new(None) };
    static RECORDED_PID: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    /// The children listed at each `SIGCHLD` [`started`] raised on this thread.
    static LISTED_AT_RAISE: std::cell::RefCell<Vec<Vec<libc::pid_t>>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// This thread's user manager commands, held by [`held_in_test`] in place of running them.
    static USER_MANAGER: std::cell::RefCell<Vec<Vec<String>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The user manager commands this thread would have run since the last call. A worker thread's
/// (`begin_session`'s, takeback's) land in that thread's own list.
#[cfg(test)]
pub fn user_manager_calls() -> Vec<Vec<String>> {
    USER_MANAGER.take()
}

/// Every command [`refuse_user_manager`] refused in this process, on any thread.
#[cfg(test)]
static REFUSED_USER_MANAGER: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[cfg(test)]
pub fn refused_user_manager() -> Vec<String> {
    lock(&REFUSED_USER_MANAGER).clone()
}

/// In a test build, holds `argv` for [`user_manager_calls`] and returns true, so no test reaches
/// the machine's systemd user manager or bus activation environment.
#[cfg(test)]
fn held_in_test(argv: &[String]) -> bool {
    USER_MANAGER.with_borrow_mut(|c| c.push(argv.to_vec()));
    true
}

#[cfg(not(test))]
fn held_in_test(_: &[String]) -> bool {
    false
}

/// Programs that act on the systemd managers, logind or the bus activation environment.
#[cfg(test)]
const USER_MANAGER_PROGRAMS: [&str; 4] = [
    "systemctl",
    "systemd-run",
    "loginctl",
    "dbus-update-activation-environment",
];

/// Whether `c`'s program, an argument or a word of one names one of [`USER_MANAGER_PROGRAMS`],
/// so no wrapper (`env`, `setsid`, `sh -c`, `xterm -e`) gets one past.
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

/// The guard under every spawn: a test build lists, then panics on, a user manager command that
/// [`held_in_test`] did not hold. The list fails the next dropped harness when the panic was a
/// worker thread's.
#[cfg(test)]
pub(crate) fn refuse_user_manager(c: &std::process::Command) {
    if reaches_user_manager(c) {
        let what = format!("{c:?}");
        lock(&REFUSED_USER_MANAGER).push(what.clone());
        panic!("a test would run {what} against the machine's user manager");
    }
}

/// From here on, this thread's starts are only recorded; [`recorded`] lists them.
#[cfg(test)]
pub fn record() {
    record_as(0);
}

/// [`record`], each start standing for process `pid`, whose launch `mapfocus` records (none for 0).
#[cfg(test)]
pub fn record_as(pid: i32) {
    RECORDED.set(Some(Vec::new()));
    RECORDED_PID.set(pid);
}

/// Whether a start of `name` was refused as the login screen's ([`SessionEnv::refuses_programs`]).
#[cfg(test)]
pub fn refused(name: &str) -> bool {
    lock(&REFUSED).contains(name)
}

#[cfg(test)]
pub fn recorded() -> Vec<String> {
    RECORDED.with_borrow(|r| r.clone().unwrap_or_default())
}

/// The signals that end the session. logind sends `SIGHUP` right after `SIGTERM` when it stops a
/// session's scope.
pub const TERM_SIGNALS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

/// Block `SIGCHLD` and the `TERM_SIGNALS` before any thread exists so only the loop's
/// signalfds see them; `start` clears the mask in children.
pub fn block_signals() {
    // SAFETY: `set` is a local sigset_t, all-zero is a valid value for it,
    // and every call gets a pointer to it or null.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for s in std::iter::once(libc::SIGCHLD).chain(TERM_SIGNALS) {
            libc::sigaddset(&mut set, s);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
}

/// Run `f` with the `block_signals` signals unblocked on this thread, for a child another crate
/// forks (Xwayland): it must not inherit them blocked. A `SIGCHLD` meanwhile is reaped on the
/// next one; a `TERM_SIGNALS` signal meanwhile ends the compositor without its signalfd.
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

/// A signalfd readable on SIGCHLD (blocked by `block_signals`).
pub fn sigchld_fd() -> std::io::Result<std::os::fd::OwnedFd> {
    signal_fd(&[libc::SIGCHLD])
}

/// A signalfd readable on a `TERM_SIGNALS` signal (`read_signal` names which).
pub fn term_fd() -> std::io::Result<std::os::fd::OwnedFd> {
    signal_fd(&TERM_SIGNALS)
}

pub fn read_signal(fd: &std::os::fd::OwnedFd) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut info = std::mem::MaybeUninit::<libc::signalfd_siginfo>::uninit();
    let size = std::mem::size_of::<libc::signalfd_siginfo>();
    // SAFETY: `info` is a writable buffer of `size` bytes and `fd` is a
    // live non-blocking signalfd; a full read initialises it.
    let n = unsafe { libc::read(fd.as_raw_fd(), info.as_mut_ptr().cast(), size) };
    // SAFETY: the kernel wrote a whole `signalfd_siginfo`.
    (n == size as isize).then(|| unsafe { info.assume_init() }.ssi_signo)
}

fn signal_fd(signals: &[libc::c_int]) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    // SAFETY: `set` is a local sigset_t, all-zero is a valid value for it;
    // signalfd gets a pointer to it and returns a new fd or -1.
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

/// Read every pending signal off a signalfd so it stops being readable.
pub fn drain_signalfd(fd: &std::os::fd::OwnedFd) {
    use std::os::fd::AsRawFd;
    let mut info = std::mem::MaybeUninit::<libc::signalfd_siginfo>::uninit();
    let size = std::mem::size_of::<libc::signalfd_siginfo>();
    // SAFETY: `info` is a writable buffer of `size` bytes and `fd` is a
    // live non-blocking signalfd; the loop ends on EAGAIN or a short read.
    while unsafe { libc::read(fd.as_raw_fd(), info.as_mut_ptr().cast(), size) } == size as isize {}
}

/// What every child and the activation environment get. Kept out of the process environment:
/// worker threads read `getenv` and `setenv` is not synchronised against them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionEnv {
    pub wayland_display: String,
    pub x11: Option<X11Env>,
    /// `XDG_CURRENT_DESKTOP`: xdg-desktop-portal's `<desktop>-portals.conf` key and the
    /// autostart filter. A TTY start leaves it unset, so it is filled in at startup.
    pub desktop: String,
    pub colors: String,
    pub interface: reprisekit::interface::Interface,
    pub blue_variant: reprisekit::blue::Variant,
    pub mode: reprisekit::glass::Mode,
    pub glass_material: reprisekit::glass::Material,
    pub glass_style: reprisekit::glass::Style,
    /// `[glass] opaque_when_maximized`.
    pub opaque_max: bool,
    pub icons: String,
    /// `XCURSOR_THEME` and `XCURSOR_SIZE`: the `[cursor]` theme and size, so clients draw the
    /// same pointer.
    pub cursor: (String, u32),
    /// `[toolkits] qt_platform_theme`, resolved by [`SessionEnv::qt_published`].
    pub qt_platform_theme: String,
    /// The Qt tool that took the generated palette (`crate::toolkits`), which "reprise"
    /// resolves to.
    pub qt_generated: Option<&'static str>,
    /// The compositor started with `QT_QPA_PLATFORMTHEME` set, which "auto" leaves alone.
    pub qt_inherited: bool,
    /// `[accessibility] text_size`, which Qt takes as [`SessionEnv::qt_font_dpi`].
    pub text_size: u32,
    /// The compositor started with `QT_FONT_DPI` set, which the text size leaves alone.
    pub qt_font_dpi_inherited: bool,
    /// X11 programs are told a whole scale above 1 through `Xft.dpi`, which Qt under X11 would
    /// take `QT_FONT_DPI` in place of.
    pub x11_scaled: bool,
    pub renderer: &'static str,
    /// The GL renderer's `GL_RENDERER` string, empty until the backend has one.
    pub gl_renderer: String,
    /// [`reprisefs::configfile::ENV`]: the config file the compositor reads.
    pub config: String,
    pub login: Vec<(&'static str, String)>,
    /// `LANG` and the other locale variables ([`take_user_locale`] applied), so services the bus
    /// starts follow the session's language. Empty when nested or without `LANG`.
    pub locale: Vec<(&'static str, String)>,
    /// Nested in another session ([`parent_session`]): its values of the published variables, put
    /// back at the end when no other Reprise session runs. Empty otherwise.
    pub parent: Vec<(&'static str, String)>,
    /// A nested run took the user manager back after its parent ended ([`crate::takeback`]): the
    /// session target and variables are its own from then on.
    pub took_target: bool,
    /// The logind session a display manager started Reprise as, terminated or swept at the end
    /// unless nested. None for a TTY start or a compositor outside a session scope.
    pub logind_session: Option<String>,
    /// Started by reprise-login ([`repriselogin::SOCKET_ENV`] set): with `end_processes` the end
    /// terminates the logind session. Another display manager's helper shares that session's
    /// scope and must outlive the compositor, so there only the processes left in it end.
    pub reprise_login: bool,
    /// Set on the login screen: [`command`], the `spawn*` functions and the `try_spawn*` ones
    /// refuse every launch. Its screen reader starts outside them (`screenreader`).
    pub refuses_programs: bool,
    /// The logind session our launches name in their app scopes
    /// ([`reprisefs::scope::session_pattern`]).
    pub session_id: Option<String>,
    /// Started from a text login while another Reprise session of the user runs: that session
    /// keeps the user manager's variables and units, which this one neither publishes nor stops.
    pub defers_user_units: bool,
    /// The session proxy file's variables ([`reprisefs::proxy`]), set in every child.
    pub proxy: Vec<(String, String)>,
    /// The proxy variables an earlier read of the file set and the last one did not: taken out
    /// of every child, as Settings took them out of the user manager.
    pub proxy_gone: Vec<String>,
    /// The start's read of the proxy file went past its wait, and no read has landed since.
    pub proxy_owed: bool,
}

/// How programs reach the X11 display: `DISPLAY` and the `XAUTHORITY` file with its cookie.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct X11Env {
    pub display: String,
    pub authority: String,
}

/// What the login manager and pam_systemd set that services outside our process tree still need:
/// units such as localsearch's start only under `XDG_SESSION_CLASS=user`.
const FORWARDED: [&str; 4] = [
    "XDG_SESSION_DESKTOP",
    "XDG_SESSION_CLASS",
    "XDG_SEAT",
    "XDG_SEAT_PATH",
];

impl SessionEnv {
    /// Read at startup; the proxy file only within its wait ([`crate::proxywatch::at_start`]).
    pub fn new(
        wayland_display: String,
        colors: &reprisekit::theme::ColorScheme,
        interface: reprisekit::interface::Interface,
        blue_variant: reprisekit::blue::Variant,
        (mode, glass_material, glass_style, opaque_max): (
            reprisekit::glass::Mode,
            reprisekit::glass::Material,
            reprisekit::glass::Style,
            bool,
        ),
        icons: &str,
        cursor: (String, u32),
    ) -> SessionEnv {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let parent = parent_session(get, &wayland_display, &SystemDisplays);
        let proxy = crate::proxywatch::at_start();
        SessionEnv {
            locale: match parent.is_empty() {
                true => session_locale(get),
                false => Vec::new(),
            },
            parent,
            took_target: false,
            wayland_display,
            x11: None,
            desktop: std::env::var("XDG_CURRENT_DESKTOP")
                .ok()
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "reprise".into()),
            colors: colors.to_env(),
            interface,
            blue_variant,
            mode,
            glass_material,
            glass_style,
            opaque_max,
            icons: icons.into(),
            cursor,
            qt_platform_theme: crate::config::TOOLKIT_AUTO.into(),
            qt_generated: None,
            qt_inherited: get("QT_QPA_PLATFORMTHEME").is_some(),
            text_size: 100,
            qt_font_dpi_inherited: get(QT_FONT_DPI).is_some(),
            x11_scaled: false,
            renderer: "",
            gl_renderer: String::new(),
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
                // SAFETY: getuid has no preconditions.
                unsafe { libc::getuid() },
                reprisebus::logind::session_record,
            ),
            reprise_login: get(repriselogin::SOCKET_ENV).is_some(),
            refuses_programs: false,
            session_id: reprisefs::scope::launch_session(),
            defers_user_units: false,
            proxy_owed: proxy.is_none(),
            proxy: proxy.unwrap_or_default(),
            proxy_gone: Vec::new(),
        }
    }

    /// Take the proxy file's variables as read now. Returns whether they changed.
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

    /// Started from a text login or outside a session scope: a login manager's session started
    /// later takes the user manager over. Nesting is ignored, as in [`gives_way_to`]'s view.
    pub fn is_text_login(&self) -> bool {
        self.logind_session.is_none()
    }

    /// Whether `graphical-session.target` and the published variables are the parent session's:
    /// left alone, and the variables put back at the end.
    pub(crate) fn parent_owns(&self) -> bool {
        !self.parent.is_empty() && !self.took_target
    }

    /// Take the look that launched programs read. Returns whether any changed, so the session
    /// bus needs them.
    pub fn set_look(
        &mut self,
        colors: String,
        interface: reprisekit::interface::Interface,
        blue_variant: reprisekit::blue::Variant,
        (mode, glass_material, glass_style, opaque_max): (
            reprisekit::glass::Mode,
            reprisekit::glass::Material,
            reprisekit::glass::Style,
            bool,
        ),
        icons: &str,
        cursor: (String, u32),
    ) -> bool {
        if colors == self.colors
            && interface == self.interface
            && blue_variant == self.blue_variant
            && mode == self.mode
            && glass_material == self.glass_material
            && glass_style == self.glass_style
            && opaque_max == self.opaque_max
            && icons == self.icons
            && cursor == self.cursor
        {
            return false;
        }
        self.colors = colors;
        self.interface = interface;
        self.blue_variant = blue_variant;
        self.mode = mode;
        self.glass_material = glass_material;
        self.glass_style = glass_style;
        self.opaque_max = opaque_max;
        self.icons = icons.into();
        self.cursor = cursor;
        true
    }

    fn pairs(&self) -> Vec<(&'static str, String)> {
        let mut v = vec![
            ("WAYLAND_DISPLAY", self.wayland_display.clone()),
            ("XDG_CURRENT_DESKTOP", self.desktop.clone()),
            // Always Wayland: a TTY start has pam_systemd set "tty".
            ("XDG_SESSION_TYPE", "wayland".into()),
            (reprisekit::theme::COLORS_ENV, self.colors.clone()),
            (reprisekit::interface::ENV, self.interface.as_str().into()),
            (reprisekit::blue::ENV, self.blue_variant.as_str().into()),
            (reprisekit::interface::MODE_ENV, self.mode.as_str().into()),
            (
                reprisekit::glass::MATERIAL_ENV,
                self.glass_material.as_str().into(),
            ),
            (
                reprisekit::glass::STYLE_ENV,
                self.glass_style.as_str().into(),
            ),
            (
                reprisekit::glass::OPAQUE_MAX_ENV,
                self.opaque_max.to_string(),
            ),
            (reprisekit::icontheme::ENV, self.icons.clone()),
            ("XCURSOR_THEME", self.cursor.0.clone()),
            ("XCURSOR_SIZE", self.cursor.1.to_string()),
            (reprisefs::sysinfo::RENDERER_ENV, self.renderer.into()),
            (
                reprisefs::sysinfo::GL_RENDERER_ENV,
                self.gl_renderer.clone(),
            ),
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

    /// The `QT_QPA_PLATFORMTHEME` launches and the activation environment get; None leaves the
    /// session's own value alone.
    pub(crate) fn qt_published(&self) -> Option<&str> {
        crate::config::resolve_qt(
            &self.qt_platform_theme,
            self.qt_generated,
            self.qt_inherited,
        )
        .filter(|t| !t.is_empty())
    }

    /// The `QT_FONT_DPI` that carries the text size to Qt: Qt 6 under Wayland draws a program
    /// at `dpi / 96` on top of the output scale. Qt under X11 takes it in place of `Xft.dpi`, so
    /// it is None while X11 programs are told a scale above 1. None also at 100%, under the
    /// generated qt6ct conf (its font has the size; Qt 6 cannot load qt5ct) and while the
    /// session keeps its own value.
    pub(crate) fn qt_font_dpi(&self) -> Option<u32> {
        let qt6ct = self.qt_generated == Some("qt6ct") && self.qt_published() == Some("qt6ct");
        (self.text_size > 100 && !qt6ct && !self.qt_font_dpi_inherited && !self.x11_scaled)
            .then(|| 96 * self.text_size / 100)
    }

    /// Take whether X11 programs are told a scale above 1. Returns whether
    /// [`SessionEnv::qt_font_dpi`] changed, so the session bus needs it.
    pub fn set_x11_scaled(&mut self, scaled: bool) -> bool {
        let before = self.qt_font_dpi();
        self.x11_scaled = scaled;
        self.qt_font_dpi() != before
    }

    /// Take `[toolkits] qt_platform_theme`, the Qt tool holding the generated palette and the
    /// text size. Returns whether [`SessionEnv::qt_published`] or [`SessionEnv::qt_font_dpi`]
    /// changed, so the session bus needs them.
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

/// Publish the display sockets to the systemd user manager and D-Bus activation environment, so
/// bus-activated services find the compositor. [`begin_session`] publishes first; this runs when
/// `DISPLAY` is known and when colours change. Best effort.
pub fn export_session_env(env: &SessionEnv) {
    *lock(&LIVE) = Some(env.clone());
    publish(env, export_argv(env), session_runs_reprise_given_way_to);
}

/// Take `DISPLAY` and `XAUTHORITY` out of the user manager once X11 programs cannot run:
/// [`export_session_env`] only sets. Best effort, as it.
pub fn unpublish_x11(env: &SessionEnv) {
    *lock(&LIVE) = Some(env.clone());
    publish(env, unset_x11_argv(), session_runs_reprise_given_way_to);
}

fn unset_x11_argv() -> Vec<String> {
    [
        "systemctl",
        "--user",
        "unset-environment",
        "DISPLAY",
        "XAUTHORITY",
    ]
    .map(String::from)
    .to_vec()
}

/// Whether this session owns the user manager's setup now: sets its variables and starts its
/// units. Not while it defers; a text login gives way to a login manager's Reprise session, and a
/// login manager's session to one whose compositor started since. `given_way` says whether such a
/// session runs.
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

/// Run `argv` when this session [`owns_user_manager`].
fn publish(env: &SessionEnv, argv: Vec<String>, given_way: impl FnOnce(GivesWay) -> bool) {
    if env.defers_user_units {
        return;
    }
    if !owns_user_manager(env, given_way) {
        log::info!("another Reprise session owns the user manager; its variables stay");
        return;
    }
    if held_in_test(&argv) {
        return;
    }
    let mut c = std::process::Command::new(&argv[0]);
    c.args(&argv[1..]);
    // Not waited on: the tool round-trips the bus, and colour changes call this from the event
    // loop.
    if let Err(e) = start(c, &argv[0], None, None) {
        log::warn!(
            "{}: {e}; bus-activated services may miss the change",
            argv[0]
        );
    }
}

fn export_argv(env: &SessionEnv) -> Vec<String> {
    let mut argv = vec![
        "dbus-update-activation-environment".to_string(),
        "--systemd".into(),
    ];
    argv.extend(env.pairs().into_iter().map(|(k, v)| format!("{k}={v}")));
    // The user manager keeps the variables it read from /etc/locale.conf through any
    // `unset-environment`; an empty value is unset to setlocale, so it masks them.
    if !env.locale.is_empty() {
        let absent = reprisefs::region::VARS
            .iter()
            .filter(|k| !env.locale.iter().any(|(set, _)| set == *k));
        argv.extend(absent.map(|k| format!("{k}=")));
    }
    // Qt reads an empty value as unset, so this takes back one published at a larger text size.
    if env.qt_font_dpi().is_none() && !env.qt_font_dpi_inherited {
        argv.push(format!("{QT_FONT_DPI}="));
    }
    argv
}

/// The AT-SPI registry's units. dbus-broker activates the registry as a transient unit outside
/// `at-spi-dbus-bus.service`, and it outlives the accessibility bus that stops with
/// `graphical-session.target`, so whatever stops that target stops these too.
const A11Y_REGISTRY: &str = "dbus-*-org.a11y.atspi.Registry@*.service";

/// The commands that open the session `env` describes, in order: publish the variables, stop the
/// target a crashed session left active (its units hold the old display) and the registries of
/// the accessibility bus it takes down, start the target. A nested run only publishes while
/// `graphical-session.target` is the parent's. While `desktop_beside` ([`other_desktop_runs`])
/// `graphical-session.target` and the registries are that desktop's and stay.
pub fn begin_commands(env: &SessionEnv, desktop_beside: impl FnOnce() -> bool) -> Vec<Vec<String>> {
    if env.defers_user_units {
        return Vec::new();
    }
    let mut out = vec![export_argv(env)];
    if !env.parent_owns() {
        // `graphical-session.target` by name: it stops when unneeded only after the stop job,
        // so the start that follows would keep it and its units running.
        let stop: &[&str] = match desktop_beside() {
            true => &["stop", SESSION_TARGET],
            false => &[
                "stop",
                SESSION_TARGET,
                "graphical-session.target",
                A11Y_REGISTRY,
            ],
        };
        let start = ["--no-block", "start", SESSION_TARGET];
        for args in [stop, &start[..]] {
            let mut c = vec!["systemctl".to_string(), "--user".into()];
            c.extend(args.iter().map(|a| a.to_string()));
            out.push(c);
        }
    }
    out
}

/// Run `begin_commands` in order on a thread of its own: each waits for the last, so the
/// target's units start with the variables published. The thread runs `then` and ends once the
/// start is queued.
pub fn begin_session(
    env: &SessionEnv,
    then: impl FnOnce() + Send + 'static,
) -> std::thread::JoinHandle<()> {
    let env = env.clone();
    *lock(&LIVE) = Some(env.clone());
    std::thread::spawn(move || {
        let beside = || {
            let beside = other_desktop_runs(env.session_id.as_deref(), None);
            if beside {
                *lock(&REPLACED) = manager_environment().and_then(|m| replaced(&m));
            }
            beside
        };
        for argv in begin_commands(&env, beside) {
            run_to_end(&argv);
        }
        if !env.defers_user_units && !env.parent_owns() {
            reprisebus::units::keep_graphical_session(republish);
        }
        then();
    })
}

/// The session's current variables, for [`republish`]; none once the session ends.
static LIVE: Mutex<Option<SessionEnv>> = Mutex::new(None);

/// Held through a republish, so the session's end unsets the variables after it.
static REPUBLISHING: Mutex<()> = Mutex::new(());

/// Bring `graphical-session.target` back when another desktop of the same user stops it, with
/// `env`'s variables published again first. For a session that took its target over later.
pub(crate) fn keep_graphical_session(env: &SessionEnv) {
    *lock(&LIVE) = Some(env.clone());
    reprisebus::units::keep_graphical_session(republish);
}

/// When this session [`owns_user_manager`], publish its variables again and wait for it (another
/// desktop's start overwrote them, and its end leaves its own values there). Returns whether it
/// owns it.
fn republish() -> bool {
    let _held = lock(&REPUBLISHING);
    let Some(env) = lock(&LIVE).clone() else {
        return false;
    };
    if !owns_user_manager(&env, session_runs_reprise_given_way_to) {
        return false;
    }
    for argv in republish_commands(&env) {
        run_to_end(&argv);
    }
    true
}

fn republish_commands(env: &SessionEnv) -> Vec<Vec<String>> {
    let mut out: Vec<_> = unset_unpublished(env).into_iter().collect();
    out.push(export_argv(env));
    out
}

/// The command that unsets the variables another session published that `env` doesn't, e.g. its
/// `DISPLAY` and `XAUTHORITY` when this one has no X11.
pub(crate) fn unset_unpublished(env: &SessionEnv) -> Option<Vec<String>> {
    let published = env.pairs();
    let stale: Vec<String> = owned_names(env)
        .into_iter()
        .filter(|k| !published.iter().any(|(p, _)| p == k))
        .map(String::from)
        .collect();
    (!stale.is_empty()).then(|| {
        let mut c = vec![
            "systemctl".into(),
            "--user".into(),
            "unset-environment".into(),
        ];
        c.extend(stale);
        c
    })
}

/// Run `argv` and wait for it; a failure is logged.
pub(crate) fn run_to_end(argv: &[String]) {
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

/// The GTK portal backend's unit; it draws GTK3's print dialog (`Print=gtk` in
/// reprise-portals.conf).
const PORTAL_GTK_UNIT: &str = "xdg-desktop-portal-gtk.service";

/// Hand xdg-desktop-portal-gtk `theme` so its print dialog looks like the program. The backend
/// reads GSettings, which Reprise leaves alone; `GTK_THEME` outranks that, via a drop-in under
/// `$XDG_RUNTIME_DIR`. A running backend restarts to read it, through [`PORTAL_GTK_RESTART`].
/// No-op when the drop-in already says `theme`, while the target is a parent session's or
/// beside another Reprise session.
pub fn theme_portal_gtk(env: &SessionEnv, theme: &str) {
    if portal_gtk_drop_in(env, theme) && !held_in_test(&portal_gtk_restart()) {
        PORTAL_GTK_RESTART.request();
    }
}

/// Restarts the GTK portal backend one at a time, so a burst of look changes ends with one
/// restart that reads the last drop-in.
static PORTAL_GTK_RESTART: Rerun = Rerun::new(|| run_to_end(&portal_gtk_restart()));

/// Reload the drop-in and restart a running backend, waiting for it. `reset-failed` clears the
/// unit's start limit (5 starts in 10 s by default), which back-to-back restarts would trip.
fn portal_gtk_restart() -> Vec<String> {
    vec![
        "sh".to_string(),
        "-c".into(),
        format!(
            "systemctl --user daemon-reload && {{ systemctl --user reset-failed {PORTAL_GTK_UNIT} 2>/dev/null; systemctl --user try-restart {PORTAL_GTK_UNIT}; }}"
        ),
    ]
}

/// A job run on a thread of its own, one run at a time: requests during a run make one more run
/// after it.
struct Rerun {
    job: fn(),
    state: Mutex<RerunState>,
}

struct RerunState {
    running: bool,
    again: bool,
}

impl Rerun {
    const fn new(job: fn()) -> Self {
        Self {
            job,
            state: Mutex::new(RerunState {
                running: false,
                again: false,
            }),
        }
    }

    /// Run the job, or once more after the run in progress. Returns the thread when one started.
    fn request(&'static self) -> Option<std::thread::JoinHandle<()>> {
        {
            let mut s = lock(&self.state);
            if s.running {
                s.again = true;
                return None;
            }
            s.running = true;
        }
        Some(std::thread::spawn(move || {
            loop {
                (self.job)();
                let mut s = lock(&self.state);
                if !std::mem::take(&mut s.again) {
                    s.running = false;
                    return;
                }
            }
        }))
    }
}

/// Write [`theme_portal_gtk`]'s drop-in, without the restart. Returns whether it changed, so the
/// user manager needs a `daemon-reload`.
pub(crate) fn portal_gtk_drop_in(env: &SessionEnv, theme: &str) -> bool {
    if env.parent_owns() || env.defers_user_units {
        return false;
    }
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return false;
    };
    write_portal_gtk_drop_in(std::path::Path::new(&runtime), theme)
        .inspect_err(|e| {
            log::warn!("{PORTAL_GTK_UNIT} drop-in: {e}; the print dialog keeps its theme")
        })
        .unwrap_or(false)
}

/// Write the `GTK_THEME` drop-in for the GTK portal backend under `runtime`. Returns whether
/// the file changed.
fn write_portal_gtk_drop_in(runtime: &std::path::Path, theme: &str) -> std::io::Result<bool> {
    let dir = runtime
        .join("systemd/user")
        .join(format!("{PORTAL_GTK_UNIT}.d"));
    let path = dir.join("reprise.conf");
    // systemd unquotes quoted assignments and expands % specifiers.
    let value = theme
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    let text = format!("[Service]\nEnvironment=\"GTK_THEME={value}\"\n");
    if std::fs::read_to_string(&path).is_ok_and(|t| t == text) {
        return Ok(false);
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&path, text)?;
    Ok(true)
}

/// Every variable `export_session_env` can publish.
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

/// [`exported_names`] less `QT_QPA_PLATFORMTHEME` and `QT_FONT_DPI` while `env` keeps the
/// session's own value, which the user manager may hold from elsewhere.
fn owned_names(env: &SessionEnv) -> Vec<&'static str> {
    let qt = env.qt_published().is_some();
    exported_names()
        .into_iter()
        .filter(|k| qt || *k != QT_ENV)
        .filter(|k| !env.qt_font_dpi_inherited || *k != QT_FONT_DPI)
        .collect()
}

/// The locale variables `get` has, when `LANG` is among them.
fn session_locale(get: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
    let set: Vec<(&'static str, String)> = reprisefs::region::VARS
        .iter()
        .filter_map(|&k| Some((k, get(k)?)))
        .collect();
    match set.iter().any(|(k, _)| *k == "LANG") {
        true => set,
        false => Vec::new(),
    }
}

/// Put the user's locale.conf ([`reprisefs::region::user_conf`]) into this process's
/// environment, which every program it starts inherits. Runs first thing in `main`, before any
/// other thread exists. Returns the file's assignments, for the log.
pub fn take_user_locale() -> Vec<(&'static str, Option<String>)> {
    let Ok(text) = std::fs::read_to_string(reprisefs::region::user_conf()) else {
        return Vec::new();
    };
    let env = reprisefs::region::session_env(&text);
    for (k, v) in &env {
        // SAFETY: called before any other thread exists, so nothing reads the environment
        // while it changes.
        unsafe {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
    env
}

/// Put `~/.local/bin` first on this process's `PATH`, which every program it starts inherits,
/// when the folder exists and `PATH` lacks it: pipx and other per-user installs put programs
/// there. Runs in `main` before any other thread exists, for the session only. Returns the new
/// `PATH`, for the log.
pub fn take_user_bin() -> Option<std::ffi::OsString> {
    let bin = std::path::Path::new(&std::env::var_os("HOME")?).join(".local/bin");
    let path = with_user_bin(std::env::var_os("PATH"), &bin, bin.is_dir())?;
    // SAFETY: called before any other thread exists, so nothing reads the environment while it
    // changes.
    unsafe { std::env::set_var("PATH", &path) };
    Some(path)
}

/// systemd's default `PATH`, which an unset or empty one stands for.
const DEFAULT_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/bin";

/// `path` with `bin` in front, when `bin` exists and is not on `path` yet.
fn with_user_bin(
    path: Option<std::ffi::OsString>,
    bin: &std::path::Path,
    exists: bool,
) -> Option<std::ffi::OsString> {
    let path = path
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| DEFAULT_PATH.into());
    let dirs: Vec<std::path::PathBuf> = std::env::split_paths(&path).collect();
    if !exists || !bin.is_absolute() || dirs.iter().any(|d| d == bin) {
        return None;
    }
    std::env::join_paths(std::iter::once(bin.to_path_buf()).chain(dirs)).ok()
}

/// The published variables `get` has when its `WAYLAND_DISPLAY` or `DISPLAY` is another live
/// display of the user's ([`display_live`]), less a display variable naming a gone one.
fn parent_session(
    get: impl Fn(&str) -> Option<String>,
    own: &str,
    d: &impl Displays,
) -> Vec<(&'static str, String)> {
    let runtime = get("XDG_RUNTIME_DIR").map(std::path::PathBuf::from);
    let live =
        |var: &str| get(var).is_some_and(|v| display_live(var, &v, runtime.as_deref(), own, d));
    let (wayland, x) = (live("WAYLAND_DISPLAY"), live("DISPLAY"));
    if !wayland && !x {
        if let Some((var, v)) = ["WAYLAND_DISPLAY", "DISPLAY"]
            .into_iter()
            .find_map(|var| Some((var, get(var)?)))
        {
            log::info!("{var}={v} names no other live display; not nested");
        }
        return Vec::new();
    }
    exported_names()
        .into_iter()
        .filter(|k| wayland || *k != "WAYLAND_DISPLAY")
        .filter(|k| x || !matches!(*k, "DISPLAY" | "XAUTHORITY"))
        .filter_map(|k| Some((k, get(k)?)))
        .collect()
}

/// Whether the nested session `env` describes still has a live parent display, other than its own
/// X display.
pub(crate) fn parent_live(env: &SessionEnv) -> bool {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from);
    parent_live_in(env, runtime.as_deref(), &SystemDisplays)
}

fn parent_live_in(env: &SessionEnv, runtime: Option<&std::path::Path>, d: &impl Displays) -> bool {
    let own_x = env.x11.as_ref().and_then(|x| local_x_display(&x.display));
    env.parent.iter().any(|(k, v)| match *k {
        "WAYLAND_DISPLAY" => display_live(k, v, runtime, &env.wayland_display, d),
        "DISPLAY" => {
            (own_x.is_none() || local_x_display(v) != own_x)
                && display_live(k, v, runtime, &env.wayland_display, d)
        }
        _ => false,
    })
}

/// Who listens on a display's Unix socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Listener {
    /// No socket there, or nothing accepts on it.
    Gone,
    User,
    Root,
    Other,
}

/// What [`display_live`] reads of the system.
trait Displays {
    fn listener(&self, path: &std::path::Path) -> Listener;
    /// Whether one of the user's online X11 sessions records X display `:n` ([`x11_session_on`]).
    fn x_session(&self, n: u32) -> bool;
}

struct SystemDisplays;

impl Displays for SystemDisplays {
    fn listener(&self, path: &std::path::Path) -> Listener {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        // Not followed: /tmp/.X11-unix is world-writable, so a link there could name any socket.
        let Ok(m) = std::fs::symlink_metadata(path) else {
            return Listener::Gone;
        };
        if !m.file_type().is_socket() || !crate::takeback::socket_accepts(path) {
            return Listener::Gone;
        }
        // SAFETY: getuid has no preconditions.
        let own = unsafe { libc::getuid() };
        match m.uid() {
            uid if uid == own => Listener::User,
            0 => Listener::Root,
            _ => Listener::Other,
        }
    }

    fn x_session(&self, n: u32) -> bool {
        use reprisebus::logind;
        let record = logind::own_user_record();
        x11_session_on(n, &logind::online_sessions(&record), logind::session_record)
    }
}

/// Whether one of the `online` sessions (records from `record_of`) is an X11 session on `:n`. A
/// display manager may record `DISPLAY` for a Wayland session too.
fn x11_session_on(n: u32, online: &[&str], record_of: impl Fn(&str) -> String) -> bool {
    online.iter().any(|id| {
        let record = record_of(id);
        let display = record.lines().find_map(|l| l.strip_prefix("DISPLAY="));
        reprisebus::logind::type_of_session(&record) == Some("x11")
            && display.and_then(local_x_display) == Some(n)
    })
}

/// The number of a local X display (`:N`, `unix:N`, either with `.screen`).
fn local_x_display(value: &str) -> Option<u32> {
    let (host, rest) = value.rsplit_once(':')?;
    (host.is_empty() || host == "unix").then_some(())?;
    rest.split('.').next()?.parse().ok()
}

/// Whether `var`'s `value` names a live display other than `own`: the user's Wayland socket under
/// `runtime`, or a local X server of the user's or of one of their sessions. A remote X counts.
fn display_live(
    var: &str,
    value: &str,
    runtime: Option<&std::path::Path>,
    own: &str,
    d: &impl Displays,
) -> bool {
    use std::path::{Path, PathBuf};
    if var != "WAYLAND_DISPLAY" {
        let remote = value
            .rsplit_once(':')
            .is_some_and(|(host, _)| !host.is_empty() && host != "unix");
        let Some(n) = local_x_display(value) else {
            return remote;
        };
        return match d.listener(&PathBuf::from(format!("/tmp/.X11-unix/X{n}"))) {
            Listener::User => true,
            Listener::Root => d.x_session(n),
            Listener::Gone | Listener::Other => false,
        };
    }
    if value == own {
        return false;
    }
    let Some(runtime) = runtime else {
        return true;
    };
    if Path::new(value) == runtime.join(own) {
        return false;
    }
    d.listener(&runtime.join(value)) == Listener::User
}

/// Whether `record` is of a session a login manager opened: "wayland" under a PAM service but
/// "login", local unless reprise-login's. [`own_session`] and [`gives_way_to`] both read by it.
fn login_manager_opened(record: &str) -> bool {
    use reprisebus::logind;
    let Some(service) = logind::service_of_session(record) else {
        return false;
    };
    logind::opened_type_of_session(record) == Some("wayland")
        && service != "login"
        && (!logind::is_remote_session(record) || repriselogin::USER_SERVICES.contains(&service))
}

/// The logind session a display manager started for Reprise: the session of `cgroup` (a
/// `/proc/<pid>/cgroup` listing) whose logind record, from `record_of`, belongs to `uid` and is
/// [`login_manager_opened`].
fn own_session(cgroup: &str, uid: u32, record_of: impl Fn(&str) -> String) -> Option<String> {
    use reprisebus::logind;
    let id = logind::session_of_cgroup(cgroup)?;
    let record = record_of(id);
    let own = logind::uid_of_session(&record) == Some(uid) && login_manager_opened(&record);
    own.then(|| id.to_string())
}

/// Reprise's portal backend unit and the portal frontend that routes to it.
pub(crate) const PORTAL_UNITS: [&str; 2] = ["reprise-portal.service", "xdg-desktop-portal.service"];

/// The command that stops the session target an ended Reprise session left to a nested run whose
/// parent still runs, and the portal backend; the `frontend` too when it serves that session.
pub(crate) fn stop_left_units(frontend: bool) -> Vec<String> {
    let mut c: Vec<String> = ["systemctl", "--user", "--no-block", "stop"]
        .map(String::from)
        .to_vec();
    c.extend([SESSION_TARGET, PORTAL_UNITS[0]].map(String::from));
    if frontend {
        c.push(PORTAL_UNITS[1].into());
    }
    c
}

/// Who else uses the user manager while a session ends.
pub enum Beside {
    Nothing,
    /// Another Reprise session of the user: it holds the variables and units or takes them back.
    Reprise,
    /// Another desktop ([`other_desktop_runs`]) and no other Reprise session.
    Desktop(DesktopBeside),
}

/// What a session ending beside another desktop finds in the user manager.
pub struct DesktopBeside {
    /// The manager's variables now; None when it did not answer.
    manager: Option<Vec<(String, String)>>,
    /// The values the session's start published over ([`REPLACED`]).
    replaced: Option<Vec<(String, String)>>,
    /// Whether the portal frontend runs with this session's `WAYLAND_DISPLAY`.
    frontend_ours: bool,
}

/// The variables Xwayland's give-up takes out of the user manager ([`unpublish_x11`]).
const X11_VARS: [&str; 2] = ["DISPLAY", "XAUTHORITY"];

/// Whether variable `k` names this session, as opposed to one another desktop on the seat shares
/// (`XDG_SESSION_TYPE`, `XDG_SEAT`, `XCURSOR_*`, `GTK_USE_PORTAL`, `QT_*`).
fn names_session(k: &str) -> bool {
    [
        "WAYLAND_DISPLAY",
        "DISPLAY",
        "XAUTHORITY",
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_DESKTOP",
    ]
    .contains(&k)
        || k.starts_with("REPRISE_")
}

impl DesktopBeside {
    /// Of `names`, those the manager still holds `env`'s published value of (all of them when it
    /// did not answer, and the X11 ones no longer published), as the values to set back (the ones
    /// replaced) and the names to unset. Without [`REPLACED`] only those that [`names_session`]
    /// are unset, and only `REPRISE_*` when the manager did not answer either.
    fn hand_back(&self, env: &SessionEnv, names: Vec<String>) -> (Vec<String>, Vec<String>) {
        let published = export_argv(env);
        let ours =
            |k: &str| (published.iter().skip(2)).find_map(|a| a.strip_prefix(k)?.strip_prefix('='));
        fn value<'a>(list: &'a [(String, String)], k: &str) -> Option<&'a str> {
            list.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
        }
        let x11_gone = env.x11.is_none();
        let answered = self.manager.is_some();
        let (mut set, mut unset) = (Vec::new(), Vec::new());
        for k in names {
            let (taken, held) = match self.manager.as_deref().map(|m| value(m, &k)) {
                None => (true, true),
                Some(Some(now)) => (Some(now) == ours(&k), true),
                Some(None) => (x11_gone && X11_VARS.contains(&k.as_str()), false),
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

/// The user manager's values of the variables a session starting beside another desktop
/// published over, read before it published; None when the start ran alone, the read failed, or
/// the values were a Reprise session's.
static REPLACED: Mutex<Option<Vec<(String, String)>>> = Mutex::new(None);

/// Of `manager` (the user manager's variables), those a session can publish. None while they are
/// a Reprise session's, crashed or still running: they are not the other desktop's to get back.
fn replaced(manager: &[(String, String)]) -> Option<Vec<(String, String)>> {
    if manager
        .iter()
        .any(|(k, _)| k == reprisefs::sysinfo::VERSION_ENV)
    {
        return None;
    }
    let exported = exported_names();
    Some(
        (manager.iter())
            .filter(|(k, _)| exported.contains(&k.as_str()))
            .cloned()
            .collect(),
    )
}

/// The user manager's variables; None when it does not answer, and in a test build.
fn manager_environment() -> Option<Vec<(String, String)>> {
    if cfg!(test) {
        return None;
    }
    match reprisebus::units::user_environment() {
        Ok(env) => Some(
            (env.iter())
                .filter_map(|a| a.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        ),
        Err(e) => {
            log::info!("user manager environment: {e}");
            None
        }
    }
}

/// The commands that end the session `env` published, in order: unset (or, while the parent owns
/// them, restore the parent's) variables in the systemd user manager, stop the portal backend, and
/// the session target, [`A11Y_REGISTRY`] and frontend too unless the parent owns them (it reads
/// `XDG_CURRENT_DESKTOP` once, so a survivor would route the next desktop's dialogs here).
/// dbus-broker defers to systemd, so that is all to undo. With `end_processes` and not nested, the
/// app scopes stop too, and a session of our own that reprise-login started is terminated last:
/// logind leaves its processes running without `KillUserProcesses`, e.g. a windowless Deskflow
/// server. Another display manager's session is left to [`end_leftovers`].
///
/// [`Beside::Reprise`]: the variables and units stay as they are, nested or not, and only this
/// session's app scopes stop (none when nested). [`Beside::Desktop`] unless the parent owns them:
/// the variables go as [`DesktopBeside::hand_back`] says, and the registries and a frontend
/// started for that desktop stay.
pub fn end_commands(env: &SessionEnv, end_processes: bool, beside: &Beside) -> Vec<Vec<String>> {
    let user = |verb: &str| vec!["systemctl".to_string(), "--user".into(), verb.into()];
    let nested = !env.parent.is_empty();
    let restores = env.parent_owns();
    let another_runs = matches!(beside, Beside::Reprise);
    let desktop = match beside {
        Beside::Desktop(d) if !restores => Some(d),
        _ => None,
    };
    let owned: Vec<String> = owned_names(env)
        .into_iter()
        .filter(|k| !restores || !env.parent.iter().any(|(p, _)| p == k))
        .map(String::from)
        .collect();
    let (set, unset) = match desktop {
        _ if another_runs => (Vec::new(), Vec::new()),
        Some(d) => d.hand_back(env, owned),
        None if restores => {
            let parent = env.parent.iter().map(|(k, v)| format!("{k}={v}"));
            (parent.collect(), owned)
        }
        None => (Vec::new(), owned),
    };
    let mut out = Vec::new();
    for (verb, args) in [("set-environment", set), ("unset-environment", unset)] {
        if !args.is_empty() {
            let mut c = user(verb);
            c.extend(args);
            out.push(c);
        }
    }
    let mut stop = user("stop");
    stop.insert(2, "--no-block".into());
    let stop_verb = stop.len();
    match (another_runs, restores, desktop) {
        (true, _, _) => {}
        (false, true, _) => stop.push(PORTAL_UNITS[0].into()),
        (false, false, Some(d)) => {
            stop.extend([SESSION_TARGET, PORTAL_UNITS[0]].map(String::from));
            if d.frontend_ours {
                stop.push(PORTAL_UNITS[1].into());
            }
        }
        (false, false, None) => {
            stop.push(SESSION_TARGET.into());
            stop.push(A11Y_REGISTRY.into());
            stop.extend(PORTAL_UNITS.iter().map(|u| u.to_string()));
        }
    }
    if end_processes && !nested {
        if !another_runs {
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
        && !nested
        && let Some(id) = &env.logind_session
    {
        out.push(vec![
            "loginctl".into(),
            "terminate-session".into(),
            id.clone(),
        ]);
    }
    out
}

/// A process as /proc shows it, read by [`Proc::read`].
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

/// One of a process's open files: the path its descriptor names, and for a display lock in the
/// runtime directory the file's identity.
#[derive(Clone, Debug)]
pub(crate) struct Open {
    pub path: std::path::PathBuf,
    pub id: Option<FileId>,
}

/// A file's device and inode.
pub(crate) type FileId = (u64, u64);

impl Proc {
    /// Process `pid`, which `pidfd` names, under `proc` (`/proc` outside tests), when it runs
    /// `own`'s program and placement puts it on the host; None if it exited during the reads.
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
        // Stat only a display lock's descriptor: a stat reaches the file system, which may hang.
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
        Some(Proc {
            pid,
            comm,
            uid,
            cgroup,
            stat,
            open,
        })
    }
}

/// When a compositor started: `/proc/<pid>/stat`'s start time in clock ticks since boot, then
/// its pid, so two that started in the same tick still order one way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Started {
    ticks: u64,
    pid: u32,
}

/// When process `pid` with the `/proc/<pid>/stat` listing `stat` started; None when it does not
/// parse.
fn start_of(pid: u32, stat: &str) -> Option<Started> {
    let (_, rest) = stat.rsplit_once(')')?;
    // Field 22 of the listing; the state, field 3, follows the `)`.
    let ticks = rest.split_whitespace().nth(19)?.parse().ok()?;
    Some(Started { ticks, pid })
}

/// The parent pid in the `/proc/<pid>/stat` listing `stat`, field 4.
fn parent_in_stat(stat: &str) -> Option<u32> {
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// Whether the `/proc/<pid>/stat` listing `stat` is of a process that exited and waits to be
/// reaped: state Z or X.
fn stat_exited(stat: &str) -> bool {
    let state = stat
        .rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().next());
    matches!(state, Some("Z" | "X"))
}

/// The compositor that asks about the user's other runs.
#[derive(Clone, Debug)]
pub(crate) struct Own {
    pub pid: u32,
    pub comm: String,
    pub uid: u32,
    /// Its logind session, by its cgroup.
    pub session: Option<String>,
    /// The logind session its launches name in their app scopes
    /// ([`reprisefs::scope::session_pattern`]).
    pub launches: Option<String>,
    /// `XDG_RUNTIME_DIR`.
    pub runtime: Option<std::path::PathBuf>,
    /// The `wayland-N.lock` files in `runtime`.
    pub locks: Vec<FileId>,
    pub started: Option<Started>,
}

impl Own {
    pub(crate) fn read() -> Own {
        let pid = std::process::id();
        let cgroup = reprisebus::logind::own_cgroup();
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from);
        Own {
            pid,
            comm: std::fs::read_to_string("/proc/self/comm").unwrap_or_default(),
            // SAFETY: getuid cannot fail and touches no memory.
            uid: unsafe { libc::getuid() },
            session: reprisebus::logind::session_of_cgroup(&cgroup).map(String::from),
            launches: reprisefs::scope::launch_session(),
            locks: runtime.as_deref().map_or_else(Vec::new, display_locks),
            runtime,
            started: start_of(pid, &stat),
        }
    }
}

/// Another compositor of the user, as [`run_of`] finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Run<'a> {
    /// In logind session `id`; `started` is None when its listing does not parse.
    Session {
        id: &'a str,
        started: Option<Started>,
    },
    /// Outside every session scope ([`unscoped_reprise`]).
    Unscoped(Started),
}

/// The identities of the `wayland-N.lock` files in `runtime`.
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

/// Whether `p`, outside every logind session scope, is another run of `own`'s program and user
/// that serves one of `own.locks`.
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

/// Whether `name` is `wayland-N`, as the compositor names its display.
fn is_wayland_socket(name: &str) -> bool {
    name.strip_prefix("wayland-")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// What `p` is to `own`: a run in one of the `online` logind sessions of the user but `own`'s,
/// or an [`unscoped_reprise`] one.
fn run_of<'a>(p: &'a Proc, own: &Own, online: &[&str]) -> Option<Run<'a>> {
    let Some(id) = reprisebus::logind::session_of_cgroup(&p.cgroup) else {
        return unscoped_reprise(p, own)
            .then(|| start_of(p.pid, &p.stat).map(Run::Unscoped))
            .flatten();
    };
    // A compositor that exited but isn't reaped yet runs no session.
    let counts = p.pid != own.pid
        && p.comm == own.comm
        && !stat_exited(&p.stat)
        && Some(id) != own.session.as_deref()
        && online.contains(&id);
    counts.then(|| Run::Session {
        id,
        started: start_of(p.pid, &p.stat),
    })
}

/// Whether one of `procs` is a run of the user's but `own` ([`run_of`]) that `counts`.
fn runs_elsewhere(
    own: &Own,
    online: &[&str],
    procs: &[Proc],
    counts: impl Fn(&Run) -> bool,
) -> bool {
    (procs.iter()).any(|p| run_of(p, own, online).is_some_and(|r| counts(&r)))
}

/// Whether Reprise runs in another of the user's logind sessions, or outside every session
/// ([`unscoped_reprise`]): its user manager, portals and app scopes are then shared with it.
pub fn another_session_runs_reprise() -> bool {
    reprise_runs_in_another(&Own::read(), |_| true)
}

/// Whether another desktop runs in one of the user's sessions but this one and `given_way`: it
/// shares the user manager, and its units bind `graphical-session.target`, which a stop by name
/// would take down. `session_id` names this one where its cgroup names none.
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

/// The logind session of `cgroup` (a `/proc/<pid>/cgroup` listing), else `session_id` when its
/// record from `record_of` is Reprise's: one inherited from another desktop would hide that one.
fn own_session_id<'a>(
    cgroup: &'a str,
    session_id: Option<&'a str>,
    record_of: impl Fn(&str) -> String,
) -> Option<&'a str> {
    let reprise =
        |id: &&str| reprisebus::logind::desktop_of_session(&record_of(id)) == Some("reprise");
    reprisebus::logind::session_of_cgroup(cgroup).or(session_id.filter(reprise))
}

/// Whether one of the `online` sessions but `own` and `given_way` is Wayland or X11 by its record
/// and not Reprise's, by its record or by `running_reprise` (asked once, for those sessions).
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
            // A crashed Reprise session stays online a while after its compositor is gone.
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

/// Which of `sessions` a Reprise compositor runs in, from one walk of /proc.
fn running_reprise(sessions: &[&str]) -> HashSet<String> {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let own_comm = read("/proc/self/comm");
    let me = std::process::id();
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return HashSet::new();
    };
    let pids = dir
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok());
    pids.filter(|&pid| pid != me)
        .filter_map(|pid| {
            let cgroup = read(&format!("/proc/{pid}/cgroup"));
            let id = reprisebus::logind::session_of_cgroup(&cgroup)?;
            (sessions.contains(&id)
                && read(&format!("/proc/{pid}/comm")) == own_comm
                && !exited(pid))
            .then(|| id.to_string())
        })
        .collect()
}

/// Whether Reprise runs in another of the user's sessions, or outside every session, that
/// this one gives way `to`.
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

/// [`session_runs_reprise_given_way_to`] over the user's `online` sessions, with `procs` walking
/// /proc. Only a session's run can count for a login manager's, so with no `online` session but
/// `own`'s nothing is walked.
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
    runs_elsewhere(own, online, &procs(own), |run| {
        gives_way_to(to, run, &record_of, own.started)
    })
}

/// Whether this compositor, started at `own`, gives way `to` the compositor `run`; `record_of`
/// reads a session's logind record. Only a session's record can say a login manager opened it.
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

/// Whether a compositor that started at `other` started before `own`; an unknown start, of
/// either, counts as before.
fn started_before(other: Option<Started>, own: Option<Started>) -> bool {
    match (other, own) {
        (Some(other), Some(own)) => other < own,
        _ => true,
    }
}

/// Whether Reprise runs in another of the user's online sessions, or outside every session, that
/// `counts`; `own` is the compositor asking.
fn reprise_runs_in_another(own: &Own, counts: impl Fn(&Run) -> bool) -> bool {
    let record = reprisebus::logind::own_user_record();
    let procs = procs_like(std::path::Path::new("/proc"), own);
    runs_elsewhere(
        own,
        &reprisebus::logind::online_sessions(&record),
        &procs,
        counts,
    )
}

/// The processes under `proc` but `own` that run `own`'s program, by their `comm`.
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

/// Whether process `pid` exited and waits to be reaped: its `/proc/<pid>/stat` state is Z or X.
fn exited(pid: u32) -> bool {
    stat_exited(&std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default())
}

/// Run `end_commands` as the compositor exits, then [`end_leftovers`] where they leave the
/// session's own processes running. The caller finishes the returned [`Leftovers`].
pub fn end_session_env(env: &SessionEnv, end_processes: bool) -> Option<Leftovers> {
    {
        let _held = lock(&REPUBLISHING);
        *lock(&LIVE) = None;
    }
    run_waited(end_commands(env, end_processes, &beside_at_end(env)));
    end_leftovers(leftovers_session(env, end_processes)?)
}

/// Who else uses the user manager as the session `env` ends. Another desktop is asked about
/// only when the variables and units are this session's to end.
fn beside_at_end(env: &SessionEnv) -> Beside {
    if another_session_runs_reprise() {
        return Beside::Reprise;
    }
    if env.parent_owns() || !other_desktop_runs(env.session_id.as_deref(), None) {
        return Beside::Nothing;
    }
    // A wedged user manager must not hold the compositor's exit: past the wait, the variables
    // count as unread and the frontend as another's.
    const WAIT: std::time::Duration = std::time::Duration::from_secs(2);
    let display = env.wayland_display.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let frontend = crate::takeback::frontend_display();
        let _ = tx.send((
            manager_environment(),
            frontend.as_deref() == Some(display.as_str()),
        ));
    });
    let (manager, frontend_ours) = rx.recv_timeout(WAIT).unwrap_or_else(|_| {
        log::warn!("the user manager did not answer within {WAIT:?}");
        (None, false)
    });
    Beside::Desktop(DesktopBeside {
        manager,
        replaced: lock(&REPLACED).clone(),
        frontend_ours,
    })
}

/// The logind session whose leftover processes the end signals: a display manager's other than
/// reprise-login, with `end_processes`. A nested run leaves its session's processes alone.
fn leftovers_session(env: &SessionEnv, end_processes: bool) -> Option<&str> {
    (end_processes && !env.reprise_login && env.parent.is_empty()).then_some(())?;
    env.logind_session.as_deref()
}

/// How long a leftover has to exit after SIGTERM before it gets SIGKILL.
const LEFTOVER_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// SIGTERM every process in session `id`'s scope, its sub-cgroups included, but this one and its
/// ancestors. The display manager's helper is an ancestor: it sees the compositor exit and ends
/// the session itself, where terminating the session would kill it first. None when this process
/// is not in that scope.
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

/// The `session-<id>.scope` cgroup that cgroup `path` is or lies below, as
/// [`reprisebus::logind::session_of_cgroup`] finds it.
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

/// The pids in the `cgroup.procs` of cgroup directory `dir` and of every cgroup below it.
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

/// Whether cgroup `path` is `scope` or lies below it.
fn within_cgroup(path: &str, scope: &str) -> bool {
    path.strip_prefix(scope)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The leftovers sent SIGTERM, held by pidfd so a later SIGKILL cannot reach a reused pid.
pub struct Leftovers {
    fds: Vec<std::os::fd::OwnedFd>,
    deadline: std::time::Instant,
}

impl Leftovers {
    /// SIGTERM each of `pids` whose cgroup is `scope` or below it. The pidfd is opened before `/proc` is read
    /// and the signal goes through it, so a pid reused in between fails the signal.
    fn term(pids: Vec<u32>, scope: &str, grace: std::time::Duration) -> Self {
        let fds = (pids.into_iter())
            .filter_map(|pid| {
                let fd = crate::hang::process_pidfd(i32::try_from(pid).ok()?).ok()?;
                let cgroup = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
                let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
                within_cgroup(path, scope).then_some(())?;
                crate::screenrecord::signal(&fd, libc::SIGTERM).ok()?;
                Some(fd)
            })
            .collect();
        Self {
            fds,
            deadline: std::time::Instant::now() + grace,
        }
    }

    /// Wait until each leftover exited or the grace passed, then SIGKILL the rest without waiting.
    pub fn finish(mut self) {
        loop {
            self.fds.retain(|fd| !crate::hang::exited(fd));
            if self.fds.is_empty() || std::time::Instant::now() >= self.deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !self.fds.is_empty() {
            log::warn!(
                "killing {} leftover processes that outlived SIGTERM",
                self.fds.len()
            );
        }
        for fd in &self.fds {
            let _ = crate::screenrecord::signal(fd, libc::SIGKILL);
        }
    }
}

/// The pids of `scope` above 1, other than `me` and its ancestors through `parent_of`. A process
/// outside the pid namespace reads as 0.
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
    scope
        .into_iter()
        .filter(|&p| p > 1 && !kept.contains(&p))
        .collect()
}

/// Process `pid`'s parent, from `/proc/<pid>/stat`.
fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// The command that stops the app scopes a previous session left behind when it crashed, before
/// this one starts any. None when nested (the scopes are the parent's), with `end_processes` off
/// (they were left on purpose), while another session may run (see [`Others::may_run`]) or
/// this session defers to another (the user manager's scopes are that session's), or
/// `after_crash`: the programs that outlived the crash keep running.
pub fn stale_scopes_command(
    env: &SessionEnv,
    end_processes: bool,
    others: Others,
    after_crash: bool,
) -> Option<Vec<String>> {
    let others = others.may_run() || env.defers_user_units;
    (end_processes && env.parent.is_empty() && !others && !after_crash).then(|| {
        [
            "systemctl",
            "--user",
            "--no-block",
            "stop",
            reprisefs::scope::PATTERN,
        ]
        .map(String::from)
        .to_vec()
    })
}

/// Run `stale_scopes_command`, waited on so its pattern matches only scopes that existed before.
pub fn stop_stale_scopes(env: &SessionEnv, end_processes: bool, others: Others, after_crash: bool) {
    run_waited(Vec::from_iter(stale_scopes_command(
        env,
        end_processes,
        others,
        after_crash,
    )));
}

/// Whether another compositor holds `org.reprise.Tray` on the session bus, None without a bus or
/// an answer. Asked before this one's tray thread requests the name.
pub fn another_session_on_bus() -> Option<bool> {
    const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);
    let owned = async || -> zbus::Result<bool> {
        let conn = zbus::connection::Builder::session()
            .method_timeout(TIMEOUT)
            .build()
            .await?;
        let name = zbus::names::BusName::try_from(reprisebus::tray::NAME)?;
        Ok(zbus::fdo::DBusProxy::new(&conn)
            .await?
            .name_has_owner(name)
            .await?)
    };
    zbus::block_on(owned())
        .inspect_err(|e| log::debug!("{}: {e}", reprisebus::tray::NAME))
        .ok()
}

/// What a starting compositor found of the user's other Reprise sessions.
#[derive(Clone, Copy, Debug)]
pub struct Others {
    /// [`another_session_on_bus`].
    pub on_bus: Option<bool>,
    /// [`another_session_runs_reprise`].
    pub elsewhere: bool,
}

impl Others {
    /// Whether another Reprise session of this user may run, sharing its user manager and
    /// runtime directory: unless both the bus and logind's sessions say none runs.
    pub fn may_run(self) -> bool {
        self.on_bus != Some(false) || self.elsewhere
    }
}

/// Whether a compositor starting a session drops the undo history the runtime directory still
/// holds: not after a crash, while it `defers` to another session, or while another session
/// may share the directory.
pub fn drops_undo_history(after_crash: bool, defers: bool, others: Others) -> bool {
    !after_crash && !defers && !others.may_run()
}

/// Run `cmds` in order, giving all of them `WAIT` together. Best effort: failures are logged,
/// never waited on past the deadline.
fn run_waited(cmds: Vec<Vec<String>>) {
    const WAIT: std::time::Duration = std::time::Duration::from_secs(2);
    let deadline = std::time::Instant::now() + WAIT;
    for argv in cmds {
        if held_in_test(&argv) {
            continue;
        }
        let mut c = std::process::Command::new(&argv[0]);
        c.args(&argv[1..]);
        detach(&mut c);
        let mut child = match c.spawn() {
            Ok(child) => child,
            Err(e) => {
                log::warn!("{argv:?}: {e}");
                return;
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
                    log::warn!("{argv:?} still running at exit; not waiting for it");
                    return;
                }
            }
        }
    }
}

/// A start: the xdg-activation token of the user's act, whether the last input was a key, the
/// user's turn count then (`activation::Turns`), which its first window's launch keeps
/// ([`crate::mapfocus::Launch::turns`]), and the connector of the screen it was made on.
#[derive(Clone, Debug)]
pub struct Launch {
    pub token: Option<String>,
    pub by_key: bool,
    pub turns: u64,
    pub output: Option<String>,
    /// The name of the program, for a start by the user that says so when it ends with an error
    /// right away (`startfail`).
    pub tells: Option<String>,
}

impl Launch {
    /// A start without a token at turn count `turns`: its first window takes the keyboard only
    /// until the user turns.
    pub fn bare(turns: u64) -> Launch {
        Launch {
            token: None,
            by_key: false,
            turns,
            output: None,
            tells: None,
        }
    }

    /// [`Launch::bare`] for a start no user act made, stamped as at login
    /// ([`crate::activation::LOGIN_TURNS`]) whenever it runs.
    pub fn at_login() -> Launch {
        Launch::bare(crate::activation::LOGIN_TURNS)
    }
}

/// `cmd` as a `sh -c` process with the session's variables exported, handed `launch`'s token and
/// by-key mark ([`reprisebus::instance::Handoff::apply`]).
/// None when `env` refuses programs.
pub fn command(
    cmd: &str,
    env: &SessionEnv,
    launch: Option<&Launch>,
) -> Option<std::process::Command> {
    let name = crate::session::program(cmd).unwrap_or_else(|| "sh".into());
    command_argv(&log_name(None, &name), &"sh", &["-c", cmd], env, launch)
}

/// Program names whose refusal is already in the journal.
static REFUSED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// `program` with `args` as a process of its own, no shell: a desktop entry's `Exec`
/// (`reprisefs::apps::exec_argv`). [`command`] and every `spawn*` build their command here, so
/// this is where [`SessionEnv::refuses_programs`] stops one: None, logged once per `name`.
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
}

/// Returns whether the shell started; what it runs may still fail.
pub fn spawn(cmd: &str, env: &SessionEnv, launch: Option<&Launch>) -> bool {
    spawn_in(cmd, None, env, launch)
}

/// `spawn` in an app scope, as [`spawn_argv_in`] does.
pub fn spawn_in(cmd: &str, app: Option<&AppId>, env: &SessionEnv, launch: Option<&Launch>) -> bool {
    let name = log_name(
        app,
        &crate::session::program(cmd).unwrap_or_else(|| "sh".into()),
    );
    let argv = reprisefs::scope::in_scope(&["sh", "-c", cmd], AppId::new(&name).as_ref());
    let Some(c) = command_argv(&name, &argv[0], &argv[1..], env, launch) else {
        return false;
    };
    match start(c, &name, Some(&name), launch) {
        Ok(_) => true,
        Err(e) => {
            log::error!("spawn {name:?}: {e}");
            false
        }
    }
}

/// `spawn` for an argument vector; an empty one is logged and skipped.
pub fn spawn_argv<S: AsRef<std::ffi::OsStr> + std::fmt::Debug>(
    argv: &[S],
    env: &SessionEnv,
    launch: Option<&Launch>,
) {
    spawn_argv_in(argv, None, None, env, launch);
}

/// `spawn_argv` in `dir` (else reprise's own; a `dir` that is no folder fails it) inside
/// `app-reprise-<name>-*.scope`, which gives the portal its app id: `name` is `app`, else the
/// program's name. False when the program did not start, which it logs.
pub fn spawn_argv_in<S: AsRef<std::ffi::OsStr> + std::fmt::Debug>(
    argv: &[S],
    app: Option<&AppId>,
    dir: Option<&std::path::Path>,
    env: &SessionEnv,
    launch: Option<&Launch>,
) -> bool {
    let program = argv.first().map(|p| p.as_ref().to_string_lossy());
    let name = (program.as_ref()).and_then(|p| AppId::new(&log_name(app, p)));
    match try_spawn_argv_in(argv, name.as_ref(), dir, env, launch) {
        Ok(_) => true,
        Err(e) => {
            // The arguments stay out of the log: they may hold text the user typed.
            log::error!("spawn {}: {e}", program.unwrap_or_default());
            false
        }
    }
}

/// [`spawn_argv_in`] that hands back the pid, None for a refused launch, or why the program did
/// not start (the exec's own error, such as a missing interpreter). Waits for the exec, so a
/// program on a hung mount blocks the caller. Without an `app` it starts unscoped.
pub fn try_spawn_argv_in<S: AsRef<std::ffi::OsStr> + std::fmt::Debug>(
    argv: &[S],
    app: Option<&AppId>,
    dir: Option<&std::path::Path>,
    env: &SessionEnv,
    launch: Option<&Launch>,
) -> std::io::Result<Option<u32>> {
    let what = first(argv)?.as_ref().to_string_lossy();
    let name = log_name(app, &what);
    let argv = reprisefs::scope::in_scope(argv, app);
    let Some(mut c) = command_argv(&name, &argv[0], &argv[1..], env, launch) else {
        return Ok(None);
    };
    if let Some(dir) = dir {
        c.current_dir(dir);
    }
    start(c, &what, Some(&name), launch).map(Some)
}

/// [`try_spawn_argv_in`] in `app`'s scope (unscoped without one) without `systemd-run` in front,
/// whose error would hide the exec's: the child waits before its exec until it is in the scope
/// ([`reprisefs::scope::hold`]), so this also waits on the session bus. For off the loop.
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
    if let Some(app) = app {
        reprisefs::scope::hold(&mut c, app)?;
    }
    start_forked(c, &what, Some(&name), launch).map(Some)
}

/// `argv` unscoped with the session's environment, its stdin and stdout piped to the caller and
/// its stderr to the journal, for a dialog child the caller feeds, reads and waits on itself
/// (`Child::wait`) rather than [`reap_children`]. Its first window takes the keyboard as a
/// launch's does, until the user turns from turn count `turns`. Forks, so for off the loop. None
/// when this session starts no programs.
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

/// `argv` unscoped with the session's environment and its stderr piped back, for a helper the
/// caller waits on itself (`Child::wait`) rather than [`reap_children`], `inherit` left open in
/// it under the same number. None when this session starts no programs.
pub fn spawn_waited<S: AsRef<std::ffi::OsStr>>(
    argv: &[S],
    env: &SessionEnv,
    inherit: Option<std::os::fd::BorrowedFd>,
) -> std::io::Result<Option<std::process::Child>> {
    let program = first(argv)?;
    let name = log_name(None, &program.as_ref().to_string_lossy());
    let Some(mut c) = command_argv(&name, program, &argv[1..], env, None) else {
        return Ok(None);
    };
    detach(&mut c);
    if let Some(fd) = inherit.map(|f| std::os::fd::AsRawFd::as_raw_fd(&f)) {
        // SAFETY: runs between fork and exec; fcntl is async-signal-safe and clears close-on-exec
        // on the child's copy of `fd` only.
        unsafe {
            c.pre_exec(move || match libc::fcntl(fd, libc::F_SETFD, 0) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            });
        }
    }
    c.stdout(std::process::Stdio::null());
    c.stderr(std::process::Stdio::piped());
    c.spawn().map(Some)
}

fn first<S>(argv: &[S]) -> std::io::Result<&S> {
    argv.first()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "empty command line"))
}

/// The app scope of a program started with no desktop entry: its own name, as [`spawn_argv_in`]
/// names it.
pub fn program_app(program: &std::ffi::OsStr) -> Option<AppId> {
    AppId::new(&log_name(None, &program.to_string_lossy()))
}

/// The journal identifier of a spawned program: its app id, else its file name.
fn log_name(app: Option<&AppId>, program: &str) -> String {
    match app {
        Some(app) => app.to_string(),
        None => program.rsplit('/').next().unwrap_or(program).to_string(),
    }
}

/// The app scope of shell command `cmd`: the app of the entry in `apps` named like the program it
/// runs or whose `Exec` runs that program, else the program's own name (systemd's
/// `basename(argv[0])` fallback). `gtk-launch <id>` takes the entry it names. None when it starts
/// through another launcher such as `sh` or `env`.
pub fn command_app(cmd: &str, apps: &[reprisefs::apps::AppEntry]) -> Option<AppId> {
    if let Some(id) = gtk_launch_id(cmd) {
        return apps.iter().find(|e| e.id == id).map(|e| e.id.app_id());
    }
    let whole = reprisefs::apps::unquoted(cmd.trim());
    let whole = whole.map(|word| reprisefs::apps::exec_quote(&word));
    let program = crate::session::program(whole.as_deref().unwrap_or(cmd))?;
    let program = program.trim_matches('\'');
    if program.contains('=') {
        return None;
    }
    let named = AppId::new(program)?;
    let entry = reprisefs::apps::entry_for_app_id(apps, &named, |_| true).or_else(|| {
        apps.iter()
            .find(|e| crate::session::program(&e.exec_line).as_deref() == Some(program))
    });
    Some(entry.map_or(named, |e| e.id.app_id()))
}

/// The path a Run line names when the whole line is one path: absolute or under `~`, in quotes as
/// Browse... writes it, or one backslash-escaped word as completion writes it. None for a line the
/// shell would read as more than a path.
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

/// The path that is there under the whole of Run line `cmd`, whose spaces and signs `sh` would
/// read as more. None when its first word is a program's path: the line is then a command. Stats:
/// call it off the loop.
pub fn spaced_path(cmd: &str, home: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    use reprisefs::apps::typed_path;
    let path = typed_path(cmd, home)?;
    let word = typed_path(cmd.split_whitespace().next()?, home)?;
    let runs = reprisefs::autostart::find_program(&word.to_string_lossy()).is_some();
    (!runs && path.exists()).then_some(path)
}

/// The program a Run line's first word starts: a path or a name looked up on `PATH`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunProgram {
    Path(std::path::PathBuf),
    Name(String),
}

impl RunProgram {
    /// Whether nothing is there to start: no file at the path, or no executable file of the name
    /// in any folder of `path` (the `PATH` the shell gets; None says nothing is missing). Stats:
    /// call it off the loop.
    pub fn missing(&self, path: Option<&std::ffi::OsStr>) -> bool {
        use std::os::unix::fs::PermissionsExt;
        match self {
            RunProgram::Path(p) => {
                matches!(std::fs::metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            }
            RunProgram::Name(name) => path.is_some_and(|path| {
                !std::env::split_paths(path)
                    .filter(|dir| dir.is_absolute())
                    .filter_map(|dir| std::fs::metadata(dir.join(name)).ok())
                    .any(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            }),
        }
    }
}

/// Words `sh` runs itself, or reads as part of its grammar, rather than looking up on `PATH`.
const SHELL_WORDS: [&str; 51] = [
    "!", ".", ":", "[", "alias", "bg", "break", "builtin", "case", "cd", "command", "continue",
    "declare", "do", "done", "echo", "elif", "else", "esac", "eval", "exec", "exit", "export",
    "false", "fg", "fi", "for", "function", "getopts", "hash", "if", "jobs", "kill", "local",
    "printf", "pwd", "read", "readonly", "return", "set", "shift", "source", "test", "then",
    "trap", "true", "type", "ulimit", "umask", "unset", "while",
];

/// The program a plain Run line starts, with its first word as typed: an absolute path, one
/// under `~/`, or a bare name. None for a line `sh` reads as more than a program and its
/// arguments (quotes, variables, globs, operators, an assignment, a builtin, a relative path),
/// which runs as it is.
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

/// The program's path, as typed and in full, and its arguments when Run line `cmd` starts with a
/// path in quotes, absolute or under `~/`, and goes on past it. None when `sh` would expand
/// something inside the quotes.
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

/// The Reprise programs Run starts for the names typed from habit, matched without case and
/// with a trailing `.exe` dropped; None is the configured terminal.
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

/// Run line `cmd` with its first word, `word`, swapped for the program [`HABITS`] has for it;
/// None when the word has none.
pub fn habit_line(cmd: &str, word: &str, terminal: &str) -> Option<String> {
    let lower = word.to_ascii_lowercase();
    let name = lower.strip_suffix(".exe").unwrap_or(&lower);
    let (_, program) = HABITS.iter().find(|(habit, _)| *habit == name)?;
    let rest = cmd.trim_start().strip_prefix(word)?;
    Some(format!("{}{rest}", program.unwrap_or(terminal)))
}

/// The desktop file `gtk-launch [options] <id> [uris]` starts, by gtk-launch's own rule.
fn gtk_launch_id(cmd: &str) -> Option<reprisefs::apps::DesktopId> {
    let argv = reprisefs::apps::exec_argv(cmd);
    let (program, args) = argv.split_first()?;
    if program.rsplit('/').next() != Some("gtk-launch") {
        return None;
    }
    let id = args.iter().find(|a| !a.starts_with('-'))?;
    reprisefs::apps::DesktopId::named(id)
}

/// Start `c` detached without a fork, recording `launch`, if any, for `mapfocus`. A `name` gives
/// its output a journal stream of its own, else it writes to the compositor's.
fn start(
    mut c: std::process::Command,
    what: &str,
    name: Option<&str>,
    launch: Option<&Launch>,
) -> std::io::Result<u32> {
    use std::os::fd::AsFd;
    let journal = name.and_then(crate::journal::stream_for);
    if let Some((_, stream)) = &journal {
        c.env("JOURNAL_STREAM", stream);
    }
    let out = journal.as_ref().map(|(fd, _)| fd.as_fd());
    started(what, name, launch, || {
        let spawn = || spawn_detached(&c, out);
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
        Ok(pid)
    })
}

/// Runs `f` with this thread at nice 0, so a child it creates starts there: a nice is per thread
/// and a child inherits its creator's.
fn at_nice_zero<T>(f: impl FnOnce() -> T) -> T {
    // SAFETY: setpriority has no memory effects; raising a nice value needs no privilege.
    if unsafe { libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, 0) } != 0 {
        log::debug!("thread nice: {}", std::io::Error::last_os_error());
    }
    f()
}

/// Whether this thread runs below nice 0, as a session wrapper can leave the compositor (CachyOS's
/// ananicy-cpp gives `bash` -4): the programs it starts then run at 0, the compositor at its own.
fn nice_below_zero() -> bool {
    // SAFETY: getpriority has no memory effects; errno is cleared first, as -1 is a valid nice.
    unsafe {
        *libc::__errno_location() = 0;
        let nice = libc::getpriority(libc::PRIO_PROCESS, 0);
        nice < 0 && *libc::__errno_location() == 0
    }
}

/// [`start`] for a `c` with a `pre_exec` of its own, which needs a fork.
fn start_forked(
    mut c: std::process::Command,
    what: &str,
    name: Option<&str>,
    launch: Option<&Launch>,
) -> std::io::Result<u32> {
    detach(&mut c);
    if let Some((fd, stream)) = name.and_then(crate::journal::stream_for) {
        c.env("JOURNAL_STREAM", stream);
        c.stdout(fd.try_clone()?);
        c.stderr(fd);
    }
    started(what, name, launch, || c.spawn().map(|child| child.id()))
}

/// Runs `spawn` without holding [`CHILDREN`] (it may wait on a dead mount), then lists its child
/// and raises `SIGCHLD`, so the loop reaps a child that exited before it was listed. Its output
/// goes under `name` in the journal.
fn started(
    what: &str,
    name: Option<&str>,
    launch: Option<&Launch>,
    spawn: impl FnOnce() -> std::io::Result<u32>,
) -> std::io::Result<u32> {
    let grant = |pid| {
        if let Some(l) = launch {
            crate::mapfocus::grant_on(pid, l.turns, l.output.clone(), l.token.clone());
        }
    };
    #[cfg(test)]
    if RECORDED
        .with_borrow_mut(|r| r.as_mut().map(|r| r.push(what.to_string())))
        .is_some()
    {
        let pid = RECORDED_PID.get();
        grant(pid);
        return Ok(pid as u32);
    }
    let pid = spawn()?;
    crate::startfail::watch(pid, launch, name);
    grant(pid as i32);
    lock(&CHILDREN).push((pid as libc::pid_t, what.to_string()));
    raise_sigchld();
    log::info!("spawned {what:?}");
    Ok(pid)
}

/// Raises `SIGCHLD` on this process, so the loop reaps every listed child that exited.
fn raise_sigchld() {
    #[cfg(test)]
    LISTED_AT_RAISE.with_borrow_mut(|r| r.push(lock(&CHILDREN).iter().map(|c| c.0).collect()));
    // SAFETY: kill with this process's own pid and a valid signal number has no memory effects.
    unsafe {
        libc::kill(libc::getpid(), libc::SIGCHLD);
    }
}

/// Spawns `c`'s program, arguments, environment changes and working directory set up as
/// [`detach`] does, with stdout and stderr on `out` or else the compositor's, and returns the
/// pid or the exec's own error. posix_spawn instead of `Command::spawn`, which forks once a
/// `pre_exec` is set: forking the compositor's address space holds the loop for milliseconds.
fn spawn_detached(
    c: &std::process::Command,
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
    let dir = c
        .get_current_dir()
        .map(|d| cstr(d.as_os_str()))
        .transpose()?;
    let ptrs = |v: &[CString]| -> Vec<*mut libc::c_char> {
        (v.iter().map(|s| s.as_ptr().cast_mut()))
            .chain(std::iter::once(std::ptr::null_mut()))
            .collect()
    };
    let (argv, envp) = (ptrs(&args), ptrs(&env));
    // SAFETY: the actions and attributes are initialised before use and destroyed once; every
    // pointer handed over points into a CString or array above that outlives the call.
    unsafe {
        let mut actions: libc::posix_spawn_file_actions_t = std::mem::zeroed();
        let mut attr: libc::posix_spawnattr_t = std::mem::zeroed();
        check(libc::posix_spawn_file_actions_init(&mut actions))?;
        check(libc::posix_spawnattr_init(&mut attr))?;
        let mut pid: libc::pid_t = 0;
        let r = (|| {
            check(libc::posix_spawn_file_actions_addopen(
                &mut actions,
                0,
                c"/dev/null".as_ptr(),
                libc::O_RDONLY,
                0,
            ))?;
            if let Some(out) = out {
                for to in [1, 2] {
                    let fd = out.as_raw_fd();
                    check(libc::posix_spawn_file_actions_adddup2(&mut actions, fd, to))?;
                }
            }
            if let Some(dir) = &dir {
                check(libc::posix_spawn_file_actions_addchdir_np(
                    &mut actions,
                    dir.as_ptr(),
                ))?;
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
            check(spawn(
                &mut pid,
                program.as_ptr(),
                &actions,
                &attr,
                argv.as_ptr(),
                envp.as_ptr(),
            ))
        })();
        libc::posix_spawn_file_actions_destroy(&mut actions);
        libc::posix_spawnattr_destroy(&mut attr);
        r.map(|()| pid as u32)
    }
}

/// Make `c` a child of its own: new session with no controlling terminal, stdin on `/dev/null`,
/// an empty signal mask (the `block_signals` mask survives exec), SIGINT at its default (an
/// ignored one survives exec, as when started with `&`), the open-file limit the compositor
/// started with and nice 0 when the compositor runs below it ([`nice_below_zero`]).
pub(crate) fn detach(c: &mut std::process::Command) {
    #[cfg(test)]
    refuse_user_manager(c);
    c.stdin(std::process::Stdio::null());
    let nofile = crate::fdlimit::original();
    let renice = nice_below_zero();
    // SAFETY: the closure runs between fork and exec; sigemptyset,
    // pthread_sigmask, signal, setrlimit, setpriority and setsid are async-signal-safe and
    // nothing allocates.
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
            // Fails only for a process group leader.
            libc::setsid();
            Ok(())
        });
    }
}

/// Whether `pid` is a child spawned here that [`reap_children`] has not reaped yet.
pub fn running(pid: u32) -> bool {
    lock(&CHILDREN)
        .iter()
        .any(|&(p, _)| p == pid as libc::pid_t)
}

/// Leave `pid`, a child spawned outside this module and not yet waited for, to `reap_children`.
pub fn adopt(pid: libc::pid_t, what: &str) {
    lock(&CHILDREN).push((pid, what.to_string()));
}

/// Leave the children the crashed image of this process started, still ours after the restart's
/// exec, to `reap_children`, and reap the ones already gone: their `SIGCHLD` went before the exec.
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

impl crate::compositor::State {
    /// Reap the ended children and tell what waits on them. Every reap on the session's loop comes
    /// here, so no helper's end is missed; the greeter's loop starts no helpers and reaps directly.
    pub fn children_ended(&mut self) {
        let ended = reap_children();
        crate::autostart::helpers_ended(self, &ended);
        self.starts_ended(&ended);
        self.file_jobs_ended();
    }
}

/// A child [`reap_children`] reaped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ended {
    pub pid: u32,
    /// It exited with status 0, as a program that quit on its own does.
    pub clean: bool,
    /// The status it exited with; None when a signal ended it or how it ended is not known.
    pub code: Option<i32>,
}

/// Reap the children we spawned, when the SIGCHLD signalfd fires, and list the ones reaped. Only
/// our own pids: Xwayland is reaped through a pidfd, so `waitpid(-1, ..)` would steal its status.
pub fn reap_children() -> Vec<Ended> {
    let mut ended = Vec::new();
    let mut children = lock(&CHILDREN);
    children.retain(|(pid, what)| {
        let mut status = 0;
        crate::startfail::before_reap(*pid);
        // SAFETY: `status` is a valid out-param; `pid` is a child we spawned.
        match unsafe { libc::waitpid(*pid, &mut status, libc::WNOHANG) } {
            0 => true,
            r if r > 0 => {
                let end = ended_with(*pid, status);
                if libc::WIFEXITED(status) && !end.clean {
                    log::warn!(
                        "child {pid} ({what:?}) exited with {}",
                        libc::WEXITSTATUS(status)
                    );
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
            // ECHILD or similar: nothing left to wait for, and how it ended is not known.
            _ => {
                ended.push(Ended {
                    pid: *pid as u32,
                    clean: false,
                    code: None,
                });
                false
            }
        }
    });
    ended
}

/// How child `pid` ended, from its `waitpid` `status`.
fn ended_with(pid: libc::pid_t, status: libc::c_int) -> Ended {
    let code = libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status));
    Ended {
        pid: pid as u32,
        clean: code == Some(0),
        code,
    }
}

/// Whether a `TERM_SIGNALS` signal waits for the loop's signalfd, left pending for it.
pub fn end_signal_pending() -> bool {
    // SAFETY: sigpending fills the zeroed set it is given; sigismember only reads it.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigpending(&mut set) == 0
            && TERM_SIGNALS
                .iter()
                .any(|&sig| libc::sigismember(&set, sig) == 1)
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

    const ALONE: Others = Others {
        on_bus: Some(false),
        elsewhere: false,
    };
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
            colors: "k=v".into(),
            interface: reprisekit::interface::Interface::Classic,
            blue_variant: reprisekit::blue::Variant::Blue,
            mode: Default::default(),
            glass_material: Default::default(),
            glass_style: Default::default(),
            opaque_max: false,
            icons: "retro-icons".into(),
            cursor: ("default".into(), 24),
            qt_platform_theme: "auto".into(),
            qt_generated: None,
            qt_inherited: false,
            text_size: 100,
            qt_font_dpi_inherited: false,
            x11_scaled: false,
            renderer: "vulkan",
            gl_renderer: String::new(),
            config: "/srv/test/config.toml".into(),
            login: vec![("XDG_SEAT", "seat0".into())],
            locale: Vec::new(),
            parent: Vec::new(),
            took_target: false,
            logind_session: None,
            reprise_login: false,
            refuses_programs: false,
            session_id: None,
            defers_user_units: false,
            proxy: Vec::new(),
            proxy_gone: Vec::new(),
            proxy_owed: false,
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
        let started = started("true", None, None, || {
            let child = std::process::Command::new("true").spawn()?;
            pid = child.id() as libc::pid_t;
            // SAFETY: siginfo_t is plain data, valid as all zeroes.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: `info` is a valid out-param; `pid` is this test's child, left unreaped.
            let r = unsafe {
                libc::waitid(
                    libc::P_PID,
                    pid as _,
                    &mut info,
                    libc::WEXITED | libc::WNOWAIT,
                )
            };
            assert_eq!(r, 0, "the child exited before the spawn returned");
            Ok(pid as u32)
        });
        assert_eq!(started.ok(), Some(pid as u32));
        let raised = LISTED_AT_RAISE.take();
        assert!(
            raised.len() == 1 && raised[0].contains(&pid),
            "listed when SIGCHLD went"
        );
        lock(&CHILDREN).retain(|c| c.0 != pid);
        let mut status = 0;
        // SAFETY: `status` is a valid out-param; `pid` is this test's child, unless a reap in
        // another test took it first.
        unsafe { libc::waitpid(pid, &mut status, 0) };
    }

    #[test]
    fn a_pending_sigint_is_seen_and_left_pending() {
        // SAFETY: SIGINT is blocked on this thread before it is raised there, then taken and
        // unblocked; the sets are initialised before use.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGINT);
            let mut old: libc::sigset_t = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut old);
            assert!(!end_signal_pending());
            libc::raise(libc::SIGINT);
            assert!(end_signal_pending());
            assert!(end_signal_pending(), "still pending");
            let zero = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            assert_eq!(
                libc::sigtimedwait(&set, std::ptr::null_mut(), &zero),
                libc::SIGINT
            );
            libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
        }
    }
    #[test]
    fn a_spawned_program_logs_under_its_entry_id_else_its_file_name() {
        let sound: reprisefs::apps::DesktopId = "reprise-sound.desktop".parse().unwrap();
        assert_eq!(
            log_name(Some(&sound.app_id()), "/usr/bin/reprise-sound"),
            "reprise-sound"
        );
        assert_eq!(
            log_name(
                Some(&AppId::from_static("org.gnome.Calculator")),
                "gnome-calculator"
            ),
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
        assert_eq!(
            app("firefox https://example.org").as_deref(),
            Some("firefox")
        );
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
        assert_eq!(
            app("/usr/bin/gtk-launch -v foot.desktop /tmp/a").as_deref(),
            Some("foot")
        );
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

    /// A session of its own publishes its variables before it starts the
    /// session target, stopping one a crashed session left and the AT-SPI
    /// registries first; a nested run leaves the parent's target alone.
    #[test]
    fn a_login_session_begins_by_publishing_then_restarting_the_session_target() {
        let cmds = begin_commands(&env(None), || false);
        assert_eq!(cmds.len(), 3);
        assert_eq!(
            &cmds[0][..2],
            &argv(&["dbus-update-activation-environment", "--systemd"])[..]
        );
        assert!(cmds[0].contains(&"WAYLAND_DISPLAY=wayland-9".to_string()));
        assert_eq!(
            cmds[1],
            argv(&[
                "systemctl",
                "--user",
                "stop",
                "reprise-session.target",
                "graphical-session.target",
                "dbus-*-org.a11y.atspi.Registry@*.service",
            ])
        );
        assert_eq!(
            cmds[2],
            argv(&[
                "systemctl",
                "--user",
                "--no-block",
                "start",
                "reprise-session.target"
            ])
        );
        let nested = SessionEnv {
            parent: vec![("WAYLAND_DISPLAY", "wayland-0".into())],
            ..env(None)
        };
        assert_eq!(
            begin_commands(&nested, || panic!("a nested run reads no logind")),
            vec![export_argv(&nested)]
        );
    }

    #[test]
    fn a_session_beside_another_desktop_leaves_graphical_session_target_running() {
        let cmds = begin_commands(&env(None), || true);
        assert_eq!(cmds[0], export_argv(&env(None)));
        assert_eq!(
            cmds[1..],
            [
                argv(&["systemctl", "--user", "stop", "reprise-session.target"]),
                argv(&[
                    "systemctl",
                    "--user",
                    "--no-block",
                    "start",
                    "reprise-session.target"
                ]),
            ]
        );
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
        assert!(
            beside(None, &["1", "8"]),
            "a compositor that set its text login's type"
        );
        assert!(!beside(None, &["1"]), "its own session");
        assert!(!beside(None, &["1", "4", "5"]), "ssh and text logins");
        assert!(!beside(None, &["1", "6"]), "a session running Reprise");
        assert!(
            !beside(None, &["1", "7"]),
            "a Reprise session whose compositor is gone"
        );
        assert!(!beside(Some("2"), &["1", "2"]), "the session given way to");
        assert!(
            !beside(None, &["1", "9"]),
            "a session logind has no record of"
        );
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
        assert_eq!(
            own, None,
            "a Plasma session's id inherited from the user manager"
        );
        assert!(
            other_desktop(own, None, &["2"], record, |_| HashSet::new()),
            "so Plasma still counts as another desktop"
        );
    }

    /// The session's locale reaches the user manager whole: what it sets is published, the
    /// locale variables it lacks go out empty, so the manager's own `LC_TIME` does not linger.
    #[test]
    fn a_session_with_a_locale_publishes_it_and_empties_the_rest() {
        let de = SessionEnv {
            locale: vec![
                ("LANG", "de_DE.UTF-8".into()),
                ("LC_TIME", "C.UTF-8".into()),
            ],
            ..env(None)
        };
        let export = &begin_commands(&de, || false)[0];
        for set in [
            "LANG=de_DE.UTF-8",
            "LC_TIME=C.UTF-8",
            "LC_NUMERIC=",
            "LANGUAGE=",
        ] {
            assert!(export.contains(&set.to_string()), "{set}");
        }
        assert!(!export.contains(&"LANG=".to_string()));
        assert!(
            !export_argv(&env(None)).iter().any(|a| a == "LC_NUMERIC="),
            "a session without LANG leaves the manager's locale"
        );
        let mut c = std::process::Command::new("true");
        with_session_env(&mut c, &de, None);
        assert_eq!(
            env_of(&c, "LC_NUMERIC"),
            None,
            "nothing set empty for a child"
        );
        assert!(
            !end_commands(&de, true, &Beside::Nothing)[0].contains(&"LANG".to_string()),
            "the user manager keeps a locale after the session"
        );

        let get = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                vars.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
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
        assert_eq!(
            with_user_bin(path("/usr/bin"), bin, false),
            None,
            "no folder"
        );
        assert_eq!(
            with_user_bin(path("/usr/bin"), std::path::Path::new(".local/bin"), true),
            None,
            "a relative HOME adds nothing"
        );
    }

    /// A session of its own unsets every variable it can publish, set or
    /// not, then stops the session target, the AT-SPI registries, the portal
    /// backend, the frontend and its app scopes.
    #[test]
    fn a_login_session_ends_by_unsetting_and_stopping_the_target_portals_and_app_scopes() {
        let every = [
            "WAYLAND_DISPLAY",
            "XDG_CURRENT_DESKTOP",
            "XDG_SESSION_TYPE",
            reprisekit::theme::COLORS_ENV,
            reprisekit::interface::ENV,
            reprisekit::blue::ENV,
            reprisekit::interface::MODE_ENV,
            reprisekit::glass::MATERIAL_ENV,
            reprisekit::glass::STYLE_ENV,
            reprisekit::glass::OPAQUE_MAX_ENV,
            reprisekit::icontheme::ENV,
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
        let mut unset = argv(&["systemctl", "--user", "unset-environment"]);
        unset.extend(every.iter().map(|s| s.to_string()));
        assert_eq!(
            end_commands(&env(None), true, &Beside::Nothing),
            vec![
                unset,
                argv(&[
                    "systemctl",
                    "--user",
                    "--no-block",
                    "stop",
                    "reprise-session.target",
                    "dbus-*-org.a11y.atspi.Registry@*.service",
                    "reprise-portal.service",
                    "xdg-desktop-portal.service",
                    "app-reprise-*.scope",
                ]),
            ]
        );
        // Whatever a session published is among them.
        for (k, _) in env(Some(":1")).pairs() {
            assert!(every.contains(&k), "{k} is unset at the end");
        }
    }

    const SESSION_3: &str = "0::/user.slice/user-1000.slice/session-3.scope\n";

    /// `session_record` answering `record` for session 3.
    fn session_3_record(record: &'static str) -> impl Fn(&str) -> String {
        move |id| {
            assert_eq!(id, "3", "the session of the compositor's cgroup");
            record.to_string()
        }
    }

    /// A reprise-login session ends with its own processes after the
    /// portals stop; a nested run leaves its session alone.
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
        let nested = SessionEnv {
            parent: vec![("WAYLAND_DISPLAY", "wayland-0".into())],
            ..e
        };
        assert!(
            !end_commands(&nested, true, &Beside::Nothing)
                .iter()
                .any(|c| c[0] == "loginctl"),
            "a nested run leaves its session's processes alone"
        );
        assert_eq!(leftovers_session(&nested, true), None);
        assert!(
            !end_commands(&env(None), true, &Beside::Nothing)
                .iter()
                .any(|c| c[0] == "loginctl"),
            "no session, nothing terminated"
        );
    }

    #[test]
    fn a_display_managers_session_has_its_leftovers_ended_at_log_off() {
        let sddm = "UID=1000\nTYPE=wayland\nCLASS=user\nSEAT=seat0\nTTY=tty1\nSERVICE=sddm\n";
        let e = SessionEnv {
            logind_session: own_session(SESSION_3, 1000, session_3_record(sddm)),
            ..env(None)
        };
        assert_eq!(leftovers_session(&e, true), Some("3"));
        let remote = "UID=1000\nTYPE=wayland\nREMOTE=1\nSERVICE=reprise-login-remote\n";
        let own = own_session(SESSION_3, 1000, session_3_record(remote));
        assert_eq!(own.as_deref(), Some("3"), "reprise-login's remote session");
        let app = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/x.scope\n";
        assert_eq!(
            own_session(app, 1000, |_| unreachable!()),
            None,
            "no session"
        );
    }

    /// A shell profile exporting `XDG_SESSION_TYPE=wayland` leaves logind's record of a text
    /// login typed "tty" under the "login" service, even once the compositor sets its type. An
    /// ssh login, another user's session and a record without a service or user are not ours.
    #[test]
    fn a_session_no_display_manager_opened_for_this_user_keeps_its_processes_at_log_off() {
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

    /// Another display manager's helper sits in the session's scope and must see the
    /// compositor exit, so the end signals what is left there instead of terminating it.
    #[test]
    fn another_display_managers_session_ends_its_leftovers_and_is_not_terminated() {
        let sddm = SessionEnv {
            logind_session: Some("3".into()),
            ..env(None)
        };
        assert!(
            !end_commands(&sddm, true, &Beside::Nothing)
                .iter()
                .any(|c| c[0] == "loginctl"),
            "the session is not terminated"
        );
        assert_eq!(leftovers_session(&sddm, true), Some("3"));
        assert_eq!(leftovers_session(&sddm, false), None, "end_processes off");
        let login = SessionEnv {
            reprise_login: true,
            ..sddm
        };
        assert_eq!(leftovers_session(&login, true), None, "reprise-login");
        assert_eq!(leftovers_session(&env(None), true), None, "a TTY start");
    }

    #[test]
    fn leftovers_are_the_scopes_processes_but_the_compositor_and_its_ancestors() {
        // sddm 5 > sddm-helper 10 > reprise 20 > child 30; 40 was reparented to init. 0 is a
        // process outside the pid namespace.
        let parent = |pid| match pid {
            10 => Some(5),
            20 => Some(10),
            30 => Some(20),
            5 | 40 => Some(1),
            _ => None,
        };
        assert_eq!(leftovers([0, 1, 10, 20, 30, 40], 20, parent), vec![30, 40]);
        assert_eq!(
            parent_of(std::process::id()),
            Some(std::os::unix::process::parent_id())
        );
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

    /// The signal that ended `child` within `within`; None while it runs.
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
        assert!(!within_cgroup(
            "/u.slice/session-3.scope2",
            "/u.slice/session-3.scope"
        ));
    }

    #[test]
    fn the_sweep_reads_every_cgroup_below_the_session_scope() {
        let path = "/user.slice/user-1000.slice/session-3.scope/payload";
        assert_eq!(
            session_scope(path),
            Some("/user.slice/user-1000.slice/session-3.scope")
        );
        let app = "/user.slice/user-1000.slice/user@1000.service/app.slice/x.scope";
        assert_eq!(session_scope(app), None);
        let root = std::env::temp_dir().join(format!("reprise-cgroup-tree-{}", std::process::id()));
        for (dir, procs) in [
            ("", "10\n"),
            ("payload", "20\n"),
            ("sibling", "30\n31\n"),
            ("sibling/deeper", "40\n"),
        ] {
            let at = root.join(dir);
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(at.join("cgroup.procs"), procs).unwrap();
        }
        let mut pids = cgroup_tree_procs(&root);
        let _ = std::fs::remove_dir_all(&root);
        pids.sort_unstable();
        assert_eq!(pids, [10, 20, 30, 31, 40]);
    }

    /// `end_processes = false` leaves the login session and the app scopes
    /// running; the portals still stop.
    #[test]
    fn without_end_processes_the_app_scopes_and_session_outlive_the_end() {
        let e = SessionEnv {
            logind_session: Some("3".into()),
            ..env(None)
        };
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
                "dbus-*-org.a11y.atspi.Registry@*.service",
                "reprise-portal.service",
                "xdg-desktop-portal.service",
            ]))
        );
        assert_eq!(stale_scopes_command(&e, false, ALONE, false), None);
    }

    /// Scopes a crashed session left are stopped before the next one starts
    /// any; a nested run leaves its parent's alone.
    #[test]
    fn a_session_starts_by_stopping_app_scopes_left_by_the_last() {
        assert_eq!(
            stale_scopes_command(&env(None), true, ALONE, false),
            Some(argv(&[
                "systemctl",
                "--user",
                "--no-block",
                "stop",
                "app-reprise-*.scope",
            ]))
        );
        let nested = SessionEnv {
            parent: vec![("WAYLAND_DISPLAY", "wayland-0".into())],
            ..env(None)
        };
        assert_eq!(stale_scopes_command(&nested, true, ALONE, false), None);
        assert!(
            !end_commands(&nested, true, &Beside::Nothing)
                .concat()
                .contains(&"app-reprise-*.scope".to_string())
        );
    }

    /// A Reprise started from a text login while another Reprise session of the user runs
    /// leaves the user manager's variables and units to that session.
    #[test]
    fn a_text_login_beside_another_reprise_session_publishes_and_restarts_nothing() {
        let e = SessionEnv {
            defers_user_units: true,
            ..env(None)
        };
        assert_eq!(
            begin_commands(&e, || panic!("a deferring session reads no logind")),
            Vec::<Vec<String>>::new()
        );
    }

    #[test]
    fn a_text_login_stops_publishing_once_a_login_managers_reprise_session_runs() {
        user_manager_calls();
        let publishes = |e: &SessionEnv, taken_over: bool| {
            publish(e, export_argv(e), |to| {
                taken_over && to == GivesWay::LoginManager
            });
            user_manager_calls() == [export_argv(e)]
        };
        let tty = env(None);
        assert!(publishes(&tty, false), "alone, a text login publishes");
        assert!(
            !publishes(&tty, true),
            "taken over, it leaves the variables"
        );
        let dm = SessionEnv {
            logind_session: Some("7".into()),
            ..env(None)
        };
        assert!(
            publishes(&dm, true),
            "a login manager's session publishes beside an older one"
        );
        publish(&dm, export_argv(&dm), |to| {
            to == GivesWay::NewerLoginManager
        });
        assert!(
            user_manager_calls().is_empty(),
            "a newer login manager's session owns the variables"
        );
        let parent = vec![("WAYLAND_DISPLAY", "wayland-0".into())];
        let nested_tty = SessionEnv {
            parent: parent.clone(),
            ..tty
        };
        assert!(
            publishes(&nested_tty, false),
            "alone, a nested run publishes"
        );
        assert!(
            !publishes(&nested_tty, true),
            "nested in a text login, it gives way as that text login would"
        );
        let nested_dm = SessionEnv { parent, ..dm };
        assert!(
            publishes(&nested_dm, true),
            "nested in a login manager's session, it publishes as that session would"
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
            (
                "/usr/bin/dbus-update-activation-environment",
                &["--systemd"],
            ),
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

    /// Run in a child: the refusal it lists would fail every harness dropped after it.
    #[test]
    fn a_test_build_refuses_to_start_a_user_manager_command_and_lists_it() {
        if !crate::harness::in_child(
            "spawn::tests::a_test_build_refuses_to_start_a_user_manager_command_and_lists_it",
        ) {
            return;
        }
        let mut c = std::process::Command::new("systemctl");
        c.args(["--user", "show-environment"]);
        let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            start(c, "systemctl", None, None)
        }));
        assert!(started.is_err(), "the guard panics");
        assert_eq!(refused_user_manager().len(), 1, "and lists the command");
    }

    #[test]
    fn a_test_build_holds_the_session_end_commands() {
        user_manager_calls();
        let e = env(Some(":1"));
        unpublish_x11(&e);
        run_to_end(&argv(&["systemctl", "--user", "daemon-reload"]));
        end_session_env(&e, false);
        let mut expected = vec![
            unset_x11_argv(),
            argv(&["systemctl", "--user", "daemon-reload"]),
        ];
        expected.extend(end_commands(&e, false, &beside_at_end(&e)));
        assert_eq!(user_manager_calls(), expected);
    }

    /// The user's other Reprise session keeps the variables, the session target, the portals
    /// and its own app scopes.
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
                argv(&[
                    "systemctl",
                    "--user",
                    "--no-block",
                    "stop",
                    "app-reprise-*-s7x*.scope"
                ]),
                argv(&["loginctl", "terminate-session", "7"]),
            ]
        );
        let tty = SessionEnv {
            session_id: Some("9".into()),
            defers_user_units: true,
            ..env(None)
        };
        assert_eq!(
            end_commands(&tty, true, &Beside::Reprise),
            vec![argv(&[
                "systemctl",
                "--user",
                "--no-block",
                "stop",
                "app-reprise-*-s9x*.scope"
            ])]
        );
        assert_eq!(
            end_commands(&tty, false, &Beside::Reprise),
            Vec::<Vec<String>>::new()
        );
    }

    fn owned_vars(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// A variable still holding the session's value gets the one it replaced back, or goes when
    /// none was; one the other desktop set since stays. The target and the backend stop; the
    /// registries stay, and the frontend too unless it runs with this session's display.
    #[test]
    fn a_session_ending_beside_another_desktop_hands_back_its_variables_and_leaves_its_units() {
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
        let set = argv(&[
            "systemctl",
            "--user",
            "set-environment",
            "WAYLAND_DISPLAY=wayland-0",
            "XDG_CURRENT_DESKTOP=KDE",
        ]);
        let unset = argv(&["systemctl", "--user", "unset-environment", version]);
        let stop = ["systemctl", "--user", "--no-block", "stop"];
        let session_units = ["reprise-session.target", "reprise-portal.service"];
        let scopes = "app-reprise-*.scope";
        assert_eq!(
            end_commands(&e, true, &desktop(false)),
            vec![
                set.clone(),
                unset.clone(),
                argv(&[&stop[..], &session_units, &[scopes]].concat()),
            ]
        );
        assert_eq!(
            end_commands(&e, true, &desktop(true)),
            vec![
                set,
                unset,
                argv(
                    &[
                        &stop[..],
                        &session_units,
                        &["xdg-desktop-portal.service", scopes]
                    ]
                    .concat()
                ),
            ]
        );
        let nested = SessionEnv {
            parent: vec![("WAYLAND_DISPLAY", "wayland-0".into())],
            ..env(None)
        };
        assert_eq!(
            end_commands(&nested, true, &desktop(true)),
            end_commands(&nested, true, &Beside::Nothing),
            "a parent's variables and target go back to it as when alone"
        );
    }

    /// The values of a crashed or running Reprise session are not the other desktop's.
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
        let reprise = [
            desktop,
            owned_vars(&[(reprisefs::sysinfo::VERSION_ENV, "1")]),
        ]
        .concat();
        assert_eq!(replaced(&reprise), None);
    }

    /// The end's stop beside another desktop, with the frontend the other desktop's and no app
    /// scopes.
    fn stop_beside() -> Vec<String> {
        argv(&[
            "systemctl",
            "--user",
            "--no-block",
            "stop",
            "reprise-session.target",
            "reprise-portal.service",
        ])
    }

    /// The manager's variables as `env` publishes them.
    fn as_published(env: &SessionEnv) -> Vec<(String, String)> {
        (export_argv(env).iter().skip(2))
            .filter_map(|a| a.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// With no values read at the start (Reprise started first), the end can't tell the seat's
    /// shared variables from the other desktop's, so it unsets only those naming the session.
    #[test]
    fn a_session_ending_beside_a_desktop_that_started_later_unsets_only_what_names_it() {
        let e = env(Some(":1"));
        let mut manager = as_published(&e);
        manager.push(("XDG_SESSION_DESKTOP".into(), "KDE".into()));
        let beside = Beside::Desktop(DesktopBeside {
            manager: Some(manager),
            replaced: None,
            frontend_ours: false,
        });
        let mut unset = argv(&["systemctl", "--user", "unset-environment"]);
        unset.extend(
            [
                "WAYLAND_DISPLAY",
                "XDG_CURRENT_DESKTOP",
                reprisekit::theme::COLORS_ENV,
                reprisekit::interface::ENV,
                reprisekit::blue::ENV,
                reprisekit::interface::MODE_ENV,
                reprisekit::glass::MATERIAL_ENV,
                reprisekit::glass::STYLE_ENV,
                reprisekit::glass::OPAQUE_MAX_ENV,
                reprisekit::icontheme::ENV,
                reprisefs::sysinfo::RENDERER_ENV,
                reprisefs::sysinfo::GL_RENDERER_ENV,
                reprisefs::sysinfo::VERSION_ENV,
                reprisefs::sysinfo::EXE_ENV,
                reprisefs::configfile::ENV,
                "DISPLAY",
                "XAUTHORITY",
            ]
            .map(String::from),
        );
        assert_eq!(end_commands(&e, false, &beside), vec![unset, stop_beside()]);
    }

    /// With neither the manager's answer nor values from the start, only Reprise's own variables
    /// are unset: the others may be the other desktop's by now.
    #[test]
    fn a_session_ending_beside_a_silent_manager_with_nothing_saved_unsets_only_its_own() {
        let e = env(None);
        let beside = Beside::Desktop(DesktopBeside {
            manager: None,
            replaced: None,
            frontend_ours: false,
        });
        let mut unset = argv(&["systemctl", "--user", "unset-environment"]);
        unset.extend(
            (owned_names(&e).into_iter())
                .filter(|k| k.starts_with("REPRISE_"))
                .map(String::from),
        );
        assert_eq!(end_commands(&e, false, &beside), vec![unset, stop_beside()]);
    }

    /// A manager that did not answer at the end gets every value read at the start back, and the
    /// rest of the session's variables unset.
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
        let cmds = end_commands(&e, false, &beside);
        assert_eq!(
            cmds[0],
            argv(&[
                "systemctl",
                "--user",
                "set-environment",
                "WAYLAND_DISPLAY=wayland-0",
                "XDG_CURRENT_DESKTOP=KDE",
                "XCURSOR_SIZE=32",
            ])
        );
        let mut unset = argv(&["systemctl", "--user", "unset-environment"]);
        unset.extend(
            owned_names(&e)
                .into_iter()
                .filter(|k| !["WAYLAND_DISPLAY", "XDG_CURRENT_DESKTOP", "XCURSOR_SIZE"].contains(k))
                .map(String::from),
        );
        assert_eq!(cmds[1..], [unset, stop_beside()]);
    }

    /// Xwayland's give-up took `DISPLAY` and `XAUTHORITY` out; the other desktop's come back.
    #[test]
    fn a_session_whose_xwayland_gave_up_hands_back_the_other_desktops_display() {
        let e = env(None);
        let beside = Beside::Desktop(DesktopBeside {
            manager: Some(as_published(&e)),
            replaced: Some(owned_vars(&[
                ("DISPLAY", ":2"),
                ("XAUTHORITY", "/run/user/1000/xauth_k"),
            ])),
            frontend_ours: false,
        });
        assert_eq!(
            end_commands(&e, false, &beside)[0],
            argv(&[
                "systemctl",
                "--user",
                "set-environment",
                "DISPLAY=:2",
                "XAUTHORITY=/run/user/1000/xauth_k",
            ])
        );
    }

    const RUNTIME: &str = "/run/user/1000";
    const ONLINE: [&str; 3] = ["2", "3", "5"];
    /// A terminal another desktop's menu started, in session 2.
    const KONSOLE: &str = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-org.kde.konsole-1234.scope\n";

    fn in_session(id: &str) -> String {
        format!("0::/user.slice/user-1000.slice/session-{id}.scope\n")
    }

    /// The app scope of a program launched from Reprise session `id`.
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

    /// A compositor of uid 1000 in `cgroup`, started at `ticks`, serving `wayland-<pid>`.
    fn compositor(pid: u32, cgroup: &str, ticks: u64) -> Proc {
        Proc {
            pid,
            comm: "reprise\n".into(),
            uid: 1000,
            cgroup: cgroup.into(),
            stat: stat(pid, "S", ticks),
            open: vec![
                Open {
                    path: "/dev/dri/card0".into(),
                    id: None,
                },
                display_lock(pid, lock_id(pid)),
            ],
        }
    }

    /// The identity of the runtime directory's `wayland-<n>.lock`.
    fn lock_id(n: u32) -> FileId {
        (40, n.into())
    }

    /// An open `wayland-<n>.lock` in the runtime directory's path, whose file is `id`.
    fn display_lock(n: u32, id: FileId) -> Open {
        Open {
            path: format!("{RUNTIME}/wayland-{n}.lock").into(),
            id: Some(id),
        }
    }

    /// The compositor `p` describes, asking; outside a session it launches into session 2's
    /// scopes, whose `XDG_SESSION_ID` it inherited.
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

    /// Whether `a` sees `others` as another Reprise run.
    fn sees(a: &Proc, others: &[Proc]) -> bool {
        runs_elsewhere(&own_of(a), &ONLINE, others, |_| true)
    }

    /// Whether `a` gives way to `b` while both run: a login manager's session never does.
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
        assert!(
            !runs(compositor(2, &in_session("8"), 10)),
            "its own session"
        );
        assert!(
            !runs(compositor(2, &in_session("5"), 10)),
            "a session that is closing"
        );
        let portal = Proc {
            comm: "reprise-portal\n".into(),
            ..compositor(2, &in_session("3"), 10)
        };
        assert!(!runs(portal), "another program");
        let zombie = Proc {
            stat: stat(2, "Z", 10),
            ..compositor(2, &in_session("3"), 10)
        };
        assert!(!runs(zombie), "a compositor that exited");
    }

    #[test]
    fn a_compositor_outside_every_session_counts_only_when_it_serves_a_display_of_the_user() {
        let own = own_of(&compositor(1, &in_session("3"), 10));
        let runs = |p: Proc| runs_elsewhere(&own, &ONLINE, &[p], |_| true);
        let unscoped = || compositor(2, KONSOLE, 10);
        assert!(runs(unscoped()));
        assert!(
            runs(compositor(2, &launched_from("5"), 10)),
            "launched from another session"
        );
        assert!(
            !runs(compositor(2, &launched_from("3"), 10)),
            "launched from this session, whose end stops it"
        );
        let greeter = Proc {
            uid: 967,
            open: vec![Open {
                path: "/run/user/967/wayland-2.lock".into(),
                id: Some((40, 9672)),
            }],
            ..unscoped()
        };
        assert!(!runs(greeter), "the login screen's compositor");
        let fork = Proc {
            stat: stat(2, "S", 10).replacen(" 9999 ", " 1 ", 1),
            ..compositor(2, KONSOLE, 10)
        };
        let own_unscoped = Own {
            session: None,
            ..own.clone()
        };
        assert_eq!(parent_in_stat(&fork.stat), Some(1));
        assert!(
            !runs_elsewhere(&own_unscoped, &ONLINE, &[fork], |_| true),
            "a fork of this compositor before its exec"
        );
        for open in [
            Vec::new(),
            vec![display_lock(2, (41, 2))],
            vec![Open {
                path: format!("{RUNTIME}/wayland-2.lock").into(),
                id: None,
            }],
        ] {
            let test = Proc {
                open: open.clone(),
                ..unscoped()
            };
            assert!(!runs(test), "no display lock of the user: {open:?}");
        }
        let other_name = Proc {
            open: vec![display_lock(9, lock_id(2))],
            ..unscoped()
        };
        assert!(runs(other_name), "the lock is told by its identity");
        let zombie = Proc {
            stat: stat(2, "Z", 10),
            ..unscoped()
        };
        assert!(!runs(zombie), "a compositor that exited");
        let renamed = Proc {
            comm: "reprise-test\n".into(),
            ..unscoped()
        };
        assert!(!runs(renamed), "another program");
        let unparsed = Proc {
            stat: "2 (reprise) S".into(),
            ..unscoped()
        };
        assert!(!runs(unparsed), "a start time that does not parse");
        assert!(
            !runs_elsewhere(&own_of(&unscoped()), &ONLINE, &[unscoped()], |_| true),
            "itself"
        );
        let no_locks = Own {
            locks: Vec::new(),
            ..own.clone()
        };
        assert!(!runs_elsewhere(&no_locks, &ONLINE, &[unscoped()], |_| {
            true
        }));
    }

    #[test]
    fn the_display_locks_are_the_wayland_n_lock_files_of_the_runtime_directory() {
        use std::os::unix::fs::MetadataExt;
        let dir = crate::harness::scratch().join("display-locks");
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "wayland-1.lock",
            "wayland-1",
            "wayland-x.lock",
            "settings.lock",
        ] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let m = std::fs::metadata(dir.join("wayland-1.lock")).unwrap();
        assert_eq!(display_locks(&dir), [(m.dev(), m.ino())]);
    }

    /// A `/proc` under the harness scratch whose entry for this process shows it as `reprise`
    /// in user-manager unit `unit`, holding `lock` open as fd 3.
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
            // SAFETY: getuid cannot fail and touches no memory.
            uid: unsafe { libc::getuid() },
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
        assert!(
            !found(&fake_proc("walk-copy", unit, &copy)),
            "a private copy of the lock's path"
        );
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
        assert_eq!(
            start_of(7, &listing),
            Some(Started {
                ticks: 4242,
                pid: 7
            })
        );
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

    /// A run of `kind`: outside every session from another desktop's terminal, nested in it;
    /// in text login 5; or in session 3, which sddm opened.
    fn run_of_kind(kind: Kind, pid: u32, ticks: u64) -> (Proc, SessionEnv) {
        let (cgroup, env) = match kind {
            Kind::Unscoped => (
                KONSOLE.to_string(),
                SessionEnv {
                    parent: vec![("WAYLAND_DISPLAY", "wayland-0".into())],
                    session_id: Some("2".into()),
                    ..env(None)
                },
            ),
            Kind::TextLogin => (
                in_session("5"),
                SessionEnv {
                    session_id: Some("5".into()),
                    ..env(None)
                },
            ),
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

    /// The end of the run `env` describes, with another Reprise run beside it or none.
    fn end_of(env: &SessionEnv, beside_reprise: bool) -> Vec<String> {
        let beside = if beside_reprise {
            Beside::Reprise
        } else {
            Beside::Nothing
        };
        end_commands(env, true, &beside).concat()
    }

    #[test]
    fn a_run_outside_every_session_shares_the_user_manager_with_each_kind_of_run() {
        // The other kind, whether the unscoped run starts first; then who publishes at its
        // start, and who owns the user manager while both run.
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
            let published = match (
                defers(&u, &u_env, unscoped_first),
                defers(&o, &o_env, !unscoped_first),
            ) {
                (false, false) => "both",
                (false, true) => "unscoped",
                (true, false) => "other",
                (true, true) => "neither",
            };
            assert_eq!(
                published, publishes,
                "{kind:?} unscoped first: {unscoped_first}"
            );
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
                let undone = if last_env.parent.is_empty() {
                    SESSION_TARGET
                } else {
                    "set-environment"
                };
                assert!(end.iter().any(|a| a == undone), "{case}: {end:?}");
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
        assert!(started_before(at, None), "so does an unknown own start");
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
        let nested = vec![("WAYLAND_DISPLAY", "wayland-0".to_string())];
        for record in LOGIN_MANAGERS.into_iter().chain(OTHER_SESSIONS) {
            for parent in [Vec::new(), nested.clone()] {
                let theirs = SessionEnv {
                    logind_session: own_session(SESSION_3, 1000, |_| record.into()),
                    parent,
                    ..env(None)
                };
                let takes_over = !theirs.is_text_login();
                for ticks in [100, 300] {
                    let run = Run::Session {
                        id: "3",
                        started: Some(Started { ticks, pid: 3 }),
                    };
                    let older = ticks < 200;
                    let record_of = |_: &str| record.to_string();
                    assert_eq!(
                        gives_way_to(GivesWay::LoginManager, &run, record_of, own),
                        takes_over,
                        "{record:?} nested: {}",
                        !theirs.parent.is_empty()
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
        }
        let unscoped = Run::Unscoped(Started { ticks: 100, pid: 3 });
        let no_record = |_: &str| unreachable!("an unscoped run has no session record");
        assert!(!gives_way_to(
            GivesWay::LoginManager,
            &unscoped,
            no_record,
            own
        ));
        assert!(gives_way_to(
            GivesWay::LoginManagerOrOlder,
            &unscoped,
            no_record,
            own
        ));
        assert!(!gives_way_to(
            GivesWay::NewerLoginManager,
            &unscoped,
            no_record,
            own
        ));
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
        let tty = SessionEnv {
            login: vec![("XDG_SEAT", "seat0".into())],
            ..SessionEnv::default()
        };
        assert_eq!(
            unset_unpublished(&tty),
            Some(argv(&[
                "systemctl",
                "--user",
                "unset-environment",
                "QT_FONT_DPI",
                "DISPLAY",
                "XAUTHORITY",
                "XDG_SESSION_DESKTOP",
                "XDG_SESSION_CLASS",
                "XDG_SEAT_PATH"
            ]))
        );
        let every = SessionEnv {
            x11: Some(X11Env::default()),
            login: FORWARDED.map(|k| (k, String::new())).to_vec(),
            text_size: 200,
            ..SessionEnv::default()
        };
        assert_eq!(unset_unpublished(&every), None);
    }

    #[test]
    fn republishing_unsets_another_desktops_display_and_sets_this_sessions_variables() {
        let env = SessionEnv {
            wayland_display: "wayland-1".into(),
            desktop: "Reprise".into(),
            ..SessionEnv::default()
        };
        let cmds = republish_commands(&env);
        assert_eq!(cmds.len(), 2, "{cmds:?}");
        assert!(cmds[0].iter().any(|a| a == "DISPLAY"), "{:?}", cmds[0]);
        assert_eq!(cmds[1], export_argv(&env));
        assert_eq!(
            cmds[1][..2],
            argv(&["dbus-update-activation-environment", "--systemd"])[..]
        );
        for set in ["WAYLAND_DISPLAY=wayland-1", "XDG_CURRENT_DESKTOP=Reprise"] {
            assert!(cmds[1].iter().any(|a| a == set), "{set}: {:?}", cmds[1]);
        }
    }

    #[test]
    fn a_compositor_that_exited_unreaped_runs_no_session() {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        for _ in 0..500 {
            if exited(pid) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(exited(pid), "an unreaped child");
        child.wait().unwrap();
        assert!(!exited(std::process::id()));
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
        assert!(stale_scopes_command(&env(None), true, ALONE, false).is_some());
    }

    #[test]
    fn a_deferring_session_leaves_the_scopes_running() {
        let e = SessionEnv {
            defers_user_units: true,
            ..env(None)
        };
        assert_eq!(stale_scopes_command(&e, true, ALONE, false), None);
    }

    #[test]
    fn a_restart_after_a_crash_leaves_the_scopes_running() {
        assert_eq!(stale_scopes_command(&env(None), true, ALONE, true), None);
    }

    /// Sockets that accept, by owner, and the X displays the user's logind sessions record.
    #[derive(Default)]
    struct FakeDisplays {
        user: Vec<&'static str>,
        root: Vec<&'static str>,
        other: Vec<&'static str>,
        x_sessions: Vec<u32>,
    }

    impl Displays for FakeDisplays {
        fn listener(&self, path: &std::path::Path) -> Listener {
            let has = |l: &[&str]| l.iter().any(|l| path == std::path::Path::new(l));
            match () {
                _ if has(&self.user) => Listener::User,
                _ if has(&self.root) => Listener::Root,
                _ if has(&self.other) => Listener::Other,
                _ => Listener::Gone,
            }
        }
        fn x_session(&self, n: u32) -> bool {
            self.x_sessions.contains(&n)
        }
    }

    fn users(sockets: &[&'static str]) -> FakeDisplays {
        FakeDisplays {
            user: sockets.to_vec(),
            ..FakeDisplays::default()
        }
    }

    /// `set` and an `XDG_RUNTIME_DIR` of /run/user/1000.
    fn vars(set: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k: &str| {
            (k == "XDG_RUNTIME_DIR")
                .then(|| "/run/user/1000".to_string())
                .or_else(|| {
                    set.iter()
                        .find(|(n, _)| *n == k)
                        .map(|(_, v)| v.to_string())
                })
        }
    }

    /// A nested run puts the parent session's values back, unsets what the
    /// parent did not have, and leaves the parent's frontend running.
    #[test]
    fn a_nested_session_ends_by_restoring_its_parent() {
        let parent = parent_session(
            vars(&[
                ("WAYLAND_DISPLAY", "wayland-0"),
                ("XDG_CURRENT_DESKTOP", "KDE"),
            ]),
            "wayland-1",
            &users(&["/run/user/1000/wayland-0"]),
        );
        assert_eq!(
            parent,
            vec![
                ("WAYLAND_DISPLAY", "wayland-0".to_string()),
                ("XDG_CURRENT_DESKTOP", "KDE".to_string()),
            ]
        );
        let e = SessionEnv {
            parent,
            ..env(None)
        };
        let cmds = end_commands(&e, true, &Beside::Nothing);
        assert_eq!(
            cmds[0],
            argv(&[
                "systemctl",
                "--user",
                "set-environment",
                "WAYLAND_DISPLAY=wayland-0",
                "XDG_CURRENT_DESKTOP=KDE",
            ])
        );
        assert_eq!(
            &cmds[1][..3],
            &argv(&["systemctl", "--user", "unset-environment"])[..]
        );
        assert!(!cmds[1].contains(&"WAYLAND_DISPLAY".to_string()));
        assert!(cmds[1].contains(&"XDG_SESSION_TYPE".to_string()));
        assert_eq!(
            cmds[2],
            argv(&[
                "systemctl",
                "--user",
                "--no-block",
                "stop",
                "reprise-portal.service"
            ])
        );
    }

    #[test]
    fn a_session_is_nested_only_in_another_live_display_of_the_user() {
        let nested = |set, d: FakeDisplays| !parent_session(vars(set), "wayland-1", &d).is_empty();
        let x0 = "/tmp/.X11-unix/X0";
        assert!(!nested(&[], users(&[])), "no display set");
        assert!(
            !nested(&[("DISPLAY", ":0")], users(&[])),
            "a profile's DISPLAY with no X server on it"
        );
        assert!(nested(&[("DISPLAY", ":0")], users(&[x0])));
        assert!(nested(&[("DISPLAY", "unix:0.0")], users(&[x0])));
        assert!(
            nested(&[("DISPLAY", "localhost:10.0")], users(&[])),
            "a remote X display can't be told, so it counts"
        );
        assert!(!nested(&[("DISPLAY", "nonsense")], users(&[])));
        assert!(
            !nested(&[("WAYLAND_DISPLAY", "wayland-0")], users(&[])),
            "a profile's WAYLAND_DISPLAY of a gone compositor"
        );
        assert!(nested(
            &[("WAYLAND_DISPLAY", "wayland-0")],
            users(&["/run/user/1000/wayland-0"])
        ));
        let own = users(&["/run/user/1000/wayland-1"]);
        assert!(
            !nested(&[("WAYLAND_DISPLAY", "wayland-1")], own),
            "this compositor's own socket"
        );
        let own = users(&["/run/user/1000/wayland-1"]);
        assert!(!nested(
            &[("WAYLAND_DISPLAY", "/run/user/1000/wayland-1")],
            own
        ));
        assert!(
            nested(
                &[("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0")],
                users(&[x0])
            ),
            "either display being live is enough"
        );
        assert!(display_live(
            "WAYLAND_DISPLAY",
            "wayland-0",
            None,
            "wayland-1",
            &users(&[])
        ));
    }

    /// A display manager's X server runs as root: it is the user's session only when one of the
    /// user's logind sessions records that display, as an X11 desktop's does.
    #[test]
    fn a_root_x_server_is_a_parent_only_when_a_session_of_the_user_records_it() {
        let root = |x_sessions: &[u32]| FakeDisplays {
            root: vec!["/tmp/.X11-unix/X0"],
            x_sessions: x_sessions.to_vec(),
            ..FakeDisplays::default()
        };
        let nested = |d: FakeDisplays| {
            !parent_session(vars(&[("DISPLAY", ":0")]), "wayland-1", &d).is_empty()
        };
        assert!(nested(root(&[0])), "the user's X11 desktop on :0");
        assert!(!nested(root(&[])), "the login screen's X server");
        assert!(
            !nested(root(&[1])),
            "a session of the user's on another display"
        );
        let other = FakeDisplays {
            other: vec!["/tmp/.X11-unix/X0"],
            x_sessions: vec![0],
            ..FakeDisplays::default()
        };
        assert!(!nested(other), "another user's X server");
    }

    #[test]
    fn only_an_x11_session_recording_the_display_makes_a_root_x_server_the_users() {
        let records = |id: &str| {
            match id {
                "2" => "UID=1000\nTYPE=wayland\nDISPLAY=:0\nSERVICE=sddm\n",
                "3" => "UID=1000\nTYPE=tty\nDISPLAY=:0\nSERVICE=login\n",
                "4" => "UID=1000\nTYPE=x11\nDISPLAY=:1\nSERVICE=lightdm\n",
                "5" => "UID=1000\nTYPE=x11\nDISPLAY=:0.0\nSERVICE=lightdm\n",
                _ => "",
            }
            .to_string()
        };
        assert!(
            !x11_session_on(0, &["2"], records),
            "a Wayland session the display manager recorded :0 for"
        );
        assert!(!x11_session_on(0, &["3"], records), "a text login");
        assert!(
            !x11_session_on(0, &["2", "3", "4"], records),
            "an X11 session on :1"
        );
        assert!(
            x11_session_on(0, &["2", "5"], records),
            "the X11 desktop on :0"
        );
        assert!(!x11_session_on(0, &["9"], records), "an unreadable record");
    }

    #[test]
    fn a_parent_keeps_only_the_display_variables_of_its_live_displays() {
        let parent = parent_session(
            vars(&[
                ("WAYLAND_DISPLAY", "wayland-0"),
                ("DISPLAY", ":0"),
                ("XAUTHORITY", "/run/user/1000/xauth"),
                ("XDG_CURRENT_DESKTOP", "KDE"),
            ]),
            "wayland-1",
            &users(&["/tmp/.X11-unix/X0"]),
        );
        assert_eq!(
            parent,
            vec![
                ("XDG_CURRENT_DESKTOP", "KDE".to_string()),
                ("DISPLAY", ":0".to_string()),
                ("XAUTHORITY", "/run/user/1000/xauth".to_string()),
            ],
            "a gone WAYLAND_DISPLAY is not put back"
        );
        let parent = parent_session(
            vars(&[
                ("WAYLAND_DISPLAY", "wayland-0"),
                ("DISPLAY", ":0"),
                ("XAUTHORITY", "/run/user/1000/xauth"),
            ]),
            "wayland-1",
            &users(&["/run/user/1000/wayland-0"]),
        );
        assert_eq!(parent, vec![("WAYLAND_DISPLAY", "wayland-0".to_string())]);
    }

    #[test]
    fn a_parent_is_live_only_through_its_display_variables() {
        let runtime = Some(std::path::Path::new("/run/user/1000"));
        let nested = |parent: Vec<(&'static str, String)>| SessionEnv {
            parent,
            ..env(Some(":1"))
        };
        let gone = nested(vec![
            ("WAYLAND_DISPLAY", "wayland-5".into()),
            ("XDG_CURRENT_DESKTOP", "ubuntu:GNOME".into()),
        ]);
        assert!(
            !parent_live_in(&gone, runtime, &users(&[])),
            "XDG_CURRENT_DESKTOP is no display"
        );
        assert!(parent_live_in(
            &gone,
            runtime,
            &users(&["/run/user/1000/wayland-5"])
        ));
        for own in [":1", "unix:1", ":1.0"] {
            let e = nested(vec![("DISPLAY", own.into())]);
            assert!(
                !parent_live_in(&e, runtime, &users(&["/tmp/.X11-unix/X1"])),
                "{own} is this run's own Xwayland"
            );
        }
        let e = nested(vec![("DISPLAY", ":0".into())]);
        assert!(parent_live_in(&e, runtime, &users(&["/tmp/.X11-unix/X0"])));
    }

    /// Once a nested run took the user manager back from its gone parent, the target and the
    /// variables are its own: its end stops the target and unsets the variables.
    #[test]
    fn a_nested_run_that_took_the_target_ends_as_a_top_level_session() {
        let nested = SessionEnv {
            parent: vec![("WAYLAND_DISPLAY", "wayland-5".into())],
            ..env(None)
        };
        let took = SessionEnv {
            took_target: true,
            ..nested.clone()
        };
        assert_eq!(
            begin_commands(&took, || false),
            begin_commands(&env(None), || false)
        );
        let stop = |e: &SessionEnv| {
            end_commands(e, true, &Beside::Nothing)
                .into_iter()
                .find(|c| c[2] == "--no-block")
        };
        assert!(!stop(&nested).unwrap().contains(&SESSION_TARGET.to_string()));
        let stopped = stop(&took).unwrap();
        assert!(stopped.contains(&SESSION_TARGET.to_string()));
        assert!(stopped.contains(&A11Y_REGISTRY.to_string()));
        assert!(
            !stopped.contains(&reprisefs::scope::PATTERN.to_string()),
            "the app scopes stay the parent's"
        );
        let first = &end_commands(&took, true, &Beside::Nothing)[0];
        assert_eq!(
            &first[..3],
            &argv(&["systemctl", "--user", "unset-environment"])[..]
        );
        assert!(
            first.contains(&"WAYLAND_DISPLAY".to_string()),
            "the gone parent's display is not put back"
        );
    }

    /// The other session holds the variables, or takes them back once this one is gone; the
    /// parent's values would point it at a display that may be live and not this session's.
    #[test]
    fn a_nested_session_ending_beside_another_reprise_session_leaves_the_user_manager_alone() {
        let e = SessionEnv {
            parent: vec![("WAYLAND_DISPLAY", "wayland-0".into())],
            session_id: Some("9".into()),
            ..env(None)
        };
        for defers in [false, true] {
            let e = SessionEnv {
                defers_user_units: defers,
                ..e.clone()
            };
            assert_eq!(
                end_commands(&e, true, &Beside::Reprise),
                Vec::<Vec<String>>::new()
            );
        }
    }

    #[test]
    fn only_a_new_look_is_exported() {
        let mut e = env(None);
        let classic = reprisekit::interface::Interface::Classic;
        let navy = reprisekit::blue::Variant::Blue;
        let light = (
            reprisekit::glass::Mode::Light,
            Default::default(),
            Default::default(),
            false,
        );
        let arrow = || ("default".to_string(), 24);
        assert!(
            !e.set_look("k=v".into(), classic, navy, light, "retro-icons", arrow()),
            "unchanged"
        );
        assert!(
            e.set_look("k=w".into(), classic, navy, light, "retro-icons", arrow()),
            "new colours"
        );
        assert_eq!(e.colors, "k=w");
        assert!(
            !e.set_look("k=w".into(), classic, navy, light, "retro-icons", arrow()),
            "and then unchanged"
        );
        assert!(
            e.set_look("k=w".into(), classic, navy, light, "hicolor", arrow()),
            "a new icon theme"
        );
        assert_eq!(e.icons, "hicolor");
        assert!(
            e.set_look(
                "k=w".into(),
                classic,
                navy,
                light,
                "hicolor",
                ("Adwaita".into(), 32)
            ),
            "a new cursor"
        );
        assert!(e.pairs().contains(&("XCURSOR_THEME", "Adwaita".into())));
        assert!(e.pairs().contains(&("XCURSOR_SIZE", "32".into())));
        let blue = reprisekit::interface::Interface::Blue;
        assert!(
            e.set_look(
                "k=w".into(),
                blue,
                navy,
                light,
                "hicolor",
                ("Adwaita".into(), 32)
            ),
            "a new interface"
        );
        let silver = reprisekit::blue::Variant::Silver;
        assert!(
            e.set_look(
                "k=w".into(),
                blue,
                silver,
                light,
                "hicolor",
                ("Adwaita".into(), 32)
            ),
            "a new Blue variant"
        );
        assert!(
            e.pairs()
                .contains(&(reprisekit::blue::ENV, "silver".into()))
        );
    }

    #[test]
    fn the_mode_and_glass_material_and_style_are_exported_and_a_change_republishes() {
        use reprisekit::glass::{MATERIAL_ENV, Material, Mode, OPAQUE_MAX_ENV, STYLE_ENV, Style};
        use reprisekit::interface::MODE_ENV;
        let mut e = env(None);
        assert!(e.pairs().contains(&(MODE_ENV, "light".into())));
        assert!(e.pairs().contains(&(MATERIAL_ENV, "frosted".into())));
        assert!(e.pairs().contains(&(STYLE_ENV, "glass".into())));
        assert!(e.pairs().contains(&(OPAQUE_MAX_ENV, "false".into())));
        let (colors, cursor) = (e.colors.clone(), e.cursor.clone());
        let icons = e.icons.clone();
        for glass in [
            (Mode::Dark, Material::Frosted, Style::Glass, false),
            (Mode::Dark, Material::Smoked, Style::Glass, false),
            (Mode::Dark, Material::Smoked, Style::Onyx, false),
            (Mode::Dark, Material::Smoked, Style::Onyx, true),
        ] {
            assert!(
                e.set_look(
                    colors.clone(),
                    e.interface,
                    e.blue_variant,
                    glass,
                    &icons,
                    cursor.clone()
                ),
                "{glass:?} republishes"
            );
        }
        assert!(e.pairs().contains(&(MODE_ENV, "dark".into())));
        assert!(e.pairs().contains(&(MATERIAL_ENV, "smoked".into())));
        assert!(e.pairs().contains(&(STYLE_ENV, "onyx".into())));
        assert!(e.pairs().contains(&(OPAQUE_MAX_ENV, "true".into())));
    }

    #[test]
    fn command_exports_token_when_given() {
        let launch = Launch {
            token: Some("tok-1".into()),
            by_key: false,
            turns: 0,
            output: None,
            tells: None,
        };
        let c = command("true", &env(None), Some(&launch)).unwrap();
        assert_eq!(
            env_of(&c, "XDG_ACTIVATION_TOKEN"),
            Some(Some("tok-1".into()))
        );
        assert_eq!(env_of(&c, "DESKTOP_STARTUP_ID"), Some(Some("tok-1".into())));
        assert_eq!(
            env_of(&c, "WAYLAND_DISPLAY"),
            Some(Some("wayland-9".into()))
        );
        // No X11 display: DISPLAY and its cookie are removed rather than inherited.
        assert_eq!(env_of(&c, "DISPLAY"), Some(None));
        assert_eq!(env_of(&c, "XAUTHORITY"), Some(None));
    }

    #[test]
    fn a_child_gets_the_proxy_file_and_loses_what_it_stopped_setting() {
        let vars = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let mut e = env(None);
        let http = ("http_proxy", "http://a:1");
        assert!(e.set_proxy(vars(&[http, ("no_proxy", "localhost")])));
        assert!(!e.set_proxy(vars(&[http, ("no_proxy", "localhost")])));
        let c = command("true", &e, None).unwrap();
        assert_eq!(env_of(&c, "http_proxy"), Some(Some("http://a:1".into())));
        assert_eq!(env_of(&c, "no_proxy"), Some(Some("localhost".into())));
        assert_eq!(
            env_of(&c, "HTTPS_PROXY"),
            None,
            "one never set is inherited"
        );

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
            let launch = Launch {
                token: Some("t".into()),
                by_key,
                turns: 0,
                output: None,
                tells: None,
            };
            env_of(
                &command("true", &env(None), Some(&launch)).unwrap(),
                reprisebus::instance::KEYBOARD_LAUNCH_ENV,
            )
        };
        assert_eq!(key(true), Some(Some("1".into())));
        assert_eq!(
            key(false),
            Some(None),
            "a click start removes an inherited mark"
        );
        assert_eq!(
            env_of(
                &command("true", &env(None), None).unwrap(),
                reprisebus::instance::KEYBOARD_LAUNCH_ENV
            ),
            Some(None)
        );
    }

    #[test]
    fn command_removes_stale_token_without_one() {
        // A token inherited from the environment that launched reprise, of
        // either kind, must not leak into children: the compositor is the
        // only source of valid tokens for its own clients.
        let c = command("true", &env(Some(":1")), None).unwrap();
        assert_eq!(env_of(&c, "XDG_ACTIVATION_TOKEN"), Some(None));
        assert_eq!(env_of(&c, "DESKTOP_STARTUP_ID"), Some(None));
        assert_eq!(env_of(&c, "DISPLAY"), Some(Some(":1".into())));
        assert_eq!(
            env_of(&c, "XAUTHORITY"),
            Some(Some("/run/user/1000/xauth_reprise-1".into()))
        );
    }

    /// The desktop name, the colours, the interface, Blue's variant, the
    /// icon theme and the config file reach a child through the command, not
    /// the process environment.
    #[test]
    fn command_carries_the_desktop_and_colours() {
        let c = command("true", &env(None), None).unwrap();
        assert_eq!(
            env_of(&c, "XDG_CURRENT_DESKTOP"),
            Some(Some("reprise".into()))
        );
        assert_eq!(
            env_of(&c, reprisekit::theme::COLORS_ENV),
            Some(Some("k=v".into()))
        );
        assert_eq!(
            env_of(&c, reprisekit::interface::ENV),
            Some(Some("classic".into()))
        );
        assert_eq!(env_of(&c, reprisekit::blue::ENV), Some(Some("blue".into())));
        assert_eq!(
            env_of(&c, reprisefs::configfile::ENV),
            Some(Some("/srv/test/config.toml".into())),
            "the compositor's config file"
        );
        assert_eq!(
            env_of(&c, reprisekit::icontheme::ENV),
            Some(Some("retro-icons".into())),
            "the child reads the configured icon theme"
        );
    }

    #[test]
    fn qt_takes_the_portal_under_any_look_unless_the_session_names_a_theme() {
        use reprisekit::theme::{Color, ColorScheme};
        let light = command("true", &env(None), None).unwrap();
        assert_eq!(
            env_of(&light, "QT_QPA_PLATFORMTHEME"),
            Some(Some("xdgdesktopportal".into()))
        );
        let inherited = SessionEnv {
            qt_inherited: true,
            ..env(None)
        };
        assert_eq!(
            env_of(
                &command("true", &inherited, None).unwrap(),
                "QT_QPA_PLATFORMTHEME"
            ),
            None,
            "the child keeps the session's own value"
        );
        let dark_scheme = ColorScheme {
            window: Color::rgb(32, 32, 32),
            ..ColorScheme::default()
        };
        let e = SessionEnv {
            colors: dark_scheme.to_env(),
            ..env(None)
        };
        let dark = command("true", &e, None).unwrap();
        assert_eq!(
            env_of(&dark, "QT_QPA_PLATFORMTHEME"),
            Some(Some("xdgdesktopportal".into()))
        );
        let qt6ct = SessionEnv {
            qt_platform_theme: "qt6ct".into(),
            ..env(None)
        };
        assert_eq!(
            env_of(
                &command("true", &qt6ct, None).unwrap(),
                "QT_QPA_PLATFORMTHEME"
            ),
            Some(Some("qt6ct".into()))
        );
        let reprise = SessionEnv {
            qt_platform_theme: "reprise".into(),
            qt_generated: Some("qt5ct"),
            ..env(None)
        };
        assert_eq!(
            env_of(
                &command("true", &reprise, None).unwrap(),
                "QT_QPA_PLATFORMTHEME"
            ),
            Some(Some("qt5ct".into())),
            "\"reprise\" takes the tool holding the generated palette"
        );
    }

    #[test]
    fn the_activation_environment_carries_qt_platform_theme_unless_the_session_inherited_one() {
        let qt = |e: &SessionEnv| {
            (export_argv(e).into_iter())
                .filter(|a| a.starts_with("QT_QPA_PLATFORMTHEME="))
                .collect::<Vec<_>>()
        };
        assert_eq!(qt(&env(None)), ["QT_QPA_PLATFORMTHEME=xdgdesktopportal"]);
        let qt6ct = SessionEnv {
            qt_platform_theme: "qt6ct".into(),
            ..env(None)
        };
        assert_eq!(qt(&qt6ct), ["QT_QPA_PLATFORMTHEME=qt6ct"]);
        let inherited = SessionEnv {
            qt_inherited: true,
            ..env(None)
        };
        assert_eq!(qt(&inherited), Vec::<String>::new());
        let unsets_qt = |e: &SessionEnv| {
            end_commands(e, false, &Beside::Nothing)[0]
                .contains(&"QT_QPA_PLATFORMTHEME".to_string())
        };
        assert!(unsets_qt(&env(None)), "the published value goes at the end");
        assert!(
            !unsets_qt(&inherited),
            "the user manager keeps a value Reprise never published"
        );
    }

    #[test]
    fn set_qt_reports_a_change_only_when_the_published_value_moves() {
        let mut e = env(None);
        assert!(!e.set_qt("auto", None, 100));
        assert!(
            !e.set_qt("reprise", None, 100),
            "\"reprise\" with no tool stays on the portal"
        );
        assert!(e.set_qt("reprise", Some("qt6ct"), 100));
        assert_eq!(e.qt_published(), Some("qt6ct"));
        assert!(!e.set_qt("reprise", Some("qt6ct"), 100));
        assert!(e.set_qt("auto", None, 100));
        assert_eq!(e.qt_published(), Some("xdgdesktopportal"));
        assert!(e.set_qt("auto", None, 150), "the text size moves");
        assert!(!e.set_qt("auto", None, 150));
        assert!(
            e.set_qt("reprise", Some("qt6ct"), 150),
            "the generated conf takes the size over"
        );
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
        assert_eq!(
            dpi(&e),
            ["QT_FONT_DPI="],
            "100% takes back a published value"
        );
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
        assert_eq!(dpi(&e), ["QT_FONT_DPI="], "qt6ct.conf's font has the size");
        assert_eq!(e.qt_font_dpi(), None);
        e.set_qt("reprise", Some("qt5ct"), 150);
        assert_eq!(
            dpi(&e),
            ["QT_FONT_DPI=144"],
            "Qt 6 programs cannot load qt5ct"
        );
        assert!(e.set_x11_scaled(true));
        assert_eq!(
            dpi(&e),
            ["QT_FONT_DPI="],
            "Qt under X11 would take it in place of the scale's Xft.dpi"
        );
        assert!(!e.set_x11_scaled(true));
        assert!(e.set_x11_scaled(false));

        let inherited = SessionEnv {
            text_size: 200,
            qt_font_dpi_inherited: true,
            ..env(None)
        };
        assert_eq!(dpi(&inherited), Vec::<String>::new());
        let unsets = |e: &SessionEnv| {
            end_commands(e, false, &Beside::Nothing)[0].contains(&"QT_FONT_DPI".to_string())
        };
        assert!(unsets(&env(None)), "the published value goes at the end");
        assert!(
            !unsets(&inherited),
            "the user manager keeps a value Reprise never published"
        );
    }

    /// The GTK portal backend's drop-in sets `GTK_THEME`, quoted for
    /// systemd, and reports a change only when its text moves.
    #[test]
    fn the_gtk_portal_backend_takes_the_theme_through_a_drop_in() {
        let runtime =
            std::env::temp_dir().join(format!("reprise-portal-gtk-{}", std::process::id()));
        let file = runtime.join("systemd/user/xdg-desktop-portal-gtk.service.d/reprise.conf");
        let read = || std::fs::read_to_string(&file).unwrap();
        assert!(write_portal_gtk_drop_in(&runtime, "Adwaita-dark").unwrap());
        assert_eq!(
            read(),
            "[Service]\nEnvironment=\"GTK_THEME=Adwaita-dark\"\n"
        );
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
        std::fs::remove_dir_all(&runtime).unwrap();
    }

    #[test]
    fn requests_during_a_run_make_one_more_run() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static RUNS: AtomicUsize = AtomicUsize::new(0);
        static HOLD: std::sync::Mutex<()> = std::sync::Mutex::new(());
        static RERUN: super::Rerun = super::Rerun::new(|| {
            RUNS.fetch_add(1, Ordering::SeqCst);
            drop(super::lock(&HOLD));
        });
        let held = super::lock(&HOLD);
        let first = RERUN.request().expect("an idle job starts a thread");
        for _ in 0..5 {
            assert!(RERUN.request().is_none(), "a request during a run waits");
        }
        drop(held);
        first.join().unwrap();
        assert_eq!(RUNS.load(Ordering::SeqCst), 2);
        RERUN.request().expect("idle again").join().unwrap();
        assert_eq!(RUNS.load(Ordering::SeqCst), 3);
    }

    /// A spawned child leads a session of its own and reads stdin from
    /// `/dev/null`.
    #[test]
    fn detached_child_has_its_own_session_and_no_stdin() {
        let mut c = command_argv(
            "sh",
            &"sh",
            &[
                "-c",
                "cut -d' ' -f6 /proc/self/stat; readlink /proc/self/fd/0",
            ],
            &env(None),
            None,
        )
        .unwrap();
        c.stdout(std::process::Stdio::piped());
        detach(&mut c);
        let out = c.spawn().unwrap().wait_with_output().unwrap();
        let out = String::from_utf8(out.stdout).unwrap();
        let mut lines = out.lines();
        let sid: libc::pid_t = lines.next().unwrap().parse().unwrap();
        // SAFETY: getsid(0) only reads the calling process's session id.
        let ours = unsafe { libc::getsid(0) };
        assert_ne!(sid, ours, "the child's session is not the test's");
        assert_eq!(lines.next(), Some("/dev/null"), "stdin is /dev/null");
    }

    /// Runs `c` through [`spawn_detached`] and returns what it printed.
    fn detached_output(c: &std::process::Command) -> String {
        use std::io::Read;
        use std::os::fd::{AsFd, FromRawFd, OwnedFd};
        let mut fds = [0; 2];
        // SAFETY: `fds` is the two-fd out-param pipe2 fills.
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        // SAFETY: pipe2 succeeded, so both fds are open and owned by nothing else.
        let (r, w) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        let pid = spawn_detached(c, Some(w.as_fd())).unwrap();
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
        assert_ne!(sid, ours, "the child's session is not the test's");
        assert_eq!(lines.next(), Some("/dev/null"), "stdin is /dev/null");
        assert_eq!(
            lines.next(),
            Some("yes unset"),
            "LAUNCHED set, HOME removed"
        );
        assert_eq!(lines.next(), Some("/"), "runs in /");
    }

    #[test]
    fn a_detached_spawn_starts_with_no_blocked_or_ignored_interrupt() {
        // An ignored SIGINT is the whole process's, and every child another test spawns
        // meanwhile would inherit it: run alone.
        const ALONE: &str = "REPRISE_SPAWN_SIGNAL_TEST_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let name = "spawn::tests::a_detached_spawn_starts_with_no_blocked_or_ignored_interrupt";
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--quiet"])
                .env(ALONE, "1")
                .status()
                .unwrap();
            assert!(status.success(), "the test passes in a process of its own");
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
        assert_eq!(mask("SigBlk:"), 0, "no signal is blocked");
        assert_eq!(
            mask("SigIgn:") & (1 << (libc::SIGINT - 1)),
            0,
            "SIGINT is not ignored"
        );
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
        // The original limit is set once per process and every later child takes it: run alone.
        const ALONE: &str = "REPRISE_SPAWN_FDLIMIT_TEST_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let name = "spawn::tests::a_started_program_gets_the_open_file_limit_the_compositor_started_with";
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--quiet"])
                .env(ALONE, "1")
                .status()
                .unwrap();
            assert!(status.success(), "the test passes in a process of its own");
            return;
        }
        let mut ours = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `ours` is a valid rlimit for getrlimit to fill.
        let r = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut ours) };
        assert_eq!(r, 0);
        let original = libc::rlimit {
            rlim_cur: 200.min(ours.rlim_cur),
            rlim_max: ours.rlim_max,
        };
        crate::fdlimit::set_original(original);

        let mut c = std::process::Command::new("sleep");
        c.arg("30");
        let pid = start(c, "sleep", None, None).unwrap() as libc::pid_t;
        let mut child = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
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
        c.args(["-c", "ulimit -Sn"])
            .stdout(std::process::Stdio::piped());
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
            started("hung", None, None, || {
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
        let free = answer.recv_timeout(std::time::Duration::from_secs(10));
        release.send(()).expect("the start waits");
        assert!(start.join().expect("no panic").is_err());
        assert_eq!(
            free,
            Ok(false),
            "the loop's reaping reads the children meanwhile"
        );
    }

    #[test]
    fn a_launch_refused_by_the_env_reaches_no_start() {
        let refusing = SessionEnv {
            refuses_programs: true,
            ..env(None)
        };
        record();
        assert!(!spawn("true", &refusing, None));
        let argv = ["true"];
        assert_eq!(
            try_spawn_argv_in(&argv, None, None, &refusing, None).unwrap(),
            None
        );
        assert_eq!(
            try_spawn_held(
                &argv,
                Some(&AppId::from_static("true")),
                None,
                &refusing,
                None
            )
            .unwrap(),
            None
        );
        assert!(command("true", &refusing, None).is_none());
        assert_eq!(recorded(), Vec::<String>::new());
        assert!(spawn("true", &env(None), None));
        assert_eq!(recorded(), ["true"], "a session's launch starts");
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
        let refusing = SessionEnv {
            refuses_programs: true,
            ..env(None)
        };
        assert!(spawn_piped(&["true"], &refusing, 0).unwrap().is_none());
    }

    #[test]
    fn a_detached_spawn_of_a_missing_program_returns_the_exec_error() {
        let c = std::process::Command::new("/srv/no-such-program");
        let e = spawn_detached(&c, None).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    }

    /// A child of a compositor that ignores SIGINT still gets SIGINT's
    /// default action.
    #[test]
    fn detached_child_does_not_inherit_an_ignored_interrupt() {
        let mut c = command_argv(
            "sh",
            &"sh",
            &["-c", "grep SigIgn /proc/self/status"],
            &env(None),
            None,
        )
        .unwrap();
        c.stdout(std::process::Stdio::piped());
        // SAFETY: runs between fork and exec, before `detach`'s own closure;
        // signal is async-signal-safe. It ignores SIGINT in the child only,
        // as a compositor started with `&` would.
        unsafe {
            c.pre_exec(|| {
                libc::signal(libc::SIGINT, libc::SIG_IGN);
                Ok(())
            });
        }
        detach(&mut c);
        let out = c.spawn().unwrap().wait_with_output().unwrap();
        let out = String::from_utf8(out.stdout).unwrap();
        let mask =
            u64::from_str_radix(out.trim().trim_start_matches("SigIgn:").trim(), 16).unwrap();
        assert_eq!(mask & (1 << (libc::SIGINT - 1)), 0, "SIGINT is not ignored");
    }

    /// The activation environment carries the session type and the
    /// login's seat, alongside the display.
    #[test]
    fn pairs_carry_session_type_and_seat() {
        let p = env(None).pairs();
        assert!(p.contains(&("XDG_SESSION_TYPE", "wayland".into())));
        assert!(p.contains(&("XDG_SEAT", "seat0".into())));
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
        let dir = crate::harness::scratch().join("run-program");
        std::fs::create_dir_all(&dir).unwrap();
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
