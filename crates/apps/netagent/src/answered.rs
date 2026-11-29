//! The kept secrets the agent answered for a request that may box, by profile uuid and slot.
//! NetworkManager asks again for a secret it couldn't use without always setting REQUEST_NEW (a
//! private key's password, a VPN secret), so such a request for a slot answered within its window
//! counts as the refusal: it skips the keyring and the box says the secret was not accepted
//! (DESIGN §4). The window outlasts the profile's `802-1x.auth-timeout`, the wait for an
//! association that fails on the secret: that timeout plus [`MARGIN`], at least [`REPEAT_WITHIN`].
//! A VPN's window outlasts its connect timeout instead ([`vpn_window`]).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::dict::Settings;
use crate::keyring::Slot;

/// The shortest window: NetworkManager's default authentication timeout is 25 s.
pub const REPEAT_WITHIN: Duration = Duration::from_secs(30);
/// How long after the authentication timeout NetworkManager's request comes.
const MARGIN: Duration = Duration::from_secs(10);

/// The window for answers to profile `s`.
pub fn window(s: &Settings) -> Duration {
    let auth = Duration::from_secs(s.uint("802-1x", "auth-timeout").into());
    REPEAT_WITHIN.max(auth + MARGIN)
}

/// NetworkManager's VPN connect timeout when `vpn.timeout` is 0 or unset.
const VPN_TIMEOUT: Duration = Duration::from_secs(60);

/// The window for answers to VPN profile `s`: its `vpn.timeout` plus [`MARGIN`], during which the
/// plugin may come back for a refused secret.
pub fn vpn_window(s: &Settings) -> Duration {
    let timeout = match s.uint("vpn", "timeout") {
        0 => VPN_TIMEOUT,
        t => Duration::from_secs(t.into()),
    };
    timeout + MARGIN
}

/// Each answered slot with the end of its window.
#[derive(Default)]
pub struct Answered(Mutex<HashMap<(String, Slot), Instant>>);

impl Answered {
    /// Notes the answer for `slot` of profile `uuid` at `now`, a repeat until `now + window`.
    pub fn note(&self, uuid: &str, slot: &Slot, now: Instant, window: Duration) {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, until| *until >= now);
        all.insert((uuid.to_owned(), slot.clone()), now + window);
    }

    /// Whether `now` falls in the window of an answer for `slot` of `uuid`. A repeat counts once:
    /// the answer to it is noted afresh.
    pub fn repeated(&self, uuid: &str, slot: &Slot, now: Instant) -> bool {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.remove(&(uuid.to_owned(), slot.clone()))
            .is_some_and(|until| now <= until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dict::Value;

    #[test]
    fn a_request_for_a_slot_answered_within_the_window_is_a_repeat_once() {
        let a = Answered::default();
        let t = Instant::now();
        let key = Slot::new("802-1x", "private-key-password");
        let other = Slot::new("802-1x", "password");
        assert!(!a.repeated("u", &key, t), "never answered");
        a.note("u", &key, t, REPEAT_WITHIN);
        assert!(!a.repeated("u", &other, t), "another slot");
        assert!(!a.repeated("v", &key, t), "another profile");
        assert!(a.repeated("u", &key, t + REPEAT_WITHIN));
        assert!(!a.repeated("u", &key, t + REPEAT_WITHIN), "counted once");
        a.note("u", &key, t, REPEAT_WITHIN);
        let late = t + REPEAT_WITHIN + Duration::from_secs(1);
        assert!(!a.repeated("u", &key, late), "a later connect");
    }

    #[test]
    fn the_window_outlasts_the_profiles_authentication_timeout() {
        let with = |timeout: Option<u32>| {
            let mut s = Settings(HashMap::new());
            if let Some(t) = timeout {
                let g = HashMap::from([("auth-timeout".to_owned(), Value::U32(t))]);
                s.0.insert("802-1x".into(), g);
            }
            window(&s)
        };
        assert_eq!(with(None), REPEAT_WITHIN);
        assert_eq!(with(Some(0)), REPEAT_WITHIN, "NetworkManager's default");
        assert_eq!(with(Some(60)), Duration::from_secs(70));
    }

    #[test]
    fn a_vpns_window_outlasts_its_connect_timeout() {
        let with = |timeout: Option<u32>| {
            let mut s = Settings(HashMap::new());
            if let Some(t) = timeout {
                let g = HashMap::from([("timeout".to_owned(), Value::U32(t))]);
                s.0.insert("vpn".into(), g);
            }
            vpn_window(&s)
        };
        assert_eq!(with(None), Duration::from_secs(70), "NetworkManager's 60 s");
        assert_eq!(with(Some(0)), Duration::from_secs(70));
        assert_eq!(with(Some(120)), Duration::from_secs(130));
    }
}
