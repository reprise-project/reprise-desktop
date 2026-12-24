//! reprise-polkit's record of dismissed password prompts, on the session bus under one [`name`]
//! per logind session. A service behind polkit answers the same error for a dismissed prompt and
//! a refused password; a program asks here which one it was, and [`withdraw`]s the prompts it
//! stopped waiting for.
//! [`allowed_without_prompt`] and [`allowed_without_password`] ask polkit itself whether an action
//! needs a password, [`may_ask`] whether a password would allow it, [`keeps_password`] whether
//! polkit keeps one, [`authorize`] prompts for it, and [`is_admin`] says whose password it asks for.

use std::collections::HashMap;
use std::time::Duration;

use zbus::Variant;

use crate::within;

pub const PATH: &str = "/reprise/polkit/Dismissals";
pub const INTERFACE: &str = "reprise.polkit.Dismissals";

/// The session bus name of the reprise-polkit serving logind session `session`. None for an id
/// with a byte other than a letter or digit, which logind never gives.
pub fn name(session: &str) -> Option<String> {
    session_id(session).then(|| format!("reprise.polkit.session{session}"))
}

/// Whether `session` has the form of a logind session id, so it can end a bus name.
pub(crate) fn session_id(session: &str) -> bool {
    !session.is_empty() && session.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The logind session polkitd judges a process by, and whose agent shows its prompts: the session
/// its `cgroup` listing is in, else its user's display session from logind's user `record`.
pub fn judged_session<'a>(cgroup: &'a str, record: &'a str) -> Option<&'a str> {
    crate::logind::session_of_cgroup(cgroup).or_else(|| crate::logind::display_of_user(record))
}

/// [`judged_session`] of this process.
pub fn own_judged_session() -> Option<String> {
    let (cgroup, record) = (
        crate::logind::own_cgroup(),
        crate::logind::own_user_record(),
    );
    judged_session(&cgroup, &record).map(String::from)
}

/// [`name`] of the agent polkitd sends the prompts of the process with these files to.
fn agent_name(cgroup: &str, record: &str) -> Option<String> {
    judged_session(cgroup, record).and_then(name)
}

/// The first unique name in agent name `name`'s queue, its owner first, that runs outside a
/// sandbox: Flatpak lets an app with that id own the name ahead of reprise-polkit.
pub async fn host_owner(conn: &zbus::Connection, name: &str) -> Option<String> {
    host_owner_by(conn, name, async |peer| {
        crate::peer::sandboxed(conn, peer).await
    })
    .await
}

async fn host_owner_by(
    conn: &zbus::Connection,
    name: &str,
    sandboxed: impl AsyncFn(&str) -> bool,
) -> Option<String> {
    let dbus = zbus::fdo::DBusProxy::new(conn).await.ok()?;
    let name = zbus::names::WellKnownName::try_from(name).ok()?;
    for peer in dbus.list_queued_owners(name).await.ok()? {
        if !sandboxed(peer.as_str()).await {
            return Some(peer.to_string());
        }
    }
    None
}

/// Calls `method`, which takes nothing, on the reprise-polkit that shows this process's prompts.
/// Blocks for at most [`crate::METHOD_TIMEOUT`].
fn ask_agent(method: &str) -> Result<zbus::Message, String> {
    let (cgroup, record) = (
        crate::logind::own_cgroup(),
        crate::logind::own_user_record(),
    );
    let agent = agent_name(&cgroup, &record)
        .ok_or("no logind session whose reprise-polkit shows this process's prompts")?;
    let conn = crate::session().map_err(|e| format!("{agent}: {e}"))?;
    let owner = crate::wait(host_owner(&conn, &agent))
        .ok_or_else(|| format!("{agent} has no owner outside a sandbox"))?;
    call_agent(&conn, &owner, method).map_err(|e| format!("{agent}: {e}"))
}

fn call_agent(conn: &zbus::Connection, owner: &str, method: &str) -> zbus::Result<zbus::Message> {
    crate::wait(conn.call_method(Some(owner), PATH, Some(INTERFACE), method, &()))
}

/// Whether the last password prompt polkit opened for this process was
/// dismissed, forgetting it once asked. False when reprise-polkit does not
/// answer. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn dismissed() -> bool {
    let answer = ask_agent("Take")
        .and_then(|reply| (reply.body().deserialize::<bool>()).map_err(|e| e.to_string()));
    answer.unwrap_or_else(|e| {
        log::warn!("no word whether the prompt was dismissed: {e}");
        false
    })
}

/// Withdraw the password prompts reprise-polkit shows for this process: the service that asked
/// polkit gets no password, so one typed later changes nothing. The number withdrawn, None when
/// reprise-polkit does not answer. Blocks for at most [`crate::METHOD_TIMEOUT`].
pub fn withdraw() -> Option<u32> {
    withdraw_with("Withdraw")
}

/// [`withdraw`] for a call under [`asking`] whose box was cancelled, when no other such call, whose
/// prompt would go too, is under way in this process.
pub fn withdraw_alone() -> Option<u32> {
    withdraw_if_alone(&IN_FLIGHT, withdraw)
}

