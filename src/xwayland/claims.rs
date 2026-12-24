//! The sandbox mark of the X11 selections Reprise puts on the seat (docs/security.md, "X11").
//! A claim offering a file type ([`reprisefs::dropdata::FILE_TYPES`]) goes on the seat marked at
//! once, and only a census may take the mark off ([`Claims::answered`]). Each seat offer carries
//! its claim and mark. A program may keep an offer for as long as it likes, and a read gets what
//! the X11 clipboard holds then, so every type is read only through an offer of the current claim
//! ([`Claims::read`]). A reader takes the mark from the offer it reads: a file type is read
//! through a marked offer at once, through an unmarked one after a census of its own, which
//! refuses the read and marks the claim when it no longer clears ([`Claims::read_answered`]). A
//! claim of text alone is marked by the focus rule and never asks for a census.

use reprisefs::dropdata;

#[derive(Default)]
pub struct Claims {
    /// The clipboard's and the primary selection's, while an X11 client holds them.
    slots: [Option<Claim>; 2],
    /// The last claim's id, never reused while the compositor runs.
    last: u64,
}

struct Claim {
    id: u64,
    /// What its client offers, without a mark.
    mimes: Vec<String>,
    marked: bool,
}

/// What the seat offers for a claim marked or not.
fn offer(mimes: &[String], marked: bool) -> Vec<String> {
    let mut offered = mimes.to_vec();
    // An X11 program's claim names no app, as its owner is not known for sure.
    let mark = match marked {
        true => dropdata::Mark::Sandboxed(None),
        false => dropdata::Mark::Host,
    };
    dropdata::mark_sandboxed(&mut offered, &mark);
    offered
}

/// A claim as the seat offered it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offered {
    pub claim: u64,
    pub marked: bool,
}

/// What becomes of a read.
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    Send,
    /// After a census of claim `.0`.
    Census(u64),
    Refuse,
}

/// What a census of a read decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Read {
    Send,
    /// Refused; the seat takes the claim again with these types when it just became marked.
    Refuse(Option<Vec<String>>),
}

impl Claims {
    /// An X11 client took selection `slot` offering `mimes`: the offer the seat makes now, its
    /// types, and whether a census may take the mark off.
    pub fn take(
        &mut self,
        slot: usize,
        mut mimes: Vec<String>,
        by_focus: bool,
    ) -> (Offered, Vec<String>, bool) {
        dropdata::mark_sandboxed(&mut mimes, &dropdata::Mark::Host);
        let files = dropdata::names_files(&mimes);
        let marked = by_focus || files;
        self.last += 1;
        let id = self.last;
        let offered = offer(&mimes, marked);
        self.slots[slot] = Some(Claim { id, mimes, marked });
        let made = Offered { claim: id, marked };
        (made, offered, files && !by_focus)
    }

    /// The X11 claim of `slot` ended; an offer of it the seat still holds reads nothing.
    pub fn gone(&mut self, slot: usize) {
        self.slots[slot] = None;
    }

    /// The X server went: no claim holds, and ids go on from the last.
    pub fn reset(&mut self) {
        self.slots = [None, None];
    }

    fn current(&mut self, slot: usize, id: u64) -> Option<&mut Claim> {
        self.slots[slot].as_mut().filter(|c| c.id == id)
    }

    /// A census for claim `id` came back: the types the seat offers it with once unmarked.
    pub fn answered(&mut self, slot: usize, id: u64, clears: bool) -> Option<Vec<String>> {
        let claim = self.current(slot, id).filter(|c| c.marked && clears)?;
        claim.marked = false;
        Some(offer(&claim.mimes, false))
    }

    /// A read of `mime` from `slot` through offer `from`.
    pub fn read(&self, slot: usize, from: Offered, mime: &str) -> Plan {
        let Some(claim) = self.slots[slot].as_ref().filter(|c| c.id == from.claim) else {
            return Plan::Refuse;
        };
        if from.marked || !dropdata::is_file_type(mime) {
            Plan::Send
        } else if claim.marked {
            Plan::Refuse
        } else {
            Plan::Census(claim.id)
        }
    }

