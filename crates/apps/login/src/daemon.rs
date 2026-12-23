//! The login manager's state machine: inputs from the greeter, the workers, the sessions and
//! logind go in, effects for the backends come out. It does no I/O and reads no clock.

use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use log::Level;
use repriselogin::account::{AccountReply, AccountRequest};
use repriselogin::front::{FrontEvent, FrontRequest};
use repriselogin::greeter::{
    ErrorKind, GreeterReply, GreeterRequest, Greeting, Keyboard, Note, Notice, PowerAction,
    UserEntry,
};
use repriselogin::machine::firstlayout::FirstOutput;
use repriselogin::machine::{LoginOutput, MachineConfig, ShownOutput};
use repriselogin::session::SessionRequest;
use repriselogin::throttle::{Attempt, Throttle};
use repriselogin::{GREETER_USER, Interface, frame};

use crate::greeterruns::{AfterGreeter, GreeterRuns, MAX_FAILURES};
use crate::remembered::Remembered;
use crate::table::{Route, SessionEntry, Sessions};
use crate::vt::{self, GREETER_VT, TEXT_LOGIN_VT};
use crate::worker::{AUTH_FAILED, FromWorker, Mode, ToWorker};

mod account;
mod power;
mod remote;
mod switching;

pub use power::{ADMIN_GROUPS, ADMIN_REFUSE_DELAY};
pub use remote::{
    FrontUnit, GONE_CHECK, HANDOVER_DEADLINE, Inhibit, LookUpKey, MAX_LOGINS, MAX_REMOTE_CHECKS,
    REFUSE_DELAY, StoredPassword,
};

/// A session that ends sooner than this after its start brings the greeter back with a notice.
pub const EARLY_END: Duration = Duration::from_secs(10);
/// How long a resumed session gets to drop its lock before the switch happens anyway.
pub const UNLOCK_WAIT: Duration = Duration::from_secs(1);
/// How long a worker gets from `Start` to `Started` before its login fails.
pub const START_WAIT: Duration = Duration::from_secs(30);
/// How long an account change's login password check gets before the change fails.
pub const ACCOUNT_WAIT: Duration = Duration::from_secs(25);
/// How long a login waits for the greeter's next request before it is cancelled.
pub const AUTH_WAIT: Duration = Duration::from_secs(5 * 60);
/// How many times an orphaned greeter's `TerminateSession` is tried before the login screen
/// comes up beside it.
pub const TERMINATE_TRIES: u32 = 4;
/// The wait before the first retry, doubled for each later one.
pub const TERMINATE_RETRY: Duration = Duration::from_secs(1);
/// How long a greeter told to end gets before its session is killed.
pub const KILL_WAIT: Duration = Duration::from_secs(5);
/// Most users one `Greeting` lists; fewer when their entries would not fit one frame.
pub const MAX_USERS: usize = 100;
/// The login screen's High Contrast switch changes at most once in this long; a request sooner
/// is dropped.
pub const HIGH_CONTRAST_EVERY: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WorkerId(pub u32);

/// What a worker is spawned for: `reprise-login --worker <mode>`, told the rest in `Begin`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub mode: Mode,
    pub user: String,
    /// The configured autologin user, for an `Autologin` job only.
    pub autologin_user: Option<String>,
    /// `[login] greeter_socket`, for a `Greeter` job only.
    pub greeter_socket: bool,
    /// The client's address, for a remote job only.
    pub rhost: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Timer {
    /// The wait for the resumed session's `LockedHint` to go false; the number tells one
    /// resume from the next.
    UnlockAck(u32),
    /// The wait for a worker's `Started` after its `Start`.
    Start(WorkerId),
    /// The `AUTH_WAIT` of the conversation of login worker `.0`.
    Auth(WorkerId),
    /// The next try at ending orphaned greeter session `.0`, or a session that lost its worker.
    Terminate(String),
    /// `KILL_WAIT` after greeter worker `.0` was told to end.
    GreeterKill(WorkerId),
    /// `REFUSE_DELAY` after front conn `.0`'s `Authenticate`.
    Refuse(u64),
    /// `ADMIN_REFUSE_DELAY` after the last answer to check worker `.0`'s conversation.
    AdminRefuse(WorkerId),
    /// `HANDOVER_DEADLINE` after front conn `.0`'s `Authenticate`.
    Handover(u64),
    /// `ACCOUNT_WAIT` after account check worker `.0` was spawned.
    Account(WorkerId),
    /// `end_disconnected_after` since background session `id` lost its last viewer.
    Disconnected { id: String, generation: u32 },
    /// The retry of the group look-ups for the front's list after one of them failed.
    Relist,
    /// `GONE_CHECK` after a round of the front's list found a stored password's account
    /// missing: the round that may drop it.
    GoneCheck,
}

/// logind failed to say which session seat0 shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatUnread;

#[derive(Debug, PartialEq)]
pub enum Input {
    /// A request from greeter worker `.0`'s connection; another greeter's is ignored.
    GreeterRequest(WorkerId, GreeterRequest),
    GreeterGone(WorkerId),
    /// Every message a worker sent before it exited arrives before its `WorkerExited`.
    Worker(WorkerId, FromWorker),
    /// The worker process exited, whatever its status: a greeter that was not told to leave
    /// counts as failed either way.
    WorkerExited(WorkerId),
    /// A request on session `id`'s link; `seat_active` is seat0's active session when it came.
    Session {
        id: String,
        request: SessionRequest,
        seat_active: Option<String>,
    },
    /// logind removed session `id`; `seat_active` is seat0's active session after that.
    SessionRemoved {
        id: String,
        seat_active: Result<Option<String>, SeatUnread>,
    },
    /// The leader of session `id`, last seen on seat0, exited and the session is closing or gone;
    /// a closing one sends no removal while any process of it runs. `seat_active` as above.
    SessionClosed {
        id: String,
        seat_active: Result<Option<String>, SeatUnread>,
    },
    /// seat0 shows session `id` on VT `vt`, at the start and after each change.
    SeatShows {
        id: String,
        vt: u16,
    },
    /// logind described a session it could not at recovery; `seat_active` is seat0's active
    /// session then.
    SessionRead {
        session: LogindSession,
        seat_active: Option<String>,
    },
    /// Session `id` of `uid` lost its login worker while logind keeps it open.
    SessionOrphaned {
        id: String,
        uid: u32,
    },
    /// logind's `TerminateSession(id)` failed; `seat_active` is seat0's active session.
    TerminateFailed {
        id: String,
        seat_active: Option<String>,
    },
    /// logind reports session `id`'s `LockedHint` false after an `UnlockSession`.
    Unlocked {
        id: String,
    },
    /// Session `id`'s `LockedHint` as logind reports it, at the start and on each change.
    LockedHint {
        id: String,
        locked: bool,
    },
    /// logind's `SwitchTo(vt)` failed.
    SwitchFailed {
        vt: u16,
    },
    /// The console moved to the login screen's VT.
    ConsoleOnGreeterVt,
    /// The console moved to VT `.0`, not the login screen's.
    ConsoleOnVt(u16),
    PowerDone(Result<(), String>),
    Timer(Timer),
    FrontLinked,
    FrontLost,
    /// A request on the front link; its `Ready` arrives as `FrontReady`.
    Front(FrontRequest),
    /// The front's `Ready` for `conn`, its socket held by the backend; `user` is the hand-over's.
    /// `peer` is the address the socket is connected to, `None` when it has none or the
    /// hand-over names another.
    FrontReady {
        conn: u64,
        user: String,
        peer: Option<IpAddr>,
    },
    /// The answer to `Effect::LookUp`: the account's uid, and whether it is in the group.
    /// `failed` marks a look-up that erred or ran past its wait, whose `uid` is `None` without
    /// saying the account is missing.
    Member {
        key: LookUpKey,
        uid: Option<u32>,
        member: bool,
        failed: bool,
    },
    /// `Effect::ResolveName` `id`'s uid; `None` for an unknown name, or, with `failed`, a look-up
    /// that failed or ran past its wait.
    Resolved {
        id: u32,
        uid: Option<u32>,
        failed: bool,
    },
    /// The link to `uid`'s hand-over socket is up; a new link's first `Viewers` follows.
    IntakeOpen {
        uid: u32,
    },
    IntakeLost {
        uid: u32,
    },
    /// The clients connected to `uid`'s session, as its reprise-rdp reports them.
    Viewers {
        uid: u32,
        count: u32,
    },
    /// Conn's session's server took its socket (`ok`), or it could not be passed on.
    Forwarded {
        conn: u64,
        ok: bool,
    },
    /// `MACHINE_CONFIG` was read again, on SIGHUP.
    ConfigReloaded(MachineConfig),
    /// `/etc/group` or `/etc/passwd` was written, so a group's members may have changed.
    AccountsChanged,
    /// A request on account link `link` from `uid`, whose account is `user`.
    Account {
        link: u64,
        uid: u32,
        user: String,
        request: AccountRequest,
    },
    /// The answer to `Effect::StorePasswords`.
    Stored {
        ok: bool,
    },
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    Reply(GreeterReply),
    Spawn {
        worker: WorkerId,
        job: Job,
    },
    ToWorker {
        worker: WorkerId,
        msg: ToWorker,
    },
    /// Closes the worker's socket and sends it SIGTERM: before `Started` the worker unwinds
    /// its PAM handle, after it the worker passes the signal on to the session.
    Kill(WorkerId),
    /// logind lists the session `id` `worker`'s `Started` named as `uid`'s, the authenticated
    /// one: the worker's exit reports that session orphaned while logind keeps it open as `uid`'s.
    SessionOf {
        worker: WorkerId,
        id: String,
        uid: u32,
    },
    SwitchTo(u16),
    Power(PowerAction),
    TerminateSession(String),
    /// Stops session `.0`'s scope through systemd, which also ends a closing session that
    /// `TerminateSession` leaves running.
    StopSession(String),
    /// logind's `UnlockSession`, answered by `Input::Unlocked`.
    UnlockSession(String),
    LockSession(String),
    /// SIGKILLs every process of session `.0`.
    KillSession(String),
    Arm {
        timer: Timer,
        after: Duration,
    },
    Remember(Remembered),
    /// Replaces `FIRST_LAYOUT`.
    FirstLayout(Vec<FirstOutput>),
    Disallocate(u16),
    Log(log::Level, String),
    ToFront(FrontEvent),
    /// Looks up `user`'s uid and whether it is a member of any of `groups`, answered by
    /// `Input::Member`.
    LookUp {
        key: LookUpKey,
        user: String,
        groups: Vec<String>,
    },
    /// Looks up the uid of a name the login screen entered, off the loop, answered by
    /// `Input::Resolved`.
    ResolveName {
        id: u32,
        name: String,
    },
    /// Opens the link to `uid`'s hand-over socket, answered by `IntakeOpen` once its server
    /// reports, or `IntakeLost`.
    OpenIntake {
        uid: u32,
    },
    /// Passes conn's socket and hand-over to `uid`'s session, answered by `Forwarded`.
    Forward {
        conn: u64,
        uid: u32,
    },
    /// Closes conn's socket if the backend holds it.
    DropConn {
        conn: u64,
    },
    /// The logind block inhibitor reprise-login holds from now on.
    Inhibit(Inhibit),
    /// Starts, restarts or stops the front's unit.
    Front(FrontUnit),
    /// Opens `uid`'s lost link again, retrying for a while, answered like `OpenIntake`.
    ReopenIntake {
        uid: u32,
    },
    /// Closes every hand-over link but those of `keep`.
    CloseIntakes {
        keep: BTreeSet<u32>,
    },
    /// Answers account link `link`, which then closes.
    AccountReply {
        link: u64,
        reply: AccountReply,
    },
    /// Replaces the Remote Desktop password store with these, answered by `Input::Stored`.
    StorePasswords(Vec<StoredPassword>),
}

