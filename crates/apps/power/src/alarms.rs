//! The battery alarms as an edge detector: each fires once as the charge falls to its line, and
//! re-arms when the battery charges or climbs `REARM_MARGIN` points above it, the critical one also
//! when a charger comes and goes. [`Saver`] is on from the low line until the low alarm would
//! re-arm.

use crate::upower::{Power, State};

/// In points; UPower's percentage bounces one as the load changes.
const REARM_MARGIN: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alarm {
    Low(u8),
    Critical(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alarms {
    low_armed: bool,
    critical_armed: bool,
    /// As last fed.
    on_battery: bool,
    /// The charger came and UPower still says that the battery empties, as it does for some seconds.
    plugged: bool,
}

impl Default for Alarms {
    fn default() -> Self {
        Alarms { low_armed: true, critical_armed: true, on_battery: false, plugged: false }
    }
}

impl Alarms {
    /// `low` and `critical` are percents, 0 for an alarm that is off. Critical wins when both would
    /// fire.
    pub fn feed(&mut self, p: &Power, low: u32, critical: u32) -> Option<Alarm> {
        let was = std::mem::replace(&mut self.on_battery, p.on_battery);
        let Some(b) = p.discharging() else {
            *self = Alarms { on_battery: p.on_battery, ..Alarms::default() };
            return None;
        };
        // A pulled plug shows in the battery first, and that alarm must not go out twice.
        self.plugged |= was && !p.on_battery;
        if p.on_battery && std::mem::take(&mut self.plugged) {
            self.critical_armed = true;
        }
        let pct = u32::from(b.percent);
        if critical > 0 && pct <= critical {
            if self.critical_armed {
                self.critical_armed = false;
                // The low alarm is spent by the same fall.
                self.low_armed = false;
                return Some(Alarm::Critical(b.percent));
            }
        } else if pct >= critical + REARM_MARGIN {
            self.critical_armed = true;
        }
        if low > 0 && pct <= low {
            if self.low_armed {
                self.low_armed = false;
                return Some(Alarm::Low(b.percent));
            }
        } else if pct >= low + REARM_MARGIN {
            self.low_armed = true;
        }
        None
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saver {
    held: bool,
}

impl Saver {
    /// Feed a snapshot; `on` is false while the saver is off or has no profile to hold. `Some` says to
    /// take (`true`) or let go of (`false`) the hold, once per crossing.
    pub fn feed(&mut self, p: &Power, low: u32, on: bool) -> Option<bool> {
        let want = match &p.battery {
            Some(b) if on && low > 0 && b.state == State::Discharging => {
                let pct = u32::from(b.percent);
                if pct <= low {
                    true
                } else if pct >= low + REARM_MARGIN {
                    false
                } else {
                    self.held
                }
            }
            _ => false,
        };
        (want != self.held).then(|| {
            self.held = want;
            want
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upower::Battery;
    use State::{Charging, Discharging};

    fn at(percent: u8, state: State) -> Power {
        Power {
            available: true,
            on_battery: state == State::Discharging,
            battery: Some(Battery { state, percent, ..Battery::default() }),
            ..Power::default()
        }
    }

    #[test]
    fn an_alarm_fires_once_at_its_line_and_rearms_two_points_above_or_on_charge() {
        use Alarm::{Critical, Low};
        type Step = (u8, State, Option<Alarm>);
        let cases: [(&str, u32, u32, &[Step]); 7] = [
            (
                "rearmed by a charge",
                10,
                3,
                &[
                    (50, Discharging, None),
                    (10, Discharging, Some(Low(10))),
                    (9, Discharging, None),
                    (30, Charging, None),
                    (8, Discharging, Some(Low(8))),
                ],
            ),
            (
                "low, then critical",
                10,
                3,
                &[
                    (10, Discharging, Some(Low(10))),
                    (5, Discharging, None),
                    (3, Discharging, Some(Critical(3))),
                    (2, Discharging, None),
                ],
            ),
            (
                "straight to critical",
                10,
                3,
                &[(2, Discharging, Some(Critical(2))), (1, Discharging, None)],
            ),
            ("0 is off", 0, 0, &[(1, Discharging, None)]),
            (
                "a wobble at critical",
                10,
                3,
                &[
                    (3, Discharging, Some(Critical(3))),
                    (4, Discharging, None),
                    (3, Discharging, None),
                ],
            ),
            (
                "a wobble at low",
                10,
                0,
                &[
                    (10, Discharging, Some(Low(10))),
                    (11, Discharging, None),
                    (10, Discharging, None),
                ],
            ),
            (
                "two points up",
                10,
                0,
                &[
                    (10, Discharging, Some(Low(10))),
                    (12, Discharging, None),
                    (10, Discharging, Some(Low(10))),
                ],
            ),
        ];
        for (case, low, critical, steps) in cases {
            let mut a = Alarms::default();
            for (percent, state, alarm) in steps {
                let got = a.feed(&at(*percent, *state), low, critical);
                assert_eq!(got, *alarm, "{case}: {percent}% {state:?}");
            }
        }
    }

    #[test]
    fn a_critical_alarm_comes_again_once_a_charger_that_came_goes_but_not_twice_for_one_pull() {
        type Step = (State, bool, Option<Alarm>);
        let critical = Some(Alarm::Critical(4));
        let cases: [(&str, &[Step]); 2] = [
            (
                "in and out for a second",
                &[
                    (Discharging, true, critical),
                    (Discharging, false, None),
                    (Discharging, true, critical),
                    (Discharging, true, None),
                ],
            ),
            (
                "pulled, the battery first",
                &[
                    (Discharging, true, critical),
                    (Discharging, false, None),
                    (Charging, false, None),
                    (Discharging, false, critical),
                    (Discharging, false, None),
                    (Discharging, true, None),
                ],
            ),
        ];
        for (case, steps) in cases {
            let mut a = Alarms::default();
            for (i, (state, on_battery, alarm)) in steps.iter().enumerate() {
                let p = Power { on_battery: *on_battery, ..at(4, *state) };
                assert_eq!(a.feed(&p, 10, 5), *alarm, "{case}: step {i}");
            }
        }
    }

    #[test]
    fn the_saver_holds_from_the_low_line_until_two_points_above_or_on_charge() {
        /// Percent, state, low line, whether the saver is on, the answer.
        type Step = (u8, State, u32, bool, Option<bool>);
        let cases: [(&str, &[Step]); 3] = [
            (
                "until a charge",
                &[
                    (30, Discharging, 10, true, None),
                    (10, Discharging, 10, true, Some(true)),
                    (9, Discharging, 10, true, None),
                    (9, Charging, 10, true, Some(false)),
                    (9, Discharging, 10, true, Some(true)),
                ],
            ),
            (
                "until two points up",
                &[
                    (10, Discharging, 10, true, Some(true)),
                    (11, Discharging, 10, true, None),
                    (12, Discharging, 10, true, Some(false)),
                    (11, Discharging, 10, true, None),
                ],
            ),
            (
                "turned off, or without an alarm",
                &[
                    (5, Discharging, 10, false, None),
                    (0, Discharging, 0, true, None),
                    (5, Discharging, 10, true, Some(true)),
                    (5, Discharging, 10, false, Some(false)),
                ],
            ),
        ];
        for (case, steps) in cases {
            let mut s = Saver::default();
            for (percent, state, low, on, answer) in steps {
                let got = s.feed(&at(*percent, *state), *low, *on);
                assert_eq!(got, *answer, "{case}: {percent}% {state:?}");
            }
        }
        assert_eq!(Saver::default().feed(&Power::default(), 10, true), None, "no battery");
    }
}
