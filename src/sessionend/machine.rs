//! Where a session end stands and what each event does there ([`step`]); `sessionend` carries
//! out the [`Effect`]s.
//!
//! - Asking closes nothing. A report that something holds the end shows the box at once, listing
//!   only the holders. The asking settles into Parting once two reports in a row hold nothing, a
//!   poll apart, as a GTK program's hold can reach the portal just after its query-end answer. With
//!   no box up, the deadline goes to Parting too, so an end whose reports never come still asks the
//!   windows. End Now there overrules only the listed holders and goes to Parting.
//! - Parting asks the windows of the programs that answer only by closing, which are all but
//!   Reprise's own, and closes nothing of Reprise's; an end that did not or could not ask the
//!   portal, so does not know what holds Reprise's own, asks those here and the others in Closing.
//!   A hold taken meanwhile shows the box at once.
//!   It goes to Closing once none of those programs has a window and nothing holds the end, or on
//!   End Now, which ends the programs its box lists.
//! - End Now ends only processes behind rows the box drew, and never overrides a logind block
//!   inhibitor: one still held keeps the box listing it, and `sessionend` answers an End Now on the
//!   closing's box with the refusal, which names the holder, and leaves the box up. Only a critical
//!   battery overrides them.
//! - A report that could not ask the portal leaves every program unchecked: nothing closes, and
//!   the box shows at the deadline, unless a report that could ask comes first. A held report
//!   shows it at once as before. End Now on an unchecked box ends no program and overrides no
//!   hold: Parting and Closing ask each to close, and their box lists what still holds. A report
//!   that asks and holds nothing leaves the unchecked box up until Parting takes it down.
//! - Closing ends the overruled holders and asked every other window open when it began to close;
//!   the box lists what is left at its deadline, and End Now there ends every program it lists. It
//!   goes on once nothing is left.
//! - A critical battery goes to Closing and forces at the closing's deadline, never in the turn
//!   it arrives, and cannot be cancelled: a box that was up stays, without its Cancel, and its
//!   End Now forces at once.
//! - A Cancel in Asking, Parting or Closing returns to Idle.

use std::time::{Duration, Instant};

/// How long after the asking began it asks the windows anyway, and after the windows were asked
/// the box shows or a critical end forces.
pub(super) const PROMPT_AFTER: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Idle,
    /// `prompted`: the box is up; `clear`: the last report held nothing; `unchecked`: the last
    /// report could not ask the portal.
    Asking {
        prompted: bool,
        clear: bool,
        unchecked: bool,
    },
    /// `prompted`: the box is up.
    Parting {
        prompted: bool,
    },
    Closing {
        since: Instant,
        mode: Mode,
    },
    /// Gone on: the end is no longer under way.
    Ending,
}