    /// The census of a read of claim `id` came back.
    pub fn read_answered(&mut self, slot: usize, id: u64, clears: bool) -> Read {
        let Some(claim) = self.current(slot, id) else {
            return Read::Refuse(None);
        };
        match (claim.marked, clears) {
            (false, true) => Read::Send,
            (true, _) => Read::Refuse(None),
            (false, false) => {
                claim.marked = true;
                Read::Refuse(Some(offer(&claim.mimes, true)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dropdata::{GNOME_FILES, SANDBOXED, URI_LIST};
    use reprisefs::fileclip::KDE_CUT;

    fn mimes(m: &[&str]) -> Vec<String> {
        m.iter().map(|m| m.to_string()).collect()
    }

    const TEXT: [&str; 3] = ["UTF8_STRING", "text/plain;charset=utf-8", "TARGETS"];

    /// Claim `mimes` with no sandboxed focus and let its census clear it: the unmarked offer.
    fn cleared(claims: &mut Claims, slot: usize, m: &[&str]) -> Offered {
        let (made, _, census) = claims.take(slot, mimes(m), false);
        assert!(census);
        assert!(claims.answered(slot, made.claim, true).is_some());
        Offered {
            claim: made.claim,
            marked: false,
        }
    }

    #[test]
    fn a_text_claim_never_asks_for_a_census() {
        let mut claims = Claims::default();
        let (made, offered, census) = claims.take(0, mimes(&TEXT), false);
        assert_eq!((offered, census), (mimes(&TEXT), false));
        assert!(!made.marked);
        let (made, offered, census) = claims.take(0, mimes(&TEXT), true);
        assert!(
            made.marked && dropdata::sandboxed(&offered),
            "the focus rule marks it"
        );
        assert!(!census);
        assert_eq!(
            claims.read(0, made, TEXT[1]),
            Plan::Send,
            "its text is read at once"
        );
    }

    #[test]
    fn a_file_claim_is_marked_until_its_census_clears_it() {
        let mut claims = Claims::default();
        let files = mimes(&[GNOME_FILES, URI_LIST, SANDBOXED]);
        let (made, offered, census) = claims.take(0, files, false);
        assert_eq!(offered, mimes(&[GNOME_FILES, URI_LIST, SANDBOXED]));
        assert!(made.marked && census);
        assert_eq!(
            claims.answered(0, made.claim, false),
            None,
            "an X11 Flatpak runs"
        );
        assert_eq!(
            claims.answered(0, made.claim, true),
            Some(mimes(&[GNOME_FILES, URI_LIST]))
        );
        assert_eq!(claims.answered(0, made.claim, true), None, "offered once");
        assert_eq!(
            claims.read(0, made, URI_LIST),
            Plan::Send,
            "the marked offer reads at once"
        );
    }

    #[test]
    fn a_census_for_a_claim_since_replaced_changes_nothing() {
        let mut claims = Claims::default();
        let (old, _, _) = claims.take(0, mimes(&[URI_LIST]), false);
        claims.take(0, mimes(&[URI_LIST]), false);
        assert_eq!(claims.answered(0, old.claim, true), None);
        let (gone, _, _) = claims.take(1, mimes(&[URI_LIST]), false);
        claims.gone(1);
        assert_eq!(claims.answered(1, gone.claim, true), None);
        let (before, _, _) = claims.take(1, mimes(&[URI_LIST]), false);
        claims.reset();
        let (after, _, _) = claims.take(1, mimes(&[URI_LIST]), false);
        assert!(after.claim > before.claim, "ids go on past a new X server");
    }

    #[test]
    fn a_file_claim_by_a_sandboxed_focus_is_never_cleared() {
        let mut claims = Claims::default();
        let (made, offered, census) = claims.take(0, mimes(&[URI_LIST]), true);
        assert!(made.marked && dropdata::sandboxed(&offered));
        assert!(!census);
    }

    #[test]
    fn a_flatpak_connecting_after_the_census_has_the_paste_refused_and_the_copy_marked() {
        let mut claims = Claims::default();
        let from = cleared(&mut claims, 0, &[GNOME_FILES, "TARGETS"]);
        assert_eq!(claims.read(0, from, "TARGETS"), Plan::Send);
        assert_eq!(
            claims.read(0, from, GNOME_FILES),
            Plan::Census(from.claim),
            "the paste waits"
        );
        assert_eq!(
            claims.read_answered(0, from.claim, false),
            Read::Refuse(Some(mimes(&[GNOME_FILES, "TARGETS", SANDBOXED])))
        );
        assert_eq!(
            claims.read(0, from, GNOME_FILES),
            Plan::Refuse,
            "the unmarked offer is done"
        );
        assert_eq!(
            claims.read_answered(0, from.claim, true),
            Read::Refuse(None)
        );
    }

    #[test]
    fn a_read_through_an_offer_of_a_claim_since_replaced_is_refused() {
        let mut claims = Claims::default();
        let host = cleared(&mut claims, 0, &[URI_LIST, KDE_CUT]);
        assert_eq!(
            claims.read(0, host, KDE_CUT),
            Plan::Census(host.claim),
            "the cut marker too"
        );
        assert_eq!(claims.read_answered(0, host.claim, true), Read::Send);
        let (flatpak, _, _) = claims.take(0, mimes(&[URI_LIST]), false);
        assert_eq!(
            claims.read(0, host, URI_LIST),
            Plan::Refuse,
            "the host copy's paste"
        );
        assert_eq!(
            claims.read(0, flatpak, URI_LIST),
            Plan::Send,
            "only as marked"
        );
        assert!(flatpak.marked);
        assert_eq!(claims.read(0, flatpak, TEXT[1]), Plan::Send);
        assert_eq!(claims.read(0, host, TEXT[1]), Plan::Refuse, "nor its text");
        claims.gone(0);
        assert_eq!(claims.read(0, flatpak, TEXT[1]), Plan::Refuse, "let go");
        let (before, _, _) = claims.take(0, mimes(&TEXT), false);
        assert_eq!(claims.read(0, before, TEXT[1]), Plan::Send);
        claims.reset();
        assert_eq!(
            claims.read(0, before, TEXT[1]),
            Plan::Refuse,
            "the X server went"
        );
        claims.take(0, mimes(&TEXT), false);
        assert_eq!(
            claims.read(0, before, TEXT[1]),
            Plan::Refuse,
            "a new server's copy"
        );
    }

    #[test]
    fn a_read_still_proved_host_goes_on() {
        let mut claims = Claims::default();
        let from = cleared(&mut claims, 0, &[URI_LIST]);
        assert_eq!(claims.read_answered(0, from.claim, true), Read::Send);
        claims.take(0, mimes(&[URI_LIST]), false);
        assert_eq!(
            claims.read_answered(0, from.claim, true),
            Read::Refuse(None),
            "the copy it read is gone"
        );
    }
}