fn withdraw_if_alone(flight: &InFlight, withdraw: impl Fn() -> Option<u32>) -> Option<u32> {
    flight.alone().then(withdraw).flatten()
}

/// [`withdraw`] as this process's session ends: a prompt a service is about to open for it within
/// the next seconds is withdrawn too.
pub fn withdraw_ending() {
    withdraw_with("WithdrawEnding");
}

fn withdraw_with(method: &str) -> Option<u32> {
    let answer = ask_agent(method)
        .and_then(|reply| (reply.body().deserialize::<u32>()).map_err(|e| e.to_string()));
    match &answer {
        Ok(0) => {}
        Ok(n) => log::info!("withdrew {n} password prompt(s)"),
        Err(e) => log::warn!("no password prompt withdrawn: {e}"),
    }
    answer.ok()
}

/// How long a call that may open a password prompt waits, the change it then makes included:
/// time to read the prompt, find the password and type it. Past it the prompt is withdrawn.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

/// How long a call past its limit waits on for the service's own answer once its prompt is
/// withdrawn: a refusal comes at once, a change whose password was typed just before is made first
/// (a drive's unlock takes some seconds).
pub const LAST_ANSWER: Duration = Duration::from_secs(30);

/// [`within`](crate::within) for a call that lets polkit ask for a password when `interactive`.
/// Past `limit` it withdraws the prompt and then fails as [`unanswered`], unless the service still
/// says within [`LAST_ANSWER`] how the call went; with no word from it either the call
/// [`gave_up`]. A service that stops waiting for its prompt before that (systemd's do after 25 s)
/// has dropped the change: its prompt is withdrawn too, and with one still up the call fails as
/// [`unanswered`]. [`withdraw`] takes every prompt of this process, so with others of these calls
/// under way a call gives up at once and the last to end withdraws them, as it does the prompt of
/// a call dropped meanwhile.
pub async fn asking<T>(
    limit: Duration,
    interactive: bool,
    call: impl Future<Output = zbus::Result<T>>,
) -> zbus::Result<T> {
    match interactive {
        true => asking_by(limit, &IN_FLIGHT, withdraw, call).await,
        false => {
            let start = std::time::Instant::now();
            (within(limit, call).await).map_err(|e| classified(e, start.elapsed()))
        }
    }
}

/// [`asking`] for a call that may prompt, counted in `flight` and taking its prompts back through
/// `withdraw`.
pub async fn asking_by<T>(
    limit: Duration,
    flight: &InFlight,
    withdraw: impl Fn() -> Option<u32>,
    call: impl Future<Output = zbus::Result<T>>,
) -> zbus::Result<T> {
    asking_with(Limits::of(limit), call, flight, withdraw).await
}

/// How long [`asked`] waits.
struct Limits {
    /// For the call, its prompt included.
    call: Duration,
    /// For the service's own answer after that, [`LAST_ANSWER`].
    last: Duration,
    /// [`SERVICE_GAVE_UP`].
    service: Duration,
}

impl Limits {
    fn of(call: Duration) -> Limits {
        Limits {
            call,
            last: LAST_ANSWER,
            service: SERVICE_GAVE_UP,
        }
    }
}

/// A `NoReply` this long after the call is the service giving up on its prompt (systemd's
/// services wait 25 s); one sooner is the service quitting under the call.
const SERVICE_GAVE_UP: Duration = Duration::from_secs(20);

/// Whether `e`, from [`asking`], is its call giving up on the prompt: its limit, or the service's
/// late `NoReply`. The change may have been made as the call gave up, unless `e` is
/// [`unanswered`].
pub fn gave_up(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::InputOutput(io) if io.kind() == std::io::ErrorKind::TimedOut)
}

/// Whether `e`, from [`asking`], is its call failing as its prompt was withdrawn: this call
/// changed nothing.
pub fn unanswered(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::InputOutput(io)
        if io.get_ref().is_some_and(|e| e.is::<Unanswered>()))
}

#[derive(Debug)]
struct Unanswered;

impl std::fmt::Display for Unanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the password prompt was open too long and was withdrawn")
    }
}

impl std::error::Error for Unanswered {}

/// What a program tells the user after a call that may open a password prompt. The texts are
/// the program's: [`told_text!`](crate::told_text) turns one into reprisekit's words for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told {
    /// The call gave up on its prompt ([`gave_up`]).
    GaveUp,
    /// [`Refusal::TimedOut`].
    TimedOut,
    /// [`Refusal::Denied`].
    NotAllowed,
    /// The service's own message.
    Text(String),
}

/// A [`Told`] as the user's words, from reprisekit's `polkit-gave-up`, `polkit-timed-out` and
/// `polkit-not-allowed`. The caller links reprisekit.
#[macro_export]
macro_rules! told_text {
    ($told:expr) => {
        match $told {
            $crate::polkit::Told::GaveUp => ::reprisekit::kit_tr!("polkit-gave-up"),
            $crate::polkit::Told::TimedOut => ::reprisekit::kit_tr!("polkit-timed-out"),
            $crate::polkit::Told::NotAllowed => ::reprisekit::kit_tr!("polkit-not-allowed"),
            $crate::polkit::Told::Text(text) => text,
        }
    };
}

