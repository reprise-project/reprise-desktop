//! Which audio devices count as connecting, and the defaults `[sounds] on_connect` gives them.
//!
//! A device is a card (`Audio/Device`), told apart by `object.serial`, so one that drops and comes
//! back connects again; setting the same default twice changes nothing, so there is no debounce. A
//! card whose profile was `off` connects when it turns on by itself (a monitor plugged into an HDMI
//! port), not when the sheet's Enable or a waking screen turned it on. A switch between two live
//! profiles is no connect, and nodes without a card never are. During the first [`SETTLING`] of a
//! `pw-dump` run every card counts as already there: the session is starting or PipeWire restarted.
//!
//! A connected card's first sink becomes the default output once it appears, within [`WAIT`]; with
//! `PlaybackAndRecording` its first source becomes the default input. With `Playback`, a default
//! input WirePlumber moves onto the connected card's source is put back, so nothing records from a
//! Bluetooth headset and it stays on its playback profile.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, Instant};

use repriseconf::config::OnConnect;

use crate::pipewire::{Device, Direction, Snapshot};

/// How long after a `pw-dump` run starts the cards it reports count as already there.
pub const SETTLING: Duration = Duration::from_secs(5);
/// How long a connected card's nodes have to appear.
pub const WAIT: Duration = Duration::from_secs(10);

/// The connectors with a monitor on them, also a dark one, and each monitor's EDID.
pub type Screens = BTreeSet<(OsString, Vec<u8>)>;

/// `class` is `/sys/class/drm`.
pub fn screens(class: &Path) -> Screens {
    let connectors = std::fs::read_dir(class).into_iter().flatten().flatten();
    connectors
        .filter(|c| {
            std::fs::read(c.path().join("status")).is_ok_and(|s| s.trim_ascii() == b"connected")
        })
        .map(|c| (c.file_name(), std::fs::read(c.path().join("edid")).unwrap_or_default()))
        .collect()
}

#[derive(Debug)]
struct Seen {
    serial: Option<u64>,
    off: bool,
    /// Those there as the card turned off; empty for one that was off from the start.
    screens: Screens,
}

#[derive(Debug)]
struct Arrival {
    card: u32,
    serial: Option<u64>,
    at: Instant,
    /// Before the card came, which `Playback` keeps.
    input: Option<String>,
    output_set: bool,
    input_set: bool,
}

/// `name` is a `node.name`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetDefault {
    pub direction: Direction,
    pub name: String,
}

#[derive(Debug, Default)]
pub struct Arrivals {
    /// The `pw-dump` run and when its first snapshot came.
    run: Option<(u32, Instant)>,
    cards: BTreeMap<u32, Seen>,
    input: Option<String>,
    arrivals: Vec<Arrival>,
    /// Cards the sheet is switching on.
    asked: BTreeSet<u32>,
}

impl Arrivals {
    pub fn asked(&mut self, id: u32) {
        self.asked.insert(id);
    }

