//! The per-login worker, `reprise-login --worker <mode>`: one process and one PAM handle from
//! `pam_authenticate` to `pam_close_session`, talking to the daemon over fd 3.

use std::cell::{Cell, RefCell};
use std::ffi::{CString, c_char, c_int};
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use log::Level;
use repriselogin::frame::{FrameError, read_msg, write_msg};
use repriselogin::greeter::{AuthKind, ErrorKind};
use repriselogin::{
    BACKGROUND_ENV, GREETER_USER, INTERFACE_ENV, Interface, SESSION_SOCKET, SOCKET_ENV,
};
use reprisepam::{Converse, PamError, ffi};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::users::{self, PasswdEntry};
use crate::vt;

/// A transaction whose conversation lives as long as it does.
type Pam = reprisepam::Pam<'static>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Login,
    /// Checks a password and ends after `Authenticated`, starting nothing.
    Reauth,
    Greeter,
    Autologin,
    /// Checks a remote login's password, then opens its session in the background.
    Remote,
    /// Runs the account step of a Network Level Authentication login, then opens its session.
    RemoteNla,
    /// Checks a login password and starts nothing.
    Check,
}

const MODES: [Mode; 7] = [
    Mode::Login,
    Mode::Reauth,
    Mode::Greeter,
    Mode::Autologin,
    Mode::Remote,
    Mode::RemoteNla,
    Mode::Check,
];

impl Mode {
    pub fn service(self) -> &'static str {
        match self {
            Mode::Login | Mode::Reauth => "reprise-login",
            Mode::Greeter => "reprise-login-greeter",
            Mode::Autologin => "reprise-login-autologin",
            Mode::Remote => "reprise-login-remote",
            Mode::RemoteNla => "reprise-login-remote-nla",
            Mode::Check => "reprise-login-check",
        }
    }

    pub fn as_arg(self) -> &'static str {
        match self {
            Mode::Login => "login",
            Mode::Reauth => "reauth",
            Mode::Greeter => "greeter",
            Mode::Autologin => "autologin",
            Mode::Remote => "remote",
            Mode::RemoteNla => "remote-nla",
            Mode::Check => "check",
        }
    }

    pub fn parse(arg: &str) -> Option<Mode> {
        MODES.into_iter().find(|m| m.as_arg() == arg)
    }

    /// The greeter's and autologin's stacks ask no password, so each runs only for its own account.
    pub fn runs_for(self, user: &str, autologin_user: Option<&str>) -> bool {
        match self {
            Mode::Greeter => user == GREETER_USER,
            Mode::Autologin => autologin_user == Some(user),
            Mode::Login | Mode::Reauth | Mode::Remote | Mode::RemoteNla | Mode::Check => true,
        }
    }

    /// The greeter, autologin and NLA stacks have no prompting module.
    fn relays_prompts(self) -> bool {
        matches!(self, Mode::Login | Mode::Reauth | Mode::Remote | Mode::Check)
    }

    fn opens_session(self) -> bool {
        !matches!(self, Mode::Reauth | Mode::Check)
    }

    /// A resume or a remote login may reach a running session, and a check's PAM service has no
    /// password stack, so there the daemon decides.
    fn changes_expired(self) -> bool {
        !matches!(self, Mode::Reauth | Mode::Remote | Mode::RemoteNla | Mode::Check)
    }
}

/// `Answer` carries `None` for Info and Error.
#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "body", rename_all = "snake_case")]
pub enum ToWorker {
    /// The first frame. The user travels here, not in argv, which every local account can read.
    Begin {
        user: String,
        autologin_user: Option<String>,
        greeter_socket: bool,
        /// The remote client's address, for `PAM_RHOST`.
        rhost: Option<String>,
    },
    Answer(#[serde(with = "repriselogin::frame::hex::text::option")] Option<Zeroizing<String>>),
    Start {
        vt: u16,
        /// Opens the session without taking the console to its VT.
        background: bool,
        /// The interface of the login screen the session was logged into from.
        interface: Option<Interface>,
    },
    Cancel,
}

impl fmt::Debug for ToWorker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ToWorker::Begin { .. } => f.write_str("Begin { <redacted> }"),
            ToWorker::Answer(Some(_)) => f.write_str("Answer(<redacted>)"),
            ToWorker::Answer(None) => f.write_str("Answer(None)"),
            ToWorker::Start { vt, background, interface } => (f.debug_struct("Start"))
                .field("vt", vt)
                .field("background", background)
                .field("interface", interface)
                .finish(),
            ToWorker::Cancel => f.write_str("Cancel"),
        }
    }
}

/// Exit status 0 means the session ended with 0, or a `Reauth` or `Check` succeeded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromWorker {
    Prompt {
        kind: AuthKind,
        text: String,
    },
    /// The password was right and has to be changed: what is asked from here on sets the new one.
    Changing,
    /// The account PAM resolved after authentication, which may differ from the entered name.
    Authenticated {
        user: String,
        uid: u32,
        /// The password is right and must be changed, which this mode left unchanged.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        expired: bool,
    },
    Started {
        session_id: String,
        uid: u32,
    },
    Failed {
        kind: ErrorKind,
        text: String,
    },
}

/// `Cancel`, a stop, a closed socket or a bad frame ends it; later prompts get `None`.
pub struct SocketConverse {
    sock: UnixStream,
    ended: Rc<Cell<bool>>,
    stop: &'static AtomicBool,
    /// Until something was tried or `pam_authenticate` returned: from then on PAM runs to its end.
    may_leave: Rc<Cell<bool>>,
    /// The questions PAM asked so far.
    asked: Rc<Cell<usize>>,
    /// `Some` while an expired password is changed: the last hidden answer, in the end the new one.
    changed_to: Rc<RefCell<Option<Zeroizing<String>>>>,
    leave: fn(),
}