fn timeout() -> zbus::Error {
    let e = std::io::Error::from(std::io::ErrorKind::TimedOut);
    zbus::Error::InputOutput(std::sync::Arc::new(e))
}

/// Whether `e` is a `NoReply`.
fn no_reply(e: &zbus::Error) -> bool {
    crate::error::name(e).is_some_and(|n| n == "org.freedesktop.DBus.Error.NoReply")
}

/// `e` from a call that took `after`, with a late `NoReply` read as a timeout.
fn classified(e: zbus::Error, after: Duration) -> zbus::Error {
    match no_reply(&e) && after >= SERVICE_GAVE_UP {
        true => timeout(),
        false => e,
    }
}

async fn asking_with<T>(
    limits: Limits,
    call: impl Future<Output = zbus::Result<T>>,
    flight: &InFlight,
    withdraw: impl Fn() -> Option<u32>,
) -> zbus::Result<T> {
    match asked(limits, call, flight, withdraw).await {
        (Err(e), true) if !gave_up(&e) => {
            log::info!("the call whose prompt was withdrawn: {e}");
            let e = std::io::Error::new(std::io::ErrorKind::TimedOut, Unanswered);
            Err(zbus::Error::InputOutput(std::sync::Arc::new(e)))
        }
        (answer, _) => answer,
    }
}

/// `call`'s answer, waited on for the last of `limits` once its prompt is withdrawn; and whether a
/// prompt was up to withdraw.
async fn asked<T>(
    limits: Limits,
    call: impl Future<Output = zbus::Result<T>>,
    flight: &InFlight,
    withdraw: impl Fn() -> Option<u32>,
) -> (zbus::Result<T>, bool) {
    let start = std::time::Instant::now();
    let ending = Ending::new(flight, &withdraw);
    let mut call = std::pin::pin!(call);
    let mut answer = answered(limits.call, call.as_mut()).await;
    let dropped =
        matches!(&answer, Some(Err(e)) if no_reply(e)) && start.elapsed() >= limits.service;
    let mut withdrawn = false;
    if (answer.is_none() || dropped)
        && flight.alone()
        && let Some(n) = withdraw()
    {
        withdrawn = n > 0;
        if answer.is_none() {
            answer = answered(limits.last, call).await;
        }
    }
    let answer = match answer {
        None => Err(timeout()),
        Some(Err(_)) if dropped && !withdrawn => Err(timeout()),
        Some(Err(e)) if !dropped => Err(classified(e, start.elapsed())),
        Some(answer) => answer,
    };
    ending.end(matches!(&answer, Err(e) if gave_up(e)));
    (answer, withdrawn)
}

/// `call`'s output; None once `limit` passes.
async fn answered<T>(limit: Duration, call: impl Future<Output = T>) -> Option<T> {
    let late = async {
        async_io::Timer::after(limit).await;
        None
    };
    futures_lite::future::or(async { Some(call.await) }, late).await
}

/// The calls under way that may prompt, and whether one that ended left its prompt open.
#[derive(Debug, Default)]
pub struct InFlight(std::sync::Mutex<(usize, bool)>);

/// This process's calls: [`withdraw`] takes the prompts of all of them.
pub static IN_FLIGHT: InFlight = InFlight::new();

impl InFlight {
    pub const fn new() -> InFlight {
        InFlight(std::sync::Mutex::new((0, false)))
    }

    fn begin(&self) {
        crate::mutex::lock(&self.0).0 += 1;
    }

    /// Whether one call alone is under way.
    fn alone(&self) -> bool {
        crate::mutex::lock(&self.0).0 == 1
    }

    /// One call ended, leaving its prompt `open`; whether to withdraw the prompts now.
    fn end(&self, open: bool) -> bool {
        let mut f = crate::mutex::lock(&self.0);
        f.0 = f.0.saturating_sub(1);
        f.1 |= open;
        let now = f.0 == 0 && f.1;
        if now {
            f.1 = false;
        }
        now
    }
}

/// A call under way in [`InFlight`]; dropped before [`Ending::end`], it left its prompt open.
struct Ending<'a, W: Fn() -> Option<u32>> {
    flight: &'a InFlight,
    withdraw: Option<&'a W>,
}

impl<'a, W: Fn() -> Option<u32>> Ending<'a, W> {
    fn new(flight: &'a InFlight, withdraw: &'a W) -> Self {
        flight.begin();
        Ending {
            flight,
            withdraw: Some(withdraw),
        }
    }

    fn end(mut self, open: bool) {
        self.finish(open);
    }

    fn finish(&mut self, open: bool) {
        if let Some(withdraw) = self.withdraw.take()
            && self.flight.end(open)
        {
            withdraw();
        }
    }
}

impl<W: Fn() -> Option<u32>> Drop for Ending<'_, W> {
    fn drop(&mut self) {
        self.finish(true);
    }
}

