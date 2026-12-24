//! Snap groups across a restart. A restored window in no tab group takes the free slot saved with
//! its app and title, else its app's first free one, unless its title is one of its app's windows
//! saved outside any group. One that took a slot by order alone trades it for the one its title
//! names once it has that title. It stays unsnapped when the monitor is gone.

use crate::outputset::MonitorId;
use crate::session::{SavedApp, TitleMark};
use reprisekit::snaplayouts::ZoneLayout;
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedSnap {
    /// Of the output it was on.
    pub monitor: MonitorId,
    pub desktop: usize,
    /// Its layout (`ZoneLayout`).
    pub columns: bool,
    pub bands: Vec<(f64, u32)>,
    pub members: Vec<SavedZone>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedZone {
    pub zone: usize,
    pub app: String,
    /// Of its window's title.
    #[serde(default)]
    pub mark: TitleMark,
}

impl SavedSnap {
    pub fn layout(&self) -> ZoneLayout {
        ZoneLayout {
            columns: self.columns,
            bands: self.bands.clone(),
        }
    }
}

/// Leaves out members of apps not in `saved`, and groups left with none.
pub fn pick_snaps(groups: &[SavedSnap], saved: &[SavedApp]) -> Vec<SavedSnap> {
    let keep = |a: &str| saved.iter().any(|s| s.app_id == a);
    (groups.iter())
        .map(|g| SavedSnap {
            members: (g.members.iter())
                .filter(|m| keep(&m.app))
                .cloned()
                .collect(),
            ..g.clone()
        })
        .filter(|g| !g.members.is_empty())
        .collect()
}

/// For the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matched {
    Title,
    Order,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resnap<T> {
    pub monitor: MonitorId,
    pub desktop: usize,
    pub layout: ZoneLayout,
    pub zone: usize,
    /// A member already back, whose group it joins.
    pub with: Option<T>,
    pub matched: Matched,
}

#[derive(Debug)]
struct Slot<T> {
    zone: usize,
    app: String,
    mark: TitleMark,
    window: Option<T>,
    /// When `window` took it by order alone, while its title may still move it.
    guessed: Option<Instant>,
    /// Its window closed: it stays empty.
    gone: bool,
}

#[derive(Debug)]
struct Group<T> {
    monitor: MonitorId,
    desktop: usize,
    layout: ZoneLayout,
    slots: Vec<Slot<T>>,
}

#[derive(Debug)]
pub struct PendingSnaps<T> {
    groups: Vec<Group<T>>,
    /// Restored apps' titled windows outside every group, as (app id, title mark).
    loose: Vec<(String, TitleMark)>,
    until: Option<Instant>,
}

impl<T> Default for PendingSnaps<T> {
    fn default() -> Self {
        PendingSnaps {
            groups: Vec::new(),
            loose: Vec::new(),
            until: None,
        }
    }
}

impl<T: Copy + Eq> PendingSnaps<T> {
    pub fn new(snaps: &[SavedSnap], apps: &[SavedApp], now: Instant) -> PendingSnaps<T> {
        let groups: Vec<Group<T>> = (snaps.iter())
            .map(|g| Group {
                monitor: g.monitor.clone(),
                desktop: g.desktop,
                layout: g.layout(),
                slots: (g.members.iter())
                    .map(|m| Slot {
                        zone: m.zone,
                        app: m.app.clone(),
                        mark: m.mark,
                        window: None,
                        guessed: None,
                        gone: false,
                    })
                    .collect(),
            })
            .collect();
        let snapped = |a: &str, m: TitleMark| {
            (groups.iter().flat_map(|g| &g.slots)).any(|s| s.app == a && s.mark == m)
        };
        let loose = (apps.iter())
            .flat_map(|a| a.loose().map(|m| (a.app_id.clone(), m)))
            .filter(|(a, m)| !m.is_empty() && !snapped(a, *m))
            .collect();
        PendingSnaps {
            groups,
            loose,
            until: Some(now + crate::session::DESKTOP_WINDOW),
        }
    }

    fn open(&self, now: Instant) -> bool {
        self.until.is_some_and(|u| now <= u)
    }

    fn free(&self) -> impl Iterator<Item = (usize, usize, &Slot<T>)> {
        (self.groups.iter().enumerate()).flat_map(|(g, r)| {
            (r.slots.iter().enumerate())
                .filter(|(_, s)| s.window.is_none() && !s.gone)
                .map(move |(i, s)| (g, i, s))
        })
    }

    fn slot_for(
        &self,
        app: &str,
        mark: TitleMark,
        now: Instant,
    ) -> Option<(usize, usize, Matched)> {
        if !self.open(now) {
            return None;
        }
        let titled = (!mark.is_empty())
            .then(|| self.free().find(|(_, _, s)| s.app == app && s.mark == mark))
            .flatten();
        if let Some((g, i, _)) = titled {
            return Some((g, i, Matched::Title));
        }
        if self.loose.iter().any(|(a, m)| a == app && *m == mark) {
            return None;
        }
        let (g, i, _) = self.free().find(|(_, _, s)| s.app == app)?;
        Some((g, i, Matched::Order))
    }

    /// The desktop and monitor the next window of `app` with title mark `mark` goes back to.
    pub fn place(&self, app: &str, mark: TitleMark, now: Instant) -> Option<(usize, &MonitorId)> {
        let (g, _, _) = self.slot_for(app, mark, now)?;
        let g = &self.groups[g];
        Some((g.desktop, &g.monitor))
    }

    /// Window `w` of `app` with title mark `mark` has mapped: the slot it takes, if any.
    pub fn claim(&mut self, app: &str, mark: TitleMark, w: T, now: Instant) -> Option<Resnap<T>> {
        let (g, i, matched) = self.slot_for(app, mark, now)?;
        let slot = &mut self.groups[g].slots[i];
        slot.window = Some(w);
        slot.guessed = (matched == Matched::Order).then_some(now);
        self.placing(w)
    }

    fn holding(&self, w: T) -> Option<(usize, usize)> {
        self.groups.iter().enumerate().find_map(|(g, r)| {
            let i = r.slots.iter().position(|s| s.window == Some(w))?;
            Some((g, i))
        })
    }

    /// Where `w` goes back to, when it holds a slot.
    pub fn placing(&self, w: T) -> Option<Resnap<T>> {
        let (g, i) = self.holding(w)?;
        let group = &self.groups[g];
        let with = (group.slots.iter())
            .enumerate()
            .find_map(|(j, s)| s.window.filter(|_| j != i));
        let slot = &group.slots[i];
        Some(Resnap {
            monitor: group.monitor.clone(),
            desktop: group.desktop,
            layout: group.layout.clone(),
            zone: slot.zone,
            with,
            matched: match slot.guessed {
                Some(_) => Matched::Order,
                None => Matched::Title,
            },
        })
    }

    /// The windows in a slot by a guess a title may still move.
    pub fn guessed(&self) -> impl Iterator<Item = T> {
        (self.groups.iter().flat_map(|g| &g.slots))
            .filter(|s| s.guessed.is_some())
            .filter_map(|s| s.window)
    }

    /// `w` stays in the slot it holds.
    pub fn stays(&mut self, w: T) {
        if let Some((g, i)) = self.holding(w) {
            self.groups[g].slots[i].guessed = None;
        }
    }

    /// The windows to place again ([`PendingSnaps::placing`]), also one put out of its slot.
    /// `outside`: `w`, when in no slot, stands elsewhere by a guess still settling.
    pub fn retitle(
        &mut self,
        app: &str,
        mark: TitleMark,
        w: T,
        outside: bool,
        now: Instant,
    ) -> Vec<T> {
        use crate::session::settling;
        let from = self.holding(w);
        let guess = match from {
            Some((g, i)) => settling(self.groups[g].slots[i].guessed, now),
            None => outside,
        };
        if mark.is_empty() || !guess {
            return Vec::new();
        }
        if let Some((g, i)) = from
            && self.groups[g].slots[i].mark == mark
        {
            self.groups[g].slots[i].guessed = None;
            return Vec::new();
        }
        let named = |s: &Slot<T>| {
            let free = s.window.is_none() && !s.gone || settling(s.guessed, now);
            s.app == app && s.mark == mark && free
        };
        let to = (self.groups.iter().enumerate())
            .find_map(|(h, r)| Some((h, r.slots.iter().position(named)?)));
        let mut moved = vec![w];
        if let Some((h, j)) = to {
            let there = &mut self.groups[h].slots[j];
            let out = (there.window.replace(w), there.guessed.take());
            if let Some((g, i)) = from {
                let left = &mut self.groups[g].slots[i];
                (left.window, left.guessed) = out;
            }
            moved.extend(out.0);
        } else if let Some((g, i)) = from
            && self.loose.iter().any(|(a, m)| a == app && *m == mark)
        {
            let left = &mut self.groups[g].slots[i];
            (left.window, left.guessed) = (None, None);
        } else {
            return Vec::new();
        }
        moved
    }

    /// The groups still short of a window of one of the apps `out` names, with the window in each
    /// zone.
    pub fn short(&self, out: impl Fn(&str) -> bool) -> Vec<(SavedSnap, Vec<Option<T>>)> {
        let waits = |s: &&Slot<T>| s.window.is_none() && !s.gone && out(&s.app);
        (self.groups.iter())
            .filter(|g| g.slots.iter().any(|s| waits(&s)))
            .map(|g| {
                let slots = || g.slots.iter().filter(|s| !s.gone);
                let saved = SavedSnap {
                    monitor: g.monitor.clone(),
                    desktop: g.desktop,
                    columns: g.layout.columns,
                    bands: g.layout.bands.clone(),
                    members: (slots())
                        .map(|s| SavedZone {
                            zone: s.zone,
                            app: s.app.clone(),
                            mark: s.mark,
                        })
                        .collect(),
                };
                (saved, slots().map(|s| s.window).collect())
            })
            .collect()
    }

    /// Its slot stays empty for good.
    pub fn forget(&mut self, w: T) {
        for s in self.groups.iter_mut().flat_map(|g| &mut g.slots) {
            if s.window == Some(w) {
                s.window = None;
                s.gone = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(title: &str) -> TitleMark {
        TitleMark::of(title, "7".to_string().into())
    }

    fn zone(zone: usize, app: &str, title: &str) -> SavedZone {
        SavedZone {
            zone,
            app: app.into(),
            mark: mark(title),
        }
    }

    fn pair(members: Vec<SavedZone>) -> SavedSnap {
        SavedSnap {
            monitor: "Dell|U2720Q|1".into(),
            desktop: 1,
            columns: true,
            bands: vec![(1.0, 1), (1.0, 1)],
            members,
        }
    }

    fn app(id: &str, loose: &[&str]) -> SavedApp {
        SavedApp {
            app_id: id.into(),
            entry: format!("{id}.desktop"),
            desktop: 0,
            windows: (loose.iter())
                .map(|t| crate::session::SavedWindow {
                    mark: mark(t),
                    ..Default::default()
                })
                .collect(),
        }
    }

    #[test]
    fn pick_snaps_leaves_out_unsaved_apps_and_emptied_groups() {
        let saved = [app("foot", &[])];
        let groups = [
            pair(vec![zone(0, "foot", "a"), zone(1, "gimp", "b")]),
            pair(vec![zone(0, "gimp", "c")]),
        ];
        assert_eq!(
            pick_snaps(&groups, &saved),
            [pair(vec![zone(0, "foot", "a")])]
        );
    }

    #[test]
    fn a_window_takes_the_slot_saved_with_its_title_first() {
        let t = Instant::now();
        let saved = [pair(vec![
            zone(0, "foot", "left"),
            zone(1, "foot", "right"),
        ])];
        let mut p = PendingSnaps::new(&saved, &[app("foot", &["left", "right"])], t);
        let r = p
            .claim("foot", mark("right"), 1, t)
            .expect("the right slot");
        assert_eq!((r.zone, r.with, r.matched), (1, None, Matched::Title));
        assert_eq!((r.desktop, r.monitor.0.as_str()), (1, "Dell|U2720Q|1"));
        let l = p
            .claim("foot", mark(""), 2, t)
            .expect("the left slot by order");
        assert_eq!((l.zone, l.with, l.matched), (0, Some(1), Matched::Order));
        assert_eq!(p.claim("foot", mark(""), 3, t), None, "both slots are full");
    }

    #[test]
    fn a_window_guessed_into_a_slot_moves_to_the_one_its_title_names() {
        let t = Instant::now();
        let saved = [pair(vec![
            zone(0, "foot", "left"),
            zone(1, "foot", "right"),
        ])];
        let apps = [app("foot", &["left", "right", "notes"])];
        let zone_of = |p: &PendingSnaps<u32>, w| p.placing(w).map(|r| r.zone);
        let guess = || {
            let mut p = PendingSnaps::new(&saved, &apps, t);
            p.claim("foot", mark("~"), 1, t);
            p.claim("foot", mark("~"), 2, t);
            p
        };
        let mut p = guess();
        assert_eq!(p.retitle("foot", mark("other"), 1, false, t), [0; 0]);
        assert_eq!(p.retitle("foot", mark("right"), 1, false, t), [1, 2]);
        assert_eq!((zone_of(&p, 1), zone_of(&p, 2)), (Some(1), Some(0)));
        assert_eq!(p.retitle("foot", mark("left"), 2, false, t), [0; 0]);
        assert_eq!(
            p.retitle("foot", mark("right"), 2, false, t),
            [0; 0],
            "a window its title named stays"
        );

        let mut p = guess();
        assert_eq!(p.retitle("foot", mark("notes"), 1, false, t), [1]);
        assert_eq!(zone_of(&p, 1), None, "the title of one outside the group");
        assert_eq!(p.retitle("foot", mark("left"), 3, false, t), [0; 0]);
        assert_eq!(p.retitle("foot", mark("left"), 3, true, t), [3]);
        assert_eq!(zone_of(&p, 3), Some(0), "the zone left free");

        let mut p = guess();
        assert_eq!(p.retitle("foot", mark("left"), 3, true, t), [3, 1]);
        assert_eq!((zone_of(&p, 3), zone_of(&p, 1)), (Some(0), None));

        let mut p = guess();
        p.stays(2);
        assert_eq!(p.retitle("foot", mark("right"), 1, false, t), [0; 0]);
        let late = t + std::time::Duration::from_secs(11);
        assert_eq!(
            guess().retitle("foot", mark("right"), 1, false, late),
            [0; 0]
        );
    }

    #[test]
    fn a_window_titled_as_one_outside_the_groups_takes_no_slot() {
        let t = Instant::now();
        let saved = [pair(vec![zone(0, "ed", "a.txt")])];
        let mut p = PendingSnaps::new(&saved, &[app("ed", &["a.txt", "notes.txt"])], t);
        assert_eq!(p.place("ed", mark("notes.txt"), t), None);
        assert_eq!(p.claim("ed", mark("notes.txt"), 1, t), None);
        assert_eq!(
            p.claim("other", mark(""), 2, t),
            None,
            "an app with no slot"
        );
        assert!(p.claim("ed", mark("untitled"), 3, t).is_some());
    }

    #[test]
    fn a_lone_window_saved_without_a_title_still_takes_its_slot_untitled() {
        let t = Instant::now();
        let saved = [pair(vec![zone(0, "ed", "a.txt"), zone(1, "foot", "~")])];
        let mut p = PendingSnaps::new(&saved, &[app("ed", &[""]), app("foot", &[""])], t);
        assert!(p.claim("ed", mark(""), 1, t).is_some());
    }

    #[test]
    fn a_closed_windows_slot_stays_empty_and_the_wait_ends() {
        let t = Instant::now();
        let saved = [pair(vec![zone(0, "foot", ""), zone(1, "foot", "")])];
        let mut p = PendingSnaps::new(&saved, &[], t);
        p.claim("foot", mark(""), 1, t);
        p.forget(1);
        let r = p.claim("foot", mark(""), 2, t).expect("the second slot");
        assert_eq!((r.zone, r.with), (1, None), "the first is gone");
        assert_eq!(p.claim("foot", mark(""), 3, t), None);
        let mut p = PendingSnaps::<u32>::new(&saved, &[], t);
        let late = t + crate::session::DESKTOP_WINDOW + std::time::Duration::from_secs(1);
        assert_eq!(p.claim("foot", mark(""), 1, late), None);
    }
}
