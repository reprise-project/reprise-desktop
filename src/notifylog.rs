//! The notification history behind the tray's bell: non-transient notifications, newest first, and Do Not Disturb.
//! Pure bookkeeping: `notifyview` turns what these return into balloons and bus signals.

use crate::tray::notify::Urgency;
use crate::tray::{Notification, drawn_from};
use std::collections::VecDeque;

pub const MAX_ENTRIES: usize = 50;
/// Entries one program keeps, so its flood can't push the others out.
pub const MAX_PER_PROGRAM: usize = 20;

/// Balloons Do Not Disturb holds while it is on by itself; past this the oldest stays in the history
/// only.
pub const MAX_HELD: usize = 8;

/// What holds balloons back: Do Not Disturb turned on by hand, and the conditions that turn it on
/// by themselves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Suppress {
    pub fullscreen_focus: bool,
    pub sharing: bool,
    pub scheduled: bool,
    pub manual: bool,
}

impl Suppress {
    pub fn automatic(self) -> bool {
        self.fullscreen_focus || self.sharing || self.scheduled
    }

    /// Whether `n`, held back, waits to show once the automatic conditions end; one held back by
    /// hand, from a program whose balloons are off (`allowed` false), or transient, goes to the
    /// history only.
    pub fn holds(self, n: &Notification, allowed: bool) -> bool {
        !shows_balloon(n, self, allowed) && allowed && !self.manual && !n.transient
    }
}

