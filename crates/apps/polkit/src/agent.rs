//! The agent's side of polkit: registration for its own logind session and `AuthenticationAgent` at
//! `/reprise/polkit/Agent`. `BeginAuthentication` stays pending until the dialog is done; zbus runs
//! each call on its own task so `CancelAuthentication` gets through. Dismissed prompts are kept for
//! [`reprisebus::polkit::dismissed`] on the session bus, where a program also withdraws its own
//! open prompts ([`reprisebus::polkit::withdraw`]).

use reprisebus::mutex::lock;
use reprisebus::peer::HostOnly;
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::dialog::User;
use crate::taskmgr::MESSAGE_MAX;
use zbus::OwnedVariant;
use zbus::message::Header;
use zbus_polkit::policykit1::Subject;

pub const PATH: &str = "/reprise/polkit/Agent";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Success,
    /// Cancel or Esc in the prompt.
    Cancelled,
    /// polkitd's `CancelAuthentication` (the service stopped waiting), or
    /// the program the prompt is for withdrew it: nobody dismissed anything.
    Withdrawn,
    Failed,
}

/// What the password box is for, which its title says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// `pkexec`: a program runs as another user.
    RunAs,
    /// Only the session's own user is offered.
    OwnPassword,
    /// An administrator's password allows the change.
    Admin,
}

/// pkexec's action.
const EXEC_ACTION: &str = "org.freedesktop.policykit.exec";

/// udisks2's action for opening a disk image, whose own message speaks of a loop device.
const IMAGE_ACTION: &str = "org.freedesktop.udisks2.loop-setup";

/// What UDisks2's actions for unlocking an encrypted drive start with.
const UNLOCK_ACTIONS: &str = "org.freedesktop.udisks2.encrypted-unlock";

/// Who checks an action for whoever asked it to. Any other caller may name a process of its user as
/// the subject; what started that process can still ask as it (docs/security.md).
#[derive(Clone, Copy)]
enum Checker {
    /// The service with this name on the system bus, which only root may own.
    Service(&'static str),
    /// pkexec, for its parent.
    Pkexec,
}

const UDISKS: Checker = Checker::Service("org.freedesktop.UDisks2");
/// Explorer's and the tray's Unlock Drive.
const UNLOCKERS: &[&str] = &["reprise-explorer", "reprise-drives"];
const ACCOUNTS: &[&str] = &["reprise-accounts"];

/// What the actions start with that a password typed into a box of Reprise's leads to, who checks
/// them, and the programs with such a box.
const FOLLOWING: [(&str, Checker, &[&str]); 5] = [
    (UNLOCK_ACTIONS, UDISKS, UNLOCKERS),
    ("org.freedesktop.udisks2.filesystem-mount", UDISKS, UNLOCKERS),
    ("org.freedesktop.accounts.", Checker::Service("org.freedesktop.Accounts"), ACCOUNTS),
    ("org.reprise.accounts.", Checker::Pkexec, ACCOUNTS),
    (
        "org.freedesktop.NetworkManager.",
        Checker::Service("org.freedesktop.NetworkManager"),
        &["reprise-network"],
    ),
];

/// Whose password box a request may go on from.
#[derive(Clone, Copy, Debug)]
pub struct Asked {
    pub pid: u32,
    /// The request does go on from one: the person just typed into it.
    pub typed: bool,
    /// Its passphrase box may stay in front until the answer.
    pub unlock: bool,
}

/// The Flatpak app of the `subject` of `caller`'s check, when a service that runs as root checks
/// its own client: any other program may name a process that did not ask (`pkcheck -p`).
fn flatpak_app(proc: &Path, caller: Option<u32>, subject: Option<u32>) -> Option<String> {
    crate::taskmgr::root_parent(proc, caller?)?;
    reprisebus::peer::calling_flatpak_app(subject?, proc)
}

/// The `subject` of `caller`'s check, as polkitd names both, when that program asked for one of
/// [`FOLLOWING`] itself. `root_parent` is None for a process that is not root's.
fn asked_itself(
    action_id: &str,
    caller: Option<u32>,
    subject: Option<u32>,
    owner: impl Fn(&str) -> Option<u32>,
    root_parent: impl Fn(u32) -> Option<u32>,
    runs: impl Fn(u32, &str) -> bool,
) -> Option<u32> {
    let (_, checker, programs) =
        (FOLLOWING.iter()).find(|(start, ..)| action_id.starts_with(start))?;
    let (caller, subject) = (caller?, subject?);
    let itself = match checker {
        Checker::Service(name) => owner(name) == Some(caller),
        Checker::Pkexec => root_parent(caller) == Some(subject),
    };
    (itself && programs.iter().any(|p| runs(subject, p))).then_some(subject)
}

/// [`asked_itself`], asking the system bus, `/proc` and the compositor; blocks.
fn asked(
    conn: &zbus::Connection,
    action_id: &str,
    caller: Option<u32>,
    subject: Option<u32>,
) -> Option<Asked> {
    let pid = asked_itself(
        action_id,
        caller,
        subject,
        |name| service_pid(conn, name),
        |pid| crate::taskmgr::root_parent(Path::new("/proc"), pid),
        |pid, program| {
            i32::try_from(pid).is_ok_and(|p| reprisefs::multicall::runs_installed(p, program))
        },
    )?;
    let typed = reprisebus::tray::typed_password_into(pid).unwrap_or_else(|e| {
        log::warn!("cannot tell whether {action_id} follows a password box: {e}");
        false
    });
    Some(Asked { pid, typed, unlock: action_id.starts_with(UNLOCK_ACTIONS) })
}

/// The process behind system bus name `name`; None when the bus gives no answer.
fn service_pid(conn: &zbus::Connection, name: &str) -> Option<u32> {
    let asked = reprisebus::process_id(conn, name);
    let pid = zbus::block_on(reprisebus::within(reprisebus::METHOD_TIMEOUT, asked));
    pid.inspect_err(|e| log::warn!("cannot tell {name}'s process: {e}")).ok()
}

fn purpose(action_id: &str, users: &[String], me: Option<&str>) -> Purpose {
    if action_id == EXEC_ACTION {
        Purpose::RunAs
    } else if me.is_some_and(|me| users == [me]) {
        Purpose::OwnPassword
    } else {
        Purpose::Admin
    }
}

/// The box's text for opening a disk image; None for any other action.
fn image_message(action_id: &str, purpose: Purpose) -> Option<String> {
    let own = if purpose == Purpose::OwnPassword { "yes" } else { "no" };
    (action_id == IMAGE_ACTION).then(|| crate::tr!("polkit-disk-image", own = own))
}

/// Polkit's own `message` on one line of at most [`MESSAGE_MAX`] characters: part of it may be the
/// asking program's. Characters without a shape stay, as some scripts spell with them.
fn paragraph(message: &str) -> String {
    let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    let mut line = message.replace(breaks, " ");
    if let Some((end, _)) = line.char_indices().nth(MESSAGE_MAX) {
        line.replace_range(end.., "...");
    }
    line
}

pub struct Request {
    pub cookie: String,
    pub message: String,
    pub purpose: Purpose,
    pub users: Vec<User>,
    pub selected: usize,
    pub asked: Option<Asked>,
    /// The process the box is for.
    pub asker: Option<u32>,
    /// From [`crate::who::own_caller`].
    pub own_caller: Option<u32>,
    /// The Flatpak app the box is for.
    pub app_id: Option<String>,
    pub done: async_channel::Sender<Outcome>,
}

impl Request {
    /// The process whose password box the request goes on from.
    pub fn follows(&self) -> Option<u32> {
        self.asked.filter(|a| a.typed).map(|a| a.pid)
    }

