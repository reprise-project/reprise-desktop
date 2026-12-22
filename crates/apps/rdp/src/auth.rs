//! Logins: the session user's password, checked by the compositor's PAM conversation helper, a
//! per-address back-off after repeated failures, and a pause of every login after many; or a
//! connection reprise-login logged in.

use crate::intake::Admission;
use ironrdp_server::{
    CredentialDecision, CredentialValidationError, CredentialValidator, Credentials,
};
use log::Level;
use reprisebus::remote::Refusal;
use repriselogin::refusals::Refusals;
use repriselogin::throttle::{self, Attempt, Pause};
use std::fmt::Display;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{IpAddr, SocketAddr};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use tokio::sync::{Notify, watch};
use tokio::time::Instant;
use zeroize::Zeroizing;

/// The `reprise` beside this server (`/usr/local/bin` or `/usr/bin`), whose
/// `--rdp-password-conversation USER` reads the password from stdin and answers in lines.
pub fn helper() -> PathBuf {
    helper_beside(&std::env::current_exe().unwrap_or_default())
}

fn helper_beside(server: &Path) -> PathBuf {
    if server.parent() == Some(Path::new("/usr/local/bin")) {
        PathBuf::from("/usr/local/bin/reprise")
    } else {
        PathBuf::from("/usr/bin/reprise")
    }
}

/// The helper's environment: what PAM modules and their messages read. Everything else is dropped.
const KEPT_ENV: [&str; 5] = ["PATH", "LANG", "LANGUAGE", "LC_ALL", "LC_MESSAGES"];

/// How long the helper has to give its verdict before it is killed and the check fails.
const HELPER_LIMIT: Duration = Duration::from_secs(30);

/// A refused password check answers this long after it started, whatever refused it. The PAM
/// service runs pam_unix with `nodelay`, so a wrong name takes as long as a wrong password.
pub const REFUSE_DELAY: Duration = Duration::from_secs(3);

/// [`throttle::Throttle`] on tokio's clock, so tests with paused time move it, and the refusals
/// before a login it counts, with a wake at the first of them.
#[derive(Default)]
pub struct Throttle(throttle::Throttle, Refusals, Arc<Notify>);

impl Throttle {
    pub fn delay(&self, peer: IpAddr) -> Duration {
        self.0.delay(peer, now())
    }

    pub fn failed(&mut self, peer: IpAddr) -> Attempt {
        self.0.failed(peer, now())
    }

    pub fn succeeded(&mut self, peer: IpAddr, attempt: Attempt) {
        self.0.succeeded(peer, attempt, now())
    }

    /// Whether every login is paused. Logs the start of each pause once.
    pub fn paused(&mut self) -> bool {
        match self.0.paused(now()) {
            Pause::Off => false,
            Pause::Started => {
                log::warn!(
                    "Remote Desktop logins are paused for 10 minutes after repeated failures"
                );
                true
            }
            Pause::Running => true,
        }
    }

    /// Logs a refusal of `peer` before its login at `level`, or counts it as `kind` when one was
    /// logged in full since the last [`Throttle::refusals_report`].
    pub fn refused(
        &mut self,
        level: Level,
        peer: SocketAddr,
        kind: &'static str,
        why: impl Display,
    ) {
        if self.1.log_in_full(kind) {
            log::log!(level, "{peer}: {why}");
            self.2.notify_one();
        }
    }

    /// The refusals counted since the last report.
    pub fn refusals_report(&mut self) -> Option<String> {
        self.1.report()
    }

    #[cfg(test)]
    pub fn failures(&self, peer: IpAddr) -> u32 {
        self.0.failures(peer)
    }
}

fn now() -> std::time::Instant {
    Instant::now().into_std()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Accepted,
    /// The right password, which must be changed at the next login to a new session.
    Expired,
    Rejected,
    /// PAM refused the login and said why, e.g. for an expired account.
    Refused(String),
    /// PAM asked for more than the password, which a remote login cannot answer.
    Prompted,
}

/// The helper's verdict: `= 0`, or `= 12` (`PAM_NEW_AUTHTOK_REQD`, expired) accepts unless a `?`
/// or `??` prompt came first; `E` lines before another code are PAM's reason.
pub fn helper_verdict(lines: &str) -> Verdict {
    let mut verdict = Verdict::Rejected;
    let mut notices = Vec::new();
    for line in lines.lines() {
        if line.starts_with('?') {
            return Verdict::Prompted;
        }
        if let Some(notice) = line.strip_prefix("E ") {
            notices.push(notice);
        }
        if let Some(rc) = line.strip_prefix("= ") {
            verdict = match rc {
                "0" => Verdict::Accepted,
                "12" => Verdict::Expired,
                _ if notices.is_empty() => Verdict::Rejected,
                _ => Verdict::Refused(notices.join(" ")),
            };
        }
    }
    verdict
}