/// A session as logind's `ListSessions` and session properties describe it.
#[derive(Clone, Debug, PartialEq)]
pub struct LogindSession {
    pub id: String,
    pub user: String,
    pub uid: u32,
    pub vt: u16,
    pub seat: String,
    pub class: String,
    pub service: String,
    /// logind's `State` is `closing`: its leader is gone and its scope may still run.
    pub closing: bool,
}

/// A session logind's `ListSessions` lists whose properties could not be read.
#[derive(Clone, Debug, PartialEq)]
pub struct Unread {
    pub id: String,
    pub uid: u32,
    pub user: String,
    pub seat: String,
}

/// What the backend reads fresh for each `Hello`, start, `Started`, power request and forwarded
/// hand-over.
#[derive(Clone, Debug, PartialEq)]
pub struct World {
    /// The login accounts, as `repriselogin::users::Source::listed` picks them; the greeting
    /// carries them only with `show_users` on.
    pub users: Vec<UserEntry>,
    pub keyboard: Keyboard,
    /// `VT_GETSTATE`'s mask of open VTs 1-15.
    pub kernel_open: u16,
    /// The VT the console shows, `VT_GETSTATE`'s `v_active`; 0 when it can't be read.
    pub active_vt: u16,
    /// logind's sessions of class `user` on any seat, text and ssh logins included, and those
    /// it could not describe.
    pub user_sessions: u32,
    /// Every session logind lists, closing ones included.
    pub login_sessions: Vec<LogindSession>,
}

const BUSY: &str = "another login is in progress";
const NOT_ASKED: &str = "no question is waiting for an answer";
const NOT_AUTHENTICATED: &str = "the login is not authenticated";
const STARTING: &str = "the session is already starting";
const NO_VT: &str = "no free VT for a session";
const NO_SESSION: &str = "the account has no session to resume";
const WORKER_ENDED: &str = "the login ended unexpectedly";
const SESSION_ENDED: &str = "the session ended";
const UNREAD: &str = "the account's running session is not known yet; try again shortly";
const STARTED_EARLY: &str = "the session started before it was asked to";
const AUTH_TIMED_OUT: &str = "the login waited too long and was cancelled";
const UNCONFIRMED: &str = "logind does not list the session the login reported";
const BACKING_OFF: &str = "the account backs off after failed passwords";
const STILL_CHECKING: &str = "a cancelled password check still holds the next login";
const NAME_TOO_LONG: &str = "the entered name is too long";
/// The login screen's back-off starts with an account's third failed password.
pub const CONSOLE_FREE_FAILURES: u32 = 2;
/// The longest name the login screen may try, in bytes; a longer one fails before PAM.
pub const MAX_NAME: usize = 256;
/// The most names the console throttle holds.
pub const CONSOLE_KEYS: usize = 1024;
/// What the greeter hears of a failed power call; logind's own error is only logged.
const POWER_FAILED: &str = "the computer could not be turned off or restarted";

struct Greeter {
    worker: WorkerId,
    /// Its worker reported `Started`.
    started: bool,
    /// Its logind session, from `Started`.
    session: Option<String>,
    /// Set by the final `Success`: the greeter exits by itself, and that exit counts no failure.
    leaving: bool,
    /// The greeter is wanted again once the leaving one has gone.
    relaunch: bool,
    /// The notes of its last Greeting; None before its Hello.
    notes: Option<HashMap<String, Note>>,
    /// The accounts its last Greeting listed, before notes and the frame's cap.
    users: Vec<UserEntry>,
    /// The full names it takes for a user name, from the same accounts.
    full_names: FullNames,
    /// The interface its last Greeting had it wear, which a session logged into from it is told.
    interface: Option<Interface>,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// `asked` while a prompt waits for the greeter's answer.
    Authenticating { asked: bool },
    /// PAM's `uid` for the account.
    Authenticated { uid: u32 },
    /// `Start` went to the worker, which opens the session on `vt`.
    Starting { vt: u16 },
    /// `UnlockSession` went out; `generation` names its `Timer::UnlockAck`.
    Unlocking { generation: u32 },
    /// Check worker `worker` passed PAM's `uid`; `LookUp` asks if it is an administrator.
    Admin { worker: WorkerId, uid: u32 },
    /// Check worker `worker`'s refusal waits for its `Timer::AdminRefuse`.
    Refusing { worker: WorkerId },
}

/// What a greeter conversation authenticates for.
#[derive(Clone, Copy)]
enum Purpose {
    Login,
    /// An administrator's password lets `.0` run while others are logged on.
    Power(PowerAction),
}

struct Conversation {
    /// `None` once the worker has exited or was killed.
    worker: Option<WorkerId>,
    /// The greeter that asked for it; only that one hears how it ends.
    greeter: Option<WorkerId>,
    /// The entered name, then PAM's from `Authenticated`.
    user: String,
    route: Route,
    phase: Phase,
    /// When the greeter last asked for or answered the conversation.
    heard: Instant,
    purpose: Purpose,
    /// What the console throttle counts the entered name as.
    key: ConsoleKey,
    /// The console throttle's failures counted at each answer for `key`, taken back once PAM
    /// passes it.
    attempts: Vec<Attempt>,
    /// The password was right and is being changed: its answers are no tries.
    changing: bool,
}

/// What the console throttle counts a try for an entered name as.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ConsoleKey {
    /// The account NSS resolves the name to, so its aliases share one count.
    Uid(u32),
    /// A name NSS does not know, case folded.
    Name(String),
    /// Every name over `MAX_NAME` bytes.
    TooLong,
}

/// A login or administrator check the login screen asked for, waiting for its name's uid.
struct Resolving {
    id: u32,
    user: String,
    purpose: Purpose,
    /// `user` is the account of the full name typed, so it stands for no other account.
    from_full_name: bool,
}

/// The user name each full name stands for, by [`folded`] name; `None` for one that only its
/// user name logs on.
type FullNames = HashMap<String, Option<String>>;

/// `users`' full names. One that two of them show, or that is another one's user name in any
/// case, stands for neither, and one past the first `listed` of them for none. So does a full
/// name equal to the user name, as `UserEntry` shows for an account that has none.
fn full_names(users: &[UserEntry], listed: usize) -> FullNames {
    let mut names = FullNames::new();
    for (i, u) in users.iter().enumerate() {
        let stands = i < listed && u.real_name != u.name;
        names
            .entry(folded(&u.real_name))
            .and_modify(|name| *name = None)
            .or_insert_with(|| stands.then(|| u.name.clone()));
    }
    for u in users {
        if let Some(name) = names.get_mut(&folded(&u.name))
            && name.as_ref() != Some(&u.name)
        {
            *name = None;
        }
    }
    names
}

/// A name as two are compared: case ignored, no spaces at the ends.
fn folded(name: &str) -> String {
    name.trim().to_lowercase()
}

struct Autologin {
    worker: WorkerId,
    user: String,
    vt: u16,
}

/// A worker whose session runs; its exit frees the VT.
struct SessionWorker {
    worker: WorkerId,
    vt: u16,
}

/// A worker killed because its start timed out; it lives on until it exits.
struct Stalled {
    worker: WorkerId,
    vt: u16,
}

/// A greeter session of an earlier daemon, terminated and not yet removed.
struct Orphan {
    id: String,
    /// The `TerminateSession` calls that failed.
    failed: u32,
}

/// Why this daemon asked logind to end a session in the table.
#[derive(Clone, Copy, PartialEq)]
enum EndReason {
    /// It lost its login worker.
    Orphaned,
    /// It is a background session with no client past `end_disconnected_after`.
    Unviewed,
}

/// A session in the table this daemon asked logind to end.
struct Ending {
    reason: EndReason,
    /// The `TerminateSession` calls that failed.
    failed: u32,
}

/// What follows the removal of the last orphaned greeter.
#[derive(Clone, Copy, PartialEq)]
enum AfterOrphans {
    Nothing,
    /// The orphan was showing the login screen: with no session, the autologin session or a
    /// new greeter follows it; else a new greeter, unless one of the sessions holds the seat.
    Replace,
    /// The login screen was asked for while an orphan still held VT 1.
    Greeter,
}

pub struct Daemon {
    config: MachineConfig,
    remembered: Remembered,
    sessions: Sessions,
    runs: GreeterRuns,
    greeter: Option<Greeter>,
    conversation: Option<Conversation>,
    autologin: Option<Autologin>,
    session_workers: Vec<SessionWorker>,
    stalled: Vec<Stalled>,
    /// Greeter sessions of an earlier daemon, terminated and not yet removed. No greeter
    /// starts while one is left.
    orphans: Vec<Orphan>,
    after_orphans: AfterOrphans,
    /// Sessions in the table this daemon asked logind to end, by id.
    endings: HashMap<String, Ending>,
    /// The background sessions' ids as the last run of the daemon left them, if it did.
    background_before: Option<BTreeSet<String>>,
    /// The ids of the sessions the last run of the daemon counted a client in, each kept only
    /// until recovery passes it over or the link it opened first reports.
    viewed_before: BTreeSet<String>,
    /// seat0 showed no session when `recover` ran.
    seat_empty: bool,
    /// The session seat0 last showed and its VT.
    shown: Option<(String, u16)>,
    /// Removals of unknown sessions while a start, console or remote, is in flight, with
    /// seat0's active session.
    removed_early: Vec<(String, Option<String>)>,
    notice: Option<Notice>,
    /// The sessions logind reports `LockedHint` set for, by id, in the table yet or not.
    locked: BTreeSet<String>,
    /// The running greeter came forward or its notes or accounts changed: it gets a fresh
    /// Greeting once the input is handled.
    regreet: bool,
    next_worker: u32,
    unlocks: u32,
    remote: remote::Remote,
    /// Failed answers on the console by account (`console_gate`), the login screen's logins and
    /// administrator checks alike.
    console_throttle: Throttle<ConsoleKey>,
    resolving: Option<Resolving>,
    resolves: u32,
    /// When the hold of a conversation cancelled after an answer ends: no new one starts before.
    cancelled: Option<Instant>,
    /// The uid each running worker's `Authenticated` gave, which its `Started` must match.
    authed: HashMap<WorkerId, u32>,
    /// The layout last offered to `FIRST_LAYOUT` (the file is gone if that write failed); the daemon removes it as it starts.
    first_written: Vec<FirstOutput>,
    /// When the login screen's High Contrast switch last changed.
    high_contrast_at: Option<Instant>,
    /// A High Contrast request was dropped since that change, so later drops log nothing.
    high_contrast_warned: bool,
}