/// What a closing end does at its deadline: show the box, which is up, or force; `shown`: the
/// box a critical battery took over stays up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Waiting,
    Prompted,
    Critical { shown: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Event {
    /// Log Off, Turn Off or Restart, or with `critical` a critical battery's Turn Off.
    Start {
        critical: bool,
    },
    /// What the poll heard: whether anything not overridden holds the end, and whether the portal
    /// could not be asked.
    Report {
        held: bool,
        unchecked: bool,
    },
    /// The poll did not start, so no report will come.
    NoReports,
    /// The stage's deadline passed.
    Deadline,
    /// A window or program came or went; `done`: the stage waits on none any more, in Parting on
    /// no other program's window and no portal hold, in Closing on no window, holder or recording.
    Tick {
        done: bool,
    },
    EndNow,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Effect {
    /// Arm the end's one deadline this far ahead, in place of the one armed.
    Arm(Duration),
    /// Show the box, or bring its rows up to date.
    Prompt,
    /// The portal holds the box lists no longer hold the end, and their processes end as the
    /// closing begins.
    Overrule,
    /// Keep the session for the next login, take the box down and ask the windows of every program
    /// but Reprise's own, or of those alone when the portal was not asked, to close.
    Part,
    /// Keep the session for the next login, close the compositor's own boxes, end the overruled
    /// programs and ask every other window open now to close.
    Close,
    /// Ask the windows still unasked whose program no longer holds the end.
    AskWindows,
    /// Ask the windows asked before whose program may have been answered with Cancel once more, and
    /// those still unasked.
    AskAgain,
    /// End the programs the box lists.
    EndListed,
    /// End every program with a window.
    EndAll,
    /// Go on with the end, over logind's inhibitors with `override_inhibitors`.
    Finish { override_inhibitors: bool },
    /// Stop the poll, which moves the portal's monitors back to running, and forget the kept session.
    Stop,
}

impl Stage {
    /// Whether the end waits on its box: the box is up, or comes back up once dismissed.
    pub(super) fn prompted(self) -> bool {
        matches!(
            self,
            Stage::Asking { prompted: true, .. }
                | Stage::Parting { prompted: true }
                | Stage::Closing {
                    mode: Mode::Prompted | Mode::Critical { shown: true },
                    ..
                }
        )
    }

    pub(super) fn critical(self) -> bool {
        matches!(
            self,
            Stage::Closing {
                mode: Mode::Critical { .. },
                ..
            }
        )
    }
}

/// The stage `event` leads to from `stage` at `now`, and what to do on the way.
pub(super) fn step(stage: Stage, event: Event, now: Instant) -> (Stage, Vec<Effect>) {
    use Effect::*;
    let closing = |mode| {
        let s = Stage::Closing { since: now, mode };
        (s, vec![Close, Arm(PROMPT_AFTER)])
    };
    let parting = || {
        let s = Stage::Parting { prompted: false };
        (s, vec![Part, Arm(PROMPT_AFTER)])
    };
    let stay = |fx: Vec<Effect>| (stage, fx);
    match (stage, event) {
        (Stage::Idle, Event::Start { critical: false }) => {
            let s = Stage::Asking {
                prompted: false,
                clear: false,
                unchecked: false,
            };
            (s, vec![Arm(PROMPT_AFTER)])
        }
        (Stage::Idle, Event::Start { critical: true }) => closing(Mode::Critical { shown: false }),
        (Stage::Idle, _) => stay(vec![]),

        (
            Stage::Asking { prompted, .. } | Stage::Parting { prompted },
            Event::Start { critical: true },
        ) => {
            let (s, fx) = closing(Mode::Critical { shown: prompted });
            (
                s,
                [fx, prompted.then_some(Prompt).into_iter().collect()].concat(),
            )
        }
        // A joining end may change the goal, and with it the holders.
        (Stage::Asking { prompted: true, .. }, Event::Start { critical: false }) => {
            stay(vec![Prompt])
        }
        (
            Stage::Asking {
                prompted: true,
                clear: false,
                ..
            },
            Event::Tick { .. },
        ) => stay(vec![Prompt]),
        (Stage::Asking { .. }, Event::Start { .. } | Event::Tick { .. }) => stay(vec![]),
        (
            Stage::Asking { .. },
            Event::Report {
                held: true,
                unchecked,
            },
        ) => {
            let s = Stage::Asking {
                prompted: true,
                clear: false,
                unchecked,
            };
            (s, vec![Prompt])
        }
        (
            Stage::Asking { prompted, .. },
            Event::Report {
                held: false,
                unchecked: true,
            },
        ) => {
            let s = Stage::Asking {
                prompted,
                clear: false,
                unchecked: true,
            };
            (s, prompted.then_some(Prompt).into_iter().collect())
        }
        (
            Stage::Asking {
                prompted, clear, ..
            },
            Event::Report {
                held: false,
                unchecked: false,
            },
        ) => match clear {
            true => parting(),
            false => (
                Stage::Asking {
                    prompted,
                    clear: true,
                    unchecked: false,
                },
                vec![],
            ),
        },
        (Stage::Asking { .. }, Event::NoReports) => parting(),
        (
            Stage::Asking {
                prompted,
                clear,
                unchecked,
            },
            Event::Deadline,
        ) => match (prompted, unchecked) {
            (true, _) => stay(vec![]),
            (false, true) => {
                let s = Stage::Asking {
                    prompted: true,
                    clear,
                    unchecked,
                };
                (s, vec![Prompt])
            }
            (false, false) => parting(),
        },
        (
            Stage::Asking {
                unchecked: true, ..
            },
            Event::EndNow,
        ) => parting(),
        (Stage::Asking { .. }, Event::EndNow) => {
            let (s, fx) = parting();
            (s, [vec![Overrule], fx].concat())
        }
        (Stage::Asking { .. } | Stage::Parting { .. }, Event::Cancel) => (Stage::Idle, vec![Stop]),

        (Stage::Parting { .. }, Event::Start { critical: false }) => {
            (Stage::Parting { prompted: true }, vec![AskAgain, Prompt])
        }
        (Stage::Parting { .. }, Event::Deadline) => {
            (Stage::Parting { prompted: true }, vec![Prompt])
        }
        (Stage::Parting { .. }, Event::Report { held: true, .. }) => {
            (Stage::Parting { prompted: true }, vec![AskWindows, Prompt])
        }
        (Stage::Parting { .. }, Event::Report { held: false, .. } | Event::NoReports) => {
            stay(vec![AskWindows])
        }
        (Stage::Parting { .. }, Event::Tick { done: true }) => closing(Mode::Waiting),
        (Stage::Parting { prompted }, Event::Tick { done: false }) => {
            stay(prompted.then_some(Prompt).into_iter().collect())
        }
        (Stage::Parting { .. }, Event::EndNow) => {
            let (s, fx) = closing(Mode::Waiting);
            (s, [vec![Overrule, EndListed], fx].concat())
        }

        (
            Stage::Closing {
                mode: Mode::Critical { .. },
                ..
            },
            Event::Start { .. } | Event::Cancel,
        ) => stay(vec![]),
        (Stage::Closing { since, mode }, Event::Start { critical: true }) => {
            let left = PROMPT_AFTER.saturating_sub(now.saturating_duration_since(since));
            let shown = mode == Mode::Prompted;
            let s = Stage::Closing {
                since,
                mode: Mode::Critical { shown },
            };
            (
                s,
                [
                    vec![Arm(left)],
                    shown.then_some(Prompt).into_iter().collect(),
                ]
                .concat(),
            )
        }
        (Stage::Closing { since, .. }, Event::Start { critical: false }) => {
            let s = Stage::Closing {
                since,
                mode: Mode::Prompted,
            };
            (s, vec![AskAgain, Prompt])
        }
        (Stage::Closing { .. }, Event::Report { .. } | Event::NoReports) => stay(vec![AskWindows]),
        (Stage::Closing { since, mode }, Event::Deadline) => match mode {
            Mode::Waiting => {
                let s = Stage::Closing {
                    since,
                    mode: Mode::Prompted,
                };
                (s, vec![Prompt])
            }
            Mode::Prompted => stay(vec![]),
            Mode::Critical { .. } => (
                Stage::Ending,
                vec![
                    EndAll,
                    Finish {
                        override_inhibitors: true,
                    },
                ],
            ),
        },
        (Stage::Closing { .. }, Event::Tick { done: true }) => (
            Stage::Ending,
            vec![Finish {
                override_inhibitors: stage.critical(),
            }],
        ),
        (Stage::Closing { mode, .. }, Event::Tick { done: false }) => match mode {
            Mode::Prompted | Mode::Critical { shown: true } => stay(vec![Prompt]),
            Mode::Waiting | Mode::Critical { shown: false } => stay(vec![]),
        },
        (
            Stage::Closing {
                mode: Mode::Critical { .. },
                ..
            },
            Event::EndNow,
        ) => (
            Stage::Ending,
            vec![
                EndAll,
                Finish {
                    override_inhibitors: true,
                },
            ],
        ),
        (Stage::Closing { .. }, Event::EndNow) => (
            Stage::Ending,
            vec![
                EndListed,
                Finish {
                    override_inhibitors: false,
                },
            ],
        ),
        (Stage::Closing { .. }, Event::Cancel) => (Stage::Idle, vec![Stop]),

        (Stage::Ending, _) => stay(vec![]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENTS: [Event; 11] = [
        Event::Start { critical: false },
        Event::Start { critical: true },
        Event::Report {
            held: true,
            unchecked: false,
        },
        Event::Report {
            held: false,
            unchecked: false,
        },
        Event::Report {
            held: false,
            unchecked: true,
        },
        Event::NoReports,
        Event::Deadline,
        Event::Tick { done: true },
        Event::Tick { done: false },
        Event::EndNow,
        Event::Cancel,
    ];

    fn short(s: Stage) -> String {
        match s {
            Stage::Idle => "I".into(),
            Stage::Asking {
                prompted,
                clear,
                unchecked,
            } => {
                let flags = [(prompted, "p"), (clear, "c"), (unchecked, "u")];
                let set = flags.iter().filter(|(on, _)| *on).map(|(_, f)| *f);
                std::iter::once("A").chain(set).collect()
            }
            Stage::Parting { prompted: false } => "Pw".into(),
            Stage::Parting { prompted: true } => "Pp".into(),
            Stage::Closing { mode, .. } => match mode {
                Mode::Waiting => "Cw",
                Mode::Prompted => "Cp",
                Mode::Critical { shown: false } => "Cc",
                Mode::Critical { shown: true } => "Ccp",
            }
            .into(),
            Stage::Ending => "E".into(),
        }
    }

    fn shown(s: Stage, fx: &[Effect]) -> String {
        let mut out = vec![short(s)];
        out.extend(fx.iter().map(|f| match f {
            Effect::Arm(d) => format!("arm{}", d.as_secs()),
            Effect::Prompt => "prompt".into(),
            Effect::Overrule => "overrule".into(),
            Effect::Part => "part".into(),
            Effect::Close => "close".into(),
            Effect::AskWindows => "ask".into(),
            Effect::AskAgain => "again".into(),
            Effect::EndListed => "endlisted".into(),
            Effect::EndAll => "endall".into(),
            Effect::Finish {
                override_inhibitors,
            } => match override_inhibitors {
                true => "finish!".into(),
                false => "finish".into(),
            },
            Effect::Stop => "stop".into(),
        }));
        out.join(" ")
    }

    #[test]
    fn every_stage_answers_every_event() {
        let now = Instant::now();
        let since = now - Duration::from_secs(2);
        let asking = |prompted, clear, unchecked| Stage::Asking {
            prompted,
            clear,
            unchecked,
        };
        let closing = |mode| Stage::Closing { since, mode };
        let to_parting = "Pw part arm5";
        let end_now = "Pw overrule part arm5";
        let to_closing = "Cw close arm5";
        // Columns: Start, Start critical, Report held, Report clear, Report unchecked, NoReports,
        // Deadline, Tick done, Tick left, End Now, Cancel.
        let table: [(Stage, [&str; 11]); 14] = [
            (
                Stage::Idle,
                [
                    "A arm5",
                    "Cc close arm5",
                    "I",
                    "I",
                    "I",
                    "I",
                    "I",
                    "I",
                    "I",
                    "I",
                    "I",
                ],
            ),
            (
                asking(false, false, false),
                [
                    "A",
                    "Cc close arm5",
                    "Ap prompt",
                    "Ac",
                    "Au",
                    to_parting,
                    to_parting,
                    "A",
                    "A",
                    end_now,
                    "I stop",
                ],
            ),
            (
                asking(false, true, false),
                [
                    "Ac",
                    "Cc close arm5",
                    "Ap prompt",
                    to_parting,
                    "Au",
                    to_parting,
                    to_parting,
                    "Ac",
                    "Ac",
                    end_now,
                    "I stop",
                ],
            ),
            (
                asking(true, false, false),
                [
                    "Ap prompt",
                    "Ccp close arm5 prompt",
                    "Ap prompt",
                    "Apc",
                    "Apu prompt",
                    to_parting,
                    "Ap",
                    "Ap prompt",
                    "Ap prompt",
                    end_now,
                    "I stop",
                ],
            ),
            (
                asking(true, true, false),
                [
                    "Apc prompt",
                    "Ccp close arm5 prompt",
                    "Ap prompt",
                    to_parting,
                    "Apu prompt",
                    to_parting,
                    "Apc",
                    "Apc",
                    "Apc",
                    end_now,
                    "I stop",
                ],
            ),
            (
                asking(false, false, true),
                [
                    "Au",
                    "Cc close arm5",
                    "Ap prompt",
                    "Ac",
                    "Au",
                    to_parting,
                    "Apu prompt",
                    "Au",
                    "Au",
                    to_parting,
                    "I stop",
                ],
            ),
            (
                asking(true, false, true),
                [
                    "Apu prompt",
                    "Ccp close arm5 prompt",
                    "Ap prompt",
                    "Apc",
                    "Apu prompt",
                    to_parting,
                    "Apu",
                    "Apu prompt",
                    "Apu prompt",
                    to_parting,
                    "I stop",
                ],
            ),
            (
                Stage::Parting { prompted: false },
                [
                    "Pp again prompt",
                    "Cc close arm5",
                    "Pp ask prompt",
                    "Pw ask",
                    "Pw ask",
                    "Pw ask",
                    "Pp prompt",
                    to_closing,
                    "Pw",
                    "Cw overrule endlisted close arm5",
                    "I stop",
                ],
            ),
            (
                Stage::Parting { prompted: true },
                [
                    "Pp again prompt",
                    "Ccp close arm5 prompt",
                    "Pp ask prompt",
                    "Pp ask",
                    "Pp ask",
                    "Pp ask",
                    "Pp prompt",
                    to_closing,
                    "Pp prompt",
                    "Cw overrule endlisted close arm5",
                    "I stop",
                ],
            ),
            (
                closing(Mode::Waiting),
                [
                    "Cp again prompt",
                    "Cc arm3",
                    "Cw ask",
                    "Cw ask",
                    "Cw ask",
                    "Cw ask",
                    "Cp prompt",
                    "E finish",
                    "Cw",
                    "E endlisted finish",
                    "I stop",
                ],
            ),
            (
                closing(Mode::Prompted),
                [
                    "Cp again prompt",
                    "Ccp arm3 prompt",
                    "Cp ask",
                    "Cp ask",
                    "Cp ask",
                    "Cp ask",
                    "Cp",
                    "E finish",
                    "Cp prompt",
                    "E endlisted finish",
                    "I stop",
                ],
            ),
            (
                closing(Mode::Critical { shown: false }),
                [
                    "Cc",
                    "Cc",
                    "Cc ask",
                    "Cc ask",
                    "Cc ask",
                    "Cc ask",
                    "E endall finish!",
                    "E finish!",
                    "Cc",
                    "E endall finish!",
                    "Cc",
                ],
            ),
            (
                closing(Mode::Critical { shown: true }),
                [
                    "Ccp",
                    "Ccp",
                    "Ccp ask",
                    "Ccp ask",
                    "Ccp ask",
                    "Ccp ask",
                    "E endall finish!",
                    "E finish!",
                    "Ccp prompt",
                    "E endall finish!",
                    "Ccp",
                ],
            ),
            (Stage::Ending, ["E"; 11]),
        ];
        for (stage, row) in table {
            for (event, want) in EVENTS.into_iter().zip(row) {
                let (s, fx) = step(stage, event, now);
                assert_eq!(shown(s, &fx), want, "{stage:?} on {event:?}");
            }
        }
    }

    fn every_stage(since: Instant) -> Vec<Stage> {
        let mut out = vec![Stage::Idle, Stage::Ending];
        out.extend([false, true].map(|prompted| Stage::Parting { prompted }));
        for bits in 0..8 {
            out.push(Stage::Asking {
                prompted: bits & 1 != 0,
                clear: bits & 2 != 0,
                unchecked: bits & 4 != 0,
            });
        }
        for mode in [
            Mode::Waiting,
            Mode::Prompted,
            Mode::Critical { shown: false },
            Mode::Critical { shown: true },
        ] {
            out.push(Stage::Closing { since, mode });
        }
        out
    }

    #[test]
    fn only_a_critical_battery_goes_on_over_logind_holds() {
        let now = Instant::now();
        let over = Effect::Finish {
            override_inhibitors: true,
        };
        for stage in every_stage(now) {
            for event in EVENTS {
                let (_, fx) = step(stage, event, now);
                assert!(
                    !fx.contains(&over) || stage.critical(),
                    "{stage:?} on {event:?} overrides"
                );
            }
        }
    }

    #[test]
    fn end_now_ends_only_what_the_box_lists_unless_the_battery_is_critical() {
        let now = Instant::now();
        for stage in every_stage(now).into_iter().filter(|s| !s.critical()) {
            let (_, fx) = step(stage, Event::EndNow, now);
            assert!(
                !fx.contains(&Effect::EndAll),
                "{stage:?} ends every program"
            );
        }
    }

    #[test]
    fn only_a_critical_battery_closes_before_the_other_programs_have_parted() {
        let now = Instant::now();
        for stage in every_stage(now) {
            for event in EVENTS {
                let (_, fx) = step(stage, event, now);
                let agreed = matches!(
                    (stage, event),
                    (
                        Stage::Parting { .. },
                        Event::Tick { done: true } | Event::EndNow
                    )
                );
                assert!(
                    !fx.contains(&Effect::Close)
                        || agreed
                        || event == Event::Start { critical: true },
                    "{stage:?} on {event:?} closes every program"
                );
            }
        }
    }

    #[test]
    fn a_joining_end_redraws_a_box_that_is_up() {
        let now = Instant::now();
        for clear in [false, true] {
            let stage = Stage::Asking {
                prompted: true,
                clear,
                unchecked: false,
            };
            let (s, fx) = step(stage, Event::Start { critical: false }, now);
            assert_eq!((s, fx), (stage, vec![Effect::Prompt]), "clear: {clear}");
        }
    }

    #[test]
    fn a_closing_keeps_its_start_and_a_critical_battery_forces_at_its_deadline() {
        let since = Instant::now();
        let waiting = Stage::Closing {
            since,
            mode: Mode::Waiting,
        };
        let (s, _) = step(waiting, Event::Deadline, since + PROMPT_AFTER);
        assert_eq!(
            s,
            Stage::Closing {
                since,
                mode: Mode::Prompted
            }
        );
        let late = since + PROMPT_AFTER * 3;
        let (s, fx) = step(s, Event::Start { critical: true }, late);
        assert_eq!(
            (s, fx),
            (
                Stage::Closing {
                    since,
                    mode: Mode::Critical { shown: true }
                },
                vec![Effect::Arm(Duration::ZERO), Effect::Prompt]
            ),
            "past the deadline it forces on the next turn, not this one, its box kept up"
        );
    }

    #[test]
    fn a_held_asking_settles_only_on_two_clear_reports_in_a_row() {
        let now = Instant::now();
        let report = |held| Event::Report {
            held,
            unchecked: false,
        };
        let (held, clear) = (report(true), report(false));
        let mut s = Stage::Idle;
        for (event, want) in [
            (Event::Start { critical: false }, "A"),
            (clear, "Ac"),
            (held, "Ap"),
            (clear, "Apc"),
            (held, "Ap"),
            (clear, "Apc"),
            (clear, "Pw"),
        ] {
            s = step(s, event, now).0;
            assert_eq!(short(s), want, "after {event:?}");
        }
    }

    #[test]
    fn only_a_box_that_is_up_waits() {
        let now = Instant::now();
        for (s, want) in [
            (Stage::Idle, false),
            (
                Stage::Asking {
                    prompted: false,
                    clear: true,
                    unchecked: true,
                },
                false,
            ),
            (
                Stage::Asking {
                    prompted: true,
                    clear: true,
                    unchecked: false,
                },
                true,
            ),
            (
                Stage::Closing {
                    since: now,
                    mode: Mode::Waiting,
                },
                false,
            ),
            (
                Stage::Closing {
                    since: now,
                    mode: Mode::Prompted,
                },
                true,
            ),
            (
                Stage::Closing {
                    since: now,
                    mode: Mode::Critical { shown: false },
                },
                false,
            ),
            (
                Stage::Closing {
                    since: now,
                    mode: Mode::Critical { shown: true },
                },
                true,
            ),
            (Stage::Parting { prompted: false }, false),
            (Stage::Parting { prompted: true }, true),
            (Stage::Ending, false),
        ] {
            assert_eq!(s.prompted(), want, "{s:?}");
        }
    }
}