/// One connection's login, followed while it runs.
pub trait Login: CredentialValidator + Send + Sync + 'static {
    /// Resolves once this connection has logged in.
    fn logged_in(&self) -> impl Future<Output = ()>;
    /// Whether this connection has logged in.
    fn accepted(&self) -> bool;
    /// Whether this connection has logged in, once no check is in flight.
    fn settled(&self) -> impl Future<Output = bool>;
    /// Logs a refusal of `peer` before its login, as [`Throttle::refused`] does.
    fn refused(&self, level: Level, peer: SocketAddr, _kind: &'static str, why: impl Display) {
        log::log!(level, "{peer}: {why}");
    }
    /// The connection's login time ran out; a throttled login whose password was never checked
    /// counts it as a failure.
    fn expired(&self) {}
    /// Why the last login this connection tried was refused.
    fn refusal(&self) -> Option<Refusal> {
        None
    }
}

/// Makes the login of each new connection.
pub trait Logins {
    type Check: Login;
    /// `peer`'s login as `admission` asks.
    fn check(&self, peer: SocketAddr, admission: Admission) -> Arc<Self::Check>;
    /// How long connections from `peer` are still refused after failed logins.
    fn backoff(&self, peer: IpAddr) -> Duration;
    /// Whether every login is paused, so new connections are refused.
    fn paused(&self) -> bool {
        false
    }
    /// Logs a refusal of `peer` before its login, as [`Throttle::refused`] does.
    fn refused(&self, level: Level, peer: SocketAddr, _kind: &'static str, why: impl Display) {
        log::log!(level, "{peer}: {why}");
    }
    /// The refusals held back since the last report, taken
    /// [`repriselogin::refusals::REPORT_EVERY`] after [`Logins::first_refusal`].
    fn refusals_report(&self) -> Option<String> {
        None
    }
    /// Ends at the first refusal logged since the last report.
    fn first_refusal(&self) -> impl Future<Output = ()> {
        std::future::pending()
    }
}

/// The session user's password, with one [`Throttle`] for every connection.
pub struct PasswordLogins {
    user: String,
    helper: PathBuf,
    throttle: Arc<Mutex<Throttle>>,
}

impl PasswordLogins {
    pub fn new(user: String) -> PasswordLogins {
        PasswordLogins {
            user,
            helper: helper(),
            throttle: Arc::default(),
        }
    }

    #[cfg(test)]
    pub fn sharing(user: String, throttle: Arc<Mutex<Throttle>>) -> PasswordLogins {
        PasswordLogins {
            throttle,
            ..PasswordLogins::new(user)
        }
    }
}

impl Logins for PasswordLogins {
    type Check = PasswordCheck;

    fn check(&self, peer: SocketAddr, _: Admission) -> Arc<PasswordCheck> {
        let check =
            PasswordCheck::new(self.user.clone(), &self.helper, peer, self.throttle.clone());
        Arc::new(check)
    }

    fn backoff(&self, peer: IpAddr) -> Duration {
        self.throttle.lock().unwrap().delay(peer)
    }

    fn paused(&self) -> bool {
        self.throttle.lock().unwrap().paused()
    }

    fn refused(&self, level: Level, peer: SocketAddr, kind: &'static str, why: impl Display) {
        self.throttle
            .lock()
            .unwrap()
            .refused(level, peer, kind, why);
    }

    fn refusals_report(&self) -> Option<String> {
        self.throttle.lock().unwrap().refusals_report()
    }

    async fn first_refusal(&self) {
        let first = self.throttle.lock().unwrap().2.clone();
        first.notified().await;
    }
}

/// One connection's login check: only the session user, with their password.
pub struct PasswordCheck {
    user: String,
    helper: PathBuf,
    peer: SocketAddr,
    throttle: Arc<Mutex<Throttle>>,
    login: watch::Sender<Stage>,
    /// A password check has started, and counted.
    checked: AtomicBool,
    refusal: Mutex<Option<Refusal>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Waiting,
    Checking,
    Accepted,
}

/// Marks a check in flight until dropped, including when the check is cancelled.
struct InFlight<'a>(&'a watch::Sender<Stage>);

impl<'a> InFlight<'a> {
    fn start(login: &'a watch::Sender<Stage>) -> Self {
        login.send_replace(Stage::Checking);
        InFlight(login)
    }
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.send_if_modified(|l| {
            let checking = *l == Stage::Checking;
            if checking {
                *l = Stage::Waiting;
            }
            checking
        });
    }
}

impl PasswordCheck {
    /// `helper` is [`helper()`] outside tests.
    pub fn new(
        user: String,
        helper: &Path,
        peer: SocketAddr,
        throttle: Arc<Mutex<Throttle>>,
    ) -> Self {
        PasswordCheck {
            user,
            helper: helper.to_path_buf(),
            peer,
            throttle,
            login: watch::Sender::new(Stage::Waiting),
            checked: AtomicBool::new(false),
            refusal: Mutex::new(None),
        }
    }

    fn delay(&self) -> Duration {
        self.throttle.lock().unwrap().delay(self.peer.ip())
    }

    fn refuse(&self, why: Refusal) {
        *self.refusal.lock().unwrap() = Some(why);
    }