/// How a service behind polkit said no.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The password prompt was dismissed: nothing to tell.
    Dismissed,
    /// The password was refused, or polkit allows no one.
    Denied,
    /// The password prompt was open too long and was withdrawn ([`unanswered`]): nothing was
    /// changed.
    TimedOut,
    /// The call ended with no word on the change ([`gave_up`]), which may have been made.
    GaveUp,
}

/// The refusal `e`, from [`asking`], is, when its error name passes `refused` or the call gave up
/// on its prompt; None for any other error, a service that quit under the call included.
/// `dismissed`, normally [`dismissed`], is asked only for a refusal, since asking forgets the
/// dismissal.
pub fn refusal(
    e: &zbus::Error,
    refused: impl FnOnce(&str) -> bool,
    dismissed: impl FnOnce() -> bool,
) -> Option<Refusal> {
    if unanswered(e) {
        return Some(Refusal::TimedOut);
    }
    if gave_up(e) {
        return Some(Refusal::GaveUp);
    }
    let name = crate::error::name(e)?;
    refused(&name).then(|| {
        if dismissed() {
            Refusal::Dismissed
        } else {
            Refusal::Denied
        }
    })
}

/// Whether polkit lets the owner of `conn` do `action` with no password prompt. A service that
/// asks polkit with interaction allowed whatever the call's flags (fwupd does) prompts otherwise.
/// False when polkit does not answer.
pub async fn allowed_without_prompt(conn: &zbus::Connection, action: &str) -> bool {
    check(conn, action).await.is_some_and(|c| c.authorized)
}

/// Whether polkit lets the owner of `conn` do `action`, at once or after a password prompt. True
/// when polkit does not answer, so the service itself says no.
pub async fn may_ask(conn: &zbus::Connection, action: &str) -> bool {
    check(conn, action)
        .await
        .is_none_or(|c| c.authorized || c.challenge)
}

/// What polkit says to an action, asked without interaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allowed,
    /// After a password prompt.
    Prompts,
    Refused,
}

/// polkit's [`Verdict`] on `action` for the owner of `conn`; Allowed when polkit does not answer,
/// so the service itself says no. A password kept from an earlier call (`auth_admin_keep`)
/// Prompts, as it may lapse before the action runs.
pub async fn verdict(conn: &zbus::Connection, action: &str) -> Verdict {
    judged(check(conn, action).await.as_ref())
}

fn judged(checked: Option<&Checked>) -> Verdict {
    match checked {
        None => Verdict::Allowed,
        Some(c) if lasting(c.authorized, &c.details) => Verdict::Allowed,
        Some(c) if c.authorized || c.challenge => Verdict::Prompts,
        Some(_) => Verdict::Refused,
    }
}

/// [`allowed_without_prompt`] for good: a password typed for an earlier call, which polkit keeps
/// a few minutes (`auth_admin_keep`), does not count.
pub async fn allowed_without_password(conn: &zbus::Connection, action: &str) -> bool {
    check(conn, action)
        .await
        .is_some_and(|c| lasting(c.authorized, &c.details))
}

fn lasting(authorized: bool, details: &HashMap<String, String>) -> bool {
    authorized && !details.contains_key("polkit.temporary_authorization_id")
}

/// polkit's answer to `CheckAuthorization`.
struct Checked {
    authorized: bool,
    /// A password prompt would authorize it.
    challenge: bool,
    details: HashMap<String, String>,
}

/// polkit's `CheckAuthorization` for the owner of `conn` with a prompt; None when allowed. A
/// password for an `auth_admin_keep` action lets the service it guards go ahead for some minutes.
/// Never [`Refusal::GaveUp`]: the check alone changes nothing.
pub async fn authorize(conn: &zbus::Connection, action: &str) -> zbus::Result<Option<Refusal>> {
    const ALLOW_USER_INTERACTION: u32 = 1;
    let call = checked(conn, action, ALLOW_USER_INTERACTION);
    let limits = Limits::of(PROMPT_TIMEOUT);
    let (answer, withdrawn) = asked(limits, call, &IN_FLIGHT, withdraw).await;
    authorized(answer, withdrawn)
}

fn authorized(answer: zbus::Result<Checked>, withdrawn: bool) -> zbus::Result<Option<Refusal>> {
    match answer {
        Ok(c) if c.authorized => Ok(None),
        Ok(_) if withdrawn => Ok(Some(Refusal::TimedOut)),
        Ok(c) if c.details.contains_key("polkit.dismissed") => Ok(Some(Refusal::Dismissed)),
        Ok(_) => Ok(Some(Refusal::Denied)),
        Err(e) if withdrawn || gave_up(&e) => Ok(Some(Refusal::TimedOut)),
        Err(e) => Err(e),
    }
}

/// Whether polkit would keep a password the owner of `conn` types for `action` (`*_keep`); false
/// when it would not prompt or does not answer.
pub async fn keeps_password(conn: &zbus::Connection, action: &str) -> bool {
    check(conn, action).await.is_some_and(|c| {
        c.challenge && (c.details).contains_key("polkit.retains_authorization_after_challenge")
    })
}