    /// Returns the defaults to set for `choice`.
    pub fn update(
        &mut self,
        snap: &Snapshot,
        run: u32,
        choice: OnConnect,
        screens: &Screens,
        now: Instant,
    ) -> Vec<SetDefault> {
        if self.run.is_none_or(|(r, _)| r != run) {
            self.run = Some((run, now));
            self.arrivals.clear();
        }
        let settled = self.run.is_some_and(|(_, at)| now >= at + SETTLING);
        for c in &snap.cards {
            let before = self.cards.get(&c.id).filter(|s| s.serial == c.serial);
            let was_off = before.filter(|s| s.off && !c.off);
            let asked = was_off.is_some() && self.asked.remove(&c.id);
            let woke = c.screen && was_off.is_some_and(|s| screens.is_subset(&s.screens));
            let connected = before.is_none() || was_off.is_some() && !asked && !woke;
            let waiting = (self.arrivals.iter()).any(|a| a.card == c.id && a.serial == c.serial);
            if settled && connected && !waiting {
                self.arrivals.push(Arrival {
                    card: c.id,
                    serial: c.serial,
                    at: now,
                    input: self.input.clone(),
                    output_set: false,
                    input_set: false,
                });
            }
        }
        self.asked.retain(|id| snap.cards.iter().any(|c| c.id == *id && c.off));
        self.arrivals.retain(|a| {
            now < a.at + WAIT && (snap.cards.iter()).any(|c| c.id == a.card && c.serial == a.serial)
        });
        self.cards = (snap.cards.iter())
            .map(|c| {
                let screens = match self.cards.remove(&c.id).filter(|s| s.serial == c.serial) {
                    Some(s) if s.off => s.screens,
                    Some(_) => screens.clone(),
                    None => Screens::new(),
                };
                (c.id, Seen { serial: c.serial, off: c.off, screens })
            })
            .collect();
        self.input.clone_from(&snap.default_source);

        let mut out = Vec::new();
        if choice == OnConnect::Keep {
            self.arrivals.clear();
            return out;
        }
        for a in &mut self.arrivals {
            if !a.output_set
                && let Some(d) = of_card(&snap.sinks, a.card)
            {
                out.push(set(Direction::Output, d));
                a.output_set = true;
            }
            if a.input_set {
                continue;
            }
            let Some(d) = of_card(&snap.sources, a.card) else {
                continue;
            };
            match choice {
                OnConnect::PlaybackAndRecording => {
                    out.push(set(Direction::Input, d));
                    a.input_set = true;
                }
                OnConnect::Playback => {
                    let moved_here = snap.default_source.as_deref() == Some(&d.name)
                        && snap.configured_source.as_deref() != Some(&d.name);
                    let back = (a.input.as_deref())
                        .filter(|n| *n != d.name)
                        .and_then(|n| snap.sources.iter().find(|s| s.name == n));
                    if moved_here && let Some(back) = back {
                        out.push(set(Direction::Input, back));
                        a.input_set = true;
                    }
                }
                OnConnect::Keep => {}
            }
        }
        out
    }
}

fn of_card(list: &[Device], card: u32) -> Option<&Device> {
    list.iter().find(|d| d.card == Some(card))
}

