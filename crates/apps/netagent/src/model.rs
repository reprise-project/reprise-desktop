//! Which requests get a box, the queue of those that do, and the connections this session's
//! network program said it is starting.
//!
//! A request gets a box only when the user started the activation (USER_REQUESTED) and NetworkManager
//! lets the agent ask (ALLOW_INTERACTION), and someone sees this session unlocked: the compositor
//! says so ([`View`]), or, from a compositor that publishes no view, logind says the session is
//! unlocked and active. A request for a connection this session [`Expected`] boxes here, a seatless
//! session's included; one nobody expected boxes only when this session is its seat's active
//! session, a console in front of it.
//! Every other request is answered at once, outside the queue. One box is open at a time; the rest
//! wait in order. The session's state is checked again when a waiting request reaches the front,
//! and an open box closes once that no longer holds: as [`Answer::Locked`] when the session locks,
//! so no other agent asks under the lock, else as NoSecrets, so the agent of the session now in front,
//! or the next one, can ask.
//!
//! An expectation starts with the network program's `Expect`, lives while NetworkManager's active
//! connection for it is activating, and ends when that leaves activating, or [`EXPECT_FOR`] after
//! the `Expect` if NetworkManager never shows it activating. `Expect` takes none while no box
//! could open here, and says so.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::time::{Duration, Instant};

use reprise_network::rules;
pub use reprisebus::view::View;
use zeroize::Zeroizing;

use crate::need::Asked;
use crate::remember::Row;

/// The most requests waiting behind the open box.
pub const QUEUE_MAX: usize = 8;

pub type Id = u64;

/// What NetworkManager names a request by: the connection's path and the setting asked.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub path: String,
    pub setting: String,
}

/// A request that gets a box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub id: Id,
    pub key: Key,
    /// `connection.uuid`.
    pub uuid: String,
    /// How the box names the profile (`agent::network_name`).
    pub network: String,
    /// The account the box logs on as, when it asks an 802.1X or LEAP password, or the key name
    /// (CKN) of a MACsec key; else empty.
    pub identity: String,
    pub asked: Asked,
    /// The last key was refused: REQUEST_NEW, or asked for again soon after its answer.
    pub again: bool,
    /// WPS push-button pairing runs beside the request (WPS_PBC_ACTIVE).
    pub wps: bool,
    /// The connection is wired (Ethernet, MACsec, PPPoE or DSL).
    pub wired: bool,
    /// This session expected the connection when the request came.
    pub expected: bool,
    /// When the request came.
    pub at: Instant,
    /// The Remember row as the box opens.
    pub remember: Row,
}

/// The reply a request gets.
pub enum Answer {
    /// One typed value per asked key, in its order, and the Remember row as the box closed.
    Secrets {
        values: Vec<Zeroizing<String>>,
        remember: bool,
    },
    /// Cancel or Esc in the box, or the deadline: NetworkManager stops asking.
    UserCanceled,
    /// The box closed under a lock: NetworkManager stops asking, as no agent may ask under it.
    Locked,
    /// NetworkManager withdrew the request, another took its place, or the agent is ending.
    AgentCanceled,
    /// NetworkManager asks the next agent.
    NoSecrets(Refusal),
}

impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Answer::Secrets { remember, .. } => {
                return write!(f, "Secrets(<redacted>, remember {remember})");
            }
            Answer::UserCanceled => "UserCanceled",
            Answer::Locked => "Locked",
            Answer::AgentCanceled => "AgentCanceled",
            Answer::NoSecrets(r) => return write!(f, "NoSecrets({r:?})"),
        })
    }
}

impl PartialEq for Answer {
    fn eq(&self, other: &Answer) -> bool {
        match (self, other) {
            (
                Answer::Secrets {
                    values: a,
                    remember: r,
                },
                Answer::Secrets {
                    values: b,
                    remember: s,
                },
            ) => a == b && r == s,
            (Answer::NoSecrets(a), Answer::NoSecrets(b)) => a == b,
            (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
        }
    }
}

/// Why a request gets no box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NothingAsked,
    NotUserRequested,
    NoInteraction,
    NoSession,
    Locked,
    Inactive,
    /// The compositor says nobody sees the session, as a remote desktop session with no client.
    Unseen,
    NotInFront,
    /// Another session's agent expects the connection.
    ExpectedElsewhere,
    QueueFull,
    /// More keys than one box asks for.
    TooManyKeys,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refusal::NothingAsked => "no secret this agent asks for",
            Refusal::NotUserRequested => "not started by a user",
            Refusal::NoInteraction => "interaction not allowed",
            Refusal::NoSession => "the session's state is unknown",
            Refusal::Locked => "the session is locked",
            Refusal::Inactive => "the session is not active",
            Refusal::Unseen => "nobody sees the session",
            Refusal::NotInFront => "the session is not its seat's active session",
            Refusal::ExpectedElsewhere => "another session started the connection",
            Refusal::QueueFull => "too many requests waiting",
            Refusal::TooManyKeys => "more keys than one box asks for",
        })
    }
}

/// Whether `flags` let a box open.
pub fn interactive(flags: u32) -> Result<(), Refusal> {
    if flags & rules::USER_REQUESTED == 0 {
        Err(Refusal::NotUserRequested)
    } else if flags & rules::ALLOW_INTERACTION == 0 {
        Err(Refusal::NoInteraction)
    } else {
        Ok(())
    }
}