impl Daemon {
    /// The machine settings it runs with, the base a reload is read over.
    pub fn config(&self) -> &MachineConfig {
        &self.config
    }

    pub fn new(config: MachineConfig, remembered: Remembered) -> Daemon {
        Daemon {
            config,
            remembered,
            sessions: Sessions::default(),
            runs: GreeterRuns::default(),
            greeter: None,
            conversation: None,
            autologin: None,
            session_workers: Vec::new(),
            stalled: Vec::new(),
            orphans: Vec::new(),
            after_orphans: AfterOrphans::Nothing,
            endings: HashMap::new(),
            background_before: None,
            viewed_before: BTreeSet::new(),
            seat_empty: false,
            shown: None,
            removed_early: Vec::new(),
            notice: None,
            locked: BTreeSet::new(),
            regreet: false,
            next_worker: 1,
            unlocks: 0,
            remote: remote::Remote::default(),
            console_throttle: Throttle::with_free(CONSOLE_FREE_FAILURES).capped(CONSOLE_KEYS),
            resolving: None,
            resolves: 0,
            cancelled: None,
            authed: HashMap::new(),
            first_written: Vec::new(),
            high_contrast_at: None,
            high_contrast_warned: false,
        }
    }

    /// The session table's logind ids, each with its uid.
    pub fn session_uids(&self) -> HashMap<String, u32> {
        (self.sessions.iter())
            .map(|e| (e.id.clone(), e.uid))
            .collect()
    }

    /// The background sessions' ids, which the next run of the daemon recovers as background.
    pub fn background_ids(&self) -> BTreeSet<String> {
        (self.sessions.iter())
            .filter(|e| e.background)
            .map(|e| e.id.clone())
            .collect()
    }

    /// The last run's [`Daemon::background_ids`], for `recover` and sessions read late.
    pub fn background_before(&mut self, ids: Option<BTreeSet<String>>) {
        self.background_before = ids;
    }

    /// The sessions whose hand-over server counts a client, and those linked at recovery that
    /// have not reported yet: the next run links them while remote logins are off.
    pub fn viewed_ids(&self) -> BTreeSet<String> {
        (self.sessions.iter())
            .filter(|e| self.remote.viewers.contains_key(&e.uid))
            .map(|e| e.id.clone())
            .chain(self.viewed_before.iter().cloned())
            .collect()
    }

    /// The last run's [`Daemon::viewed_ids`], for `recover` and sessions read late.
    pub fn viewed_before(&mut self, ids: Option<BTreeSet<String>>) {
        self.viewed_before = ids.unwrap_or_default();
    }

    /// Whether logind's removal of session `id` changes anything here: one this daemon tracks or
    /// seat0 showed, or any while a start is in flight or a timed-out start's VT may be on screen.
    pub fn acts_on_removal(&self, id: &str) -> bool {
        self.orphans.iter().any(|o| o.id == id)
            || self.sessions.by_id(id).is_some()
            || self.remote.unread.contains_key(id)
            || self.remote.left_out.contains(id)
            || self.start_in_flight()
            || self.remote_start_in_flight()
            || self.stalled.iter().any(|s| s.vt != GREETER_VT)
            || (self.seat_idle() && self.shown.as_ref().is_some_and(|(s, _)| s == id))
    }

    /// Whether session `id`, outside the table, is the one seat0 showed on the console's VT
    /// with nothing of this daemon on the seat: its end leaves the console on a bare getty.
    fn shown_ended(&self, world: &World, id: &str) -> bool {
        let shown = (self.shown.as_ref())
            .is_some_and(|(s, vt)| s == id && *vt != 0 && *vt == world.active_vt);
        shown && self.sessions.by_id(id).is_none() && self.seat_idle()
    }

    /// Whether seat0 holds nothing of this daemon: no login screen, login, autologin or orphaned
    /// greeter, every table session a background one, and the text login has not taken over.
    fn seat_idle(&self) -> bool {
        self.greeter.is_none()
            && !self.runs.gave_up()
            && self.conversation.is_none()
            && self.autologin.is_none()
            && self.orphans.is_empty()
            && self.sessions.iter().all(|e| e.background)
    }

    /// The VT of `worker` when its start timed out and it has not exited yet.
    pub fn stalled_vt(&self, worker: WorkerId) -> Option<u16> {
        (self.stalled.iter())
            .find(|s| s.worker == worker)
            .map(|s| s.vt)
    }

    /// Rebuilds the table from logind and ends orphaned greeters; see [`table_entry`] for which
    /// sessions are background ones. No logind lock: it would lock remote clients out.
    pub fn recover(&mut self, found: Vec<LogindSession>, seat_active: Option<&str>) -> Vec<Effect> {
        let mut out = Vec::new();
        self.seat_empty = seat_active.is_none();
        for s in found {
            if let Some(entry) = table_entry(&s, seat_active, self.background_before.as_ref()) {
                self.sessions.insert(entry);
            } else if s.class == "greeter" && s.service == Mode::Greeter.service() {
                self.orphans.push(Orphan {
                    id: s.id.clone(),
                    failed: 0,
                });
                out.push(Effect::TerminateSession(s.id));
            }
        }
        self.open_intakes(&mut out);
        let (sessions, unread) = (&self.sessions, &self.remote.unread);
        let linked = |id: &String| sessions.by_id(id).is_some_and(|e| !e.background);
        let enabled = self.config.remote.enabled;
        (self.viewed_before).retain(|id| unread.contains_key(id) || (!enabled && linked(id)));
        self.update_inhibit(&mut out);
        out
    }

    /// Starts the front if remote logins are on, else frees its port, and starts autologin or the
    /// greeter: after recovery, sessions logind could not describe included, only a greeter, when
    /// seat0 shows none. An orphaned greeter was on screen, so this waits for it to go.
    pub fn start(&mut self, _now: Instant, world: &World) -> Vec<Effect> {
        let mut out = vec![self.front_unit()];
        if !self.orphans.is_empty() {
            self.after_orphans = AfterOrphans::Replace;
            return out;
        }
        if !self.sessions.is_empty() || !self.remote.unread.is_empty() {
            if self.seat_empty {
                self.bring_greeter(&mut out);
            }
            return out;
        }
        self.autologin_or_greeter(world, &mut out);
        out
    }

    /// With no session running: the autologin session if one is configured and can start,
    /// else the greeter.
    fn autologin_or_greeter(&mut self, world: &World, out: &mut Vec<Effect>) {
        if let Some(user) = self.config.login.autologin_user.clone() {
            let listed = world.users.iter().any(|u| u.name == user);
            let vt = vt::pick(&self.taken_vts(), world.kernel_open, world.active_vt);
            match (listed, vt) {
                (true, Some(vt)) => {
                    let mut ends = Vec::new();
                    // PAM's uid comes after the spawn, so this matches by name; it only locks.
                    if let Some((id, _)) = self.take_leftovers(world, &user, None, &mut ends) {
                        out.extend(ends);
                        out.push(Effect::LockSession(id));
                    } else {
                        let worker = self.next_worker();
                        out.push(Effect::Spawn {
                            worker,
                            job: self.job(Mode::Autologin, &user),
                        });
                        out.extend(ends);
                        send_start(worker, vt, None, out);
                        self.autologin = Some(Autologin { worker, user, vt });
                        return;
                    }
                }
                (true, None) => out.push(Effect::Log(
                    Level::Warn,
                    format!("autologin of {user}: {NO_VT}"),
                )),
                (false, _) => out.push(Effect::Log(
                    Level::Info,
                    format!(
                        "autologin_user {user:?} is not a login account (uid range, shell); \
                     showing the login screen"
                    ),
                )),
            }
        }
        self.spawn_greeter(out);
    }