    async fn check(&self, credentials: &Credentials) -> io::Result<bool> {
        let peer = self.peer;
        self.checked.store(true, Ordering::Relaxed);
        let attempt = self.throttle.lock().unwrap().failed(peer.ip());
        // The typed name stays out of the log: it may be a password typed into the name field.
        if repriselogin::account_name(&credentials.username) != self.user {
            let why = format_args!(
                "refused a login as another user; only {} can log in",
                self.user
            );
            self.refused(Level::Warn, peer, "another user", why);
            self.refuse(Refusal::OtherUser);
            return Ok(false);
        }
        if credentials.password.is_empty() {
            self.refused(
                Level::Warn,
                peer,
                "no password",
                format_args!(
                    "refused {}: the client sent no password; a client on TLS security must send it with the logon (an .rdp file with a saved password)",
                    self.user
                ),
            );
            self.refuse(Refusal::NoPassword);
            return Ok(false);
        }
        if credentials.password.contains('\n') {
            self.refused(
                Level::Warn,
                peer,
                "line break",
                "refused a password with a line break",
            );
            self.refuse(Refusal::WrongPassword);
            return Ok(false);
        }
        let mut line = Zeroizing::new(Vec::with_capacity(credentials.password.len() + 1));
        line.extend_from_slice(credentials.password.as_bytes());
        line.push(b'\n');
        let helper = self.helper.clone();
        let user = self.user.clone();
        let verdict =
            tokio::task::spawn_blocking(move || converse(&helper, &user, &line, HELPER_LIMIT))
                .await
                .map_err(io::Error::other)??;
        match verdict {
            Verdict::Accepted | Verdict::Expired => {
                if verdict == Verdict::Expired {
                    log::info!(
                        "{peer}: {}'s password has expired; logged in to the running session",
                        self.user
                    );
                }
                self.throttle.lock().unwrap().succeeded(peer.ip(), attempt);
                return Ok(true);
            }
            Verdict::Rejected => {
                log::warn!("{peer}: wrong password for {}", self.user);
                self.refuse(Refusal::WrongPassword);
            }
            Verdict::Refused(why) => {
                log::warn!("{peer}: refused {}: {why}", self.user);
                self.refuse(Refusal::NotAllowed);
            }
            Verdict::Prompted => {
                log::warn!(
                    "{peer}: refused {}: PAM asks for more than the password",
                    self.user
                );
                self.refuse(Refusal::NotAllowed);
            }
        }
        Ok(false)
    }
}

impl Login for PasswordCheck {
    async fn logged_in(&self) {
        let _ = (self.login.subscribe())
            .wait_for(|l| *l == Stage::Accepted)
            .await;
    }

    fn accepted(&self) -> bool {
        *self.login.borrow() == Stage::Accepted
    }

    async fn settled(&self) -> bool {
        let mut login = self.login.subscribe();
        login
            .wait_for(|l| *l != Stage::Checking)
            .await
            .is_ok_and(|l| *l == Stage::Accepted)
    }

    fn refused(&self, level: Level, peer: SocketAddr, kind: &'static str, why: impl Display) {
        self.throttle
            .lock()
            .unwrap()
            .refused(level, peer, kind, why);
    }

    fn refusal(&self) -> Option<Refusal> {
        *self.refusal.lock().unwrap()
    }

    /// A pause counts nothing: no login is checked during one, so its end stays put.
    fn expired(&self) {
        let mut throttle = self.throttle.lock().unwrap();
        if self.checked.load(Ordering::Relaxed) || throttle.paused() {
            return;
        }
        throttle.failed(self.peer.ip());
        throttle.paused();
    }
}