    /// The process that asks, when it can be told.
    pub fn process(&self) -> Option<u32> {
        self.asked.map(|a| a.pid).or(self.own_caller).or(self.asker)
    }
}

pub enum Msg {
    Begin(Request),
    Cancel(String),
    /// The desktop's lock is up, at first and at each change.
    Locked(bool),
    /// polkitd's name changed owner: the cookies the old polkitd issued are dead.
    CancelAll,
}

pub fn user_name(uid: u32) -> Option<String> {
    Some(repriselogin::users::by_uid(uid).ok()??.name)
}

pub(crate) fn current_user() -> Option<String> {
    user_name(rustix::process::getuid().as_raw())
}

/// The row the combo starts on: `me` when offered, else root, else the first. polkitd's first row
/// can be another admin whose account PAM locks after a few wrong passwords.
fn preselect(users: &[String], me: Option<&str>) -> usize {
    me.and_then(|me| users.iter().position(|u| u == me))
        .or_else(|| users.iter().position(|u| u == "root"))
        .unwrap_or(0)
}

fn users_of(ids: &[(String, HashMap<String, OwnedVariant>)]) -> Vec<String> {
    ids.iter()
        .filter(|(kind, _)| kind == "unix-user")
        .filter_map(|(_, d)| d.get("uid"))
        .filter_map(|v| u32::try_from(v).ok())
        .filter_map(user_name)
        .collect()
}

const POLKITD: &str = "org.freedesktop.PolicyKit1";

#[derive(zbus::DBusError, Debug)]
#[zbus(prefix = "org.freedesktop")]
enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    #[zbus(name = "PolicyKit1.Error.Cancelled")]
    Cancelled(String),
    #[zbus(name = "PolicyKit1.Error.Failed")]
    Failed(String),
    #[zbus(name = "DBus.Error.AccessDenied")]
    AccessDenied(String),
}

async fn check_caller(conn: &zbus::Connection, hdr: &Header<'_>) -> Result<(), Error> {
    let owner = reprisebus::name_owner(conn, POLKITD).await;
    let sender = hdr.sender().map(|s| s.as_str());
    if reprisebus::sent_by(sender, owner.as_deref()) {
        return Ok(());
    }
    log::warn!("refusing an agent call from {sender:?}, which is not {POLKITD}");
    Err(Error::AccessDenied(format!("only {POLKITD} may call the agent")))
}

/// How long a dismissal waits for its program to ask about it.
const DISMISSAL_TTL: Duration = Duration::from_secs(30);

/// The processes whose prompt was dismissed, by the pid polkitd names as the
/// subject, each answered once through [`reprisebus::polkit::dismissed`].
#[derive(Default)]
struct Dismissed(Vec<(u32, Instant)>);

impl Dismissed {
    fn record(&mut self, pid: u32, now: Instant) {
        self.forget_old(now);
        self.0.push((pid, now));
    }

    fn take(&mut self, pid: u32, now: Instant) -> bool {
        self.forget_old(now);
        let before = self.0.len();
        self.0.retain(|(p, _)| *p != pid);
        self.0.len() != before
    }

    fn forget_old(&mut self, now: Instant) {
        self.0.retain(|(_, at)| now.saturating_duration_since(*at) < DISMISSAL_TTL);
    }
}

type Dismissals = Arc<Mutex<Dismissed>>;

/// How long a withdrawal as its session ends also withdraws a request polkitd sends for the same
/// pid: one already on its way from the service when the program withdrew.
const WITHDRAWN_FOR: Duration = Duration::from_secs(3);

/// The requests under way, each cookie with the pid polkitd names as its subject, if any, and the
/// pids that withdrew their prompts, with when.
#[derive(Default)]
struct Requests {
    open: Vec<(String, Option<u32>)>,
    withdrawn: Vec<(u32, Instant)>,
}

#[derive(Clone, Default)]
struct Open(Arc<Mutex<Requests>>);

impl Open {
    /// Registers request `cookie` for `pid` from its start, before its prompt opens; None when
    /// `pid` withdrew its prompts within [`WITHDRAWN_FOR`] of `now`.
    fn add(&self, cookie: &str, pid: Option<u32>, now: Instant) -> Option<Entry> {
        let mut r = lock(&self.0);
        r.withdrawn.retain(|(_, at)| now.saturating_duration_since(*at) < WITHDRAWN_FOR);
        if r.withdrawn.iter().any(|(p, _)| Some(*p) == pid) {
            return None;
        }
        r.open.push((cookie.to_string(), pid));
        Some(Entry { open: self.clone(), cookie: cookie.to_string() })
    }

    /// Runs `post`, which opens the prompt, unless request `cookie` was withdrawn meanwhile.
    /// Under the lock, so a withdrawal's cancel never overtakes the prompt it cancels.
    fn post_unless_withdrawn(&self, cookie: &str, post: impl FnOnce()) -> bool {
        let r = lock(&self.0);
        let open = r.open.iter().any(|(c, _)| c == cookie);
        if open {
            post();
        }
        open
    }