    pub fn handle(&mut self, now: Instant, world: &World, input: Input) -> Vec<Effect> {
        let mut out = Vec::new();
        match &input {
            Input::Worker(worker, FromWorker::Authenticated { uid, .. }) => {
                self.authed.insert(*worker, *uid);
            }
            Input::WorkerExited(worker) => {
                self.authed.remove(worker);
            }
            _ => {}
        }
        let input = self.confirm_started(world, input, &mut out);
        match input {
            Input::GreeterRequest(w, request) if self.is_greeter(w) => {
                self.greeter_request(now, world, request, &mut out)
            }
            Input::GreeterGone(w) if self.is_greeter(w) => self.greeter_gone(&mut out),
            Input::GreeterRequest(..) | Input::GreeterGone(_) => {}
            Input::Worker(worker, msg) if self.is_remote_worker(worker) => {
                self.remote_worker_message(now, world, worker, msg, &mut out)
            }
            Input::Worker(worker, msg) if self.is_account_worker(worker) => {
                self.account_worker_message(worker, msg, &mut out)
            }
            Input::Worker(worker, msg) => self.worker_message(now, worker, msg, &mut out),
            Input::WorkerExited(worker) if self.is_remote_worker(worker) => {
                self.remote_worker_exited(now, worker, &mut out)
            }
            Input::WorkerExited(worker) if self.is_account_worker(worker) => {
                self.account_worker_exited(worker, &mut out)
            }
            Input::WorkerExited(worker) => self.worker_exited(worker, &mut out),
            Input::Session {
                id,
                request,
                seat_active,
            } => self.session_request(world, &id, request, seat_active, &mut out),
            Input::SessionRemoved { id, seat_active } => {
                self.session_removed(now, world, &id, seat_active, &mut out)
            }
            Input::SessionClosed { id, seat_active } => {
                self.session_closed(world, &id, seat_active, &mut out)
            }
            Input::SeatShows { id, vt } => self.shown = Some((id, vt)),
            Input::SessionRead {
                session,
                seat_active,
            } => self.session_read(session, seat_active.as_deref(), &mut out),
            Input::SessionOrphaned { id, uid } => self.session_orphaned(&id, uid, &mut out),
            Input::Unlocked { id } => {
                let resuming = matches!(&self.conversation, Some(Conversation {
                    route: Route::Resume { id: resumed, .. },
                    phase: Phase::Unlocking { .. },
                    ..
                }) if *resumed == id);
                if resuming {
                    self.finish_resume(false, &mut out);
                }
            }
            Input::LockedHint { id, locked } => {
                if locked {
                    self.locked.insert(id);
                } else {
                    self.locked.remove(&id);
                }
            }
            Input::SwitchFailed { vt } => self.switch_failed(vt, &mut out),
            Input::ConsoleOnGreeterVt => self.console_on_greeter_vt(&mut out),
            Input::ConsoleOnVt(vt) => self.console_on_vt(vt, &mut out),
            Input::Timer(Timer::UnlockAck(generation)) => {
                let current = matches!(&self.conversation, Some(Conversation {
                    phase: Phase::Unlocking { generation: g },
                    ..
                }) if *g == generation);
                if current {
                    self.finish_resume(true, &mut out);
                }
            }
            Input::Timer(Timer::Start(worker)) if self.is_remote_worker(worker) => {
                self.remote_start_timed_out(now, worker, &mut out)
            }
            Input::Timer(Timer::Start(worker)) => self.start_timed_out(worker, &mut out),
            Input::Timer(Timer::Auth(worker)) => self.auth_wait(now, worker, &mut out),
            Input::TerminateFailed { id, seat_active } => {
                self.terminate_failed(now, world, id, seat_active, &mut out)
            }
            Input::Timer(Timer::GreeterKill(worker)) => {
                self.greeter_outlived_kill(worker, &mut out)
            }
            Input::Timer(Timer::Terminate(id)) => {
                let orphaned =
                    (self.endings.get(&id)).is_some_and(|e| e.reason == EndReason::Orphaned);
                if self.orphans.iter().any(|o| o.id == id) || orphaned {
                    out.push(Effect::TerminateSession(id));
                }
            }
            Input::PowerDone(Ok(())) => out.push(Effect::Reply(GreeterReply::Success)),
            Input::PowerDone(Err(text)) => {
                out.push(Effect::Log(
                    Level::Warn,
                    format!("turning off or restarting: {text}"),
                ));
                out.push(Effect::Reply(error(ErrorKind::Failed, POWER_FAILED.into())));
            }
            Input::Timer(Timer::Refuse(conn)) => self.refuse_delay_over(now, conn, &mut out),
            Input::Timer(Timer::AdminRefuse(worker)) => {
                self.admin_refuse_over(now, worker, &mut out)
            }
            Input::Timer(Timer::Handover(conn)) => self.handover_deadline(now, conn, &mut out),
            Input::Timer(Timer::Account(worker)) => self.account_deadline(worker, &mut out),
            Input::Timer(Timer::Relist) => self.relist(&mut out),
            Input::Timer(Timer::GoneCheck) => self.gone_check(&mut out),
            Input::Timer(Timer::Disconnected { id, generation }) => {
                self.disconnected(&id, generation, world.active_vt, &mut out)
            }
            Input::FrontLinked => self.front_linked(),
            Input::FrontLost => self.front_lost(&mut out),
            Input::Front(request) => self.front_request(now, request, &mut out),
            Input::FrontReady { conn, user, peer } => self.front_ready(conn, &user, peer, &mut out),
            Input::Resolved { id, uid, failed } => self.resolved(now, id, uid, failed, &mut out),
            Input::Member {
                key: LookUpKey::Conn { conn, generation },
                uid,
                member,
                failed,
            } => self.member(now, conn, generation, uid, member, failed, &mut out),
            Input::Member {
                key: LookUpKey::Account(link),
                uid,
                member,
                failed,
            } => self.account_member(link, uid, member, failed, &mut out),
            Input::Member {
                key: LookUpKey::Admin(worker),
                uid,
                member,
                ..
            } => self.admin_member(now, worker, uid, member, &mut out),
            Input::Member {
                key: LookUpKey::Link(uid),
                uid: found,
                member,
                failed,
            } => self.link_member(uid, found, member, failed, &mut out),
            Input::Member {
                key: LookUpKey::Listed { uid, generation },
                uid: found,
                member,
                failed,
            } => self.listed_member(now, uid, generation, found, member, failed, &mut out),
            Input::IntakeOpen { uid } => self.intake_open(uid, &mut out),
            Input::IntakeLost { uid } => self.intake_lost(now, uid, &mut out),
            Input::Viewers { uid, count } => self.viewers_reported(now, uid, count, &mut out),
            Input::Forwarded { conn, ok } => self.forwarded(now, world, conn, ok, &mut out),
            Input::ConfigReloaded(config) => self.config_reloaded(now, config, &mut out),
            Input::AccountsChanged => self.look_up_listed(&mut out),
            Input::Account {
                link,
                uid,
                user,
                request,
            } => self.account_request(link, uid, user, request, &mut out),
            Input::Stored { ok } => self.stored(ok, &mut out),
        }
        self.update_inhibit(&mut out);
        if !self.start_in_flight() && !self.remote_start_in_flight() {
            self.removed_early.clear();
        }
        let stale = |g: &Greeter| {
            (g.notes.as_ref()).is_some_and(|n| *n != self.notes() || g.users != self.listed(world))
        };
        if (self.greeter.as_ref()).is_some_and(|g| !g.leaving && stale(g)) {
            self.regreet = true;
        }
        if std::mem::take(&mut self.regreet) {
            self.greet(world, &mut out);
        }
        out
    }

    /// A worker's `Started` as the daemon acts on it: its session id comes from the PAM
    /// environment, which a PAM module may let the user set, so logind must list that session
    /// as the uid the worker's `Authenticated` gave (the report's own for a worker that sent
    /// none) and, for a worker told to open one, on its VT. A listed one goes on its worker
    /// through `SessionOf`, so its exit ends it; for a worker the daemon no longer acts on, only
    /// when that uid is the authenticated one. Else the worker is killed and reports a failure.
    fn confirm_started(&self, world: &World, input: Input, out: &mut Vec<Effect>) -> Input {
        let Input::Worker(worker, FromWorker::Started { session_id, uid }) = input else {
            return input;
        };
        let vt = self.session_vt(worker);
        let want = self.authed.get(&worker).copied().unwrap_or(uid);
        let listed = (world.login_sessions.iter())
            .any(|s| s.id == session_id && s.uid == want && vt.is_none_or(|vt| s.vt == vt));
        let acted = self.acts_on_started(worker);
        if listed && (acted || self.authed.contains_key(&worker)) {
            out.push(Effect::SessionOf {
                worker,
                id: session_id.clone(),
                uid: want,
            });
        }
        if listed || !acted {
            return Input::Worker(worker, FromWorker::Started { session_id, uid });
        }
        out.push(Effect::Log(
            Level::Warn,
            format!(
                "worker {} reported session {session_id}, which logind does not list as uid \
                 {want}'s{}; ending its login",
                worker.0,
                vt.map_or(String::new(), |vt| format!(" on VT {vt}"))
            ),
        ));
        out.push(Effect::Kill(worker));
        let text = UNCONFIRMED.into();
        Input::Worker(
            worker,
            FromWorker::Failed {
                kind: ErrorKind::Failed,
                text,
            },
        )
    }

    /// Whether a `Started` from `worker` is acted on; any other worker's is ignored.
    fn acts_on_started(&self, worker: WorkerId) -> bool {
        self.is_greeter(worker)
            || self.autologin.as_ref().is_some_and(|a| a.worker == worker)
            || (self.conversation.as_ref()).is_some_and(|c| c.worker == Some(worker))
            || self.stalled.iter().any(|s| s.worker == worker)
            || self.is_remote_worker(worker)
            || self.is_account_worker(worker)
    }

    /// The VT `worker` was told to open its session on, if it was.
    fn session_vt(&self, worker: WorkerId) -> Option<u16> {
        if let Some(Conversation {
            worker: Some(w),
            phase: Phase::Starting { vt },
            ..
        }) = &self.conversation
            && *w == worker
        {
            return Some(*vt);
        }
        if let Some(a) = self.autologin.as_ref().filter(|a| a.worker == worker) {
            return Some(a.vt);
        }
        if self.is_greeter(worker) {
            return Some(GREETER_VT);
        }
        if let Some(s) = self.stalled.iter().find(|s| s.worker == worker) {
            return Some(s.vt);
        }
        self.remote_session_vt(worker)
    }

    /// A job for `mode` and `user`; an autologin job names the configured user apart from
    /// `user`, for the worker to check.
    fn job(&self, mode: Mode, user: &str) -> Job {
        Job {
            mode,
            user: user.into(),
            autologin_user: (mode == Mode::Autologin)
                .then(|| self.config.login.autologin_user.clone())
                .flatten(),
            greeter_socket: mode == Mode::Greeter && self.config.login.greeter_socket,
            rhost: None,
        }
    }

    fn next_worker(&mut self) -> WorkerId {
        let id = WorkerId(self.next_worker);
        self.next_worker += 1;
        id
    }

    /// Whether `worker` is the running greeter's; nobody answers another greeter's input.
    fn is_greeter(&self, worker: WorkerId) -> bool {
        self.greeter.as_ref().is_some_and(|g| g.worker == worker)
    }

    fn greeter_request(
        &mut self,
        now: Instant,
        world: &World,
        request: GreeterRequest,
        out: &mut Vec<Effect>,
    ) {
        match request {
            GreeterRequest::Hello => self.greet(world, out),
            GreeterRequest::CreateSession { user } => self.open(now, user, Purpose::Login, out),
            GreeterRequest::PostAuthResponse { response } => match &mut self.conversation {
                Some(Conversation {
                    worker: Some(worker),
                    phase: phase @ Phase::Authenticating { asked: true },
                    heard,
                    attempts,
                    changing,
                    key,
                    ..
                }) => {
                    *phase = Phase::Authenticating { asked: false };
                    *heard = now;
                    if response.is_some() && !*changing {
                        attempts.push(self.console_throttle.failed(key.clone(), now));
                    }
                    out.push(Effect::ToWorker {
                        worker: *worker,
                        msg: ToWorker::Answer(response),
                    });
                }
                _ => out.push(refused(NOT_ASKED)),
            },
            GreeterRequest::StartSession => self.start_session(world, out),
            GreeterRequest::CancelSession => match self.conversation.as_ref().map(|c| c.phase) {
                Some(Phase::Starting { .. } | Phase::Unlocking { .. }) => {
                    out.push(refused(STARTING))
                }
                _ => {
                    self.drop_conversation(out);
                    out.push(Effect::Reply(GreeterReply::Success));
                }
            },
            GreeterRequest::Power { action } => {
                if self.sessions.is_empty() && world.user_sessions == 0 {
                    out.push(Effect::Power(action));
                } else {
                    out.push(Effect::Reply(GreeterReply::AdminNeeded { action }));
                }
            }
            GreeterRequest::PowerAs { action, user } => {
                self.open(now, user, Purpose::Power(action), out)
            }
            GreeterRequest::HighContrast { on } => self.switch_high_contrast(now, on, out),
        }
    }