impl SocketConverse {
    fn stoppable(sock: UnixStream, stop: &'static AtomicBool, leave: fn()) -> SocketConverse {
        SocketConverse {
            sock,
            ended: Rc::default(),
            stop,
            may_leave: Rc::new(Cell::new(true)),
            asked: Rc::default(),
            changed_to: Rc::default(),
            leave,
        }
    }

    /// Shared so the worker can read it after PAM returns.
    pub fn ended(&self) -> Rc<Cell<bool>> {
        self.ended.clone()
    }

    /// The daemon's answer to one message; None once the conversation has ended.
    fn ask(&mut self, kind: AuthKind, text: &str) -> Option<Option<Zeroizing<String>>> {
        if self.ended.get() {
            return None;
        }
        let prompt = FromWorker::Prompt { kind, text: text.to_owned() };
        let answer = match write_msg(&mut self.sock, &prompt) {
            Ok(()) => read_until_stopped::<ToWorker>(&self.sock, self.stop),
            Err(e) => Err(e),
        };
        match answer {
            Ok(ToWorker::Answer(answer)) => Some(answer),
            _ => {
                self.ended.set(true);
                None
            }
        }
    }
}

impl Converse for SocketConverse {
    fn prompt(&mut self, kind: AuthKind, text: &str) -> Option<Zeroizing<String>> {
        let answer = self.ask(kind, text);
        match kind {
            AuthKind::Visible | AuthKind::Secret => {
                self.asked.set(self.asked.get() + 1);
                // PAM would fail an unanswered question, and pam_faillock count a wrong password.
                // After an answer it has to: a guess must not be cancelled out of the count.
                if self.may_leave.replace(false) && answer.is_none() {
                    (self.leave)();
                }
                let answer = answer.flatten();
                if let Some(last) = self.changed_to.borrow_mut().as_mut()
                    && let (AuthKind::Secret, Some(answer)) = (kind, &answer)
                {
                    last.clone_from(answer);
                }
                answer
            }
            AuthKind::Info => None,
            // A try that failed without a question, such as a finger that did not match.
            AuthKind::Error => {
                self.may_leave.set(false);
                None
            }
        }
    }
}

/// Ends the worker at a question. No exit handler runs: libpam and its modules are on the stack.
fn leave_worker() {
    log::info!("worker: the login ended before its question was answered");
    // SAFETY: ends the process and touches nothing in it.
    unsafe { libc::_exit(1) }
}

/// For stacks with no prompting module: a prompt is refused and sets `refused`; text is logged.
struct Unattended {
    refused: Rc<Cell<bool>>,
}

impl Converse for Unattended {
    fn prompt(&mut self, kind: AuthKind, text: &str) -> Option<Zeroizing<String>> {
        match kind {
            AuthKind::Info | AuthKind::Error => log::info!("pam: {text}"),
            AuthKind::Visible | AuthKind::Secret => {
                log::warn!("pam: refused prompt {text:?}");
                self.refused.set(true);
            }
        }
        None
    }
}

/// Answers one hidden question.
struct OneAnswer(Option<Zeroizing<String>>);

impl Converse for OneAnswer {
    fn prompt(&mut self, kind: AuthKind, _: &str) -> Option<Zeroizing<String>> {
        (kind == AuthKind::Secret).then(|| self.0.take())?
    }
}

/// The worker's log stream, the daemon's stderr. Its stdout and stderr are `/dev/null`, which
/// is what a helper a PAM module starts inherits.
pub const LOG_FD: c_int = 4;

const SESSION_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/bin";
const LOCALE_CONF: &str = "/etc/locale.conf";
/// The folder of the user's keyring daemon, for pam_gnome_keyring.
const KEYRING_CONTROL: &str = "GNOME_KEYRING_CONTROL";
/// Its answer lets nobody in.
const KEYRING_SERVICE: &str = "reprise-login-keyring";
const JOURNAL_STDOUT: &str = "/run/systemd/journal/stdout";
const JOURNAL_IDENTIFIER: &str = "reprise-session";
/// The worker socket's read timeout: the longest a stop waits on a read it raced into.
const STOP_POLL: Duration = Duration::from_millis(200);
/// The one text the daemon gets for any `pam_authenticate` failure, so an unknown user and
/// a wrong password look the same.
pub const AUTH_FAILED: &str = "The user name or password is incorrect.";
const REFUSED_PROMPT: &str = "the PAM stack asked for input this login cannot give";
/// Calls of `pam_chauthtok` in one login. A module may ask for another without a question.
const CHANGE_TRIES: usize = 3;

/// The PAM environment wins on a clash. Nothing comes from the worker's own environment.
pub fn session_env(
    user: &PasswdEntry,
    mode: Mode,
    pam_env: Vec<(String, String)>,
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = [
        ("HOME", user.home.to_string_lossy().into_owned()),
        ("USER", user.name.clone()),
        ("LOGNAME", user.name.clone()),
        ("SHELL", shell(user).to_owned()),
        ("PATH", SESSION_PATH.to_owned()),
        ("XDG_CURRENT_DESKTOP", "reprise".to_owned()),
        ("DESKTOP_SESSION", "reprise".to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    if mode != Mode::Greeter {
        env.push((SOCKET_ENV.to_owned(), SESSION_SOCKET.to_owned()));
    }
    for (key, value) in pam_env {
        match env.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => env.push((key, value)),
        }
    }
    env
}

fn shell(user: &PasswdEntry) -> &str {
    if user.shell.is_empty() { "/bin/sh" } else { &user.shell }
}

/// The program, a bare name being looked up on the session's `PATH`, and its argv.
pub fn session_argv(user: &PasswdEntry, mode: Mode, greeter_socket: bool) -> (&str, Vec<&str>) {
    match mode {
        Mode::Greeter if greeter_socket => {
            ("reprise", vec!["reprise", "--greeter", "--greeter-socket"])
        }
        Mode::Greeter => ("reprise", vec!["reprise", "--greeter"]),
        Mode::Login
        | Mode::Reauth
        | Mode::Autologin
        | Mode::Remote
        | Mode::RemoteNla
        | Mode::Check => match shell(user) {
            // csh refuses `-l` beside `-c`; the dash in front of its name makes it a login shell.
            csh if csh.ends_with("/csh") || csh.ends_with("/tcsh") => {
                (csh, vec!["-tcsh", "-c", "exec reprise"])
            }
            shell => (shell, vec![shell, "-l", "-c", "exec reprise"]),
        },
    }
}

/// `LANG`, `LANGUAGE` and `LC_*` assignments from locale.conf text, but for a value with a control
/// character: PAM refuses a NUL, and with it the login.
pub fn locale_env(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.trim().split_once('='))
        .filter(|(k, _)| matches!(*k, "LANG" | "LANGUAGE") || k.starts_with("LC_"))
        .filter(|(_, v)| !v.contains(char::is_control))
        .map(|(k, v)| {
            let bare = ['"', '\''].iter().find_map(|&q| v.strip_prefix(q)?.strip_suffix(q));
            (k.to_owned(), bare.unwrap_or(v).to_owned())
        })
        .collect()
}