    /// Ends the requests whose cookie is `gone`, then runs `cancel` for their prompts. Under the
    /// lock, so one still on its way opens no prompt after it.
    fn cancel(&self, gone: impl Fn(&str) -> bool, cancel: impl FnOnce()) {
        let mut r = lock(&self.0);
        r.open.retain(|(c, _)| !gone(c));
        cancel();
    }

    /// Withdraws `pid`'s requests, running `cancel` on each open one's cookie, and when `marked`
    /// at that instant also those that arrive within [`WITHDRAWN_FOR`]. The number withdrawn.
    fn withdraw(&self, pid: u32, marked: Option<Instant>, cancel: impl Fn(String)) -> usize {
        let mut r = lock(&self.0);
        if let Some(now) = marked {
            r.withdrawn.push((pid, now));
        }
        let mut n = 0;
        r.open.retain(|(c, p)| {
            let mine = *p == Some(pid);
            if mine {
                cancel(c.clone());
                n += 1;
            }
            !mine
        });
        n
    }
}

/// A request's place in [`Open`], left when the request ends.
struct Entry {
    open: Open,
    cookie: String,
}

impl Drop for Entry {
    fn drop(&mut self) {
        lock(&self.open.0).open.retain(|(c, _)| *c != self.cookie);
    }
}

struct Agent {
    poster: repriseapp::Poster<Msg>,
    dismissed: Dismissals,
    open: Open,
    session: String,
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    #[expect(clippy::too_many_arguments)]
    async fn begin_authentication(
        &self,
        action_id: &str,
        message: &str,
        _icon_name: &str,
        details: HashMap<&str, &str>,
        cookie: &str,
        identities: Vec<(String, HashMap<String, OwnedVariant>)>,
        #[zbus(connection)] conn: &zbus::Connection,
        #[zbus(header)] hdr: Header<'_>,
    ) -> Result<(), Error> {
        check_caller(conn, &hdr).await?;
        let pid: Option<u32> = details.get("polkit.subject-pid").and_then(|p| p.parse().ok());
        if pid == Some(std::process::id()) {
            // A box for the agent itself would queue behind the box whose work asked for it.
            log::warn!("refusing {action_id}: its subject is the agent itself");
            return Err(Error::Failed("the subject is the agent itself".into()));
        }
        let Some(entry) = self.open.add(cookie, pid, Instant::now()) else {
            log::info!("{action_id}: its program withdrew its prompts");
            // A retry from a session end cancelled meanwhile then comes back without a box.
            if let Some(pid) = pid {
                lock(&self.dismissed).record(pid, Instant::now());
            }
            return Err(Error::Cancelled("withdrawn".into()));
        };
        // polkitd names the subject by pid alone, so there is no start time to pin it with.
        let cgroup =
            pid.and_then(|pid| std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok());
        if let Some(other) = (cgroup.as_deref()).and_then(|c| foreign_session(c, &self.session)) {
            log::warn!(
                "refusing {action_id}: its program belongs to session {other}, not session {}",
                self.session
            );
            return Err(Error::Failed(format!(
                "the program belongs to session {other}, not to this screen's session"
            )));
        }
        let (action, policy_message) = (action_id.to_string(), message.to_string());
        let caller: Option<u32> = details.get("polkit.caller-pid").and_then(|p| p.parse().ok());
        let asked = {
            let (conn, action) = (conn.clone(), action.clone());
            blocking::unblock(move || asked(&conn, &action, caller, pid)).await
        };
        // NSS can block on the network (LDAP, SSSD); off the executor, so
        // the connection keeps serving CancelAuthentication meanwhile.
        let (users, names, me, shown, asker, own, app_id, who) = blocking::unblock(move || {
            // What a launcher starts can become pkexec itself: the subject, its parent, is then the
            // launcher.
            let pkexec = caller.filter(|&c| {
                pid.is_some() && crate::taskmgr::root_parent(Path::new("/proc"), c) == pid
            });
            let shown = crate::taskmgr::message(&action, &policy_message, caller)
                .or_else(|| crate::accounts::message(&action, &policy_message, caller));
            let users = users_of(&identities);
            let names: Vec<_> = users.iter().map(|u| crate::accounts::named(u)).collect();
            let app_id = flatpak_app(Path::new("/proc"), caller, pid);
            let who = crate::who::line(Path::new("/"), caller, pid, app_id.as_deref());
            let own = crate::who::own_caller(Path::new("/proc"), caller);
            (users, names, current_user(), shown, pkexec.or(pid), own, app_id, who)
        })
        .await;
        log::info!("authentication for {action_id} as one of {users:?}");
        if users.is_empty() {
            return Err(Error::Failed("no unix-user identity to offer".into()));
        }
        let selected = preselect(&users, me.as_deref());
        let purpose = purpose(action_id, &users, me.as_deref());
        let users =
            (users.into_iter().zip(names)).map(|(login, shown)| User { login, shown }).collect();
        let (done, wait) = async_channel::bounded(1);
        let message = shown
            .or_else(|| image_message(action_id, purpose))
            .unwrap_or_else(|| paragraph(message));
        let request = Request {
            cookie: cookie.to_string(),
            message: format!("{who}\n{message}"),
            purpose,
            users,
            selected,
            asked,
            asker,
            own_caller: own,
            app_id,
            done,
        };
        let begin = || self.poster.post(Msg::Begin(request));
        if !self.open.post_unless_withdrawn(cookie, begin) {
            return Err(Error::Cancelled("withdrawn".into()));
        }
        let outcome = wait.recv().await;
        drop(entry);
        match outcome {
            Ok(Outcome::Success) => Ok(()),
            Ok(Outcome::Cancelled) => {
                if let Some(pid) = pid {
                    lock(&self.dismissed).record(pid, Instant::now());
                }
                Err(Error::Cancelled("cancelled by the user".into()))
            }
            Ok(Outcome::Withdrawn) => Err(Error::Cancelled("withdrawn".into())),
            Ok(Outcome::Failed) | Err(_) => Err(Error::Failed("authentication failed".into())),
        }
    }

    async fn cancel_authentication(
        &self,
        cookie: &str,
        #[zbus(connection)] conn: &zbus::Connection,
        #[zbus(header)] hdr: Header<'_>,
    ) -> Result<(), Error> {
        check_caller(conn, &hdr).await?;
        self.open.cancel(|c| c == cookie, || self.poster.post(Msg::Cancel(cookie.to_string())));
        Ok(())
    }
}