/// logind's state of this session, and the compositor's view of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    pub locked: bool,
    pub active: bool,
    /// This session is its seat's `ActiveSession`. A seatless session never is.
    pub in_front: bool,
    /// None from a compositor that publishes no view; then `locked` and `active` stand for it.
    pub view: Option<View>,
}

impl Facts {
    /// Whether a box may open in this session for a request it `expected` or not.
    pub fn allow(&self, expected: bool) -> Result<(), Refusal> {
        let (locked, seen, unseen) = match self.view {
            Some(v) => (v.locked, v.viewed, Refusal::Unseen),
            None => (self.locked, self.active, Refusal::Inactive),
        };
        if locked {
            Err(Refusal::Locked)
        } else if !seen {
            Err(unseen)
        } else if !self.in_front && !expected {
            Err(Refusal::NotInFront)
        } else {
            Ok(())
        }
    }
}

/// The open box's request and those waiting behind it.
#[derive(Default)]
pub struct Requests {
    open: Option<Ask>,
    queue: VecDeque<Ask>,
    /// The session's latest state; None until it has been read.
    facts: Option<Facts>,
}

/// The replies a change sends, in order.
pub type Replies = Vec<(Id, Answer)>;

impl Requests {
    /// The request the box shows.
    pub fn open(&self) -> Option<&Ask> {
        self.open.as_ref()
    }

    /// Takes `ask`. A request for the same key ends the older one, open or waiting.
    pub fn get(&mut self, ask: Ask) -> Replies {
        let mut out = self.withdraw(&ask.key);
        if let Err(r) = self.allow(&ask) {
            out.push((ask.id, Answer::NoSecrets(r)));
        } else if self.open.is_some() && self.queue.len() >= QUEUE_MAX {
            out.push((ask.id, Answer::NoSecrets(Refusal::QueueFull)));
        } else {
            self.queue.push_back(ask);
            out.extend(self.advance());
        }
        out
    }

    /// NetworkManager's `CancelGetSecrets`.
    pub fn cancel(&mut self, key: &Key) -> Replies {
        let mut out = self.withdraw(key);
        out.extend(self.advance());
        out
    }

    /// The session's new state; None when it can't be read.
    pub fn session(&mut self, facts: Option<Facts>) -> Replies {
        self.facts = facts;
        let mut out = Vec::new();
        if let Some(Err(r)) = self.open.as_ref().map(|a| self.allow(a))
            && let Some(a) = self.open.take()
        {
            let answer = match r {
                Refusal::Locked => Answer::Locked,
                r => Answer::NoSecrets(r),
            };
            out.push((a.id, answer));
        }
        out.extend(self.advance());
        out
    }

    /// NetworkManager left the bus or restarted, or the agent is ending: every request ends.
    pub fn cancel_all(&mut self) -> Replies {
        let all = self.open.take().into_iter().chain(self.queue.drain(..));
        all.map(|a| (a.id, Answer::AgentCanceled)).collect()
    }

    /// The box's Connect or Cancel.
    pub fn answered(&mut self, answer: Answer) -> Replies {
        let mut out = match self.open.take() {
            Some(a) => vec![(a.id, answer)],
            None => Vec::new(),
        };
        out.extend(self.advance());
        out
    }

    /// Request `id` ran out of time; its handler has already answered.
    pub fn expired(&mut self, id: Id) -> Replies {
        if self.open.as_ref().is_some_and(|a| a.id == id) {
            self.open = None;
        }
        self.queue.retain(|a| a.id != id);
        self.advance()
    }

    fn allow(&self, ask: &Ask) -> Result<(), Refusal> {
        self.facts.ok_or(Refusal::NoSession)?.allow(ask.expected)
    }

    fn withdraw(&mut self, key: &Key) -> Replies {
        let mut gone: Vec<Id> = self
            .open
            .take_if(|a| a.key == *key)
            .map(|a| a.id)
            .into_iter()
            .collect();
        self.queue.retain(|a| {
            let same = a.key == *key;
            if same {
                gone.push(a.id);
            }
            !same
        });
        gone.into_iter()
            .map(|id| (id, Answer::AgentCanceled))
            .collect()
    }

    /// Opens the first waiting request the session's state allows, handing on those before it.
    fn advance(&mut self) -> Replies {
        let mut out = Vec::new();
        while self.open.is_none()
            && let Some(a) = self.queue.pop_front()
        {
            match self.allow(&a) {
                Ok(()) => self.open = Some(a),
                Err(r) => out.push((a.id, Answer::NoSecrets(r))),
            }
        }
        out
    }
}

/// How long an expectation waits for NetworkManager to show its connection activating, counted
/// from the `Expect`; once seen activating, from each read and request for it.
pub const EXPECT_FOR: Duration = Duration::from_secs(120);
/// How soon after its request an expected box must open to take the focus. A box that opens at
/// once does so within milliseconds; one that waited behind another box waited for a person to
/// read and answer it, which takes longer, and its focus would land mid-typing.
pub const TAG_WITHIN: Duration = Duration::from_secs(5);
/// The most connections expected at once; past it the stalest is forgotten.
pub const EXPECTED_MAX: usize = 32;
/// The longest uuid an `Expect` takes: NetworkManager's are 36 bytes.
pub const UUID_MAX: usize = 64;
/// How long values typed in the network program wait for the save of their profile: its update
/// may first wait on the admin password box.
pub const TYPED_FOR: Duration = Duration::from_secs(150);
/// The most values a profile's `Typed` calls name at once; past it the oldest are forgotten.
pub const TYPED_KEYS_MAX: usize = 64;