fn set(direction: Direction, d: &Device) -> SetDefault {
    SetDefault { direction, name: d.name.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipewire::Card;

    const NONE: &Screens = &Screens::new();

    fn dev(id: u32, name: &str, card: Option<u32>) -> Device {
        Device {
            id,
            name: name.into(),
            serial: Some(id.into()),
            label: name.into(),
            volume: 0.5,
            mute: false,
            card,
            channels: Default::default(),
            route: None,
        }
    }

    fn card(id: u32, serial: u64, off: bool) -> Card {
        Card {
            id,
            serial: Some(serial),
            label: format!("card {id}"),
            off,
            screen: false,
            sinks: true,
            sources: true,
            off_index: Some(0),
            best: Some(1),
        }
    }

    fn start() -> Snapshot {
        Snapshot {
            sinks: vec![dev(50, "null", None), dev(51, "speaker", Some(40))],
            sources: vec![dev(60, "mic", Some(40))],
            default_sink: Some("speaker".into()),
            default_source: Some("mic".into()),
            configured_sink: Some("speaker".into()),
            configured_source: None,
            cards: vec![card(40, 400, false)],
            apps: Vec::new(),
        }
    }

    fn headset(serial: u64, mic: bool) -> Snapshot {
        let mut s = start();
        s.cards.push(card(41, serial, false));
        s.sinks.push(dev(70, "headset_out", Some(41)));
        if mic {
            s.sources.push(dev(71, "headset_in", Some(41)));
        }
        s
    }

    fn names(sets: &[SetDefault]) -> Vec<&str> {
        sets.iter().map(|s| s.name.as_str()).collect()
    }

    fn settled(t0: Instant) -> Arrivals {
        let mut a = Arrivals::default();
        assert!(a.update(&start(), 1, OnConnect::Playback, NONE, t0).is_empty());
        a
    }

    fn later(t0: Instant, secs: u64) -> Instant {
        t0 + SETTLING + Duration::from_secs(secs)
    }

    #[test]
    fn a_new_card_takes_playback_and_leaves_the_input() {
        let t0 = Instant::now();
        let mut a = settled(t0);
        let sets = a.update(&headset(410, true), 1, OnConnect::Playback, NONE, later(t0, 0));
        assert_eq!(sets, [SetDefault { direction: Direction::Output, name: "headset_out".into() }]);
    }

    #[test]
    fn playback_and_recording_also_takes_the_input() {
        let t0 = Instant::now();
        let mut a = settled(t0);
        let choice = OnConnect::PlaybackAndRecording;
        let sets = a.update(&headset(410, true), 1, choice, NONE, later(t0, 0));
        assert_eq!(names(&sets), ["headset_out", "headset_in"]);
    }

    #[test]
    fn keep_sets_nothing() {
        let t0 = Instant::now();
        let mut a = settled(t0);
        let sets = a.update(&headset(410, true), 1, OnConnect::Keep, NONE, later(t0, 0));
        assert!(sets.is_empty());
    }

    #[test]
    fn the_nodes_may_come_after_the_card() {
        let t0 = Instant::now();
        let mut a = settled(t0);
        let mut bare = start();
        bare.cards.push(card(41, 410, false));
        let choice = OnConnect::PlaybackAndRecording;
        assert!(a.update(&bare, 1, choice, NONE, later(t0, 0)).is_empty());
        let out_only = {
            let mut s = bare.clone();
            s.sinks.push(dev(70, "headset_out", Some(41)));
            s
        };
        let sets = a.update(&out_only, 1, choice, NONE, later(t0, 1));
        assert_eq!(names(&sets), ["headset_out"]);
        let sets = a.update(&headset(410, true), 1, choice, NONE, later(t0, 2));
        assert_eq!(names(&sets), ["headset_in"], "the output is set once");
        assert!(a.update(&headset(410, true), 1, choice, NONE, later(t0, 3)).is_empty());
    }

    #[test]
    fn nodes_that_come_too_late_are_left_alone() {
        let t0 = Instant::now();
        let mut a = settled(t0);
        let mut bare = start();
        bare.cards.push(card(41, 410, false));
        a.update(&bare, 1, OnConnect::Playback, NONE, later(t0, 0));
        let late = later(t0, WAIT.as_secs());
        assert!(a.update(&headset(410, true), 1, OnConnect::Playback, NONE, late).is_empty());
    }

    #[test]
    fn cards_there_while_the_run_settles_are_not_new() {
        let t0 = Instant::now();
        let mut a = Arrivals::default();
        assert!(a.update(&start(), 1, OnConnect::Playback, NONE, t0).is_empty());
        let early = t0 + SETTLING - Duration::from_millis(1);
        assert!(a.update(&headset(410, true), 1, OnConnect::Playback, NONE, early).is_empty());
        assert!(
            a.update(&headset(410, true), 1, OnConnect::Playback, NONE, later(t0, 0)).is_empty()
        );
    }

    #[test]
    fn a_restarted_pipewire_reports_its_cards_again_without_a_connect() {
        let t0 = Instant::now();
        let mut a = settled(t0);
        a.update(&headset(410, false), 1, OnConnect::Playback, NONE, later(t0, 0));
        let mut again = headset(900, false);
        again.cards[0].serial = Some(901);
        let t1 = later(t0, 60);
        assert!(a.update(&again, 2, OnConnect::Playback, NONE, t1).is_empty());
        let t2 = t1 + SETTLING;
        assert!(a.update(&again, 2, OnConnect::Playback, NONE, t2).is_empty());
    }

    #[test]
    fn a_card_that_drops_and_comes_back_connects_again() {
        let t0 = Instant::now();
        let mut a = settled(t0);
        let choice = OnConnect::Playback;
        a.update(&headset(410, false), 1, choice, NONE, later(t0, 0));
        a.update(&start(), 1, choice, NONE, later(t0, 1));
        let sets = a.update(&headset(420, false), 1, choice, NONE, later(t0, 2));
        assert_eq!(names(&sets), ["headset_out"]);
        let sets = a.update(&headset(430, false), 1, choice, NONE, later(t0, 3));
        assert_eq!(
            names(&sets),
            ["headset_out"],
            "a drop shorter than one snapshot still shows as a new serial"
        );
    }

    #[test]
    fn a_profile_switch_is_not_a_connect() {
        let t0 = Instant::now();
        let mut a = settled(t0);
        let mut hfp = start();
        hfp.sinks[1] = dev(52, "speaker_hdmi", Some(40));
        assert!(a.update(&hfp, 1, OnConnect::Playback, NONE, later(t0, 0)).is_empty());
        let mut gap = start();
        gap.sinks.truncate(1);
        gap.sources.clear();
        assert!(a.update(&gap, 1, OnConnect::Playback, NONE, later(t0, 1)).is_empty());
        assert!(a.update(&start(), 1, OnConnect::Playback, NONE, later(t0, 2)).is_empty());
    }

    #[test]
    fn a_card_turning_on_by_itself_connects_but_not_one_the_sheet_enabled() {
        let t0 = Instant::now();
        let mut off = start();
        off.cards.push(card(41, 410, true));
        let mut a = Arrivals::default();
        a.update(&off, 1, OnConnect::Playback, NONE, t0);
        let sets = a.update(&headset(410, false), 1, OnConnect::Playback, NONE, later(t0, 0));
        assert_eq!(names(&sets), ["headset_out"], "a monitor plugged into HDMI");

        let mut a = Arrivals::default();
        a.update(&off, 1, OnConnect::Playback, NONE, t0);
        a.asked(41);
        let sets = a.update(&headset(410, false), 1, OnConnect::Playback, NONE, later(t0, 0));
        assert!(sets.is_empty());
    }

    #[test]
    fn a_monitor_that_was_only_dark_does_not_connect() {
        let t0 = Instant::now();
        let choice = OnConnect::Playback;
        let left = ("card1-DP-1", "left");
        let right = ("card1-DP-2", "right");
        for (screen, dark, lit, takes) in [
            (true, &[left][..], &[left][..], false),
            (true, &[left, right], &[left], false),
            (true, &[], &[left], true),
            (true, &[right], &[left, right], true),
            (true, &[left], &[("card1-DP-1", "another monitor")], true),
            (false, &[left], &[left], true),
        ] {
            let there = |list: &[(&str, &str)]| -> Screens {
                list.iter().map(|&(c, edid)| (c.into(), edid.into())).collect()
            };
            let mut on = headset(410, false);
            on.cards[1].screen = screen;
            let mut off = start();
            off.cards.push(card(41, 410, true));
            let mut a = Arrivals::default();
            a.update(&on, 1, choice, &there(&[left, right]), t0);
            a.update(&off, 1, choice, &there(dark), later(t0, 0));
            a.update(&off, 1, choice, &there(lit), later(t0, 1));
            let sets = a.update(&on, 1, choice, &there(lit), later(t0, 2));
            assert_eq!(!sets.is_empty(), takes, "{screen} {dark:?} {lit:?}");
        }
    }

    #[test]
    fn a_connector_without_a_monitor_is_no_screen() {
        let class = tempfile::tempdir().unwrap();
        for (name, status) in [("card1-DP-1", "connected\n"), ("card1-DP-2", "disconnected\n")] {
            std::fs::create_dir(class.path().join(name)).unwrap();
            std::fs::write(class.path().join(name).join("status"), status).unwrap();
            std::fs::write(class.path().join(name).join("edid"), "edid").unwrap();
        }
        assert_eq!(screens(class.path()), Screens::from([("card1-DP-1".into(), "edid".into())]));
    }

    #[test]
    fn a_node_without_a_card_never_connects() {
        let t0 = Instant::now();
        let mut a = settled(t0);
        let mut null = start();
        null.sinks.push(dev(80, "virtual", None));
        null.sources.push(dev(81, "loopback", None));
        let choice = OnConnect::PlaybackAndRecording;
        assert!(a.update(&null, 1, choice, NONE, later(t0, 0)).is_empty());
    }

    #[test]
    fn playback_puts_back_an_input_wireplumber_moved_to_the_headset() {
        let t0 = Instant::now();
        let mut a = settled(t0);
        let sets = a.update(&headset(410, true), 1, OnConnect::Playback, NONE, later(t0, 0));
        assert_eq!(names(&sets), ["headset_out"]);
        let mut moved = headset(410, true);
        moved.default_source = Some("headset_in".into());
        let sets = a.update(&moved, 1, OnConnect::Playback, NONE, later(t0, 1));
        assert_eq!(sets, [SetDefault { direction: Direction::Input, name: "mic".into() }]);
        assert!(a.update(&moved, 1, OnConnect::Playback, NONE, later(t0, 2)).is_empty());
    }

    #[test]
    fn playback_leaves_an_input_picked_with_set_default() {
        let t0 = Instant::now();
        let mut a = settled(t0);
        a.update(&headset(410, true), 1, OnConnect::Playback, NONE, later(t0, 0));
        let mut picked = headset(410, true);
        picked.default_source = Some("headset_in".into());
        picked.configured_source = Some("headset_in".into());
        assert!(a.update(&picked, 1, OnConnect::Playback, NONE, later(t0, 1)).is_empty());
    }
}