    /// The login screen's High Contrast switch to `on`, remembered, and the screen greeted again
    /// to wear it. Asking for the opposite of what is remembered clears it, so the login screen
    /// follows `[login] color_scheme` again. A change within `HIGH_CONTRAST_EVERY` of the last
    /// one is dropped; only the first drop after a change is logged.
    fn switch_high_contrast(&mut self, now: Instant, on: bool, out: &mut Vec<Effect>) {
        let next = match self.remembered.high_contrast {
            Some(was) if was != on => None,
            _ => Some(on),
        };
        if next == self.remembered.high_contrast {
            return;
        }
        if self
            .high_contrast_at
            .is_some_and(|at| now.saturating_duration_since(at) < HIGH_CONTRAST_EVERY)
        {
            if !std::mem::replace(&mut self.high_contrast_warned, true) {
                out.push(Effect::Log(
                    log::Level::Warn,
                    "login screen: High Contrast switch dropped, too soon after the last".into(),
                ));
            }
            return;
        }
        self.high_contrast_at = Some(now);
        self.high_contrast_warned = false;
        self.remembered.high_contrast = next;
        log::info!(
            "login screen: High Contrast turned {}",
            if on { "on" } else { "off" }
        );
        out.push(Effect::Remember(self.remembered.clone()));
        self.regreet = true;
    }

    /// Spawns `mode`'s worker for `user` and opens the greeter's conversation with it; `key` is
    /// the name's from `console_gate`.
    fn converse(
        &mut self,
        now: Instant,
        mode: Mode,
        (user, key): (String, ConsoleKey),
        route: Route,
        purpose: Purpose,
        out: &mut Vec<Effect>,
    ) {
        let worker = self.next_worker();
        out.push(Effect::Spawn {
            worker,
            job: self.job(mode, &user),
        });
        out.push(Effect::Arm {
            timer: Timer::Auth(worker),
            after: AUTH_WAIT,
        });
        self.conversation = Some(Conversation {
            worker: Some(worker),
            greeter: self.greeter.as_ref().map(|g| g.worker),
            user,
            route,
            phase: Phase::Authenticating { asked: false },
            heard: now,
            purpose,
            key,
            attempts: Vec::new(),
            changing: false,
        });
    }

    /// Starts the login screen's login or administrator check for `user` by resolving its name
    /// off the loop; `resolved` opens the conversation. A name over `MAX_NAME` bytes fails as a
    /// wrong password would, counted, before any look-up.
    fn open(&mut self, now: Instant, user: String, purpose: Purpose, out: &mut Vec<Effect>) {
        if self.conversation.is_some() || self.resolving.is_some() {
            return out.push(refused(BUSY));
        }
        if user.len() > MAX_NAME {
            self.console_throttle.failed(ConsoleKey::TooLong, now);
            return out.push(Effect::Reply(error(ErrorKind::Auth, NAME_TOO_LONG.into())));
        }
        self.resolve(user, purpose, false, out);
    }

    fn resolve(
        &mut self,
        user: String,
        purpose: Purpose,
        from_full_name: bool,
        out: &mut Vec<Effect>,
    ) {
        self.resolves = self.resolves.wrapping_add(1);
        let id = self.resolves;
        out.push(Effect::ResolveName {
            id,
            name: user.clone(),
        });
        self.resolving = Some(Resolving {
            id,
            user,
            purpose,
            from_full_name,
        });
    }

    /// The account Classic's login screen takes `typed`, no user name on this computer, as the
    /// full name of. None while `show_users` is off: the screen then tells of no account.
    fn by_full_name(&self, typed: &str) -> Option<String> {
        let g = self.greeter.as_ref()?;
        if !self.config.login.show_users || g.interface != Some(Interface::Classic) {
            return None;
        }
        g.full_names.get(&folded(typed))?.clone()
    }

    /// Opens the conversation `ResolveName` `id` waited for, keyed by its account's uid, or by
    /// the name case folded when NSS gave none, unless `console_gate` refuses it. A name NSS says
    /// is no user name is looked up again as the account whose full name it is, if any. Neither
    /// the reply nor a log tells which it was.
    fn resolved(
        &mut self,
        now: Instant,
        id: u32,
        uid: Option<u32>,
        failed: bool,
        out: &mut Vec<Effect>,
    ) {
        let Some(Resolving {
            user,
            purpose,
            from_full_name,
            ..
        }) = self.resolving.take_if(|r| r.id == id)
        else {
            return;
        };
        if uid.is_none()
            && !failed
            && !from_full_name
            && let Some(account) = self.by_full_name(&user)
        {
            return self.resolve(account, purpose, true, out);
        }
        let key = match uid {
            Some(uid) => ConsoleKey::Uid(uid),
            // NSS may match names in any case.
            None => ConsoleKey::Name(user.to_lowercase()),
        };
        if let Some((kind, why)) = self.console_gate(now, &key) {
            return out.push(Effect::Reply(error(kind, why.into())));
        }
        let (mode, route) = match purpose {
            Purpose::Login => match self.sessions.route(&user) {
                route @ Route::Start => (Mode::Login, route),
                route @ Route::Resume { .. } => (Mode::Reauth, route),
            },
            Purpose::Power(_) => (Mode::Check, Route::Start),
        };
        self.converse(now, mode, (user, key), route, purpose, out);
    }

    /// The refusal of a new conversation for `key`, if any: an account backs off after failed
    /// answers, and a conversation cancelled after an answer holds the next one until
    /// `REFUSE_DELAY` after that answer, so cancelling never skips a failure's wait.
    fn console_gate(
        &mut self,
        now: Instant,
        key: &ConsoleKey,
    ) -> Option<(ErrorKind, &'static str)> {
        if self.cancelled.is_some_and(|until| now >= until) {
            self.cancelled = None;
        }
        if self.cancelled.is_some() {
            Some((ErrorKind::Checking, STILL_CHECKING))
        } else if !self.console_throttle.delay(key.clone(), now).is_zero() {
            Some((ErrorKind::Backoff, BACKING_OFF))
        } else {
            None
        }
    }

    /// Sends the greeter a greeting, after `FIRST_LAYOUT` is rewritten when its outputs or the
    /// monitors on them changed.
    fn greet(&mut self, world: &World, out: &mut Vec<Effect>) {
        let greeting = self.greeting(world);
        if let Some(g) = self.greeter.as_mut() {
            g.interface = Some(greeting.worn_interface());
        }
        let first = self.first_layout(&greeting.outputs);
        if self.first_written != first {
            self.first_written = first.clone();
            out.push(Effect::FirstLayout(first));
        }
        out.push(Effect::Reply(GreeterReply::Greeting(greeting)));
    }

    /// `outputs` with the monitor the console's last session had on each connector; a connector
    /// it did not run is left out, since no monitor is known there.
    fn first_layout(&self, outputs: &[LoginOutput]) -> Vec<FirstOutput> {
        (outputs.iter())
            .filter_map(|o| {
                let shown = (self.remembered.last_outputs.iter()).find(|s| s.name == o.name)?;
                Some(FirstOutput {
                    monitor: Some(shown.monitor.clone()).filter(|m| !m.is_empty())?,
                    output: o.clone(),
                })
            })
            .collect()
    }

    /// The configured interface and outputs, else the console's last ones; users capped to fit
    /// one frame, none while `show_users` is off. The last user is named only while they have no
    /// session: after their Switch User, the next person's password would go to their account.
    /// The recent user only picks a listed tile, so it is named either way.
    fn greeting(&mut self, world: &World) -> Greeting {
        let notes = self.notes();
        let listed = self.listed(world);
        if let Some(g) = self.greeter.as_mut() {
            g.notes = Some(notes.clone());
            g.users = listed.to_vec();
            g.full_names = full_names(&world.users, listed.len());
        }
        let show_users = self.config.login.show_users;
        let mut greeting = Greeting {
            interface: (self.config.login.interface)
                .or(self.remembered.last_interface)
                .unwrap_or(Interface::Classic),
            show_users,
            users: (listed.iter())
                .map(|u| UserEntry {
                    note: notes.get(&u.name).copied(),
                    ..u.clone()
                })
                .collect(),
            last_user: (self.remembered.last_user.clone())
                .filter(|u| self.sessions.by_user(u).is_none()),
            recent_user: (self.remembered.last_user.clone())
                .filter(|u| listed.iter().any(|e| e.name == *u)),
            keyboard: world.keyboard.clone(),
            notice: None,
            outputs: if self.config.outputs.is_empty() {
                (self.remembered.last_outputs.iter())
                    .map(ShownOutput::login)
                    .collect()
            } else {
                self.config.outputs.clone()
            },
            background: self.config.login.background.clone(),
            animation: self.config.login.animation,
            color_scheme: self.config.login.color_scheme.clone(),
            high_contrast: self.remembered.high_contrast,
        };
        while !greeting.users.is_empty()
            && frame::encode(&GreeterReply::Greeting(greeting.clone())).is_err()
        {
            greeting.users.truncate(greeting.users.len() / 2);
        }
        let users = &greeting.users;
        greeting.recent_user =
            (greeting.recent_user.take()).filter(|u| users.iter().any(|e| e.name == *u));
        greeting.notice = self.notice.take();
        greeting
    }