pub fn find_program(name: &str, path: &str) -> Option<PathBuf> {
    if name.contains('/') {
        return Some(PathBuf::from(name));
    }
    path.split(':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join(name))
        .find(|p| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// Returns the worker's exit status.
pub fn worker_main(mode: Mode, mut sock: UnixStream) -> i32 {
    repriseconfine::no_dumps();
    // Holds where a PAM module that takes the user's ids for a moment ended that.
    reprisebus::coredump::off();
    if let Err(e) = lead_session() {
        log::error!("worker: its own session: {e}");
        return 1;
    }
    // SAFETY: plain signal disposition change; an inherited SIG_IGN would reap the session itself.
    if unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) } == libc::SIG_ERR {
        log::error!("worker: SIGCHLD: {}", io::Error::last_os_error());
        return 1;
    }
    if let Err(e) = install_stop_handler() {
        log::error!("worker: signal handlers: {e}");
        return 1;
    }
    if let Err(e) = prepare_socket(&sock) {
        log::error!("worker: socket timeout: {e}");
        return 1;
    }
    match login(mode, &mut sock, &STOP, Pam::start, users::lookup, &mut Console) {
        Login::Done(status) => status,
        Login::Opened(session) => {
            // The session's programs inherit the limit. No module holds the password any more.
            let _ = reprisebus::coredump::restore();
            repriseconfine::no_dumps();
            run_session(session, mode, &mut sock)
        }
    }
}

enum Login<P, H> {
    Done(i32),
    Opened(Opened<P, H>),
}

struct Opened<P, H> {
    pam: P,
    account: PasswdEntry,
    greeter_socket: bool,
    /// Held open for the session's life, so logind's autovt never starts a getty on it, and the
    /// worker's controlling terminal, so no process of the session can claim it.
    tty: H,
    groups: Vec<libc::gid_t>,
}

fn login<P: LoginPam, V: Vts>(
    mode: Mode,
    sock: &mut UnixStream,
    stop: &'static AtomicBool,
    start_pam: impl Fn(&str, &str, Box<dyn Converse>) -> Result<P, PamError>,
    lookup: impl Fn(&str) -> io::Result<Option<PasswdEntry>>,
    vts: &mut V,
) -> Login<P, V::Held> {
    let stopped = || stop.load(Ordering::Relaxed);
    let (user, autologin_user, greeter_socket, rhost) = match read_until_stopped(sock, stop) {
        Ok(ToWorker::Begin { user, autologin_user, greeter_socket, rhost }) => {
            (user, autologin_user, greeter_socket, rhost)
        }
        Ok(_) => {
            return Login::Done(fail(sock, ErrorKind::Failed, "the first frame is not Begin"));
        }
        Err(_) => return Login::Done(1),
    };
    if !mode.runs_for(&user, autologin_user.as_deref()) {
        let text = format!("a {} worker does not run for {user}", mode.as_arg());
        return Login::Done(fail(sock, ErrorKind::Refused, &text));
    }
    let mut ended = None;
    let mut may_leave = Rc::default();
    let mut asked = Rc::default();
    let mut changed_to = Rc::<RefCell<_>>::default();
    let refused = Rc::new(Cell::new(false));
    let conv: Box<dyn Converse> = if mode.relays_prompts() {
        let Ok(clone) = sock.try_clone() else {
            log::error!("worker: cannot clone the socket");
            return Login::Done(1);
        };
        let c = SocketConverse::stoppable(clone, stop, leave_worker);
        ended = Some(c.ended());
        may_leave = c.may_leave.clone();
        asked = c.asked.clone();
        changed_to = c.changed_to.clone();
        Box::new(c)
    } else {
        Box::new(Unattended { refused: refused.clone() })
    };
    let cancelled = || stopped() || ended.as_ref().is_some_and(|e| e.get());

    let mut pam = match start_pam(mode.service(), &user, conv) {
        Ok(pam) => pam,
        Err(e) => return Login::Done(fail(sock, ErrorKind::Failed, &e.to_string())),
    };
    let mut changing = |user| {
        // A daemon that is gone ends the change at its first question.
        let _ = write_msg(sock, &FromWorker::Changing);
        changed_to.replace(Some(Zeroizing::default()));
        account_of(user, &lookup).ok().map(|account| account.uid)
    };
    let change = mode.changes_expired().then_some(&mut changing as Change);
    let checked = check(&mut pam, rhost.as_deref(), change, &may_leave, &asked);
    if cancelled() {
        return Login::Done(1);
    }
    // The entered name stays out of the log: it may be a password typed into the name field.
    let expired = match checked {
        Ok(expired) => expired,
        Err((e, kind, text)) => {
            log::warn!("worker: login refused: {e}");
            return Login::Done(match refused.get() {
                true => fail(sock, ErrorKind::Refused, REFUSED_PROMPT),
                false => fail(sock, kind, &text),
            });
        }
    };
    let account = match account_of(pam.user(), lookup) {
        Ok(account) => account,
        Err(text) => return Login::Done(fail(sock, ErrorKind::Failed, &text)),
    };
    let authenticated =
        FromWorker::Authenticated { user: account.name.clone(), uid: account.uid, expired };
    if write_msg(sock, &authenticated).is_err() {
        return Login::Done(1);
    }
    if !mode.opens_session() {
        return Login::Done(0);
    }
    let start = match read_until_stopped(sock, stop) {
        Ok(ToWorker::Start { vt, background, interface }) if (1..=vt::LAST_VT).contains(&vt) => {
            Start { vt, background, interface }
        }
        Ok(ToWorker::Start { vt, .. }) => {
            let text = format!("VT {vt} is out of range");
            return Login::Done(fail(sock, ErrorKind::Failed, &text));
        }
        _ => return Login::Done(1),
    };
    match open(&mut pam, vts, mode, &account, start, &stopped) {
        Ok((tty, groups)) => {
            if let Some(password) = changed_to.take()
                && !stopped()
            {
                hand_to_keyring(start_pam, &account, password);
            }
            Login::Opened(Opened { pam, account, greeter_socket, tty, groups })
        }
        Err(_) if stopped() => Login::Done(1),
        Err(text) => Login::Done(fail(sock, ErrorKind::Failed, &text)),
    }
}

/// For a keyring that did not change along: its daemon holds the password typed first, and a
/// former password that opens the keyring gets replaced by the one the daemon was handed last.
fn hand_to_keyring<P: LoginPam>(
    start_pam: impl Fn(&str, &str, Box<dyn Converse>) -> Result<P, PamError>,
    account: &PasswdEntry,
    password: Zeroizing<String>,
) {
    let conv = Box::new(OneAnswer(Some(password)));
    let handed = start_pam(KEYRING_SERVICE, &account.name, conv).and_then(|mut pam| {
        pam.putenv(KEYRING_CONTROL, Some(&keyring_folder(account.uid)))?;
        pam.authenticate()
    });
    if let Err(e) = handed {
        log::warn!("the keyring was not handed the new password: {e}");
    }
}

fn keyring_folder(uid: u32) -> String {
    format!("/run/user/{uid}/keyring")
}

/// Bounds the worker's reads, so a stop is seen, and its writes, so a stuck daemon ends it.
fn prepare_socket(sock: &UnixStream) -> io::Result<()> {
    sock.set_read_timeout(Some(STOP_POLL))?;
    sock.set_write_timeout(Some(WRITE_WAIT))
}

/// Runs before an expired password is changed, with PAM's user, and gives the account's uid.
type Change<'a> = &'a mut dyn FnMut(Option<String>) -> Option<u32>;

/// Ok(true) is a password that expired unchanged. `PAM_RHOST` is for the auth log, and cleared
/// after so logind opens seat0.
fn check(
    pam: &mut impl LoginPam,
    rhost: Option<&str>,
    change: Option<Change>,
    may_leave: &Cell<bool>,
    asked: &Cell<usize>,
) -> Result<bool, (PamError, ErrorKind, String)> {
    let change_expired = change.is_some();
    let failed = |e: PamError| {
        let text = e.to_string();
        (e, ErrorKind::Failed, text)
    };
    if rhost.is_some() {
        pam.set_item_rhost(rhost).map_err(failed)?;
    }
    let mut expired = false;
    let authenticated = pam.authenticate();
    may_leave.set(false);
    let account = || match pam.account(change, asked) {
        Err((e, _)) if !change_expired && e.code == ffi::PAM_NEW_AUTHTOK_REQD => {
            expired = true;
            Ok(())
        }
        r => r,
    };
    if let Some(refused) = refusal(authenticated, account) {
        return Err(refused);
    }
    if rhost.is_some() {
        pam.set_item_rhost(None).map_err(failed)?;
    }
    Ok(expired)
}

/// A failed password gets the fixed text, an account refused after a correct one PAM's.
fn refusal(
    authenticated: Result<(), PamError>,
    account: impl FnOnce() -> Result<(), (PamError, ErrorKind)>,
) -> Option<(PamError, ErrorKind, String)> {
    match authenticated {
        Err(e) => Some((e, ErrorKind::Auth, AUTH_FAILED.to_owned())),
        Ok(()) => account().err().map(|(e, kind)| {
            let text = e.text.clone();
            (e, kind, text)
        }),
    }
}

/// The account PAM let in, by the name PAM resolved; the error names only that name.
fn account_of(
    pam_user: Option<String>,
    lookup: impl FnOnce(&str) -> io::Result<Option<PasswdEntry>>,
) -> Result<PasswdEntry, String> {
    let Some(name) = pam_user else {
        return Err("PAM names no user".into());
    };
    match lookup(&name) {
        Ok(Some(account)) => Ok(account),
        Ok(None) => Err(format!("{name} has no passwd entry")),
        Err(e) => Err(format!("looking up {name}: {e}")),
    }
}

fn fail(sock: &mut UnixStream, kind: ErrorKind, text: &str) -> i32 {
    log::warn!("worker: {text}");
    let _ = write_msg(sock, &FromWorker::Failed { kind, text: text.to_owned() });
    1
}

#[derive(Clone, Copy)]
struct Start {
    vt: u16,
    background: bool,
    interface: Option<Interface>,
}

/// PAM's modules, the login profile and the user's own locale.conf may override the locale.
fn pam_vars(mode: Mode, start: Start, locale_conf: &str) -> Vec<(String, String)> {
    let Start { vt, background, interface } = start;
    let class = if mode == Mode::Greeter { "greeter" } else { "user" };
    let mut vars: Vec<(String, String)> = [
        ("XDG_SEAT", "seat0"),
        ("XDG_VTNR", &vt.to_string()),
        ("XDG_SESSION_CLASS", class),
        ("XDG_SESSION_TYPE", "wayland"),
        ("XDG_SESSION_DESKTOP", "reprise"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    if background {
        vars.push((BACKGROUND_ENV.to_owned(), "1".to_owned()));
    }
    if let Some(i) = interface {
        vars.push((INTERFACE_ENV.to_owned(), i.as_str().to_owned()));
    }
    vars.extend(locale_env(locale_conf));
    vars
}

/// A background session's environment carries `BACKGROUND_ENV`, as its VT may be on screen before
/// its compositor runs.
fn open<V: Vts>(
    pam: &mut impl LoginPam,
    vts: &mut V,
    mode: Mode,
    account: &PasswdEntry,
    start: Start,
    stopped: &dyn Fn() -> bool,
) -> Result<(V::Held, Vec<libc::gid_t>), String> {
    let Start { vt, background, .. } = start;
    let pam_err = |e: PamError| e.to_string();
    pam.set_tty(&format!("tty{vt}")).map_err(pam_err)?;
    let conf = std::fs::read_to_string(LOCALE_CONF).unwrap_or_default();
    for (key, value) in pam_vars(mode, start, &conf) {
        pam.putenv(&key, Some(&value)).map_err(pam_err)?;
    }
    let tty = vts.hold(vt).map_err(|e| format!("/dev/tty{vt}: {e}"))?;
    if !background {
        vts.activate_and_wait(vt, stopped).map_err(|e| format!("VT {vt}: {e}"))?;
    }
    if stopped() {
        return Err("stopped".into());
    }
    let name = CString::new(account.name.as_str()).map_err(|_| "the user name holds a NUL byte")?;
    let groups = users::group_list(&name, account.gid).map_err(|e| e.to_string())?;
    let groups = establish_creds(pam, &groups)?;
    if let Err(e) = pam.open_session() {
        let _ = pam.delete_cred();
        return Err(e.to_string());
    }
    // Not before: a process a session module forks would get the VT as its terminal. The VT
    // is root's until the compositor takes control, so the session can't claim it first.
    if let Err(e) = vts.own(&tty) {
        let _ = pam.close_session();
        let _ = pam.delete_cred();
        return Err(format!("/dev/tty{vt}: {e}"));
    }
    Ok((tty, groups))
}

/// The status is 0 only when the program exited with 0.
fn run_session(session: Opened<Pam, File>, mode: Mode, sock: &mut UnixStream) -> i32 {
    let Opened { mut pam, account, greeter_socket, tty, groups } = session;
    let ran = run_program(&mut pam, mode, &account, greeter_socket, groups, sock);
    let closed = pam.close_session();
    let deleted = Pam::delete_cred(&mut pam);
    drop(tty);
    for e in [closed.err(), deleted.err()].into_iter().flatten() {
        log::warn!("worker: closing {}'s session: {e}", account.name);
    }
    match ran {
        Ok(clean) => i32::from(!clean),
        Err(_) if stopped() => 1,
        Err(text) => fail(sock, ErrorKind::Failed, &text),
    }
}

fn run_program(
    pam: &mut Pam,
    mode: Mode,
    account: &PasswdEntry,
    greeter_socket: bool,
    groups: Vec<libc::gid_t>,
    sock: &mut UnixStream,
) -> Result<bool, String> {
    let pam_env = pam.env();
    let Some(session_id) =
        pam_env.iter().find(|(k, _)| k == "XDG_SESSION_ID").map(|(_, v)| v.clone())
    else {
        return Err("pam_systemd registered no session (no XDG_SESSION_ID)".into());
    };
    let env = session_env(account, mode, pam_env);
    let command = session_argv(account, mode, greeter_socket);
    let launch = Launch::new(account, mode, command, env, groups)?;
    let waited = block_session_signals();
    // Checked with the signals blocked: a later stop stays pending for `wait_for`.
    if stopped() {
        unblock(&waited);
        return Err("stopped".into());
    }
    // SAFETY: the child makes only async-signal-safe calls before `execve` or `_exit`, which
    // fork allows whatever other threads the worker has.
    let child = unsafe { libc::fork() };
    if child < 0 {
        unblock(&waited);
        return Err(format!("fork: {}", std::io::Error::last_os_error()));
    }
    if child == 0 {
        // SAFETY: this is the child right after fork.
        unsafe { launch.exec() };
    }
    drop(launch);
    let started = FromWorker::Started { session_id, uid: account.uid };
    if write_msg(sock, &started).is_err() {
        log::warn!("worker: the daemon is gone; the session runs on");
    }
    let status = wait_for(child, &waited);
    unblock(&waited);
    if let Some(status) = status {
        let (level, how) = ended(status);
        log::log!(level, "{}'s session {how}", account.name);
    }
    Ok(status.is_some_and(|s| libc::WIFEXITED(s) && libc::WEXITSTATUS(s) == 0))
}

/// SIGTERM is how a stop or a shutdown ends a session.
fn ended(status: c_int) -> (Level, String) {
    if !libc::WIFSIGNALED(status) {
        return match libc::WEXITSTATUS(status) {
            0 => (Level::Info, "ended".into()),
            code => (Level::Warn, format!("ended with status {code}")),
        };
    }
    let signal = libc::WTERMSIG(status);
    let level = if signal == libc::SIGTERM { Level::Info } else { Level::Warn };
    let core = if libc::WCOREDUMP(status) { ", core dumped" } else { "" };
    (level, format!("ended by signal {signal}{core}"))
}

/// The groups are read back after `pam_setcred`, as a module such as pam_group may add some.
fn establish_creds(
    c: &mut impl LoginPam,
    account: &[libc::gid_t],
) -> Result<Vec<libc::gid_t>, String> {
    c.set_groups(account).map_err(|e| format!("setgroups: {e}"))?;
    c.establish_cred().map_err(|e| e.to_string())?;
    c.groups().map_err(|e| {
        if let Err(d) = c.delete_cred() {
            log::warn!("worker: deleting the credentials: {d}");
        }
        format!("getgroups: {e}")
    })
}

/// The PAM calls of a login, apart so their order is testable without libpam.
trait LoginPam {
    fn set_item_rhost(&mut self, rhost: Option<&str>) -> Result<(), PamError>;
    fn authenticate(&mut self) -> Result<(), PamError>;
    fn acct_mgmt(&mut self) -> Result<(), PamError>;
    fn chauthtok(&mut self, flags: c_int) -> Result<(), PamError>;
    fn user(&self) -> Option<String>;
    fn set_groups(&mut self, groups: &[libc::gid_t]) -> io::Result<()>;
    fn establish_cred(&mut self) -> Result<(), PamError>;
    fn groups(&self) -> io::Result<Vec<libc::gid_t>>;
    fn delete_cred(&mut self) -> Result<(), PamError>;
    fn set_tty(&mut self, tty: &str) -> Result<(), PamError>;
    fn putenv(&mut self, key: &str, value: Option<&str>) -> Result<(), PamError>;
    fn open_session(&mut self) -> Result<(), PamError>;
    fn close_session(&mut self) -> Result<(), PamError>;

    /// Without `change` an expired password is the error. `asked` counts PAM's questions.
    fn account(
        &mut self,
        change: Option<Change>,
        asked: &Cell<usize>,
    ) -> Result<(), (PamError, ErrorKind)> {
        match (self.acct_mgmt(), change) {
            (Err(e), Some(change)) if e.code == ffi::PAM_NEW_AUTHTOK_REQD => {
                // pam_gnome_keyring starts a daemon to change the keyring's password only when it
                // is told a folder, and no session names one yet. A failure leaves the keyring be.
                if let Some(uid) = change(self.user()) {
                    let _ = self.putenv(KEYRING_CONTROL, Some(&keyring_folder(uid)));
                }
                // pam_unix: the new password was retyped wrong. Another call asks for the current
                // password once more, a new login would ask for it twice.
                let mut again = 1..CHANGE_TRIES;
                let changed = loop {
                    asked.set(0);
                    match self.chauthtok(ffi::PAM_CHANGE_EXPIRED_AUTHTOK) {
                        Err(e) if e.code == ffi::PAM_TRY_AGAIN && again.next().is_some() => {}
                        changed => break changed,
                    }
                };
                changed.map_err(|e| match e.code {
                    ffi::PAM_AUTH_ERR => (e, ErrorKind::CurrentPassword),
                    // Debian's stack: pam_deny answers for pam_unix, which asks for no new
                    // password after a wrong current one.
                    ffi::PAM_AUTHTOK_ERR if asked.get() == 1 => (e, ErrorKind::CurrentPassword),
                    _ => (e, ErrorKind::Account),
                })?;
                // The module left the folder of the daemon that it started and stopped again.
                let _ = self.putenv(KEYRING_CONTROL, None);
                Ok(())
            }
            (r, _) => r.map_err(|e| (e, ErrorKind::Account)),
        }
    }
}

impl LoginPam for Pam {
    fn set_item_rhost(&mut self, rhost: Option<&str>) -> Result<(), PamError> {
        Pam::set_item_rhost(self, rhost)
    }

    fn authenticate(&mut self) -> Result<(), PamError> {
        Pam::authenticate(self)
    }

    fn acct_mgmt(&mut self) -> Result<(), PamError> {
        Pam::acct_mgmt(self)
    }

    fn chauthtok(&mut self, flags: c_int) -> Result<(), PamError> {
        Pam::chauthtok(self, flags)
    }

    fn user(&self) -> Option<String> {
        Pam::user(self)
    }

    fn set_groups(&mut self, groups: &[libc::gid_t]) -> io::Result<()> {
        // SAFETY: `groups` holds `groups.len()` entries.
        match unsafe { libc::setgroups(groups.len(), groups.as_ptr()) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    fn establish_cred(&mut self) -> Result<(), PamError> {
        Pam::establish_cred(self)
    }

    fn delete_cred(&mut self) -> Result<(), PamError> {
        Pam::delete_cred(self)
    }

    fn groups(&self) -> io::Result<Vec<libc::gid_t>> {
        // SAFETY: a size query, then a fill of a buffer of that size.
        unsafe {
            let n = libc::getgroups(0, std::ptr::null_mut());
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            let mut groups = vec![0; n as usize];
            let n = libc::getgroups(n, groups.as_mut_ptr());
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            groups.truncate(n as usize);
            Ok(groups)
        }
    }

    fn set_tty(&mut self, tty: &str) -> Result<(), PamError> {
        Pam::set_tty(self, tty)
    }

    fn putenv(&mut self, key: &str, value: Option<&str>) -> Result<(), PamError> {
        Pam::putenv(self, key, value)
    }

    fn open_session(&mut self) -> Result<(), PamError> {
        Pam::open_session(self)
    }

    fn close_session(&mut self) -> Result<(), PamError> {
        Pam::close_session(self)
    }
}

/// The VT calls of a session start, apart so a background start is testable.
trait Vts {
    type Held;
    fn hold(&mut self, vt: u16) -> io::Result<Self::Held>;
    /// Makes the held VT the worker's controlling terminal, deaf to the signals it sends.
    fn own(&mut self, held: &Self::Held) -> io::Result<()>;
    fn activate_and_wait(&mut self, vt: u16, stop: &dyn Fn() -> bool) -> io::Result<()>;
}

struct Console;

impl Vts for Console {
    type Held = File;

    fn hold(&mut self, vt: u16) -> io::Result<File> {
        vt::hold(vt)
    }

    fn own(&mut self, tty: &File) -> io::Result<()> {
        ignore_terminal_signals()?;
        vt::own(tty)
    }

    fn activate_and_wait(&mut self, vt: u16, stop: &dyn Fn() -> bool) -> io::Result<()> {
        vt::activate_and_wait(vt, stop)
    }
}

/// The signal the worker unwinds on through `pam_end`, and passes on to a running session.
const STOP_SIGNALS: [c_int; 1] = [libc::SIGTERM];
/// What a controlling terminal sends its foreground group, which the worker is once it owns its
/// VT. A compositor crash can leave the VT in text mode, where Ctrl+C sends SIGINT.
const TERMINAL_SIGNALS: [c_int; 4] = [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGTSTP];
const WRITE_WAIT: Duration = Duration::from_secs(5);

static STOP: AtomicBool = AtomicBool::new(false);

fn stopped() -> bool {
    STOP.load(Ordering::Relaxed)
}

extern "C" fn on_stop(_: c_int) {
    STOP.store(true, Ordering::Relaxed);
}

/// Makes the worker a session leader with no controlling terminal, which `vt::own` needs.
fn lead_session() -> io::Result<()> {
    // SAFETY: setsid takes no arguments.
    if unsafe { libc::setsid() } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn ignore_terminal_signals() -> io::Result<()> {
    for sig in TERMINAL_SIGNALS {
        // SAFETY: signal sets a disposition, not a handler.
        if unsafe { libc::signal(sig, libc::SIG_IGN) } == libc::SIG_ERR {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// No `SA_RESTART`, so a blocking call returns `EINTR`. A blocked mask would reach PAM's helpers.
fn install_stop_handler() -> io::Result<()> {
    // SAFETY: `on_stop` only stores to an atomic, which is async-signal-safe.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_stop as extern "C" fn(c_int) as libc::sighandler_t;
        libc::sigemptyset(&mut action.sa_mask);
        for sig in STOP_SIGNALS {
            if libc::sigaction(sig, &action, std::ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

/// A stop that lands just before a read waits out the socket's read timeout.
fn read_until_stopped<T: DeserializeOwned>(
    sock: &UnixStream,
    stop: &AtomicBool,
) -> Result<T, FrameError> {
    read_msg(&mut Stoppable { sock, stop })
}

struct Stoppable<'a> {
    sock: &'a UnixStream,
    stop: &'a AtomicBool,
}

impl Read for Stoppable<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err(io::Error::other("the worker was stopped"));
            }
            match self.sock.read(buf) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) => {}
                r => return r,
            }
        }
    }
}

/// Called before `fork`, so none is lost before `wait_for`.
fn block_session_signals() -> libc::sigset_t {
    // SAFETY: sigset operations on a local set, and a mask change of this thread.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for sig in STOP_SIGNALS.into_iter().chain([libc::SIGCHLD]) {
            libc::sigaddset(&mut set, sig);
        }
        libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        set
    }
}

fn unblock(set: &libc::sigset_t) {
    // SAFETY: a mask change of this thread with a set built by `block_session_signals`.
    unsafe { libc::sigprocmask(libc::SIG_UNBLOCK, set, std::ptr::null_mut()) };
}

/// Waits for `child`, passing each stop signal on as SIGTERM. `None` when it can't be reaped.
fn wait_for(child: libc::pid_t, set: &libc::sigset_t) -> Option<c_int> {
    loop {
        let mut status = 0;
        // SAFETY: `status` is a live local.
        let r = unsafe { libc::waitpid(child, &mut status, libc::WNOHANG) };
        if r == child {
            return Some(status);
        }
        if r < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            log::error!("worker: waitpid: {}", std::io::Error::last_os_error());
            return None;
        }
        // SAFETY: `set` holds only blocked signals; no siginfo is asked for.
        let sig = unsafe { libc::sigwaitinfo(set, std::ptr::null_mut()) };
        if STOP_SIGNALS.contains(&sig) {
            // SAFETY: `child` is our unreaped child, so the pid is still its.
            unsafe { libc::kill(child, libc::SIGTERM) };
        }
    }
}

/// Made before `fork`, so the child only makes async-signal-safe calls.
struct Launch {
    path: CString,
    _argv: Vec<CString>,
    argv_ptrs: Vec<*const c_char>,
    _envp: Vec<CString>,
    envp_ptrs: Vec<*const c_char>,
    groups: Vec<libc::gid_t>,
    uid: libc::uid_t,
    gid: libc::gid_t,
    home: CString,
    no_new_privs: bool,
    journal: libc::sockaddr_un,
    journal_header: Vec<u8>,
}

impl Launch {
    fn new(
        account: &PasswdEntry,
        mode: Mode,
        (program, argv): (&str, Vec<&str>),
        env: Vec<(String, String)>,
        groups: Vec<libc::gid_t>,
    ) -> Result<Launch, String> {
        let nul = |what: &str| format!("{what} holds a NUL byte");
        let path_var =
            env.iter().rev().find(|(k, _)| k == "PATH").map_or(SESSION_PATH, |(_, v)| v.as_str());
        let path = find_program(program, path_var)
            .ok_or_else(|| format!("{program} is not on {path_var}"))?;
        let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| nul("program"))?;
        let argv: Vec<CString> = argv
            .into_iter()
            .map(CString::new)
            .collect::<Result<_, _>>()
            .map_err(|_| nul("argv"))?;
        let envp: Vec<CString> =
            env.into_iter().filter_map(|(k, v)| CString::new(format!("{k}={v}")).ok()).collect();
        Ok(Launch {
            path,
            argv_ptrs: pointers(&argv),
            _argv: argv,
            envp_ptrs: pointers(&envp),
            _envp: envp,
            groups,
            uid: account.uid,
            gid: account.gid,
            home: CString::new(account.home.as_os_str().as_bytes()).map_err(|_| nul("home"))?,
            no_new_privs: mode == Mode::Greeter,
            journal: journal_address(),
            journal_header: format!("{JOURNAL_IDENTIFIER}\n\n6\n1\n0\n0\n0\n").into_bytes(),
        })
    }

    /// Becomes the session's program. A failure before its output is set up goes to the worker's
    /// log, a later one to the session's; either exits 1, or 127 when `execve` fails.
    ///
    /// # Safety
    /// Called only in the child right after `fork`.
    #[expect(clippy::disallowed_methods, reason = "libc alone between fork and exec")]
    unsafe fn exec(&self) -> ! {
        // SAFETY: every call is async-signal-safe and every pointer is to data `Launch` made
        // before the fork, which the child's copy of the address space still holds.
        unsafe {
            let mut dfl: libc::sigaction = std::mem::zeroed();
            dfl.sa_sigaction = libc::SIG_DFL;
            for sig in 1..65 {
                libc::sigaction(sig, &dfl, std::ptr::null_mut());
            }
            let mut empty: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut empty);
            libc::sigprocmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut());
            libc::dup2(LOG_FD, 2);

            if let Err(msg) = own_session() {
                child_fails(msg);
            }
            if libc::syscall(libc::SYS_close_range, 3, u32::MAX, 0) < 0 {
                child_fails(b"reprise-login: cannot close the worker's files\n");
            }
            if libc::setgroups(self.groups.len(), self.groups.as_ptr()) < 0
                || libc::setgid(self.gid) < 0
                || libc::setuid(self.uid) < 0
            {
                child_fails(b"reprise-login: cannot drop to the user's ids\n");
            }
            if libc::getuid() != self.uid
                || libc::geteuid() != self.uid
                || libc::getgid() != self.gid
                || libc::getegid() != self.gid
            {
                child_fails(b"reprise-login: the ids did not change\n");
            }
            self.run()
        }
    }

    /// The part of [`Launch::exec`] that runs as the user. Called only in the child, as that is.
    unsafe fn run(&self) -> ! {
        // SAFETY: as in `exec`.
        unsafe {
            // Connected as the user, so journald files the output under the user's uid.
            let out = match self.connect_journal() {
                Some(fd) => fd,
                None => {
                    let msg =
                        b"reprise-login: no journal stream; the session's output is dropped\n";
                    libc::write(2, msg.as_ptr().cast(), msg.len());
                    libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY)
                }
            };
            if out < 0 || libc::dup2(out, 1) < 0 || libc::dup2(out, 2) < 0 {
                child_fails(b"reprise-login: cannot set up the session's output\n");
            }
            if out > 2 {
                libc::close(out);
            }
            // dup2 onto itself keeps FD_CLOEXEC, so clear it on all three.
            for fd in 0..3 {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    child_fails(b"reprise-login: cannot keep the session's stdio open\n");
                }
            }
            if libc::chdir(self.home.as_ptr()) < 0 {
                libc::chdir(c"/".as_ptr());
            }
            if self.no_new_privs && libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0 {
                child_fails(b"reprise-login: cannot set no_new_privs\n");
            }
            libc::execve(self.path.as_ptr(), self.argv_ptrs.as_ptr(), self.envp_ptrs.as_ptr());
            let msg = b"reprise-login: cannot run the session's program\n";
            libc::write(2, msg.as_ptr().cast(), msg.len());
            libc::_exit(127)
        }
    }

    /// A journal stdout stream with the header written, or `None` when journald takes none.
    ///
    /// # Safety
    /// Called only in the child; it makes only async-signal-safe calls.
    unsafe fn connect_journal(&self) -> Option<c_int> {
        // SAFETY: socket, connect, write, shutdown and close are async-signal-safe, and
        // `journal` and `journal_header` were made before the fork.
        unsafe {
            let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
            if fd < 0 {
                return None;
            }
            let addr = (&self.journal as *const libc::sockaddr_un).cast::<libc::sockaddr>();
            let len = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
            let mut ok = libc::connect(fd, addr, len) == 0;
            let mut sent = 0;
            while ok && sent < self.journal_header.len() {
                let rest = &self.journal_header[sent..];
                let n = libc::write(fd, rest.as_ptr().cast(), rest.len());
                ok = n > 0;
                sent += n.max(0) as usize;
            }
            if ok && libc::shutdown(fd, libc::SHUT_RD) == 0 {
                return Some(fd);
            }
            libc::close(fd);
            None
        }
    }
}

