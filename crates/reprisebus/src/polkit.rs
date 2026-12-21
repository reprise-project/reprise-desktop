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
/// polkit gets no password, so one typed later changes nothing. Blocks for at most
/// [`crate::METHOD_TIMEOUT`].
pub fn withdraw() {
    withdraw_with("Withdraw");
}

/// [`withdraw`] as this process's session ends: a prompt a service is about to open for it within
/// the next seconds is withdrawn too.
pub fn withdraw_ending() {
    withdraw_with("WithdrawEnding");
}

fn withdraw_with(method: &str) {
    let answer = ask_agent(method)
        .and_then(|reply| (reply.body().deserialize::<u32>()).map_err(|e| e.to_string()));
    match answer {
        Ok(0) => {}
        Ok(n) => log::info!("withdrew {n} password prompt(s)"),
        Err(e) => log::warn!("no password prompt withdrawn: {e}"),
    }
}

/// How long a call that may open a password prompt waits, the change it then makes included:
/// time to read the prompt, find the password and type it. Past it the prompt is withdrawn.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

/// [`within`](crate::within) for a call that lets polkit ask for a password when `interactive`. A call that
/// gives up on its prompt ([`gave_up`]) or is dropped meanwhile leaves the prompt open; since
/// [`withdraw`] takes every prompt of this process, the last such call to end withdraws them.
pub async fn asking<T>(
    limit: Duration,
    interactive: bool,
    call: impl Future<Output = zbus::Result<T>>,
) -> zbus::Result<T> {
    asking_with(limit, interactive, call, &IN_FLIGHT, withdraw).await
}

/// A `NoReply` this long after the call is the service giving up on its prompt (systemd's
/// services wait 25 s); one sooner is the service quitting under the call.
const SERVICE_GAVE_UP: Duration = Duration::from_secs(20);

/// Whether `e`, from [`asking`], is its call giving up on the prompt: [`within`]'s timeout, or
/// the service's late `NoReply`. The change may have been made as the call gave up.
pub fn gave_up(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::InputOutput(io) if io.kind() == std::io::ErrorKind::TimedOut)
}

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

/// `e` from a call that took `after`, with a late `NoReply` read as a timeout.
fn classified(e: zbus::Error, after: Duration) -> zbus::Error {
    let no_reply =
        crate::error::name(&e).is_some_and(|n| n == "org.freedesktop.DBus.Error.NoReply");
    match no_reply && after >= SERVICE_GAVE_UP {
        true => timeout(),
        false => e,
    }
}

async fn asking_with<T, W: FnOnce()>(
    limit: Duration,
    interactive: bool,
    call: impl Future<Output = zbus::Result<T>>,
    flight: &InFlight,
    withdraw: W,
) -> zbus::Result<T> {
    let start = std::time::Instant::now();
    let ending = interactive.then(|| Ending::new(flight, withdraw));
    let answer = within(limit, call)
        .await
        .map_err(|e| classified(e, start.elapsed()));
    if let Some(ending) = ending {
        ending.end(matches!(&answer, Err(e) if gave_up(e)));
    }
    answer
}

/// The calls that may prompt under way in this process, and whether one that ended left its
/// prompt open.
struct InFlight(std::sync::Mutex<(usize, bool)>);

static IN_FLIGHT: InFlight = InFlight(std::sync::Mutex::new((0, false)));

