//! Remote logins from the RDP front: checked against the group and PAM or the stored NT hash,
//! routed to the user's session or a new background one, then handed over to its reprise-rdp.
//!
//! Which sessions get a hand-over link: every background session, whatever `enabled` and the
//! group say, since a client may still be connected; at a start also each console session whose
//! hand-over server runs; and no other one, so no such server starts where no client is.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use log::Level;
use repriselogin::account::{nt_hash, same_hash};
use repriselogin::front::{FrontEvent, FrontRequest, NlaUser, Secret};
use repriselogin::greeter::Note;
use repriselogin::machine::MachineConfig;
use repriselogin::throttle::{Attempt, Pause, Throttle, place};
use zeroize::Zeroizing;

use super::account::{Accounts, Heard, hear};
use super::{
    Conversation, Daemon, Effect, GREETER_VT, Job, LOOK_UP_FAILED, Looked, NO_VT, Phase,
    START_WAIT, SessionWorker, Timer, WORKER_ENDED, WorkerId, World,
};
use crate::table::SessionEntry;
use crate::vt;
use crate::worker::{FromWorker, Mode, ToWorker};

/// A refused login hears `Denied` this long after its `Authenticate`, whatever refused it.
pub const REFUSE_DELAY: Duration = Duration::from_secs(3);
/// How long after its `Authenticate` a login has to reach its session.
pub const HANDOVER_DEADLINE: Duration = Duration::from_secs(8);
/// Most logins in their group look-up or PAM check at once.
pub const MAX_REMOTE_CHECKS: usize = 4;
/// Logins held at once. The front holds at most 32 connections before their verdict and 32
/// for their hand-over, so one past this misbehaves.
pub const MAX_LOGINS: usize = 128;
/// Hand-overs of one user that no server has taken yet; one more is denied, so an account whose
/// server takes none leaves the other places free.
const MAX_FORWARDS: usize = 4;
const MAX_USER_NAME: usize = 32;
/// A refusal that costs the front nothing, before any check, is logged once this often per
/// reason; the rest are counted into the next line.
pub(super) const GATE_LOG_EVERY: Duration = Duration::from_secs(60);
/// The first wait before the front's list is looked up again, doubled with each failed round.
const RELIST_RETRY: Duration = Duration::from_secs(30);
const RELIST_RETRY_MOST: Duration = Duration::from_secs(300);
/// How long a stored password's account stays missing, up to a round with no failed look-up,
/// before the password goes: NSS misses accounts while homed restarts or sssd is offline.
pub const GONE_CHECK: Duration = Duration::from_secs(600);

const MOST_SESSIONS: &str = "the computer runs its most sessions";
/// A password that must be changed reaches only a running session; a new one asks for the change.
const EXPIRED_NEW: &str = "the password has expired and the user has no session to reconnect to";

/// A user's Remote Desktop password as the store keeps it: 32 uppercase hex characters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredPassword {
    pub user: String,
    pub uid: u32,
    pub nt_hash: Zeroizing<String>,
    /// The minimum length in force when it was set.
    pub min_len: usize,
}

/// Who asked for a look-up: the login of a front conn, an account link, the administrator check,
/// or the front's list of NLA users in its `generation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LookUpKey {
    Conn(u64),
    Account(u64),
    Admin(WorkerId),
    Listed { uid: u32, generation: u32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Inhibit {
    #[default]
    Nothing,
    Idle,
    SleepAndIdle,
}

/// What the backend does with `reprise-login-rdp.service` and the socket holding its port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrontUnit {
    /// Holds `port` from boot on, moving the socket and its front when the port changed, and
    /// starts the front.
    Start { port: u16 },
    /// Stops the front and frees the port, from boot on too.
    Stop,
}

/// The rounds of group look-ups behind `listed`: one runs at a time, and any number of requests
/// during it run one more round after it.
#[derive(Default)]
struct Listing {
    /// The current round's; answers from other rounds are dropped.
    generation: u32,
    /// Stored uids whose answer in the current round is still out.
    awaiting: HashSet<u32>,
    again: bool,
    /// A look-up of the current round failed.
    failed: bool,
    /// The next retry's wait; zero until a round fails.
    backoff: Duration,
    retrying: bool,
    /// The front has said Hello on its link.
    greeted: bool,
    /// The front waits for its first list, which goes once a round is over: until then it holds
    /// its clients back, and a list that lacks a user would offer that one the wrong login.
    owed: bool,
    /// Stored uids whose account NSS did not find, with when it first missed it.
    missing: HashMap<u32, Instant>,
    /// Those the current round missed.
    missed: HashSet<u32>,
    gone_check_armed: bool,
}

#[derive(Default)]
pub(super) struct Remote {
    pub(super) front: bool,
    pub(super) passwords: Vec<StoredPassword>,
    /// Uids of stored passwords whose users the last look-up found in the group; the front gets
    /// only theirs.
    pub(super) listed: HashSet<u32>,
    listing: Listing,
    pub(super) accounts: Accounts,
    tls_throttle: Throttle,
    /// Failed delegated NLA passwords, which the front has already proved.
    nla_throttle: Throttle,
    logins: BTreeMap<u64, Login>,
    /// Background session starts in flight, by uid.
    starting: HashMap<u32, Starting>,
    /// Start workers killed at `START_WAIT`, with their VTs, until they exit.
    stalled: HashMap<WorkerId, u16>,
    /// Clients connected to each uid's session; a uid with none has no entry.
    pub(super) viewers: HashMap<u32, u32>,
    /// Uids whose hand-over link is up.
    linked: HashSet<u32>,
    /// Uids whose lost link is reopening, until the new link first reports.
    reopening: HashSet<u32>,
    /// Background sessions with no viewer, by session id.
    pub(super) disconnects: HashMap<String, Unviewed>,
    generations: u32,
    inhibit: Inhibit,
    gate_log: GateLog,
}