/// Whether `n` raises a balloon under `s`, `allowed` saying whether its program's balloons are on:
/// a critical one always does, and one that passes the automatic Do Not Disturb does under it.
pub fn shows_balloon(n: &Notification, s: Suppress, allowed: bool) -> bool {
    n.urgency == Urgency::Critical
        || (allowed && !s.manual && (n.passes_auto_dnd || !s.automatic()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub n: Notification,
    pub time: i64,
    pub open: bool,
    pub sender_gone: bool,
    /// Answered from its balloon's reply row.
    pub replied: bool,
}

impl Entry {
    /// Whether action `key` can still run: the entry is open, its sender
    /// is there, and it has that action.
    pub fn can_invoke(&self, key: &str) -> bool {
        self.open && !self.sender_gone && self.n.has_action(key)
    }
}

#[derive(Debug, Default)]
pub struct Log {
    pub entries: Vec<Entry>,
    pub unseen: usize,
    pub dnd: bool,
    /// When a timed Do Not Disturb ends, seconds since the epoch; None while off or on for good.
    pub dnd_until: Option<i64>,
    /// Balloons waiting for the automatic Do Not Disturb to end, oldest first.
    pub held: VecDeque<Notification>,
}

impl Log {
    /// Hold `n` until [`Log::release`]: it replaces a held one with its id, else queues behind
    /// them, the oldest going past [`MAX_HELD`].
    pub fn hold(&mut self, n: Notification) {
        if let Some(slot) = self.held.iter_mut().find(|h| h.id == n.id) {
            *slot = n;
            return;
        }
        self.held.push_back(n);
        if self.held.len() > MAX_HELD {
            self.held.pop_front();
        }
    }

    /// Hold `older`, oldest first, ahead of the held ones, as [`Log::hold`] would had they come
    /// first.
    pub fn hold_before(&mut self, older: Vec<Notification>) {
        let newer = std::mem::take(&mut self.held);
        for n in older.into_iter().chain(newer) {
            self.hold(n);
        }
    }

    pub fn unhold(&mut self, id: u32) {
        self.held.retain(|h| h.id != id);
    }

    /// Every held notification still open in the history, oldest first; the hold empties.
    pub fn release(&mut self) -> Vec<Notification> {
        let held = std::mem::take(&mut self.held);
        held.into_iter()
            .filter(|n| self.get(n.id).is_some_and(|e| e.open))
            .collect()
    }

    /// Keep `n`, arrived at `time`, at the top: one with the same id is
    /// replaced (and stays open). `looking` is whether the history is on
    /// screen, where nothing is unseen. Returns the ids that fell off the
    /// end, or past their program's [`MAX_PER_PROGRAM`], while still open,
    /// which expire; an open critical one goes only when nothing else can. The history keeps
    /// no [`Notification::picture`] nor its icon sizes, and no action icons: only a balloon shows
    /// them, and a stored one shows its app icon. Of the icon its row draws it keeps the sources
    /// for `icon_sizes`.
    pub fn record(
        &mut self,
        n: &Notification,
        time: i64,
        looking: bool,
        icon_sizes: &[i32],
    ) -> Vec<u32> {
        self.entries.retain(|e| e.n.id != n.id);
        let image = match n.picture {
            Some(_) => Vec::new(),
            None => drawn_from(&n.image, icon_sizes),
        };
        let app_icon = match image.is_empty() {
            true => drawn_from(&n.app_icon, icon_sizes),
            false => Vec::new(),
        };
        self.entries.insert(
            0,
            Entry {
                n: Notification {
                    app_icon,
                    picture: None,
                    image,
                    action_icons: Default::default(),
                    ..n.clone()
                },
                time,
                open: true,
                sender_gone: false,
                replied: false,
            },
        );
        if !looking {
            self.unseen = (self.unseen + 1).min(self.entries.len());
        }
        let mut dropped = Vec::new();
        let mine: Vec<usize> = (self.entries.iter().enumerate())
            .filter(|(_, e)| e.n.key == n.key)
            .map(|(i, _)| i)
            .collect();
        if mine.len() > MAX_PER_PROGRAM {
            let i = self.evictee(&mine);
            dropped.push(self.entries.remove(i));
        }
        while self.entries.len() > MAX_ENTRIES {
            let all: Vec<usize> = (0..self.entries.len()).collect();
            let i = self.evictee(&all);
            dropped.push(self.entries.remove(i));
        }
        self.unseen = self.unseen.min(self.entries.len());
        dropped
            .into_iter()
            .filter(|e| e.open)
            .map(|e| e.n.id)
            .collect()
    }

    /// Of `among` (indices, newest first), the oldest older than the new entry that isn't open and
    /// critical, else the oldest.
    fn evictee(&self, among: &[usize]) -> usize {
        let kept = |i: usize| {
            let e = &self.entries[i];
            e.open && e.n.urgency == Urgency::Critical
        };
        let free = among.iter().rev().find(|&&i| i != 0 && !kept(i));
        *free.or(among.last()).expect("an entry to drop")
    }

    /// The newest notification with an action that can still run, else the newest of all.
    pub fn newest_to_answer(&self) -> Option<u32> {
        let answerable = |e: &&Entry| e.n.actions.iter().any(|(k, _)| e.can_invoke(k));
        (self.entries.iter().find(answerable))
            .or(self.entries.first())
            .map(|e| e.n.id)
    }

    pub fn get(&self, id: u32) -> Option<&Entry> {
        self.entries.iter().find(|e| e.n.id == id)
    }

    pub fn close(&mut self, id: u32) -> bool {
        match self.entries.iter_mut().find(|e| e.n.id == id) {
            Some(e) => std::mem::replace(&mut e.open, false),
            None => false,
        }
    }

    pub fn mark_replied(&mut self, id: u32) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.n.id == id) {
            e.replied = true;
        }
    }

    pub fn remove(&mut self, id: u32) -> bool {
        let Some(i) = self.entries.iter().position(|e| e.n.id == id) else {
            return false;
        };
        let e = self.entries.remove(i);
        self.unseen = self.unseen.min(self.entries.len());
        e.open
    }

    /// Empty the history; returns the ids still open, which the user
    /// dismissed.
    pub fn clear(&mut self) -> Vec<u32> {
        self.unseen = 0;
        self.entries
            .drain(..)
            .filter(|e| e.open)
            .map(|e| e.n.id)
            .collect()
    }

    /// Take every entry from program `key` out (a group's Clear); returns
    /// the ids still open, which the user dismissed.
    pub fn clear_app(&mut self, key: &str) -> Vec<u32> {
        let (gone, kept) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition::<Vec<Entry>, _>(|e| e.n.key == key);
        self.entries = kept;
        self.unseen = self.unseen.min(self.entries.len());
        gone.into_iter()
            .filter(|e| e.open)
            .map(|e| e.n.id)
            .collect()
    }

    pub fn sender_gone(&mut self, sender: &str) {
        for e in self.entries.iter_mut().filter(|e| e.n.sender == sender) {
            e.sender_gone = true;
        }
    }

    /// Whether the tray shows the bell: there is history, or Do Not
    /// Disturb is on.
    pub fn bell_shown(&self) -> bool {
        !self.entries.is_empty() || self.dnd
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u32) -> Notification {
        Notification::new(id, format!("n{id}"), String::new())
    }

    #[test]
    fn the_newest_to_answer_has_an_action_left_else_it_is_the_newest() {
        let acting = |id: u32| Notification {
            actions: vec![("accept".into(), "Accept".into())],
            ..note(id)
        };
        let mut log = Log::default();
        assert_eq!(log.newest_to_answer(), None);
        log.record(&acting(1), 1, false, &[16]);
        log.record(&acting(2), 2, false, &[16]);
        log.record(&note(3), 3, false, &[16]);
        assert_eq!(log.newest_to_answer(), Some(2));
        log.close(2);
        assert_eq!(
            log.newest_to_answer(),
            Some(1),
            "a closed one has none left"
        );
        log.close(1);
        assert_eq!(log.newest_to_answer(), Some(3));
    }

    #[test]
    fn one_program_keeps_at_most_its_share_of_the_history() {
        let from = |id: u32, key: &str| Notification {
            key: key.into(),
            ..note(id)
        };
        let mut log = Log::default();
        log.record(&from(1, "mail"), 1, false, &[16]);
        let mut dropped = Vec::new();
        for id in 2..=30 {
            dropped.extend(log.record(&from(id, "spam"), id as i64, false, &[16]));
        }
        let spam = log.entries.iter().filter(|e| e.n.key == "spam").count();
        assert_eq!(spam, MAX_PER_PROGRAM);
        assert!(log.get(1).is_some(), "another program's entry stays");
        assert_eq!(dropped, (2..=10).collect::<Vec<u32>>(), "the oldest close");
    }

    #[test]
    fn an_open_critical_entry_outlasts_both_caps() {
        let from = |id: u32, key: &str| Notification {
            key: key.into(),
            ..note(id)
        };
        let mut log = Log::default();
        let mut grant = from(1, "Reprise");
        grant.urgency = Urgency::Critical;
        log.record(&grant, 0, false, &[16]);
        let mut dropped = Vec::new();
        for id in 2..=30 {
            dropped.extend(log.record(&from(id, "Reprise"), 0, false, &[16]));
        }
        for id in 31..=100 {
            dropped.extend(log.record(&from(id, &format!("p{id}")), 0, false, &[16]));
        }
        assert!(log.get(1).is_some_and(|e| e.open), "{dropped:?}");
        assert!(!dropped.contains(&1));
        assert_eq!(log.entries.len(), MAX_ENTRIES);
        log.close(1);
        log.record(&from(101, "p101"), 0, false, &[16]);
        assert!(log.get(1).is_none(), "once closed it may go");
    }

    #[test]
    fn newest_first_and_a_replace_moves_to_the_top() {
        let mut log = Log::default();
        log.record(&note(1), 10, false, &[16]);
        log.record(&note(2), 20, false, &[16]);
        let mut again = note(1);
        again.summary = "updated".into();
        log.record(&again, 30, false, &[16]);
        let ids: Vec<u32> = log.entries.iter().map(|e| e.n.id).collect();
        assert_eq!(ids, [1, 2]);
        assert_eq!(log.entries[0].n.summary, "updated");
        assert_eq!(log.entries[0].time, 30);
    }

    #[test]
    fn past_fifty_the_oldest_falls_off_and_expires_if_open() {
        let own = |id: u32| Notification {
            key: format!("p{id}"),
            ..note(id)
        };
        let mut log = Log::default();
        for id in 1..=MAX_ENTRIES as u32 {
            assert!(log.record(&own(id), 0, false, &[16]).is_empty());
        }
        assert_eq!(log.record(&own(100), 0, false, &[16]), vec![1]);
        log.close(2);
        assert_eq!(
            log.record(&own(101), 0, false, &[16]),
            Vec::<u32>::new(),
            "a closed entry falls off without a signal"
        );
        assert_eq!(log.entries.len(), MAX_ENTRIES);
        assert_eq!(log.unseen, MAX_ENTRIES);
    }

    #[test]
    fn unseen_counts_only_while_nobody_looks() {
        let mut log = Log::default();
        log.record(&note(1), 0, false, &[16]);
        log.record(&note(2), 0, true, &[16]);
        assert_eq!(log.unseen, 1);
        log.unseen = 0;
        log.record(&note(3), 0, false, &[16]);
        assert_eq!(log.unseen, 1);
        log.remove(3);
        assert_eq!(log.unseen, 1.min(log.entries.len()));
    }

    #[test]
    fn close_remove_and_clear_report_what_was_open() {
        let mut log = Log::default();
        for id in 1..=3 {
            log.record(&note(id), 0, false, &[16]);
        }
        assert!(log.close(1));
        assert!(!log.close(1), "already closed");
        assert!(log.remove(2));
        assert!(!log.remove(2));
        assert_eq!(log.clear(), vec![3]);
        assert!(log.entries.is_empty());
        assert_eq!(log.unseen, 0);
    }

    #[test]
    fn a_groups_clear_takes_out_only_that_program() {
        let mut log = Log::default();
        for (id, app) in [(1, "Mail"), (2, "Chat"), (3, "Mail")] {
            let mut n = note(id);
            n.key = app.into();
            log.record(&n, 0, false, &[16]);
        }
        log.close(1);
        assert_eq!(log.clear_app("Mail"), vec![3], "only the open one");
        let ids: Vec<u32> = log.entries.iter().map(|e| e.n.id).collect();
        assert_eq!(ids, [2]);
        assert_eq!(log.unseen, 1);
    }

    #[test]
    fn an_entry_keeps_only_the_icons_its_rows_draw() {
        let solid = |w: u32| reprisekit::icon::IconSource {
            width: w,
            height: w,
            pixels: vec![0xFF00_00FF; (w * w) as usize],
        };
        let icons: Vec<_> = crate::tray::NOTIFY_SIZES.map(|w| solid(w as u32)).into();
        let with_image = Notification {
            app_icon: icons.clone(),
            image: icons.clone(),
            action_icons: [("open".to_string(), icons)].into(),
            ..note(1)
        };
        let without = Notification {
            image: Vec::new(),
            ..with_image.clone()
        };
        let mut log = Log::default();
        let widths = |icons: &[reprisekit::icon::IconSource]| -> Vec<u32> {
            icons.iter().map(|s| s.width).collect()
        };
        for (sizes, kept) in [(&[16, 48][..], [16, 48]), (&[40, 80], [32, 96])] {
            for (n, app, image) in [(&with_image, &[][..], &kept[..]), (&without, &kept, &[])] {
                log.record(n, 0, false, sizes);
                let stored = &log.entries[0].n;
                assert_eq!(widths(&stored.app_icon), app, "app icon at {sizes:?}");
                assert_eq!(widths(&stored.image), image, "image at {sizes:?}");
                assert!(
                    stored.action_icons.is_empty(),
                    "a row draws no buttons' icons"
                );
            }
        }
    }

    #[test]
    fn a_replied_entry_keeps_its_mark_once_closed_until_replaced() {
        let mut log = Log::default();
        log.record(&note(1), 0, false, &[16]);
        log.record(&note(2), 0, false, &[16]);
        log.mark_replied(1);
        log.close(1);
        let e = log.get(1).unwrap();
        assert!(e.replied && !e.open);
        assert!(!log.get(2).unwrap().replied);
        log.record(&note(1), 1, false, &[16]);
        assert!(
            !log.get(1).unwrap().replied,
            "a new message under the same id"
        );
    }

    #[test]
    fn dnd_lets_only_critical_balloons_through() {
        let mut log = Log::default();
        let mut crit = note(1);
        crit.urgency = Urgency::Critical;
        let none = Suppress::default();
        assert!(shows_balloon(&note(2), none, true));
        let each = [
            Suppress {
                manual: true,
                ..none
            },
            Suppress {
                fullscreen_focus: true,
                ..none
            },
            Suppress {
                sharing: true,
                ..none
            },
            Suppress {
                scheduled: true,
                ..none
            },
        ];
        for s in each {
            assert!(
                !shows_balloon(&note(2), s, true),
                "{s:?} holds a normal balloon back"
            );
            assert!(
                shows_balloon(&crit, s, true),
                "{s:?} lets a critical one through"
            );
        }
        log.dnd = true;
        assert!(log.bell_shown(), "the bell shows for DND alone");
    }

    #[test]
    fn only_the_automatic_conditions_hold_a_balloon_for_later() {
        let none = Suppress::default();
        let full = Suppress {
            fullscreen_focus: true,
            ..none
        };
        assert!(full.holds(&note(1), true));
        assert!(!none.holds(&note(1), true), "nothing to wait for");
        assert!(
            !Suppress {
                manual: true,
                ..full
            }
            .holds(&note(1), true),
            "by hand: history only"
        );
        let mut transient = note(2);
        transient.transient = true;
        assert!(!full.holds(&transient, true));
        let mut crit = note(3);
        crit.urgency = Urgency::Critical;
        assert!(!full.holds(&crit, true), "it shows at once");
    }

    #[test]
    fn a_program_with_balloons_off_shows_only_critical_ones_and_never_waits() {
        let mut crit = note(1);
        crit.urgency = Urgency::Critical;
        let none = Suppress::default();
        let full = Suppress {
            fullscreen_focus: true,
            ..none
        };
        for s in [none, full] {
            assert!(!shows_balloon(&note(2), s, false), "{s:?}");
            assert!(shows_balloon(&crit, s, false), "{s:?} critical still shows");
            assert!(!s.holds(&note(2), false), "{s:?} history only");
        }
    }

    #[test]
    fn the_hold_replaces_by_id_caps_and_releases_what_is_still_open() {
        let mut log = Log::default();
        for id in 1..=(MAX_HELD as u32 + 2) {
            log.record(&note(id), 0, false, &[16]);
            log.hold(note(id));
        }
        let ids = |log: &Log| log.held.iter().map(|n| n.id).collect::<Vec<_>>();
        assert_eq!(
            ids(&log),
            (3..=MAX_HELD as u32 + 2).collect::<Vec<_>>(),
            "oldest went"
        );
        let mut again = note(5);
        again.summary = "again".into();
        log.hold(again);
        assert_eq!(log.held.len(), MAX_HELD, "a replace takes its slot");
        assert_eq!(log.held[2].summary, "again");
        log.unhold(4);
        log.close(6);
        let out: Vec<u32> = log.release().iter().map(|n| n.id).collect();
        assert_eq!(out, [3, 5, 7, 8, 9, 10], "closed and unheld ones stay back");
        assert!(log.held.is_empty());
    }

    #[test]
    fn notes_held_before_go_ahead_and_the_oldest_falls_off() {
        let mut log = Log::default();
        let newer = 10..10 + MAX_HELD as u32 - 1;
        for id in newer.clone() {
            log.hold(note(id));
        }
        log.hold_before(vec![note(1), note(2), note(12)]);
        let ids: Vec<u32> = log.held.iter().map(|n| n.id).collect();
        let mut want = vec![2, 12];
        want.extend(newer.filter(|&id| id != 12));
        assert_eq!(
            ids, want,
            "1 went first; the newer 12 takes the older one's place"
        );
    }

    #[test]
    fn actions_run_only_while_open_and_the_sender_is_there() {
        let mut log = Log::default();
        let mut n = note(1);
        n.sender = ":1.7".into();
        n.actions = vec![
            ("default".into(), String::new()),
            ("open".into(), "Open".into()),
        ];
        log.record(&n, 0, false, &[16]);
        assert!(log.get(1).unwrap().can_invoke("open"));
        assert!(!log.get(1).unwrap().can_invoke("reply"));
        log.sender_gone(":1.8");
        assert!(log.get(1).unwrap().can_invoke("open"));
        log.sender_gone(":1.7");
        assert!(!log.get(1).unwrap().can_invoke("open"));
        let mut log = Log::default();
        log.record(&n, 0, false, &[16]);
        log.close(1);
        assert!(!log.get(1).unwrap().can_invoke("default"));
    }
}