/// The groups whose members polkit asks for their own password: `wheel` on Arch, `sudo` and the
/// legacy `admin` on Ubuntu.
const ADMIN_GROUPS: [&str; 3] = ["wheel", "sudo", "admin"];

/// Whether the user is an administrator to polkit, which asks them for their own password where
/// it asks anyone else for an administrator's. Root, whom polkit never asks, is one.
pub fn is_admin() -> bool {
    // SAFETY: geteuid has no failure case.
    if unsafe { libc::geteuid() } == 0 {
        return true;
    }
    let mut gids = vec![0 as libc::gid_t; 256];
    // SAFETY: getgroups writes at most `gids.len()` entries into `gids`.
    let n = unsafe { libc::getgroups(gids.len() as libc::c_int, gids.as_mut_ptr()) };
    let Ok(n) = usize::try_from(n) else {
        return false;
    };
    gids.truncate(n);
    // SAFETY: getegid has no failure case.
    gids.push(unsafe { libc::getegid() });
    ADMIN_GROUPS
        .iter()
        .filter_map(|name| group_id(name))
        .any(|g| gids.contains(&g))
}

fn group_id(name: &str) -> Option<libc::gid_t> {
    let name = std::ffi::CString::new(name).ok()?;
    let mut buf = vec![0u8; 16 << 10];
    // SAFETY: `libc::group` is a plain C struct; all zeroes is a valid value.
    let mut grp: libc::group = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::group = std::ptr::null_mut();
    // SAFETY: getgrnam_r writes only through the pointers passed, which point at live locals.
    let rc = unsafe {
        libc::getgrnam_r(
            name.as_ptr(),
            &mut grp,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut found,
        )
    };
    (rc == 0 && !found.is_null()).then_some(grp.gr_gid)
}

/// polkit's `CheckAuthorization` for the owner of `conn`, without interaction. None when polkit
/// does not answer within [`crate::METHOD_TIMEOUT`].
async fn check(conn: &zbus::Connection, action: &str) -> Option<Checked> {
    check_within(crate::METHOD_TIMEOUT, conn, action).await
}

async fn check_within(limit: Duration, conn: &zbus::Connection, action: &str) -> Option<Checked> {
    match within(limit, checked(conn, action, 0)).await {
        Ok(c) => Some(c),
        Err(e) => {
            log::info!("polkit does not say whether {action} needs a password: {e}");
            None
        }
    }
}

