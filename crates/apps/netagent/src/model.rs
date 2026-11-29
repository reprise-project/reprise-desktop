//! Which requests get a box, and the queue of those that do.
//!
//! A request gets a box only when the user started the activation (USER_REQUESTED) and NetworkManager
//! lets the agent ask (ALLOW_INTERACTION), and this session is unlocked, active and its seat's
//! active session: a console in front of it. Every other request is answered at once, outside the
//! queue. One box is open at a time; the rest wait in order. The session's state is checked again
//! when a waiting request reaches the front, and an open box closes once that no longer holds: as
//! UserCanceled when the session locks, so no other agent asks under the lock, else as NoSecrets,
//! so the agent of the session now in front, or the next one, can ask.

use std::collections::VecDeque;
use std::fmt;

use reprise_network::rules;
use zeroize::Zeroizing;

use crate::need::Secret;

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
    /// `connection.id`, which titles the box.
    pub network: String,
    pub secret: Secret,
    /// The last key was refused (REQUEST_NEW).
    pub again: bool,
}

/// The reply a request gets.
pub enum Answer {
    Secret(Zeroizing<String>),
    /// Cancel or Esc in the box, or the deadline: NetworkManager stops asking.
    UserCanceled,
    /// NetworkManager withdrew the request, another took its place, or the agent is ending.
    AgentCanceled,
    /// NetworkManager asks the next agent.
    NoSecrets(Refusal),
}

impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Answer::Secret(_) => "Secret(<redacted>)",
            Answer::UserCanceled => "UserCanceled",
            Answer::AgentCanceled => "AgentCanceled",
            Answer::NoSecrets(r) => return write!(f, "NoSecrets({r:?})"),
        })
    }
}

impl PartialEq for Answer {
    fn eq(&self, other: &Answer) -> bool {
        match (self, other) {
            (Answer::Secret(a), Answer::Secret(b)) => a == b,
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
    NotInFront,
    QueueFull,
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
            Refusal::NotInFront => "the session is not its seat's active session",
            Refusal::QueueFull => "too many requests waiting",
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

/// logind's state of this session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    pub locked: bool,
    pub active: bool,
    /// This session is its seat's `ActiveSession`. A seatless session (RDP) never is.
    pub in_front: bool,
}

impl Facts {
    /// Whether a box may open in this session.
    pub fn allow(&self) -> Result<(), Refusal> {
        if self.locked {
            Err(Refusal::Locked)
        } else if !self.active {
            Err(Refusal::Inactive)
        } else if !self.in_front {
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
    /// logind's latest state of the session; None until it has given one.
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
        if let Err(r) = self.allow() {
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

    /// logind's new state of the session; None when it can't be read.
    pub fn session(&mut self, facts: Option<Facts>) -> Replies {
        self.facts = facts;
        let mut out = Vec::new();
        if let Err(r) = self.allow()
            && let Some(a) = self.open.take()
        {
            let answer = match r {
                Refusal::Locked => Answer::UserCanceled,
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

    fn allow(&self) -> Result<(), Refusal> {
        self.facts.ok_or(Refusal::NoSession)?.allow()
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
            match self.allow() {
                Ok(()) => self.open = Some(a),
                Err(r) => out.push((a.id, Answer::NoSecrets(r))),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            network: format!("net{id}"),
            secret: Secret::Psk,
            again: false,
        }
    }

    const FRONT: Facts = Facts {
        locked: false,
        active: true,
        in_front: true,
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
        assert_eq!(front.allow(), Ok(()));
        let locked = Facts {
            locked: true,
            ..front
        };
        assert_eq!(locked.allow(), Err(Refusal::Locked));
        let inactive = Facts {
            active: false,
            in_front: false,
            ..front
        };
        assert_eq!(inactive.allow(), Err(Refusal::Inactive));
        let seatless = Facts {
            in_front: false,
            ..front
        };
        assert_eq!(seatless.allow(), Err(Refusal::NotInFront));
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
            r.answered(Answer::Secret(key.clone())),
            [(1, Answer::Secret(key))]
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
                (1, Answer::UserCanceled),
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
}
