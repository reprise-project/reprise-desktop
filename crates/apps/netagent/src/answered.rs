//! The kept secrets the agent answered for a request that may box, and for a VPN those typed in
//! its box or window too, by profile uuid and slot.
//! NetworkManager asks again for a secret it couldn't use without always setting REQUEST_NEW (a
//! private key's password, a VPN secret), so such a request for a slot answered within its window
//! counts as the refusal: it skips the keyring and the box says the secret was not accepted
//! (DESIGN §4). The window outlasts the profile's `802-1x.auth-timeout`, the wait for an
//! association that fails on the secret: that timeout plus [`MARGIN`], at least [`REPEAT_WITHIN`];
//! a SIM PIN's is [`PIN_WITHIN`], and a VPN's outlasts its connect timeout ([`vpn_window`]). A box
//! cancelled or timed out leaves the mark, so the retry still skips the keyring; an activation
//! that took the answer drops it, and so does the repeat of a connection that may come up
//! whatever the key (WireGuard, WEP).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::dict::Settings;
use crate::keyring::Slot;
use crate::need::{Asked, Secret};

/// The shortest window: NetworkManager's default authentication timeout is 25 s.
/// `netagent-macsec-note` and docs/programs.md call it half a minute.
pub const REPEAT_WITHIN: Duration = Duration::from_secs(30);
/// How long after the authentication timeout NetworkManager's request comes.
const MARGIN: Duration = Duration::from_secs(10);
/// A SIM PIN's window: the modem stays unlocked once it took a PIN, so an ask this soon follows a
/// refused one.
pub const PIN_WITHIN: Duration = Duration::from_secs(600);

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

/// The window for answers to `asked` of profile `s`: [`PIN_WITHIN`] for a SIM PIN, else
/// [`window`].
pub fn window_for(s: &Settings, asked: &Asked) -> Duration {
    match asked {
        Asked::One(Secret::SimPin) => PIN_WITHIN,
        _ => window(s),
    }
}

/// Each answered slot with the end of its window, shared by the agent's tasks.
#[derive(Clone, Default)]
pub struct Answered(Arc<Mutex<HashMap<(String, Slot), Instant>>>);

impl Answered {
    /// Notes the answer for `slot` of profile `uuid` at `now`, a repeat until `now + window`.
    pub fn note(&self, uuid: &str, slot: &Slot, now: Instant, window: Duration) {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, until| *until >= now);
        all.insert((uuid.to_owned(), slot.clone()), now + window);
    }

    /// Whether `now` falls in the window of an answer for `slot` of `uuid`.
    pub fn repeated(&self, uuid: &str, slot: &Slot, now: Instant) -> bool {
        let all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.get(&(uuid.to_owned(), slot.clone()))
            .is_some_and(|until| now <= *until)
    }

    /// Drops the mark of `slot` of `uuid`: its activation took the answer.
    pub fn clear(&self, uuid: &str, slot: &Slot) {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.remove(&(uuid.to_owned(), slot.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dict::Value;

    #[test]
    fn a_request_for_a_slot_answered_within_the_window_is_a_repeat_until_cleared() {
        let a = Answered::default();
        let t = Instant::now();
        let key = Slot::new("802-1x", "private-key-password");
        let other = Slot::new("802-1x", "password");
        assert!(!a.repeated("u", &key, t), "never answered");
        a.note("u", &key, t, REPEAT_WITHIN);
        assert!(!a.repeated("u", &other, t), "another slot");
        assert!(!a.repeated("v", &key, t), "another profile");
        assert!(a.repeated("u", &key, t + REPEAT_WITHIN));
        assert!(
            a.repeated("u", &key, t),
            "a repeat left unanswered stays one"
        );
        a.clear("u", &key);
        assert!(
            !a.repeated("u", &key, t),
            "cleared once its activation took it"
        );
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

    #[test]
    fn a_sim_pin_counts_its_repeats_for_longer_than_a_password() {
        let s = Settings(HashMap::new());
        assert_eq!(window_for(&s, &Asked::One(Secret::SimPin)), PIN_WITHIN);
        let password = Asked::One(Secret::MobilePassword);
        assert_eq!(window_for(&s, &password), REPEAT_WITHIN);
    }
}