impl InFlight {
    fn begin(&self) {
        crate::mutex::lock(&self.0).0 += 1;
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
struct Ending<'a, W: FnOnce()> {
    flight: &'a InFlight,
    withdraw: Option<W>,
}

impl<'a, W: FnOnce()> Ending<'a, W> {
    fn new(flight: &'a InFlight, withdraw: W) -> Self {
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

impl<W: FnOnce()> Drop for Ending<'_, W> {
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
    /// The service stopped waiting for the password prompt and answered
    /// `NoReply` (systemd's services wait 25 s), or the caller's own method
    /// timeout ran out first.
    TimedOut,
}

/// The refusal `e` is, when its error name passes `refused` or is `NoReply`, or
/// it is the connection's method timeout; None for any other error. `dismissed`, normally [`dismissed`], is asked only for a
/// refusal, since asking forgets the dismissal.
pub fn refusal(
    e: &zbus::Error,
    refused: impl FnOnce(&str) -> bool,
    dismissed: impl FnOnce() -> bool,
) -> Option<Refusal> {
    if crate::error::timed_out(e) {
        return Some(Refusal::TimedOut);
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
pub async fn authorize(conn: &zbus::Connection, action: &str) -> zbus::Result<Option<Refusal>> {
    const ALLOW_USER_INTERACTION: u32 = 1;
    let c = asking(
        PROMPT_TIMEOUT,
        true,
        checked(conn, action, ALLOW_USER_INTERACTION),
    )
    .await?;
    Ok(match c {
        c if c.authorized => None,
        c if c.details.contains_key("polkit.dismissed") => Some(Refusal::Dismissed),
        _ => Some(Refusal::Denied),
    })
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

    #[test]
    fn only_an_interactive_call_that_gave_up_withdraws_its_prompt() {
        let limit = Duration::from_millis(20);
        let withdrawn = |interactive: bool, call: zbus::Result<()>| {
            let n = std::cell::Cell::new(0);
            let call = async {
                match call {
                    Ok(()) => futures_lite::future::pending().await,
                    Err(e) => Err(e),
                }
            };
            let f = flight();
            let withdraw = || n.set(n.get() + 1);
            let _: zbus::Result<()> =
                zbus::block_on(asking_with(limit, interactive, call, &f, withdraw));
            n.get()
        };
        assert_eq!(withdrawn(true, Ok(())), 1, "past its limit");
        assert_eq!(withdrawn(false, Ok(())), 0, "no prompt to withdraw");
        let no_reply = error("org.freedesktop.DBus.Error.NoReply");
        assert_eq!(
            withdrawn(true, Err(no_reply)),
            0,
            "the service quit at once"
        );
        let denied = error("org.freedesktop.DBus.Error.AccessDenied");
        assert_eq!(withdrawn(true, Err(denied)), 0, "the prompt was answered");
        let f = flight();
        let answered = zbus::block_on(asking_with(limit, true, async { Ok(7) }, &f, || panic!()));
        assert_eq!(answered.unwrap(), 7);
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
        let (f, n) = (flight(), std::cell::Cell::new(0));
        let pending = futures_lite::future::pending::<zbus::Result<()>>();
        let mut call = Box::pin(asking_with(PROMPT_TIMEOUT, true, pending, &f, || {
            n.set(n.get() + 1)
        }));
        assert!(zbus::block_on(futures_lite::future::poll_once(&mut call)).is_none());
        assert_eq!(n.get(), 0);
        drop(call);
        assert_eq!(n.get(), 1);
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
    fn no_reply_is_a_timed_out_prompt_whatever_the_service_refuses_with() {
        let timed_out = refusal(
            &error("org.freedesktop.DBus.Error.NoReply"),
            |n| n.ends_with("PermissionDenied"),
            || panic!("asking forgets a dismissal a timeout has no claim to"),
        );
        assert_eq!(timed_out, Some(Refusal::TimedOut));
    }

    #[test]
    fn the_callers_own_method_timeout_is_a_timed_out_prompt() {
        let io = zbus::Error::from(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "timed out",
        ));
        let timed_out = refusal(
            &io,
            |_| true,
            || panic!("asking forgets a dismissal a timeout has no claim to"),
        );
        assert_eq!(timed_out, Some(Refusal::TimedOut));
        let reset = zbus::Error::from(std::io::Error::from(std::io::ErrorKind::ConnectionReset));
        assert_eq!(refusal(&reset, |_| true, || false), None);
    }

    #[test]
    fn a_reply_named_in_the_dbus_namespace_is_a_refusal_or_a_timeout_too() {
        let reply = |name| crate::error::reply(name, "Permission denied");
        let denied = reply("org.freedesktop.DBus.Error.AccessDenied");
        let refused = |n: &str| n == "org.freedesktop.DBus.Error.AccessDenied";
        assert_eq!(refusal(&denied, refused, || true), Some(Refusal::Dismissed));
        assert_eq!(refusal(&denied, refused, || false), Some(Refusal::Denied));
        let no_reply = reply("org.freedesktop.DBus.Error.NoReply");
        let timed_out = refusal(
            &no_reply,
            |_| false,
            || panic!("asking forgets a dismissal a timeout has no claim to"),
        );
        assert_eq!(timed_out, Some(Refusal::TimedOut));
    }
}