/// When each reason for refusing a login before any check was last logged, and the refusals
/// held back since.
#[derive(Default)]
pub(super) struct GateLog(HashMap<&'static str, (Instant, u32)>);

impl GateLog {
    /// The refusals held back since `why` was last logged, when it is logged now.
    pub(super) fn take(&mut self, now: Instant, why: &'static str) -> Option<u32> {
        match self.0.get_mut(why) {
            Some((at, held)) if now.saturating_duration_since(*at) < GATE_LOG_EVERY => {
                *held += 1;
                None
            }
            _ => Some(self.0.insert(why, (now, 0)).map_or(0, |(_, held)| held)),
        }
    }
}

impl Remote {
    fn throttle_mut(&mut self, nla: bool) -> &mut Throttle {
        match nla {
            true => &mut self.nla_throttle,
            false => &mut self.tls_throttle,
        }
    }
}

struct Login {
    peer: IpAddr,
    /// The name the client gave; the hand-over must carry the same.
    user: String,
    /// The password, until the hash compare (`nla`) or PAM's prompt takes it.
    secret: Option<Zeroizing<String>>,
    at: Instant,
    /// The failure counted from the start of the check, taken back once verified.
    attempt: Option<Attempt>,
    /// Delegated under NLA, so counted by `nla_throttle`.
    nla: bool,
    /// `Denied`'s back-off as the address stood after this `Authenticate`, so it is the
    /// same whatever refuses the login and whenever.
    backoff_s: u32,
    /// `Verified` went out.
    verified: bool,
    step: Step,
    /// Its group look-up is still out, given up or not; it counts among `MAX_REMOTE_CHECKS`.
    looking_up: bool,
}

impl Login {
    fn denied(&self, conn: u64) -> Effect {
        let &Login { backoff_s, verified, .. } = self;
        Effect::ToFront(FrontEvent::Denied { conn, backoff_s, verified })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    LookingUp,
    /// A `Remote` worker checks the password, or a `RemoteNla` worker the account, of `uid`.
    Checking {
        worker: WorkerId,
        uid: u32,
    },
    /// Verified; waits for `uid`'s session start in flight.
    Starting {
        uid: u32,
    },
    /// Waits for `uid`'s hand-over link.
    Linking {
        uid: u32,
    },
    /// `Accepted` went to the front, which answers with `Ready`.
    Accepted {
        uid: u32,
    },
    /// The backend passes the conn to `uid`'s session, answering with `Forwarded`.
    Forwarding {
        uid: u32,
    },
    /// `Denied` goes out once `REFUSE_DELAY` has passed.
    Refused,
    /// The front gave it up; it holds its place among `MAX_LOGINS` until its deadline, as its
    /// timers run until then.
    Gone,
}

impl Step {
    fn uid(self) -> Option<u32> {
        match self {
            Step::Checking { uid, .. }
            | Step::Starting { uid }
            | Step::Linking { uid }
            | Step::Accepted { uid }
            | Step::Forwarding { uid } => Some(uid),
            Step::LookingUp | Step::Refused | Step::Gone => None,
        }
    }
}

pub(super) struct Unviewed {
    /// When the last viewer left, or the session started or was found without one.
    since: Instant,
    /// The armed `Timer::Disconnected`'s; an older one is stale.
    generation: Option<u32>,
}

struct Starting {
    worker: WorkerId,
    vt: u16,
    /// PAM's name for the account.
    user: String,
}

impl Daemon {
    pub fn set_remote_passwords(&mut self, passwords: Vec<StoredPassword>) -> Vec<Effect> {
        self.remote.listed.retain(|&uid| passwords.iter().any(|p| p.uid == uid));
        self.remote.passwords = passwords;
        let mut out = Vec::new();
        self.tell_passwords(&mut out);
        out
    }

    fn tell_passwords(&self, out: &mut Vec<Effect>) {
        if self.remote.front && !self.remote.listing.owed {
            out.push(self.passwords_event());
        }
    }

    fn settle_first_list(&mut self, out: &mut Vec<Effect>) {
        if std::mem::take(&mut self.remote.listing.owed) {
            self.tell_passwords(out);
        }
    }

    /// The stored passwords of the users in the group, never root's.
    pub(super) fn passwords_event(&self) -> Effect {
        let users = (self.remote.passwords.iter())
            .filter(|p| p.uid != 0 && self.remote.listed.contains(&p.uid))
            .map(|p| NlaUser { user: p.user.clone(), nt_hash: p.nt_hash.clone() })
            .collect();
        Effect::ToFront(FrontEvent::Passwords { users })
    }

    /// For a linked front. A call during a round runs one more after it.
    pub(super) fn look_up_listed(&mut self, out: &mut Vec<Effect>) {
        if !self.remote.front || !self.config.remote.enabled {
            return;
        }
        let l = &mut self.remote.listing;
        if !l.awaiting.is_empty() {
            l.again = true;
            return;
        }
        l.generation = l.generation.wrapping_add(1);
        l.failed = false;
        l.missed.clear();
        let passwords = &self.remote.passwords;
        l.missing.retain(|uid, _| passwords.iter().any(|p| p.uid == *uid));
        for p in self.remote.passwords.iter().filter(|p| p.uid != 0) {
            l.awaiting.insert(p.uid);
            out.push(Effect::LookUp {
                key: LookUpKey::Listed { uid: p.uid, generation: l.generation },
                user: p.user.clone(),
                groups: vec![self.config.remote.group.clone()],
            });
        }
        if l.awaiting.is_empty() {
            self.settle_first_list(out);
        }
    }

    pub(super) fn listed_member(
        &mut self,
        now: Instant,
        uid: u32,
        generation: u32,
        found: Looked,
        out: &mut Vec<Effect>,
    ) {
        let l = &mut self.remote.listing;
        if generation != l.generation || !l.awaiting.remove(&uid) {
            return;
        }
        let failed = found == Looked::Failed;
        l.failed |= failed;
        if let Some(p) = self.remote.passwords.iter().find(|p| p.uid == uid) {
            let (user, group) = (&p.user, &self.config.remote.group);
            let listed = uid != 0 && found == Looked::Account { uid, member: true };
            let changed = match listed {
                true => self.remote.listed.insert(uid),
                false => self.remote.listed.remove(&uid),
            };
            if changed || failed {
                let why = match found {
                    _ if listed => format!("{user} is in {group}"),
                    Looked::Failed => format!("{user}'s group look-up failed"),
                    Looked::Account { uid: f, .. } if f == uid => {
                        format!("{user} is not in {group}")
                    }
                    _ => format!("{user}'s account is gone or has another uid"),
                };
                let (level, what) = match listed {
                    true => (Level::Info, "takes"),
                    false => (Level::Warn, "leaves out"),
                };
                let text = format!("{why}; the front {what} their Remote Desktop password");
                log::log!(level, "{text}");
            }
            if changed {
                self.tell_passwords(out);
            }
            let l = &mut self.remote.listing;
            match found {
                Looked::Failed => {}
                Looked::Account { uid: f, .. } if f == uid => {
                    l.missing.remove(&uid);
                }
                Looked::Account { .. } => self.drop_passwords(|p| p.uid == uid, out),
                Looked::Missing => {
                    l.missing.entry(uid).or_insert(now);
                    l.missed.insert(uid);
                }
            }
        }
        if self.remote.listing.awaiting.is_empty() {
            self.drop_missing(now, out);
            self.listing_answered(out);
        }
    }

    /// After a round with no failed look-up, drops the passwords whose accounts it missed and
    /// that were missing `GONE_CHECK` ago too; arms the round that checks the rest.
    fn drop_missing(&mut self, now: Instant, out: &mut Vec<Effect>) {
        let l = &mut self.remote.listing;
        if !l.failed {
            let gone: HashSet<u32> = (l.missed.iter().copied())
                .filter(|uid| {
                    l.missing.get(uid).is_some_and(|&t| now.duration_since(t) >= GONE_CHECK)
                })
                .collect();
            if !gone.is_empty() {
                l.missing.retain(|uid, _| !gone.contains(uid));
                self.drop_passwords(|p| gone.contains(&p.uid), out);
            }
        }
        let l = &mut self.remote.listing;
        if !l.missing.is_empty() && !l.gone_check_armed {
            l.gone_check_armed = true;
            out.push(Effect::Arm { timer: Timer::GoneCheck, after: GONE_CHECK });
        }
    }

    fn listing_answered(&mut self, out: &mut Vec<Effect>) {
        self.settle_first_list(out);
        let l = &mut self.remote.listing;
        if std::mem::take(&mut l.again) {
            return self.look_up_listed(out);
        }
        if !l.failed {
            l.backoff = Duration::ZERO;
            return;
        }
        if l.retrying {
            return;
        }
        let after = l.backoff.max(RELIST_RETRY);
        l.backoff = (after * 2).min(RELIST_RETRY_MOST);
        l.retrying = true;
        out.push(Effect::Arm { timer: Timer::Relist, after });
    }

    pub(super) fn gone_check(&mut self, out: &mut Vec<Effect>) {
        let l = &mut self.remote.listing;
        l.gone_check_armed = false;
        if !l.missing.is_empty() {
            self.look_up_listed(out);
        }
    }

    pub(super) fn relist(&mut self, out: &mut Vec<Effect>) {
        let l = &mut self.remote.listing;
        l.retrying = false;
        if l.failed && l.awaiting.is_empty() {
            self.look_up_listed(out);
        }
    }

    /// A failed look-up of `user` says nothing either way.
    fn check_listed(&mut self, user: &str, found: Looked, out: &mut Vec<Effect>) {
        let Some(p) = self.remote.passwords.iter().find(|p| p.user == user) else {
            return;
        };
        let member = p.uid != 0 && found == Looked::Account { uid: p.uid, member: true };
        if found != Looked::Failed && member != self.remote.listed.contains(&p.uid) {
            self.look_up_listed(out);
        }
    }

    pub(super) fn front_linked(&mut self) {
        self.remote.front = true;
        self.remote.listing.greeted = false;
    }

    /// Off denies logins not handed over, keeping the links of uids with a session.
    pub(super) fn config_reloaded(
        &mut self,
        now: Instant,
        config: MachineConfig,
        out: &mut Vec<Effect>,
    ) {
        let was = self.config.remote.enabled;
        let ending = self.config.remote.end_disconnected_after_min;
        let regrouped = self.config.remote.group != config.remote.group;
        let (old, new) = (&self.config.login, &config.login);
        let restyled = (old.interface, &old.color_scheme) != (new.interface, &new.color_scheme);
        // Undoing the switch follows `color_scheme` again, so it has to be over this one.
        if restyled && self.remembered.high_contrast.take().is_some() {
            out.push(Effect::Remember(self.remembered.clone()));
        }
        self.config = config;
        if self.config.remote.end_disconnected_after_min != ending {
            let ids: BTreeSet<String> = self.remote.disconnects.keys().cloned().collect();
            for id in ids {
                self.arm_unviewed(now, &id, out);
            }
        }
        match (was, self.config.remote.enabled) {
            (false, true) => {
                out.push(self.front_unit());
            }
            (true, false) => {
                out.push(Effect::Front(FrontUnit::Stop));
                let pending: Vec<_> = (self.remote.logins.iter())
                    .filter(|(_, l)| !matches!(l.step, Step::Forwarding { .. }))
                    .map(|(&conn, l)| (conn, l.denied(conn)))
                    .collect();
                for (conn, denied) in pending {
                    self.forget(conn, out);
                    out.push(denied);
                }
                let keep: BTreeSet<u32> = self.sessions.iter().map(|e| e.uid).collect();
                self.remote.linked.retain(|uid| keep.contains(uid));
                out.push(Effect::CloseIntakes { keep });
            }
            // Moves the port, or retries a port another program held at the last start.
            (true, true) => out.push(self.front_unit()),
            // Frees a port whose socket was started by hand.
            (false, false) => out.push(Effect::Front(FrontUnit::Stop)),
        }
        if regrouped {
            let l = &mut self.remote.listing;
            l.awaiting.clear();
            l.again = false;
            if !self.remote.listed.is_empty() {
                self.remote.listed.clear();
                self.tell_passwords(out);
            }
        }
        self.look_up_listed(out);
    }

    pub(super) fn front_unit(&self) -> Effect {
        Effect::Front(match self.config.remote.enabled {
            true => FrontUnit::Start { port: self.config.remote.port },
            false => FrontUnit::Stop,
        })
    }

    pub(super) fn is_remote_worker(&self, worker: WorkerId) -> bool {
        self.checking_conn(worker).is_some()
            || self.starting_uid(worker).is_some()
            || self.remote.stalled.contains_key(&worker)
    }

    /// The VT remote start worker `worker` opens its session on, a timed-out one's included.
    pub(super) fn remote_session_vt(&self, worker: WorkerId) -> Option<u16> {
        (self.remote.starting.values())
            .find(|s| s.worker == worker)
            .map(|s| s.vt)
            .or_else(|| self.remote.stalled.get(&worker).copied())
    }

    fn checking_conn(&self, worker: WorkerId) -> Option<u64> {
        (self.remote.logins.iter())
            .find(|(_, l)| matches!(l.step, Step::Checking { worker: w, .. } if w == worker))
            .map(|(&conn, _)| conn)
    }

    fn starting_uid(&self, worker: WorkerId) -> Option<u32> {
        (self.remote.starting.iter()).find(|(_, s)| s.worker == worker).map(|(&uid, _)| uid)
    }

    /// Every VT a session holds, a start is about to take, or a timed-out start may still take.
    pub(super) fn taken_vts(&self) -> BTreeSet<u16> {
        let mut taken = self.sessions.taken_vts();
        taken.extend(self.remote.starting.values().map(|s| s.vt));
        taken.extend(self.remote.stalled.values());
        taken.extend((self.stalled.iter().map(|s| s.vt)).filter(|&vt| vt != GREETER_VT));
        if let Some(Conversation { phase: Phase::Starting { vt }, .. }) = &self.conversation {
            taken.insert(*vt);
        }
        taken.extend(self.autologin.as_ref().map(|a| a.vt));
        taken
    }

    pub(super) fn notes(&self) -> HashMap<String, Note> {
        self.sessions
            .notes(|uid| self.remote.viewers.contains_key(&uid), |id| self.locked.contains(id))
    }

    pub(super) fn front_request(
        &mut self,
        now: Instant,
        request: FrontRequest,
        out: &mut Vec<Effect>,
    ) {
        match request {
            // Restarting reprise-login restarts its front (PartOf) whatever the settings say.
            FrontRequest::Hello if !self.config.remote.enabled => {
                out.push(Effect::Front(FrontUnit::Stop));
            }
            FrontRequest::Hello => {
                if std::mem::replace(&mut self.remote.listing.greeted, true) {
                    log::warn!(
                        "the front said Hello again on its link; reading the group once a link"
                    );
                    out.push(self.passwords_event());
                } else {
                    self.remote.listing.owed = true;
                    self.look_up_listed(out);
                }
            }
            FrontRequest::Authenticate { .. } => self.authenticate(now, request, out),
            FrontRequest::Gone { conn } => self.forget(conn, out),
            FrontRequest::Ready { conn, .. } => {
                log::warn!("the front's Ready for conn {conn} came without its socket")
            }
        }
    }

    fn authenticate(&mut self, now: Instant, request: FrontRequest, out: &mut Vec<Effect>) {
        let FrontRequest::Authenticate { conn, peer, user, secret } = request else {
            return;
        };
        if self.remote.logins.contains_key(&conn) {
            return log::warn!("the front sent a second login for conn {conn}; ignoring it");
        }
        if self.remote.logins.len() >= MAX_LOGINS {
            let full = "the front holds the most logins";
            if let Some(held) = self.remote.gate_log.take(now, full) {
                log::warn!(
                    "the front holds {MAX_LOGINS} logins; ignoring conn {conn}'s{}",
                    held_back(held)
                );
            }
            return;
        }
        out.push(Effect::Arm { timer: Timer::Refuse(conn), after: REFUSE_DELAY });
        out.push(Effect::Arm { timer: Timer::Handover(conn), after: HANDOVER_DEADLINE });
        let checks = (self.remote.logins.values())
            .filter(|l| l.looking_up || matches!(l.step, Step::Checking { .. }))
            .count();
        let peer = peer.ip().to_canonical();
        let (nla, secret) = match secret {
            Secret::Delegated(password) => (true, password),
            Secret::Password(password) => (false, password),
        };
        self.remote.logins.insert(
            conn,
            Login {
                peer,
                user: user.clone(),
                secret: Some(secret),
                at: now,
                attempt: None,
                nla,
                backoff_s: 0,
                verified: false,
                step: Step::LookingUp,
                looking_up: false,
            },
        );
        let gate = self.gate(now, peer, nla, checks);
        let throttle = self.remote.throttle_mut(nla);
        let attempt = gate.is_none().then(|| throttle.failed(place(peer), now));
        let backoff = throttle.delay(place(peer), now);
        if let Some(l) = self.remote.logins.get_mut(&conn) {
            l.attempt = attempt;
            l.backoff_s = u32::try_from(backoff.as_millis().div_ceil(1000)).unwrap_or(u32::MAX);
        }
        if let Some(why) = gate {
            return match self.remote.gate_log.take(now, why) {
                Some(held) => {
                    let why = format!("{why}{}", held_back(held));
                    self.refuse(now, conn, &why, out)
                }
                None => self.refuse_unlogged(now, conn, out),
            };
        }
        if !valid_user_name(&user) {
            return self.refuse(now, conn, "the name is no account name", out);
        }
        let Some(l) = self.remote.logins.get_mut(&conn) else {
            return;
        };
        l.looking_up = true;
        out.push(Effect::LookUp {
            key: LookUpKey::Conn(conn),
            user,
            groups: vec![self.config.remote.group.clone()],
        });
    }

    /// Each kind of login (`nla` or TLS) backs off and pauses on its own failures.
    fn gate(
        &mut self,
        now: Instant,
        peer: IpAddr,
        nla: bool,
        checks: usize,
    ) -> Option<&'static str> {
        if !self.config.remote.enabled {
            return Some("remote logins are off");
        }
        let throttle = self.remote.throttle_mut(nla);
        if !throttle.delay(place(peer), now).is_zero() {
            return Some(match nla {
                true => "the address backs off after failed NLA logins",
                false => "the address backs off after failed TLS logins",
            });
        }
        let paused = match nla {
            true => "NLA logins are paused",
            false => "TLS logins are paused",
        };
        let why = match throttle.paused(now) {
            Pause::Off if checks < MAX_REMOTE_CHECKS => return None,
            Pause::Off => "too many remote logins are being checked",
            Pause::Started => {
                log::warn!("{paused} for 10 minutes after repeated failures");
                paused
            }
            Pause::Running => paused,
        };
        // The address backs off as after any refusal: one that never has to wait sees a pause or
        // another login's check, and with them which accounts exist.
        let attempt = throttle.failed(place(peer), now);
        throttle.spare_others(attempt);
        Some(why)
    }

    pub(super) fn member(&mut self, now: Instant, conn: u64, found: Looked, out: &mut Vec<Effect>) {
        let Some(l) = self.remote.logins.get_mut(&conn) else {
            return;
        };
        l.looking_up = false;
        if l.step != Step::LookingUp {
            return;
        }
        let (user, nla) = (l.user.clone(), l.nla);
        // With a directory service down, a local account is found and any other name fails, so the
        // address backs off as after a wrong password: else its back-off tells which names exist.
        if found == Looked::Failed
            && let Some(attempt) = l.attempt.take()
        {
            self.remote.throttle_mut(nla).spare_others(attempt);
        }
        self.check_listed(&user, found, out);
        let uid = match found {
            Looked::Failed => return self.refuse(now, conn, LOOK_UP_FAILED, out),
            Looked::Missing => return self.refuse(now, conn, "no such account", out),
            Looked::Account { uid: 0, .. } => {
                return self.refuse(now, conn, "root never logs in remotely", out);
            }
            Looked::Account { member: false, .. } => {
                let why = "the account is not in the remote logins' group";
                return self.refuse(now, conn, why, out);
            }
            Looked::Account { uid, .. } => uid,
        };
        let l = self.remote.logins.get_mut(&conn).expect("login");
        let mode = match l.nla.then(|| l.secret.take()).flatten() {
            Some(password) => {
                let stored =
                    (self.remote.passwords.iter()).find(|p| p.uid == uid && p.user == l.user);
                match stored {
                    None => {
                        let why = "the account has no Remote Desktop password";
                        return self.refuse(now, conn, why, out);
                    }
                    Some(p) if !same_hash(&nt_hash(&password), &p.nt_hash) => {
                        let why = "a wrong Remote Desktop password";
                        return self.refuse(now, conn, why, out);
                    }
                    Some(_) => Mode::RemoteNla,
                }
            }
            None => Mode::Remote,
        };
        let worker = self.next_worker();
        let l = self.remote.logins.get_mut(&conn).expect("login");
        l.step = Step::Checking { worker, uid };
        out.push(Effect::Spawn {
            worker,
            job: Job {
                mode,
                user: l.user.clone(),
                autologin_user: None,
                greeter_socket: false,
                rhost: Some(l.peer.to_string()),
            },
        });
    }

    pub(super) fn remote_worker_message(
        &mut self,
        now: Instant,
        world: &World,
        worker: WorkerId,
        msg: FromWorker,
        out: &mut Vec<Effect>,
    ) {
        if let Some(conn) = self.checking_conn(worker) {
            return self.check_message(now, world, conn, worker, msg, out);
        }
        if let Some(uid) = self.starting_uid(worker) {
            return self.start_message(now, uid, worker, msg, out);
        }
        if let FromWorker::Started { session_id, .. } = msg {
            log::warn!(
                "background session {session_id} opened after its start timed out; ending it"
            );
            out.push(Effect::TerminateSession(session_id));
        }
    }

    fn check_message(
        &mut self,
        now: Instant,
        world: &World,
        conn: u64,
        worker: WorkerId,
        msg: FromWorker,
        out: &mut Vec<Effect>,
    ) {
        let l = self.remote.logins.get_mut(&conn).expect("login");
        let Step::Checking { uid, .. } = l.step else {
            return;
        };
        match hear(worker, msg, &mut l.secret, uid, out) {
            Heard::Waiting => {}
            Heard::Passed { expired: true, .. } if self.sessions.by_uid(uid).is_none() => {
                out.push(Effect::Kill(worker));
                self.refuse(now, conn, EXPIRED_NEW, out);
            }
            Heard::Passed { user, .. } => self.verified(now, world, conn, user, out),
            Heard::Refused(why) | Heard::Failed(_, why) => self.refuse(now, conn, &why, out),
        }
    }

    /// Routes the login to its user's session, to its start in flight, or to a new background
    /// session its worker opens; every other worker is cancelled. A background session with no
    /// client restarts its disconnect time.
    fn verified(
        &mut self,
        now: Instant,
        world: &World,
        conn: u64,
        user: String,
        out: &mut Vec<Effect>,
    ) {
        let l = self.remote.logins.get_mut(&conn).expect("login");
        let Step::Checking { worker, uid } = l.step else {
            return;
        };
        out.push(Effect::ToFront(FrontEvent::Verified { conn }));
        l.verified = true;
        if let Some(attempt) = l.attempt.take() {
            let throttle = match l.nla {
                true => &mut self.remote.nla_throttle,
                false => &mut self.remote.tls_throttle,
            };
            throttle.succeeded(place(l.peer), attempt, now);
            l.backoff_s = 0;
        }
        let cancel = Effect::ToWorker { worker, msg: ToWorker::Cancel };
        let starting = self.remote.starting.contains_key(&uid);
        if !starting && self.sessions.by_uid(uid).is_none() {
            self.take_leftovers(world, &user, Some(uid), out);
        }
        if let Some(e) = self.sessions.by_uid(uid) {
            out.push(cancel);
            if e.background && !self.remote.viewers.contains_key(&uid) {
                let id = e.id.clone();
                self.arm_disconnected(now, id, out);
            }
            self.ask_link(uid, out);
            return self.link(conn, uid, out);
        }
        if starting {
            out.push(cancel);
            return self.set_step(conn, Step::Starting { uid });
        }
        let most = self.config.remote.max_sessions as usize;
        if self.sessions.len() + self.remote.starting.len() >= most {
            out.push(cancel);
            return self.refuse(now, conn, MOST_SESSIONS, out);
        }
        let Some(vt) = vt::pick(&self.taken_vts(), world.kernel_open, world.active_vt) else {
            out.push(cancel);
            return self.refuse(now, conn, NO_VT, out);
        };
        out.push(Effect::ToWorker {
            worker,
            msg: ToWorker::Start { vt, background: true, interface: None },
        });
        out.push(Effect::Arm { timer: Timer::Start(worker), after: START_WAIT });
        (self.remote.starting).insert(uid, Starting { worker, vt, user });
        self.set_step(conn, Step::Starting { uid });
    }

    fn start_message(
        &mut self,
        now: Instant,
        uid: u32,
        worker: WorkerId,
        msg: FromWorker,
        out: &mut Vec<Effect>,
    ) {
        match msg {
            FromWorker::Prompt { .. } => {
                out.push(Effect::ToWorker { worker, msg: ToWorker::Answer(None) })
            }
            FromWorker::Authenticated { .. } | FromWorker::Changing => {}
            FromWorker::Failed { text, .. } => self.start_failed(now, uid, &text, out),
            FromWorker::Started { session_id, .. } => {
                let s = self.remote.starting.remove(&uid).expect("start");
                self.session_workers.push(SessionWorker { worker, vt: s.vt });
                if self.sessions.by_uid(uid).is_some() {
                    log::warn!(
                        "{}'s background session {session_id} started beside a running \
                             one; ending it",
                        s.user
                    );
                    out.push(Effect::TerminateSession(session_id));
                } else {
                    self.sessions.insert(SessionEntry {
                        background: true,
                        ..SessionEntry::new(session_id.clone(), s.user, uid, s.vt, Some(now))
                    });
                    self.arm_disconnected(now, session_id, out);
                }
                self.ask_link(uid, out);
                for conn in self.conns(Step::Starting { uid }) {
                    self.link(conn, uid, out);
                }
            }
        }
    }

    fn start_failed(&mut self, now: Instant, uid: u32, why: &str, out: &mut Vec<Effect>) {
        let Some(s) = self.remote.starting.remove(&uid) else {
            return;
        };
        log::warn!("{}'s background session did not start: {why}", s.user);
        for conn in self.conns(Step::Starting { uid }) {
            self.refuse(now, conn, why, out);
        }
    }

    pub(super) fn remote_worker_exited(
        &mut self,
        now: Instant,
        worker: WorkerId,
        out: &mut Vec<Effect>,
    ) {
        if let Some(conn) = self.checking_conn(worker) {
            return self.refuse(now, conn, WORKER_ENDED, out);
        }
        if let Some(uid) = self.starting_uid(worker) {
            return self.start_failed(now, uid, WORKER_ENDED, out);
        }
        if let Some(vt) = self.remote.stalled.remove(&worker) {
            out.push(Effect::Disallocate(vt));
        }
    }

    pub(super) fn remote_start_timed_out(
        &mut self,
        now: Instant,
        worker: WorkerId,
        out: &mut Vec<Effect>,
    ) {
        let Some(uid) = self.starting_uid(worker) else {
            return;
        };
        out.push(Effect::Kill(worker));
        let vt = self.remote.starting[&uid].vt;
        self.remote.stalled.insert(worker, vt);
        let why = format!("the session did not start within {START_WAIT:?}");
        self.start_failed(now, uid, &why, out);
    }

    fn ask_link(&mut self, uid: u32, out: &mut Vec<Effect>) {
        if self.config.remote.enabled {
            self.open_link(uid, out);
        }
    }

    fn open_link(&mut self, uid: u32, out: &mut Vec<Effect>) {
        if !self.remote.linked.contains(&uid) {
            out.push(Effect::OpenIntake { uid });
        }
    }

    fn link(&mut self, conn: u64, uid: u32, out: &mut Vec<Effect>) {
        if self.remote.linked.contains(&uid) {
            out.push(Effect::ToFront(FrontEvent::Accepted { conn }));
            self.set_step(conn, Step::Accepted { uid });
        } else {
            self.set_step(conn, Step::Linking { uid });
        }
    }

    fn set_step(&mut self, conn: u64, step: Step) {
        if let Some(l) = self.remote.logins.get_mut(&conn) {
            l.step = step;
        }
    }

    fn conns(&self, step: Step) -> Vec<u64> {
        (self.remote.logins.iter()).filter(|(_, l)| l.step == step).map(|(&conn, _)| conn).collect()
    }

    /// `Denied` waits until `REFUSE_DELAY` after the `Authenticate`, so a refusal takes as long as
    /// a wrong password. The caller ends the login's worker.
    fn refuse(&mut self, now: Instant, conn: u64, why: &str, out: &mut Vec<Effect>) {
        if let Some(l) = self.remote.logins.get(&conn) {
            log::info!("a remote login from {} was refused: {why}", l.peer);
        }
        self.refuse_unlogged(now, conn, out);
    }

    fn refuse_unlogged(&mut self, now: Instant, conn: u64, out: &mut Vec<Effect>) {
        let Some(l) = self.remote.logins.get_mut(&conn) else {
            return;
        };
        let checking = matches!(l.step, Step::LookingUp | Step::Checking { .. });
        l.step = Step::Refused;
        l.secret = None;
        let waited = now.saturating_duration_since(l.at);
        if waited < REFUSE_DELAY {
            return;
        }
        if checking {
            log::warn!(
                "the check of a remote login from {} was slow: {waited:?}, past the \
                     {REFUSE_DELAY:?} a refusal waits",
                l.peer
            );
        }
        self.deny(conn, out);
    }

    fn deny(&mut self, conn: u64, out: &mut Vec<Effect>) {
        if let Some(l) = self.remote.logins.get(&conn).filter(|l| l.step == Step::Refused) {
            out.push(l.denied(conn));
            self.remote.logins.remove(&conn);
        }
    }

    /// A timer of an earlier login with the same conn does nothing.
    pub(super) fn refuse_delay_over(&mut self, now: Instant, conn: u64, out: &mut Vec<Effect>) {
        if (self.remote.logins.get(&conn)).is_some_and(|l| now >= l.at + REFUSE_DELAY) {
            self.deny(conn, out);
        }
    }

    /// A session started for the login keeps running for a reconnect. An unconfirmed forward is
    /// dropped, as the front gave its socket away already.
    pub(super) fn handover_deadline(&mut self, now: Instant, conn: u64, out: &mut Vec<Effect>) {
        let Some(l) = self.remote.logins.get(&conn) else {
            return;
        };
        if now < l.at + HANDOVER_DEADLINE {
            return;
        }
        if let Step::Gone = l.step {
            self.remote.logins.remove(&conn);
            return;
        }
        if let Step::Forwarding { .. } = l.step {
            log::warn!(
                "the remote login from {} was not handed to its session within \
                     {HANDOVER_DEADLINE:?}",
                l.peer
            );
            self.remote.logins.remove(&conn);
            return out.push(Effect::DropConn { conn });
        }
        log::info!(
            "a remote login from {} did not reach its session within {HANDOVER_DEADLINE:?}",
            l.peer
        );
        let denied = l.denied(conn);
        self.forget(conn, out);
        self.remote.logins.remove(&conn);
        out.push(denied);
        out.push(Effect::DropConn { conn });
    }

    /// It holds its place until its `Handover` timer, which the deadline makes its last.
    fn forget(&mut self, conn: u64, out: &mut Vec<Effect>) {
        let Some(l) = self.remote.logins.get_mut(&conn) else {
            return;
        };
        match l.step {
            Step::Checking { worker, .. } => out.push(Effect::Kill(worker)),
            Step::Forwarding { .. } => out.push(Effect::DropConn { conn }),
            _ => {}
        }
        l.step = Step::Gone;
        l.secret = None;
    }

    /// Its conns go along, hand-overs in flight included; session starts in flight go on.
    pub(super) fn front_lost(&mut self, out: &mut Vec<Effect>) {
        self.remote.front = false;
        self.remote.listing.greeted = false;
        self.remote.listing.owed = false;
        let conns: Vec<_> = self.remote.logins.keys().copied().collect();
        for conn in conns {
            self.forget(conn, out);
        }
    }

    /// A login whose session ended since is denied, so the intake never opens a link for a uid the
    /// daemon no longer tracks. `peer`, the address the passed socket is connected to, must be the
    /// one the login was checked and throttled as.
    pub(super) fn front_ready(
        &mut self,
        conn: u64,
        user: &str,
        peer: Option<IpAddr>,
        out: &mut Vec<Effect>,
    ) {
        match self.remote.logins.get_mut(&conn) {
            Some(l) if l.user == user && matches!(l.step, Step::Accepted { .. }) => {
                if peer != Some(l.peer) {
                    log::warn!("dropping conn {conn}: its socket is not connected to {}", l.peer);
                    self.forget(conn, out);
                    return out.push(Effect::DropConn { conn });
                }
                let Step::Accepted { uid } = l.step else { unreachable!() };
                let (peer, denied) = (l.peer, l.denied(conn));
                let untaken = self.conns(Step::Forwarding { uid }).len();
                if self.sessions.by_uid(uid).is_none() || untaken >= MAX_FORWARDS {
                    log::info!(
                        "a remote login from {peer} was denied before its hand-over: its session \
                         ended or left {untaken} others untaken"
                    );
                    self.remote.logins.remove(&conn);
                    out.push(denied);
                    return out.push(Effect::DropConn { conn });
                }
                self.set_step(conn, Step::Forwarding { uid });
                out.push(Effect::Forward { conn, uid });
            }
            _ => {
                log::warn!("dropping conn {conn}: its Ready matches no accepted login");
                self.forget(conn, out);
                out.push(Effect::DropConn { conn });
            }
        }
    }

    /// `world` is read fresh: a session the console does not show becomes a background one.
    pub(super) fn forwarded(
        &mut self,
        now: Instant,
        world: &World,
        conn: u64,
        ok: bool,
        out: &mut Vec<Effect>,
    ) {
        let Some(&Login { step: Step::Forwarding { uid }, .. }) = self.remote.logins.get(&conn)
        else {
            return;
        };
        let peer = self.remote.logins[&conn].peer;
        self.remote.logins.remove(&conn);
        if ok {
            return self.reached_remotely(now, world, uid, out);
        }
        log::warn!("the remote login from {peer} could not be handed to its session");
    }

    /// A link that opens after its session ended stays unmarked, so the next session's first
    /// login opens it again.
    pub(super) fn intake_open(&mut self, uid: u32, out: &mut Vec<Effect>) {
        if self.sessions.by_uid(uid).is_none() {
            return;
        }
        self.remote.linked.insert(uid);
        for conn in self.conns(Step::Linking { uid }) {
            self.link(conn, uid, out);
        }
    }

    /// A lost link with viewers reopens once and keeps its count; any other loss zeroes it and
    /// refuses the logins waiting on it.
    pub(super) fn intake_lost(&mut self, now: Instant, uid: u32, out: &mut Vec<Effect>) {
        let reported = self.remote.linked.remove(&uid);
        if self.remote.viewers.contains_key(&uid) && self.remote.reopening.insert(uid) {
            return out.push(Effect::OpenIntake { uid });
        }
        self.remote.reopening.remove(&uid);
        self.set_viewers(now, uid, 0, out);
        if !reported
            && let Some(e) = self.sessions.by_uid(uid)
            && e.background
            && !self.remote.disconnects.contains_key(&e.id)
        {
            let id = e.id.clone();
            log::warn!(
                "background session {id}'s hand-over server never reported; counting no client"
            );
            self.arm_disconnected(now, id, out);
        }
        for conn in self.conns(Step::Linking { uid }) {
            self.refuse(now, conn, "its session's hand-over link did not open", out);
        }
    }

    /// After `recover`: links the console sessions for whose uid `serving` holds, as their
    /// hand-over server runs and may have a client.
    pub fn link_served(&self, serving: impl Fn(u32) -> bool) -> Vec<Effect> {
        let served = self.sessions.iter().filter(|e| !e.background && serving(e.uid));
        served.map(|e| Effect::OpenIntake { uid: e.uid }).collect()
    }

    /// A link's count of its session's clients; the first ends a reopen. A count of none starts
    /// a background session's time when none runs, as for one found at recovery.
    pub(super) fn viewers_reported(
        &mut self,
        now: Instant,
        uid: u32,
        count: u32,
        out: &mut Vec<Effect>,
    ) {
        self.remote.reopening.remove(&uid);
        self.set_viewers(now, uid, count, out);
        let Some(e) = self.sessions.by_uid(uid) else {
            return;
        };
        if count == 0 && e.background && !self.remote.disconnects.contains_key(&e.id) {
            let id = e.id.clone();
            self.arm_disconnected(now, id, out);
        }
    }

    /// A background session whose last viewer leaves ends `end_disconnected_after` later.
    /// A count for a uid with no session is ignored.
    pub(super) fn set_viewers(
        &mut self,
        now: Instant,
        uid: u32,
        count: u32,
        out: &mut Vec<Effect>,
    ) {
        let Some(e) = self.sessions.by_uid(uid) else {
            return;
        };
        let before = match count {
            0 => self.remote.viewers.remove(&uid),
            _ => self.remote.viewers.insert(uid, count),
        };
        if count > 0 {
            let id = e.id.clone();
            self.remote.disconnects.remove(&id);
            return;
        }
        if before.is_some() && e.background {
            let id = e.id.clone();
            self.arm_disconnected(now, id, out);
        }
    }

    /// Called when the session starts, is reached remotely, loses its last viewer, or is first
    /// counted with none.
    pub(super) fn arm_disconnected(&mut self, now: Instant, id: String, out: &mut Vec<Effect>) {
        let unviewed = Unviewed { since: now, generation: None };
        self.remote.disconnects.insert(id.clone(), unviewed);
        self.arm_unviewed(now, &id, out);
    }

    /// The new generation stales any earlier timer. One already due is armed at once, so the end
    /// still reads the console's VT fresh.
    fn arm_unviewed(&mut self, now: Instant, id: &str, out: &mut Vec<Effect>) {
        let min = self.config.remote.end_disconnected_after_min;
        let Some(u) = self.remote.disconnects.get_mut(id) else {
            return;
        };
        u.generation = None;
        let Some(min) = min else {
            return;
        };
        let end = u.since + Duration::from_secs(u64::from(min) * 60);
        self.arm_after(id, end.saturating_duration_since(now), out);
    }

    fn arm_after(&mut self, id: &str, after: Duration, out: &mut Vec<Effect>) {
        let Some(u) = self.remote.disconnects.get_mut(id) else {
            return;
        };
        self.remote.generations += 1;
        let generation = self.remote.generations;
        u.generation = Some(generation);
        out.push(Effect::Arm { timer: Timer::Disconnected { id: id.into(), generation }, after });
    }

    /// `active_vt` is read fresh: a session the console shows is the console's even when the
    /// VT follower's report of it has not arrived.
    pub(super) fn disconnected(
        &mut self,
        id: &str,
        generation: u32,
        active_vt: u16,
        out: &mut Vec<Effect>,
    ) {
        if self.remote.disconnects.get(id).and_then(|u| u.generation) != Some(generation) {
            return;
        }
        if active_vt != 0 && self.sessions.by_id(id).is_some_and(|e| e.vt == active_vt) {
            self.remote.disconnects.remove(id);
            return self.console_on_vt(active_vt, out);
        }
        self.end_unviewed(id, out);
    }

    /// A login on its way to it holds it another `HANDOVER_DEADLINE`, by which the login has
    /// reached it or been refused.
    fn end_unviewed(&mut self, id: &str, out: &mut Vec<Effect>) {
        let Some(e) = self.sessions.by_id(id) else {
            self.remote.disconnects.remove(id);
            return;
        };
        if !e.background || self.remote.viewers.contains_key(&e.uid) {
            self.remote.disconnects.remove(id);
            return;
        }
        let (uid, user) = (e.uid, e.user.clone());
        if (self.remote.logins.values()).any(|l| l.step.uid() == Some(uid)) {
            return self.arm_after(id, HANDOVER_DEADLINE, out);
        }
        self.remote.disconnects.remove(id);
        log::info!("ending {user}'s background session {id}: no client is connected");
        out.push(Effect::TerminateSession(id.into()));
    }

    pub(super) fn remote_session_gone(&mut self, entry: &SessionEntry) {
        self.remote.viewers.remove(&entry.uid);
        self.remote.linked.remove(&entry.uid);
        self.remote.reopening.remove(&entry.uid);
        self.remote.disconnects.remove(&entry.id);
    }

    pub(super) fn update_inhibit(&mut self, out: &mut Vec<Effect>) {
        let want = if !self.remote.viewers.is_empty() {
            Inhibit::SleepAndIdle
        } else if self.sessions.iter().any(|e| e.background) {
            Inhibit::Idle
        } else {
            Inhibit::Nothing
        };
        if want != self.remote.inhibit {
            self.remote.inhibit = want;
            out.push(Effect::Inhibit(want));
        }
    }
}

fn held_back(held: u32) -> String {
    match held {
        0 => String::new(),
        n => format!(" ({n} more since the last such line)"),
    }
}

/// A name `useradd` accepts: at most 32 bytes of `[a-z_][a-z0-9_.-]*`.
fn valid_user_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= MAX_USER_NAME
        && bytes.next().is_some_and(|b| b.is_ascii_lowercase() || b == b'_')
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
}