#[derive(Clone, Copy, Debug)]
struct Expectation {
    until: Instant,
    /// NetworkManager has shown the connection activating since the `Expect`.
    activating: bool,
}

/// The connections this session's network program is starting, by uuid, and the session's latest
/// state.
#[derive(Debug, Default)]
pub struct Expected {
    set: HashMap<String, Expectation>,
    /// The digests of values typed in the network program for a profile's saves
    /// ([`reprisebus::netagent::typed_digest`]), by uuid, until [`TYPED_FOR`] after the last.
    typed: HashMap<String, (Instant, Vec<String>)>,
    /// The profiles seen shared with another user ([`Expected::shared`]).
    shared: HashSet<String>,
    /// The profiles NetworkManager hid from this user, by its unique bus name and the profile's
    /// path ([`Expected::hidden`]).
    hidden: HashSet<(String, String)>,
    /// The marks kept on disk aren't read yet, or couldn't be: every profile counts as shared
    /// ([`Expected::counts_shared`]).
    pub marks_unknown: bool,
    pub facts: Option<Facts>,
    /// The last read of NetworkManager's active connections failed, so an activation may have
    /// ended unseen.
    unconfirmed: bool,
}

impl Expected {
    /// Whether a box for an expected request may open in this session now.
    pub fn may_box(&self) -> bool {
        self.facts.is_some_and(|f| f.allow(true).is_ok())
    }

    /// Whether the keyring's prompt may show for a request for `uuid` at `now`: the session expects
    /// it, or is in front, and someone sees it unlocked, by the box's rule ([`Facts::allow`]).
    pub fn may_prompt(&self, uuid: &str, now: Instant) -> bool {
        self.facts
            .is_some_and(|f| f.allow(self.expects(uuid, now)).is_ok())
    }

    /// Whether `ask`'s box takes the focus as it opens at `now`: its connection is still
    /// expected, the last read of NetworkManager's active connections succeeded, and the request
    /// came within [`TAG_WITHIN`].
    pub fn tags(&self, ask: &Ask, now: Instant) -> bool {
        ask.expected
            && !self.unconfirmed
            && self.expects(&ask.uuid, now)
            && now.saturating_duration_since(ask.at) <= TAG_WITHIN
    }

    /// The network program is about to activate `uuid`.
    pub fn expect(&mut self, uuid: &str, now: Instant) {
        self.prune(now);
        if !self.set.contains_key(uuid) && self.set.len() >= EXPECTED_MAX {
            let stalest = self
                .set
                .iter()
                .min_by_key(|(_, e)| e.until)
                .map(|(u, _)| u.clone());
            stalest.map(|u| self.set.remove(&u));
        }
        let e = Expectation {
            until: now + EXPECT_FOR,
            activating: false,
        };
        self.set.insert(uuid.to_owned(), e);
    }

    /// The activation `uuid` was expected for didn't start.
    pub fn forget(&mut self, uuid: &str) {
        self.set.remove(uuid);
    }

    /// Whether `uuid` is expected.
    pub fn expects(&self, uuid: &str, now: Instant) -> bool {
        self.set.get(uuid).is_some_and(|e| now <= e.until)
    }

    /// A request for `uuid` came: whether it is expected. One seen activating starts its time
    /// again; one never seen keeps the time from its `Expect`.
    pub fn request(&mut self, uuid: &str, now: Instant) -> bool {
        self.prune(now);
        match self.set.get_mut(uuid) {
            Some(e) => {
                if e.activating {
                    e.until = e.until.max(now + EXPECT_FOR);
                }
                true
            }
            None => false,
        }
    }

    /// The uuids to read NetworkManager's active connections for.
    pub fn uuids(&self) -> Vec<String> {
        self.set.keys().cloned().collect()
    }

    /// NetworkManager's active connections, read at `now`: the uuids of those activating. An
    /// expectation seen activating before ends once its connection no longer is.
    pub fn read(&mut self, activating: &HashSet<String>, now: Instant) {
        self.unconfirmed = false;
        self.set.retain(|uuid, e| {
            if activating.contains(uuid) {
                e.activating = true;
                e.until = e.until.max(now + EXPECT_FOR);
                true
            } else {
                !e.activating && now <= e.until
            }
        });
    }

    /// A read of NetworkManager's active connections failed: no box takes the focus until one
    /// succeeds. The expectations stay for routing.
    pub fn read_failed(&mut self) {
        self.unconfirmed = true;
    }

    fn prune(&mut self, now: Instant) {
        self.set.retain(|_, e| now <= e.until);
        self.typed.retain(|_, (until, _)| now <= *until);
    }