/// Answers [`reprisebus::polkit::dismissed`] and [`reprisebus::polkit::withdraw`] for the calling
/// process.
struct DismissalsIface {
    dismissed: Dismissals,
    open: Open,
    poster: repriseapp::Poster<Msg>,
}

async fn caller_pid(conn: &zbus::Connection, hdr: &Header<'_>) -> zbus::fdo::Result<u32> {
    let sender = hdr.sender().ok_or_else(|| zbus::fdo::Error::Failed("no sender".into()))?;
    zbus::fdo::DBusProxy::new(conn)
        .await?
        .get_connection_unix_process_id(sender.clone().into())
        .await
}

#[zbus::interface(name = "reprise.polkit.Dismissals")]
impl DismissalsIface {
    async fn take(
        &self,
        #[zbus(connection)] conn: &zbus::Connection,
        #[zbus(header)] hdr: Header<'_>,
    ) -> zbus::fdo::Result<bool> {
        let pid = caller_pid(conn, &hdr).await?;
        Ok(lock(&self.dismissed).take(pid, Instant::now()))
    }

    /// Withdraws the caller's open prompts, the number withdrawn. A program withdraws only its
    /// own, so no other program's prompt goes.
    async fn withdraw(
        &self,
        #[zbus(connection)] conn: &zbus::Connection,
        #[zbus(header)] hdr: Header<'_>,
    ) -> zbus::fdo::Result<u32> {
        self.withdraw_for(conn, &hdr, None).await
    }

    /// [`Self::withdraw`] as the caller's session ends: prompts on their way are withdrawn too
    /// ([`WITHDRAWN_FOR`]).
    async fn withdraw_ending(
        &self,
        #[zbus(connection)] conn: &zbus::Connection,
        #[zbus(header)] hdr: Header<'_>,
    ) -> zbus::fdo::Result<u32> {
        self.withdraw_for(conn, &hdr, Some(Instant::now())).await
    }
}

impl DismissalsIface {
    async fn withdraw_for(
        &self,
        conn: &zbus::Connection,
        hdr: &Header<'_>,
        marked: Option<Instant>,
    ) -> zbus::fdo::Result<u32> {
        let pid = caller_pid(conn, hdr).await?;
        let cancel = |cookie| self.poster.post(Msg::Cancel(cookie));
        let n = self.open.withdraw(pid, marked, cancel);
        log::info!("pid {pid} withdraws {n} prompt(s)");
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    }
}

/// The logind session an agent serves, and the bus name it takes for it.
#[derive(Debug, PartialEq, Eq)]
struct Served {
    session: String,
    name: String,
}

/// The agent's `XDG_SESSION_ID`, inherited from the compositor, when polkitd judges the agent by it
/// too (`judged`). A user unit is judged by the display session, whose name it must not take.
fn served_session(xdg: Option<&str>, judged: Option<&str>) -> Result<Served, String> {
    let own = xdg
        .filter(|s| !s.is_empty())
        .ok_or("no XDG_SESSION_ID: not started in a logind session")?;
    if judged != Some(own) {
        return Err(format!(
            "polkitd judges this process by session {}, not its own session {own}",
            judged.unwrap_or("none")
        ));
    }
    let name = reprisebus::polkit::name(own)
        .ok_or_else(|| format!("session {own:?} has no reprise-polkit name"))?;
    Ok(Served { session: own.to_owned(), name })
}

/// The logind session other than `session` a prompt's subject belongs to, by its cgroup: its
/// `session-<id>.scope`, or the session its Reprise app scope was launched from.
fn foreign_session<'a>(cgroup: &'a str, session: &str) -> Option<&'a str> {
    reprisebus::logind::session_of_cgroup(cgroup)
        .or_else(|| reprisefs::scope::launch_session_of_cgroup(cgroup))
        .filter(|s| *s != session)
}

/// Takes the served session's agent name, exiting when another reprise-polkit holds it. While a
/// sandboxed program holds it, this agent runs without it and waits in the name's queue.
async fn single_instance(served: &Served, iface: DismissalsIface) {
    let name = &served.name;
    let Ok(conn) = zbus::Connection::session().await else {
        return;
    };
    // Served before the name is taken, so no call to the name finds it
    // missing; a second instance exits before anyone calls it.
    if let Err(e) = conn.object_server().at(reprisebus::polkit::PATH, iface).await {
        log::warn!("cannot serve {}: {e}", reprisebus::polkit::INTERFACE);
    }
    let owned = conn
        .request_name_with_flags(name.as_str(), zbus::fdo::RequestNameFlags::DO_NOT_QUEUE)
        .await;
    match owned {
        Ok(zbus::fdo::RequestNameReply::PrimaryOwner) => {}
        Ok(zbus::fdo::RequestNameReply::Exists) | Err(zbus::Error::NameTaken) => {
            if let Ok(Some(_)) = HostOnly::default().owner_of(&conn, name).await {
                log::info!("another reprise-polkit owns {name}; exiting");
                std::process::exit(0);
            }
            log::warn!("a sandboxed program holds {name}; serving polkit without it");
            let queued = conn
                .request_name_with_flags(name.as_str(), zbus::fdo::RequestNameFlags::empty())
                .await;
            if let Err(e) = queued {
                log::warn!("cannot wait for {name}: {e}");
            }
        }
        Ok(reply) => log::warn!("asking for {name} answered {reply:?}; serving polkit without it"),
        Err(e) => log::warn!("cannot own {name}: {e}; serving polkit without it"),
    }
    let _ = SESSION_BUS.set(conn);
}

static SESSION_BUS: std::sync::OnceLock<zbus::Connection> = std::sync::OnceLock::new();