async fn checked(conn: &zbus::Connection, action: &str, flags: u32) -> zbus::Result<Checked> {
    let name = (conn.unique_name()).ok_or_else(|| zbus::Error::Failure("no bus name".into()))?;
    let subject = (
        "system-bus-name",
        HashMap::from([("name", Variant::from(name.as_str()))]),
    );
    let details: HashMap<&str, &str> = HashMap::new();
    let reply = conn
        .call_method(
            Some("org.freedesktop.PolicyKit1"),
            "/org/freedesktop/PolicyKit1/Authority",
            Some("org.freedesktop.PolicyKit1.Authority"),
            "CheckAuthorization",
            &(subject, action, details, flags, ""),
        )
        .await?;
    let (authorized, challenge, details) = reply
        .body()
        .deserialize::<(bool, bool, HashMap<String, String>)>()?;
    Ok(Checked {
        authorized,
        challenge,
        details,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Agent(bool);

    #[zbus::interface(name = "reprise.polkit.Dismissals")]
    impl Agent {
        fn take(&self) -> bool {
            self.0
        }
    }

    #[test]
    fn a_program_asks_the_first_agent_name_holder_outside_a_sandbox_queued_ones_too() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (squatter, agent, caller) = (connect(), connect(), connect());
        let name = "reprise.polkit.session7";
        let squatting = squatter.unique_name().unwrap().to_string();
        let judge = async |peer: &str| peer == squatting;
        let owner = zbus::block_on(async {
            crate::testbus::serve(&squatter, PATH, Agent(false)).await;
            crate::testbus::serve(&agent, PATH, Agent(true)).await;
            squatter.request_name(name).await.unwrap();
            let queue = zbus::fdo::RequestNameFlags::empty();
            agent.request_name_with_flags(name, queue).await.unwrap();
            host_owner_by(&caller, name, &judge).await
        });
        assert_eq!(
            owner.as_deref(),
            Some(agent.unique_name().unwrap().as_str())
        );
        let reply = call_agent(&caller, &owner.unwrap(), "Take").unwrap();
        assert!(
            reply.body().deserialize::<bool>().unwrap(),
            "the queued agent"
        );
        let all_sandboxed = async |_: &str| true;
        assert_eq!(
            zbus::block_on(host_owner_by(&caller, name, all_sandboxed)),
            None
        );
        let unowned = "reprise.polkit.session8";
        assert_eq!(
            zbus::block_on(host_owner_by(&caller, unowned, &judge)),
            None
        );
    }

    fn error(name: &str) -> zbus::Error {
        crate::error::reply(name, "Not authorized")
    }

    #[test]
    fn a_call_past_its_limit_fails_as_timed_out() {
        let call = futures_lite::future::pending::<zbus::Result<()>>();
        let e = zbus::block_on(within(Duration::from_millis(20), call)).unwrap_err();
        assert!(crate::error::timed_out(&e), "{e}");
        assert_eq!(
            zbus::block_on(within(Duration::from_secs(60), async { Ok(7) })).unwrap(),
            7
        );
    }

    /// polkit holding every `CheckAuthorization` unanswered.
    struct Hung;

    #[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
    impl Hung {
        async fn check_authorization(
            &self,
            _subject: (String, HashMap<String, zbus::zvariant::OwnedVariant>),
            _action: String,
            _details: HashMap<String, String>,
            _flags: u32,
            _cancel: String,
        ) -> (bool, bool, HashMap<String, String>) {
            futures_lite::future::pending().await
        }
    }

    #[test]
    fn a_polkit_that_never_answers_is_no_answer() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let (polkit, caller) = zbus::block_on(async {
            let polkit = crate::testbus::connect(&bus.1).await;
            crate::testbus::serve(&polkit, "/org/freedesktop/PolicyKit1/Authority", Hung).await;
            polkit
                .request_name("org.freedesktop.PolicyKit1")
                .await
                .unwrap();
            (polkit, crate::testbus::connect(&bus.1).await)
        });
        let limit = Duration::from_millis(100);
        let answer = zbus::block_on(check_within(limit, &caller, "org.example.act"));
        assert!(answer.is_none());
        drop(polkit);
    }

    fn flight() -> InFlight {
        InFlight(std::sync::Mutex::new((0, false)))
    }

    const SHORT: Duration = Duration::from_millis(20);
    const BRIEF: Limits = Limits {
        call: SHORT,
        last: SHORT,
        service: SERVICE_GAVE_UP,
    };

    /// A service's prompt: `call` ends as its test says once the prompt is withdrawn.
    #[derive(Default)]
    struct Prompted {
        /// How many prompts a withdrawal finds; None for no reprise-polkit.
        open: Option<u32>,
        withdrawals: std::cell::Cell<u32>,
    }

    impl Prompted {
        fn up(open: Option<u32>) -> Prompted {
            Prompted {
                open,
                ..Prompted::default()
            }
        }

        fn withdraw(&self) -> Option<u32> {
            self.withdrawals.set(self.withdrawals.get() + 1);
            self.open
        }

        /// `answer` a moment after the first withdrawal; never without one.
        async fn answers(&self, answer: zbus::Result<u8>) -> zbus::Result<u8> {
            while self.withdrawals.get() == 0 {
                async_io::Timer::after(Duration::from_millis(2)).await;
            }
            async_io::Timer::after(SHORT).await;
            answer
        }

        fn asking(&self, call: impl Future<Output = zbus::Result<u8>>) -> zbus::Result<u8> {
            let limits = Limits {
                last: Duration::from_secs(20),
                ..BRIEF
            };
            zbus::block_on(asking_with(limits, call, &flight(), || self.withdraw()))
        }
    }

    #[test]
    fn a_call_past_its_limit_withdraws_its_prompt_and_fails_as_unanswered() {
        let denied = || error("org.freedesktop.UDisks2.Error.NotAuthorizedDismissed");
        let p = Prompted::up(Some(1));
        let e = p.asking(p.answers(Err(denied()))).unwrap_err();
        assert!(unanswered(&e) && gave_up(&e), "{e}");
        assert_eq!(p.withdrawals.get(), 1);
        let never = refusal(&e, |_| true, || panic!("a timeout is no dismissal"));
        assert_eq!(never, Some(Refusal::TimedOut));
    }

    #[test]
    fn a_password_typed_as_the_prompt_is_withdrawn_is_told_as_the_service_answers() {
        for open in [0, 1] {
            let p = Prompted::up(Some(open));
            assert_eq!(p.asking(p.answers(Ok(7))).unwrap(), 7, "{open} open");
        }
        let p = Prompted::up(Some(0));
        let failed = error("org.freedesktop.UDisks2.Error.Failed");
        let e = p.asking(p.answers(Err(failed))).unwrap_err();
        assert!(!gave_up(&e), "the password was typed, the change failed");
    }

    #[test]
    fn a_call_with_no_last_word_may_have_made_its_change() {
        let gone = Prompted::up(None);
        let e = gone.asking(futures_lite::future::pending()).unwrap_err();
        assert!(gave_up(&e) && !unanswered(&e), "no agent took the prompt");
        assert_eq!(refusal(&e, |_| true, || false), Some(Refusal::GaveUp));
        let p = Prompted::up(Some(1));
        let pending = futures_lite::future::pending::<zbus::Result<u8>>();
        let f = flight();
        let call = asking_with(BRIEF, pending, &f, || p.withdraw());
        let e = zbus::block_on(call).unwrap_err();
        assert!(gave_up(&e) && !unanswered(&e), "the service never answered");
    }

    #[test]
    fn a_service_that_gave_up_on_its_prompt_first_changed_nothing_when_the_prompt_was_still_up() {
        let ends = |open, beside: bool| {
            let (f, p) = (flight(), Prompted::up(open));
            if beside {
                f.begin();
            }
            let call = async {
                async_io::Timer::after(SHORT).await;
                zbus::Result::<u8>::Err(error("org.freedesktop.DBus.Error.NoReply"))
            };
            let limits = Limits {
                call: Duration::from_secs(20),
                service: SHORT,
                ..BRIEF
            };
            let e = zbus::block_on(asking_with(limits, call, &f, || p.withdraw())).unwrap_err();
            assert!(gave_up(&e), "{open:?}");
            (refusal(&e, |_| true, || false), p.withdrawals.get() > 0)
        };
        assert_eq!(ends(Some(1), false), (Some(Refusal::TimedOut), true));
        for open in [Some(0), None] {
            assert_eq!(ends(open, false), (Some(Refusal::GaveUp), true), "{open:?}");
        }
        assert_eq!(ends(Some(2), true), (Some(Refusal::GaveUp), false));
    }

    #[test]
    fn only_a_call_past_its_limit_withdraws_its_prompt() {
        let p = Prompted::up(Some(1));
        assert_eq!(p.asking(async { Ok(7) }).unwrap(), 7);
        for name in ["NoReply", "AccessDenied"] {
            let e = error(&format!("org.freedesktop.DBus.Error.{name}"));
            assert!(!gave_up(&p.asking(async { Err(e) }).unwrap_err()), "{name}");
        }
        assert_eq!(p.withdrawals.get(), 0);
    }

    #[test]
    fn a_call_beside_another_leaves_that_ones_prompt_up() {
        let (f, p) = (flight(), Prompted::up(Some(2)));
        f.begin();
        let pending = futures_lite::future::pending::<zbus::Result<u8>>();
        let e = zbus::block_on(asking_with(BRIEF, pending, &f, || p.withdraw()));
        assert!(!unanswered(&e.unwrap_err()));
        assert_eq!(p.withdrawals.get(), 0);
        assert!(f.end(false), "the other call takes both back as it ends");
    }

    #[test]
    fn a_cancelled_call_takes_its_prompt_back_only_when_no_other_may_have_one_up() {
        let (f, p) = (flight(), Prompted::up(Some(1)));
        assert_eq!(
            withdraw_if_alone(&f, || p.withdraw()),
            None,
            "none is asked"
        );
        f.begin();
        assert_eq!(withdraw_if_alone(&f, || p.withdraw()), Some(1));
        f.begin();
        assert_eq!(withdraw_if_alone(&f, || p.withdraw()), None);
        assert_eq!(p.withdrawals.get(), 1);
    }

    #[test]
    fn a_withdrawn_check_is_no_dismissal_and_changes_nothing() {
        let checked = |authorized, dismissed: bool| Checked {
            authorized,
            challenge: false,
            details: (dismissed.then(|| ("polkit.dismissed".into(), "true".into())))
                .into_iter()
                .collect(),
        };
        let of = |answer, withdrawn| authorized(answer, withdrawn).unwrap();
        assert_eq!(of(Ok(checked(true, false)), true), None, "typed in time");
        assert_eq!(of(Ok(checked(false, true)), true), Some(Refusal::TimedOut));
        assert_eq!(of(Err(timeout()), false), Some(Refusal::TimedOut));
        let quit = error("org.freedesktop.DBus.Error.NoReply");
        assert_eq!(of(Err(quit), true), Some(Refusal::TimedOut));
        assert_eq!(
            of(Ok(checked(false, true)), false),
            Some(Refusal::Dismissed)
        );
        assert_eq!(of(Ok(checked(false, false)), false), Some(Refusal::Denied));
    }

    #[test]
    fn a_late_no_reply_is_the_service_giving_up_and_an_early_one_its_failure() {
        let no_reply = || error("org.freedesktop.DBus.Error.NoReply");
        assert!(gave_up(&classified(no_reply(), Duration::from_secs(25))));
        let early = classified(no_reply(), Duration::from_secs(1));
        assert!(!gave_up(&early));
        assert!(
            crate::error::name(&early).is_some_and(|n| n == "org.freedesktop.DBus.Error.NoReply")
        );
        let denied = classified(
            error("org.freedesktop.DBus.Error.AccessDenied"),
            Duration::from_secs(60),
        );
        assert!(!gave_up(&denied));
    }

    #[test]
    fn the_last_call_out_withdraws_the_prompts_an_earlier_one_left_open() {
        let f = flight();
        f.begin();
        f.begin();
        assert!(!f.end(true), "another call's prompt may be up");
        assert!(f.end(false), "the last call out sweeps the open prompt");
        f.begin();
        assert!(!f.end(false), "nothing left open");
        f.begin();
        assert!(f.end(true), "alone, it withdraws its own");
    }

    #[test]
    fn a_call_dropped_while_its_prompt_is_up_withdraws_it() {
        let (f, p) = (flight(), Prompted::up(Some(1)));
        let pending = futures_lite::future::pending::<zbus::Result<()>>();
        let limits = Limits::of(PROMPT_TIMEOUT);
        let mut call = Box::pin(asking_with(limits, pending, &f, || p.withdraw()));
        assert!(zbus::block_on(futures_lite::future::poll_once(&mut call)).is_none());
        assert_eq!(p.withdrawals.get(), 0);
        drop(call);
        assert_eq!(p.withdrawals.get(), 1);
    }

    #[test]
    fn a_kept_password_is_no_lasting_permission() {
        let none = HashMap::new();
        assert!(lasting(true, &none));
        assert!(!lasting(false, &none));
        let kept = HashMap::from([(
            "polkit.temporary_authorization_id".to_string(),
            "tmpauthz7".to_string(),
        )]);
        assert!(!lasting(true, &kept));
    }

    #[test]
    fn a_kept_password_prompts_in_a_verdict() {
        let checked = |authorized, challenge, kept: bool| Checked {
            authorized,
            challenge,
            details: (kept.then(|| ("polkit.temporary_authorization_id".into(), "t".into())))
                .into_iter()
                .collect(),
        };
        let judge = |c: Checked| judged(Some(&c));
        assert_eq!(judged(None), Verdict::Allowed, "the service says no itself");
        assert_eq!(judge(checked(true, false, false)), Verdict::Allowed);
        assert_eq!(judge(checked(true, false, true)), Verdict::Prompts);
        assert_eq!(judge(checked(false, true, false)), Verdict::Prompts);
        assert_eq!(judge(checked(false, false, false)), Verdict::Refused);
    }

    #[test]
    fn each_logind_session_has_its_own_agent_name() {
        assert_eq!(name("3").as_deref(), Some("reprise.polkit.session3"));
        assert_eq!(name("c2").as_deref(), Some("reprise.polkit.sessionc2"));
        for bad in ["", "3.1", "3-1", "3 1", "*"] {
            assert_eq!(name(bad), None, "{bad:?} is no logind session id");
        }
    }

    #[test]
    fn a_program_asks_the_agent_of_the_session_polkit_judges_it_by() {
        let record = "NAME=ann\nDISPLAY=3\nSESSIONS=7 3\n";
        let in_session = "0::/user.slice/user-1000.slice/session-7.scope\n";
        assert_eq!(
            agent_name(in_session, record).as_deref(),
            Some("reprise.polkit.session7"),
            "a program in its own session asks that session's agent"
        );
        let app_scope =
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-reprise-x-1.scope\n";
        assert_eq!(
            agent_name(app_scope, record).as_deref(),
            Some("reprise.polkit.session3"),
            "an app scope is judged by the display session"
        );
        assert_eq!(agent_name(app_scope, "NAME=ann\nSESSIONS=7\n"), None);
    }

    #[test]
    fn only_a_refusal_asks_whether_the_prompt_was_dismissed() {
        let refused = |n: &str| n.ends_with("PermissionDenied");
        let denied = error("org.example.PermissionDenied");
        assert_eq!(refusal(&denied, refused, || true), Some(Refusal::Dismissed));
        assert_eq!(refusal(&denied, refused, || false), Some(Refusal::Denied));
        let other = refusal(&error("org.example.Failed"), refused, || {
            panic!("asking forgets a dismissal another error has no claim to")
        });
        assert_eq!(other, None);
        let local = refusal(
            &zbus::Error::InvalidReply,
            |_| true,
            || panic!("only a method error is a refusal"),
        );
        assert_eq!(local, None);
    }

    #[test]
    fn a_service_that_quit_under_the_call_is_no_prompt_open_too_long() {
        let quit = refusal(
            &error("org.freedesktop.DBus.Error.NoReply"),
            |n| n.ends_with("PermissionDenied"),
            || panic!("only a refusal asks about the prompt"),
        );
        assert_eq!(quit, None);
    }

    #[test]
    fn the_callers_own_method_timeout_leaves_the_change_unknown() {
        let io = zbus::Error::from(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "timed out",
        ));
        let timed_out = refusal(
            &io,
            |_| true,
            || panic!("asking forgets a dismissal a timeout has no claim to"),
        );
        assert_eq!(timed_out, Some(Refusal::GaveUp));
        let reset = zbus::Error::from(std::io::Error::from(std::io::ErrorKind::ConnectionReset));
        assert_eq!(refusal(&reset, |_| true, || false), None);
    }

    #[test]
    fn a_reply_named_in_the_dbus_namespace_is_a_refusal_too() {
        let reply = |name| crate::error::reply(name, "Permission denied");
        let denied = reply("org.freedesktop.DBus.Error.AccessDenied");
        let refused = |n: &str| n == "org.freedesktop.DBus.Error.AccessDenied";
        assert_eq!(refusal(&denied, refused, || true), Some(Refusal::Dismissed));
        assert_eq!(refusal(&denied, refused, || false), Some(Refusal::Denied));
    }
}
