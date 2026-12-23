//! The shares a person allowed without Remember, kept in memory so the program can go on with the
//! one it was just allowed (a preview's session followed by the picture's own) without a second
//! question. The restore token names one by a random id, which only the bus connection and app id
//! it was given to may use, for the same source and cursor mode, while a session under it is live
//! or within [`LINGER`] after the program closed the last one. The person's Stop, a source that
//! goes away and a lock end it at once.

use crate::Listed;
use crate::wayland::Target;
use reprisebus::mutex::lock;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Shorter than the compositor shows a share that ended with its Stop (`privacy::HOLD`), so the
/// person can stop a share for as long as the program can go on with it, and than it holds a gone
/// output's global name (`GLOBAL_HELD` in src/backend/outputs.rs), so [`Picture::output`] never
/// names another monitor.
const LINGER: Duration = Duration::from_secs(3);
/// The most sessions of one share at once, starting ones counted; the next asks. A browser has two.
const MOST_LIVE: usize = 4;

/// Whom a share was allowed for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asker {
    app: String,
    /// The program's unique bus name, which the bus never gives out again.
    sender: String,
}

impl Asker {
    /// The app `app_id` as the maker of `session`; None when the handle names no connection.
    pub fn of(app_id: &str, session: &str) -> Option<Asker> {
        Some(Asker {
            app: app_id.to_string(),
            sender: crate::trusted::session_sender(session)?,
        })
    }
}

/// What a share shows, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub target: Target,
    /// The output's registry name (`OutputInfo::global`): another monitor on the same connector is
    /// another source while [`LINGER`] runs. None for a window, whose identifier is never used again.
    pub output: Option<u32>,
    pub cursor_mode: u32,
}

impl Picture {
    pub fn is_listed(&self, (outputs, toplevels): &Listed) -> bool {
        match &self.target {
            Target::Output(n) => {
                (outputs.iter()).any(|o| &o.name == n && Some(o.global) == self.output)
            }
            Target::Toplevel(i) => toplevels.iter().any(|w| &w.identifier == i),
        }
    }
}

struct Allowed {
    to: Asker,
    picture: Picture,
    live: usize,
    /// The restores claimed and neither live nor given up yet.
    pending: usize,
    /// When it lapses with no session live.
    until: Instant,
}

impl Allowed {
    fn lapsed(&self, now: Instant) -> bool {
        self.live == 0 && now >= self.until
    }
}

#[derive(Clone, Default)]
pub struct Shares(Arc<Mutex<HashMap<String, Allowed>>>);

impl Shares {
    /// A share of `picture` that `to` was just allowed, its first session live; None without
    /// random bytes for its id.
    pub fn allow(&self, to: Asker, picture: Picture) -> Option<Held> {
        let id = random_id()?;
        let now = Instant::now();
        let mut map = lock(&self.0);
        map.retain(|_, a| a.pending > 0 || !a.lapsed(now));
        let allowed = Allowed {
            to,
            picture: picture.clone(),
            live: 1,
            pending: 0,
            until: now,
        };
        map.insert(id.clone(), allowed);
        Some(Held {
            shares: self.clone(),
            id,
            picture,
            live: true,
        })
    }

    /// The share `id` for a restore by `by` with `cursor_mode`, until it is dropped or
    /// [`Held::begin`]s; None when `by` may not go on with it.
    pub fn claim(&self, id: &str, by: &Asker, cursor_mode: u32) -> Option<Held> {
        self.claim_at(id, by, cursor_mode, Instant::now())
    }

    fn claim_at(&self, id: &str, by: &Asker, cursor_mode: u32, now: Instant) -> Option<Held> {
        let mut map = lock(&self.0);
        let a = (map.get_mut(id))
            .filter(|a| a.to == *by && a.picture.cursor_mode == cursor_mode && !a.lapsed(now))
            .filter(|a| a.live + a.pending < MOST_LIVE)?;
        a.pending += 1;
        Some(Held {
            shares: self.clone(),
            id: id.to_string(),
            picture: a.picture.clone(),
            live: false,
        })
    }

    pub fn end(&self, id: &str) {
        lock(&self.0).remove(id);
    }

    /// End every share allowed for `app`; their ids.
    pub fn end_app(&self, app: &str) -> Vec<String> {
        let mut map = lock(&self.0);
        map.extract_if(|_, a| a.to.app == app)
            .map(|(id, _)| id)
            .collect()
    }

    pub fn end_all(&self) {
        lock(&self.0).clear();
    }
}

/// One session's or one restore's hold on an allowed share.
pub struct Held {
    shares: Shares,
    id: String,
    picture: Picture,
    live: bool,
}

impl Held {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn picture(&self) -> &Picture {
        &self.picture
    }

    /// The restore's session is live, showing `output` (as [`Picture::output`]). False when the
    /// share ended since the claim or shows another output: the session must not start.
    pub fn begin(&mut self, output: Option<u32>) -> bool {
        let mut map = lock(&self.shares.0);
        let Some(a) = map
            .get_mut(&self.id)
            .filter(|_| output == self.picture.output)
        else {
            return false;
        };
        a.pending -= 1;
        a.live += 1;
        self.live = true;
        true
    }

    /// End the share for every session under it.
    pub fn end(&self) {
        self.shares.end(&self.id);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut map = lock(&self.shares.0);
        let Some(a) = map.get_mut(&self.id) else {
            return;
        };
        // Only a session that was live, and so shown to the person, starts the linger over: a
        // restore given up does not.
        if self.live {
            a.live -= 1;
            a.until = Instant::now() + LINGER;
        } else {
            a.pending -= 1;
        }
    }
}