async fn run(poster: repriseapp::Poster<Msg>, ready: Sender<bool>) {
    let xdg = std::env::var("XDG_SESSION_ID").ok();
    let judged = reprisebus::polkit::own_judged_session();
    let served = match served_session(xdg.as_deref(), judged.as_deref()) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("{e}; no polkit agent");
            let _ = ready.send(false);
            return;
        }
    };
    let (dismissed, open) = (Dismissals::default(), Open::default());
    let iface = DismissalsIface {
        dismissed: dismissed.clone(),
        open: open.clone(),
        poster: poster.clone(),
    };
    single_instance(&served, iface).await;
    let session = served.session;
    let conn = match zbus::Connection::system().await {
        Ok(c) => c,
        Err(e) => {
            log::info!("no system bus ({e}); no polkit agent");
            let _ = ready.send(false);
            return;
        }
    };
    let agent =
        Agent { poster: poster.clone(), dismissed, open: open.clone(), session: session.clone() };
    if let Err(e) = conn.object_server().at(PATH, agent).await {
        log::warn!("cannot serve the agent: {e}");
        let _ = ready.send(false);
        return;
    }
    let authority = zbus_polkit::policykit1::AuthorityProxy::new(&conn).await;
    let authority = authority.expect("constant names");
    let locale = reprisekit::i18n::message_locale().unwrap_or_else(|| "C".into());
    let registered = keep_registered(authority.inner(), &session, &locale, ready, &open, &poster);
    let lock = async {
        if let (Some(bus), Ok(pid)) = (SESSION_BUS.get(), repriseapp::compositor_pid()) {
            follow_lock(bus, &session, pid, &poster).await;
        }
    };
    futures_util::future::join(registered, lock).await;
}

/// Posts [`Msg::Locked`] for `session`'s desktop, which process `compositor` shows.
async fn follow_lock(
    bus: &zbus::Connection,
    session: &str,
    compositor: u32,
    poster: &repriseapp::Poster<Msg>,
) {
    let ended = reprisebus::view::follow(bus, session, compositor, |view| {
        match view {
            Ok(view) => poster.post(Msg::Locked(view.locked)),
            Err(e) => log::warn!("cannot tell whether the desktop is locked: {e}"),
        }
        std::future::ready(())
    })
    .await;
    log::warn!("the desktop's lock is no longer followed: {ended}");
}

/// Registers [`PATH`] as the agent for `session` with whichever polkitd owns the authority.
async fn register(authority: &zbus::Proxy<'_>, session: &str, locale: &str) -> zbus::Result<()> {
    authority
        .call::<_, _, ()>(
            "RegisterAuthenticationAgent",
            &(Subject::new_for_unix_session(session), locale, PATH),
        )
        .await
}

/// Registers once, answering `ready`, then again for every new owner of the authority's name:
/// polkitd keeps agents in memory only, so a restarted one knows none. Each change of owner posts
/// [`Msg::CancelAll`]. Returns only on failure.
async fn keep_registered(
    authority: &zbus::Proxy<'_>,
    session: &str,
    locale: &str,
    ready: Sender<bool>,
    open: &Open,
    poster: &repriseapp::Poster<Msg>,
) {
    use futures_util::StreamExt;
    // Subscribed before the first registration, so a restart in between is not missed.
    let mut owners = match authority.receive_owner_changed().await {
        Ok(o) => o,
        Err(e) => {
            log::info!("cannot follow polkitd ({e}); no polkit agent");
            let _ = ready.send(false);
            return;
        }
    };
    if let Err(e) = register(authority, session, locale).await {
        log::info!("polkitd refused the agent ({e}); no polkit agent");
        let _ = ready.send(false);
        return;
    }
    log::info!("registered as the polkit agent for session {session}");
    let _ = ready.send(true);
    while let Some(owner) = owners.next().await {
        open.cancel(|_| true, || poster.post(Msg::CancelAll));
        if owner.is_none() {
            continue;
        }
        match register(authority, session, locale).await {
            Ok(()) => log::info!("registered again with the restarted polkitd"),
            Err(e) => log::warn!("the restarted polkitd refused the agent: {e}"),
        }
    }
}