    /// The network program typed the values of `digests` for profile `uuid` into the update it
    /// is about to send, at `now`. Past [`EXPECTED_MAX`] profiles the stalest is forgotten.
    pub fn typed(&mut self, uuid: &str, digests: Vec<String>, now: Instant) {
        self.prune(now);
        if !self.typed.contains_key(uuid) && self.typed.len() >= EXPECTED_MAX {
            let stalest = (self.typed.iter())
                .min_by_key(|(_, (until, _))| *until)
                .map(|(u, _)| u.clone());
            stalest.map(|u| self.typed.remove(&u));
        }
        let (until, all) = (self.typed)
            .entry(uuid.to_owned())
            .or_insert_with(|| (now, Vec::new()));
        *until = now + TYPED_FOR;
        all.retain(|d| !digests.contains(d));
        all.extend(digests);
        let over = all.len().saturating_sub(TYPED_KEYS_MAX);
        all.drain(..over);
    }

    /// Forgets `digests` for profile `uuid`: the update they were typed for failed.
    pub fn untyped(&mut self, uuid: &str, digests: &[String]) {
        if let Some((_, all)) = self.typed.get_mut(uuid) {
            all.retain(|d| !digests.contains(d));
            if all.is_empty() {
                self.typed.remove(uuid);
            }
        }
    }

    /// Those of `carried`, the digests of the values a save of profile `uuid` carries, that were
    /// typed for it, at `now`; each is taken, so it covers one save.
    pub fn take_typed(&mut self, uuid: &str, carried: &[String], now: Instant) -> Vec<String> {
        self.prune(now);
        let Some((_, all)) = self.typed.get_mut(uuid) else {
            return Vec::new();
        };
        let taken: Vec<String> = (carried.iter())
            .filter(|d| all.contains(d))
            .cloned()
            .collect();
        all.retain(|d| !taken.contains(d));
        if all.is_empty() {
            self.typed.remove(uuid);
        }
        taken
    }

    /// Whether profile `uuid` was seen shared with another user, marking it when it is now
    /// (`shared_now`). NetworkManager folds the secret it holds into an update that carries none,
    /// so a key another user gave stays in a profile a change made this user's alone.
    pub fn shared(&mut self, uuid: &str, shared_now: bool) -> bool {
        if shared_now && !uuid.is_empty() && !self.shared.contains(uuid) {
            self.shared.insert(uuid.to_owned());
        }
        self.shared.contains(uuid)
    }

    /// Whether profile `uuid` counts as shared: marked ([`Expected::shared`]), or any profile
    /// while the marks are unknown ([`Expected::marks_unknown`]).
    pub fn counts_shared(&self, uuid: &str) -> bool {
        self.marks_unknown || self.shared.contains(uuid)
    }

    /// Notes that NetworkManager, as its unique bus name `nm`, hid the profile at `path` from this
    /// user: another user may have connected with it, so it counts as shared once it is given to
    /// this user ([`Expected::was_hidden`]). A restarted NetworkManager numbers its paths anew.
    pub fn hidden(&mut self, nm: &str, path: &str) {
        self.hidden.insert((nm.to_owned(), path.to_owned()));
    }

    /// Whether NetworkManager `nm` hid the profile at `path` from this user ([`Expected::hidden`]).
    pub fn was_hidden(&self, nm: &str, path: &str) -> bool {
        self.hidden.contains(&(nm.to_owned(), path.to_owned()))
    }

    /// Forgets the profile at `path` of NetworkManager `nm`, which removed it.
    pub fn removed(&mut self, nm: &str, path: &str) {
        self.hidden.remove(&(nm.to_owned(), path.to_owned()));
    }

    /// The profiles marked shared.
    pub fn shared_marks(&self) -> Vec<String> {
        self.shared.iter().cloned().collect()
    }