pub(crate) fn random_id() -> Option<String> {
    let mut id = [0u8; 16];
    // SAFETY: writes at most `id.len()` bytes into `id`, which outlives the call.
    let n = unsafe { libc::getrandom(id.as_mut_ptr().cast(), id.len(), 0) };
    if n != id.len() as isize {
        log::warn!("getrandom: {}", std::io::Error::last_os_error());
        return None;
    }
    Some(id.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wayland::{OutputInfo, ToplevelInfo};

    const EMBEDDED: u32 = 2;
    const METADATA: u32 = 4;

    fn asker(app: &str, sender: &str) -> Asker {
        Asker {
            app: app.into(),
            sender: sender.into(),
        }
    }

    fn screen() -> Picture {
        Picture {
            target: Target::Output("DP-1".into()),
            output: Some(41),
            cursor_mode: EMBEDDED,
        }
    }

    #[test]
    fn only_the_same_connection_app_and_cursor_mode_may_go_on_with_a_share() {
        let shares = Shares::default();
        let us = asker("org.example.A", ":1.42");
        let first = shares.allow(us.clone(), screen()).unwrap();
        let claims = |by: &Asker, cursor| shares.claim(first.id(), by, cursor).is_some();
        assert!(claims(&us, EMBEDDED));
        assert!(!claims(&asker("org.example.A", ":1.43"), EMBEDDED));
        assert!(!claims(&asker("org.example.B", ":1.42"), EMBEDDED));
        assert!(!claims(&us, METADATA));
        assert!(shares.claim("0", &us, EMBEDDED).is_none(), "no such share");
        let other = shares.allow(us, screen()).unwrap();
        assert_ne!(first.id(), other.id());
        assert_eq!(first.id().len(), 32);
    }

    #[test]
    fn a_share_lapses_the_linger_after_its_last_session_closed() {
        let shares = Shares::default();
        let us = asker("a", ":1.42");
        let first = shares.allow(us.clone(), screen()).unwrap();
        let id = first.id().to_string();
        let claim = |after: f32| {
            let now = Instant::now() + LINGER.mul_f32(after);
            shares.claim_at(&id, &us, EMBEDDED, now)
        };
        let mut second = claim(9.0).expect("live: no time runs");
        assert!(second.begin(Some(41)));
        drop(first);
        assert!(claim(9.0).is_some(), "the second is live");
        drop(second);
        assert!(claim(0.5).is_some(), "just closed");
        assert!(claim(1.5).is_none());
    }

    #[test]
    fn a_share_has_at_most_four_sessions_live_or_starting() {
        let shares = Shares::default();
        let us = asker("a", ":1.42");
        let first = shares.allow(us.clone(), screen()).unwrap();
        let claim = || shares.claim(first.id(), &us, EMBEDDED);
        let mut second = claim().unwrap();
        assert!(second.begin(Some(41)));
        let _starting = (claim().unwrap(), claim().unwrap());
        assert!(claim().is_none());
        drop(second);
        assert!(claim().is_some(), "one closed");
    }

    #[test]
    fn a_restore_given_up_leaves_the_linger_running() {
        let shares = Shares::default();
        let us = asker("a", ":1.42");
        let first = shares.allow(us.clone(), screen()).unwrap();
        let id = first.id().to_string();
        drop(first);
        let until = || lock(&shares.0)[&id].until;
        let closed = until();
        drop(shares.claim(&id, &us, EMBEDDED).unwrap());
        assert_eq!(until(), closed);
    }

    #[test]
    fn a_share_that_ended_starts_no_restore_already_claimed() {
        let us = asker("a", ":1.42");
        type End = fn(&Shares, &Held);
        let ends: [(&str, End); 3] = [
            ("its session's source went", |_, h| h.end()),
            ("the person stopped the app", |s, h| {
                assert_eq!(s.end_app("b"), Vec::<String>::new());
                assert_eq!(s.end_app("a"), [h.id()]);
            }),
            ("a lock", |s, _| s.end_all()),
        ];
        for (name, end) in ends {
            let shares = Shares::default();
            let first = shares.allow(us.clone(), screen()).unwrap();
            let mut restore = shares.claim(first.id(), &us, EMBEDDED).unwrap();
            end(&shares, &first);
            assert!(!restore.begin(Some(41)), "{name}");
            assert!(
                shares.claim(first.id(), &us, EMBEDDED).is_none(),
                "{name}, with its session still live"
            );
            drop((first, restore));
        }
    }

    #[test]
    fn a_restore_whose_cast_shows_another_output_does_not_begin() {
        let shares = Shares::default();
        let us = asker("a", ":1.42");
        let first = shares.allow(us.clone(), screen()).unwrap();
        let mut restore = shares.claim(first.id(), &us, EMBEDDED).unwrap();
        assert!(!restore.begin(Some(77)));
        assert!(!restore.begin(None));
    }

    #[test]
    fn another_monitor_on_the_same_connector_is_not_the_shares_source() {
        let output = |name: &str, global| OutputInfo {
            name: name.into(),
            global,
            ..Default::default()
        };
        let window = |id: &str| ToplevelInfo {
            identifier: id.into(),
            ..Default::default()
        };
        let listed = |p: &Picture, o, w| p.is_listed(&(vec![o], vec![w]));
        assert!(listed(&screen(), output("DP-1", 41), window("w1")));
        assert!(!listed(&screen(), output("DP-1", 77), window("w1")));
        assert!(!listed(&screen(), output("DP-2", 41), window("w1")));
        let w1 = Picture {
            target: Target::Toplevel("w1".into()),
            output: None,
            cursor_mode: EMBEDDED,
        };
        assert!(listed(&w1, output("DP-1", 41), window("w1")));
        assert!(!listed(&w1, output("DP-1", 41), window("w2")));
    }
}