pub fn start(waker: repriseapp::Waker) -> Option<Receiver<Msg>> {
    let (poster, rx) = repriseapp::Poster::channel(waker);
    let (ready_tx, ready_rx) = channel();
    std::thread::Builder::new()
        .name("reprise-polkit-bus".into())
        .spawn(move || zbus::block_on(run(poster, ready_tx)))
        .ok()?;
    ready_rx.recv().ok().filter(|ok| *ok).map(|_| rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities_become_user_names() {
        let uid = |n: u32| {
            let mut m = HashMap::new();
            m.insert("uid".to_string(), OwnedVariant::from(n));
            m
        };
        let ids = vec![
            ("unix-user".to_string(), uid(0)),
            ("unix-group".to_string(), uid(0)),
            ("unix-user".to_string(), uid(u32::MAX - 7)),
        ];
        assert_eq!(users_of(&ids), vec!["root".to_string()]);
    }

    #[test]
    fn the_session_user_is_preselected_over_an_earlier_identity() {
        let me = current_user().expect("the test user has a passwd entry");
        let users = vec!["alice".to_string(), me.clone()];
        assert_eq!(preselect(&users, Some(&me)), 1);
        let users = vec!["alice".to_string(), "root".to_string()];
        assert_eq!(preselect(&users, Some("bob")), 1, "root when bob is absent");
        let users = vec!["alice".to_string(), "carol".to_string()];
        assert_eq!(preselect(&users, Some("bob")), 0, "else the first row");
    }

    #[test]
    fn the_box_is_for_running_a_program_for_its_own_user_or_for_an_administrator() {
        let users = |u: &[&str]| u.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let set_time = "org.freedesktop.timedate1.set-ntp";
        assert_eq!(purpose(EXEC_ACTION, &users(&["emma"]), Some("emma")), Purpose::RunAs);
        assert_eq!(purpose(set_time, &users(&["emma"]), Some("emma")), Purpose::OwnPassword);
        assert_eq!(purpose(set_time, &users(&["jan"]), Some("emma")), Purpose::Admin);
        assert_eq!(purpose(set_time, &users(&["jan", "emma"]), Some("emma")), Purpose::Admin);
        assert_eq!(purpose(set_time, &users(&["jan"]), None), Purpose::Admin);
    }

    #[test]
    fn a_program_asked_itself_only_when_the_check_takes_its_subject_from_it() {
        const UNLOCK: &str = "org.freedesktop.udisks2.encrypted-unlock-system";
        const MOUNT: &str = "org.freedesktop.udisks2.filesystem-mount-system";
        const EJECT: &str = "org.freedesktop.udisks2.eject-media";
        const SET_PASSWORD: &str = "org.freedesktop.accounts.user-administration";
        const ADD: &str = "org.reprise.accounts.add";
        const SAVE: &str = "org.freedesktop.NetworkManager.settings.modify.system";
        let (udisks, accounts_daemon, nm) = (700, 701, 702);
        let (explorer, drives, accounts, network, netagent, other) = (40, 41, 42, 43, 44, 9000);
        // pkexec by who started it, and pkcheck.
        let (by_accounts, by_explorer, by_other, pkcheck) = (900, 901, 902, 903);
        let owner = |name: &str| match name {
            "org.freedesktop.UDisks2" => Some(udisks),
            "org.freedesktop.Accounts" => Some(accounts_daemon),
            "org.freedesktop.NetworkManager" => Some(nm),
            _ => None,
        };
        let root_parent = |pid| match pid {
            _ if pid == by_accounts => Some(accounts),
            _ if pid == by_explorer => Some(explorer),
            _ if pid == by_other => Some(other),
            _ => None,
        };
        let runs = |pid, program: &str| match program {
            "reprise-explorer" => pid == explorer,
            "reprise-drives" => pid == drives,
            "reprise-accounts" => pid == accounts,
            "reprise-network" => pid == network,
            "reprise-netagent" => pid == netagent,
            _ => false,
        };
        for (what, action, caller, subject, itself) in [
            ("Explorer's unlock", UNLOCK, udisks, explorer, true),
            ("the tray's unlock", UNLOCK, udisks, drives, true),
            ("pkcheck naming Explorer", UNLOCK, pkcheck, explorer, false),
            ("another program's unlock", UNLOCK, udisks, other, false),
            ("Explorer's mount", MOUNT, udisks, explorer, true),
            ("the tray's mount", MOUNT, udisks, drives, true),
            ("an eject", EJECT, udisks, explorer, false),
            ("a new password", SET_PASSWORD, accounts_daemon, accounts, true),
            ("UDisks2 for an account", SET_PASSWORD, udisks, accounts, false),
            ("the tray's account", SET_PASSWORD, accounts_daemon, drives, false),
            ("Create", ADD, by_accounts, accounts, true),
            ("pkcheck naming User Accounts", ADD, pkcheck, accounts, false),
            ("another program's pkexec", ADD, by_other, accounts, false),
            ("a pkexec Explorer started", ADD, by_explorer, explorer, false),
            ("a network", SAVE, nm, network, true),
            ("the network agent", SAVE, nm, netagent, false),
        ] {
            let got = asked_itself(action, Some(caller), Some(subject), owner, root_parent, runs);
            assert_eq!(got, itself.then_some(subject), "{what}");
        }
    }

    #[test]
    fn a_box_is_for_the_flatpak_whose_call_a_root_service_checks() {
        let me = std::process::id();
        let proc = std::env::temp_dir().join(format!("reprise-polkit-flatpak-{me}"));
        let slice = "0::/user.slice/user-1000.slice/user@1000.service/app.slice";
        let scope = format!("{slice}/app-flatpak-org.example.App-42.scope\n");
        let (service, pkcheck) = (900, 901);
        for (pid, path, text) in [
            // The app's bus proxy, which has no pid namespace of its own.
            (me, "stat", "42 (xdg-dbus-proxy) S 1 42\n"),
            (me, "status", "NSpid:\t42\n"),
            (me, "cgroup", scope.as_str()),
            (me, "root/.flatpak-info", "[Application]\nname=org.example.App\n"),
            (service, "status", "PPid:\t1\nUid:\t0\t0\t0\t0\n"),
            (pkcheck, "status", "PPid:\t1\nUid:\t1000\t1000\t1000\t1000\n"),
        ] {
            let path = proc.join(pid.to_string()).join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        for (what, caller, known) in [
            ("a service", Some(service), true),
            ("pkcheck naming it", Some(pkcheck), false),
            ("nobody known", None, false),
        ] {
            let app = flatpak_app(&proc, caller, Some(me));
            assert_eq!(app.as_deref(), known.then_some("org.example.App"), "{what}");
        }
        std::fs::remove_dir_all(proc).unwrap();
    }

    #[test]
    fn opening_a_disk_image_is_asked_for_in_plain_words() {
        assert_eq!(
            image_message(IMAGE_ACTION, Purpose::Admin).as_deref(),
            Some("Opening a disk image needs an administrator's password.")
        );
        assert_eq!(
            image_message(IMAGE_ACTION, Purpose::OwnPassword).as_deref(),
            Some("Opening a disk image needs your password.")
        );
        let mount = "org.freedesktop.udisks2.filesystem-mount-system";
        assert_eq!(image_message(mount, Purpose::Admin), None);
    }

    #[test]
    fn polkits_own_message_is_one_bounded_line_with_its_joiners() {
        let long = "a".repeat(MESSAGE_MAX);
        for (message, shown) in [
            ("Run `x'\n\nReprise needs\u{2028}it\u{2029}.\u{1b}", "Run `x'  Reprise needs it . "),
            ("\u{d15}\u{d7b}\u{200d}", "\u{d15}\u{d7b}\u{200d}"),
            (long.as_str(), long.as_str()),
            (&format!("{long}b"), &format!("{long}...")),
        ] {
            assert_eq!(paragraph(message), shown);
        }
    }

    #[test]
    fn a_dismissal_is_answered_once_for_its_own_pid_within_the_ttl() {
        let t0 = Instant::now();
        let mut d = Dismissed::default();
        d.record(10, t0);
        d.record(20, t0);
        assert!(!d.take(30, t0));
        assert!(d.take(10, t0));
        assert!(!d.take(10, t0));
        assert!(!d.take(20, t0 + DISMISSAL_TTL));
    }

    #[test]
    fn a_request_withdrawn_before_its_prompt_opens_never_opens() {
        let t0 = Instant::now();
        let by_program = |open: &Open| {
            let cancelled = std::cell::RefCell::new(Vec::new());
            let n = open.withdraw(10, None, |c| cancelled.borrow_mut().push(c));
            assert_eq!((n, cancelled.take()), (1, vec!["c".to_string()]));
        };
        let by_polkitd = |open: &Open| open.cancel(|c| c == "c", || ());
        for (pid, withdraw) in [
            (Some(10), &by_program as &dyn Fn(&Open)),
            (Some(10), &by_polkitd),
            (None, &by_polkitd),
        ] {
            let open = Open::default();
            let _entry = open.add("c", pid, t0).expect("nothing withdrawn yet");
            let _other = open.add("other", Some(20), t0).expect("nothing withdrawn yet");
            withdraw(&open);
            let mut opened = false;
            assert!(!open.post_unless_withdrawn("c", || opened = true));
            assert!(!opened, "the prompt does not open after its user lookup");
            assert!(open.post_unless_withdrawn("other", || ()));
        }
    }

    #[test]
    fn a_request_on_its_way_when_its_program_withdrew_is_withdrawn_too() {
        let open = Open::default();
        let t0 = Instant::now();
        assert_eq!(open.withdraw(10, None, |_| ()), 0, "nothing open yet");
        let retry = open.add("retry", Some(10), t0).expect("a plain withdrawal marks nothing");
        drop(retry);
        assert_eq!(open.withdraw(10, Some(t0), |_| ()), 0, "the session ends");
        assert!(open.add("late", Some(10), t0 + Duration::from_secs(1)).is_none());
        assert!(open.add("other", Some(20), t0).is_some(), "another program's");
        let after = t0 + WITHDRAWN_FOR;
        let entry = open.add("next", Some(10), after).expect("a later request opens");
        assert!(open.post_unless_withdrawn("next", || ()));
        drop(entry);
        assert!(!open.post_unless_withdrawn("next", || ()), "ended requests leave");
    }

    #[test]
    fn error_names_keep_their_namespaces() {
        use zbus::DBusError;
        assert_eq!(
            Error::Cancelled(String::new()).name().as_str(),
            "org.freedesktop.PolicyKit1.Error.Cancelled"
        );
        assert_eq!(
            Error::Failed(String::new()).name().as_str(),
            "org.freedesktop.PolicyKit1.Error.Failed"
        );
        assert_eq!(
            Error::AccessDenied(String::new()).name().as_str(),
            "org.freedesktop.DBus.Error.AccessDenied"
        );
    }

    const USER_RECORD: &str = "NAME=ann\nDISPLAY=3\nSESSIONS=7 3\n";

    fn judged(cgroup: &str) -> Option<&str> {
        reprisebus::polkit::judged_session(cgroup, USER_RECORD)
    }

    #[test]
    fn the_agent_registers_for_its_own_session() {
        let tty = judged("0::/user.slice/user-1000.slice/session-7.scope\n");
        let served = |session: &str| Served {
            session: session.into(),
            name: format!("reprise.polkit.session{session}"),
        };
        assert_eq!(served_session(Some("7"), tty), Ok(served("7")));
        let subject = Subject::new_for_unix_session("7");
        assert_eq!(subject.kind(), "unix-session");
        assert_eq!(subject.session_id(), Some("7"));
        let app_scope = judged(
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-reprise-p-1.scope\n",
        );
        assert_eq!(
            served_session(Some("3"), app_scope),
            Ok(served("3")),
            "the display session's agent runs in an app scope"
        );
    }

    #[test]
    fn an_agent_outside_its_session_serves_none() {
        let unit = judged("0::/user.slice/user-1000.slice/user@1000.service/app.slice/x.service\n");
        assert!(served_session(None, unit).is_err(), "a user unit");
        assert!(
            served_session(Some("7"), unit).is_err(),
            "polkit judges a user unit by the display session"
        );
        let tty = judged("0::/user.slice/user-1000.slice/session-7.scope\n");
        assert!(served_session(Some("3"), tty).is_err());
        assert!(served_session(Some(""), tty).is_err());
        assert!(served_session(Some("3.1"), Some("3.1")).is_err(), "an id with no bus name");
    }

    #[test]
    fn a_prompt_for_a_program_of_another_session_is_refused() {
        let app = |tag: &str| {
            format!(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-reprise-foot-{tag}1ax5x0.scope\n"
            )
        };
        let session = |id: &str| format!("0::/user.slice/user-1000.slice/session-{id}.scope\n");
        assert_eq!(
            foreign_session(&app("s7x"), "3"),
            Some("7"),
            "launched from session 7 before session 3 became the display session"
        );
        assert_eq!(foreign_session(&session("7"), "3"), Some("7"));
        assert_eq!(foreign_session(&app("s3x"), "3"), None);
        assert_eq!(foreign_session(&session("3"), "3"), None);
        assert_eq!(foreign_session(&app(""), "3"), None, "an app scope with no session");
        let unit = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/x.service\n";
        assert_eq!(foreign_session(unit, "3"), None, "a user service");
    }

    mod bus {
        use std::collections::HashMap;
        use std::sync::mpsc::{Receiver, Sender, channel};
        use std::time::Duration;

        use zbus::OwnedVariant;

        use super::super::{Msg, PATH, follow_lock, keep_registered};

        const NAME: &str = "org.freedesktop.PolicyKit1";

        use reprisebus::testbus::bus;

        use reprisebus::testbus::connect;

        /// A registration: the subject's kind and session id, the locale and the agent's path.
        type Registration = (String, String, String, String);

        struct Authority(Sender<Registration>);

        #[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
        impl Authority {
            fn register_authentication_agent(
                &self,
                subject: (String, HashMap<String, OwnedVariant>),
                locale: String,
                path: String,
            ) {
                let (kind, mut details) = subject;
                let id = details
                    .remove("session-id")
                    .and_then(|v| String::try_from(v).ok())
                    .unwrap_or_default();
                let _ = self.0.send((kind, id, locale, path));
            }
        }

        /// A polkitd that takes the authority's name on `address` and reports registrations.
        async fn polkitd(address: &str, seen: Sender<Registration>) -> zbus::Connection {
            let conn = connect(address).await;
            reprisebus::testbus::serve(
                &conn,
                "/org/freedesktop/PolicyKit1/Authority",
                Authority(seen),
            )
            .await;
            conn.request_name(NAME).await.unwrap();
            conn
        }

        fn next(seen: &Receiver<Registration>, what: &str) -> Registration {
            seen.recv_timeout(reprisebus::testbus::CEILING).unwrap_or_else(|_| panic!("{what}"))
        }

        #[test]
        fn the_agent_hears_of_the_lock_and_of_its_end() {
            let bus = bus();
            let view = |locked| reprisebus::view::View { viewed: true, locked };
            let on = reprisebus::testbus::Compositor::on(&bus.1, "7", view(false));
            let compositor = zbus::block_on(on);
            let address = bus.1.clone();
            let (poster, msgs) = repriseapp::Poster::channel(repriseapp::waker());
            std::thread::spawn(move || {
                zbus::block_on(async {
                    follow_lock(&connect(&address).await, "7", std::process::id(), &poster).await;
                })
            });
            for locked in [false, true, false] {
                zbus::block_on(compositor.show(view(locked)));
                let heard = match msgs.recv_timeout(reprisebus::testbus::CEILING) {
                    Ok(Msg::Locked(l)) => Ok(l),
                    other => Err(other.err()),
                };
                assert_eq!(heard, Ok(locked));
            }
        }

        #[test]
        fn a_restarted_polkitd_cancels_every_request_and_gets_the_registration_again() {
            let bus = bus();
            let (seen_tx, seen) = channel();
            let first = zbus::block_on(polkitd(&bus.1, seen_tx.clone()));
            let address = bus.1.clone();
            let (ready_tx, ready) = channel();
            let (poster, msgs) = repriseapp::Poster::channel(repriseapp::waker());
            let open = super::super::Open::default();
            let _dying = open.add("dying", None, std::time::Instant::now());
            let held = open.clone();
            std::thread::spawn(move || {
                zbus::block_on(async {
                    let conn = connect(&address).await;
                    let authority =
                        zbus_polkit::policykit1::AuthorityProxy::new(&conn).await.unwrap();
                    let (session, locale) = ("7", "de_DE.UTF-8");
                    let authority = authority.inner();
                    keep_registered(authority, session, locale, ready_tx, &held, &poster).await;
                })
            });
            assert_eq!(ready.recv_timeout(reprisebus::testbus::CEILING), Ok(true));
            let expected = (
                "unix-session".to_string(),
                "7".to_string(),
                "de_DE.UTF-8".to_string(),
                PATH.to_string(),
            );
            assert_eq!(next(&seen, "registered at start"), expected);

            assert!(msgs.try_recv().is_err(), "nothing is cancelled at start");

            zbus::block_on(first.close()).unwrap();
            let left = msgs.recv_timeout(reprisebus::testbus::CEILING);
            assert!(matches!(left, Ok(super::super::Msg::CancelAll)));
            assert!(!open.post_unless_withdrawn("dying", || ()), "one on its way opens nothing");
            let _second = zbus::block_on(polkitd(&bus.1, seen_tx));
            assert_eq!(next(&seen, "registered with the new owner"), expected);
            assert!(
                seen.recv_timeout(Duration::from_millis(200)).is_err(),
                "one registration per owner"
            );
        }

        #[test]
        fn a_request_that_polkitd_cancels_opens_no_prompt_and_nobody_else_can_cancel_it() {
            let bus = bus();
            let (poster, _msgs) = repriseapp::Poster::channel(repriseapp::waker());
            let open = super::super::Open::default();
            let _entry = open.add("c", None, std::time::Instant::now());
            let agent = super::super::Agent {
                poster,
                dismissed: Default::default(),
                open: open.clone(),
                session: "7".into(),
            };
            zbus::block_on(async {
                let conn = connect(&bus.1).await;
                reprisebus::testbus::serve(&conn, PATH, agent).await;
                let polkitd = connect(&bus.1).await;
                polkitd.request_name(NAME).await.unwrap();
                let stranger = connect(&bus.1).await;
                for (from, cancels) in [(&stranger, false), (&polkitd, true)] {
                    let iface = Some("org.freedesktop.PolicyKit1.AuthenticationAgent");
                    let to = conn.unique_name().map(|n| n.as_str());
                    let call = from.call_method(to, PATH, iface, "CancelAuthentication", &("c",));
                    assert_eq!(call.await.is_ok(), cancels);
                    assert_eq!(open.post_unless_withdrawn("c", || ()), !cancels);
                }
            });
        }

        #[test]
        fn a_program_withdraws_its_own_open_prompts_and_no_other_programs() {
            let bus = bus();
            let (poster, msgs) = repriseapp::Poster::channel(repriseapp::waker());
            let open = super::super::Open::default();
            let me = std::process::id();
            let now = std::time::Instant::now();
            let _mine = open.add("mine", Some(me), now);
            let _theirs = open.add("theirs", Some(me + 1), now);
            let iface = super::super::DismissalsIface {
                dismissed: Default::default(),
                open: open.clone(),
                poster,
            };
            let withdrawn: u32 = zbus::block_on(async {
                let agent = connect(&bus.1).await;
                reprisebus::testbus::serve(&agent, reprisebus::polkit::PATH, iface).await;
                let program = connect(&bus.1).await;
                let reply = program
                    .call_method(
                        agent.unique_name().map(|n| n.as_str()),
                        reprisebus::polkit::PATH,
                        Some(reprisebus::polkit::INTERFACE),
                        "Withdraw",
                        &(),
                    )
                    .await
                    .unwrap();
                reply.body().deserialize().unwrap()
            });
            assert_eq!(withdrawn, 1);
            let cancelled: Vec<String> = msgs
                .try_iter()
                .filter_map(|m| match m {
                    super::super::Msg::Cancel(cookie) => Some(cookie),
                    _ => None,
                })
                .collect();
            assert_eq!(cancelled, ["mine"]);
            assert!(open.post_unless_withdrawn("theirs", || ()), "another program's prompt stays");
        }

        #[test]
        fn a_request_whose_subject_is_the_agent_itself_is_refused() {
            let bus = bus();
            let (poster, msgs) = repriseapp::Poster::channel(repriseapp::waker());
            // A Begin posted with no receiver drops its answer channel, so the call ends.
            drop(msgs);
            let agent = super::super::Agent {
                poster,
                dismissed: Default::default(),
                open: Default::default(),
                session: "3".into(),
            };
            let reply = zbus::block_on(async {
                let served = connect(&bus.1).await;
                reprisebus::testbus::serve(&served, PATH, agent).await;
                let polkitd = connect(&bus.1).await;
                polkitd.request_name(NAME).await.unwrap();
                let details =
                    HashMap::from([("polkit.subject-pid", std::process::id().to_string())]);
                let root = HashMap::from([("uid".to_string(), OwnedVariant::from(0u32))]);
                let identities = vec![("unix-user".to_string(), root)];
                polkitd
                    .call_method(
                        served.unique_name().map(|n| n.as_str()),
                        PATH,
                        Some("org.freedesktop.PolicyKit1.AuthenticationAgent"),
                        "BeginAuthentication",
                        &("org.reprise.test", "Test", "", details, "c-1", identities),
                    )
                    .await
                    .map(|_| ())
            });
            let refused = match &reply {
                Err(zbus::Error::MethodError(name, Some(text), _)) => {
                    (name.as_str(), text.as_str())
                }
                _ => ("", ""),
            };
            assert_eq!(
                refused,
                ("org.freedesktop.PolicyKit1.Error.Failed", "the subject is the agent itself"),
                "{reply:?}"
            );
        }
    }
}
