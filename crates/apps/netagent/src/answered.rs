//! The secrets the agent answered, by profile uuid and slot. NetworkManager asks again for a secret
//! it couldn't use without always setting REQUEST_NEW (a private key's password, a VPN secret), so
//! a request that may box for a slot answered within its window counts as the refusal: it skips the
//! keyring and the box says the secret was not accepted.
//!
//! A box cancelled or timed out leaves the mark, so the retry still skips the keyring. An
//! activation that took the answer drops it, and so does the repeat of a connection that may come
//! up whatever the key (WireGuard, MACsec), and one that is taken down ([`Answered::taken_down`]).

use reprisebus::mutex::lock;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::dict::Settings;
use crate::keyring::Slot;
use crate::need::{Asked, DOT1X, Secret, WIRELESS_SECURITY};

/// The shortest window: NetworkManager's default authentication timeout is 25 s.
/// `netagent-macsec-note` calls it half a minute.
pub const REPEAT_WITHIN: Duration = Duration::from_secs(30);
/// How long after the authentication timeout NetworkManager's request comes.
const MARGIN: Duration = Duration::from_secs(10);
/// The modem stays unlocked once it took a PIN, so an ask this soon follows a refused one.
pub const PIN_WITHIN: Duration = Duration::from_secs(600);

/// The window for answers to profile `s`.
pub fn window(s: &Settings) -> Duration {
    let auth = Duration::from_secs(s.uint("802-1x", "auth-timeout").into());
    REPEAT_WITHIN.max(auth + MARGIN)
}

/// NetworkManager's VPN connect timeout when `vpn.timeout` is 0 or unset.
const VPN_TIMEOUT: Duration = Duration::from_secs(60);

/// The plugin may come back for a refused secret until the connect times out.
pub fn vpn_window(s: &Settings) -> Duration {
    let timeout = match s.uint("vpn", "timeout") {
        0 => VPN_TIMEOUT,
        t => Duration::from_secs(t.into()),
    };
    timeout + MARGIN
}

pub fn window_for(s: &Settings, asked: &Asked) -> Duration {
    match asked {
        Asked::One(Secret::SimPin) => PIN_WITHIN,
        _ => window(s),
    }
}

struct Mark {
    until: Instant,
    stays: bool,
}

#[derive(Clone, Default)]
pub struct Answered(Arc<Mutex<HashMap<(String, Slot), Mark>>>);

impl Answered {
    /// With `stays`, [`Answered::taken_down`] leaves the mark.
    pub fn note(&self, uuid: &str, slot: &Slot, now: Instant, window: Duration, stays: bool) {
        let mut all = lock(&self.0);
        all.retain(|_, m| m.until >= now);
        all.insert((uuid.to_owned(), slot.clone()), Mark { until: now + window, stays });
    }

    pub fn repeated(&self, uuid: &str, slot: &Slot, now: Instant) -> bool {
        let all = lock(&self.0);
        all.get(&(uuid.to_owned(), slot.clone())).is_some_and(|m| now <= m.until)
    }

    pub fn clear(&self, uuid: &str, slot: &Slot) {
        let mut all = lock(&self.0);
        all.remove(&(uuid.to_owned(), slot.clone()));
    }

    /// The profile's connection did not fail. When it made way for another one (not `by_person`),
    /// WireGuard keeps its mark: connecting again while it is up is how its key is typed again.
    pub fn taken_down(&self, uuid: &str, by_person: bool) {
        lock(&self.0).retain(|(of, slot), m| {
            let wifi = [WIRELESS_SECURITY, DOT1X].contains(&slot.setting.as_str());
            of != uuid || m.stays || !(by_person || wifi)
        });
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
        a.note("u", &key, t, REPEAT_WITHIN, false);
        assert!(!a.repeated("u", &other, t), "another slot");
        assert!(!a.repeated("v", &key, t), "another profile");
        assert!(a.repeated("u", &key, t + REPEAT_WITHIN));
        assert!(a.repeated("u", &key, t), "a repeat left unanswered stays one");
        a.clear("u", &key);
        assert!(!a.repeated("u", &key, t), "cleared once its activation took it");
        a.note("u", &key, t, REPEAT_WITHIN, false);
        let late = t + REPEAT_WITHIN + Duration::from_secs(1);
        assert!(!a.repeated("u", &key, late), "a later connect");
        let pin = Slot::new("802-1x", "client-cert-password");
        for (uuid, slot, stays) in
            [("u", &key, false), ("u", &other, false), ("v", &key, false), ("u", &pin, true)]
        {
            a.note(uuid, slot, t, REPEAT_WITHIN, stays);
        }
        a.taken_down("u", true);
        assert!(!a.repeated("u", &key, t) && !a.repeated("u", &other, t));
        assert!(a.repeated("v", &key, t), "another profile");
        assert!(a.repeated("u", &pin, t), "one that stays");
        let other = Slot::new(crate::need::PPPOE, "password");
        a.note("u", &other, t, REPEAT_WITHIN, false);
        a.note("u", &key, t, REPEAT_WITHIN, false);
        a.taken_down("u", false);
        assert!(!a.repeated("u", &key, t) && a.repeated("u", &other, t), "for another connection");
    }

    #[test]
    fn the_window_outlasts_the_profiles_timeout() {
        type Window = fn(&Settings) -> Duration;
        let logon: (&str, &str, Window) = ("802-1x", "auth-timeout", window);
        let vpn: (&str, &str, Window) = ("vpn", "timeout", vpn_window);
        for ((setting, key, window), timeout, secs) in [
            (logon, None, 30),
            (logon, Some(0), 30),
            (logon, Some(60), 70),
            (vpn, None, 70),
            (vpn, Some(0), 70),
            (vpn, Some(120), 130),
        ] {
            let mut s = Settings(HashMap::new());
            if let Some(t) = timeout {
                let g = HashMap::from([(key.to_owned(), Value::U32(t))]);
                s.0.insert(setting.into(), g);
            }
            assert_eq!(window(&s), Duration::from_secs(secs), "{setting} {timeout:?}");
        }
    }

    #[test]
    fn a_sim_pin_counts_its_repeats_for_longer_than_a_password() {
        let s = Settings(HashMap::new());
        assert_eq!(window_for(&s, &Asked::One(Secret::SimPin)), PIN_WITHIN);
        let password = Asked::One(Secret::MobilePassword);
        assert_eq!(window_for(&s, &password), REPEAT_WITHIN);
    }
}