    /// The accounts a greeting lists: at most [`MAX_USERS`], none while `show_users` is off.
    fn listed<'w>(&self, world: &'w World) -> &'w [UserEntry] {
        let cap = if self.config.login.show_users {
            MAX_USERS
        } else {
            0
        };
        &world.users[..world.users.len().min(cap)]
    }

    fn start_session(&mut self, world: &World, out: &mut Vec<Effect>) {
        let Some(c) = &mut self.conversation else {
            return out.push(refused(NOT_AUTHENTICATED));
        };
        match (c.phase, &c.route) {
            (Phase::Starting { .. } | Phase::Unlocking { .. }, _) => out.push(refused(STARTING)),
            (Phase::Authenticating { .. } | Phase::Admin { .. } | Phase::Refusing { .. }, _) => {
                out.push(refused(NOT_AUTHENTICATED))
            }
            (Phase::Authenticated { .. }, Route::Resume { id, .. }) => {
                let id = id.clone();
                let phase = self.unlock(id, out);
                self.conversation.as_mut().expect("conversation").phase = phase;
            }
            (Phase::Authenticated { uid }, Route::Start) => {
                let Some(worker) = c.worker else {
                    return self.fail_conversation(ErrorKind::Failed, WORKER_ENDED.into(), out);
                };
                let user = c.user.clone();
                if let Some((id, vt)) = self.take_leftovers(world, &user, Some(uid), out) {
                    out.push(Effect::Kill(worker));
                    let phase = self.unlock(id.clone(), out);
                    let c = self.conversation.as_mut().expect("conversation");
                    c.worker = None;
                    c.route = Route::Resume { id, vt };
                    c.phase = phase;
                    return;
                }
                let Some(vt) = vt::pick(&self.taken_vts(), world.kernel_open, world.active_vt)
                else {
                    return self.fail_conversation(ErrorKind::Failed, NO_VT.into(), out);
                };
                let interface = self.greeter.as_ref().and_then(|g| g.interface);
                self.conversation.as_mut().expect("conversation").phase = Phase::Starting { vt };
                send_start(worker, vt, interface, out);
            }
        }
    }

    /// Login-service sessions of `uid` (of the name `user` when None) on a VT the table lacks:
    /// closing ones stop so none runs beside a new one, a live one on seat0 joins the table.
    fn take_leftovers(
        &mut self,
        world: &World,
        user: &str,
        uid: Option<u32>,
        out: &mut Vec<Effect>,
    ) -> Option<(String, u16)> {
        let mut live = None;
        for s in &world.login_sessions {
            let theirs = uid.map_or(s.user == user, |uid| s.uid == uid);
            if !theirs
                || s.vt == 0
                || !user_service(&s.service)
                || self.sessions.by_id(&s.id).is_some()
            {
                continue;
            }
            if s.closing {
                out.push(Effect::Log(
                    Level::Info,
                    format!("ending {user}'s leftover session {} before a new one", s.id),
                ));
                out.push(Effect::StopSession(s.id.clone()));
            } else if live.is_none() && s.seat == "seat0" && s.class == "user" {
                live = Some(s.clone());
            }
        }
        let s = live?;
        out.push(Effect::Log(
            Level::Info,
            format!(
                "{user}'s session {} was not in the table; taking it in",
                s.id
            ),
        ));
        self.sessions.insert(SessionEntry {
            id: s.id.clone(),
            user: s.user,
            uid: s.uid,
            vt: s.vt,
            started: None,
            background: false,
            interface: None,
            outputs: Vec::new(),
        });
        Some((s.id, s.vt))
    }

    fn worker_message(
        &mut self,
        now: Instant,
        worker: WorkerId,
        msg: FromWorker,
        out: &mut Vec<Effect>,
    ) {
        if self
            .conversation
            .as_ref()
            .is_some_and(|c| c.worker == Some(worker))
        {
            return self.conversation_message(now, worker, msg, out);
        }
        if let Some(s) = self.stalled.iter().find(|s| s.worker == worker) {
            if let FromWorker::Started { session_id, .. } = msg {
                let vt = s.vt;
                out.push(Effect::Log(
                    Level::Warn,
                    format!("session {session_id} opened after its start timed out; ending it"),
                ));
                out.push(Effect::TerminateSession(session_id));
                // Its worker activated `vt` before opening the session; a start under way
                // has the console now.
                if vt != GREETER_VT && !self.start_in_flight() {
                    self.bring_greeter(out);
                }
            }
            return;
        }
        let is_greeter = self.greeter.as_ref().is_some_and(|g| g.worker == worker);
        let autologin = self.autologin.as_ref().is_some_and(|a| a.worker == worker);
        let session = self.session_workers.iter().any(|s| s.worker == worker);
        if !(is_greeter || autologin || session) {
            return;
        }
        match msg {
            FromWorker::Prompt { .. } => out.push(Effect::ToWorker {
                worker,
                msg: ToWorker::Answer(None),
            }),
            FromWorker::Authenticated { user, .. } if autologin => {
                self.autologin.as_mut().expect("autologin worker").user = user;
            }
            FromWorker::Started { session_id, uid } if autologin => {
                let a = self.autologin.take().expect("autologin worker");
                let entry = SessionEntry {
                    id: session_id,
                    user: a.user,
                    uid,
                    vt: a.vt,
                    started: Some(now),
                    background: false,
                    interface: None,
                    outputs: Vec::new(),
                };
                self.session_started(now, worker, entry, None, out);
            }
            FromWorker::Started { session_id, .. } if is_greeter => {
                let g = self.greeter.as_mut().expect("greeter");
                g.started = true;
                g.session = Some(session_id);
            }
            FromWorker::Failed { text, .. } if is_greeter => out.push(Effect::Log(
                Level::Warn,
                format!("the login screen did not start: {text}"),
            )),
            FromWorker::Failed { text, .. } if autologin => out.push(Effect::Log(
                Level::Warn,
                format!("autologin did not start: {text}"),
            )),
            _ => {}
        }
    }

    fn conversation_message(
        &mut self,
        now: Instant,
        worker: WorkerId,
        msg: FromWorker,
        out: &mut Vec<Effect>,
    ) {
        let c = self.conversation.as_mut().expect("conversation");
        match msg {
            FromWorker::Prompt { kind, text } => match c.phase {
                Phase::Authenticating { .. } => {
                    c.phase = Phase::Authenticating { asked: true };
                    out.push(Effect::Reply(GreeterReply::AuthMessage { kind, text }));
                }
                _ => out.push(Effect::ToWorker {
                    worker,
                    msg: ToWorker::Answer(None),
                }),
            },
            FromWorker::Changing => {
                if let Phase::Authenticating { .. } = c.phase {
                    c.changing = true;
                    for attempt in c.attempts.drain(..) {
                        self.console_throttle.succeeded(c.key.clone(), attempt, now);
                    }
                }
            }
            FromWorker::Authenticated { user, uid, .. } => {
                if let Phase::Authenticating { .. } = c.phase {
                    for attempt in c.attempts.drain(..) {
                        self.console_throttle.succeeded(c.key.clone(), attempt, now);
                    }
                    self.authenticated(now, worker, user, uid, out);
                }
            }
            FromWorker::Started { session_id, uid } => {
                let Phase::Starting { vt } = c.phase else {
                    out.push(Effect::Log(
                        Level::Warn,
                        format!(
                            "a login worker reported session {session_id} before its start; \
                         ending it"
                        ),
                    ));
                    out.push(Effect::TerminateSession(session_id));
                    return self.fail_conversation(ErrorKind::Failed, STARTED_EARLY.into(), out);
                };
                let c = self.conversation.take().expect("conversation");
                let entry = SessionEntry {
                    id: session_id,
                    user: c.user,
                    uid,
                    vt,
                    started: Some(now),
                    background: false,
                    interface: None,
                    outputs: Vec::new(),
                };
                self.session_started(now, worker, entry, c.greeter, out);
            }
            FromWorker::Failed { kind, text } => {
                c.worker = None;
                if let (Purpose::Power(_), ErrorKind::Auth) = (c.purpose, kind) {
                    return self.refuse_admin(now, worker, out);
                }
                self.fail_conversation(kind, text, out);
            }
        }
    }

    /// Routes the login by PAM's account: a uid with a session resumes it, any other starts one,
    /// unless logind could not describe a session of it at recovery. Root never logs in here, and
    /// is told so in a wrong password's words.
    fn authenticated(
        &mut self,
        now: Instant,
        worker: WorkerId,
        user: String,
        uid: u32,
        out: &mut Vec<Effect>,
    ) {
        if let Some(Conversation {
            purpose: Purpose::Power(_),
            ..
        }) = self.conversation
        {
            return self.admin_authenticated(now, worker, user, uid, out);
        }
        if uid == 0 {
            out.push(Effect::Log(
                Level::Warn,
                "a login as root was refused".into(),
            ));
            return self.fail_conversation(ErrorKind::Auth, AUTH_FAILED.into(), out);
        }
        let route = match self.sessions.by_uid(uid) {
            Some(e) => Route::Resume {
                id: e.id.clone(),
                vt: e.vt,
            },
            None => Route::Start,
        };
        if let (Route::Start, Some(id)) = (&route, self.unread_of(uid)) {
            out.push(Effect::Log(
                Level::Warn,
                format!("a login of {user} waits: logind has not described their session {id}"),
            ));
            return self.fail_conversation(ErrorKind::Failed, UNREAD.into(), out);
        }
        let c = self.conversation.as_mut().expect("conversation");
        let reauth = matches!(c.route, Route::Resume { .. });
        match (reauth, &route) {
            (true, Route::Start) => {
                c.worker = None;
                return self.fail_conversation(ErrorKind::Failed, NO_SESSION.into(), out);
            }
            (false, Route::Resume { .. }) => {
                c.worker = None;
                out.push(Effect::Kill(worker));
            }
            _ => {}
        }
        c.user = user;
        c.route = route;
        c.phase = Phase::Authenticated { uid };
        out.push(Effect::Reply(GreeterReply::Success));
    }

    /// Enters a new session in the table. A uid with one already ends it and resumes that, or for
    /// autologin (`greeter` None) shows the login screen; one logind removed already is over.
    fn session_started(
        &mut self,
        now: Instant,
        worker: WorkerId,
        entry: SessionEntry,
        greeter: Option<WorkerId>,
        out: &mut Vec<Effect>,
    ) {
        self.session_workers.push(SessionWorker {
            worker,
            vt: entry.vt,
        });
        let told = self.greeter_runs(greeter);
        if let Some(at) = self
            .removed_early
            .iter()
            .position(|(id, _)| *id == entry.id)
        {
            let (_, seat_active) = self.removed_early.remove(at);
            if told {
                out.push(Effect::Reply(error(
                    ErrorKind::Failed,
                    SESSION_ENDED.into(),
                )));
            } else {
                self.notice = Some(Notice::SessionEndedEarly);
            }
            if seat_active.is_none() {
                self.bring_greeter(out);
            }
            return;
        }
        if let Some(existing) = self.sessions.by_uid(entry.uid) {
            let route = Route::Resume {
                id: existing.id.clone(),
                vt: existing.vt,
            };
            let id = existing.id.clone();
            out.push(Effect::TerminateSession(entry.id));
            if greeter.is_none() {
                out.push(Effect::Log(
                    Level::Warn,
                    format!(
                        "autologin of {}: the account has a session already",
                        entry.user
                    ),
                ));
                return self.bring_greeter(out);
            }
            let phase = self.unlock(id, out);
            self.conversation = Some(Conversation {
                worker: None,
                greeter,
                key: ConsoleKey::Uid(entry.uid),
                user: entry.user,
                route,
                phase,
                heard: now,
                purpose: Purpose::Login,
                attempts: Vec::new(),
                changing: false,
            });
            return;
        }
        let user = entry.user.clone();
        self.sessions.insert(entry);
        if told {
            out.push(Effect::Reply(GreeterReply::Success));
        }
        self.remember_user(user, out);
        self.runs.reset();
        if told {
            self.greeter_leaves();
        }
    }

    /// Whether `greeter` is the one running now; a later greeter never asked for this login.
    fn greeter_runs(&self, greeter: Option<WorkerId>) -> bool {
        greeter.is_some() && self.greeter.as_ref().map(|g| g.worker) == greeter
    }

    fn start_in_flight(&self) -> bool {
        self.autologin.is_some()
            || matches!(
                &self.conversation,
                Some(Conversation {
                    phase: Phase::Starting { .. },
                    ..
                })
            )
    }

    /// Ends the conversation with an error and kills its worker if it runs. A failed start has
    /// taken the console to its VT already, so the login screen comes back.
    fn fail_conversation(&mut self, kind: ErrorKind, text: String, out: &mut Vec<Effect>) {
        let Some(c) = self.conversation.take() else {
            return;
        };
        if let Some(worker) = c.worker {
            out.push(Effect::Kill(worker));
        }
        if self.greeter_runs(c.greeter) {
            out.push(Effect::Reply(error(kind, text)));
        }
        if let Phase::Starting { .. } = c.phase {
            self.bring_greeter(out);
        }
    }

    /// Ends a conversation that has not reached `Start`, killing its worker, or forgets one still
    /// resolving its name. One cancelled while its last answer is checked or its refusal held
    /// holds the next conversation (`console_gate`).
    fn drop_conversation(&mut self, out: &mut Vec<Effect>) {
        self.resolving = None;
        let Some(c) = &self.conversation else {
            return;
        };
        if let Phase::Starting { .. } | Phase::Unlocking { .. } = c.phase {
            return;
        }
        if let Some(worker) = c.worker {
            out.push(Effect::Kill(worker));
        }
        let checked = matches!(
            c.phase,
            Phase::Authenticating { asked: false } | Phase::Refusing { .. }
        );
        if checked && !c.attempts.is_empty() {
            self.cancelled = Some(c.heard + REFUSE_DELAY);
        }
        self.conversation = None;
    }

    /// Gives up on a worker with no `Started` within `START_WAIT`: it is killed and the login
    /// screen comes back without waiting for its exit, which a worker stuck in PAM never makes.
    fn start_timed_out(&mut self, worker: WorkerId, out: &mut Vec<Effect>) {
        let text = format!("the session did not start within {START_WAIT:?}");
        let starting = match &self.conversation {
            Some(Conversation {
                worker: Some(w),
                phase: Phase::Starting { vt },
                ..
            }) if *w == worker => Some(*vt),
            _ => None,
        };
        if let Some(vt) = starting {
            self.stalled.push(Stalled { worker, vt });
            self.fail_conversation(ErrorKind::Failed, text, out);
        } else if self.autologin.as_ref().is_some_and(|a| a.worker == worker) {
            let a = self.autologin.take().expect("autologin worker");
            out.push(Effect::Kill(worker));
            out.push(Effect::Log(
                Level::Warn,
                format!("autologin of {}: {text}", a.user),
            ));
            self.stalled.push(Stalled { worker, vt: a.vt });
            self.bring_greeter(out);
        } else if (self.greeter.as_ref()).is_some_and(|g| g.worker == worker && !g.started) {
            out.push(Effect::Kill(worker));
            out.push(Effect::Log(
                Level::Warn,
                format!("the login screen: {text}"),
            ));
            self.stalled.push(Stalled {
                worker,
                vt: GREETER_VT,
            });
            self.greeter_exited(out);
        }
    }

    /// Cancels worker `worker`'s login once `AUTH_WAIT` has passed with no request from the
    /// greeter, which a PAM module that blocks without asking would leave on "Verifying".
    fn auth_wait(&mut self, now: Instant, worker: WorkerId, out: &mut Vec<Effect>) {
        let Some(Conversation {
            worker: Some(w),
            phase: Phase::Authenticating { .. },
            heard,
            ..
        }) = &self.conversation
        else {
            return;
        };
        if *w != worker {
            return;
        }
        let waited = now.saturating_duration_since(*heard);
        if waited < AUTH_WAIT {
            return out.push(Effect::Arm {
                timer: Timer::Auth(worker),
                after: AUTH_WAIT - waited,
            });
        }
        self.fail_conversation(ErrorKind::Failed, AUTH_TIMED_OUT.into(), out);
    }

    fn greeter_gone(&mut self, out: &mut Vec<Effect>) {
        self.drop_conversation(out);
        if let Some(g) = self.greeter.as_ref().filter(|g| !g.leaving) {
            out.push(Effect::Kill(g.worker));
        }
    }

    fn worker_exited(&mut self, worker: WorkerId, out: &mut Vec<Effect>) {
        if self.greeter.as_ref().is_some_and(|g| g.worker == worker) {
            return self.greeter_exited(out);
        }
        if let Some(at) = self.stalled.iter().position(|s| s.worker == worker) {
            let vt = self.stalled.remove(at).vt;
            if vt != GREETER_VT {
                out.push(Effect::Disallocate(vt));
            }
            return;
        }
        if let Some(c) = self
            .conversation
            .as_mut()
            .filter(|c| c.worker == Some(worker))
        {
            c.worker = None;
            let reauthed = matches!(c.route, Route::Resume { .. })
                && matches!(
                    c.phase,
                    Phase::Authenticated { .. } | Phase::Unlocking { .. }
                );
            let checked = matches!(c.phase, Phase::Admin { .. });
            if !reauthed && !checked {
                self.fail_conversation(ErrorKind::Failed, WORKER_ENDED.into(), out);
            }
            return;
        }
        if self.autologin.as_ref().is_some_and(|a| a.worker == worker) {
            let a = self.autologin.take().expect("autologin worker");
            out.push(Effect::Log(
                Level::Warn,
                format!("autologin of {}: {WORKER_ENDED}", a.user),
            ));
            return self.bring_greeter(out);
        }
        if let Some(at) = self.session_workers.iter().position(|s| s.worker == worker) {
            out.push(Effect::Disallocate(self.session_workers.remove(at).vt));
        }
    }

    fn greeter_exited(&mut self, out: &mut Vec<Effect>) {
        let g = self.greeter.take().expect("greeter");
        self.drop_conversation(out);
        if g.leaving {
            self.runs.ended(true);
            if g.relaunch {
                self.spawn_greeter(out);
            }
            return;
        }
        match self.runs.ended(false) {
            AfterGreeter::TextLogin => {
                out.push(Effect::SwitchTo(TEXT_LOGIN_VT));
                out.push(Effect::Log(
                    Level::Warn,
                    format!(
                        "the login screen failed {MAX_FAILURES} times in a row; \
                     the text login on VT {TEXT_LOGIN_VT} takes over"
                    ),
                ));
            }
            AfterGreeter::Again if self.conversation.is_some() => {}
            AfterGreeter::Again => self.spawn_greeter(out),
        }
    }

    fn session_request(
        &mut self,
        world: &World,
        id: &str,
        request: SessionRequest,
        seat_active: Option<String>,
        out: &mut Vec<Effect>,
    ) {
        if self.sessions.by_id(id).is_none() {
            return;
        }
        match request {
            SessionRequest::Hello { interface } => {
                self.hello(id, interface, seat_active.as_deref(), out)
            }
            SessionRequest::Outputs { outputs } => {
                self.shown_outputs(world, id, outputs, seat_active.as_deref(), out)
            }
            // Only the session on screen may hand the console to the login screen.
            SessionRequest::SwitchUser if seat_active.as_deref() == Some(id) => {
                // A notice still waiting for a login screen goes first.
                self.notice.get_or_insert(Notice::SwitchUser);
                self.bring_greeter(out)
            }
            SessionRequest::SwitchUser => {}
        }
    }

    fn session_removed(
        &mut self,
        now: Instant,
        world: &World,
        id: &str,
        seat_active: Result<Option<String>, SeatUnread>,
        out: &mut Vec<Effect>,
    ) {
        let read = seat_active.is_ok();
        // A closing session can still be seat0's active one; nothing else is on screen then.
        let seat_active = seat_active.unwrap_or_default().filter(|a| a != id);
        let unread = self.remote.unread.remove(id).is_some() | self.remote.left_out.remove(id);
        self.locked.remove(id);
        if self.orphans.iter().any(|o| o.id == id) {
            return self.orphan_gone(world, id, seat_active, out);
        }
        self.endings.remove(id);
        self.viewed_before.remove(id);
        let Some(entry) = self.sessions.remove(id) else {
            // It may have been on screen, as recovery could not tell.
            if unread && seat_active.is_none() {
                return self.bring_greeter(out);
            }
            if self.start_in_flight() || self.remote_start_in_flight() {
                self.removed_early.push((id.into(), seat_active.clone()));
            }
            // Likely a timed-out worker's session, leaving its VT on screen; or a text login
            // seat0 showed while this daemon had only background sessions or none.
            let stalled = self.stalled.iter().any(|s| s.vt != GREETER_VT);
            let shown = read && self.shown_ended(world, id);
            self.forget_shown(id);
            if !self.start_in_flight() && seat_active.is_none() && (stalled || shown) {
                self.bring_greeter(out);
            }
            return;
        };
        let resuming = self.conversation.as_ref().is_some_and(
            |c| matches!(&c.route, Route::Resume { id: resumed, .. } if resumed == id),
        );
        if resuming {
            self.fail_conversation(ErrorKind::Failed, SESSION_ENDED.into(), out);
        }
        self.remote_session_gone(&entry);
        // A recovered session has no worker of this daemon to free its VT on exit.
        if entry.started.is_none() {
            out.push(Effect::Disallocate(entry.vt));
        }
        if seat_active.is_none() {
            if entry
                .started
                .is_some_and(|t| now.duration_since(t) < EARLY_END)
            {
                self.notice = Some(Notice::SessionEndedEarly);
            }
            self.bring_greeter(out);
        }
    }

    /// Brings the login screen once session `id`, which seat0 showed, closes with nothing else
    /// taking the seat; a failed read of the seat leaves the console as it is.
    fn session_closed(
        &mut self,
        world: &World,
        id: &str,
        seat_active: Result<Option<String>, SeatUnread>,
        out: &mut Vec<Effect>,
    ) {
        let shown = self.shown_ended(world, id);
        self.forget_shown(id);
        let Ok(seat_active) = seat_active else {
            return;
        };
        let seat_free = seat_active.is_none_or(|a| a == id);
        if !self.start_in_flight() && seat_free && shown {
            self.bring_greeter(out);
        }
    }

    /// Drops session `id` as the one seat0 shows once its end was handled, so its removal after
    /// a close, or a missed close, never acts on a getty shown later.
    fn forget_shown(&mut self, id: &str) {
        if self.shown.as_ref().is_some_and(|(s, _)| s == id) {
            self.shown = None;
        }
    }

    /// Drops orphan `id`; once none is left, follows `after_orphans`.
    fn orphan_gone(
        &mut self,
        world: &World,
        id: &str,
        seat_active: Option<String>,
        out: &mut Vec<Effect>,
    ) {
        self.orphans.retain(|o| o.id != id);
        if !self.orphans.is_empty() {
            return;
        }
        let seat_taken = (seat_active.as_deref()).is_some_and(|a| self.sessions.by_id(a).is_some());
        match std::mem::replace(&mut self.after_orphans, AfterOrphans::Nothing) {
            AfterOrphans::Greeter => self.bring_greeter(out),
            AfterOrphans::Replace if self.sessions.is_empty() => {
                self.autologin_or_greeter(world, out)
            }
            AfterOrphans::Replace if !seat_taken => self.bring_greeter(out),
            AfterOrphans::Replace | AfterOrphans::Nothing => {}
        }
    }

    /// Retries an orphan's end with a growing wait, and after `TERMINATE_TRIES` failures
    /// counts it gone, so no greeter waits on it for good. A session of the table is ended again
    /// the same way it was.
    fn terminate_failed(
        &mut self,
        now: Instant,
        world: &World,
        id: String,
        seat_active: Option<String>,
        out: &mut Vec<Effect>,
    ) {
        let Some(o) = self.orphans.iter_mut().find(|o| o.id == id) else {
            return self.ending_failed(now, id, out);
        };
        o.failed += 1;
        if o.failed < TERMINATE_TRIES {
            let after = TERMINATE_RETRY * 2u32.pow(o.failed - 1);
            return out.push(Effect::Arm {
                timer: Timer::Terminate(id),
                after,
            });
        }
        out.push(Effect::Log(
            Level::Warn,
            format!("greeter session {id} of an earlier start did not end; showing the login screen anyway"),
        ));
        self.orphan_gone(world, &id, seat_active, out);
    }

    /// Tries the end of table session `id` again after a growing wait, through the check that
    /// ended it, and leaves it running after `TERMINATE_TRIES` failures.
    fn ending_failed(&mut self, now: Instant, id: String, out: &mut Vec<Effect>) {
        if self.sessions.by_id(&id).is_none() {
            self.endings.remove(&id);
            return;
        }
        let Some(e) = self.endings.get_mut(&id) else {
            return;
        };
        e.failed += 1;
        if e.failed >= TERMINATE_TRIES {
            self.endings.remove(&id);
            return out.push(Effect::Log(
                Level::Warn,
                format!("session {id} did not end after {TERMINATE_TRIES} tries; leaving it"),
            ));
        }
        let after = TERMINATE_RETRY * 2u32.pow(e.failed - 1);
        match e.reason {
            EndReason::Orphaned => out.push(Effect::Arm {
                timer: Timer::Terminate(id),
                after,
            }),
            EndReason::Unviewed => self.end_unviewed_again(now, &id, after, out),
        }
    }

    /// Records that this daemon asked logind to end table session `id` for `reason`; the
    /// failures of an earlier end for the same reason still count.
    fn ending(&mut self, id: &str, reason: EndReason) {
        let fresh = Ending { reason, failed: 0 };
        let e = self.endings.entry(id.into()).or_insert(fresh);
        if e.reason != reason {
            *e = Ending { reason, failed: 0 };
        }
    }

    /// Asks logind to unlock session `id` and arms the wait; returns the `Unlocking` phase.
    fn unlock(&mut self, id: String, out: &mut Vec<Effect>) -> Phase {
        self.unlocks += 1;
        out.push(Effect::UnlockSession(id));
        out.push(Effect::Arm {
            timer: Timer::UnlockAck(self.unlocks),
            after: UNLOCK_WAIT,
        });
        Phase::Unlocking {
            generation: self.unlocks,
        }
    }

    /// Ends an `Unlocking` resume once the session dropped its lock or `UNLOCK_WAIT` ran out.
    fn finish_resume(&mut self, timed_out: bool, out: &mut Vec<Effect>) {
        let Some(Conversation {
            route: Route::Resume { id, vt },
            greeter,
            user,
            ..
        }) = self.conversation.take()
        else {
            return;
        };
        if timed_out {
            out.push(Effect::Log(
                Level::Info,
                format!(
                    "session {id} did not unlock within {UNLOCK_WAIT:?}; switching to it anyway"
                ),
            ));
        }
        out.push(Effect::SwitchTo(vt));
        self.bring_to_console(&id);
        if self.greeter_runs(greeter) {
            out.push(Effect::Reply(GreeterReply::Success));
            self.greeter_leaves();
        }
        self.remember_user(user, out);
    }

    /// The login screen picks `user` next.
    fn remember_user(&mut self, user: String, out: &mut Vec<Effect>) {
        if self.remembered.last_user.as_ref() != Some(&user) {
            self.remembered.last_user = Some(user);
            out.push(Effect::Remember(self.remembered.clone()));
        }
    }

    /// A session the console could not switch to may have just been unlocked for a resume:
    /// it is locked again, and the login screen stays.
    fn switch_failed(&mut self, vt: u16, out: &mut Vec<Effect>) {
        let Some(e) = self.sessions.iter().find(|e| e.vt == vt) else {
            return;
        };
        out.push(Effect::LockSession(e.id.clone()));
        self.bring_greeter(out);
    }

    /// VT 1 shows the login screen whenever the console is on it, unless autologin or a login
    /// in flight is about to take the console.
    fn console_on_greeter_vt(&mut self, out: &mut Vec<Effect>) {
        let leaving = self.greeter.as_ref().map(|g| g.leaving);
        let quiet = self.autologin.is_none() && self.conversation.is_none();
        match leaving {
            None if quiet => self.bring_greeter(out),
            Some(true) => self.bring_greeter(out),
            _ => {}
        }
    }

    fn greeter_leaves(&mut self) {
        if let Some(g) = &mut self.greeter {
            g.leaving = true;
        }
    }

    /// Shows the login screen: switches to a running greeter or starts one, once no orphaned
    /// greeter is left on VT 1.
    fn bring_greeter(&mut self, out: &mut Vec<Effect>) {
        if !self.orphans.is_empty() {
            self.after_orphans = AfterOrphans::Greeter;
            return;
        }
        match &mut self.greeter {
            Some(g) if g.leaving => {
                if !std::mem::replace(&mut g.relaunch, true) {
                    out.push(Effect::Kill(g.worker));
                    out.push(Effect::Arm {
                        timer: Timer::GreeterKill(g.worker),
                        after: KILL_WAIT,
                    });
                }
            }
            Some(_) => {
                out.push(Effect::SwitchTo(GREETER_VT));
                self.regreet = true;
            }
            None => self.spawn_greeter(out),
        }
    }

    /// A greeter still running `KILL_WAIT` after its kill hangs past SIGTERM: its session
    /// goes, which ends its worker too.
    fn greeter_outlived_kill(&mut self, worker: WorkerId, out: &mut Vec<Effect>) {
        let Some(g) = self.greeter.as_ref().filter(|g| g.worker == worker) else {
            return;
        };
        out.push(Effect::Log(
            Level::Warn,
            format!("the login screen did not end within {KILL_WAIT:?}; killing it"),
        ));
        if let Some(id) = &g.session {
            out.push(Effect::KillSession(id.clone()));
        }
    }

    fn spawn_greeter(&mut self, out: &mut Vec<Effect>) {
        let worker = self.next_worker();
        out.push(Effect::Spawn {
            worker,
            job: self.job(Mode::Greeter, GREETER_USER),
        });
        send_start(worker, GREETER_VT, None, out);
        self.greeter = Some(Greeter {
            worker,
            started: false,
            session: None,
            leaving: false,
            relaunch: false,
            notes: None,
            users: Vec::new(),
            full_names: FullNames::new(),
            interface: None,
        });
    }
}

