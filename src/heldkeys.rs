//! Where each held key's press went, so its release goes the same way.

use std::collections::HashMap;

use crate::keyroute::GlobalHit;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The focused client or a seat grab. Never stored, so a key the client holds has no entry.
    Client,
    /// Reprise's own route: no client heard the press.
    Taken,
    /// The client was told that it is up while the person holds it (`State::let_go_for_client`).
    LetGo,
    /// It serves Reprise's own field.
    Ime,
    /// The press waits for the input method's grab (`textinput`).
    Parked,
    /// The shortcuts the press fired; the release deactivates each.
    Global(Vec<GlobalHit>),
}

/// By xkb keycode; a key a client owns has no entry.
#[derive(Debug, Default)]
pub struct HeldKeys(HashMap<u32, Owner>);

impl HeldKeys {
    /// Replaces what an earlier press of the key left, but one holding global shortcuts keeps them
    /// until its release.
    pub fn press(&mut self, code: u32, owner: Owner) {
        if let Owner::Global(hits) = owner {
            self.press_global(code, hits);
            return;
        }
        if matches!(self.0.get(&code), Some(Owner::Global(_))) {
            return;
        }
        match owner {
            Owner::Client => {
                self.0.remove(&code);
            }
            owner => {
                self.0.insert(code, owner);
            }
        }
    }

    /// Returns the `hits` that go active: a repeated press (an autorepeating sender) fires each
    /// once.
    pub fn press_global(&mut self, code: u32, hits: Vec<GlobalHit>) -> Vec<GlobalHit> {
        let held = match self.0.get_mut(&code) {
            Some(Owner::Global(held)) => held,
            _ => {
                self.0.insert(code, Owner::Global(hits.clone()));
                return hits;
            }
        };
        let fresh: Vec<GlobalHit> = hits.into_iter().filter(|h| !held.contains(h)).collect();
        held.extend(fresh.iter().cloned());
        fresh
    }

    /// `None` for the client's keys.
    pub fn release(&mut self, code: u32) -> Option<Owner> {
        self.0.remove(&code)
    }

    /// The seat let go of every key.
    pub fn forget_taken(&mut self) {
        self.0.retain(|_, o| *o != Owner::Taken);
    }

    pub fn is_taken(&self, code: u32) -> bool {
        self.0.get(&code) == Some(&Owner::Taken)
    }

    /// Whether the client held `code` until now.
    pub fn let_go(&mut self, code: u32) -> bool {
        let held = !self.0.contains_key(&code);
        if held {
            self.0.insert(code, Owner::LetGo);
        }
        held
    }

    /// The keys of [`HeldKeys::let_go`] are the client's again.
    pub fn take_back(&mut self) -> Vec<u32> {
        self.0.extract_if(|_, o| *o == Owner::LetGo).map(|(code, _)| code).collect()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(id: &str) -> GlobalHit {
        GlobalHit { app: "talk".into(), id: id.into() }
    }

    #[test]
    fn a_clients_key_leaves_no_entry_and_clears_an_earlier_owner() {
        let mut h = HeldKeys::default();
        h.press(30, Owner::Client);
        assert!(h.is_empty());
        assert_eq!(h.release(30), None);
        h.press(30, Owner::Taken);
        h.press(30, Owner::Client);
        assert_eq!(h.release(30), None, "the second press went to the client");
    }

    #[test]
    fn a_taken_key_is_released_once() {
        let mut h = HeldKeys::default();
        h.press(105, Owner::Taken);
        h.press(30, Owner::Client);
        assert!(!h.let_go(105), "no client held it");
        assert_eq!(h.release(105), Some(Owner::Taken));
        assert_eq!(h.release(105), None);
        assert!(h.is_empty());
    }

    #[test]
    fn a_repeated_press_fires_only_the_global_shortcuts_not_held() {
        let mut h = HeldKeys::default();
        assert_eq!(h.press_global(40, vec![hit("ptt")]), [hit("ptt")]);
        assert_eq!(h.press_global(40, vec![hit("ptt")]), [], "a repeat fires nothing");
        assert_eq!(h.press_global(40, vec![hit("ptt"), hit("mute")]), [hit("mute")]);
        assert_eq!(
            h.release(40),
            Some(Owner::Global(vec![hit("ptt"), hit("mute")])),
            "one release each"
        );
    }

    #[test]
    fn a_release_takes_only_its_own_global_shortcuts() {
        let mut h = HeldKeys::default();
        h.press(40, Owner::Global(vec![hit("mute")]));
        h.press(41, Owner::Global(vec![hit("deafen")]));
        h.press(40, Owner::Taken);
        h.press(40, Owner::Global(vec![hit("ptt")]));
        h.press(40, Owner::Client);
        assert_eq!(h.release(40), Some(Owner::Global(vec![hit("mute"), hit("ptt")])));
        assert_eq!(h.release(40), None);
        assert_eq!(h.release(41), Some(Owner::Global(vec![hit("deafen")])));
    }
}