/// Run the helper with `line` (the password and a newline) on its stdin. A further prompt gets
/// EOF, which fails the conversation, and a helper still running after `limit` is killed.
fn converse(helper: &Path, user: &str, line: &[u8], limit: Duration) -> io::Result<Verdict> {
    let mut child = Command::new(helper)
        .arg("--rdp-password-conversation")
        .arg(user)
        .env_clear()
        .envs(
            KEPT_ENV
                .iter()
                .filter_map(|k| Some((k, std::env::var_os(k)?))),
        )
        // Otherwise the helper moves its stdout, which carries the verdict, onto a journal stream.
        .env("REPRISE_LOG_STDERR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // Its own group, so the watchdog also kills a PAM module's child that holds stdout open.
        .process_group(0)
        .spawn()?;
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
    // Only this thread reaps the child, after the watchdog ends, so a kill never hits a reused pid.
    let child = Arc::new(Mutex::new(child));
    let (answered, answer) = mpsc::channel::<()>();
    let watchdog = std::thread::spawn({
        let child = child.clone();
        move || {
            let late = answer.recv_timeout(limit) == Err(mpsc::RecvTimeoutError::Timeout);
            if late {
                let pid = child.lock().unwrap().id() as libc::pid_t;
                // SAFETY: killpg takes no pointers; the group's leader is unreaped until we return.
                unsafe { libc::killpg(pid, libc::SIGKILL) };
            }
            late
        }
    });
    if let Some(s) = stdin.as_mut() {
        s.write_all(line)?;
    }
    let mut out = String::new();
    let mut ended = false;
    for l in BufReader::new(stdout).lines() {
        let l = l?;
        if l.starts_with('?') {
            stdin = None;
        }
        ended |= l.starts_with("= ");
        out.push_str(&l);
        out.push('\n');
    }
    drop(stdin);
    drop(answered);
    let late = watchdog.join().unwrap_or(false);
    let status = child.lock().unwrap().wait()?;
    if late {
        return Err(io::Error::other(format!(
            "{} gave no verdict within {limit:?}",
            helper.display()
        )));
    }
    if !ended {
        return Err(io::Error::other(format!(
            "{} gave no verdict ({status})",
            helper.display()
        )));
    }
    Ok(helper_verdict(&out))
}

#[async_trait::async_trait]
impl CredentialValidator for PasswordCheck {
    async fn validate(
        &self,
        credentials: &Credentials,
    ) -> Result<CredentialDecision, CredentialValidationError> {
        let _in_flight = InFlight::start(&self.login);
        // Another connection from this address may have failed since this one was let in.
        let backoff = self.delay();
        if !backoff.is_zero() {
            let why = format_args!(
                "refused; {} s of back-off left",
                backoff.as_secs_f32().ceil()
            );
            self.refused(Level::Info, self.peer, "backed off", why);
            self.refuse(Refusal::BackedOff);
            return Ok(CredentialDecision::Reject);
        }
        if self.throttle.lock().unwrap().paused() {
            self.refused(
                Level::Info,
                self.peer,
                "paused",
                "refused; logins are paused",
            );
            self.refuse(Refusal::Paused);
            return Ok(CredentialDecision::Reject);
        }
        let started = Instant::now();
        let checked = self.check(credentials).await;
        if let Ok(true) = checked {
            self.login.send_replace(Stage::Accepted);
            log::info!("{}: logged in as {}", self.peer, self.user);
            return Ok(CredentialDecision::Accept);
        }
        tokio::time::sleep_until(started + REFUSE_DELAY).await;
        // Logs a pause this failure starts.
        self.throttle.lock().unwrap().paused();
        match checked {
            Ok(_) => Ok(CredentialDecision::Reject),
            Err(e) => {
                log::error!("{}: cannot check the password: {e}", self.peer);
                Err(CredentialValidationError::new(e))
            }
        }
    }
}

/// Connections reprise-login handed over, for the session user only.
pub struct HandedOverLogins {
    user: String,
}

impl HandedOverLogins {
    pub fn new(user: String) -> HandedOverLogins {
        HandedOverLogins { user }
    }
}

impl Logins for HandedOverLogins {
    type Check = HandedOverCheck;

    fn check(&self, peer: SocketAddr, admission: Admission) -> Arc<HandedOverCheck> {
        let admitted = match admission {
            Admission::HandedOver { user } if user == self.user => true,
            Admission::HandedOver { user } => {
                log::warn!(
                    "{peer}: refused a hand-over for {user:?}; only {} can log in",
                    self.user
                );
                false
            }
            Admission::Password => {
                log::warn!("{peer}: refused; this server takes only hand-overs");
                false
            }
        };
        let check = HandedOverCheck {
            peer,
            user: self.user.clone(),
            admitted,
            logged_in: watch::Sender::new(false),
        };
        Arc::new(check)
    }

    fn backoff(&self, _: IpAddr) -> Duration {
        Duration::ZERO
    }
}

/// A hand-over's login, accepted once the replayed exchange reaches its credential check. That
/// check sees the session's account name with an empty password, since the password never reaches
/// this server. A login server from before an upgrade may still send `DOMAIN\user` or `user@host`.
pub struct HandedOverCheck {
    peer: SocketAddr,
    user: String,
    /// The hand-over named the session user.
    admitted: bool,
    logged_in: watch::Sender<bool>,
}

impl Login for HandedOverCheck {
    async fn logged_in(&self) {
        let _ = self.logged_in.subscribe().wait_for(|l| *l).await;
    }

    fn accepted(&self) -> bool {
        *self.logged_in.borrow()
    }

    async fn settled(&self) -> bool {
        self.accepted()
    }
}

#[async_trait::async_trait]
impl CredentialValidator for HandedOverCheck {
    async fn validate(
        &self,
        credentials: &Credentials,
    ) -> Result<CredentialDecision, CredentialValidationError> {
        let ok = self.admitted
            && repriselogin::account_name(&credentials.username) == self.user
            && credentials.password.is_empty();
        if !ok {
            return Ok(CredentialDecision::Reject);
        }
        log::info!("{}: logged in as {}, handed over", self.peer, self.user);
        self.logged_in.send_replace(true);
        Ok(CredentialDecision::Accept)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use repriselogin::throttle::{FREE_FAILURES, PAUSE, PAUSE_AFTER};

    #[tokio::test(start_paused = true)]
    async fn a_refusal_starts_the_wait_for_a_report_and_a_quiet_server_starts_none() {
        let throttle = Arc::<Mutex<Throttle>>::default();
        let logins = PasswordLogins::sharing("alice".into(), throttle);
        let started = || async {
            let first = logins.first_refusal();
            (tokio::time::timeout(Duration::from_secs(600), first).await).is_ok()
        };
        assert!(!started().await, "no refusal");
        let peer = SocketAddr::from(([192, 0, 2, 1], 40000));
        for _ in 0..2 {
            logins.refused(Level::Info, peer, "full", "closed");
        }
        assert!(started().await);
        assert!(!started().await, "the second waits for the same report");
        assert!(logins.refusals_report().is_some());
        logins.refused(Level::Info, peer, "full", "closed");
        assert!(started().await, "the first after the report");
    }

    #[test]
    fn the_helper_is_the_reprise_beside_the_server() {
        let helper = |server: &str| helper_beside(Path::new(server));
        assert_eq!(
            helper("/usr/local/bin/reprise-rdp"),
            Path::new("/usr/local/bin/reprise")
        );
        for server in [
            "/usr/bin/reprise-rdp",
            "/home/x/target/debug/reprise-rdp",
            "",
        ] {
            assert_eq!(helper(server), Path::new("/usr/bin/reprise"), "{server:?}");
        }
    }
    use std::net::Ipv4Addr;
    use std::os::unix::fs::PermissionsExt;

    const A: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));

    /// Serialises writing a helper script with spawning one: a fork while another script is still
    /// open for writing makes its exec fail with ETXTBSY.
    pub(crate) static SCRIPTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[test]
    fn the_helper_lines_give_the_verdict() {
        assert_eq!(helper_verdict("= 0\n"), Verdict::Accepted);
        assert_eq!(helper_verdict("= 7\n"), Verdict::Rejected);
        assert_eq!(helper_verdict("= 12\n"), Verdict::Expired);
        assert_eq!(
            helper_verdict("E Your account has expired.\nE Ask the admin.\n= 7\n"),
            Verdict::Refused("Your account has expired. Ask the admin.".into())
        );
        assert_eq!(helper_verdict("? Verification code:\n"), Verdict::Prompted);
        assert_eq!(
            helper_verdict("? Verification code:\n= 0\n"),
            Verdict::Prompted
        );
        assert_eq!(helper_verdict(""), Verdict::Rejected);
    }

    /// An executable `helper` in `dir` running `body` under sh. Hold [`SCRIPTS`] from writing it
    /// until it has run.
    pub(crate) fn script(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("helper");
        std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// A helper that records its arguments and two variables in `args` and accepts the password
    /// `secret`.
    fn helper(dir: &Path) -> PathBuf {
        script(
            dir,
            &format!(
                "echo \"$@ $REPRISE_LOG_STDERR ${{HOME:-no-home}}\" > '{}'\nread -r pw\n[ \"$pw\" = secret ] && echo '= 0' || echo '= 7'\n",
                dir.join("args").display()
            ),
        )
    }

    /// A helper that creates `started` in `dir`, then rejects the password after 300 ms.
    pub(crate) fn slow_helper(dir: &Path) -> PathBuf {
        script(
            dir,
            &format!(
                "read -r pw\ntouch '{}'\nsleep 0.3\necho '= 7'\n",
                dir.join("started").display()
            ),
        )
    }

    /// Resolves once `slow_helper` in `dir` has started.
    pub(crate) async fn started(dir: &Path) {
        while !dir.join("started").exists() {
            tokio::task::yield_now().await;
        }
    }

    pub(crate) fn credentials(username: &str, password: &str) -> Credentials {
        Credentials {
            username: username.into(),
            password: password.into(),
            domain: None,
        }
    }

    async fn validate(dir: &Path, username: &str, password: &str) -> CredentialDecision {
        validate_from(dir, &Arc::default(), username, password).await
    }

    async fn validate_from(
        dir: &Path,
        throttle: &Arc<Mutex<Throttle>>,
        username: &str,
        password: &str,
    ) -> CredentialDecision {
        let _scripts = SCRIPTS.lock().await;
        let check = PasswordCheck::new(
            "alice".into(),
            &helper(dir),
            SocketAddr::new(A, 50000),
            throttle.clone(),
        );
        let decision = check
            .validate(&credentials(username, password))
            .await
            .unwrap();
        assert_eq!(check.accepted(), decision == CredentialDecision::Accept);
        decision
    }

    #[tokio::test(start_paused = true)]
    async fn another_user_is_rejected_without_the_helper() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            validate(dir.path(), "root", "secret").await,
            CredentialDecision::Reject
        );
        assert!(!dir.path().join("args").exists(), "the helper must not run");
    }

    #[tokio::test(start_paused = true)]
    async fn an_empty_password_is_refused_without_the_helper_and_named() {
        crate::listen::tests::capture_log();
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            validate(dir.path(), "alice", "").await,
            CredentialDecision::Reject
        );
        assert!(!dir.path().join("args").exists(), "the helper must not run");
        assert!(crate::listen::tests::logged_containing("sent no password"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_user_name_stays_out_of_the_log() {
        crate::listen::tests::capture_log();
        let dir = tempfile::tempdir().unwrap();
        let typed = "hunter2-typed-as-a-name";
        assert_eq!(
            validate(dir.path(), typed, "secret").await,
            CredentialDecision::Reject
        );
        assert!(crate::listen::tests::logged(
            "192.0.2.1:50000: refused a login as another user; only alice can log in"
        ));
        assert!(!crate::listen::tests::logged_containing(typed));
    }

    #[tokio::test(start_paused = true)]
    async fn the_user_name_is_case_sensitive() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            validate(dir.path(), "Alice", "secret").await,
            CredentialDecision::Reject
        );
        assert!(!dir.path().join("args").exists(), "the helper must not run");
    }

    #[tokio::test]
    async fn a_domain_prefix_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            validate(dir.path(), "WORK\\alice", "secret").await,
            CredentialDecision::Accept
        );
        let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
        assert_eq!(args, "--rdp-password-conversation alice 1 no-home\n");
    }

    #[tokio::test(start_paused = true)]
    async fn a_helper_without_a_verdict_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let _scripts = SCRIPTS.lock().await;
        let path = dir.path().join("helper");
        std::fs::write(&path, "#!/bin/sh\nexit 2\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let throttle = Arc::<Mutex<Throttle>>::default();
        let check = PasswordCheck::new(
            "alice".into(),
            &path,
            SocketAddr::new(A, 50000),
            throttle.clone(),
        );
        let started = Instant::now();
        assert!(
            check
                .validate(&credentials("alice", "secret"))
                .await
                .is_err()
        );
        assert_eq!(
            started.elapsed(),
            REFUSE_DELAY,
            "answered like a wrong password"
        );
        assert_eq!(
            throttle.lock().unwrap().failures(A),
            1,
            "counted like a wrong password"
        );
    }

    #[test]
    fn a_helper_that_hangs_is_killed_and_fails_the_check() {
        let dir = tempfile::tempdir().unwrap();
        let _scripts = SCRIPTS.blocking_lock();
        let path = script(dir.path(), "read -r pw\nexec sleep 60\n");
        let started = std::time::Instant::now();
        let e = converse(&path, "alice", b"secret\n", Duration::from_millis(200)).unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "killed, not waited for"
        );
        assert!(
            e.to_string().ends_with("gave no verdict within 200ms"),
            "{e}"
        );
    }

    #[test]
    fn a_hung_helper_s_child_holding_stdout_is_killed_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let _scripts = SCRIPTS.blocking_lock();
        let path = script(dir.path(), "read -r pw\nsleep 60 &\nexec sleep 60\n");
        let started = std::time::Instant::now();
        let e = converse(&path, "alice", b"secret\n", Duration::from_millis(200)).unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the background sleep is killed too"
        );
        assert!(
            e.to_string().ends_with("gave no verdict within 200ms"),
            "{e}"
        );
    }

    #[tokio::test]
    async fn a_password_that_must_be_changed_logs_in_to_the_running_session() {
        crate::listen::tests::capture_log();
        let dir = tempfile::tempdir().unwrap();
        let _scripts = SCRIPTS.lock().await;
        let path = script(dir.path(), "read -r pw\necho '= 12'\n");
        let throttle = Arc::<Mutex<Throttle>>::default();
        let check = PasswordCheck::new(
            "alice".into(),
            &path,
            SocketAddr::new(A, 50000),
            throttle.clone(),
        );
        let decision = check
            .validate(&credentials("alice", "secret"))
            .await
            .unwrap();
        assert_eq!(decision, CredentialDecision::Accept);
        assert_eq!(throttle.lock().unwrap().failures(A), 0, "not a failure");
        assert!(crate::listen::tests::logged(
            "192.0.2.1:50000: alice's password has expired; logged in to the running session"
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn an_account_pam_refuses_logs_pams_reason() {
        crate::listen::tests::capture_log();
        let dir = tempfile::tempdir().unwrap();
        let _scripts = SCRIPTS.lock().await;
        let path = script(
            dir.path(),
            "read -r pw\necho 'E Your account has expired.'\necho '= 7'\n",
        );
        let check = PasswordCheck::new(
            "alice".into(),
            &path,
            SocketAddr::new(A, 50000),
            Arc::default(),
        );
        let decision = check
            .validate(&credentials("alice", "secret"))
            .await
            .unwrap();
        assert_eq!(decision, CredentialDecision::Reject);
        assert!(crate::listen::tests::logged(
            "192.0.2.1:50000: refused alice: Your account has expired."
        ));
    }

    async fn refusal_of(
        dir: &Path,
        throttle: &Arc<Mutex<Throttle>>,
        username: &str,
        password: &str,
    ) -> Option<Refusal> {
        let _scripts = SCRIPTS.lock().await;
        let peer = SocketAddr::new(A, 50000);
        let check = PasswordCheck::new("alice".into(), &helper(dir), peer, throttle.clone());
        check
            .validate(&credentials(username, password))
            .await
            .unwrap();
        check.refusal()
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_login_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let (dir, fresh) = (dir.path(), Arc::default);
        assert_eq!(refusal_of(dir, &fresh(), "alice", "secret").await, None);
        let wrong = refusal_of(dir, &fresh(), "alice", "guess").await;
        assert_eq!(wrong, Some(Refusal::WrongPassword));
        let other = refusal_of(dir, &fresh(), "root", "secret").await;
        assert_eq!(other, Some(Refusal::OtherUser));
        let empty = refusal_of(dir, &fresh(), "alice", "").await;
        assert_eq!(empty, Some(Refusal::NoPassword));
        let throttle = fresh();
        for _ in 0..FREE_FAILURES + 1 {
            throttle.lock().unwrap().failed(A);
        }
        let waiting = refusal_of(dir, &throttle, "alice", "secret").await;
        assert_eq!(waiting, Some(Refusal::BackedOff));
    }

    #[tokio::test(start_paused = true)]
    async fn a_wrong_password_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            validate(dir.path(), "alice", "guess").await,
            CredentialDecision::Reject
        );
    }

    #[tokio::test]
    async fn a_check_cut_short_still_counts() {
        let dir = tempfile::tempdir().unwrap();
        let _scripts = SCRIPTS.lock().await;
        let throttle = Arc::<Mutex<Throttle>>::default();
        let check = PasswordCheck::new(
            "alice".into(),
            &slow_helper(dir.path()),
            SocketAddr::new(A, 50000),
            throttle.clone(),
        );
        let guess = credentials("alice", "guess");
        tokio::select! {
            _ = check.validate(&guess) => panic!("the helper takes 300 ms"),
            () = started(dir.path()) => {}
        }
        assert_eq!(throttle.lock().unwrap().failures(A), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn an_address_in_back_off_is_rejected_at_once_without_the_helper() {
        let dir = tempfile::tempdir().unwrap();
        let throttle = Arc::<Mutex<Throttle>>::default();
        for _ in 0..FREE_FAILURES + 1 {
            throttle.lock().unwrap().failed(A);
        }
        let started = Instant::now();
        assert_eq!(
            validate_from(dir.path(), &throttle, "alice", "secret").await,
            CredentialDecision::Reject
        );
        assert_eq!(started.elapsed(), Duration::ZERO, "no wait is served");
        assert!(!dir.path().join("args").exists(), "the helper must not run");
        assert_eq!(
            throttle.lock().unwrap().failures(A),
            4,
            "no failure is added"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_wrong_name_is_refused_as_late_as_a_wrong_password_and_counts() {
        let dir = tempfile::tempdir().unwrap();
        let throttle = Arc::<Mutex<Throttle>>::default();
        for (name, password) in [
            ("root", "secret"),
            ("alice", "a\nb"),
            ("alice", ""),
            ("alice", "guess"),
        ] {
            let started = Instant::now();
            assert_eq!(
                validate_from(dir.path(), &throttle, name, password).await,
                CredentialDecision::Reject
            );
            assert_eq!(started.elapsed(), REFUSE_DELAY, "{name} {password:?}");
        }
        assert_eq!(throttle.lock().unwrap().failures(A), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn an_expiry_counts_only_unchecked_and_outside_a_pause() {
        let dir = tempfile::tempdir().unwrap();
        let throttle = Arc::<Mutex<Throttle>>::default();
        let _scripts = SCRIPTS.lock().await;
        let new_check = || {
            PasswordCheck::new(
                "alice".into(),
                &helper(dir.path()),
                SocketAddr::new(A, 50000),
                throttle.clone(),
            )
        };
        let failures = || throttle.lock().unwrap().failures(A);
        new_check().expired();
        assert_eq!(failures(), 1, "an expiry with no check counts");
        let checked = new_check();
        let refused = checked.validate(&credentials("alice", "guess")).await;
        assert_eq!(refused.unwrap(), CredentialDecision::Reject);
        checked.expired();
        assert_eq!(failures(), 2, "a checked login counts once");
        let idle = new_check();
        spread_failures(&throttle, PAUSE_AFTER);
        idle.expired();
        assert_eq!(failures(), 2, "nothing counts during a pause");
    }

    #[test]
    fn pam_unix_adds_no_delay_of_its_own() {
        let service = include_str!("../../../../data/pam.d/reprise-rdp");
        let auth: Vec<_> = (service.lines())
            .filter(|l| l.starts_with("auth") && l.contains("pam_unix.so"))
            .collect();
        assert_eq!(auth.len(), 1, "{service}");
        assert!(auth[0].ends_with("pam_unix.so nodelay"), "{}", auth[0]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failure_that_starts_a_back_off_does_not_wait_it_out() {
        let dir = tempfile::tempdir().unwrap();
        let throttle = Arc::<Mutex<Throttle>>::default();
        for _ in 0..FREE_FAILURES {
            throttle.lock().unwrap().failed(A);
        }
        let started = Instant::now();
        assert_eq!(
            validate_from(dir.path(), &throttle, "alice", "guess").await,
            CredentialDecision::Reject
        );
        assert_eq!(started.elapsed(), REFUSE_DELAY, "the back-off is not added");
        assert_eq!(throttle.lock().unwrap().failures(A), FREE_FAILURES + 1);
    }

    /// `PAUSE_AFTER` failures, each from its own address.
    fn spread_failures(throttle: &Arc<Mutex<Throttle>>, n: usize) {
        let mut t = throttle.lock().unwrap();
        for i in 0..n {
            t.failed(IpAddr::V4(Ipv4Addr::new(198, 51, 100, i as u8)));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_eleventh_login_in_10_minutes_is_refused_without_the_helper() {
        crate::listen::tests::capture_log();
        let dir = tempfile::tempdir().unwrap();
        let throttle = Arc::<Mutex<Throttle>>::default();
        spread_failures(&throttle, PAUSE_AFTER);
        assert_eq!(
            validate_from(dir.path(), &throttle, "alice", "secret").await,
            CredentialDecision::Reject
        );
        assert!(!dir.path().join("args").exists(), "the helper must not run");
        assert!(crate::listen::tests::logged(
            "Remote Desktop logins are paused for 10 minutes after repeated failures"
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn logins_work_again_10_minutes_after_the_pause_starts() {
        let dir = tempfile::tempdir().unwrap();
        let throttle = Arc::<Mutex<Throttle>>::default();
        spread_failures(&throttle, PAUSE_AFTER);
        tokio::time::advance(PAUSE - Duration::from_secs(1)).await;
        assert_eq!(
            validate_from(dir.path(), &throttle, "alice", "secret").await,
            CredentialDecision::Reject
        );
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(
            validate_from(dir.path(), &throttle, "alice", "secret").await,
            CredentialDecision::Accept
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_success_keeps_the_failures_of_other_logins() {
        let dir = tempfile::tempdir().unwrap();
        let throttle = Arc::<Mutex<Throttle>>::default();
        spread_failures(&throttle, PAUSE_AFTER - 1);
        assert_eq!(
            validate_from(dir.path(), &throttle, "alice", "secret").await,
            CredentialDecision::Accept
        );
        assert!(
            !throttle.lock().unwrap().paused(),
            "a success is no failure"
        );
        throttle
            .lock()
            .unwrap()
            .failed(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 1)));
        assert!(throttle.lock().unwrap().paused());
    }
    const B: SocketAddr = SocketAddr::new(A, 50000);

    async fn decide(check: &HandedOverCheck, username: &str, password: &str) -> CredentialDecision {
        check
            .validate(&credentials(username, password))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_handed_over_login_is_accepted_at_its_replayed_check_for_the_session_user() {
        let logins = HandedOverLogins::new("anna".into());
        let admission = Admission::HandedOver {
            user: "anna".into(),
        };
        let check = logins.check(B, admission);
        assert_eq!(logins.backoff(A), Duration::ZERO);
        assert!(!check.accepted(), "not before the replay reaches its check");
        assert!(!check.settled().await);
        assert_eq!(decide(&check, "bert", "").await, CredentialDecision::Reject);
        assert!(!check.accepted(), "nor after a refused one");
        assert_eq!(decide(&check, "anna", "").await, CredentialDecision::Accept);
        tokio::time::timeout(Duration::ZERO, check.logged_in())
            .await
            .expect("logged in at the check");
        assert!(check.accepted());
        assert!(check.settled().await);
        assert_eq!(
            decide(&check, "DOM\\anna", "").await,
            CredentialDecision::Accept
        );
        assert_eq!(decide(&check, "bert", "").await, CredentialDecision::Reject);
        assert_eq!(
            decide(&check, "anna", "x").await,
            CredentialDecision::Reject
        );
    }

    #[tokio::test]
    async fn a_hand_over_takes_the_session_user_in_upn_form() {
        let logins = HandedOverLogins::new("anna".into());
        let admission = Admission::HandedOver {
            user: "anna".into(),
        };
        let check = logins.check(B, admission);
        for other in ["bert@host", "@host", "annabel@host"] {
            assert_eq!(
                decide(&check, other, "").await,
                CredentialDecision::Reject,
                "{other}"
            );
        }
        for upn in ["anna@host", "anna@"] {
            assert_eq!(
                decide(&check, upn, "").await,
                CredentialDecision::Accept,
                "{upn}: the front logs it on as anna"
            );
        }
    }

    #[tokio::test]
    async fn a_hand_over_for_another_user_or_a_password_login_is_refused() {
        let logins = HandedOverLogins::new("anna".into());
        let other = Admission::HandedOver {
            user: "bert".into(),
        };
        for admission in [other, Admission::Password] {
            let check = logins.check(B, admission.clone());
            assert!(!check.accepted(), "{admission:?}");
            assert!(!check.settled().await, "{admission:?}");
            assert!(
                tokio::time::timeout(Duration::from_millis(50), check.logged_in())
                    .await
                    .is_err(),
                "{admission:?} never logs in"
            );
            assert_eq!(decide(&check, "anna", "").await, CredentialDecision::Reject);
        }
    }
}