/// Ends the child of `fork` with `msg` in its log.
unsafe fn child_fails(msg: &'static [u8]) -> ! {
    // SAFETY: write and _exit are async-signal-safe.
    unsafe {
        libc::write(2, msg.as_ptr().cast(), msg.len());
        libc::_exit(1)
    }
}

/// With no controlling terminal, which would let the child VT_ACTIVATE. Called only right after
/// `fork`.
unsafe fn own_session() -> Result<(), &'static [u8]> {
    // SAFETY: setsid, open and dup2 are async-signal-safe and take no pointer but a literal.
    unsafe {
        if libc::setsid() < 0 {
            return Err(b"reprise-login: setsid failed\n");
        }
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY);
        if null < 0 || libc::dup2(null, 0) < 0 {
            return Err(b"reprise-login: cannot make /dev/null stdin\n");
        }
    }
    Ok(())
}

/// NULL-terminated, for `execve`.
fn pointers(strings: &[CString]) -> Vec<*const c_char> {
    strings.iter().map(|s| s.as_ptr()).chain(std::iter::once(std::ptr::null())).collect()
}

fn journal_address() -> libc::sockaddr_un {
    // SAFETY: `sockaddr_un` is a plain C struct; all zeroes is a valid value.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (dst, src) in addr.sun_path.iter_mut().zip(JOURNAL_STDOUT.as_bytes()) {
        *dst = *src as c_char;
    }
    addr
}

#[cfg(test)]
mod tests;