fn error(kind: ErrorKind, text: String) -> GreeterReply {
    GreeterReply::Error { kind, text }
}

fn refused(text: &str) -> Effect {
    Effect::Reply(error(ErrorKind::Refused, text.into()))
}

/// `s` as the table holds it when it is a seat0 user session reprise-login started. One other
/// than `seat_active` is a background one when `before` lists it, or with no `before`, when a
/// remote login started it.
fn table_entry(
    s: &LogindSession,
    seat_active: Option<&str>,
    before: Option<&BTreeSet<String>>,
) -> Option<SessionEntry> {
    if s.seat != "seat0" || s.class != "user" || !user_service(&s.service) {
        return None;
    }
    Some(SessionEntry {
        id: s.id.clone(),
        user: s.user.clone(),
        uid: s.uid,
        vt: s.vt,
        started: None,
        background: seat_active != Some(&s.id)
            && before.map_or(remote_service(&s.service), |ids| ids.contains(&s.id)),
        interface: None,
        outputs: Vec::new(),
    })
}

/// Whether `service` is the PAM service of a user session reprise-login starts.
fn user_service(service: &str) -> bool {
    repriselogin::USER_SERVICES.contains(&service)
}

/// Whether `service` is the PAM service of a remote login's session.
fn remote_service(service: &str) -> bool {
    [Mode::Remote, Mode::RemoteNla]
        .iter()
        .any(|m| m.service() == service)
}

fn send_start(worker: WorkerId, vt: u16, interface: Option<Interface>, out: &mut Vec<Effect>) {
    out.push(Effect::ToWorker {
        worker,
        msg: ToWorker::Start {
            vt,
            background: false,
            interface,
        },
    });
    out.push(Effect::Arm {
        timer: Timer::Start(worker),
        after: START_WAIT,
    });
}

#[cfg(test)]
mod account_tests;
#[cfg(test)]
mod power_tests;
#[cfg(test)]
mod remote_tests;
#[cfg(test)]
mod switching_tests;
#[cfg(test)]
mod tests;