    /// Drops the marks of the profiles NetworkManager no longer has.
    pub fn unshare(&mut self, gone: &[String]) {
        self.shared.retain(|u| !gone.contains(u));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::need::Secret;

    fn key(path: &str) -> Key {
        Key {
            path: path.into(),
            setting: "802-11-wireless-security".into(),
        }
    }

    fn ask(id: Id, path: &str) -> Ask {
        Ask {
            id,
            key: key(path),
            uuid: format!("u-{id}"),
            network: format!("net{id}"),
            identity: String::new(),
            asked: Asked::One(Secret::Psk),
            again: false,
            wps: false,
            wired: false,
            expected: false,
            at: Instant::now(),
            remember: Row::default(),
        }
    }

    fn expected(id: Id, path: &str) -> Ask {
        Ask {
            expected: true,
            ..ask(id, path)
        }
    }

    const FRONT: Facts = Facts {
        locked: false,
        active: true,
        in_front: true,
        view: None,
    };

    const SEEN: View = View {
        viewed: true,
        locked: false,
    };
    /// A remote desktop session on a VT of its own with a client: logind has it locked, inactive
    /// and behind the seat's console.
    const BACKGROUND: Facts = Facts {
        locked: true,
        active: false,
        in_front: false,
        view: Some(SEEN),
    };

    /// No requests, in a session in front of its seat.
    fn requests() -> Requests {
        let mut r = Requests::default();
        assert!(r.session(Some(FRONT)).is_empty());
        r
    }

    fn ids(r: &Requests) -> (Option<Id>, Vec<Id>) {
        (
            r.open().map(|a| a.id),
            r.queue.iter().map(|a| a.id).collect(),
        )
    }

    #[test]
    fn a_typed_value_covers_one_save_carrying_it_within_its_time() {
        let mut e = Expected::default();
        let t0 = Instant::now();
        let (x, y) = (vec!["x".repeat(64)], vec!["y".repeat(64)]);
        let none = Vec::<String>::new();
        e.typed("u-1", x.clone(), t0);
        assert_eq!(e.take_typed("u-2", &x, t0), none);
        assert_eq!(e.take_typed("u-1", &y, t0), none, "another value");
        assert_eq!(
            e.take_typed("u-1", &x, t0),
            x,
            "a save of another value left it"
        );
        assert_eq!(e.take_typed("u-1", &x, t0), none, "one save takes it");
        e.typed("u-1", x.clone(), t0);
        let late = t0 + TYPED_FOR + Duration::from_secs(1);
        assert_eq!(e.take_typed("u-1", &x, late), none);
    }

    #[test]
    fn a_failed_updates_values_are_withdrawn() {
        let mut e = Expected::default();
        let t0 = Instant::now();
        let (x, y) = ("x".repeat(64), "y".repeat(64));
        let both = vec![x.clone(), y.clone()];
        e.typed("u-1", both.clone(), t0);
        e.untyped("u-1", &both[..1]);
        assert_eq!(
            e.take_typed("u-1", &both, t0),
            [y],
            "only the withdrawn value is gone"
        );
    }

    #[test]
    fn a_profiles_typed_values_are_kept_once_each_up_to_the_cap() {
        let mut e = Expected::default();
        let t0 = Instant::now();
        let d = |i: usize| format!("{i:064x}");
        for _ in 0..3 {
            e.typed("u-1", vec![d(0)], t0);
        }
        e.typed("u-1", (1..=TYPED_KEYS_MAX).map(d).collect(), t0);
        let all: Vec<String> = (0..=TYPED_KEYS_MAX).map(d).collect();
        let taken = e.take_typed("u-1", &all, t0);
        assert_eq!(taken.len(), TYPED_KEYS_MAX);
        assert!(!taken.contains(&d(0)), "the oldest went past the cap");
    }

    #[test]
    fn a_profile_seen_shared_stays_marked_once_it_reads_as_this_users() {
        let mut e = Expected::default();
        assert!(!e.shared("u-1", false));
        assert!(e.shared("u-1", true));
        assert!(e.shared("u-1", false));
        assert!(!e.shared("u-2", false));
    }

    #[test]
    fn a_box_needs_a_user_started_activation_that_may_ask() {
        let both = rules::USER_REQUESTED | rules::ALLOW_INTERACTION;
        assert_eq!(interactive(both), Ok(()));
        assert_eq!(
            interactive(rules::ALLOW_INTERACTION),
            Err(Refusal::NotUserRequested),
            "autoconnect"
        );
        assert_eq!(
            interactive(rules::USER_REQUESTED),
            Err(Refusal::NoInteraction)
        );
        assert_eq!(interactive(0), Err(Refusal::NotUserRequested));
    }

    #[test]
    fn a_box_needs_an_unlocked_active_session_in_front_of_its_seat() {
        let front = FRONT;
        assert_eq!(front.allow(false), Ok(()));
        let locked = Facts {
            locked: true,
            ..front
        };
        assert_eq!(locked.allow(false), Err(Refusal::Locked));
        assert_eq!(locked.allow(true), Err(Refusal::Locked));
        let inactive = Facts {
            active: false,
            in_front: false,
            ..front
        };
        assert_eq!(inactive.allow(false), Err(Refusal::Inactive));
        assert_eq!(inactive.allow(true), Err(Refusal::Inactive));
        let seatless = Facts {
            in_front: false,
            ..front
        };
        assert_eq!(seatless.allow(false), Err(Refusal::NotInFront));
        assert_eq!(
            seatless.allow(true),
            Ok(()),
            "a connection the session started"
        );
    }

    #[test]
    fn the_compositors_view_stands_for_loginds_lock_and_activity() {
        let view = |viewed, locked| Some(View { viewed, locked });
        let (ok, locked, unseen) = (Ok(()), Err(Refusal::Locked), Err(Refusal::Unseen));
        for (logind_locked, active) in [(false, true), (true, true), (true, false), (false, false)]
        {
            for (seen, want) in [
                (view(true, false), ok),
                (view(true, true), locked),
                (view(false, true), locked),
                (view(false, false), unseen),
            ] {
                let facts = Facts {
                    locked: logind_locked,
                    active,
                    in_front: true,
                    view: seen,
                };
                assert_eq!(facts.allow(true), want, "{facts:?}");
                assert_eq!(facts.allow(false), want, "{facts:?}");
            }
        }
    }

    #[test]
    fn a_seen_remote_session_boxes_what_it_expected_and_the_seats_front_keeps_the_rest() {
        assert_eq!(BACKGROUND.allow(true), Ok(()));
        assert_eq!(BACKGROUND.allow(false), Err(Refusal::NotInFront));
        let lock_mode = Facts {
            locked: true,
            active: true,
            in_front: true,
            view: Some(SEEN),
        };
        assert_eq!(lock_mode.allow(true), Ok(()), "the remote side unlocked");
        assert_eq!(lock_mode.allow(false), Ok(()));
        let disconnected = Facts {
            view: Some(View {
                viewed: false,
                locked: true,
            }),
            ..BACKGROUND
        };
        assert_eq!(disconnected.allow(true), Err(Refusal::Locked));
    }

    #[test]
    fn without_a_view_logind_decides() {
        let lock_mode = Facts {
            locked: true,
            ..FRONT
        };
        assert_eq!(lock_mode.allow(true), Err(Refusal::Locked));
        let background = Facts {
            view: None,
            ..BACKGROUND
        };
        assert_eq!(background.allow(true), Err(Refusal::Locked));
        let behind = Facts {
            active: false,
            ..FRONT
        };
        assert_eq!(behind.allow(true), Err(Refusal::Inactive));
    }

    #[test]
    fn a_remote_box_closes_as_the_remote_side_locks_or_its_client_leaves() {
        let mut r = Requests::default();
        r.session(Some(BACKGROUND));
        r.get(expected(1, "/a"));
        assert_eq!(ids(&r), (Some(1), vec![]), "the box is up");
        let locked = Facts {
            view: Some(View {
                viewed: true,
                locked: true,
            }),
            ..BACKGROUND
        };
        assert_eq!(r.session(Some(locked)), [(1, Answer::Locked)]);

        r.session(Some(BACKGROUND));
        r.get(expected(2, "/b"));
        let gone = Facts {
            view: Some(View {
                viewed: false,
                locked: false,
            }),
            ..BACKGROUND
        };
        assert_eq!(
            r.session(Some(gone)),
            [(2, Answer::NoSecrets(Refusal::Unseen))]
        );
        assert_eq!(
            r.get(expected(3, "/c")),
            [(3, Answer::NoSecrets(Refusal::Unseen))]
        );
    }

    #[test]
    fn requests_queue_behind_the_open_box_in_order() {
        let mut r = requests();
        assert!(r.get(ask(1, "/a")).is_empty());
        assert!(r.get(ask(2, "/b")).is_empty());
        assert!(r.get(ask(3, "/c")).is_empty());
        assert_eq!(ids(&r), (Some(1), vec![2, 3]));
        let key = Zeroizing::new("hunter22".to_owned());
        assert_eq!(
            r.answered(Answer::Secrets {
                values: vec![key.clone()],
                remember: true
            }),
            [(
                1,
                Answer::Secrets {
                    values: vec![key],
                    remember: true
                }
            )]
        );
        assert_eq!(ids(&r), (Some(2), vec![3]));
        assert_eq!(
            r.answered(Answer::UserCanceled),
            [(2, Answer::UserCanceled)]
        );
        assert_eq!(ids(&r), (Some(3), vec![]));
    }

    #[test]
    fn a_cancel_ends_the_open_box_or_a_waiting_request() {
        let mut r = requests();
        r.get(ask(1, "/a"));
        r.get(ask(2, "/b"));
        r.get(ask(3, "/c"));
        assert_eq!(r.cancel(&key("/b")), [(2, Answer::AgentCanceled)]);
        assert_eq!(ids(&r), (Some(1), vec![3]));
        assert_eq!(r.cancel(&key("/a")), [(1, Answer::AgentCanceled)]);
        assert_eq!(ids(&r), (Some(3), vec![]));
        assert!(
            r.cancel(&key("/zzz")).is_empty(),
            "an unknown key is no error"
        );
    }

    #[test]
    fn a_request_for_the_same_key_replaces_the_older_one() {
        let mut r = requests();
        r.get(ask(1, "/a"));
        r.get(ask(2, "/b"));
        assert_eq!(r.get(ask(3, "/a")), [(1, Answer::AgentCanceled)]);
        assert_eq!(ids(&r), (Some(2), vec![3]), "the new one waits its turn");
        assert_eq!(r.get(ask(4, "/a")), [(3, Answer::AgentCanceled)]);
        assert_eq!(ids(&r), (Some(2), vec![4]));
    }

    #[test]
    fn nm_leaving_ends_every_request() {
        let mut r = requests();
        r.get(ask(1, "/a"));
        r.get(ask(2, "/b"));
        assert_eq!(
            r.cancel_all(),
            [(1, Answer::AgentCanceled), (2, Answer::AgentCanceled)]
        );
        assert_eq!(ids(&r), (None, vec![]));
    }

    #[test]
    fn an_expired_request_leaves_without_a_second_reply() {
        let mut r = requests();
        r.get(ask(1, "/a"));
        r.get(ask(2, "/b"));
        r.get(ask(3, "/c"));
        r.expired(2);
        assert_eq!(ids(&r), (Some(1), vec![3]));
        r.expired(1);
        assert_eq!(ids(&r), (Some(3), vec![]));
        r.expired(9);
        assert_eq!(ids(&r), (Some(3), vec![]));
    }

    #[test]
    fn past_the_cap_a_request_is_handed_on() {
        let mut r = requests();
        r.get(ask(0, "/open"));
        for i in 1..=QUEUE_MAX as Id {
            assert!(r.get(ask(i, &format!("/{i}"))).is_empty());
        }
        assert_eq!(r.queue.len(), QUEUE_MAX);
        assert_eq!(
            r.get(ask(99, "/late")),
            [(99, Answer::NoSecrets(Refusal::QueueFull))]
        );
        assert_eq!(r.queue.len(), QUEUE_MAX);
    }

    #[test]
    fn nothing_boxes_before_logind_gives_the_sessions_state() {
        let mut r = Requests::default();
        assert_eq!(
            r.get(ask(1, "/a")),
            [(1, Answer::NoSecrets(Refusal::NoSession))]
        );
        assert_eq!(ids(&r), (None, vec![]));
    }

    #[test]
    fn a_request_while_the_session_is_locked_is_handed_on_at_once() {
        let mut r = requests();
        r.session(Some(Facts {
            locked: true,
            ..FRONT
        }));
        assert_eq!(
            r.get(ask(1, "/a")),
            [(1, Answer::NoSecrets(Refusal::Locked))]
        );
        assert_eq!(ids(&r), (None, vec![]));
    }

    #[test]
    fn a_lock_cancels_the_open_box_and_hands_on_the_waiting_ones() {
        let mut r = requests();
        r.get(ask(1, "/a"));
        r.get(ask(2, "/b"));
        r.get(ask(3, "/c"));
        let locked = Facts {
            locked: true,
            ..FRONT
        };
        assert_eq!(
            r.session(Some(locked)),
            [
                (1, Answer::Locked),
                (2, Answer::NoSecrets(Refusal::Locked)),
                (3, Answer::NoSecrets(Refusal::Locked)),
            ]
        );
        assert_eq!(ids(&r), (None, vec![]));
        assert!(r.session(Some(FRONT)).is_empty());
        assert!(r.get(ask(4, "/d")).is_empty());
        assert_eq!(ids(&r), (Some(4), vec![]), "unlocked, a box opens again");
    }

    #[test]
    fn leaving_the_front_unlocked_hands_the_open_box_on() {
        let mut r = requests();
        r.get(ask(1, "/a"));
        let behind = Facts {
            in_front: false,
            ..FRONT
        };
        assert_eq!(
            r.session(Some(behind)),
            [(1, Answer::NoSecrets(Refusal::NotInFront))]
        );
        assert!(
            r.session(Some(behind)).is_empty(),
            "an unchanged state ends nothing more"
        );
        r.session(Some(FRONT));
        r.get(ask(2, "/b"));
        let away = Facts {
            active: false,
            in_front: false,
            ..FRONT
        };
        assert_eq!(
            r.session(Some(away)),
            [(2, Answer::NoSecrets(Refusal::Inactive))]
        );
    }

    #[test]
    fn a_failed_read_closes_the_open_box_and_hands_on_new_requests() {
        let mut r = requests();
        r.get(ask(1, "/a"));
        assert_eq!(
            r.session(None),
            [(1, Answer::NoSecrets(Refusal::NoSession))]
        );
        assert_eq!(
            r.get(ask(2, "/b")),
            [(2, Answer::NoSecrets(Refusal::NoSession))]
        );
        r.session(Some(FRONT));
        assert!(r.get(ask(3, "/c")).is_empty(), "a good read boxes again");
    }

    #[test]
    fn a_change_that_still_allows_keeps_the_box() {
        let mut r = requests();
        r.get(ask(1, "/a"));
        r.get(ask(2, "/b"));
        assert!(r.session(Some(FRONT)).is_empty());
        assert_eq!(ids(&r), (Some(1), vec![2]));
    }

    #[test]
    fn a_seatless_session_boxes_only_what_it_expected() {
        let mut r = Requests::default();
        let seatless = Facts {
            in_front: false,
            ..FRONT
        };
        r.session(Some(seatless));
        assert_eq!(
            r.get(ask(1, "/a")),
            [(1, Answer::NoSecrets(Refusal::NotInFront))]
        );
        assert!(r.get(expected(2, "/b")).is_empty());
        assert_eq!(ids(&r), (Some(2), vec![]));
        assert!(
            r.session(Some(seatless)).is_empty(),
            "an expected box stays up behind no seat"
        );
        let locked = Facts {
            locked: true,
            ..seatless
        };
        assert_eq!(r.session(Some(locked)), [(2, Answer::Locked)]);
    }

    #[test]
    fn leaving_the_front_keeps_an_expected_box_and_hands_on_the_rest() {
        let mut r = requests();
        r.get(expected(1, "/a"));
        r.get(ask(2, "/b"));
        let behind = Facts {
            in_front: false,
            ..FRONT
        };
        assert!(r.session(Some(behind)).is_empty());
        assert_eq!(
            r.answered(Answer::UserCanceled),
            [
                (1, Answer::UserCanceled),
                (2, Answer::NoSecrets(Refusal::NotInFront))
            ]
        );
    }

    fn at(base: Instant, secs: u64) -> Instant {
        base + Duration::from_secs(secs)
    }

    #[test]
    fn an_expectation_unseen_by_networkmanager_lasts_its_time_from_the_expect() {
        let t = Instant::now();
        let mut e = Expected::default();
        assert!(!e.expects("u", t));
        e.expect("u", t);
        assert!(e.expects("u", at(t, 119)));
        assert!(
            e.request("u", at(t, 100)),
            "a request in its time is expected"
        );
        assert!(!e.expects("u", at(t, 121)), "and does not renew it");
        assert!(!e.request("u", at(t, 121)), "gone once its time passed");
        assert!(e.uuids().is_empty());
        assert!(!e.request("other", t), "a request expects nothing itself");
    }

    #[test]
    fn a_request_renews_an_expectation_seen_activating() {
        let t = Instant::now();
        let mut e = Expected::default();
        e.expect("u", t);
        e.read(&HashSet::from(["u".to_owned()]), at(t, 1));
        assert!(e.request("u", at(t, 100)));
        assert!(e.expects("u", at(t, 219)), "120 s from the request");
    }

    #[test]
    fn a_box_takes_the_focus_only_when_it_opens_soon_after_an_expected_request() {
        let t = Instant::now();
        let mut e = Expected::default();
        e.expect("u-1", t);
        let ask = Ask {
            at: t,
            ..expected(1, "/a")
        };
        assert!(e.tags(&ask, at(t, 5)));
        assert!(!e.tags(&ask, at(t, 6)), "it waited behind another box");
        let untagged = Ask {
            expected: false,
            ..ask.clone()
        };
        assert!(!e.tags(&untagged, t), "nobody expected the request");
        e.read(&HashSet::from(["u-1".to_owned()]), t);
        e.read(&HashSet::new(), at(t, 1));
        assert!(
            !e.tags(&ask, at(t, 1)),
            "its connection is no longer expected"
        );
    }

    #[test]
    fn after_a_failed_read_no_box_takes_the_focus_until_a_read_succeeds() {
        let t = Instant::now();
        let mut e = Expected::default();
        e.expect("u-1", t);
        e.read(&HashSet::from(["u-1".to_owned()]), t);
        let ask = Ask {
            at: t,
            ..expected(1, "/a")
        };
        e.read_failed();
        assert!(e.expects("u-1", t), "still routed here");
        assert!(!e.tags(&ask, t), "its activation may have ended unseen");
        e.read(&HashSet::from(["u-1".to_owned()]), t);
        assert!(e.tags(&ask, t));
    }

    #[test]
    fn an_expected_box_may_open_only_in_an_unlocked_active_session() {
        let mut e = Expected::default();
        assert!(!e.may_box(), "before logind gives the state");
        e.facts = Some(Facts {
            in_front: false,
            ..FRONT
        });
        assert!(e.may_box(), "a session behind no seat");
        e.facts = Some(BACKGROUND);
        assert!(e.may_box(), "a remote session its client sees");
        for facts in [
            Facts {
                view: Some(View {
                    viewed: false,
                    locked: false,
                }),
                ..BACKGROUND
            },
            Facts {
                active: false,
                ..FRONT
            },
            Facts {
                locked: true,
                ..FRONT
            },
        ] {
            e.facts = Some(facts);
            assert!(!e.may_box(), "{facts:?}");
        }
    }

    #[test]
    fn the_keyring_prompt_follows_the_box_rule() {
        let t = Instant::now();
        let mut e = Expected::default();
        assert!(!e.may_prompt("u", t), "no facts yet");
        e.facts = Some(Facts {
            in_front: false,
            ..FRONT
        });
        assert!(!e.may_prompt("u", t), "behind, not expected");
        e.expect("u", t);
        assert!(e.may_prompt("u", t), "behind, expected");
        e.facts = Some(FRONT);
        assert!(e.may_prompt("v", t), "in front");
        e.facts = Some(Facts {
            locked: true,
            ..FRONT
        });
        assert!(!e.may_prompt("u", t), "locked");
    }

    #[test]
    fn a_remote_desktop_session_its_client_sees_unlocked_may_show_the_keyrings_prompt() {
        let t = Instant::now();
        let mut e = Expected {
            facts: Some(BACKGROUND),
            ..Default::default()
        };
        assert!(!e.may_prompt("u", t), "behind, not expected");
        e.expect("u", t);
        assert!(
            e.may_prompt("u", t),
            "logind's lock and activity are left aside"
        );
        e.facts = Some(Facts {
            view: Some(View {
                viewed: true,
                locked: true,
            }),
            ..BACKGROUND
        });
        assert!(!e.may_prompt("u", t), "the remote side locked");
        e.facts = Some(Facts {
            view: Some(View {
                viewed: false,
                locked: false,
            }),
            ..BACKGROUND
        });
        assert!(!e.may_prompt("u", t), "nobody sees it");
    }

    #[test]
    fn an_expectation_lives_while_its_connection_activates_and_ends_after() {
        let t = Instant::now();
        let mut e = Expected::default();
        e.expect("u", t);
        let activating = HashSet::from(["u".to_owned()]);
        e.read(&HashSet::new(), at(t, 1));
        assert!(e.expects("u", at(t, 1)), "not yet shown activating");
        e.read(&activating, at(t, 100));
        assert!(e.expects("u", at(t, 210)), "activating renews its time");
        e.read(&HashSet::new(), at(t, 101));
        assert!(
            !e.expects("u", at(t, 101)),
            "activated: a reauth after it is no longer expected"
        );
    }

    #[test]
    fn a_new_expect_waits_for_its_own_activation() {
        let t = Instant::now();
        let mut e = Expected::default();
        e.expect("u", t);
        e.read(&HashSet::from(["u".to_owned()]), t);
        e.expect("u", at(t, 5));
        e.read(&HashSet::new(), at(t, 6));
        assert!(
            e.expects("u", at(t, 6)),
            "the old activation's end is not the new one's"
        );
    }

    #[test]
    fn past_the_cap_the_stalest_expectation_is_forgotten() {
        let t = Instant::now();
        let mut e = Expected::default();
        for i in 0..EXPECTED_MAX as u64 {
            e.expect(&format!("u{i}"), at(t, i));
        }
        e.expect("late", at(t, 50));
        assert_eq!(e.uuids().len(), EXPECTED_MAX);
        assert!(!e.expects("u0", at(t, 50)));
        assert!(e.expects("u1", at(t, 50)) && e.expects("late", at(t, 50)));
    }
}
